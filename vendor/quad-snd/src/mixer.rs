use crate::{AudioContext, PlaySoundParams};

use std::cell::Cell;
use std::collections::HashMap;
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

enum AudioMessage {
    AddSound(u32, Arc<[f32]>),
    Play(u32, u32, bool, f32, Arc<AtomicUsize>, Arc<AtomicUsize>),
    PlayMany(Vec<(u32, u32, bool, f32, Arc<AtomicUsize>, Arc<AtomicUsize>)>),
    Seek(u32, usize),
    SetRate(u32, f32),
    Stop(u32),
    StopAll(u32),
    Pause(u32),
    Resume(u32),
    PauseAll(u32),
    ResumeAll(u32),
    SetVolume(u32, f32),
    SetVolumeAll(u32, f32),
    SetMasterVolume(f32),
    Delete(u32),
}

#[derive(Debug)]
pub struct SoundState {
    sound_id: u32,
    play_id: u32,
    sample: f64,
    data: Arc<[f32]>,
    looped: bool,
    volume: f32,
    rate: f32,
    paused: bool,
    position: Arc<AtomicUsize>,
}

impl SoundState {
    /// Mixes stereo frames with linear interpolation, allowing playback-rate
    /// changes without desynchronizing the instrument and vocal stems.
    fn mix_into(&mut self, output: &mut [f32], master_volume: f32) -> bool {
        let sample_count = self.data.len();
        let source_frames = sample_count / 2;
        if source_frames == 0 {
            self.position.store(0, Ordering::Relaxed);
            return false;
        }

        let rate = self.rate.clamp(0.25, 4.0) as f64;
        for frame in output.chunks_exact_mut(2) {
            if self.sample >= sample_count as f64 {
                if self.looped {
                    self.sample %= sample_count as f64;
                } else {
                    self.position.store(sample_count, Ordering::Relaxed);
                    return false;
                }
            }

            let source_frame = (self.sample / 2.0).min((source_frames - 1) as f64);
            let first = source_frame.floor() as usize;
            let second = (first + 1).min(source_frames - 1);
            let blend = (source_frame - first as f64) as f32;

            let left = self.data[first * 2] * (1.0 - blend) + self.data[second * 2] * blend;
            let right =
                self.data[first * 2 + 1] * (1.0 - blend) + self.data[second * 2 + 1] * blend;
            let volume = self.volume * master_volume;
            frame[0] += left * volume;
            frame[1] += right * volume;

            self.sample += rate * 2.0;
        }

        let position = (self.sample as usize).min(sample_count);
        self.position.store(position, Ordering::Relaxed);

        if self.sample >= sample_count as f64 {
            if self.looped {
                self.sample %= sample_count as f64;
                self.position.store(self.sample as usize, Ordering::Relaxed);
                true
            } else {
                false
            }
        } else {
            true
        }
    }
}

pub struct Mixer {
    rx: mpsc::Receiver<AudioMessage>,
    sounds: HashMap<u32, Arc<[f32]>>,
    mixer_state: Vec<SoundState>,
    master_volume: f32,
}

pub struct MixerBuilder {
    rx: mpsc::Receiver<AudioMessage>,
}

pub struct MixerControl {
    tx: mpsc::Sender<AudioMessage>,
    sound_id: Cell<u32>,
    play_id: Cell<u32>,
    sounds: RefCell<HashMap<u32, Arc<[f32]>>>,
}

pub struct Playback {
    play_id: u32,
    position: Arc<AtomicUsize>,
    duration_samples: Arc<AtomicUsize>,
    source_samples: Arc<[f32]>,
    tx: mpsc::Sender<AudioMessage>,
}

impl Playback {
    /// Audio cursor in seconds; samples are decoded to 44.1 kHz stereo.
    pub fn position_seconds(&self) -> f64 {
        self.position.load(Ordering::Relaxed) as f64 / 88_200.0
    }

    /// Duration of the decoded stereo track in seconds.
    pub fn duration_seconds(&self) -> f64 {
        self.duration_samples.load(Ordering::Relaxed) as f64 / 88_200.0
    }

    /// Returns the most recently consumed mono samples from this playback.
    /// The returned window is zero-padded before the start of the track.
    pub fn recent_mono_samples(&self, count: usize) -> Vec<f32> {
        let mut output = vec![0.0; count];
        if count == 0 || self.source_samples.is_empty() {
            return output;
        }

        let end = self.position.load(Ordering::Relaxed).min(self.source_samples.len()) & !1;
        let available_frames = end / 2;
        let take = count.min(available_frames);
        let output_start = count - take;
        let source_start = end.saturating_sub(take * 2);

        for frame in 0..take {
            let index = source_start + frame * 2;
            let left = self.source_samples[index];
            let right = self.source_samples.get(index + 1).copied().unwrap_or(left);
            output[output_start + frame] = (left + right) * 0.5;
        }

        output
    }

