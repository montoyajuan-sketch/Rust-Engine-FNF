#![allow(non_snake_case)]

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use macroquad::prelude::{
    Color, DrawTextureParams, FilterMode, Rect, Texture2D, draw_texture_ex, vec2,
};
use serde_json::Value;

use crate::backend::mod_support;
use crate::objects::flx_animate::FlxAnimateAtlas;
use crate::objects::game_camera::GameCamera;
use crate::objects::note_atlas::{AtlasFrame, NoteAtlas};

#[derive(Clone, Debug)]
enum CharacterFrame {
    Sparrow {
        atlas_index: usize,
        frame: AtlasFrame,
    },
    FlxAnimate {
        frame_index: usize,
    },
}

#[derive(Clone, Debug)]
struct CharacterAtlas {
    texture: Texture2D,
    atlas: NoteAtlas,
}

#[derive(Clone, Debug)]
struct CharacterAnimation {
    frames: Vec<CharacterFrame>,
    fps: f32,
    looped: bool,
    offsets: [f32; 2],
}

#[derive(Clone, Debug)]
pub struct CharacterSprite {
    pub name: String,
    pub world_position: macroquad::math::Vec2,
    /// Character JSON position, retained so alternate forms can reuse the same group origin.
    pub json_position: macroquad::math::Vec2,
    pub scroll_factor: macroquad::math::Vec2,
    pub is_player: bool,
    pub flip_x: bool,
    pub scale: f32,
    /// `healthicon` from the character JSON, used by Psych's HealthIcon.
    pub health_icon: String,
    /// `healthbar_colors` from the character JSON (RGB 0-255).
    pub health_color: [u8; 3],
    /// Optional Psych character variants and audio metadata.
    pub dead_character: Option<String>,
    pub results_character: Option<String>,
    /// Mod that owns this character's JSON and atlases, when explicitly selected.
    pub mod_folder: Option<String>,
    pub sing_duration: f32,
    pub dance_every_num_beats: u32,
    pub hold_timer: f32,
    /// Remaining time for Psych special animations (Hey, Cheer, Hurt, etc.).
    pub special_anim_timer: f32,
    pub special_anim_lock: bool,
    /// Psych's temporary stun flag, writable from Lua.
    pub stunned: bool,
    pub idle_suffix: String,
    pub alpha: f32,
    /// FlxSprite.color tint, exposed to Lua as a packed ARGB integer.
    pub color: Color,
    pub visible: bool,
    atlases: Vec<CharacterAtlas>,
    flx_animate: Option<FlxAnimateAtlas>,
    animations: HashMap<String, CharacterAnimation>,
    current_animation: String,
    current_frame: usize,
    frame_timer: f32,
    animation_finished: bool,
    last_beat: i64,
    dance_right: bool,
}

impl CharacterSprite {
    pub async fn load(
        name: &str,
        group_position: macroquad::math::Vec2,
        is_player: bool,
        scroll_factor: f32,
        antialiasing: bool,
    ) -> Option<Self> {
        Self::load_from_mod(
            name,
            group_position,
            is_player,
            scroll_factor,
            antialiasing,
            None,
        )
        .await
    }

