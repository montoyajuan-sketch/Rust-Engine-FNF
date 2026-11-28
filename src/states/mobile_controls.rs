#![allow(non_snake_case)]

use crate::backend::mod_support;
use crate::canvas::{CANVAS_HEIGHT, CANVAS_WIDTH, current_viewport};
use crate::objects::note_atlas::NoteAtlas;
use crate::states::client_prefs::ClientPrefsData;
use crate::states::input::ControlInputFrame;
use macroquad::input::{TouchPhase, touches};
use macroquad::prelude::*;
use std::collections::{HashMap, HashSet};

const PAD_TEXTURE: &str = "assets/images/androidcontrols/virtualpad.png";
const TILE_W: f32 = 132.0;
const TILE_H: f32 = 127.0;
const MOUSE_ID: u64 = u64::MAX;

#[derive(Clone, Copy)]
struct Pointer {
    id: u64,
    position: Vec2,
    just_pressed: bool,
}

#[derive(Clone, Copy)]
struct Button {
    id: usize,
    rect: Rect,
    source: Rect,
    tint: Color,
}
impl Button {
    /// Canonical interaction rectangle: exactly the rendered sprite bounds.
    fn hitbox(&self) -> Rect {
        self.rect
    }
}

pub struct MobileControlsRuntime {
    texture: Option<Texture2D>,
    pause_texture: Option<Texture2D>,
    pause_atlas: NoteAtlas,
    pause_circle: Option<Texture2D>,
    previous_hits: HashMap<u64, Vec<usize>>,
    active_hits: HashSet<usize>,
    active_hitboxes: Vec<(Rect, Color)>,
}

impl MobileControlsRuntime {
    pub async fn load() -> Self {
        let texture = mod_support::load_texture(PAD_TEXTURE).await.ok();
        let pause_texture = mod_support::load_texture("assets/images/pauseButton.png")
            .await
            .ok();
        let pause_circle = mod_support::load_texture("assets/images/pauseCircle.png")
            .await
            .ok();
        for loaded in [
            texture.as_ref(),
            pause_texture.as_ref(),
            pause_circle.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            loaded.set_filter(FilterMode::Linear);
        }
        let pause_atlas = mod_support::read_asset_text("assets/images/pauseButton.xml")
            .map(|xml| NoteAtlas::from_xml(&xml))
            .unwrap_or_default();
        Self {
            texture,
            pause_texture,
            pause_atlas,
            pause_circle,
            previous_hits: HashMap::new(),
            active_hits: HashSet::new(),
            active_hitboxes: Vec::new(),
        }
    }

    pub fn sample(&mut self, prefs: &ClientPrefsData) -> ControlInputFrame {
        let mode = prefs.mobileControlsMode.min(5);
        let pointers = current_pointers();
        let mut hits_by_pointer: HashMap<u64, Vec<usize>> = HashMap::new();
        let mut frame = ControlInputFrame::default();
        self.active_hits.clear();
        self.active_hitboxes.clear();

        let pause_rect = pause_button_rect();
        for pointer in pointers.iter() {
            // The pause control is fixed and available in every mobile layout.
            // Give it priority over full-screen hitboxes so it cannot hit a note.
            if pause_rect.contains(pointer.position) {
                hits_by_pointer.entry(pointer.id).or_default().push(6);
                self.active_hits.insert(6);
                continue;
            }

            if mode == 4 {
                for (id, rect, tint) in hitbox_regions(prefs) {
                    if rect.contains(pointer.position) {
                        hits_by_pointer.entry(pointer.id).or_default().push(id);
                        self.active_hits.insert(id);
                        self.active_hitboxes.push((rect, tint));
                    }
                }
            } else if mode < 4 {
                for button in virtual_buttons(prefs).iter() {
                    if button.hitbox().contains(pointer.position) {
                        hits_by_pointer
                            .entry(pointer.id)
                            .or_default()
                            .push(button.id);
                        self.active_hits.insert(button.id);
                    }
                }
            }
        }

        for (pointer_id, hits) in hits_by_pointer.iter() {
            let previous = self.previous_hits.get(pointer_id);
            for id in hits.iter().copied() {
                let pressed = previous.is_none_or(|old| !old.contains(&id));
                self.active_hits.insert(id);
                match id {
                    0..=3 => {
                        frame.lane_held[id] = true;
                        frame.lane_pressed[id] |= pressed;
                    }
                    4 => {
                        frame.shift_held = true;
                        frame.shift_pressed |= pressed;
                    }
                    5 => {
                        frame.space_held = true;
                        frame.space_pressed |= pressed;
                    }
                    6 => frame.pause_pressed |= pressed,
                    _ => {}
                }
            }
        }
        self.previous_hits = hits_by_pointer;
        frame
    }

    /// Samples fixed Freeplay menu controls. These coordinates are independent
    /// from the six editable gameplay-button positions in ClientPrefs.
    pub fn sample_freeplay_menu(&mut self, previewing: bool) -> ControlInputFrame {
        self.sample_menu_controls(true, previewing)
    }
    /// Samples generic menu controls: arrows, A = accept, B = back.
    pub fn sample_standard_menu(&mut self) -> ControlInputFrame {
        self.sample_menu_controls(false, false)
    }

