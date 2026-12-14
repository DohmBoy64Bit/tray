//! TRAY's visual language: graphite chassis, warm amber instrument light,
//! engraved labels, and a physical disc platter.

use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, FontId, Painter, Pos2, Rect, Stroke,
    StrokeKind, pos2, vec2,
};
use std::sync::Arc;

pub struct Palette;

impl Palette {
    pub const BG: Color32 = Color32::from_rgb(8, 9, 11);
    pub const BG_TOP: Color32 = Color32::from_rgb(14, 15, 18);
    pub const PANEL: Color32 = Color32::from_rgb(16, 18, 21);
    pub const PANEL_HI: Color32 = Color32::from_rgb(22, 25, 29);
    pub const PANEL_ROW: Color32 = Color32::from_rgb(20, 23, 27);
    pub const STAGE: Color32 = Color32::from_rgb(12, 14, 17);
    pub const LINE: Color32 = Color32::from_rgb(38, 42, 49);
    pub const LINE_SOFT: Color32 = Color32::from_rgb(28, 31, 37);
    pub const TEXT: Color32 = Color32::from_rgb(233, 231, 226);
    pub const DIM: Color32 = Color32::from_rgb(139, 144, 153);
    pub const FAINT: Color32 = Color32::from_rgb(91, 96, 105);
    pub const AMBER: Color32 = Color32::from_rgb(245, 166, 35);
    pub const AMBER_HI: Color32 = Color32::from_rgb(255, 201, 112);
    pub const AMBER_DEEP: Color32 = Color32::from_rgb(190, 118, 18);
    pub const GREEN: Color32 = Color32::from_rgb(111, 227, 193);
    pub const RED: Color32 = Color32::from_rgb(255, 104, 104);
    pub const VIOLET: Color32 = Color32::from_rgb(198, 146, 255);
    pub const CYAN: Color32 = Color32::from_rgb(104, 213, 227);
}

pub fn alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgb(
        (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t) as u8,
        (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t) as u8,
        (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t) as u8,
    )
}

pub fn body(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("Body".into()))
}
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("Semibold".into()))
}
pub fn display(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("Display".into()))
}
pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("Mono".into()))
}

fn font_bytes(name: &str) -> Option<Vec<u8>> {
    let dir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("C:\\Windows"))
        .join("Fonts");
    std::fs::read(dir.join(name)).ok()
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let fonts_to_add: [(&str, &[&str]); 5] = [
        ("body", &["segoeui.ttf"]),
        ("semibold", &["seguisb.ttf", "segoeui.ttf"]),
        ("bold", &["segoeuib.ttf", "seguisb.ttf", "segoeui.ttf"]),
        (
            "display",
            &["bahnschrift.ttf", "seguisb.ttf", "segoeui.ttf"],
        ),
        ("mono", &["CascadiaMono.ttf", "consola.ttf"]),
    ];
    for (key, files) in fonts_to_add {
        for file in files {
            if let Some(bytes) = font_bytes(file) {
                fonts
                    .font_data
                    .insert(key.to_string(), Arc::new(FontData::from_owned(bytes)));
                break;
            }
        }
    }

    let has = |k: &str, fonts: &FontDefinitions| fonts.font_data.contains_key(k);
    let pick = |fonts: &FontDefinitions, list: &[&str]| -> Vec<String> {
        list.iter()
            .filter(|k| has(k, fonts))
            .map(|k| k.to_string())
            .collect()
    };

    let body_list = pick(&fonts, &["body", "semibold", "display"]);
    let semibold_list = pick(&fonts, &["semibold", "bold", "body", "display"]);
    let bold_list = pick(&fonts, &["bold", "semibold", "body", "display"]);
    let display_list = pick(&fonts, &["display", "semibold", "bold", "body"]);
    let mono_list = pick(&fonts, &["mono", "body", "display"]);
    let has_body = !body_list.is_empty();
    let has_mono = !mono_list.is_empty();

    if has_body {
        fonts
            .families
            .insert(FontFamily::Name("Body".into()), body_list);
    }
    if !semibold_list.is_empty() {
        fonts
            .families
            .insert(FontFamily::Name("Semibold".into()), semibold_list);
    }
    if !bold_list.is_empty() {
        fonts
            .families
            .insert(FontFamily::Name("Bold".into()), bold_list);
    }
    if !display_list.is_empty() {
        fonts
            .families
            .insert(FontFamily::Name("Display".into()), display_list);
    }
    if has_mono {
        fonts
            .families
            .insert(FontFamily::Name("Mono".into()), mono_list);
    }

    // Make our fonts the default for normal egui widgets too.
    if has_body {
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "body".into());
    }
    if has_mono {
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "mono".into());
    }

    ctx.set_fonts(fonts);
}

