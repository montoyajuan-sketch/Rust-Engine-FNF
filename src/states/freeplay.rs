#![allow(non_snake_case, dead_code)]
use crate::backend::mod_support;
use crate::canvas::{CANVAS_HEIGHT, CANVAS_WIDTH};
use crate::objects::bar::Bar;
use crate::objects::note_atlas::NoteAtlas;
use crate::states::input::ControlInputFrame;
use crate::states::layout_editor::{LayoutEditor, LayoutItem};
#[cfg(target_arch = "wasm32")]
use macroquad::audio::{PlaySoundParams, Sound, load_sound_from_bytes, play_sound, stop_sound};
#[cfg(not(target_arch = "wasm32"))]
use macroquad::audio::{PlaySoundParams, Sound, load_sound_from_bytes, play_sound, stop_sound};
#[cfg(not(target_arch = "wasm32"))]
use macroquad::audio::{
    SoundPlayback, pause_sound, play_sounds_synced, resume_sound, set_sound_volume,
};
use macroquad::prelude::*;
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct FreeplayDifficulty {
    pub name: String,
    pub chart_path: PathBuf,
}
#[derive(Clone, Debug)]
pub struct FreeplaySong {
    pub name: String,
    pub key: String,
    /// Modpack that contributed the week/song entry (online transfer owner).
    pub mod_dir: String,
    /// Exact owner of the resolved chart files; empty means base assets.
    pub asset_mod_dir: String,
    pub character: String,
    pub week_id: String,
    pub week_name: String,
    pub color: [u8; 3],
    pub difficulties: Vec<FreeplayDifficulty>,
    pub bpm: f32,
}

#[derive(Clone, Debug)]
struct FreeplayModpack {
    folder: String,
    display_name: String,
}

