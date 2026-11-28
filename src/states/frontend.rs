#![allow(non_snake_case)]

use crate::backend::mod_support;
use crate::canvas::{CANVAS_HEIGHT, CANVAS_WIDTH, current_viewport};
use crate::objects::note_atlas::{AtlasFrame, NoteAtlas};
use crate::states::input::ControlInputFrame;
use crate::states::layout_editor::{LayoutEditor, LayoutItem};
use macroquad::audio::{PlaySoundParams, Sound, play_sound, stop_sound};
use macroquad::input::{TouchPhase, touches};
use macroquad::prelude::*;
use serde_json::Value;

const TITLE_BPM: f32 = 102.0;
const TITLE_FPS: f32 = 24.0;
const TITLE_CONFIRM_FADE_DURATION: f32 = 0.7;
const LOGO_POSITION: Vec2 = Vec2::new(-150.0, -100.0);
const GF_POSITION: Vec2 = Vec2::new(512.0, 40.0);
const ENTER_POSITION: Vec2 = Vec2::new(100.0, 576.0);
const TITLE_ENTER_SCALE: f32 = 0.73 * 1.4999995;

pub struct MenuMusic {
    sound: Option<Sound>,
    playing: bool,
}

impl MenuMusic {
    pub async fn load() -> Self {
        let sound = mod_support::load_sound("assets/music/freakyMenu.ogg")
            .await
            .ok();
        Self {
            sound,
            playing: false,
        }
    }

    pub fn start(&mut self) {
        if self.playing {
            return;
        }
        if let Some(sound) = self.sound.as_ref() {
            play_sound(
                sound,
                PlaySoundParams {
                    looped: true,
                    volume: 0.8,
                },
            );
            self.playing = true;
        }
    }

    pub fn stop(&mut self) {
        if !self.playing {
            return;
        }
        if let Some(sound) = self.sound.as_ref() {
            stop_sound(sound);
        }
        self.playing = false;
    }
}

pub struct TitleScreen {
    logo_texture: Option<Texture2D>,
    logo_atlas: NoteAtlas,
    gf_texture: Option<Texture2D>,
    gf_atlas: NoteAtlas,
    enter_texture: Option<Texture2D>,
    enter_atlas: NoteAtlas,
    gf_position: Vec2,
    logo_position: Vec2,
    enter_position: Vec2,
    dance_left: Vec<usize>,
    dance_right: Vec<usize>,
    dancing_right: bool,
    first_beat: bool,
    beat_elapsed: f32,
    logo_elapsed: f32,
    gf_elapsed: f32,
    transition_elapsed: Option<f32>,
    confirm_sound: Option<Sound>,
}

impl TitleScreen {
    pub async fn load(antialiasing: bool) -> Self {
        let config = mod_support::read_asset_text("assets/images/gfDanceTitle.json")
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .unwrap_or(Value::Null);

        let gf_position = vec2(
            json_number(&config, "gfx", GF_POSITION.x),
            json_number(&config, "gfy", GF_POSITION.y),
        );
        let logo_position = vec2(
            json_number(&config, "titlex", LOGO_POSITION.x),
            json_number(&config, "titley", LOGO_POSITION.y),
        );
        // Baked from layout_editor.json: x -14, y +42, scale x1.4999995.
        let enter_position = vec2(
            json_number(&config, "startx", ENTER_POSITION.x) - 14.0,
            json_number(&config, "starty", ENTER_POSITION.y) + 42.0,
        );
        let dance_left = json_indices(&config["dance_left"], (30..=44).collect());
        let dance_right = json_indices(&config["dance_right"], (15..=29).collect());

        // Yield between atlas decodes so the loading frame stays visible and
        // Windows can continue servicing the window while textures are prepared.
        next_frame().await;
        let logo_texture = mod_support::load_texture("assets/images/logoBumpin.png")
            .await
            .ok();
        next_frame().await;
        let gf_texture = mod_support::load_texture("assets/images/gfDanceTitle.png")
            .await
            .ok();
        next_frame().await;
        let enter_texture = mod_support::load_texture("assets/images/titleEnter.png")
            .await
            .ok();
        next_frame().await;

        for texture in [
            logo_texture.as_ref(),
            gf_texture.as_ref(),
            enter_texture.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            texture.set_filter(if antialiasing {
                FilterMode::Linear
            } else {
                FilterMode::Nearest
            });
        }

        let logo_atlas = read_atlas("assets/images/logoBumpin.xml");
        let gf_atlas = read_atlas("assets/images/gfDanceTitle.xml");
        let enter_atlas = read_atlas("assets/images/titleEnter.xml");
        let confirm_sound = mod_support::load_sound("assets/sounds/confirmMenu.ogg")
            .await
            .ok();
        next_frame().await;

        Self {
            logo_texture,
            logo_atlas,
            gf_texture,
            gf_atlas,
            enter_texture,
            enter_atlas,
            gf_position,
            logo_position,
            enter_position,
            dance_left,
            dance_right,
            dancing_right: true,
            first_beat: true,
            beat_elapsed: 0.0,
            logo_elapsed: 0.0,
            gf_elapsed: 0.0,
            transition_elapsed: None,
            confirm_sound,
        }
    }

