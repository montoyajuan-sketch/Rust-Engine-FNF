use crate::backend::mod_support::{self, ModInfo};
use crate::canvas::{CANVAS_HEIGHT, CANVAS_WIDTH, current_viewport};
use crate::states::input::ControlInputFrame;
use macroquad::audio::{PlaySoundParams, Sound, play_sound};
use macroquad::prelude::*;
use serde_json::{Map, Number, Value};
use std::fs::{self, OpenOptions};
use std::io::Write;

const LIST_X: f32 = 34.0;
const LIST_Y: f32 = 48.0;
const LIST_W: f32 = 365.0;
const LIST_H: f32 = 474.0;
const VISIBLE_ROWS: isize = 5;
const ROW_H: f32 = 88.0;
const DETAILS_X: f32 = 420.0;
const DETAILS_W: f32 = 830.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ModsMenuAction {
    #[default]
    None,
    Back,
    Reload,
    Restart,
}

struct ModEntry {
    info: ModInfo,
    icon: Option<Texture2D>,
    pixel_icon: bool,
}

struct ModSetting {
    key: String,
    name: String,
    description: String,
    kind: String,
    value: Value,
    options: Vec<Value>,
    min: Option<f64>,
    max: Option<f64>,
    step: f64,
    format: String,
}

struct ModSettingsPanel {
    folder: String,
    title: String,
    items: Vec<ModSetting>,
    selected: usize,
}

pub struct ModsMenuState {
    background: Option<Texture2D>,
    font: Option<Font>,
    entries: Vec<ModEntry>,
    antialiasing: bool,
    selected_mod: usize,
    hovering_on_mods: bool,
    selected_button: usize,
    elapsed: f32,
    no_mods_elapsed: f32,
    changed: bool,
    restart_required: bool,
    restart_error: Option<String>,
    settings: Option<ModSettingsPanel>,
    scroll_sound: Option<Sound>,
    confirm_sound: Option<Sound>,
    cancel_sound: Option<Sound>,
}

impl ModsMenuState {
    pub async fn load(antialiasing: bool) -> Self {
        let background = mod_support::load_texture("assets/images/menuDesat.png")
            .await
            .ok();
        if let Some(texture) = background.as_ref() {
            texture.set_filter(if antialiasing {
                FilterMode::Linear
            } else {
                FilterMode::Nearest
            });
        }

        let font = mod_support::load_ttf_font("assets/fonts/vcr.ttf")
            .await
            .ok();
        let scroll_sound = mod_support::load_sound("assets/sounds/scrollMenu.ogg")
            .await
            .ok();
        let confirm_sound = mod_support::load_sound("assets/sounds/confirmMenu.ogg")
            .await
            .ok();
        let cancel_sound = mod_support::load_sound("assets/sounds/cancelMenu.ogg")
            .await
            .ok();
        let entries = load_entries(antialiasing).await;

        Self {
            background,
            font,
            entries,
            antialiasing,
            selected_mod: 0,
            hovering_on_mods: true,
            selected_button: 0,
            elapsed: 0.0,
            no_mods_elapsed: 0.0,
            changed: false,
            restart_required: false,
            restart_error: None,
            settings: None,
            scroll_sound,
            confirm_sound,
            cancel_sound,
        }
    }

