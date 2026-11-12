//! Volume viewer (`ui tool show volume`; opens with the first map): per map
//! a histogram of its values with the contour level as a draggable marker,
//! surface/mesh style, transparency, step, σ levels, color, statistics and
//! saving; with no maps, `molmap` per structure. Dragging changes the level
//! live (the surface recomputes in the background); releasing logs one
//! `volume #n level x` command.

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Pos2, Sense, Stroke, Vec2};
use flexview_core::volume::{MapStats, VolumeStyle, fmt_g3};
use flexview_core::{ModelId, Scene};

use crate::theme::{self, ACCENT, BORDER, TEXT, TEXT_FAINT, TEXT_WEAK};

const HIST_H: f32 = 64.0;

/// What the panel asks the app to do.
pub enum VolumeAction {
    /// Change the level silently (while dragging).
    Preview(ModelId, f32),
    /// Run (and log) a command.
    Command(String),
}

#[derive(Default)]
pub struct VolumePanel {
    /// Cached histogram columns: (stats pointer, width) → heights 0..1.
    columns: Vec<(usize, usize, Vec<f32>)>,
    /// Map whose level marker is being dragged.
    dragging: Option<ModelId>,
    /// Transparency slider values while dragging (map, value).
    transparency: Option<(ModelId, f32)>,
}

impl VolumePanel {
    /// Log-scaled bar heights, one per pixel column.
    fn columns(&mut self, stats: &std::sync::Arc<MapStats>, width: usize) -> Vec<f32> {
        let key = std::sync::Arc::as_ptr(stats) as usize;
        if let Some((_, _, c)) = self
            .columns
            .iter()
            .find(|(k, w, _)| *k == key && *w == width)
        {
            return c.clone();
        }
        let bins = stats.histogram.len();
        let mut cols = vec![0f32; width.max(1)];
        for (b, &count) in stats.histogram.iter().enumerate() {
            let x = b * cols.len() / bins;
            cols[x] += count as f32;
        }
        let max = cols
            .iter()
            .map(|&c| (1.0 + c).ln())
            .fold(0.0, f32::max)
            .max(1e-6);
        let cols: Vec<f32> = cols.iter().map(|&c| (1.0 + c).ln() / max).collect();
        self.columns.retain(|(k, _, _)| *k != key);
        self.columns.push((key, width, cols.clone()));
        if self.columns.len() > 32 {
            self.columns.remove(0);
        }
        cols
    }

