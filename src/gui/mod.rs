mod disc;
mod theme;
mod widgets;

use crate::core::model::{IsoMeta, MountRecord, ResolvedImage};
use crate::core::mounts::MountStore;
use crate::core::paths::same_path;
use crate::core::{convert, detect, format, library::Library};
use anyhow::Result;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Id, Key, Layout, Pos2, Rect, Sense,
    Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

#[cfg(windows)]
use crate::core::mount;

use theme::Palette;
use widgets::{ButtonKind, Icon};

const TITLE_H: f32 = 54.0;
const STATUS_H: f32 = 28.0;
const GAP: f32 = 14.0;

pub fn run(screenshot: Option<PathBuf>) -> Result<()> {
    let print_path = screenshot.clone();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("TRAY — disc utility")
        .with_app_id("Tray")
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([1060.0, 680.0])
        .with_decorations(false)
        .with_drag_and_drop(true)
        .with_resizable(true);
    if let Some(icon) = app_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        centered: true,
        persist_window: false,
        ..Default::default()
    };
    let res = eframe::run_native(
        "TRAY",
        options,
        Box::new(move |cc| {
            theme::install_fonts(&cc.egui_ctx);
            theme::configure_style(&cc.egui_ctx);
            Ok(Box::new(TrayApp::new(&cc.egui_ctx, screenshot.clone())))
        }),
    );
    res.map_err(|e| anyhow::anyhow!("could not start the graphical shell: {e}"))?;
    if let Some(path) = print_path {
        if path.exists() {
            println!("screenshot saved: {}", path.display());
        } else {
            anyhow::bail!("screenshot was not written: {}", path.display());
        }
    }
    Ok(())
}

struct Entry {
    source: PathBuf,
    resolved: Option<ResolvedImage>,
    error: Option<String>,
    last_mounted: Option<u64>,
    mount_count: u32,
    mount: Option<MountedUi>,
    in_library: bool,
}

struct MountedUi {
    drive: char,
    method: String,
    label: String,
    since: u64,
    iso: PathBuf,
}

impl Entry {
    fn title(&self) -> String {
        self.resolved
            .as_ref()
            .map(|r| r.title())
            .unwrap_or_else(|| {
                self.source
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "Untitled disc".into())
            })
    }

    fn display_title(&self) -> String {
        let full = self.title();
        let mut cut = full.len();
        for needle in [
            " (Disc ",
            " (Disk ",
            " (CD ",
            " (USA)",
            " (Europe)",
            " (Japan)",
            " (En,",
        ] {
            if let Some(i) = full.find(needle) {
                cut = cut.min(i);
            }
        }
        let short = full[..cut].trim();
        if short.is_empty() {
            full
        } else {
            short.to_string()
        }
    }

    fn volume(&self) -> String {
        self.resolved
            .as_ref()
            .map(|r| r.volume_label())
            .unwrap_or_else(|| self.title().to_uppercase())
    }

    fn disc_tag(&self) -> Option<String> {
        self.resolved.as_ref().and_then(|r| r.disc_tag())
    }

    fn disc_number_badge(&self) -> Option<String> {
        let tag = self.disc_tag()?;
        let last = tag.split_whitespace().last()?;
        last.chars()
            .all(|c| c.is_ascii_digit())
            .then(|| format!("D{last}"))
    }

    fn tag(&self) -> String {
        self.disc_tag().unwrap_or_else(|| self.format_short())
    }

    fn format_short(&self) -> String {
        self.resolved
            .as_ref()
            .map(|r| r.format.short_label().to_string())
            .unwrap_or_else(|| "DISC".into())
    }

    fn format(&self) -> String {
        self.resolved
            .as_ref()
            .map(|r| r.format.label().to_string())
            .unwrap_or_else(|| "—".into())
    }

    fn mode(&self) -> String {
        self.resolved
            .as_ref()
            .map(|r| r.layout.label().to_string())
            .unwrap_or_else(|| "—".into())
    }

    fn size(&self) -> u64 {
        self.resolved.as_ref().map(|r| r.iso_bytes()).unwrap_or(0)
    }

    fn sectors(&self) -> u64 {
        self.resolved.as_ref().map(|r| r.sectors).unwrap_or(0)
    }

    fn meta(&self) -> Option<&IsoMeta> {
        self.resolved.as_ref().and_then(|r| r.meta.as_ref())
    }

    fn source_name(&self) -> String {
        self.source
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default()
    }

    fn is_mounted(&self) -> bool {
        self.mount.is_some()
    }

    fn needs_conversion(&self) -> bool {
        self.resolved
            .as_ref()
            .map(|r| r.needs_conversion())
            .unwrap_or(false)
    }
}

struct Busy {
    source: PathBuf,
    kind: BusyKind,
    done: u64,
    total: u64,
}

enum BusyKind {
    Mount,
    Eject,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ToastKind {
    Success,
    Error,
    Info,
}

struct Toast {
    text: String,
    kind: ToastKind,
    at: Instant,
}

enum Action {
    Select(usize),
    ToggleMount(usize),
    AddFiles,
    ScanFolder,
    OpenDrive(usize),
    Reveal(usize),
    CopyPath(String),
    Remove(usize),
    ClearSearch,
    FocusSearch,
}

enum Job {
    Mount {
        source: PathBuf,
        resolved: ResolvedImage,
    },
    Eject {
        source: PathBuf,
        drive: char,
        iso: PathBuf,
    },
}

enum Event {
    Progress {
        source: PathBuf,
        done: u64,
        total: u64,
    },
    Mounted {
        source: PathBuf,
        drive: char,
        method: String,
        iso: PathBuf,
        converted: bool,
        volume_label: String,
        title: String,
    },
    Ejected {
        source: PathBuf,
        drive: char,
        method: String,
    },
    Failed {
        message: String,
    },
}

struct TrayApp {
    entries: Vec<Entry>,
    selected: Option<usize>,
    search: String,
    search_focus: bool,
    busy: Option<Busy>,
    toast: Option<Toast>,
    angle: f32,
    spin_speed: f32,
    flash: f32,
    cache_bytes: u64,
    job_tx: Sender<Job>,
    evt_rx: Receiver<Event>,
    screenshot: Option<PathBuf>,
    screenshot_frame: u32,
    scroll_to_selected: bool,
}

impl TrayApp {
    fn new(ctx: &egui::Context, screenshot: Option<PathBuf>) -> Self {
        let (entries, cache_bytes) = load_entries();
        let selected = entries
            .iter()
            .position(|e| e.is_mounted())
            .or_else(|| (!entries.is_empty()).then_some(0));
        let (job_tx, evt_rx) = spawn_worker(ctx.clone());
        let mut app = Self {
            entries,
            selected,
            search: String::new(),
            search_focus: false,
            busy: None,
            toast: None,
            angle: 0.35,
            spin_speed: 0.0,
            flash: 0.0,
            cache_bytes,
            job_tx,
            evt_rx,
            screenshot,
            screenshot_frame: 0,
            scroll_to_selected: false,
        };
        if app
            .selected
            .map(|i| app.entries[i].is_mounted())
            .unwrap_or(false)
        {
            app.spin_speed = 2.8;
        }
        app
    }

    fn toast(&mut self, text: impl Into<String>, kind: ToastKind) {
        self.toast = Some(Toast {
            text: text.into(),
            kind,
            at: Instant::now(),
        });
    }

    fn selected_entry(&self) -> Option<&Entry> {
        self.selected.and_then(|i| self.entries.get(i))
    }

