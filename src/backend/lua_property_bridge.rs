//! Safe, deferred access from Psych Lua scripts to PlayState properties.
//!
//! Lua callbacks run in isolated VMs. This bridge exposes per-frame snapshots
//! for reads and queues writes so PlayState is only mutated after a callback
//! has returned to Rust.

use crate::backend::script_runtime::{ScriptManager, ScriptValue};
use crate::canvas::{CANVAS_HEIGHT, CANVAS_WIDTH, canvas_mouse_position};
use macroquad::prelude::Image;
use mlua::{Lua, Value, Variadic};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug)]
pub struct LuaPropertyWrite {
    /// Direct paths use e.g. "health"; group paths use "notes[0].alpha".
    pub path: String,
    pub value: ScriptValue,
}

/// A Psych `callMethod(target.method, args)` call queued while Lua runs.
/// PlayState applies it after the callback so scripts never mutate Rust
/// objects directly.
#[derive(Clone, Debug, PartialEq)]
pub struct LuaMethodCall {
    pub target: String,
    pub method: String,
    pub args: Vec<ScriptValue>,
}

pub type LuaPropertyGroup = Vec<HashMap<String, ScriptValue>>;

#[derive(Default)]
struct LuaPropertyBridgeState {
    properties: HashMap<String, ScriptValue>,
    /// Read-your-writes mirror for Lua-created sprites. These values exist
    /// while a callback is running, before PlayState drains GPU sprite commands.
    lua_sprite_properties: HashMap<String, ScriptValue>,
    lua_sprite_dimensions: HashMap<String, (f32, f32)>,
    /// Original image path and solid fill color for getPixelColor.
    lua_sprite_images: HashMap<String, String>,
    lua_sprite_solid_colors: HashMap<String, i64>,
    groups: HashMap<String, LuaPropertyGroup>,
    pending_writes: Vec<LuaPropertyWrite>,
    pending_method_calls: Vec<LuaMethodCall>,
    requested_group_indices: HashMap<String, HashSet<usize>>,
}

#[derive(Clone, Default)]
pub struct LuaPropertyBridge {
    state: Arc<Mutex<LuaPropertyBridgeState>>,
}

