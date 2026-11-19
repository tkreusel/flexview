//! RMSD heatmap of the last `cluster` (`ui tool show clusters`): models in
//! cluster order (largest cluster first, its center first), dark = similar,
//! white = at least twice the cutoff, lines between clusters.
//!
//! Hover shows the pair and its RMSD; click shows the two models
//! superposed (matchmaker) and fits the view; a click on the diagonal
//! views one model. Clicking a cluster's center row shows the cluster.

use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind,
    TextureHandle, TextureOptions, Vec2,
};
use flexview_cmd::ClusterMatrix;
use flexview_core::Scene;

use crate::theme::{TEXT, TEXT_FAINT, TEXT_WEAK};

const MAX_PIXELS: usize = 1024;

#[derive(Default)]
pub struct ClusterPlot {
    texture: Option<(usize, TextureHandle)>,
}

/// Dark blue (0 Å) to white (2 × cutoff and beyond).
fn rmsd_color(r: f32, cutoff: f32) -> Color32 {
    let f = (r / (2.0 * cutoff.max(1e-3))).clamp(0.0, 1.0);
    let lerp = |a: f32, b: f32| (a + (b - a) * f.sqrt()).round() as u8;
    Color32::from_rgb(lerp(25.0, 255.0), lerp(55.0, 255.0), lerp(120.0, 255.0))
}

impl ClusterPlot {
    fn texture(&mut self, ctx: &egui::Context, m: &Arc<ClusterMatrix>) -> TextureHandle {
        let key = Arc::as_ptr(m) as usize;
        if let Some((k, t)) = &self.texture {
            if *k == key {
                return t.clone();
            }
        }
        let n = m.ids.len();
        let side = n.clamp(1, MAX_PIXELS);
        let mut pixels = Vec::with_capacity(side * side);
        for y in 0..side {
            let i = y * n / side;
            for x in 0..side {
                let j = x * n / side;
                pixels.push(rmsd_color(m.rmsd[i * n + j], m.cutoff));
            }
        }
        let t = ctx.load_texture(
            "cluster_plot",
            ColorImage::new([side, side], pixels),
            TextureOptions::NEAREST,
        );
        self.texture = Some((key, t.clone()));
        t
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        scene: &Scene,
        matrix: Option<&Arc<ClusterMatrix>>,
    ) -> Vec<String> {
        let mut out = Vec::new();
        let Some(m) = matrix else {
            crate::widgets::hint(
                ui,
                "No clustering yet. Run cluster (Analyze ▸ Cluster by structure), e.g. \
                 cluster /B alignOn /A for binder poses.",
            );
            return out;
        };
        let n = m.ids.len();
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!(
                    "{n} models · {} clusters at {} Å",
                    m.starts.len(),
                    flexview_core::attributes::fmt_value(m.cutoff)
                ))
                .size(12.0)
                .color(TEXT_WEAK),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Color scale.
                let (r, _) = ui.allocate_exact_size(Vec2::new(90.0, 10.0), Sense::hover());
                for k in 0..30 {
                    let x0 = r.left() + k as f32 * 3.0;
                    ui.painter().rect_filled(
                        Rect::from_min_size(Pos2::new(x0, r.top()), Vec2::new(3.0, 10.0)),
                        CornerRadius::ZERO,
                        rmsd_color(k as f32 / 29.0 * 2.0 * m.cutoff, m.cutoff),
                    );
                }
                ui.label(
                    egui::RichText::new(format!(
                        "0 – {} Å",
                        flexview_core::attributes::fmt_value(2.0 * m.cutoff)
                    ))
                    .size(11.0)
                    .color(TEXT_FAINT),
                );
            });
        });
        let texture = self.texture(ui.ctx(), m);
        let avail = ui.available_size();
        let side = avail.x.min(avail.y - 22.0).max(80.0);
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
        let p = ui.painter_at(rect.expand(2.0));
        p.image(
            texture.id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        let cell = side / n as f32;
        for &s in m.starts.iter().skip(1) {
            let at = s as f32 * cell;
            let stroke = Stroke::new(1.0, Color32::from_rgb(240, 120, 60));
            p.vline(rect.left() + at, rect.y_range(), stroke);
            p.hline(rect.x_range(), rect.top() + at, stroke);
        }
        p.rect_stroke(
            rect,
            CornerRadius::ZERO,
            Stroke::new(1.0, crate::theme::DIVIDER),
            StrokeKind::Outside,
        );
        let name = |id: flexview_core::ModelId| {
            scene
                .get(id)
                .map_or_else(|| "(closed)".to_string(), |m| m.structure.name.clone())
        };
        let mut hovered = None;
        if let Some(pos) = resp.hover_pos() {
            let i = (((pos.y - rect.top()) / cell) as usize).min(n - 1);
            let j = (((pos.x - rect.left()) / cell) as usize).min(n - 1);
            hovered = Some((i, j));
            let cluster = |k: usize| m.starts.iter().rposition(|&s| s <= k).unwrap_or(0) + 1;
            let text = format!(
                "{} {} (cluster {})\n{} {} (cluster {})\nRMSD {:.2} Å",
                m.ids[i],
                name(m.ids[i]),
                cluster(i),
                m.ids[j],
                name(m.ids[j]),
                cluster(j),
                m.rmsd[i * n + j]
            );
            ui.painter().text(
                Pos2::new(rect.left(), rect.bottom() + 4.0),
                Align2::LEFT_TOP,
                text.replace('\n', "   ·   "),
                FontId::proportional(11.5),
                TEXT,
            );
        }
        if let (true, Some((i, j))) = (resp.clicked(), hovered) {
            let (a, b) = (m.ids[i], m.ids[j]);
            if scene.get(a).is_some() && scene.get(b).is_some() {
                out.push(if a == b {
                    format!("hide models; show {a} models; view {a}")
                } else {
                    format!("hide models; show {a} {b} models; matchmaker {b} to {a}; view {a} {b}")
                });
            }
        }
        let _ = resp.on_hover_text_at_pointer(
            "Click: show the two models superposed (diagonal: one model)",
        );
        out
    }
}