    /// Returns true once the title screen has completed its confirm transition.
    pub fn update(&mut self, elapsed: f32, input: ControlInputFrame) -> bool {
        let dt = elapsed.clamp(0.0, 0.1);

        if let Some(transition) = self.transition_elapsed.as_mut() {
            *transition = (*transition + dt).min(TITLE_CONFIRM_FADE_DURATION);
            return *transition >= TITLE_CONFIRM_FADE_DURATION;
        }

        self.beat_elapsed += dt;
        let beat_duration = 60.0 / TITLE_BPM;
        while self.beat_elapsed >= beat_duration {
            self.beat_elapsed -= beat_duration;
            self.logo_elapsed = 0.0;
            self.gf_elapsed = 0.0;
            if self.first_beat {
                // Psych starts GF on danceRight before the first beat.
                self.first_beat = false;
                self.dancing_right = true;
            } else {
                self.dancing_right = !self.dancing_right;
            }
        }

        self.logo_elapsed += dt;
        self.gf_elapsed += dt;

        let pressed = input.accept_pressed
            || input.space_pressed
            || input.menu_action_a_pressed
            || pointer_just_pressed();

        if pressed {
            self.transition_elapsed = Some(0.0);
            if let Some(sound) = self.confirm_sound.as_ref() {
                play_sound(
                    sound,
                    PlaySoundParams {
                        looped: false,
                        volume: 0.7,
                    },
                );
            }
        }

        false
    }

    pub fn editor_items(&self) -> Vec<LayoutItem> {
        let mut items = Vec::new();
        let gf_size = atlas_bounds(&self.gf_atlas, "gfDance", vec2(520.0, 600.0));
        let logo_size = atlas_bounds(&self.logo_atlas, "logo bumpin", vec2(1000.0, 600.0));
        let enter_size = atlas_bounds(&self.enter_atlas, "ENTER IDLE", vec2(900.0, 100.0));
        items.push(LayoutItem {
            id: "title.gf".into(),
            label: "Girlfriend dance".into(),
            rect: Rect::new(self.gf_position.x, self.gf_position.y, gf_size.x, gf_size.y),
        });
        items.push(LayoutItem {
            id: "title.logo".into(),
            label: "Title logo".into(),
            rect: Rect::new(
                self.logo_position.x,
                self.logo_position.y,
                logo_size.x,
                logo_size.y,
            ),
        });
        items.push(LayoutItem {
            id: "title.press_enter".into(),
            label: "Press Enter".into(),
            rect: Rect::new(
                self.enter_position.x,
                self.enter_position.y,
                enter_size.x * TITLE_ENTER_SCALE,
                enter_size.y * TITLE_ENTER_SCALE,
            ),
        });
        items
    }

