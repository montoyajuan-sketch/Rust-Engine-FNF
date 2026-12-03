use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{OnceLock, RwLock};

static MOD_MANAGER: OnceLock<RwLock<ModManager>> = OnceLock::new();
static MOD_IGNORE_FOLDERS: &[&str] = &[
    "characters",
    "custom_events",
    "custom_notetypes",
    "data",
    "songs",
    "music",
    "sounds",
    "shaders",
    "videos",
    "images",
    "stages",
    "weeks",
    "fonts",
    "scripts",
    "achievements",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageInfo {
    pub name: String,
    pub owner_folder: Option<String>,
}

/// The fields read by Psych Engine's Mods.getPack(). Unknown Psych/custom
/// manifest fields are intentionally preserved by serde's permissive parser.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PackManifest {
    pub name: Option<String>,
    pub description: Option<String>,
    #[serde(default)]
    pub runs_globally: bool,
    pub color: Option<[u8; 3]>,
    pub restart: Option<bool>,
    pub folder_name: Option<String>,
    pub version: Option<String>,
    pub icon_framerate: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModInfo {
    pub folder: String,
    pub enabled: bool,
    pub manifest: Option<PackManifest>,
}

#[derive(Clone, Debug)]
pub struct ModManager {
    executable_dir: PathBuf,
    mods_dir: PathBuf,
    mods: Vec<ModInfo>,
    active_mod: Option<String>,
    global_mods: Vec<String>,
}

impl ModManager {
    /// Mirrors Psych's Mods.updateModList(): existing order and enable flags
    /// are retained, newly discovered folders are enabled and appended.
    pub fn load_from(executable_dir: impl AsRef<Path>) -> Self {
        let executable_dir = executable_dir.as_ref().to_path_buf();
        let mods_dir = executable_dir.join("mods");
        let _ = fs::create_dir_all(&mods_dir);

        let list_path = executable_dir.join("modsList.txt");
        let mut mods = Vec::<(String, bool)>::new();
        let mut added = HashSet::<String>::new();

        if let Ok(raw) = fs::read_to_string(&list_path) {
            for line in raw.lines() {
                let line = line.trim().trim_start_matches('\u{feff}');
                if line.is_empty() {
                    continue;
                }
                let mut columns = line.split('|');
                let folder = columns.next().unwrap_or_default().trim();
                let enabled = columns.next().unwrap_or("0").trim() == "1";
                if !valid_mod_folder(folder)
                    || is_ignored_folder(folder)
                    || !mods_dir.join(folder).is_dir()
                    || !added.insert(folder.to_ascii_lowercase())
                {
                    continue;
                }
                mods.push((folder.to_string(), enabled));
            }
        }

        if let Ok(entries) = fs::read_dir(&mods_dir) {
            let mut discovered = entries
                .filter_map(Result::ok)
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                .filter_map(|entry| {
                    let folder = entry.file_name().to_string_lossy().into_owned();
                    (valid_mod_folder(&folder)
                        && !is_ignored_folder(&folder)
                        && added.insert(folder.to_ascii_lowercase()))
                    .then_some(folder)
                })
                .collect::<Vec<_>>();
            discovered.sort_by_key(|folder| folder.to_ascii_lowercase());
            mods.extend(discovered.into_iter().map(|folder| (folder, true)));
        }

        // Keep Psych's plain-text list format so existing mod installations
        // and tools can edit this file without a conversion.
        let serialized = mods
            .iter()
            .map(|(folder, enabled)| format!("{folder}|{}", if *enabled { "1" } else { "0" }))
            .collect::<Vec<_>>()
            .join("\n");
        let _ = fs::write(list_path, serialized);

        let mods = mods
            .into_iter()
            .map(|(folder, enabled)| {
                let manifest = fs::read_to_string(mods_dir.join(&folder).join("pack.json"))
                    .ok()
                    .and_then(|raw| serde_json::from_str::<PackManifest>(&raw).ok());
                ModInfo {
                    folder,
                    enabled,
                    manifest,
                }
            })
            .collect::<Vec<_>>();

        // Psych's loadTopMod() selects the first enabled pack.
        let active_mod = mods
            .iter()
            .find(|info| info.enabled)
            .map(|info| info.folder.clone());

        // Only enabled packs declaring runsGlobally participate globally.
        let global_mods = mods
            .iter()
            .filter(|info| info.enabled)
            .filter(|info| {
                info.manifest
                    .as_ref()
                    .is_some_and(|pack| pack.runs_globally)
            })
            .map(|info| info.folder.clone())
            .collect();

        Self {
            executable_dir,
            mods_dir,
            mods,
            active_mod,
            global_mods,
        }
    }

    pub fn mods(&self) -> &[ModInfo] {
        &self.mods
    }

    /// Directory containing a modpack's Psych-compatible files.
    pub fn mod_folder_path(&self, folder: &str) -> Option<PathBuf> {
        if !valid_mod_folder(folder) || is_ignored_folder(folder) {
            return None;
        }
        let path = self.mods_dir.join(folder);
        path.is_dir().then_some(path)
    }

    /// Psych pack icon lookup order: pack.png, then pack-pixel.png.
    pub fn mod_icon_path(&self, folder: &str) -> Option<PathBuf> {
        let directory = self.mod_folder_path(folder)?;
        ["pack.png", "pack-pixel.png"]
            .into_iter()
            .map(|name| directory.join(name))
            .find(|path| path.is_file())
    }

    /// Path to the optional Psych mod settings descriptor.
    pub fn mod_settings_path(&self, folder: &str) -> Option<PathBuf> {
        let path = self.mod_folder_path(folder)?.join("data/settings.json");
        path.is_file().then_some(path)
    }

    fn save_mod_list(&self) -> std::io::Result<()> {
        let serialized = self
            .mods
            .iter()
            .map(|info| format!("{}|{}", info.folder, if info.enabled { "1" } else { "0" }))
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(self.executable_dir.join("modsList.txt"), serialized)
    }

    /// Enabled mod folders in the exact priority configured by modsList.txt.
    pub fn enabled_mod_folders(&self) -> Vec<String> {
        self.mods
            .iter()
            .filter(|info| info.enabled)
            .map(|info| info.folder.clone())
            .collect()
    }

    pub fn active_mod(&self) -> Option<&str> {
        self.active_mod.as_deref()
    }

    /// Human-readable modpack title; the folder remains the stable owner ID.
    pub fn mod_display_name(&self, folder: &str) -> String {
        if folder.is_empty() {
            return "Base Game".to_string();
        }
        self.mods
            .iter()
            .find(|info| info.folder.eq_ignore_ascii_case(folder))
            .and_then(|info| info.manifest.as_ref())
            .and_then(|manifest| manifest.name.as_deref())
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(folder)
            .to_string()
    }

    /// Resolve Psych-style videos/<name>.mp4 from the active pack first,
    /// then other enabled packs and shared/base video directories.
    pub fn resolve_video_path(&self, name: &str) -> Option<PathBuf> {
        if name.trim().is_empty()
            || name.len() > 180
            || name.contains(['/', '\\', ':'])
            || name.starts_with('.')
            || !name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || "._- ()".contains(ch))
        {
            return None;
        }
        let mut file_name = name.to_string();
        let extension = Path::new(name).extension().and_then(|value| value.to_str());
        if extension.is_none() {
            file_name.push_str(".mp4");
        } else if !extension.is_some_and(|extension| {
            ["mp4", "webm", "ogv", "mov", "avi", "mkv"]
                .iter()
                .any(|allowed| extension.eq_ignore_ascii_case(allowed))
        }) {
            return None;
        }

        let mut folders = Vec::<String>::new();
        if let Some(active) = self.active_mod.as_ref() {
            folders.push(active.clone());
        }
        for info in self.mods.iter().filter(|info| info.enabled) {
            if !folders
                .iter()
                .any(|folder| folder.eq_ignore_ascii_case(&info.folder))
            {
                folders.push(info.folder.clone());
            }
        }
        for folder in folders {
            let candidate = self.mods_dir.join(folder).join("videos").join(&file_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        for candidate in [
            self.mods_dir.join("videos").join(&file_name),
            self.executable_dir.join("videos").join(&file_name),
            self.executable_dir
                .join("assets")
                .join("videos")
                .join(&file_name),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }

    pub fn global_mods(&self) -> &[String] {
        &self.global_mods
    }

    /// Script search order: active pack first, then enabled global packs,
    /// followed by the shared mods/scripts directory.
    /// Resolves Psych's stage-local Lua script from stages/<stage>.lua.
    /// The same mod priority as stage JSON/assets is respected, but disabled
    /// packs and unsafe stage names are never considered.
    pub fn resolve_stage_script_path(&self, stage_name: &str) -> Option<PathBuf> {
        self.resolve_stage_script_path_from_mod(stage_name, None)
    }

    /// Resolve a stage script without borrowing a same-named script from a
    /// different pack. An explicit empty owner means the base game.
    pub fn resolve_stage_script_path_from_mod(
        &self,
        stage_name: &str,
        mod_folder: Option<&str>,
    ) -> Option<PathBuf> {
        if stage_name.is_empty()
            || !stage_name.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '-' | '_')
            })
        {
            return None;
        }
        let logical = Path::new("assets/stages").join(format!("{stage_name}.lua"));
        let resolved = self.resolve_asset_path_from_mod(logical, mod_folder);
        resolved.is_file().then_some(resolved)
    }

    pub fn available_stages(&self) -> Vec<StageInfo> {
        let mut names = HashMap::<String, String>::new();
        for directory in self.asset_search_directories("assets/stages") {
            let Ok(entries) = fs::read_dir(directory) else {
                continue;
            };
            for entry in entries.filter_map(Result::ok) {
                let path = entry.path();
                if !path.is_file()
                    || !path
                        .extension()
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
                {
                    continue;
                }
                let Some(name) = path.file_stem().and_then(|value| value.to_str()) else {
                    continue;
                };
                if name.is_empty()
                    || !name.chars().all(|character| {
                        character.is_ascii_alphanumeric() || matches!(character, '-' | '_')
                    })
                    || names.contains_key(&name.to_ascii_lowercase())
                {
                    continue;
                }
                names.insert(name.to_ascii_lowercase(), name.to_string());
            }
        }
        let mut result = names
            .into_values()
            .filter_map(|name| {
                let resolved = self
                    .resolve_asset_path(Path::new("assets/stages").join(format!("{name}.json")));
                resolved.is_file().then(|| StageInfo {
                    name,
                    owner_folder: self.mod_folder_for_path(&resolved),
                })
            })
            .collect::<Vec<_>>();
        result.sort_by_key(|stage| stage.name.to_ascii_lowercase());
        result
    }
    pub fn script_search_directories(&self) -> Vec<PathBuf> {
        self.script_search_directories_for_mod(None)
    }

    /// Song-local packs (runsGlobally=false) only contribute scripts when the
    /// current chart belongs to that exact pack. Global packs still run for
    /// every chart, including songs from the base game or another mod.
    pub fn script_search_directories_for_mod(&self, song_mod: Option<&str>) -> Vec<PathBuf> {
        let mut directories = Vec::new();
        let mut visited = HashSet::new();

        let mut append = |folder: &str| {
            let key = folder.to_ascii_lowercase();
            if !visited.insert(key) {
                return;
            }
            let directory = self.mods_dir.join(folder).join("scripts");
            if directory.is_dir() {
                directories.push(directory);
            }
        };

        if let Some(song_mod) = song_mod.filter(|folder| !folder.trim().is_empty()) {
            if let Some(owner) = self
                .mods
                .iter()
                .find(|info| info.enabled && info.folder.eq_ignore_ascii_case(song_mod))
            {
                // A global pack is already appended below. This branch is
                // exclusively for an enabled, song-scoped pack.
                if !owner
                    .manifest
                    .as_ref()
                    .is_some_and(|manifest| manifest.runs_globally)
                {
                    append(&owner.folder);
                }
            }
        }

        for folder in &self.global_mods {
            append(folder);
        }

        let shared_scripts = self.mods_dir.join("scripts");
        if shared_scripts.is_dir() {
            directories.push(shared_scripts);
        }

        directories
    }

    fn script_roots_for_mod(&self, song_mod: Option<&str>) -> Vec<PathBuf> {
        let mut candidates = Vec::new();
        if let Some(song_mod) = song_mod.filter(|folder| !folder.trim().is_empty())
            && let Some(owner) = self
                .mods
                .iter()
                .find(|info| info.enabled && info.folder.eq_ignore_ascii_case(song_mod))
            && !owner
                .manifest
                .as_ref()
                .is_some_and(|manifest| manifest.runs_globally)
        {
            candidates.push(self.mods_dir.join(&owner.folder));
        }
        for info in self.mods.iter().filter(|info| info.enabled) {
            candidates.push(self.mods_dir.join(&info.folder));
        }
        candidates.push(self.mods_dir.clone());

        let mut roots = Vec::new();
        let mut visited = HashSet::new();
        for root in candidates {
            if visited.insert(root.to_string_lossy().to_ascii_lowercase()) {
                roots.push(root);
            }
        }
        roots
    }

    /// Resolves a Lua script reference like Psych's `findScript`: `.lua` is
    /// implied, the song pack has priority, then global packs and `mods/`.
    /// Only paths inside the game folders are accepted.
    pub fn resolve_lua_script_path_from_mod(
        &self,
        script_file: &str,
        song_mod: Option<&str>,
    ) -> Option<PathBuf> {
        let trimmed = script_file.trim();
        if trimmed.is_empty() || trimmed.len() > 1024 {
            return None;
        }
        let normalized = trimmed.replace('\\', "/");
        let with_extension = if normalized.to_ascii_lowercase().ends_with(".lua") {
            normalized
        } else {
            format!("{normalized}.lua")
        };
        let relative = Path::new(&with_extension);
        if relative.is_absolute() || !safe_relative_path(relative) {
            return None;
        }

        let mut candidates = Vec::new();
        for root in self.script_roots_for_mod(song_mod) {
            candidates.push(root.join(relative));
            if let Some(file_name) = relative.file_name() {
                candidates.push(root.join("scripts").join(file_name));
            }
        }
        candidates.push(self.base_asset_path(relative));
        if let Some(file_name) = relative.file_name() {
            candidates.push(self.base_asset_path(&Path::new("scripts").join(file_name)));
        }
        candidates.into_iter().find(|candidate| candidate.is_file())
    }

    /// Returns candidate paths in enabled-pack order, followed by the shared
    /// mods/ root. The first enabled mod has priority, but later enabled mods
    /// provide fallback assets when earlier packs do not contain a file.
    fn base_asset_path(&self, relative: &Path) -> PathBuf {
        let executable_assets = self.executable_dir.join("assets");
        if executable_assets.is_dir() {
            executable_assets.join(relative)
        } else {
            PathBuf::from("assets").join(relative)
        }
    }

    fn mod_asset_candidates(&self, relative: &Path) -> Vec<PathBuf> {
        let mut candidates = Vec::new();
        let mut visited = HashSet::new();

        // Stack every enabled pack in modsList.txt order. The first pack
        // wins when two mods provide the same file; if it does not provide
        // that file, lookup continues into the next enabled pack.
        for info in self.mods.iter().filter(|info| info.enabled) {
            if visited.insert(info.folder.to_ascii_lowercase()) {
                candidates.push(self.mods_dir.join(&info.folder).join(relative));
            }
        }

        candidates.push(self.mods_dir.join(relative));
        candidates
    }

    pub fn resolve_asset_path(&self, logical_path: impl AsRef<Path>) -> PathBuf {
        let logical_path = logical_path.as_ref();
        let Some(relative) = strip_assets_prefix(logical_path) else {
            return logical_path.to_path_buf();
        };
        if !safe_relative_path(relative) {
            return logical_path.to_path_buf();
        }

        self.mod_asset_candidates(relative)
            .into_iter()
            .find(|candidate| candidate.exists())
            .unwrap_or_else(|| self.base_asset_path(relative))
    }

    /// Resolve an asset preferring one selected mod before normal mod priority.
    /// Used by character skins: the same name can exist in different mods, and
    /// the equipped skin must keep loading its own JSON and atlas files.
    pub fn resolve_asset_path_from_mod(
        &self,
        logical_path: impl AsRef<Path>,
        mod_folder: Option<&str>,
    ) -> PathBuf {
        let logical_path = logical_path.as_ref();
        let Some(relative) = strip_assets_prefix(logical_path) else {
            return logical_path.to_path_buf();
        };
        if !safe_relative_path(relative) {
            return logical_path.to_path_buf();
        }

        if let Some(folder) = mod_folder {
            if folder.is_empty() {
                // An explicitly empty owner means the skin came from base assets.
                return self.base_asset_path(relative);
            }
            if valid_mod_folder(folder) {
                let candidate = self.mods_dir.join(folder).join(relative);
                // Asset resolution is also used for chart directories (for example
                // assets/data/<song>), not only individual files. Accept either.
                if candidate.exists() {
                    return candidate;
                }
            }
            // Do not cross-load a duplicate character from a different mod.
            return self.base_asset_path(relative);
        }

        // No source constraint: preserve normal Psych mod priority.
        self.resolve_asset_path(logical_path)
    }

    /// Returns the owning mod folder for an already-resolved asset/chart path.
    /// Canonicalization keeps this reliable when the executable or mods folder
    /// is launched through a different working directory.
    pub fn mod_folder_for_path(&self, path: impl AsRef<Path>) -> Option<String> {
        let path = path.as_ref();
        let resolved_path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let mods_root = fs::canonicalize(&self.mods_dir).unwrap_or_else(|_| self.mods_dir.clone());
        let relative = resolved_path.strip_prefix(mods_root).ok()?;
        let folder = relative.components().next()?.as_os_str().to_str()?;
        (!folder.trim().is_empty()).then(|| folder.to_string())
    }

    /// Identifies the exact asset owner, returning an empty folder for base
    /// assets. Unlike mod_folder_for_path(), this also distinguishes base
    /// files from unrelated temporary files outside the asset roots.
    pub fn asset_owner_for_path(&self, path: impl AsRef<Path>) -> Option<String> {
        let path = path.as_ref();
        if let Some(folder) = self.mod_folder_for_path(path) {
            return Some(folder);
        }
        let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let executable_assets = self.executable_dir.join("assets");
        let base_assets = if executable_assets.is_dir() {
            executable_assets
        } else {
            PathBuf::from("assets")
        };
        let base_assets = fs::canonicalize(&base_assets).unwrap_or(base_assets);
        resolved
            .strip_prefix(base_assets)
            .ok()
            .map(|_| String::new())
    }

    /// Psych's mergeAllTextsNamed() keeps the base list first and appends
    /// non-duplicate entries from global mods, mods/, and the active mod.
    pub fn merged_text_lines(&self, logical_path: impl AsRef<Path>) -> Vec<String> {
        let logical_path = logical_path.as_ref();
        let Some(relative) = strip_assets_prefix(logical_path) else {
            return fs::read_to_string(logical_path)
                .map(|raw| unique_nonempty_lines(&raw))
                .unwrap_or_default();
        };
        if !safe_relative_path(relative) {
            return Vec::new();
        }

        let mut paths = vec![self.base_asset_path(relative)];
        let mut visited = HashSet::new();

        // Keep all enabled pack lists available to catalog/skin discovery.
        // Base entries remain first; enabled mods append new non-duplicate lines
        // in the exact order configured by modsList.txt.
        for info in self.mods.iter().filter(|info| info.enabled) {
            if visited.insert(info.folder.to_ascii_lowercase()) {
                paths.push(self.mods_dir.join(&info.folder).join(relative));
            }
        }
        paths.push(self.mods_dir.join(relative));

        let mut seen = HashSet::<String>::new();
        let mut merged = Vec::new();
        for path in paths {
            let Ok(raw) = fs::read_to_string(path) else {
                continue;
            };
            for line in unique_nonempty_lines(&raw) {
                if seen.insert(line.clone()) {
                    merged.push(line);
                }
            }
        }
        merged
    }

    /// Discovers week JSON files from exactly one owner. An explicit empty
    /// folder selects the base game; a named folder selects only that modpack.
    pub fn discover_week_ids_from_mod(&self, mod_folder: &str) -> Vec<String> {
        let directory = if mod_folder.is_empty() {
            self.base_asset_path(Path::new("weeks"))
        } else if valid_mod_folder(mod_folder) {
            self.mods_dir.join(mod_folder).join("weeks")
        } else {
            return Vec::new();
        };
        let mut week_ids = Vec::new();
        let list_path = directory.join("weekList.txt");
        if let Ok(raw) = fs::read_to_string(list_path) {
            for week in unique_nonempty_lines(&raw) {
                if !week_ids
                    .iter()
                    .any(|existing: &String| existing.eq_ignore_ascii_case(&week))
                {
                    week_ids.push(week);
                }
            }
        }
        if let Ok(entries) = fs::read_dir(&directory) {
            let mut discovered = entries
                .filter_map(Result::ok)
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
                .filter_map(|entry| {
                    let path = entry.path();
                    path.extension()
                        .and_then(|extension| extension.to_str())
                        .filter(|extension| extension.eq_ignore_ascii_case("json"))
                        .and_then(|_| path.file_stem())
                        .map(|stem| stem.to_string_lossy().into_owned())
                })
                .collect::<Vec<_>>();
            discovered.sort_by_key(|week| week.to_ascii_lowercase());
            for week in discovered {
                if !week_ids
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(&week))
                {
                    week_ids.push(week);
                }
            }
        }
        week_ids
    }

    /// Mirrors Psych WeekData.reloadWeekFiles(): start with the base week list,
    /// append lists from enabled packs, then discover every week JSON directly
    /// inside enabled mod folders (a pack does not need its own weekList.txt).
    pub fn discover_week_ids(&self) -> Vec<String> {
        let mut list_paths = vec![
            self.base_asset_path(Path::new("weeks/weekList.txt")),
            self.mods_dir.join("weeks/weekList.txt"),
        ];
        for info in self.mods.iter().filter(|info| info.enabled) {
            list_paths.push(self.mods_dir.join(&info.folder).join("weeks/weekList.txt"));
        }

        let mut seen = HashSet::<String>::new();
        let mut week_ids = Vec::new();
        for path in list_paths {
            let Ok(raw) = fs::read_to_string(path) else {
                continue;
            };
            for week in unique_nonempty_lines(&raw) {
                if seen.insert(week.to_ascii_lowercase()) {
                    week_ids.push(week);
                }
            }
        }

        // Psych additionally scans each enabled mod's weeks/ directory for
        // JSON files, even when no weekList.txt exists (common for add-on mods).
        let mut week_directories = vec![self.mods_dir.join("weeks")];
        week_directories.extend(
            self.mods
                .iter()
                .filter(|info| info.enabled)
                .map(|info| self.mods_dir.join(&info.folder).join("weeks")),
        );

        for directory in week_directories {
            let Ok(entries) = fs::read_dir(directory) else {
                continue;
            };
            let mut discovered = entries
                .filter_map(Result::ok)
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
                .filter_map(|entry| {
                    let path = entry.path();
                    let extension = path.extension()?.to_str()?;
                    if !extension.eq_ignore_ascii_case("json") {
                        return None;
                    }
                    path.file_stem()
                        .map(|stem| stem.to_string_lossy().into_owned())
                })
                .collect::<Vec<_>>();
            discovered.sort_by_key(|week| week.to_ascii_lowercase());

            for week in discovered {
                if seen.insert(week.to_ascii_lowercase()) {
                    week_ids.push(week);
                }
            }
        }

        week_ids
    }

    /// Search the base folder, enabled global packs, shared mods/ root, and
    /// active pack. Useful for discovering additional JSON/chart files.
    pub fn asset_search_directories(&self, logical_directory: impl AsRef<Path>) -> Vec<PathBuf> {
        let logical_directory = logical_directory.as_ref();
        let Some(relative) = strip_assets_prefix(logical_directory) else {
            return vec![logical_directory.to_path_buf()];
        };
        if !safe_relative_path(relative) {
            return Vec::new();
        }

        let mut paths = vec![self.base_asset_path(relative)];
        let mut visited = HashSet::new();
        for info in self.mods.iter().filter(|info| info.enabled) {
            if visited.insert(info.folder.to_ascii_lowercase()) {
                paths.push(self.mods_dir.join(&info.folder).join(relative));
            }
        }
        paths.push(self.mods_dir.join(relative));
        paths
    }

    pub fn status_line(&self) -> String {
        let enabled = self.mods.iter().filter(|info| info.enabled).count();
        let active = self.active_mod.as_deref().unwrap_or("ninguno");
        format!(
            "{enabled} mod(s) habilitado(s), actual: {active}, globales: {}",
            self.global_mods.len()
        )
    }
}

