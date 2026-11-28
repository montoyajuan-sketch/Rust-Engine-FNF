// Rust recreation of Psych Online's source/online/states/SkinsState.hx.
// Adapted to Rust Engine's renderer, CharacterSprite and input APIs.
// Original-project attribution and Apache-2.0 licence: third_party/psych-online/.
use crate::backend::mod_support;
use crate::canvas::{CANVAS_HEIGHT, CANVAS_WIDTH, set_canvas_camera};
use crate::objects::flx_animate::FlxAnimateAtlas;
use crate::objects::game_camera::CameraPoint;
use crate::objects::note_atlas::NoteAtlas;
use crate::objects::{CharacterSprite, GameCamera};
use crate::states::client_prefs::ClientPrefsData;
use crate::states::controls::{GamepadInput, action_pressed};
use crate::states::input::ControlInputFrame;
use crate::states::layout_editor::{LayoutEditor, LayoutItem};
use macroquad::audio::{PlaySoundParams, Sound, play_sound, set_sound_volume, stop_sound};
use macroquad::prelude::*;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const LEFT_SUFFIXES: [&str; 2] = ["-opponent", "-left"];
const RIGHT_SUFFIXES: [&str; 3] = ["-player", "-playable", "-right"];
const SKIP_SUFFIXES: [&str; 3] = ["-pixel", "-dead", "-fakeout"];
const VANILLA_PLAYABLE: [&str; 6] = [
    "bf",
    "bf-car",
    "bf-christmas",
    "bf-holding-gf",
    "pico",
    "tankman",
];
const BEAT_SECONDS: f32 = 60.0 / 90.0;
const PREVIEW_DELAY: f32 = 0.8;
const EXIT_DELAY: f32 = 1.0;

