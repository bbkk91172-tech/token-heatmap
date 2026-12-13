//! Per-pixel grid on a dedicated Win32 thread. No second WebView or PNG decoder.
use super::{grid::Grid, SplashConfig};
use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use tauri::WebviewWindow;
use tokio::sync::oneshot;
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{HWND, POINT, SIZE},
        Graphics::{Dwm::DwmFlush, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            WindowsAndMessaging::*,
        },
    },
};

pub fn show_native_error_dialog(title: &str, message: &str) {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(message).as_ptr(),
            wide(title).as_ptr(),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND | MB_TOPMOST,
        );
    }
}

pub struct NativeSplash {
    complete: oneshot::Receiver<()>,
    exit: Sender<Option<MainFade>>,
}

impl NativeSplash {
    pub fn start(config: SplashConfig) -> Option<Self> {
        let (complete_tx, complete) = oneshot::channel();
        let (exit, commands) = mpsc::channel();
        let started = Instant::now();
        let thread = std::thread::Builder::new()
            .name("splash-grid".into())
            .spawn(move || {
                // Losing either side of the handshake always releases the other.
                if let Err(e) = animate(config, started, complete_tx, commands) {
                    log::warn!("[SPLASH] {e}");
                }
            });
        if let Err(e) = thread {
            log::warn!("[SPLASH] thread unavailable: {e}");
            return None;
        }
        Some(Self { complete, exit })
    }

    pub async fn wait_for_grid(&mut self) -> bool {
        // A broken display driver or a failed window must never strand the app.
        matches!(
            tokio::time::timeout(Duration::from_secs(2), &mut self.complete).await,
            Ok(Ok(()))
        )
    }

    pub fn reveal(self, window: &WebviewWindow, show: impl FnOnce()) {
        let fade = MainFade::prepare(window);
        show();
        // On send failure the guard restores full opacity immediately.
        let _ = self.exit.send(fade);
    }
}

// Only the Tauri thread changes styles on the real application window.
// The temporary layered style is removed even if the animation fails.
struct MainFade(WebviewWindow);

impl MainFade {
    fn prepare(window: &WebviewWindow) -> Option<Self> {
        let hwnd = window.hwnd().ok()?.0 as HWND;
        // Tao recomputes EXSTYLE on show. Use its own transparent hit-test
        // mode so WS_EX_LAYERED survives show, maximize and state restore.
        window.set_ignore_cursor_events(true).ok()?;
        if unsafe { SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA) } == 0 {
            let _ = window.set_ignore_cursor_events(false);
            return None;
        }
        Some(Self(window.clone()))
    }

    fn update(&self, alpha: u8) {
        let window = self.0.clone();
        let _ = self.0.run_on_main_thread(move || {
            if let Ok(handle) = window.hwnd() {
                let hwnd = handle.0 as HWND;
                unsafe {
                    SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
                    // A visible dashboard should accept input during the fade.
                    // Keep the layered bit until the final frame.
                    if (16..255).contains(&alpha) {
                        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                        if style & WS_EX_TRANSPARENT as isize != 0 {
                            SetWindowLongPtrW(
                                hwnd,
                                GWL_EXSTYLE,
                                style & !(WS_EX_TRANSPARENT as isize),
                            );
                        }
                    }
                }
            }
            if alpha == 255 {
                let _ = window.set_ignore_cursor_events(false);
            }
        });
    }
}

impl Drop for MainFade {
    fn drop(&mut self) {
        self.update(255);
    }
}

fn animate(
    config: SplashConfig,
    started: Instant,
    complete: oneshot::Sender<()>,
    exit: Receiver<Option<MainFade>>,
) -> Result<(), String> {
    let mut surface = unsafe { Surface::create(config)? };
    let start = Instant::now();
    let mut last_frame = start;
    let mut longest = Duration::ZERO;
    let mut frames = 0;
    while !complete.is_closed() {
        pump_messages();
        let now = Instant::now();
        let elapsed = (now - start).as_secs_f32() * 1000.0;
        surface.draw(elapsed);
        surface.present(255)?;
        if frames == 0 {
            unsafe {
                ShowWindow(surface.hwnd, SW_SHOWNOACTIVATE);
            }
        } else if frames == 1 {
            log::info!(
                "[SPLASH] first tile at {} ms",
                started.elapsed().as_millis()
            );
        }
        longest = longest.max(now - last_frame);
        last_frame = now;
        frames += 1;
        if elapsed >= config.entrance_ms() {
            break;
        }
        next_frame();
    }
    if complete.send(()).is_err() {
        return Ok(());
    }
    log::info!(
        "[SPLASH] grid complete at {} ms, {frames} frames, max gap {:.1} ms",
        started.elapsed().as_millis(),
        longest.as_secs_f32() * 1000.0
    );

    // No periodic rendering or fixed delay while a slow first paint is pending.
    let main = loop {
        pump_messages();
        match exit.recv_timeout(Duration::from_millis(50)) {
            Ok(fade) => break fade,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Err(RecvTimeoutError::Timeout) => {}
        }
    };
    let fade_start = Instant::now();
    let mut previous = (255, 0);
    loop {
        pump_messages();
        let ms = fade_start.elapsed().as_secs_f32() * 1000.0;
        let grid_alpha = config.grid_alpha(ms);
        let main_alpha = config.main_alpha(ms);
        if main_alpha == 255 && grid_alpha == 0 {
            break;
        }
        if main_alpha != previous.1 {
            if let Some(ref fade) = main {
                fade.update(main_alpha);
            }
        }
        if grid_alpha != previous.0 {
            surface.present(grid_alpha)?;
        }
        previous = (grid_alpha, main_alpha);
        next_frame();
    }
    drop(main);
    log::info!("[SPLASH] handoff at {} ms", started.elapsed().as_millis());
    Ok(())
}

