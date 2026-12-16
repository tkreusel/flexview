//! Small widgets shared by the panels, and the rule for what GUI actions
//! apply to (the selection if there is one, else everything).

use eframe::egui::{self, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, Vec2};
use flexview_core::Scene;

use crate::theme::{self, HOVER, RAISED, TEXT, TEXT_FAINT, TEXT_WEAK};

/// What toolbar, menu and inspector actions apply to: the selection when
/// something is selected (as ChimeraX's toolbar), otherwise everything.
pub struct Target {
    /// Spec to put in commands: `sel`, or empty for everything.
    pub spec: &'static str,
    /// Selected atom count (0 = everything).
    pub atoms: usize,
}

impl Target {
    pub fn of(scene: &Scene) -> Target {
        let atoms = scene.selection.atom_count();
        Target {
            spec: if atoms > 0 { "sel" } else { "" },
            atoms,
        }
    }

    pub fn is_selection(&self) -> bool {
        self.atoms > 0
    }

    /// The target restricted further: `sel & sidechain`, or `sidechain`.
    pub fn and(&self, spec: &str) -> String {
        if self.is_selection() {
            format!("sel & {spec}")
        } else {
            spec.to_string()
        }
    }

    pub fn describe(&self) -> String {
        if self.is_selection() {
            format!("Selection ({} atoms)", thousands(self.atoms))
        } else {
            "All models".to_string()
        }
    }
}

/// Join command words, skipping empty ones (`color  red` → `color red`).
pub fn cmd(parts: &[&str]) -> String {
    parts
        .iter()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Quote a path for a command line.
pub fn quoted(p: &std::path::Path) -> String {
    format!("\"{}\"", p.display())
}

/// Shortest decimal text for a slider value (`0.70`, `12`, `1.5`).
pub fn num(v: f32) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".into()
    } else {
        s.to_string()
    }
}

/// Thin vertical rule between toolbar groups.
pub fn vrule(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(11.0, 18.0), Sense::hover());
    ui.painter()
        .vline(r.center().x, r.y_range(), Stroke::new(1.0, theme::DIVIDER));
}

/// Toolbar toggle: framed while on.
pub fn tool_toggle(ui: &mut egui::Ui, on: bool, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(egui::RichText::new(label).size(12.5))
            .selected(on)
            .frame_when_inactive(on)
            .min_size(Vec2::new(0.0, 24.0)),
    )
}

/// Flat toolbar button: no frame until hovered.
pub fn tool_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(egui::RichText::new(label).size(12.5))
            .frame_when_inactive(false)
            .min_size(Vec2::new(0.0, 24.0)),
    )
}

/// Compact framed button for panel headers and property rows.
pub fn small_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(egui::RichText::new(label).size(12.0)).min_size(Vec2::new(0.0, 20.0)))
}

/// A button that fills an equal share of a row (`n` per row).
pub fn grid_button(ui: &mut egui::Ui, label: &str, n: usize) -> egui::Response {
    // The row's width at its first button this pass, so all get equal
    // shares (each later button would otherwise split what is left).
    // Sibling rows share a scope id; the row's rect tells them apart.
    let r = ui.max_rect();
    let key = ui
        .scope_id()
        .with(("grid_row", r.left().to_bits(), r.top().to_bits()));
    let pass = ui.ctx().cumulative_pass_nr();
    let row = match ui.data(|d| d.get_temp::<(u64, f32)>(key)) {
        Some((p, w)) if p == pass => w,
        _ => {
            let w = ui.available_width();
            ui.data_mut(|d| d.insert_temp(key, (pass, w)));
            w
        }
    };
    let gap = ui.spacing().item_spacing.x;
    let w = ((row - gap * (n as f32 - 1.0)) / n as f32).max(24.0);
    ui.add_sized(
        [w, 22.0],
        egui::Button::new(egui::RichText::new(label).size(12.0)),
    )
}

/// Row of mutually exclusive options as joined buttons; returns the index
/// clicked (even if already current).
pub fn segmented(ui: &mut egui::Ui, options: &[&str], current: Option<usize>) -> Option<usize> {
    let mut clicked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 1.0;
        let w = ((ui.available_width() - (options.len() as f32 - 1.0)) / options.len() as f32)
            .max(24.0);
        for (i, label) in options.iter().enumerate() {
            let on = current == Some(i);
            let r = ui.add_sized(
                [w, 22.0],
                egui::Button::new(egui::RichText::new(*label).size(12.0)).selected(on),
            );
            if r.clicked() {
                clicked = Some(i);
            }
        }
    });
    clicked
}

