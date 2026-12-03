//! Psych Engine runtime shader API.
//!
//! Scripts initialize shader programs with `initLuaShader`, attach them to
//! sprites with `setSpriteShader` and drive their uniforms at runtime. The Lua
//! side keeps the semantic state (which sprite owns which shader and every
//! uniform value) while `PlayState` compiles the native materials and draws the
//! affected objects. Shader source files live under `shaders/` in the shared
//! assets or the active mod, matching Psych's `Paths.getSharedPath('shaders/')`
//! lookup.
use crate::backend::mod_support;
use crate::backend::script_runtime::ScriptManager;
use macroquad::prelude::{Image, Texture2D, UniformDesc, UniformType};
use mlua::{Lua, Value, Variadic};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const MAX_SHADER_BYTES: usize = 1024 * 1024;
const MAX_SHADER_NAME: usize = 128;
const MAX_UNIFORM_ARRAY: usize = 64;

/// A uniform value as exposed by Psych's `FlxRuntimeShader` getters/setters.
#[derive(Clone, Debug, PartialEq)]
pub enum ShaderUniformValue {
    Bool(bool),
    Int(i64),
    Float(f32),
    BoolArray(Vec<bool>),
    IntArray(Vec<i64>),
    FloatArray(Vec<f32>),
}

impl ShaderUniformValue {
    fn into_lua_value(&self, lua: &Lua) -> mlua::Result<Value> {
        match self {
            Self::Bool(value) => Ok(Value::Boolean(*value)),
            Self::Int(value) => Ok(Value::Integer(*value)),
            Self::Float(value) => Ok(Value::Number(*value as f64)),
            Self::BoolArray(values) => {
                let table = lua.create_table()?;
                for (index, value) in values.iter().enumerate() {
                    table.set(index + 1, *value)?;
                }
                Ok(Value::Table(table))
            }
            Self::IntArray(values) => {
                let table = lua.create_table()?;
                for (index, value) in values.iter().enumerate() {
                    table.set(index + 1, *value)?;
                }
                Ok(Value::Table(table))
            }
            Self::FloatArray(values) => {
                let table = lua.create_table()?;
                for (index, value) in values.iter().enumerate() {
                    table.set(index + 1, *value)?;
                }
                Ok(Value::Table(table))
            }
        }
    }

    fn default_for(getter: ShaderGetter) -> Value {
        match getter {
            ShaderGetter::Bool => Value::Boolean(false),
            ShaderGetter::BoolArray | ShaderGetter::IntArray | ShaderGetter::FloatArray => {
                Value::Nil
            }
            ShaderGetter::Int => Value::Integer(0),
            ShaderGetter::Float => Value::Number(0.0),
        }
    }
}

#[derive(Clone, Debug)]
pub enum LuaShaderCommand {
    Assign {
        tag: String,
        shader: String,
    },
    Remove {
        tag: String,
    },
    SetSampler {
        tag: String,
        uniform: String,
        path: String,
    },
    SetEffectUniform {
        tag: String,
        uniform: String,
        value: f32,
    },
}

#[derive(Clone, Default)]
pub struct LuaShaderApi {
    sources: Arc<Mutex<HashSet<String>>>,
    assignments: Arc<Mutex<HashMap<String, String>>>,
    uniforms: Arc<Mutex<HashMap<(String, String), ShaderUniformValue>>>,
    samplers: Arc<Mutex<HashMap<(String, String), String>>>,
    commands: Arc<Mutex<Vec<LuaShaderCommand>>>,
    shaders_enabled: Arc<AtomicBool>,
    known_objects: Arc<Mutex<HashSet<String>>>,
}

impl LuaShaderApi {
    pub fn set_shaders_enabled(&self, enabled: bool) {
        self.shaders_enabled.store(enabled, Ordering::Relaxed);
    }

    /// Share the live Lua sprite tag set so shader calls can mirror Psych's
    /// "object not found" return values.
    pub fn set_known_objects(&mut self, objects: Arc<Mutex<HashSet<String>>>) {
        self.known_objects = objects;
    }

    /// Drop every shader value owned by an object (used when the sprite is
    /// destroyed or removeSpriteShader runs).
    pub fn clear_object(&self, tag: &str) {
        clear_tag_shader_state(tag, &self.assignments, &self.uniforms, &self.samplers);
    }

