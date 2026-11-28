use crate::{
    backend::mod_support,
    canvas::{CANVAS_HEIGHT, CANVAS_WIDTH, current_viewport},
    objects::{flx_animate::FlxAnimateAtlas, note_atlas::NoteAtlas},
};
use macroquad::audio::{PlaySoundParams, Sound, play_sound, play_sound_once, stop_sound};
use macroquad::prelude::*;
use serde_json::{Value, json};
use std::{collections::HashMap, fs, path::Path};

const FPS: f32 = 24.0;

#[derive(Clone, Debug)]
pub struct SongResults {
    pub song: String,
    pub difficulty: String,
    pub score: i32,
    pub misses: i32,
    pub max_combo: i32,
    pub sick: i32,
    pub good: i32,
    pub bad: i32,
    pub shit: i32,
    pub total_notes: i32,
    pub accuracy: f32,
    pub fc: String,
    pub rank: String,
    pub rank_key: String,
    pub completion: f32,
    pub character_id: String,
    /// Optional character-specific result profile from character JSON.
    pub results_character: Option<String>,
    pub character_mod_folder: Option<String>,
    pub practice_mode: bool,
    pub botplay_mode: bool,
    pub is_new_highscore: bool,
}
impl SongResults {
    /// Neutral data used when opening the Results layout editor outside a song.
    pub fn layout_preview() -> Self {
        Self {
            song: "Layout Preview".to_string(),
            difficulty: "NORMAL".to_string(),
            score: 123456,
            misses: 0,
            max_combo: 200,
            sick: 180,
            good: 20,
            bad: 0,
            shit: 0,
            total_notes: 200,
            accuracy: 98.75,
            fc: "GFC".to_string(),
            rank: "PERFECT".to_string(),
            rank_key: "PERFECT".to_string(),
            completion: 98.0,
            character_id: "bf".to_string(),
            results_character: None,
            character_mod_folder: None,
            practice_mode: true,
            botplay_mode: true,
            is_new_highscore: false,
        }
    }

    pub fn from_play_state(s: &crate::states::play_state::PlayState, difficulty: String) -> Self {
        let count = |n: &str| {
            s.ratingsData
                .iter()
                .find(|r| r.name.eq_ignore_ascii_case(n))
                .map_or(0, |r| r.hits)
        };
        let (sick, good, bad, shit, misses) = (
            count("sick"),
            count("good"),
            count("bad"),
            count("shit"),
            s.songMisses.max(0),
        );
        let total = sick + good + bad + shit + misses;
        let accuracy = if s.totalPlayed > 0 {
            (s.totalNotesHit / s.totalPlayed as f32 * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let completion = if total > 0 {
            ((sick + good - misses) as f32 / total as f32).clamp(0.0, 1.0) * 100.0
        } else {
            0.0
        };
        let rank_key = if total == 0 {
            "SHIT"
        } else if sick == total {
            "PERFECT_GOLD"
        } else if completion >= 100.0 {
            "PERFECT"
        } else if completion >= 90.0 {
            "EXCELLENT"
        } else if completion >= 80.0 {
            "GREAT"
        } else if completion >= 60.0 {
            "GOOD"
        } else {
            "SHIT"
        };
        let fc = if misses == 0 {
            if bad + shit > 0 {
                "FC"
            } else if good > 0 {
                "GFC"
            } else if sick > 0 {
                "SFC"
            } else {
                "Clear"
            }
        } else if misses < 10 {
            "SDCB"
        } else {
            "Clear"
        };
        let boyfriend = s.boyfriendCharacter.as_ref();
        Self {
            song: s.songName.clone(),
            difficulty,
            score: s.songScore,
            misses,
            max_combo: s.maxCombo,
            sick,
            good,
            bad,
            shit,
            total_notes: total,
            accuracy,
            fc: fc.into(),
            rank: if rank_key == "SHIT" {
                "LOSS".into()
            } else {
                rank_key.replace('_', " ")
            },
            rank_key: rank_key.into(),
            completion,
            character_id: boyfriend
                .map(|character| character.name.clone())
                .unwrap_or_else(|| "bf".into()),
            results_character: boyfriend.and_then(|character| character.results_character.clone()),
            character_mod_folder: boyfriend.and_then(|character| character.mod_folder.clone()),
            practice_mode: s.practiceMode,
            botplay_mode: s.cpuControlled,
            is_new_highscore: false,
        }
    }
    fn rank_folder(&self) -> &'static str {
        match self.rank_key.as_str() {
            "PERFECT_GOLD" | "PERFECT" => "resultsPERFECT",
            "EXCELLENT" => "resultsEXCELLENT",
            "GREAT" | "GOOD" => "resultsNORMAL",
            _ => "resultsSHIT",
        }
    }
    fn rank_config(&self) -> &'static str {
        match self.rank_key.as_str() {
            "PERFECT_GOLD" => "perfectGold",
            "PERFECT" => "perfect",
            "EXCELLENT" => "excellent",
            "GREAT" => "great",
            "GOOD" => "good",
            _ => "loss",
        }
    }
    fn pico(&self) -> bool {
        self.character_id.to_ascii_lowercase().contains("pico")
    }
    fn rank_value(&self) -> i64 {
        match self.rank_key.as_str() {
            "PERFECT_GOLD" => 5,
            "PERFECT" => 4,
            "EXCELLENT" => 3,
            "GREAT" => 2,
            "GOOD" => 1,
            _ => 0,
        }
    }
    fn save_best(&mut self) {
        if self.practice_mode || self.botplay_mode || self.total_notes <= 0 {
            return;
        }
        let path = Path::new("save/results_highscores.json");
        let mut scores: serde_json::Map<String, Value> = fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        let key = format!(
            "{}|{}|{}",
            self.character_id.to_ascii_lowercase(),
            keyify(&self.song),
            keyify(&self.difficulty)
        );
        let previous_rank = scores
            .get(&key)
            .and_then(|value| value["rank"].as_i64())
            .unwrap_or(-1);
        let current_rank = self.rank_value();
        if current_rank > previous_rank {
            self.is_new_highscore = true;
            scores.insert(
                key,
                json!({
                    "rank": current_rank,
                    "rank_key": self.rank_key,
                    "score": self.score,
                }),
            );
            if let Ok(raw) = serde_json::to_string_pretty(&Value::Object(scores)) {
                let _ = fs::create_dir_all("save");
                let _ = fs::write(path, raw);
            }
        }
    }
}
fn result_configs_for_rank(player: &Value, rank: &str) -> Option<Vec<Value>> {
    player["results"][rank]
        .as_array()
        .or_else(|| player[rank].as_array())
        .cloned()
}

