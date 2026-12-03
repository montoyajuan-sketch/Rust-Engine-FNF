#![allow(non_snake_case, dead_code)]

use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fs, path::Path};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ClientPrefsData {
    // Psych Engine 1.0.4 SaveVariables, used by the Options menus.
    /// Two editable keyboard keys per Psych control name.
    pub keyboardBinds: HashMap<String, [String; 2]>,
    /// Two editable XInput controller buttons per Psych control name.
    pub gamepadBinds: HashMap<String, [String; 2]>,
    pub masterVolume: f32,
    /// Psych Online-compatible equipped skin: [base name, left suffix, right suffix, mod folder].
    /// The selected player variant is applied when a chart does not already use this character.
    pub currentSkin: Option<[String; 4]>,
    /// True when the equipped character has no player variant and uses
    /// Dad-side camera offsets adapted to the Boyfriend convention.
    pub currentSkinAsPlayer: bool,
    /// Character Select favourites, stored as "character:mod" identifiers.
    pub favSkins: Vec<String>,
    /// Nickname used by player-hosted online rooms.
    pub onlineNickname: String,
    /// cloudflared executable path. Defaults to the local MCP-installed binary on this PC.
    pub cloudflaredPath: String,
    /// `random` starts a Cloudflare Quick Tunnel; `custom` uses this PC's named tunnel.
    pub onlineTunnelMode: String,
    pub onlineCustomUrl: String,
    pub onlineTunnelName: String,
    pub onlineCloudflaredConfig: String,
    pub onlinePort: u16,
    pub middleScroll: bool,
    pub opponentStrums: bool,
    pub showFPS: bool,
    pub showMemory: bool,
    pub unlimitedFPS: bool,
    // Psych Engine Mobile 0.71h Android controls.
    #[cfg(feature = "mobile-controls")]
    pub mobileControlsMode: u8,
    #[cfg(feature = "mobile-controls")]
    pub mobileControlsPreview: bool,
    #[cfg(feature = "mobile-controls")]
    pub spaceExtend: bool,
    #[cfg(feature = "mobile-controls")]
    pub shiftExtend: bool,
    #[cfg(feature = "mobile-controls")]
    pub hitboxLocation: String,
    #[cfg(feature = "mobile-controls")]
    pub hitboxalpha: f32,
    #[cfg(feature = "mobile-controls")]
    pub VirtualPadAlpha: f32,
    /// Custom positions in Psych's 1280x720 canvas: left, down, up, right, shift, space.
    #[cfg(feature = "mobile-controls")]
    pub mobileCustomButtons: [[f32; 2]; 6],
    pub flashing: bool,
    pub autoPause: bool,
    pub lowQuality: bool,
    pub cacheOnGPU: bool,
    /// JS Engine `dynamicSpawnTime`: note spawn time follows scroll speed.
    pub dynamicSpawnTime: bool,
    /// JS Engine `noteSpawnTime`: spawn-time multiplier when Automatic is off.
    pub noteSpawnTime: f32,
    /// Window resolution as `WIDTHxHEIGHT`, matching JS Engine's option.
    pub resolution: String,
    pub framerate: i32,
    pub noteSkin: String,
    pub splashSkin: String,
    pub splashAlpha: f32,
    /// Maximum simultaneous Note Splashes per receptor. 0 disables the limit.
    pub splashLimit: i32,
    /// Maximum simultaneous sustain splashes (hold covers) per receptor.
    /// 0 disables the limit.
    pub sustainSplashLimit: i32,
    /// Psych's "Note Splashes" toggle: when off, Sick hits do not spawn particles.
    pub noteSplashes: bool,
    /// Psych's "Opponent Note Splashes" toggle.
    pub oppNoteSplashes: bool,
    /// JS Engine `noteColorStyle`: Normal, Quant-Based, Char-Based, Grayscale or Rainbow.
    pub noteColorStyle: String,
    /// Seconds per full Rainbow cycle (`rainbowTime`).
    pub rainbowTime: f32,
    /// Disables RGBPalette recoloring for notes and note splashes.
    pub disableNoteRGB: bool,
    /// Draws a live notes-per-second counter during gameplay.
    pub showNPS: bool,
    /// Draws moving notes. Receptors and the chart keep working when this is off.
    pub showNotes: bool,
    /// Alpha used by the automatic/opponent note field while Middlescroll is on.
    pub oppNoteAlpha: f32,
    /// Draws how many notes are currently rendered on screen.
    pub showRenderedNotes: bool,
    /// JS Engine "Chars & BG": draws the stage and characters during gameplay.
    pub charsAndBG: bool,
    /// JS Engine "Light Opponent Strums": lights the opponent receptors.
    pub opponentLightStrum: bool,
    /// JS Engine "Light Botplay Strums": lights the player receptors during Botplay.
    pub botLightStrum: bool,
    /// JS Engine "Light Player Strums": lights the player receptors on manual hits.
    pub playerLightStrum: bool,
    /// JS Engine "Show MS Popup": shows the signed hit offset after a judgement.
    pub showMS: bool,
    /// JS Engine "Disable onSpawnNote Lua Calls".
    pub noSpawnFunc: bool,
    /// JS Engine "Disable Hit Lua Calls".
    pub noHitFuncs: bool,
    /// JS Engine "Even LESS Botplay Lag": skips Botplay popups and hold splashes.
    pub lessBotLag: bool,
    /// JS Engine "Max Rendered Notes": 0 means unlimited.
    pub maxNotes: i32,
    /// JS Engine "Classic Rendering Mode" (`ffmpegMode` + `oldFFmpegMode` in
    /// the original save). Rust Engine only implements the classic screenshot
    /// path, so this single toggle enables singleplayer gameplay capture.
    pub ffmpegMode: bool,
    /// Capture/output framerate used by the classic renderer.
    pub targetFPS: i32,
    /// Saves PNG screenshots instead of the default JPEG frames.
    pub lossless: bool,
    /// JPEG quality used by the classic renderer.
    pub quality: i32,
    /// Hides the BOTPLAY watermark when Botplay is active.
    pub botplayWatermark: bool,
    /// Fades the BOTPLAY watermark in and out instead of leaving it static.
    pub botTxtFade: bool,
    /// Shows Psych's MISS rating popup when a note is missed.
    pub missRating: bool,
    /// Replaces rating/combo sprites with a compact text popup.
    pub simplePopups: bool,
    /// Rating sprite set under `images/ratings/`.
    pub ratingType: String,
    /// Rating quote list under `data/ratingQuotes/`.
    pub rateNameStuff: String,
    /// Menu music variation (`freakyMenu-<name>`), or `Default`/`None`.
    pub daMenuMusic: String,
    /// How many frames the performance overlay waits before refreshing the FPS number.
    pub fpsRate: i32,
    /// Shows the peak RAM value next to the current memory usage.
    pub showMaxRam: bool,
    /// Adds frame time and screen size to the performance overlay.
    pub debugInfo: bool,
    pub ghostTapping: bool,
    pub noReset: bool,
    pub hitsoundVolume: f32,
    /// JS Engine `hitsoundType`: file stem under `sounds/hitsounds`, or `none`.
    pub hitsoundType: String,
    pub pauseMusic: String,
    pub checkForUpdates: bool,
    pub safeFrames: f32,
    pub discordRPC: bool,
    pub loadingScreen: bool,
    pub language: String,
    pub scrolltype: String,
    pub scrollspeed: f32,
    pub healthgain: f32,
    pub healthloss: f32,
    pub instakill: bool,
    pub practice: bool,
    pub botplay: bool,
    pub opponentplay: bool,
    /// Psych's "Opponent Health Drain": opponent note hits damage the player.
    pub opponentDrain: bool,
    /// Psych's "Health Drain Level": multiplier for opponent note damage.
    pub drainLevel: f32,
    pub downScroll: bool,
    pub hideHud: bool,
    /// Psych's "BF Icon Style": swaps the Boyfriend health icon texture.
    pub bfIconStyle: String,
    /// Psych's "Health Bar Style": Vanilla, Dave Engine, or Doki Doki+.
    pub healthBarStyle: String,
    pub healthBarAlpha: f32,
    /// Psych's "Health Tweening": the health bar catches up smoothly.
    pub smoothHealth: bool,
    pub timeBarType: String,
    pub noteOffset: f32,
    pub ratingOffset: f32,
    pub scoreZoom: bool,
    pub showFP: bool,
    pub antialiasing: bool,
    pub comboStacking: bool,
    pub comboOffset: [i32; 4],
    pub sickWindow: f32,
    pub goodWindow: f32,
    pub badWindow: f32,
    pub showRating: bool,
    pub showCombo: bool,
    pub showComboNum: bool,
    pub songspeed: f32,
    /// Toggles Psych's Guitar Hero Sustains mode; disabled in the default profile.
    pub guitarHeroSustains: bool,
    pub shaders: bool,
    pub camZooms: bool,
    pub arrowRGB: [[[f32; 3]; 3]; 4],
    pub arrowRGBPixel: [[[f32; 3]; 3]; 4],
}

