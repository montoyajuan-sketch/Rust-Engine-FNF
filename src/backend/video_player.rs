use macroquad::prelude::{
    BLACK, Color, DrawTextureParams, FilterMode, Texture2D, Vec2, WHITE, draw_circle,
    draw_circle_lines, draw_rectangle, draw_texture_ex,
};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const MAX_VIDEO_DIMENSION: u32 = 1280;
const FRAME_QUEUE_CAPACITY: usize = 3;
const SKIP_HOLD_SECONDS: f32 = 1.0;

enum DecodedFrame {
    Pixels { index: u64, pixels: Vec<u8> },
    End,
}

pub struct VideoPlayer {
    path: PathBuf,
    width: u32,
    height: u32,
    fps: f64,
    playback_start_frame: u64,
    decoder_start_position_ms: f64,
    displayed_frame_index: Option<u64>,
    pending_frame: Option<DecodedFrame>,
    needs_resync: bool,
    texture: Option<Texture2D>,
    receiver: Option<Receiver<DecodedFrame>>,
    child: Option<Child>,
    reader_thread: Option<JoinHandle<()>>,
    decoder_gate: Option<Arc<(Mutex<bool>, Condvar)>>,
    pending_dimensions: Option<Receiver<Result<(u32, u32, f64), String>>>,
    last_error: Option<String>,
    should_loop: bool,
    can_skip: bool,
    for_mid_song: bool,
    playing: bool,
    paused: bool,
    finished: bool,
    skip_hold: f32,
}

impl VideoPlayer {
    pub fn new(
        path: impl AsRef<Path>,
        can_skip: bool,
        for_mid_song: bool,
        should_loop: bool,
        play_on_load: bool,
        antialiasing: bool,
    ) -> Result<Self, String> {
        let path = path.as_ref().to_path_buf();
        if !path.is_file() {
            return Err(format!("No se encontró el vídeo: {}", path.display()));
        }

        // Never run FFmpeg's input probe on the gameplay thread. If script
        // detection missed this video, dimensions are resolved asynchronously.
        let (sender, pending_dimensions) = mpsc::channel();
        let probe_path = path.clone();
        thread::spawn(move || {
            let _ = sender.send(probe_video_info(&probe_path));
        });

        let mut player = Self {
            path,
            width: 0,
            height: 0,
            fps: 30.0,
            playback_start_frame: 0,
            decoder_start_position_ms: 0.0,
            displayed_frame_index: None,
            pending_frame: None,
            needs_resync: false,
            texture: None,
            receiver: None,
            child: None,
            reader_thread: None,
            decoder_gate: None,
            pending_dimensions: Some(pending_dimensions),
            last_error: None,
            should_loop,
            can_skip,
            for_mid_song,
            playing: false,
            paused: false,
            finished: false,
            skip_hold: 0.0,
        };

        if play_on_load {
            player.play()?;
        }
        let _ = antialiasing;
        Ok(player)
    }

    /// Probe dimensions separately so the loading state can do the expensive
    /// FFmpeg inspection on a worker thread without blocking rendering.
    pub fn probe_dimensions(path: impl AsRef<Path>) -> Result<(u32, u32), String> {
        let path = path.as_ref();
        if !path.is_file() {
            return Err(format!("No se encontró el vídeo: {}", path.display()));
        }
        let (width, height, _) = probe_video_info(path)?;
        Ok((width, height))
    }

    pub fn probe_video_info(path: impl AsRef<Path>) -> Result<(u32, u32, f64), String> {
        let path = path.as_ref();
        if !path.is_file() {
            return Err(format!("No se encontró el vídeo: {}", path.display()));
        }
        probe_video_info(path)
    }

    pub fn new_with_dimensions(
        path: impl AsRef<Path>,
        dimensions: (u32, u32),
        can_skip: bool,
        for_mid_song: bool,
        should_loop: bool,
        play_on_load: bool,
        antialiasing: bool,
    ) -> Result<Self, String> {
        Self::new_with_video_info(
            path,
            (dimensions.0, dimensions.1, 30.0),
            can_skip,
            for_mid_song,
            should_loop,
            play_on_load,
            antialiasing,
        )
    }