    /// Load a character from its equipped mod first. This keeps character JSON
    /// and its atlas resources tied to the same mod when duplicate IDs exist.
    pub async fn load_from_mod(
        name: &str,
        group_position: macroquad::math::Vec2,
        is_player: bool,
        scroll_factor: f32,
        antialiasing: bool,
        mod_folder: Option<&str>,
    ) -> Option<Self> {
        // Psych Character.changeCharacter() resolves characters/<id>.json
        // and falls back to the shared BF definition only when the JSON itself
        // is missing. Keep the requested character ID for gameplay identity.
        let json_path = mod_support::resolve_asset_path_from_mod(
            Path::new("assets/characters").join(format!("{name}.json")),
            mod_folder,
        );
        let raw = match fs::read_to_string(&json_path) {
            Ok(raw) => raw,
            Err(_) => {
                let fallback = mod_support::resolve_asset_path_from_mod(
                    "assets/characters/bf.json",
                    mod_folder,
                );
                fs::read_to_string(fallback).ok()?
            }
        };
        let value: Value = serde_json::from_str(&raw).ok()?;

        // Psych Paths.getMultiAtlas() accepts comma-separated image names and
        // merges all Sparrow atlases into one animation frame collection.
        // This is required by playable Pico, whose idle/sing/shoot animations
        // are spread across three independent PNG/XML pairs.
        let image_names = image_keys(value["image"].as_str()?);
        if image_names.is_empty() {
            return None;
        }

        // FlxAnimate exports a folder containing Animation.json,
        // spritemap1.json and spritemap1.png instead of a Sparrow/TexturePacker
        // atlas pair. Try that reader first when a single folder is configured.
        let flx_animate = if image_names.len() == 1 {
            FlxAnimateAtlas::load_from_mod(
                image_names[0],
                antialiasing && !value["no_antialiasing"].as_bool().unwrap_or(false),
                mod_folder,
            )
            .await
        } else {
            None
        };

        let mut atlases = Vec::with_capacity(image_names.len());
        if flx_animate.is_none() {
            for image_name in image_names.iter().copied() {
                let image_path = mod_support::resolve_asset_path_from_mod(
                    Path::new("assets/images").join(format!("{image_name}.png")),
                    mod_folder,
                );
                let xml_path = mod_support::resolve_asset_path_from_mod(
                    Path::new("assets/images").join(format!("{image_name}.xml")),
                    mod_folder,
                );
                let json_path = mod_support::resolve_asset_path_from_mod(
                    Path::new("assets/images").join(format!("{image_name}.json")),
                    mod_folder,
                );
                let txt_path = mod_support::resolve_asset_path_from_mod(
                    Path::new("assets/images").join(format!("{image_name}.txt")),
                    mod_folder,
                );

                // Match Psych Paths.getAtlas() resolution order: Sparrow XML,
                // TexturePacker JSON, then SpriteSheetPacker TXT.
                let atlas = if let Ok(xml) = fs::read_to_string(&xml_path) {
                    NoteAtlas::from_xml(&xml)
                } else if let Ok(json) = fs::read_to_string(&json_path) {
                    NoteAtlas::from_texture_packer_json(&json)
                } else if let Ok(txt) = fs::read_to_string(&txt_path) {
                    NoteAtlas::from_packer_txt(&txt)
                } else {
                    if atlases.is_empty() {
                        return None;
                    }
                    continue;
                };

                let Some(image_path) = image_path.to_str() else {
                    if atlases.is_empty() {
                        return None;
                    }
                    continue;
                };
                let Ok(texture) = mod_support::load_texture_from_mod(image_path, mod_folder).await
                else {
                    if atlases.is_empty() {
                        return None;
                    }
                    continue;
                };
                texture.set_filter(
                    if antialiasing && !value["no_antialiasing"].as_bool().unwrap_or(false) {
                        FilterMode::Linear
                    } else {
                        FilterMode::Nearest
                    },
                );
                atlases.push(CharacterAtlas { texture, atlas });
            }
        }
        if flx_animate.is_none() && atlases.is_empty() {
            return None;
        }

        let scale = number(&value, "scale", 1.0).abs().max(0.01);
        // Psych PlayState.startCharacterPos() starts each Character at
        // (0, 0) inside its group, then adds the stage group position and
        // the character JSON's position[] exactly once.
        let json_position = vec2(
            array_number(&value["position"], 0, 0.0),
            array_number(&value["position"], 1, 0.0),
        );
        let position = psych_character_position(group_position, json_position);
        // Character.loadCharacterFile() in Psych reads these two HUD fields
        // from the same character JSON used for animations and positioning.
        let health_icon = health_icon_from_json(&value);
        let health_color = health_color_from_json(&value);
        let dead_character = optional_json_string(&value, "dead_character");
        let results_character = optional_json_string(&value, "results_character");
        let resolved_mod_folder = mod_folder
            .map(str::trim)
            .filter(|folder| !folder.is_empty())
            .map(str::to_string)
            .or_else(|| {
                mod_support::manager().and_then(|manager| manager.mod_folder_for_path(&json_path))
            });
        let json_flip = value["flip_x"].as_bool().unwrap_or(false);
        let flip_x = json_flip != is_player;

        let mut animations = HashMap::new();
        if let Some(entries) = value["animations"].as_array() {
            for entry in entries {
                let Some(anim_name) = entry["anim"].as_str() else {
                    continue;
                };

                let frames: Vec<CharacterFrame>;
                let fps: f32;

                if let Some(flixel_animate) = flx_animate.as_ref() {
                    // Psych's Blazin character JSON uses indices into the
                    // FlxAnimate root timeline, not frame names in a Sparrow
                    // atlas. Preserve those exact timeline frame numbers.
                    let root_frame_count = flixel_animate.frame_count();
                    let indices = entry["indices"].as_array();
                    frames = if let Some(indices) = indices.filter(|v| !v.is_empty()) {
                        indices
                            .iter()
                            .filter_map(Value::as_u64)
                            .map(|index| index as usize)
                            .filter(|index| *index < root_frame_count)
                            .map(|frame_index| CharacterFrame::FlxAnimate { frame_index })
                            .collect()
                    } else {
                        (0..root_frame_count)
                            .map(|frame_index| CharacterFrame::FlxAnimate { frame_index })
                            .collect()
                    };
                    let configured_fps = number(entry, "fps", flixel_animate.framerate());
                    fps = if configured_fps > 0.0 {
                        configured_fps
                    } else {
                        flixel_animate.framerate()
                    };
                } else {
                    let Some(prefix) = entry["name"].as_str() else {
                        continue;
                    };

                    // FlxAtlasFrames.addAtlas() merges all frame lists in the
                    // order specified by json.image. Keep each source atlas
                    // index so multi-atlas playable characters still work.
                    let source_frames: Vec<CharacterFrame> = atlases
                        .iter()
                        .enumerate()
                        .flat_map(|(atlas_index, character_atlas)| {
                            character_atlas
                                .atlas
                                .frames_by_prefix(prefix)
                                .into_iter()
                                .map(move |frame| CharacterFrame::Sparrow {
                                    atlas_index,
                                    frame: frame.clone(),
                                })
                        })
                        .collect();
                    if source_frames.is_empty() {
                        continue;
                    }

                    let indices = entry["indices"].as_array();
                    frames = if let Some(indices) = indices.filter(|v| !v.is_empty()) {
                        indices
                            .iter()
                            .filter_map(Value::as_u64)
                            .filter_map(|index| source_frames.get(index as usize).cloned())
                            .collect()
                    } else {
                        source_frames
                    };
                    fps = number(entry, "fps", 24.0).max(1.0);
                }

                if frames.is_empty() {
                    continue;
                }

                animations.insert(
                    anim_name.to_string(),
                    CharacterAnimation {
                        frames,
                        fps: fps.max(1.0),
                        looped: entry["loop"].as_bool().unwrap_or(false),
                        offsets: [
                            array_number(&entry["offsets"], 0, 0.0),
                            array_number(&entry["offsets"], 1, 0.0),
                        ],
                    },
                );
            }
        }

        if animations.is_empty() {
            return None;
        }

        let default_dance_beats =
            if animations.contains_key("danceLeft") && animations.contains_key("danceRight") {
                1.0
            } else {
                2.0
            };

        let mut sprite = Self {
            name: name.to_string(),
            world_position: position,
            json_position,
            scroll_factor: vec2(scroll_factor, scroll_factor),
            is_player,
            flip_x,
            scale,
            health_icon,
            health_color,
            dead_character,
            results_character,
            mod_folder: resolved_mod_folder,
            sing_duration: number(&value, "sing_duration", 4.0).max(0.1),
            dance_every_num_beats: number(&value, "dance_every_num_beats", default_dance_beats)
                .max(1.0) as u32,
            hold_timer: 0.0,
            special_anim_timer: 0.0,
            special_anim_lock: false,
            stunned: false,
            idle_suffix: String::new(),
            alpha: 1.0,
            color: Color::new(1.0, 1.0, 1.0, 1.0),
            visible: true,
            atlases,
            flx_animate,
            animations,
            current_animation: String::new(),
            current_frame: 0,
            frame_timer: 0.0,
            animation_finished: false,
            last_beat: -1,
            dance_right: false,
        };

        if !sprite.play_animation("danceLeft") && !sprite.play_animation("idle") {
            let first = sprite.animations.keys().next()?.clone();
            sprite.play_animation(&first);
        }
        Some(sprite)
    }