    fn filtered(&self) -> Vec<usize> {
        let q = self.search.trim().to_lowercase();
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                if q.is_empty() {
                    return true;
                }
                e.title().to_lowercase().contains(&q)
                    || e.volume().to_lowercase().contains(&q)
                    || e.format().to_lowercase().contains(&q)
                    || e.source_name().to_lowercase().contains(&q)
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn handle_events(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.evt_rx.try_recv() {
            match ev {
                Event::Progress {
                    source,
                    done,
                    total,
                } => {
                    if let Some(b) = &mut self.busy
                        && same_path(&b.source, &source)
                    {
                        b.done = done;
                        b.total = total;
                    }
                }
                Event::Mounted {
                    source,
                    drive,
                    method,
                    iso,
                    converted,
                    volume_label,
                    title,
                } => {
                    if let Some(entry) = self
                        .entries
                        .iter_mut()
                        .find(|e| same_path(&e.source, &source))
                    {
                        entry.mount = Some(MountedUi {
                            drive,
                            method: method.clone(),
                            label: volume_label.clone(),
                            since: format::now_unix(),
                            iso: iso.clone(),
                        });
                        entry.last_mounted = Some(format::now_unix());
                        entry.mount_count += 1;
                    }
                    if let Some(idx) = self
                        .entries
                        .iter()
                        .position(|e| same_path(&e.source, &source))
                    {
                        self.selected = Some(idx);
                    }

                    let record = MountRecord {
                        drive: format!("{drive}:"),
                        iso,
                        source: source.clone(),
                        title,
                        volume_label: volume_label.clone(),
                        mounted_at: format::now_unix(),
                        method: method.clone(),
                    };
                    let mut store = MountStore::load();
                    store.upsert(record);
                    let _ = store.save();
                    let mut lib = Library::load();
                    lib.mark_mounted(&source);
                    let _ = lib.save();

                    self.busy = None;
                    self.flash = 1.0;
                    self.spin_speed = self.spin_speed.max(2.4);
                    self.cache_bytes = convert::cache_stats().1;
                    self.toast(
                        format!(
                            "Mounted at {drive}:  ·  {volume_label}{}",
                            if converted { "  ·  converted" } else { "" }
                        ),
                        ToastKind::Success,
                    );
                }
                Event::Ejected {
                    source,
                    drive,
                    method,
                } => {
                    if let Some(entry) = self
                        .entries
                        .iter_mut()
                        .find(|e| same_path(&e.source, &source))
                    {
                        entry.mount = None;
                    }
                    let mut store = MountStore::load();
                    store.remove_drive(&format!("{drive}:"));
                    let _ = store.save();
                    self.busy = None;
                    self.toast(format!("Ejected {drive}:  ({method})"), ToastKind::Success);
                }
                Event::Failed { message } => {
                    self.busy = None;
                    self.toast(message, ToastKind::Error);
                }
            }
            ctx.request_repaint();
        }
    }

    fn start_mount(&mut self, idx: usize, ctx: &egui::Context) {
        if self.busy.is_some() {
            self.toast(
                "Another disc is busy. Wait for it to finish.",
                ToastKind::Info,
            );
            ctx.request_repaint();
            return;
        }
        let Some(entry) = self.entries.get(idx) else {
            return;
        };
        if let Some(m) = &entry.mount {
            self.start_eject(idx, m.drive, m.iso.clone(), ctx);
            return;
        }
        if let Some(err) = &entry.error {
            let msg = err.clone();
            self.toast(msg, ToastKind::Error);
            return;
        }
        let Some(resolved) = entry.resolved.clone() else {
            self.toast("This image could not be read.", ToastKind::Error);
            return;
        };
        let source = entry.source.clone();
        if self
            .job_tx
            .send(Job::Mount {
                source: source.clone(),
                resolved,
            })
            .is_err()
        {
            self.toast("The mount worker is not running.", ToastKind::Error);
            return;
        }
        self.selected = Some(idx);
        self.busy = Some(Busy {
            source,
            kind: BusyKind::Mount,
            done: 0,
            total: 0,
        });
        self.toast("Preparing disc…", ToastKind::Info);
        ctx.request_repaint();
    }

    fn start_eject(&mut self, idx: usize, drive: char, iso: PathBuf, ctx: &egui::Context) {
        if self.busy.is_some() {
            return;
        }
        let source = self.entries[idx].source.clone();
        if self
            .job_tx
            .send(Job::Eject {
                source: source.clone(),
                drive,
                iso,
            })
            .is_err()
        {
            self.toast("The mount worker is not running.", ToastKind::Error);
            return;
        }
        self.selected = Some(idx);
        self.busy = Some(Busy {
            source,
            kind: BusyKind::Eject,
            done: 0,
            total: 0,
        });
        self.toast("Ejecting…", ToastKind::Info);
        ctx.request_repaint();
    }

    fn add_paths(&mut self, paths: Vec<PathBuf>, ctx: &egui::Context) {
        let mut queue = Vec::new();
        for p in paths {
            if p.is_dir() {
                collect_images(&p, 0, &mut queue);
            } else {
                queue.push(p);
            }
        }
        let mut lib = Library::load();
        let mut added = 0usize;
        let mut first_new = None;
        for p in queue {
            if !crate::core::model::is_image_extension(&p) {
                continue;
            }
            match detect::resolve(&p) {
                Ok(resolved) => {
                    let source = resolved.selected.clone();
                    if let Some(idx) = self
                        .entries
                        .iter()
                        .position(|e| same_path(&e.source, &source))
                    {
                        if !self.entries[idx].in_library {
                            self.entries[idx].in_library = true;
                            lib.add(&source);
                        }
                        if first_new.is_none() {
                            first_new = Some(idx);
                        }
                        continue;
                    }
                    lib.add(&source);
                    let entry = Entry {
                        source: source.clone(),
                        resolved: Some(resolved),
                        error: None,
                        last_mounted: None,
                        mount_count: 0,
                        mount: None,
                        in_library: true,
                    };
                    self.entries.push(entry);
                    added += 1;
                    if first_new.is_none() {
                        first_new = Some(self.entries.len() - 1);
                    }
                }
                Err(e) => {
                    self.toast(
                        format!(
                            "{}: {e:#}",
                            p.file_name().unwrap_or_default().to_string_lossy()
                        ),
                        ToastKind::Error,
                    );
                }
            }
        }
        self.entries.sort_by(|a, b| {
            a.title()
                .to_lowercase()
                .cmp(&b.title().to_lowercase())
                .then(a.source.cmp(&b.source))
        });
        if let Some(idx) = first_new {
            let source = self.entries[idx].source.clone();
            self.selected = self
                .entries
                .iter()
                .position(|e| same_path(&e.source, &source));
        }
        let _ = lib.save();
        if added > 0 {
            self.toast(
                format!("Added {added} disc{}", if added == 1 { "" } else { "s" }),
                ToastKind::Success,
            );
        }
        ctx.request_repaint();
    }

    fn remove_from_library(&mut self, idx: usize) {
        if self
            .entries
            .get(idx)
            .map(|e| e.is_mounted())
            .unwrap_or(false)
        {
            self.toast("Eject the disc before removing it.", ToastKind::Info);
            return;
        }
        if let Some(entry) = self.entries.get(idx) {
            let source = entry.source.clone();
            let mut lib = Library::load();
            lib.remove(&source);
            let _ = lib.save();
            self.entries.remove(idx);
            self.selected = if self.entries.is_empty() {
                None
            } else {
                Some(idx.min(self.entries.len() - 1))
            };
            self.toast("Removed from library.", ToastKind::Info);
        }
    }

    fn apply(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::Select(i) => {
                self.selected = Some(i);
            }
            Action::ToggleMount(i) => {
                self.selected = Some(i);
                self.start_mount(i, ctx);
            }
            Action::AddFiles => {
                if let Some(files) = rfd::FileDialog::new()
                    .set_title("Add disc images")
                    .add_filter(
                        "Disc images",
                        &["iso", "cue", "bin", "img", "mdf", "mds", "nrg", "ccd"],
                    )
                    .pick_files()
                {
                    self.add_paths(files, ctx);
                }
            }
            Action::ScanFolder => {
                if let Some(dir) = rfd::FileDialog::new()
                    .set_title("Scan a folder for disc images")
                    .pick_folder()
                {
                    self.add_paths(vec![dir], ctx);
                }
            }
            Action::OpenDrive(i) => {
                if let Some(m) = self.entries.get(i).and_then(|e| e.mount.as_ref()) {
                    #[cfg(windows)]
                    if let Err(e) = mount::open_drive(m.drive) {
                        self.toast(format!("{e:#}"), ToastKind::Error);
                    }
                }
            }
            Action::Reveal(i) => {
                if let Some(entry) = self.entries.get(i) {
                    #[cfg(windows)]
                    if let Err(e) = mount::reveal_file(&entry.source) {
                        self.toast(format!("{e:#}"), ToastKind::Error);
                    }
                }
            }
            Action::CopyPath(path) => {
                ctx.copy_text(path);
                self.toast("Path copied.", ToastKind::Info);
            }
            Action::Remove(i) => self.remove_from_library(i),
            Action::ClearSearch => self.search.clear(),
            Action::FocusSearch => {
                ctx.memory_mut(|m| m.request_focus(Id::unique("tray-search")));
            }
        }
        ctx.request_repaint();
    }

    fn handle_keyboard(&mut self, ctx: &egui::Context) {
        let typing = ctx.egui_wants_keyboard_input();
        let ctrl = ctx.input(|i| i.modifiers.ctrl);
        if ctrl && ctx.input(|i| i.key_pressed(Key::O)) {
            self.apply(Action::AddFiles, ctx);
            return;
        }
        if ctrl && ctx.input(|i| i.key_pressed(Key::F)) {
            self.apply(Action::FocusSearch, ctx);
            return;
        }
        if typing {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.apply(Action::ClearSearch, ctx);
            }
            return;
        }
        let filtered = self.filtered();
        if filtered.is_empty() {
            return;
        }
        let current_pos = self
            .selected
            .and_then(|s| filtered.iter().position(|&i| i == s));
        if ctx.input(|i| i.key_pressed(Key::Enter))
            && let Some(idx) = self.selected
        {
            self.start_mount(idx, ctx);
        }
        if ctx.input(|i| i.key_pressed(Key::Space))
            && let Some(entry) = self.selected_entry()
        {
            if let Some(m) = &entry.mount {
                let (drive, iso) = (m.drive, m.iso.clone());
                if let Some(idx) = self.selected {
                    self.start_eject(idx, drive, iso, ctx);
                }
            } else if let Some(idx) = self.selected {
                self.start_mount(idx, ctx);
            }
        }
        if ctx.input(|i| i.key_pressed(Key::ArrowDown)) {
            let next = match current_pos {
                Some(p) => filtered[(p + 1).min(filtered.len() - 1)],
                None => filtered[0],
            };
            self.selected = Some(next);
            self.scroll_to_selected = true;
        }
        if ctx.input(|i| i.key_pressed(Key::ArrowUp)) {
            let prev = match current_pos {
                Some(p) => filtered[p.saturating_sub(1)],
                None => filtered[0],
            };
            self.selected = Some(prev);
            self.scroll_to_selected = true;
        }
        if ctx.input(|i| i.key_pressed(Key::Delete))
            && let Some(idx) = self.selected
        {
            self.remove_from_library(idx);
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) && !self.search.is_empty() {
            self.apply(Action::ClearSearch, ctx);
        }
    }

    fn handle_drop(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if !dropped.is_empty() {
            self.add_paths(dropped, ctx);
        }
    }

    fn update_animation(&mut self, ctx: &egui::Context) {
        let dt = ctx.input(|i| i.stable_dt).clamp(0.0, 0.05);
        let mounted = self
            .selected_entry()
            .map(|e| {
                e.is_mounted()
                    || matches!(self.busy.as_ref().map(|b| &b.kind), Some(BusyKind::Mount))
            })
            .unwrap_or(false);
        let target = if mounted { 2.9 } else { 0.0 };
        let k = (dt * 3.2).min(1.0);
        self.spin_speed += (target - self.spin_speed) * k;
        if self.spin_speed.abs() > 0.005 {
            self.angle = (self.angle + self.spin_speed * dt) % std::f32::consts::TAU;
        }
        if self.flash > 0.0 {
            self.flash = (self.flash - dt * 1.7).max(0.0);
        }
    }

