use anyhow::{Context, Result, bail};
use clap::{CommandFactory, Parser, Subcommand};
use serde_json::json;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

use crate::core::model::{MountRecord, is_primary_image};
use crate::core::mounts::MountStore;
use crate::core::paths::same_path;
use crate::core::{convert, detect, format, library::Library, paths};

#[cfg(windows)]
use crate::core::mount;

const RESET: &str = "\x1b[0m";
const AMBER: &str = "\x1b[38;2;245;166;35m";
const DIM: &str = "\x1b[38;2;128;134;144m";
const GREEN: &str = "\x1b[38;2;111;227;193m";
const RED: &str = "\x1b[38;2;255;104;104m";
const BOLD: &str = "\x1b[1m";

#[derive(Parser)]
#[command(
    name = "tray",
    version,
    about = "Tray — mounting discs is easy.",
    long_about = "Tray mounts CD and DVD images on Windows.\n\n\
                  Run `tray <image>` to mount a disc. For the interactive GUI, launch Tray.exe;\n\
                  use `tray gui --screenshot <png>` for a non-interactive screenshot.\n\
                  ISO, BIN/CUE, IMG, CCD, MDF/MDS and NRG are supported."
)]
struct Cli {
    /// Machine-readable JSON output.
    #[arg(long, global = true)]
    json: bool,

    /// Disable ANSI colour.
    #[arg(long, global = true)]
    no_color: bool,

