//! Small, safe Psych Lua utility helpers (color constants and debug output).
use crate::backend::script_runtime::ScriptManager;
use mlua::{Lua, Table, Value, Variadic};
use serde_json::{Map as JsonMap, Value as JsonValue};
use std::fs;
use std::path::{Component, Path, PathBuf};

pub fn register_api(manager: &mut ScriptManager) {
    manager.register_api(|lua: &Lua| {
        let colors = lua.create_table()?;
        for (name, value) in [
            ("TRANSPARENT", 0x00000000_i64),
            ("WHITE", 0xFFFFFFFF),
            ("GRAY", 0xFF808080),
            ("GREY", 0xFF808080),
            ("BLACK", 0xFF000000),
            ("GREEN", 0xFF008000),
            ("LIME", 0xFF00FF00),
            ("YELLOW", 0xFFFFFF00),
            ("ORANGE", 0xFFFFA500),
            ("RED", 0xFFFF0000),
            ("PURPLE", 0xFF800080),
            ("BLUE", 0xFF0000FF),
            ("CYAN", 0xFF00FFFF),
            ("MAGENTA", 0xFFFF00FF),
            ("PINK", 0xFFFFC0CB),
            ("BROWN", 0xFFA52A2A),
            ("NAVY", 0xFF000080),
            ("TEAL", 0xFF008080),
            ("SILVER", 0xFFC0C0C0),
            ("MAROON", 0xFF800000),
            ("OLIVE", 0xFF808000),
            ("LIMEGREEN", 0xFF32CD32),
        ] {
            colors.set(name, value)?;
        }
        // Psych exposes FlxColor both as a callable parser and as a namespace
        // of constants (FlxColor.RED). A callable table preserves both uses.
        let color_meta = lua.create_table()?;
        color_meta.set(
            "__call",
            lua.create_function(|_lua, (_table, value): (Table, String)| {
                let parsed = color_from_name(&value).or_else(|| parse_hex_color(&value));
                Ok(parsed.unwrap_or(0xFFFFFFFF_u32) as i64)
            })?,
        )?;
        colors.set_metatable(Some(color_meta))?;
        lua.globals().set("FlxColor", colors)?;

        lua.globals().set(
            "getColorFromName",
            lua.create_function(|_lua, name: String| {
                Ok(color_from_name(&name).unwrap_or(0xFFFFFFFF_u32) as i64)
            })?,
        )?;

        lua.globals().set(
            "getColorFromHex",
            lua.create_function(|_lua, hex: String| {
                Ok(parse_hex_color(&hex).unwrap_or(0xFFFFFFFF_u32) as i64)
            })?,
        )?;

        lua.globals().set(
            "getColorFromString",
            lua.create_function(|_lua, value: String| {
                let parsed = color_from_name(&value).or_else(|| parse_hex_color(&value));
                Ok(parsed.unwrap_or(0xFFFFFFFF_u32) as i64)
            })?,
        )?;

        // Psych/Flixel scripts often call random(min, max) directly rather
        // than math.random(). Keep the Lua math library too, and expose the
        // common Psych integer/float helpers for existing stage scripts.
        lua.globals().set(
            "random",
            lua.create_function(|_lua, args: Variadic<Value>| {
                let first = args.first().and_then(value_number);
                let second = args.get(1).and_then(value_number);
                let (mut min, mut max) = match (first, second) {
                    (Some(min), Some(max)) => (min, max),
                    (Some(max), None) => (0.0, max),
                    _ => (0.0, 1.0),
                };
                if min > max {
                    std::mem::swap(&mut min, &mut max);
                }
                if (max - min).abs() <= f64::EPSILON {
                    return Ok(min);
                }
                Ok(macroquad::rand::gen_range(min as f32, max as f32) as f64)
            })?,
        )?;

        lua.globals().set(
            "getRandomFloat",
            lua.create_function(|_lua, args: Variadic<Value>| {
                let first = args.first().and_then(value_number).unwrap_or(0.0);
                let second = args.get(1).and_then(value_number).unwrap_or(1.0);
                let (min, max) = if first <= second {
                    (first, second)
                } else {
                    (second, first)
                };
                if (max - min).abs() <= f64::EPSILON {
                    return Ok(min);
                }
                Ok(macroquad::rand::gen_range(min as f32, max as f32) as f64)
            })?,
        )?;

        lua.globals().set(
            "getRandomInt",
            lua.create_function(|_lua, args: Variadic<Value>| {
                let first = args.first().and_then(value_number).unwrap_or(0.0) as i64;
                let second = args.get(1).and_then(value_number).unwrap_or(first as f64) as i64;
                let (min, max) = if first <= second {
                    (first, second)
                } else {
                    (second, first)
                };
                let min = min.clamp(i32::MIN as i64, i32::MAX as i64 - 1) as i32;
                let max = max.clamp(min as i64, i32::MAX as i64 - 1) as i32;
                if min == max {
                    return Ok(min);
                }
                Ok(macroquad::rand::gen_range(min, max + 1))
            })?,
        )?;

        // FlxRandom.bool(chance): true when the roll is below the percentage.
        lua.globals().set(
            "getRandomBool",
            lua.create_function(|_lua, chance: Option<f64>| {
                let chance = chance.unwrap_or(50.0);
                if chance > 100.0 {
                    return Ok(true);
                }
                if chance <= 0.0 {
                    return Ok(false);
                }
                Ok((macroquad::rand::gen_range(0.0_f32, 100.0) as f64) < chance)
            })?,
        )?;

        lua.globals().set(
            "debugPrint",
            lua.create_function(|_lua, args: Variadic<Value>| {
                if let Some(value) = args.first() {
                    let message = match value {
                        Value::String(text) => text.to_string_lossy(),
                        Value::Integer(number) => number.to_string(),
                        Value::Number(number) => number.to_string(),
                        Value::Boolean(value) => value.to_string(),
                        Value::Nil => "nil".to_string(),
                        _ => "[unsupported Lua value]".to_string(),
                    };
                    let message: String = message.chars().take(4096).collect();
                    eprintln!("[Lua] {message}");
                }
                Ok(())
            })?,
        )?;

        // Psych's getModSetting() defaults to the invoking script's mod folder,
        // reads defaults from data/settings.json and overlays values saved by
        // the Mods menu, exactly like LuaUtils.getModSetting().
        lua.globals().set(
            "getModSetting",
            lua.create_function(|lua, (save_tag, mod_name): (String, Option<String>)| {
                let mod_name = mod_name.or_else(|| {
                    lua.globals()
                        .get::<Option<String>>("modFolder")
                        .ok()
                        .flatten()
                });
                let Some(mod_name) = mod_name else {
                    return Ok(Value::Nil);
                };
                let Some(settings_path) = crate::backend::mod_support::mod_settings_path(&mod_name)
                else {
                    return Ok(Value::Nil);
                };
                let storage_path = crate::backend::mod_support::mod_settings_storage_path();
                let Some(value) =
                    lookup_mod_setting(&settings_path, &storage_path, &mod_name, save_tag.trim())
                else {
                    return Ok(Value::Nil);
                };
                crate::backend::lua_save::json_to_lua(lua, &value)
            })?,
        )?;

        // Psych 1.0.4 ExtraFunctions.hx exposes saveFile() under mods/ and
        // getTextFromFile() through the normal mod/assets lookup. Restrict both
        // helpers to relative paths so a mod cannot escape the game's folders.
        lua.globals().set(
            "saveFile",
            lua.create_function(|_lua, args: Variadic<Value>| {
                let Some(path) = args.first().and_then(value_string) else {
                    return Ok(false);
                };
                let Some(contents) = args.get(1).and_then(value_string) else {
                    return Ok(false);
                };
                if contents.len() > 1_048_576 {
                    return Ok(false);
                }
                let Some(relative) = safe_mod_relative_path(&path) else {
                    return Ok(false);
                };
                let root = std::env::current_dir().unwrap_or_default().join("mods");
                let destination = root.join(relative);
                if let Some(parent) = destination.parent() {
                    if std::fs::create_dir_all(parent).is_err() {
                        return Ok(false);
                    }
                }
                Ok(std::fs::write(destination, contents).is_ok())
            })?,
        )?;

        lua.globals().set(
            "getTextFromFile",
            lua.create_function(|_lua, args: Variadic<Value>| {
                let Some(path) = args.first().and_then(value_string) else {
                    return Ok(None::<String>);
                };
                let ignore_mods = matches!(args.get(1), Some(Value::Boolean(true)));
                let Some(relative) = safe_mod_relative_path(&path) else {
                    return Ok(None::<String>);
                };
                let root = std::env::current_dir().unwrap_or_default();
                let mut candidates = Vec::with_capacity(3);
                if !ignore_mods {
                    candidates.push(root.join("mods").join(&relative));
                }
                candidates.push(root.join("assets").join(&relative));
                let contents = candidates
                    .into_iter()
                    .find(|candidate| candidate.is_file())
                    .and_then(|candidate| std::fs::read_to_string(candidate).ok());
                if let Some(contents) = contents {
                    if contents.len() <= 1_048_576 {
                        return Ok(Some(contents));
                    }
                }
                Ok(None)
            })?,
        )?;

        // Psych 1.0.4 ExtraFunctions.hx file helpers. Non-absolute paths
        // resolve through the same mods-then-assets order as getTextFromFile.
        lua.globals().set(
            "checkFileExists",
            lua.create_function(|_lua, args: Variadic<Value>| {
                let Some(path) = args.first().and_then(value_string) else {
                    return Ok(false);
                };
                let absolute = matches!(args.get(1), Some(Value::Boolean(true)));
                if absolute {
                    return Ok(std::path::Path::new(path.trim()).is_file());
                }
                Ok(resolve_mod_file(&path, false).is_some())
            })?,
        )?;

        lua.globals().set(
            "deleteFile",
            lua.create_function(|_lua, args: Variadic<Value>| {
                let Some(path) = args.first().and_then(value_string) else {
                    return Ok(false);
                };
                let ignore_mod_folders = matches!(args.get(1), Some(Value::Boolean(true)));
                let absolute = matches!(args.get(2), Some(Value::Boolean(true)));
                let target = if absolute {
                    let path = std::path::PathBuf::from(path.trim());
                    path.is_file().then_some(path)
                } else {
                    let Some(relative) = safe_mod_relative_path(&path) else {
                        return Ok(false);
                    };
                    resolve_mod_file_relative(&relative, ignore_mod_folders)
                };
                Ok(target.is_some_and(|path| std::fs::remove_file(path).is_ok()))
            })?,
        )?;

        lua.globals().set(
            "directoryFileList",
            lua.create_function(|lua, folder: String| {
                let table = lua.create_table()?;
                let folder = folder.trim();
                if folder.is_empty() {
                    return Ok(table);
                }
                let Ok(entries) = std::fs::read_dir(folder) else {
                    return Ok(table);
                };
                let mut names = entries
                    .filter_map(|entry| entry.ok())
                    .filter_map(|entry| entry.file_name().into_string().ok())
                    .filter(|name| !name.is_empty() && name.len() <= 512)
                    .collect::<Vec<_>>();
                names.sort();
                names.dedup();
                for (index, name) in names.into_iter().take(4096).enumerate() {
                    table.set(index + 1, name)?;
                }
                Ok(table)
            })?,
        )?;

        // Psych 1.0.4 ExtraFunctions.hx string tools.
        lua.globals().set(
            "stringStartsWith",
            lua.create_function(|_lua, (text, prefix): (String, String)| {
                Ok(text.starts_with(&prefix))
            })?,
        )?;
        lua.globals().set(
            "stringEndsWith",
            lua.create_function(|_lua, (text, suffix): (String, String)| {
                Ok(text.ends_with(&suffix))
            })?,
        )?;
        lua.globals().set(
            "stringSplit",
            lua.create_function(|lua, (text, separator): (String, Option<String>)| {
                let table = lua.create_table()?;
                for (index, part) in split_string(&text, separator.as_deref().unwrap_or(""))
                    .into_iter()
                    .enumerate()
                {
                    table.set(index + 1, part)?;
                }
                Ok(table)
            })?,
        )?;
        lua.globals().set(
            "stringTrim",
            lua.create_function(|_lua, text: String| Ok(text.trim().to_string()))?,
        )?;

        Ok(())
    });
}