    pub async fn reload(&mut self) {
        mods_diagnostic_log("reload: begin");
        let selected_folder = self
            .entries
            .get(self.selected_mod)
            .map(|entry| entry.info.folder.clone());
        mods_diagnostic_log(&format!(
            "reload: selected={}",
            selected_folder.as_deref().unwrap_or("<none>")
        ));
        mods_diagnostic_log("reload: before mod manager rescan");
        mod_support::reload_manager();
        let infos = mod_support::mod_infos();
        mods_diagnostic_log(&format!(
            "reload: manager returned {} packs: {}",
            infos.len(),
            infos
                .iter()
                .map(|info| info.folder.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
        mods_diagnostic_log("reload: before loading entries");
        self.entries = load_entries(self.antialiasing).await;
        mods_diagnostic_log(&format!("reload: entries loaded ({})", self.entries.len()));
        self.selected_mod = selected_folder
            .and_then(|folder| {
                self.entries
                    .iter()
                    .position(|entry| entry.info.folder.eq_ignore_ascii_case(&folder))
            })
            .unwrap_or(0)
            .min(self.entries.len().saturating_sub(1));
        self.hovering_on_mods = true;
        self.selected_button = 0;
        // A folder rescan must not discard pending enable/order changes.
        self.play_scroll();
        mods_diagnostic_log("reload: completed");
    }

    pub fn set_restart_error(&mut self, message: String) {
        self.restart_error = Some(message);
    }

    pub fn update(&mut self, elapsed: f32, input: ControlInputFrame) -> ModsMenuAction {
        let dt = elapsed.clamp(0.0, 0.1);
        self.elapsed += dt;

        if self.settings.is_some() {
            self.update_settings(input);
            return ModsMenuAction::None;
        }

        if self.entries.is_empty() {
            self.no_mods_elapsed += dt;
            if input.back_pressed
                || is_key_pressed(KeyCode::Escape)
                || is_key_pressed(KeyCode::Backspace)
            {
                self.play_cancel();
                return ModsMenuAction::Back;
            }
            if input.menu_action_a_pressed || input.accept_pressed || input.space_pressed {
                return ModsMenuAction::Reload;
            }
            if mouse_canvas_position().is_some_and(|mouse| {
                reload_button_rect().contains(mouse) && is_mouse_button_pressed(MouseButton::Left)
            }) {
                return ModsMenuAction::Reload;
            }
            return ModsMenuAction::None;
        }

        if input.back_pressed
            || is_key_pressed(KeyCode::Escape)
            || is_key_pressed(KeyCode::Backspace)
        {
            self.play_cancel();
            if self.hovering_on_mods {
                return if self.restart_required {
                    ModsMenuAction::Restart
                } else {
                    ModsMenuAction::Back
                };
            }
            self.hovering_on_mods = true;
            self.play_scroll();
            return ModsMenuAction::None;
        }

        let up = input.ui_up_pressed || input.lane_pressed[2];
        let down = input.ui_down_pressed || input.lane_pressed[1];
        let left = input.ui_left_pressed || input.lane_pressed[0];
        let right = input.ui_right_pressed || input.lane_pressed[3];
        let accept = input.accept_pressed || input.space_pressed || input.menu_action_a_pressed;

        if self.hovering_on_mods {
            if up {
                self.change_selected_mod(-1);
            } else if down {
                self.change_selected_mod(1);
            } else if right {
                self.hovering_on_mods = false;
                self.selected_button = 0;
                self.play_scroll();
            } else if accept {
                self.toggle_selected_mod();
            }
        } else {
            if left {
                self.selected_button = self.selected_button.saturating_sub(1);
                self.play_scroll();
            } else if right {
                self.selected_button = (self.selected_button + 1).min(4);
                self.play_scroll();
            } else if up {
                self.hovering_on_mods = true;
                self.play_scroll();
            } else if down {
                self.selected_button = (self.selected_button + 1).min(4);
                self.play_scroll();
            } else if accept {
                self.activate_button(self.selected_button);
            }
        }

        if let Some(mouse) = mouse_canvas_position() {
            if is_mouse_button_pressed(MouseButton::Left) {
                for index in 0..self.entries.len() {
                    if let Some(rect) = self.row_rect(index) {
                        if rect.contains(mouse) {
                            self.selected_mod = index;
                            self.hovering_on_mods = true;
                            self.play_scroll();
                            return ModsMenuAction::None;
                        }
                    }
                }

                if reload_button_rect().contains(mouse) {
                    return ModsMenuAction::Reload;
                }
                if all_button_rect().contains(mouse) {
                    self.set_all_mods_enabled(!self.entries.iter().all(|entry| entry.info.enabled));
                    return ModsMenuAction::None;
                }
                for index in 0..5 {
                    if toolbar_button_rect(index).contains(mouse) {
                        self.hovering_on_mods = false;
                        self.selected_button = index;
                        self.activate_button(index);
                        return ModsMenuAction::None;
                    }
                }
            }
        }

        let (_, wheel_y) = mouse_wheel();
        if wheel_y.abs() > 0.0 {
            if let Some(mouse) = mouse_canvas_position() {
                if list_rect().contains(mouse) {
                    self.change_selected_mod(if wheel_y > 0.0 { -1 } else { 1 });
                }
            }
        }

        ModsMenuAction::None
    }

    pub fn draw(&self) {
        clear_background(Color::from_rgba(17, 14, 27, 255));
        if let Some(background) = self.background.as_ref() {
            let tint = self
                .selected_entry()
                .map(|entry| pack_color(&entry.info))
                .unwrap_or(Color::from_rgba(102, 90, 255, 255));
            draw_texture_ex(
                background,
                0.0,
                0.0,
                Color::new(tint.r.max(0.35), tint.g.max(0.28), tint.b.max(0.35), 0.46),
                DrawTextureParams {
                    dest_size: Some(vec2(CANVAS_WIDTH, CANVAS_HEIGHT)),
                    ..Default::default()
                },
            );
        }
        draw_rectangle(
            0.0,
            0.0,
            CANVAS_WIDTH,
            CANVAS_HEIGHT,
            Color::new(0.0, 0.0, 0.0, 0.22),
        );

        draw_text_ex(
            "MODS",
            LIST_X,
            34.0,
            text_params(self.font.as_ref(), 27, WHITE),
        );
        draw_text_ex(
            "INSTALLED MODPACKS",
            LIST_X + 2.0,
            LIST_Y + 20.0,
            text_params(self.font.as_ref(), 15, Color::from_rgba(220, 215, 235, 255)),
        );

        panel(list_rect(), 0.68);
        panel(header_rect(), 0.66);
        panel(description_rect(), 0.66);

        self.draw_mod_list();
        self.draw_mod_details();
        self.draw_left_buttons();
        self.draw_toolbar();

        draw_text_ex(
            "UP/DOWN: SELECT    RIGHT: ACTIONS    ENTER: TOGGLE    ESC: BACK",
            420.0,
            704.0,
            text_params(self.font.as_ref(), 14, Color::from_rgba(225, 220, 235, 255)),
        );

        if self.restart_required {
            draw_text_ex(
                "A MOD REQUIRES A FULL GAME RESTART — PRESS ESC TO RESTART",
                420.0,
                682.0,
                text_params(self.font.as_ref(), 14, Color::from_rgba(255, 204, 120, 255)),
            );
        } else if self.changed {
            draw_text_ex(
                "MOD LIST CHANGED — RESTART THE GAME TO APPLY THE NEW LOAD ORDER",
                420.0,
                682.0,
                text_params(self.font.as_ref(), 14, Color::from_rgba(255, 204, 120, 255)),
            );
        }
        if let Some(error) = self.restart_error.as_deref() {
            draw_text_ex(
                error,
                420.0,
                658.0,
                text_params(self.font.as_ref(), 13, Color::from_rgba(255, 120, 120, 255)),
            );
        }

        if let Some(settings) = self.settings.as_ref() {
            self.draw_settings(settings);
        }
    }

    fn draw_mod_list(&self) {
        if self.entries.is_empty() {
            let text = "NO MODS FOUND\n\nAdd mod folders inside:\n/mods";
            draw_text_ex(
                text,
                LIST_X + 24.0,
                LIST_Y + 190.0,
                text_params(
                    self.font.as_ref(),
                    22,
                    Color::new(
                        1.0,
                        1.0,
                        1.0,
                        0.78 + 0.22 * (self.no_mods_elapsed * 2.4).sin().abs(),
                    ),
                ),
            );
            return;
        }

        let start = self.selected_mod as isize - VISIBLE_ROWS / 2;
        let end = start + VISIBLE_ROWS;
        for index in start.max(0)..end.min(self.entries.len() as isize) {
            let Some(entry) = self.entries.get(index as usize) else {
                continue;
            };
            let Some(rect) = self.row_rect(index as usize) else {
                continue;
            };

            if index as usize == self.selected_mod {
                draw_rectangle(
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    if self.hovering_on_mods {
                        Color::new(1.0, 1.0, 1.0, 0.88)
                    } else {
                        Color::new(1.0, 1.0, 1.0, 0.24)
                    },
                );
            } else {
                draw_rectangle(
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    Color::new(1.0, 1.0, 1.0, 0.055),
                );
            }

            let icon_rect = Rect::new(rect.x + 8.0, rect.y + 8.0, 70.0, 70.0);
            self.draw_entry_icon(entry, icon_rect, 70.0);
            let title_color = if entry.info.enabled {
                WHITE
            } else {
                Color::from_rgba(155, 155, 165, 255)
            };
            let text_color = if index as usize == self.selected_mod && self.hovering_on_mods {
                Color::from_rgba(28, 23, 38, 255)
            } else {
                title_color
            };
            let name = display_name(entry);
            draw_text_ex(
                &truncate_text(&name, 22),
                rect.x + 91.0,
                rect.y + 36.0,
                text_params(self.font.as_ref(), 18, text_color),
            );
            let status = if entry.info.enabled { "ON" } else { "OFF" };
            draw_text_ex(
                status,
                rect.x + rect.w - 43.0,
                rect.y + 36.0,
                text_params(
                    self.font.as_ref(),
                    13,
                    if entry.info.enabled {
                        Color::from_rgba(120, 240, 150, 255)
                    } else {
                        Color::from_rgba(245, 120, 120, 255)
                    },
                ),
            );
        }

        let count = format!("{}/{}", self.selected_mod + 1, self.entries.len());
        draw_text_ex(
            &count,
            LIST_X + LIST_W - 47.0,
            LIST_Y + LIST_H - 12.0,
            text_params(self.font.as_ref(), 14, WHITE),
        );
    }

    fn draw_mod_details(&self) {
        let Some(entry) = self.selected_entry() else {
            draw_text_ex(
                "NO MODPACK SELECTED",
                DETAILS_X + 38.0,
                330.0,
                text_params(self.font.as_ref(), 28, WHITE),
            );
            return;
        };

        let color = pack_color(&entry.info);
        draw_rectangle(
            header_rect().x,
            header_rect().y,
            header_rect().w,
            header_rect().h,
            Color::new(0.0, 0.0, 0.0, 0.32),
        );
        draw_rectangle(
            header_rect().x,
            header_rect().y,
            5.0,
            header_rect().h,
            color,
        );

        let icon_rect = Rect::new(DETAILS_X + 22.0, 62.0, 130.0, 130.0);
        self.draw_entry_icon(entry, icon_rect, 130.0);

        let name = display_name(entry);
        draw_text_ex(
            &truncate_text(&name, 46),
            DETAILS_X + 180.0,
            110.0,
            text_params(self.font.as_ref(), 36, WHITE),
        );
        draw_text_ex(
            &format!("FOLDER  {}", entry.info.folder),
            DETAILS_X + 182.0,
            145.0,
            text_params(self.font.as_ref(), 16, Color::from_rgba(220, 215, 235, 255)),
        );
        let state = if entry.info.enabled {
            "ENABLED"
        } else {
            "DISABLED"
        };
        draw_text_ex(
            state,
            DETAILS_X + 182.0,
            179.0,
            text_params(
                self.font.as_ref(),
                17,
                if entry.info.enabled {
                    Color::from_rgba(120, 240, 150, 255)
                } else {
                    Color::from_rgba(255, 125, 125, 255)
                },
            ),
        );

        let description = entry
            .info
            .manifest
            .as_ref()
            .and_then(|manifest| manifest.description.as_deref())
            .filter(|description| !description.trim().is_empty())
            .unwrap_or("No description provided.");
        let mut y = 259.0;
        for line in wrap_text(description, 760.0, self.font.as_ref(), 20) {
            if y > 490.0 {
                break;
            }
            draw_text_ex(
                &line,
                DETAILS_X + 28.0,
                y,
                text_params(self.font.as_ref(), 20, WHITE),
            );
            y += 29.0;
        }

        if let Some(manifest) = entry.info.manifest.as_ref() {
            if let Some(version) = manifest
                .version
                .as_deref()
                .filter(|value| !value.is_empty())
            {
                draw_text_ex(
                    &format!("VERSION  {version}"),
                    DETAILS_X + 28.0,
                    515.0,
                    text_params(self.font.as_ref(), 16, Color::from_rgba(205, 200, 225, 255)),
                );
            }
            if manifest.runs_globally {
                draw_text_ex(
                    "RUNS GLOBALLY",
                    DETAILS_X + 28.0,
                    546.0,
                    text_params(self.font.as_ref(), 16, Color::from_rgba(205, 200, 225, 255)),
                );
            }
            if manifest.restart == Some(true) {
                draw_text_ex(
                    "THIS MOD REQUESTS A RESTART WHEN CHANGED",
                    DETAILS_X + 28.0,
                    575.0,
                    text_params(self.font.as_ref(), 15, Color::from_rgba(255, 204, 120, 255)),
                );
            }
        }
    }

    fn draw_left_buttons(&self) {
        draw_button(
            reload_button_rect(),
            "RELOAD",
            false,
            self.font.as_ref(),
            Color::from_rgba(24, 20, 34, 255),
        );
        let all_enabled =
            !self.entries.is_empty() && self.entries.iter().all(|entry| entry.info.enabled);
        draw_button(
            all_button_rect(),
            if all_enabled {
                "DISABLE ALL"
            } else {
                "ENABLE ALL"
            },
            false,
            self.font.as_ref(),
            if all_enabled {
                Color::from_rgba(110, 42, 48, 255)
            } else {
                Color::from_rgba(34, 108, 65, 255)
            },
        );
    }

    fn draw_toolbar(&self) {
        let labels = ["TOP", "MOVE UP", "MOVE DOWN", "SETTINGS", "ON / OFF"];
        for (index, label) in labels.iter().enumerate() {
            let enabled = !self.entries.is_empty()
                && (index != 3 || self.selected_has_settings())
                && (index != 0 || self.selected_mod > 0)
                && (index != 1 || self.selected_mod > 0)
                && (index != 2 || self.selected_mod + 1 < self.entries.len());
            let selected = !self.hovering_on_mods && self.selected_button == index;
            let tint = if index == 4 {
                self.selected_entry()
                    .map(|entry| {
                        if entry.info.enabled {
                            Color::from_rgba(130, 45, 50, 255)
                        } else {
                            Color::from_rgba(35, 115, 68, 255)
                        }
                    })
                    .unwrap_or(Color::from_rgba(24, 20, 34, 255))
            } else {
                Color::from_rgba(24, 20, 34, 255)
            };
            draw_button(
                toolbar_button_rect(index),
                label,
                selected,
                self.font.as_ref(),
                if enabled {
                    tint
                } else {
                    Color::from_rgba(45, 43, 53, 255)
                },
            );
            if !enabled {
                let rect = toolbar_button_rect(index);
                draw_rectangle(
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    Color::new(0.0, 0.0, 0.0, 0.35),
                );
            }
        }
    }

    fn draw_settings(&self, settings: &ModSettingsPanel) {
        draw_rectangle(
            0.0,
            0.0,
            CANVAS_WIDTH,
            CANVAS_HEIGHT,
            Color::new(0.0, 0.0, 0.0, 0.78),
        );
        let panel_rect = Rect::new(92.0, 58.0, 1096.0, 600.0);
        panel(panel_rect, 0.96);
        draw_text_ex(
            &format!("{} SETTINGS", settings.title.to_uppercase()),
            128.0,
            112.0,
            text_params(self.font.as_ref(), 32, WHITE),
        );

        if settings.items.is_empty() {
            draw_text_ex(
                "No valid settings were found in data/settings.json.",
                132.0,
                190.0,
                text_params(self.font.as_ref(), 22, WHITE),
            );
        }

        let start = settings.selected.saturating_sub(5);
        for (row, setting) in settings.items.iter().enumerate().skip(start).take(9) {
            let y = 145.0 + (row - start) as f32 * 52.0;
            let selected = row == settings.selected;
            if selected {
                draw_rectangle(
                    120.0,
                    y - 29.0,
                    1040.0,
                    44.0,
                    Color::new(1.0, 1.0, 1.0, 0.16),
                );
            }
            draw_text_ex(
                &truncate_text(&setting.name, 38),
                140.0,
                y,
                text_params(
                    self.font.as_ref(),
                    20,
                    if selected {
                        Color::from_rgba(255, 180, 230, 255)
                    } else {
                        WHITE
                    },
                ),
            );
            let value = format_setting_value(setting);
            draw_text_ex(
                &truncate_text(&value, 34),
                790.0,
                y,
                text_params(self.font.as_ref(), 20, Color::from_rgba(255, 220, 245, 255)),
            );
        }

        if let Some(setting) = settings.items.get(settings.selected) {
            let description = if setting.description.trim().is_empty() {
                "No description provided."
            } else {
                &setting.description
            };
            draw_text_ex(
                &truncate_text(description, 115),
                130.0,
                620.0,
                text_params(self.font.as_ref(), 16, Color::from_rgba(215, 210, 230, 255)),
            );
        }
        draw_text_ex(
            "UP/DOWN: SELECT    LEFT/RIGHT: CHANGE    ENTER: CHANGE    ESC: RETURN",
            130.0,
            680.0,
            text_params(self.font.as_ref(), 15, WHITE),
        );
    }

    fn selected_entry(&self) -> Option<&ModEntry> {
        self.entries.get(self.selected_mod)
    }

    fn selected_has_settings(&self) -> bool {
        self.selected_entry()
            .and_then(|entry| mod_support::mod_settings_path(&entry.info.folder))
            .is_some()
    }

    fn row_rect(&self, index: usize) -> Option<Rect> {
        let offset = index as isize - self.selected_mod as isize + VISIBLE_ROWS / 2;
        if offset < 0 || offset >= VISIBLE_ROWS {
            return None;
        }
        Some(Rect::new(
            LIST_X + 8.0,
            LIST_Y + 42.0 + offset as f32 * ROW_H,
            LIST_W - 16.0,
            ROW_H - 5.0,
        ))
    }

    fn draw_entry_icon(&self, entry: &ModEntry, rect: Rect, size: f32) {
        if let Some(texture) = entry.icon.as_ref() {
            let (source, frames) =
                icon_source_rect(texture, self.elapsed, entry.info.manifest.as_ref());
            let tint = if entry.info.enabled {
                WHITE
            } else {
                Color::from_rgba(130, 130, 140, 255)
            };
            let _ = frames;
            draw_texture_ex(
                texture,
                rect.x,
                rect.y,
                tint,
                DrawTextureParams {
                    dest_size: Some(vec2(size, size)),
                    source: Some(source),
                    ..Default::default()
                },
            );
            if entry.pixel_icon {
                draw_rectangle_lines(
                    rect.x,
                    rect.y,
                    size,
                    size,
                    1.0,
                    Color::new(1.0, 1.0, 1.0, 0.35),
                );
            }
        } else {
            let color = pack_color(&entry.info);
            draw_rectangle(rect.x, rect.y, size, size, color);
            draw_rectangle_lines(
                rect.x,
                rect.y,
                size,
                size,
                1.0,
                Color::new(1.0, 1.0, 1.0, 0.25),
            );
            let initial = display_name(entry)
                .chars()
                .next()
                .unwrap_or('?')
                .to_ascii_uppercase()
                .to_string();
            let font_size = (size * 0.62) as u16;
            let width = measure_text(&initial, self.font.as_ref(), font_size, 1.0).width;
            draw_text_ex(
                &initial,
                rect.x + (size - width) * 0.5,
                rect.y + size * 0.70,
                text_params(self.font.as_ref(), font_size, WHITE),
            );
        }
    }

    fn change_selected_mod(&mut self, direction: i32) {
        if self.entries.is_empty() {
            return;
        }
        let next =
            (self.selected_mod as i32 + direction).clamp(0, self.entries.len() as i32 - 1) as usize;
        if next != self.selected_mod {
            self.selected_mod = next;
            self.play_scroll();
        }
    }

    fn activate_button(&mut self, index: usize) {
        match index {
            0 => self.move_selected_mod(0),
            1 => self.move_selected_mod(self.selected_mod.saturating_sub(1)),
            2 => self.move_selected_mod(
                (self.selected_mod + 1).min(self.entries.len().saturating_sub(1)),
            ),
            3 => self.open_settings(),
            4 => self.toggle_selected_mod(),
            _ => {}
        }
    }

    fn move_selected_mod(&mut self, position: usize) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        let folder = entry.info.folder.clone();
        if position == self.selected_mod {
            return;
        }
        let first = self.selected_mod.min(position);
        let last = self
            .selected_mod
            .max(position)
            .min(self.entries.len().saturating_sub(1));
        let needs_restart = self.entries[first..=last].iter().any(|entry| {
            entry
                .info
                .manifest
                .as_ref()
                .is_some_and(|pack| pack.restart == Some(true))
        });
        if !mod_support::move_mod_to_position(&folder, position) {
            return;
        }
        self.restart_required |= needs_restart;
        let entry = self.entries.remove(self.selected_mod);
        let new_position = position.min(self.entries.len());
        self.entries.insert(new_position, entry);
        self.selected_mod = new_position;
        self.changed = true;
        self.play_scroll();
    }

    fn toggle_selected_mod(&mut self) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        let folder = entry.info.folder.clone();
        let enabled = !entry.info.enabled;
        let needs_restart = entry
            .info
            .manifest
            .as_ref()
            .is_some_and(|pack| pack.restart == Some(true));
        if mod_support::set_mod_enabled(&folder, enabled) {
            self.restart_required |= needs_restart;
            if let Some(entry) = self.entries.get_mut(self.selected_mod) {
                entry.info.enabled = enabled;
            }
            self.changed = true;
            self.play_confirm();
        }
    }

    fn set_all_mods_enabled(&mut self, enabled: bool) {
        let needs_restart = self.entries.iter().any(|entry| {
            entry.info.enabled != enabled
                && entry
                    .info
                    .manifest
                    .as_ref()
                    .is_some_and(|pack| pack.restart == Some(true))
        });
        if mod_support::set_all_mods_enabled(enabled) {
            self.restart_required |= needs_restart;
            for entry in &mut self.entries {
                entry.info.enabled = enabled;
            }
            self.changed = true;
            self.play_confirm();
        }
    }

    fn open_settings(&mut self) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        let folder = entry.info.folder.clone();
        let title = display_name(entry);
        let Some(path) = mod_support::mod_settings_path(&folder) else {
            return;
        };
        let Ok(raw) = fs::read_to_string(path) else {
            return;
        };
        let Ok(values) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        let Some(options) = values.as_array() else {
            return;
        };
        let saved = read_settings_save(&folder);
        let items = options
            .iter()
            .filter_map(|option| {
                let key = option["save"].as_str()?.trim().to_string();
                if key.is_empty() {
                    return None;
                }
                let kind = option["type"]
                    .as_str()
                    .unwrap_or("bool")
                    .to_ascii_lowercase();
                let default = option["value"].clone();
                let choices = option["options"].as_array().cloned().unwrap_or_default();
                let value = saved
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| default_setting_value(&kind, &default, &choices));
                Some(ModSetting {
                    key,
                    name: option["name"]
                        .as_str()
                        .filter(|value| !value.trim().is_empty())
                        .unwrap_or_else(|| option["save"].as_str().unwrap_or("Setting"))
                        .to_string(),
                    description: option["description"].as_str().unwrap_or("").to_string(),
                    kind,
                    value,
                    options: choices,
                    min: option["min"].as_f64(),
                    max: option["max"].as_f64(),
                    step: option["step"].as_f64().unwrap_or(1.0).abs().max(0.0001),
                    format: option["format"].as_str().unwrap_or("").to_string(),
                })
            })
            .collect();
        self.settings = Some(ModSettingsPanel {
            folder,
            title,
            items,
            selected: 0,
        });
        self.play_confirm();
    }

    fn update_settings(&mut self, input: ControlInputFrame) {
        if input.back_pressed
            || is_key_pressed(KeyCode::Escape)
            || is_key_pressed(KeyCode::Backspace)
        {
            self.save_settings();
            self.settings = None;
            self.play_cancel();
            return;
        }

        let Some(settings) = self.settings.as_mut() else {
            return;
        };
        if settings.items.is_empty() {
            return;
        }
        if input.ui_up_pressed || input.lane_pressed[2] {
            settings.selected = settings.selected.saturating_sub(1);
            self.play_scroll();
        } else if input.ui_down_pressed || input.lane_pressed[1] {
            settings.selected = (settings.selected + 1).min(settings.items.len() - 1);
            self.play_scroll();
        } else if input.ui_left_pressed || input.lane_pressed[0] {
            let requires_restart = self.entries.iter().any(|entry| {
                entry.info.folder.eq_ignore_ascii_case(&settings.folder)
                    && entry
                        .info
                        .manifest
                        .as_ref()
                        .is_some_and(|pack| pack.restart == Some(true))
            });
            let previous = settings.items[settings.selected].value.clone();
            change_setting_value(&mut settings.items[settings.selected], -1);
            if settings.items[settings.selected].value != previous {
                self.restart_required |= requires_restart;
            }
            self.save_settings();
        } else if input.ui_right_pressed
            || input.lane_pressed[3]
            || input.accept_pressed
            || input.space_pressed
        {
            let requires_restart = self.entries.iter().any(|entry| {
                entry.info.folder.eq_ignore_ascii_case(&settings.folder)
                    && entry
                        .info
                        .manifest
                        .as_ref()
                        .is_some_and(|pack| pack.restart == Some(true))
            });
            let previous = settings.items[settings.selected].value.clone();
            change_setting_value(&mut settings.items[settings.selected], 1);
            if settings.items[settings.selected].value != previous {
                self.restart_required |= requires_restart;
            }
            self.save_settings();
        }
    }

    fn save_settings(&self) {
        let Some(settings) = self.settings.as_ref() else {
            return;
        };
        let path = mod_support::mod_settings_storage_path();
        let mut root = fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
        let mut values = Map::new();
        for setting in &settings.items {
            values.insert(setting.key.clone(), setting.value.clone());
        }
        root.insert(settings.folder.clone(), Value::Object(values));
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(serialized) = serde_json::to_string_pretty(&Value::Object(root)) {
            let _ = fs::write(path, serialized);
        }
    }

    fn play_scroll(&self) {
        if let Some(sound) = self.scroll_sound.as_ref() {
            play_sound(
                sound,
                PlaySoundParams {
                    looped: false,
                    volume: 0.48,
                },
            );
        }
    }

    fn play_confirm(&self) {
        if let Some(sound) = self.confirm_sound.as_ref() {
            play_sound(
                sound,
                PlaySoundParams {
                    looped: false,
                    volume: 0.65,
                },
            );
        }
    }

    fn play_cancel(&self) {
        if let Some(sound) = self.cancel_sound.as_ref() {
            play_sound(
                sound,
                PlaySoundParams {
                    looped: false,
                    volume: 0.55,
                },
            );
        }
    }
}