    fn draw_background(&self, painter: &egui::Painter, rect: Rect) {
        let steps = 72;
        for i in 0..steps {
            let t = i as f32 / (steps - 1) as f32;
            let y0 = rect.top() + rect.height() * i as f32 / steps as f32;
            let y1 = rect.top() + rect.height() * (i + 1) as f32 / steps as f32;
            painter.rect_filled(
                Rect::from_min_max(pos2(rect.left(), y0), pos2(rect.right(), y1)),
                0,
                theme::mix(Palette::BG_TOP, Palette::BG, t),
            );
        }
        // Warm bias at the top of the chassis.
        for i in 0..8 {
            painter.circle_filled(
                pos2(rect.center().x, rect.top() - 120.0),
                520.0 - i as f32 * 46.0,
                theme::alpha(Palette::AMBER, 1),
            );
        }
        painter.rect_stroke(
            rect.shrink(0.5),
            CornerRadius::same(0),
            Stroke::new(1.0, Color32::from_white_alpha(7)),
            StrokeKind::Inside,
        );
    }

    fn draw_titlebar(&mut self, ui: &Ui, rect: Rect) {
        let painter = ui.painter();
        theme::hairline(
            painter,
            rect.left(),
            rect.right(),
            rect.bottom() - 0.5,
            Palette::LINE_SOFT,
        );

        theme::glow_dot(
            painter,
            pos2(rect.left() + 25.0, rect.center().y),
            3.6,
            Palette::AMBER,
            0.9,
        );
        theme::tracked(
            painter,
            pos2(rect.left() + 40.0, rect.top() + 13.0),
            "TRAY",
            theme::display(20.0),
            Palette::TEXT,
            2.2,
        );
        theme::tracked(
            painter,
            pos2(rect.left() + 41.0, rect.top() + 34.0),
            "DISC UTILITY",
            theme::mono(8.0),
            Palette::FAINT,
            1.6,
        );

        // Selected-disc readout, centered. Current mounts are counted
        // separately so selection and mount state cannot contradict each other.
        let mounted_count = self
            .entries
            .iter()
            .filter(|entry| entry.is_mounted())
            .count();
        let (left, right, tone) = if let Some(entry) = self.selected_entry() {
            if let Some(mounted) = &entry.mount {
                (
                    "SELECTED",
                    format!("{}  ·  {}", format_drive(mounted.drive), mounted.label),
                    Palette::AMBER,
                )
            } else if mounted_count > 0 {
                (
                    "SELECTED",
                    format!(
                        "{mounted_count} OTHER{} MOUNTED",
                        if mounted_count == 1 { "" } else { "S" }
                    ),
                    Palette::AMBER,
                )
            } else {
                ("SELECTED", "NOT MOUNTED".to_string(), Palette::FAINT)
            }
        } else if self.entries.is_empty() {
            ("EMPTY", "NO DISC".to_string(), Palette::FAINT)
        } else {
            ("EMPTY", "NO SELECTION".to_string(), Palette::FAINT)
        };
        let cx = rect.center().x;
        let readout_font = theme::mono(8.5);
        theme::tracked(
            painter,
            pos2(cx - 88.0, rect.center().y - 5.0),
            left,
            readout_font.clone(),
            Palette::FAINT,
            1.4,
        );
        let w = theme::tracked_width(painter, &right, &readout_font, 1.2);
        theme::tracked(
            painter,
            pos2(cx + 22.0, rect.center().y - 5.0),
            &right,
            readout_font,
            tone,
            1.2,
        );
        painter.circle_filled(pos2(cx + 10.0, rect.center().y - 1.0), 1.6, tone);
        theme::hairline(
            painter,
            cx - 150.0,
            cx - 96.0,
            rect.center().y - 1.0,
            Palette::LINE_SOFT,
        );
        theme::hairline(
            painter,
            cx + 22.0 + w + 10.0,
            cx + 170.0,
            rect.center().y - 1.0,
            Palette::LINE_SOFT,
        );

        // Window controls.
        let close_rect = Rect::from_min_size(
            pos2(rect.right() - 42.0, rect.top() + 12.0),
            vec2(30.0, 28.0),
        );
        let min_rect = Rect::from_min_size(
            pos2(rect.right() - 76.0, rect.top() + 12.0),
            vec2(30.0, 28.0),
        );
        if widgets::window_control(ui, min_rect, false)
            .on_hover_text("Minimize")
            .clicked()
        {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        if widgets::window_control(ui, close_rect, true)
            .on_hover_text("Close")
            .clicked()
        {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }

        // Drag anywhere else on the bar, double-click to maximize.
        let drag_rect = Rect::from_min_max(rect.min, pos2(rect.right() - 92.0, rect.bottom()));
        let resp = ui.interact(
            drag_rect,
            Id::unique("tray-title-drag"),
            Sense::click_and_drag(),
        );
        if resp.drag_started() || resp.dragged() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if resp.double_clicked() {
            let max = ui.ctx().input(|i| i.viewport().maximized).unwrap_or(false);
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
        }
    }

    fn draw_library(&mut self, ui: &mut Ui, rect: Rect) -> Option<Action> {
        let painter = ui.painter().clone();
        theme::panel(&painter, rect, Palette::PANEL, Palette::LINE_SOFT, 16);
        let inner = rect.shrink(14.0);
        let filtered = self.filtered();

        let mut action = None;
        theme::tracked(
            &painter,
            pos2(inner.left() + 2.0, inner.top() + 3.0),
            "LIBRARY",
            theme::mono(9.5),
            Palette::DIM,
            1.5,
        );
        let count = if self.search.trim().is_empty() {
            format!("{:02}", self.entries.len().min(99))
        } else {
            format!("{}/{}", filtered.len(), self.entries.len())
        };
        painter.text(
            pos2(inner.left() + 86.0, inner.top() + 2.0),
            Align2::LEFT_TOP,
            count,
            theme::mono(9.5),
            Palette::FAINT,
        );
        let plus_rect = Rect::from_min_size(
            pos2(inner.right() - 28.0, inner.top() - 3.0),
            vec2(26.0, 26.0),
        );
        let folder_rect = Rect::from_min_size(
            pos2(inner.right() - 60.0, inner.top() - 3.0),
            vec2(26.0, 26.0),
        );
        if widgets::icon_button(ui, plus_rect, "lib-add", Icon::Plus)
            .on_hover_text("Add disc")
            .clicked()
        {
            action = Some(Action::AddFiles);
        }
        if widgets::icon_button(ui, folder_rect, "lib-scan", Icon::Folder)
            .on_hover_text("Scan folder")
            .clicked()
        {
            action = Some(Action::ScanFolder);
        }

        // Search field.
        let search_rect = Rect::from_min_size(
            pos2(inner.left(), inner.top() + 28.0),
            vec2(inner.width(), 34.0),
        );
        painter.rect_filled(
            search_rect,
            CornerRadius::same(9),
            Color32::from_rgb(11, 13, 16),
        );
        painter.rect_stroke(
            search_rect,
            CornerRadius::same(9),
            Stroke::new(1.0, Palette::LINE_SOFT),
            StrokeKind::Inside,
        );
        theme::icon_search(
            &painter,
            pos2(search_rect.left() + 16.0, search_rect.center().y),
            14.0,
            if self.search_focus {
                Palette::AMBER
            } else {
                Palette::FAINT
            },
        );
        let edit_rect = Rect::from_min_max(
            pos2(search_rect.left() + 32.0, search_rect.top() + 7.0),
            pos2(search_rect.right() - 26.0, search_rect.bottom() - 7.0),
        );
        let resp = ui.put(
            edit_rect,
            egui::TextEdit::singleline(&mut self.search)
                .id(Id::unique("tray-search"))
                .frame(egui::Frame::NONE)
                .hint_text(
                    egui::RichText::new("Search discs")
                        .color(Palette::FAINT)
                        .font(theme::body(12.0)),
                )
                .font(theme::body(12.5))
                .text_color(Palette::TEXT)
                .align(Align2::LEFT_CENTER),
        );
        self.search_focus = resp.has_focus();
        if self.search_focus {
            painter.rect_stroke(
                search_rect,
                CornerRadius::same(9),
                Stroke::new(1.0, theme::alpha(Palette::AMBER, 95)),
                StrokeKind::Inside,
            );
        }
        if !self.search.is_empty() {
            let clear = Rect::from_center_size(
                pos2(search_rect.right() - 15.0, search_rect.center().y),
                vec2(20.0, 20.0),
            );
            if widgets::icon_button(ui, clear, "search-clear", Icon::None)
                .on_hover_text("Clear search")
                .clicked()
            {
                action = Some(Action::ClearSearch);
            }
            theme::icon_close(&painter, clear.center(), 8.0, Palette::FAINT);
        }

        // List.
        let list_top = search_rect.bottom() + 12.0;
        let list_bottom = inner.bottom() - 78.0;
        let list_rect = Rect::from_min_max(
            pos2(inner.left(), list_top),
            pos2(inner.right(), list_bottom),
        );
        if !filtered.is_empty()
            && self
                .selected
                .map(|s| !filtered.contains(&s))
                .unwrap_or(false)
        {
            self.selected = Some(filtered[0]);
        }

        if self.entries.is_empty() {
            self.draw_empty_library(ui, list_rect);
        } else if filtered.is_empty() {
            painter.text(
                list_rect.center(),
                Align2::CENTER_CENTER,
                "No matching discs",
                theme::body(12.5),
                Palette::FAINT,
            );
        } else {
            let mut clicked: Option<usize> = None;
            let mut double: Option<usize> = None;
            let mut menu_action: Option<Action> = None;
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(list_rect)
                    .layout(Layout::top_down(Align::Min)),
                |ui| {
                    ui.set_width(list_rect.width());
                    ui.spacing_mut().item_spacing.y = 8.0;
                    egui::ScrollArea::vertical()
                        .id_salt("tray-library-scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let scroll_flag = self.scroll_to_selected;
                            for &idx in &filtered {
                                let entry = &self.entries[idx];
                                let (row_rect, resp) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), 70.0),
                                    Sense::click(),
                                );
                                let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                                if resp.clicked() {
                                    clicked = Some(idx);
                                }
                                if resp.double_clicked() {
                                    double = Some(idx);
                                }
                                resp.context_menu(|ui| {
                                    let mounted = entry.is_mounted();
                                    if ui.button(if mounted { "Eject" } else { "Mount" }).clicked()
                                    {
                                        menu_action = Some(Action::ToggleMount(idx));
                                        ui.close();
                                    }
                                    if ui
                                        .button(if mounted { "Open drive" } else { "Reveal file" })
                                        .clicked()
                                    {
                                        menu_action = Some(if mounted {
                                            Action::OpenDrive(idx)
                                        } else {
                                            Action::Reveal(idx)
                                        });
                                        ui.close();
                                    }
                                    if ui.button("Copy source path").clicked() {
                                        menu_action = Some(Action::CopyPath(
                                            entry.source.to_string_lossy().to_string(),
                                        ));
                                        ui.close();
                                    }
                                    if !mounted {
                                        ui.separator();
                                        if ui.button("Remove from library").clicked() {
                                            menu_action = Some(Action::Remove(idx));
                                            ui.close();
                                        }
                                    }
                                });
                                let selected = self.selected == Some(idx);
                                self.draw_row(ui, row_rect, entry, selected, resp.hovered());
                                if selected && scroll_flag {
                                    ui.scroll_to_rect(row_rect, Some(Align::Center));
                                }
                            }
                        });
                },
            );
            self.scroll_to_selected = false;
            if let Some(a) = menu_action {
                action = Some(a);
            } else if let Some(idx) = clicked {
                action = Some(Action::Select(idx));
            }
            if let Some(idx) = double {
                action = Some(Action::ToggleMount(idx));
            }
        }

        // Collection readout, then the two add actions.
        if !self.entries.is_empty() {
            let total: u64 = self.entries.iter().map(|e| e.size()).sum();
            let mounted = self.entries.iter().filter(|e| e.is_mounted()).count();
            theme::hairline(
                &painter,
                inner.left(),
                inner.right(),
                inner.bottom() - 52.0,
                Palette::LINE_SOFT,
            );
            let summary = if self.search.trim().is_empty() {
                format!(
                    "{} DISCS   ·   {}   ·   {} MOUNTED",
                    self.entries.len(),
                    format::fmt_bytes(total),
                    mounted
                )
            } else {
                format!(
                    "{} / {} DISCS   ·   {}   ·   {} MOUNTED",
                    filtered.len(),
                    self.entries.len(),
                    format::fmt_bytes(total),
                    mounted
                )
            };
            theme::tracked(
                &painter,
                pos2(inner.left(), inner.bottom() - 69.0),
                &summary,
                theme::mono(8.0),
                Palette::FAINT,
                0.9,
            );
        }

        // Add / scan buttons.
        let btn_y = inner.bottom() - 36.0;
        let half = (inner.width() - 8.0) * 0.5;
        let add_rect = Rect::from_min_size(pos2(inner.left(), btn_y), vec2(half, 36.0));
        let scan_rect =
            Rect::from_min_size(pos2(inner.left() + half + 8.0, btn_y), vec2(half, 36.0));
        if widgets::button(
            ui,
            add_rect,
            "Add disc",
            ButtonKind::Ghost,
            Icon::Plus,
            true,
        )
        .clicked()
        {
            action = Some(Action::AddFiles);
        }
        if widgets::button(
            ui,
            scan_rect,
            "Scan folder",
            ButtonKind::Ghost,
            Icon::Folder,
            true,
        )
        .clicked()
        {
            action = Some(Action::ScanFolder);
        }
        action
    }

    fn draw_empty_library(&self, ui: &Ui, list_rect: Rect) {
        let p = ui.painter();
        let r = Rect::from_min_max(
            pos2(list_rect.left(), list_rect.top() + 8.0),
            pos2(list_rect.right(), list_rect.bottom() - 8.0),
        );
        p.rect_filled(r, CornerRadius::same(12), Color32::from_rgb(11, 13, 16));
        p.rect_stroke(
            r,
            CornerRadius::same(12),
            Stroke::new(1.0, Palette::LINE_SOFT),
            StrokeKind::Inside,
        );
        // dashed inner frame
        dashed_rect(p, r.shrink(9.0), 7.0, 5.0, Color32::from_white_alpha(16));
        let c = r.center();
        widgets::mini_disc(p, pos2(c.x, c.y - 46.0), 24.0, false, false);
        p.text(
            pos2(c.x, c.y + 2.0),
            Align2::CENTER_CENTER,
            "Drop a disc image",
            theme::semibold(14.5),
            Palette::TEXT,
        );
        p.text(
            pos2(c.x, c.y + 24.0),
            Align2::CENTER_CENTER,
            "or use Add disc below",
            theme::body(11.5),
            Palette::DIM,
        );
        theme::tracked_centered(
            p,
            c.x,
            c.y + 52.0,
            "ISO · BIN/CUE · IMG · CCD · MDF · NRG",
            theme::mono(8.0),
            Palette::DIM,
            0.8,
        );
    }

    fn draw_row(&self, ui: &Ui, rect: Rect, entry: &Entry, selected: bool, hovered: bool) {
        let p = ui.painter();
        let fill = if selected {
            Color32::from_rgb(26, 29, 35)
        } else if hovered {
            Color32::from_rgb(21, 24, 29)
        } else {
            Color32::from_rgb(18, 21, 25)
        };
        p.rect_filled(rect, CornerRadius::same(11), fill);
        p.rect_stroke(
            rect,
            CornerRadius::same(11),
            Stroke::new(
                1.0,
                if selected {
                    theme::alpha(Palette::AMBER, 70)
                } else {
                    Palette::LINE_SOFT
                },
            ),
            StrokeKind::Inside,
        );
        if selected {
            p.rect_filled(
                Rect::from_min_size(
                    pos2(rect.left() + 1.0, rect.center().y - 15.0),
                    vec2(3.0, 30.0),
                ),
                CornerRadius::same(2),
                Palette::AMBER,
            );
        } else if entry.is_mounted() {
            p.rect_filled(
                Rect::from_min_size(
                    pos2(rect.left() + 1.0, rect.center().y - 11.0),
                    vec2(2.0, 22.0),
                ),
                CornerRadius::same(1),
                theme::alpha(Palette::AMBER, 120),
            );
        }

        widgets::mini_disc(
            p,
            pos2(rect.left() + 34.0, rect.center().y),
            17.0,
            entry.is_mounted(),
            selected,
        );

        let text_left = rect.left() + 60.0;
        let compact_row = rect.width() < 310.0;
        let right_w = if compact_row { 46.0 } else { 58.0 };
        let max_w = rect.width() - 60.0 - right_w - 14.0;
        let title_font = theme::semibold(if compact_row { 12.0 } else { 12.5 });
        let title = theme::ellipsize(p, &entry.display_title(), &title_font, max_w);
        p.text(
            pos2(text_left, rect.center().y - 17.0),
            Align2::LEFT_CENTER,
            title,
            title_font,
            if entry.error.is_some() {
                Palette::DIM
            } else {
                Palette::TEXT
            },
        );
        let meta = if let Some(err) = &entry.error {
            format!("UNREADABLE · {}", err.lines().next().unwrap_or(""))
        } else {
            format!("{}  ·  {}", entry.format(), format::fmt_bytes(entry.size()))
        };
        let meta_font = theme::mono(9.0);
        let meta = theme::ellipsize(p, &meta, &meta_font, max_w);
        p.text(
            pos2(text_left, rect.center().y + 4.0),
            Align2::LEFT_CENTER,
            meta,
            meta_font,
            if entry.error.is_some() {
                Palette::RED
            } else {
                Palette::DIM
            },
        );

        if let Some(m) = &entry.mount {
            let drive = format_drive(m.drive);
            p.text(
                pos2(rect.right() - 14.0, rect.center().y - 9.0),
                Align2::RIGHT_CENTER,
                drive,
                theme::mono(12.0),
                Palette::AMBER,
            );
            let state_font = theme::mono(7.5);
            theme::tracked(
                p,
                pos2(
                    rect.right() - 14.0 - theme::tracked_width(p, "MOUNTED", &state_font, 0.9),
                    rect.center().y + 10.0,
                ),
                "MOUNTED",
                state_font,
                Palette::DIM,
                0.9,
            );
        } else {
            let badge = if entry.error.is_some() {
                "ERR".to_string()
            } else {
                entry
                    .disc_number_badge()
                    .unwrap_or_else(|| entry.format_short())
            };
            p.text(
                pos2(rect.right() - 14.0, rect.center().y - 9.0),
                Align2::RIGHT_CENTER,
                badge,
                theme::mono(10.5),
                if entry.error.is_some() {
                    Palette::RED
                } else {
                    Palette::DIM
                },
            );
            let state_font = theme::mono(7.5);
            theme::tracked(
                p,
                pos2(
                    rect.right() - 14.0 - theme::tracked_width(p, "READY", &state_font, 0.9),
                    rect.center().y + 10.0,
                ),
                "READY",
                state_font,
                Palette::DIM,
                0.9,
            );
        }
    }

    fn draw_stage(&mut self, ui: &mut Ui, rect: Rect) -> Option<Action> {
        let painter = ui.painter();
        theme::panel(painter, rect, Palette::STAGE, Palette::LINE_SOFT, 16);
        theme::dot_grid(
            painter,
            rect.shrink(1.0),
            22.0,
            Color32::from_white_alpha(5),
        );
        let inner = rect.shrink(20.0);

        let mut action = None;
        let selected = self.selected.and_then(|i| self.entries.get(i));

        // Header row.
        let label = if let Some(entry) = selected {
            if entry.is_mounted() {
                "IN THE TRAY"
            } else {
                "SELECTED DISC"
            }
        } else if self.entries.is_empty() {
            "EMPTY DECK"
        } else {
            "NO SELECTION"
        };
        theme::tracked(
            painter,
            pos2(inner.left() + 2.0, inner.top() + 2.0),
            label,
            theme::mono(9.0),
            Palette::DIM,
            1.5,
        );
        if let Some(entry) = selected {
            let chip_font = theme::mono(8.5);
            let chip_text = entry.format();
            let w = theme::tracked_width(painter, &chip_text, &chip_font, 0.9) + 14.0;
            let chip_rect =
                Rect::from_min_size(pos2(inner.right() - w, inner.top() - 2.0), vec2(w, 18.0));
            widgets::tag(ui, chip_rect, &chip_text, Palette::AMBER);
            if let Some(m) = &entry.mount {
                let txt = format!("MOUNTED {}", format_drive(m.drive));
                let w2 = theme::tracked_width(painter, &txt, &chip_font, 0.9) + 14.0;
                let r2 = Rect::from_min_size(
                    pos2(chip_rect.left() - w2 - 6.0, inner.top() - 2.0),
                    vec2(w2, 18.0),
                );
                widgets::tag(ui, r2, &txt, Palette::GREEN);
            }
        }

        if let Some(entry) = selected {
            let disc_r = ((inner.width() - 120.0) * 0.5)
                .min(180.0)
                .min(inner.height() * 0.275)
                .max(96.0);
            let disc_c = pos2(inner.center().x, inner.top() + 42.0 + disc_r);

            // Ghost disc number behind the platter.
            if let Some(tag) = entry.disc_tag()
                && let Some(num) = tag.split_whitespace().last()
                && num.chars().all(|c| c.is_ascii_digit())
            {
                let n = format!("{:0>2}", num);
                painter.text(
                    pos2(inner.left() - 6.0, disc_c.y - disc_r * 0.55),
                    Align2::LEFT_TOP,
                    n,
                    theme::display(124.0),
                    Color32::from_white_alpha(5),
                );
            }

            let disc_rect = Rect::from_center_size(disc_c, Vec2::splat(disc_r * 2.0 + 26.0));
            let resp = ui
                .interact(disc_rect, Id::unique("tray-disc"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            if resp.clicked()
                && let Some(idx) = self.selected
            {
                action = Some(Action::ToggleMount(idx));
            }
            let progress = self.busy.as_ref().and_then(|b| {
                if same_path(&b.source, &entry.source) && matches!(b.kind, BusyKind::Mount) {
                    if b.total > 0 {
                        Some(b.done as f32 / b.total as f32)
                    } else {
                        Some(0.0)
                    }
                } else {
                    None
                }
            });
            disc::paint(
                painter,
                &disc::DiscPaint {
                    center: disc_c,
                    radius: disc_r,
                    volume: &entry.volume(),
                    tag: &entry.tag(),
                    mounted: entry.is_mounted(),
                    angle: self.angle,
                    hover: if resp.hovered() { 1.0 } else { 0.0 },
                    progress,
                },
            );

            if entry.is_mounted() {
                let a = self.angle;
                painter.circle_filled(
                    pos2(
                        disc_c.x + a.cos() * disc_r * 1.02,
                        disc_c.y + a.sin() * disc_r * 1.02,
                    ),
                    1.8,
                    theme::alpha(Palette::GREEN, 170),
                );
            }

            // Title block.
            let title_y = disc_c.y + disc_r + 28.0;
            let title = entry.display_title();
            let title_font = theme::display(if inner.width() < 480.0 { 23.0 } else { 27.0 });
            let title = theme::ellipsize(painter, &title, &title_font, inner.width() - 30.0);
            painter.text(
                pos2(inner.center().x, title_y),
                Align2::CENTER_TOP,
                title,
                title_font,
                Palette::TEXT,
            );
            let sub = format!(
                "{}  ·  {}  ·  {}  ·  {}",
                entry.volume(),
                entry.tag(),
                entry.mode(),
                format::fmt_bytes(entry.size())
            );
            let sub = theme::ellipsize(painter, &sub, &theme::mono(9.5), inner.width() - 30.0);
            theme::tracked_centered(
                painter,
                inner.center().x,
                title_y + 39.0,
                &sub,
                theme::mono(9.5),
                Palette::DIM,
                0.85,
            );

            if let Some(err) = &entry.error {
                let err = theme::ellipsize(painter, err, &theme::body(10.5), inner.width() - 40.0);
                painter.text(
                    pos2(inner.center().x, title_y + 57.0),
                    Align2::CENTER_TOP,
                    err,
                    theme::body(10.5),
                    Palette::RED,
                );
            }

            // Actions.
            let btn_y = title_y + 69.0;
            let primary_w = 224.0;
            let secondary_w = 128.0;
            let total = primary_w + 10.0 + secondary_w;
            let left = inner.center().x - total * 0.5;
            let primary_rect = Rect::from_min_size(pos2(left, btn_y), vec2(primary_w, 48.0));
            let secondary_rect = Rect::from_min_size(
                pos2(left + primary_w + 10.0, btn_y),
                vec2(secondary_w, 48.0),
            );

            let any_busy = self.busy.is_some();
            let busy = self
                .busy
                .as_ref()
                .filter(|busy| same_path(&busy.source, &entry.source));
            let (primary_label, primary_icon, enabled) = if let Some(busy) = busy {
                let label = match busy.kind {
                    BusyKind::Eject => "Ejecting…".to_string(),
                    BusyKind::Mount => {
                        if busy.total > 0 && busy.done < busy.total {
                            format!(
                                "Preparing {:>3.0}%",
                                (busy.done as f32 / busy.total as f32) * 100.0
                            )
                        } else {
                            "Mounting…".to_string()
                        }
                    }
                };
                (label, Icon::Disc, false)
            } else if any_busy {
                ("Working…".to_string(), Icon::Disc, false)
            } else if entry.is_mounted() {
                ("Eject".to_string(), Icon::Eject, true)
            } else if entry.error.is_some() {
                ("Unavailable".to_string(), Icon::Disc, false)
            } else {
                ("Mount disc".to_string(), Icon::Disc, true)
            };
            if widgets::button(
                ui,
                primary_rect,
                &primary_label,
                ButtonKind::Primary,
                primary_icon,
                enabled,
            )
            .clicked()
                && let Some(idx) = self.selected
            {
                action = Some(Action::ToggleMount(idx));
            }

            let (sec_label, sec_icon) = if entry.is_mounted() {
                ("Open", Icon::ArrowOut)
            } else {
                ("Reveal", Icon::Folder)
            };
            if widgets::button(
                ui,
                secondary_rect,
                sec_label,
                ButtonKind::Ghost,
                sec_icon,
                busy.is_none(),
            )
            .clicked()
                && let Some(idx) = self.selected
            {
                action = Some(if entry.is_mounted() {
                    Action::OpenDrive(idx)
                } else {
                    Action::Reveal(idx)
                });
            }

            let hint_y = btn_y + 58.0;
            let key_w = 40.0;
            let key_rect =
                Rect::from_min_size(pos2(inner.center().x - 58.0, hint_y), vec2(key_w, 18.0));
            painter.rect_filled(key_rect, CornerRadius::same(4), Palette::PANEL_HI);
            painter.rect_stroke(
                key_rect,
                CornerRadius::same(4),
                Stroke::new(1.0, Palette::LINE_SOFT),
                StrokeKind::Inside,
            );
            let busy_elsewhere = any_busy && busy.is_none();
            painter.text(
                key_rect.center(),
                Align2::CENTER_CENTER,
                if any_busy { "BUSY" } else { "ENTER" },
                theme::mono(8.0),
                Palette::FAINT,
            );
            painter.text(
                pos2(key_rect.right() + 7.0, key_rect.center().y),
                Align2::LEFT_CENTER,
                if any_busy {
                    if busy_elsewhere {
                        "another disc is working"
                    } else {
                        "working on this disc"
                    }
                } else if entry.is_mounted() {
                    "to eject"
                } else {
                    "to mount"
                },
                theme::body(10.0),
                Palette::FAINT,
            );

            // Tray slot detail near the bottom.
            let slot_y = inner.bottom() - 6.0;
            draw_slot(
                painter,
                inner,
                slot_y,
                entry.is_mounted(),
                self.busy.is_some(),
            );
        } else {
            let c = inner.center();
            let r = 120.0;
            painter.circle_filled(c, r, Color32::from_rgb(11, 13, 16));
            painter.circle_stroke(c, r, Stroke::new(1.2, Palette::LINE));
            painter.circle_stroke(c, r * 0.72, Stroke::new(0.8, Color32::from_white_alpha(18)));
            painter.circle_stroke(c, r * 0.45, Stroke::new(0.8, Color32::from_white_alpha(14)));
            painter.circle_filled(c, r * 0.12, Palette::BG);
            painter.circle_stroke(c, r * 0.12, Stroke::new(1.0, Palette::LINE_SOFT));
            theme::arc_stroke(
                painter,
                c,
                r,
                -std::f32::consts::PI / 2.0 - 0.03,
                -std::f32::consts::PI / 2.0 + 0.03,
                Stroke::new(2.4, theme::alpha(Palette::AMBER, 130)),
                4,
            );
            let (title, subtitle) = if self.entries.is_empty() {
                ("The deck is empty", "Add a disc to begin.")
            } else {
                (
                    "No disc selected",
                    "Pick a disc from the library, or drop one anywhere.",
                )
            };
            painter.text(
                pos2(c.x, c.y + r + 30.0),
                Align2::CENTER_TOP,
                title,
                theme::display(24.0),
                Palette::TEXT,
            );
            painter.text(
                pos2(c.x, c.y + r + 62.0),
                Align2::CENTER_TOP,
                subtitle,
                theme::body(11.5),
                Palette::DIM,
            );
            draw_slot(painter, inner, inner.bottom() - 6.0, false, false);
        }
        action
    }

    fn draw_details(&self, ui: &Ui, rect: Rect) -> Option<Action> {
        let painter = ui.painter();
        theme::panel(painter, rect, Palette::PANEL, Palette::LINE_SOFT, 16);
        let inner = rect.shrink(14.0);
        let mut action = None;

        theme::tracked(
            painter,
            pos2(inner.left() + 2.0, inner.top() + 3.0),
            "DISC DATA",
            theme::mono(9.5),
            Palette::DIM,
            1.5,
        );
        let ro = "READ ONLY";
        let ro_font = theme::mono(8.0);
        let w = theme::tracked_width(painter, ro, &ro_font, 1.0) + 12.0;
        widgets::tag(
            ui,
            Rect::from_min_size(pos2(inner.right() - w, inner.top() - 2.0), vec2(w, 16.0)),
            ro,
            Palette::FAINT,
        );

        let Some(entry) = self.selected_entry() else {
            let c = pos2(inner.center().x, inner.center().y - 28.0);
            widgets::mini_disc(painter, c, 34.0, false, false);
            theme::tracked_centered(
                painter,
                inner.center().x,
                c.y + 54.0,
                "NO DISC DATA",
                theme::mono(9.0),
                Palette::FAINT,
                1.4,
            );
            painter.text(
                pos2(inner.center().x, c.y + 74.0),
                Align2::CENTER_TOP,
                "Add or select a disc to inspect",
                theme::body(11.0),
                Palette::DIM,
            );
            painter.text(
                pos2(inner.center().x, c.y + 92.0),
                Align2::CENTER_TOP,
                "volume, sectors, and root files.",
                theme::body(11.0),
                Palette::DIM,
            );
            return None;
        };

        // Drive hero: a framed mount-point slot.
        let hero_y = inner.top() + 42.0;
        theme::tracked(
            painter,
            pos2(inner.left() + 2.0, hero_y - 21.0),
            "MOUNT POINT",
            theme::mono(8.0),
            Palette::DIM,
            1.0,
        );
        let slot = Rect::from_min_size(pos2(inner.left() - 5.0, hero_y - 5.0), vec2(70.0, 54.0));
        if entry.is_mounted() {
            painter.rect_filled(slot, CornerRadius::same(9), theme::alpha(Palette::AMBER, 8));
            painter.rect_stroke(
                slot,
                CornerRadius::same(9),
                Stroke::new(1.0, theme::alpha(Palette::AMBER, 55)),
                StrokeKind::Inside,
            );
        } else {
            painter.rect_stroke(
                slot,
                CornerRadius::same(9),
                Stroke::new(1.0, Palette::LINE_SOFT),
                StrokeKind::Inside,
            );
        }
        let status_y = slot.bottom() + 13.0;
        if let Some(m) = &entry.mount {
            let font = theme::display(38.0);
            let galley = painter.layout_no_wrap(format_drive(m.drive), font, Palette::AMBER_HI);
            painter.galley(
                pos2(
                    slot.center().x - galley.size().x * 0.5,
                    slot.center().y - galley.size().y * 0.5 + 5.0,
                ),
                galley,
                Palette::AMBER_HI,
            );
            theme::glow_dot(
                painter,
                pos2(inner.left() + 7.0, status_y + 5.5),
                2.4,
                Palette::GREEN,
                0.8,
            );
            theme::tracked(
                painter,
                pos2(inner.left() + 17.0, status_y),
                &format!("MOUNTED  ·  {}", m.method.to_uppercase()),
                theme::mono(8.5),
                Palette::GREEN,
                1.0,
            );
            let since = format::fmt_age(m.since);
            painter.text(
                pos2(inner.right(), status_y),
                Align2::RIGHT_TOP,
                since,
                theme::mono(8.5),
                Palette::DIM,
            );
        } else {
            painter.text(
                slot.center(),
                Align2::CENTER_CENTER,
                "—",
                theme::display(26.0),
                Palette::FAINT,
            );
            theme::tracked(
                painter,
                pos2(inner.left() + 3.0, status_y),
                "NOT IN THE TRAY",
                theme::mono(8.0),
                Palette::DIM,
                1.0,
            );
        }
        theme::hairline(
            painter,
            inner.left(),
            inner.right(),
            hero_y + 90.0,
            Palette::LINE_SOFT,
        );

        // Serial plate.
        let mut y = hero_y + 102.0;
        let row = |label: &str, value: String, tone: Color32, y: f32, painter: &egui::Painter| {
            theme::tracked(
                painter,
                pos2(inner.left(), y),
                label,
                theme::mono(8.0),
                Palette::DIM,
                1.0,
            );
            let value_font = theme::mono(10.5);
            let v = theme::ellipsize(painter, &value, &value_font, inner.width() - 100.0);
            painter.text(
                pos2(inner.right(), y - 1.0),
                Align2::RIGHT_TOP,
                v,
                value_font,
                tone,
            );
        };

        row("VOLUME", entry.volume(), Palette::TEXT, y, painter);
        y += 26.0;
        row("FORMAT", entry.format(), Palette::TEXT, y, painter);
        y += 26.0;
        row("SECTOR", entry.mode(), Palette::DIM, y, painter);
        y += 26.0;
        row(
            "TRACKS",
            entry
                .resolved
                .as_ref()
                .map(|r| r.track_count.to_string())
                .unwrap_or_else(|| "—".into()),
            Palette::DIM,
            y,
            painter,
        );
        y += 26.0;
        row(
            "DISC SIZE",
            format::fmt_bytes(entry.size()),
            Palette::TEXT,
            y,
            painter,
        );
        y += 26.0;
        let fs = entry
            .meta()
            .map(|m| {
                if m.is_udf {
                    "UDF".to_string()
                } else {
                    "ISO 9660".to_string()
                }
            })
            .unwrap_or_else(|| "—".into());
        row("FILESYSTEM", fs, Palette::DIM, y, painter);
        y += 26.0;
        let cache = if entry.needs_conversion() {
            ("CONVERTED", Palette::AMBER)
        } else {
            ("DIRECT", Palette::GREEN)
        };
        row("CACHE", cache.0.into(), cache.1, y, painter);
        y += 26.0;
        let last = entry
            .last_mounted
            .or_else(|| entry.mount.as_ref().map(|m| m.since))
            .map(format::fmt_age)
            .unwrap_or_else(|| "—".into());
        row("LAST MOUNT", last, Palette::DIM, y, painter);

        if inner.height() > 610.0 {
            y += 26.0;
            row(
                "SECTORS",
                format::fmt_count(entry.sectors()),
                Palette::DIM,
                y,
                painter,
            );
            y += 26.0;
            let boot = entry
                .meta()
                .map(|m| if m.bootable { "YES" } else { "NO" })
                .unwrap_or("—");
            row("BOOTABLE", boot.into(), Palette::DIM, y, painter);
            y += 26.0;
            row(
                "MOUNT COUNT",
                entry.mount_count.to_string(),
                Palette::DIM,
                y,
                painter,
            );
        }

        y += 34.0;
        theme::hairline(
            painter,
            inner.left(),
            inner.right(),
            y - 14.0,
            Palette::LINE_SOFT,
        );
        theme::tracked(
            painter,
            pos2(inner.left(), y),
            "ROOT",
            theme::mono(8.0),
            Palette::DIM,
            1.0,
        );
        let dirs: &[String] = entry
            .meta()
            .map(|meta| meta.root_dirs.as_slice())
            .unwrap_or(&[]);
        let files: &[String] = entry
            .meta()
            .map(|meta| meta.root_files.as_slice())
            .unwrap_or(&[]);
        let total = entry.meta().map(|meta| meta.root_entry_count).unwrap_or(0);
        let count_text = format!("{total} ITEMS");
        painter.text(
            pos2(inner.right(), y - 1.0),
            Align2::RIGHT_TOP,
            count_text,
            theme::mono(8.0),
            Palette::DIM,
        );
        y += 18.0;
        if dirs.is_empty() && files.is_empty() {
            painter.text(
                pos2(inner.left(), y),
                Align2::LEFT_TOP,
                "No directory listing available.",
                theme::body(10.0),
                Palette::FAINT,
            );
        } else {
            let mut chips: Vec<(String, bool)> = Vec::new();
            for d in dirs.iter().take(4) {
                chips.push((format!("{d}/"), true));
            }
            for f in files.iter().take(8) {
                chips.push((f.clone(), false));
            }
            let max_chips = 9;
            let mut shown = 0;
            let mut cx = inner.left();
            let mut cy = y;
            let row_h = 20.0;
            let chip_font = theme::mono(8.5);
            for (name, is_dir) in chips {
                if shown >= max_chips {
                    break;
                }
                let name = theme::ellipsize(painter, &name, &chip_font, 96.0);
                let w = theme::tracked_width(painter, &name, &chip_font, 0.0) + 12.0;
                if cx + w > inner.right() {
                    cx = inner.left();
                    cy += row_h + 4.0;
                }
                let cr = Rect::from_min_size(pos2(cx, cy), vec2(w, row_h));
                painter.rect_filled(
                    cr,
                    CornerRadius::same(4),
                    if is_dir {
                        theme::alpha(Palette::AMBER, 18)
                    } else {
                        Palette::PANEL_HI
                    },
                );
                painter.text(
                    cr.center(),
                    Align2::CENTER_CENTER,
                    name,
                    chip_font.clone(),
                    if is_dir { Palette::AMBER } else { Palette::DIM },
                );
                cx += w + 5.0;
                shown += 1;
            }
            if total as usize > shown {
                let extra = format!("+{}", total as usize - shown);
                let w = theme::tracked_width(painter, &extra, &chip_font, 0.0) + 12.0;
                if cx + w > inner.right() {
                    cx = inner.left();
                    cy += row_h + 4.0;
                }
                let cr = Rect::from_min_size(pos2(cx, cy), vec2(w, row_h));
                painter.rect_filled(cr, CornerRadius::same(4), Palette::PANEL_HI);
                painter.text(
                    cr.center(),
                    Align2::CENTER_CENTER,
                    extra,
                    chip_font,
                    Palette::DIM,
                );
            }
        }

        // Path plate at the bottom.
        let path_y = inner.bottom() - 53.0;
        theme::hairline(
            painter,
            inner.left(),
            inner.right(),
            path_y - 12.0,
            Palette::LINE_SOFT,
        );
        theme::tracked(
            painter,
            pos2(inner.left(), path_y),
            "SOURCE",
            theme::mono(8.0),
            Palette::DIM,
            1.0,
        );
        let full_path = entry.source.to_string_lossy().to_string();
        let display_path = entry
            .source
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| full_path.clone());
        let path_font = theme::mono(8.5);
        let line1 = theme::ellipsize(painter, &display_path, &path_font, inner.width());
        painter.text(
            pos2(inner.left(), path_y + 13.0),
            Align2::LEFT_TOP,
            line1,
            path_font,
            Palette::DIM,
        );
        let copy_rect = Rect::from_min_size(
            pos2(inner.right() - 74.0, inner.bottom() - 22.0),
            vec2(74.0, 20.0),
        );
        if widgets::button(
            ui,
            copy_rect,
            "Copy path",
            ButtonKind::Quiet,
            Icon::None,
            true,
        )
        .clicked()
        {
            action = Some(Action::CopyPath(full_path));
        }

        action
    }

    fn draw_status(&self, ui: &Ui, rect: Rect) {
        let painter = ui.painter();
        theme::hairline(
            painter,
            rect.left() + 2.0,
            rect.right() - 2.0,
            rect.top(),
            Palette::LINE_SOFT,
        );
        let cy = rect.center().y;
        let busy = self.busy.is_some();
        let mounted = self.entries.iter().filter(|e| e.is_mounted()).count();
        let (tone, text) = if let Some(busy) = &self.busy {
            let t = if busy.total > 0 && busy.done < busy.total {
                format!(
                    "WORKING  ·  {:.0}%",
                    (busy.done as f32 / busy.total as f32) * 100.0
                )
            } else {
                "WORKING".to_string()
            };
            (Palette::AMBER, t)
        } else if mounted > 0 {
            (
                Palette::AMBER,
                format!(
                    "MOUNTED  ·  {mounted} DISC{}",
                    if mounted == 1 { "" } else { "S" }
                ),
            )
        } else {
            (Palette::GREEN, "READY".to_string())
        };
        theme::glow_dot(
            painter,
            pos2(rect.left() + 18.0, cy),
            2.2,
            tone,
            if busy { 0.9 } else { 0.6 },
        );
        let status_font = theme::mono(8.5);
        theme::tracked(
            painter,
            pos2(rect.left() + 28.0, cy - 4.5),
            &text,
            status_font,
            tone,
            1.0,
        );

        let hints = "DOUBLE-CLICK TO MOUNT   ·   SPACE TO EJECT   ·   CTRL+O TO ADD";
        let hint_font = theme::mono(9.0);
        let hw = theme::tracked_width(painter, hints, &hint_font, 0.7);
        theme::tracked(
            painter,
            pos2(rect.center().x - hw * 0.5, cy - 4.3),
            hints,
            hint_font,
            Palette::DIM,
            0.7,
        );

        let cache = format!("CACHE  {}", format::fmt_bytes(self.cache_bytes));
        let cache_font = theme::mono(8.0);
        let cw = theme::tracked_width(painter, &cache, &cache_font, 1.0);
        theme::tracked(
            painter,
            pos2(rect.right() - cw - 46.0, cy - 3.8),
            &cache,
            cache_font,
            Palette::FAINT,
            1.0,
        );
        painter.text(
            pos2(rect.right() - 2.0, cy),
            Align2::RIGHT_CENTER,
            "v0.1",
            theme::mono(8.0),
            Palette::FAINT,
        );
    }

    fn draw_toast(&self, ui: &Ui, full: Rect) {
        let Some(toast) = &self.toast else {
            return;
        };
        let elapsed = toast.at.elapsed().as_secs_f32();
        if elapsed > 7.0 {
            return;
        }
        let fade = if elapsed < 0.25 {
            elapsed / 0.25
        } else if elapsed > 5.6 {
            ((7.0 - elapsed) / 1.4).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let tone = match toast.kind {
            ToastKind::Success => Palette::GREEN,
            ToastKind::Error => Palette::RED,
            ToastKind::Info => Palette::AMBER,
        };
        let painter = ui.painter();
        let font = theme::body(11.5);
        let max_w = (full.width() - 120.0).min(560.0);
        let galley = painter.layout(
            toast.text.clone(),
            font.clone(),
            theme::alpha(Palette::TEXT, (255.0 * fade) as u8),
            max_w,
        );
        let pad = vec2(18.0, 11.0);
        let icon_w = 18.0;
        let size = vec2(
            galley.size().x + pad.x * 2.0 + icon_w,
            galley.size().y + pad.y * 2.0,
        );
        let center = pos2(
            full.center().x,
            full.bottom() - STATUS_H - 18.0 - size.y * 0.5,
        );
        let r = Rect::from_center_size(center, size);
        painter.rect_filled(
            r,
            CornerRadius::same(10),
            theme::alpha(Color32::from_rgb(24, 27, 32), (245.0 * fade) as u8),
        );
        painter.rect_stroke(
            r,
            CornerRadius::same(10),
            Stroke::new(1.0, theme::alpha(tone, (80.0 * fade) as u8)),
            StrokeKind::Inside,
        );
        painter.circle_filled(
            pos2(r.left() + pad.x + 3.0, r.center().y),
            3.0,
            theme::alpha(tone, (255.0 * fade) as u8),
        );
        painter.galley(
            pos2(r.left() + pad.x + icon_w, r.top() + pad.y),
            galley,
            Palette::TEXT,
        );
    }

    fn draw_resize_grip(&self, ui: &Ui, full: Rect) {
        let grip = Rect::from_min_size(
            pos2(full.right() - 22.0, full.bottom() - 22.0),
            vec2(22.0, 22.0),
        );
        let resp = ui
            .interact(grip, Id::unique("tray-resize"), Sense::drag())
            .on_hover_text("Drag to resize");
        let p = ui.painter();
        for i in 0..4 {
            let o = i as f32 * 4.0;
            p.line_segment(
                [
                    pos2(grip.right() - 3.0 - o, grip.bottom() - 3.0),
                    pos2(grip.right() - 3.0, grip.bottom() - 3.0 - o),
                ],
                Stroke::new(
                    1.0,
                    if resp.hovered() {
                        Palette::DIM
                    } else {
                        Palette::FAINT
                    },
                ),
            );
        }
        if resp.drag_started() {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::BeginResize(
                    egui::ResizeDirection::SouthEast,
                ));
        }
    }

    fn draw_drop_overlay(&self, ui: &Ui, full: Rect) {
        let hovering = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
        if !hovering {
            return;
        }
        let p = ui.painter();
        p.rect_filled(full, CornerRadius::same(0), Color32::from_black_alpha(150));
        let r = full.shrink(26.0);
        p.rect_filled(r, CornerRadius::same(16), theme::alpha(Palette::PANEL, 235));
        p.rect_stroke(
            r,
            CornerRadius::same(16),
            Stroke::new(1.2, Palette::AMBER),
            StrokeKind::Inside,
        );
        dashed_rect(
            p,
            r.shrink(10.0),
            9.0,
            7.0,
            theme::alpha(Palette::AMBER, 70),
        );
        let c = r.center();
        widgets::mini_disc(p, pos2(c.x, c.y - 44.0), 28.0, false, true);
        p.text(
            pos2(c.x, c.y + 2.0),
            Align2::CENTER_CENTER,
            "DROP TO ADD DISC",
            theme::display(26.0),
            Palette::TEXT,
        );
        theme::tracked_centered(
            p,
            c.x,
            c.y + 34.0,
            "ISO · BIN/CUE · IMG · CCD · MDF/MDS · NRG",
            theme::mono(8.5),
            Palette::DIM,
            1.2,
        );
    }

    fn screenshot_tick(&mut self, ctx: &egui::Context) {
        if self.screenshot.is_none() {
            return;
        }
        self.screenshot_frame += 1;
        if self.screenshot_frame < 46 {
            ctx.request_repaint();
            return;
        }
        if let Some(path) = self.screenshot.take() {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::remove_file(&path);
            let ctx2 = ctx.clone();
            ctx.request_screenshot(move |image| {
                if let Err(err) = image::save_buffer(
                    &path,
                    image.as_raw(),
                    image.width() as u32,
                    image.height() as u32,
                    image::ColorType::Rgba8,
                ) {
                    eprintln!("failed to save screenshot {}: {err}", path.display());
                }
                ctx2.send_viewport_cmd(egui::ViewportCommand::Close);
            });
        }
    }
}