    pub fn draw(&self, editor: &LayoutEditor) {
        clear_background(BLACK);

        if let Some(texture) = self.gf_texture.as_ref() {
            let frames = if self.dancing_right {
                &self.dance_right
            } else {
                &self.dance_left
            };
            if !frames.is_empty() {
                let frame_index =
                    ((self.gf_elapsed * TITLE_FPS).floor() as usize).min(frames.len() - 1);
                if let Some(frame) = self.gf_atlas.frame("gfDance", frames[frame_index]) {
                    draw_sparrow_frame(
                        texture,
                        frame,
                        editor.position("title.gf", self.gf_position),
                        editor.scale("title.gf"),
                        WHITE,
                    );
                }
            }
        }

        if let Some(texture) = self.logo_texture.as_ref() {
            let frames = self.logo_atlas.frames_by_prefix("logo bumpin");
            if !frames.is_empty() {
                let frame_index =
                    ((self.logo_elapsed * TITLE_FPS).floor() as usize).min(frames.len() - 1);
                draw_sparrow_frame(
                    texture,
                    frames[frame_index],
                    editor.position("title.logo", self.logo_position),
                    editor.scale("title.logo"),
                    WHITE,
                );
            }
        }

        if let Some(texture) = self.enter_texture.as_ref() {
            let transitioning = self.transition_elapsed.is_some();
            let prefix = if transitioning {
                "ENTER PRESSED"
            } else {
                "ENTER IDLE"
            };
            let frames = self.enter_atlas.frames_by_prefix(prefix);
            let fallback = self.enter_atlas.frames_by_prefix("Press Enter to Begin");
            let frames = if frames.is_empty() { fallback } else { frames };
            if !frames.is_empty() {
                let frame_index = if transitioning {
                    ((self.transition_elapsed.unwrap_or(0.0) * TITLE_FPS).floor() as usize)
                        .min(frames.len() - 1)
                } else {
                    0
                };
                draw_sparrow_frame(
                    texture,
                    frames[frame_index],
                    editor.position("title.press_enter", self.enter_position),
                    TITLE_ENTER_SCALE * editor.scale("title.press_enter"),
                    WHITE,
                );
            }
        }

        if let Some(transition) = self.transition_elapsed {
            let alpha = title_confirm_fade_alpha(transition);
            if alpha > 0.0 {
                draw_rectangle(
                    0.0,
                    0.0,
                    CANVAS_WIDTH,
                    CANVAS_HEIGHT,
                    Color::new(1.0, 1.0, 1.0, alpha),
                );
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MainMenuAction {
    None,
    OpenFreeplay,
    OpenOnline,
    OpenMods,
    OpenOptions,
    BackToTitle,
}

pub struct MainMenuState {
    background: Option<Texture2D>,
    magenta: Option<Texture2D>,
    freeplay_texture: Option<Texture2D>,
    freeplay_atlas: NoteAtlas,
    online_texture: Option<Texture2D>,
    online_atlas: NoteAtlas,
    mods_texture: Option<Texture2D>,
    mods_atlas: NoteAtlas,
    options_texture: Option<Texture2D>,
    options_atlas: NoteAtlas,
    font: Option<Font>,
    scroll_sound: Option<Sound>,
    confirm_sound: Option<Sound>,
    cancel_sound: Option<Sound>,
    selected: usize,
    animation_elapsed: f32,
    mouse_visible_elapsed: f32,
    pending: Option<MainMenuAction>,
    pending_elapsed: f32,
}

impl MainMenuState {
    pub async fn load(antialiasing: bool) -> Self {
        let background = mod_support::load_texture("assets/images/menuBG.png")
            .await
            .ok();
        let magenta = mod_support::load_texture("assets/images/menuDesat.png")
            .await
            .ok();
        let freeplay_texture =
            mod_support::load_texture("assets/images/mainmenu/menu_freeplay.png")
                .await
                .ok();
        let online_texture = mod_support::load_texture("assets/images/mainmenu/menu_online.png")
            .await
            .ok();
        let mods_texture = mod_support::load_texture("assets/images/mainmenu/menu_mods.png")
            .await
            .ok();
        let options_texture = mod_support::load_texture("assets/images/mainmenu/menu_options.png")
            .await
            .ok();

        for texture in [
            background.as_ref(),
            magenta.as_ref(),
            freeplay_texture.as_ref(),
            online_texture.as_ref(),
            mods_texture.as_ref(),
            options_texture.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            texture.set_filter(if antialiasing {
                FilterMode::Linear
            } else {
                FilterMode::Nearest
            });
        }

        Self {
            background,
            magenta,
            freeplay_texture,
            freeplay_atlas: read_atlas("assets/images/mainmenu/menu_freeplay.xml"),
            online_texture,
            online_atlas: read_atlas("assets/images/mainmenu/menu_online.xml"),
            mods_texture,
            mods_atlas: read_atlas("assets/images/mainmenu/menu_mods.xml"),
            options_texture,
            options_atlas: read_atlas("assets/images/mainmenu/menu_options.xml"),
            font: mod_support::load_ttf_font("assets/fonts/vcr.ttf")
                .await
                .ok(),
            scroll_sound: mod_support::load_sound("assets/sounds/scrollMenu.ogg")
                .await
                .ok(),
            confirm_sound: mod_support::load_sound("assets/sounds/confirmMenu.ogg")
                .await
                .ok(),
            cancel_sound: mod_support::load_sound("assets/sounds/cancelMenu.ogg")
                .await
                .ok(),
            selected: 0,
            animation_elapsed: 0.0,
            mouse_visible_elapsed: 0.0,
            pending: None,
            pending_elapsed: 0.0,
        }
    }

    pub fn update(
        &mut self,
        elapsed: f32,
        input: ControlInputFrame,
        editor: &LayoutEditor,
    ) -> MainMenuAction {
        let dt = elapsed.clamp(0.0, 0.1);
        self.animation_elapsed += dt;
        self.mouse_visible_elapsed += dt;

        if let Some(action) = self.pending {
            self.pending_elapsed += dt;
            if self.pending_elapsed >= 0.42 {
                // Keep the pink confirmation overlay alive while the sticker
                // cover is drawn over this menu. The menu is discarded once
                // the destination state has been revealed.
                return action;
            }
            return MainMenuAction::None;
        }

        if input.back_pressed || input.shift_pressed {
            if let Some(sound) = self.cancel_sound.as_ref() {
                play_sound(
                    sound,
                    PlaySoundParams {
                        looped: false,
                        volume: 0.55,
                    },
                );
            }
            return MainMenuAction::BackToTitle;
        }

        let up = input.ui_up_pressed || input.lane_pressed[2];
        let down = input.ui_down_pressed || input.lane_pressed[1];
        if up || down {
            self.change_selection(if up { -1 } else { 1 });
        }

        let mut clicked = false;
        let freeplay_rect = editor.rect("main.freeplay", freeplay_button_rect());
        let online_rect = editor.rect("main.online", online_button_rect());
        let mods_rect = editor.rect("main.mods", mods_button_rect());
        let options_rect = editor.rect("main.options_icon", options_button_rect());
        if let Some(mouse) = mouse_canvas_position() {
            if freeplay_rect.contains(mouse) {
                if self.selected != 0 {
                    self.set_selection(0);
                }
                clicked = is_mouse_button_pressed(MouseButton::Left);
            } else if online_rect.contains(mouse) {
                if self.selected != 1 {
                    self.set_selection(1);
                }
                clicked = is_mouse_button_pressed(MouseButton::Left);
            } else if mods_rect.contains(mouse) {
                if self.selected != 2 {
                    self.set_selection(2);
                }
                clicked = is_mouse_button_pressed(MouseButton::Left);
            } else if options_rect.contains(mouse) {
                if self.selected != 3 {
                    self.set_selection(3);
                }
                clicked = is_mouse_button_pressed(MouseButton::Left);
            }
        }
        for touch in touches()
            .iter()
            .filter(|touch| touch.phase == TouchPhase::Started)
        {
            let position = touch.position / macroquad::window::screen_dpi_scale().max(0.01);
            let Some(position) = screen_to_canvas(position) else {
                continue;
            };
            if freeplay_rect.contains(position) {
                self.set_selection(0);
                clicked = true;
            } else if online_rect.contains(position) {
                self.set_selection(1);
                clicked = true;
            } else if mods_rect.contains(position) {
                self.set_selection(2);
                clicked = true;
            } else if options_rect.contains(position) {
                self.set_selection(3);
                clicked = true;
            }
        }

        let accept =
            input.accept_pressed || input.space_pressed || input.menu_action_a_pressed || clicked;

        if accept {
            let action = match self.selected {
                0 => MainMenuAction::OpenFreeplay,
                1 => MainMenuAction::OpenOnline,
                2 => MainMenuAction::OpenMods,
                _ => MainMenuAction::OpenOptions,
            };
            if let Some(sound) = self.confirm_sound.as_ref() {
                play_sound(
                    sound,
                    PlaySoundParams {
                        looped: false,
                        volume: 0.7,
                    },
                );
            }
            self.pending = Some(action);
            self.pending_elapsed = 0.0;
        }

        MainMenuAction::None
    }

    pub fn editor_items(&self) -> Vec<LayoutItem> {
        vec![
            LayoutItem {
                id: "main.background".into(),
                label: "Main menu background".into(),
                rect: Rect::new(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT),
            },
            LayoutItem {
                id: "main.freeplay".into(),
                label: "Freeplay button".into(),
                rect: freeplay_button_rect(),
            },
            LayoutItem {
                id: "main.online".into(),
                label: "Online button".into(),
                rect: online_button_rect(),
            },
            LayoutItem {
                id: "main.mods".into(),
                label: "Mods menu button".into(),
                rect: mods_button_rect(),
            },
            LayoutItem {
                id: "main.options_icon".into(),
                label: "Options icon".into(),
                rect: options_button_rect(),
            },
            LayoutItem {
                id: "main.options_label".into(),
                label: "Options label".into(),
                rect: options_label_rect(),
            },
        ]
    }

    pub fn draw(&self, editor: &LayoutEditor) {
        clear_background(Color::from_rgba(24, 24, 42, 255));

        let bg = editor.rect(
            "main.background",
            Rect::new(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT),
        );
        if let Some(background) = self.background.as_ref() {
            draw_texture_ex(
                background,
                bg.x,
                bg.y,
                WHITE,
                DrawTextureParams {
                    dest_size: Some(vec2(bg.w, bg.h)),
                    ..Default::default()
                },
            );
        }

        if let Some(magenta) = self.magenta.as_ref() {
            if self.pending.is_some() {
                let pulse = (self.pending_elapsed * 8.0).sin().abs();
                draw_texture_ex(
                    magenta,
                    bg.x,
                    bg.y,
                    Color::new(1.0, 0.33, 0.58, 0.28 + pulse * 0.42),
                    DrawTextureParams {
                        dest_size: Some(vec2(bg.w, bg.h)),
                        ..Default::default()
                    },
                );
            }
        }

        let freeplay_prefix = if self.selected == 0 {
            "freeplay selected"
        } else {
            "freeplay idle"
        };
        if let Some(texture) = self.freeplay_texture.as_ref() {
            let rect = editor.rect("main.freeplay", freeplay_button_rect());
            draw_animated_atlas(
                texture,
                &self.freeplay_atlas,
                freeplay_prefix,
                self.animation_elapsed,
                24.0,
                vec2(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5),
                FREEPLAY_DRAW_SCALE * editor.scale("main.freeplay"),
                WHITE,
            );
        }

        let online_prefix = if self.selected == 1 {
            "online white"
        } else {
            "online basic"
        };
        if let Some(texture) = self.online_texture.as_ref() {
            let rect = editor.rect("main.online", online_button_rect());
            draw_animated_atlas(
                texture,
                &self.online_atlas,
                online_prefix,
                self.animation_elapsed,
                24.0,
                vec2(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5),
                ONLINE_DRAW_SCALE * editor.scale("main.online"),
                WHITE,
            );
        }

        let mods_prefix = if self.selected == 2 {
            "mods selected"
        } else {
            "mods idle"
        };
        if let Some(texture) = self.mods_texture.as_ref() {
            let rect = editor.rect("main.mods", mods_button_rect());
            draw_animated_atlas(
                texture,
                &self.mods_atlas,
                mods_prefix,
                self.animation_elapsed,
                24.0,
                vec2(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5),
                0.82 * editor.scale("main.mods"),
                WHITE,
            );
        }

        let options_prefix = if self.selected == 3 {
            "options selected"
        } else {
            "options idle"
        };
        if let Some(texture) = self.options_texture.as_ref() {
            let rect = editor.rect("main.options_icon", options_button_rect());
            draw_animated_atlas(
                texture,
                &self.options_atlas,
                options_prefix,
                self.animation_elapsed,
                24.0,
                vec2(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5),
                OPTIONS_ICON_DRAW_SCALE * editor.scale("main.options_icon"),
                WHITE,
            );
        }

        let label = "OPTIONS";
        let label_size = 24;
        let transform = editor.rect("main.options_label", options_label_rect());
        let scale = OPTIONS_LABEL_SCALE * editor.scale("main.options_label");
        let width = measure_text(label, self.font.as_ref(), label_size, scale).width;
        draw_text_ex(
            label,
            transform.x + (transform.w - width) * 0.5,
            transform.y + 25.0 * scale,
            TextParams {
                font: self.font.as_ref(),
                font_size: label_size,
                font_scale: scale,
                color: if self.selected == 3 {
                    Color::from_rgba(255, 220, 245, 255)
                } else {
                    WHITE
                },
                ..Default::default()
            },
        );
    }

    fn change_selection(&mut self, direction: i32) {
        self.set_selection((self.selected as i32 + direction).rem_euclid(4) as usize);
    }

    fn set_selection(&mut self, selected: usize) {
        if self.selected == selected {
            return;
        }
        self.selected = selected.min(3);
        self.animation_elapsed = 0.0;
        self.mouse_visible_elapsed = 0.0;
        if let Some(sound) = self.scroll_sound.as_ref() {
            play_sound(
                sound,
                PlaySoundParams {
                    looped: false,
                    volume: 0.45,
                },
            );
        }
    }
}

fn title_confirm_fade_alpha(elapsed: f32) -> f32 {
    let progress = (elapsed / TITLE_CONFIRM_FADE_DURATION).clamp(0.0, 1.0);
    if progress >= 1.0 {
        0.0
    } else {
        2.0_f32.powf(-10.0 * progress)
    }
}

fn read_atlas(path: &str) -> NoteAtlas {
    mod_support::read_asset_text(path)
        .map(|xml| NoteAtlas::from_xml(&xml))
        .unwrap_or_default()
}

fn atlas_bounds(atlas: &NoteAtlas, prefix: &str, fallback: Vec2) -> Vec2 {
    let frames = atlas.frames_by_prefix(prefix);
    if frames.is_empty() {
        return fallback;
    }
    vec2(
        frames
            .iter()
            .map(|frame| frame.frame_width)
            .fold(0.0_f32, f32::max),
        frames
            .iter()
            .map(|frame| frame.frame_height)
            .fold(0.0_f32, f32::max),
    )
}

fn json_number(value: &Value, key: &str, fallback: f32) -> f32 {
    value[key]
        .as_f64()
        .map(|number| number as f32)
        .filter(|number| number.is_finite())
        .unwrap_or(fallback)
}

fn json_indices(value: &Value, fallback: Vec<usize>) -> Vec<usize> {
    let Some(values) = value.as_array() else {
        return fallback;
    };
    let result = values
        .iter()
        .filter_map(|value| value.as_u64().map(|value| value as usize))
        .collect::<Vec<_>>();
    if result.is_empty() { fallback } else { result }
}

fn draw_sparrow_frame(
    texture: &Texture2D,
    frame: &AtlasFrame,
    position: Vec2,
    scale: f32,
    tint: Color,
) {
    let mut x = position.x - frame.frame_x * scale;
    let mut y = position.y - frame.frame_y * scale;
    if frame.rotated {
        x += (frame.source.h - frame.source.w) * 0.5 * scale;
        y += (frame.source.w - frame.source.h) * 0.5 * scale;
    }
    draw_texture_ex(
        texture,
        x,
        y,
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

fn draw_animated_atlas(
    texture: &Texture2D,
    atlas: &NoteAtlas,
    prefix: &str,
    elapsed: f32,
    fps: f32,
    position: Vec2,
    scale: f32,
    tint: Color,
) {
    let frames = atlas.frames_by_prefix(prefix);
    if frames.is_empty() {
        return;
    }
    let index = ((elapsed.max(0.0) * fps).floor() as usize) % frames.len();
    let frame = frames[index];
    let origin = vec2(
        position.x - frame.frame_width * scale * 0.5,
        position.y - frame.frame_height * scale * 0.5,
    );
    draw_sparrow_frame(texture, frame, origin, scale, tint);
}

fn draw_centered_background(texture: &Texture2D, scale: f32, tint: Color) {
    let width = texture.width() * scale;
    let height = texture.height() * scale;
    draw_texture_ex(
        texture,
        (CANVAS_WIDTH - width) * 0.5,
        (CANVAS_HEIGHT - height) * 0.5,
        tint,
        DrawTextureParams {
            dest_size: Some(vec2(width, height)),
            ..Default::default()
        },
    );
}

const ONLINE_DRAW_SCALE: f32 = 0.86;
const FREEPLAY_EDITOR_SCALE: f32 = 1.3499997;
// Baked from save/layout_editor.json: (+80, -50), scale 0.7999999.
const FREEPLAY_LAYOUT_SCALE: f32 = 0.7999999;
const FREEPLAY_DRAW_SCALE: f32 = 0.78 * FREEPLAY_EDITOR_SCALE * FREEPLAY_LAYOUT_SCALE;
const OPTIONS_ICON_EDITOR_SCALE: f32 = 1.2999997;
const OPTIONS_ICON_DRAW_SCALE: f32 = 0.82 * OPTIONS_ICON_EDITOR_SCALE;
const OPTIONS_LABEL_SCALE: f32 = 1.6499994;

fn freeplay_button_rect() -> Rect {
    let base_width = 635.0 * 0.78;
    let base_height = 174.0 * 0.78;
    Rect::new(
        (CANVAS_WIDTH - base_width) * 0.5 - 90.0 + 80.0,
        320.0 - base_height * 0.5 - 110.0 - 50.0,
        base_width * FREEPLAY_EDITOR_SCALE * FREEPLAY_LAYOUT_SCALE,
        base_height * FREEPLAY_EDITOR_SCALE * FREEPLAY_LAYOUT_SCALE,
    )
}

fn online_button_rect() -> Rect {
    // Baked from save/layout_editor.json: (+350, -160), scale 1.0.
    Rect::new(54.0 + 350.0, 398.0 - 160.0, 462.0, 125.0)
}

fn mods_button_rect() -> Rect {
    // Psych's menu_mods art, placed opposite the Options shortcut.
    Rect::new(900.0, 390.0, 300.0, 110.0)
}

fn options_button_rect() -> Rect {
    let base_width = 211.0 * 0.82;
    let base_height = 226.0 * 0.82;
    // Baked from save/layout_editor.json: (+0, +20), scale 1.0.
    Rect::new(
        1115.0 - base_width * 0.5 - 490.0,
        250.0 - base_height * 0.5 + 180.0 + 20.0,
        base_width * OPTIONS_ICON_EDITOR_SCALE,
        base_height * OPTIONS_ICON_EDITOR_SCALE,
    )
}

fn options_label_rect() -> Rect {
    // Baked from save/layout_editor.json: (+0, +20), scale 1.0.
    Rect::new(
        1010.0 - 530.0,
        380.0 + 180.0 + 20.0,
        210.0 * OPTIONS_LABEL_SCALE,
        38.0 * OPTIONS_LABEL_SCALE,
    )
}

fn mouse_canvas_position() -> Option<Vec2> {
    let (x, y) = mouse_position();
    let dpi = macroquad::window::screen_dpi_scale().max(0.01);
    screen_to_canvas(vec2(x, y) / dpi)
}

fn screen_to_canvas(position: Vec2) -> Option<Vec2> {
    let (vx, vy, vw, vh) = current_viewport();
    if vw <= 0
        || vh <= 0
        || position.x < vx as f32
        || position.y < vy as f32
        || position.x > (vx + vw) as f32
        || position.y > (vy + vh) as f32
    {
        return None;
    }
    Some(vec2(
        (position.x - vx as f32) / vw as f32 * CANVAS_WIDTH,
        (position.y - vy as f32) / vh as f32 * CANVAS_HEIGHT,
    ))
}

fn pointer_just_pressed() -> bool {
    is_mouse_button_pressed(MouseButton::Left)
        || touches()
            .iter()
            .any(|touch| touch.phase == TouchPhase::Started)
}

#[cfg(test)]
mod tests {
    use super::{
        TITLE_CONFIRM_FADE_DURATION, freeplay_button_rect, options_button_rect, options_label_rect,
        title_confirm_fade_alpha,
    };
    use crate::objects::note_atlas::NoteAtlas;

    fn load_atlas(path: &str) -> Option<NoteAtlas> {
        let xml = std::fs::read_to_string(path).ok()?;
        Some(NoteAtlas::from_xml(&xml))
    }

    #[test]
    fn title_and_main_menu_sparrow_atlases_contain_required_animations() {
        let (Some(logo), Some(gf), Some(enter), Some(freeplay), Some(options), Some(mods)) = (
            load_atlas("assets/images/logoBumpin.xml"),
            load_atlas("assets/images/gfDanceTitle.xml"),
            load_atlas("assets/images/titleEnter.xml"),
            load_atlas("assets/images/mainmenu/menu_freeplay.xml"),
            load_atlas("assets/images/mainmenu/menu_options.xml"),
            load_atlas("assets/images/mainmenu/menu_mods.xml"),
        ) else {
            return;
        };

        assert!(!logo.frames_by_prefix("logo bumpin").is_empty());
        assert_eq!(gf.frames_by_prefix("gfDance").len(), 30);
        assert!(!enter.frames_by_prefix("ENTER IDLE").is_empty());
        assert!(!enter.frames_by_prefix("ENTER PRESSED").is_empty());
        assert!(!freeplay.frames_by_prefix("freeplay idle").is_empty());
        assert!(!freeplay.frames_by_prefix("freeplay selected").is_empty());
        assert!(!options.frames_by_prefix("options idle").is_empty());
        assert!(!mods.frames_by_prefix("mods idle").is_empty());
        assert!(!mods.frames_by_prefix("mods selected").is_empty());
        assert!(!options.frames_by_prefix("options selected").is_empty());
    }

    #[test]
    fn title_confirm_white_overlay_fades_out_exponentially_for_0_7_seconds() {
        assert!((title_confirm_fade_alpha(0.0) - 1.0).abs() < 0.0001);
        assert!(title_confirm_fade_alpha(0.35) < 0.04);
        assert_eq!(title_confirm_fade_alpha(TITLE_CONFIRM_FADE_DURATION), 0.0);
        assert_eq!(title_confirm_fade_alpha(1.0), 0.0);
    }

    #[test]
    fn main_menu_hitboxes_match_the_baked_layout_offsets_and_scales() {
        let freeplay = freeplay_button_rect();
        let options = options_button_rect();
        let label = options_label_rect();

        let online = super::online_button_rect();
        assert!((freeplay.x - 382.35).abs() < 0.01);
        assert!((freeplay.y - 92.14).abs() < 0.01);
        assert!((freeplay.w - 635.0 * 0.78 * 1.3499997 * 0.7999999).abs() < 0.01);
        assert!((freeplay.h - 174.0 * 0.78 * 1.3499997 * 0.7999999).abs() < 0.01);
        assert!((online.x - 404.0).abs() < 0.01);
        assert!((online.y - 238.0).abs() < 0.01);
        assert!((options.x - 538.49).abs() < 0.01);
        assert!((options.y - 357.34).abs() < 0.01);
        assert!((options.w - 211.0 * 0.82 * 1.2999997).abs() < 0.01);
        assert!((options.h - 226.0 * 0.82 * 1.2999997).abs() < 0.01);
        assert!((label.x - 480.0).abs() < 0.01);
        assert!((label.y - 580.0).abs() < 0.01);
        assert!((label.w - 210.0 * 1.6499994).abs() < 0.01);
        assert!((label.h - 38.0 * 1.6499994).abs() < 0.01);
    }
}