async fn load_entries(antialiasing: bool) -> Vec<ModEntry> {
    mods_diagnostic_log("load_entries: begin");
    let infos = mod_support::mod_infos();
    mods_diagnostic_log(&format!(
        "load_entries: {} packs discovered: {}",
        infos.len(),
        infos
            .iter()
            .map(|info| info.folder.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    ));
    let mut entries = Vec::with_capacity(infos.len());
    for info in infos {
        mods_diagnostic_log(&format!("load_entries: begin pack '{}'", info.folder));
        let icon_path = mod_support::mod_icon_path(&info.folder);
        let pixel_icon = icon_path
            .as_ref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case("pack-pixel.png"));
        let icon = if let Some(path) = icon_path {
            let raw = path.to_string_lossy().into_owned();
            mods_diagnostic_log(&format!(
                "load_entries: loading icon for '{}' from {}",
                info.folder, raw
            ));
            let result = macroquad::texture::load_texture(&raw).await.ok();
            mods_diagnostic_log(&format!(
                "load_entries: icon for '{}' {}",
                info.folder,
                if result.is_some() {
                    "loaded"
                } else {
                    "failed (fallback icon)"
                }
            ));
            result
        } else {
            mods_diagnostic_log(&format!("load_entries: '{}' has no pack icon", info.folder));
            None
        };
        if let Some(texture) = icon.as_ref() {
            texture.set_filter(if pixel_icon || !antialiasing {
                FilterMode::Nearest
            } else {
                FilterMode::Linear
            });
        }
        entries.push(ModEntry {
            info,
            icon,
            pixel_icon,
        });
    }
    mods_diagnostic_log(&format!("load_entries: complete ({})", entries.len()));
    entries
}