impl eframe::App for TrayApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.031, 0.035, 0.043, 1.0]
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.handle_events(&ctx);
        self.handle_drop(&ctx);
        self.handle_keyboard(&ctx);
        self.update_animation(&ctx);

        let full = ui.max_rect();
        {
            let painter = ui.painter();
            self.draw_background(painter, full);
        }

        let title_rect = Rect::from_min_size(full.min, vec2(full.width(), TITLE_H));
        self.draw_titlebar(ui, title_rect);

        let status_rect = Rect::from_min_max(pos2(full.left(), full.bottom() - STATUS_H), full.max);
        let body = Rect::from_min_max(
            pos2(full.left() + 16.0, title_rect.bottom() + 10.0),
            pos2(full.right() - 16.0, status_rect.top() - 10.0),
        );
        let compact = body.width() < 1200.0;
        let left_w = if compact { 300.0 } else { 328.0 };
        let right_w = if compact { 272.0 } else { 300.0 };
        let left_rect = Rect::from_min_size(body.min, vec2(left_w, body.height()));
        let right_rect = Rect::from_min_size(
            pos2(body.right() - right_w, body.top()),
            vec2(right_w, body.height()),
        );
        let stage_rect = Rect::from_min_max(
            pos2(left_rect.right() + GAP, body.top()),
            pos2(right_rect.left() - GAP, body.bottom()),
        );

        let mut action = self.draw_library(ui, left_rect);
        if action.is_none() {
            action = self.draw_stage(ui, stage_rect);
        }
        if action.is_none() {
            action = self.draw_details(ui, right_rect);
        }
        self.draw_status(ui, status_rect);
        self.draw_toast(ui, full);
        self.draw_resize_grip(ui, full);
        self.draw_drop_overlay(ui, full);
        self.screenshot_tick(&ctx);

        if let Some(action) = action {
            self.apply(action, &ctx);
        }

        if self.busy.is_some()
            || self.spin_speed.abs() > 0.01
            || self.toast.is_some()
            || self.flash > 0.0
            || self.screenshot.is_some()
        {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
    }
}

