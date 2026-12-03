use crate::states::client_prefs::ClientPrefsData;
use macroquad::prelude::*;
use std::collections::HashMap;

const GAMEPAD_BUTTONS: &[(&str, u32)] = &[
    ("DPAD_UP", 1 << 0),
    ("DPAD_DOWN", 1 << 1),
    ("DPAD_LEFT", 1 << 2),
    ("DPAD_RIGHT", 1 << 3),
    ("START", 1 << 4),
    ("BACK", 1 << 5),
    ("LEFT_STICK_CLICK", 1 << 6),
    ("RIGHT_STICK_CLICK", 1 << 7),
    ("LEFT_SHOULDER", 1 << 8),
    ("RIGHT_SHOULDER", 1 << 9),
    ("A", 1 << 10),
    ("B", 1 << 11),
    ("X", 1 << 12),
    ("Y", 1 << 13),
    ("LEFT_TRIGGER", 1 << 14),
    ("RIGHT_TRIGGER", 1 << 15),
    ("LEFT_STICK_DIGITAL_UP", 1 << 16),
    ("LEFT_STICK_DIGITAL_DOWN", 1 << 17),
    ("LEFT_STICK_DIGITAL_LEFT", 1 << 18),
    ("LEFT_STICK_DIGITAL_RIGHT", 1 << 19),
    ("RIGHT_STICK_DIGITAL_UP", 1 << 20),
    ("RIGHT_STICK_DIGITAL_DOWN", 1 << 21),
    ("RIGHT_STICK_DIGITAL_LEFT", 1 << 22),
    ("RIGHT_STICK_DIGITAL_RIGHT", 1 << 23),
];

const XINPUT_DPAD_UP: u16 = 0x0001;
const XINPUT_DPAD_DOWN: u16 = 0x0002;
const XINPUT_DPAD_LEFT: u16 = 0x0004;
const XINPUT_DPAD_RIGHT: u16 = 0x0008;
const XINPUT_START: u16 = 0x0010;
const XINPUT_BACK: u16 = 0x0020;
const XINPUT_LEFT_THUMB: u16 = 0x0040;
const XINPUT_RIGHT_THUMB: u16 = 0x0080;
const XINPUT_LEFT_SHOULDER: u16 = 0x0100;
const XINPUT_RIGHT_SHOULDER: u16 = 0x0200;
const XINPUT_A: u16 = 0x1000;
const XINPUT_B: u16 = 0x2000;
const XINPUT_X: u16 = 0x4000;
const XINPUT_Y: u16 = 0x8000;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct XInputGamepad {
    buttons: u16,
    left_trigger: u8,
    right_trigger: u8,
    thumb_lx: i16,
    thumb_ly: i16,
    thumb_rx: i16,
    thumb_ry: i16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct XInputState {
    packet_number: u32,
    gamepad: XInputGamepad,
}

#[cfg(target_os = "windows")]
type XInputGetStateFn = unsafe extern "system" fn(u32, *mut XInputState) -> u32;

#[cfg(target_os = "windows")]
static XINPUT_GET_STATE: std::sync::OnceLock<Option<XInputGetStateFn>> = std::sync::OnceLock::new();

#[cfg(target_os = "windows")]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut std::ffi::c_void;
    fn GetProcAddress(module: *mut std::ffi::c_void, name: *const u8) -> *mut std::ffi::c_void;
}

#[cfg(target_os = "windows")]
fn xinput_get_state() -> Option<XInputGetStateFn> {
    *XINPUT_GET_STATE.get_or_init(|| {
        let libraries: [&[u16]; 3] = [
            &[
                120, 0, 105, 0, 110, 0, 112, 0, 117, 0, 116, 0, 49, 0, 95, 0, 52, 0, 46, 0, 100, 0,
                108, 0, 108, 0, 0,
            ],
            &[
                120, 0, 105, 0, 110, 0, 112, 0, 117, 0, 116, 0, 49, 0, 95, 0, 51, 0, 46, 0, 100, 0,
                108, 0, 108, 0, 0,
            ],
            &[
                120, 0, 105, 0, 110, 0, 112, 0, 117, 0, 116, 0, 57, 0, 95, 0, 49, 0, 95, 48, 0, 46,
                0, 100, 0, 108, 0, 108, 0, 0,
            ],
        ];
        for name in libraries {
            let module = unsafe { LoadLibraryW(name.as_ptr()) };
            if module.is_null() {
                continue;
            }
            let address = unsafe { GetProcAddress(module, b"XInputGetState\0".as_ptr()) };
            if !address.is_null() {
                let function = unsafe {
                    std::mem::transmute::<*mut std::ffi::c_void, XInputGetStateFn>(address)
                };
                return Some(function);
            }
        }
        None
    })
}