    pub fn has_animation(&self, animation: &str) -> bool {
        self.animations.contains_key(animation)
    }

    /// Psych `Character.addOffset(name, x, y)` replaces the animation offset.
    pub fn add_offset(&mut self, animation: &str, x: f32, y: f32) -> bool {
        if let Some(animation) = self.animations.get_mut(animation) {
            animation.offsets = [x, y];
            true
        } else {
            false
        }
    }

    /// Mirrors Character.playAnim(name, Force, Reversed, Frame) in Psych.
    /// Normal state changes do not restart an animation already playing;
    /// note hits pass force=true so repeated directions always replay from 0.
    pub fn play_animation(&mut self, animation: &str) -> bool {
        self.play_animation_with_force(animation, false)
    }

    pub fn play_animation_with_force(&mut self, animation: &str, force: bool) -> bool {
        if !self.animations.contains_key(animation) {
            return false;
        }
        if should_keep_current_animation(
            &self.current_animation,
            animation,
            self.animation_finished,
            force,
        ) {
            return true;
        }
        self.current_animation = animation.to_string();
        self.current_frame = 0;
        self.frame_timer = 0.0;
        self.animation_finished = false;
        // Psych Character.playAnim() does not reset holdTimer. The player
        // controller and opponent timeout own that timer independently.
        true
    }

    pub fn sing(&mut self, lane: usize, miss: bool) {
        self.sing_with_suffix(lane, miss, "");
    }

    pub fn sing_with_suffix(&mut self, lane: usize, miss: bool, suffix: &str) {
        // Psych PlayState.goodNoteHit() and opponentNoteHit() reset holdTimer
        // on every note (including each sustain child).
        reset_sing_hold_timer(&mut self.hold_timer);

        // Note hits still register in PlayState, but their lower-priority
        // sing/AltSing animation cannot replace an active special animation.
        if special_animation_is_active(self.special_anim_timer, self.special_anim_lock) {
            return;
        }

        const DIRECTIONS: [&str; 4] = ["LEFT", "DOWN", "UP", "RIGHT"];
        let direction = DIRECTIONS[lane.min(3)];
        let miss_suffix = if miss { "miss" } else { "" };
        let animation = format!("sing{direction}{miss_suffix}{suffix}");
        self.play_animation_with_force(&animation, true);
    }