fn format_drive(letter: char) -> String {
    format!("{}:", letter.to_ascii_uppercase())
}

fn app_icon() -> Option<std::sync::Arc<egui::IconData>> {
    let bytes = include_bytes!("../../assets/tray-256.png");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = img.dimensions();
    Some(std::sync::Arc::new(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    }))
}

fn dashed_line(p: &egui::Painter, a: Pos2, b: Pos2, dash: f32, gap: f32, stroke: Stroke) {
    let len = (b - a).length();
    if len <= 0.0 {
        return;
    }
    let dir = (b - a) / len;
    let mut t = 0.0;
    while t < len {
        let end = (t + dash).min(len);
        p.line_segment([a + dir * t, a + dir * end], stroke);
        t += dash + gap;
    }
}

fn dashed_rect(p: &egui::Painter, r: Rect, dash: f32, gap: f32, color: Color32) {
    let stroke = Stroke::new(1.0, color);
    dashed_line(
        p,
        pos2(r.left(), r.top()),
        pos2(r.right(), r.top()),
        dash,
        gap,
        stroke,
    );
    dashed_line(
        p,
        pos2(r.right(), r.top()),
        pos2(r.right(), r.bottom()),
        dash,
        gap,
        stroke,
    );
    dashed_line(
        p,
        pos2(r.right(), r.bottom()),
        pos2(r.left(), r.bottom()),
        dash,
        gap,
        stroke,
    );
    dashed_line(
        p,
        pos2(r.left(), r.bottom()),
        pos2(r.left(), r.top()),
        dash,
        gap,
        stroke,
    );
}

