//! PAE plot window (`alphafold pae`, `ui tool show pae`): the predicted
//! aligned error matrix in ChimeraX's colors (dark green = confident, white
//! = 30 Å), chain dividers, a model menu for switching between models with
//! PAE, and buttons for domain and pLDDT coloring.
//!
//! Hover reports the pair (`/A GLY 23 /A LYS 40 = 3.2`, as ChimeraX) and
//! rings the column residue in 3D. Dragging a box selects its residues: one
//! range on the diagonal, both ranges off the diagonal (as ChimeraX).

use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind,
    TextureHandle, TextureOptions, Vec2,
};
use flexview_core::pae::Pae;
use flexview_core::{ModelId, Scene, Structure};

use crate::theme::{ACCENT, TEXT, TEXT_FAINT, TEXT_WEAK};

/// Largest texture side; bigger matrices are sampled.
const MAX_PIXELS: usize = 1024;

/// ChimeraX `pae` palette: 0 Å dark green → 30 Å white.
pub fn pae_color(p: f32) -> Color32 {
    let f = (p / 30.0).clamp(0.0, 1.0);
    let rb = (30.0 + 225.0 * f * f).round() as u8;
    let g = (70.0 + 185.0 * f.sqrt()).round() as u8;
    Color32::from_rgb(rb, g, rb)
}

#[derive(Default)]
pub struct PaePlot {
    /// Model whose PAE is shown.
    pub model: Option<ModelId>,
    texture: Option<(ModelId, usize, TextureHandle)>,
    /// Residue of the column under the pointer (ringed in 3D).
    pub hovered: Option<(ModelId, u32)>,
    /// Matrix (row, column) where a drag started.
    drag_from: Option<(usize, usize)>,
    /// Selection of the drag in progress (applied live by the app).
    pub preview: Option<crate::sequence::DragPreview>,
}

fn row_name(st: &Structure, pae: &Pae, i: usize) -> String {
    let r = pae.residue(st, i);
    let chain = st.chains.id[st.residues.chain[r] as usize].as_str().trim();
    let mut s = format!(
        "/{chain} {} {}",
        st.residues.name[r].as_str(),
        st.residues.number[r]
    );
    if let flexview_core::pae::PaeRow::Atom(a) = pae.rows[i] {
        s.push(' ');
        s.push_str(st.atoms.name[a as usize].as_str());
    }
    s
}

/// Atom specs for matrix rows `lo..=hi`: one `#1/A:5-20` per chain run.
fn rows_spec(model: ModelId, st: &Structure, pae: &Pae, lo: usize, hi: usize) -> Vec<String> {
    let mut specs = Vec::new();
    let mut run: Option<(usize, usize)> = None; // first, last residue
    let flush = |run: Option<(usize, usize)>, specs: &mut Vec<String>| {
        if let Some((a, b)) = run {
            let chain = st.chains.id[st.residues.chain[a] as usize].as_str().trim();
            let mut s = model.to_string();
            if !chain.is_empty() {
                s.push('/');
                s.push_str(chain);
            }
            let (na, nb) = (st.residues.number[a], st.residues.number[b]);
            if na == nb {
                s.push_str(&format!(":{na}"));
            } else {
                s.push_str(&format!(":{}-{}", na.min(nb), na.max(nb)));
            }
            specs.push(s);
        }
    };
    for i in lo..=hi.min(pae.n - 1) {
        let r = pae.residue(st, i);
        run = match run {
            Some((a, b)) if r == b => Some((a, b)),
            Some((a, b)) if r == b + 1 && st.residues.chain[r] == st.residues.chain[b] => {
                Some((a, r))
            }
            other => {
                flush(other, &mut specs);
                Some((r, r))
            }
        };
    }
    flush(run, &mut specs);
    specs
}

