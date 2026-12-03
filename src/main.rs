#[cfg(target_os = "windows")]
mod app_icon;
mod backend;
mod canvas;
mod cli;
mod objects;
mod states;
mod transitions;

use crate::backend::game_renderer::{
    LegacyGameRenderer, LegacyRenderSettings, RENDER_OUTPUT_ROOT, RenderSummary,
};
use crate::backend::render_folder;
use crate::canvas::{current_viewport, set_canvas_camera};
use macroquad::audio::set_master_volume;
use macroquad::prelude::*;
use objects::game_camera::CameraPoint;
use states::character_select::{CharacterSelectAction, CharacterSelectState};
use states::client_prefs::ClientPrefsData;
use states::controls::{GamepadInput, action_down, action_pressed};
use states::freeplay::{FreeplayAction, FreeplayState};
use states::frontend::{MainMenuAction, MainMenuState, MenuMusic, TitleScreen};
use states::game_over::{GameOverAction, GameOverState};
#[cfg(not(feature = "mobile-controls"))]
use states::input::ControlInputFrame;
use states::layout_editor::{LayoutEditor, LayoutItem};
#[cfg(feature = "mobile-controls")]
use states::mobile_controls::{MobileControlsEditor, MobileControlsRuntime};
use states::mods_menu::{ModsMenuAction, ModsMenuState};
use states::online::{OnlineAction, OnlineMenu, OnlineSong};
use states::options::{OptionsEntry, OptionsMenu};
use states::pause_menu::{PauseMenu, PauseMenuAction, PauseMenuAssets};
use states::play_state::{LuaSongAction, PlayState};
use states::rendering_done::{BatchInfo, RenderingDoneAction, RenderingDoneState};
use states::results::{ResultsScreen, SongResults};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use transitions::{
    LoadingScreen, WipeDirection, transition_freeplay, transition_gameplay, transition_main_menu,
    transition_mods_menu, transition_online_menu, transition_options_menu,
    transition_paused_gameplay, transition_results, transition_title_screen,
};

/// Player-facing version. Keep in sync with the package name used by the
/// Windows build script and the Cargo.toml pre-release version (0.7.0-h).
const APP_VERSION: &str = "0.7.0h";

#[derive(Clone)]
struct OnlineGameplayPrefsSnapshot {
    scrolltype: String,
    scrollspeed: f32,
    songspeed: f32,
    healthgain: f32,
    healthloss: f32,
    instakill: bool,
    practice: bool,
    botplay: bool,
    opponentplay: bool,
}

impl OnlineGameplayPrefsSnapshot {
    fn capture(prefs: &ClientPrefsData) -> Self {
        Self {
            scrolltype: prefs.scrolltype.clone(),
            scrollspeed: prefs.scrollspeed,
            songspeed: prefs.songspeed,
            healthgain: prefs.healthgain,
            healthloss: prefs.healthloss,
            instakill: prefs.instakill,
            practice: prefs.practice,
            botplay: prefs.botplay,
            opponentplay: prefs.opponentplay,
        }
    }

    fn restore(&self, prefs: &mut ClientPrefsData) {
        prefs.scrolltype = self.scrolltype.clone();
        prefs.scrollspeed = self.scrollspeed;
        prefs.songspeed = self.songspeed;
        prefs.healthgain = self.healthgain;
        prefs.healthloss = self.healthloss;
        prefs.instakill = self.instakill;
        prefs.practice = self.practice;
        prefs.botplay = self.botplay;
        prefs.opponentplay = self.opponentplay;
    }
}

fn window_conf() -> Conf {
    // Loading the persisted preferences here lets the window start at the
    // resolution chosen in Graphics instead of resizing after the first frame.
    let (window_width, window_height) =
        ClientPrefsData::load().window_size().unwrap_or((1280, 720));
    let mut conf = Conf {
        window_title: format!("Rust Engine FNF {APP_VERSION}"),
        window_width,
        window_height,
        window_resizable: true,
        high_dpi: true,
        fullscreen: false,
        sample_count: 4,
        ..Default::default()
    };
    // VSync=1 forced the game to the monitor refresh (usually 60 Hz),
    // so the Framerate preference could never raise the FPS.
    conf.platform.swap_interval = Some(0);
    #[cfg(target_os = "windows")]
    {
        conf.icon = Some(app_icon::window_icon());
    }
    conf
}

#[cfg(not(target_os = "android"))]
fn pick_song_chart() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter("Psych Engine chart (JSON)", &["json"])
        .set_title("Select a Psych Engine song chart")
        .pick_file()
}

#[cfg(target_os = "android")]
fn pick_song_chart() -> Option<PathBuf> {
    None
}

async fn select_and_load_song(play_state: &mut PlayState, loading_screen: &LoadingScreen) -> bool {
    if let Some(path) = pick_song_chart() {
        loading_screen.draw("NOW LOADING...", 0.05);
        pace_frame();
        next_frame().await;
        match play_state
            .loadSongFromJsonWithLoading(&path, loading_screen)
            .await
        {
            Ok(()) => {
                play_state.loadStatus = format!(
                    "{} | {}",
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("chart.json"),
                    play_state.loadStatus
                );
                return true;
            }
            Err(error) => play_state.loadStatus = format!("Error loading chart: {error}"),
        }
    }
    false
}

/// Resolves `--song`/`--difficulty` against the same Freeplay catalog used by
/// the menus and loads the selected chart. Errors are reported to stderr by
/// the caller so an automated launch never silently falls back to the title.
async fn load_cli_song(
    play_state: &mut PlayState,
    loading_screen: &mut LoadingScreen,
    song_query: &str,
    difficulty_query: Option<&str>,
) -> Result<(), String> {
    let catalog = states::freeplay::load_catalog()?;
    let song = cli::find_song(&catalog, song_query).ok_or_else(|| {
        format!("No se encontro la cancion '{song_query}' en el catalogo de Freeplay.")
    })?;
    let difficulty = cli::select_difficulty(song, difficulty_query)?;

    println!(
        "CLI: iniciando '{}' [{}] ({})",
        song.name,
        difficulty.name,
        difficulty.chart_path.display()
    );

    play_state.stopSongAudio();
    loading_screen.draw(&format!("LOADING {}...", song.name.to_uppercase()), 0.05);
    pace_frame();
    next_frame().await;
    play_state
        .loadSongFromJsonWithLoading(&difficulty.chart_path, loading_screen)
        .await?;
    loading_screen.draw("READY!", 1.0);
    pace_frame();
    next_frame().await;
    Ok(())
}

async fn load_cli_chart(
    play_state: &mut PlayState,
    loading_screen: &mut LoadingScreen,
    chart_path: &Path,
) -> Result<PathBuf, String> {
    if !chart_path.is_file() {
        return Err(format!(
            "No se encontro el chart '{}'.",
            chart_path.display()
        ));
    }
    let path = chart_path
        .canonicalize()
        .unwrap_or_else(|_| chart_path.to_path_buf());
    println!("CLI: iniciando chart '{}'", path.display());
    play_state.stopSongAudio();
    loading_screen.draw("LOADING CHART...", 0.05);
    pace_frame();
    next_frame().await;
    play_state
        .loadSongFromJsonWithLoading(&path, loading_screen)
        .await?;
    loading_screen.draw("READY!", 1.0);
    pace_frame();
    next_frame().await;
    Ok(path)
}

struct FolderRenderBatch {
    charts: Vec<PathBuf>,
    next_index: usize,
    rendered: usize,
    failures: Vec<(PathBuf, String)>,
    total_frames: u64,
    last_output: Option<PathBuf>,
    started_at: Instant,
    original_ffmpeg_mode: bool,
}

impl FolderRenderBatch {
    fn new(charts: Vec<PathBuf>, original_ffmpeg_mode: bool) -> Self {
        Self {
            charts,
            next_index: 0,
            rendered: 0,
            failures: Vec::new(),
            total_frames: 0,
            last_output: None,
            started_at: Instant::now(),
            original_ffmpeg_mode,
        }
    }

    fn total(&self) -> usize {
        self.charts.len()
    }

    fn has_next(&self) -> bool {
        self.next_index < self.charts.len()
    }

    fn take_next(&mut self) -> Option<PathBuf> {
        let path = self.charts.get(self.next_index)?.clone();
        self.next_index += 1;
        Some(path)
    }

    fn record(&mut self, summary: &RenderSummary) {
        self.rendered += 1;
        self.total_frames += summary.frames;
        self.last_output = Some(summary.directory.clone());
    }

    fn info(&self, finished: bool) -> BatchInfo {
        BatchInfo {
            current: self.next_index.max(1).min(self.total()),
            total: self.total(),
            rendered: self.rendered,
            failed: self.failures.len(),
            total_frames: self.total_frames,
            total_time: self.started_at.elapsed(),
            finished,
            next_song: self
                .charts
                .get(self.next_index)
                .map(|path| render_folder::chart_display_name(path)),
        }
    }
}

async fn load_next_folder_chart(
    play_state: &mut PlayState,
    loading_screen: &mut LoadingScreen,
    batch: &mut FolderRenderBatch,
) -> Option<PathBuf> {
    while let Some(path) = batch.take_next() {
        loading_screen.draw(
            &format!("LOADING RENDER {}/{}...", batch.next_index, batch.total()),
            0.05,
        );
        pace_frame();
        next_frame().await;
        play_state.stopSongAudio();
        match play_state
            .loadSongFromJsonWithLoading(&path, loading_screen)
            .await
        {
            Ok(()) => {
                loading_screen.draw("READY!", 1.0);
                pace_frame();
                next_frame().await;
                return Some(path);
            }
            Err(error) => {
                eprintln!(
                    "Render folder: no se pudo cargar {}: {error}",
                    path.display()
                );
                batch.failures.push((path, error));
            }
        }
    }
    None
}

fn restore_folder_render_prefs(play_state: &mut PlayState, batch: &FolderRenderBatch) {
    play_state.ClientPrefs.data.ffmpegMode = batch.original_ffmpeg_mode;
    play_state.applyClientPrefs();
}

async fn ensure_freeplay_ready(
    freeplay: &mut FreeplayState,
    freeplay_loaded: &mut bool,
    menu_music: &mut MenuMusic,
) {
    if !*freeplay_loaded {
        *freeplay = FreeplayState::load().await;
        *freeplay_loaded = true;
    }
    menu_music.start();
}

static PERFORMANCE_FRAME_LIMIT_FPS: AtomicU32 = AtomicU32::new(60);
static FRAME_PACING_CLOCK: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
static PERFORMANCE_SHOW_FPS: AtomicBool = AtomicBool::new(false);
static PERFORMANCE_SHOW_MEMORY: AtomicBool = AtomicBool::new(false);
static PERFORMANCE_SHOW_MAX_MEMORY: AtomicBool = AtomicBool::new(false);
static PERFORMANCE_SHOW_DEBUG: AtomicBool = AtomicBool::new(false);
static PERFORMANCE_HAS_MEMORY: AtomicBool = AtomicBool::new(false);
static PERFORMANCE_FPS: AtomicU32 = AtomicU32::new(0);
static PERFORMANCE_FPS_RATE: AtomicU32 = AtomicU32::new(1);
static PERFORMANCE_FRAME_MS_BITS: AtomicU32 = AtomicU32::new(0);
static PERFORMANCE_MEMORY_BYTES: AtomicU64 = AtomicU64::new(0);
static PERFORMANCE_PEAK_MEMORY_BYTES: AtomicU64 = AtomicU64::new(0);

pub(crate) fn pace_frame() {
    let fps_limit = PERFORMANCE_FRAME_LIMIT_FPS.load(Ordering::Relaxed);
    let clock = FRAME_PACING_CLOCK.get_or_init(|| Mutex::new(None));
    let Ok(mut previous_frame) = clock.lock() else {
        return;
    };

    let now = Instant::now();
    if fps_limit > 0 {
        let target = Duration::from_secs_f64(1.0 / fps_limit as f64);
        if let Some(previous) = *previous_frame {
            let deadline = previous + target;
            let current = Instant::now();
            if current < deadline {
                let remaining = deadline.saturating_duration_since(current);
                // Keep a 1 ms precision window for a short spin. Windows'
                // default Sleep timer granularity can otherwise overshoot
                // 120/144 FPS deadlines by several milliseconds.
                if remaining > Duration::from_millis(2) {
                    std::thread::sleep(remaining - Duration::from_millis(1));
                }
                while Instant::now() < deadline {
                    std::hint::spin_loop();
                }
                *previous_frame = Some(deadline);
            } else {
                *previous_frame = Some(current);
            }
        } else {
            *previous_frame = Some(now);
        }
    } else {
        *previous_frame = Some(now);
    }
}

pub(crate) fn draw_performance_overlay_global() {
    let show_fps = PERFORMANCE_SHOW_FPS.load(Ordering::Relaxed);
    let show_memory = PERFORMANCE_SHOW_MEMORY.load(Ordering::Relaxed);
    let show_peak = PERFORMANCE_SHOW_MAX_MEMORY.load(Ordering::Relaxed);
    let show_debug = PERFORMANCE_SHOW_DEBUG.load(Ordering::Relaxed);
    if !show_fps && !show_memory && !show_debug {
        return;
    }

    let mut lines = Vec::with_capacity(5);
    if show_fps {
        lines.push(format!("FPS: {}", PERFORMANCE_FPS.load(Ordering::Relaxed)));
    }
    if show_memory {
        let memory = if PERFORMANCE_HAS_MEMORY.load(Ordering::Relaxed) {
            format!(
                "{:.1} MB",
                PERFORMANCE_MEMORY_BYTES.load(Ordering::Relaxed) as f64 / (1024.0 * 1024.0)
            )
        } else {
            "--".to_string()
        };
        if show_peak {
            let peak = PERFORMANCE_PEAK_MEMORY_BYTES.load(Ordering::Relaxed);
            let peak = if peak > 0 {
                format!("{:.1} MB", peak as f64 / (1024.0 * 1024.0))
            } else {
                "--".to_string()
            };
            lines.push(format!("RAM: {memory} (peak {peak})"));
        } else {
            lines.push(format!("RAM: {memory}"));
        }
    }
    if show_debug {
        let frame_ms = f32::from_bits(PERFORMANCE_FRAME_MS_BITS.load(Ordering::Relaxed));
        lines.push(format!("Frame: {frame_ms:.2} ms"));
        lines.push(format!(
            "Screen: {}x{}",
            screen_width().round() as i32,
            screen_height().round() as i32
        ));
    }

    let font_size = 18;
    let text_width = lines
        .iter()
        .map(|line| measure_text(line, None, font_size, 1.0).width)
        .fold(0.0_f32, f32::max);
    let x = 14.0;
    let y = 112.0;
    let padding_x = 10.0;
    let padding_y = 7.0;
    let line_height = 23.0;
    let width = text_width + padding_x * 2.0;
    let height = lines.len() as f32 * line_height + padding_y * 2.0;

    draw_rectangle(
        x - 5.0,
        y - 17.0,
        width + 10.0,
        height,
        Color::new(0.0, 0.0, 0.0, 0.78),
    );
    draw_rectangle(
        x - 5.0,
        y - 17.0,
        3.0,
        height,
        Color::from_rgba(220, 35, 190, 255),
    );
    for (index, line) in lines.iter().enumerate() {
        draw_text(
            line,
            x + padding_x,
            y + index as f32 * line_height,
            font_size as f32,
            WHITE,
        );
    }
}

