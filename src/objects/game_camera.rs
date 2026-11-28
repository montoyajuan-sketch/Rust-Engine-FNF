#![allow(non_snake_case, dead_code)]

use std::fs;
use std::path::Path;

use macroquad::prelude::{Camera2D, Color, Rect, Vec2, set_camera, vec2};
use serde_json::Value;

use crate::backend::mod_support;
use crate::canvas::apply_viewport;
use crate::objects::note_atlas::NoteAtlas;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraPoint {
    pub x: f32,
    pub y: f32,
}

impl CameraPoint {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    fn from_json(value: &Value, fallback: Self) -> Self {
        let Some(values) = value.as_array() else {
            return fallback;
        };
        Self {
            x: values
                .first()
                .and_then(Value::as_f64)
                .map_or(fallback.x, |v| v as f32),
            y: values
                .get(1)
                .and_then(Value::as_f64)
                .map_or(fallback.y, |v| v as f32),
        }
    }
}

#[derive(Clone, Debug)]
pub struct StageCameraData {
    pub stage: String,
    /// Psych StageFile.stageUI, defaulting to "normal".
    pub stageUI: String,
    /// Psych's isPixelStage getter: stageUI == "pixel" or ends with "-pixel".
    pub isPixelStage: bool,
    pub defaultZoom: f32,
    pub defaultHudZoom: f32,
    pub cameraSpeed: f32,
    pub boyfriend: CameraPoint,
    pub opponent: CameraPoint,
    pub girlfriend: CameraPoint,
    pub cameraBoyfriend: CameraPoint,
    pub cameraOpponent: CameraPoint,
    pub cameraGirlfriend: CameraPoint,
    pub hideGirlfriend: bool,
}

impl StageCameraData {
    pub fn load(stage: &str) -> Self {
        Self::load_from_mod(stage, None)
    }

    pub fn load_from_mod(stage: &str, mod_folder: Option<&str>) -> Self {
        let fallback = Self {
            stage: stage.to_string(),
            stageUI: "normal".to_string(),
            isPixelStage: false,
            defaultZoom: 0.9,
            defaultHudZoom: 1.0,
            cameraSpeed: 1.0,
            boyfriend: CameraPoint::new(770.0, 100.0),
            opponent: CameraPoint::new(100.0, 100.0),
            girlfriend: CameraPoint::new(400.0, 130.0),
            cameraBoyfriend: CameraPoint::default(),
            cameraOpponent: CameraPoint::default(),
            cameraGirlfriend: CameraPoint::default(),
            hideGirlfriend: false,
        };

        let path = mod_support::resolve_asset_path_from_mod(
            Path::new("assets/stages").join(format!("{stage}.json")),
            mod_folder,
        );
        let Ok(raw) = fs::read_to_string(path) else {
            return fallback;
        };
        let Ok(value) = serde_json::from_str::<Value>(&raw) else {
            return fallback;
        };

        let mut stage_data = fallback;
        let configured_ui = value["stageUI"].as_str().unwrap_or("").trim().to_string();
        stage_data.stageUI = if !configured_ui.is_empty() {
            configured_ui
        } else if value["isPixelStage"].as_bool().unwrap_or(false) {
            // Backwards compatibility with Psych stage files predating stageUI.
            "pixel".to_string()
        } else {
            "normal".to_string()
        };
        stage_data.isPixelStage =
            stage_data.stageUI == "pixel" || stage_data.stageUI.ends_with("-pixel");
        stage_data.defaultZoom =
            finite_number(&value, "defaultZoom", stage_data.defaultZoom).clamp(0.1, 4.0);
        stage_data.defaultHudZoom = finite_number(
            &value,
            "defaultHUDZoom",
            finite_number(&value, "defaultHudZoom", stage_data.defaultHudZoom),
        )
        .clamp(0.1, 4.0);
        stage_data.cameraSpeed = finite_number(&value, "camera_speed", 1.0).max(0.0);
        stage_data.boyfriend = CameraPoint::from_json(&value["boyfriend"], stage_data.boyfriend);
        stage_data.opponent = CameraPoint::from_json(&value["opponent"], stage_data.opponent);
        stage_data.girlfriend = CameraPoint::from_json(&value["girlfriend"], stage_data.girlfriend);
        stage_data.cameraBoyfriend =
            CameraPoint::from_json(&value["camera_boyfriend"], CameraPoint::default());
        stage_data.cameraOpponent =
            CameraPoint::from_json(&value["camera_opponent"], CameraPoint::default());
        stage_data.cameraGirlfriend =
            CameraPoint::from_json(&value["camera_girlfriend"], CameraPoint::default());
        stage_data.hideGirlfriend = value["hide_girlfriend"].as_bool().unwrap_or(false);
        stage_data
    }
}

fn opponent_camera_offset_as_boyfriend(offset: CameraPoint) -> CameraPoint {
    CameraPoint::new(-offset.x, offset.y)
}

#[derive(Clone, Debug)]
pub struct CharacterCameraData {
    pub name: String,
    pub position: CameraPoint,
    pub cameraPosition: CameraPoint,
    pub frameWidth: f32,
    pub frameHeight: f32,
}

impl CharacterCameraData {
    pub fn load(name: &str) -> Self {
        Self::load_from_mod(name, None)
    }

    /// Load character camera offsets and frame metadata from its equipped mod.
    pub fn load_from_mod_as_player(
        name: &str,
        mod_folder: Option<&str>,
        convert_opponent_offsets: bool,
    ) -> Self {
        let mut character = Self::load_from_mod(name, mod_folder);
        if convert_opponent_offsets {
            // Psych adds camera_position.x for Dad but subtracts it for BF.
            // Negating X preserves the same visual camera shift on the player side.
            character.cameraPosition =
                opponent_camera_offset_as_boyfriend(character.cameraPosition);
        }
        character
    }

