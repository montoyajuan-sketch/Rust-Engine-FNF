#![allow(non_snake_case, dead_code)]

use crate::backend::mod_support;
use macroquad::prelude::*;

#[allow(non_snake_case)]
pub struct HealthIcon {
    pub sprTracker: Option<Vec2>,
    pub isPlayer: bool,
    pub char: String,
    pub iconOffsets: [f32; 2],
    pub texture: Option<Texture2D>,
    pub currentFrame: usize,
    pub frameWidth: f32,
    pub frameHeight: f32,
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    /// Current icon tilt in radians; positive values rotate clockwise.
    pub rotation: f32,
    rotationTarget: f32,
    pub alpha: f32,
    pub visible: bool,
    pub antialiasing: bool,
    /// FlxSprite.flipX. Psych's player icon also flips its animation frames,
    /// so the final draw combines both flags.
    pub flip_x: bool,
}

impl HealthIcon {
    pub fn new(char: &str, is_player: bool, antialiasing: bool) -> Self {
        let mut icon = Self {
            sprTracker: None,
            isPlayer: is_player,
            char: String::new(),
            iconOffsets: [0.0, 0.0],
            texture: None,
            currentFrame: 0,
            frameWidth: 150.0,
            frameHeight: 150.0,
            x: 0.0,
            y: 0.0,
            scale: 1.0,
            rotation: 0.0,
            rotationTarget: 0.0,
            alpha: 1.0,
            visible: true,
            antialiasing,
            flip_x: false,
        };

        icon.changeIcon(char);
        icon
    }

    /// Checks both Psych icon names without loading the texture. Used by the
    /// BF Icon Style option so a missing style asset keeps the character icon.
    pub fn icon_asset_exists(character: &str) -> bool {
        [
            format!("assets/images/icons/{character}.png"),
            format!("assets/images/icons/icon-{character}.png"),
        ]
        .iter()
        .any(|path| mod_support::resolve_asset_path(path).exists())
    }

    /// Synchronous so Psych's `callMethod('iconP1.changeIcon', ...)` can run
    /// from a Lua callback without waiting on an async texture load.
    pub fn changeIcon(&mut self, character: &str) {
        if self.char == character && self.texture.is_some() {
            return;
        }

        // Psych HealthIcon.changeIcon(): first try icons/<healthicon>.png,
        // then the legacy icon-<healthicon>.png name, then icon-face.png.
        // The value passed here comes from Character JSON's `healthicon`.
        let candidates = [
            format!("assets/images/icons/{character}.png"),
            format!("assets/images/icons/icon-{character}.png"),
            "assets/images/icons/icon-face.png".to_string(),
        ];

        self.texture = None;
        for candidate in candidates {
            let Ok(bytes) = mod_support::read_asset_bytes(&candidate) else {
                continue;
            };
            if bytes.len() > 16 * 1024 * 1024 {
                continue;
            }
            let Ok(image) = Image::from_file_with_format(&bytes, None) else {
                continue;
            };
            let texture = Texture2D::from_image(&image);
            texture.set_filter(if character.ends_with("-pixel") || !self.antialiasing {
                FilterMode::Nearest
            } else {
                FilterMode::Linear
            });
            let frame_count = (texture.width() / texture.height()).round().max(1.0);
            self.frameWidth = texture.width() / frame_count;
            self.frameHeight = texture.height();
            self.iconOffsets[0] = (self.frameWidth - 150.0) / frame_count;
            self.iconOffsets[1] = (self.frameHeight - 150.0) / frame_count;
            self.texture = Some(texture);
            break;
        }

        self.currentFrame = 0;
        // Do not cache a missing icon: a later change/reload may find it after
        // the asset pack has been populated. If icon-face loaded, retain the
        // requested character so we don't retry it every frame.
        self.char = if self.texture.is_some() {
            character.to_string()
        } else {
            String::new()
        };
    }

    pub fn getCharacter(&self) -> &str {
        &self.char
    }

    pub fn updateHitbox(&mut self) {
        // HealthIcon.hx keeps the frame-size / icon-count offset computed in
        // changeIcon(); updateHitbox() only applies it to FlxSprite.offset.
        // Recompute with the same frame count rather than assuming 2 frames.
        let frame_count = self.texture.as_ref().map_or(1.0, |texture| {
            (texture.width() / texture.height().max(1.0))
                .round()
                .max(1.0)
        });
        self.iconOffsets[0] = (self.frameWidth - 150.0) / frame_count;
        self.iconOffsets[1] = (self.frameHeight - 150.0) / frame_count;
    }

