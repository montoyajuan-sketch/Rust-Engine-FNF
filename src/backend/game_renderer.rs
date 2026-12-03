//! Classic/legacy gameplay renderer.
//!
//! JS Engine's Game Renderer menu can pipe raw frames to FFmpeg or save one
//! screenshot per frame (the 1.20.0 "Classic Rendering Mode"). Rust Engine
//! implements only the classic path: during a singleplayer song, each rendered
//! gameplay frame is cropped to the 16:9 canvas and written to
//! `assets/gameRenders/<song>/` so it can be assembled into a video later.
//!
//! Recording uses the same fixed simulation step as JS Engine: while a render
//! is active, each captured frame advances the song by exactly
//! `1 / target_fps` seconds instead of the real elapsed time. The game may
//! therefore render slower than real time, but the resulting screenshot
//! sequence still plays back at the requested framerate.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use image::ColorType;
use jpeg_encoder::{ColorType as JpegColorType, Encoder as JpegEncoder};
use macroquad::prelude::{Image, Rect};

pub const RENDER_OUTPUT_ROOT: &str = "assets/gameRenders";
pub const DEFAULT_TARGET_FPS: i32 = 60;
pub const DEFAULT_JPEG_QUALITY: i32 = 50;
const MAX_TARGET_FPS: i32 = 1000;
const MAX_JPEG_QUALITY: i32 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LegacyRenderSettings {
    pub enabled: bool,
    pub target_fps: i32,
    pub lossless: bool,
    pub quality: i32,
}

impl Default for LegacyRenderSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            target_fps: DEFAULT_TARGET_FPS,
            lossless: false,
            quality: DEFAULT_JPEG_QUALITY,
        }
    }
}

impl LegacyRenderSettings {
    pub fn target_fps(self) -> i32 {
        self.target_fps.clamp(1, MAX_TARGET_FPS)
    }

    pub fn jpeg_quality(self) -> u8 {
        self.quality.clamp(1, MAX_JPEG_QUALITY) as u8
    }
}

#[derive(Clone, Debug)]
pub struct RenderSummary {
    pub song: String,
    pub directory: PathBuf,
    pub frames: u64,
    pub fps: i32,
    pub elapsed: Duration,
}

#[derive(Debug)]
struct RenderSession {
    /// Stable song key used to detect song changes. It never changes while the
    /// session is alive, even when the display label does.
    song: String,
    /// Human-readable name shown on Rendering Complete.
    label: String,
    directory: PathBuf,
    settings: LegacyRenderSettings,
    next_frame: u64,
    started_at: Instant,
}

/// Owns the active classic-render session and writes its screenshot sequence.
#[derive(Debug, Default)]
pub struct LegacyGameRenderer {
    session: Option<RenderSession>,
    /// Song whose render failure was already reported. Stops a broken output
    /// folder from being retried on every frame of the same song.
    failed_song: Option<String>,
}

impl LegacyGameRenderer {
    pub fn is_recording(&self) -> bool {
        self.session.is_some()
    }

    /// Frame cap used while a recording is running. `None` lets the regular
    /// Graphics framerate option control the game.
    pub fn frame_limit(&self) -> Option<u32> {
        self.session
            .as_ref()
            .map(|session| session.settings.target_fps() as u32)
    }

    /// Simulation step for the frame currently being rendered. During a
    /// recording the song must advance by exactly this much per screenshot,
    /// regardless of how long the JPEG/PNG encode takes in real time.
    pub fn fixed_step_seconds(&self) -> Option<f32> {
        self.session
            .as_ref()
            .map(|session| 1.0 / session.settings.target_fps() as f32)
    }

    pub fn stop(&mut self) {
        self.session = None;
        self.failed_song = None;
    }

    /// Ends the active recording and returns everything the Rendering Complete
    /// screen needs. `None` means no screenshots were being recorded.
    pub fn finish(&mut self) -> Option<RenderSummary> {
        let session = self.session.take()?;
        self.failed_song = None;
        Some(RenderSummary {
            song: session.label,
            directory: session.directory,
            frames: session.next_frame,
            fps: session.settings.target_fps(),
            elapsed: session.started_at.elapsed(),
        })
    }