fn mods_diagnostic_log(message: &str) {
    let directory = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
        .or_else(|| std::env::current_dir().ok());
    let Some(directory) = directory else {
        return;
    };
    let path = directory.join("save").join("mods-reload-diagnostic.txt");
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{message}");
        let _ = file.flush();
    }
}

fn read_settings_save(folder: &str) -> Map<String, Value> {
    fs::read_to_string(mod_support::mod_settings_storage_path())
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|value| value.get(folder).and_then(Value::as_object).cloned())
        .unwrap_or_default()
}

fn default_setting_value(kind: &str, default: &Value, options: &[Value]) -> Value {
    if !default.is_null() {
        return default.clone();
    }
    match kind {
        "bool" => Value::Bool(false),
        "int" | "integer" | "float" | "fl" | "percent" => Value::Number(Number::from(0)),
        "string" | "str" => options
            .first()
            .cloned()
            .unwrap_or(Value::String(String::new())),
        "keybind" | "key" => Value::String("NONE".into()),
        _ => Value::Null,
    }
}

fn change_setting_value(setting: &mut ModSetting, direction: i32) {
    match setting.kind.as_str() {
        "bool" => {
            setting.value = Value::Bool(!setting.value.as_bool().unwrap_or(false));
        }
        "string" | "str" if !setting.options.is_empty() => {
            let current = setting
                .options
                .iter()
                .position(|value| value == &setting.value)
                .unwrap_or(0) as i32;
            let next = (current + direction).rem_euclid(setting.options.len() as i32) as usize;
            setting.value = setting.options[next].clone();
        }
        "int" | "integer" | "float" | "fl" | "percent" => {
            let current = setting.value.as_f64().unwrap_or(0.0);
            let mut next = current + setting.step * direction as f64;
            if let Some(min) = setting.min {
                next = next.max(min);
            }
            if let Some(max) = setting.max {
                next = next.min(max);
            }
            setting.value = if setting.kind == "int" || setting.kind == "integer" {
                Value::Number(Number::from(next.round() as i64))
            } else {
                Number::from_f64(next)
                    .map(Value::Number)
                    .unwrap_or(Value::Null)
            };
        }
        _ => {}
    }
}

