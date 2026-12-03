#![allow(non_snake_case, dead_code)]

use crate::backend::mod_support;

use crate::canvas::{CANVAS_HEIGHT, CANVAS_WIDTH};
use crate::objects::note_atlas::{AtlasFrame, NoteAtlas};
use crate::objects::note_rgb;
use crate::states::client_prefs::ClientPrefsData;
use crate::states::input::ControlInputFrame;
use crate::states::layout_editor::{LayoutEditor, LayoutItem};
use macroquad::audio::{PlaySoundParams, Sound, play_sound};
use macroquad::prelude::*;
use std::fs;

const PSYCH_MENU_SPACING_X: f32 = 20.0;
const PSYCH_MENU_SPACING_Y: f32 = 120.0 * 1.3;
const PSYCH_MENU_LERP: f32 = 9.6;
const MAIN_PAGE_ITEM_SPACING: f32 = 88.0;
const MAIN_PAGE_TOP_PADDING: f32 = 20.0;
const MAIN_PAGE_ITEM_HEIGHT: f32 = 50.0;
const MAIN_PAGE_BOTTOM_PADDING: f32 = 20.0;
const MAIN_PAGE_CONTENT_HEIGHT: f32 = 470.0;
const MAIN_PAGE_CAMERA_LERP: f32 = 7.5;
#[cfg(feature = "mobile-controls")]
const MAIN_PAGE_LABELS: &[&str] = &[
    "NOTE COLORS",
    "ADJUST DELAY AND COMBO",
    "GRAPHICS",
    "OPTIMIZATION",
    "GAME RENDERING",
    "VISUALS",
    "GAMEPLAY",
    "CONTROLS",
    "MOBILE CONTROLS",
];
#[cfg(not(feature = "mobile-controls"))]
const MAIN_PAGE_LABELS: &[&str] = &[
    "NOTE COLORS",
    "ADJUST DELAY AND COMBO",
    "GRAPHICS",
    "OPTIMIZATION",
    "GAME RENDERING",
    "VISUALS",
    "GAMEPLAY",
    "CONTROLS",
];
const MAIN_PAGE_ITEM_COUNT: usize = MAIN_PAGE_LABELS.len();
const CHECKBOX_FPS: f32 = 24.0;
const CHECKBOX_SCALE: f32 = 0.9;
/// Same list order as JS Engine's Graphics settings.
const RESOLUTION_CHOICES: &[&str] = &[
    "16x9",
    "32x18",
    "64x36",
    "128x72",
    "214x120",
    "256x144",
    "480x270",
    "640x360",
    "960x540",
    "1280x720",
    "1920x1080",
    "2560x1440",
    "3840x2160",
];
const NOTE_COLOR_STYLES: &[&str] = &[
    "Normal",
    "Quant-Based",
    "Char-Based",
    "Grayscale",
    "Rainbow",
];

/// Mirrors JS Engine's OptionsState camera: keep the selected category inside
/// the visible content area instead of letting the list overflow the screen.
fn main_menu_scroll_target(selected: usize) -> f32 {
    let selected_y = MAIN_PAGE_TOP_PADDING
        + selected.min(MAIN_PAGE_ITEM_COUNT.saturating_sub(1)) as f32 * MAIN_PAGE_ITEM_SPACING;
    let centered = selected_y + MAIN_PAGE_ITEM_HEIGHT * 0.5 - MAIN_PAGE_CONTENT_HEIGHT * 0.5;
    let content_height = MAIN_PAGE_TOP_PADDING
        + MAIN_PAGE_ITEM_COUNT.saturating_sub(1) as f32 * MAIN_PAGE_ITEM_SPACING
        + MAIN_PAGE_ITEM_HEIGHT
        + MAIN_PAGE_BOTTOM_PADDING;
    centered.clamp(0.0, (content_height - MAIN_PAGE_CONTENT_HEIGHT).max(0.0))
}

#[derive(Clone, Copy, Debug)]
struct ControlEntry {
    label: &'static str,
    action: Option<&'static str>,
    gamepad_visible: bool,
    section: bool,
    reset_defaults: bool,
}

