#![allow(non_snake_case, dead_code)]

use macroquad::prelude::*;

use crate::objects::note_atlas::{AtlasFrame, NoteAtlas};

const LANE_COLORS: [&str; 4] = ["purple", "blue", "green", "red"];
const VARIANT_OFFSETS: [(f32, f32); 2] = [(-58.0, -55.0), (-52.0, -48.0)];
const SPLASH_FPS: f32 = 24.0;
const NOTE_SWAG_WIDTH: f32 = 112.0;

pub fn default_note_splash_atlas() -> NoteAtlas {
    let xml =
        std::fs::read_to_string("assets/images/noteSplashes/noteSplashes.xml").unwrap_or_default();
    NoteAtlas::from_xml(&xml)
}

/// One short-lived Psych-style note splash. The receptor side is kept separate
/// from the lane so the same effect can be drawn on BF or the opponent's field.
#[derive(Clone, Debug)]
pub struct NoteSplash {
    pub lane: usize,
    pub variant: usize,
    pub player: usize,
    /// Hurt Notes use the separate electric splash atlas in Psych Engine.
    pub electric: bool,
    /// Selected Psych-compatible splash atlas name (Psych, Diamond, Electric, Sparkles, Vanilla).
    pub skin: String,
    pub elapsed: f32,
    pub alpha: f32,
    /// Note Color Style tint captured when the splash was spawned.
    pub tint: Color,
    /// Quant palette slot for baked Quant-Based splashes; `usize::MAX` when
    /// the splash uses the generic grayscale/silhouette atlas.
    pub style_slot: usize,
}

impl NoteSplash {
    pub fn new(lane: usize, player: usize, variant: usize, alpha: f32, skin: &str) -> Self {
        let skin = skin.trim().to_string();
        let single_variant = matches!(skin.to_ascii_lowercase().as_str(), "electric" | "sparkles");
        Self {
            lane: lane % 4,
            variant: if single_variant {
                1
            } else {
                variant.clamp(1, 2)
            },
            player: player.min(1),
            electric: false,
            skin,
            elapsed: 0.0,
            alpha: alpha.clamp(0.0, 1.0),
            tint: Color::new(1.0, 1.0, 1.0, 1.0),
            style_slot: usize::MAX,
        }
    }

    pub fn set_tint(&mut self, tint: Color) {
        self.tint = tint;
    }

    pub fn animation_prefix(&self) -> String {
        let lane = LANE_COLORS[self.lane.min(3)];
        if self.electric {
            return format!("splash electro {lane} 1000");
        }

        match self.skin.to_ascii_lowercase().as_str() {
            "diamond" => format!("note splash diamond {lane} {}000", self.variant),
            "electric" => format!("splash electro {lane} 1000"),
            "sparkles" => format!("splash sparkles {lane} 1000"),
            "vanilla" => format!("vanilla splash {lane} {}000", self.variant),
            // Psych and third-party skins using the standard Psych atlas naming.
            _ => format!("note splash {lane} {}", self.variant),
        }
    }

    pub fn set_electric(&mut self, electric: bool) {
        self.electric = electric;
    }

    pub fn update(&mut self, elapsed: f32) {
        self.elapsed += elapsed.max(0.0);
    }

    pub fn is_finished(&self, atlas: &NoteAtlas) -> bool {
        let frame_count = atlas.frames_by_prefix(&self.animation_prefix()).len();
        frame_count == 0 || self.elapsed >= frame_count as f32 / SPLASH_FPS
    }

    pub fn draw(
        &self,
        texture: &Texture2D,
        atlas: &NoteAtlas,
        receptor_x: f32,
        receptor_y: f32,
        sideAlpha: f32,
        tint: Color,
    ) {
        let alpha = self.alpha * sideAlpha.clamp(0.0, 1.0);
        if alpha <= 0.0 {
            return;
        }

        let frames = atlas.frames_by_prefix(&self.animation_prefix());
        if frames.is_empty() {
            return;
        }

        let frame_index =
            ((self.elapsed * SPLASH_FPS).floor() as usize).min(frames.len().saturating_sub(1));
        let (offset_x, offset_y) = VARIANT_OFFSETS[self.variant.saturating_sub(1).min(1)];

        // Psych positions NoteSplash from the receptor's left/top corner, then
        // applies its sprite offset (10,10) plus the JSON animation offset.
        let sprite_x = receptor_x - NOTE_SWAG_WIDTH * 0.95;
        let sprite_y = receptor_y - NOTE_SWAG_WIDTH;
        let logical_x = sprite_x - (10.0 + offset_x);
        let logical_y = sprite_y - (10.0 + offset_y);

        draw_splash_frame(
            texture,
            frames[frame_index],
            logical_x,
            logical_y,
            alpha,
            tint,
        );
    }
}

