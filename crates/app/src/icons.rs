//! Vector icons drawn with the painter: the platform fonts carry no
//! symbols for these (egui's fallback renders emoji), and drawing keeps
//! them crisp at any scale. Every icon lives in a 16 × 16 box that is
//! scaled to the requested size; strokes are about 1.3 px at 16 px.

use eframe::egui::{
    self, Color32, CornerRadius, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind,
    Vec2,
};

use crate::theme::{self, TEXT_BRIGHT, TEXT_WEAK};

/// What a document icon shows inside the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doc {
    Structure,
    Design,
    Map,
    Session,
    Script,
    Table,
    Plain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Files,
    Models,
    Gear,
    Search,
    ChevronRight,
    ChevronDown,
    ChevronUp,
    ChevronLeft,
    Close,
    Plus,
    Refresh,
    CollapseAll,
    Funnel,
    Folder,
    FolderOpen,
    Download,
    Fit,
    Target,
    Superpose,
    Tile,
    Export,
    Trash,
    More,
    Terminal,
    /// Two views side by side (split the editor), and joining them.
    SplitView,
    MergeView,
    /// Two chain links (cameras of both viewers follow each other).
    Link,
    Minimize,
    Maximize,
    Restore,
    /// Layout toggles of the title bar; the flag says the region is shown.
    SidebarLeft(bool),
    PanelBottom(bool),
    SidebarRight(bool),
    Doc(Doc),
}

