//! Loading and playing sounds.

#![allow(dead_code)]

use crate::{Error, file::load_file, get_context};
use std::sync::Arc;

#[cfg(not(target_arch = "wasm32"))]
use quad_snd::Playback as QuadSndPlayback;
#[cfg(feature = "audio")]
use quad_snd::{AudioContext as QuadSndContext, Sound as QuadSndSound};

#[cfg(feature = "audio")]
pub use quad_snd::PlaySoundParams;

#[cfg(not(feature = "audio"))]
mod dummy_audio {
    use crate::audio::PlaySoundParams;

    pub struct AudioContext {}

    impl AudioContext {
        pub fn new() -> AudioContext {
            AudioContext {}
        }

        #[cfg(target_os = "android")]
        pub fn pause(&mut self) {}

        #[cfg(target_os = "android")]
        pub fn resume(&mut self) {}
    }

    pub struct Sound {}

    impl Sound {
        pub fn load(_ctx: &mut AudioContext, _data: &[u8]) -> Sound {
            Sound {}
        }

        pub fn play(&self, _ctx: &mut AudioContext, _params: PlaySoundParams) {
            eprintln!("warn: macroquad's \"audio\" feature disabled.");
        }

        pub fn stop(&self, _ctx: &mut AudioContext) {}

        pub fn set_volume(&self, _ctx: &mut AudioContext, _volume: f32) {}

        #[allow(dead_code)]
        pub fn is_loaded(&self) -> bool {
            true
        }

        pub fn delete(&self, _ctx: &AudioContext) {}
    }
}

#[cfg(not(feature = "audio"))]
use dummy_audio::{AudioContext as QuadSndContext, Sound as QuadSndSound};

#[cfg(not(feature = "audio"))]
pub struct PlaySoundParams {
    pub looped: bool,
    pub volume: f32,
}

pub struct AudioContext {
    native_ctx: QuadSndContext,
}

impl AudioContext {
    pub fn new() -> AudioContext {
        AudioContext {
            native_ctx: QuadSndContext::new(),
        }
    }

    #[cfg(target_os = "android")]
    pub fn pause(&mut self) {
        self.native_ctx.pause()
    }

    #[cfg(target_os = "android")]
    pub fn resume(&mut self) {
        self.native_ctx.resume()
    }
}

/// Set the master gain for all currently playing and future sounds.
#[cfg(all(feature = "audio", not(target_arch = "wasm32")))]
pub fn set_master_volume(volume: f32) {
    let ctx = &get_context().audio_context;
    ctx.native_ctx.set_master_volume(volume.clamp(0.0, 1.0));
}

struct QuadSndSoundGuarded(QuadSndSound);

impl Drop for QuadSndSoundGuarded {
    fn drop(&mut self) {
        let ctx = &get_context().audio_context;
        self.0.delete(&ctx.native_ctx);
    }
}

#[derive(Clone)]
pub struct Sound(Arc<QuadSndSoundGuarded>);

impl std::fmt::Debug for Sound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sound").finish()
    }
}

/// Load audio file.
///
/// Attempts to automatically detect the format of the source of data.

pub async fn load_sound(path: &str) -> Result<Sound, Error> {
    let data = load_file(path).await?;

    load_sound_from_bytes(&data).await
}

/// Load audio data.
///
/// Attempts to automatically detect the format of the source of data.
pub async fn load_sound_from_bytes(data: &[u8]) -> Result<Sound, Error> {
    let sound = {
        let ctx = &mut get_context().audio_context;
        QuadSndSound::load(&mut ctx.native_ctx, data)
    };

    // only on wasm the sound is not ready right away
    #[cfg(target_arch = "wasm32")]
    while sound.is_loaded() == false {
        crate::window::next_frame().await;
    }

    Ok(Sound(Arc::new(QuadSndSoundGuarded(sound))))
}

pub fn play_sound_once(sound: &Sound) {
    let ctx = &mut get_context().audio_context;

    sound.0.0.play(
        &mut ctx.native_ctx,
        PlaySoundParams {
            looped: false,
            volume: 1.0,
        },
    );
}

pub fn play_sound(sound: &Sound, params: PlaySoundParams) {
    let ctx = &mut get_context().audio_context;
    sound.0.0.play(&mut ctx.native_ctx, params);
}

/// Starts a one-shot or looped sound and returns a handle for per-playback
/// control (Psych's tagged `playSound`).
#[cfg(not(target_arch = "wasm32"))]
pub fn play_sound_with_handle(sound: &Sound, params: PlaySoundParams) -> SoundPlayback {
    let ctx = &mut get_context().audio_context;
    SoundPlayback(sound.0.0.play(&mut ctx.native_ctx, params))
}

/// Handle to a synchronized audio stem. Its position follows samples consumed by the mixer.
#[cfg(not(target_arch = "wasm32"))]
pub struct SoundPlayback(QuadSndPlayback);

#[cfg(not(target_arch = "wasm32"))]
impl SoundPlayback {
    pub fn position_seconds(&self) -> f64 {
        self.0.position_seconds()
    }

    pub fn duration_seconds(&self) -> f64 {
        self.0.duration_seconds()
    }

    pub fn set_position_seconds(&self, seconds: f64) {
        self.0.set_position_seconds(seconds);
    }

    pub fn set_rate(&self, rate: f32) {
        self.0.set_rate(rate);
    }

    pub fn pause(&self) {
        let ctx = &get_context().audio_context;
        self.0.pause(&ctx.native_ctx);
    }

    pub fn resume(&self) {
        let ctx = &get_context().audio_context;
        self.0.resume(&ctx.native_ctx);
    }

    pub fn set_volume(&self, volume: f32) {
        let ctx = &get_context().audio_context;
        self.0.set_volume(&ctx.native_ctx, volume);
    }

    pub fn stop(self) {
        let ctx = &get_context().audio_context;
        self.0.stop(&ctx.native_ctx);
    }

    /// Read a mono window from the most recently consumed source audio samples.
    pub fn recent_mono_samples(&self, count: usize) -> Vec<f32> {
        self.0.recent_mono_samples(count)
    }
}

/// Starts all provided tracks together; the first returned handle is the audio clock.
#[cfg(not(target_arch = "wasm32"))]
pub fn play_sounds_synced(sounds: &[&Sound]) -> Vec<SoundPlayback> {
    let ctx = &mut get_context().audio_context;
    let entries: Vec<(&QuadSndSound, PlaySoundParams)> = sounds
        .iter()
        .map(|sound| {
            (
                &sound.0.0,
                PlaySoundParams {
                    looped: false,
                    volume: 1.0,
                },
            )
        })
        .collect();

    QuadSndSound::play_many(&mut ctx.native_ctx, &entries)
        .into_iter()
        .map(SoundPlayback)
        .collect()
}

pub fn stop_sound(sound: &Sound) {
    let ctx = &mut get_context().audio_context;
    sound.0.0.stop(&mut ctx.native_ctx);
}

#[cfg(not(target_arch = "wasm32"))]
pub fn pause_sound(sound: &Sound) {
    let ctx = &mut get_context().audio_context;
    sound.0.0.pause(&mut ctx.native_ctx);
}

#[cfg(not(target_arch = "wasm32"))]
pub fn resume_sound(sound: &Sound) {
    let ctx = &mut get_context().audio_context;
    sound.0.0.resume(&mut ctx.native_ctx);
}

pub fn set_sound_volume(sound: &Sound, volume: f32) {
    let ctx = &mut get_context().audio_context;
    sound.0.0.set_volume(&mut ctx.native_ctx, volume);
}
