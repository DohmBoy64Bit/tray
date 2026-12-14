fn main() {
    // The CLI binary is a normal console executable. A `tray gui` launch from
    // Explorer detaches the allocated console immediately; a terminal launch
    // keeps it. The GUI-only `Tray.exe` binary has no console at all.
    #[cfg(all(windows, not(debug_assertions)))]
    tray::console::detach_console_for_gui();

    std::process::exit(tray::cli::run());
}
