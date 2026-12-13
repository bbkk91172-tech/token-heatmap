//! Logical pixels and milliseconds. There is no fixed hold after the last tile.
#[derive(Debug, Clone, Copy)]
pub struct SplashConfig {
    pub enable_splash_screen: bool,
    pub grid_size: f32,
    pub rise: f32,
    pub initial_scale: f32,
    pub tile_ms: f32,
    pub stagger_ms: f32,
    pub grid_fade_ms: f32,
    pub main_delay_ms: f32,
    pub main_fade_ms: f32,
}

impl Default for SplashConfig {
    fn default() -> Self {
        Self {
            enable_splash_screen: true,
            grid_size: 200.0,
            rise: 10.0,
            initial_scale: 0.78,
            tile_ms: 320.0,
            stagger_ms: 60.0,
            grid_fade_ms: 220.0,
            main_delay_ms: 80.0,
            main_fade_ms: 360.0,
        }
    }
}

impl SplashConfig {
    pub fn entrance_ms(self) -> f32 {
        self.stagger_ms * 8.0 + self.tile_ms
    }
}
