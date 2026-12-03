#![allow(non_snake_case, dead_code)]

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use serde_json::Value;

use macroquad::audio::{
    PlaySoundParams, Sound, load_sound_from_bytes, play_sound, set_sound_volume, stop_sound,
};
#[cfg(not(target_arch = "wasm32"))]
use macroquad::audio::{
    SoundPlayback, pause_sound, play_sound_with_handle, play_sounds_synced, resume_sound,
};
use macroquad::miniquad::{BlendFactor, BlendState, BlendValue, Equation};
use macroquad::prelude::*;

use crate::backend::lua_events::LuaEventApi;
use crate::backend::lua_gameplay::{
    LuaGameplayApi, LuaGameplayCommand, LuaSoundState, psych_sound_tag,
};
use crate::backend::lua_input::LuaInputApi;
use crate::backend::lua_property_bridge::{
    LuaMethodCall, LuaPropertyBridge, LuaPropertyGroup, LuaPropertyWrite,
};
use crate::backend::lua_rust::{LuaRustApi, LuaRustCommand};
use crate::backend::lua_save::LuaSaveApi;
use crate::backend::lua_scheduler::{
    LuaSchedulerApi, LuaSchedulerCommand, LuaTimer, LuaTween, LuaTweenProperty,
};
use crate::backend::lua_scripts::{LuaScriptApi, LuaScriptCommand};
use crate::backend::lua_shaders::{self, LuaShaderApi, LuaShaderCommand};
use crate::backend::lua_sprite::{LuaSprite, LuaSpriteApi, LuaSpriteCommand};
use crate::backend::lua_substate::{LuaSubstateApi, LuaSubstateCommand};
use crate::backend::lua_text::{LuaText, LuaTextApi, LuaTextCommand};
use crate::backend::lua_utilities;
use crate::backend::lua_video::{LuaVideoApi, LuaVideoCommand, detect_start_video};
use crate::backend::rating_quotes::{self, RatingQuote};
use crate::backend::script_runtime::{ScriptManager, ScriptValue};
use crate::backend::video_player::VideoPlayer;
use crate::backend::{
    ChartEvent, ChartSection, Conductor, Rating, SongChart, find_song_audio, mod_support,
};
use crate::canvas::{CANVAS_HEIGHT, CANVAS_WIDTH, set_canvas_camera};
use crate::objects::{
    ABotSpeaker, Bar, CharacterSprite, GameCamera, HealthIcon, HudPopup, HudTextPopup, Note,
    NoteAtlas, NoteColorStyle, NoteColorTextures, NoteHoldCover, NoteHoldCoverAssets, NoteSplash,
    StageWorld, StrumAnimation, StrumNote, default_note_atlas, default_note_splash_atlas,
    note_color, note_rgb, vanilla_song_stage,
};
use crate::states::client_prefs::ClientPrefs;
use crate::states::controls::GamepadInput;
use crate::states::countdown::{
    COUNTDOWN_PRE_DELAY_SECONDS, CountdownAssets, countdown_beat_progress,
    countdown_duration_seconds, countdown_song_position, countdown_start_position_ms,
    countdown_tick,
};

#[derive(Clone, Debug, Default)]
struct LuaRustCamera {
    tag: String,
    attached_texts: Vec<String>,
    copies_hud_filters: bool,
    angle: f32,
    zoom: f32,
    scroll: Vec2,
}

#[derive(Clone, Debug)]
struct LuaCustomSubstate {
    name: String,
    pause_game: bool,
    display_order: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LuaSongAction {
    Restart {
        skip_transition: bool,
    },
    Exit {
        skip_transition: bool,
    },
    LoadSong {
        name: String,
        difficulty: Option<i64>,
    },
    ChangeDifficulty {
        index: usize,
    },
    OpenOptions,
}

#[derive(Clone, Copy, Debug)]
struct LuaMusicFade {
    elapsed: f32,
    duration: f32,
    start_volume: f32,
    target_volume: f32,
}

struct LuaPendingSound {
    sound: String,
    volume: f32,
    tag: Option<String>,
    looped: bool,
    fade: Option<LuaMusicFade>,
    paused: bool,
}

#[cfg(not(target_arch = "wasm32"))]
struct LuaTaggedSound {
    #[allow(dead_code)]
    sound: Sound,
    playback: SoundPlayback,
    original_tag: String,
    volume: f32,
    pitch: f32,
    looped: bool,
    paused: bool,
    fade: Option<LuaMusicFade>,
}

/// Resolves a Psych logical audio/image path and strips the optional
/// `assets/<folder>/` prefix used by script authors.
fn lua_audio_asset_name(raw: &str, folder: &str) -> Option<String> {
    let normalized = raw.trim().replace('\\', "/");
    if normalized.is_empty()
        || normalized.starts_with('/')
        || normalized.contains(':')
        || normalized
            .split('/')
            .any(|part| part == ".." || part == ".")
    {
        return None;
    }
    let mut asset = normalized
        .strip_prefix("assets/")
        .unwrap_or(&normalized)
        .trim_start_matches('/');
    let folder_prefix = format!("{folder}/");
    if let Some(rest) = asset.strip_prefix(&folder_prefix) {
        asset = rest;
    }
    let asset = asset.trim_start_matches('/');
    if asset.is_empty() {
        None
    } else {
        Some(asset.to_string())
    }
}

fn argb_color(value: u32) -> Color {
    Color::from_rgba(
        ((value >> 16) & 0xff) as u8,
        ((value >> 8) & 0xff) as u8,
        (value & 0xff) as u8,
        ((value >> 24) & 0xff) as u8,
    )
}

fn difficulty_name_from_chart_path(chart_path: &Path, song_name: &str) -> String {
    let stem = chart_path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .replace('_', "-");
    let song = song_name.trim().to_ascii_lowercase().replace(' ', "-");
    let suffix = stem
        .strip_prefix(&song)
        .unwrap_or(&stem)
        .trim_start_matches(['-', '_'])
        .trim();

    if suffix.is_empty() {
        return "Normal".to_string();
    }

    let readable = suffix.replace(['-', '_'], " ");
    let words = readable
        .split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => {
                    first.to_uppercase().collect::<String>() + &chars.as_str().to_ascii_lowercase()
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ");

    if words.is_empty() {
        "Normal".to_string()
    } else {
        words
    }
}

const LUA_POSTPROCESS_VERTEX_SHADER: &str = r#"#version 100
attribute vec3 position;
attribute vec2 texcoord;
varying lowp vec2 vTexCoord;
uniform mat4 Model;
uniform mat4 Projection;
void main() {
    gl_Position = Projection * Model * vec4(position, 1.0);
    vTexCoord = texcoord;
}
"#;

const LUA_SPRITE_VERTEX_SHADER: &str = r#"#version 100
attribute vec3 position;
attribute vec2 texcoord;
attribute vec4 color0;
varying lowp vec2 vTexCoord;
varying lowp vec4 vColor;
uniform mat4 Model;
uniform mat4 Projection;
void main() {
    gl_Position = Projection * Model * vec4(position, 1.0);
    vTexCoord = texcoord;
    vColor = color0 / 255.0;
}
"#;

fn is_shader_input_uniform(trimmed: &str) -> bool {
    if !trimmed.starts_with("uniform ") {
        return false;
    }
    let declaration = trimmed.trim_end_matches(';').trim();
    [" bitmap", " iChannel0", " Texture", " openfl_Alphav"]
        .iter()
        .any(|name| declaration.ends_with(name))
}

/// Keeps the regular source-alpha blend used by unshaded draws.
///
/// Miniquad disables color blending by default for custom pipelines. Without
/// this, a camera filter writes its transparent pixels as opaque black over
/// the layers below (camHUD covering camGame), and sprite shaders get black
/// boxes around transparent sprites.
fn shader_material_params(uniforms: Vec<UniformDesc>, textures: Vec<String>) -> MaterialParams {
    MaterialParams {
        pipeline_params: PipelineParams {
            color_blend: Some(BlendState::new(
                Equation::Add,
                BlendFactor::Value(BlendValue::SourceAlpha),
                BlendFactor::OneMinusValue(BlendValue::SourceAlpha),
            )),
            ..Default::default()
        },
        uniforms,
        textures,
    }
}

fn translate_psych_shader_source(source: &str) -> String {
    translate_psych_shader_source_for(source, false)
}

fn translate_psych_shader_source_for(source: &str, sprite: bool) -> String {
    let declares_uniform = |name: &str| {
        source.lines().any(|line| {
            let line = line.trim();
            line.starts_with("uniform ")
                && line
                    .trim_end_matches(';')
                    .split_whitespace()
                    .last()
                    .is_some_and(|declared| declared == name)
        })
    };
    let mut fragment =
        String::from("#version 100\nprecision lowp float;\nvarying lowp vec2 vTexCoord;\n");
    if sprite {
        fragment.push_str("varying lowp vec4 vColor;\n");
    }
    fragment.push_str("uniform sampler2D Texture;\n");
    if !declares_uniform("iTime") {
        fragment.push_str("uniform float iTime;\n");
    }
    if !declares_uniform("iResolution") {
        fragment.push_str("uniform vec2 iResolution;\n");
    }
    let needs_frag_coord = source.lines().any(|line| {
        line.trim()
            .starts_with("vec2 fragCoord = openfl_TextureCoordv")
    });
    let has_legacy_uv = source
        .lines()
        .any(|line| line.trim().starts_with("vec2 uv = openfl_TextureCoordv"));
    let has_local_uv = source.lines().any(|line| {
        let trimmed = line.trim();
        trimmed.starts_with("vec2 uv =") && !trimmed.starts_with("vec2 uv = openfl_TextureCoordv")
    });
    let mut injected_entry_locals = false;
    let mut waiting_for_entry_brace = false;
    // Preserve the source camera texture's coverage after every fullscreen pass.
    // Some Psych shaders (notably VCR) force output alpha to 1.0, which turns
    // transparent pixels into opaque black when composited over other layers.
    let mut entry_brace_depth = 0i32;
    let mut in_entry_function = false;

    for line in source.lines() {
        let trimmed = line.trim();
        // Psych templates put varying-dependent expressions at global scope.
        // GLSL ES only allows constant global initializers, so move these
        // aliases into main() instead of allowing a failed shader to blank
        // the entire camera output.
        if trimmed.is_empty()
            || trimmed == "#pragma header"
            || trimmed.starts_with("#version")
            || trimmed == "#define iChannel0 bitmap"
            || trimmed == "#define texture flixel_texture2D"
            || trimmed == "vec2 iResolution = openfl_TextureSize;"
            || trimmed.starts_with("vec2 fragCoord = openfl_TextureCoordv")
            || trimmed.starts_with("vec2 uv = openfl_TextureCoordv")
            || is_shader_input_uniform(trimmed)
        {
            continue;
        }

        let mut line = line.to_string();
        line = line.replace("openfl_TextureCoordv", "vTexCoord");
        line = line.replace("openfl_TextureSize", "iResolution");
        if sprite {
            line = line.replace("openfl_Alphav", "vColor.a");
        } else {
            line = line.replace("openfl_Alphav", "1.0");
        }
        line = line.replace("flixel_texture2D", "texture2D");
        // GLSL ES 1.00 uses texture2D(), while several Psych shaders call
        // texture() through their original OpenFL macro alias.
        line = line.replace("texture(", "texture2D(");
        line = line.replace("iChannel0", "Texture");
        line = line.replace("bitmap", "Texture");

        let is_entry_header =
            trimmed.starts_with("void main(") || trimmed.starts_with("void mainImage(");
        if is_entry_header && !trimmed.contains('{') {
            waiting_for_entry_brace = true;
        }
        let entry_opened = trimmed.contains('{') && (is_entry_header || waiting_for_entry_brace);
        let brace_delta = line.matches('{').count() as i32 - line.matches('}').count() as i32;

        // Inject before the entry point's closing brace so every shader pass
        // keeps the alpha mask of its input texture, even when the original
        // shader writes a constant alpha such as vec4(color, 1.0).
        if in_entry_function && entry_brace_depth + brace_delta <= 0 {
            if sprite {
                fragment.push_str("    gl_FragColor *= vColor;\n");
            } else {
                fragment.push_str("    gl_FragColor.a = texture2D(Texture, vTexCoord).a;\n");
            }
        }

        fragment.push_str(&line);
        fragment.push('\n');

        if entry_opened {
            in_entry_function = true;
            entry_brace_depth = brace_delta;
        } else if in_entry_function {
            entry_brace_depth += brace_delta;
            if entry_brace_depth <= 0 {
                in_entry_function = false;
                entry_brace_depth = 0;
            }
        }

        if !injected_entry_locals && entry_opened {
            if needs_frag_coord {
                fragment.push_str("    vec2 fragCoord = vTexCoord * iResolution;\n");
            }
            if has_legacy_uv && !has_local_uv {
                fragment.push_str("    vec2 uv = vTexCoord.xy;\n");
            }
            injected_entry_locals = true;
            waiting_for_entry_brace = false;
        }
    }
    fragment
}

/// Character Select stores the opponent variant first and the playable
/// variant second, matching Psych Online's left/right preview suffixes.
fn equipped_skin_character_name(skin: &[String; 4], opponent_play: bool) -> String {
    let suffix = if opponent_play { &skin[1] } else { &skin[2] };
    format!("{}{}", skin[0].trim(), suffix)
}

fn psych_decimal_step_at_position(
    song_position: f32,
    initial_bpm: f32,
    bpm_changes: &[crate::backend::BpmChange],
) -> f32 {
    if !song_position.is_finite() || song_position <= 0.0 {
        return 0.0;
    }

    let mut segment_start_ms = 0.0f32;
    let mut segment_start_step = 0.0f32;
    let mut bpm = initial_bpm.max(1.0);

    for change in bpm_changes {
        if change.songTime > song_position {
            break;
        }
        segment_start_ms = change.songTime.max(0.0);
        segment_start_step = change.stepTime.max(0.0);
        bpm = change.bpm.max(1.0);
    }

    let step_duration = 15_000.0 / bpm;
    let elapsed_steps = (song_position - segment_start_ms).max(0.0) / step_duration;
    segment_start_step + elapsed_steps
}

fn psych_step_at_position(
    song_position: f32,
    initial_bpm: f32,
    bpm_changes: &[crate::backend::BpmChange],
) -> i64 {
    psych_decimal_step_at_position(song_position, initial_bpm, bpm_changes).floor() as i64
}

/// Psych's Paths.formatToSongPath: lowercase and spaces/underscores to dashes.
fn psych_song_path(name: &str) -> String {
    name.trim().to_lowercase().replace([' ', '_'], "-")
}

/// Psych's Paths.formatToSongPath replaces `[~&;:<>#\s]` with dashes, drops
/// `[.,'"%?!]`, trims and lowercases. Used by Difficulty.getFilePath().
fn psych_format_to_song_path(value: &str) -> String {
    let mut formatted = String::with_capacity(value.len());
    for character in value.chars() {
        if character.is_whitespace() || matches!(character, '~' | '&' | ';' | ':' | '<' | '>' | '#')
        {
            formatted.push('-');
        } else if !matches!(character, '.' | ',' | '\'' | '"' | '%' | '?' | '!') {
            formatted.push(character);
        }
    }
    formatted.trim().to_lowercase()
}

/// Psych's Difficulty.getFilePath(): the chart suffix for the current
/// difficulty. Normal is the un-suffixed chart.
fn psych_difficulty_path(difficulty_name: &str) -> String {
    if difficulty_name.trim().eq_ignore_ascii_case("Normal") {
        String::new()
    } else {
        format!("-{}", psych_format_to_song_path(difficulty_name))
    }
}

fn psych_build_target() -> &'static str {
    match std::env::consts::OS {
        "macos" => "mac",
        other => other,
    }
}

/// Psych Note.getNoteSkinPostfix() and NoteSplash.getSplashSkinPostfix().
fn psych_note_skin_postfix(skin: &str) -> String {
    if skin.eq_ignore_ascii_case("Default") {
        String::new()
    } else {
        format!("-{}", skin.trim().to_lowercase().replace(' ', "_"))
    }
}

fn psych_splash_skin_postfix(skin: &str) -> String {
    if skin.eq_ignore_ascii_case("Psych") {
        String::new()
    } else {
        format!("-{}", skin.trim().to_lowercase().replace(' ', "-"))
    }
}

const PSYCH_NOTE_HIT_HEALTH: f32 = 0.02;

fn script_number(value: &ScriptValue) -> Option<f32> {
    match value {
        ScriptValue::Integer(value) => Some(*value as f32),
        ScriptValue::Number(value) if value.is_finite() => Some(*value as f32),
        _ => None,
    }
}

fn script_string(value: &ScriptValue) -> Option<String> {
    match value {
        ScriptValue::String(value) => Some(value.clone()),
        _ => None,
    }
}

fn script_boolean(value: &ScriptValue) -> Option<bool> {
    match value {
        ScriptValue::Boolean(value) => Some(*value),
        _ => None,
    }
}

/// FlxSprite.color accepts packed ARGB integers, numbers or color strings.
fn script_color(value: &ScriptValue) -> Option<Color> {
    match value {
        ScriptValue::Integer(value) => Some(argb_color(*value as u32)),
        ScriptValue::Number(value) if value.is_finite() => Some(argb_color(*value as u32)),
        ScriptValue::String(value) => {
            crate::backend::lua_utilities::psych_color_from_string(value).map(argb_color)
        }
        _ => None,
    }
}

fn color_to_argb(color: Color) -> u32 {
    ((color.a * 255.0).round() as u32) << 24
        | ((color.r * 255.0).round() as u32) << 16
        | ((color.g * 255.0).round() as u32) << 8
        | (color.b * 255.0).round() as u32
}

/// Psych only cancels the caller when a callback returns exactly
/// `Function_Stop`; `Function_StopLua` stops dispatch, and `Function_StopAll`
/// additionally stops HScript, but neither cancels the gameplay action.
fn script_function_stop(value: &ScriptValue) -> bool {
    matches!(
        value,
        ScriptValue::String(text) if text == crate::backend::script_runtime::FUNCTION_STOP
    )
}

fn add_character_script_properties(
    properties: &mut HashMap<String, ScriptValue>,
    prefix: &str,
    character: Option<&CharacterSprite>,
) {
    let Some(character) = character else {
        return;
    };
    properties.insert(
        format!("{prefix}.x"),
        ScriptValue::Number(character.world_position.x as f64),
    );
    properties.insert(
        format!("{prefix}.y"),
        ScriptValue::Number(character.world_position.y as f64),
    );
    properties.insert(
        format!("{prefix}.alpha"),
        ScriptValue::Number(character.alpha as f64),
    );
    properties.insert(
        format!("{prefix}.color"),
        ScriptValue::Integer(color_to_argb(character.color) as i64),
    );
    properties.insert(
        format!("{prefix}.visible"),
        ScriptValue::Boolean(character.visible),
    );
    properties.insert(
        format!("{prefix}.scale"),
        ScriptValue::Number(character.scale as f64),
    );
    properties.insert(
        format!("{prefix}.scale.x"),
        ScriptValue::Number(character.scale as f64),
    );
    properties.insert(
        format!("{prefix}.scale.y"),
        ScriptValue::Number(character.scale as f64),
    );
    properties.insert(
        format!("{prefix}.curCharacter"),
        ScriptValue::String(character.name.clone()),
    );
    properties.insert(
        format!("{prefix}.healthIcon"),
        ScriptValue::String(character.health_icon.clone()),
    );
    properties.insert(
        format!("{prefix}.specialAnim"),
        ScriptValue::Boolean(character.special_anim_lock),
    );
    properties.insert(
        format!("{prefix}.stunned"),
        ScriptValue::Boolean(character.stunned),
    );
    properties.insert(
        format!("{prefix}.flipX"),
        ScriptValue::Boolean(character.flip_x),
    );
    let (frame_width, frame_height) = character.current_frame_size().unwrap_or((0.0, 0.0));
    properties.insert(
        format!("{prefix}.width"),
        ScriptValue::Number((frame_width * character.scale) as f64),
    );
    properties.insert(
        format!("{prefix}.height"),
        ScriptValue::Number((frame_height * character.scale) as f64),
    );
    properties.insert(
        format!("{prefix}.frameWidth"),
        ScriptValue::Number(frame_width as f64),
    );
    properties.insert(
        format!("{prefix}.frameHeight"),
        ScriptValue::Number(frame_height as f64),
    );
    properties.insert(format!("{prefix}.scrollFactor.x"), ScriptValue::Number(1.0));
    properties.insert(format!("{prefix}.scrollFactor.y"), ScriptValue::Number(1.0));
    // FlxAnimationController state, commonly checked by Psych scripts.
    properties.insert(
        format!("{prefix}.animation.curAnim.name"),
        ScriptValue::String(character.current_animation_name().to_string()),
    );
    properties.insert(
        format!("{prefix}.animation.curAnim.finished"),
        ScriptValue::Boolean(character.is_animation_finished()),
    );
    properties.insert(
        format!("{prefix}.animation.curAnim.curFrame"),
        ScriptValue::Integer(character.current_frame_index() as i64),
    );
    properties.insert(
        format!("{prefix}.animation.curAnim.numFrames"),
        ScriptValue::Integer(character.current_animation_frame_count() as i64),
    );
    let group = match prefix {
        "boyfriend" => "boyfriendGroup",
        "dad" => "dadGroup",
        "gf" => "gfGroup",
        _ => return,
    };
    properties.insert(
        format!("{group}.x"),
        ScriptValue::Number((character.world_position.x - character.json_position.x) as f64),
    );
    properties.insert(
        format!("{group}.y"),
        ScriptValue::Number((character.world_position.y - character.json_position.y) as f64),
    );
}

fn add_bar_script_properties(
    properties: &mut HashMap<String, ScriptValue>,
    prefix: &str,
    bar: &Bar,
) {
    properties.insert(format!("{prefix}.x"), ScriptValue::Number(bar.x as f64));
    properties.insert(format!("{prefix}.y"), ScriptValue::Number(bar.y as f64));
    properties.insert(
        format!("{prefix}.alpha"),
        ScriptValue::Number(bar.alpha as f64),
    );
    properties.insert(
        format!("{prefix}.percent"),
        ScriptValue::Number(bar.percent as f64),
    );
    properties.insert(
        format!("{prefix}.visible"),
        ScriptValue::Boolean(bar.visible),
    );
    properties.insert(
        format!("{prefix}.angle"),
        ScriptValue::Number(bar.angle as f64),
    );
    // Psych's Bar exposes its usable fill dimensions separately from the
    // background texture. FallenOS reads both forms when creating its overlay.
    properties.insert(
        format!("{prefix}.barWidth"),
        ScriptValue::Number(bar.barWidth as f64),
    );
    properties.insert(
        format!("{prefix}.barHeight"),
        ScriptValue::Number(bar.barHeight as f64),
    );
    properties.insert(
        format!("{prefix}.width"),
        ScriptValue::Number(bar.width() as f64),
    );
    properties.insert(
        format!("{prefix}.height"),
        ScriptValue::Number(bar.height() as f64),
    );
    properties.insert(
        format!("{prefix}.bg.x"),
        ScriptValue::Number(bar.bg_x as f64),
    );
    properties.insert(
        format!("{prefix}.bg.y"),
        ScriptValue::Number(bar.bg_y as f64),
    );
    if let Some(background) = bar.bg.as_ref() {
        properties.insert(
            format!("{prefix}.bg.width"),
            ScriptValue::Number(background.width() as f64),
        );
        properties.insert(
            format!("{prefix}.bg.height"),
            ScriptValue::Number(background.height() as f64),
        );
    }
    properties.insert(
        format!("{prefix}.scale.x"),
        ScriptValue::Number(bar.scale_x as f64),
    );
    properties.insert(
        format!("{prefix}.scale.y"),
        ScriptValue::Number(bar.scale_y as f64),
    );
}

fn add_bar_background_script_properties(
    properties: &mut HashMap<String, ScriptValue>,
    prefix: &str,
    bar: &Bar,
) {
    for (property, value) in [
        ("x", bar.bg_x as f64),
        ("y", bar.bg_y as f64),
        ("alpha", bar.bg_alpha as f64),
        ("angle", bar.bg_angle as f64),
        ("scale.x", bar.bg_scale_x as f64),
        ("scale.y", bar.bg_scale_y as f64),
    ] {
        properties.insert(format!("{prefix}.{property}"), ScriptValue::Number(value));
    }
    properties.insert(
        format!("{prefix}.visible"),
        ScriptValue::Boolean(bar.bg_visible),
    );
    if let Some(background) = bar.bg.as_ref() {
        properties.insert(
            format!("{prefix}.width"),
            ScriptValue::Number(background.width() as f64),
        );
        properties.insert(
            format!("{prefix}.height"),
            ScriptValue::Number(background.height() as f64),
        );
    }
}

fn set_character_script_property(
    character: Option<&mut CharacterSprite>,
    property: &str,
    value: &ScriptValue,
) -> bool {
    let Some(character) = character else {
        return false;
    };
    match property {
        "x" => script_number(value).is_some_and(|value| {
            character.world_position.x = value;
            true
        }),
        "y" => script_number(value).is_some_and(|value| {
            character.world_position.y = value;
            true
        }),
        "alpha" => script_number(value).is_some_and(|value| {
            character.alpha = value.clamp(0.0, 1.0);
            true
        }),
        "color" => script_color(value).is_some_and(|color| {
            character.color = color;
            true
        }),
        "color.r" => script_number(value).is_some_and(|value| {
            character.color.r = value.clamp(0.0, 1.0);
            true
        }),
        "color.g" => script_number(value).is_some_and(|value| {
            character.color.g = value.clamp(0.0, 1.0);
            true
        }),
        "color.b" => script_number(value).is_some_and(|value| {
            character.color.b = value.clamp(0.0, 1.0);
            true
        }),
        "visible" => script_boolean(value).is_some_and(|value| {
            character.visible = value;
            true
        }),
        "scale" => script_number(value).is_some_and(|value| {
            character.scale = value.max(0.01);
            true
        }),
        "scale.x" | "scale.y" => script_number(value).is_some_and(|value| {
            character.scale = value.max(0.01);
            true
        }),
        "flipX" => script_boolean(value).is_some_and(|value| {
            character.flip_x = value;
            true
        }),
        "specialAnim" | "special_anim" => script_boolean(value).is_some_and(|value| {
            character.special_anim_lock = value;
            true
        }),
        "healthIcon" => {
            if let ScriptValue::String(icon) = value {
                character.health_icon = icon.clone();
                true
            } else {
                false
            }
        }
        "stunned" => script_boolean(value).is_some_and(|value| {
            character.stunned = value;
            true
        }),
        "animation.curAnim.curFrame" => script_number(value).is_some_and(|value| {
            character.set_current_frame_index(value.max(0.0) as usize);
            true
        }),
        "animation.curAnim.name" => {
            if let ScriptValue::String(name) = value {
                character.play_animation_with_force(name, true)
            } else {
                false
            }
        }
        _ => false,
    }
}

fn set_character_group_script_property(
    character: Option<&mut CharacterSprite>,
    axis: &str,
    value: f32,
) {
    let Some(character) = character else {
        return;
    };
    if !value.is_finite() {
        return;
    }
    match axis {
        "x" => {
            let current_group_x = character.world_position.x - character.json_position.x;
            character.world_position.x += value - current_group_x;
        }
        "y" => {
            let current_group_y = character.world_position.y - character.json_position.y;
            character.world_position.y += value - current_group_y;
        }
        _ => {}
    }
}

fn lua_font_asset_path(font_name: &str) -> Option<String> {
    let normalized = font_name.trim().replace('\\', "/");
    if normalized.is_empty()
        || normalized.starts_with('/')
        || normalized.contains(':')
        || normalized.split('/').any(|part| part == "..")
    {
        return None;
    }
    let lower = normalized.to_ascii_lowercase();
    Some(if lower.starts_with("assets/") {
        normalized
    } else if lower.starts_with("fonts/") {
        format!("assets/{normalized}")
    } else {
        format!("assets/fonts/{normalized}")
    })
}

fn resolve_lua_tween_target<'a>(target: &'a str, property: &str) -> (&'a str, String) {
    if let Some(base) = target.strip_suffix(".scale") {
        let resolved = match property {
            "x" | "scale.x" => "scale.x",
            "y" | "scale.y" => "scale.y",
            _ => property,
        };
        return (base, resolved.to_string());
    }
    if let Some(base) = target.strip_suffix(".scale.x") {
        return (base, "scale.x".to_string());
    }
    if let Some(base) = target.strip_suffix(".scale.y") {
        return (base, "scale.y".to_string());
    }
    (target, property.to_string())
}

fn parse_strum_tween_target(target: &str) -> Option<usize> {
    let (group, remainder) = target.split_once('[')?;
    if !group.eq_ignore_ascii_case("strumLineNotes") {
        return None;
    }
    remainder.strip_suffix(']')?.parse::<usize>().ok()
}

fn parse_group_property_path(path: &str) -> Option<(&str, usize, &str)> {
    let (group, remainder) = path.split_once('[')?;
    let (index, property) = remainder.split_once(']')?;
    let index = index.parse::<usize>().ok()?;
    let property = property.strip_prefix('.')?;
    if property.is_empty() {
        return None;
    }
    Some((group, index, property))
}

fn strum_x_lookup(strums: &[StrumNote]) -> [[Option<f32>; 4]; 2] {
    let mut positions = [[None; 4]; 2];
    for strum in strums {
        let side = strum.player.min(1);
        let lane = strum.noteData.min(3);
        positions[side][lane] = Some(strum.x);
    }
    positions
}

fn note_time_prefix_len(notes: &[Note], end_time: f32, sorted: bool) -> usize {
    if !sorted || !end_time.is_finite() {
        return notes.len();
    }
    notes.partition_point(|note| note.strumTime <= end_time)
}

/// First note that can still affect gameplay at the current song position.
/// A chart-wide sustain bound keeps already-judged notes outside the per-frame
/// scan, while the elapsed-frame bound catches notes crossed during a slow frame.
fn active_note_start(
    notes: &[Note],
    can_use_time_culling: bool,
    song_position: f32,
    safe_zone_offset: f32,
    max_sustain_length: f32,
    elapsed: f32,
    sorted: bool,
) -> usize {
    if !can_use_time_culling || !sorted || !song_position.is_finite() {
        return 0;
    }
    let frame_lookback = elapsed.max(0.0) * 1000.0;
    let lookback =
        max_sustain_length.max(frame_lookback).max(0.0) + safe_zone_offset.max(0.0) + 1.0;
    let cutoff = song_position - lookback;
    if !cutoff.is_finite() {
        return 0;
    }
    notes.partition_point(|note| note.strumTime < cutoff)
}

fn visible_note_range(
    notes: &[Note],
    use_time_culling: bool,
    song_position: f32,
    song_speed: f32,
    down_scroll: bool,
    strum_y: f32,
    hud_offset_y: f32,
    hud_zoom: f32,
    hud_angle: f32,
    max_sustain_length: f32,
) -> std::ops::Range<usize> {
    let full_range = 0..notes.len();
    if !use_time_culling
        || notes.is_empty()
        || !song_position.is_finite()
        || !song_speed.is_finite()
        || song_speed.abs() < 0.001
        || !hud_offset_y.is_finite()
        || !hud_zoom.is_finite()
        || hud_zoom.abs() < 0.001
        || !hud_angle.is_finite()
        || hud_angle.abs() > 0.001
    {
        return full_range;
    }

    // camHUD is centered, so account for zoom when converting the visible
    // canvas rectangle back into chart time. Rotated HUD cameras use the safe
    // full scan because their axis-aligned bounds are not represented here.
    let zoom = hud_zoom.abs();
    let half_visible_height = CANVAS_HEIGHT * 0.5 / zoom;
    let visible_min_y = hud_offset_y + CANVAS_HEIGHT * 0.5 - half_visible_height;
    let visible_max_y = hud_offset_y + CANVAS_HEIGHT * 0.5 + half_visible_height;

    // A 600px safety margin matches the larger sustain-note render margin.
    // Include the longest chart sustain so the head can be outside the screen
    // while its tail is still visible.
    let margin = 600.0 + max_sustain_length.max(0.0) * crate::objects::note::NOTE_SCROLL_MULTIPLIER;
    let low_y = visible_min_y - margin;
    let high_y = visible_max_y + margin;
    let pixels_per_ms = crate::objects::note::NOTE_SCROLL_MULTIPLIER * song_speed.abs();

    let (first_time, last_time) = if down_scroll {
        (
            song_position + (strum_y - high_y) / pixels_per_ms,
            song_position + (strum_y - low_y) / pixels_per_ms,
        )
    } else {
        (
            song_position + (low_y - strum_y) / pixels_per_ms,
            song_position + (high_y - strum_y) / pixels_per_ms,
        )
    };

    if !first_time.is_finite() || !last_time.is_finite() || first_time > last_time {
        return full_range;
    }

    let start = notes.partition_point(|note| note.strumTime < first_time);
    let end = notes.partition_point(|note| note.strumTime <= last_time);
    start.min(end)..end
}

fn script_note_group_entry(note: &Note) -> HashMap<String, ScriptValue> {
    HashMap::from([
        (
            "strumTime".to_string(),
            ScriptValue::Number(note.strumTime as f64),
        ),
        (
            "noteData".to_string(),
            ScriptValue::Integer(note.noteData as i64),
        ),
        (
            "mustPress".to_string(),
            ScriptValue::Boolean(note.mustPress),
        ),
        (
            "sustainLength".to_string(),
            ScriptValue::Number(note.sustainLength as f64),
        ),
        (
            "noteType".to_string(),
            ScriptValue::String(note.noteType.clone()),
        ),
        (
            "animSuffix".to_string(),
            ScriptValue::String(note.animSuffix.clone()),
        ),
        ("gfNote".to_string(), ScriptValue::Boolean(note.gfNote)),
        (
            "noAnimation".to_string(),
            ScriptValue::Boolean(note.noAnimation),
        ),
        (
            "noMissAnimation".to_string(),
            ScriptValue::Boolean(note.noMissAnimation),
        ),
        (
            "hitCausesMiss".to_string(),
            ScriptValue::Boolean(note.hitCausesMiss),
        ),
        (
            "ignoreNote".to_string(),
            ScriptValue::Boolean(note.ignoreNote),
        ),
        (
            "lowPriority".to_string(),
            ScriptValue::Boolean(note.lowPriority),
        ),
        (
            "hitHealth".to_string(),
            ScriptValue::Number(note.hitHealth as f64),
        ),
        (
            "missHealth".to_string(),
            ScriptValue::Number(note.missHealth as f64),
        ),
        (
            "sustainMissHealth".to_string(),
            ScriptValue::Number(note.sustainMissHealth as f64),
        ),
        (
            "noteSplashDisabled".to_string(),
            ScriptValue::Boolean(note.noteSplashDisabled),
        ),
        (
            "isSustainNote".to_string(),
            ScriptValue::Boolean(note.isSustainNote),
        ),
        ("canBeHit".to_string(), ScriptValue::Boolean(note.canBeHit)),
        ("tooLate".to_string(), ScriptValue::Boolean(note.tooLate)),
        (
            "wasGoodHit".to_string(),
            ScriptValue::Boolean(note.wasGoodHit),
        ),
        ("missed".to_string(), ScriptValue::Boolean(note.missed)),
        ("holding".to_string(), ScriptValue::Boolean(note.holding)),
        (
            "sustainBroken".to_string(),
            ScriptValue::Boolean(note.sustainBroken),
        ),
        ("x".to_string(), ScriptValue::Number(note.x as f64)),
        ("y".to_string(), ScriptValue::Number(note.y as f64)),
        ("alpha".to_string(), ScriptValue::Number(note.alpha as f64)),
        (
            "multAlpha".to_string(),
            ScriptValue::Number(note.multAlpha as f64),
        ),
        ("scale".to_string(), ScriptValue::Number(note.scale as f64)),
        (
            "scale.x".to_string(),
            ScriptValue::Number(note.scale_x as f64),
        ),
        (
            "scale.y".to_string(),
            ScriptValue::Number(note.scale_y as f64),
        ),
    ])
}

fn script_strum_side_group(strums: &[StrumNote], player: usize) -> LuaPropertyGroup {
    let split = strums.len() / 2;
    let side = if player == 1 {
        strums.get(split..).unwrap_or_default()
    } else {
        strums.get(..split).unwrap_or_default()
    };
    side.iter().map(script_strum_group_entry).collect()
}

fn script_strum_group_entry(strum: &StrumNote) -> HashMap<String, ScriptValue> {
    let animation = match strum.animation {
        StrumAnimation::Static => "static",
        StrumAnimation::Pressed => "pressed",
        StrumAnimation::Confirm => "confirm",
    };
    HashMap::from([
        (
            "noteData".to_string(),
            ScriptValue::Integer(strum.noteData as i64),
        ),
        (
            "player".to_string(),
            ScriptValue::Integer(strum.player as i64),
        ),
        ("x".to_string(), ScriptValue::Number(strum.x as f64)),
        ("y".to_string(), ScriptValue::Number(strum.y as f64)),
        ("alpha".to_string(), ScriptValue::Number(strum.alpha as f64)),
        (
            "downScroll".to_string(),
            ScriptValue::Boolean(strum.downScroll),
        ),
        (
            "animation".to_string(),
            ScriptValue::String(animation.to_string()),
        ),
        (
            "animationElapsed".to_string(),
            ScriptValue::Number(strum.animationElapsed as f64),
        ),
        (
            "animationDuration".to_string(),
            ScriptValue::Number(strum.animationDuration as f64),
        ),
        (
            "scale.x".to_string(),
            ScriptValue::Number(strum.scale_x as f64),
        ),
        (
            "scale.y".to_string(),
            ScriptValue::Number(strum.scale_y as f64),
        ),
    ])
}

fn set_note_script_property(
    note: &mut Note,
    property: &str,
    value: &ScriptValue,
    online_multiplayer: bool,
) -> bool {
    match property {
        "x" => script_number(value).is_some_and(|value| {
            note.x = value;
            true
        }),
        "y" => script_number(value).is_some_and(|value| {
            note.y = value;
            true
        }),
        "alpha" => script_number(value).is_some_and(|value| {
            note.alpha = value.clamp(0.0, 1.0);
            true
        }),
        "multAlpha" => script_number(value).is_some_and(|value| {
            note.multAlpha = value.clamp(0.0, 1.0);
            true
        }),
        "scale" => script_number(value).is_some_and(|value| {
            let value = value.max(0.01);
            note.scale = value;
            note.scale_x = value;
            note.scale_y = value;
            true
        }),
        "scale.x" => script_number(value).is_some_and(|value| {
            note.scale_x = value.max(0.01);
            true
        }),
        "scale.y" => script_number(value).is_some_and(|value| {
            note.scale_y = value.max(0.01);
            true
        }),
        "strumTime" => script_number(value).is_some_and(|value| {
            note.strumTime = value.max(0.0);
            true
        }),
        "sustainLength" => script_number(value).is_some_and(|value| {
            note.sustainLength = value.max(0.0);
            true
        }),
        "hitHealth" => script_number(value).is_some_and(|value| {
            note.hitHealth = value;
            true
        }),
        "missHealth" => script_number(value).is_some_and(|value| {
            note.missHealth = value;
            true
        }),
        "sustainMissHealth" => script_number(value).is_some_and(|value| {
            note.sustainMissHealth = value;
            true
        }),
        "noteData" if !online_multiplayer => script_number(value).is_some_and(|value| {
            note.noteData = (value as usize).min(3);
            true
        }),
        "mustPress" if !online_multiplayer => script_boolean(value).is_some_and(|value| {
            note.mustPress = value;
            true
        }),
        "ignoreNote" => script_boolean(value).is_some_and(|value| {
            note.ignoreNote = value;
            true
        }),
        "hitCausesMiss" => script_boolean(value).is_some_and(|value| {
            note.hitCausesMiss = value;
            true
        }),
        "noAnimation" => script_boolean(value).is_some_and(|value| {
            note.noAnimation = value;
            true
        }),
        "noMissAnimation" => script_boolean(value).is_some_and(|value| {
            note.noMissAnimation = value;
            true
        }),
        "noteSplashDisabled" => script_boolean(value).is_some_and(|value| {
            note.noteSplashDisabled = value;
            true
        }),
        "gfNote" => script_boolean(value).is_some_and(|value| {
            note.gfNote = value;
            true
        }),
        "lowPriority" => script_boolean(value).is_some_and(|value| {
            note.lowPriority = value;
            true
        }),
        "animSuffix" => {
            if let ScriptValue::String(value) = value {
                note.animSuffix = value.clone();
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

fn set_strum_script_property(
    strum: &mut StrumNote,
    property: &str,
    value: &ScriptValue,
    online_multiplayer: bool,
) -> bool {
    match property {
        "x" => script_number(value).is_some_and(|value| {
            strum.x = value;
            true
        }),
        "y" => script_number(value).is_some_and(|value| {
            strum.y = value;
            true
        }),
        "alpha" => script_number(value).is_some_and(|value| {
            strum.alpha = value.clamp(0.0, 1.0);
            true
        }),
        "scale" => script_number(value).is_some_and(|value| {
            let value = value.max(0.01);
            strum.scale_x = value;
            strum.scale_y = value;
            true
        }),
        "scale.x" => script_number(value).is_some_and(|value| {
            strum.scale_x = value.max(0.01);
            true
        }),
        "scale.y" => script_number(value).is_some_and(|value| {
            strum.scale_y = value.max(0.01);
            true
        }),
        "angle" => script_number(value).is_some_and(|value| {
            strum.angle = value;
            true
        }),
        "direction" => script_number(value).is_some_and(|value| {
            strum.direction = value;
            true
        }),
        "noteData" if !online_multiplayer => script_number(value).is_some_and(|value| {
            strum.noteData = (value as usize).min(3);
            true
        }),
        "player" if !online_multiplayer => script_number(value).is_some_and(|value| {
            strum.player = (value as usize).min(1);
            true
        }),
        "downScroll" => script_boolean(value).is_some_and(|value| {
            strum.downScroll = value;
            true
        }),
        "animation" => {
            if let ScriptValue::String(value) = value {
                strum.animation = match value.to_ascii_lowercase().as_str() {
                    "pressed" => StrumAnimation::Pressed,
                    "confirm" => StrumAnimation::Confirm,
                    _ => StrumAnimation::Static,
                };
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

fn set_bar_script_property(bar: &mut Bar, property: &str, value: &ScriptValue) -> bool {
    match property {
        "x" => script_number(value).is_some_and(|value| {
            bar.x = value;
            true
        }),
        "y" => script_number(value).is_some_and(|value| {
            bar.y = value;
            true
        }),
        "alpha" => script_number(value).is_some_and(|value| {
            bar.alpha = value.clamp(0.0, 1.0);
            true
        }),
        "percent" => script_number(value).is_some_and(|value| {
            bar.setPercent(value);
            true
        }),
        "visible" => script_boolean(value).is_some_and(|value| {
            bar.visible = value;
            true
        }),
        "angle" | "rotation" => script_number(value).is_some_and(|value| {
            bar.angle = value;
            true
        }),
        "scale" => script_number(value).is_some_and(|value| {
            let value = value.clamp(0.01, 20.0);
            bar.scale_x = value;
            bar.scale_y = value;
            true
        }),
        "scale.x" => script_number(value).is_some_and(|value| {
            bar.scale_x = value.clamp(0.01, 20.0);
            true
        }),
        "scale.y" => script_number(value).is_some_and(|value| {
            bar.scale_y = value.clamp(0.01, 20.0);
            true
        }),
        _ => false,
    }
}

fn set_bar_background_script_property(bar: &mut Bar, property: &str, value: &ScriptValue) -> bool {
    match property {
        "x" => script_number(value).is_some_and(|value| {
            bar.bg_x = value;
            true
        }),
        "y" => script_number(value).is_some_and(|value| {
            bar.bg_y = value;
            true
        }),
        "alpha" => script_number(value).is_some_and(|value| {
            bar.bg_alpha = value.clamp(0.0, 1.0);
            true
        }),
        "angle" | "rotation" => script_number(value).is_some_and(|value| {
            bar.bg_angle = value;
            true
        }),
        "scale" => script_number(value).is_some_and(|value| {
            let value = value.clamp(0.01, 20.0);
            bar.bg_scale_x = value;
            bar.bg_scale_y = value;
            true
        }),
        "scale.x" => script_number(value).is_some_and(|value| {
            bar.bg_scale_x = value.clamp(0.01, 20.0);
            true
        }),
        "scale.y" => script_number(value).is_some_and(|value| {
            bar.bg_scale_y = value.clamp(0.01, 20.0);
            true
        }),
        "visible" => script_boolean(value).is_some_and(|value| {
            bar.bg_visible = value;
            true
        }),
        _ => false,
    }
}

const HEALTH_ICON_BEAT_ROTATION: f32 = 12.0;

#[derive(Clone, Copy, Debug)]
struct ScrollSpeedTween {
    start: f32,
    target: f32,
    duration: f32,
    elapsed: f32,
}

async fn load_audio_track(path: &Path) -> Result<Sound, String> {
    let bytes = std::fs::read(path)
        .map_err(|error| format!("No se pudo leer {}: {error}", path.display()))?;
    load_sound_from_bytes(&bytes)
        .await
        .map_err(|error| format!("No se pudo decodificar {}: {error}", path.display()))
}

/// Loads the configured JS Engine hitsound. `None` disables it; a missing
/// custom file falls back to Rust Engine's original `hitsound.ogg`.
async fn load_player_hitsound(hitsound_type: &str) -> Option<Sound> {
    let hitsound_type = hitsound_type.trim();
    if hitsound_type.is_empty() || hitsound_type.eq_ignore_ascii_case("none") {
        return None;
    }

    let custom_path = format!(
        "assets/shared/sounds/hitsounds/{}.ogg",
        hitsound_type.to_lowercase()
    );
    if let Ok(sound) = mod_support::load_sound(&custom_path).await {
        return Some(sound);
    }
    mod_support::load_sound("assets/sounds/hitsound.ogg")
        .await
        .ok()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HudTextAlign {
    Left,
    Center,
    Right,
}

#[allow(non_snake_case)]
pub struct HudText {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub size: u16,
    pub alpha: f32,
    pub borderSize: f32,
    pub visible: bool,
    pub alignment: HudTextAlign,
    pub offsetX: f32,
    pub scale: f32,
    pub color: Color,
}

impl HudText {
    pub fn new(x: f32, y: f32, width: f32, text: &str, size: u16) -> Self {
        Self {
            text: text.to_string(),
            x,
            y,
            width,
            size,
            alpha: 1.0,
            borderSize: 1.25,
            visible: true,
            alignment: HudTextAlign::Center,
            offsetX: 0.0,
            scale: 1.0,
            color: WHITE,
        }
    }

    pub fn height(&self) -> f32 {
        let lines = self.text.lines().count().max(1) as f32;
        lines * (self.size as f32 * self.scale + 2.0)
    }

    pub fn draw(&self, font: Option<&Font>) {
        if !self.visible || self.alpha <= 0.0 || self.text.is_empty() {
            return;
        }

        let line_height = self.size as f32 * self.scale + 2.0;
        let outline = Color::new(0.0, 0.0, 0.0, self.alpha);
        let text_color = Color::new(
            self.color.r,
            self.color.g,
            self.color.b,
            self.color.a * self.alpha,
        );
        let border = self.borderSize.max(0.0);
        let offsets = [
            (-border, 0.0),
            (border, 0.0),
            (0.0, -border),
            (0.0, border),
            (-border, -border),
            (border, -border),
            (-border, border),
            (border, border),
        ];

        for (line_index, line) in self.text.lines().enumerate() {
            let dimensions = measure_text(line, font, self.size, self.scale);
            let draw_x = match self.alignment {
                HudTextAlign::Left => self.x + self.offsetX,
                HudTextAlign::Center => self.x + (self.width - dimensions.width) * 0.5,
                HudTextAlign::Right => self.x + self.width - dimensions.width + self.offsetX,
            };
            let baseline = self.y + self.size as f32 * self.scale + line_index as f32 * line_height;

            if border > 0.0 {
                for (dx, dy) in offsets {
                    draw_text_ex(
                        line,
                        draw_x + dx,
                        baseline + dy,
                        TextParams {
                            font,
                            font_size: self.size,
                            font_scale: self.scale,
                            font_scale_aspect: 1.0,
                            rotation: 0.0,
                            color: outline,
                        },
                    );
                }
            }

            draw_text_ex(
                line,
                draw_x,
                baseline,
                TextParams {
                    font,
                    font_size: self.size,
                    font_scale: self.scale,
                    font_scale_aspect: 1.0,
                    rotation: 0.0,
                    color: text_color,
                },
            );
        }
    }
}

#[allow(non_snake_case)]
#[derive(Clone, Debug)]
pub struct OnlinePlayerScore {
    pub sid: String,
    pub name: String,
    pub bfSide: bool,
    pub ox: i32,
    pub score: i32,
    pub misses: i32,
    pub ratingName: String,
    pub ratingPercent: f32,
    pub ratingFC: String,
    pub ping: u32,
    pub songPoints: i32,
}

#[allow(non_snake_case)]
pub struct PlayState {
    // Core PlayState HUD and score variables from Psych Engine.
    pub health: f32,
    /// Smoothed health used by the bar when Health Tweening is enabled.
    displayedHealth: f32,
    pub healthGain: f32,
    pub combo: i32,
    pub songScore: i32,
    pub songHits: i32,
    pub songMisses: i32,
    pub maxCombo: i32,
    pub songPercent: f32,
    pub songLength: f32,
    pub songPosition: f32,
    /// Fixed simulation step while the classic renderer is capturing. `None`
    /// lets the song follow the real audio clock.
    renderStepSeconds: Option<f32>,
    lastHealthIconBeat: i64,
    pub songName: String,
    pub difficultyName: String,
    pub sawbladesMode: bool,
    pub pendulumMode: bool,
    pub isStoryMode: bool,
    pub chartingMode: bool,
    pub songSpeed: f32,
    pub chartSpeed: f32,
    /// Chart `needsVoices` flag, exposed to Lua as Psych's `hasVocals`.
    pub songHasVocals: bool,
    pub gfSpeed: u32,
    scrollSpeedTween: Option<ScrollSpeedTween>,
    pub songBpm: f32,
    songBaseBpm: f32,
    pub stepCrochet: f32,
    pub bpmChanges: Vec<crate::backend::BpmChange>,
    pub chartPath: Option<std::path::PathBuf>,
    /// Online charts are cached under save/online_session, so their path does
    /// not identify the mod that transmitted them. This override keeps asset
    /// and Lua resolution tied to the originating pack for the whole song.
    pub onlineChartModFolder: String,
    /// Psych's `Mods.currentModDirectory` for this song: the pack that owns
    /// the chart, or empty for base-game charts.
    pub songModFolder: String,
    pub songLoaded: bool,
    pub songStarted: bool,
    /// Stays true from the first successful `startCountdown` until the next
    /// song load, like Psych's `startedCountdown` flag.
    pub startedCountdown: bool,
    pub countdownActive: bool,
    /// Psych exposes `inGameOver` to Lua while the Game Over substate is open.
    pub inGameOver: bool,
    /// Psych PlayState.deathCounter: retries accumulate until the song ends.
    pub deathCounter: i32,
    pub countdownDelayElapsed: f32,
    pub countdownElapsed: f32,
    countdownLastStep: i32,
    pub loadStatus: String,
    /// Psych's inCutscene gate is writable from Lua.
    pub inCutscene: bool,
    /// Active Psych VideoSprite and its render target/order.
    pub videoPlayer: Option<VideoPlayer>,
    /// Song timestamp at which this Lua video was started.
    videoStartSongPositionMs: f64,
    /// Name of the video already probed and decoded during the loading screen.
    preloadedVideoName: Option<String>,
    pub videoCamera: String,
    pub videoOrder: usize,
    pub stageVisible: bool,

    pub ratingName: String,
    pub ratingFC: String,
    pub ratingPercent: f32,
    pub totalPlayed: i32,
    pub totalNotesHit: f32,
    pub ratingsData: Vec<Rating>,
    /// Active Psych rating quote list used by the score text.
    pub ratingQuotes: Vec<RatingQuote>,
    pub instakillOnMiss: bool,
    pub practiceMode: bool,
    pub healthLoss: f32,
    pub cpuControlled: bool,
    pub showCombo: bool,
    pub showComboNum: bool,
    pub showRating: bool,
    pub lastJudgementNoteSplash: bool,

    pub healthBar: Bar,
    /// Health bar frame currently loaded by `healthBarStyle`.
    appliedHealthBarStyle: String,
    pub timeBar: Bar,
    pub iconP1: HealthIcon,
    pub iconP2: HealthIcon,
    /// Optional Psych-style extra health icons used by four-player HUD mods.
    pub iconP3: HealthIcon,
    pub iconP4: HealthIcon,
    /// Lua script offsets are kept separately so resizeHud does not erase HUD tweens.
    luaHealthBarOffset: Vec2,
    luaTimeBarOffset: Vec2,
    luaTimeTxtOffset: Vec2,
    luaScoreTxtOffset: Vec2,
    luaIconP1Offset: Vec2,
    luaIconP2Offset: Vec2,
    luaIconP3Offset: Vec2,
    luaIconP4Offset: Vec2,
    pub scoreTxt: HudText,
    pub timeTxt: HudText,
    pub botplayTxt: HudText,
    botplaySine: f32,
    /// Optional NPS / rendered-note counter controlled by Visuals and UI.
    pub statsTxt: HudText,
    npsWindow: Vec<f32>,
    npsValue: f32,
    maxNPS: f32,
    renderedNotes: usize,
    maxRenderedNotes: usize,
    skippedNotes: usize,
    maxSkippedNotes: usize,
    pub comboGroup: Vec<HudPopup>,
    /// Text fallbacks for Miss Rating and Simple Rating Popups.
    pub textPopups: Vec<HudTextPopup>,
    /// Cached judgement HUD textures, keyed by asset name. Botplay can hit
    /// many notes per frame, so reloading these PNGs per note caused lag.
    popupTextures: HashMap<String, Option<Texture2D>>,
    pub scoreTxtTween: f32,

    // PlayState note system. These render directly in screen space; no Game Camera.
    pub notes: Vec<Note>,
    pub strumLineNotes: Vec<StrumNote>,
    /// Sorted chart times enable O(log n) note-window selection; Lua time edits disable it.
    notesSortedByStrumTime: bool,
    /// Lua y/sustain edits disable render-window culling to preserve modcharts.
    notesCanUseTimeCulling: bool,
    maxNoteSustainLength: f32,
    /// Last song timestamp at which completed notes were compacted.
    lastNoteCleanupPosition: f32,
    /// Original receptor coordinates exposed to Psych Lua modcharts.
    defaultStrumPositions: [[[f32; 2]; 4]; 2],
    /// In multiplayer, the remote player controls opponent notes.
    pub onlineMultiplayer: bool,
    /// True when this client controls the opponent/Dad chart notes.
    pub onlineRoleOpponent: bool,
    /// Psych Online's One Lane mode maps both peers' note receptors to one side.
    pub onlineOneLaneMode: bool,
    pub onlineHostSkin: Option<[String; 4]>,
    pub onlineGuestSkin: Option<[String; 4]>,
    pub onlineHostSkinAsPlayer: bool,
    onlineEvents: Vec<serde_json::Value>,
    scriptManager: ScriptManager,
    scriptBridge: LuaPropertyBridge,
    /// Note-group Lua snapshots are rebuilt only when the chart length changes.
    scriptGroupSnapshotNoteCount: Option<usize>,
    scriptSpriteApi: LuaSpriteApi,
    luaSprites: Vec<LuaSprite>,
    /// Characters preloaded by addCharacterToList, keyed by Psych role and name.
    preloadedCharacters: HashMap<(u8, String), CharacterSprite>,
    pendingCharacterPreloads: Vec<(u8, String)>,
    scriptTextApi: LuaTextApi,
    luaTexts: Vec<LuaText>,
    scriptRustApi: LuaRustApi,
    scriptShaderApi: LuaShaderApi,
    luaRustCameras: HashMap<String, LuaRustCamera>,
    luaCameraShaders: HashMap<String, Vec<String>>,
    luaShaderMaterials: HashMap<String, Material>,
    /// Per-sprite runtime shader materials, keyed by the Psych object tag.
    luaSpriteShaderMaterials: HashMap<String, Material>,
    /// Translated fragment sources cached by shader name (material params need 'static).
    luaSpriteShaderSources: HashMap<String, &'static str>,
    /// `setShaderSampler2D` textures keyed by (object tag, uniform name).
    luaSpriteShaderTextures: HashMap<(String, String), Texture2D>,
    luaShaderUniforms: HashMap<(String, String), f32>,
    luaResizeFixEnabled: bool,
    /// Ordered HUD sprite layers requested by runRustCode.
    luaHudAfterHealthBar: Vec<String>,
    luaHudBeforeNotes: Vec<String>,
    gameRenderTarget: RenderTarget,
    hudRenderTarget: RenderTarget,
    otherRenderTarget: RenderTarget,
    shaderScratchTarget: RenderTarget,
    scriptSchedulerApi: LuaSchedulerApi,
    luaTimers: Vec<LuaTimer>,
    luaTweens: Vec<LuaTween>,
    scriptEventApi: LuaEventApi,
    scriptGameplayApi: LuaGameplayApi,
    scriptScriptApi: LuaScriptApi,
    /// Pack that owns the current chart, used to resolve `addLuaScript`.
    luaScriptOwner: String,
    scriptSubstateApi: LuaSubstateApi,
    luaCustomSubstate: Option<LuaCustomSubstate>,
    luaSongAction: Option<LuaSongAction>,
    luaEndSongCallbackHandled: bool,
    luaEndSongCallbackStopped: bool,
    luaGameOverCallbackHandled: bool,
    luaGameOverCallbackStopped: bool,
    scriptVideoApi: LuaVideoApi,
    pendingLuaSounds: Vec<LuaPendingSound>,
    pendingLuaMusic: Vec<(String, f32, bool)>,
    pendingLuaPrecacheSounds: Vec<String>,
    pendingLuaPrecacheMusic: Vec<String>,
    pendingLuaPrecacheImages: Vec<String>,
    luaMusic: Option<Sound>,
    luaMusicVolume: f32,
    luaMusicPitch: f32,
    luaMusicFade: Option<LuaMusicFade>,
    luaSongVolume: f32,
    luaSoundCache: HashMap<String, Sound>,
    luaMusicCache: HashMap<String, Sound>,
    #[cfg(not(target_arch = "wasm32"))]
    luaMusicPlayback: Option<SoundPlayback>,
    #[cfg(not(target_arch = "wasm32"))]
    luaTaggedSounds: HashMap<String, LuaTaggedSound>,
    scriptInputApi: LuaInputApi,
    pendingLuaEvents: Vec<ChartEvent>,
    scriptLastStep: i64,
    dispatchingRatingCallback: bool,
    /// Optional BPM override requested by a native Rust Lua command.
    scriptBpmOverride: Option<f32>,
    /// Tracks whether FallenOS has already asked the engine to save this score.
    scriptScoreSaved: bool,
    /// World camera (camGame); note field and HUD remain on camHUD like Psych.
    pub camera: GameCamera,
    pub stageWorld: Option<StageWorld>,
    pub abotSpeaker: Option<ABotSpeaker>,
    pub boyfriendCharacter: Option<CharacterSprite>,
    pub opponentCharacter: Option<CharacterSprite>,
    pub girlfriendCharacter: Option<CharacterSprite>,
    pub cameraSections: Vec<ChartSection>,
    pub currentCameraSection: usize,
    pub cameraEvents: Vec<ChartEvent>,
    pub currentCameraEvent: usize,
    pub noteTexture: Option<Texture2D>,
    pub pixelNoteTexture: Option<Texture2D>,
    pub pixelNoteEndTexture: Option<Texture2D>,
    pub noteRgbTextures: Vec<Texture2D>,
    pub pixelNoteRgbTextures: Vec<Texture2D>,
    pub pixelNoteEndRgbTextures: Vec<Texture2D>,
    pub noteColorTextures: NoteColorTextures,
    pub hurtNoteRgbTexture: Option<Texture2D>,
    pub hurtPixelNoteRgbTexture: Option<Texture2D>,
    pub hurtPixelNoteEndRgbTexture: Option<Texture2D>,
    pub noteAtlas: Option<NoteAtlas>,
    pub noteSplashTexture: Option<Texture2D>,
    pub noteSplashRgbTextures: Vec<Texture2D>,
    pub noteSplashPixelRgbTextures: Vec<Texture2D>,
    pub noteSplashAtlas: Option<NoteAtlas>,
    pub noteSplashElectricRgbTextures: Vec<Texture2D>,
    pub noteSplashElectricPixelRgbTextures: Vec<Texture2D>,
    pub noteSplashElectricTexture: Option<Texture2D>,
    pub noteSplashElectricAtlas: Option<NoteAtlas>,
    pub noteSplashes: Vec<NoteSplash>,
    pub noteHoldCoverAssets: Option<NoteHoldCoverAssets>,
    pub noteHoldCovers: Vec<NoteHoldCover>,
    pub nextSplashVariant: usize,
    pub disableNoteRGB: bool,
    pub instrumental: Option<Sound>,
    /// Psych 1.0.4 player vocal stem (Voices-Player.ogg).
    pub vocals: Option<Sound>,
    /// Psych 1.0.4 opponent vocal stem (Voices-Opponent.ogg).
    pub opponentVocals: Option<Sound>,
    /// Psych's configurable per-note hit tick.
    pub hitSound: Option<Sound>,
    /// Short event sounds cached by their Psych sound path.
    pub eventSounds: HashMap<String, Sound>,
    pub countdownAssets: CountdownAssets,
    #[cfg(not(target_arch = "wasm32"))]
    pub audioPlaybacks: Vec<SoundPlayback>,
    pub safeZoneOffset: f32,
    pub opponentScore: i32,
    pub opponentHits: i32,

    // ClientPrefs.data mirrors the source settings.
    pub ClientPrefs: ClientPrefs,
    pub updateTime: bool,
    pub paused: bool,
    pub playbackRate: f32,
    pub crochet: f32,
    pub iconsAnimations: bool,
    pub mobileHudLayout: bool,

    // Stage UI naming and suffix behavior from Psych Engine.
    pub stageUI: String,
    pub uiPrefix: String,
    pub uiPostfix: String,
    pub isPixelStage: bool,

    // Online fork HUD fields.
    pub scoreTxtOthers: HashMap<String, HudText>,
    pub scoreTxtOthersTween: HashMap<String, f32>,
    pub scoreTxtOriginY: f32,

    pub boyfriendHealthColorArray: [u8; 3],
    pub dadHealthColorArray: [u8; 3],

    pub hudFont: Option<Font>,
    pub pixelFont: Option<Font>,
}

/// Builds the note/splash atlases required by the selected note color style.
/// Only the active style is baked, and Quant-Based generates palettes solely
/// for the quant indices the chart actually uses.
#[allow(clippy::too_many_arguments)]
fn load_note_color_textures(
    style: NoteColorStyle,
    note_skin_path: &str,
    pixel_note_skin_path: &str,
    pixel_note_end_path: &str,
    splash_path: &str,
    electric_splash_path: &str,
    chart: &SongChart,
    filter: FilterMode,
) -> Result<NoteColorTextures, String> {
    let mut textures = NoteColorTextures::default();
    let load_one = |path: &str,
                    palette: &[[f32; 3]; 3],
                    pixel_amount: usize,
                    filter: FilterMode|
     -> Result<Option<Texture2D>, String> {
        Ok(note_rgb::load_recolored_textures(
            path,
            std::slice::from_ref(palette),
            pixel_amount,
            filter,
        )?
        .pop())
    };

    // Tinted styles always need the white silhouette, including the fallback
    // path for a Quant-Based note whose palette could not be baked.
    textures.tinted_note = load_one(note_skin_path, &note_color::SILHOUETTE_PALETTE, 1, filter)?;
    textures.tinted_pixel_note = load_one(
        pixel_note_skin_path,
        &note_color::SILHOUETTE_PALETTE,
        1,
        FilterMode::Nearest,
    )?;
    textures.tinted_pixel_end = load_one(
        pixel_note_end_path,
        &note_color::SILHOUETTE_PALETTE,
        1,
        FilterMode::Nearest,
    )?;
    textures.tinted_splash = load_one(splash_path, &note_color::SILHOUETTE_PALETTE, 1, filter)?;
    textures.tinted_pixel_splash = load_one(
        splash_path,
        &note_color::SILHOUETTE_PALETTE,
        6,
        FilterMode::Nearest,
    )?;
    textures.tinted_electric_splash = load_one(
        electric_splash_path,
        &note_color::SILHOUETTE_PALETTE,
        1,
        filter,
    )?;
    textures.tinted_electric_pixel_splash = load_one(
        electric_splash_path,
        &note_color::SILHOUETTE_PALETTE,
        6,
        FilterMode::Nearest,
    )?;

    if style == NoteColorStyle::Grayscale {
        textures.gray_note = load_one(note_skin_path, &note_color::GRAY_PALETTE, 1, filter)?;
        textures.gray_pixel_note = load_one(
            pixel_note_skin_path,
            &note_color::GRAY_PALETTE,
            1,
            FilterMode::Nearest,
        )?;
        textures.gray_pixel_end = load_one(
            pixel_note_end_path,
            &note_color::GRAY_PALETTE,
            1,
            FilterMode::Nearest,
        )?;
        textures.gray_splash = load_one(splash_path, &note_color::GRAY_PALETTE, 1, filter)?;
        textures.gray_pixel_splash = load_one(
            splash_path,
            &note_color::GRAY_PALETTE,
            6,
            FilterMode::Nearest,
        )?;
        textures.gray_electric_splash =
            load_one(electric_splash_path, &note_color::GRAY_PALETTE, 1, filter)?;
        textures.gray_electric_pixel_splash = load_one(
            electric_splash_path,
            &note_color::GRAY_PALETTE,
            6,
            FilterMode::Nearest,
        )?;
    } else if style == NoteColorStyle::QuantBased {
        let mut used = [false; note_color::QUANT_STEPS.len()];
        for note in &chart.notes {
            let index = note_color::quant_index(note.strumTime, chart.bpm, &chart.bpmChanges);
            used[index] = true;
        }
        let mut palettes = Vec::new();
        for (index, is_used) in used.iter().enumerate() {
            if *is_used {
                textures.quant_slots[index] = Some(palettes.len());
                palettes.push(note_color::QUANT_PALETTES[index]);
            }
        }
        if !palettes.is_empty() {
            textures.quant_notes =
                note_rgb::load_recolored_textures(note_skin_path, &palettes, 1, filter)?;
            textures.quant_pixel_notes = note_rgb::load_recolored_textures(
                pixel_note_skin_path,
                &palettes,
                1,
                FilterMode::Nearest,
            )?;
            textures.quant_splashes =
                note_rgb::load_recolored_textures(splash_path, &palettes, 1, filter)?;
            textures.quant_pixel_splashes =
                note_rgb::load_recolored_textures(splash_path, &palettes, 6, FilterMode::Nearest)?;
        }
    }

    Ok(textures)
}

impl PlayState {
    pub const STRUM_X: f32 = 42.0;

    pub async fn new(
        song_name: &str,
        song_length: f32,
        boyfriend_icon: &str,
        opponent_icon: &str,
    ) -> Self {
        let ClientPrefs = ClientPrefs::default();
        let hudFont = mod_support::load_ttf_font("assets/fonts/vcr.ttf")
            .await
            .ok();
        let pixelFont = mod_support::load_ttf_font("assets/fonts/pixel-latin.ttf")
            .await
            .ok();
        let countdownAssets = CountdownAssets::load().await;

        let mut healthBar = Bar::new("healthBar", 0.0, 2.0, false, "", "").await;
        let mut timeBar = Bar::new("timeBar", 0.0, 1.0, true, "", "").await;
        let iconP1 = HealthIcon::new(boyfriend_icon, true, ClientPrefs.data.antialiasing);
        let iconP2 = HealthIcon::new(opponent_icon, false, ClientPrefs.data.antialiasing);
        // Psych-compatible extra icon slots. They mirror the two main character
        // icons but stay hidden unless a mod explicitly enables iconP3/iconP4.
        let mut iconP3 = HealthIcon::new(boyfriend_icon, true, ClientPrefs.data.antialiasing);
        let mut iconP4 = HealthIcon::new(opponent_icon, false, ClientPrefs.data.antialiasing);
        iconP3.visible = false;
        iconP4.visible = false;

        let showTime = time_bar_shows_text(&ClientPrefs.data.timeBarType);
        let mut timeTxt = HudText::new(
            Self::STRUM_X + (CANVAS_WIDTH / 2.0) - 248.0,
            19.0,
            400.0,
            "",
            32,
        );
        timeTxt.visible = showTime;
        timeTxt.alpha = 0.0;
        timeTxt.borderSize = 2.0;
        if ClientPrefs.data.downScroll {
            timeTxt.y = CANVAS_HEIGHT - 44.0;
        }
        if time_bar_shows_song_name(&ClientPrefs.data.timeBarType) {
            timeTxt.text = song_name.to_string();
            timeTxt.size = 24;
            timeTxt.y += 3.0;
        }

        timeBar.x = (CANVAS_WIDTH - timeBar.width()) / 2.0;
        timeBar.y = timeTxt.y + (timeTxt.height() / 4.0);
        timeBar.bg_x = timeBar.x;
        timeBar.bg_y = timeBar.y;
        timeBar.alpha = 0.0;
        timeBar.visible = time_bar_shows_bar(&ClientPrefs.data.timeBarType);

        healthBar.x = (CANVAS_WIDTH - healthBar.width()) / 2.0;
        healthBar.y = CANVAS_HEIGHT
            * if ClientPrefs.data.downScroll {
                0.11
            } else {
                0.89
            };
        healthBar.bg_x = healthBar.x;
        healthBar.bg_y = healthBar.y;
        healthBar.leftToRight = false;
        healthBar.alpha = ClientPrefs.data.healthBarAlpha;
        healthBar.visible = !ClientPrefs.data.hideHud;

        let scoreTxt = HudText::new(0.0, healthBar.y + 40.0, CANVAS_WIDTH, "", 20);

        let ratingsData = Rating::loadDefault(&ClientPrefs.data);

        let botplayTxt = HudText::new(
            400.0,
            healthBar.y - 90.0,
            (CANVAS_WIDTH - 800.0).max(0.0),
            "BOTPLAY",
            32,
        );

        // JS Engine's renderedTxt: 32px VCR, centered on the HUD width and
        // outlined 1.25. Positioned in resizeHud() next to the health bar.
        let mut statsTxt = HudText::new(0.0, 0.0, CANVAS_WIDTH, "", 32);
        statsTxt.borderSize = 1.25;
        statsTxt.visible = false;

        let mut state = Self {
            health: 1.0,
            displayedHealth: 1.0,
            healthGain: 1.0,
            combo: 0,
            songScore: 0,
            songHits: 0,
            songMisses: 0,
            maxCombo: 0,
            songPercent: 0.0,
            songLength: song_length.max(0.0),
            songPosition: 0.0,
            renderStepSeconds: None,
            lastHealthIconBeat: -1,
            songName: song_name.to_string(),
            difficultyName: "Normal".to_string(),
            sawbladesMode: false,
            pendulumMode: false,
            isStoryMode: false,
            chartingMode: false,
            songSpeed: 1.0,
            chartSpeed: 1.0,
            songHasVocals: false,
            gfSpeed: 1,
            scrollSpeedTween: None,
            songBpm: 100.0,
            songBaseBpm: 100.0,
            stepCrochet: 150.0,
            bpmChanges: Vec::new(),
            chartPath: None,
            onlineChartModFolder: String::new(),
            songModFolder: String::new(),
            songLoaded: false,
            songStarted: false,
            startedCountdown: false,
            countdownActive: false,
            inGameOver: false,
            deathCounter: 0,
            countdownDelayElapsed: 0.0,
            countdownElapsed: 0.0,
            countdownLastStep: -1,
            loadStatus: "Presiona O para cargar un chart JSON".to_string(),
            inCutscene: false,
            videoPlayer: None,
            videoStartSongPositionMs: 0.0,
            preloadedVideoName: None,
            videoCamera: "other".to_string(),
            videoOrder: 0,
            stageVisible: true,

            ratingName: "?".to_string(),
            ratingFC: "Clear".to_string(),
            ratingPercent: 0.0,
            totalPlayed: 0,
            totalNotesHit: 0.0,
            ratingsData,
            ratingQuotes: rating_quotes::load_rating_quotes(&ClientPrefs.data.rateNameStuff),
            instakillOnMiss: false,
            practiceMode: false,
            healthLoss: 1.0,
            cpuControlled: false,
            showCombo: false,
            showComboNum: true,
            showRating: true,
            lastJudgementNoteSplash: false,

            healthBar,
            appliedHealthBarStyle: "healthBar".to_string(),
            timeBar,
            iconP1,
            iconP2,
            iconP3,
            iconP4,
            luaHealthBarOffset: Vec2::ZERO,
            luaTimeBarOffset: Vec2::ZERO,
            luaTimeTxtOffset: Vec2::ZERO,
            luaScoreTxtOffset: Vec2::ZERO,
            luaIconP1Offset: Vec2::ZERO,
            luaIconP2Offset: Vec2::ZERO,
            luaIconP3Offset: Vec2::ZERO,
            luaIconP4Offset: Vec2::ZERO,
            scoreTxt,
            timeTxt,
            botplayTxt,
            botplaySine: 0.0,
            statsTxt,
            npsWindow: Vec::new(),
            npsValue: 0.0,
            maxNPS: 0.0,
            renderedNotes: 0,
            maxRenderedNotes: 0,
            skippedNotes: 0,
            maxSkippedNotes: 0,
            comboGroup: Vec::new(),
            textPopups: Vec::new(),
            popupTextures: HashMap::new(),
            scoreTxtTween: 0.0,
            notes: Vec::new(),
            strumLineNotes: Vec::new(),
            notesSortedByStrumTime: true,
            notesCanUseTimeCulling: true,
            maxNoteSustainLength: 0.0,
            lastNoteCleanupPosition: 0.0,
            defaultStrumPositions: [[[0.0; 2]; 4]; 2],
            onlineMultiplayer: false,
            onlineRoleOpponent: false,
            onlineOneLaneMode: false,
            onlineHostSkin: None,
            onlineGuestSkin: None,
            onlineHostSkinAsPlayer: false,
            onlineEvents: Vec::new(),
            scriptManager: ScriptManager::default(),
            scriptBridge: LuaPropertyBridge::default(),
            scriptGroupSnapshotNoteCount: None,
            scriptSpriteApi: LuaSpriteApi::default(),
            luaSprites: Vec::new(),
            preloadedCharacters: HashMap::new(),
            pendingCharacterPreloads: Vec::new(),
            scriptTextApi: LuaTextApi::default(),
            luaTexts: Vec::new(),
            scriptRustApi: LuaRustApi::default(),
            scriptShaderApi: LuaShaderApi::default(),
            luaRustCameras: HashMap::new(),
            luaCameraShaders: HashMap::new(),
            luaShaderMaterials: HashMap::new(),
            luaSpriteShaderMaterials: HashMap::new(),
            luaSpriteShaderSources: HashMap::new(),
            luaSpriteShaderTextures: HashMap::new(),
            luaShaderUniforms: HashMap::new(),
            luaResizeFixEnabled: false,
            luaHudAfterHealthBar: Vec::new(),
            luaHudBeforeNotes: Vec::new(),
            gameRenderTarget: render_target(CANVAS_WIDTH as u32, CANVAS_HEIGHT as u32),
            hudRenderTarget: render_target(CANVAS_WIDTH as u32, CANVAS_HEIGHT as u32),
            otherRenderTarget: render_target(CANVAS_WIDTH as u32, CANVAS_HEIGHT as u32),
            shaderScratchTarget: render_target(CANVAS_WIDTH as u32, CANVAS_HEIGHT as u32),
            scriptSchedulerApi: LuaSchedulerApi::default(),
            luaTimers: Vec::new(),
            luaTweens: Vec::new(),
            scriptEventApi: LuaEventApi::default(),
            scriptGameplayApi: LuaGameplayApi::default(),
            scriptScriptApi: LuaScriptApi::default(),
            luaScriptOwner: String::new(),
            scriptSubstateApi: LuaSubstateApi::default(),
            luaCustomSubstate: None,
            luaSongAction: None,
            luaEndSongCallbackHandled: false,
            luaEndSongCallbackStopped: false,
            luaGameOverCallbackHandled: false,
            luaGameOverCallbackStopped: false,
            scriptVideoApi: LuaVideoApi::default(),
            pendingLuaSounds: Vec::new(),
            pendingLuaMusic: Vec::new(),
            pendingLuaPrecacheSounds: Vec::new(),
            pendingLuaPrecacheMusic: Vec::new(),
            pendingLuaPrecacheImages: Vec::new(),
            luaMusic: None,
            luaMusicVolume: 1.0,
            luaMusicPitch: 1.0,
            luaMusicFade: None,
            luaSongVolume: 1.0,
            luaSoundCache: HashMap::new(),
            luaMusicCache: HashMap::new(),
            #[cfg(not(target_arch = "wasm32"))]
            luaMusicPlayback: None,
            #[cfg(not(target_arch = "wasm32"))]
            luaTaggedSounds: HashMap::new(),
            scriptInputApi: LuaInputApi::default(),
            pendingLuaEvents: Vec::new(),
            scriptLastStep: -1,
            dispatchingRatingCallback: false,
            scriptBpmOverride: None,
            scriptScoreSaved: false,
            camera: GameCamera::new(CANVAS_WIDTH, CANVAS_HEIGHT),
            stageWorld: None,
            abotSpeaker: None,
            boyfriendCharacter: None,
            opponentCharacter: None,
            girlfriendCharacter: None,
            cameraSections: Vec::new(),
            currentCameraSection: 0,
            cameraEvents: Vec::new(),
            currentCameraEvent: 0,
            noteTexture: None,
            pixelNoteTexture: None,
            pixelNoteEndTexture: None,
            noteRgbTextures: Vec::new(),
            pixelNoteRgbTextures: Vec::new(),
            pixelNoteEndRgbTextures: Vec::new(),
            noteColorTextures: NoteColorTextures::default(),
            hurtNoteRgbTexture: None,
            hurtPixelNoteRgbTexture: None,
            hurtPixelNoteEndRgbTexture: None,
            noteAtlas: None,
            noteSplashTexture: None,
            noteSplashRgbTextures: Vec::new(),
            noteSplashPixelRgbTextures: Vec::new(),
            noteSplashAtlas: None,
            noteSplashElectricRgbTextures: Vec::new(),
            noteSplashElectricPixelRgbTextures: Vec::new(),
            noteSplashElectricTexture: None,
            noteSplashElectricAtlas: None,
            noteSplashes: Vec::new(),
            noteHoldCoverAssets: None,
            noteHoldCovers: Vec::new(),
            nextSplashVariant: 1,
            disableNoteRGB: false,
            instrumental: None,
            vocals: None,
            opponentVocals: None,
            hitSound: None,
            eventSounds: HashMap::new(),
            countdownAssets,
            #[cfg(not(target_arch = "wasm32"))]
            audioPlaybacks: Vec::new(),
            safeZoneOffset: 166.0,
            opponentScore: 0,
            opponentHits: 0,

            ClientPrefs,
            updateTime: showTime,
            paused: false,
            playbackRate: 1.0,
            crochet: Conductor::calculateCrochet(100.0),
            iconsAnimations: true,
            mobileHudLayout: false,

            stageUI: "normal".to_string(),
            uiPrefix: String::new(),
            uiPostfix: String::new(),
            isPixelStage: false,

            scoreTxtOthers: HashMap::new(),
            scoreTxtOthersTween: HashMap::new(),
            scoreTxtOriginY: 700.0,

            boyfriendHealthColorArray: [102, 255, 51],
            dadHealthColorArray: [255, 0, 0],

            hudFont,
            pixelFont,
        };

        state.scriptScriptApi = LuaScriptApi::new(state.scriptManager.registry());
        let script_api = state.scriptScriptApi.clone();
        script_api.register_api(&mut state.scriptManager);

        let script_bridge = state.scriptBridge.clone();
        script_bridge.register_api(&mut state.scriptManager);
        let sprite_api = state.scriptSpriteApi.clone();
        sprite_api.register_api_with_property_bridge(
            &mut state.scriptManager,
            state.scriptBridge.clone(),
        );
        let text_api = state.scriptTextApi.clone();
        text_api.register_api_with_property_bridge(
            &mut state.scriptManager,
            state.scriptBridge.clone(),
        );
        let scheduler_api = state.scriptSchedulerApi.clone();
        scheduler_api.register_api(&mut state.scriptManager);
        let event_api = state.scriptEventApi.clone();
        event_api.register_api(&mut state.scriptManager);
        let gameplay_api = state.scriptGameplayApi.clone();
        gameplay_api.register_api(&mut state.scriptManager);
        let substate_api = state.scriptSubstateApi.clone();
        substate_api.register_api(&mut state.scriptManager);
        let video_api = state.scriptVideoApi.clone();
        video_api.register_api(&mut state.scriptManager);
        let rust_api = state.scriptRustApi.clone();
        rust_api.register_api(&mut state.scriptManager);
        state
            .scriptShaderApi
            .set_known_objects(state.scriptSpriteApi.objects_handle());
        state
            .scriptShaderApi
            .set_shaders_enabled(state.ClientPrefs.data.shaders);
        let shader_api = state.scriptShaderApi.clone();
        shader_api.register_api(&mut state.scriptManager);
        lua_utilities::register_api(&mut state.scriptManager);
        LuaSaveApi::default().register_api(&mut state.scriptManager);
        let input_api = state.scriptInputApi.clone();
        input_api.set_keyboard_binds(state.ClientPrefs.data.keyboardBinds.clone());
        input_api.register_api(&mut state.scriptManager);
        state.reloadHealthBarColors();
        state.updateScoreText();
        state.resizeHud();
        state.update_hud(0.0);
        state
    }

    fn current_decimal_steps(&self) -> (f32, f32) {
        // Psych's MusicBeatState keeps curDecStep as a float so scripts can
        // interpolate beat-driven effects. Follow the same BPM timeline used
        // by psych_step_at_position, including a Lua setBpm() override.
        let step = if let Some(bpm) = self.scriptBpmOverride {
            psych_decimal_step_at_position(self.songPosition, bpm, &[])
        } else {
            psych_decimal_step_at_position(self.songPosition, self.songBaseBpm, &self.bpmChanges)
        };
        (step, step / 4.0)
    }

    fn script_globals(&self, current_step: i64) -> Vec<(String, ScriptValue)> {
        let (cur_dec_step, cur_dec_beat) = self.current_decimal_steps();
        let mut globals = vec![
            (
                "songName".to_string(),
                ScriptValue::String(self.songName.clone()),
            ),
            (
                "difficultyName".to_string(),
                ScriptValue::String(self.difficultyName.clone()),
            ),
            (
                "difficultyNameTranslation".to_string(),
                ScriptValue::String(self.difficultyName.clone()),
            ),
            (
                "difficultyPath".to_string(),
                ScriptValue::String(psych_difficulty_path(&self.difficultyName)),
            ),
            (
                "isStoryMode".to_string(),
                ScriptValue::Boolean(self.isStoryMode),
            ),
            (
                "chartingMode".to_string(),
                ScriptValue::Boolean(self.chartingMode),
            ),
            (
                "bpm".to_string(),
                ScriptValue::Number(self.songBaseBpm as f64),
            ),
            (
                "crochet".to_string(),
                ScriptValue::Number(self.crochet as f64),
            ),
            (
                "stepCrochet".to_string(),
                ScriptValue::Number(self.stepCrochet as f64),
            ),
            (
                "songPosition".to_string(),
                ScriptValue::Number(self.songPosition as f64),
            ),
            (
                "startedCountdown".to_string(),
                ScriptValue::Boolean(self.startedCountdown),
            ),
            (
                "inCutscene".to_string(),
                ScriptValue::Boolean(self.inCutscene),
            ),
            (
                "boyfriendName".to_string(),
                ScriptValue::String(
                    self.boyfriendCharacter
                        .as_ref()
                        .map_or_else(String::new, |character| character.name.clone()),
                ),
            ),
            (
                "dadName".to_string(),
                ScriptValue::String(
                    self.opponentCharacter
                        .as_ref()
                        .map_or_else(String::new, |character| character.name.clone()),
                ),
            ),
            (
                "gfName".to_string(),
                ScriptValue::String(
                    self.girlfriendCharacter
                        .as_ref()
                        .map_or_else(String::new, |character| character.name.clone()),
                ),
            ),
            ("curStep".to_string(), ScriptValue::Integer(current_step)),
            (
                "curBeat".to_string(),
                ScriptValue::Integer(current_step.div_euclid(4)),
            ),
            (
                "curDecStep".to_string(),
                ScriptValue::Number(cur_dec_step as f64),
            ),
            (
                "curDecBeat".to_string(),
                ScriptValue::Number(cur_dec_beat as f64),
            ),
            (
                "curSection".to_string(),
                ScriptValue::Integer(self.currentCameraSection as i64),
            ),
            (
                "mustHitSection".to_string(),
                ScriptValue::Boolean(
                    self.cameraSections
                        .get(self.currentCameraSection)
                        .is_some_and(|section| section.mustHitSection),
                ),
            ),
            (
                "gfSection".to_string(),
                ScriptValue::Boolean(
                    self.cameraSections
                        .get(self.currentCameraSection)
                        .is_some_and(|section| section.gfSection),
                ),
            ),
            (
                "altAnim".to_string(),
                ScriptValue::Boolean(
                    self.cameraSections
                        .get(self.currentCameraSection)
                        .is_some_and(|section| section.altAnim),
                ),
            ),
            (
                "inGameOver".to_string(),
                ScriptValue::Boolean(self.inGameOver),
            ),
            (
                "deaths".to_string(),
                ScriptValue::Integer(self.deathCounter as i64),
            ),
            (
                "health".to_string(),
                ScriptValue::Number(self.health as f64),
            ),
            (
                "score".to_string(),
                ScriptValue::Integer(self.songScore as i64),
            ),
            (
                "misses".to_string(),
                ScriptValue::Integer(self.songMisses as i64),
            ),
            (
                "songMisses".to_string(),
                ScriptValue::Integer(self.songMisses as i64),
            ),
            (
                "hits".to_string(),
                ScriptValue::Integer(self.songHits as i64),
            ),
            (
                "songHits".to_string(),
                ScriptValue::Integer(self.songHits as i64),
            ),
            (
                "songLength".to_string(),
                ScriptValue::Number(self.songLength as f64),
            ),
            (
                "ratingPercent".to_string(),
                ScriptValue::Number(self.ratingPercent as f64),
            ),
            (
                "rating".to_string(),
                ScriptValue::Number(self.ratingPercent as f64),
            ),
            (
                "totalPlayed".to_string(),
                ScriptValue::Integer(self.totalPlayed as i64),
            ),
            (
                "totalNotesHit".to_string(),
                ScriptValue::Number(self.totalNotesHit as f64),
            ),
            (
                "healthGainMult".to_string(),
                ScriptValue::Number(self.healthGain as f64),
            ),
            (
                "healthLossMult".to_string(),
                ScriptValue::Number(self.healthLoss as f64),
            ),
            (
                "ratingName".to_string(),
                ScriptValue::String(self.ratingName.clone()),
            ),
            (
                "ratingFC".to_string(),
                ScriptValue::String(self.ratingFC.clone()),
            ),
            ("combo".to_string(), ScriptValue::Integer(self.combo as i64)),
            (
                "maxCombo".to_string(),
                ScriptValue::Integer(self.maxCombo as i64),
            ),
            (
                "noteOffset".to_string(),
                ScriptValue::Number(self.ClientPrefs.data.noteOffset as f64),
            ),
            (
                "ratingOffset".to_string(),
                ScriptValue::Number(self.ClientPrefs.data.ratingOffset as f64),
            ),
            (
                "safeZoneOffset".to_string(),
                ScriptValue::Number(self.safeZoneOffset as f64),
            ),
            (
                "sickWindow".to_string(),
                ScriptValue::Number(self.ClientPrefs.data.sickWindow as f64),
            ),
            (
                "goodWindow".to_string(),
                ScriptValue::Number(self.ClientPrefs.data.goodWindow as f64),
            ),
            (
                "badWindow".to_string(),
                ScriptValue::Number(self.ClientPrefs.data.badWindow as f64),
            ),
            (
                "playbackRate".to_string(),
                ScriptValue::Number(self.playbackRate as f64),
            ),
            (
                "downscroll".to_string(),
                ScriptValue::Boolean(self.ClientPrefs.data.downScroll),
            ),
            (
                "botPlay".to_string(),
                ScriptValue::Boolean(self.cpuControlled),
            ),
            (
                "screenWidth".to_string(),
                ScriptValue::Number(CANVAS_WIDTH as f64),
            ),
            (
                "screenHeight".to_string(),
                ScriptValue::Number(CANVAS_HEIGHT as f64),
            ),
            (
                "curBpm".to_string(),
                ScriptValue::Number(self.songBpm as f64),
            ),
            (
                "scrollSpeed".to_string(),
                ScriptValue::Number(self.chartSpeed as f64),
            ),
            (
                "songPath".to_string(),
                ScriptValue::String(psych_song_path(&self.songName)),
            ),
            (
                "loadedSongName".to_string(),
                ScriptValue::String(self.songName.clone()),
            ),
            (
                "loadedSongPath".to_string(),
                ScriptValue::String(psych_song_path(&self.songName)),
            ),
            (
                "chartPath".to_string(),
                ScriptValue::String(
                    self.chartPath
                        .as_ref()
                        .map(|path| path.to_string_lossy().to_string())
                        .unwrap_or_default(),
                ),
            ),
            (
                "currentModDirectory".to_string(),
                ScriptValue::String(self.songModFolder.clone()),
            ),
            (
                "hasVocals".to_string(),
                ScriptValue::Boolean(self.songHasVocals),
            ),
            (
                "practice".to_string(),
                ScriptValue::Boolean(self.practiceMode),
            ),
            (
                "middlescroll".to_string(),
                ScriptValue::Boolean(self.ClientPrefs.data.middleScroll),
            ),
            (
                "framerate".to_string(),
                ScriptValue::Integer(self.ClientPrefs.data.framerate as i64),
            ),
            (
                "ghostTapping".to_string(),
                ScriptValue::Boolean(self.ClientPrefs.data.ghostTapping),
            ),
            (
                "hideHud".to_string(),
                ScriptValue::Boolean(self.ClientPrefs.data.hideHud),
            ),
            (
                "timeBarType".to_string(),
                ScriptValue::String(self.ClientPrefs.data.timeBarType.clone()),
            ),
            (
                "scoreZoom".to_string(),
                ScriptValue::Boolean(self.ClientPrefs.data.scoreZoom),
            ),
            (
                "cameraZoomOnBeat".to_string(),
                ScriptValue::Boolean(self.ClientPrefs.data.camZooms),
            ),
            (
                "noResetButton".to_string(),
                ScriptValue::Boolean(self.ClientPrefs.data.noReset),
            ),
            (
                "guitarHeroSustains".to_string(),
                ScriptValue::Boolean(self.ClientPrefs.data.guitarHeroSustains),
            ),
            (
                "noteSkin".to_string(),
                ScriptValue::String(self.ClientPrefs.data.noteSkin.clone()),
            ),
            (
                "noteSkinPostfix".to_string(),
                ScriptValue::String(psych_note_skin_postfix(&self.ClientPrefs.data.noteSkin)),
            ),
            (
                "splashSkin".to_string(),
                ScriptValue::String(self.ClientPrefs.data.splashSkin.clone()),
            ),
            (
                "splashSkinPostfix".to_string(),
                ScriptValue::String(psych_splash_skin_postfix(&self.ClientPrefs.data.splashSkin)),
            ),
            (
                "splashAlpha".to_string(),
                ScriptValue::Number(self.ClientPrefs.data.splashAlpha as f64),
            ),
            (
                "healthBarAlpha".to_string(),
                ScriptValue::Number(self.ClientPrefs.data.healthBarAlpha as f64),
            ),
            (
                "instakillOnMiss".to_string(),
                ScriptValue::Boolean(self.instakillOnMiss),
            ),
            (
                "buildTarget".to_string(),
                ScriptValue::String(psych_build_target().to_string()),
            ),
            (
                "flashingLights".to_string(),
                ScriptValue::Boolean(self.ClientPrefs.data.flashing),
            ),
            (
                "lowQuality".to_string(),
                ScriptValue::Boolean(self.ClientPrefs.data.lowQuality),
            ),
            (
                "shadersEnabled".to_string(),
                ScriptValue::Boolean(self.ClientPrefs.data.shaders),
            ),
            (
                "curStage".to_string(),
                ScriptValue::String(
                    self.stageWorld
                        .as_ref()
                        .map_or_else(String::new, |stage| stage.stage_name.clone()),
                ),
            ),
            (
                "isPixelStage".to_string(),
                ScriptValue::Boolean(self.camera.stageData.isPixelStage),
            ),
            (
                "defaultCamZoom".to_string(),
                ScriptValue::Number(self.camera.defaultZoom as f64),
            ),
            (
                "defaultCamHUDZoom".to_string(),
                ScriptValue::Number(self.camera.defaultHudZoom as f64),
            ),
        ];

        // Psych exposes four default X/Y globals for each side's receptor line.
        // Keep these as the original layout positions, not live tweened positions.
        for player in 0..2 {
            let side = if player == 1 { "Player" } else { "Opponent" };
            for lane in 0..4 {
                let [x, y] = self.defaultStrumPositions[player][lane];
                globals.push((
                    format!("default{side}StrumX{lane}"),
                    ScriptValue::Number(x as f64),
                ));
                globals.push((
                    format!("default{side}StrumY{lane}"),
                    ScriptValue::Number(y as f64),
                ));
            }
        }

        // Psych exposes the stage's default character group positions. They
        // stay constant even when a script moves the live character.
        for (name, point) in [
            ("defaultBoyfriendX", self.camera.stageData.boyfriend.x),
            ("defaultBoyfriendY", self.camera.stageData.boyfriend.y),
            ("defaultOpponentX", self.camera.stageData.opponent.x),
            ("defaultOpponentY", self.camera.stageData.opponent.y),
            ("defaultGirlfriendX", self.camera.stageData.girlfriend.x),
            ("defaultGirlfriendY", self.camera.stageData.girlfriend.y),
        ] {
            globals.push((name.to_string(), ScriptValue::Number(point as f64)));
        }

        globals
    }

    fn character_tween_property(
        character: Option<&CharacterSprite>,
        property: &str,
    ) -> Option<f32> {
        let character = character?;
        match property {
            "x" => Some(character.world_position.x),
            "y" => Some(character.world_position.y),
            "alpha" => Some(character.alpha),
            "scale" => Some(character.scale),
            "color.r" => Some(character.color.r),
            "color.g" => Some(character.color.g),
            "color.b" => Some(character.color.b),
            _ => None,
        }
    }

    fn bar_tween_property(bar: &Bar, property: &str) -> Option<f32> {
        match property {
            "x" => Some(bar.x),
            "y" => Some(bar.y),
            "alpha" => Some(bar.alpha),
            "percent" => Some(bar.percent),
            "angle" | "rotation" => Some(bar.angle),
            "scale.x" => Some(bar.scale_x),
            "scale.y" => Some(bar.scale_y),
            _ => None,
        }
    }

    fn bar_background_tween_property(bar: &Bar, property: &str) -> Option<f32> {
        match property {
            "x" => Some(bar.bg_x),
            "y" => Some(bar.bg_y),
            "alpha" => Some(bar.bg_alpha),
            "angle" | "rotation" => Some(bar.bg_angle),
            "scale.x" => Some(bar.bg_scale_x),
            "scale.y" => Some(bar.bg_scale_y),
            _ => None,
        }
    }

    fn apply_lua_text_commands(&mut self) {
        for command in self.scriptTextApi.take_commands() {
            match command {
                LuaTextCommand::Make {
                    tag,
                    text,
                    width,
                    x,
                    y,
                } => {
                    self.luaTexts.retain(|object| object.tag != tag);
                    if self.luaTexts.len() >= 128 || text.len() > 32_768 {
                        eprintln!("Lua text limit reached or text too large; ignoring {tag}");
                        continue;
                    }
                    self.luaTexts.push(LuaText::new(tag, text, width, x, y));
                }
                LuaTextCommand::Add(tag) => {
                    if let Some(text) = self.luaTexts.iter_mut().find(|text| text.tag == tag) {
                        text.added = true;
                    }
                }
                LuaTextCommand::Remove { tag, destroy } => {
                    if destroy {
                        self.luaTexts.retain(|text| text.tag != tag);
                    } else if let Some(text) = self.luaTexts.iter_mut().find(|text| text.tag == tag)
                    {
                        text.added = false;
                    }
                }
                LuaTextCommand::SetString { tag, value } => {
                    if let Some(text) = self.luaTexts.iter_mut().find(|text| text.tag == tag) {
                        text.text = value;
                    }
                }
                LuaTextCommand::SetSize { tag, value } => {
                    if let Some(text) = self.luaTexts.iter_mut().find(|text| text.tag == tag) {
                        text.size = value;
                    }
                }
                LuaTextCommand::SetWidth { tag, value } => {
                    if let Some(text) = self.luaTexts.iter_mut().find(|text| text.tag == tag) {
                        text.width = value;
                    }
                }
                LuaTextCommand::SetHeight { tag, value } => {
                    if let Some(text) = self.luaTexts.iter_mut().find(|text| text.tag == tag) {
                        text.height = value;
                    }
                }
                LuaTextCommand::SetAutoSize { tag, value } => {
                    if let Some(text) = self.luaTexts.iter_mut().find(|text| text.tag == tag) {
                        text.auto_size = value;
                    }
                }
                LuaTextCommand::SetBorder {
                    tag,
                    size,
                    color,
                    style,
                } => {
                    if let Some(text) = self.luaTexts.iter_mut().find(|text| text.tag == tag) {
                        text.set_border(size, &color, &style);
                    }
                }
                LuaTextCommand::SetColor { tag, color } => {
                    if let Some(text) = self.luaTexts.iter_mut().find(|text| text.tag == tag) {
                        text.set_color(&color);
                    }
                }
                LuaTextCommand::SetAlignment { tag, alignment } => {
                    if let Some(text) = self.luaTexts.iter_mut().find(|text| text.tag == tag) {
                        text.set_alignment(&alignment);
                    }
                }
                LuaTextCommand::SetFont { tag, font_name } => {
                    if let Some(asset_path) = lua_font_asset_path(&font_name) {
                        let loaded_font = mod_support::read_asset_bytes(&asset_path)
                            .ok()
                            .filter(|bytes| !bytes.is_empty() && bytes.len() <= 16 * 1024 * 1024)
                            .and_then(|bytes| {
                                macroquad::text::load_ttf_font_from_bytes(&bytes).ok()
                            });
                        if let Some(text) = self.luaTexts.iter_mut().find(|text| text.tag == tag) {
                            if let Some(font) = loaded_font {
                                text.font = Some(font);
                                text.font_name = font_name;
                            } else {
                                eprintln!("Lua text font could not be loaded: {asset_path}");
                            }
                        }
                    }
                }
                LuaTextCommand::SetItalic { tag, italic } => {
                    if let Some(text) = self.luaTexts.iter_mut().find(|text| text.tag == tag) {
                        text.italic = italic;
                    }
                }
            }
        }
    }

    fn get_lua_target_property(&self, target: &str, property: &str) -> Option<f32> {
        let (target, resolved_property) = resolve_lua_tween_target(target, property);
        let property = resolved_property.as_str();
        if let Some(sprite) = self.luaSprites.iter().find(|sprite| sprite.tag == target) {
            let value = sprite.get_property(property);
            return script_number(&value);
        }
        if let Some(text) = self.luaTexts.iter().find(|text| text.tag == target) {
            return text.get_property(property);
        }
        if let Some(index) = parse_strum_tween_target(target) {
            if let Some(strum) = self
                .strumLineNotes
                .get(index % self.strumLineNotes.len().max(1))
            {
                return match property {
                    "x" => Some(strum.x),
                    "y" => Some(strum.y),
                    "angle" => Some(strum.angle),
                    "alpha" => Some(strum.alpha),
                    "direction" => Some(strum.direction),
                    _ => None,
                };
            }
        }

        match target.to_ascii_lowercase().as_str() {
            "camgame" | "game" | "camera" => match property {
                "x" => Some(self.camera.scriptGameOffset.x),
                "y" => Some(self.camera.scriptGameOffset.y),
                "angle" => Some(self.camera.gameAngle),
                "alpha" => Some(self.camera.gameAlpha),
                "zoom" => Some(self.camera.zoom),
                _ => None,
            },
            "camhud" | "hud" => match property {
                "x" => Some(self.camera.scriptHudOffset.x),
                "y" => Some(self.camera.scriptHudOffset.y),
                "angle" => Some(self.camera.hudAngle),
                "alpha" => Some(self.camera.hudAlpha),
                "zoom" => Some(self.camera.hudZoom),
                _ => None,
            },
            "boyfriend" | "bf" => {
                Self::character_tween_property(self.boyfriendCharacter.as_ref(), property)
            }
            "dad" | "opponent" => {
                Self::character_tween_property(self.opponentCharacter.as_ref(), property)
            }
            "gf" | "girlfriend" => {
                Self::character_tween_property(self.girlfriendCharacter.as_ref(), property)
            }
            "healthbar" => Self::bar_tween_property(&self.healthBar, property),
            "healthbarbg" => Self::bar_background_tween_property(&self.healthBar, property),
            "timebar" => Self::bar_tween_property(&self.timeBar, property),
            "timebarbg" => Self::bar_background_tween_property(&self.timeBar, property),
            "iconp1" => match property {
                "x" => Some(self.iconP1.x),
                "y" => Some(self.iconP1.y),
                "alpha" => Some(self.iconP1.alpha),
                "scale" => Some(self.iconP1.scale),
                "rotation" | "angle" => Some(self.iconP1.rotation),
                _ => None,
            },
            "iconp2" => match property {
                "x" => Some(self.iconP2.x),
                "y" => Some(self.iconP2.y),
                "alpha" => Some(self.iconP2.alpha),
                "scale" => Some(self.iconP2.scale),
                "rotation" | "angle" => Some(self.iconP2.rotation),
                _ => None,
            },
            "iconp3" => match property {
                "x" => Some(self.iconP3.x),
                "y" => Some(self.iconP3.y),
                "alpha" => Some(self.iconP3.alpha),
                "scale" => Some(self.iconP3.scale),
                "rotation" | "angle" => Some(self.iconP3.rotation),
                _ => None,
            },
            "iconp4" => match property {
                "x" => Some(self.iconP4.x),
                "y" => Some(self.iconP4.y),
                "alpha" => Some(self.iconP4.alpha),
                "scale" => Some(self.iconP4.scale),
                "rotation" | "angle" => Some(self.iconP4.rotation),
                _ => None,
            },
            "timetxt" => match property {
                "x" => Some(self.timeTxt.x),
                "y" => Some(self.timeTxt.y),
                "alpha" => Some(self.timeTxt.alpha),
                "scale" => Some(self.timeTxt.scale),
                _ => None,
            },
            "scoretxt" => match property {
                "x" => Some(self.scoreTxt.x),
                "y" => Some(self.scoreTxt.y),
                "alpha" => Some(self.scoreTxt.alpha),
                "scale" => Some(self.scoreTxt.scale),
                _ => None,
            },
            _ => None,
        }
    }

    fn set_lua_camera_numeric_property(
        &mut self,
        target: &str,
        property: &str,
        value: f32,
    ) -> bool {
        if !value.is_finite() {
            return false;
        }
        match target.to_ascii_lowercase().as_str() {
            "camgame" | "game" | "camera" => match property {
                "x" => self.camera.scriptGameOffset.x = value,
                "y" => self.camera.scriptGameOffset.y = value,
                "angle" => self.camera.gameAngle = value,
                "alpha" => self.camera.gameAlpha = value.clamp(0.0, 1.0),
                "zoom" => self.camera.zoom = value.max(0.01),
                _ => return false,
            },
            "camhud" | "hud" => match property {
                "x" => self.camera.scriptHudOffset.x = value,
                "y" => self.camera.scriptHudOffset.y = value,
                "angle" => self.camera.hudAngle = value,
                "alpha" => self.camera.hudAlpha = value.clamp(0.0, 1.0),
                "zoom" => self.camera.hudZoom = value.max(0.01),
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    fn set_lua_hud_numeric_property(&mut self, target: &str, property: &str, value: f32) -> bool {
        if !value.is_finite() {
            return false;
        }

        let width = CANVAS_WIDTH;
        let height = CANVAS_HEIGHT;
        let time_txt_base_x = Self::STRUM_X + (width / 2.0) - 248.0;
        let time_txt_base_y = if self.ClientPrefs.data.downScroll {
            height - 44.0
        } else {
            19.0
        } + if time_bar_shows_song_name(&self.ClientPrefs.data.timeBarType) {
            3.0
        } else {
            0.0
        };
        let health_bar_base_y = height
            * if self.ClientPrefs.data.downScroll {
                0.11
            } else {
                0.89
            };

        match target.to_ascii_lowercase().as_str() {
            "healthbar" => match property {
                "x" => {
                    self.luaHealthBarOffset.x = value - (width - self.healthBar.width()) / 2.0;
                    self.healthBar.x = value;
                }
                "y" => {
                    self.luaHealthBarOffset.y = value - health_bar_base_y;
                    self.healthBar.y = value;
                }
                "angle" | "rotation" => self.healthBar.angle = value,
                "scale.x" => self.healthBar.scale_x = value.clamp(0.01, 20.0),
                "scale.y" => self.healthBar.scale_y = value.clamp(0.01, 20.0),
                _ => return false,
            },
            "healthbarbg" => {
                let value = ScriptValue::Number(value as f64);
                if !set_bar_background_script_property(&mut self.healthBar, property, &value) {
                    return false;
                }
            }
            "timebar" => match property {
                "x" => {
                    self.luaTimeBarOffset.x = value - (width - self.timeBar.width()) / 2.0;
                    self.timeBar.x = value;
                }
                "y" => {
                    let base_y = time_txt_base_y + self.timeTxt.height() / 4.0;
                    self.luaTimeBarOffset.y = value - base_y;
                    self.timeBar.y = value;
                }
                "angle" | "rotation" => self.timeBar.angle = value,
                "scale.x" => self.timeBar.scale_x = value.clamp(0.01, 20.0),
                "scale.y" => self.timeBar.scale_y = value.clamp(0.01, 20.0),
                _ => return false,
            },
            "timebarbg" => {
                let value = ScriptValue::Number(value as f64);
                if !set_bar_background_script_property(&mut self.timeBar, property, &value) {
                    return false;
                }
            }
            "timetxt" => match property {
                "x" => {
                    self.luaTimeTxtOffset.x = value - time_txt_base_x;
                    self.timeTxt.x = value;
                }
                "y" => {
                    self.luaTimeTxtOffset.y = value - time_txt_base_y;
                    self.timeTxt.y = value;
                }
                "alpha" => self.timeTxt.alpha = value.clamp(0.0, 1.0),
                "scale" => self.timeTxt.scale = value.clamp(0.01, 10.0),
                _ => return false,
            },
            "scoretxt" => match property {
                "x" => {
                    self.luaScoreTxtOffset.x = value;
                    self.scoreTxt.x = value;
                }
                "y" => {
                    let base_y = self.healthBar.y + 40.0;
                    self.luaScoreTxtOffset.y = value - base_y;
                    self.scoreTxt.y = value;
                }
                "alpha" => self.scoreTxt.alpha = value.clamp(0.0, 1.0),
                "scale" => self.scoreTxt.scale = value.clamp(0.01, 10.0),
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    fn set_lua_health_icon_property(
        &mut self,
        icon_index: usize,
        property: &str,
        value: &ScriptValue,
    ) {
        let number = script_number(value);
        let base_y = self.healthBar.y - 75.0;
        let base_x = match icon_index {
            1 => self.healthBar.barCenter + (150.0 * self.iconP1.scale - 150.0) / 2.0 - 26.0,
            2 => self.healthBar.barCenter - (150.0 * self.iconP2.scale) / 2.0 - 52.0,
            3 => self.healthBar.barCenter + (150.0 * self.iconP3.scale - 150.0) / 2.0 - 26.0,
            4 => self.healthBar.barCenter - (150.0 * self.iconP4.scale) / 2.0 - 52.0,
            _ => return,
        };
        let (icon, offset) = match icon_index {
            1 => (&mut self.iconP1, &mut self.luaIconP1Offset),
            2 => (&mut self.iconP2, &mut self.luaIconP2Offset),
            3 => (&mut self.iconP3, &mut self.luaIconP3Offset),
            4 => (&mut self.iconP4, &mut self.luaIconP4Offset),
            _ => return,
        };

        match property {
            "x" => {
                if let Some(value) = number {
                    offset.x = value - base_x;
                    icon.x = value;
                }
            }
            "y" => {
                if let Some(value) = number {
                    offset.y = value - base_y;
                    icon.y = value;
                }
            }
            "alpha" => {
                if let Some(value) = number {
                    icon.alpha = value.clamp(0.0, 1.0);
                }
            }
            "scale" => {
                if let Some(value) = number {
                    icon.scale = value.clamp(0.01, 10.0);
                }
            }
            "rotation" | "angle" => {
                if let Some(value) = number {
                    icon.rotation = value;
                }
            }
            "visible" => {
                if let Some(value) = script_boolean(value) {
                    icon.visible = value;
                }
            }
            "flipX" | "flip_x" => {
                if let Some(value) = script_boolean(value) {
                    icon.flip_x = value;
                }
            }
            _ => {}
        }
    }

    fn set_lua_target_property(&mut self, target: &str, property: &str, value: f32) {
        if !value.is_finite() {
            return;
        }
        let (target, resolved_property) = resolve_lua_tween_target(target, property);
        let property = resolved_property.as_str();
        let script_value = ScriptValue::Number(value as f64);
        if let Some(sprite) = self
            .luaSprites
            .iter_mut()
            .find(|sprite| sprite.tag == target)
        {
            sprite.set_property(property, &script_value);
            return;
        }
        if let Some(text) = self.luaTexts.iter_mut().find(|text| text.tag == target) {
            text.set_property(property, value);
            return;
        }
        if let Some(index) = parse_strum_tween_target(target) {
            let strum_count = self.strumLineNotes.len();
            if strum_count > 0
                && let Some(strum) = self.strumLineNotes.get_mut(index % strum_count)
            {
                match property {
                    "x" => strum.x = value,
                    "y" => strum.y = value,
                    "angle" => strum.angle = value,
                    "alpha" => strum.alpha = value.clamp(0.0, 1.0),
                    "direction" => strum.direction = value,
                    _ => {}
                }
            }
            return;
        }

        match target.to_ascii_lowercase().as_str() {
            "camgame" | "game" | "camera" => {
                self.set_lua_camera_numeric_property("camGame", property, value);
            }
            "camhud" | "hud" => {
                self.set_lua_camera_numeric_property("camHUD", property, value);
            }
            "boyfriend" | "bf" => {
                if let Some(character) = self.boyfriendCharacter.as_mut() {
                    set_character_script_property(Some(character), property, &script_value);
                }
            }
            "dad" | "opponent" => {
                if let Some(character) = self.opponentCharacter.as_mut() {
                    set_character_script_property(Some(character), property, &script_value);
                }
            }
            "gf" | "girlfriend" => {
                if let Some(character) = self.girlfriendCharacter.as_mut() {
                    set_character_script_property(Some(character), property, &script_value);
                }
            }
            "healthbar" | "timebar" | "timetxt" | "scoretxt" => {
                self.set_lua_hud_numeric_property(target, property, value);
            }
            "healthbarbg" => {
                set_bar_background_script_property(&mut self.healthBar, property, &script_value);
            }
            "timebarbg" => {
                set_bar_background_script_property(&mut self.timeBar, property, &script_value);
            }
            "iconp1" => self.set_lua_health_icon_property(1, property, &script_value),
            "iconp2" => self.set_lua_health_icon_property(2, property, &script_value),
            "iconp3" => self.set_lua_health_icon_property(3, property, &script_value),
            "iconp4" => self.set_lua_health_icon_property(4, property, &script_value),
            _ => {}
        }
    }

    fn apply_lua_scheduler_commands(&mut self) {
        for command in self.scriptSchedulerApi.take_commands() {
            match command {
                LuaSchedulerCommand::RunTimer {
                    tag,
                    duration,
                    loops,
                } => {
                    self.luaTimers.retain(|timer| timer.tag != tag);
                    if self.luaTimers.len() < 256 {
                        self.luaTimers.push(LuaTimer::new(tag, duration, loops));
                    }
                }
                LuaSchedulerCommand::CancelTimer(tag) => {
                    self.luaTimers.retain(|timer| timer.tag != tag);
                }
                LuaSchedulerCommand::CancelTween(tag) => {
                    self.luaTweens.retain(|tween| tween.tag != tag);
                }
                LuaSchedulerCommand::StartTween {
                    tag,
                    target,
                    values,
                    duration,
                    ease,
                    start_delay,
                    on_start,
                    on_update,
                    on_complete,
                    emit_completed,
                } => {
                    self.luaTweens.retain(|tween| tween.tag != tag);
                    if self.luaTweens.len() >= 256 || values.len() > 16 {
                        eprintln!("Lua tween limit reached; ignoring {tag}");
                        continue;
                    }
                    let properties = values
                        .into_iter()
                        .filter_map(|(property, end)| {
                            self.get_lua_target_property(&target, &property)
                                .filter(|start| start.is_finite() && end.is_finite())
                                .map(|start| LuaTweenProperty {
                                    property,
                                    start,
                                    end,
                                })
                        })
                        .collect::<Vec<_>>();
                    if !properties.is_empty() {
                        self.luaTweens.push(LuaTween::new(
                            tag,
                            target,
                            properties,
                            duration,
                            ease,
                            start_delay,
                            on_start,
                            on_update,
                            on_complete,
                            emit_completed,
                        ));
                    }
                }
            }
        }
    }

    fn update_lua_schedulers(&mut self, elapsed: f32) {
        let mut timer_callbacks = Vec::new();
        for timer in &mut self.luaTimers {
            timer_callbacks.extend(timer.advance(elapsed));
        }
        self.luaTimers.retain(|timer| !timer.finished());

        let mut tween_updates = Vec::new();
        let mut tween_option_starts = Vec::new();
        let mut tween_option_updates = Vec::new();
        let mut tween_option_completes = Vec::new();
        let mut tween_callbacks = Vec::new();
        let mut finished_tweens = Vec::new();
        for tween in &mut self.luaTweens {
            let (values, started, finished) = tween.advance(elapsed);
            let advanced = !values.is_empty();
            for (property, value) in values {
                tween_updates.push((tween.target.clone(), property, value));
            }
            // startTween's option callbacks receive Psych's internal
            // `tween_<formatted tag>` name, unlike onTweenCompleted.
            let option_tag = format!(
                "tween_{}",
                tween.tag.trim().replace(' ', "_").replace('.', "")
            );
            if started && let Some(callback) = &tween.on_start {
                tween_option_starts.push((
                    callback.clone(),
                    option_tag.clone(),
                    tween.target.clone(),
                ));
            }
            if (started || advanced)
                && let Some(callback) = &tween.on_update
            {
                tween_option_updates.push((
                    callback.clone(),
                    option_tag.clone(),
                    tween.target.clone(),
                ));
            }
            if finished {
                finished_tweens.push(tween.tag.clone());
                if tween.emit_completed {
                    tween_callbacks.push((tween.tag.clone(), tween.target.clone()));
                }
                if let Some(callback) = &tween.on_complete {
                    tween_option_completes.push((
                        callback.clone(),
                        option_tag,
                        tween.target.clone(),
                    ));
                }
            }
        }
        self.luaTweens
            .retain(|tween| !finished_tweens.iter().any(|tag| tag == &tween.tag));

        for (target, property, value) in tween_updates {
            self.set_lua_target_property(&target, &property, value);
        }
        for (tag, loops, loops_left) in timer_callbacks {
            self.dispatch_script_callback(
                "onTimerCompleted",
                &[
                    ScriptValue::String(tag),
                    ScriptValue::Integer(loops),
                    ScriptValue::Integer(loops_left),
                ],
            );
        }
        for (callback, tag, target) in tween_option_starts {
            self.dispatch_script_callback(
                &callback,
                &[ScriptValue::String(tag), ScriptValue::String(target)],
            );
        }
        for (callback, tag, target) in tween_option_updates {
            self.dispatch_script_callback(
                &callback,
                &[ScriptValue::String(tag), ScriptValue::String(target)],
            );
        }
        for (tag, target) in tween_callbacks {
            self.dispatch_script_callback(
                "onTweenCompleted",
                &[ScriptValue::String(tag), ScriptValue::String(target)],
            );
        }
        for (callback, tag, target) in tween_option_completes {
            self.dispatch_script_callback(
                &callback,
                &[ScriptValue::String(tag), ScriptValue::String(target)],
            );
        }
        self.apply_lua_scheduler_commands();
    }

    fn apply_lua_video_commands(&mut self) {
        for command in self.scriptVideoApi.take_commands() {
            match command {
                LuaVideoCommand::Start {
                    name,
                    can_skip,
                    for_mid_song,
                    should_loop,
                    play_on_load,
                } => {
                    let use_preloaded = self.preloadedVideoName.as_deref() == Some(name.as_str());
                    self.preloadedVideoName = None;
                    self.videoCamera = "other".to_string();
                    self.videoOrder = 0;
                    self.inCutscene = !for_mid_song;
                    self.videoStartSongPositionMs = self.songPosition as f64;

                    if use_preloaded {
                        if let Some(player) = self.videoPlayer.as_mut() {
                            player.configure(can_skip, for_mid_song, should_loop);
                            if play_on_load {
                                if let Err(error) = player.play() {
                                    eprintln!("Lua startVideo [{name}] (preloaded): {error}");
                                    self.videoPlayer = None;
                                    self.inCutscene = false;
                                } else {
                                    eprintln!("Lua video started from loading preload: {name}");
                                }
                            } else {
                                eprintln!("Lua video ready (deferred playback): {name}");
                            }
                            continue;
                        }
                    }

                    self.videoPlayer = None;
                    let Some(path) = mod_support::resolve_video_path(&name) else {
                        eprintln!(
                            "Lua startVideo: no se encontró el vídeo '{name}' en videos/ del mod activo."
                        );
                        self.inCutscene = false;
                        continue;
                    };
                    match VideoPlayer::new(
                        &path,
                        can_skip,
                        for_mid_song,
                        should_loop,
                        play_on_load,
                        self.ClientPrefs.data.antialiasing,
                    ) {
                        Ok(player) => {
                            eprintln!("Lua video loaded: {}", path.display());
                            self.videoPlayer = Some(player);
                        }
                        Err(error) => {
                            eprintln!("Lua startVideo [{name}]: {error}");
                            self.inCutscene = false;
                        }
                    }
                }
                LuaVideoCommand::Play => {
                    self.videoStartSongPositionMs = self.songPosition as f64;
                    if let Some(player) = self.videoPlayer.as_mut()
                        && let Err(error) = player.play()
                    {
                        eprintln!("Lua playVideo: {error}");
                    }
                }
                LuaVideoCommand::Pause => {
                    if let Some(player) = self.videoPlayer.as_mut() {
                        player.pause();
                    }
                }
                LuaVideoCommand::Resume => {
                    if let Some(player) = self.videoPlayer.as_mut() {
                        player.resume();
                    }
                }
                LuaVideoCommand::Stop => {
                    if let Some(mut player) = self.videoPlayer.take() {
                        player.stop();
                    }
                    self.preloadedVideoName = None;
                    self.inCutscene = false;
                }
            }
        }
    }

    pub fn update_video(&mut self, elapsed: f32, skip_held: bool) {
        let Some(player) = self.videoPlayer.as_mut() else {
            return;
        };
        let video_position_ms = (self.songPosition as f64 - self.videoStartSongPositionMs).max(0.0);
        player.update(
            elapsed,
            skip_held,
            self.ClientPrefs.data.antialiasing,
            video_position_ms,
        );
        if let Some(error) = player.take_error() {
            eprintln!("Lua video startup: {error}");
        }
        if player.is_finished() {
            self.videoPlayer = None;
            self.preloadedVideoName = None;
            self.inCutscene = false;
        }
    }

    fn apply_lua_sprite_commands(&mut self) {
        for command in self.scriptSpriteApi.take_commands() {
            match command {
                LuaSpriteCommand::Make {
                    tag,
                    image,
                    x,
                    y,
                    animated,
                } => {
                    self.luaSprites.retain(|sprite| sprite.tag != tag);
                    if self.luaSprites.len() >= 512 {
                        eprintln!("Lua sprite limit reached (512); ignoring {tag}");
                        continue;
                    }
                    match LuaSprite::from_image(tag.clone(), image.as_deref(), x, y, animated) {
                        Ok(sprite) => self.luaSprites.push(sprite),
                        Err(error) => eprintln!("Lua sprite load error [{tag}]: {error}"),
                    }
                }
                LuaSpriteCommand::MakeFlxAnimate { tag, x, y } => {
                    self.luaSprites.retain(|sprite| sprite.tag != tag);
                    if self.luaSprites.len() >= 512 {
                        eprintln!("Lua sprite limit reached (512); ignoring {tag}");
                        continue;
                    }
                    self.luaSprites.push(LuaSprite::from_flx_animate(tag, x, y));
                }
                LuaSpriteCommand::LoadAnimateAtlas { tag, folder } => {
                    if let Some(sprite) =
                        self.luaSprites.iter_mut().find(|sprite| sprite.tag == tag)
                    {
                        if !sprite.load_animate_atlas(&folder, self.ClientPrefs.data.antialiasing) {
                            eprintln!("FlxAnimate atlas load error [{tag}]: {folder}");
                        }
                    }
                }
                LuaSpriteCommand::AddAnimationBySymbol {
                    tag,
                    name,
                    symbol,
                    framerate,
                    looped,
                    mat_x,
                    mat_y,
                } => {
                    if let Some(sprite) =
                        self.luaSprites.iter_mut().find(|sprite| sprite.tag == tag)
                        && !sprite
                            .add_animation_by_symbol(name, &symbol, framerate, looped, mat_x, mat_y)
                    {
                        eprintln!("FlxAnimate symbol not found [{tag}]: {symbol}");
                    }
                }
                LuaSpriteCommand::AddAnimationBySymbolIndices {
                    tag,
                    name,
                    symbol,
                    indices,
                    framerate,
                    looped,
                    mat_x,
                    mat_y,
                } => {
                    if let Some(sprite) =
                        self.luaSprites.iter_mut().find(|sprite| sprite.tag == tag)
                        && !sprite.add_animation_by_symbol_indices(
                            name, &symbol, &indices, framerate, looped, mat_x, mat_y,
                        )
                    {
                        eprintln!("FlxAnimate symbol not found [{tag}]: {symbol}");
                    }
                }
                LuaSpriteCommand::LoadGraphic {
                    tag,
                    image,
                    animated,
                    grid_x,
                    grid_y,
                } => {
                    if let Some(sprite) =
                        self.luaSprites.iter_mut().find(|sprite| sprite.tag == tag)
                    {
                        if let Err(error) =
                            sprite.load_graphic(image.as_deref(), animated, grid_x, grid_y)
                        {
                            eprintln!("Lua sprite graphic reload error [{tag}]: {error}");
                        }
                    }
                }
                LuaSpriteCommand::LoadFrames {
                    tag,
                    image,
                    sprite_type,
                } => {
                    if let Some(sprite) =
                        self.luaSprites.iter_mut().find(|sprite| sprite.tag == tag)
                    {
                        if let Err(error) = sprite.load_frames(&image, &sprite_type) {
                            eprintln!("Lua sprite frames load error [{tag}]: {error}");
                        }
                    }
                }
                LuaSpriteCommand::LoadMultipleFrames { tag, images } => {
                    if let Some(sprite) =
                        self.luaSprites.iter_mut().find(|sprite| sprite.tag == tag)
                    {
                        if let Err(error) = sprite.load_multiple_frames(&images) {
                            eprintln!("Lua sprite multi-frame load error [{tag}]: {error}");
                        }
                    }
                }
                LuaSpriteCommand::Add { tag, in_front } => {
                    if let Some(sprite) =
                        self.luaSprites.iter_mut().find(|sprite| sprite.tag == tag)
                    {
                        sprite.added = true;
                        sprite.in_front = in_front;
                    }
                }
                LuaSpriteCommand::Remove { tag, destroy } => {
                    if destroy {
                        self.luaSprites.retain(|sprite| sprite.tag != tag);
                        self.scriptShaderApi.clear_object(&tag);
                        self.luaSpriteShaderMaterials.remove(&tag);
                        self.luaSpriteShaderTextures
                            .retain(|(owner, _), _| owner != &tag);
                    } else if let Some(sprite) =
                        self.luaSprites.iter_mut().find(|sprite| sprite.tag == tag)
                    {
                        sprite.added = false;
                    }
                }
                LuaSpriteCommand::AddAnimation {
                    tag,
                    name,
                    prefix,
                    framerate,
                    looped,
                } => {
                    if let Some(sprite) =
                        self.luaSprites.iter_mut().find(|sprite| sprite.tag == tag)
                    {
                        if !sprite.add_animation(name.clone(), &prefix, framerate, looped) {
                            eprintln!("Lua sprite animation not found [{tag}]: {prefix}");
                        }
                    }
                }
                LuaSpriteCommand::AddAnimationIndices {
                    tag,
                    name,
                    prefix,
                    indices,
                    framerate,
                    looped,
                } => {
                    if let Some(sprite) =
                        self.luaSprites.iter_mut().find(|sprite| sprite.tag == tag)
                    {
                        if !sprite.add_animation_indices(
                            name.clone(),
                            &prefix,
                            &indices,
                            framerate,
                            looped,
                        ) {
                            eprintln!("Lua sprite indexed animation not found [{tag}]: {prefix}");
                        }
                    }
                }
                LuaSpriteCommand::AddAnimationFrames {
                    tag,
                    name,
                    frames,
                    framerate,
                    looped,
                } => {
                    if let Some(sprite) =
                        self.luaSprites.iter_mut().find(|sprite| sprite.tag == tag)
                    {
                        if !sprite.add_animation_frames(name.clone(), &frames, framerate, looped) {
                            eprintln!("Lua sprite frame animation not found [{tag}]: {name}");
                        }
                    }
                }
                LuaSpriteCommand::PlayAnimation {
                    tag,
                    name,
                    force,
                    reverse,
                    start_frame,
                } => {
                    if let Some(sprite) =
                        self.luaSprites.iter_mut().find(|sprite| sprite.tag == tag)
                    {
                        if !sprite.play_animation(&name, force, reverse, start_frame) {
                            eprintln!("Lua sprite animation does not exist [{tag}]: {name}");
                        }
                    }
                }
                LuaSpriteCommand::SetCamera { tag, camera } => {
                    if tag == "videoCutscene" {
                        self.videoCamera = match camera.to_ascii_lowercase().as_str() {
                            "game" | "camgame" => "game".to_string(),
                            "hud" | "camhud" => "hud".to_string(),
                            "other" | "camother" => "other".to_string(),
                            _ => "other".to_string(),
                        };
                    } else if let Some(sprite) =
                        self.luaSprites.iter_mut().find(|sprite| sprite.tag == tag)
                    {
                        sprite.camera = camera;
                    }
                }
                LuaSpriteCommand::Scale { tag, x, y } => {
                    if let Some(sprite) =
                        self.luaSprites.iter_mut().find(|sprite| sprite.tag == tag)
                    {
                        sprite.scale_x = x;
                        sprite.scale_y = y;
                    }
                }
                LuaSpriteCommand::MakeGraphic {
                    tag,
                    width,
                    height,
                    color,
                } => {
                    if let Some(sprite) =
                        self.luaSprites.iter_mut().find(|sprite| sprite.tag == tag)
                    {
                        sprite.set_graphic(width, height, &color);
                    }
                }
                LuaSpriteCommand::SetOrder { tag, position } => {
                    if tag == "videoCutscene" {
                        self.videoOrder = position;
                        continue;
                    }
                    if let Some(index) = self
                        .luaSprites
                        .iter()
                        .position(|sprite| sprite.tag == tag && sprite.added)
                    {
                        let sprite = self.luaSprites.remove(index);
                        let added_indices = self
                            .luaSprites
                            .iter()
                            .enumerate()
                            .filter_map(|(index, item)| item.added.then_some(index))
                            .collect::<Vec<_>>();
                        let new_index = added_indices
                            .get(position)
                            .copied()
                            .or_else(|| added_indices.last().map(|index| index + 1))
                            .unwrap_or(self.luaSprites.len());
                        self.luaSprites.insert(new_index, sprite);
                    }
                }
                LuaSpriteCommand::SetBlendMode { tag, mode } => {
                    if let Some(sprite) =
                        self.luaSprites.iter_mut().find(|sprite| sprite.tag == tag)
                    {
                        sprite.blend_mode = mode;
                    }
                }
                LuaSpriteCommand::SetScrollFactor { tag, x, y } => {
                    if let Some(sprite) =
                        self.luaSprites.iter_mut().find(|sprite| sprite.tag == tag)
                    {
                        sprite.scroll_x = x;
                        sprite.scroll_y = y;
                    }
                }
                LuaSpriteCommand::SetGraphicSize {
                    tag,
                    width,
                    height,
                    update_hitbox,
                } => {
                    if let Some(sprite) =
                        self.luaSprites.iter_mut().find(|sprite| sprite.tag == tag)
                    {
                        sprite.set_graphic_size(width, height, update_hitbox);
                    }
                }
                LuaSpriteCommand::ScreenCenter { tag, axes } => {
                    if let Some(sprite) =
                        self.luaSprites.iter_mut().find(|sprite| sprite.tag == tag)
                    {
                        sprite.screen_center(&axes, CANVAS_WIDTH, CANVAS_HEIGHT);
                    } else if let Some(text) = self.luaTexts.iter_mut().find(|text| text.tag == tag)
                    {
                        text.screen_center(&axes, CANVAS_WIDTH, CANVAS_HEIGHT);
                    }
                }
            }
        }
        // Keep the Lua-readable width/height mirror aligned with the current
        // animation frame (FlxSprite.updateHitbox semantics).
        for sprite in &self.luaSprites {
            let (width, height) = sprite.frame_size();
            self.scriptBridge
                .set_lua_sprite_dimensions(&sprite.tag, width, height);
        }
    }

    fn update_lua_sprite_animations(&mut self, elapsed: f32) {
        let mut finished = Vec::new();
        for sprite in &mut self.luaSprites {
            if sprite.update(elapsed) {
                if let Some(animation) = sprite.current_animation_name() {
                    finished.push((sprite.tag.clone(), animation.to_string()));
                }
            }
        }
        if finished.is_empty() {
            return;
        }
        self.update_script_globals(self.scriptLastStep);
        for (tag, animation) in finished {
            self.dispatch_script_callback(
                "onAnimationFinished",
                &[ScriptValue::String(tag), ScriptValue::String(animation)],
            );
        }
    }

    fn draw_lua_world_sprites(&self, in_front: bool) {
        for sprite in &self.luaSprites {
            let camera = sprite.camera.eq_ignore_ascii_case("game")
                || sprite.camera.eq_ignore_ascii_case("camGame");
            let in_custom_substate = self.luaCustomSubstate.as_ref().is_some_and(|substate| {
                substate.display_order.iter().any(|tag| tag == &sprite.tag)
            });
            if camera && sprite.in_front == in_front && !in_custom_substate {
                let material = self.sprite_shader_material(&sprite.tag, sprite.frame_size());
                sprite.draw(Some(&self.camera), material.as_ref());
            }
        }
    }

    fn draw_lua_hud_ordered(&self, tags: &[String]) {
        for tag in tags {
            if let Some(sprite) = self.luaSprites.iter().find(|sprite| sprite.tag == *tag) {
                let material = self.sprite_shader_material(&sprite.tag, sprite.frame_size());
                sprite.draw(None, material.as_ref());
            } else if let Some(text) = self.luaTexts.iter().find(|text| text.tag == *tag) {
                text.draw(self.selectedFont());
            }
        }
    }

    fn draw_lua_hud_sprites(&self, in_front: bool) {
        for sprite in &self.luaSprites {
            let camera = sprite.camera.eq_ignore_ascii_case("hud")
                || sprite.camera.eq_ignore_ascii_case("camHUD")
                || sprite.camera.eq_ignore_ascii_case("other")
                || sprite.camera.eq_ignore_ascii_case("camOther");
            let in_custom_substate = self.luaCustomSubstate.as_ref().is_some_and(|substate| {
                substate.display_order.iter().any(|tag| tag == &sprite.tag)
            });
            let ordered = self
                .luaHudAfterHealthBar
                .iter()
                .any(|tag| tag == &sprite.tag)
                || self.luaHudBeforeNotes.iter().any(|tag| tag == &sprite.tag);
            if camera && sprite.in_front == in_front && !in_custom_substate && !ordered {
                let material = self.sprite_shader_material(&sprite.tag, sprite.frame_size());
                sprite.draw(None, material.as_ref());
            }
        }
    }

    fn script_property_snapshot(&self, current_step: i64) -> HashMap<String, ScriptValue> {
        let mut properties = HashMap::new();
        for (name, value) in self.script_globals(current_step) {
            properties.insert(name, value);
        }

        for (name, value) in [
            ("songScore", ScriptValue::Integer(self.songScore as i64)),
            ("songHits", ScriptValue::Integer(self.songHits as i64)),
            ("songMisses", ScriptValue::Integer(self.songMisses as i64)),
            (
                "sicks",
                ScriptValue::Integer(
                    self.ratingsData.first().map_or(0, |rating| rating.hits) as i64
                ),
            ),
            (
                "goods",
                ScriptValue::Integer(self.ratingsData.get(1).map_or(0, |rating| rating.hits) as i64),
            ),
            (
                "bads",
                ScriptValue::Integer(self.ratingsData.get(2).map_or(0, |rating| rating.hits) as i64),
            ),
            (
                "shits",
                ScriptValue::Integer(self.ratingsData.get(3).map_or(0, |rating| rating.hits) as i64),
            ),
            (
                "notes.length",
                ScriptValue::Integer(self.notes.len() as i64),
            ),
            (
                "unspawnNotes.length",
                ScriptValue::Integer(self.notes.len() as i64),
            ),
            (
                "strumLineNotes.length",
                ScriptValue::Integer(self.strumLineNotes.len() as i64),
            ),
            (
                "ratingPercent",
                ScriptValue::Number(self.ratingPercent as f64),
            ),
            ("ratingName", ScriptValue::String(self.ratingName.clone())),
            ("ratingFC", ScriptValue::String(self.ratingFC.clone())),
            ("combo", ScriptValue::Integer(self.combo as i64)),
            ("maxCombo", ScriptValue::Integer(self.maxCombo as i64)),
            ("songLength", ScriptValue::Number(self.songLength as f64)),
            ("songName", ScriptValue::String(self.songName.clone())),
            (
                "difficultyName",
                ScriptValue::String(self.difficultyName.clone()),
            ),
            (
                "difficultyNameTranslation",
                ScriptValue::String(self.difficultyName.clone()),
            ),
            (
                "difficultyPath",
                ScriptValue::String(psych_difficulty_path(&self.difficultyName)),
            ),
            ("sawbladesMode", ScriptValue::Boolean(self.sawbladesMode)),
            ("pendulumMode", ScriptValue::Boolean(self.pendulumMode)),
            ("isStoryMode", ScriptValue::Boolean(self.isStoryMode)),
            ("chartingMode", ScriptValue::Boolean(self.chartingMode)),
            ("songSpeed", ScriptValue::Number(self.songSpeed as f64)),
            (
                "luaMusicVolume",
                ScriptValue::Number(self.luaMusicVolume as f64),
            ),
            (
                "ratingsAlpha",
                ScriptValue::Number(if self.showRating { 1.0 } else { 0.0 }),
            ),
            (
                "healthBarAlpha",
                ScriptValue::Number(self.ClientPrefs.data.healthBarAlpha as f64),
            ),
            (
                "noReset",
                ScriptValue::Boolean(self.ClientPrefs.data.noReset),
            ),
            (
                "antialiasing",
                ScriptValue::Boolean(self.ClientPrefs.data.antialiasing),
            ),
            (
                "globalAntialiasing",
                ScriptValue::Boolean(self.ClientPrefs.data.antialiasing),
            ),
            (
                "comboOffset0",
                ScriptValue::Integer(self.ClientPrefs.data.comboOffset[0] as i64),
            ),
            (
                "comboOffset1",
                ScriptValue::Integer(self.ClientPrefs.data.comboOffset[1] as i64),
            ),
            ("chartSpeed", ScriptValue::Number(self.chartSpeed as f64)),
            ("healthGain", ScriptValue::Number(self.healthGain as f64)),
            ("healthLoss", ScriptValue::Number(self.healthLoss as f64)),
            ("practiceMode", ScriptValue::Boolean(self.practiceMode)),
            (
                "instakillOnMiss",
                ScriptValue::Boolean(self.instakillOnMiss),
            ),
            ("cpuControlled", ScriptValue::Boolean(self.cpuControlled)),
            (
                "defaultCamZoom",
                ScriptValue::Number(self.camera.defaultZoom as f64),
            ),
            (
                "defaultCamGameZoom",
                ScriptValue::Number(self.camera.defaultZoom as f64),
            ),
            (
                "defaultCamHUDZoom",
                ScriptValue::Number(self.camera.defaultHudZoom as f64),
            ),
            ("camGame.zoom", ScriptValue::Number(self.camera.zoom as f64)),
            (
                "camGame.x",
                ScriptValue::Number(self.camera.scriptGameOffset.x as f64),
            ),
            (
                "camGame.y",
                ScriptValue::Number(self.camera.scriptGameOffset.y as f64),
            ),
            (
                "camGame.angle",
                ScriptValue::Number(self.camera.gameAngle as f64),
            ),
            (
                "camGame.alpha",
                ScriptValue::Number(self.camera.gameAlpha as f64),
            ),
            ("camera.zoom", ScriptValue::Number(self.camera.zoom as f64)),
            (
                "camHUD.zoom",
                ScriptValue::Number(self.camera.hudZoom as f64),
            ),
            (
                "camHUD.x",
                ScriptValue::Number(self.camera.scriptHudOffset.x as f64),
            ),
            (
                "camHUD.y",
                ScriptValue::Number(self.camera.scriptHudOffset.y as f64),
            ),
            (
                "camHUD.angle",
                ScriptValue::Number(self.camera.hudAngle as f64),
            ),
            (
                "camHUD.alpha",
                ScriptValue::Number(self.camera.hudAlpha as f64),
            ),
            (
                "camGame.scroll.x",
                ScriptValue::Number(self.camera.scroll.x as f64),
            ),
            (
                "camGame.scroll.y",
                ScriptValue::Number(self.camera.scroll.y as f64),
            ),
            (
                "camFollow.x",
                ScriptValue::Number(self.camera.followTarget.x as f64),
            ),
            (
                "camFollow.y",
                ScriptValue::Number(self.camera.followTarget.y as f64),
            ),
        ] {
            properties.insert(name.to_string(), value);
        }

        // Psych's cameras expose the game's fixed canvas size. The engine
        // draws a single 1280x720 canvas, so all three cameras report it.
        for camera in ["camGame", "camHUD", "camOther"] {
            properties.insert(
                format!("{camera}.width"),
                ScriptValue::Number(CANVAS_WIDTH as f64),
            );
            properties.insert(
                format!("{camera}.height"),
                ScriptValue::Number(CANVAS_HEIGHT as f64),
            );
        }

        add_bar_script_properties(&mut properties, "healthBar", &self.healthBar);
        add_bar_background_script_properties(&mut properties, "healthBarBG", &self.healthBar);
        add_bar_script_properties(&mut properties, "timeBar", &self.timeBar);
        add_bar_background_script_properties(&mut properties, "timeBarBG", &self.timeBar);
        for (tag, text) in [("timeTxt", &self.timeTxt), ("scoreTxt", &self.scoreTxt)] {
            for (property, value) in [
                ("x", ScriptValue::Number(text.x as f64)),
                ("y", ScriptValue::Number(text.y as f64)),
                ("alpha", ScriptValue::Number(text.alpha as f64)),
                ("scale", ScriptValue::Number(text.scale as f64)),
                ("width", ScriptValue::Number(text.width as f64)),
                ("height", ScriptValue::Number(text.height() as f64)),
                ("size", ScriptValue::Integer(text.size as i64)),
                ("visible", ScriptValue::Boolean(text.visible)),
                ("text", ScriptValue::String(text.text.clone())),
            ] {
                properties.insert(format!("{tag}.{property}"), value);
            }
        }
        for (tag, icon) in [
            ("iconP1", &self.iconP1),
            ("iconP2", &self.iconP2),
            ("iconP3", &self.iconP3),
            ("iconP4", &self.iconP4),
        ] {
            for (property, value) in [
                ("x", ScriptValue::Number(icon.x as f64)),
                ("y", ScriptValue::Number(icon.y as f64)),
                ("alpha", ScriptValue::Number(icon.alpha as f64)),
                ("scale", ScriptValue::Number(icon.scale as f64)),
                ("rotation", ScriptValue::Number(icon.rotation as f64)),
                ("angle", ScriptValue::Number(icon.rotation as f64)),
                ("visible", ScriptValue::Boolean(icon.visible)),
                ("flipX", ScriptValue::Boolean(icon.flip_x)),
                (
                    "width",
                    ScriptValue::Number((icon.frameWidth * icon.scale.abs()) as f64),
                ),
                (
                    "height",
                    ScriptValue::Number((icon.frameHeight * icon.scale.abs()) as f64),
                ),
                ("frameWidth", ScriptValue::Number(icon.frameWidth as f64)),
                ("frameHeight", ScriptValue::Number(icon.frameHeight as f64)),
            ] {
                properties.insert(format!("{tag}.{property}"), value);
            }
        }
        add_character_script_properties(
            &mut properties,
            "boyfriend",
            self.boyfriendCharacter.as_ref(),
        );
        add_character_script_properties(&mut properties, "dad", self.opponentCharacter.as_ref());
        add_character_script_properties(&mut properties, "gf", self.girlfriendCharacter.as_ref());

        if let Some(stage) = &self.stageWorld {
            properties.insert(
                "curStage".to_string(),
                ScriptValue::String(stage.stage_name.clone()),
            );
        }
        properties.insert(
            "stage.visible".to_string(),
            ScriptValue::Boolean(self.stageVisible),
        );
        properties.insert(
            "bg.visible".to_string(),
            ScriptValue::Boolean(self.stageVisible),
        );

        for text in &self.luaTexts {
            for property in ["x", "y", "alpha", "size", "width", "height"] {
                if let Some(value) = text.get_property(property) {
                    properties.insert(
                        format!("{}.{}", text.tag, property),
                        ScriptValue::Number(value as f64),
                    );
                }
            }
            properties.insert(
                format!("{}.text", text.tag),
                ScriptValue::String(text.text.clone()),
            );
            properties.insert(
                format!("{}.visible", text.tag),
                ScriptValue::Boolean(text.visible),
            );
        }

        for sprite in &self.luaSprites {
            for property in [
                "x",
                "y",
                "alpha",
                "angle",
                "visible",
                "active",
                "antialiasing",
                "flipX",
                "flipY",
                "color",
                "scale.x",
                "scale.y",
                "offset.x",
                "offset.y",
                "scrollFactor.x",
                "scrollFactor.y",
                "width",
                "height",
                "frameWidth",
                "frameHeight",
            ] {
                properties.insert(
                    format!("{}.{}", sprite.tag, property),
                    sprite.get_property(property),
                );
            }
            properties.insert(
                format!("{}.animation.curAnim.name", sprite.tag),
                sprite
                    .current_animation_name()
                    .map_or(ScriptValue::Nil, |name| {
                        ScriptValue::String(name.to_string())
                    }),
            );
            properties.insert(
                format!("{}.animation.curAnim.finished", sprite.tag),
                ScriptValue::Boolean(sprite.current_animation_finished()),
            );
        }

        properties
    }

    fn script_group_snapshot(&self) -> HashMap<String, LuaPropertyGroup> {
        let notes = self
            .notes
            .iter()
            .map(|note| {
                HashMap::from([
                    (
                        "strumTime".to_string(),
                        ScriptValue::Number(note.strumTime as f64),
                    ),
                    (
                        "noteData".to_string(),
                        ScriptValue::Integer(note.noteData as i64),
                    ),
                    (
                        "mustPress".to_string(),
                        ScriptValue::Boolean(note.mustPress),
                    ),
                    (
                        "sustainLength".to_string(),
                        ScriptValue::Number(note.sustainLength as f64),
                    ),
                    (
                        "noteType".to_string(),
                        ScriptValue::String(note.noteType.clone()),
                    ),
                    (
                        "animSuffix".to_string(),
                        ScriptValue::String(note.animSuffix.clone()),
                    ),
                    ("gfNote".to_string(), ScriptValue::Boolean(note.gfNote)),
                    (
                        "noAnimation".to_string(),
                        ScriptValue::Boolean(note.noAnimation),
                    ),
                    (
                        "noMissAnimation".to_string(),
                        ScriptValue::Boolean(note.noMissAnimation),
                    ),
                    (
                        "hitCausesMiss".to_string(),
                        ScriptValue::Boolean(note.hitCausesMiss),
                    ),
                    (
                        "ignoreNote".to_string(),
                        ScriptValue::Boolean(note.ignoreNote),
                    ),
                    (
                        "lowPriority".to_string(),
                        ScriptValue::Boolean(note.lowPriority),
                    ),
                    (
                        "hitHealth".to_string(),
                        ScriptValue::Number(note.hitHealth as f64),
                    ),
                    (
                        "missHealth".to_string(),
                        ScriptValue::Number(note.missHealth as f64),
                    ),
                    (
                        "sustainMissHealth".to_string(),
                        ScriptValue::Number(note.sustainMissHealth as f64),
                    ),
                    (
                        "noteSplashDisabled".to_string(),
                        ScriptValue::Boolean(note.noteSplashDisabled),
                    ),
                    (
                        "isSustainNote".to_string(),
                        ScriptValue::Boolean(note.isSustainNote),
                    ),
                    ("canBeHit".to_string(), ScriptValue::Boolean(note.canBeHit)),
                    ("tooLate".to_string(), ScriptValue::Boolean(note.tooLate)),
                    (
                        "wasGoodHit".to_string(),
                        ScriptValue::Boolean(note.wasGoodHit),
                    ),
                    ("missed".to_string(), ScriptValue::Boolean(note.missed)),
                    ("holding".to_string(), ScriptValue::Boolean(note.holding)),
                    (
                        "sustainBroken".to_string(),
                        ScriptValue::Boolean(note.sustainBroken),
                    ),
                    ("x".to_string(), ScriptValue::Number(note.x as f64)),
                    ("y".to_string(), ScriptValue::Number(note.y as f64)),
                    ("alpha".to_string(), ScriptValue::Number(note.alpha as f64)),
                    (
                        "multAlpha".to_string(),
                        ScriptValue::Number(note.multAlpha as f64),
                    ),
                    ("scale".to_string(), ScriptValue::Number(note.scale as f64)),
                    (
                        "scale.x".to_string(),
                        ScriptValue::Number(note.scale_x as f64),
                    ),
                    (
                        "scale.y".to_string(),
                        ScriptValue::Number(note.scale_y as f64),
                    ),
                ])
            })
            .collect::<LuaPropertyGroup>();

        let strums = self
            .strumLineNotes
            .iter()
            .map(script_strum_group_entry)
            .collect::<LuaPropertyGroup>();
        let player_strums = script_strum_side_group(&self.strumLineNotes, 1);
        let opponent_strums = script_strum_side_group(&self.strumLineNotes, 0);

        HashMap::from([
            ("notes".to_string(), notes),
            ("strumLineNotes".to_string(), strums),
            ("playerStrums".to_string(), player_strums),
            ("opponentStrums".to_string(), opponent_strums),
        ])
    }

    fn script_group_snapshot_updates(
        &self,
        requested: &HashMap<String, Vec<usize>>,
    ) -> HashMap<String, Vec<(usize, HashMap<String, ScriptValue>)>> {
        let mut note_indices = HashSet::new();
        if let Some(indices) = requested.get("notes") {
            note_indices.extend(indices.iter().copied());
        }

        // Keep current and on-screen notes live for scripts, but do not rebuild
        // the property maps for thousands of distant chart entries each frame.
        if self.songLoaded {
            let due_end = note_time_prefix_len(
                &self.notes,
                self.songPosition + self.safeZoneOffset,
                self.notesSortedByStrumTime,
            );
            let active_start = active_note_start(
                &self.notes,
                self.notesCanUseTimeCulling,
                self.songPosition,
                self.safeZoneOffset,
                self.maxNoteSustainLength,
                0.0,
                self.notesSortedByStrumTime,
            );
            note_indices.extend(active_start..due_end.min(self.notes.len()));

            let down_scroll = self.ClientPrefs.data.downScroll;
            let strum_y = if down_scroll {
                CANVAS_HEIGHT - 150.0
            } else {
                50.0
            };
            let visible = visible_note_range(
                &self.notes,
                self.notesCanUseTimeCulling,
                self.songPosition,
                self.songSpeed,
                down_scroll,
                strum_y,
                self.camera.hudShakeOffset.y + self.camera.scriptHudOffset.y,
                self.camera.hudZoom,
                self.camera.hudAngle,
                self.maxNoteSustainLength,
            );
            note_indices.extend(visible);
        }

        let mut note_entries = note_indices
            .into_iter()
            .filter_map(|index| {
                self.notes
                    .get(index)
                    .map(|note| (index, script_note_group_entry(note)))
            })
            .collect::<Vec<_>>();
        note_entries.sort_unstable_by_key(|(index, _)| *index);

        // The receptor group is tiny (normally eight entries), so refreshing
        // all of it is inexpensive and keeps per-frame Lua reads current.
        let strum_entries = self
            .strumLineNotes
            .iter()
            .enumerate()
            .map(|(index, strum)| (index, script_strum_group_entry(strum)))
            .collect::<Vec<_>>();
        let player_strum_entries = script_strum_side_group(&self.strumLineNotes, 1)
            .into_iter()
            .enumerate()
            .collect::<Vec<_>>();
        let opponent_strum_entries = script_strum_side_group(&self.strumLineNotes, 0)
            .into_iter()
            .enumerate()
            .collect::<Vec<_>>();

        HashMap::from([
            ("notes".to_string(), note_entries),
            ("strumLineNotes".to_string(), strum_entries),
            ("playerStrums".to_string(), player_strum_entries),
            ("opponentStrums".to_string(), opponent_strum_entries),
        ])
    }

    fn apply_script_property_write(&mut self, write: LuaPropertyWrite) {
        let LuaPropertyWrite { path, value } = write;
        if let Some((group, index, property)) = parse_group_property_path(&path) {
            match group {
                "notes" => {
                    if let Some(note) = self.notes.get_mut(index) {
                        let changed = set_note_script_property(
                            note,
                            property,
                            &value,
                            self.onlineMultiplayer,
                        );
                        if changed && property == "strumTime" {
                            self.notesSortedByStrumTime = false;
                            self.notesCanUseTimeCulling = false;
                        } else if changed && matches!(property, "y" | "sustainLength") {
                            self.notesCanUseTimeCulling = false;
                        }
                    }
                }
                "strumLineNotes" => {
                    if let Some(strum) = self.strumLineNotes.get_mut(index) {
                        set_strum_script_property(strum, property, &value, self.onlineMultiplayer);
                    }
                }
                "playerStrums" | "opponentStrums" => {
                    let split = self.strumLineNotes.len() / 2;
                    let base = if group.eq_ignore_ascii_case("playerStrums") {
                        split
                    } else {
                        0
                    };
                    if let Some(strum) = self.strumLineNotes.get_mut(base + index) {
                        set_strum_script_property(strum, property, &value, self.onlineMultiplayer);
                    }
                }
                _ => {}
            }
            return;
        }
        match path.as_str() {
            "inCutscene" => {
                if let Some(value) = script_boolean(&value) {
                    self.inCutscene = value;
                }
            }
            "camHUD.visible" => {
                if let Some(value) = script_boolean(&value) {
                    self.camera.hudAlpha = if value { 1.0 } else { 0.0 };
                }
            }
            "camGame.visible" => {
                if let Some(value) = script_boolean(&value) {
                    self.camera.gameAlpha = if value { 1.0 } else { 0.0 };
                }
            }
            "bg.visible" | "stage.visible" => {
                if let Some(value) = script_boolean(&value) {
                    self.stageVisible = value;
                }
            }
            "health" => {
                if let Some(value) = script_number(&value) {
                    self.health = value;
                }
            }
            "luaMusicVolume" => {
                if let Some(value) = script_number(&value) {
                    self.luaMusicVolume = value.clamp(0.0, 1.0);
                    // FlxG.sound.music is the active music channel in Psych.
                    // During the song this is the instrumental; FallenOS later
                    // replaces it with playMusic() for its game-over soundtrack.
                    for sound in [
                        self.instrumental.as_ref(),
                        self.vocals.as_ref(),
                        self.opponentVocals.as_ref(),
                        self.luaMusic.as_ref(),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        set_sound_volume(sound, self.luaMusicVolume);
                    }
                }
            }
            "ratingsAlpha" => {
                if let Some(value) = script_number(&value) {
                    self.showRating = value > 0.0;
                }
            }
            "healthBarAlpha" => {
                if let Some(value) = script_number(&value) {
                    self.ClientPrefs.data.healthBarAlpha = value.clamp(0.0, 1.0);
                    self.healthBar.bg_alpha = self.ClientPrefs.data.healthBarAlpha;
                }
            }
            "noReset" => {
                if let Some(value) = script_boolean(&value) {
                    self.ClientPrefs.data.noReset = value;
                }
            }
            "antialiasing" | "globalAntialiasing" => {
                if let Some(value) = script_boolean(&value) {
                    self.ClientPrefs.data.antialiasing = value;
                }
            }
            "comboOffset0" => {
                if let Some(value) = script_number(&value) {
                    self.ClientPrefs.data.comboOffset[0] = value as i32;
                }
            }
            "comboOffset1" => {
                if let Some(value) = script_number(&value) {
                    self.ClientPrefs.data.comboOffset[1] = value as i32;
                }
            }
            "score" | "songScore" => {
                if let Some(value) = script_number(&value) {
                    self.songScore = value as i32;
                    self.RecalculateRating(true);
                }
            }
            "misses" | "songMisses" => {
                if let Some(value) = script_number(&value) {
                    self.songMisses = value.max(0.0) as i32;
                    self.RecalculateRating(true);
                }
            }
            "songHits" => {
                if let Some(value) = script_number(&value) {
                    self.songHits = value.max(0.0) as i32;
                    self.RecalculateRating(true);
                }
            }
            "ratingPercent" => {
                if let Some(value) = script_number(&value) {
                    self.ratingPercent = value.clamp(0.0, 1.0);
                    self.updateScoreText();
                }
            }
            "ratingName" => {
                if let ScriptValue::String(value) = &value {
                    self.ratingName = value.clone();
                    self.updateScoreText();
                }
            }
            "ratingFC" => {
                if let ScriptValue::String(value) = &value {
                    self.ratingFC = value.clone();
                    self.updateScoreText();
                }
            }
            "__updateScoreText" => self.updateScoreText(),
            "combo" => {
                if let Some(value) = script_number(&value) {
                    self.combo = value.max(0.0) as i32;
                }
            }
            "maxCombo" => {
                if let Some(value) = script_number(&value) {
                    self.maxCombo = value.max(0.0) as i32;
                }
            }
            "songSpeed" => {
                if let Some(value) = script_number(&value) {
                    self.songSpeed = value.max(0.05);
                }
            }
            "playbackRate" => {
                if let Some(value) = script_number(&value) {
                    self.playbackRate = value.max(0.05);
                }
            }
            "healthLoss" => {
                if let Some(value) = script_number(&value) {
                    self.healthLoss = value.max(0.0);
                }
            }
            "practiceMode" => {
                if let Some(value) = script_boolean(&value) {
                    self.practiceMode = value;
                }
            }
            "instakillOnMiss" => {
                if let Some(value) = script_boolean(&value) {
                    self.instakillOnMiss = value;
                }
            }
            "camGame.zoom" | "camera.zoom" | "camGame.x" | "camGame.y" | "camGame.angle"
            | "camGame.alpha" | "camHUD.zoom" | "camHUD.x" | "camHUD.y" | "camHUD.angle"
            | "camHUD.alpha" => {
                if let (Some((target, property)), Some(value)) =
                    (path.split_once('.'), script_number(&value))
                {
                    self.set_lua_camera_numeric_property(target, property, value);
                }
            }
            "defaultCamGameZoom" | "defaultCamZoom" => {
                if let Some(value) = script_number(&value) {
                    self.camera.defaultZoom = value.max(0.01);
                }
            }
            "defaultCamHUDZoom" => {
                if let Some(value) = script_number(&value) {
                    self.camera.defaultHudZoom = value.max(0.01);
                }
            }
            "camGame.scroll.x" => {
                if let Some(value) = script_number(&value) {
                    self.camera.scroll.x = value;
                }
            }
            "camGame.scroll.y" => {
                if let Some(value) = script_number(&value) {
                    self.camera.scroll.y = value;
                }
            }
            "camFollow.x" => {
                if let Some(value) = script_number(&value) {
                    self.camera.followTarget.x = value;
                    self.camera.forcedPosition = true;
                }
            }
            "camFollow.y" => {
                if let Some(value) = script_number(&value) {
                    self.camera.followTarget.y = value;
                    self.camera.forcedPosition = true;
                }
            }
            "boyfriendGroup.x" => {
                if let Some(value) = script_number(&value) {
                    set_character_group_script_property(
                        self.boyfriendCharacter.as_mut(),
                        "x",
                        value,
                    );
                }
            }
            "boyfriendGroup.y" => {
                if let Some(value) = script_number(&value) {
                    set_character_group_script_property(
                        self.boyfriendCharacter.as_mut(),
                        "y",
                        value,
                    );
                }
            }
            "dadGroup.x" => {
                if let Some(value) = script_number(&value) {
                    set_character_group_script_property(
                        self.opponentCharacter.as_mut(),
                        "x",
                        value,
                    );
                }
            }
            "dadGroup.y" => {
                if let Some(value) = script_number(&value) {
                    set_character_group_script_property(
                        self.opponentCharacter.as_mut(),
                        "y",
                        value,
                    );
                }
            }
            "gfGroup.x" => {
                if let Some(value) = script_number(&value) {
                    set_character_group_script_property(
                        self.girlfriendCharacter.as_mut(),
                        "x",
                        value,
                    );
                }
            }
            "gfGroup.y" => {
                if let Some(value) = script_number(&value) {
                    set_character_group_script_property(
                        self.girlfriendCharacter.as_mut(),
                        "y",
                        value,
                    );
                }
            }
            "healthBar.x" => {
                if let Some(value) = script_number(&value) {
                    self.set_lua_hud_numeric_property("healthBar", "x", value);
                }
            }
            "healthBar.y" => {
                if let Some(value) = script_number(&value) {
                    self.set_lua_hud_numeric_property("healthBar", "y", value);
                }
            }
            "healthBar.alpha" => {
                if let Some(value) = script_number(&value) {
                    self.healthBar.alpha = value.clamp(0.0, 1.0);
                }
            }
            "healthBar.percent" => {
                if let Some(value) = script_number(&value) {
                    self.healthBar.setPercent(value);
                }
            }
            "healthBar.visible" => {
                if let Some(value) = script_boolean(&value) {
                    self.healthBar.visible = value;
                }
            }
            "timeBar.x" => {
                if let Some(value) = script_number(&value) {
                    self.set_lua_hud_numeric_property("timeBar", "x", value);
                }
            }
            "timeBar.y" => {
                if let Some(value) = script_number(&value) {
                    self.set_lua_hud_numeric_property("timeBar", "y", value);
                }
            }
            "timeTxt.x" | "timeTxt.y" | "timeTxt.alpha" | "timeTxt.scale" => {
                if let (Some((target, property)), Some(value)) =
                    (path.split_once('.'), script_number(&value))
                {
                    self.set_lua_hud_numeric_property(target, property, value);
                }
            }
            "timeTxt.text" => {
                if let ScriptValue::String(value) = value {
                    self.timeTxt.text = value;
                }
            }
            "timeTxt.visible" => {
                if let Some(value) = script_boolean(&value) {
                    self.timeTxt.visible = value;
                }
            }
            "timeBar.alpha" => {
                if let Some(value) = script_number(&value) {
                    self.timeBar.alpha = value.clamp(0.0, 1.0);
                }
            }
            "timeBar.percent" => {
                if let Some(value) = script_number(&value) {
                    self.timeBar.setPercent(value);
                }
            }
            "timeBar.visible" => {
                if let Some(value) = script_boolean(&value) {
                    self.timeBar.visible = value;
                }
            }
            "scoreTxt.text" => {
                if let ScriptValue::String(value) = value {
                    self.scoreTxt.text = value;
                }
            }
            "scoreTxt.x" => {
                if let Some(value) = script_number(&value) {
                    self.set_lua_hud_numeric_property("scoreTxt", "x", value);
                }
            }
            "scoreTxt.y" => {
                if let Some(value) = script_number(&value) {
                    self.set_lua_hud_numeric_property("scoreTxt", "y", value);
                }
            }
            "scoreTxt.scale" => {
                if let Some(value) = script_number(&value) {
                    self.set_lua_hud_numeric_property("scoreTxt", "scale", value);
                }
            }
            "scoreTxt.alpha" => {
                if let Some(value) = script_number(&value) {
                    self.scoreTxt.alpha = value.clamp(0.0, 1.0);
                }
            }
            "scoreTxt.visible" => {
                if let Some(value) = script_boolean(&value) {
                    self.scoreTxt.visible = value;
                }
            }
            _ => {
                if let Some((target, property)) = path.split_once('.') {
                    if let Some(sprite) = self
                        .luaSprites
                        .iter_mut()
                        .find(|sprite| sprite.tag == target)
                    {
                        sprite.set_property(property, &value);
                    } else if let Some(text) =
                        self.luaTexts.iter_mut().find(|text| text.tag == target)
                    {
                        if let Some(number) = script_number(&value) {
                            text.set_property(property, number);
                        } else if property == "visible"
                            && let Some(visible) = script_boolean(&value)
                        {
                            text.visible = visible;
                        }
                    } else {
                        match target {
                            "boyfriend" => {
                                set_character_script_property(
                                    self.boyfriendCharacter.as_mut(),
                                    property,
                                    &value,
                                );
                            }
                            "dad" | "opponent" => {
                                set_character_script_property(
                                    self.opponentCharacter.as_mut(),
                                    property,
                                    &value,
                                );
                            }
                            "gf" | "girlfriend" => {
                                set_character_script_property(
                                    self.girlfriendCharacter.as_mut(),
                                    property,
                                    &value,
                                );
                            }
                            "healthBar" => {
                                set_bar_script_property(&mut self.healthBar, property, &value);
                            }
                            "timeBar" => {
                                set_bar_script_property(&mut self.timeBar, property, &value);
                            }
                            "healthBarBG" => {
                                set_bar_background_script_property(
                                    &mut self.healthBar,
                                    property,
                                    &value,
                                );
                            }
                            "timeBarBG" => {
                                set_bar_background_script_property(
                                    &mut self.timeBar,
                                    property,
                                    &value,
                                );
                            }
                            "iconP1" => self.set_lua_health_icon_property(1, property, &value),
                            "iconP2" => self.set_lua_health_icon_property(2, property, &value),
                            "iconP3" => self.set_lua_health_icon_property(3, property, &value),
                            "iconP4" => self.set_lua_health_icon_property(4, property, &value),
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    fn apply_lua_event_commands(&mut self) {
        for command in self.scriptEventApi.take_commands() {
            if self.pendingLuaEvents.len() >= 256 {
                break;
            }
            self.pendingLuaEvents.push(ChartEvent {
                strumTime: self.songPosition,
                name: command.name,
                value1: command.value1,
                value2: command.value2,
            });
        }
    }

    async fn process_pending_lua_events(&mut self) {
        self.apply_lua_event_commands();
        let mut processed = 0usize;
        while processed < 128 && !self.pendingLuaEvents.is_empty() {
            let event = self.pendingLuaEvents.remove(0);
            self.handle_camera_event(&event).await;
            self.apply_lua_event_commands();
            processed += 1;
        }
    }

    fn apply_script_property_writes(&mut self) {
        for write in self.scriptBridge.take_writes() {
            self.apply_script_property_write(write);
        }
        self.apply_lua_method_calls();
    }

    fn apply_lua_method_calls(&mut self) {
        for call in self.scriptBridge.take_method_calls() {
            self.apply_lua_method_call(call);
        }
    }

    /// Maps Psych's reflection `callMethod` onto the engine objects that have
    /// real behavior here. Unsupported methods stay a no-op, matching a
    /// `Reflect.callMethod` that resolves to null.
    fn apply_lua_method_call(&mut self, call: LuaMethodCall) {
        let target = call.target.trim();
        let target_lower = target.to_ascii_lowercase();
        let method = call.method.trim().to_ascii_lowercase();

        if let Some(sprite) = self
            .luaSprites
            .iter_mut()
            .find(|sprite| sprite.tag.eq_ignore_ascii_case(target))
        {
            if method == "playanim" || method == "play_animation" {
                let Some(name) = call.args.first().and_then(script_string) else {
                    return;
                };
                let force = call.args.get(1).and_then(script_boolean).unwrap_or(false);
                let reverse = call.args.get(2).and_then(script_boolean).unwrap_or(false);
                let start_frame = call
                    .args
                    .get(3)
                    .and_then(script_number)
                    .unwrap_or(0.0)
                    .max(0.0) as usize;
                sprite.play_animation(&name, force, reverse, start_frame);
            } else if matches!(
                method.as_str(),
                "anim.pause" | "animation.pause" | "pauseanimation"
            ) {
                sprite.set_animate_paused(true);
            } else if matches!(
                method.as_str(),
                "anim.resume" | "animation.resume" | "resumeanimation"
            ) {
                sprite.set_animate_paused(false);
            }
            return;
        }

        match target_lower.as_str() {
            "iconp1" | "iconp2" | "iconp3" | "iconp4" => {
                if method != "changeicon" {
                    return;
                }
                let Some(character) = call.args.first().and_then(script_string) else {
                    return;
                };
                let icon = match target_lower.as_str() {
                    "iconp1" => &mut self.iconP1,
                    "iconp2" => &mut self.iconP2,
                    "iconp3" => &mut self.iconP3,
                    _ => &mut self.iconP4,
                };
                icon.changeIcon(&character);
            }
            "boyfriend" | "bf" | "player" | "dad" | "opponent" | "gf" | "girlfriend" => {
                let character = match target_lower.as_str() {
                    "dad" | "opponent" => "dad",
                    "gf" | "girlfriend" => "gf",
                    _ => "boyfriend",
                };
                match method.as_str() {
                    "playanim" => {
                        let Some(animation) = call.args.first().and_then(script_string) else {
                            return;
                        };
                        let force = call.args.get(1).and_then(script_boolean).unwrap_or(false);
                        self.scriptGameplayApi.push_command(
                            LuaGameplayCommand::CharacterPlayAnim {
                                character: character.to_string(),
                                animation,
                                force,
                            },
                        );
                    }
                    "dance" => {
                        self.scriptGameplayApi
                            .push_command(LuaGameplayCommand::CharacterDance {
                                character: character.to_string(),
                            });
                    }
                    "addoffset" => {
                        let (Some(animation), Some(x)) = (
                            call.args.first().and_then(script_string),
                            call.args.get(1).and_then(script_number),
                        ) else {
                            return;
                        };
                        let y = call.args.get(2).and_then(script_number).unwrap_or(0.0);
                        self.scriptGameplayApi
                            .push_command(LuaGameplayCommand::AddOffset {
                                object: character.to_string(),
                                animation,
                                x,
                                y,
                            });
                    }
                    _ => {}
                }
            }
            "camgame" | "game" | "camera" | "camhud" | "hud" | "camother" => {
                let camera = match target_lower.as_str() {
                    "camhud" | "hud" => "hud",
                    "camother" => "other",
                    _ => "game",
                };
                match method.as_str() {
                    "shake" => {
                        let intensity = call.args.first().and_then(script_number).unwrap_or(0.0);
                        let duration = call.args.get(1).and_then(script_number).unwrap_or(0.0);
                        self.scriptGameplayApi
                            .push_command(LuaGameplayCommand::CameraShake {
                                camera: camera.to_string(),
                                intensity,
                                duration,
                            });
                    }
                    "flash" => {
                        let color = call
                            .args
                            .first()
                            .and_then(script_string)
                            .unwrap_or_else(|| "FFFFFF".to_string());
                        let duration = call.args.get(1).and_then(script_number).unwrap_or(1.0);
                        let forced = call.args.get(2).and_then(script_boolean).unwrap_or(false);
                        self.scriptGameplayApi
                            .push_command(LuaGameplayCommand::CameraFlash {
                                camera: camera.to_string(),
                                color,
                                duration,
                                forced,
                            });
                    }
                    "fade" | "fadeout" | "fadein" => {
                        let color = call
                            .args
                            .first()
                            .and_then(script_string)
                            .unwrap_or_else(|| "000000".to_string());
                        let duration = call.args.get(1).and_then(script_number).unwrap_or(1.0);
                        let forced = call.args.get(2).and_then(script_boolean).unwrap_or(false);
                        self.scriptGameplayApi
                            .push_command(LuaGameplayCommand::CameraFade {
                                camera: camera.to_string(),
                                color,
                                duration,
                                forced,
                                fade_out: method != "fadein",
                            });
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn update_script_globals(&mut self, current_step: i64) {
        self.scriptRustApi.set_song_length(self.songLength);
        let snapshot = self.script_property_snapshot(current_step);
        self.scriptBridge.update_snapshot(snapshot);
        if self.scriptGroupSnapshotNoteCount != Some(self.notes.len()) {
            // One complete snapshot per chart (or note-vector resize). The
            // regular frame path refreshes only live/requested note indices.
            self.scriptBridge
                .update_groups(self.script_group_snapshot());
            self.scriptGroupSnapshotNoteCount = Some(self.notes.len());
        } else {
            let requested = self.scriptBridge.take_requested_group_indices();
            let updates = self.script_group_snapshot_updates(&requested);
            self.scriptBridge.update_group_entries(updates);
        }
        let globals = self.script_globals(current_step);
        for (name, value) in globals {
            for error in self.scriptManager.set_global_on_all(&name, &value) {
                eprintln!("Lua global error: {error}");
            }
        }
    }

    fn dispatch_script_callback(&mut self, callback: &str, arguments: &[ScriptValue]) {
        let _ = self.dispatch_script_callback_with_options(callback, arguments, false);
    }

    fn dispatch_script_callback_with_options(
        &mut self,
        callback: &str,
        arguments: &[ScriptValue],
        ignore_stops: bool,
    ) -> ScriptValue {
        self.scriptInputApi
            .set_keyboard_binds(self.ClientPrefs.data.keyboardBinds.clone());
        let report = self
            .scriptManager
            .call_all(callback, arguments, ignore_stops);
        let return_value = report.return_value;
        for error in report.errors {
            eprintln!("Lua callback error: {error}");
        }
        // call_all retains diagnostics internally too; drain them here so a
        // failing onUpdate callback cannot grow the error buffer every frame.
        let _ = self.scriptManager.take_errors();
        let update_elapsed = if callback == "onUpdate" {
            arguments.first().and_then(|value| match value {
                ScriptValue::Number(value) => Some((*value as f32).max(0.0)),
                _ => None,
            })
        } else {
            None
        };
        self.apply_lua_text_commands();
        self.apply_lua_rust_commands();
        self.apply_lua_shader_commands();
        self.apply_lua_sprite_commands();
        self.apply_lua_video_commands();
        self.apply_lua_scheduler_commands();
        self.apply_script_property_writes();
        self.apply_lua_gameplay_commands();
        self.apply_lua_event_commands();
        self.apply_lua_substate_commands();
        if let Some(elapsed) = update_elapsed {
            self.update_lua_sprite_animations(elapsed);
            self.update_lua_schedulers(elapsed);
            self.camera.update_lua_effects(elapsed);
        }
        return_value
    }

    fn apply_lua_substate_commands(&mut self) {
        let mut processed = 0usize;
        while processed < 128 {
            let commands = self.scriptSubstateApi.take_commands();
            if commands.is_empty() {
                break;
            }
            for command in commands {
                if processed >= 128 {
                    break;
                }
                processed += 1;
                match command {
                    LuaSubstateCommand::Open { name, pause_game } => {
                        if self.luaCustomSubstate.is_some() {
                            continue;
                        }
                        self.luaCustomSubstate = Some(LuaCustomSubstate {
                            name: name.clone(),
                            pause_game,
                            display_order: Vec::new(),
                        });
                        if pause_game {
                            self.paused = true;
                            self.pauseSongAudio();
                            if let Some(video) = self.videoPlayer.as_mut() {
                                video.pause();
                            }
                        }
                        self.dispatch_script_callback(
                            "onCustomSubstateCreate",
                            &[ScriptValue::String(name.clone())],
                        );
                        self.dispatch_script_callback(
                            "onCustomSubstateCreatePost",
                            &[ScriptValue::String(name)],
                        );
                    }
                    LuaSubstateCommand::Close => {
                        if let Some(substate) = self.luaCustomSubstate.take() {
                            self.dispatch_script_callback(
                                "onCustomSubstateDestroy",
                                &[ScriptValue::String(substate.name)],
                            );
                            if substate.pause_game {
                                self.paused = false;
                                self.resumeSongAudio();
                                if let Some(video) = self.videoPlayer.as_mut() {
                                    video.resume();
                                }
                            }
                        }
                    }
                    LuaSubstateCommand::Insert { tag, position } => {
                        let sprite_index =
                            self.luaSprites.iter().position(|sprite| sprite.tag == tag);
                        let text_index = self.luaTexts.iter().position(|text| text.tag == tag);
                        if sprite_index.is_none() && text_index.is_none() {
                            continue;
                        }
                        if let Some(index) = sprite_index {
                            self.luaSprites[index].camera = "other".to_string();
                            self.luaSprites[index].added = true;
                        }
                        if let Some(index) = text_index {
                            self.luaTexts[index].camera = Some("other".to_string());
                            self.luaTexts[index].added = true;
                        }
                        if let Some(substate) = self.luaCustomSubstate.as_mut() {
                            substate.display_order.retain(|existing| existing != &tag);
                            let insert_at = if position < 0 {
                                substate.display_order.len()
                            } else {
                                (position as usize).min(substate.display_order.len())
                            };
                            substate.display_order.insert(insert_at, tag);
                        }
                    }
                    LuaSubstateCommand::RestartSong { skip_transition } => {
                        self.luaSongAction = Some(LuaSongAction::Restart { skip_transition });
                    }
                    LuaSubstateCommand::ExitSong { skip_transition } => {
                        self.luaSongAction = Some(LuaSongAction::Exit { skip_transition });
                    }
                    LuaSubstateCommand::LoadSong { name, difficulty } => {
                        self.luaSongAction = Some(LuaSongAction::LoadSong { name, difficulty });
                    }
                }
            }
        }
    }

    pub fn has_lua_custom_substate(&self) -> bool {
        self.luaCustomSubstate.is_some()
    }

    pub fn lua_custom_substate_pauses_game(&self) -> bool {
        self.luaCustomSubstate
            .as_ref()
            .is_some_and(|substate| substate.pause_game)
    }

    fn advance_lua_sound_fades(&mut self, elapsed: f32) {
        if let Some(mut fade) = self.luaMusicFade {
            fade.elapsed = (fade.elapsed + elapsed.max(0.0)).min(fade.duration);
            let progress = (fade.elapsed / fade.duration.max(0.001)).clamp(0.0, 1.0);
            let volume = fade.start_volume + (fade.target_volume - fade.start_volume) * progress;
            if self.luaMusic.is_some() {
                self.luaMusicVolume = volume;
                if let Some(music) = self.luaMusic.as_ref() {
                    set_sound_volume(music, volume);
                }
            } else {
                self.luaSongVolume = volume;
                self.apply_song_audio_volume();
            }
            if progress >= 1.0 {
                self.luaMusicFade = None;
            } else {
                self.luaMusicFade = Some(fade);
            }
        }

        #[cfg(not(target_arch = "wasm32"))]
        for sound in self.luaTaggedSounds.values_mut() {
            let Some(mut fade) = sound.fade else {
                continue;
            };
            fade.elapsed = (fade.elapsed + elapsed.max(0.0)).min(fade.duration);
            let progress = (fade.elapsed / fade.duration.max(0.001)).clamp(0.0, 1.0);
            sound.volume = fade.start_volume + (fade.target_volume - fade.start_volume) * progress;
            sound.playback.set_volume(sound.volume);
            if progress >= 1.0 {
                sound.fade = None;
            } else {
                sound.fade = Some(fade);
            }
        }
    }

    fn sync_lua_sound_states(&mut self) {
        let volume = self.current_lua_music_volume();
        let mut time_ms = self.songPosition.max(0.0);

        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(playback) = self.luaMusicPlayback.as_ref() {
                time_ms = (playback.position_seconds() * 1000.0) as f32;
            } else if let Some(clock) = self.audioPlaybacks.first() {
                time_ms = (clock.position_seconds() * 1000.0) as f32;
            }

            let mut finished = Vec::new();
            for (tag, sound) in &self.luaTaggedSounds {
                let position_ms = (sound.playback.position_seconds() * 1000.0) as f32;
                self.scriptGameplayApi
                    .set_tagged_sound_time(tag, position_ms);
                self.scriptGameplayApi
                    .set_tagged_sound_volume(tag, sound.volume);
                self.scriptGameplayApi
                    .set_tagged_sound_pitch(tag, sound.pitch);
                let duration_ms = (sound.playback.duration_seconds() * 1000.0) as f32;
                if !sound.looped && duration_ms > 0.0 && position_ms >= duration_ms - 0.5 {
                    finished.push((tag.clone(), sound.original_tag.clone()));
                }
            }
            for (tag, original_tag) in finished {
                self.luaTaggedSounds.remove(&tag);
                self.scriptGameplayApi.remove_tagged_sound_state(&tag);
                self.dispatch_script_callback(
                    "onSoundFinished",
                    &[ScriptValue::String(original_tag)],
                );
            }
        }

        self.scriptGameplayApi.set_music_state(LuaSoundState {
            volume,
            time_ms,
            pitch: self.luaMusicPitch,
        });
    }

    pub async fn update_lua_custom_substate(&mut self, elapsed: f32) {
        self.advance_lua_sound_fades(elapsed);
        if let Some(name) = self
            .luaCustomSubstate
            .as_ref()
            .map(|substate| substate.name.clone())
        {
            self.update_script_globals(self.scriptLastStep);
            let args = [
                ScriptValue::String(name.clone()),
                ScriptValue::Number(elapsed.max(0.0) as f64),
            ];
            self.dispatch_script_callback("onCustomSubstateUpdate", &args);
            self.dispatch_script_callback("onCustomSubstateUpdatePost", &args);
        }
        self.process_pending_lua_sounds().await;
    }

    pub fn draw_lua_custom_substate(&self) {
        let Some(substate) = self.luaCustomSubstate.as_ref() else {
            return;
        };
        for tag in &substate.display_order {
            if let Some(sprite) = self.luaSprites.iter().find(|sprite| sprite.tag == *tag) {
                let material = self.sprite_shader_material(&sprite.tag, sprite.frame_size());
                sprite.draw(None, material.as_ref());
            } else if let Some(text) = self.luaTexts.iter().find(|text| text.tag == *tag) {
                text.draw(self.selectedFont());
            }
        }
        set_canvas_camera();
    }

    pub fn take_lua_song_action(&mut self) -> Option<LuaSongAction> {
        self.luaSongAction.take()
    }

    pub fn dispatch_lua_game_over_callback(&mut self) -> bool {
        if self.luaGameOverCallbackHandled {
            return self.luaGameOverCallbackStopped;
        }
        self.luaGameOverCallbackHandled = true;
        let result = self.dispatch_script_callback_with_options("onGameOver", &[], true);
        self.luaGameOverCallbackStopped = script_function_stop(&result);
        if !self.luaGameOverCallbackStopped {
            // Psych increments deathCounter after onGameOver returns anything
            // other than Function_Stop, before opening the Game Over substate.
            self.deathCounter = self.deathCounter.saturating_add(1);
            self.update_script_globals(-1);
        }
        self.luaGameOverCallbackStopped
    }

    pub fn dispatch_lua_end_song_callback(&mut self) -> bool {
        if self.luaEndSongCallbackHandled {
            return self.luaEndSongCallbackStopped;
        }
        self.luaEndSongCallbackHandled = true;
        let result = self.dispatch_script_callback_with_options("onEndSong", &[], true);
        self.luaEndSongCallbackStopped = script_function_stop(&result);
        self.luaEndSongCallbackStopped
    }

    /// Psych's `startCountdown`: scripts may cancel the stock countdown by
    /// returning `Function_Stop`, usually to run a custom one and call
    /// `startCountdown()` again later.
    fn begin_countdown_sequence(&mut self) {
        if !self.songLoaded {
            return;
        }
        if self.startedCountdown {
            // Psych still dispatches the callback once `startedCountdown` is
            // set, but returns false and starts nothing.
            self.dispatch_script_callback("onStartCountdown", &[]);
            return;
        }

        self.update_script_globals(-1);
        let response = self.dispatch_script_callback_with_options("onStartCountdown", &[], true);
        if script_function_stop(&response) {
            return;
        }

        self.startedCountdown = true;
        self.countdownActive = true;
        self.countdownDelayElapsed = 0.0;
        self.countdownElapsed = 0.0;
        self.countdownLastStep = -1;
        self.songPosition = countdown_start_position_ms(self.crochet, self.playbackRate);
        self.paused = false;

        self.update_script_globals(-1);
        self.dispatch_script_callback("onCountdownStarted", &[]);
        // Psych selects the first camera section before the countdown ticks.
        self.dispatch_on_move_camera();
        // Psych calls onCountdownTick once per countdown beat (0..4). The
        // stock READY/SET/GO graphics line up with ticks 1, 2 and 3.
        self.dispatch_script_callback("onCountdownTick", &[ScriptValue::Integer(0)]);
    }

    fn dispatch_on_move_camera(&mut self) {
        // Psych's moveCameraSection returns without a callback when the chart
        // has no section for the current index.
        let Some(section) = self.cameraSections.get(self.currentCameraSection) else {
            return;
        };
        let target = if section.gfSection {
            "gf"
        } else {
            let must_hit = if self.ClientPrefs.data.opponentplay {
                !section.mustHitSection
            } else {
                section.mustHitSection
            };
            if must_hit { "boyfriend" } else { "dad" }
        };
        self.dispatch_script_callback("onMoveCamera", &[ScriptValue::String(target.to_string())]);
    }

    /// Returns false when a script returned `Function_Stop` from `onPause`.
    pub fn allow_pause_from_script(&mut self) -> bool {
        let response = self.dispatch_script_callback_with_options("onPause", &[], true);
        !script_function_stop(&response)
    }

    pub fn notify_game_resumed(&mut self) {
        self.dispatch_script_callback("onResume", &[]);
    }

    pub fn begin_game_over(&mut self) {
        self.inGameOver = true;
        self.update_script_globals(-1);
        self.dispatch_script_callback("onGameOverStart", &[]);
    }

    pub fn confirm_game_over(&mut self, retry: bool) {
        // Psych keeps `inGameOver` true for the callback; the substate (and
        // its scripts) are destroyed afterwards. Reset it here so a reused
        // PlayState does not leak the Game Over state into later callbacks.
        self.update_script_globals(-1);
        self.dispatch_script_callback("onGameOverConfirm", &[ScriptValue::Boolean(retry)]);
        self.inGameOver = false;
        self.update_script_globals(-1);
    }

    fn apply_lua_script_commands(&mut self) {
        for command in self.scriptScriptApi.take_commands() {
            match command {
                LuaScriptCommand::Add {
                    file,
                    ignore_already_running,
                } => {
                    if ignore_already_running
                        && let Some(name) = self.scriptScriptApi.registry().resolve(&file)
                    {
                        self.scriptManager.remove_script(&name);
                    }
                    let Some(path) = mod_support::resolve_lua_script_path_from_mod(
                        &file,
                        Some(self.luaScriptOwner.as_str()),
                    ) else {
                        eprintln!("addLuaScript: script doesn't exist: {file}");
                        continue;
                    };
                    let globals = self.script_globals(self.scriptLastStep);
                    match self.scriptManager.load_script_with_globals(&path, &globals) {
                        Ok(true) => {
                            eprintln!("Lua script loaded: {}", path.display());
                            self.update_script_globals(self.scriptLastStep);
                        }
                        Ok(false) => {}
                        Err(error) => eprintln!("Lua add error: {error}"),
                    }
                }
                LuaScriptCommand::Remove { file } => {
                    let Some(name) = self.scriptScriptApi.registry().resolve(&file) else {
                        continue;
                    };
                    self.scriptManager.remove_script(&name);
                }
            }
        }
    }

    fn apply_lua_gameplay_commands(&mut self) {
        self.apply_lua_script_commands();
        for command in self.scriptGameplayApi.take_commands() {
            match command {
                LuaGameplayCommand::CharacterPlayAnim {
                    character,
                    animation,
                    force,
                } => {
                    let character = match character.trim().to_ascii_lowercase().as_str() {
                        "dad" | "opponent" => self.opponentCharacter.as_mut(),
                        "gf" | "girlfriend" => self.girlfriendCharacter.as_mut(),
                        _ => self.boyfriendCharacter.as_mut(),
                    };
                    if let Some(character) = character {
                        character.play_animation_with_force(&animation, force);
                    }
                }
                LuaGameplayCommand::CharacterDance { character } => {
                    let character = match character.trim().to_ascii_lowercase().as_str() {
                        "dad" | "opponent" => self.opponentCharacter.as_mut(),
                        "gf" | "girlfriend" => self.girlfriendCharacter.as_mut(),
                        _ => self.boyfriendCharacter.as_mut(),
                    };
                    if let Some(character) = character {
                        character.dance();
                    }
                }
                LuaGameplayCommand::AddOffset {
                    object,
                    animation,
                    x,
                    y,
                } => {
                    let character = match object.trim().to_ascii_lowercase().as_str() {
                        "dad" | "opponent" => self.opponentCharacter.as_mut(),
                        "gf" | "girlfriend" => self.girlfriendCharacter.as_mut(),
                        "bf" | "boyfriend" | "player" => self.boyfriendCharacter.as_mut(),
                        _ => None,
                    };
                    if let Some(character) = character {
                        character.add_offset(&animation, x, y);
                    }
                }
                LuaGameplayCommand::CameraSetTarget { target } => {
                    self.camera.move_to_named_target(&target);
                }
                LuaGameplayCommand::CameraShake {
                    camera,
                    intensity,
                    duration,
                } => {
                    self.camera.shake_named_camera(&camera, intensity, duration);
                }
                LuaGameplayCommand::CameraFlash {
                    camera,
                    color,
                    duration,
                    forced,
                } => {
                    self.camera
                        .flash_named_camera(&camera, &color, duration, forced);
                }
                LuaGameplayCommand::CameraFade {
                    camera,
                    color,
                    duration,
                    forced,
                    fade_out,
                } => {
                    self.camera
                        .fade_named_camera(&camera, &color, duration, forced, fade_out);
                }
                LuaGameplayCommand::PlaySound {
                    sound,
                    volume,
                    tag,
                    looped,
                } => {
                    if self.pendingLuaSounds.len() < 128 {
                        self.pendingLuaSounds.push(LuaPendingSound {
                            sound,
                            volume,
                            tag,
                            looped,
                            fade: None,
                            paused: false,
                        });
                    }
                }
                LuaGameplayCommand::PlayMusic {
                    sound,
                    volume,
                    looped,
                } => {
                    if self.pendingLuaMusic.len() < 16 {
                        self.pendingLuaMusic.push((sound, volume, looped));
                    }
                }
                LuaGameplayCommand::StopSound { tag } => {
                    if tag.is_empty() {
                        self.stop_lua_music();
                        self.stop_song_playbacks();
                    } else {
                        self.pendingLuaSounds.retain(|request| {
                            request
                                .tag
                                .as_deref()
                                .map(|original| psych_sound_tag(original) != tag)
                                .unwrap_or(true)
                        });
                        #[cfg(not(target_arch = "wasm32"))]
                        if let Some(sound) = self.luaTaggedSounds.remove(&tag) {
                            sound.playback.stop();
                        }
                    }
                    self.scriptGameplayApi.remove_tagged_sound_state(&tag);
                }
                LuaGameplayCommand::PauseSound { tag } => {
                    if tag.is_empty() {
                        self.pauseSongAudio();
                    } else {
                        self.set_pending_lua_sound_paused(&tag, true);
                        #[cfg(not(target_arch = "wasm32"))]
                        if let Some(sound) = self.luaTaggedSounds.get_mut(&tag) {
                            if !sound.paused {
                                sound.playback.pause();
                                sound.paused = true;
                            }
                        }
                    }
                }
                LuaGameplayCommand::ResumeSound { tag } => {
                    if tag.is_empty() {
                        self.resumeSongAudio();
                    } else {
                        self.set_pending_lua_sound_paused(&tag, false);
                        #[cfg(not(target_arch = "wasm32"))]
                        if let Some(sound) = self.luaTaggedSounds.get_mut(&tag) {
                            if sound.paused {
                                sound.playback.resume();
                                sound.paused = false;
                            }
                        }
                    }
                }
                LuaGameplayCommand::SoundFadeIn {
                    tag,
                    duration,
                    from_volume,
                    to_volume,
                } => {
                    let from_volume = from_volume.clamp(0.0, 1.0);
                    if tag.is_empty() {
                        self.apply_lua_music_volume(from_volume);
                        if duration <= f32::EPSILON {
                            self.apply_lua_music_volume(to_volume);
                            self.luaMusicFade = None;
                        } else {
                            self.luaMusicFade = Some(LuaMusicFade {
                                elapsed: 0.0,
                                duration: duration.max(0.001),
                                start_volume: from_volume,
                                target_volume: to_volume.clamp(0.0, 1.0),
                            });
                        }
                    } else {
                        let target_volume = to_volume.clamp(0.0, 1.0);
                        #[cfg(not(target_arch = "wasm32"))]
                        if let Some(sound) = self.luaTaggedSounds.get_mut(&tag) {
                            sound.volume = from_volume;
                            sound.playback.set_volume(from_volume);
                            if duration <= f32::EPSILON {
                                sound.volume = target_volume;
                                sound.playback.set_volume(target_volume);
                                sound.fade = None;
                            } else {
                                sound.fade = Some(LuaMusicFade {
                                    elapsed: 0.0,
                                    duration: duration.max(0.001),
                                    start_volume: from_volume,
                                    target_volume,
                                });
                            }
                        }
                        if duration <= f32::EPSILON {
                            self.scriptGameplayApi
                                .set_tagged_sound_volume(&tag, target_volume);
                            self.set_pending_lua_sound_fade(&tag, None);
                        } else {
                            self.scriptGameplayApi
                                .set_tagged_sound_volume(&tag, from_volume);
                            self.set_pending_lua_sound_fade(
                                &tag,
                                Some(LuaMusicFade {
                                    elapsed: 0.0,
                                    duration: duration.max(0.001),
                                    start_volume: from_volume,
                                    target_volume,
                                }),
                            );
                        }
                    }
                }
                LuaGameplayCommand::SoundFadeOut {
                    tag,
                    duration,
                    to_volume,
                } => {
                    if tag.is_empty() {
                        let start_volume = self.current_lua_music_volume();
                        if duration <= f32::EPSILON {
                            self.apply_lua_music_volume(to_volume);
                            self.luaMusicFade = None;
                        } else {
                            self.luaMusicFade = Some(LuaMusicFade {
                                elapsed: 0.0,
                                duration: duration.max(0.001),
                                start_volume,
                                target_volume: to_volume.clamp(0.0, 1.0),
                            });
                        }
                    } else {
                        let target_volume = to_volume.clamp(0.0, 1.0);
                        let start_volume = self
                            .scriptGameplayApi
                            .tagged_sound_state(&tag)
                            .map(|state| state.volume)
                            .unwrap_or(1.0);
                        #[cfg(not(target_arch = "wasm32"))]
                        if let Some(sound) = self.luaTaggedSounds.get_mut(&tag) {
                            if duration <= f32::EPSILON {
                                sound.volume = target_volume;
                                sound.playback.set_volume(target_volume);
                                sound.fade = None;
                            } else {
                                sound.fade = Some(LuaMusicFade {
                                    elapsed: 0.0,
                                    duration: duration.max(0.001),
                                    start_volume: sound.volume,
                                    target_volume,
                                });
                            }
                        }
                        if duration <= f32::EPSILON {
                            self.scriptGameplayApi
                                .set_tagged_sound_volume(&tag, target_volume);
                            self.set_pending_lua_sound_fade(&tag, None);
                        } else {
                            self.set_pending_lua_sound_fade(
                                &tag,
                                Some(LuaMusicFade {
                                    elapsed: 0.0,
                                    duration: duration.max(0.001),
                                    start_volume,
                                    target_volume,
                                }),
                            );
                        }
                    }
                }
                LuaGameplayCommand::SoundFadeCancel { tag } => {
                    if tag.is_empty() {
                        self.luaMusicFade = None;
                    } else {
                        #[cfg(not(target_arch = "wasm32"))]
                        if let Some(sound) = self.luaTaggedSounds.get_mut(&tag) {
                            sound.fade = None;
                        }
                        self.set_pending_lua_sound_fade(&tag, None);
                    }
                }
                LuaGameplayCommand::SetSoundVolume { tag, volume } => {
                    let volume = volume.clamp(0.0, 1.0);
                    if tag.is_empty() {
                        self.apply_lua_music_volume(volume);
                    } else {
                        #[cfg(not(target_arch = "wasm32"))]
                        if let Some(sound) = self.luaTaggedSounds.get_mut(&tag) {
                            sound.volume = volume;
                            sound.playback.set_volume(volume);
                        }
                        self.scriptGameplayApi.set_tagged_sound_volume(&tag, volume);
                    }
                }
                LuaGameplayCommand::SetSoundTime { tag, time_ms } => {
                    if tag.is_empty() {
                        self.seek_lua_music(time_ms);
                    } else {
                        #[cfg(not(target_arch = "wasm32"))]
                        if let Some(sound) = self.luaTaggedSounds.get(&tag) {
                            sound
                                .playback
                                .set_position_seconds((time_ms.max(0.0) / 1000.0) as f64);
                        }
                        self.scriptGameplayApi.set_tagged_sound_time(&tag, time_ms);
                    }
                }
                LuaGameplayCommand::SetSoundPitch {
                    tag,
                    pitch,
                    do_pause: _,
                } => {
                    let pitch = pitch.clamp(0.25, 4.0);
                    if tag.is_empty() {
                        self.apply_lua_music_pitch(pitch);
                    } else {
                        #[cfg(not(target_arch = "wasm32"))]
                        if let Some(sound) = self.luaTaggedSounds.get_mut(&tag) {
                            sound.pitch = pitch;
                            sound.playback.set_rate(pitch);
                        }
                        self.scriptGameplayApi.set_tagged_sound_pitch(&tag, pitch);
                    }
                }
                LuaGameplayCommand::SetHealthBarColors { left, right } => {
                    if let Some(color) = left {
                        self.healthBar.leftBar = argb_color(color);
                    }
                    if let Some(color) = right {
                        self.healthBar.rightBar = argb_color(color);
                    }
                }
                LuaGameplayCommand::SetTimeBarColors { left, right } => {
                    if let Some(color) = left {
                        self.timeBar.leftBar = argb_color(color);
                    }
                    if let Some(color) = right {
                        self.timeBar.rightBar = argb_color(color);
                    }
                }
                LuaGameplayCommand::StartCountdown => {
                    self.begin_countdown_sequence();
                }
                LuaGameplayCommand::EndSong => {
                    if self.songLength > 0.0 {
                        self.songPosition = self.songLength;
                        self.songStarted = false;
                        self.countdownActive = false;
                        self.paused = false;
                    }
                }
                LuaGameplayCommand::PrecacheSound { sound } => {
                    if self.pendingLuaPrecacheSounds.len() < 32 {
                        self.pendingLuaPrecacheSounds.push(sound);
                    }
                }
                LuaGameplayCommand::PrecacheMusic { music } => {
                    if self.pendingLuaPrecacheMusic.len() < 32 {
                        self.pendingLuaPrecacheMusic.push(music);
                    }
                }
                LuaGameplayCommand::PrecacheImage { image } => {
                    if self.pendingLuaPrecacheImages.len() < 32 {
                        self.pendingLuaPrecacheImages.push(image);
                    }
                }
                LuaGameplayCommand::AddCharacterToList { name, role } => {
                    let key = (role, name);
                    if self.preloadedCharacters.len() < 64
                        && self.pendingCharacterPreloads.len() < 64
                        && !self.preloadedCharacters.contains_key(&key)
                        && !self.pendingCharacterPreloads.contains(&key)
                    {
                        self.pendingCharacterPreloads.push(key);
                    }
                }
            }
        }
    }

    fn set_pending_lua_sound_fade(&mut self, tag: &str, fade: Option<LuaMusicFade>) {
        for request in self.pendingLuaSounds.iter_mut().rev() {
            if request
                .tag
                .as_deref()
                .map(|original| psych_sound_tag(original) == tag)
                .unwrap_or(false)
            {
                request.fade = fade;
                break;
            }
        }
    }

    fn set_pending_lua_sound_paused(&mut self, tag: &str, paused: bool) {
        for request in self.pendingLuaSounds.iter_mut().rev() {
            if request
                .tag
                .as_deref()
                .map(|original| psych_sound_tag(original) == tag)
                .unwrap_or(false)
            {
                request.paused = paused;
                break;
            }
        }
    }

    fn current_lua_music_volume(&self) -> f32 {
        if self.luaMusic.is_some() {
            self.luaMusicVolume
        } else {
            self.luaSongVolume
        }
    }

    fn apply_lua_music_volume(&mut self, volume: f32) {
        let volume = volume.clamp(0.0, 1.0);
        if self.luaMusic.is_some() {
            self.luaMusicVolume = volume;
            if let Some(music) = self.luaMusic.as_ref() {
                set_sound_volume(music, volume);
            }
        } else {
            self.luaSongVolume = volume;
            self.apply_song_audio_volume();
        }
    }

    fn apply_lua_music_pitch(&mut self, pitch: f32) {
        self.luaMusicPitch = pitch.clamp(0.25, 4.0);
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(playback) = self.luaMusicPlayback.as_ref() {
                playback.set_rate(self.luaMusicPitch);
            }
            for playback in &self.audioPlaybacks {
                playback.set_rate(self.luaMusicPitch);
            }
        }
    }

    fn seek_lua_music(&mut self, time_ms: f32) {
        let seconds = (time_ms.max(0.0) / 1000.0) as f64;
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(playback) = self.luaMusicPlayback.as_ref() {
                playback.set_position_seconds(seconds);
            } else {
                for playback in &self.audioPlaybacks {
                    playback.set_position_seconds(seconds);
                }
            }
        }
        self.songPosition = time_ms.max(0.0);
    }

    fn stop_lua_music(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(playback) = self.luaMusicPlayback.take() {
                playback.stop();
            }
        }
        if let Some(music) = self.luaMusic.take() {
            stop_sound(&music);
        }
        self.luaMusicFade = None;
    }

    fn stop_song_playbacks(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            for playback in self.audioPlaybacks.drain(..) {
                playback.stop();
            }
        }
        for sound in [
            self.instrumental.as_ref(),
            self.vocals.as_ref(),
            self.opponentVocals.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            stop_sound(sound);
        }
    }

    fn clear_lua_tagged_sounds(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            for (_, sound) in self.luaTaggedSounds.drain() {
                sound.playback.stop();
            }
        }
        self.pendingLuaSounds.clear();
        self.pendingLuaPrecacheSounds.clear();
        self.pendingLuaPrecacheMusic.clear();
        self.pendingLuaPrecacheImages.clear();
    }

    async fn process_pending_lua_sounds(&mut self) {
        let music_requests = std::mem::take(&mut self.pendingLuaMusic);
        for (music_name, volume, looped) in music_requests {
            let Some(asset_name) = lua_audio_asset_name(&music_name, "music") else {
                continue;
            };
            let cache_key = asset_name.to_ascii_lowercase();
            if !self.luaMusicCache.contains_key(&cache_key) {
                let has_extension = Path::new(&asset_name).extension().is_some();
                let candidates = if has_extension {
                    vec![format!("assets/music/{asset_name}")]
                } else {
                    vec![
                        format!("assets/music/{asset_name}.ogg"),
                        format!("assets/music/{asset_name}.mp3"),
                        format!("assets/music/{asset_name}.wav"),
                    ]
                };
                let mut loaded = None;
                for path in candidates {
                    if let Ok(sound) = crate::backend::mod_support::load_sound(&path).await {
                        loaded = Some(sound);
                        break;
                    }
                }
                if let Some(sound) = loaded {
                    self.luaMusicCache.insert(cache_key.clone(), sound);
                }
            }

            let Some(music) = self.luaMusicCache.get(&cache_key).cloned() else {
                self.scriptGameplayApi.remove_tagged_sound_state("");
                eprintln!("Lua playMusic could not load music asset: {asset_name}");
                continue;
            };

            self.stop_lua_music();
            self.luaMusicVolume = volume.clamp(0.0, 1.0);
            self.luaMusicPitch = 1.0;
            self.luaMusicFade = None;
            #[cfg(not(target_arch = "wasm32"))]
            {
                let playback = play_sound_with_handle(
                    &music,
                    PlaySoundParams {
                        looped,
                        volume: self.luaMusicVolume,
                    },
                );
                playback.set_rate(self.luaMusicPitch);
                self.luaMusicPlayback = Some(playback);
            }
            #[cfg(target_arch = "wasm32")]
            play_sound(
                &music,
                PlaySoundParams {
                    looped,
                    volume: self.luaMusicVolume,
                },
            );
            self.luaMusic = Some(music);
            self.scriptGameplayApi.set_music_state(LuaSoundState {
                volume: self.luaMusicVolume,
                time_ms: 0.0,
                pitch: self.luaMusicPitch,
            });
        }

        let requests = std::mem::take(&mut self.pendingLuaSounds);
        for request in requests {
            let Some(asset_name) = lua_audio_asset_name(&request.sound, "sounds") else {
                if let Some(tag) = request.tag.as_deref() {
                    self.scriptGameplayApi
                        .remove_tagged_sound_state(&psych_sound_tag(tag));
                }
                continue;
            };

            let cache_key = asset_name.to_ascii_lowercase();
            if !self.luaSoundCache.contains_key(&cache_key) {
                let has_extension = Path::new(&asset_name).extension().is_some();
                let candidates = if has_extension {
                    vec![format!("assets/sounds/{asset_name}")]
                } else {
                    vec![
                        format!("assets/sounds/{asset_name}.ogg"),
                        format!("assets/sounds/{asset_name}.mp3"),
                        format!("assets/sounds/{asset_name}.wav"),
                    ]
                };

                let mut loaded = None;
                for path in candidates {
                    if let Ok(sound) = crate::backend::mod_support::load_sound(&path).await {
                        loaded = Some(sound);
                        break;
                    }
                }
                if let Some(sound) = loaded {
                    self.luaSoundCache.insert(cache_key.clone(), sound);
                }
            }

            let Some(sound) = self.luaSoundCache.get(&cache_key).cloned() else {
                if let Some(tag) = request.tag.as_deref() {
                    self.scriptGameplayApi
                        .remove_tagged_sound_state(&psych_sound_tag(tag));
                }
                continue;
            };

            match request.tag {
                Some(original_tag) => {
                    let tag = psych_sound_tag(&original_tag);
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        if let Some(previous) = self.luaTaggedSounds.remove(&tag) {
                            previous.playback.stop();
                        }
                        let state = self.scriptGameplayApi.tagged_sound_state(&tag).unwrap_or(
                            LuaSoundState {
                                volume: request.volume.clamp(0.0, 1.0),
                                time_ms: 0.0,
                                pitch: 1.0,
                            },
                        );
                        let playback = play_sound_with_handle(
                            &sound,
                            PlaySoundParams {
                                looped: request.looped,
                                volume: state.volume,
                            },
                        );
                        playback.set_rate(state.pitch);
                        if state.time_ms > 0.0 {
                            playback.set_position_seconds((state.time_ms / 1000.0) as f64);
                        }
                        if request.paused {
                            playback.pause();
                        }
                        self.luaTaggedSounds.insert(
                            tag.clone(),
                            LuaTaggedSound {
                                sound,
                                playback,
                                original_tag,
                                volume: state.volume,
                                pitch: state.pitch,
                                looped: request.looped,
                                paused: request.paused,
                                fade: request.fade,
                            },
                        );
                        self.scriptGameplayApi
                            .set_tagged_sound_volume(&tag, state.volume);
                        self.scriptGameplayApi
                            .set_tagged_sound_pitch(&tag, state.pitch);
                    }
                    #[cfg(target_arch = "wasm32")]
                    {
                        let _ = original_tag;
                        play_sound(
                            &sound,
                            PlaySoundParams {
                                looped: request.looped,
                                volume: request.volume.clamp(0.0, 1.0),
                            },
                        );
                    }
                }
                None => {
                    play_sound(
                        &sound,
                        PlaySoundParams {
                            looped: false,
                            volume: request.volume.clamp(0.0, 1.0),
                        },
                    );
                }
            }
        }

        let precache_sounds = std::mem::take(&mut self.pendingLuaPrecacheSounds);
        for sound_name in precache_sounds {
            let Some(asset_name) = lua_audio_asset_name(&sound_name, "sounds") else {
                continue;
            };
            let cache_key = asset_name.to_ascii_lowercase();
            if self.luaSoundCache.contains_key(&cache_key) {
                continue;
            }
            let has_extension = Path::new(&asset_name).extension().is_some();
            let candidates = if has_extension {
                vec![format!("assets/sounds/{asset_name}")]
            } else {
                vec![
                    format!("assets/sounds/{asset_name}.ogg"),
                    format!("assets/sounds/{asset_name}.mp3"),
                    format!("assets/sounds/{asset_name}.wav"),
                ]
            };
            for path in candidates {
                if let Ok(sound) = crate::backend::mod_support::load_sound(&path).await {
                    self.luaSoundCache.insert(cache_key, sound);
                    break;
                }
            }
        }

        let precache_music = std::mem::take(&mut self.pendingLuaPrecacheMusic);
        for music_name in precache_music {
            let Some(asset_name) = lua_audio_asset_name(&music_name, "music") else {
                continue;
            };
            let cache_key = asset_name.to_ascii_lowercase();
            if self.luaMusicCache.contains_key(&cache_key) {
                continue;
            }
            let has_extension = Path::new(&asset_name).extension().is_some();
            let candidates = if has_extension {
                vec![format!("assets/music/{asset_name}")]
            } else {
                vec![
                    format!("assets/music/{asset_name}.ogg"),
                    format!("assets/music/{asset_name}.mp3"),
                    format!("assets/music/{asset_name}.wav"),
                ]
            };
            for path in candidates {
                if let Ok(sound) = crate::backend::mod_support::load_sound(&path).await {
                    self.luaMusicCache.insert(cache_key, sound);
                    break;
                }
            }
        }

        let precache_images = std::mem::take(&mut self.pendingLuaPrecacheImages);
        for image_name in precache_images {
            let Some(asset_name) = lua_audio_asset_name(&image_name, "images") else {
                continue;
            };
            let has_extension = Path::new(&asset_name).extension().is_some();
            let candidates = if has_extension {
                vec![format!("assets/images/{asset_name}")]
            } else {
                vec![
                    format!("assets/images/{asset_name}.png"),
                    format!("assets/images/{asset_name}.jpg"),
                ]
            };
            for path in candidates {
                if crate::backend::mod_support::load_texture(&path)
                    .await
                    .is_ok()
                {
                    break;
                }
            }
        }
    }

    /// Loads characters queued by addCharacterToList so Change Character can
    /// reuse their decoded textures instead of stalling on the event frame.
    async fn process_pending_character_preloads(&mut self) {
        let pending = std::mem::take(&mut self.pendingCharacterPreloads);
        for (role, name) in pending {
            let key = (role, name.clone());
            if self.preloadedCharacters.contains_key(&key) || self.preloadedCharacters.len() >= 64 {
                continue;
            }
            let (position, scroll_factor) = self.character_placement(role, &name);
            if let Some(character) = CharacterSprite::load(
                &name,
                position,
                role == 0,
                scroll_factor,
                self.ClientPrefs.data.antialiasing,
            )
            .await
            {
                self.preloadedCharacters.insert(key, character);
            }
        }
    }

    fn character_placement(&self, role: u8, character_id: &str) -> (macroquad::math::Vec2, f32) {
        let stage = &self.camera.stageData;
        let character_is_gf = character_id.to_ascii_lowercase().starts_with("gf");
        match role {
            0 => (vec2(stage.boyfriend.x, stage.boyfriend.y), 1.0),
            1 if character_is_gf => (vec2(stage.girlfriend.x, stage.girlfriend.y), 0.95),
            1 => (vec2(stage.opponent.x, stage.opponent.y), 1.0),
            _ => (vec2(stage.girlfriend.x, stage.girlfriend.y), 0.95),
        }
    }

    fn prepare_lua_chart_events(&mut self) {
        let mut prepared = Vec::with_capacity(self.cameraEvents.len());
        for mut event in std::mem::take(&mut self.cameraEvents) {
            let original_time = event.strumTime;
            self.dispatch_script_callback(
                "onEventPushed",
                &[
                    ScriptValue::String(event.name.clone()),
                    ScriptValue::String(event.value1.clone()),
                    ScriptValue::String(event.value2.clone()),
                    ScriptValue::Number(original_time as f64),
                ],
            );

            let early_result = self.dispatch_script_callback_with_options(
                "eventEarlyTrigger",
                &[
                    ScriptValue::String(event.name.clone()),
                    ScriptValue::String(event.value1.clone()),
                    ScriptValue::String(event.value2.clone()),
                    ScriptValue::Number(original_time as f64),
                ],
                true,
            );
            let early_ms = match early_result {
                ScriptValue::Number(value) => value as f32,
                ScriptValue::Integer(value) => value as f32,
                _ => 0.0,
            };
            if early_ms.is_finite() && early_ms != 0.0 {
                event.strumTime -= early_ms;
            }
            prepared.push(event);
        }

        prepared.sort_by(|left, right| left.strumTime.total_cmp(&right.strumTime));
        self.cameraEvents = prepared;
        self.currentCameraEvent = 0;
    }

    /// Restores every built-in HUD object before the next song's Lua onCreate.
    ///
    /// PlayState can be reused when another chart is loaded. Lua position writes are
    /// stored as offsets so resizeHud can preserve them, but those offsets belong to
    /// the previous song and must never leak into the next one.
    fn reset_hud_objects_for_song(&mut self) {
        self.luaHealthBarOffset = Vec2::ZERO;
        self.luaTimeBarOffset = Vec2::ZERO;
        self.luaTimeTxtOffset = Vec2::ZERO;
        self.luaScoreTxtOffset = Vec2::ZERO;
        self.luaIconP1Offset = Vec2::ZERO;
        self.luaIconP2Offset = Vec2::ZERO;
        self.luaIconP3Offset = Vec2::ZERO;
        self.luaIconP4Offset = Vec2::ZERO;

        // Reset both the colored bars and their independent background sprites.
        for bar in [&mut self.healthBar, &mut self.timeBar] {
            bar.scale_x = 1.0;
            bar.scale_y = 1.0;
            bar.angle = 0.0;
            bar.bg_scale_x = 1.0;
            bar.bg_scale_y = 1.0;
            bar.bg_angle = 0.0;
            bar.bg_alpha = 1.0;
            bar.bg_visible = true;
        }

        // These are placed again by resizeHud/updateIconsPosition below.
        for icon in [&mut self.iconP1, &mut self.iconP2] {
            icon.scale = 1.0;
            icon.alpha = 1.0;
            icon.visible = true;
            icon.reset_rotation();
        }
        for icon in [&mut self.iconP3, &mut self.iconP4] {
            icon.scale = 1.0;
            icon.alpha = 1.0;
            icon.visible = false;
            icon.reset_rotation();
        }

        self.timeTxt.scale = 1.0;
        // startSongHud() has already made the time display visible for this chart.
        self.timeTxt.alpha = 1.0;
        self.scoreTxt.scale = 1.0;
        self.scoreTxt.alpha = 1.0;
        self.botplayTxt.scale = 1.0;
        self.botplayTxt.alpha = 1.0;
        self.botplaySine = 0.0;
        self.npsWindow.clear();
        self.npsValue = 0.0;
        self.maxNPS = 0.0;
        self.renderedNotes = 0;
        self.maxRenderedNotes = 0;
        self.skippedNotes = 0;
        self.maxSkippedNotes = 0;
        self.scoreTxtTween = 0.0;

        // Recalculate positions from the current client preferences, not from
        // transforms left behind by the previously loaded chart.
        self.resizeHud();
        self.displayedHealth = self.health;
        self.healthBar.updateValue(self.displayedHealth);
        self.timeBar.updateValue(self.songPercent);
        self.updateIconsPosition();
    }

    fn load_lua_scripts(&mut self, chart_path: &Path, stage_name: &str) -> Vec<PathBuf> {
        self.reset_hud_objects_for_song();
        let mut loaded_scripts = Vec::new();
        self.scriptManager.clear();
        self.scriptSpriteApi.clear();
        self.scriptBridge.clear_lua_sprites();
        self.luaSprites.clear();
        self.preloadedCharacters.clear();
        self.pendingCharacterPreloads.clear();
        self.scriptTextApi.clear();
        self.luaTexts.clear();
        self.scriptRustApi.clear();
        self.scriptShaderApi.clear();
        self.luaRustCameras.clear();
        self.luaCameraShaders.clear();
        self.luaShaderMaterials.clear();
        self.luaSpriteShaderMaterials.clear();
        self.luaSpriteShaderSources.clear();
        self.luaSpriteShaderTextures.clear();
        self.luaShaderUniforms.clear();
        self.luaResizeFixEnabled = false;
        self.scriptSchedulerApi.clear();
        self.luaTimers.clear();
        self.luaTweens.clear();
        self.scriptEventApi.clear();
        self.scriptGameplayApi.clear();
        self.scriptScriptApi.clear();
        self.clear_lua_tagged_sounds();
        self.scriptSubstateApi.clear();
        self.luaCustomSubstate = None;
        self.luaSongAction = None;
        self.luaEndSongCallbackHandled = false;
        self.luaEndSongCallbackStopped = false;
        self.luaGameOverCallbackHandled = false;
        self.luaGameOverCallbackStopped = false;
        self.scriptVideoApi.clear();
        self.videoPlayer = None;
        self.preloadedVideoName = None;
        self.videoCamera = "other".to_string();
        self.videoOrder = 0;
        self.inCutscene = false;
        self.stageVisible = true;
        self.pendingLuaEvents.clear();
        self.pendingLuaSounds.clear();
        self.pendingLuaMusic.clear();
        self.luaMusicFade = None;
        self.luaCustomSubstate = None;
        self.luaSongAction = None;
        self.luaEndSongCallbackHandled = false;
        self.luaEndSongCallbackStopped = false;
        self.luaGameOverCallbackHandled = false;
        self.luaGameOverCallbackStopped = false;
        self.scriptLastStep = -1;
        self.scriptBpmOverride = None;
        self.scriptScoreSaved = false;
        self.luaHudAfterHealthBar.clear();
        self.luaHudBeforeNotes.clear();

        self.update_script_globals(-1);
        let mut initial_globals = self.script_globals(-1);

        // Psych loads stages/<curStage>.lua as part of the gameplay script
        // stack. It must run before mod-global and song-local scripts so its
        // sprites and initial properties are available to later onCreate calls.
        let chart_owner = if self.onlineChartModFolder.trim().is_empty() {
            mod_support::asset_owner_for_path(chart_path).unwrap_or_default()
        } else {
            self.onlineChartModFolder.trim().to_string()
        };
        self.luaScriptOwner = chart_owner.clone();
        if let Some(stage_script) =
            mod_support::resolve_stage_script_path_from_mod(stage_name, Some(&chart_owner))
        {
            match self
                .scriptManager
                .load_script_with_globals(&stage_script, &initial_globals)
            {
                Ok(true) => {
                    eprintln!("Lua stage script loaded: {}", stage_script.display());
                    loaded_scripts.push(stage_script.clone());
                }
                Ok(false) => {}
                Err(error) => eprintln!("Lua stage script load error: {error}"),
            }
            self.apply_lua_text_commands();
            self.apply_lua_rust_commands();
            self.apply_lua_sprite_commands();
            self.apply_lua_scheduler_commands();
            self.apply_script_property_writes();
            self.apply_lua_gameplay_commands();
            self.apply_lua_event_commands();
            self.update_script_globals(-1);
            initial_globals = self.script_globals(-1);
        }

        let mut directories = mod_support::script_search_directories_for_mod(Some(&chart_owner));
        if let Some(song_directory) = chart_path.parent()
            && song_directory.is_dir()
        {
            directories.push(song_directory.to_path_buf());
        }

        for directory in directories {
            if !directory.is_dir() {
                continue;
            }
            let report = self
                .scriptManager
                .load_scripts_from_dir_with_globals(&directory, &initial_globals);

            for path in report.loaded {
                eprintln!("Lua script loaded: {}", path.display());
                loaded_scripts.push(path);
            }
            for error in report.errors {
                eprintln!("Lua load error: {error}");
            }
            self.apply_lua_text_commands();
            self.apply_lua_rust_commands();
            self.apply_lua_sprite_commands();
            self.apply_lua_scheduler_commands();
            self.apply_script_property_writes();
            self.apply_lua_gameplay_commands();
            self.apply_lua_event_commands();
            self.update_script_globals(-1);
            initial_globals = self.script_globals(-1);
        }

        for error in self.scriptManager.take_errors() {
            eprintln!("Lua initialization error: {error}");
        }
        self.update_script_globals(-1);
        self.prepare_lua_chart_events();
        self.dispatch_script_callback("onCreatePost", &[]);

        // Psych calls onSpawnNote as each note enters the active note group.
        // Rust Engine keeps the whole chart in one vector and exposes every
        // note from the start, so dispatch the setup callback once for each
        // note head once scripts and the note-property snapshot are ready.
        // noteSpawn is a one-shot event per note, so this keeps total work
        // equivalent to Psych while making onSpawnNote work for every chart.
        let spawn_callbacks = self
            .notes
            .iter()
            .enumerate()
            .map(|(index, note)| {
                (
                    index,
                    note.noteData,
                    note.noteType.clone(),
                    note.isSustainNote,
                    note.strumTime as f64,
                )
            })
            .collect::<Vec<_>>();
        if !self.ClientPrefs.data.noSpawnFunc {
            for (index, lane, note_type, sustain, strum_time) in spawn_callbacks {
                self.dispatch_script_callback(
                    "onSpawnNote",
                    &[
                        ScriptValue::Integer(index as i64),
                        ScriptValue::Integer(lane as i64),
                        ScriptValue::String(note_type),
                        ScriptValue::Boolean(sustain),
                        ScriptValue::Number(strum_time),
                    ],
                );
            }
        }
        loaded_scripts
    }

    /// Detects startVideo() in the scripts loaded for this song and prepares
    /// its decoder + first GPU frame while the loading screen is still active.
    async fn preload_lua_video(
        &mut self,
        loaded_scripts: &[PathBuf],
        loading: &crate::transitions::LoadingScreen,
    ) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let spec = loaded_scripts.iter().find_map(|script_path| {
                fs::read_to_string(script_path)
                    .ok()
                    .and_then(|source| detect_start_video(&source))
            });
            let Some(spec) = spec else {
                eprintln!(
                    "Lua video preload: no static startVideo() call found in loaded scripts."
                );
                return;
            };
            eprintln!("Lua video preload detected: {}", spec.name);
            let Some(video_path) = mod_support::resolve_video_path(&spec.name) else {
                eprintln!(
                    "Lua video preload: no se encontró '{}' en videos/ del mod activo.",
                    spec.name
                );
                return;
            };

            loading.draw("PREPARING VIDEO...", 0.94);
            next_frame().await;

            // FFmpeg stream inspection can take a moment on AV1 files. Keep it
            // off the render thread so the loading animation remains responsive.
            let (probe_sender, probe_receiver) = std::sync::mpsc::channel();
            let probe_path = video_path.clone();
            std::thread::spawn(move || {
                let _ = probe_sender.send(VideoPlayer::probe_video_info(probe_path));
            });

            let dimensions = loop {
                match probe_receiver.try_recv() {
                    Ok(Ok(dimensions)) => break dimensions,
                    Ok(Err(error)) => {
                        eprintln!("Lua video preload [{}]: {error}", spec.name);
                        return;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        eprintln!(
                            "Lua video preload [{}]: FFmpeg probe worker stopped.",
                            spec.name
                        );
                        return;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        loading.draw("ANALYZING VIDEO...", 0.95);
                        next_frame().await;
                    }
                }
            };

            let mut player = match VideoPlayer::new_with_video_info(
                &video_path,
                dimensions,
                spec.can_skip,
                spec.for_mid_song,
                spec.should_loop,
                false,
                self.ClientPrefs.data.antialiasing,
            ) {
                Ok(player) => player,
                Err(error) => {
                    eprintln!("Lua video preload [{}]: {error}", spec.name);
                    return;
                }
            };

            if let Err(error) = player.preload() {
                eprintln!("Lua video preload [{}]: {error}", spec.name);
                return;
            }

            // Decode and upload the first frame now. The decoder then waits on
            // its bounded queue until onSongStart consumes frames at gameplay rate.
            loop {
                match player.poll_preload(self.ClientPrefs.data.antialiasing) {
                    Ok(true) => break,
                    Ok(false) => {
                        loading.draw("PRELOADING VIDEO...", 0.97);
                        next_frame().await;
                    }
                    Err(error) => {
                        eprintln!("Lua video preload [{}]: {error}", spec.name);
                        return;
                    }
                }
            }

            player.finish_preload();
            eprintln!("Lua video preloaded: {}", video_path.display());
            self.videoPlayer = Some(player);
            self.preloadedVideoName = Some(spec.name);
        }

        #[cfg(target_arch = "wasm32")]
        {
            let _ = (loaded_scripts, loading);
        }
    }

    pub async fn loadSongFromJson(&mut self, chart_path: &Path) -> Result<(), String> {
        self.loadSongFromJsonInner(chart_path, None).await
    }

    pub async fn loadSongFromJsonWithLoading(
        &mut self,
        chart_path: &Path,
        loading: &crate::transitions::LoadingScreen,
    ) -> Result<(), String> {
        self.loadSongFromJsonInner(chart_path, Some(loading)).await
    }

    async fn loadSongFromJsonInner(
        &mut self,
        chart_path: &Path,
        loading: Option<&crate::transitions::LoadingScreen>,
    ) -> Result<(), String> {
        #[cfg(not(target_arch = "wasm32"))]
        let mut chart = {
            // JSON decoding can be CPU-heavy for dense mod charts. Parse away
            // from the render thread and keep the loading screen responsive.
            let parse_path = chart_path.to_path_buf();
            let parse_worker = std::thread::spawn(move || SongChart::load_from_json(&parse_path));
            if let Some(screen) = loading {
                while !parse_worker.is_finished() {
                    screen.draw("READING CHART...", 0.05);
                    next_frame().await;
                }
                parse_worker
                    .join()
                    .map_err(|_| "El lector del chart terminó inesperadamente.".to_string())??
            } else {
                parse_worker
                    .join()
                    .map_err(|_| "El lector del chart terminó inesperadamente.".to_string())??
            }
        };

        #[cfg(target_arch = "wasm32")]
        let mut chart = {
            // Web builds keep the parser on the main thread because wasm32
            // does not provide native std::thread workers in this target.
            let chart = SongChart::load_from_json(chart_path)?;
            if let Some(screen) = loading {
                screen.draw("READING CHART...", 0.05);
                next_frame().await;
            }
            chart
        };
        // A normal chart must never inherit a previous online match's mod
        // override. Online starts set onlineMultiplayer before loading.
        if !self.onlineMultiplayer {
            self.onlineChartModFolder.clear();
        }
        // Resolve every chart-linked asset from its owning modpack. Base charts
        // explicitly use an empty owner so another mod cannot shadow them.
        let chart_mod_folder = if self.onlineChartModFolder.trim().is_empty() {
            mod_support::asset_owner_for_path(chart_path).unwrap_or_default()
        } else {
            self.onlineChartModFolder.trim().to_string()
        };
        self.songModFolder = chart_mod_folder.clone();

        // Psych Online equips the selected skin only when the chart does not
        // already request a character from that same character family.
        let mut selected_player_skin_mod: Option<String> = None;
        let mut selected_opponent_skin_mod: Option<String> = None;
        let mut selected_opponent_skin_applied = false;
        let mut selected_player_skin_applied = false;
        let mut selected_player_skin_convert_offsets = false;
        if let Some(skin) = self
            .ClientPrefs
            .data
            .currentSkin
            .as_ref()
            .filter(|_| !self.onlineMultiplayer)
        {
            let base_name = skin[0].trim();
            let mod_folder = (!skin[3].trim().is_empty()).then(|| skin[3].clone());

            if self.ClientPrefs.data.opponentplay {
                // Play as Opponent means the equipped character belongs to
                // chart.player2. Use its opponent variant and preserve the
                // mod that owns its character JSON, atlas and vocals.
                let equipped_opponent_name = equipped_skin_character_name(skin, true);
                let chart_already_uses_skin = chart.player2.eq_ignore_ascii_case(base_name)
                    || chart.player2.eq_ignore_ascii_case(&equipped_opponent_name);
                if !base_name.is_empty() && !chart_already_uses_skin {
                    chart.player2 = equipped_opponent_name;
                    selected_opponent_skin_applied = true;
                    selected_opponent_skin_mod = mod_folder;
                } else if !base_name.is_empty() && chart_already_uses_skin {
                    selected_opponent_skin_applied = true;
                    selected_opponent_skin_mod = mod_folder;
                    if chart.player2.eq_ignore_ascii_case(base_name) && !skin[1].is_empty() {
                        chart.player2 = equipped_opponent_name;
                    }
                }
            } else {
                // Normal Play uses the playable/player variant on BF.
                let equipped_player_name = equipped_skin_character_name(skin, false);
                let chart_already_uses_skin = chart.player1.eq_ignore_ascii_case(base_name)
                    || chart.player1.eq_ignore_ascii_case(&equipped_player_name);
                if !base_name.is_empty() && !chart_already_uses_skin {
                    chart.player1 = equipped_player_name;
                    selected_player_skin_applied = true;
                    selected_player_skin_convert_offsets =
                        self.ClientPrefs.data.currentSkinAsPlayer;
                    selected_player_skin_mod = mod_folder;
                } else if !base_name.is_empty() && chart_already_uses_skin {
                    // Keep the equipped mod as the source even when the chart already
                    // names this character family; the player variant still uses its own atlas.
                    selected_player_skin_applied = true;
                    selected_player_skin_convert_offsets =
                        self.ClientPrefs.data.currentSkinAsPlayer;
                    selected_player_skin_mod = mod_folder;
                    if chart.player1.eq_ignore_ascii_case(base_name) && !skin[2].is_empty() {
                        chart.player1 = equipped_player_name;
                    }
                }
            }
        }
        if let Some(screen) = loading {
            screen.draw("READING CHART...", 0.05);
            next_frame().await;
        }

        if self.onlineMultiplayer {
            // Both peers render the same shared character pair: host = BF,
            // guest = Dad. Their mod folders are transferred before READY.
            selected_player_skin_mod = None;
            selected_player_skin_applied = false;
            selected_player_skin_convert_offsets = false;
            selected_opponent_skin_mod = None;
            selected_opponent_skin_applied = false;

            if let Some(skin) = self.onlineHostSkin.as_ref() {
                let base = skin[0].trim();
                if !base.is_empty() {
                    chart.player1 = format!("{base}{}", skin[2]);
                    selected_player_skin_applied = true;
                    selected_player_skin_convert_offsets = self.onlineHostSkinAsPlayer;
                    selected_player_skin_mod =
                        (!skin[3].trim().is_empty()).then(|| skin[3].clone());
                }
            }
            if let Some(skin) = self.onlineGuestSkin.as_ref() {
                let base = skin[0].trim();
                if !base.is_empty() {
                    chart.player2 = format!("{base}{}", skin[1]);
                    selected_opponent_skin_applied = true;
                    selected_opponent_skin_mod =
                        (!skin[3].trim().is_empty()).then(|| skin[3].clone());
                }
            }
        }

        let selected_note_skin = self.ClientPrefs.data.noteSkin.trim();
        let note_skin_name = if selected_note_skin.eq_ignore_ascii_case("default") {
            "NOTE_assets"
        } else {
            selected_note_skin
        };
        let note_skin_path = format!("assets/images/noteSkins/{note_skin_name}.png");
        let note_skin_path = if mod_support::resolve_asset_path(&note_skin_path).is_file() {
            note_skin_path
        } else {
            "assets/images/noteSkins/NOTE_assets.png".to_string()
        };
        let pixel_note_skin_path = format!("assets/images/pixelUI/noteSkins/{note_skin_name}.png");
        let pixel_note_skin_path =
            if mod_support::resolve_asset_path(&pixel_note_skin_path).is_file() {
                pixel_note_skin_path
            } else {
                "assets/images/pixelUI/noteSkins/NOTE_assets.png".to_string()
            };
        let pixel_note_end_name = note_skin_name
            .strip_prefix("NOTE_assets")
            .map(|suffix| format!("NOTE_assetsENDS{suffix}"))
            .unwrap_or_else(|| "NOTE_assetsENDS".to_string());
        let pixel_note_end_path =
            format!("assets/images/pixelUI/noteSkins/{pixel_note_end_name}.png");
        let pixel_note_end_path = if mod_support::resolve_asset_path(&pixel_note_end_path).is_file()
        {
            pixel_note_end_path
        } else {
            "assets/images/pixelUI/noteSkins/NOTE_assetsENDS.png".to_string()
        };
        let noteTexture = mod_support::load_texture(&note_skin_path)
            .await
            .map_err(|error| format!("No se pudo cargar {}: {error}", note_skin_path))?;
        noteTexture.set_filter(if self.ClientPrefs.data.antialiasing {
            FilterMode::Linear
        } else {
            FilterMode::Nearest
        });

        let selected_splash_skin = self.ClientPrefs.data.splashSkin.trim();
        let splash_stem = if selected_splash_skin.eq_ignore_ascii_case("psych") {
            "noteSplashes".to_string()
        } else {
            format!("noteSplashes-{}", selected_splash_skin.to_ascii_lowercase())
        };
        let splash_image_path = format!("assets/images/noteSplashes/{splash_stem}.png");
        let splash_rgb_source_path =
            if mod_support::resolve_asset_path(&splash_image_path).is_file() {
                splash_image_path
            } else {
                "assets/images/noteSplashes/noteSplashes.png".to_string()
            };
        let noteSplashTexture = mod_support::load_texture(&splash_rgb_source_path)
            .await
            .ok();
        if let Some(texture) = &noteSplashTexture {
            texture.set_filter(if self.ClientPrefs.data.antialiasing {
                FilterMode::Linear
            } else {
                FilterMode::Nearest
            });
        }
        let splash_xml_path = format!("assets/images/noteSplashes/{splash_stem}.xml");
        let noteSplashAtlas = mod_support::read_asset_text(&splash_xml_path)
            .ok()
            .map(|xml| NoteAtlas::from_xml(&xml))
            .unwrap_or_else(default_note_splash_atlas);

        // Psych's built-in Hurt Note explicitly switches to noteSplashes-electric.
        let noteSplashElectricTexture =
            mod_support::load_texture("assets/images/noteSplashes/noteSplashes-electric.png")
                .await
                .ok();
        if let Some(texture) = &noteSplashElectricTexture {
            texture.set_filter(if self.ClientPrefs.data.antialiasing {
                FilterMode::Linear
            } else {
                FilterMode::Nearest
            });
        }
        let noteSplashElectricAtlas =
            mod_support::read_asset_text("assets/images/noteSplashes/noteSplashes-electric.xml")
                .ok()
                .map(|xml| NoteAtlas::from_xml(&xml));

        // RGBPalette textures are generated in memory from the selected
        // palettes for whichever note and splash skins are active. Sustain
        // tails and hold covers keep their source atlases.
        let rgbEnabled = !chart.disableNoteRGB && !self.ClientPrefs.data.disableNoteRGB;
        let useNoteRgb = rgbEnabled;
        let useSplashRgb = rgbEnabled;
        let mut noteSplashRgbTextures = Vec::new();
        let mut noteSplashPixelRgbTextures = Vec::new();
        let mut noteSplashElectricRgbTextures = Vec::new();
        let mut noteSplashElectricPixelRgbTextures = Vec::new();
        if useSplashRgb && noteSplashTexture.is_some() {
            noteSplashRgbTextures = note_rgb::load_recolored_textures(
                &splash_rgb_source_path,
                &self.ClientPrefs.data.arrowRGB,
                1,
                if self.ClientPrefs.data.antialiasing {
                    FilterMode::Linear
                } else {
                    FilterMode::Nearest
                },
            )?;
            noteSplashPixelRgbTextures = note_rgb::load_recolored_textures(
                &splash_rgb_source_path,
                &self.ClientPrefs.data.arrowRGBPixel,
                6,
                FilterMode::Nearest,
            )?;
        }
        if useSplashRgb && noteSplashElectricTexture.is_some() {
            noteSplashElectricRgbTextures = note_rgb::load_recolored_textures(
                "assets/images/noteSplashes/noteSplashes-electric.png",
                &self.ClientPrefs.data.arrowRGB,
                1,
                if self.ClientPrefs.data.antialiasing {
                    FilterMode::Linear
                } else {
                    FilterMode::Nearest
                },
            )?;
            noteSplashElectricPixelRgbTextures = note_rgb::load_recolored_textures(
                "assets/images/noteSplashes/noteSplashes-electric.png",
                &self.ClientPrefs.data.arrowRGBPixel,
                6,
                FilterMode::Nearest,
            )?;
        }
        let noteHoldCoverAssets =
            NoteHoldCoverAssets::load(self.ClientPrefs.data.antialiasing).await;
        if let Some(screen) = loading {
            screen.draw("LOADING NOTE EFFECTS...", 0.20);
            next_frame().await;
        }

        let pixelNoteTexture = mod_support::load_texture(&pixel_note_skin_path).await.ok();
        if let Some(texture) = &pixelNoteTexture {
            texture.set_filter(FilterMode::Nearest);
        }

        let pixelNoteEndTexture = mod_support::load_texture(&pixel_note_end_path).await.ok();
        if let Some(texture) = &pixelNoteEndTexture {
            texture.set_filter(FilterMode::Nearest);
        }
        if let Some(screen) = loading {
            screen.draw("PREPARING NOTE ATLAS...", 0.30);
            next_frame().await;
        }

        // Create RGB variants from the original atlases and the user's
        // Psych-compatible palettes. These textures only exist in memory.
        let mut noteRgbTextures = Vec::new();
        let mut pixelNoteRgbTextures = Vec::new();
        let mut hurtNoteRgbTexture = None;
        let mut hurtPixelNoteRgbTexture = None;
        let pixelNoteEndRgbTextures = Vec::new();
        let hurtPixelNoteEndRgbTexture = None;

        if useNoteRgb {
            noteRgbTextures = note_rgb::load_recolored_textures(
                &note_skin_path,
                &self.ClientPrefs.data.arrowRGB,
                1,
                if self.ClientPrefs.data.antialiasing {
                    FilterMode::Linear
                } else {
                    FilterMode::Nearest
                },
            )?;
            let mut hurt = note_rgb::load_recolored_textures(
                &note_skin_path,
                &[note_rgb::HURT_PALETTE],
                1,
                if self.ClientPrefs.data.antialiasing {
                    FilterMode::Linear
                } else {
                    FilterMode::Nearest
                },
            )?;
            hurtNoteRgbTexture = hurt.pop();
        }

        // Pixel stages use the selected pixel skin and its own RGBPalette.
        // Sustain-end textures follow the same selected skin when available.
        if rgbEnabled && pixelNoteTexture.is_some() {
            pixelNoteRgbTextures = note_rgb::load_recolored_textures(
                &pixel_note_skin_path,
                &self.ClientPrefs.data.arrowRGBPixel,
                1,
                FilterMode::Nearest,
            )?;
            let mut hurt = note_rgb::load_recolored_textures(
                &pixel_note_skin_path,
                &[note_rgb::HURT_PALETTE],
                1,
                FilterMode::Nearest,
            )?;
            hurtPixelNoteRgbTexture = hurt.pop();
        }

        // Note Color Styles reuse the same RGB palette masks as Psych/JS
        // Engine. Normal keeps the existing lane textures untouched.
        let note_color_style = NoteColorStyle::from_value(&self.ClientPrefs.data.noteColorStyle);
        let noteColorTextures = if rgbEnabled && !note_color_style.is_normal() {
            load_note_color_textures(
                note_color_style,
                &note_skin_path,
                &pixel_note_skin_path,
                &pixel_note_end_path,
                &splash_rgb_source_path,
                "assets/images/noteSplashes/noteSplashes-electric.png",
                &chart,
                if self.ClientPrefs.data.antialiasing {
                    FilterMode::Linear
                } else {
                    FilterMode::Nearest
                },
            )?
        } else {
            NoteColorTextures::default()
        };

        let note_skin_xml = note_skin_path.trim_end_matches(".png").to_string() + ".xml";
        let noteAtlas = mod_support::read_asset_text(&note_skin_xml)
            .ok()
            .map(|xml| NoteAtlas::from_xml(&xml))
            .unwrap_or_else(default_note_atlas);
        if let Some(screen) = loading {
            screen.draw("LOADING RGB PALETTES...", 0.50);
            next_frame().await;
        }

        let instrumentalPath = find_song_audio(chart_path, &chart.song, "Inst");
        let player_vocal_suffix = if selected_player_skin_applied {
            let character_path = mod_support::resolve_asset_path_from_mod(
                Path::new("assets/characters").join(format!("{}.json", chart.player1)),
                selected_player_skin_mod.as_deref(),
            );
            fs::read_to_string(character_path)
                .ok()
                .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                .and_then(|value| value["vocals_file"].as_str().map(str::to_string))
        } else {
            let character_path = mod_support::resolve_asset_path_from_mod(
                Path::new("assets/characters").join(format!("{}.json", chart.player1)),
                Some(&chart_mod_folder),
            );
            fs::read_to_string(character_path)
                .ok()
                .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                .and_then(|value| value["vocals_file"].as_str().map(str::to_string))
        };
        let player_voice_filename = player_vocal_suffix
            .as_deref()
            .filter(|suffix| !suffix.trim().is_empty())
            .map(|suffix| format!("Voices-{suffix}"))
            .unwrap_or_else(|| "Voices-Player".to_string());
        let playerVoicesPath = if chart.needsVoices {
            find_song_audio(chart_path, &chart.song, &player_voice_filename)
                .or_else(|| find_song_audio(chart_path, &chart.song, "Voices-Player"))
                .or_else(|| find_song_audio(chart_path, &chart.song, "Voices"))
        } else {
            None
        };
        let opponent_vocal_suffix = if selected_opponent_skin_applied {
            let character_path = mod_support::resolve_asset_path_from_mod(
                Path::new("assets/characters").join(format!("{}.json", chart.player2)),
                selected_opponent_skin_mod.as_deref(),
            );
            fs::read_to_string(character_path)
                .ok()
                .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                .and_then(|value| value["vocals_file"].as_str().map(str::to_string))
        } else {
            let character_path = mod_support::resolve_asset_path_from_mod(
                Path::new("assets/characters").join(format!("{}.json", chart.player2)),
                Some(&chart_mod_folder),
            );
            fs::read_to_string(character_path)
                .ok()
                .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                .and_then(|value| value["vocals_file"].as_str().map(str::to_string))
        };
        let opponent_voice_filename = opponent_vocal_suffix
            .as_deref()
            .filter(|suffix| !suffix.trim().is_empty())
            .map(|suffix| format!("Voices-{suffix}"))
            .unwrap_or_else(|| "Voices-Opponent".to_string());
        let opponentVoicesPath = if chart.needsVoices {
            find_song_audio(chart_path, &chart.song, &opponent_voice_filename)
                .or_else(|| find_song_audio(chart_path, &chart.song, "Voices-Opponent"))
        } else {
            None
        };

        if let Some(screen) = loading {
            screen.draw("LOADING SONG AUDIO...", 0.64);
            next_frame().await;
        }
        let mut audioWarnings = Vec::new();
        let instrumental = match instrumentalPath.as_deref() {
            Some(path) => match load_audio_track(path).await {
                Ok(sound) => Some(sound),
                Err(error) => {
                    audioWarnings.push(error);
                    None
                }
            },
            None => {
                audioWarnings.push("No se encontro Inst.ogg/mp3/wav".to_string());
                None
            }
        };
        let vocals = match playerVoicesPath.as_deref() {
            Some(path) => match load_audio_track(path).await {
                Ok(sound) => Some(sound),
                Err(error) => {
                    audioWarnings.push(error);
                    None
                }
            },
            None => {
                if chart.needsVoices {
                    audioWarnings
                        .push("No se encontro Voices-Player.ogg ni Voices.ogg".to_string());
                }
                None
            }
        };
        let opponentVocals = match opponentVoicesPath.as_deref() {
            Some(path) => match load_audio_track(path).await {
                Ok(sound) => Some(sound),
                Err(error) => {
                    audioWarnings.push(error);
                    None
                }
            },
            None => None,
        };
        let hitSound = load_player_hitsound(&self.ClientPrefs.data.hitsoundType).await;

        for sound in [
            self.instrumental.as_ref(),
            self.vocals.as_ref(),
            self.opponentVocals.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            stop_sound(sound);
        }

        self.songName = chart.song.clone();
        self.difficultyName = difficulty_name_from_chart_path(chart_path, &chart.song);
        self.songHasVocals = chart.needsVoices;
        self.sawbladesMode = chart.sawbladesMode;
        self.pendulumMode = chart.pendulumMode;
        self.songLength = chart.songLength;
        self.songPosition = 0.0;
        self.lastNoteCleanupPosition = 0.0;
        self.chartSpeed = chart.speed;
        self.scrollSpeedTween = None;
        self.songSpeed = psych_scroll_speed(
            self.chartSpeed,
            &self.ClientPrefs.data.scrolltype,
            self.ClientPrefs.data.scrollspeed,
        );
        self.songBpm = chart.bpm;
        self.songBaseBpm = chart.bpm;
        self.crochet = Conductor::calculateCrochet(chart.bpm);
        self.stepCrochet = self.crochet / 4.0;
        self.bpmChanges = chart.bpmChanges.clone();
        self.chartPath = Some(chart_path.to_path_buf());

        // Materialize runtime notes in small batches. Dense charts can contain
        // thousands of entries; yielding between batches prevents a single long
        // frame while preserving the complete note list for Lua/modcharts/online.
        const NOTES_PER_LOAD_FRAME: usize = 256;
        let total_chart_notes = chart.notes.len();
        self.notes.clear();
        self.scriptGroupSnapshotNoteCount = None;
        self.notes.reserve(total_chart_notes);
        let mut custom_note_type_cache: HashMap<String, Option<String>> = HashMap::new();
        let mut prepared_chart_notes = 0usize;

        for note_batch in chart.notes.chunks(NOTES_PER_LOAD_FRAME) {
            for note in note_batch {
                // Binary search the active BPM change instead of scanning every
                // earlier BPM entry for each note.
                let bpm_change_index = chart
                    .bpmChanges
                    .partition_point(|change| change.songTime <= note.strumTime);
                let note_bpm = bpm_change_index
                    .checked_sub(1)
                    .map_or(chart.bpm, |index| chart.bpmChanges[index].bpm);
                let note_step_crochet = Conductor::calculateCrochet(note_bpm) / 4.0;

                // Custom note-type text is identical for every note of the same
                // type. Resolve it once per chart, not once per note.
                if !custom_note_type_cache.contains_key(&note.noteType) {
                    let name = note.noteType.trim();
                    let custom_data = if name.len() > 1
                        && name != "."
                        && name != ".."
                        && name.chars().all(|character| {
                            character.is_ascii_alphanumeric() || " -_.".contains(character)
                        }) {
                        mod_support::read_asset_text(format!("assets/custom_notetypes/{name}.txt"))
                            .ok()
                    } else {
                        None
                    };
                    custom_note_type_cache.insert(note.noteType.clone(), custom_data);
                }

                let custom_note_type_data = custom_note_type_cache
                    .get(&note.noteType)
                    .and_then(Option::as_deref);
                let mut loaded = Note::from_chart_with_custom_data(
                    note,
                    note_step_crochet,
                    custom_note_type_data,
                );

                // Opponent Play swaps chart ownership only in local single-player.
                // Online assigns the original BF/Dad chart sides to each peer explicitly.
                if self.ClientPrefs.data.opponentplay && !self.onlineMultiplayer {
                    loaded.mustPress = !loaded.mustPress;
                }
                self.notes.push(loaded);
            }

            prepared_chart_notes += note_batch.len();
            if prepared_chart_notes < total_chart_notes
                && let Some(screen) = loading
            {
                let progress = prepared_chart_notes as f32 / total_chart_notes as f32;
                screen.draw(
                    &format!("PREPARING NOTES... {prepared_chart_notes}/{total_chart_notes}"),
                    0.52 + progress * 0.16,
                );
                next_frame().await;
            }
        }
        self.notesSortedByStrumTime = true;
        self.notesCanUseTimeCulling = true;
        self.maxNoteSustainLength = self
            .notes
            .iter()
            .map(|note| note.sustainLength)
            .fold(0.0f32, f32::max);
        self.noteTexture = Some(noteTexture);
        self.pixelNoteTexture = pixelNoteTexture;
        self.pixelNoteEndTexture = pixelNoteEndTexture;
        self.noteRgbTextures = noteRgbTextures;
        self.pixelNoteRgbTextures = pixelNoteRgbTextures;
        self.pixelNoteEndRgbTextures = pixelNoteEndRgbTextures;
        self.noteColorTextures = noteColorTextures;
        self.hurtNoteRgbTexture = hurtNoteRgbTexture;
        self.hurtPixelNoteRgbTexture = hurtPixelNoteRgbTexture;
        self.hurtPixelNoteEndRgbTexture = hurtPixelNoteEndRgbTexture;
        self.noteAtlas = Some(noteAtlas);
        self.noteSplashTexture = noteSplashTexture;
        self.noteSplashRgbTextures = noteSplashRgbTextures;
        self.noteSplashPixelRgbTextures = noteSplashPixelRgbTextures;
        self.noteSplashAtlas = Some(noteSplashAtlas);
        self.noteSplashElectricRgbTextures = noteSplashElectricRgbTextures;
        self.noteSplashElectricPixelRgbTextures = noteSplashElectricPixelRgbTextures;
        self.noteSplashElectricTexture = noteSplashElectricTexture;
        self.noteSplashElectricAtlas = noteSplashElectricAtlas;
        self.noteSplashes.clear();
        self.noteHoldCoverAssets = noteHoldCoverAssets;
        self.noteHoldCovers.clear();
        self.nextSplashVariant = 1;
        self.disableNoteRGB = chart.disableNoteRGB || self.ClientPrefs.data.disableNoteRGB;

        self.instrumental = instrumental;
        self.vocals = vocals;
        self.opponentVocals = opponentVocals;
        self.hitSound = hitSound;

        self.health = 1.0;
        self.combo = 0;
        self.songScore = 0;
        self.songHits = 0;
        self.songMisses = 0;
        self.maxCombo = 0;
        self.songPercent = 0.0;
        self.ratingName = "?".to_string();
        self.ratingFC = "Clear".to_string();
        self.ratingPercent = 0.0;
        self.totalPlayed = 0;
        self.totalNotesHit = 0.0;
        self.ratingsData = Rating::loadDefault(&self.ClientPrefs.data);
        self.opponentScore = 0;
        self.opponentHits = 0;
        self.comboGroup.clear();
        self.textPopups.clear();
        self.noteSplashes.clear();
        self.noteHoldCovers.clear();
        self.cameraSections = chart.sections.clone();
        self.currentCameraSection = 0;
        self.cameraEvents = chart.events.clone();
        self.currentCameraEvent = 0;
        self.gfSpeed = 1;
        let stage_name = if chart.stage.trim().is_empty() {
            vanilla_song_stage(&chart.song)
        } else {
            chart.stage.as_str()
        };
        let first_section = chart.sections.first();
        let first_must_hit_section = first_section.is_some_and(|section| section.mustHitSection);
        let first_camera_must_hit = if self.ClientPrefs.data.opponentplay {
            !first_must_hit_section
        } else {
            first_must_hit_section
        };
        self.camera.configure_song_from_mod(
            stage_name,
            &chart.player1,
            &chart.player2,
            &chart.gfVersion,
            first_section.is_some_and(|section| section.gfSection),
            first_camera_must_hit,
            Some(&chart_mod_folder),
        );
        if selected_player_skin_applied {
            self.camera.boyfriendData =
                crate::objects::game_camera::CharacterCameraData::load_from_mod_as_player(
                    &chart.player1,
                    selected_player_skin_mod.as_deref(),
                    selected_player_skin_convert_offsets,
                );
            self.camera.move_to_chart_section(
                first_section.is_some_and(|section| section.gfSection),
                first_camera_must_hit,
            );
        }

        if selected_opponent_skin_applied {
            self.camera.opponentData =
                crate::objects::game_camera::CharacterCameraData::load_from_mod(
                    &chart.player2,
                    selected_opponent_skin_mod.as_deref(),
                );
            self.camera.move_to_chart_section(
                first_section.is_some_and(|section| section.gfSection),
                first_camera_must_hit,
            );
        }

        // Build the actual camGame scene from Psych 1.0.4 stage and character data.
        if let Some(screen) = loading {
            screen.draw("LOADING STAGE...", 0.72);
            next_frame().await;
        }
        let stage_data = self.camera.stageData.clone();
        // Psych PlayState loads stageUI from StageData before spawning notes
        // or splashes; this also selects the pre-baked pixel splash atlas.
        self.setStageUI(&stage_data.stageUI).await;
        // Psych swaps the health bar frame before building the HUD for the
        // next chart. resizeHud() later centers the new texture width.
        self.apply_health_bar_style().await;
        // Load judgement HUD textures once during the loading screen instead
        // of hitting the disk on every note, especially during Botplay.
        self.preload_judgement_textures().await;
        let opponent_base = if chart.player2.to_ascii_lowercase().starts_with("gf") {
            stage_data.girlfriend
        } else {
            stage_data.opponent
        };
        self.stageWorld = Some(
            StageWorld::load_from_mod(
                stage_name,
                self.ClientPrefs.data.antialiasing,
                Some(&chart_mod_folder),
            )
            .await,
        );

        // PhillyStreets and PhillyBlazin create the Weekend 1 ABotSpeaker
        // at GF group coordinates plus the original 550px vertical offset.
        self.abotSpeaker = if stage_name == "phillyStreets" || stage_name == "phillyBlazin" {
            let looking_right = if stage_name == "phillyStreets" {
                first_camera_must_hit
            } else {
                true
            };
            ABotSpeaker::load(
                vec2(stage_data.girlfriend.x, stage_data.girlfriend.y + 550.0),
                self.ClientPrefs.data.antialiasing,
                looking_right,
                stage_name == "phillyStreets",
                stage_name == "phillyBlazin",
            )
            .await
        } else {
            None
        };

        if let Some(screen) = loading {
            screen.draw("LOADING CHARACTERS...", 0.80);
            next_frame().await;
        }
        let player_character_mod = if selected_player_skin_applied {
            selected_player_skin_mod.as_deref()
        } else {
            Some(chart_mod_folder.as_str())
        };
        let opponent_character_mod = if selected_opponent_skin_applied {
            selected_opponent_skin_mod.as_deref()
        } else {
            Some(chart_mod_folder.as_str())
        };
        self.boyfriendCharacter = CharacterSprite::load_from_mod(
            &chart.player1,
            vec2(stage_data.boyfriend.x, stage_data.boyfriend.y),
            true,
            1.0,
            self.ClientPrefs.data.antialiasing,
            player_character_mod,
        )
        .await;
        self.opponentCharacter = CharacterSprite::load_from_mod(
            &chart.player2,
            vec2(opponent_base.x, opponent_base.y),
            false,
            if chart.player2.to_ascii_lowercase().starts_with("gf") {
                0.95
            } else {
                1.0
            },
            self.ClientPrefs.data.antialiasing,
            opponent_character_mod,
        )
        .await;
        if let Some(screen) = loading {
            screen.draw("LOADING OPPONENT...", 0.88);
            next_frame().await;
        }
        self.girlfriendCharacter = if stage_data.hideGirlfriend {
            None
        } else {
            CharacterSprite::load_from_mod(
                &chart.gfVersion,
                vec2(stage_data.girlfriend.x, stage_data.girlfriend.y),
                false,
                0.95,
                self.ClientPrefs.data.antialiasing,
                Some(&chart_mod_folder),
            )
            .await
        };

        self.resizeNoteField();

        // Psych PlayState.reloadHealthBarColors() uses the current dad and
        // boyfriend Character.healthColorArray. HealthIcon uses each
        // Character.healthIcon, not the chart's character ID.
        let (player_icon, player_color, player_character) = self
            .boyfriendCharacter
            .as_ref()
            .map(|character| {
                (
                    character.health_icon.clone(),
                    character.health_color,
                    character.name.clone(),
                )
            })
            .unwrap_or_else(|| ("face".to_string(), [161, 161, 161], "face".to_string()));
        let (opponent_icon, opponent_color) = self
            .opponentCharacter
            .as_ref()
            .map(|character| (character.health_icon.clone(), character.health_color))
            .unwrap_or_else(|| ("face".to_string(), [161, 161, 161]));
        self.boyfriendHealthColorArray = player_color;
        self.dadHealthColorArray = opponent_color;
        self.changeBoyfriendIcon(&player_icon, &player_character);
        self.changeOpponentIcon(&opponent_icon);
        self.reloadHealthBarColors();
        if let Some(screen) = loading {
            screen.draw("FINALIZING...", 0.96);
            next_frame().await;
        }

        // Psych countdown begins three seconds before the instrumental.
        // Notes use a negative song position so they are already travelling
        // toward the receptors while READY / SET / GO is on screen.
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.audioPlaybacks.clear();
        }
        self.songLoaded = true;
        self.songStarted = false;
        self.startedCountdown = false;
        self.inGameOver = false;
        self.lastHealthIconBeat = -1;
        self.iconP1.reset_rotation();
        self.iconP2.reset_rotation();
        self.countdownActive = false;
        self.countdownDelayElapsed = 0.0;
        self.countdownElapsed = 0.0;
        self.countdownLastStep = -1;
        self.songPosition = 0.0;
        self.paused = false;

        self.timeTxt.text = self.songName.clone();
        self.startSongHud();
        self.updateScoreText();

        self.loadStatus = if audioWarnings.is_empty() {
            format!(
                "Loaded: {} | {} notes | BPM {} | synchronized audio stems",
                self.songName,
                self.notes.len(),
                self.songBpm
            )
        } else {
            format!(
                "Chart loaded: {} | {} notes | {}",
                self.songName,
                self.notes.len(),
                audioWarnings.join("; ")
            )
        };

        let stage_status = self.stageWorld.as_ref().map_or_else(
            || "stage missing".to_string(),
            |stage| format!("{}: {} layers", stage.stage_name, stage.loaded_layers()),
        );
        let loaded_characters: Vec<&str> = [
            self.girlfriendCharacter.as_ref(),
            self.opponentCharacter.as_ref(),
            self.boyfriendCharacter.as_ref(),
        ]
        .into_iter()
        .flatten()
        .map(|character| character.name.as_str())
        .collect();
        self.loadStatus.push_str(&format!(
            " | camGame: {} | characters: {}/3 ({})",
            stage_status,
            loaded_characters.len(),
            loaded_characters.join(", ")
        ));

        let loaded_scripts = self.load_lua_scripts(chart_path, stage_name);
        if let Some(screen) = loading {
            self.preload_lua_video(&loaded_scripts, screen).await;
        }
        // Psych starts the countdown after `create()` and the song scripts are
        // loaded, so `onStartCountdown` can still cancel it.
        self.begin_countdown_sequence();
        Ok(())
    }

    pub fn applyClientPrefs(&mut self) {
        self.scriptShaderApi
            .set_shaders_enabled(self.ClientPrefs.data.shaders);
        let old_hits = self
            .ratingsData
            .iter()
            .map(|rating| (rating.name.clone(), rating.hits))
            .collect::<HashMap<_, _>>();
        self.ratingsData = Rating::loadDefault(&self.ClientPrefs.data);
        for rating in &mut self.ratingsData {
            rating.hits = old_hits.get(&rating.name).copied().unwrap_or(0);
        }
        // Rating images and quote lists can change with preferences/mods.
        self.popupTextures.clear();
        self.textPopups.clear();
        self.ratingQuotes = rating_quotes::load_rating_quotes(&self.ClientPrefs.data.rateNameStuff);
        if self.totalPlayed != 0 {
            self.ratingName =
                rating_quotes::rating_name_for_quotes(&self.ratingQuotes, self.ratingPercent);
            self.updateScoreText();
        }
        let base_safe_zone = (166.0 * (self.ClientPrefs.data.safeFrames / 10.0)).clamp(20.0, 400.0);
        self.playbackRate = self.ClientPrefs.data.songspeed.clamp(0.5, 3.0);
        self.safeZoneOffset = base_safe_zone * self.playbackRate;
        self.healthGain = self.ClientPrefs.data.healthgain;
        self.healthLoss = self.ClientPrefs.data.healthloss;
        self.instakillOnMiss = self.ClientPrefs.data.instakill;
        self.practiceMode = self.ClientPrefs.data.practice;
        // JS Engine forces botplay while ffmpegMode is on (`create()` does
        // `if (ffmpegMode) cpuControlled = true;`), so a render never depends
        // on the user hitting notes or on the Botplay preference. Online
        // matches are excluded because the classic renderer never runs there.
        self.cpuControlled = cpu_controlled_for_prefs(
            self.ClientPrefs.data.botplay,
            self.ClientPrefs.data.ffmpegMode,
            self.onlineMultiplayer,
        );
        self.showCombo = self.ClientPrefs.data.showCombo;
        self.showComboNum = self.ClientPrefs.data.showComboNum;
        self.showRating = self.ClientPrefs.data.showRating;
        self.scrollSpeedTween = None;
        self.songSpeed = psych_scroll_speed(
            self.chartSpeed,
            &self.ClientPrefs.data.scrolltype,
            self.ClientPrefs.data.scrollspeed,
        );
        #[cfg(not(target_arch = "wasm32"))]
        for playback in &self.audioPlaybacks {
            playback.set_rate(self.playbackRate);
        }
        self.healthBar.visible = !self.ClientPrefs.data.hideHud;
        self.healthBar.alpha = self.ClientPrefs.data.healthBarAlpha.clamp(0.0, 1.0);
        self.timeBar.visible = time_bar_shows_bar(&self.ClientPrefs.data.timeBarType);
        self.timeTxt.visible = time_bar_shows_text(&self.ClientPrefs.data.timeBarType);
        self.timeTxt.text = if time_bar_shows_song_name(&self.ClientPrefs.data.timeBarType) {
            self.songName.clone()
        } else {
            self.timeTxt.text.clone()
        };
        self.resizeNoteField();
        let filter = if self.ClientPrefs.data.antialiasing {
            FilterMode::Linear
        } else {
            FilterMode::Nearest
        };
        for texture in self
            .noteRgbTextures
            .iter()
            .chain(self.noteSplashRgbTextures.iter())
            .chain(self.noteSplashElectricRgbTextures.iter())
            .chain(self.noteColorTextures.iter())
            .chain(std::iter::once(&self.noteTexture).filter_map(Option::as_ref))
            .chain(std::iter::once(&self.noteSplashTexture).filter_map(Option::as_ref))
            .chain(std::iter::once(&self.noteSplashElectricTexture).filter_map(Option::as_ref))
        {
            texture.set_filter(filter);
        }
        self.update_hud(0.0);
    }

    pub fn resizeNoteField(&mut self) {
        self.camera.resize(CANVAS_WIDTH, CANVAS_HEIGHT);
        self.strumLineNotes.clear();
        for player in 0..2 {
            for lane in 0..4 {
                let mut strum = StrumNote::new(
                    lane,
                    player,
                    CANVAS_WIDTH,
                    CANVAS_HEIGHT,
                    self.ClientPrefs.data.downScroll,
                );
                strum.apply_layout_preferences(
                    CANVAS_WIDTH,
                    self.ClientPrefs.data.middleScroll,
                    self.ClientPrefs.data.opponentStrums,
                    self.ClientPrefs.data.opponentplay,
                );
                strum.apply_stage_scale(self.isPixelStage);
                self.defaultStrumPositions[player][lane] = [strum.x, strum.y];
                self.strumLineNotes.push(strum);
            }
        }
    }

    /// Psych HX adds Note.hitHealth * healthGain for every successful normal note.
    /// Its default Note.hitHealth is 0.02 and the default healthGain multiplier is 1.0.
    fn gain_note_health(&mut self, hit_health: f32) {
        self.health = psych_health_after_hit(
            self.health,
            hit_health,
            self.healthGain,
            self.healthBar.bounds.1,
        );

        // Mirror PlayState.set_health(): update the bar and icon frames immediately.
        if self.iconsAnimations && self.healthBar.enabled {
            if !self.ClientPrefs.data.smoothHealth {
                self.displayedHealth = self.health;
            }
            self.healthBar.updateValue(self.displayedHealth);
            self.update_health_icon_frames();
        }
    }

    fn register_misses(&mut self, count: usize, base_damage: f32) {
        self.register_misses_with_damage(count, base_damage * count as f32);
    }

    fn register_misses_with_damage(&mut self, count: usize, total_damage: f32) {
        if count == 0 {
            return;
        }

        let count_i32 = count.min(i32::MAX as usize) as i32;
        self.songMisses = self.songMisses.saturating_add(count_i32);
        self.songScore = self
            .songScore
            .saturating_sub(10_i32.saturating_mul(count_i32));
        self.totalPlayed = self.totalPlayed.saturating_add(count_i32);
        self.combo = 0;

        self.health = psych_health_after_miss(
            self.health,
            total_damage.max(0.0),
            self.healthLoss,
            self.instakillOnMiss,
            self.practiceMode,
        );

        if !self.ClientPrefs.data.smoothHealth {
            self.displayedHealth = self.health;
        }
        self.healthBar.updateValue(self.displayedHealth);
        self.update_health_icon_frames();
        self.RecalculateRating(true);
    }

    fn play_hitsound(&self) {
        let volume = self.ClientPrefs.data.hitsoundVolume.clamp(0.0, 1.0);
        if volume <= 0.0 {
            return;
        }

        if let Some(sound) = self.hitSound.as_ref() {
            play_sound(
                sound,
                PlaySoundParams {
                    looped: false,
                    volume,
                },
            );
        }
    }

    pub async fn hitNote(&mut self, lane: usize) {
        if !self.songLoaded
            || self.paused
            || self.inCutscene
            || (!self.countdownActive && !self.songStarted)
            || lane > 3
            || self
                .boyfriendCharacter
                .as_ref()
                .is_some_and(|character| character.stunned)
        {
            return;
        }

        let response = self.dispatch_script_callback_with_options(
            "onKeyPressPre",
            &[ScriptValue::Integer(lane as i64)],
            false,
        );
        if script_function_stop(&response) {
            return;
        }

        let opponent_play = self.ClientPrefs.data.opponentplay;
        let controlled_side = if opponent_play { 0 } else { 1 };

        if let Some(strum) = self
            .strumLineNotes
            .iter_mut()
            .find(|strum| strum.player == controlled_side && strum.noteData == lane)
        {
            // Key-down uses the normal press animation. A successful hit
            // switches it to confirm below, matching Psych's input flow.
            // Psych does not gate this animation behind Light Player Strums;
            // that option only hides the confirm animation on hits.
            strum.press(false, self.isPixelStage);
        }

        let bestNote = self
            .notes
            .iter()
            .enumerate()
            .filter(|(_, note)| {
                online_is_local_note(
                    note.mustPress,
                    self.onlineMultiplayer,
                    self.onlineRoleOpponent,
                ) && note.noteData == lane
                    && !note.wasGoodHit
                    && !note.missed
                    && (note.strumTime - (self.songPosition + self.ClientPrefs.data.noteOffset))
                        .abs()
                        <= self.safeZoneOffset
            })
            .min_by(|(_, first), (_, second)| {
                first
                    .lowPriority
                    .cmp(&second.lowPriority)
                    .then_with(|| first.strumTime.total_cmp(&second.strumTime))
            })
            .map(|(index, _)| index);

        let Some(index) = bestNote else {
            if self.ClientPrefs.data.ghostTapping {
                self.dispatch_script_callback("onGhostTap", &[ScriptValue::Integer(lane as i64)]);
            } else {
                self.dispatch_script_callback(
                    "noteMissPress",
                    &[ScriptValue::Integer(lane as i64)],
                );
                self.register_misses(1, 0.05);
            }
            self.dispatch_script_callback("onKeyPress", &[ScriptValue::Integer(lane as i64)]);
            return;
        };

        self.hit_note_index(index, false, true).await;
        self.dispatch_script_callback("onKeyPress", &[ScriptValue::Integer(lane as i64)]);
    }

    /// Psych's `keyReleased` input callback. The strum itself returns to
    /// static through the regular held-lane update.
    pub fn key_released(&mut self, lane: usize) {
        if !self.songLoaded
            || self.paused
            || (!self.countdownActive && !self.songStarted)
            || lane > 3
        {
            return;
        }
        let response = self.dispatch_script_callback_with_options(
            "onKeyReleasePre",
            &[ScriptValue::Integer(lane as i64)],
            false,
        );
        if script_function_stop(&response) {
            return;
        }
        self.dispatch_script_callback("onKeyRelease", &[ScriptValue::Integer(lane as i64)]);
    }

    /// Applies one already-selected player-side hit. Botplay calls this with
    /// note indices collected in the main note loop, matching the opponent
    /// autoplay path instead of rescanning every note per lane.
    async fn hit_note_index(&mut self, index: usize, defer_rating: bool, play_sound: bool) -> bool {
        let Some(note) = self.notes.get(index) else {
            return false;
        };
        let lane = note.noteData.min(3);
        let opponent_play = self.ClientPrefs.data.opponentplay;
        let controlled_side = if opponent_play { 0 } else { 1 };

        let light_strum = if self.cpuControlled {
            self.ClientPrefs.data.botLightStrum
        } else {
            self.ClientPrefs.data.playerLightStrum
        };

        let (
            strumTime,
            sustainLength,
            isSustainNote,
            noteType,
            animSuffix,
            gfNote,
            mustPress,
            noAnimation,
            noMissAnimation,
            hitCausesMiss,
            missHealth,
            hitHealth,
            noteSplashDisabled,
        ) = {
            let note = &self.notes[index];
            (
                note.strumTime,
                note.sustainLength,
                note.isSustainNote,
                note.noteType.clone(),
                note.animSuffix.clone(),
                note.gfNote,
                note.mustPress,
                note.noAnimation,
                note.noMissAnimation,
                note.hitCausesMiss,
                note.missHealth,
                note.hitHealth,
                note.noteSplashDisabled,
            )
        };

        if !self.ClientPrefs.data.noHitFuncs {
            let response = self.dispatch_script_callback_with_options(
                "goodNoteHitPre",
                &[
                    ScriptValue::Integer(index as i64),
                    ScriptValue::Integer(lane as i64),
                    ScriptValue::String(noteType.clone()),
                    ScriptValue::Boolean(isSustainNote),
                ],
                false,
            );
            if script_function_stop(&response) {
                return false;
            }
        }

        if light_strum
            && let Some(strum) = self
                .strumLineNotes
                .iter_mut()
                .find(|strum| strum.player == controlled_side && strum.noteData == lane)
        {
            strum.press(true, self.isPixelStage);
        }

        self.notes[index].wasGoodHit = true;
        self.notes[index].holding = sustainLength > 0.0;
        self.notes[index].sustainHitUntil = strumTime;

        if hitCausesMiss {
            if self.onlineMultiplayer {
                self.onlineEvents.push(serde_json::json!({
                    "type": "noteMiss",
                    "lane": lane,
                    "strumTime": strumTime,
                    "noteType": noteType,
                    "animSuffix": animSuffix,
                    "gfNote": gfNote
                }));
            }
            self.dispatch_script_callback(
                "noteMiss",
                &[
                    ScriptValue::Integer(index as i64),
                    ScriptValue::Integer(lane as i64),
                    ScriptValue::String(noteType.clone()),
                    ScriptValue::Boolean(isSustainNote),
                ],
            );
            self.register_misses_with_damage(1, missHealth);
            if !noMissAnimation {
                if noteType == "Hurt Note" {
                    let hurt_character = if opponent_play {
                        self.opponentCharacter.as_mut()
                    } else {
                        self.boyfriendCharacter.as_mut()
                    };
                    if let Some(character) = hurt_character {
                        if character.has_animation("hurt") {
                            character.play_special_animation("hurt", 0.6);
                        }
                    }
                }
                let character = if gfNote {
                    self.girlfriendCharacter.as_mut()
                } else if opponent_play {
                    self.opponentCharacter.as_mut()
                } else {
                    self.boyfriendCharacter.as_mut()
                };
                if let Some(character) = character {
                    character.sing_with_suffix(lane, true, &animSuffix);
                }
            }
            if opponent_play {
                self.iconP2.bump(1.12);
                self.iconP4.bump(1.12);
            } else {
                self.iconP1.bump(1.12);
                self.iconP3.bump(1.12);
            }
            if !noteSplashDisabled && sustainLength <= 0.0 {
                self.spawn_note_splash_with_style(
                    lane,
                    controlled_side,
                    noteType == "Hurt Note",
                    strumTime,
                    mustPress,
                );
            }
            return false;
        }

        if self.onlineMultiplayer {
            self.onlineEvents.push(serde_json::json!({
                "type": "noteHit",
                "lane": lane,
                "strumTime": strumTime,
                "sustainLength": sustainLength,
                "noteType": noteType,
                "animSuffix": animSuffix,
                "gfNote": gfNote,
                "noAnimation": noAnimation
            }));
        }
        // The hitsound belongs to a successful player note hit (including
        // Botplay), never to ghost taps, misses, or Hurt Notes.
        if play_sound {
            self.play_hitsound();
        }

        if sustainLength > 0.0 && !(self.cpuControlled && self.ClientPrefs.data.lessBotLag) {
            self.spawn_note_hold_cover(lane, controlled_side, strumTime);
        }

        if !noAnimation {
            let character = if gfNote {
                self.girlfriendCharacter.as_mut()
            } else if opponent_play {
                self.opponentCharacter.as_mut()
            } else {
                self.boyfriendCharacter.as_mut()
            };
            if let Some(character) = character {
                if noteType == "Hey!" {
                    let special = if gfNote { "cheer" } else { "hey" };
                    // Hey! is a special animation, so do not start a sing
                    // animation first. Fall back to sing only if it is missing.
                    if !character.play_special_animation(special, 0.6) {
                        character.sing_with_suffix(lane, false, &animSuffix);
                    }
                } else {
                    character.sing_with_suffix(lane, false, &animSuffix);
                }
            }
        }

        // Psych enables rhythmic camera zoom on BF hits (except Tutorial).
        self.camera.good_note_hit(&self.songName);

        self.gain_note_health(hitHealth);

        self.combo += 1;
        self.maxCombo = self.maxCombo.max(self.combo);
        if sustainLength <= 0.0 {
            // JS Engine stores hits in npsMap keyed by round(songPosition).
            self.npsWindow.push(self.songPosition.round());
        }
        if opponent_play {
            self.iconP2.bump(1.15);
            self.iconP4.bump(1.15);
        } else {
            self.iconP1.bump(1.15);
            self.iconP3.bump(1.15);
        }
        if !self.ClientPrefs.data.noHitFuncs {
            self.dispatch_script_callback(
                "goodNoteHit",
                &[
                    ScriptValue::Integer(index as i64),
                    ScriptValue::Integer(lane as i64),
                    ScriptValue::String(noteType.clone()),
                    ScriptValue::Boolean(isSustainNote),
                ],
            );
        }
        self.pop_up_score(
            strumTime,
            false,
            defer_rating,
            self.cpuControlled && self.ClientPrefs.data.lessBotLag,
        )
        .await;
        if self.lastJudgementNoteSplash && !noteSplashDisabled {
            self.spawn_note_splash(lane, controlled_side, strumTime, mustPress);
        }
        true
    }

    pub fn take_online_events(&mut self) -> Vec<serde_json::Value> {
        std::mem::take(&mut self.onlineEvents)
    }
    /// Applies one note event from the other player to this client's opponent side.
    /// Notes are matched by lane and chart timestamp so both clients use the same chart.
    pub fn apply_online_remote_event(&mut self, envelope: &serde_json::Value) {
        if !self.onlineMultiplayer {
            return;
        }
        let Some(packet) = envelope.get("packet") else {
            return;
        };
        let Some(kind) = packet.get("type").and_then(serde_json::Value::as_str) else {
            return;
        };
        if kind != "noteHit" && kind != "noteMiss" {
            return;
        }
        let lane = packet
            .get("lane")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
            .min(3) as usize;
        let strum_time = packet
            .get("strumTime")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(self.songPosition as f64) as f32;
        let sustain_length = packet
            .get("sustainLength")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0) as f32;
        let note_type = packet
            .get("noteType")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let anim_suffix = packet
            .get("animSuffix")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let gf_note = packet
            .get("gfNote")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let no_animation = packet
            .get("noAnimation")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        if !strum_time.is_finite() {
            return;
        }
        // Host controls BF notes (mustPress=true); guest controls Dad notes
        // (mustPress=false). This client receives the opposite chart side.
        let role_opponent = self.onlineRoleOpponent;
        let matching_note = self
            .notes
            .iter()
            .enumerate()
            .filter(|(_, note)| {
                note.mustPress == role_opponent
                    && note.noteData.min(3) == lane
                    && !note.missed
                    && (note.strumTime - strum_time).abs() <= 2.0
            })
            .min_by(|(_, left), (_, right)| {
                (left.strumTime - strum_time)
                    .abs()
                    .total_cmp(&(right.strumTime - strum_time).abs())
            })
            .map(|(index, _)| index);
        let Some(index) = matching_note else {
            return;
        };
        let opponent_play = self.ClientPrefs.data.opponentplay;
        let local_side = if role_opponent { 0 } else { 1 };
        // One Lane mirrors Psych Online: every player's chart notes and
        // remote strum feedback use the same BF or Dad receptor row.
        let remote_side = if self.onlineOneLaneMode {
            local_side
        } else {
            1 - local_side
        };
        let (
            chart_note_type,
            chart_anim_suffix,
            chart_gf_note,
            chart_no_animation,
            chart_must_press,
        ) = {
            let note = &self.notes[index];
            (
                note.noteType.clone(),
                note.animSuffix.clone(),
                note.gfNote,
                note.noAnimation,
                note.mustPress,
            )
        };
        let note_type = if note_type.is_empty() {
            chart_note_type.as_str()
        } else {
            note_type
        };
        let anim_suffix = if anim_suffix.is_empty() {
            chart_anim_suffix.as_str()
        } else {
            anim_suffix
        };
        let gf_note = gf_note || chart_gf_note;
        let no_animation = no_animation || chart_no_animation;
        if kind == "noteMiss" {
            self.notes[index].missed = true;
            if note_type == "Hurt Note" {
                let character = if opponent_play {
                    self.boyfriendCharacter.as_mut()
                } else {
                    self.opponentCharacter.as_mut()
                };
                if let Some(character) = character {
                    if character.has_animation("hurt") {
                        character.play_special_animation("hurt", 0.6);
                    }
                }
            }
            if !no_animation {
                let character = if gf_note {
                    self.girlfriendCharacter.as_mut()
                } else if opponent_play {
                    self.boyfriendCharacter.as_mut()
                } else {
                    self.opponentCharacter.as_mut()
                };
                if let Some(character) = character {
                    character.sing_with_suffix(lane, true, anim_suffix);
                }
            }
            if let Some(strum) = self
                .strumLineNotes
                .iter_mut()
                .find(|strum| strum.player == remote_side && strum.noteData == lane)
            {
                strum.press(false, self.isPixelStage);
            }
            return;
        }
        if self.notes[index].wasGoodHit {
            return;
        }
        self.notes[index].wasGoodHit = true;
        self.notes[index].holding = sustain_length > 0.0;
        self.notes[index].sustainHitUntil = strum_time;
        if sustain_length > 0.0 {
            self.spawn_note_hold_cover(lane, remote_side, strum_time);
        }
        self.camera.opponent_note_hit(&self.songName);
        if !no_animation {
            let character = if gf_note {
                self.girlfriendCharacter.as_mut()
            } else if opponent_play {
                self.boyfriendCharacter.as_mut()
            } else {
                self.opponentCharacter.as_mut()
            };
            if let Some(character) = character {
                if note_type == "Hey!" {
                    let special = if gf_note { "cheer" } else { "hey" };
                    if !character.play_special_animation(special, 0.6) {
                        character.sing_with_suffix(lane, false, anim_suffix);
                    }
                } else {
                    character.sing_with_suffix(lane, false, anim_suffix);
                }
            }
        }
        if self.ClientPrefs.data.opponentLightStrum
            && let Some(strum) = self
                .strumLineNotes
                .iter_mut()
                .find(|strum| strum.player == remote_side && strum.noteData == lane)
        {
            strum.press(true, self.isPixelStage);
        }
        if sustain_length <= 0.0 {
            self.spawn_note_splash_with_style(
                lane,
                remote_side,
                note_type == "Hurt Note",
                strum_time,
                chart_must_press,
            );
        }
    }
    fn note_color_character(&self, must_press: bool, gf_note: bool) -> [u8; 3] {
        // JS Engine reads the health color array of the character that owns
        // the note. Rust has no GF health color yet, so GF notes fall back to
        // the opponent color (whose default is also red).
        if gf_note || !must_press {
            self.dadHealthColorArray
        } else {
            self.boyfriendHealthColorArray
        }
    }

    fn note_style_tint(
        &self,
        style: NoteColorStyle,
        note_time: f32,
        must_press: bool,
        gf_note: bool,
    ) -> Color {
        style.main_color(
            note_time,
            self.songBaseBpm,
            &self.bpmChanges,
            self.ClientPrefs.data.rainbowTime,
            self.crochet,
            self.note_color_character(must_press, gf_note),
        )
    }

    fn spawn_note_splash(&mut self, lane: usize, player: usize, note_time: f32, must_press: bool) {
        self.spawn_note_splash_with_style(lane, player, false, note_time, must_press);
    }

    fn spawn_note_splash_with_style(
        &mut self,
        lane: usize,
        player: usize,
        electric: bool,
        note_time: f32,
        must_press: bool,
    ) {
        if !self.ClientPrefs.data.noteSplashes {
            return;
        }
        let lane = lane.min(3);
        let player = player.min(1);
        if player == automatic_strum_side(self.ClientPrefs.data.opponentplay)
            && !self.ClientPrefs.data.oppNoteSplashes
        {
            return;
        }
        if is_hidden_opponent_effect(
            self.onlineMultiplayer,
            self.ClientPrefs.data.opponentStrums,
            self.ClientPrefs.data.opponentplay,
            player,
        ) {
            return;
        }
        let assets_available = if electric {
            self.noteSplashElectricTexture.is_some() && self.noteSplashElectricAtlas.is_some()
        } else {
            self.noteSplashTexture.is_some() && self.noteSplashAtlas.is_some()
        };
        if !assets_available {
            return;
        }

        let variant = self.nextSplashVariant.clamp(1, 2);
        self.nextSplashVariant = if variant == 1 { 2 } else { 1 };
        let mut splash = NoteSplash::new(
            lane,
            player,
            variant,
            self.ClientPrefs.data.splashAlpha,
            &self.ClientPrefs.data.splashSkin,
        );
        splash.set_electric(electric);
        let style = NoteColorStyle::from_value(&self.ClientPrefs.data.noteColorStyle);
        if !style.is_normal() && !self.disableNoteRGB {
            splash.set_tint(self.note_style_tint(style, note_time, must_press, false));
            if style == NoteColorStyle::QuantBased {
                let index = note_color::quant_index(note_time, self.songBaseBpm, &self.bpmChanges);
                if let Some(slot) = self.noteColorTextures.quant_slots[index] {
                    splash.style_slot = slot;
                }
            }
        }
        let limit = self.ClientPrefs.data.splashLimit;
        trim_receptor_effects(&mut self.noteSplashes, limit, |splash| {
            splash.player == player && splash.lane == lane
        });
        self.noteSplashes.push(splash);
    }

    fn spawn_note_hold_cover(&mut self, lane: usize, player: usize, strum_time: f32) {
        let lane = lane.min(3);
        let player = player.min(1);
        if is_hidden_opponent_effect(
            self.onlineMultiplayer,
            self.ClientPrefs.data.opponentStrums,
            self.ClientPrefs.data.opponentplay,
            player,
        ) {
            return;
        }
        if self.noteHoldCoverAssets.is_none() {
            return;
        }
        // Prevent duplicate covers if a chart note is processed twice.
        let already_active = self.noteHoldCovers.iter().any(|cover| {
            cover.player == player
                && cover.lane == lane
                && (cover.strum_time - strum_time).abs() < 0.01
                && !cover.is_finished()
        });
        if !already_active {
            let limit = self.ClientPrefs.data.sustainSplashLimit;
            let is_pixel = self.isPixelStage;
            trim_receptor_effects(&mut self.noteHoldCovers, limit, |cover| {
                cover.player == player && cover.lane == lane
            });
            self.noteHoldCovers
                .push(NoteHoldCover::new(lane, player, strum_time, is_pixel));
        }
    }

    /// Keep each cover attached to its parent sustain and mirror FunkinCrew's
    /// cleanup rules: dropped holds cancel; player completion plays End;
    /// opponent completion removes the cover without the End animation.
    fn update_note_hold_covers(&mut self, elapsed: f32) {
        let cover_status: Vec<Option<(bool, bool)>> = self
            .noteHoldCovers
            .iter()
            .map(|cover| {
                if cover.is_ending() {
                    return Some((false, false));
                }
                self.notes
                    .iter()
                    .find(|note| {
                        note.noteData.min(3) == cover.lane
                            && online_note_strum_side(
                                note.mustPress,
                                self.ClientPrefs.data.opponentplay,
                                self.onlineMultiplayer,
                                self.onlineRoleOpponent,
                                self.onlineOneLaneMode,
                            ) == cover.player
                            && (note.strumTime - cover.strum_time).abs() < 0.01
                    })
                    .map(|note| {
                        (
                            note.sustainBroken || note.missed,
                            self.songPosition >= note.sustainEndTime(),
                        )
                    })
            })
            .collect();

        if let Some(assets) = self.noteHoldCoverAssets.as_ref() {
            for (cover, status) in self.noteHoldCovers.iter_mut().zip(cover_status) {
                if !cover.is_ending() {
                    match status {
                        Some((true, _)) | None => cover.cancel(),
                        Some((false, true)) => cover.finish(),
                        Some((false, false)) => {}
                    }
                }
                cover.update(elapsed, assets);
            }
        } else {
            self.noteHoldCovers.clear();
        }

        self.noteHoldCovers.retain(|cover| !cover.is_finished());
    }

    async fn handle_camera_event(&mut self, event: &ChartEvent) {
        // Unknown names intentionally fall through without changing gameplay.
        match event.name.trim().to_ascii_lowercase().as_str() {
            "camera follow pos" => {
                if event.value1.trim().is_empty() && event.value2.trim().is_empty() {
                    self.camera.clear_forced_position();
                } else {
                    let x = parse_event_number(&event.value1).unwrap_or(0.0);
                    let y = parse_event_number(&event.value2).unwrap_or(0.0);
                    self.camera.set_forced_position(x, y);
                }
            }
            "add camera zoom" => {
                self.camera.add_camera_zoom(
                    &event.value1,
                    &event.value2,
                    self.ClientPrefs.data.camZooms,
                );
            }
            "hey!" => {
                let target = match event.value1.trim().to_ascii_lowercase().as_str() {
                    "bf" | "boyfriend" | "0" => 0,
                    "gf" | "girlfriend" | "1" => 1,
                    _ => 2,
                };
                let duration = parse_event_number(&event.value2)
                    .filter(|value| *value > 0.0)
                    .unwrap_or(0.6);
                if target == 0 || target == 2 {
                    if let Some(character) = self.boyfriendCharacter.as_mut() {
                        character.play_special_animation("hey", duration);
                    }
                }
                if target == 1 || target == 2 {
                    if let Some(character) = self.girlfriendCharacter.as_mut() {
                        character.play_special_animation("cheer", duration);
                    }
                }
            }
            "set gf speed" => {
                let speed = parse_event_number(&event.value1)
                    .map(|value| value.round().max(1.0) as u32)
                    .unwrap_or(1);
                self.gfSpeed = speed.max(1);
                if let Some(girlfriend) = self.girlfriendCharacter.as_mut() {
                    girlfriend.dance_every_num_beats = self.gfSpeed;
                }
            }
            "play animation" => {
                let animation = event.value1.trim();
                if !animation.is_empty() {
                    let target = match event.value2.trim().to_ascii_lowercase().as_str() {
                        "bf" | "boyfriend" | "1" => 0,
                        "gf" | "girlfriend" | "2" => 2,
                        "dad" | "opponent" | "" | "0" => 1,
                        other => match other.parse::<usize>().ok() {
                            Some(1) => 0,
                            Some(2) => 2,
                            _ => 1,
                        },
                    };
                    let character = match target {
                        0 => self.boyfriendCharacter.as_mut(),
                        2 => self.girlfriendCharacter.as_mut(),
                        _ => self.opponentCharacter.as_mut(),
                    };
                    if let Some(character) = character {
                        character.play_script_animation(animation);
                    }
                }
            }
            "alt idle animation" => {
                let target = match event.value1.trim().to_ascii_lowercase().as_str() {
                    "bf" | "boyfriend" | "1" => 0,
                    "gf" | "girlfriend" | "2" => 2,
                    "dad" | "opponent" | "" | "0" => 1,
                    other => match other.parse::<usize>().ok() {
                        Some(1) => 0,
                        Some(2) => 2,
                        _ => 1,
                    },
                };
                let character = match target {
                    0 => self.boyfriendCharacter.as_mut(),
                    2 => self.girlfriendCharacter.as_mut(),
                    _ => self.opponentCharacter.as_mut(),
                };
                if let Some(character) = character {
                    character.set_idle_suffix(event.value2.trim());
                }
            }
            "screen shake" => {
                let (game_duration, game_intensity) = parse_screen_shake_pair(&event.value1);
                let (hud_duration, hud_intensity) = parse_screen_shake_pair(&event.value2);
                self.camera.screen_shake(
                    game_duration,
                    game_intensity,
                    hud_duration,
                    hud_intensity,
                );
            }
            "change character" => {
                self.change_character(&event.value1, &event.value2).await;
            }
            "change scroll speed" => {
                self.change_scroll_speed(&event.value1, &event.value2);
            }
            "set property" => {
                self.handle_set_property(&event.value1, &event.value2);
            }
            "play sound" => {
                self.play_event_sound(&event.value1, &event.value2).await;
            }
            _ => {}
        }
        self.dispatch_script_callback(
            "onEvent",
            &[
                ScriptValue::String(event.name.clone()),
                ScriptValue::String(event.value1.clone()),
                ScriptValue::String(event.value2.clone()),
                ScriptValue::Number(event.strumTime as f64),
            ],
        );
    }

    fn change_scroll_speed(&mut self, multiplier_text: &str, duration_text: &str) {
        // Psych deliberately ignores this event in constant scroll-speed mode.
        if self
            .ClientPrefs
            .data
            .scrolltype
            .eq_ignore_ascii_case("constant")
        {
            return;
        }

        let multiplier = parse_event_number(multiplier_text).unwrap_or(1.0);
        let target = self.chartSpeed * self.ClientPrefs.data.scrollspeed * multiplier;
        if !target.is_finite() {
            return;
        }
        let target = target.max(0.01);
        let duration = parse_event_number(duration_text).unwrap_or(0.0).max(0.0);

        if duration <= 0.0 {
            self.songSpeed = target;
            self.scrollSpeedTween = None;
        } else {
            self.scrollSpeedTween = Some(ScrollSpeedTween {
                start: self.songSpeed,
                target,
                duration,
                elapsed: 0.0,
            });
        }
    }

    fn update_scroll_speed_tween(&mut self, elapsed: f32) {
        let Some(mut tween) = self.scrollSpeedTween.take() else {
            return;
        };
        tween.elapsed += elapsed.max(0.0) * self.playbackRate.max(0.0);
        let progress = (tween.elapsed / tween.duration.max(0.001)).clamp(0.0, 1.0);
        // Psych's Change Scroll Speed tween uses linear interpolation.
        self.songSpeed = tween.start + (tween.target - tween.start) * progress;
        if progress >= 1.0 {
            self.songSpeed = tween.target;
        } else {
            self.scrollSpeedTween = Some(tween);
        }
    }

    async fn change_character(&mut self, role_text: &str, character_id: &str) {
        let character_id = character_id.trim();
        if character_id.is_empty() {
            return;
        }

        let role = match role_text.trim().to_ascii_lowercase().as_str() {
            "gf" | "girlfriend" => 2,
            "dad" | "opponent" => 1,
            "bf" | "boyfriend" | "player" => 0,
            other => other.parse::<usize>().unwrap_or(0).min(2),
        };

        let (position, scroll_factor) = self.character_placement(role as u8, character_id);
        let preloaded = self
            .preloadedCharacters
            .get(&(role as u8, character_id.to_string()))
            .cloned();
        let mut character = if let Some(character) = preloaded {
            character
        } else {
            let Some(character) = CharacterSprite::load(
                character_id,
                position,
                role == 0,
                scroll_factor,
                self.ClientPrefs.data.antialiasing,
            )
            .await
            else {
                // Missing character assets are ignored rather than replacing
                // the currently visible character with an invalid fallback.
                return;
            };
            character
        };
        if role == 2 {
            character.dance_every_num_beats = self.gfSpeed.max(1);
        }

        let (new_icon, new_color) = match role {
            0 => {
                let result = (character.health_icon.clone(), character.health_color);
                self.boyfriendCharacter = Some(character);
                result
            }
            1 => {
                let result = (character.health_icon.clone(), character.health_color);
                self.opponentCharacter = Some(character);
                result
            }
            _ => {
                self.girlfriendCharacter = Some(character);
                (String::new(), [0, 0, 0])
            }
        };

        self.camera.set_character_data(role, character_id);
        match role {
            0 => {
                self.boyfriendHealthColorArray = new_color;
                self.changeBoyfriendIcon(&new_icon, character_id);
            }
            1 => {
                self.dadHealthColorArray = new_color;
                self.changeOpponentIcon(&new_icon);
            }
            _ => {}
        }
        self.reloadHealthBarColors();
    }

    async fn play_event_sound(&mut self, sound_name: &str, volume_text: &str) {
        let sound_name = sound_name.trim();
        if sound_name.is_empty() {
            return;
        }

        let cache_key = sound_name.to_string();
        if !self.eventSounds.contains_key(&cache_key) {
            let normalized = sound_name.replace('\\', "/");
            let base_path = if normalized.to_ascii_lowercase().starts_with("assets/") {
                normalized
            } else {
                format!("assets/sounds/{normalized}")
            };
            let has_extension = Path::new(&base_path)
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some();
            let candidates = if has_extension {
                vec![base_path]
            } else {
                vec![
                    format!("{base_path}.ogg"),
                    format!("{base_path}.wav"),
                    format!("{base_path}.mp3"),
                ]
            };

            for path in candidates {
                if let Ok(sound) = mod_support::load_sound(&path).await {
                    self.eventSounds.insert(cache_key.clone(), sound);
                    break;
                }
            }
        }

        let volume = parse_event_number(volume_text)
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        if let Some(sound) = self.eventSounds.get(&cache_key) {
            play_sound(
                sound,
                PlaySoundParams {
                    looped: false,
                    volume,
                },
            );
        }
    }

    fn handle_set_property(&mut self, property_text: &str, value_text: &str) {
        let property = property_text.trim().to_ascii_lowercase();
        let value = value_text.trim();
        let number = parse_event_number(value);
        let boolean = parse_event_bool(value);

        if let Some((owner, member)) = property.split_once('.') {
            let role = match owner {
                "boyfriend" | "bf" => Some(0),
                "dad" | "opponent" => Some(1),
                "gf" | "girlfriend" => Some(2),
                _ => None,
            };
            if let Some(role) = role {
                self.set_character_property(role, member, number, boolean);
                return;
            }

            match (owner, member) {
                ("camgame", "zoom") => {
                    if let Some(value) = number {
                        self.camera.zoom = value.max(0.001);
                    }
                }
                ("camhud", "zoom") => {
                    if let Some(value) = number {
                        self.camera.hudZoom = value.max(0.001);
                    }
                }
                ("camfollow", "x") => {
                    if let Some(value) = number {
                        self.camera.followTarget.x = value;
                        self.camera.forcedPosition = true;
                    }
                }
                ("camfollow", "y") => {
                    if let Some(value) = number {
                        self.camera.followTarget.y = value;
                        self.camera.forcedPosition = true;
                    }
                }
                _ => {}
            }
            return;
        }

        match property.as_str() {
            "defaultcamzoom" => {
                if let Some(value) = number {
                    self.camera.set_default_zoom(value);
                }
            }
            "cameraspeed" => {
                if let Some(value) = number {
                    self.camera.set_camera_speed(value);
                }
            }
            "camzoomingmult" => {
                if let Some(value) = number {
                    self.camera.camZoomingMult = value;
                }
            }
            "camzoomingdecay" => {
                if let Some(value) = number {
                    self.camera.camZoomingDecay = value.max(0.0);
                }
            }
            "camzooming" => {
                if let Some(value) = boolean {
                    self.camera.set_zooming(value);
                }
            }
            "songspeed" => {
                if let Some(value) = number {
                    self.songSpeed = value.max(0.01);
                    self.scrollSpeedTween = None;
                }
            }
            "health" => {
                if let Some(value) = number {
                    self.health = value;
                }
            }
            "gfspeed" => {
                if let Some(value) = number {
                    self.gfSpeed = value.round().max(1.0) as u32;
                    if let Some(girlfriend) = self.girlfriendCharacter.as_mut() {
                        girlfriend.dance_every_num_beats = self.gfSpeed;
                    }
                }
            }
            _ => {}
        }
    }

    fn set_character_property(
        &mut self,
        role: usize,
        member: &str,
        number: Option<f32>,
        boolean: Option<bool>,
    ) {
        let focused = matches!(
            (role, self.camera.focus),
            (0, crate::objects::game_camera::CameraFocus::Boyfriend)
                | (1, crate::objects::game_camera::CameraFocus::Opponent)
                | (2, crate::objects::game_camera::CameraFocus::Girlfriend)
        );

        match member {
            "x" | "y" => {
                let Some(value) = number else {
                    return;
                };
                let character = match role {
                    0 => self.boyfriendCharacter.as_mut(),
                    1 => self.opponentCharacter.as_mut(),
                    _ => self.girlfriendCharacter.as_mut(),
                };
                if let Some(character) = character {
                    let delta = if member == "x" {
                        let delta = value - character.world_position.x;
                        character.world_position.x = value;
                        delta
                    } else {
                        let delta = value - character.world_position.y;
                        character.world_position.y = value;
                        delta
                    };
                    if focused {
                        if member == "x" {
                            self.camera.followTarget.x += delta;
                        } else {
                            self.camera.followTarget.y += delta;
                        }
                    }
                }
            }
            "alpha" => {
                if let Some(value) = number {
                    let character = match role {
                        0 => self.boyfriendCharacter.as_mut(),
                        1 => self.opponentCharacter.as_mut(),
                        _ => self.girlfriendCharacter.as_mut(),
                    };
                    if let Some(character) = character {
                        character.alpha = value.clamp(0.0, 1.0);
                    }
                }
            }
            "visible" => {
                if let Some(value) = boolean {
                    let character = match role {
                        0 => self.boyfriendCharacter.as_mut(),
                        1 => self.opponentCharacter.as_mut(),
                        _ => self.girlfriendCharacter.as_mut(),
                    };
                    if let Some(character) = character {
                        character.visible = value;
                    }
                }
            }
            _ => {}
        }
    }

    fn start_song_audio(&mut self) {
        if self.songStarted {
            return;
        }

        // The fourth stock countdown sound is played on the same frame as
        // the stems are queued, marking the exact song start.
        self.countdownAssets.play_tick(self.isPixelStage, 3);

        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut synchronizedTracks: Vec<&Sound> = Vec::with_capacity(3);
            if let Some(sound) = self.instrumental.as_ref() {
                synchronizedTracks.push(sound);
            }
            if let Some(sound) = self.vocals.as_ref() {
                synchronizedTracks.push(sound);
            }
            if let Some(sound) = self.opponentVocals.as_ref() {
                synchronizedTracks.push(sound);
            }
            self.audioPlaybacks = play_sounds_synced(&synchronizedTracks);
            for playback in &self.audioPlaybacks {
                playback.set_rate(self.playbackRate);
            }
            self.apply_song_audio_volume();
        }

        #[cfg(target_arch = "wasm32")]
        {
            if let Some(sound) = self.instrumental.as_ref() {
                play_sound(
                    sound,
                    macroquad::audio::PlaySoundParams {
                        looped: false,
                        volume: 1.0,
                    },
                );
            }
            if let Some(sound) = self.vocals.as_ref() {
                play_sound(
                    sound,
                    macroquad::audio::PlaySoundParams {
                        looped: false,
                        volume: 1.0,
                    },
                );
            }
            if let Some(sound) = self.opponentVocals.as_ref() {
                play_sound(
                    sound,
                    macroquad::audio::PlaySoundParams {
                        looped: false,
                        volume: 1.0,
                    },
                );
            }
        }

        self.songPosition = 0.0;
        self.songStarted = true;
        // Psych's last countdown tick lands on the song start, right before
        // onSongStart.
        self.dispatch_script_callback("onCountdownTick", &[ScriptValue::Integer(4)]);
        // Psych dispatches onSongStart immediately after the instrumental begins.
        // Mod videos and other song-start hooks depend on this callback.
        self.dispatch_script_callback("onSongStart", &[]);
    }

    pub fn draw_countdown(&self) {
        if !self.countdownActive || self.countdownDelayElapsed < COUNTDOWN_PRE_DELAY_SECONDS {
            return;
        }

        let tick = countdown_tick(self.countdownElapsed, self.crochet, self.playbackRate);
        let beat_progress =
            countdown_beat_progress(self.countdownElapsed, self.crochet, self.playbackRate);
        self.begin_hud_camera();
        self.countdownAssets
            .draw(self.isPixelStage, tick, beat_progress);
    }

    pub fn set_lua_gamepad_input(&self, input: GamepadInput) {
        self.scriptInputApi.set_gamepad_input(input);
    }

    pub async fn update_note_system(&mut self, elapsed: f32, heldLanes: [bool; 4]) {
        if !self.songLoaded || self.paused {
            return;
        }

        self.camera
            .update(elapsed, self.playbackRate, self.paused, false);

        for splash in &mut self.noteSplashes {
            splash.update(elapsed);
        }
        let normal_atlas = self.noteSplashAtlas.as_ref();
        let electric_atlas = self.noteSplashElectricAtlas.as_ref();
        self.noteSplashes.retain(|splash| {
            let atlas = if splash.electric {
                electric_atlas
            } else {
                normal_atlas
            };
            atlas.is_some_and(|atlas| !splash.is_finished(atlas))
        });

        if self.countdownActive {
            // Let the chart travel for three seconds without showing or
            // sounding the countdown. The musical count-in starts afterwards.
            let frame_elapsed = elapsed.max(0.0);
            let delay_remaining =
                (COUNTDOWN_PRE_DELAY_SECONDS - self.countdownDelayElapsed).max(0.0);
            let delay_elapsed = frame_elapsed.min(delay_remaining);
            self.countdownDelayElapsed =
                (self.countdownDelayElapsed + delay_elapsed).min(COUNTDOWN_PRE_DELAY_SECONDS);

            // If a frame crosses the delay boundary, carry the leftover time
            // into the count-in rather than shifting its beat alignment.
            let count_in_elapsed = (frame_elapsed - delay_elapsed).max(0.0);
            if self.countdownDelayElapsed >= COUNTDOWN_PRE_DELAY_SECONDS {
                let count_in_duration = countdown_duration_seconds(self.crochet, self.playbackRate);
                self.countdownElapsed =
                    (self.countdownElapsed + count_in_elapsed).min(count_in_duration);

                let countdown_step =
                    countdown_tick(self.countdownElapsed, self.crochet, self.playbackRate);
                if countdown_step as i32 != self.countdownLastStep {
                    self.countdownAssets
                        .play_tick(self.isPixelStage, countdown_step);
                    self.countdownLastStep = countdown_step as i32;
                    self.dispatch_script_callback(
                        "onCountdownTick",
                        &[ScriptValue::Integer(countdown_step as i64 + 1)],
                    );
                }
            }

            self.songPosition = countdown_song_position(
                self.countdownDelayElapsed,
                self.countdownElapsed,
                self.crochet,
                self.playbackRate,
            );
            self.sync_lua_sound_states();
            self.update_script_globals(-1);
            self.dispatch_script_callback(
                "onUpdate",
                &[ScriptValue::Number(elapsed.max(0.0) as f64)],
            );
            self.process_pending_lua_events().await;
            self.process_pending_lua_sounds().await;

            // Keep notes flowing during both the hidden 3-second lead-in and
            // the beat-synced count-in, without judging, autoplaying or missing.
            let down_scroll = self.ClientPrefs.data.downScroll;
            let strum_y = if down_scroll {
                CANVAS_HEIGHT - 150.0
            } else {
                50.0
            };
            let song_position = self.songPosition;
            let safe_zone = self.safeZoneOffset;
            let song_speed = self.songSpeed;
            let opponent_strums = self.ClientPrefs.data.opponentStrums;
            let receptor_x = strum_x_lookup(&self.strumLineNotes);
            let visible_range = visible_note_range(
                &self.notes,
                self.notesCanUseTimeCulling,
                song_position,
                song_speed,
                down_scroll,
                strum_y,
                self.camera.hudShakeOffset.y + self.camera.scriptHudOffset.y,
                self.camera.hudZoom,
                self.camera.hudAngle,
                self.maxNoteSustainLength,
            );
            for note in &mut self.notes[visible_range] {
                note.updateTiming(song_position, safe_zone);
                let side = online_note_strum_side(
                    note.mustPress,
                    self.ClientPrefs.data.opponentplay,
                    self.onlineMultiplayer,
                    self.onlineRoleOpponent,
                    self.onlineOneLaneMode,
                );
                if let Some(x) = receptor_x[side][note.noteData.min(3)] {
                    note.x = x;
                }
                if !self.onlineMultiplayer && !note.mustPress && !opponent_strums {
                    note.alpha = 0.0;
                }
                note.y = note.screenY(song_position, strum_y, song_speed, down_scroll);
            }

            let count_in_duration = countdown_duration_seconds(self.crochet, self.playbackRate);
            if self.countdownDelayElapsed >= COUNTDOWN_PRE_DELAY_SECONDS
                && self.countdownElapsed >= count_in_duration
            {
                self.countdownActive = false;
                self.songPosition = 0.0;
                self.start_song_audio();
            }
            self.dispatch_script_callback(
                "onUpdatePost",
                &[ScriptValue::Number(elapsed.max(0.0) as f64)],
            );
            self.process_pending_lua_events().await;
            return;
        }

        if !self.songStarted {
            return;
        }

        #[cfg(not(target_arch = "wasm32"))]
        if let Some(clock) = self.audioPlaybacks.first() {
            // The instrumental clock is authoritative for song completion.
            // Chart section lengths are only an estimate and can differ from
            // the actual encoded audio duration. Keep reading the duration
            // even while rendering, where the position itself is fixed-step.
            let audio_length_ms = (clock.duration_seconds() * 1000.0) as f32;
            if audio_length_ms.is_finite() && audio_length_ms > 0.0 {
                self.songLength = audio_length_ms;
            }
        }

        if let Some(step) = self.renderStepSeconds {
            // Classic rendering advances the song by one fixed simulation
            // step per captured frame. Real time (and the muted audio clock)
            // must not decide how far the chart moves.
            self.songPosition += step * 1000.0 * self.playbackRate.max(0.0);
        } else {
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(clock) = self.audioPlaybacks.first() {
                self.songPosition = (clock.position_seconds() * 1000.0) as f32;
            } else {
                self.songPosition += elapsed * 1000.0 * self.playbackRate.max(0.0);
            }
            #[cfg(target_arch = "wasm32")]
            {
                self.songPosition += elapsed * 1000.0 * self.playbackRate.max(0.0);
            }
        }

        while self.currentCameraEvent < self.cameraEvents.len()
            && self.cameraEvents[self.currentCameraEvent].strumTime <= self.songPosition
        {
            let event = self.cameraEvents[self.currentCameraEvent].clone();
            self.currentCameraEvent += 1;
            self.handle_camera_event(&event).await;
            self.process_pending_lua_events().await;
        }
        self.process_pending_lua_events().await;
        self.update_scroll_speed_tween(elapsed);

        for change in &self.bpmChanges {
            if change.songTime <= self.songPosition {
                self.songBpm = change.bpm;
            } else {
                break;
            }
        }
        if let Some(bpm) = self.scriptBpmOverride {
            self.songBpm = bpm;
        }
        self.crochet = Conductor::calculateCrochet(self.songBpm);
        self.stepCrochet = self.crochet / 4.0;

        let current_script_step =
            psych_step_at_position(self.songPosition, self.songBaseBpm, &self.bpmChanges);
        self.sync_lua_sound_states();
        self.update_script_globals(current_script_step);
        self.dispatch_script_callback("onUpdate", &[ScriptValue::Number(elapsed.max(0.0) as f64)]);
        self.process_pending_lua_events().await;

        let next_script_step = self.scriptLastStep + 1;
        if current_script_step >= next_script_step {
            for step in next_script_step..=current_script_step {
                self.scriptLastStep = step;
                self.update_script_globals(step);
                self.dispatch_script_callback("onStepHit", &[]);
                self.process_pending_lua_events().await;
                if step.rem_euclid(4) == 0 {
                    self.dispatch_script_callback("onBeatHit", &[]);
                    self.process_pending_lua_events().await;
                }
            }
        }

        // Psych's `super.update()` runs `stepHit`/`beatHit` before it advances
        // `curSection`, so `onSectionHit` and `onMoveCamera` arrive after the
        // step and beat callbacks for the same frame.
        while self.currentCameraSection + 1 < self.cameraSections.len()
            && self.songPosition >= self.cameraSections[self.currentCameraSection + 1].songTime
        {
            self.currentCameraSection += 1;
            let (gf_section, must_hit_section) = {
                let section = &self.cameraSections[self.currentCameraSection];
                (
                    section.gfSection,
                    if self.ClientPrefs.data.opponentplay {
                        !section.mustHitSection
                    } else {
                        section.mustHitSection
                    },
                )
            };
            if let Some(abot) = self.abotSpeaker.as_mut() {
                abot.section_hit(must_hit_section);
            }
            self.camera
                .move_to_chart_section(gf_section, must_hit_section);
            // Psych skips `moveCameraSection` (and its callback) while a
            // script has locked the camera to a forced position.
            if !self.camera.forcedPosition {
                self.dispatch_on_move_camera();
            }
            if self.camera.camZooming {
                self.camera
                    .section_zoom_kick(self.ClientPrefs.data.camZooms);
            }
            self.update_script_globals(self.scriptLastStep);
            self.dispatch_script_callback("onSectionHit", &[]);
            self.process_pending_lua_events().await;
        }

        let current_beat = (self.songPosition / self.crochet.max(1.0)).floor() as i64;

        // Alternate the health icons' tilt on every musical beat:
        // beat 0 clockwise, beat 1 counter-clockwise, then repeat.
        if self.songStarted && current_beat >= 0 && current_beat > self.lastHealthIconBeat {
            let rotation = psych_health_icon_beat_rotation(current_beat);
            self.iconP1.bump_rotation(rotation);
            self.iconP2.bump_rotation(rotation);
            self.iconP3.bump_rotation(rotation);
            self.iconP4.bump_rotation(rotation);
            self.lastHealthIconBeat = current_beat;
        }

        #[cfg(not(target_arch = "wasm32"))]
        let abot_audio = self.audioPlaybacks.first().map(|playback| {
            (
                playback.recent_mono_samples(256),
                playback.position_seconds(),
            )
        });
        #[cfg(target_arch = "wasm32")]
        let abot_audio: Option<(Vec<f32>, f64)> = None;

        if let Some(abot) = self.abotSpeaker.as_mut() {
            abot.update(
                elapsed,
                abot_audio.as_ref().map(|(samples, _)| samples.as_slice()),
                abot_audio.as_ref().map(|(_, position)| *position),
            );
        }
        // Chars & BG off keeps the stage and characters out of the draw pass,
        // so skip their beat/dance updates as well instead of paying for
        // invisible animation work every frame.
        if self.ClientPrefs.data.charsAndBG {
            if let Some(character) = self.boyfriendCharacter.as_mut() {
                character.beat_hit(current_beat);
                character.update(elapsed, self.stepCrochet, self.playbackRate);
            }
            if let Some(character) = self.opponentCharacter.as_mut() {
                character.beat_hit(current_beat);
                character.update(elapsed, self.stepCrochet, self.playbackRate);
            }
            if let Some(character) = self.girlfriendCharacter.as_mut() {
                character.beat_hit(current_beat);
                character.update(elapsed, self.stepCrochet, self.playbackRate);
            }
        }

        // Psych Botplay automatically presses every player note at its
        // scheduled hit time. Collect note indices in the same pass that
        // already walks the active window, then apply them in one batch.
        // This mirrors opponent autoplay and avoids hitNote's O(n) search.
        let mut botplayHits = Vec::new();
        let mut effectiveHeldLanes = if self.cpuControlled {
            [false; 4]
        } else {
            heldLanes
        };
        let note_due_end = note_time_prefix_len(
            &self.notes,
            self.songPosition + self.safeZoneOffset,
            self.notesSortedByStrumTime,
        );
        let active_start = active_note_start(
            &self.notes,
            self.notesCanUseTimeCulling,
            self.songPosition,
            self.safeZoneOffset,
            self.maxNoteSustainLength,
            elapsed * self.playbackRate.max(0.0),
            self.notesSortedByStrumTime,
        );
        if self.cpuControlled {
            let botplay_stunned = self
                .boyfriendCharacter
                .as_ref()
                .is_some_and(|character| character.stunned);
            if !botplay_stunned {
                for (relative_index, note) in self.notes[active_start..note_due_end]
                    .iter_mut()
                    .enumerate()
                {
                    note.updateTiming(self.songPosition, self.safeZoneOffset);
                    if !note.ignoreNote
                        && psych_botplay_note_ready(
                            online_is_local_note(
                                note.mustPress,
                                self.onlineMultiplayer,
                                self.onlineRoleOpponent,
                            ),
                            note.wasGoodHit,
                            note.missed,
                            note.canBeHit,
                            note.strumTime,
                            self.songPosition,
                        )
                    {
                        note.wasGoodHit = true;
                        note.holding = note.sustainLength > 0.0;
                        note.sustainHitUntil = note.strumTime;
                        botplayHits.push(active_start + relative_index);
                    }
                }
            }

            for note in &self.notes[active_start..note_due_end] {
                if online_is_local_note(
                    note.mustPress,
                    self.onlineMultiplayer,
                    self.onlineRoleOpponent,
                ) && note.wasGoodHit
                    && note.sustainLength > 0.0
                    && !note.sustainBroken
                    && self.songPosition < note.sustainEndTime()
                {
                    effectiveHeldLanes[note.noteData.min(3)] = true;
                }
            }
        }

        // Track sustain holds for each side. Opponent Play makes BF the
        // autoplay side and Dad the side controlled by the player.
        let mut opponentHeldLanes = [false; 4];
        for note in &self.notes[active_start..note_due_end] {
            if (self.onlineMultiplayer && note.mustPress == self.onlineRoleOpponent
                || !self.onlineMultiplayer && !note.mustPress)
                && note.wasGoodHit
                && note.sustainLength > 0.0
                && self.songPosition < note.sustainEndTime()
            {
                opponentHeldLanes[note.noteData.min(3)] = true;
            }
        }
        let opponent_play = self.ClientPrefs.data.opponentplay;
        let boyfriend_has_held_lane = if opponent_play {
            opponentHeldLanes.iter().any(|held| *held)
        } else {
            effectiveHeldLanes.iter().any(|held| *held)
        };
        if let Some(character) = self.boyfriendCharacter.as_mut() {
            character.player_dance(boyfriend_has_held_lane, self.stepCrochet);
        }
        if opponent_play {
            let opponent_has_held_lane = effectiveHeldLanes.iter().any(|held| *held);
            if let Some(character) = self.opponentCharacter.as_mut() {
                character.player_dance(opponent_has_held_lane, self.stepCrochet);
            }
        }

        let controlled_side = if self.ClientPrefs.data.opponentplay {
            0
        } else {
            1
        };
        for strum in &mut self.strumLineNotes {
            let lane = strum.noteData.min(3);
            let held = if strum.player == controlled_side {
                effectiveHeldLanes[lane]
            } else {
                opponentHeldLanes[lane]
            };
            strum.update(elapsed, held, self.isPixelStage);
        }

        let downScroll = self.ClientPrefs.data.downScroll;
        let strumY = if downScroll {
            CANVAS_HEIGHT - 150.0
        } else {
            50.0
        };

        let mut opponentHits = Vec::new();
        let mut playerMisses = Vec::new();
        let mut sustainMisses = Vec::new();
        let mut sustainHits = Vec::<usize>::new();
        let mut sustainHealthGain = 0.0f32;
        let mut sustainHitCausesMisses = Vec::<usize>::new();
        let guitarHeroSustains = self.ClientPrefs.data.guitarHeroSustains;
        let online_multiplayer = self.onlineMultiplayer;
        let online_role_opponent = self.onlineRoleOpponent;
        let online_one_lane_mode = self.onlineOneLaneMode;
        let receptor_x = strum_x_lookup(&self.strumLineNotes);

        // Update positions only for future notes inside the camera's visible
        // time window. Distant chart entries remain untouched until needed.
        let visible_range = visible_note_range(
            &self.notes,
            self.notesCanUseTimeCulling,
            self.songPosition,
            self.songSpeed,
            downScroll,
            strumY,
            self.camera.hudShakeOffset.y + self.camera.scriptHudOffset.y,
            self.camera.hudZoom,
            self.camera.hudAngle,
            self.maxNoteSustainLength,
        );
        let future_start = visible_range.start.max(note_due_end).min(self.notes.len());
        let future_end = visible_range.end.min(self.notes.len()).max(future_start);
        for note in self.notes[future_start..future_end].iter_mut() {
            let player = online_note_strum_side(
                note.mustPress,
                self.ClientPrefs.data.opponentplay,
                online_multiplayer,
                online_role_opponent,
                online_one_lane_mode,
            );
            if let Some(x) = receptor_x[player][note.noteData.min(3)] {
                note.x = x;
            }
            if !online_multiplayer && !note.mustPress && !self.ClientPrefs.data.opponentStrums {
                note.alpha = 0.0;
            }
            note.y = note.screenY(self.songPosition, strumY, self.songSpeed, downScroll);
        }

        for (relative_index, note) in self.notes[active_start..note_due_end]
            .iter_mut()
            .enumerate()
        {
            let index = active_start + relative_index;
            note.updateTiming(self.songPosition, self.safeZoneOffset);

            // Read the live receptor from a precomputed side/lane table.
            let player = online_note_strum_side(
                note.mustPress,
                self.ClientPrefs.data.opponentplay,
                online_multiplayer,
                online_role_opponent,
                online_one_lane_mode,
            );
            if let Some(x) = receptor_x[player][note.noteData.min(3)] {
                note.x = x;
            }
            if !online_multiplayer && !note.mustPress && !self.ClientPrefs.data.opponentStrums {
                note.alpha = 0.0;
            }
            note.y = note.screenY(self.songPosition, strumY, self.songSpeed, downScroll);

            // Judge the individual sustain ticks Psych creates from the
            // parent note. Every tick has its own safe-zone hit window.
            let is_local_note =
                online_is_local_note(note.mustPress, online_multiplayer, online_role_opponent);
            let is_remote_note = online_multiplayer && note.mustPress == online_role_opponent;
            if is_local_note && note.sustainLength > 0.0 && note.wasGoodHit {
                let lane_held = effectiveHeldLanes[note.noteData.min(3)];
                let (health_hits, missed_ticks, hit_miss_ticks) = note.process_sustain_ticks(
                    self.songPosition,
                    self.safeZoneOffset,
                    lane_held,
                    guitarHeroSustains,
                );
                sustainHealthGain += health_hits as f32 * note.hitHealth;
                sustainHits.extend(std::iter::repeat_n(index, health_hits));
                sustainMisses.extend(std::iter::repeat_n(index, missed_ticks));
                sustainHitCausesMisses.extend(std::iter::repeat_n(index, hit_miss_ticks));
            }

            // Opponent sustain children are autoplayed on their exact chart times.
            // They advance the visible hold tail without touching player score/health.
            if ((!online_multiplayer && !note.mustPress) || is_remote_note)
                && note.wasGoodHit
                && note.sustainLength > 0.0
            {
                note.process_opponent_sustain_ticks(self.songPosition);
            }

            // Opponent notes are autoplayed by the engine, not judged as player
            // score. A stopped `opponentNoteHitPre` leaves hitByOpponent false,
            // so the hit is retried on the next frame like Psych.
            if !online_multiplayer
                && !note.mustPress
                && !note.ignoreNote
                && !note.missed
                && !note.hitByOpponent
                && (note.wasGoodHit || self.songPosition >= note.strumTime)
            {
                note.wasGoodHit = true;
                opponentHits.push(index);
            }

            if is_local_note && note.tooLate && !note.missed {
                note.missed = true;
                if !self.cpuControlled && !note.ignoreNote {
                    playerMisses.push(index);
                }
            }

            if is_local_note && note.wasGoodHit && note.sustainLength > 0.0 {
                note.alpha = if note.sustainBroken { 0.35 } else { 1.0 };
            }
        }

        // Apply Botplay hits in one batch. Cached popup textures plus one
        // rating recalculation and one hitsound per frame keep dense charts
        // responsive while preserving player-side feedback.
        let mut botplay_normal_hits = 0usize;
        for index in botplayHits {
            if self.hit_note_index(index, true, false).await {
                botplay_normal_hits += 1;
            }
        }
        if botplay_normal_hits > 0 {
            self.play_hitsound();
            self.RecalculateRating(false);
        }

        if !self.ClientPrefs.data.noHitFuncs {
            // Psych spawns one sustain child per tick and runs every one of
            // them through `goodNoteHit`, so `goodNoteHitPre` also sees each
            // held tick. Our sustains are tick counters on the parent note, so
            // a stopped tick has to drop its health contribution here.
            for index in sustainHits {
                let Some((direction, note_type, hit_health)) = self
                    .notes
                    .get(index)
                    .map(|note| (note.noteData.min(3), note.noteType.clone(), note.hitHealth))
                else {
                    continue;
                };
                let response = self.dispatch_script_callback_with_options(
                    "goodNoteHitPre",
                    &[
                        ScriptValue::Integer(index as i64),
                        ScriptValue::Integer(direction as i64),
                        ScriptValue::String(note_type.clone()),
                        ScriptValue::Boolean(true),
                    ],
                    false,
                );
                if script_function_stop(&response) {
                    sustainHealthGain -= hit_health;
                    continue;
                }
                self.dispatch_script_callback(
                    "goodNoteHit",
                    &[
                        ScriptValue::Integer(index as i64),
                        ScriptValue::Integer(direction as i64),
                        ScriptValue::String(note_type),
                        ScriptValue::Boolean(true),
                    ],
                );
            }
        }

        let opponent_play = self.ClientPrefs.data.opponentplay;
        let autoplay_side = if opponent_play { 1 } else { 0 };
        let mut opponent_drained = false;
        for index in opponentHits {
            let (
                lane,
                strum_time,
                sustain_length,
                note_type,
                anim_suffix,
                gf_note,
                must_press,
                no_animation,
                hit_health,
            ) = self.notes.get(index).map_or(
                (
                    0,
                    self.songPosition,
                    0.0,
                    String::new(),
                    String::new(),
                    false,
                    false,
                    false,
                    0.0,
                ),
                |note| {
                    (
                        note.noteData,
                        note.strumTime,
                        note.sustainLength,
                        note.noteType.clone(),
                        note.animSuffix.clone(),
                        note.gfNote,
                        note.mustPress,
                        note.noAnimation,
                        note.hitHealth,
                    )
                },
            );
            let is_sustain = self.notes.get(index).is_some_and(|note| note.isSustainNote);
            if !self.ClientPrefs.data.noHitFuncs {
                let response = self.dispatch_script_callback_with_options(
                    "opponentNoteHitPre",
                    &[
                        ScriptValue::Integer(index as i64),
                        ScriptValue::Integer(lane as i64),
                        ScriptValue::String(note_type.clone()),
                        ScriptValue::Boolean(is_sustain),
                    ],
                    false,
                );
                if script_function_stop(&response) {
                    continue;
                }
            }
            if sustain_length > 0.0 {
                self.spawn_note_hold_cover(lane, autoplay_side, strum_time);
            }
            // Psych PlayState.opponentNoteHit enables the same camZooming
            // decay as goodNoteHit, including in autoplay/no-input sections.
            self.camera.opponent_note_hit(&self.songName);
            if !no_animation {
                // Psych handles Hey! on the opponent before the normal sing.
                let autoplay_has_hey = if opponent_play {
                    self.boyfriendCharacter.as_ref()
                } else {
                    self.opponentCharacter.as_ref()
                };
                if note_type == "Hey!"
                    && autoplay_has_hey.is_some_and(|character| character.has_animation("hey"))
                {
                    let autoplay_character = if opponent_play {
                        self.boyfriendCharacter.as_mut()
                    } else {
                        self.opponentCharacter.as_mut()
                    };
                    if let Some(character) = autoplay_character {
                        character.play_special_animation("hey", 0.6);
                    }
                } else {
                    let character = if gf_note {
                        self.girlfriendCharacter.as_mut()
                    } else if opponent_play {
                        self.boyfriendCharacter.as_mut()
                    } else {
                        self.opponentCharacter.as_mut()
                    };
                    if let Some(character) = character {
                        character.sing_with_suffix(lane, false, &anim_suffix);
                    }
                }
            }
            // Normal autoplay is the opponent side; Play as Opponent turns the
            // autoplay side into Boyfriend, but Psych still routes both through
            // opponentNoteHit, so Light Opponent Strums controls the animation.
            if self.ClientPrefs.data.opponentLightStrum
                && let Some(strum) = self
                    .strumLineNotes
                    .iter_mut()
                    .find(|strum| strum.player == autoplay_side && strum.noteData == lane)
            {
                strum.press(true, self.isPixelStage);
            }
            self.spawn_note_splash_with_style(
                lane,
                autoplay_side,
                note_type == "Hurt Note",
                strum_time,
                must_press,
            );
            // Psych checks the 10% floor before every opponent note, so a
            // burst stops draining once the bar reaches the floor.
            if self.ClientPrefs.data.opponentDrain {
                let before = self.health;
                self.health = psych_health_after_opponent_drain(
                    self.health,
                    hit_health,
                    self.ClientPrefs.data.drainLevel,
                    self.practiceMode,
                );
                opponent_drained |= self.health < before;
            }
            self.opponentHits += 1;
            self.opponentScore += 350;
            if opponent_play {
                self.iconP1.bump(1.15);
                self.iconP3.bump(1.15);
            } else {
                self.iconP2.bump(1.15);
                self.iconP4.bump(1.15);
            }
            if let Some(note) = self.notes.get_mut(index) {
                note.hitByOpponent = true;
            }
            if !self.ClientPrefs.data.noHitFuncs {
                self.dispatch_script_callback(
                    "opponentNoteHit",
                    &[
                        ScriptValue::Integer(index as i64),
                        ScriptValue::Integer(lane as i64),
                        ScriptValue::String(note_type),
                        ScriptValue::Boolean(is_sustain),
                    ],
                );
            }
        }

        if opponent_drained {
            if !self.ClientPrefs.data.smoothHealth {
                self.displayedHealth = self.health;
            }
            self.healthBar.updateValue(self.displayedHealth);
            self.update_health_icon_frames();
        }

        let mut miss_damage = 0.0f32;
        for index in &playerMisses {
            if let Some(note) = self.notes.get(*index) {
                miss_damage += note.missHealth;
            }
        }
        for index in sustainMisses.iter().chain(sustainHitCausesMisses.iter()) {
            if let Some(note) = self.notes.get(*index) {
                miss_damage += note.sustainMissHealth;
            }
        }
        let total_misses = playerMisses.len() + sustainMisses.len() + sustainHitCausesMisses.len();
        if self.onlineMultiplayer {
            for index in &playerMisses {
                if let Some(note) = self.notes.get(*index) {
                    self.onlineEvents.push(serde_json::json!({
                        "type": "noteMiss",
                        "lane": note.noteData.min(3),
                        "strumTime": note.strumTime,
                        "noteType": note.noteType,
                        "animSuffix": note.animSuffix,
                        "gfNote": note.gfNote
                    }));
                }
            }
        }

        // Notify each missed head and each missed sustain tick separately.
        for index in &playerMisses {
            if let Some((direction, note_type, is_sustain)) = self.notes.get(*index).map(|note| {
                (
                    note.noteData.min(3),
                    note.noteType.clone(),
                    note.isSustainNote,
                )
            }) {
                self.dispatch_script_callback(
                    "noteMiss",
                    &[
                        ScriptValue::Integer(*index as i64),
                        ScriptValue::Integer(direction as i64),
                        ScriptValue::String(note_type),
                        ScriptValue::Boolean(is_sustain),
                    ],
                );
            }
        }
        for index in sustainMisses.iter().chain(sustainHitCausesMisses.iter()) {
            if let Some((direction, note_type)) = self
                .notes
                .get(*index)
                .map(|note| (note.noteData.min(3), note.noteType.clone()))
            {
                self.dispatch_script_callback(
                    "noteMiss",
                    &[
                        ScriptValue::Integer(*index as i64),
                        ScriptValue::Integer(direction as i64),
                        ScriptValue::String(note_type),
                        ScriptValue::Boolean(true),
                    ],
                );
            }
        }

        // Play the same directional miss animation Psych uses. Repeated sustain
        // ticks share one visible animation, while their score/health penalties
        // are still counted independently above.
        let mut animated_misses = std::collections::HashSet::new();
        for index in playerMisses
            .iter()
            .chain(sustainMisses.iter())
            .chain(sustainHitCausesMisses.iter())
        {
            if !animated_misses.insert(*index) {
                continue;
            }
            let Some(note) = self.notes.get(*index) else {
                continue;
            };
            if note.noMissAnimation {
                continue;
            }
            let lane = note.noteData;
            let suffix = note.animSuffix.clone();
            let gf_note = note.gfNote;
            let is_hurt = note.noteType == "Hurt Note";
            if is_hurt {
                let hurt_character = if self.ClientPrefs.data.opponentplay {
                    self.opponentCharacter.as_mut()
                } else {
                    self.boyfriendCharacter.as_mut()
                };
                if let Some(character) = hurt_character {
                    if character.has_animation("hurt") {
                        character.play_special_animation("hurt", 0.6);
                    }
                }
            }
            let character = if gf_note {
                self.girlfriendCharacter.as_mut()
            } else if self.ClientPrefs.data.opponentplay {
                self.opponentCharacter.as_mut()
            } else {
                self.boyfriendCharacter.as_mut()
            };
            if let Some(character) = character {
                character.sing_with_suffix(lane, true, &suffix);
            }
        }

        if total_misses > 0 {
            self.register_misses_with_damage(total_misses, miss_damage);
            if !self.cpuControlled
                && self.ClientPrefs.data.missRating
                && self.showRating
                && !self.ClientPrefs.data.hideHud
            {
                self.pop_up_miss(total_misses).await;
            }
        }

        // Each held sustain child restores its own configured Note.hitHealth.
        if sustainHealthGain > 0.0 {
            self.gain_note_health(sustainHealthGain);
        }

        // Covers continue independently after their parent sustain is removed
        // from the active note list (the player's End animation still plays).
        self.update_note_hold_covers(elapsed);

        let songPosition = self.songPosition;
        let onlineMultiplayer = self.onlineMultiplayer;
        let onlineRoleOpponent = self.onlineRoleOpponent;
        let safeZoneOffset = self.safeZoneOffset;
        // Compact the backing vector a few times per second instead of moving
        // thousands of future Note structs on every frame. Lua-modified charts
        // keep the original per-frame cleanup path for compatibility.
        let cleanup_due = !self.notesCanUseTimeCulling
            || songPosition < self.lastNoteCleanupPosition
            || songPosition - self.lastNoteCleanupPosition >= 400.0;
        if cleanup_due {
            let mut note_group_keep_mask = Vec::with_capacity(self.notes.len());
            self.notes.retain(|note| {
                let keep = if note.missed {
                    false
                } else if onlineMultiplayer
                    && note.mustPress == onlineRoleOpponent
                    && !note.wasGoodHit
                    && songPosition > note.strumTime + safeZoneOffset + 2000.0
                {
                    false
                } else if note.wasGoodHit {
                    note.sustainLength > 0.0 && songPosition < note.sustainEndTime()
                } else if !onlineMultiplayer
                    && !note.mustPress
                    && songPosition > note.strumTime + safeZoneOffset
                {
                    false
                } else {
                    true
                };
                note_group_keep_mask.push(keep);
                keep
            });
            self.scriptBridge
                .retain_group_entries("notes", &note_group_keep_mask);
            self.scriptGroupSnapshotNoteCount = Some(self.notes.len());
            self.lastNoteCleanupPosition = songPosition;
        }

        if self.songPosition >= self.songLength {
            self.songStarted = false;
        }

        self.dispatch_script_callback(
            "onUpdatePost",
            &[ScriptValue::Number(elapsed.max(0.0) as f64)],
        );
        self.process_pending_lua_events().await;
        self.process_pending_lua_sounds().await;
        self.process_pending_character_preloads().await;
    }

    /// Starts Psych's camGame draw pass for stages, characters and world objects.
    /// Keep notes/receptors/HUD outside this pass: those belong to camHUD.
    /// Clear the persistent camera layers once before drawing a gameplay frame.
    /// camGame and camHUD then append their independent layers into these targets.
    pub fn prepare_camera_render_targets(&self) {
        let mut game_camera =
            Camera2D::from_display_rect(Rect::new(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT));
        game_camera.render_target = Some(self.gameRenderTarget.clone());
        set_camera(&game_camera);
        clear_background(BLACK);

        let mut hud_camera =
            Camera2D::from_display_rect(Rect::new(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT));
        hud_camera.render_target = Some(self.hudRenderTarget.clone());
        set_camera(&hud_camera);
        clear_background(Color::new(0.0, 0.0, 0.0, 0.0));

        let mut other_camera =
            Camera2D::from_display_rect(Rect::new(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT));
        other_camera.render_target = Some(self.otherRenderTarget.clone());
        set_camera(&other_camera);
        clear_background(Color::new(0.0, 0.0, 0.0, 0.0));
        set_canvas_camera();
    }

    pub fn begin_game_camera(&self) {
        self.camera
            .begin_world_camera_to(Some(self.gameRenderTarget.clone()));
    }

    /// End camGame and restore the normal screen-space projection.
    pub fn end_game_camera(&self) {
        set_canvas_camera();
    }

    fn load_lua_shader(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty()
            || name.len() > 64
            || !name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
            || self.luaShaderMaterials.contains_key(name)
        {
            return;
        }

        let path = format!("assets/shaders/{name}.frag");
        let Ok(bytes) = mod_support::read_asset_bytes(&path) else {
            eprintln!("Rust shader not found: {path}");
            return;
        };
        if bytes.is_empty() || bytes.len() > 1024 * 1024 {
            eprintln!("Rust shader is empty or too large: {path}");
            return;
        }
        let Ok(source) = String::from_utf8(bytes) else {
            eprintln!("Rust shader is not valid UTF-8: {path}");
            return;
        };
        let fragment = translate_psych_shader_source(&source);
        let fragment: &'static str = Box::leak(fragment.into_boxed_str());
        let material = load_material(
            ShaderSource::Glsl {
                vertex: LUA_POSTPROCESS_VERTEX_SHADER,
                fragment,
            },
            shader_material_params(
                vec![
                    UniformDesc::new("iTime", UniformType::Float1),
                    UniformDesc::new("iResolution", UniformType::Float2),
                ],
                Vec::new(),
            ),
        );
        match material {
            Ok(material) => {
                self.luaShaderMaterials.insert(name.to_string(), material);
            }
            Err(error) => eprintln!("Rust shader compile error [{name}]: {error}"),
        }
    }

    /// Translates and caches the fragment source for one Psych shader.
    /// Material creation needs `&'static str`, so cache the leaked copy by
    /// shader name instead of leaking again on every setSpriteShader call.
    fn sprite_shader_fragment(&mut self, shader_name: &str) -> Option<&'static str> {
        if let Some(source) = self.luaSpriteShaderSources.get(shader_name) {
            return Some(*source);
        }
        let source = lua_shaders::read_fragment_source(shader_name)?;
        let translated = translate_psych_shader_source_for(&source, true);
        let leaked: &'static str = Box::leak(translated.into_boxed_str());
        self.luaSpriteShaderSources
            .insert(shader_name.to_string(), leaked);
        Some(leaked)
    }

    /// Compiles one Psych runtime shader and binds it to a Lua/game object tag.
    fn load_sprite_shader_material(&mut self, tag: &str, shader_name: &str) {
        let Some(fragment) = self.sprite_shader_fragment(shader_name) else {
            eprintln!("Sprite shader not found: assets/shaders/{shader_name}.frag");
            self.luaSpriteShaderMaterials.remove(tag);
            return;
        };
        let layout = lua_shaders::parse_uniform_layout(fragment);
        let mut uniforms = vec![
            UniformDesc::new("iTime", UniformType::Float1),
            UniformDesc::new("iResolution", UniformType::Float2),
        ];
        for descriptor in lua_shaders::uniform_descriptors(&layout) {
            if !uniforms
                .iter()
                .any(|current| current.name == descriptor.name)
            {
                uniforms.push(descriptor);
            }
        }
        let textures = lua_shaders::sampler_layout(&layout).to_vec();
        let material = load_material(
            ShaderSource::Glsl {
                vertex: LUA_SPRITE_VERTEX_SHADER,
                fragment,
            },
            shader_material_params(uniforms, textures),
        );
        match material {
            Ok(material) => {
                self.luaSpriteShaderMaterials
                    .insert(tag.to_string(), material);
            }
            Err(error) => {
                eprintln!("Sprite shader compile error [{shader_name}] on {tag}: {error}");
                self.luaSpriteShaderMaterials.remove(tag);
            }
        }
    }

    fn apply_lua_shader_commands(&mut self) {
        for command in self.scriptShaderApi.take_commands() {
            match command {
                LuaShaderCommand::Assign { tag, shader } => {
                    self.load_sprite_shader_material(&tag, &shader);
                }
                LuaShaderCommand::Remove { tag } => {
                    self.luaSpriteShaderMaterials.remove(&tag);
                    self.luaSpriteShaderTextures
                        .retain(|(owner, _), _| owner != &tag);
                }
                LuaShaderCommand::SetSampler { tag, uniform, path } => {
                    match lua_shaders::load_shader_texture(&path) {
                        Ok(texture) => {
                            self.luaSpriteShaderTextures.insert((tag, uniform), texture);
                        }
                        Err(error) => eprintln!("Lua shader sampler error: {error}"),
                    }
                }
                LuaShaderCommand::SetEffectUniform {
                    tag,
                    uniform,
                    value,
                } => {
                    self.luaShaderUniforms.insert((tag, uniform), value);
                }
            }
        }
    }

    /// Prepares a per-object material with its current uniforms and samplers.
    fn sprite_shader_material(&self, tag: &str, resolution: (f32, f32)) -> Option<Material> {
        let material = self.luaSpriteShaderMaterials.get(tag)?.clone();
        let time = if self.songLoaded {
            (self.songPosition / 1000.0).max(0.0)
        } else {
            get_time() as f32
        };
        material.set_uniform("iTime", time);
        material.set_uniform(
            "iResolution",
            vec2(resolution.0.max(1.0), resolution.1.max(1.0)),
        );
        for (name, value) in self.scriptShaderApi.uniforms_for(tag) {
            lua_shaders::apply_uniform(&material, &name, &value);
        }
        for (name, _) in self.scriptShaderApi.samplers_for(tag) {
            if let Some(texture) = self
                .luaSpriteShaderTextures
                .get(&(tag.to_string(), name.clone()))
            {
                material.set_texture(&name, texture.clone());
            }
        }
        Some(material)
    }

    fn draw_character_with_shader(&self, aliases: &[&str], character: &CharacterSprite) {
        let size = character
            .current_frame_size()
            .unwrap_or((CANVAS_WIDTH, CANVAS_HEIGHT));
        let material = aliases
            .iter()
            .find_map(|tag| self.sprite_shader_material(tag, size));
        if let Some(material) = material.as_ref() {
            gl_use_material(material);
        }
        character.draw(&self.camera);
        if material.is_some() {
            gl_use_default_material();
        }
    }

    fn apply_lua_rust_commands(&mut self) {
        for command in self.scriptRustApi.take_commands() {
            match command {
                LuaRustCommand::CreateCamera { tag } => {
                    self.luaRustCameras
                        .entry(tag.clone())
                        .or_insert_with(|| LuaRustCamera {
                            tag,
                            zoom: 1.0,
                            ..Default::default()
                        });
                }
                LuaRustCommand::AttachText { camera, tag } => {
                    if let Some(text) = self.luaTexts.iter_mut().find(|text| text.tag == tag) {
                        text.camera = Some(camera.clone());
                    }
                    if let Some(camera) = self.luaRustCameras.get_mut(&camera) {
                        if !camera.attached_texts.contains(&tag) {
                            camera.attached_texts.push(tag);
                        }
                    }
                }
                LuaRustCommand::CopyCameraFilters { camera, source } => {
                    if let Some(camera) = self.luaRustCameras.get_mut(&camera) {
                        camera.copies_hud_filters = source.eq_ignore_ascii_case("camHUD");
                    }
                }
                LuaRustCommand::ResetCamera { tag } => {
                    if let Some(camera) = self.luaRustCameras.get_mut(&tag) {
                        camera.angle = 0.0;
                        camera.zoom = 1.0;
                        camera.scroll = Vec2::ZERO;
                    }
                }
                LuaRustCommand::LoadShader { name } => self.load_lua_shader(&name),
                LuaRustCommand::ApplyShaders { camera, shaders } => {
                    self.luaCameraShaders.insert(camera, shaders);
                }
                LuaRustCommand::SetShaderFloat {
                    tag,
                    uniform,
                    value,
                } => {
                    self.luaShaderUniforms.insert((tag, uniform), value);
                }
                LuaRustCommand::ResizeFix { enabled } => {
                    // Logical render targets keep normalized UVs stable after resize.
                    self.luaResizeFixEnabled = enabled;
                }
                LuaRustCommand::SeekSong {
                    milliseconds,
                    clear_before,
                } => {
                    let milliseconds = milliseconds.max(0.0);
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        let seconds = milliseconds as f64 / 1000.0;
                        for playback in &self.audioPlaybacks {
                            playback.set_position_seconds(seconds);
                        }
                    }
                    self.songPosition = milliseconds;
                    if clear_before {
                        self.notes.retain(|note| {
                            note.strumTime >= milliseconds || note.sustainEndTime() >= milliseconds
                        });
                        self.lastNoteCleanupPosition = milliseconds;
                        self.scriptGroupSnapshotNoteCount = None;
                    }
                    self.currentCameraEvent = self
                        .cameraEvents
                        .partition_point(|event| event.strumTime <= milliseconds);
                    self.currentCameraSection = self
                        .cameraSections
                        .partition_point(|section| section.songTime <= milliseconds)
                        .saturating_sub(1);
                    self.scriptLastStep =
                        psych_step_at_position(milliseconds, self.songBaseBpm, &self.bpmChanges);
                }
                LuaRustCommand::SetHealthBarBounds { min, max, width } => {
                    self.healthBar.setBounds(min, max);
                    self.healthBar.barWidth = width;
                    self.healthBar.updateBar();
                    self.displayedHealth = self.health;
                    self.healthBar.updateValue(self.displayedHealth);
                }
                LuaRustCommand::PlaceHudSpriteAfterHealthBar { tag } => {
                    if !self.luaHudAfterHealthBar.contains(&tag) {
                        self.luaHudBeforeNotes.retain(|existing| existing != &tag);
                        self.luaHudAfterHealthBar.push(tag);
                    }
                }
                LuaRustCommand::PlaceHudSpriteBeforeNotes { tag } => {
                    if !self.luaHudBeforeNotes.contains(&tag) {
                        self.luaHudAfterHealthBar
                            .retain(|existing| existing != &tag);
                        self.luaHudBeforeNotes.push(tag);
                    }
                }
                LuaRustCommand::SetBpm { bpm } => {
                    self.scriptBpmOverride = Some(bpm);
                    self.songBpm = bpm;
                    self.crochet = Conductor::calculateCrochet(bpm);
                    self.stepCrochet = self.crochet / 4.0;
                    self.scriptLastStep = psych_step_at_position(self.songPosition, bpm, &[]);
                }
                LuaRustCommand::HideNativeRating => {
                    self.showRating = false;
                }
                LuaRustCommand::SaveHighScore => self.save_fallen_os_high_score(),
                LuaRustCommand::StartPauseMusic => {
                    if let Some(current) = self.luaMusic.take() {
                        stop_sound(&current);
                    }
                    let name = if self.ClientPrefs.data.pauseMusic.trim().is_empty() {
                        "Broken Reflection".to_string()
                    } else {
                        self.ClientPrefs.data.pauseMusic.clone()
                    };
                    self.pendingLuaMusic.push((name, 0.5, true));
                }
                LuaRustCommand::StopPauseMusic => {
                    self.pendingLuaMusic.clear();
                    if let Some(current) = self.luaMusic.take() {
                        stop_sound(&current);
                    }
                    self.luaMusicFade = None;
                }
                LuaRustCommand::ChangeDifficulty { index } => {
                    self.luaSongAction = Some(LuaSongAction::ChangeDifficulty { index });
                }
                LuaRustCommand::OpenOptions => {
                    self.luaSongAction = Some(LuaSongAction::OpenOptions);
                }
            }
        }
    }

    fn save_fallen_os_high_score(&mut self) {
        if self.scriptScoreSaved || self.practiceMode || self.cpuControlled {
            return;
        }
        self.scriptScoreSaved = true;

        let song_key = self
            .songName
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>();
        let difficulty_key = self
            .difficultyName
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>();
        if song_key.is_empty() {
            return;
        }
        let key = format!("{song_key}|{}", difficulty_key);
        let path = Path::new("save/fallenos_highscores.json");
        let mut records = fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
        let previous_score = records
            .get(&key)
            .and_then(|record| record.get("score"))
            .and_then(Value::as_i64)
            .unwrap_or(i64::MIN);
        if self.songScore as i64 <= previous_score {
            return;
        }

        records.insert(
            key,
            serde_json::json!({
                "song": self.songName,
                "difficulty": self.difficultyName,
                "score": self.songScore,
                "misses": self.songMisses,
                "accuracy": self.ratingPercent,
                "savedAtUnixMs": std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|duration| duration.as_millis() as u64)
                    .unwrap_or_default()
            }),
        );
        let encoded = match serde_json::to_vec_pretty(&Value::Object(records)) {
            Ok(encoded) => encoded,
            Err(error) => {
                eprintln!("FallenOS score serialization failed: {error}");
                return;
            }
        };
        if let Err(error) = fs::create_dir_all("save").and_then(|_| fs::write(path, encoded)) {
            eprintln!("FallenOS score save failed: {error}");
        }
    }

    fn draw_lua_shader_chain(&mut self, camera_name: &str, source: Texture2D) {
        let shaders = self
            .luaCameraShaders
            .get(camera_name)
            .cloned()
            .unwrap_or_default();
        let effect_tag = match camera_name {
            "camGame" => "shaderGameEffect",
            "camHUD" | "camOther" => "shaderHUDEffect",
            _ => "",
        };
        // A failed/missing shader must never leave the camera in an
        // intermediate render target. Build the effective chain first so
        // the final valid shader always composites to the screen.
        let materials = shaders
            .iter()
            .filter_map(|name| self.luaShaderMaterials.get(name).cloned())
            .collect::<Vec<_>>();

        if materials.is_empty() {
            set_canvas_camera();
            draw_texture_ex(
                &source,
                0.0,
                0.0,
                WHITE,
                DrawTextureParams {
                    dest_size: Some(vec2(CANVAS_WIDTH, CANVAS_HEIGHT)),
                    flip_y: true,
                    ..Default::default()
                },
            );
            return;
        }

        let mut input = source;
        for (index, material) in materials.iter().enumerate() {
            let is_last = index + 1 == materials.len();
            if is_last {
                set_canvas_camera();
            } else {
                let mut target_camera =
                    Camera2D::from_display_rect(Rect::new(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT));
                target_camera.render_target = Some(self.shaderScratchTarget.clone());
                set_camera(&target_camera);
                clear_background(Color::new(0.0, 0.0, 0.0, 0.0));
            }

            material.set_uniform("iResolution", vec2(CANVAS_WIDTH, CANVAS_HEIGHT));
            if !effect_tag.is_empty() {
                for ((tag, uniform), value) in &self.luaShaderUniforms {
                    if tag == effect_tag {
                        material.set_uniform(uniform, *value);
                    }
                }
            }

            gl_use_material(material);
            draw_texture_ex(
                &input,
                0.0,
                0.0,
                WHITE,
                DrawTextureParams {
                    dest_size: Some(vec2(CANVAS_WIDTH, CANVAS_HEIGHT)),
                    flip_y: true,
                    ..Default::default()
                },
            );
            gl_use_default_material();

            if !is_last {
                input = self.shaderScratchTarget.texture.clone();
            }
        }
    }

    /// Composite camGame and camHUD through their native Rust GLSL filter chains.
    pub fn draw_camera_postprocessing(&mut self) {
        self.draw_lua_shader_chain("camGame", self.gameRenderTarget.texture.clone());
        self.draw_lua_shader_chain("camHUD", self.hudRenderTarget.texture.clone());
        set_canvas_camera();
    }

    /// Draw only world-space content through camGame. Notes, receptors and
    /// every HUD element are drawn afterward through the independent camHUD.
    pub fn draw_game_world(&self) {
        if !self.songLoaded || self.camera.gameAlpha <= 0.0 {
            return;
        }
        // JS Engine "Chars & BG": the gameplay camera keeps a black backdrop
        // and only camHUD (receptors, notes, health bar, text) is drawn.
        if !self.ClientPrefs.data.charsAndBG {
            return;
        }

        self.begin_game_camera();
        if self.videoCamera == "game" && self.videoOrder == 0 {
            // Draw into camGame's target, not the screen: the world pass is
            // composited later and would otherwise cover the video with black.
            self.draw_video_game_layer();
            self.begin_game_camera();
        }
        if self.stageVisible {
            if let Some(stage) = self.stageWorld.as_ref() {
                stage.draw_background(&self.camera);
            }
        }
        self.draw_lua_world_sprites(false);
        // Weekend 1 creates ABot after the stage props, but before GF/Nene.
        // Keep Nene's feet and body in front of the speaker sprites.
        if let Some(abot) = self.abotSpeaker.as_ref() {
            abot.draw(&self.camera);
        }
        if let Some(girlfriend) = self.girlfriendCharacter.as_ref() {
            self.draw_character_with_shader(&["gf", "girlfriend"], girlfriend);
        }
        if let Some(opponent) = self.opponentCharacter.as_ref() {
            self.draw_character_with_shader(&["dad", "opponent"], opponent);
        }
        if let Some(boyfriend) = self.boyfriendCharacter.as_ref() {
            self.draw_character_with_shader(&["boyfriend", "bf"], boyfriend);
        }
        if self.stageVisible {
            if let Some(stage) = self.stageWorld.as_ref() {
                stage.draw_foreground(&self.camera);
            }
        }
        self.draw_lua_world_sprites(true);
        if self.videoCamera == "game" && self.videoOrder > 0 {
            self.draw_video_game_layer();
            self.begin_game_camera();
        }
        self.end_game_camera();
        if let Some(effect) = self.camera.gameOverlay {
            let mut color = effect.color;
            color.a *= effect.alpha;
            let mut overlay_camera =
                Camera2D::from_display_rect(Rect::new(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT));
            overlay_camera.render_target = Some(self.gameRenderTarget.clone());
            set_camera(&overlay_camera);
            draw_rectangle(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT, color);
            set_canvas_camera();
        }
    }

    fn draw_video_game_layer(&self) {
        if self.videoCamera != "game" {
            return;
        }
        let Some(video) = self.videoPlayer.as_ref() else {
            return;
        };
        // VideoSprite keeps scrollFactor (0, 0), so draw it in screen space
        // while targeting camGame instead of the default framebuffer.
        let mut video_camera =
            Camera2D::from_display_rect(Rect::new(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT));
        video_camera.zoom.y = -video_camera.zoom.y.abs();
        video_camera.render_target = Some(self.gameRenderTarget.clone());
        set_camera(&video_camera);
        video.draw();
    }

    pub fn draw_video_hud_layer(&self) {
        if self.videoCamera == "hud" {
            if let Some(video) = self.videoPlayer.as_ref() {
                self.begin_hud_camera();
                video.draw();
                set_canvas_camera();
            }
        }
    }

    pub fn draw_video_other_layer(&mut self) {
        if self.videoCamera == "other" {
            if let Some(video) = self.videoPlayer.as_ref() {
                let mut other_camera =
                    Camera2D::from_display_rect(Rect::new(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT));
                other_camera.render_target = Some(self.otherRenderTarget.clone());
                set_camera(&other_camera);
                video.draw();
                set_canvas_camera();
                self.draw_lua_shader_chain("camOther", self.otherRenderTarget.texture.clone());
            }
        }
    }

    /// Game Over keeps the current stage and opponent but replaces the living
    /// player sprite with Psych's dedicated bf-dead character.
    pub fn draw_game_over_world(&self, dead_boyfriend: &CharacterSprite) {
        if !self.songLoaded || self.camera.gameAlpha <= 0.0 {
            return;
        }
        if !self.ClientPrefs.data.charsAndBG {
            return;
        }

        self.begin_game_camera();
        if self.stageVisible {
            if let Some(stage) = self.stageWorld.as_ref() {
                stage.draw_background(&self.camera);
            }
        }
        // Match the normal world depth order: stage props, ABot, then Nene.
        if let Some(abot) = self.abotSpeaker.as_ref() {
            abot.draw(&self.camera);
        }
        if let Some(girlfriend) = self.girlfriendCharacter.as_ref() {
            self.draw_character_with_shader(&["gf", "girlfriend"], girlfriend);
        }
        if let Some(opponent) = self.opponentCharacter.as_ref() {
            self.draw_character_with_shader(&["dad", "opponent"], opponent);
        }
        self.draw_character_with_shader(&["boyfriend", "bf"], dead_boyfriend);
        if self.stageVisible {
            if let Some(stage) = self.stageWorld.as_ref() {
                stage.draw_foreground(&self.camera);
            }
        }
        self.end_game_camera();
        if let Some(effect) = self.camera.gameOverlay {
            let mut color = effect.color;
            color.a *= effect.alpha;
            draw_rectangle(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT, color);
        }
    }

    fn begin_hud_camera(&self) {
        let width = CANVAS_WIDTH.max(1.0);
        let height = CANVAS_HEIGHT.max(1.0);
        let mut hud_camera = Camera2D::from_display_rect(Rect::new(
            self.camera.hudShakeOffset.x + self.camera.scriptHudOffset.x,
            self.camera.hudShakeOffset.y + self.camera.scriptHudOffset.y,
            width,
            height,
        ));
        hud_camera.zoom *= self.camera.hudZoom.max(0.001);
        hud_camera.rotation = self.camera.hudAngle;
        // Keep camHUD in Psych's top-left origin (positive Y goes down),
        // matching receptors, notes, health bar and HUD text coordinates.
        hud_camera.zoom.y = -hud_camera.zoom.y.abs();
        hud_camera.render_target = Some(self.hudRenderTarget.clone());
        set_camera(&hud_camera);
    }

    pub fn draw_notes(&mut self) {
        if !self.songLoaded || self.camera.hudAlpha <= 0.0 {
            return;
        }

        let Some(originalTexture) = self.noteTexture.as_ref() else {
            return;
        };
        let Some(atlas) = self.noteAtlas.as_ref() else {
            return;
        };

        self.begin_hud_camera();

        let downScroll = self.ClientPrefs.data.downScroll;
        let originalPixelTexture = self.pixelNoteTexture.as_ref();
        let originalPixelEndTexture = self.pixelNoteEndTexture.as_ref();
        // A baked RGB atlas is already colored; it does not need GPU shaders.
        let usePreprocessedRgb = !self.disableNoteRGB
            && (!self.noteRgbTextures.is_empty() || !self.pixelNoteRgbTextures.is_empty());
        let isPixelStage = self.isPixelStage;
        let songPosition = self.songPosition;
        let note_style = NoteColorStyle::from_value(&self.ClientPrefs.data.noteColorStyle);
        let color_textures = &self.noteColorTextures;
        let style_active =
            usePreprocessedRgb && !note_style.is_normal() && !color_textures.is_empty();
        let strumY = if downScroll {
            CANVAS_HEIGHT - 150.0
        } else {
            50.0
        };
        let middle_scroll = self.ClientPrefs.data.middleScroll;
        let opponent_strums = self.ClientPrefs.data.opponentStrums;
        let opponent_play = self.ClientPrefs.data.opponentplay;
        let automatic_side = automatic_strum_side(opponent_play);
        let online_multiplayer = self.onlineMultiplayer;

        // Psych draws receptors first. Their static frame stays neutral;
        // only pressed/confirm frames use the baked lane palette.
        for strum in &self.strumLineNotes {
            let lane = strum.noteData.min(3);
            let useLanePalette = usePreprocessedRgb && strum.animation != StrumAnimation::Static;
            let texture = if useLanePalette {
                self.noteRgbTextures.get(lane).unwrap_or(originalTexture)
            } else {
                originalTexture
            };
            let pixelTexture = if useLanePalette {
                self.pixelNoteRgbTextures.get(lane).or(originalPixelTexture)
            } else {
                originalPixelTexture
            };
            strum.draw(texture, pixelTexture, atlas, isPixelStage);
        }

        let visible_notes = if self.ClientPrefs.data.showNotes {
            visible_note_range(
                &self.notes,
                self.notesCanUseTimeCulling,
                songPosition,
                self.songSpeed,
                downScroll,
                strumY,
                self.camera.hudShakeOffset.y + self.camera.scriptHudOffset.y,
                self.camera.hudZoom,
                self.camera.hudAngle,
                self.maxNoteSustainLength,
            )
        } else {
            0..0
        };
        let max_notes = self.ClientPrefs.data.maxNotes.max(0) as usize;
        // JS Engine's note spawner only creates notes once they enter this
        // window; Rust keeps the chart loaded, so enforce the same window
        // visually. Notes already on screen stay visible until judged.
        let spawn_window_ms = if self.ClientPrefs.data.dynamicSpawnTime {
            1600.0 / self.songSpeed.max(0.01)
        } else {
            1600.0 * self.ClientPrefs.data.noteSpawnTime.max(0.01)
        };
        let mut rendered_notes = 0usize;
        let mut skipped_notes = 0usize;
        for note in &self.notes[visible_notes] {
            if note.missed {
                continue;
            }
            if note.strumTime.is_finite()
                && songPosition.is_finite()
                && note.strumTime - songPosition >= spawn_window_ms
            {
                break;
            }
            let note_side = psych_note_strum_side(note.mustPress, opponent_play);
            let side_alpha = opponent_side_alpha(
                middle_scroll,
                opponent_strums,
                online_multiplayer,
                note_side,
                automatic_side,
                self.ClientPrefs.data.oppNoteAlpha,
            );
            if side_alpha <= 0.0 {
                continue;
            }
            let margin = if note.sustainLength > 0.0 {
                600.0
            } else {
                160.0
            };
            if note.visible_on_screen(CANVAS_HEIGHT, margin) {
                // JS Engine's "Max Rendered Notes" defers notes once the
                // onscreen limit is reached; Rust keeps the chart loaded but
                // stops drawing the surplus notes.
                if max_notes > 0 && rendered_notes >= max_notes {
                    skipped_notes += 1;
                    continue;
                }
                let lane = note.noteData.min(3);
                let isHurt = note.noteType == "Hurt Note";
                let usePalette = usePreprocessedRgb;
                let mut tint = note_color::white();
                let (texture, pixelTexture, pixelEndTexture) = if style_active && !isHurt {
                    match note_style {
                        NoteColorStyle::QuantBased => {
                            let quant_index = note_color::quant_index(
                                note.strumTime,
                                self.songBaseBpm,
                                &self.bpmChanges,
                            );
                            if let Some(slot) = color_textures.quant_slots[quant_index]
                                && let Some(baked) = color_textures.quant_notes.get(slot)
                            {
                                (
                                    baked,
                                    color_textures
                                        .quant_pixel_notes
                                        .get(slot)
                                        .or(originalPixelTexture),
                                    color_textures
                                        .tinted_pixel_end
                                        .as_ref()
                                        .or(originalPixelEndTexture),
                                )
                            } else {
                                tint = note_color::color_from_rgb(
                                    note_color::QUANT_PALETTES[quant_index][0],
                                );
                                (
                                    color_textures
                                        .tinted_note
                                        .as_ref()
                                        .unwrap_or(originalTexture),
                                    color_textures
                                        .tinted_pixel_note
                                        .as_ref()
                                        .or(originalPixelTexture),
                                    color_textures
                                        .tinted_pixel_end
                                        .as_ref()
                                        .or(originalPixelEndTexture),
                                )
                            }
                        }
                        NoteColorStyle::Grayscale => (
                            color_textures.gray_note.as_ref().unwrap_or(originalTexture),
                            color_textures
                                .gray_pixel_note
                                .as_ref()
                                .or(originalPixelTexture),
                            color_textures
                                .gray_pixel_end
                                .as_ref()
                                .or(originalPixelEndTexture),
                        ),
                        NoteColorStyle::CharBased => {
                            tint = note_style.tint(
                                note.strumTime,
                                self.songBaseBpm,
                                &self.bpmChanges,
                                self.ClientPrefs.data.rainbowTime,
                                self.crochet,
                                self.note_color_character(note.mustPress, note.gfNote),
                            );
                            (
                                color_textures
                                    .tinted_note
                                    .as_ref()
                                    .unwrap_or(originalTexture),
                                color_textures
                                    .tinted_pixel_note
                                    .as_ref()
                                    .or(originalPixelTexture),
                                color_textures
                                    .tinted_pixel_end
                                    .as_ref()
                                    .or(originalPixelEndTexture),
                            )
                        }
                        NoteColorStyle::Rainbow => {
                            tint = note_style.tint(
                                note.strumTime,
                                self.songBaseBpm,
                                &self.bpmChanges,
                                self.ClientPrefs.data.rainbowTime,
                                self.crochet,
                                self.note_color_character(note.mustPress, note.gfNote),
                            );
                            (
                                color_textures
                                    .tinted_note
                                    .as_ref()
                                    .unwrap_or(originalTexture),
                                color_textures
                                    .tinted_pixel_note
                                    .as_ref()
                                    .or(originalPixelTexture),
                                color_textures
                                    .tinted_pixel_end
                                    .as_ref()
                                    .or(originalPixelEndTexture),
                            )
                        }
                        NoteColorStyle::Normal => (
                            originalTexture,
                            originalPixelTexture,
                            originalPixelEndTexture,
                        ),
                    }
                } else if usePalette {
                    let texture = if isHurt {
                        self.hurtNoteRgbTexture
                            .as_ref()
                            .or_else(|| self.noteRgbTextures.get(lane))
                            .unwrap_or(originalTexture)
                    } else {
                        self.noteRgbTextures.get(lane).unwrap_or(originalTexture)
                    };
                    let pixelTexture = if isHurt {
                        self.hurtPixelNoteRgbTexture
                            .as_ref()
                            .or_else(|| self.pixelNoteRgbTextures.get(lane))
                            .or(originalPixelTexture)
                    } else {
                        self.pixelNoteRgbTextures.get(lane).or(originalPixelTexture)
                    };
                    let pixelEndTexture = if isHurt {
                        self.hurtPixelNoteEndRgbTexture
                            .as_ref()
                            .or_else(|| self.pixelNoteEndRgbTextures.get(lane))
                            .or(originalPixelEndTexture)
                    } else {
                        self.pixelNoteEndRgbTextures
                            .get(lane)
                            .or(originalPixelEndTexture)
                    };
                    (texture, pixelTexture, pixelEndTexture)
                } else {
                    (
                        originalTexture,
                        originalPixelTexture,
                        originalPixelEndTexture,
                    )
                };

                note.draw(
                    texture,
                    pixelTexture,
                    pixelEndTexture,
                    atlas,
                    isPixelStage,
                    downScroll,
                    self.songSpeed,
                    self.stepCrochet,
                    songPosition,
                    strumY,
                    side_alpha,
                    tint,
                );
                rendered_notes += 1;
            }
        }
        self.renderedNotes = rendered_notes;
        self.maxRenderedNotes = self.maxRenderedNotes.max(rendered_notes);
        self.skippedNotes = skipped_notes;
        self.maxSkippedNotes = self.maxSkippedNotes.max(skipped_notes);

        // FunkinCrew Strumline uses zIndex 40 for hold covers: above note
        // heads/trails, but below note splashes (zIndex 50).
        if let Some(assets) = self.noteHoldCoverAssets.as_ref() {
            for cover in &self.noteHoldCovers {
                let side_alpha = opponent_side_alpha(
                    middle_scroll,
                    opponent_strums,
                    online_multiplayer,
                    cover.player,
                    automatic_side,
                    self.ClientPrefs.data.oppNoteAlpha,
                );
                if side_alpha <= 0.0 {
                    continue;
                }
                if let Some(strum) = self
                    .strumLineNotes
                    .iter()
                    .find(|strum| strum.player == cover.player && strum.noteData == cover.lane)
                {
                    cover.draw(assets, strum.x, strum.y);
                }
            }
        }

        // Draw splashes over the receptor using the skin configured by each note.
        for splash in &self.noteSplashes {
            let (texture, splash_atlas) = if splash.electric {
                (
                    self.noteSplashElectricTexture.as_ref(),
                    self.noteSplashElectricAtlas.as_ref(),
                )
            } else {
                (
                    self.noteSplashTexture.as_ref(),
                    self.noteSplashAtlas.as_ref(),
                )
            };
            let (Some(texture), Some(splash_atlas)) = (texture, splash_atlas) else {
                continue;
            };
            let side_alpha = opponent_side_alpha(
                middle_scroll,
                opponent_strums,
                online_multiplayer,
                splash.player,
                automatic_side,
                self.ClientPrefs.data.oppNoteAlpha,
            );
            if side_alpha <= 0.0 {
                continue;
            }
            if let Some(strum) = self
                .strumLineNotes
                .iter()
                .find(|strum| strum.player == splash.player && strum.noteData == splash.lane)
            {
                let mut splash_tint = note_color::white();
                let baked_texture = if self.disableNoteRGB {
                    None
                } else if splash.electric {
                    // Psych keeps the Hurt Note splash on its dedicated
                    // electric atlas; the lane palette is already baked there.
                    if self.isPixelStage {
                        self.noteSplashElectricPixelRgbTextures.get(splash.lane)
                    } else {
                        self.noteSplashElectricRgbTextures.get(splash.lane)
                    }
                } else if style_active {
                    match note_style {
                        NoteColorStyle::Grayscale => {
                            if self.isPixelStage {
                                color_textures.gray_pixel_splash.as_ref()
                            } else {
                                color_textures.gray_splash.as_ref()
                            }
                        }
                        NoteColorStyle::QuantBased => {
                            let baked = if splash.style_slot != usize::MAX {
                                if self.isPixelStage {
                                    color_textures.quant_pixel_splashes.get(splash.style_slot)
                                } else {
                                    color_textures.quant_splashes.get(splash.style_slot)
                                }
                            } else {
                                None
                            };
                            if baked.is_some() {
                                baked
                            } else {
                                splash_tint = splash.tint;
                                if self.isPixelStage {
                                    color_textures.tinted_pixel_splash.as_ref()
                                } else {
                                    color_textures.tinted_splash.as_ref()
                                }
                            }
                        }
                        _ => {
                            splash_tint = splash.tint;
                            if self.isPixelStage {
                                color_textures.tinted_pixel_splash.as_ref()
                            } else {
                                color_textures.tinted_splash.as_ref()
                            }
                        }
                    }
                } else if self.isPixelStage {
                    self.noteSplashPixelRgbTextures.get(splash.lane)
                } else {
                    self.noteSplashRgbTextures.get(splash.lane)
                };
                splash.draw(
                    baked_texture.unwrap_or(texture),
                    splash_atlas,
                    strum.x,
                    strum.y,
                    side_alpha,
                    splash_tint,
                );
            }
        }

        set_canvas_camera();
    }

    /// Enables or disables the fixed simulation step used by the classic
    /// renderer. While active, each captured frame advances the song by
    /// exactly `step_seconds` and the real stems are muted so the audio clock
    /// cannot drive gameplay. This mirrors JS Engine's `ffmpegMode`.
    pub fn set_render_step(&mut self, step_seconds: Option<f32>) {
        let was_rendering = self.renderStepSeconds.is_some();
        let now_rendering = step_seconds.is_some();
        self.renderStepSeconds = step_seconds;
        if now_rendering && !was_rendering {
            self.set_song_audio_volume(0.0);
        } else if was_rendering && !now_rendering {
            self.set_song_audio_volume(1.0);
        }
    }

    fn set_song_audio_volume(&self, volume: f32) {
        let volume = if self.renderStepSeconds.is_some() {
            0.0
        } else {
            volume.clamp(0.0, 1.0) * self.luaSongVolume
        };
        for sound in [
            self.instrumental.as_ref(),
            self.vocals.as_ref(),
            self.opponentVocals.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            set_sound_volume(sound, volume);
        }
    }

    fn apply_song_audio_volume(&self) {
        self.set_song_audio_volume(1.0);
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn pauseSongAudio(&self) {
        for sound in [
            self.instrumental.as_ref(),
            self.vocals.as_ref(),
            self.opponentVocals.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            pause_sound(sound);
        }
        if let Some(music) = self.luaMusic.as_ref() {
            pause_sound(music);
        }
    }

    pub fn stopSongAudio(&mut self) {
        self.videoPlayer = None;
        self.videoStartSongPositionMs = 0.0;
        self.preloadedVideoName = None;
        self.inCutscene = false;
        for sound in [
            self.instrumental.as_ref(),
            self.vocals.as_ref(),
            self.opponentVocals.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            stop_sound(sound);
        }
        if let Some(music) = self.luaMusic.take() {
            stop_sound(&music);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(playback) = self.luaMusicPlayback.take() {
                playback.stop();
            }
            for (_, sound) in self.luaTaggedSounds.drain() {
                sound.playback.stop();
            }
        }
        self.clear_lua_tagged_sounds();
        self.luaMusicFade = None;
        self.luaMusicVolume = 1.0;
        self.luaMusicPitch = 1.0;
        self.luaSongVolume = 1.0;
        self.pendingLuaMusic.clear();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.audioPlaybacks.clear();
        }
        self.songStarted = false;
        self.songLoaded = false;
        self.startedCountdown = false;
        self.countdownActive = false;
        self.countdownDelayElapsed = 0.0;
        self.countdownElapsed = 0.0;
        self.countdownLastStep = -1;
        self.paused = false;
        self.songPosition = 0.0;
        self.npsWindow.clear();
        self.npsValue = 0.0;
        self.maxNPS = 0.0;
        self.renderedNotes = 0;
        self.maxRenderedNotes = 0;
        self.skippedNotes = 0;
        self.maxSkippedNotes = 0;
    }

    #[cfg(target_arch = "wasm32")]
    pub fn pauseSongAudio(&self) {}

    #[cfg(not(target_arch = "wasm32"))]
    pub fn resumeSongAudio(&self) {
        for sound in [
            self.instrumental.as_ref(),
            self.vocals.as_ref(),
            self.opponentVocals.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            resume_sound(sound);
        }
        if let Some(music) = self.luaMusic.as_ref() {
            resume_sound(music);
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn resumeSongAudio(&self) {}

    pub fn startSongHud(&mut self) {
        self.timeBar.alpha = 1.0;
        self.timeTxt.alpha = 1.0;
    }

    pub fn set_health(&mut self, value: f32) -> f32 {
        self.health = (value * 100_000.0).round() / 100_000.0;

        if self.iconsAnimations && self.healthBar.enabled {
            if !self.ClientPrefs.data.smoothHealth {
                self.displayedHealth = self.health;
            }
            self.healthBar.updateValue(self.displayedHealth);
            self.update_health_icon_frames();
        }

        self.health
    }

    fn update_health_icon_frames(&mut self) {
        let (player_frame, opponent_frame) =
            psych_health_icon_frames(self.healthBar.percent, self.ClientPrefs.data.opponentplay);
        self.iconP1.currentFrame = player_frame;
        self.iconP2.currentFrame = opponent_frame;
        self.iconP3.currentFrame = player_frame;
        self.iconP4.currentFrame = opponent_frame;
    }

    /// Applies Psych's `healthBarStyle` to the HUD frame. Called while a song
    /// loads so the following resizeHud() centers the new texture width.
    pub async fn apply_health_bar_style(&mut self) {
        let requested = health_bar_texture_for_style(&self.ClientPrefs.data.healthBarStyle);
        if self.appliedHealthBarStyle == requested {
            return;
        }
        self.healthBar.changeImage(requested, "", "").await;
        // A missing style asset must not leave the HUD without its frame.
        if self.healthBar.bg.is_none() && requested != "healthBar" {
            self.healthBar.changeImage("healthBar", "", "").await;
        }
        self.appliedHealthBarStyle = requested.to_string();
        self.healthBar.x = (CANVAS_WIDTH - self.healthBar.width()) / 2.0;
        self.healthBar.bg_x = self.healthBar.x;
        self.healthBar.bg_y = self.healthBar.y;
        self.healthBar.updateBar();
    }

    pub fn reloadHealthBarColors(&mut self) {
        self.healthBar.leftToRight = self.ClientPrefs.data.opponentplay;
        self.healthBar.updateBar();
        self.healthBar.setColors(
            Color::from_rgba(
                self.dadHealthColorArray[0],
                self.dadHealthColorArray[1],
                self.dadHealthColorArray[2],
                255,
            ),
            Color::from_rgba(
                self.boyfriendHealthColorArray[0],
                self.boyfriendHealthColorArray[1],
                self.boyfriendHealthColorArray[2],
                255,
            ),
        );
    }

    pub fn updateScoreText(&mut self) {
        let mut str = self.ratingName.clone();
        if self.totalPlayed != 0 {
            let percent = floorDecimal(self.ratingPercent * 100.0, 2);
            str = format!("{} ({:.2}%) - {}", str, percent, self.ratingFC);
        }

        self.scoreTxt.text = score_hud_text(
            self.songScore,
            self.songMisses,
            &str,
            self.instakillOnMiss,
            self.ClientPrefs.data.showNPS,
            self.cpuControlled && self.ClientPrefs.data.botplayWatermark,
            self.npsValue,
            self.maxNPS,
        );
    }

    pub fn fullComboFunction(&mut self) {
        let sicks = self.ratingsData.first().map_or(0, |rating| rating.hits);
        let goods = self.ratingsData.get(1).map_or(0, |rating| rating.hits);
        let bads = self.ratingsData.get(2).map_or(0, |rating| rating.hits);
        let shits = self.ratingsData.get(3).map_or(0, |rating| rating.hits);

        self.ratingFC.clear();
        if self.songMisses == 0 {
            if bads > 0 || shits > 0 {
                self.ratingFC = "FC".to_string();
            } else if goods > 0 {
                self.ratingFC = "GFC".to_string();
            } else if sicks > 0 {
                self.ratingFC = "SFC".to_string();
            }
        } else if self.songMisses < 10 {
            self.ratingFC = "SDCB".to_string();
        } else {
            self.ratingFC = "Clear".to_string();
        }
    }

    pub fn RecalculateRating(&mut self, miss: bool) {
        // Psych exposes the current score/misses/combo before asking scripts,
        // and a Function_Stop skips only the rating recomputation.
        let mut stopped = false;
        // Keep the callback live but prevent scripts that write score/misses
        // from recursively triggering onRecalculateRating forever.
        if !self.dispatchingRatingCallback {
            self.update_script_globals(self.scriptLastStep);
            self.dispatchingRatingCallback = true;
            let response =
                self.dispatch_script_callback_with_options("onRecalculateRating", &[], true);
            self.dispatchingRatingCallback = false;
            stopped = script_function_stop(&response);
        }

        if !stopped {
            self.ratingName = "?".to_string();
            if self.totalPlayed != 0 {
                self.ratingPercent = (self.totalNotesHit / self.totalPlayed as f32).clamp(0.0, 1.0);
                self.ratingName =
                    rating_quotes::rating_name_for_quotes(&self.ratingQuotes, self.ratingPercent);
            } else {
                self.ratingPercent = 0.0;
            }
            self.fullComboFunction();
        }

        self.update_score(miss);
    }

    /// Psych's `updateScore`: `preUpdateScore` may cancel the HUD refresh,
    /// then the score text bounces and `onUpdateScore` observes the result.
    fn update_score(&mut self, miss: bool) {
        for (name, value) in [
            ("score", ScriptValue::Integer(self.songScore as i64)),
            ("misses", ScriptValue::Integer(self.songMisses as i64)),
            ("songMisses", ScriptValue::Integer(self.songMisses as i64)),
            ("hits", ScriptValue::Integer(self.songHits as i64)),
            ("songHits", ScriptValue::Integer(self.songHits as i64)),
            ("combo", ScriptValue::Integer(self.combo as i64)),
            ("rating", ScriptValue::Number(self.ratingPercent as f64)),
            (
                "ratingPercent",
                ScriptValue::Number(self.ratingPercent as f64),
            ),
            ("ratingName", ScriptValue::String(self.ratingName.clone())),
            ("ratingFC", ScriptValue::String(self.ratingFC.clone())),
            ("totalPlayed", ScriptValue::Integer(self.totalPlayed as i64)),
            (
                "totalNotesHit",
                ScriptValue::Number(self.totalNotesHit as f64),
            ),
        ] {
            for error in self.scriptManager.set_global_on_all(name, &value) {
                eprintln!("Lua global error: {error}");
            }
        }

        let response = self.dispatch_script_callback_with_options(
            "preUpdateScore",
            &[ScriptValue::Boolean(miss)],
            true,
        );
        if script_function_stop(&response) {
            return;
        }

        self.updateScoreText();
        if !miss && !self.cpuControlled {
            self.doScoreBop();
        }
        self.dispatch_script_callback("onUpdateScore", &[ScriptValue::Boolean(miss)]);
    }

    pub fn doScoreBop(&mut self) {
        if !self.ClientPrefs.data.scoreZoom {
            return;
        }
        self.scoreTxt.scale = 1.075;
        self.scoreTxtTween = 0.2;
    }

    /// Loads the judgement HUD textures once per song. Botplay can hit many
    /// notes in a single frame; loading these PNGs for every note caused
    /// disk I/O spikes and frame drops.
    async fn preload_judgement_textures(&mut self) {
        let ui_folder = if self.stageUI != "normal" {
            format!("{}UI/", self.uiPrefix)
        } else {
            String::new()
        };
        let antialias = if self.stageUI != "normal" {
            !self.isPixelStage
        } else {
            self.ClientPrefs.data.antialiasing
        };
        let is_pixel_stage = self.isPixelStage;
        let mut names = self
            .ratingsData
            .iter()
            .map(|rating| rating.image.clone())
            .collect::<Vec<_>>();
        names.push("miss".to_string());
        names.push("combo".to_string());
        names.extend((0..=9).map(|digit| format!("num{digit}")));
        for name in names {
            let _ = self
                .popup_texture(&name, &ui_folder, is_pixel_stage, antialias)
                .await;
        }
    }

    async fn popup_texture(
        &mut self,
        name: &str,
        ui_folder: &str,
        is_pixel_stage: bool,
        antialias: bool,
    ) -> Option<Texture2D> {
        let style = self.ClientPrefs.data.ratingType.trim().to_ascii_lowercase();
        let style = style.replace(' ', "-");
        let prefix = format!("ratings/{style}/");
        let cache_key = format!("{prefix}{name}");
        if let Some(cached) = self.popupTextures.get(&cache_key) {
            return cached.clone();
        }
        let ui_postfix = self.uiPostfix.clone();
        let texture = HudPopup::load_texture_with_prefix(
            name,
            &prefix,
            ui_folder,
            &ui_postfix,
            is_pixel_stage,
            antialias,
        )
        .await;
        self.popupTextures.insert(cache_key, texture.clone());
        texture
    }

    /// JS Engine's "Show MS Popup": a short-lived text next to the judgement
    /// that reports how early or late the note was hit.
    fn spawn_ms_popup(&mut self, note_diff: f32, rating: &str, playback_rate: f32) {
        let playback_rate = playback_rate.max(0.001);
        let text = if self.cpuControlled {
            "0 MS (Bot)".to_string()
        } else {
            // Psych displays the early/late offset after dividing by the
            // playback rate, with late hits as positive milliseconds.
            format!("{:.3} MS", -note_diff / playback_rate)
        };
        let combo_shift = if self.combo >= 10_000 {
            30.0 * self.combo.to_string().len().saturating_sub(4) as f32
        } else {
            0.0
        };
        let x =
            CANVAS_WIDTH * 0.35 + 80.0 + self.ClientPrefs.data.comboOffset[0] as f32 + combo_shift;
        // MSText centers itself on camHUD and then tweens 8 pixels down.
        let y = CANVAS_HEIGHT * 0.5 + 8.0 - self.ClientPrefs.data.comboOffset[1] as f32;
        let mut popup = HudTextPopup::new(&text, x, y, 20);
        popup.color = ms_popup_color(rating);
        popup.startDelay = 1.4 / playback_rate;
        popup.fadeDuration = 0.2 / playback_rate;
        self.textPopups.push(popup);
    }

    fn spawn_simple_popup(
        &mut self,
        rating: &str,
        combo: i32,
        playback_rate: f32,
        is_pixel_stage: bool,
    ) {
        if self.ClientPrefs.data.hideHud || (!self.showRating && !self.showComboNum) {
            return;
        }
        let mut lines: Vec<String> = Vec::new();
        if self.showRating {
            lines.push(simple_rating_text(rating).to_string());
        }
        if self.showComboNum {
            lines.push(combo.to_string());
        }
        let text = lines.join("\n");
        let size = if is_pixel_stage { 28 } else { 32 };
        let mut popup = HudTextPopup::new(&text, CANVAS_WIDTH * 0.5, CANVAS_HEIGHT * 0.5, size);
        popup.color = simple_rating_color(rating);
        popup.velocity = vec2(0.0, -40.0 * playback_rate);
        popup.acceleration = vec2(0.0, 100.0 * playback_rate * playback_rate);
        popup.startDelay = self.crochet * 0.002 / playback_rate.max(0.001);
        popup.fadeDuration = 0.35 / playback_rate.max(0.001);
        self.textPopups.push(popup);
    }

    /// Psych's optional MISS judgement. Uses the `miss` sprite when the active
    /// rating style provides one and falls back to a text popup otherwise.
    async fn pop_up_miss(&mut self, count: usize) {
        if count == 0 || self.ClientPrefs.data.hideHud || !self.showRating {
            return;
        }
        let playbackRate = self.playbackRate.max(0.001);
        let negative_combo = -(count.min(i32::MAX as usize) as i32);
        if !self.ClientPrefs.data.comboStacking {
            self.comboGroup.clear();
            self.textPopups.clear();
        }
        if self.ClientPrefs.data.simplePopups {
            self.spawn_simple_popup("miss", negative_combo, playbackRate, self.isPixelStage);
            return;
        }

        let ui_folder = if self.stageUI != "normal" {
            format!("{}UI/", self.uiPrefix)
        } else {
            String::new()
        };
        let antialias = if self.stageUI != "normal" {
            !self.isPixelStage
        } else {
            self.ClientPrefs.data.antialiasing
        };
        let is_pixel_stage = self.isPixelStage;
        let placement = CANVAS_WIDTH * 0.35;
        let center_y = CANVAS_HEIGHT * 0.5;
        let comboOffset = self.ClientPrefs.data.comboOffset;
        let daPixelZoom = 6.0;

        let mut rating = self
            .popup_texture("miss", &ui_folder, is_pixel_stage, antialias)
            .await
            .map(|texture| HudPopup::from_texture("miss", texture));

        if let Some(rating) = rating.as_mut() {
            rating.x = placement - 40.0 + comboOffset[0] as f32;
            rating.y = center_y - rating.texture.height() * 0.5 - 60.0 - comboOffset[1] as f32;
            rating.scale = if is_pixel_stage {
                daPixelZoom * 0.85
            } else {
                0.7
            };
            rating.acceleration.y = 550.0 * playbackRate * playbackRate;
            rating.velocity.y = -macroquad::rand::gen_range(140.0, 176.0) * playbackRate;
            rating.velocity.x = -macroquad::rand::gen_range(0.0, 10.0) * playbackRate;
            rating.visible = !self.ClientPrefs.data.hideHud && self.showRating;
            rating.startDelay = self.crochet * 0.001 / playbackRate;
            rating.fadeDuration = 0.2 / playbackRate;
        }

        if let Some(rating) = rating {
            self.comboGroup.push(rating);
        } else {
            self.spawn_simple_popup("miss", negative_combo, playbackRate, is_pixel_stage);
        }
    }

    pub async fn popUpScore(&mut self, strumTime: f32, ratingDisabled: bool) {
        self.pop_up_score(strumTime, ratingDisabled, false, false)
            .await;
    }

    /// `defer_rating` lets Botplay judge a whole frame's notes before doing
    /// one rating recalculation instead of one per note. `skip_popup` keeps
    /// the judgement and score but skips the visual popups (LESS Botplay Lag).
    async fn pop_up_score(
        &mut self,
        strumTime: f32,
        ratingDisabled: bool,
        defer_rating: bool,
        skip_popup: bool,
    ) {
        let playbackRate = self.playbackRate.max(0.001);
        let signed_note_diff = strumTime - self.songPosition - self.ClientPrefs.data.noteOffset
            + self.ClientPrefs.data.ratingOffset;
        let noteDiff = signed_note_diff.abs();

        // Conductor.judgeNote keeps the same ordered windows as Psych Engine:
        // sick -> good -> bad -> shit (the last rating is the fallback).
        let daRating = Conductor::judgeNote(&self.ratingsData, noteDiff / playbackRate);
        self.lastJudgementNoteSplash = daRating.noteSplash;
        self.totalNotesHit += daRating.ratingMod;

        if !ratingDisabled
            && let Some(rating) = self
                .ratingsData
                .iter_mut()
                .find(|rating| rating.name == daRating.name)
        {
            rating.hits += 1;
        }

        if !self.cpuControlled {
            self.songScore += daRating.score;
            if !ratingDisabled {
                self.songHits += 1;
                self.totalPlayed += 1;
                if !defer_rating {
                    self.RecalculateRating(false);
                }
            }
        }

        if skip_popup {
            if !defer_rating {
                self.updateScoreText();
            }
            return;
        }

        let uiFolder = if self.stageUI != "normal" {
            format!("{}UI/", self.uiPrefix)
        } else {
            String::new()
        };
        let antialias = if self.stageUI != "normal" {
            !self.isPixelStage
        } else {
            self.ClientPrefs.data.antialiasing
        };
        let is_pixel_stage = self.isPixelStage;

        if !self.ClientPrefs.data.comboStacking {
            self.comboGroup.clear();
            self.textPopups.clear();
        }

        if self.ClientPrefs.data.showMS && !self.ClientPrefs.data.hideHud {
            self.spawn_ms_popup(signed_note_diff, &daRating.name, playbackRate);
        }

        let placement = CANVAS_WIDTH * 0.35;
        let center_y = CANVAS_HEIGHT * 0.5;
        let comboOffset = self.ClientPrefs.data.comboOffset;
        let daPixelZoom = 6.0;

        if self.ClientPrefs.data.simplePopups {
            self.spawn_simple_popup(&daRating.name, self.combo, playbackRate, is_pixel_stage);
            if !defer_rating {
                self.updateScoreText();
            }
            return;
        }

        // Rating sprite: same placement, scale, acceleration and fade delay as popUpScore().
        let mut rating = self
            .popup_texture(&daRating.image, &uiFolder, is_pixel_stage, antialias)
            .await
            .map(|texture| HudPopup::from_texture(&daRating.image, texture));

        if let Some(rating) = rating.as_mut() {
            rating.x = placement - 40.0 + comboOffset[0] as f32;
            rating.y = center_y - rating.texture.height() * 0.5 - 60.0 - comboOffset[1] as f32;
            rating.scale = if is_pixel_stage {
                daPixelZoom * 0.85
            } else {
                0.7
            };
            rating.acceleration.y = 550.0 * playbackRate * playbackRate;
            rating.velocity.y = -macroquad::rand::gen_range(140.0, 176.0) * playbackRate;
            rating.velocity.x = -macroquad::rand::gen_range(0.0, 10.0) * playbackRate;
            rating.visible = !self.ClientPrefs.data.hideHud && self.showRating;
            rating.startDelay = self.crochet * 0.001 / playbackRate;
            rating.fadeDuration = 0.2 / playbackRate;
        }

        // comboSpr is created for every judgement but added to comboGroup only when enabled.
        let mut comboSpr = self
            .popup_texture("combo", &uiFolder, is_pixel_stage, antialias)
            .await
            .map(|texture| HudPopup::from_texture("combo", texture));

        if let Some(comboSpr) = comboSpr.as_mut() {
            comboSpr.x = placement + comboOffset[0] as f32;
            comboSpr.y = center_y - comboSpr.texture.height() * 0.5 + 60.0 - comboOffset[1] as f32;
            comboSpr.scale = if is_pixel_stage {
                daPixelZoom * 0.85
            } else {
                0.7
            };
            comboSpr.acceleration.y =
                macroquad::rand::gen_range(200.0, 301.0) * playbackRate * playbackRate;
            comboSpr.velocity.y = -macroquad::rand::gen_range(140.0, 161.0) * playbackRate;
            comboSpr.velocity.x = macroquad::rand::gen_range(1.0, 11.0) * playbackRate;
            comboSpr.visible = !self.ClientPrefs.data.hideHud && self.showCombo;
            comboSpr.startDelay = self.crochet * 0.002 / playbackRate;
            comboSpr.fadeDuration = 0.2 / playbackRate;
        }

        if let Some(rating) = rating {
            self.comboGroup.push(rating);
        }

        let separatedScore = format!("{:0>3}", self.combo.max(0));
        let mut daLoop = 0usize;
        let mut xThing = 0.0f32;

        for digit in separatedScore.chars() {
            let name = format!("num{}", digit);
            let Some(texture) = self
                .popup_texture(&name, &uiFolder, is_pixel_stage, antialias)
                .await
            else {
                daLoop += 1;
                continue;
            };
            let mut numScore = HudPopup::from_texture(&name, texture);

            numScore.x = placement + (43.0 * daLoop as f32) - 90.0 + comboOffset[2] as f32;
            numScore.y = center_y - numScore.texture.height() * 0.5 + 80.0 - comboOffset[3] as f32;
            numScore.scale = if is_pixel_stage { daPixelZoom } else { 0.5 };
            numScore.acceleration.y =
                macroquad::rand::gen_range(200.0, 301.0) * playbackRate * playbackRate;
            numScore.velocity.y = -macroquad::rand::gen_range(140.0, 161.0) * playbackRate;
            numScore.velocity.x = macroquad::rand::gen_range(-5.0, 5.0) * playbackRate;
            numScore.visible = !self.ClientPrefs.data.hideHud;
            numScore.startDelay = self.crochet * 0.002 / playbackRate;
            numScore.fadeDuration = 0.2 / playbackRate;

            let numScoreX = numScore.x;
            if self.showComboNum {
                self.comboGroup.push(numScore);
            }

            if numScoreX > xThing {
                xThing = numScoreX;
            }
            daLoop += 1;
        }

        if self.showCombo
            && let Some(mut comboSpr) = comboSpr
        {
            comboSpr.x = xThing + 50.0;
            self.comboGroup.push(comboSpr);
        }

        if !defer_rating {
            self.updateScoreText();
        }
    }

    pub fn resizeHud(&mut self) {
        let width = CANVAS_WIDTH;
        let height = CANVAS_HEIGHT;
        let showTime = time_bar_shows_text(&self.ClientPrefs.data.timeBarType);
        let showBar = time_bar_shows_bar(&self.ClientPrefs.data.timeBarType);

        self.updateTime = showTime;
        self.timeTxt.visible = showTime;
        self.timeBar.visible = showBar;
        let time_txt_base_x = Self::STRUM_X + (width / 2.0) - 248.0;
        let time_txt_base_y = if self.ClientPrefs.data.downScroll {
            height - 44.0
        } else {
            19.0
        };
        self.timeTxt.x = time_txt_base_x + self.luaTimeTxtOffset.x;
        self.timeTxt.width = 400.0;
        self.timeTxt.y = time_txt_base_y + self.luaTimeTxtOffset.y;

        self.timeTxt.size = if self.isPixelStage { 28 } else { 32 };
        if time_bar_shows_song_name(&self.ClientPrefs.data.timeBarType) {
            self.timeTxt.text = self.songName.clone();
            self.timeTxt.size = 24;
            self.timeTxt.y += 3.0;
        }
        self.timeBar.x = (width - self.timeBar.width()) / 2.0 + self.luaTimeBarOffset.x;
        self.timeBar.y = time_txt_base_y
            + (if time_bar_shows_song_name(&self.ClientPrefs.data.timeBarType) {
                3.0
            } else {
                0.0
            })
            + (self.timeTxt.height() / 4.0)
            + self.luaTimeBarOffset.y;
        self.timeBar.bg_x = self.timeBar.x;
        self.timeBar.bg_y = self.timeBar.y;

        let health_bar_base_y = height
            * if self.ClientPrefs.data.downScroll {
                0.11
            } else {
                0.89
            };
        self.healthBar.x = (width - self.healthBar.width()) / 2.0 + self.luaHealthBarOffset.x;
        self.healthBar.y = health_bar_base_y + self.luaHealthBarOffset.y;
        self.healthBar.bg_x = self.healthBar.x;
        self.healthBar.bg_y = self.healthBar.y;
        self.healthBar.visible = !self.ClientPrefs.data.hideHud;
        self.healthBar.alpha = self.ClientPrefs.data.healthBarAlpha;

        self.iconP1.y = self.healthBar.y - 75.0 + self.luaIconP1Offset.y;
        self.iconP2.y = self.healthBar.y - 75.0 + self.luaIconP2Offset.y;
        self.iconP1.visible = !self.ClientPrefs.data.hideHud;
        self.iconP2.visible = !self.ClientPrefs.data.hideHud;
        self.iconP1.alpha = self.ClientPrefs.data.healthBarAlpha;
        self.iconP2.alpha = self.ClientPrefs.data.healthBarAlpha;

        self.scoreTxt.x = self.luaScoreTxtOffset.x;
        self.scoreTxt.y = self.healthBar.y + 40.0 + self.luaScoreTxtOffset.y;
        self.scoreTxt.width = width;
        self.scoreTxt.size = if self.isPixelStage { 18 } else { 20 };
        self.scoreTxt.visible = !self.ClientPrefs.data.hideHud;

        // JS Engine's renderedTxt sits at healthBarBG.y - 50, or healthBar.y
        // + 50 with downscroll. Rust's healthBar.y matches healthBarBG.y, while
        // JS creates the fill bar 4px below it.
        self.statsTxt.x = 0.0;
        self.statsTxt.width = width;
        self.statsTxt.size = 32;
        self.statsTxt.y = if self.ClientPrefs.data.downScroll {
            self.healthBar.y + 54.0
        } else {
            self.healthBar.y - 50.0
        };

        self.scoreTxtOriginY = if self.ClientPrefs.data.downScroll {
            120.0
        } else {
            700.0
        };

        self.botplayTxt.x = 400.0;
        self.botplayTxt.width = (width - 800.0).max(0.0);
        self.botplayTxt.visible = self.cpuControlled && self.ClientPrefs.data.botplayWatermark;
        self.botplayTxt.y = if self.mobileHudLayout {
            if self.ClientPrefs.data.downScroll {
                self.timeBar.y - 78.0
            } else {
                self.timeBar.y + 55.0
            }
        } else if self.ClientPrefs.data.downScroll {
            self.healthBar.y + 70.0
        } else {
            self.healthBar.y - 90.0
        };
    }

    pub fn update_hud(&mut self, elapsed: f32) {
        self.resizeHud();

        if !self.paused && self.updateTime {
            let curTime = (self.songPosition - self.ClientPrefs.data.noteOffset).max(0.0);
            self.songPercent = if self.songLength > 0.0 {
                (curTime / self.songLength).clamp(0.0, 1.0)
            } else {
                0.0
            };

            if self.ClientPrefs.data.timeBarType != "Song Name" {
                self.timeTxt.text = time_bar_text(
                    &self.ClientPrefs.data.timeBarType,
                    &self.songName,
                    curTime,
                    self.songLength,
                );
            }
        }

        self.timeBar.updateValue(self.songPercent);
        if self.ClientPrefs.data.smoothHealth {
            self.displayedHealth = smooth_health_step(
                self.displayedHealth,
                self.health,
                self.ClientPrefs.data.framerate,
            );
        } else {
            self.displayedHealth = self.health;
        }
        self.healthBar.updateValue(self.displayedHealth);

        if !self.paused {
            // JS Engine keeps hits whose time + 1000 >= round(songPosition).
            let nps_time = self.songPosition.round();
            self.npsWindow.retain(|hit| *hit + 1000.0 >= nps_time);
            self.npsValue = self.npsWindow.len() as f32;
            self.maxNPS = self.maxNPS.max(self.npsValue);
        }
        // JS Engine rebuilds scoreTxt every frame, so NPS decays even while no
        // notes are being hit.
        self.updateScoreText();

        let total_notes = self.notes.len()
            + self
                .notes
                .iter()
                .filter(|note| note.sustainLength > 0.0)
                .count();
        self.statsTxt.text = rendered_notes_hud_text(
            self.renderedNotes,
            self.skippedNotes,
            self.maxRenderedNotes,
            self.maxSkippedNotes,
            total_notes,
            self.ClientPrefs.data.ffmpegMode,
        );
        self.statsTxt.visible =
            !self.ClientPrefs.data.hideHud && self.ClientPrefs.data.showRenderedNotes;

        if self.botplayTxt.visible {
            if self.ClientPrefs.data.botTxtFade {
                self.botplaySine += 180.0 * elapsed;
                let wave =
                    (std::f32::consts::PI * self.botplaySine / 180.0 * self.playbackRate).sin();
                self.botplayTxt.alpha = (1.0 - wave).clamp(0.0, 1.0);
            } else {
                self.botplayTxt.alpha = 1.0;
            }
        }

        self.update_health_icon_frames();

        self.iconP1.update(elapsed, self.playbackRate);
        self.iconP2.update(elapsed, self.playbackRate);
        self.iconP3.update(elapsed, self.playbackRate);
        self.iconP4.update(elapsed, self.playbackRate);
        self.updateIconsPosition();

        for text in self.scoreTxtOthers.values_mut() {
            let damping = (-elapsed * 9.0 * self.playbackRate.max(0.0)).exp();
            text.scale = 1.0 + (text.scale - 1.0) * damping;
        }

        self.scoreTxtOthersTween.retain(|_, remaining| {
            *remaining -= elapsed;
            *remaining > 0.0
        });

        self.comboGroup.retain_mut(|popup| popup.update(elapsed));
        self.textPopups.retain_mut(|popup| popup.update(elapsed));

        if self.scoreTxtTween > 0.0 {
            self.scoreTxtTween = (self.scoreTxtTween - elapsed).max(0.0);
            self.scoreTxt.scale = 1.0 + 0.075 * (self.scoreTxtTween / 0.2).clamp(0.0, 1.0);
        } else {
            self.scoreTxt.scale = 1.0;
        }
    }

    pub fn updateIconsPosition(&mut self) {
        let iconOffset = 26.0;
        self.iconP1.x = self.healthBar.barCenter + (150.0 * self.iconP1.scale - 150.0) / 2.0
            - iconOffset
            + self.luaIconP1Offset.x;
        self.iconP2.x =
            self.healthBar.barCenter - (150.0 * self.iconP2.scale) / 2.0 - iconOffset * 2.0
                + self.luaIconP2Offset.x;
        self.iconP3.x = self.healthBar.barCenter + (150.0 * self.iconP3.scale - 150.0) / 2.0
            - iconOffset
            + self.luaIconP3Offset.x;
        self.iconP4.x =
            self.healthBar.barCenter - (150.0 * self.iconP4.scale) / 2.0 - iconOffset * 2.0
                + self.luaIconP4Offset.x;
    }

    pub fn updateIconsScale(&mut self, elapsed: f32) {
        self.iconP1.update(elapsed, self.playbackRate);
        self.iconP2.update(elapsed, self.playbackRate);
        self.iconP3.update(elapsed, self.playbackRate);
        self.iconP4.update(elapsed, self.playbackRate);
    }

    /// Draws Psych's lower HUD layer before notes and receptors.
    /// Judgements, health bar, icons and score text must stay behind the note field.
    pub fn draw_hud_behind_notes(&mut self) {
        if self.camera.hudAlpha <= 0.0 {
            return;
        }
        self.resizeHud();
        self.updateIconsPosition();
        self.begin_hud_camera();

        self.draw_lua_hud_sprites(false);

        // Judgement popups are underneath the receptors and moving notes.
        for popup in &self.comboGroup {
            popup.draw();
        }
        let font = self.selectedFont();
        for popup in &self.textPopups {
            popup.draw(font);
        }

        self.healthBar.draw();
        self.draw_lua_hud_ordered(&self.luaHudAfterHealthBar);
        for (tag, icon) in [
            ("iconP1", &self.iconP1),
            ("iconP2", &self.iconP2),
            ("iconP3", &self.iconP3),
            ("iconP4", &self.iconP4),
        ] {
            let material = self.sprite_shader_material(tag, (icon.frameWidth, icon.frameHeight));
            icon.draw(material.as_ref());
        }
        self.scoreTxt.draw(self.selectedFont());

        for score_text in self.scoreTxtOthers.values() {
            score_text.draw(self.selectedFont());
        }
        self.draw_lua_hud_ordered(&self.luaHudBeforeNotes);

        set_canvas_camera();
    }

    /// Draws the remaining HUD layer after notes and receptors.
    pub fn draw_hud(&mut self) {
        if self.camera.hudAlpha <= 0.0 {
            return;
        }
        self.resizeHud();
        self.updateIconsPosition();
        self.begin_hud_camera();

        self.timeBar.draw();
        self.timeTxt.draw(self.selectedFont());
        self.botplayTxt.draw(self.selectedFont());
        self.statsTxt.draw(self.selectedFont());

        for text in &self.luaTexts {
            let in_custom_substate = self
                .luaCustomSubstate
                .as_ref()
                .is_some_and(|substate| substate.display_order.iter().any(|tag| tag == &text.tag));
            if text.camera.is_none() && !in_custom_substate {
                text.draw(self.selectedFont());
            }
        }
        self.draw_lua_hud_sprites(true);
        // Extra native Rust cameras are composited last, like Psych's camOther.
        for camera in self.luaRustCameras.values() {
            for tag in &camera.attached_texts {
                if let Some(text) = self.luaTexts.iter().find(|text| text.tag == *tag) {
                    if text.camera.as_deref() == Some(camera.tag.as_str()) {
                        text.draw(self.selectedFont());
                    }
                }
            }
        }
        set_canvas_camera();
        if let Some(effect) = self.camera.hudOverlay {
            let mut color = effect.color;
            color.a *= effect.alpha;
            draw_rectangle(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT, color);
        }
    }

    pub fn updateTeamSide(&mut self, isRight: bool, players: &[OnlinePlayerScore], miss: bool) {
        let sidePlayers: Vec<&OnlinePlayerScore> = players
            .iter()
            .filter(|player| player.bfSide == isRight)
            .collect();
        if sidePlayers.is_empty() {
            return;
        }

        let sideNames: Vec<&str> = sidePlayers
            .iter()
            .map(|player| player.name.as_str())
            .collect();
        let sideScores: Vec<f32> = sidePlayers
            .iter()
            .map(|player| player.score as f32)
            .collect();
        let sideMisses: Vec<f32> = sidePlayers
            .iter()
            .map(|player| player.misses as f32)
            .collect();
        let sideAccuracy: Vec<f32> = sidePlayers
            .iter()
            .map(|player| player.ratingPercent * 100.0)
            .collect();
        let sidePing: Vec<String> = sidePlayers
            .iter()
            .map(|player| format!("{}ms", player.ping))
            .collect();
        let sideFP: Vec<f32> = sidePlayers
            .iter()
            .map(|player| player.songPoints as f32)
            .collect();

        let key = if isRight { "RIGHTSIDE" } else { "LEFTSIDE" };
        let mut text = format!(
            "{}\nScore: {}\nMisses: {}\nAccuracy: {:.2}%",
            sideNames.join(" & "),
            formatMoney(averageOf(&sideScores)),
            averageOf(&sideMisses).round() as i32,
            floorDecimal(averageOf(&sideAccuracy), 2)
        );

        if self.ClientPrefs.data.showFP {
            text.push_str(&format!("\nFP: {}", averageOf(&sideFP).round() as i32));
        }
        text.push_str(&format!("\nPing: {}", sidePing.join(" & ")));

        let entry = self
            .scoreTxtOthers
            .entry(key.to_string())
            .or_insert_with(|| {
                let mut line = HudText::new(0.0, 0.0, CANVAS_WIDTH, "", 18);
                line.alignment = if isRight {
                    HudTextAlign::Right
                } else {
                    HudTextAlign::Left
                };
                line.offsetX = if isRight { 30.0 } else { -30.0 };
                line.borderSize = 1.25;
                line.visible = !self.ClientPrefs.data.hideHud;
                line
            });
        entry.text = text;
        entry.y = self.scoreTxtOriginY - entry.height();
        entry.width = CANVAS_WIDTH;
        entry.visible = !self.ClientPrefs.data.hideHud;

        if !miss {
            self.doTweenScore(key);
        }
    }

    pub fn updateScoreSID(
        &mut self,
        player: &OnlinePlayerScore,
        countSide: usize,
        miss: bool,
        isSelf: bool,
    ) {
        let percent = floorDecimal(player.ratingPercent * 100.0, 2);
        let mut ratingText = if player.ratingName.is_empty() {
            "?".to_string()
        } else {
            player.ratingName.clone()
        };

        if player.ratingPercent.is_finite() {
            ratingText = format!("{} ({:.2}%) - {}", ratingText, percent, player.ratingFC);
        }

        let text = if countSide > 1 {
            format!(
                "{}: {} | {} M | {:.2}% - {}{} | {}ms",
                player.name,
                formatMoney(player.score as f32),
                player.misses,
                percent,
                player.ratingFC,
                if self.ClientPrefs.data.showFP {
                    format!(" | {}FP", player.songPoints)
                } else {
                    String::new()
                },
                player.ping
            )
        } else {
            format!(
                "{}\nScore: {}\nMisses: {}\nRating: {}{}\nPing: {}",
                player.name,
                formatMoney(player.score as f32),
                player.misses,
                ratingText,
                if self.ClientPrefs.data.showFP {
                    format!("\nFP: {}", player.songPoints)
                } else {
                    String::new()
                },
                player.ping
            )
        };

        let sid = player.sid.clone();
        let isRight = player.bfSide;
        let entry = self.scoreTxtOthers.entry(sid.clone()).or_insert_with(|| {
            let mut line = HudText::new(
                0.0,
                0.0,
                CANVAS_WIDTH,
                "",
                if countSide > 1 { 16 } else { 18 },
            );
            line.alignment = if isRight {
                HudTextAlign::Right
            } else {
                HudTextAlign::Left
            };
            line.offsetX = if isRight { 30.0 } else { -30.0 };
            line.borderSize = 1.25;
            line.visible = !self.ClientPrefs.data.hideHud;
            line
        });

        entry.text = text;
        entry.size = if countSide > 1 { 16 } else { 18 };
        entry.width = CANVAS_WIDTH;
        entry.y = self.scoreTxtOriginY - (player.ox as f32 * 20.0) - entry.height();
        entry.color = if isSelf { YELLOW } else { WHITE };
        entry.visible = !self.ClientPrefs.data.hideHud;

        if !miss {
            self.doTweenScore(&sid);
        }
    }

    pub fn doTweenScore(&mut self, sid: &str) {
        if self.ClientPrefs.data.scoreZoom {
            if let Some(text) = self.scoreTxtOthers.get_mut(sid) {
                text.scale = 1.025;
            }
            self.scoreTxtOthersTween.insert(sid.to_string(), 0.2);
        }
    }

    fn selectedFont(&self) -> Option<&Font> {
        if self.isPixelStage {
            self.pixelFont.as_ref().or(self.hudFont.as_ref())
        } else {
            self.hudFont.as_ref()
        }
    }

    pub async fn setStageUI(&mut self, stage_ui: &str) {
        self.stageUI = stage_ui.to_string();
        self.uiPrefix = if stage_ui == "normal" {
            String::new()
        } else {
            stage_ui
                .split("-pixel")
                .next()
                .unwrap_or("")
                .trim()
                .to_string()
        };
        self.uiPostfix = if stage_ui == "pixel" || stage_ui.ends_with("-pixel") {
            "-pixel".to_string()
        } else {
            String::new()
        };
        self.isPixelStage = stage_ui == "pixel" || stage_ui.ends_with("-pixel");
        for note in &mut self.notes {
            note.apply_stage_scale(self.isPixelStage);
        }
        for strum in &mut self.strumLineNotes {
            strum.apply_stage_scale(self.isPixelStage);
        }
        // The HUD asset folder changed; drop cached judgement popups.
        self.popupTextures.clear();

        self.healthBar
            .changeImage("healthBar", &self.uiPrefix, &self.uiPostfix)
            .await;
        self.timeBar
            .changeImage("timeBar", &self.uiPrefix, &self.uiPostfix)
            .await;

        self.resizeHud();
        self.reloadHealthBarColors();
    }

    pub fn changeBoyfriendIcon(&mut self, character: &str, character_id: &str) {
        // Psych only swaps icons for Boyfriend variants and keeps the
        // character icon when the selected style asset is not installed.
        let icon = bf_icon_style_name(character_id, &self.ClientPrefs.data.bfIconStyle)
            .filter(|icon| HealthIcon::icon_asset_exists(icon))
            .unwrap_or(character);
        self.iconP1.changeIcon(icon);
        self.iconP3.changeIcon(icon);
    }

    pub fn changeOpponentIcon(&mut self, character: &str) {
        self.iconP2.changeIcon(character);
        self.iconP4.changeIcon(character);
    }
}

fn automatic_strum_side(opponent_play: bool) -> usize {
    if opponent_play { 1 } else { 0 }
}

/// Psych PlayState's BF Icon Style switch. Modded characters keep their own
/// health icon; only Boyfriend variants use the selected style texture.
fn bf_icon_style_name(character: &str, style: &str) -> Option<&'static str> {
    let character = character.trim().to_ascii_lowercase();
    if !character.starts_with("bf") && !character.starts_with("boyfriend") {
        return None;
    }
    match style {
        "VS Nonsense V2" => Some("bfnonsense"),
        "Leather Engine" => Some("bfleather"),
        "Doki Doki+" => Some("bfdoki"),
        "Mic'd Up" => Some("bfmup"),
        "FPS Plus" => Some("bffps"),
        "OS 'Engine'" => Some("bfos"),
        _ => None,
    }
}

/// Psych keeps the automatic side at 0.35 alpha when middlescroll is active.
/// Online layouts keep their existing full opacity.
fn opponent_side_alpha(
    middle_scroll: bool,
    opponent_strums: bool,
    online_multiplayer: bool,
    side: usize,
    automatic_side: usize,
    opponent_alpha: f32,
) -> f32 {
    if online_multiplayer || side != automatic_side {
        return 1.0;
    }
    if !opponent_strums {
        0.0
    } else if middle_scroll {
        opponent_alpha.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

fn is_hidden_opponent_effect(
    online_multiplayer: bool,
    opponent_strums: bool,
    opponent_play: bool,
    side: usize,
) -> bool {
    !online_multiplayer && !opponent_strums && side.min(1) == automatic_strum_side(opponent_play)
}

/// Enforce a per-receptor FIFO limit. `limit <= 0` means unlimited.
fn trim_receptor_effects<T, F>(effects: &mut Vec<T>, limit: i32, mut matches_receptor: F)
where
    F: FnMut(&T) -> bool,
{
    if limit <= 0 {
        return;
    }
    let limit = limit as usize;
    while effects
        .iter()
        .filter(|effect| matches_receptor(*effect))
        .count()
        >= limit
    {
        let Some(index) = effects.iter().position(|effect| matches_receptor(effect)) else {
            break;
        };
        effects.remove(index);
    }
}

fn online_is_local_note(must_press: bool, online_multiplayer: bool, role_opponent: bool) -> bool {
    if online_multiplayer {
        must_press != role_opponent
    } else {
        must_press
    }
}
fn online_note_strum_side(
    must_press: bool,
    opponent_play: bool,
    online_multiplayer: bool,
    role_opponent: bool,
    one_lane_mode: bool,
) -> usize {
    if !online_multiplayer {
        return psych_note_strum_side(must_press, opponent_play);
    }
    let local_side = if role_opponent { 0 } else { 1 };
    if one_lane_mode {
        return local_side;
    }
    if online_is_local_note(must_press, true, role_opponent) {
        local_side
    } else {
        1 - local_side
    }
}

fn psych_note_strum_side(must_press: bool, opponent_play: bool) -> usize {
    match (must_press, opponent_play) {
        (true, false) | (false, true) => 1,
        (false, false) | (true, true) => 0,
    }
}

/// JS Engine forces botplay during Classic Rendering Mode so the capture
/// never depends on live input. Online matches stay excluded because the
/// classic renderer does not run there.
fn cpu_controlled_for_prefs(botplay: bool, ffmpeg_mode: bool, online_multiplayer: bool) -> bool {
    botplay || (ffmpeg_mode && !online_multiplayer)
}

fn psych_botplay_note_ready(
    must_press: bool,
    was_good_hit: bool,
    missed: bool,
    can_be_hit: bool,
    strum_time: f32,
    song_position: f32,
) -> bool {
    must_press && !was_good_hit && !missed && can_be_hit && strum_time <= song_position + 0.01
}

fn psych_health_after_miss(
    current: f32,
    base_damage: f32,
    multiplier: f32,
    instakill: bool,
    practice_mode: bool,
) -> f32 {
    if instakill && !practice_mode {
        0.0
    } else {
        current - base_damage.max(0.0) * multiplier.max(0.0)
    }
}

/// Psych's Opponent Health Drain stops subtracting once health reaches the
/// 10% floor, unless Practice Mode is active. Each hit removes
/// hitHealth * drainLevel.
fn psych_health_after_opponent_drain(
    current: f32,
    base_damage: f32,
    multiplier: f32,
    practice_mode: bool,
) -> f32 {
    let damage = if base_damage.is_finite() && multiplier.is_finite() {
        base_damage.max(0.0) * multiplier.max(0.0)
    } else {
        0.0
    };
    if !practice_mode && current <= 0.1 {
        current
    } else {
        ((current - damage) * 100_000.0).round() / 100_000.0
    }
}

fn psych_health_icon_frames(percent: f32, opponent_play: bool) -> (usize, usize) {
    if opponent_play {
        (usize::from(percent > 80.0), usize::from(percent < 20.0))
    } else {
        (usize::from(percent < 20.0), usize::from(percent > 80.0))
    }
}

fn psych_health_icon_beat_rotation(beat: i64) -> f32 {
    if beat.rem_euclid(2) == 0 {
        HEALTH_ICON_BEAT_ROTATION
    } else {
        -HEALTH_ICON_BEAT_ROTATION
    }
}

fn psych_scroll_speed(chart_speed: f32, scroll_type: &str, scroll_speed: f32) -> f32 {
    let chart_speed = if chart_speed.is_finite() {
        chart_speed.max(0.0)
    } else {
        1.0
    };
    let scroll_speed = if scroll_speed.is_finite() {
        scroll_speed.max(0.01)
    } else {
        1.0
    };

    if scroll_type == "constant" {
        scroll_speed
    } else {
        chart_speed * scroll_speed
    }
}

fn parse_event_number(value: &str) -> Option<f32> {
    value
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|number| number.is_finite())
}

fn parse_event_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

/// Psych encodes each Screen Shake camera as "duration,intensity".
fn parse_screen_shake_pair(value: &str) -> (f32, f32) {
    let mut parts = value.split(',');
    let duration = parts.next().and_then(parse_event_number).unwrap_or(0.0);
    let intensity = parts.next().and_then(parse_event_number).unwrap_or(0.0);
    if duration > 0.0 && intensity != 0.0 {
        (duration, intensity)
    } else {
        (0.0, 0.0)
    }
}

fn psych_health_after_hit(current: f32, hit_health: f32, multiplier: f32, maximum: f32) -> f32 {
    let gain = if hit_health.is_finite() && multiplier.is_finite() {
        hit_health * multiplier
    } else {
        0.0
    };
    let maximum = if maximum.is_finite() { maximum } else { 2.0 };
    ((current + gain).min(maximum) * 100_000.0).round() / 100_000.0
}

fn simple_rating_text(rating: &str) -> &'static str {
    match rating {
        "perfect" => "Perfect!!!",
        "sick" => "Sick!!",
        "good" => "Good!",
        "bad" => "Bad.",
        "shit" | "crap" => "Shit.",
        "miss" => "Miss..",
        _ => "?",
    }
}

fn simple_rating_color(rating: &str) -> Color {
    match rating {
        "perfect" => YELLOW,
        "sick" => Color::new(0.0, 1.0, 1.0, 1.0),
        "good" => LIME,
        "bad" => ORANGE,
        "shit" | "crap" => RED,
        "miss" => Color::new(204.0 / 255.0, 66.0 / 255.0, 66.0 / 255.0, 1.0),
        _ => WHITE,
    }
}

/// Rating names can come from custom quote lists, so match the known prefixes
/// instead of requiring the exact lowercase keys used by the default set.
fn ms_popup_color(rating: &str) -> Color {
    let rating = rating.to_ascii_lowercase();
    if rating.contains("perfect") {
        YELLOW
    } else if rating.contains("sick") {
        Color::new(0.0, 1.0, 1.0, 1.0)
    } else if rating.contains("good") {
        LIME
    } else if rating.contains("bad") {
        ORANGE
    } else if rating.contains("shit") || rating.contains("crap") {
        RED
    } else if rating.contains("miss") {
        Color::new(204.0 / 255.0, 66.0 / 255.0, 66.0 / 255.0, 1.0)
    } else {
        WHITE
    }
}

fn ratingNameForPercent(ratingPercent: f32) -> &'static str {
    // Compatibility helper for the old hardcoded Psych thresholds. The live
    // rating name comes from the selected Rating Quotes list.
    rating_quotes::default_rating_name(ratingPercent)
}

fn averageOf(values: &[f32]) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let sum: f32 = values.iter().sum();
    if sum == 0.0 {
        return 0.0;
    }
    sum / values.len() as f32
}

fn floorDecimal(value: f32, decimals: u32) -> f32 {
    if !value.is_finite() {
        return 0.0;
    }
    let factor = 10_f32.powi(decimals as i32);
    (value * factor).floor() / factor
}

fn formatMoney(value: f32) -> String {
    let rounded = value.round() as i64;
    let negative = rounded < 0;
    let digits = rounded.unsigned_abs().to_string();
    let mut grouped = String::new();

    for (index, character) in digits.chars().rev().enumerate() {
        if index > 0 && index % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(character);
    }

    let formatted: String = grouped.chars().rev().collect();
    if negative {
        format!("-{formatted}")
    } else {
        formatted
    }
}

/// Builds the score line shared with JS Engine's `updateScore`.
fn score_hud_text(
    score: i32,
    misses: i32,
    rating: &str,
    instakill: bool,
    show_nps: bool,
    bot_prefix: bool,
    nps: f32,
    max_nps: f32,
) -> String {
    let nps_string = if show_nps {
        format!(
            " | {}NPS/Max: {}/{}",
            if bot_prefix { "Bot " } else { "" },
            formatMoney(nps),
            formatMoney(max_nps)
        )
    } else {
        String::new()
    };

    if instakill {
        format!(
            "Score: {}{} | Rating: {}",
            formatMoney(score as f32),
            nps_string,
            rating
        )
    } else {
        format!(
            "Score: {} | Misses: {}{} | Rating: {}",
            formatMoney(score as f32),
            formatMoney(misses as f32),
            nps_string,
            rating
        )
    }
}

/// Builds JS Engine's `renderedTxt`: render mode reports the current and peak
/// rendered notes plus the chart total; normal play also reports skipped notes.
fn rendered_notes_hud_text(
    rendered: usize,
    skipped: usize,
    max_rendered: usize,
    max_skipped: usize,
    total: usize,
    classic_rendering: bool,
) -> String {
    if classic_rendering {
        format!(
            "Rendered Notes: {}/{}/{}",
            formatMoney(rendered as f32),
            formatMoney(max_rendered as f32),
            formatMoney(total as f32)
        )
    } else {
        format!(
            "Rendered/Skipped: {}/{}/{}/{}",
            formatMoney(rendered as f32),
            formatMoney(skipped as f32),
            formatMoney(max_rendered as f32),
            formatMoney(max_skipped as f32)
        )
    }
}

fn time_bar_shows_text(kind: &str) -> bool {
    kind != "Disabled"
}

fn time_bar_shows_bar(kind: &str) -> bool {
    time_bar_shows_text(kind) && !kind.ends_with("(No Bar)")
}

fn time_bar_shows_song_name(kind: &str) -> bool {
    matches!(kind, "Song Name" | "Song Name + Time")
}

/// Maps Psych's `healthBarStyle` preference to its HUD frame texture.
fn health_bar_texture_for_style(style: &str) -> &'static str {
    match style.trim().to_ascii_lowercase().as_str() {
        "dave engine" => "DnBHealthBar",
        "doki doki+" => "dokiHealthBar",
        _ => "healthBar",
    }
}

fn format_time_ms(milliseconds: f32) -> String {
    formatTime((milliseconds / 1000.0).floor().max(0.0) as u32)
}

fn smooth_health_step(current: f32, target: f32, framerate: i32) -> f32 {
    let rate = framerate.clamp(60, 240) as f32 / 60.0;
    let t = (0.1 / rate).clamp(0.0, 1.0);
    current + (target - current) * t
}

fn time_bar_text(kind: &str, song_name: &str, elapsed_ms: f32, total_ms: f32) -> String {
    match kind {
        "Time Left" | "Time Left (No Bar)" => format_time_ms((total_ms - elapsed_ms).max(0.0)),
        "Time Elapsed" | "Time Elapsed (No Bar)" => format_time_ms(elapsed_ms),
        "Song Name" => song_name.to_string(),
        "Song Name + Time" => format!("{}  {}", song_name, format_time_ms(elapsed_ms)),
        "Modern Time" | "Modern Time (No Bar)" => {
            format!(
                "{} / {}",
                format_time_ms(elapsed_ms),
                format_time_ms(total_ms)
            )
        }
        _ => format_time_ms((total_ms - elapsed_ms).max(0.0)),
    }
}

fn formatTime(seconds: u32) -> String {
    let minutes = seconds / 60;
    let remaining = seconds % 60;
    format!("{:02}:{:02}", minutes, remaining)
}

#[cfg(test)]
mod tests {
    use super::{
        LUA_SPRITE_VERTEX_SHADER, ScriptValue, active_note_start, argb_color, automatic_strum_side,
        bf_icon_style_name, cpu_controlled_for_prefs, equipped_skin_character_name, formatMoney,
        health_bar_texture_for_style, is_hidden_opponent_effect, lua_audio_asset_name,
        lua_font_asset_path, ms_popup_color, note_time_prefix_len, online_is_local_note,
        online_note_strum_side, opponent_side_alpha, parse_event_bool, parse_event_number,
        parse_screen_shake_pair, parse_strum_tween_target, psych_botplay_note_ready,
        psych_decimal_step_at_position, psych_difficulty_path, psych_health_after_hit,
        psych_health_after_miss, psych_health_after_opponent_drain,
        psych_health_icon_beat_rotation, psych_health_icon_frames, psych_note_skin_postfix,
        psych_note_strum_side, psych_scroll_speed, psych_song_path, psych_splash_skin_postfix,
        psych_step_at_position, ratingNameForPercent, rendered_notes_hud_text,
        resolve_lua_tween_target, score_hud_text, script_function_stop, script_strum_side_group,
        set_bar_background_script_property, set_bar_script_property, shader_material_params,
        smooth_health_step, time_bar_shows_bar, time_bar_shows_song_name, time_bar_shows_text,
        time_bar_text, translate_psych_shader_source, translate_psych_shader_source_for,
        trim_receptor_effects, visible_note_range,
    };
    use crate::backend::BpmChange;
    use crate::backend::song::ChartNote;
    use crate::objects::note::{Note, StrumNote};
    use macroquad::miniquad::{BlendFactor, BlendState, BlendValue, Equation};
    use macroquad::prelude::{Color, LIME, ORANGE, RED, WHITE, YELLOW};

    #[test]
    fn psych_difficulty_path_matches_psych_suffix_formatting() {
        assert_eq!(psych_difficulty_path("Normal"), "");
        assert_eq!(psych_difficulty_path("normal"), "");
        assert_eq!(psych_difficulty_path("Hard"), "-hard");
        assert_eq!(psych_difficulty_path("Erect"), "-erect");
        assert_eq!(psych_difficulty_path("Weird Name!"), "-weird-name");
        assert_eq!(psych_difficulty_path("Foo.Bar"), "-foobar");
        // Paths.formatToSongPath turns whitespace into dashes before trimming,
        // so a trailing space survives as a trailing dash (as in Psych).
        assert_eq!(psych_difficulty_path("Easy "), "-easy-");
    }

    #[test]
    fn psych_vcr_shader_varyings_are_initialized_inside_main() {
        let translated = translate_psych_shader_source(
            r#"
                #pragma header
                vec2 uv = openfl_TextureCoordv.xy;
                vec2 fragCoord = openfl_TextureCoordv*openfl_TextureSize;
                void mainImage()
                {
                    vec2 q = fragCoord.xy / iResolution.xy;
                    vec2 uv = q;
                    gl_FragColor = texture(iChannel0, uv);
                }
            "#,
        );
        let main_body = translated.find("void mainImage()").unwrap();
        assert!(!translated[..main_body].contains("vec2 fragCoord ="));
        assert!(!translated[..main_body].contains("vec2 uv ="));
        let body = &translated[main_body..];
        assert!(body.contains("{\n    vec2 fragCoord = vTexCoord * iResolution;"));
        assert!(body.contains("vec2 uv = q;"));
        assert!(body.contains("texture2D(Texture, uv)"));
    }

    #[test]
    fn psych_shader_translation_preserves_input_alpha_after_fullscreen_shader_output() {
        let translated = translate_psych_shader_source(
            r#"
                #pragma header
                #define fragColor gl_FragColor
                #define mainImage main
                void mainImage()
                {
                    vec3 color = vec3(0.0);
                    fragColor = vec4(color, 1.0);
                }
            "#,
        );

        let output_write = translated.find("fragColor = vec4(color, 1.0);").unwrap();
        let alpha_restore = translated
            .find("gl_FragColor.a = texture2D(Texture, vTexCoord).a;")
            .unwrap();
        let main_close = translated[output_write..].find('}').unwrap() + output_write;
        assert!(alpha_restore > output_write);
        assert!(alpha_restore < main_close);
    }

    #[test]
    fn psych_shader_translation_does_not_duplicate_declared_uniforms() {
        let translated = translate_psych_shader_source(
            r#"
                #pragma header
                uniform float iTime;
                uniform vec2 iResolution;
                void main()
                {
                    gl_FragColor = vec4(iTime / max(iResolution.x, 1.0));
                }
            "#,
        );
        assert_eq!(translated.matches("uniform float iTime;").count(), 1);
        assert_eq!(translated.matches("uniform vec2 iResolution;").count(), 1);
    }

    #[test]
    fn psych_wiggle_shader_keeps_its_local_uv_without_global_varying_initializer() {
        let translated = translate_psych_shader_source(
            r#"
                #pragma header
                vec2 uv = openfl_TextureCoordv.xy;
                void main()
                {
                    vec2 uv = sineWave(vTexCoord);
                    gl_FragColor = texture2D(Texture, uv);
                }
            "#,
        );
        let main_body = translated.find("void main()").unwrap();
        assert!(!translated[..main_body].contains("vec2 uv ="));
        assert!(translated[main_body..].contains("vec2 uv = sineWave(vTexCoord);"));
    }

    #[test]
    fn psych_sprite_shader_translation_preserves_color_and_input_alpha() {
        let translated = translate_psych_shader_source_for(
            r#"
                #pragma header
                uniform sampler2D bitmap;
                void main()
                {
                    vec4 color = flixel_texture2D(bitmap, openfl_TextureCoordv);
                    gl_FragColor = vec4(color.rgb, openfl_Alphav);
                }
            "#,
            true,
        );
        assert_eq!(translated.matches("uniform sampler2D Texture;").count(), 1);
        assert!(translated.contains("varying lowp vec4 vColor;"));
        assert!(translated.contains("vec4 color = texture2D(Texture, vTexCoord);"));
        assert!(translated.contains("gl_FragColor = vec4(color.rgb, vColor.a);"));
        assert!(translated.contains("gl_FragColor *= vColor;"));
        assert!(LUA_SPRITE_VERTEX_SHADER.contains("vColor = color0 / 255.0;"));
    }

    #[test]
    fn psych_camera_shader_translation_removes_openfl_alpha_uniform() {
        let translated = translate_psych_shader_source_for(
            r#"
                #pragma header
                void main()
                {
                    gl_FragColor = vec4(1.0, 0.0, 0.0, openfl_Alphav);
                }
            "#,
            false,
        );
        assert!(!translated.contains("openfl_Alphav"));
        assert!(translated.contains("gl_FragColor = vec4(1.0, 0.0, 0.0, 1.0);"));
    }

    #[test]
    fn equipped_skin_uses_the_variant_for_the_side_being_played() {
        let skin = [
            "dad".to_string(),
            "-opponent".to_string(),
            "-player".to_string(),
            "FallenOS".to_string(),
        ];

        assert_eq!(equipped_skin_character_name(&skin, false), "dad-player");
        assert_eq!(equipped_skin_character_name(&skin, true), "dad-opponent");
    }

    #[test]
    fn dense_chart_note_windows_keep_every_visible_note_and_skip_distant_notes() {
        let mut notes = (0..8_000)
            .map(|index| {
                Note::from_chart(
                    &ChartNote {
                        strumTime: index as f32 * 100.0,
                        noteData: index % 4,
                        mustPress: true,
                        sustainLength: if index % 7 == 0 { 250.0 } else { 0.0 },
                        noteType: String::new(),
                        altAnim: false,
                        gfNote: false,
                    },
                    150.0,
                )
            })
            .collect::<Vec<_>>();

        let song_position = 400_000.0;
        let song_speed = 3.5;
        let strum_y = 50.0;

        for down_scroll in [false, true] {
            for note in &mut notes {
                note.y = note.screenY(song_position, strum_y, song_speed, down_scroll);
            }

            let range = visible_note_range(
                &notes,
                true,
                song_position,
                song_speed,
                down_scroll,
                strum_y,
                0.0,
                1.0,
                0.0,
                250.0,
            );

            for (index, note) in notes.iter().enumerate() {
                let margin = if note.sustainLength > 0.0 {
                    600.0
                } else {
                    160.0
                };
                if note.visible_on_screen(crate::canvas::CANVAS_HEIGHT, margin) {
                    assert!(
                        range.contains(&index),
                        "visible note {index} was excluded from {range:?}"
                    );
                }
            }

            assert!(
                range.len() < notes.len() / 10,
                "visible window should not scan the entire dense chart"
            );
        }
    }

    #[test]
    fn active_note_window_skips_distant_notes_but_keeps_long_holds_and_slow_frames() {
        let notes = (0..8_000)
            .map(|index| {
                Note::from_chart(
                    &ChartNote {
                        strumTime: index as f32 * 100.0,
                        noteData: index % 4,
                        mustPress: true,
                        sustainLength: 0.0,
                        noteType: String::new(),
                        altAnim: false,
                        gfNote: false,
                    },
                    150.0,
                )
            })
            .collect::<Vec<_>>();

        let start = active_note_start(&notes, true, 400_000.0, 166.0, 250.0, 0.1, true);
        assert_eq!(start, 3_996);
        assert!(start > 0 && start < notes.len());

        let slow_frame_start = active_note_start(&notes, true, 400_000.0, 166.0, 250.0, 1.25, true);
        assert_eq!(slow_frame_start, 3_986);
        assert_eq!(
            active_note_start(&notes, false, 400_000.0, 166.0, 250.0, 0.1, true),
            0
        );
        assert_eq!(
            active_note_start(&notes, true, 400_000.0, 166.0, 250.0, 0.1, false),
            0
        );
    }

    #[test]
    fn sorted_note_prefix_uses_binary_search_and_safe_fallback() {
        let notes = (0..100)
            .map(|index| {
                Note::from_chart(
                    &ChartNote {
                        strumTime: index as f32 * 100.0,
                        noteData: 0,
                        mustPress: true,
                        sustainLength: 0.0,
                        noteType: String::new(),
                        altAnim: false,
                        gfNote: false,
                    },
                    150.0,
                )
            })
            .collect::<Vec<_>>();

        assert_eq!(note_time_prefix_len(&notes, 2_550.0, true), 26);
        assert_eq!(note_time_prefix_len(&notes, 2_550.0, false), notes.len());
    }

    #[test]
    fn psych_lua_font_paths_resolve_inside_assets_fonts() {
        assert_eq!(
            lua_font_asset_path("vcr.ttf").as_deref(),
            Some("assets/fonts/vcr.ttf")
        );
        assert_eq!(
            lua_font_asset_path("fonts/custom.ttf").as_deref(),
            Some("assets/fonts/custom.ttf")
        );
        assert_eq!(
            lua_font_asset_path("assets/fonts/pixel.ttf").as_deref(),
            Some("assets/fonts/pixel.ttf")
        );
        assert_eq!(lua_font_asset_path("../outside.ttf"), None);
        assert_eq!(lua_font_asset_path("C:\\Windows\\font.ttf"), None);
    }

    #[test]
    fn only_exact_function_stop_cancels_gameplay_callbacks() {
        use crate::backend::script_runtime::ScriptValue;
        use crate::backend::script_runtime::{
            FUNCTION_STOP, FUNCTION_STOP_ALL, FUNCTION_STOP_HSCRIPT, FUNCTION_STOP_LUA,
        };

        assert!(script_function_stop(&ScriptValue::String(
            FUNCTION_STOP.to_string()
        )));
        for other in [
            FUNCTION_STOP_LUA,
            FUNCTION_STOP_HSCRIPT,
            FUNCTION_STOP_ALL,
            "##PSYCHLUA_FUNCTIONCONTINUE",
            "stop",
        ] {
            assert!(!script_function_stop(&ScriptValue::String(
                other.to_string()
            )));
        }
        assert!(!script_function_stop(&ScriptValue::Nil));
        assert!(!script_function_stop(&ScriptValue::Boolean(true)));
    }

    #[test]
    fn parses_psych_strum_tween_targets_safely() {
        assert_eq!(parse_strum_tween_target("strumLineNotes[0]"), Some(0));
        assert_eq!(parse_strum_tween_target("strumLineNotes[7]"), Some(7));
        assert_eq!(parse_strum_tween_target("STRUMLINENOTES[3]"), Some(3));
        assert_eq!(parse_strum_tween_target("strumLineNotes[-1]"), None);
        assert_eq!(parse_strum_tween_target("notes[0]"), None);
        assert_eq!(parse_strum_tween_target("strumLineNotes[2].x"), None);
    }

    #[test]
    fn psych_player_and_opponent_strum_aliases_use_fixed_sides() {
        let strums = (0..2)
            .flat_map(|player| {
                (0..4).map(move |lane| StrumNote::new(lane, player, 1280.0, 720.0, false))
            })
            .collect::<Vec<_>>();
        let players = script_strum_side_group(&strums, 1);
        let opponents = script_strum_side_group(&strums, 0);

        assert_eq!(players.len(), 4);
        assert_eq!(opponents.len(), 4);
        assert_eq!(
            players[0].get("x"),
            Some(&ScriptValue::Number(strums[4].x as f64))
        );
        assert_eq!(
            opponents[3].get("y"),
            Some(&ScriptValue::Number(strums[3].y as f64))
        );
        assert_eq!(
            players[0].get("scale.x"),
            Some(&ScriptValue::Number(strums[0].scale_x as f64))
        );
    }

    #[test]
    fn psych_scale_tween_targets_keep_sprite_tag_and_axis_property() {
        assert_eq!(
            resolve_lua_tween_target("judgementSprite.scale", "x"),
            ("judgementSprite", "scale.x".to_string())
        );
        assert_eq!(
            resolve_lua_tween_target("comboNum0.scale", "y"),
            ("comboNum0", "scale.y".to_string())
        );
        assert_eq!(
            resolve_lua_tween_target("sprite.scale.x", "x"),
            ("sprite", "scale.x".to_string())
        );
        assert_eq!(
            resolve_lua_tween_target("sprite.scale.y", "y"),
            ("sprite", "scale.y".to_string())
        );
        assert_eq!(
            resolve_lua_tween_target("judgementSprite", "alpha"),
            ("judgementSprite", "alpha".to_string())
        );
    }

    #[test]
    fn health_bar_and_background_script_properties_update_independently() {
        use crate::backend::script_runtime::ScriptValue;
        use crate::objects::bar::Bar;
        use macroquad::prelude::{BLACK, WHITE, vec2};

        let mut bar = Bar {
            leftBar: WHITE,
            rightBar: BLACK,
            bg: None,
            percent: 50.0,
            bounds: (0.0, 100.0),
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
            x: 100.0,
            y: 200.0,
            alpha: 1.0,
            visible: true,
            enabled: true,
        };

        assert!(set_bar_script_property(
            &mut bar,
            "scale.x",
            &ScriptValue::Number(0.75)
        ));
        assert!(set_bar_script_property(
            &mut bar,
            "scale.y",
            &ScriptValue::Number(0.8)
        ));
        assert!(set_bar_script_property(
            &mut bar,
            "angle",
            &ScriptValue::Number(12.0)
        ));
        assert!(set_bar_background_script_property(
            &mut bar,
            "x",
            &ScriptValue::Number(80.0)
        ));
        assert!(set_bar_background_script_property(
            &mut bar,
            "scale.y",
            &ScriptValue::Number(1.2)
        ));
        assert!(set_bar_background_script_property(
            &mut bar,
            "visible",
            &ScriptValue::Boolean(false)
        ));

        assert_eq!(bar.scale_x, 0.75);
        assert_eq!(bar.scale_y, 0.8);
        assert_eq!(bar.angle, 12.0);
        assert_eq!(bar.x, 100.0);
        assert_eq!(bar.bg_x, 80.0);
        assert_eq!(bar.bg_scale_y, 1.2);
        assert!(!bar.bg_visible);
    }

    #[test]
    fn opponent_play_reverses_health_icon_reactions() {
        assert_eq!(psych_health_icon_frames(10.0, false), (1, 0));
        assert_eq!(psych_health_icon_frames(90.0, false), (0, 1));
        assert_eq!(psych_health_icon_frames(10.0, true), (0, 1));
        assert_eq!(psych_health_icon_frames(90.0, true), (1, 0));
        assert_eq!(psych_health_icon_frames(50.0, true), (0, 0));
    }

    #[test]
    fn online_host_and_guest_control_opposite_chart_note_sets() {
        // Offline play only accepts the chart's player-owned notes.
        assert!(online_is_local_note(true, false, false));
        assert!(!online_is_local_note(false, false, false));
        // Opponent Play swaps mustPress while loading the chart, so the same
        // local-note rule remains correct without a special input path.
        assert!(online_is_local_note(true, false, true));
        assert!(!online_is_local_note(false, false, true));

        assert!(online_is_local_note(true, true, false));
        assert!(!online_is_local_note(false, true, false));
        assert!(online_is_local_note(false, true, true));
        assert!(!online_is_local_note(true, true, true));
        assert_eq!(online_note_strum_side(true, false, true, false, false), 1);
        assert_eq!(online_note_strum_side(false, false, true, false, false), 0);
        assert_eq!(online_note_strum_side(false, true, true, true, false), 0);
        assert_eq!(online_note_strum_side(true, true, true, true, false), 1);

        // In One Lane all chart notes use the same BF or Dad receptor row.
        assert_eq!(online_note_strum_side(true, false, true, false, true), 1);
        assert_eq!(online_note_strum_side(false, false, true, false, true), 1);
        assert_eq!(online_note_strum_side(true, true, true, true, true), 0);
        assert_eq!(online_note_strum_side(false, true, true, true, true), 0);
    }
    #[test]
    fn opponent_play_routes_notes_to_the_receptor_for_the_swapped_role() {
        assert_eq!(psych_note_strum_side(true, false), 1);
        assert_eq!(psych_note_strum_side(false, false), 0);
        assert_eq!(psych_note_strum_side(true, true), 0);
        assert_eq!(psych_note_strum_side(false, true), 1);
    }

    #[test]
    fn middlescroll_dimms_only_the_automatic_receptor_side() {
        assert_eq!(automatic_strum_side(false), 0);
        assert_eq!(automatic_strum_side(true), 1);
        assert!((opponent_side_alpha(true, true, false, 0, 0, 0.35) - 0.35).abs() < 0.0001);
        assert_eq!(opponent_side_alpha(true, true, false, 1, 0, 0.35), 1.0);
        assert_eq!(opponent_side_alpha(false, true, false, 0, 0, 0.35), 1.0);
        assert_eq!(opponent_side_alpha(true, false, false, 0, 0, 0.35), 0.0);
        assert!((opponent_side_alpha(true, true, false, 1, 1, 0.35) - 0.35).abs() < 0.0001);
        // The Visuals and UI slider overrides the dimming amount.
        assert!((opponent_side_alpha(true, true, false, 0, 0, 0.8) - 0.8).abs() < 0.0001);
        // Online keeps its previous full-opacity layout.
        assert_eq!(opponent_side_alpha(true, true, true, 0, 0, 0.35), 1.0);
    }

    #[test]
    fn health_tweening_moves_a_fraction_of_the_remaining_distance() {
        assert!((smooth_health_step(1.0, 0.5, 60) - 0.95).abs() < 0.0001);
        assert!((smooth_health_step(1.0, 0.5, 120) - 0.975).abs() < 0.0001);
        assert!((smooth_health_step(1.0, 0.5, 240) - 0.9875).abs() < 0.0001);
        assert_eq!(smooth_health_step(0.5, 0.5, 60), 0.5);
    }

    #[test]
    fn health_bar_styles_use_the_psych_texture_names() {
        assert_eq!(health_bar_texture_for_style("Vanilla"), "healthBar");
        assert_eq!(health_bar_texture_for_style("Dave Engine"), "DnBHealthBar");
        assert_eq!(health_bar_texture_for_style("Doki Doki+"), "dokiHealthBar");
        assert_eq!(health_bar_texture_for_style("doki doki+"), "dokiHealthBar");
        assert_eq!(health_bar_texture_for_style("unknown"), "healthBar");
    }

    #[test]
    fn bf_icon_styles_use_the_psych_icon_names() {
        assert_eq!(
            bf_icon_style_name("bf", "VS Nonsense V2"),
            Some("bfnonsense")
        );
        assert_eq!(
            bf_icon_style_name("boyfriend", "Leather Engine"),
            Some("bfleather")
        );
        assert_eq!(bf_icon_style_name("bf-pixel", "Doki Doki+"), Some("bfdoki"));
        assert_eq!(bf_icon_style_name("bf", "Mic'd Up"), Some("bfmup"));
        assert_eq!(bf_icon_style_name("bf", "FPS Plus"), Some("bffps"));
        assert_eq!(bf_icon_style_name("bf", "OS 'Engine'"), Some("bfos"));
        assert_eq!(bf_icon_style_name("bf", "Default"), None);
        assert_eq!(bf_icon_style_name("dad", "Doki Doki+"), None);
    }

    #[test]
    fn opponent_health_drain_uses_the_drain_level_and_stops_at_the_psych_floor() {
        assert!((psych_health_after_opponent_drain(1.0, 0.02, 1.0, false) - 0.98).abs() < 0.0001);
        assert!((psych_health_after_opponent_drain(1.0, 0.02, 2.5, false) - 0.95).abs() < 0.0001);
        assert_eq!(
            psych_health_after_opponent_drain(0.1, 0.02, 1.0, false),
            0.1
        );
        assert!((psych_health_after_opponent_drain(0.11, 0.02, 1.0, false) - 0.09).abs() < 0.0001);
        assert!((psych_health_after_opponent_drain(0.1, 0.02, 1.0, true) - 0.08).abs() < 0.0001);
    }

    #[test]
    fn time_bar_modes_match_psych_visibility_and_text() {
        assert!(time_bar_shows_text("Time Left"));
        assert!(time_bar_shows_text("Time Left (No Bar)"));
        assert!(!time_bar_shows_text("Disabled"));

        assert!(time_bar_shows_bar("Time Left"));
        assert!(!time_bar_shows_bar("Time Left (No Bar)"));
        assert!(!time_bar_shows_bar("Time Elapsed (No Bar)"));
        assert!(!time_bar_shows_bar("Modern Time (No Bar)"));
        assert!(!time_bar_shows_bar("Disabled"));

        assert!(time_bar_shows_song_name("Song Name"));
        assert!(time_bar_shows_song_name("Song Name + Time"));
        assert!(!time_bar_shows_song_name("Time Left"));

        assert_eq!(
            time_bar_text("Time Left", "Bopeebo", 30_000.0, 120_000.0),
            "01:30"
        );
        assert_eq!(
            time_bar_text("Time Elapsed", "Bopeebo", 30_000.0, 120_000.0),
            "00:30"
        );
        assert_eq!(
            time_bar_text("Song Name", "Bopeebo", 30_000.0, 120_000.0),
            "Bopeebo"
        );
        assert_eq!(
            time_bar_text("Song Name + Time", "Bopeebo", 30_000.0, 120_000.0),
            "Bopeebo  00:30"
        );
        assert_eq!(
            time_bar_text("Modern Time", "Bopeebo", 30_000.0, 120_000.0),
            "00:30 / 02:00"
        );
        assert_eq!(
            time_bar_text("Modern Time (No Bar)", "Bopeebo", 30_000.0, 120_000.0),
            "00:30 / 02:00"
        );
    }

    #[test]
    fn hidden_opponent_effects_are_not_created_for_the_automatic_side() {
        assert!(is_hidden_opponent_effect(false, false, false, 0));
        assert!(!is_hidden_opponent_effect(false, false, false, 1));
        assert!(!is_hidden_opponent_effect(false, true, false, 0));
        assert!(!is_hidden_opponent_effect(true, false, false, 0));
        assert!(is_hidden_opponent_effect(false, false, true, 1));
        assert!(!is_hidden_opponent_effect(false, false, true, 0));
    }

    #[test]
    fn effect_limits_are_per_receptor_and_remove_the_oldest() {
        let mut effects = vec![(0usize, 0usize, 1u8), (1, 0, 2), (0, 0, 3)];
        trim_receptor_effects(&mut effects, 2, |effect| effect.0 == 0 && effect.1 == 0);
        assert_eq!(effects, vec![(1, 0, 2), (0, 0, 3)]);

        trim_receptor_effects(&mut effects, 1, |effect| effect.0 == 0 && effect.1 == 0);
        assert_eq!(effects, vec![(1, 0, 2)]);

        let mut unlimited = vec![(0usize, 0usize, 1u8), (0, 0, 2), (0, 0, 3)];
        trim_receptor_effects(&mut unlimited, 0, |effect| effect.0 == 0 && effect.1 == 0);
        assert_eq!(unlimited.len(), 3);
    }

    #[test]
    fn classic_render_forces_botplay_but_not_online() {
        assert!(cpu_controlled_for_prefs(false, true, false));
        assert!(cpu_controlled_for_prefs(true, false, false));
        assert!(!cpu_controlled_for_prefs(false, false, false));
        assert!(!cpu_controlled_for_prefs(false, true, true));
    }

    #[test]
    fn botplay_only_hits_live_player_notes_at_their_chart_time() {
        assert!(psych_botplay_note_ready(
            true, false, false, true, 500.0, 500.0
        ));
        assert!(!psych_botplay_note_ready(
            false, false, false, true, 500.0, 500.0
        ));
        assert!(!psych_botplay_note_ready(
            true, true, false, true, 500.0, 500.0
        ));
        assert!(!psych_botplay_note_ready(
            true, false, true, true, 500.0, 500.0
        ));
        assert!(!psych_botplay_note_ready(
            true, false, false, false, 500.0, 500.0
        ));
        assert!(!psych_botplay_note_ready(
            true, false, false, true, 700.0, 500.0
        ));
    }

    #[test]
    fn health_loss_multiplier_scales_miss_damage() {
        assert!((psych_health_after_miss(1.0, 0.05, 2.0, false, false) - 0.9).abs() < 0.0001);
    }

    #[test]
    fn instakill_on_miss_is_ignored_in_practice_mode() {
        assert_eq!(psych_health_after_miss(1.0, 0.05, 1.0, true, false), 0.0);
        assert_eq!(psych_health_after_miss(1.0, 0.05, 1.0, true, true), 0.95);
    }

    #[test]
    fn multiplicative_scroll_speed_scales_the_chart_speed() {
        assert_eq!(psych_scroll_speed(1.5, "multiplicative", 2.0), 3.0);
    }

    #[test]
    fn health_icon_rotation_alternates_clockwise_and_counter_clockwise_each_beat() {
        assert_eq!(psych_health_icon_beat_rotation(0), 12.0);
        assert_eq!(psych_health_icon_beat_rotation(1), -12.0);
        assert_eq!(psych_health_icon_beat_rotation(2), 12.0);
        assert_eq!(psych_health_icon_beat_rotation(3), -12.0);
    }

    #[test]
    fn constant_scroll_speed_ignores_the_chart_speed() {
        assert_eq!(psych_scroll_speed(1.5, "constant", 2.0), 2.0);
    }

    #[test]
    fn successful_note_restores_psych_default_health() {
        assert_eq!(psych_health_after_hit(1.0, 0.02, 1.0, 2.0), 1.02);
    }

    #[test]
    fn health_gain_multiplier_matches_psych_gameplay_setting() {
        assert_eq!(psych_health_after_hit(1.0, 0.02, 2.5, 2.0), 1.05);
    }

    #[test]
    fn health_gain_is_capped_at_health_bar_maximum() {
        assert_eq!(psych_health_after_hit(1.99, 0.02, 1.0, 2.0), 2.0);
    }

    #[test]
    fn health_gain_uses_psych_five_decimal_rounding() {
        assert_eq!(psych_health_after_hit(1.0, 0.023456, 1.0, 2.0), 1.02346);
    }

    #[test]
    fn event_parameters_parse_safely_and_screen_shake_uses_duration_intensity_pairs() {
        assert_eq!(parse_event_number("0.5"), Some(0.5));
        assert_eq!(parse_event_number("NaN"), None);
        assert_eq!(parse_event_bool("TRUE"), Some(true));
        assert_eq!(parse_event_bool("0"), Some(false));
        assert_eq!(parse_event_bool("maybe"), None);
        assert_eq!(parse_screen_shake_pair("0.5,0.03"), (0.5, 0.03));
        assert_eq!(parse_screen_shake_pair("0.5,broken"), (0.0, 0.0));
        assert_eq!(parse_screen_shake_pair(""), (0.0, 0.0));
    }

    #[test]
    fn psych_rating_name_thresholds_are_preserved() {
        assert_eq!(ratingNameForPercent(0.0), "You Suck!");
        assert_eq!(ratingNameForPercent(0.2), "Shit");
        assert_eq!(ratingNameForPercent(0.4), "Bad");
        assert_eq!(ratingNameForPercent(0.5), "Bruh");
        assert_eq!(ratingNameForPercent(0.6), "Meh");
        assert_eq!(ratingNameForPercent(0.69), "Nice");
        assert_eq!(ratingNameForPercent(0.7), "Good");
        assert_eq!(ratingNameForPercent(0.8), "Great");
        assert_eq!(ratingNameForPercent(0.9), "Sick!");
        assert_eq!(ratingNameForPercent(1.0), "Perfect!!");
    }

    #[test]
    fn ms_popup_colors_follow_psych_and_custom_quote_names() {
        assert_eq!(ms_popup_color("perfect"), YELLOW);
        assert_eq!(ms_popup_color("Sick!!"), Color::new(0.0, 1.0, 1.0, 1.0));
        assert_eq!(ms_popup_color("Good!"), LIME);
        assert_eq!(ms_popup_color("Bad."), ORANGE);
        assert_eq!(ms_popup_color("Shit."), RED);
        assert_eq!(
            ms_popup_color("Miss.."),
            Color::new(204.0 / 255.0, 66.0 / 255.0, 66.0 / 255.0, 1.0)
        );
        assert_eq!(ms_popup_color("You Suck!"), WHITE);
    }

    #[test]
    fn script_step_uses_cumulative_step_time_after_bpm_changes() {
        let changes = [
            BpmChange {
                songTime: 1_000.0,
                stepTime: 8.0,
                bpm: 240.0,
            },
            BpmChange {
                songTime: 1_500.0,
                stepTime: 16.0,
                bpm: 60.0,
            },
        ];

        assert_eq!(psych_step_at_position(999.0, 120.0, &changes), 7);
        assert_eq!(psych_step_at_position(1_000.0, 120.0, &changes), 8);
        assert_eq!(psych_step_at_position(1_125.0, 120.0, &changes), 10);
        assert_eq!(psych_step_at_position(2_000.0, 120.0, &changes), 18);
    }

    #[test]
    fn decimal_script_step_matches_psych_beat_interpolation() {
        let changes = [
            BpmChange {
                songTime: 1_000.0,
                stepTime: 8.0,
                bpm: 240.0,
            },
            BpmChange {
                songTime: 1_500.0,
                stepTime: 16.0,
                bpm: 60.0,
            },
        ];

        assert!((psych_decimal_step_at_position(999.0, 120.0, &changes) - 7.992).abs() < 0.001);
        assert!((psych_decimal_step_at_position(1_125.0, 120.0, &changes) - 10.0).abs() < 0.001);
        assert!((psych_decimal_step_at_position(2_000.0, 120.0, &changes) - 18.0).abs() < 0.001);
        for position in [0.0, 250.0, 1_250.0, 1_800.0, 2_400.0] {
            assert_eq!(
                psych_decimal_step_at_position(position, 120.0, &changes).floor() as i64,
                psych_step_at_position(position, 120.0, &changes)
            );
        }
    }

    #[test]
    fn script_step_returns_zero_before_the_song_starts() {
        assert_eq!(psych_step_at_position(-500.0, 120.0, &[]), 0);
    }

    #[test]
    fn psych_song_paths_and_skin_postfixes_match_psych() {
        assert_eq!(psych_song_path(" Dad Battle "), "dad-battle");
        assert_eq!(psych_song_path("2Hot"), "2hot");
        assert_eq!(psych_song_path("Winter_Horrorland"), "winter-horrorland");

        assert_eq!(psych_note_skin_postfix("Default"), "");
        assert_eq!(psych_note_skin_postfix("Custom Skin"), "-custom_skin");
        assert_eq!(psych_splash_skin_postfix("Psych"), "");
        assert_eq!(psych_splash_skin_postfix("Custom Splash"), "-custom-splash");
    }

    #[test]
    fn hud_numbers_use_js_engine_thousands_separators() {
        assert_eq!(formatMoney(0.0), "0");
        assert_eq!(formatMoney(999.0), "999");
        assert_eq!(formatMoney(1_000.0), "1,000");
        assert_eq!(formatMoney(1_234_567.4), "1,234,567");
        assert_eq!(formatMoney(-1_200.0), "-1,200");
    }

    #[test]
    fn score_line_matches_js_engine_nps_segment() {
        assert_eq!(
            score_hud_text(
                123_450,
                12,
                "Sick! (99.50%) - SFC",
                false,
                true,
                true,
                12.0,
                24.0,
            ),
            "Score: 123,450 | Misses: 12 | Bot NPS/Max: 12/24 | Rating: Sick! (99.50%) - SFC"
        );
        assert_eq!(
            score_hud_text(
                1_000,
                0,
                "Perfect!! (100.00%) - SFC",
                false,
                true,
                false,
                7.0,
                9.0
            ),
            "Score: 1,000 | Misses: 0 | NPS/Max: 7/9 | Rating: Perfect!! (100.00%) - SFC"
        );
        assert_eq!(
            score_hud_text(
                1_000,
                0,
                "Perfect!! (100.00%) - SFC",
                false,
                false,
                true,
                7.0,
                9.0
            ),
            "Score: 1,000 | Misses: 0 | Rating: Perfect!! (100.00%) - SFC"
        );
    }

    #[test]
    fn score_line_omits_misses_during_instakill() {
        assert_eq!(
            score_hud_text(500, 3, "Good (80.00%) - FC", true, true, false, 4.0, 8.0),
            "Score: 500 | NPS/Max: 4/8 | Rating: Good (80.00%) - FC"
        );
    }

    #[test]
    fn rendered_notes_line_matches_js_engine_render_and_play_formats() {
        assert_eq!(
            rendered_notes_hud_text(12, 3, 30, 5, 1_234, true),
            "Rendered Notes: 12/30/1,234"
        );
        assert_eq!(
            rendered_notes_hud_text(12, 3, 30, 5, 1_234, false),
            "Rendered/Skipped: 12/3/30/5"
        );
    }

    #[test]
    fn lua_audio_paths_strip_folders_and_reject_traversal() {
        assert_eq!(
            lua_audio_asset_name("assets/sounds/ui/confirm.ogg", "sounds").as_deref(),
            Some("ui/confirm.ogg")
        );
        assert_eq!(
            lua_audio_asset_name("music/menu", "music").as_deref(),
            Some("menu")
        );
        assert_eq!(
            lua_audio_asset_name("menu", "music").as_deref(),
            Some("menu")
        );
        assert_eq!(lua_audio_asset_name("../secret", "sounds"), None);
        assert_eq!(lua_audio_asset_name("C:/secret", "sounds"), None);
        assert_eq!(lua_audio_asset_name("", "sounds"), None);
    }

    #[test]
    fn lua_argb_colors_preserve_alpha_and_channels() {
        let color = argb_color(0x80123456);
        assert!((color.r - 0x12 as f32 / 255.0).abs() < 0.0001);
        assert!((color.g - 0x34 as f32 / 255.0).abs() < 0.0001);
        assert!((color.b - 0x56 as f32 / 255.0).abs() < 0.0001);
        assert!((color.a - 0x80 as f32 / 255.0).abs() < 0.0001);
    }

    #[test]
    fn shader_materials_keep_source_alpha_blending() {
        let params = shader_material_params(Vec::new(), Vec::new());
        assert_eq!(
            params.pipeline_params.color_blend,
            Some(BlendState::new(
                Equation::Add,
                BlendFactor::Value(BlendValue::SourceAlpha),
                BlendFactor::OneMinusValue(BlendValue::SourceAlpha),
            ))
        );
        assert_eq!(params.pipeline_params.alpha_blend, None);
    }
}
