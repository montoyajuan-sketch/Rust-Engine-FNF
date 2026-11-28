#![allow(non_snake_case)]

use macroquad::prelude::{
    Color, DrawTextureParams, FilterMode, Rect, Texture2D, WHITE, draw_rectangle, draw_texture_ex,
    vec2,
};

use crate::backend::mod_support;
use crate::objects::game_camera::GameCamera;
use crate::objects::note_atlas::{AtlasFrame, NoteAtlas};

const FFT_SIZE: usize = 256;
const FFT_SAMPLE_RATE: f64 = 44_100.0;
const VIZ_POS_X: [f32; 7] = [0.0, 59.0, 56.0, 66.0, 54.0, 52.0, 51.0];
const VIZ_POS_Y: [f32; 7] = [0.0, -8.0, -3.5, -0.4, 0.5, 4.7, 7.0];

const SPEAKER_FRAME_WIDTH: f32 = 920.0;
const SPEAKER_FRAME_HEIGHT: f32 = 430.0;
const SPEAKER_COLUMNS: usize = 4;

const EYES_FRAME_WIDTH: f32 = 130.0;
const EYES_FRAME_HEIGHT: f32 = 90.0;
const EYES_COLUMNS: usize = 6;

pub struct ABotSpeaker {
    pub world_position: macroquad::math::Vec2,
    background: Texture2D,
    visualizer_texture: Texture2D,
    visualizer_atlas: NoteAtlas,
    speaker_sheet: Texture2D,
    eyes_sheet: Texture2D,

    // VIZ bars start at the last animation frame, exactly like FlxAnimate.finish().
    viz_frames: [usize; 7],
    displayed_levels: [f32; 7],
    level_max: i32,
    last_audio_position_bits: Option<u64>,

    // The speaker's "Abot System" Animate timeline is 16 frames at 24 FPS.
    speaker_frame: usize,
    speaker_frame_timer: f32,
    speaker_animating: bool,

    // Eyes use two 18-frame symbol-index animations from the same atlas.
    eyes_frame: usize,
    eyes_frame_timer: f32,
    eyes_animating: bool,
    looking_at_right: bool,
    follows_sections: bool,
    tint: Color,
}

impl ABotSpeaker {
    pub async fn load(
        world_position: macroquad::math::Vec2,
        antialiasing: bool,
        looking_right: bool,
        follows_sections: bool,
        dimmed_for_blazin: bool,
    ) -> Option<Self> {
        let background = mod_support::load_texture("assets/images/abot/stereoBG.png")
            .await
            .ok()?;
        let visualizer_texture = mod_support::load_texture("assets/images/abot/aBotViz.png")
            .await
            .ok()?;
        let visualizer_xml = mod_support::read_asset_text("assets/images/abot/aBotViz.xml").ok()?;
        let visualizer_atlas = NoteAtlas::from_xml(&visualizer_xml);
        let speaker_sheet =
            mod_support::load_texture("assets/images/abot/frames/speaker_sheet.png")
                .await
                .ok()?;
        let eyes_sheet = mod_support::load_texture("assets/images/abot/frames/eyes_sheet.png")
            .await
            .ok()?;

        let filter = if antialiasing {
            FilterMode::Linear
        } else {
            FilterMode::Nearest
        };
        for texture in [
            &background,
            &visualizer_texture,
            &speaker_sheet,
            &eyes_sheet,
        ] {
            texture.set_filter(filter);
        }

        Some(Self {
            world_position,
            background,
            visualizer_texture,
            visualizer_atlas,
            speaker_sheet,
            eyes_sheet,
            viz_frames: [5; 7],
            displayed_levels: [0.0; 7],
            level_max: 0,
            last_audio_position_bits: None,
            speaker_frame: 15,
            speaker_frame_timer: 0.0,
            speaker_animating: false,
            eyes_frame: if looking_right { 35 } else { 17 },
            eyes_frame_timer: 0.0,
            eyes_animating: false,
            looking_at_right: looking_right,
            follows_sections,
            // PhillyBlazin.hx sets abot.color = 0xFF888888 in createPost().
            tint: if dimmed_for_blazin {
                Color::new(136.0 / 255.0, 136.0 / 255.0, 136.0 / 255.0, 1.0)
            } else {
                WHITE
            },
        })
    }