    /// Move this playback cursor. The mixer applies the seek on its audio thread.
    pub fn set_position_seconds(&self, seconds: f64) {
        let target = (seconds.max(0.0) * 88_200.0) as usize & !1;
        self.position.store(target, Ordering::Relaxed);
        let _ = self.tx.send(AudioMessage::Seek(self.play_id, target));
    }

    /// Set the audio playback speed (1.0 = normal pitch and duration).
    pub fn set_rate(&self, rate: f32) {
        let rate = if rate.is_finite() {
            rate.clamp(0.25, 4.0)
        } else {
            1.0
        };
        let _ = self.tx.send(AudioMessage::SetRate(self.play_id, rate));
    }

    /// Pause only this playback, keeping its cursor for a later resume.
    pub fn pause(&self, ctx: &AudioContext) {
        ctx.mixer_ctrl.send(AudioMessage::Pause(self.play_id));
    }

    /// Resume a playback previously paused with [`Playback::pause`].
    pub fn resume(&self, ctx: &AudioContext) {
        ctx.mixer_ctrl.send(AudioMessage::Resume(self.play_id));
    }

    pub fn stop(self, ctx: &AudioContext) {
        ctx.mixer_ctrl.send(AudioMessage::Stop(self.play_id));
    }

    pub fn set_volume(&self, ctx: &AudioContext, volume: f32) {
        ctx.mixer_ctrl
            .send(AudioMessage::SetVolume(self.play_id, volume));
    }
}

impl MixerControl {
    pub fn load(&self, data: &[u8]) -> u32 {
        let sound_id = self.sound_id.get();

        let samples: Arc<[f32]> = load_samples_from_file(data).unwrap().into();
        self.sounds.borrow_mut().insert(sound_id, samples.clone());

        self.tx
            .send(crate::mixer::AudioMessage::AddSound(sound_id, samples))
            .unwrap_or_else(|_| println!("Audio thread died"));
        self.sound_id.set(sound_id + 1);

        sound_id
    }

    pub fn play(&self, sound_id: u32, params: PlaySoundParams) -> Playback {
        let play_id = self.play_id.get();
        self.play_id.set(play_id + 1);
        let position = Arc::new(AtomicUsize::new(0));
        let duration_samples = Arc::new(AtomicUsize::new(0));

        self.send(AudioMessage::Play(
            sound_id,
            play_id,
            params.looped,
            params.volume,
            position.clone(),
            duration_samples.clone(),
        ));

        let source_samples = self
            .sounds
            .borrow()
            .get(&sound_id)
            .cloned()
            .unwrap_or_else(|| Arc::from([]));

        Playback {
            play_id,
            position,
            duration_samples,
            source_samples,
            tx: self.tx.clone(),
        }
    }

    /// Starts every stem from the same audio callback/buffer boundary.
    pub fn play_many(&self, sounds: &[(u32, bool, f32)]) -> Vec<Playback> {
        let mut pending = Vec::with_capacity(sounds.len());
        let mut playbacks = Vec::with_capacity(sounds.len());

        for &(sound_id, looped, volume) in sounds {
            let play_id = self.play_id.get();
            self.play_id.set(play_id.wrapping_add(1));
            let position = Arc::new(AtomicUsize::new(0));
            let duration_samples = Arc::new(AtomicUsize::new(0));
            pending.push((
                sound_id,
                play_id,
                looped,
                volume,
                position.clone(),
                duration_samples.clone(),
            ));
            let source_samples = self
                .sounds
                .borrow()
                .get(&sound_id)
                .cloned()
                .unwrap_or_else(|| Arc::from([]));
            playbacks.push(Playback {
                play_id,
                position,
                duration_samples,
                source_samples,
                tx: self.tx.clone(),
            });
        }

        if !pending.is_empty() {
            self.send(AudioMessage::PlayMany(pending));
        }

        playbacks
    }

    pub fn stop(&self, play_id: u32) {
        self.send(AudioMessage::Stop(play_id));
    }

    pub fn stop_all(&self, sound_id: u32) {
        self.send(AudioMessage::StopAll(sound_id));
    }