#[derive(Default)]
struct PerformanceOverlay {
    fps_smoothed: f32,
    displayed_fps: u32,
    fps_frame_counter: u32,
    memory_refresh: f32,
    memory_bytes: Option<u64>,
    peak_memory_bytes: u64,
    frame_ms: f32,
}

impl PerformanceOverlay {
    fn update(&mut self, elapsed: f32) {
        self.frame_ms = elapsed.max(0.0) * 1000.0;
        let current_fps = get_fps() as f32;
        if current_fps > 0.0 {
            if self.fps_smoothed <= 0.0 {
                self.fps_smoothed = current_fps;
            } else {
                let blend = 1.0 - (-elapsed.max(0.0) * 8.0).exp();
                self.fps_smoothed += (current_fps - self.fps_smoothed) * blend;
            }
        }

        let fps_rate = PERFORMANCE_FPS_RATE.load(Ordering::Relaxed).max(1);
        self.fps_frame_counter = self.fps_frame_counter.saturating_add(1);
        if self.fps_frame_counter >= fps_rate {
            self.fps_frame_counter = 0;
            self.displayed_fps = self.fps_smoothed.round() as u32;
        }

        self.memory_refresh -= elapsed.max(0.0);
        if self.memory_refresh <= 0.0 {
            self.memory_bytes = process_memory_bytes();
            if let Some(bytes) = self.memory_bytes {
                self.peak_memory_bytes = self.peak_memory_bytes.max(bytes);
            }
            self.memory_refresh = 0.5;
        }
    }

    fn draw(&self, prefs: &ClientPrefsData) {
        let frame_limit = if prefs.unlimitedFPS {
            0
        } else {
            prefs.framerate.clamp(60, 240) as u32
        };
        PERFORMANCE_FRAME_LIMIT_FPS.store(frame_limit, Ordering::Relaxed);
        PERFORMANCE_SHOW_FPS.store(prefs.showFPS, Ordering::Relaxed);
        PERFORMANCE_SHOW_MEMORY.store(prefs.showMemory, Ordering::Relaxed);
        PERFORMANCE_SHOW_MAX_MEMORY.store(prefs.showMaxRam, Ordering::Relaxed);
        PERFORMANCE_SHOW_DEBUG.store(prefs.debugInfo, Ordering::Relaxed);
        PERFORMANCE_FPS_RATE.store(prefs.fpsRate.clamp(1, 1000) as u32, Ordering::Relaxed);
        PERFORMANCE_FPS.store(self.displayed_fps, Ordering::Relaxed);
        PERFORMANCE_FRAME_MS_BITS.store(self.frame_ms.to_bits(), Ordering::Relaxed);
        if let Some(bytes) = self.memory_bytes {
            PERFORMANCE_MEMORY_BYTES.store(bytes, Ordering::Relaxed);
            PERFORMANCE_HAS_MEMORY.store(true, Ordering::Relaxed);
        } else {
            PERFORMANCE_HAS_MEMORY.store(false, Ordering::Relaxed);
        }
        PERFORMANCE_PEAK_MEMORY_BYTES.store(self.peak_memory_bytes, Ordering::Relaxed);
        draw_performance_overlay_global();
    }
}

#[cfg(target_os = "windows")]
fn process_memory_bytes() -> Option<u64> {
    use std::ffi::c_void;

    #[repr(C)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }

    #[link(name = "Psapi")]
    unsafe extern "system" {
        fn GetProcessMemoryInfo(
            process: *mut c_void,
            counters: *mut ProcessMemoryCounters,
            size: u32,
        ) -> i32;
    }

    #[link(name = "Kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
    }

    let mut counters = ProcessMemoryCounters {
        cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
        page_fault_count: 0,
        peak_working_set_size: 0,
        working_set_size: 0,
        quota_peak_paged_pool_usage: 0,
        quota_paged_pool_usage: 0,
        quota_peak_non_paged_pool_usage: 0,
        quota_non_paged_pool_usage: 0,
        pagefile_usage: 0,
        peak_pagefile_usage: 0,
    };
    let size = counters.cb;
    let success = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) };
    (success != 0).then_some(counters.working_set_size as u64)
}

#[cfg(not(target_os = "windows"))]
fn process_memory_bytes() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let resident_kb = status
        .lines()
        .find(|line| line.starts_with("VmRSS:"))?
        .split_whitespace()
        .nth(1)?
        .parse::<u64>()
        .ok()?;
    Some(resident_kb * 1024)
}

#[cfg(target_os = "windows")]
#[link(name = "winmm")]
unsafe extern "system" {
    fn timeBeginPeriod(period: u32) -> u32;
    fn timeEndPeriod(period: u32) -> u32;
}

struct StartupAssets {
    play_state: PlayState,
    loading_screen: LoadingScreen,
    pause_menu_assets: Option<PauseMenuAssets>,
    #[cfg(feature = "mobile-controls")]
    mobile_controls: MobileControlsRuntime,
}

struct TimerResolutionGuard {
    enabled: bool,
}

impl TimerResolutionGuard {
    fn new() -> Self {
        #[cfg(target_os = "windows")]
        let enabled = unsafe { timeBeginPeriod(1) == 0 };
        #[cfg(not(target_os = "windows"))]
        let enabled = false;
        Self { enabled }
    }
}

impl Drop for TimerResolutionGuard {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        if self.enabled {
            unsafe {
                let _ = timeEndPeriod(1);
            }
        }
    }
}

fn restart_game_process() -> std::io::Result<()> {
    let executable = std::env::current_exe()?;
    let arguments = std::env::args_os().skip(1).collect::<Vec<_>>();
    Command::new(executable).args(arguments).spawn().map(|_| ())
}

