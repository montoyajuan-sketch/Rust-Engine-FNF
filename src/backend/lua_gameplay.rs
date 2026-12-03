//! Psych-style Lua character, camera, audio and song controls.
use crate::backend::lua_utilities::psych_color_from_string;
use crate::backend::script_runtime::ScriptManager;
use mlua::{Lua, Value, Variadic};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LuaSoundState {
    pub volume: f32,
    pub time_ms: f32,
    pub pitch: f32,
}

impl Default for LuaSoundState {
    fn default() -> Self {
        Self {
            volume: 1.0,
            time_ms: 0.0,
            pitch: 1.0,
        }
    }
}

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
    AddOffset {
        object: String,
        animation: String,
        x: f32,
        y: f32,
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
        tag: Option<String>,
        looped: bool,
    },
    PlayMusic {
        sound: String,
        volume: f32,
        looped: bool,
    },
    StopSound {
        tag: String,
    },
    PauseSound {
        tag: String,
    },
    ResumeSound {
        tag: String,
    },
    SoundFadeIn {
        tag: String,
        duration: f32,
        from_volume: f32,
        to_volume: f32,
    },
    SoundFadeOut {
        tag: String,
        duration: f32,
        to_volume: f32,
    },
    SoundFadeCancel {
        tag: String,
    },
    SetSoundVolume {
        tag: String,
        volume: f32,
    },
    SetSoundTime {
        tag: String,
        time_ms: f32,
    },
    SetSoundPitch {
        tag: String,
        pitch: f32,
        do_pause: bool,
    },
    SetHealthBarColors {
        left: Option<u32>,
        right: Option<u32>,
    },
    SetTimeBarColors {
        left: Option<u32>,
        right: Option<u32>,
    },
    StartCountdown,
    EndSong,
    PrecacheSound {
        sound: String,
    },
    PrecacheMusic {
        music: String,
    },
    PrecacheImage {
        image: String,
    },
    AddCharacterToList {
        name: String,
        role: u8,
    },
}

#[derive(Clone, Default)]
pub struct LuaGameplayApi {
    commands: Arc<Mutex<Vec<LuaGameplayCommand>>>,
    sound_states: Arc<Mutex<HashMap<String, LuaSoundState>>>,
    music_state: Arc<Mutex<LuaSoundState>>,
}