    pub fn pause_all(&self, sound_id: u32) {
        self.send(AudioMessage::PauseAll(sound_id));
    }

    pub fn resume_all(&self, sound_id: u32) {
        self.send(AudioMessage::ResumeAll(sound_id));
    }

    pub fn set_volume_all(&self, sound_id: u32, volume: f32) {
        self.send(AudioMessage::SetVolumeAll(sound_id, volume));
    }

    pub fn set_master_volume(&self, volume: f32) {
        self.send(AudioMessage::SetMasterVolume(if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            1.0
        }));
    }

    pub fn delete(&self, sound_id: u32) {
        self.sounds.borrow_mut().remove(&sound_id);
        self.send(AudioMessage::Delete(sound_id));
    }

    fn send(&self, message: AudioMessage) {
        self.tx
            .send(message)
            .unwrap_or_else(|_| println!("Audio thread died"))
    }
}

impl MixerBuilder {
    pub fn build(self) -> Mixer {
        Mixer {
            rx: self.rx,
            sounds: HashMap::new(),
            mixer_state: vec![],
            master_volume: 1.0,
        }
    }
}

impl Mixer {
    pub fn new() -> (MixerBuilder, MixerControl) {
        let (tx, rx) = mpsc::channel();

        (
            MixerBuilder { rx },
            MixerControl {
                tx,
                sound_id: Cell::new(0),
                play_id: Cell::new(0),
                sounds: RefCell::new(HashMap::new()),
            },
        )
    }

    pub fn fill_audio_buffer(&mut self, buffer: &mut [f32], _frames: usize) {
        while let Ok(message) = self.rx.try_recv() {
            match message {
                AudioMessage::AddSound(id, data) => {
                    self.sounds.insert(id, data);
                }
                AudioMessage::Play(
                    sound_id,
                    play_id,
                    looped,
                    volume,
                    position,
                    duration_samples,
                ) => {
                    if let Some(data) = self.sounds.get(&sound_id) {
                        duration_samples.store(data.len(), Ordering::Relaxed);
                        self.mixer_state.push(SoundState {
                            sound_id,
                            play_id,
                            sample: 0.0,
                            data: data.clone(),
                            looped,
                            volume,
                            rate: 1.0,
                            paused: false,
                            position,
                        });
                    }
                }
                AudioMessage::PlayMany(entries) => {
                    for (sound_id, play_id, looped, volume, position, duration_samples) in entries {
                        if let Some(data) = self.sounds.get(&sound_id) {
                            duration_samples.store(data.len(), Ordering::Relaxed);
                            self.mixer_state.push(SoundState {
                                sound_id,
                                play_id,
                                sample: 0.0,
                                data: data.clone(),
                                looped,
                                volume,
                                rate: 1.0,
                                paused: false,
                                position,
                            });
                        }
                    }
                }
                AudioMessage::Seek(play_id, target_sample) => {
                    if let Some(sound) = self.mixer_state.iter_mut().find(|s| s.play_id == play_id)
                    {
                        let last_sample = sound.data.len().saturating_sub(2) & !1;
                        sound.sample = target_sample.min(last_sample) as f64;
                        sound
                            .position
                            .store(sound.sample as usize, Ordering::Relaxed);
                    }
                }
                AudioMessage::SetRate(play_id, rate) => {
                    if let Some(sound) = self.mixer_state.iter_mut().find(|s| s.play_id == play_id)
                    {
                        sound.rate = if rate.is_finite() {
                            rate.clamp(0.25, 4.0)
                        } else {
                            1.0
                        };
                    }
                }
                AudioMessage::Stop(play_id) => {
                    if let Some(i) = self.mixer_state.iter().position(|s| s.play_id == play_id) {
                        self.mixer_state.swap_remove(i);
                    }
                }
                AudioMessage::StopAll(sound_id) => {
                    for i in (0..self.mixer_state.len()).rev() {
                        if self.mixer_state[i].sound_id == sound_id {
                            self.mixer_state.swap_remove(i);
                        }
                    }
                }
                AudioMessage::Pause(play_id) => {
                    if let Some(sound) =
                        self.mixer_state.iter_mut().find(|s| s.play_id == play_id)
                    {
                        sound.paused = true;
                    }
                }
                AudioMessage::Resume(play_id) => {
                    if let Some(sound) =
                        self.mixer_state.iter_mut().find(|s| s.play_id == play_id)
                    {
                        sound.paused = false;
                    }
                }
                AudioMessage::PauseAll(sound_id) => {
                    for sound in self
                        .mixer_state
                        .iter_mut()
                        .filter(|s| s.sound_id == sound_id)
                    {
                        sound.paused = true;
                    }
                }
                AudioMessage::ResumeAll(sound_id) => {
                    for sound in self
                        .mixer_state
                        .iter_mut()
                        .filter(|s| s.sound_id == sound_id)
                    {
                        sound.paused = false;
                    }
                }
                AudioMessage::SetVolume(play_id, volume) => {
                    if let Some(sound) = self.mixer_state.iter_mut().find(|s| s.play_id == play_id)
                    {
                        sound.volume = volume;
                    }
                }
                AudioMessage::SetVolumeAll(sound_id, volume) => {
                    for sound in self
                        .mixer_state
                        .iter_mut()
                        .filter(|s| s.sound_id == sound_id)
                    {
                        sound.volume = volume;
                    }
                }
                AudioMessage::SetMasterVolume(volume) => {
                    self.master_volume = if volume.is_finite() {
                        volume.clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                }
                AudioMessage::Delete(sound_id) => {
                    for i in (0..self.mixer_state.len()).rev() {
                        if self.mixer_state[i].sound_id == sound_id {
                            self.mixer_state.swap_remove(i);
                        }
                    }
                    self.sounds.remove(&sound_id);
                }
            }
        }

        // zeroize the output, then mix every active stereo stem at its own rate.
        buffer.fill(0.0);

        let master_volume = self.master_volume;
        let mut i = 0;
        while let Some(sound) = self.mixer_state.get_mut(i) {
            if sound.paused {
                i += 1;
                continue;
            }

            if sound.mix_into(buffer, master_volume) {
                i += 1;
            } else {
                self.mixer_state.swap_remove(i);
            }
        }
    }
}

#[cfg(test)]
mod synchronized_playback_tests {
    use super::{Mixer, Playback};
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc;