/// Draw `icon` centered at `center`, `size` points wide.
pub fn paint(p: &Painter, icon: Icon, center: Pos2, size: f32, color: Color32) {
    let u = size / 16.0;
    let o = center - Vec2::splat(8.0 * u);
    let pt = |x: f32, y: f32| Pos2::new(o.x + x * u, o.y + y * u);
    let stroke = Stroke::new((1.3 * u).max(1.0), color);
    let line = |pts: &[(f32, f32)]| {
        p.add(Shape::line(
            pts.iter().map(|&(x, y)| pt(x, y)).collect(),
            stroke,
        ));
    };
    let closed = |pts: &[(f32, f32)]| {
        p.add(Shape::closed_line(
            pts.iter().map(|&(x, y)| pt(x, y)).collect(),
            stroke,
        ));
    };
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32, r: f32| {
        p.rect_stroke(
            Rect::from_min_max(pt(x0, y0), pt(x1, y1)),
            CornerRadius::same((r * u).round() as u8),
            stroke,
            StrokeKind::Middle,
        );
    };
    let dot = |x: f32, y: f32, r: f32| {
        p.circle_filled(pt(x, y), r * u, color);
    };
    let ring = |x: f32, y: f32, r: f32| {
        p.circle_stroke(pt(x, y), r * u, stroke);
    };
    match icon {
        Icon::Files => {
            closed(&[
                (2.5, 5.5),
                (8.0, 5.5),
                (10.5, 8.0),
                (10.5, 14.0),
                (2.5, 14.0),
            ]);
            line(&[(8.0, 5.5), (8.0, 8.0), (10.5, 8.0)]);
            line(&[
                (5.0, 5.5),
                (5.0, 2.0),
                (10.5, 2.0),
                (13.5, 5.0),
                (13.5, 11.5),
                (10.5, 11.5),
            ]);
        }
        Icon::Models => {
            let a = (4.0, 11.5);
            let b = (12.0, 11.0);
            let c = (8.0, 4.0);
            let r = 2.1;
            for (s, e) in [(a, c), (b, c), (a, b)] {
                let (dx, dy): (f32, f32) = (e.0 - s.0, e.1 - s.1);
                let len = (dx * dx + dy * dy).sqrt();
                let (ux, uy) = (dx / len, dy / len);
                line(&[(s.0 + ux * r, s.1 + uy * r), (e.0 - ux * r, e.1 - uy * r)]);
            }
            for (x, y) in [a, b, c] {
                ring(x, y, r);
            }
        }
        Icon::Gear => {
            ring(8.0, 8.0, 2.2);
            ring(8.0, 8.0, 4.6);
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::FRAC_PI_4;
                let (s, c) = a.sin_cos();
                line(&[
                    (8.0 + c * 4.6, 8.0 + s * 4.6),
                    (8.0 + c * 6.6, 8.0 + s * 6.6),
                ]);
            }
        }
        Icon::Search => {
            ring(6.8, 6.8, 4.0);
            line(&[(9.8, 9.8), (13.5, 13.5)]);
        }
        Icon::ChevronRight => line(&[(5.5, 3.0), (10.5, 8.0), (5.5, 13.0)]),
        Icon::ChevronLeft => line(&[(10.5, 3.0), (5.5, 8.0), (10.5, 13.0)]),
        Icon::ChevronDown => line(&[(3.0, 5.5), (8.0, 10.5), (13.0, 5.5)]),
        Icon::ChevronUp => line(&[(3.0, 10.5), (8.0, 5.5), (13.0, 10.5)]),
        Icon::Close => {
            line(&[(4.0, 4.0), (12.0, 12.0)]);
            line(&[(12.0, 4.0), (4.0, 12.0)]);
        }
        Icon::Plus => {
            line(&[(8.0, 3.0), (8.0, 13.0)]);
            line(&[(3.0, 8.0), (13.0, 8.0)]);
        }
        Icon::Refresh => {
            let (a0, a1) = (-0.7f32, 4.35f32);
            let n = 20;
            let arc: Vec<Pos2> = (0..=n)
                .map(|i| {
                    let a = a0 + (a1 - a0) * i as f32 / n as f32;
                    pt(8.0 + 5.0 * a.cos(), 8.0 + 5.0 * a.sin())
                })
                .collect();
            p.add(Shape::line(arc, stroke));
            // Arrow head at the end, along the direction of travel.
            let (s, c) = a1.sin_cos();
            let end = (8.0 + 5.0 * c, 8.0 + 5.0 * s);
            let (tx, ty) = (-s, c);
            let (nx, ny) = (c, s);
            line(&[
                (end.0 - tx * 3.2 + nx * 2.2, end.1 - ty * 3.2 + ny * 2.2),
                end,
                (end.0 - tx * 3.2 - nx * 2.2, end.1 - ty * 3.2 - ny * 2.2),
            ]);
        }
        Icon::CollapseAll => {
            rect(2.5, 2.5, 13.5, 13.5, 1.5);
            line(&[(5.5, 8.0), (10.5, 8.0)]);
        }
        Icon::Funnel => closed(&[
            (2.0, 3.0),
            (14.0, 3.0),
            (9.3, 8.5),
            (9.3, 13.5),
            (6.7, 12.0),
            (6.7, 8.5),
        ]),
        Icon::Folder => closed(&[
            (1.5, 3.5),
            (6.0, 3.5),
            (7.5, 5.0),
            (14.5, 5.0),
            (14.5, 13.0),
            (1.5, 13.0),
        ]),
        Icon::FolderOpen => {
            line(&[
                (1.5, 12.5),
                (1.5, 3.5),
                (6.0, 3.5),
                (7.5, 5.0),
                (13.0, 5.0),
                (13.0, 7.0),
            ]);
            closed(&[(1.5, 12.5), (3.5, 7.0), (14.5, 7.0), (12.5, 12.5)]);
        }
        Icon::Download => {
            line(&[(8.0, 2.0), (8.0, 9.5)]);
            line(&[(4.8, 6.5), (8.0, 9.7), (11.2, 6.5)]);
            line(&[(2.5, 10.5), (2.5, 13.5), (13.5, 13.5), (13.5, 10.5)]);
        }
        Icon::Fit => {
            for (sx, sy) in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
                let (cx, cy) = (8.0 - 5.5 * sx, 8.0 - 5.5 * sy);
                line(&[(cx + 3.5 * sx, cy), (cx, cy), (cx, cy + 3.5 * sy)]);
            }
            dot(8.0, 8.0, 1.4);
        }
        Icon::Target => {
            ring(8.0, 8.0, 3.6);
            for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                line(&[
                    (8.0 + dx * 3.6, 8.0 + dy * 3.6),
                    (8.0 + dx * 6.8, 8.0 + dy * 6.8),
                ]);
            }
        }
        Icon::Superpose => {
            rect(2.5, 2.5, 10.0, 10.0, 1.5);
            rect(6.0, 6.0, 13.5, 13.5, 1.5);
        }
        Icon::Tile => {
            for (x, y) in [(2.5, 2.5), (9.0, 2.5), (2.5, 9.0), (9.0, 9.0)] {
                rect(x, y, x + 4.5, y + 4.5, 0.8);
            }
        }
        Icon::Export => {
            rect(2.0, 3.0, 14.0, 13.0, 1.5);
            line(&[
                (3.5, 11.5),
                (6.5, 7.5),
                (9.0, 10.2),
                (10.5, 8.7),
                (12.5, 11.5),
            ]);
            ring(10.8, 5.9, 1.1);
        }
        Icon::Trash => {
            line(&[(3.0, 4.5), (13.0, 4.5)]);
            line(&[(6.5, 4.5), (6.5, 3.0), (9.5, 3.0), (9.5, 4.5)]);
            line(&[(4.3, 4.5), (4.9, 13.5), (11.1, 13.5), (11.7, 4.5)]);
            line(&[(7.0, 7.0), (7.0, 11.0)]);
            line(&[(9.0, 7.0), (9.0, 11.0)]);
        }
        Icon::More => {
            for x in [3.5, 8.0, 12.5] {
                dot(x, 8.0, 1.1);
            }
        }
        Icon::SplitView => {
            rect(1.5, 2.5, 14.5, 13.5, 1.5);
            line(&[(8.0, 2.5), (8.0, 13.5)]);
        }
        Icon::MergeView => {
            rect(1.5, 2.5, 14.5, 13.5, 1.5);
            line(&[(4.5, 6.0), (6.8, 8.0), (4.5, 10.0)]);
            line(&[(11.5, 6.0), (9.2, 8.0), (11.5, 10.0)]);
        }
        Icon::Link => {
            rect(1.5, 5.5, 9.0, 10.5, 2.5);
            rect(7.0, 5.5, 14.5, 10.5, 2.5);
        }
        Icon::Minimize => line(&[(3.0, 8.5), (13.0, 8.5)]),
        Icon::Maximize => rect(3.5, 3.5, 12.5, 12.5, 0.0),
        Icon::Restore => {
            rect(3.5, 5.5, 10.5, 12.5, 0.0);
            line(&[
                (5.5, 5.5),
                (5.5, 3.5),
                (12.5, 3.5),
                (12.5, 10.5),
                (10.5, 10.5),
            ]);
        }
        Icon::Terminal => {
            rect(1.5, 2.5, 14.5, 13.5, 1.5);
            line(&[(4.5, 6.0), (7.0, 8.0), (4.5, 10.0)]);
            line(&[(8.5, 10.5), (11.5, 10.5)]);
        }
        Icon::SidebarLeft(on) => {
            rect(1.5, 2.5, 14.5, 13.5, 1.5);
            if on {
                p.rect_filled(
                    Rect::from_min_max(pt(2.2, 3.2), pt(6.0, 12.8)),
                    CornerRadius::ZERO,
                    color.gamma_multiply(0.7),
                );
            }
            line(&[(6.0, 2.5), (6.0, 13.5)]);
        }
        Icon::SidebarRight(on) => {
            rect(1.5, 2.5, 14.5, 13.5, 1.5);
            if on {
                p.rect_filled(
                    Rect::from_min_max(pt(10.0, 3.2), pt(13.8, 12.8)),
                    CornerRadius::ZERO,
                    color.gamma_multiply(0.7),
                );
            }
            line(&[(10.0, 2.5), (10.0, 13.5)]);
        }
        Icon::PanelBottom(on) => {
            rect(1.5, 2.5, 14.5, 13.5, 1.5);
            if on {
                p.rect_filled(
                    Rect::from_min_max(pt(2.2, 9.5), pt(13.8, 12.8)),
                    CornerRadius::ZERO,
                    color.gamma_multiply(0.7),
                );
            }
            line(&[(1.5, 9.5), (14.5, 9.5)]);
        }
        Icon::Doc(kind) => {
            closed(&[
                (3.5, 1.5),
                (9.5, 1.5),
                (12.5, 4.5),
                (12.5, 14.5),
                (3.5, 14.5),
            ]);
            line(&[(9.5, 1.5), (9.5, 4.5), (12.5, 4.5)]);
            match kind {
                Doc::Structure | Doc::Design => {
                    line(&[(5.8, 11.8), (8.0, 8.0), (10.2, 11.8)]);
                    dot(5.8, 11.8, 1.1);
                    dot(10.2, 11.8, 1.1);
                    dot(8.0, 8.0, 1.1);
                    if kind == Doc::Design {
                        line(&[(5.8, 11.8), (10.2, 11.8)]);
                    }
                }
                Doc::Map => {
                    ring(8.0, 10.0, 2.7);
                    dot(8.0, 10.0, 0.9);
                }
                Doc::Session => {
                    line(&[(5.7, 7.5), (10.3, 7.5)]);
                    line(&[(5.7, 10.0), (10.3, 10.0)]);
                    line(&[(5.7, 12.5), (8.5, 12.5)]);
                }
                Doc::Script => {
                    line(&[(5.6, 8.0), (7.8, 10.0), (5.6, 12.0)]);
                    line(&[(8.8, 12.2), (10.6, 12.2)]);
                }
                Doc::Table => {
                    line(&[(5.0, 9.0), (11.0, 9.0)]);
                    line(&[(5.0, 11.8), (11.0, 11.8)]);
                    line(&[(8.0, 7.2), (8.0, 13.2)]);
                }
                Doc::Plain => {}
            }
        }
    }
}

