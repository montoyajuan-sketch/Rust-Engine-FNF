//! Command-line launch options.
//!
//! They exist so automated captures and debugging sessions can jump straight
//! into a chart instead of driving the menus with synthetic keyboard/mouse
//! input. Normal launches without arguments keep the existing title flow.

use crate::states::client_prefs::ClientPrefsData;
use crate::states::freeplay::{FreeplayDifficulty, FreeplaySong};

pub const HELP: &str = "\
Rust Engine FNF - opciones de linea de comandos

  --song <cancion>        Inicia directamente una cancion de Freeplay.
  --chart <archivo>       Inicia directamente un chart JSON (omite Freeplay).
  --render-folder <ruta>  Renderiza todos los charts de una carpeta.
  --difficulty <nombre>   Dificultad a usar (por defecto, Normal).
  --render                Activa Classic Rendering Mode en esta ejecucion.
  --fps <1-1000>          Sobrescribe Video Framerate en esta ejecucion.
  --quality <1-100>       Sobrescribe JPEG Quality en esta ejecucion.
  --lossless              Guarda capturas PNG sin perdida.
  --exit-after-render     Cierra el juego al terminar la captura clasica.
  -h, --help              Muestra esta ayuda.
";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchOptions {
    pub song: Option<String>,
    pub chart: Option<String>,
    pub render_folder: Option<String>,
    pub difficulty: Option<String>,
    pub classic_render: bool,
    pub exit_after_render: bool,
    pub target_fps: Option<i32>,
    pub quality: Option<i32>,
    pub lossless: bool,
    pub help: bool,
}

impl LaunchOptions {
    pub fn parse<I>(args: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = String>,
    {
        let mut options = Self::default();
        let mut args = args.into_iter();

        while let Some(argument) = args.next() {
            let (flag, inline) = match argument.split_once('=') {
                Some((flag, value)) => (flag, Some(value.to_string())),
                None => (argument.as_str(), None),
            };

            match flag {
                "--song" => options.song = Some(take_value(flag, inline, &mut args)?),
                "--chart" => options.chart = Some(take_value(flag, inline, &mut args)?),
                "--render-folder" => {
                    options.render_folder = Some(take_value(flag, inline, &mut args)?)
                }
                "--difficulty" => options.difficulty = Some(take_value(flag, inline, &mut args)?),
                "--fps" => {
                    let value = take_value(flag, inline, &mut args)?;
                    options.target_fps = Some(parse_ranged(flag, &value, 1, 1000)?);
                }
                "--quality" => {
                    let value = take_value(flag, inline, &mut args)?;
                    options.quality = Some(parse_ranged(flag, &value, 1, 100)?);
                }
                "--render" | "--classic-render" => {
                    reject_value(flag, inline)?;
                    options.classic_render = true;
                }
                "--lossless" => {
                    reject_value(flag, inline)?;
                    options.lossless = true;
                }
                "--exit-after-render" => {
                    reject_value(flag, inline)?;
                    options.exit_after_render = true;
                }
                "-h" | "--help" => {
                    reject_value(flag, inline)?;
                    options.help = true;
                }
                other => {
                    return Err(format!(
                        "Argumento no reconocido: {other}. Usa --help para ver las opciones."
                    ));
                }
            }
        }

        if options.song.is_some() && options.chart.is_some() {
            return Err("--song y --chart no se pueden usar juntos.".to_string());
        }
        if options.render_folder.is_some() {
            if options.song.is_some() || options.chart.is_some() {
                return Err(
                    "--render-folder no se puede usar junto con --song o --chart.".to_string(),
                );
            }
            if options.difficulty.is_some() {
                return Err("--difficulty no se puede usar junto con --render-folder.".to_string());
            }
            options.classic_render = true;
        }
        if options.chart.is_some() && options.difficulty.is_some() {
            return Err("--difficulty no se puede usar junto con --chart.".to_string());
        }
        if options.song.is_none() && options.chart.is_none() && options.difficulty.is_some() {
            return Err("--difficulty solo se puede usar junto con --song.".to_string());
        }

        Ok(options)
    }

    /// Applies per-launch overrides without writing them to the save file.
    pub fn apply_to_prefs(&self, prefs: &mut ClientPrefsData) {
        if self.classic_render {
            prefs.ffmpegMode = true;
        }
        if let Some(fps) = self.target_fps {
            prefs.targetFPS = fps;
        }
        if let Some(quality) = self.quality {
            prefs.quality = quality;
        }
        if self.lossless {
            prefs.lossless = true;
        }
    }
}

fn take_value(
    flag: &str,
    inline: Option<String>,
    args: &mut impl Iterator<Item = String>,
) -> Result<String, String> {
    let value = match inline {
        Some(value) => value,
        None => args
            .next()
            .ok_or_else(|| format!("Falta el valor para {flag}."))?,
    };
    let value = value.trim().to_string();
    if value.is_empty() || value.starts_with("--") {
        return Err(format!("Valor invalido para {flag}: '{value}'."));
    }
    Ok(value)
}

fn reject_value(flag: &str, inline: Option<String>) -> Result<(), String> {
    if inline.is_some() {
        Err(format!("{flag} no acepta un valor."))
    } else {
        Ok(())
    }
}

fn parse_ranged(flag: &str, value: &str, min: i32, max: i32) -> Result<i32, String> {
    let parsed = value
        .parse::<i32>()
        .map_err(|_| format!("{flag} espera un numero entero entre {min} y {max}."))?;
    if !(min..=max).contains(&parsed) {
        return Err(format!("{flag} debe estar entre {min} y {max}."));
    }
    Ok(parsed)
}

fn normalized(value: &str) -> String {
    value
        .chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Finds a Freeplay song by display name or chart key, ignoring punctuation
/// and capitalization ("2Hot", "2hot" and "2-hot" all match).
pub fn find_song<'a>(songs: &'a [FreeplaySong], query: &str) -> Option<&'a FreeplaySong> {
    let needle = normalized(query);
    if needle.is_empty() {
        return None;
    }
    songs
        .iter()
        .find(|song| normalized(&song.name) == needle || normalized(&song.key) == needle)
}