impl PaePlot {
    fn texture(&mut self, ctx: &egui::Context, id: ModelId, pae: &Arc<Pae>) -> TextureHandle {
        let key = Arc::as_ptr(pae) as usize;
        if let Some((m, k, t)) = &self.texture {
            if *m == id && *k == key {
                return t.clone();
            }
        }
        let side = pae.n.clamp(1, MAX_PIXELS);
        let mut pixels = Vec::with_capacity(side * side);
        for y in 0..side {
            let i = y * pae.n / side;
            for x in 0..side {
                let j = x * pae.n / side;
                pixels.push(pae_color(pae.get(i, j)));
            }
        }
        let image = ColorImage::new([side, side], pixels);
        let t = ctx.load_texture("pae_plot", image, TextureOptions::NEAREST);
        self.texture = Some((id, key, t.clone()));
        t
    }

    /// Draw the window contents. Returns commands to run.
    pub fn show(&mut self, ui: &mut egui::Ui, scene: &Scene) -> Vec<String> {
        let mut commands = Vec::new();
        self.hovered = None;
        let previous = self.preview.take();
        let with_pae: Vec<ModelId> = scene
            .models()
            .iter()
            .filter(|m| m.pae.is_some())
            .map(|m| m.id)
            .collect();
        if self.model.is_none_or(|id| !with_pae.contains(&id)) {
            self.model = with_pae.first().copied();
        }
        let Some(id) = self.model else {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(
                        "No PAE loaded. Load reads the JSON next to the model file \
                         (AlphaFold DB, ColabFold, AlphaFold 3); From file picks one.",
                    )
                    .color(TEXT_FAINT),
                )
                .wrap(),
            );
            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .auto_shrink([false, true])
                .max_height(ui.available_height())
                .show(ui, |ui| {
                    for m in scene.models().iter().filter(|m| m.volume.is_none()) {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!("{} {}", m.id, m.structure.name))
                                    .color(TEXT),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.small_button("From file…").clicked() {
                                        if let Some(path) = rfd::FileDialog::new()
                                            .add_filter("PAE JSON", &["json"])
                                            .pick_file()
                                        {
                                            commands.push(format!(
                                                "alphafold pae {} file \"{}\"",
                                                m.id,
                                                path.display()
                                            ));
                                        }
                                    }
                                    if ui
                                        .small_button("Load")
                                        .on_hover_text(format!("alphafold pae {}", m.id))
                                        .clicked()
                                    {
                                        commands.push(format!("alphafold pae {}", m.id));
                                    }
                                },
                            );
                        });
                    }
                });
            return commands;
        };
        let m = scene.get(id).expect("model with PAE");
        let pae = m.pae.clone().expect("has PAE");
        let st = &m.structure;

        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("pae_model")
                .selected_text(format!("{id} {}", st.name))
                .width(200.0)
                .show_ui(ui, |ui| {
                    for &other in &with_pae {
                        let name = scene.get(other).map_or("", |m| m.structure.name.as_str());
                        ui.selectable_value(
                            &mut self.model,
                            Some(other),
                            format!("{other} {name}"),
                        );
                    }
                });
            if ui
                .small_button("Color domains")
                .on_hover_text("alphafold pae colorDomains true")
                .clicked()
            {
                commands.push(format!("alphafold pae {id} colorDomains true plot false"));
            }
            if ui
                .small_button("Color pLDDT")
                .on_hover_text("color bfactor palette alphafold")
                .clicked()
            {
                commands.push(format!("color bfactor {id} palette alphafold"));
            }
        });

        let texture = self.texture(ui.ctx(), id, &pae);
        let avail = ui.available_size();
        let side = avail.x.min(avail.y - 44.0).max(80.0);
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(side), Sense::click_and_drag());
        let painter = ui.painter_at(rect.expand(2.0));
        painter.image(
            texture.id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        let n = pae.n as f32;
        let at = |i: usize| i as f32 / n * side;
        for c in pae.chain_starts(st) {
            let x = rect.left() + at(c);
            let y = rect.top() + at(c);
            let stroke = Stroke::new(1.0, Color32::from_gray(20));
            painter.line_segment(
                [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
                stroke,
            );
        }
        // Pointer → (row, column).
        let cell = |p: Pos2| -> (usize, usize) {
            let f = |v: f32| ((v / side * n) as usize).min(pae.n - 1);
            (
                f((p.y - rect.top()).clamp(0.0, side - 0.01)),
                f((p.x - rect.left()).clamp(0.0, side - 0.01)),
            )
        };
        let info = response.hover_pos().filter(|p| rect.contains(*p)).map(|p| {
            let (i, j) = cell(p);
            self.hovered = Some((id, pae.residue(st, j) as u32));
            // ChimeraX order: column, row = value.
            format!(
                "{} {} = {:.1}",
                row_name(st, &pae, j),
                row_name(st, &pae, i),
                pae.get(i, j)
            )
        });

        if response.drag_started() {
            self.drag_from = response.interact_pointer_pos().map(cell);
        }
        let current = response.interact_pointer_pos().map(cell);
        if let (Some((i0, j0)), Some((i1, j1))) = (self.drag_from, current) {
            let (c1, c2) = (j0.min(j1), j0.max(j1));
            let (r1, r2) = (i0.min(i1), i0.max(i1));
            // Off the diagonal: both ranges; on it: one covering range.
            let off_diagonal = c2 < r1 || r2 < c1;
            let ranges = if off_diagonal {
                vec![(c1, c2), (r1, r2)]
            } else {
                vec![(c1.min(r1), c2.max(r2))]
            };
            let specs: Vec<String> = ranges
                .into_iter()
                .flat_map(|(lo, hi)| rows_spec(id, st, &pae, lo, hi))
                .collect();
            if response.dragged() {
                self.hovered = None;
                self.preview = (!specs.is_empty())
                    .then(|| crate::sequence::DragPreview {
                        spec: specs.join(" | "),
                        add: false,
                    })
                    .or(previous);
                let b = Rect::from_min_max(
                    Pos2::new(rect.left() + at(c1), rect.top() + at(r1)),
                    Pos2::new(rect.left() + at(c2 + 1), rect.top() + at(r2 + 1)),
                );
                painter.rect_stroke(
                    b,
                    CornerRadius::ZERO,
                    Stroke::new(1.5, ACCENT),
                    StrokeKind::Outside,
                );
            }
            if response.drag_stopped() {
                self.drag_from = None;
                if !specs.is_empty() {
                    commands.push(format!("select {}", specs.join(" | ")));
                }
            }
        }

        // Info line and color key.
        ui.horizontal(|ui| {
            let (bar, _) = ui.allocate_exact_size(Vec2::new(120.0, 12.0), Sense::hover());
            let p = ui.painter();
            for k in 0..60 {
                let x0 = bar.left() + k as f32 * 2.0;
                p.rect_filled(
                    Rect::from_min_size(Pos2::new(x0, bar.top()), Vec2::new(2.0, bar.height())),
                    CornerRadius::ZERO,
                    pae_color(k as f32 * 0.5),
                );
            }
            p.text(
                Pos2::new(bar.left(), bar.bottom() + 1.0),
                Align2::LEFT_TOP,
                "0",
                FontId::proportional(10.0),
                TEXT_FAINT,
            );
            p.text(
                Pos2::new(bar.right(), bar.bottom() + 1.0),
                Align2::RIGHT_TOP,
                "30 Å",
                FontId::proportional(10.0),
                TEXT_FAINT,
            );
            match info {
                Some(text) => ui.label(egui::RichText::new(text).size(12.0).color(TEXT)),
                None => ui.label(
                    egui::RichText::new(format!("{}×{} · drag to select", pae.n, pae.n))
                        .size(12.0)
                        .color(TEXT_WEAK),
                ),
            };
        });
        ui.add_space(14.0);
        commands
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chimerax_pae_colors() {
        assert_eq!(pae_color(0.0), Color32::from_rgb(30, 70, 30));
        assert_eq!(pae_color(30.0), Color32::from_rgb(255, 255, 255));
        assert_eq!(pae_color(99.0), pae_color(30.0));
    }
}
