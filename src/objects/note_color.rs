//! JS Engine compatible Note Color Styles.
//!
//! The upstream engine recolors note sprites with an `RGBPalette` shader. Rust
//! Engine bakes flat textures, so the styles here use three small texture sets
//! built once per song:
//!
//! * Grayscale: the atlas recolored with JS Engine's `getGray()` palette.
//! * Char-Based / Rainbow: a white silhouette tinted per note.
//! * Quant-Based: one pre-baked palette per quant index used by the chart.
//!
//! None of these touch the default Normal path, and the largest extra texture
//! set is the single grayscale/silhouette atlas instead of 32 Rainbow atlases.

use crate::backend::BpmChange;
use macroquad::prelude::{Color, Texture2D};

/// JS Engine `CoolUtil.quantSteps`: 4th through 6144th notes.
pub const QUANT_STEPS: [i64; 20] = [
    1536, 768, 512, 384, 256, 192, 128, 96, 64, 48, 32, 24, 16, 12, 8, 6, 4, 3, 2, 1,
];

/// JS Engine `RGBPalettePool.rainbowSteps`.
pub const RAINBOW_STEPS: usize = 32;

const WHITE: [f32; 3] = [1.0, 1.0, 1.0];

const fn rgb(value: u32) -> [f32; 3] {
    [
        ((value >> 16) & 0xFF) as f32 / 255.0,
        ((value >> 8) & 0xFF) as f32 / 255.0,
        (value & 0xFF) as f32 / 255.0,
    ]
}

/// `RGBPalettePool.getGray()`.
pub const GRAY_PALETTE: [[f32; 3]; 3] = [rgb(0xA0A0A0), WHITE, rgb(0x424242)];

/// A palette that turns every colored pixel into white while preserving the
/// dark outline. Tinting this atlas produces a flat style color.
pub const SILHOUETTE_PALETTE: [[f32; 3]; 3] = [WHITE, WHITE, WHITE];