    pub fn load_from_mod(name: &str, mod_folder: Option<&str>) -> Self {
        let mut character = Self {
            name: name.to_string(),
            position: CameraPoint::default(),
            cameraPosition: CameraPoint::default(),
            frameWidth: 150.0,
            frameHeight: 300.0,
        };

        let path = mod_support::resolve_asset_path_from_mod(
            Path::new("assets/characters").join(format!("{name}.json")),
            mod_folder,
        );
        let raw = match fs::read_to_string(path) {
            Ok(raw) => raw,
            Err(_) => match fs::read_to_string(mod_support::resolve_asset_path_from_mod(
                "assets/characters/bf.json",
                mod_folder,
            )) {
                Ok(raw) => raw,
                Err(_) => return character,
            },
        };
        let Ok(value) = serde_json::from_str::<Value>(&raw) else {
            return character;
        };

        character.position = CameraPoint::from_json(&value["position"], CameraPoint::default());
        character.cameraPosition =
            CameraPoint::from_json(&value["camera_position"], CameraPoint::default());
        let scale = finite_number(&value, "scale", 1.0).abs().max(0.01);

        // Character.getMidpoint() uses the current Sparrow frame dimensions.
        // Use the idle/dance frame from the character's own atlas for the
        // camera anchor, rather than hard-coding a generic character size.
        // Multi-atlas characters store comma-separated image keys.
        // The first atlas contains the primary idle frames used for midpoint.
        let image = value["image"]
            .as_str()
            .unwrap_or("")
            .split(',')
            .next()
            .unwrap_or("")
            .trim()
            .trim_end_matches(".png");
        let idle_prefix = value["animations"]
            .as_array()
            .and_then(|animations| {
                animations
                    .iter()
                    .find(|anim| {
                        matches!(
                            anim["anim"].as_str().unwrap_or(""),
                            "idle" | "danceLeft" | "danceRight"
                        )
                    })
                    .or_else(|| animations.first())
            })
            .and_then(|anim| anim["name"].as_str());

        if !image.is_empty() {
            let base_path = Path::new("assets/images").join(image);
            let xml_path = mod_support::resolve_asset_path_from_mod(
                base_path.with_extension("xml"),
                mod_folder,
            );
            let json_path = mod_support::resolve_asset_path_from_mod(
                base_path.with_extension("json"),
                mod_folder,
            );
            let txt_path = mod_support::resolve_asset_path_from_mod(
                base_path.with_extension("txt"),
                mod_folder,
            );
            let atlas = if let Ok(xml) = fs::read_to_string(xml_path) {
                Some(NoteAtlas::from_xml(&xml))
            } else if let Ok(json) = fs::read_to_string(json_path) {
                Some(NoteAtlas::from_texture_packer_json(&json))
            } else if let Ok(txt) = fs::read_to_string(txt_path) {
                Some(NoteAtlas::from_packer_txt(&txt))
            } else {
                None
            };
            if let (Some(atlas), Some(prefix)) = (atlas, idle_prefix) {
                if let Some(frame) = atlas.frames_by_prefix(prefix).first() {
                    character.frameWidth = frame.frame_width.max(frame.source.w) * scale;
                    character.frameHeight = frame.frame_height.max(frame.source.h) * scale;
                }
            }
        }

        character
    }

