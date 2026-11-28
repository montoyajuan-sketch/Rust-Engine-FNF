use mlua::{Lua, Value, Variadic};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LuaEventCommand {
    pub name: String,
    pub value1: String,
    pub value2: String,
}

#[derive(Clone, Default)]
pub struct LuaEventApi {
    commands: Arc<Mutex<Vec<LuaEventCommand>>>,
}

impl LuaEventApi {
    pub fn register_api(&self, manager: &mut crate::backend::script_runtime::ScriptManager) {
        let shared = Arc::clone(&self.commands);
        manager.register_api(move |lua: &Lua| {
            let commands = Arc::clone(&shared);
            lua.globals().set(
                "triggerEvent",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let Some(name) = string_arg(&args, 0) else {
                        return Ok(false);
                    };
                    if name.trim().is_empty() {
                        return Ok(false);
                    }
                    let command = LuaEventCommand {
                        name: name.trim().to_string(),
                        value1: string_arg(&args, 1).unwrap_or_default(),
                        value2: string_arg(&args, 2).unwrap_or_default(),
                    };
                    if let Ok(mut queue) = commands.lock() {
                        if queue.len() < 256 {
                            queue.push(command);
                            return Ok(true);
                        }
                    }
                    Ok(false)
                })?,
            )?;
            Ok(())
        });
    }

    pub fn take_commands(&self) -> Vec<LuaEventCommand> {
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

fn string_arg(args: &[Value], index: usize) -> Option<String> {
    match args.get(index)? {
        Value::String(value) => Some(value.to_string_lossy()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::script_runtime::{ScriptManager, ScriptRuntimeConfig};
    use std::fs;

    #[test]
    fn psych_trigger_event_queues_name_and_two_values() {
        let path = std::env::temp_dir().join(format!("lua-events-{}.lua", std::process::id()));
        fs::write(
            &path,
            r#"
            assert(triggerEvent('Add Camera Zoom', '0.05', '0.1') == true)
            assert(triggerEvent('Hey!', 'bf', '0.6') == true)
            assert(triggerEvent('  ', '', '') == false)
        "#,
        )
        .unwrap();

        let api = LuaEventApi::default();
        let mut test_config = ScriptRuntimeConfig::default();
        // The test stresses the 256-entry queue, not the VM's 8ms production budget.
        test_config.max_execution_time = std::time::Duration::from_millis(100);
        let mut manager = ScriptManager::new(test_config);
        api.register_api(&mut manager);
        assert!(manager.load_script(&path).unwrap());

        let commands = api.take_commands();
        let _ = fs::remove_file(path);
        assert_eq!(
            commands,
            vec![
                LuaEventCommand {
                    name: "Add Camera Zoom".into(),
                    value1: "0.05".into(),
                    value2: "0.1".into(),
                },
                LuaEventCommand {
                    name: "Hey!".into(),
                    value1: "bf".into(),
                    value2: "0.6".into(),
                },
            ]
        );
    }

    #[test]
    fn trigger_event_queue_has_a_hard_limit() {
        let path =
            std::env::temp_dir().join(format!("lua-events-limit-{}.lua", std::process::id()));
        fs::write(
            &path,
            r#"
            accepted = 0
            for i = 1, 300 do
                if triggerEvent('Hey!', 'bf', '0.6') then accepted = accepted + 1 end
            end
            assert(accepted == 256)
        "#,
        )
        .unwrap();

        let api = LuaEventApi::default();
        // This test exercises the 256-command queue cap, not the production
        // execution budget. A generous budget keeps it stable on loaded CI
        // machines while the default 8 ms limit remains enforced elsewhere.
        let mut manager = ScriptManager::new(ScriptRuntimeConfig {
            max_execution_time: std::time::Duration::from_millis(250),
            ..ScriptRuntimeConfig::default()
        });
        api.register_api(&mut manager);
        assert!(manager.load_script(&path).unwrap());
        let commands = api.take_commands();
        let _ = fs::remove_file(path);
        assert_eq!(commands.len(), 256);
    }
}