#[macroquad::main(window_conf)]
async fn main() {
    // Load Psych-compatible mods from the folder beside this executable
    // before any game textures, fonts, charts or audio are initialized.
    let mods = backend::mod_support::initialize();
    println!("Mods: {}", mods.status_line());

    let launch_options = match cli::LaunchOptions::parse(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("Error de linea de comandos: {error}");
            eprintln!();
            eprintln!("{}", cli::HELP);
            std::process::exit(2);
        }
    };
    if launch_options.help {
        println!("{}", cli::HELP);
        return;
    }

    // Request 1 ms timer granularity so the custom 120/144/240 FPS limiter
    // does not inherit Windows' coarse default Sleep resolution.
    let _timer_resolution = TimerResolutionGuard::new();

    let mut startup_prefs = ClientPrefsData::load();
    launch_options.apply_to_prefs(&mut startup_prefs);
    if launch_options.exit_after_render && !startup_prefs.ffmpegMode {
        eprintln!(
            "Error: --exit-after-render requiere Classic Rendering Mode. Agrega --render o --render-folder."
        );
        std::process::exit(2);
    }
    let antialiasing = startup_prefs.antialiasing;
    let startup_menu_song = startup_prefs.daMenuMusic.clone();
    let mut layout_editor = LayoutEditor::load();
    let mut f2_was_down = false;

    // Load title textures/audio in a coroutine too. Draw a simple first-frame
    // loading prompt while Macroquad prepares the title atlas resources.
    let title_coroutine = macroquad::experimental::coroutines::start_coroutine(async move {
        let title = TitleScreen::load(antialiasing, &startup_menu_song).await;
        let music = MenuMusic::load(&startup_menu_song).await;
        (title, music)
    });
    while !title_coroutine.is_done() {
        set_canvas_camera();
        clear_background(BLACK);
        let loading_text = "LOADING...";
        let size = 40;
        let width = measure_text(loading_text, None, size, 1.0).width;
        draw_text(
            loading_text,
            (canvas::CANVAS_WIDTH - width) * 0.5,
            canvas::CANVAS_HEIGHT * 0.5,
            size as f32,
            WHITE,
        );
        pace_frame();
        next_frame().await;
    }
    let (title, mut menu_music) = title_coroutine
        .retrieve()
        .expect("title coroutine must finish with loaded title assets");
    let mut title_screen = Some(title);

    // Heavy gameplay initialization runs as a Macroquad coroutine. The title
    // keeps animating and responding while PlayState loads its textures/audio.
    let startup_coroutine = macroquad::experimental::coroutines::start_coroutine(async move {
        let mut play_state = PlayState::new("No song selected", 0.0, "bf", "dad").await;
        play_state.ClientPrefs.data = startup_prefs;
        play_state.applyClientPrefs();

        let loading_screen = LoadingScreen::load().await;
        #[cfg(feature = "mobile-controls")]
        let mobile_controls = MobileControlsRuntime::load().await;

        let pause_menu_assets =
            match PauseMenuAssets::load(&play_state.ClientPrefs.data.pauseMusic).await {
                Ok(assets) => Some(assets),
                Err(error) => {
                    play_state.loadStatus = format!("Pause menu assets unavailable: {error}");
                    None
                }
            };

        StartupAssets {
            play_state,
            loading_screen,
            pause_menu_assets,
            #[cfg(feature = "mobile-controls")]
            mobile_controls,
        }
    });

    let mut title_confirmed_during_loading = false;
    while !startup_coroutine.is_done() {
        let elapsed = get_frame_time();
        update_layout_editor_hotkey(&mut layout_editor, &mut f2_was_down);

        if let Some(title) = title_screen.as_mut() {
            if layout_editor.active {
                layout_editor.update(&title.editor_items(), elapsed);
            } else if !title_confirmed_during_loading
                && title.update(elapsed, states::input::ControlInputFrame::default())
            {
                title_confirmed_during_loading = true;
            }
        }
        if title_screen
            .as_ref()
            .is_some_and(TitleScreen::intro_has_started)
        {
            menu_music.start();
        }

        set_canvas_camera();
        if title_confirmed_during_loading {
            clear_background(BLACK);
            let loading_text = "LOADING...";
            let size = 40;
            let width = measure_text(loading_text, None, size, 1.0).width;
            draw_text(
                loading_text,
                (canvas::CANVAS_WIDTH - width) * 0.5,
                canvas::CANVAS_HEIGHT * 0.5,
                size as f32,
                WHITE,
            );
        } else if let Some(title) = title_screen.as_ref() {
            title.draw(&layout_editor);
            layout_editor.draw_overlay(&title.editor_items());
        }
        pace_frame();
        next_frame().await;
    }

    let startup = startup_coroutine
        .retrieve()
        .expect("startup coroutine must finish with initialized game assets");
    let mut play_state = startup.play_state;
    let mut loading_screen = startup.loading_screen;
    let mut pause_menu_assets = startup.pause_menu_assets;
    #[cfg(feature = "mobile-controls")]
    let mut mobile_controls = startup.mobile_controls;

    let mut freeplay = FreeplayState::unloaded();
    let mut freeplay_loaded = false;
    let mut main_menu: Option<MainMenuState> = if title_confirmed_during_loading {
        title_screen = None;
        Some(MainMenuState::load(play_state.ClientPrefs.data.antialiasing).await)
    } else {
        None
    };
    // A confirmation entered during startup still gets the same Main Menu reveal.
    if let Some(menu) = main_menu.as_ref() {
        transition_main_menu(menu, &mut loading_screen, WipeDirection::Reveal).await;
    }
    let mut in_freeplay = false;
    let mut online_menu: Option<OnlineMenu> = None;
    let mut mods_menu: Option<ModsMenuState> = None;
    let mut character_select_return_to_online = false;
    let mut online_selecting_song = false;
    let mut pending_online_mod_confirmation: Option<OnlineSong> = None;
    let mut online_mod_confirm_yes = true;
    let mut online_game_active = false;
    let mut online_previous_gameplay_prefs: Option<OnlineGameplayPrefsSnapshot> = None;
    let mut last_online_sync = Instant::now();
    let mut pause_menu: Option<PauseMenu> = None;
    let mut game_over: Option<GameOverState> = None;
    let mut results_screen: Option<ResultsScreen> = None;
    let mut options_menu: Option<OptionsMenu> = None;
    let mut character_select: Option<CharacterSelectState> = None;
    #[cfg(feature = "mobile-controls")]
    let mut mobile_editor: Option<MobileControlsEditor> = None;
    let mut options_return_to_game = false;
    let mut options_return_to_main_menu = false;
    let mut performance_overlay = PerformanceOverlay::default();
    let mut legacy_renderer = LegacyGameRenderer::default();
    let mut rendering_done: Option<RenderingDoneState> = None;
    let mut folder_batch: Option<FolderRenderBatch> = None;
    let mut pending_folder_batch: Option<FolderRenderBatch> = None;
    let mut gamepad_input = GamepadInput::default();
    set_master_volume(play_state.ClientPrefs.data.masterVolume);

    // `--song` and `--chart` bypass the title and Freeplay menus entirely.
    // `--song` resolves against the same catalog the menus use; `--chart`
    // loads an exact JSON file, which folder renders use for charts that are
    // not registered in a week.
    let mut cli_render_started = false;
    if launch_options.chart.is_some()
        || launch_options.song.is_some()
        || launch_options.render_folder.is_some()
    {
        menu_music.stop();
        title_screen = None;
        main_menu = None;
        if let Some(folder) = launch_options.render_folder.as_deref() {
            match render_folder::scan_chart_folder(Path::new(folder)) {
                Ok(charts) => {
                    println!("CLI: renderizando {} charts de '{}'", charts.len(), folder);
                    let mut batch =
                        FolderRenderBatch::new(charts, play_state.ClientPrefs.data.ffmpegMode);
                    if load_next_folder_chart(&mut play_state, &mut loading_screen, &mut batch)
                        .await
                        .is_none()
                    {
                        eprintln!("CLI: no se pudo cargar ningun chart de '{}'.", folder);
                        std::process::exit(2);
                    }
                    folder_batch = Some(batch);
                    transition_gameplay(
                        &mut play_state,
                        &mut loading_screen,
                        WipeDirection::Reveal,
                    )
                    .await;
                    in_freeplay = false;
                }
                Err(error) => {
                    eprintln!("Error al renderizar la carpeta: {error}");
                    std::process::exit(2);
                }
            }
        } else {
            let launch_result = if let Some(chart) = launch_options.chart.as_deref() {
                load_cli_chart(&mut play_state, &mut loading_screen, Path::new(chart))
                    .await
                    .map(|_| ())
            } else {
                let song_query = launch_options.song.as_deref().unwrap_or_default();
                load_cli_song(
                    &mut play_state,
                    &mut loading_screen,
                    song_query,
                    launch_options.difficulty.as_deref(),
                )
                .await
            };
            if let Err(error) = launch_result {
                eprintln!("Error al iniciar la cancion: {error}");
                std::process::exit(2);
            }
            transition_gameplay(&mut play_state, &mut loading_screen, WipeDirection::Reveal).await;
            in_freeplay = false;
        }
    }

    // Gameplay key callbacks need a press/release edge even for touch input,
    // which does not expose key-up events through the action map.
    let mut previous_lane_held = [false; 4];

    loop {
        gamepad_input.update();
        play_state.set_lua_gamepad_input(gamepad_input);
        let real_elapsed = get_frame_time();
        performance_overlay.update(real_elapsed);
        // JS Engine forces `elapsed = 1 / targetFPS` while rendering. Doing
        // the same here decouples the chart from the real clock, so each
        // captured screenshot represents exactly one video frame even when
        // encoding takes longer than 16 ms.
        if !play_state.songLoaded {
            legacy_renderer.stop();
        }
        let render_step = legacy_renderer
            .fixed_step_seconds()
            .filter(|_| play_state.songLoaded);
        play_state.set_render_step(render_step);
        let elapsed = render_step.unwrap_or(real_elapsed);

        // Text fields own the keyboard completely. Do not let F2 or global
        // editor shortcuts steal keystrokes while the user is typing.
        let text_input_focused = online_menu
            .as_ref()
            .is_some_and(|menu| menu.captures_text_input())
            || character_select
                .as_ref()
                .is_some_and(|selector| selector.captures_text_input());
        if text_input_focused {
            f2_was_down = is_key_down(KeyCode::F2);
        } else {
            update_layout_editor_hotkey(&mut layout_editor, &mut f2_was_down);
        }

        #[cfg(debug_assertions)]
        if let Some(results) = results_screen.as_mut() {
            results.set_layout_editor_enabled(layout_editor.active);
        }

        // The custom-control editor is a dedicated screen inside Options.
        // It edits the same preference object, so leaving it immediately
        // updates the virtual pad preview and the next gameplay frame.
        #[cfg(feature = "mobile-controls")]
        if let Some(editor) = mobile_editor.as_mut() {
            let close_editor = if let Some(menu) = options_menu.as_mut() {
                let close = editor.update(&mut menu.data);
                set_canvas_camera();
                editor.draw(&menu.data);
                performance_overlay.draw(&menu.data);
                close
            } else {
                let close = editor.update(&mut play_state.ClientPrefs.data);
                set_canvas_camera();
                editor.draw(&play_state.ClientPrefs.data);
                performance_overlay.draw(&play_state.ClientPrefs.data);
                close
            };
            pace_frame();
            next_frame().await;
            if close_editor {
                mobile_editor = None;
            }
            continue;
        }

        #[cfg(feature = "mobile-controls")]
        let mut mobile_input = if results_screen.is_some() {
            // Results accepts any fresh touch/click on the game canvas.
            mobile_controls.sample_results_menu()
        } else if title_screen.is_some()
            || main_menu.is_some()
            || options_menu.is_some()
            || character_select.is_some()
            || pause_menu.is_some()
            || game_over.is_some()
            || rendering_done.is_some()
        {
            // Title, Main Menu and other menus share fixed navigation controls.
            mobile_controls.sample_standard_menu()
        } else if in_freeplay {
            mobile_controls.sample_freeplay_menu(freeplay.is_previewing())
        } else {
            mobile_controls.sample(&play_state.ClientPrefs.data)
        };
        #[cfg(not(feature = "mobile-controls"))]
        let mut mobile_input = ControlInputFrame::default();
        if text_input_focused {
            mobile_input = Default::default();
        }

        // Psych's global volume shortcuts remain active in every state,
        // except while the Controls screen is capturing a new binding.
        let suppress_volume_shortcuts = text_input_focused
            || options_menu
                .as_ref()
                .is_some_and(OptionsMenu::suppress_volume_shortcuts);
        let volume_preferences_are_in_options = options_menu.is_some();
        {
            let preferences = options_menu
                .as_mut()
                .map(|menu| &mut menu.data)
                .unwrap_or(&mut play_state.ClientPrefs.data);
            let mut volume_changed = false;
            if !suppress_volume_shortcuts {
                if action_pressed(preferences, &gamepad_input, "volume_mute") {
                    preferences.masterVolume = if preferences.masterVolume <= 0.001 {
                        1.0
                    } else {
                        0.0
                    };
                    volume_changed = true;
                } else if action_pressed(preferences, &gamepad_input, "volume_up") {
                    preferences.masterVolume = (preferences.masterVolume + 0.1).min(1.0);
                    volume_changed = true;
                } else if action_pressed(preferences, &gamepad_input, "volume_down") {
                    preferences.masterVolume = (preferences.masterVolume - 0.1).max(0.0);
                    volume_changed = true;
                }
            }
            if volume_changed {
                set_master_volume(preferences.masterVolume);
                if !volume_preferences_are_in_options {
                    let _ = preferences.save();
                }
            }
        }

        // Resolve the same Psych action map for gameplay and every menu.
        // An Options screen owns a working copy until it is closed.
        let input_prefs = options_menu
            .as_ref()
            .map(|menu| &menu.data)
            .unwrap_or(&play_state.ClientPrefs.data);
        let gameplay_bindings_active = title_screen.is_none()
            && main_menu.is_none()
            && options_menu.is_none()
            && (pause_menu.is_none() || online_game_active)
            && game_over.is_none()
            && results_screen.is_none()
            && rendering_done.is_none()
            && !in_freeplay
            && !text_input_focused;
        if gameplay_bindings_active {
            let note_actions = ["note_left", "note_down", "note_up", "note_right"];
            for (lane, action) in note_actions.iter().enumerate() {
                mobile_input.lane_pressed[lane] |=
                    action_pressed(input_prefs, &gamepad_input, action);
                mobile_input.lane_held[lane] |= action_down(input_prefs, &gamepad_input, action);
            }
        }
        let mut lane_released = [false; 4];
        for lane in 0..4 {
            // A press and release that land in the same frame must still emit
            // both callbacks, like Psych's separate key-down/key-up events.
            lane_released[lane] = (previous_lane_held[lane] || mobile_input.lane_pressed[lane])
                && !mobile_input.lane_held[lane];
            previous_lane_held[lane] = mobile_input.lane_held[lane];
        }
        if !text_input_focused {
            mobile_input.ui_up_pressed = action_pressed(input_prefs, &gamepad_input, "ui_up");
            mobile_input.ui_down_pressed = action_pressed(input_prefs, &gamepad_input, "ui_down");
            mobile_input.ui_left_pressed = action_pressed(input_prefs, &gamepad_input, "ui_left");
            mobile_input.ui_right_pressed = action_pressed(input_prefs, &gamepad_input, "ui_right");
            mobile_input.ui_up_held = action_down(input_prefs, &gamepad_input, "ui_up");
            mobile_input.ui_down_held = action_down(input_prefs, &gamepad_input, "ui_down");
            mobile_input.ui_left_held = action_down(input_prefs, &gamepad_input, "ui_left");
            mobile_input.ui_right_held = action_down(input_prefs, &gamepad_input, "ui_right");
            mobile_input.accept_pressed = action_pressed(input_prefs, &gamepad_input, "accept");
            mobile_input.back_pressed = action_pressed(input_prefs, &gamepad_input, "back");
            mobile_input.pause_pressed |= action_pressed(input_prefs, &gamepad_input, "pause");
            mobile_input.reset_pressed = action_pressed(input_prefs, &gamepad_input, "reset");
        }

        // Rendering Complete owns the whole screen after a classic render.
        // Folder renders can either continue with the next chart or return to
        // Freeplay with the batch summary.
        if rendering_done.is_some() {
            let action = rendering_done
                .as_mut()
                .map(|done| done.update(elapsed, mobile_input))
                .unwrap_or(RenderingDoneAction::Wait);
            match action {
                RenderingDoneAction::Wait => {}
                RenderingDoneAction::Continue => {
                    if let Some(batch) = folder_batch.as_mut() {
                        if batch.has_next() {
                            rendering_done = None;
                            play_state.ClientPrefs.data.ffmpegMode = true;
                            play_state.applyClientPrefs();
                            play_state.stopSongAudio();
                            if load_next_folder_chart(&mut play_state, &mut loading_screen, batch)
                                .await
                                .is_some()
                            {
                                in_freeplay = false;
                                transition_gameplay(
                                    &mut play_state,
                                    &mut loading_screen,
                                    WipeDirection::Reveal,
                                )
                                .await;
                                continue;
                            }
                            let info = batch.info(true);
                            let font = play_state.hudFont.clone();
                            rendering_done = Some(
                                RenderingDoneState::batch_final(
                                    info,
                                    PathBuf::from(RENDER_OUTPUT_ROOT),
                                    font,
                                )
                                .await,
                            );
                        } else {
                            let batch = folder_batch.take().expect("folder batch");
                            restore_folder_render_prefs(&mut play_state, &batch);
                            rendering_done = None;
                            ensure_freeplay_ready(
                                &mut freeplay,
                                &mut freeplay_loaded,
                                &mut menu_music,
                            )
                            .await;
                            freeplay.status = format!(
                                "Render folder complete: {} charts, {} frames.",
                                batch.rendered, batch.total_frames
                            );
                            in_freeplay = true;
                            transition_freeplay(
                                &mut freeplay,
                                &mut loading_screen,
                                WipeDirection::Reveal,
                            )
                            .await;
                            continue;
                        }
                    } else {
                        let output = rendering_done
                            .as_ref()
                            .map(|done| done.output().clone())
                            .unwrap_or_default();
                        rendering_done = None;
                        play_state.stopSongAudio();
                        ensure_freeplay_ready(&mut freeplay, &mut freeplay_loaded, &mut menu_music)
                            .await;
                        if output.as_os_str().is_empty() {
                            freeplay.status = "Render complete.".to_string();
                        } else {
                            freeplay.status = format!("Render complete: {}", output.display());
                        }
                        in_freeplay = true;
                        transition_freeplay(
                            &mut freeplay,
                            &mut loading_screen,
                            WipeDirection::Reveal,
                        )
                        .await;
                        continue;
                    }
                }
                RenderingDoneAction::Cancel => {
                    if let Some(batch) = folder_batch.take() {
                        restore_folder_render_prefs(&mut play_state, &batch);
                        rendering_done = None;
                        ensure_freeplay_ready(&mut freeplay, &mut freeplay_loaded, &mut menu_music)
                            .await;
                        freeplay.status = if batch.rendered == 0 {
                            "Render folder cancelled.".to_string()
                        } else {
                            format!(
                                "Render folder cancelled after {} charts ({} frames).",
                                batch.rendered, batch.total_frames
                            )
                        };
                    } else {
                        rendering_done = None;
                        play_state.stopSongAudio();
                        ensure_freeplay_ready(&mut freeplay, &mut freeplay_loaded, &mut menu_music)
                            .await;
                        freeplay.status = "Render cancelled.".to_string();
                    }
                    in_freeplay = true;
                    transition_freeplay(&mut freeplay, &mut loading_screen, WipeDirection::Reveal)
                        .await;
                    continue;
                }
            }

            if let Some(done) = rendering_done.as_ref() {
                set_canvas_camera();
                done.draw();
                performance_overlay.draw(&play_state.ClientPrefs.data);
                pace_frame();
                next_frame().await;
            }
            continue;
        }

        // Results is its own screen: cover it before leaving for Freeplay.
        if let Some(results) = results_screen.as_mut() {
            let continue_to_freeplay =
                results.update(elapsed, mobile_input) || mobile_input.menu_action_a_pressed;
            if continue_to_freeplay {
                transition_results(
                    results,
                    play_state.hudFont.as_ref(),
                    &mut loading_screen,
                    WipeDirection::Cover,
                )
                .await;
                results.stop_audio();
                results_screen = None;
                if let Some(menu) = online_menu.as_mut() {
                    menu.return_to_lobby();
                    play_state.onlineRoleOpponent = false;
                    play_state.onlineOneLaneMode = false;
                    play_state.onlineOneLaneMode = false;
                    play_state.onlineOneLaneMode = false;
                    play_state.onlineOneLaneMode = false;
                    play_state.onlineOneLaneMode = false;
                    play_state.onlineOneLaneMode = false;
                    play_state.onlineMultiplayer = false /* clear online skins */;
                    play_state.onlineHostSkin = None;
                    play_state.onlineGuestSkin = None;
                    play_state.onlineHostSkinAsPlayer = false;
                    if let Some(previous) = online_previous_gameplay_prefs.take() {
                        previous.restore(&mut play_state.ClientPrefs.data);
                        let _ = play_state.ClientPrefs.data.save();
                    }
                    in_freeplay = false;
                } else {
                    // Direct CLI launches and the chart picker can reach
                    // Results without ever building the Freeplay menu.
                    if !freeplay_loaded {
                        freeplay = FreeplayState::load().await;
                        freeplay_loaded = true;
                    }
                    menu_music.start();
                    in_freeplay = true;
                    transition_freeplay(&mut freeplay, &mut loading_screen, WipeDirection::Reveal)
                        .await;
                }
            } else {
                if let Some(menu) = online_menu.as_mut() {
                    let _ = menu.poll_gameplay();
                }
                set_canvas_camera();
                results.draw(play_state.hudFont.as_ref());
                if let Some(menu) = online_menu.as_ref() {
                    menu.draw_online_results();
                }
                performance_overlay.draw(&play_state.ClientPrefs.data);
                pace_frame();
                next_frame().await;
            }
            continue;
        }

        // The title screen feeds into the two-entry Main Menu.
        if title_screen.is_some() {
            if layout_editor.active {
                if let Some(title) = title_screen.as_ref() {
                    layout_editor.update(&title.editor_items(), elapsed);
                }
            }
            let title_finished = !layout_editor.active
                && title_screen
                    .as_mut()
                    .is_some_and(|title| title.update(elapsed, mobile_input));
            if title_screen
                .as_ref()
                .is_some_and(TitleScreen::intro_has_started)
            {
                menu_music.start();
            }
            if title_finished {
                if let Some(title) = title_screen.as_ref() {
                    transition_title_screen(
                        title,
                        &layout_editor,
                        &mut loading_screen,
                        WipeDirection::Cover,
                    )
                    .await;
                }
                title_screen = None;
                main_menu =
                    Some(MainMenuState::load(play_state.ClientPrefs.data.antialiasing).await);
                if let Some(menu) = main_menu.as_ref() {
                    transition_main_menu(menu, &mut loading_screen, WipeDirection::Reveal).await;
                }
            } else {
                set_canvas_camera();
                if let Some(title) = title_screen.as_ref() {
                    title.draw(&layout_editor);
                    layout_editor.draw_overlay(&title.editor_items());
                }
                performance_overlay.draw(&play_state.ClientPrefs.data);
                pace_frame();
                next_frame().await;
                continue;
            }
        }

        if online_menu.is_some()
            && !in_freeplay
            && !online_game_active
            && character_select.is_none()
        {
            let action = match online_menu.as_mut() {
                Some(menu) => {
                    menu.update(elapsed, mobile_input, &mut play_state.ClientPrefs.data)
                        .await
                }
                None => OnlineAction::None,
            };

            match action {
                OnlineAction::None => {
                    set_canvas_camera();
                    if let Some(menu) = online_menu.as_mut() {
                        menu.sync_lobby_music().await;
                        menu.draw();
                    }
                    performance_overlay.draw(&play_state.ClientPrefs.data);
                    pace_frame();
                    next_frame().await;
                    continue;
                }
                OnlineAction::BackToMainMenu => {
                    if let Some(menu) = online_menu.as_ref() {
                        transition_online_menu(menu, &mut loading_screen, WipeDirection::Cover)
                            .await;
                    }
                    if let Some(menu) = online_menu.as_mut() {
                        menu.stop_lobby_music();
                    }
                    online_menu = None;
                    menu_music.start();
                    main_menu =
                        Some(MainMenuState::load(play_state.ClientPrefs.data.antialiasing).await);
                    if let Some(menu) = main_menu.as_ref() {
                        transition_main_menu(menu, &mut loading_screen, WipeDirection::Reveal)
                            .await;
                    }
                    continue;
                }
                OnlineAction::OpenCharacterSelect => {
                    if let Some(menu) = online_menu.as_mut() {
                        menu.stop_lobby_music();
                    }
                    character_select_return_to_online = true;
                    character_select = Some(
                        CharacterSelectState::load(
                            play_state.ClientPrefs.data.currentSkin.clone(),
                            play_state.ClientPrefs.data.antialiasing,
                            play_state.ClientPrefs.data.lowQuality,
                        )
                        .await,
                    );
                    continue;
                }
                OnlineAction::OpenSongPicker => {
                    if !freeplay_loaded {
                        freeplay = FreeplayState::load().await;
                        freeplay_loaded = true;
                    }
                    freeplay.status =
                        "Choose the song for your hosted room, then press ACCEPT.".into();
                    online_selecting_song = true;
                    in_freeplay = true;
                    transition_freeplay(&mut freeplay, &mut loading_screen, WipeDirection::Reveal)
                        .await;
                    continue;
                }
                OnlineAction::StartGame(song) => {
                    if let Some(menu) = online_menu.as_mut() {
                        menu.stop_lobby_music();
                    }
                    let chart_path =
                        std::path::PathBuf::from("save/online_session/online_chart.json");
                    if let Some(parent) = chart_path.parent() {
                        if let Err(error) = std::fs::create_dir_all(parent) {
                            if let Some(menu) = online_menu.as_mut() {
                                menu.set_status(format!(
                                    "Could not create online chart cache: {error}"
                                ));
                            }
                            continue;
                        }
                    }
                    let mut chart_contents = song.chart.clone();
                    if let Some(stage) = online_menu.as_ref().and_then(OnlineMenu::selected_stage) {
                        let mut chart_json =
                            match serde_json::from_str::<serde_json::Value>(&chart_contents) {
                                Ok(value) => value,
                                Err(error) => {
                                    if let Some(menu) = online_menu.as_mut() {
                                        menu.set_status(format!(
                                            "Could not apply the room stage: {error}"
                                        ));
                                    }
                                    continue;
                                }
                            };
                        let Some(song_data) = chart_json
                            .get_mut("song")
                            .and_then(serde_json::Value::as_object_mut)
                        else {
                            if let Some(menu) = online_menu.as_mut() {
                                menu.set_status("The received chart has no Psych song object; selected stage was not applied.");
                            }
                            continue;
                        };
                        song_data.insert(
                            "stage".to_string(),
                            serde_json::Value::String(stage.to_string()),
                        );
                        chart_contents = match serde_json::to_string(&chart_json) {
                            Ok(value) => value,
                            Err(error) => {
                                if let Some(menu) = online_menu.as_mut() {
                                    menu.set_status(format!(
                                        "Could not serialize chart stage: {error}"
                                    ));
                                }
                                continue;
                            }
                        };
                    }
                    if let Err(error) = std::fs::write(&chart_path, chart_contents.as_bytes()) {
                        if let Some(menu) = online_menu.as_mut() {
                            menu.set_status(format!("Could not write received chart: {error}"));
                        }
                        continue;
                    }

                    if online_previous_gameplay_prefs.is_none() {
                        online_previous_gameplay_prefs = Some(
                            OnlineGameplayPrefsSnapshot::capture(&play_state.ClientPrefs.data),
                        );
                    }
                    if let Some(menu) = online_menu.as_ref() {
                        let role_opponent = menu.role_opponent();
                        menu.apply_room_game_modifiers(&mut play_state.ClientPrefs.data);
                        play_state.ClientPrefs.data.opponentplay = role_opponent;
                        // Apply One Lane to both clients before chart parsing, so each
                        // peer judges the same BF or Dad note set when that mode is active.
                        play_state.onlineRoleOpponent = role_opponent;
                        play_state.onlineOneLaneMode = menu.one_lane_mode_enabled();
                        play_state.onlineMultiplayer = true;
                        play_state.onlineChartModFolder = song.mod_dir.clone();
                        play_state.onlineHostSkin = song.host_skin.clone();
                        play_state.onlineGuestSkin = song.guest_skin.clone();
                        play_state.onlineHostSkinAsPlayer = song.host_skin_as_player;
                    }

                    loading_screen.draw("SYNCING ONLINE MATCH...", 0.15);
                    pace_frame();
                    next_frame().await;
                    match play_state
                        .loadSongFromJsonWithLoading(&chart_path, &loading_screen)
                        .await
                    {
                        Ok(()) => {
                            if let Some(menu) = online_menu.as_mut() {
                                menu.set_status(format!(
                                    "Starting {} ({})...",
                                    song.song, song.difficulty
                                ));
                            }
                            play_state.onlineRoleOpponent =
                                online_menu.as_ref().is_some_and(OnlineMenu::role_opponent);
                            play_state.onlineOneLaneMode = online_menu
                                .as_ref()
                                .is_some_and(OnlineMenu::one_lane_mode_enabled);
                            play_state.onlineMultiplayer = true;
                            play_state.onlineHostSkin = song.host_skin.clone();
                            play_state.onlineGuestSkin = song.guest_skin.clone();
                            play_state.onlineHostSkinAsPlayer = song.host_skin_as_player;
                            play_state.paused = true;
                            if let Some(menu) = online_menu.as_mut() {
                                menu.mark_match_loaded();
                            }
                            online_game_active = true;
                            in_freeplay = false;
                            transition_gameplay(
                                &mut play_state,
                                &mut loading_screen,
                                WipeDirection::Reveal,
                            )
                            .await;
                            continue;
                        }
                        Err(error) => {
                            play_state.onlineRoleOpponent = false;
                            play_state.onlineMultiplayer = false;
                            play_state.onlineChartModFolder.clear();
                            play_state.onlineHostSkin = None;
                            play_state.onlineGuestSkin = None;
                            play_state.onlineHostSkinAsPlayer = false;
                            play_state.paused = false;
                            if let Some(previous) = online_previous_gameplay_prefs.take() {
                                previous.restore(&mut play_state.ClientPrefs.data);
                                let _ = play_state.ClientPrefs.data.save();
                            }
                            if let Some(menu) = online_menu.as_mut() {
                                menu.set_status(format!("Online chart load failed: {error}"));
                            }
                            continue;
                        }
                    }
                }
            }
        }

        if main_menu.is_some() {
            if layout_editor.active {
                if let Some(menu) = main_menu.as_ref() {
                    layout_editor.update(&menu.editor_items(), elapsed);
                }
            }
            let action = if layout_editor.active {
                MainMenuAction::None
            } else {
                main_menu
                    .as_mut()
                    .map(|menu| menu.update(elapsed, mobile_input, &layout_editor))
                    .unwrap_or(MainMenuAction::None)
            };

            if action == MainMenuAction::None {
                set_canvas_camera();
                if let Some(menu) = main_menu.as_ref() {
                    menu.draw(&layout_editor);
                    layout_editor.draw_overlay(&menu.editor_items());
                }
                performance_overlay.draw(&play_state.ClientPrefs.data);
                pace_frame();
                next_frame().await;
                continue;
            }

            match action {
                MainMenuAction::BackToTitle => {
                    main_menu = None;
                    let menu_song = play_state.ClientPrefs.data.daMenuMusic.clone();
                    title_screen = Some(
                        TitleScreen::load(play_state.ClientPrefs.data.antialiasing, &menu_song)
                            .await,
                    );
                    continue;
                }
                MainMenuAction::OpenFreeplay => {
                    // Cover the pink-confirmed Main Menu first, then prepare
                    // Freeplay behind the stickers before revealing it.
                    if let Some(menu) = main_menu.as_ref() {
                        transition_main_menu(menu, &mut loading_screen, WipeDirection::Cover).await;
                    }
                    // Delay the expensive song catalogue/icon loading until
                    // the player actually enters Freeplay, so Title appears fast.
                    if !freeplay_loaded {
                        freeplay = FreeplayState::load().await;
                        freeplay_loaded = true;
                    }
                    main_menu = None;
                    in_freeplay = true;
                    transition_freeplay(&mut freeplay, &mut loading_screen, WipeDirection::Reveal)
                        .await;
                    continue;
                }
                MainMenuAction::OpenOnline => {
                    menu_music.stop();
                    if let Some(menu) = main_menu.as_ref() {
                        transition_main_menu(menu, &mut loading_screen, WipeDirection::Cover).await;
                    }
                    main_menu = None;
                    online_menu = Some(OnlineMenu::load(&play_state.ClientPrefs.data).await);
                    if let Some(menu) = online_menu.as_ref() {
                        transition_online_menu(menu, &mut loading_screen, WipeDirection::Reveal)
                            .await;
                    }
                    continue;
                }
                MainMenuAction::OpenMods => {
                    if let Some(menu) = main_menu.as_ref() {
                        transition_main_menu(menu, &mut loading_screen, WipeDirection::Cover).await;
                    }
                    main_menu = None;
                    mods_menu =
                        Some(ModsMenuState::load(play_state.ClientPrefs.data.antialiasing).await);
                    if let Some(menu) = mods_menu.as_ref() {
                        transition_mods_menu(menu, &mut loading_screen, WipeDirection::Reveal)
                            .await;
                    }
                    continue;
                }
                MainMenuAction::OpenOptions => {
                    // Sticker entry covers the Main Menu before Options is
                    // created; the existing Reveal remains the exit side.
                    if let Some(menu) = main_menu.as_ref() {
                        transition_main_menu(menu, &mut loading_screen, WipeDirection::Cover).await;
                    }
                    main_menu = None;
                    options_return_to_main_menu = true;
                    options_return_to_game = false;
                    options_menu = Some(
                        OptionsMenu::load(play_state.ClientPrefs.data.clone(), OptionsEntry::Main)
                            .await,
                    );
                    if let Some(menu) = options_menu.as_ref() {
                        transition_options_menu(menu, &mut loading_screen, WipeDirection::Reveal)
                            .await;
                    }
                    continue;
                }
                MainMenuAction::None => {}
            }
        }

        if let Some(menu) = mods_menu.as_mut() {
            let action = menu.update(elapsed, mobile_input);
            if action == ModsMenuAction::None {
                set_canvas_camera();
                menu.draw();
                performance_overlay.draw(&play_state.ClientPrefs.data);
                pace_frame();
                next_frame().await;
                continue;
            }

            match action {
                ModsMenuAction::Reload => {
                    if let Some(menu) = mods_menu.as_mut() {
                        menu.reload().await;
                    }
                    continue;
                }
                ModsMenuAction::Restart => match restart_game_process() {
                    Ok(()) => return,
                    Err(error) => {
                        if let Some(menu) = mods_menu.as_mut() {
                            menu.set_restart_error(format!("RESTART FAILED: {error}"));
                        }
                        continue;
                    }
                },
                ModsMenuAction::Back => {
                    if let Some(menu) = mods_menu.as_ref() {
                        transition_mods_menu(menu, &mut loading_screen, WipeDirection::Cover).await;
                    }
                    mods_menu = None;

                    // Match the Online mod-install flow: rebuild the runtime
                    // mod manager from modsList.txt when leaving Mods. This
                    // applies enabled flags and priority to all later states.
                    backend::mod_support::reload_manager();

                    // Freeplay keeps its catalogue cached between visits.
                    // Drop it so the next entry discovers the newly enabled
                    // modpacks and no disabled pack's songs remain listed.
                    freeplay = FreeplayState::unloaded();
                    freeplay_loaded = false;

                    main_menu =
                        Some(MainMenuState::load(play_state.ClientPrefs.data.antialiasing).await);
                    if let Some(menu) = main_menu.as_ref() {
                        transition_main_menu(menu, &mut loading_screen, WipeDirection::Reveal)
                            .await;
                    }
                    continue;
                }
                ModsMenuAction::None => {}
            }
        }

        // Psych GameOverSubstate: keep the stage alive, replace BF with bf-dead,
        // run firstDeath -> deathLoop, then accept/retry or back/Freeplay.
        if let Some(game_over_state) = game_over.as_mut() {
            let mut edit_items = gameplay_layout_items();
            edit_items.push(LayoutItem {
                id: "gameover.hint".into(),
                label: "Game Over controls".into(),
                rect: Rect::new(12.0, 8.0, 560.0, 40.0),
            });
            if layout_editor.active {
                layout_editor.update(&edit_items, elapsed);
            }
            let action = if layout_editor.active {
                GameOverAction::None
            } else {
                game_over_state.update(elapsed, mobile_input)
            };
            clear_background(Color::from_rgba(0, 0, 0, 255));
            let old_world = apply_world_layout(&mut play_state, &layout_editor, "gameplay.world");
            play_state.draw_game_over_world(&game_over_state.boyfriend);
            restore_world_layout(&mut play_state, old_world);
            set_canvas_camera();
            let hint = layout_editor.rect("gameover.hint", Rect::new(12.0, 8.0, 560.0, 40.0));
            let hint_scale = layout_editor.scale("gameover.hint");
            draw_text_ex(
                "ENTER: RETRY    ESC: FREEPLAY",
                hint.x,
                hint.y + 20.0 * hint_scale,
                TextParams {
                    font_size: (15.0 * hint_scale) as u16,
                    color: LIGHTGRAY,
                    ..Default::default()
                },
            );
            layout_editor.draw_overlay(&edit_items);
            #[cfg(feature = "mobile-controls")]
            mobile_controls.draw_standard_menu(&play_state.ClientPrefs.data);
            performance_overlay.draw(&play_state.ClientPrefs.data);
            pace_frame();
            next_frame().await;

            match action {
                GameOverAction::ExitToFreeplay => {
                    play_state.confirm_game_over(false);
                    game_over.take();
                    if online_game_active {
                        online_menu = None;
                        play_state.onlineRoleOpponent = false;
                        play_state.onlineMultiplayer = false /* clear online skins */;
                        play_state.onlineHostSkin = None;
                        play_state.onlineGuestSkin = None;
                        play_state.onlineHostSkinAsPlayer = false;
                        online_game_active = false;
                        if let Some(previous) = online_previous_gameplay_prefs.take() {
                            previous.restore(&mut play_state.ClientPrefs.data);
                            let _ = play_state.ClientPrefs.data.save();
                        }
                    }
                    transition_gameplay(&mut play_state, &mut loading_screen, WipeDirection::Cover)
                        .await;
                    play_state.stopSongAudio();
                    menu_music.start();
                    // Online Exit Match can be the guest's first visit to Freeplay.
                    // Freeplay is lazy-loaded on the main-menu route, so initialize
                    // it here too before revealing the state.
                    if !freeplay_loaded {
                        freeplay = FreeplayState::load().await;
                        freeplay_loaded = true;
                    }
                    in_freeplay = true;
                    transition_freeplay(&mut freeplay, &mut loading_screen, WipeDirection::Reveal)
                        .await;
                }
                GameOverAction::RetrySong => {
                    play_state.confirm_game_over(true);
                    game_over.take();
                    if online_game_active {
                        // A one-sided retry cannot be synchronized, so leave
                        // the room before restarting this chart locally.
                        online_menu = None;
                        play_state.onlineRoleOpponent = false;
                        play_state.onlineMultiplayer = false /* clear online skins */;
                        play_state.onlineHostSkin = None;
                        play_state.onlineGuestSkin = None;
                        play_state.onlineHostSkinAsPlayer = false;
                        online_game_active = false;
                        if let Some(previous) = online_previous_gameplay_prefs.take() {
                            previous.restore(&mut play_state.ClientPrefs.data);
                            let _ = play_state.ClientPrefs.data.save();
                        }
                    }
                    if let Some(chart_path) = play_state.chartPath.clone() {
                        transition_gameplay(
                            &mut play_state,
                            &mut loading_screen,
                            WipeDirection::Cover,
                        )
                        .await;
                        play_state.stopSongAudio();
                        loading_screen.draw("RESTARTING SONG...", 0.05);
                        pace_frame();
                        next_frame().await;

                        match play_state
                            .loadSongFromJsonWithLoading(&chart_path, &loading_screen)
                            .await
                        {
                            Ok(()) => {
                                loading_screen.draw("READY!", 1.0);
                                pace_frame();
                                next_frame().await;
                                in_freeplay = false;
                                transition_gameplay(
                                    &mut play_state,
                                    &mut loading_screen,
                                    WipeDirection::Reveal,
                                )
                                .await;
                            }
                            Err(error) => {
                                freeplay.status = format!("Retry failed: {error}");
                                menu_music.start();
                                in_freeplay = true;
                                transition_freeplay(
                                    &mut freeplay,
                                    &mut loading_screen,
                                    WipeDirection::Reveal,
                                )
                                .await;
                            }
                        }
                    } else {
                        transition_gameplay(
                            &mut play_state,
                            &mut loading_screen,
                            WipeDirection::Cover,
                        )
                        .await;
                        play_state.stopSongAudio();
                        freeplay.status = "Could not restart: chart path is unavailable".into();
                        menu_music.start();
                        in_freeplay = true;
                        transition_freeplay(
                            &mut freeplay,
                            &mut loading_screen,
                            WipeDirection::Reveal,
                        )
                        .await;
                    }
                }
                GameOverAction::None => {}
            }
            continue;
        }

        if let Some(menu) = options_menu.as_mut() {
            let gameplay_changers_overlay = menu.is_overlay();
            if layout_editor.active {
                layout_editor.update(&menu.editor_items(), elapsed);
            } else {
                menu.update(elapsed, mobile_input, &gamepad_input);
            }
            #[cfg(not(target_os = "android"))]
            if menu.take_render_folder_request() {
                if let Some(root) = render_folder::pick_folder() {
                    match render_folder::scan_chart_folder(&root) {
                        Ok(charts) => {
                            pending_folder_batch =
                                Some(FolderRenderBatch::new(charts, menu.data.ffmpegMode));
                            menu.close();
                        }
                        Err(error) => {
                            rfd::MessageDialog::new()
                                .set_level(rfd::MessageLevel::Warning)
                                .set_title("Render Song Folder")
                                .set_description(&error)
                                .show();
                        }
                    }
                }
            }
            #[cfg(feature = "mobile-controls")]
            let launch_mobile_editor = menu.take_mobile_editor_request();
            set_canvas_camera();
            if gameplay_changers_overlay {
                if options_return_to_game {
                    clear_background(Color::from_rgba(18, 18, 24, 255));
                    play_state.prepare_camera_render_targets();
                    play_state.draw_game_world();
                    let old_hud_back =
                        apply_hud_layout(&mut play_state, &layout_editor, "gameplay.hud");
                    play_state.draw_hud_behind_notes();
                    restore_hud_layout(&mut play_state, old_hud_back);
                    play_state.draw_notes();
                    let old_hud = apply_hud_layout(&mut play_state, &layout_editor, "gameplay.hud");
                    play_state.draw_hud();
                    restore_hud_layout(&mut play_state, old_hud);
                    play_state.draw_camera_postprocessing();
                } else {
                    freeplay.draw(0.0, &layout_editor);
                }
            }
            menu.draw(&layout_editor);
            layout_editor.draw_overlay(&menu.editor_items());
            #[cfg(feature = "mobile-controls")]
            mobile_controls.draw_standard_menu(&menu.data);
            set_canvas_camera();
            performance_overlay.draw(&menu.data);
            pace_frame();
            next_frame().await;

            #[cfg(feature = "mobile-controls")]
            if launch_mobile_editor {
                mobile_editor = Some(MobileControlsEditor::load().await);
            }

            if !menu.is_open() {
                let updated_preferences = menu.data.clone();
                play_state.ClientPrefs.data = updated_preferences;
                play_state.applyClientPrefs();
                menu_music
                    .set_song(&play_state.ClientPrefs.data.daMenuMusic)
                    .await;
                if let Err(error) = play_state.ClientPrefs.data.save() {
                    freeplay.status = error;
                }
                pause_menu_assets =
                    match PauseMenuAssets::load(&play_state.ClientPrefs.data.pauseMusic).await {
                        Ok(assets) => Some(assets),
                        Err(error) => {
                            freeplay.status = format!("Pause menu assets unavailable: {error}");
                            None
                        }
                    };
                if pending_folder_batch.is_some() {
                    transition_options_menu(menu, &mut loading_screen, WipeDirection::Cover).await;
                } else if options_return_to_main_menu {
                    transition_options_menu(menu, &mut loading_screen, WipeDirection::Cover).await;
                } else if options_return_to_game {
                    if let Some(chart_path) = play_state.chartPath.clone() {
                        transition_options_menu(menu, &mut loading_screen, WipeDirection::Cover)
                            .await;
                        play_state.stopSongAudio();
                        loading_screen.draw("RESTARTING SONG...", 0.05);
                        pace_frame();
                        next_frame().await;

                        match play_state
                            .loadSongFromJsonWithLoading(&chart_path, &loading_screen)
                            .await
                        {
                            Ok(()) => {
                                loading_screen.draw("READY!", 1.0);
                                pace_frame();
                                next_frame().await;
                                in_freeplay = false;
                                transition_gameplay(
                                    &mut play_state,
                                    &mut loading_screen,
                                    WipeDirection::Reveal,
                                )
                                .await;
                            }
                            Err(error) => {
                                freeplay.status = format!("Options return restart failed: {error}");
                                menu_music.start();
                                in_freeplay = true;
                                transition_freeplay(
                                    &mut freeplay,
                                    &mut loading_screen,
                                    WipeDirection::Reveal,
                                )
                                .await;
                            }
                        }
                    } else {
                        transition_options_menu(menu, &mut loading_screen, WipeDirection::Cover)
                            .await;
                        freeplay.status =
                            "Could not restart after Options: chart path is unavailable".into();
                        play_state.paused = false;
                        play_state.notify_game_resumed();
                        play_state.resumeSongAudio();
                        if let Some(video) = play_state.videoPlayer.as_mut() {
                            video.resume();
                        }
                        transition_gameplay(
                            &mut play_state,
                            &mut loading_screen,
                            WipeDirection::Reveal,
                        )
                        .await;
                    }
                    options_return_to_game = false;
                } else if !menu.is_overlay() {
                    transition_options_menu(menu, &mut loading_screen, WipeDirection::Cover).await;
                    transition_freeplay(&mut freeplay, &mut loading_screen, WipeDirection::Reveal)
                        .await;
                }

                options_menu = None;
                if let Some(mut batch) = pending_folder_batch.take() {
                    options_return_to_main_menu = false;
                    options_return_to_game = false;
                    pause_menu = None;
                    game_over = None;
                    in_freeplay = false;
                    legacy_renderer.stop();
                    play_state.stopSongAudio();
                    play_state.ClientPrefs.data.ffmpegMode = true;
                    play_state.applyClientPrefs();
                    let loaded =
                        load_next_folder_chart(&mut play_state, &mut loading_screen, &mut batch)
                            .await
                            .is_some();
                    if loaded {
                        transition_gameplay(
                            &mut play_state,
                            &mut loading_screen,
                            WipeDirection::Reveal,
                        )
                        .await;
                    } else {
                        let info = batch.info(true);
                        let font = play_state.hudFont.clone();
                        rendering_done = Some(
                            RenderingDoneState::batch_final(
                                info,
                                PathBuf::from(RENDER_OUTPUT_ROOT),
                                font,
                            )
                            .await,
                        );
                    }
                    folder_batch = Some(batch);
                    continue;
                }
                if options_return_to_main_menu {
                    options_return_to_main_menu = false;
                    main_menu =
                        Some(MainMenuState::load(play_state.ClientPrefs.data.antialiasing).await);
                    if let Some(menu) = main_menu.as_ref() {
                        transition_main_menu(menu, &mut loading_screen, WipeDirection::Reveal)
                            .await;
                    }
                }
            }
            continue;
        }

        if let Some(selector) = character_select.as_mut() {
            let action = selector
                .update(
                    elapsed,
                    layout_editor.active,
                    mobile_input,
                    &gamepad_input,
                    &mut play_state.ClientPrefs.data,
                )
                .await;
            let editor_items = selector.editor_items();
            layout_editor.update(&editor_items, elapsed);
            set_canvas_camera();
            selector.draw(&layout_editor, &play_state.ClientPrefs.data);
            layout_editor.draw_overlay(&selector.editor_items());
            performance_overlay.draw(&play_state.ClientPrefs.data);
            pace_frame();
            next_frame().await;

            match action {
                CharacterSelectAction::Equip(skin, offsets_as_player) => {
                    play_state.ClientPrefs.data.currentSkin = skin.clone();
                    play_state.ClientPrefs.data.currentSkinAsPlayer =
                        offsets_as_player && skin.is_some();
                    let save_error = play_state.ClientPrefs.data.save().err();
                    if character_select_return_to_online {
                        character_select = None;
                        character_select_return_to_online = false;
                        if let Some(menu) = online_menu.as_mut() {
                            menu.update_equipped_skin(&play_state.ClientPrefs.data);
                            if let Some(error) = save_error {
                                menu.set_status(format!("No se pudo guardar la skin: {error}"));
                            } else if let Some(skin) = skin.as_ref() {
                                menu.set_status(format!("Skin seleccionada: {}", skin[0]));
                            } else {
                                menu.set_status("Skin eliminada: NONE");
                            }
                            menu.sync_lobby_music().await;
                        }
                    } else {
                        if let Some(error) = save_error {
                            freeplay.status = error;
                        } else if let Some(skin) = skin {
                            freeplay.status = format!("Equipped character: {}", skin[0]);
                        } else {
                            freeplay.status = "Character cleared: NONE".to_string();
                        }
                        character_select = None;
                        menu_music.start();
                    }
                }
                CharacterSelectAction::Back => {
                    character_select = None;
                    if character_select_return_to_online {
                        character_select_return_to_online = false;
                        if let Some(menu) = online_menu.as_mut() {
                            menu.sync_lobby_music().await;
                        }
                    } else {
                        menu_music.start();
                    }
                }
                CharacterSelectAction::None => {}
            }
            continue;
        }
        if in_freeplay {
            if let Some(_) = pending_online_mod_confirmation.as_ref() {
                if !layout_editor.active {
                    if mobile_input.ui_left_pressed || mobile_input.ui_right_pressed {
                        online_mod_confirm_yes = !online_mod_confirm_yes;
                    }
                    let (mouse_x, mouse_y) = mouse_position();
                    let mouse_clicked = is_mouse_button_pressed(MouseButton::Left);
                    let clicked_yes = mouse_clicked
                        && (420.0..=600.0).contains(&mouse_x)
                        && (520.0..=596.0).contains(&mouse_y);
                    let clicked_no = mouse_clicked
                        && (680.0..=860.0).contains(&mouse_x)
                        && (520.0..=596.0).contains(&mouse_y);
                    if clicked_yes {
                        online_mod_confirm_yes = true;
                    }
                    if clicked_no {
                        online_mod_confirm_yes = false;
                    }
                    let cancel = mobile_input.back_pressed || is_key_pressed(KeyCode::Escape);
                    let confirm = mobile_input.accept_pressed
                        || mobile_input.menu_action_a_pressed
                        || mobile_input.space_pressed
                        || is_key_pressed(KeyCode::Enter)
                        || clicked_yes
                        || clicked_no;
                    if cancel || (confirm && !online_mod_confirm_yes) {
                        pending_online_mod_confirmation = None;
                        freeplay.status =
                            "Mod transmission cancelled. Song was not selected.".into();
                    } else if confirm && online_mod_confirm_yes {
                        if let Some(song) = pending_online_mod_confirmation.take() {
                            transition_freeplay(
                                &mut freeplay,
                                &mut loading_screen,
                                WipeDirection::Cover,
                            )
                            .await;
                            match online_menu
                                .as_mut()
                                .map(|menu| menu.begin_mod_transfer(song))
                            {
                                Some(Ok(())) => {
                                    online_selecting_song = false;
                                    in_freeplay = false;
                                }
                                Some(Err(error)) => {
                                    freeplay.status = format!("Could not transmit mod: {error}");
                                }
                                None => {
                                    freeplay.status = "Online room is no longer available.".into()
                                }
                            }
                        }
                    }
                }
                if in_freeplay {
                    set_canvas_camera();
                    freeplay.draw(elapsed, &layout_editor);
                    freeplay.draw_mod_transmit_prompt(online_mod_confirm_yes);
                    layout_editor.draw_overlay(&freeplay.editor_items());
                    #[cfg(feature = "mobile-controls")]
                    mobile_controls.draw_freeplay_menu(&play_state.ClientPrefs.data, false);
                    performance_overlay.draw(&play_state.ClientPrefs.data);
                    pace_frame();
                    next_frame().await;
                    continue;
                } else {
                    continue;
                }
            }
            if layout_editor.active {
                layout_editor.update(&freeplay.editor_items(), elapsed);
            }
            if !layout_editor.active {
                let mut freeplay_input = mobile_input;
                // Backspace is also a configurable Back binding. While the
                // online picker is active, keep it available for text editing.
                if online_selecting_song && is_key_down(KeyCode::Backspace) {
                    freeplay_input.back_pressed = false;
                }
                match freeplay.handle_input(elapsed, freeplay_input) {
                    FreeplayAction::Launch => {
                        if online_selecting_song {
                            if let Some(path) = freeplay.selected_chart_path() {
                                let song_key = freeplay
                                    .selected_song()
                                    .map(|song| song.key.clone())
                                    .unwrap_or_default();
                                let mod_dir = freeplay
                                    .selected_song()
                                    .map(|song| song.mod_dir.clone())
                                    .unwrap_or_default();
                                freeplay.stop_preview();
                                match std::fs::read_to_string(&path) {
                                    Ok(chart) => {
                                        let parsed =
                                            serde_json::from_str::<serde_json::Value>(&chart)
                                                .unwrap_or(serde_json::Value::Null);
                                        let chart_song = parsed.get("song").unwrap_or(&parsed);
                                        let song_name = chart_song
                                            .get("song")
                                            .and_then(serde_json::Value::as_str)
                                            .or_else(|| {
                                                freeplay
                                                    .selected_song()
                                                    .map(|song| song.name.as_str())
                                            })
                                            .unwrap_or("Online Song")
                                            .to_string();
                                        let difficulty = freeplay
                                            .selected_difficulty()
                                            .map(|difficulty| difficulty.name.clone())
                                            .unwrap_or_else(|| "Normal".into());
                                        let stage = chart_song
                                            .get("stage")
                                            .and_then(serde_json::Value::as_str)
                                            .unwrap_or("stage")
                                            .to_string();
                                        let online_song = OnlineSong {
                                            song: song_name,
                                            chart,
                                            difficulty,
                                            stage,
                                            song_key,
                                            mod_dir: mod_dir.clone(),
                                            host_skin: None,
                                            guest_skin: None,
                                            host_skin_as_player: false,
                                        };
                                        if !mod_dir.is_empty() {
                                            pending_online_mod_confirmation = Some(online_song);
                                            online_mod_confirm_yes = true;
                                            freeplay.status = format!(
                                                "This song requires transmitting mod: {mod_dir}"
                                            );
                                        } else {
                                            transition_freeplay(
                                                &mut freeplay,
                                                &mut loading_screen,
                                                WipeDirection::Cover,
                                            )
                                            .await;
                                            if let Some(menu) = online_menu.as_mut() {
                                                match menu.set_selected_song(online_song) {
                                                    Ok(()) => menu.set_status(
                                                        "Song shared. Both players can mark Ready.",
                                                    ),
                                                    Err(error) => menu.set_status(error),
                                                }
                                            }
                                            online_selecting_song = false;
                                            in_freeplay = false;
                                        }
                                        continue;
                                    }
                                    Err(error) => {
                                        freeplay.status =
                                            format!("Could not read selected chart: {error}");
                                        transition_freeplay(
                                            &mut freeplay,
                                            &mut loading_screen,
                                            WipeDirection::Reveal,
                                        )
                                        .await;
                                    }
                                }
                            } else {
                                freeplay.status =
                                    "The selected song has no chart for this difficulty".into();
                            }
                        } else if let Some(path) = freeplay.selected_chart_path() {
                            menu_music.stop();
                            freeplay.stop_preview();
                            transition_freeplay(
                                &mut freeplay,
                                &mut loading_screen,
                                WipeDirection::Cover,
                            )
                            .await;
                            loading_screen.draw("NOW LOADING...", 0.05);
                            pace_frame();
                            next_frame().await;
                            match play_state
                                .loadSongFromJsonWithLoading(&path, &loading_screen)
                                .await
                            {
                                Ok(()) => {
                                    loading_screen.draw("READY!", 1.0);
                                    pace_frame();
                                    next_frame().await;
                                    in_freeplay = false;
                                    transition_gameplay(
                                        &mut play_state,
                                        &mut loading_screen,
                                        WipeDirection::Reveal,
                                    )
                                    .await;
                                }
                                Err(error) => {
                                    menu_music.start();
                                    freeplay.status = format!("Chart load error: {error}");
                                    transition_freeplay(
                                        &mut freeplay,
                                        &mut loading_screen,
                                        WipeDirection::Reveal,
                                    )
                                    .await;
                                }
                            }
                        } else {
                            freeplay.status =
                                "The selected song has no chart for this difficulty".into();
                        }
                    }
                    FreeplayAction::Preview => freeplay.toggle_preview().await,
                    FreeplayAction::StopPreview => freeplay.stop_preview(),
                    FreeplayAction::OpenChartPicker => {
                        freeplay.stop_preview();
                        transition_freeplay(
                            &mut freeplay,
                            &mut loading_screen,
                            WipeDirection::Cover,
                        )
                        .await;
                        if select_and_load_song(&mut play_state, &loading_screen).await {
                            menu_music.stop();
                            in_freeplay = false;
                            loading_screen.draw("READY!", 1.0);
                            pace_frame();
                            next_frame().await;
                            transition_gameplay(
                                &mut play_state,
                                &mut loading_screen,
                                WipeDirection::Reveal,
                            )
                            .await;
                        } else {
                            transition_freeplay(
                                &mut freeplay,
                                &mut loading_screen,
                                WipeDirection::Reveal,
                            )
                            .await;
                        }
                    }
                    FreeplayAction::OpenCharacterSelect => {
                        if online_selecting_song {
                            freeplay.status =
                                "Character selection is unavailable while choosing an online song."
                                    .into();
                        } else {
                            freeplay.stop_preview();
                            menu_music.stop();
                            character_select = Some(
                                CharacterSelectState::load(
                                    play_state.ClientPrefs.data.currentSkin.clone(),
                                    play_state.ClientPrefs.data.antialiasing,
                                    play_state.ClientPrefs.data.lowQuality,
                                )
                                .await,
                            );
                        }
                    }
                    FreeplayAction::OpenGameplayChangers => {
                        freeplay.stop_preview();
                        options_return_to_game = false;
                        options_menu = Some(
                            OptionsMenu::load(
                                play_state.ClientPrefs.data.clone(),
                                OptionsEntry::GameplayChangers,
                            )
                            .await,
                        );
                    }
                    FreeplayAction::BackToMainMenu => {
                        freeplay.stop_preview();
                        transition_freeplay(
                            &mut freeplay,
                            &mut loading_screen,
                            WipeDirection::Cover,
                        )
                        .await;
                        in_freeplay = false;
                        if online_selecting_song {
                            online_selecting_song = false;
                            if let Some(menu) = online_menu.as_mut() {
                                menu.set_status("Song selection cancelled.");
                            }
                            if let Some(menu) = online_menu.as_ref() {
                                transition_online_menu(
                                    menu,
                                    &mut loading_screen,
                                    WipeDirection::Reveal,
                                )
                                .await;
                            }
                        } else {
                            main_menu = Some(
                                MainMenuState::load(play_state.ClientPrefs.data.antialiasing).await,
                            );
                            if let Some(menu) = main_menu.as_ref() {
                                transition_main_menu(
                                    menu,
                                    &mut loading_screen,
                                    WipeDirection::Reveal,
                                )
                                .await;
                            }
                        }
                        continue;
                    }
                    FreeplayAction::None => {}
                }
            }

            set_canvas_camera();
            freeplay.draw(elapsed, &layout_editor);
            layout_editor.draw_overlay(&freeplay.editor_items());
            #[cfg(feature = "mobile-controls")]
            mobile_controls
                .draw_freeplay_menu(&play_state.ClientPrefs.data, freeplay.is_previewing());
            performance_overlay.draw(&play_state.ClientPrefs.data);
            pace_frame();
            next_frame().await;
            continue;
        }

        let mut pause_opened_this_frame = false;
        if pause_menu.is_none()
            && play_state.songLoaded
            && play_state.songStarted
            && !play_state.inCutscene
            && mobile_input.pause_pressed
            && play_state.allow_pause_from_script()
        {
            // Online pause is a local overlay: the shared chart and audio keep running.
            if !online_game_active {
                play_state.paused = true;
                play_state.pauseSongAudio();
                if let Some(video) = play_state.videoPlayer.as_mut() {
                    video.pause();
                }
            }
            if let Some(assets) = pause_menu_assets.as_ref() {
                let chart_path = play_state.chartPath.clone();
                let difficulty_options = chart_path
                    .as_deref()
                    .map(|path| freeplay.difficulties_for_chart(path))
                    .unwrap_or_default();
                let current_difficulty = chart_path
                    .as_deref()
                    .map(|path| freeplay.difficulty_name_for_chart(path))
                    .unwrap_or_else(|| "Normal".to_string());
                pause_menu = Some(if online_game_active {
                    PauseMenu::new_online(&play_state.songName, assets)
                } else {
                    PauseMenu::new(
                        &play_state.songName,
                        &current_difficulty,
                        difficulty_options,
                        false,
                        assets,
                    )
                });
                pause_opened_this_frame = true;
            } else {
                play_state.paused = false;
                play_state.resumeSongAudio();
                if let Some(video) = play_state.videoPlayer.as_mut() {
                    video.resume();
                }
            }
        }

        if let Some(menu) = pause_menu.as_mut() {
            let mut edit_items = gameplay_layout_items();
            edit_items.extend(menu.editor_items());
            if layout_editor.active {
                layout_editor.update(&edit_items, elapsed);
            }
            let action = if pause_opened_this_frame || layout_editor.active {
                PauseMenuAction::None
            } else {
                menu.update(elapsed, mobile_input)
            };
            if !online_game_active {
                clear_background(Color::from_rgba(18, 18, 24, 255));
                play_state.prepare_camera_render_targets();
                let old_world =
                    apply_world_layout(&mut play_state, &layout_editor, "gameplay.world");
                play_state.draw_game_world();
                restore_world_layout(&mut play_state, old_world);
                let old_hud_back =
                    apply_hud_layout(&mut play_state, &layout_editor, "gameplay.hud");
                play_state.draw_hud_behind_notes();
                restore_hud_layout(&mut play_state, old_hud_back);
                let old_notes = apply_hud_layout(&mut play_state, &layout_editor, "gameplay.notes");
                play_state.draw_notes();
                restore_hud_layout(&mut play_state, old_notes);
                let old_hud = apply_hud_layout(&mut play_state, &layout_editor, "gameplay.hud");
                play_state.draw_hud();
                restore_hud_layout(&mut play_state, old_hud);
                play_state.draw_camera_postprocessing();
                menu.draw(play_state.hudFont.as_ref(), &layout_editor);
                layout_editor.draw_overlay(&edit_items);
                set_canvas_camera();
                #[cfg(feature = "mobile-controls")]
                mobile_controls.draw_standard_menu(&play_state.ClientPrefs.data);
                performance_overlay.draw(&play_state.ClientPrefs.data);
                pace_frame();
                next_frame().await;
            }

            match action {
                PauseMenuAction::Resume => {
                    if let Some(menu) = pause_menu.take() {
                        menu.stop_audio();
                    }
                    if !online_game_active {
                        play_state.resumeSongAudio();
                        if let Some(video) = play_state.videoPlayer.as_mut() {
                            video.resume();
                        }
                    }
                    play_state.paused = false;
                    play_state.notify_game_resumed();
                }
                PauseMenuAction::RestartSong => {
                    if let Some(chart_path) = play_state.chartPath.clone() {
                        if let Some(menu) = pause_menu.take() {
                            menu.stop_audio();
                            transition_paused_gameplay(
                                &mut play_state,
                                &menu,
                                &mut loading_screen,
                                WipeDirection::Cover,
                            )
                            .await;
                        } else {
                            transition_gameplay(
                                &mut play_state,
                                &mut loading_screen,
                                WipeDirection::Cover,
                            )
                            .await;
                        }

                        play_state.stopSongAudio();
                        loading_screen.draw("RESTARTING SONG...", 0.05);
                        pace_frame();
                        next_frame().await;

                        match play_state
                            .loadSongFromJsonWithLoading(&chart_path, &loading_screen)
                            .await
                        {
                            Ok(()) => {
                                loading_screen.draw("READY!", 1.0);
                                pace_frame();
                                next_frame().await;
                                in_freeplay = false;
                                transition_gameplay(
                                    &mut play_state,
                                    &mut loading_screen,
                                    WipeDirection::Reveal,
                                )
                                .await;
                            }
                            Err(error) => {
                                freeplay.status = format!("Restart failed: {error}");
                                menu_music.start();
                                in_freeplay = true;
                                transition_freeplay(
                                    &mut freeplay,
                                    &mut loading_screen,
                                    WipeDirection::Reveal,
                                )
                                .await;
                            }
                        }
                    } else {
                        if let Some(menu) = pause_menu.take() {
                            menu.stop_audio();
                        }
                        play_state.resumeSongAudio();
                        if let Some(video) = play_state.videoPlayer.as_mut() {
                            video.resume();
                        }
                        play_state.paused = false;
                        play_state.notify_game_resumed();
                    }
                }
                PauseMenuAction::ChangeDifficulty {
                    chart_path,
                    difficulty_name,
                } => {
                    let previous_chart_path = play_state.chartPath.clone();
                    if let Some(menu) = pause_menu.take() {
                        menu.stop_audio();
                        transition_paused_gameplay(
                            &mut play_state,
                            &menu,
                            &mut loading_screen,
                            WipeDirection::Cover,
                        )
                        .await;
                    } else {
                        transition_gameplay(
                            &mut play_state,
                            &mut loading_screen,
                            WipeDirection::Cover,
                        )
                        .await;
                    }

                    play_state.stopSongAudio();
                    loading_screen.draw(
                        &format!("CHANGING DIFFICULTY: {}", difficulty_name.to_uppercase()),
                        0.05,
                    );
                    pace_frame();
                    next_frame().await;

                    match play_state
                        .loadSongFromJsonWithLoading(&chart_path, &loading_screen)
                        .await
                    {
                        Ok(()) => {
                            freeplay.remember_difficulty(&difficulty_name);
                            loading_screen.draw("READY!", 1.0);
                            pace_frame();
                            next_frame().await;
                            in_freeplay = false;
                            transition_gameplay(
                                &mut play_state,
                                &mut loading_screen,
                                WipeDirection::Reveal,
                            )
                            .await;
                        }
                        Err(error) => {
                            freeplay.status =
                                format!("Could not load {} difficulty: {error}", difficulty_name);
                            if let Some(previous_path) = previous_chart_path {
                                match play_state
                                    .loadSongFromJsonWithLoading(&previous_path, &loading_screen)
                                    .await
                                {
                                    Ok(()) => {
                                        in_freeplay = false;
                                        transition_gameplay(
                                            &mut play_state,
                                            &mut loading_screen,
                                            WipeDirection::Reveal,
                                        )
                                        .await;
                                    }
                                    Err(restore_error) => {
                                        freeplay.status = format!(
                                            "Difficulty change failed ({error}); restore failed ({restore_error})"
                                        );
                                        menu_music.start();
                                        in_freeplay = true;
                                        transition_freeplay(
                                            &mut freeplay,
                                            &mut loading_screen,
                                            WipeDirection::Reveal,
                                        )
                                        .await;
                                    }
                                }
                            } else {
                                menu_music.start();
                                in_freeplay = true;
                                transition_freeplay(
                                    &mut freeplay,
                                    &mut loading_screen,
                                    WipeDirection::Reveal,
                                )
                                .await;
                            }
                        }
                    }
                }
                PauseMenuAction::OpenOptions => {
                    if let Some(menu) = pause_menu.as_ref() {
                        transition_paused_gameplay(
                            &mut play_state,
                            menu,
                            &mut loading_screen,
                            WipeDirection::Cover,
                        )
                        .await;
                    }
                    if let Some(menu) = pause_menu.take() {
                        menu.stop_audio();
                    }
                    options_return_to_game = true;
                    options_menu = Some(
                        OptionsMenu::load(play_state.ClientPrefs.data.clone(), OptionsEntry::Main)
                            .await,
                    );
                    if let Some(menu) = options_menu.as_ref() {
                        transition_options_menu(menu, &mut loading_screen, WipeDirection::Reveal)
                            .await;
                    }
                }
                PauseMenuAction::ExitToMenu => {
                    if online_game_active {
                        online_menu = None;
                        play_state.onlineRoleOpponent = false;
                        play_state.onlineMultiplayer = false;
                        play_state.onlineHostSkin = None;
                        play_state.onlineGuestSkin = None;
                        play_state.onlineHostSkinAsPlayer = false;
                        online_game_active = false;
                        if let Some(previous) = online_previous_gameplay_prefs.take() {
                            previous.restore(&mut play_state.ClientPrefs.data);
                            let _ = play_state.ClientPrefs.data.save();
                        }
                    }
                    if let Some(menu) = pause_menu.take() {
                        menu.stop_audio();
                        transition_paused_gameplay(
                            &mut play_state,
                            &menu,
                            &mut loading_screen,
                            WipeDirection::Cover,
                        )
                        .await;
                    } else {
                        transition_gameplay(
                            &mut play_state,
                            &mut loading_screen,
                            WipeDirection::Cover,
                        )
                        .await;
                    }

                    play_state.stopSongAudio();
                    menu_music.start();
                    // The guest may leave an online match before ever opening
                    // regular Freeplay. Do not reveal the unloaded placeholder.
                    if !freeplay_loaded {
                        freeplay = FreeplayState::load().await;
                        freeplay_loaded = true;
                    }
                    in_freeplay = true;
                    transition_freeplay(&mut freeplay, &mut loading_screen, WipeDirection::Reveal)
                        .await;
                }
                PauseMenuAction::None => {}
            }
            if !online_game_active {
                continue;
            }
        }

        if mobile_input.reset_pressed && !play_state.ClientPrefs.data.noReset && !online_game_active
        {
            if let Some(chart_path) = play_state.chartPath.clone() {
                transition_gameplay(&mut play_state, &mut loading_screen, WipeDirection::Cover)
                    .await;
                play_state.stopSongAudio();
                loading_screen.draw("RESTARTING SONG...", 0.05);
                pace_frame();
                next_frame().await;
                match play_state
                    .loadSongFromJsonWithLoading(&chart_path, &loading_screen)
                    .await
                {
                    Ok(()) => {
                        loading_screen.draw("READY!", 1.0);
                        pace_frame();
                        next_frame().await;
                        transition_gameplay(
                            &mut play_state,
                            &mut loading_screen,
                            WipeDirection::Reveal,
                        )
                        .await;
                    }
                    Err(error) => {
                        freeplay.status = format!("Restart failed: {error}");
                        menu_music.start();
                        in_freeplay = true;
                        transition_freeplay(
                            &mut freeplay,
                            &mut loading_screen,
                            WipeDirection::Reveal,
                        )
                        .await;
                    }
                }
                continue;
            }
        }

        if online_game_active {
            let incoming = if let Some(menu) = online_menu.as_mut() {
                let _ = menu.poll_gameplay();
                menu.take_game_events()
            } else {
                Vec::new()
            };
            for envelope in incoming {
                play_state.apply_online_remote_event(&envelope);
            }
            if let Some(menu) = online_menu.as_mut() {
                menu.update_match_ready(mobile_input);
                if menu.match_countdown_started() {
                    play_state.paused = false;
                }
            }
        } // Botplay owns the player side while enabled; ignore physical presses.
        if !play_state.paused && !play_state.cpuControlled {
            for lane in 0..4 {
                if mobile_input.lane_pressed[lane] {
                    play_state.hitNote(lane).await;
                }
                if lane_released[lane] {
                    play_state.key_released(lane);
                }
            }
        }
        let held_lanes = if play_state.paused {
            [false; 4]
        } else {
            [
                mobile_input.lane_held[0],
                mobile_input.lane_held[1],
                mobile_input.lane_held[2],
                mobile_input.lane_held[3],
            ]
        };
        play_state.update_note_system(elapsed, held_lanes).await;
        play_state.update_video(
            elapsed,
            !play_state.paused
                && (mobile_input.space_held
                    || is_key_down(KeyCode::Enter)
                    || is_key_down(KeyCode::Space)),
        );
        play_state.update_lua_custom_substate(elapsed).await;

        if let Some(action) = play_state.take_lua_song_action() {
            match action {
                LuaSongAction::Exit { .. } => {
                    if online_game_active {
                        online_menu = None;
                        play_state.onlineRoleOpponent = false;
                        play_state.onlineMultiplayer = false;
                        play_state.onlineHostSkin = None;
                        play_state.onlineGuestSkin = None;
                        play_state.onlineHostSkinAsPlayer = false;
                        online_game_active = false;
                        if let Some(previous) = online_previous_gameplay_prefs.take() {
                            previous.restore(&mut play_state.ClientPrefs.data);
                            let _ = play_state.ClientPrefs.data.save();
                        }
                    }
                    transition_gameplay(&mut play_state, &mut loading_screen, WipeDirection::Cover)
                        .await;
                    play_state.stopSongAudio();
                    menu_music.start();
                    if !freeplay_loaded {
                        freeplay = FreeplayState::load().await;
                        freeplay_loaded = true;
                    }
                    in_freeplay = true;
                    transition_freeplay(&mut freeplay, &mut loading_screen, WipeDirection::Reveal)
                        .await;
                    continue;
                }
                LuaSongAction::ChangeDifficulty { index } => {
                    let chart_path = play_state.chartPath.clone();
                    let options = chart_path
                        .as_deref()
                        .map(|path| freeplay.difficulties_for_chart(path))
                        .unwrap_or_default();
                    if let Some(difficulty) = options.get(index).cloned() {
                        let previous_chart_path = chart_path;
                        transition_gameplay(
                            &mut play_state,
                            &mut loading_screen,
                            WipeDirection::Cover,
                        )
                        .await;
                        play_state.stopSongAudio();
                        loading_screen.draw(
                            &format!("CHANGING DIFFICULTY: {}", difficulty.name.to_uppercase()),
                            0.05,
                        );
                        pace_frame();
                        next_frame().await;

                        match play_state
                            .loadSongFromJsonWithLoading(&difficulty.chart_path, &loading_screen)
                            .await
                        {
                            Ok(()) => {
                                freeplay.remember_difficulty(&difficulty.name);
                                loading_screen.draw("READY!", 1.0);
                                pace_frame();
                                next_frame().await;
                                in_freeplay = false;
                                transition_gameplay(
                                    &mut play_state,
                                    &mut loading_screen,
                                    WipeDirection::Reveal,
                                )
                                .await;
                            }
                            Err(error) => {
                                freeplay.status = format!("Difficulty change failed: {error}");
                                if let Some(previous_path) = previous_chart_path {
                                    if let Err(restore_error) = play_state
                                        .loadSongFromJsonWithLoading(
                                            &previous_path,
                                            &loading_screen,
                                        )
                                        .await
                                    {
                                        freeplay.status = format!(
                                            "Difficulty change failed ({error}); restore failed ({restore_error})"
                                        );
                                        menu_music.start();
                                        in_freeplay = true;
                                        transition_freeplay(
                                            &mut freeplay,
                                            &mut loading_screen,
                                            WipeDirection::Reveal,
                                        )
                                        .await;
                                    } else {
                                        in_freeplay = false;
                                        transition_gameplay(
                                            &mut play_state,
                                            &mut loading_screen,
                                            WipeDirection::Reveal,
                                        )
                                        .await;
                                    }
                                } else {
                                    menu_music.start();
                                    in_freeplay = true;
                                    transition_freeplay(
                                        &mut freeplay,
                                        &mut loading_screen,
                                        WipeDirection::Reveal,
                                    )
                                    .await;
                                }
                            }
                        }
                    } else {
                        freeplay.status = "Requested difficulty is unavailable".into();
                    }
                    continue;
                }
                LuaSongAction::LoadSong { name, difficulty } => {
                    // Psych: an empty name keeps the current song and -1 (or
                    // null) keeps the current difficulty. Positive indices
                    // address the week's Difficulty.list.
                    let song_name = if name.trim().is_empty() {
                        play_state.songName.clone()
                    } else {
                        name.trim().to_string()
                    };
                    let difficulty_name = match difficulty.filter(|index| *index >= 0) {
                        Some(index) => {
                            let names = states::freeplay::difficulty_names_for_song(&song_name);
                            names
                                .get(index as usize)
                                .cloned()
                                .or_else(|| {
                                    ["Easy", "Normal", "Hard"]
                                        .get(index as usize)
                                        .map(|name| (*name).to_string())
                                })
                                .unwrap_or_else(|| play_state.difficultyName.clone())
                        }
                        None => play_state.difficultyName.clone(),
                    };
                    let Some(chart_path) =
                        states::freeplay::resolve_song_chart(&song_name, &difficulty_name)
                    else {
                        eprintln!(
                            "Lua loadSong failed: no chart for '{song_name}' ({difficulty_name})"
                        );
                        continue;
                    };

                    if online_game_active {
                        online_menu = None;
                        play_state.onlineRoleOpponent = false;
                        play_state.onlineMultiplayer = false;
                        play_state.onlineHostSkin = None;
                        play_state.onlineGuestSkin = None;
                        play_state.onlineHostSkinAsPlayer = false;
                        online_game_active = false;
                        if let Some(previous) = online_previous_gameplay_prefs.take() {
                            previous.restore(&mut play_state.ClientPrefs.data);
                            let _ = play_state.ClientPrefs.data.save();
                        }
                    }

                    let previous_chart_path = play_state.chartPath.clone();
                    transition_gameplay(&mut play_state, &mut loading_screen, WipeDirection::Cover)
                        .await;
                    play_state.stopSongAudio();
                    loading_screen.draw(&format!("LOADING {}...", song_name.to_uppercase()), 0.05);
                    pace_frame();
                    next_frame().await;

                    match play_state
                        .loadSongFromJsonWithLoading(&chart_path, &loading_screen)
                        .await
                    {
                        Ok(()) => {
                            loading_screen.draw("READY!", 1.0);
                            pace_frame();
                            next_frame().await;
                            in_freeplay = false;
                            transition_gameplay(
                                &mut play_state,
                                &mut loading_screen,
                                WipeDirection::Reveal,
                            )
                            .await;
                        }
                        Err(error) => {
                            eprintln!("Lua loadSong failed for '{song_name}': {error}");
                            let restored = match previous_chart_path {
                                Some(previous) => play_state
                                    .loadSongFromJsonWithLoading(&previous, &loading_screen)
                                    .await
                                    .is_ok(),
                                None => false,
                            };
                            if restored {
                                in_freeplay = false;
                                transition_gameplay(
                                    &mut play_state,
                                    &mut loading_screen,
                                    WipeDirection::Reveal,
                                )
                                .await;
                            } else {
                                freeplay.status = format!("loadSong failed: {error}");
                                ensure_freeplay_ready(
                                    &mut freeplay,
                                    &mut freeplay_loaded,
                                    &mut menu_music,
                                )
                                .await;
                                in_freeplay = true;
                                transition_freeplay(
                                    &mut freeplay,
                                    &mut loading_screen,
                                    WipeDirection::Reveal,
                                )
                                .await;
                            }
                        }
                    }
                    continue;
                }
                LuaSongAction::OpenOptions => {
                    transition_gameplay(&mut play_state, &mut loading_screen, WipeDirection::Cover)
                        .await;
                    options_return_to_game = true;
                    options_menu = Some(
                        OptionsMenu::load(play_state.ClientPrefs.data.clone(), OptionsEntry::Main)
                            .await,
                    );
                    if let Some(menu) = options_menu.as_ref() {
                        transition_options_menu(menu, &mut loading_screen, WipeDirection::Reveal)
                            .await;
                    }
                    continue;
                }
                LuaSongAction::Restart { .. } => {
                    if online_game_active {
                        online_menu = None;
                        play_state.onlineRoleOpponent = false;
                        play_state.onlineMultiplayer = false;
                        play_state.onlineHostSkin = None;
                        play_state.onlineGuestSkin = None;
                        play_state.onlineHostSkinAsPlayer = false;
                        online_game_active = false;
                        if let Some(previous) = online_previous_gameplay_prefs.take() {
                            previous.restore(&mut play_state.ClientPrefs.data);
                            let _ = play_state.ClientPrefs.data.save();
                        }
                    }
                    if let Some(chart_path) = play_state.chartPath.clone() {
                        transition_gameplay(
                            &mut play_state,
                            &mut loading_screen,
                            WipeDirection::Cover,
                        )
                        .await;
                        play_state.stopSongAudio();
                        loading_screen.draw("RESTARTING SONG...", 0.05);
                        pace_frame();
                        next_frame().await;
                        match play_state
                            .loadSongFromJsonWithLoading(&chart_path, &loading_screen)
                            .await
                        {
                            Ok(()) => {
                                loading_screen.draw("READY!", 1.0);
                                pace_frame();
                                next_frame().await;
                                in_freeplay = false;
                                transition_gameplay(
                                    &mut play_state,
                                    &mut loading_screen,
                                    WipeDirection::Reveal,
                                )
                                .await;
                            }
                            Err(error) => {
                                freeplay.status = format!("Retry failed: {error}");
                                menu_music.start();
                                in_freeplay = true;
                                transition_freeplay(
                                    &mut freeplay,
                                    &mut loading_screen,
                                    WipeDirection::Reveal,
                                )
                                .await;
                            }
                        }
                    } else {
                        transition_gameplay(
                            &mut play_state,
                            &mut loading_screen,
                            WipeDirection::Cover,
                        )
                        .await;
                        play_state.stopSongAudio();
                        freeplay.status = "Could not restart: chart path is unavailable".into();
                        menu_music.start();
                        in_freeplay = true;
                        transition_freeplay(
                            &mut freeplay,
                            &mut loading_screen,
                            WipeDirection::Reveal,
                        )
                        .await;
                    }
                    continue;
                }
            }
        }
        // Online rounds are non-lethal: misses and instakill options can reduce
        // health, but never trigger an individual Game Over state.
        if online_game_active {
            play_state.health = play_state.health.max(0.01);
        }

        if online_game_active {
            let outgoing = play_state.take_online_events();
            if let Some(menu) = online_menu.as_mut() {
                for packet in outgoing {
                    let _ = menu.send_game_event(packet);
                }
            }
            if last_online_sync.elapsed() >= Duration::from_millis(250) {
                if let Some(menu) = online_menu.as_mut() {
                    let _ = menu.send_game_event(serde_json::json!({
                        "type": "score",
                        "score": play_state.songScore,
                        "misses": play_state.songMisses,
                        "combo": play_state.combo,
                        "accuracy": play_state.ratingPercent * 100.0
                    }));
                }
                last_online_sync = Instant::now();
            }
        }

        // The official game opens ResultState once the instrumental reaches its end.
        if play_state.songLoaded
            && !play_state.songStarted
            && !play_state.countdownActive
            && play_state.songLength > 0.0
            && play_state.songPosition >= play_state.songLength
        {
            let lua_intercepted = play_state.dispatch_lua_end_song_callback();
            if !lua_intercepted && !play_state.has_lua_custom_substate() {
                if online_game_active {
                    if let Some(menu) = online_menu.as_mut() {
                        let _ = menu.send_game_event(serde_json::json!({
                            "type": "score",
                            "score": play_state.songScore,
                            "misses": play_state.songMisses,
                            "combo": play_state.combo,
                            "accuracy": play_state.ratingPercent * 100.0
                        }));
                    }
                    // Keep the peer-hosted room alive through Results. The host
                    // announces the end; both clients stay connected for the winner screen.
                    if let Some(menu) = online_menu.as_mut() {
                        menu.finish_match();
                    }
                    online_game_active = false;
                }

                // A classic render ends on Rendering Complete instead of
                // Results, matching JS Engine's RenderingDoneSubState. Folder
                // batches record the chart, advance to the next one and only
                // show their summary after the last chart.
                if folder_batch.is_some() {
                    let summary = legacy_renderer.finish();
                    let mut rendered_summary = None;
                    if let Some(batch) = folder_batch.as_mut() {
                        if let Some(summary) = summary {
                            batch.record(&summary);
                            rendered_summary = Some(summary);
                        } else {
                            let path = play_state.chartPath.clone().unwrap_or_default();
                            eprintln!("Render folder: no se pudo renderizar {}.", path.display());
                            batch
                                .failures
                                .push((path, "classic renderer did not start".to_string()));
                        }
                    }
                    play_state.stopSongAudio();

                    if launch_options.exit_after_render {
                        let batch = folder_batch.as_mut().expect("folder batch");
                        if batch.has_next() {
                            play_state.ClientPrefs.data.ffmpegMode = true;
                            play_state.applyClientPrefs();
                            if load_next_folder_chart(&mut play_state, &mut loading_screen, batch)
                                .await
                                .is_some()
                            {
                                in_freeplay = false;
                                transition_gameplay(
                                    &mut play_state,
                                    &mut loading_screen,
                                    WipeDirection::Reveal,
                                )
                                .await;
                                continue;
                            }
                        }
                        let info = batch.info(true);
                        println!("CLI: render de carpeta terminado");
                        println!(
                            "CLI: {} charts, {} frames, {} fallidos -> {}",
                            info.rendered, info.total_frames, info.failed, RENDER_OUTPUT_ROOT
                        );
                        std::process::exit(if info.rendered > 0 { 0 } else { 2 });
                    }

                    let batch = folder_batch.as_mut().expect("folder batch");
                    let finished = !batch.has_next();
                    let info = batch.info(finished);
                    let font = play_state.hudFont.clone();
                    if let Some(summary) = rendered_summary {
                        rendering_done = Some(if finished {
                            RenderingDoneState::batch_final(
                                info,
                                PathBuf::from(RENDER_OUTPUT_ROOT),
                                font,
                            )
                            .await
                        } else {
                            RenderingDoneState::batch_song(summary, info, Some(3.0), font).await
                        });
                    } else if !finished {
                        // A chart whose capture failed never gets a summary
                        // screen; skip straight to the next chart.
                        if load_next_folder_chart(&mut play_state, &mut loading_screen, batch)
                            .await
                            .is_some()
                        {
                            in_freeplay = false;
                            transition_gameplay(
                                &mut play_state,
                                &mut loading_screen,
                                WipeDirection::Reveal,
                            )
                            .await;
                            continue;
                        }
                        let info = batch.info(true);
                        rendering_done = Some(
                            RenderingDoneState::batch_final(
                                info,
                                PathBuf::from(RENDER_OUTPUT_ROOT),
                                font,
                            )
                            .await,
                        );
                    } else {
                        rendering_done = Some(
                            RenderingDoneState::batch_final(
                                info,
                                PathBuf::from(RENDER_OUTPUT_ROOT),
                                font,
                            )
                            .await,
                        );
                    }
                    continue;
                }

                if let Some(summary) = legacy_renderer.finish() {
                    play_state.stopSongAudio();
                    if launch_options.exit_after_render {
                        println!("CLI: captura clasica terminada");
                        println!(
                            "CLI: {} frames, {:.2}s -> {}",
                            summary.frames,
                            summary.elapsed.as_secs_f64(),
                            summary.directory.display()
                        );
                        return;
                    }
                    let font = play_state.hudFont.clone();
                    rendering_done = Some(RenderingDoneState::single(summary, font).await);
                    continue;
                } else if launch_options.exit_after_render && play_state.ClientPrefs.data.ffmpegMode
                {
                    eprintln!("CLI: no se pudo iniciar la captura clasica.");
                    std::process::exit(2);
                }

                let difficulty = play_state
                    .chartPath
                    .as_deref()
                    .map(|path| freeplay.difficulty_name_for_chart(path))
                    .unwrap_or_else(|| "Normal".to_string());
                let result_data = SongResults::from_play_state(&play_state, difficulty);

                // Sticker transition out of the finished gameplay, then reveal Results.
                transition_gameplay(&mut play_state, &mut loading_screen, WipeDirection::Cover)
                    .await;
                play_state.stopSongAudio();
                // Psych resets the static death counter when the song ends.
                play_state.deathCounter = 0;
                results_screen = Some(ResultsScreen::load(result_data).await);
                if let Some(results) = results_screen.as_ref() {
                    transition_results(
                        results,
                        play_state.hudFont.as_ref(),
                        &mut loading_screen,
                        WipeDirection::Reveal,
                    )
                    .await;
                }
                continue;
            }
        }

        // Practice Mode alone prevents Game Over. Botplay still dies to
        // Instakill / Hurt Notes, matching Psych's doDeathCheck flow.
        if play_state.songLoaded
            && play_state.health <= 0.0
            && !play_state.practiceMode
            && !online_game_active
        {
            let lua_intercepted = play_state.dispatch_lua_game_over_callback();
            if !lua_intercepted && !play_state.has_lua_custom_substate() {
                play_state.health = 0.0;
                play_state.paused = true;
                play_state.pauseSongAudio();
                if let Some(video) = play_state.videoPlayer.as_mut() {
                    video.pause();
                }
                match GameOverState::load(
                    play_state.boyfriendCharacter.as_ref(),
                    play_state.ClientPrefs.data.antialiasing,
                )
                .await
                {
                    Ok(state) => {
                        let dead_group_position =
                            state.boyfriend.world_position - state.boyfriend.json_position;
                        play_state.camera.focus_game_over(dead_group_position);
                        game_over = Some(state);
                        play_state.begin_game_over();
                    }
                    Err(error) => {
                        play_state.health = 1.0;
                        play_state.paused = false;
                        play_state.resumeSongAudio();
                        if let Some(video) = play_state.videoPlayer.as_mut() {
                            video.resume();
                        }
                        freeplay.status = format!("Game Over assets unavailable: {error}");
                    }
                }
                continue;
            }
        }

        if layout_editor.active {
            layout_editor.update(&gameplay_layout_items(), elapsed);
        }
        play_state.update_hud(elapsed);

        clear_background(Color::from_rgba(18, 18, 24, 255));
        let old_world = apply_world_layout(&mut play_state, &layout_editor, "gameplay.world");
        play_state.prepare_camera_render_targets();
        play_state.draw_game_world();
        restore_world_layout(&mut play_state, old_world);
        let old_hud_back = apply_hud_layout(&mut play_state, &layout_editor, "gameplay.hud");
        play_state.draw_hud_behind_notes();
        play_state.draw_video_hud_layer();
        restore_hud_layout(&mut play_state, old_hud_back);
        let old_notes = apply_hud_layout(&mut play_state, &layout_editor, "gameplay.notes");
        play_state.draw_countdown();
        play_state.draw_notes();
        restore_hud_layout(&mut play_state, old_notes);
        let old_hud = apply_hud_layout(&mut play_state, &layout_editor, "gameplay.hud");
        play_state.draw_hud();
        restore_hud_layout(&mut play_state, old_hud);
        play_state.draw_camera_postprocessing();
        play_state.draw_video_other_layer();
        play_state.draw_lua_custom_substate();
        set_canvas_camera();
        if online_game_active {
            if let Some(menu) = online_menu.as_ref() {
                menu.draw_game_hud();
                if menu.match_waiting_for_other_load() {
                    draw_rectangle(0.0, 0.0, 1280.0, 720.0, Color::new(0.0, 0.0, 0.0, 0.58));
                    if let Some(assets) = pause_menu_assets.as_ref() {
                        assets.draw_centered_bold("LOADING...", 315.0, 1.55, 1.0);
                    } else {
                        draw_text("LOADING...", 520.0, 340.0, 44.0, WHITE);
                    }
                    draw_text("WAITING FOR THE OTHER PLAYER", 405.0, 430.0, 24.0, WHITE);
                } else if menu.match_ready_prompt_visible() {
                    draw_rectangle(0.0, 0.0, 1280.0, 720.0, Color::new(0.0, 0.0, 0.0, 0.70));
                    draw_rectangle(
                        270.0,
                        215.0,
                        740.0,
                        300.0,
                        Color::new(0.025, 0.02, 0.05, 0.88),
                    );
                    if let Some(assets) = pause_menu_assets.as_ref() {
                        assets.draw_centered_bold("READY?", 340.0, 2.0, 1.0);
                    } else {
                        draw_text("READY?", 505.0, 365.0, 72.0, WHITE);
                    }
                    let prompt = if menu.match_local_is_ready() {
                        "READY! WAITING FOR THE OTHER PLAYER..."
                    } else {
                        "PRESS ENTER OR TAP ANYWHERE"
                    };
                    let prompt_width = measure_text(prompt, None, 24, 1.0).width;
                    draw_text(prompt, (1280.0 - prompt_width) * 0.5, 455.0, 24.0, WHITE);
                }
            }
        }
        // Classic rendering keeps the camera view, the note field and the
        // regular HUD, but not editor/touch/performance overlays. Capture
        // happens before those helpers draw on top of the gameplay frame.
        let render_label = if folder_batch.is_some() {
            format!("{} [{}]", play_state.songName, play_state.difficultyName)
        } else {
            play_state.songName.clone()
        };
        let prefs = &play_state.ClientPrefs.data;
        let render_active = !online_game_active
            && !play_state.onlineMultiplayer
            && play_state.songLoaded
            && play_state.songStarted;
        let render_settings = LegacyRenderSettings {
            enabled: prefs.ffmpegMode,
            target_fps: prefs.targetFPS,
            lossless: prefs.lossless,
            quality: prefs.quality,
        };
        if folder_batch.is_some() {
            legacy_renderer.prepare_labeled(
                &play_state.songName,
                &render_label,
                render_settings,
                render_active,
            );
        } else {
            legacy_renderer.prepare(&play_state.songName, render_settings, render_active);
        }
        if legacy_renderer.is_recording() && !play_state.paused {
            let frame = get_screen_data();
            legacy_renderer.capture(&frame, current_viewport());
        }

        if launch_options.exit_after_render && legacy_renderer.is_recording() && !cli_render_started
        {
            println!("CLI: captura clasica iniciada");
            cli_render_started = true;
        }

        layout_editor.draw_overlay(&gameplay_layout_items());
        #[cfg(feature = "mobile-controls")]
        mobile_controls.draw(&play_state.ClientPrefs.data);

        if let Some(menu) = pause_menu.as_ref() {
            menu.draw(play_state.hudFont.as_ref(), &layout_editor);
        }
        set_canvas_camera();
        performance_overlay.draw(&play_state.ClientPrefs.data);
        // While a render is running, the capture framerate owns the frame
        // limit so the output sequence matches the requested FPS.
        if let Some(limit) = legacy_renderer.frame_limit() {
            PERFORMANCE_FRAME_LIMIT_FPS.store(limit, Ordering::Relaxed);
        }
        pace_frame();
        next_frame().await;
    }
}

