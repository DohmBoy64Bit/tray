//! Console management for the release build.
//!
//! Tray is a console executable so its CLI is scriptable. GUI launches detach
//! the allocated console; screenshot runs keep it so the saved path can be
//! printed. The GUI-only `Tray.exe` binary has no console at all.

#[cfg(all(windows, not(debug_assertions)))]
pub fn detach_console_for_gui() {
    let gui_launch = {
        let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
        if args.iter().any(|arg| {
            let arg = arg.to_string_lossy();
            arg == "--screenshot" || arg.starts_with("--screenshot=")
        }) {
            // Screenshot mode is a CLI-facing operation; keep the console so
            // the saved path is printed.
            false
        } else if args.is_empty() {
            true
        } else {
            let first = args
                .iter()
                .find(|arg| !arg.to_string_lossy().starts_with('-'))
                .map(|arg| arg.to_string_lossy().to_ascii_lowercase());
            matches!(first.as_deref(), Some("gui"))
        }
    };
    if gui_launch {
        // SAFETY: FreeConsole has no preconditions and detaches only this process.
        unsafe {
            let _ = windows::Win32::System::Console::FreeConsole();
        }
    }
}
