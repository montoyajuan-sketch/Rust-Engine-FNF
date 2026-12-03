#![allow(non_snake_case, dead_code)]

use macroquad::prelude::*;

use crate::backend::mod_support;
use crate::backend::song::ChartNote;
use crate::objects::note_atlas::{AtlasFrame, NoteAtlas};

pub const NOTE_SWAG_WIDTH: f32 = 112.0;
pub const STRUM_X: f32 = 42.0;
pub const STRUM_X_MIDDLESCROLL: f32 = -278.0;
pub const NOTE_SCROLL_MULTIPLIER: f32 = 0.45;
const PSYCH_NOTE_SCALE: f32 = 0.7;
const PIXEL_ZOOM: f32 = 6.0;
const STRUM_ANIMATION_SECONDS: f32 = 4.0 / 24.0;

const LANE_COLORS: [&str; 4] = ["purple", "blue", "green", "red"];
const LANE_DIRECTIONS: [&str; 4] = ["left", "down", "up", "right"];

#[derive(Clone, Debug)]
pub struct Note {
    pub strumTime: f32,
    /// Local lane 0..3. The side is held separately in mustPress.
    pub noteData: usize,
    pub mustPress: bool,
    pub sustainLength: f32,
    /// Step duration used by Psych when generating this note's sustain children.
    pub sustainStepCrochet: f32,
    /// Number of sustain child notes already judged (hit or missed).
    pub sustainTicksProcessed: usize,
    pub noteType: String,
    pub animSuffix: String,
    pub gfNote: bool,
    pub noAnimation: bool,
    pub noMissAnimation: bool,
    pub hitCausesMiss: bool,
    pub ignoreNote: bool,
    pub lowPriority: bool,
    pub hitHealth: f32,
    pub missHealth: f32,
    pub sustainMissHealth: f32,
    pub noteSplashDisabled: bool,
    pub isSustainNote: bool,
    pub canBeHit: bool,
    pub tooLate: bool,
    pub wasGoodHit: bool,
    /// Set once `opponentNoteHit` runs, so a `Function_Stop` from
    /// `opponentNoteHitPre` can retry on later frames like Psych.
    pub hitByOpponent: bool,
    pub missed: bool,
    pub holding: bool,
    pub sustainBroken: bool,
    /// Latest sustain tick reached while its hold chain was valid.
    pub sustainHitUntil: f32,
    pub x: f32,
    pub y: f32,
    pub alpha: f32,
    /// Psych's multiplicative alpha modifier, separate from live engine alpha.
    pub multAlpha: f32,
    pub scale: f32,
    pub scale_x: f32,
    pub scale_y: f32,
}

impl Note {
    pub fn from_chart(note: &ChartNote, sustain_step_crochet: f32) -> Self {
        let mut runtime_note = Self::from_chart_base(note, sustain_step_crochet);
        runtime_note.apply_note_type_defaults();
        runtime_note
    }

    /// Variant used by the chart loader after it has cached custom note-type
    /// files once per type, avoiding a disk read for every note in large charts.
    pub fn from_chart_with_custom_data(
        note: &ChartNote,
        sustain_step_crochet: f32,
        custom_note_type_data: Option<&str>,
    ) -> Self {
        let mut runtime_note = Self::from_chart_base(note, sustain_step_crochet);
        runtime_note.apply_note_type_builtin_defaults();
        if let Some(raw) = custom_note_type_data {
            runtime_note.apply_custom_note_type_data(raw);
        }
        runtime_note
    }

    fn from_chart_base(note: &ChartNote, sustain_step_crochet: f32) -> Self {
        Self {
            strumTime: note.strumTime,
            noteData: note.noteData % 4,
            mustPress: note.mustPress,
            sustainLength: note.sustainLength.max(0.0),
            sustainStepCrochet: if sustain_step_crochet.is_finite() && sustain_step_crochet > 0.0 {
                sustain_step_crochet
            } else {
                150.0
            },
            sustainTicksProcessed: 0,
            noteType: note.noteType.clone(),
            animSuffix: if note.altAnim {
                "-alt".to_string()
            } else {
                String::new()
            },
            gfNote: note.gfNote,
            noAnimation: false,
            noMissAnimation: false,
            hitCausesMiss: false,
            ignoreNote: false,
            lowPriority: false,
            hitHealth: 0.02,
            missHealth: 0.0475,
            sustainMissHealth: 0.0475,
            noteSplashDisabled: false,
            isSustainNote: false,
            canBeHit: false,
            tooLate: false,
            wasGoodHit: false,
            hitByOpponent: false,
            missed: false,
            holding: false,
            sustainBroken: false,
            sustainHitUntil: f32::NEG_INFINITY,
            x: 0.0,
            y: 0.0,
            alpha: 1.0,
            multAlpha: 1.0,
            scale: PSYCH_NOTE_SCALE,
            scale_x: PSYCH_NOTE_SCALE,
            scale_y: PSYCH_NOTE_SCALE,
        }
    }

    /// Psych loads notes with a 0.7 sprite scale and switches pixel stages to
    /// daPixelZoom (6) through setGraphicSize(width * daPixelZoom).
    pub fn apply_stage_scale(&mut self, is_pixel_stage: bool) {
        let scale = if is_pixel_stage {
            PIXEL_ZOOM
        } else {
            PSYCH_NOTE_SCALE
        };
        self.scale = scale;
        self.scale_x = scale;
        self.scale_y = scale;
    }