#[derive(Clone, Copy, Debug, Default)]
pub struct GamepadInput {
    previous: u32,
    current: u32,
    connected: bool,
    user_index: Option<u32>,
    left_stick_x: f32,
    left_stick_y: f32,
    right_stick_x: f32,
    right_stick_y: f32,
}

impl GamepadInput {
    pub fn update(&mut self) {
        let next = poll_xinput();
        self.previous = self.current;
        self.current = next.0;
        self.connected = next.1;
        self.user_index = next.2;
        self.left_stick_x = next.3[0];
        self.left_stick_y = next.3[1];
        self.right_stick_x = next.3[2];
        self.right_stick_y = next.3[3];
    }

    pub fn is_down(&self, name: &str) -> bool {
        button_mask(name).is_some_and(|mask| self.current & mask != 0)
    }

    pub fn is_pressed(&self, name: &str) -> bool {
        button_mask(name).is_some_and(|mask| self.current & mask != 0 && self.previous & mask == 0)
    }

    pub fn is_released(&self, name: &str) -> bool {
        button_mask(name).is_some_and(|mask| self.current & mask == 0 && self.previous & mask != 0)
    }

    pub fn is_down_for(&self, id: i32, name: &str) -> bool {
        self.matches_slot(id) && self.is_down(name)
    }

    pub fn is_pressed_for(&self, id: i32, name: &str) -> bool {
        self.matches_slot(id) && self.is_pressed(name)
    }

    pub fn is_released_for(&self, id: i32, name: &str) -> bool {
        self.matches_slot(id) && self.is_released(name)
    }

    fn matches_slot(&self, id: i32) -> bool {
        self.connected && self.user_index == u32::try_from(id).ok()
    }

    pub fn analog_x(&self, id: i32, left_stick: bool) -> f32 {
        if self.user_index != u32::try_from(id).ok() || !self.connected {
            return 0.0;
        }
        if left_stick {
            self.left_stick_x
        } else {
            self.right_stick_x
        }
    }

    pub fn analog_y(&self, id: i32, left_stick: bool) -> f32 {
        if self.user_index != u32::try_from(id).ok() || !self.connected {
            return 0.0;
        }
        if left_stick {
            self.left_stick_y
        } else {
            self.right_stick_y
        }
    }

    pub fn connected(&self) -> bool {
        self.connected
    }

    pub fn first_released(&self) -> Option<&'static str> {
        GAMEPAD_BUTTONS
            .iter()
            .find(|(_, mask)| self.current & *mask == 0 && self.previous & *mask != 0)
            .map(|(name, _)| *name)
    }

    pub fn first_pressed(&self) -> Option<&'static str> {
        GAMEPAD_BUTTONS
            .iter()
            .find(|(_, mask)| self.current & *mask != 0 && self.previous & *mask == 0)
            .map(|(name, _)| *name)
    }
}

fn button_mask(name: &str) -> Option<u32> {
    // Psych exposes FlxGamepadInputID, where the stick clicks are named
    // *_CLICK and both trigger variants exist. Keep the older aliases working
    // for existing scripts and saved key binds.
    let canonical = [
        ("LEFT_STICK", "LEFT_STICK_CLICK"),
        ("RIGHT_STICK", "RIGHT_STICK_CLICK"),
        ("LEFT_TRIGGER_BUTTON", "LEFT_TRIGGER"),
        ("RIGHT_TRIGGER_BUTTON", "RIGHT_TRIGGER"),
    ]
    .iter()
    .find(|(alias, _)| name.eq_ignore_ascii_case(alias))
    .map(|(_, canonical)| *canonical)
    .unwrap_or(name);
    GAMEPAD_BUTTONS
        .iter()
        .find(|(button, _)| button.eq_ignore_ascii_case(canonical))
        .map(|(_, mask)| *mask)
}