    /// Play a named Psych special animation and keep beat dancing from
    /// interrupting it for the requested duration.
    pub fn play_special_animation(&mut self, animation: &str, duration: f32) -> bool {
        if !self.play_animation_with_force(animation, true) {
            return false;
        }
        self.hold_timer = 0.0;
        self.special_anim_timer = duration.max(0.0);
        self.special_anim_lock = false;
        true
    }

    /// Play Animation event: hold the special-animation state until its
    /// non-looping animation completes, just like Psych's specialAnim flag.
    pub fn play_script_animation(&mut self, animation: &str) -> bool {
        if !self.play_animation_with_force(animation, true) {
            return false;
        }
        self.hold_timer = 0.0;
        self.special_anim_timer = 0.0;
        self.special_anim_lock = true;
        true
    }

    /// Mirrors Psych's Alt Idle Animation event. The suffix is used whenever
    /// dance()/playerDance() recalculates the character's idle animation.
    pub fn set_idle_suffix(&mut self, suffix: &str) {
        self.idle_suffix = suffix.to_string();
    }

    /// Mirrors Psych PlayState.playerDance(): a player returns to dance only
    /// after the sing hold duration has elapsed and no lane is still held.
    pub fn player_dance(&mut self, any_lane_held: bool, step_crochet_ms: f32) {
        if special_animation_is_active(self.special_anim_timer, self.special_anim_lock) {
            return;
        }
        if !any_lane_held
            && psych_player_dance_ready(
                &self.current_animation,
                self.hold_timer,
                step_crochet_ms,
                self.sing_duration,
            )
        {
            self.dance();
        }
    }

    pub fn dance(&mut self) {
        // Idle/dance is the lowest-priority state and cannot interrupt a
        // special animation, including scripted specialAnim events.
        if special_animation_is_active(self.special_anim_timer, self.special_anim_lock) {
            return;
        }

        let left = format!("danceLeft{}", self.idle_suffix);
        let right = format!("danceRight{}", self.idle_suffix);
        if self.has_animation(&left) && self.has_animation(&right) {
            self.dance_right = !self.dance_right;
            let animation = if self.dance_right { right } else { left };
            self.play_animation(&animation);
        } else {
            let idle = format!("idle{}", self.idle_suffix);
            if !self.play_animation(&idle) {
                if self.has_animation("danceLeft") && self.has_animation("danceRight") {
                    self.dance_right = !self.dance_right;
                    let animation = if self.dance_right {
                        "danceRight"
                    } else {
                        "danceLeft"
                    };
                    self.play_animation(animation);
                } else {
                    self.play_animation("idle");
                }
            }
        }
    }

    pub fn beat_hit(&mut self, beat: i64) {
        if special_animation_is_active(self.special_anim_timer, self.special_anim_lock)
            || beat < 0
            || beat == self.last_beat
        {
            return;
        }
        self.last_beat = beat;
        if beat as u32 % self.dance_every_num_beats == 0
            && !self.current_animation.starts_with("sing")
        {
            self.dance();
        }
    }

    pub fn update(&mut self, elapsed: f32, step_crochet_ms: f32, playback_rate: f32) {
        let elapsed = elapsed.max(0.0) * playback_rate.max(0.0);
        let special_timer_was_active = self.special_anim_timer > 0.0;
        self.special_anim_timer = (self.special_anim_timer - elapsed).max(0.0);
        if self.current_animation.starts_with("sing") {
            self.hold_timer += elapsed;
        } else if self.is_player {
            // Psych clears the player's hold timer as soon as the character
            // is no longer singing. Opponents reset it at their sing timeout.
            self.hold_timer = 0.0;
        }

        let Some(animation) = self.animations.get(&self.current_animation) else {
            return;
        };
        if animation.frames.len() > 1 {
            self.frame_timer += elapsed * animation.fps;
            while self.frame_timer >= 1.0 {
                self.frame_timer -= 1.0;
                if self.current_frame + 1 < animation.frames.len() {
                    self.current_frame += 1;
                } else if animation.looped {
                    self.current_frame = 0;
                } else {
                    self.animation_finished = true;
                    break;
                }
            }
        } else if !animation.looped {
            self.animation_finished = true;
        }

        // Psych handles completed miss animations before checking the
        // optional "-loop" follow-up. Other finished animations can hand off
        // to a matching loop animation, including singLEFT-loop, etc.
        let current = self.current_animation.clone();
        if self.animation_finished && current.ends_with("miss") && self.special_anim_timer <= 0.0 {
            self.dance();
        }

        // Scripted Play Animation events keep specialAnim active until the
        // one-shot animation ends, then return to the current idle suffix.
        if self.animation_finished && self.special_anim_lock {
            self.special_anim_lock = false;
            self.dance();
            return;
        }

        // Timed special animations hand control back to the idle state once
        // their priority window ends. Any note hits during that window were
        // still scored, but their visual sing animation was intentionally blocked.
        if special_timer_was_active && self.special_anim_timer <= 0.0 {
            self.dance();
            return;
        }

        // Character.update() only times out opponent singing. Player singing
        // is released by PlayState.playerDance() once no keys are held.
        if !self.is_player
            && self.current_animation.starts_with("sing")
            && self.hold_timer >= step_crochet_ms.max(0.0) * 0.0011 * self.sing_duration
        {
            self.dance();
            self.hold_timer = 0.0;
        }

        let current = self.current_animation.clone();
        if self.animation_finished {
            let loop_animation = format!("{current}-loop");
            if self.has_animation(&loop_animation) {
                self.play_animation(&loop_animation);
            }
        }
    }