impl LuaPropertyBridge {
    /// Registers property and group APIs before each script's source runs.
    pub fn register_api(&self, manager: &mut ScriptManager) {
        let shared = Arc::clone(&self.state);
        manager.register_api(move |lua: &Lua| {
            let get_shared = Arc::clone(&shared);
            let get_property = lua.create_function(move |lua, path: String| {
                let state = get_shared.lock().map_err(|_| {
                    mlua::Error::RuntimeError("Lua property bridge lock poisoned".into())
                })?;
                let value = read_state_value_owned(&state, &path).unwrap_or(ScriptValue::Nil);
                value.into_lua_value(lua)
            })?;
            lua.globals().set("getProperty", get_property)?;

            // Deprecated tag-scoped aliases from DeprecatedFunctions.hx.
            let get_sprite_shared = Arc::clone(&shared);
            lua.globals().set(
                "getPropertyLuaSprite",
                lua.create_function(move |lua, (tag, variable): (String, String)| {
                    let tag = tag.replace('.', "");
                    let state = get_sprite_shared.lock().map_err(|_| {
                        mlua::Error::RuntimeError("Lua property bridge lock poisoned".into())
                    })?;
                    if !state.lua_sprite_dimensions.contains_key(&tag) {
                        return Ok(Value::Nil);
                    }
                    let path = format!("{tag}.{variable}");
                    let value = read_state_value_owned(&state, &path).unwrap_or(ScriptValue::Nil);
                    value.into_lua_value(lua)
                })?,
            )?;

            let set_sprite_shared = Arc::clone(&shared);
            lua.globals().set(
                "setPropertyLuaSprite",
                lua.create_function(
                    move |_lua, (tag, variable, value): (String, String, Value)| {
                        let tag = tag.replace('.', "");
                        let path = format!("{tag}.{variable}");
                        let value = ScriptValue::from_lua_value(value);
                        let mut state = set_sprite_shared.lock().map_err(|_| {
                            mlua::Error::RuntimeError("Lua property bridge lock poisoned".into())
                        })?;
                        if !state.lua_sprite_dimensions.contains_key(&tag) {
                            return Ok(false);
                        }
                        state.properties.insert(path.clone(), value.clone());
                        state
                            .lua_sprite_properties
                            .insert(path.clone(), value.clone());
                        state.pending_writes.push(LuaPropertyWrite { path, value });
                        Ok(true)
                    },
                )?,
            )?;

            // FlxObject.getMidpoint: x/y + width/height * 0.5.
            for (name, horizontal) in [("getMidpointX", true), ("getMidpointY", false)] {
                let midpoint_shared = Arc::clone(&shared);
                lua.globals().set(
                    name,
                    lua.create_function(move |_lua, variable: String| {
                        let state = midpoint_shared.lock().map_err(|_| {
                            mlua::Error::RuntimeError("Lua property bridge lock poisoned".into())
                        })?;
                        let (position_path, size_property) = if horizontal {
                            ("x", "width")
                        } else {
                            ("y", "height")
                        };
                        let Some(position) = object_numeric_value(&state, &variable, position_path)
                        else {
                            return Ok(0.0);
                        };
                        let size =
                            object_numeric_value(&state, &variable, size_property).unwrap_or(0.0);
                        Ok(position + size * 0.5)
                    })?,
                )?;
            }

            // FlxSprite.getGraphicMidpoint includes the render offset.
            for (name, horizontal) in [
                ("getGraphicMidpointX", true),
                ("getGraphicMidpointY", false),
            ] {
                let midpoint_shared = Arc::clone(&shared);
                lua.globals().set(
                    name,
                    lua.create_function(move |_lua, variable: String| {
                        let state = midpoint_shared.lock().map_err(|_| {
                            mlua::Error::RuntimeError("Lua property bridge lock poisoned".into())
                        })?;
                        let (position_path, size_property, offset_property) = if horizontal {
                            ("x", "width", "offset.x")
                        } else {
                            ("y", "height", "offset.y")
                        };
                        let Some(position) = object_numeric_value(&state, &variable, position_path)
                        else {
                            return Ok(0.0);
                        };
                        let size =
                            object_numeric_value(&state, &variable, size_property).unwrap_or(0.0);
                        let offset =
                            object_numeric_value(&state, &variable, offset_property).unwrap_or(0.0);
                        Ok(position - offset + size * 0.5)
                    })?,
                )?;
            }

            // FlxObject.getScreenPosition subtracts camera scroll * scrollFactor.
            for (name, horizontal) in [("getScreenPositionX", true), ("getScreenPositionY", false)]
            {
                let screen_shared = Arc::clone(&shared);
                lua.globals().set(
                    name,
                    lua.create_function(
                        move |_lua, (variable, camera): (String, Option<String>)| {
                            let state = screen_shared.lock().map_err(|_| {
                                mlua::Error::RuntimeError(
                                    "Lua property bridge lock poisoned".into(),
                                )
                            })?;
                            let (position_path, factor_path, scroll_path) = if horizontal {
                                ("x", "scrollFactor.x", "camGame.scroll.x")
                            } else {
                                ("y", "scrollFactor.y", "camGame.scroll.y")
                            };
                            let Some(position) =
                                object_numeric_value(&state, &variable, position_path)
                            else {
                                return Ok(0.0);
                            };
                            let factor =
                                object_numeric_value(&state, &variable, factor_path).unwrap_or(1.0);
                            let camera = camera.unwrap_or_else(|| "game".to_string());
                            let is_hud = matches!(
                                camera.trim().to_ascii_lowercase().as_str(),
                                "hud" | "camhud"
                            );
                            let scroll = if is_hud {
                                0.0
                            } else {
                                read_state_number(&state, scroll_path).unwrap_or(0.0)
                            };
                            Ok(position - scroll * factor)
                        },
                    )?,
                )?;
            }

            let overlap_shared = Arc::clone(&shared);
            lua.globals().set(
                "objectsOverlap",
                lua.create_function(move |_lua, (first, second): (String, String)| {
                    let state = overlap_shared.lock().map_err(|_| {
                        mlua::Error::RuntimeError("Lua property bridge lock poisoned".into())
                    })?;
                    let (Some(a), Some(b)) =
                        (object_rect(&state, &first), object_rect(&state, &second))
                    else {
                        return Ok(false);
                    };
                    Ok(a.0 < b.0 + b.2 && a.0 + a.2 > b.0 && a.1 < b.1 + b.3 && a.1 + a.3 > b.1)
                })?,
            )?;

            // Psych's getPixelColor samples the source bitmap, so it only
            // applies to Lua sprites whose original image is known.
            let pixel_shared = Arc::clone(&shared);
            lua.globals().set(
                "getPixelColor",
                lua.create_function(
                    move |_lua, (object, x, y): (String, i64, i64)| -> mlua::Result<i64> {
                        if x < 0 || y < 0 {
                            return Ok(0);
                        }
                        let tag = object
                            .split('.')
                            .next()
                            .unwrap_or(object.as_str())
                            .replace('.', "");
                        let (image, solid) = {
                            let state = pixel_shared.lock().map_err(|_| {
                                mlua::Error::RuntimeError(
                                    "Lua property bridge lock poisoned".into(),
                                )
                            })?;
                            if !state.lua_sprite_dimensions.contains_key(&tag) {
                                return Ok(0);
                            }
                            (
                                state.lua_sprite_images.get(&tag).cloned(),
                                state.lua_sprite_solid_colors.get(&tag).copied(),
                            )
                        };
                        if let Some(color) = solid {
                            return Ok(color);
                        }
                        let Some(image) = image else {
                            return Ok(0);
                        };
                        let Ok(bytes) = crate::backend::mod_support::read_asset_bytes(&image)
                        else {
                            return Ok(0);
                        };
                        if bytes.len() > 16 * 1024 * 1024 {
                            return Ok(0);
                        }
                        let Ok(decoded) = Image::from_file_with_format(&bytes, None) else {
                            return Ok(0);
                        };
                        let (x, y) = (x as u32, y as u32);
                        if x >= decoded.width as u32 || y >= decoded.height as u32 {
                            return Ok(0);
                        }
                        let color = decoded.get_pixel(x, y);
                        let argb = ((color.a * 255.0).round() as u32) << 24
                            | ((color.r * 255.0).round() as u32) << 16
                            | ((color.g * 255.0).round() as u32) << 8
                            | (color.b * 255.0).round() as u32;
                        Ok(argb as i32 as i64)
                    },
                )?,
            )?;

            // Psych class access is intentionally allow-listed: Lua mods can read
            // the timing/preferences values they expect without exposing Rust internals.
            let class_get_shared = Arc::clone(&shared);
            lua.globals().set(
                "getPropertyFromClass",
                lua.create_function(move |lua, (class, variable): (String, String)| {
                    let path = class_property_path(&class, &variable);
                    let value = path
                        .and_then(|path| {
                            class_get_shared
                                .lock()
                                .ok()
                                .and_then(|state| state.properties.get(path).cloned())
                        })
                        .unwrap_or(ScriptValue::Nil);
                    value.into_lua_value(lua)
                })?,
            )?;

            let class_set_shared = Arc::clone(&shared);
            lua.globals().set(
                "setPropertyFromClass",
                lua.create_function(
                    move |_lua, (class, variable, value): (String, String, Value)| {
                        let Some(path) = class_property_path(&class, &variable) else {
                            return Ok(false);
                        };
                        let value = ScriptValue::from_lua_value(value);
                        let mut state = class_set_shared.lock().map_err(|_| {
                            mlua::Error::RuntimeError("Lua property bridge lock poisoned".into())
                        })?;
                        state.properties.insert(path.to_string(), value.clone());
                        state.pending_writes.push(LuaPropertyWrite {
                            path: path.to_string(),
                            value,
                        });
                        Ok(true)
                    },
                )?,
            )?;

            let song_position_shared = Arc::clone(&shared);
            lua.globals().set(
                "getSongPosition",
                lua.create_function(move |_lua, ()| {
                    Ok(read_numeric_property(&song_position_shared, "songPosition").unwrap_or(0.0))
                })?,
            )?;

            // Character group positions match Psych's boyfriendGroup/dadGroup/gfGroup.
            let character_get_shared = Arc::clone(&shared);
            lua.globals().set(
                "getCharacterX",
                lua.create_function(move |lua, role: String| {
                    let path = character_group_path(&role, "x");
                    let value = character_get_shared
                        .lock()
                        .map_err(|_| {
                            mlua::Error::RuntimeError("Lua property bridge lock poisoned".into())
                        })?
                        .properties
                        .get(&path)
                        .cloned()
                        .unwrap_or(ScriptValue::Nil);
                    value.into_lua_value(lua)
                })?,
            )?;

            let character_get_shared = Arc::clone(&shared);
            lua.globals().set(
                "getCharacterY",
                lua.create_function(move |lua, role: String| {
                    let path = character_group_path(&role, "y");
                    let value = character_get_shared
                        .lock()
                        .map_err(|_| {
                            mlua::Error::RuntimeError("Lua property bridge lock poisoned".into())
                        })?
                        .properties
                        .get(&path)
                        .cloned()
                        .unwrap_or(ScriptValue::Nil);
                    value.into_lua_value(lua)
                })?,
            )?;

            let character_set_shared = Arc::clone(&shared);
            lua.globals().set(
                "setCharacterX",
                lua.create_function(move |_lua, (role, value): (String, f64)| {
                    queue_numeric_property(
                        &character_set_shared,
                        character_group_path(&role, "x"),
                        value,
                    )
                })?,
            )?;

            let character_set_shared = Arc::clone(&shared);
            lua.globals().set(
                "setCharacterY",
                lua.create_function(move |_lua, (role, value): (String, f64)| {
                    queue_numeric_property(
                        &character_set_shared,
                        character_group_path(&role, "y"),
                        value,
                    )
                })?,
            )?;

            // Camera position helpers use the same snapshot/write queue as setProperty.
            let camera_get_shared = Arc::clone(&shared);
            lua.globals().set(
                "getCameraScrollX",
                lua.create_function(move |_lua, ()| {
                    Ok(
                        read_numeric_property(&camera_get_shared, "camGame.scroll.x")
                            .unwrap_or(0.0)
                            + (CANVAS_WIDTH * 0.5) as f64,
                    )
                })?,
            )?;
            let camera_get_shared = Arc::clone(&shared);
            lua.globals().set(
                "getCameraScrollY",
                lua.create_function(move |_lua, ()| {
                    Ok(
                        read_numeric_property(&camera_get_shared, "camGame.scroll.y")
                            .unwrap_or(0.0)
                            + (CANVAS_HEIGHT * 0.5) as f64,
                    )
                })?,
            )?;
            let camera_get_shared = Arc::clone(&shared);
            lua.globals().set(
                "getCameraFollowX",
                lua.create_function(move |_lua, ()| {
                    Ok(read_numeric_property(&camera_get_shared, "camFollow.x").unwrap_or(0.0))
                })?,
            )?;
            let camera_get_shared = Arc::clone(&shared);
            lua.globals().set(
                "getCameraFollowY",
                lua.create_function(move |_lua, ()| {
                    Ok(read_numeric_property(&camera_get_shared, "camFollow.y").unwrap_or(0.0))
                })?,
            )?;

            // Psych delegates getMouseX/getMouseY to FlxPointer.getScreenPosition.
            // The window pointer is converted to the fixed canvas, then the
            // selected camera's offset/zoom is applied.
            for (name, horizontal) in [("getMouseX", true), ("getMouseY", false)] {
                let mouse_shared = Arc::clone(&shared);
                lua.globals().set(
                    name,
                    lua.create_function(move |_lua, camera: Option<String>| {
                        let (mouse_x, mouse_y) = canvas_mouse_position();
                        let camera = camera.unwrap_or_else(|| "game".to_string());
                        let camera = camera.trim().to_ascii_lowercase();
                        let is_hud = matches!(camera.as_str(), "hud" | "camhud");
                        let (offset_x, offset_y, zoom) = if is_hud {
                            (
                                read_numeric_property(&mouse_shared, "camHUD.x").unwrap_or(0.0),
                                read_numeric_property(&mouse_shared, "camHUD.y").unwrap_or(0.0),
                                read_numeric_property(&mouse_shared, "camHUD.zoom").unwrap_or(1.0),
                            )
                        } else {
                            (
                                read_numeric_property(&mouse_shared, "camGame.x").unwrap_or(0.0),
                                read_numeric_property(&mouse_shared, "camGame.y").unwrap_or(0.0),
                                read_numeric_property(&mouse_shared, "camGame.zoom").unwrap_or(1.0),
                            )
                        };
                        let zoom = zoom.max(0.0001);
                        // FlxCamera.initialZoom is 1.0 for the cameras created
                        // by Psych's PlayState.
                        let value = if horizontal {
                            (mouse_x as f64 - offset_x + 0.5 * (CANVAS_WIDTH as f64) * (zoom - 1.0))
                                / zoom
                        } else {
                            (mouse_y as f64 - offset_y
                                + 0.5 * (CANVAS_HEIGHT as f64) * (zoom - 1.0))
                                / zoom
                        };
                        Ok(value)
                    })?,
                )?;
            }

            let camera_set_shared = Arc::clone(&shared);
            lua.globals().set(
                "setCameraScroll",
                lua.create_function(move |_lua, (x, y): (f64, f64)| {
                    queue_numeric_property(
                        &camera_set_shared,
                        "camGame.scroll.x".into(),
                        x - (CANVAS_WIDTH * 0.5) as f64,
                    )?;
                    queue_numeric_property(
                        &camera_set_shared,
                        "camGame.scroll.y".into(),
                        y - (CANVAS_HEIGHT * 0.5) as f64,
                    )
                })?,
            )?;

            let camera_set_shared = Arc::clone(&shared);
            lua.globals().set(
                "setCameraFollowPoint",
                lua.create_function(move |_lua, (x, y): (f64, f64)| {
                    queue_numeric_property(&camera_set_shared, "camFollow.x".into(), x)?;
                    queue_numeric_property(&camera_set_shared, "camFollow.y".into(), y)
                })?,
            )?;

            let camera_add_shared = Arc::clone(&shared);
            lua.globals().set(
                "addCameraScroll",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let x = number_arg(&args, 0).unwrap_or(0.0);
                    let y = number_arg(&args, 1).unwrap_or(0.0);
                    let current_x = read_numeric_property(&camera_add_shared, "camGame.scroll.x")
                        .unwrap_or(0.0);
                    let current_y = read_numeric_property(&camera_add_shared, "camGame.scroll.y")
                        .unwrap_or(0.0);
                    queue_numeric_property(
                        &camera_add_shared,
                        "camGame.scroll.x".into(),
                        current_x + x,
                    )?;
                    queue_numeric_property(
                        &camera_add_shared,
                        "camGame.scroll.y".into(),
                        current_y + y,
                    )
                })?,
            )?;

            let camera_add_shared = Arc::clone(&shared);
            lua.globals().set(
                "addCameraFollowPoint",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let x = number_arg(&args, 0).unwrap_or(0.0);
                    let y = number_arg(&args, 1).unwrap_or(0.0);
                    let current_x =
                        read_numeric_property(&camera_add_shared, "camFollow.x").unwrap_or(0.0);
                    let current_y =
                        read_numeric_property(&camera_add_shared, "camFollow.y").unwrap_or(0.0);
                    queue_numeric_property(
                        &camera_add_shared,
                        "camFollow.x".into(),
                        current_x + x,
                    )?;
                    queue_numeric_property(&camera_add_shared, "camFollow.y".into(), current_y + y)
                })?,
            )?;

            // Psych score/health helpers update the live property snapshot immediately.
            register_score_helpers(lua, &shared)?;

            let set_shared = Arc::clone(&shared);
            let set_property =
                lua.create_function(move |_lua, (path, value): (String, Value)| {
                    if path.trim().is_empty() {
                        return Err(mlua::Error::RuntimeError(
                            "setProperty requires a non-empty property path".into(),
                        ));
                    }

                    let value = ScriptValue::from_lua_value(value);
                    let mut state = set_shared.lock().map_err(|_| {
                        mlua::Error::RuntimeError("Lua property bridge lock poisoned".into())
                    })?;
                    state.properties.insert(path.clone(), value.clone());
                    if state.lua_sprite_properties.contains_key(&path) {
                        state
                            .lua_sprite_properties
                            .insert(path.clone(), value.clone());
                    }
                    state.pending_writes.push(LuaPropertyWrite { path, value });
                    Ok(())
                })?;
            lua.globals().set("setProperty", set_property)?;

            let call_shared = Arc::clone(&shared);
            let call_method =
                lua.create_function(move |_lua, (path, args): (String, Option<Value>)| {
                    let Some((target, method)) = split_method_path(&path) else {
                        return Ok(Value::Nil);
                    };
                    let mut state = call_shared.lock().map_err(|_| {
                        mlua::Error::RuntimeError("Lua property bridge lock poisoned".into())
                    })?;
                    if state.pending_method_calls.len() < 256 {
                        state.pending_method_calls.push(LuaMethodCall {
                            target,
                            method,
                            args: method_args(args),
                        });
                    }
                    Ok(Value::Nil)
                })?;
            lua.globals().set("callMethod", call_method)?;

            let get_group_shared = Arc::clone(&shared);
            let get_group = lua.create_function(
                move |lua, (group, index, property): (String, usize, String)| {
                    let group = normalize_group_name(&group);
                    let value = {
                        let mut state = get_group_shared.lock().map_err(|_| {
                            mlua::Error::RuntimeError("Lua property bridge lock poisoned".into())
                        })?;
                        let note_property_is_static = matches!(
                            property.as_str(),
                            "strumTime"
                                | "noteData"
                                | "mustPress"
                                | "sustainLength"
                                | "noteType"
                                | "animSuffix"
                                | "gfNote"
                                | "noAnimation"
                                | "noMissAnimation"
                                | "hitCausesMiss"
                                | "ignoreNote"
                                | "lowPriority"
                                | "hitHealth"
                                | "missHealth"
                                | "sustainMissHealth"
                                | "noteSplashDisabled"
                                | "isSustainNote"
                        );
                        if group == "strumLineNotes" || group == "notes" && !note_property_is_static
                        {
                            state
                                .requested_group_indices
                                .entry(group.to_string())
                                .or_default()
                                .insert(index);
                        }
                        state
                            .groups
                            .get(group)
                            .and_then(|items| items.get(index))
                            .and_then(|item| item.get(&property))
                            .cloned()
                            .unwrap_or(ScriptValue::Nil)
                    };
                    value.into_lua_value(lua)
                },
            )?;
            lua.globals().set("getPropertyFromGroup", get_group)?;

            let set_group_shared = Arc::clone(&shared);
            let set_group = lua.create_function(
                move |_lua, (group, index, property, value): (String, usize, String, Value)| {
                    let group = normalize_group_name(&group);
                    if !matches!(
                        group,
                        "notes" | "strumLineNotes" | "playerStrums" | "opponentStrums"
                    ) || property.trim().is_empty()
                    {
                        return Ok(());
                    }

                    let value = ScriptValue::from_lua_value(value);
                    let mut state = set_group_shared.lock().map_err(|_| {
                        mlua::Error::RuntimeError("Lua property bridge lock poisoned".into())
                    })?;
                    state
                        .requested_group_indices
                        .entry(group.to_string())
                        .or_default()
                        .insert(index);
                    if let Some(item) = state
                        .groups
                        .get_mut(group)
                        .and_then(|items| items.get_mut(index))
                    {
                        item.insert(property.clone(), value.clone());
                        let path = format!("{group}[{index}].{property}");
                        state.pending_writes.push(LuaPropertyWrite { path, value });
                    }
                    Ok(())
                },
            )?;
            lua.globals().set("setPropertyFromGroup", set_group)?;

            Ok(())
        });
    }

    /// Creates an immediately readable property mirror for a pending Lua sprite.
    /// The GPU-backed sprite itself is still created after the Lua callback returns.
    pub fn seed_lua_sprite(&self, tag: &str, x: f32, y: f32, width: f32, height: f32) {
        if let Ok(mut state) = self.state.lock() {
            let prefix = format!("{tag}.");
            state
                .lua_sprite_properties
                .retain(|path, _| !path.starts_with(&prefix));
            state
                .lua_sprite_dimensions
                .insert(tag.to_string(), (width.max(1.0), height.max(1.0)));
            for (property, value) in [
                ("x", ScriptValue::Number(x as f64)),
                ("y", ScriptValue::Number(y as f64)),
                ("alpha", ScriptValue::Number(1.0)),
                ("angle", ScriptValue::Number(0.0)),
                ("visible", ScriptValue::Boolean(true)),
                ("active", ScriptValue::Boolean(true)),
                ("scale.x", ScriptValue::Number(1.0)),
                ("scale.y", ScriptValue::Number(1.0)),
                ("scrollFactor.x", ScriptValue::Number(1.0)),
                ("scrollFactor.y", ScriptValue::Number(1.0)),
                ("offset.x", ScriptValue::Number(0.0)),
                ("offset.y", ScriptValue::Number(0.0)),
            ] {
                state
                    .lua_sprite_properties
                    .insert(format!("{tag}.{property}"), value);
            }
        }
    }

    /// Creates the immediately readable properties of a pending Lua text.
    /// `makeLuaText` queues the real object until the callback returns, but
    /// scripts often read its width in the same callback (for example to align a
    /// skip label before its first frame).
    pub fn seed_lua_text(&self, tag: &str, text: &str, x: f32, y: f32, width: f32) {
        if let Ok(mut state) = self.state.lock() {
            for (property, value) in [
                ("x", ScriptValue::Number(x as f64)),
                ("y", ScriptValue::Number(y as f64)),
                ("width", ScriptValue::Number(width.max(0.0) as f64)),
                ("height", ScriptValue::Number(0.0)),
                ("alpha", ScriptValue::Number(1.0)),
                ("visible", ScriptValue::Boolean(true)),
                ("size", ScriptValue::Integer(16)),
                ("text", ScriptValue::String(text.to_string())),
            ] {
                state.properties.insert(format!("{tag}.{property}"), value);
            }
        }
    }

    pub fn set_lua_text_width(&self, tag: &str, width: f32) {
        if let Ok(mut state) = self.state.lock() {
            state
                .properties
                .insert(format!("{tag}.width"), ScriptValue::Number(width as f64));
        }
    }

    pub fn set_lua_text_string(&self, tag: &str, text: &str) {
        if let Ok(mut state) = self.state.lock() {
            state
                .properties
                .insert(format!("{tag}.text"), ScriptValue::String(text.to_string()));
        }
    }

    pub fn set_lua_text_size(&self, tag: &str, size: i64) {
        if let Ok(mut state) = self.state.lock() {
            state
                .properties
                .insert(format!("{tag}.size"), ScriptValue::Integer(size));
        }
    }

    /// Mirrors an immediate Lua-side property mutation until its queued command
    /// is applied to the real sprite after the callback finishes.
    pub fn set_lua_sprite_property(&self, tag: &str, property: &str, value: ScriptValue) {
        if let Ok(mut state) = self.state.lock() {
            if state.lua_sprite_dimensions.contains_key(tag) {
                state
                    .lua_sprite_properties
                    .insert(format!("{tag}.{property}"), value);
            }
        }
    }

    pub fn set_lua_sprite_scale(&self, tag: &str, x: f32, y: f32) {
        self.set_lua_sprite_property(tag, "scale.x", ScriptValue::Number(x as f64));
        self.set_lua_sprite_property(tag, "scale.y", ScriptValue::Number(y as f64));
    }

    pub fn set_lua_sprite_dimensions(&self, tag: &str, width: f32, height: f32) {
        if let Ok(mut state) = self.state.lock() {
            if let Some(dimensions) = state.lua_sprite_dimensions.get_mut(tag) {
                *dimensions = (width.max(1.0), height.max(1.0));
            }
        }
    }

    /// Records the source image backing a Lua sprite so getPixelColor can
    /// sample it synchronously while a script callback is running.
    pub fn set_lua_sprite_image(&self, tag: &str, image: Option<&str>) {
        if let Ok(mut state) = self.state.lock() {
            state.lua_sprite_solid_colors.remove(tag);
            match image {
                Some(image) => {
                    state
                        .lua_sprite_images
                        .insert(tag.to_string(), image.to_string());
                }
                None => {
                    state.lua_sprite_images.remove(tag);
                }
            }
        }
    }

    /// makeGraphic fills every pixel with the same ARGB color.
    pub fn set_lua_sprite_solid_color(&self, tag: &str, color: i64) {
        if let Ok(mut state) = self.state.lock() {
            state.lua_sprite_images.remove(tag);
            state.lua_sprite_solid_colors.insert(tag.to_string(), color);
        }
    }

    pub fn set_lua_sprite_graphic_size(&self, tag: &str, width: f32, height: f32) {
        if width <= 0.0 && height <= 0.0 {
            return;
        }
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        let Some((base_width, base_height)) = state.lua_sprite_dimensions.get(tag).copied() else {
            return;
        };
        let proportional_scale = if width > 0.0 {
            width / base_width
        } else {
            height / base_height
        };
        let scale_x = if width > 0.0 {
            width / base_width
        } else {
            proportional_scale
        };
        let scale_y = if height > 0.0 {
            height / base_height
        } else {
            proportional_scale
        };
        state.lua_sprite_properties.insert(
            format!("{tag}.scale.x"),
            ScriptValue::Number(scale_x as f64),
        );
        state.lua_sprite_properties.insert(
            format!("{tag}.scale.y"),
            ScriptValue::Number(scale_y as f64),
        );
    }

    pub fn center_lua_sprite(&self, tag: &str, axes: &str, screen_width: f32, screen_height: f32) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        let Some((width, height)) = state.lua_sprite_dimensions.get(tag).copied() else {
            return;
        };
        let scale_x = match state.lua_sprite_properties.get(&format!("{tag}.scale.x")) {
            Some(ScriptValue::Number(value)) => *value as f32,
            Some(ScriptValue::Integer(value)) => *value as f32,
            _ => 1.0,
        };
        let scale_y = match state.lua_sprite_properties.get(&format!("{tag}.scale.y")) {
            Some(ScriptValue::Number(value)) => *value as f32,
            Some(ScriptValue::Integer(value)) => *value as f32,
            _ => 1.0,
        };
        let axes = axes.trim().to_ascii_lowercase();
        if axes == "x" || axes == "xy" || axes.is_empty() {
            state.lua_sprite_properties.insert(
                format!("{tag}.x"),
                ScriptValue::Number(((screen_width - width * scale_x.abs()) * 0.5) as f64),
            );
        }
        if axes == "y" || axes == "xy" || axes.is_empty() {
            state.lua_sprite_properties.insert(
                format!("{tag}.y"),
                ScriptValue::Number(((screen_height - height * scale_y.abs()) * 0.5) as f64),
            );
        }
        if axes != "x" && axes != "y" && axes != "xy" && !axes.is_empty() {
            state.lua_sprite_properties.insert(
                format!("{tag}.x"),
                ScriptValue::Number(((screen_width - width * scale_x.abs()) * 0.5) as f64),
            );
            state.lua_sprite_properties.insert(
                format!("{tag}.y"),
                ScriptValue::Number(((screen_height - height * scale_y.abs()) * 0.5) as f64),
            );
        }
    }

    pub fn remove_lua_sprite(&self, tag: &str) {
        if let Ok(mut state) = self.state.lock() {
            let prefix = format!("{tag}.");
            state
                .lua_sprite_properties
                .retain(|path, _| !path.starts_with(&prefix));
            state.lua_sprite_dimensions.remove(tag);
            state.lua_sprite_images.remove(tag);
            state.lua_sprite_solid_colors.remove(tag);
        }
    }

    pub fn clear_lua_sprites(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.lua_sprite_properties.clear();
            state.lua_sprite_dimensions.clear();
            state.lua_sprite_images.clear();
            state.lua_sprite_solid_colors.clear();
        }
    }

    /// Replaces the readable scalar snapshot with current PlayState values.
    pub fn update_snapshot(&self, properties: HashMap<String, ScriptValue>) {
        if let Ok(mut state) = self.state.lock() {
            state.properties = properties;
        }
    }

    /// Replaces complete group snapshots. Used when a chart is first loaded
    /// or its note vector changes length.
    pub fn update_groups(&self, groups: HashMap<String, LuaPropertyGroup>) {
        if let Ok(mut state) = self.state.lock() {
            state.groups = groups;
        }
    }

    /// Mirrors PlayState's note-vector retain operation in the Lua group
    /// cache, so cleanup does not allocate a fresh HashMap for every note.
    pub fn retain_group_entries(&self, group: &str, keep: &[bool]) {
        let group = normalize_group_name(group);
        if group == "unsupported" {
            return;
        }
        if let Ok(mut state) = self.state.lock() {
            if let Some(items) = state.groups.get_mut(group) {
                let mut index = 0usize;
                items.retain(|_| {
                    let retain = keep.get(index).copied().unwrap_or(false);
                    index += 1;
                    retain
                });
            }

            if let Some(requested) = state.requested_group_indices.get_mut(group) {
                let mut remapped = HashSet::with_capacity(requested.len());
                let mut new_index = 0usize;
                for (old_index, retain) in keep.iter().copied().enumerate() {
                    if retain {
                        if requested.contains(&old_index) {
                            remapped.insert(new_index);
                        }
                        new_index += 1;
                    }
                }
                *requested = remapped;
            }
        }
    }

    /// Returns only the note/receptor indices that Lua requested since the
    /// previous refresh, avoiding a complete 8k-note snapshot every frame.
    pub fn take_requested_group_indices(&self) -> HashMap<String, Vec<usize>> {
        self.state
            .lock()
            .map(|mut state| {
                std::mem::take(&mut state.requested_group_indices)
                    .into_iter()
                    .map(|(group, indices)| {
                        let mut indices = indices.into_iter().collect::<Vec<_>>();
                        indices.sort_unstable();
                        (group, indices)
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Refreshes only selected zero-based entries without rebuilding the
    /// other thousands of note records.
    pub fn update_group_entries(
        &self,
        groups: HashMap<String, Vec<(usize, HashMap<String, ScriptValue>)>>,
    ) {
        if let Ok(mut state) = self.state.lock() {
            for (group, updates) in groups {
                let items = state.groups.entry(group).or_default();
                for (index, properties) in updates {
                    if index >= items.len() {
                        items.resize_with(index + 1, HashMap::new);
                    }
                    items[index] = properties;
                }
            }
        }
    }

    /// Takes writes after a callback so Rust can safely apply them to PlayState.
    pub fn take_writes(&self) -> Vec<LuaPropertyWrite> {
        self.state
            .lock()
            .map(|mut state| std::mem::take(&mut state.pending_writes))
            .unwrap_or_default()
    }

    /// Takes `callMethod` requests queued by Lua callbacks.
    pub fn take_method_calls(&self) -> Vec<LuaMethodCall> {
        self.state
            .lock()
            .map(|mut state| std::mem::take(&mut state.pending_method_calls))
            .unwrap_or_default()
    }
}

fn split_method_path(path: &str) -> Option<(String, String)> {
    let (target, method) = path.trim().split_once('.')?;
    let target = target.trim();
    let method = method.trim();
    (!target.is_empty() && !method.is_empty()).then(|| (target.to_string(), method.to_string()))
}

fn method_args(value: Option<Value>) -> Vec<ScriptValue> {
    match value {
        Some(Value::Table(table)) => table
            .sequence_values::<Value>()
            .filter_map(Result::ok)
            .take(32)
            .map(ScriptValue::from_lua_value)
            .collect(),
        Some(Value::Nil) | None => Vec::new(),
        Some(other) => vec![ScriptValue::from_lua_value(other)],
    }
}

fn character_group_path(role: &str, axis: &str) -> String {
    let group = match role.trim().to_ascii_lowercase().as_str() {
        "dad" | "opponent" => "dadGroup",
        "gf" | "girlfriend" => "gfGroup",
        _ => "boyfriendGroup",
    };
    format!("{group}.{axis}")
}

fn read_state_value<'a>(state: &'a LuaPropertyBridgeState, path: &str) -> Option<&'a ScriptValue> {
    state
        .properties
        .get(path)
        .or_else(|| state.lua_sprite_properties.get(path))
}

/// Reads a property for `getProperty`, deriving FlxSprite width/height from
/// the cached frame size and current scale. Newly created Lua sprites only
/// have their dimensions cached during the callback that creates them, so the
/// generic snapshot alone would return nil until the next frame.
fn read_state_value_owned(state: &LuaPropertyBridgeState, path: &str) -> Option<ScriptValue> {
    if let Some(value) = read_state_value(state, path) {
        return Some(value.clone());
    }
    let (variable, property) = path.rsplit_once('.')?;
    if matches!(property, "width" | "height") {
        return object_numeric_value(state, variable, property).map(ScriptValue::Number);
    }
    None
}

fn script_numeric(value: &ScriptValue) -> Option<f64> {
    match value {
        ScriptValue::Integer(value) => Some(*value as f64),
        ScriptValue::Number(value) if value.is_finite() => Some(*value),
        _ => None,
    }
}

fn read_state_number(state: &LuaPropertyBridgeState, path: &str) -> Option<f64> {
    read_state_value(state, path).and_then(script_numeric)
}

/// Reads a numeric property of a named PlayState object or Lua sprite.
/// Lua sprite dimensions come from the frame size and scale mirror so the
/// helpers stay correct inside the same callback that changed the scale.
fn object_numeric_value(
    state: &LuaPropertyBridgeState,
    variable: &str,
    property: &str,
) -> Option<f64> {
    let tag = variable.split('.').next()?.replace('.', "");
    if matches!(property, "width" | "height")
        && let Some((width, height)) = state.lua_sprite_dimensions.get(&tag).copied()
    {
        let scale_path = if property == "width" {
            format!("{tag}.scale.x")
        } else {
            format!("{tag}.scale.y")
        };
        let scale = read_state_number(state, &scale_path)
            .unwrap_or(1.0)
            .abs()
            .max(0.0001);
        return Some(if property == "width" {
            width as f64 * scale
        } else {
            height as f64 * scale
        });
    }
    let path = format!("{variable}.{property}");
    read_state_number(state, &path)
}

fn object_rect(state: &LuaPropertyBridgeState, variable: &str) -> Option<(f64, f64, f64, f64)> {
    Some((
        object_numeric_value(state, variable, "x")?,
        object_numeric_value(state, variable, "y")?,
        object_numeric_value(state, variable, "width").unwrap_or(0.0),
        object_numeric_value(state, variable, "height").unwrap_or(0.0),
    ))
}

fn read_numeric_property(shared: &Arc<Mutex<LuaPropertyBridgeState>>, path: &str) -> Option<f64> {
    let state = shared.lock().ok()?;
    match state.properties.get(path)? {
        ScriptValue::Integer(value) => Some(*value as f64),
        ScriptValue::Number(value) if value.is_finite() => Some(*value),
        _ => None,
    }
}

fn queue_numeric_property(
    shared: &Arc<Mutex<LuaPropertyBridgeState>>,
    path: String,
    value: f64,
) -> mlua::Result<()> {
    if !value.is_finite() || path.trim().is_empty() {
        return Ok(());
    }
    let value = ScriptValue::Number(value);
    let mut state = shared
        .lock()
        .map_err(|_| mlua::Error::RuntimeError("Lua property bridge lock poisoned".into()))?;
    state.properties.insert(path.clone(), value.clone());
    state.pending_writes.push(LuaPropertyWrite { path, value });
    Ok(())
}

fn queue_string_property(
    shared: &Arc<Mutex<LuaPropertyBridgeState>>,
    path: String,
    value: String,
) -> mlua::Result<()> {
    if path.trim().is_empty() {
        return Ok(());
    }
    let value = ScriptValue::String(value);
    let mut state = shared
        .lock()
        .map_err(|_| mlua::Error::RuntimeError("Lua property bridge lock poisoned".into()))?;
    state.properties.insert(path.clone(), value.clone());
    state.pending_writes.push(LuaPropertyWrite { path, value });
    Ok(())
}

fn number_arg(args: &[Value], index: usize) -> Option<f64> {
    match args.get(index)? {
        Value::Integer(value) => Some(*value as f64),
        Value::Number(value) if value.is_finite() => Some(*value),
        _ => None,
    }
}

fn register_score_helpers(
    lua: &Lua,
    shared: &Arc<Mutex<LuaPropertyBridgeState>>,
) -> mlua::Result<()> {
    for (name, path) in [
        ("addScore", "songScore"),
        ("addMisses", "songMisses"),
        ("addHits", "songHits"),
    ] {
        let shared = Arc::clone(shared);
        lua.globals().set(
            name,
            lua.create_function(move |_lua, amount: f64| {
                let current = read_numeric_property(&shared, path).unwrap_or(0.0);
                queue_numeric_property(&shared, path.to_string(), current + amount)
            })?,
        )?;
    }

    let update_shared = Arc::clone(shared);
    lua.globals().set(
        "updateScoreText",
        lua.create_function(move |_lua, ()| {
            queue_numeric_property(&update_shared, "__updateScoreText".to_string(), 1.0)
        })?,
    )?;

    for (name, path) in [
        ("setScore", "songScore"),
        ("setMisses", "songMisses"),
        ("setHits", "songHits"),
        ("setHealth", "health"),
        ("setRatingPercent", "ratingPercent"),
    ] {
        let shared = Arc::clone(shared);
        lua.globals().set(
            name,
            lua.create_function(move |_lua, value: f64| {
                queue_numeric_property(&shared, path.to_string(), value)
            })?,
        )?;
    }

    let shared_health = Arc::clone(shared);
    lua.globals().set(
        "addHealth",
        lua.create_function(move |_lua, amount: f64| {
            let current = read_numeric_property(&shared_health, "health").unwrap_or(0.0);
            queue_numeric_property(&shared_health, "health".to_string(), current + amount)
        })?,
    )?;

    let shared_health = Arc::clone(shared);
    lua.globals().set(
        "getHealth",
        lua.create_function(move |_lua, ()| {
            Ok(read_numeric_property(&shared_health, "health").unwrap_or(0.0))
        })?,
    )?;

    for (name, path) in [("setRatingName", "ratingName"), ("setRatingFC", "ratingFC")] {
        let shared = Arc::clone(shared);
        lua.globals().set(
            name,
            lua.create_function(move |_lua, value: String| {
                queue_string_property(&shared, path.to_string(), value)
            })?,
        )?;
    }
    Ok(())
}

fn class_property_path(class: &str, variable: &str) -> Option<&'static str> {
    let class = class.trim().rsplit('.').next()?.to_ascii_lowercase();
    let variable = variable.trim().to_ascii_lowercase();
    match class.as_str() {
        "conductor" => match variable.as_str() {
            "songposition" => Some("songPosition"),
            "safezoneoffset" => Some("safeZoneOffset"),
            "crochet" => Some("crochet"),
            "stepcrochet" => Some("stepCrochet"),
            "bpm" => Some("bpm"),
            _ => None,
        },
        "playstate" => match variable.as_str() {
            "song.song" | "song" => Some("songName"),
            "song.sawbladesmode" => Some("sawbladesMode"),
            "song.pendulummode" => Some("pendulumMode"),
            "isstorymode" => Some("isStoryMode"),
            "chartingmode" => Some("chartingMode"),
            "playbackrate" => Some("playbackRate"),
            _ => None,
        },
        "clientprefs" => match variable.as_str() {
            "data.sickwindow" | "sickwindow" => Some("sickWindow"),
            "data.goodwindow" | "goodwindow" => Some("goodWindow"),
            "data.badwindow" | "badwindow" => Some("badWindow"),
            "data.noteoffset" | "noteoffset" => Some("noteOffset"),
            "data.ratingoffset" | "ratingoffset" => Some("ratingOffset"),
            "data.healthbaralpha" | "healthbaralpha" => Some("healthBarAlpha"),
            "data.lowquality" | "lowquality" => Some("lowQuality"),
            "data.noreset" | "noreset" => Some("noReset"),
            "data.antialiasing" | "antialiasing" => Some("antialiasing"),
            "data.globalantialiasing" | "globalantialiasing" => Some("globalAntialiasing"),
            "data.combooffset.0" => Some("comboOffset0"),
            "data.combooffset.1" => Some("comboOffset1"),
            "data.ratingsalpha" | "ratingsalpha" => Some("ratingsAlpha"),
            "data.gameplaysettings.botplay" => Some("botPlay"),
            "data.gameplaysettings.practice" => Some("practiceMode"),
            _ => None,
        },
        "flxg" => match variable.as_str() {
            "sound.music.volume" => Some("luaMusicVolume"),
            _ => None,
        },
        _ => None,
    }
}

fn normalize_group_name(group: &str) -> &'static str {
    if group.eq_ignore_ascii_case("notes") || group.eq_ignore_ascii_case("unspawnNotes") {
        // The engine materializes every chart note when the song loads, so
        // Psych's unspawned list shares the same records and chart order.
        "notes"
    } else if group.eq_ignore_ascii_case("strumLineNotes") {
        "strumLineNotes"
    } else if group.eq_ignore_ascii_case("playerStrums") {
        "playerStrums"
    } else if group.eq_ignore_ascii_case("opponentStrums") {
        "opponentStrums"
    } else {
        "unsupported"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::lua_text::LuaTextApi;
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
                "rust-engine-lua-property-{}-{id}",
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
    fn note_group_compaction_preserves_order_and_remaps_requested_indices() {
        let bridge = LuaPropertyBridge::default();
        let first = HashMap::from([(
            "noteType".to_string(),
            ScriptValue::String("first".to_string()),
        )]);
        let second = HashMap::from([(
            "noteType".to_string(),
            ScriptValue::String("second".to_string()),
        )]);
        bridge.update_groups(HashMap::from([("notes".to_string(), vec![first, second])]));

        {
            let mut state = bridge.state.lock().unwrap();
            state
                .requested_group_indices
                .entry("notes".to_string())
                .or_default()
                .insert(1);
        }

        bridge.retain_group_entries("notes", &[false, true]);

        let state = bridge.state.lock().unwrap();
        let notes = state.groups.get("notes").unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(
            notes[0].get("noteType"),
            Some(&ScriptValue::String("second".to_string()))
        );
        assert_eq!(
            state.requested_group_indices.get("notes").unwrap(),
            &HashSet::from([0])
        );
    }

    #[test]
    fn get_and_set_property_are_available_before_on_create() {
        let directory = TestDirectory::new();
        let script_path = directory.0.join("api.lua");
        fs::write(
            &script_path,
            r#"
                observed_before = getProperty("health")
                setProperty("health", 1.75)
                observed_after = getProperty("health")
                function onCreate()
                    created_with = getProperty("health")
                end
            "#,
        )
        .unwrap();

        let bridge = LuaPropertyBridge::default();
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        bridge.register_api(&mut manager);
        bridge.update_snapshot(HashMap::from([(
            "health".to_string(),
            ScriptValue::Number(1.25),
        )]));

        manager.load_script(&script_path).unwrap();
        let script = &manager.scripts()[0];
        assert_eq!(
            script.get_global("observed_before").unwrap(),
            ScriptValue::Number(1.25)
        );
        assert_eq!(
            script.get_global("observed_after").unwrap(),
            ScriptValue::Number(1.75)
        );
        assert_eq!(
            script.get_global("created_with").unwrap(),
            ScriptValue::Number(1.75)
        );

        let writes = bridge.take_writes();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].path, "health");
        assert_eq!(writes[0].value, ScriptValue::Number(1.75));
    }

    #[test]
    fn call_method_queues_psych_reflection_requests() {
        let directory = TestDirectory::new();
        let script_path = directory.0.join("call_method.lua");
        fs::write(
            &script_path,
            r#"
                callMethod('iconP1.changeIcon', {'bf-pixel'})
                callMethod('dad.playAnim', {'singLEFT', true, false, 2})
                callMethod('camGame.shake', {0.05, 0.4})
                callMethod('tag.anim.pause', {})
                callMethod('no-dot')
                callMethod('', {})
            "#,
        )
        .unwrap();

        let bridge = LuaPropertyBridge::default();
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        bridge.register_api(&mut manager);
        manager.load_script(&script_path).unwrap();

        let calls = bridge.take_method_calls();
        assert_eq!(calls.len(), 4);
        assert_eq!(calls[0].target, "iconP1");
        assert_eq!(calls[0].method, "changeIcon");
        assert_eq!(
            calls[0].args,
            vec![ScriptValue::String("bf-pixel".to_string())]
        );
        assert_eq!(calls[1].target, "dad");
        assert_eq!(calls[1].method, "playAnim");
        assert_eq!(
            calls[1].args,
            vec![
                ScriptValue::String("singLEFT".to_string()),
                ScriptValue::Boolean(true),
                ScriptValue::Boolean(false),
                ScriptValue::Integer(2),
            ]
        );
        assert_eq!(calls[2].target, "camGame");
        assert_eq!(calls[2].method, "shake");
        assert_eq!(
            calls[2].args,
            vec![ScriptValue::Number(0.05), ScriptValue::Number(0.4)]
        );
        assert_eq!(calls[3].target, "tag");
        assert_eq!(calls[3].method, "anim.pause");
        assert!(calls[3].args.is_empty());
    }

    #[test]
    fn unspawn_notes_alias_targets_the_live_note_group() {
        let directory = TestDirectory::new();
        let script_path = directory.0.join("unspawn_notes.lua");
        fs::write(
            &script_path,
            r#"
                note_type = getPropertyFromGroup('unspawnNotes', 0, 'noteType')
                setPropertyFromGroup('unspawnNotes', 0, 'ignoreNote', true)
            "#,
        )
        .unwrap();

        let bridge = LuaPropertyBridge::default();
        bridge.update_groups(HashMap::from([(
            "notes".to_string(),
            vec![HashMap::from([(
                "noteType".to_string(),
                ScriptValue::String("hurt".to_string()),
            )])],
        )]));
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        bridge.register_api(&mut manager);
        manager.load_script(&script_path).unwrap();

        assert_eq!(
            manager.scripts()[0].get_global("note_type").unwrap(),
            ScriptValue::String("hurt".to_string())
        );
        let writes = bridge.take_writes();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].path, "notes[0].ignoreNote");
        assert_eq!(writes[0].value, ScriptValue::Boolean(true));
    }

    #[test]
    fn player_and_opponent_strums_alias_psych_groups() {
        let directory = TestDirectory::new();
        let script_path = directory.0.join("strum_groups.lua");
        fs::write(
            &script_path,
            r#"
                player_x = getPropertyFromGroup('playerStrums', 0, 'x')
                opponent_scale = getPropertyFromGroup('opponentStrums', 1, 'scale.x')
                setPropertyFromGroup('opponentStrums', 1, 'scale.x', 0.5)
            "#,
        )
        .unwrap();

        let bridge = LuaPropertyBridge::default();
        bridge.update_groups(HashMap::from([
            (
                "playerStrums".to_string(),
                vec![HashMap::from([(
                    "x".to_string(),
                    ScriptValue::Number(700.0),
                )])],
            ),
            (
                "opponentStrums".to_string(),
                vec![
                    HashMap::from([("x".to_string(), ScriptValue::Number(42.0))]),
                    HashMap::from([
                        ("x".to_string(), ScriptValue::Number(154.0)),
                        ("scale.x".to_string(), ScriptValue::Number(0.7)),
                    ]),
                ],
            ),
        ]));
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        bridge.register_api(&mut manager);
        manager.load_script(&script_path).unwrap();

        assert_eq!(
            manager.scripts()[0].get_global("player_x").unwrap(),
            ScriptValue::Integer(700)
        );
        assert_eq!(
            manager.scripts()[0].get_global("opponent_scale").unwrap(),
            ScriptValue::Number(0.7)
        );
        let writes = bridge.take_writes();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].path, "opponentStrums[1].scale.x");
        assert_eq!(writes[0].value, ScriptValue::Number(0.5));
    }

    #[test]
    fn object_geometry_helpers_match_flxobject_and_flxsprite() {
        let directory = TestDirectory::new();
        let script_path = directory.0.join("geometry.lua");
        fs::write(
            &script_path,
            r#"
                mid_x = getMidpointX('dad')
                mid_y = getMidpointY('dad')
                graphic_x = getGraphicMidpointX('sprite')
                screen_x = getScreenPositionX('dad', 'game')
                screen_hud = getScreenPositionX('dad', 'hud')
                touching = objectsOverlap('dad', 'sprite')
                separated = objectsOverlap('dad', 'gf')
                missing = getMidpointX('nope')
                deprecated_x = getPropertyLuaSprite('sprite', 'x')
                deprecated_set = setPropertyLuaSprite('sprite', 'x', 140)
                deprecated_after = getPropertyLuaSprite('sprite', 'x')
                active_default = getProperty('sprite.active')
                setProperty('sprite.active', false)
                active_set = getProperty('sprite.active')
                sprite_width = getProperty('sprite.width')
                sprite_height = getProperty('sprite.height')
                setProperty('sprite.scale.x', 2)
                sprite_width_scaled = getProperty('sprite.width')
                deprecated_width = getPropertyLuaSprite('sprite', 'width')
            "#,
        )
        .unwrap();

        let bridge = LuaPropertyBridge::default();
        bridge.seed_lua_sprite("sprite", 120.0, 100.0, 40.0, 40.0);
        bridge.set_lua_sprite_property("sprite", "offset.x", ScriptValue::Number(5.0));
        bridge.update_snapshot(HashMap::from([
            ("dad.x".into(), ScriptValue::Number(100.0)),
            ("dad.y".into(), ScriptValue::Number(100.0)),
            ("dad.width".into(), ScriptValue::Number(50.0)),
            ("dad.height".into(), ScriptValue::Number(80.0)),
            ("gf.x".into(), ScriptValue::Number(500.0)),
            ("gf.y".into(), ScriptValue::Number(100.0)),
            ("gf.width".into(), ScriptValue::Number(50.0)),
            ("gf.height".into(), ScriptValue::Number(80.0)),
            ("camGame.scroll.x".into(), ScriptValue::Number(10.0)),
        ]));
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        bridge.register_api(&mut manager);

        manager.load_script(&script_path).unwrap();
        let script = &manager.scripts()[0];
        for (name, expected) in [
            ("mid_x", 125.0),
            ("mid_y", 140.0),
            ("graphic_x", 135.0),
            ("screen_x", 90.0),
            ("screen_hud", 100.0),
            ("missing", 0.0),
            ("deprecated_x", 120.0),
            ("deprecated_after", 140.0),
            ("sprite_width", 40.0),
            ("sprite_height", 40.0),
            ("sprite_width_scaled", 80.0),
            ("deprecated_width", 80.0),
        ] {
            let value = script.get_global(name).unwrap();
            let actual = match value {
                ScriptValue::Number(value) => value,
                ScriptValue::Integer(value) => value as f64,
                other => panic!("{name} returned {other:?}"),
            };
            assert!((actual - expected).abs() < 0.0001, "{name}: {actual}");
        }
        assert_eq!(
            script.get_global("touching").unwrap(),
            ScriptValue::Boolean(true)
        );
        assert_eq!(
            script.get_global("separated").unwrap(),
            ScriptValue::Boolean(false)
        );
        assert_eq!(
            script.get_global("deprecated_set").unwrap(),
            ScriptValue::Boolean(true)
        );
        assert_eq!(
            script.get_global("active_default").unwrap(),
            ScriptValue::Boolean(true)
        );
        assert_eq!(
            script.get_global("active_set").unwrap(),
            ScriptValue::Boolean(false)
        );

        let writes = bridge.take_writes();
        let write = writes
            .iter()
            .find(|write| write.path == "sprite.x")
            .expect("deprecated setter should queue sprite.x");
        assert_eq!(write.value, ScriptValue::Integer(140));
    }

    #[test]
    fn group_properties_are_readable_and_setters_queue_a_zero_based_write() {
        let directory = TestDirectory::new();
        let script_path = directory.0.join("groups.lua");
        fs::write(
            &script_path,
            r#"
                first_note_x = getPropertyFromGroup("notes", 0, "x")
                receptor_y = getPropertyFromGroup("strumLineNotes", 1, "y")
                setPropertyFromGroup("notes", 0, "alpha", 0.25)
                after_set = getPropertyFromGroup("notes", 0, "alpha")
            "#,
        )
        .unwrap();

        let bridge = LuaPropertyBridge::default();
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        bridge.register_api(&mut manager);
        bridge.update_groups(HashMap::from([
            (
                "notes".to_string(),
                vec![HashMap::from([
                    ("x".to_string(), ScriptValue::Number(120.0)),
                    ("alpha".to_string(), ScriptValue::Number(1.0)),
                ])],
            ),
            (
                "strumLineNotes".to_string(),
                vec![
                    HashMap::new(),
                    HashMap::from([("y".to_string(), ScriptValue::Number(50.0))]),
                ],
            ),
        ]));

        manager.load_script(&script_path).unwrap();
        let script = &manager.scripts()[0];
        assert_eq!(
            script.get_global("first_note_x").unwrap(),
            ScriptValue::Integer(120)
        );
        assert_eq!(
            script.get_global("receptor_y").unwrap(),
            ScriptValue::Integer(50)
        );
        assert_eq!(
            script.get_global("after_set").unwrap(),
            ScriptValue::Number(0.25)
        );

        let writes = bridge.take_writes();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].path, "notes[0].alpha");
        assert_eq!(writes[0].value, ScriptValue::Number(0.25));
    }

    #[test]
    fn psych_class_access_and_song_position_match_expected_psych_paths() {
        let directory = TestDirectory::new();
        let script_path = directory.0.join("classes.lua");
        fs::write(
            &script_path,
            r#"
                song_position = getSongPosition()
                conductor_position = getPropertyFromClass('backend.Conductor', 'songPosition')
                safe_zone = getPropertyFromClass('backend.Conductor', 'safeZoneOffset')
                sick_window = getPropertyFromClass('backend.ClientPrefs', 'data.sickWindow')
                note_offset = getPropertyFromClass('backend.ClientPrefs', 'data.noteOffset')
                unknown_value = getPropertyFromClass('os.execute', 'anything')
            "#,
        )
        .unwrap();

        let bridge = LuaPropertyBridge::default();
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        bridge.register_api(&mut manager);
        bridge.update_snapshot(HashMap::from([
            ("songPosition".into(), ScriptValue::Number(1250.0)),
            ("safeZoneOffset".into(), ScriptValue::Number(166.0)),
            ("sickWindow".into(), ScriptValue::Number(45.0)),
            ("noteOffset".into(), ScriptValue::Number(-12.0)),
        ]));

        manager.load_script(&script_path).unwrap();
        let script = &manager.scripts()[0];
        for (name, expected) in [
            ("song_position", 1250.0),
            ("conductor_position", 1250.0),
            ("safe_zone", 166.0),
            ("sick_window", 45.0),
            ("note_offset", -12.0),
        ] {
            let value = script.get_global(name).unwrap();
            let actual = match value {
                ScriptValue::Number(value) => value,
                ScriptValue::Integer(value) => value as f64,
                other => panic!("{name} returned {other:?}"),
            };
            assert!((actual - expected).abs() < 0.0001);
        }
        assert_eq!(
            script.get_global("unknown_value").unwrap(),
            ScriptValue::Nil
        );
    }

    #[test]
    fn psych_character_camera_score_and_health_helpers_read_and_queue_live_values() {
        let directory = TestDirectory::new();
        let script_path = directory.0.join("gameplay.lua");
        fs::write(
            &script_path,
            r#"
                bf_x = getCharacterX('boyfriend')
                bf_y = getCharacterY('bf')
                setCharacterX('dad', 150)
                dad_x = getCharacterX('opponent')
                setCharacterY('girlfriend', 230)
                gf_y = getCharacterY('gf')

                setCameraScroll(700, 400)
                scroll_x = getCameraScrollX()
                scroll_y = getCameraScrollY()
                addCameraScroll(10, -5)
                scroll_x_after = getCameraScrollX()
                scroll_y_after = getCameraScrollY()

                setCameraFollowPoint(900, 350)
                addCameraFollowPoint(15, -10)
                follow_x = getCameraFollowX()
                follow_y = getCameraFollowY()

                addScore(30)
                setScore(200)
                addMisses(3)
                setMisses(6)
                addHits(10)
                setHits(90)
                setHealth(0.5)
                addHealth(0.25)
                health_after = getHealth()
                setRatingPercent(0.88)
                setRatingName('Sick!')
                setRatingFC('FC')
                updateScoreText()
            "#,
        )
        .unwrap();

        let bridge = LuaPropertyBridge::default();
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        bridge.register_api(&mut manager);
        bridge.update_snapshot(HashMap::from([
            ("boyfriendGroup.x".into(), ScriptValue::Number(25.0)),
            ("boyfriendGroup.y".into(), ScriptValue::Number(35.0)),
            ("dadGroup.x".into(), ScriptValue::Number(100.0)),
            ("dadGroup.y".into(), ScriptValue::Number(110.0)),
            ("gfGroup.x".into(), ScriptValue::Number(200.0)),
            ("gfGroup.y".into(), ScriptValue::Number(210.0)),
            ("camGame.scroll.x".into(), ScriptValue::Number(0.0)),
            ("camGame.scroll.y".into(), ScriptValue::Number(0.0)),
            ("camFollow.x".into(), ScriptValue::Number(640.0)),
            ("camFollow.y".into(), ScriptValue::Number(360.0)),
            ("songScore".into(), ScriptValue::Integer(100)),
            ("songMisses".into(), ScriptValue::Integer(2)),
            ("songHits".into(), ScriptValue::Integer(80)),
            ("health".into(), ScriptValue::Number(1.0)),
            ("ratingPercent".into(), ScriptValue::Number(0.5)),
            ("ratingName".into(), ScriptValue::String("?".into())),
            ("ratingFC".into(), ScriptValue::String("Clear".into())),
        ]));

        assert!(manager.load_script(&script_path).unwrap());
        let script = &manager.scripts()[0];
        for (name, expected) in [
            ("bf_x", 25.0),
            ("bf_y", 35.0),
            ("dad_x", 150.0),
            ("gf_y", 230.0),
            ("scroll_x", 700.0),
            ("scroll_y", 400.0),
            ("scroll_x_after", 710.0),
            ("scroll_y_after", 395.0),
            ("follow_x", 915.0),
            ("follow_y", 340.0),
            ("health_after", 0.75),
        ] {
            let actual = script.get_global(name).unwrap();
            let number = match actual {
                ScriptValue::Number(value) => value,
                ScriptValue::Integer(value) => value as f64,
                other => panic!("{name} returned {other:?}"),
            };
            assert!(
                (number - expected).abs() < 0.0001,
                "{name}: {number} != {expected}"
            );
        }

        let writes = bridge.take_writes();
        let has_write = |path: &str| writes.iter().any(|write| write.path == path);
        for path in [
            "dadGroup.x",
            "gfGroup.y",
            "camGame.scroll.x",
            "camGame.scroll.y",
            "camFollow.x",
            "camFollow.y",
            "songScore",
            "songMisses",
            "songHits",
            "health",
            "ratingPercent",
            "ratingName",
            "ratingFC",
            "__updateScoreText",
        ] {
            assert!(has_write(path), "missing queued write for {path}");
        }
    }

    #[test]
    fn pending_lua_text_properties_are_readable_in_the_same_callback() {
        let directory = TestDirectory::new();
        let script_path = directory.0.join("pending_text.lua");
        fs::write(
            &script_path,
            r#"
                makeLuaText('skip', 'skip', 0, 10, 20)
                immediate_width = getProperty('skip.width')
                immediate_x = getProperty('skip.x')
                setTextWidth('skip', 240)
                updated_width = getProperty('skip.width')
                setTextString('skip', 'go')
                updated_text = getProperty('skip.text')
            "#,
        )
        .unwrap();

        let bridge = LuaPropertyBridge::default();
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        bridge.register_api(&mut manager);
        LuaTextApi::default().register_api_with_property_bridge(&mut manager, bridge.clone());
        manager.load_script(&script_path).unwrap();

        let script = &manager.scripts()[0];
        assert_eq!(
            script.get_global("immediate_width").unwrap(),
            ScriptValue::Integer(0)
        );
        assert_eq!(
            script.get_global("immediate_x").unwrap(),
            ScriptValue::Integer(10)
        );
        assert_eq!(
            script.get_global("updated_width").unwrap(),
            ScriptValue::Integer(240)
        );
        assert_eq!(
            script.get_global("updated_text").unwrap(),
            ScriptValue::String("go".to_string())
        );
    }
}
