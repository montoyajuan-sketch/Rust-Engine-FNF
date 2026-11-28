#![allow(non_snake_case, dead_code)]

use crate::backend::mod_support;
use serde::Deserialize;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct ChartNote {
    pub strumTime: f32,
    /// Psych global lane: 0..3 = boyfriend, 4..7 = opponent.
    pub noteData: usize,
    pub mustPress: bool,
    pub sustainLength: f32,
    pub noteType: String,
    /// Section altAnim applies to opponent notes in Psych Engine.
    pub altAnim: bool,
    /// Section gfSection redirects notes to the girlfriend character.
    pub gfNote: bool,
}

#[derive(Clone, Debug)]
pub struct BpmChange {
    pub songTime: f32,
    pub stepTime: f32,
    pub bpm: f32,
}

#[derive(Clone, Debug)]
pub struct ChartSection {
    pub songTime: f32,
    pub mustHitSection: bool,
    pub gfSection: bool,
    pub altAnim: bool,
}

#[derive(Clone, Debug)]
pub struct ChartEvent {
    pub strumTime: f32,
    pub name: String,
    pub value1: String,
    pub value2: String,
}

#[derive(Clone, Debug)]
pub struct SongChart {
    pub song: String,
    pub bpm: f32,
    pub speed: f32,
    pub needsVoices: bool,
    pub player1: String,
    pub player2: String,
    pub gfVersion: String,
    pub stage: String,
    pub format: String,
    pub arrowSkin: Option<String>,
    pub splashSkin: Option<String>,
    pub disableNoteRGB: bool,
    /// Fallen OS chart-level gameplay modes from Psych's extended Song schema.
    pub pendulumMode: bool,
    pub sawbladesMode: bool,
    pub notes: Vec<ChartNote>,
    pub bpmChanges: Vec<BpmChange>,
    pub sections: Vec<ChartSection>,
    pub events: Vec<ChartEvent>,
    pub songLength: f32,
    pub chartPath: PathBuf,
}

#[derive(Deserialize)]
struct RawSong {
    #[serde(default)]
    song: String,
    #[serde(default = "default_bpm")]
    bpm: f32,
    #[serde(default = "default_speed")]
    speed: f32,
    #[serde(default = "default_true")]
    needsVoices: bool,
    #[serde(default = "default_boyfriend")]
    player1: String,
    #[serde(default = "default_opponent")]
    player2: String,
    #[serde(default = "default_girlfriend")]
    gfVersion: String,
    #[serde(default)]
    stage: String,
    #[serde(default)]
    format: String,
    #[serde(default)]
    arrowSkin: Option<String>,
    #[serde(default)]
    splashSkin: Option<String>,
    #[serde(default)]
    disableNoteRGB: bool,
    #[serde(default)]
    pendulumMode: bool,
    #[serde(default)]
    sawbladesMode: bool,
    #[serde(default)]
    notes: Vec<RawSection>,
    #[serde(default)]
    events: Vec<Value>,
}

#[derive(Deserialize)]
struct RawSection {
    #[serde(default)]
    sectionNotes: Vec<Vec<Value>>,
    #[serde(default)]
    mustHitSection: bool,
    #[serde(default = "default_section_beats")]
    sectionBeats: f32,
    #[serde(default)]
    bpm: Option<f32>,
    #[serde(default)]
    changeBPM: bool,
    #[serde(default)]
    gfSection: bool,
    #[serde(default)]
    altAnim: bool,
}

fn default_bpm() -> f32 {
    100.0
}
fn default_speed() -> f32 {
    1.0
}
fn default_true() -> bool {
    true
}
fn default_boyfriend() -> String {
    "bf".to_string()
}
fn default_opponent() -> String {
    "dad".to_string()
}
fn default_girlfriend() -> String {
    "gf".to_string()
}
fn default_section_beats() -> f32 {
    4.0
}