/// Label column of a property row; the control goes to its right.
pub fn prop_row<R>(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::new(78.0, 20.0), Sense::hover());
        ui.painter().text(
            Pos2::new(r.left(), r.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            FontId::proportional(12.0),
            TEXT_WEAK,
        );
        add(ui)
    })
    .inner
}

/// Collapsible section with a semibold title and a divider above it.
pub fn section(
    ui: &mut egui::Ui,
    title: &str,
    default_open: bool,
    add: impl FnOnce(&mut egui::Ui),
) {
    ui.add_space(2.0);
    let r = ui.available_rect_before_wrap();
    ui.painter()
        .hline(r.x_range(), r.top(), Stroke::new(1.0, theme::DIVIDER));
    ui.add_space(3.0);
    egui::CollapsingHeader::new(theme::strong(title))
        .id_salt(("section", title))
        .default_open(default_open)
        .show_unindented(ui, |ui| {
            ui.add_space(2.0);
            add(ui);
            ui.add_space(4.0);
        });
}

/// Faint explanatory text.
pub fn hint(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).size(11.5).color(TEXT_FAINT)).wrap());
}

/// What a slider did this frame.
pub enum SliderEvent {
    None,
    /// Being dragged: show this value without logging.
    Preview(f32),
    /// Released or changed by click/keyboard: run the command.
    Commit(f32),
}

/// A slider for a setting that is changed by a command. While dragging it
/// shows its own value (and reports `Preview`); the command runs once, on
/// release, so the log gets one line per change.
pub fn cmd_slider(
    ui: &mut egui::Ui,
    id_salt: &str,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    decimals: usize,
) -> SliderEvent {
    let id = ui.make_persistent_id(id_salt);
    let mut v: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(value);
    let r = ui.add(
        egui::Slider::new(&mut v, range)
            .fixed_decimals(decimals)
            .clamping(egui::SliderClamping::Always),
    );
    if r.dragged() {
        ui.data_mut(|d| d.insert_temp(id, v));
        if r.changed() {
            return SliderEvent::Preview(v);
        }
        return SliderEvent::None;
    }
    ui.data_mut(|d| d.remove::<f32>(id));
    if r.drag_stopped() || r.changed() {
        return SliderEvent::Commit(v);
    }
    SliderEvent::None
}

/// Eye icon for visibility toggles: open in the accent color when shown,
/// a faint closed lid when hidden.
pub fn eye_icon(painter: &egui::Painter, center: Pos2, shown: bool, hovered: bool) {
    let w = 6.5;
    let h = 3.6;
    let color = match (shown, hovered) {
        (true, _) => TEXT_WEAK,
        (false, true) => TEXT_WEAK,
        (false, false) => Color32::from_gray(78),
    };
    let stroke = Stroke::new(1.2, if shown && hovered { TEXT } else { color });
    let n = 12;
    let arc = |sign: f32| -> Vec<Pos2> {
        (0..=n)
            .map(|i| {
                let t = i as f32 / n as f32 * 2.0 - 1.0;
                Pos2::new(center.x + t * w, center.y + sign * h * (1.0 - t * t))
            })
            .collect()
    };
    if shown {
        painter.add(egui::Shape::line(arc(-1.0), stroke));
        painter.add(egui::Shape::line(arc(1.0), stroke));
        painter.circle_filled(center, 1.9, stroke.color);
    } else {
        // Closed: the lower lid with lashes.
        painter.add(egui::Shape::line(arc(0.6), stroke));
        for t in [-0.55f32, 0.0, 0.55] {
            let x = center.x + t * w;
            let y = center.y + 0.6 * h * (1.0 - t * t);
            painter.line_segment([Pos2::new(x, y), Pos2::new(x + t * 1.5, y + 2.2)], stroke);
        }
    }
}

/// A clickable color square.
pub fn color_chip(ui: &mut egui::Ui, color: Color32, size: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let stroke = if resp.hovered() {
        Stroke::new(1.0, TEXT)
    } else {
        Stroke::new(1.0, Color32::from_black_alpha(140))
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(2),
        color,
        stroke,
        egui::StrokeKind::Inside,
    );
    resp
}