    pub fn draw(&self, camera: &GameCamera) {
        if !self.visible || self.alpha <= 0.0 {
            return;
        }
        let Some(animation) = self.animations.get(&self.current_animation) else {
            return;
        };
        let Some(character_frame) = animation
            .frames
            .get(self.current_frame.min(animation.frames.len() - 1))
        else {
            return;
        };
        // Both Sparrow frames and FlxAnimate timelines share the same world
        // position/parallax and character scale, but use different renderers.
        let parallax_x = camera.scroll.x * (1.0 - self.scroll_factor.x);
        let parallax_y = camera.scroll.y * (1.0 - self.scroll_factor.y);
        let base_x = self.world_position.x + parallax_x;
        let base_y = self.world_position.y + parallax_y;
        let tint = Color::new(
            self.color.r,
            self.color.g,
            self.color.b,
            (self.alpha * self.color.a).clamp(0.0, 1.0),
        );

        match character_frame {
            CharacterFrame::FlxAnimate { frame_index } => {
                if let Some(animate) = self.flx_animate.as_ref() {
                    animate.draw_frame_tinted(
                        *frame_index,
                        vec2(
                            base_x - animation.offsets[0] * self.scale,
                            base_y - animation.offsets[1] * self.scale,
                        ),
                        self.scale,
                        tint,
                        self.flip_x,
                    );
                }
            }
            CharacterFrame::Sparrow { atlas_index, frame } => {
                let Some(character_atlas) = self.atlases.get(*atlas_index) else {
                    return;
                };

                // FlxSprite's graphic frame is trimmed in Sparrow XML. Undo
                // frameX/Y so each frame shares the untrimmed character origin.
                let (x, y) =
                    psych_frame_draw_origin(base_x, base_y, animation.offsets, frame, self.scale);

                draw_texture_ex(
                    &character_atlas.texture,
                    x,
                    y,
                    tint,
                    DrawTextureParams {
                        dest_size: Some(vec2(
                            frame.source.w * self.scale,
                            frame.source.h * self.scale,
                        )),
                        source: Some(Rect::new(
                            frame.source.x,
                            frame.source.y,
                            frame.source.w,
                            frame.source.h,
                        )),
                        flip_x: self.flip_x,
                        // Restore packed atlas crops to their original orientation.
                        rotation: if frame.rotated {
                            -std::f32::consts::FRAC_PI_2
                        } else {
                            0.0
                        },
                        ..Default::default()
                    },
                );
            }
        }
    }

    pub fn current_frame_name(&self) -> Option<&str> {
        match self
            .animations
            .get(&self.current_animation)?
            .frames
            .get(self.current_frame)?
        {
            CharacterFrame::Sparrow { frame, .. } => Some(frame.name.as_str()),
            CharacterFrame::FlxAnimate { .. } => None,
        }
    }

    /// Current Sparrow frame size in texture pixels, used by Lua's
    /// getMidpoint/getScreenPosition helpers. FlxAnimate frames are composed
    /// from several sprites and have no single frame rectangle.
    pub fn current_frame_size(&self) -> Option<(f32, f32)> {
        match self
            .animations
            .get(&self.current_animation)?
            .frames
            .get(self.current_frame)?
        {
            CharacterFrame::Sparrow { frame, .. } => Some((frame.frame_width, frame.frame_height)),
            CharacterFrame::FlxAnimate { .. } => None,
        }
    }

    pub fn is_animation_finished(&self) -> bool {
        self.animation_finished
    }

    pub fn current_frame_index(&self) -> usize {
        self.current_frame
    }

    pub fn current_animation_frame_count(&self) -> usize {
        self.animations
            .get(&self.current_animation)
            .map_or(0, |animation| animation.frames.len())
    }

    pub fn set_current_frame_index(&mut self, frame: usize) {
        if let Some(animation) = self.animations.get(&self.current_animation)
            && !animation.frames.is_empty()
        {
            self.current_frame = frame.min(animation.frames.len() - 1);
        }
    }

