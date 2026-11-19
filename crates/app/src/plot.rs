//! Score plot (`plot x y`, `ui tool show plot`): two attributes against
//! each other, linked to the 3D view and the selection.
//!
//! - Models: one point per structure, model attributes (scores such as
//!   `iptm`, `ipae`, `cluster`, or `plddt`, `rmsd`, `residues`). Points in
//!   the model color, hollow when hidden. Click views the model,
//!   double-click shows only it (within a model series: goes to it).
//! - Residues: one point per polymer residue of the shown structures,
//!   residue attributes (`bfactor`, `kdHydrophobicity`, `number`, loaded
//!   ones such as `contact_frequency`). Points in the cartoon color; hover
//!   rings the residue in 3D; click selects it, double-click views it.
//!
//! Selected models/residues get a green ring. Ctrl-click adds to the
//! selection; dragging a box selects what is in it (Shift adds). All
//! actions are commands.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2,
};
use flexview_core::attributes::{
    MODEL_BUILTINS, RESIDUE_BUILTINS, fmt_value, model_value, residue_value,
};
use flexview_core::structure::NONE;
use flexview_core::{ModelId, Scene};

use crate::theme::{self, ACCENT, TEXT, TEXT_FAINT, TEXT_WEAK};

/// Most residue points drawn.
const MAX_RESIDUE_POINTS: usize = 60_000;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Level {
    #[default]
    Models,
    Residues,
}

#[derive(Default)]
pub struct ScorePlot {
    pub level: Level,
    pub x: String,
    pub y: String,
    /// Residue axes, kept separately so switching back keeps both.
    rx: String,
    ry: String,
    /// Where a box drag started.
    drag_from: Option<Pos2>,
    /// Residue under the pointer (ringed in 3D by the app).
    pub hovered: Option<(ModelId, u32)>,
}

/// What a point stands for.
#[derive(Clone, Copy, PartialEq)]
enum Item {
    Model(ModelId),
    Residue(ModelId, usize),
}

struct Point {
    item: Item,
    x: f32,
    y: f32,
    color: Color32,
    filled: bool,
    selected: bool,
}

/// Model attribute names: scores of any model, then built-ins.
fn model_names(scene: &Scene) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for m in scene.models() {
        for k in m.scores.keys() {
            if !v.contains(k) {
                v.push(k.clone());
            }
        }
    }
    for b in MODEL_BUILTINS {
        if !v.iter().any(|x| x == b) {
            v.push(b.to_string());
        }
    }
    v
}

/// Residue attribute names: loaded ones of shown structures, then
/// built-ins.
fn residue_names(scene: &Scene) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for m in scene.models().iter().filter(|m| m.shown) {
        for k in m.structure.residue_attrs.keys() {
            if !v.contains(k) {
                v.push(k.clone());
            }
        }
    }
    for b in RESIDUE_BUILTINS {
        if !v.iter().any(|x| x == b) {
            v.push(b.to_string());
        }
    }
    v
}

/// About five round tick values covering lo..hi.
fn ticks(lo: f32, hi: f32) -> Vec<f32> {
    let span = (hi - lo).abs();
    if span.is_nan() || span <= 1e-6 {
        return vec![lo];
    }
    let raw = span / 5.0;
    let mag = 10f32.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0]
        .iter()
        .map(|f| f * mag)
        .find(|s| span / s <= 6.0)
        .unwrap_or(10.0 * mag);
    let mut t = (lo / step).ceil() * step;
    let mut out = Vec::new();
    while t <= hi + step * 1e-3 && out.len() < 12 {
        out.push(if t.abs() < step * 1e-4 { 0.0 } else { t });
        t += step;
    }
    out
}

/// Residue spec for the command line: `#1/A:5`, `#1/A:52B`.
pub fn residue_spec(scene: &Scene, id: ModelId, r: usize) -> String {
    let Some(m) = scene.get(id) else {
        return id.to_string();
    };
    let st = &m.structure;
    let chain = st.chains.id[st.residues.chain[r] as usize].as_str().trim();
    let ins = st.residues.insertion[r];
    let mut s = format!("{id}");
    if !chain.is_empty() {
        s.push('/');
        s.push_str(chain);
    }
    s.push_str(&format!(":{}", st.residues.number[r]));
    if ins != b' ' {
        s.push(ins as char);
    }
    s
}

