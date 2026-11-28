#![allow(dead_code)]

use macroquad::audio::{PlaySoundParams, Sound, play_sound};
use macroquad::prelude::*;
use serde_json::Value;

use crate::backend::mod_support;
use crate::canvas::{CANVAS_HEIGHT, CANVAS_WIDTH, set_canvas_camera};
use crate::states::layout_editor::LayoutEditor;

const STICKER_TRANSITION_DURATION: f32 = 0.9;
const STICKER_SOUND_VOLUME: f32 = 0.42;
const DEFAULT_STICKERS: [&str; 3] = [
    "transitionSwag/stickers-set-1/bfSticker1",
    "transitionSwag/stickers-set-1/bfSticker2",
    "transitionSwag/stickers-set-1/bfSticker3",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WipeDirection {
    Cover,
    Reveal,
}

#[derive(Clone, Debug)]
struct StickerPlacement {
    texture_index: usize,
    x: f32,
    y: f32,
    angle: f32,
    scale: f32,
    timing: f32,
}

/// Loads the default sticker pack once and shares its exact layout between
/// the cover transition, loading screen, and reveal transition.
pub struct LoadingScreen {
    stickers: Vec<Texture2D>,
    sticker_placements: Vec<StickerPlacement>,
    sticker_sounds: Vec<Sound>,
    font: Option<Font>,
}

impl LoadingScreen {
    pub async fn load() -> Self {
        let sticker_paths = load_default_sticker_paths();
        let mut stickers = Vec::new();

        for sticker_path in sticker_paths {
            let path = format!("assets/images/{sticker_path}.png");
            if let Ok(texture) = mod_support::load_texture(&path).await {
                texture.set_filter(FilterMode::Linear);
                stickers.push(texture);
            }
        }

        // Keep the game bootable if a user removes the JSON pack metadata.
        if stickers.is_empty() {
            for fallback in DEFAULT_STICKERS {
                let path = format!("assets/images/{fallback}.png");
                if let Ok(texture) = mod_support::load_texture(&path).await {
                    texture.set_filter(FilterMode::Linear);
                    stickers.push(texture);
                }
            }
        }

        let mut sticker_sounds = Vec::new();
        for sound_index in [1, 2, 3, 4, 5, 7, 8, 9] {
            let path = format!("assets/sounds/stickerSounds/keys/keyClick{sound_index}.ogg");
            if let Ok(sound) = mod_support::load_sound(&path).await {
                sticker_sounds.push(sound);
            }
        }

        let font = mod_support::load_ttf_font("assets/fonts/vcr.ttf")
            .await
            .ok();
        let sticker_placements = build_sticker_layout(&stickers);

        Self {
            stickers,
            sticker_placements,
            sticker_sounds,
            font,
        }
    }

    /// Draw the song-loading variant: the original sticker transition stays
    /// fully visible, with the load message and magenta progress bar above it.
    pub fn draw(&self, message: &str, progress: f32) {
        set_canvas_camera();
        clear_background(Color::from_rgba(13, 11, 23, 255));
        self.draw_all_stickers();

        // A subtle dark veil keeps the loading text readable without hiding
        // the original sticker artwork.
        draw_rectangle(
            0.0,
            0.0,
            CANVAS_WIDTH,
            CANVAS_HEIGHT,
            Color::new(0.0, 0.0, 0.0, 0.24),
        );

        let title = "RUST ENGINE";
        let title_width = measure_text(title, self.font.as_ref(), 54, 1.0).width;
        draw_outlined_vcr(
            title,
            (CANVAS_WIDTH - title_width) * 0.5,
            300.0,
            54,
            self.font.as_ref(),
        );

        let subtitle_width = measure_text(message, self.font.as_ref(), 30, 1.0).width;
        draw_outlined_vcr(
            message,
            (CANVAS_WIDTH - subtitle_width) * 0.5,
            620.0,
            30,
            self.font.as_ref(),
        );

        let percent = format!("{:>3.0}%", progress.clamp(0.0, 1.0) * 100.0);
        let percent_width = measure_text(&percent, self.font.as_ref(), 19, 1.0).width;
        draw_outlined_vcr(
            &percent,
            (CANVAS_WIDTH - percent_width) * 0.5,
            675.0,
            19,
            self.font.as_ref(),
        );

        // Official LoadingState loadBar: a 10px #FF16D2 strip at screen bottom.
        draw_rectangle(
            0.0,
            CANVAS_HEIGHT - 20.0,
            CANVAS_WIDTH,
            10.0,
            Color::new(0.20, 0.04, 0.16, 0.9),
        );
        draw_rectangle(
            0.0,
            CANVAS_HEIGHT - 20.0,
            CANVAS_WIDTH * progress.clamp(0.0, 1.0),
            10.0,
            Color::from_rgba(255, 22, 210, 255),
        );

        set_canvas_camera();
        crate::draw_performance_overlay_global();
    }

    fn regenerate_stickers(&mut self) {
        self.sticker_placements = build_sticker_layout(&self.stickers);
    }

    fn draw_all_stickers(&self) {
        for sticker in &self.sticker_placements {
            self.draw_sticker(sticker);
        }
    }

    fn draw_transition_stickers(&self, progress: f32, direction: WipeDirection) {
        let progress = progress.clamp(0.0, 1.0);
        for sticker in &self.sticker_placements {
            let visible = sticker_is_visible(progress, sticker.timing, direction);
            if visible {
                self.draw_sticker(sticker);
            }
        }
    }

    fn draw_sticker(&self, sticker: &StickerPlacement) {
        let Some(texture) = self.stickers.get(sticker.texture_index) else {
            return;
        };

        let width = texture.width() * sticker.scale;
        let height = texture.height() * sticker.scale;
        draw_texture_ex(
            texture,
            sticker.x,
            sticker.y,
            WHITE,
            DrawTextureParams {
                dest_size: Some(vec2(width, height)),
                rotation: sticker.angle.to_radians(),
                ..Default::default()
            },
        );
    }

    fn play_sticker_sounds(&self, previous: f32, current: f32) {
        if self.sticker_sounds.is_empty() {
            return;
        }

        let crossed = self
            .sticker_placements
            .iter()
            .filter(|sticker| sticker.timing > previous && sticker.timing <= current)
            .count();

        for _ in 0..crossed {
            let index = macroquad::rand::gen_range(0, self.sticker_sounds.len() as i32) as usize;
            if let Some(sound) = self.sticker_sounds.get(index) {
                play_sound(
                    sound,
                    PlaySoundParams {
                        looped: false,
                        volume: STICKER_SOUND_VOLUME,
                    },
                );
            }
        }
    }
}

fn load_default_sticker_paths() -> Vec<String> {
    let raw = mod_support::read_asset_text("assets/data/stickerpacks/default.json").ok();
    let parsed = raw
        .as_deref()
        .and_then(|value| serde_json::from_str::<Value>(value).ok());

    parsed
        .and_then(|value| value["stickers"].as_array().cloned())
        .map(|stickers| {
            stickers
                .into_iter()
                .filter_map(|sticker| sticker.as_str().map(str::to_string))
                .collect::<Vec<_>>()
        })
        .filter(|stickers| !stickers.is_empty())
        .unwrap_or_else(|| {
            DEFAULT_STICKERS
                .iter()
                .map(|path| path.to_string())
                .collect()
        })
}

/// Mirrors StickerSubState.regenStickers():
/// half-width horizontal spacing, randomized vertical spacing and rotation,
/// shuffled pop order, then one final unrotated sticker in the center.
fn build_sticker_layout(textures: &[Texture2D]) -> Vec<StickerPlacement> {
    if textures.is_empty() {
        return Vec::new();
    }

    let mut placements = Vec::new();
    let mut x = -100.0_f32;
    let mut y = -100.0_f32;

    while y <= CANVAS_HEIGHT {
        while x <= CANVAS_WIDTH {
            let texture_index = macroquad::rand::gen_range(0, textures.len() as i32) as usize;
            let texture = &textures[texture_index];

            placements.push(StickerPlacement {
                texture_index,
                x,
                y,
                angle: macroquad::rand::gen_range(-60.0, 70.0),
                scale: macroquad::rand::gen_range(0.97, 1.02),
                timing: 0.0,
            });

            x += texture.width() * 0.5;
        }

        x = -100.0;
        y += macroquad::rand::gen_range(70.0, 120.0);
    }

    // FlxG.random.shuffle(grpStickers.members).
    for index in (1..placements.len()).rev() {
        let other = macroquad::rand::gen_range(0, (index + 1) as i32) as usize;
        placements.swap(index, other);
    }

    // The final sticker is always centered and is the last one to pop.
    let center_texture_index = macroquad::rand::gen_range(0, textures.len() as i32) as usize;
    let center_texture = &textures[center_texture_index];
    placements.push(StickerPlacement {
        texture_index: center_texture_index,
        x: (CANVAS_WIDTH - center_texture.width()) * 0.5,
        y: (CANVAS_HEIGHT - center_texture.height()) * 0.5,
        angle: 0.0,
        scale: macroquad::rand::gen_range(0.97, 1.02),
        timing: STICKER_TRANSITION_DURATION,
    });

    let total = placements.len().max(1) as f32;
    for (index, sticker) in placements.iter_mut().enumerate() {
        sticker.timing = index as f32 / total * STICKER_TRANSITION_DURATION;
    }
    placements
}

fn sticker_is_visible(progress: f32, timing: f32, direction: WipeDirection) -> bool {
    match direction {
        WipeDirection::Cover => progress >= timing,
        WipeDirection::Reveal => progress <= timing,
    }
}

fn draw_outlined_vcr(text: &str, x: f32, y: f32, size: u16, font: Option<&Font>) {
    let params = |color| TextParams {
        font,
        font_size: size,
        font_scale: 1.0,
        font_scale_aspect: 1.0,
        color,
        ..Default::default()
    };
    for (dx, dy) in [
        (-2.0, 0.0),
        (2.0, 0.0),
        (0.0, -2.0),
        (0.0, 2.0),
        (-1.5, -1.5),
        (1.5, -1.5),
        (-1.5, 1.5),
        (1.5, 1.5),
    ] {
        draw_text_ex(text, x + dx, y + dy, params(BLACK));
    }
    draw_text_ex(text, x, y, params(WHITE));
}

pub async fn transition_title_screen(
    title: &crate::states::frontend::TitleScreen,
    editor: &LayoutEditor,
    loading: &mut LoadingScreen,
    direction: WipeDirection,
) {
    animate_sticker_transition(loading, direction, || {
        set_canvas_camera();
        title.draw(editor);
    })
    .await;
}

pub async fn transition_main_menu(
    menu: &crate::states::frontend::MainMenuState,
    loading: &mut LoadingScreen,
    direction: WipeDirection,
) {
    let editor = LayoutEditor::inactive();
    animate_sticker_transition(loading, direction, || {
        set_canvas_camera();
        menu.draw(&editor);
    })
    .await;
}

pub async fn transition_mods_menu(
    menu: &crate::states::mods_menu::ModsMenuState,
    loading: &mut LoadingScreen,
    direction: WipeDirection,
) {
    animate_sticker_transition(loading, direction, || {
        set_canvas_camera();
        menu.draw();
    })
    .await;
}

pub async fn transition_online_menu(
    menu: &crate::states::online::OnlineMenu,
    loading: &mut LoadingScreen,
    direction: WipeDirection,
) {
    animate_sticker_transition(loading, direction, || {
        set_canvas_camera();
        menu.draw();
    })
    .await;
}

pub async fn transition_freeplay(
    freeplay: &mut crate::states::freeplay::FreeplayState,
    loading: &mut LoadingScreen,
    direction: WipeDirection,
) {
    let editor = LayoutEditor::inactive();
    animate_sticker_transition(loading, direction, || {
        set_canvas_camera();
        freeplay.draw(1.0 / 60.0, &editor);
    })
    .await;
}

pub async fn transition_gameplay(
    play_state: &mut crate::states::play_state::PlayState,
    loading: &mut LoadingScreen,
    direction: WipeDirection,
) {
    animate_sticker_transition(loading, direction, || {
        set_canvas_camera();
        clear_background(Color::from_rgba(18, 18, 24, 255));
        play_state.draw_game_world();
        play_state.draw_notes();
        play_state.draw_hud();
    })
    .await;
}

pub async fn transition_results(
    results: &crate::states::results::ResultsScreen,
    font: Option<&Font>,
    loading: &mut LoadingScreen,
    direction: WipeDirection,
) {
    animate_sticker_transition(loading, direction, || {
        set_canvas_camera();
        results.draw(font);
    })
    .await;
}

pub async fn transition_paused_gameplay(
    play_state: &mut crate::states::play_state::PlayState,
    menu: &crate::states::pause_menu::PauseMenu,
    loading: &mut LoadingScreen,
    direction: WipeDirection,
) {
    let editor = LayoutEditor::inactive();
    animate_sticker_transition(loading, direction, || {
        set_canvas_camera();
        clear_background(Color::from_rgba(18, 18, 24, 255));
        play_state.draw_game_world();
        play_state.draw_notes();
        play_state.draw_hud();
        menu.draw(play_state.hudFont.as_ref(), &editor);
    })
    .await;
}

pub async fn transition_options_menu(
    menu: &crate::states::options::OptionsMenu,
    loading: &mut LoadingScreen,
    direction: WipeDirection,
) {
    let editor = LayoutEditor::inactive();
    animate_sticker_transition(loading, direction, || {
        set_canvas_camera();
        menu.draw(&editor);
    })
    .await;
}

async fn animate_sticker_transition(
    loading: &mut LoadingScreen,
    direction: WipeDirection,
    mut draw_scene: impl FnMut(),
) {
    if direction == WipeDirection::Cover {
        loading.regenerate_stickers();
    }

    let mut elapsed = 0.0_f32;
    let mut previous_progress = -0.001_f32;

    while elapsed < STICKER_TRANSITION_DURATION {
        let dt = get_frame_time().clamp(1.0 / 240.0, 1.0 / 20.0);
        elapsed = (elapsed + dt).min(STICKER_TRANSITION_DURATION);
        let progress = elapsed / STICKER_TRANSITION_DURATION;

        draw_scene();
        loading.play_sticker_sounds(previous_progress, progress);
        loading.draw_transition_stickers(progress, direction);

        set_canvas_camera();
        crate::draw_performance_overlay_global();
        crate::pace_frame();
        next_frame().await;

        previous_progress = progress;
    }
}

#[cfg(test)]
mod tests {
    use super::{WipeDirection, load_default_sticker_paths, sticker_is_visible};
    use std::path::Path;

    #[test]
    fn default_sticker_pack_uses_the_three_original_boyfriend_stickers() {
        let paths = load_default_sticker_paths();
        assert_eq!(paths.len(), 3);

        for path in paths {
            assert!(Path::new(&format!("assets/images/{path}.png")).is_file());
        }

        assert!(Path::new("assets/data/stickerpacks/default.json").is_file());
    }

    #[test]
    fn sticker_reveal_is_the_reverse_of_the_cover_order() {
        let timings = [0.0, 0.25, 0.5, 0.9];
        for timing in timings {
            assert_eq!(
                sticker_is_visible(timing, timing, WipeDirection::Cover),
                true
            );
            assert_eq!(
                sticker_is_visible(timing, timing, WipeDirection::Reveal),
                true
            );
        }

        assert!(!sticker_is_visible(0.49, 0.5, WipeDirection::Cover));
        assert!(sticker_is_visible(0.49, 0.5, WipeDirection::Reveal));
        assert!(sticker_is_visible(0.51, 0.5, WipeDirection::Cover));
        assert!(!sticker_is_visible(0.51, 0.5, WipeDirection::Reveal));
    }
}
