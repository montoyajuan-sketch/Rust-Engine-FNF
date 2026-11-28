#![allow(non_snake_case, dead_code)]

use crate::backend::mod_support;

use crate::canvas::{CANVAS_HEIGHT, CANVAS_WIDTH};
use crate::states::freeplay::FreeplayDifficulty;
use crate::states::input::ControlInputFrame;
use crate::states::layout_editor::{LayoutEditor, LayoutItem};
use std::{collections::HashMap, path::PathBuf, sync::Arc};

use macroquad::audio::{PlaySoundParams, Sound, play_sound, set_sound_volume, stop_sound};
use macroquad::prelude::*;
use serde::Deserialize;

const MENU_ITEMS: [&str; 5] = [
    "Resume",
    "Restart Song",
    "Change Difficulty",
    "Options",
    "Exit to menu",
];
const MENU_START_X: f32 = 90.0;
const MENU_START_Y: f32 = 320.0;
const MENU_STEP_X: f32 = 20.0;
const MENU_STEP_Y: f32 = 156.0;
const BOLD_LETTER_BASE_HEIGHT: f32 = 70.0;

#[derive(Clone, Debug)]
struct AlphabetFrame {
    source: Rect,
    frame_x: f32,
    frame_y: f32,
    frame_width: f32,
    frame_height: f32,
    order: usize,
}

#[derive(Clone, Deserialize, Default)]
struct AlphabetData {
    #[serde(default)]
    allowed: String,
    #[serde(default)]
    characters: HashMap<String, AlphabetCharacterData>,
}

#[derive(Clone, Deserialize, Default)]
struct AlphabetCharacterData {
    animation: Option<String>,
    normal: Option<[f32; 2]>,
    bold: Option<[f32; 2]>,
}

struct Glyph {
    frame_key: String,
    x: f32,
    y: f32,
}

struct MenuItem {
    label: String,
    glyphs: Vec<Glyph>,
    x: f32,
    y: f32,
    target_y: f32,
    alpha: f32,
}

