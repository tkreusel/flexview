//! Score plot (`plot x y`, `ui tool show plot`): one point per structure,
//! any two model attributes against each other (scores such as `iptm`,
//! `ipae`, `cluster`, or `plddt`, `rmsd`, `residues`), linked to the 3D
//! view and the selection.
//!
//! Points are filled in the model color when the model is shown, hollow
//! when hidden; selected models get a green ring. Hover shows the model
//! and its values; click views the model, double-click shows only it
//! (within a model series: goes to it), drag a box to select the models in
//! it (shift adds). All actions are commands.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2,
};
use flexview_core::attributes::{MODEL_BUILTINS, fmt_value, model_value};
use flexview_core::{ModelId, Scene};

use crate::theme::{self, ACCENT, TEXT, TEXT_FAINT, TEXT_WEAK};

#[derive(Default)]
pub struct ScorePlot {
    pub x: String,
    pub y: String,
    /// Where a box drag started (plot coordinates are recomputed).
    drag_from: Option<Pos2>,
}

/// Attribute names to offer: scores of any model, then built-ins.
fn names(scene: &Scene) -> Vec<String> {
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

impl ScorePlot {
    /// Pick default axes: interface scores first, then pLDDT.
    fn defaults(&mut self, all: &[String]) {
        let pick = |prefs: &[&str], not: &str| {
            prefs
                .iter()
                .find_map(|p| all.iter().find(|a| a.eq_ignore_ascii_case(p) && *a != not))
                .cloned()
                .or_else(|| all.iter().find(|a| *a != not).cloned())
                .unwrap_or_default()
        };
        if !all.contains(&self.x) {
            self.x = pick(&["iptm", "ipae", "ipsae", "ranking_score", "rmsd"], "");
        }
        if !all.contains(&self.y) || self.y == self.x {
            let x = self.x.clone();
            self.y = pick(&["plddt", "ptm", "iplddt"], &x);
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, scene: &Scene) -> Vec<String> {
        let mut out = Vec::new();
        let all = names(scene);
        self.defaults(&all);
        // Points: (model, x, y).
        let points: Vec<(ModelId, f32, f32)> = scene
            .models()
            .iter()
            .filter(|m| m.volume.is_none())
            .filter_map(|m| Some((m.id, model_value(m, &self.x)?, model_value(m, &self.y)?)))
            .collect();

        ui.horizontal(|ui| {
            for (label, value, id) in [("X", &mut self.x, "plot_x"), ("Y", &mut self.y, "plot_y")] {
                ui.label(egui::RichText::new(label).color(TEXT_FAINT));
                egui::ComboBox::from_id_salt(id)
                    .width(120.0)
                    .selected_text(value.as_str())
                    .show_ui(ui, |ui| {
                        for n in &all {
                            ui.selectable_value(value, n.clone(), n);
                        }
                    });
            }
            if crate::widgets::small_button(ui, "Swap").clicked() {
                std::mem::swap(&mut self.x, &mut self.y);
            }
            ui.label(
                egui::RichText::new(format!("{} models", points.len()))
                    .size(12.0)
                    .color(TEXT_WEAK),
            );
        });
        if points.is_empty() {
            crate::widgets::hint(
                ui,
                "No structure has both values. Load scores (File ▸ Load attributes or \
                 scores, File ▸ Read confidence scores, alphafold pae for ipae/ipsae, \
                 cluster) or pick other axes.",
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
        let (x0, x1) = range(&mut points.iter().map(|p| p.1));
        let (y0, y1) = range(&mut points.iter().map(|p| p.2));
        let to_screen = |x: f32, y: f32| {
            Pos2::new(
                plot.left() + (x - x0) / (x1 - x0) * plot.width(),
                plot.bottom() - (y - y0) / (y1 - y0) * plot.height(),
            )
        };
        // Grid and ticks.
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
            &self.x,
            FontId::proportional(12.0),
            TEXT_WEAK,
        );
        p.text(
            Pos2::new(rect.left() + 2.0, plot.top()),
            Align2::LEFT_TOP,
            &self.y,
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
        let current = scene
            .series
            .as_ref()
            .and_then(|s| s.current(scene).map(|i| s.ids[i]));
        let hover_pos = resp.hover_pos();
        let mut hovered: Option<(ModelId, f32, f32, f32)> = None;
        for &(id, x, y) in &points {
            let sp = to_screen(x, y);
            if let Some(h) = hover_pos {
                let d = h.distance(sp);
                if d < 8.0 && hovered.is_none_or(|b| d < b.3) {
                    hovered = Some((id, x, y, d));
                }
            }
        }
        for &(id, x, y) in &points {
            let Some(m) = scene.get(id) else { continue };
            let sp = to_screen(x, y);
            let c = theme::color32(m.color);
            let r = if Some(id) == current { 6.0 } else { 4.0 };
            if m.shown {
                p.circle_filled(sp, r, c);
            } else {
                p.circle_stroke(sp, r, Stroke::new(1.2, c.gamma_multiply(0.8)));
            }
            if scene.selection.mask(id).is_some() {
                p.circle_stroke(sp, r + 2.5, Stroke::new(1.5, theme::SELECTED));
            }
        }
        if let Some((id, x, y, _)) = hovered {
            let sp = to_screen(x, y);
            p.circle_stroke(sp, 8.0, Stroke::new(1.5, TEXT));
            let name = scene.get(id).map_or("", |m| m.structure.name.as_str());
            let text = format!(
                "{id} {name}\n{}: {}\n{}: {}",
                self.x,
                fmt_value(x),
                self.y,
                fmt_value(y)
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
                let inside: Vec<ModelId> = points
                    .iter()
                    .filter(|&&(_, x, y)| r.contains(to_screen(x, y)))
                    .map(|p| p.0)
                    .collect();
                if inside.is_empty() {
                    if !shift {
                        out.push("select clear".into());
                    }
                } else {
                    let spec = flexview_cmd::id_list(&inside);
                    out.push(if shift {
                        format!("select add {spec}")
                    } else {
                        format!("select {spec}")
                    });
                }
            }
        }
        if let Some((id, ..)) = hovered {
            if resp.double_clicked() {
                if scene.series.as_ref().is_some_and(|s| s.ids.contains(&id)) {
                    out.push(format!("mseries goto {id}"));
                } else {
                    out.push(format!("hide models; show {id} models; view {id}"));
                }
            } else if resp.clicked() {
                out.push(if ui.input(|i| i.modifiers.command) {
                    format!("select add {id}")
                } else {
                    format!("view {id}")
                });
            }
        } else if resp.clicked() && !shift {
            out.push("select clear".into());
        }
        let _ = resp.on_hover_text_at_pointer(
            "Click: view · Double-click: show only · Ctrl-click: add to selection · \
             Drag: select a box (Shift adds)",
        );

        ui.horizontal(|ui| {
            let any_sel = !scene.selection.is_empty();
            ui.add_enabled_ui(any_sel, |ui| {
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
            });
            if crate::widgets::small_button(ui, "Show all")
                .on_hover_text("show models")
                .clicked()
            {
                out.push("show models".into());
            }
            if crate::widgets::small_button(ui, &format!("Color by {}", self.y))
                .on_hover_text(format!("color byattribute {}", self.y))
                .clicked()
            {
                out.push(format!("color byattribute {} key true", self.y));
            }
        });
        out
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn round_ticks() {
        assert_eq!(super::ticks(0.0, 1.0), [0.0, 0.2, 0.4, 0.6, 0.8, 1.0]);
        assert_eq!(super::ticks(12.0, 87.0), [20.0, 40.0, 60.0, 80.0]);
        assert!(super::ticks(5.0, 5.0).len() <= 1);
    }
}
