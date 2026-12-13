//! Settings file location and persistence.
//!
//! The file lives in the platform app-data folder (`%APPDATA%\Fasditor` on
//! Windows, `$XDG_CONFIG_HOME/fasditor` or `~/.config/fasditor` elsewhere).
//! Saving writes a temp file in the same folder and renames it over the old
//! one, so a crash mid-write cannot corrupt the previous settings.

use std::path::PathBuf;

use fasditor_core::Settings;

fn app_data_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join("Fasditor"))
    }
    #[cfg(not(windows))]
    {
        if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(dir).join("fasditor"));
        }
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(|home| PathBuf::from(home).join(".config/fasditor"))
    }
}

fn settings_path() -> Option<PathBuf> {
    app_data_dir().map(|dir| dir.join("settings.json"))
}

/// Folder holding user theme JSON files, next to the settings file.
pub fn themes_dir() -> Option<PathBuf> {
    app_data_dir().map(|dir| dir.join("themes"))
}

/// Load settings once at startup. A missing file (first launch) and an
/// unreadable or damaged file both yield defaults; the latter is logged.
pub fn load_settings() -> Settings {
    let Some(path) = settings_path() else {
        return Settings::default();
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => Settings::from_json(&text).unwrap_or_else(|| {
            eprintln!(
                "Fasditor: ignoring damaged settings file {}",
                path.display()
            );
            Settings::default()
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Settings::default(),
        Err(error) => {
            eprintln!("Fasditor: could not read settings ({error}); using defaults");
            Settings::default()
        }
    }
}

/// Write settings now (temp file + rename). Failures are logged, never fatal:
/// the app keeps running with the in-memory values.
pub fn save_settings(settings: &Settings) {
    let Some(path) = settings_path() else {
        eprintln!("Fasditor: no app-data folder available; settings not saved");
        return;
    };
    let Some(dir) = path.parent() else {
        return;
    };
    if let Err(error) = std::fs::create_dir_all(dir) {
        eprintln!("Fasditor: could not create settings folder ({error})");
        return;
    }
    let temp = dir.join("settings.json.tmp");
    if let Err(error) = std::fs::write(&temp, settings.to_json()) {
        eprintln!("Fasditor: could not write settings ({error})");
        return;
    }
    if let Err(error) = std::fs::rename(&temp, &path) {
        eprintln!("Fasditor: could not save settings ({error})");
    }
}
