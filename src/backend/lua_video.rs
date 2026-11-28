use mlua::{Lua, Value, Variadic};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq)]
pub enum LuaVideoCommand {
    Start {
        name: String,
        can_skip: bool,
        for_mid_song: bool,
        should_loop: bool,
        play_on_load: bool,
    },
    Play,
    Pause,
    Resume,
    Stop,
}

#[derive(Clone, Default)]
pub struct LuaVideoApi {
    commands: Arc<Mutex<Vec<LuaVideoCommand>>>,
}

impl LuaVideoApi {
    pub fn register_api(&self, manager: &mut crate::backend::script_runtime::ScriptManager) {
        let shared = Arc::clone(&self.commands);
        manager.register_api(move |lua: &Lua| {
            let commands = Arc::clone(&shared);
            lua.globals().set(
                "startVideo",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let Some(name) = string_arg(&args, 0) else {
                        return Ok(false);
                    };
                    let name = name.trim().to_string();
                    if !valid_video_name(&name) {
                        return Ok(false);
                    }
                    let command = LuaVideoCommand::Start {
                        name,
                        // Psych 1.0.4: file, canSkip, forMidSong, shouldLoop, playOnLoad.
                        can_skip: bool_arg(&args, 1).unwrap_or(true),
                        for_mid_song: bool_arg(&args, 2).unwrap_or(false),
                        should_loop: bool_arg(&args, 3).unwrap_or(false),
                        play_on_load: bool_arg(&args, 4).unwrap_or(true),
                    };
                    push(&commands, command);
                    Ok(true)
                })?,
            )?;

            for (name, command) in [
                ("playVideo", LuaVideoCommand::Play),
                ("pauseVideo", LuaVideoCommand::Pause),
                ("resumeVideo", LuaVideoCommand::Resume),
                ("stopVideo", LuaVideoCommand::Stop),
            ] {
                let commands = Arc::clone(&shared);
                lua.globals().set(
                    name,
                    lua.create_function(move |_lua, ()| {
                        push(&commands, command.clone());
                        Ok(())
                    })?,
                )?;
            }
            Ok(())
        });
    }

    pub fn take_commands(&self) -> Vec<LuaVideoCommand> {
        self.commands
            .lock()
            .map(|mut commands| std::mem::take(&mut *commands))
            .unwrap_or_default()
    }

    pub fn clear(&self) {
        if let Ok(mut commands) = self.commands.lock() {
            commands.clear();
        }
    }
}

fn push(queue: &Arc<Mutex<Vec<LuaVideoCommand>>>, command: LuaVideoCommand) {
    if let Ok(mut queue) = queue.lock() {
        if queue.len() < 32 {
            queue.push(command);
        }
    }
}

fn string_arg(args: &[Value], index: usize) -> Option<String> {
    match args.get(index)? {
        Value::String(value) => Some(value.to_string_lossy()),
        _ => None,
    }
}

fn bool_arg(args: &[Value], index: usize) -> Option<bool> {
    match args.get(index)? {
        Value::Boolean(value) => Some(*value),
        _ => None,
    }
}

