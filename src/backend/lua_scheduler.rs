//! Safe Lua timers and numeric property tweens.
use mlua::{Lua, Table, Value, Variadic};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug)]
pub enum LuaSchedulerCommand {
    RunTimer {
        tag: String,
        duration: f32,
        loops: i32,
    },
    CancelTimer(String),
    StartTween {
        tag: String,
        target: String,
        values: Vec<(String, f32)>,
        duration: f32,
        ease: String,
        start_delay: f32,
        on_start: Option<String>,
        on_update: Option<String>,
        on_complete: Option<String>,
        /// Psych's old doTween*/noteTween* helpers dispatch
        /// onTweenCompleted; startTween only runs its option callbacks.
        emit_completed: bool,
    },
    CancelTween(String),
}

#[derive(Clone, Default)]
pub struct LuaSchedulerApi {
    commands: Arc<Mutex<Vec<LuaSchedulerCommand>>>,
}

impl LuaSchedulerApi {
    pub fn register_api(&self, manager: &mut crate::backend::script_runtime::ScriptManager) {
        let shared = Arc::clone(&self.commands);
        manager.register_api(move |lua: &Lua| {
            let commands = Arc::clone(&shared);
            lua.globals().set(
                "runTimer",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let Some(tag) = string_arg(&args, 0) else {
                        return Ok(String::new());
                    };
                    let duration = number_arg(&args, 1).unwrap_or(1.0).clamp(0.001, 3600.0);
                    let loops = number_arg(&args, 2).unwrap_or(1.0).clamp(0.0, 100000.0) as i32;
                    push(
                        &commands,
                        LuaSchedulerCommand::RunTimer {
                            tag: sanitize_tag(&tag),
                            duration,
                            loops,
                        },
                    );
                    Ok(tag)
                })?,
            )?;
            let commands = Arc::clone(&shared);
            lua.globals().set(
                "cancelTimer",
                lua.create_function(move |_lua, tag: String| {
                    push(
                        &commands,
                        LuaSchedulerCommand::CancelTimer(sanitize_tag(&tag)),
                    );
                    Ok(true)
                })?,
            )?;
            let commands = Arc::clone(&shared);
            lua.globals().set(
                "cancelTween",
                lua.create_function(move |_lua, tag: String| {
                    push(
                        &commands,
                        LuaSchedulerCommand::CancelTween(sanitize_tag(&tag)),
                    );
                    Ok(true)
                })?,
            )?;
            for (name, property) in [
                ("doTweenX", "x"),
                ("doTweenY", "y"),
                ("doTweenAngle", "angle"),
                ("doTweenAlpha", "alpha"),
                ("doTweenZoom", "zoom"),
            ] {
                let commands = Arc::clone(&shared);
                lua.globals()
                    .set(name, tween_single_axis(lua, commands, property)?)?;
            }
            let commands = Arc::clone(&shared);
            lua.globals().set(
                "doTweenColor",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let (Some(tag), Some(target), Some(color)) = (
                        string_arg(&args, 0),
                        string_arg(&args, 1),
                        string_arg(&args, 2),
                    ) else {
                        return Ok(None);
                    };
                    let Some((red, green, blue)) = parse_tween_color(&color) else {
                        return Ok(None);
                    };
                    let duration = number_arg(&args, 3).unwrap_or(0.0).clamp(0.0, 3600.0);
                    let ease = string_arg(&args, 4).unwrap_or_else(|| "linear".to_string());
                    push(
                        &commands,
                        LuaSchedulerCommand::StartTween {
                            tag: sanitize_tag(&tag),
                            target: sanitize_target(&target),
                            values: vec![
                                ("color.r".to_string(), red),
                                ("color.g".to_string(), green),
                                ("color.b".to_string(), blue),
                            ],
                            duration,
                            ease,
                            start_delay: 0.0,
                            on_start: None,
                            on_update: None,
                            on_complete: None,
                            emit_completed: true,
                        },
                    );
                    Ok(Some(tag))
                })?,
            )?;
            for (name, property) in [
                ("noteTweenX", "x"),
                ("noteTweenY", "y"),
                ("noteTweenAngle", "angle"),
                ("noteTweenAlpha", "alpha"),
                ("noteTweenDirection", "direction"),
            ] {
                let commands = Arc::clone(&shared);
                lua.globals()
                    .set(name, tween_strum(lua, commands, property)?)?;
            }

            let commands = Arc::clone(&shared);
            lua.globals().set(
                "startTween",
                lua.create_function(move |_lua, args: Variadic<Value>| {
                    let (Some(tag), Some(target)) = (string_arg(&args, 0), string_arg(&args, 1))
                    else {
                        return Ok(None);
                    };
                    let Some(Value::Table(table)) = args.get(2) else {
                        return Ok(None);
                    };
                    let values = table_numeric_values(table);
                    if values.is_empty() {
                        return Ok(None);
                    }
                    let duration = number_arg(&args, 3).unwrap_or(0.0).clamp(0.0, 3600.0);
                    let options = parse_options(args.get(4));
                    push(
                        &commands,
                        LuaSchedulerCommand::StartTween {
                            tag: sanitize_tag(&tag),
                            target: sanitize_target(&target),
                            values,
                            duration,
                            ease: options.ease,
                            start_delay: options.start_delay,
                            on_start: options.on_start,
                            on_update: options.on_update,
                            on_complete: options.on_complete,
                            emit_completed: false,
                        },
                    );
                    Ok(Some(tag))
                })?,
            )?;
            Ok(())
        });
    }
    pub fn take_commands(&self) -> Vec<LuaSchedulerCommand> {
        self.commands
            .lock()
            .map(|mut commands| std::mem::take(&mut *commands))
            .unwrap_or_default()
    }
    pub fn clear(&self) {
        self.take_commands();
    }
}

