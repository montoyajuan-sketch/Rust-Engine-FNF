//! Psych-style persistent save data for Lua scripts.
//!
//! Psych exposes `initSaveData`, `flushSaveData`, `getDataFromSave`,
//! `setDataFromSave` and `eraseSaveData` on top of FlxSave. FlxSave's binary
//! shared-object format is engine specific, so the Rust engine stores the same
//! dynamic values as readable JSON under `save/<folder>/<name>.json`.

use crate::backend::script_runtime::ScriptManager;
use mlua::{Lua, Value};
use serde_json::{Map as JsonMap, Value as JsonValue};
use std::collections::HashMap;
use std::path::{Component, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug)]
struct SaveSlot {
    path: PathBuf,
    data: JsonMap<String, JsonValue>,
}

#[derive(Clone)]
pub struct LuaSaveApi {
    root: PathBuf,
    slots: Arc<Mutex<HashMap<String, SaveSlot>>>,
}

impl Default for LuaSaveApi {
    fn default() -> Self {
        Self {
            root: PathBuf::from("save"),
            slots: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

impl LuaSaveApi {
    #[cfg(test)]
    fn with_root(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            slots: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn register_api(&self, manager: &mut ScriptManager) {
        let root = self.root.clone();
        let slots = Arc::clone(&self.slots);

        manager.register_api(move |lua: &Lua| {
            let init_root = root.clone();
            let init_slots = Arc::clone(&slots);
            lua.globals().set(
                "initSaveData",
                lua.create_function(move |_lua, (name, folder): (String, Option<String>)| {
                    let Some(path) = save_path(&init_root, &name, folder.as_deref()) else {
                        return Ok(());
                    };
                    let key = save_key(&name);
                    let Ok(mut slots) = init_slots.lock() else {
                        return Err(mlua::Error::RuntimeError(
                            "Lua save data lock poisoned".into(),
                        ));
                    };
                    if slots.contains_key(&key) {
                        return Ok(());
                    }
                    let data = std::fs::read_to_string(&path)
                        .ok()
                        .and_then(|raw| serde_json::from_str::<JsonValue>(&raw).ok())
                        .and_then(|value| value.as_object().cloned())
                        .unwrap_or_default();
                    slots.insert(key, SaveSlot { path, data });
                    Ok(())
                })?,
            )?;

            let flush_slots = Arc::clone(&slots);
            lua.globals().set(
                "flushSaveData",
                lua.create_function(move |_lua, name: String| flush_slot(&flush_slots, &name))?,
            )?;

            let flush_slots = Arc::clone(&slots);
            lua.globals().set(
                "flushAllSaveData",
                lua.create_function(move |_lua, ()| {
                    let Ok(slots) = flush_slots.lock() else {
                        return Err(mlua::Error::RuntimeError(
                            "Lua save data lock poisoned".into(),
                        ));
                    };
                    for slot in slots.values() {
                        write_slot(slot)?;
                    }
                    Ok(())
                })?,
            )?;

            let erase_slots = Arc::clone(&slots);
            lua.globals().set(
                "eraseSaveData",
                lua.create_function(move |_lua, name: String| {
                    let key = save_key(&name);
                    let Ok(mut slots) = erase_slots.lock() else {
                        return Err(mlua::Error::RuntimeError(
                            "Lua save data lock poisoned".into(),
                        ));
                    };
                    if let Some(slot) = slots.remove(&key) {
                        let _ = std::fs::remove_file(slot.path);
                    }
                    Ok(())
                })?,
            )?;

            let get_slots = Arc::clone(&slots);
            lua.globals().set(
                "getDataFromSave",
                lua.create_function(
                    move |lua, (name, field, default): (String, String, Option<Value>)| {
                        let key = save_key(&name);
                        let value = get_slots
                            .lock()
                            .ok()
                            .and_then(|slots| slots.get(&key).cloned())
                            .and_then(|slot| slot.data.get(&field).cloned());
                        match value {
                            Some(value) => json_to_lua(lua, &value),
                            None => Ok(default.unwrap_or(Value::Nil)),
                        }
                    },
                )?,
            )?;

            let set_slots = Arc::clone(&slots);
            lua.globals().set(
                "setDataFromSave",
                lua.create_function(move |_lua, (name, field, value): (String, String, Value)| {
                    let value = lua_to_json(&value, 0)?;
                    let key = save_key(&name);
                    let Ok(mut slots) = set_slots.lock() else {
                        return Err(mlua::Error::RuntimeError(
                            "Lua save data lock poisoned".into(),
                        ));
                    };
                    if let Some(slot) = slots.get_mut(&key) {
                        slot.data.insert(field, value);
                    }
                    Ok(())
                })?,
            )?;

            Ok(())
        });
    }

    pub fn clear(&self) {
        if let Ok(mut slots) = self.slots.lock() {
            slots.clear();
        }
    }
}

fn save_key(name: &str) -> String {
    name.trim().to_string()
}

fn save_path(root: &std::path::Path, name: &str, folder: Option<&str>) -> Option<PathBuf> {
    if !valid_save_name(name) {
        return None;
    }
    let folder = folder.unwrap_or("psychenginemods");
    if !valid_save_folder(folder) {
        return None;
    }
    Some(root.join(folder).join(format!("{name}.json")))
}

fn valid_save_name(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty()
        && name.len() <= 96
        && !name.starts_with('.')
        && !name
            .chars()
            .any(|character| character.is_control() || matches!(character, '/' | '\\' | ':'))
}

fn valid_save_folder(folder: &str) -> bool {
    let folder = folder.trim().replace('\\', "/");
    if folder.is_empty() || folder.len() > 160 {
        return false;
    }
    let path = std::path::Path::new(&folder);
    !path.is_absolute()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

fn flush_slot(slots: &Arc<Mutex<HashMap<String, SaveSlot>>>, name: &str) -> mlua::Result<()> {
    let key = save_key(name);
    let Ok(slots) = slots.lock() else {
        return Err(mlua::Error::RuntimeError(
            "Lua save data lock poisoned".into(),
        ));
    };
    let Some(slot) = slots.get(&key) else {
        return Ok(());
    };
    write_slot(slot)
}

fn write_slot(slot: &SaveSlot) -> mlua::Result<()> {
    if let Some(parent) = slot.path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            mlua::Error::RuntimeError(format!("could not create save directory: {error}"))
        })?;
    }
    let json = serde_json::to_vec(&JsonValue::Object(slot.data.clone())).map_err(|error| {
        mlua::Error::RuntimeError(format!("could not serialize save data: {error}"))
    })?;
    std::fs::write(&slot.path, json)
        .map_err(|error| mlua::Error::RuntimeError(format!("could not write save data: {error}")))
}

pub(crate) fn json_to_lua(lua: &Lua, value: &JsonValue) -> mlua::Result<Value> {
    Ok(match value {
        JsonValue::Null => Value::Nil,
        JsonValue::Bool(value) => Value::Boolean(*value),
        JsonValue::Number(value) => {
            if let Some(integer) = value.as_i64() {
                Value::Integer(integer)
            } else {
                Value::Number(value.as_f64().unwrap_or(0.0))
            }
        }
        JsonValue::String(value) => Value::String(lua.create_string(value)?),
        JsonValue::Array(values) => {
            let table = lua.create_table()?;
            for (index, value) in values.iter().enumerate() {
                table.set(index + 1, json_to_lua(lua, value)?)?;
            }
            Value::Table(table)
        }
        JsonValue::Object(values) => {
            let table = lua.create_table()?;
            for (key, value) in values {
                table.set(key.as_str(), json_to_lua(lua, value)?)?;
            }
            Value::Table(table)
        }
    })
}

fn lua_to_json(value: &Value, depth: usize) -> mlua::Result<JsonValue> {
    if depth > 16 {
        return Err(mlua::Error::RuntimeError(
            "save data nesting is too deep".into(),
        ));
    }
    Ok(match value {
        Value::Nil => JsonValue::Null,
        Value::Boolean(value) => JsonValue::Bool(*value),
        Value::Integer(value) => JsonValue::Number((*value).into()),
        Value::Number(value) => serde_json::Number::from_f64(*value)
            .map(JsonValue::Number)
            .ok_or_else(|| mlua::Error::RuntimeError("save data number is not finite".into()))?,
        Value::String(value) => JsonValue::String(value.to_string_lossy()),
        Value::Table(table) => {
            let length = table.raw_len();
            let mut is_array = length > 0;
            if is_array {
                for index in 1..=length {
                    if table.raw_get::<Value>(index)? == Value::Nil {
                        is_array = false;
                        break;
                    }
                }
            }
            if is_array && table.clone().pairs::<Value, Value>().count() == length {
                let mut values = Vec::with_capacity(length);
                for index in 1..=length {
                    values.push(lua_to_json(&table.raw_get::<Value>(index)?, depth + 1)?);
                }
                JsonValue::Array(values)
            } else {
                let mut values = JsonMap::new();
                for pair in table.clone().pairs::<Value, Value>() {
                    let (key, value) = pair?;
                    let key = match key {
                        Value::String(key) => key.to_string_lossy(),
                        Value::Integer(key) => key.to_string(),
                        Value::Number(key) if key.is_finite() => key.to_string(),
                        _ => continue,
                    };
                    values.insert(key, lua_to_json(&value, depth + 1)?);
                }
                JsonValue::Object(values)
            }
        }
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "unsupported value in save data: {}",
                other.type_name()
            )));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::script_runtime::ScriptRuntimeConfig;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(1);

    fn temp_root(label: &str) -> PathBuf {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "rust-engine-lua-save-{label}-{}-{id}",
            std::process::id()
        ))
    }

    fn run_script(api: &LuaSaveApi, source: &str) {
        let root = temp_root("script");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("save_test.lua");
        fs::write(&path, source).unwrap();
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        api.register_api(&mut manager);
        assert!(manager.load_script(&path).unwrap());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn save_values_round_trip_through_flush_and_reload() {
        let root = temp_root("round-trip");
        let api = LuaSaveApi::with_root(&root);
        run_script(
            &api,
            r#"
                initSaveData('progress')
                assert(getDataFromSave('progress', 'missing', 7) == 7)
                setDataFromSave('progress', 'score', 123)
                setDataFromSave('progress', 'name', 'Boyfriend')
                setDataFromSave('progress', 'flags', {true, false, true})
                setDataFromSave('progress', 'stats', {wins = 4, best = 1.5})
                flushSaveData('progress')
            "#,
        );

        let loaded = LuaSaveApi::with_root(&root);
        run_script(
            &loaded,
            r#"
                initSaveData('progress')
                assert(getDataFromSave('progress', 'score') == 123)
                assert(getDataFromSave('progress', 'name') == 'Boyfriend')
                local flags = getDataFromSave('progress', 'flags')
                assert(flags[1] == true and flags[2] == false and flags[3] == true)
                local stats = getDataFromSave('progress', 'stats')
                assert(stats.wins == 4 and stats.best == 1.5)
                eraseSaveData('progress')
            "#,
        );

        assert!(!root.join("psychenginemods/progress.json").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn save_names_cannot_escape_the_save_directory() {
        assert!(!valid_save_name("../progress"));
        assert!(!valid_save_name("nested/name"));
        assert!(!valid_save_folder("../outside"));
        assert!(valid_save_name("progress"));
        assert!(valid_save_folder("psychenginemods/extras"));

        let root = temp_root("traversal");
        assert!(save_path(&root, "../escape", None).is_none());
        assert!(save_path(&root, "ok", Some("../escape")).is_none());
        assert_eq!(
            save_path(&root, "ok", None),
            Some(root.join("psychenginemods/ok.json"))
        );
    }
}
