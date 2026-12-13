use std::{env, fs, io::Cursor, path::PathBuf};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    // Keep only the nine tile textures. Their rounded alpha masks are applied
    // at display resolution, so no background or glow bleeds into the gaps.
    println!("cargo:rerun-if-changed=assets/splash-logo.png");
    let png = include_bytes!("assets/splash-logo.png");
    let mut reader = png::Decoder::new(Cursor::new(png)).read_info().unwrap();
    let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut rgba).unwrap();
    assert_eq!(
        (info.width, info.height, info.color_type, info.bit_depth),
        (512, 512, png::ColorType::Rgba, png::BitDepth::Eight)
    );
    let mut tiles = Vec::with_capacity(9 * 100 * 100 * 3);
    for top in [85, 206, 327] {
        for left in [85, 206, 327] {
            for y in top..top + 100 {
                let start = (y * 512 + left) * 4;
                for pixel in rgba[start..start + 400].chunks_exact(4) {
                    tiles.extend_from_slice(&pixel[..3]);
                }
            }
        }
    }
    fs::write(out.join("splash-tiles.rgb"), tiles).unwrap();

    // GNU windres cannot open the original icon under a non-ASCII project path.
    let mut attributes = tauri_build::Attributes::new();
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu")
        && !env::var("CARGO_MANIFEST_DIR").unwrap().is_ascii()
    {
        println!("cargo:rerun-if-changed=icons/icon.ico");
        let icon = out.join("icon.ico");
        fs::copy("icons/icon.ico", &icon).unwrap();
        attributes = attributes
            .windows_attributes(tauri_build::WindowsAttributes::new().window_icon_path(icon));
    }
    tauri_build::try_build(attributes).expect("Tauri build failed");
}