fn preview_note_animation(lane: usize) -> Option<&'static str> {
    match lane {
        0 => Some("singLEFT"),
        1 => Some("singDOWN"),
        2 => Some("singUP"),
        3 => Some("singRIGHT"),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CharacterSkin {
    pub name: String,
    pub left_suffix: String,
    pub right_suffix: String,
    pub mod_folder: String,
    pub convert_opponent_offsets_to_player: bool,
    pub has_custom_mix: bool,
    pub is_default: bool,
}

fn skin_preference_matches(skin: &CharacterSkin, preference: &[String; 4]) -> bool {
    if skin.to_preference() == *preference {
        return true;
    }

    // Migrate preferences written by the old playable-only skin bug, which
    // stored "miku-player" as the base name and then stored "-player" again.
    !skin.is_default
        && skin
            .preview_name(false)
            .eq_ignore_ascii_case(&preference[0])
        && skin.left_suffix.eq_ignore_ascii_case(&preference[1])
        && skin.right_suffix.eq_ignore_ascii_case(&preference[2])
        && skin.mod_folder.eq_ignore_ascii_case(&preference[3])
}

fn skin_preference_for_equip(skin: &CharacterSkin) -> Option<[String; 4]> {
    // DEFAULT means keep the character pair declared by the selected chart.
    // It is a selector entry, not an instruction to replace player1 with BF.
    (!skin.is_default).then(|| skin.to_preference())
}

impl CharacterSkin {
    pub fn to_preference(&self) -> [String; 4] {
        // Store the unsuffixed character family. A skin that only ships a
        // playable file (such as miku-player.json) still needs its suffix kept
        // separately; storing preview_name(false) would produce miku-player-player
        // when gameplay applies the selected player variant.
        [
            self.name.clone(),
            self.left_suffix.clone(),
            self.right_suffix.clone(),
            self.mod_folder.clone(),
        ]
    }

    fn asset_mod_folder(&self) -> Option<&str> {
        if self.is_default {
            // Default intentionally uses normal mod priority: this is the one
            // replaceable base-game character slot.
            None
        } else {
            Some(self.mod_folder.as_str())
        }
    }

    fn preview_name(&self, flipped: bool) -> String {
        if self.is_default {
            return "bf".to_string();
        }
        let suffix = if flipped {
            &self.right_suffix
        } else {
            &self.left_suffix
        };
        format!("{}{}", self.name, suffix)
    }

    fn favorite_id(&self) -> String {
        if self.is_default {
            format!("default:{}", self.mod_folder)
        } else {
            format!("{}:{}", self.name, self.mod_folder)
        }
    }

    fn display_name(&self, all_skins: &[CharacterSkin]) -> String {
        let owner = mod_support::mod_display_name(&self.mod_folder);
        if self.is_default {
            return if self.mod_folder.is_empty() {
                "DEFAULT".to_string()
            } else {
                format!("DEFAULT ({owner})")
            };
        }

        let duplicates = all_skins
            .iter()
            .filter(|skin| !skin.is_default && skin.name.eq_ignore_ascii_case(&self.name))
            .count();
        let is_default_character =
            self.name.eq_ignore_ascii_case("bf") && all_skins.iter().any(|skin| skin.is_default);
        if duplicates > 1 || is_default_character {
            format!("{} ({owner})", self.name)
        } else {
            self.name.clone()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CharacterSelectAction {
    None,
    Back,
    Equip(Option<[String; 4]>, bool),
}

struct AnimatedDecoration {
    atlas: FlxAnimateAtlas,
    position: Vec2,
    scale: f32,
    scroll_factor: Vec2,
}

struct CharacterJsonEditor {
    path: PathBuf,
    character_id: String,
    text: String,
    cursor: usize,
    scroll_line: usize,
    dirty: bool,
    message: String,
}

#[derive(Clone, Copy)]
enum CharacterTextAlignment {
    Left,
    Center,
    Right,
}

impl AnimatedDecoration {
    fn draw(&self, camera: &GameCamera, elapsed: f32, tint: Color) {
        let count = self.atlas.frame_count();
        if count == 0 {
            return;
        }
        let frame = ((elapsed.max(0.0) * self.atlas.framerate().max(1.0)).floor() as usize) % count;
        let parallax = vec2(
            camera.scroll.x * (1.0 - self.scroll_factor.x),
            camera.scroll.y * (1.0 - self.scroll_factor.y),
        );
        self.atlas
            .draw_frame_tinted(frame, self.position + parallax, self.scale, tint, false);
    }
}

pub struct CharacterSelectState {
    skins: Vec<CharacterSkin>,
    selected: i32,
    preview: Option<CharacterSprite>,
    background: Option<Texture2D>,
    stage_background: Option<Texture2D>,
    stage_light: Option<Texture2D>,
    stage_curtains: Option<Texture2D>,
    stage_floor: Option<Texture2D>,
    stage_floor_atlas: NoteAtlas,
    crowd: Option<AnimatedDecoration>,
    speakers: Option<AnimatedDecoration>,
    default_girlfriend: Option<AnimatedDecoration>,
    static_texture: Option<Texture2D>,
    static_atlas: NoteAtlas,
    alphabet_texture: Option<Texture2D>,
    alphabet_atlas: NoteAtlas,
    font: Option<Font>,
    camera: GameCamera,
    antialiasing: bool,
    low_quality: bool,
    flipped: bool,
    elapsed: f32,
    accept_delay_elapsed: f32,
    beat_elapsed: f32,
    beat_count: i64,
    status: String,
    json_editor: Option<CharacterJsonEditor>,
    static_visible: bool,
    preview_delay: f32,
    stage_tint: Color,
    target_tint: Color,
    tint_elapsed: f32,
    tint_start: Color,
    background_tint: Color,
    background_tint_start: Color,
    list_open: bool,
    favorites_only: bool,
    list_indices: Vec<usize>,
    list_lerp_selected: f32,
    list_search: String,
    list_search_active: bool,
    icon_textures: HashMap<String, Texture2D>,
    heart_texture: Option<Texture2D>,
    icon_attempted: HashSet<String>,
    music: Option<Sound>,
    static_sound: Option<Sound>,
    select_sound: Option<Sound>,
    confirm_sound: Option<Sound>,
    favorite_sound: Option<Sound>,
    unfavorite_sound: Option<Sound>,
    music_volume: f32,
    left_hold: f32,
    right_hold: f32,
    repeat_elapsed: f32,
    camera_offset: Vec2,
    pending_action: Option<CharacterSelectAction>,
    exit_elapsed: f32,
    exiting: bool,
}

impl CharacterSelectState {
    pub async fn load(
        equipped: Option<[String; 4]>,
        antialiasing: bool,
        low_quality: bool,
    ) -> Self {
        let skins = discover_skins();
        let initial_index = equipped
            .as_ref()
            .and_then(|skin| {
                skins
                    .iter()
                    .position(|entry| skin_preference_matches(entry, skin))
            })
            .or_else(|| skins.iter().position(|entry| entry.is_default))
            .unwrap_or(0) as i32;

        let background = mod_support::load_texture("assets/images/menuDesat.png")
            .await
            .ok();
        let alphabet_texture = mod_support::load_texture("assets/images/alphabet.png")
            .await
            .ok();
        if let Some(texture) = alphabet_texture.as_ref() {
            texture.set_filter(if antialiasing {
                FilterMode::Linear
            } else {
                FilterMode::Nearest
            });
        }
        let alphabet_atlas = mod_support::read_asset_text("assets/images/alphabet.xml")
            .map(|xml| NoteAtlas::from_xml(&xml))
            .unwrap_or_default();
        let heart_texture = mod_support::load_texture("assets/images/heart.png")
            .await
            .ok();
        let font = mod_support::load_ttf_font("assets/fonts/vcr.ttf")
            .await
            .ok();
        let music = mod_support::load_sound("assets/music/stayFunky.ogg")
            .await
            .ok();
        let static_sound = mod_support::load_sound("assets/sounds/static loop.ogg")
            .await
            .ok();
        let select_sound = mod_support::load_sound("assets/sounds/CS_select.ogg")
            .await
            .ok();
        let confirm_sound = mod_support::load_sound("assets/sounds/CS_confirm.ogg")
            .await
            .ok();
        let favorite_sound = mod_support::load_sound("assets/sounds/fav.ogg").await.ok();
        let unfavorite_sound = mod_support::load_sound("assets/sounds/unfav.ogg")
            .await
            .ok();

        let mut state = Self {
            skins,
            selected: -1,
            preview: None,
            background,
            stage_background: None,
            stage_light: None,
            stage_curtains: None,
            stage_floor: None,
            stage_floor_atlas: NoteAtlas::default(),
            crowd: None,
            speakers: None,
            default_girlfriend: None,
            static_texture: None,
            static_atlas: NoteAtlas::default(),
            alphabet_texture,
            alphabet_atlas,
            font,
            camera: GameCamera::new(CANVAS_WIDTH, CANVAS_HEIGHT),
            antialiasing,
            low_quality,
            flipped: false,
            elapsed: 0.0,
            accept_delay_elapsed: 0.0,
            beat_elapsed: 0.0,
            beat_count: 0,
            status: String::new(),
            json_editor: None,
            static_visible: false,
            preview_delay: 0.0,
            stage_tint: WHITE,
            target_tint: WHITE,
            tint_elapsed: 1.0,
            tint_start: WHITE,
            background_tint: Color::from_rgba(48, 48, 48, 255),
            background_tint_start: Color::from_rgba(48, 48, 48, 255),
            list_open: false,
            favorites_only: false,
            list_indices: Vec::new(),
            list_lerp_selected: 0.0,
            list_search: String::new(),
            list_search_active: false,
            icon_textures: HashMap::new(),
            heart_texture,
            icon_attempted: HashSet::new(),
            music,
            static_sound,
            select_sound,
            confirm_sound,
            favorite_sound,
            unfavorite_sound,
            music_volume: 1.0,
            left_hold: 0.0,
            right_hold: 0.0,
            repeat_elapsed: 0.0,
            camera_offset: Vec2::ZERO,
            pending_action: None,
            exit_elapsed: 0.0,
            exiting: false,
        };

        state.camera.zoom = 0.8;
        state.camera.defaultZoom = 0.8;
        state.camera.followTarget.x = CANVAS_WIDTH * 0.5;
        state.camera.followTarget.y = CANVAS_HEIGHT * 0.5;
        state.camera.snap_to_target();

        state.load_stage_assets().await;
        if let Some(music) = state.music.as_ref() {
            play_sound(
                music,
                PlaySoundParams {
                    looped: true,
                    volume: 1.0,
                },
            );
        }
        if !state.skins.is_empty() {
            state.select_character(initial_index + 1, false, false);
        }
        state
    }

    async fn load_stage_assets(&mut self) {
        self.static_texture = mod_support::load_texture("assets/images/randomChill.png")
            .await
            .ok();
        if let Ok(xml) = mod_support::read_asset_text("assets/images/randomChill.xml") {
            self.static_atlas = NoteAtlas::from_xml(&xml);
        }

        if self.low_quality {
            return;
        }

        self.stage_background =
            mod_support::load_texture("assets/images/charSelect/charSelectBG.png")
                .await
                .ok();
        self.stage_light = mod_support::load_texture("assets/images/charSelect/charLight.png")
            .await
            .ok();
        self.stage_curtains = mod_support::load_texture("assets/images/charSelect/curtains.png")
            .await
            .ok();
        self.stage_floor =
            mod_support::load_texture("assets/images/charSelect/charSelectStage.png")
                .await
                .ok();
        if let Ok(xml) =
            mod_support::read_asset_text("assets/images/charSelect/charSelectStage.xml")
        {
            self.stage_floor_atlas = NoteAtlas::from_xml(&xml);
        }

        if let Some(atlas) =
            FlxAnimateAtlas::load_from_mod("charSelect/crowd", self.antialiasing, None).await
        {
            self.crowd = Some(AnimatedDecoration {
                atlas,
                position: vec2(0.0, 240.0),
                scale: 1.0,
                scroll_factor: vec2(0.7, 0.7),
            });
        }
        if let Some(atlas) =
            FlxAnimateAtlas::load_from_mod("charSelect/charSelectSpeakers", self.antialiasing, None)
                .await
        {
            self.speakers = Some(AnimatedDecoration {
                atlas,
                position: vec2(-80.0, 440.0),
                scale: 1.0,
                scroll_factor: vec2(0.95, 0.95),
            });
        }
        if let Some(atlas) =
            FlxAnimateAtlas::load_from_mod("charSelect/gfChill", self.antialiasing, None).await
        {
            self.default_girlfriend = Some(AnimatedDecoration {
                atlas,
                position: vec2(-80.0, 440.0),
                scale: 1.0,
                scroll_factor: vec2(0.95, 0.95),
            });
        }
    }

    pub fn selected_skin(&self) -> Option<[String; 4]> {
        if self.selected < 0 {
            return None;
        }
        self.skins
            .get(self.selected as usize)
            .and_then(skin_preference_for_equip)
    }

    pub fn selected_offsets_as_player(&self) -> bool {
        self.selected >= 0
            && self
                .skins
                .get(self.selected as usize)
                .is_some_and(|skin| skin.convert_opponent_offsets_to_player)
    }

    fn selected_favorite_id(&self) -> Option<String> {
        if self.selected < 0 {
            return None;
        }
        self.skins
            .get(self.selected as usize)
            .map(CharacterSkin::favorite_id)
    }

    async fn load_preview(&mut self) {
        self.preview = None;
        if self.selected < 0 {
            self.static_visible = false;
            self.stop_static_sound();
            self.set_target_tint(Color::from_rgba(255, 255, 255, 255));
            self.status.clear();
            return;
        }

        let Some(skin) = self.skins.get(self.selected as usize).cloned() else {
            self.status = "NO CHARACTERS FOUND".to_string();
            return;
        };
        let character_id = skin.preview_name(self.flipped);
        let mod_folder = skin.asset_mod_folder();
        match CharacterSprite::load_from_mod(
            &character_id,
            vec2(420.0, -100.0),
            self.flipped,
            1.2,
            self.antialiasing,
            mod_folder,
        )
        .await
        {
            Some(mut character) => {
                if character.has_animation("spawn") {
                    character.play_animation_with_force("spawn", true);
                }
                self.set_target_tint(rgb_color(character.health_color));
                self.preview = Some(character);
                self.status.clear();
            }
            None => {
                self.status = format!("Failed to load skin: {character_id}");
            }
        }
        self.static_visible = false;
        self.stop_static_sound();
    }

    fn stop_static_sound(&self) {
        if let Some(sound) = self.static_sound.as_ref() {
            stop_sound(sound);
        }
    }

    fn play_static_sound(&self) {
        if let Some(sound) = self.static_sound.as_ref() {
            play_sound(
                sound,
                PlaySoundParams {
                    looped: true,
                    volume: 0.8,
                },
            );
        }
    }

    fn play_select_sound(&self) {
        if let Some(sound) = self.select_sound.as_ref() {
            play_sound(
                sound,
                PlaySoundParams {
                    looped: false,
                    volume: 0.6,
                },
            );
        }
    }

    fn play_favorite_sound(&self, favorite: bool) {
        let sound = if favorite {
            self.favorite_sound.as_ref()
        } else {
            self.unfavorite_sound.as_ref()
        };
        if let Some(sound) = sound {
            play_sound(
                sound,
                PlaySoundParams {
                    looped: false,
                    volume: 1.0,
                },
            );
        }
    }

    fn set_target_tint(&mut self, color: Color) {
        self.tint_start = self.stage_tint;
        self.background_tint_start = self.background_tint;
        self.target_tint = limit_lightness(color, 0.7);
        self.tint_elapsed = 0.0;
    }

    fn restart_preview(&mut self) {
        self.preview = None;
        if self.selected < 0 {
            self.static_visible = false;
            self.stop_static_sound();
            self.set_target_tint(Color::from_rgba(255, 255, 255, 255));
            return;
        }
        self.preview_delay = PREVIEW_DELAY;
        self.static_visible = true;
        self.play_static_sound();
    }

    fn select_character(&mut self, difference: i32, beat_hold: bool, play_sound_effect: bool) {
        if self.skins.is_empty() {
            self.selected = -1;
        } else {
            let next = self.selected + difference;
            let next = if next >= self.skins.len() as i32 {
                if beat_hold {
                    -1
                } else {
                    self.skins.len() as i32 - 1
                }
            } else if next < -1 {
                if beat_hold {
                    self.skins.len() as i32 - 1
                } else {
                    -1
                }
            } else {
                next
            };
            if next == self.selected {
                return;
            }
            self.selected = next;
        }

        if play_sound_effect && difference != 0 {
            self.play_select_sound();
        }
        self.restart_preview();
        if !self.favorites_only {
            self.update_list_indices();
        }
        if self.selected >= 0 {
            if let Some(skin) = self.skins.get(self.selected as usize) {
                self.set_target_tint(rgb_color(character_health_color(skin)));
            }
        }
    }

    fn select_to_index(&mut self, index: i32, play_sound_effect: bool) {
        let difference = index - self.selected;
        if difference != 0 {
            self.select_character(difference, false, play_sound_effect);
        }
    }

    fn update_list_indices(&mut self) {
        self.list_indices = (0..self.skins.len()).collect();
    }

    fn refresh_favorite_indices(&mut self, prefs: &ClientPrefsData) {
        self.list_indices.clear();
        let query = self.list_search.to_lowercase();
        for (index, skin) in self.skins.iter().enumerate() {
            let in_group = !self.favorites_only || prefs.favSkins.contains(&skin.favorite_id());
            let display_name = skin.display_name(&self.skins).to_lowercase();
            let matches_search = query.is_empty()
                || skin.name.to_lowercase().contains(&query)
                || skin.mod_folder.to_lowercase().contains(&query)
                || display_name.contains(&query);
            if in_group && matches_search {
                self.list_indices.push(index);
            }
        }

        let selected_is_visible =
            self.selected >= 0 && self.list_indices.contains(&(self.selected as usize));
        if !self.list_indices.is_empty() && !selected_is_visible {
            let preferred_row =
                self.list_lerp_selected
                    .round()
                    .clamp(0.0, (self.list_indices.len() - 1) as f32) as usize;
            let next = self.list_indices[preferred_row] as i32;
            self.select_to_index(next, false);
        }
    }

    async fn load_visible_icons(&mut self, prefs: &ClientPrefsData) {
        self.refresh_favorite_indices(prefs);
        if self.list_indices.is_empty() {
            return;
        }
        const VISIBLE_ROWS: usize = 17;
        let selected_row = self
            .list_indices
            .iter()
            .position(|index| *index as i32 == self.selected)
            .unwrap_or(0);
        let first = selected_row
            .saturating_sub(VISIBLE_ROWS / 2)
            .min(self.list_indices.len().saturating_sub(VISIBLE_ROWS));
        let last = (first + VISIBLE_ROWS).min(self.list_indices.len());
        let visible = self.list_indices[first..last].to_vec();

        for index in visible {
            let Some(skin) = self.skins.get(index).cloned() else {
                continue;
            };
            let character_id = skin.preview_name(self.flipped);
            let mod_folder = skin.asset_mod_folder();
            let key = format!(
                "{}::{}",
                skin.mod_folder.to_ascii_lowercase(),
                skin.name.to_ascii_lowercase()
            );
            if self.icon_attempted.contains(&key) {
                continue;
            }
            self.icon_attempted.insert(key.clone());

            let json_path = mod_support::resolve_asset_path_from_mod(
                Path::new("assets/characters").join(format!("{character_id}.json")),
                mod_folder,
            );
            let icon_name = fs::read_to_string(json_path)
                .ok()
                .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                .and_then(|value| {
                    value["healthicon"]
                        .as_str()
                        .map(str::trim)
                        .map(str::to_owned)
                })
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| skin.name.clone());

            for candidate in [
                format!("assets/images/icons/{icon_name}.png"),
                format!("assets/images/icons/icon-{icon_name}.png"),
                format!("assets/images/icons/{}.png", skin.name),
            ] {
                let path = mod_support::resolve_asset_path_from_mod(&candidate, mod_folder);
                if !path.is_file() {
                    continue;
                }
                if let Ok(texture) =
                    mod_support::load_texture_from_mod(&candidate, mod_folder).await
                {
                    texture.set_filter(FilterMode::Linear);
                    self.icon_textures.insert(key.clone(), texture);
                    break;
                }
            }
        }
    }

    fn begin_exit(&mut self, action: CharacterSelectAction) {
        if self.exiting {
            return;
        }
        if matches!(action, CharacterSelectAction::Equip(_, _)) {
            if let Some(sound) = self.confirm_sound.as_ref() {
                play_sound(
                    sound,
                    PlaySoundParams {
                        looped: false,
                        volume: 1.0,
                    },
                );
            }
        }
        self.exiting = true;
        self.pending_action = Some(action);
        self.exit_elapsed = 0.0;
    }

    fn toggle_favorite(&mut self, prefs: &mut ClientPrefsData) {
        let Some(id) = self.selected_favorite_id() else {
            return;
        };
        let favorite = if let Some(position) = prefs.favSkins.iter().position(|value| *value == id)
        {
            prefs.favSkins.remove(position);
            false
        } else {
            prefs.favSkins.push(id);
            true
        };
        self.play_favorite_sound(favorite);
        if let Some(character) = self.preview.as_mut() {
            if favorite {
                character.play_animation_with_force("hey", true);
            } else {
                character.play_animation_with_force("hurt", true);
            }
        }
        if let Err(error) = prefs.save() {
            self.status = format!("Could not save favorites: {error}");
        }
        self.refresh_favorite_indices(prefs);
    }

    pub fn captures_text_input(&self) -> bool {
        self.list_search_active || self.json_editor.is_some()
    }
    pub async fn update(
        &mut self,
        elapsed: f32,
        layout_editing: bool,
        input: ControlInputFrame,
        gamepad: &GamepadInput,
        prefs: &mut ClientPrefsData,
    ) -> CharacterSelectAction {
        let dt = elapsed.max(0.0);
        self.elapsed += dt;
        self.accept_delay_elapsed = (self.accept_delay_elapsed + dt).min(2.0);

        if self.tint_elapsed < 1.0 {
            self.tint_elapsed = (self.tint_elapsed + dt).min(1.0);
            let t = self.tint_elapsed;
            let eased = 1.0 - (1.0 - t) * (1.0 - t);
            self.stage_tint = Color::new(
                self.tint_start.r + (self.target_tint.r - self.tint_start.r) * eased,
                self.tint_start.g + (self.target_tint.g - self.tint_start.g) * eased,
                self.tint_start.b + (self.target_tint.b - self.tint_start.b) * eased,
                1.0,
            );
            self.background_tint = Color::new(
                self.background_tint_start.r
                    + (self.target_tint.r - self.background_tint_start.r) * eased,
                self.background_tint_start.g
                    + (self.target_tint.g - self.background_tint_start.g) * eased,
                self.background_tint_start.b
                    + (self.target_tint.b - self.background_tint_start.b) * eased,
                1.0,
            );
        }

        if self.exiting {
            self.exit_elapsed += dt;
            self.music_volume = (1.0 - self.exit_elapsed / 0.5).clamp(0.0, 1.0);
            if let Some(music) = self.music.as_ref() {
                set_sound_volume(music, self.music_volume);
            }
            self.update_preview(dt);
            self.update_beat(dt);
            if self.exit_elapsed >= EXIT_DELAY {
                return self
                    .pending_action
                    .take()
                    .unwrap_or(CharacterSelectAction::Back);
            }
            return CharacterSelectAction::None;
        }

        if self.json_editor.is_some() {
            self.update_json_editor();
            self.update_preview(dt);
            self.update_beat(dt);
            return CharacterSelectAction::None;
        }

        if !layout_editing {
            if self.list_open {
                if self.list_search_active {
                    if input.back_pressed || is_key_pressed(KeyCode::Escape) {
                        self.list_search_active = false;
                    } else if is_key_pressed(KeyCode::Enter) {
                        self.list_search_active = false;
                    } else if is_key_pressed(KeyCode::Backspace) {
                        self.list_search.pop();
                        self.refresh_favorite_indices(prefs);
                        self.load_visible_icons(prefs).await;
                    } else {
                        let mut search_changed = false;
                        while let Some(character) = get_char_pressed() {
                            if !character.is_control() {
                                self.list_search.push(character);
                                search_changed = true;
                            }
                        }
                        if search_changed {
                            self.refresh_favorite_indices(prefs);
                            if self.list_indices.is_empty() {
                                self.list_search.clear();
                                self.refresh_favorite_indices(prefs);
                            }
                            self.load_visible_icons(prefs).await;
                        }
                    }
                } else if is_key_pressed(KeyCode::F) {
                    self.list_search_active = true;
                } else if input.back_pressed
                    || is_key_pressed(KeyCode::Escape)
                    || is_key_pressed(KeyCode::Backspace)
                    || is_key_pressed(KeyCode::LeftControl)
                    || is_key_pressed(KeyCode::RightControl)
                {
                    self.list_open = false;
                } else {
                    if input.ui_left_pressed || input.ui_right_pressed {
                        self.favorites_only = !self.favorites_only;
                        self.load_visible_icons(prefs).await;
                    }
                    if input.ui_up_pressed {
                        self.move_in_list(-1);
                        self.load_visible_icons(prefs).await;
                    } else if input.ui_down_pressed {
                        self.move_in_list(1);
                        self.load_visible_icons(prefs).await;
                    }
                    if action_pressed(prefs, gamepad, "fav") {
                        self.toggle_favorite(prefs);
                        self.load_visible_icons(prefs).await;
                    }
                    if input.accept_pressed {
                        self.list_open = false;
                        self.load_visible_icons(prefs).await;
                    }
                }

                if self.list_open && !self.list_indices.is_empty() {
                    let selected_row = self
                        .list_indices
                        .iter()
                        .position(|index| *index as i32 == self.selected)
                        .unwrap_or(0) as f32;
                    let amount = (dt * 9.6).clamp(0.0, 1.0);
                    self.list_lerp_selected += (selected_row - self.list_lerp_selected) * amount;
                }
            } else {
                if is_key_pressed(KeyCode::LeftControl) || is_key_pressed(KeyCode::RightControl) {
                    self.list_open = true;
                    self.favorites_only = false;
                    self.list_search.clear();
                    self.list_search_active = false;
                    self.list_lerp_selected = 0.0;
                    self.load_visible_icons(prefs).await;
                    self.list_lerp_selected = self
                        .list_indices
                        .iter()
                        .position(|index| *index as i32 == self.selected)
                        .unwrap_or(0) as f32;
                }

                if input.ui_left_held {
                    self.left_hold += dt;
                } else {
                    self.left_hold = 0.0;
                }
                if input.ui_right_held {
                    self.right_hold += dt;
                } else {
                    self.right_hold = 0.0;
                }

                if input.ui_left_pressed {
                    self.select_character(-1, false, true);
                    self.repeat_elapsed = 0.0;
                } else if input.ui_right_pressed {
                    self.select_character(1, false, true);
                    self.repeat_elapsed = 0.0;
                } else if self.left_hold > 0.5 || self.right_hold > 0.5 {
                    self.repeat_elapsed += dt;
                    if self.repeat_elapsed >= (1.0 / 6.0) {
                        self.repeat_elapsed = 0.0;
                        self.select_character(
                            if self.left_hold > 0.5 { -1 } else { 1 },
                            true,
                            true,
                        );
                    }
                }

                let shift_down = input.shift_held
                    || is_key_down(KeyCode::LeftShift)
                    || is_key_down(KeyCode::RightShift);
                if shift_down {
                    // Psych Online uses SHIFT + note binds to preview the
                    // character's sing animations; it does not move the sprite.
                    if let Some(character) = self.preview.as_mut() {
                        // Preserve the source HX check order when several lanes
                        // are held simultaneously (rightmost check wins).
                        for lane in [2, 1, 0, 3] {
                            if input.lane_held[lane]
                                && let Some(animation) = preview_note_animation(lane)
                            {
                                character.play_animation(animation);
                            }
                        }

                        if action_pressed(prefs, gamepad, "taunt") {
                            let alt_pressed =
                                is_key_down(KeyCode::LeftAlt) || is_key_down(KeyCode::RightAlt);
                            if alt_pressed && character.has_animation("taunt-alt") {
                                character.play_animation("taunt-alt");
                            } else {
                                character.play_animation("taunt");
                            }
                        }
                    }
                } else if input.reset_pressed {
                    if self.selected >= 0 {
                        self.select_character(-self.selected - 1, false, false);
                    }
                } else if input.accept_pressed && self.accept_delay_elapsed >= 2.0 {
                    let skin = self.selected_skin();
                    self.begin_exit(CharacterSelectAction::Equip(
                        skin,
                        self.selected_offsets_as_player(),
                    ));
                }

                if !self.exiting && action_pressed(prefs, gamepad, "fav") {
                    self.toggle_favorite(prefs);
                }
                if !self.exiting && is_key_pressed(KeyCode::Tab) {
                    self.flipped = !self.flipped;
                    self.restart_preview();
                }
                if !self.exiting && is_key_pressed(KeyCode::F1) {
                    open_url("https://github.com/Snirozu/Funkin-Psych-Online/wiki#skins");
                }
                if !self.exiting && is_key_pressed(KeyCode::F2) {
                    if is_key_down(KeyCode::LeftAlt) || is_key_down(KeyCode::RightAlt) {
                        open_url("https://gamebanana.com/collections/110039");
                    } else {
                        open_url("https://gamebanana.com/mods?category=43788");
                    }
                }
                if !self.exiting && is_key_pressed(KeyCode::Key8) && self.selected >= 0 {
                    self.open_character_json();
                }
                if !self.exiting && input.back_pressed {
                    self.begin_exit(CharacterSelectAction::Back);
                }
            }
        }

        if self.preview_delay > 0.0 {
            self.preview_delay = (self.preview_delay - dt).max(0.0);
            if self.preview_delay <= 0.0 && self.selected >= 0 {
                self.load_preview().await;
            }
        }

        self.update_preview(dt);
        self.update_beat(dt);

        let animation = self
            .preview
            .as_ref()
            .map(CharacterSprite::current_animation_name)
            .unwrap_or("");
        self.camera_offset = match animation {
            "singRIGHT" => vec2(20.0, 0.0),
            "singLEFT" => vec2(-20.0, 0.0),
            "singUP" => vec2(0.0, -20.0),
            "singDOWN" => vec2(0.0, 20.0),
            _ => Vec2::ZERO,
        };
        self.camera.followTarget.x = CANVAS_WIDTH * 0.5 + self.camera_offset.x;
        self.camera.followTarget.y = CANVAS_HEIGHT * 0.5 + self.camera_offset.y;
        self.camera.update(dt, 1.0, false, false);
        CharacterSelectAction::None
    }

    fn update_preview(&mut self, elapsed: f32) {
        if let Some(character) = self.preview.as_mut() {
            character.update(elapsed, 60000.0 / 90.0 / 4.0, 1.0);
        }
    }

    fn update_beat(&mut self, elapsed: f32) {
        self.beat_elapsed += elapsed.max(0.0);
        while self.beat_elapsed >= BEAT_SECONDS {
            self.beat_elapsed -= BEAT_SECONDS;
            self.beat_count += 1;
            if let Some(character) = self.preview.as_mut() {
                character.beat_hit(self.beat_count);
                if character.is_animation_finished() {
                    character.dance();
                }
            }
        }
    }

    fn move_in_list(&mut self, delta: i32) {
        if self.list_indices.is_empty() {
            return;
        }
        let current = self
            .list_indices
            .iter()
            .position(|index| *index as i32 == self.selected)
            .unwrap_or(0) as i32;
        let next = (current + delta).rem_euclid(self.list_indices.len() as i32) as usize;
        let target = self.list_indices[next] as i32;
        self.select_to_index(target, true);
    }

    fn open_character_json(&mut self) {
        if self.selected < 0 {
            return;
        }
        let Some(skin) = self.skins.get(self.selected as usize) else {
            return;
        };
        let character_id = skin.preview_name(self.flipped);
        let path = mod_support::resolve_asset_path_from_mod(
            Path::new("assets/characters").join(format!("{character_id}.json")),
            skin.asset_mod_folder(),
        );
        let raw = match fs::read_to_string(&path) {
            Ok(raw) => raw,
            Err(error) => {
                self.status = format!("Could not read {character_id}.json: {error}");
                return;
            }
        };
        if let Err(error) = serde_json::from_str::<Value>(&raw) {
            self.status = format!("Invalid character JSON: {error}");
            return;
        }

        self.json_editor = Some(CharacterJsonEditor {
            path,
            character_id,
            text: raw,
            cursor: 0,
            scroll_line: 0,
            dirty: false,
            message: "CTRL+S save  |  ESC close without saving".to_string(),
        });
    }

    fn update_json_editor(&mut self) {
        let control_down = is_key_down(KeyCode::LeftControl) || is_key_down(KeyCode::RightControl);
        if control_down && is_key_pressed(KeyCode::S) {
            self.save_json_editor();
            return;
        }
        if is_key_pressed(KeyCode::Escape) {
            self.json_editor = None;
            self.status = "Character JSON editor closed.".to_string();
            self.restart_preview();
            return;
        }

        let Some(editor) = self.json_editor.as_mut() else {
            return;
        };

        if is_key_pressed(KeyCode::Left) {
            editor.cursor = previous_char_boundary(&editor.text, editor.cursor);
        } else if is_key_pressed(KeyCode::Right) {
            editor.cursor = next_char_boundary(&editor.text, editor.cursor);
        } else if is_key_pressed(KeyCode::Up) {
            editor.cursor = move_cursor_vertical(&editor.text, editor.cursor, -1);
        } else if is_key_pressed(KeyCode::Down) {
            editor.cursor = move_cursor_vertical(&editor.text, editor.cursor, 1);
        } else if is_key_pressed(KeyCode::Home) {
            editor.cursor = editor.text[..editor.cursor]
                .rfind('\n')
                .map_or(0, |index| index + 1);
        } else if is_key_pressed(KeyCode::End) {
            editor.cursor = editor.text[editor.cursor..]
                .find('\n')
                .map_or(editor.text.len(), |index| editor.cursor + index);
        } else if is_key_pressed(KeyCode::PageUp) {
            for _ in 0..20 {
                editor.cursor = move_cursor_vertical(&editor.text, editor.cursor, -1);
            }
        } else if is_key_pressed(KeyCode::PageDown) {
            for _ in 0..20 {
                editor.cursor = move_cursor_vertical(&editor.text, editor.cursor, 1);
            }
        } else if is_key_pressed(KeyCode::Backspace) && editor.cursor > 0 {
            let previous = previous_char_boundary(&editor.text, editor.cursor);
            editor.text.replace_range(previous..editor.cursor, "");
            editor.cursor = previous;
            editor.dirty = true;
        } else if is_key_pressed(KeyCode::Delete) && editor.cursor < editor.text.len() {
            let next = next_char_boundary(&editor.text, editor.cursor);
            editor.text.replace_range(editor.cursor..next, "");
            editor.dirty = true;
        } else if is_key_pressed(KeyCode::Enter) {
            let line_start = editor.text[..editor.cursor]
                .rfind('\n')
                .map_or(0, |index| index + 1);
            let indentation = editor.text[line_start..]
                .chars()
                .take_while(|character| *character == ' ' || *character == '\t')
                .collect::<String>();
            let insertion = format!("\n{indentation}");
            editor.text.insert_str(editor.cursor, &insertion);
            editor.cursor += insertion.len();
            editor.dirty = true;
        } else if is_key_pressed(KeyCode::Tab) {
            editor.text.insert_str(editor.cursor, "    ");
            editor.cursor += 4;
            editor.dirty = true;
        }

        if !control_down && !is_key_down(KeyCode::LeftAlt) && !is_key_down(KeyCode::RightAlt) {
            while let Some(character) = get_char_pressed() {
                if !character.is_control() {
                    editor.text.insert(editor.cursor, character);
                    editor.cursor += character.len_utf8();
                    editor.dirty = true;
                }
            }
        }

        let cursor_line = editor.text[..editor.cursor]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count();
        const VISIBLE_EDITOR_LINES: usize = 24;
        if cursor_line < editor.scroll_line {
            editor.scroll_line = cursor_line;
        } else if cursor_line >= editor.scroll_line + VISIBLE_EDITOR_LINES {
            editor.scroll_line = cursor_line + 1 - VISIBLE_EDITOR_LINES;
        }
    }

    fn save_json_editor(&mut self) {
        let Some(editor) = self.json_editor.as_ref() else {
            return;
        };
        let path = editor.path.clone();
        let character_id = editor.character_id.clone();
        let text = editor.text.clone();
        let parsed = match serde_json::from_str::<Value>(&text) {
            Ok(value) => value,
            Err(error) => {
                if let Some(editor) = self.json_editor.as_mut() {
                    editor.message = format!("JSON error: {error}");
                }
                return;
            }
        };
        if !parsed.is_object() || !parsed.get("animations").is_some_and(Value::is_array) {
            if let Some(editor) = self.json_editor.as_mut() {
                editor.message =
                    "Invalid character file: expected an object with an animations array.".into();
            }
            return;
        }
        match fs::write(&path, text) {
            Ok(()) => {
                self.json_editor = None;
                self.status = format!("Saved {character_id}.json");
                self.restart_preview();
            }
            Err(error) => {
                if let Some(editor) = self.json_editor.as_mut() {
                    editor.message = format!("Could not save: {error}");
                }
            }
        }
    }

    fn draw_json_editor(&self) {
        let Some(editor) = self.json_editor.as_ref() else {
            return;
        };
        draw_rectangle(
            0.0,
            0.0,
            CANVAS_WIDTH,
            CANVAS_HEIGHT,
            Color::new(0.0, 0.0, 0.0, 0.92),
        );
        draw_rectangle(
            24.0,
            24.0,
            CANVAS_WIDTH - 48.0,
            CANVAS_HEIGHT - 48.0,
            Color::from_rgba(20, 21, 28, 255),
        );
        draw_rectangle(
            24.0,
            24.0,
            CANVAS_WIDTH - 48.0,
            64.0,
            Color::from_rgba(65, 39, 94, 255),
        );
        let title = format!(
            "CHARACTER JSON EDITOR — {}{}",
            editor.character_id,
            if editor.dirty { "  *" } else { "" }
        );
        self.draw_text(&title, 46.0, 64.0, 22, WHITE);

        let lines = editor.text.split('\n').collect::<Vec<_>>();
        const VISIBLE_LINES: usize = 24;
        let first = editor.scroll_line.min(lines.len().saturating_sub(1));
        let last = (first + VISIBLE_LINES).min(lines.len());
        let top = 116.0;
        let line_height = 21.0;
        for (row, line_index) in (first..last).enumerate() {
            let y = top + row as f32 * line_height;
            self.draw_text(
                &format!("{:>4}", line_index + 1),
                44.0,
                y,
                13,
                Color::from_rgba(130, 137, 150, 255),
            );
            self.draw_text(lines[line_index], 100.0, y, 13, WHITE);
        }

        let before_cursor = &editor.text[..editor.cursor];
        let cursor_line = before_cursor.bytes().filter(|byte| *byte == b'\n').count();
        if cursor_line >= first && cursor_line < last && (self.elapsed * 2.0).sin() > 0.0 {
            let current_line = before_cursor.rsplit('\n').next().unwrap_or("");
            let cursor_x = 100.0 + measure_text(current_line, self.font.as_ref(), 13, 1.0).width;
            let cursor_y = top + (cursor_line - first) as f32 * line_height - 13.0;
            draw_rectangle(cursor_x, cursor_y, 2.0, 17.0, WHITE);
        }

        draw_rectangle(
            24.0,
            CANVAS_HEIGHT - 76.0,
            CANVAS_WIDTH - 48.0,
            52.0,
            Color::from_rgba(8, 9, 14, 255),
        );
        self.draw_text(
            &editor.message,
            44.0,
            CANVAS_HEIGHT - 52.0,
            14,
            if editor.message.starts_with("JSON error")
                || editor.message.starts_with("Invalid")
                || editor.message.starts_with("Could not")
            {
                Color::from_rgba(255, 150, 130, 255)
            } else {
                WHITE
            },
        );
        self.draw_text(
            "CTRL+S SAVE  |  ESC CLOSE WITHOUT SAVING  |  ENTER NEW LINE  |  TAB INDENT",
            44.0,
            CANVAS_HEIGHT - 32.0,
            11,
            Color::from_rgba(175, 180, 194, 255),
        );
    }

    pub fn editor_items(&self) -> Vec<LayoutItem> {
        let mut items = vec![
            LayoutItem {
                id: "character_select.background".into(),
                label: "Character Select background".into(),
                rect: Rect::new(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT),
            },
            LayoutItem {
                id: "character_select.header".into(),
                label: "Character Select header".into(),
                rect: Rect::new(0.0, 0.0, CANVAS_WIDTH, 100.0),
            },
            LayoutItem {
                id: "character_select.preview".into(),
                label: "Character preview".into(),
                rect: Rect::new(420.0, 130.0, 440.0, 500.0),
            },
            LayoutItem {
                id: "character_select.footer".into(),
                label: "Character Select footer".into(),
                rect: Rect::new(0.0, CANVAS_HEIGHT - 100.0, CANVAS_WIDTH, 100.0),
            },
        ];
        if self.list_open {
            items.push(LayoutItem {
                id: "character_select.list".into(),
                label: "Character list".into(),
                rect: Rect::new(32.0, 112.0, 570.0, 510.0),
            });
        }
        items
    }

    pub fn draw(&mut self, editor: &LayoutEditor, prefs: &ClientPrefsData) {
        clear_background(Color::from_rgba(12, 12, 18, 255));
        self.camera.begin_world_camera();
        let tint = self.stage_tint;

        if let Some(bg) = self.background.as_ref() {
            let width = bg.width() * 1.1;
            let height = bg.height() * 1.1;
            draw_texture_ex(
                bg,
                (CANVAS_WIDTH - width) * 0.5,
                (CANVAS_HEIGHT - height) * 0.5,
                self.background_tint,
                DrawTextureParams {
                    dest_size: Some(vec2(width, height)),
                    ..Default::default()
                },
            );
        }

        if let Some(texture) = self.stage_background.as_ref() {
            let x = (CANVAS_WIDTH - texture.width() * 1.1) * 0.5;
            draw_layer_texture(
                texture,
                self.camera.scroll,
                x,
                -220.0,
                1.1,
                vec2(0.5, 0.5),
                tint,
            );
        }
        if let Some(crowd) = self.crowd.as_ref() {
            crowd.draw(&self.camera, self.elapsed, tint);
        }
        if let Some(texture) = self.stage_floor.as_ref() {
            let frames = self
                .stage_floor_atlas
                .frames_by_prefix("stage full instance 1");
            if !frames.is_empty() {
                let index = ((self.elapsed * 24.0).floor() as usize) % frames.len();
                let frame = frames[index];
                let x = (CANVAS_WIDTH - frame.frame_width) * 0.5 + self.camera.scroll.x * 0.1;
                let y = 390.0 + self.camera.scroll.y * 0.1;
                draw_sparrow_frame(
                    texture,
                    &self.stage_floor_atlas,
                    "stage full instance 1",
                    index,
                    x,
                    y,
                    1.0,
                    tint,
                );
            }
        }
        if let Some(light) = self.stage_light.as_ref() {
            draw_layer_texture(
                light,
                self.camera.scroll,
                200.0,
                280.0,
                1.0,
                vec2(0.75, 0.75),
                tint,
            );
            draw_layer_texture(
                light,
                self.camera.scroll,
                700.0,
                280.0,
                1.0,
                vec2(0.75, 0.75),
                tint,
            );
        }
        if let Some(curtain) = self.stage_curtains.as_ref() {
            let x = (CANVAS_WIDTH - curtain.width() * 1.05) * 0.5;
            let y = (CANVAS_HEIGHT - curtain.height() * 1.05) * 0.5;
            draw_layer_texture(
                curtain,
                self.camera.scroll,
                x,
                y,
                1.05,
                vec2(0.95, 0.1),
                tint,
            );
        }
        // These two looping animations are restarted by Psych Online on
        // every beat. Using beat_elapsed reproduces that phase reset.
        if let Some(speakers) = self.speakers.as_ref() {
            speakers.draw(&self.camera, self.beat_elapsed, tint);
        }
        if let Some(gf) = self.default_girlfriend.as_ref() {
            gf.draw(&self.camera, self.beat_elapsed, WHITE);
        }

        if self.static_visible {
            self.draw_static_man(WHITE, self.beat_elapsed);
        } else if let Some(preview) = self.preview.as_mut() {
            let original_position = preview.world_position;
            let original_scale = preview.scale;
            preview.world_position =
                editor.point("character_select.preview", Vec2::ZERO, original_position);
            preview.scale = original_scale * editor.scale("character_select.preview");
            preview.draw(&self.camera);
            preview.world_position = original_position;
            preview.scale = original_scale;
        }

        set_canvas_camera();
        draw_rectangle(0.0, 0.0, CANVAS_WIDTH, 100.0, BLACK);
        draw_rectangle(0.0, CANVAS_HEIGHT - 100.0, CANVAS_WIDTH, 100.0, BLACK);

        let title = if self.selected < 0 {
            "(NONE)".to_string()
        } else {
            self.skins[self.selected as usize]
                .display_name(&self.skins)
                .replace('-', " ")
        };
        let title_width = self.alphabet_text_width(&title, 1.0);
        if self.alphabet_texture.is_some() && self.alphabet_atlas.first_prefix().is_some() {
            self.draw_alphabet_text(&title, (CANVAS_WIDTH - title_width) * 0.5, 15.0, 1.0, WHITE);
            if self.selected > -1 {
                self.draw_alphabet_text("<", 100.0, 325.0, 1.0, WHITE);
            }
            if self.selected < self.skins.len() as i32 - 1 {
                let arrow_width = self.alphabet_text_width(">", 1.0);
                self.draw_alphabet_text(">", CANVAS_WIDTH - arrow_width - 100.0, 325.0, 1.0, WHITE);
            }
        } else {
            let title_width = measure_text(&title, self.font.as_ref(), 42, 1.0).width;
            self.draw_text(&title, (CANVAS_WIDTH - title_width) * 0.5, 62.0, 42, WHITE);
        }

        let equipped = self
            .selected_skin()
            .is_some_and(|skin| prefs.currentSkin.as_ref() == Some(&skin));
        let select_text = if equipped {
            "Selected!"
        } else {
            "Press ACCEPT to select!"
        };
        let select_color = Color::new(1.0, 1.0, 1.0, if equipped { 1.0 } else { 0.8 });
        let select_height = measure_text(select_text, self.font.as_ref(), 20, 1.0)
            .height
            .max(20.0);
        let select_y = 620.0 + 50.0 - select_height * 0.5;
        self.draw_vcr_text(
            select_text,
            0.0,
            select_y,
            CANVAS_WIDTH,
            20,
            select_color,
            CharacterTextAlignment::Center,
        );

        let mut info = Vec::new();
        if self.selected >= 0 {
            let skin = &self.skins[self.selected as usize];
            if skin.has_custom_mix {
                info.push("This Character has custom MIXES!".to_string());
            }
            if prefs.favSkins.contains(&skin.favorite_id()) {
                info.push("(Favorite Character)".to_string());
            }
        }
        if !info.is_empty() {
            let info_text = info.join("  ");
            let info_height = measure_text(&info_text, self.font.as_ref(), 19, 1.0)
                .height
                .max(19.0);
            let info_y = 620.0 + (select_y - 620.0) * 0.5 - info_height * 0.5;
            self.draw_vcr_text(
                &info_text,
                0.0,
                info_y,
                CANVAS_WIDTH,
                19,
                Color::new(1.0, 1.0, 1.0, 0.6),
                CharacterTextAlignment::Center,
            );
        }

        let instructions_y = select_y + select_height + 5.0;
        self.draw_vcr_text(
            "Use Note keybinds while pressing SHIFT to preview sing animations!",
            0.0,
            instructions_y,
            CANVAS_WIDTH,
            18,
            Color::new(1.0, 1.0, 1.0, 0.8),
            CharacterTextAlignment::Center,
        );
        let tips_y = select_y - 10.0;
        self.draw_vcr_text(
            "TAB - Flip skin\n8 - Edit skin\nCTRL - Open the Character List",
            20.0,
            tips_y,
            CANVAS_WIDTH,
            16,
            Color::new(1.0, 1.0, 1.0, 0.5),
            CharacterTextAlignment::Left,
        );
        self.draw_vcr_text(
            "F - Favorite skin\nF2 to Browse GB Skins Category\nF1 for Help!",
            -20.0,
            tips_y,
            CANVAS_WIDTH,
            16,
            Color::new(1.0, 1.0, 1.0, 0.5),
            CharacterTextAlignment::Right,
        );

        if !self.status.is_empty() {
            self.draw_vcr_text(
                &self.status,
                0.0,
                600.0,
                CANVAS_WIDTH,
                17,
                Color::from_rgba(255, 188, 128, 255),
                CharacterTextAlignment::Center,
            );
        }

        if self.list_open {
            self.draw_character_list(editor, prefs);
        }
        if self.exiting {
            let alpha = (self.exit_elapsed / 0.5).clamp(0.0, 1.0);
            draw_rectangle(
                0.0,
                0.0,
                CANVAS_WIDTH,
                CANVAS_HEIGHT,
                Color::new(0.0, 0.0, 0.0, alpha),
            );
        }
        if self.json_editor.is_some() {
            self.draw_json_editor();
        }
    }

    fn draw_static_man(&self, tint: Color, beat_elapsed: f32) {
        let Some(texture) = self.static_texture.as_ref() else {
            draw_rectangle(520.0, 220.0, 240.0, 280.0, Color::new(0.0, 0.0, 0.0, 0.28));
            return;
        };
        let frames = self.static_atlas.frames_by_prefix("LOCKED MAN instance 1");
        if frames.is_empty() {
            draw_texture(texture, 420.0, 150.0, tint);
            return;
        }
        let frame_index = ((beat_elapsed.max(0.0) * 24.0).floor() as usize) % frames.len();
        draw_sparrow_frame(
            texture,
            &self.static_atlas,
            "LOCKED MAN instance 1",
            frame_index,
            (CANVAS_WIDTH - frames[frame_index].frame_width) * 0.5,
            (CANVAS_HEIGHT - frames[frame_index].frame_height) * 0.5 + 50.0,
            1.0,
            tint,
        );
    }

    fn draw_character_list(&self, _editor: &LayoutEditor, prefs: &ClientPrefsData) {
        const VISIBLE_ROWS: usize = 15;
        const CENTER_ROW: isize = 7;
        draw_rectangle(
            0.0,
            0.0,
            CANVAS_WIDTH,
            CANVAS_HEIGHT,
            Color::new(0.0, 0.0, 0.0, 0.8),
        );

        let selected_row = self
            .list_indices
            .iter()
            .position(|index| *index as i32 == self.selected)
            .unwrap_or(0);
        for row in 0..VISIBLE_ROWS {
            let search_index = row as isize + selected_row as isize - CENTER_ROW;
            if search_index < 0 || search_index >= self.list_indices.len() as isize {
                continue;
            }
            let skin_index = self.list_indices[search_index as usize];
            let skin = &self.skins[skin_index];
            let display_name = skin.display_name(&self.skins);
            let relative =
                row as f32 - CENTER_ROW as f32 + selected_row as f32 - self.list_lerp_selected;
            let x = 90.0 + relative * 20.0;
            let y = 320.0 + relative * 130.0;
            let selected = row as isize == CENTER_ROW;
            let alpha = if selected { 1.0 } else { 0.6 };
            let text_width = self.alphabet_text_width(&display_name, 1.0);
            let scale_x = if text_width > 0.0 {
                (980.0 / text_width).min(1.0)
            } else {
                1.0
            };
            let display_width = text_width * scale_x;

            if self.alphabet_texture.is_some() {
                self.draw_alphabet_text_scaled(
                    &display_name,
                    x,
                    y,
                    scale_x,
                    1.0,
                    Color::new(1.0, 1.0, 1.0, alpha),
                );
            } else {
                self.draw_vcr_text(
                    &display_name,
                    x,
                    y,
                    980.0,
                    32,
                    Color::new(1.0, 1.0, 1.0, alpha),
                    CharacterTextAlignment::Left,
                );
            }

            let key = format!(
                "{}::{}",
                skin.mod_folder.to_ascii_lowercase(),
                skin.name.to_ascii_lowercase()
            );
            let icon_x = x + display_width + 12.0;
            let icon_y = y - 30.0;
            let mut icon_drawn = false;
            if let Some(icon) = self.icon_textures.get(&key) {
                let frame_count = (icon.width() / icon.height().max(1.0)).round().max(1.0);
                let frame_width = icon.width() / frame_count;
                draw_texture_ex(
                    icon,
                    icon_x,
                    icon_y,
                    Color::new(1.0, 1.0, 1.0, alpha),
                    DrawTextureParams {
                        dest_size: Some(vec2(frame_width, icon.height())),
                        source: Some(Rect::new(0.0, 0.0, frame_width, icon.height())),
                        ..Default::default()
                    },
                );
                icon_drawn = true;
            }

            if prefs.favSkins.contains(&skin.favorite_id()) {
                if let Some(heart) = self.heart_texture.as_ref() {
                    let heart_x = if icon_drawn {
                        icon_x
                    } else {
                        x + display_width + 10.0
                    };
                    let heart_y = if icon_drawn { icon_y } else { y };
                    draw_texture_ex(
                        heart,
                        heart_x,
                        heart_y,
                        Color::new(1.0, 1.0, 1.0, alpha),
                        DrawTextureParams::default(),
                    );
                }
            }
        }

        let group = if self.favorites_only {
            "Favorites"
        } else {
            "All"
        };
        let group_relative = -1.0 - self.list_lerp_selected;
        self.draw_alphabet_text_scaled(
            &format!("< {group} >"),
            90.0 + group_relative * 20.0,
            320.0 + group_relative * 130.0,
            0.7,
            0.7,
            Color::new(1.0, 1.0, 1.0, 0.6),
        );

        let search_label = if self.list_search_active || !self.list_search.is_empty() {
            format!("SEARCH: '{}'", self.list_search.to_uppercase())
        } else {
            "PRESS F TO SEARCH".to_string()
        };
        let search_size = 32;
        let search_metrics = measure_text(&search_label, self.font.as_ref(), search_size, 1.0);
        let search_x = CANVAS_WIDTH - search_metrics.width - 5.0;
        if self.list_search_active || !self.list_search.is_empty() {
            draw_rectangle(
                search_x - 5.0,
                0.0,
                search_metrics.width + 10.0,
                search_metrics.height + 10.0,
                Color::new(0.0, 0.0, 0.0, 0.6),
            );
        }
        self.draw_text(
            &search_label,
            search_x,
            5.0 + search_metrics.height,
            search_size,
            Color::new(
                1.0,
                1.0,
                1.0,
                if self.list_search_active { 1.0 } else { 0.6 },
            ),
        );
    }

    fn draw_text(&self, value: &str, x: f32, y: f32, size: u16, color: Color) {
        draw_text_ex(
            value,
            x,
            y,
            TextParams {
                font: self.font.as_ref(),
                font_size: size,
                color,
                ..Default::default()
            },
        );
    }

    /// Width of Psych's bold Alphabet sprite text (including its 28px spaces).
    fn alphabet_text_width(&self, value: &str, scale: f32) -> f32 {
        let mut width = 0.0;
        for character in value.chars() {
            if character == ' ' {
                width += 28.0 * scale;
                continue;
            }
            let prefix = format!("{} bold instance ", alphabet_animation_name(character));
            let frames = self.alphabet_atlas.frames_by_prefix(&prefix);
            let frame = frames.first().copied().or_else(|| {
                self.alphabet_atlas
                    .frames_by_prefix("question bold instance ")
                    .first()
                    .copied()
            });
            let (offset_x, _) = alphabet_bold_offset(character);
            width += (frame.map_or(55.0, |frame| frame.frame_width) + offset_x) * scale;
        }
        width
    }

    /// Draws the same bold atlas glyphs used by Psych Online's Alphabet group.
    fn draw_alphabet_text(&self, value: &str, x: f32, y: f32, scale: f32, color: Color) -> f32 {
        self.draw_alphabet_text_scaled(value, x, y, scale, scale, color)
    }

    fn draw_alphabet_text_scaled(
        &self,
        value: &str,
        x: f32,
        y: f32,
        scale_x: f32,
        scale_y: f32,
        color: Color,
    ) -> f32 {
        let Some(texture) = self.alphabet_texture.as_ref() else {
            return 0.0;
        };
        let mut cursor_x = x;
        for character in value.chars() {
            if character == ' ' {
                cursor_x += 28.0 * scale_x;
                continue;
            }
            let prefix = format!("{} bold instance ", alphabet_animation_name(character));
            let frames = self.alphabet_atlas.frames_by_prefix(&prefix);
            let (draw_prefix, frame) = if let Some(frame) = frames.first().copied() {
                (prefix, frame)
            } else {
                let fallback = self
                    .alphabet_atlas
                    .frames_by_prefix("question bold instance ");
                let Some(frame) = fallback.first().copied() else {
                    cursor_x += 55.0 * scale_x;
                    continue;
                };
                ("question bold instance ".to_string(), frame)
            };
            let (offset_x, offset_y) = alphabet_bold_offset(character);
            let glyph_x = cursor_x - offset_x * scale_x;
            let glyph_y = y + (70.0 - frame.frame_height) * scale_y - offset_y * scale_y;
            draw_sparrow_frame_scaled(
                texture,
                &self.alphabet_atlas,
                &draw_prefix,
                0,
                glyph_x,
                glyph_y,
                scale_x,
                scale_y,
                color,
            );
            cursor_x += (frame.frame_width + offset_x) * scale_x;
        }
        cursor_x - x
    }

    /// VCR OSD text with Flixel's black outline and matching left/center/right alignment.
    fn draw_vcr_text(
        &self,
        value: &str,
        x: f32,
        y: f32,
        width: f32,
        size: u16,
        color: Color,
        alignment: CharacterTextAlignment,
    ) {
        let line_height = measure_text("Ag", self.font.as_ref(), size, 1.0)
            .height
            .max(size as f32);
        let text_width = value
            .lines()
            .map(|line| measure_text(line, self.font.as_ref(), size, 1.0).width)
            .fold(0.0f32, f32::max);
        let draw_x = match alignment {
            CharacterTextAlignment::Left => x,
            CharacterTextAlignment::Center => x + (width - text_width) * 0.5,
            CharacterTextAlignment::Right => x + width - text_width,
        };
        for (line_index, line) in value.lines().enumerate() {
            let baseline = y + line_height * (line_index as f32 + 0.85);
            let params = |color| TextParams {
                font: self.font.as_ref(),
                font_size: size,
                color,
                ..Default::default()
            };
            let outline = Color::new(0.0, 0.0, 0.0, color.a);
            for (dx, dy) in [
                (-1.0, -1.0),
                (0.0, -1.0),
                (1.0, -1.0),
                (-1.0, 0.0),
                (1.0, 0.0),
                (-1.0, 1.0),
                (0.0, 1.0),
                (1.0, 1.0),
            ] {
                draw_text_ex(line, draw_x + dx, baseline + dy, params(outline));
            }
            draw_text_ex(line, draw_x, baseline, params(color));
        }
    }
}

fn previous_char_boundary(text: &str, cursor: usize) -> usize {
    text[..cursor.min(text.len())]
        .char_indices()
        .last()
        .map_or(0, |(index, _)| index)
}

fn next_char_boundary(text: &str, cursor: usize) -> usize {
    let cursor = cursor.min(text.len());
    cursor + text[cursor..].chars().next().map_or(0, char::len_utf8)
}

fn move_cursor_vertical(text: &str, cursor: usize, direction: i32) -> usize {
    let cursor = cursor.min(text.len());
    let before = &text[..cursor];
    let line_start = before.rfind('\n').map_or(0, |index| index + 1);
    let column = before[line_start..].chars().count();

    if direction < 0 {
        if line_start == 0 {
            return cursor;
        }
        let previous_end = line_start - 1;
        let previous_start = text[..previous_end]
            .rfind('\n')
            .map_or(0, |index| index + 1);
        let previous_line = &text[previous_start..previous_end];
        let byte_column = previous_line
            .char_indices()
            .nth(column)
            .map_or(previous_line.len(), |(index, _)| index);
        previous_start + byte_column
    } else if direction > 0 {
        let current_end = text[cursor..]
            .find('\n')
            .map_or(text.len(), |index| cursor + index);
        if current_end == text.len() {
            return cursor;
        }
        let next_start = current_end + 1;
        let next_end = text[next_start..]
            .find('\n')
            .map_or(text.len(), |index| next_start + index);
        let next_line = &text[next_start..next_end];
        let byte_column = next_line
            .char_indices()
            .nth(column)
            .map_or(next_line.len(), |(index, _)| index);
        next_start + byte_column
    } else {
        cursor
    }
}

impl Drop for CharacterSelectState {
    fn drop(&mut self) {
        self.stop_static_sound();
        if let Some(music) = self.music.as_ref() {
            stop_sound(music);
        }
    }
}

fn draw_layer_texture(
    texture: &Texture2D,
    scroll: CameraPoint,
    x: f32,
    y: f32,
    scale: f32,
    scroll_factor: Vec2,
    tint: Color,
) {
    let parallax_x = scroll.x * (1.0 - scroll_factor.x);
    let parallax_y = scroll.y * (1.0 - scroll_factor.y);
    draw_texture_ex(
        texture,
        x + parallax_x,
        y + parallax_y,
        tint,
        DrawTextureParams {
            dest_size: Some(vec2(texture.width() * scale, texture.height() * scale)),
            ..Default::default()
        },
    );
}

fn draw_sparrow_frame(
    texture: &Texture2D,
    atlas: &NoteAtlas,
    prefix: &str,
    index: usize,
    x: f32,
    y: f32,
    scale: f32,
    tint: Color,
) {
    let frames = atlas.frames_by_prefix(prefix);
    let Some(frame) = frames
        .get(index)
        .copied()
        .or_else(|| frames.last().copied())
    else {
        return;
    };
    let mut draw_x = x - frame.frame_x * scale;
    let mut draw_y = y - frame.frame_y * scale;
    if frame.rotated {
        draw_x += (frame.source.h - frame.source.w) * 0.5 * scale;
        draw_y += (frame.source.w - frame.source.h) * 0.5 * scale;
    }
    draw_texture_ex(
        texture,
        draw_x,
        draw_y,
        tint,
        DrawTextureParams {
            dest_size: Some(vec2(frame.source.w * scale, frame.source.h * scale)),
            source: Some(frame.source),
            rotation: if frame.rotated {
                -std::f32::consts::FRAC_PI_2
            } else {
                0.0
            },
            ..Default::default()
        },
    );
}

fn draw_sparrow_frame_scaled(
    texture: &Texture2D,
    atlas: &NoteAtlas,
    prefix: &str,
    index: usize,
    x: f32,
    y: f32,
    scale_x: f32,
    scale_y: f32,
    tint: Color,
) {
    let frames = atlas.frames_by_prefix(prefix);
    let Some(frame) = frames
        .get(index)
        .copied()
        .or_else(|| frames.last().copied())
    else {
        return;
    };
    let mut draw_x = x - frame.frame_x * scale_x;
    let mut draw_y = y - frame.frame_y * scale_y;
    if frame.rotated {
        draw_x += (frame.source.h * scale_y - frame.source.w * scale_x) * 0.5;
        draw_y += (frame.source.w * scale_x - frame.source.h * scale_y) * 0.5;
    }
    draw_texture_ex(
        texture,
        draw_x,
        draw_y,
        tint,
        DrawTextureParams {
            dest_size: Some(vec2(frame.source.w * scale_x, frame.source.h * scale_y)),
            source: Some(frame.source),
            rotation: if frame.rotated {
                -std::f32::consts::FRAC_PI_2
            } else {
                0.0
            },
            ..Default::default()
        },
    );
}

fn alphabet_animation_name(character: char) -> String {
    match character.to_lowercase().next().unwrap_or('?') {
        '\'' => "apostrophe".to_string(),
        '"' => "quote".to_string(),
        '!' => "exclamation".to_string(),
        '?' => "question".to_string(),
        '.' => "period".to_string(),
        ',' => "comma".to_string(),
        '\\' => "back slash".to_string(),
        '/' => "forward slash".to_string(),
        '¡' => "inverted exclamation".to_string(),
        '¿' => "inverted question".to_string(),
        '•' => "bullet".to_string(),
        character => character.to_string(),
    }
}

fn alphabet_bold_offset(character: char) -> (f32, f32) {
    match character.to_lowercase().next().unwrap_or('?') {
        '&' => (0.0, 2.0),
        '(' | ')' => (0.0, 0.0),
        '*' => (0.0, 40.0),
        '+' => (0.0, 12.0),
        '-' => (0.0, 16.0),
        '<' | '>' => (0.0, -2.0),
        '\'' | '"' => (0.0, 40.0),
        ':' => (0.0, 8.0),
        ';' => (0.0, 4.0),
        '^' => (0.0, 38.0),
        ',' => (0.0, -4.0),
        '~' => (0.0, 20.0),
        '¡' | '¿' => (0.0, -20.0),
        '•' => (0.0, 20.0),
        _ => (0.0, 0.0),
    }
}

fn rgb_color(rgb: [u8; 3]) -> Color {
    Color::new(
        rgb[0] as f32 / 255.0,
        rgb[1] as f32 / 255.0,
        rgb[2] as f32 / 255.0,
        1.0,
    )
}

fn limit_lightness(color: Color, max_lightness: f32) -> Color {
    // Psych Online limits FlxColor.lightness (HSL), not the brightest RGB
    // channel. Preserve hue and saturation while capping HSL lightness.
    let max_lightness = max_lightness.clamp(0.0, 1.0);
    let maximum = color.r.max(color.g).max(color.b);
    let minimum = color.r.min(color.g).min(color.b);
    let current_lightness = (maximum + minimum) * 0.5;
    if current_lightness <= max_lightness {
        return color;
    }

    let delta = maximum - minimum;
    let hue = if delta <= f32::EPSILON {
        0.0
    } else if maximum == color.r {
        60.0 * (((color.g - color.b) / delta).rem_euclid(6.0))
    } else if maximum == color.g {
        60.0 * (((color.b - color.r) / delta) + 2.0)
    } else {
        60.0 * (((color.r - color.g) / delta) + 4.0)
    };

    let saturation = if delta <= f32::EPSILON {
        0.0
    } else {
        delta / (1.0 - (2.0 * current_lightness - 1.0).abs()).max(f32::EPSILON)
    };
    let chroma = (1.0 - (2.0 * max_lightness - 1.0).abs()) * saturation;
    let hue_sector = (hue / 60.0).rem_euclid(6.0);
    let secondary = chroma * (1.0 - (hue_sector.rem_euclid(2.0) - 1.0).abs());
    let (red, green, blue) = match hue_sector as u32 {
        0 => (chroma, secondary, 0.0),
        1 => (secondary, chroma, 0.0),
        2 => (0.0, chroma, secondary),
        3 => (0.0, secondary, chroma),
        4 => (secondary, 0.0, chroma),
        _ => (chroma, 0.0, secondary),
    };
    let offset = max_lightness - chroma * 0.5;
    Color::new(
        (red + offset).clamp(0.0, 1.0),
        (green + offset).clamp(0.0, 1.0),
        (blue + offset).clamp(0.0, 1.0),
        color.a,
    )
}

fn character_health_color(skin: &CharacterSkin) -> [u8; 3] {
    let character = skin.preview_name(false);
    let path = mod_support::resolve_asset_path_from_mod(
        Path::new("assets/characters").join(format!("{character}.json")),
        skin.asset_mod_folder(),
    );
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|value| {
            let colors = value["healthbar_colors"].as_array()?;
            if colors.len() < 3 {
                return None;
            }
            Some([
                colors[0].as_u64()?.min(255) as u8,
                colors[1].as_u64()?.min(255) as u8,
                colors[2].as_u64()?.min(255) as u8,
            ])
        })
        .unwrap_or([90, 210, 215])
}

fn open_url(url: &str) {
    #[cfg(target_os = "windows")]
    let _ = Command::new("cmd").args(["/C", "start", "", url]).spawn();
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(url).spawn();
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    let _ = Command::new("xdg-open").arg(url).spawn();
}

fn discover_skins() -> Vec<CharacterSkin> {
    let mut all = Vec::new();
    let manager = mod_support::manager();
    for directory in mod_support::asset_search_directories("assets/characters") {
        if directory
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case("mods"))
        {
            continue;
        }
        if !directory.is_dir() {
            continue;
        }
        let mut stems = HashSet::new();
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file()
                || path
                    .extension()
                    .and_then(|value| value.to_str())
                    .is_none_or(|value| !value.eq_ignore_ascii_case("json"))
            {
                continue;
            }
            if let Some(stem) = path.file_stem().and_then(|value| value.to_str()) {
                stems.insert(stem.to_string());
            }
        }
        let mod_folder = manager
            .as_ref()
            .and_then(|manager| manager.mod_folder_for_path(&directory))
            .unwrap_or_default();
        // The base BF JSON is represented by the explicit "Default" slot.
        // A mod's same-named BF remains a separate, selectable skin.
        if mod_folder.is_empty() {
            stems.retain(|stem| {
                !stem_base(stem).is_some_and(|base| base.eq_ignore_ascii_case("bf"))
            });
        }
        let mut found = build_skin_candidates(&stems, mod_folder.clone());
        for skin in &mut found {
            let week_path = mod_support::resolve_asset_path_from_mod(
                Path::new("assets/characters_weeks").join(format!("{}.json", skin.name)),
                Some(mod_folder.as_str()),
            );
            skin.has_custom_mix = week_path.is_file();
        }
        all.extend(found);
    }

    // "Default" remains a replaceable BF slot: its owner is intentionally
    // unspecified so normal mod priority can override base-game bf.json.
    all.push(CharacterSkin {
        name: "bf".to_string(),
        left_suffix: String::new(),
        right_suffix: String::new(),
        mod_folder: String::new(),
        convert_opponent_offsets_to_player: false,
        has_custom_mix: false,
        is_default: true,
    });

    all.sort_by(|a, b| {
        b.is_default
            .cmp(&a.is_default)
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
            .then_with(|| {
                a.mod_folder
                    .to_ascii_lowercase()
                    .cmp(&b.mod_folder.to_ascii_lowercase())
            })
    });
    all.dedup_by(|a, b| {
        a.name.eq_ignore_ascii_case(&b.name)
            && a.left_suffix.eq_ignore_ascii_case(&b.left_suffix)
            && a.right_suffix.eq_ignore_ascii_case(&b.right_suffix)
            && a.mod_folder.eq_ignore_ascii_case(&b.mod_folder)
            && a.convert_opponent_offsets_to_player == b.convert_opponent_offsets_to_player
            && a.is_default == b.is_default
    });
    all
}