    /// Results accepts a tap/click anywhere inside the application window.
    pub fn sample_results_menu(&mut self) -> ControlInputFrame {
        let mut frame = ControlInputFrame::default();
        self.active_hits.clear();
        self.active_hitboxes.clear();
        frame.menu_action_a_pressed = is_mouse_button_pressed(MouseButton::Left)
            || touches()
                .iter()
                .any(|touch| touch.phase == TouchPhase::Started);
        self.previous_hits.clear();
        frame
    }
    fn sample_menu_controls(&mut self, freeplay: bool, previewing: bool) -> ControlInputFrame {
        let pointers = current_pointers();
        let regions = menu_control_regions(freeplay, previewing);
        let mut hits_by_pointer: HashMap<u64, Vec<usize>> = HashMap::new();
        let mut frame = ControlInputFrame::default();
        self.active_hits.clear();
        self.active_hitboxes.clear();
        for pointer in &pointers {
            for (id, rect) in &regions {
                if rect.contains(pointer.position) {
                    hits_by_pointer.entry(pointer.id).or_default().push(*id);
                }
            }
        }
        for (pointer_id, hits) in &hits_by_pointer {
            let previous = self.previous_hits.get(pointer_id);
            for id in hits.iter().copied() {
                let pressed = previous.is_none_or(|old| !old.contains(&id));
                self.active_hits.insert(id);
                match id {
                    20 => {
                        frame.lane_held[2] = true;
                        frame.lane_pressed[2] |= pressed;
                    }
                    21 => {
                        frame.lane_held[1] = true;
                        frame.lane_pressed[1] |= pressed;
                    }
                    22 => {
                        frame.lane_held[0] = true;
                        frame.lane_pressed[0] |= pressed;
                    }
                    23 => {
                        frame.lane_held[3] = true;
                        frame.lane_pressed[3] |= pressed;
                    }
                    30 if freeplay => frame.menu_action_a_pressed |= pressed,
                    31 if freeplay => frame.menu_action_b_pressed |= pressed,
                    32 if freeplay => frame.menu_action_c_pressed |= pressed,
                    33 if freeplay => frame.menu_action_d_pressed |= pressed,
                    30 => {
                        frame.space_held = true;
                        frame.space_pressed |= pressed;
                    }
                    31 => {
                        frame.shift_held = true;
                        frame.shift_pressed |= pressed;
                    }
                    _ => {}
                }
            }
        }
        self.previous_hits = hits_by_pointer;
        frame
    }
    pub fn draw_freeplay_menu(&self, prefs: &ClientPrefsData, previewing: bool) {
        #[cfg(not(target_os = "android"))]
        if !cfg!(debug_assertions) && !prefs.mobileControlsPreview {
            return;
        }
        if let Some(texture) = self.texture.as_ref() {
            draw_menu_pad(
                texture,
                &self.active_hits,
                true,
                previewing,
                prefs.VirtualPadAlpha,
            );
        }
    }
    pub fn draw_standard_menu(&self, prefs: &ClientPrefsData) {
        #[cfg(not(target_os = "android"))]
        if !prefs.mobileControlsPreview {
            return;
        }
        if let Some(texture) = self.texture.as_ref() {
            draw_menu_pad(
                texture,
                &self.active_hits,
                false,
                false,
                prefs.VirtualPadAlpha,
            );
        }
    }

    pub fn draw(&self, prefs: &ClientPrefsData) {
        // Android always shows its controls. Desktop gets a preview switch so
        // the exact same pad can be checked before producing the mobile build.
        #[cfg(not(target_os = "android"))]
        if !prefs.mobileControlsPreview {
            return;
        }

        match prefs.mobileControlsMode.min(5) {
            0..=3 => {
                if let Some(texture) = self.texture.as_ref() {
                    draw_pad(texture, prefs, &self.active_hits, None);
                }
            }
            4 => {
                for (rect, tint) in self.active_hitboxes.iter().copied() {
                    let alpha = prefs.hitboxalpha.clamp(0.0, 1.0);
                    draw_rectangle(
                        rect.x,
                        rect.y,
                        rect.w,
                        rect.h,
                        Color::new(tint.r, tint.g, tint.b, alpha),
                    );
                    draw_rectangle_lines(
                        rect.x,
                        rect.y,
                        rect.w,
                        rect.h,
                        2.0,
                        Color::new(1.0, 1.0, 1.0, alpha * 0.65),
                    );
                }
            }
            _ => {}
        }

        // Original Psych pause button and its faint circular backdrop.
        draw_pause_button(
            self.pause_texture.as_ref(),
            &self.pause_atlas,
            self.pause_circle.as_ref(),
            &self.active_hits,
        );
    }
}

pub struct MobileControlsEditor {
    texture: Option<Texture2D>,
    background: Option<Texture2D>,
    font: Option<Font>,
    dragging: Option<(u64, usize)>,
}

