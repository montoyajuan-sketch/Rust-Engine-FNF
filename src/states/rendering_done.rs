//! "Rendering Complete" screen shown after the classic renderer stops.
//!
//! Mirrors JS Engine's `RenderingDoneSubState`: an animated checker over the
//! cyan `aboutMenu` background, the song/frames/time summary and a prompt to
//! continue. Folder renders reuse the same screen between charts and show a
//! batch summary when the queue finishes.

use macroquad::prelude::*;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::backend::game_renderer::RenderSummary;
use crate::backend::mod_support;
use crate::canvas::{CANVAS_HEIGHT, CANVAS_WIDTH};
use crate::states::input::ControlInputFrame;

const GOLD: Color = Color::new(0.72, 0.53, 0.04, 1.0);
const PANEL: Color = Color::new(0.015, 0.05, 0.06, 0.72);

#[derive(Clone, Debug)]
pub struct BatchInfo {
    /// 1-based index of the chart that just finished.
    pub current: usize,
    pub total: usize,
    pub rendered: usize,
    pub failed: usize,
    pub total_frames: u64,
    pub total_time: Duration,
    pub finished: bool,
    pub next_song: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderingDoneAction {
    Wait,
    Continue,
    Cancel,
}

pub struct RenderingDoneState {
    title: &'static str,
    song: Option<String>,
    frames: u64,
    fps: i32,
    elapsed: Duration,
    output: PathBuf,
    date: String,
    batch: Option<BatchInfo>,
    auto_continue_after: Option<f32>,
    auto_timer: f32,
    timer: f32,
    background: Option<Texture2D>,
    checker: Option<Texture2D>,
    font: Option<Font>,
}

impl RenderingDoneState {
    pub async fn single(summary: RenderSummary, font: Option<Font>) -> Self {
        Self::build(
            "Rendering Complete!",
            Some(summary.song),
            summary.frames,
            summary.fps,
            summary.elapsed,
            summary.directory,
            None,
            None,
            font,
        )
        .await
    }

    pub async fn batch_song(
        summary: RenderSummary,
        batch: BatchInfo,
        auto_continue_after: Option<f32>,
        font: Option<Font>,
    ) -> Self {
        Self::build(
            "Rendering Complete!",
            Some(summary.song),
            summary.frames,
            summary.fps,
            summary.elapsed,
            summary.directory,
            Some(batch),
            auto_continue_after,
            font,
        )
        .await
    }