    pub fn show(&mut self, ui: &mut egui::Ui, scene: &Scene) -> Vec<VolumeAction> {
        let mut actions = Vec::new();
        let maps: Vec<ModelId> = scene
            .models()
            .iter()
            .filter(|m| m.volume.is_some())
            .map(|m| m.id)
            .collect();
        if maps.is_empty() {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(
                        "No maps open. Open .mrc / .map files, fetch an EMDB entry \
                         (File ▸ Fetch by ID), or simulate one from a structure:",
                    )
                    .color(TEXT_FAINT),
                )
                .wrap(),
            );
            for m in scene.models().iter().filter(|m| m.volume.is_none()) {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!("{} {}", m.id, m.structure.name)).color(TEXT),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let c = format!("molmap {} 6", m.id);
                        if ui
                            .small_button("Simulate at 6 Å")
                            .on_hover_text(&c)
                            .clicked()
                        {
                            actions.push(VolumeAction::Command(c));
                        }
                    });
                });
            }
            return actions;
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for id in maps {
                    self.map_row(ui, scene, id, &mut actions);
                    ui.add_space(6.0);
                }
            });
        actions
    }

    fn map_row(
        &mut self,
        ui: &mut egui::Ui,
        scene: &Scene,
        id: ModelId,
        actions: &mut Vec<VolumeAction>,
    ) {
        let m = scene.get(id).expect("map");
        let v = m.volume.as_ref().expect("map");
        let d = &v.display;
        let stats = &v.stats;
        // Header: visibility, name, level, style.
        ui.horizontal(|ui| {
            let (eye, resp) = ui.allocate_exact_size(Vec2::new(18.0, 16.0), Sense::click());
            crate::widgets::eye_icon(ui.painter(), eye.center(), m.shown, resp.hovered());
            let (chip, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
            ui.painter()
                .rect_filled(chip, CornerRadius::same(2), theme::color32(d.color));
            if resp.on_hover_text("Show / hide").clicked() {
                let verb = if m.shown { "hide" } else { "show" };
                actions.push(VolumeAction::Command(format!("{verb} {id} models")));
            }
            ui.label(egui::RichText::new(format!("{id} {}", m.structure.name)).color(TEXT));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for (label, style, word) in [
                    ("Mesh", VolumeStyle::Mesh, "mesh"),
                    ("Surface", VolumeStyle::Surface, "surface"),
                ] {
                    if ui.selectable_label(d.style == style, label).clicked() && d.style != style {
                        actions.push(VolumeAction::Command(format!("volume {id} style {word}")));
                    }
                }
            });
        });

        // Histogram with the level marker.
        let width = ui.available_width().max(60.0);
        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(width, HIST_H), Sense::click_and_drag());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, CornerRadius::same(4), Color32::from_gray(18));
        p.rect_stroke(
            rect,
            CornerRadius::same(4),
            Stroke::new(1.0, BORDER),
            egui::StrokeKind::Inside,
        );
        let cols = self.columns(stats, width as usize);
        for (x, h) in cols.iter().enumerate() {
            if *h > 0.0 {
                let x0 = rect.left() + x as f32;
                let top = rect.bottom() - 2.0 - h * (HIST_H - 6.0);
                p.line_segment(
                    [
                        Pos2::new(x0 + 0.5, rect.bottom() - 2.0),
                        Pos2::new(x0 + 0.5, top),
                    ],
                    Stroke::new(1.0, TEXT_FAINT),
                );
            }
        }
        let span = (stats.max - stats.min).max(1e-12);
        let value_at =
            |x: f32| stats.min + ((x - rect.left()) / rect.width()).clamp(0.0, 1.0) * span;
        let x_of = |v: f32| rect.left() + ((v - stats.min) / span).clamp(0.0, 1.0) * rect.width();
        let lx = x_of(d.level);
        p.line_segment(
            [
                Pos2::new(lx, rect.top() + 2.0),
                Pos2::new(lx, rect.bottom() - 2.0),
            ],
            Stroke::new(2.0, ACCENT),
        );
        p.circle_filled(Pos2::new(lx, rect.top() + 6.0), 4.0, ACCENT);
        if let Some(pos) = resp.interact_pointer_pos() {
            if resp.drag_started() || resp.clicked() {
                self.dragging = Some(id);
            }
            if self.dragging == Some(id) && (resp.dragged() || resp.clicked()) {
                actions.push(VolumeAction::Preview(id, value_at(pos.x)));
            }
        }
        if (resp.drag_stopped() || resp.clicked()) && self.dragging == Some(id) {
            self.dragging = None;
            let level = resp
                .interact_pointer_pos()
                .map_or(d.level, |p| value_at(p.x));
            actions.push(VolumeAction::Command(format!(
                "volume {id} level {}",
                fmt_g3_precise(level)
            )));
        }
        resp.on_hover_text("Drag to set the contour level");
        p.text(
            Pos2::new(rect.left() + 4.0, rect.top() + 3.0),
            Align2::LEFT_TOP,
            fmt_g3(stats.min),
            FontId::proportional(10.0),
            TEXT_FAINT,
        );
        p.text(
            Pos2::new(rect.right() - 4.0, rect.top() + 3.0),
            Align2::RIGHT_TOP,
            fmt_g3(stats.max),
            FontId::proportional(10.0),
            TEXT_FAINT,
        );

        // Level, σ, transparency, step.
        ui.horizontal(|ui| {
            let sd = if stats.sd > 0.0 {
                format!("  ({:.2} σ)", (d.level - stats.mean) / stats.sd)
            } else {
                String::new()
            };
            ui.label(
                egui::RichText::new(format!("level {}{sd}", fmt_g3(d.level)))
                    .size(12.0)
                    .color(TEXT_WEAK),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.menu_button("More", |ui| {
                    if ui.button("Map statistics").clicked() {
                        ui.close();
                        actions.push(VolumeAction::Command(format!("measure mapstats {id}")));
                    }
                    if ui.button("View").clicked() {
                        ui.close();
                        actions.push(VolumeAction::Command(format!("view {id}")));
                    }
                    if ui.button("Save map…").clicked() {
                        ui.close();
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("MRC map", &["mrc"])
                            .set_file_name(format!("{}.mrc", m.structure.name))
                            .save_file()
                        {
                            actions.push(VolumeAction::Command(format!(
                                "save \"{}\" models {id}",
                                path.display()
                            )));
                        }
                    }
                    ui.separator();
                    if ui.button("Close map").clicked() {
                        ui.close();
                        actions.push(VolumeAction::Command(format!("close {id}")));
                    }
                })
                .response
                .on_hover_text("Statistics, view, save, close");
                ui.menu_button("Color", |ui| {
                    if let Some(name) = crate::widgets::swatch_grid(ui, 8) {
                        ui.close();
                        actions.push(VolumeAction::Command(format!("volume {id} color {name}")));
                    }
                });
                if stats.sd > 0.0 {
                    for s in [3, 2, 1] {
                        if ui
                            .small_button(format!("{s}σ"))
                            .on_hover_text(format!("volume {id} sdLevel {s}"))
                            .clicked()
                        {
                            actions.push(VolumeAction::Command(format!("volume {id} sdLevel {s}")));
                        }
                    }
                }
            });
        });
        // Transparency and step on their own row (no overlap when narrow).
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                egui::ComboBox::from_id_salt(("vol_step", id))
                    .selected_text(format!("step {}", d.step))
                    .width(64.0)
                    .show_ui(ui, |ui| {
                        for s in [1usize, 2, 4, 8] {
                            if ui
                                .selectable_label(d.step == s, format!("step {s}"))
                                .clicked()
                                && d.step != s
                            {
                                actions
                                    .push(VolumeAction::Command(format!("volume {id} step {s}")));
                            }
                        }
                    });
                let current = 1.0 - d.color[3] as f32 / 255.0;
                let mut t = match self.transparency {
                    Some((m, t)) if m == id => t,
                    _ => current,
                };
                let slider = ui.add(
                    egui::Slider::new(&mut t, 0.0..=0.9)
                        .show_value(false)
                        .text("transparency"),
                );
                if slider.changed() {
                    self.transparency = Some((id, t));
                }
                let released = slider.drag_stopped() || (slider.changed() && !slider.dragged());
                if released {
                    self.transparency = None;
                    actions.push(VolumeAction::Command(format!(
                        "volume {id} transparency {:.2}",
                        t
                    )));
                }
            });
        });
    }
}

/// Five significant digits: the logged level reproduces the dragged one.
fn fmt_g3_precise(v: f32) -> String {
    if v == 0.0 || !v.is_finite() {
        return "0".into();
    }
    let mag = v.abs().log10().floor() as i32;
    let decimals = (4 - mag).clamp(0, 12) as usize;
    let s = format!("{v:.decimals$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn logged_levels_keep_five_digits() {
        assert_eq!(super::fmt_g3_precise(0.0024312), "0.0024312");
        assert_eq!(super::fmt_g3_precise(2.37), "2.37");
        assert_eq!(super::fmt_g3_precise(-153.456), "-153.46");
        assert_eq!(super::fmt_g3_precise(0.0), "0");
    }
}