impl SongChart {
    pub fn load_from_json(path: &Path) -> Result<Self, String> {
        let raw = fs::read_to_string(path)
            .map_err(|error| format!("No se pudo leer el JSON: {error}"))?;

        let root: Value =
            serde_json::from_str(&raw).map_err(|error| format!("JSON inválido: {error}"))?;

        // Psych Engine stores its chart under { "song": { ... } }.
        let mut song_value = root
            .get("song")
            .filter(|value| value.is_object())
            .cloned()
            .unwrap_or(root);

        // Psych 1.0.4 writes optional strings as explicit null in some charts
        // (for example gfVersion). Missing fields already use serde defaults,
        // so normalize only explicit nulls to the same defaults.
        if let Some(song_object) = song_value.as_object_mut() {
            if song_object.get("events").is_none_or(Value::is_null) {
                song_object.insert("events".to_string(), Value::Array(Vec::new()));
            }

            for (field, default) in [
                ("song", ""),
                ("player1", "bf"),
                ("player2", "dad"),
                ("gfVersion", "gf"),
                ("stage", ""),
                ("format", ""),
            ] {
                if song_object.get(field).is_some_and(Value::is_null) {
                    song_object.insert(field.to_string(), Value::String(default.to_string()));
                }
            }
        }

        let raw_song: RawSong = serde_json::from_value(song_value).map_err(|error| {
            format!("El JSON no tiene el formato de una canción Psych: {error}")
        })?;

        if raw_song.notes.is_empty() {
            return Err("El chart no contiene secciones de notas.".to_string());
        }

        let bpm = if raw_song.bpm.is_finite() && raw_song.bpm > 0.0 {
            raw_song.bpm
        } else {
            100.0
        };
        let speed = if raw_song.speed.is_finite() && raw_song.speed > 0.0 {
            raw_song.speed
        } else {
            1.0
        };

        let is_psych_v1 = raw_song.format.starts_with("psych_v1");
        let mut notes = Vec::new();
        let mut bpmChanges = Vec::new();
        let mut sections = Vec::with_capacity(raw_song.notes.len());
        let mut events = parse_chart_events(&raw_song.events);
        events.extend(load_external_events(path));
        let mut current_bpm = bpm;
        let mut section_song_time = 0.0f32;
        let mut section_step_time = 0.0f32;
        let mut max_note_time = 0.0f32;

        for section in &raw_song.notes {
            if section.changeBPM
                && let Some(next_bpm) = section.bpm
                && next_bpm.is_finite()
                && next_bpm > 0.0
                && (next_bpm - current_bpm).abs() > f32::EPSILON
            {
                current_bpm = next_bpm;
                bpmChanges.push(BpmChange {
                    songTime: section_song_time,
                    stepTime: section_step_time,
                    bpm: current_bpm,
                });
            }

            sections.push(ChartSection {
                songTime: section_song_time,
                mustHitSection: section.mustHitSection,
                gfSection: section.gfSection,
                altAnim: section.altAnim,
            });

            for raw_note in &section.sectionNotes {
                if raw_note.len() < 2 {
                    continue;
                }

                let strumTime = raw_note[0].as_f64().unwrap_or(-1.0) as f32;
                let raw_lane = raw_note[1]
                    .as_i64()
                    .or_else(|| raw_note[1].as_f64().map(|number| number as i64))
                    .unwrap_or(-1);

                if strumTime < 0.0 || !strumTime.is_finite() {
                    continue;
                }
                if raw_lane < 0 {
                    // Psych Song.loadFromJson() converts legacy negative-lane
                    // event notes into ordinary chart events when events is null.
                    if let Some(event_name) = raw_note.get(2).map(value_to_event_string)
                        && !event_name.is_empty()
                    {
                        events.push(ChartEvent {
                            strumTime,
                            name: event_name,
                            value1: raw_note
                                .get(3)
                                .map(value_to_event_string)
                                .unwrap_or_default(),
                            value2: raw_note
                                .get(4)
                                .map(value_to_event_string)
                                .unwrap_or_default(),
                        });
                    }
                    continue;
                }

                let raw_lane = raw_lane as usize;
                let (noteData, mustPress) = if is_psych_v1 {
                    let global_lane = raw_lane % 8;
                    (global_lane, global_lane < 4)
                } else {
                    // Same conversion used by Song.convert() in Psych Engine.
                    let gottaHitNote = if raw_lane < 4 {
                        section.mustHitSection
                    } else {
                        !section.mustHitSection
                    };
                    let global_lane = (raw_lane % 4) + if gottaHitNote { 0 } else { 4 };
                    (global_lane, gottaHitNote)
                };

                let sustainLength = raw_note
                    .get(2)
                    .and_then(|value| value.as_f64())
                    .unwrap_or(0.0) as f32;
                let sustainLength = sustainLength.max(0.0);

                let noteType = raw_note
                    .get(3)
                    .map(note_type_from_value)
                    .unwrap_or_default();
                let altAnim = section.altAnim && !mustPress;
                let gfNote = section.gfSection && mustPress == section.mustHitSection;

                max_note_time = max_note_time.max(strumTime + sustainLength);
                notes.push(ChartNote {
                    strumTime,
                    noteData,
                    mustPress,
                    sustainLength,
                    noteType,
                    altAnim,
                    gfNote,
                });
            }

            let beats = if section.sectionBeats.is_finite() && section.sectionBeats > 0.0 {
                section.sectionBeats
            } else {
                4.0
            };
            let step_crochet = 60_000.0 / current_bpm / 4.0;
            section_song_time += beats * 4.0 * step_crochet;
            section_step_time += beats * 4.0;
        }

        notes.sort_by(|a, b| a.strumTime.total_cmp(&b.strumTime));
        events.sort_by(|a, b| a.strumTime.total_cmp(&b.strumTime));
        if notes.is_empty() {
            return Err("No encontré notas válidas en el chart.".to_string());
        }

        let song = if raw_song.song.trim().is_empty() {
            path.file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or("Unknown Song")
                .to_string()
        } else {
            raw_song.song
        };

        let songLength = max_note_time.max(section_song_time).max(1_000.0) + 3_000.0;

        Ok(Self {
            song,
            bpm,
            speed,
            needsVoices: raw_song.needsVoices,
            player1: raw_song.player1,
            player2: raw_song.player2,
            gfVersion: raw_song.gfVersion,
            stage: raw_song.stage,
            format: if raw_song.format.is_empty() {
                "legacy".to_string()
            } else {
                raw_song.format
            },
            arrowSkin: raw_song.arrowSkin,
            splashSkin: raw_song.splashSkin,
            disableNoteRGB: raw_song.disableNoteRGB,
            pendulumMode: raw_song.pendulumMode,
            sawbladesMode: raw_song.sawbladesMode,
            notes,
            bpmChanges,
            sections,
            events,
            songLength,
            chartPath: path.to_path_buf(),
        })
    }
}