    pub async fn batch_final(batch: BatchInfo, output_root: PathBuf, font: Option<Font>) -> Self {
        let elapsed = batch.total_time;
        Self::build(
            "Folder Rendering Complete!",
            None,
            0,
            0,
            elapsed,
            output_root,
            Some(batch),
            None,
            font,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn build(
        title: &'static str,
        song: Option<String>,
        frames: u64,
        fps: i32,
        elapsed: Duration,
        output: PathBuf,
        batch: Option<BatchInfo>,
        auto_continue_after: Option<f32>,
        font: Option<Font>,
    ) -> Self {
        let background = mod_support::load_texture("assets/images/aboutMenu.png")
            .await
            .ok();
        if let Some(texture) = background.as_ref() {
            texture.set_filter(FilterMode::Linear);
        }
        let checker = mod_support::load_texture("assets/images/checker.png")
            .await
            .ok();
        if let Some(texture) = checker.as_ref() {
            texture.set_filter(FilterMode::Linear);
        }
        Self {
            title,
            song,
            frames,
            fps,
            elapsed,
            output,
            date: format_utc_now(),
            batch,
            auto_continue_after,
            auto_timer: 0.0,
            timer: 0.0,
            background,
            checker,
            font,
        }
    }

    pub fn output(&self) -> &PathBuf {
        &self.output
    }

    /// Returns true when the user asked to continue before the automatic
    /// folder-render timer elapsed.
    pub fn update(&mut self, dt: f32, input: ControlInputFrame) -> RenderingDoneAction {
        let dt = dt.max(0.0);
        self.timer += dt;
        self.auto_timer += dt;
        // A short guard keeps the ACCEPT that ended the song from skipping the
        // screen immediately.
        if self.timer < 0.45 {
            return RenderingDoneAction::Wait;
        }
        if input.back_pressed || is_key_pressed(KeyCode::Escape) {
            // ESC only stops folder batches that still have charts left. On a
            // finished render it simply dismisses the summary.
            if self.batch.as_ref().is_some_and(|batch| !batch.finished) {
                return RenderingDoneAction::Cancel;
            }
            return RenderingDoneAction::Continue;
        }
        if input.accept_pressed
            || input.space_pressed
            || is_key_pressed(KeyCode::Enter)
            || is_key_pressed(KeyCode::KpEnter)
        {
            return RenderingDoneAction::Continue;
        }
        if self
            .auto_continue_after
            .is_some_and(|seconds| self.auto_timer >= seconds)
        {
            return RenderingDoneAction::Continue;
        }
        RenderingDoneAction::Wait
    }

    pub fn draw(&self) {
        let fade = (self.timer / 0.45).clamp(0.0, 1.0);
        let fade = 1.0 - (1.0 - fade).powi(3);

        if let Some(background) = self.background.as_ref() {
            draw_texture_ex(
                background,
                -CANVAS_WIDTH * 0.05,
                -CANVAS_HEIGHT * 0.05,
                Color::new(0.0, 1.0, 1.0, fade),
                DrawTextureParams {
                    dest_size: Some(vec2(CANVAS_WIDTH * 1.1, CANVAS_HEIGHT * 1.1)),
                    ..Default::default()
                },
            );
        } else {
            clear_background(Color::new(0.0, 0.72, 0.76, fade));
        }

        self.draw_checker(fade);

        let title_fade = ((self.timer - 0.15) / 0.45).clamp(0.0, 1.0);
        let text_fade = ((self.timer - 0.28) / 0.45).clamp(0.0, 1.0);
        self.draw_title(title_fade);

        if let Some(batch) = self.batch.as_ref() {
            self.draw_batch_panel(batch, text_fade);
        } else {
            self.draw_single_panel(text_fade);
        }
        self.draw_footer(text_fade);
    }

    fn draw_checker(&self, fade: f32) {
        let Some(checker) = self.checker.as_ref() else {
            return;
        };
        const TILE: f32 = 480.0;
        let offset_x = (self.timer * 27.0) % TILE;
        let offset_y = (self.timer * 9.6) % TILE;
        let color = Color::new(GOLD.r, GOLD.g, GOLD.b, 0.2 * fade);
        let mut y = -TILE + offset_y;
        while y < CANVAS_HEIGHT + TILE {
            let mut x = -TILE + offset_x;
            while x < CANVAS_WIDTH + TILE {
                draw_texture_ex(
                    checker,
                    x,
                    y,
                    color,
                    DrawTextureParams {
                        dest_size: Some(vec2(TILE, TILE)),
                        ..Default::default()
                    },
                );
                x += TILE;
            }
            y += TILE;
        }
    }

    fn draw_title(&self, alpha: f32) {
        if alpha <= 0.0 {
            return;
        }
        let size = if self.batch.as_ref().is_some_and(|batch| batch.finished) {
            52.0
        } else {
            58.0
        };
        let text_height = measure_text(self.title, self.font.as_ref(), size as u16, 1.0).height;
        let y = 88.0 + text_height;
        draw_outlined_centered(
            self.title,
            y,
            size,
            Color::new(1.0, 1.0, 1.0, alpha),
            alpha,
            self.font.as_ref(),
            3.0,
        );
        // Gold underline that grows while the title fades in.
        let line_width = 340.0 * alpha;
        draw_rectangle(
            (CANVAS_WIDTH - line_width) * 0.5,
            y + 12.0,
            line_width,
            3.0,
            Color::new(GOLD.r, GOLD.g, GOLD.b, 0.85 * alpha),
        );
    }

    fn draw_single_panel(&self, alpha: f32) {
        if alpha <= 0.0 {
            return;
        }
        self.panel(190.0, 190.0, 900.0, 268.0, alpha);

        let song = self.song.as_deref().unwrap_or("Unknown song");
        draw_outlined_centered(
            &format!("Song: {song}"),
            252.0,
            34.0,
            Color::new(1.0, 1.0, 1.0, alpha),
            alpha,
            self.font.as_ref(),
            2.0,
        );
        draw_outlined_centered(
            &format!("Frames: {} at {} FPS", self.frames, self.fps),
            310.0,
            28.0,
            Color::new(0.93, 0.95, 0.98, alpha),
            alpha,
            self.font.as_ref(),
            2.0,
        );
        draw_outlined_centered(
            &format!("Time Taken: {}", format_duration(self.elapsed)),
            355.0,
            28.0,
            Color::new(0.93, 0.95, 0.98, alpha),
            alpha,
            self.font.as_ref(),
            2.0,
        );
        draw_outlined_centered(
            &format!("Rendering finished on {}", self.date),
            400.0,
            24.0,
            Color::new(0.78, 0.92, 0.95, alpha),
            alpha,
            self.font.as_ref(),
            2.0,
        );
        draw_outlined_centered(
            &format!("Saved to: {}", display_path(&self.output)),
            444.0,
            23.0,
            Color::new(1.0, 0.86, 0.35, alpha),
            alpha,
            self.font.as_ref(),
            2.0,
        );
    }

    fn draw_batch_panel(&self, batch: &BatchInfo, alpha: f32) {
        if alpha <= 0.0 {
            return;
        }
        let height = if batch.finished { 292.0 } else { 248.0 };
        self.panel(190.0, 190.0, 900.0, height, alpha);

        if batch.finished {
            draw_outlined_centered(
                &format!(
                    "{} {} rendered",
                    batch.rendered,
                    plural(batch.rendered, "chart")
                ),
                252.0,
                34.0,
                Color::new(1.0, 1.0, 1.0, alpha),
                alpha,
                self.font.as_ref(),
                2.0,
            );
            let failed_color = if batch.failed > 0 {
                Color::new(1.0, 0.55, 0.45, alpha)
            } else {
                Color::new(0.93, 0.95, 0.98, alpha)
            };
            draw_outlined_centered(
                &format!(
                    "{} failed  |  {} frames  |  {}",
                    batch.failed,
                    batch.total_frames,
                    format_duration(batch.total_time)
                ),
                306.0,
                27.0,
                failed_color,
                alpha,
                self.font.as_ref(),
                2.0,
            );
            self.draw_progress_squares(batch, 350.0, alpha);
            draw_outlined_centered(
                &format!("Saved under: {}", display_path(&self.output)),
                414.0,
                23.0,
                Color::new(1.0, 0.86, 0.35, alpha),
                alpha,
                self.font.as_ref(),
                2.0,
            );
            draw_outlined_centered(
                "Every chart was rendered with the current Game Rendering settings.",
                452.0,
                21.0,
                Color::new(0.78, 0.92, 0.95, alpha),
                alpha,
                self.font.as_ref(),
                1.5,
            );
        } else {
            let song = self.song.as_deref().unwrap_or("Unknown song");
            draw_outlined_centered(
                &format!("Song: {song}"),
                250.0,
                32.0,
                Color::new(1.0, 1.0, 1.0, alpha),
                alpha,
                self.font.as_ref(),
                2.0,
            );
            draw_outlined_centered(
                &format!("Chart {} of {}", batch.current, batch.total),
                298.0,
                27.0,
                Color::new(0.93, 0.95, 0.98, alpha),
                alpha,
                self.font.as_ref(),
                2.0,
            );
            draw_outlined_centered(
                &format!(
                    "{} frames  |  {}  |  {} rendered, {} failed",
                    self.frames,
                    format_duration(self.elapsed),
                    batch.rendered,
                    batch.failed
                ),
                340.0,
                24.0,
                Color::new(0.78, 0.92, 0.95, alpha),
                alpha,
                self.font.as_ref(),
                2.0,
            );
            self.draw_progress_squares(batch, 382.0, alpha);
            if let Some(next) = batch.next_song.as_deref() {
                draw_outlined_centered(
                    &format!("Next: {next}"),
                    430.0,
                    22.0,
                    Color::new(1.0, 0.86, 0.35, alpha),
                    alpha,
                    self.font.as_ref(),
                    1.5,
                );
            }
        }
    }

    fn draw_progress_squares(&self, batch: &BatchInfo, y: f32, alpha: f32) {
        if batch.total == 0 {
            return;
        }
        const GAP: f32 = 5.0;
        let available = 720.0;
        let size = ((available - GAP * (batch.total.saturating_sub(1) as f32))
            / batch.total as f32)
            .clamp(3.0, 12.0);
        let width = size * batch.total as f32 + GAP * (batch.total.saturating_sub(1) as f32);
        let mut x = (CANVAS_WIDTH - width) * 0.5;
        for index in 0..batch.total {
            let color = if index < batch.rendered {
                Color::new(0.48, 0.92, 0.55, alpha)
            } else if index < batch.rendered + batch.failed {
                Color::new(0.95, 0.38, 0.32, alpha)
            } else if index == batch.rendered + batch.failed && !batch.finished {
                Color::new(1.0, 0.86, 0.35, alpha)
            } else {
                Color::new(0.25, 0.32, 0.35, alpha)
            };
            draw_rectangle(x, y, size, size, color);
            x += size + GAP;
        }
    }

    fn draw_footer(&self, alpha: f32) {
        if alpha <= 0.0 {
            return;
        }
        let blink = 0.6 + 0.4 * ((self.timer * 3.0).sin() * 0.5 + 0.5);
        let prompt =
            if self.batch.as_ref().is_some_and(|batch| batch.finished) || self.batch.is_none() {
                "Press ENTER to continue."
            } else {
                "Press ENTER to render the next chart  |  ESC to stop"
            };
        draw_outlined_centered(
            prompt,
            566.0,
            26.0,
            Color::new(1.0, 1.0, 1.0, alpha * blink),
            alpha * blink,
            self.font.as_ref(),
            2.0,
        );
        if let Some(seconds) = self.auto_continue_after {
            let remaining = (seconds - self.auto_timer).max(0.0);
            draw_outlined_centered(
                &format!("Continuing automatically in {remaining:.1}s"),
                602.0,
                20.0,
                Color::new(0.78, 0.92, 0.95, alpha * 0.9),
                alpha * 0.9,
                self.font.as_ref(),
                1.5,
            );
        }
    }

    fn panel(&self, x: f32, y: f32, width: f32, height: f32, alpha: f32) {
        draw_rectangle(
            x,
            y,
            width,
            height,
            Color::new(PANEL.r, PANEL.g, PANEL.b, PANEL.a * alpha),
        );
        draw_rectangle_lines(
            x,
            y,
            width,
            height,
            2.0,
            Color::new(GOLD.r, GOLD.g, GOLD.b, 0.65 * alpha),
        );
    }
}

fn draw_outlined_centered(
    text: &str,
    y: f32,
    size: f32,
    color: Color,
    alpha: f32,
    font: Option<&Font>,
    outline: f32,
) {
    let width = measure_text(text, font, size as u16, 1.0).width;
    let x = (CANVAS_WIDTH - width) * 0.5;
    let outline_color = Color::new(0.0, 0.0, 0.0, alpha);
    for (dx, dy) in [
        (-outline, 0.0),
        (outline, 0.0),
        (0.0, -outline),
        (0.0, outline),
        (-outline, -outline),
        (outline, -outline),
        (-outline, outline),
        (outline, outline),
    ] {
        draw_text_ex(
            text,
            x + dx,
            y + dy,
            TextParams {
                font,
                font_size: size as u16,
                color: outline_color,
                ..Default::default()
            },
        );
    }
    draw_text_ex(
        text,
        x,
        y,
        TextParams {
            font,
            font_size: size as u16,
            color,
            ..Default::default()
        },
    );
}

fn plural(count: usize, singular: &str) -> String {
    if count == 1 {
        singular.to_string()
    } else {
        format!("{singular}s")
    }
}

fn display_path(path: &std::path::Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    const MAX: usize = 62;
    if text.chars().count() <= MAX {
        return text;
    }
    let tail = text
        .chars()
        .rev()
        .take(MAX - 3)
        .collect::<String>()
        .chars()
        .rev()
        .collect::<String>();
    format!("...{tail}")
}

pub fn format_duration(duration: Duration) -> String {
    let total = duration.as_secs_f64();
    let minutes = (total / 60.0).floor() as u64;
    let seconds = total - minutes as f64 * 60.0;
    format!("{minutes:02}:{seconds:06.3}")
}

pub fn format_utc_now() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    format_utc_timestamp(seconds)
}

/// UTC timestamp without pulling a date/time crate into the build. The screen
/// labels it as UTC so it stays correct regardless of the machine timezone.
pub fn format_utc_timestamp(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let day_seconds = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = day_seconds / 3_600;
    let minute = (day_seconds % 3_600) / 60;
    let second = day_seconds % 60;
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = (z - era * 146_097) as i64;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_prime + 2) / 5 + 1) as u32;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    } as u32;
    if month <= 2 {
        year += 1;
    }
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::{display_path, format_duration, format_utc_timestamp};
    use std::path::Path;
    use std::time::Duration;

    #[test]
    fn formats_durations_as_minutes_and_seconds() {
        assert_eq!(format_duration(Duration::from_secs(0)), "00:00.000");
        assert_eq!(format_duration(Duration::from_secs(65)), "01:05.000");
        assert_eq!(format_duration(Duration::from_millis(125_430)), "02:05.430");
    }

    #[test]
    fn formats_utc_timestamps_without_external_crates() {
        assert_eq!(format_utc_timestamp(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(format_utc_timestamp(946_684_800), "2000-01-01 00:00:00 UTC");
        assert_eq!(
            format_utc_timestamp(1_767_225_600),
            "2026-01-01 00:00:00 UTC"
        );
    }

    #[test]
    fn long_paths_are_shortened_from_the_front() {
        let path = Path::new(
            "assets/gameRenders/a-very-long-modpack-name/songs/a-song-with-a-long-name/hard",
        );
        let text = display_path(path);
        assert!(text.starts_with("..."));
        assert!(text.ends_with("hard"));
        assert!(text.chars().count() <= 62);
    }
}