    pub fn take_commands(&self) -> Vec<LuaShaderCommand> {
        self.commands
            .lock()
            .map(|mut pending| std::mem::take(&mut *pending))
            .unwrap_or_default()
    }

    pub fn clear(&self) {
        if let Ok(mut sources) = self.sources.lock() {
            sources.clear();
        }
        if let Ok(mut assignments) = self.assignments.lock() {
            assignments.clear();
        }
        if let Ok(mut uniforms) = self.uniforms.lock() {
            uniforms.clear();
        }
        if let Ok(mut samplers) = self.samplers.lock() {
            samplers.clear();
        }
        if let Ok(mut commands) = self.commands.lock() {
            commands.clear();
        }
    }

    pub fn assignment(&self, tag: &str) -> Option<String> {
        self.assignments
            .lock()
            .ok()
            .and_then(|assignments| assignments.get(tag).cloned())
    }

    pub fn uniforms_for(&self, tag: &str) -> Vec<(String, ShaderUniformValue)> {
        self.uniforms
            .lock()
            .map(|uniforms| {
                uniforms
                    .iter()
                    .filter(|((owner, _), _)| owner == tag)
                    .map(|((_, name), value)| (name.clone(), value.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn samplers_for(&self, tag: &str) -> Vec<(String, String)> {
        self.samplers
            .lock()
            .map(|samplers| {
                samplers
                    .iter()
                    .filter(|((owner, _), _)| owner == tag)
                    .map(|((_, name), path)| (name.clone(), path.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn seed_source(&self, name: &str) {
        if let Ok(mut sources) = self.sources.lock() {
            sources.insert(name.to_string());
        }
    }

    #[cfg(test)]
    pub(crate) fn seed_object(&self, tag: &str) {
        if let Ok(mut objects) = self.known_objects.lock() {
            objects.insert(tag.to_string());
        }
    }

    pub fn register_api(&self, manager: &mut ScriptManager) {
        let sources = Arc::clone(&self.sources);
        let assignments = Arc::clone(&self.assignments);
        let uniforms = Arc::clone(&self.uniforms);
        let samplers = Arc::clone(&self.samplers);
        let commands = Arc::clone(&self.commands);
        let shaders_enabled = Arc::clone(&self.shaders_enabled);
        let known_objects = Arc::clone(&self.known_objects);
        manager.register_api(move |lua: &Lua| {
            let init_sources = Arc::clone(&sources);
            let init_enabled = Arc::clone(&shaders_enabled);
            lua.globals().set(
                "initLuaShader",
                lua.create_function(move |_lua, name: Option<String>| {
                    if !init_enabled.load(Ordering::Relaxed) {
                        return Ok(false);
                    }
                    let Some(name) = name.and_then(|name| sanitize_shader_name(&name)) else {
                        return Ok(false);
                    };
                    if init_sources
                        .lock()
                        .map(|sources| sources.contains(&name))
                        .unwrap_or(false)
                    {
                        return Ok(true);
                    }
                    if read_shader_file(&name, "frag").is_none()
                        && read_shader_file(&name, "vert").is_none()
                    {
                        return Ok(false);
                    }
                    if let Ok(mut sources) = init_sources.lock() {
                        sources.insert(name);
                    }
                    Ok(true)
                })?,
            )?;

            let assign_sources = Arc::clone(&sources);
            let assign_enabled = Arc::clone(&shaders_enabled);
            let assign_assignments = Arc::clone(&assignments);
            let assign_uniforms = Arc::clone(&uniforms);
            let assign_samplers = Arc::clone(&samplers);
            let assign_commands = Arc::clone(&commands);
            let assign_objects = Arc::clone(&known_objects);
            lua.globals().set(
                "setSpriteShader",
                lua.create_function(move |_lua, args: (Option<String>, Option<String>)| {
                    if !assign_enabled.load(Ordering::Relaxed) {
                        return Ok(false);
                    }
                    let Some(raw_tag) = args.0 else {
                        return Ok(false);
                    };
                    let Some(tag) = normalize_object_tag(&raw_tag) else {
                        return Ok(false);
                    };
                    let Some(shader) = args.1.as_deref().and_then(sanitize_shader_name) else {
                        return Ok(false);
                    };
                    let known = assign_sources
                        .lock()
                        .map(|sources| sources.contains(&shader))
                        .unwrap_or(false);
                    if !known
                        && read_shader_file(&shader, "frag").is_none()
                        && read_shader_file(&shader, "vert").is_none()
                    {
                        return Ok(false);
                    }
                    if !is_known_shader_target(&assign_objects, &tag) {
                        return Ok(false);
                    }
                    if let Ok(mut sources) = assign_sources.lock() {
                        sources.insert(shader.clone());
                    }
                    clear_tag_shader_state(
                        &tag,
                        &assign_assignments,
                        &assign_uniforms,
                        &assign_samplers,
                    );
                    if let Ok(mut assignments) = assign_assignments.lock() {
                        assignments.insert(tag.clone(), shader.clone());
                    }
                    if let Ok(mut pending) = assign_commands.lock() {
                        pending.push(LuaShaderCommand::Assign { tag, shader });
                    }
                    Ok(true)
                })?,
            )?;

            let remove_assignments = Arc::clone(&assignments);
            let remove_uniforms = Arc::clone(&uniforms);
            let remove_samplers = Arc::clone(&samplers);
            let remove_commands = Arc::clone(&commands);
            let remove_objects = Arc::clone(&known_objects);
            lua.globals().set(
                "removeSpriteShader",
                lua.create_function(move |_lua, tag: Option<String>| {
                    let Some(tag) = tag.as_deref().and_then(normalize_object_tag) else {
                        return Ok(false);
                    };
                    if !is_known_shader_target(&remove_objects, &tag) {
                        return Ok(false);
                    }
                    clear_tag_shader_state(
                        &tag,
                        &remove_assignments,
                        &remove_uniforms,
                        &remove_samplers,
                    );
                    if let Ok(mut pending) = remove_commands.lock() {
                        pending.push(LuaShaderCommand::Remove { tag });
                    }
                    Ok(true)
                })?,
            )?;

            register_uniform_getters(lua, &assignments, &uniforms)?;
            register_uniform_setters(lua, &assignments, &uniforms)?;

            let sampler_assignments = Arc::clone(&assignments);
            let sampler_samplers = Arc::clone(&samplers);
            let sampler_commands = Arc::clone(&commands);
            lua.globals().set(
                "setShaderSampler2D",
                lua.create_function(
                    move |_lua,
                          (object, prop, image): (
                        Option<String>,
                        Option<String>,
                        Option<String>,
                    )| {
                        let Some(tag) = object.as_deref().and_then(normalize_object_tag) else {
                            return Ok(false);
                        };
                        let Some(uniform) = prop.and_then(|prop| sanitize_uniform_name(&prop))
                        else {
                            return Ok(false);
                        };
                        let known = sampler_assignments
                            .lock()
                            .map(|assignments| assignments.contains_key(&tag))
                            .unwrap_or(false);
                        if !known {
                            return Ok(false);
                        }
                        let Some(path) = image.as_deref().and_then(|image| {
                            crate::backend::lua_sprite::sprite_image_path(image).ok()
                        }) else {
                            return Ok(false);
                        };
                        if mod_support::read_asset_bytes(&path).is_err() {
                            return Ok(false);
                        }
                        if let Ok(mut samplers) = sampler_samplers.lock() {
                            samplers.insert((tag.clone(), uniform.clone()), path.clone());
                        }
                        if let Ok(mut pending) = sampler_commands.lock() {
                            pending.push(LuaShaderCommand::SetSampler { tag, uniform, path });
                        }
                        Ok(true)
                    },
                )?,
            )?;

            // Psych's setShaderFloat drives both sprite shaders and the
            // `shaderGameEffect`/`shaderHUDEffect` camera chains. Sprite
            // uniforms stay in the shared state; chain uniforms are forwarded
            // to PlayState's native post-processing chain.
            let float_assignments = Arc::clone(&assignments);
            let float_uniforms = Arc::clone(&uniforms);
            let float_commands = Arc::clone(&commands);
            lua.globals().set(
                "setShaderFloat",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let Some(raw_tag) = string_arg(&args, 0) else {
                        return Ok(false);
                    };
                    let Some(uniform) =
                        string_arg(&args, 1).and_then(|uniform| sanitize_uniform_name(&uniform))
                    else {
                        return Ok(false);
                    };
                    let Some(value) = number_arg(&args, 2) else {
                        return Ok(false);
                    };
                    let Some(tag) = normalize_object_tag(&raw_tag) else {
                        return Ok(false);
                    };
                    let assigned = float_assignments
                        .lock()
                        .map(|assignments| assignments.contains_key(&tag))
                        .unwrap_or(false);
                    if assigned {
                        if let Ok(mut uniforms) = float_uniforms.lock() {
                            uniforms.insert((tag, uniform), ShaderUniformValue::Float(value));
                        }
                        return Ok(true);
                    }
                    if let Ok(mut pending) = float_commands.lock() {
                        pending.push(LuaShaderCommand::SetEffectUniform {
                            tag,
                            uniform,
                            value,
                        });
                    }
                    Ok(true)
                })?,
            )?;
            Ok(())
        });
    }
}

#[derive(Clone, Copy)]
enum ShaderGetter {
    Bool,
    BoolArray,
    Int,
    IntArray,
    Float,
    FloatArray,
}

fn register_uniform_getters(
    lua: &Lua,
    assignments: &Arc<Mutex<HashMap<String, String>>>,
    uniforms: &Arc<Mutex<HashMap<(String, String), ShaderUniformValue>>>,
) -> mlua::Result<()> {
    for (name, getter) in [
        ("getShaderBool", ShaderGetter::Bool),
        ("getShaderBoolArray", ShaderGetter::BoolArray),
        ("getShaderInt", ShaderGetter::Int),
        ("getShaderIntArray", ShaderGetter::IntArray),
        ("getShaderFloat", ShaderGetter::Float),
        ("getShaderFloatArray", ShaderGetter::FloatArray),
    ] {
        let get_assignments = Arc::clone(assignments);
        let get_uniforms = Arc::clone(uniforms);
        lua.globals().set(
            name,
            lua.create_function(
                move |lua, (object, prop): (Option<String>, Option<String>)| {
                    let Some(tag) = object.as_deref().and_then(normalize_object_tag) else {
                        return Ok(Value::Nil);
                    };
                    let Some(uniform) = prop.and_then(|prop| sanitize_uniform_name(&prop)) else {
                        return Ok(Value::Nil);
                    };
                    let known = get_assignments
                        .lock()
                        .map(|assignments| assignments.contains_key(&tag))
                        .unwrap_or(false);
                    if !known {
                        return Ok(Value::Nil);
                    }
                    let stored = get_uniforms.lock().ok().and_then(|uniforms| {
                        uniforms.get(&(tag.clone(), uniform.clone())).cloned()
                    });
                    let compatible = stored.filter(|value| value.matches(getter));
                    match compatible {
                        Some(value) => value.into_lua_value(lua),
                        None => Ok(ShaderUniformValue::default_for(getter)),
                    }
                },
            )?,
        )?;
    }
    Ok(())
}

fn register_uniform_setters(
    lua: &Lua,
    assignments: &Arc<Mutex<HashMap<String, String>>>,
    uniforms: &Arc<Mutex<HashMap<(String, String), ShaderUniformValue>>>,
) -> mlua::Result<()> {
    for (name, setter) in [
        ("setShaderBool", ShaderGetter::Bool),
        ("setShaderBoolArray", ShaderGetter::BoolArray),
        ("setShaderInt", ShaderGetter::Int),
        ("setShaderIntArray", ShaderGetter::IntArray),
        ("setShaderFloatArray", ShaderGetter::FloatArray),
    ] {
        let set_assignments = Arc::clone(assignments);
        let set_uniforms = Arc::clone(uniforms);
        lua.globals().set(
            name,
            lua.create_function(move |_lua, args: Variadic<Value>| {
                let Some(tag) = string_arg(&args, 0)
                    .as_deref()
                    .and_then(normalize_object_tag)
                else {
                    return Ok(false);
                };
                let Some(uniform) =
                    string_arg(&args, 1).and_then(|uniform| sanitize_uniform_name(&uniform))
                else {
                    return Ok(false);
                };
                let known = set_assignments
                    .lock()
                    .map(|assignments| assignments.contains_key(&tag))
                    .unwrap_or(false);
                if !known {
                    return Ok(false);
                }
                let Some(value) = shader_value_from_args(setter, args.get(2)) else {
                    return Ok(false);
                };
                if let Ok(mut uniforms) = set_uniforms.lock() {
                    uniforms.insert((tag, uniform), value);
                }
                Ok(true)
            })?,
        )?;
    }
    Ok(())
}

impl ShaderUniformValue {
    fn matches(&self, getter: ShaderGetter) -> bool {
        matches!(
            (self, getter),
            (Self::Bool(_), ShaderGetter::Bool)
                | (Self::BoolArray(_), ShaderGetter::BoolArray)
                | (Self::Int(_), ShaderGetter::Int)
                | (Self::IntArray(_), ShaderGetter::IntArray)
                | (Self::Float(_), ShaderGetter::Float)
                | (Self::FloatArray(_), ShaderGetter::FloatArray)
        )
    }
}

fn shader_value_from_args(
    getter: ShaderGetter,
    value: Option<&Value>,
) -> Option<ShaderUniformValue> {
    match (getter, value?) {
        (ShaderGetter::Bool, Value::Boolean(value)) => Some(ShaderUniformValue::Bool(*value)),
        (ShaderGetter::Bool, Value::Integer(value)) => Some(ShaderUniformValue::Bool(*value != 0)),
        (ShaderGetter::Bool, Value::Number(value)) => Some(ShaderUniformValue::Bool(*value != 0.0)),
        (ShaderGetter::Int, Value::Integer(value)) => Some(ShaderUniformValue::Int(*value)),
        (ShaderGetter::Int, Value::Number(value)) if value.is_finite() => {
            Some(ShaderUniformValue::Int(*value as i64))
        }
        (ShaderGetter::Float, Value::Integer(value)) => {
            Some(ShaderUniformValue::Float(*value as f32))
        }
        (ShaderGetter::Float, Value::Number(value)) if value.is_finite() => {
            Some(ShaderUniformValue::Float(*value as f32))
        }
        (ShaderGetter::BoolArray, Value::Table(table)) => Some(ShaderUniformValue::BoolArray(
            table
                .clone()
                .sequence_values::<Value>()
                .take(MAX_UNIFORM_ARRAY)
                .filter_map(Result::ok)
                .map(|value| match value {
                    Value::Boolean(value) => value,
                    Value::Integer(value) => value != 0,
                    Value::Number(value) => value != 0.0,
                    _ => false,
                })
                .collect(),
        )),
        (ShaderGetter::IntArray, Value::Table(table)) => Some(ShaderUniformValue::IntArray(
            table
                .clone()
                .sequence_values::<Value>()
                .take(MAX_UNIFORM_ARRAY)
                .filter_map(Result::ok)
                .filter_map(|value| match value {
                    Value::Integer(value) => Some(value),
                    Value::Number(value) if value.is_finite() => Some(value as i64),
                    _ => None,
                })
                .collect(),
        )),
        (ShaderGetter::FloatArray, Value::Table(table)) => Some(ShaderUniformValue::FloatArray(
            table
                .clone()
                .sequence_values::<Value>()
                .take(MAX_UNIFORM_ARRAY)
                .filter_map(Result::ok)
                .filter_map(|value| match value {
                    Value::Integer(value) => Some(value as f32),
                    Value::Number(value) if value.is_finite() => Some(value as f32),
                    _ => None,
                })
                .collect(),
        )),
        _ => None,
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

fn sanitize_shader_name(name: &str) -> Option<String> {
    let name = name.trim().replace('\\', "/");
    if name.is_empty()
        || name.len() > MAX_SHADER_NAME
        || name.starts_with('/')
        || name.contains(':')
        || name
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '/' | '.'))
    {
        return None;
    }
    Some(name)
}

fn normalize_object_tag(object: &str) -> Option<String> {
    // Psych resolves `obj.property` paths through LuaUtils. Runtime shaders
    // are only supported for whole sprites, so nested property paths cannot
    // target a shader and must fail instead of silently hitting another tag.
    let tag = object.trim();
    if tag.is_empty() || tag.contains('.') {
        return None;
    }
    Some(tag.to_string())
}

/// Objects that `PlayState` draws with a runtime shader even though they are
/// not Lua sprites: the three characters and the health icons.
fn is_shader_target_alias(tag: &str) -> bool {
    matches!(
        tag,
        "boyfriend"
            | "bf"
            | "dad"
            | "opponent"
            | "gf"
            | "girlfriend"
            | "iconP1"
            | "iconP2"
            | "iconP3"
            | "iconP4"
    )
}

fn is_known_shader_target(known_objects: &Arc<Mutex<HashSet<String>>>, tag: &str) -> bool {
    if is_shader_target_alias(tag) {
        return true;
    }
    known_objects
        .lock()
        .map(|objects| objects.contains(tag))
        .unwrap_or(false)
}

fn clear_tag_shader_state(
    tag: &str,
    assignments: &Arc<Mutex<HashMap<String, String>>>,
    uniforms: &Arc<Mutex<HashMap<(String, String), ShaderUniformValue>>>,
    samplers: &Arc<Mutex<HashMap<(String, String), String>>>,
) {
    if let Ok(mut assignments) = assignments.lock() {
        assignments.remove(tag);
    }
    if let Ok(mut uniforms) = uniforms.lock() {
        uniforms.retain(|(owner, _), _| owner != tag);
    }
    if let Ok(mut samplers) = samplers.lock() {
        samplers.retain(|(owner, _), _| owner != tag);
    }
}

fn sanitize_uniform_name(name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty()
        || name.len() > MAX_SHADER_NAME
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '[' | ']' | '.'))
    {
        return None;
    }
    Some(name.to_string())
}

fn read_shader_file(name: &str, extension: &str) -> Option<String> {
    // Psych looks in mods/<mod>/shaders first and then assets/shared/shaders.
    // `read_asset_bytes` resolves the mod folders for the first path, while
    // the shared path covers the base game's shared assets.
    let candidates = [
        format!("assets/shaders/{name}.{extension}"),
        format!("assets/shared/shaders/{name}.{extension}"),
    ];
    for path in candidates {
        let Ok(bytes) = mod_support::read_asset_bytes(path) else {
            continue;
        };
        if bytes.is_empty() || bytes.len() > MAX_SHADER_BYTES {
            return None;
        }
        if let Ok(source) = String::from_utf8(bytes) {
            return Some(source);
        }
    }
    None
}

pub fn read_fragment_source(name: &str) -> Option<String> {
    read_shader_file(name, "frag")
}

pub fn load_shader_texture(path: &str) -> Result<Texture2D, String> {
    let bytes = mod_support::read_asset_bytes(path)
        .map_err(|error| format!("No se pudo leer la textura del shader {path}: {error}"))?;
    if bytes.len() > 16 * 1024 * 1024 {
        return Err(format!("La textura del shader supera 16 MiB: {path}"));
    }
    let image = Image::from_file_with_format(&bytes, None)
        .map_err(|error| format!("No se pudo decodificar la textura del shader {path}: {error}"))?;
    let texture = Texture2D::from_image(&image);
    texture.set_filter(macroquad::texture::FilterMode::Linear);
    Ok(texture)
}

/// Parsed uniform layout for a translated shader source.
#[derive(Debug, Default)]
pub struct ShaderUniformLayout {
    pub uniforms: Vec<(String, UniformType, usize)>,
    pub textures: Vec<String>,
}

/// Reads `uniform type name;` declarations so Macroquad can address them.
/// Samplers are exposed as material textures instead of uniform descriptors.
pub fn parse_uniform_layout(source: &str) -> ShaderUniformLayout {
    let mut layout = ShaderUniformLayout::default();
    let mut seen = HashSet::new();
    for line in source.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("uniform ") else {
            continue;
        };
        let declaration = rest.trim().trim_end_matches(';').trim();
        let mut tokens = declaration.split_whitespace();
        let mut kind = tokens.next().unwrap_or_default();
        while matches!(kind, "lowp" | "mediump" | "highp") {
            kind = tokens.next().unwrap_or_default();
        }
        let Some(raw_name) = tokens.next() else {
            continue;
        };
        let (name, array_count) = parse_uniform_name(raw_name);
        if name.is_empty() || !seen.insert(name.clone()) {
            continue;
        }
        if kind == "sampler2D" {
            if name != "Texture" {
                layout.textures.push(name);
            }
            continue;
        }
        let base = match kind {
            "float" => UniformType::Float1,
            "vec2" => UniformType::Float2,
            "vec3" => UniformType::Float3,
            "vec4" => UniformType::Float4,
            "int" | "bool" => UniformType::Int1,
            "ivec2" | "bvec2" => UniformType::Int2,
            "ivec3" | "bvec3" => UniformType::Int3,
            "ivec4" | "bvec4" => UniformType::Int4,
            "mat4" => UniformType::Mat4,
            _ => continue,
        };
        layout.uniforms.push((name, base, array_count));
    }
    layout
}

fn parse_uniform_name(raw: &str) -> (String, usize) {
    if let Some((name, rest)) = raw.split_once('[') {
        let count = rest
            .trim_end_matches(']')
            .trim()
            .parse::<usize>()
            .unwrap_or(1)
            .clamp(1, MAX_UNIFORM_ARRAY);
        return (name.trim().to_string(), count);
    }
    (raw.trim().to_string(), 1)
}

pub fn uniform_descriptors(layout: &ShaderUniformLayout) -> Vec<UniformDesc> {
    layout
        .uniforms
        .iter()
        .map(|(name, kind, count)| {
            let desc = UniformDesc::new(name, *kind);
            if *count > 1 { desc.array(*count) } else { desc }
        })
        .collect()
}

pub fn sampler_layout(layout: &ShaderUniformLayout) -> &[String] {
    &layout.textures
}

/// Writes a Lua-sourced uniform onto a Macroquad material.
pub fn apply_uniform(
    material: &macroquad::material::Material,
    name: &str,
    value: &ShaderUniformValue,
) {
    match value {
        ShaderUniformValue::Bool(value) => material.set_uniform(name, i32::from(*value)),
        ShaderUniformValue::Int(value) => material.set_uniform(name, *value as i32),
        ShaderUniformValue::Float(value) => material.set_uniform(name, *value),
        ShaderUniformValue::BoolArray(values) => {
            let values = values
                .iter()
                .map(|value| i32::from(*value))
                .collect::<Vec<_>>();
            material.set_uniform_array(name, &values);
        }
        ShaderUniformValue::IntArray(values) => {
            let values = values.iter().map(|value| *value as i32).collect::<Vec<_>>();
            material.set_uniform_array(name, &values);
        }
        ShaderUniformValue::FloatArray(values) => material.set_uniform_array(name, values),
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
                "rust-engine-lua-shaders-{}-{id}",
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

    #[test]
    fn shader_names_reject_path_traversal() {
        assert_eq!(sanitize_shader_name("vcr").as_deref(), Some("vcr"));
        assert_eq!(
            sanitize_shader_name("effects/chroma").as_deref(),
            Some("effects/chroma")
        );
        assert!(sanitize_shader_name("../secret").is_none());
        assert!(sanitize_shader_name("C:/secret").is_none());
        assert!(sanitize_shader_name("").is_none());
    }

    #[test]
    fn object_tags_reject_nested_property_paths() {
        assert_eq!(normalize_object_tag(" bg ").as_deref(), Some("bg"));
        assert!(normalize_object_tag("boyfriend.animation").is_none());
        assert!(normalize_object_tag("   ").is_none());
    }

    #[test]
    fn uniform_layout_reads_float_arrays_and_samplers() {
        let layout = parse_uniform_layout(
            r#"
            uniform float iTime;
            uniform vec2 iResolution;
            uniform vec3 lightColor;
            uniform float weights[4];
            uniform bool enabled;
            uniform sampler2D Texture;
            uniform lowp sampler2D noiseTex;
            uniform mat3 unsupported;
            "#,
        );
        for (name, expected_kind, expected_count) in [
            ("iTime", "Float1", 1),
            ("iResolution", "Float2", 1),
            ("lightColor", "Float3", 1),
            ("weights", "Float1", 4),
            ("enabled", "Int1", 1),
        ] {
            assert_eq!(
                layout
                    .uniforms
                    .iter()
                    .find(|(uniform, _, _)| uniform == name)
                    .map(|(_, kind, count)| (format!("{kind:?}"), *count)),
                Some((expected_kind.to_string(), expected_count)),
                "uniform {name}"
            );
        }
        assert_eq!(layout.textures, vec!["noiseTex".to_string()]);
        assert!(
            !layout
                .uniforms
                .iter()
                .any(|(name, _, _)| name == "unsupported")
        );
    }

    #[test]
    fn lua_shader_api_tracks_assignments_uniforms_and_arrays() {
        let directory = TestDirectory::new();
        let script = directory.write(
            "shader.lua",
            r#"
function run()
  assert(initLuaShader('demo'))
  assert(setSpriteShader('bg', 'demo'))
  assert(setShaderFloat('bg', 'amount', 0.25))
  assert(setShaderFloatArray('bg', 'color', {1, 0.5, 0.25}))
  assert(setShaderInt('bg', 'steps', 4))
  assert(setShaderBool('bg', 'enabled', true))
  local first = getShaderFloat('bg', 'amount')
  local color = getShaderFloatArray('bg', 'color')
  local steps = getShaderInt('bg', 'steps')
  local enabled = getShaderBool('bg', 'enabled')
  assert(getShaderBoolArray('bg', 'missing') == nil)
  assert(removeSpriteShader('bg'))
  assert(getShaderFloat('bg', 'amount') == nil)
  return first .. '|' .. color[2] .. '|' .. steps .. '|' .. tostring(enabled)
end
"#,
        );
        let mut manager = ScriptManager::default();
        let api = LuaShaderApi::default();
        api.set_shaders_enabled(true);
        api.seed_source("demo");
        api.seed_object("bg");
        api.register_api(&mut manager);
        assert!(manager.load_script(&script).expect("load script"));
        let report = manager.call_all("run", &[], false);
        assert_eq!(
            report.return_value,
            crate::backend::script_runtime::ScriptValue::String("0.25|0.5|4|true".into())
        );
        let commands = api.take_commands();
        assert!(matches!(
            commands.as_slice(),
            [LuaShaderCommand::Assign { tag, shader }, LuaShaderCommand::Remove { .. }]
                if tag == "bg" && shader == "demo"
        ));
    }

    #[test]
    fn shader_api_rejects_missing_objects_like_psych() {
        let directory = TestDirectory::new();
        let script = directory.write(
            "missing.lua",
            r#"
function run()
  assert(initLuaShader('demo'))
  assert(not setSpriteShader('missing', 'demo'))
  assert(not removeSpriteShader('missing'))
  assert(setSpriteShader('boyfriend', 'demo'))
  assert(setShaderFloat('boyfriend', 'amount', 0.5))
  assert(removeSpriteShader('boyfriend'))
  return true
end
"#,
        );
        let mut manager = ScriptManager::default();
        let api = LuaShaderApi::default();
        api.set_shaders_enabled(true);
        api.seed_source("demo");
        api.register_api(&mut manager);
        assert!(manager.load_script(&script).expect("load script"));
        let report = manager.call_all("run", &[], false);
        assert_eq!(
            report.return_value,
            crate::backend::script_runtime::ScriptValue::Boolean(true)
        );
        let commands = api.take_commands();
        assert!(matches!(
            commands.as_slice(),
            [LuaShaderCommand::Assign { tag, shader }, LuaShaderCommand::Remove { .. }]
                if tag == "boyfriend" && shader == "demo"
        ));
    }

    #[test]
    fn shader_api_is_disabled_with_client_pref() {
        let directory = TestDirectory::new();
        let script = directory.write(
            "disabled.lua",
            r#"
function run()
  assert(not initLuaShader('demo'))
  assert(not setSpriteShader('bg', 'demo'))
end
"#,
        );
        let mut manager = ScriptManager::default();
        let api = LuaShaderApi::default();
        api.seed_source("demo");
        api.register_api(&mut manager);
        assert!(manager.load_script(&script).expect("load script"));
        manager.call_all("run", &[], false);
    }
}
