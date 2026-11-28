//! Native Rust command bridge for legacy Psych Lua camera/shader snippets.
//!
//! This is not a Haxe runtime. It recognizes a small set of known Psych camera
//! and shader operations and turns them into typed Rust commands.
use crate::backend::script_runtime::ScriptManager;
use mlua::{Lua, Value, Variadic};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug)]
pub enum LuaRustCommand {
    CreateCamera {
        tag: String,
    },
    AttachText {
        camera: String,
        tag: String,
    },
    CopyCameraFilters {
        camera: String,
        source: String,
    },
    ResetCamera {
        tag: String,
    },
    LoadShader {
        name: String,
    },
    ApplyShaders {
        camera: String,
        shaders: Vec<String>,
    },
    SetShaderFloat {
        tag: String,
        uniform: String,
        value: f32,
    },
    ResizeFix {
        enabled: bool,
    },
    SeekSong {
        milliseconds: f32,
        clear_before: bool,
    },
    SetHealthBarBounds {
        min: f32,
        max: f32,
        width: f32,
    },
    PlaceHudSpriteAfterHealthBar {
        tag: String,
    },
    PlaceHudSpriteBeforeNotes {
        tag: String,
    },
    SetBpm {
        bpm: f32,
    },
    HideNativeRating,
    SaveHighScore,
    StartPauseMusic,
    StopPauseMusic,
    ChangeDifficulty {
        index: usize,
    },
    OpenOptions,
}

#[derive(Clone, Default)]
pub struct LuaRustApi {
    commands: Arc<Mutex<Vec<LuaRustCommand>>>,
    song_length_seconds: Arc<Mutex<f64>>,
}

impl LuaRustApi {
    pub fn register_api(&self, manager: &mut ScriptManager) {
        let commands = Arc::clone(&self.commands);
        let song_length = Arc::clone(&self.song_length_seconds);
        manager.register_api(move |lua: &Lua| {
            let run_commands = Arc::clone(&commands);
            let run_song_length = Arc::clone(&song_length);
            lua.globals().set(
                "runRustCode",
                lua.create_function(move |_lua, source: String| {
                    let source: String = source.chars().take(64 * 1024).collect();
                    let parsed = translate_native_operations(&source);
                    let mut result = Value::Nil;
                    if let Ok(mut pending) = run_commands.lock() {
                        pending.extend(parsed.commands);
                    }
                    if parsed.return_camera_index {
                        result = Value::Integer(3);
                    } else if parsed.return_song_length {
                        let seconds = run_song_length.lock().map(|value| *value).unwrap_or(-1.0);
                        result = Value::Number(seconds);
                    }
                    Ok(result)
                })?,
            )?;

            let shader_commands = Arc::clone(&commands);
            lua.globals().set(
                "setShaderFloat",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let Some(tag) = string_arg(&args, 0) else {
                        return Ok(false);
                    };
                    let Some(uniform) = string_arg(&args, 1) else {
                        return Ok(false);
                    };
                    let Some(value) = number_arg(&args, 2) else {
                        return Ok(false);
                    };
                    if !value.is_finite() || tag.trim().is_empty() || uniform.trim().is_empty() {
                        return Ok(false);
                    }
                    if let Ok(mut pending) = shader_commands.lock() {
                        pending.push(LuaRustCommand::SetShaderFloat {
                            tag: tag.trim().to_string(),
                            uniform: uniform.trim().to_string(),
                            value,
                        });
                    }
                    Ok(true)
                })?,
            )?;
            Ok(())
        });
    }

    pub fn take_commands(&self) -> Vec<LuaRustCommand> {
        self.commands
            .lock()
            .map(|mut pending| std::mem::take(&mut *pending))
            .unwrap_or_default()
    }

    pub fn set_song_length(&self, milliseconds: f32) {
        if let Ok(mut seconds) = self.song_length_seconds.lock() {
            *seconds = if milliseconds.is_finite() && milliseconds > 0.0 {
                milliseconds as f64 / 1000.0
            } else {
                -1.0
            };
        }
    }

    pub fn clear(&self) {
        if let Ok(mut pending) = self.commands.lock() {
            pending.clear();
        }
        self.set_song_length(-1.0);
    }
}