/// One spec for many residues: per model and chain, numbers and runs
/// (`#1/A:3-7,12 #2/B:5`).
fn residues_spec(scene: &Scene, items: &[(ModelId, usize)]) -> String {
    let mut sorted = items.to_vec();
    sorted.sort();
    sorted.dedup();
    let mut parts: Vec<String> = Vec::new();
    for group in sorted.chunk_by(|a, b| {
        a.0 == b.0
            && scene
                .get(a.0)
                .is_some_and(|m| m.structure.residues.chain[a.1] == m.structure.residues.chain[b.1])
    }) {
        let (id, r0) = group[0];
        let Some(m) = scene.get(id) else { continue };
        let st = &m.structure;
        let chain = st.chains.id[st.residues.chain[r0] as usize].as_str().trim();
        let mut items: Vec<String> = Vec::new();
        let mut k = 0;
        while k < group.len() {
            let r = group[k].1;
            let num = st.residues.number[r];
            if st.residues.insertion[r] != b' ' {
                items.push(format!("{num}{}", st.residues.insertion[r] as char));
                k += 1;
                continue;
            }
            let mut end = k;
            while end + 1 < group.len() {
                let rn = group[end + 1].1;
                if st.residues.insertion[rn] == b' '
                    && st.residues.number[rn] == st.residues.number[group[end].1] + 1
                {
                    end += 1;
                } else {
                    break;
                }
            }
            let last = st.residues.number[group[end].1];
            items.push(if end > k {
                format!("{num}-{last}")
            } else {
                num.to_string()
            });
            k = end + 1;
        }
        let chain = if chain.is_empty() {
            String::new()
        } else {
            format!("/{chain}")
        };
        parts.push(format!("{id}{chain}:{}", items.join(",")));
    }
    parts.join(" ")
}

impl ScorePlot {
    /// Show models or residues, with these axes where given (`plot`).
    pub fn set_axes(&mut self, residues: bool, x: Option<String>, y: Option<String>) {
        self.level = if residues {
            Level::Residues
        } else {
            Level::Models
        };
        let (sx, sy) = if residues {
            (&mut self.rx, &mut self.ry)
        } else {
            (&mut self.x, &mut self.y)
        };
        if let Some(x) = x {
            *sx = x;
        }
        if let Some(y) = y {
            *sy = y;
        }
    }

    /// Pick default axes for the current level.
    fn defaults(&mut self, all: &[String]) {
        let pick = |prefs: &[&str], not: &str| {
            prefs
                .iter()
                .find_map(|p| all.iter().find(|a| a.eq_ignore_ascii_case(p) && *a != not))
                .cloned()
                .or_else(|| all.iter().find(|a| *a != not).cloned())
                .unwrap_or_default()
        };
        let (xp, yp): (&[&str], &[&str]) = match self.level {
            Level::Models => (
                &["iptm", "ipae", "ipsae", "ranking_score", "rmsd"],
                &["plddt", "ptm", "iplddt"],
            ),
            Level::Residues => (&["number"], &["bfactor"]),
        };
        let (x, y) = match self.level {
            Level::Models => (&mut self.x, &mut self.y),
            Level::Residues => (&mut self.rx, &mut self.ry),
        };
        if !all.contains(x) {
            *x = pick(xp, "");
        }
        if !all.contains(y) || y == x {
            let xv = x.clone();
            *y = pick(yp, &xv);
        }
    }

