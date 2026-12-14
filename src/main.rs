fn main() {
    // The CLI binary is a normal console executable. GUI launches detach the
    // allocated console; screenshot runs keep it so the saved path is printed.
    // The GUI-only `Tray.exe` binary has no console at all.
    #[cfg(all(windows, not(debug_assertions)))]
    tray::console::detach_console_for_gui();

    std::process::exit(tray::cli::run());
}
