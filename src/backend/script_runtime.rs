#![allow(dead_code)]

//! Isolated Lua runtime for Psych Engine-style mod scripts.
//!
//! This module deliberately does not depend on PlayState. The first integration
//! stage provides independent VMs, deterministic script discovery, global
//! variables, callback dispatch, diagnostics, and execution/resource limits.
//! The Psych API bridge is added by later stages.

use mlua::{Error as LuaError, HookTriggers, Lua, MultiValue, Value, VmState};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

type ScriptApiInstaller = Box<dyn Fn(&Lua) -> mlua::Result<()> + Send + Sync + 'static>;

pub const FUNCTION_STOP: &str = "##PSYCHLUA_FUNCTIONSTOP";
pub const FUNCTION_CONTINUE: &str = "##PSYCHLUA_FUNCTIONCONTINUE";
pub const FUNCTION_STOP_LUA: &str = "##PSYCHLUA_FUNCTIONSTOPLUA";
pub const FUNCTION_STOP_HSCRIPT: &str = "##PSYCHLUA_FUNCTIONSTOPHSCRIPT";
pub const FUNCTION_STOP_ALL: &str = "##PSYCHLUA_FUNCTIONSTOPALL";

const SCRIPT_NAME_GLOBAL: &str = "scriptName";
const DEFAULT_ENGINE_COMPAT_VERSION: &str = "1.0.4";

#[derive(Clone, Debug)]
pub struct ScriptRuntimeConfig {
    /// Maximum memory retained by one script VM.
    pub memory_limit_bytes: usize,
    /// Maximum size of an individual source file.
    pub max_source_bytes: usize,
    /// Maximum wall-clock time allowed for one chunk/callback execution.
    pub max_execution_time: Duration,
    /// Lua VM instructions between execution-budget checks.
    pub hook_instruction_interval: u32,
}

impl Default for ScriptRuntimeConfig {
    fn default() -> Self {
        Self {
            memory_limit_bytes: 32 * 1024 * 1024,
            max_source_bytes: 4 * 1024 * 1024,
            max_execution_time: Duration::from_millis(8),
            hook_instruction_interval: 1_000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptErrorPhase {
    Directory,
    Read,
    Initialize,
    Callback,
    Global,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptError {
    pub path: PathBuf,
    pub phase: ScriptErrorPhase,
    pub message: String,
}

impl ScriptError {
    fn new(path: impl Into<PathBuf>, phase: ScriptErrorPhase, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            phase,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ScriptError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{} [{:?}]: {}",
            self.path.display(),
            self.phase,
            self.message
        )
    }
}

impl std::error::Error for ScriptError {}

/// Primitive values and plain tables that can safely cross the Rust/Lua
/// boundary. Functions and userdata remain inside their owning Lua VM.
#[derive(Clone, Debug, PartialEq)]
pub enum ScriptValue {
    Nil,
    Boolean(bool),
    Integer(i64),
    Number(f64),
    String(String),
    Table(Vec<(ScriptValue, ScriptValue)>),
    Other(String),
}

const SCRIPT_VALUE_MAX_DEPTH: usize = 16;
const SCRIPT_VALUE_MAX_TABLE_ENTRIES: usize = 4096;

impl ScriptValue {
    pub fn into_lua_value(&self, lua: &Lua) -> mlua::Result<Value> {
        self.into_lua_value_with_depth(lua, 0)
    }

    fn into_lua_value_with_depth(&self, lua: &Lua, depth: usize) -> mlua::Result<Value> {
        match self {
            Self::Nil => Ok(Value::Nil),
            Self::Boolean(value) => Ok(Value::Boolean(*value)),
            Self::Integer(value) => Ok(Value::Integer(*value)),
            Self::Number(value) => Ok(Value::Number(*value)),
            Self::String(value) => Ok(Value::String(lua.create_string(value)?)),
            Self::Table(pairs) => {
                if depth >= SCRIPT_VALUE_MAX_DEPTH {
                    return Err(LuaError::RuntimeError(
                        "Lua table is nested too deeply".to_string(),
                    ));
                }
                let table = lua.create_table()?;
                for (key, value) in pairs.iter().take(SCRIPT_VALUE_MAX_TABLE_ENTRIES) {
                    let Ok(key) = key.into_lua_value_with_depth(lua, depth + 1) else {
                        continue;
                    };
                    if matches!(key, Value::Nil) {
                        continue;
                    }
                    let Ok(value) = value.into_lua_value_with_depth(lua, depth + 1) else {
                        continue;
                    };
                    table.set(key, value)?;
                }
                Ok(Value::Table(table))
            }
            Self::Other(_) => Err(LuaError::RuntimeError(
                "Unsupported Rust-to-Lua value in this runtime stage".to_string(),
            )),
        }
    }

    pub fn from_lua_value(value: Value) -> Self {
        Self::from_lua_value_with_depth(value, 0)
    }

    fn from_lua_value_with_depth(value: Value, depth: usize) -> Self {
        match value {
            Value::Nil => Self::Nil,
            Value::Boolean(value) => Self::Boolean(value),
            Value::Integer(value) => Self::Integer(value),
            Value::Number(value) => Self::Number(value),
            Value::String(value) => Self::String(value.to_string_lossy()),
            Value::Table(table) => {
                if depth >= SCRIPT_VALUE_MAX_DEPTH {
                    return Self::Other("table".to_string());
                }
                let mut pairs = Vec::new();
                for pair in table.pairs::<Value, Value>() {
                    let Ok((key, value)) = pair else {
                        continue;
                    };
                    if matches!(key, Value::Nil) {
                        continue;
                    }
                    pairs.push((
                        Self::from_lua_value_with_depth(key, depth + 1),
                        Self::from_lua_value_with_depth(value, depth + 1),
                    ));
                    if pairs.len() >= SCRIPT_VALUE_MAX_TABLE_ENTRIES {
                        break;
                    }
                }
                Self::Table(pairs)
            }
            other => Self::Other(other.type_name().to_string()),
        }
    }

    fn is_continue(&self) -> bool {
        matches!(self, Self::String(value) if value == FUNCTION_CONTINUE)
    }

    fn is_stop_lua(&self) -> bool {
        matches!(
            self,
            Self::String(value) if value == FUNCTION_STOP_LUA || value == FUNCTION_STOP_ALL
        )
    }
}

#[derive(Clone, Debug, Default)]
pub struct ScriptLoadReport {
    pub loaded: Vec<PathBuf>,
    pub skipped: Vec<PathBuf>,
    pub errors: Vec<ScriptError>,
}

#[derive(Clone, Debug)]
pub struct ScriptDispatchReport {
    pub scripts_called: usize,
    pub return_value: ScriptValue,
    pub stopped_dispatch: bool,
    pub errors: Vec<ScriptError>,
}

impl Default for ScriptDispatchReport {
    fn default() -> Self {
        Self {
            scripts_called: 0,
            return_value: ScriptValue::String(FUNCTION_CONTINUE.to_string()),
            stopped_dispatch: false,
            errors: Vec::new(),
        }
    }
}

/// Shared handle table for every running Lua VM.
///
/// Psych lets one script query or call another synchronously. To keep that
/// behavior without borrowing the whole `ScriptManager` from inside a Lua
/// callback, the manager publishes cloned `Lua` handles (cheap and reference
/// counted) into this registry. Values crossing scripts are serialized through
/// [`ScriptValue`], which now includes plain tables.
#[derive(Clone, Default)]
pub struct ScriptRegistry {
    inner: Arc<Mutex<ScriptRegistryInner>>,
}

#[derive(Default)]
struct ScriptRegistryInner {
    scripts: Vec<RegisteredScript>,
    variables: HashMap<String, ScriptValue>,
}

#[derive(Clone)]
struct RegisteredScript {
    name: String,
    lua: Lua,
    closed: Arc<AtomicBool>,
}

impl ScriptRegistry {
    fn add_script(&self, name: String, lua: Lua, closed: Arc<AtomicBool>) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        inner.scripts.retain(|script| script.name != name);
        inner.scripts.push(RegisteredScript { name, lua, closed });
    }

    fn remove_script(&self, name: &str) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        inner.scripts.retain(|script| script.name != name);
    }

    fn clear_scripts(&self) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        inner.scripts.clear();
    }