fn draw_splash_frame(
    texture: &Texture2D,
    frame: &AtlasFrame,
    logical_x: f32,
    logical_y: f32,
    alpha: f32,
    tint: Color,
) {
    let scale = 1.0;
    let x = logical_x - frame.frame_x * scale;
    let y = logical_y - frame.frame_y * scale;
    draw_texture_ex(
        texture,
        x,
        y,
        Color::new(tint.r, tint.g, tint.b, tint.a * alpha),
        DrawTextureParams {
            dest_size: Some(vec2(frame.source.w * scale, frame.source.h * scale)),
            source: Some(frame.source),
            ..Default::default()
        },
    );
}

#[cfg(test)]
mod tests {
    use super::{NoteSplash, default_note_splash_atlas};
    use crate::objects::note_atlas::NoteAtlas;

    #[test]
    fn every_lane_has_both_stock_splash_animations() {
        let atlas = default_note_splash_atlas();
        if atlas.is_empty() {
            return;
        }
        for lane in 0..4 {
            for variant in 1..=2 {
                let splash = NoteSplash::new(lane, 0, variant, 1.0, "Psych");
                assert_eq!(atlas.frames_by_prefix(&splash.animation_prefix()).len(), 4);
            }
        }
    }

    #[test]
    fn every_selectable_splash_skin_uses_its_own_atlas_animation_names() {
        let skins = [
            (
                "Diamond",
                "assets/images/noteSplashes/noteSplashes-diamond.xml",
            ),
            (
                "Electric",
                "assets/images/noteSplashes/noteSplashes-electric.xml",
            ),
            (
                "Sparkles",
                "assets/images/noteSplashes/noteSplashes-sparkles.xml",
            ),
            (
                "Vanilla",
                "assets/images/noteSplashes/noteSplashes-vanilla.xml",
            ),
        ];

        for (skin, path) in skins {
            let Ok(xml) = std::fs::read_to_string(path) else {
                continue;
            };
            let atlas = NoteAtlas::from_xml(&xml);
            for lane in 0..4 {
                let splash = NoteSplash::new(lane, 0, 2, 1.0, skin);
                assert_eq!(
                    atlas.frames_by_prefix(&splash.animation_prefix()).len(),
                    4,
                    "skin {skin}, lane {lane}, prefix {}",
                    splash.animation_prefix()
                );
            }
        }
    }

    #[test]
    fn splash_lifetime_matches_its_four_animation_frames() {
        let atlas = default_note_splash_atlas();
        if atlas.is_empty() {
            return;
        }
        let mut splash = NoteSplash::new(2, 0, 1, 1.0, "Psych");
        assert!(!splash.is_finished(&atlas));
        splash.update(0.2);
        assert!(splash.is_finished(&atlas));
    }

    #[test]
    fn splash_keeps_its_side_and_lane() {
        let splash = NoteSplash::new(6, 1, 2, 0.75, "Psych");
        assert_eq!(splash.lane, 2);
        assert_eq!(splash.player, 1);
        assert_eq!(splash.animation_prefix(), "note splash green 2");
    }

    #[test]
    fn hurt_splash_uses_the_psych_electric_atlas_prefix() {
        let mut splash = NoteSplash::new(3, 1, 1, 1.0, "Psych");
        splash.set_electric(true);
        assert_eq!(splash.animation_prefix(), "splash electro red 1000");
        assert_eq!(splash.player, 1);

        let Ok(xml) =
            std::fs::read_to_string("assets/images/noteSplashes/noteSplashes-electric.xml")
        else {
            return;
        };
        let atlas = NoteAtlas::from_xml(&xml);
        for lane in 0..4 {
            splash.lane = lane;
            assert_eq!(atlas.frames_by_prefix(&splash.animation_prefix()).len(), 4);
        }
    }
}
