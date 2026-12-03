//! Folder selection and chart discovery for batch renders.
//!
//! The Game Rendering menu can turn an entire folder into a render queue. A
//! folder is scanned recursively for Psych chart JSON files (any JSON whose
//! `song.notes` array exists), which covers song folders with Easy/Normal/Hard
//! variants as well as whole modpacks.

use std::fs;
use std::path::{Path, PathBuf};

const MAX_SCAN_DEPTH: usize = 12;

/// Opens a native folder picker. Android builds keep the folder action hidden
/// because the current mobile UI has no filesystem picker.
#[cfg(not(target_os = "android"))]
pub fn pick_folder() -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title("Render Song Folder");
    if Path::new("mods").is_dir() {
        dialog = dialog.set_directory("mods");
    }
    dialog.pick_folder()
}

#[cfg(target_os = "android")]
pub fn pick_folder() -> Option<PathBuf> {
    None
}

/// Returns every chart inside `root`, sorted by path. Hidden directories and
/// previous render output are skipped so re-rendering a modpack cannot queue
/// thousands of generated files by accident.
pub fn scan_chart_folder(root: &Path) -> Result<Vec<PathBuf>, String> {
    if !root.is_dir() {
        return Err(format!("{} no es una carpeta valida.", root.display()));
    }
    let mut charts = Vec::new();
    scan_directory(root, 0, &mut charts);
    charts.sort_by_cached_key(|path| path.to_string_lossy().to_lowercase());
    charts.dedup();
    if charts.is_empty() {
        Err(format!(
            "No se encontraron charts .json en {}.",
            root.display()
        ))
    } else {
        Ok(charts)
    }
}

fn scan_directory(directory: &Path, depth: usize, charts: &mut Vec<PathBuf>) {
    if depth > MAX_SCAN_DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut entries = entries.flatten().collect::<Vec<_>>();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') || name.eq_ignore_ascii_case("gameRenders") {
                continue;
            }
            scan_directory(&path, depth + 1, charts);
        } else if file_type.is_file()
            && path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
            && is_chart_file(&path)
        {
            charts.push(path);
        }
    }
}

fn is_chart_file(path: &Path) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}');
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return false;
    };
    value
        .get("song")
        .and_then(|song| song.get("notes"))
        .is_some_and(|notes| notes.is_array())
}

/// Song title from a chart, falling back to its file stem. Used by the batch
/// countdown before the chart has been loaded into a PlayState.
pub fn chart_display_name(path: &Path) -> String {
    if let Ok(bytes) = fs::read(path) {
        let text = String::from_utf8_lossy(&bytes);
        let text = text.trim_start_matches('\u{feff}');
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(text)
            && let Some(song) = value
                .get("song")
                .and_then(|song| song.get("song"))
                .and_then(|song| song.as_str())
                .map(str::trim)
                .filter(|song| !song.is_empty())
        {
            return song.to_string();
        }
    }
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("Chart")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::{chart_display_name, scan_chart_folder};
    use std::fs;
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("rust-engine-folder-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).expect("temp folder");
        directory
    }

    fn write_chart(path: &std::path::Path, song: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("chart directory");
        }
        fs::write(
            path,
            format!("{{\"song\":{{\"song\":\"{song}\",\"notes\":[]}}}}"),
        )
        .expect("chart file");
    }

    #[test]
    fn scans_nested_chart_folders_and_ignores_other_json() {
        let root = temp_dir("scan");
        write_chart(&root.join("2hot").join("2hot.json"), "2Hot");
        write_chart(&root.join("2hot").join("2hot-hard.json"), "2Hot");
        write_chart(
            &root.join("mods").join("pack").join("lit-up.json"),
            "Lit Up",
        );
        fs::write(
            root.join("mods").join("pack").join("events.json"),
            "{\"events\":[]}",
        )
        .expect("events file");
        fs::write(root.join("notes.txt"), "not a chart").expect("text file");
        fs::create_dir_all(root.join("gameRenders").join("old")).expect("render dir");
        write_chart(
            &root.join("gameRenders").join("old").join("old.json"),
            "Old",
        );

        let charts = scan_chart_folder(&root).expect("chart list");
        assert_eq!(charts.len(), 3);
        assert!(
            charts
                .iter()
                .all(|path| !path.starts_with(root.join("gameRenders")))
        );
        assert_eq!(
            chart_display_name(&root.join("2hot").join("2hot-hard.json")),
            "2Hot"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reports_folders_without_charts() {
        let root = temp_dir("empty");
        let error = scan_chart_folder(&root).expect_err("empty folder");
        assert!(error.contains("No se encontraron charts"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn accepts_charts_with_a_utf8_bom() {
        let root = temp_dir("bom");
        let path = root.join("bom.json");
        fs::write(&path, "\u{feff}{\"song\":{\"notes\":[]}}").expect("bom chart");
        let charts = scan_chart_folder(&root).expect("chart list");
        assert_eq!(charts, vec![path]);
        let _ = fs::remove_dir_all(&root);
    }
}