    /// Disc image to mount (shorthand for `tray mount <image>`).
    #[arg(value_name = "IMAGE")]
    image: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Mount a disc image.
    Mount {
        image: PathBuf,
        /// Try to use this drive letter (E or E:).
        #[arg(short = 'l', long)]
        letter: Option<String>,
        /// Open the mounted disc in Explorer.
        #[arg(long)]
        open: bool,
    },
    /// Eject a disc, a drive, or everything.
    Eject {
        /// Drive letter or source image. Omit when only one disc is mounted.
        target: Option<String>,
        /// Eject every mounted disc.
        #[arg(long)]
        all: bool,
    },
    /// Show mounted discs.
    List,
    /// Inspect an image without mounting it.
    Info { image: PathBuf },
    /// Manage the disc library.
    Library {
        #[command(subcommand)]
        cmd: LibraryCmd,
    },
    /// Render the graphical shell to a PNG and exit.
    Gui {
        /// Destination PNG file.
        #[arg(long, value_name = "PNG")]
        screenshot: PathBuf,
    },
    /// Show or clear the converted-image cache.
    Cache {
        #[arg(long)]
        clear: bool,
    },
    /// Check the environment and optionally run a mount test.
    Doctor {
        /// Mount this image, verify the volume, then eject it.
        #[arg(long, value_name = "IMAGE")]
        mount_test: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum LibraryCmd {
    /// List discs in the library.
    List,
    /// Add images or folders to the library.
    Add { paths: Vec<PathBuf> },
    /// Recursively scan a folder for disc images.
    Scan { dir: PathBuf },
    /// Remove an image from the library.
    Remove { path: PathBuf },
}

pub fn run() -> i32 {
    let cli = Cli::parse();
    if cli.command.is_none() && cli.image.is_none() {
        let mut command = Cli::command();
        let _ = command.print_help();
        println!();
        return 2;
    }
    let interactive =
        std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none() && !cli.no_color;
    let mut ui = Ui {
        color: interactive,
        json: cli.json,
        interactive,
        progress_open: false,
    };

    let result = match cli.command {
        Some(cmd) => dispatch(cmd, &mut ui),
        None => match cli.image {
            Some(image) => cmd_mount(&image, None, false, &mut ui),
            None => unreachable!("no command and no image handled above"),
        },
    };

    if let Err(err) = result {
        ui.error(&format!("{err:#}"));
        return 1;
    }
    0
}

fn dispatch(cmd: Cmd, ui: &mut Ui) -> Result<()> {
    match cmd {
        Cmd::Mount {
            image,
            letter,
            open,
        } => {
            let letter = letter.map(|s| parse_letter(&s)).transpose()?;
            cmd_mount(&image, letter, open, ui)
        }
        Cmd::Eject { target, all } => cmd_eject(target.as_deref(), all, ui),
        Cmd::List => cmd_list(ui),
        Cmd::Info { image } => cmd_info(&image, ui),
        Cmd::Library { cmd } => cmd_library(cmd, ui),
        Cmd::Gui { screenshot } => crate::gui::run(Some(screenshot)),
        Cmd::Cache { clear } => cmd_cache(clear, ui),
        Cmd::Doctor { mount_test } => cmd_doctor(mount_test.as_deref(), ui),
    }
}

fn parse_letter(s: &str) -> Result<char> {
    let c = s
        .chars()
        .next()
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| c.to_ascii_uppercase())
        .context("drive letter must be A–Z")?;
    Ok(c)
}

fn drive_string(letter: char) -> String {
    format!("{}:", letter.to_ascii_uppercase())
}

fn cmd_mount(image: &Path, letter: Option<char>, open: bool, ui: &mut Ui) -> Result<()> {
    ui.preface();
    if !ui.json {
        ui.line_dim("  reading disc image…");
    }
    let resolved =
        detect::resolve(image).with_context(|| format!("reading {}", image.display()))?;

    #[cfg(windows)]
    {
        let mut store = MountStore::load();
        if let Some(rec) = store.find_source(&resolved.selected).cloned() {
            let ch = rec.drive.chars().next().unwrap_or('?');
            if mount::drive_exists(ch) && mount::volume_label(ch).is_some() {
                if ui.json {
                    ui.json(&json!({
                        "ok": true,
                        "already_mounted": true,
                        "drive": rec.drive,
                        "title": rec.title,
                        "volume_label": rec.volume_label,
                        "method": rec.method,
                    }));
                } else {
                    ui.success(&format!("already mounted at {}", rec.drive));
                    ui.line(&format!("  {}  {}", rec.volume_label, rec.title));
                }
                if open {
                    mount::open_drive(ch)?;
                }
                return Ok(());
            }
            store
                .mounts
                .retain(|m| !same_path(&m.source, &resolved.selected));
            let _ = store.save();
        }

        if !ui.json {
            if resolved.needs_conversion() {
                ui.line_dim("  converting to ISO…");
            } else {
                ui.line_dim("  preparing…");
            }
        }

        let iso_result = convert::ensure_iso(&resolved, &mut |done, total| {
            ui.progress(done, total);
        })?;
        ui.finish_progress();

        let mounted = mount::mount_iso(&iso_result.iso).context("mounting disc")?;

        if let Some(want) = letter
            && want != mounted.drive
        {
            match mount::remount_to(mounted.drive, want) {
                Ok(()) => {}
                Err(e) => {
                    ui.warn(&format!(
                        "could not switch to {}: {e}; keeping {}",
                        drive_string(want),
                        drive_string(mounted.drive)
                    ));
                }
            }
        }

        // Refresh the drive letter if it was remapped.
        let drive = mount::cdrom_drives()
            .into_iter()
            .find(|d| {
                d.has_media
                    && (d.letter == mounted.drive
                        || letter == Some(d.letter)
                        || d.label
                            .as_deref()
                            .map(|l| l.eq_ignore_ascii_case(&resolved.volume_label()))
                            .unwrap_or(false))
            })
            .map(|d| d.letter)
            .unwrap_or(mounted.drive);

        let volume_label = resolved.volume_label();
        let record = MountRecord {
            drive: drive_string(drive),
            iso: iso_result.iso.clone(),
            source: resolved.selected.clone(),
            title: resolved.title(),
            volume_label: volume_label.clone(),
            mounted_at: format::now_unix(),
            method: mounted.method.label().to_string(),
        };
        store.upsert(record.clone());
        let _ = store.save();

        let mut lib = Library::load();
        lib.mark_mounted(&resolved.selected);
        let _ = lib.save();

        if ui.json {
            ui.json(&json!({
                "ok": true,
                "drive": record.drive,
                "root": format!("{}:\\", drive),
                "title": record.title,
                "volume_label": record.volume_label,
                "method": record.method,
                "physical": mounted.physical,
                "source": record.source,
                "iso": record.iso,
                "converted": iso_result.converted,
                "format": resolved.format.label(),
                "sector_mode": resolved.layout.label(),
                "sectors": resolved.sectors,
                "bytes": resolved.iso_bytes(),
            }));
        } else {
            ui.success(&format!("mounted at {}", record.drive));
            ui.two_col(&record.volume_label, &short_name(&record.source));
            let mode = if resolved.needs_conversion() {
                format!("{} → ISO", resolved.layout.label())
            } else {
                format!("{} · no conversion", resolved.layout.label())
            };
            ui.meta(&format!(
                "{} · {} · {} · {}",
                resolved.format.label(),
                mode,
                format::fmt_bytes(resolved.iso_bytes()),
                mounted.method.label()
            ));
            ui.hint(&format!(
                "open {}:\\  ·  tray eject {}",
                drive, record.drive
            ));
        }

        if open {
            mount::open_drive(drive)?;
        }
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let _ = (letter, open);
        bail!("mounting is only implemented on Windows")
    }
}

fn cmd_eject(target: Option<&str>, all: bool, ui: &mut Ui) -> Result<()> {
    ui.preface();
    #[cfg(windows)]
    {
        let mut store = MountStore::load();

        if all {
            let mut ejected = Vec::new();
            for d in mount::cdrom_drives() {
                if !d.has_media {
                    continue;
                }
                let hint = store
                    .find_drive(&drive_string(d.letter))
                    .map(|r| r.iso.clone());
                match mount::eject_drive(d.letter, hint.as_deref()) {
                    Ok(method) => {
                        let rec = store.remove_drive(&drive_string(d.letter));
                        ejected.push((d.letter, method, rec));
                    }
                    Err(e) => ui.warn(&format!("{}: {e}", drive_string(d.letter))),
                }
            }
            let _ = store.save();
            if ui.json {
                ui.json(&json!({"ok": true, "ejected": ejected.iter().map(|(l,m,_)| json!({"drive": drive_string(*l), "method": m})).collect::<Vec<_>>()}));
            } else if ejected.is_empty() {
                ui.line_dim("  no discs in any tray.");
            } else {
                for (letter, method, rec) in ejected {
                    let label = rec
                        .map(|r| r.volume_label)
                        .unwrap_or_else(|| "disc".to_string());
                    ui.success(&format!(
                        "ejected {}  {label}  ({method})",
                        drive_string(letter)
                    ));
                }
            }
            return Ok(());
        }

        let (letter, hint) = match target {
            Some(t) if is_drive_spec(t) => {
                let ch = parse_letter(t)?;
                let hint = store.find_drive(&drive_string(ch)).map(|r| r.iso.clone());
                (ch, hint)
            }
            Some(t) => {
                let path = std::path::absolute(Path::new(t)).unwrap_or_else(|_| PathBuf::from(t));
                if let Some(rec) = store
                    .mounts
                    .iter()
                    .find(|r| same_path(&r.source, &path) || same_path(&r.iso, &path))
                    .cloned()
                {
                    (parse_letter(&rec.drive)?, Some(rec.iso))
                } else {
                    // Try a direct native detach by source/cached ISO.
                    let resolved = detect::resolve(&path).ok();
                    let iso = resolved
                        .as_ref()
                        .map(|r| {
                            let cached = convert::cached_path(r);
                            if cached.exists() {
                                cached
                            } else {
                                r.data_file.clone()
                            }
                        })
                        .unwrap_or(path);
                    match mount::direct_detach(&iso) {
                        Ok(()) => {
                            let _ = mount::detach_all(&iso);
                            if ui.json {
                                ui.json(&json!({"ok": true, "detached": iso}));
                            } else {
                                ui.success("detached");
                            }
                            return Ok(());
                        }
                        Err(e) => bail!("no mount record for that image, and detach failed: {e}"),
                    }
                }
            }
            None => {
                let mounted: Vec<_> = store
                    .mounts
                    .iter()
                    .filter(|r| mount::drive_exists(r.drive.chars().next().unwrap_or('?')))
                    .collect();
                if mounted.len() == 1 {
                    let rec = mounted[0].clone();
                    (parse_letter(&rec.drive)?, Some(rec.iso))
                } else {
                    let media: Vec<_> = mount::cdrom_drives()
                        .into_iter()
                        .filter(|d| d.has_media)
                        .collect();
                    if media.len() == 1 {
                        let ch = media[0].letter;
                        let hint = store.find_drive(&drive_string(ch)).map(|r| r.iso.clone());
                        (ch, hint)
                    } else if mounted.is_empty() && media.is_empty() {
                        if ui.json {
                            ui.json(&json!({"ok": true, "ejected": []}));
                        } else {
                            ui.line_dim("  no discs are mounted.");
                        }
                        return Ok(());
                    } else {
                        let list = mounted
                            .iter()
                            .map(|r| r.drive.clone())
                            .collect::<Vec<_>>()
                            .join(", ");
                        bail!(
                            "more than one disc is mounted ({list}); specify a drive or use --all"
                        );
                    }
                }
            }
        };

        let method = mount::eject_drive(letter, hint.as_deref())?;
        let rec = store.remove_drive(&drive_string(letter));
        let _ = store.save();

        if ui.json {
            ui.json(&json!({"ok": true, "drive": drive_string(letter), "method": method}));
        } else {
            let label = rec
                .as_ref()
                .map(|r| r.volume_label.clone())
                .unwrap_or_else(|| "disc".into());
            ui.success(&format!(
                "ejected {}  {label}  ({method})",
                drive_string(letter)
            ));
        }
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let _ = (target, all);
        bail!("ejecting is only implemented on Windows")
    }
}

fn is_drive_spec(s: &str) -> bool {
    let t = s.trim();
    (t.len() == 1 || (t.len() == 2 && t.ends_with(':')) || (t.len() == 3 && t.ends_with(":\\")))
        && t.chars()
            .next()
            .map(|c| c.is_ascii_alphabetic())
            .unwrap_or(false)
}

fn cmd_list(ui: &mut Ui) -> Result<()> {
    ui.preface();
    #[cfg(windows)]
    {
        let mut store = MountStore::load();
        // Drop records whose drive vanished.
        let before = store.mounts.len();
        store.mounts.retain(|r| {
            r.drive
                .chars()
                .next()
                .map(mount::drive_exists)
                .unwrap_or(false)
        });
        if store.mounts.len() != before {
            let _ = store.save();
        }

        let drives = mount::cdrom_drives();
        if ui.json {
            ui.json(&json!({
                "ok": true,
                "drives": drives.iter().map(|d| json!({
                    "drive": drive_string(d.letter),
                    "root": format!("{}:\\", d.letter),
                    "label": d.label,
                    "file_system": d.file_system,
                    "has_media": d.has_media,
                })).collect::<Vec<_>>(),
                "mounts": store.mounts,
            }));
            return Ok(());
        }

        let mounted: Vec<_> = drives.iter().filter(|d| d.has_media).collect();
        if mounted.is_empty() {
            ui.line_dim("  no discs mounted.");
            ui.hint("drop a disc on the window, or run: tray mount <image>");
            return Ok(());
        }
        let header = format!(
            "  {:<7}{:<26}{:<38}{:<9}{}",
            "DRIVE", "LABEL", "SOURCE", "METHOD", "AGE"
        );
        ui.line_dim(&header);
        for d in mounted {
            let rec = store.find_drive(&drive_string(d.letter));
            let label = d.label.clone().unwrap_or_else(|| "—".into());
            let source = rec
                .map(|r| short_name(&r.source))
                .unwrap_or_else(|| "mounted elsewhere".into());
            let method = rec.map(|r| r.method.clone()).unwrap_or_else(|| "—".into());
            let age = rec
                .map(|r| format::fmt_age(r.mounted_at))
                .unwrap_or_else(|| "—".into());
            let drive = format!("{:<7}", format!("{}:", d.letter));
            ui.line(&format!(
                "  {}{:<26}{:<38}{:<9}{}",
                ui.amber(&drive),
                truncate(&label, 24),
                truncate(&source, 36),
                truncate(&method, 7),
                ui.dim(&age),
            ));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        ui.line_dim("  not mounted (Windows only).");
        Ok(())
    }
}

fn cmd_info(image: &Path, ui: &mut Ui) -> Result<()> {
    ui.preface();
    let resolved =
        detect::resolve(image).with_context(|| format!("reading {}", image.display()))?;
    let cached = convert::cached_path(&resolved);
    let cache_hit = cached.exists();

    if ui.json {
        ui.json(&json!({
            "ok": true,
            "title": resolved.title(),
            "disc_tag": resolved.disc_tag(),
            "source": resolved.selected,
            "data_file": resolved.data_file,
            "format": resolved.format.label(),
            "sector_layout": resolved.layout.label(),
            "start_byte": resolved.start_byte,
            "sectors": resolved.sectors,
            "iso_bytes": resolved.iso_bytes(),
            "source_bytes": resolved.source_bytes,
            "tracks": resolved.track_count,
            "volume_label": resolved.volume_label(),
            "volume_id": resolved.meta.as_ref().and_then(|m| m.volume_id.clone()),
            "bootable": resolved.meta.as_ref().map(|m| m.bootable).unwrap_or(false),
            "is_udf": resolved.meta.as_ref().map(|m| m.is_udf).unwrap_or(false),
            "root_dirs": resolved.meta.as_ref().map(|m| &m.root_dirs),
            "root_files": resolved.meta.as_ref().map(|m| &m.root_files),
            "cache_hit": cache_hit,
        }));
        return Ok(());
    }

    ui.line(&format!("  {}", ui.bold(&resolved.volume_label())));
    ui.line_dim(&format!("  {}", resolved.title()));
    ui.rule(58);
    ui.kv("format", resolved.format.label());
    ui.kv("sector mode", resolved.layout.label());
    ui.kv("tracks", &resolved.track_count.to_string());
    if resolved.layout.needs_conversion() {
        ui.kv(
            "conversion",
            &format!("{} → 2048-byte ISO", resolved.layout.label()),
        );
    } else {
        ui.kv("conversion", "none needed");
    }
    ui.kv("sectors", &format::fmt_count(resolved.sectors));
    ui.kv("disc size", &format::fmt_bytes(resolved.iso_bytes()));
    ui.kv("source size", &format::fmt_bytes(resolved.source_bytes));
    if resolved.start_byte > 0 {
        ui.kv("data offset", &format::fmt_bytes(resolved.start_byte));
    }
    if let Some(meta) = &resolved.meta {
        if meta.bootable {
            ui.kv("bootable", "yes");
        }
        if meta.is_udf {
            ui.kv("filesystem", "UDF");
        } else {
            ui.kv("filesystem", "ISO 9660");
        }
    } else {
        ui.kv("filesystem", "not recognised");
    }
    ui.kv("cached ISO", if cache_hit { "yes" } else { "no" });
    ui.kv("source", &resolved.selected.to_string_lossy());

    if let Some(meta) = &resolved.meta {
        let dirs = meta
            .root_dirs
            .iter()
            .take(6)
            .map(|d| format!("{d}/"))
            .collect::<Vec<_>>();
        let files = meta.root_files.iter().take(6).cloned().collect::<Vec<_>>();
        let mut items = dirs;
        items.extend(files);
        if !items.is_empty() {
            ui.blank();
            ui.line_dim("  contents");
            ui.line(&format!("  {}", items.join("   ")));
            if meta.root_entry_count as usize > items.len() {
                ui.line_dim(&format!(
                    "  +{} more items in the root folder",
                    meta.root_entry_count as usize - items.len()
                ));
            }
        }
    }
    Ok(())
}

fn cmd_library(cmd: LibraryCmd, ui: &mut Ui) -> Result<()> {
    match cmd {
        LibraryCmd::List => {
            ui.preface();
            let lib = Library::load();
            if ui.json {
                ui.json(&json!({"ok": true, "discs": lib.discs}));
                return Ok(());
            }
            if lib.discs.is_empty() {
                ui.line_dim("  library is empty.");
                ui.hint("tray library scan C:\\path\\to\\discs");
                return Ok(());
            }
            let store = MountStore::load();
            for d in &lib.discs {
                let mounted = store
                    .find_source(&d.path)
                    .map(|r| r.drive.clone())
                    .unwrap_or_else(|| "—".into());
                let mount_col = format!("{:<8}", mounted);
                let label = short_name(&d.path);
                ui.line(&format!(
                    "  {:<44} {} {}",
                    truncate(&label, 42),
                    ui.dim(&mount_col),
                    ui.dim(&format!(
                        "{} · {} mounts",
                        format::fmt_age(d.added_at),
                        d.mount_count
                    ))
                ));
            }
            Ok(())
        }
        LibraryCmd::Add { paths } => {
            ui.preface();
            let mut lib = Library::load();
            let mut added = 0u32;
            let mut skipped = 0u32;
            let mut queue: Vec<PathBuf> = Vec::new();
            for p in paths {
                if p.is_dir() {
                    queue.extend(scan_recursive(&p, 0));
                } else {
                    queue.push(p);
                }
            }
            for p in queue {
                match detect::resolve(&p) {
                    Ok(resolved) => {
                        if lib.add(&resolved.selected) {
                            added += 1;
                        } else {
                            skipped += 1;
                        }
                    }
                    Err(e) => {
                        ui.warn(&format!("{}: {e}", p.display()));
                        skipped += 1;
                    }
                }
            }
            lib.save()?;
            if ui.json {
                ui.json(&json!({"ok": true, "added": added, "skipped": skipped}));
            } else {
                ui.success(&format!("added {added} disc(s)"));
                if skipped > 0 {
                    ui.line_dim(&format!("  {skipped} already present or unreadable"));
                }
            }
            Ok(())
        }
        LibraryCmd::Scan { dir } => {
            ui.preface();
            if !dir.is_dir() {
                bail!("not a folder: {}", dir.display());
            }
            let mut lib = Library::load();
            let mut added = 0u32;
            let mut found = 0u32;
            for p in scan_recursive(&dir, 0) {
                found += 1;
                if let Ok(resolved) = detect::resolve(&p)
                    && lib.add(&resolved.selected)
                {
                    added += 1;
                }
            }
            lib.save()?;
            if ui.json {
                ui.json(&json!({"ok": true, "found": found, "added": added}));
            } else {
                ui.success(&format!("found {found} disc image(s), added {added}"));
            }
            Ok(())
        }
        LibraryCmd::Remove { path } => {
            ui.preface();
            let mut lib = Library::load();
            if lib.remove(&path) {
                lib.save()?;
                ui.success("removed from library");
            } else {
                ui.line_dim("  not in the library.");
            }
            Ok(())
        }
    }
}

fn scan_recursive(dir: &Path, depth: u32) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if depth > 5 {
        return out;
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(scan_recursive(&p, depth + 1));
            } else if is_primary_image(&p) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

fn cmd_cache(clear: bool, ui: &mut Ui) -> Result<()> {
    ui.preface();
    if clear {
        let (files, bytes) = convert::clear_cache()?;
        if ui.json {
            ui.json(&json!({"ok": true, "files": files, "bytes": bytes}));
        } else {
            ui.success(&format!(
                "cleared {} file(s), {} freed",
                files,
                format::fmt_bytes(bytes)
            ));
        }
    } else {
        let (files, bytes) = convert::cache_stats();
        if ui.json {
            ui.json(
                &json!({"ok": true, "files": files, "bytes": bytes, "dir": paths::cache_dir()}),
            );
        } else {
            ui.kv("cache", &paths::cache_dir().to_string_lossy());
            ui.kv(
                "contents",
                &format!("{} file(s) · {}", files, format::fmt_bytes(bytes)),
            );
            if files > 0 {
                ui.hint("tray cache --clear");
            }
        }
    }
    Ok(())
}

fn cmd_doctor(mount_test: Option<&Path>, ui: &mut Ui) -> Result<()> {
    ui.preface();
    let (cache_files, cache_bytes) = convert::cache_stats();
    let lib = Library::load();
    let store = MountStore::load();

    #[cfg(windows)]
    let elevated = mount::is_elevated();
    #[cfg(not(windows))]
    let elevated = false;

    #[cfg(windows)]
    let drives = mount::cdrom_drives();
    #[cfg(not(windows))]
    let drives: Vec<()> = Vec::new();

    if ui.json {
        ui.json(&json!({
            "ok": true,
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "elevated": elevated,
            "library": lib.discs.len(),
            "mount_records": store.mounts.len(),
            "cache_files": cache_files,
            "cache_bytes": cache_bytes,
            "cache_dir": paths::cache_dir(),
        }));
    } else {
        ui.line(&format!("  {}", ui.bold("TRAY DOCTOR")));
        ui.rule(58);
        ui.check(
            "platform",
            &format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        );
        ui.check(
            "privileges",
            if elevated {
                "elevated — native attach available"
            } else {
                "standard — shell mount fallback available"
            },
        );
        #[cfg(windows)]
        {
            let names = drives
                .iter()
                .map(|d| match &d.label {
                    Some(l) if d.has_media => format!("{}: {l}", d.letter),
                    _ => format!("{}: (empty)", d.letter),
                })
                .collect::<Vec<_>>();
            let names_text = if names.is_empty() {
                "none present; virtual drives appear on mount".to_string()
            } else {
                names.join(", ")
            };
            ui.check("optical drives", &names_text);
        }
        ui.check(
            "cache",
            &format!(
                "{} file(s), {} at {}",
                cache_files,
                format::fmt_bytes(cache_bytes),
                paths::cache_dir().display()
            ),
        );
        ui.check("library", &format!("{} disc(s)", lib.discs.len()));
        ui.check("mount records", &format!("{}", store.mounts.len()));
        if let Err(e) = paths::ensure_dirs() {
            ui.warn(&format!("cannot create data folders: {e}"));
        } else {
            ui.check("data folders", "writable");
        }
    }

    if let Some(image) = mount_test {
        ui.blank();
        ui.line_dim("  mount test");
        #[cfg(windows)]
        {
            let resolved = detect::resolve(image)?;
            ui.line_dim(&format!("  resolving {} …", resolved.format.label()));
            let iso = convert::ensure_iso(&resolved, &mut |done, total| {
                ui.progress(done, total);
            })?;
            ui.finish_progress();
            let mounted = mount::mount_iso(&iso.iso)?;
            let label = mount::volume_label(mounted.drive);
            ui.success(&format!(
                "mounted {} ({})",
                drive_string(mounted.drive),
                mounted.method.label()
            ));
            if let Some(l) = &label {
                ui.line(&format!("  volume label: {l}"));
            }
            let root = format!("{}:\\", mounted.drive);
            let can_read = std::fs::read_dir(&root)
                .map(|mut it| it.next().is_some())
                .unwrap_or(false);
            ui.check(
                "read root",
                if can_read {
                    "ok — filesystem is readable"
                } else {
                    "drive mounted but root is empty or unreadable"
                },
            );
            let method = mount::eject_drive(mounted.drive, Some(&iso.iso))?;
            ui.success(&format!("ejected ({method})"));
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = image;
            bail!("mount test is Windows-only")
        }
    } else {
        Ok(())
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// "Example Disc (USA) (...)(Disc 1)" -> "Example Disc · DISC 1"
fn short_name(path: &Path) -> String {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string());
    let mut tag = None;
    for prefix in ["(Disc ", "(Disk ", "(CD "] {
        if let Some(i) = stem.find(prefix) {
            let rest = &stem[i + prefix.len()..];
            if let Some(end) = rest.find(')') {
                let n = rest[..end].trim();
                if !n.is_empty() {
                    tag = Some(n.to_string());
                }
            }
        }
    }
    let mut base = stem.as_str();
    for cut in [" (USA)", " (Europe)", " (Japan)", " (En,", " ["] {
        if let Some(i) = base.find(cut) {
            base = &base[..i];
        }
    }
    let base = base.trim();
    match tag {
        Some(n) => format!("{base} · DISC {n}"),
        None => base.to_string(),
    }
}

struct Ui {
    color: bool,
    json: bool,
    interactive: bool,
    progress_open: bool,
}

impl Ui {
    fn preface(&self) {
        if self.json {
            return;
        }
        println!();
        println!(
            "  {} {}  {}",
            self.amber("●"),
            self.bold("TRAY"),
            self.dim("mounting discs is easy")
        );
    }

    fn paint(&self, code: &str, s: &str) -> String {
        if self.color {
            format!("{code}{s}{RESET}")
        } else {
            s.to_string()
        }
    }

    fn amber(&self, s: &str) -> String {
        self.paint(AMBER, s)
    }
    fn dim(&self, s: &str) -> String {
        self.paint(DIM, s)
    }
    fn bold(&self, s: &str) -> String {
        self.paint(BOLD, s)
    }
    fn green(&self, s: &str) -> String {
        self.paint(GREEN, s)
    }
    fn red(&self, s: &str) -> String {
        self.paint(RED, s)
    }

    fn line(&self, s: &str) {
        if !self.json {
            println!("{s}");
        }
    }

    fn line_dim(&self, s: &str) {
        if !self.json {
            println!("{}", self.dim(s));
        }
    }

    fn blank(&self) {
        if !self.json {
            println!();
        }
    }

    fn rule(&self, width: usize) {
        if !self.json {
            println!("  {}", self.dim(&"—".repeat(width)));
        }
    }

    fn success(&self, s: &str) {
        if !self.json {
            println!("  {} {}", self.green("✓"), self.bold(s));
        }
    }

    fn warn(&self, s: &str) {
        if !self.json {
            eprintln!("  {} {}", self.amber("!"), s);
        }
    }

    fn error(&self, s: &str) {
        if self.json {
            eprintln!(
                "{}",
                serde_json::to_string(&json!({"ok": false, "error": s})).unwrap_or_default()
            );
        } else {
            eprintln!();
            eprintln!("  {} {}", self.red("×"), self.bold(s));
            eprintln!();
        }
    }

    fn hint(&self, s: &str) {
        if !self.json {
            println!("  {}", self.dim(s));
        }
    }

    fn two_col(&self, left: &str, right: &str) {
        if !self.json {
            println!("  {}  {}", self.amber(left), right);
        }
    }

    fn meta(&self, s: &str) {
        if !self.json {
            println!("  {}", self.dim(s));
        }
    }

    fn kv(&self, key: &str, value: &str) {
        if !self.json {
            println!("  {:<16}{}", self.dim(key), value);
        }
    }

    fn check(&self, key: &str, value: &str) {
        if !self.json {
            println!("  {} {:<16}{}", self.green("✓"), self.dim(key), value);
        }
    }

    fn progress(&mut self, done: u64, total: u64) {
        if self.json || !self.interactive || total == 0 {
            return;
        }
        let pct = ((done as f64 / total as f64) * 100.0).clamp(0.0, 100.0);
        let width = 28usize;
        let filled = ((pct / 100.0) * width as f64).round() as usize;
        let bar = format!(
            "{}{}",
            "█".repeat(filled.min(width)),
            "░".repeat(width.saturating_sub(filled))
        );
        print!(
            "\r  {} {} {:>3.0}%  {} / {}   ",
            self.amber("converting"),
            self.amber(&bar),
            pct,
            format::fmt_bytes(done * 2048),
            format::fmt_bytes(total * 2048)
        );
        let _ = std::io::stdout().flush();
        self.progress_open = true;
    }

    fn finish_progress(&mut self) {
        if self.progress_open {
            print!("\r\x1b[2K");
            let _ = std::io::stdout().flush();
            self.progress_open = false;
        }
    }

    fn json(&self, v: &serde_json::Value) {
        println!("{}", serde_json::to_string(v).unwrap_or_default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_drive_letters() {
        assert_eq!(parse_letter("e:").unwrap(), 'E');
        assert_eq!(parse_letter("D").unwrap(), 'D');
        assert!(parse_letter("1").is_err());
        assert!(parse_letter("").is_err());
    }

    #[test]
    fn recognizes_drive_specs() {
        assert!(is_drive_spec("E"));
        assert!(is_drive_spec("E:"));
        assert!(is_drive_spec("e:\\"));
        assert!(!is_drive_spec("EE"));
        assert!(!is_drive_spec("E:x"));
    }

    #[test]
    fn truncates_by_characters() {
        assert_eq!(truncate("hello", 5), "hello");
        assert_eq!(truncate("hello", 4), "hel…");
        assert_eq!(truncate("héllo", 4), "hél…");
        assert_eq!(truncate("hello", 1), "…");
    }

    #[test]
    fn shortens_disc_names_for_lists() {
        assert_eq!(
            short_name(Path::new("Example Disc (USA) (En,Ja) (Disc 2).cue")),
            "Example Disc · DISC 2"
        );
        assert_eq!(short_name(Path::new("Plain Disc.iso")), "Plain Disc");
    }
}
