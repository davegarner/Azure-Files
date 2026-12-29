//! Showing a local file to the user.

/// How to show a file.
#[derive(Debug, Clone)]
pub enum Show {
    /// Open it (and watch it for saves); app to use, None = system default.
    Open(Option<String>),
    /// macOS Quick Look preview (read-only, not watched).
    QuickLook,
}

impl Show {
    pub fn run(&self, path: &str) -> Result<(), String> {
        match self {
            Show::Open(with) => tauri_plugin_opener::open_path(path, with.as_deref()).map_err(|e| e.to_string()),
            Show::QuickLook => quick_look(path),
        }
    }
}

/// Quick Look preview via qlmanage (the window closes with Esc or Space).
#[cfg(target_os = "macos")]
fn quick_look(path: &str) -> Result<(), String> {
    use std::process::{Command, Stdio};
    let mut child = Command::new("/usr/bin/qlmanage")
        .arg("-p")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    // Reap it when the preview closes.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// No Quick Look outside macOS: open with the default app instead.
#[cfg(not(target_os = "macos"))]
fn quick_look(path: &str) -> Result<(), String> {
    tauri_plugin_opener::open_path(path, None::<&str>).map_err(|e| e.to_string())
}