    #[test]
    fn master_volume_scales_audio_that_is_already_playing() {
        let (builder, control) = Mixer::new();
        let mut mixer = builder.build();
        let source: Arc<[f32]> = Arc::from(vec![0.4_f32; 128]);
        mixer.sounds.insert(1, source.clone());
        control.sounds.borrow_mut().insert(1, source);

        let _playback = control.play(
            1,
            crate::PlaySoundParams {
                looped: true,
                volume: 1.0,
            },
        );

        let mut buffer = [0.0_f32; 4];
        mixer.fill_audio_buffer(&mut buffer, 2);
        assert!(buffer.iter().all(|sample| (*sample - 0.4).abs() < 0.0001));

        control.set_master_volume(0.5);
        mixer.fill_audio_buffer(&mut buffer, 2);
        assert!(buffer.iter().all(|sample| (*sample - 0.2).abs() < 0.0001));
    }

    #[test]
    fn playback_exposes_recent_mono_samples_for_spectral_analysis() {
        let (tx, _rx) = mpsc::channel();
        let playback = Playback {
            play_id: 7,
            position: Arc::new(AtomicUsize::new(6)),
            duration_samples: Arc::new(AtomicUsize::new(6)),
            source_samples: Arc::from(vec![0.2_f32, 0.4, 0.4, 0.6, 0.6, 0.8]),
            tx,
        };

        let samples = playback.recent_mono_samples(4);
        assert_eq!(samples.len(), 4);
        assert_eq!(samples[0], 0.0);
        assert!((samples[1] - 0.3).abs() < 0.0001);
        assert!((samples[2] - 0.5).abs() < 0.0001);
        assert!((samples[3] - 0.7).abs() < 0.0001);
    }

    #[test]
    fn batched_stems_advance_together_and_pause_without_losing_position() {
        let (builder, control) = Mixer::new();
        let mut mixer = builder.build();

        mixer.sounds.insert(1, Arc::from(vec![0.25_f32; 64]));
        mixer.sounds.insert(2, Arc::from(vec![0.5_f32; 64]));

        let playbacks = control.play_many(&[(1, false, 1.0), (2, false, 1.0)]);
        assert_eq!(playbacks.len(), 2);

        let mut buffer = [0.0_f32; 4];
        mixer.fill_audio_buffer(&mut buffer, 2);

        let first_position = playbacks[0].position_seconds();
        let second_position = playbacks[1].position_seconds();
        assert!(first_position > 0.0);
        assert_eq!(first_position, second_position);

        control.pause_all(1);
        control.pause_all(2);
        mixer.fill_audio_buffer(&mut buffer, 2);
        let paused_position = playbacks[0].position_seconds();
        mixer.fill_audio_buffer(&mut buffer, 2);

        assert_eq!(playbacks[0].position_seconds(), paused_position);
        assert_eq!(playbacks[1].position_seconds(), paused_position);

        control.resume_all(1);
        control.resume_all(2);
        mixer.fill_audio_buffer(&mut buffer, 2);

        assert!(playbacks[0].position_seconds() > paused_position);
        assert_eq!(
            playbacks[0].position_seconds(),
            playbacks[1].position_seconds()
        );
    }