    pub fn new_with_video_info(
        path: impl AsRef<Path>,
        video_info: (u32, u32, f64),
        can_skip: bool,
        for_mid_song: bool,
        should_loop: bool,
        play_on_load: bool,
        antialiasing: bool,
    ) -> Result<Self, String> {
        let path = path.as_ref().to_path_buf();
        if !path.is_file() {
            return Err(format!("No se encontró el vídeo: {}", path.display()));
        }
        let (source_width, source_height, fps) = video_info;
        if source_width < 2 || source_height < 2 {
            return Err("El vídeo tiene dimensiones inválidas.".to_string());
        }
        let scale = (MAX_VIDEO_DIMENSION as f32 / source_width as f32)
            .min(MAX_VIDEO_DIMENSION as f32 / source_height as f32)
            .min(1.0);
        let width = ((source_width as f32 * scale).round() as u32).max(2) & !1;
        let height = ((source_height as f32 * scale).round() as u32).max(2) & !1;

        let mut player = Self {
            path,
            width,
            height,
            fps: if fps.is_finite() && (1.0..=240.0).contains(&fps) {
                fps
            } else {
                30.0
            },
            playback_start_frame: 0,
            decoder_start_position_ms: 0.0,
            displayed_frame_index: None,
            pending_frame: None,
            needs_resync: false,
            texture: None,
            receiver: None,
            child: None,
            reader_thread: None,
            decoder_gate: None,
            pending_dimensions: None,
            last_error: None,
            should_loop,
            can_skip,
            for_mid_song,
            playing: false,
            paused: false,
            finished: false,
            skip_hold: 0.0,
        };

        if play_on_load {
            player.play()?;
        }
        if let Some(texture) = player.texture.as_ref() {
            texture.set_filter(if antialiasing {
                FilterMode::Linear
            } else {
                FilterMode::Nearest
            });
        }
        Ok(player)
    }

    /// Start decoding before the song starts. The first frame is uploaded to
    /// the GPU by poll_preload(), while playback remains visually inactive.
    pub fn preload(&mut self) -> Result<(), String> {
        if self.child.is_none() {
            self.start_decoder(0.0)?;
        }
        Ok(())
    }

    /// Keep the uploaded first frame but stop decoding until play() is called.
    /// This prevents the video from advancing during the song countdown.
    pub fn finish_preload(&mut self) {
        self.stop_decoder();
        self.displayed_frame_index = Some(0);
        self.pending_frame = None;
        self.playback_start_frame = 0;
        self.decoder_start_position_ms = 0.0;
        self.playing = false;
        self.paused = false;
        self.skip_hold = 0.0;
    }

    /// Poll one decoded frame on the render thread and create its GPU texture.
    pub fn poll_preload(&mut self, antialiasing: bool) -> Result<bool, String> {
        if self.texture.is_some() {
            return Ok(true);
        }
        let Some(receiver) = self.receiver.as_ref() else {
            return Ok(false);
        };
        match receiver.try_recv() {
            Ok(DecodedFrame::Pixels { index, pixels }) => {
                let texture = Texture2D::from_rgba8(self.width as u16, self.height as u16, &pixels);
                self.displayed_frame_index = Some(index);
                texture.set_filter(if antialiasing {
                    FilterMode::Linear
                } else {
                    FilterMode::Nearest
                });
                self.texture = Some(texture);
                Ok(true)
            }
            Ok(DecodedFrame::End) | Err(TryRecvError::Disconnected) => Err(format!(
                "FFmpeg terminó antes del primer fotograma: {}",
                self.path.display()
            )),
            Err(TryRecvError::Empty) => Ok(false),
        }
    }

    pub fn configure(&mut self, can_skip: bool, for_mid_song: bool, should_loop: bool) {
        self.can_skip = can_skip;
        self.for_mid_song = for_mid_song;
        self.should_loop = should_loop;
    }