fn songs_for_modpack(songs: &[FreeplaySong], folder: &str) -> Vec<FreeplaySong> {
    songs
        .iter()
        .filter(|song| song.mod_dir.eq_ignore_ascii_case(folder))
        .cloned()
        .collect()
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreeplayAction {
    None,
    Launch,
    Preview,
    StopPreview,
    OpenChartPicker,
    OpenGameplayChangers,
    OpenCharacterSelect,
    BackToMainMenu,
}

fn freeplay_mobile_action(input: ControlInputFrame, previewing: bool) -> Option<FreeplayAction> {
    if input.menu_action_b_pressed {
        Some(FreeplayAction::BackToMainMenu)
    } else if input.menu_action_c_pressed {
        Some(FreeplayAction::Preview)
    } else if input.menu_action_d_pressed {
        Some(FreeplayAction::OpenGameplayChangers)
    } else if !previewing && input.menu_action_a_pressed {
        Some(FreeplayAction::Launch)
    } else {
        None
    }
}

pub struct FreeplayState {
    /// Songs currently visible in the selected modpack.
    pub songs: Vec<FreeplaySong>,
    all_songs: Vec<FreeplaySong>,
    modpacks: Vec<FreeplayModpack>,
    selected_modpack: usize,
    pub selected: usize,
    pub difficulty_index: usize,
    /// Psych Freeplay remembers the last difficulty; the initial value is Normal.
    pub last_difficulty_name: String,
    pub status: String,
    background: Option<Texture2D>,
    alphabet_texture: Option<Texture2D>,
    alphabet_atlas: Option<NoteAtlas>,
    vcr_font: Option<Font>,
    icon_textures: HashMap<String, Texture2D>,
    scroll_sound: Option<Sound>,
    lerp_selected: f32,
    hold_time: f32,
    current_bg_color: Color,
    target_bg_color: Color,
    preview_sounds: Vec<Sound>,
    #[cfg(not(target_arch = "wasm32"))]
    preview_playbacks: Vec<SoundPlayback>,
    preview_time_bar: Bar,
    preview_key: String,
    preview_paused: bool,
    preview_seek_direction: i8,
    preview_seek_hold_elapsed: f32,
    preview_seek_repeat_elapsed: f32,
}

impl FreeplayState {
    /// Lightweight placeholder used while the game is on Title/Main Menu.
    /// The full catalogue, textures and song icons load only when Freeplay is opened.
    pub fn unloaded() -> Self {
        let current_bg_color = Color::from_rgba(146, 113, 253, 255);
        Self {
            songs: Vec::new(),
            all_songs: Vec::new(),
            modpacks: vec![FreeplayModpack {
                folder: String::new(),
                display_name: "Base Game".to_string(),
            }],
            selected_modpack: 0,
            selected: 0,
            difficulty_index: 0,
            last_difficulty_name: "Normal".to_string(),
            status: "Freeplay not loaded".to_string(),
            background: None,
            alphabet_texture: None,
            alphabet_atlas: None,
            vcr_font: None,
            icon_textures: HashMap::new(),
            scroll_sound: None,
            lerp_selected: 0.0,
            hold_time: 0.0,
            current_bg_color,
            target_bg_color: current_bg_color,
            preview_sounds: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            preview_playbacks: Vec::new(),
            preview_time_bar: Bar {
                leftBar: WHITE,
                rightBar: BLACK,
                bg: None,
                percent: 0.0,
                bounds: (0.0, 1.0),
                leftToRight: true,
                barCenter: 0.0,
                barWidth: 394.0,
                barHeight: 14.0,
                barOffset: vec2(3.0, 3.0),
                scale_x: 1.0,
                scale_y: 1.0,
                angle: 0.0,
                bg_x: 0.0,
                bg_y: 0.0,
                bg_scale_x: 1.0,
                bg_scale_y: 1.0,
                bg_angle: 0.0,
                bg_alpha: 1.0,
                bg_visible: true,
                x: 0.0,
                y: 0.0,
                alpha: 1.0,
                visible: true,
                enabled: true,
            },
            preview_key: String::new(),
            preview_paused: false,
            preview_seek_direction: 0,
            preview_seek_hold_elapsed: 0.0,
            preview_seek_repeat_elapsed: 0.0,
        }
    }

    pub async fn load() -> Self {
        let all_songs = load_catalog().unwrap_or_default();
        let mut modpacks = vec![FreeplayModpack {
            folder: String::new(),
            display_name: "Base Game".to_string(),
        }];
        for song in &all_songs {
            if song.mod_dir.is_empty()
                || modpacks
                    .iter()
                    .any(|pack| pack.folder.eq_ignore_ascii_case(&song.mod_dir))
            {
                continue;
            }
            modpacks.push(FreeplayModpack {
                folder: song.mod_dir.clone(),
                display_name: mod_support::mod_display_name(&song.mod_dir),
            });
        }
        let songs = songs_for_modpack(&all_songs, "");

        // Psych Engine's original Freeplay assets.
        let background = load_image("assets/images/menuDesat.png").await;
        let alphabet_texture = load_image("assets/images/alphabet.png").await;
        let alphabet_atlas = mod_support::read_asset_text("assets/images/alphabet.xml")
            .ok()
            .map(|xml| NoteAtlas::from_xml(&xml));
        let vcr_font = mod_support::load_ttf_font("assets/fonts/vcr.ttf")
            .await
            .ok();

        let mut icon_textures = HashMap::new();
        let mut icon_sources = all_songs
            .iter()
            .map(|song| (song.asset_mod_dir.clone(), song.character.clone()))
            .collect::<Vec<_>>();
        icon_sources.sort_by_key(|(folder, character)| {
            (folder.to_ascii_lowercase(), character.to_ascii_lowercase())
        });
        icon_sources
            .dedup_by(|a, b| a.0.eq_ignore_ascii_case(&b.0) && a.1.eq_ignore_ascii_case(&b.1));
        for (owner, character) in icon_sources {
            let mod_folder = Some(owner.as_str());
            let candidates = [
                format!("assets/images/icons/icon-{character}.png"),
                format!("assets/images/icons/{character}.png"),
                "assets/images/icons/icon-face.png".to_string(),
            ];
            for candidate in candidates {
                if !mod_support::resolve_asset_path_from_mod(&candidate, mod_folder).is_file() {
                    continue;
                }
                if let Ok(texture) =
                    mod_support::load_texture_from_mod(&candidate, mod_folder).await
                {
                    texture.set_filter(FilterMode::Linear);
                    icon_textures.insert(
                        format!(
                            "{}::{}",
                            owner.to_ascii_lowercase(),
                            character.to_ascii_lowercase()
                        ),
                        texture,
                    );
                    break;
                }
            }
        }

        let scroll_sound = match mod_support::read_asset_bytes("assets/sounds/scrollMenu.ogg") {
            Ok(bytes) => load_sound_from_bytes(&bytes).await.ok(),
            Err(_) => None,
        };
        let preview_time_bar = Bar::new("timeBar", 0.0, 1.0, true, "", "").await;

        let count = songs.len();
        let last_difficulty_name = "Normal".to_string();
        let difficulty_index = songs
            .first()
            .and_then(|song| {
                song.difficulties.iter().position(|difficulty| {
                    difficulty.name.eq_ignore_ascii_case(&last_difficulty_name)
                })
            })
            .unwrap_or(0);
        let current_bg_color = songs
            .first()
            .map_or(Color::from_rgba(146, 113, 253, 255), |song| {
                Color::from_rgba(song.color[0], song.color[1], song.color[2], 255)
            });

        Self {
            songs,
            all_songs,
            modpacks,
            selected_modpack: 0,
            selected: 0,
            difficulty_index,
            last_difficulty_name,
            status: format!("{count} songs loaded in Base Game modpack"),
            background,
            alphabet_texture,
            alphabet_atlas,
            vcr_font,
            icon_textures,
            scroll_sound,
            lerp_selected: 0.0,
            hold_time: 0.0,
            current_bg_color,
            target_bg_color: current_bg_color,
            preview_sounds: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            preview_playbacks: Vec::new(),
            preview_time_bar,
            preview_key: String::new(),
            preview_paused: false,
            preview_seek_direction: 0,
            preview_seek_hold_elapsed: 0.0,
            preview_seek_repeat_elapsed: 0.0,
        }
    }

    pub fn selected_song(&self) -> Option<&FreeplaySong> {
        self.songs.get(self.selected)
    }
    pub fn selected_difficulty(&self) -> Option<&FreeplayDifficulty> {
        self.selected_song()?
            .difficulties
            .get(self.difficulty_index)
    }
    pub fn selected_chart_path(&self) -> Option<PathBuf> {
        Some(self.selected_difficulty()?.chart_path.clone())
    }

    /// Returns every chart variant available for a song, in Psych difficulty order.
    /// The Freeplay catalogue is preferred; sibling JSON files are used for custom
    /// charts that were opened through the chart picker.
    pub fn difficulties_for_chart(&self, chart_path: &Path) -> Vec<FreeplayDifficulty> {
        if let Some(song) = self.songs.iter().find(|song| {
            song.difficulties
                .iter()
                .any(|difficulty| paths_match(&difficulty.chart_path, chart_path))
        }) {
            return song.difficulties.clone();
        }

        let parent = chart_path.parent().unwrap_or_else(|| Path::new("."));
        let parent_key = parent
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if let Some(song) = self
            .songs
            .iter()
            .find(|song| song.key.eq_ignore_ascii_case(parent_key))
        {
            return song.difficulties.clone();
        }

        let chart_stem = chart_path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default();
        let base_key = if !parent_key.is_empty()
            && (chart_stem.eq_ignore_ascii_case(parent_key)
                || chart_stem
                    .to_ascii_lowercase()
                    .starts_with(&format!("{}-", parent_key.to_ascii_lowercase())))
        {
            parent_key.to_string()
        } else {
            strip_known_difficulty_suffix(chart_stem).to_string()
        };

        let mut result = Vec::new();
        for name in ["Easy", "Normal", "Hard"] {
            let path = difficulty_path(parent, &base_key, name);
            if path.is_file() {
                result.push(FreeplayDifficulty {
                    name: name.to_string(),
                    chart_path: path,
                });
            }
        }

        // Support additional custom difficulty names using the same
        // song-name-difficulty.json convention as Psych Engine.
        let prefix = format!("{base_key}-").to_ascii_lowercase();
        if let Ok(entries) = fs::read_dir(parent) {
            let mut custom = entries
                .flatten()
                .filter_map(|entry| {
                    let path = entry.path();
                    if !path.is_file()
                        || path
                            .extension()
                            .and_then(|ext| ext.to_str())
                            .is_none_or(|ext| !ext.eq_ignore_ascii_case("json"))
                    {
                        return None;
                    }
                    let stem = path.file_stem()?.to_str()?;
                    let stem_lower = stem.to_ascii_lowercase();
                    let suffix = stem_lower.strip_prefix(&prefix)?;
                    if suffix.is_empty() || ["easy", "normal", "hard"].contains(&suffix) {
                        return None;
                    }
                    Some(FreeplayDifficulty {
                        name: humanize_difficulty(suffix),
                        chart_path: path,
                    })
                })
                .collect::<Vec<_>>();
            custom.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
            result.extend(custom);
        }

        if result.is_empty() && chart_path.is_file() {
            result.push(FreeplayDifficulty {
                name: difficulty_name_from_path(chart_path, &base_key),
                chart_path: chart_path.to_path_buf(),
            });
        }
        result
    }

    pub fn difficulty_name_for_chart(&self, chart_path: &Path) -> String {
        if let Some(difficulty) = self
            .difficulties_for_chart(chart_path)
            .iter()
            .find(|difficulty| paths_match(&difficulty.chart_path, chart_path))
        {
            return difficulty.name.clone();
        }

        let parent_key = chart_path
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let stem = chart_path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or_default();
        let base_key = if parent_key.is_empty() {
            strip_known_difficulty_suffix(stem)
        } else {
            parent_key
        };
        difficulty_name_from_path(chart_path, base_key)
    }

    pub fn remember_difficulty(&mut self, name: &str) {
        if name.trim().is_empty() {
            return;
        }
        self.last_difficulty_name = name.to_string();
        self.restore_last_difficulty();
    }

    pub fn handle_input(&mut self, elapsed: f32, extra_input: ControlInputFrame) -> FreeplayAction {
        // Modpack navigation is available both in the song list and while its
        // audio preview is playing. Switching packs always stops the preview.
        let mut modpack_change = 0;
        if is_key_pressed(KeyCode::Q) {
            modpack_change -= 1;
        }
        if is_key_pressed(KeyCode::E) {
            modpack_change += 1;
        }
        if modpack_change != 0 {
            self.change_modpack(modpack_change);
        }

        if !self.preview_sounds.is_empty() {
            if is_key_pressed(KeyCode::Tab) {
                return FreeplayAction::OpenCharacterSelect;
            }
            // Horizontal controls seek while previewing. The mobile pad
            // keeps B=exit, C=pause/resume and D=gameplay changers.
            self.update_preview_seek(elapsed, extra_input);
            if let Some(action) = freeplay_mobile_action(extra_input, true) {
                return action;
            }
            if extra_input.back_pressed {
                // ESC exits the audio preview first; a second ESC leaves Freeplay.
                self.stop_preview();
                return FreeplayAction::None;
            }
            if extra_input.accept_pressed || extra_input.space_pressed {
                return FreeplayAction::Preview;
            }
            return FreeplayAction::None;
        }

        if extra_input.back_pressed || extra_input.menu_action_b_pressed {
            return FreeplayAction::BackToMainMenu;
        }

        if let Some(action) = freeplay_mobile_action(extra_input, false) {
            if self.songs.is_empty() && action == FreeplayAction::Launch {
                return FreeplayAction::None;
            }
            return action;
        }

        if is_key_pressed(KeyCode::Tab) {
            return FreeplayAction::OpenCharacterSelect;
        }

        if self.songs.is_empty() {
            return if is_key_pressed(KeyCode::F1) {
                FreeplayAction::OpenChartPicker
            } else {
                FreeplayAction::None
            };
        }
        let shift = if is_key_down(KeyCode::LeftShift)
            || is_key_down(KeyCode::RightShift)
            || extra_input.shift_held
        {
            3
        } else {
            1
        };
        let up = extra_input.ui_up_held;
        let down = extra_input.ui_down_held;
        let direction = if up {
            -1
        } else if down {
            1
        } else {
            0
        };

        if is_key_pressed(KeyCode::Home) {
            self.select_index(0);
            self.play_scroll_sound();
            self.hold_time = 0.0;
        } else if is_key_pressed(KeyCode::End) {
            self.select_index(self.songs.len() - 1);
            self.play_scroll_sound();
            self.hold_time = 0.0;
        } else if direction != 0 {
            if (direction < 0 && extra_input.ui_up_pressed)
                || (direction > 0 && extra_input.ui_down_pressed)
            {
                self.change_selection(direction * shift);
                self.hold_time = 0.0;
            } else {
                let previous = self.hold_time;
                self.hold_time += elapsed;
                if self.hold_time > 0.5 {
                    let old_step = (((previous - 0.5).max(0.0)) * 10.0).floor() as i32;
                    let new_step = (((self.hold_time - 0.5).max(0.0)) * 10.0).floor() as i32;
                    if new_step > old_step {
                        self.change_selection(direction * shift * (new_step - old_step));
                    }
                }
            }
        } else {
            self.hold_time = 0.0;
        }

        let mut move_diff = 0;
        if extra_input.ui_left_pressed {
            move_diff -= 1;
        }
        if extra_input.ui_right_pressed {
            move_diff += 1;
        }
        if move_diff != 0 {
            self.change_difficulty(move_diff);
        }
        if is_key_pressed(KeyCode::F1) {
            return FreeplayAction::OpenChartPicker;
        }
        if is_key_pressed(KeyCode::LeftControl) || is_key_pressed(KeyCode::RightControl) {
            return FreeplayAction::OpenGameplayChangers;
        }
        if is_key_pressed(KeyCode::Space) || extra_input.space_pressed {
            return FreeplayAction::Preview;
        }
        if extra_input.accept_pressed {
            return FreeplayAction::Launch;
        }
        FreeplayAction::None
    }

    pub fn is_previewing(&self) -> bool {
        !self.preview_sounds.is_empty()
    }

    fn change_modpack(&mut self, change: i32) {
        if self.modpacks.len() <= 1 || change == 0 {
            return;
        }
        self.stop_preview();
        self.selected_modpack =
            (self.selected_modpack as i32 + change).rem_euclid(self.modpacks.len() as i32) as usize;
        let folder = self.modpacks[self.selected_modpack].folder.clone();
        self.songs = songs_for_modpack(&self.all_songs, &folder);
        self.selected = 0;
        self.lerp_selected = 0.0;
        self.hold_time = 0.0;
        self.restore_last_difficulty();
        self.update_target_color();
        let name = self.modpacks[self.selected_modpack].display_name.clone();
        self.status = format!("Modpack: {name} ({} songs)", self.songs.len());
    }

    fn selected_modpack_name(&self) -> &str {
        self.modpacks
            .get(self.selected_modpack)
            .map_or("Base Game", |pack| pack.display_name.as_str())
    }

    fn update_preview_seek(&mut self, elapsed: f32, input: ControlInputFrame) {
        const INITIAL_DELAY: f32 = 10.0 / 60.0;
        const REPEAT_INTERVAL: f32 = 2.0 / 60.0;

        let left_pressed = input.ui_left_pressed;
        let right_pressed = input.ui_right_pressed;
        let left_held = input.ui_left_held;
        let right_held = input.ui_right_held;

        let pressed_direction = if left_pressed && !right_pressed {
            -1
        } else if right_pressed && !left_pressed {
            1
        } else {
            0
        };

        if pressed_direction != 0 {
            self.preview_seek_direction = pressed_direction;
            self.preview_seek_hold_elapsed = 0.0;
            self.preview_seek_repeat_elapsed = 0.0;
            self.seek_preview_by(pressed_direction as f64);
            return;
        }

        let held_direction = if left_held && !right_held {
            -1
        } else if right_held && !left_held {
            1
        } else {
            0
        };

        if held_direction == 0 {
            self.preview_seek_direction = 0;
            self.preview_seek_hold_elapsed = 0.0;
            self.preview_seek_repeat_elapsed = 0.0;
            return;
        }

        if held_direction != self.preview_seek_direction {
            self.preview_seek_direction = held_direction;
            self.preview_seek_hold_elapsed = 0.0;
            self.preview_seek_repeat_elapsed = 0.0;
            return;
        }

        let previous_hold = self.preview_seek_hold_elapsed;
        self.preview_seek_hold_elapsed += elapsed.max(0.0);
        let previous_repeatable = (previous_hold - INITIAL_DELAY).max(0.0);
        let current_repeatable = (self.preview_seek_hold_elapsed - INITIAL_DELAY).max(0.0);
        self.preview_seek_repeat_elapsed += current_repeatable - previous_repeatable;

        while self.preview_seek_repeat_elapsed >= REPEAT_INTERVAL {
            self.seek_preview_by(held_direction as f64);
            self.preview_seek_repeat_elapsed -= REPEAT_INTERVAL;
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn seek_preview_by(&mut self, delta_seconds: f64) {
        let Some(clock) = self.preview_playbacks.first() else {
            return;
        };
        let duration = clock.duration_seconds();
        if duration <= 0.0 {
            return;
        }

        let max_position = (duration - 0.02).max(0.0);
        let target = (clock.position_seconds() + delta_seconds).clamp(0.0, max_position);
        for playback in &self.preview_playbacks {
            playback.set_position_seconds(target);
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn seek_preview_by(&mut self, _delta_seconds: f64) {}

    fn play_scroll_sound(&self) {
        if let Some(sound) = self.scroll_sound.as_ref() {
            play_sound(
                sound,
                PlaySoundParams {
                    looped: false,
                    volume: 0.4,
                },
            );
        }
    }

    fn select_index(&mut self, index: usize) {
        if self.songs.is_empty() {
            return;
        }
        self.stop_preview();
        self.selected = index.min(self.songs.len() - 1);
        self.restore_last_difficulty();
        self.update_target_color();
    }
    pub fn change_selection(&mut self, change: i32) {
        if self.songs.is_empty() || change == 0 {
            return;
        }
        self.stop_preview();
        self.selected =
            (self.selected as i32 + change).rem_euclid(self.songs.len() as i32) as usize;
        self.restore_last_difficulty();
        self.update_target_color();
        self.play_scroll_sound();
        self.status = format!("Selected {}", self.songs[self.selected].name);
    }
    pub fn change_difficulty(&mut self, change: i32) {
        let count = self
            .selected_song()
            .map_or(0, |song| song.difficulties.len());
        if count == 0 || change == 0 {
            return;
        }
        self.stop_preview();
        self.difficulty_index =
            (self.difficulty_index as i32 + change).rem_euclid(count as i32) as usize;
        let name = self
            .selected_difficulty()
            .map_or_else(String::new, |difficulty| difficulty.name.clone());
        if !name.is_empty() {
            self.last_difficulty_name = name.clone();
        }
        self.status = format!("{name} difficulty selected");
    }

    fn update_target_color(&mut self) {
        let color = self.selected_song().map(|song| song.color);
        if let Some(color) = color {
            self.target_bg_color = Color::from_rgba(color[0], color[1], color[2], 255);
        }
    }

    fn restore_last_difficulty(&mut self) {
        let target = self.last_difficulty_name.clone();
        let index = self
            .selected_song()
            .and_then(|song| {
                song.difficulties
                    .iter()
                    .position(|difficulty| difficulty.name.eq_ignore_ascii_case(&target))
            })
            .unwrap_or(0);
        self.difficulty_index = index;
    }

    pub async fn toggle_preview(&mut self) {
        let Some(song) = self.selected_song() else {
            return;
        };
        let key = song.key.clone();
        let song_name = song.name.clone();
        let chart_path = self.selected_chart_path();
        let mod_folder = song.asset_mod_dir.clone();

        if self.preview_key == key && !self.preview_sounds.is_empty() {
            if self.preview_paused {
                #[cfg(not(target_arch = "wasm32"))]
                for sound in &self.preview_sounds {
                    resume_sound(sound);
                }
                self.preview_paused = false;
                self.status = format!("PLAYING: {}", song_name);
            } else {
                #[cfg(not(target_arch = "wasm32"))]
                for sound in &self.preview_sounds {
                    pause_sound(sound);
                }
                self.preview_paused = true;
                self.status = format!("PLAYING: {} (PAUSED)", song_name);
            }
            return;
        }
        self.stop_preview();

        let Some(inst_path) = find_song_stem(&key, "Inst", &mod_folder) else {
            self.status = format!("No instrumental preview for {}", song_name);
            return;
        };
        let inst_bytes = match fs::read(&inst_path) {
            Ok(bytes) => bytes,
            Err(error) => {
                self.status = format!("Preview read error: {error}");
                return;
            }
        };
        let inst = match load_sound_from_bytes(&inst_bytes).await {
            Ok(sound) => sound,
            Err(error) => {
                self.status = format!("Instrumental preview decode error: {error}");
                return;
            }
        };

        let mut sounds = vec![inst];
        let (needs_voices, player_character, opponent_character) =
            read_preview_voice_info(chart_path.as_deref());

        if needs_voices {
            let player_suffix = character_vocal_suffix(&player_character, &mod_folder)
                .unwrap_or_else(|| "Player".to_string());
            let player_path = find_song_stem(&key, &format!("Voices-{player_suffix}"), &mod_folder)
                .or_else(|| find_song_stem(&key, "Voices", &mod_folder));
            if let Some(path) = player_path {
                if let Ok(bytes) = fs::read(path) {
                    if let Ok(sound) = load_sound_from_bytes(&bytes).await {
                        sounds.push(sound);
                    }
                }
            }

            let opponent_suffix = character_vocal_suffix(&opponent_character, &mod_folder)
                .unwrap_or_else(|| "Opponent".to_string());
            if let Some(path) =
                find_song_stem(&key, &format!("Voices-{opponent_suffix}"), &mod_folder)
            {
                if let Ok(bytes) = fs::read(path) {
                    if let Ok(sound) = load_sound_from_bytes(&bytes).await {
                        sounds.push(sound);
                    }
                }
            }
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            let sound_refs: Vec<&Sound> = sounds.iter().collect();
            self.preview_playbacks = play_sounds_synced(&sound_refs);
            for sound in &sounds {
                set_sound_volume(sound, 0.75);
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            for sound in &sounds {
                play_sound(
                    sound,
                    PlaySoundParams {
                        looped: false,
                        volume: 0.75,
                    },
                );
            }
        }

        self.preview_sounds = sounds;
        self.preview_key = key;
        self.preview_paused = false;
        self.status = if needs_voices && self.preview_sounds.len() > 1 {
            format!("Previewing {} with vocals", song_name)
        } else {
            format!("Previewing {}", song_name)
        };
    }

    pub fn draw_mod_transmit_prompt(&self, yes_selected: bool) {
        // Keep Freeplay visible behind a compact confirmation window, like a
        // Psych-style "Start?" prompt instead of replacing the whole screen.
        draw_rectangle(
            0.0,
            0.0,
            CANVAS_WIDTH,
            CANVAS_HEIGHT,
            Color::new(0.0, 0.0, 0.0, 0.72),
        );
        draw_rectangle(
            220.0,
            190.0,
            840.0,
            440.0,
            Color::new(0.035, 0.03, 0.055, 0.98),
        );
        draw_rectangle(220.0, 190.0, 840.0, 8.0, Color::new(0.72, 0.18, 0.62, 1.0));

        let mod_name = self
            .selected_song()
            .map(|song| song.mod_dir.as_str())
            .filter(|name| !name.is_empty())
            .unwrap_or("UNKNOWN MOD");

        if let (Some(texture), Some(atlas)) =
            (self.alphabet_texture.as_ref(), self.alphabet_atlas.as_ref())
        {
            let title = "TRANSMIT THIS MOD?";
            let title_width = title.chars().count() as f32 * 40.0;
            draw_psych_alphabet(
                texture,
                atlas,
                title,
                ((CANVAS_WIDTH - title_width) * 0.5).max(30.0),
                255.0,
                0.95,
                0.9,
            );
            for (line, y) in [
                ("THE OTHER PLAYER NEEDS THIS MOD", 345.0),
                ("TO PLAY THE SELECTED SONG", 415.0),
            ] {
                let width = line.chars().count() as f32 * 34.0;
                draw_psych_alphabet(
                    texture,
                    atlas,
                    line,
                    ((CANVAS_WIDTH - width) * 0.5).max(30.0),
                    y,
                    0.8,
                    0.82,
                );
            }
            let mod_label = format!("MOD: {}", mod_name.to_ascii_uppercase());
            let width = mod_label.chars().count() as f32 * 18.0;
            draw_text(
                &mod_label,
                ((CANVAS_WIDTH - width) * 0.5).max(35.0),
                475.0,
                22.0,
                LIGHTGRAY,
            );
            draw_rectangle(
                420.0,
                520.0,
                180.0,
                76.0,
                if yes_selected {
                    Color::new(0.45, 0.08, 0.42, 0.98)
                } else {
                    Color::new(0.08, 0.08, 0.1, 0.95)
                },
            );
            draw_rectangle(
                680.0,
                520.0,
                180.0,
                76.0,
                if !yes_selected {
                    Color::new(0.45, 0.08, 0.42, 0.98)
                } else {
                    Color::new(0.08, 0.08, 0.1, 0.95)
                },
            );
            draw_psych_alphabet(texture, atlas, "YES", 485.0, 530.0, 0.95, 0.85);
            draw_psych_alphabet(texture, atlas, "NO", 745.0, 530.0, 0.95, 0.85);
        } else {
            draw_text("TRANSMIT THIS MOD?", 390.0, 275.0, 44.0, WHITE);
            draw_text("THE OTHER PLAYER NEEDS THIS MOD", 305.0, 355.0, 28.0, WHITE);
            draw_text("TO PLAY THE SELECTED SONG", 370.0, 410.0, 28.0, WHITE);
            draw_text(&format!("MOD: {}", mod_name), 470.0, 475.0, 22.0, LIGHTGRAY);
            draw_text(
                if yes_selected {
                    "[ YES ]       NO"
                } else {
                    "YES       [ NO ]"
                },
                460.0,
                565.0,
                38.0,
                WHITE,
            );
        }
        draw_text(
            "LEFT / RIGHT TO SELECT   -   ENTER TO CONFIRM   -   ESC TO CANCEL",
            275.0,
            660.0,
            18.0,
            LIGHTGRAY,
        );
    }

    pub fn stop_preview(&mut self) {
        for sound in self.preview_sounds.drain(..) {
            stop_sound(&sound);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.preview_playbacks.clear();
        }
        self.preview_key.clear();
        self.preview_paused = false;
        self.preview_seek_direction = 0;
        self.preview_seek_hold_elapsed = 0.0;
        self.preview_seek_repeat_elapsed = 0.0;
    }

    pub fn editor_items(&self) -> Vec<LayoutItem> {
        vec![
            LayoutItem {
                id: "freeplay.background".into(),
                label: "Freeplay background".into(),
                rect: Rect::new(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT),
            },
            LayoutItem {
                id: "freeplay.song_list".into(),
                label: "Song list".into(),
                rect: Rect::new(50.0, 90.0, 900.0, 570.0),
            },
            LayoutItem {
                id: "freeplay.top_panel".into(),
                label: if self.preview_sounds.is_empty() {
                    "Personal best panel"
                } else {
                    "Music player panel"
                }
                .into(),
                rect: Rect::new(0.0, 0.0, CANVAS_WIDTH, 100.0),
            },
            LayoutItem {
                id: "freeplay.bottom_hint".into(),
                label: "Bottom controls hint".into(),
                rect: Rect::new(0.0, CANVAS_HEIGHT - 30.0, CANVAS_WIDTH, 30.0),
            },
        ]
    }

    pub fn draw(&mut self, elapsed: f32, editor: &LayoutEditor) {
        let w = CANVAS_WIDTH;
        let h = CANVAS_HEIGHT;

        let selection_target = self.selected as f32;
        let selection_lerp = 1.0 - (-elapsed * 9.6).exp();
        self.lerp_selected += (selection_target - self.lerp_selected) * selection_lerp;
        if (selection_target - self.lerp_selected).abs() < 0.001 {
            self.lerp_selected = selection_target;
        }
        let color_lerp = 1.0 - (-elapsed * 1.0).exp();
        self.current_bg_color = lerp_color(self.current_bg_color, self.target_bg_color, color_lerp);

        clear_background(BLACK);
        if let Some(background) = self.background.as_ref() {
            let bg = editor.rect("freeplay.background", Rect::new(0.0, 0.0, w, h));
            draw_texture_ex(
                background,
                bg.x,
                bg.y,
                self.current_bg_color,
                DrawTextureParams {
                    dest_size: Some(vec2(bg.w, bg.h)),
                    ..Default::default()
                },
            );
        } else {
            clear_background(self.current_bg_color);
        }

        self.draw_song_list(editor);
        if self.preview_sounds.is_empty() {
            self.draw_personal_best(w, editor);
            self.draw_bottom_hint(w, h, false, editor);
        } else {
            self.draw_music_player(w, editor);
            self.draw_bottom_hint(w, h, true, editor);
        }
    }

    fn draw_song_list(&self, editor: &LayoutEditor) {
        // The modpack indicator is the first list entry. It shares the song
        // spacing and stays fully opaque, but navigation only indexes songs.
        let group_title = format!("< {} >", self.selected_modpack_name().to_uppercase());
        let header_distance = -1.0 - self.lerp_selected;
        let header_position = editor.point(
            "freeplay.song_list",
            vec2(50.0, 90.0),
            vec2(
                90.0 + header_distance * 20.0,
                320.0 + header_distance * 1.3 * 120.0,
            ),
        );
        let scale = editor.scale("freeplay.song_list");
        if header_distance >= -4.0 {
            if let (Some(alphabet_texture), Some(alphabet_atlas)) =
                (self.alphabet_texture.as_ref(), self.alphabet_atlas.as_ref())
            {
                draw_psych_alphabet(
                    alphabet_texture,
                    alphabet_atlas,
                    &group_title,
                    header_position.x,
                    header_position.y,
                    1.0,
                    scale,
                );
            } else {
                draw_text_ex(
                    &group_title,
                    header_position.x,
                    header_position.y,
                    TextParams {
                        font_size: (54.0 * scale) as u16,
                        color: WHITE,
                        ..Default::default()
                    },
                );
            }
        }

        if self.songs.is_empty() {
            if let (Some(alphabet_texture), Some(alphabet_atlas)) =
                (self.alphabet_texture.as_ref(), self.alphabet_atlas.as_ref())
            {
                draw_psych_alphabet(
                    alphabet_texture,
                    alphabet_atlas,
                    "NO SONGS IN THIS MODPACK",
                    140.0,
                    320.0,
                    0.75,
                    0.75,
                );
            } else {
                draw_text("NO SONGS IN THIS MODPACK", 390.0, 350.0, 28.0, WHITE);
            }
            return;
        }

        let (Some(alphabet_texture), Some(alphabet_atlas)) =
            (self.alphabet_texture.as_ref(), self.alphabet_atlas.as_ref())
        else {
            if let Some(song) = self.selected_song() {
                let p = editor.point("freeplay.song_list", vec2(50.0, 90.0), vec2(90.0, 320.0));
                draw_text_ex(
                    &song.name,
                    p.x,
                    p.y,
                    TextParams {
                        font_size: (54.0 * scale) as u16,
                        color: WHITE,
                        ..Default::default()
                    },
                );
            }
            return;
        };

        // Psych uses a draw distance of four, with a 20 px horizontal and
        // 156 px vertical offset per item around the selected song.
        let min = (self.lerp_selected - 4.0).floor().max(0.0) as usize;
        let max = (self.lerp_selected + 4.0)
            .ceil()
            .min(self.songs.len() as f32) as usize;
        for index in min..max {
            let distance = index as f32 - self.lerp_selected;
            let base_x = 90.0 + distance * 20.0;
            let base_y = 320.0 + distance * 1.3 * 120.0;
            let position =
                editor.point("freeplay.song_list", vec2(50.0, 90.0), vec2(base_x, base_y));
            let x = position.x;
            let y = position.y;
            let alpha = if index == self.selected { 1.0 } else { 0.6 };
            let song = &self.songs[index];

            let title_width = draw_psych_alphabet(
                alphabet_texture,
                alphabet_atlas,
                &song.name,
                x,
                y,
                alpha,
                scale,
            );
            let icon_key = format!(
                "{}::{}",
                song.asset_mod_dir.to_ascii_lowercase(),
                song.character.to_ascii_lowercase()
            );
            if let Some(icon) = self.icon_textures.get(&icon_key) {
                let frame_width = if icon.width() >= icon.height() * 1.8 {
                    icon.width() / 2.0
                } else {
                    icon.width()
                };
                draw_texture_ex(
                    icon,
                    x + title_width + 12.0 * scale,
                    y - 30.0 * scale,
                    Color::new(1.0, 1.0, 1.0, alpha),
                    DrawTextureParams {
                        dest_size: Some(vec2(frame_width * scale, icon.height() * scale)),
                        source: Some(Rect::new(0.0, 0.0, frame_width, icon.height())),
                        ..Default::default()
                    },
                );
            }
        }
    }

    fn draw_personal_best(&self, screen_width: f32, editor: &LayoutEditor) {
        let panel = editor.rect(
            "freeplay.top_panel",
            Rect::new(0.0, 0.0, screen_width, 66.0),
        );
        let scale = editor.scale("freeplay.top_panel");
        draw_rectangle(
            panel.x,
            panel.y,
            panel.w,
            panel.h,
            Color::new(0.0, 0.0, 0.0, 0.6),
        );

        let score = "PERSONAL BEST: 0 (0.00%)";
        let score_width = measure_text(score, self.vcr_font.as_ref(), 32, scale).width;
        self.draw_vcr_text(
            score,
            panel.x + (panel.w - score_width) * 0.5,
            panel.y + 34.0 * scale,
            32,
            WHITE,
            scale,
        );

        let difficulty = self
            .selected_difficulty()
            .map_or("NORMAL", |value| value.name.as_str())
            .to_uppercase();
        let difficulty_text = if self
            .selected_song()
            .is_some_and(|song| song.difficulties.len() > 1)
        {
            format!("< {difficulty} >")
        } else {
            difficulty
        };
        let difficulty_width =
            measure_text(&difficulty_text, self.vcr_font.as_ref(), 24, scale).width;
        self.draw_vcr_text(
            &difficulty_text,
            panel.x + (panel.w - difficulty_width) * 0.5,
            panel.y + 62.0 * scale,
            24,
            WHITE,
            scale,
        );
    }

    fn draw_music_player(&mut self, screen_width: f32, editor: &LayoutEditor) {
        // Keep the preview player full-width, with the song title and PlayState
        // time-bar centered as in the original Freeplay music player.
        let panel = editor.rect(
            "freeplay.top_panel",
            Rect::new(0.0, 0.0, screen_width, 100.0),
        );
        let scale = editor.scale("freeplay.top_panel");
        draw_rectangle(
            panel.x,
            panel.y,
            panel.w,
            panel.h,
            Color::new(0.0, 0.0, 0.0, 0.6),
        );

        let song_name = self
            .selected_song()
            .map_or("UNKNOWN", |song| song.name.as_str());
        let label = if self.preview_paused {
            format!("PLAYING: {song_name} (PAUSED)")
        } else {
            format!("PLAYING: {song_name}")
        };
        let width = measure_text(&label, self.vcr_font.as_ref(), 32, scale).width;
        self.draw_vcr_text(
            &label,
            panel.x + (panel.w - width) * 0.5,
            panel.y + 34.0 * scale,
            32,
            WHITE,
            scale,
        );

        #[cfg(not(target_arch = "wasm32"))]
        let (position_seconds, duration_seconds) =
            self.preview_playbacks.first().map_or((0.0, 0.0), |clock| {
                (clock.position_seconds(), clock.duration_seconds())
            });
        #[cfg(target_arch = "wasm32")]
        let (position_seconds, duration_seconds) = (0.0, 0.0);

        let progress = if duration_seconds > 0.0 {
            (position_seconds / duration_seconds).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        self.preview_time_bar.setBounds(0.0, 1.0);
        self.preview_time_bar.updateValue(progress);
        self.preview_time_bar.x = panel.x + (panel.w - self.preview_time_bar.width() * scale) * 0.5;
        self.preview_time_bar.y = panel.y + 52.0 * scale;
        // Bar fill and frame are separate objects; keep the frame attached to the fill.
        self.preview_time_bar.bg_x = self.preview_time_bar.x;
        self.preview_time_bar.bg_y = self.preview_time_bar.y;
        self.preview_time_bar.alpha = 1.0;
        self.preview_time_bar.visible = true;
        self.preview_time_bar.draw();
    }

    fn draw_bottom_hint(
        &self,
        screen_width: f32,
        screen_height: f32,
        previewing: bool,
        editor: &LayoutEditor,
    ) {
        let hint_rect = editor.rect(
            "freeplay.bottom_hint",
            Rect::new(0.0, screen_height - 26.0, screen_width, 26.0),
        );
        let scale = editor.scale("freeplay.bottom_hint");
        draw_rectangle(
            hint_rect.x,
            hint_rect.y,
            hint_rect.w,
            hint_rect.h,
            Color::new(0.0, 0.0, 0.0, 0.6),
        );
        #[cfg(target_os = "android")]
        let hint = if previewing {
            "LEFT / RIGHT: SEEK 1 SEC  /  B: PAUSE  /  D: EXIT PREVIEW"
        } else {
            "A PLAY / B BACK / C PREVIEW / D CHANGERS / Q-E MODPACK"
        };
        #[cfg(not(target_os = "android"))]
        let hint = if previewing {
            "LEFT / RIGHT: SEEK 1 SEC  /  SPACE: PAUSE  /  ESC: EXIT  /  Q-E: MODPACK"
        } else {
            "ENTER PLAY / ESC BACK / SPACE PREVIEW / CTRL CHANGERS / TAB CHARACTER / Q-E MODPACK"
        };
        let width = measure_text(hint, self.vcr_font.as_ref(), 16, scale).width;
        self.draw_vcr_text(
            hint,
            hint_rect.x + (hint_rect.w - width) * 0.5,
            hint_rect.y + 19.0 * scale,
            16,
            WHITE,
            scale,
        );
    }

    fn draw_vcr_text(&self, value: &str, x: f32, y: f32, size: u16, color: Color, scale: f32) {
        draw_text_ex(
            value,
            x,
            y,
            TextParams {
                font: self.vcr_font.as_ref(),
                font_size: size,
                font_scale: scale,
                font_scale_aspect: 1.0,
                color,
                ..Default::default()
            },
        );
    }
}
pub fn draw_psych_alphabet(
    texture: &Texture2D,
    atlas: &NoteAtlas,
    text: &str,
    x: f32,
    y: f32,
    alpha: f32,
    object_scale: f32,
) -> f32 {
    let mut glyphs: Vec<(Option<crate::objects::note_atlas::AtlasFrame>, f32)> = Vec::new();
    let mut total_width = 0.0;

    for character in text.chars() {
        if character.is_whitespace() {
            glyphs.push((None, 28.0));
            total_width += 28.0;
            continue;
        }

        let animation = match character {
            '\'' => "apostrophe".to_string(),
            '"' => "quote".to_string(),
            '!' => "exclamation".to_string(),
            '?' => "question".to_string(),
            '.' => "period".to_string(),
            ',' => "comma".to_string(),
            '/' => "forward slash".to_string(),
            '\\' => "back slash".to_string(),
            _ => character.to_lowercase().to_string(),
        };
        let prefix = format!("{animation} bold instance 100");
        let frame = atlas
            .frame(&prefix, 0)
            .or_else(|| atlas.frame("question bold instance 100", 0))
            .cloned();
        let advance = frame.as_ref().map_or(48.0, |frame| frame.frame_width);
        total_width += advance;
        glyphs.push((frame, advance));
    }

    let fit_scale = if total_width > 980.0 {
        980.0 / total_width
    } else {
        1.0
    };
    let scale = fit_scale * object_scale;
    let mut cursor = 0.0;
    for (frame, advance) in glyphs {
        if let Some(frame) = frame {
            draw_texture_ex(
                texture,
                x + (cursor + frame.frame_x) * scale,
                y + (70.0 - frame.frame_height + frame.frame_y) * scale,
                Color::new(1.0, 1.0, 1.0, alpha),
                DrawTextureParams {
                    dest_size: Some(vec2(frame.source.w * scale, frame.source.h * scale)),
                    source: Some(frame.source),
                    ..Default::default()
                },
            );
        }
        cursor += advance;
    }
    total_width * scale
}

fn lerp_color(from: Color, to: Color, amount: f32) -> Color {
    Color::new(
        from.r + (to.r - from.r) * amount,
        from.g + (to.g - from.g) * amount,
        from.b + (to.b - from.b) * amount,
        from.a + (to.a - from.a) * amount,
    )
}

fn format_elapsed(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    format!("{:02}:{:02}", total / 60, total % 60)
}

pub fn load_catalog() -> Result<Vec<FreeplaySong>, String> {
    let manager_available = mod_support::manager().is_some();
    let mut sources = Vec::<(String, Vec<String>)>::new();
    if manager_available {
        sources.push((String::new(), mod_support::discover_week_ids_from_mod("")));
        for folder in mod_support::enabled_mod_folders() {
            sources.push((
                folder.clone(),
                mod_support::discover_week_ids_from_mod(&folder),
            ));
        }
    } else {
        sources.push((
            String::new(),
            mod_support::merged_text_lines("assets/weeks/weekList.txt"),
        ));
    }

    let mut songs = Vec::new();
    for (owner, week_ids) in sources {
        for week_id in week_ids.iter().map(String::as_str) {
            let logical_week = Path::new("assets/weeks").join(format!("{week_id}.json"));
            let path = if manager_available {
                mod_support::resolve_asset_path_from_mod(&logical_week, Some(&owner))
            } else {
                mod_support::resolve_asset_path(&logical_week)
            };
            if !path.is_file()
                || (!owner.is_empty()
                    && mod_support::asset_owner_for_path(&path).as_deref() != Some(owner.as_str()))
            {
                // A modpack must provide its own week JSON; otherwise its
                // weekList entry would accidentally duplicate a base week.
                continue;
            }
            let Ok(raw_week) = fs::read_to_string(&path) else {
                continue;
            };
            let Ok(week) = serde_json::from_str::<Value>(&raw_week) else {
                continue;
            };
            if week["hideFreeplay"].as_bool().unwrap_or(false) {
                continue;
            }
            let week_name = week["weekName"]
                .as_str()
                .filter(|v| !v.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| week_id.to_string());
            let diffs = week["difficulties"]
                .as_str()
                .map(|v| {
                    v.split(',')
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .filter(|v: &Vec<String>| !v.is_empty())
                .unwrap_or_else(|| vec!["Easy".into(), "Normal".into(), "Hard".into()]);
            let Some(entries) = week["songs"].as_array() else {
                continue;
            };

            for entry in entries {
                let Some(name) = entry.get(0).and_then(Value::as_str) else {
                    continue;
                };
                let key = format_to_song_path(name);
                if key.is_empty() {
                    continue;
                }
                let character = entry
                    .get(1)
                    .and_then(Value::as_str)
                    .filter(|v| !v.trim().is_empty())
                    .unwrap_or("face")
                    .to_string();
                let color = parse_color(entry.get(2));
                let logical_dir = Path::new("assets/data").join(&key);
                let dir = if manager_available {
                    mod_support::resolve_asset_path_from_mod(&logical_dir, Some(&owner))
                } else {
                    mod_support::resolve_asset_path(&logical_dir)
                };
                let difficulties = diffs
                    .iter()
                    .filter_map(|difficulty| {
                        let chart = difficulty_path(&dir, &key, difficulty);
                        chart.is_file().then(|| FreeplayDifficulty {
                            name: difficulty.clone(),
                            chart_path: chart,
                        })
                    })
                    .collect::<Vec<_>>();
                if difficulties.is_empty() {
                    continue;
                }

                let bpm = read_bpm(&difficulties[0].chart_path).unwrap_or(100.0);
                let asset_mod_dir = mod_folder_for_chart(&difficulties[0].chart_path);
                songs.push(FreeplaySong {
                    name: name.to_string(),
                    key,
                    // A week belongs to the mod that contributed it, even when
                    // its chart reuses an original/base-game chart file.
                    mod_dir: owner.clone(),
                    asset_mod_dir,
                    character,
                    week_id: week_id.to_string(),
                    week_name: week_name.clone(),
                    color,
                    difficulties,
                    bpm,
                });
            }
        }
    }

    if songs.is_empty() {
        Err("No week song entries matched a chart under assets/data/{song}/{song}.json".into())
    } else {
        Ok(songs)
    }
}
fn mod_folder_for_chart(chart: &Path) -> String {
    if let Some(folder) = mod_support::asset_owner_for_path(chart) {
        return folder;
    }

    // Fallback for charts loaded before the mod manager is initialized.
    let root = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
        .join("mods");
    chart
        .strip_prefix(&root)
        .ok()
        .and_then(|relative| relative.components().next())
        .and_then(|component| component.as_os_str().to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or_default()
        .to_string()
}

fn difficulty_path(dir: &Path, key: &str, difficulty: &str) -> PathBuf {
    let diff = format_to_song_path(difficulty);
    let suffix = if diff == "normal" {
        String::new()
    } else {
        format!("-{diff}")
    };
    dir.join(format!("{key}{suffix}.json"))
}

fn paths_match(left: &Path, right: &Path) -> bool {
    let left = fs::canonicalize(left).unwrap_or_else(|_| left.to_path_buf());
    let right = fs::canonicalize(right).unwrap_or_else(|_| right.to_path_buf());
    left.to_string_lossy()
        .replace('/', "\\")
        .eq_ignore_ascii_case(&right.to_string_lossy().replace('/', "\\"))
}

/// Resolves the chart Psych's `loadSong(name, difficulty)` reads:
/// `assets/data/<song>/<song><suffix>.json`, letting mods override base data.
pub fn resolve_song_chart(song_name: &str, difficulty_name: &str) -> Option<PathBuf> {
    let key = format_to_song_path(song_name);
    if key.is_empty() {
        return None;
    }
    let dir = mod_support::resolve_asset_path(Path::new("assets/data").join(&key));
    let chart = difficulty_path(&dir, &key, difficulty_name);
    chart.is_file().then_some(chart)
}

/// Difficulty names for `loadSong(name, difficultyNum)` taken from the week
/// entry, matching Psych's `Difficulty.list` indexing.
pub fn difficulty_names_for_song(song_name: &str) -> Vec<String> {
    let key = format_to_song_path(song_name);
    if key.is_empty() {
        return Vec::new();
    }
    load_catalog()
        .ok()
        .and_then(|songs| {
            songs
                .into_iter()
                .find(|song| song.key.eq_ignore_ascii_case(&key))
        })
        .map(|song| {
            song.difficulties
                .into_iter()
                .map(|difficulty| difficulty.name)
                .collect()
        })
        .unwrap_or_default()
}

fn strip_known_difficulty_suffix(stem: &str) -> &str {
    for suffix in ["-easy", "-normal", "-hard"] {
        if stem.to_ascii_lowercase().ends_with(suffix) {
            return &stem[..stem.len() - suffix.len()];
        }
    }
    stem
}

fn humanize_difficulty(value: &str) -> String {
    value
        .split('-')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn difficulty_name_from_path(path: &Path, base_key: &str) -> String {
    let stem = path
        .file_stem()
        .and_then(|v| v.to_str())
        .unwrap_or_default();
    if stem.eq_ignore_ascii_case(base_key) {
        return "Normal".to_string();
    }
    stem.strip_prefix(&format!("{base_key}-"))
        .map(humanize_difficulty)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Normal".to_string())
}

fn parse_color(value: Option<&Value>) -> [u8; 3] {
    let Some(a) = value.and_then(Value::as_array).filter(|a| a.len() >= 3) else {
        return [146, 113, 253];
    };
    let mut c = [146, 113, 253];
    for i in 0..3 {
        if let Some(v) = a[i].as_i64() {
            c[i] = v.clamp(0, 255) as u8;
        }
    }
    c
}
fn find_song_stem(song_key: &str, stem: &str, mod_folder: &str) -> Option<PathBuf> {
    ["ogg", "mp3"]
        .into_iter()
        .map(|extension| {
            let logical = format!("assets/songs/{song_key}/{stem}.{extension}");
            mod_support::resolve_asset_path_from_mod(&logical, Some(mod_folder))
        })
        .find(|path| path.is_file())
}

fn read_preview_voice_info(chart_path: Option<&Path>) -> (bool, String, String) {
    let Some(path) = chart_path else {
        return (true, "bf".to_string(), "dad".to_string());
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return (true, "bf".to_string(), "dad".to_string());
    };
    let Ok(root) = serde_json::from_str::<Value>(&raw) else {
        return (true, "bf".to_string(), "dad".to_string());
    };
    let song = root
        .get("song")
        .filter(|value| value.is_object())
        .unwrap_or(&root);
    (
        song["needsVoices"].as_bool().unwrap_or(true),
        song["player1"].as_str().unwrap_or("bf").to_string(),
        song["player2"].as_str().unwrap_or("dad").to_string(),
    )
}

fn character_vocal_suffix(character: &str, mod_folder: &str) -> Option<String> {
    let path = mod_support::resolve_asset_path_from_mod(
        Path::new("assets/characters").join(format!("{character}.json")),
        Some(mod_folder),
    );
    let raw = fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&raw).ok()?;
    value["vocals_file"]
        .as_str()
        .map(str::trim)
        .filter(|suffix| !suffix.is_empty())
        .map(str::to_string)
}

fn read_bpm(path: &Path) -> Option<f32> {
    let raw = fs::read_to_string(path).ok()?;
    let root: Value = serde_json::from_str(&raw).ok()?;
    let song = root.get("song").filter(|v| v.is_object()).unwrap_or(&root);
    song["bpm"]
        .as_f64()
        .map(|v| v as f32)
        .filter(|v| v.is_finite() && *v > 0.0)
}
fn format_to_song_path(value: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in value.trim().to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    out.trim_matches('-').to_string()
}
fn album_for_week(id: &str) -> &'static str {
    match id {
        "week3" | "week4" => "volume2",
        "week5" | "week6" | "week7" => "volume3",
        "weekend1" => "expansion1",
        _ => "volume1",
    }
}
async fn load_image(path: &str) -> Option<Texture2D> {
    let tex = mod_support::load_texture(path).await.ok()?;
    tex.set_filter(FilterMode::Linear);
    Some(tex)
}

async fn texture(key: &str) -> Option<Texture2D> {
    let path = Path::new("assets/images").join(key);
    let path = mod_support::resolve_asset_path(path);
    let tex = mod_support::load_texture(path.to_str()?).await.ok()?;
    tex.set_filter(FilterMode::Linear);
    Some(tex)
}

#[cfg(test)]
mod tests {
    use super::{
        FreeplayAction, FreeplayDifficulty, FreeplaySong, album_for_week,
        difficulty_names_for_song, difficulty_path, format_to_song_path, freeplay_mobile_action,
        load_catalog, resolve_song_chart, songs_for_modpack,
    };
    use crate::objects::note_atlas::NoteAtlas;
    use crate::states::input::ControlInputFrame;
    use std::{
        fs,
        path::{Path, PathBuf},
    };
    #[test]
    fn mobile_freeplay_buttons_map_a_play_b_exit_c_preview_and_d_changers() {
        let mut input = ControlInputFrame {
            menu_action_a_pressed: true,
            ..Default::default()
        };
        assert_eq!(
            freeplay_mobile_action(input, false),
            Some(FreeplayAction::Launch)
        );
        assert_eq!(freeplay_mobile_action(input, true), None);

        input = ControlInputFrame {
            menu_action_b_pressed: true,
            ..Default::default()
        };
        assert_eq!(
            freeplay_mobile_action(input, false),
            Some(FreeplayAction::BackToMainMenu)
        );
        assert_eq!(
            freeplay_mobile_action(input, true),
            Some(FreeplayAction::BackToMainMenu)
        );

        input = ControlInputFrame {
            menu_action_c_pressed: true,
            ..Default::default()
        };
        assert_eq!(
            freeplay_mobile_action(input, false),
            Some(FreeplayAction::Preview)
        );
        assert_eq!(
            freeplay_mobile_action(input, true),
            Some(FreeplayAction::Preview)
        );

        input = ControlInputFrame {
            menu_action_d_pressed: true,
            ..Default::default()
        };
        assert_eq!(
            freeplay_mobile_action(input, false),
            Some(FreeplayAction::OpenGameplayChangers)
        );
        assert_eq!(
            freeplay_mobile_action(input, true),
            Some(FreeplayAction::OpenGameplayChangers)
        );
    }

    #[test]
    fn psych_song_names_match_chart_folder_format() {
        assert_eq!(format_to_song_path("Dad Battle"), "dad-battle");
        assert_eq!(format_to_song_path("2Hot"), "2hot");
        assert_eq!(
            format_to_song_path("Winter Horrorland"),
            "winter-horrorland"
        );
    }
    #[test]
    fn difficulty_files_match_psych_freeplay_suffixes() {
        let d = Path::new("assets/data/bopeebo");
        assert_eq!(
            difficulty_path(d, "bopeebo", "Normal"),
            d.join("bopeebo.json")
        );
        assert_eq!(
            difficulty_path(d, "bopeebo", "Easy"),
            d.join("bopeebo-easy.json")
        );
        assert_eq!(
            difficulty_path(d, "bopeebo", "Hard"),
            d.join("bopeebo-hard.json")
        );
    }
    #[test]
    fn psych_original_alphabet_atlas_contains_bold_song_title_glyphs() {
        let xml = fs::read_to_string("assets/images/alphabet.xml")
            .expect("Psych alphabet atlas should be copied into runtime assets");
        let atlas = NoteAtlas::from_xml(&xml);
        for character in ['b', 'o', 'p', 'e', '2', '-'] {
            let prefix = format!("{character} bold instance 100");
            assert!(
                atlas.frame(&prefix, 0).is_some(),
                "missing Psych glyph: {prefix}"
            );
        }
    }

    #[test]
    fn modpack_filter_keeps_same_named_songs_in_their_own_pack() {
        let make_song = |mod_dir: &str, chart: &str| FreeplaySong {
            name: "Same Song".to_string(),
            key: "same-song".to_string(),
            mod_dir: mod_dir.to_string(),
            asset_mod_dir: mod_dir.to_string(),
            character: "bf".to_string(),
            week_id: "week1".to_string(),
            week_name: "Week 1".to_string(),
            color: [146, 113, 253],
            difficulties: vec![FreeplayDifficulty {
                name: "Normal".to_string(),
                chart_path: PathBuf::from(chart),
            }],
            bpm: 100.0,
        };
        let songs = vec![
            make_song("", "assets/data/same-song/same-song.json"),
            make_song("Mod A", "mods/Mod A/assets/data/same-song/same-song.json"),
            make_song("Mod B", "mods/Mod B/assets/data/same-song/same-song.json"),
        ];

        let base = songs_for_modpack(&songs, "");
        let mod_a = songs_for_modpack(&songs, "mod a");
        let mod_b = songs_for_modpack(&songs, "MOD B");
        assert_eq!(base.len(), 1);
        assert_eq!(mod_a.len(), 1);
        assert_eq!(mod_b.len(), 1);
        assert!(
            mod_a[0].difficulties[0]
                .chart_path
                .to_string_lossy()
                .contains("Mod A")
        );
        assert!(
            mod_b[0].difficulties[0]
                .chart_path
                .to_string_lossy()
                .contains("Mod B")
        );
    }

    #[test]
    fn modern_album_mapping_is_stable() {
        assert_eq!(album_for_week("week1"), "volume1");
        assert_eq!(album_for_week("week4"), "volume2");
        assert_eq!(album_for_week("week6"), "volume3");
        assert_eq!(album_for_week("weekend1"), "expansion1");
    }
    #[test]
    fn load_song_resolution_matches_psych_chart_names() {
        let chart = resolve_song_chart("Bopeebo", "Hard").expect("stock Hard chart should exist");
        assert_eq!(
            chart.file_name().and_then(|name| name.to_str()),
            Some("bopeebo-hard.json")
        );
        let normal = resolve_song_chart("Bopeebo", "Normal").expect("stock chart should exist");
        assert_eq!(
            normal.file_name().and_then(|name| name.to_str()),
            Some("bopeebo.json")
        );
        assert_eq!(resolve_song_chart("", "Normal"), None);
        assert_eq!(
            difficulty_names_for_song("Bopeebo"),
            ["Easy", "Normal", "Hard"]
        );
    }

    #[test]
    fn psych_week_files_build_a_real_song_catalog() {
        let songs = load_catalog().expect("week and chart data should exist");
        assert!(
            songs.len() >= 24,
            "expected most stock songs, got {}",
            songs.len()
        );
        assert!(songs.iter().any(|s| s.name == "Bopeebo"));
        assert!(songs.iter().any(|s| s.name == "Darnell"));
        assert!(songs.iter().any(|s| s.name == "2Hot"));
        assert!(songs.iter().all(|s| !s.difficulties.is_empty()));
    }

    #[test]
    fn stock_song_catalog_contains_all_available_pause_difficulties() {
        let songs = load_catalog().expect("week and chart data should exist");
        let bopeebo = songs
            .iter()
            .find(|song| song.key == "bopeebo")
            .expect("Bopeebo should be available in Freeplay");
        let names = bopeebo
            .difficulties
            .iter()
            .map(|difficulty| difficulty.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["Easy", "Normal", "Hard"]);
    }
}