/// `ClientPrefs.quantRGB`, in the same order as `QUANT_STEPS`.
pub const QUANT_PALETTES: [[[f32; 3]; 3]; 20] = [
    [rgb(0xF9393F), WHITE, rgb(0x651038)],
    [rgb(0x3A48F5), WHITE, rgb(0x0C3D60)],
    [rgb(0xB200FF), WHITE, rgb(0x57007F)],
    [rgb(0xFFD800), WHITE, rgb(0x4D4100)],
    [rgb(0xFF00DC), WHITE, rgb(0x740066)],
    [rgb(0xFF6A00), WHITE, rgb(0x652800)],
    [rgb(0x00FFFF), WHITE, rgb(0x004B5E)],
    [rgb(0x12FA05), WHITE, rgb(0x0A4447)],
    [rgb(0xFF7F7F), WHITE, rgb(0x592C2C)],
    [rgb(0xD67FFF), WHITE, rgb(0x5F3870)],
    [rgb(0x00FF90), WHITE, rgb(0x003921)],
    [rgb(0x7F3300), WHITE, rgb(0x401800)],
    [rgb(0x007F0E), WHITE, rgb(0x003404)],
    [rgb(0x230093), WHITE, rgb(0x0F0043)],
    [rgb(0xE7E7E7), WHITE, rgb(0x2A2A2A)],
    [rgb(0x00AB64), WHITE, rgb(0x00321E)],
    [rgb(0x000000), WHITE, rgb(0x000000)],
    [rgb(0xA69C52), WHITE, rgb(0x2F2D17)],
    [rgb(0xFFF9AB), WHITE, rgb(0x45442F)],
    [rgb(0xFF6A00), WHITE, rgb(0x652800)],
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NoteColorStyle {
    #[default]
    Normal,
    QuantBased,
    CharBased,
    Grayscale,
    Rainbow,
}

impl NoteColorStyle {
    /// Parses the persisted JS Engine display name. Unknown values fall back to
    /// Normal so a hand-edited save can never break gameplay.
    pub fn from_value(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "quant-based" | "quant based" | "quant" => Self::QuantBased,
            "char-based" | "char based" | "char" => Self::CharBased,
            "grayscale" | "greyscale" => Self::Grayscale,
            "rainbow" => Self::Rainbow,
            _ => Self::Normal,
        }
    }

    pub fn is_normal(self) -> bool {
        self == Self::Normal
    }

    /// Multiplicative tint applied to the style texture. Grayscale and
    /// Quant-Based use pre-baked textures, so their tint stays white.
    pub fn tint(
        self,
        note_time: f32,
        _base_bpm: f32,
        _bpm_changes: &[BpmChange],
        rainbow_time_seconds: f32,
        crochet_ms: f32,
        character_color: [u8; 3],
    ) -> Color {
        match self {
            Self::Normal | Self::Grayscale | Self::QuantBased => white(),
            Self::CharBased => color_from_rgb(char_palette(character_color)[0]),
            Self::Rainbow => color_from_rgb(rainbow_main(rainbow_hue(
                note_time,
                rainbow_time_seconds,
                crochet_ms,
            ))),
        }
    }

    /// Main color used to tint splashes when the style texture was not baked.
    pub fn main_color(
        self,
        note_time: f32,
        base_bpm: f32,
        bpm_changes: &[BpmChange],
        rainbow_time_seconds: f32,
        crochet_ms: f32,
        character_color: [u8; 3],
    ) -> Color {
        match self {
            Self::Normal | Self::Grayscale => white(),
            Self::QuantBased => {
                let index = quant_index(note_time, base_bpm, bpm_changes);
                color_from_rgb(QUANT_PALETTES[index][0])
            }
            Self::CharBased => color_from_rgb(char_palette(character_color)[0]),
            Self::Rainbow => color_from_rgb(rainbow_main(rainbow_hue(
                note_time,
                rainbow_time_seconds,
                crochet_ms,
            ))),
        }
    }
}

pub fn white() -> Color {
    Color::new(1.0, 1.0, 1.0, 1.0)
}

pub fn color_from_rgb(color: [f32; 3]) -> Color {
    Color::new(color[0], color[1], color[2], 1.0)
}

/// Replicates `CoolUtil.checkNoteQuant`'s quant index selection.
pub fn quant_index(note_time: f32, base_bpm: f32, bpm_changes: &[BpmChange]) -> usize {
    if !note_time.is_finite() {
        return QUANT_STEPS.len() - 1;
    }

    let mut bpm = if base_bpm.is_finite() && base_bpm > 0.0 {
        base_bpm
    } else {
        100.0
    };
    let mut time = note_time;

    // bpmChanges is sorted by songTime; use the last change at or before the
    // note, exactly like Conductor.bpmChangeMap in JS Engine.
    for change in bpm_changes.iter().rev() {
        if time >= change.songTime {
            if change.bpm.is_finite() && change.bpm > 0.0 {
                bpm = change.bpm;
            }
            time -= change.songTime;
            break;
        }
    }

    if !time.is_finite() || !bpm.is_finite() || bpm <= 0.0 {
        return QUANT_STEPS.len() - 1;
    }

    let beat = (time / ((60.0 / bpm) * 1000.0) * 1536.0).round() as i64;
    QUANT_STEPS
        .iter()
        .position(|step| beat % step == 0)
        .unwrap_or(QUANT_STEPS.len() - 1)
}

/// `ClientPrefs.rainbowTime` is expressed in seconds; zero falls back to the
/// song's crochet, matching JS Engine's `Note.updateRGBColors`.
pub fn rainbow_hue(note_time: f32, rainbow_time_seconds: f32, crochet_ms: f32) -> f32 {
    let rainbow_time = if rainbow_time_seconds != 0.0 {
        rainbow_time_seconds * 1000.0
    } else {
        crochet_ms
    };
    if !rainbow_time.is_finite() || rainbow_time.abs() < f32::EPSILON {
        return 0.0;
    }
    (note_time / rainbow_time * 360.0).rem_euclid(360.0)
}