fn format_setting_value(setting: &ModSetting) -> String {
    match setting.kind.as_str() {
        "bool" => {
            if setting.value.as_bool().unwrap_or(false) {
                "ON".into()
            } else {
                "OFF".into()
            }
        }
        "float" | "fl" | "percent" => {
            let value = setting.value.as_f64().unwrap_or(0.0);
            if setting.kind == "percent" || setting.format.contains('%') {
                format!("{value:.0}%")
            } else {
                format!("{value:.2}")
            }
        }
        "int" | "integer" => setting.value.as_i64().unwrap_or(0).to_string(),
        "keybind" | "key" => {
            if let Some(object) = setting.value.as_object() {
                let keyboard = object
                    .get("keyboard")
                    .and_then(Value::as_str)
                    .unwrap_or("NONE");
                let gamepad = object
                    .get("gamepad")
                    .and_then(Value::as_str)
                    .unwrap_or("NONE");
                format!("KB {keyboard} / PAD {gamepad}")
            } else {
                setting.value.as_str().unwrap_or("NONE").to_string()
            }
        }
        _ => setting
            .value
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| setting.value.to_string()),
    }
}

fn pack_color(info: &ModInfo) -> Color {
    let [r, g, b] = info
        .manifest
        .as_ref()
        .and_then(|manifest| manifest.color)
        .unwrap_or([102, 90, 255]);
    Color::from_rgba(r, g, b, 255)
}

