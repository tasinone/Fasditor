use std::fs;
use tauri::command;
use tauri::Manager;

mod live;

#[command]
fn read_file(path: &str) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| e.to_string())
}

#[command]
fn read_file_bytes(path: &str) -> Result<String, String> {
    use base64::{engine::general_purpose, Engine as _};
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    Ok(general_purpose::STANDARD.encode(bytes))
}

#[command]
fn write_file(path: &str, contents: &str) -> Result<(), String> {
    fs::write(path, contents).map_err(|e| e.to_string())
}

#[command]
fn create_dir(path: &str) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|e| e.to_string())
}

#[command]
fn create_file(path: &str) -> Result<(), String> {
    use std::fs::OpenOptions;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[command]
fn path_exists(path: &str) -> bool {
    fs::metadata(path).is_ok()
}

#[command]
fn rename_path(old: &str, new: &str) -> Result<(), String> {
    fs::rename(old, new).map_err(|e| e.to_string())
}

#[command]
fn delete_to_trash(path: &str) -> Result<(), String> {
    trash::delete(path).map_err(|e| e.to_string())
}

#[command]
fn reveal_in_file_manager(path: &str, select: bool) -> Result<(), String> {
    use std::process::Command;
    #[cfg(windows)]
    {
        if select {
            Command::new("explorer")
                .arg(format!("/select,{}", path))
                .spawn()
                .map_err(|e| e.to_string())?;
        } else {
            Command::new("explorer").arg(path).spawn().map_err(|e| e.to_string())?;
        }
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        if select {
            Command::new("open").arg("-R").arg(path).spawn().map_err(|e| e.to_string())?;
        } else {
            Command::new("open").arg(path).spawn().map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

#[derive(serde::Serialize)]
struct DirEntry {
    name: String,
    path: String,
    is_dir: bool,
}

#[command]
fn list_dir(path: &str) -> Result<Vec<DirEntry>, String> {
    let mut entries = fs::read_dir(path)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok())
        .map(|e| {
            let path = e.path();
            let is_dir = path.is_dir();
            let name = e.file_name().to_string_lossy().to_string();
            DirEntry {
                name,
                path: path.to_string_lossy().to_string(),
                is_dir,
            }
        })
        .collect::<Vec<_>>();

    entries.sort_by(|a, b| {
        match (a.is_dir, b.is_dir) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        }
    });

    Ok(entries)
}

#[cfg(windows)]
fn open_terminal_windows(path: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x00000010;

    // Prefer Windows Terminal running cmd, fall back to a new cmd.exe console.
    let wt = std::process::Command::new("wt")
        .arg("-d")
        .arg(path)
        .arg("cmd")
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn();
    if wt.is_ok() {
        return Ok(());
    }

    std::process::Command::new("cmd")
        .current_dir(path)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(target_os = "linux")]
fn open_terminal_linux(path: &str) -> Result<(), String> {
    let candidates: &[(&str, Option<&str>)] = &[
        ("x-terminal-emulator", None),
        ("gnome-terminal", Some("--working-directory")),
        ("konsole", Some("--workdir")),
        ("xfce4-terminal", Some("--working-directory")),
        ("alacritty", Some("--working-directory")),
    ];
    for (cmd, dir_arg) in candidates {
        let mut c = std::process::Command::new(cmd);
        match dir_arg {
            Some(flag) => {
                c.arg(flag).arg(path);
            }
            None => {
                c.current_dir(path);
            }
        }
        if c.spawn().is_ok() {
            return Ok(());
        }
    }
    Err("No supported terminal emulator found".to_string())
}

#[cfg(target_os = "macos")]
fn open_terminal_macos(path: &str) -> Result<(), String> {
    std::process::Command::new("open")
        .arg("-a")
        .arg("Terminal")
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[command]
fn open_terminal(path: String) -> Result<(), String> {
    let target = if path.is_empty() {
        std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_else(|_| ".".to_string())
    } else {
        path
    };

    #[cfg(windows)]
    {
        open_terminal_windows(&target)
    }
    #[cfg(target_os = "linux")]
    {
        open_terminal_linux(&target)
    }
    #[cfg(target_os = "macos")]
    {
        open_terminal_macos(&target)
    }
}

#[command]
fn new_window() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    std::process::Command::new(exe)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(live::LiveState::new(None))
        .invoke_handler(tauri::generate_handler![
            read_file,
            read_file_bytes,
            write_file,
            create_dir,
            create_file,
            path_exists,
            rename_path,
            delete_to_trash,
            reveal_in_file_manager,
            list_dir,
            open_terminal,
            new_window,
            live::live_server_start,
            live::live_server_stop,
            live::live_server_reload,
            live::live_server_status
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");

    app.run(|app_handle, event| match event {
        tauri::RunEvent::Exit => {
            if let Some(state) = app_handle.try_state::<live::LiveState>() {
                live::stop(state.inner());
            }
        }
        tauri::RunEvent::WindowEvent {
            event: tauri::WindowEvent::CloseRequested { .. },
            ..
        } => {
            if let Some(state) = app_handle.try_state::<live::LiveState>() {
                live::stop(state.inner());
            }
        }
        _ => {}
    });
}