impl MobileControlsEditor {
    pub async fn load() -> Self {
        let texture = mod_support::load_texture(PAD_TEXTURE).await.ok();
        let background = mod_support::load_texture("assets/images/menuDesat.png")
            .await
            .ok();
        let font = mod_support::load_ttf_font("assets/fonts/vcr.ttf")
            .await
            .ok();
        if let Some(texture) = texture.as_ref() {
            texture.set_filter(FilterMode::Linear);
        }
        if let Some(background) = background.as_ref() {
            background.set_filter(FilterMode::Linear);
        }
        Self {
            texture,
            background,
            font,
            dragging: None,
        }
    }

    /// Returns true when the editor should close and save.
    pub fn update(&mut self, prefs: &mut ClientPrefsData) -> bool {
        if is_key_pressed(KeyCode::Escape) || is_key_pressed(KeyCode::Backspace) {
            self.dragging = None;
            return true;
        }

        prefs.mobileControlsMode = 2;
        let pointers = current_pointers();
        if let Some((pointer_id, button_index)) = self.dragging {
            if let Some(pointer) = pointers.iter().find(|pointer| pointer.id == pointer_id) {
                let point = pointer.position - vec2(TILE_W * 0.5, TILE_H * 0.5);
                prefs.mobileCustomButtons[button_index] = [
                    point.x.clamp(-TILE_W * 0.75, CANVAS_WIDTH - TILE_W * 0.25),
                    point.y.clamp(-TILE_H * 0.75, CANVAS_HEIGHT - TILE_H * 0.25),
                ];
            } else {
                self.dragging = None;
            }
        } else {
            for pointer in pointers.iter().filter(|pointer| pointer.just_pressed) {
                if let Some(index) = custom_button_rects(prefs)
                    .iter()
                    .position(|rect| rect.contains(pointer.position))
                {
                    self.dragging = Some((pointer.id, index));
                    break;
                }
            }
        }
        false
    }

    pub fn draw(&self, prefs: &ClientPrefsData) {
        clear_background(Color::from_rgba(30, 15, 42, 255));
        if let Some(background) = self.background.as_ref() {
            draw_texture_ex(
                background,
                0.0,
                0.0,
                Color::from_rgba(234, 113, 253, 255),
                DrawTextureParams {
                    dest_size: Some(vec2(CANVAS_WIDTH, CANVAS_HEIGHT)),
                    ..Default::default()
                },
            );
        }
        draw_text_ex(
            "ANDROID CONTROLS",
            54.0,
            58.0,
            TextParams {
                font: self.font.as_ref(),
                font_size: 34,
                color: WHITE,
                ..Default::default()
            },
        );
        draw_text_ex(
            "DRAG THE ARROWS AND THE SPACE / SHIFT BUTTONS",
            54.0,
            92.0,
            TextParams {
                font: self.font.as_ref(),
                font_size: 18,
                color: WHITE,
                ..Default::default()
            },
        );
        if let Some(texture) = self.texture.as_ref() {
            draw_pad(
                texture,
                prefs,
                &HashSet::new(),
                Some(prefs.mobileCustomButtons),
            );
        }
        let labels = ["LEFT", "DOWN", "UP", "RIGHT", "SHIFT", "SPACE"];
        for (index, label) in labels.iter().enumerate() {
            let position = prefs.mobileCustomButtons[index];
            draw_text(
                &format!("{label}: X {:.0}  Y {:.0}", position[0], position[1]),
                18.0,
                CANVAS_HEIGHT - 154.0 + index as f32 * 20.0,
                16.0,
                WHITE,
            );
        }
        draw_rectangle(
            0.0,
            CANVAS_HEIGHT - 28.0,
            CANVAS_WIDTH,
            28.0,
            Color::new(0.0, 0.0, 0.0, 0.68),
        );
        draw_text_ex(
            "DRAG: MOVE BUTTON    ESC / BACKSPACE: SAVE AND RETURN",
            250.0,
            CANVAS_HEIGHT - 8.0,
            TextParams {
                font: self.font.as_ref(),
                font_size: 16,
                color: WHITE,
                ..Default::default()
            },
        );
    }
}