fn next_frame() {
    let start = Instant::now();
    // Pace to the compositor, including high-refresh displays. Avoid a busy loop
    // on remote desktops where composition can be unavailable.
    if unsafe { DwmFlush() } < 0 || start.elapsed() < Duration::from_millis(1) {
        std::thread::sleep(Duration::from_millis(7));
    }
}

fn pump_messages() {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn splash_proc(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    match msg {
        WM_ERASEBKGND => 1,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_CLOSE => 0,
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

struct Surface {
    grid: Grid,
    hwnd: HWND,
    pos: POINT,
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    pixels: *mut u8,
}

impl Surface {
    unsafe fn create(config: SplashConfig) -> Result<Self, String> {
        let mut cursor = POINT::default();
        GetCursorPos(&mut cursor);
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return Err("monitor unavailable".into());
        }
        let mut xdpi = 96;
        let mut ydpi = 96;
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut xdpi, &mut ydpi);
        let grid = Grid::new(config, (xdpi as f32 / 96.0).clamp(0.75, 4.0));
        let size = grid.side as i32;
        let height = grid.height as i32;
        let rect = info.rcMonitor;
        let pos = POINT {
            x: rect.left + (rect.right - rect.left - size) / 2,
            y: rect.top + (rect.bottom - rect.top - size) / 2,
        };
        let class = WNDCLASSW {
            hInstance: GetModuleHandleW(null()),
            lpszClassName: w!("TokenHeatmapNativeSplashClass"),
            lpfnWndProc: Some(splash_proc),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err("RegisterClassW failed".into());
        }
        // The guard owns all handles from this point, including partial construction.
        let mut surface = Self {
            grid,
            pos,
            hwnd: null_mut(),
            dc: null_mut(),
            bitmap: null_mut(),
            old: null_mut(),
            pixels: null_mut(),
        };
        surface.hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            class.lpszClassName,
            null(),
            WS_POPUP,
            pos.x,
            pos.y,
            size,
            height,
            null_mut(),
            null_mut(),
            class.hInstance,
            null(),
        );
        if surface.hwnd.is_null() {
            return Err("CreateWindowExW failed".into());
        }
        surface.dc = CreateCompatibleDC(null_mut());
        if surface.dc.is_null() {
            return Err("CreateCompatibleDC failed".into());
        }
        let bmp = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = null_mut();
        surface.bitmap =
            CreateDIBSection(surface.dc, &bmp, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if surface.bitmap.is_null() || bits.is_null() {
            return Err("CreateDIBSection failed".into());
        }
        surface.old = SelectObject(surface.dc, surface.bitmap);
        if surface.old.is_null() {
            return Err("SelectObject failed".into());
        }
        surface.pixels = bits.cast();
        Ok(surface)
    }

    fn draw(&mut self, ms: f32) {
        // The DIB is top-down 32bpp and is written only by this thread.
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(self.pixels, self.grid.side * self.grid.height * 4)
        };
        self.grid.draw(bytes, ms);
    }

    fn present(&self, alpha: u8) -> Result<(), String> {
        let side = self.grid.side as i32;
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let ok = unsafe {
            UpdateLayeredWindow(
                self.hwnd,
                null_mut(),
                &self.pos,
                &SIZE {
                    cx: side,
                    cy: self.grid.height as i32,
                },
                self.dc,
                &POINT::default(),
                0,
                &blend,
                ULW_ALPHA,
            )
        };
        if ok == 0 {
            return Err(format!(
                "UpdateLayeredWindow: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
            }
            if !self.old.is_null() {
                SelectObject(self.dc, self.old);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
            UnregisterClassW(
                w!("TokenHeatmapNativeSplashClass"),
                GetModuleHandleW(null()),
            );
        }
    }
}