    /// Script names in load order, matching Psych's `getRunningScripts()`.
    pub fn script_names(&self) -> Vec<String> {
        self.inner
            .lock()
            .map(|inner| {
                inner
                    .scripts
                    .iter()
                    .map(|script| script.name.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Resolves a script reference the way `findScript` does for the common
    /// cases: `.lua` is implied and bare folders are matched as suffixes, so
    /// `scripts/foo`, `foo` and an absolute loaded path all find the instance.
    pub fn resolve(&self, input: &str) -> Option<String> {
        let needle = normalize_script_reference(input)?;
        let inner = self.inner.lock().ok()?;
        if let Some(script) = inner
            .scripts
            .iter()
            .find(|script| script.name.to_ascii_lowercase() == needle)
        {
            return Some(script.name.clone());
        }
        let suffix = format!("/{needle}");
        inner
            .scripts
            .iter()
            .find(|script| script.name.to_ascii_lowercase().ends_with(&suffix))
            .map(|script| script.name.clone())
    }

    pub fn is_running(&self, input: &str) -> bool {
        self.resolve(input).is_some()
    }

    pub fn set_variable(&self, name: &str, value: ScriptValue) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.variables.insert(name.to_string(), value);
        }
    }

    pub fn variable(&self, name: &str) -> Option<ScriptValue> {
        self.inner
            .lock()
            .ok()
            .and_then(|inner| inner.variables.get(name).cloned())
    }

    /// Sets a global on every running script except the exclusions. Returns the
    /// number of VMs updated, matching `setOnScripts`/`setOnLuas`.
    pub fn set_global_on_all(
        &self,
        name: &str,
        value: &ScriptValue,
        exclusions: &[String],
    ) -> usize {
        let scripts = self
            .inner
            .lock()
            .map(|inner| inner.scripts.clone())
            .unwrap_or_default();
        let mut updated = 0;
        for script in scripts {
            if exclusions.iter().any(|excluded| excluded == &script.name) {
                continue;
            }
            let Ok(value) = value.into_lua_value(&script.lua) else {
                continue;
            };
            if script.lua.globals().set(name, value).is_ok() {
                updated += 1;
            }
        }
        updated
    }

    /// Calls a global function on another running script. A script may call
    /// itself; in that case the caller's own Lua handle is reused.
    pub fn call_script(
        &self,
        caller: &Lua,
        current_name: Option<&str>,
        input: &str,
        function: &str,
        args: &[ScriptValue],
    ) -> Option<ScriptValue> {
        let target_name = self.resolve(input)?;
        let target_lua = {
            let inner = self.inner.lock().ok()?;
            inner
                .scripts
                .iter()
                .find(|script| script.name == target_name)
                .map(|script| script.lua.clone())?
        };
        let lua = if current_name == Some(target_name.as_str()) {
            caller
        } else {
            &target_lua
        };
        call_registered_function(lua, function, args)
    }

    /// Psych `callOnLuas`/`callOnScripts`: invokes a global on every running
    /// script except exclusions. StopLua/StopAll abort unless ignored, and the
    /// last meaningful return value wins. Defaults to Function_Continue.
    pub fn call_on_all(
        &self,
        caller: &Lua,
        current_name: Option<&str>,
        function: &str,
        args: &[ScriptValue],
        ignore_stops: bool,
        exclusions: &[String],
        exclude_values: &[ScriptValue],
    ) -> ScriptValue {
        let scripts = self
            .inner
            .lock()
            .map(|inner| inner.scripts.clone())
            .unwrap_or_default();
        let exclusions = exclusions
            .iter()
            .map(|excluded| {
                self.resolve(excluded)
                    .unwrap_or_else(|| excluded.to_ascii_lowercase())
            })
            .collect::<Vec<_>>();
        let mut return_value = ScriptValue::String(FUNCTION_CONTINUE.to_string());
        for script in scripts {
            if script.closed.load(Ordering::Relaxed)
                || exclusions.iter().any(|excluded| excluded == &script.name)
            {
                continue;
            }
            let lua = if current_name == Some(script.name.as_str()) {
                caller
            } else {
                &script.lua
            };
            let Some(value) = call_registered_function(lua, function, args) else {
                continue;
            };
            if value.is_stop_lua() && !exclude_values.contains(&value) && !ignore_stops {
                return value;
            }
            if !matches!(value, ScriptValue::Nil) && !exclude_values.contains(&value) {
                return_value = value;
            }
        }
        return_value
    }
}

fn normalize_script_reference(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.len() > 1024 {
        return None;
    }
    let mut reference = trimmed.replace('\\', "/");
    while reference.starts_with("./") {
        reference.drain(..2);
    }
    if !reference.to_ascii_lowercase().ends_with(".lua") {
        reference.push_str(".lua");
    }
    Some(reference.to_ascii_lowercase())
}

fn call_registered_function(
    lua: &Lua,
    function: &str,
    args: &[ScriptValue],
) -> Option<ScriptValue> {
    let function = function.trim();
    if function.is_empty() {
        return None;
    }
    let function: mlua::Function = lua.globals().get(function).ok()?;
    let mut values = MultiValue::new();
    for arg in args {
        values.push_back(arg.into_lua_value(lua).ok()?);
    }
    function
        .call::<Value>(values)
        .ok()
        .map(ScriptValue::from_lua_value)
}

#[derive(Debug)]
pub struct ScriptInstance {
    lua: Lua,
    path: PathBuf,
    script_name: String,
    mod_folder: Option<String>,
    config: ScriptRuntimeConfig,
    /// Shared with the Lua `close()` callback so a script can stop itself.
    closed: Arc<AtomicBool>,
}

impl ScriptInstance {
    fn load(path: PathBuf, config: ScriptRuntimeConfig) -> Result<Self, ScriptError> {
        Self::load_with_api(path, config, &[])
    }

    fn load_with_api(
        path: PathBuf,
        config: ScriptRuntimeConfig,
        api_installers: &[ScriptApiInstaller],
    ) -> Result<Self, ScriptError> {
        let metadata = fs::metadata(&path)
            .map_err(|error| ScriptError::new(&path, ScriptErrorPhase::Read, error.to_string()))?;
        if metadata.len() > config.max_source_bytes as u64 {
            return Err(ScriptError::new(
                &path,
                ScriptErrorPhase::Read,
                format!(
                    "Lua source is too large ({} bytes; limit is {})",
                    metadata.len(),
                    config.max_source_bytes
                ),
            ));
        }

        let source = fs::read_to_string(&path)
            .map_err(|error| ScriptError::new(&path, ScriptErrorPhase::Read, error.to_string()))?;

        // Migrate legacy Psych call sites in memory. The replacement target is
        // a native Rust command bridge; embedded source is parsed into allow-listed
        // commands and is never compiled or executed as Haxe.
        let source = source.replace("runHaxeCode(", "runRustCode(");

        let lua = Lua::new();
        lua.set_memory_limit(config.memory_limit_bytes)
            .map_err(|error| {
                ScriptError::new(&path, ScriptErrorPhase::Initialize, error.to_string())
            })?;

        // Lua::new() opens mlua's safe standard-library subset. Remove
        // filesystem/module loaders and coroutine creation as an extra guard:
        // every script call must pass through this instance's execution budget.
        let globals = lua.globals();
        for name in [
            "io",
            "os",
            "debug",
            "package",
            "require",
            "dofile",
            "loadfile",
            "load",
            "loadstring",
            "collectgarbage",
            "coroutine",
        ] {
            globals.set(name, Value::Nil).map_err(|error| {
                ScriptError::new(&path, ScriptErrorPhase::Initialize, error.to_string())
            })?;
        }

        // Psych mods commonly use os.clock() only as an elapsed-time source
        // for shader uniforms. Restore that harmless function without exposing
        // filesystem, process, environment, date, or shell APIs.
        let script_clock = Instant::now();
        let safe_os = lua.create_table().map_err(|error| {
            ScriptError::new(&path, ScriptErrorPhase::Initialize, error.to_string())
        })?;
        let clock = lua
            .create_function(move |_lua, ()| Ok(script_clock.elapsed().as_secs_f64()))
            .map_err(|error| {
                ScriptError::new(&path, ScriptErrorPhase::Initialize, error.to_string())
            })?;
        safe_os.set("clock", clock).map_err(|error| {
            ScriptError::new(&path, ScriptErrorPhase::Initialize, error.to_string())
        })?;
        globals.set("os", safe_os).map_err(|error| {
            ScriptError::new(&path, ScriptErrorPhase::Initialize, error.to_string())
        })?;

        let script_name = path.to_string_lossy().replace('\\', "/");
        let mod_folder = infer_mod_folder(&path);

        globals
            .set(SCRIPT_NAME_GLOBAL, script_name.as_str())
            .map_err(|error| {
                ScriptError::new(&path, ScriptErrorPhase::Initialize, error.to_string())
            })?;
        globals
            .set("modFolder", mod_folder.as_deref())
            .map_err(|error| {
                ScriptError::new(&path, ScriptErrorPhase::Initialize, error.to_string())
            })?;
        // This is the Psych Lua API compatibility target, not the Rust
        // Engine's own release number.
        globals
            .set("version", DEFAULT_ENGINE_COMPAT_VERSION)
            .map_err(|error| {
                ScriptError::new(&path, ScriptErrorPhase::Initialize, error.to_string())
            })?;
        // Psych's per-script debug flags. Scripts read and toggle these.
        globals.set("luaDebugMode", false).map_err(|error| {
            ScriptError::new(&path, ScriptErrorPhase::Initialize, error.to_string())
        })?;
        globals
            .set("luaDeprecatedWarnings", true)
            .map_err(|error| {
                ScriptError::new(&path, ScriptErrorPhase::Initialize, error.to_string())
            })?;
        for (name, value) in [
            ("Function_Stop", FUNCTION_STOP),
            ("Function_Continue", FUNCTION_CONTINUE),
            ("Function_StopLua", FUNCTION_STOP_LUA),
            ("Function_StopHScript", FUNCTION_STOP_HSCRIPT),
            ("Function_StopAll", FUNCTION_STOP_ALL),
        ] {
            globals.set(name, value).map_err(|error| {
                ScriptError::new(&path, ScriptErrorPhase::Initialize, error.to_string())
            })?;
        }

        // Psych Engine's close(printMessage) stops only this Lua script.
        // Keep the flag shared with the Lua callback so the current callback can
        // finish, while all later callbacks and global updates skip this VM.
        let closed = Arc::new(AtomicBool::new(false));
        let close_signal = Arc::clone(&closed);
        let close_callback = lua
            .create_function(move |_lua, print_message: Option<bool>| {
                close_signal.store(true, Ordering::Relaxed);
                if print_message.unwrap_or(false) {
                    eprintln!("Lua script requested to close itself.");
                }
                Ok(())
            })
            .map_err(|error| {
                ScriptError::new(&path, ScriptErrorPhase::Initialize, error.to_string())
            })?;
        globals.set("close", close_callback).map_err(|error| {
            ScriptError::new(&path, ScriptErrorPhase::Initialize, error.to_string())
        })?;

        for installer in api_installers {
            installer(&lua).map_err(|error| {
                ScriptError::new(&path, ScriptErrorPhase::Initialize, error.to_string())
            })?;
        }

        let instance = Self {
            lua,
            path,
            script_name,
            mod_folder,
            config,
            closed,
        };

        instance.execute_source(&source).map_err(|message| {
            ScriptError::new(&instance.path, ScriptErrorPhase::Initialize, message)
        })?;

        Ok(instance)
    }

    fn execute_with_budget<T>(
        &self,
        operation: impl FnOnce() -> mlua::Result<T>,
    ) -> mlua::Result<T> {
        let budget = self.config.max_execution_time;
        let deadline = Instant::now() + budget;
        let instruction_interval = self.config.hook_instruction_interval.max(100);

        self.lua.set_hook(
            HookTriggers::new().every_nth_instruction(instruction_interval),
            move |_lua, _debug| {
                if Instant::now() >= deadline {
                    Err(LuaError::RuntimeError(format!(
                        "script execution exceeded its {:?} time budget",
                        budget
                    )))
                } else {
                    Ok(VmState::Continue)
                }
            },
        )?;

        let result = operation();
        self.lua.remove_hook();
        result
    }

    fn execute_source(&self, source: &str) -> Result<(), String> {
        self.execute_with_budget(|| self.lua.load(source).set_name(&self.script_name).exec())
            .map_err(|error| error.to_string())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn script_name(&self) -> &str {
        &self.script_name
    }

    /// Cheap reference-counted clone of the VM handle, used by the shared
    /// script registry for cross-script calls.
    pub fn lua_handle(&self) -> Lua {
        self.lua.clone()
    }

    pub fn mod_folder(&self) -> Option<&str> {
        self.mod_folder.as_deref()
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    pub fn close(&mut self) {
        self.closed.store(true, Ordering::Relaxed);
    }

    pub fn has_callback(&self, callback: &str) -> Result<bool, ScriptError> {
        let value = self.lua.globals().get::<Value>(callback).map_err(|error| {
            ScriptError::new(&self.path, ScriptErrorPhase::Global, error.to_string())
        })?;
        Ok(matches!(value, Value::Function(_)))
    }

    pub fn set_global(&self, name: &str, value: &ScriptValue) -> Result<(), ScriptError> {
        if name.trim().is_empty() {
            return Err(ScriptError::new(
                &self.path,
                ScriptErrorPhase::Global,
                "global name cannot be empty",
            ));
        }

        let value = value.into_lua_value(&self.lua).map_err(|error| {
            ScriptError::new(&self.path, ScriptErrorPhase::Global, error.to_string())
        })?;
        self.lua.globals().set(name, value).map_err(|error| {
            ScriptError::new(&self.path, ScriptErrorPhase::Global, error.to_string())
        })
    }

    pub fn get_global(&self, name: &str) -> Result<ScriptValue, ScriptError> {
        let value = self.lua.globals().get::<Value>(name).map_err(|error| {
            ScriptError::new(&self.path, ScriptErrorPhase::Global, error.to_string())
        })?;
        Ok(ScriptValue::from_lua_value(value))
    }

    pub fn call(
        &self,
        callback: &str,
        arguments: &[ScriptValue],
    ) -> Result<ScriptValue, ScriptError> {
        if self.is_closed() {
            return Ok(ScriptValue::String(FUNCTION_CONTINUE.to_string()));
        }

        let callback_value = self.lua.globals().get::<Value>(callback).map_err(|error| {
            ScriptError::new(&self.path, ScriptErrorPhase::Callback, error.to_string())
        })?;

        let Value::Function(function) = callback_value else {
            return Ok(ScriptValue::String(FUNCTION_CONTINUE.to_string()));
        };

        let mut lua_arguments = Vec::with_capacity(arguments.len());
        for argument in arguments {
            lua_arguments.push(argument.into_lua_value(&self.lua).map_err(|error| {
                ScriptError::new(&self.path, ScriptErrorPhase::Callback, error.to_string())
            })?);
        }

        let lua_arguments = MultiValue::from_vec(lua_arguments);
        let result = self
            .execute_with_budget(|| function.call::<Value>(lua_arguments))
            .map_err(|error| {
                ScriptError::new(
                    &self.path,
                    ScriptErrorPhase::Callback,
                    format!("{callback}: {error}"),
                )
            })?;

        Ok(ScriptValue::from_lua_value(result))
    }
}

pub struct ScriptManager {
    config: ScriptRuntimeConfig,
    api_installers: Vec<ScriptApiInstaller>,
    scripts: Vec<ScriptInstance>,
    loaded_paths: HashSet<String>,
    errors: Vec<ScriptError>,
    registry: ScriptRegistry,
}

impl Default for ScriptManager {
    fn default() -> Self {
        Self::new(ScriptRuntimeConfig::default())
    }
}

impl ScriptManager {
    pub fn new(config: ScriptRuntimeConfig) -> Self {
        Self {
            config,
            api_installers: Vec::new(),
            scripts: Vec::new(),
            loaded_paths: HashSet::new(),
            errors: Vec::new(),
            registry: ScriptRegistry::default(),
        }
    }

    /// Shared registry of running VMs used by the script-management Lua API.
    pub fn registry(&self) -> ScriptRegistry {
        self.registry.clone()
    }

    /// Registers a Rust-backed API installer that runs before each script's
    /// top-level chunk and onCreate callback. Installers survive clear()/song changes.
    pub fn register_api<F>(&mut self, installer: F)
    where
        F: Fn(&Lua) -> mlua::Result<()> + Send + Sync + 'static,
    {
        self.api_installers.push(Box::new(installer));
    }

    /// Loads one Lua file. A duplicate path is ignored and returns Ok(false).
    /// A successfully compiled script is kept even if its onCreate callback
    /// fails; the callback failure is recorded for the diagnostics panel.
    pub fn load_script(&mut self, path: impl AsRef<Path>) -> Result<bool, ScriptError> {
        self.load_script_with_globals(path, &[])
    }

    /// Loads one script after setting the supplied engine globals and before
    /// invoking onCreate, so script initialization sees the current song state.
    pub fn load_script_with_globals(
        &mut self,
        path: impl AsRef<Path>,
        initial_globals: &[(String, ScriptValue)],
    ) -> Result<bool, ScriptError> {
        let requested_path = path.as_ref();
        if !requested_path.is_file() {
            return Err(ScriptError::new(
                requested_path,
                ScriptErrorPhase::Read,
                "Lua script file does not exist",
            ));
        }

        if !requested_path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("lua"))
        {
            return Err(ScriptError::new(
                requested_path,
                ScriptErrorPhase::Read,
                "script file must use the .lua extension",
            ));
        }

        let canonical_path = fs::canonicalize(requested_path).map_err(|error| {
            ScriptError::new(requested_path, ScriptErrorPhase::Read, error.to_string())
        })?;
        let path_key = canonical_path
            .to_string_lossy()
            .replace('/', "\\")
            .to_ascii_lowercase();

        if self.loaded_paths.contains(&path_key) {
            return Ok(false);
        }

        let instance = ScriptInstance::load_with_api(
            canonical_path.clone(),
            self.config.clone(),
            &self.api_installers,
        )?;
        for (name, value) in initial_globals {
            if let Err(error) = instance.set_global(name, value) {
                self.errors.push(error);
            }
        }

        self.scripts.push(instance);
        self.loaded_paths.insert(path_key);

        {
            let script = self.scripts.last().expect("script was just inserted");
            self.registry.add_script(
                script.script_name().to_string(),
                script.lua_handle(),
                Arc::clone(&script.closed),
            );
        }

        if let Err(error) = self
            .scripts
            .last()
            .expect("script was just inserted")
            .call("onCreate", &[])
        {
            self.errors.push(error);
        }

        Ok(true)
    }

    /// Loads only direct .lua children, in stable alphabetical order.
    /// This matches Psych's handling of the top-level scripts directory;
    /// later stages decide which other Psych script folders to scan.
    pub fn load_scripts_from_dir(&mut self, directory: impl AsRef<Path>) -> ScriptLoadReport {
        self.load_scripts_from_dir_with_globals(directory, &[])
    }

    /// Loads a directory while injecting initial globals before each onCreate.
    pub fn load_scripts_from_dir_with_globals(
        &mut self,
        directory: impl AsRef<Path>,
        initial_globals: &[(String, ScriptValue)],
    ) -> ScriptLoadReport {
        let directory = directory.as_ref();
        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) => {
                return ScriptLoadReport {
                    errors: vec![ScriptError::new(
                        directory,
                        ScriptErrorPhase::Directory,
                        error.to_string(),
                    )],
                    ..ScriptLoadReport::default()
                };
            }
        };

        let mut files = Vec::new();
        let mut report = ScriptLoadReport::default();

        for entry in entries {
            match entry {
                Ok(entry) => {
                    let path = entry.path();
                    if path.is_file()
                        && path
                            .extension()
                            .and_then(|extension| extension.to_str())
                            .is_some_and(|extension| extension.eq_ignore_ascii_case("lua"))
                    {
                        files.push(path);
                    }
                }
                Err(error) => report.errors.push(ScriptError::new(
                    directory,
                    ScriptErrorPhase::Directory,
                    error.to_string(),
                )),
            }
        }

        files.sort_by_key(|path| {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase()
        });

        for path in files {
            match self.load_script_with_globals(&path, initial_globals) {
                Ok(true) => report.loaded.push(path),
                Ok(false) => report.skipped.push(path),
                Err(error) => report.errors.push(error),
            }
        }

        report
    }

    /// Calls a callback on every loaded script. Function_StopLua and
    /// Function_StopAll stop dispatch to later Lua scripts unless
    /// ignore_stops is true, mirroring Psych's Lua dispatch behavior.
    pub fn call_all(
        &mut self,
        callback: &str,
        arguments: &[ScriptValue],
        ignore_stops: bool,
    ) -> ScriptDispatchReport {
        let mut report = ScriptDispatchReport::default();

        for script in &self.scripts {
            if script.is_closed() {
                continue;
            }

            match script.call(callback, arguments) {
                Ok(value) => {
                    report.scripts_called += 1;

                    if !matches!(value, ScriptValue::Nil) && !value.is_continue() {
                        report.return_value = value.clone();
                    }

                    if value.is_stop_lua() && !ignore_stops {
                        report.stopped_dispatch = true;
                        break;
                    }
                }
                Err(error) => report.errors.push(error),
            }
        }

        self.errors.extend(report.errors.iter().cloned());
        report
    }

    /// Calls onDestroy, unregisters the VM and forgets the path so the same
    /// file can be loaded again later, mirroring `removeLuaScript`.
    pub fn remove_script(&mut self, name: &str) -> bool {
        let Some(index) = self
            .scripts
            .iter()
            .position(|script| script.script_name() == name)
        else {
            return false;
        };

        if !self.scripts[index].is_closed() {
            if let Err(error) = self.scripts[index].call("onDestroy", &[]) {
                self.errors.push(error);
            }
            self.scripts[index].close();
        }

        let removed = self.scripts.remove(index);
        let path_key = removed
            .path
            .to_string_lossy()
            .replace('/', "\\")
            .to_ascii_lowercase();
        self.loaded_paths.remove(&path_key);
        self.registry.remove_script(name);
        true
    }

    pub fn set_global_on_all(&self, name: &str, value: &ScriptValue) -> Vec<ScriptError> {
        self.scripts
            .iter()
            .filter(|script| !script.is_closed())
            .filter_map(|script| script.set_global(name, value).err())
            .collect()
    }

    pub fn scripts(&self) -> &[ScriptInstance] {
        &self.scripts
    }

    pub fn script_count(&self) -> usize {
        self.scripts
            .iter()
            .filter(|script| !script.is_closed())
            .count()
    }

    pub fn take_errors(&mut self) -> Vec<ScriptError> {
        std::mem::take(&mut self.errors)
    }

    /// Calls onDestroy and drops every VM, clearing the path de-duplication set.
    pub fn clear(&mut self) {
        for script in &self.scripts {
            if !script.is_closed() {
                if let Err(error) = script.call("onDestroy", &[]) {
                    self.errors.push(error);
                }
            }
        }
        self.scripts.clear();
        self.registry.clear_scripts();
        self.loaded_paths.clear();
    }
}

fn infer_mod_folder(path: &Path) -> Option<String> {
    let components = path
        .components()
        .filter_map(|component| component.as_os_str().to_str())
        .collect::<Vec<_>>();

    components
        .windows(2)
        .find(|pair| pair[0].eq_ignore_ascii_case("mods"))
        .map(|pair| pair[1].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEST_ID: AtomicU64 = AtomicU64::new(1);

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let id = NEXT_TEST_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "rust-engine-lua-runtime-{}-{id}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("create test directory");
            Self(path)
        }

        fn write(&self, name: &str, content: &str) -> PathBuf {
            let path = self.0.join(name);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("create test subdirectory");
            }
            fs::write(&path, content).expect("write Lua test file");
            path
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn each_script_gets_an_independent_vm_and_global_namespace() {
        let directory = TestDirectory::new();
        let first = directory.write("first.lua", "counter = 10");
        let second = directory.write("second.lua", "counter = 20");

        let first = ScriptInstance::load(first, ScriptRuntimeConfig::default()).unwrap();
        let second = ScriptInstance::load(second, ScriptRuntimeConfig::default()).unwrap();

        assert_eq!(
            first.get_global("counter").unwrap(),
            ScriptValue::Integer(10)
        );
        assert_eq!(
            second.get_global("counter").unwrap(),
            ScriptValue::Integer(20)
        );
        first
            .set_global("counter", &ScriptValue::Integer(99))
            .unwrap();
        assert_eq!(
            first.get_global("counter").unwrap(),
            ScriptValue::Integer(99)
        );
        assert_eq!(
            second.get_global("counter").unwrap(),
            ScriptValue::Integer(20)
        );
    }

    #[test]
    fn callback_arguments_and_return_values_cross_the_boundary() {
        let directory = TestDirectory::new();
        let path = directory.write(
            "callback.lua",
            r#"
                function onBeatHit()
                    beat_count = (beat_count or 0) + 1
                    return Function_Stop
                end

                function addValues(a, b, label)
                    last_label = label
                    return a + b
                end
            "#,
        );

        let script = ScriptInstance::load(path, ScriptRuntimeConfig::default()).unwrap();
        assert_eq!(
            script
                .call(
                    "addValues",
                    &[
                        ScriptValue::Integer(7),
                        ScriptValue::Integer(5),
                        ScriptValue::String("test".to_string()),
                    ],
                )
                .unwrap(),
            ScriptValue::Integer(12)
        );
        assert_eq!(
            script.get_global("last_label").unwrap(),
            ScriptValue::String("test".to_string())
        );
        assert_eq!(
            script.call("onBeatHit", &[]).unwrap(),
            ScriptValue::String(FUNCTION_STOP.to_string())
        );
        assert_eq!(
            script.get_global("beat_count").unwrap(),
            ScriptValue::Integer(1)
        );
    }

    #[test]
    fn unsafe_standard_libraries_and_external_loaders_are_unavailable() {
        let directory = TestDirectory::new();
        let path = directory.write("sandbox.lua", "");
        let script = ScriptInstance::load(path, ScriptRuntimeConfig::default()).unwrap();

        let safe: bool = script
            .lua
            .load(
                r#"
                    return io == nil
                        and type(os) == 'table'
                        and type(os.clock) == 'function'
                        and type(os.clock()) == 'number'
                        and os.execute == nil
                        and os.getenv == nil
                        and os.date == nil
                        and debug == nil
                        and package == nil
                        and require == nil
                        and dofile == nil
                        and loadfile == nil
                        and load == nil
                        and loadstring == nil
                        and coroutine == nil
                "#,
            )
            .eval()
            .unwrap();
        assert!(safe);
        assert!(
            script
                .lua
                .globals()
                .get::<Value>("math")
                .unwrap()
                .type_name()
                == "table"
        );
        assert!(
            script
                .lua
                .globals()
                .get::<Value>("string")
                .unwrap()
                .type_name()
                == "table"
        );
    }

    #[test]
    fn instruction_budget_stops_an_infinite_callback() {
        let directory = TestDirectory::new();
        let path = directory.write(
            "loop.lua",
            "function onUpdate() while true do local x = 1 + 1 end end",
        );
        let script = ScriptInstance::load(
            path,
            ScriptRuntimeConfig {
                max_execution_time: Duration::from_millis(4),
                hook_instruction_interval: 100,
                ..ScriptRuntimeConfig::default()
            },
        )
        .unwrap();

        let started = Instant::now();
        let error = script.call("onUpdate", &[]).unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(error.message.contains("time budget"));
    }

    #[test]
    fn manager_loads_direct_lua_files_once_and_dispatches_in_order() {
        let directory = TestDirectory::new();
        let scripts = directory.0.join("scripts");
        fs::create_dir_all(&scripts).unwrap();
        fs::write(
            scripts.join("b.lua"),
            "function onCreate() order = (order or '') .. 'B' end\nfunction onBeatHit() return Function_StopLua end",
        )
        .unwrap();
        fs::write(
            scripts.join("a.lua"),
            "function onCreate() order = (order or '') .. 'A' end\nfunction onBeatHit() return Function_Continue end",
        )
        .unwrap();
        fs::write(scripts.join("ignored.txt"), "not a Lua script").unwrap();

        let mut manager = ScriptManager::default();
        let report = manager.load_scripts_from_dir(&scripts);

        assert_eq!(report.loaded.len(), 2);
        assert!(report.errors.is_empty());
        assert_eq!(manager.scripts()[0].path().file_name().unwrap(), "a.lua");
        assert_eq!(manager.scripts()[1].path().file_name().unwrap(), "b.lua");

        let first = manager.scripts()[0].get_global("order").unwrap();
        let second = manager.scripts()[1].get_global("order").unwrap();
        assert_eq!(first, ScriptValue::String("A".to_string()));
        assert_eq!(second, ScriptValue::String("B".to_string()));

        let duplicate = manager.load_script(scripts.join("a.lua")).unwrap();
        assert!(!duplicate);

        let dispatch = manager.call_all("onBeatHit", &[], false);
        assert!(dispatch.stopped_dispatch);
        assert_eq!(dispatch.scripts_called, 2);
        assert_eq!(
            dispatch.return_value,
            ScriptValue::String(FUNCTION_STOP_LUA.to_string())
        );
    }

    #[test]
    fn ignore_stops_keeps_dispatching_but_reports_an_exact_function_stop() {
        let directory = TestDirectory::new();
        let stopping = directory.write("first.lua", "function onPause() return Function_Stop end");
        let later = directory.write("second.lua", "function onPause() second_called = true end");

        let mut manager = ScriptManager::default();
        assert!(manager.load_script(stopping).unwrap());
        assert!(manager.load_script(later).unwrap());

        let report = manager.call_all("onPause", &[], true);

        assert_eq!(report.scripts_called, 2);
        assert!(!report.stopped_dispatch);
        assert_eq!(
            report.return_value,
            ScriptValue::String(FUNCTION_STOP.to_string())
        );
        assert_eq!(
            manager.scripts()[1].get_global("second_called").unwrap(),
            ScriptValue::Boolean(true)
        );
    }

    #[test]
    fn later_callbacks_can_override_an_exact_function_stop_like_psych() {
        let directory = TestDirectory::new();
        let stopping = directory.write("first.lua", "function onPause() return Function_Stop end");
        let overriding = directory.write("second.lua", "function onPause() return true end");

        let mut manager = ScriptManager::default();
        assert!(manager.load_script(stopping).unwrap());
        assert!(manager.load_script(overriding).unwrap());

        let report = manager.call_all("onPause", &[], true);

        assert_eq!(report.scripts_called, 2);
        assert!(!report.stopped_dispatch);
        assert_eq!(report.return_value, ScriptValue::Boolean(true));
    }

    #[test]
    fn load_directory_sets_initial_globals_before_on_create() {
        let directory = TestDirectory::new();
        let scripts = directory.0.join("scripts");
        fs::create_dir_all(&scripts).unwrap();
        fs::write(
            scripts.join("init.lua"),
            "function onCreate() loaded_song = songName end",
        )
        .unwrap();

        let mut manager = ScriptManager::default();
        let initial_globals = vec![(
            "songName".to_string(),
            ScriptValue::String("Test Song".to_string()),
        )];
        let report = manager.load_scripts_from_dir_with_globals(&scripts, &initial_globals);

        assert_eq!(report.loaded.len(), 1);
        assert!(report.errors.is_empty());
        assert_eq!(
            manager.scripts()[0].get_global("loaded_song").unwrap(),
            ScriptValue::String("Test Song".to_string())
        );
        assert_eq!(
            manager.scripts()[0].get_global("luaDebugMode").unwrap(),
            ScriptValue::Boolean(false)
        );
        assert_eq!(
            manager.scripts()[0]
                .get_global("luaDeprecatedWarnings")
                .unwrap(),
            ScriptValue::Boolean(true)
        );
    }

    #[test]
    fn close_builtin_stops_only_the_calling_script_after_current_callback() {
        let directory = TestDirectory::new();
        let closing_script = directory.write(
            "stage.lua",
            r#"
                function onCreate()
                    close(true)
                    created_after_close = true
                end

                function onUpdate()
                    should_not_update = true
                end
            "#,
        );
        let active_script =
            directory.write("other.lua", "function onUpdate() other_updated = true end");

        let mut manager = ScriptManager::default();
        assert!(manager.load_script(closing_script).unwrap());
        assert!(manager.load_script(active_script).unwrap());

        assert_eq!(manager.script_count(), 1);
        assert_eq!(
            manager.scripts()[0]
                .get_global("created_after_close")
                .unwrap(),
            ScriptValue::Boolean(true)
        );

        let report = manager.call_all("onUpdate", &[], false);
        assert_eq!(report.scripts_called, 1);
        assert!(manager.scripts()[0].is_closed());
        assert_eq!(
            manager.scripts()[0]
                .get_global("should_not_update")
                .unwrap(),
            ScriptValue::Nil
        );
        assert_eq!(
            manager.scripts()[1].get_global("other_updated").unwrap(),
            ScriptValue::Boolean(true)
        );
    }

    #[test]
    fn malformed_lua_is_reported_without_panicking() {
        let directory = TestDirectory::new();
        let path = directory.write("broken.lua", "function onCreate(\n");

        let error = ScriptInstance::load(path, ScriptRuntimeConfig::default()).unwrap_err();
        assert_eq!(error.phase, ScriptErrorPhase::Initialize);
        assert!(!error.message.is_empty());
    }

    #[test]
    fn script_source_size_is_limited_before_loading() {
        let directory = TestDirectory::new();
        let path = directory.write("large.lua", "counter = 123456789");

        let error = ScriptInstance::load(
            path,
            ScriptRuntimeConfig {
                max_source_bytes: 4,
                ..ScriptRuntimeConfig::default()
            },
        )
        .unwrap_err();

        assert_eq!(error.phase, ScriptErrorPhase::Read);
        assert!(error.message.contains("too large"));
    }
}