    /// Name of the currently playing Psych animation, for menu camera framing.
    pub fn current_animation_name(&self) -> &str {
        &self.current_animation
    }
}

fn special_animation_is_active(timer: f32, locked: bool) -> bool {
    timer > 0.0 || locked
}

fn should_keep_current_animation(
    current: &str,
    requested: &str,
    finished: bool,
    force: bool,
) -> bool {
    current == requested && !finished && !force
}

fn reset_sing_hold_timer(hold_timer: &mut f32) {
    *hold_timer = 0.0;
}

fn psych_player_dance_ready(
    animation: &str,
    hold_timer: f32,
    step_crochet_ms: f32,
    sing_duration: f32,
) -> bool {
    animation.starts_with("sing")
        && !animation.ends_with("miss")
        && hold_timer > step_crochet_ms.max(0.0) * 0.0011 * sing_duration.max(0.0)
}

/// Psych startCharacterPos(): group starts at stage coordinates, and the
/// per-character JSON position is added once (not used as an absolute pos).
fn psych_character_position(
    group_position: macroquad::math::Vec2,
    json_position: macroquad::math::Vec2,
) -> macroquad::math::Vec2 {
    group_position + json_position
}

/// Reproduces FlxSprite.prepareComplexMatrix(): the JSON animation
/// offset is subtracted from sprite position, then FlxFrame adds its positive
/// atlas trim inset. Sparrow stores that inset as negative frameX/frameY.
fn psych_frame_origin(base: f32, animation_offset: f32, frame_trim: f32, scale: f32) -> f32 {
    base - animation_offset * scale - frame_trim * scale
}

/// Restores TexturePacker/Sparrow frames that were packed 90 degrees clockwise.
/// Macroquad rotates around the crop center, so shift the draw origin by half
/// the width/height difference to preserve Flixel's top-left frame alignment.
fn psych_frame_draw_origin(
    base_x: f32,
    base_y: f32,
    animation_offsets: [f32; 2],
    frame: &AtlasFrame,
    scale: f32,
) -> (f32, f32) {
    let mut x = psych_frame_origin(base_x, animation_offsets[0], frame.frame_x, scale);
    let mut y = psych_frame_origin(base_y, animation_offsets[1], frame.frame_y, scale);

    if frame.rotated {
        x += (frame.source.h - frame.source.w) * 0.5 * scale;
        y += (frame.source.w - frame.source.h) * 0.5 * scale;
    }

    (x, y)
}

fn image_keys(image: &str) -> Vec<&str> {
    image
        .split(',')
        .map(str::trim)
        .filter(|image| !image.is_empty())
        .map(|image| image.trim_end_matches(".png"))
        .collect()
}

fn number(value: &Value, key: &str, fallback: f32) -> f32 {
    value[key]
        .as_f64()
        .map(|value| value as f32)
        .filter(|value| value.is_finite())
        .unwrap_or(fallback)
}

fn array_number(value: &Value, index: usize, fallback: f32) -> f32 {
    value
        .as_array()
        .and_then(|values| values.get(index))
        .and_then(Value::as_f64)
        .map(|value| value as f32)
        .filter(|value| value.is_finite())
        .unwrap_or(fallback)
}

