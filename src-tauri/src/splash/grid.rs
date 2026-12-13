//! Draw directly into a reusable top-down, premultiplied BGRA surface.
use super::SplashConfig;

const SIDE: usize = 100;
const TILE_BYTES: usize = SIDE * SIDE * 3;
const ATLAS: &[u8; TILE_BYTES * 9] = include_bytes!(concat!(env!("OUT_DIR"), "/splash-tiles.rgb"));

pub struct Grid {
    config: SplashConfig,
    dpi: f32,
    pub side: usize,
    pub height: usize,
}

impl Grid {
    pub fn new(config: SplashConfig, dpi: f32) -> Self {
        let side = (config.grid_size * dpi).round() as usize;
        // Keep the bottom row unclipped during the upward motion. This extra
        // transparent space is excluded from the final grid's centering.
        let height = side + (config.rise * dpi).ceil() as usize;
        Self {
            config,
            dpi,
            side,
            height,
        }
    }

    pub fn draw(&self, pixels: &mut [u8], ms: f32) {
        let side = self.side;
        pixels.fill(0);
        // Preserve the original 100 px tile / 21 px gutter proportions.
        let step = (side as f32 * 121.0 / 342.0).round();
        let size = side as f32 - 2.0 * step;
        for i in 0..9 {
            let frame = self.config.tile(i, ms);
            if frame.opacity <= 0.0 {
                continue;
            }
            let half = size * frame.scale * 0.5;
            let cx = (i % 3) as f32 * step + size * 0.5;
            let cy = (i / 3) as f32 * step + size * 0.5 + frame.dy * self.dpi;
            let radius = half * 0.37;
            let inset = half - radius;
            let tex = &ATLAS[i * TILE_BYTES..(i + 1) * TILE_BYTES];
            let unit = SIDE as f32 / (2.0 * half);
            let left = (cx - half).floor() as usize;
            let right = ((cx + half).ceil() as usize).min(side);
            let top = (cy - half).floor() as usize;
            let bottom = ((cy + half).ceil() as usize).min(self.height);
            for y in top..bottom {
                let dy = y as f32 + 0.5 - cy;
                let qy = (dy.abs() - inset).max(0.0);
                for x in left..right {
                    let dx = x as f32 + 0.5 - cx;
                    let qx = (dx.abs() - inset).max(0.0);
                    let coverage = (radius + 0.5 - (qx * qx + qy * qy).sqrt()).clamp(0.0, 1.0);
                    let a = coverage * frame.opacity;
                    if a <= 0.0 {
                        continue;
                    }
                    let u = dx * unit;
                    let v = dy * unit;
                    // Restrict the star's extra scale/brightness to its central region.
                    let sparkle =
                        frame.sparkle * ((38.0 - u.abs().max(v.abs())) / 10.0).clamp(0.0, 1.0);
                    let zoom = 1.0 - 0.075 * sparkle;
                    let rgb = sample(tex, 49.5 + u * zoom, 49.5 + v * zoom);
                    let offset = (y * side + x) * 4;
                    let dst = &mut pixels[offset..offset + 4];
                    for c in 0..3 {
                        let value = rgb[2 - c] + 12.0 * sparkle;
                        dst[c] = (value.min(255.0) * a + 0.5) as u8;
                    }
                    dst[3] = (255.0 * a + 0.5) as u8;
                }
            }
        }
    }
}

// Bilinear sampling keeps the subpixel rise and scale continuous.
fn sample(tex: &[u8], x: f32, y: f32) -> [f32; 3] {
    let x = x.clamp(0.0, 99.0);
    let y = y.clamp(0.0, 99.0);
    let ix = (x as usize).min(SIDE - 2);
    let iy = (y as usize).min(SIDE - 2);
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let offset = (iy * SIDE + ix) * 3;
    std::array::from_fn(|c| {
        let row = |n: usize| tex[n + c] as f32 * (1.0 - fx) + tex[n + c + 3] as f32 * fx;
        row(offset) * (1.0 - fy) + row(offset + SIDE * 3) * fy
    })
}