fn build_skin_candidates(stems: &HashSet<String>, mod_folder: String) -> Vec<CharacterSkin> {
    let mut bases = HashSet::new();
    for stem in stems {
        if let Some(base) = stem_base(stem) {
            if !is_skipped_character(base) {
                bases.insert(base.to_string());
            }
        }
    }
    let mut bases = bases.into_iter().collect::<Vec<_>>();
    bases.sort_by_key(|value| value.to_ascii_lowercase());
    let mut candidates = Vec::new();
    for base in bases {
        let has_base = contains_stem(stems, &base);
        let left = LEFT_SUFFIXES
            .iter()
            .find(|suffix| contains_stem(stems, &format!("{base}{suffix}")))
            .copied()
            .unwrap_or("");
        let right = RIGHT_SUFFIXES
            .iter()
            .find(|suffix| contains_stem(stems, &format!("{base}{suffix}")))
            .copied()
            .unwrap_or("");
        if has_base || !right.is_empty() {
            candidates.push(CharacterSkin {
                name: base.clone(),
                left_suffix: if left.is_empty() && !has_base {
                    right.to_string()
                } else {
                    left.to_string()
                },
                right_suffix: right.to_string(),
                mod_folder: mod_folder.clone(),
                convert_opponent_offsets_to_player: right.is_empty()
                    && left.is_empty()
                    && !VANILLA_PLAYABLE
                        .iter()
                        .any(|name| name.eq_ignore_ascii_case(&base)),
                has_custom_mix: false,
                is_default: false,
            });
        }
    }
    candidates
}