const CONTROL_ENTRIES: &[ControlEntry] = &[
    ControlEntry {
        label: "NOTES",
        action: None,
        gamepad_visible: true,
        section: true,
        reset_defaults: false,
    },
    ControlEntry {
        label: "Left",
        action: Some("note_left"),
        gamepad_visible: true,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "Down",
        action: Some("note_down"),
        gamepad_visible: true,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "Up",
        action: Some("note_up"),
        gamepad_visible: true,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "Right",
        action: Some("note_right"),
        gamepad_visible: true,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "",
        action: None,
        gamepad_visible: true,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "UI",
        action: None,
        gamepad_visible: true,
        section: true,
        reset_defaults: false,
    },
    ControlEntry {
        label: "Left",
        action: Some("ui_left"),
        gamepad_visible: true,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "Down",
        action: Some("ui_down"),
        gamepad_visible: true,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "Up",
        action: Some("ui_up"),
        gamepad_visible: true,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "Right",
        action: Some("ui_right"),
        gamepad_visible: true,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "",
        action: None,
        gamepad_visible: true,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "Reset",
        action: Some("reset"),
        gamepad_visible: true,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "Accept",
        action: Some("accept"),
        gamepad_visible: true,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "Back",
        action: Some("back"),
        gamepad_visible: true,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "Pause",
        action: Some("pause"),
        gamepad_visible: true,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "",
        action: None,
        gamepad_visible: false,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "VOLUME",
        action: None,
        gamepad_visible: false,
        section: true,
        reset_defaults: false,
    },
    ControlEntry {
        label: "Mute",
        action: Some("volume_mute"),
        gamepad_visible: false,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "Up",
        action: Some("volume_up"),
        gamepad_visible: false,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "Down",
        action: Some("volume_down"),
        gamepad_visible: false,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "",
        action: None,
        gamepad_visible: false,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "DEBUG",
        action: None,
        gamepad_visible: false,
        section: true,
        reset_defaults: false,
    },
    ControlEntry {
        label: "Key 1",
        action: Some("debug_1"),
        gamepad_visible: false,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "Key 2",
        action: Some("debug_2"),
        gamepad_visible: false,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "",
        action: None,
        gamepad_visible: true,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "",
        action: None,
        gamepad_visible: true,
        section: false,
        reset_defaults: false,
    },
    ControlEntry {
        label: "Reset to Default Keys",
        action: None,
        gamepad_visible: true,
        section: false,
        reset_defaults: true,
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionsEntry {
    Main,
    GameplayChangers,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuPage {
    Main,
    Graphics,
    Optimization,
    GameRendering,
    Visuals,
    Gameplay,
    Delay,
    Controls,
    NoteColors,
    #[cfg(feature = "mobile-controls")]
    MobileControls,
    GameplayChangers,
}

#[derive(Clone, Copy, Debug)]
enum BoolKey {
    LowQuality,
    Antialiasing,
    Shaders,
    CacheOnGpu,
    DynamicSpawnTime,
    HideHud,
    DisableNoteRGB,
    NoteSplashes,
    OppNoteSplashes,
    ShowNps,
    ShowCombo,
    ShowComboNumbers,
    ShowRatings,
    ShowNotes,
    ShowRenderedNotes,
    CharsAndBg,
    OpponentLightStrum,
    BotLightStrum,
    PlayerLightStrum,
    ShowMs,
    NoSpawnFunc,
    NoHitFuncs,
    LessBotLag,
    ClassicRendering,
    LosslessScreenshots,
    BotplayWatermark,
    BotplayTextFade,
    MissRating,
    SimplePopups,
    Flashing,
    CameraZooms,
    ScoreZoom,
    ShowFps,
    ShowMemory,
    ShowMaxRam,
    DebugInfo,
    SmoothHealth,
    UnlimitedFps,
    ComboStacking,
    DownScroll,
    MiddleScroll,
    OpponentStrums,
    GhostTapping,
    AutoPause,
    NoReset,
    GuitarHeroSustains,
    Instakill,
    Practice,
    Botplay,
    OpponentPlay,
    OpponentDrain,
    #[cfg(feature = "mobile-controls")]
    MobileSpaceExtend,
    #[cfg(feature = "mobile-controls")]
    MobileShiftExtend,
    #[cfg(feature = "mobile-controls")]
    MobilePreview,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FloatKey {
    SplashAlpha,
    HealthBarAlpha,
    OppNoteAlpha,
    HitsoundVolume,
    NoteSpawnTime,
    RainbowTime,
    #[cfg(feature = "mobile-controls")]
    MobileHitboxAlpha,
    #[cfg(feature = "mobile-controls")]
    MobilePadAlpha,
    SickWindow,
    GoodWindow,
    BadWindow,
    SafeFrames,
    ScrollSpeed,
    SongSpeed,
    HealthGain,
    HealthLoss,
    DrainLevel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IntKey {
    Framerate,
    FpsRate,
    MaxNotes,
    RenderFps,
    JpegQuality,
    #[cfg(feature = "mobile-controls")]
    MobileControlsMode,
    RatingOffset,
    NoteOffset,
    SplashLimit,
    SustainSplashLimit,
    ComboOffset(usize),
}

#[derive(Clone, Copy, Debug)]
enum StringKey {
    NoteSkin,
    SplashSkin,
    HitsoundType,
    NoteColorStyle,
    Resolution,
    TimeBarType,
    PauseMusic,
    RatingType,
    RatingQuotes,
    MenuSong,
    BfIconStyle,
    HealthBarStyle,
    ScrollType,
    #[cfg(feature = "mobile-controls")]
    HitboxLocation,
}

#[derive(Clone, Copy, Debug)]
enum ActionKey {
    #[cfg(feature = "mobile-controls")]
    EditMobileLayout,
    #[cfg(not(target_os = "android"))]
    RenderFolder,
}

#[derive(Clone, Debug)]
enum SettingValue {
    Bool(BoolKey),
    Float {
        key: FloatKey,
        min: f32,
        max: f32,
        step: f32,
        decimals: usize,
        suffix: &'static str,
        hold_speed: f32,
    },
    Int {
        key: IntKey,
        min: i32,
        max: i32,
        step: i32,
        suffix: &'static str,
    },
    Choice {
        key: StringKey,
        choices: Vec<String>,
    },
    Action(ActionKey),
}

#[derive(Clone, Debug)]
struct SettingRow {
    name: String,
    description: String,
    value: SettingValue,
}

impl SettingRow {
    fn toggle(name: &str, description: &str, key: BoolKey) -> Self {
        Self {
            name: name.to_string(),
            description: description.to_string(),
            value: SettingValue::Bool(key),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn float(
        name: &str,
        description: &str,
        key: FloatKey,
        min: f32,
        max: f32,
        step: f32,
        decimals: usize,
        suffix: &'static str,
    ) -> Self {
        Self::float_with_hold(
            name,
            description,
            key,
            min,
            max,
            step,
            decimals,
            suffix,
            0.0,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn float_with_hold(
        name: &str,
        description: &str,
        key: FloatKey,
        min: f32,
        max: f32,
        step: f32,
        decimals: usize,
        suffix: &'static str,
        hold_speed: f32,
    ) -> Self {
        Self {
            name: name.to_string(),
            description: description.to_string(),
            value: SettingValue::Float {
                key,
                min,
                max,
                step,
                decimals,
                suffix,
                hold_speed,
            },
        }
    }

    fn int(
        name: &str,
        description: &str,
        key: IntKey,
        min: i32,
        max: i32,
        step: i32,
        suffix: &'static str,
    ) -> Self {
        Self {
            name: name.to_string(),
            description: description.to_string(),
            value: SettingValue::Int {
                key,
                min,
                max,
                step,
                suffix,
            },
        }
    }

    fn action(name: &str, description: &str, key: ActionKey) -> Self {
        Self {
            name: name.to_string(),
            description: description.to_string(),
            value: SettingValue::Action(key),
        }
    }

    fn choice(name: &str, description: &str, key: StringKey, choices: &[&str]) -> Self {
        Self {
            name: name.to_string(),
            description: description.to_string(),
            value: SettingValue::Choice {
                key,
                choices: choices.iter().map(|choice| (*choice).to_string()).collect(),
            },
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct CheckboxVisual {
    animation: String,
    elapsed: f32,
    checked: bool,
    offset: Vec2,
}

impl CheckboxVisual {
    pub(crate) fn new(checked: bool) -> Self {
        if checked {
            Self {
                animation: "checkbox finish".to_string(),
                elapsed: 0.0,
                checked: true,
                offset: vec2(3.0, 12.0),
            }
        } else {
            Self {
                animation: "checkbox".to_string(),
                elapsed: 0.0,
                checked: false,
                offset: vec2(0.0, 2.0),
            }
        }
    }

    pub(crate) fn set_value(&mut self, checked: bool) {
        if self.checked == checked {
            return;
        }
        self.checked = checked;
        self.elapsed = 0.0;
        if checked {
            self.animation = "checkbox anim".to_string();
            self.offset = vec2(34.0, 25.0);
        } else {
            self.animation = "checkbox anim reverse".to_string();
            self.offset = vec2(25.0, 28.0);
        }
    }

    pub(crate) fn update(&mut self, elapsed: f32, atlas: &NoteAtlas) {
        if self.animation == "checkbox" || self.animation == "checkbox finish" {
            return;
        }
        self.elapsed += elapsed.max(0.0);
        let count = atlas.frames_by_prefix(&self.animation).len();
        if count == 0 || self.elapsed >= count as f32 / CHECKBOX_FPS {
            self.elapsed = 0.0;
            if self.checked {
                self.animation = "checkbox finish".to_string();
                self.offset = vec2(3.0, 12.0);
            } else {
                self.animation = "checkbox".to_string();
                self.offset = vec2(0.0, 2.0);
            }
        }
    }

    fn frame<'a>(&self, atlas: &'a NoteAtlas) -> Option<&'a AtlasFrame> {
        let frames = atlas.frames_by_prefix(&self.animation);
        if frames.is_empty() {
            return None;
        }
        let index = ((self.elapsed * CHECKBOX_FPS).floor() as usize).min(frames.len() - 1);
        atlas.frame(&self.animation, index)
    }

    pub(crate) fn draw(
        &self,
        texture: &Texture2D,
        atlas: &NoteAtlas,
        x: f32,
        y: f32,
        alpha: f32,
        editor_scale: f32,
    ) {
        let Some(frame) = self.frame(atlas) else {
            return;
        };
        let scale = CHECKBOX_SCALE * editor_scale;
        let origin_x = x - self.offset.x * scale;
        let origin_y = y - self.offset.y * scale;
        draw_texture_ex(
            texture,
            origin_x + frame.frame_x * scale,
            origin_y + frame.frame_y * scale,
            Color::new(1.0, 1.0, 1.0, alpha),
            DrawTextureParams {
                dest_size: Some(vec2(frame.source.w * scale, frame.source.h * scale)),
                source: Some(frame.source),
                ..Default::default()
            },
        );
    }
}

struct NotePreviewFrame {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

pub struct OptionsMenu {
    pub data: ClientPrefsData,
    page: MenuPage,
    selected: usize,
    delay_combo_mode: bool,
    close_on_root_escape: bool,
    background: Option<Texture2D>,
    alphabet: Option<Texture2D>,
    atlas: Option<NoteAtlas>,
    checkbox_texture: Option<Texture2D>,
    checkbox_atlas: Option<NoteAtlas>,
    font: Option<Font>,
    scroll_sound: Option<Sound>,
    cancel_sound: Option<Sound>,
    rows: Vec<SettingRow>,
    row_positions: Vec<Vec2>,
    /// Vertical camera offset used by the main category list, in canvas pixels.
    main_scroll: f32,
    checkboxes: Vec<Option<CheckboxVisual>>,
    visible: bool,
    hold_time: f32,
    hold_value: f32,
    next_accept_frames: u8,
    controls_selected: usize,
    controls_alt: usize,
    controls_keyboard_mode: bool,
    controls_gamepad_connected: bool,
    controls_binding: bool,
    controls_hold_time: f32,
    controls_binding_action: Option<String>,
    note_color_wheel: Texture2D,
    note_color_pixel: bool,
    note_color_lane: usize,
    note_color_channel: usize,
    note_color_focus_mode: bool,
    note_color_drag: u8,
    note_color_copy: Option<[f32; 3]>,
    note_color_hex_editing: bool,
    note_color_hex_buffer: String,
    note_color_hex_cursor: usize,
    note_preview_skin: String,
    note_preview_loaded: bool,
    note_preview_frames: [Option<NotePreviewFrame>; 4],
    note_preview_textures: [Option<Texture2D>; 4],
    note_preview_palettes: [[[f32; 3]; 3]; 4],
    note_preview_pixel_mode: bool,
    note_preview_antialiasing: bool,
    render_folder_requested: bool,
    #[cfg(feature = "mobile-controls")]
    mobileEditorRequested: bool,
}

impl OptionsMenu {
    pub async fn load(data: ClientPrefsData, entry: OptionsEntry) -> Self {
        let background = mod_support::load_texture("assets/images/menuDesat.png")
            .await
            .ok();
        if let Some(texture) = background.as_ref() {
            texture.set_filter(FilterMode::Linear);
        }

        let alphabet = mod_support::load_texture("assets/images/alphabet.png")
            .await
            .ok();
        if let Some(texture) = alphabet.as_ref() {
            texture.set_filter(FilterMode::Linear);
        }

        let atlas = mod_support::read_asset_text("assets/images/alphabet.xml")
            .ok()
            .map(|xml| NoteAtlas::from_xml(&xml));

        let checkbox_texture = mod_support::load_texture("assets/images/checkboxanim.png")
            .await
            .ok();
        if let Some(texture) = checkbox_texture.as_ref() {
            texture.set_filter(if data.antialiasing {
                FilterMode::Linear
            } else {
                FilterMode::Nearest
            });
        }
        let checkbox_atlas = mod_support::read_asset_text("assets/images/checkboxanim.xml")
            .ok()
            .map(|xml| NoteAtlas::from_xml(&xml));

        let font = mod_support::load_ttf_font("assets/fonts/vcr.ttf")
            .await
            .ok();
        let scroll_sound = mod_support::load_sound("assets/sounds/scrollMenu.ogg")
            .await
            .ok();
        let cancel_sound = mod_support::load_sound("assets/sounds/cancelMenu.ogg")
            .await
            .ok();

        let note_color_wheel = create_rgb_wheel_texture();
        note_color_wheel.set_filter(FilterMode::Linear);

        let page = match entry {
            OptionsEntry::Main => MenuPage::Main,
            OptionsEntry::GameplayChangers => MenuPage::GameplayChangers,
        };
        let antialiasing = data.antialiasing;

        let mut menu = Self {
            data,
            page,
            selected: 0,
            delay_combo_mode: true,
            close_on_root_escape: entry == OptionsEntry::GameplayChangers,
            background,
            alphabet,
            atlas,
            checkbox_texture,
            checkbox_atlas,
            font,
            scroll_sound,
            cancel_sound,
            rows: Vec::new(),
            row_positions: Vec::new(),
            main_scroll: 0.0,
            checkboxes: Vec::new(),
            visible: true,
            hold_time: 0.0,
            hold_value: 0.0,
            next_accept_frames: 5,
            controls_selected: 0,
            controls_alt: 0,
            controls_keyboard_mode: true,
            controls_gamepad_connected: false,
            controls_binding: false,
            controls_hold_time: 0.0,
            controls_binding_action: None,
            note_color_wheel,
            note_color_pixel: false,
            note_color_lane: 0,
            note_color_channel: 0,
            note_color_focus_mode: true,
            note_color_drag: 0,
            note_color_copy: None,
            note_color_hex_editing: false,
            note_color_hex_buffer: String::new(),
            note_color_hex_cursor: 0,
            note_preview_skin: String::new(),
            note_preview_loaded: false,
            note_preview_frames: std::array::from_fn(|_| None),
            note_preview_textures: std::array::from_fn(|_| None),
            note_preview_palettes: [[[-1.0; 3]; 3]; 4],
            note_preview_pixel_mode: false,
            note_preview_antialiasing: antialiasing,
            render_folder_requested: false,
            #[cfg(feature = "mobile-controls")]
            mobileEditorRequested: false,
        };
        menu.rebuild_rows();
        menu
    }

    pub fn is_open(&self) -> bool {
        self.visible
    }

    #[cfg(feature = "mobile-controls")]
    pub fn take_mobile_editor_request(&mut self) -> bool {
        std::mem::take(&mut self.mobileEditorRequested)
    }

    /// True after the user pressed the "Render Song Folder" action. The main
    /// loop owns the native picker and starts the batch once Options closes.
    pub fn take_render_folder_request(&mut self) -> bool {
        std::mem::take(&mut self.render_folder_requested)
    }

    pub fn is_overlay(&self) -> bool {
        self.page == MenuPage::GameplayChangers
    }

    pub fn suppress_volume_shortcuts(&self) -> bool {
        self.page == MenuPage::Controls && self.controls_binding
    }

    pub fn close(&mut self) {
        self.visible = false;
    }

    fn play_scroll(&self) {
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

    fn base_layout(&self) -> (f32, f32) {
        if self.page == MenuPage::GameplayChangers {
            (150.0, 360.0)
        } else {
            (220.0, 260.0)
        }
    }

    fn rebuild_rows(&mut self) {
        self.rows = match self.page {
            MenuPage::Main | MenuPage::Controls | MenuPage::NoteColors => Vec::new(),
            MenuPage::Graphics => vec![
                SettingRow::toggle(
                    "Low Quality",
                    "If checked, disables some background details, decreases loading times and improves performance.",
                    BoolKey::LowQuality,
                ),
                SettingRow::toggle(
                    "Anti-Aliasing",
                    "If unchecked, disables anti-aliasing, increasing performance at the cost of sharper visuals.",
                    BoolKey::Antialiasing,
                ),
                SettingRow::toggle(
                    "Shaders",
                    "If unchecked, disables RGB note effects and other shader-based visual effects.",
                    BoolKey::Shaders,
                ),
                SettingRow::toggle(
                    "GPU Caching",
                    "Allows textures to be cached by the GPU.",
                    BoolKey::CacheOnGpu,
                ),
                SettingRow::toggle(
                    "Automatic Note Spawn Time",
                    "If checked, notes spawn based on the scroll speed instead of a fixed time.\nDisable this if you use Lua Extra Keys.",
                    BoolKey::DynamicSpawnTime,
                ),
                SettingRow::float(
                    "Note Spawn Time",
                    "How early notes appear when Automatic Note Spawn Time is off.",
                    FloatKey::NoteSpawnTime,
                    0.01,
                    10.0,
                    0.1,
                    2,
                    "X",
                ),
                SettingRow::choice(
                    "Resolution",
                    "Window resolution used by the game.",
                    StringKey::Resolution,
                    &RESOLUTION_CHOICES,
                ),
                SettingRow::toggle(
                    "Unlimited FPS",
                    "Uncaps the frame rate. This can increase CPU and GPU usage.",
                    BoolKey::UnlimitedFps,
                ),
                SettingRow::int(
                    "Framerate",
                    "Target frame rate used while Unlimited FPS is off.",
                    IntKey::Framerate,
                    60,
                    240,
                    5,
                    " FPS",
                ),
            ],
            MenuPage::Optimization => vec![
                SettingRow::toggle(
                    "Chars & BG",
                    "If unchecked, gameplay will only show the HUD.",
                    BoolKey::CharsAndBg,
                ),
                SettingRow::toggle(
                    "Light Opponent Strums",
                    "If this is unchecked, the Opponent strums won't light up when the Opponent hits a note.",
                    BoolKey::OpponentLightStrum,
                ),
                SettingRow::toggle(
                    "Light Botplay Strums",
                    "If this is unchecked, the Player strums won't light when Botplay is active.",
                    BoolKey::BotLightStrum,
                ),
                SettingRow::toggle(
                    "Light Player Strums",
                    "If this is unchecked, the player strums won't light up when you hit notes.",
                    BoolKey::PlayerLightStrum,
                ),
                SettingRow::toggle(
                    "Show Ratings",
                    "If unchecked, the game will not show a rating sprite when hitting a note.",
                    BoolKey::ShowRatings,
                ),
                SettingRow::toggle(
                    "Show Combo Numbers",
                    "If unchecked, the game will not show combo numbers when hitting a note.",
                    BoolKey::ShowComboNumbers,
                ),
                SettingRow::toggle(
                    "Show MS Popup",
                    "If checked, hitting a note will also show how late/early you hit it.",
                    BoolKey::ShowMs,
                ),
                SettingRow::toggle(
                    "Disable onSpawnNote Lua Calls",
                    "If checked, the game will not call onSpawnNote when a note is spawned.\nIf you have a script that uses that, maybe leave it on.",
                    BoolKey::NoSpawnFunc,
                ),
                SettingRow::toggle(
                    "Disable Hit Lua Calls",
                    "If checked, the game will not call note hit functions when a note is hit.",
                    BoolKey::NoHitFuncs,
                ),
                SettingRow::toggle(
                    "Even LESS Botplay Lag",
                    "Reduce Botplay lag even further by skipping its popups and hold splashes.",
                    BoolKey::LessBotLag,
                ),
                SettingRow::int(
                    "Max Rendered Notes",
                    "The max amount of notes that the game can render onscreen.\nTo remove this limit, set it to 0.",
                    IntKey::MaxNotes,
                    0,
                    99999,
                    1,
                    " Notes",
                ),
            ],
            MenuPage::GameRendering => vec![
                // JS Engine's Game Renderer menu is video capture. Rust Engine
                // only ships the 1.20.0 classic path (one screenshot per
                // frame), so its toggle doubles as the master switch instead
                // of requiring the unavailable FFmpeg pipe mode.
                SettingRow::toggle(
                    "Classic Rendering Mode",
                    "If checked, singleplayer gameplay is captured with the classic 1.20.0 screenshot renderer.\nFrames are saved inside assets/gameRenders.\nOnly works in singleplayer.",
                    BoolKey::ClassicRendering,
                ),
                SettingRow::int(
                    "Video Framerate",
                    "How many FPS the classic renderer should capture.\nWhile recording, each frame advances the song by exactly 1/FPS,\nso the screenshots always play back at this rate.",
                    IntKey::RenderFps,
                    1,
                    1000,
                    1,
                    " FPS",
                ),
                SettingRow::toggle(
                    "Lossless Screenshots",
                    "If checked, screenshots are saved as PNG.\nOtherwise, they are saved as JPEG.",
                    BoolKey::LosslessScreenshots,
                ),
                SettingRow::int(
                    "JPEG Quality",
                    "Quality used for JPEG screenshots.\nThe recommended value is 50.",
                    IntKey::JpegQuality,
                    1,
                    100,
                    1,
                    "",
                ),
                #[cfg(not(target_os = "android"))]
                SettingRow::action(
                    "Render Song Folder",
                    "Pick a folder and render every chart inside it, including nested modpack folders.\nUses the current Framerate, Lossless and JPEG Quality settings.\nClassic Rendering Mode does not need to be enabled for this button.",
                    ActionKey::RenderFolder,
                ),
            ],
            MenuPage::Visuals => {
                let mut rows = Vec::new();
                rows.push(SettingRow::choice(
                    "Note Color Style",
                    "How would you like your notes colored?",
                    StringKey::NoteColorStyle,
                    &NOTE_COLOR_STYLES,
                ));
                rows.push(SettingRow::float(
                    "Rainbow Note Shift Speed",
                    "Seconds per full Rainbow color cycle.\nOnly visible with the Rainbow note color style.",
                    FloatKey::RainbowTime,
                    0.01,
                    100.0,
                    0.01,
                    2,
                    "s",
                ));
                let mut rating_quotes = discover_rating_quotes();
                if !rating_quotes
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&self.data.rateNameStuff))
                {
                    rating_quotes.push(self.data.rateNameStuff.clone());
                }
                let mut rating_styles = discover_rating_styles();
                if !rating_styles
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&self.data.ratingType))
                {
                    rating_styles.push(self.data.ratingType.clone());
                }
                let mut menu_songs = discover_menu_songs();
                if !menu_songs
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&self.data.daMenuMusic))
                {
                    menu_songs.push(self.data.daMenuMusic.clone());
                }
                let mut notes = discover_note_skins();
                if !notes
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&self.data.noteSkin))
                {
                    notes.push(self.data.noteSkin.clone());
                }
                rows.push(SettingRow::choice(
                    "Note Skins:",
                    "Select your preferred note skin.",
                    StringKey::NoteSkin,
                    &notes.iter().map(String::as_str).collect::<Vec<_>>(),
                ));

                let mut splashes = discover_splash_skins();
                if !splashes
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&self.data.splashSkin))
                {
                    splashes.push(self.data.splashSkin.clone());
                }
                rows.push(SettingRow::choice(
                    "Note Splashes:",
                    "Select your preferred Note Splash variation.",
                    StringKey::SplashSkin,
                    &splashes.iter().map(String::as_str).collect::<Vec<_>>(),
                ));
                rows.push(SettingRow::float(
                    "Note Splash Opacity",
                    "How transparent the Note Splashes should be.",
                    FloatKey::SplashAlpha,
                    0.0,
                    1.0,
                    0.1,
                    1,
                    "%",
                ));
                rows.push(SettingRow::toggle(
                    "Note Splashes",
                    "If unchecked, hitting Sick! notes won't show particles.",
                    BoolKey::NoteSplashes,
                ));
                rows.push(SettingRow::toggle(
                    "Opponent Note Splashes",
                    "If checked, opponent note hits will show particles.",
                    BoolKey::OppNoteSplashes,
                ));
                rows.push(SettingRow::toggle(
                    "Show NPS",
                    "If checked, the game will show your current notes per second.",
                    BoolKey::ShowNps,
                ));
                rows.push(SettingRow::toggle(
                    "Show Combo",
                    "If checked, the game will show the combo word when you hit notes.",
                    BoolKey::ShowCombo,
                ));
                rows.push(SettingRow::toggle(
                    "Show Notes",
                    "If unchecked, moving notes become invisible but can still be played.",
                    BoolKey::ShowNotes,
                ));
                rows.push(SettingRow::float(
                    "Opponent Note Opacity",
                    "How visible opponent notes are while Middlescroll is enabled.",
                    FloatKey::OppNoteAlpha,
                    0.0,
                    1.0,
                    0.05,
                    2,
                    "%",
                ));
                rows.push(SettingRow::toggle(
                    "Show Rendered Notes",
                    "If checked, shows how many notes are currently rendered on screen.",
                    BoolKey::ShowRenderedNotes,
                ));
                rows.push(SettingRow::toggle(
                    "Botplay Watermark",
                    "If checked, the BOTPLAY watermark appears while Botplay is active.",
                    BoolKey::BotplayWatermark,
                ));
                rows.push(SettingRow::toggle(
                    "Botplay Text Fading",
                    "If checked, the BOTPLAY watermark fades in and out.",
                    BoolKey::BotplayTextFade,
                ));
                rows.push(SettingRow::toggle(
                    "Miss Rating",
                    "If checked, a MISS rating pops up when you miss a note.",
                    BoolKey::MissRating,
                ));
                rows.push(SettingRow::choice(
                    "Rating Quotes:",
                    "Choose which text list is used for the rating name.",
                    StringKey::RatingQuotes,
                    &rating_quotes.iter().map(String::as_str).collect::<Vec<_>>(),
                ));
                rows.push(SettingRow::toggle(
                    "Simple Rating Popups",
                    "If checked, ratings and combo use compact text instead of sprites.",
                    BoolKey::SimplePopups,
                ));
                rows.push(SettingRow::choice(
                    "Rating Style:",
                    "Choose the sprite style for rating and combo popups.",
                    StringKey::RatingType,
                    &rating_styles.iter().map(String::as_str).collect::<Vec<_>>(),
                ));
                rows.push(SettingRow::toggle(
                    "Disable Note RGB",
                    "Disables RGB recoloring for notes and note splashes. Sustain holds keep their original colors.",
                    BoolKey::DisableNoteRGB,
                ));
                rows.push(SettingRow::int(
                    "Splash Limit",
                    "Maximum Note Splashes per receptor. 0 disables the limit; when full, the oldest splash is removed.",
                    IntKey::SplashLimit,
                    0,
                    50,
                    1,
                    "",
                ));
                rows.push(SettingRow::int(
                    "Sustain Splash Limit",
                    "Maximum sustain splashes (hold covers) per receptor. 0 disables the limit; when full, the oldest is removed.",
                    IntKey::SustainSplashLimit,
                    0,
                    50,
                    1,
                    "",
                ));
                rows.push(SettingRow::toggle(
                    "Hide HUD",
                    "If checked, hides most HUD elements.",
                    BoolKey::HideHud,
                ));
                rows.push(SettingRow::choice(
                    "Time Bar:",
                    "Choose what the Time Bar displays.",
                    StringKey::TimeBarType,
                    &[
                        "Time Left",
                        "Time Elapsed",
                        "Song Name",
                        "Modern Time",
                        "Song Name + Time",
                        "Time Left (No Bar)",
                        "Time Elapsed (No Bar)",
                        "Modern Time (No Bar)",
                        "Disabled",
                    ],
                ));
                rows.push(SettingRow::toggle(
                    "Flashing Lights",
                    "Uncheck this if you're sensitive to flashing lights.",
                    BoolKey::Flashing,
                ));
                rows.push(SettingRow::toggle(
                    "Camera Zooms",
                    "If unchecked, the camera will not zoom in on beat hits.",
                    BoolKey::CameraZooms,
                ));
                rows.push(SettingRow::toggle(
                    "Score Text Grow on Hit",
                    "If unchecked, disables the score text growing when you hit a note.",
                    BoolKey::ScoreZoom,
                ));
                rows.push(SettingRow::choice(
                    "BF Icon Style:",
                    "How would you like your BF Icon to look like?",
                    StringKey::BfIconStyle,
                    &[
                        "Default",
                        "VS Nonsense V2",
                        "Leather Engine",
                        "Doki Doki+",
                        "Mic'd Up",
                        "FPS Plus",
                        "OS 'Engine'",
                    ],
                ));
                rows.push(SettingRow::choice(
                    "Health Bar Style:",
                    "How would you like your health bar to look?",
                    StringKey::HealthBarStyle,
                    &["Vanilla", "Dave Engine", "Doki Doki+"],
                ));
                rows.push(SettingRow::float(
                    "Health Bar Opacity",
                    "How transparent the health bar and icons should be.",
                    FloatKey::HealthBarAlpha,
                    0.0,
                    1.0,
                    0.1,
                    0,
                    "%",
                ));
                rows.push(SettingRow::toggle(
                    "Health Tweening",
                    "If checked, the health bar adjusts smoothly instead of instantly.",
                    BoolKey::SmoothHealth,
                ));
                rows.push(SettingRow::toggle(
                    "FPS Counter",
                    "If unchecked, hides the FPS counter.",
                    BoolKey::ShowFps,
                ));
                rows.push(SettingRow::int(
                    "FPS Update Frequency",
                    "How many frames the FPS counter waits before refreshing. 1 updates every frame.",
                    IntKey::FpsRate,
                    1,
                    1000,
                    1,
                    " frames",
                ));
                rows.push(SettingRow::toggle(
                    "Memory Counter",
                    "If unchecked, hides the memory used by Rust Engine.",
                    BoolKey::ShowMemory,
                ));
                rows.push(SettingRow::toggle(
                    "Show Peak RAM",
                    "If checked, the memory counter also shows the highest RAM usage this session.",
                    BoolKey::ShowMaxRam,
                ));
                rows.push(SettingRow::toggle(
                    "Show Debug Info",
                    "If checked, the performance overlay also shows frame time and screen size.",
                    BoolKey::DebugInfo,
                ));
                rows.push(SettingRow::choice(
                    "Pause Music:",
                    "Choose the song for the Pause Screen.",
                    StringKey::PauseMusic,
                    &["None", "Tea Time"],
                ));
                rows.push(SettingRow::choice(
                    "Menu Song:",
                    "Choose the song that plays in the menus.",
                    StringKey::MenuSong,
                    &menu_songs.iter().map(String::as_str).collect::<Vec<_>>(),
                ));
                rows.push(SettingRow::toggle(
                    "Combo Stacking",
                    "If unchecked, ratings and combo will not stack, saving memory and making them easier to read.",
                    BoolKey::ComboStacking,
                ));
                rows
            }
            #[cfg(feature = "mobile-controls")]
            MenuPage::MobileControls => vec![
                SettingRow::int(
                    "Control Layout",
                    "Choose Psych Mobile's virtual-pad arrangement.",
                    IntKey::MobileControlsMode,
                    0,
                    5,
                    1,
                    "",
                ),
                SettingRow::toggle(
                    "Space Extend",
                    "Add a dedicated Space button to virtual pad / hitbox controls.",
                    BoolKey::MobileSpaceExtend,
                ),
                SettingRow::toggle(
                    "Shift Extend",
                    "Add a dedicated Shift button to virtual pad / hitbox controls.",
                    BoolKey::MobileShiftExtend,
                ),
                SettingRow::toggle(
                    "Preview on Desktop",
                    "Show the mobile controls on Windows/Linux so the layout can be tested without an Android device.",
                    BoolKey::MobilePreview,
                ),
                SettingRow::choice(
                    "Extend Location",
                    "Choose where extra Hitbox controls are placed.",
                    StringKey::HitboxLocation,
                    &["Bottom", "Middle", "Top"],
                ),
                SettingRow::float(
                    "Hitbox Alpha",
                    "Opacity of a Hitbox area while a finger is touching it.",
                    FloatKey::MobileHitboxAlpha,
                    0.0,
                    1.0,
                    0.1,
                    1,
                    "",
                ),
                SettingRow::float(
                    "VirtualPad Alpha",
                    "Opacity of the Android virtual-pad buttons.",
                    FloatKey::MobilePadAlpha,
                    0.1,
                    1.0,
                    0.01,
                    2,
                    "",
                ),
                SettingRow::action(
                    "Edit Button Layout",
                    "Drag the four arrows and the Space / Shift buttons to position them.",
                    ActionKey::EditMobileLayout,
                ),
            ],
            MenuPage::Gameplay => vec![
                SettingRow::toggle(
                    "Downscroll",
                    "If checked, notes go Down instead of Up.",
                    BoolKey::DownScroll,
                ),
                SettingRow::toggle(
                    "Middlescroll",
                    "If checked, your notes get centered.",
                    BoolKey::MiddleScroll,
                ),
                SettingRow::toggle(
                    "Opponent Notes",
                    "If unchecked, opponent notes are hidden.",
                    BoolKey::OpponentStrums,
                ),
                SettingRow::toggle(
                    "Ghost Tapping",
                    "If checked, pressing keys while no notes are hittable does not count as a miss.",
                    BoolKey::GhostTapping,
                ),
                SettingRow::toggle(
                    "Auto Pause",
                    "If checked, the game pauses when its window loses focus.",
                    BoolKey::AutoPause,
                ),
                SettingRow::toggle(
                    "Disable Reset Button",
                    "If checked, pressing Reset will do nothing.",
                    BoolKey::NoReset,
                ),
                SettingRow::toggle(
                    "Sustains as One Note",
                    "If checked, hold notes count as one hit/miss instead of judging every sustain tick.",
                    BoolKey::GuitarHeroSustains,
                ),
                SettingRow::float(
                    "Hitsound Volume",
                    "Volume of the tick sound when a note is hit.",
                    FloatKey::HitsoundVolume,
                    0.0,
                    1.0,
                    0.1,
                    2,
                    "%",
                ),
                SettingRow::choice(
                    "Hitsound:",
                    "What type of hitsound would you like?",
                    StringKey::HitsoundType,
                    &hitsound_choices(&self.data.hitsoundType)
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>(),
                ),
                SettingRow::int(
                    "Rating Offset",
                    "Changes how late or early you have to hit for a Sick. Higher values mean later.",
                    IntKey::RatingOffset,
                    -30,
                    30,
                    1,
                    " ms",
                ),
                SettingRow::float(
                    "Sick! Hit Window",
                    "Amount of time you have for hitting a Sick, in milliseconds.",
                    FloatKey::SickWindow,
                    15.0,
                    45.0,
                    0.1,
                    1,
                    " ms",
                ),
                SettingRow::float(
                    "Good Hit Window",
                    "Amount of time you have for hitting a Good, in milliseconds.",
                    FloatKey::GoodWindow,
                    15.0,
                    90.0,
                    0.1,
                    1,
                    " ms",
                ),
                SettingRow::float(
                    "Bad Hit Window",
                    "Amount of time you have for hitting a Bad, in milliseconds.",
                    FloatKey::BadWindow,
                    15.0,
                    135.0,
                    0.1,
                    1,
                    " ms",
                ),
                SettingRow::float(
                    "Safe Frames",
                    "Changes how many frames you have for hitting a note early or late.",
                    FloatKey::SafeFrames,
                    2.0,
                    10.0,
                    0.1,
                    1,
                    "",
                ),
            ],
            MenuPage::GameplayChangers => {
                let max_scroll = if self.data.scrolltype == "constant" {
                    6.0
                } else {
                    3.0
                };
                vec![
                    SettingRow::choice(
                        "Scroll Type",
                        "multiplicative or constant scroll speed.",
                        StringKey::ScrollType,
                        &["multiplicative", "constant"],
                    ),
                    SettingRow::float_with_hold(
                        "Scroll Speed",
                        "Changes how fast notes scroll.",
                        FloatKey::ScrollSpeed,
                        0.35,
                        max_scroll,
                        0.05,
                        2,
                        if self.data.scrolltype == "constant" {
                            ""
                        } else {
                            "X"
                        },
                        2.0,
                    ),
                    SettingRow::float_with_hold(
                        "Playback Rate",
                        "Changes the playback speed of the song, note timing, and audio.",
                        FloatKey::SongSpeed,
                        0.5,
                        3.0,
                        0.05,
                        2,
                        "X",
                        2.0,
                    ),
                    SettingRow::float_with_hold(
                        "Health Gain Multiplier",
                        "Changes how much health you gain from hitting notes.",
                        FloatKey::HealthGain,
                        0.0,
                        5.0,
                        0.1,
                        1,
                        "X",
                        2.5,
                    ),
                    SettingRow::float_with_hold(
                        "Health Loss Multiplier",
                        "Changes how much health you lose from misses and hazards.",
                        FloatKey::HealthLoss,
                        0.5,
                        5.0,
                        0.1,
                        1,
                        "X",
                        2.5,
                    ),
                    SettingRow::toggle(
                        "Instakill on Miss",
                        "If checked, missing a note will kill you instantly.",
                        BoolKey::Instakill,
                    ),
                    SettingRow::toggle(
                        "Practice Mode",
                        "If checked, you cannot die. The song will not end from low health.",
                        BoolKey::Practice,
                    ),
                    SettingRow::toggle(
                        "Botplay",
                        "If checked, the player side will be played automatically.",
                        BoolKey::Botplay,
                    ),
                    SettingRow::toggle(
                        "Play as Opponent",
                        "If checked, you play the opponent side while your side is autoplayed.",
                        BoolKey::OpponentPlay,
                    ),
                    SettingRow::toggle(
                        "Opponent Health Drain",
                        "If checked, opponent notes drain your health.",
                        BoolKey::OpponentDrain,
                    ),
                    SettingRow::float_with_hold(
                        "Health Drain Level",
                        "Multiplies how much health opponent notes drain.",
                        FloatKey::DrainLevel,
                        0.0,
                        10.0,
                        0.1,
                        1,
                        "X",
                        2.0,
                    ),
                ]
            }
            MenuPage::Delay => {
                if self.delay_combo_mode {
                    vec![
                        SettingRow::int(
                            "Rating X Offset",
                            "Move the rating popup horizontally. Use left/right to adjust.",
                            IntKey::ComboOffset(0),
                            -300,
                            300,
                            1,
                            " px",
                        ),
                        SettingRow::int(
                            "Rating Y Offset",
                            "Move the rating popup vertically. Use left/right to adjust.",
                            IntKey::ComboOffset(1),
                            -300,
                            300,
                            1,
                            " px",
                        ),
                        SettingRow::int(
                            "Numbers X Offset",
                            "Move the combo numbers horizontally. Use left/right to adjust.",
                            IntKey::ComboOffset(2),
                            -300,
                            300,
                            1,
                            " px",
                        ),
                        SettingRow::int(
                            "Numbers Y Offset",
                            "Move the combo numbers vertically. Use left/right to adjust.",
                            IntKey::ComboOffset(3),
                            -300,
                            300,
                            1,
                            " px",
                        ),
                    ]
                } else {
                    vec![SettingRow::int(
                        "Note/Beat Delay",
                        "Adjust the audio timing offset in milliseconds. Positive values make notes register later.",
                        IntKey::NoteOffset,
                        -500,
                        500,
                        1,
                        " ms",
                    )]
                }
            }
        };

        self.selected = self.selected.min(self.rows.len().saturating_sub(1));
        self.rebuild_row_runtime();
    }

    fn rebuild_row_runtime(&mut self) {
        let (base_x, base_y) = self.base_layout();
        self.row_positions.clear();
        self.checkboxes.clear();

        for (index, row) in self.rows.iter().enumerate() {
            let bool_row = matches!(row.value, SettingValue::Bool(_));
            let x = base_x
                + index as f32 * PSYCH_MENU_SPACING_X
                + if self.page == MenuPage::GameplayChangers && bool_row {
                    60.0
                } else {
                    0.0
                };
            let y = base_y + index as f32 * PSYCH_MENU_SPACING_Y;
            self.row_positions.push(vec2(x, y));

            let visual = match row.value {
                SettingValue::Bool(key) => Some(CheckboxVisual::new(self.read_bool(key))),
                _ => None,
            };
            self.checkboxes.push(visual);
        }
    }

    fn update_main_scroll(&mut self, elapsed: f32) {
        if self.page != MenuPage::Main {
            return;
        }
        let target = main_menu_scroll_target(self.selected);
        let lerp = (elapsed.max(0.0) * MAIN_PAGE_CAMERA_LERP).clamp(0.0, 1.0);
        self.main_scroll += (target - self.main_scroll) * lerp;
    }

    fn update_row_positions(&mut self, elapsed: f32) {
        if self.page == MenuPage::Main {
            return;
        }
        let (base_x, base_y) = self.base_layout();
        let lerp = (-elapsed.max(0.0) * PSYCH_MENU_LERP).exp();
        for (index, position) in self.row_positions.iter_mut().enumerate() {
            let bool_row = matches!(self.rows[index].value, SettingValue::Bool(_));
            let x_base = base_x
                + if self.page == MenuPage::GameplayChangers && bool_row {
                    60.0
                } else {
                    0.0
                };
            let target_relative = index as f32 - self.selected as f32;
            let target = vec2(
                x_base + target_relative * PSYCH_MENU_SPACING_X,
                base_y + target_relative * PSYCH_MENU_SPACING_Y,
            );
            position.x = target.x + (position.x - target.x) * lerp;
            position.y = target.y + (position.y - target.y) * lerp;
        }

        if let Some(atlas) = self.checkbox_atlas.as_ref() {
            for checkbox in self.checkboxes.iter_mut().flatten() {
                checkbox.update(elapsed, atlas);
            }
        }
    }

    fn change_selection(&mut self, direction: i32) {
        let length = self.rows.len();
        if length == 0 {
            return;
        }
        self.selected = (self.selected as i32 + direction).rem_euclid(length as i32) as usize;
        self.hold_time = 0.0;
        self.play_scroll();
    }

    fn current_row(&self) -> Option<&SettingRow> {
        self.rows.get(self.selected)
    }

    fn read_bool(&self, key: BoolKey) -> bool {
        match key {
            BoolKey::LowQuality => self.data.lowQuality,
            BoolKey::Antialiasing => self.data.antialiasing,
            BoolKey::Shaders => self.data.shaders,
            BoolKey::CacheOnGpu => self.data.cacheOnGPU,
            BoolKey::DynamicSpawnTime => self.data.dynamicSpawnTime,
            BoolKey::HideHud => self.data.hideHud,
            BoolKey::DisableNoteRGB => self.data.disableNoteRGB,
            BoolKey::NoteSplashes => self.data.noteSplashes,
            BoolKey::OppNoteSplashes => self.data.oppNoteSplashes,
            BoolKey::ShowNps => self.data.showNPS,
            BoolKey::ShowCombo => self.data.showCombo,
            BoolKey::ShowComboNumbers => self.data.showComboNum,
            BoolKey::ShowRatings => self.data.showRating,
            BoolKey::ShowNotes => self.data.showNotes,
            BoolKey::ShowRenderedNotes => self.data.showRenderedNotes,
            BoolKey::CharsAndBg => self.data.charsAndBG,
            BoolKey::OpponentLightStrum => self.data.opponentLightStrum,
            BoolKey::BotLightStrum => self.data.botLightStrum,
            BoolKey::PlayerLightStrum => self.data.playerLightStrum,
            BoolKey::ShowMs => self.data.showMS,
            BoolKey::NoSpawnFunc => self.data.noSpawnFunc,
            BoolKey::NoHitFuncs => self.data.noHitFuncs,
            BoolKey::LessBotLag => self.data.lessBotLag,
            BoolKey::ClassicRendering => self.data.ffmpegMode,
            BoolKey::LosslessScreenshots => self.data.lossless,
            BoolKey::BotplayWatermark => self.data.botplayWatermark,
            BoolKey::BotplayTextFade => self.data.botTxtFade,
            BoolKey::MissRating => self.data.missRating,
            BoolKey::SimplePopups => self.data.simplePopups,
            BoolKey::Flashing => self.data.flashing,
            BoolKey::CameraZooms => self.data.camZooms,
            BoolKey::ScoreZoom => self.data.scoreZoom,
            BoolKey::ShowFps => self.data.showFPS,
            BoolKey::ShowMemory => self.data.showMemory,
            BoolKey::ShowMaxRam => self.data.showMaxRam,
            BoolKey::DebugInfo => self.data.debugInfo,
            BoolKey::SmoothHealth => self.data.smoothHealth,
            BoolKey::UnlimitedFps => self.data.unlimitedFPS,
            BoolKey::ComboStacking => self.data.comboStacking,
            BoolKey::DownScroll => self.data.downScroll,
            BoolKey::MiddleScroll => self.data.middleScroll,
            BoolKey::OpponentStrums => self.data.opponentStrums,
            BoolKey::GhostTapping => self.data.ghostTapping,
            BoolKey::AutoPause => self.data.autoPause,
            BoolKey::NoReset => self.data.noReset,
            BoolKey::GuitarHeroSustains => self.data.guitarHeroSustains,
            BoolKey::Instakill => self.data.instakill,
            BoolKey::Practice => self.data.practice,
            BoolKey::Botplay => self.data.botplay,
            BoolKey::OpponentPlay => self.data.opponentplay,
            BoolKey::OpponentDrain => self.data.opponentDrain,
            #[cfg(feature = "mobile-controls")]
            BoolKey::MobileSpaceExtend => self.data.spaceExtend,
            #[cfg(feature = "mobile-controls")]
            BoolKey::MobileShiftExtend => self.data.shiftExtend,
            #[cfg(feature = "mobile-controls")]
            BoolKey::MobilePreview => self.data.mobileControlsPreview,
        }
    }

    fn write_bool(&mut self, key: BoolKey, value: bool) {
        match key {
            BoolKey::LowQuality => self.data.lowQuality = value,
            BoolKey::Antialiasing => self.data.antialiasing = value,
            BoolKey::Shaders => self.data.shaders = value,
            BoolKey::CacheOnGpu => self.data.cacheOnGPU = value,
            BoolKey::DynamicSpawnTime => self.data.dynamicSpawnTime = value,
            BoolKey::HideHud => self.data.hideHud = value,
            BoolKey::DisableNoteRGB => self.data.disableNoteRGB = value,
            BoolKey::NoteSplashes => self.data.noteSplashes = value,
            BoolKey::OppNoteSplashes => self.data.oppNoteSplashes = value,
            BoolKey::ShowNps => self.data.showNPS = value,
            BoolKey::ShowCombo => self.data.showCombo = value,
            BoolKey::ShowComboNumbers => self.data.showComboNum = value,
            BoolKey::ShowRatings => self.data.showRating = value,
            BoolKey::ShowNotes => self.data.showNotes = value,
            BoolKey::ShowRenderedNotes => self.data.showRenderedNotes = value,
            BoolKey::CharsAndBg => self.data.charsAndBG = value,
            BoolKey::OpponentLightStrum => self.data.opponentLightStrum = value,
            BoolKey::BotLightStrum => self.data.botLightStrum = value,
            BoolKey::PlayerLightStrum => self.data.playerLightStrum = value,
            BoolKey::ShowMs => self.data.showMS = value,
            BoolKey::NoSpawnFunc => self.data.noSpawnFunc = value,
            BoolKey::NoHitFuncs => self.data.noHitFuncs = value,
            BoolKey::LessBotLag => self.data.lessBotLag = value,
            BoolKey::ClassicRendering => self.data.ffmpegMode = value,
            BoolKey::LosslessScreenshots => self.data.lossless = value,
            BoolKey::BotplayWatermark => self.data.botplayWatermark = value,
            BoolKey::BotplayTextFade => self.data.botTxtFade = value,
            BoolKey::MissRating => self.data.missRating = value,
            BoolKey::SimplePopups => self.data.simplePopups = value,
            BoolKey::Flashing => self.data.flashing = value,
            BoolKey::CameraZooms => self.data.camZooms = value,
            BoolKey::ScoreZoom => self.data.scoreZoom = value,
            BoolKey::ShowFps => self.data.showFPS = value,
            BoolKey::ShowMemory => self.data.showMemory = value,
            BoolKey::ShowMaxRam => self.data.showMaxRam = value,
            BoolKey::DebugInfo => self.data.debugInfo = value,
            BoolKey::SmoothHealth => self.data.smoothHealth = value,
            BoolKey::UnlimitedFps => self.data.unlimitedFPS = value,
            BoolKey::ComboStacking => self.data.comboStacking = value,
            BoolKey::DownScroll => self.data.downScroll = value,
            BoolKey::MiddleScroll => self.data.middleScroll = value,
            BoolKey::OpponentStrums => self.data.opponentStrums = value,
            BoolKey::GhostTapping => self.data.ghostTapping = value,
            BoolKey::AutoPause => self.data.autoPause = value,
            BoolKey::NoReset => self.data.noReset = value,
            BoolKey::GuitarHeroSustains => self.data.guitarHeroSustains = value,
            BoolKey::Instakill => self.data.instakill = value,
            BoolKey::Practice => self.data.practice = value,
            BoolKey::Botplay => self.data.botplay = value,
            BoolKey::OpponentPlay => self.data.opponentplay = value,
            BoolKey::OpponentDrain => self.data.opponentDrain = value,
            #[cfg(feature = "mobile-controls")]
            BoolKey::MobileSpaceExtend => self.data.spaceExtend = value,
            #[cfg(feature = "mobile-controls")]
            BoolKey::MobileShiftExtend => self.data.shiftExtend = value,
            #[cfg(feature = "mobile-controls")]
            BoolKey::MobilePreview => self.data.mobileControlsPreview = value,
        }
    }

    fn toggle_bool(&mut self, key: BoolKey) {
        self.write_bool(key, !self.read_bool(key));
        let checked = self.read_bool(key);
        if let Some(checkbox) = self
            .checkboxes
            .get_mut(self.selected)
            .and_then(Option::as_mut)
        {
            checkbox.set_value(checked);
        }
        self.play_scroll();
    }

    fn read_float(&self, key: FloatKey) -> f32 {
        match key {
            FloatKey::SplashAlpha => self.data.splashAlpha,
            FloatKey::HealthBarAlpha => self.data.healthBarAlpha,
            FloatKey::OppNoteAlpha => self.data.oppNoteAlpha,
            FloatKey::HitsoundVolume => self.data.hitsoundVolume,
            FloatKey::NoteSpawnTime => self.data.noteSpawnTime,
            FloatKey::RainbowTime => self.data.rainbowTime,
            #[cfg(feature = "mobile-controls")]
            FloatKey::MobileHitboxAlpha => self.data.hitboxalpha,
            #[cfg(feature = "mobile-controls")]
            FloatKey::MobilePadAlpha => self.data.VirtualPadAlpha,
            FloatKey::SickWindow => self.data.sickWindow,
            FloatKey::GoodWindow => self.data.goodWindow,
            FloatKey::BadWindow => self.data.badWindow,
            FloatKey::SafeFrames => self.data.safeFrames,
            FloatKey::ScrollSpeed => self.data.scrollspeed,
            FloatKey::SongSpeed => self.data.songspeed,
            FloatKey::HealthGain => self.data.healthgain,
            FloatKey::HealthLoss => self.data.healthloss,
            FloatKey::DrainLevel => self.data.drainLevel,
        }
    }

    fn write_float(&mut self, key: FloatKey, value: f32) {
        match key {
            FloatKey::SplashAlpha => self.data.splashAlpha = value,
            FloatKey::HealthBarAlpha => self.data.healthBarAlpha = value,
            FloatKey::OppNoteAlpha => self.data.oppNoteAlpha = value.clamp(0.0, 1.0),
            FloatKey::HitsoundVolume => self.data.hitsoundVolume = value,
            FloatKey::NoteSpawnTime => self.data.noteSpawnTime = value,
            FloatKey::RainbowTime => self.data.rainbowTime = value,
            #[cfg(feature = "mobile-controls")]
            FloatKey::MobileHitboxAlpha => self.data.hitboxalpha = value,
            #[cfg(feature = "mobile-controls")]
            FloatKey::MobilePadAlpha => self.data.VirtualPadAlpha = value,
            FloatKey::SickWindow => self.data.sickWindow = value,
            FloatKey::GoodWindow => self.data.goodWindow = value,
            FloatKey::BadWindow => self.data.badWindow = value,
            FloatKey::SafeFrames => self.data.safeFrames = value,
            FloatKey::ScrollSpeed => self.data.scrollspeed = value,
            FloatKey::SongSpeed => self.data.songspeed = value,
            FloatKey::HealthGain => self.data.healthgain = value,
            FloatKey::HealthLoss => self.data.healthloss = value,
            FloatKey::DrainLevel => self.data.drainLevel = value,
        }
    }

    fn read_int(&self, key: IntKey) -> i32 {
        match key {
            IntKey::Framerate => self.data.framerate,
            IntKey::FpsRate => self.data.fpsRate,
            IntKey::MaxNotes => self.data.maxNotes,
            IntKey::RenderFps => self.data.targetFPS,
            IntKey::JpegQuality => self.data.quality,
            #[cfg(feature = "mobile-controls")]
            IntKey::MobileControlsMode => self.data.mobileControlsMode as i32,
            IntKey::RatingOffset => self.data.ratingOffset.round() as i32,
            IntKey::NoteOffset => self.data.noteOffset.round() as i32,
            IntKey::SplashLimit => self.data.splashLimit,
            IntKey::SustainSplashLimit => self.data.sustainSplashLimit,
            IntKey::ComboOffset(index) => self.data.comboOffset.get(index).copied().unwrap_or(0),
        }
    }

    fn write_int(&mut self, key: IntKey, value: i32) {
        match key {
            IntKey::Framerate => self.data.framerate = value,
            IntKey::FpsRate => self.data.fpsRate = value.clamp(1, 1000),
            IntKey::MaxNotes => self.data.maxNotes = value.clamp(0, 99999),
            IntKey::RenderFps => self.data.targetFPS = value.clamp(1, 1000),
            IntKey::JpegQuality => self.data.quality = value.clamp(1, 100),
            #[cfg(feature = "mobile-controls")]
            IntKey::MobileControlsMode => self.data.mobileControlsMode = value.clamp(0, 5) as u8,
            IntKey::RatingOffset => self.data.ratingOffset = value as f32,
            IntKey::NoteOffset => self.data.noteOffset = value as f32,
            IntKey::SplashLimit => self.data.splashLimit = value.clamp(0, 50),
            IntKey::SustainSplashLimit => self.data.sustainSplashLimit = value.clamp(0, 50),
            IntKey::ComboOffset(index) => {
                if let Some(offset) = self.data.comboOffset.get_mut(index) {
                    *offset = value;
                }
            }
        }
    }

    fn read_string(&self, key: StringKey) -> String {
        match key {
            StringKey::NoteSkin => self.data.noteSkin.clone(),
            StringKey::SplashSkin => self.data.splashSkin.clone(),
            StringKey::HitsoundType => self.data.hitsoundType.clone(),
            StringKey::NoteColorStyle => self.data.noteColorStyle.clone(),
            StringKey::Resolution => self.data.resolution.clone(),
            StringKey::TimeBarType => self.data.timeBarType.clone(),
            StringKey::PauseMusic => self.data.pauseMusic.clone(),
            StringKey::RatingType => self.data.ratingType.clone(),
            StringKey::RatingQuotes => self.data.rateNameStuff.clone(),
            StringKey::MenuSong => self.data.daMenuMusic.clone(),
            StringKey::BfIconStyle => self.data.bfIconStyle.clone(),
            StringKey::HealthBarStyle => self.data.healthBarStyle.clone(),
            StringKey::ScrollType => self.data.scrolltype.clone(),
            #[cfg(feature = "mobile-controls")]
            StringKey::HitboxLocation => self.data.hitboxLocation.clone(),
        }
    }

    fn write_string(&mut self, key: StringKey, value: String) {
        match key {
            StringKey::NoteSkin => self.data.noteSkin = value,
            StringKey::SplashSkin => self.data.splashSkin = value,
            StringKey::HitsoundType => self.data.hitsoundType = value,
            StringKey::NoteColorStyle => self.data.noteColorStyle = value,
            StringKey::Resolution => {
                if let Some((width, height)) = crate::states::client_prefs::parse_resolution(&value)
                {
                    request_new_screen_size(width as f32, height as f32);
                }
                self.data.resolution = value;
            }
            StringKey::TimeBarType => self.data.timeBarType = value,
            StringKey::PauseMusic => self.data.pauseMusic = value,
            StringKey::RatingType => self.data.ratingType = value,
            StringKey::RatingQuotes => self.data.rateNameStuff = value,
            StringKey::MenuSong => self.data.daMenuMusic = value,
            StringKey::BfIconStyle => self.data.bfIconStyle = value,
            StringKey::HealthBarStyle => self.data.healthBarStyle = value,
            #[cfg(feature = "mobile-controls")]
            StringKey::HitboxLocation => self.data.hitboxLocation = value,
            StringKey::ScrollType => {
                self.data.scrolltype = value;
                let max = if self.data.scrolltype == "constant" {
                    6.0
                } else {
                    3.0
                };
                self.data.scrollspeed = self.data.scrollspeed.clamp(0.35, max);
                self.refresh_scroll_speed_row();
            }
        }
    }

    fn refresh_scroll_speed_row(&mut self) {
        if self.page != MenuPage::GameplayChangers || self.rows.len() < 2 {
            return;
        }
        let max = if self.data.scrolltype == "constant" {
            6.0
        } else {
            3.0
        };
        let suffix = if self.data.scrolltype == "constant" {
            ""
        } else {
            "X"
        };
        self.rows[1].value = SettingValue::Float {
            key: FloatKey::ScrollSpeed,
            min: 0.35,
            max,
            step: 0.05,
            decimals: 2,
            suffix,
            hold_speed: 2.0,
        };
    }

    fn effective_float_bounds(&self, key: FloatKey, min: f32, max: f32) -> (f32, f32) {
        if key == FloatKey::ScrollSpeed {
            (
                min,
                if self.data.scrolltype == "constant" {
                    6.0
                } else {
                    3.0
                },
            )
        } else {
            (min, max)
        }
    }

    fn display_value(&self, value: &SettingValue) -> String {
        match value {
            SettingValue::Bool(key) => {
                if self.read_bool(*key) {
                    "ON".to_string()
                } else {
                    "OFF".to_string()
                }
            }
            SettingValue::Float {
                key,
                decimals,
                suffix,
                ..
            } => {
                let current = self.read_float(*key);
                if *key == FloatKey::ScrollSpeed {
                    let number = psych_number(current, 2);
                    if self.data.scrolltype == "constant" {
                        number
                    } else {
                        format!("{number}X")
                    }
                } else if *suffix == "%" {
                    format!("{:.0}%", current * 100.0)
                } else {
                    format!("{}{}", psych_number(current, *decimals), suffix)
                }
            }
            SettingValue::Int { key, suffix, .. } => {
                if *key == IntKey::Framerate && self.data.unlimitedFPS {
                    "UNLIMITED".to_string()
                } else {
                    #[cfg(feature = "mobile-controls")]
                    if *key == IntKey::MobileControlsMode {
                        return [
                            "PAD-RIGHT",
                            "PAD-LEFT",
                            "PAD-CUSTOM",
                            "DUO",
                            "HITBOX",
                            "KEYBOARD",
                        ]
                        .get(self.data.mobileControlsMode as usize)
                        .unwrap_or(&"PAD-RIGHT")
                        .to_string();
                    }
                    format!("{}{suffix}", self.read_int(*key))
                }
            }
            SettingValue::Choice { key, choices } => {
                let current = self.read_string(*key);
                let selected = choices
                    .iter()
                    .find(|choice| choice.eq_ignore_ascii_case(&current))
                    .cloned()
                    .unwrap_or(current);
                if matches!(*key, StringKey::NoteSkin) {
                    note_skin_display_name(&selected)
                } else {
                    selected
                }
            }
            SettingValue::Action(_) => "OPEN".to_string(),
        }
    }

    fn adjust_row_once(&mut self, direction: i32) {
        let Some(value) = self.rows.get(self.selected).map(|row| row.value.clone()) else {
            return;
        };

        match value {
            SettingValue::Bool(_) => {}
            SettingValue::Float {
                key,
                min,
                max,
                step,
                decimals,
                ..
            } => {
                let (min, max) = self.effective_float_bounds(key, min, max);
                let next =
                    stepped_float_value(self.read_float(key), direction, step, decimals, min, max);
                self.write_float(key, next);
            }
            SettingValue::Int {
                key,
                min,
                max,
                step,
                ..
            } => {
                let next = self.read_int(key) + step * direction;
                self.write_int(key, next.clamp(min, max));
            }
            SettingValue::Choice { key, choices } => {
                if choices.is_empty() {
                    return;
                }
                let current = self.read_string(key);
                let index = choices
                    .iter()
                    .position(|choice| choice.eq_ignore_ascii_case(&current))
                    .unwrap_or(0);
                let next = (index as i32 + direction).rem_euclid(choices.len() as i32) as usize;
                if let Some(value) = choices.get(next) {
                    self.write_string(key, value.clone());
                }
            }
            SettingValue::Action(_) => {}
        }
        self.play_scroll();
    }

    fn adjust_row_while_held(&mut self, direction: i32, elapsed: f32) {
        let Some(value) = self.rows.get(self.selected).map(|row| row.value.clone()) else {
            return;
        };
        match value {
            SettingValue::Float {
                key,
                min,
                max,
                step,
                decimals,
                hold_speed,
                ..
            } if hold_speed > 0.0 => {
                let (min, max) = self.effective_float_bounds(key, min, max);
                self.hold_value = (self.hold_value
                    + hold_speed * elapsed.max(0.0) * direction as f32)
                    .clamp(min, max);

                // Psych rounds the held value to the next step in the held direction.
                let steps = self.hold_value / step;
                let snapped = if direction > 0 {
                    steps.ceil() * step
                } else {
                    steps.floor() * step
                };
                let precision = 10_f32.powi(decimals as i32);
                self.write_float(
                    key,
                    (snapped.clamp(min, max) * precision).round() / precision,
                );
            }
            SettingValue::Int {
                key,
                min,
                max,
                step,
                ..
            } => {
                self.hold_value += (step as f32) * 50.0 * elapsed.max(0.0) * direction as f32;
                self.write_int(key, (self.hold_value.round() as i32).clamp(min, max));
            }
            _ => {}
        }
    }

    fn reset_current(&mut self) {
        let Some(value) = self.rows.get(self.selected).map(|row| row.value.clone()) else {
            return;
        };
        let defaults = ClientPrefsData::default();
        match value {
            SettingValue::Bool(key) => {
                let default = Self::default_bool(&defaults, key);
                self.write_bool(key, default);
                if let Some(checkbox) = self
                    .checkboxes
                    .get_mut(self.selected)
                    .and_then(Option::as_mut)
                {
                    checkbox.set_value(default);
                }
            }
            SettingValue::Float { key, .. } => {
                self.write_float(key, Self::default_float(&defaults, key));
            }
            SettingValue::Int { key, .. } => {
                self.write_int(key, Self::default_int(&defaults, key));
            }
            SettingValue::Choice { key, choices } => {
                let default = match key {
                    StringKey::NoteSkin => defaults.noteSkin,
                    StringKey::SplashSkin => defaults.splashSkin,
                    StringKey::HitsoundType => defaults.hitsoundType,
                    StringKey::NoteColorStyle => defaults.noteColorStyle,
                    StringKey::Resolution => defaults.resolution,
                    StringKey::TimeBarType => defaults.timeBarType,
                    StringKey::PauseMusic => defaults.pauseMusic,
                    StringKey::RatingType => defaults.ratingType,
                    StringKey::RatingQuotes => defaults.rateNameStuff,
                    StringKey::MenuSong => defaults.daMenuMusic,
                    StringKey::BfIconStyle => defaults.bfIconStyle,
                    StringKey::HealthBarStyle => defaults.healthBarStyle,
                    StringKey::ScrollType => defaults.scrolltype,
                    #[cfg(feature = "mobile-controls")]
                    StringKey::HitboxLocation => defaults.hitboxLocation,
                };
                if choices
                    .iter()
                    .any(|choice| choice.eq_ignore_ascii_case(&default))
                {
                    self.write_string(key, default);
                }
            }
            SettingValue::Action(_) => {}
        }
        self.play_cancel();
    }

    fn default_bool(data: &ClientPrefsData, key: BoolKey) -> bool {
        match key {
            BoolKey::LowQuality => data.lowQuality,
            BoolKey::Antialiasing => data.antialiasing,
            BoolKey::Shaders => data.shaders,
            BoolKey::CacheOnGpu => data.cacheOnGPU,
            BoolKey::DynamicSpawnTime => data.dynamicSpawnTime,
            BoolKey::HideHud => data.hideHud,
            BoolKey::DisableNoteRGB => data.disableNoteRGB,
            BoolKey::NoteSplashes => data.noteSplashes,
            BoolKey::OppNoteSplashes => data.oppNoteSplashes,
            BoolKey::ShowNps => data.showNPS,
            BoolKey::ShowCombo => data.showCombo,
            BoolKey::ShowComboNumbers => data.showComboNum,
            BoolKey::ShowRatings => data.showRating,
            BoolKey::ShowNotes => data.showNotes,
            BoolKey::ShowRenderedNotes => data.showRenderedNotes,
            BoolKey::CharsAndBg => data.charsAndBG,
            BoolKey::OpponentLightStrum => data.opponentLightStrum,
            BoolKey::BotLightStrum => data.botLightStrum,
            BoolKey::PlayerLightStrum => data.playerLightStrum,
            BoolKey::ShowMs => data.showMS,
            BoolKey::NoSpawnFunc => data.noSpawnFunc,
            BoolKey::NoHitFuncs => data.noHitFuncs,
            BoolKey::LessBotLag => data.lessBotLag,
            BoolKey::ClassicRendering => data.ffmpegMode,
            BoolKey::LosslessScreenshots => data.lossless,
            BoolKey::BotplayWatermark => data.botplayWatermark,
            BoolKey::BotplayTextFade => data.botTxtFade,
            BoolKey::MissRating => data.missRating,
            BoolKey::SimplePopups => data.simplePopups,
            BoolKey::Flashing => data.flashing,
            BoolKey::CameraZooms => data.camZooms,
            BoolKey::ScoreZoom => data.scoreZoom,
            BoolKey::ShowFps => data.showFPS,
            BoolKey::ShowMemory => data.showMemory,
            BoolKey::ShowMaxRam => data.showMaxRam,
            BoolKey::DebugInfo => data.debugInfo,
            BoolKey::SmoothHealth => data.smoothHealth,
            BoolKey::UnlimitedFps => data.unlimitedFPS,
            BoolKey::ComboStacking => data.comboStacking,
            BoolKey::DownScroll => data.downScroll,
            BoolKey::MiddleScroll => data.middleScroll,
            BoolKey::OpponentStrums => data.opponentStrums,
            BoolKey::GhostTapping => data.ghostTapping,
            BoolKey::AutoPause => data.autoPause,
            BoolKey::NoReset => data.noReset,
            BoolKey::GuitarHeroSustains => data.guitarHeroSustains,
            BoolKey::Instakill => data.instakill,
            BoolKey::Practice => data.practice,
            BoolKey::Botplay => data.botplay,
            BoolKey::OpponentPlay => data.opponentplay,
            BoolKey::OpponentDrain => data.opponentDrain,
            #[cfg(feature = "mobile-controls")]
            BoolKey::MobileSpaceExtend => data.spaceExtend,
            #[cfg(feature = "mobile-controls")]
            BoolKey::MobileShiftExtend => data.shiftExtend,
            #[cfg(feature = "mobile-controls")]
            BoolKey::MobilePreview => data.mobileControlsPreview,
        }
    }

    fn default_float(data: &ClientPrefsData, key: FloatKey) -> f32 {
        match key {
            FloatKey::SplashAlpha => data.splashAlpha,
            FloatKey::HealthBarAlpha => data.healthBarAlpha,
            FloatKey::OppNoteAlpha => data.oppNoteAlpha,
            FloatKey::HitsoundVolume => data.hitsoundVolume,
            FloatKey::NoteSpawnTime => data.noteSpawnTime,
            FloatKey::RainbowTime => data.rainbowTime,
            #[cfg(feature = "mobile-controls")]
            FloatKey::MobileHitboxAlpha => data.hitboxalpha,
            #[cfg(feature = "mobile-controls")]
            FloatKey::MobilePadAlpha => data.VirtualPadAlpha,
            FloatKey::SickWindow => data.sickWindow,
            FloatKey::GoodWindow => data.goodWindow,
            FloatKey::BadWindow => data.badWindow,
            FloatKey::SafeFrames => data.safeFrames,
            FloatKey::ScrollSpeed => data.scrollspeed,
            FloatKey::SongSpeed => data.songspeed,
            FloatKey::HealthGain => data.healthgain,
            FloatKey::HealthLoss => data.healthloss,
            FloatKey::DrainLevel => data.drainLevel,
        }
    }

    fn default_int(data: &ClientPrefsData, key: IntKey) -> i32 {
        match key {
            IntKey::Framerate => data.framerate,
            IntKey::FpsRate => data.fpsRate,
            IntKey::MaxNotes => data.maxNotes,
            IntKey::RenderFps => data.targetFPS,
            IntKey::JpegQuality => data.quality,
            #[cfg(feature = "mobile-controls")]
            IntKey::MobileControlsMode => data.mobileControlsMode as i32,
            IntKey::RatingOffset => data.ratingOffset.round() as i32,
            IntKey::NoteOffset => data.noteOffset.round() as i32,
            IntKey::SplashLimit => data.splashLimit,
            IntKey::SustainSplashLimit => data.sustainSplashLimit,
            IntKey::ComboOffset(index) => data.comboOffset.get(index).copied().unwrap_or(0),
        }
    }

    fn reset_gameplay_changers(&mut self) {
        let defaults = ClientPrefsData::default();
        self.data.scrolltype = defaults.scrolltype;
        self.data.scrollspeed = defaults.scrollspeed;
        self.data.songspeed = defaults.songspeed;
        self.data.healthgain = defaults.healthgain;
        self.data.healthloss = defaults.healthloss;
        self.data.drainLevel = defaults.drainLevel;
        self.data.instakill = defaults.instakill;
        self.data.practice = defaults.practice;
        self.data.botplay = defaults.botplay;
        self.data.opponentplay = defaults.opponentplay;
        self.data.opponentDrain = defaults.opponentDrain;
        self.refresh_scroll_speed_row();
        for (index, row) in self.rows.iter().enumerate() {
            if let SettingValue::Bool(key) = row.value {
                let value = self.read_bool(key);
                if let Some(checkbox) = self.checkboxes.get_mut(index).and_then(Option::as_mut) {
                    checkbox.set_value(value);
                }
            }
        }
        self.play_cancel();
    }

    fn open_page(&mut self, page: MenuPage) {
        self.page = page;
        self.selected = 0;
        self.hold_time = 0.0;
        if page == MenuPage::Main {
            self.main_scroll = 0.0;
        }
        if page == MenuPage::Controls {
            self.controls_selected = 0;
            self.controls_alt = 0;
            self.controls_keyboard_mode = true;
            self.controls_gamepad_connected = false;
            self.controls_binding = false;
            self.controls_binding_action = None;
            self.controls_hold_time = 0.0;
        }
        if page == MenuPage::NoteColors {
            self.note_color_pixel = false;
            self.note_color_lane = 0;
            self.note_color_channel = 0;
            self.note_color_focus_mode = true;
            self.note_color_drag = 0;
            self.note_color_hex_editing = false;
            self.note_color_hex_buffer.clear();
            self.note_color_hex_cursor = 0;
        }
        self.rebuild_rows();
        self.play_scroll();
    }

    fn select_main(&mut self, action: usize) {
        let page = match action {
            0 => MenuPage::NoteColors,
            1 => MenuPage::Delay,
            2 => MenuPage::Graphics,
            3 => MenuPage::Optimization,
            4 => MenuPage::GameRendering,
            5 => MenuPage::Visuals,
            6 => MenuPage::Gameplay,
            7 => MenuPage::Controls,
            #[cfg(feature = "mobile-controls")]
            8 => MenuPage::MobileControls,
            _ => MenuPage::Main,
        };
        self.open_page(page);
    }

    fn visible_control_entries(&self) -> Vec<ControlEntry> {
        CONTROL_ENTRIES
            .iter()
            .copied()
            .filter(|entry| self.controls_keyboard_mode || entry.gamepad_visible)
            .collect()
    }

    fn selected_control_entry(&self) -> Option<ControlEntry> {
        self.visible_control_entries()
            .into_iter()
            .filter(|entry| entry.action.is_some() || entry.reset_defaults)
            .nth(self.controls_selected)
    }

    fn control_selectable_count(&self) -> usize {
        self.visible_control_entries()
            .iter()
            .filter(|entry| entry.action.is_some() || entry.reset_defaults)
            .count()
    }

    fn update_controls_menu(
        &mut self,
        elapsed: f32,
        mobile: ControlInputFrame,
        gamepad: &crate::states::controls::GamepadInput,
    ) {
        self.controls_gamepad_connected = gamepad.connected();
        if self.controls_binding {
            self.update_control_binding(elapsed, gamepad);
            return;
        }

        if mobile.back_pressed || mobile.shift_pressed {
            self.play_cancel();
            self.open_page(MenuPage::Main);
            return;
        }

        let change_mode = is_key_pressed(KeyCode::LeftControl)
            || is_key_pressed(KeyCode::RightControl)
            || gamepad.is_pressed("LEFT_SHOULDER")
            || gamepad.is_pressed("RIGHT_SHOULDER");
        if change_mode {
            self.controls_keyboard_mode = !self.controls_keyboard_mode;
            self.controls_selected = 0;
            self.controls_alt = 0;
            self.play_scroll();
            return;
        }

        let selectable_count = self.control_selectable_count();
        if mobile.ui_up_pressed {
            self.controls_selected = (self.controls_selected + selectable_count.saturating_sub(1))
                % selectable_count.max(1);
            self.play_scroll();
        } else if mobile.ui_down_pressed {
            self.controls_selected = (self.controls_selected + 1) % selectable_count.max(1);
            self.play_scroll();
        }

        if mobile.ui_left_pressed || mobile.ui_right_pressed {
            if self
                .selected_control_entry()
                .is_some_and(|entry| entry.action.is_some())
            {
                self.controls_alt = if mobile.ui_left_pressed { 0 } else { 1 };
                self.play_scroll();
            }
        }

        if mobile.accept_pressed || mobile.space_pressed {
            let Some(entry) = self.selected_control_entry() else {
                return;
            };
            if entry.reset_defaults {
                if self.controls_keyboard_mode {
                    self.data.keyboardBinds = crate::states::controls::default_keyboard_binds();
                } else {
                    self.data.gamepadBinds = crate::states::controls::default_gamepad_binds();
                }
                self.play_cancel();
            } else if let Some(action) = entry.action {
                self.controls_binding_action = Some(action.to_string());
                self.controls_binding = true;
                self.controls_hold_time = 0.0;
                self.play_scroll();
            }
        }
    }

    fn update_control_binding(
        &mut self,
        elapsed: f32,
        gamepad: &crate::states::controls::GamepadInput,
    ) {
        let cancel_down = if self.controls_keyboard_mode {
            is_key_down(KeyCode::Escape)
        } else {
            gamepad.is_down("B")
        };
        let delete_down = if self.controls_keyboard_mode {
            is_key_down(KeyCode::Backspace)
        } else {
            gamepad.is_down("BACK")
        };

        if cancel_down {
            self.controls_hold_time += elapsed.max(0.0);
            if self.controls_hold_time >= 0.5 {
                self.controls_binding = false;
                self.controls_binding_action = None;
                self.controls_hold_time = 0.0;
                self.play_cancel();
            }
            return;
        }

        if delete_down {
            self.controls_hold_time += elapsed.max(0.0);
            if self.controls_hold_time >= 0.5 {
                self.assign_control_binding("NONE");
                self.controls_binding = false;
                self.controls_binding_action = None;
                self.controls_hold_time = 0.0;
                self.play_cancel();
            }
            return;
        }

        self.controls_hold_time = 0.0;
        if self.controls_keyboard_mode {
            let pressed = get_keys_pressed();
            let candidate = pressed
                .into_iter()
                .find(|key| *key != KeyCode::Escape && *key != KeyCode::Backspace);
            let special_released = get_keys_released()
                .into_iter()
                .find(|key| *key == KeyCode::Escape || *key == KeyCode::Backspace);
            if let Some(key) = candidate.or(special_released) {
                let name = crate::states::controls::key_code_name(key);
                self.assign_control_binding(name);
                self.controls_binding = false;
                self.controls_binding_action = None;
                self.play_scroll();
            }
        } else {
            let pressed = gamepad
                .first_pressed()
                .filter(|button| *button != "B" && *button != "BACK");
            let special_released = gamepad
                .first_released()
                .filter(|button| *button == "B" || *button == "BACK");
            if let Some(button) = pressed.or(special_released) {
                self.assign_control_binding(button);
                self.controls_binding = false;
                self.controls_binding_action = None;
                self.play_scroll();
            }
        }
    }

    fn assign_control_binding(&mut self, binding: &str) {
        let Some(action) = self.controls_binding_action.clone() else {
            return;
        };
        let alternate = self.controls_alt.min(1);
        let target = if self.controls_keyboard_mode {
            &mut self.data.keyboardBinds
        } else {
            &mut self.data.gamepadBinds
        };
        let keys = target
            .entry(action)
            .or_insert_with(|| ["NONE".to_string(), "NONE".to_string()]);
        keys[alternate] = binding.to_string();
        if keys[alternate] == keys[1 - alternate] {
            keys[1 - alternate] = "NONE".to_string();
        }
    }

    fn draw_controls_menu(&self, editor: &LayoutEditor) {
        let tint = if self.controls_keyboard_mode {
            Color::new(0.28, 0.40, 0.95, 0.24)
        } else {
            Color::new(0.95, 0.32, 0.52, 0.24)
        };
        draw_rectangle(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT, tint);
        // Psych's Controls screen uses a slowly scrolling 80px grid over
        // the desaturated menu background.
        let grid_offset = ((get_time() as f32 * 40.0) % 160.0) - 160.0;
        for index in -1..=((CANVAS_WIDTH / 80.0) as i32 + 2) {
            let x = index as f32 * 80.0 + grid_offset;
            let alpha = if index.rem_euclid(2) == 0 { 0.12 } else { 0.07 };
            draw_line(
                x,
                0.0,
                x,
                CANVAS_HEIGHT,
                1.0,
                Color::new(1.0, 1.0, 1.0, alpha),
            );
        }
        for index in -1..=((CANVAS_HEIGHT / 80.0) as i32 + 2) {
            let y = index as f32 * 80.0 + grid_offset;
            let alpha = if index.rem_euclid(2) == 0 { 0.12 } else { 0.07 };
            draw_line(
                0.0,
                y,
                CANVAS_WIDTH,
                y,
                1.0,
                Color::new(1.0, 1.0, 1.0, alpha),
            );
        }
        self.draw_title("CONTROLS", editor);

        let entries = self.visible_control_entries();
        let selected_global = entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.action.is_some() || entry.reset_defaults)
            .nth(self.controls_selected)
            .map(|(index, _)| index)
            .unwrap_or(0);
        let visible_rows = 9usize;
        let mut first_row = selected_global.saturating_sub(visible_rows / 2);
        first_row = first_row.min(entries.len().saturating_sub(visible_rows));

        let content = editor.rect("options.content", Rect::new(100.0, 130.0, 1100.0, 470.0));
        let scale = editor.scale("options.content");
        let row_height = 49.0 * scale;
        let top = content.y + 34.0 * scale;

        for (visible_index, entry) in entries
            .iter()
            .enumerate()
            .skip(first_row)
            .take(visible_rows)
        {
            let y = top + (visible_index - first_row) as f32 * row_height;
            let selected = entries[..=visible_index]
                .iter()
                .filter(|item| item.action.is_some() || item.reset_defaults)
                .count()
                .saturating_sub(1)
                == self.controls_selected;
            if selected && !entry.label.is_empty() && !entry.section {
                draw_rectangle(
                    content.x + 225.0 * scale,
                    y - 5.0 * scale,
                    800.0 * scale,
                    42.0 * scale,
                    Color::new(1.0, 1.0, 1.0, 0.10),
                );
            }
            if entry.label.is_empty() {
                continue;
            }
            if entry.section {
                let width = measure_text(entry.label, self.font.as_ref(), 26, 1.0).width;
                draw_text_ex(
                    entry.label,
                    content.x + (content.w - width * scale) * 0.5,
                    y + 27.0 * scale,
                    TextParams {
                        font: self.font.as_ref(),
                        font_size: 26,
                        font_scale: scale,
                        font_scale_aspect: 1.0,
                        color: Color::new(1.0, 1.0, 1.0, 0.78),
                        ..Default::default()
                    },
                );
                continue;
            }

            if entry.reset_defaults {
                let text = entry.label.to_ascii_uppercase();
                let width = measure_text(&text, self.font.as_ref(), 24, 1.0).width;
                draw_text_ex(
                    &text,
                    content.x + (content.w - width * scale) * 0.5,
                    y + 28.0 * scale,
                    TextParams {
                        font: self.font.as_ref(),
                        font_size: 24,
                        font_scale: scale,
                        font_scale_aspect: 1.0,
                        color: if selected {
                            WHITE
                        } else {
                            Color::new(1.0, 1.0, 1.0, 0.6)
                        },
                        ..Default::default()
                    },
                );
                if selected {
                    draw_rectangle_lines(
                        content.x + 310.0 * scale,
                        y - 1.0 * scale,
                        480.0 * scale,
                        37.0 * scale,
                        2.0 * scale,
                        WHITE,
                    );
                }
                continue;
            }

            let label_color = if selected {
                WHITE
            } else {
                Color::new(1.0, 1.0, 1.0, 0.62)
            };
            draw_text_ex(
                &entry.label.to_ascii_uppercase(),
                content.x + 245.0 * scale,
                y + 28.0 * scale,
                TextParams {
                    font: self.font.as_ref(),
                    font_size: 25,
                    font_scale: scale,
                    font_scale_aspect: 1.0,
                    color: label_color,
                    ..Default::default()
                },
            );

            let binds = if self.controls_keyboard_mode {
                self.data.keyboardBinds.get(entry.action.unwrap())
            } else {
                self.data.gamepadBinds.get(entry.action.unwrap())
            };
            let empty = ["NONE".to_string(), "NONE".to_string()];
            let binds = binds.unwrap_or(&empty);
            for alternate in 0..2 {
                let x = content.x + (590.0 + alternate as f32 * 220.0) * scale;
                let rect = Rect::new(x, y - 1.0 * scale, 190.0 * scale, 38.0 * scale);
                draw_rectangle(
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    Color::new(0.0, 0.0, 0.0, 0.50),
                );
                if selected && self.controls_alt == alternate {
                    draw_rectangle_lines(rect.x, rect.y, rect.w, rect.h, 2.0 * scale, WHITE);
                }
                let shown = crate::states::controls::display_key_name(&binds[alternate]);
                let width = measure_text(&shown, self.font.as_ref(), 21, 1.0).width * scale;
                draw_text_ex(
                    &shown,
                    rect.x + (rect.w - width) * 0.5,
                    rect.y + 26.0 * scale,
                    TextParams {
                        font: self.font.as_ref(),
                        font_size: 21,
                        font_scale: scale,
                        font_scale_aspect: 1.0,
                        color: if selected {
                            WHITE
                        } else {
                            Color::new(1.0, 1.0, 1.0, 0.68)
                        },
                        ..Default::default()
                    },
                );
            }
        }

        let mode = if self.controls_keyboard_mode {
            "KEYBOARD"
        } else if self.controls_gamepad_connected {
            "GAMEPAD CONNECTED"
        } else {
            "GAMEPAD NOT CONNECTED"
        };
        let footer = format!(
            "{mode}   |   UP/DOWN: SELECT   LEFT/RIGHT: ALT   ENTER: REBIND   CTRL/LB/RB: SWITCH   ESC: BACK"
        );
        self.draw_footer(&footer, editor);

        if self.controls_binding {
            draw_rectangle(
                0.0,
                0.0,
                CANVAS_WIDTH,
                CANVAS_HEIGHT,
                Color::new(0.0, 0.0, 0.0, 0.72),
            );
            let action = self
                .controls_binding_action
                .as_deref()
                .unwrap_or("control")
                .replace('_', " ")
                .to_ascii_uppercase();
            let prompt = if self.controls_keyboard_mode {
                format!("PRESS A KEY FOR {action}")
            } else {
                format!("PRESS A CONTROLLER BUTTON FOR {action}")
            };
            let width = measure_text(&prompt, self.font.as_ref(), 34, 1.0).width;
            draw_text_ex(
                &prompt,
                (CANVAS_WIDTH - width) * 0.5,
                300.0,
                TextParams {
                    font: self.font.as_ref(),
                    font_size: 34,
                    color: WHITE,
                    ..Default::default()
                },
            );
            let hint = if self.controls_keyboard_mode {
                "HOLD ESC TO CANCEL    |    HOLD BACKSPACE TO DELETE"
            } else {
                "HOLD B TO CANCEL    |    HOLD BACK TO DELETE"
            };
            let hint_width = measure_text(hint, self.font.as_ref(), 22, 1.0).width;
            draw_text_ex(
                hint,
                (CANVAS_WIDTH - hint_width) * 0.5,
                365.0,
                TextParams {
                    font: self.font.as_ref(),
                    font_size: 22,
                    color: Color::new(1.0, 1.0, 1.0, 0.86),
                    ..Default::default()
                },
            );
        }
    }

    fn update_gameplay_changers(&mut self, elapsed: f32, mobile: ControlInputFrame) {
        let up = mobile.ui_up_pressed;
        let down = mobile.ui_down_pressed;
        if up {
            self.change_selection(-1);
        } else if down {
            self.change_selection(1);
        }

        if self.next_accept_frames == 0 {
            if let Some(SettingRow {
                value: SettingValue::Bool(key),
                ..
            }) = self.rows.get(self.selected)
            {
                if mobile.accept_pressed || mobile.space_pressed {
                    self.toggle_bool(*key);
                }
            } else {
                let direction = if mobile.ui_left_pressed {
                    -1
                } else if mobile.ui_right_pressed {
                    1
                } else {
                    0
                };

                if direction != 0 {
                    self.adjust_row_once(direction);
                    self.hold_time = 0.0;
                    self.hold_value = match self.rows.get(self.selected).map(|row| &row.value) {
                        Some(SettingValue::Float { key, .. }) => self.read_float(*key),
                        Some(SettingValue::Int { key, .. }) => self.read_int(*key) as f32,
                        _ => 0.0,
                    };
                } else {
                    let held_direction = if mobile.ui_left_held {
                        -1
                    } else if mobile.ui_right_held {
                        1
                    } else {
                        0
                    };

                    if held_direction != 0 {
                        if self.hold_time > 0.5 {
                            self.adjust_row_while_held(held_direction, elapsed);
                        }
                        if !matches!(
                            self.rows.get(self.selected).map(|row| &row.value),
                            Some(SettingValue::Choice { .. })
                        ) {
                            self.hold_time += elapsed.max(0.0);
                        }
                    } else {
                        if self.hold_time > 0.5 {
                            self.play_scroll();
                        }
                        self.hold_time = 0.0;
                    }
                }
            }

            if mobile.reset_pressed {
                self.reset_gameplay_changers();
                self.hold_time = 0.0;
            }
        } else {
            self.next_accept_frames = self.next_accept_frames.saturating_sub(1);
        }
    }

    pub fn update(
        &mut self,
        elapsed: f32,
        mobile: ControlInputFrame,
        gamepad: &crate::states::controls::GamepadInput,
    ) {
        if !self.visible {
            return;
        }

        self.update_row_positions(elapsed);
        self.update_main_scroll(elapsed);

        if self.page == MenuPage::Controls {
            self.update_controls_menu(elapsed, mobile, gamepad);
            return;
        }
        if self.page == MenuPage::NoteColors {
            self.update_note_colors(elapsed, mobile);
            return;
        }

        if mobile.back_pressed || mobile.shift_pressed {
            self.play_cancel();
            if self.page == MenuPage::Main
                || (self.page == MenuPage::GameplayChangers && self.close_on_root_escape)
            {
                self.visible = false;
            } else {
                self.page = MenuPage::Main;
                self.selected = 0;
                self.hold_time = 0.0;
                self.rebuild_rows();
            }
            return;
        }

        if self.page == MenuPage::GameplayChangers {
            self.update_gameplay_changers(elapsed, mobile);
            return;
        }

        if self.page == MenuPage::Main {
            if mobile.ui_up_pressed {
                self.selected = (self.selected + MAIN_PAGE_ITEM_COUNT - 1) % MAIN_PAGE_ITEM_COUNT;
                self.play_scroll();
            } else if mobile.ui_down_pressed {
                self.selected = (self.selected + 1) % MAIN_PAGE_ITEM_COUNT;
                self.play_scroll();
            }
            if mobile.accept_pressed || mobile.space_pressed {
                self.select_main(self.selected);
            }
            return;
        }

        if self.page == MenuPage::Delay
            && (is_key_pressed(KeyCode::Tab) || mobile.accept_pressed || mobile.space_pressed)
        {
            self.delay_combo_mode = !self.delay_combo_mode;
            self.selected = 0;
            self.rebuild_rows();
            self.play_scroll();
            return;
        }

        if mobile.ui_up_pressed {
            self.change_selection(-1);
        } else if mobile.ui_down_pressed {
            self.change_selection(1);
        }

        let direction = if mobile.ui_left_pressed {
            -1
        } else if mobile.ui_right_pressed {
            1
        } else {
            0
        };

        if direction != 0 {
            self.adjust_row_once(direction);
        }

        if (mobile.accept_pressed || mobile.space_pressed)
            && let Some(SettingRow {
                value: SettingValue::Bool(key),
                ..
            }) = self.rows.get(self.selected)
        {
            self.toggle_bool(*key);
        }

        #[cfg(feature = "mobile-controls")]
        if (mobile.accept_pressed || mobile.space_pressed)
            && let Some(SettingRow {
                value: SettingValue::Action(ActionKey::EditMobileLayout),
                ..
            }) = self.rows.get(self.selected)
        {
            self.mobileEditorRequested = true;
        }
        #[cfg(not(target_os = "android"))]
        if (mobile.accept_pressed || mobile.space_pressed)
            && let Some(SettingRow {
                value: SettingValue::Action(ActionKey::RenderFolder),
                ..
            }) = self.rows.get(self.selected)
        {
            self.render_folder_requested = true;
        }
        if mobile.reset_pressed {
            self.reset_current();
        }
    }

    pub fn editor_items(&self) -> Vec<LayoutItem> {
        let mut items = vec![
            LayoutItem {
                id: "options.background".into(),
                label: "Options background".into(),
                rect: Rect::new(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT),
            },
            LayoutItem {
                id: "options.title".into(),
                label: "Options title".into(),
                rect: Rect::new(55.0, 30.0, 950.0, 100.0),
            },
            LayoutItem {
                id: "options.footer".into(),
                label: "Options footer".into(),
                rect: Rect::new(0.0, CANVAS_HEIGHT - 126.0, CANVAS_WIDTH, 126.0),
            },
        ];
        items.push(LayoutItem {
            id: "options.content".into(),
            label: if self.page == MenuPage::Main {
                "Options categories"
            } else {
                "Option rows"
            }
            .into(),
            rect: Rect::new(100.0, 130.0, 1100.0, 470.0),
        });
        items.push(LayoutItem {
            id: "options.description_panel".into(),
            label: "Description panel".into(),
            rect: Rect::new(0.0, CANVAS_HEIGHT - 126.0, CANVAS_WIDTH, 126.0),
        });
        items
    }

    pub fn draw(&self, editor: &LayoutEditor) {
        if self.page == MenuPage::GameplayChangers {
            let content = editor.rect("options.content", Rect::new(100.0, 130.0, 1100.0, 470.0));
            // The overlay backdrop is four times the original panel size,
            // centered on it so it covers the whole screen behind the options.
            let backdrop = Rect::new(
                content.x - content.w * 1.5,
                content.y - content.h * 1.5,
                content.w * 4.0,
                content.h * 4.0,
            );
            draw_rectangle(
                backdrop.x,
                backdrop.y,
                backdrop.w,
                backdrop.h,
                Color::new(0.0, 0.0, 0.0, 0.6),
            );
            self.draw_gameplay_changers(editor);
            return;
        }

        clear_background(Color::from_rgba(70, 0, 70, 255));
        if let Some(background) = self.background.as_ref() {
            let bg = editor.rect(
                "options.background",
                Rect::new(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT),
            );
            draw_texture_ex(
                background,
                bg.x,
                bg.y,
                Color::from_rgba(234, 113, 253, 255),
                DrawTextureParams {
                    dest_size: Some(vec2(bg.w, bg.h)),
                    ..Default::default()
                },
            );
        }

        if self.page == MenuPage::Main {
            self.draw_main(editor);
        } else {
            self.draw_submenu(editor);
        }
        let footer = editor.rect(
            "options.footer",
            Rect::new(0.0, CANVAS_HEIGHT - 28.0, CANVAS_WIDTH, 28.0),
        );
        draw_rectangle(
            footer.x,
            footer.y,
            footer.w,
            footer.h,
            Color::new(0.0, 0.0, 0.0, 0.0),
        );
    }

    fn draw_title(&self, title: &str, editor: &LayoutEditor) {
        let rect = editor.rect("options.title", Rect::new(55.0, 30.0, 950.0, 100.0));
        let scale = editor.scale("options.title");
        if let (Some(texture), Some(atlas)) = (self.alphabet.as_ref(), self.atlas.as_ref()) {
            draw_bold_text(
                texture,
                atlas,
                title,
                rect.x + 20.0 * scale,
                rect.y + 15.0 * scale,
                0.4,
                0.6 * scale,
            );
        } else {
            draw_text_ex(
                title,
                rect.x,
                rect.y + 50.0 * scale,
                TextParams {
                    font_size: (42.0 * scale) as u16,
                    color: WHITE,
                    ..Default::default()
                },
            );
        }
    }

    fn draw_main(&self, editor: &LayoutEditor) {
        if let (Some(texture), Some(atlas)) = (self.alphabet.as_ref(), self.atlas.as_ref()) {
            let title_rect = editor.rect("options.title", Rect::new(55.0, 30.0, 950.0, 100.0));
            let title_scale = editor.scale("options.title");
            draw_bold_text(
                texture,
                atlas,
                "OPTIONS",
                title_rect.x + 20.0 * title_scale,
                title_rect.y + 15.0 * title_scale,
                1.0,
                0.9 * title_scale,
            );
            let labels = MAIN_PAGE_LABELS;
            let content = editor.rect(
                "options.content",
                Rect::new(100.0, 130.0, 1100.0, MAIN_PAGE_CONTENT_HEIGHT),
            );
            let content_scale = editor.scale("options.content");
            for (index, label) in labels.iter().enumerate() {
                let y = content.y
                    + (MAIN_PAGE_TOP_PADDING + index as f32 * MAIN_PAGE_ITEM_SPACING
                        - self.main_scroll)
                        * content_scale;
                // The main list now behaves like JS Engine's scrolling options
                // camera: categories outside the content rect are not drawn.
                if y < content.y - 8.0 * content_scale || y > content.y + content.h {
                    continue;
                }
                let x = content.x + (210.0 - 100.0) * content_scale;
                let alpha = if index == self.selected { 1.0 } else { 0.58 };
                let width = draw_bold_text(texture, atlas, label, x, y, alpha, 0.9 * content_scale);
                if index == self.selected {
                    draw_bold_text(
                        texture,
                        atlas,
                        ">",
                        content.x + 50.0 * content_scale,
                        y,
                        1.0,
                        0.9 * content_scale,
                    );
                    draw_bold_text(
                        texture,
                        atlas,
                        "<",
                        x + width + 20.0 * content_scale,
                        y,
                        1.0,
                        0.9 * content_scale,
                    );
                }
            }
        } else {
            self.draw_title("OPTIONS", editor);
        }
        self.draw_footer("UP/DOWN: SELECT    ENTER: OPEN    ESC: BACK", editor);
    }

    fn draw_submenu(&self, editor: &LayoutEditor) {
        if self.page == MenuPage::Controls {
            self.draw_controls_menu(editor);
            return;
        }
        if self.page == MenuPage::NoteColors {
            self.draw_note_colors_menu(editor);
            return;
        }
        let title = match self.page {
            MenuPage::Graphics => "GRAPHICS SETTINGS",
            MenuPage::Optimization => "OPTIMIZATION SETTINGS",
            MenuPage::GameRendering => "GAME RENDERING SETTINGS",
            MenuPage::Visuals => "VISUALS SETTINGS",
            MenuPage::Gameplay => "GAMEPLAY SETTINGS",
            MenuPage::Controls => "CONTROLS",
            #[cfg(feature = "mobile-controls")]
            MenuPage::MobileControls => "ANDROID CONTROLS",
            MenuPage::Delay => {
                if self.delay_combo_mode {
                    "COMBO OFFSET"
                } else {
                    "NOTE/BEAT DELAY"
                }
            }
            _ => "OPTIONS",
        };
        self.draw_title(title, editor);

        let content = editor.rect("options.content", Rect::new(100.0, 130.0, 1100.0, 470.0));
        let content_scale = editor.scale("options.content");
        for (index, row) in self.rows.iter().enumerate() {
            let Some(position) = self.row_positions.get(index) else {
                continue;
            };
            if position.y < -170.0 || position.y > CANVAS_HEIGHT + 90.0 {
                continue;
            }
            let transformed = vec2(
                content.x + (position.x - 100.0) * content_scale,
                content.y + (position.y - 130.0) * content_scale,
            );
            let alpha = if index == self.selected { 1.0 } else { 0.6 };
            let label_width = if let (Some(texture), Some(atlas)) =
                (self.alphabet.as_ref(), self.atlas.as_ref())
            {
                draw_psych_text(
                    texture,
                    atlas,
                    &row.name,
                    transformed.x,
                    transformed.y,
                    alpha,
                    content_scale,
                    false,
                )
            } else {
                draw_text(
                    &row.name,
                    transformed.x,
                    transformed.y + 40.0 * content_scale,
                    30.0 * content_scale,
                    Color::new(1.0, 1.0, 1.0, alpha),
                );
                measure_text(&row.name, self.font.as_ref(), 30, 1.0).width
            };

            self.draw_checkbox_for_row(index, alpha, false, editor);

            if !matches!(row.value, SettingValue::Bool(_)) {
                let value = self.display_value(&row.value);
                if let (Some(texture), Some(atlas)) = (self.alphabet.as_ref(), self.atlas.as_ref())
                {
                    // AttachedText in BaseOptionsMenu is also normal Alphabet text,
                    // tracked at optionText.width + 60.
                    draw_psych_text(
                        texture,
                        atlas,
                        &value,
                        transformed.x + label_width * content_scale + 60.0 * content_scale,
                        transformed.y,
                        alpha,
                        content_scale,
                        false,
                    );
                } else {
                    draw_text(
                        &value,
                        transformed.x + label_width * content_scale + 60.0 * content_scale,
                        transformed.y + 40.0 * content_scale,
                        26.0 * content_scale,
                        Color::new(1.0, 1.0, 1.0, alpha),
                    );
                }
            }
        }

        let footer_panel = editor.rect(
            "options.description_panel",
            Rect::new(0.0, CANVAS_HEIGHT - 126.0, CANVAS_WIDTH, 126.0),
        );
        draw_rectangle(
            footer_panel.x,
            footer_panel.y,
            footer_panel.w,
            footer_panel.h,
            Color::new(0.0, 0.0, 0.0, 0.6),
        );
        if let Some(row) = self.current_row() {
            let width = measure_text(&row.description, self.font.as_ref(), 25, 1.0).width;
            draw_text_ex(
                &row.description,
                footer_panel.x + (footer_panel.w - width.min(footer_panel.w - 80.0)) * 0.5,
                footer_panel.y + 72.0 * editor.scale("options.footer"),
                TextParams {
                    font: self.font.as_ref(),
                    font_size: 25,
                    font_scale: editor.scale("options.footer"),
                    font_scale_aspect: 1.0,
                    rotation: 0.0,
                    color: WHITE,
                },
            );
        }
        let footer = if self.page == MenuPage::Delay {
            "UP/DOWN: SELECT   LEFT/RIGHT: CHANGE   TAB/ENTER: SWITCH MODE   R: RESET   ESC: BACK"
        } else {
            "UP/DOWN: SELECT   LEFT/RIGHT: CHANGE   ENTER: TOGGLE   R: RESET   ESC: BACK"
        };
        self.draw_footer(footer, editor);
    }

    fn selected_note_color(&self) -> [f32; 3] {
        if self.note_color_pixel {
            self.data.arrowRGBPixel[self.note_color_lane][self.note_color_channel]
        } else {
            self.data.arrowRGB[self.note_color_lane][self.note_color_channel]
        }
    }

    fn set_selected_note_color(&mut self, color: [f32; 3]) {
        let color = [
            color[0].clamp(0.0, 1.0),
            color[1].clamp(0.0, 1.0),
            color[2].clamp(0.0, 1.0),
        ];
        if self.note_color_pixel {
            self.data.arrowRGBPixel[self.note_color_lane][self.note_color_channel] = color;
        } else {
            self.data.arrowRGB[self.note_color_lane][self.note_color_channel] = color;
        }
    }

    fn reset_selected_note_color(&mut self) {
        let defaults = ClientPrefsData::default();
        let color = if self.note_color_pixel {
            defaults.arrowRGBPixel[self.note_color_lane][self.note_color_channel]
        } else {
            defaults.arrowRGB[self.note_color_lane][self.note_color_channel]
        };
        self.set_selected_note_color(color);
        self.play_cancel();
    }

    /// Rebuilds the small lane previews whenever the selected note skin or the
    /// active palette changes. Only the four note heads are baked, so dragging
    /// a color keeps the editor responsive.
    fn refresh_note_color_previews(&mut self) {
        let skin = self.data.noteSkin.trim().to_string();
        if !self.note_preview_loaded || self.note_preview_skin != skin {
            self.note_preview_skin = skin.clone();
            self.note_preview_frames = load_note_preview_frames(&skin);
            self.note_preview_textures = std::array::from_fn(|_| None);
            self.note_preview_palettes = [[[-1.0; 3]; 3]; 4];
            self.note_preview_loaded = true;
        }

        let pixel_mode = self.note_color_pixel;
        let antialiasing = self.data.antialiasing;
        let filter = if antialiasing {
            FilterMode::Linear
        } else {
            FilterMode::Nearest
        };
        for lane in 0..4 {
            let Some(frame) = self.note_preview_frames[lane].as_ref() else {
                self.note_preview_textures[lane] = None;
                continue;
            };
            let palette = if pixel_mode {
                self.data.arrowRGBPixel[lane]
            } else {
                self.data.arrowRGB[lane]
            };
            if self.note_preview_textures[lane].is_some()
                && self.note_preview_palettes[lane] == palette
                && self.note_preview_pixel_mode == pixel_mode
                && self.note_preview_antialiasing == antialiasing
            {
                continue;
            }

            self.note_preview_palettes[lane] = palette;
            let (Ok(width), Ok(height)) = (u16::try_from(frame.width), u16::try_from(frame.height))
            else {
                self.note_preview_textures[lane] = None;
                continue;
            };
            let bytes =
                note_rgb::recolor_rgba(&frame.pixels, frame.width, frame.height, &palette, 1);
            let texture = Texture2D::from_rgba8(width, height, &bytes);
            texture.set_filter(filter);
            self.note_preview_textures[lane] = Some(texture);
        }
        self.note_preview_pixel_mode = pixel_mode;
        self.note_preview_antialiasing = antialiasing;
    }

    fn update_note_colors(&mut self, _elapsed: f32, mobile: ControlInputFrame) {
        self.refresh_note_color_previews();
        if self.note_color_hex_editing {
            if mobile.back_pressed || mobile.shift_pressed || is_key_pressed(KeyCode::Escape) {
                self.note_color_hex_editing = false;
                self.note_color_hex_buffer.clear();
                self.play_cancel();
                return;
            }

            if is_key_pressed(KeyCode::Backspace) && self.note_color_hex_cursor > 0 {
                self.note_color_hex_cursor -= 1;
                self.note_color_hex_buffer
                    .remove(self.note_color_hex_cursor);
            }
            if is_key_pressed(KeyCode::Delete)
                && self.note_color_hex_cursor < self.note_color_hex_buffer.len()
            {
                self.note_color_hex_buffer
                    .remove(self.note_color_hex_cursor);
            }
            if is_key_pressed(KeyCode::Left) {
                self.note_color_hex_cursor = self.note_color_hex_cursor.saturating_sub(1);
            } else if is_key_pressed(KeyCode::Right) {
                self.note_color_hex_cursor =
                    (self.note_color_hex_cursor + 1).min(self.note_color_hex_buffer.len());
            }

            while let Some(character) = get_char_pressed() {
                if character.is_ascii_hexdigit() && self.note_color_hex_buffer.len() < 6 {
                    self.note_color_hex_buffer
                        .insert(self.note_color_hex_cursor, character.to_ascii_uppercase());
                    self.note_color_hex_cursor += 1;
                }
            }

            if is_key_pressed(KeyCode::Enter) {
                if self.note_color_hex_buffer.len() == 6 {
                    if let Ok(value) = u32::from_str_radix(&self.note_color_hex_buffer, 16) {
                        self.set_selected_note_color([
                            ((value >> 16) & 0xFF) as f32 / 255.0,
                            ((value >> 8) & 0xFF) as f32 / 255.0,
                            (value & 0xFF) as f32 / 255.0,
                        ]);
                        self.play_scroll();
                    } else {
                        self.play_cancel();
                    }
                } else {
                    self.play_cancel();
                }
                self.note_color_hex_editing = false;
                self.note_color_hex_buffer.clear();
                self.note_color_hex_cursor = 0;
            }
            return;
        }

        if mobile.back_pressed || mobile.shift_pressed {
            self.note_color_drag = 0;
            self.open_page(MenuPage::Main);
            self.play_cancel();
            return;
        }

        if is_key_pressed(KeyCode::Tab) || is_key_pressed(KeyCode::P) || is_key_pressed(KeyCode::N)
        {
            self.note_color_pixel = if is_key_pressed(KeyCode::N) {
                false
            } else if is_key_pressed(KeyCode::P) {
                true
            } else {
                !self.note_color_pixel
            };
            self.note_color_drag = 0;
            self.play_scroll();
        }

        if mobile.ui_up_pressed || mobile.ui_down_pressed {
            self.note_color_focus_mode = !self.note_color_focus_mode;
            self.play_scroll();
        }
        let direction = if mobile.ui_left_pressed {
            -1
        } else if mobile.ui_right_pressed {
            1
        } else {
            0
        };
        if direction != 0 {
            if self.note_color_focus_mode {
                self.note_color_channel =
                    (self.note_color_channel as i32 + direction).rem_euclid(3) as usize;
            } else {
                self.note_color_lane =
                    (self.note_color_lane as i32 + direction).rem_euclid(4) as usize;
            }
            self.play_scroll();
        }

        if mobile.reset_pressed {
            self.reset_selected_note_color();
        }
        if is_key_pressed(KeyCode::C) {
            self.note_color_copy = Some(self.selected_note_color());
            self.play_scroll();
        }
        if is_key_pressed(KeyCode::V) {
            if let Some(color) = self.note_color_copy {
                self.set_selected_note_color(color);
                self.play_scroll();
            }
        }

        let (mx, my) = mouse_position();
        let clicked = is_mouse_button_pressed(MouseButton::Left);
        let held = is_mouse_button_down(MouseButton::Left);
        if clicked {
            if Rect::new(120.0, 130.0, 185.0, 58.0).contains(vec2(mx, my)) {
                self.note_color_pixel = false;
                self.play_scroll();
            } else if Rect::new(315.0, 130.0, 185.0, 58.0).contains(vec2(mx, my)) {
                self.note_color_pixel = true;
                self.play_scroll();
            } else if Rect::new(800.0, 170.0, 145.0, 42.0).contains(vec2(mx, my)) {
                self.note_color_copy = Some(self.selected_note_color());
                self.play_scroll();
            } else if Rect::new(960.0, 170.0, 145.0, 42.0).contains(vec2(mx, my)) {
                if let Some(color) = self.note_color_copy {
                    self.set_selected_note_color(color);
                    self.play_scroll();
                } else {
                    self.play_cancel();
                }
            }

            for channel in 0..3 {
                let x = 115.0 + channel as f32 * 205.0;
                if Rect::new(x, 220.0, 185.0, 78.0).contains(vec2(mx, my)) {
                    self.note_color_channel = channel;
                    self.note_color_focus_mode = true;
                    self.play_scroll();
                }
            }

            for lane in 0..4 {
                let x = 135.0 + lane as f32 * 150.0;
                if Rect::new(x, 350.0, 126.0, 138.0).contains(vec2(mx, my)) {
                    self.note_color_lane = lane;
                    self.note_color_focus_mode = false;
                    self.play_scroll();
                }
            }

            if Rect::new(860.0, 552.0, 285.0, 36.0).contains(vec2(mx, my)) {
                self.note_color_hex_buffer = rgb_hex(self.selected_note_color());
                self.note_color_hex_cursor = self.note_color_hex_buffer.len();
                self.note_color_hex_editing = true;
                self.note_color_drag = 0;
                self.play_scroll();
                return;
            }

            let wheel_center = vec2(1000.0, 365.0);
            if (vec2(mx, my) - wheel_center).length() <= 132.0 {
                self.note_color_drag = 1;
            } else if Rect::new(1160.0, 220.0, 38.0, 290.0).contains(vec2(mx, my)) {
                self.note_color_drag = 2;
            } else {
                self.note_color_drag = 0;
            }
        }

        if self.note_color_drag != 0 && held {
            let mut color = self.selected_note_color();
            let (mut hue, mut saturation, mut value) = rgb_to_hsv(color);
            if self.note_color_drag == 1 {
                let delta = vec2(mx, my) - vec2(1000.0, 365.0);
                saturation = (delta.length() / 132.0).clamp(0.0, 1.0);
                if saturation > 0.001 {
                    hue = delta.y.atan2(delta.x).to_degrees().rem_euclid(360.0);
                }
            } else {
                value = (1.0 - ((my - 220.0) / 290.0)).clamp(0.0, 1.0);
            }
            color = hsv_to_rgb(hue, saturation, value);
            self.set_selected_note_color(color);
        }
        if !held {
            self.note_color_drag = 0;
        }
    }

    fn draw_note_colors_menu(&self, editor: &LayoutEditor) {
        self.draw_title("NOTE COLORS", editor);
        draw_rectangle(78.0, 118.0, 665.0, 510.0, Color::new(0.0, 0.0, 0.0, 0.28));
        draw_rectangle(760.0, 118.0, 445.0, 510.0, Color::new(0.0, 0.0, 0.0, 0.25));

        draw_text("PALETTE", 125.0, 119.0, 20.0, WHITE);
        let tabs = [
            (120.0, "NORMAL", !self.note_color_pixel),
            (315.0, "PIXEL", self.note_color_pixel),
        ];
        for (x, label, selected) in tabs {
            draw_rectangle(
                x,
                130.0,
                185.0,
                58.0,
                if selected {
                    Color::new(0.45, 0.12, 0.53, 0.95)
                } else {
                    Color::new(0.18, 0.18, 0.2, 0.9)
                },
            );
            draw_rectangle_lines(
                x,
                130.0,
                185.0,
                58.0,
                2.0,
                if selected { YELLOW } else { GRAY },
            );
            draw_text(label, x + 42.0, 166.0, 25.0, WHITE);
        }

        let channel_names = ["RED", "GREEN", "BLUE"];
        let channel_colors = [RED, GREEN, BLUE];
        for channel in 0..3 {
            let x = 115.0 + channel as f32 * 205.0;
            let selected = self.note_color_channel == channel;
            let value = if self.note_color_pixel {
                self.data.arrowRGBPixel[self.note_color_lane][channel]
            } else {
                self.data.arrowRGB[self.note_color_lane][channel]
            };
            let swatch = Color::new(value[0], value[1], value[2], 1.0);
            draw_rectangle(
                x,
                220.0,
                185.0,
                78.0,
                if selected {
                    Color::new(0.18, 0.18, 0.2, 0.95)
                } else {
                    Color::new(0.08, 0.08, 0.1, 0.85)
                },
            );
            draw_rectangle_lines(
                x,
                220.0,
                185.0,
                78.0,
                if selected { 4.0 } else { 1.5 },
                if selected { YELLOW } else { GRAY },
            );
            draw_rectangle(x + 13.0, 231.0, 42.0, 42.0, swatch);
            draw_text(
                channel_names[channel],
                x + 65.0,
                250.0,
                22.0,
                channel_colors[channel],
            );
            draw_text(&rgb_hex(value), x + 65.0, 276.0, 18.0, WHITE);
        }

        draw_text("NOTE DIRECTION", 130.0, 329.0, 20.0, WHITE);
        let lane_names = ["LEFT", "DOWN", "UP", "RIGHT"];
        let lane_colors = [
            Color::from_rgba(194, 75, 153, 255),
            Color::from_rgba(0, 255, 255, 255),
            Color::from_rgba(18, 250, 5, 255),
            Color::from_rgba(249, 57, 63, 255),
        ];
        for lane in 0..4 {
            let x = 135.0 + lane as f32 * 150.0;
            let selected = self.note_color_lane == lane;
            draw_rectangle(
                x,
                350.0,
                126.0,
                138.0,
                if selected {
                    Color::new(0.25, 0.18, 0.28, 0.95)
                } else {
                    Color::new(0.06, 0.06, 0.08, 0.8)
                },
            );
            draw_rectangle_lines(
                x,
                350.0,
                126.0,
                138.0,
                if selected { 3.5 } else { 1.0 },
                if selected {
                    YELLOW
                } else {
                    Color::new(1.0, 1.0, 1.0, 0.25)
                },
            );
            let color_data = if self.note_color_pixel {
                self.data.arrowRGBPixel[lane][0]
            } else {
                self.data.arrowRGB[lane][0]
            };
            if let Some(texture) = self.note_preview_textures[lane].as_ref() {
                // Draw the current note skin's head, recolored with the same
                // palette used during gameplay.
                let max_size = 88.0;
                let scale = (max_size / texture.width())
                    .min(max_size / texture.height())
                    .max(0.01);
                let width = texture.width() * scale;
                let height = texture.height() * scale;
                draw_texture_ex(
                    texture,
                    x + (126.0 - width) * 0.5,
                    399.0 - height * 0.5,
                    WHITE,
                    DrawTextureParams {
                        dest_size: Some(vec2(width, height)),
                        ..Default::default()
                    },
                );
            } else {
                let preview = Color::new(color_data[0], color_data[1], color_data[2], 1.0);
                draw_note_arrow(x + 63.0, 399.0, 58.0, lane, preview);
            }
            draw_text(lane_names[lane], x + 18.0, 466.0, 17.0, lane_colors[lane]);
        }

        let current = self.selected_note_color();
        let current_color = Color::new(current[0], current[1], current[2], 1.0);
        let (hue, saturation, value) = rgb_to_hsv(current);
        draw_text("COLOR PICKER", 800.0, 151.0, 20.0, WHITE);
        for (x, label) in [(800.0, "COPY"), (960.0, "PASTE")] {
            draw_rectangle(x, 170.0, 145.0, 42.0, Color::new(0.12, 0.12, 0.15, 0.95));
            draw_rectangle_lines(x, 170.0, 145.0, 42.0, 1.5, GRAY);
            draw_text(label, x + 46.0, 198.0, 19.0, WHITE);
        }
        draw_texture_ex(
            &self.note_color_wheel,
            862.0,
            227.0,
            Color::new(value.max(0.15), value.max(0.15), value.max(0.15), 1.0),
            DrawTextureParams {
                dest_size: Some(vec2(276.0, 276.0)),
                ..Default::default()
            },
        );

        let hue_radians = hue.to_radians();
        let selector_x = 1000.0 + hue_radians.cos() * saturation * 132.0;
        let selector_y = 365.0 + hue_radians.sin() * saturation * 132.0;
        draw_circle_lines(selector_x, selector_y, 9.0, 2.5, WHITE);
        draw_circle_lines(selector_x, selector_y, 11.0, 1.0, BLACK);

        for step in 0..40 {
            let y = 220.0 + step as f32 * (290.0 / 40.0);
            let v = 1.0 - (step as f32 / 39.0);
            let c = hsv_to_rgb(hue, saturation, v);
            draw_rectangle(
                1160.0,
                y,
                38.0,
                290.0 / 40.0 + 1.0,
                Color::new(c[0], c[1], c[2], 1.0),
            );
        }
        draw_rectangle_lines(1160.0, 220.0, 38.0, 290.0, 2.0, WHITE);
        let brightness_y = 220.0 + (1.0 - value) * 290.0;
        draw_rectangle_lines(1153.0, brightness_y - 4.0, 52.0, 8.0, 2.0, YELLOW);

        let values_y = 550.0;
        draw_rectangle(
            800.0,
            values_y - 27.0,
            390.0,
            62.0,
            Color::new(0.02, 0.02, 0.03, 0.75),
        );
        draw_rectangle(812.0, values_y - 15.0, 42.0, 38.0, current_color);
        draw_text(
            &format!(
                "R {:03}   G {:03}   B {:03}",
                (current[0] * 255.0).round() as u8,
                (current[1] * 255.0).round() as u8,
                (current[2] * 255.0).round() as u8
            ),
            870.0,
            values_y + 1.0,
            20.0,
            WHITE,
        );
        let hex_value = if self.note_color_hex_editing {
            let mut value = self.note_color_hex_buffer.clone();
            if self.note_color_hex_cursor <= value.len() {
                value.insert(self.note_color_hex_cursor, '|');
            }
            format!("HEX: #{}", value)
        } else {
            format!("HEX: #{}  (CLICK TO EDIT)", rgb_hex(current))
        };
        draw_text(&hex_value, 870.0, values_y + 27.0, 17.0, YELLOW);

        let focus = if self.note_color_focus_mode {
            "RGB CHANNEL"
        } else {
            "NOTE DIRECTION"
        };
        draw_text(
            &format!(
                "EDITING: {}  ·  {}",
                focus,
                if self.note_color_pixel {
                    "PIXEL PALETTE"
                } else {
                    "NORMAL PALETTE"
                }
            ),
            125.0,
            540.0,
            20.0,
            WHITE,
        );
        draw_text(
            "C: COPY COLOR     V: PASTE COLOR     TAB: NORMAL/PIXEL",
            125.0,
            579.0,
            16.0,
            Color::new(0.85, 0.85, 0.9, 1.0),
        );
        self.draw_footer(
            "LEFT/RIGHT: CHANGE   UP/DOWN: SWITCH LIST   CLICK: PICK COLOR   R: RESET   ESC: BACK",
            editor,
        );
    }

    fn draw_gameplay_changers(&self, editor: &LayoutEditor) {
        for (index, row) in self.rows.iter().enumerate() {
            let Some(position) = self.row_positions.get(index) else {
                continue;
            };
            if position.y < -180.0 || position.y > CANVAS_HEIGHT + 100.0 {
                continue;
            }
            let alpha = if index == self.selected { 1.0 } else { 0.6 };
            let Some(texture) = self.alphabet.as_ref() else {
                continue;
            };
            let Some(atlas) = self.atlas.as_ref() else {
                continue;
            };

            let content = editor.rect("options.content", Rect::new(100.0, 130.0, 1100.0, 470.0));
            let content_scale = editor.scale("options.content");
            let x = content.x + (position.x - 100.0) * content_scale;
            let y = content.y + (position.y - 130.0) * content_scale;
            let label_width =
                draw_bold_text(texture, atlas, &row.name, x, y, alpha, 0.8 * content_scale);

            if let SettingValue::Bool(_) = row.value {
                // Psych's GameplayChangersSubstate offsets bool labels +60
                // and uses CheckboxThingie at tracker.x - 150, tracker.y - 22.
                self.draw_checkbox_for_row(index, alpha, true, editor);
            } else {
                // GameplayOption uses AttachedText(..., optionText.width + 40,
                // 0, true, 0.8), so the value shares the label baseline.
                let value = self.display_value(&row.value);
                draw_bold_text(
                    texture,
                    atlas,
                    &value,
                    x + label_width + 40.0 * content_scale,
                    y,
                    alpha,
                    0.8 * content_scale,
                );
            }
        }
    }

    fn draw_checkbox_for_row(
        &self,
        index: usize,
        alpha: f32,
        gameplay_changers: bool,
        editor: &LayoutEditor,
    ) {
        let (Some(texture), Some(atlas), Some(checkbox), Some(position)) = (
            self.checkbox_texture.as_ref(),
            self.checkbox_atlas.as_ref(),
            self.checkboxes.get(index).and_then(Option::as_ref),
            self.row_positions.get(index),
        ) else {
            return;
        };

        let (x, y) = if gameplay_changers {
            (position.x - 150.0, position.y - 22.0)
        } else {
            (position.x - 130.0, position.y + 30.0)
        };
        let content_scale = editor.scale("options.content");
        let content = editor.rect("options.content", Rect::new(100.0, 130.0, 1100.0, 470.0));
        let x = content.x + (x - 100.0) * content_scale;
        let y = content.y + (y - 130.0) * content_scale;
        checkbox.draw(texture, atlas, x, y, alpha, content_scale);
    }

    fn draw_footer(&self, text: &str, editor: &LayoutEditor) {
        let rect = editor.rect(
            "options.footer",
            Rect::new(0.0, CANVAS_HEIGHT - 28.0, CANVAS_WIDTH, 28.0),
        );
        let scale = editor.scale("options.footer");
        draw_rectangle(
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            Color::new(0.0, 0.0, 0.0, 0.62),
        );
        let width = measure_text(text, self.font.as_ref(), 16, scale).width;
        draw_text_ex(
            text,
            rect.x + (rect.w - width) * 0.5,
            rect.y + 20.0 * scale,
            TextParams {
                font: self.font.as_ref(),
                font_size: 16,
                font_scale: scale,
                font_scale_aspect: 1.0,
                rotation: 0.0,
                color: WHITE,
            },
        );
    }
}

pub(crate) fn draw_bold_text(
    texture: &Texture2D,
    atlas: &NoteAtlas,
    text: &str,
    x: f32,
    y: f32,
    alpha: f32,
    scale: f32,
) -> f32 {
    draw_psych_text(texture, atlas, text, x, y, alpha, scale, true)
}

fn draw_psych_text(
    texture: &Texture2D,
    atlas: &NoteAtlas,
    text: &str,
    x: f32,
    y: f32,
    alpha: f32,
    scale: f32,
    bold: bool,
) -> f32 {
    let baseline = if bold { 70.0 } else { 110.0 };
    let (glyphs, total_width) = psych_text_glyphs(atlas, text, scale, bold);

    let mut cursor = 0.0;
    for (frame, advance) in glyphs {
        if let Some(frame) = frame {
            draw_texture_ex(
                texture,
                x + cursor + frame.frame_x * scale,
                y + (baseline - frame.frame_height + frame.frame_y) * scale,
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
    total_width
}

fn psych_text_glyphs(
    atlas: &NoteAtlas,
    text: &str,
    scale: f32,
    bold: bool,
) -> (Vec<(Option<AtlasFrame>, f32)>, f32) {
    let mut glyphs: Vec<(Option<AtlasFrame>, f32)> = Vec::new();
    let style = if bold { "bold" } else { "normal" };
    let mut total_width = 0.0;

    for character in text.chars() {
        if character.is_whitespace() {
            let advance = 28.0 * scale;
            glyphs.push((None, advance));
            total_width += advance;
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
        let glyph_style = if bold {
            style
        } else if character.is_ascii_alphabetic() {
            if character.is_ascii_uppercase() {
                "uppercase"
            } else {
                "lowercase"
            }
        } else {
            style
        };
        let prefix = format!("{animation} {glyph_style} instance 100");
        let fallback = format!("question {glyph_style} instance 100");
        let frame = atlas
            .frame(&prefix, 0)
            .or_else(|| atlas.frame(&fallback, 0))
            .cloned();

        // Alphabet.updateHitbox() adds two pixels between non-bold glyphs.
        let extra_spacing = if bold { 0.0 } else { 2.0 };
        let advance = frame
            .as_ref()
            .map_or(48.0, |frame| frame.frame_width + extra_spacing)
            * scale;
        total_width += advance;
        glyphs.push((frame, advance));
    }

    (glyphs, total_width)
}

pub(crate) fn measure_bold_text(atlas: &NoteAtlas, text: &str, scale: f32) -> f32 {
    psych_text_glyphs(atlas, text, scale, true).1
}

fn create_rgb_wheel_texture() -> Texture2D {
    const SIZE: usize = 256;
    let mut pixels = vec![0_u8; SIZE * SIZE * 4];
    let center = (SIZE as f32 - 1.0) * 0.5;
    let radius = center - 1.0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = (x as f32 - center) / radius;
            let dy = (y as f32 - center) / radius;
            let distance = (dx * dx + dy * dy).sqrt();
            let index = (y * SIZE + x) * 4;
            if distance <= 1.0 {
                let hue = dy.atan2(dx).to_degrees().rem_euclid(360.0);
                let rgb = hsv_to_rgb(hue, distance, 1.0);
                pixels[index] = (rgb[0] * 255.0).round() as u8;
                pixels[index + 1] = (rgb[1] * 255.0).round() as u8;
                pixels[index + 2] = (rgb[2] * 255.0).round() as u8;
                pixels[index + 3] = 255;
            }
        }
    }
    Texture2D::from_rgba8(SIZE as u16, SIZE as u16, &pixels)
}

fn hsv_to_rgb(hue: f32, saturation: f32, value: f32) -> [f32; 3] {
    let h = hue.rem_euclid(360.0) / 60.0;
    let s = saturation.clamp(0.0, 1.0);
    let v = value.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - ((h.rem_euclid(2.0)) - 1.0).abs());
    let (r, g, b) = match h as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    [r + m, g + m, b + m]
}

fn rgb_to_hsv(rgb: [f32; 3]) -> (f32, f32, f32) {
    let r = rgb[0].clamp(0.0, 1.0);
    let g = rgb[1].clamp(0.0, 1.0);
    let b = rgb[2].clamp(0.0, 1.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let hue = if delta <= f32::EPSILON {
        0.0
    } else if max == r {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if max == g {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };
    let saturation = if max <= f32::EPSILON {
        0.0
    } else {
        delta / max
    };
    (hue.rem_euclid(360.0), saturation, max)
}

fn rgb_hex(rgb: [f32; 3]) -> String {
    format!(
        "{:02X}{:02X}{:02X}",
        (rgb[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgb[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgb[2].clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

/// Crops the four note heads out of the selected note skin once, so the color
/// editor can recolor them without decoding the full atlas on every frame.
fn load_note_preview_frames(skin: &str) -> [Option<NotePreviewFrame>; 4] {
    let skin = skin.trim();
    let skin_name = if skin.is_empty() || skin.eq_ignore_ascii_case("default") {
        "NOTE_assets"
    } else {
        skin
    };

    let png_path = format!("assets/images/noteSkins/{skin_name}.png");
    let png_path = if mod_support::resolve_asset_path(&png_path).is_file() {
        png_path
    } else {
        "assets/images/noteSkins/NOTE_assets.png".to_string()
    };
    let xml_path = format!("assets/images/noteSkins/{skin_name}.xml");
    let xml = mod_support::read_asset_text(&xml_path)
        .or_else(|_| mod_support::read_asset_text("assets/images/noteSkins/NOTE_assets.xml"))
        .ok();
    let (Some(xml), Ok(encoded)) = (xml, mod_support::read_asset_bytes(&png_path)) else {
        return std::array::from_fn(|_| None);
    };
    let Ok(decoded) = image::load_from_memory_with_format(&encoded, image::ImageFormat::Png) else {
        return std::array::from_fn(|_| None);
    };
    crop_note_preview_frames(&xml, &decoded.to_rgba8())
}

/// Crops the four note heads from a Sparrow atlas. Kept apart from the file
/// loading so the crop can be tested without the game assets.
fn crop_note_preview_frames(xml: &str, image: &image::RgbaImage) -> [Option<NotePreviewFrame>; 4] {
    let mut frames: [Option<NotePreviewFrame>; 4] = std::array::from_fn(|_| None);
    let atlas = NoteAtlas::from_xml(xml);

    for (lane, name) in ["purple", "blue", "green", "red"].iter().enumerate() {
        let Some(frame) = atlas.frame(name, 0) else {
            continue;
        };
        if frame.rotated {
            continue;
        }
        let x = frame.source.x.round().max(0.0) as u32;
        let y = frame.source.y.round().max(0.0) as u32;
        let width = frame.source.w.round().max(0.0) as u32;
        let height = frame.source.h.round().max(0.0) as u32;
        if width == 0
            || height == 0
            || x.saturating_add(width) > image.width()
            || y.saturating_add(height) > image.height()
        {
            continue;
        }

        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for py in y..y + height {
            for px in x..x + width {
                pixels.extend_from_slice(&image.get_pixel(px, py).0);
            }
        }
        frames[lane] = Some(NotePreviewFrame {
            width: width as usize,
            height: height as usize,
            pixels,
        });
    }
    frames
}

fn draw_note_arrow(cx: f32, cy: f32, size: f32, lane: usize, color: Color) {
    let base = [
        vec2(-0.50, -0.18),
        vec2(0.08, -0.18),
        vec2(0.08, -0.43),
        vec2(0.50, 0.0),
        vec2(0.08, 0.43),
        vec2(0.08, 0.18),
        vec2(-0.50, 0.18),
    ];
    let angle = match lane {
        0 => std::f32::consts::PI,
        1 => std::f32::consts::FRAC_PI_2,
        2 => -std::f32::consts::FRAC_PI_2,
        _ => 0.0,
    };
    let (sin, cos) = angle.sin_cos();
    let points: Vec<Vec2> = base
        .iter()
        .map(|point| {
            let x = point.x * size;
            let y = point.y * size;
            vec2(cx + x * cos - y * sin, cy + x * sin + y * cos)
        })
        .collect();
    for i in 1..points.len() - 1 {
        draw_triangle(points[0], points[i], points[i + 1], color);
    }
}

fn stepped_float_value(
    current: f32,
    direction: i32,
    step: f32,
    decimals: usize,
    min: f32,
    max: f32,
) -> f32 {
    let precision = 10_f32.powi(decimals as i32);
    let next = (current + step * direction as f32).clamp(min, max);
    (next * precision).round() / precision
}

fn psych_number(value: f32, decimals: usize) -> String {
    let mut formatted = format!("{:.*}", decimals, value);
    if formatted.contains('.') {
        while formatted.ends_with('0') {
            formatted.pop();
        }
        if formatted.ends_with('.') {
            formatted.pop();
        }
    }
    if formatted == "-0" {
        "0".to_string()
    } else {
        formatted
    }
}

/// Options shows friendly skin names while the stored value keeps the real
/// asset stem. `NOTE_assets-chip` is displayed as `Chip`.
fn note_skin_display_name(name: &str) -> String {
    const PREFIX: &str = "NOTE_assets-";
    let stripped = name
        .get(..PREFIX.len())
        .filter(|prefix| prefix.eq_ignore_ascii_case(PREFIX))
        .map(|_| &name[PREFIX.len()..])
        .unwrap_or(name);
    let mut chars = stripped.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => name.to_string(),
    }
}

fn discover_note_skins() -> Vec<String> {
    let mut skins = vec!["Default".to_string()];
    for directory in mod_support::asset_search_directories("assets/images/noteSkins") {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path
                .extension()
                .and_then(|value| value.to_str())
                .is_some_and(|value| value.eq_ignore_ascii_case("png"))
            {
                if let Some(stem) = path.file_stem().and_then(|value| value.to_str()) {
                    if !stem.eq_ignore_ascii_case("NOTE_assets")
                        && !skins.iter().any(|skin| skin.eq_ignore_ascii_case(stem))
                    {
                        skins.push(stem.to_string());
                    }
                }
            }
        }
    }
    skins
}

fn discover_splash_skins() -> Vec<String> {
    let mut skins = vec!["Psych".to_string()];
    for line in mod_support::merged_text_lines("assets/images/noteSplashes/list.txt") {
        if !skins.iter().any(|skin| skin.eq_ignore_ascii_case(&line)) {
            skins.push(line);
        }
    }
    skins
}

/// Reads the same discovered list as JS Engine
/// (`sounds/hitsounds/list.txt`). Names keep their display casing; the
/// playback layer lowercases the file stem.
fn discover_hitsounds() -> Vec<String> {
    let mut hitsounds: Vec<String> = Vec::new();
    for line in mod_support::merged_text_lines("assets/shared/sounds/hitsounds/list.txt") {
        if hitsounds
            .iter()
            .any(|hitsound| hitsound.eq_ignore_ascii_case(&line))
        {
            continue;
        }
        hitsounds.push(line);
    }
    hitsounds
}

/// JS Engine hides the Hitsound row when no list exists, but Rust keeps the
/// current value visible so legacy saves never lose the selection. `None`
/// follows JS Engine's `hitsoundType != 'none'` check.
fn hitsound_choices(current: &str) -> Vec<String> {
    let mut choices = discover_hitsounds();
    if !choices
        .iter()
        .any(|choice| choice.eq_ignore_ascii_case(current))
    {
        choices.push(current.to_string());
    }
    if !choices
        .iter()
        .any(|choice| choice.eq_ignore_ascii_case("None"))
    {
        choices.push("None".to_string());
    }
    choices
}

/// Psych stores rating styles in lowercase folders with spaces replaced by
/// dashes, so `VS Impostor` and `vs-impostor` must be treated as the same
/// option.
fn rating_style_key(name: &str) -> String {
    name.trim().to_ascii_lowercase().replace(' ', "-")
}

fn contains_rating_style(styles: &[String], name: &str) -> bool {
    let key = rating_style_key(name);
    styles.iter().any(|style| rating_style_key(style) == key)
}

fn discover_rating_styles() -> Vec<String> {
    let mut styles = vec!["Default".to_string()];
    // Keep the JS Engine styles visible even before their assets are copied
    // into `assets/images/ratings`; the loader falls back to Default when a
    // style has no textures.
    for style in [
        "Doki Doki+",
        "FIRE IN THE HOLE",
        "Kade",
        "NMCW",
        "TGT V4",
        "VS Impostor",
        "Yeahs",
    ] {
        if !contains_rating_style(&styles, style) {
            styles.push(style.to_string());
        }
    }
    for line in mod_support::merged_text_lines("assets/images/ratings/list.txt") {
        if !contains_rating_style(&styles, &line) {
            styles.push(line);
        }
    }
    for directory in mod_support::asset_search_directories("assets/images/ratings") {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
                continue;
            };
            if !name.eq_ignore_ascii_case("default") && !contains_rating_style(&styles, name) {
                styles.push(name.to_string());
            }
        }
    }
    styles
}

fn discover_rating_quotes() -> Vec<String> {
    crate::backend::rating_quotes::available_quote_sets()
}

fn discover_menu_songs() -> Vec<String> {
    let mut songs = vec!["Default".to_string(), "None".to_string()];
    for directory in mod_support::asset_search_directories("assets/music") {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let extension = path
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or_default();
            if !matches!(extension.to_ascii_lowercase().as_str(), "ogg" | "wav") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|value| value.to_str()) else {
                continue;
            };
            let Some(name) = stem
                .get(.."freakyMenu-".len())
                .filter(|prefix| prefix.eq_ignore_ascii_case("freakyMenu-"))
                .map(|_| &stem["freakyMenu-".len()..])
            else {
                continue;
            };
            if !name.is_empty() && !songs.iter().any(|song| song.eq_ignore_ascii_case(name)) {
                songs.push(name.to_string());
            }
        }
    }
    songs
}

#[cfg(test)]
mod tests {
    use super::{
        CheckboxVisual, MAIN_PAGE_CONTENT_HEIGHT, MAIN_PAGE_ITEM_COUNT, MAIN_PAGE_ITEM_HEIGHT,
        MAIN_PAGE_ITEM_SPACING, MAIN_PAGE_LABELS, MAIN_PAGE_TOP_PADDING, crop_note_preview_frames,
        discover_menu_songs, discover_note_skins, discover_rating_quotes, discover_rating_styles,
        discover_splash_skins, hsv_to_rgb, main_menu_scroll_target, note_skin_display_name,
        rating_style_key, rgb_hex, rgb_to_hsv, stepped_float_value,
    };
    use crate::objects::note_atlas::NoteAtlas;

    #[test]
    fn gameplay_changers_match_the_enabled_psych_build_and_ranges() {
        let source = include_str!("options.rs");
        for exact in [
            "Scroll Type",
            "Scroll Speed",
            "Playback Rate",
            "Health Gain Multiplier",
            "Health Loss Multiplier",
            "Instakill on Miss",
            "Practice Mode",
            "Botplay",
            "Play as Opponent",
            "Opponent Health Drain",
            "Health Drain Level",
            "0.35",
            "0.05",
            "2.5",
        ] {
            assert!(source.contains(exact), "missing {exact}");
        }
        let page = source
            .split("MenuPage::GameplayChangers =>")
            .nth(1)
            .expect("Gameplay Changers page exists")
            .split("MenuPage::Delay =>")
            .next()
            .expect("Gameplay Changers page is bounded");
        assert_eq!(page.matches("SettingRow::").count(), 11);
        assert!(page.contains("FloatKey::SongSpeed"));
        assert!(page.contains("FloatKey::DrainLevel"));
    }

    #[test]
    fn visual_settings_offer_independent_fps_and_memory_counters() {
        let source = include_str!("options.rs");
        assert!(source.contains("\"FPS Counter\""));
        assert!(source.contains("\"Memory Counter\""));
        assert!(source.contains("BoolKey::ShowMemory"));
    }

    #[test]
    fn visuals_and_ui_expose_the_js_engine_hud_toggles() {
        let source = include_str!("options.rs");
        for exact in [
            "\"Note Splashes\"",
            "\"Opponent Note Splashes\"",
            "\"Show NPS\"",
            "\"Show Combo\"",
            "\"Show Combo Numbers\"",
            "\"Show Ratings\"",
            "\"Show Notes\"",
            "\"Opponent Note Opacity\"",
            "\"Show Rendered Notes\"",
            "\"Botplay Watermark\"",
            "\"Botplay Text Fading\"",
            "\"Miss Rating\"",
            "\"Rating Quotes:\"",
            "\"Simple Rating Popups\"",
            "\"Rating Style:\"",
            "\"Menu Song:\"",
            "\"BF Icon Style:\"",
            "\"VS Nonsense V2\"",
            "\"Leather Engine\"",
            "\"Mic'd Up\"",
            "\"FPS Plus\"",
            "\"OS 'Engine'\"",
            "\"Health Bar Style:\"",
            "&[\"Vanilla\", \"Dave Engine\", \"Doki Doki+\"]",
            "\"Health Tweening\"",
            "\"FPS Update Frequency\"",
            "\"Show Peak RAM\"",
            "\"Show Debug Info\"",
        ] {
            assert!(source.contains(exact), "missing {exact}");
        }
        for key in [
            "BoolKey::NoteSplashes",
            "BoolKey::OppNoteSplashes",
            "BoolKey::ShowNps",
            "BoolKey::ShowComboNumbers",
            "BoolKey::ShowRatings",
            "BoolKey::ShowNotes",
            "BoolKey::ShowRenderedNotes",
            "BoolKey::BotplayWatermark",
            "BoolKey::BotplayTextFade",
            "BoolKey::MissRating",
            "BoolKey::SimplePopups",
            "StringKey::RatingType",
            "StringKey::RatingQuotes",
            "StringKey::MenuSong",
            "StringKey::BfIconStyle",
            "StringKey::HealthBarStyle",
            "FloatKey::OppNoteAlpha",
            "IntKey::FpsRate",
            "BoolKey::ShowMaxRam",
            "BoolKey::DebugInfo",
            "BoolKey::SmoothHealth",
        ] {
            assert!(source.contains(key), "missing {key}");
        }
    }

    #[test]
    fn optimization_page_exposes_the_js_engine_performance_toggles() {
        let source = include_str!("options.rs");
        let page = source
            .split("MenuPage::Optimization =>")
            .nth(1)
            .expect("Optimization page exists")
            .split("MenuPage::GameRendering =>")
            .next()
            .expect("Optimization page is bounded");
        assert_eq!(page.matches("SettingRow::").count(), 11);
        for exact in [
            "\"Chars & BG\"",
            "\"Light Opponent Strums\"",
            "\"Light Botplay Strums\"",
            "\"Light Player Strums\"",
            "\"Show Ratings\"",
            "\"Show Combo Numbers\"",
            "\"Show MS Popup\"",
            "\"Disable onSpawnNote Lua Calls\"",
            "\"Disable Hit Lua Calls\"",
            "\"Even LESS Botplay Lag\"",
            "\"Max Rendered Notes\"",
        ] {
            assert!(page.contains(exact), "missing {exact}");
        }
        for key in [
            "BoolKey::CharsAndBg",
            "BoolKey::OpponentLightStrum",
            "BoolKey::BotLightStrum",
            "BoolKey::PlayerLightStrum",
            "BoolKey::ShowRatings",
            "BoolKey::ShowComboNumbers",
            "BoolKey::ShowMs",
            "BoolKey::NoSpawnFunc",
            "BoolKey::NoHitFuncs",
            "BoolKey::LessBotLag",
            "IntKey::MaxNotes",
        ] {
            assert!(page.contains(key), "missing {key}");
        }
        assert!(MAIN_PAGE_LABELS.contains(&"OPTIMIZATION"));
        assert!(source.contains("MenuPage::Optimization => \"OPTIMIZATION SETTINGS\""));
    }

    #[test]
    fn game_rendering_page_exposes_the_classic_renderer_and_folder_action() {
        let source = include_str!("options.rs");
        let page = source
            .split("MenuPage::GameRendering =>")
            .nth(1)
            .expect("Game Rendering page exists")
            .split("MenuPage::Visuals =>")
            .next()
            .expect("Game Rendering page is bounded");
        assert_eq!(page.matches("SettingRow::").count(), 5);
        for exact in [
            "\"Classic Rendering Mode\"",
            "\"Video Framerate\"",
            "\"Lossless Screenshots\"",
            "\"JPEG Quality\"",
            "\"Render Song Folder\"",
            "ActionKey::RenderFolder",
            "assets/gameRenders",
        ] {
            assert!(page.contains(exact), "missing {exact}");
        }
        // FFmpeg-only options (bitrate, encoder, output path, GC rate) must
        // not appear because Rust Engine only ships the screenshot renderer.
        for absent in [
            "Video Bitrate",
            "Video Encoder",
            "Output Path",
            "Garbage Collection Rate",
            "Unlock Framerate",
        ] {
            assert!(!page.contains(absent), "unexpected {absent}");
        }
        for key in [
            "BoolKey::ClassicRendering",
            "BoolKey::LosslessScreenshots",
            "IntKey::RenderFps",
            "IntKey::JpegQuality",
        ] {
            assert!(page.contains(key), "missing {key}");
        }
        assert!(MAIN_PAGE_LABELS.contains(&"GAME RENDERING"));
        assert!(source.contains("MenuPage::GameRendering => \"GAME RENDERING SETTINGS\""));
    }

    #[test]
    fn main_menu_camera_keeps_every_category_inside_the_content_area() {
        assert_eq!(main_menu_scroll_target(0), 0.0);
        let last = MAIN_PAGE_ITEM_COUNT - 1;
        assert!(
            main_menu_scroll_target(last) > 0.0,
            "the last category must scroll into view"
        );
        for selected in 0..MAIN_PAGE_ITEM_COUNT {
            let y = MAIN_PAGE_TOP_PADDING + selected as f32 * MAIN_PAGE_ITEM_SPACING
                - main_menu_scroll_target(selected);
            assert!(y >= 0.0, "category {selected} is above the content area");
            assert!(
                y + MAIN_PAGE_ITEM_HEIGHT <= MAIN_PAGE_CONTENT_HEIGHT,
                "category {selected} overflows the content area"
            );
        }
        let source = include_str!("options.rs");
        assert!(source.contains("self.main_scroll"));
        assert!(source.contains("MAIN_PAGE_CAMERA_LERP"));
    }

    #[test]
    fn asset_dependent_choices_keep_safe_defaults() {
        let styles = discover_rating_styles();
        assert!(styles.iter().any(|style| style == "Default"));
        assert!(styles.iter().any(|style| style == "VS Impostor"));
        for (index, style) in styles.iter().enumerate() {
            let key = rating_style_key(style);
            assert!(
                !styles[..index]
                    .iter()
                    .any(|other| rating_style_key(other) == key),
                "duplicate rating style option: {style}"
            );
        }

        let quotes = discover_rating_quotes();
        assert!(quotes.iter().any(|quote| quote == "Psych Quotes"));
        assert!(quotes.iter().any(|quote| quote == "Quotes"));

        let songs = discover_menu_songs();
        assert!(songs.iter().any(|song| song == "Default"));
        assert!(songs.iter().any(|song| song == "None"));
    }

    #[test]
    fn time_bar_choices_include_modern_and_no_bar_modes() {
        let source = include_str!("options.rs");
        for choice in [
            "\"Modern Time\"",
            "\"Song Name + Time\"",
            "\"Time Left (No Bar)\"",
            "\"Time Elapsed (No Bar)\"",
            "\"Modern Time (No Bar)\"",
        ] {
            assert!(source.contains(choice), "missing {choice}");
        }
    }

    #[test]
    fn graphics_settings_offer_unlimited_fps_and_a_configurable_cap() {
        let source = include_str!("options.rs");
        assert!(source.contains("\"Unlimited FPS\""));
        assert!(source.contains("BoolKey::UnlimitedFps"));
        assert!(source.contains("IntKey::Framerate"));
        assert!(source.contains("\"UNLIMITED\""));
    }

    #[test]
    fn hitsound_volume_can_step_up_from_zero_without_rounding_back_to_zero() {
        let next = stepped_float_value(0.0, 1, 0.1, 2, 0.0, 1.0);
        assert!((next - 0.1).abs() < 0.0001);

        let next = stepped_float_value(next, 1, 0.1, 2, 0.0, 1.0);
        assert!((next - 0.2).abs() < 0.0001);
    }

    #[test]
    fn note_color_editor_hsv_roundtrip_and_hex_are_stable() {
        let color = [194.0 / 255.0, 75.0 / 255.0, 153.0 / 255.0];
        let (hue, saturation, value) = rgb_to_hsv(color);
        let restored = hsv_to_rgb(hue, saturation, value);
        for channel in 0..3 {
            assert!((restored[channel] - color[channel]).abs() < 0.0001);
        }
        assert_eq!(rgb_hex(color), "C24B99");
        assert_eq!(hsv_to_rgb(0.0, 1.0, 1.0), [1.0, 0.0, 0.0]);
    }

    #[test]
    fn note_color_editor_is_a_main_option_and_not_a_visuals_row() {
        let note_colors = MAIN_PAGE_LABELS
            .iter()
            .position(|label| *label == "NOTE COLORS")
            .expect("Note Colors entry");
        let delay = MAIN_PAGE_LABELS
            .iter()
            .position(|label| *label == "ADJUST DELAY AND COMBO")
            .expect("Delay entry");
        assert_eq!(note_colors, 0, "Note Colors must be the first entry");
        assert!(note_colors < delay, "Note Colors must come before Delay");
        let source = include_str!("options.rs");

        let visuals = source
            .split("MenuPage::Visuals =>")
            .nth(1)
            .expect("Visuals page exists")
            .split("MenuPage::Gameplay =>")
            .next()
            .expect("Visuals page is bounded");
        assert!(!visuals.contains("\"Note Colors\""));
        assert!(visuals.contains("\"Disable Note RGB\""));
        assert!(source.contains("arrowRGBPixel"));
    }

    #[test]
    fn visual_skin_lists_always_include_default_psych_entries() {
        assert!(discover_note_skins().iter().any(|skin| skin == "Default"));
        assert!(discover_splash_skins().iter().any(|skin| skin == "Psych"));
    }

    #[test]
    fn note_skin_labels_hide_the_asset_prefix_and_capitalize_the_name() {
        assert_eq!(note_skin_display_name("NOTE_assets-chip"), "Chip");
        assert_eq!(note_skin_display_name("note_assets-MySkin"), "MySkin");
        assert_eq!(note_skin_display_name("Default"), "Default");
        assert_eq!(note_skin_display_name("NOTE_assets-"), "NOTE_assets-");
    }

    #[test]
    fn note_color_editor_previews_crop_every_lane_from_the_atlas() {
        let mut image = image::RgbaImage::from_pixel(8, 8, image::Rgba([0, 0, 0, 0]));
        let colors = [
            image::Rgba([255, 0, 0, 255]),
            image::Rgba([0, 255, 0, 255]),
            image::Rgba([0, 0, 255, 255]),
            image::Rgba([255, 255, 0, 255]),
        ];
        for (lane, color) in colors.iter().enumerate() {
            for y in 0..2 {
                for x in 0..2 {
                    image.put_pixel(lane as u32 * 2 + x, y, *color);
                }
            }
        }
        let xml = r#"<TextureAtlas imagePath="notes.png">
            <SubTexture name="purple0000" x="0" y="0" width="2" height="2"/>
            <SubTexture name="blue0000" x="2" y="0" width="2" height="2"/>
            <SubTexture name="green0000" x="4" y="0" width="2" height="2"/>
            <SubTexture name="red0000" x="6" y="0" width="2" height="2"/>
        </TextureAtlas>"#;

        let frames = crop_note_preview_frames(xml, &image);
        for (lane, frame) in frames.iter().enumerate() {
            let frame = frame
                .as_ref()
                .unwrap_or_else(|| panic!("missing note head for lane {lane}"));
            assert_eq!((frame.width, frame.height), (2, 2));
            assert_eq!(frame.pixels.len(), 16);
            assert_eq!(&frame.pixels[..4], &colors[lane].0);
            assert_eq!(&frame.pixels[12..], &colors[lane].0);
        }
    }

    #[test]
    fn note_color_editor_preview_crop_skips_rotated_and_out_of_bounds_frames() {
        let image = image::RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255]));
        let xml = r#"<TextureAtlas imagePath="notes.png">
            <SubTexture name="purple0000" x="0" y="0" width="2" height="2" rotated="true"/>
            <SubTexture name="blue0000" x="3" y="0" width="2" height="2"/>
            <SubTexture name="green0000" x="0" y="0" width="2" height="2"/>
        </TextureAtlas>"#;

        let frames = crop_note_preview_frames(xml, &image);
        assert!(frames[0].is_none());
        assert!(frames[1].is_none());
        assert!(frames[2].is_some());
        assert!(frames[3].is_none());
    }

    #[test]
    fn checkbox_atlas_has_original_psych_animation_prefixes() {
        let Ok(xml) = std::fs::read_to_string("assets/images/checkboxanim.xml") else {
            return;
        };
        let atlas = NoteAtlas::from_xml(&xml);
        assert_eq!(atlas.frames_by_prefix("checkbox").len(), 1);
        assert_eq!(atlas.frames_by_prefix("checkbox anim").len(), 10);
        assert_eq!(atlas.frames_by_prefix("checkbox anim reverse").len(), 8);
        assert_eq!(atlas.frames_by_prefix("checkbox finish").len(), 1);
    }

    #[test]
    fn checkbox_plays_original_checked_and_unchecked_transition_states() {
        let Ok(xml) = std::fs::read_to_string("assets/images/checkboxanim.xml") else {
            return;
        };
        let atlas = NoteAtlas::from_xml(&xml);
        let mut checkbox = CheckboxVisual::new(false);
        checkbox.set_value(true);
        assert_eq!(checkbox.animation, "checkbox anim");
        checkbox.update(1.0, &atlas);
        assert_eq!(checkbox.animation, "checkbox finish");

        checkbox.set_value(false);
        assert_eq!(checkbox.animation, "checkbox anim reverse");
        checkbox.update(1.0, &atlas);
        assert_eq!(checkbox.animation, "checkbox");
    }
}
