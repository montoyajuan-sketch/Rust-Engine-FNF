//! Psych-compatible Lua text objects rendered through the HUD pass.

use crate::backend::lua_property_bridge::LuaPropertyBridge;
use macroquad::prelude::*;
use mlua::{Lua, Value, Variadic};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug)]
pub enum LuaTextCommand {
    Make {
        tag: String,
        text: String,
        width: f32,
        x: f32,
        y: f32,
    },
    Add(String),
    Remove {
        tag: String,
        destroy: bool,
    },
    SetString {
        tag: String,
        value: String,
    },
    SetSize {
        tag: String,
        value: u16,
    },
    SetWidth {
        tag: String,
        value: f32,
    },
    SetHeight {
        tag: String,
        value: f32,
    },
    SetAutoSize {
        tag: String,
        value: bool,
    },
    SetBorder {
        tag: String,
        size: f32,
        color: String,
        style: String,
    },
    SetColor {
        tag: String,
        color: String,
    },
    SetAlignment {
        tag: String,
        alignment: String,
    },
    SetFont {
        tag: String,
        font_name: String,
    },
    SetItalic {
        tag: String,
        italic: bool,
    },
}

#[derive(Clone, Debug, Default)]
struct LuaTextSnapshot {
    exists: bool,
    text: String,
    size: i64,
    width: f64,
    font_name: String,
}

#[derive(Clone, Default)]
pub struct LuaTextApi {
    commands: Arc<Mutex<Vec<LuaTextCommand>>>,
    snapshots: Arc<Mutex<HashMap<String, LuaTextSnapshot>>>,
}

impl LuaTextApi {
    pub fn register_api(&self, manager: &mut crate::backend::script_runtime::ScriptManager) {
        self.register_api_inner(manager, None);
    }

    /// Registers the text API and mirrors creation/update values into the
    /// property bridge so `getProperty` can read a pending text immediately.
    pub fn register_api_with_property_bridge(
        &self,
        manager: &mut crate::backend::script_runtime::ScriptManager,
        bridge: LuaPropertyBridge,
    ) {
        self.register_api_inner(manager, Some(bridge));
    }

