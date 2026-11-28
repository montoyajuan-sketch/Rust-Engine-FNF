use crate::canvas::{CANVAS_HEIGHT, CANVAS_WIDTH, current_viewport};
use macroquad::prelude::*;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fs, path::PathBuf};

#[derive(Clone, Debug)]
pub struct LayoutItem {
    pub id: String,
    pub label: String,
    pub rect: Rect,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct LayoutTransform {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
}

impl Default for LayoutTransform {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            scale: 1.0,
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct SavedLayout {
    items: HashMap<String, LayoutTransform>,
}

pub struct LayoutEditor {
    pub active: bool,
    selected: Vec<String>,
    transforms: HashMap<String, LayoutTransform>,
    saved_timer: f32,
}

fn layout_storage_path() -> PathBuf {
    let relative_path = PathBuf::from("save/layout_editor.json");

    // Prefer the save folder shipped beside the executable. This keeps the
    // editor tied to the PC distribution even when Windows starts the game
    // with a different current working directory.
    if let Ok(executable) = std::env::current_exe() {
        if let Some(executable_dir) = executable.parent() {
            let executable_path = executable_dir.join(&relative_path);
            if executable_path
                .parent()
                .is_some_and(|directory| directory.is_dir())
            {
                return executable_path;
            }
        }
    }

    // Cargo/dev fallback: keep using the project's current working directory.
    relative_path
}

impl LayoutEditor {
    pub fn load() -> Self {
        let transforms = fs::read_to_string(layout_storage_path())
            .ok()
            .and_then(|raw| serde_json::from_str::<SavedLayout>(&raw).ok())
            .map(|saved| saved.items)
            .unwrap_or_default();
        Self {
            active: false,
            selected: Vec::new(),
            transforms,
            saved_timer: 0.0,
        }
    }

    pub fn inactive() -> Self {
        Self {
            active: false,
            selected: Vec::new(),
            transforms: HashMap::new(),
            saved_timer: 0.0,
        }
    }

    pub fn toggle(&mut self) {
        self.active = !self.active;
        self.selected.clear();
    }

    pub fn is_selected(&self, id: &str) -> bool {
        self.selected.iter().any(|selected| selected == id)
    }

    pub fn selected_count(&self) -> usize {
        self.selected.len()
    }

    pub fn transform(&self, id: &str) -> LayoutTransform {
        self.transforms.get(id).copied().unwrap_or_default()
    }

    pub fn position(&self, id: &str, base: Vec2) -> Vec2 {
        let transform = self.transform(id);
        base + vec2(transform.x, transform.y)
    }

    pub fn scale(&self, id: &str) -> f32 {
        self.transform(id).scale
    }

    /// Transforms a point around a fixed screen-space origin, then applies its offset.
    pub fn point(&self, id: &str, origin: Vec2, point: Vec2) -> Vec2 {
        let transform = self.transform(id);
        origin + (point - origin) * transform.scale + vec2(transform.x, transform.y)
    }

    pub fn rect(&self, id: &str, base: Rect) -> Rect {
        let transform = self.transform(id);
        Rect::new(
            base.x + transform.x,
            base.y + transform.y,
            base.w * transform.scale,
            base.h * transform.scale,
        )
    }

    pub fn update(&mut self, items: &[LayoutItem], dt: f32) {
        if !self.active {
            return;
        }

        self.saved_timer = (self.saved_timer - dt.max(0.0)).max(0.0);
        let control = is_key_down(KeyCode::LeftControl) || is_key_down(KeyCode::RightControl);

        if control && is_key_pressed(KeyCode::S) {
            self.save();
        }

        if is_mouse_button_pressed(MouseButton::Left) {
            if let Some(point) = mouse_canvas_position() {
                // Hit-test the transformed rectangle, not the original one,
                // so an item remains clickable after it has been moved or scaled.
                let hit_id = items
                    .iter()
                    .rev()
                    .find(|item| self.rect(&item.id, item.rect).contains(point))
                    .map(|item| item.id.clone());
                if let Some(id) = hit_id {
                    if control {
                        if let Some(index) =
                            self.selected.iter().position(|selected| selected == &id)
                        {
                            self.selected.remove(index);
                        } else {
                            self.selected.push(id);
                        }
                    } else {
                        self.selected.clear();
                        self.selected.push(id);
                    }
                } else if !control {
                    self.selected.clear();
                }
            }
        }

        if self.selected.is_empty() {
            return;
        }

        if is_key_pressed(KeyCode::Backspace) {
            for id in &self.selected {
                self.transforms.remove(id);
            }
        }

        let step = if is_key_down(KeyCode::LeftShift) || is_key_down(KeyCode::RightShift) {
            10.0
        } else {
            1.0
        };

        let mut delta = vec2(0.0, 0.0);
        if is_key_pressed(KeyCode::Left) {
            delta.x -= step;
        }
        if is_key_pressed(KeyCode::Right) {
            delta.x += step;
        }

        if control && is_key_pressed(KeyCode::Up) {
            self.change_scale(0.05);
        } else if control && is_key_pressed(KeyCode::Down) {
            self.change_scale(-0.05);
        } else {
            if is_key_pressed(KeyCode::Up) {
                delta.y -= step;
            }
            if is_key_pressed(KeyCode::Down) {
                delta.y += step;
            }
        }

        if delta.x != 0.0 || delta.y != 0.0 {
            for id in &self.selected {
                let transform = self.transforms.entry(id.clone()).or_default();
                transform.x += delta.x;
                transform.y += delta.y;
            }
        }
    }