    /// Start, keep or stop the classic renderer for the current gameplay frame.
    ///
    /// `active` must be false for online matches, while no song is loaded and
    /// before the chart actually starts. Changing the song starts a fresh
    /// output folder, matching JS Engine's per-song render folders.
    pub fn prepare(&mut self, song: &str, settings: LegacyRenderSettings, active: bool) {
        self.prepare_labeled(song, song, settings, active);
    }

    /// Same as [`Self::prepare`], but the output folder and Rendering Complete
    /// screen use a different label. Folder renders use it to keep the song
    /// name and difficulty visible in both places.
    pub fn prepare_labeled(
        &mut self,
        song: &str,
        label: &str,
        settings: LegacyRenderSettings,
        active: bool,
    ) {
        if !active || !settings.enabled {
            self.stop();
            return;
        }
        if self.failed_song.as_deref() == Some(song) {
            return;
        }
        if self
            .session
            .as_ref()
            .is_some_and(|session| session.song == song)
        {
            return;
        }
        self.session = None;
        match start_session(song, label, settings) {
            Ok(session) => self.session = Some(session),
            Err(error) => {
                eprintln!("Classic renderer: {error}");
                self.failed_song = Some(song.to_string());
            }
        }
    }

    /// Save the current window frame, cropped to the game viewport. Returns
    /// true when a screenshot was written.
    ///
    /// `viewport` is Macroquad's game viewport. Both it and the screen
    /// readback use a bottom-left origin, so the crop can use it directly.
    pub fn capture(&mut self, screen: &Image, viewport: (i32, i32, i32, i32)) -> bool {
        let Some(session) = self.session.as_ref() else {
            return false;
        };
        let path = session.directory.join(frame_file_name(
            session.next_frame,
            session.settings.lossless,
        ));
        let settings = session.settings;
        let cropped = crop_screen(screen, viewport);
        match save_frame(&path, &cropped, settings) {
            Ok(()) => {
                if let Some(session) = self.session.as_mut() {
                    session.next_frame += 1;
                }
                true
            }
            Err(error) => {
                eprintln!("Classic renderer: {error}");
                if let Some(session) = self.session.take() {
                    self.failed_song = Some(session.song);
                }
                false
            }
        }
    }
}

fn start_session(
    song: &str,
    label: &str,
    settings: LegacyRenderSettings,
) -> Result<RenderSession, String> {
    let root = Path::new(RENDER_OUTPUT_ROOT);
    fs::create_dir_all(root)
        .map_err(|error| format!("no se pudo crear {}: {error}", root.display()))?;
    let directory = unique_session_directory(&root.join(song_folder_name(label)));
    fs::create_dir_all(&directory)
        .map_err(|error| format!("no se pudo crear {}: {error}", directory.display()))?;
    Ok(RenderSession {
        song: song.to_string(),
        label: label.to_string(),
        directory,
        settings,
        next_frame: 0,
        started_at: Instant::now(),
    })
}