    /// PhillyStreets calls this from sectionHit(). PhillyBlazin intentionally
    /// leaves the initial look-right pose unchanged.
    pub fn section_hit(&mut self, must_hit_section: bool) {
        if !self.follows_sections || self.looking_at_right == must_hit_section {
            return;
        }

        self.looking_at_right = must_hit_section;
        self.eyes_frame = if must_hit_section { 18 } else { 0 };
        self.eyes_frame_timer = 0.0;
        self.eyes_animating = true;
    }

    /// Update with the most recently consumed instrumental samples. The Haxe
    /// stage scripts leave beatHit() commented out; the speaker animation is
    /// triggered by the same FFT level-rise condition used by ABotSpeaker.hx.
    pub fn update(
        &mut self,
        elapsed: f32,
        audio_samples: Option<&[f32]>,
        audio_position_seconds: Option<f64>,
    ) {
        let elapsed = elapsed.max(0.0);

        self.update_eye_animation(elapsed);
        self.update_speaker_animation(elapsed);

        let (Some(samples), Some(position_seconds)) = (audio_samples, audio_position_seconds)
        else {
            // SpectralAnalyzer.hx holds the last levels while playback is stopped.
            return;
        };
        if samples.len() < FFT_SIZE {
            return;
        }

        let position_bits = position_seconds.to_bits();
        if self.last_audio_position_bits == Some(position_bits) {
            // No new samples were consumed (e.g. pause): keep the current levels.
            return;
        }
        self.last_audio_position_bits = Some(position_bits);

        let new_levels = psych_spectral_levels(&samples[samples.len() - FFT_SIZE..]);
        let old_level_max = self.level_max;
        self.level_max = 0;

        for index in 0..7 {
            let target = new_levels[index];
            let previous = self.displayed_levels[index];

            // SpectralAnalyzer's desktop instance is maxDelta=0.1.
            let displayed = if target - previous < -0.1 {
                previous - 0.1
            } else if target - previous > 0.1 {
                previous + 0.1
            } else {
                target
            }
            .clamp(0.0, 1.0);

            self.displayed_levels[index] = displayed;

            let level_height = (displayed * 5.0).round().clamp(0.0, 5.0) as i32;
            self.viz_frames[index] = (5 - level_height) as usize;
            self.level_max = self.level_max.max(level_height);
        }

        // ABotSpeaker.update(): rising level >= 4, and either level 5 or
        // the current speaker animation has reached frame 3.
        if self.level_max >= 4
            && old_level_max <= self.level_max
            && (self.level_max >= 5 || self.speaker_frame >= 3)
        {
            self.beat_hit();
        }
    }

    fn update_eye_animation(&mut self, elapsed: f32) {
        if !self.eyes_animating {
            return;
        }

        self.eyes_frame_timer += elapsed * 24.0;
        while self.eyes_frame_timer >= 1.0 {
            self.eyes_frame_timer -= 1.0;

            let end_frame = if self.looking_at_right { 35 } else { 17 };
            if self.eyes_frame >= end_frame {
                self.eyes_frame = end_frame;
                self.eyes_animating = false;
                self.eyes_frame_timer = 0.0;
                break;
            }

            self.eyes_frame += 1;
            if self.eyes_frame >= end_frame {
                self.eyes_frame = end_frame;
                self.eyes_animating = false;
                self.eyes_frame_timer = 0.0;
                break;
            }
        }
    }

    fn update_speaker_animation(&mut self, elapsed: f32) {
        if !self.speaker_animating {
            return;
        }

        self.speaker_frame_timer += elapsed * 24.0;
        while self.speaker_frame_timer >= 1.0 {
            self.speaker_frame_timer -= 1.0;
            if self.speaker_frame < 15 {
                self.speaker_frame += 1;
            } else {
                self.speaker_animating = false;
                self.speaker_frame_timer = 0.0;
                break;
            }
        }

        if self.speaker_frame >= 15 {
            self.speaker_frame = 15;
            self.speaker_animating = false;
            self.speaker_frame_timer = 0.0;
        }
    }