pub fn configure_style(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Dark);
    let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.override_text_color = Some(Palette::TEXT);
    style.visuals.panel_fill = Palette::BG;
    style.visuals.window_fill = Palette::PANEL;
    style.visuals.extreme_bg_color = Palette::BG;
    style.visuals.faint_bg_color = Palette::PANEL_HI;
    style.visuals.selection.bg_fill = alpha(Palette::AMBER, 48);
    style.visuals.selection.stroke = Stroke::new(1.0, Palette::AMBER);
    style.visuals.hyperlink_color = Palette::AMBER;
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, Palette::TEXT);
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, Palette::DIM);
    style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, Palette::TEXT);
    style.visuals.widgets.active.fg_stroke = Stroke::new(1.0, Palette::AMBER);
    style.visuals.text_edit_bg_color = Some(Palette::BG);
    style.visuals.window_stroke = Stroke::new(1.0, Palette::LINE);
    style.visuals.window_corner_radius = egui::CornerRadius::same(10);
    style.visuals.menu_corner_radius = egui::CornerRadius::same(10);
    style.visuals.widgets.inactive.bg_fill = Palette::PANEL;
    style.visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    style.visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, Palette::DIM);
    style.visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(6);
    style.visuals.widgets.hovered.bg_fill = Palette::PANEL_HI;
    style.visuals.widgets.hovered.weak_bg_fill = Palette::PANEL_HI;
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, Palette::LINE);
    style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, Palette::TEXT);
    style.visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(6);
    style.visuals.widgets.active.bg_fill = Palette::PANEL_HI;
    style.visuals.widgets.active.weak_bg_fill = alpha(Palette::AMBER, 30);
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.0, alpha(Palette::AMBER, 90));
    style.visuals.widgets.active.fg_stroke = Stroke::new(1.0, Palette::AMBER);
    style.visuals.widgets.active.corner_radius = egui::CornerRadius::same(6);
    style.spacing.item_spacing = vec2(8.0, 8.0);
    style.spacing.menu_margin = egui::Margin::same(8);
    style.spacing.button_padding = vec2(10.0, 6.0);
    style.spacing.scroll.bar_width = 3.0;
    style.spacing.scroll.floating = false;
    style.spacing.scroll.bar_inner_margin = 4.0;
    style.spacing.scroll.bar_outer_margin = 2.0;
    style.animation_time = 0.18;
    style.interaction.selectable_labels = false;
    style.text_styles.insert(
        egui::TextStyle::Body,
        FontId::new(13.5, FontFamily::Name("Body".into())),
    );
    style.text_styles.insert(
        egui::TextStyle::Button,
        FontId::new(12.5, FontFamily::Name("Semibold".into())),
    );
    style.text_styles.insert(
        egui::TextStyle::Small,
        FontId::new(11.0, FontFamily::Name("Body".into())),
    );
    style.text_styles.insert(
        egui::TextStyle::Monospace,
        FontId::new(12.5, FontFamily::Name("Mono".into())),
    );
    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style);
}