fn valid_mod_folder(folder: &str) -> bool {
    !folder.is_empty()
        && folder != "."
        && folder != ".."
        && folder.chars().all(|character| {
            character.is_ascii_alphanumeric()
                || matches!(
                    character,
                    '-' | '_' | '.' | ' ' | '(' | ')' | '!' | '[' | ']'
                )
        })
}

fn is_ignored_folder(folder: &str) -> bool {
    MOD_IGNORE_FOLDERS
        .iter()
        .any(|ignored| folder.eq_ignore_ascii_case(ignored))
}

fn strip_assets_prefix(path: &Path) -> Option<&Path> {
    let mut components = path.components();
    match components.next()? {
        Component::Normal(value) if value == "assets" => Some(components.as_path()),
        _ => None,
    }
}

fn safe_relative_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

fn unique_nonempty_lines(raw: &str) -> Vec<String> {
    raw.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect()
}

pub fn initialize() -> ModManager {
    let executable_dir = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let manager =
        MOD_MANAGER.get_or_init(|| RwLock::new(ModManager::load_from(executable_dir.clone())));
    manager
        .read()
        .map(|guard| guard.clone())
        .unwrap_or_else(|_| ModManager::load_from(executable_dir))
}

pub fn manager() -> Option<ModManager> {
    MOD_MANAGER
        .get()
        .and_then(|manager| manager.read().ok().map(|guard| guard.clone()))
}