/// A flat icon button, 26 × 24: faint fill on hover, bright when `active`.
pub fn icon_button(ui: &mut egui::Ui, icon: Icon, tip: &str, active: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(26.0, 24.0), Sense::click());
    paint_button(ui, &resp, rect, icon, active, 15.0);
    resp.on_hover_text(tip)
}

/// Same, for a rect given by the caller (inside `allocate_exact_size`).
pub fn paint_button(
    ui: &egui::Ui,
    resp: &Response,
    rect: Rect,
    icon: Icon,
    active: bool,
    size: f32,
) {
    let enabled = ui.is_enabled();
    if resp.hovered() && enabled {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(4),
            Color32::from_white_alpha(if resp.is_pointer_button_down_on() {
                30
            } else {
                20
            }),
        );
    }
    let color = if !enabled {
        theme::TEXT_FAINT
    } else if active || resp.hovered() {
        TEXT_BRIGHT
    } else {
        TEXT_WEAK
    };
    paint(ui.painter(), icon, rect.center(), size, color);
}

/// Button of the activity bar: a 48 × 48 icon with a bar on the left edge
/// while its view is shown.
pub fn activity_button(ui: &mut egui::Ui, icon: Icon, active: bool, tip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(48.0, 48.0), Sense::click());
    let color = if active || resp.hovered() {
        TEXT_BRIGHT
    } else {
        Color32::from_rgb(134, 134, 134)
    };
    if active {
        ui.painter().rect_filled(
            Rect::from_min_size(rect.min, Vec2::new(2.0, rect.height())),
            CornerRadius::ZERO,
            theme::ACCENT_TEXT,
        );
    }
    paint(ui.painter(), icon, rect.center(), 24.0, color);
    resp.on_hover_text(tip)
}