    pub fn play(&mut self) -> Result<(), String> {
        if self.finished {
            self.finished = false;
            self.texture = None;
        }
        self.paused = false;
        self.playing = true;

        // The background probe may still be running. update() will launch the
        // decoder as soon as the dimensions arrive.
        if self.pending_dimensions.is_some() {
            return Ok(());
        }
        if self.child.is_none() {
            self.start_decoder(0.0)?;
        }
        Ok(())
    }

    pub fn pause(&mut self) {
        self.paused = true;
        // Stop the reader at a frame boundary and discard frames already
        // decoded ahead of the currently displayed texture.
        if let Some(gate) = self.decoder_gate.as_ref() {
            set_decoder_running(gate, false);
        }
        if let Some(receiver) = self.receiver.as_ref() {
            loop {
                match receiver.try_recv() {
                    Ok(DecodedFrame::Pixels { .. }) => {}
                    Ok(DecodedFrame::End)
                    | Err(TryRecvError::Empty)
                    | Err(TryRecvError::Disconnected) => break,
                }
            }
        }
    }

    pub fn resume(&mut self) {
        if !self.finished {
            self.paused = false;
            self.playing = true;
            // Reopen from the authoritative song timestamp on the next update.
            // Resuming a stale raw-frame queue was the source of pause drift.
            self.needs_resync = true;
        }
    }

    pub fn stop(&mut self) {
        self.finished = true;
        self.playing = false;
        self.paused = false;
        self.stop_decoder();
    }