    fn points(&self, scene: &Scene) -> (Vec<Point>, bool) {
        let mut out = Vec::new();
        let mut capped = false;
        match self.level {
            Level::Models => {
                for m in scene.models().iter().filter(|m| m.volume.is_none()) {
                    let (Some(x), Some(y)) = (model_value(m, &self.x), model_value(m, &self.y))
                    else {
                        continue;
                    };
                    out.push(Point {
                        item: Item::Model(m.id),
                        x,
                        y,
                        color: theme::color32(m.color),
                        filled: m.shown,
                        selected: scene.selection.mask(m.id).is_some(),
                    });
                }
            }
            Level::Residues => {
                'models: for m in scene.models().iter().filter(|m| m.shown) {
                    let st = &m.structure;
                    let mask = scene.selection.mask(m.id);
                    for r in 0..st.residues.len() {
                        if !st.residues.kind[r].is_polymer() {
                            continue;
                        }
                        let (Some(x), Some(y)) = (
                            residue_value(st, &self.rx, r),
                            residue_value(st, &self.ry, r),
                        ) else {
                            continue;
                        };
                        if out.len() >= MAX_RESIDUE_POINTS {
                            capped = true;
                            break 'models;
                        }
                        let p = st.residues.principal[r];
                        out.push(Point {
                            item: Item::Residue(m.id, r),
                            x,
                            y,
                            color: theme::color32(st.display.ribbon_color[r]),
                            filled: true,
                            selected: p != NONE && mask.is_some_and(|k| k[p as usize]),
                        });
                    }
                }
            }
        }
        (out, capped)
    }

    pub fn show(&mut self, ui: &mut egui::Ui, scene: &Scene) -> Vec<String> {
        let mut out = Vec::new();
        self.hovered = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 1.0;
            for (label, level, tip) in [
                (
                    "Models",
                    Level::Models,
                    "One point per structure: model scores",
                ),
                (
                    "Residues",
                    Level::Residues,
                    "One point per residue of the shown structures: residue attributes",
                ),
            ] {
                if ui
                    .add(egui::Button::new(label).selected(self.level == level))
                    .on_hover_text(tip)
                    .clicked()
                {
                    self.level = level;
                }
            }
        });
        let all = match self.level {
            Level::Models => model_names(scene),
            Level::Residues => residue_names(scene),
        };
        self.defaults(&all);
        let (points, capped) = self.points(scene);
        let (xname, yname) = match self.level {
            Level::Models => (self.x.clone(), self.y.clone()),
            Level::Residues => (self.rx.clone(), self.ry.clone()),
        };

        ui.horizontal(|ui| {
            let level = self.level;
            let (x, y) = match level {
                Level::Models => (&mut self.x, &mut self.y),
                Level::Residues => (&mut self.rx, &mut self.ry),
            };
            for (label, value, id) in [("X", x, "plot_x"), ("Y", y, "plot_y")] {
                ui.label(egui::RichText::new(label).color(TEXT_FAINT));
                egui::ComboBox::from_id_salt((id, level == Level::Models))
                    .width(120.0)
                    .selected_text(value.as_str())
                    .show_ui(ui, |ui| {
                        for n in &all {
                            ui.selectable_value(value, n.clone(), n);
                        }
                    });
            }
            if crate::widgets::small_button(ui, "Swap").clicked() {
                match level {
                    Level::Models => std::mem::swap(&mut self.x, &mut self.y),
                    Level::Residues => std::mem::swap(&mut self.rx, &mut self.ry),
                }
            }
            let what = if level == Level::Models {
                "models"
            } else {
                "residues"
            };
            ui.label(
                egui::RichText::new(format!(
                    "{} {what}{}",
                    points.len(),
                    if capped { " (first shown)" } else { "" }
                ))
                .size(12.0)
                .color(TEXT_WEAK),
            );
        });
        if points.is_empty() {
            crate::widgets::hint(
                ui,
                match self.level {
                    Level::Models => {
                        "No structure has both values. Load scores (File ▸ Load attributes \
                         or scores, File ▸ Read confidence scores, alphafold pae for \
                         ipae/ipsae, cluster) or pick other axes."
                    }
                    Level::Residues => {
                        "No shown residue has both values. Load residue attributes \
                         (defattr), compute some (contacts … frequency true) or pick other \
                         axes."
                    }
                },
            );
            return out;
        }

        let avail = ui.available_size() - Vec2::new(0.0, 30.0);
        let (rect, resp) =
            ui.allocate_exact_size(avail.max(Vec2::splat(120.0)), Sense::click_and_drag());
        let plot = Rect::from_min_max(
            rect.min + Vec2::new(46.0, 8.0),
            rect.max - Vec2::new(10.0, 30.0),
        );
        let p = ui.painter_at(rect);
        p.rect_filled(plot, CornerRadius::same(2), theme::BG);
        let range = |v: &mut dyn Iterator<Item = f32>| {
            let (lo, hi) = v.fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), x| {
                (a.min(x), b.max(x))
            });
            let pad = ((hi - lo) * 0.06)
                .max(if hi == lo { 0.5 } else { 0.0 })
                .max(1e-6);
            (lo - pad, hi + pad)
        };
        let (x0, x1) = range(&mut points.iter().map(|p| p.x));
        let (y0, y1) = range(&mut points.iter().map(|p| p.y));
        let to_screen = |x: f32, y: f32| {
            Pos2::new(
                plot.left() + (x - x0) / (x1 - x0) * plot.width(),
                plot.bottom() - (y - y0) / (y1 - y0) * plot.height(),
            )
        };
        let font = FontId::proportional(11.0);
        for t in ticks(x0, x1) {
            let sx = to_screen(t, y0).x;
            p.vline(sx, plot.y_range(), Stroke::new(1.0, theme::DIVIDER));
            p.text(
                Pos2::new(sx, plot.bottom() + 3.0),
                Align2::CENTER_TOP,
                fmt_value(t),
                font.clone(),
                TEXT_FAINT,
            );
        }
        for t in ticks(y0, y1) {
            let sy = to_screen(x0, t).y;
            p.hline(plot.x_range(), sy, Stroke::new(1.0, theme::DIVIDER));
            p.text(
                Pos2::new(plot.left() - 4.0, sy),
                Align2::RIGHT_CENTER,
                fmt_value(t),
                font.clone(),
                TEXT_FAINT,
            );
        }
        p.text(
            Pos2::new(plot.center().x, rect.bottom() - 2.0),
            Align2::CENTER_BOTTOM,
            &xname,
            FontId::proportional(12.0),
            TEXT_WEAK,
        );
        p.text(
            Pos2::new(rect.left() + 2.0, plot.top()),
            Align2::LEFT_TOP,
            &yname,
            FontId::proportional(12.0),
            TEXT_WEAK,
        );
        p.rect_stroke(
            plot,
            CornerRadius::same(2),
            Stroke::new(1.0, theme::DIVIDER),
            StrokeKind::Inside,
        );

        // Points; the hovered one is the nearest within 8 points.
        let residues = self.level == Level::Residues;
        let current = scene
            .series
            .as_ref()
            .and_then(|s| s.current(scene).map(|i| s.ids[i]));
        let mut hovered: Option<(usize, f32)> = None;
        if let Some(h) = resp.hover_pos() {
            for (k, pt) in points.iter().enumerate() {
                let d = h.distance(to_screen(pt.x, pt.y));
                if d < 8.0 && hovered.is_none_or(|b| d < b.1) {
                    hovered = Some((k, d));
                }
            }
        }
        for pt in &points {
            let sp = to_screen(pt.x, pt.y);
            if residues {
                p.rect_filled(
                    Rect::from_center_size(sp, Vec2::splat(4.0)),
                    CornerRadius::ZERO,
                    pt.color,
                );
                if pt.selected {
                    p.rect_stroke(
                        Rect::from_center_size(sp, Vec2::splat(7.0)),
                        CornerRadius::ZERO,
                        Stroke::new(1.2, theme::SELECTED),
                        StrokeKind::Outside,
                    );
                }
                continue;
            }
            let r = if matches!(pt.item, Item::Model(id) if Some(id) == current) {
                6.0
            } else {
                4.0
            };
            if pt.filled {
                p.circle_filled(sp, r, pt.color);
            } else {
                p.circle_stroke(sp, r, Stroke::new(1.2, pt.color.gamma_multiply(0.8)));
            }
            if pt.selected {
                p.circle_stroke(sp, r + 2.5, Stroke::new(1.5, theme::SELECTED));
            }
        }
        if let Some((k, _)) = hovered {
            let pt = &points[k];
            let sp = to_screen(pt.x, pt.y);
            p.circle_stroke(sp, 8.0, Stroke::new(1.5, TEXT));
            let label = match pt.item {
                Item::Model(id) => {
                    let name = scene.get(id).map_or("", |m| m.structure.name.as_str());
                    format!("{id} {name}")
                }
                Item::Residue(id, r) => {
                    self.hovered = Some((id, r as u32));
                    let st = &scene.get(id).expect("point model").structure;
                    format!(
                        "{} {}",
                        residue_spec(scene, id, r),
                        st.residues.name[r].as_str()
                    )
                }
            };
            let text = format!(
                "{label}\n{xname}: {}\n{yname}: {}",
                fmt_value(pt.x),
                fmt_value(pt.y)
            );
            let galley = p.layout_no_wrap(text, FontId::monospace(11.5), TEXT);
            let mut at = sp + Vec2::new(12.0, -galley.size().y - 8.0);
            if at.x + galley.size().x + 10.0 > rect.right() {
                at.x = sp.x - galley.size().x - 18.0;
            }
            at.y = at.y.max(rect.top());
            let bg = Rect::from_min_size(at, galley.size() + Vec2::splat(8.0));
            p.rect(
                bg,
                CornerRadius::same(3),
                Color32::from_rgba_unmultiplied(30, 31, 34, 240),
                Stroke::new(1.0, theme::BORDER),
                StrokeKind::Inside,
            );
            p.galley(at + Vec2::splat(4.0), galley, TEXT);
        }

        // Box selection.
        let shift = ui.input(|i| i.modifiers.shift);
        if resp.drag_started() {
            self.drag_from = resp.interact_pointer_pos();
        }
        if let (Some(a), Some(b)) = (self.drag_from, resp.interact_pointer_pos()) {
            let r = Rect::from_two_pos(a, b);
            if resp.dragged() {
                p.rect(
                    r,
                    CornerRadius::ZERO,
                    ACCENT.gamma_multiply(0.12),
                    Stroke::new(1.0, ACCENT),
                    StrokeKind::Inside,
                );
            }
            if resp.drag_stopped() {
                self.drag_from = None;
                let inside: Vec<Item> = points
                    .iter()
                    .filter(|pt| r.contains(to_screen(pt.x, pt.y)))
                    .map(|pt| pt.item)
                    .collect();
                let spec = if residues {
                    let list: Vec<(ModelId, usize)> = inside
                        .iter()
                        .filter_map(|i| match i {
                            Item::Residue(id, r) => Some((*id, *r)),
                            Item::Model(_) => None,
                        })
                        .collect();
                    residues_spec(scene, &list)
                } else {
                    let ids: Vec<ModelId> = inside
                        .iter()
                        .filter_map(|i| match i {
                            Item::Model(id) => Some(*id),
                            Item::Residue(..) => None,
                        })
                        .collect();
                    flexview_cmd::id_list(&ids)
                };
                if spec.is_empty() {
                    if !shift {
                        out.push("select clear".into());
                    }
                } else {
                    out.push(if shift {
                        format!("select add {spec}")
                    } else {
                        format!("select {spec}")
                    });
                }
            }
        }
        let ctrl = ui.input(|i| i.modifiers.command);
        match hovered.map(|(k, _)| points[k].item) {
            Some(Item::Model(id)) => {
                if resp.double_clicked() {
                    if scene.series.as_ref().is_some_and(|s| s.ids.contains(&id)) {
                        out.push(format!("mseries goto {id}"));
                    } else {
                        out.push(format!("hide models; show {id} models; view {id}"));
                    }
                } else if resp.clicked() {
                    out.push(if ctrl {
                        format!("select add {id}")
                    } else {
                        format!("view {id}")
                    });
                }
            }
            Some(Item::Residue(id, r)) => {
                let spec = residue_spec(scene, id, r);
                if resp.double_clicked() {
                    out.push(format!("view {spec}"));
                } else if resp.clicked() {
                    out.push(if ctrl {
                        format!("select add {spec}")
                    } else {
                        format!("select {spec}")
                    });
                }
            }
            None => {
                if resp.clicked() && !shift {
                    out.push("select clear".into());
                }
            }
        }
        let _ = resp.on_hover_text_at_pointer(if residues {
            "Click: select residue · Double-click: view it · Ctrl-click: add · Drag: select a \
             box (Shift adds)"
        } else {
            "Click: view · Double-click: show only · Ctrl-click: add to selection · Drag: \
             select a box (Shift adds)"
        });

        ui.horizontal(|ui| {
            let any_sel = !scene.selection.is_empty();
            ui.add_enabled_ui(any_sel, |ui| {
                if residues {
                    if crate::widgets::small_button(ui, "View selected")
                        .on_hover_text("view sel")
                        .clicked()
                    {
                        out.push("view sel".into());
                    }
                    if crate::widgets::small_button(ui, "Show side chains")
                        .on_hover_text("show sel & sidechain atoms")
                        .clicked()
                    {
                        out.push("show sel & sidechain atoms".into());
                    }
                    if crate::widgets::small_button(ui, "Label")
                        .on_hover_text("label sel")
                        .clicked()
                    {
                        out.push("label sel".into());
                    }
                } else {
                    if crate::widgets::small_button(ui, "Show only selected")
                        .on_hover_text("hide models; show sel models; view sel")
                        .clicked()
                    {
                        out.push("hide models; show sel models; view sel".into());
                    }
                    if crate::widgets::small_button(ui, "Flip through selected")
                        .on_hover_text("mseries next on the selected models")
                        .clicked()
                    {
                        let ids: Vec<ModelId> = scene.selection.models();
                        out.push(format!("mseries next {}", flexview_cmd::id_list(&ids)));
                    }
                }
            });
            if !residues
                && crate::widgets::small_button(ui, "Show all")
                    .on_hover_text("show models")
                    .clicked()
            {
                out.push("show models".into());
            }
            let color = if residues {
                format!("color byattribute r:{yname} key true")
            } else {
                format!("color byattribute m:{yname} key true")
            };
            if crate::widgets::small_button(ui, &format!("Color by {yname}"))
                .on_hover_text(&color)
                .clicked()
            {
                out.push(color);
            }
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_ticks() {
        assert_eq!(ticks(0.0, 1.0), [0.0, 0.2, 0.4, 0.6, 0.8, 1.0]);
        assert_eq!(ticks(12.0, 87.0), [20.0, 40.0, 60.0, 80.0]);
        assert!(ticks(5.0, 5.0).len() <= 1);
    }

    #[test]
    fn residue_specs_compress_runs() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/1a0m.pdb");
        let st = flexview_io::read_path(std::path::Path::new(path))
            .unwrap()
            .structure;
        let mut scene = Scene::new();
        let id = scene.add(st);
        let st = &scene.get(id).unwrap().structure;
        let find = |chain: &str, num: i32| {
            (0..st.residues.len())
                .find(|&r| {
                    st.residues.number[r] == num
                        && st.chains.id[st.residues.chain[r] as usize].as_str() == chain
                })
                .unwrap()
        };
        let items: Vec<(ModelId, usize)> = [("A", 3), ("A", 4), ("A", 5), ("A", 9), ("B", 2)]
            .iter()
            .map(|(c, n)| (id, find(c, *n)))
            .collect();
        let spec = residues_spec(&scene, &items);
        assert_eq!(spec, "#1/A:3-5,9 #1/B:2");
        let sel = flexview_core::atomspec::parse(&spec)
            .unwrap()
            .resolve(&scene);
        let n: usize = [3, 4, 5, 9]
            .iter()
            .map(|&k| st.residues.atoms(find("A", k)).len())
            .sum::<usize>()
            + st.residues.atoms(find("B", 2)).len();
        assert_eq!(sel.atom_count(), n);
    }
}