impl Default for ClientPrefsData {
    fn default() -> Self {
        Self {
            keyboardBinds: crate::states::controls::default_keyboard_binds(),
            gamepadBinds: crate::states::controls::default_gamepad_binds(),
            masterVolume: 1.0,
            currentSkin: None,
            currentSkinAsPlayer: false,
            favSkins: Vec::new(),
            onlineNickname: "Player".to_string(),
            // A clean install uses Cloudflare Quick Tunnels, which do not
            // require the user to own or share named-tunnel credentials.
            // The packaged cloudflared.exe is discovered beside the game.
            cloudflaredPath: String::new(),
            onlineTunnelMode: "random".to_string(),
            onlineCustomUrl: String::new(),
            onlineTunnelName: String::new(),
            onlineCloudflaredConfig: String::new(),
            onlinePort: 2567,
            middleScroll: false,
            opponentStrums: true,
            showFPS: true,
            showMemory: true,
            unlimitedFPS: false,
            #[cfg(feature = "mobile-controls")]
            mobileControlsMode: 0,
            #[cfg(feature = "mobile-controls")]
            mobileControlsPreview: true,
            #[cfg(feature = "mobile-controls")]
            spaceExtend: true,
            #[cfg(feature = "mobile-controls")]
            shiftExtend: true,
            #[cfg(feature = "mobile-controls")]
            hitboxLocation: "Bottom".to_string(),
            #[cfg(feature = "mobile-controls")]
            hitboxalpha: 0.2,
            #[cfg(feature = "mobile-controls")]
            VirtualPadAlpha: 0.75,
            #[cfg(feature = "mobile-controls")]
            mobileCustomButtons: [
                [0.0, 477.0],
                [105.0, 585.0],
                [105.0, 372.0],
                [207.0, 477.0],
                [508.0, 296.5],
                [640.0, 296.5],
            ],
            flashing: true,
            autoPause: true,
            lowQuality: false,
            cacheOnGPU: false,
            dynamicSpawnTime: true,
            noteSpawnTime: 1.0,
            resolution: "1280x720".to_string(),
            framerate: 60,
            noteSkin: "Default".to_string(),
            splashSkin: "Psych".to_string(),
            splashAlpha: 0.6,
            splashLimit: 15,
            sustainSplashLimit: 15,
            noteSplashes: true,
            oppNoteSplashes: true,
            noteColorStyle: "Normal".to_string(),
            rainbowTime: 5.0,
            disableNoteRGB: false,
            showNPS: true,
            showNotes: true,
            oppNoteAlpha: 0.35,
            showRenderedNotes: false,
            charsAndBG: true,
            opponentLightStrum: true,
            botLightStrum: true,
            playerLightStrum: true,
            showMS: false,
            noSpawnFunc: false,
            noHitFuncs: false,
            lessBotLag: false,
            maxNotes: 0,
            ffmpegMode: false,
            targetFPS: 60,
            lossless: false,
            quality: 50,
            botplayWatermark: true,
            botTxtFade: true,
            missRating: false,
            simplePopups: false,
            ratingType: "Default".to_string(),
            // Preserve Rust Engine's previous Psych-style rating names.
            rateNameStuff: "Psych Quotes".to_string(),
            daMenuMusic: "Default".to_string(),
            fpsRate: 1,
            showMaxRam: true,
            debugInfo: false,
            ghostTapping: true,
            noReset: false,
            hitsoundVolume: 0.0,
            hitsoundType: "osu!mania".to_string(),
            pauseMusic: "Tea Time".to_string(),
            checkForUpdates: true,
            safeFrames: 10.0,
            discordRPC: true,
            loadingScreen: true,
            language: "en-US".to_string(),
            scrolltype: "multiplicative".to_string(),
            scrollspeed: 1.0,
            healthgain: 1.0,
            healthloss: 1.0,
            instakill: false,
            practice: false,
            botplay: false,
            opponentplay: false,
            opponentDrain: false,
            drainLevel: 1.0,
            downScroll: false,
            hideHud: false,
            bfIconStyle: "Default".to_string(),
            healthBarStyle: "Vanilla".to_string(),
            healthBarAlpha: 1.0,
            smoothHealth: true,
            timeBarType: "Time Left".to_string(),
            noteOffset: 0.0,
            ratingOffset: 0.0,
            scoreZoom: true,
            showFP: false,
            antialiasing: true,
            comboStacking: true,
            comboOffset: [0, 0, 0, 0],
            sickWindow: 45.0,
            goodWindow: 90.0,
            badWindow: 135.0,
            showRating: true,
            showCombo: false,
            showComboNum: true,
            songspeed: 1.0,
            // Psych default: sustain ticks are judged individually (GH mode off).
            guitarHeroSustains: false,
            shaders: true,
            camZooms: true,
            arrowRGB: [
                [
                    [194.0 / 255.0, 75.0 / 255.0, 153.0 / 255.0],
                    [1.0, 1.0, 1.0],
                    [60.0 / 255.0, 31.0 / 255.0, 86.0 / 255.0],
                ],
                [
                    [0.0, 1.0, 1.0],
                    [1.0, 1.0, 1.0],
                    [21.0 / 255.0, 66.0 / 255.0, 183.0 / 255.0],
                ],
                [
                    [18.0 / 255.0, 250.0 / 255.0, 5.0 / 255.0],
                    [1.0, 1.0, 1.0],
                    [10.0 / 255.0, 68.0 / 255.0, 71.0 / 255.0],
                ],
                [
                    [249.0 / 255.0, 57.0 / 255.0, 63.0 / 255.0],
                    [1.0, 1.0, 1.0],
                    [101.0 / 255.0, 16.0 / 255.0, 56.0 / 255.0],
                ],
            ],
            arrowRGBPixel: [
                [
                    [226.0 / 255.0, 118.0 / 255.0, 1.0],
                    [1.0, 249.0 / 255.0, 1.0],
                    [96.0 / 255.0, 0.0, 141.0 / 255.0],
                ],
                [
                    [61.0 / 255.0, 202.0 / 255.0, 1.0],
                    [244.0 / 255.0, 1.0, 1.0],
                    [0.0, 48.0 / 255.0, 96.0 / 255.0],
                ],
                [
                    [113.0 / 255.0, 227.0 / 255.0, 0.0],
                    [246.0 / 255.0, 1.0, 230.0 / 255.0],
                    [0.0, 49.0 / 255.0, 0.0],
                ],
                [
                    [1.0, 136.0 / 255.0, 78.0 / 255.0],
                    [1.0, 250.0 / 255.0, 245.0 / 255.0],
                    [108.0 / 255.0, 0.0, 0.0],
                ],
            ],
        }
    }
}

