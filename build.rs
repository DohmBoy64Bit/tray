fn main() {
    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/tray.ico");
        res.set("ProductName", "Tray");
        res.set("FileDescription", "Tray — disc utility");
        res.set("OriginalFilename", "tray.exe");
        res.set("LegalCopyright", "Copyright (c) 2026 Tray contributors");
        res.set("Comments", "Mounting discs is easy.");
        if let Err(err) = res.compile() {
            println!("cargo:warning=could not embed the Windows icon: {err}");
        }
    }
    println!("cargo:rerun-if-changed=assets/tray.ico");
    println!("cargo:rerun-if-changed=assets/tray-256.png");
}