#[derive(Default)]
struct ParsedOperations {
    commands: Vec<LuaRustCommand>,
    return_camera_index: bool,
    return_song_length: bool,
}

/// Convert the exact camera/shader patterns used by common Psych mods into
/// typed native commands. The source is data only: it is never compiled or run.
fn translate_native_operations(source: &str) -> ParsedOperations {
    let lower = source.to_ascii_lowercase();
    let mut parsed = ParsedOperations::default();

    if lower.contains("new flixel.flxcamera") && lower.contains("flxg.cameras.add") {
        parsed.commands.push(LuaRustCommand::CreateCamera {
            tag: "topCam".to_string(),
        });
    }
    if lower.contains("flxg.cameras.list.length - 1") {
        parsed.return_camera_index = true;
    }

    if lower.contains(".cameras = [cam]") {
        for tag in quoted_lua_object_tags(source) {
            parsed.commands.push(LuaRustCommand::AttachText {
                camera: "topCam".to_string(),
                tag,
            });
        }
    }

    if lower.contains("cam.setfilters(game.camhud.filters)") {
        parsed.commands.push(LuaRustCommand::CopyCameraFilters {
            camera: "topCam".to_string(),
            source: "camHUD".to_string(),
        });
    }

    if lower.contains("cam.angle = 0")
        && lower.contains("cam.zoom = 1")
        && lower.contains("cam.scroll.set(0, 0)")
    {
        parsed.commands.push(LuaRustCommand::ResetCamera {
            tag: "topCam".to_string(),
        });
    }

    if lower.contains("flxg.sound.music") && lower.contains("music.length") {
        parsed.return_song_length = true;
    }

    if lower.contains("game.initluashader") && lower.contains("game.createruntimeshader") {
        let variables = shader_variables(source);
        let mut loaded = HashSet::new();
        for name in variables.values() {
            if loaded.insert(name.to_ascii_lowercase()) {
                parsed
                    .commands
                    .push(LuaRustCommand::LoadShader { name: name.clone() });
            }
        }
        for camera in ["camGame", "camHUD", "camOther"] {
            if let Some(shader_vars) = camera_shader_variables(source, camera) {
                let shaders = shader_vars
                    .into_iter()
                    .filter_map(|variable| variables.get(&variable).cloned())
                    .collect::<Vec<_>>();
                if !shaders.is_empty() {
                    parsed.commands.push(LuaRustCommand::ApplyShaders {
                        camera: camera.to_string(),
                        shaders,
                    });
                }
            }
        }
    }

    if lower.contains("flxg.signals.gameresized.add") {
        // Macroquad renders into fixed logical-size targets, so its viewport
        // and texture coordinates are recomputed automatically on resize.
        parsed
            .commands
            .push(LuaRustCommand::ResizeFix { enabled: true });
    }
    if lower.contains("flxg.signals.gameresized.remove") {
        parsed
            .commands
            .push(LuaRustCommand::ResizeFix { enabled: false });
    }

    // Explicit Rust Engine command syntax used by native FallenOS scripts.
    for args in function_call_arguments(source, "seekSong") {
        if let Some(milliseconds) = args.first().and_then(|value| value.parse::<f32>().ok())
            && milliseconds.is_finite()
        {
            parsed.commands.push(LuaRustCommand::SeekSong {
                milliseconds: milliseconds.max(0.0),
                clear_before: args
                    .get(1)
                    .is_some_and(|value| value.eq_ignore_ascii_case("true")),
            });
        }
    }
    for args in function_call_arguments(source, "setHealthBarBounds") {
        if args.len() >= 3
            && let (Ok(min), Ok(max), Ok(width)) = (
                args[0].parse::<f32>(),
                args[1].parse::<f32>(),
                args[2].parse::<f32>(),
            )
            && min.is_finite()
            && max.is_finite()
            && width.is_finite()
            && max > min
            && width > 0.0
        {
            parsed
                .commands
                .push(LuaRustCommand::SetHealthBarBounds { min, max, width });
        }
    }
    for args in function_call_arguments(source, "placeHudSpriteAfterHealthBar") {
        if let Some(tag) = args.first().cloned().filter(|tag| !tag.is_empty()) {
            parsed
                .commands
                .push(LuaRustCommand::PlaceHudSpriteAfterHealthBar { tag });
        }
    }
    for args in function_call_arguments(source, "placeHudSpritesBeforeNotes") {
        for tag in args.into_iter().filter(|tag| !tag.is_empty()) {
            parsed
                .commands
                .push(LuaRustCommand::PlaceHudSpriteBeforeNotes { tag });
        }
    }
    for args in function_call_arguments(source, "setBpm") {
        if let Some(bpm) = args.first().and_then(|value| value.parse::<f32>().ok())
            && bpm.is_finite()
            && bpm > 0.0
        {
            parsed.commands.push(LuaRustCommand::SetBpm { bpm });
        }
    }
    if !function_call_arguments(source, "hideNativeRating").is_empty() {
        parsed.commands.push(LuaRustCommand::HideNativeRating);
    }
    if !function_call_arguments(source, "saveSongScore").is_empty() {
        parsed.commands.push(LuaRustCommand::SaveHighScore);
    }
    if !function_call_arguments(source, "startPauseMusic").is_empty() {
        parsed.commands.push(LuaRustCommand::StartPauseMusic);
    }
    if !function_call_arguments(source, "stopPauseMusic").is_empty() {
        parsed.commands.push(LuaRustCommand::StopPauseMusic);
    }
    for args in function_call_arguments(source, "changeDifficulty") {
        if let Some(index) = args.first().and_then(|value| value.parse::<usize>().ok()) {
            parsed
                .commands
                .push(LuaRustCommand::ChangeDifficulty { index });
        }
    }
    if !function_call_arguments(source, "openOptions").is_empty() {
        parsed.commands.push(LuaRustCommand::OpenOptions);
    }
    for args in function_call_arguments(source, "initShader") {
        if let Some(name) = args.first().cloned().filter(|name| !name.is_empty()) {
            parsed.commands.push(LuaRustCommand::LoadShader { name });
        }
    }
    for args in function_call_arguments(source, "setCameraShaders") {
        if args.len() >= 2 {
            let camera = args[0].clone();
            let shaders = args.into_iter().skip(1).collect::<Vec<_>>();
            if !camera.is_empty() && !shaders.is_empty() {
                parsed
                    .commands
                    .push(LuaRustCommand::ApplyShaders { camera, shaders });
            }
        }
    }
    for args in function_call_arguments(source, "fixShaderCoordinates") {
        if let Some(value) = args.first() {
            parsed.commands.push(LuaRustCommand::ResizeFix {
                enabled: value.eq_ignore_ascii_case("true"),
            });
        }
    }

    parsed
}