    #[test]
    fn seeking_synchronized_stems_keeps_their_positions_and_reports_duration() {
        let (builder, control) = Mixer::new();
        let mut mixer = builder.build();

        mixer.sounds.insert(1, Arc::from(vec![0.25_f32; 176_400]));
        mixer.sounds.insert(2, Arc::from(vec![0.5_f32; 176_400]));

        let playbacks = control.play_many(&[(1, false, 1.0), (2, false, 1.0)]);
        let mut buffer = [0.0_f32; 4];
        mixer.fill_audio_buffer(&mut buffer, 2);

        assert!((playbacks[0].duration_seconds() - 2.0).abs() < 0.0001);
        assert!((playbacks[1].duration_seconds() - 2.0).abs() < 0.0001);

        playbacks[0].set_position_seconds(0.5);
        playbacks[1].set_position_seconds(0.5);
        mixer.fill_audio_buffer(&mut buffer, 2);

        assert!((playbacks[0].position_seconds() - 0.5).abs() < 0.001);
        assert!((playbacks[1].position_seconds() - 0.5).abs() < 0.001);
        assert_eq!(
            playbacks[0].position_seconds(),
            playbacks[1].position_seconds()
        );
    }

    #[test]
    fn playback_rate_changes_audio_cursor_speed_for_every_stem() {
        let (builder, control) = Mixer::new();
        let mut mixer = builder.build();

        mixer.sounds.insert(1, Arc::from(vec![0.25_f32; 176_400]));
        mixer.sounds.insert(2, Arc::from(vec![0.5_f32; 176_400]));

        let playbacks = control.play_many(&[(1, false, 1.0), (2, false, 1.0)]);
        for playback in &playbacks {
            playback.set_rate(2.0);
        }

        // 22,050 stereo output frames take 0.5 seconds and consume one second
        // of source audio at 2x speed.
        let mut buffer = vec![0.0_f32; 44_100];
        mixer.fill_audio_buffer(&mut buffer, 22_050);

        assert!((playbacks[0].position_seconds() - 1.0).abs() < 0.001);
        assert!((playbacks[1].position_seconds() - 1.0).abs() < 0.001);
        assert_eq!(
            playbacks[0].position_seconds(),
            playbacks[1].position_seconds()
        );
    }
}

/// Parse ogg/wav/etc and get  resampled to 44100, 2 channel data
pub fn load_samples_from_file(bytes: &[u8]) -> Result<Vec<f32>, ()> {
    let mut audio_stream = {
        let file = std::io::Cursor::new(bytes);
        audrey::Reader::new(file).unwrap()
    };

    let description = audio_stream.description();
    let channels_count = description.channel_count();
    assert!(channels_count == 1 || channels_count == 2);

    let mut frames: Vec<f32> = Vec::with_capacity(4096);
    let mut samples_iterator = audio_stream
        .samples::<f32>()
        .map(std::result::Result::unwrap);

    // audrey's frame docs: "TODO: Should consider changing this behaviour to check the audio file's actual number of channels and automatically convert to F's number of channels while reading".
    // lets fix this TODO here
    if channels_count == 1 {
        frames.extend(samples_iterator.flat_map(|sample| [sample, sample]));
    } else if channels_count == 2 {
        frames.extend(samples_iterator);
    }

    let sample_rate = description.sample_rate();

    // stupid nearest-neighbor resampler
    if sample_rate != 44100 {
        let mut new_length = ((44100 as f32 / sample_rate as f32) * frames.len() as f32) as usize;

        // `new_length` must be an even number
        new_length -= new_length % 2;

        let mut resampled = vec![0.0; new_length];

        for (n, sample) in resampled.chunks_exact_mut(2).enumerate() {
            let ix = 2 * ((n as f32 / new_length as f32) * frames.len() as f32) as usize;
            sample[0] = frames[ix];
            sample[1] = frames[ix + 1];
        }
        return Ok(resampled);
    }

    Ok(frames)
}
