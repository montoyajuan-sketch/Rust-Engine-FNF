//! Psych-style script management: running scripts, cross-script calls and
//! shared variables. Loading and removing files is deferred to the state so
//! the VM list is never mutated in the middle of callback dispatch.
use crate::backend::script_runtime::{
    FUNCTION_CONTINUE, ScriptManager, ScriptRegistry, ScriptValue,
};
use mlua::{Lua, Value, Variadic};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LuaScriptCommand {
    Add {
        file: String,
        ignore_already_running: bool,
    },
    Remove {
        file: String,
    },
}

#[derive(Clone)]
pub struct LuaScriptApi {
    registry: ScriptRegistry,
    commands: Arc<Mutex<Vec<LuaScriptCommand>>>,
}

impl Default for LuaScriptApi {
    fn default() -> Self {
        Self::new(ScriptRegistry::default())
    }
}

impl LuaScriptApi {
    pub fn new(registry: ScriptRegistry) -> Self {
        Self {
            registry,
            commands: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn registry(&self) -> &ScriptRegistry {
        &self.registry
    }

    pub fn register_api(&self, manager: &mut ScriptManager) {
        let registry = self.registry.clone();
        let commands = Arc::clone(&self.commands);
        manager.register_api(move |lua| install_script_api(lua, &registry, &commands));
    }

    pub fn take_commands(&self) -> Vec<LuaScriptCommand> {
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

fn install_script_api(
    lua: &Lua,
    registry: &ScriptRegistry,
    commands: &Arc<Mutex<Vec<LuaScriptCommand>>>,
) -> mlua::Result<()> {
    let running_registry = registry.clone();
    lua.globals().set(
        "getRunningScripts",
        lua.create_function(move |lua, ()| {
            let table = lua.create_table()?;
            for (index, name) in running_registry.script_names().into_iter().enumerate() {
                table.set(index + 1, name)?;
            }
            Ok(table)
        })?,
    )?;

    let running_registry = registry.clone();
    lua.globals().set(
        "isRunning",
        lua.create_function(move |_lua, script_file: Option<String>| {
            Ok(script_file.is_some_and(|file| running_registry.is_running(&file)))
        })?,
    )?;

    let call_registry = registry.clone();
    lua.globals().set(
        "callScript",
        lua.create_function(move |lua, args: Variadic<Value>| {
            let Some(file) = string_arg(&args, 0) else {
                return Ok(Value::Nil);
            };
            let Some(function) = string_arg(&args, 1) else {
                return Ok(Value::Nil);
            };
            let mut values = Vec::new();
            for (index, value) in args.iter().enumerate().skip(2) {
                if index == 2
                    && let Value::Table(table) = value
                {
                    for value in table.clone().sequence_values::<Value>() {
                        if let Ok(value) = value {
                            values.push(ScriptValue::from_lua_value(value));
                        }
                    }
                    break;
                }
                values.push(ScriptValue::from_lua_value(value.clone()));
            }
            let current = current_script_name(lua);
            match call_registry.call_script(lua, current.as_deref(), &file, &function, &values) {
                Some(value) => value.into_lua_value(lua),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    for name in ["callOnScripts", "callOnLuas"] {
        let call_registry = registry.clone();
        lua.globals().set(
            name,
            lua.create_function(move |lua, args: Variadic<Value>| {
                let Some(function) = string_arg(&args, 0) else {
                    return Ok(Value::Nil);
                };
                let mut values = Vec::new();
                if let Some(Value::Table(table)) = args.get(1) {
                    for value in table.clone().sequence_values::<Value>() {
                        if let Ok(value) = value {
                            values.push(ScriptValue::from_lua_value(value));
                        }
                    }
                }
                let ignore_stops = boolean_arg(&args, 2).unwrap_or(false);
                let ignore_self = boolean_arg(&args, 3).unwrap_or(true);
                let current = current_script_name(lua);
                let mut exclusions = Vec::new();
                if let Some(Value::Table(table)) = args.get(4) {
                    for value in table.clone().sequence_values::<String>() {
                        if let Ok(value) = value {
                            exclusions.push(value);
                        }
                    }
                }
                if ignore_self
                    && let Some(current) = current.as_deref()
                    && !exclusions.iter().any(|excluded| excluded == current)
                {
                    exclusions.push(current.to_string());
                }
                let mut exclude_values = vec![ScriptValue::String(FUNCTION_CONTINUE.to_string())];
                if let Some(Value::Table(table)) = args.get(5) {
                    for value in table.clone().sequence_values::<Value>() {
                        if let Ok(value) = value {
                            exclude_values.push(ScriptValue::from_lua_value(value));
                        }
                    }
                }
                call_registry
                    .call_on_all(
                        lua,
                        current.as_deref(),
                        &function,
                        &values,
                        ignore_stops,
                        &exclusions,
                        &exclude_values,
                    )
                    .into_lua_value(lua)
            })?,
        )?;
    }

    let set_var_registry = registry.clone();
    lua.globals().set(
        "setVar",
        lua.create_function(move |_lua, args: Variadic<Value>| {
            let Some(name) = string_arg(&args, 0) else {
                return Ok(Value::Nil);
            };
            let value = args.get(1).cloned().unwrap_or(Value::Nil);
            set_var_registry.set_variable(&name, ScriptValue::from_lua_value(value.clone()));
            Ok(value)
        })?,
    )?;

    let get_var_registry = registry.clone();
    lua.globals().set(
        "getVar",
        lua.create_function(move |lua, name: Option<String>| {
            let Some(name) = name else {
                return Ok(Value::Nil);
            };
            match get_var_registry.variable(&name) {
                Some(value) => value.into_lua_value(lua),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    let add_commands = Arc::clone(commands);
    lua.globals().set(
        "addLuaScript",
        lua.create_function(move |_lua, args: Variadic<Value>| {
            let Some(file) = string_arg(&args, 0) else {
                return Ok(Value::Nil);
            };
            if file.trim().is_empty() || file.len() > 1024 {
                return Ok(Value::Nil);
            }
            push_script_command(
                &add_commands,
                LuaScriptCommand::Add {
                    file,
                    ignore_already_running: boolean_arg(&args, 1).unwrap_or(false),
                },
            );
            Ok(Value::Nil)
        })?,
    )?;

    let remove_registry = registry.clone();
    let remove_commands = Arc::clone(commands);
    lua.globals().set(
        "removeLuaScript",
        lua.create_function(move |_lua, script_file: Option<String>| {
            let Some(file) = script_file else {
                return Ok(false);
            };
            if !remove_registry.is_running(&file) {
                return Ok(false);
            }
            push_script_command(&remove_commands, LuaScriptCommand::Remove { file });
            Ok(true)
        })?,
    )?;

    for name in ["setOnScripts", "setOnLuas"] {
        let set_on_registry = registry.clone();
        lua.globals().set(
            name,
            lua.create_function(move |lua, args: Variadic<Value>| {
                let Some(variable) = string_arg(&args, 0) else {
                    return Ok(Value::Nil);
                };
                let value = ScriptValue::from_lua_value(args.get(1).cloned().unwrap_or(Value::Nil));
                let mut exclusions = Vec::new();
                if let Some(Value::Table(table)) = args.get(3) {
                    for value in table.clone().sequence_values::<String>() {
                        if let Ok(value) = value {
                            exclusions.push(value);
                        }
                    }
                }
                if boolean_arg(&args, 2).unwrap_or(false)
                    && let Some(current) = current_script_name(lua)
                    && !exclusions.iter().any(|excluded| excluded == &current)
                {
                    exclusions.push(current);
                }
                set_on_registry.set_global_on_all(&variable, &value, &exclusions);
                Ok(Value::Nil)
            })?,
        )?;
    }

    Ok(())
}

fn push_script_command(commands: &Arc<Mutex<Vec<LuaScriptCommand>>>, command: LuaScriptCommand) {
    if let Ok(mut commands) = commands.lock()
        && commands.len() < 256
    {
        commands.push(command);
    }
}

fn current_script_name(lua: &Lua) -> Option<String> {
    lua.globals()
        .get::<Option<String>>("scriptName")
        .ok()
        .flatten()
}

fn string_arg(args: &[Value], index: usize) -> Option<String> {
    match args.get(index) {
        Some(Value::String(value)) => Some(value.to_string_lossy()),
        _ => None,
    }
}

fn boolean_arg(args: &[Value], index: usize) -> Option<bool> {
    match args.get(index) {
        Some(Value::Boolean(value)) => Some(*value),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEST_ID: AtomicU64 = AtomicU64::new(1);

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let id = NEXT_TEST_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "rust-engine-lua-scripts-{}-{id}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("create test directory");
            Self(path)
        }

        fn write(&self, name: &str, content: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, content).expect("write test script");
            path
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn number(value: &ScriptValue) -> f64 {
        match value {
            ScriptValue::Integer(value) => *value as f64,
            ScriptValue::Number(value) => *value,
            other => panic!("expected a number, got {other:?}"),
        }
    }

    #[test]
    fn script_management_api_calls_and_shares_values_between_scripts() {
        let directory = TestDirectory::new();
        let first = directory.write(
            "a.lua",
            r#"
function double(value)
  return value * 2
end
function read_shared()
  return shared
end
"#,
        );
        let second = directory.write(
            "b.lua",
            r#"
function run()
  setVar('answer', 21)
  return callScript('a', 'double', {getVar('answer')})
end
function manage()
  return isRunning('a') and isRunning('b') and #getRunningScripts() == 2
end
function store_table()
  setVar('config', {value = 7, nested = {1, 2}})
  return getVar('config').value
end
function publish()
  setOnScripts('shared', 5, true)
end
function enqueue()
  addLuaScript('scripts/extra')
  return removeLuaScript('a')
end
"#,
        );

        let mut manager = ScriptManager::default();
        let api = LuaScriptApi::new(manager.registry());
        api.register_api(&mut manager);
        assert!(manager.load_script(&first).expect("load first script"));
        assert!(manager.load_script(&second).expect("load second script"));
        assert_eq!(manager.registry().script_names().len(), 2);
        assert!(manager.registry().is_running("a"));
        assert!(manager.registry().is_running("b.lua"));
        assert!(!manager.registry().is_running("missing"));

        let value = manager.call_all("run", &[], false).return_value;
        assert_eq!(number(&value), 42.0);
        assert_eq!(
            manager.call_all("manage", &[], false).return_value,
            ScriptValue::Boolean(true)
        );

        let value = manager.call_all("store_table", &[], false).return_value;
        assert_eq!(number(&value), 7.0);
        assert!(matches!(
            manager.registry().variable("config"),
            Some(ScriptValue::Table(_))
        ));

        manager.call_all("publish", &[], false);
        let value = manager.call_all("read_shared", &[], false).return_value;
        assert_eq!(number(&value), 5.0);

        assert_eq!(
            manager.call_all("enqueue", &[], false).return_value,
            ScriptValue::Boolean(true)
        );
        assert_eq!(
            api.take_commands(),
            vec![
                LuaScriptCommand::Add {
                    file: "scripts/extra".to_string(),
                    ignore_already_running: false,
                },
                LuaScriptCommand::Remove {
                    file: "a".to_string(),
                },
            ]
        );

        let name = manager
            .registry()
            .resolve("a")
            .expect("first script running");
        assert!(manager.remove_script(&name));
        assert!(!manager.registry().is_running("a"));
        assert_eq!(
            manager.call_all("manage", &[], false).return_value,
            ScriptValue::Boolean(false)
        );
    }

    #[test]
    fn call_on_scripts_invokes_peers_and_respects_psych_stops() {
        let directory = TestDirectory::new();
        let first = directory.write(
            "first.lua",
            r#"
function label()
  return 'first'
end
function relay(value)
  setVar('relay', tostring(getVar('relay')) .. 'A' .. tostring(value))
  return value + 1
end
function stopper()
  setVar('stopped', 'first')
  return Function_StopLua
end
"#,
        );
        let second = directory.write(
            "second.lua",
            r#"
function label()
  return 'second'
end
function relay(value)
  setVar('relay', tostring(getVar('relay')) .. 'B' .. tostring(value))
  return value + 2
end
function stopper()
  setVar('stopped', 'second')
end
"#,
        );
        let third = directory.write(
            "third.lua",
            r#"
function run()
  setVar('relay', '')
  local result = callOnScripts('relay', {10})
  return result .. '|' .. getVar('relay')
end
function run_missing()
  return callOnScripts('missingFunction') == Function_Continue
end
function run_excluding_first()
  return callOnScripts('label', {}, false, true, {'first'})
end
function run_stop(ignore)
  setVar('stopped', '')
  local result = callOnScripts('stopper', {}, ignore)
  return tostring(result == Function_StopLua) .. '|' .. getVar('stopped')
end
"#,
        );

        let mut manager = ScriptManager::default();
        let api = LuaScriptApi::new(manager.registry());
        api.register_api(&mut manager);
        for path in [&first, &second, &third] {
            assert!(manager.load_script(path).expect("load script"));
        }

        assert_eq!(
            manager.call_all("run", &[], false).return_value,
            ScriptValue::String("12|A10B10".to_string())
        );
        assert_eq!(
            manager.call_all("run_missing", &[], false).return_value,
            ScriptValue::Boolean(true)
        );
        assert_eq!(
            manager
                .call_all("run_excluding_first", &[], false)
                .return_value,
            ScriptValue::String("second".to_string())
        );
        assert_eq!(
            manager
                .call_all("run_stop", &[ScriptValue::Boolean(false)], false)
                .return_value,
            ScriptValue::String("true|first".to_string())
        );
        assert_eq!(
            manager
                .call_all("run_stop", &[ScriptValue::Boolean(true)], false)
                .return_value,
            ScriptValue::String("true|second".to_string())
        );
    }
}