fn update_layout_editor_hotkey(editor: &mut LayoutEditor, f2_was_down: &mut bool) {
    #[cfg(debug_assertions)]
    {
        // ALT+F2 is reserved by Psych Online's GameBanana collection shortcut.
        let alt_down = is_key_down(KeyCode::LeftAlt) || is_key_down(KeyCode::RightAlt);
        let f2_down = is_key_down(KeyCode::F2) && !alt_down;
        let just_pressed = (is_key_pressed(KeyCode::F2) && !alt_down) || (f2_down && !*f2_was_down);
        if just_pressed {
            editor.toggle();
        }
        *f2_was_down = f2_down;
    }
    #[cfg(not(debug_assertions))]
    {
        let _ = (editor, f2_was_down);
    }
}

fn gameplay_layout_items() -> Vec<LayoutItem> {
    vec![
        LayoutItem {
            id: "gameplay.world".into(),
            label: "Stage + characters".into(),
            rect: Rect::new(0.0, 0.0, canvas::CANVAS_WIDTH, canvas::CANVAS_HEIGHT),
        },
        LayoutItem {
            id: "gameplay.notes".into(),
            label: "Notes + receptors".into(),
            rect: Rect::new(
                canvas::CANVAS_WIDTH * 0.28,
                0.0,
                canvas::CANVAS_WIDTH * 0.44,
                canvas::CANVAS_HEIGHT * 0.78,
            ),
        },
        LayoutItem {
            id: "gameplay.hud".into(),
            label: "HUD + health bar".into(),
            rect: Rect::new(
                0.0,
                canvas::CANVAS_HEIGHT * 0.78,
                canvas::CANVAS_WIDTH,
                canvas::CANVAS_HEIGHT * 0.22,
            ),
        },
    ]
}