/// Parses JS Engine's `WIDTHxHEIGHT` resolution strings.
pub fn parse_resolution(value: &str) -> Option<(i32, i32)> {
    let (width, height) = value.trim().split_once(['x', 'X'])?;
    let width = width.trim().parse::<i32>().ok()?;
    let height = height.trim().parse::<i32>().ok()?;
    (width > 0 && height > 0).then_some((width, height))
}

impl ClientPrefsData {
    const SAVE_PATH: &'static str = "save/client_prefs.json";

    pub fn window_size(&self) -> Option<(i32, i32)> {
        parse_resolution(&self.resolution)
    }

    pub fn load() -> Self {
        fs::read_to_string(Self::SAVE_PATH)
            .ok()
            .and_then(|content| serde_json::from_str::<Self>(&content).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Path::new(Self::SAVE_PATH);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("No se pudo crear la carpeta de preferencias: {error}"))?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|error| format!("No se pudieron serializar las preferencias: {error}"))?;
        fs::write(path, json)
            .map_err(|error| format!("No se pudieron guardar las preferencias: {error}"))
    }
}

#[derive(Clone, Debug, Default)]
pub struct ClientPrefs {
    pub data: ClientPrefsData,
}

#[cfg(test)]
mod tests {
    use super::ClientPrefsData;

