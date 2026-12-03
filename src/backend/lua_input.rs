//! Psych-compatible keyboard queries for Lua callbacks.
use crate::states::controls::{GamepadInput, key_code_from_name};
use macroquad::prelude::*;
use mlua::Lua;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy)]
enum KeyQuery {
    JustPressed,
    Pressed,
    Released,
}

#[derive(Clone, Default)]
pub struct LuaInputApi {
    keyboard_binds: Arc<Mutex<HashMap<String, [String; 2]>>>,
    gamepad_input: Arc<Mutex<GamepadInput>>,
}

impl LuaInputApi {
    pub fn register_api(&self, manager: &mut crate::backend::script_runtime::ScriptManager) {
        let bindings = Arc::clone(&self.keyboard_binds);
        let shared_gamepad = Arc::clone(&self.gamepad_input);
        manager.register_api(move |lua: &Lua| {
            for (name, query) in [
                ("keyboardJustPressed", KeyQuery::JustPressed),
                ("keyboardPressed", KeyQuery::Pressed),
                ("keyboardReleased", KeyQuery::Released),
            ] {
                lua.globals().set(
                    name,
                    lua.create_function(move |_lua, key: Option<String>| {
                        Ok(key.as_deref().is_some_and(|key| query_key(key, query)))
                    })?,
                )?;
            }

            for (name, query) in [
                ("anyGamepadJustPressed", KeyQuery::JustPressed),
                ("anyGamepadPressed", KeyQuery::Pressed),
                ("anyGamepadReleased", KeyQuery::Released),
            ] {
                let gamepad = Arc::clone(&shared_gamepad);
                lua.globals().set(
                    name,
                    lua.create_function(move |_lua, button: String| {
                        Ok(gamepad
                            .lock()
                            .map(|input| match query {
                                KeyQuery::JustPressed => input.is_pressed(&button),
                                KeyQuery::Pressed => input.is_down(&button),
                                KeyQuery::Released => input.is_released(&button),
                            })
                            .unwrap_or(false))
                    })?,
                )?;
            }

            for (name, query) in [
                ("gamepadJustPressed", KeyQuery::JustPressed),
                ("gamepadPressed", KeyQuery::Pressed),
                ("gamepadReleased", KeyQuery::Released),
            ] {
                let gamepad = Arc::clone(&shared_gamepad);
                lua.globals().set(
                    name,
                    lua.create_function(move |_lua, (id, button): (i32, String)| {
                        Ok(gamepad
                            .lock()
                            .map(|input| match query {
                                KeyQuery::JustPressed => input.is_pressed_for(id, &button),
                                KeyQuery::Pressed => input.is_down_for(id, &button),
                                KeyQuery::Released => input.is_released_for(id, &button),
                            })
                            .unwrap_or(false))
                    })?,
                )?;
            }

            let gamepad = Arc::clone(&shared_gamepad);
            lua.globals().set(
                "gamepadAnalogX",
                lua.create_function(move |_lua, (id, left_stick): (i32, Option<bool>)| {
                    Ok(gamepad
                        .lock()
                        .map(|input| input.analog_x(id, left_stick.unwrap_or(true)))
                        .unwrap_or(0.0))
                })?,
            )?;

            let gamepad = Arc::clone(&shared_gamepad);
            lua.globals().set(
                "gamepadAnalogY",
                lua.create_function(move |_lua, (id, left_stick): (i32, Option<bool>)| {
                    Ok(gamepad
                        .lock()
                        .map(|input| input.analog_y(id, left_stick.unwrap_or(true)))
                        .unwrap_or(0.0))
                })?,
            )?;

            for (name, query) in [
                ("keyJustPressed", KeyQuery::JustPressed),
                ("keyPressed", KeyQuery::Pressed),
                ("keyReleased", KeyQuery::Released),
            ] {
                let bindings = Arc::clone(&bindings);
                lua.globals().set(
                    name,
                    lua.create_function(move |_lua, action: Option<String>| {
                        let Some(action) = action else {
                            return Ok(false);
                        };
                        let key_names = {
                            let Ok(bindings) = bindings.lock() else {
                                return Ok(false);
                            };
                            action_bindings(&action, &bindings)
                        };
                        Ok(key_names
                            .iter()
                            .filter(|name| !name.eq_ignore_ascii_case("NONE"))
                            .filter_map(|name| key_code_from_name(name))
                            .any(|key| query_key_code(key, query)))
                    })?,
                )?;
            }
            for (name, query) in [
                ("mouseClicked", KeyQuery::JustPressed),
                ("mousePressed", KeyQuery::Pressed),
                ("mouseReleased", KeyQuery::Released),
            ] {
                lua.globals().set(
                    name,
                    lua.create_function(move |_lua, button: Option<String>| {
                        Ok(query_mouse_button(
                            &button.unwrap_or_else(|| "left".to_string()),
                            query,
                        ))
                    })?,
                )?;
            }
            Ok(())
        });
    }