pub fn panel(painter: &Painter, rect: Rect, fill: Color32, border: Color32, radius: u8) {
    // A hairline of depth under the panel, not a blurry drop shadow.
    painter.rect_filled(
        Rect::from_min_max(rect.min + vec2(0.0, 2.0), rect.max + vec2(0.0, 2.0)),
        egui::CornerRadius::same(radius),
        Color32::from_black_alpha(45),
    );
    painter.rect_filled(rect, egui::CornerRadius::same(radius), fill);
    painter.rect_stroke(
        rect,
        egui::CornerRadius::same(radius),
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    let r = radius as f32;
    painter.line_segment(
        [
            pos2(rect.left() + r, rect.top() + 1.0),
            pos2(rect.right() - r, rect.top() + 1.0),
        ],
        Stroke::new(1.0, Color32::from_white_alpha(8)),
    );
}

pub fn dot_grid(painter: &Painter, rect: Rect, spacing: f32, color: Color32) {
    let p = painter.with_clip_rect(rect);
    let mut y = rect.top() + spacing;
    while y < rect.bottom() {
        let mut x = rect.left() + spacing;
        while x < rect.right() {
            p.circle_filled(pos2(x, y), 0.65, color);
            x += spacing;
        }
        y += spacing;
    }
}

pub fn tracked_width(painter: &Painter, text: &str, font: &FontId, tracking: f32) -> f32 {
    let mut w = 0.0;
    let mut n = 0usize;
    for ch in text.chars() {
        let galley = painter.layout_no_wrap(ch.to_string(), font.clone(), Color32::WHITE);
        w += galley.size().x;
        n += 1;
    }
    if n > 1 {
        w += tracking * (n - 1) as f32;
    }
    w
}

pub fn tracked(
    painter: &Painter,
    pos: Pos2,
    text: &str,
    font: FontId,
    color: Color32,
    tracking: f32,
) -> f32 {
    let mut x = pos.x;
    for ch in text.chars() {
        let galley = painter.layout_no_wrap(ch.to_string(), font.clone(), color);
        painter.galley(pos2(x, pos.y), galley.clone(), color);
        x += galley.size().x + tracking;
    }
    x - pos.x
}

pub fn tracked_centered(
    painter: &Painter,
    center_x: f32,
    y: f32,
    text: &str,
    font: FontId,
    color: Color32,
    tracking: f32,
) -> f32 {
    let w = tracked_width(painter, text, &font, tracking);
    tracked(
        painter,
        pos2(center_x - w * 0.5, y),
        text,
        font,
        color,
        tracking,
    );
    w
}

pub fn ellipsize(painter: &Painter, text: &str, font: &FontId, max_width: f32) -> String {
    let width = painter
        .layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE)
        .size()
        .x;
    if width <= max_width {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        let mut s: String = chars[..mid].iter().collect();
        s.push('…');
        let w = painter
            .layout_no_wrap(s, font.clone(), Color32::WHITE)
            .size()
            .x;
        if w <= max_width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut s: String = chars[..lo].iter().collect();
    s.push('…');
    s
}

pub fn glow_dot(painter: &Painter, center: Pos2, radius: f32, color: Color32, strength: f32) {
    let s = strength.clamp(0.0, 1.0);
    painter.circle_filled(center, radius * 4.2, alpha(color, (5.0 * s) as u8));
    painter.circle_filled(center, radius * 2.6, alpha(color, (12.0 * s) as u8));
    painter.circle_filled(center, radius * 1.7, alpha(color, (28.0 * s) as u8));
    painter.circle_filled(center, radius, color);
}

pub fn hairline(painter: &Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    painter.line_segment([pos2(x0, y), pos2(x1, y)], Stroke::new(1.0, color));
}

pub fn icon_plus(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let s = size * 0.5;
    let stroke = Stroke::new(1.4, color);
    painter.line_segment(
        [pos2(center.x - s, center.y), pos2(center.x + s, center.y)],
        stroke,
    );
    painter.line_segment(
        [pos2(center.x, center.y - s), pos2(center.x, center.y + s)],
        stroke,
    );
}

pub fn icon_search(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    painter.circle_stroke(
        center - vec2(1.0, 1.0),
        size * 0.36,
        Stroke::new(1.3, color),
    );
    painter.line_segment(
        [
            center + vec2(size * 0.13, size * 0.13),
            center + vec2(size * 0.36, size * 0.36),
        ],
        Stroke::new(1.4, color),
    );
}

pub fn icon_folder(painter: &Painter, rect: Rect, color: Color32) {
    let r = Rect::from_center_size(
        rect.center(),
        vec2(rect.width() * 0.82, rect.height() * 0.62),
    );
    let tab = Rect::from_min_size(r.min - vec2(0.0, 2.0), vec2(r.width() * 0.42, 3.0));
    painter.rect_stroke(
        tab,
        egui::CornerRadius::same(1),
        Stroke::new(1.2, color),
        StrokeKind::Inside,
    );
    painter.rect_stroke(
        r,
        egui::CornerRadius::same(2),
        Stroke::new(1.2, color),
        StrokeKind::Inside,
    );
}

pub fn icon_close(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let s = size * 0.5;
    let stroke = Stroke::new(1.3, color);
    painter.line_segment(
        [
            pos2(center.x - s, center.y - s),
            pos2(center.x + s, center.y + s),
        ],
        stroke,
    );
    painter.line_segment(
        [
            pos2(center.x + s, center.y - s),
            pos2(center.x - s, center.y + s),
        ],
        stroke,
    );
}

pub fn icon_minus(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let s = size * 0.5;
    painter.line_segment(
        [pos2(center.x - s, center.y), pos2(center.x + s, center.y)],
        Stroke::new(1.3, color),
    );
}

pub fn icon_eject(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let w = size * 0.42;
    let h = size * 0.30;
    let y = center.y + 1.0;
    painter.add(egui::Shape::convex_polygon(
        vec![
            pos2(center.x, y - h),
            pos2(center.x - w, y + h * 0.45),
            pos2(center.x + w, y + h * 0.45),
        ],
        color,
        Stroke::NONE,
    ));
    painter.line_segment(
        [
            pos2(center.x - w, y + h * 0.95),
            pos2(center.x + w, y + h * 0.95),
        ],
        Stroke::new(1.4, color),
    );
}

pub fn icon_arrow_out(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let s = size * 0.34;
    let stroke = Stroke::new(1.3, color);
    painter.line_segment(
        [
            pos2(center.x - s, center.y + s),
            pos2(center.x + s, center.y - s),
        ],
        stroke,
    );
    painter.line_segment(
        [
            pos2(center.x + s * 0.1, center.y - s),
            pos2(center.x + s, center.y - s),
        ],
        stroke,
    );
    painter.line_segment(
        [
            pos2(center.x + s, center.y - s * 0.1),
            pos2(center.x + s, center.y - s),
        ],
        stroke,
    );
}

pub fn arc_stroke(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    a0: f32,
    a1: f32,
    stroke: Stroke,
    segments: usize,
) {
    let segments = segments.max(1);
    let mut points = Vec::with_capacity(segments + 1);
    for i in 0..=segments {
        let t = i as f32 / segments as f32;
        let a = a0 + (a1 - a0) * t;
        points.push(pos2(
            center.x + a.cos() * radius,
            center.y + a.sin() * radius,
        ));
    }
    painter.add(egui::Shape::line(points, stroke));
}
