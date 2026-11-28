#![allow(non_snake_case)]

use crate::canvas::{CANVAS_HEIGHT, CANVAS_WIDTH, current_viewport, set_canvas_camera};
use crate::objects::note_atlas::NoteAtlas;
use crate::objects::{CharacterSprite, GameCamera};
use crate::states::client_prefs::ClientPrefsData;
use crate::states::input::ControlInputFrame;
use crate::states::options::{CheckboxVisual, draw_bold_text};
use macroquad::audio::{PlaySoundParams, Sound, load_sound_from_bytes, play_sound, stop_sound};
use macroquad::input::{TouchPhase, touches};
use macroquad::prelude::*;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{
    Arc, Mutex,
    mpsc::{self, Receiver, TryRecvError},
};
use std::thread;

const ONLINE_PORT: u16 = 2567;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OnlineScreen {
    Home,
    Join,
    Lobby,
    RoomSettings,
    GameModifiers,
    StageSelect,
    Options,
    Downloader,
}

#[derive(Clone, Debug, Default)]
pub struct OnlineSong {
    pub song: String,
    pub chart: String,
    pub difficulty: String,
    pub stage: String,
    pub song_key: String,
    pub mod_dir: String,
    pub host_skin: Option<[String; 4]>,
    pub guest_skin: Option<[String; 4]>,
    pub host_skin_as_player: bool,
}

#[derive(Clone, Debug)]
pub enum OnlineAction {
    None,
    BackToMainMenu,
    OpenSongPicker,
    OpenCharacterSelect,
    StartGame(OnlineSong),
}

#[derive(Clone, Debug)]
struct PendingOnlineOffer {
    kind: String,
    transfer_id: String,
    folder: String,
    size: u64,
    stage: Option<String>,
}

pub struct OnlineBridge {
    child: Child,
    stdin: BufWriter<ChildStdin>,
    events: Receiver<Value>,
    pending_events: Vec<Value>,
    stderr_tail: Arc<Mutex<Vec<String>>>,
}

impl OnlineBridge {
    pub fn spawn() -> Result<Self, String> {
        let script = locate_bridge_script()?;
        let script_dir = script
            .parent()
            .ok_or_else(|| "No se pudo determinar la carpeta del puente online.".to_string())?;
        let bundled_node = script_dir.join("node.exe");
        let script_name = script
            .file_name()
            .ok_or_else(|| "No se pudo obtener el nombre del puente online.".to_string())?;
        let mut command = if bundled_node.is_file() {
            Command::new(bundled_node)
        } else {
            Command::new("node")
        };
        // Pass only the relative filename. On Windows, handing Node an absolute
        // script path containing spaces can be misparsed by some launch paths
        // (for example, Node receives "D:" as argv[1]).
        command
            .arg(script_name)
            .current_dir(script_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }

        let mut child = command
            .spawn()
            .map_err(|error| format!("No se pudo iniciar Node.js: {error}"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "No se pudo abrir stdin del puente online.".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "No se pudo abrir stdout del puente online.".to_string())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "No se pudo abrir stderr del puente online.".to_string())?;

        let (sender, events) = mpsc::channel();
        let stderr_tail = Arc::new(Mutex::new(Vec::<String>::new()));
        let stderr_history = Arc::clone(&stderr_tail);
        let stderr_sender = sender.clone();
        let diagnostic_log = script_dir.join("bridge.log");

        thread::Builder::new()
            .name("fnf-online-bridge-stderr".into())
            .spawn(move || {
                // Keep the complete Node stack trace on disk. The in-game
                // status line is intentionally short and cannot display it.
                let mut log_file = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&diagnostic_log)
                    .ok();
                if let Some(file) = log_file.as_mut() {
                    let _ = writeln!(file, "\n--- Node bridge stderr ---");
                    let _ = file.flush();
                }

                let reader = BufReader::new(stderr);
                for line in reader.lines() {
                    let Ok(line) = line else { break };
                    let line = line.trim().to_string();
                    if line.is_empty() {
                        continue;
                    }
                    if let Some(file) = log_file.as_mut() {
                        let _ = writeln!(file, "{line}");
                        let _ = file.flush();
                    }
                    if let Ok(mut history) = stderr_history.lock() {
                        history.push(line.clone());
                        if history.len() > 12 {
                            history.remove(0);
                        }
                    }
                    let _ = stderr_sender.send(json!({
                        "type": "bridgeDiagnostic",
                        "message": line
                    }));
                }
            })
            .map_err(|error| format!("No se pudo iniciar el lector de errores online: {error}"))?;

        thread::Builder::new()
            .name("fnf-online-bridge-reader".into())
            .spawn(move || {
                let reader = BufReader::new(stdout);
                for line in reader.lines() {
                    let Ok(line) = line else { break };
                    if let Ok(value) = serde_json::from_str::<Value>(&line) {
                        if sender.send(value).is_err() {
                            break;
                        }
                    }
                }
            })
            .map_err(|error| format!("No se pudo iniciar el lector online: {error}"))?;

        // Do not expose the bridge until Node has installed its stdin reader.
        // This also turns an early Node crash into a useful startup error.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        let mut pending_events = Vec::new();
        let mut ready = false;
        while std::time::Instant::now() < deadline {
            if let Some(status) = child
                .try_wait()
                .map_err(|error| format!("No se pudo comprobar Node.js: {error}"))?
            {
                let details = bridge_stderr_summary(&stderr_tail);
                return Err(format!(
                    "Node.js se cerró durante el arranque ({status}). {details}"
                ));
            }

            match events.recv_timeout(std::time::Duration::from_millis(100)) {
                Ok(event) => {
                    ready |= event.get("type").and_then(Value::as_str) == Some("ready");
                    pending_events.push(event);
                    if ready {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let details = bridge_stderr_summary(&stderr_tail);
                    return Err(format!(
                        "El puente Node.js cerró sus canales durante el arranque. {details}"
                    ));
                }
            }
        }

        if !ready {
            let details = bridge_stderr_summary(&stderr_tail);
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "Node.js no confirmó que el puente estuviera listo en 8 segundos. {details}"
            ));
        }

        Ok(Self {
            child,
            stdin: BufWriter::new(stdin),
            events,
            pending_events,
            stderr_tail,
        })
    }

    pub fn send(&mut self, command: Value) -> Result<(), String> {
        // Serialize in memory first. A broken Windows pipe is a transport
        // error, not a JSON serialization error.
        let payload = serde_json::to_vec(&command)
            .map_err(|error| format!("No se pudo convertir el comando online a JSON: {error}"))?;
        let result = self
            .stdin
            .write_all(&payload)
            .and_then(|_| self.stdin.write_all(b"\n"))
            .and_then(|_| self.stdin.flush());
        if let Err(error) = result {
            let process_state = match self.child.try_wait() {
                Ok(Some(status)) => format!("Node.js terminó con código {status}."),
                Ok(None) => "Node.js sigue activo, pero cerró su entrada.".to_string(),
                Err(check_error) => format!("No se pudo consultar Node.js: {check_error}."),
            };
            let details = bridge_stderr_summary(&self.stderr_tail);
            return Err(format!(
                "No se pudo enviar el comando al puente online: {error}. {process_state} {details}"
            ));
        }
        Ok(())
    }

    pub fn poll(&mut self) -> Vec<Value> {
        let mut result = std::mem::take(&mut self.pending_events);
        loop {
            match self.events.try_recv() {
                Ok(event) => result.push(event),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
        result
    }

    pub fn shutdown(&mut self) {
        let _ = self.send(json!({ "cmd": "shutdown" }));

        // Give Node time to close Colyseus and its Cloudflare child process.
        // Killing it immediately can orphan cloudflared or leave a port bound.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                _ => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    return;
                }
            }
        }
    }
}

impl Drop for OnlineBridge {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn bridge_stderr_summary(history: &Arc<Mutex<Vec<String>>>) -> String {
    history
        .lock()
        .map(|lines| {
            if lines.is_empty() {
                String::new()
            } else {
                format!("Detalle de Node.js: {}", lines.join(" | "))
            }
        })
        .unwrap_or_default()
}

fn default_cloudflared_path(configured: &str) -> String {
    let mut candidates = Vec::new();
    if let Ok(executable) = std::env::current_exe() {
        if let Some(directory) = executable.parent() {
            candidates.push(directory.join("online-runtime").join("cloudflared.exe"));
            candidates.push(directory.join("cloudflared.exe"));
        }
    }
    if let Ok(directory) = std::env::current_dir() {
        candidates.push(directory.join("online-runtime").join("cloudflared.exe"));
    }

    if let Some(path) = candidates.into_iter().find(|path| path.is_file()) {
        return path.to_string_lossy().into_owned();
    }

    let configured_path = PathBuf::from(configured);
    if configured_path.is_file() {
        return configured_path.to_string_lossy().into_owned();
    }
    non_empty(configured, "cloudflared")
}

fn default_online_tunnel_config_path() -> String {
    locate_bridge_script()
        .ok()
        .and_then(|script| {
            script
                .parent()
                .map(|directory| directory.join("cloudflared.yml"))
        })
        .filter(|path| path.is_file())
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| "online-runtime/cloudflared.yml".to_string())
}

fn locate_bridge_script() -> Result<PathBuf, String> {
    let mut candidates = Vec::new();
    if let Ok(executable) = std::env::current_exe() {
        if let Some(directory) = executable.parent() {
            candidates.push(directory.join("online-runtime").join("bridge.js"));
            candidates.push(
                directory
                    .join("..")
                    .join("online-runtime")
                    .join("bridge.js"),
            );
            candidates.push(
                directory
                    .join("..")
                    .join("..")
                    .join("online-runtime")
                    .join("bridge.js"),
            );
        }
    }
    if let Ok(directory) = std::env::current_dir() {
        candidates.push(directory.join("online-runtime").join("bridge.js"));
    }

    candidates
        .into_iter()
        .map(|path| path.canonicalize().unwrap_or(path))
        .find(|path| path.is_file())
        .ok_or_else(|| {
            "No se encontró online-runtime/bridge.js. Coloca la carpeta online-runtime junto al ejecutable."
                .to_string()
        })
}

#[derive(Clone, Debug)]
struct OnlinePlayer {
    id: String,
    name: String,
    side: String,
    host: bool,
    ready: bool,
    loaded: bool,
    match_ready: bool,
    score: i64,
    misses: i64,
    skin: Option<[String; 4]>,
    skin_reported: bool,
    skin_as_player: bool,
}

impl OnlinePlayer {
    fn from_value(value: &Value) -> Option<Self> {
        Some(Self {
            id: value.get("id")?.as_str()?.to_string(),
            name: value
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Player")
                .to_string(),
            side: value
                .get("side")
                .and_then(Value::as_str)
                .unwrap_or("?")
                .to_string(),
            host: value
                .get("isHost")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            ready: value.get("ready").and_then(Value::as_bool).unwrap_or(false),
            loaded: value
                .get("loaded")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            match_ready: value
                .get("matchReady")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            score: value.get("score").and_then(Value::as_i64).unwrap_or(0),
            misses: value.get("misses").and_then(Value::as_i64).unwrap_or(0),
            skin: value.get("skin").and_then(|skin| {
                let values = skin.as_array()?;
                if values.len() != 4 {
                    return None;
                }
                Some([
                    values[0].as_str()?.to_string(),
                    values[1].as_str()?.to_string(),
                    values[2].as_str()?.to_string(),
                    values[3].as_str()?.to_string(),
                ])
            }),
            skin_reported: value
                .get("skinReported")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            skin_as_player: value
                .get("skinAsPlayer")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
    }
}

struct OnlineUiIcon {
    texture: Texture2D,
    atlas: NoteAtlas,
    idle_prefix: String,
}

struct OnlineLobbyLayer {
    name: String,
    texture: Texture2D,
    position: Vec2,
    scroll_factor: Vec2,
}

struct OnlineLobbyCharacter {
    ready: bool,
    sprite: CharacterSprite,
}

pub struct OnlineMenu {
    background: Option<Texture2D>,
    cool_lines: Option<Texture2D>,
    font: Option<Font>,
    alphabet: Option<Texture2D>,
    alphabet_atlas: Option<NoteAtlas>,
    checkbox_texture: Option<Texture2D>,
    checkbox_atlas: Option<NoteAtlas>,
    room_setting_checkboxes: Vec<Option<CheckboxVisual>>,
    game_modifier_checkboxes: Vec<Option<CheckboxVisual>>,
    lobby_icons: Vec<OnlineUiIcon>,
    lobby_layers: Vec<OnlineLobbyLayer>,
    lobby_camera: GameCamera,
    lobby_girlfriend: Option<CharacterSprite>,
    lobby_characters: Vec<OnlineLobbyCharacter>,
    lobby_character_signature: String,
    lobby_beat_elapsed: f32,
    lobby_beat_count: u64,
    lobby_window_alpha: f32,
    lobby_window_color_index: usize,
    antialiasing: bool,
    screen: OnlineScreen,
    options_return_screen: OnlineScreen,
    chat_focused: bool,
    invite_input_focused: bool,
    room_settings: Value,
    stage_options: Vec<crate::backend::mod_support::StageInfo>,
    pending_stage_name: Option<String>,
    gamebanana_query: String,
    gamebanana_results: Vec<Value>,
    gamebanana_page: u32,
    gamebanana_loading: bool,
    gamebanana_search_focused: bool,
    selected: usize,
    settings_scroll: f32,
    bridge: Option<OnlineBridge>,
    nickname: String,
    invite_input: String,
    join_dialog_pending: bool,
    join_dialog_receiver: Option<Receiver<Result<Option<String>, String>>>,
    pending_offers: VecDeque<PendingOnlineOffer>,
    active_offer: Option<PendingOnlineOffer>,
    offer_dialog: Option<Receiver<bool>>,
    invite_code: String,
    room_id: String,
    tunnel_address: String,
    status: String,
    error: String,
    is_host: bool,
    session_id: String,
    players: Vec<OnlinePlayer>,
    incoming_game_events: Vec<Value>,
    song_name: String,
    song_selected: bool,
    tunnel_mode: usize,
    custom_url: String,
    tunnel_name: String,
    cloudflared_path: String,
    cloudflared_config: String,
    port: u16,
    editing_option: bool,
    chat_input: String,
    chat_lines: Vec<String>,
    pending_action: Option<OnlineAction>,
    elapsed: f32,
    match_loaded_sent: bool,
    match_ready_prompt: bool,
    match_local_ready: bool,
    match_countdown_started: bool,
    pending_mod_song: Option<OnlineSong>,
    pending_mod_folder: String,
    mod_waiting_guest_install: bool,
    song_key: String,
    song_mod_dir: String,
    local_skin: Option<[String; 4]>,
    local_skin_as_player: bool,
    skin_info_sent: bool,
    local_skin_transfer_started: bool,
    local_skin_transfer_done: bool,
    local_skin_transfer_failed: bool,
    remote_skin_installed: bool,
    skin_transfer_pending: bool,
    mod_transfer_pending: bool,
    stage_transfer_pending: bool,
    lobby_instrument: Option<Sound>,
    lobby_instrument_key: String,
}

async fn load_online_icon(
    image: &str,
    idle_prefix: &str,
    antialiasing: bool,
) -> Option<OnlineUiIcon> {
    let texture = crate::backend::mod_support::load_texture(&format!("assets/images/{image}.png"))
        .await
        .ok()?;
    texture.set_filter(if antialiasing {
        FilterMode::Linear
    } else {
        FilterMode::Nearest
    });
    let xml =
        crate::backend::mod_support::read_asset_text(&format!("assets/images/{image}.xml")).ok()?;
    Some(OnlineUiIcon {
        texture,
        atlas: NoteAtlas::from_xml(&xml),
        idle_prefix: idle_prefix.to_string(),
    })
}

fn online_mouse_canvas() -> Option<Vec2> {
    let (mx, my) = mouse_position();
    let position = vec2(mx, my) / macroquad::window::screen_dpi_scale().max(0.01);
    let (vx, vy, vw, vh) = current_viewport();
    if vw <= 0
        || vh <= 0
        || position.x < vx as f32
        || position.y < vy as f32
        || position.x >= (vx + vw) as f32
        || position.y >= (vy + vh) as f32
    {
        return None;
    }
    Some(vec2(
        (position.x - vx as f32) * CANVAS_WIDTH / vw as f32,
        (position.y - vy as f32) * CANVAS_HEIGHT / vh as f32,
    ))
}

#[derive(Clone, Copy)]
enum OnlineTextAlignment {
    Left,
    Center,
    Right,
}

fn draw_vcr_text(
    font: Option<&Font>,
    text: &str,
    x: f32,
    y: f32,
    size: u16,
    color: Color,
    align: OnlineTextAlignment,
) {
    let width = measure_text(text, font, size, 1.0).width;
    let draw_x = match align {
        OnlineTextAlignment::Left => x,
        OnlineTextAlignment::Center => x - width * 0.5,
        OnlineTextAlignment::Right => x - width,
    };
    let params = |color| TextParams {
        font,
        font_size: size,
        color,
        ..Default::default()
    };
    for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
        draw_text_ex(text, draw_x + dx, y + dy, params(BLACK));
    }
    draw_text_ex(text, draw_x, y, params(color));
}

impl OnlineMenu {
    pub async fn load(prefs: &ClientPrefsData) -> Self {
        let background = crate::backend::mod_support::load_texture("assets/images/menuDesat.png")
            .await
            .ok();
        if let Some(texture) = background.as_ref() {
            texture.set_filter(if prefs.antialiasing {
                FilterMode::Linear
            } else {
                FilterMode::Nearest
            });
        }
        let cool_lines = crate::backend::mod_support::load_texture("assets/images/coolLines.png")
            .await
            .ok();
        if let Some(texture) = cool_lines.as_ref() {
            texture.set_filter(if prefs.antialiasing {
                FilterMode::Linear
            } else {
                FilterMode::Nearest
            });
        }
        let font = crate::backend::mod_support::load_ttf_font("assets/fonts/vcr.ttf")
            .await
            .ok();
        let alphabet = crate::backend::mod_support::load_texture("assets/images/alphabet.png")
            .await
            .ok();
        if let Some(texture) = alphabet.as_ref() {
            texture.set_filter(if prefs.antialiasing {
                FilterMode::Linear
            } else {
                FilterMode::Nearest
            });
        }
        let alphabet_atlas =
            crate::backend::mod_support::read_asset_text("assets/images/alphabet.xml")
                .ok()
                .map(|xml| NoteAtlas::from_xml(&xml));
        let checkbox_texture =
            crate::backend::mod_support::load_texture("assets/images/checkboxanim.png")
                .await
                .ok();
        if let Some(texture) = checkbox_texture.as_ref() {
            texture.set_filter(if prefs.antialiasing {
                FilterMode::Linear
            } else {
                FilterMode::Nearest
            });
        }
        let checkbox_atlas =
            crate::backend::mod_support::read_asset_text("assets/images/checkboxanim.xml")
                .ok()
                .map(|xml| NoteAtlas::from_xml(&xml));
        let room_setting_checkboxes = vec![
            Some(CheckboxVisual::new(false)),
            Some(CheckboxVisual::new(false)),
            None,
            Some(CheckboxVisual::new(false)),
            Some(CheckboxVisual::new(false)),
            None,
            None,
            None,
            None,
            None,
        ];
        let game_modifier_checkboxes = vec![
            None,
            None,
            None,
            None,
            None,
            Some(CheckboxVisual::new(false)),
            Some(CheckboxVisual::new(false)),
            Some(CheckboxVisual::new(false)),
        ];
        let mut lobby_icons = Vec::new();
        for (image, animation) in [
            ("online_play", "play"),
            ("online_chat", "chat"),
            ("online_settings", "settings"),
        ] {
            if let Some(icon) = load_online_icon(image, animation, prefs.antialiasing).await {
                lobby_icons.push(icon);
            }
        }
        let mut lobby_layers = Vec::new();
        for (image, x, y, scroll_x, scroll_y) in [
            ("sky", -1585.0, -526.0, 1.0, 1.0),
            ("city", -1399.0, -100.0, 0.9, 1.0),
            ("window", -1131.0, 69.0, 0.9, 1.0),
            ("behindTrain", -94.0, -42.0, 1.0, 1.0),
            ("street", -1268.0, -44.0, 1.0, 1.0),
        ] {
            if let Ok(texture) = crate::backend::mod_support::load_texture(&format!(
                "assets/images/lobby/{image}.png"
            ))
            .await
            {
                texture.set_filter(if prefs.antialiasing {
                    FilterMode::Linear
                } else {
                    FilterMode::Nearest
                });
                lobby_layers.push(OnlineLobbyLayer {
                    name: image.to_string(),
                    texture,
                    position: vec2(x, y),
                    scroll_factor: vec2(scroll_x, scroll_y),
                });
            }
        }
        let lobby_girlfriend =
            CharacterSprite::load("gf", vec2(400.0, 130.0), false, 1.0, prefs.antialiasing).await;
        let mut lobby_camera = GameCamera::new(CANVAS_WIDTH, CANVAS_HEIGHT);
        // Match RoomState.hx exactly: camera scroll (200, 130), zoom 0.5.
        lobby_camera.scroll.x = 200.0;
        lobby_camera.scroll.y = 130.0;
        lobby_camera.zoom = 0.5;

        Self {
            background,
            cool_lines,
            font,
            alphabet,
            alphabet_atlas,
            checkbox_texture,
            checkbox_atlas,
            room_setting_checkboxes,
            game_modifier_checkboxes,
            lobby_icons,
            lobby_layers,
            lobby_camera,
            lobby_girlfriend,
            lobby_characters: Vec::new(),
            lobby_character_signature: String::new(),
            lobby_beat_elapsed: 0.0,
            lobby_beat_count: 0,
            lobby_window_alpha: 0.0,
            lobby_window_color_index: 0,
            antialiasing: prefs.antialiasing,
            screen: OnlineScreen::Home,
            options_return_screen: OnlineScreen::Home,
            chat_focused: false,
            invite_input_focused: false,
            room_settings: json!({
                "anarchyMode": false,
                "allPlayersChoose": false,
                "oneLaneMode": "off",
                "hideGF": false,
                "disableSkins": false,
                "winCondition": 0,
                "selectedStage": "chart",
                "stageMod": "",
                "gameModifiers": {
                    "scrollType": "multiplicative",
                    "scrollSpeed": 1.0,
                    "songSpeed": 1.0,
                    "healthGain": 1.0,
                    "healthLoss": 1.0,
                    "instakill": false,
                    "practice": false,
                    "botplay": false
                }
            }),
            stage_options: Vec::new(),
            pending_stage_name: None,
            gamebanana_query: String::new(),
            gamebanana_results: Vec::new(),
            gamebanana_page: 1,
            gamebanana_loading: false,
            gamebanana_search_focused: false,
            selected: 0,
            settings_scroll: 0.0,
            bridge: None,
            nickname: non_empty(&prefs.onlineNickname, "Player"),
            invite_input: String::new(),
            join_dialog_pending: false,
            join_dialog_receiver: None,
            pending_offers: VecDeque::new(),
            active_offer: None,
            offer_dialog: None,
            invite_code: String::new(),
            room_id: String::new(),
            tunnel_address: String::new(),
            status: "Elige Host o Join.".into(),
            error: String::new(),
            is_host: false,
            session_id: String::new(),
            players: Vec::new(),
            incoming_game_events: Vec::new(),
            song_name: String::new(),
            song_selected: false,
            // Use a credential-free Quick Tunnel on clean installs.
            // Named tunnels remain available when the user explicitly selects Custom.
            tunnel_mode: if prefs.onlineTunnelMode.eq_ignore_ascii_case("custom") {
                1
            } else {
                0
            },
            custom_url: prefs.onlineCustomUrl.trim().to_string(),
            tunnel_name: prefs.onlineTunnelName.trim().to_string(),
            cloudflared_path: default_cloudflared_path(&prefs.cloudflaredPath),
            cloudflared_config: non_empty(
                &prefs.onlineCloudflaredConfig,
                &default_online_tunnel_config_path(),
            ),
            port: if prefs.onlinePort < 1024 {
                ONLINE_PORT
            } else {
                prefs.onlinePort
            },
            editing_option: false,
            chat_input: String::new(),
            chat_lines: Vec::new(),
            pending_action: None,
            elapsed: 0.0,
            match_loaded_sent: false,
            match_ready_prompt: false,
            match_local_ready: false,
            match_countdown_started: false,
            pending_mod_song: None,
            pending_mod_folder: String::new(),
            mod_waiting_guest_install: false,
            song_key: String::new(),
            song_mod_dir: String::new(),
            lobby_instrument: None,
            lobby_instrument_key: String::new(),
            local_skin: prefs.currentSkin.clone(),
            local_skin_as_player: prefs.currentSkinAsPlayer,
            skin_info_sent: false,
            local_skin_transfer_started: false,
            local_skin_transfer_done: prefs
                .currentSkin
                .as_ref()
                .is_none_or(|skin| skin[3].trim().is_empty()),
            local_skin_transfer_failed: false,
            remote_skin_installed: false,
            skin_transfer_pending: false,
            mod_transfer_pending: false,
            stage_transfer_pending: false,
        }
    }