fn tween_single_axis(
    lua: &Lua,
    commands: Arc<Mutex<Vec<LuaSchedulerCommand>>>,
    property: &'static str,
) -> mlua::Result<mlua::Function> {
    lua.create_function(move |_lua, args: Variadic<Value>| {
        let (Some(tag), Some(target), Some(value)) = (
            string_arg(&args, 0),
            string_arg(&args, 1),
            number_arg(&args, 2),
        ) else {
            return Ok(None);
        };
        let duration = number_arg(&args, 3).unwrap_or(0.0).clamp(0.0, 3600.0);
        let ease = string_arg(&args, 4).unwrap_or_else(|| "linear".to_string());
        push(
            &commands,
            LuaSchedulerCommand::StartTween {
                tag: sanitize_tag(&tag),
                target: sanitize_target(&target),
                values: vec![(property.to_string(), value)],
                duration,
                ease,
                start_delay: 0.0,
                on_start: None,
                on_update: None,
                on_complete: None,
                emit_completed: true,
            },
        );
        Ok(Some(tag))
    })
}

fn tween_strum(
    lua: &Lua,
    commands: Arc<Mutex<Vec<LuaSchedulerCommand>>>,
    property: &'static str,
) -> mlua::Result<mlua::Function> {
    lua.create_function(move |_lua, args: Variadic<Value>| {
        let (Some(tag), Some(index), Some(value)) = (
            string_arg(&args, 0),
            number_arg(&args, 1),
            number_arg(&args, 2),
        ) else {
            return Ok(None);
        };
        if index < 0.0 || index.fract() != 0.0 {
            return Ok(None);
        }
        let duration = number_arg(&args, 3).unwrap_or(0.0).clamp(0.0, 3600.0);
        let ease = string_arg(&args, 4).unwrap_or_else(|| "linear".to_string());
        push(
            &commands,
            LuaSchedulerCommand::StartTween {
                tag: sanitize_tag(&tag),
                target: format!("strumLineNotes[{}]", index as usize),
                values: vec![(property.to_string(), value)],
                duration,
                ease,
                start_delay: 0.0,
                on_start: None,
                on_update: None,
                on_complete: None,
                emit_completed: true,
            },
        );
        Ok(Some(tag))
    })
}