#[cfg(target_os = "windows")]
fn poll_xinput() -> (u32, bool, Option<u32>, [f32; 4]) {
    let Some(get_state) = xinput_get_state() else {
        return (0, false, None, [0.0; 4]);
    };
    let mut state = XInputState::default();
    // XInput exposes up to four controller slots. Use the first connected one.
    let mut connected_index = None;
    for user_index in 0..4 {
        if unsafe { get_state(user_index, &mut state) } == 0 {
            connected_index = Some(user_index);
            break;
        }
    }
    let Some(user_index) = connected_index else {
        return (0, false, None, [0.0; 4]);
    };

    let gamepad = state.gamepad;
    let mut bits = 0u32;
    let mapping = [
        (XINPUT_DPAD_UP, 0),
        (XINPUT_DPAD_DOWN, 1),
        (XINPUT_DPAD_LEFT, 2),
        (XINPUT_DPAD_RIGHT, 3),
        (XINPUT_START, 4),
        (XINPUT_BACK, 5),
        (XINPUT_LEFT_THUMB, 6),
        (XINPUT_RIGHT_THUMB, 7),
        (XINPUT_LEFT_SHOULDER, 8),
        (XINPUT_RIGHT_SHOULDER, 9),
        (XINPUT_A, 10),
        (XINPUT_B, 11),
        (XINPUT_X, 12),
        (XINPUT_Y, 13),
    ];
    for (source, target) in mapping {
        if gamepad.buttons & source != 0 {
            bits |= 1 << target;
        }
    }
    if gamepad.left_trigger > 30 {
        bits |= 1 << 14;
    }
    if gamepad.right_trigger > 30 {
        bits |= 1 << 15;
    }
    if gamepad.thumb_ly > 16000 {
        bits |= 1 << 16;
    }
    if gamepad.thumb_ly < -16000 {
        bits |= 1 << 17;
    }
    if gamepad.thumb_lx < -16000 {
        bits |= 1 << 18;
    }
    if gamepad.thumb_lx > 16000 {
        bits |= 1 << 19;
    }
    if gamepad.thumb_ry > 16000 {
        bits |= 1 << 20;
    }
    if gamepad.thumb_ry < -16000 {
        bits |= 1 << 21;
    }
    if gamepad.thumb_rx < -16000 {
        bits |= 1 << 22;
    }
    if gamepad.thumb_rx > 16000 {
        bits |= 1 << 23;
    }
    let axes = [
        (gamepad.thumb_lx as f32 / 32767.0).clamp(-1.0, 1.0),
        (gamepad.thumb_ly as f32 / 32767.0).clamp(-1.0, 1.0),
        (gamepad.thumb_rx as f32 / 32767.0).clamp(-1.0, 1.0),
        (gamepad.thumb_ry as f32 / 32767.0).clamp(-1.0, 1.0),
    ];
    (bits, true, Some(user_index), axes)
}

#[cfg(not(target_os = "windows"))]
fn poll_xinput() -> (u32, bool, Option<u32>, [f32; 4]) {
    (0, false, None, [0.0; 4])
}