fn split_string(text: &str, separator: &str) -> Vec<String> {
    if separator.is_empty() {
        return text
            .chars()
            .map(|character| character.to_string())
            .collect();
    }
    text.split(separator)
        .map(str::to_string)
        .collect::<Vec<_>>()
}

fn resolve_mod_file(path: &str, ignore_mods: bool) -> Option<PathBuf> {
    let relative = safe_mod_relative_path(path)?;
    resolve_mod_file_relative(&relative, ignore_mods)
}

fn resolve_mod_file_relative(relative: &PathBuf, ignore_mods: bool) -> Option<PathBuf> {
    let root = std::env::current_dir().ok()?;
    let mut candidates = Vec::with_capacity(2);
    if !ignore_mods {
        candidates.push(root.join("mods").join(relative));
    }
    candidates.push(root.join("assets").join(relative));
    candidates.into_iter().find(|candidate| candidate.is_file())
}

fn value_string(value: &Value) -> Option<String> {
    match value {
        Value::String(value) => Some(value.to_string_lossy()),
        _ => None,
    }
}

fn safe_mod_relative_path(path: &str) -> Option<PathBuf> {
    let normalized = path.trim().replace('\\', "/");
    if normalized.is_empty() || normalized.len() > 1024 {
        return None;
    }
    let path = std::path::Path::new(&normalized);
    if path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return None;
    }
    Some(path.to_path_buf())
}