    pub async fn update(
        &mut self,
        elapsed: f32,
        input: ControlInputFrame,
        prefs: &mut ClientPrefsData,
    ) -> OnlineAction {
        let dt = elapsed.clamp(0.0, 0.1);
        self.elapsed += dt;
        self.poll_bridge_events();
        self.poll_offer_dialog();
        self.sync_equipped_skin();
        self.update_room_setting_checkboxes(dt);
        self.update_game_modifier_checkboxes(dt);

        if matches!(
            self.screen,
            OnlineScreen::RoomSettings | OnlineScreen::GameModifiers | OnlineScreen::Options
        ) {
            let delta = self.selected as f32 - self.settings_scroll;
            self.settings_scroll += delta * (1.0 - (-dt * 9.6).exp());
            if delta.abs() < 0.001 {
                self.settings_scroll = self.selected as f32;
            }
        }

        if matches!(
            self.screen,
            OnlineScreen::Lobby | OnlineScreen::RoomSettings
        ) {
            self.refresh_lobby_characters().await;
            let beat_interval = 60.0 / 102.0;
            self.lobby_beat_elapsed += dt;
            while self.lobby_beat_elapsed >= beat_interval {
                self.lobby_beat_elapsed -= beat_interval;
                self.lobby_beat_count = self.lobby_beat_count.wrapping_add(1);
                if let Some(gf) = self.lobby_girlfriend.as_mut() {
                    gf.dance();
                }
                for character in &mut self.lobby_characters {
                    if !character.ready {
                        character.sprite.dance();
                    }
                }
                // LobbyStage.phillyWindow flashes on every fourth beat.
                if self.lobby_beat_count % 4 == 0 {
                    self.lobby_window_color_index = (self.lobby_window_color_index + 1) % 5;
                    self.lobby_window_alpha = 1.0;
                }
            }
            self.lobby_window_alpha = (self.lobby_window_alpha - beat_interval * dt * 1.5).max(0.0);
            if let Some(gf) = self.lobby_girlfriend.as_mut() {
                gf.update(dt, 147.0, 1.0);
            }
            for character in &mut self.lobby_characters {
                character.sprite.update(dt, 147.0, 1.0);
            }
        }
        if let Some(action) = self.pending_action.take() {
            return action;
        }

        match self.screen {
            OnlineScreen::Home => self.update_home(input),
            OnlineScreen::Join => self.update_join(input),
            OnlineScreen::Lobby => self.update_lobby(input),
            OnlineScreen::RoomSettings => self.update_room_settings(input, prefs),
            OnlineScreen::GameModifiers => self.update_game_modifiers(input),
            OnlineScreen::StageSelect => self.update_stage_select(input),
            OnlineScreen::Options => self.update_options(input, prefs),
            OnlineScreen::Downloader => self.update_gamebanana(input),
        }
    }

    async fn refresh_lobby_characters(&mut self) {
        let signature = self
            .players
            .iter()
            .map(|player| {
                let skin = player
                    .skin
                    .as_ref()
                    .map(|skin| skin.join("|"))
                    .unwrap_or_default();
                format!(
                    "{}:{}:{}:{}:{}:{}",
                    player.id, player.name, player.side, player.ready, player.skin_reported, skin
                )
            })
            .collect::<Vec<_>>()
            .join(";");
        if signature == self.lobby_character_signature {
            return;
        }
        self.lobby_character_signature = signature;
        let players = self.players.clone();
        let mut visuals = Vec::with_capacity(players.len());
        for player in players {
            let is_player = player.side.eq_ignore_ascii_case("bf");
            let skin = player.skin.as_ref();
            let (character_name, mod_folder) = if let Some(skin) = skin {
                let suffix = if is_player { &skin[2] } else { &skin[1] };
                (
                    format!("{}{}", skin[0].trim(), suffix.trim()),
                    skin[3].trim().to_string(),
                )
            } else {
                (
                    if is_player {
                        "bf".to_string()
                    } else {
                        "dad".to_string()
                    },
                    String::new(),
                )
            };
            // LobbyCharacter.repos() in Psych Online places opponent at x=200 and BF at x=700.
            let group_position = if is_player {
                vec2(700.0, 120.0)
            } else {
                vec2(200.0, 120.0)
            };
            let mut sprite = if mod_folder.is_empty() {
                CharacterSprite::load(
                    &character_name,
                    group_position,
                    is_player,
                    1.0,
                    self.antialiasing,
                )
                .await
            } else {
                CharacterSprite::load_from_mod(
                    &character_name,
                    group_position,
                    is_player,
                    1.0,
                    self.antialiasing,
                    Some(&mod_folder),
                )
                .await
            };
            if sprite.is_none() {
                let fallback = if is_player { "bf" } else { "dad" };
                sprite = CharacterSprite::load(
                    fallback,
                    group_position,
                    is_player,
                    1.0,
                    self.antialiasing,
                )
                .await;
            }
            if let Some(mut sprite) = sprite {
                if player.ready {
                    sprite.play_animation_with_force("ready", true);
                }
                visuals.push(OnlineLobbyCharacter {
                    ready: player.ready,
                    sprite,
                });
            }
        }
        self.lobby_characters = visuals;
    }

    fn sync_equipped_skin(&mut self) {
        if self.screen != OnlineScreen::Lobby || self.session_id.is_empty() {
            return;
        }
        if self.mod_transfer_pending
            || self.mod_waiting_guest_install
            || self.pending_mod_song.is_some()
        {
            return;
        }

        if !self.skin_info_sent {
            if let Some(bridge) = self.bridge.as_mut() {
                match bridge.send(json!({
                    "cmd": "setSkin",
                    "skin": self.local_skin.clone(),
                    "skinAsPlayer": self.local_skin_as_player
                })) {
                    Ok(()) => self.skin_info_sent = true,
                    Err(error) => self.error = format!("No se pudo sincronizar la skin: {error}"),
                }
            }
        }

        if self.players.len() < 2 {
            return;
        }
        let Some(remote) = self
            .players
            .iter()
            .find(|player| player.id != self.session_id)
        else {
            return;
        };
        if !remote.skin_reported {
            return;
        }

        let local_folder = self
            .local_skin
            .as_ref()
            .map(|skin| skin[3].trim())
            .unwrap_or("");
        let remote_folder = remote
            .skin
            .as_ref()
            .map(|skin| skin[3].trim())
            .unwrap_or("");

        if remote_folder.is_empty() {
            self.remote_skin_installed = true;
        }
        if local_folder.is_empty() {
            self.local_skin_transfer_done = true;
        }

        if local_folder.is_empty()
            || self.skin_transfer_pending
            || self.local_skin_transfer_done
            || self.local_skin_transfer_started
            || self.local_skin_transfer_failed
        {
            return;
        }

        let host_folder = self
            .players
            .iter()
            .find(|player| player.host)
            .and_then(|player| player.skin.as_ref())
            .map(|skin| skin[3].trim())
            .unwrap_or("");
        // Host sends first when it has a mod skin. Otherwise the guest sends
        // first; this serializes both directions through the existing ZIP pipeline.
        let may_send = self.is_host || host_folder.is_empty() || self.remote_skin_installed;
        if !may_send || (self.is_host && self.tunnel_address.is_empty()) {
            return;
        }

        if let Some(bridge) = self.bridge.as_mut() {
            match bridge.send(json!({
                "cmd": "prepareSkinMod",
                "folder": local_folder,
                "displayName": format!("skin {}", self.local_skin.as_ref().map(|skin| skin[0].as_str()).unwrap_or("character")),
                "cloudflaredPath": self.cloudflared_path
            })) {
                Ok(()) => {
                    self.local_skin_transfer_started = true;
                    self.status = format!("Sincronizando skin mod: {local_folder}...");
                    self.error.clear();
                }
                Err(error) => {
                    self.local_skin_transfer_failed = true;
                    self.error = format!("No se pudo iniciar la transferencia de la skin: {error}");
                }
            }
        }
    }

    fn skin_sync_ready(&self) -> bool {
        let Some(local) = self
            .players
            .iter()
            .find(|player| player.id == self.session_id)
        else {
            return false;
        };
        let Some(remote) = self
            .players
            .iter()
            .find(|player| player.id != self.session_id)
        else {
            return false;
        };
        if !self.skin_info_sent || !local.skin_reported || !remote.skin_reported {
            return false;
        }

        let local_folder = self
            .local_skin
            .as_ref()
            .map(|skin| skin[3].trim())
            .unwrap_or("");
        let remote_folder = remote
            .skin
            .as_ref()
            .map(|skin| skin[3].trim())
            .unwrap_or("");
        (local_folder.is_empty() || self.local_skin_transfer_done)
            && (remote_folder.is_empty() || self.remote_skin_installed)
            && !self.skin_transfer_pending
            && !self.local_skin_transfer_failed
    }