pub fn default_keyboard_binds() -> HashMap<String, [String; 2]> {
    HashMap::from([
        ("note_up".into(), ["W".into(), "UP".into()]),
        ("note_left".into(), ["A".into(), "LEFT".into()]),
        ("note_down".into(), ["S".into(), "DOWN".into()]),
        ("note_right".into(), ["D".into(), "RIGHT".into()]),
        ("ui_up".into(), ["W".into(), "UP".into()]),
        ("ui_left".into(), ["A".into(), "LEFT".into()]),
        ("ui_down".into(), ["S".into(), "DOWN".into()]),
        ("ui_right".into(), ["D".into(), "RIGHT".into()]),
        ("accept".into(), ["SPACE".into(), "ENTER".into()]),
        ("back".into(), ["BACKSPACE".into(), "ESCAPE".into()]),
        ("pause".into(), ["ENTER".into(), "ESCAPE".into()]),
        ("reset".into(), ["R".into(), "NONE".into()]),
        ("volume_mute".into(), ["0".into(), "NONE".into()]),
        ("volume_up".into(), ["KP_ADD".into(), "EQUAL".into()]),
        ("volume_down".into(), ["KP_SUBTRACT".into(), "MINUS".into()]),
        ("debug_1".into(), ["7".into(), "NONE".into()]),
        ("debug_2".into(), ["8".into(), "NONE".into()]),
        ("fav".into(), ["F".into(), "NONE".into()]),
        ("taunt".into(), ["SPACE".into(), "NONE".into()]),
    ])
}

pub fn default_gamepad_binds() -> HashMap<String, [String; 2]> {
    HashMap::from([
        ("note_up".into(), ["DPAD_UP".into(), "Y".into()]),
        ("note_left".into(), ["DPAD_LEFT".into(), "X".into()]),
        ("note_down".into(), ["DPAD_DOWN".into(), "A".into()]),
        ("note_right".into(), ["DPAD_RIGHT".into(), "B".into()]),
        (
            "ui_up".into(),
            ["DPAD_UP".into(), "LEFT_STICK_DIGITAL_UP".into()],
        ),
        (
            "ui_left".into(),
            ["DPAD_LEFT".into(), "LEFT_STICK_DIGITAL_LEFT".into()],
        ),
        (
            "ui_down".into(),
            ["DPAD_DOWN".into(), "LEFT_STICK_DIGITAL_DOWN".into()],
        ),
        (
            "ui_right".into(),
            ["DPAD_RIGHT".into(), "LEFT_STICK_DIGITAL_RIGHT".into()],
        ),
        ("accept".into(), ["A".into(), "START".into()]),
        ("back".into(), ["B".into(), "NONE".into()]),
        ("pause".into(), ["START".into(), "NONE".into()]),
        ("reset".into(), ["BACK".into(), "NONE".into()]),
        ("fav".into(), ["LEFT_SHOULDER".into(), "NONE".into()]),
        ("taunt".into(), ["RIGHT_SHOULDER".into(), "NONE".into()]),
    ])
}