    pub fn update(&mut self, elapsed: f32, playbackRate: f32) {
        if let Some(tracker) = self.sprTracker {
            // Mirrors HealthIcon.update(): sprTracker.x + width + 12, sprTracker.y - 30.
            self.x = tracker.x + 162.0;
            self.y = tracker.y - 30.0;
        }

        // Psych: lerp(1, scale, exp(-elapsed * 9 * playbackRate)).
        let damping = psych_icon_damping(elapsed, playbackRate);
        self.scale = 1.0 + (self.scale - 1.0) * damping;
        if (self.scale - 1.0).abs() < 0.001 {
            self.scale = 1.0;
        }

        // Tween toward the alternating beat angle with the exact same
        // exponential easing used by the scale bump.
        self.rotation = psych_icon_rotation_step(self.rotation, self.rotationTarget, damping);
        if (self.rotation - self.rotationTarget).abs() < 0.0001 {
            self.rotation = self.rotationTarget;
        }
    }

    pub fn bump(&mut self, multiplier: f32) {
        self.scale = self.scale.max(multiplier);
    }

    /// Tilt clockwise/counter-clockwise on the next health-bar beat.
    pub fn bump_rotation(&mut self, degrees: f32) {
        self.rotationTarget = degrees.to_radians();
    }

    pub fn reset_rotation(&mut self) {
        self.rotation = 0.0;
        self.rotationTarget = 0.0;
    }

    pub fn draw(&self, material: Option<&macroquad::material::Material>) {
        if !self.visible || self.alpha <= 0.0 {
            return;
        }

        if let Some(texture) = &self.texture {
            let frame_count = (texture.width() / self.frameWidth.max(1.0))
                .round()
                .max(1.0);
            let frame = self.currentFrame.min(frame_count as usize - 1);
            let source = Rect::new(
                frame as f32 * self.frameWidth,
                0.0,
                self.frameWidth,
                self.frameHeight,
            );
            let size = vec2(150.0 * self.scale, 150.0 * self.scale);
            if let Some(material) = material {
                gl_use_material(material);
            }
            draw_texture_ex(
                texture,
                self.x - self.iconOffsets[0] * self.scale,
                self.y - self.iconOffsets[1] * self.scale,
                Color::new(1.0, 1.0, 1.0, self.alpha),
                DrawTextureParams {
                    dest_size: Some(size),
                    source: Some(source),
                    rotation: self.rotation,
                    flip_x: self.isPlayer ^ self.flip_x,
                    ..Default::default()
                },
            );
            if material.is_some() {
                gl_use_default_material();
            }
        }
    }
}

/// Psych's HealthIcon/PlayState scale-return easing: lerp target by
/// exp(-elapsed * 9 * playbackRate). Rotation reuses this exact factor.
fn psych_icon_damping(elapsed: f32, playback_rate: f32) -> f32 {
    (-elapsed.max(0.0) * 9.0 * playback_rate.max(0.0)).exp()
}

fn psych_icon_rotation_step(current: f32, target: f32, damping: f32) -> f32 {
    target + (current - target) * damping
}

#[cfg(test)]
mod tests {
    use super::{psych_icon_damping, psych_icon_rotation_step};

    #[test]
    fn icon_rotation_uses_the_same_easing_as_the_scale_bump() {
        let damping = psych_icon_damping(1.0 / 60.0, 1.0);
        let clockwise_target = 12.0_f32.to_radians();
        let counter_clockwise_target = -12.0_f32.to_radians();

        let clockwise = psych_icon_rotation_step(0.0, clockwise_target, damping);
        assert!(clockwise > 0.0 && clockwise < clockwise_target);

        // The next beat smoothly changes direction rather than snapping.
        let counter_clockwise =
            psych_icon_rotation_step(clockwise, counter_clockwise_target, damping);
        assert!(counter_clockwise < clockwise);
        assert!(counter_clockwise > counter_clockwise_target);
    }

    #[test]
    fn icon_rotation_easing_respects_playback_rate() {
        let normal = psych_icon_damping(1.0 / 60.0, 1.0);
        let fast = psych_icon_damping(1.0 / 60.0, 2.0);
        assert!(fast < normal);
    }
}
