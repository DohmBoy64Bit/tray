//! The platter: a procedurally drawn compact disc.

use crate::gui::theme::{self, Palette};
use eframe::egui::{Color32, Painter, Pos2, Stroke, pos2, vec2};
use std::f32::consts::{PI, TAU};

pub struct DiscPaint<'a> {
    pub center: Pos2,
    pub radius: f32,
    pub volume: &'a str,
    pub tag: &'a str,
    pub mounted: bool,
    pub angle: f32,
    pub hover: f32,
    pub progress: Option<f32>,
}

pub fn paint(painter: &Painter, d: &DiscPaint<'_>) {
    let hover = d.hover.clamp(0.0, 1.0);
    let r = d.radius * (1.0 + hover * 0.006);
    let c = d.center;
    let dim = if d.mounted { 1.0 } else { 0.35 };

    // Warm instrument glow behind a loaded disc. Kept tight so the platter
    // still reads as an object rather than a lamp.
    for i in 0..10 {
        let t = i as f32 / 9.0;
        let rr = r * (1.40 - t * 0.38);
        let a = (t.powi(2) * 5.5 * dim + 1.0) as u8;
        painter.circle_filled(c, rr, theme::alpha(Palette::amber, a));
    }
    if d.mounted {
        painter.circle_stroke(
            c,
            r + 4.0,
            Stroke::new(1.0, theme::alpha(Palette::amber, 32)),
        );
    }

    // Ground shadow.
    for i in 0..5 {
        painter.circle_filled(
            c + vec2(0.0, 9.0 + i as f32 * 2.0),
            r * (1.0 - i as f32 * 0.008) + 1.0,
            Color32::from_black_alpha((16 - i * 3).max(0) as u8),
        );
    }

    // Disc body: a dark metal platter with a soft radial falloff.
    let outer = Color32::from_rgb(23, 27, 32);
    let mid = Color32::from_rgb(50, 56, 64);
    let steps = 56;
    for i in 0..steps {
        let t = i as f32 / (steps - 1) as f32;
        let rr = r * (1.0 - t * 0.64);
        let col = theme::mix(outer, mid, (t * 1.35).min(1.0));
        painter.circle_filled(c, rr, col);
    }

    // Machined grooves.
    for i in 0..84 {
        let t = i as f32 / 83.0;
        let rr = r * (0.30 + t * 0.685);
        let a = if i % 9 == 0 { 15 } else { 7 + (i % 4) as u8 * 2 };
        let col = if i % 9 == 0 {
            theme::alpha(Palette::amber, a)
        } else {
            Color32::from_white_alpha(a)
        };
        painter.circle_stroke(c, rr, Stroke::new(0.55, col));
    }

    // Fine radial grain, tinted into a smooth conic diffraction sheen.
    let base = if d.mounted { d.angle } else { 0.72 };
    for i in 0..200 {
        let a = (i as f32 / 200.0) * TAU;
        let rel = (a - base).rem_euclid(TAU);
        let w_cyan = window(rel, 0.10, 0.92);
        let w_violet = window(rel, 1.02, 1.78);
        let w_amber = window(rel, 2.05, 2.72);
        let w_white = window(rel, 5.72, 6.08);
        let mut col = Color32::WHITE;
        let mut alpha = 2.0;
        if w_cyan > 0.0 {
            col = theme::mix(col, Palette::cyan, w_cyan * 0.85);
            alpha += 6.0 * w_cyan;
        }
        if w_violet > 0.0 {
            col = theme::mix(col, Palette::violet, w_violet * 0.8);
            alpha += 5.0 * w_violet;
        }
        if w_amber > 0.0 {
            col = theme::mix(col, Palette::amber, w_amber * 0.75);
            alpha += 5.5 * w_amber;
        }
        if w_white > 0.0 {
            alpha += 6.0 * w_white;
        }
        let (s, co) = a.sin_cos();
        painter.line_segment(
            [
                pos2(c.x + co * r * 0.31, c.y + s * r * 0.31),
                pos2(c.x + co * r * 0.985, c.y + s * r * 0.985),
            ],
            Stroke::new(0.75, theme::alpha(col, alpha as u8)),
        );
    }

    // A few dust-sized imperfections catch the light.
    let mut seed = 0x9E37_79B9u32;
    for _ in 0..90 {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let rr = r * (0.33 + ((seed >> 8) & 0xffff) as f32 / 65535.0 * 0.65);
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let aa = ((seed >> 8) & 0xffff) as f32 / 65535.0 * TAU;
        painter.circle_filled(
            pos2(c.x + aa.cos() * rr, c.y + aa.sin() * rr),
            0.55,
            Color32::from_white_alpha(9),
        );
    }

    // Rim.
    painter.circle_stroke(c, r, Stroke::new(1.3, Color32::from_rgb(104, 112, 126)));
    painter.circle_stroke(
        c,
        r - 1.5,
        Stroke::new(1.0, Color32::from_white_alpha(26)),
    );
    painter.circle_stroke(c, r * 0.985, Stroke::new(1.0, Color32::from_black_alpha(120)));

    // A physical index mark makes the spin legible.
    let mark = if d.mounted { d.angle } else { -1.35 };
    let (ms, mc) = mark.sin_cos();
    painter.line_segment(
        [
            pos2(c.x + mc * r * 0.905, c.y + ms * r * 0.905),
            pos2(c.x + mc * (r - 0.5), c.y + ms * (r - 0.5)),
        ],
        Stroke::new(2.2, Palette::amber),
    );
    painter.circle_filled(
        pos2(c.x + mc * r * 0.905, c.y + ms * r * 0.905),
        2.0,
        Palette::amber,
    );

    // Printed ring text, kept still so it stays readable while spinning.
    let vol = theme::ellipsize(
        painter,
        d.volume,
        &theme::mono(9.0),
        r * 0.62,
    );
    theme::tracked_centered(
        painter,
        c.x,
        c.y - r * 0.545,
        &vol,
        theme::mono(9.0),
        Color32::from_white_alpha(if d.mounted { 120 } else { 80 }),
        1.15,
    );
    let tag = theme::ellipsize(painter, d.tag, &theme::mono(8.0), r * 0.45);
    theme::tracked_centered(
        painter,
        c.x,
        c.y + r * 0.50,
        &tag,
        theme::mono(8.0),
        theme::alpha(Palette::amber, if d.mounted { 190 } else { 100 }),
        1.35,
    );

    // Hub.
    painter.circle_filled(c, r * 0.285, Color32::from_rgb(10, 11, 14));
    painter.circle_stroke(
        c,
        r * 0.285,
        Stroke::new(1.0, Color32::from_rgb(62, 69, 79)),
    );
    painter.circle_stroke(
        c,
        r * 0.263,
        Stroke::new(0.8, Color32::from_white_alpha(12)),
    );
    for i in 0..3 {
        let a = i as f32 * TAU / 3.0 + 0.4;
        let (s, co) = a.sin_cos();
        painter.line_segment(
            [
                pos2(c.x + co * r * 0.205, c.y + s * r * 0.205),
                pos2(c.x + co * r * 0.25, c.y + s * r * 0.25),
            ],
            Stroke::new(1.0, Color32::from_white_alpha(30)),
        );
    }

    // Spindle hole.
    painter.circle_filled(c, r * 0.093, Color32::from_rgb(4, 5, 6));
    painter.circle_stroke(
        c,
        r * 0.093,
        Stroke::new(1.0, Color32::from_rgb(72, 79, 90)),
    );
    painter.circle_filled(c, r * 0.045, Color32::from_rgb(8, 9, 11));

    // Tiny etched marks above and below the spindle.
    theme::tracked_centered(
        painter,
        c.x,
        c.y - r * 0.185,
        "CD-ROM",
        theme::mono(6.4),
        Color32::from_white_alpha(48),
        1.1,
    );
    theme::tracked_centered(
        painter,
        c.x,
        c.y + r * 0.115,
        "TRAY",
        theme::mono(7.0),
        theme::alpha(Palette::amber, 95),
        1.5,
    );

    // Busy / conversion progress on the rim.
    if let Some(p) = d.progress {
        let p = p.clamp(0.0, 1.0);
        painter.circle_stroke(
            c,
            r + 12.0,
            Stroke::new(2.0, Color32::from_white_alpha(12)),
        );
        theme::arc_stroke(
            painter,
            c,
            r + 12.0,
            -PI / 2.0,
            -PI / 2.0 + TAU * p,
            Stroke::new(2.4, Palette::amber),
            96,
        );
        let a = -PI / 2.0 + TAU * p;
        let end = pos2(c.x + a.cos() * (r + 12.0), c.y + a.sin() * (r + 12.0));
        painter.circle_filled(end, 5.0, theme::alpha(Palette::amber, 45));
        painter.circle_filled(end, 2.0, Palette::amber_hi);
    }
}

fn window(rel: f32, start: f32, end: f32) -> f32 {
    if rel <= start || rel >= end {
        return 0.0;
    }
    let t = (rel - start) / (end - start);
    (t * PI).sin().powi(2)
}
