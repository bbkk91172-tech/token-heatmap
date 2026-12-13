use super::{grid::Grid, SplashConfig};

#[test]
fn diagonal_order_stagger_and_handoff() {
    let config = SplashConfig::default();
    assert_eq!(config.entrance_ms(), 800.0);
    for (slot, index) in [6, 3, 7, 0, 4, 8, 1, 5, 2].into_iter().enumerate() {
        let start = 60.0 * slot as f32;
        let hidden = config.tile(index, start);
        assert_eq!((hidden.opacity, hidden.scale, hidden.dy), (0.0, 0.78, 10.0));
        let mut prev = hidden;
        for n in 1..=320 {
            let cur = config.tile(index, start + n as f32);
            assert!(cur.opacity >= prev.opacity && cur.opacity <= 1.0);
            assert!(cur.dy <= prev.dy && cur.scale >= prev.scale);
            if n == 60 {
                assert!((0.1..0.25).contains(&cur.opacity));
            }
            if index != 2 {
                assert_eq!(cur.sparkle, 0.0);
            }
            prev = cur;
        }
        assert_eq!(
            (prev.opacity, prev.scale, prev.dy, prev.sparkle),
            (1.0, 1.0, 0.0, 0.0)
        );
    }
    assert_eq!(config.tile(2, 640.0).sparkle, 1.0);
    assert_eq!(config.main_alpha(0.0), 0);
    assert_eq!(config.grid_alpha(0.0), 255);
    assert_eq!(config.grid_alpha(110.0), 128);
    assert_eq!(config.grid_alpha(220.0), 0);
    assert_eq!(config.main_alpha(80.0), 0);
    assert!(config.main_alpha(220.0) > 70);
    assert_eq!(config.main_alpha(260.0), 128);
    assert_eq!(config.main_alpha(440.0), 255);
}

#[test]
fn rendered_grid_has_nine_independent_tiles_and_transparent_gaps() {
    let config = SplashConfig::default();
    for dpi in [1.0, 1.25, 1.5, 2.0] {
        let grid = Grid::new(config, dpi);
        let size = grid.side;
        let mut pixels = vec![0; size * grid.height * 4];
        let step = (size as f32 * 121.0 / 342.0).round() as usize;
        let tile = size - 2 * step;
        let pixel = |x: usize, y: usize| 4 * (y * size + x);
        grid.draw(&mut pixels, 0.0);
        assert!(pixels.iter().all(|&v| v == 0));
        grid.draw(&mut pixels, 10.0);
        assert!(pixels[pixel(tile / 2, size) + 3] > 0);
        for n in 0..9 {
            grid.draw(&mut pixels, n as f32 * config.stagger_ms + 20.0);
            let mut count = 0;
            for i in 0..9 {
                let center = pixel(i % 3 * step + tile / 2, i / 3 * step + tile / 2);
                if pixels[center + 3] != 0 {
                    count += 1;
                }
            }
            assert_eq!(count, n + 1);
        }
        grid.draw(&mut pixels, config.entrance_ms());
        assert!(pixels[pixel(0, size)..].iter().all(|&v| v == 0));
        for y in 0..size {
            for x in 0..size {
                let offset = pixel(x, y);
                let alpha = pixels[offset + 3];
                assert!(pixels[offset..offset + 3].iter().all(|&v| v <= alpha));
                if x % step >= tile || y % step >= tile || (x % step == 0 && y % step == 0) {
                    assert_eq!(alpha, 0, "background at {x},{y}");
                }
            }
        }
        let star = pixel(2 * step + tile / 2, tile / 2);
        assert!(pixels[star..star + 3].iter().all(|&v| v > 235));
        let frozen = pixels.clone();
        grid.draw(&mut pixels, 8000.0);
        assert_eq!(pixels, frozen);
    }
}

// Optional raw frames for visual regression checks, without opening any desktop windows.
#[test]
fn export_grid_if_requested() {
    use std::io::Write;
    let Some(path) = std::env::var_os("TOKEN_HEATMAP_GRID_DUMP") else {
        return;
    };
    let config = SplashConfig::default();
    let grid = Grid::new(config, 1.5);
    let mut file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let mut pixels = vec![0; grid.side * grid.height * 4];
    let end = (config.entrance_ms() + config.grid_fade_ms) as u32;
    for t in (0..=end).step_by(10) {
        grid.draw(&mut pixels, t as f32);
        let fade = config.grid_alpha(t as f32 - config.entrance_ms());
        for byte in &mut pixels {
            *byte = (*byte as u16 * fade as u16 / 255) as u8;
        }
        file.write_all(&pixels).unwrap();
    }
}