fn value_number(value: &Value) -> Option<f64> {
    match value {
        Value::Integer(value) => Some(*value as f64),
        Value::Number(value) if value.is_finite() => Some(*value),
        _ => None,
    }
}

pub(crate) fn psych_color_from_string(value: &str) -> Option<u32> {
    color_from_name(value).or_else(|| parse_hex_color(value))
}

fn color_from_name(name: &str) -> Option<u32> {
    Some(match name.trim().to_ascii_lowercase().as_str() {
        "transparent" => 0x00000000,
        "white" => 0xFFFFFFFF,
        "gray" | "grey" => 0xFF808080,
        "black" => 0xFF000000,
        "green" => 0xFF008000,
        "lime" => 0xFF00FF00,
        "yellow" => 0xFFFFFF00,
        "orange" => 0xFFFFA500,
        "red" => 0xFFFF0000,
        "purple" => 0xFF800080,
        "blue" => 0xFF0000FF,
        "cyan" | "aqua" => 0xFF00FFFF,
        "magenta" | "fuchsia" => 0xFFFF00FF,
        "pink" => 0xFFFFC0CB,
        "brown" => 0xFFA52A2A,
        "navy" => 0xFF000080,
        "teal" => 0xFF008080,
        "silver" => 0xFFC0C0C0,
        "maroon" => 0xFF800000,
        "olive" => 0xFF808000,
        "limegreen" => 0xFF32CD32,
        _ => return None,
    })
}