/// Returns the main color for a hue using the same 32 discrete steps as JS
/// Engine's `RGBPalettePool.getRainbow`.
pub fn rainbow_main(hue: f32) -> [f32; 3] {
    let index = ((hue / 360.0 * RAINBOW_STEPS as f32).floor() as i32)
        .rem_euclid(RAINBOW_STEPS as i32) as usize;
    hsv_to_rgb(index as f32 * 360.0 / RAINBOW_STEPS as f32, 1.0, 1.0)
}

#[allow(dead_code)]
pub fn rainbow_palette(hue: f32) -> [[f32; 3]; 3] {
    let main = rainbow_main(hue);
    [main, WHITE, darken(main, 0.7)]
}

pub fn char_palette(health: [u8; 3]) -> [[f32; 3]; 3] {
    let main = [
        health[0] as f32 / 255.0,
        health[1] as f32 / 255.0,
        health[2] as f32 / 255.0,
    ];
    [main, WHITE, darken(main, 0.7)]
}

fn darken(color: [f32; 3], factor: f32) -> [f32; 3] {
    [
        (color[0] * factor).clamp(0.0, 1.0),
        (color[1] * factor).clamp(0.0, 1.0),
        (color[2] * factor).clamp(0.0, 1.0),
    ]
}

/// Haxe `FlxColor.fromHSB` compatible HSV conversion.
fn hsv_to_rgb(hue: f32, saturation: f32, brightness: f32) -> [f32; 3] {
    let hue = hue.rem_euclid(360.0);
    let saturation = saturation.clamp(0.0, 1.0);
    let brightness = brightness.clamp(0.0, 1.0);
    let chroma = brightness * saturation;
    let section = hue / 60.0;
    let secondary = chroma * (1.0 - (section % 2.0 - 1.0).abs());
    let (red, green, blue) = match section.floor() as i32 {
        0 => (chroma, secondary, 0.0),
        1 => (secondary, chroma, 0.0),
        2 => (0.0, chroma, secondary),
        3 => (0.0, secondary, chroma),
        4 => (secondary, 0.0, chroma),
        _ => (chroma, 0.0, secondary),
    };
    let match_value = brightness - chroma;
    [
        (red + match_value).clamp(0.0, 1.0),
        (green + match_value).clamp(0.0, 1.0),
        (blue + match_value).clamp(0.0, 1.0),
    ]
}

/// Extra textures generated only when a non-Normal style is selected.
#[derive(Default)]
pub struct NoteColorTextures {
    pub gray_note: Option<Texture2D>,
    pub gray_pixel_note: Option<Texture2D>,
    pub gray_pixel_end: Option<Texture2D>,
    pub gray_splash: Option<Texture2D>,
    pub gray_pixel_splash: Option<Texture2D>,
    pub gray_electric_splash: Option<Texture2D>,
    pub gray_electric_pixel_splash: Option<Texture2D>,

    pub tinted_note: Option<Texture2D>,
    pub tinted_pixel_note: Option<Texture2D>,
    pub tinted_pixel_end: Option<Texture2D>,
    pub tinted_splash: Option<Texture2D>,
    pub tinted_pixel_splash: Option<Texture2D>,
    pub tinted_electric_splash: Option<Texture2D>,
    pub tinted_electric_pixel_splash: Option<Texture2D>,

    pub quant_notes: Vec<Texture2D>,
    pub quant_pixel_notes: Vec<Texture2D>,
    pub quant_splashes: Vec<Texture2D>,
    pub quant_pixel_splashes: Vec<Texture2D>,
    pub quant_slots: [Option<usize>; QUANT_STEPS.len()],
}

impl NoteColorTextures {
    pub fn is_empty(&self) -> bool {
        self.gray_note.is_none() && self.tinted_note.is_none() && self.quant_notes.is_empty()
    }