pub struct PauseMenu {
    alphabet_texture: Texture2D,
    frames: Arc<HashMap<String, Vec<AlphabetFrame>>>,
    data: Arc<AlphabetData>,
    items: Vec<MenuItem>,
    selected: usize,
    page: PauseMenuPage,
    difficulty_options: Vec<FreeplayDifficulty>,
    elapsed: f32,
    overlay_alpha: f32,
    header_alpha: [f32; 3],
    practice_mode: bool,
    song_name: String,
    difficulty: String,
    blueballed: String,
    scroll_sound: Option<Sound>,
    pause_music: Option<Sound>,
    pause_music_volume: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PauseMenuPage {
    Main,
    Difficulties,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PauseMenuAction {
    None,
    Resume,
    RestartSong,
    ChangeDifficulty {
        chart_path: PathBuf,
        difficulty_name: String,
    },
    OpenOptions,
    ExitToMenu,
}

pub struct PauseMenuAssets {
    alphabet_texture: Texture2D,
    frames: Arc<HashMap<String, Vec<AlphabetFrame>>>,
    data: Arc<AlphabetData>,
    scroll_sound: Option<Sound>,
    pause_music: Option<Sound>,
}

impl PauseMenuAssets {
    /// Loads and decodes pause resources once, before the song starts.
    pub async fn load(pause_music_name: &str) -> Result<Self, String> {
        let alphabet_texture = mod_support::load_texture("assets/images/alphabet.png")
            .await
            .map_err(|error| format!("No se pudo cargar alphabet.png: {error}"))?;
        alphabet_texture.set_filter(FilterMode::Linear);

        let xml = mod_support::read_asset_text("assets/images/alphabet.xml")
            .map_err(|error| format!("No se pudo leer alphabet.xml: {error}"))?;
        let json = mod_support::read_asset_text("assets/images/alphabet.json")
            .map_err(|error| format!("No se pudo leer alphabet.json: {error}"))?;
        let data: AlphabetData = serde_json::from_str(&json)
            .map_err(|error| format!("alphabet.json invalido: {error}"))?;
        let frames = parse_sparrow_atlas(&xml);

        if frames.is_empty() {
            return Err("alphabet.xml no contiene SubTexture validas.".to_string());
        }

        let scroll_sound = mod_support::load_sound("assets/sounds/scrollMenu.ogg")
            .await
            .ok();
        let pause_music = if pause_music_name.eq_ignore_ascii_case("tea time") {
            mod_support::load_sound("assets/music/tea-time.ogg")
                .await
                .ok()
        } else {
            None
        };

        Ok(Self {
            alphabet_texture,
            frames: Arc::new(frames),
            data: Arc::new(data),
            scroll_sound,
            pause_music,
        })
    }

    /// Draws large Psych bold Alphabet text using alphabet.json offsets.
    pub fn draw_centered_bold(&self, value: &str, center_y: f32, scale: f32, alpha: f32) {
        let allowed: Vec<char> = self.data.allowed.chars().collect();
        let mut cursor_x = 0.0;
        let mut glyphs: Vec<(Rect, f32, f32)> = Vec::new();

        for character in value.chars() {
            if character.is_whitespace() {
                cursor_x += 28.0;
                continue;
            }
            let lowercase = character.to_lowercase().next().unwrap_or('?');
            let normalized = if allowed.contains(&lowercase) {
                lowercase
            } else {
                '?'
            };
            let metadata = self.data.characters.get(&normalized.to_string());
            let animation = metadata
                .and_then(|entry| entry.animation.clone())
                .unwrap_or_else(|| normalized.to_string());
            let key = format!("{animation} bold");
            let frame_key = if self.frames.contains_key(&key) {
                key
            } else {
                "question bold".to_string()
            };
            let Some(frame) = self
                .frames
                .get(&frame_key)
                .and_then(|frames| frames.first())
            else {
                continue;
            };
            let offsets = metadata.and_then(|entry| entry.bold).unwrap_or([0.0, 0.0]);
            let x = cursor_x - offsets[0] - frame.frame_x;
            let y = BOLD_LETTER_BASE_HEIGHT - frame.frame_height - offsets[1] - frame.frame_y;
            glyphs.push((frame.source, x, y));
            cursor_x += frame.frame_width + offsets[0];
        }

        let scale = scale.max(0.1);
        let start_x = (CANVAS_WIDTH - cursor_x * scale) * 0.5;
        let start_y = center_y - BOLD_LETTER_BASE_HEIGHT * scale * 0.5;
        for (source, x, y) in glyphs {
            draw_texture_ex(
                &self.alphabet_texture,
                start_x + x * scale,
                start_y + y * scale,
                Color::new(1.0, 1.0, 1.0, alpha.clamp(0.0, 1.0)),
                DrawTextureParams {
                    dest_size: Some(vec2(source.w * scale, source.h * scale)),
                    source: Some(source),
                    ..Default::default()
                },
            );
        }
    }
}

fn action_for_label(label: &str) -> PauseMenuAction {
    match label {
        "Resume" => PauseMenuAction::Resume,
        "Restart Song" => PauseMenuAction::RestartSong,
        "Options" => PauseMenuAction::OpenOptions,
        "Exit to menu" | "Exit Match" => PauseMenuAction::ExitToMenu,
        _ => PauseMenuAction::None,
    }
}

fn main_menu_labels(difficulty_count: usize) -> Vec<String> {
    MENU_ITEMS
        .iter()
        .filter(|label| **label != "Change Difficulty" || difficulty_count > 1)
        .map(|label| (*label).to_string())
        .collect()
}

fn difficulty_menu_labels(options: &[FreeplayDifficulty]) -> Vec<String> {
    options
        .iter()
        .map(|difficulty| difficulty.name.clone())
        .chain(std::iter::once("BACK".to_string()))
        .collect()
}

fn difficulty_action(options: &[FreeplayDifficulty], selected: usize) -> PauseMenuAction {
    options
        .get(selected)
        .map(|difficulty| PauseMenuAction::ChangeDifficulty {
            chart_path: difficulty.chart_path.clone(),
            difficulty_name: difficulty.name.clone(),
        })
        .unwrap_or(PauseMenuAction::None)
}

impl PauseMenu {
    /// Online matches expose only Resume and Exit Match. Restarting or
    /// changing local options on one peer would desynchronize the room.
    pub fn new_online(song_name: &str, assets: &PauseMenuAssets) -> Self {
        let mut menu = Self::new(song_name, "ONLINE", Vec::new(), false, assets);
        menu.set_items(vec!["Resume".into(), "Exit Match".into()], 0);
        menu
    }

    pub fn new(
        song_name: &str,
        current_difficulty: &str,
        difficulty_options: Vec<FreeplayDifficulty>,
        practice_mode: bool,
        assets: &PauseMenuAssets,
    ) -> Self {
        let mut menu = Self {
            alphabet_texture: assets.alphabet_texture.clone(),
            frames: assets.frames.clone(),
            data: assets.data.clone(),
            items: Vec::new(),
            selected: 0,
            page: PauseMenuPage::Main,
            difficulty_options,
            elapsed: 0.0,
            overlay_alpha: 0.0,
            header_alpha: [0.0; 3],
            practice_mode,
            song_name: song_name.to_string(),
            difficulty: current_difficulty.to_uppercase(),
            blueballed: "Blueballed: 0".to_string(),
            scroll_sound: assets.scroll_sound.clone(),
            pause_music: assets.pause_music.clone(),
            pause_music_volume: 0.0,
        };

        menu.set_items(main_menu_labels(menu.difficulty_options.len()), 0);

        if let Some(music) = menu.pause_music.as_ref() {
            play_sound(
                music,
                PlaySoundParams {
                    looped: true,
                    volume: 0.0,
                },
            );
        }

        menu
    }

    fn set_items(&mut self, labels: Vec<String>, selected: usize) {
        self.items.clear();
        let data = self.data.clone();
        for label in labels {
            let glyphs = self.build_glyphs(&label, data.as_ref());
            self.items.push(MenuItem {
                label,
                glyphs,
                x: MENU_START_X,
                y: MENU_START_Y,
                target_y: 0.0,
                alpha: 0.6,
            });
        }
        self.selected = 0;
        if !self.items.is_empty() {
            self.change_selection(selected.min(self.items.len() - 1) as i32, false);
        }
    }

    fn open_difficulty_menu(&mut self) {
        let labels = difficulty_menu_labels(&self.difficulty_options);
        let selected = self
            .difficulty_options
            .iter()
            .position(|difficulty| difficulty.name.eq_ignore_ascii_case(&self.difficulty))
            .unwrap_or(0);
        self.page = PauseMenuPage::Difficulties;
        self.set_items(labels, selected);
    }

    fn open_main_menu(&mut self) {
        self.page = PauseMenuPage::Main;
        let labels = main_menu_labels(self.difficulty_options.len());
        let selected = labels
            .iter()
            .position(|label| label == "Change Difficulty")
            .unwrap_or(0);
        self.set_items(labels, selected);
    }

    fn build_glyphs(&self, label: &str, data: &AlphabetData) -> Vec<Glyph> {
        let allowed: Vec<char> = data.allowed.chars().collect();
        let mut cursor_x = 0.0;
        let mut glyphs = Vec::new();

        for character in label.chars() {
            if character == ' ' {
                cursor_x += 28.0;
                continue;
            }

            let lowercase = character.to_lowercase().next().unwrap_or('?');
            let normalized = if allowed.contains(&lowercase) {
                lowercase
            } else {
                '?'
            };
            let metadata = data.characters.get(&normalized.to_string());
            let animation = metadata
                .and_then(|entry| entry.animation.clone())
                .unwrap_or_else(|| normalized.to_string());
            let key = format!("{} bold", animation);
            let frame_key = if self.frames.contains_key(&key) {
                key
            } else {
                "question bold".to_string()
            };

            let Some(frame) = self.frames.get(&frame_key).and_then(|list| list.first()) else {
                continue;
            };

            let offsets = metadata.and_then(|entry| entry.bold).unwrap_or([0.0, 0.0]);

            let logical_x = cursor_x - offsets[0] - frame.frame_x;
            let logical_y =
                BOLD_LETTER_BASE_HEIGHT - frame.frame_height - offsets[1] - frame.frame_y;

            glyphs.push(Glyph {
                frame_key,
                x: logical_x,
                y: logical_y,
            });

            cursor_x += frame.frame_width + offsets[0];
        }

        glyphs
    }

    fn change_selection(&mut self, change: i32, play_sound_effect: bool) {
        let length = self.items.len() as i32;
        if length == 0 {
            return;
        }

        self.selected = (self.selected as i32 + change).rem_euclid(length) as usize;
        for (index, item) in self.items.iter_mut().enumerate() {
            item.target_y = index as f32 - self.selected as f32;
            item.alpha = if index == self.selected { 1.0 } else { 0.6 };
        }

        if play_sound_effect && let Some(sound) = self.scroll_sound.as_ref() {
            play_sound(
                sound,
                PlaySoundParams {
                    looped: false,
                    volume: 0.4,
                },
            );
        }
    }

    pub fn update(&mut self, elapsed: f32, extra_input: ControlInputFrame) -> PauseMenuAction {
        self.elapsed += elapsed.max(0.0);
        self.overlay_alpha = (self.elapsed / 0.4).clamp(0.0, 1.0) * 0.6;

        self.header_alpha[0] = ((self.elapsed - 0.3) / 0.4).clamp(0.0, 1.0);
        self.header_alpha[1] = ((self.elapsed - 0.5) / 0.4).clamp(0.0, 1.0);
        self.header_alpha[2] = ((self.elapsed - 0.7) / 0.4).clamp(0.0, 1.0);

        let music_volume = (self.elapsed * 0.5).min(0.5);
        if music_volume > self.pause_music_volume {
            self.pause_music_volume = music_volume;
            if let Some(music) = self.pause_music.as_ref() {
                set_sound_volume(music, self.pause_music_volume);
            }
        }

        let lerp = (-elapsed * 9.6).exp();
        for item in &mut self.items {
            let target_x = MENU_START_X + item.target_y * MENU_STEP_X;
            let target_y = MENU_START_Y + item.target_y * MENU_STEP_Y;
            item.x = target_x + (item.x - target_x) * lerp;
            item.y = target_y + (item.y - target_y) * lerp;
        }

        if extra_input.back_pressed || extra_input.shift_pressed {
            if self.page == PauseMenuPage::Difficulties {
                self.open_main_menu();
                return PauseMenuAction::None;
            }
            return PauseMenuAction::Resume;
        }
        if extra_input.ui_up_pressed || extra_input.lane_pressed[2] {
            self.change_selection(-1, true);
        }
        if extra_input.ui_down_pressed || extra_input.lane_pressed[1] {
            self.change_selection(1, true);
        }

        if extra_input.accept_pressed || extra_input.space_pressed {
            let Some(label) = self.items.get(self.selected).map(|item| item.label.clone()) else {
                return PauseMenuAction::None;
            };

            match self.page {
                PauseMenuPage::Main => {
                    if label == "Change Difficulty" {
                        self.open_difficulty_menu();
                        return PauseMenuAction::None;
                    }
                    action_for_label(&label)
                }
                PauseMenuPage::Difficulties => {
                    if label == "BACK" {
                        self.open_main_menu();
                        return PauseMenuAction::None;
                    }
                    difficulty_action(&self.difficulty_options, self.selected)
                }
            }
        } else {
            PauseMenuAction::None
        }
    }

    pub fn editor_items(&self) -> Vec<LayoutItem> {
        let mut items = vec![
            LayoutItem {
                id: "pause.overlay".into(),
                label: "Pause dark overlay".into(),
                rect: Rect::new(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT),
            },
            LayoutItem {
                id: "pause.header".into(),
                label: "Pause header texts".into(),
                rect: Rect::new(650.0, 0.0, 610.0, 150.0),
            },
        ];
        for (index, item) in self.items.iter().enumerate() {
            let width = item
                .glyphs
                .iter()
                .map(|glyph| {
                    self.frames
                        .get(&glyph.frame_key)
                        .and_then(|frames| frames.first())
                        .map_or(48.0, |frame| frame.frame_width)
                })
                .sum::<f32>()
                .max(80.0);
            items.push(LayoutItem {
                id: format!("pause.item.{index}"),
                label: item.label.clone(),
                rect: Rect::new(item.x, item.y, width, 100.0),
            });
        }
        items
    }

    pub fn draw(&self, font: Option<&Font>, editor: &LayoutEditor) {
        let overlay = editor.rect(
            "pause.overlay",
            Rect::new(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT),
        );
        draw_rectangle(
            overlay.x,
            overlay.y,
            overlay.w,
            overlay.h,
            Color::new(0.0, 0.0, 0.0, self.overlay_alpha),
        );

        self.draw_header(
            font,
            &self.song_name,
            15.0,
            self.header_alpha[0],
            5.0,
            editor,
        );
        self.draw_header(
            font,
            &self.difficulty,
            47.0,
            self.header_alpha[1],
            5.0,
            editor,
        );
        self.draw_header(
            font,
            &self.blueballed,
            79.0,
            self.header_alpha[2],
            5.0,
            editor,
        );

        if self.practice_mode {
            let transform = editor.rect("pause.header", Rect::new(650.0, 0.0, 610.0, 150.0));
            let scale = editor.scale("pause.header");
            draw_outlined_text(
                "PRACTICE MODE",
                transform.x + transform.w - 20.0 * scale,
                transform.y + 148.0 * scale,
                32,
                scale,
                1.0,
                font,
                true,
            );
        }

        for (index, item) in self.items.iter().enumerate() {
            let id = format!("pause.item.{index}");
            let transform = editor.rect(&id, Rect::new(item.x, item.y, 1.0, 1.0));
            let scale = editor.scale(&id);
            let letter_alpha = item.alpha;
            for glyph in &item.glyphs {
                let Some(frames) = self.frames.get(&glyph.frame_key) else {
                    continue;
                };
                if frames.is_empty() {
                    continue;
                }
                let frame_index = ((self.elapsed * 24.0).floor() as usize) % frames.len();
                let frame = &frames[frame_index];
                let color = Color::new(1.0, 1.0, 1.0, letter_alpha);

                draw_texture_ex(
                    &self.alphabet_texture,
                    transform.x + glyph.x * scale,
                    transform.y + glyph.y * scale,
                    color,
                    DrawTextureParams {
                        dest_size: Some(vec2(frame.source.w * scale, frame.source.h * scale)),
                        source: Some(frame.source),
                        ..Default::default()
                    },
                );
            }
        }
    }

    fn draw_header(
        &self,
        font: Option<&Font>,
        value: &str,
        base_y: f32,
        alpha: f32,
        offset_y: f32,
        editor: &LayoutEditor,
    ) {
        if alpha <= 0.0 {
            return;
        }

        let scale = editor.scale("pause.header");
        let rect = editor.rect("pause.header", Rect::new(650.0, 0.0, 610.0, 150.0));
        let size = 32;
        let measured = measure_text(value, font, size, scale);
        let x = (rect.x + rect.w - measured.width - 20.0 * scale).max(rect.x + 20.0 * scale);
        let y = rect.y + (base_y + offset_y * alpha + size as f32) * scale;
        draw_outlined_text(value, x, y, size, scale, alpha, font, false);
    }

    pub fn stop_audio(&self) {
        if let Some(music) = self.pause_music.as_ref() {
            stop_sound(music);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_outlined_text(
    value: &str,
    x: f32,
    baseline: f32,
    size: u16,
    scale: f32,
    alpha: f32,
    font: Option<&Font>,
    align_right: bool,
) {
    let measured = measure_text(value, font, size, scale);
    let draw_x = if align_right { x - measured.width } else { x };
    let params = |color: Color| TextParams {
        font,
        font_size: size,
        font_scale: scale,
        font_scale_aspect: 1.0,
        rotation: 0.0,
        color,
    };

    let outline = Color::new(0.0, 0.0, 0.0, alpha);
    for (dx, dy) in [
        (-1.5, 0.0),
        (1.5, 0.0),
        (0.0, -1.5),
        (0.0, 1.5),
        (-1.0, -1.0),
        (1.0, -1.0),
        (-1.0, 1.0),
        (1.0, 1.0),
    ] {
        draw_text_ex(value, draw_x + dx, baseline + dy, params(outline));
    }

    draw_text_ex(
        value,
        draw_x,
        baseline,
        params(Color::new(1.0, 1.0, 1.0, alpha)),
    );
}

fn parse_sparrow_atlas(xml: &str) -> HashMap<String, Vec<AlphabetFrame>> {
    let mut unsorted: HashMap<String, Vec<AlphabetFrame>> = HashMap::new();

    for fragment in xml.split('<') {
        let fragment = fragment.trim_start();
        if !fragment.starts_with("SubTexture") {
            continue;
        }
        let Some(tag_end) = fragment.find('>') else {
            continue;
        };
        let tag = &fragment[..tag_end];

        let Some(name) = xml_attribute(tag, "name") else {
            continue;
        };
        let Some((animation, order_text)) = name.rsplit_once(" instance ") else {
            continue;
        };
        let order = order_text.parse::<usize>().unwrap_or(0);

        let parse_number = |key: &str| -> Option<f32> {
            xml_attribute(tag, key).and_then(|value| value.parse::<f32>().ok())
        };

        let Some(x) = parse_number("x") else { continue };
        let Some(y) = parse_number("y") else { continue };
        let Some(width) = parse_number("width") else {
            continue;
        };
        let Some(height) = parse_number("height") else {
            continue;
        };

        let frame = AlphabetFrame {
            source: Rect::new(x, y, width, height),
            frame_x: parse_number("frameX").unwrap_or(0.0),
            frame_y: parse_number("frameY").unwrap_or(0.0),
            frame_width: parse_number("frameWidth").unwrap_or(width),
            frame_height: parse_number("frameHeight").unwrap_or(height),
            order,
        };

        unsorted
            .entry(animation.to_ascii_lowercase())
            .or_default()
            .push(frame);
    }

    for frames in unsorted.values_mut() {
        frames.sort_by_key(|frame| frame.order);
    }
    unsorted
}

fn xml_attribute(tag: &str, name: &str) -> Option<String> {
    let marker = format!("{name}=\"");
    let start = tag.find(&marker)? + marker.len();
    let value = tag.get(start..)?.split('"').next()?;
    Some(value.to_string())
}

#[cfg(test)]
mod tests {
    use super::{
        MENU_ITEMS, PauseMenuAction, action_for_label, difficulty_action, difficulty_menu_labels,
        main_menu_labels, parse_sparrow_atlas, xml_attribute,
    };
    use crate::states::freeplay::FreeplayDifficulty;
    use std::path::PathBuf;

    #[test]
    fn pause_menu_contains_the_original_hx_options() {
        assert_eq!(
            MENU_ITEMS,
            [
                "Resume",
                "Restart Song",
                "Change Difficulty",
                "Options",
                "Exit to menu"
            ]
        );
    }

    #[test]
    fn pause_menu_actions_are_connected_to_their_labels() {
        assert_eq!(action_for_label("Resume"), PauseMenuAction::Resume);
        assert_eq!(
            action_for_label("Restart Song"),
            PauseMenuAction::RestartSong
        );
        assert_eq!(
            action_for_label("Exit to menu"),
            PauseMenuAction::ExitToMenu
        );
        assert_eq!(action_for_label("Options"), PauseMenuAction::OpenOptions);
    }

    #[test]
    fn difficulty_selector_only_appears_when_multiple_charts_exist() {
        assert!(!main_menu_labels(0).contains(&"Change Difficulty".to_string()));
        assert!(!main_menu_labels(1).contains(&"Change Difficulty".to_string()));
        assert!(main_menu_labels(2).contains(&"Change Difficulty".to_string()));
    }

    #[test]
    fn difficulty_submenu_contains_available_variants_and_back() {
        let options = vec![
            FreeplayDifficulty {
                name: "Easy".to_string(),
                chart_path: PathBuf::from("assets/data/bopeebo/bopeebo-easy.json"),
            },
            FreeplayDifficulty {
                name: "Normal".to_string(),
                chart_path: PathBuf::from("assets/data/bopeebo/bopeebo.json"),
            },
            FreeplayDifficulty {
                name: "Hard".to_string(),
                chart_path: PathBuf::from("assets/data/bopeebo/bopeebo-hard.json"),
            },
        ];
        assert_eq!(
            difficulty_menu_labels(&options),
            ["Easy", "Normal", "Hard", "BACK"]
        );
        assert_eq!(
            difficulty_action(&options, 2),
            PauseMenuAction::ChangeDifficulty {
                chart_path: PathBuf::from("assets/data/bopeebo/bopeebo-hard.json"),
                difficulty_name: "Hard".to_string(),
            }
        );
        assert_eq!(difficulty_action(&options, 3), PauseMenuAction::None);
    }

    #[test]
    fn reads_sparrow_subtexture_attributes() {
        let xml = r#"<TextureAtlas><SubTexture name="r bold instance 10000" x="10" y="20" width="30" height="40" frameX="-2" frameY="1" frameWidth="32" frameHeight="42"/></TextureAtlas>"#;
        let frames = parse_sparrow_atlas(xml);
        let frame = &frames["r bold"][0];
        assert_eq!(frame.source.x, 10.0);
        assert_eq!(frame.source.y, 20.0);
        assert_eq!(frame.source.w, 30.0);
        assert_eq!(frame.frame_x, -2.0);
        assert_eq!(frame.frame_width, 32.0);
        assert_eq!(frame.frame_height, 42.0);
    }

    #[test]
    fn xml_attributes_are_read_without_requiring_an_xml_crate() {
        assert_eq!(
            xml_attribute(r#"name="question bold instance 10000" x="4""#, "name"),
            Some("question bold instance 10000".to_string())
        );
    }

    #[test]
    fn original_alphabet_atlas_has_glyphs_used_by_pause_menu() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let xml = std::fs::read_to_string(root.join("assets/images/alphabet.xml")).unwrap();
        let frames = parse_sparrow_atlas(&xml);
        for key in [
            "r bold",
            "e bold",
            "s bold",
            "u bold",
            "m bold",
            "o bold",
            "question bold",
        ] {
            assert!(
                frames.contains_key(key),
                "missing alphabet animation: {key}"
            );
        }
    }
}