fn load_external_events(chart_path: &Path) -> Vec<ChartEvent> {
    if chart_path
        .file_stem()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("events"))
    {
        return Vec::new();
    }

    let Some(parent) = chart_path.parent() else {
        return Vec::new();
    };
    let event_path = parent.join("events.json");
    let Ok(raw) = fs::read_to_string(event_path) else {
        return Vec::new();
    };
    let Ok(root) = serde_json::from_str::<Value>(&raw) else {
        return Vec::new();
    };
    let song_value = root
        .get("song")
        .filter(|value| value.is_object())
        .unwrap_or(&root);
    let Some(raw_events) = song_value.get("events").and_then(Value::as_array) else {
        return Vec::new();
    };

    parse_chart_events(raw_events)
}

fn parse_chart_events(raw_events: &[Value]) -> Vec<ChartEvent> {
    let mut parsed = Vec::new();

    for group in raw_events {
        let Some(parts) = group.as_array() else {
            // Also accept the object-based representation used by newer
            // Psych chart serializers.
            let Some(time) = group
                .get("t")
                .or_else(|| group.get("time"))
                .and_then(Value::as_f64)
            else {
                continue;
            };
            let event_list = group
                .get("e")
                .or_else(|| group.get("events"))
                .and_then(Value::as_array);
            if let Some(event_list) = event_list {
                for event in event_list {
                    let name = event
                        .get("n")
                        .or_else(|| event.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let value1 = event
                        .get("v1")
                        .or_else(|| event.get("value1"))
                        .map(value_to_event_string)
                        .unwrap_or_default();
                    let value2 = event
                        .get("v2")
                        .or_else(|| event.get("value2"))
                        .map(value_to_event_string)
                        .unwrap_or_default();
                    if !name.is_empty() {
                        parsed.push(ChartEvent {
                            strumTime: time as f32,
                            name: name.to_string(),
                            value1,
                            value2,
                        });
                    }
                }
            }
            continue;
        };

        let Some(time) = parts.first().and_then(Value::as_f64) else {
            continue;
        };
        let Some(payload) = parts.get(1) else {
            continue;
        };

        let event_list = payload
            .as_array()
            .or_else(|| payload.get("value").and_then(Value::as_array))
            .or_else(|| payload.get("events").and_then(Value::as_array));

        let Some(event_list) = event_list else {
            continue;
        };

        for event in event_list {
            let (name, value1, value2) = if let Some(values) = event.as_array() {
                (
                    values.first().and_then(Value::as_str).unwrap_or(""),
                    values.get(1).map(value_to_event_string).unwrap_or_default(),
                    values.get(2).map(value_to_event_string).unwrap_or_default(),
                )
            } else {
                (
                    event
                        .get("n")
                        .or_else(|| event.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                    event
                        .get("v1")
                        .or_else(|| event.get("value1"))
                        .map(value_to_event_string)
                        .unwrap_or_default(),
                    event
                        .get("v2")
                        .or_else(|| event.get("value2"))
                        .map(value_to_event_string)
                        .unwrap_or_default(),
                )
            };

            if !name.is_empty() {
                parsed.push(ChartEvent {
                    strumTime: time as f32,
                    name: name.to_string(),
                    value1,
                    value2,
                });
            }
        }
    }

    parsed.sort_by(|a, b| a.strumTime.total_cmp(&b.strumTime));
    parsed
}

fn value_to_event_string(value: &Value) -> String {
    match value {
        Value::String(value) => value.clone(),
        Value::Null => String::new(),
        _ => value.to_string(),
    }
}

fn note_type_from_value(value: &Value) -> String {
    if let Some(text) = value.as_str() {
        return text.to_string();
    }

    const DEFAULT_NOTE_TYPES: [&str; 6] = [
        "",
        "Alt Animation",
        "Hey!",
        "Hurt Note",
        "GF Sing",
        "No Animation",
    ];

    value
        .as_i64()
        .and_then(|index| DEFAULT_NOTE_TYPES.get(index.max(0) as usize))
        .unwrap_or(&"")
        .to_string()
}

/// Search beside the chart and through the usual Psych songs folder layout.
pub fn find_song_audio(chart_path: &Path, song_name: &str, file_name: &str) -> Option<PathBuf> {
    let song_folder = chart_path
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or(song_name);

    let slug = format_song_path(song_folder);
    let song_slug = format_song_path(song_name);
    let mut song_names = vec![slug];
    if !song_names.iter().any(|name| name == &song_slug) {
        song_names.push(song_slug);
    }

    // Resolve the standard Psych songs/<song>/ path through the active mod,
    // enabled global packs and the base assets folder before checking chart
    // ancestors. This lets global mods provide replacement music/voices too.
    for name in &song_names {
        for extension in ["ogg", "wav", "mp3"] {
            let logical_path = Path::new("assets")
                .join("songs")
                .join(name)
                .join(format!("{file_name}.{extension}"));
            let candidate = if let Some(owner) = mod_support::asset_owner_for_path(chart_path) {
                mod_support::resolve_asset_path_from_mod(&logical_path, Some(&owner))
            } else {
                mod_support::resolve_asset_path(&logical_path)
            };
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    let chart_dir = chart_path.parent()?;
    for ancestor in chart_dir.ancestors().take(7) {
        for name in &song_names {
            let song_dir = ancestor.join("songs").join(name);
            for extension in ["ogg", "wav", "mp3"] {
                let candidate = song_dir.join(format!("{file_name}.{extension}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }

        for extension in ["ogg", "wav", "mp3"] {
            let candidate = ancestor.join(format!("{file_name}.{extension}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}

fn format_song_path(value: &str) -> String {
    value.trim().to_lowercase().replace([' ', '_'], "-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_psych_wrapper_and_global_lanes() {
        let path = std::env::temp_dir().join("rust-engine-psych-v1-test.json");
        fs::write(
            &path,
            r#"{
                "song": {
                    "song": "Test Song",
                    "bpm": 120,
                    "format": "psych_v1",
                    "notes": [{
                        "mustHitSection": false,
                        "gfSection": true,
                        "altAnim": true,
                        "sectionNotes": [
                            [1000, 0, 0],
                            [1200, 4, 250, "Alt Animation"]
                        ]
                    }]
                }
            }"#,
        )
        .unwrap();

        let chart = SongChart::load_from_json(&path).unwrap();
        assert_eq!(chart.song, "Test Song");
        assert_eq!(chart.notes.len(), 2);
        assert_eq!(chart.notes[0].noteData, 0);
        assert!(chart.notes[0].mustPress);
        assert_eq!(chart.notes[1].noteData, 4);
        assert!(!chart.notes[1].mustPress);
        assert_eq!(chart.notes[1].noteType, "Alt Animation");
        assert!(chart.notes[1].altAnim);
        assert!(chart.notes[1].gfNote);
        assert!(!chart.notes[0].altAnim);
        assert!(!chart.notes[0].gfNote);

        let _ = fs::remove_file(path);
    }

    #[test]
    fn parses_real_blammable_chart_and_finds_inst() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let chart_path = root.join("assets/data/blammed/blammed.json");
        if !chart_path.exists() {
            return;
        }

        let chart = SongChart::load_from_json(&chart_path).unwrap();
        assert_eq!(chart.song, "Blammed");
        assert!(chart.notes.len() > 100);
        assert!(chart.notes.iter().any(|note| note.mustPress));
        assert!(chart.notes.iter().any(|note| !note.mustPress));
        assert!(find_song_audio(&chart_path, &chart.song, "Inst").is_some());
        assert!(find_song_audio(&chart_path, &chart.song, "Voices-Player").is_some());
        assert!(find_song_audio(&chart_path, &chart.song, "Voices-Opponent").is_some());
    }

    #[test]
    fn parses_psych_camera_events_in_legacy_event_groups() {
        let events = vec![serde_json::json!([
            56181.818,
            [
                ["Camera Follow Pos", "570", "550"],
                ["Add Camera Zoom", "", ""],
                ["Set Property", "cameraSpeed", "2"]
            ]
        ])];

        let parsed = parse_chart_events(&events);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].name, "Camera Follow Pos");
        assert_eq!(parsed[0].strumTime, 56181.818);
        assert_eq!(parsed[0].value1, "570");
        assert_eq!(parsed[0].value2, "550");
        assert_eq!(parsed[1].name, "Add Camera Zoom");
        assert_eq!(parsed[2].name, "Set Property");
        assert_eq!(parsed[2].value1, "cameraSpeed");
        assert_eq!(parsed[2].value2, "2");
    }

    #[test]
    fn song_chart_retains_camera_sections_and_events() {
        let path = std::env::temp_dir().join("rust-engine-camera-chart-test.json");
        fs::write(
            &path,
            r#"{
                "song": {
                    "song": "Camera Test",
                    "bpm": 120,
                    "notes": [
                        {
                            "mustHitSection": true,
                            "gfSection": false,
                            "sectionNotes": [[500, 0, 0]]
                        },
                        {
                            "mustHitSection": false,
                            "gfSection": true,
                            "sectionNotes": [[2500, 4, 0]]
                        }
                    ],
                    "events": [
                        [1000, [["Camera Follow Pos", "570", "550"]]]
                    ]
                }
            }"#,
        )
        .unwrap();

        let chart = SongChart::load_from_json(&path).unwrap();
        assert_eq!(chart.sections.len(), 2);
        assert!(chart.sections[0].mustHitSection);
        assert!(chart.sections[1].gfSection);
        assert_eq!(chart.sections[1].songTime, 2000.0);
        assert_eq!(chart.events.len(), 1);
        assert_eq!(chart.events[0].name, "Camera Follow Pos");
        assert_eq!(chart.events[0].value1, "570");
        assert_eq!(chart.events[0].value2, "550");

        let _ = fs::remove_file(path);
    }

    #[test]
    fn parses_object_based_psych_camera_events() {
        let events = vec![serde_json::json!({
            "t": 1000.0,
            "e": [{
                "n": "Camera Follow Pos",
                "v1": "320",
                "v2": "240"
            }]
        })];

        let parsed = parse_chart_events(&events);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "Camera Follow Pos");
        assert_eq!(parsed[0].value1, "320");
        assert_eq!(parsed[0].value2, "240");
    }

    #[test]
    fn converts_legacy_negative_lane_notes_to_camera_events() {
        let path = std::env::temp_dir().join("rust-engine-negative-event-test.json");
        fs::write(
            &path,
            r#"{
                "song": {
                    "song": "Legacy Event",
                    "bpm": 120,
                    "notes": [
                        {
                            "mustHitSection": true,
                            "sectionNotes": [
                                [500, 0, 0],
                                [750, -1, "Camera Follow Pos", "570", "550"]
                            ]
                        }
                    ]
                }
            }"#,
        )
        .unwrap();

        let chart = SongChart::load_from_json(&path).unwrap();
        assert_eq!(chart.notes.len(), 1);
        assert_eq!(chart.events.len(), 1);
        assert_eq!(chart.events[0].name, "Camera Follow Pos");
        assert_eq!(chart.events[0].value1, "570");
        assert_eq!(chart.events[0].value2, "550");

        let _ = fs::remove_file(path);
    }

    #[test]
    fn loads_external_events_json_beside_selected_chart() {
        let folder = std::env::temp_dir().join("rust-engine-external-events-test");
        fs::create_dir_all(&folder).unwrap();
        let chart_path = folder.join("song.json");
        fs::write(
            &chart_path,
            r#"{
                "song": {
                    "song": "External Events",
                    "bpm": 120,
                    "notes": [
                        {"mustHitSection": true, "sectionNotes": [[500, 0, 0]]}
                    ]
                }
            }"#,
        )
        .unwrap();
        fs::write(
            folder.join("events.json"),
            r#"{
                "song": {
                    "events": [
                        [1000, [["Camera Follow Pos", "570", "550"]]],
                        [2000, [["Add Camera Zoom", "", ""]]]
                    ]
                }
            }"#,
        )
        .unwrap();

        let chart = SongChart::load_from_json(&chart_path).unwrap();
        assert_eq!(chart.events.len(), 2);
        assert_eq!(chart.events[0].name, "Camera Follow Pos");
        assert_eq!(chart.events[1].name, "Add Camera Zoom");

        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn converts_legacy_must_hit_sections_to_global_lanes() {
        let path = std::env::temp_dir().join("rust-engine-legacy-test.json");
        fs::write(
            &path,
            r#"{
                "song": {
                    "song": "Legacy",
                    "bpm": 100,
                    "notes": [
                        {"mustHitSection": true, "sectionNotes": [[500, 1, 0]]},
                        {"mustHitSection": false, "sectionNotes": [[1000, 2, 0]]}
                    ]
                }
            }"#,
        )
        .unwrap();

        let chart = SongChart::load_from_json(&path).unwrap();
        assert_eq!(chart.notes[0].noteData, 1);
        assert!(chart.notes[0].mustPress);
        assert_eq!(chart.notes[1].noteData, 6);
        assert!(!chart.notes[1].mustPress);

        let _ = fs::remove_file(path);
    }
}