    /// Iterates over every generated texture so global filter changes also
    /// apply to the Note Color Style atlases.
    pub fn iter(&self) -> impl Iterator<Item = &Texture2D> {
        self.gray_note
            .iter()
            .chain(self.gray_pixel_note.iter())
            .chain(self.gray_pixel_end.iter())
            .chain(self.gray_splash.iter())
            .chain(self.gray_pixel_splash.iter())
            .chain(self.gray_electric_splash.iter())
            .chain(self.gray_electric_pixel_splash.iter())
            .chain(self.tinted_note.iter())
            .chain(self.tinted_pixel_note.iter())
            .chain(self.tinted_pixel_end.iter())
            .chain(self.tinted_splash.iter())
            .chain(self.tinted_pixel_splash.iter())
            .chain(self.tinted_electric_splash.iter())
            .chain(self.tinted_electric_pixel_splash.iter())
            .chain(self.quant_notes.iter())
            .chain(self.quant_pixel_notes.iter())
            .chain(self.quant_splashes.iter())
            .chain(self.quant_pixel_splashes.iter())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        NoteColorStyle, QUANT_PALETTES, QUANT_STEPS, char_palette, hsv_to_rgb, quant_index,
        rainbow_hue, rainbow_main, rainbow_palette,
    };
    use crate::backend::BpmChange;

    fn change(song_time: f32, bpm: f32) -> BpmChange {
        BpmChange {
            songTime: song_time,
            stepTime: 0.0,
            bpm,
        }
    }

    #[test]
    fn style_names_match_js_engine_and_unknown_values_fall_back_to_normal() {
        assert_eq!(NoteColorStyle::from_value("Normal"), NoteColorStyle::Normal);
        assert_eq!(
            NoteColorStyle::from_value("Quant-Based"),
            NoteColorStyle::QuantBased
        );
        assert_eq!(
            NoteColorStyle::from_value("char-based"),
            NoteColorStyle::CharBased
        );
        assert_eq!(
            NoteColorStyle::from_value("Grayscale"),
            NoteColorStyle::Grayscale
        );
        assert_eq!(
            NoteColorStyle::from_value("RAINBOW"),
            NoteColorStyle::Rainbow
        );
        assert_eq!(
            NoteColorStyle::from_value("not-a-style"),
            NoteColorStyle::Normal
        );
    }

    #[test]
    fn style_tints_match_js_engine_palette_main_colors() {
        let rainbow = NoteColorStyle::Rainbow.tint(0.0, 100.0, &[], 5.0, 600.0, [0, 0, 0]);
        assert!((rainbow.r - 1.0).abs() < 0.001);
        assert!((rainbow.g - 0.0).abs() < 0.001);
        assert!((rainbow.b - 0.0).abs() < 0.001);

        let quant = NoteColorStyle::QuantBased.main_color(600.0, 100.0, &[], 5.0, 600.0, [0, 0, 0]);
        assert!((quant.r - 0xF9 as f32 / 255.0).abs() < 0.001);

        let gray = NoteColorStyle::Grayscale.tint(600.0, 100.0, &[], 5.0, 600.0, [1, 2, 3]);
        assert_eq!(gray, super::white());

        let character =
            NoteColorStyle::CharBased.tint(600.0, 100.0, &[], 5.0, 600.0, [255, 128, 0]);
        assert!((character.r - 1.0).abs() < 0.001);
        assert!((character.g - 128.0 / 255.0).abs() < 0.001);
        assert_eq!(character.b, 0.0);
    }