fn display_name(entry: &ModEntry) -> String {
    entry
        .info
        .manifest
        .as_ref()
        .and_then(|manifest| manifest.name.as_deref())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(&entry.info.folder)
        .to_string()
}

fn icon_source_rect(
    texture: &Texture2D,
    elapsed: f32,
    manifest: Option<&crate::backend::mod_support::PackManifest>,
) -> (Rect, usize) {
    let width = texture.width();
    let height = texture.height();
    if width >= 150.0 && height >= 150.0 {
        let columns = (width / 150.0).floor().max(1.0) as usize;
        let rows = (height / 150.0).floor().max(1.0) as usize;
        let frames = columns * rows;
        let fps = manifest
            .and_then(|manifest| manifest.icon_framerate)
            .unwrap_or(10)
            .max(1) as f32;
        let index = ((elapsed.max(0.0) * fps).floor() as usize) % frames;
        let source = Rect::new(
            (index % columns) as f32 * 150.0,
            (index / columns) as f32 * 150.0,
            150.0,
            150.0,
        );
        (source, frames)
    } else {
        (Rect::new(0.0, 0.0, width, height), 1)
    }
}

fn panel(rect: Rect, alpha: f32) {
    draw_rectangle(
        rect.x,
        rect.y,
        rect.w,
        rect.h,
        Color::new(0.015, 0.012, 0.025, alpha),
    );
    draw_rectangle_lines(
        rect.x,
        rect.y,
        rect.w,
        rect.h,
        1.5,
        Color::new(1.0, 1.0, 1.0, 0.12),
    );
}