fn unique_session_directory(base: &Path) -> PathBuf {
    if !base.exists() {
        return base.to_path_buf();
    }
    let parent = base.parent().unwrap_or_else(|| Path::new("."));
    let name = base
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("song");
    for suffix in 2..=9999 {
        let candidate = parent.join(format!("{name}-{suffix}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!("{name}-{}", std::process::id()))
}

fn song_folder_name(song: &str) -> String {
    let mut out = String::new();
    let mut pending_dash = false;
    for character in song.trim().to_lowercase().chars() {
        if character.is_ascii_alphanumeric() {
            if pending_dash && !out.is_empty() {
                out.push('-');
            }
            pending_dash = false;
            out.push(character);
        } else {
            pending_dash = true;
        }
    }
    if out.is_empty() {
        "song".to_string()
    } else {
        out
    }
}

fn frame_file_name(index: u64, lossless: bool) -> String {
    let extension = if lossless { "png" } else { "jpg" };
    format!("{index:07}.{extension}")
}

/// `get_screen_data` returns the whole window, including any letterboxing.
/// Crop it to the 16:9 game viewport so renders only contain gameplay.
fn crop_screen(screen: &Image, viewport: (i32, i32, i32, i32)) -> Image {
    let screen_width = screen.width as i32;
    let screen_height = screen.height as i32;
    if screen_width <= 0 || screen_height <= 0 {
        return screen.clone();
    }
    let x = viewport.0.clamp(0, screen_width - 1);
    let y = viewport.1.clamp(0, screen_height - 1);
    let width = viewport.2.clamp(1, screen_width - x);
    let height = viewport.3.clamp(1, screen_height - y);
    if x == 0 && y == 0 && width == screen_width && height == screen_height {
        screen.clone()
    } else {
        screen.sub_image(Rect::new(x as f32, y as f32, width as f32, height as f32))
    }
}

fn save_frame(path: &Path, image: &Image, settings: LegacyRenderSettings) -> Result<(), String> {
    let width = image.width as u32;
    let height = image.height as u32;
    if width == 0 || height == 0 || image.bytes.len() < (width * height * 4) as usize {
        return Err(format!(
            "fotograma vacío o incompleto para {}",
            path.display()
        ));
    }

    // Macroquad's screen readback is bottom-up; PNG/JPEG expect top-down.
    let row_bytes = width as usize * 4;
    let mut rgba = vec![0u8; row_bytes * height as usize];
    for y in 0..height as usize {
        let source = (height as usize - 1 - y) * row_bytes;
        let destination = y * row_bytes;
        rgba[destination..destination + row_bytes]
            .copy_from_slice(&image.bytes[source..source + row_bytes]);
    }

    if settings.lossless {
        image::save_buffer_with_format(
            path,
            &rgba,
            width,
            height,
            ColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .map_err(|error| format!("no se pudo guardar {}: {error}", path.display()))
    } else {
        let mut rgb = Vec::with_capacity((width * height * 3) as usize);
        for pixel in rgba.chunks_exact(4) {
            rgb.extend_from_slice(&pixel[..3]);
        }
        let file = fs::File::create(path)
            .map_err(|error| format!("no se pudo crear {}: {error}", path.display()))?;
        let mut writer = std::io::BufWriter::new(file);
        // `image`'s JPEG encoder takes ~150 ms per 720p frame; jpeg-encoder
        // does the same work in ~35 ms, which keeps the render practical.
        JpegEncoder::new(&mut writer, settings.jpeg_quality())
            .encode(&rgb, width as u16, height as u16, JpegColorType::Rgb)
            .map_err(|error| format!("no se pudo codificar {}: {error}", path.display()))?;
        writer
            .flush()
            .map_err(|error| format!("no se pudo guardar {}: {error}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        LegacyGameRenderer, LegacyRenderSettings, RenderSession, crop_screen, frame_file_name,
        save_frame, song_folder_name,
    };
    use macroquad::prelude::Image;
    use std::fs;
    use std::path::PathBuf;
    use std::time::Instant;

    fn temp_dir(name: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("rust-engine-render-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).expect("temp render directory");
        directory
    }

    fn solid_image(width: u16, height: u16, color: [u8; 4]) -> Image {
        let mut bytes = Vec::with_capacity(width as usize * height as usize * 4);
        for _ in 0..width as usize * height as usize {
            bytes.extend_from_slice(&color);
        }
        Image {
            width,
            height,
            bytes,
        }
    }

    #[test]
    fn legacy_render_settings_clamp_ranges() {
        let settings = LegacyRenderSettings {
            enabled: true,
            target_fps: 0,
            lossless: false,
            quality: 0,
        };
        assert_eq!(settings.target_fps(), 1);
        assert_eq!(settings.jpeg_quality(), 1);

        let settings = LegacyRenderSettings {
            enabled: true,
            target_fps: 5000,
            lossless: true,
            quality: 500,
        };
        assert_eq!(settings.target_fps(), 1000);
        assert_eq!(settings.jpeg_quality(), 100);
    }

    #[test]
    fn fixed_step_matches_the_requested_framerate() {
        let directory = temp_dir("fixed-step");
        let mut renderer = LegacyGameRenderer::default();
        assert_eq!(renderer.fixed_step_seconds(), None);
        renderer.session = Some(RenderSession {
            song: "Test".to_string(),
            label: "Test".to_string(),
            directory: directory.clone(),
            settings: LegacyRenderSettings {
                enabled: true,
                target_fps: 60,
                lossless: false,
                quality: 50,
            },
            next_frame: 0,
            started_at: std::time::Instant::now(),
        });
        let step = renderer.fixed_step_seconds().expect("render step");
        assert!((step - 1.0 / 60.0).abs() < 1e-6);
        renderer.session.as_mut().unwrap().settings.target_fps = 120;
        let step = renderer.fixed_step_seconds().expect("render step");
        assert!((step - 1.0 / 120.0).abs() < 1e-6);
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn song_folders_match_psych_song_slugs() {
        assert_eq!(song_folder_name("Dad Battle"), "dad-battle");
        assert_eq!(song_folder_name(" 2Hot "), "2hot");
        assert_eq!(song_folder_name("Winter Horrorland!"), "winter-horrorland");
        assert_eq!(song_folder_name("???"), "song");
    }

    #[test]
    fn frame_names_are_zero_padded_for_ffmpeg() {
        assert_eq!(frame_file_name(0, false), "0000000.jpg");
        assert_eq!(frame_file_name(42, true), "0000042.png");
        assert_eq!(frame_file_name(1_234_567, false), "1234567.jpg");
    }

    #[test]
    fn crop_screen_keeps_only_the_game_viewport() {
        let image = Image {
            width: 4,
            height: 4,
            bytes: (0..64u8).collect(),
        };
        let cropped = crop_screen(&image, (1, 1, 2, 2));
        assert_eq!(cropped.width, 2);
        assert_eq!(cropped.height, 2);
        assert_eq!(&cropped.bytes[0..4], &[20, 21, 22, 23]);
        assert_eq!(&cropped.bytes[4..8], &[24, 25, 26, 27]);
        assert_eq!(&cropped.bytes[8..12], &[36, 37, 38, 39]);
        assert_eq!(&cropped.bytes[12..16], &[40, 41, 42, 43]);

        let full = crop_screen(&image, (0, 0, 4, 4));
        assert_eq!(full.width, image.width);
        assert_eq!(full.height, image.height);
        assert_eq!(full.bytes, image.bytes);
    }

    #[test]
    fn classic_renderer_writes_png_and_jpeg_frames() {
        let directory = temp_dir("frames");
        let settings = LegacyRenderSettings {
            enabled: true,
            target_fps: 60,
            lossless: true,
            quality: 50,
        };
        let image = solid_image(2, 2, [255, 0, 0, 255]);
        let png = directory.join("frame.png");
        save_frame(&png, &image, settings).expect("PNG frame");
        let png_bytes = fs::read(&png).expect("read PNG");
        assert_eq!(&png_bytes[..8], b"\x89PNG\r\n\x1a\n");

        let settings = LegacyRenderSettings {
            lossless: false,
            ..settings
        };
        let jpeg = directory.join("frame.jpg");
        save_frame(&jpeg, &image, settings).expect("JPEG frame");
        let jpeg_bytes = fs::read(&jpeg).expect("read JPEG");
        assert_eq!(&jpeg_bytes[..2], &[0xFF, 0xD8]);
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn screen_readback_is_flipped_top_down_when_saved() {
        let directory = temp_dir("flip");
        // One column, two rows: bottom pixel red, top pixel green.
        let image = Image {
            width: 1,
            height: 2,
            bytes: vec![255, 0, 0, 255, 0, 255, 0, 255],
        };
        let path = directory.join("flip.png");
        save_frame(
            &path,
            &image,
            LegacyRenderSettings {
                enabled: true,
                target_fps: 60,
                lossless: true,
                quality: 50,
            },
        )
        .expect("flip frame");
        let decoded = image::open(&path).expect("decode flip frame").to_rgba8();
        assert_eq!(decoded.get_pixel(0, 0).0, [0, 255, 0, 255]);
        assert_eq!(decoded.get_pixel(0, 1).0, [255, 0, 0, 255]);
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn capture_advances_the_frame_sequence() {
        let directory = temp_dir("capture");
        let mut renderer = LegacyGameRenderer {
            session: Some(RenderSession {
                song: "Test".to_string(),
                label: "Test".to_string(),
                directory: directory.clone(),
                settings: LegacyRenderSettings {
                    enabled: true,
                    target_fps: 60,
                    lossless: true,
                    quality: 50,
                },
                next_frame: 0,
                started_at: Instant::now(),
            }),
            failed_song: None,
        };
        let image = solid_image(1, 1, [10, 20, 30, 255]);
        assert!(renderer.capture(&image, (0, 0, 1, 1)));
        assert!(renderer.capture(&image, (0, 0, 1, 1)));
        assert!(directory.join("0000000.png").exists());
        assert!(directory.join("0000001.png").exists());
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn finishing_a_render_reports_its_frames_and_directory() {
        let directory = temp_dir("finish");
        let mut renderer = LegacyGameRenderer {
            session: Some(RenderSession {
                song: "2Hot [Hard]".to_string(),
                label: "2Hot [Hard]".to_string(),
                directory: directory.clone(),
                settings: LegacyRenderSettings {
                    enabled: true,
                    target_fps: 120,
                    lossless: true,
                    quality: 50,
                },
                next_frame: 7,
                started_at: Instant::now(),
            }),
            failed_song: None,
        };

        let summary = renderer.finish().expect("render summary");
        assert_eq!(summary.song, "2Hot [Hard]");
        assert_eq!(summary.directory, directory);
        assert_eq!(summary.frames, 7);
        assert_eq!(summary.fps, 120);
        assert!(!renderer.is_recording());
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn broken_render_folders_stop_once_instead_of_retrying_every_frame() {
        let directory = temp_dir("broken").join("missing");
        let mut renderer = LegacyGameRenderer {
            session: Some(RenderSession {
                song: "Test".to_string(),
                label: "Test".to_string(),
                directory: directory.clone(),
                settings: LegacyRenderSettings {
                    enabled: true,
                    target_fps: 60,
                    lossless: true,
                    quality: 50,
                },
                next_frame: 0,
                started_at: Instant::now(),
            }),
            failed_song: None,
        };
        let image = solid_image(1, 1, [10, 20, 30, 255]);
        assert!(!renderer.capture(&image, (0, 0, 1, 1)));
        assert!(!renderer.is_recording());
        assert_eq!(renderer.failed_song.as_deref(), Some("Test"));
        // The same song is not retried until the renderer is reset.
        renderer.prepare(
            "Test",
            LegacyRenderSettings {
                enabled: true,
                target_fps: 60,
                lossless: true,
                quality: 50,
            },
            true,
        );
        assert!(!renderer.is_recording());
        renderer.stop();
        assert!(renderer.failed_song.is_none());
        let _ = fs::remove_dir_all(directory.parent().unwrap_or(&directory));
    }

    #[test]
    fn prepare_labeled_keeps_one_session_when_only_the_label_changes() {
        let settings = LegacyRenderSettings {
            enabled: true,
            target_fps: 60,
            lossless: true,
            quality: 50,
        };
        let mut renderer = LegacyGameRenderer::default();
        renderer.prepare_labeled("2Hot", "2Hot [Hard]", settings, true);
        let directory = renderer
            .session
            .as_ref()
            .map(|session| session.directory.clone())
            .expect("session starts");
        // A new difficulty label must not restart the capture mid-song.
        renderer.prepare_labeled("2Hot", "2Hot [Easy]", settings, true);
        assert_eq!(
            renderer
                .session
                .as_ref()
                .map(|session| session.directory.clone()),
            Some(directory.clone())
        );
        let summary = renderer.finish().expect("render summary");
        assert_eq!(summary.song, "2Hot [Hard]");
        assert_eq!(summary.directory, directory);
        let _ = fs::remove_dir_all(&directory);
    }
}
