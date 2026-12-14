use crate::gui::theme::{self, Palette};
use eframe::egui::{
    Align2, Color32, CornerRadius, Id, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2,
    vec2,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    None,
    Disc,
    Eject,
    Plus,
    Folder,
    ArrowOut,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Ghost,
    Quiet,
}

fn paint_icon(painter: &eframe::egui::Painter, icon: Icon, center: Pos2, color: Color32) {
    match icon {
        Icon::None => {}
        Icon::Disc => {
            painter.circle_stroke(center, 6.2, Stroke::new(1.3, color));
            painter.circle_stroke(center, 2.0, Stroke::new(1.1, color));
        }
        Icon::Eject => theme::icon_eject(painter, center, 15.0, color),
        Icon::Plus => theme::icon_plus(painter, center, 12.0, color),
        Icon::Folder => theme::icon_folder(
            painter,
            Rect::from_center_size(center, vec2(16.0, 16.0)),
            color,
        ),
        Icon::ArrowOut => theme::icon_arrow_out(painter, center, 15.0, color),
    }
}

pub fn button(
    ui: &Ui,
    rect: Rect,
    label: &str,
    kind: ButtonKind,
    icon: Icon,
    enabled: bool,
) -> Response {
    let id = Id::unique(("tray-button", label, rect.min.x as i32, rect.min.y as i32));
    let resp = ui.interact(rect, id, Sense::click());
    let hover = enabled && resp.hovered();
    let down = enabled && resp.is_pointer_button_down_on();
    let painter = ui.painter();
    let radius = CornerRadius::same(11);

    match kind {
        ButtonKind::Primary => {
            let fill = if !enabled {
                Palette::PANEL_HI
            } else if down {
                Palette::AMBER_DEEP
            } else if hover {
                Palette::AMBER_HI
            } else {
                Palette::AMBER
            };
            if hover && enabled {
                for i in 0..4 {
                    painter.rect_filled(
                        rect.expand(2.0 + i as f32 * 2.5),
                        CornerRadius::same(11 + i),
                        theme::alpha(Palette::AMBER, 12 - i * 2),
                    );
                }
            }
            painter.rect_filled(rect, radius, fill);
            painter.rect_stroke(
                rect,
                radius,
                Stroke::new(
                    1.0,
                    if enabled {
                        Color32::from_white_alpha(55)
                    } else {
                        Palette::LINE
                    },
                ),
                StrokeKind::Inside,
            );
            painter.line_segment(
                [
                    pos2(rect.left() + 11.0, rect.top() + 1.0),
                    pos2(rect.right() - 11.0, rect.top() + 1.0),
                ],
                Stroke::new(1.0, Color32::from_white_alpha(70)),
            );
        }
        ButtonKind::Ghost => {
            let fill = if down {
                Palette::PANEL_ROW
            } else if hover {
                Palette::PANEL_HI
            } else {
                Color32::TRANSPARENT
            };
            painter.rect_filled(rect, radius, fill);
            painter.rect_stroke(
                rect,
                radius,
                Stroke::new(
                    1.0,
                    if hover {
                        Palette::LINE
                    } else {
                        Palette::LINE_SOFT
                    },
                ),
                StrokeKind::Inside,
            );
        }
        ButtonKind::Quiet => {
            if hover {
                painter.rect_filled(rect, radius, Palette::PANEL_HI);
            }
        }
    }

    let fg = match kind {
        ButtonKind::Primary => {
            if enabled {
                Color32::from_rgb(25, 20, 10)
            } else {
                Palette::FAINT
            }
        }
        _ => {
            if !enabled {
                Palette::FAINT
            } else if hover {
                Palette::TEXT
            } else {
                Palette::DIM
            }
        }
    };
    let font = theme::semibold(13.0);
    let text_w = painter
        .layout_no_wrap(label.to_string(), font.clone(), fg)
        .size()
        .x;
    let icon_w = if icon == Icon::None { 0.0 } else { 15.0 };
    let gap = if icon == Icon::None { 0.0 } else { 8.0 };
    let total = text_w + icon_w + gap;
    let start = rect.center().x - total * 0.5;
    if icon != Icon::None {
        paint_icon(
            painter,
            icon,
            pos2(start + icon_w * 0.5, rect.center().y),
            fg,
        );
    }
    painter.text(
        pos2(start + icon_w + gap, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        fg,
    );
    resp
}

pub fn window_control(ui: &Ui, rect: Rect, close: bool) -> Response {
    let id = Id::unique(("tray-window-control", close, rect.min.x as i32));
    let resp = ui.interact(rect, id, Sense::click());
    let hover = resp.hovered();
    let painter = ui.painter();
    if hover {
        painter.rect_filled(
            rect.shrink(3.0),
            CornerRadius::same(7),
            if close {
                theme::alpha(Palette::RED, 42)
            } else {
                Palette::PANEL_HI
            },
        );
    }
    let color = if close && hover {
        Palette::RED
    } else if hover {
        Palette::TEXT
    } else {
        Palette::FAINT
    };
    let center = rect.center();
    if close {
        theme::icon_close(painter, center, 10.0, color);
    } else {
        theme::icon_minus(painter, center, 10.0, color);
    }
    resp
}

pub fn icon_button(ui: &Ui, rect: Rect, id: &'static str, icon: Icon) -> Response {
    let resp = ui.interact(rect, Id::unique((id, rect.min.x as i32)), Sense::click());
    let hover = resp.hovered();
    let painter = ui.painter();
    if hover {
        painter.rect_filled(rect, CornerRadius::same(7), Palette::PANEL_HI);
    }
    paint_icon(
        painter,
        icon,
        rect.center(),
        if hover { Palette::TEXT } else { Palette::DIM },
    );
    resp
}

pub fn tag(ui: &Ui, rect: Rect, text: &str, tone: Color32) {
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(4), theme::alpha(tone, 22));
    painter.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(1.0, theme::alpha(tone, 55)),
        StrokeKind::Inside,
    );
    theme::tracked_centered(
        painter,
        rect.center().x,
        rect.center().y - 4.0,
        text,
        theme::mono(8.0),
        tone,
        1.2,
    );
}

pub fn mini_disc(
    painter: &eframe::egui::Painter,
    center: Pos2,
    radius: f32,
    mounted: bool,
    selected: bool,
) {
    let base = if mounted {
        Palette::AMBER
    } else if selected {
        Palette::TEXT
    } else {
        Palette::DIM
    };
    painter.circle_filled(center, radius, Color32::from_rgb(19, 22, 26));
    painter.circle_stroke(center, radius, Stroke::new(1.0, theme::alpha(base, 90)));
    for i in 0..3 {
        painter.circle_stroke(
            center,
            radius * (0.42 + i as f32 * 0.17),
            Stroke::new(0.7, Color32::from_white_alpha(14)),
        );
    }
    if mounted {
        painter.circle_stroke(
            center,
            radius + 2.5,
            Stroke::new(1.0, theme::alpha(Palette::AMBER, 60)),
        );
    }
    painter.circle_filled(center, radius * 0.17, Palette::BG);
    painter.circle_stroke(
        center,
        radius * 0.17,
        Stroke::new(0.8, theme::alpha(base, 160)),
    );
    painter.circle_filled(center, radius * 0.07, Color32::from_rgb(5, 6, 8));
}