/// Extracts simple comma-separated arguments from the explicit runRustCode DSL.
/// This intentionally does not support arbitrary expressions or nested code.
fn function_call_arguments(source: &str, function: &str) -> Vec<Vec<String>> {
    let needle = format!("{function}(");
    let mut calls = Vec::new();
    let mut offset = 0;

    while let Some(relative_start) = source[offset..].find(&needle) {
        let start = offset + relative_start + needle.len();
        let Some(relative_end) = source[start..].find(')') else {
            break;
        };
        let raw = &source[start..start + relative_end];
        let args = raw
            .split(',')
            .map(|argument| {
                argument
                    .trim()
                    .trim_end_matches(';')
                    .trim()
                    .trim_matches('"')
                    .trim_matches('\'')
                    .to_string()
            })
            .collect::<Vec<_>>();
        calls.push(args);
        offset = start + relative_end + 1;
        if offset >= source.len() {
            break;
        }
    }

    calls
}

fn shader_variables(source: &str) -> std::collections::HashMap<String, String> {
    let mut result = std::collections::HashMap::new();
    for line in source.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("var ") else {
            continue;
        };
        let Some((name, value)) = rest.split_once('=') else {
            continue;
        };
        let name = name.trim();
        let value = value.trim().trim_end_matches(';').trim();
        if let Some(shader_name) = value
            .strip_prefix("game.createRuntimeShader(")
            .and_then(|value| value.strip_suffix(')'))
            .and_then(|variable| result.get(variable.trim()).cloned())
        {
            result.insert(name.to_string(), shader_name);
            continue;
        }
        let value = value.trim_matches('"').trim_matches('\'');
        if !name.is_empty()
            && !value.is_empty()
            && name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            && value
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
        {
            result.insert(name.to_string(), value.to_string());
        }
    }
    result
}

