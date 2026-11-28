//! Psych-style Lua character and camera controls.
use crate::backend::script_runtime::ScriptManager;
use mlua::{Lua, Value, Variadic};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq)]
pub enum LuaGameplayCommand {
    CharacterPlayAnim {
        character: String,
        animation: String,
        force: bool,
    },
    CharacterDance {
        character: String,
    },
    CameraSetTarget {
        target: String,
    },
    CameraShake {
        camera: String,
        intensity: f32,
        duration: f32,
    },
    CameraFlash {
        camera: String,
        color: String,
        duration: f32,
        forced: bool,
    },
    CameraFade {
        camera: String,
        color: String,
        duration: f32,
        forced: bool,
        fade_out: bool,
    },
    PlaySound {
        sound: String,
        volume: f32,
    },
    PlayMusic {
        sound: String,
        volume: f32,
        looped: bool,
    },
    FadeMusic {
        duration: f32,
        to_volume: f32,
    },
}

#[derive(Clone, Default)]
pub struct LuaGameplayApi {
    commands: Arc<Mutex<Vec<LuaGameplayCommand>>>,
}

impl LuaGameplayApi {
    pub fn register_api(&self, manager: &mut ScriptManager) {
        let shared = Arc::clone(&self.commands);
        manager.register_api(move |lua: &Lua| {
            let commands = Arc::clone(&shared);
            lua.globals().set(
                "characterPlayAnim",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let (Some(character), Some(animation)) =
                        (string_arg(&args, 0), string_arg(&args, 1))
                    else {
                        return Ok(false);
                    };
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::CharacterPlayAnim {
                            character,
                            animation,
                            force: boolean_arg(&args, 2).unwrap_or(false),
                        },
                    ))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "characterDance",
                lua.create_function(move |_lua, character: Option<String>| {
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::CharacterDance {
                            character: character.unwrap_or_else(|| "boyfriend".to_string()),
                        },
                    ))
                })?,
            )?;

            lua.globals().set(
                "getSongPosition",
                lua.create_function(|lua, ()| {
                    let position = lua.globals().get::<f32>("songPosition").unwrap_or(0.0);
                    Ok(position)
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "playSound",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let Some(sound) = string_arg(&args, 0) else {
                        return Ok(false);
                    };
                    let volume = number_arg(&args, 1).unwrap_or(1.0).clamp(0.0, 1.0);
                    if sound.trim().is_empty() {
                        return Ok(false);
                    }
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::PlaySound { sound, volume },
                    ))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "playMusic",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let Some(sound) = string_arg(&args, 0) else {
                        return Ok(false);
                    };
                    if sound.trim().is_empty() || sound.len() > 512 {
                        return Ok(false);
                    }
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::PlayMusic {
                            sound,
                            volume: number_arg(&args, 1).unwrap_or(1.0).clamp(0.0, 1.0),
                            looped: boolean_arg(&args, 2).unwrap_or(false),
                        },
                    ))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "soundFadeOut",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let tag = string_arg(&args, 0).unwrap_or_else(|| "null".to_string());
                    if !tag.eq_ignore_ascii_case("null") && !tag.is_empty() {
                        return Ok(false);
                    }
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::FadeMusic {
                            duration: number_arg(&args, 1).unwrap_or(0.0).clamp(0.0, 3600.0),
                            to_volume: number_arg(&args, 2).unwrap_or(0.0).clamp(0.0, 1.0),
                        },
                    ))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "cameraSetTarget",
                lua.create_function(move |_lua, target: String| {
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::CameraSetTarget { target },
                    ))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "cameraShake",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let camera = string_arg(&args, 0).unwrap_or_else(|| "game".to_string());
                    let intensity = number_arg(&args, 1).unwrap_or(0.0);
                    let duration = number_arg(&args, 2).unwrap_or(0.0);
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::CameraShake {
                            camera,
                            intensity,
                            duration,
                        },
                    ))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "cameraFlash",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let camera = string_arg(&args, 0).unwrap_or_else(|| "game".to_string());
                    let color = string_arg(&args, 1).unwrap_or_else(|| "FFFFFF".to_string());
                    let duration = number_arg(&args, 2).unwrap_or(1.0);
                    let forced = boolean_arg(&args, 3).unwrap_or(false);
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::CameraFlash {
                            camera,
                            color,
                            duration,
                            forced,
                        },
                    ))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "cameraFade",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let camera = string_arg(&args, 0).unwrap_or_else(|| "game".to_string());
                    let color = string_arg(&args, 1).unwrap_or_else(|| "000000".to_string());
                    let duration = number_arg(&args, 2).unwrap_or(1.0);
                    let forced = boolean_arg(&args, 3).unwrap_or(false);
                    let fade_out = boolean_arg(&args, 4).unwrap_or(false);
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::CameraFade {
                            camera,
                            color,
                            duration,
                            forced,
                            fade_out,
                        },
                    ))
                })?,
            )?;

            Ok(())
        });
    }

    pub fn take_commands(&self) -> Vec<LuaGameplayCommand> {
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

fn push_command(queue: &Arc<Mutex<Vec<LuaGameplayCommand>>>, command: LuaGameplayCommand) -> bool {
    queue
        .lock()
        .map(|mut commands| {
            if commands.len() >= 256 {
                return false;
            }
            commands.push(command);
            true
        })
        .unwrap_or(false)
}

fn string_arg(args: &[Value], index: usize) -> Option<String> {
    match args.get(index)? {
        Value::String(value) => Some(value.to_string_lossy()),
        _ => None,
    }
}

fn number_arg(args: &[Value], index: usize) -> Option<f32> {
    match args.get(index)? {
        Value::Integer(value) => Some(*value as f32),
        Value::Number(value) if value.is_finite() => Some(*value as f32),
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
    fn character_and_camera_commands_are_queued_with_psych_arguments() {
        let path = std::env::temp_dir().join(format!("lua-gameplay-{}.lua", std::process::id()));
        fs::write(
            &path,
            r#"
                songPosition = 1234.5
                assert(getSongPosition() == 1234.5)
                assert(characterPlayAnim('dad', 'singLEFT', true))
                assert(characterDance('gf'))
                assert(cameraSetTarget('dad'))
                assert(cameraShake('camHUD', 0.02, 0.5))
                assert(cameraFlash('camGame', 'FFFFFF', 0.25, true))
                assert(cameraFade('camHUD', '000000', 0.8, false, true))
                assert(playSound('ChartingTick', 0.5))
                assert(playMusic('gameover/gameOver', 0.8, true))
                assert(soundFadeOut('null', 0.3, 0))
            "#,
        )
        .unwrap();

        let api = LuaGameplayApi::default();
        let mut test_config = ScriptRuntimeConfig::default();
        // The test stresses the 256-entry queue, not the VM's 8ms production budget.
        test_config.max_execution_time = std::time::Duration::from_millis(100);
        let mut manager = ScriptManager::new(test_config);
        api.register_api(&mut manager);
        assert!(manager.load_script(&path).unwrap());
        let _ = fs::remove_file(path);

        let commands = api.take_commands();
        assert_eq!(commands.len(), 9);
        assert!(matches!(
            commands[0],
            LuaGameplayCommand::CharacterPlayAnim { ref character, ref animation, force: true }
                if character == "dad" && animation == "singLEFT"
        ));
        assert!(matches!(
            commands[4],
            LuaGameplayCommand::CameraFlash { forced: true, .. }
        ));
        assert!(matches!(
            commands[5],
            LuaGameplayCommand::CameraFade { fade_out: true, .. }
        ));
        assert!(matches!(
            commands[6],
            LuaGameplayCommand::PlaySound { ref sound, volume }
                if sound == "ChartingTick" && (volume - 0.5).abs() < 0.0001
        ));
        assert!(matches!(
            commands[7],
            LuaGameplayCommand::PlayMusic { ref sound, volume, looped: true }
                if sound == "gameover/gameOver" && (volume - 0.8).abs() < 0.0001
        ));
        assert!(matches!(
            commands[8],
            LuaGameplayCommand::FadeMusic { duration, to_volume }
                if (duration - 0.3).abs() < 0.0001 && to_volume == 0.0
        ));
    }

    #[test]
    fn gameplay_command_queue_is_bounded() {
        let path =
            std::env::temp_dir().join(format!("lua-gameplay-limit-{}.lua", std::process::id()));
        fs::write(
            &path,
            r#"
                accepted = 0
                for i = 1, 300 do
                    if cameraSetTarget('dad') then accepted = accepted + 1 end
                end
                assert(accepted == 256)
            "#,
        )
        .unwrap();

        let api = LuaGameplayApi::default();
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        api.register_api(&mut manager);
        assert!(manager.load_script(&path).unwrap());
        let _ = fs::remove_file(path);
        assert_eq!(api.take_commands().len(), 256);
    }
}