    fn update_home(&mut self, input: ControlInputFrame) -> OnlineAction {
        const ITEMS: [&str; 4] = ["JOIN", "HOST", "OPTIONS", "MOD DOWNLOADER"];
        const START_Y: f32 = 242.0;
        const LINE_HEIGHT: f32 = 40.0;
        if input.back_pressed {
            return OnlineAction::BackToMainMenu;
        }
        if input.ui_up_pressed {
            self.selected = (self.selected + ITEMS.len() - 1) % ITEMS.len();
        } else if input.ui_down_pressed {
            self.selected = (self.selected + 1) % ITEMS.len();
        }
        let mut clicked = false;
        if let Some(point) = online_mouse_canvas() {
            for index in 0..ITEMS.len() {
                let y = START_Y + index as f32 * LINE_HEIGHT;
                if Rect::new(250.0, y - 27.0, 780.0, LINE_HEIGHT).contains(point) {
                    self.selected = index;
                    clicked = is_mouse_button_pressed(MouseButton::Left);
                    break;
                }
            }
        }
        for touch in touches()
            .iter()
            .filter(|touch| touch.phase == TouchPhase::Started)
        {
            let position = touch.position / macroquad::window::screen_dpi_scale().max(0.01);
            let (vx, vy, vw, vh) = current_viewport();
            if vw <= 0
                || vh <= 0
                || position.x < vx as f32
                || position.y < vy as f32
                || position.x >= (vx + vw) as f32
                || position.y >= (vy + vh) as f32
            {
                continue;
            }
            let point = vec2(
                (position.x - vx as f32) * CANVAS_WIDTH / vw as f32,
                (position.y - vy as f32) * CANVAS_HEIGHT / vh as f32,
            );
            for index in 0..ITEMS.len() {
                let y = START_Y + index as f32 * LINE_HEIGHT;
                if Rect::new(250.0, y - 27.0, 780.0, LINE_HEIGHT).contains(point) {
                    self.selected = index;
                    clicked = true;
                    break;
                }
            }
        }
        let accept =
            input.accept_pressed || input.menu_action_a_pressed || input.space_pressed || clicked;
        if !accept {
            return OnlineAction::None;
        }
        match self.selected {
            0 => {
                self.screen = OnlineScreen::Join;
                self.selected = 0;
                self.join_dialog_pending = true;
                self.error.clear();
                self.status = "Esperando el enlace de invitacion...".into();
            }
            1 => self.begin_host(),
            2 => {
                self.options_return_screen = OnlineScreen::Home;
                self.screen = OnlineScreen::Options;
                self.selected = 0;
                self.error.clear();
            }
            _ => {
                if self.ensure_bridge() {
                    self.screen = OnlineScreen::Downloader;
                    self.gamebanana_page = 1;
                    self.gamebanana_results.clear();
                    self.gamebanana_loading = false;
                    self.gamebanana_search_focused = true;
                    self.selected = 0;
                    self.request_gamebanana_search();
                } else {
                    self.screen = OnlineScreen::Home;
                }
            }
        }
        OnlineAction::None
    }
    pub fn captures_text_input(&self) -> bool {
        self.invite_input_focused
            || self.chat_focused
            || self.gamebanana_search_focused
            || self.editing_option
    }
    fn update_join(&mut self, input: ControlInputFrame) -> OnlineAction {
        if self.join_dialog_pending {
            self.join_dialog_pending = false;
            let (sender, receiver) = mpsc::channel();
            self.join_dialog_receiver = Some(receiver);
            self.status = "Waiting for response...".into();
            let spawn_result = thread::Builder::new()
                .name("fnf-online-join-input".into())
                .spawn(move || {
                    let result = prompt_invitation_dialog();
                    let _ = sender.send(result);
                });
            if let Err(error) = spawn_result {
                self.join_dialog_receiver = None;
                self.error = format!("Could not start the join-link dialog: {error}");
                self.status = "Could not open the invitation prompt.".into();
                return OnlineAction::None;
            }
            return OnlineAction::None;
        }
        let dialog_poll = self
            .join_dialog_receiver
            .as_ref()
            .map(|receiver| receiver.try_recv());
        if let Some(dialog_poll) = dialog_poll {
            match dialog_poll {
                Ok(dialog_result) => {
                    self.join_dialog_receiver = None;
                    match dialog_result {
                        Ok(Some(invitation)) if !invitation.trim().is_empty() => {
                            self.invite_input = invitation.trim().to_string();
                            self.begin_join();
                            self.invite_input_focused = false;
                            return OnlineAction::None;
                        }
                        Ok(_) => {
                            self.screen = OnlineScreen::Home;
                            self.selected = 0;
                            self.status = "Unirse cancelado.".into();
                            self.invite_input_focused = false;
                            return OnlineAction::None;
                        }
                        Err(error) => self.error = error,
                    }
                }
                Err(TryRecvError::Empty) => return OnlineAction::None,
                Err(TryRecvError::Disconnected) => {
                    self.join_dialog_receiver = None;
                    self.error = "The join-link dialog closed unexpectedly.".into();
                }
            }
        }
        if self.invite_input_focused {
            if let Some(point) = online_mouse_canvas() {
                if is_mouse_button_pressed(MouseButton::Left)
                    && !Rect::new(260.0, 286.0, 760.0, 64.0).contains(point)
                {
                    self.invite_input_focused = false;
                    return OnlineAction::None;
                }
                if Rect::new(260.0, 286.0, 760.0, 64.0).contains(point)
                    && is_mouse_button_pressed(MouseButton::Left)
                {
                    self.invite_input_focused = true;
                }
            }
            if is_key_pressed(KeyCode::Backspace) {
                self.invite_input.pop();
            }
            while let Some(character) = get_char_pressed() {
                if !character.is_control() && self.invite_input.len() < 300 {
                    self.invite_input.push(character);
                }
            }
            if is_key_pressed(KeyCode::Enter) {
                self.invite_input_focused = false;
                if self.invite_input.trim().is_empty() {
                    self.error = "Introduce CODIGO;wss://URL-DEL-HOST".into();
                } else {
                    self.begin_join();
                }
            }
            return OnlineAction::None;
        }
        if input.back_pressed {
            self.screen = OnlineScreen::Home;
            self.selected = 0;
            self.status = "Elige Host o Join.".into();
            return OnlineAction::None;
        }
        if let Some(point) = online_mouse_canvas() {
            if Rect::new(260.0, 286.0, 760.0, 64.0).contains(point)
                && is_mouse_button_pressed(MouseButton::Left)
            {
                self.invite_input_focused = true;
            }
        }
        OnlineAction::None
    }
    fn update_lobby(&mut self, input: ControlInputFrame) -> OnlineAction {
        const ITEMS: [&str; 6] = [
            "READY / NOT READY",
            "CHOOSE SONG",
            "START MATCH",
            "CHAT",
            "CHANGE CHARACTER",
            "LEAVE ROOM",
        ];
        if self.chat_focused {
            if let Some(point) = online_mouse_canvas() {
                if is_mouse_button_pressed(MouseButton::Left)
                    && !Rect::new(24.0, 620.0, 860.0, 44.0).contains(point)
                {
                    self.chat_focused = false;
                }
            }
            if self.chat_focused {
                if is_key_pressed(KeyCode::Backspace) {
                    self.chat_input.pop();
                }
                while let Some(character) = get_char_pressed() {
                    if !character.is_control() && self.chat_input.chars().count() < 240 {
                        self.chat_input.push(character);
                    }
                }
                if is_key_pressed(KeyCode::Enter) {
                    let message = self.chat_input.trim().to_string();
                    if !message.is_empty() {
                        if let Some(bridge) = self.bridge.as_mut() {
                            match bridge.send(json!({ "cmd": "chat", "message": message })) {
                                Ok(()) => self.chat_input.clear(),
                                Err(error) => self.error = error,
                            }
                        } else {
                            self.error = "El chat no est├í conectado al puente online.".into();
                        }
                    }
                    self.chat_focused = false;
                }
                return OnlineAction::None;
            }
        }
        if input.back_pressed {
            self.leave_room();
            return OnlineAction::None;
        }
        let clicked = self.handle_lobby_mouse();
        if self.screen != OnlineScreen::Lobby {
            return OnlineAction::None;
        }
        if input.ui_up_pressed {
            self.selected = (self.selected + ITEMS.len() - 1) % ITEMS.len();
        } else if input.ui_down_pressed {
            self.selected = (self.selected + 1) % ITEMS.len();
        }
        if self.is_host
            && is_key_pressed(KeyCode::C)
            && is_key_down(KeyCode::LeftControl)
            && !self.invite_code.is_empty()
        {
            match copy_text_to_clipboard(&self.invite_code) {
                Ok(()) => self.status = "Invitaci├│n copiada al portapapeles.".into(),
                Err(error) => self.error = error,
            }
        }
        if !(input.accept_pressed || input.menu_action_a_pressed || input.space_pressed || clicked)
        {
            return OnlineAction::None;
        }
        match self.selected {
            0 => {
                if !self.skin_sync_ready() {
                    self.error =
                        "Esperando a que se sincronicen las skins de ambos jugadores.".into();
                } else if !self.song_selected
                    || self.mod_waiting_guest_install
                    || self.mod_transfer_pending
                {
                    self.error = "Espera a que la canci├│n y su mod est├®n instalados.".into();
                } else {
                    let ready = !self.local_player_ready();
                    if let Some(bridge) = self.bridge.as_mut() {
                        let _ = bridge.send(json!({ "cmd": "ready", "ready": ready }));
                    }
                }
            }
            1 => {
                let can_choose = self.is_host
                    || self
                        .room_settings
                        .get("allPlayersChoose")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                if !can_choose {
                    self.error =
                        "El host no ha permitido que los invitados elijan canciones.".into();
                } else if !self.skin_sync_ready() {
                    self.error = "Espera a que se sincronicen las skins de ambos jugadores.".into();
                } else if self.is_host
                    && (self.pending_mod_song.is_some()
                        || self.mod_waiting_guest_install
                        || self.mod_transfer_pending)
                {
                    self.error = "Espera a que termine la transmisi├│n del mod.".into();
                } else if self.mod_transfer_pending || self.mod_waiting_guest_install {
                    self.error = "Espera a que termine la transferencia del mod.".into();
                } else {
                    return OnlineAction::OpenSongPicker;
                }
            }
            2 => {
                let can_start = self.is_host
                    || self
                        .room_settings
                        .get("anarchyMode")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                if can_start {
                    if !self.skin_sync_ready() {
                        self.error =
                            "Espera a que se sincronicen las skins de ambos jugadores.".into();
                    } else if self.mod_waiting_guest_install || self.mod_transfer_pending {
                        self.error = "Espera a que el invitado termine de instalar el mod.".into();
                    } else if !self.song_selected {
                        self.error = "Primero selecciona una canci├│n.".into();
                    } else if self.players.len() < 2 {
                        self.error = "Hace falta otro jugador en la sala.".into();
                    } else if self.players.iter().any(|player| !player.ready) {
                        self.error = "Todos deben marcar Ready.".into();
                    } else if let Some(bridge) = self.bridge.as_mut() {
                        let _ = bridge.send(json!({ "cmd": "start" }));
                    }
                } else {
                    self.error = "Solo el host puede iniciar la partida.".into();
                }
            }
            3 => {
                self.chat_focused = true;
            }
            4 => {
                if self
                    .room_settings
                    .get("disableSkins")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    self.error = "El host ha desactivado las skins de la sala.".into();
                } else if self.mod_transfer_pending
                    || self.mod_waiting_guest_install
                    || self.pending_mod_song.is_some()
                    || self.skin_transfer_pending
                    || (self.local_skin_transfer_started && !self.local_skin_transfer_done)
                {
                    self.error =
                        "Espera a que termine la sincronizaci├│n de mods antes de cambiar la skin."
                            .into();
                } else {
                    return OnlineAction::OpenCharacterSelect;
                }
            }
            _ => self.leave_room(),
        }
        OnlineAction::None
    }
    fn update_room_setting_checkboxes(&mut self, elapsed: f32) {
        let checked = [
            self.room_settings
                .get("anarchyMode")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            self.room_settings
                .get("allPlayersChoose")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            false,
            self.room_settings
                .get("hideGF")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            self.room_settings
                .get("disableSkins")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        ];
        if let Some(atlas) = self.checkbox_atlas.as_ref() {
            for (index, value) in [0usize, 1, 3, 4]
                .into_iter()
                .zip([checked[0], checked[1], checked[3], checked[4]])
            {
                if let Some(checkbox) = self
                    .room_setting_checkboxes
                    .get_mut(index)
                    .and_then(Option::as_mut)
                {
                    checkbox.set_value(value);
                    checkbox.update(elapsed, atlas);
                }
            }
        }
    }