pub fn key_code_from_name(name: &str) -> Option<KeyCode> {
    let name = name.trim().to_ascii_uppercase();
    Some(match name.as_str() {
        "SPACE" => KeyCode::Space,
        "APOSTROPHE" | "'" => KeyCode::Apostrophe,
        "COMMA" | "," => KeyCode::Comma,
        "MINUS" | "-" => KeyCode::Minus,
        "PERIOD" | "." => KeyCode::Period,
        "SLASH" | "/" => KeyCode::Slash,
        "0" => KeyCode::Key0,
        "1" => KeyCode::Key1,
        "2" => KeyCode::Key2,
        "3" => KeyCode::Key3,
        "4" => KeyCode::Key4,
        "5" => KeyCode::Key5,
        "6" => KeyCode::Key6,
        "7" => KeyCode::Key7,
        "8" => KeyCode::Key8,
        "9" => KeyCode::Key9,
        "SEMICOLON" | ";" => KeyCode::Semicolon,
        "EQUAL" | "=" | "PLUS" => KeyCode::Equal,
        "A" => KeyCode::A,
        "B" => KeyCode::B,
        "C" => KeyCode::C,
        "D" => KeyCode::D,
        "E" => KeyCode::E,
        "F" => KeyCode::F,
        "G" => KeyCode::G,
        "H" => KeyCode::H,
        "I" => KeyCode::I,
        "J" => KeyCode::J,
        "K" => KeyCode::K,
        "L" => KeyCode::L,
        "M" => KeyCode::M,
        "N" => KeyCode::N,
        "O" => KeyCode::O,
        "P" => KeyCode::P,
        "Q" => KeyCode::Q,
        "R" => KeyCode::R,
        "S" => KeyCode::S,
        "T" => KeyCode::T,
        "U" => KeyCode::U,
        "V" => KeyCode::V,
        "W" => KeyCode::W,
        "X" => KeyCode::X,
        "Y" => KeyCode::Y,
        "Z" => KeyCode::Z,
        "LEFT_BRACKET" => KeyCode::LeftBracket,
        "BACKSLASH" => KeyCode::Backslash,
        "RIGHT_BRACKET" => KeyCode::RightBracket,
        "GRAVE_ACCENT" => KeyCode::GraveAccent,
        "ESCAPE" | "ESC" => KeyCode::Escape,
        "BACK" => KeyCode::Back,
        "ENTER" => KeyCode::Enter,
        "TAB" => KeyCode::Tab,
        "BACKSPACE" => KeyCode::Backspace,
        "INSERT" => KeyCode::Insert,
        "DELETE" => KeyCode::Delete,
        "RIGHT" => KeyCode::Right,
        "LEFT" => KeyCode::Left,
        "DOWN" => KeyCode::Down,
        "UP" => KeyCode::Up,
        "PAGE_UP" => KeyCode::PageUp,
        "PAGE_DOWN" => KeyCode::PageDown,
        "HOME" => KeyCode::Home,
        "END" => KeyCode::End,
        "CAPS_LOCK" => KeyCode::CapsLock,
        "SCROLL_LOCK" => KeyCode::ScrollLock,
        "NUM_LOCK" => KeyCode::NumLock,
        "PRINT_SCREEN" => KeyCode::PrintScreen,
        "PAUSE" => KeyCode::Pause,
        "F1" => KeyCode::F1,
        "F2" => KeyCode::F2,
        "F3" => KeyCode::F3,
        "F4" => KeyCode::F4,
        "F5" => KeyCode::F5,
        "F6" => KeyCode::F6,
        "F7" => KeyCode::F7,
        "F8" => KeyCode::F8,
        "F9" => KeyCode::F9,
        "F10" => KeyCode::F10,
        "F11" => KeyCode::F11,
        "F12" => KeyCode::F12,
        "F13" => KeyCode::F13,
        "F14" => KeyCode::F14,
        "F15" => KeyCode::F15,
        "F16" => KeyCode::F16,
        "F17" => KeyCode::F17,
        "F18" => KeyCode::F18,
        "F19" => KeyCode::F19,
        "F20" => KeyCode::F20,
        "F21" => KeyCode::F21,
        "F22" => KeyCode::F22,
        "F23" => KeyCode::F23,
        "F24" => KeyCode::F24,
        "F25" => KeyCode::F25,
        "KP0" => KeyCode::Kp0,
        "KP1" => KeyCode::Kp1,
        "KP2" => KeyCode::Kp2,
        "KP3" => KeyCode::Kp3,
        "KP4" => KeyCode::Kp4,
        "KP5" => KeyCode::Kp5,
        "KP6" => KeyCode::Kp6,
        "KP7" => KeyCode::Kp7,
        "KP8" => KeyCode::Kp8,
        "KP9" => KeyCode::Kp9,
        "KP_DECIMAL" => KeyCode::KpDecimal,
        "KP_DIVIDE" => KeyCode::KpDivide,
        "KP_MULTIPLY" => KeyCode::KpMultiply,
        "KP_SUBTRACT" => KeyCode::KpSubtract,
        "KP_ADD" => KeyCode::KpAdd,
        "KP_ENTER" => KeyCode::KpEnter,
        "KP_EQUAL" => KeyCode::KpEqual,
        "LEFT_SHIFT" => KeyCode::LeftShift,
        "LEFT_CONTROL" | "CTRL" => KeyCode::LeftControl,
        "LEFT_ALT" => KeyCode::LeftAlt,
        "LEFT_SUPER" => KeyCode::LeftSuper,
        "RIGHT_SHIFT" => KeyCode::RightShift,
        "RIGHT_CONTROL" => KeyCode::RightControl,
        "RIGHT_ALT" => KeyCode::RightAlt,
        "RIGHT_SUPER" => KeyCode::RightSuper,
        "MENU" => KeyCode::Menu,
        _ => return None,
    })
}

