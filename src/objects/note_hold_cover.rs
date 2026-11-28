#![allow(non_snake_case, dead_code)]

use crate::backend::mod_support;
use macroquad::prelude::{
    Color, DrawTextureParams, FilterMode, Rect, Texture2D, draw_texture_ex, vec2,
};

use crate::objects::note_atlas::{AtlasFrame, NoteAtlas};

const LANE_COLORS: [&str; 4] = ["purple", "blue", "green", "red"];
const HOLD_COVER_FPS: f32 = 24.0;
const HOLD_COVER_WIDTH: f32 = 300.0;
const STRUMLINE_SIZE: f32 = 104.0;
const INITIAL_OFFSET: f32 = -0.275 * STRUMLINE_SIZE;
const HOLD_COVER_X_ADJUST: f32 = -12.0;
const HOLD_COVER_Y_ADJUST: f32 = -96.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HoldCoverPhase {
    Start,
    Hold,
    End,
    Dead,
}

/// Lane-specific hold-cover atlases loaded from four PNG/XML Sparrow files.
/// Their RGB variants can be regenerated from the purple reference template with
/// tools/process_note_textures.js.
pub struct NoteHoldCoverAssets {
    textures: Vec<Texture2D>,
    atlases: Vec<NoteAtlas>,
    pixel_texture: Option<Texture2D>,
    pixel_atlas: Option<NoteAtlas>,
}

impl NoteHoldCoverAssets {
    pub async fn load(antialiasing: bool) -> Option<Self> {
        let mut textures = Vec::with_capacity(4);
        let mut atlases = Vec::with_capacity(4);

        for color in LANE_COLORS {
            let base_path = format!(
                "assets/images/noteHoldCovers/holdCover{}",
                color_title(color)
            );
            let texture = mod_support::load_texture(&format!("{base_path}.png"))
                .await
                .ok()?;
            let xml = mod_support::read_asset_text(format!("{base_path}.xml")).ok()?;
            texture.set_filter(if antialiasing {
                FilterMode::Linear
            } else {
                FilterMode::Nearest
            });
            textures.push(texture);
            atlases.push(NoteAtlas::from_xml(&xml));
        }

        let pixel_texture =
            mod_support::load_texture("assets/images/noteHoldCovers/pixelNoteHoldCover.png")
                .await
                .ok();
        let pixel_atlas =
            mod_support::read_asset_text("assets/images/noteHoldCovers/pixelNoteHoldCover.xml")
                .ok()
                .map(|xml| NoteAtlas::from_xml(&xml));
        if let Some(texture) = pixel_texture.as_ref() {
            texture.set_filter(FilterMode::Nearest);
        }

        Some(Self {
            textures,
            atlases,
            pixel_texture,
            pixel_atlas,
        })
    }

    fn lane_assets(&self, lane: usize, pixel: bool) -> Option<(&Texture2D, &NoteAtlas)> {
        if pixel {
            Some((self.pixel_texture.as_ref()?, self.pixel_atlas.as_ref()?))
        } else {
            Some((self.textures.get(lane)?, self.atlases.get(lane)?))
        }
    }

    pub fn lane_animation_counts(&self, lane: usize) -> Option<(usize, usize, usize)> {
        let (_, atlas) = self.lane_assets(lane, false)?;
        let color = color_title(LANE_COLORS[lane % 4]);
        Some((
            atlas
                .frames_by_prefix(&format!("holdCoverStart{color}"))
                .len(),
            atlas.frames_by_prefix(&format!("holdCover{color}")).len(),
            atlas
                .frames_by_prefix(&format!("holdCoverEnd{color}"))
                .len(),
        ))
    }
}

/// A single hold-cover effect. Its transitions mirror NoteHoldCover.hx:
/// start -> looping hold -> end (player) or immediate removal (opponent).
#[derive(Clone, Debug)]
pub struct NoteHoldCover {
    pub lane: usize,
    pub player: usize,
    pub strum_time: f32,
    pub is_pixel: bool,
    phase: HoldCoverPhase,
    elapsed: f32,
}

impl NoteHoldCover {
    pub fn new(lane: usize, player: usize, strum_time: f32, is_pixel: bool) -> Self {
        Self {
            lane: lane.min(3),
            player: player.min(1),
            strum_time,
            is_pixel,
            phase: HoldCoverPhase::Start,
            elapsed: 0.0,
        }
    }

    pub fn update(&mut self, elapsed: f32, assets: &NoteHoldCoverAssets) {
        let start_frames =
            animation_frame_count(assets, self.lane, self.is_pixel, HoldCoverPhase::Start);
        let end_frames =
            animation_frame_count(assets, self.lane, self.is_pixel, HoldCoverPhase::End);
        self.update_phase(elapsed, start_frames, end_frames);
    }