    fn change_scale(&mut self, amount: f32) {
        for id in &self.selected {
            let transform = self.transforms.entry(id.clone()).or_default();
            transform.scale = (transform.scale + amount).clamp(0.10, 5.0);
        }
    }

    fn save(&mut self) {
        let saved = SavedLayout {
            items: self.transforms.clone(),
        };
        if let Ok(raw) = serde_json::to_string_pretty(&saved) {
            let path = layout_storage_path();
            let parent_ready = path
                .parent()
                .is_some_and(|directory| fs::create_dir_all(directory).is_ok());
            if parent_ready && fs::write(path, raw).is_ok() {
                self.saved_timer = 1.5;
            }
        }
    }

    pub fn draw_overlay(&self, items: &[LayoutItem]) {
        if !self.active {
            return;
        }

        for item in items {
            if self.is_selected(&item.id) {
                let rect = self.rect(&item.id, item.rect);
                draw_rectangle(
                    rect.x - 4.0,
                    rect.y - 4.0,
                    rect.w + 8.0,
                    rect.h + 8.0,
                    Color::new(0.05, 0.92, 1.0, 0.16),
                );
                draw_rectangle_lines(
                    rect.x - 5.0,
                    rect.y - 5.0,
                    rect.w + 10.0,
                    rect.h + 10.0,
                    2.5,
                    Color::new(0.08, 0.95, 1.0, 1.0),
                );
                let t = self.transform(&item.id);
                let caption = format!("{}  ({:.0},{:.0})  x{:.2}", item.label, t.x, t.y, t.scale);
                draw_text(&caption, rect.x, (rect.y - 9.0).max(18.0), 14.0, SKYBLUE);
            }
        }

        draw_rectangle(10.0, 10.0, 525.0, 112.0, Color::new(0.02, 0.02, 0.05, 0.90));
        draw_rectangle(10.0, 10.0, 4.0, 112.0, Color::new(0.08, 0.95, 1.0, 1.0));
        draw_text("LAYOUT EDITOR  |  F2 TO CLOSE", 24.0, 32.0, 20.0, SKYBLUE);
        draw_text(
            &format!("Selected: {}", self.selected_count()),
            24.0,
            56.0,
            16.0,
            WHITE,
        );
        draw_text(
            "Click: select  |  Ctrl+click: multi-select  |  Arrows: move",
            24.0,
            79.0,
            14.0,
            WHITE,
        );
        let scale_hint = "Ctrl+Up/Down: scale  |  Shift: 10px  |  Backspace: reset";
        draw_text(scale_hint, 24.0, 99.0, 13.0, LIGHTGRAY);
        draw_text(
            if self.saved_timer > 0.0 {
                "SAVED!"
            } else {
                "Ctrl+S: save layout"
            },
            24.0,
            116.0,
            13.0,
            if self.saved_timer > 0.0 { LIME } else { WHITE },
        );
    }
}

fn mouse_canvas_position() -> Option<Vec2> {
    let (x, y) = mouse_position();
    let position = vec2(x, y) / macroquad::window::screen_dpi_scale().max(0.01);
    let (vx, vy, vw, vh) = current_viewport();
    if vw <= 0
        || vh <= 0
        || position.x < vx as f32
        || position.y < vy as f32
        || position.x >= (vx + vw) as f32
        || position.y >= (vy + vh) as f32
    {
        return None;
    }
    Some(vec2(
        (position.x - vx as f32) * CANVAS_WIDTH / vw as f32,
        (position.y - vy as f32) * CANVAS_HEIGHT / vh as f32,
    ))
}

#[cfg(test)]
mod tests {
    use super::{LayoutEditor, LayoutTransform};
    use macroquad::prelude::Rect;
    use std::collections::HashMap;

    #[test]
    fn layout_scale_and_offsets_have_safe_defaults() {
        let transform = LayoutTransform::default();
        assert_eq!(transform.x, 0.0);
        assert_eq!(transform.y, 0.0);
        assert_eq!(transform.scale, 1.0);
    }

    #[test]
    fn transformed_hitbox_tracks_saved_position_and_scale() {
        let mut editor = LayoutEditor {
            active: true,
            selected: vec!["logo".to_string()],
            transforms: HashMap::from([(
                "logo".to_string(),
                LayoutTransform {
                    x: 20.0,
                    y: 30.0,
                    scale: 2.0,
                },
            )]),
            saved_timer: 0.0,
        };

        let rect = editor.rect("logo", Rect::new(10.0, 15.0, 100.0, 50.0));
        assert_eq!(rect.x, 30.0);
        assert_eq!(rect.y, 45.0);
        assert_eq!(rect.w, 200.0);
        assert_eq!(rect.h, 100.0);

        // The transformed bounds are also what the editor uses for hit-testing.
        assert!(rect.contains(macroquad::prelude::vec2(35.0, 50.0)));
        assert!(!rect.contains(macroquad::prelude::vec2(15.0, 20.0)));
    }

    #[test]
    fn scaling_applies_to_every_selected_object() {
        let mut editor = LayoutEditor {
            active: true,
            selected: vec!["logo".to_string(), "gf".to_string()],
            transforms: HashMap::new(),
            saved_timer: 0.0,
        };

        editor.change_scale(0.05);

        assert!((editor.scale("logo") - 1.05).abs() < 0.0001);
        assert!((editor.scale("gf") - 1.05).abs() < 0.0001);
    }
}