fn parse_tween_color(value: &str) -> Option<(f32, f32, f32)> {
    let raw = value
        .trim()
        .trim_start_matches('#')
        .trim_start_matches("0x")
        .trim_start_matches("0X");
    if raw.len() != 6 {
        return None;
    }
    let packed = u32::from_str_radix(raw, 16).ok()?;
    Some((
        ((packed >> 16) & 0xff) as f32 / 255.0,
        ((packed >> 8) & 0xff) as f32 / 255.0,
        (packed & 0xff) as f32 / 255.0,
    ))
}

#[derive(Default)]
struct TweenOptions {
    ease: String,
    start_delay: f32,
    on_start: Option<String>,
    on_update: Option<String>,
    on_complete: Option<String>,
}

fn parse_options(value: Option<&Value>) -> TweenOptions {
    let Some(Value::Table(table)) = value else {
        return TweenOptions {
            ease: "linear".into(),
            ..TweenOptions::default()
        };
    };
    let callback = |name: &str| {
        table
            .get::<String>(name)
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    TweenOptions {
        ease: table
            .get::<String>("ease")
            .unwrap_or_else(|_| "linear".into()),
        start_delay: table
            .get::<f32>("startDelay")
            .unwrap_or(0.0)
            .clamp(0.0, 3600.0),
        on_start: callback("onStart"),
        on_update: callback("onUpdate"),
        on_complete: callback("onComplete"),
    }
}
fn table_numeric_values(table: &Table) -> Vec<(String, f32)> {
    table
        .clone()
        .pairs::<Value, Value>()
        .filter_map(|pair| {
            let (key, value) = pair.ok()?;
            let Value::String(key) = key else {
                return None;
            };
            let value = value_number(&value)?;
            let key = key.to_string_lossy();
            (!key.is_empty()).then_some((key, value))
        })
        .take(16)
        .collect()
}
fn value_number(value: &Value) -> Option<f32> {
    match value {
        Value::Integer(v) => Some(*v as f32),
        Value::Number(v) if v.is_finite() => Some(*v as f32),
        _ => None,
    }
}
fn string_arg(args: &[Value], index: usize) -> Option<String> {
    match args.get(index)? {
        Value::String(v) => Some(v.to_string_lossy()),
        _ => None,
    }
}
fn number_arg(args: &[Value], index: usize) -> Option<f32> {
    value_number(args.get(index)?)
}
fn push(commands: &Arc<Mutex<Vec<LuaSchedulerCommand>>>, command: LuaSchedulerCommand) {
    if let Ok(mut commands) = commands.lock() {
        commands.push(command);
    }
}
fn sanitize_tag(tag: &str) -> String {
    tag.replace('.', "")
}

fn sanitize_target(target: &str) -> String {
    target.trim().to_string()
}

#[derive(Clone, Debug)]
pub struct LuaTimer {
    pub tag: String,
    duration: f32,
    elapsed: f32,
    loops: i32,
    completed: i32,
}
impl LuaTimer {
    pub fn new(tag: String, duration: f32, loops: i32) -> Self {
        Self {
            tag,
            duration: duration.max(0.001),
            elapsed: 0.0,
            loops: loops.max(0),
            completed: 0,
        }
    }
    pub fn advance(&mut self, elapsed: f32) -> Vec<(String, i64, i64)> {
        self.elapsed += elapsed.max(0.0);
        let mut callbacks = Vec::new();
        while self.elapsed >= self.duration
            && (self.loops == 0 || self.completed < self.loops)
            && callbacks.len() < 128
        {
            self.elapsed -= self.duration;
            self.completed += 1;
            let left = if self.loops == 0 {
                0
            } else {
                self.loops.saturating_sub(self.completed)
            };
            callbacks.push((self.tag.clone(), self.loops as i64, left as i64));
        }
        callbacks
    }
    pub fn finished(&self) -> bool {
        self.loops > 0 && self.completed >= self.loops
    }
}

#[derive(Clone, Debug)]
pub struct LuaTweenProperty {
    pub property: String,
    pub start: f32,
    pub end: f32,
}
#[derive(Clone, Debug)]
pub struct LuaTween {
    pub tag: String,
    pub target: String,
    pub properties: Vec<LuaTweenProperty>,
    duration: f32,
    elapsed: f32,
    start_delay: f32,
    ease: String,
    pub on_start: Option<String>,
    pub on_update: Option<String>,
    pub on_complete: Option<String>,
    pub emit_completed: bool,
    started: bool,
}
impl LuaTween {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        tag: String,
        target: String,
        properties: Vec<LuaTweenProperty>,
        duration: f32,
        ease: String,
        start_delay: f32,
        on_start: Option<String>,
        on_update: Option<String>,
        on_complete: Option<String>,
        emit_completed: bool,
    ) -> Self {
        Self {
            tag,
            target,
            properties,
            duration: duration.max(0.0),
            elapsed: 0.0,
            start_delay: start_delay.max(0.0),
            ease,
            on_start,
            on_update,
            on_complete,
            emit_completed,
            started: false,
        }
    }
    /// Returns (property values, started this frame, finished).
    pub fn advance(&mut self, elapsed: f32) -> (Vec<(String, f32)>, bool, bool) {
        let mut delta = elapsed.max(0.0);
        if self.start_delay > 0.0 {
            let used = delta.min(self.start_delay);
            self.start_delay -= used;
            delta -= used;
            if self.start_delay > 0.0 {
                return (Vec::new(), false, false);
            }
        }
        let started = !self.started;
        self.started = true;
        self.elapsed += delta;
        let progress = if self.duration <= f32::EPSILON {
            1.0
        } else {
            (self.elapsed / self.duration).clamp(0.0, 1.0)
        };
        let eased = ease_value(&self.ease, progress);
        (
            self.properties
                .iter()
                .map(|p| (p.property.clone(), p.start + (p.end - p.start) * eased))
                .collect(),
            started,
            progress >= 1.0,
        )
    }
}
pub fn ease_value(name: &str, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    match name.to_ascii_lowercase().replace(['_', '-'], "").as_str() {
        "quadin" => t * t,
        "quadout" => 1.0 - (1.0 - t).powi(2),
        "quadinout" => {
            if t < 0.5 {
                2.0 * t * t
            } else {
                1.0 - (-2.0 * t + 2.0).powi(2) * 0.5
            }
        }
        "cubein" | "cubicin" => t.powi(3),
        "cubeout" | "cubicout" => 1.0 - (1.0 - t).powi(3),
        "cubeinout" | "cubicinout" => {
            if t < 0.5 {
                4.0 * t.powi(3)
            } else {
                1.0 - (-2.0 * t + 2.0).powi(3) * 0.5
            }
        }
        "quartin" => t.powi(4),
        "quartout" => 1.0 - (1.0 - t).powi(4),
        "quintin" => t.powi(5),
        "quintout" => 1.0 - (1.0 - t).powi(5),
        "sinein" => 1.0 - (t * std::f32::consts::FRAC_PI_2).cos(),
        "sineout" => (t * std::f32::consts::FRAC_PI_2).sin(),
        "sineinout" => -((std::f32::consts::PI * t).cos() - 1.0) * 0.5,
        "expoin" => {
            if t <= 0.0 {
                0.0
            } else {
                2.0_f32.powf(10.0 * t - 10.0)
            }
        }
        "expoout" => {
            if t >= 1.0 {
                1.0
            } else {
                1.0 - 2.0_f32.powf(-10.0 * t)
            }
        }
        "circin" => 1.0 - (1.0 - t * t).sqrt(),
        "circout" => (1.0 - (t - 1.0).powi(2)).sqrt(),
        "smoothstep" | "smooth" => t * t * (3.0 - 2.0 * t),
        _ => t,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn psych_do_tween_color_queues_rgb_channel_tween() {
        use crate::backend::script_runtime::{ScriptManager, ScriptRuntimeConfig};
        use std::fs;
        let path = std::env::temp_dir().join(format!("lua-color-tween-{}.lua", std::process::id()));
        fs::write(
            &path,
            r#"
                color_tag = doTweenColor('warmup', 'label', 'FF8000', 1.5, 'quadOut')
            "#,
        )
        .unwrap();

        let api = LuaSchedulerApi::default();
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        api.register_api(&mut manager);
        assert!(manager.load_script(&path).unwrap());
        let _ = fs::remove_file(path);

        assert_eq!(
            manager.scripts()[0].get_global("color_tag").unwrap(),
            crate::backend::script_runtime::ScriptValue::String("warmup".into())
        );
        let commands = api.take_commands();
        assert_eq!(commands.len(), 1);
        assert!(matches!(
            &commands[0],
            LuaSchedulerCommand::StartTween { tag, target, values, duration, ease, .. }
                if tag == "warmup" && target == "label" && *duration == 1.5
                && ease == "quadOut" && values.len() == 3
                && values[0].0 == "color.r" && values[0].1 == 1.0
                && values[1].0 == "color.g" && (values[1].1 - 128.0 / 255.0).abs() < 0.0001
                && values[2].0 == "color.b" && values[2].1 == 0.0
        ));
    }

    #[test]
    fn tween_color_parser_accepts_hash_and_hex_prefixes() {
        assert_eq!(parse_tween_color("FF0000"), Some((1.0, 0.0, 0.0)));
        assert_eq!(parse_tween_color("#00FF00"), Some((0.0, 1.0, 0.0)));
        assert_eq!(parse_tween_color("0x0000FF"), Some((0.0, 0.0, 1.0)));
        assert_eq!(parse_tween_color("invalid"), None);
    }

    #[test]
    fn timer_repeats_exactly_and_reports_remaining_loops() {
        let mut t = LuaTimer::new("tick".into(), 0.5, 3);
        assert_eq!(t.advance(0.5), vec![("tick".into(), 3, 2)]);
        assert_eq!(
            t.advance(1.0),
            vec![("tick".into(), 3, 1), ("tick".into(), 3, 0)]
        );
        assert!(t.finished());
    }
    #[test]
    fn timer_zero_loops_repeats_until_cancelled() {
        let mut t = LuaTimer::new("repeat".into(), 0.25, 0);
        assert_eq!(t.advance(0.75).len(), 3);
        assert!(!t.finished());
    }
    #[test]
    fn tween_respects_delay_duration_and_easing() {
        let mut t = LuaTween::new(
            "move".into(),
            "sprite".into(),
            vec![LuaTweenProperty {
                property: "x".into(),
                start: 0.0,
                end: 100.0,
            }],
            1.0,
            "quadIn".into(),
            0.5,
            None,
            None,
            None,
            true,
        );
        assert!(t.advance(0.25).0.is_empty());
        let (v, started, done) = t.advance(0.5);
        assert!(started);
        assert!(!done);
        assert!((v[0].1 - 6.25).abs() < 0.001);
        let (v, started, done) = t.advance(0.75);
        assert!(!started);
        assert!(done);
        assert!((v[0].1 - 100.0).abs() < 0.001);
    }
    #[test]
    fn tween_options_parse_psych_callbacks() {
        let lua = Lua::new();
        let table = lua.create_table().unwrap();
        table.set("ease", "sineOut").unwrap();
        table.set("startDelay", 0.25_f32).unwrap();
        table.set("onStart", "onMoveStart").unwrap();
        table.set("onUpdate", " ").unwrap();
        table.set("onComplete", "onMoveDone").unwrap();

        let options = parse_options(Some(&Value::Table(table)));
        assert_eq!(options.ease, "sineOut");
        assert!((options.start_delay - 0.25).abs() < f32::EPSILON);
        assert_eq!(options.on_start.as_deref(), Some("onMoveStart"));
        assert_eq!(options.on_update, None);
        assert_eq!(options.on_complete.as_deref(), Some("onMoveDone"));

        let defaults = parse_options(None);
        assert_eq!(defaults.ease, "linear");
        assert_eq!(defaults.on_start, None);
        assert_eq!(defaults.on_update, None);
        assert_eq!(defaults.on_complete, None);
    }

    #[test]
    fn easing_functions_preserve_endpoints() {
        for name in [
            "linear",
            "quadIn",
            "quadOut",
            "quadInOut",
            "cubeIn",
            "sineOut",
            "expoIn",
            "circOut",
        ] {
            assert_eq!(ease_value(name, 0.0), 0.0, "{}", name);
            assert!((ease_value(name, 1.0) - 1.0).abs() < 0.0001, "{}", name);
        }
    }
    #[test]
    fn psych_timer_and_tween_api_enqueue_expected_commands() {
        use crate::backend::script_runtime::{ScriptManager, ScriptRuntimeConfig};
        use std::fs;
        let path = std::env::temp_dir().join(format!("lua-scheduler-{}.lua", std::process::id()));
        fs::write(
            &path,
            r#"
            runTimer('pulse',0.5,3)
            doTweenX('move','sprite',100,2,'quadInOut')
            noteTweenX('laneX', 0, 250, 1, 'linear')
            noteTweenY('laneY', 1, 300, 1, 'quadOut')
            noteTweenAngle('laneAngle', 2, 45, 1, 'sineInOut')
            noteTweenAlpha('laneAlpha', 3, 0.4, 1, 'linear')
            noteTweenDirection('laneDirection', 4, 180, 1, 'linear')
            startTween('fade','sprite',{alpha=0.2,y=80},1,{ease='sineOut',startDelay=0.25,onStart='fadeStart',onUpdate='fadeUpdate',onComplete='fadeDone'})
            cancelTimer('old')
            cancelTween('oldTween')
        "#,
        )
        .unwrap();
        let api = LuaSchedulerApi::default();
        let mut manager = ScriptManager::new(ScriptRuntimeConfig::default());
        api.register_api(&mut manager);
        assert!(manager.load_script(&path).unwrap());
        let commands = api.take_commands();
        let _ = fs::remove_file(path);
        assert_eq!(commands.len(), 10);
        assert!(
            matches!(&commands[0],LuaSchedulerCommand::RunTimer{tag,duration,loops} if tag=="pulse" && *duration==0.5 && *loops==3)
        );
        assert!(
            matches!(&commands[1],LuaSchedulerCommand::StartTween{tag,target,values,ease,..} if tag=="move" && target=="sprite" && values[0]==("x".into(),100.0) && ease=="quadInOut")
        );
        for (command, expected_tag, expected_target, expected_property, expected_value) in [
            (&commands[2], "laneX", "strumLineNotes[0]", "x", 250.0),
            (&commands[3], "laneY", "strumLineNotes[1]", "y", 300.0),
            (
                &commands[4],
                "laneAngle",
                "strumLineNotes[2]",
                "angle",
                45.0,
            ),
            (&commands[5], "laneAlpha", "strumLineNotes[3]", "alpha", 0.4),
            (
                &commands[6],
                "laneDirection",
                "strumLineNotes[4]",
                "direction",
                180.0,
            ),
        ] {
            assert!(
                matches!(command, LuaSchedulerCommand::StartTween { tag, target, values, .. }
                if tag == expected_tag && target == expected_target
                && values.first().is_some_and(|value| value == &(expected_property.to_string(), expected_value)))
            );
        }
        assert!(matches!(
            &commands[7],
            LuaSchedulerCommand::StartTween {
                tag,
                values,
                start_delay,
                on_start,
                on_update,
                on_complete,
                emit_completed,
                ..
            } if tag == "fade"
                && values.len() == 2
                && *start_delay == 0.25
                && on_start.as_deref() == Some("fadeStart")
                && on_update.as_deref() == Some("fadeUpdate")
                && on_complete.as_deref() == Some("fadeDone")
                && !*emit_completed
        ));
        assert!(matches!(&commands[8],LuaSchedulerCommand::CancelTimer(tag) if tag=="old"));
        assert!(matches!(&commands[9],LuaSchedulerCommand::CancelTween(tag) if tag=="oldTween"));
    }
}