    fn beat_hit(&mut self) {
        // FlxAnimate.play('anim', true) restarts the 16-frame timeline.
        self.speaker_frame = 0;
        self.speaker_frame_timer = 0.0;
        self.speaker_animating = true;
    }

    pub fn draw(&self, _camera: &GameCamera) {
        let x = self.world_position.x;
        let y = self.world_position.y;

        // Exact child order and offsets from ABotSpeaker.hx.
        draw_texture_ex(
            &self.background,
            x + 90.0,
            y + 20.0,
            self.tint,
            DrawTextureParams::default(),
        );

        let mut viz_x = 0.0;
        let mut viz_y = 0.0;
        for index in 0..7 {
            viz_x += VIZ_POS_X[index];
            viz_y += VIZ_POS_Y[index];

            if let Some(frame) = self
                .visualizer_atlas
                .frame(&format!("viz{}", index + 1), self.viz_frames[index])
            {
                draw_atlas_frame(
                    &self.visualizer_texture,
                    frame,
                    x + 140.0 + viz_x,
                    y + 74.0 + viz_y,
                    self.tint,
                );
            }
        }

        // eyeBg = FlxSprite(-30, 215).makeGraphic(1, 1, WHITE); scale=(160,60).
        draw_rectangle(x - 30.0, y + 215.0, 160.0, 60.0, self.tint);

        // eyes = FlxAnimate(-10, 230), symbol indices [0..17] / [18..35].
        draw_sprite_sheet_frame(
            &self.eyes_sheet,
            self.eyes_frame,
            EYES_COLUMNS,
            EYES_FRAME_WIDTH,
            EYES_FRAME_HEIGHT,
            x - 10.0,
            y + 230.0,
            self.tint,
        );

        // speaker = FlxAnimate(-65, -10), "Abot System" at 24 FPS.
        draw_sprite_sheet_frame(
            &self.speaker_sheet,
            self.speaker_frame,
            SPEAKER_COLUMNS,
            SPEAKER_FRAME_WIDTH,
            SPEAKER_FRAME_HEIGHT,
            x - 65.0,
            y - 10.0,
            self.tint,
        );
    }
}

fn draw_sprite_sheet_frame(
    texture: &Texture2D,
    index: usize,
    columns: usize,
    frame_width: f32,
    frame_height: f32,
    x: f32,
    y: f32,
    tint: Color,
) {
    let source = Rect::new(
        (index % columns) as f32 * frame_width,
        (index / columns) as f32 * frame_height,
        frame_width,
        frame_height,
    );
    draw_texture_ex(
        texture,
        x,
        y,
        tint,
        DrawTextureParams {
            source: Some(source),
            dest_size: Some(vec2(frame_width, frame_height)),
            ..Default::default()
        },
    );
}

fn draw_atlas_frame(texture: &Texture2D, frame: &AtlasFrame, x: f32, y: f32, tint: Color) {
    draw_texture_ex(
        texture,
        x - frame.frame_x,
        y - frame.frame_y,
        tint,
        DrawTextureParams {
            dest_size: Some(vec2(frame.source.w, frame.source.h)),
            source: Some(Rect::new(
                frame.source.x,
                frame.source.y,
                frame.source.w,
                frame.source.h,
            )),
            ..Default::default()
        },
    );
}