fn current_pointers() -> Vec<Pointer> {
    let mut result = Vec::new();
    let dpi = macroquad::window::screen_dpi_scale().max(0.01);
    for touch in touches() {
        if matches!(touch.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            continue;
        }
        if let Some(position) = screen_to_canvas(touch.position / dpi) {
            result.push(Pointer {
                id: touch.id,
                position,
                just_pressed: touch.phase == TouchPhase::Started,
            });
        }
    }
    #[cfg(not(target_os = "android"))]
    if result.is_empty() && is_mouse_button_down(MouseButton::Left) {
        let (x, y) = mouse_position();
        if let Some(position) = screen_to_canvas(vec2(x, y)) {
            result.push(Pointer {
                id: MOUSE_ID,
                position,
                just_pressed: is_mouse_button_pressed(MouseButton::Left),
            });
        }
    }
    result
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

fn lane_tint(lane: usize) -> Color {
    match lane {
        0 => Color::new(1.0, 0.0, 1.0, 1.0),
        1 => Color::new(0.0, 1.0, 1.0, 1.0),
        2 => Color::new(0.0, 1.0, 0.0, 1.0),
        _ => Color::new(1.0, 0.0, 0.0, 1.0),
    }
}

fn lane_source(lane: usize) -> (f32, f32) {
    (lane as f32 * 396.0, 0.0)
}

fn virtual_buttons(prefs: &ClientPrefsData) -> Vec<Button> {
    let mut positions: Vec<(usize, f32, f32)> = Vec::new();
    match prefs.mobileControlsMode.min(5) {
        0 => {
            // RIGHT_FULL
            positions.extend([
                (
                    2,
                    CANVAS_WIDTH - 86.0 * 3.0,
                    CANVAS_HEIGHT - 66.0 - 116.0 * 3.0,
                ),
                (
                    0,
                    CANVAS_WIDTH - 128.0 * 3.0,
                    CANVAS_HEIGHT - 66.0 - 81.0 * 3.0,
                ),
                (
                    3,
                    CANVAS_WIDTH - 44.0 * 3.0,
                    CANVAS_HEIGHT - 66.0 - 81.0 * 3.0,
                ),
                (
                    1,
                    CANVAS_WIDTH - 86.0 * 3.0,
                    CANVAS_HEIGHT - 66.0 - 45.0 * 3.0,
                ),
            ]);
        }
        1 => {
            // FULL
            positions.extend([
                (2, 35.0 * 3.0, CANVAS_HEIGHT - 116.0 * 3.0),
                (0, 0.0, CANVAS_HEIGHT - 81.0 * 3.0),
                (3, 69.0 * 3.0, CANVAS_HEIGHT - 81.0 * 3.0),
                (1, 35.0 * 3.0, CANVAS_HEIGHT - 45.0 * 3.0),
            ]);
        }
        2 => {
            // CUSTOM
            for (lane, point) in prefs.mobileCustomButtons.iter().take(4).enumerate() {
                positions.push((lane, point[0], point[1]));
            }
        }
        3 => {
            // DUO
            positions.extend([
                (2, 42.0 * 3.0, CANVAS_HEIGHT - 66.0 - 116.0 * 3.0),
                (0, 0.0, CANVAS_HEIGHT - 66.0 - 81.0 * 3.0),
                (3, 82.0 * 3.0, CANVAS_HEIGHT - 66.0 - 81.0 * 3.0),
                (1, 42.0 * 3.0, CANVAS_HEIGHT - 66.0 - 45.0 * 3.0),
                (
                    2,
                    CANVAS_WIDTH - 86.0 * 3.0,
                    CANVAS_HEIGHT - 66.0 - 116.0 * 3.0,
                ),
                (
                    0,
                    CANVAS_WIDTH - 128.0 * 3.0,
                    CANVAS_HEIGHT - 66.0 - 81.0 * 3.0,
                ),
                (
                    3,
                    CANVAS_WIDTH - 44.0 * 3.0,
                    CANVAS_HEIGHT - 66.0 - 81.0 * 3.0,
                ),
                (
                    1,
                    CANVAS_WIDTH - 86.0 * 3.0,
                    CANVAS_HEIGHT - 66.0 - 45.0 * 3.0,
                ),
            ]);
        }
        _ => {}
    }
    let mut result = Vec::new();
    for (lane, x, y) in positions {
        let (sx, sy) = lane_source(lane);
        result.push(Button {
            id: lane,
            rect: Rect::new(x, y, TILE_W, TILE_H),
            source: Rect::new(sx, sy, TILE_W, TILE_H),
            tint: lane_tint(lane),
        });
    }

    let (shift_x, shift_y, space_x, space_y) = if prefs.mobileControlsMode == 2 {
        let shift = prefs.mobileCustomButtons[4];
        let space = prefs.mobileCustomButtons[5];
        (shift[0], shift[1], space[0], space[1])
    } else {
        (
            CANVAS_WIDTH * 0.5 - TILE_W,
            CANVAS_HEIGHT * 0.5 - TILE_H * 0.5,
            CANVAS_WIDTH * 0.5,
            CANVAS_HEIGHT * 0.5 - TILE_H * 0.5,
        )
    };
    result.push(Button {
        id: 4,
        rect: Rect::new(shift_x, shift_y, TILE_W, TILE_H),
        source: Rect::new(396.0, 254.0, TILE_W, TILE_H),
        tint: Color::new(1.0, 0.0, 0.0, 1.0),
    });
    result.push(Button {
        id: 5,
        rect: Rect::new(space_x, space_y, TILE_W, TILE_H),
        source: Rect::new(792.0, 254.0, TILE_W, TILE_H),
        tint: Color::new(1.0, 1.0, 0.0, 1.0),
    });
    result
}

fn hitbox_regions(prefs: &ClientPrefsData) -> Vec<(usize, Rect, Color)> {
    let mut regions = Vec::new();
    let space = prefs.spaceExtend;
    let shift = prefs.shiftExtend;
    if !space && !shift {
        for lane in 0..4 {
            regions.push((
                lane,
                Rect::new(
                    lane as f32 * CANVAS_WIDTH / 4.0,
                    0.0,
                    CANVAS_WIDTH / 4.0,
                    CANVAS_HEIGHT,
                ),
                lane_tint(lane),
            ));
        }
        return regions;
    }
    let add_directions = |regions: &mut Vec<(usize, Rect, Color)>, y: f32, h: f32| {
        for lane in 0..4 {
            regions.push((
                lane,
                Rect::new(lane as f32 * CANVAS_WIDTH / 4.0, y, CANVAS_WIDTH / 4.0, h),
                lane_tint(lane),
            ));
        }
    };
    match prefs.hitboxLocation.as_str() {
        "Top" => {
            add_directions(&mut regions, CANVAS_HEIGHT * 0.2, CANVAS_HEIGHT * 0.8);
            add_extend_zones(&mut regions, 0.0, CANVAS_HEIGHT * 0.2, space, shift);
        }
        "Middle" => {
            regions.extend([
                (
                    0,
                    Rect::new(0.0, 0.0, CANVAS_WIDTH * 0.2, CANVAS_HEIGHT),
                    lane_tint(0),
                ),
                (
                    1,
                    Rect::new(CANVAS_WIDTH * 0.2, 0.0, CANVAS_WIDTH * 0.2, CANVAS_HEIGHT),
                    lane_tint(1),
                ),
                (
                    2,
                    Rect::new(CANVAS_WIDTH * 0.6, 0.0, CANVAS_WIDTH * 0.2, CANVAS_HEIGHT),
                    lane_tint(2),
                ),
                (
                    3,
                    Rect::new(CANVAS_WIDTH * 0.8, 0.0, CANVAS_WIDTH * 0.2, CANVAS_HEIGHT),
                    lane_tint(3),
                ),
            ]);
            let middle = Rect::new(CANVAS_WIDTH * 0.4, 0.0, CANVAS_WIDTH * 0.2, CANVAS_HEIGHT);
            if space && shift {
                regions.push((
                    4,
                    Rect::new(middle.x, middle.y, middle.w, middle.h * 0.5),
                    Color::new(1.0, 0.0, 0.0, 1.0),
                ));
                regions.push((
                    5,
                    Rect::new(middle.x, middle.h * 0.5, middle.w, middle.h * 0.5),
                    Color::new(1.0, 1.0, 0.0, 1.0),
                ));
            } else if shift {
                regions.push((4, middle, Color::new(1.0, 0.0, 0.0, 1.0)));
            } else if space {
                regions.push((5, middle, Color::new(1.0, 1.0, 0.0, 1.0)));
            }
        }
        _ => {
            add_directions(&mut regions, 0.0, CANVAS_HEIGHT * 0.8);
            add_extend_zones(
                &mut regions,
                CANVAS_HEIGHT * 0.8,
                CANVAS_HEIGHT * 0.2,
                space,
                shift,
            );
        }
    }
    regions
}

fn add_extend_zones(
    regions: &mut Vec<(usize, Rect, Color)>,
    y: f32,
    h: f32,
    space: bool,
    shift: bool,
) {
    if space && shift {
        regions.push((
            4,
            Rect::new(0.0, y, CANVAS_WIDTH * 0.5, h),
            Color::new(1.0, 0.0, 0.0, 1.0),
        ));
        regions.push((
            5,
            Rect::new(CANVAS_WIDTH * 0.5, y, CANVAS_WIDTH * 0.5, h),
            Color::new(1.0, 1.0, 0.0, 1.0),
        ));
    } else if shift {
        regions.push((
            4,
            Rect::new(0.0, y, CANVAS_WIDTH, h),
            Color::new(1.0, 0.0, 0.0, 1.0),
        ));
    } else if space {
        regions.push((
            5,
            Rect::new(0.0, y, CANVAS_WIDTH, h),
            Color::new(1.0, 1.0, 0.0, 1.0),
        ));
    }
}

fn menu_control_layout(freeplay: bool, previewing: bool) -> Vec<(usize, Rect, Rect, Color)> {
    let nav_w = 108.0;
    let nav_h = 104.0;
    let action_w = 112.0;
    let action_h = 108.0;
    // virtualpad.png uses three frames per key. Colors match FlxVirtualPad.hx.
    let mut buttons = vec![
        (
            20,
            Rect::new(1058.0, 422.0, nav_w, nav_h),
            Rect::new(792.0, 0.0, TILE_W, TILE_H),
            lane_tint(2),
        ), // UP: green
        (
            21,
            Rect::new(1058.0, 532.0, nav_w, nav_h),
            Rect::new(396.0, 0.0, TILE_W, TILE_H),
            lane_tint(1),
        ), // DOWN: cyan
        (
            22,
            Rect::new(948.0, 532.0, nav_w, nav_h),
            Rect::new(0.0, 0.0, TILE_W, TILE_H),
            lane_tint(0),
        ), // LEFT: magenta
        (
            23,
            Rect::new(1168.0, 532.0, nav_w, nav_h),
            Rect::new(1188.0, 0.0, TILE_W, TILE_H),
            lane_tint(3),
        ), // RIGHT: red
    ];
    if freeplay && previewing {
        buttons.retain(|(id, _, _, _)| *id == 22 || *id == 23);
    }
    let actions: &[(usize, f32, f32, f32, Color)] = if freeplay && previewing {
        &[
            (
                31,
                36.0,
                215.0,
                396.0,
                Color::new(1.0, 203.0 / 255.0, 0.0, 1.0),
            ), // B: exit Freeplay
            (
                32,
                36.0,
                362.0,
                792.0,
                Color::new(68.0 / 255.0, 1.0, 0.0, 1.0),
            ), // C: pause/resume preview
            (
                33,
                36.0,
                509.0,
                1188.0,
                Color::new(0.0, 120.0 / 255.0, 1.0, 1.0),
            ), // D: gameplay changers
        ]
    } else if freeplay {
        &[
            (30, 36.0, 68.0, 0.0, Color::new(1.0, 0.0, 0.0, 1.0)), // A: play song
            (
                31,
                36.0,
                215.0,
                396.0,
                Color::new(1.0, 203.0 / 255.0, 0.0, 1.0),
            ), // B: exit Freeplay
            (
                32,
                36.0,
                362.0,
                792.0,
                Color::new(68.0 / 255.0, 1.0, 0.0, 1.0),
            ), // C: preview
            (
                33,
                36.0,
                509.0,
                1188.0,
                Color::new(0.0, 120.0 / 255.0, 1.0, 1.0),
            ), // D: gameplay changers
        ]
    } else {
        &[
            (30, 36.0, 490.0, 0.0, Color::new(1.0, 0.0, 0.0, 1.0)), // A: select
            (
                31,
                36.0,
                590.0,
                396.0,
                Color::new(1.0, 203.0 / 255.0, 0.0, 1.0),
            ), // B: back
        ]
    };
    for (id, x, y, source_x, tint) in actions {
        buttons.push((
            *id,
            Rect::new(*x, *y, action_w, action_h),
            Rect::new(*source_x, 127.0, TILE_W, TILE_H),
            *tint,
        ));
    }
    buttons
}
fn menu_control_regions(freeplay: bool, previewing: bool) -> Vec<(usize, Rect)> {
    menu_control_layout(freeplay, previewing)
        .into_iter()
        .map(|(id, rect, _, _)| (id, rect))
        .collect()
}
const PAUSE_BUTTON_SCALE: f32 = 0.8;
const PAUSE_CIRCLE_SCALE_X: f32 = 0.84;
const PAUSE_CIRCLE_SCALE_Y: f32 = 0.8;
const PAUSE_CIRCLE_ALPHA: f32 = 0.1;

fn pause_button_rect() -> Rect {
    Rect::new(
        CANVAS_WIDTH - 123.0 * PAUSE_BUTTON_SCALE - 35.0,
        35.0,
        123.0 * PAUSE_BUTTON_SCALE,
        113.0 * PAUSE_BUTTON_SCALE,
    )
}

fn draw_pause_button(
    texture: Option<&Texture2D>,
    atlas: &NoteAtlas,
    circle: Option<&Texture2D>,
    active: &HashSet<usize>,
) {
    let rect = pause_button_rect();

    // The translucent circle sits behind the button, centered on its full
    // untrimmed frame exactly like Psych's mobile pause control.
    if let Some(circle) = circle {
        let width = circle.width() * PAUSE_CIRCLE_SCALE_X;
        let height = circle.height() * PAUSE_CIRCLE_SCALE_Y;
        draw_texture_ex(
            circle,
            rect.x + (rect.w - width) * 0.5,
            rect.y + (rect.h - height) * 0.5,
            Color::new(1.0, 1.0, 1.0, PAUSE_CIRCLE_ALPHA),
            DrawTextureParams {
                dest_size: Some(vec2(width, height)),
                ..Default::default()
            },
        );
    }

    let Some(texture) = texture else {
        return;
    };
    let frame_index = if active.contains(&6) { 5 } else { 0 };
    let Some(frame) = atlas.frame("pause", frame_index) else {
        return;
    };
    draw_texture_ex(
        texture,
        rect.x - frame.frame_x * PAUSE_BUTTON_SCALE,
        rect.y - frame.frame_y * PAUSE_BUTTON_SCALE,
        WHITE,
        DrawTextureParams {
            dest_size: Some(vec2(
                frame.source.w * PAUSE_BUTTON_SCALE,
                frame.source.h * PAUSE_BUTTON_SCALE,
            )),
            source: Some(frame.source),
            ..Default::default()
        },
    );
}
fn draw_menu_pad(
    texture: &Texture2D,
    active: &HashSet<usize>,
    freeplay: bool,
    previewing: bool,
    alpha: f32,
) {
    for (id, rect, mut source, tint) in menu_control_layout(freeplay, previewing) {
        // Match the same pressed frame, lane/action tint, and opacity as gameplay.
        if active.contains(&id) {
            source.x += TILE_W * 2.0;
        }
        let tint = Color::new(tint.r, tint.g, tint.b, alpha.clamp(0.1, 1.0));
        draw_texture_ex(
            texture,
            rect.x,
            rect.y,
            tint,
            DrawTextureParams {
                dest_size: Some(vec2(rect.w, rect.h)),
                source: Some(source),
                ..Default::default()
            },
        );
    }
    let labels: &[(f32, f32, &str)] = if freeplay && previewing {
        &[
            (166.0, 284.0, "EXIT FREEPLAY"),
            (166.0, 431.0, "PAUSE / RESUME"),
            (166.0, 578.0, "GAMEPLAY CHANGERS"),
        ]
    } else if freeplay {
        &[
            (166.0, 137.0, "PLAY SONG"),
            (166.0, 284.0, "EXIT FREEPLAY"),
            (166.0, 431.0, "PREVIEW"),
            (166.0, 578.0, "GAMEPLAY CHANGERS"),
        ]
    } else {
        &[(166.0, 559.0, "SELECT"), (166.0, 659.0, "BACK")]
    };
    for (x, y, label) in labels {
        let size = if *label == "GAMEPLAY CHANGERS" {
            18.0
        } else {
            20.0
        };
        draw_text(label, *x, *y, size, WHITE);
    }
}
fn custom_button_rects(prefs: &ClientPrefsData) -> Vec<Rect> {
    let mut layout = prefs.clone();
    layout.mobileControlsMode = 2;
    virtual_buttons(&layout)
        .into_iter()
        .map(|button| button.hitbox())
        .collect()
}

fn draw_pad(
    texture: &Texture2D,
    prefs: &ClientPrefsData,
    active: &HashSet<usize>,
    custom: Option<[[f32; 2]; 6]>,
) {
    let mut layout = prefs.clone();
    if let Some(positions) = custom {
        layout.mobileControlsMode = 2;
        layout.mobileCustomButtons = positions;
    }
    for button in virtual_buttons(&layout) {
        let state_x = if active.contains(&button.id) {
            TILE_W * 2.0
        } else {
            0.0
        };
        let mut source = button.source;
        source.x += state_x;
        let alpha = prefs.VirtualPadAlpha.clamp(0.1, 1.0);
        draw_texture_ex(
            texture,
            button.rect.x,
            button.rect.y,
            Color::new(button.tint.r, button.tint.g, button.tint.b, alpha),
            DrawTextureParams {
                dest_size: Some(vec2(TILE_W, TILE_H)),
                source: Some(source),
                ..Default::default()
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn psych_mobile_defaults_match_the_android_source() {
        let prefs = ClientPrefsData::default();
        assert_eq!(prefs.mobileControlsMode, 0);
        assert!(prefs.spaceExtend && prefs.shiftExtend);
        assert_eq!(prefs.hitboxLocation, "Bottom");
        assert_eq!(prefs.hitboxalpha, 0.2);
        assert_eq!(prefs.VirtualPadAlpha, 0.75);
    }

    #[test]
    fn duo_layout_creates_eight_note_buttons_and_two_extend_buttons() {
        let mut prefs = ClientPrefsData::default();
        prefs.mobileControlsMode = 3;
        let buttons = virtual_buttons(&prefs);
        assert_eq!(buttons.len(), 10);
        assert_eq!(buttons.iter().filter(|button| button.id == 0).count(), 2);
    }

    #[test]
    fn moved_custom_button_moves_its_touch_hitbox_with_the_sprite() {
        let mut prefs = ClientPrefsData::default();
        prefs.mobileControlsMode = 2;
        prefs.mobileCustomButtons[0] = [321.0, 222.0];
        let sprite = virtual_buttons(&prefs)
            .into_iter()
            .find(|button| button.id == 0)
            .unwrap();
        let hitboxes = custom_button_rects(&prefs);
        assert_eq!(sprite.rect, Rect::new(321.0, 222.0, TILE_W, TILE_H));
        assert_eq!(hitboxes[0], sprite.hitbox());
        assert!(hitboxes[0].contains(vec2(330.0, 230.0)));
        assert!(!hitboxes[0].contains(vec2(200.0, 200.0)));
    }
    #[test]
    fn hitbox_without_extensions_matches_four_full_height_columns() {
        let mut prefs = ClientPrefsData::default();
        prefs.spaceExtend = false;
        prefs.shiftExtend = false;
        let regions = hitbox_regions(&prefs);
        assert_eq!(regions.len(), 4);
        assert!(regions.iter().all(|(_, rect, _)| rect.h == CANVAS_HEIGHT));
    }

    #[test]
    fn middle_hitbox_reserves_a_center_column_for_space_and_shift() {
        let mut prefs = ClientPrefsData::default();
        prefs.mobileControlsMode = 4;
        prefs.hitboxLocation = "Middle".into();
        let regions = hitbox_regions(&prefs);
        assert!(
            regions
                .iter()
                .any(|(id, rect, _)| *id == 4 && rect.h == CANVAS_HEIGHT * 0.5)
        );
        assert!(
            regions
                .iter()
                .any(|(id, rect, _)| *id == 5 && rect.h == CANVAS_HEIGHT * 0.5)
        );
    }
    #[test]
    fn freeplay_menu_actions_are_fixed_and_separate_from_gameplay_layout() {
        let regions = menu_control_regions(true, false);
        assert_eq!(regions.len(), 8);
        assert_eq!(
            regions.iter().find(|(id, _)| *id == 30).unwrap().1,
            Rect::new(36.0, 68.0, 112.0, 108.0)
        );
        assert_eq!(
            regions.iter().find(|(id, _)| *id == 33).unwrap().1,
            Rect::new(36.0, 509.0, 112.0, 108.0)
        );
        for id in 20..=23 {
            assert!(regions.iter().any(|(region_id, _)| *region_id == id));
        }
    }
    #[test]
    fn preview_menu_exposes_seek_exit_pause_and_gameplay_changers() {
        let regions = menu_control_regions(true, true);
        let mut ids = regions.iter().map(|(id, _)| *id).collect::<Vec<_>>();
        ids.sort_unstable();
        assert_eq!(ids, [22, 23, 31, 32, 33]);
    }

    #[test]
    fn menu_buttons_use_the_actual_virtualpad_letter_and_arrow_sprites() {
        let layout = menu_control_layout(true, false);
        let source_for = |id| {
            layout
                .iter()
                .find(|(button_id, _, _, _)| *button_id == id)
                .unwrap()
                .2
        };

        assert_eq!(source_for(30), Rect::new(0.0, 127.0, TILE_W, TILE_H)); // A
        assert_eq!(source_for(31), Rect::new(396.0, 127.0, TILE_W, TILE_H)); // B
        assert_eq!(source_for(32), Rect::new(792.0, 127.0, TILE_W, TILE_H)); // C
        assert_eq!(source_for(33), Rect::new(1188.0, 127.0, TILE_W, TILE_H)); // D
        assert_eq!(source_for(20), Rect::new(792.0, 0.0, TILE_W, TILE_H)); // UP
        assert_eq!(source_for(21), Rect::new(396.0, 0.0, TILE_W, TILE_H)); // DOWN
        assert_eq!(source_for(22), Rect::new(0.0, 0.0, TILE_W, TILE_H)); // LEFT
        assert_eq!(source_for(23), Rect::new(1188.0, 0.0, TILE_W, TILE_H)); // RIGHT

        let tint_for = |id| {
            layout
                .iter()
                .find(|(button_id, _, _, _)| *button_id == id)
                .unwrap()
                .3
        };
        assert_eq!(tint_for(20), Color::new(0.0, 1.0, 0.0, 1.0)); // UP green
        assert_eq!(tint_for(21), Color::new(0.0, 1.0, 1.0, 1.0)); // DOWN cyan
        assert_eq!(tint_for(22), Color::new(1.0, 0.0, 1.0, 1.0)); // LEFT magenta
        assert_eq!(tint_for(23), Color::new(1.0, 0.0, 0.0, 1.0)); // RIGHT red
        assert_eq!(tint_for(30), Color::new(1.0, 0.0, 0.0, 1.0)); // A red
        assert_eq!(tint_for(31), Color::new(1.0, 203.0 / 255.0, 0.0, 1.0)); // B yellow
        assert_eq!(tint_for(32), Color::new(68.0 / 255.0, 1.0, 0.0, 1.0)); // C green
        assert_eq!(tint_for(33), Color::new(0.0, 120.0 / 255.0, 1.0, 1.0)); // D blue
    }

    #[test]
    fn pause_button_uses_the_original_sparrow_atlas_and_circle_asset() {
        let xml = std::fs::read_to_string("assets/images/pauseButton.xml")
            .expect("original pause button atlas should be deployed");
        let atlas = NoteAtlas::from_xml(&xml);
        assert_eq!(atlas.frames_by_prefix("pause").len(), 33);
        assert!(atlas.frame("pause", 0).is_some());
        assert!(atlas.frame("pause", 5).is_some());
        assert!(std::path::Path::new("assets/images/pauseButton.png").is_file());
        assert!(std::path::Path::new("assets/images/pauseCircle.png").is_file());
        assert_eq!(PAUSE_CIRCLE_ALPHA, 0.1);
    }

    #[test]
    fn gameplay_pause_button_is_fixed_and_inside_the_canvas() {
        let rect = pause_button_rect();
        assert_eq!(
            rect,
            Rect::new(
                CANVAS_WIDTH - 123.0 * 0.8 - 35.0,
                35.0,
                123.0 * 0.8,
                113.0 * 0.8,
            )
        );
        assert!(rect.x >= 0.0 && rect.y >= 0.0);
        assert!(rect.x + rect.w <= CANVAS_WIDTH);
        assert!(rect.y + rect.h <= CANVAS_HEIGHT);
    }

    #[test]
    fn other_menus_only_have_fixed_accept_back_and_direction_controls() {
        let regions = menu_control_regions(false, false);
        assert_eq!(regions.len(), 6);
        assert!(regions.iter().any(|(id, _)| *id == 30));
        assert!(regions.iter().any(|(id, _)| *id == 31));
        assert!(!regions.iter().any(|(id, _)| *id >= 32));
    }
}