impl LuaGameplayApi {
    pub fn register_api(&self, manager: &mut ScriptManager) {
        let shared = Arc::clone(&self.commands);
        let sound_state_shared = Arc::clone(&self.sound_states);
        let music_state_shared = Arc::clone(&self.music_state);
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

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "addOffset",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let (Some(object), Some(animation)) =
                        (string_arg(&args, 0), string_arg(&args, 1))
                    else {
                        return Ok(false);
                    };
                    if object.trim().is_empty() || animation.trim().is_empty() {
                        return Ok(false);
                    }
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::AddOffset {
                            object,
                            animation,
                            x: number_arg(&args, 2).unwrap_or(0.0),
                            y: number_arg(&args, 3).unwrap_or(0.0),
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
            let sound_states = Arc::clone(&sound_state_shared);
            lua.globals().set(
                "playSound",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let Some(sound) = string_arg(&args, 0) else {
                        return Ok(None);
                    };
                    let volume = number_arg(&args, 1).unwrap_or(1.0).clamp(0.0, 1.0);
                    let tag = string_arg(&args, 2).filter(|tag| valid_tag(tag));
                    let looped = boolean_arg(&args, 3).unwrap_or(false);
                    if sound.trim().is_empty() || sound.len() > 512 {
                        return Ok(None);
                    }
                    let tag_key = tag.as_ref().map(|tag| psych_sound_tag(tag));
                    let pushed = push_command(
                        &commands,
                        LuaGameplayCommand::PlaySound {
                            sound,
                            volume,
                            tag: tag.clone(),
                            looped,
                        },
                    );
                    if pushed {
                        if let Some(tag_key) = tag_key.as_ref() {
                            if let Ok(mut states) = sound_states.lock() {
                                states.insert(
                                    tag_key.clone(),
                                    LuaSoundState {
                                        volume,
                                        time_ms: 0.0,
                                        pitch: 1.0,
                                    },
                                );
                            }
                        }
                    }
                    Ok(if pushed { tag_key } else { None })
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
            let sound_states = Arc::clone(&sound_state_shared);
            lua.globals().set(
                "stopSound",
                lua.create_function(move |_lua, tag: Option<String>| {
                    let tag = tag.unwrap_or_default();
                    let tag = if tag.is_empty() {
                        tag
                    } else {
                        psych_sound_tag(&tag)
                    };
                    if let Ok(mut states) = sound_states.lock() {
                        states.remove(&tag);
                    }
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::StopSound { tag },
                    ))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "pauseSound",
                lua.create_function(move |_lua, tag: Option<String>| {
                    let tag = tag.unwrap_or_default();
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::PauseSound {
                            tag: if tag.is_empty() {
                                tag
                            } else {
                                psych_sound_tag(&tag)
                            },
                        },
                    ))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "resumeSound",
                lua.create_function(move |_lua, tag: Option<String>| {
                    let tag = tag.unwrap_or_default();
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::ResumeSound {
                            tag: if tag.is_empty() {
                                tag
                            } else {
                                psych_sound_tag(&tag)
                            },
                        },
                    ))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            let sound_states = Arc::clone(&sound_state_shared);
            let music_state = Arc::clone(&music_state_shared);
            lua.globals().set(
                "soundFadeIn",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let tag = string_arg(&args, 0).unwrap_or_default();
                    let tag = if tag.is_empty() {
                        tag
                    } else {
                        psych_sound_tag(&tag)
                    };
                    let from_volume = number_arg(&args, 2).unwrap_or(0.0).clamp(0.0, 1.0);
                    apply_volume(&sound_states, &music_state, &tag, from_volume);
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::SoundFadeIn {
                            tag,
                            duration: number_arg(&args, 1).unwrap_or(0.0).clamp(0.0, 3600.0),
                            from_volume,
                            to_volume: number_arg(&args, 3).unwrap_or(1.0).clamp(0.0, 1.0),
                        },
                    ))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "soundFadeOut",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let tag = string_arg(&args, 0).unwrap_or_default();
                    let tag = if tag.is_empty() {
                        tag
                    } else {
                        psych_sound_tag(&tag)
                    };
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::SoundFadeOut {
                            tag,
                            duration: number_arg(&args, 1).unwrap_or(0.0).clamp(0.0, 3600.0),
                            to_volume: number_arg(&args, 2).unwrap_or(0.0).clamp(0.0, 1.0),
                        },
                    ))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "soundFadeCancel",
                lua.create_function(move |_lua, tag: Option<String>| {
                    let tag = tag.unwrap_or_default();
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::SoundFadeCancel {
                            tag: if tag.is_empty() {
                                tag
                            } else {
                                psych_sound_tag(&tag)
                            },
                        },
                    ))
                })?,
            )?;

            // Deprecated Psych aliases that always target FlxG.sound.music.
            let commands = Arc::clone(&shared);
            lua.globals().set(
                "musicFadeIn",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::SoundFadeIn {
                            tag: String::new(),
                            duration: number_arg(&args, 0).unwrap_or(0.0).clamp(0.0, 3600.0),
                            from_volume: number_arg(&args, 1).unwrap_or(0.0).clamp(0.0, 1.0),
                            to_volume: number_arg(&args, 2).unwrap_or(1.0).clamp(0.0, 1.0),
                        },
                    ))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "musicFadeOut",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::SoundFadeOut {
                            tag: String::new(),
                            duration: number_arg(&args, 0).unwrap_or(0.0).clamp(0.0, 3600.0),
                            to_volume: number_arg(&args, 1).unwrap_or(0.0).clamp(0.0, 1.0),
                        },
                    ))
                })?,
            )?;

            let sound_states = Arc::clone(&sound_state_shared);
            let music_state = Arc::clone(&music_state_shared);
            lua.globals().set(
                "getSoundVolume",
                lua.create_function(move |_lua, tag: Option<String>| {
                    let tag = tag.unwrap_or_default();
                    if tag.is_empty() {
                        return Ok(music_state.lock().map(|state| state.volume).unwrap_or(0.0));
                    }
                    let tag = psych_sound_tag(&tag);
                    Ok(sound_states
                        .lock()
                        .ok()
                        .and_then(|states| states.get(&tag).map(|state| state.volume))
                        .unwrap_or(0.0))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            let sound_states = Arc::clone(&sound_state_shared);
            let music_state = Arc::clone(&music_state_shared);
            lua.globals().set(
                "setSoundVolume",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let tag = string_arg(&args, 0).unwrap_or_default();
                    let tag = if tag.is_empty() {
                        tag
                    } else {
                        psych_sound_tag(&tag)
                    };
                    let volume = number_arg(&args, 1).unwrap_or(0.0).clamp(0.0, 1.0);
                    apply_volume(&sound_states, &music_state, &tag, volume);
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::SetSoundVolume { tag, volume },
                    ))
                })?,
            )?;

            let sound_states = Arc::clone(&sound_state_shared);
            let music_state = Arc::clone(&music_state_shared);
            lua.globals().set(
                "getSoundTime",
                lua.create_function(move |_lua, tag: Option<String>| {
                    let tag = tag.unwrap_or_default();
                    if tag.is_empty() {
                        return Ok(music_state.lock().map(|state| state.time_ms).unwrap_or(0.0));
                    }
                    let tag = psych_sound_tag(&tag);
                    Ok(sound_states
                        .lock()
                        .ok()
                        .and_then(|states| states.get(&tag).map(|state| state.time_ms))
                        .unwrap_or(0.0))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            let sound_states = Arc::clone(&sound_state_shared);
            let music_state = Arc::clone(&music_state_shared);
            lua.globals().set(
                "setSoundTime",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let tag = string_arg(&args, 0).unwrap_or_default();
                    let tag = if tag.is_empty() {
                        tag
                    } else {
                        psych_sound_tag(&tag)
                    };
                    let time_ms = number_arg(&args, 1).unwrap_or(0.0).max(0.0);
                    if tag.is_empty() {
                        if let Ok(mut state) = music_state.lock() {
                            state.time_ms = time_ms;
                        }
                    } else if let Ok(mut states) = sound_states.lock() {
                        if let Some(state) = states.get_mut(&tag) {
                            state.time_ms = time_ms;
                        }
                    }
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::SetSoundTime { tag, time_ms },
                    ))
                })?,
            )?;

            let sound_states = Arc::clone(&sound_state_shared);
            let music_state = Arc::clone(&music_state_shared);
            lua.globals().set(
                "getSoundPitch",
                lua.create_function(move |_lua, tag: Option<String>| {
                    let tag = tag.unwrap_or_default();
                    if tag.is_empty() {
                        return Ok(music_state.lock().map(|state| state.pitch).unwrap_or(1.0));
                    }
                    let tag = psych_sound_tag(&tag);
                    Ok(sound_states
                        .lock()
                        .ok()
                        .and_then(|states| states.get(&tag).map(|state| state.pitch))
                        .unwrap_or(1.0))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            let sound_states = Arc::clone(&sound_state_shared);
            let music_state = Arc::clone(&music_state_shared);
            lua.globals().set(
                "setSoundPitch",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let tag = string_arg(&args, 0).unwrap_or_default();
                    let tag = if tag.is_empty() {
                        tag
                    } else {
                        psych_sound_tag(&tag)
                    };
                    let pitch = number_arg(&args, 1).unwrap_or(1.0).clamp(0.25, 4.0);
                    if tag.is_empty() {
                        if let Ok(mut state) = music_state.lock() {
                            state.pitch = pitch;
                        }
                    } else if let Ok(mut states) = sound_states.lock() {
                        if let Some(state) = states.get_mut(&tag) {
                            state.pitch = pitch;
                        }
                    }
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::SetSoundPitch {
                            tag,
                            pitch,
                            do_pause: boolean_arg(&args, 2).unwrap_or(false),
                        },
                    ))
                })?,
            )?;

            let sound_states = Arc::clone(&sound_state_shared);
            lua.globals().set(
                "luaSoundExists",
                lua.create_function(move |_lua, tag: String| {
                    if tag.is_empty() {
                        return Ok(false);
                    }
                    let tag = psych_sound_tag(&tag);
                    Ok(sound_states
                        .lock()
                        .map(|states| states.contains_key(&tag))
                        .unwrap_or(false))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "setHealthBarColors",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::SetHealthBarColors {
                            left: color_arg(&args, 0),
                            right: color_arg(&args, 1),
                        },
                    ))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "setTimeBarColors",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::SetTimeBarColors {
                            left: color_arg(&args, 0),
                            right: color_arg(&args, 1),
                        },
                    ))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "startCountdown",
                lua.create_function(move |_lua, ()| {
                    Ok(push_command(&commands, LuaGameplayCommand::StartCountdown))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "endSong",
                lua.create_function(move |_lua, ()| {
                    Ok(push_command(&commands, LuaGameplayCommand::EndSong))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "precacheSound",
                lua.create_function(move |_lua, sound: String| {
                    if sound.trim().is_empty() {
                        return Ok(false);
                    }
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::PrecacheSound { sound },
                    ))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "precacheMusic",
                lua.create_function(move |_lua, music: String| {
                    if music.trim().is_empty() {
                        return Ok(false);
                    }
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::PrecacheMusic { music },
                    ))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "precacheImage",
                lua.create_function(move |_lua, image: String| {
                    if image.trim().is_empty() {
                        return Ok(false);
                    }
                    Ok(push_command(
                        &commands,
                        LuaGameplayCommand::PrecacheImage { image },
                    ))
                })?,
            )?;

            // Psych preloads alternate characters so Change Character does not
            // stall mid-song. The engine queues an async load for that map.
            let commands = Arc::clone(&shared);
            lua.globals().set(
                "addCharacterToList",
                lua.create_function(move |_lua, (name, kind): (String, Option<String>)| {
                    let name = name.trim().to_string();
                    if name.is_empty() {
                        return Ok(());
                    }
                    let role = match kind
                        .unwrap_or_default()
                        .trim()
                        .to_ascii_lowercase()
                        .as_str()
                    {
                        "dad" => 1,
                        "gf" | "girlfriend" => 2,
                        _ => 0,
                    };
                    push_command(
                        &commands,
                        LuaGameplayCommand::AddCharacterToList { name, role },
                    );
                    Ok(())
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

    /// Queues a Psych `callMethod` that maps to shared gameplay behavior
    /// (character animations, camera shakes, ...).
    pub fn push_command(&self, command: LuaGameplayCommand) -> bool {
        if let Ok(mut commands) = self.commands.lock() {
            commands.push(command);
            true
        } else {
            false
        }
    }

    pub fn tagged_sound_state(&self, tag: &str) -> Option<LuaSoundState> {
        self.sound_states
            .lock()
            .ok()
            .and_then(|states| states.get(tag).copied())
    }

    pub fn set_tagged_sound_time(&self, tag: &str, time_ms: f32) {
        if let Ok(mut states) = self.sound_states.lock() {
            if let Some(state) = states.get_mut(tag) {
                state.time_ms = time_ms.max(0.0);
            }
        }
    }

    pub fn set_tagged_sound_volume(&self, tag: &str, volume: f32) {
        if let Ok(mut states) = self.sound_states.lock() {
            if let Some(state) = states.get_mut(tag) {
                state.volume = volume.clamp(0.0, 1.0);
            }
        }
    }

    pub fn set_tagged_sound_pitch(&self, tag: &str, pitch: f32) {
        if let Ok(mut states) = self.sound_states.lock() {
            if let Some(state) = states.get_mut(tag) {
                state.pitch = pitch.clamp(0.25, 4.0);
            }
        }
    }

    pub fn remove_tagged_sound_state(&self, tag: &str) {
        if let Ok(mut states) = self.sound_states.lock() {
            states.remove(tag);
        }
    }

    pub fn set_music_state(&self, state: LuaSoundState) {
        if let Ok(mut current) = self.music_state.lock() {
            *current = state;
        }
    }

    pub fn clear(&self) {
        if let Ok(mut commands) = self.commands.lock() {
            commands.clear();
        }
        if let Ok(mut states) = self.sound_states.lock() {
            states.clear();
        }
        if let Ok(mut state) = self.music_state.lock() {
            *state = LuaSoundState::default();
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

fn valid_tag(tag: &str) -> bool {
    !tag.is_empty() && tag.len() <= 128 && !tag.contains('\0')
}

/// Psych stores tagged sounds under `sound_<tag>` in MusicBeatState
/// variables and normalises spaces and dots before doing so.
pub(crate) fn psych_sound_tag(tag: &str) -> String {
    format!("sound_{}", tag.trim().replace(' ', "_").replace('.', ""))
}

fn apply_volume(
    sounds: &Arc<Mutex<HashMap<String, LuaSoundState>>>,
    music: &Arc<Mutex<LuaSoundState>>,
    tag: &str,
    volume: f32,
) {
    if tag.is_empty() {
        if let Ok(mut state) = music.lock() {
            state.volume = volume;
        }
    } else if let Ok(mut states) = sounds.lock() {
        if let Some(state) = states.get_mut(tag) {
            state.volume = volume;
        }
    }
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

fn color_arg(args: &[Value], index: usize) -> Option<u32> {
    string_arg(args, index)
        .filter(|value| !value.trim().is_empty())
        .and_then(|value| psych_color_from_string(&value))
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
                assert(addOffset('dad', 'singLEFT', 4, -2))
                assert(cameraSetTarget('dad'))
                assert(cameraShake('camHUD', 0.02, 0.5))
                assert(cameraFlash('camGame', 'FFFFFF', 0.25, true))
                assert(cameraFade('camHUD', '000000', 0.8, false, true))
                playSound('ChartingTick', 0.5)
                assert(playMusic('gameover/gameOver', 0.8, true))
                assert(soundFadeOut('', 0.3, 0))
                addCharacterToList('bf-car', 'bf')
                addCharacterToList('dad-car', 'dad')
                addCharacterToList('gf-car', 'girlfriend')
                addCharacterToList('default-car')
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
        assert_eq!(commands.len(), 14);
        assert!(matches!(
            commands[0],
            LuaGameplayCommand::CharacterPlayAnim { ref character, ref animation, force: true }
                if character == "dad" && animation == "singLEFT"
        ));
        assert!(matches!(
            commands[2],
            LuaGameplayCommand::AddOffset { ref object, ref animation, x, y }
                if object == "dad" && animation == "singLEFT" && x == 4.0 && y == -2.0
        ));
        assert!(matches!(
            commands[5],
            LuaGameplayCommand::CameraFlash { forced: true, .. }
        ));
        assert!(matches!(
            commands[6],
            LuaGameplayCommand::CameraFade { fade_out: true, .. }
        ));
        assert!(matches!(
            commands[7],
            LuaGameplayCommand::PlaySound { ref sound, volume, tag: None, looped: false }
                if sound == "ChartingTick" && (volume - 0.5).abs() < 0.0001
        ));
        assert!(matches!(
            commands[8],
            LuaGameplayCommand::PlayMusic { ref sound, volume, looped: true }
                if sound == "gameover/gameOver" && (volume - 0.8).abs() < 0.0001
        ));
        assert!(matches!(
            commands[9],
            LuaGameplayCommand::SoundFadeOut { ref tag, duration, to_volume }
                if tag.is_empty()
                    && (duration - 0.3).abs() < 0.0001
                    && to_volume == 0.0
        ));
        for (index, expected_name, expected_role) in [
            (10, "bf-car", 0),
            (11, "dad-car", 1),
            (12, "gf-car", 2),
            (13, "default-car", 0),
        ] {
            assert!(matches!(
                &commands[index],
                LuaGameplayCommand::AddCharacterToList { name, role }
                    if name == expected_name && *role == expected_role
            ));
        }
    }

    #[test]
    fn tagged_sound_api_tracks_state_before_the_next_frame() {
        let path =
            std::env::temp_dir().join(format!("lua-gameplay-sound-{}.lua", std::process::id()));
        fs::write(
            &path,
            r#"
                tag = playSound('ui/confirm', 0.4, 'confirm', true)
                assert(tag == 'sound_confirm')
                assert(luaSoundExists('confirm'))
                assert(math.abs(getSoundVolume('confirm') - 0.4) < 0.001)
                assert(getSoundTime('confirm') == 0)
                assert(getSoundPitch('confirm') == 1)
                setSoundVolume('confirm', 0.75)
                setSoundTime('confirm', 1200)
                setSoundPitch('confirm', 1.5)
                assert(math.abs(getSoundVolume('confirm') - 0.75) < 0.001)
                assert(getSoundTime('confirm') == 1200)
                assert(getSoundPitch('confirm') == 1.5)
                pauseSound('confirm')
                resumeSound('confirm')
                soundFadeIn('confirm', 0.5, 0.2, 0.9)
                assert(math.abs(getSoundVolume('confirm') - 0.2) < 0.001)
                soundFadeCancel('confirm')
                assert(playSound('ui/confirm', 0.5, 'my tag.', true) == 'sound_my_tag')
                assert(luaSoundExists('my tag.'))
                assert(math.abs(getSoundVolume('my tag.') - 0.5) < 0.001)
                stopSound('my tag.')
                stopSound('confirm')
                assert(not luaSoundExists('confirm'))
                assert(getSoundVolume('confirm') == 0)
                assert(getSoundTime('confirm') == 0)
                assert(getSoundPitch('confirm') == 1)
                assert(not luaSoundExists(''))
                assert(playSound('ui/cancel', 1, '', false) == nil)
            "#,
        )
        .unwrap();

        let api = LuaGameplayApi::default();
        let mut test_config = ScriptRuntimeConfig::default();
        test_config.max_execution_time = std::time::Duration::from_millis(100);
        let mut manager = ScriptManager::new(test_config);
        api.register_api(&mut manager);
        assert!(manager.load_script(&path).unwrap());
        let _ = fs::remove_file(path);

        let commands = api.take_commands();
        assert!(matches!(
            commands.first(),
            Some(LuaGameplayCommand::PlaySound { tag: Some(tag), looped: true, .. })
                if tag == "confirm"
        ));
        assert!(matches!(
            commands.last(),
            Some(LuaGameplayCommand::PlaySound {
                tag: None,
                looped: false,
                ..
            })
        ));
        assert!(!api.tagged_sound_state("sound_confirm").is_some());
        assert!(!api.tagged_sound_state("sound_my_tag").is_some());
    }

    #[test]
    fn deprecated_music_fade_aliases_target_the_current_music() {
        let path = std::env::temp_dir().join(format!(
            "lua-gameplay-music-fade-{}.lua",
            std::process::id()
        ));
        fs::write(
            &path,
            r#"
                assert(musicFadeIn(0.5, 0.25, 0.75))
                assert(musicFadeOut(1.5, 0.1))
            "#,
        )
        .unwrap();

        let api = LuaGameplayApi::default();
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        api.register_api(&mut manager);
        assert!(manager.load_script(&path).unwrap());
        let _ = fs::remove_file(path);

        let commands = api.take_commands();
        assert!(matches!(
            commands[0],
            LuaGameplayCommand::SoundFadeIn {
                ref tag,
                duration,
                from_volume,
                to_volume
            } if tag.is_empty()
                && (duration - 0.5).abs() < 0.0001
                && (from_volume - 0.25).abs() < 0.0001
                && (to_volume - 0.75).abs() < 0.0001
        ));
        assert!(matches!(
            commands[1],
            LuaGameplayCommand::SoundFadeOut {
                ref tag,
                duration,
                to_volume
            } if tag.is_empty()
                && (duration - 1.5).abs() < 0.0001
                && (to_volume - 0.1).abs() < 0.0001
        ));
    }

    #[test]
    fn song_helpers_and_bar_colors_are_forwarded() {
        let path =
            std::env::temp_dir().join(format!("lua-gameplay-song-{}.lua", std::process::id()));
        fs::write(
            &path,
            r#"
                setHealthBarColors('FF0000', '00FF00')
                setTimeBarColors('blue', '')
                assert(startCountdown())
                assert(endSong())
                precacheSound('ui/confirm')
                precacheMusic('menu')
                precacheImage('logo')
                addCharacterToList('bf-pixel', 'dad')
            "#,
        )
        .unwrap();

        let api = LuaGameplayApi::default();
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        api.register_api(&mut manager);
        assert!(manager.load_script(&path).unwrap());
        let _ = fs::remove_file(path);

        let commands = api.take_commands();
        assert!(matches!(
            commands[0],
            LuaGameplayCommand::SetHealthBarColors {
                left: Some(0xFFFF0000),
                right: Some(0xFF00FF00)
            }
        ));
        assert!(matches!(
            commands[1],
            LuaGameplayCommand::SetTimeBarColors {
                left: Some(0xFF0000FF),
                right: None
            }
        ));
        assert!(matches!(commands[2], LuaGameplayCommand::StartCountdown));
        assert!(matches!(commands[3], LuaGameplayCommand::EndSong));
        assert_eq!(commands.len(), 8);
        assert!(matches!(
            &commands[7],
            LuaGameplayCommand::AddCharacterToList { name, role }
                if name == "bf-pixel" && *role == 1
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