fn draw_slot(p: &egui::Painter, inner: Rect, y: f32, mounted: bool, busy: bool) {
    let left = inner.left() + 4.0;
    let right = inner.right() - 4.0;
    theme::hairline(p, left, right, y, Palette::LINE_SOFT);
    // Machined ticks.
    let mut x = left + 18.0;
    while x < right - 18.0 {
        p.line_segment(
            [pos2(x, y - 2.0), pos2(x, y + 2.0)],
            Stroke::new(0.7, Color32::from_white_alpha(9)),
        );
        x += 26.0;
    }
    let cx = inner.center().x;
    let slot = Rect::from_center_size(pos2(cx, y), vec2(104.0, 5.0));
    p.rect_filled(slot, CornerRadius::same(2), Color32::from_rgb(7, 8, 10));
    p.rect_stroke(
        slot,
        CornerRadius::same(2),
        Stroke::new(
            1.0,
            if mounted {
                Palette::AMBER
            } else {
                Palette::LINE
            },
        ),
        StrokeKind::Inside,
    );
    if mounted || busy {
        let glow = if busy { 0.5 } else { 0.9 };
        theme::glow_dot(p, pos2(left + 5.0, y), 1.8, Palette::AMBER, glow);
    } else {
        p.circle_filled(pos2(left + 5.0, y), 1.8, Palette::FAINT);
    }
    let slot_font = theme::mono(8.0);
    theme::tracked(
        p,
        pos2(left + 13.0, y - 14.0),
        "SLOT 01",
        slot_font.clone(),
        Palette::DIM,
        1.0,
    );
    let right_text = if busy {
        "TRANSPORT ACTIVE"
    } else if mounted {
        "DISC ENGAGED"
    } else {
        "READY FOR MEDIA"
    };
    let w = theme::tracked_width(p, right_text, &slot_font, 1.0);
    theme::tracked(
        p,
        pos2(right - w, y - 14.0),
        right_text,
        slot_font,
        if mounted || busy {
            Palette::AMBER
        } else {
            Palette::DIM
        },
        1.0,
    );
}