pub fn key_code_name(key: KeyCode) -> &'static str {
    match key {
        KeyCode::Space => "SPACE",
        KeyCode::Apostrophe => "APOSTROPHE",
        KeyCode::Comma => "COMMA",
        KeyCode::Minus => "MINUS",
        KeyCode::Period => "PERIOD",
        KeyCode::Slash => "SLASH",
        KeyCode::Key0 => "0",
        KeyCode::Key1 => "1",
        KeyCode::Key2 => "2",
        KeyCode::Key3 => "3",
        KeyCode::Key4 => "4",
        KeyCode::Key5 => "5",
        KeyCode::Key6 => "6",
        KeyCode::Key7 => "7",
        KeyCode::Key8 => "8",
        KeyCode::Key9 => "9",
        KeyCode::Semicolon => "SEMICOLON",
        KeyCode::Equal => "EQUAL",
        KeyCode::A => "A",
        KeyCode::B => "B",
        KeyCode::C => "C",
        KeyCode::D => "D",
        KeyCode::E => "E",
        KeyCode::F => "F",
        KeyCode::G => "G",
        KeyCode::H => "H",
        KeyCode::I => "I",
        KeyCode::J => "J",
        KeyCode::K => "K",
        KeyCode::L => "L",
        KeyCode::M => "M",
        KeyCode::N => "N",
        KeyCode::O => "O",
        KeyCode::P => "P",
        KeyCode::Q => "Q",
        KeyCode::R => "R",
        KeyCode::S => "S",
        KeyCode::T => "T",
        KeyCode::U => "U",
        KeyCode::V => "V",
        KeyCode::W => "W",
        KeyCode::X => "X",
        KeyCode::Y => "Y",
        KeyCode::Z => "Z",
        KeyCode::LeftBracket => "LEFT_BRACKET",
        KeyCode::Backslash => "BACKSLASH",
        KeyCode::RightBracket => "RIGHT_BRACKET",
        KeyCode::GraveAccent => "GRAVE_ACCENT",
        KeyCode::Escape => "ESCAPE",
        KeyCode::Enter => "ENTER",
        KeyCode::Tab => "TAB",
        KeyCode::Backspace => "BACKSPACE",
        KeyCode::Insert => "INSERT",
        KeyCode::Delete => "DELETE",
        KeyCode::Right => "RIGHT",
        KeyCode::Left => "LEFT",
        KeyCode::Down => "DOWN",
        KeyCode::Up => "UP",
        KeyCode::PageUp => "PAGE_UP",
        KeyCode::PageDown => "PAGE_DOWN",
        KeyCode::Home => "HOME",
        KeyCode::End => "END",
        KeyCode::CapsLock => "CAPS_LOCK",
        KeyCode::ScrollLock => "SCROLL_LOCK",
        KeyCode::NumLock => "NUM_LOCK",
        KeyCode::PrintScreen => "PRINT_SCREEN",
        KeyCode::Pause => "PAUSE",
        KeyCode::F1 => "F1",
        KeyCode::F2 => "F2",
        KeyCode::F3 => "F3",
        KeyCode::F4 => "F4",
        KeyCode::F5 => "F5",
        KeyCode::F6 => "F6",
        KeyCode::F7 => "F7",
        KeyCode::F8 => "F8",
        KeyCode::F9 => "F9",
        KeyCode::F10 => "F10",
        KeyCode::F11 => "F11",
        KeyCode::F12 => "F12",
        KeyCode::F13 => "F13",
        KeyCode::F14 => "F14",
        KeyCode::F15 => "F15",
        KeyCode::F16 => "F16",
        KeyCode::F17 => "F17",
        KeyCode::F18 => "F18",
        KeyCode::F19 => "F19",
        KeyCode::F20 => "F20",
        KeyCode::F21 => "F21",
        KeyCode::F22 => "F22",
        KeyCode::F23 => "F23",
        KeyCode::F24 => "F24",
        KeyCode::F25 => "F25",
        KeyCode::Kp0 => "KP0",
        KeyCode::Kp1 => "KP1",
        KeyCode::Kp2 => "KP2",
        KeyCode::Kp3 => "KP3",
        KeyCode::Kp4 => "KP4",
        KeyCode::Kp5 => "KP5",
        KeyCode::Kp6 => "KP6",
        KeyCode::Kp7 => "KP7",
        KeyCode::Kp8 => "KP8",
        KeyCode::Kp9 => "KP9",
        KeyCode::KpDecimal => "KP_DECIMAL",
        KeyCode::KpDivide => "KP_DIVIDE",
        KeyCode::KpMultiply => "KP_MULTIPLY",
        KeyCode::KpSubtract => "KP_SUBTRACT",
        KeyCode::KpAdd => "KP_ADD",
        KeyCode::KpEnter => "KP_ENTER",
        KeyCode::KpEqual => "KP_EQUAL",
        KeyCode::LeftShift => "LEFT_SHIFT",
        KeyCode::LeftControl => "LEFT_CONTROL",
        KeyCode::LeftAlt => "LEFT_ALT",
        KeyCode::LeftSuper => "LEFT_SUPER",
        KeyCode::RightShift => "RIGHT_SHIFT",
        KeyCode::RightControl => "RIGHT_CONTROL",
        KeyCode::RightAlt => "RIGHT_ALT",
        KeyCode::RightSuper => "RIGHT_SUPER",
        KeyCode::Menu => "MENU",
        KeyCode::Back => "BACK",
        KeyCode::World1 | KeyCode::World2 | KeyCode::Unknown => "UNKNOWN",
    }
}