pub fn mod_infos() -> Vec<ModInfo> {
    manager()
        .map(|mods| mods.mods().to_vec())
        .unwrap_or_default()
}

pub fn mod_icon_path(folder: &str) -> Option<PathBuf> {
    manager()?.mod_icon_path(folder)
}

pub fn mod_settings_path(folder: &str) -> Option<PathBuf> {
    manager()?.mod_settings_path(folder)
}

pub fn mod_settings_storage_path() -> PathBuf {
    manager()
        .map(|mods| mods.executable_dir.join("save/mod_settings.json"))
        .unwrap_or_else(|| PathBuf::from("save/mod_settings.json"))
}

fn mutate_mod_list(mutator: impl FnOnce(&mut ModManager) -> bool) -> bool {
    let Some(lock) = MOD_MANAGER.get() else {
        return false;
    };
    let Ok(mut current) = lock.write() else {
        return false;
    };
    if !mutator(&mut current) || current.save_mod_list().is_err() {
        return false;
    }

    let refreshed = ModManager::load_from(current.executable_dir.clone());
    *current = refreshed;
    true
}

pub fn set_mod_enabled(folder: &str, enabled: bool) -> bool {
    mutate_mod_list(|manager| {
        let Some(info) = manager
            .mods
            .iter_mut()
            .find(|info| info.folder.eq_ignore_ascii_case(folder))
        else {
            return false;
        };
        info.enabled = enabled;
        true
    })
}