    fn update_game_modifier_checkboxes(&mut self, elapsed: f32) {
        let settings = self.room_settings.get("gameModifiers");
        let checked = [
            settings
                .and_then(|value| value.get("instakill"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            settings
                .and_then(|value| value.get("practice"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            settings
                .and_then(|value| value.get("botplay"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
        ];
        if let Some(atlas) = self.checkbox_atlas.as_ref() {
            for (index, value) in (5usize..8).zip(checked) {
                if let Some(checkbox) = self
                    .game_modifier_checkboxes
                    .get_mut(index)
                    .and_then(Option::as_mut)
                {
                    checkbox.set_value(value);
                    checkbox.update(elapsed, atlas);
                }
            }
        }
    }

    fn send_room_settings(&mut self) {
        if let Some(bridge) = self.bridge.as_mut() {
            if let Err(error) = bridge.send(json!({
                "cmd": "roomsettings",
                "settings": self.room_settings
            })) {
                self.error = error;
            }
        }
    }
    fn update_room_settings(
        &mut self,
        input: ControlInputFrame,
        _prefs: &mut ClientPrefsData,
    ) -> OnlineAction {
        const ITEMS: [&str; 10] = [
            "ANARCHY MODE",
            "LET PLAYERS CHOOSE",
            "ONE LANE",
            "HIDE GIRLFRIEND",
            "DISABLE SKINS",
            "WIN CONDITION",
            "GAME MODIFIERS",
            "SELECT STAGE",
            "SELECT SKIN",
            "ONLINE OPTIONS",
        ];
        if input.back_pressed {
            self.screen = OnlineScreen::Lobby;
            self.selected = 0;
            return OnlineAction::None;
        }
        if input.ui_up_pressed {
            self.selected = (self.selected + ITEMS.len() - 1) % ITEMS.len();
        } else if input.ui_down_pressed {
            self.selected = (self.selected + 1) % ITEMS.len();
        }
        let mut clicked = false;
        if let Some(point) = online_mouse_canvas() {
            let relative = ((point.y - 360.0) / 156.0).round() as isize;
            let candidate = (self.settings_scroll + relative as f32).round() as isize;
            if point.x >= 78.0
                && point.x <= 1202.0
                && (150.0..=570.0).contains(&point.y)
                && (0..ITEMS.len() as isize).contains(&candidate)
            {
                self.selected = candidate as usize;
                clicked = is_mouse_button_pressed(MouseButton::Left);
            }
        }
        if !(input.accept_pressed || input.menu_action_a_pressed || input.space_pressed || clicked)
        {
            return OnlineAction::None;
        }
        if !self.is_host && self.selected <= 5 {
            self.error = "Solo el host puede cambiar los ajustes de la sala.".into();
            return OnlineAction::None;
        }
        match self.selected {
            0 => {
                let value = !self
                    .room_settings
                    .get("anarchyMode")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.room_settings["anarchyMode"] = json!(value);
                self.send_room_settings();
            }
            1 => {
                let value = !self
                    .room_settings
                    .get("allPlayersChoose")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.room_settings["allPlayersChoose"] = json!(value);
                self.send_room_settings();
            }
            2 => {
                let current = self
                    .room_settings
                    .get("oneLaneMode")
                    .and_then(Value::as_str)
                    .unwrap_or("off");
                let choices = ["off", "bf", "dad"];
                let index = choices
                    .iter()
                    .position(|value| value.eq_ignore_ascii_case(current))
                    .unwrap_or(0);
                let direction = if input.ui_left_pressed {
                    choices.len() - 1
                } else {
                    1
                };
                let next = choices[(index + direction) % choices.len()];
                self.room_settings["oneLaneMode"] = json!(next);
                self.send_room_settings();
            }
            3 => {
                let value = !self
                    .room_settings
                    .get("hideGF")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.room_settings["hideGF"] = json!(value);
                self.send_room_settings();
            }
            4 => {
                let value = !self
                    .room_settings
                    .get("disableSkins")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.room_settings["disableSkins"] = json!(value);
                self.send_room_settings();
            }
            5 => {
                let current = self
                    .room_settings
                    .get("winCondition")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                self.room_settings["winCondition"] = json!((current + 1) % 5);
                self.send_room_settings();
            }
            6 => {
                self.selected = 0;
                self.screen = OnlineScreen::GameModifiers;
                self.error.clear();
            }
            7 => {
                self.stage_options = crate::backend::mod_support::available_stages();
                let current = self
                    .room_settings
                    .get("selectedStage")
                    .and_then(Value::as_str)
                    .unwrap_or("stage");
                self.selected = self
                    .stage_options
                    .iter()
                    .position(|stage| stage.name.eq_ignore_ascii_case(current))
                    .unwrap_or(0);
                self.screen = OnlineScreen::StageSelect;
                self.error.clear();
                if self.stage_options.is_empty() {
                    self.status =
                        "No se encontraron stages en assets/stages ni en los mods activos.".into();
                }
            }
            8 => {
                if self
                    .room_settings
                    .get("disableSkins")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    self.error = "El host ha desactivado las skins.".into();
                } else {
                    return OnlineAction::OpenCharacterSelect;
                }
            }
            _ => {
                self.options_return_screen = OnlineScreen::RoomSettings;
                self.screen = OnlineScreen::Options;
                self.selected = 0;
                self.error.clear();
            }
        }
        OnlineAction::None
    }
    fn update_game_modifiers(&mut self, input: ControlInputFrame) -> OnlineAction {
        const COUNT: usize = 8;
        if input.back_pressed {
            self.screen = OnlineScreen::RoomSettings;
            self.selected = 6;
            return OnlineAction::None;
        }
        if input.ui_up_pressed {
            self.selected = (self.selected + COUNT - 1) % COUNT;
        } else if input.ui_down_pressed {
            self.selected = (self.selected + 1) % COUNT;
        }
        let mut activate =
            input.accept_pressed || input.menu_action_a_pressed || input.space_pressed;
        let mut direction = 0.0f64;
        if input.ui_left_pressed {
            direction = -1.0;
        }
        if input.ui_right_pressed {
            direction = 1.0;
        }
        if let Some(point) = online_mouse_canvas() {
            let relative = (point.y - 360.0) / 156.0;
            let candidate = (self.settings_scroll + relative).round() as isize;
            if point.x >= 80.0
                && point.x <= 1200.0
                && (150.0..=570.0).contains(&point.y)
                && (0..COUNT as isize).contains(&candidate)
            {
                self.selected = candidate as usize;
                activate = is_mouse_button_pressed(MouseButton::Left);
            }
        }
        if !self.is_host {
            if activate || direction != 0.0 {
                self.status = "Solo el host puede modificar estos valores.".into();
            }
            return OnlineAction::None;
        }
        if !(activate || direction != 0.0) {
            return OnlineAction::None;
        }
        if !self
            .room_settings
            .get("gameModifiers")
            .is_some_and(Value::is_object)
        {
            self.room_settings["gameModifiers"] = json!({});
        }
        let modifiers = &mut self.room_settings["gameModifiers"];
        match self.selected {
            0 if activate || direction != 0.0 => {
                let current = modifiers
                    .get("scrollType")
                    .and_then(Value::as_str)
                    .unwrap_or("multiplicative");
                modifiers["scrollType"] = json!(if current == "constant" {
                    "multiplicative"
                } else {
                    "constant"
                });
            }
            1 => {
                let current = modifiers
                    .get("scrollSpeed")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0);
                modifiers["scrollSpeed"] = json!(
                    (current
                        + if direction == 0.0 {
                            0.05
                        } else {
                            direction * 0.05
                        })
                    .clamp(0.35, 6.0)
                );
            }
            2 => {
                let current = modifiers
                    .get("songSpeed")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0);
                modifiers["songSpeed"] = json!(
                    (current
                        + if direction == 0.0 {
                            0.05
                        } else {
                            direction * 0.05
                        })
                    .clamp(0.5, 3.0)
                );
            }
            3 => {
                let current = modifiers
                    .get("healthGain")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0);
                modifiers["healthGain"] = json!(
                    (current
                        + if direction == 0.0 {
                            0.1
                        } else {
                            direction * 0.1
                        })
                    .clamp(0.0, 5.0)
                );
            }
            4 => {
                let current = modifiers
                    .get("healthLoss")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0);
                modifiers["healthLoss"] = json!(
                    (current
                        + if direction == 0.0 {
                            0.1
                        } else {
                            direction * 0.1
                        })
                    .clamp(0.5, 5.0)
                );
            }
            5 | 6 | 7 if activate => {
                let key = ["instakill", "practice", "botplay"][self.selected - 5];
                let current = modifiers.get(key).and_then(Value::as_bool).unwrap_or(false);
                modifiers[key] = json!(!current);
            }
            _ => return OnlineAction::None,
        }
        self.send_room_settings();
        OnlineAction::None
    }
    fn update_stage_select(&mut self, input: ControlInputFrame) -> OnlineAction {
        if input.back_pressed {
            self.screen = OnlineScreen::RoomSettings;
            self.selected = 7;
            return OnlineAction::None;
        }
        if input.ui_up_pressed && !self.stage_options.is_empty() {
            self.selected =
                (self.selected + self.stage_options.len() - 1) % self.stage_options.len();
        } else if input.ui_down_pressed && !self.stage_options.is_empty() {
            self.selected = (self.selected + 1) % self.stage_options.len();
        }
        let mut activate =
            input.accept_pressed || input.menu_action_a_pressed || input.space_pressed;
        if let Some(point) = online_mouse_canvas() {
            if point.x >= 82.0
                && point.x <= 1198.0
                && point.y >= 164.0
                && point.y < 164.0 + self.stage_options.len() as f32 * 38.0
            {
                self.selected = ((point.y - 164.0) / 38.0) as usize;
                activate = is_mouse_button_pressed(MouseButton::Left);
            }
        }
        if !activate {
            return OnlineAction::None;
        }
        if !self.is_host {
            self.status = "Solo el host puede seleccionar el stage de la sala.".into();
            return OnlineAction::None;
        }
        let Some(stage) = self.stage_options.get(self.selected).cloned() else {
            self.error = "No hay stages disponibles.".into();
            return OnlineAction::None;
        };
        if self.players.len() < 2 {
            self.error = "Conecta al otro jugador antes de sincronizar un stage.".into();
            return OnlineAction::None;
        }
        if let Some(folder) = stage.owner_folder.as_deref() {
            self.pending_stage_name = Some(stage.name.clone());
            self.status = format!("Sincronizando stage {} y sus recursos...", stage.name);
            if let Some(bridge) = self.bridge.as_mut() {
                if let Err(error) = bridge.send(json!({
                    "cmd": "preparestage",
                    "folder": folder,
                    "stage": stage.name,
                    "displayName": format!("Stage: {}", stage.name)
                })) {
                    self.pending_stage_name = None;
                    self.error = error;
                }
            }
        } else {
            self.room_settings["selectedStage"] = json!(stage.name);
            self.room_settings["stageMod"] = json!("");
            self.send_room_settings();
            self.screen = OnlineScreen::RoomSettings;
            self.selected = 7;
            self.status = format!("Stage seleccionado: {}", stage.name);
        }
        OnlineAction::None
    }
    fn update_gamebanana(&mut self, input: ControlInputFrame) -> OnlineAction {
        if self.gamebanana_search_focused {
            if let Some(point) = online_mouse_canvas() {
                if is_mouse_button_pressed(MouseButton::Left)
                    && !Rect::new(160.0, 155.0, 1040.0, 58.0).contains(point)
                {
                    self.gamebanana_search_focused = false;
                }
            }
            if self.gamebanana_search_focused {
                if is_key_pressed(KeyCode::Backspace) {
                    self.gamebanana_query.pop();
                }
                while let Some(character) = get_char_pressed() {
                    if !character.is_control() && self.gamebanana_query.chars().count() < 100 {
                        self.gamebanana_query.push(character);
                    }
                }
                if is_key_pressed(KeyCode::Enter) {
                    self.gamebanana_search_focused = false;
                    self.selected = 0;
                    self.gamebanana_page = 1;
                    self.request_gamebanana_search();
                }
                return OnlineAction::None;
            }
        }
        if input.back_pressed {
            self.screen = OnlineScreen::Home;
            self.selected = 3;
            self.gamebanana_loading = false;
            return OnlineAction::None;
        }
        if input.ui_left_pressed || is_key_pressed(KeyCode::Q) {
            self.gamebanana_page = self.gamebanana_page.saturating_sub(1).max(1);
            self.request_gamebanana_search();
            return OnlineAction::None;
        }
        if input.ui_right_pressed || is_key_pressed(KeyCode::E) {
            self.gamebanana_page = self.gamebanana_page.saturating_add(1).min(999);
            self.request_gamebanana_search();
            return OnlineAction::None;
        }
        if input.ui_up_pressed {
            self.selected = self.selected.saturating_sub(1);
        } else if input.ui_down_pressed && !self.gamebanana_results.is_empty() {
            self.selected = (self.selected + 1).min(self.gamebanana_results.len() - 1);
        }
        if let Some(point) = online_mouse_canvas() {
            if Rect::new(160.0, 155.0, 900.0, 58.0).contains(point)
                && is_mouse_button_pressed(MouseButton::Left)
            {
                self.gamebanana_search_focused = true;
                self.status = "Escribe la b├║squeda y pulsa ENTER.".into();
                return OnlineAction::None;
            }
            if Rect::new(1050.0, 155.0, 150.0, 58.0).contains(point)
                && is_mouse_button_pressed(MouseButton::Left)
            {
                self.request_gamebanana_search();
                return OnlineAction::None;
            }
            for index in 0..self.gamebanana_results.len() {
                let y = 244.0 + index as f32 * 30.0;
                if Rect::new(100.0, y - 23.0, 1080.0, 29.0).contains(point) {
                    self.selected = index;
                    if is_mouse_button_pressed(MouseButton::Left) {
                        return self.download_selected_gamebanana();
                    }
                }
            }
        }
        if input.accept_pressed || input.menu_action_a_pressed || input.space_pressed {
            return self.download_selected_gamebanana();
        } else if is_key_pressed(KeyCode::S) {
            self.gamebanana_search_focused = true;
        }
        OnlineAction::None
    }
    fn request_gamebanana_search(&mut self) {
        if self.gamebanana_loading {
            return;
        }
        self.gamebanana_loading = true;
        self.gamebanana_results.clear();
        if let Some(bridge) = self.bridge.as_mut() {
            if let Err(error) = bridge.send(json!({
                "cmd": "gamebananasearch",
                "query": self.gamebanana_query,
                "page": self.gamebanana_page
            })) {
                self.gamebanana_loading = false;
                self.error = error;
            }
        } else {
            self.gamebanana_loading = false;
            self.error = "El puente online no est├í conectado.".into();
        }
    }
    fn download_selected_gamebanana(&mut self) -> OnlineAction {
        let Some(item) = self.gamebanana_results.get(self.selected) else {
            self.selected = usize::MAX;
            self.status = "Pulsa S o haz clic en el buscador para escribir.".into();
            return OnlineAction::None;
        };
        let id = item.get("id").and_then(Value::as_str).unwrap_or("");
        if let Some(bridge) = self.bridge.as_mut() {
            match bridge.send(json!({ "cmd": "gamebananadownload", "id": id })) {
                Ok(()) => {
                    self.status = format!(
                        "Descargando {} desde GameBanana...",
                        item.get("name").and_then(Value::as_str).unwrap_or("mod")
                    )
                }
                Err(error) => self.error = error,
            }
        }
        OnlineAction::None
    }
    fn update_options(
        &mut self,
        input: ControlInputFrame,
        prefs: &mut ClientPrefsData,
    ) -> OnlineAction {
        const COUNT: usize = 9;
        if input.back_pressed && !self.editing_option {
            self.save_options(prefs);
            self.screen = self.options_return_screen;
            self.selected = if self.screen == OnlineScreen::RoomSettings {
                9
            } else {
                2
            };
            return OnlineAction::None;
        }
        if input.ui_up_pressed && !self.editing_option {
            self.selected = (self.selected + COUNT - 1) % COUNT;
        } else if input.ui_down_pressed && !self.editing_option {
            self.selected = (self.selected + 1) % COUNT;
        }

        let mut clicked = false;
        if !self.editing_option {
            if let Some(point) = online_mouse_canvas() {
                let relative = ((point.y - 360.0) / 156.0).round() as isize;
                let candidate = (self.settings_scroll + relative as f32).round() as isize;
                if point.x >= 78.0
                    && point.x <= 1202.0
                    && (150.0..=570.0).contains(&point.y)
                    && (0..COUNT as isize).contains(&candidate)
                {
                    self.selected = candidate as usize;
                    clicked = is_mouse_button_pressed(MouseButton::Left);
                }
            }
        }

        if self.editing_option {
            if is_key_pressed(KeyCode::Backspace) {
                match self.selected {
                    1 => {
                        self.custom_url.pop();
                    }
                    2 => {
                        self.tunnel_name.pop();
                    }
                    3 => {
                        self.cloudflared_path.pop();
                    }
                    4 => {
                        self.cloudflared_config.pop();
                    }
                    5 => {
                        self.nickname.pop();
                    }
                    _ => {}
                }
            }
            let target = match self.selected {
                1 => Some(&mut self.custom_url),
                2 => Some(&mut self.tunnel_name),
                3 => Some(&mut self.cloudflared_path),
                4 => Some(&mut self.cloudflared_config),
                5 => Some(&mut self.nickname),
                _ => None,
            };
            if let Some(target) = target {
                while let Some(character) = get_char_pressed() {
                    if !character.is_control() && target.len() < 240 {
                        target.push(character);
                    }
                }
            }
            if input.back_pressed || is_key_pressed(KeyCode::Enter) {
                self.editing_option = false;
            }
        } else if input.accept_pressed
            || input.menu_action_a_pressed
            || input.space_pressed
            || clicked
        {
            match self.selected {
                0 => self.tunnel_mode = 1 - self.tunnel_mode,
                6 => return OnlineAction::OpenCharacterSelect,
                7 => {
                    let folder = std::env::current_dir().unwrap_or_default().join("mods");
                    #[cfg(target_os = "windows")]
                    let _ = Command::new("explorer.exe").arg(folder).spawn();
                    self.status = "Abriendo la carpeta local de mods.".into();
                }
                8 => {
                    self.save_options(prefs);
                    self.screen = self.options_return_screen;
                    self.selected = if self.screen == OnlineScreen::RoomSettings {
                        9
                    } else {
                        2
                    };
                }
                _ => self.editing_option = true,
            }
        }
        OnlineAction::None
    }

    fn save_options(&self, prefs: &mut ClientPrefsData) {
        prefs.onlineNickname = self.nickname.trim().to_string();
        prefs.onlineTunnelMode = if self.tunnel_mode == 1 {
            "custom"
        } else {
            "random"
        }
        .into();
        prefs.onlineCustomUrl = self.custom_url.trim().to_string();
        prefs.onlineTunnelName = self.tunnel_name.trim().to_string();
        prefs.cloudflaredPath = self.cloudflared_path.trim().to_string();
        prefs.onlineCloudflaredConfig = self.cloudflared_config.trim().to_string();
        prefs.onlinePort = self.port;
        let _ = prefs.save();
    }

    fn begin_host(&mut self) {
        if !self.ensure_bridge() {
            return;
        }
        self.error.clear();
        self.status = "Iniciando servidor local y Cloudflared...".into();
        self.screen = OnlineScreen::Lobby;
        self.is_host = true;
        self.players = Vec::new();
        self.session_id.clear();
        self.skin_info_sent = false;
        self.local_skin_transfer_started = false;
        self.local_skin_transfer_done = self
            .local_skin
            .as_ref()
            .is_none_or(|skin| skin[3].trim().is_empty());
        self.local_skin_transfer_failed = false;
        self.remote_skin_installed = false;
        self.skin_transfer_pending = false;
        self.mod_transfer_pending = false;
        self.room_id.clear();
        self.invite_code.clear();
        let tunnel_mode = if self.tunnel_mode == 1 {
            "custom"
        } else {
            "random"
        };
        let command = json!({
            "cmd": "host",
            "name": self.nickname,
            "port": self.port,
            "tunnelMode": tunnel_mode,
            "customUrl": self.custom_url,
            "tunnelName": self.tunnel_name,
            "cloudflaredPath": self.cloudflared_path,
            "cloudflaredConfig": self.cloudflared_config
        });
        if let Some(bridge) = self.bridge.as_mut() {
            if let Err(error) = bridge.send(command) {
                self.error = error;
            }
        }
    }

    fn begin_join(&mut self) {
        if !self.ensure_bridge() {
            return;
        }
        self.error.clear();
        self.status = "Conectando con el host...".into();
        self.screen = OnlineScreen::Lobby;
        self.is_host = false;
        self.players = Vec::new();
        self.session_id.clear();
        self.skin_info_sent = false;
        self.local_skin_transfer_started = false;
        self.local_skin_transfer_done = self
            .local_skin
            .as_ref()
            .is_none_or(|skin| skin[3].trim().is_empty());
        self.local_skin_transfer_failed = false;
        self.remote_skin_installed = false;
        self.skin_transfer_pending = false;
        self.mod_transfer_pending = false;
        let command = json!({
            "cmd": "join",
            "name": self.nickname,
            "invite": self.invite_input.trim()
        });
        if let Some(bridge) = self.bridge.as_mut() {
            if let Err(error) = bridge.send(command) {
                self.error = error;
            }
        }
    }

    fn ensure_bridge(&mut self) -> bool {
        if self.bridge.is_some() {
            return true;
        }
        match OnlineBridge::spawn() {
            Ok(bridge) => {
                self.bridge = Some(bridge);
                true
            }
            Err(error) => {
                self.error = error;
                false
            }
        }
    }

    fn enqueue_offer(&mut self, event: &Value, kind: &str) {
        if self.is_host {
            return;
        }
        let transfer_id = event
            .get("transferId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if transfer_id.is_empty() {
            return;
        }
        let duplicate = self
            .pending_offers
            .iter()
            .any(|offer| offer.transfer_id == transfer_id)
            || self
                .active_offer
                .as_ref()
                .is_some_and(|offer| offer.transfer_id == transfer_id);
        if duplicate {
            return;
        }
        let folder = event
            .get("folder")
            .and_then(Value::as_str)
            .unwrap_or("mod")
            .to_string();
        let size = event.get("size").and_then(Value::as_u64).unwrap_or(0);
        let stage = event
            .get("stage")
            .and_then(Value::as_str)
            .map(str::to_string);
        self.pending_offers.push_back(PendingOnlineOffer {
            kind: kind.to_string(),
            transfer_id,
            folder: folder.clone(),
            size,
            stage,
        });
        self.status = format!("El host quiere instalar {folder}. Confirma la descarga.");
    }

    fn poll_offer_dialog(&mut self) {
        let dialog_result = self
            .offer_dialog
            .as_ref()
            .map(|receiver| receiver.try_recv());
        if let Some(result) = dialog_result {
            match result {
                Ok(accepted) => {
                    self.offer_dialog = None;
                    if let Some(offer) = self.active_offer.take() {
                        let command = json!({
                            "cmd": "respondOffer",
                            "transferId": offer.transfer_id,
                            "accept": accepted,
                        });
                        if let Some(bridge) = self.bridge.as_mut()
                            && let Err(error) = bridge.send(command)
                        {
                            self.error = error;
                        }
                        self.status = if accepted {
                            format!("Instalando {}...", offer.folder)
                        } else {
                            format!("Instalación de {} rechazada.", offer.folder)
                        };
                    }
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.offer_dialog = None;
                    self.active_offer = None;
                }
            }
        }

        if self.offer_dialog.is_none()
            && self.active_offer.is_none()
            && let Some(offer) = self.pending_offers.pop_front()
        {
            let description = offer_description(&offer);
            let (sender, receiver) = mpsc::channel();
            self.active_offer = Some(offer);
            self.offer_dialog = Some(receiver);
            let spawn_result = thread::Builder::new()
                .name("fnf-online-offer-consent".into())
                .spawn(move || {
                    let _ = sender.send(prompt_offer_dialog(&description));
                });
            if let Err(error) = spawn_result {
                self.offer_dialog = None;
                self.active_offer = None;
                self.error = format!("No se pudo abrir el aviso de instalación: {error}");
            }
        }
    }

    fn poll_bridge_events(&mut self) {
        let events = self
            .bridge
            .as_mut()
            .map(OnlineBridge::poll)
            .unwrap_or_default();
        for event in events {
            let event_type = event.get("type").and_then(Value::as_str).unwrap_or("");
            match event_type {
                "ready" => self.status = "Puente online listo.".into(),
                "modOffer" => self.enqueue_offer(&event, "mod"),
                "stageOffer" => self.enqueue_offer(&event, "stage"),
                "skinModOffer" => self.enqueue_offer(&event, "skin"),
                "bridgeDiagnostic" => {
                    if let Some(message) = event.get("message").and_then(Value::as_str) {
                        self.status = format!("Node: {message}");
                    }
                }
                "portFallback" => {
                    let requested = event
                        .get("requestedPort")
                        .and_then(Value::as_u64)
                        .unwrap_or(ONLINE_PORT as u64);
                    let selected = event.get("port").and_then(Value::as_u64).unwrap_or(0);
                    self.status = format!(
                        "Puerto {} ocupado; usando el puerto {}.",
                        requested, selected
                    );
                }
                "serverReady" => self.status = "Servidor local iniciado.".into(),
                "connecting" => self.status = "Conectando con el host...".into(),
                "tunnelUrl" => {
                    self.tunnel_address = event
                        .get("address")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if !self.room_id.is_empty() && !self.tunnel_address.is_empty() {
                        self.invite_code =
                            format!("{};{}", self.room_id, ws_url(&self.tunnel_address));
                    }
                    self.status = "Túnel Cloudflare conectado.".into();
                }
                "hostReady" => {
                    self.is_host = true;
                    self.room_id = event
                        .get("roomId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    self.session_id = event
                        .get("sessionId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    self.tunnel_address = event
                        .get("address")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    self.invite_code = event
                        .get("invite")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    self.status = if self.invite_code.is_empty() {
                        "Sala creada. El túnel todavía no tiene dirección pública.".into()
                    } else {
                        "Sala lista. Comparte el código de invitación.".into()
                    };
                }
                "joined" => {
                    self.is_host = false;
                    self.room_id = event
                        .get("roomId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    self.session_id = event
                        .get("sessionId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let address = event.get("address").and_then(Value::as_str).unwrap_or("");
                    self.tunnel_address = address.to_string();
                    if !self.room_id.is_empty() && !address.is_empty() {
                        self.invite_code = format!("{};{}", self.room_id, ws_url(address));
                    }
                    self.status = "Conectado al host.".into();
                }
                "welcome" => {
                    self.session_id = event
                        .get("sessionId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    self.is_host = event
                        .get("isHost")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                }
                "modTransferStarted" => {
                    if self.is_host {
                        if let Some(song) = self.pending_mod_song.take() {
                            self.mod_waiting_guest_install = true;
                            match self.set_selected_song(song) {
                                Ok(()) => self.status = "Song selected. Playing its instrumental while the mod is transmitted...".into(),
                                Err(error) => { self.mod_waiting_guest_install = false; self.error = error; }
                            }
                        }
                    }
                }
                "modPacked" => {
                    self.status = format!(
                        "Mod {} empaquetado; enviando enlace...",
                        event.get("folder").and_then(Value::as_str).unwrap_or("mod")
                    );
                }
                "skinModTransferStarted" => {
                    self.status = format!(
                        "Preparando skin mod {}...",
                        event.get("folder").and_then(Value::as_str).unwrap_or("mod")
                    );
                }
                "skinModProgress" => {
                    let stage = event
                        .get("stage")
                        .and_then(Value::as_str)
                        .unwrap_or("TRANSFER");
                    let folder = event
                        .get("folder")
                        .and_then(Value::as_str)
                        .unwrap_or("skin");
                    let progress = event.get("progress").and_then(Value::as_u64).unwrap_or(0);
                    self.status = format!("SKIN {stage} {folder}: {progress}/100");
                }
                "skinModInstalled" => {
                    let folder = event.get("folder").and_then(Value::as_str).unwrap_or("");
                    let recipient = event.get("sessionId").and_then(Value::as_str).unwrap_or("");
                    let sender = event
                        .get("senderSessionId")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if recipient == self.session_id {
                        self.remote_skin_installed = true;
                        crate::backend::mod_support::reload_manager();
                    }
                    if sender == self.session_id {
                        self.local_skin_transfer_done = true;
                        self.local_skin_transfer_started = false;
                    }
                    self.skin_transfer_pending = false;
                    self.status = format!("Skin mod {folder} sincronizado.");
                }
                "skinModTransferError" => {
                    self.local_skin_transfer_failed = true;
                    self.local_skin_transfer_started = false;
                    self.error = event
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("Falló la sincronización de la skin.")
                        .to_string();
                }
                "modProgress" => {
                    let stage = event
                        .get("stage")
                        .and_then(Value::as_str)
                        .unwrap_or("TRANSFER");
                    let folder = event.get("folder").and_then(Value::as_str).unwrap_or("mod");
                    let progress = event.get("progress").and_then(Value::as_u64).unwrap_or(0);
                    self.status = format!("{stage} {folder}: {progress}/100");
                    if event.get("player").and_then(Value::as_str).is_some()
                        && matches!(progress, 25 | 50 | 75 | 90 | 100)
                    {
                        let player = event
                            .get("player")
                            .and_then(Value::as_str)
                            .unwrap_or("Player");
                        self.chat_lines
                            .push(format!("[{stage}] {player}: {progress}%"));
                        if self.chat_lines.len() > 6 {
                            self.chat_lines.remove(0);
                        }
                    }
                }
                "stageTransferStarted" => {
                    let stage = event
                        .get("stage")
                        .and_then(Value::as_str)
                        .unwrap_or("stage");
                    self.stage_transfer_pending = true;
                    self.status = format!("Preparando la transferencia de {stage}...");
                }
                "stageTransferProgress" => {
                    let phase = event
                        .get("stage")
                        .and_then(Value::as_str)
                        .unwrap_or("TRANSFER");
                    let stage = self.pending_stage_name.as_deref().unwrap_or("stage");
                    let progress = event.get("progress").and_then(Value::as_u64).unwrap_or(0);
                    self.stage_transfer_pending = true;
                    self.status = format!("STAGE {stage} - {phase}: {progress}/100");
                    if event.get("player").and_then(Value::as_str).is_some()
                        && matches!(progress, 25 | 50 | 75 | 90 | 100)
                    {
                        let player = event
                            .get("player")
                            .and_then(Value::as_str)
                            .unwrap_or("Player");
                        self.chat_lines
                            .push(format!("[STAGE {phase}] {player}: {progress}%"));
                        if self.chat_lines.len() > 6 {
                            self.chat_lines.remove(0);
                        }
                    }
                }
                "stageModPacked" => {
                    let stage = self.pending_stage_name.as_deref().unwrap_or("stage");
                    self.status = format!("Stage {stage} empaquetado; esperando al invitado...");
                }
                "stageInstalled" => {
                    let stage = event
                        .get("stage")
                        .and_then(Value::as_str)
                        .unwrap_or("stage");
                    let folder = event.get("folder").and_then(Value::as_str).unwrap_or("");
                    crate::backend::mod_support::reload_manager();
                    self.room_settings["selectedStage"] = json!(stage);
                    self.room_settings["stageMod"] = json!(folder);
                    self.stage_transfer_pending = false;
                    self.pending_stage_name = None;
                    self.status = format!("Stage {stage} instalado y sincronizado.");
                }
                "stageTransferError" => {
                    self.stage_transfer_pending = false;
                    self.pending_stage_name = None;
                    self.error = event
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("Fall├│ la sincronizaci├│n del stage.")
                        .to_string();
                }
                "modInstalled" => {
                    let folder = event.get("folder").and_then(Value::as_str).unwrap_or("");
                    let remote_session =
                        event.get("sessionId").and_then(Value::as_str).unwrap_or("");
                    if !self.is_host && remote_session == self.session_id {
                        crate::backend::mod_support::reload_manager();
                        self.status = format!("{} installed successfully.", folder);
                    }
                    if self.is_host
                        && remote_session != self.session_id
                        && folder == self.pending_mod_folder
                    {
                        self.mod_waiting_guest_install = false;
                        self.pending_mod_folder.clear();
                        self.status = "El invitado instaló el mod. Ya puede marcar READY.".into();
                    }
                }
                "modTransferError" => {
                    self.error = event
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("Falló la transferencia del mod.")
                        .to_string();
                    self.pending_mod_song = None;
                    self.pending_mod_folder.clear();
                    self.mod_waiting_guest_install = false;
                    self.song_selected = false;
                    self.song_name.clear();
                    self.song_key.clear();
                    self.song_mod_dir.clear();
                }
                "snapshot" => {
                    if let Some(players) = event.get("players").and_then(Value::as_array) {
                        self.players = players
                            .iter()
                            .filter_map(OnlinePlayer::from_value)
                            .collect();
                    }
                    self.skin_transfer_pending = event
                        .get("skinTransferPending")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    self.mod_transfer_pending = event
                        .get("modTransferPending")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    self.stage_transfer_pending = event
                        .get("stageTransferPending")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if self.stage_transfer_pending {
                        self.status = "Sincronizando los recursos del stage...".into();
                    }
                    if let Some(song) = event.get("song") {
                        self.song_selected = song.is_object();
                        self.song_key = song
                            .get("songKey")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        self.song_mod_dir = song
                            .get("mod")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        self.song_name = song
                            .get("song")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                    }
                    if let Some(room_id) = event.get("roomId").and_then(Value::as_str) {
                        self.room_id = room_id.to_string();
                    }
                    if let Some(settings) = event.get("roomSettings") {
                        self.room_settings = settings.clone();
                    }
                }
                "engineEvent" => {
                    if let Some(packet) = event.get("packet") {
                        self.incoming_game_events.push(json!({
                            "side": event.get("side").cloned().unwrap_or(Value::Null),
                            "sessionId": event.get("sessionId").cloned().unwrap_or(Value::Null),
                            "packet": packet.clone()
                        }));
                        if self.incoming_game_events.len() > 256 {
                            self.incoming_game_events.remove(0);
                        }
                    }
                }
                "chat" => {
                    let name = event
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("Player");
                    let message = event.get("message").and_then(Value::as_str).unwrap_or("");
                    self.chat_lines.push(format!("{name}: {message}"));
                    if self.chat_lines.len() > 6 {
                        self.chat_lines.remove(0);
                    }
                }
                "gamebananaSearchResults" => {
                    self.gamebanana_results = event
                        .get("results")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    self.gamebanana_page =
                        event.get("page").and_then(Value::as_u64).unwrap_or(1) as u32;
                    self.gamebanana_loading = false;
                    self.selected = 0;
                    if self.gamebanana_results.is_empty() {
                        self.status = "No se encontraron mods en GameBanana.".into();
                    } else {
                        self.status = format!(
                            "GameBanana: {} mods encontrados.",
                            self.gamebanana_results.len()
                        );
                    }
                }
                "gamebananaDownloadProgress" => {
                    let stage = event
                        .get("stage")
                        .and_then(Value::as_str)
                        .unwrap_or("DOWNLOADING");
                    let progress = event.get("progress").and_then(Value::as_u64).unwrap_or(0);
                    let name = event
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("GameBanana");
                    self.status = format!("{stage}: {name} ({progress}%)");
                }
                "gamebananaDownloadComplete" => {
                    let folder = event.get("folder").and_then(Value::as_str).unwrap_or("");
                    self.status = format!("Mod instalado: {folder}");
                    crate::backend::mod_support::reload_manager();
                }
                "gamebananaDownloadError" => {
                    self.error = event
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("GameBanana download failed.")
                        .to_string();
                }
                "roomError" | "error" => {
                    self.error = event
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("Error de conexión.")
                        .to_string();
                }
                "log" => {
                    self.status = event
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                }
                "disconnected" | "stopped" => {
                    self.status = "Desconectado.".into();
                    self.room_id.clear();
                    self.players.clear();
                    self.session_id.clear();
                    self.skin_info_sent = false;
                    self.local_skin_transfer_started = false;
                    self.local_skin_transfer_done = self
                        .local_skin
                        .as_ref()
                        .is_none_or(|skin| skin[3].trim().is_empty());
                    self.local_skin_transfer_failed = false;
                    self.remote_skin_installed = false;
                    self.skin_transfer_pending = false;
                    self.mod_transfer_pending = false;
                    self.invite_code.clear();
                    self.match_loaded_sent = false;
                    self.match_ready_prompt = false;
                    self.match_local_ready = false;
                    self.match_countdown_started = false;
                    self.pending_mod_song = None;
                    self.pending_mod_folder.clear();
                    self.mod_waiting_guest_install = false;
                    self.pending_offers.clear();
                    self.active_offer = None;
                    self.offer_dialog = None;
                    self.stop_lobby_music();
                    if self.screen == OnlineScreen::Lobby {
                        self.screen = OnlineScreen::Home;
                    }
                }
                "readyPrompt" => {
                    self.match_ready_prompt = true;
                    self.match_local_ready = false;
                    self.status = "Ambos jugadores cargaron la canción. Confirmen READY.".into();
                }
                "beginCountdown" => {
                    self.match_ready_prompt = false;
                    self.match_countdown_started = true;
                    self.status = "¡READY! Iniciando countdown...".into();
                }
                "ended" => {
                    self.status = "Partida terminada. De vuelta en la sala.".into();
                    self.screen = OnlineScreen::Lobby;
                    self.selected = 0;
                    self.match_loaded_sent = false;
                    self.match_ready_prompt = false;
                    self.match_local_ready = false;
                    self.match_countdown_started = false;
                }
                "playerLeft" => {
                    self.status = "Un jugador salió de la sala.".into();
                    if self.pending_mod_song.is_some() || self.mod_waiting_guest_install {
                        self.pending_mod_song = None;
                        self.pending_mod_folder.clear();
                        self.mod_waiting_guest_install = false;
                        self.song_selected = false;
                        self.song_name.clear();
                        self.song_key.clear();
                        self.song_mod_dir.clear();
                        self.stop_lobby_music();
                        self.error =
                            "El invitado se desconectó durante la transmisión del mod.".into();
                    }
                }
                "startSong" => {
                    if let Some(song) = event.get("song") {
                        let data = OnlineSong {
                            song: song
                                .get("song")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            chart: song
                                .get("chart")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            difficulty: song
                                .get("difficulty")
                                .and_then(Value::as_str)
                                .unwrap_or("Normal")
                                .to_string(),
                            stage: song
                                .get("stage")
                                .and_then(Value::as_str)
                                .unwrap_or("stage")
                                .to_string(),
                            song_key: song
                                .get("songKey")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            host_skin: self
                                .players
                                .iter()
                                .find(|player| player.host)
                                .and_then(|player| player.skin.clone()),
                            guest_skin: self
                                .players
                                .iter()
                                .find(|player| !player.host)
                                .and_then(|player| player.skin.clone()),
                            host_skin_as_player: self
                                .players
                                .iter()
                                .find(|player| player.host)
                                .is_some_and(|player| player.skin_as_player),
                            mod_dir: song
                                .get("mod")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                        };
                        if !data.chart.is_empty() {
                            self.pending_action = Some(OnlineAction::StartGame(data));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn local_player_ready(&self) -> bool {
        self.players
            .iter()
            .find(|player| player.id == self.session_id)
            .is_some_and(|player| player.ready)
    }

    pub fn set_selected_song(&mut self, song: OnlineSong) -> Result<(), String> {
        if !self.is_host {
            return Err("Solo el host puede seleccionar la canción.".into());
        }
        let Some(bridge) = self.bridge.as_mut() else {
            return Err("No hay conexión online activa.".into());
        };
        bridge.send(json!({
            "cmd": "selectSong",
            "song": {
                "song": song.song,
                "chart": song.chart,
                "difficulty": song.difficulty,
                "stage": song.stage,
                "mod": song.mod_dir,
                "songKey": song.song_key
            }
        }))?;
        self.song_name = song.song;
        self.song_key = song.song_key;
        self.song_mod_dir = song.mod_dir;
        self.song_selected = true;
        self.selected = 0;
        self.screen = OnlineScreen::Lobby;
        Ok(())
    }

    pub fn begin_mod_transfer(&mut self, song: OnlineSong) -> Result<(), String> {
        if !self.is_host {
            return Err("Solo el host puede transmitir mods.".into());
        }
        if song.mod_dir.is_empty() {
            return Err("La canción no pertenece a una carpeta de mod.".into());
        }
        if self.pending_mod_song.is_some() {
            return Err("Ya hay una transmisión de mod en curso.".into());
        }
        self.stop_lobby_music();
        let Some(bridge) = self.bridge.as_mut() else {
            return Err("No hay conexión online activa.".into());
        };
        bridge.send(json!({ "cmd": "clearSong" }))?;
        self.song_selected = false;
        self.song_name.clear();
        self.song_key.clear();
        self.song_mod_dir.clear();
        self.pending_mod_folder = song.mod_dir.clone();
        self.pending_mod_song = Some(song.clone());
        self.mod_waiting_guest_install = true;
        self.status = format!("Preparando mod {}...", song.mod_dir);
        self.error.clear();
        if let Err(error) = bridge
            .send(json!({ "cmd": "prepareMod", "folder": song.mod_dir, "displayName": song.song }))
        {
            self.pending_mod_song = None;
            self.pending_mod_folder.clear();
            self.mod_waiting_guest_install = false;
            return Err(error);
        }
        Ok(())
    }

    /// Refresh the local selection after Character Select edits ClientPrefs.
    /// The next lobby update will resend setSkin and restart the mod transfer
    /// only when the selected skin points at a different mod folder.
    pub fn update_equipped_skin(&mut self, prefs: &ClientPrefsData) {
        let next_skin = prefs.currentSkin.clone();
        let next_as_player = prefs.currentSkinAsPlayer;
        if self.local_skin == next_skin && self.local_skin_as_player == next_as_player {
            return;
        }

        self.local_skin = next_skin;
        self.local_skin_as_player = next_as_player;
        self.skin_info_sent = false;
        self.local_skin_transfer_started = false;
        self.local_skin_transfer_done = self
            .local_skin
            .as_ref()
            .is_none_or(|skin| skin[3].trim().is_empty());
        self.local_skin_transfer_failed = false;
        self.skin_transfer_pending = false;
        self.error.clear();
        self.status = "Actualizando la skin de la sala...".into();
    }

    pub fn stop_lobby_music(&mut self) {
        if let Some(sound) = self.lobby_instrument.take() {
            stop_sound(&sound);
        }
        self.lobby_instrument_key.clear();
    }

    pub async fn sync_lobby_music(&mut self) {
        if self.screen != OnlineScreen::Lobby || self.song_key.is_empty() {
            self.stop_lobby_music();
            return;
        }
        let music_key = format!("{}/{}", self.song_mod_dir, self.song_key);
        if self.lobby_instrument_key == music_key {
            return;
        }
        self.stop_lobby_music();
        let folder = if self.song_mod_dir.is_empty() {
            crate::backend::mod_support::resolve_asset_path(format!(
                "assets/songs/{}/Inst.ogg",
                self.song_key
            ))
        } else {
            std::env::current_exe()
                .ok()
                .and_then(|path| {
                    path.parent().map(|root| {
                        root.join("mods")
                            .join(&self.song_mod_dir)
                            .join("songs")
                            .join(&self.song_key)
                            .join("Inst.ogg")
                    })
                })
                .unwrap_or_else(|| {
                    PathBuf::from("mods")
                        .join(&self.song_mod_dir)
                        .join("songs")
                        .join(&self.song_key)
                        .join("Inst.ogg")
                })
        };
        let candidates = [folder.clone(), folder.with_extension("mp3")];
        let Some(path) = candidates.into_iter().find(|path| path.is_file()) else {
            self.status = format!("Instrumental not found for {}.", self.song_name);
            self.lobby_instrument_key = music_key;
            return;
        };
        match std::fs::read(&path) {
            Ok(bytes) => match load_sound_from_bytes(&bytes).await {
                Ok(sound) => {
                    play_sound(
                        &sound,
                        PlaySoundParams {
                            looped: true,
                            volume: 1.0,
                        },
                    );
                    self.lobby_instrument = Some(sound);
                    self.lobby_instrument_key = music_key;
                    self.status = format!("Playing instrumental: {}", self.song_name);
                }
                Err(error) => self.error = format!("Could not load lobby instrumental: {error}"),
            },
            Err(error) => self.error = format!("Could not read lobby instrumental: {error}"),
        }
    }

    pub fn is_host(&self) -> bool {
        self.is_host
    }

    /// Returns the local chart side selected by the room's One Lane setting.
    /// OFF preserves the normal host=BF / guest=DAD split.
    pub fn one_lane_mode_enabled(&self) -> bool {
        self.room_settings
            .get("oneLaneMode")
            .and_then(Value::as_str)
            .is_some_and(|mode| !mode.eq_ignore_ascii_case("off"))
    }

    pub fn role_opponent(&self) -> bool {
        match self
            .room_settings
            .get("oneLaneMode")
            .and_then(Value::as_str)
            .unwrap_or("off")
            .to_ascii_lowercase()
            .as_str()
        {
            "bf" => false,
            "dad" => true,
            _ => !self.is_host,
        }
    }

    /// Returns the forced stage, or None to preserve the chart's own stage.
    pub fn selected_stage(&self) -> Option<&str> {
        self.room_settings
            .get("selectedStage")
            .and_then(Value::as_str)
            .filter(|stage| !stage.is_empty() && !stage.eq_ignore_ascii_case("chart"))
    }

    /// Copies room-wide gameplay modifiers into the preferences before chart loading.
    pub fn apply_room_game_modifiers(&self, prefs: &mut ClientPrefsData) {
        let Some(modifiers) = self.room_settings.get("gameModifiers") else {
            return;
        };
        if let Some(scroll_type) = modifiers.get("scrollType").and_then(Value::as_str) {
            if matches!(scroll_type, "constant" | "multiplicative") {
                prefs.scrolltype = scroll_type.to_string();
            }
        }
        if let Some(value) = modifiers.get("scrollSpeed").and_then(Value::as_f64) {
            prefs.scrollspeed = (value as f32).clamp(0.35, 6.0);
        }
        if let Some(value) = modifiers.get("songSpeed").and_then(Value::as_f64) {
            prefs.songspeed = (value as f32).clamp(0.5, 3.0);
        }
        if let Some(value) = modifiers.get("healthGain").and_then(Value::as_f64) {
            prefs.healthgain = (value as f32).clamp(0.0, 5.0);
        }
        if let Some(value) = modifiers.get("healthLoss").and_then(Value::as_f64) {
            prefs.healthloss = (value as f32).clamp(0.5, 5.0);
        }
        if let Some(value) = modifiers.get("instakill").and_then(Value::as_bool) {
            prefs.instakill = value;
        }
        if let Some(value) = modifiers.get("practice").and_then(Value::as_bool) {
            prefs.practice = value;
        }
        if let Some(value) = modifiers.get("botplay").and_then(Value::as_bool) {
            prefs.botplay = value;
        }
    }

    pub fn poll_gameplay(&mut self) -> Option<OnlineAction> {
        self.poll_bridge_events();
        self.pending_action.take()
    }

    pub fn take_game_events(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.incoming_game_events)
    }
    pub fn draw_game_hud(&self) {
        if self.players.is_empty() {
            return;
        }
        let remote = self
            .players
            .iter()
            .find(|player| player.id != self.session_id);
        if let Some(player) = remote {
            let state = if self.match_countdown_started {
                "PLAYING"
            } else if player.match_ready {
                "READY"
            } else if player.loaded {
                "LOADED"
            } else {
                "LOADING"
            };
            let label = format!(
                "ONLINE: {}  {}  SCORE: {}  MISSES: {}",
                player.name, state, player.score, player.misses
            );
            let width = measure_text(&label, self.font.as_ref(), 16, 1.0).width;
            draw_rectangle(
                1280.0 - width - 30.0,
                16.0,
                width + 18.0,
                30.0,
                Color::new(0.0, 0.0, 0.0, 0.65),
            );
            draw_text_ex(
                &label,
                1280.0 - width - 21.0,
                37.0,
                self.text_params(16, WHITE),
            );
        }
    }

    pub fn set_status(&mut self, status: impl Into<String>) {
        self.status = status.into();
    }

    /// Notify the room server after this client has fully loaded its chart and audio.
    pub fn mark_match_loaded(&mut self) {
        if self.match_loaded_sent {
            return;
        }
        self.match_loaded_sent = true;
        if let Some(bridge) = self.bridge.as_mut() {
            if let Err(error) = bridge.send(json!({ "cmd": "loaded" })) {
                self.error = error;
            }
        }
    }

    /// Accept the central READY? prompt with Enter, the configured accept key, or any tap.
    pub fn update_match_ready(&mut self, input: ControlInputFrame) {
        if !self.match_ready_prompt || self.match_local_ready || self.match_countdown_started {
            return;
        }
        let tapped = is_mouse_button_pressed(MouseButton::Left)
            || touches()
                .iter()
                .any(|touch| touch.phase == TouchPhase::Started);
        let pressed = input.accept_pressed
            || input.menu_action_a_pressed
            || input.space_pressed
            || is_key_pressed(KeyCode::Enter)
            || tapped;
        if pressed {
            if let Some(bridge) = self.bridge.as_mut() {
                match bridge.send(json!({ "cmd": "matchReady" })) {
                    Ok(()) => {
                        self.match_local_ready = true;
                        self.status = "READY. Esperando al otro jugador...".into();
                    }
                    Err(error) => self.error = error,
                }
            }
        }
    }

    pub fn match_ready_prompt_visible(&self) -> bool {
        self.match_ready_prompt && !self.match_countdown_started
    }

    pub fn match_waiting_for_other_load(&self) -> bool {
        self.match_loaded_sent && !self.match_ready_prompt && !self.match_countdown_started
    }

    pub fn match_local_is_ready(&self) -> bool {
        self.match_local_ready
    }

    pub fn match_countdown_started(&self) -> bool {
        self.match_countdown_started
    }

    /// Host signals that the match ended; Colyseus keeps both peers in the room.
    pub fn finish_match(&mut self) {
        if self.is_host {
            if let Some(bridge) = self.bridge.as_mut() {
                let _ = bridge.send(json!({ "cmd": "end" }));
            }
        }
    }

    pub fn return_to_lobby(&mut self) {
        self.screen = OnlineScreen::Lobby;
        self.selected = 0;
        self.incoming_game_events.clear();
        self.status = "Resultados listos. Ya puedes iniciar otra partida.".into();
    }

    /// (local name, local score, opponent name, opponent score)
    pub fn online_result_scores(&self) -> Option<(String, i64, String, i64)> {
        let local = self
            .players
            .iter()
            .find(|player| player.id == self.session_id)?;
        let remote = self
            .players
            .iter()
            .find(|player| player.id != self.session_id)?;
        Some((
            local.name.clone(),
            local.score,
            remote.name.clone(),
            remote.score,
        ))
    }

    pub fn draw_online_results(&self) {
        let Some((local_name, local_score, remote_name, remote_score)) =
            self.online_result_scores()
        else {
            draw_rectangle(
                260.0,
                535.0,
                760.0,
                105.0,
                Color::new(0.02, 0.02, 0.04, 0.88),
            );
            draw_text_ex(
                "WAITING FOR ONLINE SCORES...",
                330.0,
                595.0,
                self.text_params(25, WHITE),
            );
            return;
        };
        let title = if local_score > remote_score {
            "YOU WIN!"
        } else if local_score < remote_score {
            "YOU LOSE!"
        } else {
            "DRAW!"
        };
        draw_rectangle(
            230.0,
            515.0,
            820.0,
            130.0,
            Color::new(0.02, 0.02, 0.04, 0.90),
        );
        draw_text_ex(title, 565.0, 555.0, self.text_params(34, YELLOW));
        let score_line =
            format!("{local_name}: {local_score}     VS     {remote_name}: {remote_score}");
        let width = measure_text(&score_line, self.font.as_ref(), 21, 1.0).width;
        draw_text_ex(
            &score_line,
            (1280.0 - width) * 0.5,
            610.0,
            self.text_params(21, WHITE),
        );
    }

    pub fn send_game_event(&mut self, packet: Value) -> Result<(), String> {
        let Some(bridge) = self.bridge.as_mut() else {
            return Err("No hay conexión online activa.".into());
        };
        bridge.send(json!({ "cmd": "send", "packet": packet }))
    }

    pub fn leave_room(&mut self) {
        self.stop_lobby_music();
        if let Some(bridge) = self.bridge.as_mut() {
            let _ = bridge.send(json!({ "cmd": "leave" }));
        }
        self.bridge = None;
        self.screen = OnlineScreen::Home;
        self.status = "Has salido de la sala.".into();
        self.players.clear();
        self.room_id.clear();
        self.invite_code.clear();
        self.tunnel_address.clear();
        self.is_host = false;
    }

    fn handle_lobby_mouse(&mut self) -> bool {
        let Some(point) = online_mouse_canvas() else {
            return false;
        };
        // The invite label behaves like Psych Online's room-code field: click to copy.
        if Rect::new(760.0, 502.0, 500.0, 29.0).contains(point)
            && is_mouse_button_pressed(MouseButton::Left)
        {
            let invite = if !self.invite_code.is_empty() {
                self.invite_code.clone()
            } else if !self.room_id.is_empty() && !self.tunnel_address.is_empty() {
                format!("{};{}", self.room_id, ws_url(&self.tunnel_address))
            } else {
                String::new()
            };
            if !invite.is_empty() {
                match copy_text_to_clipboard(&invite) {
                    Ok(()) => self.status = "Room invitation copied to clipboard.".into(),
                    Err(error) => self.error = error,
                }
            } else {
                self.error = "La invitaci├│n a├║n no est├í lista.".into();
            }
            return false;
        }
        // Invite/room-code messages in the chat are also clickable.
        if Rect::new(24.0, 510.0, 520.0, 104.0).contains(point)
            && is_mouse_button_pressed(MouseButton::Left)
        {
            let row = ((point.y - 530.0) / 20.0).floor().max(0.0) as usize;
            if let Some(line) = self.chat_lines.iter().rev().nth(row) {
                let lower = line.to_ascii_lowercase();
                let message_text = line
                    .split_once(": ")
                    .map(|(_, message)| message.trim())
                    .unwrap_or(line.as_str());
                let message_lower = message_text.to_ascii_lowercase();
                let contains_invite_url =
                    message_lower.contains("wss://") || message_lower.contains("ws://");
                if lower.contains("invite")
                    || lower.contains("invitation")
                    || lower.contains("room code")
                    || contains_invite_url
                    || (!self.room_id.is_empty() && line.contains(&self.room_id))
                {
                    let message_invite = if contains_invite_url {
                        message_text
                            .trim_end_matches(|ch: char| matches!(ch, '.' | ',' | '!' | ')' | ']'))
                            .to_string()
                    } else {
                        String::new()
                    };
                    let invite = if !message_invite.is_empty() {
                        message_invite
                    } else if !self.invite_code.is_empty() {
                        self.invite_code.clone()
                    } else if !self.room_id.is_empty() && !self.tunnel_address.is_empty() {
                        format!("{};{}", self.room_id, ws_url(&self.tunnel_address))
                    } else {
                        String::new()
                    };
                    if !invite.is_empty() {
                        match copy_text_to_clipboard(&invite) {
                            Ok(()) => self.status = "Room invitation copied to clipboard.".into(),
                            Err(error) => self.error = error,
                        }
                    }
                }
            }
            return false;
        }
        if Rect::new(24.0, 620.0, 860.0, 44.0).contains(point) {
            self.selected = 3;
            self.chat_focused = true;
            return false;
        }
        if Rect::new(920.0, 600.0, 100.0, 100.0).contains(point) {
            let ready = self.local_player_ready();
            self.selected = if self.is_host
                && ready
                && self.players.len() >= 2
                && self.players.iter().all(|player| player.ready)
            {
                2
            } else {
                0
            };
            return true;
        }
        if Rect::new(1040.0, 600.0, 100.0, 100.0).contains(point) {
            self.selected = 3;
            self.chat_focused = true;
            return false;
        }
        if Rect::new(1160.0, 600.0, 100.0, 100.0).contains(point) {
            self.chat_focused = false;
            self.screen = OnlineScreen::RoomSettings;
            self.selected = 0;
            return false;
        }
        if Rect::new(780.0, 492.0, 480.0, 48.0).contains(point) {
            self.selected = 1;
            return true;
        }
        if let Some(local) = self
            .players
            .iter()
            .find(|player| player.id == self.session_id)
        {
            let x = if local.side.eq_ignore_ascii_case("bf") {
                760.0
            } else {
                180.0
            };
            if Rect::new(x, 100.0, 440.0, 142.0).contains(point) {
                self.selected = 4;
                return true;
            }
        }
        false
    }
    fn draw_background(&self, tint: Color) {
        clear_background(Color::from_rgba(24, 24, 42, 255));
        if let Some(background) = self.background.as_ref() {
            draw_texture_ex(
                background,
                0.0,
                0.0,
                tint,
                DrawTextureParams {
                    dest_size: Some(vec2(CANVAS_WIDTH, CANVAS_HEIGHT)),
                    ..Default::default()
                },
            );
        }
        if let Some(lines) = self.cool_lines.as_ref() {
            draw_texture_ex(
                lines,
                0.0,
                0.0,
                WHITE,
                DrawTextureParams {
                    dest_size: Some(vec2(CANVAS_WIDTH, CANVAS_HEIGHT)),
                    ..Default::default()
                },
            );
        }
        draw_rectangle(
            0.0,
            0.0,
            CANVAS_WIDTH,
            CANVAS_HEIGHT,
            Color::new(0.0, 0.0, 0.0, 0.08),
        );
    }
    pub fn draw(&self) {
        if matches!(
            self.screen,
            OnlineScreen::Lobby
                | OnlineScreen::RoomSettings
                | OnlineScreen::GameModifiers
                | OnlineScreen::StageSelect
        ) {
            self.draw_lobby();
            match self.screen {
                OnlineScreen::RoomSettings => self.draw_room_settings(),
                OnlineScreen::GameModifiers => self.draw_game_modifiers(),
                OnlineScreen::StageSelect => self.draw_stage_select(),
                _ => {}
            }
        } else {
            self.draw_background(Color::from_rgba(43, 43, 43, 255));
            match self.screen {
                OnlineScreen::Home => self.draw_home(),
                OnlineScreen::Join => self.draw_join(),
                OnlineScreen::Options => self.draw_options(),
                OnlineScreen::Lobby
                | OnlineScreen::RoomSettings
                | OnlineScreen::GameModifiers
                | OnlineScreen::StageSelect => {}
                OnlineScreen::Downloader => self.draw_gamebanana(),
            }
        }
        if !self.status.is_empty() && self.screen != OnlineScreen::Home {
            draw_vcr_text(
                self.font.as_ref(),
                &self.status,
                28.0,
                684.0,
                16,
                LIGHTGRAY,
                OnlineTextAlignment::Left,
            );
        }
        if !self.error.is_empty() {
            draw_rectangle(25.0, 618.0, 1230.0, 54.0, Color::new(0.0, 0.0, 0.0, 0.82));
            draw_rectangle_lines(
                25.0,
                618.0,
                1230.0,
                54.0,
                1.0,
                Color::new(1.0, 1.0, 1.0, 0.28),
            );
            draw_vcr_text(
                self.font.as_ref(),
                &self.error,
                42.0,
                650.0,
                15,
                Color::new(1.0, 0.62, 0.67, 1.0),
                OnlineTextAlignment::Left,
            );
        }
    }
    fn draw_home(&self) {
        const ITEMS: [&str; 4] = ["JOIN", "HOST", "OPTIONS", "MOD DOWNLOADER"];
        const START_Y: f32 = 242.0;
        const LINE_HEIGHT: f32 = 40.0;
        // Psych Online's full-width black selection strip sits behind the active entry.
        // OnlineState.hx: selectLine.y = items.y + 20 + selected * 40.
        let selected_y = START_Y - 20.0 + self.selected.min(ITEMS.len() - 1) as f32 * LINE_HEIGHT;
        draw_rectangle(
            0.0,
            selected_y,
            CANVAS_WIDTH,
            LINE_HEIGHT,
            Color::new(0.0, 0.0, 0.0, 0.30),
        );
        draw_vcr_text(
            self.font.as_ref(),
            "PLAYER-HOSTED ROOMS",
            CANVAS_WIDTH * 0.5,
            120.0,
            20,
            Color::new(1.0, 1.0, 1.0, 0.7),
            OnlineTextAlignment::Center,
        );
        draw_vcr_text(
            self.font.as_ref(),
            "PLAYER-HOSTED ROOMS / JOIN BY INVITE",
            CANVAS_WIDTH * 0.5,
            146.0,
            16,
            Color::new(1.0, 1.0, 1.0, 0.6),
            OnlineTextAlignment::Center,
        );
        for (index, item) in ITEMS.iter().enumerate() {
            let selected = index == self.selected;
            let label = if selected {
                format!("> {item} <")
            } else {
                (*item).to_string()
            };
            draw_vcr_text(
                self.font.as_ref(),
                &label,
                CANVAS_WIDTH * 0.5,
                START_Y + index as f32 * LINE_HEIGHT,
                40,
                Color::new(1.0, 1.0, 1.0, if selected { 1.0 } else { 0.8 }),
                OnlineTextAlignment::Center,
            );
        }
        let description = match self.selected {
            0 => "Join a player-hosted room using an invitation code",
            1 => "Creates a room on this PC and shares an invitation",
            2 => "Configure your online nickname and tunnel settings",
            _ => "Search, browse and install Friday Night Funkin' mods from GameBanana",
        };
        let desc_width = 780.0;
        draw_rectangle(
            (CANVAS_WIDTH - desc_width) * 0.5,
            562.0,
            desc_width,
            75.0,
            Color::new(0.0, 0.0, 0.0, 0.42),
        );
        draw_vcr_text(
            self.font.as_ref(),
            description,
            CANVAS_WIDTH * 0.5,
            575.0,
            25,
            WHITE,
            OnlineTextAlignment::Center,
        );

        draw_vcr_text(
            self.font.as_ref(),
            "ESC - BACK",
            CANVAS_WIDTH - 28.0,
            700.0,
            14,
            Color::new(1.0, 1.0, 1.0, 0.55),
            OnlineTextAlignment::Right,
        );
    }
    fn draw_join(&self) {
        draw_vcr_text(
            self.font.as_ref(),
            "JOIN ROOM",
            CANVAS_WIDTH * 0.5,
            182.0,
            38,
            WHITE,
            OnlineTextAlignment::Center,
        );
        draw_vcr_text(
            self.font.as_ref(),
            "INVITATION CODE",
            270.0,
            264.0,
            22,
            WHITE,
            OnlineTextAlignment::Left,
        );
        draw_rectangle(260.0, 286.0, 760.0, 64.0, Color::new(0.0, 0.0, 0.0, 0.68));
        draw_rectangle_lines(
            260.0,
            286.0,
            760.0,
            64.0,
            2.0,
            Color::new(1.0, 1.0, 1.0, 0.34),
        );
        let invite = if self.invite_input.is_empty() {
            "ROOM_ID;wss://HOST-ADDRESS"
        } else {
            &self.invite_input
        };
        draw_vcr_text(
            self.font.as_ref(),
            invite,
            284.0,
            326.0,
            21,
            if self.invite_input.is_empty() {
                Color::new(1.0, 1.0, 1.0, 0.50)
            } else {
                WHITE
            },
            OnlineTextAlignment::Left,
        );
        draw_vcr_text(
            self.font.as_ref(),
            "A Windows input box opens automatically. You can also type here.",
            CANVAS_WIDTH * 0.5,
            408.0,
            17,
            LIGHTGRAY,
            OnlineTextAlignment::Center,
        );
        draw_vcr_text(
            self.font.as_ref(),
            "ENTER - JOIN       ESC - BACK",
            CANVAS_WIDTH * 0.5,
            500.0,
            20,
            WHITE,
            OnlineTextAlignment::Center,
        );
    }
    fn draw_lobby(&self) {
        self.lobby_camera.begin_world_camera();
        for layer in &self.lobby_layers {
            let parallax = vec2(
                self.lobby_camera.scroll.x * (1.0 - layer.scroll_factor.x),
                self.lobby_camera.scroll.y * (1.0 - layer.scroll_factor.y),
            );
            let position = layer.position + parallax;
            let tint = if layer.name == "window" {
                let (r, g, b) = match self.lobby_window_color_index {
                    0 => (49u8, 162u8, 253u8),
                    1 => (49, 253, 140),
                    2 => (251, 51, 245),
                    3 => (253, 69, 49),
                    _ => (251, 166, 51),
                };
                Color::new(
                    r as f32 / 255.0,
                    g as f32 / 255.0,
                    b as f32 / 255.0,
                    self.lobby_window_alpha,
                )
            } else {
                WHITE
            };
            draw_texture_ex(
                &layer.texture,
                position.x,
                position.y,
                tint,
                DrawTextureParams {
                    dest_size: Some(vec2(layer.texture.width(), layer.texture.height())),
                    ..Default::default()
                },
            );
        }
        if !self
            .room_settings
            .get("hideGF")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            if let Some(gf) = self.lobby_girlfriend.as_ref() {
                gf.draw(&self.lobby_camera);
            }
        }
        for character in &self.lobby_characters {
            character.sprite.draw(&self.lobby_camera);
        }
        set_canvas_camera();
        // Psych Online profile-card layout: wide player panels at the top of each side.
        for player in self.players.iter().take(2) {
            let is_bf = player.side.eq_ignore_ascii_case("bf");
            let x = if is_bf { 760.0 } else { 180.0 };
            let y = 100.0;
            let width = 440.0;
            let height = 148.0;
            draw_rectangle(x, y, width, height, Color::new(0.17, 0.18, 0.29, 0.78));
            draw_rectangle_lines(x, y, width, height, 2.0, Color::new(1.0, 1.0, 1.0, 0.24));
            let title = if player.host {
                format!("{}  [HOST]", player.name)
            } else {
                player.name.clone()
            };
            draw_vcr_text(
                self.font.as_ref(),
                &title,
                x + width * 0.5,
                y + 34.0,
                25,
                if player.host { YELLOW } else { WHITE },
                OnlineTextAlignment::Center,
            );
            let role = if is_bf { "BOYFRIEND SIDE" } else { "DAD SIDE" };
            draw_vcr_text(
                self.font.as_ref(),
                role,
                x + width * 0.5,
                y + 65.0,
                16,
                Color::new(1.0, 1.0, 1.0, 0.62),
                OnlineTextAlignment::Center,
            );
            draw_vcr_text(
                self.font.as_ref(),
                if player.ready { "READY" } else { "NOT READY" },
                x + width * 0.5,
                y + 105.0,
                20,
                if player.ready { LIME } else { WHITE },
                OnlineTextAlignment::Center,
            );
        }
        // The original RoomState stacks the room/song/mod labels just above the action dock.
        let room_label = format!(
            "Room Code: {}",
            if self.room_id.is_empty() {
                "????"
            } else {
                &self.room_id
            }
        );
        let song_label = format!(
            "Selected Song: {}",
            if self.song_selected {
                self.song_name.as_str()
            } else {
                "????"
            }
        );
        let invite_label = if self.is_host {
            format!(
                "Invite: {}",
                if self.invite_code.is_empty() {
                    "Preparing..."
                } else {
                    &self.invite_code
                }
            )
        } else {
            format!("Host: {}", self.tunnel_address)
        };
        for (label, y, size) in [
            (&room_label, 588.0, 18u16),
            (&song_label, 556.0, 18u16),
            (&invite_label, 524.0, 14u16),
        ] {
            let width = measure_text(label, self.font.as_ref(), size, 1.0)
                .width
                .min(450.0);
            let left = 1240.0 - width;
            draw_rectangle(left, y - 20.0, width, 24.0, Color::new(0.0, 0.0, 0.0, 0.54));
            draw_vcr_text(
                self.font.as_ref(),
                label,
                1240.0,
                y,
                size,
                WHITE,
                OnlineTextAlignment::Right,
            );
        } // Psych Online's bottom-right icon dock.
        let buttons = [(920.0, 0usize), (1040.0, 1usize), (1160.0, 2usize)];
        for (x, index) in buttons {
            draw_rectangle(x, 600.0, 100.0, 100.0, Color::new(0.0, 0.0, 0.0, 0.54));
            draw_rectangle_lines(
                x,
                600.0,
                100.0,
                100.0,
                2.0,
                Color::new(
                    1.0,
                    1.0,
                    1.0,
                    if self.selected == [0, 3, 5][index] {
                        0.70
                    } else {
                        0.16
                    },
                ),
            );
            if let Some(icon) = self.lobby_icons.get(index) {
                let prefix = &icon.idle_prefix;
                if let Some(frame) = icon.atlas.frames_by_prefix(prefix).first() {
                    let scale = 0.86;
                    let width = frame.source.w * scale;
                    let height = frame.source.h * scale;
                    draw_texture_ex(
                        &icon.texture,
                        x + (100.0 - width) * 0.5,
                        600.0 + (100.0 - height) * 0.5,
                        WHITE,
                        DrawTextureParams {
                            dest_size: Some(vec2(width, height)),
                            source: Some(frame.source),
                            ..Default::default()
                        },
                    );
                }
            }
        }
        let tip = match self.selected {
            0 => "READY - Toggles your READY status",
            1 => {
                if self.is_host {
                    "SELECT SONG - Choose the chart for this room"
                } else {
                    "The host selects the song"
                }
            }
            2 => {
                if self.is_host {
                    "START MATCH - Starts when both players are READY"
                } else {
                    "Only the host can start the match"
                }
            }
            3 => "CHAT - Type a message, then press ENTER",
            4 => "CHARACTER - Change your online character",
            _ => "SETTINGS - Configure this room without leaving",
        };
        draw_rectangle(770.0, 402.0, 470.0, 64.0, Color::new(0.0, 0.0, 0.0, 0.54));
        draw_vcr_text(
            self.font.as_ref(),
            tip,
            1226.0,
            440.0,
            16,
            WHITE,
            OnlineTextAlignment::Right,
        );
        if !self.chat_lines.is_empty() {
            draw_rectangle(24.0, 510.0, 520.0, 104.0, Color::new(0.0, 0.0, 0.0, 0.68));
            for (index, line) in self.chat_lines.iter().rev().take(4).enumerate() {
                draw_vcr_text(
                    self.font.as_ref(),
                    line,
                    40.0,
                    534.0 + index as f32 * 20.0,
                    13,
                    LIGHTGRAY,
                    OnlineTextAlignment::Left,
                );
            }
        }
        draw_rectangle(
            24.0,
            620.0,
            860.0,
            44.0,
            Color::new(0.0, 0.0, 0.0, if self.chat_focused { 0.92 } else { 0.58 }),
        );
        draw_rectangle_lines(
            24.0,
            620.0,
            860.0,
            44.0,
            1.0,
            if self.chat_focused {
                WHITE
            } else {
                Color::new(1.0, 1.0, 1.0, 0.22)
            },
        );
        let chat_placeholder = if self.chat_input.is_empty() {
            if self.chat_focused {
                "TYPE MESSAGE... (ENTER TO SEND / ESC TO CLOSE)"
            } else {
                "CLICK HERE OR THE CHAT ICON TO TYPE A MESSAGE"
            }
        } else {
            &self.chat_input
        };
        draw_vcr_text(
            self.font.as_ref(),
            chat_placeholder,
            42.0,
            650.0,
            16,
            if self.chat_focused || !self.chat_input.is_empty() {
                WHITE
            } else {
                LIGHTGRAY
            },
            OnlineTextAlignment::Left,
        );
    }
    fn draw_settings_header(&self, title: &str, subtitle: &str, footer: &str) {
        draw_rectangle(
            0.0,
            0.0,
            CANVAS_WIDTH,
            CANVAS_HEIGHT,
            Color::new(0.0, 0.0, 0.0, 1.0),
        );
        draw_rectangle(
            36.0,
            72.0,
            1208.0,
            590.0,
            Color::new(0.015, 0.02, 0.045, 0.98),
        );
        draw_rectangle_lines(
            36.0,
            72.0,
            1208.0,
            590.0,
            2.0,
            Color::new(0.28, 0.82, 1.0, 0.92),
        );
        draw_vcr_text(
            self.font.as_ref(),
            title,
            640.0,
            118.0,
            34,
            Color::new(0.38, 0.88, 1.0, 1.0),
            OnlineTextAlignment::Center,
        );
        draw_vcr_text(
            self.font.as_ref(),
            subtitle,
            640.0,
            146.0,
            14,
            Color::new(0.65, 0.70, 0.84, 1.0),
            OnlineTextAlignment::Center,
        );
        draw_vcr_text(
            self.font.as_ref(),
            footer,
            640.0,
            626.0,
            14,
            Color::new(0.65, 0.73, 0.85, 1.0),
            OnlineTextAlignment::Center,
        );
    }
    fn draw_settings_option_row(&self, label: &str, value: &str, y: f32, selected: bool) {
        if selected {
            draw_rectangle(
                78.0,
                y - 27.0,
                1124.0,
                38.0,
                Color::new(0.20, 0.055, 0.30, 0.96),
            );
            draw_rectangle(78.0, y - 27.0, 5.0, 38.0, Color::new(1.0, 0.24, 0.72, 1.0));
            draw_rectangle_lines(
                78.0,
                y - 27.0,
                1124.0,
                38.0,
                1.0,
                Color::new(1.0, 0.5, 0.85, 0.9),
            );
        }
        draw_vcr_text(
            self.font.as_ref(),
            label,
            112.0,
            y,
            19,
            if selected {
                WHITE
            } else {
                Color::new(0.80, 0.86, 0.96, 0.95)
            },
            OnlineTextAlignment::Left,
        );
        draw_vcr_text(
            self.font.as_ref(),
            value,
            1168.0,
            y,
            18,
            if selected {
                Color::new(1.0, 0.75, 0.24, 1.0)
            } else {
                Color::new(0.34, 0.88, 1.0, 1.0)
            },
            OnlineTextAlignment::Right,
        );
    }
    fn draw_text_input_substate(&self, label: &str, value: &str) {
        // A Psych-style substate: the menu remains behind a 50% black veil.
        draw_rectangle(
            0.0,
            0.0,
            CANVAS_WIDTH,
            CANVAS_HEIGHT,
            Color::new(0.0, 0.0, 0.0, 0.5),
        );
        draw_vcr_text(
            self.font.as_ref(),
            label,
            CANVAS_WIDTH * 0.5,
            310.0,
            24,
            Color::new(0.38, 0.88, 1.0, 1.0),
            OnlineTextAlignment::Center,
        );
        let displayed_value = if value.is_empty() {
            "_".to_string()
        } else {
            format!("{value}_")
        };
        draw_vcr_text(
            self.font.as_ref(),
            &displayed_value,
            CANVAS_WIDTH * 0.5,
            370.0,
            24,
            WHITE,
            OnlineTextAlignment::Center,
        );
        draw_vcr_text(
            self.font.as_ref(),
            "TYPE TO EDIT     ENTER / ESC - FINISH",
            CANVAS_WIDTH * 0.5,
            432.0,
            14,
            Color::new(0.78, 0.82, 0.92, 1.0),
            OnlineTextAlignment::Center,
        );
    }
    fn draw_modifier_menu_background(&self) {
        draw_rectangle(
            0.0,
            0.0,
            CANVAS_WIDTH,
            CANVAS_HEIGHT,
            Color::new(0.0, 0.0, 0.0, 0.6),
        );
    }

    fn draw_modifier_menu_row(
        &self,
        label: &str,
        value: Option<&str>,
        relative: f32,
        y: f32,
        selected: bool,
        checkbox_index: Option<usize>,
    ) {
        let alpha = if selected { 1.0 } else { 0.6 };
        let tracker_x = 150.0 + relative * 20.0;
        let label_x = tracker_x + if checkbox_index.is_some() { 60.0 } else { 0.0 };

        if let (Some(texture), Some(atlas)) = (self.alphabet.as_ref(), self.alphabet_atlas.as_ref())
        {
            let label_width = draw_bold_text(texture, atlas, label, label_x, y, alpha, 0.8);
            if let Some(index) = checkbox_index {
                let checkbox = if self.screen == OnlineScreen::GameModifiers {
                    self.game_modifier_checkboxes
                        .get(index)
                        .and_then(Option::as_ref)
                } else {
                    self.room_setting_checkboxes
                        .get(index)
                        .and_then(Option::as_ref)
                };
                if let (Some(checkbox_texture), Some(checkbox_atlas), Some(checkbox)) = (
                    self.checkbox_texture.as_ref(),
                    self.checkbox_atlas.as_ref(),
                    checkbox,
                ) {
                    checkbox.draw(
                        checkbox_texture,
                        checkbox_atlas,
                        label_x - 150.0,
                        y - 22.0,
                        alpha,
                        1.0,
                    );
                }
            } else if let Some(value) = value {
                draw_bold_text(
                    texture,
                    atlas,
                    value,
                    label_x + label_width + 40.0,
                    y,
                    alpha,
                    0.8,
                );
            }
        } else {
            draw_vcr_text(
                self.font.as_ref(),
                label,
                label_x,
                y,
                19,
                if selected { WHITE } else { LIGHTGRAY },
                OnlineTextAlignment::Left,
            );
            if let Some(value) = value {
                draw_vcr_text(
                    self.font.as_ref(),
                    value,
                    label_x + 300.0,
                    y,
                    18,
                    if selected { WHITE } else { LIGHTGRAY },
                    OnlineTextAlignment::Left,
                );
            }
        }
    }

    fn draw_room_settings(&self) {
        const ITEMS: [&str; 10] = [
            "ANARCHY MODE",
            "LET PLAYERS CHOOSE",
            "ONE LANE",
            "HIDE GIRLFRIEND",
            "DISABLE SKINS",
            "WIN CONDITION",
            "GAME MODIFIERS",
            "SELECT STAGE",
            "SELECT SKIN",
            "ONLINE OPTIONS",
        ];

        let one_lane = match self
            .room_settings
            .get("oneLaneMode")
            .and_then(Value::as_str)
            .unwrap_or("off")
        {
            "bf" => "BF",
            "dad" => "DAD",
            _ => "OFF",
        };
        let win_condition = match self
            .room_settings
            .get("winCondition")
            .and_then(Value::as_u64)
            .unwrap_or(0)
        {
            0 => "ACCURACY",
            1 => "SCORE",
            2 => "MISSES",
            3 => "FULL COMBO",
            _ => "COMBO",
        };
        let stage = self
            .room_settings
            .get("selectedStage")
            .and_then(Value::as_str)
            .unwrap_or("chart");
        let stage_display = if stage.eq_ignore_ascii_case("chart") {
            "CHART DEFAULT".to_string()
        } else {
            stage.to_string()
        };

        self.draw_modifier_menu_background();
        for (index, label) in ITEMS.iter().enumerate() {
            let relative = index as f32 - self.settings_scroll;
            let y = 360.0 + relative * 156.0;
            if y < -180.0 || y > CANVAS_HEIGHT + 100.0 {
                continue;
            }
            let checkbox_index = matches!(index, 0 | 1 | 3 | 4).then_some(index);
            let value = match index {
                2 => Some(one_lane),
                5 => Some(win_condition),
                6 | 8 | 9 => Some("OPEN"),
                7 => Some(stage_display.as_str()),
                _ => None,
            };
            self.draw_modifier_menu_row(
                label,
                value,
                relative,
                y,
                index == self.selected,
                checkbox_index,
            );
        }
    }
    fn draw_game_modifiers(&self) {
        const LABELS: [&str; 8] = [
            "SCROLL TYPE",
            "SCROLL SPEED",
            "PLAYBACK RATE",
            "HEALTH GAIN",
            "HEALTH LOSS",
            "INSTAKILL ON MISS",
            "PRACTICE MODE",
            "BOTPLAY",
        ];

        let settings = self.room_settings.get("gameModifiers");
        let number = |key: &str, fallback: f64| {
            settings
                .and_then(|value| value.get(key))
                .and_then(Value::as_f64)
                .unwrap_or(fallback)
        };
        let scroll_type = settings
            .and_then(|value| value.get("scrollType"))
            .and_then(Value::as_str)
            .unwrap_or("multiplicative");
        let values = [
            Some(if scroll_type == "constant" {
                "CONSTANT".to_string()
            } else {
                "MULTIPLICATIVE".to_string()
            }),
            Some(format!("{:.2}", number("scrollSpeed", 1.0))),
            Some(format!("{:.2}X", number("songSpeed", 1.0))),
            Some(format!("{:.1}X", number("healthGain", 1.0))),
            Some(format!("{:.1}X", number("healthLoss", 1.0))),
            None,
            None,
            None,
        ];

        self.draw_modifier_menu_background();
        for (index, label) in LABELS.iter().enumerate() {
            let relative = index as f32 - self.settings_scroll;
            let y = 360.0 + relative * 156.0;
            if y < -180.0 || y > CANVAS_HEIGHT + 100.0 {
                continue;
            }
            let checkbox_index = (5..8).contains(&index).then_some(index);
            self.draw_modifier_menu_row(
                label,
                values[index].as_deref(),
                relative,
                y,
                index == self.selected,
                checkbox_index,
            );
        }
    }
    fn draw_stage_select(&self) {
        draw_rectangle(
            0.0,
            0.0,
            CANVAS_WIDTH,
            CANVAS_HEIGHT,
            Color::new(0.005, 0.008, 0.02, 0.88),
        );
        draw_rectangle(
            36.0,
            72.0,
            1208.0,
            590.0,
            Color::new(0.015, 0.02, 0.045, 0.98),
        );
        draw_rectangle_lines(
            36.0,
            72.0,
            1208.0,
            590.0,
            2.0,
            Color::new(0.28, 0.82, 1.0, 0.92),
        );
        draw_vcr_text(
            self.font.as_ref(),
            "SELECT STAGE",
            640.0,
            118.0,
            34,
            Color::new(0.38, 0.88, 1.0, 1.0),
            OnlineTextAlignment::Center,
        );
        draw_vcr_text(
            self.font.as_ref(),
            if self.is_host {
                "STAGES FROM BASE GAME AND ENABLED MODS"
            } else {
                "WAITING FOR THE HOST TO SELECT A STAGE"
            },
            640.0,
            146.0,
            14,
            Color::new(0.65, 0.70, 0.84, 1.0),
            OnlineTextAlignment::Center,
        );
        if self.stage_options.is_empty() {
            draw_vcr_text(
                self.font.as_ref(),
                "NO STAGES FOUND",
                640.0,
                350.0,
                24,
                LIGHTGRAY,
                OnlineTextAlignment::Center,
            );
        } else {
            let first = self.selected.saturating_sub(5);
            let last = (first + 11).min(self.stage_options.len());
            for (visible, index) in (first..last).enumerate() {
                let stage = &self.stage_options[index];
                let y = 196.0 + visible as f32 * 38.0;
                let selected = index == self.selected;
                if selected {
                    draw_rectangle(
                        78.0,
                        y - 24.0,
                        1124.0,
                        32.0,
                        Color::new(0.20, 0.055, 0.30, 0.96),
                    );
                    draw_rectangle(78.0, y - 24.0, 5.0, 32.0, Color::new(1.0, 0.24, 0.72, 1.0));
                }
                draw_vcr_text(
                    self.font.as_ref(),
                    &stage.name,
                    112.0,
                    y,
                    17,
                    if selected { WHITE } else { LIGHTGRAY },
                    OnlineTextAlignment::Left,
                );
                let source = stage.owner_folder.as_deref().unwrap_or("BASE");
                draw_vcr_text(
                    self.font.as_ref(),
                    source,
                    1168.0,
                    y,
                    14,
                    Color::new(0.35, 0.86, 1.0, 0.9),
                    OnlineTextAlignment::Right,
                );
            }
        }
        draw_vcr_text(
            self.font.as_ref(),
            "ENTER - SELECT / SYNC THE STAGE     ESC - BACK",
            640.0,
            626.0,
            14,
            Color::new(0.65, 0.73, 0.85, 1.0),
            OnlineTextAlignment::Center,
        );
    }
    fn draw_gamebanana(&self) {
        self.draw_background(Color::from_rgba(70, 70, 59, 255));
        draw_vcr_text(
            self.font.as_ref(),
            "GAMEBANANA MOD DOWNLOADER",
            640.0,
            112.0,
            32,
            WHITE,
            OnlineTextAlignment::Center,
        );
        draw_rectangle(160.0, 155.0, 900.0, 58.0, Color::new(0.0, 0.0, 0.0, 0.76));
        draw_rectangle_lines(
            160.0,
            155.0,
            900.0,
            58.0,
            1.0,
            Color::new(1.0, 1.0, 1.0, 0.45),
        );
        let query = if self.gamebanana_query.is_empty() {
            "Search Friday Night Funkin' mods..."
        } else {
            &self.gamebanana_query
        };
        draw_vcr_text(
            self.font.as_ref(),
            query,
            182.0,
            192.0,
            19,
            if self.gamebanana_search_focused {
                WHITE
            } else {
                LIGHTGRAY
            },
            OnlineTextAlignment::Left,
        );
        draw_rectangle(1070.0, 155.0, 130.0, 58.0, Color::new(0.0, 0.0, 0.0, 0.76));
        draw_vcr_text(
            self.font.as_ref(),
            "SEARCH",
            1135.0,
            192.0,
            18,
            WHITE,
            OnlineTextAlignment::Center,
        );
        draw_vcr_text(
            self.font.as_ref(),
            &format!("PAGE {}", self.gamebanana_page),
            1150.0,
            235.0,
            15,
            LIGHTGRAY,
            OnlineTextAlignment::Right,
        );
        if self.gamebanana_loading {
            draw_vcr_text(
                self.font.as_ref(),
                "LOADING GAMEBANANA...",
                640.0,
                400.0,
                24,
                WHITE,
                OnlineTextAlignment::Center,
            );
        } else if self.gamebanana_results.is_empty() {
            draw_vcr_text(
                self.font.as_ref(),
                "No mods found. Change the search and press ENTER.",
                640.0,
                310.0,
                19,
                LIGHTGRAY,
                OnlineTextAlignment::Center,
            );
        } else {
            for (index, item) in self.gamebanana_results.iter().enumerate() {
                let y = 254.0 + index as f32 * 28.0;
                let selected = index == self.selected;
                if selected {
                    draw_rectangle(
                        88.0,
                        y - 22.0,
                        1104.0,
                        27.0,
                        Color::new(0.0, 0.0, 0.0, 0.48),
                    );
                }
                let name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("Untitled mod");
                let category = item.get("category").and_then(Value::as_str).unwrap_or("");
                let likes = item.get("likes").and_then(Value::as_i64).unwrap_or(0);
                draw_vcr_text(
                    self.font.as_ref(),
                    &format!("{}. {}", index + 1, name),
                    106.0,
                    y,
                    17,
                    if selected { WHITE } else { LIGHTGRAY },
                    OnlineTextAlignment::Left,
                );
                draw_vcr_text(
                    self.font.as_ref(),
                    &format!("{category}   Likes: {likes}"),
                    1170.0,
                    y,
                    14,
                    LIGHTGRAY,
                    OnlineTextAlignment::Right,
                );
            }
        }
        draw_vcr_text(
            self.font.as_ref(),
            "CLICK SEARCH / S TO TYPE     ENTER - INSTALL MOD     Q / E - PAGE     ESC - BACK",
            640.0,
            698.0,
            14,
            LIGHTGRAY,
            OnlineTextAlignment::Center,
        );
    }
    fn draw_options(&self) {
        const LABELS: [&str; 9] = [
            "TUNNEL MODE",
            "CUSTOM HOSTNAME",
            "TUNNEL NAME",
            "CLOUDFLARED.EXE",
            "CLOUDFLARE CONFIG",
            "NICKNAME",
            "SKIN",
            "SETUP MODS",
            "BACK",
        ];
        let tunnel_mode = if self.tunnel_mode == 0 {
            "RANDOM QUICK TUNNEL"
        } else {
            "CUSTOM NAMED TUNNEL"
        };
        let values = [
            tunnel_mode,
            "ENTER",
            "ENTER",
            "ENTER",
            "ENTER",
            "ENTER",
            "OPEN",
            "OPEN",
            "RETURN",
        ];

        self.draw_modifier_menu_background();
        for (index, label) in LABELS.iter().enumerate() {
            let relative = index as f32 - self.settings_scroll;
            let y = 360.0 + relative * 156.0;
            if y < -180.0 || y > CANVAS_HEIGHT + 100.0 {
                continue;
            }
            self.draw_modifier_menu_row(
                label,
                Some(values[index]),
                relative,
                y,
                index == self.selected,
                None,
            );
        }

        if self.editing_option {
            let (label, value) = match self.selected {
                1 => ("CUSTOM HOSTNAME", self.custom_url.as_str()),
                2 => ("TUNNEL NAME", self.tunnel_name.as_str()),
                3 => ("CLOUDFLARED.EXE PATH", self.cloudflared_path.as_str()),
                4 => ("CLOUDFLARE CONFIG PATH", self.cloudflared_config.as_str()),
                5 => ("NICKNAME", self.nickname.as_str()),
                _ => ("TEXT INPUT", ""),
            };
            self.draw_text_input_substate(label, value);
        }
    }
    fn draw_centered(&self, text: &str, y: f32, size: u16, color: Color) {
        let width = measure_text(text, self.font.as_ref(), size, 1.0).width;
        draw_text_ex(
            text,
            (1280.0 - width) * 0.5,
            y,
            self.text_params(size, color),
        );
    }

    fn text_params(&self, size: u16, color: Color) -> TextParams<'_> {
        TextParams {
            font: self.font.as_ref(),
            font_size: size,
            color,
            ..Default::default()
        }
    }
}

#[cfg(target_os = "windows")]
fn prompt_invitation_dialog() -> Result<Option<String>, String> {
    // Compact, Excel-style InputBox with a normal Windows text field.
    // TopMost keeps it in front of the borderless/fullscreen game window.
    let script = r#"
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new()
[System.Windows.Forms.Application]::EnableVisualStyles()

$form = New-Object System.Windows.Forms.Form
$form.Text = 'Rust Engine FNF - Join Room'
$form.ClientSize = New-Object System.Drawing.Size(420, 128)
$form.StartPosition = 'CenterScreen'
$form.FormBorderStyle = 'FixedDialog'
$form.MaximizeBox = $false
$form.MinimizeBox = $false
$form.ShowInTaskbar = $true
$form.TopMost = $true

$label = New-Object System.Windows.Forms.Label
$label.Text = 'Enter the join link:'
$label.AutoSize = $true
$label.Location = New-Object System.Drawing.Point(12, 14)

$inviteBox = New-Object System.Windows.Forms.TextBox
$inviteBox.Location = New-Object System.Drawing.Point(12, 38)
$inviteBox.Size = New-Object System.Drawing.Size(396, 24)
$inviteBox.Anchor = 'Top, Left, Right'

$ok = New-Object System.Windows.Forms.Button
$ok.Text = 'OK'
$ok.Location = New-Object System.Drawing.Point(238, 82)
$ok.Size = New-Object System.Drawing.Size(80, 30)
$ok.DialogResult = [System.Windows.Forms.DialogResult]::OK

$cancel = New-Object System.Windows.Forms.Button
$cancel.Text = 'Cancel'
$cancel.Location = New-Object System.Drawing.Point(328, 82)
$cancel.Size = New-Object System.Drawing.Size(80, 30)
$cancel.DialogResult = [System.Windows.Forms.DialogResult]::Cancel

$form.Controls.AddRange(@($label, $inviteBox, $ok, $cancel))
$form.AcceptButton = $ok
$form.CancelButton = $cancel
$form.Add_Shown({ $form.Activate(); $inviteBox.Focus() })

$result = $form.ShowDialog()
if ($result -eq [System.Windows.Forms.DialogResult]::OK) {
    [Console]::Write($inviteBox.Text)
}
$form.Dispose()
"#;
    let mut command = Command::new("powershell.exe");
    command.args(["-NoProfile", "-STA", "-Command", script]);
    use std::os::windows::process::CommandExt;
    command.creation_flags(0x08000000);
    let output = command
        .output()
        .map_err(|error| format!("Could not open the join-link dialog: {error}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if detail.is_empty() {
            format!("The join-link dialog exited with code {}.", output.status)
        } else {
            format!("Could not display the join-link dialog: {detail}")
        });
    }
    let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Ok((!value.is_empty()).then_some(value))
}

#[cfg(not(target_os = "windows"))]
fn prompt_invitation_dialog() -> Result<Option<String>, String> {
    Ok(None)
}

fn non_empty(value: &str, fallback: &str) -> String {
    if value.trim().is_empty() {
        fallback.into()
    } else {
        value.to_string()
    }
}

fn show_empty(value: &str) -> &str {
    if value.trim().is_empty() {
        "(not configured)"
    } else {
        value
    }
}

#[cfg(target_os = "windows")]
fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
    // clip.exe intermittently fails with "Failed to open clipboard" when
    // another process briefly owns the clipboard. Use the STA WinForms API
    // and retry while Windows releases it.
    let script = r#"
Add-Type -AssemblyName System.Windows.Forms
$text = [Console]::In.ReadToEnd()
$lastError = ''
for ($attempt = 0; $attempt -lt 12; $attempt++) {
    try {
        [System.Windows.Forms.Clipboard]::SetText($text)
        exit 0
    } catch {
        $lastError = $_.Exception.Message
        Start-Sleep -Milliseconds 100
    }
}
[Console]::Error.Write($lastError)
exit 1
"#;
    let mut command = Command::new("powershell.exe");
    command.args(["-NoProfile", "-STA", "-Command", script]);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    use std::os::windows::process::CommandExt;
    command.creation_flags(0x08000000);

    let mut child = command
        .spawn()
        .map_err(|error| format!("No se pudo iniciar el servicio del portapapeles: {error}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|error| format!("No se pudo enviar la invitación al portapapeles: {error}"))?;
    }
    let output = child
        .wait_with_output()
        .map_err(|error| format!("No se pudo confirmar la copia de la invitación: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if detail.is_empty() {
            "Windows no permitió copiar la invitación al portapapeles.".into()
        } else {
            format!("No se pudo copiar la invitación: {detail}")
        })
    }
}

#[cfg(not(target_os = "windows"))]
fn copy_text_to_clipboard(_text: &str) -> Result<(), String> {
    Err("Clipboard integration is currently available on Windows only.".into())
}

fn ws_url(value: &str) -> String {
    if value.starts_with("https://") {
        value.replacen("https://", "wss://", 1)
    } else if value.starts_with("http://") {
        value.replacen("http://", "ws://", 1)
    } else if value.starts_with("ws://") || value.starts_with("wss://") {
        value.to_string()
    } else {
        format!("wss://{value}")
    }
}

fn offer_description(offer: &PendingOnlineOffer) -> String {
    let kind = match offer.kind.as_str() {
        "stage" => "un stage",
        "skin" => "una skin",
        _ => "un mod",
    };
    let size = if offer.size > 0 {
        format!(" ({:.1} MB)", offer.size as f64 / (1024.0 * 1024.0))
    } else {
        String::new()
    };
    let stage = offer
        .stage
        .as_deref()
        .filter(|stage| !stage.is_empty())
        .map(|stage| format!("\nStage: {stage}"))
        .unwrap_or_default();
    format!(
        "El host quiere instalar {kind} de la carpeta \"{}\"{size}.{stage}\n\n\
         Los mods pueden incluir scripts Lua y otros recursos. \
         Instálalo solo si confías en el host.\n\n\
         ¿Descargar e instalar este contenido?",
        offer.folder
    )
}

#[cfg(not(target_os = "android"))]
fn prompt_offer_dialog(description: &str) -> bool {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_title("Rust Engine FNF - Contenido online")
        .set_description(description)
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
        == rfd::MessageDialogResult::Yes
}

#[cfg(target_os = "android")]
fn prompt_offer_dialog(_description: &str) -> bool {
    false
}

const LIGHTGRAY: Color = Color::new(0.78, 0.78, 0.84, 1.0);
