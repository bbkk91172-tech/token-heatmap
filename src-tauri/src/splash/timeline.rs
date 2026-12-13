//! Animation samples depend on elapsed time, never on frame count.
use super::SplashConfig;

// Zero-based start order, indexed by the tile's row-major position.
const ORDER: [u8; 9] = [3, 6, 8, 1, 4, 7, 0, 2, 5];

pub struct TileFrame {
    pub opacity: f32,
    pub scale: f32,
    pub dy: f32,
    pub sparkle: f32,
}

fn smoothstep(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

impl SplashConfig {
    pub fn tile(self, index: usize, ms: f32) -> TileFrame {
        let delay = ORDER[index] as f32 * self.stagger_ms;
        let t = ((ms - delay) / self.tile_ms.max(1.0)).clamp(0.0, 1.0);
        // Let the movement lead the light. Each tile remains visibly in
        // transition as its neighbours enter, with a gentle stop at the end.
        let p = t * (2.0 - t);
        TileFrame {
            opacity: 0.3 * p + 0.7 * smoothstep(t),
            scale: self.initial_scale + (1.0 - self.initial_scale) * p,
            dy: (1.0 - p) * self.rise,
            // One restrained highlight on the top-right star, within its own entrance.
            sparkle: if index == 2 { 4.0 * t * (1.0 - t) } else { 0.0 },
        }
    }

    pub fn grid_alpha(self, elapsed_ms: f32) -> u8 {
        let t = (elapsed_ms / self.grid_fade_ms.max(1.0)).clamp(0.0, 1.0);
        (255.0 * (1.0 - smoothstep(t))).round() as u8
    }

    // Let the grid start receding before the entire main window comes into view.
    pub fn main_alpha(self, elapsed_ms: f32) -> u8 {
        let t = ((elapsed_ms - self.main_delay_ms) / self.main_fade_ms.max(1.0)).clamp(0.0, 1.0);
        (255.0 * smoothstep(t)).round() as u8
    }
}