fn keyify(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

struct Sparrow {
    texture: Texture2D,
    atlas: NoteAtlas,
}
impl Sparrow {
    async fn load(path: &str) -> Option<Self> {
        let base = format!("assets/images/resultScreen/{path}");
        let xml = mod_support::read_asset_text(format!("{base}.xml")).ok()?;
        let texture = mod_support::load_texture(&format!("{base}.png"))
            .await
            .ok()?;
        texture.set_filter(FilterMode::Linear);
        Some(Self {
            texture,
            atlas: NoteAtlas::from_xml(&xml),
        })
    }
    fn draw(&self, prefix: &str, index: usize, x: f32, y: f32, scale: f32, tint: Color) {
        let fs = self.atlas.frames_by_prefix(prefix);
        let Some(f) = fs.get(index).copied().or_else(|| fs.last().copied()) else {
            return;
        };
        let mut draw_x = x - f.frame_x * scale;
        let mut draw_y = y - f.frame_y * scale;
        if f.rotated {
            draw_x += (f.source.h - f.source.w) * 0.5 * scale;
            draw_y += (f.source.w - f.source.h) * 0.5 * scale;
        }
        draw_texture_ex(
            &self.texture,
            draw_x,
            draw_y,
            tint,
            DrawTextureParams {
                dest_size: Some(vec2(f.source.w * scale, f.source.h * scale)),
                source: Some(f.source),
                rotation: if f.rotated {
                    -std::f32::consts::FRAC_PI_2
                } else {
                    0.0
                },
                ..Default::default()
            },
        );
    }
}
enum CharacterAnimation {
    Atlas {
        atlas: FlxAnimateAtlas,
        loop_at: Option<usize>,
        start_at: usize,
    },
    Sparrow {
        sheet: Sparrow,
        prefix: String,
        loop_at: Option<usize>,
    },
}
struct CharacterResult {
    animation: CharacterAnimation,
    pos: Vec2,
    scale: f32,
    delay: f32,
    sound: Option<Sound>,
    played: bool,
}
impl CharacterResult {
    async fn load(cfg: &Value, mod_folder: Option<&str>) -> Option<Self> {
        let kind = cfg["renderType"].as_str().unwrap_or("animateatlas");
        let script = cfg["scriptClass"].as_str().unwrap_or("");
        let fallback = match script {
            "BFBedPerfectResults" => Some("results-bf/resultsPERFECT/bed"),
            "BFShitResults" => Some("results-bf/resultsSHIT"),
            "PicoPerfectResults" => Some("results-pico/resultsPERFECT"),
            "PicoGreatResults" => Some("results-pico/resultsGREAT"),
            "PicoGoodResults" => Some("results-pico/resultsGOOD"),
            _ => None,
        };
        let path = cfg["assetPath"]
            .as_str()
            .map(|s| s.trim_start_matches("shared:"))
            .or(fallback)?;
        let a = cfg["offsets"].as_array();
        let x = a
            .and_then(|v| v.first())
            .and_then(Value::as_f64)
            .unwrap_or(0.) as f32;
        let y = a
            .and_then(|v| v.get(1))
            .and_then(Value::as_f64)
            .unwrap_or(0.) as f32;
        let scale = cfg["scale"].as_f64().unwrap_or(1.) as f32;
        let delay = cfg["delay"].as_f64().unwrap_or(0.) as f32;
        let looped = cfg["looped"].as_bool().unwrap_or(true);
        let loop_frame = if looped {
            cfg["loopFrame"].as_u64().map(|v| v as usize)
        } else {
            None
        };
        let loop_label = if looped {
            cfg["loopFrameLabel"].as_str()
        } else {
            None
        };
        let start_label = cfg["startFrameLabel"].as_str();
        let animation = if kind.eq_ignore_ascii_case("sparrow") {
            // Character result paths may be fully qualified from the shared
            // resultScreen root or relative to it, depending on the profile.
            let sprite_path = path.strip_prefix("resultScreen/").unwrap_or(path);
            let sheet = Sparrow::load(sprite_path).await?;
            let prefix = sheet.atlas.first_prefix()?;
            CharacterAnimation::Sparrow {
                sheet,
                prefix,
                loop_at: loop_frame,
            }
        } else {
            let image_folder = if path.starts_with("resultScreen/") {
                path.to_string()
            } else {
                format!("resultScreen/{path}")
            };
            let atlas = FlxAnimateAtlas::load_from_mod(&image_folder, true, mod_folder).await?;
            let start_at = start_label
                .and_then(|label| atlas.frame_for_label(label))
                .unwrap_or(0);
            let loop_at = if looped {
                loop_frame
                    .or_else(|| loop_label.and_then(|label| atlas.frame_for_label(label)))
                    .or(Some(0))
            } else {
                None
            };
            CharacterAnimation::Atlas {
                atlas,
                loop_at,
                start_at,
            }
        };
        let sound = if cfg["sound"].as_str().is_some_and(|s| !s.is_empty()) {
            mod_support::load_sound("assets/sounds/tickleFight.ogg")
                .await
                .ok()
        } else {
            None
        };
        Some(Self {
            animation,
            pos: vec2(x, y),
            scale: scale.max(0.05),
            delay,
            sound,
            played: false,
        })
    }
    fn update(&mut self, elapsed: f32, rank_delay: f32) {
        if !self.played && elapsed >= rank_delay + self.delay {
            if let Some(s) = &self.sound {
                play_sound_once(s);
            }
            self.played = true;
        }
    }
    fn draw(&self, time: f32, position: Vec2, editor_scale: f32) {
        let t = time - self.delay;
        if t < 0. {
            return;
        }
        let scale = self.scale * editor_scale;
        match &self.animation {
            CharacterAnimation::Atlas {
                atlas,
                loop_at,
                start_at,
            } => {
                let frame_count = atlas.frame_count().max(1);
                let frame_rate = atlas.framerate().max(1.0);
                let mut frame = start_at.saturating_add((t * frame_rate).floor() as usize);
                if let Some(loop_frame) = loop_at.filter(|loop_frame| *loop_frame < frame_count) {
                    if frame >= frame_count {
                        frame =
                            loop_frame + (frame - loop_frame) % (frame_count - loop_frame).max(1);
                    }
                } else {
                    frame = frame.min(frame_count - 1);
                }
                atlas.draw_frame(frame, position, scale, 1.0, false);
            }
            CharacterAnimation::Sparrow {
                sheet,
                prefix,
                loop_at,
            } => {
                let count = sheet.atlas.frames_by_prefix(prefix).len();
                if count == 0 {
                    return;
                }
                let mut i = (t * FPS).floor() as usize;
                if let Some(lp) = loop_at.filter(|lp| *lp < count) {
                    if i >= count {
                        i = lp + (i - count) % (count - lp).max(1);
                    }
                } else {
                    i = i.min(count - 1);
                }
                sheet.draw(prefix, i, position.x, position.y, scale, WHITE);
            }
        }
    }
}
struct Assets {
    top: Option<Texture2D>,
    diff: Option<Texture2D>,
    rank: Option<Texture2D>,
    rank_h: Option<Texture2D>,
    rank_v: Option<Texture2D>,
    results: Option<Sparrow>,
    ratings: Option<Sparrow>,
    score_pop: Option<Sparrow>,
    system: Option<Sparrow>,
    highscore: Option<Sparrow>,
    score_digits: Option<Sparrow>,
    tally: Option<Sparrow>,
    small_text: Option<Texture2D>,
    small_digits: Option<Sparrow>,
    large_text: Option<Texture2D>,
    left_digits: Option<Sparrow>,
    right_digits: Option<Sparrow>,
    characters: Vec<CharacterResult>,
    scroll: Option<Sound>,
    confirm: Option<Sound>,
    intro: Option<Sound>,
    music: Option<Sound>,
    intro_len: f32,
}
impl Assets {
    async fn load(data: &SongResults) -> Self {
        let diff = mod_support::load_texture(&format!(
            "assets/images/resultScreen/diff_{}.png",
            data.difficulty.to_ascii_lowercase()
        ))
        .await
        .ok();
        let grade = match data.rank_key.as_str() {
            "PERFECT_GOLD" | "PERFECT" => "PERFECT",
            "EXCELLENT" => "EXCELLENT",
            "GREAT" => "GREAT",
            "GOOD" => "GOOD",
            _ => "LOSS",
        };
        let rpath = format!("rankText/rankText{grade}.png");
        let hpath = format!("rankText/rankScroll{grade}.png");
        let mut a = Self {
            top: mod_support::load_texture("assets/images/resultScreen/topBarBlack.png")
                .await
                .ok(),
            diff,
            rank: load_tex(&rpath).await,
            rank_h: load_tex(&hpath).await,
            rank_v: load_tex(&rpath).await,
            results: Sparrow::load("results").await,
            ratings: Sparrow::load("ratingsPopin").await,
            score_pop: Sparrow::load("scorePopin").await,
            system: Sparrow::load("soundSystem").await,
            highscore: Sparrow::load("highscoreNew").await,
            score_digits: Sparrow::load("score-digital-numbers").await,
            tally: Sparrow::load("tallieNumber").await,
            small_text: load_tex("clearPercent/clearPercentTextSmall.png").await,
            small_digits: Sparrow::load("clearPercent/clearPercentNumberSmall").await,
            large_text: load_tex("clearPercent/clearPercentText.png").await,
            left_digits: Sparrow::load("clearPercent/clearPercentNumberLeft").await,
            right_digits: Sparrow::load("clearPercent/clearPercentNumberRight").await,
            characters: Vec::new(),
            scroll: mod_support::load_sound("assets/sounds/scrollMenu.ogg")
                .await
                .ok(),
            confirm: mod_support::load_sound("assets/sounds/confirmMenu.ogg")
                .await
                .ok(),
            intro: None,
            music: None,
            intro_len: 0.,
        };
        a.load_characters(data).await;
        a.load_music(data).await;
        a
    }
    async fn load_characters(&mut self, data: &SongResults) {
        let fallback_key = if data.pico() { "pico" } else { "bf" };
        let mut candidate_keys = Vec::new();
        if let Some(custom_key) = data
            .results_character
            .as_deref()
            .map(str::trim)
            .filter(|key| {
                !key.is_empty()
                    && key.chars().all(|character| {
                        character.is_ascii_alphanumeric() || matches!(character, '_' | '-')
                    })
            })
        {
            candidate_keys.push(custom_key.to_string());
        }
        if !candidate_keys
            .iter()
            .any(|key| key.eq_ignore_ascii_case(fallback_key))
        {
            candidate_keys.push(fallback_key.to_string());
        }

        let mut configs = None;
        for key in candidate_keys {
            // Psych Online-style character result data can live in a dedicated
            // characters_results folder; Rust Engine's native layout uses players.
            for relative_path in [
                format!("assets/data/players/{key}.json"),
                format!("assets/data/characters_results/{key}.json"),
            ] {
                let path = mod_support::resolve_asset_path_from_mod(
                    Path::new(&relative_path),
                    data.character_mod_folder.as_deref(),
                );
                let Ok(raw) = fs::read_to_string(path) else {
                    continue;
                };
                let Ok(player) = serde_json::from_str::<Value>(&raw) else {
                    continue;
                };
                configs = result_configs_for_rank(&player, data.rank_config());
                if configs.is_some() {
                    break;
                }
            }
            if configs.is_some() {
                break;
            }
        }

        let Some(configs) = configs else {
            return;
        };
        for cfg in configs {
            if cfg["filter"].as_str() == Some("naughty") {
                continue;
            }
            if let Some(c) = CharacterResult::load(&cfg, data.character_mod_folder.as_deref()).await
            {
                self.characters.push(c);
            }
        }
    }
    async fn load_music(&mut self, data: &SongResults) {
        let suffix = if data.pico() { "-pico" } else { "" };
        let folder = format!("{}{}", data.rank_folder(), suffix);
        let base = format!("assets/music/{folder}/{folder}");
        let intro = format!("{base}-intro.ogg");
        if Path::new(&intro).is_file() {
            self.intro_len = ogg_len(&intro).unwrap_or(2.5);
            self.intro = mod_support::load_sound(&intro).await.ok();
        }
        self.music = mod_support::load_sound(&format!("{base}.ogg")).await.ok();
    }
    fn play_intro(&self, now: f32) -> Option<f32> {
        if let Some(s) = &self.intro {
            play_sound(
                s,
                PlaySoundParams {
                    looped: false,
                    volume: 1.,
                },
            );
            Some(now + self.intro_len)
        } else {
            if let Some(s) = &self.music {
                play_sound(
                    s,
                    PlaySoundParams {
                        looped: true,
                        volume: 1.,
                    },
                );
            }
            None
        }
    }
    fn play_loop(&self) {
        if let Some(s) = &self.music {
            play_sound(
                s,
                PlaySoundParams {
                    looped: true,
                    volume: 1.,
                },
            );
        }
    }
    fn stop(&self) {
        if let Some(s) = &self.intro {
            stop_sound(s);
        }
        if let Some(s) = &self.music {
            stop_sound(s);
        }
    }
}
async fn load_tex(path: &str) -> Option<Texture2D> {
    let t = mod_support::load_texture(&format!("assets/images/resultScreen/{path}"))
        .await
        .ok()?;
    t.set_filter(FilterMode::Linear);
    Some(t)
}
fn ogg_len(path: &str) -> Option<f32> {
    let b = fs::read(path).ok()?;
    let sig = b.windows(6).position(|w| w == b"vorbis")?;
    let rate = u32::from_le_bytes(b.get(sig + 11..sig + 15)?.try_into().ok()?) as f64;
    if rate <= 0. {
        return None;
    }
    let mut last = None;
    let mut cur = 0usize;
    while cur + 27 <= b.len() {
        let rel = b[cur..].windows(4).position(|w| w == b"OggS")?;
        let p = cur + rel;
        let g = u64::from_le_bytes(b.get(p + 6..p + 14)?.try_into().ok()?);
        if g != u64::MAX {
            last = Some(g);
        }
        let n = *b.get(p + 26)? as usize;
        let ts = p + 27;
        let te = ts.checked_add(n)?;
        let body: usize = b.get(ts..te)?.iter().map(|v| *v as usize).sum();
        cur = te.checked_add(body)?;
    }
    Some((last? as f64 / rate) as f32)
}
struct EditorItem {
    id: String,
    label: String,
    rect: Rect,
}

struct Counter {
    target: i32,
    x: f32,
    y: f32,
    color: Color,
    start: f32,
}
pub struct ResultsScreen {
    pub data: SongResults,
    elapsed: f32,
    assets: Assets,
    music_started: bool,
    loop_at: Option<f32>,
    last_tick: i32,
    clear_confirmed: bool,
    song_scroll: f32,
    counters: Vec<Counter>,
    clear_start: i32,
    clear_target: i32,
    layout_offsets: HashMap<String, [f32; 2]>,
    #[cfg(debug_assertions)]
    editor_selected: Vec<String>,
    #[cfg(debug_assertions)]
    editor_scales: HashMap<String, f32>,
    #[cfg(debug_assertions)]
    editor_saved_timer: f32,
    #[cfg(debug_assertions)]
    editor_enabled: bool,
}
impl ResultsScreen {
    pub async fn load(mut data: SongResults) -> Self {
        data.save_best();
        let assets = Assets::load(&data).await;
        let counters = vec![
            Counter {
                target: data.sick + data.good + data.bad + data.shit,
                x: 375.,
                y: 150.,
                color: WHITE,
                start: 1.20,
            },
            Counter {
                target: data.max_combo,
                x: 375.,
                y: 200.,
                color: WHITE,
                start: 1.50,
            },
            Counter {
                target: data.sick,
                x: 230.,
                y: 350.,
                color: Color::from_rgba(137, 229, 158, 255),
                start: 1.80,
            },
            Counter {
                target: data.good,
                x: 210.,
                y: 400.,
                color: Color::from_rgba(137, 201, 229, 255),
                start: 2.10,
            },
            Counter {
                target: data.bad,
                x: 190.,
                y: 450.,
                color: Color::from_rgba(230, 207, 138, 255),
                start: 2.40,
            },
            Counter {
                target: data.shit,
                x: 220.,
                y: 500.,
                color: Color::from_rgba(230, 140, 138, 255),
                start: 2.70,
            },
            Counter {
                target: data.misses,
                x: 260.,
                y: 550.,
                color: Color::from_rgba(198, 138, 230, 255),
                start: 3.00,
            },
        ];
        let target = data.completion.floor().clamp(0., 100.) as i32;
        let initial = (target - 36).max(0);
        // Positions saved with the Results Debug layout editor.
        // The external JSON remains supported and overrides these defaults.
        let mut layout_offsets: HashMap<String, [f32; 2]> = HashMap::from([
            ("counter_good".to_string(), [0.0, -75.0]),
            ("footer_text".to_string(), [430.0, 11.0]),
            ("counter_bad".to_string(), [0.0, -70.0]),
            ("footer_bar".to_string(), [861.0, 18.0]),
            ("counter_shit".to_string(), [0.0, -60.0]),
            ("sound_system".to_string(), [0.0, 0.0]),
            ("header_difficulty".to_string(), [57.0, -82.0]),
            ("counter_misses".to_string(), [0.0, -50.0]),
            ("result_logo".to_string(), [0.0, -3.0]),
            ("song_title".to_string(), [56.0, -76.0]),
            ("counter_sick".to_string(), [0.0, -80.0]),
            ("score_digits".to_string(), [2.0, 305.0]),
            ("rank_text".to_string(), [662.0, -390.0]),
            ("rank_scroll_vertical".to_string(), [0.0, 0.0]),
            ("clear_large_digits".to_string(), [-26.0, 3.0]),
            ("clear_small_digits".to_string(), [-133.0, -4.0]),
            ("header_bar".to_string(), [0.0, 0.0]),
        ]);
        if let Ok(raw) = fs::read_to_string("save/results_layout.json") {
            if let Ok(saved) = serde_json::from_str::<HashMap<String, [f32; 2]>>(&raw) {
                layout_offsets.extend(saved);
            }
        }
        #[cfg(debug_assertions)]
        let editor_scales = fs::read_to_string("save/results_layout_scale.json")
            .ok()
            .and_then(|raw| serde_json::from_str::<HashMap<String, f32>>(&raw).ok())
            .unwrap_or_default();
        Self {
            data,
            elapsed: 0.,
            assets,
            music_started: false,
            loop_at: None,
            last_tick: initial,
            clear_confirmed: false,
            song_scroll: 0.,
            counters,
            clear_start: initial,
            clear_target: target,
            layout_offsets,
            #[cfg(debug_assertions)]
            editor_selected: Vec::new(),
            #[cfg(debug_assertions)]
            editor_scales,
            #[cfg(debug_assertions)]
            editor_saved_timer: 0.0,
            #[cfg(debug_assertions)]
            editor_enabled: false,
        }
    }
    pub fn update(&mut self, dt: f32, input: crate::states::input::ControlInputFrame) -> bool {
        self.elapsed += dt.max(0.);
        if !self.music_started && self.elapsed >= self.music_delay() {
            self.loop_at = self.assets.play_intro(self.elapsed);
            self.music_started = true;
        }
        if self.loop_at.is_some_and(|at| self.elapsed >= at) {
            self.assets.play_loop();
            self.loop_at = None;
        }
        let current = self.clear_value();
        if current > self.last_tick {
            self.last_tick = current;
            if let Some(s) = &self.assets.scroll {
                play_sound_once(s);
            }
        }
        if !self.clear_confirmed && self.elapsed >= 37. / FPS + 58. / FPS {
            if let Some(sound) = &self.assets.confirm {
                play_sound_once(sound);
            }
            self.clear_confirmed = true;
        }
        let delay = self.bf_delay();
        for c in &mut self.assets.characters {
            c.update(self.elapsed, delay);
        }
        #[cfg(debug_assertions)]
        if self.editor_enabled {
            self.update_layout_editor(dt);
        }
        if self.elapsed > 3. {
            self.song_scroll += dt.max(0.) * 24.;
        }
        #[cfg(debug_assertions)]
        if self.editor_enabled {
            return false;
        }

        input.accept_pressed || input.back_pressed
    }
    pub fn stop_audio(&self) {
        self.assets.stop();
    }

    #[cfg(debug_assertions)]
    pub fn set_layout_editor_enabled(&mut self, enabled: bool) {
        self.editor_enabled = enabled;
        if !enabled {
            self.editor_selected.clear();
        }
    }

    #[cfg(debug_assertions)]
    pub fn editor_enabled(&self) -> bool {
        self.editor_enabled
    }

    fn layout_scale(&self, id: &str) -> f32 {
        #[cfg(debug_assertions)]
        {
            self.editor_scales.get(id).copied().unwrap_or(1.0)
        }
        #[cfg(not(debug_assertions))]
        {
            let _ = id;
            1.0
        }
    }

    fn layout_position(&self, id: &str, base: Vec2) -> Vec2 {
        if let Some(offset) = self.layout_offsets.get(id) {
            base + vec2(offset[0], offset[1])
        } else {
            base
        }
    }

    fn add_editor_item(
        &self,
        items: &mut Vec<EditorItem>,
        id: &str,
        label: &str,
        base: Vec2,
        size: Vec2,
    ) {
        let position = self.layout_position(id, base);
        let scale = self.layout_scale(id);
        items.push(EditorItem {
            id: id.to_string(),
            label: label.to_string(),
            rect: Rect::new(
                position.x,
                position.y,
                (size.x * scale).max(8.0),
                (size.y * scale).max(8.0),
            ),
        });
    }

    fn sparrow_size(sheet: Option<&Sparrow>, prefix: &str, fallback: Vec2) -> Vec2 {
        let Some(sheet) = sheet else {
            return fallback;
        };
        let frames = sheet.atlas.frames_by_prefix(prefix);
        if frames.is_empty() {
            return fallback;
        }
        let width = frames
            .iter()
            .map(|frame| frame.frame_width)
            .fold(0.0_f32, f32::max);
        let height = frames
            .iter()
            .map(|frame| frame.frame_height)
            .fold(0.0_f32, f32::max);
        vec2(width.max(8.0), height.max(8.0))
    }

    fn editor_items(&self) -> Vec<EditorItem> {
        let mut items = Vec::new();
        let t = ((self.elapsed - 0.125) / (7.0 / FPS)).clamp(0.0, 1.0);
        let top = if self.elapsed < 0.125 {
            -100.0
        } else {
            -100.0 * (1.0 - t).powi(4)
        };

        self.add_editor_item(
            &mut items,
            "rank_scroll_horizontal",
            "Rank pattern horizontal",
            vec2(0.0, 55.0),
            vec2(1280.0, 665.0),
        );
        self.add_editor_item(
            &mut items,
            "rank_scroll_vertical",
            "Rank pattern vertical",
            vec2(CANVAS_WIDTH - 44.0, 100.0),
            vec2(44.0, 620.0),
        );
        self.add_editor_item(
            &mut items,
            "header_bar",
            "Header bar",
            vec2(0.0, top),
            vec2(CANVAS_WIDTH, 148.0),
        );
        self.add_editor_item(
            &mut items,
            "header_title",
            "Results title",
            vec2(520.0, 15.0 + top),
            vec2(240.0, 50.0),
        );

        let diff_size = self
            .assets
            .diff
            .as_ref()
            .map(|texture| vec2(texture.width() * 0.55, texture.height() * 0.55))
            .unwrap_or(vec2(120.0, 44.0));
        self.add_editor_item(
            &mut items,
            "difficulty_icon",
            "Difficulty icon",
            vec2(555.0, 122.0 + top),
            diff_size,
        );
        self.add_editor_item(
            &mut items,
            "song_title",
            "Song title",
            vec2(880.0, 82.0 + top),
            vec2(380.0, 42.0),
        );
        self.add_editor_item(
            &mut items,
            "header_difficulty",
            "Header difficulty text",
            vec2(880.0, 116.0 + top),
            vec2(220.0, 28.0),
        );
        let small_label_size = self
            .assets
            .small_text
            .as_ref()
            .map(|texture| vec2(texture.width(), texture.height()))
            .unwrap_or(vec2(100.0, 30.0));
        self.add_editor_item(
            &mut items,
            "clear_small_label",
            "Small clear label",
            vec2(730.0, 117.0 + top),
            small_label_size,
        );
        self.add_editor_item(
            &mut items,
            "clear_small_digits",
            "Small clear digits",
            vec2(770.0, 116.0 + top),
            vec2(110.0, 38.0),
        );

        let result_size = Self::sparrow_size(
            self.assets.results.as_ref(),
            "results instance 1",
            vec2(520.0, 230.0),
        );
        self.add_editor_item(
            &mut items,
            "result_logo",
            "Results logo",
            vec2(CANVAS_WIDTH - 1480.0, -10.0),
            result_size,
        );
        let ratings_size = Self::sparrow_size(
            self.assets.ratings.as_ref(),
            "Categories",
            vec2(850.0, 370.0),
        );
        self.add_editor_item(
            &mut items,
            "ratings_panel",
            "Ratings panel",
            vec2(-135.0, 135.0),
            ratings_size,
        );
        let score_panel_size = Self::sparrow_size(
            self.assets.score_pop.as_ref(),
            "tally score",
            vec2(960.0, 210.0),
        );
        self.add_editor_item(
            &mut items,
            "score_panel",
            "Score panel",
            vec2(-180.0, 515.0),
            score_panel_size,
        );
        let system_size = Self::sparrow_size(
            self.assets.system.as_ref(),
            "sound system",
            vec2(420.0, 260.0),
        );
        self.add_editor_item(
            &mut items,
            "sound_system",
            "Sound system",
            vec2(-15.0, -180.0),
            system_size,
        );

        for (index, character) in self.assets.characters.iter().enumerate() {
            self.add_editor_item(
                &mut items,
                &format!("character_{index}"),
                &format!("Result character {index}"),
                character.pos,
                vec2(620.0, 560.0),
            );
        }

        self.add_editor_item(
            &mut items,
            "score_digits",
            "Score digits",
            vec2(35.0, 305.0),
            vec2(660.0, 100.0),
        );
        for (index, counter) in self.counters.iter().enumerate() {
            let (id, label) = match index {
                0 => ("counter_total", "Total notes counter"),
                1 => ("counter_combo", "Max combo counter"),
                2 => ("counter_sick", "Sick counter"),
                3 => ("counter_good", "Good counter"),
                4 => ("counter_bad", "Bad counter"),
                5 => ("counter_shit", "Shit counter"),
                _ => ("counter_misses", "Misses counter"),
            };
            self.add_editor_item(
                &mut items,
                id,
                label,
                vec2(counter.x, counter.y),
                vec2(240.0, 55.0),
            );
        }
        let large_label_size = self
            .assets
            .large_text
            .as_ref()
            .map(|texture| vec2(texture.width(), texture.height()))
            .unwrap_or(vec2(260.0, 70.0));
        self.add_editor_item(
            &mut items,
            "clear_large_label",
            "Large clear label",
            vec2(830.0, 270.0),
            large_label_size,
        );
        self.add_editor_item(
            &mut items,
            "clear_large_digits",
            "Large clear digits",
            vec2(830.0, 340.0),
            vec2(300.0, 140.0),
        );
        let rank_size = self
            .assets
            .rank
            .as_ref()
            .map(|texture| vec2(texture.width(), texture.height()))
            .unwrap_or(vec2(500.0, 150.0));
        self.add_editor_item(
            &mut items,
            "rank_text",
            "Rank text",
            vec2(390.0, 240.0),
            rank_size,
        );
        let highscore_size = Self::sparrow_size(
            self.assets.highscore.as_ref(),
            "highscoreAnim",
            vec2(280.0, 100.0),
        );
        self.add_editor_item(
            &mut items,
            "highscore",
            "New highscore",
            vec2(44.0, 557.0),
            highscore_size,
        );
        self.add_editor_item(
            &mut items,
            "footer_bar",
            "Footer bar",
            vec2(0.0, CANVAS_HEIGHT - 48.0),
            vec2(CANVAS_WIDTH, 48.0),
        );
        self.add_editor_item(
            &mut items,
            "footer_text",
            "Continue text",
            vec2(390.0, CANVAS_HEIGHT - 35.0),
            vec2(500.0, 30.0),
        );
        items
    }

    #[cfg(debug_assertions)]
    fn update_layout_editor(&mut self, dt: f32) {
        self.editor_saved_timer = (self.editor_saved_timer - dt.max(0.0)).max(0.0);
        let control = is_key_down(KeyCode::LeftControl) || is_key_down(KeyCode::RightControl);

        if control && is_key_pressed(KeyCode::S) {
            self.save_layout();
        }

        if is_mouse_button_pressed(MouseButton::Left) {
            let (mouse_x, mouse_y) = mouse_position();
            let (view_x, view_y, view_w, view_h) = current_viewport();
            if view_w > 0
                && view_h > 0
                && mouse_x >= view_x as f32
                && mouse_y >= view_y as f32
                && mouse_x < (view_x + view_w) as f32
                && mouse_y < (view_y + view_h) as f32
            {
                let point = vec2(
                    (mouse_x - view_x as f32) * CANVAS_WIDTH / view_w as f32,
                    (mouse_y - view_y as f32) * CANVAS_HEIGHT / view_h as f32,
                );
                let hit = self
                    .editor_items()
                    .into_iter()
                    .rev()
                    .find(|item| item.rect.contains(point));
                if let Some(item) = hit {
                    if control {
                        if let Some(index) =
                            self.editor_selected.iter().position(|id| id == &item.id)
                        {
                            self.editor_selected.remove(index);
                        } else {
                            self.editor_selected.push(item.id);
                        }
                    } else {
                        self.editor_selected.clear();
                        self.editor_selected.push(item.id);
                    }
                } else if !control {
                    self.editor_selected.clear();
                }
            }
        }

        if is_key_pressed(KeyCode::Backspace) {
            for id in &self.editor_selected {
                self.layout_offsets.remove(id);
                self.editor_scales.remove(id);
            }
        }

        let step = if is_key_down(KeyCode::LeftShift) || is_key_down(KeyCode::RightShift) {
            10.0
        } else {
            1.0
        };
        let mut delta = vec2(0.0, 0.0);
        if is_key_pressed(KeyCode::Left) {
            delta.x -= step;
        }
        if is_key_pressed(KeyCode::Right) {
            delta.x += step;
        }

        if control && is_key_pressed(KeyCode::Up) {
            for id in &self.editor_selected {
                let scale = self.editor_scales.entry(id.clone()).or_insert(1.0);
                *scale = (*scale + 0.05).clamp(0.10, 5.0);
            }
        } else if control && is_key_pressed(KeyCode::Down) {
            for id in &self.editor_selected {
                let scale = self.editor_scales.entry(id.clone()).or_insert(1.0);
                *scale = (*scale - 0.05).clamp(0.10, 5.0);
            }
        } else {
            if is_key_pressed(KeyCode::Up) {
                delta.y -= step;
            }
            if is_key_pressed(KeyCode::Down) {
                delta.y += step;
            }
        }

        if delta.x != 0.0 || delta.y != 0.0 {
            for id in &self.editor_selected {
                let offset = self.layout_offsets.entry(id.clone()).or_insert([0.0, 0.0]);
                offset[0] += delta.x;
                offset[1] += delta.y;
            }
        }
    }

    #[cfg(debug_assertions)]
    fn save_layout(&mut self) {
        let offsets: HashMap<String, [f32; 2]> = self.layout_offsets.clone();
        let scales = self.editor_scales.clone();
        let offsets_ok = serde_json::to_string_pretty(&offsets)
            .ok()
            .is_some_and(|raw| {
                fs::create_dir_all("save").is_ok()
                    && fs::write("save/results_layout.json", raw).is_ok()
            });
        let scales_ok = serde_json::to_string_pretty(&scales)
            .ok()
            .is_some_and(|raw| {
                fs::create_dir_all("save").is_ok()
                    && fs::write("save/results_layout_scale.json", raw).is_ok()
            });
        if offsets_ok && scales_ok {
            self.editor_saved_timer = 1.5;
        }
    }

    #[cfg(debug_assertions)]
    fn draw_layout_editor(&self) {
        for item in self
            .editor_items()
            .into_iter()
            .filter(|item| self.editor_selected.contains(&item.id))
        {
            let rect = item.rect;
            draw_rectangle(
                rect.x - 3.0,
                rect.y - 3.0,
                rect.w + 6.0,
                rect.h + 6.0,
                Color::new(0.10, 0.92, 1.0, 0.13),
            );
            draw_rectangle_lines(
                rect.x - 6.0,
                rect.y - 6.0,
                rect.w + 12.0,
                rect.h + 12.0,
                5.0,
                Color::new(0.10, 0.92, 1.0, 0.28),
            );
            draw_rectangle_lines(
                rect.x - 3.0,
                rect.y - 3.0,
                rect.w + 6.0,
                rect.h + 6.0,
                2.5,
                Color::new(0.12, 0.94, 1.0, 1.0),
            );
            draw_rectangle_lines(rect.x, rect.y, rect.w, rect.h, 1.0, WHITE);
        }

        draw_rectangle(
            10.0,
            10.0,
            500.0,
            102.0,
            Color::new(0.025, 0.025, 0.06, 0.92),
        );
        draw_rectangle(10.0, 10.0, 4.0, 102.0, Color::new(0.12, 0.94, 1.0, 1.0));
        draw_text(
            "RESULTS LAYOUT EDITOR  |  DEBUG",
            24.0,
            32.0,
            20.0,
            Color::new(0.35, 0.96, 1.0, 1.0),
        );
        let selection_text = if self.editor_selected.is_empty() {
            "Click an object to select it".to_string()
        } else {
            format!("Selected: {} objects", self.editor_selected.len())
        };
        draw_text(&selection_text, 24.0, 55.0, 17.0, WHITE);
        draw_text(
            "Ctrl+Click: multi-select  |  Arrows: move  |  Ctrl+Up/Down: scale",
            24.0,
            77.0,
            15.0,
            LIGHTGRAY,
        );
        let status = if self.editor_saved_timer > 0.0 {
            "SAVED!"
        } else {
            "Ctrl+S: save positions  |  F2 / Esc: close editor"
        };
        draw_text(
            status,
            24.0,
            99.0,
            15.0,
            if self.editor_saved_timer > 0.0 {
                LIME
            } else {
                WHITE
            },
        );
    }
    fn music_delay(&self) -> f32 {
        match self.data.rank_key.as_str() {
            "PERFECT_GOLD" | "PERFECT" => 95. / FPS,
            "EXCELLENT" => 0.,
            "GREAT" => 5. / FPS,
            "GOOD" => 3. / FPS,
            _ => 2. / FPS,
        }
    }
    fn bf_delay(&self) -> f32 {
        if self.data.rank_key == "EXCELLENT" {
            97. / FPS
        } else {
            95. / FPS
        }
    }
    fn flash_delay(&self) -> f32 {
        match self.data.rank_key.as_str() {
            "PERFECT_GOLD" | "PERFECT" => 129. / FPS,
            "EXCELLENT" => 122. / FPS,
            "GREAT" => 109. / FPS,
            "GOOD" => 107. / FPS,
            _ => 186. / FPS,
        }
    }
    fn highscore_delay(&self) -> f32 {
        match self.data.rank_key.as_str() {
            "PERFECT_GOLD" | "PERFECT" | "EXCELLENT" => 140. / FPS,
            "GREAT" => 129. / FPS,
            "GOOD" => 127. / FPS,
            _ => 207. / FPS,
        }
    }
    fn clear_value(&self) -> i32 {
        let start = 37. / FPS;
        if self.elapsed <= start {
            return self.clear_start;
        }
        let t = ((self.elapsed - start) / (58. / FPS)).clamp(0., 1.);
        (self.clear_start as f32
            + (self.clear_target - self.clear_start) as f32 * (1. - (1. - t).powi(4)))
        .round() as i32
    }
    fn counter_value(&self, c: &Counter) -> Option<i32> {
        if self.elapsed < c.start {
            return None;
        }
        let t = ((self.elapsed - c.start) / 0.5).clamp(0., 1.);
        Some((c.target as f32 * (1. - (1. - t).powi(4))).round() as i32)
    }
    pub fn draw(&self, font: Option<&Font>) {
        clear_background(Color::from_rgba(253, 193, 91, 255));
        draw_rectangle(
            0.,
            0.,
            CANVAS_WIDTH,
            CANVAS_HEIGHT,
            Color::new(0.97, 0.70, 0.31, 1.),
        );
        self.rank_backdrop();
        self.header(font);
        self.popins();
        self.characters();
        self.score(font);
        self.counters(font);
        self.clear_percent();
        self.rank_and_record();
        self.footer(font);
        #[cfg(debug_assertions)]
        if self.editor_enabled {
            self.draw_layout_editor();
        }
    }
    fn rank_backdrop(&self) {
        if self.elapsed < self.flash_delay() {
            return;
        }
        let Some(tex) = &self.assets.rank_h else {
            return;
        };
        let alpha = ((self.elapsed - self.flash_delay()) * 5.).clamp(0., 0.72);
        let tint = Color::new(1., 1., 1., alpha);
        let scale = self.layout_scale("rank_scroll_horizontal");
        let width = (tex.width().max(1.) * scale).max(1.0);
        let height = tex.height() * scale;
        let origin = self.layout_position("rank_scroll_horizontal", vec2(0.0, 0.0));
        for row in 0..12 {
            let speed = if row % 2 == 0 { -7. } else { 7. };
            let off = (self.elapsed - self.flash_delay() - 0.5).max(0.) * speed * scale;
            let y = origin.y + (55. + 135. * row as f32 / 2. + 10.) * scale;
            let mut x = origin.x - width + off.rem_euclid(width);
            while x < CANVAS_WIDTH {
                draw_texture_ex(
                    tex,
                    x,
                    y,
                    tint,
                    DrawTextureParams {
                        dest_size: Some(vec2(width, height)),
                        ..Default::default()
                    },
                );
                x += width;
            }
        }
        if let Some(v) = &self.assets.rank_v {
            let scale = self.layout_scale("rank_scroll_vertical");
            let h = (v.height().max(1.) * scale).max(1.0);
            let off = -((self.elapsed - self.flash_delay() - 0.5).max(0.) * 80. * scale);
            let origin =
                self.layout_position("rank_scroll_vertical", vec2(CANVAS_WIDTH - 44.0, 0.0));
            let mut y = 100. * scale + origin.y + off.rem_euclid(h) - h;
            while y < CANVAS_HEIGHT {
                draw_texture_ex(
                    v,
                    origin.x,
                    y,
                    tint,
                    DrawTextureParams {
                        dest_size: Some(vec2(v.width() * scale, h)),
                        ..Default::default()
                    },
                );
                y += h;
            }
        }
    }
    fn header(&self, font: Option<&Font>) {
        let t = ((self.elapsed - 0.125) / (7. / FPS)).clamp(0., 1.);
        let top = if self.elapsed < 0.125 {
            -100.
        } else {
            -100. * (1. - t).powi(4)
        };
        let header_scale = self.layout_scale("header_bar");
        let header_bar = self.layout_position("header_bar", vec2(0.0, top));
        if let Some(bar) = &self.assets.top {
            draw_texture_ex(
                bar,
                header_bar.x,
                header_bar.y,
                WHITE,
                DrawTextureParams {
                    dest_size: Some(vec2(
                        CANVAS_WIDTH * header_scale,
                        bar.height().max(70.) * header_scale,
                    )),
                    ..Default::default()
                },
            );
        } else {
            draw_rectangle(
                header_bar.x,
                header_bar.y,
                CANVAS_WIDTH * header_scale,
                148. * header_scale,
                BLACK,
            );
        }
        let alpha = ((self.elapsed - 0.25) * 3.).clamp(0., 1.);
        let title = "RESULTS";
        let tw = measure_text(title, font, 27, 1.).width;
        let title_scale = self.layout_scale("header_title");
        let title_position =
            self.layout_position("header_title", vec2((CANVAS_WIDTH - tw) * 0.5, 42.0 + top));
        draw_text_ex(
            title,
            title_position.x,
            title_position.y,
            TextParams {
                font,
                font_size: (27.0 * title_scale) as u16,
                color: Color::new(1., 1., 1., alpha),
                ..Default::default()
            },
        );
        if let Some(d) = &self.assets.diff {
            let scale = 0.55 * self.layout_scale("difficulty_icon");
            let position = self.layout_position("difficulty_icon", vec2(555.0, 122.0 + top));
            draw_texture_ex(
                d,
                position.x,
                position.y,
                WHITE,
                DrawTextureParams {
                    dest_size: Some(vec2(d.width() * scale, d.height() * scale)),
                    ..Default::default()
                },
            );
        }
        if self.elapsed >= self.bf_delay() {
            if let Some(label) = &self.assets.small_text {
                let scale = self.layout_scale("clear_small_label");
                let position = self.layout_position("clear_small_label", vec2(730.0, 117.0 + top));
                draw_texture_ex(
                    label,
                    position.x,
                    position.y,
                    WHITE,
                    DrawTextureParams {
                        dest_size: Some(vec2(label.width() * scale, label.height() * scale)),
                        ..Default::default()
                    },
                );
            }
            let digits = self.layout_position("clear_small_digits", vec2(782.0, 116.0 + top));
            self.small_digits(
                digits.x,
                digits.y,
                self.clear_target,
                self.layout_scale("clear_small_digits"),
            );
        }
        let song = self.data.song.replace('-', " ").replace('_', " ");
        let sw = measure_text(&song, font, 24, 1.).width;
        let avail = CANVAS_WIDTH - 904.;
        let scroll = if sw > avail {
            self.song_scroll % (sw + 220.)
        } else {
            0.
        };
        let song_scale = self.layout_scale("song_title");
        let song_position = self.layout_position("song_title", vec2(880.0 - scroll, 105.0 + top));
        draw_text_ex(
            &song,
            song_position.x,
            song_position.y,
            TextParams {
                font,
                font_size: (24.0 * song_scale) as u16,
                color: Color::new(1., 1., 1., alpha),
                ..Default::default()
            },
        );
        let difficulty_scale = self.layout_scale("header_difficulty");
        let difficulty_position =
            self.layout_position("header_difficulty", vec2(880.0, 133.0 + top));
        draw_text_ex(
            &self.data.difficulty.to_uppercase(),
            difficulty_position.x,
            difficulty_position.y,
            TextParams {
                font,
                font_size: (13.0 * difficulty_scale) as u16,
                color: Color::from_rgba(255, 218, 162, 255),
                ..Default::default()
            },
        );
    }
    fn popins(&self) {
        // Draw the sound-system decoration first. The original ResultState
        // places it at z-index 1100, while both pop-in panels use z-index 1200.
        if let Some(s) = &self.assets.system {
            if self.elapsed >= 8. / FPS {
                let position = self.layout_position("sound_system", vec2(-15.0, -180.0));
                s.draw(
                    "sound system",
                    ((self.elapsed - 8. / FPS) * FPS) as usize,
                    position.x,
                    position.y,
                    self.layout_scale("sound_system"),
                    WHITE,
                );
            }
        }
        if let Some(s) = &self.assets.results {
            if self.elapsed >= 6. / FPS {
                let position =
                    self.layout_position("result_logo", vec2(CANVAS_WIDTH - 1480.0, -10.0));
                s.draw(
                    "results instance 1",
                    ((self.elapsed - 6. / FPS) * FPS) as usize,
                    position.x,
                    position.y,
                    self.layout_scale("result_logo"),
                    WHITE,
                );
            }
        }
        // These two panels are z-index 1200 in the original game, above soundSystem.
        if let Some(s) = &self.assets.ratings {
            if self.elapsed >= 21. / FPS {
                let position = self.layout_position("ratings_panel", vec2(-135.0, 135.0));
                s.draw(
                    "Categories",
                    ((self.elapsed - 21. / FPS) * FPS) as usize,
                    position.x,
                    position.y,
                    self.layout_scale("ratings_panel"),
                    WHITE,
                );
            }
        }
        if let Some(s) = &self.assets.score_pop {
            if self.elapsed >= 36. / FPS {
                let position = self.layout_position("score_panel", vec2(-180.0, 515.0));
                s.draw(
                    "tally score",
                    ((self.elapsed - 36. / FPS) * FPS) as usize,
                    position.x,
                    position.y,
                    self.layout_scale("score_panel"),
                    WHITE,
                );
            }
        }
    }
    fn characters(&self) {
        let t = self.elapsed - self.bf_delay();
        if t >= 0. {
            for (index, character) in self.assets.characters.iter().enumerate() {
                let key = format!("character_{index}");
                let position = self.layout_position(&key, character.pos);
                character.draw(t, position, self.layout_scale(&key));
            }
        }
    }
    fn score(&self, font: Option<&Font>) {
        let start = 37. / FPS;
        if self.elapsed < start {
            return;
        }
        let digits = format!("{:010}", self.data.score.max(0));
        let score_scale = self.layout_scale("score_digits");
        let score_position = self.layout_position("score_digits", vec2(35.0, 305.0));
        let mut x = score_position.x;
        for (i, ch) in digits.chars().enumerate() {
            let target = ch.to_digit(10).unwrap_or(0) as usize;
            let t = (self.elapsed - start - i as f32 / FPS).max(0.);
            let done = t >= 41. / FPS + 23. / FPS;
            let value = if done {
                target
            } else {
                ((t * FPS) as usize + i * 7) % 10
            };
            if let Some(sheet) = &self.assets.score_digits {
                sheet.draw(
                    &format!("{} DIGITAL", digit_word(value)),
                    if done { 4 } else { ((t * FPS) as usize) % 5 },
                    x,
                    score_position.y,
                    score_scale,
                    WHITE,
                );
            } else {
                draw_text_ex(
                    &value.to_string(),
                    x,
                    score_position.y + 77.0,
                    TextParams {
                        font,
                        font_size: (56.0 * score_scale) as u16,
                        color: WHITE,
                        ..Default::default()
                    },
                );
            }
            x += 65. * score_scale;
        }
    }
    fn counters(&self, font: Option<&Font>) {
        for (index, c) in self.counters.iter().enumerate() {
            let Some(value) = self.counter_value(c) else {
                continue;
            };
            let key = match index {
                0 => "counter_total",
                1 => "counter_combo",
                2 => "counter_sick",
                3 => "counter_good",
                4 => "counter_bad",
                5 => "counter_shit",
                _ => "counter_misses",
            };
            let scale = self.layout_scale(key);
            let position = self.layout_position(key, vec2(c.x, c.y));
            let digits = value.max(0).to_string();
            if let Some(sheet) = &self.assets.tally {
                for (i, d) in digits.chars().enumerate() {
                    sheet.draw(
                        &format!("{d} small"),
                        0,
                        position.x + i as f32 * 43. * scale,
                        position.y,
                        scale,
                        c.color,
                    );
                }
            } else {
                draw_text_ex(
                    &digits,
                    position.x,
                    position.y + 26. * scale,
                    TextParams {
                        font,
                        font_size: (27.0 * scale) as u16,
                        color: c.color,
                        ..Default::default()
                    },
                );
            }
        }
    }
    fn clear_percent(&self) {
        let start = 37. / FPS;
        if self.elapsed < start {
            return;
        }
        let alpha = ((self.elapsed - start) * 3.).clamp(0., 1.);
        if let Some(label) = &self.assets.large_text {
            let scale = self.layout_scale("clear_large_label");
            let position = self.layout_position("clear_large_label", vec2(830.0, 270.0));
            draw_texture_ex(
                label,
                position.x,
                position.y,
                Color::new(1., 1., 1., alpha),
                DrawTextureParams {
                    dest_size: Some(vec2(label.width() * scale, label.height() * scale)),
                    ..Default::default()
                },
            );
        }
        let digit_scale = self.layout_scale("clear_large_digits");
        let digits = self.layout_position("clear_large_digits", vec2(830.0, 340.0));
        self.large_digits(self.clear_value(), digits.x, digits.y, alpha, digit_scale);
        if self.elapsed >= self.bf_delay() {
            let small = self.layout_position("clear_small_digits", vec2(782.0, 116.0));
            self.small_digits(
                small.x,
                small.y,
                self.clear_target,
                self.layout_scale("clear_small_digits"),
            );
        }
    }
    fn large_digits(&self, value: i32, x: f32, y: f32, alpha: f32, scale: f32) {
        let digits = value.clamp(0, 100).to_string();
        let left = x + if digits.len() == 1 {
            72.
        } else if digits.len() == 2 {
            36.
        } else {
            0.
        };
        for (i, ch) in digits.chars().enumerate() {
            let n = ch.to_digit(10).unwrap_or(0);
            let sheet = if i == 0 {
                self.assets.left_digits.as_ref()
            } else {
                self.assets.right_digits.as_ref()
            };
            if let Some(s) = sheet {
                s.draw(
                    &format!("number {n} 0"),
                    0,
                    left + i as f32 * 72. * scale,
                    y,
                    scale,
                    Color::new(1., 1., 1., alpha),
                );
            }
        }
    }
    fn small_digits(&self, x: f32, y: f32, value: i32, scale: f32) {
        let digits = value.clamp(0, 100).to_string();
        let left = x + if digits.len() == 1 {
            20.
        } else if digits.len() == 2 {
            4.
        } else {
            -12.
        };
        if let Some(s) = &self.assets.small_digits {
            for (i, ch) in digits.chars().enumerate() {
                s.draw(
                    &format!("number {} 0", ch.to_digit(10).unwrap_or(0)),
                    0,
                    left + i as f32 * 32. * scale,
                    y,
                    scale,
                    WHITE,
                );
            }
        } else {
            draw_text(&format!("{value}%"), x, y + 22. * scale, 19. * scale, WHITE);
        }
    }
    fn rank_and_record(&self) {
        if self.elapsed < self.flash_delay() {
            return;
        }
        let t = self.elapsed - self.flash_delay();
        let flash = (1. - t * 2.5).clamp(0., 0.65);
        if flash > 0. {
            draw_rectangle(
                0.,
                0.,
                CANVAS_WIDTH,
                CANVAS_HEIGHT,
                Color::new(1., 0.95, 0.73, flash),
            );
        }
        if let Some(rank) = &self.assets.rank {
            let alpha = ((t - 0.15) * 4.).clamp(0., 1.);
            let scale = (500. / rank.width().max(1.)).min(150. / rank.height().max(1.));
            let editor_scale = self.layout_scale("rank_text");
            let position = self.layout_position("rank_text", vec2(390.0, 240.0));
            draw_texture_ex(
                rank,
                position.x,
                position.y,
                Color::new(1., 1., 1., alpha),
                DrawTextureParams {
                    dest_size: Some(vec2(
                        rank.width() * scale * editor_scale,
                        rank.height() * scale * editor_scale,
                    )),
                    ..Default::default()
                },
            );
        }
        if self.data.is_new_highscore && self.elapsed >= self.highscore_delay() {
            let scale = self.layout_scale("highscore");
            let position = self.layout_position("highscore", vec2(44.0, 557.0));
            if let Some(s) = &self.assets.highscore {
                let frame = ((self.elapsed - self.highscore_delay()) * FPS) as usize;
                s.draw(
                    "highscoreAnim",
                    frame.min(28),
                    position.x,
                    position.y,
                    scale,
                    WHITE,
                );
            } else {
                draw_text(
                    "NEW HIGH SCORE!",
                    position.x,
                    position.y + 33.0 * scale,
                    27.0 * scale,
                    YELLOW,
                );
            }
        }
    }
    fn footer(&self, font: Option<&Font>) {
        let bar_scale = self.layout_scale("footer_bar");
        let bar = self.layout_position("footer_bar", vec2(0.0, CANVAS_HEIGHT - 48.0));
        draw_rectangle(
            bar.x,
            bar.y,
            CANVAS_WIDTH * bar_scale,
            48. * bar_scale,
            BLACK,
        );
        let prompt = "PRESS ENTER TO CONTINUE";
        let text_scale = self.layout_scale("footer_text");
        let w = measure_text(prompt, font, 18, text_scale).width;
        let text_position = self.layout_position(
            "footer_text",
            vec2((CANVAS_WIDTH - w) * 0.5, CANVAS_HEIGHT - 17.0),
        );
        draw_text_ex(
            prompt,
            text_position.x,
            text_position.y,
            TextParams {
                font,
                font_size: (18.0 * text_scale) as u16,
                color: Color::new(1., 1., 1., 0.85),
                ..Default::default()
            },
        );
    }
}
fn digit_word(n: usize) -> &'static str {
    match n {
        0 => "ZERO",
        1 => "ONE",
        2 => "TWO",
        3 => "THREE",
        4 => "FOUR",
        5 => "FIVE",
        6 => "SIX",
        7 => "SEVEN",
        8 => "EIGHT",
        _ => "NINE",
    }
}
#[cfg(test)]
mod tests {
    use super::{digit_word, keyify, result_configs_for_rank};
    #[test]
    fn digital_number_names_match_atlas() {
        assert_eq!(digit_word(0), "ZERO");
        assert_eq!(digit_word(9), "NINE");
    }
    #[test]
    fn score_key_normalizes_song_and_difficulty() {
        assert_eq!(keyify("Dad Battle!"), "dadbattle");
        assert_eq!(keyify("HARD-Mode"), "hardmode");
    }

    #[test]
    fn character_results_accept_native_and_psych_online_json_shapes() {
        let native = serde_json::json!({
            "results": {
                "perfect": [{"assetPath": "native-result"}]
            }
        });
        assert_eq!(
            result_configs_for_rank(&native, "perfect").unwrap()[0]["assetPath"],
            "native-result"
        );

        let psych_online = serde_json::json!({
            "perfect": [{"assetPath": "online-result"}]
        });
        assert_eq!(
            result_configs_for_rank(&psych_online, "perfect").unwrap()[0]["assetPath"],
            "online-result"
        );
        assert!(result_configs_for_rank(&psych_online, "loss").is_none());
    }
}