pub fn display_key_name(name: &str) -> String {
    if name.is_empty() || name.eq_ignore_ascii_case("NONE") {
        return "NONE".into();
    }
    match name.to_ascii_uppercase().as_str() {
        "LEFT" => "LEFT".into(),
        "RIGHT" => "RIGHT".into(),
        "UP" => "UP".into(),
        "DOWN" => "DOWN".into(),
        "ESCAPE" => "ESC".into(),
        "BACKSPACE" => "BACKSPACE".into(),
        "SPACE" => "SPACE".into(),
        "KP_ADD" => "NUM +".into(),
        "KP_SUBTRACT" => "NUM -".into(),
        "KP_ENTER" => "NUM ENTER".into(),
        "LEFT_STICK_DIGITAL_UP" => "L-STICK UP".into(),
        "LEFT_STICK_DIGITAL_DOWN" => "L-STICK DOWN".into(),
        "LEFT_STICK_DIGITAL_LEFT" => "L-STICK LEFT".into(),
        "LEFT_STICK_DIGITAL_RIGHT" => "L-STICK RIGHT".into(),
        "LEFT_SHOULDER" => "LB".into(),
        "RIGHT_SHOULDER" => "RB".into(),
        "DPAD_UP" => "D-PAD UP".into(),
        "DPAD_DOWN" => "D-PAD DOWN".into(),
        "DPAD_LEFT" => "D-PAD LEFT".into(),
        "DPAD_RIGHT" => "D-PAD RIGHT".into(),
        "LEFT_TRIGGER" => "LT".into(),
        "RIGHT_TRIGGER" => "RT".into(),
        other => other.to_string(),
    }
}

pub fn action_pressed(data: &ClientPrefsData, gamepad: &GamepadInput, action: &str) -> bool {
    if let Some(keys) = data.keyboardBinds.get(action) {
        if keys
            .iter()
            .filter(|key| !key.eq_ignore_ascii_case("NONE"))
            .any(|key| key_code_from_name(key).is_some_and(is_key_pressed))
        {
            return true;
        }
    }
    data.gamepadBinds
        .get(action)
        .is_some_and(|buttons| buttons.iter().any(|button| gamepad.is_pressed(button)))
}