/// Applies a saved editor transform to camGame temporarily, returning its original values.
fn apply_world_layout(
    play_state: &mut PlayState,
    editor: &LayoutEditor,
    id: &str,
) -> (CameraPoint, f32) {
    let old_scroll = play_state.camera.scroll;
    let old_zoom = play_state.camera.zoom;
    let transform = editor.transform(id);
    let scale = transform.scale.clamp(0.10, 5.0);
    let new_zoom = (old_zoom * scale).max(0.001);

    play_state.camera.zoom = new_zoom;
    play_state.camera.scroll.x = old_scroll.x - transform.x / new_zoom;
    play_state.camera.scroll.y = old_scroll.y - transform.y / new_zoom;
    (old_scroll, old_zoom)
}

fn restore_world_layout(play_state: &mut PlayState, previous: (CameraPoint, f32)) {
    play_state.camera.scroll = previous.0;
    play_state.camera.zoom = previous.1;
}

/// Applies a saved transform to camHUD for either notes/receptors or the HUD.
fn apply_hud_layout(
    play_state: &mut PlayState,
    editor: &LayoutEditor,
    id: &str,
) -> (CameraPoint, f32) {
    let old_offset = play_state.camera.hudShakeOffset;
    let old_zoom = play_state.camera.hudZoom;
    let transform = editor.transform(id);
    let scale = transform.scale.clamp(0.10, 5.0);
    let new_zoom = (old_zoom * scale).max(0.001);

    play_state.camera.hudZoom = new_zoom;
    play_state.camera.hudShakeOffset.x = old_offset.x - transform.x / new_zoom;
    play_state.camera.hudShakeOffset.y = old_offset.y - transform.y / new_zoom;
    (old_offset, old_zoom)
}

fn restore_hud_layout(play_state: &mut PlayState, previous: (CameraPoint, f32)) {
    play_state.camera.hudShakeOffset = previous.0;
    play_state.camera.hudZoom = previous.1;
}

#[cfg(test)]
mod performance_overlay_tests {
    use super::process_memory_bytes;

    #[test]
    fn process_memory_counter_returns_a_nonzero_working_set() {
        let memory = process_memory_bytes().expect("process working set should be measurable");
        assert!(memory > 0, "working set should be greater than zero");
    }
}