    pub fn update(
        &mut self,
        elapsed: f32,
        skip_held: bool,
        antialiasing: bool,
        target_position_ms: f64,
    ) {
        if self.finished {
            return;
        }

        if let Some(result) = self.pending_dimensions.as_ref().map(|rx| rx.try_recv()) {
            match result {
                Ok(Ok((source_width, source_height, fps))) => {
                    self.pending_dimensions = None;
                    self.fps = if fps.is_finite() && (1.0..=240.0).contains(&fps) {
                        fps
                    } else {
                        30.0
                    };
                    if source_width < 2 || source_height < 2 {
                        self.fail("El vídeo tiene dimensiones inválidas.".to_string());
                        return;
                    }
                    let scale = (MAX_VIDEO_DIMENSION as f32 / source_width as f32)
                        .min(MAX_VIDEO_DIMENSION as f32 / source_height as f32)
                        .min(1.0);
                    self.width = ((source_width as f32 * scale).round() as u32).max(2) & !1;
                    self.height = ((source_height as f32 * scale).round() as u32).max(2) & !1;
                    if self.playing {
                        if let Err(error) = self.start_decoder(target_position_ms) {
                            self.fail(error);
                            return;
                        }
                    }
                }
                Ok(Err(error)) => {
                    self.fail(error);
                    return;
                }
                Err(TryRecvError::Disconnected) => {
                    self.fail("FFmpeg probe worker stopped unexpectedly.".to_string());
                    return;
                }
                Err(TryRecvError::Empty) => {}
            }
        }

        if !self.playing {
            return;
        }

        if self.needs_resync && self.pending_dimensions.is_none() {
            if let Err(error) = self.start_decoder(target_position_ms) {
                self.fail(error);
                return;
            }
            self.needs_resync = false;
        }

        if self.can_skip {
            if skip_held {
                self.skip_hold = (self.skip_hold + elapsed.max(0.0)).min(SKIP_HOLD_SECONDS);
            } else {
                self.skip_hold = (self.skip_hold - elapsed.max(0.0) * 3.0).max(0.0);
            }
            if self.skip_hold >= SKIP_HOLD_SECONDS {
                self.stop();
                return;
            }
        }

        if self.paused {
            return;
        }

        // Only add the time elapsed since the current decoder seek point.
        let elapsed_since_seek = (target_position_ms - self.decoder_start_position_ms).max(0.0);
        let target_frame =
            frame_index_at_time(self.playback_start_frame, self.fps, elapsed_since_seek);
        let mut latest: Option<(u64, Vec<u8>)> = None;
        let mut ended = false;

        loop {
            let next = if self.pending_frame.is_some() {
                self.pending_frame.take()
            } else if let Some(receiver) = self.receiver.as_ref() {
                match receiver.try_recv() {
                    Ok(frame) => Some(frame),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => {
                        ended = true;
                        None
                    }
                }
            } else {
                None
            };

            let Some(next) = next else {
                break;
            };
            match next {
                DecodedFrame::Pixels { index, pixels } if index <= target_frame => {
                    latest = Some((index, pixels));
                }
                DecodedFrame::Pixels { index, pixels } => {
                    // Keep future frames queued locally until the song clock
                    // reaches them; they must never be displayed early.
                    self.pending_frame = Some(DecodedFrame::Pixels { index, pixels });
                    break;
                }
                DecodedFrame::End => {
                    ended = true;
                    break;
                }
            }
        }

        if let Some((index, frame)) = latest {
            if let Some(texture) = self.texture.as_ref() {
                texture.update_from_bytes(self.width, self.height, &frame);
            } else {
                let texture = Texture2D::from_rgba8(self.width as u16, self.height as u16, &frame);
                texture.set_filter(if antialiasing {
                    FilterMode::Linear
                } else {
                    FilterMode::Nearest
                });
                self.texture = Some(texture);
            }
            self.displayed_frame_index = Some(index);
        }

        if ended {
            self.finished = true;
            self.playing = false;
            self.stop_decoder();
        }
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    pub fn take_error(&mut self) -> Option<String> {
        self.last_error.take()
    }

    fn fail(&mut self, error: String) {
        self.last_error = Some(error);
        self.finished = true;
        self.playing = false;
        self.stop_decoder();
    }

    pub fn skip_progress(&self) -> f32 {
        (self.skip_hold / SKIP_HOLD_SECONDS).clamp(0.0, 1.0)
    }

    pub fn draw(&self) {
        if self.finished || !self.playing {
            return;
        }
        if !self.for_mid_song {
            draw_rectangle(0.0, 0.0, 1280.0, 720.0, BLACK);
        }
        if let Some(texture) = self.texture.as_ref() {
            // Psych VideoSprite scales to the game width and preserves aspect ratio.
            let display_width = 1280.0;
            let display_height = display_width * self.height as f32 / self.width as f32;
            let y = (720.0 - display_height) * 0.5;
            draw_texture_ex(
                texture,
                0.0,
                y,
                WHITE,
                DrawTextureParams {
                    dest_size: Some(Vec2::new(display_width, display_height)),
                    ..Default::default()
                },
            );
        }
        if self.can_skip {
            let progress = self.skip_progress();
            let center_x = 1190.0;
            let center_y = 660.0;
            draw_circle(center_x, center_y, 22.0, Color::new(0.0, 0.0, 0.0, 0.55));
            draw_circle_lines(
                center_x,
                center_y,
                20.0,
                3.0,
                Color::new(1.0, 1.0, 1.0, 0.9),
            );
            if progress > 0.0 {
                draw_circle(
                    center_x,
                    center_y,
                    12.0 * progress,
                    Color::new(1.0, 1.0, 1.0, 0.9),
                );
            }
        }
    }

    fn start_decoder(&mut self, target_position_ms: f64) -> Result<(), String> {
        self.stop_decoder();
        let ffmpeg = find_tool("ffmpeg", "RUST_ENGINE_FFMPEG");
        let mut command = Command::new(&ffmpeg);
        // AV1 decoding can otherwise create a large worker pool and starve
        // the game loop on low-core CPUs.
        command.args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-threads",
            "1",
            "-filter_threads",
            "1",
        ]);
        let start_frame = frame_index_at_time(0, self.fps, target_position_ms);
        let seek_seconds = start_frame as f64 / self.fps.max(1.0);
        if seek_seconds > 0.0 {
            command.arg("-ss").arg(format!("{seek_seconds:.6}"));
        }
        if self.should_loop {
            command.args(["-stream_loop", "-1"]);
        }
        command.arg("-i").arg(&self.path);
        command
            .args([
                "-an",
                "-sn",
                "-dn",
                "-vf",
                &format!("scale={}:{}", self.width, self.height),
                "-pix_fmt",
                "rgba",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .stdin(Stdio::null());

        let mut child = command.spawn().map_err(|error| {
            format!("No se pudo iniciar FFmpeg ({}) : {error}", ffmpeg.display())
        })?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "FFmpeg no abrió su salida de vídeo.".to_string())?;

        let (sender, receiver) = mpsc::sync_channel(FRAME_QUEUE_CAPACITY);
        let width = self.width as usize;
        let height = self.height as usize;
        let frame_bytes = width
            .checked_mul(height)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(|| "La resolución del vídeo es demasiado grande.".to_string())?;

        let gate = Arc::new((Mutex::new(!self.paused), Condvar::new()));
        let reader_gate = Arc::clone(&gate);
        let reader_thread = thread::spawn(move || {
            read_video_frames(stdout, sender, frame_bytes, reader_gate, start_frame);
        });

        self.child = Some(child);
        self.receiver = Some(receiver);
        self.reader_thread = Some(reader_thread);
        self.decoder_gate = Some(gate);
        self.playback_start_frame = start_frame;
        self.decoder_start_position_ms = target_position_ms.max(0.0);
        self.pending_frame = None;
        self.needs_resync = false;
        Ok(())
    }