fn optional_json_string(value: &Value, key: &str) -> Option<String> {
    value[key]
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

/// Psych Character.loadCharacterFile(): healthIcon = json.healthicon.
fn health_icon_from_json(value: &Value) -> String {
    value["healthicon"]
        .as_str()
        .map(str::trim)
        .filter(|icon| !icon.is_empty())
        .unwrap_or("face")
        .to_string()
}

/// Psych uses neutral gray if the JSON has no valid three-channel RGB value.
fn health_color_from_json(value: &Value) -> [u8; 3] {
    let Some(colors) = value["healthbar_colors"]
        .as_array()
        .filter(|colors| colors.len() > 2)
    else {
        return [161, 161, 161];
    };
    let mut rgb = [161, 161, 161];
    for index in 0..3 {
        let Some(channel) = colors[index].as_i64() else {
            return [161, 161, 161];
        };
        rgb[index] = channel.clamp(0, 255) as u8;
    }
    rgb
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use serde_json::Value;

    use crate::objects::note_atlas::NoteAtlas;

    use macroquad::prelude::vec2;

    use super::{
        health_color_from_json, health_icon_from_json, image_keys, psych_character_position,
        psych_frame_draw_origin, psych_frame_origin, psych_player_dance_ready,
        reset_sing_hold_timer, should_keep_current_animation, special_animation_is_active,
    };

    #[test]
    fn character_json_position_is_added_to_stage_group_position_once() {
        let stage = fs::read_to_string("assets/stages/philly.json").unwrap();
        let stage: Value = serde_json::from_str(&stage).unwrap();

        let bf_raw = fs::read_to_string("assets/characters/bf.json").unwrap();
        let bf: Value = serde_json::from_str(&bf_raw).unwrap();
        let bf_position = psych_character_position(
            vec2(
                stage["boyfriend"][0].as_f64().unwrap() as f32,
                stage["boyfriend"][1].as_f64().unwrap() as f32,
            ),
            vec2(
                bf["position"][0].as_f64().unwrap() as f32,
                bf["position"][1].as_f64().unwrap() as f32,
            ),
        );
        assert_eq!(bf_position, vec2(770.0, 450.0));

        let pico_raw = fs::read_to_string("assets/characters/pico-playable.json").unwrap();
        let pico: Value = serde_json::from_str(&pico_raw).unwrap();
        let pico_position = psych_character_position(
            vec2(
                stage["boyfriend"][0].as_f64().unwrap() as f32,
                stage["boyfriend"][1].as_f64().unwrap() as f32,
            ),
            vec2(
                pico["position"][0].as_f64().unwrap() as f32,
                pico["position"][1].as_f64().unwrap() as f32,
            ),
        );
        assert_eq!(pico_position, vec2(770.0, 400.0));
    }

    #[test]
    fn psych_character_json_special_variant_fields_are_optional_strings() {
        let character = serde_json::json!({
            "dead_character": "custom-dead",
            "results_character": "custom-results",
            "vocals_file": "Guest"
        });
        assert_eq!(
            super::optional_json_string(&character, "dead_character").as_deref(),
            Some("custom-dead")
        );
        assert_eq!(
            super::optional_json_string(&character, "results_character").as_deref(),
            Some("custom-results")
        );
        assert_eq!(
            super::optional_json_string(&character, "vocals_file").as_deref(),
            Some("Guest")
        );
        assert_eq!(super::optional_json_string(&character, "speaker"), None);
        let empty = serde_json::json!({"dead_character": "  "});
        assert_eq!(super::optional_json_string(&empty, "dead_character"), None);
    }

    #[test]
    fn psych_character_json_supplies_health_icons_and_rgb_colors() {
        let bf: Value =
            serde_json::from_str(&fs::read_to_string("assets/characters/bf.json").unwrap())
                .unwrap();
        let dad: Value =
            serde_json::from_str(&fs::read_to_string("assets/characters/dad.json").unwrap())
                .unwrap();
        let pico: Value =
            serde_json::from_str(&fs::read_to_string("assets/characters/pico.json").unwrap())
                .unwrap();

        assert_eq!(health_icon_from_json(&bf), "bf");
        assert_eq!(health_color_from_json(&bf), [49, 176, 209]);
        assert_eq!(health_icon_from_json(&dad), "dad");
        assert_eq!(health_color_from_json(&dad), [175, 102, 206]);
        assert_eq!(health_icon_from_json(&pico), "pico");
        assert_eq!(health_color_from_json(&pico), [183, 216, 85]);

        let fallback = serde_json::json!({});
        assert_eq!(health_icon_from_json(&fallback), "face");
        assert_eq!(health_color_from_json(&fallback), [161, 161, 161]);
    }

    #[test]
    fn special_animations_have_priority_over_sing_and_idle() {
        assert!(special_animation_is_active(0.6, false));
        assert!(special_animation_is_active(0.0, true));
        assert!(!special_animation_is_active(0.0, false));
    }

    #[test]
    fn repeated_note_animation_forces_replay_from_first_frame() {
        assert!(should_keep_current_animation(
            "singLEFT", "singLEFT", false, false
        ));
        assert!(!should_keep_current_animation(
            "singLEFT", "singLEFT", false, true
        ));
        assert!(!should_keep_current_animation(
            "singLEFT", "singLEFT", true, false
        ));
        assert!(!should_keep_current_animation(
            "singLEFT", "singDOWN", false, false
        ));
    }

    #[test]
    fn player_dance_waits_for_hold_duration_and_does_not_interrupt_misses() {
        let threshold = 150.0 * 0.0011 * 4.0;
        assert!(!psych_player_dance_ready("singLEFT", threshold, 150.0, 4.0));
        assert!(psych_player_dance_ready(
            "singLEFT-loop",
            threshold + 0.001,
            150.0,
            4.0
        ));
        assert!(!psych_player_dance_ready(
            "singLEFTmiss",
            threshold + 1.0,
            150.0,
            4.0
        ));
    }

    #[test]
    fn every_new_sing_note_restarts_the_hold_timer() {
        let mut hold_timer = 0.52;
        reset_sing_hold_timer(&mut hold_timer);

        assert_eq!(hold_timer, 0.0);
        // At 100 BPM, Psych's default singDuration of 4 lasts about
        // 0.66 seconds, or almost 16 frames at 24 FPS, after the latest hit.
        let threshold = 150.0 * 0.0011 * 4.0;
        assert!(!psych_player_dance_ready(
            "singLEFT", hold_timer, 150.0, 4.0
        ));
        assert!(!psych_player_dance_ready(
            "singLEFT",
            threshold - 0.001,
            150.0,
            4.0
        ));
        assert!(psych_player_dance_ready(
            "singLEFT",
            threshold + 0.001,
            150.0,
            4.0
        ));
    }

    #[test]
    fn flixel_animation_and_trim_offsets_use_original_signs() {
        // BF's idle offset is [-5, 0]. Flixel subtracts sprite.offset,
        // so the rendered origin moves +5 pixels from the group position.
        assert_eq!(psych_frame_origin(100.0, -5.0, 0.0, 1.0), 105.0);
        // Sparrow's raw frameX=-12 becomes FlxFrame.offset=+12. FlxFrame
        // adds that inset after FlxSprite subtracts the animation offset.
        assert_eq!(psych_frame_origin(100.0, 0.0, -12.0, 1.0), 112.0);
        assert_eq!(psych_frame_origin(100.0, 3.0, -12.0, 2.0), 118.0);
    }

    #[test]
    fn nene_sparrow_rotated_frames_are_restored_to_upright_orientation() {
        let xml = fs::read_to_string("assets/images/characters/Nene.xml").unwrap();
        let atlas = NoteAtlas::from_xml(&xml);
        assert_eq!(atlas.len(), 116);

        let idle_frames = atlas.frames_by_prefix("Idle");
        assert_eq!(idle_frames.len(), 30);
        assert_eq!(idle_frames.iter().filter(|frame| frame.rotated).count(), 21);
        let rotated = idle_frames[0];
        assert!(rotated.rotated);
        assert_eq!(rotated.source.w, 458.0);
        assert_eq!(rotated.source.h, 321.0);

        // Macroquad's center rotation needs this half-difference correction
        // so Flixel's original trimmed-frame origin remains aligned.
        let (x, y) = psych_frame_draw_origin(100.0, 200.0, [0.0, 0.0], rotated, 1.0);
        assert!((x - 128.5).abs() < 0.001);
        assert!((y - 275.5).abs() < 0.001);

        let unrotated = idle_frames.iter().find(|frame| !frame.rotated).unwrap();
        let (x, y) = psych_frame_draw_origin(100.0, 200.0, [0.0, 0.0], unrotated, 1.0);
        assert_eq!(x, psych_frame_origin(100.0, 0.0, unrotated.frame_x, 1.0));
        assert_eq!(y, psych_frame_origin(200.0, 0.0, unrotated.frame_y, 1.0));
    }

    #[test]
    fn pico_playable_merges_all_three_character_atlases() {
        let raw = fs::read_to_string("assets/characters/pico-playable.json").unwrap();
        let value: Value = serde_json::from_str(&raw).unwrap();
        let keys = image_keys(value["image"].as_str().unwrap());
        assert_eq!(keys.len(), 3, "Pico playable defines three image atlases");

        let atlases: Vec<NoteAtlas> = keys
            .iter()
            .map(|key| {
                let xml_path = Path::new("assets/images").join(format!("{key}.xml"));
                let xml = fs::read_to_string(xml_path)
                    .unwrap_or_else(|error| panic!("missing Pico atlas {key}: {error}"));
                NoteAtlas::from_xml(&xml)
            })
            .collect();

        for animation in value["animations"].as_array().unwrap() {
            let animation_name = animation["anim"].as_str().unwrap();
            let prefix = animation["name"].as_str().unwrap();
            let frames: usize = atlases
                .iter()
                .map(|atlas| atlas.frames_by_prefix(prefix).len())
                .sum();
            assert!(
                frames > 0,
                "Pico animation {animation_name} ({prefix}) has frames"
            );
        }

        let shoot_prefix = value["animations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|animation| animation["anim"] == "shoot")
            .and_then(|animation| animation["name"].as_str())
            .unwrap();
        assert!(
            atlases
                .iter()
                .skip(1)
                .any(|atlas| !atlas.frames_by_prefix(shoot_prefix).is_empty()),
            "Pico shooting animation must resolve from an additional atlas"
        );
    }

    #[test]
    fn spirit_uses_psych_sprite_sheet_packer_text_atlas() {
        let raw = fs::read_to_string("assets/characters/spirit.json").unwrap();
        let value: Value = serde_json::from_str(&raw).unwrap();
        let image = image_keys(value["image"].as_str().unwrap())[0];
        let txt_path = Path::new("assets/images").join(format!("{image}.txt"));
        let txt = fs::read_to_string(txt_path).unwrap();
        let atlas = NoteAtlas::from_packer_txt(&txt);

        for animation in value["animations"].as_array().unwrap() {
            let prefix = animation["name"].as_str().unwrap();
            assert!(
                !atlas.frames_by_prefix(prefix).is_empty(),
                "Spirit animation prefix {prefix} must load from the TXT atlas"
            );
        }
    }
}
