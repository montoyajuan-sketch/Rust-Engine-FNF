use macroquad::audio::{PlaySoundParams, Sound, load_sound_from_bytes, play_sound, stop_sound};

use crate::backend::mod_support;
use crate::objects::CharacterSprite;
use crate::states::input::ControlInputFrame;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameOverAction {
    None,
    RetrySong,
    ExitToFreeplay,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum GameOverPhase {
    FirstDeath,
    DeathLoop,
    Confirming { remaining: f32 },
}

pub struct GameOverState {
    pub boyfriend: CharacterSprite,
    death_sound: Sound,
    loop_music: Sound,
    end_sound: Sound,
    phase: GameOverPhase,
}

impl GameOverState {
    pub async fn load(
        current_boyfriend: Option<&CharacterSprite>,
        antialiasing: bool,
    ) -> Result<Self, String> {
        let (group_position, scroll_factor) = current_boyfriend
            .map(|character| {
                (
                    character.world_position - character.json_position,
                    character.scroll_factor.x,
                )
            })
            .unwrap_or((macroquad::math::Vec2::ZERO, 1.0));
        let source_mod = current_boyfriend.and_then(|character| character.mod_folder.as_deref());

        // Psych first honours dead_character. If none is declared, reuse the
        // playable character only when it already has the complete death cycle.
        // Otherwise retain the standard BF death character as a safe fallback.
        let configured_death_character = current_boyfriend
            .and_then(|character| character.dead_character.as_deref())
            .or_else(|| {
                current_boyfriend
                    .filter(|character| {
                        character.has_animation("firstDeath")
                            && character.has_animation("deathLoop")
                    })
                    .map(|character| character.name.as_str())
            });

        let mut loaded_boyfriend = if let Some(character_id) = configured_death_character {
            CharacterSprite::load_from_mod(
                character_id,
                group_position,
                true,
                scroll_factor,
                antialiasing,
                source_mod,
            )
            .await
        } else {
            None
        };

        if !loaded_boyfriend.as_ref().is_some_and(|character| {
            character.has_animation("firstDeath") && character.has_animation("deathLoop")
        }) {
            loaded_boyfriend =
                CharacterSprite::load("bf-dead", group_position, true, scroll_factor, antialiasing)
                    .await;
        }

        let mut boyfriend = loaded_boyfriend.ok_or_else(|| {
            "No se pudo cargar un personaje con animaciones de muerte".to_string()
        })?;

        if !boyfriend.play_animation_with_force("firstDeath", true) {
            return Err("El personaje de Game Over no contiene firstDeath".into());
        }

        let death_sound = load_audio("assets/sounds/fnf_loss_sfx.ogg").await?;
        let loop_music = load_audio("assets/music/gameOver.ogg").await?;
        let end_sound = load_audio("assets/music/gameOverEnd.ogg").await?;

        play_sound(
            &death_sound,
            PlaySoundParams {
                looped: false,
                volume: 1.0,
            },
        );

        Ok(Self {
            boyfriend,
            death_sound,
            loop_music,
            end_sound,
            phase: GameOverPhase::FirstDeath,
        })
    }

    pub fn update(&mut self, elapsed: f32, mobile_input: ControlInputFrame) -> GameOverAction {
        self.boyfriend.update(elapsed, 0.0, 1.0);

        if self.phase == GameOverPhase::FirstDeath && self.boyfriend.is_animation_finished() {
            self.boyfriend.play_animation_with_force("deathLoop", true);
            play_sound(
                &self.loop_music,
                PlaySoundParams {
                    looped: true,
                    volume: 1.0,
                },
            );
            self.phase = GameOverPhase::DeathLoop;
        }

        if let GameOverPhase::Confirming { remaining } = &mut self.phase {
            *remaining -= elapsed.max(0.0);
            if *remaining <= 0.0 {
                return GameOverAction::RetrySong;
            }
            return GameOverAction::None;
        }

        if mobile_input.accept_pressed || mobile_input.space_pressed {
            self.confirm();
        } else if mobile_input.back_pressed || mobile_input.shift_pressed {
            return GameOverAction::ExitToFreeplay;
        }

        GameOverAction::None
    }

    fn confirm(&mut self) {
        if matches!(self.phase, GameOverPhase::Confirming { .. }) {
            return;
        }

        self.boyfriend
            .play_animation_with_force("deathConfirm", true);
        stop_sound(&self.loop_music);
        play_sound(
            &self.end_sound,
            PlaySoundParams {
                looped: false,
                volume: 1.0,
            },
        );
        // Psych waits 0.7s, then runs its 2s transition before restarting.
        self.phase = GameOverPhase::Confirming { remaining: 2.0 };
    }
}

impl Drop for GameOverState {
    fn drop(&mut self) {
        stop_sound(&self.death_sound);
        stop_sound(&self.loop_music);
        if !matches!(self.phase, GameOverPhase::Confirming { .. }) {
            stop_sound(&self.end_sound);
        }
    }
}

async fn load_audio(path: &str) -> Result<Sound, String> {
    let bytes = mod_support::read_asset_bytes(path)
        .map_err(|error| format!("No se pudo leer {path}: {error}"))?;
    load_sound_from_bytes(&bytes)
        .await
        .map_err(|error| format!("No se pudo cargar {path}: {error}"))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    #[test]
    fn psych_game_over_character_and_audio_assets_are_installed() {
        let raw = fs::read_to_string("assets/characters/bf-dead.json").unwrap();
        let data: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(data["image"], "characters/BOYFRIEND_DEAD");

        let animations = data["animations"].as_array().unwrap();
        for required in ["firstDeath", "deathLoop", "deathConfirm"] {
            assert!(animations.iter().any(|entry| entry["anim"] == required));
        }

        for asset in [
            "assets/images/characters/BOYFRIEND_DEAD.png",
            "assets/images/characters/BOYFRIEND_DEAD.xml",
            "assets/sounds/fnf_loss_sfx.ogg",
            "assets/music/gameOver.ogg",
            "assets/music/gameOverEnd.ogg",
        ] {
            assert!(
                Path::new(asset).is_file(),
                "missing Game Over asset: {asset}"
            );
        }
    }
}