    fn stop_decoder(&mut self) {
        self.pending_dimensions = None;
        self.receiver = None;
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(gate) = self.decoder_gate.take() {
            // Wake a reader waiting on pause so it can observe the closed pipe.
            set_decoder_running(&gate, true);
        }
        if let Some(thread) = self.reader_thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        self.stop_decoder();
    }
}

type DecoderGate = Arc<(Mutex<bool>, Condvar)>;

fn set_decoder_running(gate: &DecoderGate, running: bool) {
    if let Ok(mut state) = gate.0.lock() {
        *state = running;
        if running {
            gate.1.notify_all();
        }
    }
}

fn wait_until_decoder_running(gate: &DecoderGate) -> bool {
    let Ok(mut running) = gate.0.lock() else {
        return false;
    };
    while !*running {
        let Ok(next) = gate.1.wait(running) else {
            return false;
        };
        running = next;
    }
    true
}

// try_send never blocks while holding the gate mutex. This makes pause atomic
// with respect to queue insertion: no stale frame can be enqueued afterwards.
fn send_decoded_frame(
    sender: &SyncSender<DecodedFrame>,
    gate: &DecoderGate,
    mut frame: DecodedFrame,
) -> bool {
    loop {
        let Ok(running) = gate.0.lock() else {
            return false;
        };
        let mut running = running;
        while !*running {
            let Ok(next) = gate.1.wait(running) else {
                return false;
            };
            running = next;
        }
        match sender.try_send(frame) {
            Ok(()) => return true,
            Err(TrySendError::Disconnected(_)) => return false,
            Err(TrySendError::Full(returned)) => {
                frame = returned;
                drop(running);
                thread::sleep(Duration::from_millis(1));
            }
        }
    }
}

fn read_video_frames<R: Read>(
    mut reader: R,
    sender: SyncSender<DecodedFrame>,
    frame_bytes: usize,
    gate: DecoderGate,
    start_frame: u64,
) {
    let mut frame_index = start_frame;
    loop {
        if !wait_until_decoder_running(&gate) {
            break;
        }
        let mut frame = vec![0u8; frame_bytes];
        match reader.read_exact(&mut frame) {
            Ok(()) => {
                let decoded = DecodedFrame::Pixels {
                    index: frame_index,
                    pixels: frame,
                };
                if !send_decoded_frame(&sender, &gate, decoded) {
                    break;
                }
                frame_index = frame_index.saturating_add(1);
            }
            Err(error) if error.kind() == ErrorKind::UnexpectedEof => {
                let _ = send_decoded_frame(&sender, &gate, DecodedFrame::End);
                break;
            }
            Err(_) => {
                let _ = send_decoded_frame(&sender, &gate, DecodedFrame::End);
                break;
            }
        }
    }
}