fn load_entries() -> (Vec<Entry>, u64) {
    let lib = Library::load();
    let store = MountStore::load();
    let mut entries: Vec<Entry> = Vec::new();

    #[cfg(windows)]
    let drives = mount::cdrom_drives();
    #[cfg(not(windows))]
    let drives: Vec<()> = Vec::new();

    let drive_media = |letter: char| -> bool {
        #[cfg(windows)]
        {
            drives.iter().any(|d| d.letter == letter && d.has_media)
        }
        #[cfg(not(windows))]
        {
            let _ = letter;
            false
        }
    };

    for d in &lib.discs {
        let resolved = detect::resolve(&d.path);
        let (resolved, error) = match resolved {
            Ok(r) => (Some(r), None),
            Err(e) => (None, Some(format!("{e:#}"))),
        };
        entries.push(Entry {
            source: d.path.clone(),
            resolved,
            error,
            last_mounted: d.last_mounted,
            mount_count: d.mount_count,
            mount: None,
            in_library: true,
        });
    }

    // Include mounts that were created by the CLI but are not in the library.
    for rec in &store.mounts {
        if entries.iter().any(|e| same_path(&e.source, &rec.source)) {
            continue;
        }
        if !drive_media(rec.drive.chars().next().unwrap_or('?')) {
            continue;
        }
        let resolved = detect::resolve(&rec.source).ok();
        entries.push(Entry {
            source: rec.source.clone(),
            resolved,
            error: None,
            last_mounted: Some(rec.mounted_at),
            mount_count: 1,
            mount: None,
            in_library: false,
        });
    }

    // Attach mount state.
    let mut stale = Vec::new();
    for rec in &store.mounts {
        let Some(letter) = rec.drive.chars().next() else {
            continue;
        };
        let valid = drive_media(letter);
        let label_ok = mount_label_matches(letter, &rec.volume_label);
        if !valid || !label_ok {
            stale.push(rec.drive.clone());
            continue;
        }
        if let Some(entry) = entries
            .iter_mut()
            .find(|e| same_path(&e.source, &rec.source))
        {
            entry.mount = Some(MountedUi {
                drive: letter,
                method: rec.method.clone(),
                label: rec.volume_label.clone(),
                since: rec.mounted_at,
                iso: rec.iso.clone(),
            });
        }
    }
    if !stale.is_empty() {
        let mut store2 = MountStore::load();
        for d in stale {
            store2.remove_drive(&d);
        }
        let _ = store2.save();
    }

    entries.sort_by(|a, b| {
        a.title()
            .to_lowercase()
            .cmp(&b.title().to_lowercase())
            .then(a.source.cmp(&b.source))
    });
    (entries, convert::cache_stats().1)
}