pub fn set_all_mods_enabled(enabled: bool) -> bool {
    mutate_mod_list(|manager| {
        if manager.mods.is_empty() {
            return false;
        }
        for info in &mut manager.mods {
            info.enabled = enabled;
        }
        true
    })
}

pub fn move_mod_to_position(folder: &str, position: usize) -> bool {
    mutate_mod_list(|manager| {
        let Some(index) = manager
            .mods
            .iter()
            .position(|info| info.folder.eq_ignore_ascii_case(folder))
        else {
            return false;
        };
        if manager.mods.is_empty() {
            return false;
        }
        let position = position.min(manager.mods.len() - 1);
        if index == position {
            return false;
        }
        let item = manager.mods.remove(index);
        manager.mods.insert(position, item);
        true
    })
}

pub fn enabled_mod_folders() -> Vec<String> {
    manager()
        .map(|mods| mods.enabled_mod_folders())
        .unwrap_or_default()
}

pub fn discover_week_ids_from_mod(mod_folder: &str) -> Vec<String> {
    manager()
        .map(|mods| mods.discover_week_ids_from_mod(mod_folder))
        .unwrap_or_default()
}

pub fn mod_display_name(folder: &str) -> String {
    manager()
        .map(|mods| mods.mod_display_name(folder))
        .unwrap_or_else(|| {
            if folder.is_empty() {
                "Base Game".to_string()
            } else {
                folder.to_string()
            }
        })
}