fn frame_index_at_time(start_frame: u64, fps: f64, position_ms: f64) -> u64 {
    if !fps.is_finite() || fps <= 0.0 || !position_ms.is_finite() || position_ms <= 0.0 {
        return start_frame;
    }
    start_frame.saturating_add((position_ms * fps / 1000.0).floor() as u64)
}

fn probe_video_info(path: &Path) -> Result<(u32, u32, f64), String> {
    // Prefer ffprobe's exact rational frame rate when the companion binary is
    // available. Some portable FFmpeg builds omit ffprobe, so retain the
    // FFmpeg diagnostic parser below as a fallback.
    if let Some(info) = probe_video_info_ffprobe(path) {
        return Ok(info);
    }

    // FFmpeg reports dimensions on its input stream line. This avoids shipping
    // a second 200+ MiB ffprobe binary with the portable game.
    let ffmpeg = find_tool("ffmpeg", "RUST_ENGINE_FFMPEG");
    let output = Command::new(&ffmpeg)
        .args([
            "-hide_banner",
            "-threads",
            "1",
            "-filter_threads",
            "1",
            "-i",
        ])
        .arg(path)
        .args(["-frames:v", "1", "-f", "null", "-"])
        .output()
        .map_err(|error| format!("No se pudo iniciar FFmpeg ({}): {error}", ffmpeg.display()))?;

    let diagnostic = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(format!(
            "FFmpeg no pudo abrir {}: {}",
            path.display(),
            diagnostic.trim()
        ));
    }

    let video_line = diagnostic.lines().find(|line| line.contains("Video:"));
    let Some(video_line) = video_line else {
        return Err(format!(
            "El archivo no contiene una pista de vídeo válida: {}",
            path.display()
        ));
    };

    let video = video_line
        .split_once("Video:")
        .map(|(_, value)| value)
        .unwrap_or("");
    let dimensions = video
        .split(|character: char| {
            character == ','
                || character == '['
                || character == ']'
                || character == '('
                || character == ')'
        })
        .flat_map(str::split_whitespace)
        .find_map(|token| {
            let (width, height) = token.split_once('x')?;
            let width = width.parse::<u32>().ok()?;
            let height = height.parse::<u32>().ok()?;
            (width > 1 && height > 1).then_some((width, height))
        });
    let Some((width, height)) = dimensions else {
        return Err(format!(
            "No se pudieron leer las dimensiones del vídeo: {}",
            path.display()
        ));
    };

    let fps = video
        .split(',')
        .find_map(|part| {
            let mut words = part.split_whitespace();
            let value = words.next()?.parse::<f64>().ok()?;
            (words.next() == Some("fps")).then_some(value)
        })
        .filter(|fps| fps.is_finite() && (1.0..=240.0).contains(fps))
        .unwrap_or(30.0);

    Ok((width, height, fps))
}

fn probe_video_info_ffprobe(path: &Path) -> Option<(u32, u32, f64)> {
    let ffprobe = find_tool("ffprobe", "RUST_ENGINE_FFPROBE");
    let output = Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,avg_frame_rate",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }

    let line = String::from_utf8_lossy(&output.stdout);
    let mut fields = line.trim().split(',');
    let width = fields.next()?.parse::<u32>().ok()?;
    let height = fields.next()?.parse::<u32>().ok()?;
    let rate = fields.next()?;
    let (numerator, denominator) = rate.split_once('/')?;
    let numerator = numerator.parse::<f64>().ok()?;
    let denominator = denominator.parse::<f64>().ok()?;
    let fps = numerator / denominator.max(1.0);
    if width > 1 && height > 1 && fps.is_finite() && (1.0..=240.0).contains(&fps) {
        Some((width, height, fps))
    } else {
        None
    }
}