    fn midpoint(&self, base_position: CameraPoint) -> CameraPoint {
        CameraPoint::new(
            base_position.x + self.position.x + self.frameWidth * 0.5,
            base_position.y + self.position.y + self.frameHeight * 0.5,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CameraFocus {
    Girlfriend,
    Opponent,
    Boyfriend,
}

#[derive(Clone, Copy, Debug)]
pub struct LuaCameraOverlay {
    pub color: Color,
    pub alpha: f32,
    start_alpha: f32,
    end_alpha: f32,
    duration: f32,
    elapsed: f32,
    remove_when_done: bool,
}

impl LuaCameraOverlay {
    fn new(
        color: Color,
        duration: f32,
        start_alpha: f32,
        end_alpha: f32,
        remove_when_done: bool,
    ) -> Self {
        Self {
            color,
            alpha: start_alpha,
            start_alpha,
            end_alpha,
            duration: duration.max(0.001),
            elapsed: 0.0,
            remove_when_done,
        }
    }

    fn update(&mut self, elapsed: f32) -> bool {
        self.elapsed = (self.elapsed + elapsed.max(0.0)).min(self.duration);
        let progress = (self.elapsed / self.duration).clamp(0.0, 1.0);
        self.alpha = self.start_alpha + (self.end_alpha - self.start_alpha) * progress;
        self.remove_when_done && progress >= 1.0
    }
}

#[derive(Clone, Debug)]
pub struct GameCamera {
    pub viewportWidth: f32,
    pub viewportHeight: f32,
    /// Psych camera scroll is the world-space top-left corner of the view.
    pub scroll: CameraPoint,
    /// The point followed by camGame, before converting it to scroll.
    pub followTarget: CameraPoint,
    pub zoom: f32,
    pub defaultZoom: f32,
    /// Separate camHUD zoom: notes and UI remain screen-space in Psych.
    pub hudZoom: f32,
    pub defaultHudZoom: f32,
    /// Script-controlled camera transforms are independent of hit shake offsets.
    pub scriptGameOffset: CameraPoint,
    pub scriptHudOffset: CameraPoint,
    pub gameAngle: f32,
    pub hudAngle: f32,
    /// Visibility of the complete camera output, controlled by Psych Lua alpha.
    pub gameAlpha: f32,
    pub hudAlpha: f32,
    pub cameraSpeed: f32,
    pub camZooming: bool,
    pub camZoomingMult: f32,
    pub camZoomingDecay: f32,
    pub forcedPosition: bool,
    pub gameShakeTime: f32,
    pub gameShakeIntensity: f32,
    pub gameShakeOffset: CameraPoint,
    pub hudShakeTime: f32,
    pub hudShakeIntensity: f32,
    pub hudShakeOffset: CameraPoint,
    pub gameOverlay: Option<LuaCameraOverlay>,
    pub hudOverlay: Option<LuaCameraOverlay>,
    pub focus: CameraFocus,
    pub stageData: StageCameraData,
    pub boyfriendData: CharacterCameraData,
    pub opponentData: CharacterCameraData,
    pub girlfriendData: CharacterCameraData,
}

impl GameCamera {
    pub fn new(width: f32, height: f32) -> Self {
        let width = width.max(1.0);
        let height = height.max(1.0);
        let center = CameraPoint::new(width * 0.5, height * 0.5);
        Self {
            viewportWidth: width,
            viewportHeight: height,
            scroll: CameraPoint::new(0.0, 0.0),
            followTarget: center,
            zoom: 1.0,
            defaultZoom: 1.0,
            hudZoom: 1.0,
            defaultHudZoom: 1.0,
            scriptGameOffset: CameraPoint::default(),
            scriptHudOffset: CameraPoint::default(),
            gameAngle: 0.0,
            hudAngle: 0.0,
            gameAlpha: 1.0,
            hudAlpha: 1.0,
            cameraSpeed: 1.0,
            camZooming: false,
            camZoomingMult: 1.0,
            camZoomingDecay: 1.0,
            forcedPosition: false,
            gameShakeTime: 0.0,
            gameShakeIntensity: 0.0,
            gameShakeOffset: CameraPoint::default(),
            hudShakeTime: 0.0,
            hudShakeIntensity: 0.0,
            hudShakeOffset: CameraPoint::default(),
            gameOverlay: None,
            hudOverlay: None,
            focus: CameraFocus::Girlfriend,
            stageData: StageCameraData::load("stage"),
            boyfriendData: CharacterCameraData::load("bf"),
            opponentData: CharacterCameraData::load("dad"),
            girlfriendData: CharacterCameraData::load("gf"),
        }
    }

    pub fn configure_song(
        &mut self,
        stage_name: &str,
        boyfriend_name: &str,
        opponent_name: &str,
        girlfriend_name: &str,
        first_gf_section: bool,
        first_must_hit_section: bool,
    ) {
        self.configure_song_from_mod(
            stage_name,
            boyfriend_name,
            opponent_name,
            girlfriend_name,
            first_gf_section,
            first_must_hit_section,
            None,
        );
    }

    pub fn configure_song_from_mod(
        &mut self,
        stage_name: &str,
        boyfriend_name: &str,
        opponent_name: &str,
        girlfriend_name: &str,
        first_gf_section: bool,
        first_must_hit_section: bool,
        mod_folder: Option<&str>,
    ) {
        let stage = StageCameraData::load_from_mod(stage_name, mod_folder);
        let boyfriend = CharacterCameraData::load_from_mod(boyfriend_name, mod_folder);
        let opponent = CharacterCameraData::load_from_mod(opponent_name, mod_folder);
        let girlfriend = CharacterCameraData::load_from_mod(girlfriend_name, mod_folder);

        self.stageData = stage.clone();
        self.boyfriendData = boyfriend.clone();
        self.opponentData = opponent.clone();
        self.girlfriendData = girlfriend.clone();

        self.defaultZoom = stage.defaultZoom;
        self.zoom = stage.defaultZoom;
        self.hudZoom = stage.defaultHudZoom;
        self.defaultHudZoom = stage.defaultHudZoom;
        self.scriptGameOffset = CameraPoint::default();
        self.scriptHudOffset = CameraPoint::default();
        self.gameAngle = 0.0;
        self.hudAngle = 0.0;
        self.gameAlpha = 1.0;
        self.hudAlpha = 1.0;
        self.cameraSpeed = stage.cameraSpeed;
        self.camZooming = false;
        self.camZoomingMult = 1.0;
        self.camZoomingDecay = 1.0;
        self.forcedPosition = false;
        self.gameShakeTime = 0.0;
        self.gameShakeIntensity = 0.0;
        self.gameShakeOffset = CameraPoint::default();
        self.hudShakeTime = 0.0;
        self.hudShakeIntensity = 0.0;
        self.hudShakeOffset = CameraPoint::default();
        self.gameOverlay = None;
        self.hudOverlay = None;

        // PlayState initially places camFollow at GF's graphic midpoint,
        // including the character camera offset and stage camera offset.
        if !stage.hideGirlfriend {
            let gf_mid = girlfriend.midpoint(stage.girlfriend);
            self.followTarget = CameraPoint::new(
                gf_mid.x + girlfriend.cameraPosition.x + stage.cameraGirlfriend.x,
                gf_mid.y + girlfriend.cameraPosition.y + stage.cameraGirlfriend.y,
            );
        } else {
            self.followTarget =
                CameraPoint::new(stage.cameraGirlfriend.x, stage.cameraGirlfriend.y);
        }

        // Psych immediately calls moveCameraSection() and snapToTarget()
        // before gameplay. Section zero selects the first focus.
        self.move_to_section(
            first_gf_section,
            first_must_hit_section,
            &stage,
            &boyfriend,
            &opponent,
            &girlfriend,
        );
        self.snap_to_target();
    }

    pub fn move_to_section(
        &mut self,
        gf_section: bool,
        must_hit_section: bool,
        stage: &StageCameraData,
        boyfriend: &CharacterCameraData,
        opponent: &CharacterCameraData,
        girlfriend: &CharacterCameraData,
    ) {
        if gf_section && !stage.hideGirlfriend {
            let midpoint = girlfriend.midpoint(stage.girlfriend);
            self.followTarget = CameraPoint::new(
                midpoint.x + girlfriend.cameraPosition.x + stage.cameraGirlfriend.x,
                midpoint.y + girlfriend.cameraPosition.y + stage.cameraGirlfriend.y,
            );
            self.focus = CameraFocus::Girlfriend;
        } else if must_hit_section {
            let midpoint = boyfriend.midpoint(stage.boyfriend);
            // Exact Psych PlayState.moveCamera(false) sign convention:
            // x -= cameraPosition[0] - stageCameraOffset[0].
            self.followTarget = CameraPoint::new(
                midpoint.x - 100.0 - boyfriend.cameraPosition.x + stage.cameraBoyfriend.x,
                midpoint.y - 100.0 + boyfriend.cameraPosition.y + stage.cameraBoyfriend.y,
            );
            self.focus = CameraFocus::Boyfriend;
        } else {
            let opponent_base = if opponent.name.starts_with("gf") {
                stage.girlfriend
            } else {
                stage.opponent
            };
            let midpoint = opponent.midpoint(opponent_base);
            self.followTarget = CameraPoint::new(
                midpoint.x + 150.0 + opponent.cameraPosition.x + stage.cameraOpponent.x,
                midpoint.y - 100.0 + opponent.cameraPosition.y + stage.cameraOpponent.y,
            );
            self.focus = CameraFocus::Opponent;
        }
    }

    pub fn move_to_chart_section(&mut self, gf_section: bool, must_hit_section: bool) {
        if self.forcedPosition {
            return;
        }
        let stage = self.stageData.clone();
        let boyfriend = self.boyfriendData.clone();
        let opponent = self.opponentData.clone();
        let girlfriend = self.girlfriendData.clone();
        self.move_to_section(
            gf_section,
            must_hit_section,
            &stage,
            &boyfriend,
            &opponent,
            &girlfriend,
        );
    }

    pub fn set_forced_position(&mut self, x: f32, y: f32) {
        if x.is_finite() && y.is_finite() {
            self.forcedPosition = true;
            self.followTarget = CameraPoint::new(x, y);
        }
    }

    pub fn clear_forced_position(&mut self) {
        self.forcedPosition = false;
    }

    /// Update one of PlayState's character camera definitions after a
    /// Change Character event and recompute the active section's follow point.
    /// role: 0 = boyfriend, 1 = opponent, 2 = girlfriend.
    pub fn set_character_data(&mut self, role: usize, character: &str) {
        match role {
            0 => self.boyfriendData = CharacterCameraData::load(character),
            1 => self.opponentData = CharacterCameraData::load(character),
            2 => self.girlfriendData = CharacterCameraData::load(character),
            _ => return,
        }

        if !self.forcedPosition {
            let stage = self.stageData.clone();
            let boyfriend = self.boyfriendData.clone();
            let opponent = self.opponentData.clone();
            let girlfriend = self.girlfriendData.clone();
            self.move_to_section(
                self.focus == CameraFocus::Girlfriend,
                self.focus == CameraFocus::Boyfriend,
                &stage,
                &boyfriend,
                &opponent,
                &girlfriend,
            );
        }
    }

    /// Select a Psych character focus and release any manually forced follow point.
    pub fn move_to_named_target(&mut self, target: &str) {
        self.forcedPosition = false;
        match target.trim().to_ascii_lowercase().as_str() {
            "gf" | "girlfriend" => self.move_to_chart_section(true, false),
            "dad" | "opponent" => self.move_to_chart_section(false, false),
            _ => self.move_to_chart_section(false, true),
        }
    }

    pub fn shake_named_camera(&mut self, camera: &str, intensity: f32, duration: f32) {
        if !intensity.is_finite() || !duration.is_finite() || duration <= 0.0 {
            return;
        }
        match camera.trim().to_ascii_lowercase().as_str() {
            "hud" | "camhud" => self.screen_shake(0.0, 0.0, duration, intensity),
            "game" | "camgame" | "camera" => self.screen_shake(duration, intensity, 0.0, 0.0),
            "other" | "camother" => {}
            _ => self.screen_shake(duration, intensity, 0.0, 0.0),
        }
    }

    pub fn flash_named_camera(&mut self, camera: &str, color: &str, duration: f32, forced: bool) {
        if !duration.is_finite() || duration < 0.0 {
            return;
        }
        let color = parse_lua_camera_color(color);
        let overlay = LuaCameraOverlay::new(color, duration, 1.0, 0.0, true);
        let target = camera_overlay_target(camera);
        match target {
            CameraOverlayTarget::Game => {
                if forced || self.gameOverlay.is_none() {
                    self.gameOverlay = Some(overlay);
                }
            }
            CameraOverlayTarget::Hud => {
                if forced || self.hudOverlay.is_none() {
                    self.hudOverlay = Some(overlay);
                }
            }
            CameraOverlayTarget::Other => {}
        }
    }

    pub fn fade_named_camera(
        &mut self,
        camera: &str,
        color: &str,
        duration: f32,
        forced: bool,
        fade_out: bool,
    ) {
        if !duration.is_finite() || duration < 0.0 {
            return;
        }
        let color = parse_lua_camera_color(color);
        let (start_alpha, end_alpha, remove_when_done) = if fade_out {
            (1.0, 0.0, true)
        } else {
            (0.0, 1.0, false)
        };
        let overlay =
            LuaCameraOverlay::new(color, duration, start_alpha, end_alpha, remove_when_done);
        match camera_overlay_target(camera) {
            CameraOverlayTarget::Game => {
                if forced || self.gameOverlay.is_none() {
                    self.gameOverlay = Some(overlay);
                }
            }
            CameraOverlayTarget::Hud => {
                if forced || self.hudOverlay.is_none() {
                    self.hudOverlay = Some(overlay);
                }
            }
            CameraOverlayTarget::Other => {}
        }
    }

    pub fn update_lua_effects(&mut self, elapsed: f32) {
        if let Some(effect) = self.gameOverlay.as_mut()
            && effect.update(elapsed)
        {
            self.gameOverlay = None;
        }
        if let Some(effect) = self.hudOverlay.as_mut()
            && effect.update(elapsed)
        {
            self.hudOverlay = None;
        }
    }

    /// Psych's Screen Shake event controls camGame and camHUD independently.
    pub fn screen_shake(
        &mut self,
        game_duration: f32,
        game_intensity: f32,
        hud_duration: f32,
        hud_intensity: f32,
    ) {
        if game_duration > 0.0 && game_intensity != 0.0 {
            self.gameShakeTime = game_duration;
            self.gameShakeIntensity = game_intensity.abs().min(1.0);
        }
        if hud_duration > 0.0 && hud_intensity != 0.0 {
            self.hudShakeTime = hud_duration;
            self.hudShakeIntensity = hud_intensity.abs().min(1.0);
        }
    }

    fn update_screen_shake(&mut self, elapsed: f32) {
        let elapsed = elapsed.max(0.0);
        if self.gameShakeTime > 0.0 {
            self.gameShakeTime = (self.gameShakeTime - elapsed).max(0.0);
            let magnitude_x = self.viewportWidth * self.gameShakeIntensity;
            let magnitude_y = self.viewportHeight * self.gameShakeIntensity;
            self.gameShakeOffset =
                if self.gameShakeTime > 0.0 && magnitude_x > 0.0 && magnitude_y > 0.0 {
                    CameraPoint::new(
                        macroquad::rand::gen_range(-magnitude_x, magnitude_x),
                        macroquad::rand::gen_range(-magnitude_y, magnitude_y),
                    )
                } else {
                    CameraPoint::default()
                };
        } else {
            self.gameShakeOffset = CameraPoint::default();
        }

        if self.hudShakeTime > 0.0 {
            self.hudShakeTime = (self.hudShakeTime - elapsed).max(0.0);
            let magnitude_x = self.viewportWidth * self.hudShakeIntensity;
            let magnitude_y = self.viewportHeight * self.hudShakeIntensity;
            self.hudShakeOffset =
                if self.hudShakeTime > 0.0 && magnitude_x > 0.0 && magnitude_y > 0.0 {
                    CameraPoint::new(
                        macroquad::rand::gen_range(-magnitude_x, magnitude_x),
                        macroquad::rand::gen_range(-magnitude_y, magnitude_y),
                    )
                } else {
                    CameraPoint::default()
                };
        } else {
            self.hudShakeOffset = CameraPoint::default();
        }
    }

    /// Psych GameOverSubstate focuses camGame on the dead BF midpoint instead
    /// of leaving the camera on whichever chart section ended last.
    pub fn focus_game_over(&mut self, boyfriend_group_position: Vec2) {
        let dead_boyfriend = CharacterCameraData::load("bf-dead");
        let group = CameraPoint::new(boyfriend_group_position.x, boyfriend_group_position.y);
        let midpoint = dead_boyfriend.midpoint(group);
        self.followTarget = CameraPoint::new(
            midpoint.x - 100.0 - dead_boyfriend.cameraPosition.x + self.stageData.cameraBoyfriend.x,
            midpoint.y - 100.0 + dead_boyfriend.cameraPosition.y + self.stageData.cameraBoyfriend.y,
        );
        self.focus = CameraFocus::Boyfriend;
        self.forcedPosition = false;
        self.snap_to_target();
    }

    pub fn snap_to_target(&mut self) {
        self.scroll = CameraPoint::new(
            self.followTarget.x - self.viewportWidth * 0.5,
            self.followTarget.y - self.viewportHeight * 0.5,
        );
    }

    /// PsychCamera.updateFollowDelta() exponential follow interpolation.
    pub fn update(&mut self, elapsed: f32, playback_rate: f32, paused: bool, frozen: bool) {
        let elapsed = elapsed.max(0.0);
        let rate = playback_rate.max(0.0);

        if !paused && !frozen && self.cameraSpeed > 0.0 && rate > 0.0 {
            let follow_lerp = 0.04 * self.cameraSpeed * rate;
            let mult = 1.0 - (-elapsed * follow_lerp / (1.0 / 60.0)).exp();
            let target_scroll = CameraPoint::new(
                self.followTarget.x - self.viewportWidth * 0.5,
                self.followTarget.y - self.viewportHeight * 0.5,
            );
            self.scroll.x += (target_scroll.x - self.scroll.x) * mult;
            self.scroll.y += (target_scroll.y - self.scroll.y) * mult;
        }

        if self.camZooming && !paused && rate > 0.0 {
            let decay = (-elapsed * 3.125 * self.camZoomingDecay.max(0.0) * rate).exp();
            self.zoom = self.defaultZoom + (self.zoom - self.defaultZoom) * decay;
            self.hudZoom = 1.0 + (self.hudZoom - 1.0) * decay;
        }

        if !paused && !frozen {
            self.update_screen_shake(elapsed);
        }
    }

    pub fn section_zoom_kick(&mut self, cam_zooms: bool) {
        if cam_zooms && self.zoom < 1.35 {
            self.zoom += 0.015 * self.camZoomingMult;
            self.hudZoom += 0.03 * self.camZoomingMult;
        }
    }

    pub fn good_note_hit(&mut self, song_name: &str) {
        self.note_hit(song_name);
    }

    /// Psych's opponentNoteHit also enables the shared camGame/camHUD
    /// zoom-decay loop. Without this, chart zoom events accumulate forever
    /// whenever only the opponent is hitting notes (e.g. autoplay).
    pub fn opponent_note_hit(&mut self, song_name: &str) {
        self.note_hit(song_name);
    }

    fn note_hit(&mut self, song_name: &str) {
        if !song_name.eq_ignore_ascii_case("tutorial") {
            self.camZooming = true;
        }
    }

    pub fn add_camera_zoom(&mut self, value1: &str, value2: &str, cam_zooms: bool) {
        if !cam_zooms || self.zoom >= 1.35 {
            return;
        }

        let game_zoom = parse_event_number(value1).unwrap_or(0.015);
        let hud_zoom = parse_event_number(value2).unwrap_or(0.03);
        self.zoom += game_zoom;
        self.hudZoom += hud_zoom;
    }

    pub fn set_default_zoom(&mut self, value: f32) {
        if value.is_finite() && value > 0.0 {
            self.defaultZoom = value;
        }
    }

    pub fn set_camera_speed(&mut self, value: f32) {
        if value.is_finite() {
            self.cameraSpeed = value.max(0.0);
        }
    }

    pub fn set_zooming(&mut self, enabled: bool) {
        self.camZooming = enabled;
    }

    pub fn resize(&mut self, width: f32, height: f32) {
        let width = width.max(1.0);
        let height = height.max(1.0);
        self.viewportWidth = width;
        self.viewportHeight = height;
        self.snap_to_target();
    }

    /// Apply camGame to the active Macroquad draw pass. Call reset_camera()
    /// before drawing camHUD, as Psych uses an independent HUD camera.
    pub fn begin_world_camera(&self) {
        self.begin_world_camera_to(None);
    }

    /// Same camGame transform, optionally drawing into an off-screen camera target.
    pub fn begin_world_camera_to(&self, render_target: Option<macroquad::texture::RenderTarget>) {
        let mut camera = Camera2D::from_display_rect(Rect::new(
            self.scroll.x + self.gameShakeOffset.x + self.scriptGameOffset.x,
            self.scroll.y + self.gameShakeOffset.y + self.scriptGameOffset.y,
            self.viewportWidth.max(1.0),
            self.viewportHeight.max(1.0),
        ));
        camera.zoom *= self.zoom.max(0.001);
        camera.rotation = self.gameAngle;
        // Psych uses screen-space coordinates: +Y points down. A screen pass
        // needs the usual positive zoom (Macroquad flips it internally); a
        // render-target pass needs negative Y zoom because its projection is not
        // inverted by Macroquad.
        camera.zoom.y = if render_target.is_some() {
            -camera.zoom.y.abs()
        } else {
            camera.zoom.y.abs()
        };
        camera.render_target = render_target;
        if camera.render_target.is_none() {
            apply_viewport(&mut camera);
        }
        set_camera(&camera);
    }

    /// World-space point transformed by camGame. camHUD elements do not use this.
    pub fn world_to_screen(&self, world: Vec2) -> Vec2 {
        let center = vec2(self.viewportWidth * 0.5, self.viewportHeight * 0.5);
        let world_center = vec2(self.scroll.x + center.x, self.scroll.y + center.y);
        center + (world - world_center) * self.zoom
    }

    pub fn screen_to_world(&self, screen: Vec2) -> Vec2 {
        let center = vec2(self.viewportWidth * 0.5, self.viewportHeight * 0.5);
        let world_center = vec2(self.scroll.x + center.x, self.scroll.y + center.y);
        world_center + (screen - center) / self.zoom.max(0.001)
    }
}

fn parse_event_number(value: &str) -> Option<f32> {
    value
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|number| number.is_finite())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CameraOverlayTarget {
    Game,
    Hud,
    Other,
}

fn camera_overlay_target(camera: &str) -> CameraOverlayTarget {
    match camera.trim().to_ascii_lowercase().as_str() {
        "game" | "camgame" | "camera" => CameraOverlayTarget::Game,
        "hud" | "camhud" => CameraOverlayTarget::Hud,
        _ => CameraOverlayTarget::Other,
    }
}

fn parse_lua_camera_color(value: &str) -> Color {
    let raw = value
        .trim()
        .trim_start_matches('#')
        .strip_prefix("0x")
        .or_else(|| value.trim().trim_start_matches('#').strip_prefix("0X"))
        .unwrap_or(value.trim().trim_start_matches('#'));
    if raw.len() == 6 || raw.len() == 8 {
        if let Ok(number) = u32::from_str_radix(raw, 16) {
            if raw.len() == 8 {
                return Color::from_rgba(
                    ((number >> 24) & 0xff) as u8,
                    ((number >> 16) & 0xff) as u8,
                    ((number >> 8) & 0xff) as u8,
                    (number & 0xff) as u8,
                );
            }
            return Color::from_rgba(
                ((number >> 16) & 0xff) as u8,
                ((number >> 8) & 0xff) as u8,
                (number & 0xff) as u8,
                255,
            );
        }
    }
    match raw.to_ascii_lowercase().as_str() {
        "black" => macroquad::prelude::BLACK,
        "white" => macroquad::prelude::WHITE,
        "red" => macroquad::prelude::RED,
        "green" => macroquad::prelude::GREEN,
        "blue" => macroquad::prelude::BLUE,
        "yellow" => macroquad::prelude::YELLOW,
        "purple" => Color::from_rgba(128, 0, 128, 255),
        "pink" => Color::from_rgba(255, 192, 203, 255),
        "cyan" | "aqua" => Color::from_rgba(0, 255, 255, 255),
        "magenta" | "fuchsia" => Color::from_rgba(255, 0, 255, 255),
        "transparent" => Color::from_rgba(0, 0, 0, 0),
        _ => macroquad::prelude::WHITE,
    }
}

fn finite_number(value: &Value, key: &str, fallback: f32) -> f32 {
    value[key]
        .as_f64()
        .map(|number| number as f32)
        .filter(|number| number.is_finite())
        .unwrap_or(fallback)
}

pub fn vanilla_song_stage(song: &str) -> &'static str {
    match song.to_ascii_lowercase().replace('_', "-").as_str() {
        "spookeez" | "south" | "monster" => "spooky",
        "pico" | "blammed" | "philly" | "philly-nice" => "philly",
        "milf" | "satin-panties" | "high" => "limo",
        "cocoa" | "eggnog" => "mall",
        "winter-horrorland" => "mallEvil",
        "senpai" | "roses" => "school",
        "thorns" => "schoolEvil",
        "ugh" | "guns" | "stress" => "tank",
        _ => "stage",
    }
}

#[cfg(test)]
mod tests {
    use macroquad::prelude::vec2;

    use super::{
        CameraFocus, CameraPoint, CharacterCameraData, GameCamera, StageCameraData,
        opponent_camera_offset_as_boyfriend,
    };

    #[test]
    fn psych_stage_camera_data_loads_stock_zoom_and_offsets() {
        let stage = StageCameraData::load("limo");
        assert!((stage.defaultZoom - 0.9).abs() < 0.001);
        assert_eq!(stage.stageUI, "normal");
        assert!(!stage.isPixelStage);
        assert_eq!(stage.cameraBoyfriend.x, -200.0);
        assert_eq!(stage.boyfriend.x, 1030.0);
    }

    #[test]
    fn psych_stage_data_automatically_selects_pixel_ui_from_stage_file() {
        let school = StageCameraData::load("school");
        assert_eq!(school.stageUI, "pixel");
        assert!(school.isPixelStage);

        let school_evil = StageCameraData::load("schoolEvil");
        assert_eq!(school_evil.stageUI, "pixel");
        assert!(school_evil.isPixelStage);
    }

    #[test]
    fn psych_stage_data_keeps_non_pixel_stage_ui_normal() {
        let mall = StageCameraData::load("mall");
        assert_eq!(mall.stageUI, "normal");
        assert!(!mall.isPixelStage);
    }

    #[test]
    fn psych_character_json_loads_camera_position() {
        let dad = CharacterCameraData::load("dad");
        assert_eq!(dad.cameraPosition.x, 0.0);
        assert_eq!(dad.cameraPosition.y, 0.0);
        assert!(dad.frameWidth > 0.0);
        assert!(dad.frameHeight > 0.0);
    }

    #[test]
    fn dad_camera_offsets_convert_to_bf_by_inverting_only_x() {
        let converted = opponent_camera_offset_as_boyfriend(CameraPoint::new(120.0, -35.0));
        assert_eq!(converted, CameraPoint::new(-120.0, -35.0));
    }

    #[test]
    fn camera_moves_to_opponent_and_boyfriend_using_psych_signs() {
        let stage = StageCameraData::load("stage");
        let bf = CharacterCameraData::load("bf");
        let dad = CharacterCameraData::load("dad");
        let gf = CharacterCameraData::load("gf");
        let mut camera = GameCamera::new(1280.0, 720.0);

        camera.move_to_section(false, false, &stage, &bf, &dad, &gf);
        assert_eq!(camera.focus, CameraFocus::Opponent);
        assert!(camera.followTarget.x > stage.opponent.x);
        assert!(camera.followTarget.y < stage.opponent.y + dad.frameHeight);

        camera.move_to_section(false, true, &stage, &bf, &dad, &gf);
        assert_eq!(camera.focus, CameraFocus::Boyfriend);
        assert!(camera.followTarget.x > stage.boyfriend.x);
    }

    #[test]
    fn camera_transform_round_trips_and_zoom_is_centered() {
        let mut camera = GameCamera::new(1280.0, 720.0);
        camera.followTarget = super::CameraPoint::new(640.0, 360.0);
        camera.snap_to_target();
        camera.zoom = 1.5;

        let center = camera.world_to_screen(vec2(640.0, 360.0));
        assert!((center.x - 640.0).abs() < 0.001);
        assert!((center.y - 360.0).abs() < 0.001);

        let point = vec2(720.0, 420.0);
        let restored = camera.screen_to_world(camera.world_to_screen(point));
        assert!((restored.x - point.x).abs() < 0.001);
        assert!((restored.y - point.y).abs() < 0.001);
    }

    #[test]
    fn screen_shake_controls_game_and_hud_cameras_independently() {
        let mut camera = GameCamera::new(1280.0, 720.0);
        camera.screen_shake(1.0, 0.02, 0.5, 0.04);

        assert_eq!(camera.gameShakeTime, 1.0);
        assert_eq!(camera.hudShakeTime, 0.5);

        camera.update(0.1, 1.0, false, false);
        assert!((camera.gameShakeTime - 0.9).abs() < 0.001);
        assert!((camera.hudShakeTime - 0.4).abs() < 0.001);
        assert!(camera.gameShakeOffset.x.abs() <= 25.6);
        assert!(camera.gameShakeOffset.y.abs() <= 25.6);
        assert!(camera.hudShakeOffset.x.abs() <= 51.2);
        assert!(camera.hudShakeOffset.y.abs() <= 51.2);

        camera.update(2.0, 1.0, false, false);
        assert_eq!(camera.gameShakeTime, 0.0);
        assert_eq!(camera.hudShakeTime, 0.0);
        assert_eq!(camera.gameShakeOffset, super::CameraPoint::default());
        assert_eq!(camera.hudShakeOffset, super::CameraPoint::default());
    }

    #[test]
    fn psych_lua_camera_target_switches_focus_and_releases_forced_position() {
        let mut camera = GameCamera::new(1280.0, 720.0);
        camera.forcedPosition = true;

        camera.move_to_named_target("dad");
        assert_eq!(camera.focus, CameraFocus::Opponent);
        assert!(!camera.forcedPosition);

        camera.move_to_named_target("girlfriend");
        assert_eq!(camera.focus, CameraFocus::Girlfriend);

        camera.move_to_named_target("boyfriend");
        assert_eq!(camera.focus, CameraFocus::Boyfriend);
    }

    #[test]
    fn psych_lua_camera_flash_and_fade_apply_independent_game_and_hud_overlays() {
        let mut camera = GameCamera::new(1280.0, 720.0);

        camera.flash_named_camera("camGame", "FF0000", 0.5, false);
        let flash = camera.gameOverlay.as_ref().unwrap();
        assert!((flash.color.r - 1.0).abs() < 0.001);
        assert_eq!(flash.alpha, 1.0);
        assert!(camera.hudOverlay.is_none());

        camera.update_lua_effects(0.25);
        assert!((camera.gameOverlay.as_ref().unwrap().alpha - 0.5).abs() < 0.001);
        camera.update_lua_effects(0.3);
        assert!(camera.gameOverlay.is_none());

        camera.fade_named_camera("camHUD", "000000", 1.0, false, false);
        assert_eq!(camera.hudOverlay.as_ref().unwrap().alpha, 0.0);
        camera.update_lua_effects(1.0);
        assert_eq!(camera.hudOverlay.as_ref().unwrap().alpha, 1.0);
        assert!(camera.gameOverlay.is_none());

        camera.fade_named_camera("camHUD", "000000", 0.5, true, true);
        camera.update_lua_effects(0.5);
        assert!(camera.hudOverlay.is_none());
    }

    #[test]
    fn psych_camera_zoom_starts_on_player_hits_and_keeps_hud_zoom_separate() {
        let mut camera = GameCamera::new(1280.0, 720.0);
        camera.defaultZoom = 0.9;
        camera.zoom = 0.9;

        camera.good_note_hit("tutorial");
        assert!(!camera.camZooming);

        camera.good_note_hit("bopeebo");
        assert!(camera.camZooming);

        camera.section_zoom_kick(true);
        assert!((camera.zoom - 0.915).abs() < 0.001);
        assert!((camera.hudZoom - 1.03).abs() < 0.001);

        camera.add_camera_zoom("0.02", "0.04", true);
        assert!((camera.zoom - 0.935).abs() < 0.001);
        assert!((camera.hudZoom - 1.07).abs() < 0.001);

        camera.add_camera_zoom("0.5", "0.5", false);
        assert!((camera.zoom - 0.935).abs() < 0.001);
        assert!((camera.hudZoom - 1.07).abs() < 0.001);
    }

    #[test]
    fn opponent_note_hits_enable_shared_camera_zoom_decay() {
        let mut camera = GameCamera::new(1280.0, 720.0);
        camera.defaultZoom = 1.05;
        camera.zoom = 1.05;

        camera.opponent_note_hit("blammed");
        assert!(camera.camZooming);

        camera.add_camera_zoom("", "", true);
        assert!((camera.zoom - 1.065).abs() < 0.001);
        assert!((camera.hudZoom - 1.03).abs() < 0.001);

        camera.update(0.5, 1.0, false, false);
        assert!(camera.zoom < 1.065);
        assert!(camera.hudZoom < 1.03);
        assert!(camera.hudZoom > 1.0);
    }

    #[test]
    fn camera_follow_is_elapsed_based_not_frame_count_based() {
        let mut fast = GameCamera::new(1280.0, 720.0);
        let mut slow = fast.clone();
        fast.followTarget = super::CameraPoint::new(800.0, 400.0);
        slow.followTarget = fast.followTarget;

        for _ in 0..60 {
            fast.update(1.0 / 60.0, 1.0, false, false);
        }
        for _ in 0..30 {
            slow.update(1.0 / 30.0, 1.0, false, false);
        }

        assert!((fast.scroll.x - slow.scroll.x).abs() < 0.01);
        assert!((fast.scroll.y - slow.scroll.y).abs() < 0.01);
    }
}