fn camera_shader_variables(source: &str, camera: &str) -> Option<Vec<String>> {
    let needle = format!(".{camera}.setFilters([");
    let start = source.find(&needle)?;
    let remainder = &source[start + needle.len()..];
    let end = remainder.find("]);")?;
    let filter_list = &remainder[..end];
    let mut shaders = Vec::new();
    let mut rest = filter_list;
    while let Some(index) = rest.find("new ShaderFilter(") {
        rest = &rest[index + "new ShaderFilter(".len()..];
        let end = rest.find(')')?;
        let name = rest[..end].trim();
        if !name.is_empty() {
            shaders.push(name.to_string());
        }
        rest = &rest[end + 1..];
    }
    (!shaders.is_empty()).then_some(shaders)
}

fn quoted_lua_object_tags(source: &str) -> Vec<String> {
    let mut tags = Vec::new();
    let needle = "getLuaObject(";
    let mut rest = source;
    while let Some(index) = rest.find(needle) {
        rest = &rest[index + needle.len()..];
        let Some(first_quote) = rest.find(['\'', '"']) else {
            break;
        };
        let quote = rest.as_bytes()[first_quote] as char;
        let value = &rest[first_quote + 1..];
        let Some(end) = value.find(quote) else {
            break;
        };
        let tag = value[..end].trim();
        if !tag.is_empty() && !tags.iter().any(|existing| existing == tag) {
            tags.push(tag.to_string());
        }
        rest = &value[end + 1..];
    }
    tags
}

fn string_arg(args: &Variadic<Value>, index: usize) -> Option<String> {
    match args.get(index)? {
        Value::String(value) => Some(value.to_string_lossy()),
        _ => None,
    }
}

