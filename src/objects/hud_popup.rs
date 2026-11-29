#![allow(non_snake_case, dead_code)]

use crate::backend::mod_support;
use macroquad::prelude::*;

#[allow(non_snake_case)]
pub struct HudPopup {
    pub name: String,
    pub texture: Texture2D,
    pub x: f32,
    pub y: f32,
    pub velocity: Vec2,
    pub acceleration: Vec2,
    pub scale: f32,
    pub alpha: f32,
    pub startDelay: f32,
    pub fadeDuration: f32,
    pub fadeElapsed: f32,
    pub visible: bool,
}

impl HudPopup {
    /// Resolves, loads and filters a HUD texture once. Callers can cache it.
    pub async fn load_texture(
        name: &str,
        uiFolder: &str,
        uiPostfix: &str,
        isPixelStage: bool,
        antialiasing: bool,
    ) -> Option<Texture2D> {
        Self::load_texture_with_prefix(name, "", uiFolder, uiPostfix, isPixelStage, antialiasing)
            .await
    }

    /// Loads a judgement sprite from an optional style folder such as
    /// `ratings/default/`. The regular HUD paths remain as fallbacks so a
    /// missing style never removes the popup entirely.
    pub async fn load_texture_with_prefix(
        name: &str,
        prefix: &str,
        uiFolder: &str,
        uiPostfix: &str,
        isPixelStage: bool,
        antialiasing: bool,
    ) -> Option<Texture2D> {
        let mut candidates = Vec::with_capacity(7);
        if !prefix.is_empty() {
            candidates.push(format!(
                "assets/images/{}{}{}{}.png",
                uiFolder, prefix, name, uiPostfix
            ));
            candidates.push(format!("assets/images/{}{}{}.png", prefix, name, uiPostfix));
            candidates.push(format!("assets/images/{}{}.png", prefix, name));
            candidates.push(format!(
                "assets/images/pixelUI/{}{}-pixel.png",
                prefix, name
            ));
        }
        candidates.push(format!(
            "assets/images/{}{}{}.png",
            uiFolder, name, uiPostfix
        ));
        candidates.push(format!("assets/images/{}{}.png", name, uiPostfix));
        candidates.push(format!("assets/images/{}.png", name));

        for path in candidates {
            if let Ok(texture) = mod_support::load_texture(&path).await {
                texture.set_filter(if isPixelStage || !antialiasing {
                    FilterMode::Nearest
                } else {
                    FilterMode::Linear
                });
                return Some(texture);
            }
        }
        None
    }

    pub fn from_texture(name: &str, texture: Texture2D) -> Self {
        Self {
            name: name.to_string(),
            texture,
            x: 0.0,
            y: 0.0,
            velocity: Vec2::ZERO,
            acceleration: Vec2::ZERO,
            scale: 1.0,
            alpha: 1.0,
            startDelay: 0.0,
            fadeDuration: 0.2,
            fadeElapsed: 0.0,
            visible: true,
        }
    }

    pub async fn from_asset(
        name: &str,
        uiFolder: &str,
        uiPostfix: &str,
        isPixelStage: bool,
        antialiasing: bool,
    ) -> Option<Self> {
        let texture =
            Self::load_texture(name, uiFolder, uiPostfix, isPixelStage, antialiasing).await?;
        Some(Self::from_texture(name, texture))
    }

    pub fn width(&self) -> f32 {
        self.texture.width() * self.scale
    }

    pub fn height(&self) -> f32 {
        self.texture.height() * self.scale
    }

    pub fn update(&mut self, elapsed: f32) -> bool {
        self.velocity += self.acceleration * elapsed;
        self.x += self.velocity.x * elapsed;
        self.y += self.velocity.y * elapsed;

        if self.startDelay > 0.0 {
            let consumed = elapsed.min(self.startDelay);
            self.startDelay -= consumed;
            let remaining = elapsed - consumed;
            self.fadeElapsed += remaining;
        } else {
            self.fadeElapsed += elapsed;
        }

        if self.fadeDuration <= 0.0 {
            self.alpha = 0.0;
            return false;
        }

        if self.fadeElapsed > 0.0 {
            self.alpha = (1.0 - self.fadeElapsed / self.fadeDuration).clamp(0.0, 1.0);
        }

        self.fadeElapsed < self.fadeDuration
    }

    pub fn draw(&self) {
        if !self.visible || self.alpha <= 0.0 {
            return;
        }

        draw_texture_ex(
            &self.texture,
            self.x,
            self.y,
            Color::new(1.0, 1.0, 1.0, self.alpha),
            DrawTextureParams {
                dest_size: Some(vec2(self.width(), self.height())),
                ..Default::default()
            },
        );
    }
}
