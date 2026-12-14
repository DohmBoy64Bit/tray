//! Console management for the release build.
//!
//! Tray is a console executable so its CLI is scriptable. When it is launched
//! without a CLI command (i.e. as the GUI) from Explorer, Windows allocates a
//! console for the process; detach it immediately so no console window lingers.

#[cfg(all(windows, not(debug_assertions)))]
pub fn detach_console_for_gui() {
    let gui_launch = {
        let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
        if args.iter().any(|a| a.to_string_lossy() == "--screenshot") {
            // Screenshot mode is a CLI-facing operation; keep the console so
            // the saved path is printed.
            false
        } else if args.is_empty() {
            true
        } else {
            let first = args
                .iter()
                .find(|a| !a.to_string_lossy().starts_with('-'))
                .map(|a| a.to_string_lossy().to_ascii_lowercase());
            matches!(first.as_deref(), Some("gui"))
        }
    };
    if gui_launch {
        unsafe {
            let _ = windows::Win32::System::Console::FreeConsole();
        }
    }
}