fn number_arg(args: &Variadic<Value>, index: usize) -> Option<f32> {
    match args.get(index)? {
        Value::Integer(value) => Some(*value as f32),
        Value::Number(value) => Some(*value as f32),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{LuaRustApi, LuaRustCommand, translate_native_operations};
    use crate::backend::script_runtime::{ScriptManager, ScriptRuntimeConfig};
    use std::fs;

    #[test]
    fn translates_backrooms_camera_operations_without_running_source() {
        let camera = translate_native_operations(
            r#"
                var topCam = new flixel.FlxCamera();
                topCam.bgColor = 0x00000000;
                FlxG.cameras.add(topCam, false);
            "#,
        );
        assert!(matches!(
            camera.commands.as_slice(),
            [LuaRustCommand::CreateCamera { tag }] if tag == "topCam"
        ));

        let attach =
            translate_native_operations("game.getLuaObject('textLabel1').cameras = [cam];");
        assert!(matches!(
            attach.commands.as_slice(),
            [LuaRustCommand::AttachText { camera, tag }]
                if camera == "topCam" && tag == "textLabel1"
        ));

        let index = translate_native_operations("return FlxG.cameras.list.length - 1;");
        assert!(index.return_camera_index);
    }

    #[test]
    fn translates_shader_filters_and_uniforms_as_native_camera_commands() {
        let parsed = translate_native_operations(
            r#"
                var shaderGame = "vcr";
                var shaderWiggle = "wiggle";
                game.initLuaShader(shaderGame);
                game.initLuaShader(shaderWiggle);
                var gameShader = game.createRuntimeShader(shaderGame);
                var wiggleShader = game.createRuntimeShader(shaderWiggle);
                game.camGame.setFilters([new ShaderFilter(wiggleShader), new ShaderFilter(gameShader)]);
            "#,
        );
        assert!(parsed.commands.iter().any(|command| matches!(
            command,
            LuaRustCommand::LoadShader { name } if name == "vcr"
        )));
        assert!(parsed.commands.iter().any(|command| matches!(
            command,
            LuaRustCommand::LoadShader { name } if name == "wiggle"
        )));
        assert!(parsed.commands.iter().any(|command| matches!(
            command,
            LuaRustCommand::ApplyShaders { camera, shaders }
                if camera == "camGame" && shaders == &["wiggle".to_string(), "vcr".to_string()]
        )));
    }

    #[test]
    fn translates_fallenos_rust_commands_to_typed_native_operations() {
        let parsed = translate_native_operations(
            r#"
                seekSong(18000, true);
                setHealthBarBounds(0.3, 1.0, 220);
                placeHudSpriteAfterHealthBar('fallenos-limitHealth');
                placeHudSpritesBeforeNotes('fallenos-judgement', 'fallenos-combo');
                setBpm(115);
                hideNativeRating();
                saveSongScore();
                startPauseMusic();
                stopPauseMusic();
                changeDifficulty(2);
                openOptions();
            "#,
        );
        assert!(parsed.commands.iter().any(|command| matches!(
            command,
            LuaRustCommand::SeekSong { milliseconds, clear_before }
                if *milliseconds == 18000.0 && *clear_before
        )));
        assert!(parsed.commands.iter().any(|command| matches!(
            command,
            LuaRustCommand::SetHealthBarBounds { min, max, width }
                if *min == 0.3 && *max == 1.0 && *width == 220.0
        )));
        assert!(parsed.commands.iter().any(|command| matches!(
            command,
            LuaRustCommand::PlaceHudSpriteAfterHealthBar { tag }
                if tag == "fallenos-limitHealth"
        )));
        assert!(parsed.commands.iter().any(|command| matches!(
            command,
            LuaRustCommand::PlaceHudSpriteBeforeNotes { tag }
                if tag == "fallenos-judgement"
        )));
        assert!(parsed.commands.iter().any(|command| matches!(
            command,
            LuaRustCommand::SetBpm { bpm } if *bpm == 115.0
        )));
        assert!(parsed.commands.iter().any(|command| matches!(
            command,
            LuaRustCommand::ChangeDifficulty { index } if *index == 2
        )));
        assert!(
            parsed
                .commands
                .iter()
                .any(|command| matches!(command, LuaRustCommand::SaveHighScore))
        );
        assert!(
            parsed
                .commands
                .iter()
                .any(|command| matches!(command, LuaRustCommand::OpenOptions))
        );
    }

    #[test]
    fn registers_run_rust_code_and_never_registers_haxe_api() {
        let path = std::env::temp_dir().join(format!("lua-rust-api-{}.lua", std::process::id()));
        fs::write(
            &path,
            r#"
                assert(runHaxeCode == nil)
                assert(type(runRustCode) == 'function')
                assert(type(setShaderFloat) == 'function')
                assert(runRustCode('return FlxG.cameras.list.length - 1;') == 3)
                assert(setShaderFloat('shaderGameEffect', 'iTime', 1.25))
                assert(not setShaderFloat('', 'iTime', 1.25))
            "#,
        )
        .unwrap();

        let api = LuaRustApi::default();
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        api.register_api(&mut manager);
        assert!(manager.load_script(&path).unwrap());

        assert!(api.take_commands().iter().any(|command| matches!(
            command,
            LuaRustCommand::SetShaderFloat { tag, uniform, value }
                if tag == "shaderGameEffect" && uniform == "iTime" && *value == 1.25
        )));
        let _ = fs::remove_file(path);
    }
}