pub fn asset_owner_for_path(path: impl AsRef<Path>) -> Option<String> {
    manager()?.asset_owner_for_path(path)
}

/// Re-scan mods/ after an online mod installation so newly received packs
/// become visible without restarting the engine.
/// Directories containing scripts from the active mod and global packs.
pub fn resolve_video_path(name: &str) -> Option<PathBuf> {
    manager()?.resolve_video_path(name)
}

pub fn resolve_stage_script_path(stage_name: &str) -> Option<PathBuf> {
    manager()?.resolve_stage_script_path(stage_name)
}

pub fn resolve_stage_script_path_from_mod(
    stage_name: &str,
    mod_folder: Option<&str>,
) -> Option<PathBuf> {
    manager()?.resolve_stage_script_path_from_mod(stage_name, mod_folder)
}

pub fn available_stages() -> Vec<StageInfo> {
    manager()
        .map(|mods| mods.available_stages())
        .unwrap_or_default()
}

pub fn script_search_directories() -> Vec<PathBuf> {
    script_search_directories_for_mod(None)
}

pub fn script_search_directories_for_mod(song_mod: Option<&str>) -> Vec<PathBuf> {
    manager()
        .map(|mods| mods.script_search_directories_for_mod(song_mod))
        .unwrap_or_else(|| {
            let base = std::env::current_exe()
                .ok()
                .and_then(|path| path.parent().map(Path::to_path_buf))
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(|| PathBuf::from("."));
            let shared = base.join("mods").join("scripts");
            if shared.is_dir() {
                vec![shared]
            } else {
                Vec::new()
            }
        })
}

pub fn resolve_lua_script_path_from_mod(
    script_file: &str,
    song_mod: Option<&str>,
) -> Option<PathBuf> {
    manager()?.resolve_lua_script_path_from_mod(script_file, song_mod)
}

pub fn resolve_lua_script_path(script_file: &str) -> Option<PathBuf> {
    resolve_lua_script_path_from_mod(script_file, None)
}

pub fn reload_manager() {
    let executable_dir = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let refreshed = ModManager::load_from(executable_dir);
    if let Some(manager) = MOD_MANAGER.get() {
        if let Ok(mut current) = manager.write() {
            *current = refreshed;
        }
    } else {
        let _ = MOD_MANAGER.set(RwLock::new(refreshed));
    }
}

pub fn resolve_asset_path(path: impl AsRef<Path>) -> PathBuf {
    manager()
        .map(|mods| mods.resolve_asset_path(path.as_ref()))
        .unwrap_or_else(|| path.as_ref().to_path_buf())
}

/// Resolve a skin asset from its equipped mod first, then fall back to the
/// regular enabled-mod/base-asset search order.
pub fn resolve_asset_path_from_mod(path: impl AsRef<Path>, mod_folder: Option<&str>) -> PathBuf {
    manager()
        .map(|mods| mods.resolve_asset_path_from_mod(path.as_ref(), mod_folder))
        .unwrap_or_else(|| path.as_ref().to_path_buf())
}

pub fn merged_text_lines(path: impl AsRef<Path>) -> Vec<String> {
    let path = path.as_ref();
    if let Some(mods) = manager() {
        mods.merged_text_lines(path)
    } else {
        fs::read_to_string(path)
            .map(|raw| unique_nonempty_lines(&raw))
            .unwrap_or_default()
    }
}

pub fn asset_search_directories(path: impl AsRef<Path>) -> Vec<PathBuf> {
    let path = path.as_ref();
    if let Some(mods) = manager() {
        mods.asset_search_directories(path)
    } else {
        vec![path.to_path_buf()]
    }
}

/// Load an image through Psych-style mod path resolution.
pub async fn load_texture(path: &str) -> Result<macroquad::texture::Texture2D, macroquad::Error> {
    let resolved = resolve_asset_path(path);
    let resolved = resolved.to_string_lossy().into_owned();
    macroquad::texture::load_texture(&resolved).await
}