fn find_tool(name: &str, env_name: &str) -> PathBuf {
    if let Some(path) = std::env::var_os(env_name)
        .map(PathBuf::from)
        .filter(|path| path.is_file())
    {
        return path;
    }

    let executable_dir = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf));
    if let Some(dir) = executable_dir {
        for candidate in [
            dir.join(format!("{name}.exe")),
            dir.join("tools").join(format!("{name}.exe")),
            dir.join("ffmpeg").join("bin").join(format!("{name}.exe")),
        ] {
            if candidate.is_file() {
                return candidate;
            }
        }
    }

    if let Some(paths) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&paths) {
            let candidate = directory.join(format!("{name}.exe"));
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    PathBuf::from(format!("{name}.exe"))
}

#[cfg(test)]
mod tests {
    use super::{frame_index_at_time, probe_video_info};
    use std::path::PathBuf;

    #[test]
    fn decoder_does_not_enqueue_frames_while_paused_and_resumes_cleanly() {
        use super::{DecodedFrame, DecoderGate, send_decoded_frame, set_decoder_running};
        use std::sync::{Arc, Condvar, Mutex, mpsc};
        use std::thread;
        use std::time::Duration;

        let gate: DecoderGate = Arc::new((Mutex::new(false), Condvar::new()));
        let (sender, receiver) = mpsc::sync_channel(1);
        let worker_gate = Arc::clone(&gate);
        let worker = thread::spawn(move || {
            send_decoded_frame(
                &sender,
                &worker_gate,
                DecodedFrame::Pixels {
                    index: 5,
                    pixels: vec![42],
                },
            )
        });

        thread::sleep(Duration::from_millis(10));
        assert!(matches!(
            receiver.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        set_decoder_running(&gate, true);
        assert!(matches!(
            receiver.recv_timeout(Duration::from_secs(1)),
            Ok(DecodedFrame::Pixels { index: 5, pixels: frame }) if frame == vec![42]
        ));
        assert!(worker.join().unwrap());
    }

    #[test]
    fn ffmpeg_probe_reads_vocaloid_video_dimensions_when_fixture_is_configured() {
        let Some(path) = std::env::var_os("RUST_ENGINE_TEST_VIDEO") else {
            return;
        };
        let (width, height, fps) = probe_video_info(&PathBuf::from(path))
            .expect("FFmpeg should probe the configured video fixture");
        assert_eq!((width, height), (480, 360));
        assert!((fps - 30.0).abs() < 1.0);
    }

    #[test]
    fn ffprobe_reports_kyu_kurarin_source_rate_when_fixture_is_configured() {
        let Some(path) = std::env::var_os("RUST_ENGINE_TEST_KYU_VIDEO") else {
            return;
        };
        let (_, _, fps) = probe_video_info(&PathBuf::from(path))
            .expect("video probe should read the configured Kyu-kurarin fixture");
        assert!((fps - 29.333).abs() < 0.01, "unexpected source FPS: {fps}");
    }

    #[test]
    fn authoritative_song_clock_maps_to_source_frame_indices() {
        let fps = 29.333;
        assert_eq!(frame_index_at_time(0, fps, 0.0), 0);
        assert_eq!(frame_index_at_time(0, fps, 1_000.0), 29);
        assert_eq!(frame_index_at_time(0, fps, 10_000.0), 293);
        assert_eq!(frame_index_at_time(120, fps, 1_000.0), 149);
        assert_eq!(frame_index_at_time(120, fps, -50.0), 120);

        // After seeking to 10s, the first update remains at frame 293.
        let seek_frame = frame_index_at_time(0, fps, 10_000.0);
        assert_eq!(seek_frame, 293);
        assert_eq!(frame_index_at_time(seek_frame, fps, 0.0), 293);
        assert_eq!(frame_index_at_time(seek_frame, fps, 100.0), 295);
    }
}