fn valid_video_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 180 {
        return false;
    }
    let path = std::path::Path::new(name);
    if path.components().count() != 1 || path.file_name().and_then(|v| v.to_str()) != Some(name) {
        return false;
    }
    !name.contains(['/', '\\', ':'])
        && !name.starts_with('.')
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "._- ()".contains(ch))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoPreloadSpec {
    pub name: String,
    pub can_skip: bool,
    pub for_mid_song: bool,
    pub should_loop: bool,
    pub play_on_load: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum LuaToken {
    Identifier(String),
    String(String),
    Symbol(char),
}

/// Finds a statically-resolvable startVideo() call in a loaded song script.
/// It supports the common Psych pattern:
///   local videoName = 'intro'
///   startVideo(videoName, false, false, true)
pub fn detect_start_video(source: &str) -> Option<VideoPreloadSpec> {
    let tokens = tokenize_lua(source);
    let mut variables = std::collections::HashMap::<String, String>::new();

    for index in 0..tokens.len().saturating_sub(2) {
        if let (LuaToken::Identifier(name), LuaToken::Symbol('='), LuaToken::String(value)) =
            (&tokens[index], &tokens[index + 1], &tokens[index + 2])
        {
            variables.insert(name.clone(), value.clone());
        }
    }

    for index in 0..tokens.len().saturating_sub(2) {
        if !matches!(&tokens[index], LuaToken::Identifier(name) if name == "startVideo")
            || tokens.get(index + 1) != Some(&LuaToken::Symbol('('))
            || (index > 0 && tokens[index - 1] == LuaToken::Symbol('.'))
        {
            continue;
        }

        let Some(first_argument) = tokens.get(index + 2) else {
            continue;
        };
        let name = match first_argument {
            LuaToken::String(value) => value.clone(),
            LuaToken::Identifier(variable) => match variables.get(variable) {
                Some(value) => value.clone(),
                None => continue,
            },
            _ => continue,
        };
        if !valid_video_name(&name) {
            continue;
        }

        let mut cursor = index + 3;
        let mut options = [true, false, false, true];
        for option in &mut options {
            if tokens.get(cursor) != Some(&LuaToken::Symbol(',')) {
                break;
            }
            cursor += 1;
            match tokens.get(cursor) {
                Some(LuaToken::Identifier(value)) if value == "true" => *option = true,
                Some(LuaToken::Identifier(value)) if value == "false" => *option = false,
                _ => {}
            }
            cursor += 1;
        }

        return Some(VideoPreloadSpec {
            name,
            can_skip: options[0],
            for_mid_song: options[1],
            should_loop: options[2],
            play_on_load: options[3],
        });
    }
    None
}

fn tokenize_lua(source: &str) -> Vec<LuaToken> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0usize;

    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_whitespace() {
            index += 1;
            continue;
        }

        // Ignore line comments and Lua's basic --[[ long comments.
        if byte == b'-' && bytes.get(index + 1) == Some(&b'-') {
            index += 2;
            if bytes.get(index..index + 2) == Some(b"[[") {
                index += 2;
                while index + 1 < bytes.len() && &bytes[index..index + 2] != b"]]" {
                    index += 1;
                }
                index = (index + 2).min(bytes.len());
            } else {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            continue;
        }

        if byte == b'\'' || byte == b'"' {
            let quote = byte;
            index += 1;
            let mut value = Vec::new();
            while index < bytes.len() {
                let current = bytes[index];
                index += 1;
                if current == quote {
                    break;
                }
                if current == b'\\' && index < bytes.len() {
                    let escaped = bytes[index];
                    index += 1;
                    value.push(match escaped {
                        b'n' => b'\n',
                        b'r' => b'\r',
                        b't' => b'\t',
                        other => other,
                    });
                } else {
                    value.push(current);
                }
            }
            tokens.push(LuaToken::String(
                String::from_utf8_lossy(&value).into_owned(),
            ));
            continue;
        }

        if byte.is_ascii_alphabetic() || byte == b'_' {
            let start = index;
            index += 1;
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
            {
                index += 1;
            }
            tokens.push(LuaToken::Identifier(
                String::from_utf8_lossy(&bytes[start..index]).into_owned(),
            ));
            continue;
        }

        if b"()=,.".contains(&byte) {
            tokens.push(LuaToken::Symbol(byte as char));
        }
        index += 1;
    }

    tokens
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::script_runtime::{ScriptManager, ScriptRuntimeConfig};
    use std::fs;

    #[test]
    fn preload_detection_resolves_video_variable_from_song_script() {
        let source = r#"
            local nombreVideo = 'kyukurarin' -- The actual file is in mods/.../videos
            function onSongStart()
                startVideo(nombreVideo, false, false, true)
            end
        "#;
        assert_eq!(
            detect_start_video(source),
            Some(VideoPreloadSpec {
                name: "kyukurarin".to_string(),
                can_skip: false,
                for_mid_song: false,
                should_loop: true,
                play_on_load: true,
            })
        );
    }

    #[test]
    fn preload_detection_ignores_commented_out_calls_and_reads_literal_calls() {
        let source = r#"
            -- startVideo('wrong_video')
            function onSongStart()
                startVideo("intro.mp4", true, true, false, false)
            end
        "#;
        assert_eq!(
            detect_start_video(source),
            Some(VideoPreloadSpec {
                name: "intro.mp4".to_string(),
                can_skip: true,
                for_mid_song: true,
                should_loop: false,
                play_on_load: false,
            })
        );
    }

    #[test]
    fn start_video_uses_psych_104_argument_order_and_defaults() {
        let path = std::env::temp_dir().join(format!("lua-video-{}.lua", std::process::id()));
        fs::write(
            &path,
            r#"
                assert(startVideo('badapple', false, false, true) == true)
                assert(startVideo('movie.mp4', true, true, false, false) == true)
                assert(startVideo('../escape') == false)
            "#,
        )
        .unwrap();

        let api = LuaVideoApi::default();
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        api.register_api(&mut manager);
        assert!(manager.load_script(&path).unwrap());
        let commands = api.take_commands();
        let _ = fs::remove_file(path);

        assert_eq!(
            commands,
            vec![
                LuaVideoCommand::Start {
                    name: "badapple".into(),
                    can_skip: false,
                    for_mid_song: false,
                    should_loop: true,
                    play_on_load: true,
                },
                LuaVideoCommand::Start {
                    name: "movie.mp4".into(),
                    can_skip: true,
                    for_mid_song: true,
                    should_loop: false,
                    play_on_load: false,
                },
            ]
        );
    }
}
