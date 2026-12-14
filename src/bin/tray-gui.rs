#![windows_subsystem = "windows"]

//! GUI-only build. Double-clicking this executable opens Tray with no console
//! window; the `tray.exe` binary remains a fully scriptable console backend.

fn main() {
    if let Err(err) = tray::gui::run(None) {
        show_error(&format!("{err:#}"));
    }
}

#[cfg(windows)]
fn show_error(message: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::{HSTRING, PCWSTR};

    let text = HSTRING::from(message);
    let title = HSTRING::from("Tray");
    // SAFETY: both HSTRING values are null-terminated and live until the
    // synchronous MessageBoxW call returns.
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(not(windows))]
fn show_error(message: &str) {
    eprintln!("{message}");
}