    fn update_phase(&mut self, elapsed: f32, start_frames: usize, end_frames: usize) {
        if self.phase == HoldCoverPhase::Dead {
            return;
        }
        self.elapsed += elapsed.max(0.0);

        match self.phase {
            HoldCoverPhase::Start => {
                let duration = start_frames as f32 / HOLD_COVER_FPS;
                if duration <= 0.0 || self.elapsed >= duration {
                    self.elapsed = (self.elapsed - duration).max(0.0);
                    self.phase = HoldCoverPhase::Hold;
                }
            }
            HoldCoverPhase::Hold => {}
            HoldCoverPhase::End => {
                let duration = end_frames as f32 / HOLD_COVER_FPS;
                if duration <= 0.0 || self.elapsed >= duration {
                    self.phase = HoldCoverPhase::Dead;
                }
            }
            HoldCoverPhase::Dead => {}
        }
    }

    /// The official player Strumline plays an end burst. The opponent cover
    /// is hidden and killed when its hold completes.
    pub fn finish(&mut self) {
        if self.player == 1 && self.phase != HoldCoverPhase::End {
            self.phase = HoldCoverPhase::End;
            self.elapsed = 0.0;
        } else {
            self.phase = HoldCoverPhase::Dead;
        }
    }

    /// A dropped/missed sustain removes the cover without a completion burst.
    pub fn cancel(&mut self) {
        self.phase = HoldCoverPhase::Dead;
    }

    pub fn is_finished(&self) -> bool {
        self.phase == HoldCoverPhase::Dead
    }

    pub fn is_ending(&self) -> bool {
        self.phase == HoldCoverPhase::End
    }

    pub fn animation_prefix(&self) -> String {
        if self.is_pixel {
            return match self.phase {
                HoldCoverPhase::Start => "loop0000".to_string(),
                HoldCoverPhase::Hold => "loop".to_string(),
                HoldCoverPhase::End => "explode".to_string(),
                HoldCoverPhase::Dead => String::new(),
            };
        }
        let color = color_title(LANE_COLORS[self.lane.min(3)]);
        match self.phase {
            HoldCoverPhase::Start => format!("holdCoverStart{color}"),
            HoldCoverPhase::Hold => format!("holdCover{color}"),
            HoldCoverPhase::End => format!("holdCoverEnd{color}"),
            HoldCoverPhase::Dead => String::new(),
        }
    }

    pub fn draw(&self, assets: &NoteHoldCoverAssets, receptor_x: f32, receptor_y: f32) {
        if self.phase == HoldCoverPhase::Dead {
            return;
        }
        let Some((texture, atlas)) = assets.lane_assets(self.lane, self.is_pixel) else {
            return;
        };
        let frames = atlas.frames_by_prefix(&self.animation_prefix());
        if frames.is_empty() {
            return;
        }

        // NoteHoldCover.hx uses FlxAnimation's 24 FPS default. Start/end are
        // one-shots; only the middle animation loops.
        let frame_index = match self.phase {
            HoldCoverPhase::Hold => {
                ((self.elapsed * HOLD_COVER_FPS).floor() as usize) % frames.len()
            }
            _ => ((self.elapsed * HOLD_COVER_FPS).floor() as usize)
                .min(frames.len().saturating_sub(1)),
        };

        // Port of Strumline.playNoteHoldCover(): center a 300x400 sprite on
        // the receptor and apply the official -12/-96 pixel adjustments.
        let (scale, logical_width, offset_x, offset_y) = if self.is_pixel {
            (6.0, 200.0 * 6.0, 29.0, -4.0)
        } else {
            (1.0, HOLD_COVER_WIDTH, 0.0, 0.0)
        };
        let cover_x = receptor_x + STRUMLINE_SIZE * 0.5 - logical_width * 0.5
            + offset_x * scale
            + HOLD_COVER_X_ADJUST;
        let cover_y = receptor_y
            + INITIAL_OFFSET
            + STRUMLINE_SIZE * 0.5
            + offset_y * scale
            + HOLD_COVER_Y_ADJUST;
        draw_cover_frame(texture, frames[frame_index], cover_x, cover_y, scale);
    }
}

fn draw_cover_frame(
    texture: &Texture2D,
    frame: &AtlasFrame,
    logical_x: f32,
    logical_y: f32,
    scale: f32,
) {
    // HaxeFlixel's Sparrow loader converts negative XML frameX/frameY
    // into positive FlxFrame offsets. The visible crop is drawn at the
    // original canvas origin plus that positive offset.
    let mut x = logical_x - frame.frame_x * scale;
    let mut y = logical_y - frame.frame_y * scale;
    if frame.rotated {
        // Macroquad rotates around the destination center. Compensate the
        // half-difference so the rotated bounding box keeps the FlxFrame origin.
        x += (frame.source.h - frame.source.w) * 0.5 * scale;
        y += (frame.source.w - frame.source.h) * 0.5 * scale;
    }
    draw_texture_ex(
        texture,
        x,
        y,
        Color::new(1.0, 1.0, 1.0, 1.0),
        DrawTextureParams {
            dest_size: Some(vec2(frame.source.w * scale, frame.source.h * scale)),
            source: Some(Rect::new(
                frame.source.x,
                frame.source.y,
                frame.source.w,
                frame.source.h,
            )),
            rotation: if frame.rotated {
                -std::f32::consts::FRAC_PI_2
            } else {
                0.0
            },
            ..Default::default()
        },
    );
}