fn draw_button(rect: Rect, label: &str, selected: bool, font: Option<&Font>, color: Color) {
    draw_rectangle(
        rect.x,
        rect.y,
        rect.w,
        rect.h,
        if selected {
            Color::from_rgba(238, 230, 247, 235)
        } else {
            Color::new(color.r, color.g, color.b, 0.82)
        },
    );
    draw_rectangle_lines(
        rect.x,
        rect.y,
        rect.w,
        rect.h,
        if selected { 2.5 } else { 1.0 },
        if selected {
            Color::from_rgba(255, 95, 196, 255)
        } else {
            Color::new(1.0, 1.0, 1.0, 0.16)
        },
    );
    let font_size = 16;
    let width = measure_text(label, font, font_size, 1.0).width;
    draw_text_ex(
        label,
        rect.x + (rect.w - width) * 0.5,
        rect.y + rect.h * 0.61,
        text_params(
            font,
            font_size,
            if selected {
                Color::from_rgba(32, 25, 40, 255)
            } else {
                WHITE
            },
        ),
    );
}

fn text_params(font: Option<&Font>, size: u16, color: Color) -> TextParams<'_> {
    TextParams {
        font,
        font_size: size,
        color,
        ..Default::default()
    }
}

fn truncate_text(value: &str, max_chars: usize) -> String {
    let mut chars = value.chars();
    let result = chars.by_ref().take(max_chars).collect::<String>();
    if chars.next().is_some() {
        format!("{result}…")
    } else {
        result
    }
}