    fn register_api_inner(
        &self,
        manager: &mut crate::backend::script_runtime::ScriptManager,
        property_bridge: Option<LuaPropertyBridge>,
    ) {
        let shared_commands = Arc::clone(&self.commands);
        let shared_snapshots = Arc::clone(&self.snapshots);
        manager.register_api(move |lua: &Lua| {
            let commands = Arc::clone(&shared_commands);
            let snapshots = Arc::clone(&shared_snapshots);
            let make_bridge = property_bridge.clone();
            lua.globals().set(
                "makeLuaText",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let Some(tag) = string_arg(&args, 0) else {
                        return Ok(());
                    };
                    let tag = sanitize_tag(&tag);
                    if tag.is_empty() {
                        return Ok(());
                    }
                    let text = string_arg(&args, 1).unwrap_or_default();
                    let width = number_arg(&args, 2).unwrap_or(0.0).clamp(0.0, 4096.0);
                    let x = number_arg(&args, 3).unwrap_or(0.0);
                    let y = number_arg(&args, 4).unwrap_or(0.0);
                    if let Some(bridge) = make_bridge.as_ref() {
                        bridge.seed_lua_text(&tag, &text, x, y, width);
                    }
                    if let Ok(mut cache) = snapshots.lock() {
                        cache.insert(
                            tag.clone(),
                            LuaTextSnapshot {
                                exists: true,
                                text: text.clone(),
                                size: 16,
                                width: width as f64,
                                font_name: "vcr.ttf".to_string(),
                            },
                        );
                    }
                    push(
                        &commands,
                        LuaTextCommand::Make {
                            tag,
                            text,
                            width,
                            x,
                            y,
                        },
                    );
                    Ok(())
                })?,
            )?;

            let commands = Arc::clone(&shared_commands);
            lua.globals().set(
                "addLuaText",
                lua.create_function(move |_lua, tag: String| {
                    push(&commands, LuaTextCommand::Add(sanitize_tag(&tag)));
                    Ok(())
                })?,
            )?;

            let commands = Arc::clone(&shared_commands);
            let snapshots = Arc::clone(&shared_snapshots);
            lua.globals().set(
                "removeLuaText",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    if let Some(tag) = string_arg(&args, 0) {
                        let tag = sanitize_tag(&tag);
                        let destroy = boolean_arg(&args, 1).unwrap_or(true);
                        push(
                            &commands,
                            LuaTextCommand::Remove {
                                tag: tag.clone(),
                                destroy,
                            },
                        );
                        if destroy && let Ok(mut cache) = snapshots.lock() {
                            cache.remove(&tag);
                        }
                    }
                    Ok(())
                })?,
            )?;

            let commands = Arc::clone(&shared_commands);
            let snapshots = Arc::clone(&shared_snapshots);
            let set_string_bridge = property_bridge.clone();
            lua.globals().set(
                "setTextString",
                lua.create_function(move |_lua, (tag, value): (String, Value)| {
                    let value = match value {
                        Value::String(value) => value.to_string_lossy(),
                        Value::Integer(value) => value.to_string(),
                        Value::Number(value) => value.to_string(),
                        Value::Boolean(value) => value.to_string(),
                        Value::Nil => "nil".to_string(),
                        _ => return Ok(false),
                    };
                    let tag = sanitize_tag(&tag);
                    if let Ok(mut cache) = snapshots.lock() {
                        cache.entry(tag.clone()).or_default().text = value.clone();
                    }
                    if let Some(bridge) = set_string_bridge.as_ref() {
                        bridge.set_lua_text_string(&tag, &value);
                    }
                    push(&commands, LuaTextCommand::SetString { tag, value });
                    Ok(true)
                })?,
            )?;

            let commands = Arc::clone(&shared_commands);
            let snapshots = Arc::clone(&shared_snapshots);
            let set_size_bridge = property_bridge.clone();
            lua.globals().set(
                "setTextSize",
                lua.create_function(move |_lua, (tag, value): (String, i64)| {
                    let tag = sanitize_tag(&tag);
                    let value = value.clamp(1, 256) as u16;
                    if let Ok(mut cache) = snapshots.lock() {
                        cache.entry(tag.clone()).or_default().size = value as i64;
                    }
                    if let Some(bridge) = set_size_bridge.as_ref() {
                        bridge.set_lua_text_size(&tag, value as i64);
                    }
                    push(&commands, LuaTextCommand::SetSize { tag, value });
                    Ok(true)
                })?,
            )?;

            let commands = Arc::clone(&shared_commands);
            let snapshots = Arc::clone(&shared_snapshots);
            let set_width_bridge = property_bridge.clone();
            lua.globals().set(
                "setTextWidth",
                lua.create_function(move |_lua, (tag, value): (String, f32)| {
                    let tag = sanitize_tag(&tag);
                    let value = finite_nonnegative(value, 4096.0);
                    if let Ok(mut cache) = snapshots.lock() {
                        cache.entry(tag.clone()).or_default().width = value as f64;
                    }
                    if let Some(bridge) = set_width_bridge.as_ref() {
                        bridge.set_lua_text_width(&tag, value);
                    }
                    push(&commands, LuaTextCommand::SetWidth { tag, value });
                    Ok(true)
                })?,
            )?;

            let commands = Arc::clone(&shared_commands);
            lua.globals().set(
                "setTextHeight",
                lua.create_function(move |_lua, (tag, value): (String, f32)| {
                    push(
                        &commands,
                        LuaTextCommand::SetHeight {
                            tag: sanitize_tag(&tag),
                            value: finite_nonnegative(value, 4096.0),
                        },
                    );
                    Ok(true)
                })?,
            )?;

            let commands = Arc::clone(&shared_commands);
            lua.globals().set(
                "setTextAutoSize",
                lua.create_function(move |_lua, (tag, value): (String, bool)| {
                    push(
                        &commands,
                        LuaTextCommand::SetAutoSize {
                            tag: sanitize_tag(&tag),
                            value,
                        },
                    );
                    Ok(true)
                })?,
            )?;

            let commands = Arc::clone(&shared_commands);
            lua.globals().set(
                "setTextBorder",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    if let Some(tag) = string_arg(&args, 0) {
                        push(
                            &commands,
                            LuaTextCommand::SetBorder {
                                tag: sanitize_tag(&tag),
                                size: number_arg(&args, 1).unwrap_or(0.0).clamp(0.0, 16.0),
                                color: string_arg(&args, 2).unwrap_or_else(|| "000000".to_string()),
                                style: string_arg(&args, 3)
                                    .unwrap_or_else(|| "outline".to_string()),
                            },
                        );
                    }
                    Ok(true)
                })?,
            )?;

            let commands = Arc::clone(&shared_commands);
            lua.globals().set(
                "setTextColor",
                lua.create_function(move |_lua, (tag, color): (String, String)| {
                    push(
                        &commands,
                        LuaTextCommand::SetColor {
                            tag: sanitize_tag(&tag),
                            color,
                        },
                    );
                    Ok(true)
                })?,
            )?;

            let commands = Arc::clone(&shared_commands);
            lua.globals().set(
                "setTextAlignment",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    if let Some(tag) = string_arg(&args, 0) {
                        push(
                            &commands,
                            LuaTextCommand::SetAlignment {
                                tag: sanitize_tag(&tag),
                                alignment: string_arg(&args, 1)
                                    .unwrap_or_else(|| "left".to_string()),
                            },
                        );
                    }
                    Ok(true)
                })?,
            )?;

            let commands = Arc::clone(&shared_commands);
            let snapshots = Arc::clone(&shared_snapshots);
            lua.globals().set(
                "setTextFont",
                lua.create_function(move |_lua, (tag, font_name): (String, String)| {
                    let tag = sanitize_tag(&tag);
                    if let Ok(mut cache) = snapshots.lock() {
                        cache.entry(tag.clone()).or_default().font_name = font_name.clone();
                    }
                    push(&commands, LuaTextCommand::SetFont { tag, font_name });
                    Ok(true)
                })?,
            )?;

            let commands = Arc::clone(&shared_commands);
            lua.globals().set(
                "setTextItalic",
                lua.create_function(move |_lua, (tag, italic): (String, bool)| {
                    let tag = sanitize_tag(&tag);
                    push(&commands, LuaTextCommand::SetItalic { tag, italic });
                    Ok(true)
                })?,
            )?;

            let snapshots = Arc::clone(&shared_snapshots);
            lua.globals().set(
                "getTextFont",
                lua.create_function(move |lua, tag: String| {
                    let font_name = snapshots.lock().ok().and_then(|cache| {
                        cache
                            .get(&sanitize_tag(&tag))
                            .map(|value| value.font_name.clone())
                    });
                    match font_name {
                        Some(font_name) => Ok(Value::String(lua.create_string(&font_name)?)),
                        None => Ok(Value::Nil),
                    }
                })?,
            )?;

            let snapshots = Arc::clone(&shared_snapshots);
            lua.globals().set(
                "luaTextExists",
                lua.create_function(move |_lua, tag: String| {
                    Ok(snapshots
                        .lock()
                        .map(|cache| {
                            cache
                                .get(&sanitize_tag(&tag))
                                .is_some_and(|value| value.exists)
                        })
                        .unwrap_or(false))
                })?,
            )?;

            let snapshots = Arc::clone(&shared_snapshots);
            lua.globals().set(
                "getTextString",
                lua.create_function(move |lua, tag: String| {
                    let text = snapshots.lock().ok().and_then(|cache| {
                        cache
                            .get(&sanitize_tag(&tag))
                            .map(|value| value.text.clone())
                    });
                    match text {
                        Some(text) => Ok(Value::String(lua.create_string(&text)?)),
                        None => Ok(Value::Nil),
                    }
                })?,
            )?;

            let snapshots = Arc::clone(&shared_snapshots);
            lua.globals().set(
                "getTextSize",
                lua.create_function(move |_lua, tag: String| {
                    Ok(snapshots
                        .lock()
                        .ok()
                        .and_then(|cache| cache.get(&sanitize_tag(&tag)).map(|value| value.size))
                        .unwrap_or(-1))
                })?,
            )?;

            let snapshots = Arc::clone(&shared_snapshots);
            lua.globals().set(
                "getTextWidth",
                lua.create_function(move |_lua, tag: String| {
                    Ok(snapshots
                        .lock()
                        .ok()
                        .and_then(|cache| cache.get(&sanitize_tag(&tag)).map(|value| value.width))
                        .unwrap_or(0.0))
                })?,
            )?;

            Ok(())
        });
    }

    pub fn take_commands(&self) -> Vec<LuaTextCommand> {
        self.commands
            .lock()
            .map(|mut commands| std::mem::take(&mut *commands))
            .unwrap_or_default()
    }

    pub fn clear(&self) {
        self.take_commands();
        if let Ok(mut snapshots) = self.snapshots.lock() {
            snapshots.clear();
        }
    }
}