    #[test]
    fn quant_index_follows_js_engine_quant_steps_at_fixed_bpm() {
        // 100 BPM: one beat = 600 ms, one 1/1536 beat = 0.390625 ms.
        assert_eq!(quant_index(0.0, 100.0, &[]), 0);
        assert_eq!(quant_index(600.0, 100.0, &[]), 0);
        assert_eq!(quant_index(300.0, 100.0, &[]), 1);
        assert_eq!(quant_index(150.0, 100.0, &[]), 3);
        assert_eq!(quant_index(75.0, 100.0, &[]), 5);
        assert_eq!(QUANT_STEPS[0], 1536);
        assert_eq!(QUANT_STEPS[19], 1);
    }

    #[test]
    fn quant_index_uses_the_last_bpm_change_before_the_note() {
        let changes = [change(1000.0, 200.0), change(5000.0, 50.0)];
        // After the 1000 ms change: one beat = 300 ms.
        assert_eq!(quant_index(1150.0, 100.0, &changes), 1);
        // Before any change the chart BPM is still used.
        assert_eq!(quant_index(900.0, 200.0, &changes), 0);
        // After the 5000 ms change: one beat = 1200 ms, so 300 ms is a 1/4 beat.
        assert_eq!(quant_index(5300.0, 100.0, &changes), 3);
    }

    #[test]
    fn rainbow_hue_uses_seconds_and_falls_back_to_crochet() {
        assert!((rainbow_hue(5000.0, 5.0, 600.0) - 360.0 % 360.0).abs() < 0.001);
        assert!((rainbow_hue(2500.0, 5.0, 600.0) - 180.0).abs() < 0.001);
        assert!((rainbow_hue(300.0, 0.0, 600.0) - 180.0).abs() < 0.001);
        assert_eq!(rainbow_hue(100.0, 0.0, 0.0), 0.0);
    }

    #[test]
    fn rainbow_palette_uses_32_steps_white_and_darkened_main() {
        let red = rainbow_palette(0.0);
        assert_eq!(red[0], [1.0, 0.0, 0.0]);
        assert_eq!(red[1], [1.0, 1.0, 1.0]);
        assert!((red[2][0] - 0.7).abs() < 0.001);
        assert_eq!(red[2][1], 0.0);

        // 11.25 degrees is exactly one step at 32 samples per turn.
        assert_eq!(rainbow_palette(0.0)[0], rainbow_palette(11.249)[0]);
        assert_eq!(rainbow_main(0.0), rainbow_main(360.0));
        assert_ne!(rainbow_main(0.0), rainbow_main(11.25));
    }

    #[test]
    fn char_palette_matches_js_engine_health_colors() {
        let palette = char_palette([255, 128, 0]);
        assert_eq!(palette[0], [1.0, 128.0 / 255.0, 0.0]);
        assert_eq!(palette[1], [1.0, 1.0, 1.0]);
        assert!((palette[2][0] - 0.7).abs() < 0.001);
        assert!((palette[2][1] - 0.7 * 128.0 / 255.0).abs() < 0.001);
        assert_eq!(palette[2][2], 0.0);
    }

    #[test]
    fn hsv_conversion_matches_primary_hues() {
        assert_eq!(hsv_to_rgb(0.0, 1.0, 1.0), [1.0, 0.0, 0.0]);
        assert_eq!(hsv_to_rgb(120.0, 1.0, 1.0), [0.0, 1.0, 0.0]);
        assert_eq!(hsv_to_rgb(240.0, 1.0, 1.0), [0.0, 0.0, 1.0]);
        assert_eq!(hsv_to_rgb(360.0, 1.0, 1.0), [1.0, 0.0, 0.0]);
    }

    #[test]
    fn quant_palettes_keep_js_engine_main_colors() {
        assert_eq!(QUANT_PALETTES[0][0], rgb(0xF9393F));
        assert_eq!(QUANT_PALETTES[16][0], [0.0, 0.0, 0.0]);
    }

    const fn rgb(value: u32) -> [f32; 3] {
        [
            ((value >> 16) & 0xFF) as f32 / 255.0,
            ((value >> 8) & 0xFF) as f32 / 255.0,
            (value & 0xFF) as f32 / 255.0,
        ]
    }
}