/// Load a texture while preserving the origin of an equipped character skin.
pub async fn load_texture_from_mod(
    path: &str,
    mod_folder: Option<&str>,
) -> Result<macroquad::texture::Texture2D, macroquad::Error> {
    let resolved = resolve_asset_path_from_mod(path, mod_folder);
    let resolved = resolved.to_string_lossy().into_owned();
    macroquad::texture::load_texture(&resolved).await
}

/// Load a font through Psych-style mod path resolution.
pub async fn load_ttf_font(path: &str) -> Result<macroquad::text::Font, macroquad::Error> {
    let resolved = resolve_asset_path(path);
    let resolved = resolved.to_string_lossy().into_owned();
    macroquad::text::load_ttf_font(&resolved).await
}

/// Load sound files from a selected mod or enabled global pack.
pub async fn load_sound(path: &str) -> Result<macroquad::audio::Sound, String> {
    let bytes = read_asset_bytes(path).map_err(|error| error.to_string())?;
    macroquad::audio::load_sound_from_bytes(&bytes)
        .await
        .map_err(|error| error.to_string())
}

/// Read text from the selected mod first, then enabled global mods, then base assets.
pub fn read_asset_text(path: impl AsRef<Path>) -> std::io::Result<String> {
    fs::read_to_string(resolve_asset_path(path))
}

/// Read binary data from the selected mod first, then enabled global mods, then base assets.
pub fn read_asset_bytes(path: impl AsRef<Path>) -> std::io::Result<Vec<u8>> {
    fs::read(resolve_asset_path(path))
}