fn animation_frame_count(
    assets: &NoteHoldCoverAssets,
    lane: usize,
    pixel: bool,
    phase: HoldCoverPhase,
) -> usize {
    let Some((_, atlas)) = assets.lane_assets(lane, pixel) else {
        return 0;
    };
    let prefix = if pixel {
        match phase {
            HoldCoverPhase::Start => "loop0000".to_string(),
            HoldCoverPhase::Hold => "loop".to_string(),
            HoldCoverPhase::End => "explode".to_string(),
            HoldCoverPhase::Dead => return 0,
        }
    } else {
        let color = color_title(LANE_COLORS[lane.min(3)]);
        match phase {
            HoldCoverPhase::Start => format!("holdCoverStart{color}"),
            HoldCoverPhase::Hold => format!("holdCover{color}"),
            HoldCoverPhase::End => format!("holdCoverEnd{color}"),
            HoldCoverPhase::Dead => return 0,
        }
    };
    atlas.frames_by_prefix(&prefix).len()
}

fn color_title(color: &str) -> String {
    let mut chars = color.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::{HOLD_COVER_FPS, HoldCoverPhase, NoteHoldCover, color_title};
    use crate::objects::note_atlas::NoteAtlas;

    fn load_atlas(path: &str) -> Option<NoteAtlas> {
        let xml = std::fs::read_to_string(path).ok()?;
        Some(NoteAtlas::from_xml(&xml))
    }

    #[test]
    fn official_atlases_contain_start_loop_and_end_for_every_lane() {
        let atlases = [
            load_atlas("assets/images/noteHoldCovers/holdCoverPurple.xml"),
            load_atlas("assets/images/noteHoldCovers/holdCoverBlue.xml"),
            load_atlas("assets/images/noteHoldCovers/holdCoverGreen.xml"),
            load_atlas("assets/images/noteHoldCovers/holdCoverRed.xml"),
        ];
        for (lane, atlas) in atlases.into_iter().enumerate() {
            let Some(atlas) = atlas else {
                continue;
            };
            let color = color_title(["purple", "blue", "green", "red"][lane]);
            assert_eq!(
                atlas
                    .frames_by_prefix(&format!("holdCoverStart{color}"))
                    .len(),
                1
            );
            assert_eq!(
                atlas.frames_by_prefix(&format!("holdCover{color}")).len(),
                4
            );
            assert_eq!(
                atlas
                    .frames_by_prefix(&format!("holdCoverEnd{color}"))
                    .len(),
                8
            );
        }
    }

    #[test]
    fn hold_cover_transitions_from_start_to_loop_to_player_end() {
        let mut cover = NoteHoldCover::new(0, 1, 1000.0, false);
        assert_eq!(cover.phase, HoldCoverPhase::Start);
        cover.update_phase(1.0 / HOLD_COVER_FPS, 1, 8);
        assert_eq!(cover.phase, HoldCoverPhase::Hold);
        assert_eq!(cover.animation_prefix(), "holdCoverPurple");

        cover.finish();
        assert_eq!(cover.phase, HoldCoverPhase::End);
        assert_eq!(cover.animation_prefix(), "holdCoverEndPurple");
        cover.update_phase(8.0 / HOLD_COVER_FPS, 1, 8);
        assert!(cover.is_finished());
    }

    #[test]
    fn pixel_style_uses_funkincrew_loop_and_explode_atlas_prefixes() {
        let Some(atlas) = load_atlas("assets/images/noteHoldCovers/pixelNoteHoldCover.xml") else {
            return;
        };
        assert_eq!(atlas.frames_by_prefix("loop0000").len(), 1);
        assert_eq!(atlas.frames_by_prefix("loop").len(), 8);
        assert_eq!(atlas.frames_by_prefix("explode").len(), 8);

        let mut cover = NoteHoldCover::new(3, 1, 250.0, true);
        assert_eq!(cover.animation_prefix(), "loop0000");
        cover.update_phase(1.0 / HOLD_COVER_FPS, 1, 8);
        assert_eq!(cover.animation_prefix(), "loop");
        cover.finish();
        assert_eq!(cover.animation_prefix(), "explode");
    }

    #[test]
    fn opponent_cover_is_removed_without_end_animation() {
        let mut cover = NoteHoldCover::new(2, 0, 500.0, false);
        cover.finish();
        assert!(cover.is_finished());
    }

    #[test]
    fn dropped_sustain_cancels_cover_without_end_animation() {
        let mut cover = NoteHoldCover::new(1, 1, 500.0, false);
        cover.cancel();
        assert!(cover.is_finished());
    }
}
