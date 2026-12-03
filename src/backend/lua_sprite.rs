//! Psych-style Lua sprite API and renderer.
//!
//! Lua callbacks enqueue commands. PlayState drains them after callback
//! dispatch, loads assets through mod resolution, and owns all GPU textures.

use crate::backend::lua_property_bridge::LuaPropertyBridge;
use crate::backend::mod_support;
use crate::backend::script_runtime::{ScriptManager, ScriptValue};
use crate::objects::NoteAtlas;
use crate::objects::flx_animate::FlxAnimateAtlas;
use crate::objects::note_atlas::AtlasFrame;
use image::io::Reader as ImageReader;
use macroquad::prelude::*;
use mlua::{Lua, Value, Variadic};
use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug)]
pub enum LuaSpriteCommand {
    Make {
        tag: String,
        image: Option<String>,
        x: f32,
        y: f32,
        animated: bool,
    },
    MakeFlxAnimate {
        tag: String,
        x: f32,
        y: f32,
    },
    LoadAnimateAtlas {
        tag: String,
        folder: String,
    },
    AddAnimationBySymbol {
        tag: String,
        name: String,
        symbol: String,
        framerate: f32,
        looped: bool,
        mat_x: f32,
        mat_y: f32,
    },
    AddAnimationBySymbolIndices {
        tag: String,
        name: String,
        symbol: String,
        indices: Vec<usize>,
        framerate: f32,
        looped: bool,
        mat_x: f32,
        mat_y: f32,
    },
    LoadGraphic {
        tag: String,
        image: Option<String>,
        animated: bool,
        grid_x: u16,
        grid_y: u16,
    },
    LoadFrames {
        tag: String,
        image: String,
        sprite_type: String,
    },
    LoadMultipleFrames {
        tag: String,
        images: Vec<String>,
    },
    Add {
        tag: String,
        in_front: bool,
    },
    Remove {
        tag: String,
        destroy: bool,
    },
    AddAnimation {
        tag: String,
        name: String,
        prefix: String,
        framerate: f32,
        looped: bool,
    },
    AddAnimationIndices {
        tag: String,
        name: String,
        prefix: String,
        indices: Vec<usize>,
        framerate: f32,
        looped: bool,
    },
    AddAnimationFrames {
        tag: String,
        name: String,
        frames: Vec<usize>,
        framerate: f32,
        looped: bool,
    },
    PlayAnimation {
        tag: String,
        name: String,
        force: bool,
        reverse: bool,
        start_frame: usize,
    },
    SetCamera {
        tag: String,
        camera: String,
    },
    Scale {
        tag: String,
        x: f32,
        y: f32,
    },
    MakeGraphic {
        tag: String,
        width: u16,
        height: u16,
        color: String,
    },
    SetOrder {
        tag: String,
        position: usize,
    },
    SetBlendMode {
        tag: String,
        mode: String,
    },
    SetScrollFactor {
        tag: String,
        x: f32,
        y: f32,
    },
    SetGraphicSize {
        tag: String,
        width: f32,
        height: f32,
        update_hitbox: bool,
    },
    ScreenCenter {
        tag: String,
        axes: String,
    },
}

#[derive(Clone, Default)]
pub struct LuaSpriteApi {
    commands: Arc<Mutex<Vec<LuaSpriteCommand>>>,
    objects: Arc<Mutex<HashSet<String>>>,
    display_order: Arc<Mutex<Vec<String>>>,
}

impl LuaSpriteApi {
    /// Shared set of live sprite tags, used by Psych shader functions to
    /// validate `setSpriteShader`/`removeSpriteShader` targets synchronously.
    pub fn objects_handle(&self) -> Arc<Mutex<HashSet<String>>> {
        Arc::clone(&self.objects)
    }

    pub fn register_api(&self, manager: &mut ScriptManager) {
        self.register_api_inner(manager, None);
    }

    pub fn register_api_with_property_bridge(
        &self,
        manager: &mut ScriptManager,
        property_bridge: LuaPropertyBridge,
    ) {
        self.register_api_inner(manager, Some(property_bridge));
    }