fn mount_label_matches(letter: char, expected: &str) -> bool {
    #[cfg(windows)]
    {
        match mount::volume_label(letter) {
            Some(actual) => actual.eq_ignore_ascii_case(expected) || expected.is_empty(),
            None => false,
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (letter, expected);
        false
    }
}

fn collect_images(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    if depth > 5 {
        return;
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                collect_images(&p, depth + 1, out);
            } else if crate::core::model::is_primary_image(&p) {
                out.push(p);
            }
        }
    }
}

fn spawn_worker(ctx: egui::Context) -> (Sender<Job>, Receiver<Event>) {
    let (job_tx, job_rx) = mpsc::channel::<Job>();
    let (evt_tx, evt_rx) = mpsc::channel::<Event>();
    std::thread::spawn(move || {
        while let Ok(job) = job_rx.recv() {
            let tx = evt_tx.clone();
            let ctx = ctx.clone();
            match job {
                Job::Mount { source, resolved } => {
                    let res = (|| -> Result<Event> {
                        let iso = convert::ensure_iso(&resolved, &mut |done, total| {
                            let _ = tx.send(Event::Progress {
                                source: source.clone(),
                                done,
                                total,
                            });
                            ctx.request_repaint();
                        })?;
                        #[cfg(windows)]
                        {
                            let mounted = mount::mount_iso(&iso.iso)?;
                            let label = resolved.volume_label();
                            Ok(Event::Mounted {
                                source: source.clone(),
                                drive: mounted.drive,
                                method: mounted.method.label().to_string(),
                                iso: iso.iso,
                                converted: iso.converted,
                                volume_label: label,
                                title: resolved.title(),
                            })
                        }
                        #[cfg(not(windows))]
                        {
                            let _ = iso;
                            anyhow::bail!("mounting is only implemented on Windows")
                        }
                    })();
                    let ev = match res {
                        Ok(ev) => ev,
                        Err(e) => Event::Failed {
                            message: format!("{e:#}"),
                        },
                    };
                    let _ = tx.send(ev);
                }
                Job::Eject { source, drive, iso } => {
                    #[cfg(windows)]
                    {
                        let res = mount::eject_drive(drive, Some(&iso));
                        let ev = match res {
                            Ok(method) => Event::Ejected {
                                source,
                                drive,
                                method,
                            },
                            Err(e) => Event::Failed {
                                message: format!("{e:#}"),
                            },
                        };
                        let _ = tx.send(ev);
                    }
                    #[cfg(not(windows))]
                    {
                        let _ = (source, drive, iso);
                    }
                }
            }
            ctx.request_repaint();
        }
    });
    (job_tx, evt_rx)
}
