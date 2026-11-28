use crate::backend::mod_support;
use crate::canvas::{CANVAS_HEIGHT, CANVAS_WIDTH};
use macroquad::audio::{PlaySoundParams, Sound, load_sound_from_bytes, play_sound};
use macroquad::prelude::*;
/// Wait a fixed three seconds after loading before showing READY.
pub const COUNTDOWN_PRE_DELAY_SECONDS: f32 = 3.0;
/// READY, SET and GO each occupy one beat. The music starts on the next beat.
pub const COUNTDOWN_BEATS: f32 = 3.0;
fn safe_crochet_ms(crochet_ms: f32) -> f32 {
    if crochet_ms.is_finite() && crochet_ms > 0.0 {
        crochet_ms
    } else {
        600.0
    }
}
fn safe_playback_rate(playback_rate: f32) -> f32 {
    if playback_rate.is_finite() && playback_rate > 0.0 {
        playback_rate.max(0.01)
    } else {
        1.0
    }
}
/// One musical beat in real elapsed seconds, accounting for playback rate.
pub fn countdown_beat_seconds(crochet_ms: f32, playback_rate: f32) -> f32 {
    safe_crochet_ms(crochet_ms) / (1000.0 * safe_playback_rate(playback_rate))
}
pub fn countdown_duration_seconds(crochet_ms: f32, playback_rate: f32) -> f32 {
    COUNTDOWN_BEATS * countdown_beat_seconds(crochet_ms, playback_rate)
}
/// Start the chart early enough to scroll through both the pre-delay and count-in.
pub fn countdown_start_position_ms(crochet_ms: f32, playback_rate: f32) -> f32 {
    let rate = safe_playback_rate(playback_rate);
    -(COUNTDOWN_BEATS * safe_crochet_ms(crochet_ms) + COUNTDOWN_PRE_DELAY_SECONDS * 1000.0 * rate)
}
/// Song position while notes travel invisibly during the pre-delay, then through
/// the three beat-aligned READY / SET / GO count-in. Audio begins at position 0.
pub fn countdown_song_position(
    delay_elapsed: f32,
    countdown_elapsed: f32,
    crochet_ms: f32,
    playback_rate: f32,
) -> f32 {
    let rate = safe_playback_rate(playback_rate);
    let count_in_length_ms = COUNTDOWN_BEATS * safe_crochet_ms(crochet_ms);
    if delay_elapsed < COUNTDOWN_PRE_DELAY_SECONDS {
        let delay_remaining = (COUNTDOWN_PRE_DELAY_SECONDS - delay_elapsed.max(0.0)).max(0.0);
        -count_in_length_ms - delay_remaining * 1000.0 * rate
    } else {
        let count_elapsed =
            countdown_elapsed.clamp(0.0, countdown_duration_seconds(crochet_ms, rate));
        -count_in_length_ms + count_elapsed * 1000.0 * rate
    }
}
pub fn countdown_tick(countdown_elapsed: f32, crochet_ms: f32, playback_rate: f32) -> usize {
    (countdown_elapsed.max(0.0) / countdown_beat_seconds(crochet_ms, playback_rate))
        .floor()
        .clamp(0.0, COUNTDOWN_BEATS - 1.0) as usize
}
pub fn countdown_beat_progress(countdown_elapsed: f32, crochet_ms: f32, playback_rate: f32) -> f32 {
    let beat_seconds = countdown_beat_seconds(crochet_ms, playback_rate);
    ((countdown_elapsed.max(0.0) / beat_seconds) % 1.0).clamp(0.0, 1.0)
}
/// Psych Engine's Ready / Set / Go graphics and intro sounds.
pub struct CountdownAssets {
    normal_textures: [Option<Texture2D>; 3],
    pixel_textures: [Option<Texture2D>; 3],
    normal_sounds: [Option<Sound>; 4],
    pixel_sounds: [Option<Sound>; 4],
}
async fn load_asset_sound(path: &str) -> Option<Sound> {
    let bytes = mod_support::read_asset_bytes(path).ok()?;
    load_sound_from_bytes(&bytes).await.ok()
}