    pub fn set_keyboard_binds(&self, binds: HashMap<String, [String; 2]>) {
        if let Ok(mut current) = self.keyboard_binds.lock() {
            *current = binds;
        }
    }

    pub fn set_gamepad_input(&self, input: GamepadInput) {
        if let Ok(mut current) = self.gamepad_input.lock() {
            *current = input;
        }
    }
}

fn query_key(name: &str, query: KeyQuery) -> bool {
    key_code_from_name(name).is_some_and(|key| query_key_code(key, query))
}

fn query_mouse_button(name: &str, query: KeyQuery) -> bool {
    let button = match name.trim().to_ascii_lowercase().as_str() {
        "middle" => MouseButton::Middle,
        "right" => MouseButton::Right,
        _ => MouseButton::Left,
    };
    match query {
        KeyQuery::JustPressed => is_mouse_button_pressed(button),
        KeyQuery::Pressed => is_mouse_button_down(button),
        KeyQuery::Released => is_mouse_button_released(button),
    }
}

fn query_key_code(key: KeyCode, query: KeyQuery) -> bool {
    match query {
        KeyQuery::JustPressed => is_key_pressed(key),
        KeyQuery::Pressed => is_key_down(key),
        KeyQuery::Released => is_key_released(key),
    }
}

fn action_bindings(action: &str, bindings: &HashMap<String, [String; 2]>) -> Vec<String> {
    let action = action.trim().to_ascii_lowercase();
    let action = match action.as_str() {
        "left" => "note_left",
        "down" => "note_down",
        "up" => "note_up",
        "right" => "note_right",
        _ => action.as_str(),
    };

    if let Some(keys) = bindings.get(action) {
        return keys.to_vec();
    }

    vec![action.to_string()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::script_runtime::{ScriptManager, ScriptRuntimeConfig};
    use crate::states::controls::default_keyboard_binds;
    use std::fs;

    #[test]
    fn psych_key_action_aliases_use_configured_note_binds() {
        let binds = default_keyboard_binds();
        assert_eq!(action_bindings("left", &binds), vec!["A", "LEFT"]);
        assert_eq!(action_bindings("DOWN", &binds), vec!["S", "DOWN"]);
        assert_eq!(action_bindings("right", &binds), vec!["D", "RIGHT"]);
        assert_eq!(action_bindings("accept", &binds), vec!["SPACE", "ENTER"]);
    }

    #[test]
    fn unknown_action_falls_back_to_a_direct_key_name() {
        let binds = default_keyboard_binds();
        assert_eq!(action_bindings("F2", &binds), vec!["f2"]);
        assert!(key_code_from_name("F2").is_some());
        assert!(key_code_from_name("not-a-key").is_none());
    }

    #[test]
    fn psych_keyboard_queries_are_registered_and_invalid_names_return_false() {
        let path = std::env::temp_dir().join(format!("lua-input-{}.lua", std::process::id()));
        fs::write(
            &path,
            r#"
                a = keyboardJustPressed('NOT_A_KEY')
                b = keyboardPressed('NOT_A_KEY')
                c = keyboardReleased('NOT_A_KEY')
                d = keyJustPressed('NOT_A_KEY')
                e = keyPressed('NOT_A_KEY')
                f = keyReleased('NOT_A_KEY')
                g = anyGamepadJustPressed('A')
                h = anyGamepadPressed('A')
                i = anyGamepadReleased('A')
                j = gamepadAnalogX(0)
                k = gamepadAnalogY(0, false)
                l = gamepadJustPressed(0, 'A')
                m = gamepadPressed(0, 'A')
                n = gamepadReleased(0, 'A')
            "#,
        )
        .unwrap();

        let api = LuaInputApi::default();
        api.set_keyboard_binds(default_keyboard_binds());
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        api.register_api(&mut manager);
        assert!(manager.load_script(&path).unwrap());
        let _ = fs::remove_file(path);

        for name in ["a", "b", "c", "d", "e", "f", "g", "h", "i", "l", "m", "n"] {
            assert_eq!(
                manager.scripts()[0].get_global(name).unwrap(),
                crate::backend::script_runtime::ScriptValue::Boolean(false)
            );
        }
        for name in ["j", "k"] {
            let value = manager.scripts()[0].get_global(name).unwrap();
            assert!(matches!(
                value,
                crate::backend::script_runtime::ScriptValue::Integer(0)
                    | crate::backend::script_runtime::ScriptValue::Number(0.0)
            ));
        }
    }
}