/// Named colors offered as swatches (CSS names the `color` command knows).
pub const SWATCHES: &[&str] = &[
    "white",
    "lightgray",
    "gray",
    "dimgray",
    "tan",
    "salmon",
    "tomato",
    "crimson",
    "orange",
    "gold",
    "khaki",
    "palegreen",
    "mediumseagreen",
    "forestgreen",
    "aquamarine",
    "lightseagreen",
    "skyblue",
    "cornflowerblue",
    "royalblue",
    "slateblue",
    "orchid",
    "hotpink",
    "plum",
    "sienna",
];

pub fn named_color(name: &str) -> Color32 {
    flexview_core::color::parse_color(name).map_or(Color32::GRAY, theme::color32)
}

/// Grid of color swatches; returns the name clicked.
pub fn swatch_grid(ui: &mut egui::Ui, per_row: usize) -> Option<&'static str> {
    let mut clicked = None;
    let gap = 3.0;
    let size =
        ((ui.available_width() - gap * (per_row as f32 - 1.0)) / per_row as f32).clamp(12.0, 22.0);
    for row in SWATCHES.chunks(per_row) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for name in row {
                if color_chip(ui, named_color(name), size)
                    .on_hover_text(*name)
                    .clicked()
                {
                    clicked = Some(*name);
                }
            }
        });
        ui.add_space(gap - ui.spacing().item_spacing.y);
    }
    clicked
}

/// Hex text of a color for commands (`#4e8ce6`).
pub fn hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

/// Menu entry that runs a command; the command shows as its tooltip.
pub fn menu_cmd(ui: &mut egui::Ui, label: &str, command: String, out: &mut Vec<String>) {
    if ui.button(label).on_hover_text(&command).clicked() {
        ui.close();
        out.push(command);
    }
}

/// Small rounded count badge (model count in panel headers).
pub fn count_badge(ui: &mut egui::Ui, n: usize) {
    let galley = ui
        .painter()
        .layout_no_wrap(thousands(n), FontId::proportional(11.0), TEXT_WEAK);
    let size = Vec2::new(galley.size().x + 10.0, 16.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(3), RAISED);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, TEXT_WEAK);
}

/// Row background for list items.
pub fn row_fill(painter: &egui::Painter, rect: Rect, hovered: bool, selected: bool) {
    if selected {
        painter.rect_filled(
            rect,
            CornerRadius::same(3),
            theme::ACCENT_DIM.gamma_multiply(0.7),
        );
    } else if hovered {
        painter.rect_filled(rect, CornerRadius::same(3), HOVER);
    }
}

/// Flat button with a down chevron for toolbar menus. Open the menu with
/// `egui::Popup::menu(&response)`.
pub fn dropdown_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let enabled = ui.is_enabled();
    let color = if enabled { TEXT } else { TEXT_FAINT };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), FontId::proportional(12.5), color);
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(galley.size().x + 8.0 + 8.0 + 14.0, 24.0),
        Sense::click(),
    );
    if resp.hovered() && enabled {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), Color32::from_white_alpha(20));
    }
    ui.painter().galley(
        Pos2::new(rect.left() + 8.0, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    crate::icons::paint(
        ui.painter(),
        crate::icons::Icon::ChevronDown,
        Pos2::new(rect.right() - 12.0, rect.center().y + 0.5),
        10.0,
        if enabled { TEXT_WEAK } else { TEXT_FAINT },
    );
    resp
}

/// A color chip that can be the current choice: the blue frame around it is
/// part of the space it takes (3 points on every side), so it is never cut
/// off by the edge of the panel or of a scroll area.
pub fn selectable_chip(
    ui: &mut egui::Ui,
    color: Color32,
    size: f32,
    selected: bool,
) -> egui::Response {
    const PAD: f32 = 3.0;
    let (outer, resp) = ui.allocate_exact_size(Vec2::splat(size + 2.0 * PAD), Sense::click());
    let inner = outer.shrink(PAD);
    let hovered = resp.hovered();
    ui.painter().rect(
        inner,
        CornerRadius::same(2),
        color,
        Stroke::new(
            1.0,
            if hovered {
                TEXT
            } else {
                Color32::from_black_alpha(140)
            },
        ),
        egui::StrokeKind::Inside,
    );
    if selected {
        ui.painter().rect_stroke(
            outer.shrink(0.75),
            CornerRadius::same(3),
            Stroke::new(1.5, theme::ACCENT_TEXT),
            egui::StrokeKind::Inside,
        );
    }
    resp
}
