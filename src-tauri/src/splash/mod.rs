//! The native grid and the hidden main window start independently.
//! They meet at the first usable frame. Dropping the handle cancels the grid.
pub mod config;
#[cfg(any(windows, test))]
mod grid;
#[cfg(any(windows, test))]
mod timeline;
#[cfg(windows)]
mod win32_window;

pub use config::SplashConfig;

pub struct SplashScreen {
    #[cfg(windows)]
    inner: Option<win32_window::NativeSplash>,
}

impl SplashScreen {
    pub fn start(config: SplashConfig) -> Self {
        #[cfg(not(windows))]
        let _ = config;
        Self {
            #[cfg(windows)]
            inner: if config.enable_splash_screen {
                win32_window::NativeSplash::start(config)
            } else {
                None
            },
        }
    }

    pub async fn wait_for_grid(&mut self) {
        #[cfg(windows)]
        if let Some(inner) = &mut self.inner {
            if !inner.wait_for_grid().await {
                self.inner = None;
            }
        }
    }

    /// Run on Tauri's UI thread with the window still hidden.
    pub fn reveal(self, window: &tauri::WebviewWindow, show: impl FnOnce()) {
        #[cfg(windows)]
        if let Some(inner) = self.inner {
            inner.reveal(window, show);
            return;
        }
        #[cfg(not(windows))]
        let _ = window;
        show();
    }
}

pub fn show_startup_error(title: &str, message: &str) {
    #[cfg(windows)]
    win32_window::show_native_error_dialog(title, message);
    #[cfg(not(windows))]
    log::error!("{title}: {message}");
}

#[cfg(test)]
mod tests;