    /// Mirrors Psych Note.set_noteType() for built-in note types and the
    /// data-only custom_notetypes/<name>.txt format. Lua/HScript hooks remain
    /// outside this runtime's current scripting scope.
    fn apply_note_type_builtin_defaults(&mut self) {
        match self.noteType.as_str() {
            "Alt Animation" => self.animSuffix = "-alt".to_string(),
            "Hurt Note" => {
                self.ignoreNote = self.mustPress;
                self.lowPriority = true;
                self.missHealth = 0.1;
                self.sustainMissHealth = 0.25;
                self.hitCausesMiss = true;
            }
            "No Animation" => {
                self.noAnimation = true;
                self.noMissAnimation = true;
            }
            "GF Sing" => self.gfNote = true,
            _ => {}
        }
    }

    fn apply_note_type_defaults(&mut self) {
        self.apply_note_type_builtin_defaults();

        let name = self.noteType.trim();
        if name.len() > 1
            && name != "."
            && name != ".."
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || " -_.".contains(c))
        {
            let path = format!("assets/custom_notetypes/{name}.txt");
            if let Ok(raw) = mod_support::read_asset_text(path) {
                self.apply_custom_note_type_data(&raw);
            }
        }
    }

    fn apply_custom_note_type_data(&mut self, raw: &str) {
        for raw_line in raw.lines() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let Some((key, raw_value)) = line.split_once(':').or_else(|| line.split_once('='))
            else {
                continue;
            };
            let key = key.trim();
            let value = raw_value.trim();
            let value = value.trim_matches(|c| c == '"' || c == '\'');

            match key {
                "hitHealth" => {
                    if let Ok(parsed) = value.parse::<f32>() {
                        if parsed.is_finite() {
                            self.hitHealth = parsed;
                        }
                    }
                }
                "missHealth" => {
                    if let Ok(parsed) = value.parse::<f32>() {
                        if parsed.is_finite() {
                            self.missHealth = parsed;
                            self.sustainMissHealth = parsed;
                        }
                    }
                }
                "animSuffix" => self.animSuffix = value.to_string(),
                "gfNote" => {
                    if let Some(parsed) = parse_note_type_bool(value) {
                        self.gfNote = parsed;
                    }
                }
                "noAnimation" => {
                    if let Some(parsed) = parse_note_type_bool(value) {
                        self.noAnimation = parsed;
                    }
                }
                "noMissAnimation" => {
                    if let Some(parsed) = parse_note_type_bool(value) {
                        self.noMissAnimation = parsed;
                    }
                }
                "hitCausesMiss" => {
                    if let Some(parsed) = parse_note_type_bool(value) {
                        self.hitCausesMiss = parsed;
                    }
                }
                "ignoreNote" => {
                    if let Some(parsed) = parse_note_type_bool(value) {
                        self.ignoreNote = parsed;
                    }
                }
                "lowPriority" => {
                    if let Some(parsed) = parse_note_type_bool(value) {
                        self.lowPriority = parsed;
                    }
                }
                "noteSplashData.disabled" => {
                    if let Some(parsed) = parse_note_type_bool(value) {
                        self.noteSplashDisabled = parsed;
                    }
                }
                "noteType" | "extraData" => {}
                _ => {}
            }
        }
    }

    /// Keep the note head aligned to the live receptor position, including
    /// custom/modchart receptor movement.
    pub fn follow_receptor(&mut self, receptor: &StrumNote) {
        self.x = receptor.x;
    }
    pub fn sustainEndTime(&self) -> f32 {
        self.strumTime + self.sustainLength
    }

    /// Psych HX generates round(sustainLength / stepCrochet) child notes.
    pub fn sustainTickCount(&self) -> usize {
        if self.sustainLength <= 0.0 || !self.sustainLength.is_finite() {
            return 0;
        }
        (self.sustainLength / self.sustainStepCrochet.max(1.0))
            .round()
            .max(0.0) as usize
    }

    /// Judges any sustain children whose Psych hit window is currently open.
    /// Returns (health-giving hits, missed ticks, hit-causes-miss ticks).
    pub fn process_sustain_ticks(
        &mut self,
        song_position: f32,
        safe_zone_offset: f32,
        lane_held: bool,
        guitar_hero_sustains: bool,
    ) -> (usize, usize, usize) {
        if !self.mustPress
            || !self.wasGoodHit
            || self.missed
            || self.sustainBroken
            || self.sustainLength <= 0.0
        {
            return (0, 0, 0);
        }

        let tick_count = self.sustainTickCount();
        let mut health_hits = 0;
        let mut missed_ticks = 0;
        let mut hit_causes_miss_ticks = 0;

        while self.sustainTicksProcessed < tick_count {
            let tick_time =
                self.strumTime + self.sustainStepCrochet * self.sustainTicksProcessed as f32;
            let can_be_hit = tick_time > song_position - safe_zone_offset
                && tick_time < song_position + safe_zone_offset;

            if can_be_hit {
                if !lane_held {
                    break;
                }

                self.sustainTicksProcessed += 1;
                self.sustainHitUntil = self.sustainHitUntil.max(tick_time);
                if self.hitCausesMiss {
                    hit_causes_miss_ticks += 1;
                } else if !guitar_hero_sustains {
                    health_hits += 1;
                }
            } else if tick_time <= song_position - safe_zone_offset {
                self.sustainTicksProcessed += 1;
                if !self.ignoreNote {
                    missed_ticks += 1;
                    if guitar_hero_sustains {
                        self.sustainBroken = true;
                        break;
                    }
                }
            } else {
                break;
            }
        }

        (health_hits, missed_ticks, hit_causes_miss_ticks)
    }

    /// Opponent sustain children are hit automatically as their chart time
    /// reaches the conductor. They never affect the player's health or score.
    pub fn process_opponent_sustain_ticks(&mut self, song_position: f32) -> usize {
        if self.mustPress || !self.wasGoodHit || self.missed || self.sustainLength <= 0.0 {
            return 0;
        }

        let tick_count = self.sustainTickCount();
        let mut hit_ticks = 0;

        while self.sustainTicksProcessed < tick_count {
            let tick_time =
                self.strumTime + self.sustainStepCrochet * self.sustainTicksProcessed as f32;
            if tick_time > song_position + 0.01 {
                break;
            }

            self.sustainTicksProcessed += 1;
            self.sustainHitUntil = self.sustainHitUntil.max(tick_time);
            hit_ticks += 1;
        }

        hit_ticks
    }

    pub fn updateTiming(&mut self, songPosition: f32, safeZoneOffset: f32) {
        self.canBeHit = self.mustPress
            && !self.wasGoodHit
            && self.strumTime > songPosition - safeZoneOffset
            && self.strumTime < songPosition + safeZoneOffset;

        self.tooLate = self.mustPress
            && !self.wasGoodHit
            && !self.missed
            && self.strumTime < songPosition - safeZoneOffset;
    }

    pub fn screenY(&self, songPosition: f32, strumY: f32, songSpeed: f32, downScroll: bool) -> f32 {
        let distance = (songPosition - self.strumTime) * NOTE_SCROLL_MULTIPLIER * songSpeed;
        if downScroll {
            strumY + distance
        } else {
            strumY - distance
        }
    }

    pub fn visible_on_screen(&self, screen_height: f32, margin: f32) -> bool {
        if self.y > -margin && self.y < screen_height + margin {
            return true;
        }

        let sustain_distance = self.sustainLength * NOTE_SCROLL_MULTIPLIER;
        let min_y = self.y - sustain_distance;
        let max_y = self.y + sustain_distance;
        max_y > -margin && min_y < screen_height + margin
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        texture: &Texture2D,
        pixelTexture: Option<&Texture2D>,
        pixelEndTexture: Option<&Texture2D>,
        atlas: &NoteAtlas,
        isPixelStage: bool,
        downScroll: bool,
        songSpeed: f32,
        stepCrochet: f32,
        songPosition: f32,
        strumY: f32,
        sideAlpha: f32,
        tint: Color,
    ) {
        let alpha = (if self.tooLate {
            self.alpha.min(0.3)
        } else {
            self.alpha
        }) * self.multAlpha.clamp(0.0, 1.0)
            * sideAlpha.clamp(0.0, 1.0);
        if alpha <= 0.0 {
            return;
        }

        let lane = self.noteData.min(3);

        if isPixelStage && let Some(pixel) = pixelTexture {
            if self.sustainLength > 0.0
                && let Some(pixelEnds) = pixelEndTexture
            {
                // Psych loads both Pixel hold-piece and hold-end frames from
                // NOTE_assetsENDS.png (row 0 = body, row 1 = cap).
                draw_pixel_sustain(
                    pixelEnds,
                    lane,
                    self.x,
                    self.strumTime,
                    songPosition,
                    strumY,
                    self.sustainHitUntil,
                    self.sustainLength,
                    songSpeed,
                    stepCrochet,
                    self.scale_x,
                    self.scale_y,
                    downScroll,
                    alpha,
                    tint,
                );
            }

            // In Psych, the head note is consumed on hit; its sustain tail
            // continues independently until the hold reaches its end.
            if !self.wasGoodHit {
                let frame_width = pixel.width() / 4.0;
                let frame_height = pixel.height() / 5.0;
                let draw_width = frame_width * self.scale_x;
                let draw_height = frame_height * self.scale_y;
                draw_pixel_grid_frame(
                    pixel,
                    lane + 4,
                    4,
                    5,
                    self.x + (NOTE_SWAG_WIDTH - draw_width) * 0.5,
                    self.y + (NOTE_SWAG_WIDTH - draw_height) * 0.5,
                    draw_width,
                    draw_height,
                    alpha,
                    false,
                    0.0,
                    tint,
                );
            }
            return;
        }

        if self.sustainLength > 0.0 {
            draw_sustain_atlas(
                texture,
                atlas,
                lane,
                self.x,
                self.strumTime,
                songPosition,
                strumY,
                self.sustainHitUntil,
                self.sustainLength,
                songSpeed,
                stepCrochet,
                self.scale_x,
                self.scale_y,
                downScroll,
                alpha,
                tint,
            );
        }

        if !self.wasGoodHit
            && let Some(frame) = atlas.frame(LANE_COLORS[lane], 0)
        {
            draw_atlas_frame(
                texture,
                frame,
                self.x,
                self.y,
                NOTE_SWAG_WIDTH,
                NOTE_SWAG_WIDTH,
                self.scale_x,
                self.scale_y,
                alpha,
                false,
                0.0,
                tint,
            );
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct SustainClipRegion {
    source_y: f32,
    source_height: f32,
    destination_y: f32,
}

/// Mirrors Psych's clipToStrumNote(): the cut line is the receptor's center,
/// not its upper/lower edge. None means the already-hit segment has passed
/// completely beyond the receptor and is no longer visible.
fn sustain_clip_region(
    y: f32,
    frame_height: f32,
    scale_y: f32,
    center_y: f32,
    down_scroll: bool,
) -> Option<SustainClipRegion> {
    let frame_height = frame_height.max(1.0);
    let scale_y = scale_y.max(0.001);
    let sprite_height = frame_height * scale_y;

    if down_scroll {
        if y + sprite_height <= center_y {
            return Some(SustainClipRegion {
                source_y: 0.0,
                source_height: frame_height,
                destination_y: y,
            });
        }
        if y >= center_y {
            return None;
        }

        // Psych flips sustain sprites on downscroll and keeps the source's
        // lower section so the visible part ends precisely at receptor center.
        let visible_height = ((center_y - y) / scale_y).clamp(0.0, frame_height);
        if visible_height <= 0.0 {
            return None;
        }

        Some(SustainClipRegion {
            source_y: frame_height - visible_height,
            source_height: visible_height,
            destination_y: y,
        })
    } else {
        if y >= center_y {
            return Some(SustainClipRegion {
                source_y: 0.0,
                source_height: frame_height,
                destination_y: y,
            });
        }
        if y + sprite_height <= center_y {
            return None;
        }

        // Upscroll crops from the top of the sprite and starts at centerY.
        let crop_top = ((center_y - y) / scale_y).clamp(0.0, frame_height);
        let visible_height = frame_height - crop_top;
        if visible_height <= 0.0 {
            return None;
        }

        Some(SustainClipRegion {
            source_y: crop_top,
            source_height: visible_height,
            destination_y: center_y,
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_atlas_sustain_frame(
    texture: &Texture2D,
    frame: &AtlasFrame,
    x: f32,
    y: f32,
    scale_x: f32,
    scale_y: f32,
    alpha: f32,
    down_scroll: bool,
    center_y: f32,
    clip: bool,
    tint: Color,
) {
    let Some(region) = (if clip {
        sustain_clip_region(y, frame.source.h, scale_y, center_y, down_scroll)
    } else {
        Some(SustainClipRegion {
            source_y: 0.0,
            source_height: frame.source.h,
            destination_y: y,
        })
    }) else {
        return;
    };

    let source = Rect::new(
        frame.source.x,
        frame.source.y + region.source_y,
        frame.source.w,
        region.source_height,
    );
    let frame_width = frame.frame_width.max(frame.source.w);
    let draw_x = x + (NOTE_SWAG_WIDTH - frame_width * scale_x) * 0.5 - frame.frame_x * scale_x;

    draw_texture_ex(
        texture,
        draw_x,
        region.destination_y,
        Color::new(tint.r, tint.g, tint.b, tint.a * alpha),
        DrawTextureParams {
            dest_size: Some(vec2(
                frame.source.w * scale_x,
                region.source_height * scale_y,
            )),
            source: Some(source),
            flip_y: down_scroll,
            ..Default::default()
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_sustain_atlas(
    texture: &Texture2D,
    atlas: &NoteAtlas,
    lane: usize,
    x: f32,
    strum_time: f32,
    song_position: f32,
    strum_y: f32,
    sustain_hit_until: f32,
    sustain_length: f32,
    song_speed: f32,
    step_crochet: f32,
    scale_x: f32,
    scale_y: f32,
    down_scroll: bool,
    alpha: f32,
    tint: Color,
) {
    let color = LANE_COLORS[lane];
    let Some(piece) = atlas.frame(&format!("{color} hold piece"), 0) else {
        return;
    };
    let Some(end) = atlas.frame(&format!("{color} hold end"), 0) else {
        return;
    };

    let speed = song_speed.max(0.01);
    let step_ms = step_crochet.max(1.0);
    // Psych uses round(sustainLength / stepCrochet), then converts the
    // previous tail sprite to a hold piece; only the final tail is hold-end.
    let segment_count = (sustain_length / step_ms).round().max(0.0) as usize;
    if segment_count == 0 {
        return;
    }

    let body_scale_y = (PSYCH_NOTE_SCALE * (step_ms / 100.0) * 1.05 * speed).max(0.001)
        * (scale_y / PSYCH_NOTE_SCALE).max(0.001);
    let center_y = strum_y + NOTE_SWAG_WIDTH * 0.5;

    for segment in 0..segment_count {
        let is_end = segment + 1 == segment_count;
        let frame = if is_end { end } else { piece };
        let scale_y = if is_end { scale_y } else { body_scale_y };
        let segment_time = strum_time + step_ms * segment as f32;
        let distance = (song_position - segment_time) * NOTE_SCROLL_MULTIPLIER * speed;
        let raw_y = if down_scroll {
            strum_y + distance
        } else {
            strum_y - distance
        };
        let sprite_height = frame.frame_height * scale_y;

        // Note.new() gives each sustain child the head's half-height offset.
        // Downscroll then moves it back by its own scaled height - swagWidth/2.
        let sprite_y = if down_scroll {
            raw_y - (sprite_height - NOTE_SWAG_WIDTH * 0.5)
        } else {
            raw_y + NOTE_SWAG_WIDTH * 0.5
        };
        let was_reached = segment_time <= sustain_hit_until + 0.01;

        draw_atlas_sustain_frame(
            texture,
            frame,
            x,
            sprite_y,
            scale_x,
            scale_y,
            alpha * 0.6,
            down_scroll,
            center_y,
            was_reached,
            tint,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_pixel_sustain(
    texture: &Texture2D,
    lane: usize,
    x: f32,
    strum_time: f32,
    song_position: f32,
    strum_y: f32,
    sustain_hit_until: f32,
    sustain_length: f32,
    song_speed: f32,
    step_crochet: f32,
    scale_x: f32,
    scale_y: f32,
    down_scroll: bool,
    alpha: f32,
    tint: Color,
) {
    // Psych uses NOTE_assetsENDS for BOTH sustain body and cap:
    // row 0 contains hold pieces, row 1 contains hold ends.
    let frame_width = texture.width() / 4.0;
    let frame_height = texture.height() / 2.0;
    if frame_width <= 0.0 || frame_height <= 0.0 {
        return;
    }

    let speed = song_speed.max(0.01);
    let step_ms = step_crochet.max(1.0);
    let segment_count = (sustain_length / step_ms).round().max(0.0) as usize;
    if segment_count == 0 {
        return;
    }

    let center_y = strum_y + NOTE_SWAG_WIDTH * 0.5;
    // Psych's pixel auto-adjust makes each hold body span one step distance.
    let body_height = (step_ms * NOTE_SCROLL_MULTIPLIER * speed).max(1.0);
    let scale_factor_y = (scale_y / PIXEL_ZOOM).max(0.001);
    let body_scale_y = (body_height / frame_height) * scale_factor_y;
    let cap_scale_y = scale_y;

    for segment in 0..segment_count {
        let is_end = segment + 1 == segment_count;
        let scale_y = if is_end { cap_scale_y } else { body_scale_y };
        let segment_time = strum_time + step_ms * segment as f32;
        let distance = (song_position - segment_time) * NOTE_SCROLL_MULTIPLIER * speed;
        let raw_y = if down_scroll {
            strum_y + distance
        } else {
            strum_y - distance
        };
        let sprite_height = frame_height * scale_y;

        // Keep Psych's extra 9.5-pixel correction on pixel downscroll.
        let sprite_y = if down_scroll {
            raw_y - PIXEL_ZOOM * 9.5 - (sprite_height - NOTE_SWAG_WIDTH * 0.5)
        } else {
            raw_y + NOTE_SWAG_WIDTH * 0.5
        };
        let was_reached = segment_time <= sustain_hit_until + 0.01;
        let region = if was_reached {
            sustain_clip_region(sprite_y, frame_height, scale_y, center_y, down_scroll)
        } else {
            Some(SustainClipRegion {
                source_y: 0.0,
                source_height: frame_height,
                destination_y: sprite_y,
            })
        };
        let Some(region) = region else {
            continue;
        };

        let source = Rect::new(
            lane as f32 * frame_width,
            (if is_end { frame_height } else { 0.0 }) + region.source_y,
            frame_width,
            region.source_height,
        );
        let dest_width = frame_width * scale_x;
        let dest_height = region.source_height * scale_y;
        let dest_x = x + (NOTE_SWAG_WIDTH - dest_width) * 0.5;
        draw_texture_ex(
            texture,
            dest_x,
            region.destination_y,
            Color::new(tint.r, tint.g, tint.b, tint.a * alpha * 0.6),
            DrawTextureParams {
                dest_size: Some(vec2(dest_width, dest_height)),
                source: Some(source),
                flip_y: down_scroll,
                ..Default::default()
            },
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_pixel_grid_frame(
    texture: &Texture2D,
    index: usize,
    columns: usize,
    rows: usize,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    alpha: f32,
    flip_y: bool,
    angle: f32,
    tint: Color,
) {
    let frame_width = texture.width() / columns as f32;
    let frame_height = texture.height() / rows as f32;
    if frame_width <= 0.0 || frame_height <= 0.0 || index >= columns * rows {
        return;
    }

    let source = Rect::new(
        (index % columns) as f32 * frame_width,
        (index / columns) as f32 * frame_height,
        frame_width,
        frame_height,
    );
    draw_texture_ex(
        texture,
        x,
        y,
        Color::new(tint.r, tint.g, tint.b, tint.a * alpha),
        DrawTextureParams {
            dest_size: Some(vec2(width, height)),
            source: Some(source),
            flip_y,
            rotation: angle.to_radians(),
            ..Default::default()
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_atlas_frame(
    texture: &Texture2D,
    frame: &AtlasFrame,
    box_x: f32,
    box_y: f32,
    box_width: f32,
    box_height: f32,
    scale_x: f32,
    scale_y: f32,
    alpha: f32,
    flip_y: bool,
    angle: f32,
    tint: Color,
) {
    let logical_width = frame.frame_width.max(frame.source.w);
    let logical_height = frame.frame_height.max(frame.source.h);
    let logical_draw_width = logical_width * scale_x;
    let logical_draw_height = logical_height * scale_y;

    // Sparrow's negative frameX/frameY are trim offsets in the original
    // untrimmed sprite. Restore those offsets so press/confirm frames do not
    // jump around as their trimmed rectangles change size.
    let x = box_x + (box_width - logical_draw_width) * 0.5 - frame.frame_x * scale_x;
    let y = box_y + (box_height - logical_draw_height) * 0.5 - frame.frame_y * scale_y;

    draw_texture_ex(
        texture,
        x,
        y,
        Color::new(tint.r, tint.g, tint.b, tint.a * alpha),
        DrawTextureParams {
            dest_size: Some(vec2(frame.source.w * scale_x, frame.source.h * scale_y)),
            source: Some(frame.source),
            flip_y,
            rotation: angle.to_radians(),
            ..Default::default()
        },
    );
}

fn parse_note_type_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrumAnimation {
    Static,
    Pressed,
    Confirm,
}

#[derive(Clone, Debug)]
pub struct StrumNote {
    pub noteData: usize,
    pub player: usize,
    pub x: f32,
    pub y: f32,
    pub alpha: f32,
    pub angle: f32,
    pub direction: f32,
    pub downScroll: bool,
    pub animation: StrumAnimation,
    pub animationElapsed: f32,
    pub animationDuration: f32,
    /// Psych exposes the receptor's FlxSprite scale to Lua. Non-pixel stages
    /// start at 0.7 and pixel stages at daPixelZoom (6).
    pub scale_x: f32,
    pub scale_y: f32,
}

impl StrumNote {
    pub fn new(
        noteData: usize,
        player: usize,
        screen_width: f32,
        screen_height: f32,
        downScroll: bool,
    ) -> Self {
        let lane = noteData.min(3);
        let strumLineX = STRUM_X;
        let strumLineY = if downScroll {
            screen_height - 150.0
        } else {
            50.0
        };

        Self {
            noteData: lane,
            player,
            x: strumLineX
                + if player == 1 { screen_width / 2.0 } else { 0.0 }
                + NOTE_SWAG_WIDTH * lane as f32,
            y: strumLineY,
            alpha: 1.0,
            angle: 0.0,
            direction: 90.0,
            downScroll,
            animation: StrumAnimation::Static,
            animationElapsed: 0.0,
            animationDuration: 0.0,
            scale_x: PSYCH_NOTE_SCALE,
            scale_y: PSYCH_NOTE_SCALE,
        }
    }

    /// Mirrors StrumNote.hx's setGraphicSize(width * daPixelZoom) for pixel
    /// stages. Non-pixel receptors keep Note.swagWidth's 0.7 scale.
    pub fn apply_stage_scale(&mut self, is_pixel_stage: bool) {
        let scale = if is_pixel_stage {
            PIXEL_ZOOM
        } else {
            PSYCH_NOTE_SCALE
        };
        self.scale_x = scale;
        self.scale_y = scale;
    }

    pub fn apply_layout_preferences(
        &mut self,
        screen_width: f32,
        middle_scroll: bool,
        opponent_strums: bool,
        opponent_play: bool,
    ) {
        let controlled_player = if opponent_play { 0 } else { 1 };
        let is_controlled_player = self.player == controlled_player;
        let is_opponent_player = !is_controlled_player;

        if middle_scroll {
            let lane = self.noteData.min(3) as f32;
            self.x = STRUM_X_MIDDLESCROLL + NOTE_SWAG_WIDTH * lane;
            if is_controlled_player {
                // Keep the side controlled by the user centered, including Play as Opponent.
                self.x += screen_width * 0.5;
            } else {
                // Keep the automatic side split at the far left and right.
                self.x += 310.0;
                if self.noteData > 1 {
                    self.x += screen_width * 0.5 + 25.0;
                }
            }
        }

        if is_opponent_player {
            self.alpha = if opponent_strums {
                if middle_scroll { 0.35 } else { 1.0 }
            } else {
                0.0
            };
        } else {
            self.alpha = 1.0;
        }
    }

    fn play(&mut self, animation: StrumAnimation, isPixelStage: bool) {
        if self.animation == animation {
            return;
        }
        self.animation = animation;
        self.animationElapsed = 0.0;
        self.animationDuration = match animation {
            StrumAnimation::Static => 0.0,
            StrumAnimation::Pressed if isPixelStage => 2.0 / 12.0,
            StrumAnimation::Confirm if isPixelStage && self.noteData == 2 => 2.0 / 12.0,
            StrumAnimation::Confirm if isPixelStage => 2.0 / 24.0,
            StrumAnimation::Pressed | StrumAnimation::Confirm => STRUM_ANIMATION_SECONDS,
        };
    }

    pub fn update(&mut self, elapsed: f32, held: bool, isPixelStage: bool) {
        if self.animation == StrumAnimation::Confirm {
            self.animationElapsed += elapsed;
            if self.animationElapsed >= self.animationDuration {
                self.play(
                    if held {
                        StrumAnimation::Pressed
                    } else {
                        StrumAnimation::Static
                    },
                    isPixelStage,
                );
            }
            return;
        }

        if held {
            self.play(StrumAnimation::Pressed, isPixelStage);
            if self.animation == StrumAnimation::Pressed {
                self.animationElapsed += elapsed;
            }
        } else {
            self.play(StrumAnimation::Static, isPixelStage);
        }
    }

    pub fn press(&mut self, confirm: bool, isPixelStage: bool) {
        self.play(
            if confirm {
                StrumAnimation::Confirm
            } else {
                StrumAnimation::Pressed
            },
            isPixelStage,
        );
    }

    pub fn draw(
        &self,
        texture: &Texture2D,
        pixelTexture: Option<&Texture2D>,
        atlas: &NoteAtlas,
        isPixelStage: bool,
    ) {
        let lane = self.noteData.min(3);

        if isPixelStage && let Some(pixel) = pixelTexture {
            let frame_index = match self.animation {
                StrumAnimation::Static => lane,
                StrumAnimation::Pressed => {
                    let frame = ((self.animationElapsed * 12.0).floor() as usize).min(1);
                    lane + 4 + frame * 4
                }
                StrumAnimation::Confirm => {
                    let fps = if lane == 2 { 12.0 } else { 24.0 };
                    let frame = ((self.animationElapsed * fps).floor() as usize).min(1);
                    lane + 12 + frame * 4
                }
            };

            let frame_width = pixel.width() / 4.0;
            let frame_height = pixel.height() / 5.0;
            let draw_width = frame_width * self.scale_x;
            let draw_height = frame_height * self.scale_y;
            draw_pixel_grid_frame(
                pixel,
                frame_index,
                4,
                5,
                self.x + (NOTE_SWAG_WIDTH - draw_width) * 0.5,
                self.y + (NOTE_SWAG_WIDTH - draw_height) * 0.5,
                draw_width,
                draw_height,
                self.alpha,
                false,
                self.angle,
                crate::objects::note_color::white(),
            );
            return;
        }

        let direction = LANE_DIRECTIONS[lane];
        let prefix = match self.animation {
            StrumAnimation::Static => format!("arrow{}", direction.to_uppercase()),
            StrumAnimation::Pressed => format!("{direction} press"),
            StrumAnimation::Confirm => format!("{direction} confirm"),
        };
        let frames = atlas.frames_by_prefix(&prefix);
        if frames.is_empty() {
            return;
        }

        let frame_index = if self.animation == StrumAnimation::Static {
            0
        } else {
            ((self.animationElapsed * 24.0).floor() as usize).min(frames.len() - 1)
        };

        draw_atlas_frame(
            texture,
            frames[frame_index],
            self.x,
            self.y,
            NOTE_SWAG_WIDTH,
            NOTE_SWAG_WIDTH,
            self.scale_x,
            self.scale_y,
            self.alpha,
            false,
            self.angle,
            crate::objects::note_color::white(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{Note, StrumAnimation, StrumNote, sustain_clip_region};
    use crate::backend::song::ChartNote;

    fn chart_note() -> ChartNote {
        ChartNote {
            strumTime: 1000.0,
            noteData: 2,
            mustPress: true,
            sustainLength: 250.0,
            noteType: String::new(),
            altAnim: false,
            gfNote: false,
        }
    }

    #[test]
    fn chart_note_keeps_lane_and_sustain_properties() {
        let note = Note::from_chart(&chart_note(), 150.0);
        assert_eq!(note.noteData, 2);
        assert_eq!(note.sustainLength, 250.0);
        assert!(!note.wasGoodHit);
    }
    #[test]
    fn psych_builtin_note_types_apply_their_runtime_properties() {
        let mut chart = chart_note();
        chart.noteType = "Alt Animation".to_string();
        assert_eq!(Note::from_chart(&chart, 150.0).animSuffix, "-alt");

        chart.noteType = "GF Sing".to_string();
        assert!(Note::from_chart(&chart, 150.0).gfNote);

        chart.noteType = "No Animation".to_string();
        let no_animation = Note::from_chart(&chart, 150.0);
        assert!(no_animation.noAnimation);
        assert!(no_animation.noMissAnimation);

        chart.noteType = "Hurt Note".to_string();
        chart.mustPress = true;
        let hurt_player = Note::from_chart(&chart, 150.0);
        assert!(hurt_player.ignoreNote);
        assert!(hurt_player.hitCausesMiss);
        assert!(hurt_player.lowPriority);
        assert_eq!(hurt_player.missHealth, 0.1);
        assert_eq!(hurt_player.sustainMissHealth, 0.25);

        chart.mustPress = false;
        let hurt_opponent = Note::from_chart(&chart, 150.0);
        assert!(!hurt_opponent.ignoreNote);
        assert!(hurt_opponent.hitCausesMiss);
    }

    #[test]
    fn custom_note_type_properties_accept_colon_and_equals_syntax() {
        let note = Note::from_chart_with_custom_data(
            &chart_note(),
            150.0,
            Some(
                "hitHealth: 0.05\nmissHealth=0.12\nanimSuffix: '-alt2'\ngfNote=true\nnoAnimation: true\nnoteSplashData.disabled: true\nextraData.value: 7",
            ),
        );
        assert_eq!(note.hitHealth, 0.05);
        assert_eq!(note.missHealth, 0.12);
        assert_eq!(note.sustainMissHealth, 0.12);
        assert_eq!(note.animSuffix, "-alt2");
        assert!(note.gfNote);
        assert!(note.noAnimation);
        assert!(note.noteSplashDisabled);
    }

    #[test]
    fn falling_note_tracks_the_live_receptor_x() {
        let mut note = Note::from_chart(&chart_note(), 150.0);
        let mut receptor = StrumNote::new(2, 1, 1280.0, 720.0, false);
        receptor.x = 421.5;
        note.follow_receptor(&receptor);
        assert_eq!(note.x, 421.5);
        receptor.x = 777.0;
        note.follow_receptor(&receptor);
        assert_eq!(note.x, 777.0);
    }

    #[test]
    fn psych_sustain_tick_count_uses_rounded_step_crochet() {
        let mut chart = chart_note();
        chart.sustainLength = 250.0;
        let note = Note::from_chart(&chart, 150.0);
        assert_eq!(note.sustainTickCount(), 2);
    }

    #[test]
    fn guitar_hero_sustains_do_not_restore_health_per_tick() {
        let mut chart = chart_note();
        chart.sustainLength = 300.0;
        let mut note = Note::from_chart(&chart, 150.0);
        note.wasGoodHit = true;
        let (health_hits, misses, hit_misses) =
            note.process_sustain_ticks(1000.0, 166.0, true, true);
        assert_eq!(health_hits, 0);
        assert_eq!(misses, 0);
        assert_eq!(hit_misses, 0);
        assert_eq!(note.sustainTicksProcessed, 2);
    }

    #[test]
    fn disabled_guitar_hero_sustains_restore_health_for_each_hit_tick() {
        let mut chart = chart_note();
        chart.sustainLength = 300.0;
        let mut note = Note::from_chart(&chart, 150.0);
        note.wasGoodHit = true;
        let (health_hits, misses, hit_misses) =
            note.process_sustain_ticks(1000.0, 166.0, true, false);
        assert_eq!(health_hits, 2);
        assert_eq!(misses, 0);
        assert_eq!(hit_misses, 0);
        assert_eq!(note.sustainTicksProcessed, 2);
    }

    #[test]
    fn sustain_ticks_wait_for_the_lane_to_be_held() {
        let mut chart = chart_note();
        chart.sustainLength = 300.0;
        let mut note = Note::from_chart(&chart, 150.0);
        note.wasGoodHit = true;
        let (health_hits, misses, hit_misses) =
            note.process_sustain_ticks(1000.0, 166.0, false, false);
        assert_eq!(health_hits, 0);
        assert_eq!(misses, 0);
        assert_eq!(hit_misses, 0);
        assert_eq!(note.sustainTicksProcessed, 0);
    }

    #[test]
    fn hurt_sustain_notes_never_restore_health() {
        let mut chart = chart_note();
        chart.sustainLength = 300.0;
        chart.noteType = "Hurt Note".to_string();
        let mut note = Note::from_chart(&chart, 150.0);
        note.wasGoodHit = true;
        let (health_hits, misses, hit_misses) =
            note.process_sustain_ticks(1000.0, 166.0, true, false);
        assert_eq!(health_hits, 0);
        assert_eq!(misses, 0);
        assert_eq!(hit_misses, 2);
    }

    #[test]
    fn psych_sustain_clip_cuts_at_receptor_center_on_upscroll() {
        let clip = sustain_clip_region(40.0, 20.0, 1.0, 50.0, false).unwrap();
        assert!((clip.source_y - 10.0).abs() < 0.001);
        assert!((clip.source_height - 10.0).abs() < 0.001);
        assert!((clip.destination_y - 50.0).abs() < 0.001);
    }

    #[test]
    fn psych_sustain_clip_cuts_at_receptor_center_on_downscroll() {
        let clip = sustain_clip_region(40.0, 20.0, 1.0, 50.0, true).unwrap();
        assert!((clip.source_y - 10.0).abs() < 0.001);
        assert!((clip.source_height - 10.0).abs() < 0.001);
        assert!((clip.destination_y - 40.0).abs() < 0.001);
    }

    #[test]
    fn sustain_clip_does_not_draw_fully_passed_segments() {
        assert!(sustain_clip_region(20.0, 20.0, 1.0, 50.0, false).is_none());
        assert!(sustain_clip_region(50.0, 20.0, 1.0, 50.0, true).is_none());
    }

    #[test]
    fn middle_scroll_receptors_match_psych_four_lane_split() {
        let expected_opponent = [32.0, 144.0, 921.0, 1033.0];
        let expected_player = [362.0, 474.0, 586.0, 698.0];
        for lane in 0..4 {
            let mut opponent = StrumNote::new(lane, 0, 1280.0, 720.0, false);
            opponent.apply_layout_preferences(1280.0, true, true, false);
            assert!(
                (opponent.x - expected_opponent[lane]).abs() < 0.001,
                "opponent lane {lane}: {}",
                opponent.x
            );
            let mut player = StrumNote::new(lane, 1, 1280.0, 720.0, false);
            player.apply_layout_preferences(1280.0, true, true, false);
            assert!(
                (player.x - expected_player[lane]).abs() < 0.001,
                "player lane {lane}: {}",
                player.x
            );
        }
    }
    #[test]
    fn opponent_play_middlescroll_centers_controlled_opponent_notes() {
        let expected_opponent = [32.0, 144.0, 921.0, 1033.0];
        let expected_controlled = [362.0, 474.0, 586.0, 698.0];

        for lane in 0..4 {
            let mut controlled = StrumNote::new(lane, 0, 1280.0, 720.0, false);
            controlled.apply_layout_preferences(1280.0, true, true, true);
            assert!(
                (controlled.x - expected_controlled[lane]).abs() < 0.001,
                "controlled opponent lane {lane}: {}",
                controlled.x
            );
            assert_eq!(controlled.alpha, 1.0);

            let mut automatic = StrumNote::new(lane, 1, 1280.0, 720.0, false);
            automatic.apply_layout_preferences(1280.0, true, true, true);
            assert!(
                (automatic.x - expected_opponent[lane]).abs() < 0.001,
                "automatic player lane {lane}: {}",
                automatic.x
            );
            assert!((automatic.alpha - 0.35).abs() < 0.001);

            let mut hidden_automatic = StrumNote::new(lane, 1, 1280.0, 720.0, false);
            hidden_automatic.apply_layout_preferences(1280.0, true, false, true);
            assert_eq!(hidden_automatic.alpha, 0.0);
        }
    }

    #[test]
    fn normal_receptors_keep_their_original_positions() {
        let opponent = StrumNote::new(2, 0, 1280.0, 720.0, false);
        let player = StrumNote::new(2, 1, 1280.0, 720.0, false);
        assert!((opponent.x - (42.0 + 2.0 * 112.0)).abs() < 0.001);
        assert!((player.x - (42.0 + 640.0 + 2.0 * 112.0)).abs() < 0.001);
    }
    #[test]
    fn receptor_plays_confirm_then_returns_to_static() {
        let mut strum = StrumNote::new(0, 1, 1280.0, 720.0, false);
        strum.press(true, false);
        assert_eq!(strum.animation, StrumAnimation::Confirm);

        strum.update(0.2, false, false);
        assert_eq!(strum.animation, StrumAnimation::Static);
    }

    #[test]
    fn receptor_keeps_pressed_animation_while_lane_is_held() {
        let mut strum = StrumNote::new(1, 1, 1280.0, 720.0, false);
        strum.update(0.05, true, false);
        assert_eq!(strum.animation, StrumAnimation::Pressed);

        strum.update(0.05, false, false);
        assert_eq!(strum.animation, StrumAnimation::Static);
    }

    #[test]
    fn opponent_sustain_ticks_are_autoplayed_at_their_chart_times() {
        let mut chart = chart_note();
        chart.mustPress = false;
        chart.sustainLength = 300.0;
        let mut note = Note::from_chart(&chart, 150.0);
        note.wasGoodHit = true;

        assert_eq!(note.process_opponent_sustain_ticks(1000.0), 1);
        assert_eq!(note.sustainTicksProcessed, 1);
        assert_eq!(note.sustainHitUntil, 1000.0);

        assert_eq!(note.process_opponent_sustain_ticks(1149.0), 0);
        assert_eq!(note.process_opponent_sustain_ticks(1150.0), 1);
        assert_eq!(note.sustainTicksProcessed, 2);
        assert_eq!(note.sustainHitUntil, 1150.0);
    }

    #[test]
    fn player_sustains_are_not_processed_by_opponent_autoplay() {
        let mut chart = chart_note();
        chart.mustPress = true;
        chart.sustainLength = 300.0;
        let mut note = Note::from_chart(&chart, 150.0);
        note.wasGoodHit = true;

        assert_eq!(note.process_opponent_sustain_ticks(2000.0), 0);
        assert_eq!(note.sustainTicksProcessed, 0);
    }
}