/// Selects the requested difficulty, or Normal when available, or the first
/// chart the song exposes.
pub fn select_difficulty<'a>(
    song: &'a FreeplaySong,
    requested: Option<&str>,
) -> Result<&'a FreeplayDifficulty, String> {
    if let Some(requested) = requested {
        return song
            .difficulties
            .iter()
            .find(|difficulty| difficulty.name.eq_ignore_ascii_case(requested))
            .ok_or_else(|| {
                format!(
                    "La cancion '{}' no tiene la dificultad '{}'. Disponibles: {}.",
                    song.name,
                    requested,
                    difficulty_names(song)
                )
            });
    }

    song.difficulties
        .iter()
        .find(|difficulty| difficulty.name.eq_ignore_ascii_case("Normal"))
        .or_else(|| song.difficulties.first())
        .ok_or_else(|| format!("La cancion '{}' no tiene charts disponibles.", song.name))
}

fn difficulty_names(song: &FreeplaySong) -> String {
    if song.difficulties.is_empty() {
        return "ninguna".to_string();
    }
    song.difficulties
        .iter()
        .map(|difficulty| difficulty.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(name: &str, key: &str, difficulties: &[&str]) -> FreeplaySong {
        FreeplaySong {
            name: name.to_string(),
            key: key.to_string(),
            mod_dir: String::new(),
            asset_mod_dir: String::new(),
            character: "bf".to_string(),
            week_id: "week".to_string(),
            week_name: "Week".to_string(),
            color: [0, 0, 0],
            difficulties: difficulties
                .iter()
                .map(|name| FreeplayDifficulty {
                    name: (*name).to_string(),
                    chart_path: format!("assets/data/{key}/{key}-{name}.json").into(),
                })
                .collect(),
            bpm: 120.0,
        }
    }

    #[test]
    fn parses_direct_launch_flags() {
        let options = LaunchOptions::parse(
            [
                "--song",
                "2hot",
                "--difficulty",
                "hard",
                "--render",
                "--fps",
                "60",
                "--quality=80",
                "--lossless",
                "--exit-after-render",
            ]
            .map(str::to_string),
        )
        .expect("valid command line");

        assert_eq!(options.song.as_deref(), Some("2hot"));
        assert_eq!(options.difficulty.as_deref(), Some("hard"));
        assert!(options.classic_render);
        assert!(options.exit_after_render);
        assert_eq!(options.target_fps, Some(60));
        assert_eq!(options.quality, Some(80));
        assert!(options.lossless);
        assert!(!options.help);
    }

    #[test]
    fn accepts_a_direct_chart_path_without_a_freeplay_song() {
        let options = LaunchOptions::parse(
            [
                "--chart",
                "mods/My Pack/songs/custom/custom-hard.json",
                "--render",
            ]
            .map(str::to_string),
        )
        .expect("valid chart launch");

        assert_eq!(
            options.chart.as_deref(),
            Some("mods/My Pack/songs/custom/custom-hard.json")
        );
        assert!(options.song.is_none());
        assert!(options.classic_render);
        assert!(
            LaunchOptions::parse(["--chart", "a.json", "--song", "2hot"].map(str::to_string))
                .is_err()
        );
        assert!(
            LaunchOptions::parse(["--chart", "a.json", "--difficulty", "Hard"].map(str::to_string))
                .is_err()
        );
    }

    #[test]
    fn accepts_a_folder_render_and_forces_classic_rendering() {
        let options = LaunchOptions::parse(
            [
                "--render-folder",
                "mods/My Pack",
                "--render",
                "--fps",
                "30",
                "--exit-after-render",
            ]
            .map(str::to_string),
        )
        .expect("valid folder render");
        assert_eq!(options.render_folder.as_deref(), Some("mods/My Pack"));
        assert!(options.classic_render);
        assert_eq!(options.target_fps, Some(30));

        let options = LaunchOptions::parse(["--render-folder", "mods/pack"].map(str::to_string))
            .expect("folder render implies classic rendering");
        assert!(options.classic_render);

        assert!(
            LaunchOptions::parse(
                ["--render-folder", "mods/pack", "--song", "2hot"].map(str::to_string)
            )
            .is_err()
        );
        assert!(
            LaunchOptions::parse(
                ["--render-folder", "mods/pack", "--chart", "a.json"].map(str::to_string)
            )
            .is_err()
        );
        assert!(
            LaunchOptions::parse(
                ["--render-folder", "mods/pack", "--difficulty", "Hard"].map(str::to_string)
            )
            .is_err()
        );
    }

    #[test]
    fn accepts_equals_and_classic_render_alias() {
        let options = LaunchOptions::parse(
            [
                "--song=Lit Up",
                "--difficulty=Easy",
                "--classic-render",
                "--fps=144",
            ]
            .map(str::to_string),
        )
        .expect("valid command line");

        assert_eq!(options.song.as_deref(), Some("Lit Up"));
        assert_eq!(options.difficulty.as_deref(), Some("Easy"));
        assert!(options.classic_render);
        assert_eq!(options.target_fps, Some(144));
    }

    #[test]
    fn rejects_unknown_flags_and_values_outside_the_supported_ranges() {
        assert!(LaunchOptions::parse(["--nope"].map(str::to_string)).is_err());
        assert!(LaunchOptions::parse(["--song"].map(str::to_string)).is_err());
        assert!(
            LaunchOptions::parse(["--song", "--render"].map(str::to_string)).is_err(),
            "a flag cannot be consumed as the song name"
        );
        assert!(LaunchOptions::parse(["--fps", "0"].map(str::to_string)).is_err());
        assert!(LaunchOptions::parse(["--fps=1001"].map(str::to_string)).is_err());
        assert!(LaunchOptions::parse(["--quality", "101"].map(str::to_string)).is_err());
        assert!(LaunchOptions::parse(["--render=yes"].map(str::to_string)).is_err());
        assert!(
            LaunchOptions::parse(["--difficulty", "hard"].map(str::to_string)).is_err(),
            "a difficulty needs a song to apply to"
        );
    }

    #[test]
    fn applies_overrides_only_to_the_in_memory_preferences() {
        let mut prefs = ClientPrefsData::default();
        let original_fps = prefs.targetFPS;
        let options = LaunchOptions {
            classic_render: true,
            target_fps: Some(144),
            quality: Some(90),
            lossless: true,
            ..LaunchOptions::default()
        };

        options.apply_to_prefs(&mut prefs);

        assert!(prefs.ffmpegMode);
        assert!(prefs.lossless);
        assert_eq!(prefs.targetFPS, 144);
        assert_eq!(prefs.quality, 90);
        assert_ne!(prefs.targetFPS, original_fps);
    }

    #[test]
    fn finds_songs_by_name_or_key_ignoring_case_and_punctuation() {
        let songs = vec![
            song("Lit Up", "lit-up", &["Normal"]),
            song("2Hot", "2hot", &["Easy", "Normal", "Hard"]),
        ];

        assert_eq!(
            find_song(&songs, "2-hot").map(|song| song.key.as_str()),
            Some("2hot")
        );
        assert_eq!(
            find_song(&songs, "2HOT").map(|song| song.name.as_str()),
            Some("2Hot")
        );
        assert_eq!(
            find_song(&songs, "lit up").map(|song| song.key.as_str()),
            Some("lit-up")
        );
        assert!(find_song(&songs, "missing").is_none());
        assert!(find_song(&songs, "   ").is_none());
    }

    #[test]
    fn chooses_normal_by_default_and_reports_missing_difficulties() {
        let songs = vec![
            song("2Hot", "2hot", &["Easy", "Normal", "Hard"]),
            song("Only Easy", "only-easy", &["Easy"]),
        ];

        assert_eq!(
            select_difficulty(&songs[0], None)
                .expect("normal difficulty")
                .name,
            "Normal"
        );
        assert_eq!(
            select_difficulty(&songs[0], Some("hard"))
                .expect("case-insensitive difficulty")
                .name,
            "Hard"
        );
        assert_eq!(
            select_difficulty(&songs[1], None)
                .expect("falls back to the first chart")
                .name,
            "Easy"
        );

        let error = select_difficulty(&songs[0], Some("Expert")).expect_err("unknown difficulty");
        assert!(error.contains("Easy, Normal, Hard"));
    }
}