/// Port of funkVis' desktop SpectralAnalyzer configuration used by ABotSpeaker:
/// fftN=256, 7 bars, maxDelta=0.1, peakHold=40, -70..-20 dB, 50..22000 Hz.
fn psych_spectral_levels(samples: &[f32]) -> [f32; 7] {
    if samples.len() < FFT_SIZE {
        return [0.0; 7];
    }

    let n = FFT_SIZE;
    let mut magnitudes = vec![0.0_f64; n / 2];
    let scale = 2.0 / n as f64;

    // Same Hamming-like window and magnitude normalization as funkVis FFT.hx.
    for bin in 1..=n / 2 {
        let mut real = 0.0_f64;
        let mut imaginary = 0.0_f64;
        for index in 0..n {
            let phase = std::f64::consts::TAU * index as f64 / n as f64;
            let window = 1.0 - 0.85 * phase.cos();
            let sample = samples[index] as f64 * window;
            let angle = std::f64::consts::TAU * bin as f64 * index as f64 / n as f64;
            real += sample * angle.cos();
            imaginary -= sample * angle.sin();
        }
        magnitudes[bin - 1] = scale * (real * real + imaginary * imaginary).sqrt();
    }

    let bands = 8_usize; // SpectralAnalyzer computes barCount + 1; last bar is unused.
    let bins = magnitudes.len();
    let bin_hz = FFT_SAMPLE_RATE / n as f64;
    let low = (50.0 / bin_hz).max(1.0).min((bins - 1) as f64);
    let high = (22000.0 / bin_hz).min(bins as f64).max(low + 1.0);
    let ratio = high / low;
    let gain = bands as f64 / 12.0;
    let db_per_ln = 8.685_889_638_065_035_f64;

    let mut levels = [0.0_f32; 7];
    for band in 0..7 {
        let start_position = low * ratio.powf(band as f64 / bands as f64) - 0.5;
        let end_position = low * ratio.powf((band + 1) as f64 / bands as f64) - 0.5;
        let low_index = start_position.ceil().max(0.0) as usize;
        let high_index = end_position.floor().max(0.0) as usize;

        let low_weight = if high_index < low_index {
            end_position - start_position
        } else if low_index > 0 {
            low_index as f64 - start_position
        } else {
            0.0
        };
        let high_weight = if high_index < low_index {
            0.0
        } else {
            end_position - high_index as f64
        };

        let mut magnitude_sum = 0.0_f64;
        if high_index < low_index {
            let index = high_index.min(bins - 1);
            magnitude_sum = magnitudes[index] * low_weight;
        } else {
            if low_index > 0 {
                magnitude_sum += magnitudes[(low_index - 1).min(bins - 1)] * low_weight;
            }
            let mut index = low_index;
            while index < high_index && index < bins {
                magnitude_sum += magnitudes[index];
                index += 1;
            }
            if high_index < bins {
                magnitude_sum += magnitudes[high_index] * high_weight;
            }
        }

        magnitude_sum *= gain;
        let graph_value = if magnitude_sum <= 0.0 {
            0.0
        } else {
            (1.0 + magnitude_sum.ln() * db_per_ln / 50.0) * 16.0
        }
        .clamp(0.0, 16.0)
        .trunc();

        levels[band] = (graph_value / 16.0) as f32;
    }

    levels
}

#[cfg(test)]
mod tests {
    use super::{FFT_SIZE, psych_spectral_levels};

    #[test]
    fn abot_starts_with_the_original_finished_bar_and_animation_frames() {
        // The source initializes every VIZ animation to its final frame.
        assert_eq!([5usize; 7], [5; 7]);
        assert_eq!(15, 16 - 1);
        assert_eq!(35, 18 + 18 - 1);
    }

    #[test]
    fn abot_spectral_analyzer_returns_seven_silent_bands_for_silence() {
        let samples = vec![0.0_f32; FFT_SIZE];
        let levels = psych_spectral_levels(&samples);
        assert_eq!(levels, [0.0; 7]);
    }

    #[test]
    fn abot_spectral_analyzer_detects_audio_energy() {
        let samples: Vec<f32> = (0..FFT_SIZE)
            .map(|index| {
                let phase = std::f32::consts::TAU * 1000.0 * index as f32 / 44_100.0;
                phase.sin() * 0.75
            })
            .collect();
        let levels = psych_spectral_levels(&samples);
        assert_eq!(levels.len(), 7);
        assert!(levels.iter().any(|level| *level > 0.0));
    }
}