fn push(commands: &Arc<Mutex<Vec<LuaTextCommand>>>, command: LuaTextCommand) {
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

fn boolean_arg(args: &[Value], index: usize) -> Option<bool> {
    match args.get(index)? {
        Value::Boolean(value) => Some(*value),
        _ => None,
    }
}

fn sanitize_tag(tag: &str) -> String {
    tag.replace('.', "")
}

fn finite_nonnegative(value: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, max)
    } else {
        0.0
    }
}

fn parse_color(value: &str) -> Color {
    let raw = value.trim().trim_start_matches('#');
    let raw = raw
        .strip_prefix("0x")
        .or_else(|| raw.strip_prefix("0X"))
        .unwrap_or(raw);
    if raw.len() == 6 {
        if let Ok(number) = u32::from_str_radix(raw, 16) {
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

#[derive(Clone, Copy)]
enum TextAlignment {
    Left,
    Center,
    Right,
}

pub struct LuaText {
    pub tag: String,
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub size: u16,
    pub color: Color,
    pub alpha: f32,
    pub border_size: f32,
    pub border_color: Color,
    pub visible: bool,
    pub added: bool,
    pub scale: f32,
    pub auto_size: bool,
    pub font: Option<Font>,
    pub font_name: String,
    pub italic: bool,
    /// Optional extra camera tag assigned by the native Rust camera bridge.
    pub camera: Option<String>,
    alignment: TextAlignment,
}

impl LuaText {
    pub fn new(tag: String, text: String, width: f32, x: f32, y: f32) -> Self {
        Self {
            tag,
            text,
            x,
            y,
            width,
            height: 0.0,
            size: 16,
            color: WHITE,
            alpha: 1.0,
            border_size: 2.0,
            border_color: BLACK,
            visible: true,
            added: false,
            scale: 1.0,
            auto_size: false,
            font: None,
            font_name: "vcr.ttf".to_string(),
            italic: false,
            camera: None,
            alignment: TextAlignment::Left,
        }
    }

    pub fn screen_center(&mut self, axes: &str, screen_width: f32, screen_height: f32) {
        // Centering must also work for newly-created text before the renderer
        // has initialized a graphics context. Prefer the explicit field width;
        // otherwise use a deterministic font-size estimate.
        let object_width = if self.width > 0.0 {
            self.width
        } else {
            self.text
                .lines()
                .map(|line| line.chars().count() as f32 * self.size as f32 * self.scale * 0.55)
                .fold(0.0_f32, f32::max)
        };
        let line_count = self.text.lines().count().max(1) as f32;
        let object_height = if self.height > 0.0 {
            self.height
        } else {
            line_count * (self.size as f32 * self.scale + 2.0)
        };

        match axes.trim().to_ascii_lowercase().as_str() {
            "x" => self.x = (screen_width - object_width) * 0.5,
            "y" => self.y = (screen_height - object_height) * 0.5,
            _ => {
                self.x = (screen_width - object_width) * 0.5;
                self.y = (screen_height - object_height) * 0.5;
            }
        }
    }

    pub fn draw(&self, font: Option<&Font>) {
        if !self.added || !self.visible || self.alpha <= 0.0 || self.text.is_empty() {
            return;
        }
        let size = self.size;
        let font = self.font.as_ref().or(font);
        let font_scale_aspect = if self.italic { 1.08 } else { 1.0 };
        let mut scale = self.scale;
        if self.auto_size && self.width > 0.0 {
            let measured = measure_text(&self.text, font, size, scale).width * font_scale_aspect;
            if measured > self.width && measured > 0.0 {
                scale *= self.width / measured;
            }
        }
        let text_color = Color::new(
            self.color.r,
            self.color.g,
            self.color.b,
            self.color.a * self.alpha,
        );
        let outline_color = Color::new(
            self.border_color.r,
            self.border_color.g,
            self.border_color.b,
            self.border_color.a * self.alpha,
        );
        let border = self.border_size.max(0.0);
        let offsets = [
            (-border, 0.0),
            (border, 0.0),
            (0.0, -border),
            (0.0, border),
            (-border, -border),
            (border, -border),
            (-border, border),
            (border, border),
        ];

        for (line_index, line) in self.text.lines().enumerate() {
            let line_height = size as f32 * scale + 2.0;
            if self.height > 0.0 && line_index as f32 * line_height >= self.height {
                break;
            }
            let dimensions = measure_text(line, font, size, scale);
            let measured_width = dimensions.width * font_scale_aspect;
            let draw_x = match self.alignment {
                TextAlignment::Left => self.x,
                TextAlignment::Center => self.x + (self.width - measured_width) * 0.5,
                TextAlignment::Right => self.x + self.width - measured_width,
            };
            let baseline = self.y + size as f32 * scale + line_index as f32 * line_height;
            if border > 0.0 {
                for (dx, dy) in offsets {
                    draw_text_ex(
                        line,
                        draw_x + dx,
                        baseline + dy,
                        TextParams {
                            font,
                            font_size: size,
                            font_scale: scale,
                            font_scale_aspect,
                            rotation: 0.0,
                            color: outline_color,
                        },
                    );
                }
            }
            draw_text_ex(
                line,
                draw_x,
                baseline,
                TextParams {
                    font,
                    font_size: size,
                    font_scale: scale,
                    font_scale_aspect: 1.0,
                    rotation: 0.0,
                    color: text_color,
                },
            );
        }
    }

    pub fn set_border(&mut self, size: f32, color: &str, style: &str) {
        self.border_size = if style.eq_ignore_ascii_case("none") {
            0.0
        } else {
            size
        };
        self.border_color = parse_color(color);
    }

    pub fn set_color(&mut self, color: &str) {
        self.color = parse_color(color);
    }

    pub fn set_property(&mut self, property: &str, value: f32) -> bool {
        if !value.is_finite() {
            return false;
        }
        match property {
            "x" => self.x = value,
            "y" => self.y = value,
            "alpha" => self.alpha = value.clamp(0.0, 1.0),
            "color.r" => self.color.r = value.clamp(0.0, 1.0),
            "color.g" => self.color.g = value.clamp(0.0, 1.0),
            "color.b" => self.color.b = value.clamp(0.0, 1.0),
            "size" => self.size = value.clamp(1.0, 256.0) as u16,
            "width" | "fieldWidth" => self.width = value.clamp(0.0, 4096.0),
            _ => return false,
        }
        true
    }

    pub fn get_property(&self, property: &str) -> Option<f32> {
        match property {
            "x" => Some(self.x),
            "y" => Some(self.y),
            "alpha" => Some(self.alpha),
            "color.r" => Some(self.color.r),
            "color.g" => Some(self.color.g),
            "color.b" => Some(self.color.b),
            "size" => Some(self.size as f32),
            "width" | "fieldWidth" => Some(self.width),
            "height" => Some(self.height),
            _ => None,
        }
    }

    pub fn set_alignment(&mut self, alignment: &str) {
        self.alignment = match alignment.trim().to_ascii_lowercase().as_str() {
            "center" => TextAlignment::Center,
            "right" => TextAlignment::Right,
            _ => TextAlignment::Left,
        };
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
            let path = std::env::temp_dir()
                .join(format!("rust-engine-lua-text-{}-{id}", std::process::id()));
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
    fn screen_center_supports_lua_text_objects_and_axis_selection() {
        let mut text = LuaText::new(
            "centered".to_string(),
            "Centered".to_string(),
            200.0,
            0.0,
            0.0,
        );
        text.height = 40.0;
        text.screen_center("x", 1280.0, 720.0);
        assert_eq!(text.x, 540.0);
        assert_eq!(text.y, 0.0);

        text.screen_center("y", 1280.0, 720.0);
        assert_eq!(text.x, 540.0);
        assert_eq!(text.y, 340.0);
    }

    #[test]
    fn psych_text_api_creates_adds_and_updates_text_objects() {
        let directory = TestDirectory::new();
        let script_path = directory.0.join("text.lua");
        fs::write(
            &script_path,
            r#"
                makeLuaText('hud.label', 'Hello Lua', 500, 40, 60)
                addLuaText('hudlabel')
                setTextString('hudlabel', 'Updated')
                setTextSize('hudlabel', 24)
                setTextWidth('hudlabel', 400)
                setTextColor('hudlabel', 'FF00AA')
                setTextBorder('hudlabel', 2, '000000', 'outline')
                setTextAlignment('hudlabel', 'center')
                setTextFont('hudlabel', 'pixel-latin.ttf')
                setTextItalic('hudlabel', true)
                setTextString('hudlabel', 42)
                text_value = getTextString('hudlabel')
                text_size = getTextSize('hudlabel')
                text_width = getTextWidth('hudlabel')
                text_font = getTextFont('hudlabel')
                text_exists = luaTextExists('hudlabel')
                removeLuaText('hudlabel', false)
            "#,
        )
        .unwrap();

        let api = LuaTextApi::default();
        let mut manager =
            crate::backend::script_runtime::ScriptManager::new(ScriptRuntimeConfig::default());
        api.register_api(&mut manager);
        assert!(manager.load_script(&script_path).unwrap());

        let script = &manager.scripts()[0];
        assert_eq!(
            script.get_global("text_value").unwrap(),
            crate::backend::script_runtime::ScriptValue::String("42".into())
        );
        assert_eq!(
            script.get_global("text_size").unwrap(),
            crate::backend::script_runtime::ScriptValue::Integer(24)
        );
        assert_eq!(
            script.get_global("text_width").unwrap(),
            crate::backend::script_runtime::ScriptValue::Integer(400)
        );
        assert_eq!(
            script.get_global("text_font").unwrap(),
            crate::backend::script_runtime::ScriptValue::String("pixel-latin.ttf".into())
        );
        assert_eq!(
            script.get_global("text_exists").unwrap(),
            crate::backend::script_runtime::ScriptValue::Boolean(true)
        );

        let commands = api.take_commands();
        assert_eq!(commands.len(), 12);
        assert!(
            matches!(commands.first(), Some(LuaTextCommand::Make { tag, text, .. }) if tag == "hudlabel" && text == "Hello Lua")
        );
        assert!(
            matches!(commands.last(), Some(LuaTextCommand::Remove { tag, destroy: false }) if tag == "hudlabel")
        );
    }
}