    fn register_api_inner(
        &self,
        manager: &mut ScriptManager,
        property_bridge: Option<LuaPropertyBridge>,
    ) {
        let shared = Arc::clone(&self.commands);
        let shared_objects = Arc::clone(&self.objects);
        let shared_order = Arc::clone(&self.display_order);
        manager.register_api(move |lua: &Lua| {
            let property_bridge = property_bridge.clone();
            let commands = Arc::clone(&shared);
            let objects = Arc::clone(&shared_objects);
            let order = Arc::clone(&shared_order);
            let sprite_properties = property_bridge.clone();
            lua.globals().set(
                "makeLuaSprite",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let tag = string_arg(&args, 0).unwrap_or_default();
                    let image = string_arg(&args, 1).filter(|value| !value.trim().is_empty());
                    let x = number_arg(&args, 2).unwrap_or(0.0);
                    let y = number_arg(&args, 3).unwrap_or(0.0);
                    if !tag.trim().is_empty() {
                        let tag = sanitize_tag(&tag);
                        if let Some(properties) = sprite_properties.as_ref() {
                            let (width, height) = sprite_image_dimensions(image.as_deref());
                            properties.seed_lua_sprite(&tag, x, y, width, height);
                            let source = image
                                .as_deref()
                                .and_then(|value| sprite_image_path(value).ok());
                            properties.set_lua_sprite_image(&tag, source.as_deref());
                        }
                        if let Ok(mut objects) = objects.lock() {
                            objects.insert(tag.clone());
                        }
                        if let Ok(mut order) = order.lock() {
                            order.retain(|item| item != &tag);
                        }
                        push_command(
                            &commands,
                            LuaSpriteCommand::Make {
                                tag,
                                image,
                                x,
                                y,
                                animated: false,
                            },
                        );
                    }
                    Ok(())
                })?,
            )?;

            let commands = Arc::clone(&shared);
            let objects = Arc::clone(&shared_objects);
            let order = Arc::clone(&shared_order);
            let sprite_properties = property_bridge.clone();
            lua.globals().set(
                "makeAnimatedLuaSprite",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let tag = string_arg(&args, 0).unwrap_or_default();
                    let image = string_arg(&args, 1).filter(|value| !value.trim().is_empty());
                    let x = number_arg(&args, 2).unwrap_or(0.0);
                    let y = number_arg(&args, 3).unwrap_or(0.0);
                    if !tag.trim().is_empty() {
                        let tag = sanitize_tag(&tag);
                        if let Some(properties) = sprite_properties.as_ref() {
                            let (width, height) = sprite_image_dimensions(image.as_deref());
                            properties.seed_lua_sprite(&tag, x, y, width, height);
                            let source = image
                                .as_deref()
                                .and_then(|value| sprite_image_path(value).ok());
                            properties.set_lua_sprite_image(&tag, source.as_deref());
                        }
                        if let Ok(mut objects) = objects.lock() {
                            objects.insert(tag.clone());
                        }
                        if let Ok(mut order) = order.lock() {
                            order.retain(|item| item != &tag);
                        }
                        push_command(
                            &commands,
                            LuaSpriteCommand::Make {
                                tag,
                                image,
                                x,
                                y,
                                animated: true,
                            },
                        );
                    }
                    Ok(())
                })?,
            )?;

            let commands = Arc::clone(&shared);
            let objects = Arc::clone(&shared_objects);
            let order = Arc::clone(&shared_order);
            let sprite_properties = property_bridge.clone();
            lua.globals().set(
                "makeFlxAnimateSprite",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let tag = string_arg(&args, 0).unwrap_or_default();
                    let x = number_arg(&args, 1).unwrap_or(0.0);
                    let y = number_arg(&args, 2).unwrap_or(0.0);
                    let load_folder = string_arg(&args, 3).filter(|value| !value.trim().is_empty());
                    if tag.trim().is_empty() {
                        return Ok(());
                    }
                    let tag = sanitize_tag(&tag);
                    if let Some(properties) = sprite_properties.as_ref() {
                        properties.seed_lua_sprite(&tag, x, y, 1.0, 1.0);
                    }
                    if let Ok(mut objects) = objects.lock() {
                        objects.insert(tag.clone());
                    }
                    if let Ok(mut order) = order.lock() {
                        order.retain(|item| item != &tag);
                    }
                    push_command(
                        &commands,
                        LuaSpriteCommand::MakeFlxAnimate {
                            tag: tag.clone(),
                            x,
                            y,
                        },
                    );
                    if let Some(folder) = load_folder {
                        push_command(
                            &commands,
                            LuaSpriteCommand::LoadAnimateAtlas { tag, folder },
                        );
                    }
                    Ok(())
                })?,
            )?;

            let commands = Arc::clone(&shared);
            let objects = Arc::clone(&shared_objects);
            lua.globals().set(
                "loadAnimateAtlas",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let Some(tag) = string_arg(&args, 0) else {
                        return Ok(());
                    };
                    let tag = sanitize_tag(&tag);
                    let Some(folder) =
                        string_arg(&args, 1).filter(|value| !value.trim().is_empty())
                    else {
                        return Ok(());
                    };
                    let exists = objects
                        .lock()
                        .map(|items| items.contains(&tag))
                        .unwrap_or(false);
                    if exists {
                        push_command(
                            &commands,
                            LuaSpriteCommand::LoadAnimateAtlas { tag, folder },
                        );
                    }
                    Ok(())
                })?,
            )?;

            let commands = Arc::clone(&shared);
            let objects = Arc::clone(&shared_objects);
            lua.globals().set(
                "addAnimationBySymbol",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let (Some(tag), Some(name), Some(symbol)) = (
                        string_arg(&args, 0),
                        string_arg(&args, 1),
                        string_arg(&args, 2),
                    ) else {
                        return Ok(false);
                    };
                    let tag = sanitize_tag(&tag);
                    let exists = objects
                        .lock()
                        .map(|items| items.contains(&tag))
                        .unwrap_or(false);
                    if !exists {
                        return Ok(false);
                    }
                    push_command(
                        &commands,
                        LuaSpriteCommand::AddAnimationBySymbol {
                            tag,
                            name,
                            symbol,
                            framerate: number_arg(&args, 3).unwrap_or(24.0),
                            looped: boolean_arg(&args, 4).unwrap_or(false),
                            mat_x: number_arg(&args, 5).unwrap_or(0.0),
                            mat_y: number_arg(&args, 6).unwrap_or(0.0),
                        },
                    );
                    Ok(true)
                })?,
            )?;

            let commands = Arc::clone(&shared);
            let objects = Arc::clone(&shared_objects);
            lua.globals().set(
                "addAnimationBySymbolIndices",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let (Some(tag), Some(name), Some(symbol)) = (
                        string_arg(&args, 0),
                        string_arg(&args, 1),
                        string_arg(&args, 2),
                    ) else {
                        return Ok(false);
                    };
                    let tag = sanitize_tag(&tag);
                    let exists = objects
                        .lock()
                        .map(|items| items.contains(&tag))
                        .unwrap_or(false);
                    if !exists {
                        return Ok(false);
                    }
                    let mut indices = indices_arg(args.get(3));
                    if indices.is_empty() {
                        indices.push(0);
                    }
                    push_command(
                        &commands,
                        LuaSpriteCommand::AddAnimationBySymbolIndices {
                            tag,
                            name,
                            symbol,
                            indices,
                            framerate: number_arg(&args, 4).unwrap_or(24.0),
                            looped: boolean_arg(&args, 5).unwrap_or(false),
                            mat_x: number_arg(&args, 6).unwrap_or(0.0),
                            mat_y: number_arg(&args, 7).unwrap_or(0.0),
                        },
                    );
                    Ok(true)
                })?,
            )?;

            let commands = Arc::clone(&shared);
            let objects = Arc::clone(&shared_objects);
            let sprite_properties = property_bridge.clone();
            lua.globals().set(
                "loadGraphic",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let Some(tag) = string_arg(&args, 0) else {
                        return Ok(false);
                    };
                    let tag = sanitize_tag(&tag);
                    let exists = objects
                        .lock()
                        .map(|items| items.contains(&tag))
                        .unwrap_or(false);
                    if !exists {
                        return Ok(false);
                    }
                    let image = string_arg(&args, 1).filter(|value| !value.trim().is_empty());
                    // Psych's third argument is gridX, not an animation flag.
                    // Booleans are still accepted for older scripts that used
                    // this engine's previous signature.
                    let legacy_animated = boolean_arg(&args, 2).unwrap_or(false);
                    let grid_x = number_arg(&args, 2)
                        .unwrap_or(0.0)
                        .max(0.0)
                        .min(u16::MAX as f32) as u16;
                    let grid_y = number_arg(&args, 3)
                        .unwrap_or(0.0)
                        .max(0.0)
                        .min(u16::MAX as f32) as u16;
                    let animated = legacy_animated || grid_x > 0 || grid_y > 0;
                    if let Some(properties) = sprite_properties.as_ref() {
                        let (width, height) = sprite_image_dimensions(image.as_deref());
                        properties.set_lua_sprite_dimensions(&tag, width, height);
                        let source = image
                            .as_deref()
                            .and_then(|value| sprite_image_path(value).ok());
                        properties.set_lua_sprite_image(&tag, source.as_deref());
                    }
                    push_command(
                        &commands,
                        LuaSpriteCommand::LoadGraphic {
                            tag,
                            image,
                            animated,
                            grid_x,
                            grid_y,
                        },
                    );
                    Ok(true)
                })?,
            )?;

            let commands = Arc::clone(&shared);
            let objects = Arc::clone(&shared_objects);
            let sprite_properties = property_bridge.clone();
            lua.globals().set(
                "loadFrames",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let Some(tag) = string_arg(&args, 0) else {
                        return Ok(false);
                    };
                    let tag = sanitize_tag(&tag);
                    let exists = objects
                        .lock()
                        .map(|items| items.contains(&tag))
                        .unwrap_or(false);
                    let Some(image) = string_arg(&args, 1).filter(|value| !value.trim().is_empty())
                    else {
                        return Ok(false);
                    };
                    if !exists {
                        return Ok(false);
                    }
                    let sprite_type = string_arg(&args, 2)
                        .filter(|value| !value.trim().is_empty())
                        .unwrap_or_else(|| "auto".to_string());
                    if let Some(properties) = sprite_properties.as_ref() {
                        let (width, height) = sprite_image_dimensions(Some(&image));
                        properties.set_lua_sprite_dimensions(&tag, width, height);
                        let source = sprite_image_path(&image).ok();
                        properties.set_lua_sprite_image(&tag, source.as_deref());
                    }
                    push_command(
                        &commands,
                        LuaSpriteCommand::LoadFrames {
                            tag,
                            image,
                            sprite_type,
                        },
                    );
                    Ok(true)
                })?,
            )?;

            let commands = Arc::clone(&shared);
            let objects = Arc::clone(&shared_objects);
            let sprite_properties = property_bridge.clone();
            lua.globals().set(
                "loadMultipleFrames",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let Some(tag) = string_arg(&args, 0) else {
                        return Ok(false);
                    };
                    let tag = sanitize_tag(&tag);
                    let exists = objects
                        .lock()
                        .map(|items| items.contains(&tag))
                        .unwrap_or(false);
                    let images = string_list_arg(args.get(1));
                    if !exists || images.is_empty() {
                        return Ok(false);
                    }
                    if let Some(properties) = sprite_properties.as_ref() {
                        let (width, height) =
                            sprite_image_dimensions(images.first().map(String::as_str));
                        properties.set_lua_sprite_dimensions(&tag, width, height);
                        let source = images
                            .first()
                            .and_then(|image| sprite_image_path(image).ok());
                        properties.set_lua_sprite_image(&tag, source.as_deref());
                    }
                    push_command(
                        &commands,
                        LuaSpriteCommand::LoadMultipleFrames { tag, images },
                    );
                    Ok(true)
                })?,
            )?;

            let commands = Arc::clone(&shared);
            let objects = Arc::clone(&shared_objects);
            let order = Arc::clone(&shared_order);
            lua.globals().set(
                "addLuaSprite",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    if let Some(tag) = string_arg(&args, 0) {
                        let tag = sanitize_tag(&tag);
                        let exists = objects
                            .lock()
                            .map(|items| items.contains(&tag))
                            .unwrap_or(false);
                        if exists {
                            if let Ok(mut order) = order.lock() {
                                if !order.contains(&tag) {
                                    order.push(tag.clone());
                                }
                            }
                            push_command(
                                &commands,
                                LuaSpriteCommand::Add {
                                    tag,
                                    in_front: boolean_arg(&args, 1).unwrap_or(false),
                                },
                            );
                        }
                    }
                    Ok(())
                })?,
            )?;

            let commands = Arc::clone(&shared);
            let objects = Arc::clone(&shared_objects);
            let order = Arc::clone(&shared_order);
            let sprite_properties = property_bridge.clone();
            lua.globals().set(
                "removeLuaSprite",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    if let Some(tag) = string_arg(&args, 0) {
                        let tag = sanitize_tag(&tag);
                        let destroy = boolean_arg(&args, 1).unwrap_or(true);
                        push_command(
                            &commands,
                            LuaSpriteCommand::Remove {
                                tag: tag.clone(),
                                destroy,
                            },
                        );
                        if let Ok(mut order) = order.lock() {
                            order.retain(|item| item != &tag);
                        }
                        if destroy && let Ok(mut objects) = objects.lock() {
                            objects.remove(&tag);
                        }
                        if destroy && let Some(properties) = sprite_properties.as_ref() {
                            properties.remove_lua_sprite(&tag);
                        }
                    }
                    Ok(())
                })?,
            )?;

            let objects = Arc::clone(&shared_objects);
            lua.globals().set(
                "luaSpriteExists",
                lua.create_function(move |_lua, tag: String| {
                    Ok(objects
                        .lock()
                        .map(|objects| objects.contains(&sanitize_tag(&tag)))
                        .unwrap_or(false))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            let add_animation = lua.create_function(move |_lua, args: Variadic<Value>| {
                let (Some(tag), Some(name), Some(prefix)) = (
                    string_arg(&args, 0),
                    string_arg(&args, 1),
                    string_arg(&args, 2),
                ) else {
                    return Ok(false);
                };
                push_command(
                    &commands,
                    LuaSpriteCommand::AddAnimation {
                        tag: sanitize_tag(&tag),
                        name,
                        prefix,
                        framerate: number_arg(&args, 3).unwrap_or(24.0).max(0.1),
                        looped: boolean_arg(&args, 4).unwrap_or(true),
                    },
                );
                Ok(true)
            })?;
            lua.globals()
                .set("addAnimationByPrefix", add_animation.clone())?;
            lua.globals()
                .set("luaSpriteAddAnimationByPrefix", add_animation)?;

            let commands = Arc::clone(&shared);
            let add_indices = lua.create_function(move |_lua, args: Variadic<Value>| {
                let (Some(tag), Some(name), Some(prefix)) = (
                    string_arg(&args, 0),
                    string_arg(&args, 1),
                    string_arg(&args, 2),
                ) else {
                    return Ok(false);
                };
                let indices = indices_arg(args.get(3));
                if indices.is_empty() {
                    return Ok(false);
                }
                push_command(
                    &commands,
                    LuaSpriteCommand::AddAnimationIndices {
                        tag: sanitize_tag(&tag),
                        name,
                        prefix,
                        indices,
                        framerate: number_arg(&args, 4).unwrap_or(24.0).max(0.1),
                        looped: boolean_arg(&args, 5).unwrap_or(false),
                    },
                );
                Ok(true)
            })?;
            lua.globals()
                .set("addAnimationByIndices", add_indices.clone())?;

            // Deprecated alias keeps its own signature: the framerate is the
            // fifth argument and the animation never loops.
            let commands = Arc::clone(&shared);
            lua.globals().set(
                "luaSpriteAddAnimationByIndices",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let (Some(tag), Some(name), Some(prefix)) = (
                        string_arg(&args, 0),
                        string_arg(&args, 1),
                        string_arg(&args, 2),
                    ) else {
                        return Ok(false);
                    };
                    let indices = indices_arg(args.get(3));
                    if indices.is_empty() {
                        return Ok(false);
                    }
                    push_command(
                        &commands,
                        LuaSpriteCommand::AddAnimationIndices {
                            tag: sanitize_tag(&tag),
                            name,
                            prefix,
                            indices,
                            framerate: number_arg(&args, 4).unwrap_or(24.0).max(0.1),
                            looped: false,
                        },
                    );
                    Ok(true)
                })?,
            )?;

            // Psych's addAnimation uses frame numbers from the loaded atlas,
            // not a prefix. A nil/invalid list falls back to frame 0.
            let commands = Arc::clone(&shared);
            lua.globals().set(
                "addAnimation",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let (Some(tag), Some(name)) = (string_arg(&args, 0), string_arg(&args, 1))
                    else {
                        return Ok(false);
                    };
                    let mut frames = indices_arg(args.get(2));
                    if frames.is_empty() {
                        frames.push(0);
                    }
                    push_command(
                        &commands,
                        LuaSpriteCommand::AddAnimationFrames {
                            tag: sanitize_tag(&tag),
                            name,
                            frames,
                            framerate: number_arg(&args, 3).unwrap_or(24.0).max(0.1),
                            looped: boolean_arg(&args, 4).unwrap_or(true),
                        },
                    );
                    Ok(true)
                })?,
            )?;

            // Deprecated alias: always loops.
            let commands = Arc::clone(&shared);
            lua.globals().set(
                "addAnimationByIndicesLoop",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let (Some(tag), Some(name), Some(prefix)) = (
                        string_arg(&args, 0),
                        string_arg(&args, 1),
                        string_arg(&args, 2),
                    ) else {
                        return Ok(false);
                    };
                    let indices = indices_arg(args.get(3));
                    if indices.is_empty() {
                        return Ok(false);
                    }
                    push_command(
                        &commands,
                        LuaSpriteCommand::AddAnimationIndices {
                            tag: sanitize_tag(&tag),
                            name,
                            prefix,
                            indices,
                            framerate: number_arg(&args, 4).unwrap_or(24.0).max(0.1),
                            looped: true,
                        },
                    );
                    Ok(true)
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "playAnim",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    if let (Some(tag), Some(name)) = (string_arg(&args, 0), string_arg(&args, 1)) {
                        push_command(
                            &commands,
                            LuaSpriteCommand::PlayAnimation {
                                tag: sanitize_tag(&tag),
                                name,
                                force: boolean_arg(&args, 2).unwrap_or(false),
                                reverse: boolean_arg(&args, 3).unwrap_or(false),
                                start_frame: number_arg(&args, 4).unwrap_or(0.0).max(0.0) as usize,
                            },
                        );
                    }
                    Ok(())
                })?,
            )?;
            // Deprecated alias with the same argument order
            // (tag, name, forced, reverse, startFrame).
            if let Ok(play_anim) = lua.globals().get::<mlua::Function>("playAnim") {
                lua.globals().set("luaSpritePlayAnimation", play_anim)?;
            }

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "objectPlayAnimation",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    if let (Some(tag), Some(name)) = (string_arg(&args, 0), string_arg(&args, 1)) {
                        push_command(
                            &commands,
                            LuaSpriteCommand::PlayAnimation {
                                tag: sanitize_tag(&tag),
                                name,
                                force: boolean_arg(&args, 2).unwrap_or(false),
                                reverse: false,
                                start_frame: number_arg(&args, 3).unwrap_or(0.0).max(0.0) as usize,
                            },
                        );
                    }
                    Ok(())
                })?,
            )?;

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "setObjectCamera",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    if let Some(tag) = string_arg(&args, 0) {
                        push_command(
                            &commands,
                            LuaSpriteCommand::SetCamera {
                                tag: sanitize_tag(&tag),
                                camera: string_arg(&args, 1).unwrap_or_else(|| "game".to_string()),
                            },
                        );
                    }
                    Ok(())
                })?,
            )?;
            if let Ok(set_camera) = lua.globals().get::<mlua::Function>("setObjectCamera") {
                lua.globals().set("setLuaSpriteCamera", set_camera)?;
            }

            let commands = Arc::clone(&shared);
            let sprite_properties = property_bridge.clone();
            lua.globals().set(
                "setScrollFactor",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    if let (Some(tag), Some(x), Some(y)) = (
                        string_arg(&args, 0),
                        number_arg(&args, 1),
                        number_arg(&args, 2),
                    ) {
                        let tag = sanitize_tag(&tag);
                        let x = x.clamp(-1000.0, 1000.0);
                        let y = y.clamp(-1000.0, 1000.0);
                        if let Some(properties) = sprite_properties.as_ref() {
                            properties.set_lua_sprite_property(
                                &tag,
                                "scrollFactor.x",
                                ScriptValue::Number(x as f64),
                            );
                            properties.set_lua_sprite_property(
                                &tag,
                                "scrollFactor.y",
                                ScriptValue::Number(y as f64),
                            );
                        }
                        push_command(&commands, LuaSpriteCommand::SetScrollFactor { tag, x, y });
                    }
                    Ok(())
                })?,
            )?;

            // Deprecated alias keeps Psych's boolean result.
            let commands = Arc::clone(&shared);
            let objects = Arc::clone(&shared_objects);
            let sprite_properties = property_bridge.clone();
            lua.globals().set(
                "setLuaSpriteScrollFactor",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let (Some(tag), Some(x), Some(y)) = (
                        string_arg(&args, 0),
                        number_arg(&args, 1),
                        number_arg(&args, 2),
                    ) else {
                        return Ok(false);
                    };
                    let tag = sanitize_tag(&tag);
                    if !objects
                        .lock()
                        .map(|objects| objects.contains(&tag))
                        .unwrap_or(false)
                    {
                        return Ok(false);
                    }
                    let x = x.clamp(-1000.0, 1000.0);
                    let y = y.clamp(-1000.0, 1000.0);
                    if let Some(properties) = sprite_properties.as_ref() {
                        properties.set_lua_sprite_property(
                            &tag,
                            "scrollFactor.x",
                            ScriptValue::Number(x as f64),
                        );
                        properties.set_lua_sprite_property(
                            &tag,
                            "scrollFactor.y",
                            ScriptValue::Number(y as f64),
                        );
                    }
                    push_command(&commands, LuaSpriteCommand::SetScrollFactor { tag, x, y });
                    Ok(true)
                })?,
            )?;

            let commands = Arc::clone(&shared);
            let sprite_properties = property_bridge.clone();
            lua.globals().set(
                "setGraphicSize",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    if let (Some(tag), Some(width)) = (string_arg(&args, 0), number_arg(&args, 1)) {
                        let tag = sanitize_tag(&tag);
                        let width = width.clamp(0.0, 4096.0);
                        let height = number_arg(&args, 2).unwrap_or(0.0).clamp(0.0, 4096.0);
                        if let Some(properties) = sprite_properties.as_ref() {
                            properties.set_lua_sprite_graphic_size(&tag, width, height);
                        }
                        push_command(
                            &commands,
                            LuaSpriteCommand::SetGraphicSize {
                                tag,
                                width,
                                height,
                                update_hitbox: boolean_arg(&args, 3).unwrap_or(true),
                            },
                        );
                    }
                    Ok(())
                })?,
            )?;

            let commands = Arc::clone(&shared);
            let sprite_properties = property_bridge.clone();
            lua.globals().set(
                "screenCenter",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    if let Some(tag) = string_arg(&args, 0) {
                        let tag = sanitize_tag(&tag);
                        let axes = string_arg(&args, 1).unwrap_or_else(|| "xy".to_string());
                        if let Some(properties) = sprite_properties.as_ref() {
                            properties.center_lua_sprite(
                                &tag,
                                &axes,
                                crate::canvas::CANVAS_WIDTH,
                                crate::canvas::CANVAS_HEIGHT,
                            );
                        }
                        push_command(&commands, LuaSpriteCommand::ScreenCenter { tag, axes });
                    }
                    Ok(())
                })?,
            )?;

            let commands = Arc::clone(&shared);
            let sprite_properties = property_bridge.clone();
            lua.globals().set(
                "scaleObject",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    if let (Some(tag), Some(x), Some(y)) = (
                        string_arg(&args, 0),
                        number_arg(&args, 1),
                        number_arg(&args, 2),
                    ) {
                        let tag = sanitize_tag(&tag);
                        if let Some(properties) = sprite_properties.as_ref() {
                            properties.set_lua_sprite_scale(&tag, x, y);
                        }
                        push_command(&commands, LuaSpriteCommand::Scale { tag, x, y });
                    }
                    Ok(())
                })?,
            )?;

            let commands = Arc::clone(&shared);
            let objects = Arc::clone(&shared_objects);
            let sprite_properties = property_bridge.clone();
            lua.globals().set(
                "scaleLuaSprite",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let (Some(tag), Some(x), Some(y)) = (
                        string_arg(&args, 0),
                        number_arg(&args, 1),
                        number_arg(&args, 2),
                    ) else {
                        return Ok(false);
                    };
                    let tag = sanitize_tag(&tag);
                    if !objects
                        .lock()
                        .map(|objects| objects.contains(&tag))
                        .unwrap_or(false)
                    {
                        return Ok(false);
                    }
                    if let Some(properties) = sprite_properties.as_ref() {
                        properties.set_lua_sprite_scale(&tag, x, y);
                    }
                    push_command(&commands, LuaSpriteCommand::Scale { tag, x, y });
                    Ok(true)
                })?,
            )?;

            let commands = Arc::clone(&shared);
            let sprite_properties = property_bridge.clone();
            lua.globals().set(
                "makeGraphic",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    if let (Some(tag), Some(width), Some(height)) = (
                        string_arg(&args, 0),
                        number_arg(&args, 1),
                        number_arg(&args, 2),
                    ) {
                        let tag = sanitize_tag(&tag);
                        let width = width.clamp(1.0, 2048.0) as u16;
                        let height = height.clamp(1.0, 2048.0) as u16;
                        let color = string_arg(&args, 3).unwrap_or_else(|| "FFFFFF".to_string());
                        if let Some(properties) = sprite_properties.as_ref() {
                            properties.set_lua_sprite_dimensions(&tag, width as f32, height as f32);
                            properties.set_lua_sprite_solid_color(
                                &tag,
                                color_to_argb(parse_color(&color)) as i32 as i64,
                            );
                        }
                        push_command(
                            &commands,
                            LuaSpriteCommand::MakeGraphic {
                                tag,
                                width,
                                height,
                                color,
                            },
                        );
                    }
                    Ok(())
                })?,
            )?;
            if let Ok(make_graphic) = lua.globals().get::<mlua::Function>("makeGraphic") {
                lua.globals().set("luaSpriteMakeGraphic", make_graphic)?;
            }

            let commands = Arc::clone(&shared);
            let order = Arc::clone(&shared_order);
            lua.globals().set(
                "setObjectOrder",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    if let (Some(tag), Some(position)) =
                        (string_arg(&args, 0), number_arg(&args, 1))
                    {
                        if string_arg(&args, 2).is_some_and(|group| !group.trim().is_empty()) {
                            return Ok(());
                        }
                        let tag = sanitize_tag(&tag);
                        let position = position.max(0.0) as usize;
                        // VideoSprite is a state object in Psych, not a Lua sprite.
                        // Forward its order request to PlayState's video layer.
                        if tag == "videoCutscene" {
                            push_command(&commands, LuaSpriteCommand::SetOrder { tag, position });
                            return Ok(());
                        }
                        if let Ok(mut order) = order.lock() {
                            if let Some(index) = order.iter().position(|item| item == &tag) {
                                let item = order.remove(index);
                                let new_index = position.min(order.len());
                                order.insert(new_index, item);
                                push_command(
                                    &commands,
                                    LuaSpriteCommand::SetOrder { tag, position },
                                );
                            }
                        }
                    }
                    Ok(())
                })?,
            )?;

            let order = Arc::clone(&shared_order);
            lua.globals().set(
                "getObjectOrder",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let Some(tag) = string_arg(&args, 0) else {
                        return Ok(-1_i64);
                    };
                    if string_arg(&args, 1).is_some_and(|group| !group.trim().is_empty()) {
                        return Ok(-1_i64);
                    }
                    let tag = sanitize_tag(&tag);
                    Ok(order
                        .lock()
                        .ok()
                        .and_then(|order| order.iter().position(|item| item == &tag))
                        .map_or(-1_i64, |index| index as i64))
                })?,
            )?;

            let commands = Arc::clone(&shared);
            let objects = Arc::clone(&shared_objects);
            lua.globals().set(
                "setBlendMode",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let Some(tag) = string_arg(&args, 0) else {
                        return Ok(false);
                    };
                    let mode = string_arg(&args, 1)
                        .unwrap_or_default()
                        .trim()
                        .to_ascii_lowercase();
                    if ![
                        "", "normal", "alpha", "add", "multiply", "screen", "subtract",
                    ]
                    .contains(&mode.as_str())
                    {
                        return Ok(false);
                    }
                    let tag = sanitize_tag(&tag);
                    let exists = objects
                        .lock()
                        .map(|items| items.contains(&tag))
                        .unwrap_or(false);
                    if !exists {
                        return Ok(false);
                    }
                    push_command(
                        &commands,
                        LuaSpriteCommand::SetBlendMode {
                            tag,
                            mode: if mode.is_empty() {
                                "normal".to_string()
                            } else {
                                mode
                            },
                        },
                    );
                    Ok(true)
                })?,
            )?;

            // Flixel recalculates the hitbox; the current renderer draws the
            // texture and explicit scale directly, so this remains a no-op.
            lua.globals().set(
                "updateHitbox",
                lua.create_function(|_lua, _tag: String| Ok(()))?,
            )?;
            // Deprecated Psych alias: updateHitboxFromGroup(group, index).
            // Modern scripts use updateHitbox(tag); keep the alias callable so
            // older scripts do not fail with a nil function.
            lua.globals().set(
                "updateHitboxFromGroup",
                lua.create_function(|_lua, (_group, _index): (String, usize)| Ok(()))?,
            )?;

            Ok(())
        });
    }

    pub fn clear(&self) {
        self.take_commands();
        if let Ok(mut objects) = self.objects.lock() {
            objects.clear();
        }
        if let Ok(mut order) = self.display_order.lock() {
            order.clear();
        }
    }

    pub fn take_commands(&self) -> Vec<LuaSpriteCommand> {
        self.commands
            .lock()
            .map(|mut commands| std::mem::take(&mut *commands))
            .unwrap_or_default()
    }
}