#[cfg(test)]
mod tests {
    use super::ModManager;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEST_ID: AtomicU64 = AtomicU64::new(0);

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let id = NEXT_TEST_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("rust-engine-mods-test-{}-{id}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_pack(root: &Path, folder: &str, json: &str) {
        let directory = root.join("mods").join(folder);
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("pack.json"), json).unwrap();
    }

    #[test]
    fn equipped_skin_assets_keep_their_mod_owner_and_base_assets_stay_base() {
        let root = TestDirectory::new();
        write_pack(root.path(), "skin-mod", r#"{ "runsGlobally": false }"#);
        write_pack(root.path(), "other-mod", r#"{ "runsGlobally": false }"#);
        fs::write(
            root.path().join("modsList.txt"),
            "skin-mod|1\nother-mod|1\n",
        )
        .unwrap();

        let skin_character = root.path().join("mods/skin-mod/characters/hero.json");
        let other_character = root.path().join("mods/other-mod/characters/hero.json");
        let base_character = root.path().join("assets/characters/hero.json");
        for path in [&skin_character, &other_character, &base_character] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"{}").unwrap();
        }

        let manager = ModManager::load_from(root.path());
        assert_eq!(
            manager.resolve_asset_path_from_mod("assets/characters/hero.json", Some("skin-mod")),
            skin_character
        );
        assert_eq!(
            manager.resolve_asset_path_from_mod("assets/characters/hero.json", Some("")),
            base_character
        );
        assert_eq!(
            manager.resolve_asset_path_from_mod("assets/characters/hero.json", None),
            skin_character
        );
    }

    #[test]
    fn mod_chart_directories_resolve_inside_the_selected_modpack() {
        let root = TestDirectory::new();
        write_pack(root.path(), "chart-pack", r#"{ "runsGlobally": false }"#);
        fs::write(root.path().join("modsList.txt"), "chart-pack|1").unwrap();

        let mod_song_dir = root.path().join("mods/chart-pack/data/miku-song");
        let base_song_dir = root.path().join("assets/data/miku-song");
        fs::create_dir_all(&mod_song_dir).unwrap();
        fs::create_dir_all(&base_song_dir).unwrap();

        let manager = ModManager::load_from(root.path());
        assert_eq!(
            manager.resolve_asset_path_from_mod("assets/data/miku-song", Some("chart-pack")),
            mod_song_dir
        );
    }

    #[test]
    fn modpack_week_discovery_never_merges_same_named_base_or_foreign_weeks() {
        let root = TestDirectory::new();
        write_pack(root.path(), "mod-a", r#"{ "name": "Mod A" }"#);
        write_pack(root.path(), "mod-b", r#"{ "name": "Mod B" }"#);
        fs::write(root.path().join("modsList.txt"), "mod-a|1\nmod-b|1\n").unwrap();

        let sources = [
            (root.path().join("assets/weeks"), "base-week"),
            (root.path().join("mods/mod-a/weeks"), "same-week"),
            (root.path().join("mods/mod-a/weeks"), "mod-a-week"),
            (root.path().join("mods/mod-b/weeks"), "same-week"),
            (root.path().join("mods/mod-b/weeks"), "mod-b-week"),
        ];
        for (directory, week) in sources {
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join(format!("{week}.json")), "{}").unwrap();
        }
        fs::write(root.path().join("assets/weeks/weekList.txt"), "base-week\n").unwrap();
        fs::write(
            root.path().join("mods/mod-a/weeks/weekList.txt"),
            "same-week\nmod-a-week\n",
        )
        .unwrap();
        fs::write(
            root.path().join("mods/mod-b/weeks/weekList.txt"),
            "same-week\nmod-b-week\n",
        )
        .unwrap();

        let manager = ModManager::load_from(root.path());
        assert_eq!(manager.discover_week_ids_from_mod(""), ["base-week"]);
        assert_eq!(
            manager.discover_week_ids_from_mod("mod-a"),
            ["same-week", "mod-a-week"]
        );
        assert_eq!(
            manager.discover_week_ids_from_mod("mod-b"),
            ["same-week", "mod-b-week"]
        );
        assert_eq!(manager.mod_display_name("mod-a"), "Mod A");
    }

    #[test]
    fn asset_owner_identifies_base_mod_and_unrelated_files_without_guessing() {
        let root = TestDirectory::new();
        write_pack(root.path(), "owner-mod", r#"{ "runsGlobally": false }"#);
        fs::write(root.path().join("modsList.txt"), "owner-mod|1\n").unwrap();

        let base_file = root.path().join("assets/characters/bf.json");
        let mod_file = root.path().join("mods/owner-mod/characters/bf.json");
        let unrelated = root.path().join("downloads/bf.json");
        for path in [&base_file, &mod_file, &unrelated] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"{}").unwrap();
        }

        let manager = ModManager::load_from(root.path());
        assert_eq!(
            manager.asset_owner_for_path(&base_file),
            Some(String::new())
        );
        assert_eq!(
            manager.asset_owner_for_path(&mod_file),
            Some("owner-mod".to_string())
        );
        assert_eq!(manager.asset_owner_for_path(&unrelated), None);
    }

    #[test]
    fn song_scoped_scripts_only_run_for_their_own_mod_and_global_scripts_run_everywhere() {
        let root = TestDirectory::new();
        write_pack(root.path(), "active", r#"{"runsGlobally":false}"#);
        write_pack(root.path(), "global", r#"{"runsGlobally":true}"#);
        write_pack(root.path(), "inactive", r#"{"runsGlobally":false}"#);

        fs::write(
            root.path().join("modsList.txt"),
            "active|1\nglobal|1\ninactive|0\n",
        )
        .unwrap();

        let active_scripts = root.path().join("mods/active/scripts");
        let global_scripts = root.path().join("mods/global/scripts");
        let inactive_scripts = root.path().join("mods/inactive/scripts");
        let shared_scripts = root.path().join("mods/scripts");
        for directory in [
            &active_scripts,
            &global_scripts,
            &inactive_scripts,
            &shared_scripts,
        ] {
            fs::create_dir_all(directory).unwrap();
        }

        let manager = ModManager::load_from(root.path());
        assert_eq!(
            manager.script_search_directories_for_mod(None),
            vec![global_scripts.clone(), shared_scripts.clone()]
        );
        assert_eq!(
            manager.script_search_directories_for_mod(Some("active")),
            vec![
                active_scripts.clone(),
                global_scripts.clone(),
                shared_scripts.clone()
            ]
        );
        assert_eq!(
            manager.script_search_directories_for_mod(Some("global")),
            vec![global_scripts.clone(), shared_scripts.clone()]
        );
        assert_eq!(
            manager.script_search_directories_for_mod(Some("inactive")),
            vec![global_scripts, shared_scripts]
        );
    }

    #[test]
    fn lua_script_references_resolve_inside_pack_and_shared_folders() {
        let root = TestDirectory::new();
        write_pack(root.path(), "owner", r#"{"runsGlobally":false}"#);
        fs::write(root.path().join("modsList.txt"), "owner|1\n").unwrap();

        let pack_scripts = root.path().join("mods/owner/scripts");
        let shared_scripts = root.path().join("mods/scripts");
        fs::create_dir_all(&pack_scripts).unwrap();
        fs::create_dir_all(&shared_scripts).unwrap();
        let extra = pack_scripts.join("extra.lua");
        let shared = shared_scripts.join("shared.lua");
        fs::write(&extra, "return 1").unwrap();
        fs::write(&shared, "return 1").unwrap();

        let manager = ModManager::load_from(root.path());
        assert_eq!(
            manager.resolve_lua_script_path_from_mod("scripts/extra", Some("owner")),
            Some(extra.clone())
        );
        assert_eq!(
            manager.resolve_lua_script_path_from_mod("extra.lua", Some("owner")),
            Some(extra)
        );
        assert_eq!(
            manager.resolve_lua_script_path_from_mod("shared", None),
            Some(shared)
        );
        assert_eq!(
            manager.resolve_lua_script_path_from_mod("../extra", Some("owner")),
            None
        );
        assert_eq!(
            manager.resolve_lua_script_path_from_mod("missing", Some("owner")),
            None
        );
    }

    #[test]
    fn psych_pack_json_and_runs_globally_are_loaded() {
        let root = TestDirectory::new();
        write_pack(
            root.path(),
            "story-pack",
            r#"{"name":"Story Pack","description":"test","runsGlobally":false,"color":[10,20,30]}"#,
        );
        write_pack(
            root.path(),
            "global-pack",
            r#"{"name":"Global Pack","runsGlobally":true}"#,
        );

        let manager = ModManager::load_from(root.path());
        assert_eq!(manager.active_mod(), Some("global-pack"));
        assert_eq!(manager.mods().len(), 2);
        assert!(manager.global_mods().contains(&"global-pack".to_string()));
    }

    #[test]
    fn mods_list_preserves_order_and_disabled_state() {
        let root = TestDirectory::new();
        write_pack(root.path(), "first", r#"{"runsGlobally":false}"#);
        write_pack(root.path(), "second", r#"{"runsGlobally":true}"#);
        fs::write(root.path().join("modsList.txt"), "second|0\nfirst|1\n").unwrap();

        let manager = ModManager::load_from(root.path());
        assert_eq!(manager.active_mod(), Some("first"));
        assert!(manager.global_mods().is_empty());
        assert_eq!(
            fs::read_to_string(root.path().join("modsList.txt")).unwrap(),
            "second|0\nfirst|1"
        );
    }

    #[test]
    fn mods_menu_changes_persist_order_and_enabled_flags_in_psych_format() {
        let root = TestDirectory::new();
        write_pack(root.path(), "first", r#"{"runsGlobally":false}"#);
        write_pack(root.path(), "second", r#"{"runsGlobally":true}"#);
        fs::write(root.path().join("modsList.txt"), "second|0\nfirst|1").unwrap();

        let mut manager = ModManager::load_from(root.path());
        manager.mods.swap(0, 1);
        manager.mods[0].enabled = false;
        manager.save_mod_list().unwrap();

        let reloaded = ModManager::load_from(root.path());
        assert_eq!(
            reloaded
                .mods()
                .iter()
                .map(|info| (info.folder.as_str(), info.enabled))
                .collect::<Vec<_>>(),
            vec![("first", false), ("second", false)]
        );
        assert_eq!(
            fs::read_to_string(root.path().join("modsList.txt")).unwrap(),
            "first|0\nsecond|0"
        );
        assert!(reloaded.active_mod().is_none());
        assert!(reloaded.global_mods().is_empty());
    }

    #[test]
    fn every_enabled_mod_is_searched_in_list_order_and_exclamation_names_are_valid() {
        let root = TestDirectory::new();
        write_pack(root.path(), "first-pack", r#"{"runsGlobally":false}"#);
        write_pack(root.path(), "second-pack", r#"{"runsGlobally":false}"#);
        write_pack(root.path(), "osu!-ports", r#"{"runsGlobally":false}"#);

        fs::write(
            root.path().join("modsList.txt"),
            "first-pack|1\nsecond-pack|1",
        )
        .unwrap();

        let first_override = root.path().join("mods/first-pack/images/shared.png");
        let second_override = root.path().join("mods/second-pack/images/shared.png");
        let second_only = root.path().join("mods/second-pack/images/second-only.png");
        for path in [&first_override, &second_override, &second_only] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
        }
        fs::write(&first_override, b"first").unwrap();
        fs::write(&second_override, b"second").unwrap();
        fs::write(&second_only, b"second-only").unwrap();

        let manager = ModManager::load_from(root.path());
        assert_eq!(
            manager.resolve_asset_path("assets/images/shared.png"),
            first_override
        );
        assert_eq!(
            manager.resolve_asset_path("assets/images/second-only.png"),
            second_only
        );
        assert!(
            manager
                .mods()
                .iter()
                .any(|info| { info.folder == "osu!-ports" && info.enabled })
        );
        assert_eq!(manager.active_mod(), Some("first-pack"));
    }

    #[test]
    fn mod_assets_override_base_assets_and_shared_global_assets() {
        let root = TestDirectory::new();
        write_pack(root.path(), "active", r#"{"runsGlobally":false}"#);
        write_pack(root.path(), "global", r#"{"runsGlobally":true}"#);

        let active_asset = root.path().join("mods/active/images/icon.png");
        let global_asset = root.path().join("mods/global/images/icon.png");
        fs::create_dir_all(active_asset.parent().unwrap()).unwrap();
        fs::create_dir_all(global_asset.parent().unwrap()).unwrap();
        fs::write(&active_asset, b"active").unwrap();
        fs::write(&global_asset, b"global").unwrap();
        fs::create_dir_all(root.path().join("assets/images")).unwrap();
        fs::write(root.path().join("assets/images/icon.png"), b"base").unwrap();

        let manager = ModManager::load_from(root.path());
        assert_eq!(
            manager.resolve_asset_path("assets/images/icon.png"),
            active_asset
        );
    }

    #[test]
    fn mod_chart_directories_resolve_before_base_chart_directories() {
        let root = TestDirectory::new();
        write_pack(root.path(), "active", r#"{"runsGlobally":false}"#);
        let mod_chart_dir = root.path().join("mods/active/data/custom-song");
        fs::create_dir_all(&mod_chart_dir).unwrap();
        fs::create_dir_all(root.path().join("assets/data/custom-song")).unwrap();

        let manager = ModManager::load_from(root.path());
        assert_eq!(
            manager.resolve_asset_path("assets/data/custom-song"),
            mod_chart_dir
        );
    }

    #[test]
    fn global_mod_assets_override_base_when_active_mod_has_no_file() {
        let root = TestDirectory::new();
        write_pack(root.path(), "active", r#"{"runsGlobally":false}"#);
        write_pack(root.path(), "global", r#"{"runsGlobally":true}"#);
        let global_asset = root.path().join("mods/global/images/icon.png");
        fs::create_dir_all(global_asset.parent().unwrap()).unwrap();
        fs::write(&global_asset, b"global").unwrap();

        let manager = ModManager::load_from(root.path());
        assert_eq!(
            manager.resolve_asset_path("assets/images/icon.png"),
            global_asset
        );
    }

    #[test]
    fn merged_week_lists_append_mod_songs_without_duplicate_entries() {
        let root = TestDirectory::new();
        write_pack(root.path(), "active", r#"{"runsGlobally":false}"#);
        let base = root.path().join("assets/weeks/weekList.txt");
        let mod_path = root.path().join("mods/active/weeks/weekList.txt");
        fs::create_dir_all(base.parent().unwrap()).unwrap();
        fs::create_dir_all(mod_path.parent().unwrap()).unwrap();
        fs::write(&base, "week1\nweek2\n").unwrap();
        fs::write(&mod_path, "week2\ncustom-week\n").unwrap();

        let manager = ModManager::load_from(root.path());
        assert_eq!(
            manager.merged_text_lines("assets/weeks/weekList.txt"),
            vec!["week1", "week2", "custom-week"]
        );
    }

    #[test]
    fn discovers_addon_week_json_without_a_week_list_file() {
        let root = TestDirectory::new();
        write_pack(root.path(), "67nwords", r#"{"runsGlobally":false}"#);

        let base_list = root.path().join("assets/weeks/weekList.txt");
        let addon_week = root.path().join("mods/67nwords/weeks/niopqft5.json");
        fs::create_dir_all(base_list.parent().unwrap()).unwrap();
        fs::create_dir_all(addon_week.parent().unwrap()).unwrap();
        fs::write(&base_list, "tutorial\nweek1\n").unwrap();
        fs::write(
            &addon_week,
            r#"{"songs":[["niopqft5","rem",[127,228,103]]]}"#,
        )
        .unwrap();

        let manager = ModManager::load_from(root.path());
        assert_eq!(
            manager.discover_week_ids(),
            vec!["tutorial", "week1", "niopqft5"]
        );
    }

    #[test]
    fn mod_folder_is_detected_from_resolved_asset_paths() {
        let root = TestDirectory::new();
        write_pack(root.path(), "custom-mod", r#"{ "runsGlobally": false }"#);
        let chart = root
            .path()
            .join("mods/custom-mod/data/custom-song/custom-song.json");
        fs::create_dir_all(chart.parent().unwrap()).unwrap();
        fs::write(&chart, "{}").unwrap();

        let manager = ModManager::load_from(root.path());
        assert_eq!(
            manager.mod_folder_for_path(&chart),
            Some("custom-mod".to_string())
        );

        let base_chart = root.path().join("assets/data/base-song/base-song.json");
        fs::create_dir_all(base_chart.parent().unwrap()).unwrap();
        fs::write(&base_chart, "{}").unwrap();
        assert_eq!(manager.mod_folder_for_path(&base_chart), None);
    }

    #[test]
    fn stage_lua_scripts_resolve_from_enabled_mod_stages_before_base() {
        let root = TestDirectory::new();
        write_pack(root.path(), "active", r#"{"runsGlobally":false}"#);
        write_pack(root.path(), "disabled", r#"{"runsGlobally":false}"#);
        fs::write(root.path().join("modsList.txt"), "active|1\ndisabled|0").unwrap();

        let active_stage = root.path().join("mods/active/stages/kb-alley.lua");
        let disabled_stage = root.path().join("mods/disabled/stages/kb-alley.lua");
        fs::create_dir_all(active_stage.parent().unwrap()).unwrap();
        fs::create_dir_all(disabled_stage.parent().unwrap()).unwrap();
        fs::write(&active_stage, "function onCreate() end").unwrap();
        fs::write(&disabled_stage, "-- disabled override").unwrap();

        let manager = ModManager::load_from(root.path());
        assert_eq!(
            manager.resolve_stage_script_path("kb-alley"),
            Some(active_stage)
        );
        assert_eq!(manager.resolve_stage_script_path("../kb-alley"), None);
        assert_eq!(manager.resolve_stage_script_path("missing-stage"), None);
    }

    #[test]
    fn traversal_and_psych_special_folders_are_not_treated_as_mods() {
        assert!(!super::valid_mod_folder("../outside"));
        assert!(super::is_ignored_folder("characters"));
        assert!(super::is_ignored_folder("scripts"));
    }
}