fn wrap_text(value: &str, max_width: f32, font: Option<&Font>, font_size: u16) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in value.split_whitespace() {
        let candidate = if current.is_empty() {
            word.to_string()
        } else {
            format!("{current} {word}")
        };
        if measure_text(&candidate, font, font_size, 1.0).width > max_width && !current.is_empty() {
            lines.push(std::mem::take(&mut current));
            current = word.to_string();
        } else {
            current = candidate;
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

fn list_rect() -> Rect {
    Rect::new(LIST_X, LIST_Y, LIST_W, LIST_H)
}

fn header_rect() -> Rect {
    Rect::new(DETAILS_X, 40.0, DETAILS_W, 170.0)
}

fn description_rect() -> Rect {
    Rect::new(DETAILS_X, 225.0, DETAILS_W, 430.0)
}

fn reload_button_rect() -> Rect {
    Rect::new(LIST_X, 548.0, 174.0, 62.0)
}

fn all_button_rect() -> Rect {
    Rect::new(LIST_X + 190.0, 548.0, 175.0, 62.0)
}

fn toolbar_button_rect(index: usize) -> Rect {
    Rect::new(DETAILS_X + 8.0 + index as f32 * 164.0, 578.0, 154.0, 62.0)
}

fn mouse_canvas_position() -> Option<Vec2> {
    let (x, y) = mouse_position();
    let dpi = macroquad::window::screen_dpi_scale().max(0.01);
    let position = vec2(x, y) / dpi;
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

#[cfg(test)]
mod tests {
    use super::{ModSetting, change_setting_value, default_setting_value, format_setting_value};
    use serde_json::json;

    #[test]
    fn mod_boolean_settings_toggle_and_numeric_settings_respect_limits() {
        let mut boolean = ModSetting {
            key: "enabled".into(),
            name: "Enabled".into(),
            description: String::new(),
            kind: "bool".into(),
            value: json!(false),
            options: Vec::new(),
            min: None,
            max: None,
            step: 1.0,
            format: String::new(),
        };
        change_setting_value(&mut boolean, 1);
        assert_eq!(boolean.value, json!(true));
        assert_eq!(format_setting_value(&boolean), "ON");

        let mut numeric = ModSetting {
            key: "amount".into(),
            name: "Amount".into(),
            description: String::new(),
            kind: "int".into(),
            value: json!(4),
            options: Vec::new(),
            min: Some(0.0),
            max: Some(5.0),
            step: 2.0,
            format: String::new(),
        };
        change_setting_value(&mut numeric, 1);
        assert_eq!(numeric.value, json!(5));
        change_setting_value(&mut numeric, -1);
        assert_eq!(numeric.value, json!(3));
    }

    #[test]
    fn mod_string_settings_cycle_through_the_declared_choices() {
        let mut setting = ModSetting {
            key: "theme".into(),
            name: "Theme".into(),
            description: String::new(),
            kind: "string".into(),
            value: json!("dark"),
            options: vec![json!("dark"), json!("light")],
            min: None,
            max: None,
            step: 1.0,
            format: String::new(),
        };
        change_setting_value(&mut setting, 1);
        assert_eq!(setting.value, json!("light"));
        change_setting_value(&mut setting, 1);
        assert_eq!(setting.value, json!("dark"));
    }

    #[test]
    fn missing_mod_setting_values_use_psych_style_defaults() {
        assert_eq!(
            default_setting_value("bool", &serde_json::Value::Null, &[]),
            json!(false)
        );
        assert_eq!(
            default_setting_value("string", &serde_json::Value::Null, &[json!("first")]),
            json!("first")
        );
    }
}