fn parse_hex_color(value: &str) -> Option<u32> {
    let trimmed = value.trim();
    let raw = trimmed
        .strip_prefix('#')
        .or_else(|| trimmed.strip_prefix("0x"))
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    if raw.is_empty() || raw.len() > 8 || !raw.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return None;
    }
    let parsed = u32::from_str_radix(raw, 16).ok()?;
    Some(match raw.len() {
        3 => {
            let r = ((parsed >> 8) & 0xF) * 17;
            let g = ((parsed >> 4) & 0xF) * 17;
            let b = (parsed & 0xF) * 17;
            0xFF000000 | (r << 16) | (g << 8) | b
        }
        6 => 0xFF000000 | parsed,
        8 => parsed,
        _ => return None,
    })
}

/// Reads one Psych mod setting. Values saved by the Mods menu win over the
/// defaults declared in `mods/<mod>/data/settings.json`, matching Psych's
/// FlxSave cache. Keybinds always come back as `{keyboard, gamepad}` tables.
fn lookup_mod_setting(
    settings_path: &Path,
    storage_path: &Path,
    mod_name: &str,
    save_tag: &str,
) -> Option<JsonValue> {
    if save_tag.is_empty() {
        return None;
    }
    let parsed: JsonValue = serde_json::from_str(&fs::read_to_string(settings_path).ok()?).ok()?;
    let entries = parsed.as_array()?;
    let descriptor = entries.iter().find(|entry| {
        entry.get("save").and_then(JsonValue::as_str).map(str::trim) == Some(save_tag)
    });

    let saved = fs::read_to_string(storage_path)
        .ok()
        .and_then(|raw| serde_json::from_str::<JsonValue>(&raw).ok())
        .and_then(|root| root.get(mod_name).and_then(JsonValue::as_object).cloned())
        .unwrap_or_default();
    if let Some(value) = saved.get(save_tag) {
        if let Some(descriptor) = descriptor.filter(|entry| is_keybind_setting(entry)) {
            return Some(keybind_setting_value(Some(descriptor), Some(value)));
        }
        return Some(value.clone());
    }

    let descriptor = descriptor?;
    if is_keybind_setting(descriptor) {
        return Some(keybind_setting_value(Some(descriptor), None));
    }
    descriptor
        .get("value")
        .filter(|value| !value.is_null())
        .cloned()
}

