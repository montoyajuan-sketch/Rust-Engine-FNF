//! Native implementation of Psych Engine's Lua CustomSubstate helpers.
use crate::backend::script_runtime::ScriptManager;
use mlua::{Lua, Value, Variadic};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq)]
pub enum LuaSubstateCommand {
    Open {
        name: String,
        pause_game: bool,
    },
    Close,
    Insert {
        tag: String,
        position: i32,
    },
    RestartSong {
        skip_transition: bool,
    },
    ExitSong {
        skip_transition: bool,
    },
    LoadSong {
        name: String,
        difficulty: Option<i64>,
    },
}

#[derive(Clone, Default)]
pub struct LuaSubstateApi {
    commands: Arc<Mutex<Vec<LuaSubstateCommand>>>,
}

impl LuaSubstateApi {
    pub fn register_api(&self, manager: &mut ScriptManager) {
        let shared = Arc::clone(&self.commands);
        manager.register_api(move |lua: &Lua| {
            let commands = Arc::clone(&shared);
            lua.globals().set(
                "openCustomSubstate",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let name = string_arg(&args, 0).unwrap_or_else(|| "unnamed".to_string());
                    if name.trim().is_empty() || name.len() > 128 {
                        return Ok(false);
                    }
                    push(
                        &commands,
                        LuaSubstateCommand::Open {
                            name,
                            pause_game: boolean_arg(&args, 1).unwrap_or(false),
                        },
                    )
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "closeCustomSubstate",
                lua.create_function(move |_lua, ()| push(&commands, LuaSubstateCommand::Close))?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "insertToCustomSubstate",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let Some(tag) = string_arg(&args, 0) else {
                        return Ok(false);
                    };
                    if tag.trim().is_empty() {
                        return Ok(false);
                    }
                    let position = number_arg(&args, 1).unwrap_or(-1.0).clamp(-1.0, 65535.0) as i32;
                    push(&commands, LuaSubstateCommand::Insert { tag, position })
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "restartSong",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    push(
                        &commands,
                        LuaSubstateCommand::RestartSong {
                            skip_transition: boolean_arg(&args, 0).unwrap_or(false),
                        },
                    )
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "exitSong",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    push(
                        &commands,
                        LuaSubstateCommand::ExitSong {
                            skip_transition: boolean_arg(&args, 0).unwrap_or(false),
                        },
                    )
                })?,
            )?;
            let commands = Arc::clone(&shared);
            lua.globals().set(
                "loadSong",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    // Psych: loadSong(?name, ?difficultyNum = -1). An empty name
                    // keeps the current song and -1 keeps the current difficulty;
                    // resolution happens on the game thread when the action runs.
                    let name = string_arg(&args, 0)
                        .map(|name| name.trim().to_string())
                        .unwrap_or_default();
                    if name.len() > 128 {
                        return Ok(false);
                    }
                    let difficulty = number_arg(&args, 1).map(|value| value as i64);
                    push(&commands, LuaSubstateCommand::LoadSong { name, difficulty })
                })?,
            )?;
            Ok(())
        });
    }

    pub fn take_commands(&self) -> Vec<LuaSubstateCommand> {
        self.commands
            .lock()
            .map(|mut commands| std::mem::take(&mut *commands))
            .unwrap_or_default()
    }

    pub fn clear(&self) {
        self.take_commands();
    }
}

fn push(
    commands: &Arc<Mutex<Vec<LuaSubstateCommand>>>,
    command: LuaSubstateCommand,
) -> mlua::Result<bool> {
    let mut commands = commands.lock().map_err(|_| {
        mlua::Error::RuntimeError("Lua substate command queue lock poisoned".into())
    })?;
    if commands.len() >= 128 {
        return Ok(false);
    }
    commands.push(command);
    Ok(true)
}
fn string_arg(args: &[Value], index: usize) -> Option<String> {
    match args.get(index)? {
        Value::String(value) => Some(value.to_string_lossy()),
        _ => None,
    }
}
fn number_arg(args: &[Value], index: usize) -> Option<f64> {
    match args.get(index)? {
        Value::Integer(value) => Some(*value as f64),
        Value::Number(value) if value.is_finite() => Some(*value),
        _ => None,
    }
}
fn boolean_arg(args: &[Value], index: usize) -> Option<bool> {
    match args.get(index)? {
        Value::Boolean(value) => Some(*value),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::script_runtime::ScriptRuntimeConfig;
    use std::fs;

    #[test]
    fn psych_custom_substate_and_song_flow_callbacks_are_registered() {
        let path = std::env::temp_dir().join(format!("lua-substate-{}.lua", std::process::id()));
        fs::write(
            &path,
            r#"
            assert(openCustomSubstate('death', true))
            assert(insertToCustomSubstate('background', 0))
            assert(closeCustomSubstate())
            assert(restartSong(true))
            assert(exitSong(false))
            assert(loadSong('bopeebo'))
            assert(loadSong('', 2))
            assert(not loadSong(string.rep('x', 160)))
        "#,
        )
        .unwrap();
        let api = LuaSubstateApi::default();
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        api.register_api(&mut manager);
        assert!(manager.load_script(&path).unwrap());
        let _ = fs::remove_file(path);
        assert_eq!(
            api.take_commands(),
            vec![
                LuaSubstateCommand::Open {
                    name: "death".into(),
                    pause_game: true
                },
                LuaSubstateCommand::Insert {
                    tag: "background".into(),
                    position: 0
                },
                LuaSubstateCommand::Close,
                LuaSubstateCommand::RestartSong {
                    skip_transition: true
                },
                LuaSubstateCommand::ExitSong {
                    skip_transition: false
                },
                LuaSubstateCommand::LoadSong {
                    name: "bopeebo".into(),
                    difficulty: None
                },
                LuaSubstateCommand::LoadSong {
                    name: String::new(),
                    difficulty: Some(2)
                },
            ]
        );
    }
}