fn stem_base(stem: &str) -> Option<&str> {
    for suffix in LEFT_SUFFIXES.iter().chain(RIGHT_SUFFIXES.iter()) {
        if stem.len() >= suffix.len() {
            let split = stem.len() - suffix.len();
            if stem
                .get(split..)
                .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
            {
                let base = stem.get(..split)?;
                return (!base.is_empty()).then_some(base);
            }
        }
    }
    Some(stem)
}

fn contains_stem(stems: &HashSet<String>, expected: &str) -> bool {
    stems.iter().any(|stem| stem.eq_ignore_ascii_case(expected))
}

fn is_skipped_character(name: &str) -> bool {
    name.eq_ignore_ascii_case("default")
        || SKIP_SUFFIXES
            .iter()
            .any(|suffix| name.to_ascii_lowercase().ends_with(suffix))
}

#[cfg(test)]
mod tests {
    use super::{
        CharacterSkin, build_skin_candidates, limit_lightness, move_cursor_vertical,
        next_char_boundary, preview_note_animation, previous_char_boundary,
        skin_preference_for_equip, skin_preference_matches,
    };

    #[test]
    fn psych_online_selector_header_glyphs_exist_in_the_original_alphabet_atlas() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR"));
        let xml = fs::read_to_string(project.join("assets/images/alphabet.xml"))
            .expect("Psych Alphabet atlas should be installed");
        let atlas = NoteAtlas::from_xml(&xml);
        for character in [
            'b', 'o', 'y', 'f', 'r', 'i', 'e', 'n', 'd', '(', ')', '<', '>',
        ] {
            let prefix = format!("{} bold instance ", character);
            assert!(
                !atlas.frames_by_prefix(&prefix).is_empty(),
                "missing bold Alphabet glyph for {character}"
            );
        }
    }

    #[test]
    fn psych_online_stage_tint_uses_hsl_lightness_instead_of_rgb_channel_scaling() {
        let red = limit_lightness(Color::new(1.0, 0.0, 0.0, 1.0), 0.7);
        assert!((red.r - 1.0).abs() < 0.0001);
        assert!(red.g.abs() < 0.0001 && red.b.abs() < 0.0001);

        let white = limit_lightness(Color::new(1.0, 1.0, 1.0, 1.0), 0.7);
        assert!((white.r - 0.7).abs() < 0.0001);
        assert!((white.g - 0.7).abs() < 0.0001);
        assert!((white.b - 0.7).abs() < 0.0001);
    }

    #[test]
    fn json_editor_cursor_respects_utf8_character_boundaries() {
        let text = "aéz";
        assert_eq!(next_char_boundary(text, 1), 3);
        assert_eq!(previous_char_boundary(text, 3), 1);
        assert_eq!(next_char_boundary(text, text.len()), text.len());
        assert_eq!(previous_char_boundary(text, 0), 0);
    }

    #[test]
    fn json_editor_vertical_cursor_keeps_column_and_clamps_short_lines() {
        let text = "abcd\nxy\n1234";
        assert_eq!(move_cursor_vertical(text, 3, 1), 7);
        assert_eq!(move_cursor_vertical(text, 10, -1), 7);
        assert_eq!(move_cursor_vertical(text, 2, -1), 2);
        assert_eq!(move_cursor_vertical(text, 10, 1), 10);
    }

    #[test]
    fn shift_note_preview_uses_psych_online_sing_animation_order() {
        assert_eq!(preview_note_animation(0), Some("singLEFT"));
        assert_eq!(preview_note_animation(1), Some("singDOWN"));
        assert_eq!(preview_note_animation(2), Some("singUP"));
        assert_eq!(preview_note_animation(3), Some("singRIGHT"));
        assert_eq!(preview_note_animation(4), None);
    }
    use crate::objects::note_atlas::NoteAtlas;
    use macroquad::prelude::Color;
    use serde_json::Value;
    use std::collections::HashSet;
    use std::fs;
    use std::path::Path;

    #[test]
    fn default_character_slot_is_distinct_from_same_named_mod_skins() {
        let default = CharacterSkin {
            name: "bf".to_string(),
            left_suffix: String::new(),
            right_suffix: String::new(),
            mod_folder: String::new(),
            convert_opponent_offsets_to_player: false,
            has_custom_mix: false,
            is_default: true,
        };
        let mod_skin = CharacterSkin {
            name: "bf".to_string(),
            left_suffix: String::new(),
            right_suffix: String::new(),
            mod_folder: "CharacterPack".to_string(),
            convert_opponent_offsets_to_player: false,
            has_custom_mix: false,
            is_default: false,
        };

        assert_eq!(default.preview_name(false), "bf");
        assert_eq!(skin_preference_for_equip(&default), None);
        assert_eq!(
            skin_preference_for_equip(&mod_skin),
            Some(mod_skin.to_preference())
        );
        assert_eq!(
            default.to_preference(),
            [
                "bf".to_string(),
                String::new(),
                String::new(),
                String::new(),
            ]
        );
        assert_ne!(default.to_preference(), mod_skin.to_preference());
        assert_eq!(
            default.display_name(&[default.clone(), mod_skin.clone()]),
            "DEFAULT"
        );
        assert_eq!(
            mod_skin.display_name(&[default.clone(), mod_skin.clone()]),
            "bf (CharacterPack)"
        );
    }

    #[test]
    fn miku_playable_only_skin_keeps_the_base_name_and_player_suffix() {
        let stems = ["miku-player".to_string()]
            .into_iter()
            .collect::<HashSet<_>>();
        let skins = build_skin_candidates(&stems, "Hazy Moon JumpStyle".to_string());
        let miku = skins
            .iter()
            .find(|skin| skin.name.eq_ignore_ascii_case("miku"))
            .expect("miku-player.json should produce a Miku skin");

        assert_eq!(miku.preview_name(false), "miku-player");
        let legacy_saved_preference = [
            "miku-player".to_string(),
            "-player".to_string(),
            "-player".to_string(),
            "Hazy Moon JumpStyle".to_string(),
        ];
        assert!(skin_preference_matches(miku, &legacy_saved_preference));
        assert_eq!(
            miku.to_preference(),
            [
                "miku".to_string(),
                "-player".to_string(),
                "-player".to_string(),
                "Hazy Moon JumpStyle".to_string(),
            ]
        );
    }

    #[test]
    fn finds_psych_online_variants_and_ignores_special_forms() {
        let stems = [
            "bf",
            "dad",
            "dad-dead",
            "bf-car",
            "bf-christmas",
            "bf-holding-gf",
            "pico-playable",
            "tankman-playable",
            "pico",
            "pico-opponent",
            "pico-player",
            "mario-left",
            "mario-right",
            "dad-pixel",
            "gf-christmas",
            "bf-dead",
            "lone-player",
            "bf-fakeout",
            "newpeo",
            "newpeo-opponent",
            "classicPEO",
            "classicPEO-player",
            "CAPS",
            "CAPS-OPPONENT",
        ]
        .into_iter()
        .map(str::to_string)
        .collect::<HashSet<_>>();
        let skins = build_skin_candidates(&stems, "TestMod".to_string());
        assert!(skins.iter().any(|skin| skin.name == "bf"));
        assert!(skins.iter().any(|skin| {
            skin.name == "pico" && skin.left_suffix == "-opponent" && skin.right_suffix == "-player"
        }));
        assert!(skins.iter().any(|skin| {
            skin.name == "mario" && skin.left_suffix == "-left" && skin.right_suffix == "-right"
        }));
        assert!(!skins.iter().any(|skin| {
            skin.name == "dad-pixel"
                || skin.name == "dad-dead"
                || skin.name == "bf-dead"
                || skin.name == "bf-fakeout"
        }));
        assert!(skins.iter().any(|skin| skin.name == "gf-christmas"));
        assert!(skins.iter().any(|skin| skin.name == "bf-car"));
        assert!(skins.iter().any(|skin| skin.name == "bf-christmas"));
        assert!(skins.iter().any(|skin| skin.name == "bf-holding-gf"));
        assert!(skins.iter().any(|skin| {
            skin.name == "tankman"
                && skin.right_suffix == "-playable"
                && skin.left_suffix == "-playable"
        }));
        assert!(skins.iter().any(|skin| {
            skin.name == "lone" && skin.right_suffix == "-player" && skin.left_suffix == "-player"
        }));
        let new_peo = skins
            .iter()
            .find(|skin| skin.name == "newpeo")
            .expect("PEO >=0.14 base + opponent pair should be recognized");
        assert_eq!(new_peo.left_suffix, "-opponent");
        assert_eq!(new_peo.right_suffix, "");
        assert!(!new_peo.convert_opponent_offsets_to_player);
        let classic_peo = skins
            .iter()
            .find(|skin| skin.name == "classicPEO")
            .expect("PEO <0.14 base + player pair should be recognized");
        assert_eq!(classic_peo.left_suffix, "");
        assert_eq!(classic_peo.right_suffix, "-player");
        let uppercase = skins
            .iter()
            .find(|skin| skin.name == "CAPS")
            .expect("suffix matching should be case insensitive");
        assert_eq!(uppercase.left_suffix, "-opponent");
        let dad = skins
            .iter()
            .find(|skin| skin.name == "dad")
            .expect("Dad should be selectable");
        assert!(dad.convert_opponent_offsets_to_player);
        let bf = skins
            .iter()
            .find(|skin| skin.name == "bf")
            .expect("BF should be selectable");
        assert!(!bf.convert_opponent_offsets_to_player);
        let pico = skins
            .iter()
            .find(|skin| skin.name == "pico")
            .expect("Pico should be selectable");
        assert_eq!(pico.right_suffix, "-player");
        assert!(!pico.convert_opponent_offsets_to_player);
    }

    #[test]
    fn psych_online_character_select_original_sparrow_atlases_are_installed() {
        // Tests run concurrently; some mod tests temporarily change the
        // process working directory, so resolve these fixtures absolutely.
        let project = Path::new(env!("CARGO_MANIFEST_DIR"));
        let stage_xml =
            fs::read_to_string(project.join("assets/images/charSelect/charSelectStage.xml"))
                .expect("Psych Online stage atlas should be installed");
        let stage = NoteAtlas::from_xml(&stage_xml);
        assert!(!stage.frames_by_prefix("stage full instance 1").is_empty());

        let static_xml = fs::read_to_string(project.join("assets/images/randomChill.xml"))
            .expect("Psych Online static transition atlas should be installed");
        let static_atlas = NoteAtlas::from_xml(&static_xml);
        assert!(
            !static_atlas
                .frames_by_prefix("LOCKED MAN instance 1")
                .is_empty()
        );

        for folder in ["crowd", "charSelectSpeakers", "gfChill"] {
            let base = project.join(format!("assets/images/charSelect/{folder}"));
            let anim_raw = fs::read_to_string(base.join("Animation.json"))
                .expect("FlxAnimate timeline should be installed");
            let anim: Value = serde_json::from_str(&anim_raw).unwrap();
            assert!(anim["AN"]["TL"]["L"].as_array().is_some());
            let map_raw = fs::read_to_string(base.join("spritemap1.json"))
                .expect("FlxAnimate spritemap should be installed");
            assert!(map_raw.contains("\"ATLAS\""));
            assert!(map_raw.contains("\"SPRITES\""));
            assert!(base.join("spritemap1.png").is_file());
        }

        for asset in [
            "assets/images/charSelect/charSelectBG.png",
            "assets/images/charSelect/charLight.png",
            "assets/images/charSelect/curtains.png",
            "assets/sounds/CS_confirm.ogg",
            "assets/sounds/CS_select.ogg",
            "assets/sounds/fav.ogg",
            "assets/sounds/unfav.ogg",
            "assets/sounds/static loop.ogg",
            "assets/music/stayFunky.ogg",
            "third_party/psych-online/LICENSE",
        ] {
            assert!(project.join(asset).is_file(), "missing asset {asset}");
        }
    }
}