fn is_keybind_setting(entry: &JsonValue) -> bool {
    entry
        .get("type")
        .and_then(JsonValue::as_str)
        .map(|kind| matches!(kind.trim().to_ascii_lowercase().as_str(), "keybind" | "key"))
        .unwrap_or(false)
}

fn keybind_setting_value(descriptor: Option<&JsonValue>, saved: Option<&JsonValue>) -> JsonValue {
    let saved_object = saved.and_then(JsonValue::as_object);
    let mut table = JsonMap::new();
    for key in ["keyboard", "gamepad"] {
        let value = saved_object
            .and_then(|object| object.get(key))
            .filter(|value| !value.is_null())
            .or_else(|| {
                descriptor
                    .and_then(|entry| entry.get(key))
                    .filter(|value| !value.is_null())
            })
            .cloned()
            .unwrap_or_else(|| JsonValue::String("NONE".into()));
        table.insert(key.to_string(), value);
    }
    JsonValue::Object(table)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_SETTINGS_ID: AtomicU64 = AtomicU64::new(1);

    fn temp_settings(label: &str) -> (PathBuf, PathBuf, PathBuf) {
        let id = NEXT_SETTINGS_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "rust-engine-mod-settings-{label}-{}-{id}",
            std::process::id()
        ));
        let settings = root.join("mods/Test Mod/data/settings.json");
        let storage = root.join("save/mod_settings.json");
        (root, settings, storage)
    }

    #[test]
    fn mod_settings_prefer_saved_values_and_fall_back_to_descriptors() {
        let (root, settings_path, storage_path) = temp_settings("defaults");
        fs::create_dir_all(settings_path.parent().unwrap()).unwrap();
        fs::write(
            &settings_path,
            r#"[
                {"save": "enabled", "type": "bool", "value": true},
                {"save": "volume", "type": "int", "value": 7},
                {"save": "label", "type": "string", "value": "normal"},
                {"save": "keys", "type": "keybind", "keyboard": "A", "gamepad": "X"},
                {"save": "noDefault", "type": "float"}
            ]"#,
        )
        .unwrap();

        assert_eq!(
            lookup_mod_setting(&settings_path, &storage_path, "Test Mod", "enabled"),
            Some(JsonValue::Bool(true))
        );
        assert_eq!(
            lookup_mod_setting(&settings_path, &storage_path, "Test Mod", "volume"),
            Some(JsonValue::from(7))
        );
        assert_eq!(
            lookup_mod_setting(&settings_path, &storage_path, "Test Mod", "label"),
            Some(JsonValue::String("normal".into()))
        );
        assert_eq!(
            lookup_mod_setting(&settings_path, &storage_path, "Test Mod", "noDefault"),
            None
        );
        assert_eq!(
            lookup_mod_setting(&settings_path, &storage_path, "Test Mod", "missing"),
            None
        );
        let keys = lookup_mod_setting(&settings_path, &storage_path, "Test Mod", "keys").unwrap();
        assert_eq!(keys["keyboard"], JsonValue::String("A".into()));
        assert_eq!(keys["gamepad"], JsonValue::String("X".into()));

        fs::create_dir_all(storage_path.parent().unwrap()).unwrap();
        fs::write(
            &storage_path,
            r#"{"Test Mod": {"enabled": false, "custom": 12}}"#,
        )
        .unwrap();
        assert_eq!(
            lookup_mod_setting(&settings_path, &storage_path, "Test Mod", "enabled"),
            Some(JsonValue::Bool(false))
        );
        assert_eq!(
            lookup_mod_setting(&settings_path, &storage_path, "Test Mod", "custom"),
            Some(JsonValue::from(12))
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn mod_settings_require_the_mod_settings_file() {
        let (root, settings_path, storage_path) = temp_settings("missing-file");
        fs::create_dir_all(storage_path.parent().unwrap()).unwrap();
        fs::write(&storage_path, r#"{"Test Mod": {"enabled": true}}"#).unwrap();
        assert_eq!(
            lookup_mod_setting(&settings_path, &storage_path, "Test Mod", "enabled"),
            None
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn get_mod_setting_is_available_from_lua_with_the_script_mod_folder() {
        let mods_dir = std::env::current_exe()
            .expect("test executable path")
            .parent()
            .expect("test executable directory")
            .join("mods");
        let folder = format!(
            "getmodsettingtest{}{}",
            std::process::id(),
            NEXT_SETTINGS_ID.fetch_add(1, Ordering::Relaxed)
        );
        let mod_dir = mods_dir.join(&folder);
        let data_dir = mod_dir.join("data");
        fs::create_dir_all(&data_dir).unwrap();
        fs::write(
            data_dir.join("settings.json"),
            r#"[
                {"save": "enabled", "type": "bool", "value": true},
                {"save": "volume", "type": "int", "value": 7},
                {"save": "keys", "type": "keybind", "keyboard": "A", "gamepad": "X"}
            ]"#,
        )
        .unwrap();
        let script_path = mod_dir.join("settings_test.lua");
        fs::write(
            &script_path,
            r#"
                assert(getModSetting('enabled') == true)
                assert(getModSetting('volume') == 7)
                local keys = getModSetting('keys')
                assert(keys.keyboard == 'A' and keys.gamepad == 'X')
                assert(getModSetting('missing') == nil)
                assert(getModSetting('enabled', 'missing-mod') == nil)
                assert(getModSetting('enabled', '') == nil)
            "#,
        )
        .unwrap();

        crate::backend::mod_support::initialize();
        let mut manager =
            ScriptManager::new(crate::backend::script_runtime::ScriptRuntimeConfig::default());
        register_api(&mut manager);
        assert!(manager.load_script(&script_path).unwrap());
        let _ = fs::remove_dir_all(mod_dir);
    }

    #[test]
    fn color_helpers_accept_common_names_and_hex_forms() {
        assert_eq!(color_from_name("ReD"), Some(0xFFFF0000));
        assert_eq!(parse_hex_color("#12aBcD"), Some(0xFF12ABCD));
        assert_eq!(parse_hex_color("0x80123456"), Some(0x80123456));
        assert_eq!(parse_hex_color("bad-color"), None);
    }

    #[test]
    fn color_helpers_are_registered_in_lua() {
        let path = std::env::temp_dir().join(format!("lua-color-{}.lua", std::process::id()));
        std::fs::write(
            &path,
            r#"
                assert(FlxColor.RED == 0xFFFF0000)
                assert(FlxColor('red') == FlxColor.RED)
                assert(FlxColor('#00FF00') == 0xFF00FF00)
                assert(getColorFromName('BLUE') == 0xFF0000FF)
                assert(getColorFromHex('FF00FF') == 0xFFFF00FF)
                assert(getColorFromString('#00FF00') == 0xFF00FF00)
                assert(random(0, 10) >= 0 and random(0, 10) < 10)
                assert(getRandomInt(2, 2) == 2)
                assert(getRandomFloat(3, 3) == 3)
                assert(getRandomBool(100) == true)
                assert(getRandomBool(0) == false)
                assert(stringStartsWith('hello world', 'hello'))
                assert(not stringStartsWith('hello world', 'world'))
                assert(stringEndsWith('hello world', 'world'))
                assert(not stringEndsWith('hello world', 'hello'))
                local parts = stringSplit('a,b,,c', ',')
                assert(#parts == 4 and parts[1] == 'a' and parts[3] == '' and parts[4] == 'c')
                local characters = stringSplit('abc', '')
                assert(#characters == 3 and characters[2] == 'b')
                assert(stringTrim('  hi  ') == 'hi')
                debugPrint('hello from lua')
            "#,
        )
        .unwrap();
        let mut manager =
            ScriptManager::new(crate::backend::script_runtime::ScriptRuntimeConfig::default());
        register_api(&mut manager);
        assert!(manager.load_script(&path).unwrap());
        let _ = std::fs::remove_file(path);
    }
}