impl CountdownAssets {
    pub async fn load() -> Self {
        let normal_textures = [
            mod_support::load_texture("assets/images/ready.png")
                .await
                .ok(),
            mod_support::load_texture("assets/images/set.png")
                .await
                .ok(),
            mod_support::load_texture("assets/images/go.png").await.ok(),
        ];
        let pixel_textures = [
            mod_support::load_texture("assets/images/pixelUI/ready-pixel.png")
                .await
                .ok(),
            mod_support::load_texture("assets/images/pixelUI/set-pixel.png")
                .await
                .ok(),
            mod_support::load_texture("assets/images/pixelUI/date-pixel.png")
                .await
                .ok(),
        ];
        let normal_sounds = [
            load_asset_sound("assets/sounds/intro3.ogg").await,
            load_asset_sound("assets/sounds/intro2.ogg").await,
            load_asset_sound("assets/sounds/intro1.ogg").await,
            load_asset_sound("assets/sounds/introGo.ogg").await,
        ];
        let pixel_sounds = [
            load_asset_sound("assets/sounds/intro3-pixel.ogg").await,
            load_asset_sound("assets/sounds/intro2-pixel.ogg").await,
            load_asset_sound("assets/sounds/intro1-pixel.ogg").await,
            load_asset_sound("assets/sounds/introGo-pixel.ogg").await,
        ];
        for texture in normal_textures.iter().flatten() {
            texture.set_filter(FilterMode::Linear);
        }
        for texture in pixel_textures.iter().flatten() {
            texture.set_filter(FilterMode::Nearest);
        }
        Self {
            normal_textures,
            pixel_textures,
            normal_sounds,
            pixel_sounds,
        }
    }
    pub fn play_tick(&self, pixel_stage: bool, tick: usize) {
        let sounds = if pixel_stage {
            &self.pixel_sounds
        } else {
            &self.normal_sounds
        };
        if let Some(sound) = sounds.get(tick).and_then(Option::as_ref) {
            play_sound(
                sound,
                PlaySoundParams {
                    looped: false,
                    volume: 0.6,
                },
            );
        }
    }
    /// Draws each countdown graphic for exactly one song beat.
    pub fn draw(&self, pixel_stage: bool, tick: usize, beat_progress: f32) {
        if tick >= 3 {
            return;
        }
        let textures = if pixel_stage {
            &self.pixel_textures
        } else {
            &self.normal_textures
        };
        let Some(texture) = textures.get(tick).and_then(Option::as_ref) else {
            return;
        };
        let zoom = if pixel_stage { 6.0 } else { 1.0 };
        let width = texture.width() * zoom;
        let height = texture.height() * zoom;
        let alpha = (1.0 - beat_progress.clamp(0.0, 1.0)).clamp(0.0, 1.0);
        if alpha <= 0.0 {
            return;
        }
        draw_texture_ex(
            texture,
            (CANVAS_WIDTH - width) * 0.5,
            (CANVAS_HEIGHT - height) * 0.5,
            Color::new(1.0, 1.0, 1.0, alpha),
            DrawTextureParams {
                dest_size: Some(vec2(width, height)),
                ..Default::default()
            },
        );
    }
}
#[cfg(test)]
mod tests {
    use super::{
        COUNTDOWN_BEATS, COUNTDOWN_PRE_DELAY_SECONDS, countdown_beat_progress,
        countdown_beat_seconds, countdown_duration_seconds, countdown_song_position,
        countdown_start_position_ms, countdown_tick,
    };
    #[test]
    fn three_second_pre_delay_happens_before_ready_and_notes_scroll_during_it() {
        assert_eq!(COUNTDOWN_PRE_DELAY_SECONDS, 3.0);
        // 120 BPM = 500 ms per beat; three beats = 1500 ms.
        assert_eq!(countdown_start_position_ms(500.0, 1.0), -4500.0);
        assert_eq!(countdown_song_position(0.0, 0.0, 500.0, 1.0), -4500.0);
        assert_eq!(countdown_song_position(1.5, 0.0, 500.0, 1.0), -3000.0);
        assert_eq!(countdown_song_position(3.0, 0.0, 500.0, 1.0), -1500.0);
    }
    #[test]
    fn ready_set_go_follow_the_song_bpm() {
        assert!((countdown_beat_seconds(500.0, 1.0) - 0.5).abs() < 0.001);
        assert!((countdown_beat_seconds(600.0, 1.0) - 0.6).abs() < 0.001);
        assert!((countdown_duration_seconds(600.0, 1.0) - 1.8).abs() < 0.001);
        assert_eq!(countdown_tick(0.0, 500.0, 1.0), 0);
        assert_eq!(countdown_tick(0.5, 500.0, 1.0), 1);
        assert_eq!(countdown_tick(1.0, 500.0, 1.0), 2);
        assert!((countdown_beat_progress(0.25, 500.0, 1.0) - 0.5).abs() < 0.001);
    }
    #[test]
    fn playback_rate_changes_the_real_time_beat_but_not_song_timing() {
        assert!((countdown_beat_seconds(500.0, 2.0) - 0.25).abs() < 0.001);
        assert!((countdown_duration_seconds(500.0, 2.0) - 0.75).abs() < 0.001);
        assert_eq!(countdown_song_position(3.0, 0.25, 500.0, 2.0), -1000.0);
    }
    #[test]
    fn song_position_reaches_zero_exactly_at_the_next_downbeat() {
        let duration = countdown_duration_seconds(500.0, 1.0);
        assert_eq!(COUNTDOWN_BEATS, 3.0);
        assert_eq!(countdown_song_position(3.0, duration, 500.0, 1.0), 0.0);
        assert_eq!(countdown_tick(duration, 500.0, 1.0), 2);
        assert!((countdown_beat_progress(duration, 500.0, 1.0)).abs() < 0.001);
    }
}