fn push_command(commands: &Arc<Mutex<Vec<LuaSpriteCommand>>>, command: LuaSpriteCommand) {
    if let Ok(mut commands) = commands.lock() {
        commands.push(command);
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

fn string_list_arg(value: Option<&Value>) -> Vec<String> {
    let Some(Value::Table(table)) = value else {
        return Vec::new();
    };
    table
        .clone()
        .sequence_values::<String>()
        .filter_map(Result::ok)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .take(256)
        .collect()
}

fn indices_arg(value: Option<&Value>) -> Vec<usize> {
    match value {
        Some(Value::String(value)) => value
            .to_string_lossy()
            .split(',')
            .filter_map(|part| part.trim().parse::<usize>().ok())
            .take(4096)
            .collect(),
        Some(Value::Table(table)) => table
            .clone()
            .sequence_values::<i64>()
            .filter_map(Result::ok)
            .filter(|value| *value >= 0)
            .map(|value| value as usize)
            .take(4096)
            .collect(),
        _ => Vec::new(),
    }
}

fn boolean_arg(args: &[Value], index: usize) -> Option<bool> {
    match args.get(index)? {
        Value::Boolean(value) => Some(*value),
        _ => None,
    }
}

fn sanitize_tag(tag: &str) -> String {
    tag.replace('.', "")
}

#[derive(Clone, Debug)]
struct LuaSpriteFrame {
    frame: crate::objects::note_atlas::AtlasFrame,
    texture_index: usize,
}

#[derive(Clone, Debug)]
struct LuaSpriteAnimation {
    frames: Vec<LuaSpriteFrame>,
    framerate: f32,
    looped: bool,
    reverse: bool,
    frame_index: usize,
    accumulator: f32,
    finished: bool,
}

#[derive(Clone, Debug)]
struct LuaAnimateAnimation {
    symbol: String,
    /// Frames of the symbol timeline played by this animation.
    frames: Vec<usize>,
    framerate: f32,
    looped: bool,
    reverse: bool,
    frame_index: usize,
    accumulator: f32,
    finished: bool,
    paused: bool,
    mat_x: f32,
    mat_y: f32,
}

pub struct LuaSprite {
    pub tag: String,
    textures: Vec<Texture2D>,
    atlas_frames: Vec<LuaSpriteFrame>,
    animations: HashMap<String, LuaSpriteAnimation>,
    current_animation: Option<String>,
    flx_animate: Option<FlxAnimateAtlas>,
    is_flx_animate: bool,
    animate_animations: HashMap<String, LuaAnimateAnimation>,
    current_animate_animation: Option<String>,
    pub x: f32,
    pub y: f32,
    pub alpha: f32,
    pub color: Color,
    pub angle: f32,
    pub offset_x: f32,
    pub offset_y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub visible: bool,
    pub active: bool,
    pub flip_x: bool,
    pub flip_y: bool,
    pub scroll_x: f32,
    pub scroll_y: f32,
    pub camera: String,
    pub added: bool,
    pub in_front: bool,
    pub antialiasing: bool,
    pub blend_mode: String,
}

impl LuaSprite {
    pub fn from_image(
        tag: String,
        image: Option<&str>,
        x: f32,
        y: f32,
        _animated: bool,
    ) -> Result<Self, String> {
        let (textures, atlas_frames) = if let Some(image) = image {
            let texture = decode_sprite_texture(image)?;
            let atlas_frames = load_sprite_atlas(image)
                .map(|atlas| atlas_frames_with_texture(&atlas, 0))
                .unwrap_or_default();
            (vec![texture], atlas_frames)
        } else {
            (vec![solid_sprite_texture()], Vec::new())
        };
        let mut sprite = Self {
            tag,
            textures,
            atlas_frames,
            animations: HashMap::new(),
            current_animation: None,
            flx_animate: None,
            is_flx_animate: false,
            animate_animations: HashMap::new(),
            current_animate_animation: None,
            x,
            y,
            alpha: 1.0,
            color: WHITE,
            angle: 0.0,
            offset_x: 0.0,
            offset_y: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            visible: true,
            active: true,
            flip_x: false,
            flip_y: false,
            scroll_x: 1.0,
            scroll_y: 1.0,
            camera: "game".to_string(),
            added: false,
            in_front: false,
            antialiasing: true,
            blend_mode: "normal".to_string(),
        };
        sprite.apply_filter();
        Ok(sprite)
    }

    pub fn from_flx_animate(tag: String, x: f32, y: f32) -> Self {
        // `None` only builds an in-memory 1x1 fallback, so this cannot fail on
        // real files; the sprite draws its FlxAnimate atlas once one is loaded
        // and an animation starts playing.
        let mut sprite = Self::from_image(tag, None, x, y, false)
            .expect("solid Lua sprite texture must be available");
        sprite.is_flx_animate = true;
        sprite
    }

    /// Psych `loadAnimateAtlas`: replace the sprite's FlxAnimate export while
    /// preserving its position, camera, scroll factors and visibility.
    pub fn load_animate_atlas(&mut self, folder: &str, antialiasing: bool) -> bool {
        let Some(atlas) = FlxAnimateAtlas::load_from_mod_sync(folder, antialiasing, None) else {
            return false;
        };
        self.flx_animate = Some(atlas);
        self.animate_animations.clear();
        self.current_animate_animation = None;
        true
    }

    /// Psych `addAnimationBySymbol`: play the whole symbol timeline.
    pub fn add_animation_by_symbol(
        &mut self,
        name: String,
        symbol: &str,
        framerate: f32,
        looped: bool,
        mat_x: f32,
        mat_y: f32,
    ) -> bool {
        let Some(count) = self
            .flx_animate
            .as_ref()
            .and_then(|atlas| atlas.symbol_frame_count(symbol))
        else {
            return false;
        };
        let frames = (0..count).collect::<Vec<_>>();
        self.insert_animate_animation(name, symbol, frames, framerate, looped, mat_x, mat_y);
        true
    }

    /// Psych `addAnimationBySymbolIndices`: play selected symbol frames.
    #[allow(clippy::too_many_arguments)]
    pub fn add_animation_by_symbol_indices(
        &mut self,
        name: String,
        symbol: &str,
        indices: &[usize],
        framerate: f32,
        looped: bool,
        mat_x: f32,
        mat_y: f32,
    ) -> bool {
        let Some(count) = self
            .flx_animate
            .as_ref()
            .and_then(|atlas| atlas.symbol_frame_count(symbol))
        else {
            return false;
        };
        let mut frames = indices
            .iter()
            .copied()
            .filter(|index| *index < count)
            .collect::<Vec<_>>();
        if frames.is_empty() {
            frames.push(0);
        }
        self.insert_animate_animation(name, symbol, frames, framerate, looped, mat_x, mat_y);
        true
    }

    fn insert_animate_animation(
        &mut self,
        name: String,
        symbol: &str,
        frames: Vec<usize>,
        framerate: f32,
        looped: bool,
        mat_x: f32,
        mat_y: f32,
    ) {
        self.animate_animations.insert(
            name.clone(),
            LuaAnimateAnimation {
                symbol: symbol.to_string(),
                frames,
                framerate: framerate.max(0.1),
                looped,
                reverse: false,
                frame_index: 0,
                accumulator: 0.0,
                finished: false,
                paused: false,
                mat_x,
                mat_y,
            },
        );
        if self.current_animate_animation.is_none() {
            self.current_animate_animation = Some(name);
        }
    }

    /// Psych `anim.pause()` / `anim.resume()` on a ModchartAnimateSprite.
    pub fn set_animate_paused(&mut self, paused: bool) {
        if let Some(name) = self.current_animate_animation.as_ref()
            && let Some(animation) = self.animate_animations.get_mut(name)
        {
            animation.paused = paused;
        }
    }

    /// Replaces a sprite's texture/atlas without resetting its position, camera,
    /// visibility, blend mode, or other display properties (Psych loadGraphic).
    /// `grid_x`/`grid_y` turn a flat sprite sheet into Flixel-style grid frames.
    pub fn load_graphic(
        &mut self,
        image: Option<&str>,
        _animated: bool,
        grid_x: u16,
        grid_y: u16,
    ) -> Result<(), String> {
        let texture = match image {
            Some(image) => decode_sprite_texture(image)?,
            None => solid_sprite_texture(),
        };
        let atlas_frames = match image {
            Some(_) if grid_x > 0 || grid_y > 0 => grid_frames(&texture, grid_x, grid_y)
                .into_iter()
                .map(|frame| LuaSpriteFrame {
                    frame,
                    texture_index: 0,
                })
                .collect(),
            Some(image) => load_sprite_atlas(image)
                .map(|atlas| atlas_frames_with_texture(&atlas, 0))
                .unwrap_or_default(),
            None => Vec::new(),
        };
        self.textures = vec![texture];
        self.atlas_frames = atlas_frames;
        self.animations.clear();
        self.current_animation = None;
        self.apply_filter();
        Ok(())
    }

    /// Psych loadFrames: replaces the atlas, selecting one loader family.
    pub fn load_frames(&mut self, image: &str, sprite_type: &str) -> Result<(), String> {
        let texture = decode_sprite_texture(image)?;
        self.textures = vec![texture];
        self.atlas_frames = load_sprite_atlas_with_type(image, sprite_type)
            .map(|atlas| atlas_frames_with_texture(&atlas, 0))
            .unwrap_or_default();
        self.animations.clear();
        self.current_animation = None;
        self.apply_filter();
        Ok(())
    }

    /// Psych loadMultipleFrames: builds one frame list from several atlas
    /// images while keeping each frame tied to its source texture.
    pub fn load_multiple_frames(&mut self, images: &[String]) -> Result<(), String> {
        let mut textures = Vec::new();
        let mut atlas_frames = Vec::new();
        for image in images.iter().take(256) {
            let texture = match decode_sprite_texture(image) {
                Ok(texture) => texture,
                Err(error) => {
                    if textures.is_empty() {
                        return Err(error);
                    }
                    eprintln!("Lua loadMultipleFrames skipped [{image}]: {error}");
                    continue;
                }
            };
            let texture_index = textures.len();
            match load_sprite_atlas(image) {
                Some(atlas) => {
                    atlas_frames.extend(atlas_frames_with_texture(&atlas, texture_index))
                }
                None => {
                    // Flixel requires an atlas for this call; accepting a plain
                    // image as a single frame keeps mods working instead of
                    // silently producing an unusable sprite.
                    let name = std::path::Path::new(image)
                        .file_stem()
                        .map(|stem| stem.to_string_lossy().into_owned())
                        .unwrap_or_else(|| format!("frame_{texture_index}"));
                    atlas_frames.push(LuaSpriteFrame {
                        frame: AtlasFrame {
                            name,
                            source: Rect::new(0.0, 0.0, texture.width(), texture.height()),
                            frame_x: 0.0,
                            frame_y: 0.0,
                            frame_width: texture.width(),
                            frame_height: texture.height(),
                            rotated: false,
                        },
                        texture_index,
                    });
                }
            }
            textures.push(texture);
        }
        if textures.is_empty() {
            return Err("loadMultipleFrames no recibió imágenes válidas".to_string());
        }
        self.textures = textures;
        self.atlas_frames = atlas_frames;
        self.animations.clear();
        self.current_animation = None;
        self.apply_filter();
        Ok(())
    }

    fn apply_filter(&self) {
        let filter = if self.antialiasing {
            FilterMode::Linear
        } else {
            FilterMode::Nearest
        };
        for texture in &self.textures {
            texture.set_filter(filter);
        }
    }

    fn frames_matching_prefix(&self, prefix: &str) -> Vec<LuaSpriteFrame> {
        let mut frames: Vec<LuaSpriteFrame> = self
            .atlas_frames
            .iter()
            .filter(|frame| frame.frame.matches_prefix(prefix))
            .cloned()
            .collect();
        frames.sort_by_key(|frame| crate::objects::note_atlas::trailing_number(&frame.frame.name));
        frames
    }

    pub fn add_animation(
        &mut self,
        name: String,
        prefix: &str,
        framerate: f32,
        looped: bool,
    ) -> bool {
        let frames = self.frames_matching_prefix(prefix);
        if frames.is_empty() {
            return false;
        }
        self.insert_animation(name, frames, framerate, looped);
        true
    }

    pub fn add_animation_indices(
        &mut self,
        name: String,
        prefix: &str,
        indices: &[usize],
        framerate: f32,
        looped: bool,
    ) -> bool {
        let source = self.frames_matching_prefix(prefix);
        let frames = indices
            .iter()
            .filter_map(|index| source.get(*index).cloned())
            .collect::<Vec<_>>();
        if frames.is_empty() {
            return false;
        }
        self.insert_animation(name, frames, framerate, looped);
        true
    }

    /// Psych `addAnimation(obj, name, frames)`: frame numbers index the
    /// sprite's atlas frame array rather than one animation prefix.
    pub fn add_animation_frames(
        &mut self,
        name: String,
        frame_indices: &[usize],
        framerate: f32,
        looped: bool,
    ) -> bool {
        let frames = frame_indices
            .iter()
            .filter_map(|index| self.atlas_frames.get(*index).cloned())
            .collect::<Vec<_>>();
        if frames.is_empty() {
            return false;
        }
        self.insert_animation(name, frames, framerate, looped);
        true
    }

    fn insert_animation(
        &mut self,
        name: String,
        frames: Vec<LuaSpriteFrame>,
        framerate: f32,
        looped: bool,
    ) {
        self.animations.insert(
            name.clone(),
            LuaSpriteAnimation {
                frames,
                framerate: framerate.max(0.1),
                looped,
                reverse: false,
                frame_index: 0,
                accumulator: 0.0,
                finished: false,
            },
        );
        if self.current_animation.is_none() {
            self.play_animation(&name, true, false, 0);
        }
    }

    pub fn play_animation(
        &mut self,
        name: &str,
        force: bool,
        reverse: bool,
        start_frame: usize,
    ) -> bool {
        if let Some(animation) = self.animate_animations.get_mut(name) {
            if force || self.current_animate_animation.as_deref() != Some(name) {
                animation.reverse = reverse;
                animation.frame_index = if reverse {
                    animation
                        .frames
                        .len()
                        .saturating_sub(1)
                        .saturating_sub(start_frame)
                } else {
                    start_frame.min(animation.frames.len().saturating_sub(1))
                };
                animation.accumulator = 0.0;
                animation.finished = false;
            }
            animation.paused = false;
            self.current_animate_animation = Some(name.to_string());
            return true;
        }

        let Some(animation) = self.animations.get_mut(name) else {
            return false;
        };
        if force || self.current_animation.as_deref() != Some(name) {
            animation.reverse = reverse;
            animation.frame_index = if reverse {
                animation
                    .frames
                    .len()
                    .saturating_sub(1)
                    .saturating_sub(start_frame)
            } else {
                start_frame.min(animation.frames.len().saturating_sub(1))
            };
            animation.accumulator = 0.0;
            animation.finished = false;
        }
        self.current_animation = Some(name.to_string());
        true
    }

    /// Advances the active animation and returns true exactly once when a
    /// non-looping animation reaches its final frame.
    pub fn update(&mut self, elapsed: f32) -> bool {
        if !self.active {
            return false;
        }
        if let Some(name) = self.current_animate_animation.clone()
            && let Some(animation) = self.animate_animations.get_mut(&name)
        {
            if animation.paused || animation.finished || animation.frames.len() <= 1 {
                return false;
            }
            animation.accumulator += elapsed.max(0.0);
            let frame_duration = 1.0 / animation.framerate.max(0.1);
            let mut just_finished = false;
            while animation.accumulator >= frame_duration {
                animation.accumulator -= frame_duration;
                if animation.reverse {
                    if animation.frame_index > 0 {
                        animation.frame_index -= 1;
                    } else if animation.looped {
                        animation.frame_index = animation.frames.len() - 1;
                    } else {
                        animation.finished = true;
                        just_finished = true;
                        break;
                    }
                } else if animation.frame_index + 1 < animation.frames.len() {
                    animation.frame_index += 1;
                } else if animation.looped {
                    animation.frame_index = 0;
                } else {
                    animation.finished = true;
                    just_finished = true;
                    break;
                }
            }
            return just_finished;
        }

        let Some(name) = self.current_animation.as_ref() else {
            return false;
        };
        let Some(animation) = self.animations.get_mut(name) else {
            return false;
        };
        if animation.finished || animation.frames.len() <= 1 {
            return false;
        }
        animation.accumulator += elapsed.max(0.0);
        let frame_duration = 1.0 / animation.framerate.max(0.1);
        let mut just_finished = false;
        while animation.accumulator >= frame_duration {
            animation.accumulator -= frame_duration;
            if animation.reverse {
                if animation.frame_index > 0 {
                    animation.frame_index -= 1;
                } else if animation.looped {
                    animation.frame_index = animation.frames.len() - 1;
                } else {
                    animation.finished = true;
                    just_finished = true;
                    break;
                }
            } else if animation.frame_index + 1 < animation.frames.len() {
                animation.frame_index += 1;
            } else if animation.looped {
                animation.frame_index = 0;
            } else {
                animation.finished = true;
                just_finished = true;
                break;
            }
        }
        just_finished
    }

    pub fn current_animation_name(&self) -> Option<&str> {
        self.current_animate_animation
            .as_deref()
            .or(self.current_animation.as_deref())
    }

    pub fn current_animation_finished(&self) -> bool {
        if let Some(name) = self.current_animate_animation.as_ref() {
            return self
                .animate_animations
                .get(name)
                .is_some_and(|animation| animation.finished);
        }
        self.current_animation
            .as_ref()
            .and_then(|name| self.animations.get(name))
            .is_some_and(|animation| animation.finished)
    }

    pub fn set_property(&mut self, property: &str, value: &ScriptValue) -> bool {
        match property {
            "x" => number_value(value).is_some_and(|value| {
                self.x = value;
                true
            }),
            "y" => number_value(value).is_some_and(|value| {
                self.y = value;
                true
            }),
            "alpha" => number_value(value).is_some_and(|value| {
                self.alpha = value.clamp(0.0, 1.0);
                true
            }),
            "color" => script_color(value).is_some_and(|color| {
                self.color = color;
                true
            }),
            "color.r" => number_value(value).is_some_and(|value| {
                self.color.r = value.clamp(0.0, 1.0);
                true
            }),
            "color.g" => number_value(value).is_some_and(|value| {
                self.color.g = value.clamp(0.0, 1.0);
                true
            }),
            "color.b" => number_value(value).is_some_and(|value| {
                self.color.b = value.clamp(0.0, 1.0);
                true
            }),
            "angle" => number_value(value).is_some_and(|value| {
                self.angle = value;
                true
            }),
            "offset.x" => number_value(value).is_some_and(|value| {
                self.offset_x = value;
                true
            }),
            "offset.y" => number_value(value).is_some_and(|value| {
                self.offset_y = value;
                true
            }),
            "visible" => boolean_value(value).is_some_and(|value| {
                self.visible = value;
                true
            }),
            "active" => boolean_value(value).is_some_and(|value| {
                self.active = value;
                true
            }),
            "antialiasing" => boolean_value(value).is_some_and(|value| {
                self.antialiasing = value;
                self.apply_filter();
                true
            }),
            "flipX" => boolean_value(value).is_some_and(|value| {
                self.flip_x = value;
                true
            }),
            "flipY" => boolean_value(value).is_some_and(|value| {
                self.flip_y = value;
                true
            }),
            "scale.x" | "scaleX" => number_value(value).is_some_and(|value| {
                self.scale_x = value;
                true
            }),
            "scale.y" | "scaleY" => number_value(value).is_some_and(|value| {
                self.scale_y = value;
                true
            }),
            "scrollFactor.x" => number_value(value).is_some_and(|value| {
                self.scroll_x = value;
                true
            }),
            "scrollFactor.y" => number_value(value).is_some_and(|value| {
                self.scroll_y = value;
                true
            }),
            _ => false,
        }
    }

    pub fn get_property(&self, property: &str) -> ScriptValue {
        match property {
            "x" => ScriptValue::Number(self.x as f64),
            "y" => ScriptValue::Number(self.y as f64),
            "alpha" => ScriptValue::Number(self.alpha as f64),
            "color" => ScriptValue::Integer(color_to_argb(self.color) as i64),
            "color.r" => ScriptValue::Number(self.color.r as f64),
            "color.g" => ScriptValue::Number(self.color.g as f64),
            "color.b" => ScriptValue::Number(self.color.b as f64),
            "angle" => ScriptValue::Number(self.angle as f64),
            "offset.x" => ScriptValue::Number(self.offset_x as f64),
            "offset.y" => ScriptValue::Number(self.offset_y as f64),
            "visible" => ScriptValue::Boolean(self.visible),
            "active" => ScriptValue::Boolean(self.active),
            "antialiasing" => ScriptValue::Boolean(self.antialiasing),
            "flipX" => ScriptValue::Boolean(self.flip_x),
            "flipY" => ScriptValue::Boolean(self.flip_y),
            "scale.x" | "scaleX" => ScriptValue::Number(self.scale_x as f64),
            "scale.y" | "scaleY" => ScriptValue::Number(self.scale_y as f64),
            "scrollFactor.x" => ScriptValue::Number(self.scroll_x as f64),
            "scrollFactor.y" => ScriptValue::Number(self.scroll_y as f64),
            "frameWidth" => ScriptValue::Number(self.frame_size().0 as f64),
            "frameHeight" => ScriptValue::Number(self.frame_size().1 as f64),
            // FlxSprite.updateHitbox sets width/height from frame size * scale.
            "width" => ScriptValue::Number((self.frame_size().0 * self.scale_x.abs()) as f64),
            "height" => ScriptValue::Number((self.frame_size().1 * self.scale_y.abs()) as f64),
            _ => ScriptValue::Nil,
        }
    }

    /// Size of the current animation frame, or of the whole texture when the
    /// sprite has no active animation.
    pub fn frame_size(&self) -> (f32, f32) {
        self.current_animation
            .as_ref()
            .and_then(|name| self.animations.get(name))
            .and_then(|animation| animation.frames.get(animation.frame_index))
            .map(|frame| (frame.frame.frame_width, frame.frame.frame_height))
            .or_else(|| {
                self.textures
                    .first()
                    .map(|texture| (texture.width(), texture.height()))
            })
            .unwrap_or((1.0, 1.0))
    }

    pub fn draw(
        &self,
        camera: Option<&crate::objects::GameCamera>,
        material: Option<&macroquad::material::Material>,
    ) {
        if !self.visible || self.alpha <= 0.0 || !self.added {
            return;
        }
        let blend_ready = gl_use_blend_mode(&self.blend_mode);
        if !blend_ready {
            gl_use_default_material();
        }
        if let Some(material) = material {
            gl_use_material(material);
        }
        let tint = Color::new(
            self.color.r,
            self.color.g,
            self.color.b,
            (self.alpha * self.color.a).clamp(0.0, 1.0),
        );
        let (x, y) = if let Some(camera) = camera {
            (
                self.x + camera.scroll.x * (1.0 - self.scroll_x),
                self.y + camera.scroll.y * (1.0 - self.scroll_y),
            )
        } else {
            (self.x, self.y)
        };
        let x = x - self.offset_x * self.scale_x;
        let y = y - self.offset_y * self.scale_y;

        if self.is_flx_animate {
            if let Some(atlas) = self.flx_animate.as_ref()
                && let Some(name) = self.current_animate_animation.as_ref()
                && let Some(animation) = self.animate_animations.get(name)
            {
                let frame = animation
                    .frames
                    .get(animation.frame_index)
                    .copied()
                    .unwrap_or(0);
                atlas.draw_symbol_frame(
                    &animation.symbol,
                    frame,
                    vec2(x + animation.mat_x, y + animation.mat_y),
                    self.scale_x,
                    self.scale_y,
                    self.angle,
                    tint,
                    self.flip_x,
                );
            }
            gl_use_default_material();
            return;
        }

        let frame = self.current_animation.as_ref().and_then(|name| {
            self.animations
                .get(name)
                .and_then(|animation| animation.frames.get(animation.frame_index))
        });

        if let Some(frame) = frame {
            let Some(texture) = self
                .textures
                .get(frame.texture_index)
                .or_else(|| self.textures.first())
            else {
                return;
            };
            let destination = vec2(
                (frame.frame.frame_width * self.scale_x).abs().max(0.01),
                (frame.frame.frame_height * self.scale_y).abs().max(0.01),
            );
            draw_texture_ex(
                texture,
                x + frame.frame.frame_x * self.scale_x,
                y + frame.frame.frame_y * self.scale_y,
                tint,
                DrawTextureParams {
                    dest_size: Some(destination),
                    source: Some(frame.frame.source),
                    rotation: self.angle.to_radians(),
                    flip_x: self.flip_x,
                    flip_y: self.flip_y,
                    pivot: None,
                },
            );
        } else if let Some(texture) = self.textures.first() {
            draw_texture_ex(
                texture,
                x,
                y,
                tint,
                DrawTextureParams {
                    dest_size: Some(vec2(
                        (texture.width() * self.scale_x).abs().max(0.01),
                        (texture.height() * self.scale_y).abs().max(0.01),
                    )),
                    source: None,
                    rotation: self.angle.to_radians(),
                    flip_x: self.flip_x,
                    flip_y: self.flip_y,
                    pivot: None,
                },
            );
        }
        gl_use_default_material();
    }

    pub fn screen_center(&mut self, axes: &str, screen_width: f32, screen_height: f32) {
        let frame_size = self.frame_size();
        let width = frame_size.0 * self.scale_x.abs();
        let height = frame_size.1 * self.scale_y.abs();
        match axes.trim().to_ascii_lowercase().as_str() {
            "x" => self.x = (screen_width - width) * 0.5,
            "y" => self.y = (screen_height - height) * 0.5,
            _ => {
                self.x = (screen_width - width) * 0.5;
                self.y = (screen_height - height) * 0.5;
            }
        }
    }

    pub fn set_graphic_size(&mut self, width: f32, height: f32, _update_hitbox: bool) {
        if width <= 0.0 && height <= 0.0 {
            return;
        }
        let (base_width, base_height) = self.frame_size();
        let base_width = base_width.max(1.0);
        let base_height = base_height.max(1.0);
        let proportional_scale = if width > 0.0 {
            width / base_width
        } else {
            height / base_height
        };
        self.scale_x = if width > 0.0 {
            width / base_width
        } else {
            proportional_scale
        };
        self.scale_y = if height > 0.0 {
            height / base_height
        } else {
            proportional_scale
        };
    }

    pub fn set_graphic(&mut self, width: u16, height: u16, color: &str) {
        let color = parse_color(color);
        let pixel = [
            (color.r * 255.0).round() as u8,
            (color.g * 255.0).round() as u8,
            (color.b * 255.0).round() as u8,
            (color.a * 255.0).round() as u8,
        ];
        let mut bytes = Vec::with_capacity(width as usize * height as usize * 4);
        for _ in 0..width as usize * height as usize {
            bytes.extend_from_slice(&pixel);
        }
        self.textures = vec![Texture2D::from_rgba8(width, height, &bytes)];
        self.atlas_frames.clear();
        self.animations.clear();
        self.current_animation = None;
        self.apply_filter();
    }
}

fn number_value(value: &ScriptValue) -> Option<f32> {
    match value {
        ScriptValue::Integer(value) => Some(*value as f32),
        ScriptValue::Number(value) if value.is_finite() => Some(*value as f32),
        _ => None,
    }
}

fn boolean_value(value: &ScriptValue) -> Option<bool> {
    match value {
        ScriptValue::Boolean(value) => Some(*value),
        _ => None,
    }
}

/// FlxColor values are packed as ARGB (0xAARRGGBB), as returned by
/// getColorFromHex()/FlxColor in Psych Lua scripts.
fn script_color(value: &ScriptValue) -> Option<Color> {
    match value {
        ScriptValue::Integer(value) => Some(color_from_argb(*value as u32)),
        ScriptValue::Number(value) if value.is_finite() => Some(color_from_argb(*value as u32)),
        ScriptValue::String(value) => Some(parse_color(value)),
        _ => None,
    }
}

fn color_from_argb(value: u32) -> Color {
    Color::from_rgba(
        ((value >> 16) & 0xff) as u8,
        ((value >> 8) & 0xff) as u8,
        (value & 0xff) as u8,
        ((value >> 24) & 0xff) as u8,
    )
}

fn color_to_argb(color: Color) -> u32 {
    ((color.a * 255.0).round() as u32) << 24
        | ((color.r * 255.0).round() as u32) << 16
        | ((color.g * 255.0).round() as u32) << 8
        | (color.b * 255.0).round() as u32
}

pub(crate) fn sprite_image_path(image: &str) -> Result<String, String> {
    let image = image.trim().replace('\\', "/");
    if image.is_empty()
        || image.starts_with('/')
        || image.contains(':')
        || image.split('/').any(|part| part == "..")
    {
        return Err("ruta de imagen Lua no permitida".to_string());
    }
    let mut path = if image.starts_with("assets/") {
        image
    } else if image.starts_with("images/") {
        format!("assets/{image}")
    } else {
        format!("assets/images/{image}")
    };
    if std::path::Path::new(&path).extension().is_none() {
        path.push_str(".png");
    }
    Ok(path)
}

fn sprite_image_dimensions(image: Option<&str>) -> (f32, f32) {
    let Some(image) = image else {
        return (1.0, 1.0);
    };
    let Ok(logical_path) = sprite_image_path(image) else {
        return (1.0, 1.0);
    };
    let Ok(bytes) = mod_support::read_asset_bytes(&logical_path) else {
        return (1.0, 1.0);
    };
    // Script callbacks create many sprites in one frame. Reading the PNG/JPEG
    // header avoids a full decode that would otherwise count against Psych's
    // synchronous Lua execution budget.
    let Ok(reader) = ImageReader::new(Cursor::new(&bytes)).with_guessed_format() else {
        return (1.0, 1.0);
    };
    reader
        .into_dimensions()
        .map(|(width, height)| (width as f32, height as f32))
        .unwrap_or((1.0, 1.0))
}

fn load_sprite_atlas(image: &str) -> Option<NoteAtlas> {
    load_sprite_atlas_with_type(image, "auto")
}

/// Psych loadFrames loader families. "auto" follows Paths.getAtlas(), which
/// checks Sparrow XML, TexturePacker JSON and finally the packer TXT file.
fn load_sprite_atlas_with_type(image: &str, sprite_type: &str) -> Option<NoteAtlas> {
    let extensions: &[&str] = match sprite_type
        .trim()
        .to_ascii_lowercase()
        .replace(' ', "")
        .as_str()
    {
        "sparrow" | "sparrowatlas" | "sparrowv2" => &["xml"],
        "packer" | "packeratlas" | "pac" => &["txt"],
        "aseprite" | "ase" | "json" | "jsoni8" => &["json"],
        _ => &["xml", "json", "txt"],
    };
    let image_path = sprite_image_path(image).ok()?;
    let base = std::path::Path::new(&image_path).with_extension("");
    for extension in extensions {
        let mut atlas_path = base.clone();
        atlas_path.set_extension(extension);
        if let Ok(raw) = mod_support::read_asset_text(&atlas_path) {
            let atlas = match *extension {
                "xml" => NoteAtlas::from_xml(&raw),
                "txt" => NoteAtlas::from_packer_txt(&raw),
                _ => NoteAtlas::from_texture_packer_json(&raw),
            };
            if atlas.first_prefix().is_some() {
                return Some(atlas);
            }
        }
    }
    None
}

fn decode_sprite_texture(image: &str) -> Result<Texture2D, String> {
    let logical_path = sprite_image_path(image)?;
    let bytes = mod_support::read_asset_bytes(&logical_path)
        .map_err(|error| format!("No se pudo leer {logical_path}: {error}"))?;
    if bytes.len() > 16 * 1024 * 1024 {
        return Err(format!(
            "La imagen Lua supera el límite de 16 MiB: {logical_path}"
        ));
    }
    let decoded = Image::from_file_with_format(&bytes, None)
        .map_err(|error| format!("No se pudo decodificar {logical_path}: {error}"))?;
    let texture = Texture2D::from_image(&decoded);
    texture.set_filter(FilterMode::Linear);
    Ok(texture)
}

fn solid_sprite_texture() -> Texture2D {
    Texture2D::from_rgba8(1, 1, &[255, 255, 255, 255])
}

fn atlas_frames_with_texture(atlas: &NoteAtlas, texture_index: usize) -> Vec<LuaSpriteFrame> {
    atlas
        .frames()
        .iter()
        .cloned()
        .map(|frame| LuaSpriteFrame {
            frame,
            texture_index,
        })
        .collect()
}

/// FlxSprite.loadGraphic(..., true, gridX, gridY) slices the sheet row by row
/// and names the frames frame_0000, frame_0001, ... like FlxAtlasFrames.
fn grid_frames(texture: &Texture2D, grid_x: u16, grid_y: u16) -> Vec<AtlasFrame> {
    let frame_width = if grid_x > 0 {
        grid_x as f32
    } else {
        texture.width()
    };
    let frame_height = if grid_y > 0 {
        grid_y as f32
    } else {
        texture.height()
    };
    if frame_width <= 0.0 || frame_height <= 0.0 {
        return Vec::new();
    }
    let columns = (texture.width() / frame_width).floor().max(0.0) as usize;
    let rows = (texture.height() / frame_height).floor().max(0.0) as usize;
    let mut frames = Vec::with_capacity(columns.saturating_mul(rows));
    for row in 0..rows {
        for column in 0..columns {
            let index = row * columns + column;
            frames.push(AtlasFrame {
                name: format!("frame_{index:04}"),
                source: Rect::new(
                    column as f32 * frame_width,
                    row as f32 * frame_height,
                    frame_width,
                    frame_height,
                ),
                frame_x: 0.0,
                frame_y: 0.0,
                frame_width,
                frame_height,
                rotated: false,
            });
        }
    }
    frames
}

fn parse_color(value: &str) -> Color {
    let raw = value.trim().trim_start_matches('#');
    let raw = raw
        .strip_prefix("0x")
        .or_else(|| raw.strip_prefix("0X"))
        .unwrap_or(raw);
    if raw.len() == 6 || raw.len() == 8 {
        if let Ok(number) = u32::from_str_radix(raw, 16) {
            if raw.len() == 8 {
                return Color::from_rgba(
                    ((number >> 24) & 0xff) as u8,
                    ((number >> 16) & 0xff) as u8,
                    ((number >> 8) & 0xff) as u8,
                    (number & 0xff) as u8,
                );
            }
            return Color::from_rgba(
                ((number >> 16) & 0xff) as u8,
                ((number >> 8) & 0xff) as u8,
                (number & 0xff) as u8,
                255,
            );
        }
    }
    match raw.to_ascii_lowercase().as_str() {
        "black" => BLACK,
        "white" => WHITE,
        "red" => RED,
        "green" => GREEN,
        "blue" => BLUE,
        "yellow" => YELLOW,
        "transparent" => Color::new(0.0, 0.0, 0.0, 0.0),
        _ => WHITE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::script_runtime::ScriptRuntimeConfig;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEST_ID: AtomicU64 = AtomicU64::new(1);

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let id = NEXT_TEST_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "rust-engine-lua-sprite-{}-{id}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn sprite_properties_are_readable_immediately_inside_the_same_lua_callback() {
        let directory = TestDirectory::new();
        let script_path = directory.0.join("sprite_readback.lua");
        fs::write(
            &script_path,
            r#"
                makeLuaSprite('bg', nil, 0, 0)
                screenCenter('bg')
                center_y = getProperty('bg.y')
                setProperty('bg.y', getProperty('bg.y') + 200)
                final_y = getProperty('bg.y')
            "#,
        )
        .unwrap();

        let bridge = LuaPropertyBridge::default();
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        bridge.register_api(&mut manager);
        let api = LuaSpriteApi::default();
        api.register_api_with_property_bridge(&mut manager, bridge);
        assert!(manager.load_script(&script_path).unwrap());

        let script = &manager.scripts()[0];
        assert_eq!(
            script.get_global("center_y").unwrap(),
            ScriptValue::Number(359.5)
        );
        assert_eq!(
            script.get_global("final_y").unwrap(),
            ScriptValue::Number(559.5)
        );
    }

    #[test]
    fn psych_sprite_api_queues_creation_animation_blend_and_order_commands() {
        let directory = TestDirectory::new();
        let script_path = directory.0.join("sprites.lua");
        fs::write(
            &script_path,
            r#"
                makeLuaSprite('sky', 'background', 10, 20)
                addLuaSprite('sky', false)
                makeAnimatedLuaSprite('character', 'characters/bf', 30, 40)
                addLuaSprite('character', true)
                addAnimationByPrefix('character', 'idle', 'BF idle dance', 24, true)
                playAnim('character', 'idle', true, false, 2)
                setObjectCamera('character', 'camHUD')
                scaleObject('character', 0.5, 0.75)
                setScrollFactor('sky', 0.5, 0.25)
                setGraphicSize('sky', 320, 0, false)
                screenCenter('sky', 'x')
                sky_exists = luaSpriteExists('sky')
                missing_sprite = luaSpriteExists('missing')
                sky_blend = setBlendMode('sky', 'add')
                character_blend = setBlendMode('character', 'screen')
                unsupported_blend = setBlendMode('sky', 'darken')
                setObjectOrder('character', 0)
                sky_order = getObjectOrder('sky')
                character_order = getObjectOrder('character')
                missing_order = getObjectOrder('missing')
                grouped_order = getObjectOrder('sky', 'strumLineNotes')
                updateHitboxFromGroup('strumLineNotes', 0)
                updateHitbox('sky')
                addLuaSprite('missing')
                missing_add_order = getObjectOrder('missing')
                makeLuaSprite('notAdded', 'background', 0, 0)
                normal_blend = setBlendMode('notAdded')
                unadded_order = getObjectOrder('notAdded')
                setObjectOrder('notAdded', 0)
                setObjectOrder('character', 1, 'someGroup')
                makeGraphic('sky', 16, 8, 'FF00FF')
                removeLuaSprite('sky', false)
                load_graphic_ok = loadGraphic('sky', 'alternate-background')
                retained_after_remove = luaSpriteExists('sky')
                removeLuaSprite('character', true)
                destroyed_after_remove = not luaSpriteExists('character')
            "#,
        )
        .unwrap();

        let api = LuaSpriteApi::default();
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        api.register_api(&mut manager);
        assert!(manager.load_script(&script_path).unwrap());

        let script = &manager.scripts()[0];
        assert_eq!(
            script.get_global("sky_exists").unwrap(),
            ScriptValue::Boolean(true)
        );
        assert_eq!(
            script.get_global("missing_sprite").unwrap(),
            ScriptValue::Boolean(false)
        );
        assert_eq!(
            script.get_global("sky_blend").unwrap(),
            ScriptValue::Boolean(true)
        );
        assert_eq!(
            script.get_global("character_blend").unwrap(),
            ScriptValue::Boolean(true)
        );
        assert_eq!(
            script.get_global("unsupported_blend").unwrap(),
            ScriptValue::Boolean(false)
        );
        assert_eq!(
            script.get_global("sky_order").unwrap(),
            ScriptValue::Integer(1)
        );
        assert_eq!(
            script.get_global("character_order").unwrap(),
            ScriptValue::Integer(0)
        );
        assert_eq!(
            script.get_global("missing_order").unwrap(),
            ScriptValue::Integer(-1)
        );
        assert_eq!(
            script.get_global("grouped_order").unwrap(),
            ScriptValue::Integer(-1)
        );
        assert_eq!(
            script.get_global("unadded_order").unwrap(),
            ScriptValue::Integer(-1)
        );
        assert_eq!(
            script.get_global("missing_add_order").unwrap(),
            ScriptValue::Integer(-1)
        );
        assert_eq!(
            script.get_global("normal_blend").unwrap(),
            ScriptValue::Boolean(true)
        );
        assert_eq!(
            script.get_global("load_graphic_ok").unwrap(),
            ScriptValue::Boolean(true)
        );
        assert_eq!(
            script.get_global("retained_after_remove").unwrap(),
            ScriptValue::Boolean(true)
        );
        assert_eq!(
            script.get_global("destroyed_after_remove").unwrap(),
            ScriptValue::Boolean(true)
        );

        let commands = api.take_commands();
        assert_eq!(commands.len(), 20);
        assert!(matches!(
            commands.first(),
            Some(LuaSpriteCommand::Make {
                tag,
                image: Some(image),
                x,
                y,
                animated: false,
            }) if tag == "sky" && image == "background" && *x == 10.0 && *y == 20.0
        ));
        assert!(matches!(
            commands.get(2),
            Some(LuaSpriteCommand::Make { tag, animated: true, .. }) if tag == "character"
        ));
        assert!(matches!(
            commands.get(4),
            Some(LuaSpriteCommand::AddAnimation { tag, name, prefix, framerate, looped: true })
                if tag == "character" && name == "idle" && prefix == "BF idle dance" && *framerate == 24.0
        ));
        assert!(matches!(
            commands.get(6),
            Some(LuaSpriteCommand::SetCamera { tag, camera })
                if tag == "character" && camera == "camHUD"
        ));
        assert!(matches!(
            commands.get(8),
            Some(LuaSpriteCommand::SetScrollFactor { tag, x, y })
                if tag == "sky" && *x == 0.5 && *y == 0.25
        ));
        assert!(matches!(
            commands.get(9),
            Some(LuaSpriteCommand::SetGraphicSize { tag, width, height, update_hitbox })
                if tag == "sky" && *width == 320.0 && *height == 0.0 && !update_hitbox
        ));
        assert!(matches!(
            commands.get(10),
            Some(LuaSpriteCommand::ScreenCenter { tag, axes })
                if tag == "sky" && axes == "x"
        ));
        assert!(matches!(
            commands.get(11),
            Some(LuaSpriteCommand::SetBlendMode { tag, mode })
                if tag == "sky" && mode == "add"
        ));
        assert!(matches!(
            commands.get(12),
            Some(LuaSpriteCommand::SetBlendMode { tag, mode })
                if tag == "character" && mode == "screen"
        ));
        assert!(matches!(
            commands.get(13),
            Some(LuaSpriteCommand::SetOrder { tag, position })
                if tag == "character" && *position == 0
        ));
        assert!(matches!(
            commands.get(14),
            Some(LuaSpriteCommand::Make { tag, image: Some(image), animated: false, .. })
                if tag == "notAdded" && image == "background"
        ));
        assert!(matches!(
            commands.get(15),
            Some(LuaSpriteCommand::SetBlendMode { tag, mode })
                if tag == "notAdded" && mode == "normal"
        ));
        assert!(matches!(
            commands.get(16),
            Some(LuaSpriteCommand::MakeGraphic { tag, width: 16, height: 8, color })
                if tag == "sky" && color == "FF00FF"
        ));
        assert!(matches!(
            commands.get(17),
            Some(LuaSpriteCommand::Remove { tag, destroy: false }) if tag == "sky"
        ));
        assert!(matches!(
            commands.get(18),
            Some(LuaSpriteCommand::LoadGraphic { tag, image: Some(image), animated: false, grid_x: 0, grid_y: 0 })
                if tag == "sky" && image == "alternate-background"
        ));
        assert!(matches!(
            commands.get(19),
            Some(LuaSpriteCommand::Remove { tag, destroy: true }) if tag == "character"
        ));
    }

    #[test]
    fn flx_animate_lua_api_queues_atlas_and_symbol_animations() {
        let directory = TestDirectory::new();
        let script_path = directory.0.join("flx_animate.lua");
        fs::write(
            &script_path,
            r#"
                makeFlxAnimateSprite('cut.scene', -10, 20, 'cutscene/main')
                loadAnimateAtlas('cutscene', 'cutscene/other')
                animate_ok = addAnimationBySymbol('cutscene', 'idle', 'main', 30, true)
                indices_ok = addAnimationBySymbolIndices('cutscene', 'walk', 'main', {0, 2, 4}, 12, false, 5, 6)
                missing_ok = addAnimationBySymbol('missing', 'idle', 'main')
                exists = luaSpriteExists('cutscene')
            "#,
        )
        .unwrap();

        let api = LuaSpriteApi::default();
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        api.register_api(&mut manager);
        assert!(manager.load_script(&script_path).unwrap());

        let script = &manager.scripts()[0];
        for name in ["animate_ok", "indices_ok", "exists"] {
            assert_eq!(
                script.get_global(name).unwrap(),
                ScriptValue::Boolean(true),
                "{name} should be true"
            );
        }
        assert_eq!(
            script.get_global("missing_ok").unwrap(),
            ScriptValue::Boolean(false)
        );

        let commands = api.take_commands();
        assert_eq!(commands.len(), 5);
        assert!(matches!(
            commands.first(),
            Some(LuaSpriteCommand::MakeFlxAnimate { tag, x, y })
                if tag == "cutscene" && *x == -10.0 && *y == 20.0
        ));
        assert!(matches!(
            commands.get(1),
            Some(LuaSpriteCommand::LoadAnimateAtlas { tag, folder })
                if tag == "cutscene" && folder == "cutscene/main"
        ));
        assert!(matches!(
            commands.get(2),
            Some(LuaSpriteCommand::LoadAnimateAtlas { tag, folder })
                if tag == "cutscene" && folder == "cutscene/other"
        ));
        assert!(matches!(
            commands.get(3),
            Some(LuaSpriteCommand::AddAnimationBySymbol {
                tag,
                name,
                symbol,
                framerate,
                looped: true,
                mat_x: 0.0,
                mat_y: 0.0,
            }) if tag == "cutscene" && name == "idle" && symbol == "main" && *framerate == 30.0
        ));
        assert!(matches!(
            commands.get(4),
            Some(LuaSpriteCommand::AddAnimationBySymbolIndices {
                tag,
                name,
                symbol,
                indices,
                framerate,
                looped: false,
                mat_x: 5.0,
                mat_y: 6.0,
            }) if tag == "cutscene"
                && name == "walk"
                && symbol == "main"
                && indices == &[0, 2, 4]
                && *framerate == 12.0
        ));
    }

    #[test]
    fn deprecated_sprite_aliases_and_frame_list_animations_queue_commands() {
        let directory = TestDirectory::new();
        let script_path = directory.0.join("sprite_aliases.lua");
        fs::write(
            &script_path,
            r#"
                makeAnimatedLuaSprite('sheet', 'characters/bf', 0, 0)
                addAnimation('sheet', 'custom', {2, 0, 1}, 12, false)
                addAnimationByIndices('sheet', 'walk', 'BF idle dance', '1,3', 30)
                addAnimationByIndicesLoop('sheet', 'loop', 'BF idle dance', '0,1')
                luaSpriteAddAnimationByPrefix('sheet', 'prefix', 'BF idle dance', 12, true)
                luaSpritePlayAnimation('sheet', 'custom', true)
                luaSpriteMakeGraphic('sheet', 8, 8, '00FF00')
                scale_ok = scaleLuaSprite('sheet', 2, 3)
                scroll_ok = setLuaSpriteScrollFactor('sheet', 0.5, 0)
                setLuaSpriteCamera('sheet', 'hud')
            "#,
        )
        .unwrap();

        let bridge = LuaPropertyBridge::default();
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        bridge.register_api(&mut manager);
        let api = LuaSpriteApi::default();
        api.register_api_with_property_bridge(&mut manager, bridge);
        assert!(manager.load_script(&script_path).unwrap());

        let script = &manager.scripts()[0];
        assert_eq!(
            script.get_global("scale_ok").unwrap(),
            ScriptValue::Boolean(true)
        );
        assert_eq!(
            script.get_global("scroll_ok").unwrap(),
            ScriptValue::Boolean(true)
        );

        let commands = api.take_commands();
        assert_eq!(commands.len(), 10);
        assert!(matches!(
            commands.get(1),
            Some(LuaSpriteCommand::AddAnimationFrames {
                tag,
                name,
                frames,
                framerate,
                looped: false,
            }) if tag == "sheet" && name == "custom" && frames == &vec![2, 0, 1] && *framerate == 12.0
        ));
        assert!(matches!(
            commands.get(2),
            Some(LuaSpriteCommand::AddAnimationIndices {
                tag,
                name,
                prefix,
                indices,
                framerate,
                looped: false,
            }) if tag == "sheet"
                && name == "walk"
                && prefix == "BF idle dance"
                && indices == &vec![1, 3]
                && *framerate == 30.0
        ));
        assert!(matches!(
            commands.get(3),
            Some(LuaSpriteCommand::AddAnimationIndices {
                name,
                looped: true,
                framerate,
                ..
            }) if name == "loop" && *framerate == 24.0
        ));
        assert!(matches!(
            commands.get(4),
            Some(LuaSpriteCommand::AddAnimation { name, looped: true, framerate, .. })
                if name == "prefix" && *framerate == 12.0
        ));
        assert!(matches!(
            commands.get(5),
            Some(LuaSpriteCommand::PlayAnimation { name, force: true, .. })
                if name == "custom"
        ));
        assert!(matches!(
            commands.get(6),
            Some(LuaSpriteCommand::MakeGraphic { width: 8, height: 8, color, .. })
                if color == "00FF00"
        ));
        assert!(matches!(
            commands.get(7),
            Some(LuaSpriteCommand::Scale { x, y, .. }) if *x == 2.0 && *y == 3.0
        ));
        assert!(matches!(
            commands.get(8),
            Some(LuaSpriteCommand::SetScrollFactor { x, y, .. }) if *x == 0.5 && *y == 0.0
        ));
        assert!(matches!(
            commands.get(9),
            Some(LuaSpriteCommand::SetCamera { camera, .. }) if camera == "hud"
        ));
    }

    #[test]
    fn load_frames_and_multi_frames_follow_psych_signatures() {
        let directory = TestDirectory::new();
        let script_path = directory.0.join("sprite_frames.lua");
        fs::write(
            &script_path,
            r#"
                makeLuaSprite('sheet', 'characters/bf', 0, 0)
                grid_ok = loadGraphic('sheet', 'characters/bf', 32, 48)
                frames_ok = loadFrames('sheet', 'characters/bf', 'sparrow')
                multi_ok = loadMultipleFrames('sheet', {'characters/bf', 'characters/gf'})
                empty_ok = loadMultipleFrames('sheet', {})
                missing_ok = loadFrames('missing', 'characters/bf')
            "#,
        )
        .unwrap();

        let api = LuaSpriteApi::default();
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        api.register_api(&mut manager);
        assert!(manager.load_script(&script_path).unwrap());

        let script = &manager.scripts()[0];
        for name in ["grid_ok", "frames_ok", "multi_ok"] {
            assert_eq!(
                script.get_global(name).unwrap(),
                ScriptValue::Boolean(true),
                "{name}"
            );
        }
        for name in ["empty_ok", "missing_ok"] {
            assert_eq!(
                script.get_global(name).unwrap(),
                ScriptValue::Boolean(false),
                "{name}"
            );
        }

        let commands = api.take_commands();
        assert_eq!(commands.len(), 4);
        assert!(matches!(
            commands.get(1),
            Some(LuaSpriteCommand::LoadGraphic {
                tag,
                image: Some(image),
                animated: true,
                grid_x: 32,
                grid_y: 48,
            }) if tag == "sheet" && image == "characters/bf"
        ));
        assert!(matches!(
            commands.get(2),
            Some(LuaSpriteCommand::LoadFrames { tag, image, sprite_type })
                if tag == "sheet" && image == "characters/bf" && sprite_type == "sparrow"
        ));
        assert!(matches!(
            commands.get(3),
            Some(LuaSpriteCommand::LoadMultipleFrames { tag, images })
                if tag == "sheet"
                    && images == &vec![
                        "characters/bf".to_string(),
                        "characters/gf".to_string()
                    ]
        ));
    }

    #[test]
    fn sprite_asset_paths_are_relative_and_normalized() {
        let red = script_color(&ScriptValue::Integer(0xFFFF0000_u32 as i64)).unwrap();
        assert_eq!(color_to_argb(red), 0xFFFF0000);
        assert_eq!(
            script_color(&ScriptValue::Integer(0xFF00FF00_u32 as i64)),
            Some(Color::from_rgba(0, 255, 0, 255))
        );
        assert_eq!(
            sprite_image_path("characters/bf").unwrap(),
            "assets/images/characters/bf.png"
        );
        assert_eq!(
            sprite_image_path("images/shared/icon.png").unwrap(),
            "assets/images/shared/icon.png"
        );
        assert_eq!(
            sprite_image_path("assets/images/custom/thing.png").unwrap(),
            "assets/images/custom/thing.png"
        );
        assert!(sprite_image_path("../outside.png").is_err());
        assert!(sprite_image_path("C:/outside.png").is_err());
        assert!(sprite_image_path("/outside.png").is_err());
    }
}