    #[test]
    fn guitar_hero_sustains_are_disabled_by_default() {
        assert!(!ClientPrefsData::default().guitarHeroSustains);
    }

    #[test]
    fn js_engine_graphics_and_note_style_defaults_are_preserved() {
        let defaults = ClientPrefsData::default();
        assert!(defaults.dynamicSpawnTime);
        assert_eq!(defaults.noteSpawnTime, 1.0);
        assert_eq!(defaults.resolution, "1280x720");
        assert_eq!(defaults.noteColorStyle, "Normal");
        assert_eq!(defaults.rainbowTime, 5.0);
        assert_eq!(defaults.hitsoundType, "osu!mania");
    }

    #[test]
    fn resolution_strings_require_two_positive_numbers() {
        use super::parse_resolution;

        assert_eq!(parse_resolution("1280x720"), Some((1280, 720)));
        assert_eq!(parse_resolution(" 3840X2160 "), Some((3840, 2160)));
        assert_eq!(parse_resolution("1280"), None);
        assert_eq!(parse_resolution("0x720"), None);
        assert_eq!(parse_resolution("widex720"), None);
    }

    #[test]
    fn legacy_preferences_get_default_control_binds_and_audio_volume() {
        let restored: ClientPrefsData =
            serde_json::from_str(r#"{"downScroll":true}"#).expect("legacy preferences should load");
        assert!(restored.downScroll);
        assert_eq!(restored.keyboardBinds["note_left"], ["A", "LEFT"]);
        assert_eq!(restored.gamepadBinds["accept"], ["A", "START"]);
        assert_eq!(restored.masterVolume, 1.0);
        assert_eq!(restored.splashLimit, 15);
        assert_eq!(restored.sustainSplashLimit, 15);
    }

    #[test]
    fn psych_options_defaults_are_preserved() {
        let prefs = ClientPrefsData::default();
        assert!(!prefs.downScroll);
        assert!(!prefs.middleScroll);
        assert!(prefs.opponentStrums);
        assert!(prefs.ghostTapping);
        assert!(prefs.autoPause);
        assert!(prefs.showFPS);
        assert!(prefs.showMemory);
        assert!(!prefs.unlimitedFPS);
        assert!(!prefs.noReset);
        assert_eq!(prefs.noteSkin, "Default");
        assert_eq!(prefs.splashSkin, "Psych");
        assert_eq!(prefs.splashAlpha, 0.6);
        assert_eq!(prefs.splashLimit, 15);
        assert_eq!(prefs.sustainSplashLimit, 15);
        assert!(prefs.noteSplashes);
        assert!(prefs.oppNoteSplashes);
        assert!(prefs.showNPS);
        assert!(prefs.showNotes);
        assert_eq!(prefs.oppNoteAlpha, 0.35);
        assert!(!prefs.showRenderedNotes);
        assert!(prefs.charsAndBG);
        assert!(prefs.opponentLightStrum);
        assert!(prefs.botLightStrum);
        assert!(prefs.playerLightStrum);
        assert!(!prefs.showMS);
        assert!(!prefs.noSpawnFunc);
        assert!(!prefs.noHitFuncs);
        assert!(!prefs.lessBotLag);
        assert_eq!(prefs.maxNotes, 0);
        assert!(!prefs.ffmpegMode);
        assert_eq!(prefs.targetFPS, 60);
        assert!(!prefs.lossless);
        assert_eq!(prefs.quality, 50);
        assert!(prefs.botplayWatermark);
        assert!(prefs.botTxtFade);
        assert_eq!(prefs.fpsRate, 1);
        assert!(prefs.showMaxRam);
        assert!(!prefs.debugInfo);
        assert!(prefs.smoothHealth);
        assert_eq!(prefs.bfIconStyle, "Default");
        assert_eq!(prefs.healthBarStyle, "Vanilla");
        assert!(!prefs.opponentDrain);
        assert_eq!(prefs.drainLevel, 1.0);
        assert_eq!(prefs.framerate, 60);
        assert_eq!(prefs.pauseMusic, "Tea Time");
    }

    #[test]
    fn client_preferences_serialize_and_restore_all_option_sections() {
        let mut prefs = ClientPrefsData::default();
        prefs.downScroll = true;
        prefs.middleScroll = true;
        prefs.framerate = 144;
        prefs.unlimitedFPS = true;
        prefs.splashSkin = "Diamond".to_string();
        prefs.splashLimit = 7;
        prefs.sustainSplashLimit = 9;
        prefs.noteSplashes = false;
        prefs.oppNoteSplashes = false;
        prefs.showNPS = false;
        prefs.showNotes = false;
        prefs.oppNoteAlpha = 0.65;
        prefs.showRenderedNotes = true;
        prefs.charsAndBG = false;
        prefs.opponentLightStrum = false;
        prefs.botLightStrum = false;
        prefs.playerLightStrum = false;
        prefs.showMS = true;
        prefs.noSpawnFunc = true;
        prefs.noHitFuncs = true;
        prefs.lessBotLag = true;
        prefs.maxNotes = 500;
        prefs.ffmpegMode = true;
        prefs.targetFPS = 120;
        prefs.lossless = true;
        prefs.quality = 75;
        prefs.botplayWatermark = false;
        prefs.botTxtFade = false;
        prefs.fpsRate = 30;
        prefs.showMaxRam = false;
        prefs.debugInfo = true;
        prefs.smoothHealth = false;
        prefs.bfIconStyle = "Doki Doki+".to_string();
        prefs.healthBarStyle = "Doki Doki+".to_string();
        prefs.opponentDrain = true;
        prefs.drainLevel = 2.5;
        prefs.ratingOffset = -12.0;
        prefs.scrolltype = "constant".to_string();
        prefs.scrollspeed = 2.5;
        prefs.comboOffset = [4, -2, 8, -6];
        prefs.keyboardBinds.get_mut("note_left").unwrap()[0] = "J".into();
        prefs.gamepadBinds.get_mut("accept").unwrap()[0] = "X".into();
        prefs.masterVolume = 0.35;

        let json = serde_json::to_string(&prefs).expect("preferences should serialize");
        let restored: ClientPrefsData =
            serde_json::from_str(&json).expect("preferences should deserialize");

        assert!(restored.downScroll);
        assert!(restored.middleScroll);
        assert_eq!(restored.framerate, 144);
        assert!(restored.unlimitedFPS);
        assert_eq!(restored.splashSkin, "Diamond");
        assert_eq!(restored.splashLimit, 7);
        assert_eq!(restored.sustainSplashLimit, 9);
        assert!(!restored.noteSplashes);
        assert!(!restored.oppNoteSplashes);
        assert!(!restored.showNPS);
        assert!(!restored.showNotes);
        assert_eq!(restored.oppNoteAlpha, 0.65);
        assert!(restored.showRenderedNotes);
        assert!(!restored.charsAndBG);
        assert!(!restored.opponentLightStrum);
        assert!(!restored.botLightStrum);
        assert!(!restored.playerLightStrum);
        assert!(restored.showMS);
        assert!(restored.noSpawnFunc);
        assert!(restored.noHitFuncs);
        assert!(restored.lessBotLag);
        assert_eq!(restored.maxNotes, 500);
        assert!(restored.ffmpegMode);
        assert_eq!(restored.targetFPS, 120);
        assert!(restored.lossless);
        assert_eq!(restored.quality, 75);
        assert!(!restored.botplayWatermark);
        assert!(!restored.botTxtFade);
        assert_eq!(restored.fpsRate, 30);
        assert!(!restored.showMaxRam);
        assert!(restored.debugInfo);
        assert!(!restored.smoothHealth);
        assert_eq!(restored.bfIconStyle, "Doki Doki+");
        assert_eq!(restored.healthBarStyle, "Doki Doki+");
        assert!(restored.opponentDrain);
        assert_eq!(restored.drainLevel, 2.5);
        assert_eq!(restored.ratingOffset, -12.0);
        assert_eq!(restored.scrolltype, "constant");
        assert_eq!(restored.scrollspeed, 2.5);
        assert_eq!(restored.comboOffset, [4, -2, 8, -6]);
        assert_eq!(restored.keyboardBinds["note_left"][0], "J");
        assert_eq!(restored.gamepadBinds["accept"][0], "X");
        assert_eq!(restored.masterVolume, 0.35);
    }

    #[test]
    fn equipped_skin_preferences_round_trip_and_legacy_defaults_are_empty() {
        let mut prefs = ClientPrefsData::default();
        assert!(prefs.currentSkin.is_none());
        prefs.currentSkin = Some([
            "pico".to_string(),
            "-opponent".to_string(),
            "-player".to_string(),
            "FallenOS".to_string(),
        ]);
        let json = serde_json::to_string(&prefs).expect("skin preference should serialize");
        let restored: ClientPrefsData =
            serde_json::from_str(&json).expect("skin preference should deserialize");
        assert_eq!(restored.currentSkin, prefs.currentSkin);
        prefs.currentSkinAsPlayer = true;
        let with_side_conversion = serde_json::to_string(&prefs).unwrap();
        let converted: ClientPrefsData = serde_json::from_str(&with_side_conversion).unwrap();
        assert!(converted.currentSkinAsPlayer);

        let legacy: ClientPrefsData =
            serde_json::from_str(r#"{"downScroll":true}"#).expect("legacy settings should load");
        assert!(legacy.currentSkin.is_none());
        assert!(legacy.favSkins.is_empty());
        prefs.favSkins = vec!["bf:".to_string(), "pico:FallenOS".to_string()];
        let favourite_json = serde_json::to_string(&prefs).unwrap();
        let favourite_round_trip: ClientPrefsData = serde_json::from_str(&favourite_json).unwrap();
        assert_eq!(favourite_round_trip.favSkins, prefs.favSkins);
    }

    #[test]
    fn default_rgb_palettes_match_psych_engine() {
        let prefs = ClientPrefsData::default();

        assert_eq!(
            prefs.arrowRGB[0],
            [
                [194.0 / 255.0, 75.0 / 255.0, 153.0 / 255.0],
                [1.0, 1.0, 1.0],
                [60.0 / 255.0, 31.0 / 255.0, 86.0 / 255.0],
            ]
        );
        assert_eq!(
            prefs.arrowRGB[1],
            [
                [0.0, 1.0, 1.0],
                [1.0, 1.0, 1.0],
                [21.0 / 255.0, 66.0 / 255.0, 183.0 / 255.0],
            ]
        );
        assert_eq!(
            prefs.arrowRGB[2],
            [
                [18.0 / 255.0, 250.0 / 255.0, 5.0 / 255.0],
                [1.0, 1.0, 1.0],
                [10.0 / 255.0, 68.0 / 255.0, 71.0 / 255.0],
            ]
        );
        assert_eq!(
            prefs.arrowRGB[3],
            [
                [249.0 / 255.0, 57.0 / 255.0, 63.0 / 255.0],
                [1.0, 1.0, 1.0],
                [101.0 / 255.0, 16.0 / 255.0, 56.0 / 255.0],
            ]
        );

        assert_eq!(
            prefs.arrowRGBPixel[0][0],
            [226.0 / 255.0, 118.0 / 255.0, 1.0]
        );
        assert_eq!(
            prefs.arrowRGBPixel[1][0],
            [61.0 / 255.0, 202.0 / 255.0, 1.0]
        );
        assert_eq!(
            prefs.arrowRGBPixel[2][0],
            [113.0 / 255.0, 227.0 / 255.0, 0.0]
        );
        assert_eq!(
            prefs.arrowRGBPixel[3][0],
            [1.0, 136.0 / 255.0, 78.0 / 255.0]
        );
    }
}