pub fn action_down(data: &ClientPrefsData, gamepad: &GamepadInput, action: &str) -> bool {
    if let Some(keys) = data.keyboardBinds.get(action) {
        if keys
            .iter()
            .filter(|key| !key.eq_ignore_ascii_case("NONE"))
            .any(|key| key_code_from_name(key).is_some_and(is_key_down))
        {
            return true;
        }
    }
    data.gamepadBinds
        .get(action)
        .is_some_and(|buttons| buttons.iter().any(|button| gamepad.is_down(button)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn psych_keyboard_defaults_match_note_ui_and_system_actions() {
        let binds = default_keyboard_binds();
        assert_eq!(binds["note_left"], ["A", "LEFT"]);
        assert_eq!(binds["ui_up"], ["W", "UP"]);
        assert_eq!(binds["accept"], ["SPACE", "ENTER"]);
        assert_eq!(binds["back"], ["BACKSPACE", "ESCAPE"]);
    }

    #[test]
    fn psych_gamepad_defaults_match_note_and_menu_actions() {
        let binds = default_gamepad_binds();
        assert_eq!(binds["note_up"], ["DPAD_UP", "Y"]);
        assert_eq!(binds["note_right"], ["DPAD_RIGHT", "B"]);
        assert_eq!(binds["accept"], ["A", "START"]);
        assert_eq!(binds["back"], ["B", "NONE"]);
    }

    #[test]
    fn key_names_round_trip_common_controls() {
        for name in [
            "A",
            "SPACE",
            "ENTER",
            "ESCAPE",
            "BACKSPACE",
            "UP",
            "F12",
            "F13",
            "F25",
            "KP_ADD",
        ] {
            let code = key_code_from_name(name).expect("known key should parse");
            assert_eq!(key_code_from_name(key_code_name(code)), Some(code));
        }
    }

    #[test]
    fn gamepad_reports_pressed_released_and_analog_axes_for_matching_slot() {
        let input = GamepadInput {
            previous: button_mask("A").unwrap(),
            current: button_mask("B").unwrap(),
            connected: true,
            user_index: Some(1),
            left_stick_x: 0.25,
            left_stick_y: -0.5,
            right_stick_x: 0.75,
            right_stick_y: -1.0,
        };
        assert!(input.is_released("A"));
        assert!(input.is_pressed("B"));
        assert!(input.is_down("B"));
        assert!(input.is_released_for(1, "A"));
        assert!(input.is_pressed_for(1, "B"));
        assert!(input.is_down_for(1, "B"));
        assert!(!input.is_pressed_for(0, "B"));
        assert!((input.analog_x(1, true) - 0.25).abs() < 0.0001);
        assert!((input.analog_y(1, true) + 0.5).abs() < 0.0001);
        assert!((input.analog_x(1, false) - 0.75).abs() < 0.0001);
        assert_eq!(input.analog_y(1, false), -1.0);
        assert_eq!(input.analog_x(0, true), 0.0);
    }

    #[test]
    fn gamepad_button_names_match_flixel_and_accept_legacy_aliases() {
        for name in [
            "LEFT_STICK_CLICK",
            "RIGHT_STICK_CLICK",
            "LEFT_TRIGGER",
            "RIGHT_TRIGGER",
            "LEFT_TRIGGER_BUTTON",
            "RIGHT_TRIGGER_BUTTON",
            "LEFT_STICK_DIGITAL_UP",
            "RIGHT_STICK_DIGITAL_RIGHT",
        ] {
            assert!(button_mask(name).is_some(), "missing gamepad button {name}");
        }
        assert_eq!(button_mask("LEFT_STICK"), button_mask("LEFT_STICK_CLICK"));
        assert_eq!(button_mask("RIGHT_STICK"), button_mask("RIGHT_STICK_CLICK"));
        assert_eq!(
            button_mask("LEFT_TRIGGER"),
            button_mask("LEFT_TRIGGER_BUTTON")
        );
        assert_ne!(
            button_mask("LEFT_STICK_DIGITAL_UP"),
            button_mask("RIGHT_STICK_DIGITAL_UP")
        );
    }

    #[test]
    fn duplicate_alternate_binding_can_be_detected() {
        let mut binds = default_keyboard_binds();
        binds.get_mut("note_left").unwrap()[1] = "A".into();
        let current = binds.get("note_left").unwrap();
        assert_eq!(current[0], current[1]);
    }
}
