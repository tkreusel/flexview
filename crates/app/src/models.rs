//! Model panel: an outliner with one compact row per model (visibility,
//! color, id, name, length), collapsible groups for submodels, a name
//! filter for long design lists, and the sortable metrics table.
//!
//! Click a row to view the model, double-click to show only it,
//! right-click for everything else (color, display, superposition, PAE,
//! assemblies, close). All actions are commands.

use std::collections::HashSet;

use eframe::egui::{self, Align, Color32, CornerRadius, FontId, Layout, Pos2, Sense, Stroke, Vec2};
use flexview_core::{Model, ModelId, Scene};

use crate::theme::{self, TEXT, TEXT_FAINT, TEXT_WEAK};
use crate::widgets::{self, menu_cmd, quoted};

const ROW_H: f32 = 26.0;

/// Column the model table is sorted by.
#[derive(Clone, PartialEq, Eq)]
enum SortKey {
    Id,
    Name,
    Length,
    Plddt,
    Rmsd,
    Score(String),
}

pub struct ModelPanel {
    /// Top-level numbers of submodel groups the user expanded.
    expanded: HashSet<u32>,
    /// Sortable metrics table instead of the outliner.
    pub table_view: bool,
    sort_key: SortKey,
    sort_ascending: bool,
    /// Score columns of the table; `None` = the first two.
    pub score_columns: Option<Vec<String>>,
    /// Name filter (case-insensitive substring).
    filter: String,
}

impl Default for ModelPanel {
    fn default() -> Self {
        ModelPanel {
            expanded: HashSet::new(),
            table_view: false,
            sort_key: SortKey::Id,
            sort_ascending: true,
            score_columns: None,
            filter: String::new(),
        }
    }
}

impl ModelPanel {
    fn matches(&self, m: &Model) -> bool {
        let f = self.filter.trim();
        f.is_empty()
            || m.structure.name.to_lowercase().contains(&f.to_lowercase())
            || m.id.to_string() == f
            || m.id.to_string().trim_start_matches('#') == f
    }

    pub fn show(&mut self, ui: &mut egui::Ui, scene: &Scene) -> Vec<String> {
        let mut commands = Vec::new();
        let n = scene.models().len();
        ui.horizontal(|ui| {
            ui.label(theme::view_title("Models"));
            if n > 0 {
                widgets::count_badge(ui, n);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 1.0;
                for (label, table) in [("Table", true), ("List", false)] {
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new(label).size(11.5))
                                .selected(self.table_view == table)
                                .min_size(Vec2::new(0.0, 18.0)),
                        )
                        .on_hover_text(if table {
                            "Metrics table: length, mean pLDDT, RMSD (ui models table)"
                        } else {
                            "Model list (ui models cards)"
                        })
                        .clicked()
                    {
                        self.table_view = table;
                    }
                }
            });
        });
        if n == 0 {
            ui.add_space(8.0);
            widgets::hint(
                ui,
                "No models. Drop files on the window, or use File ▸ Open (Ctrl+O) \
                 or File ▸ Fetch by ID.",
            );
            return commands;
        }
        // Right to left: the buttons first, the field takes the rest (a
        // field sized from a guess at the buttons' width grew the panel).
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                // Show/hide everything that passes the filter.
                let visible: Vec<ModelId> = scene
                    .models()
                    .iter()
                    .filter(|m| self.matches(m))
                    .map(|m| m.id)
                    .collect();
                let spec = if self.filter.trim().is_empty() {
                    String::new()
                } else {
                    visible
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(" ")
                };
                let any = !visible.is_empty();
                for (label, verb) in [("Hide", "hide"), ("Show", "show")] {
                    if ui
                        .add_enabled(
                            any,
                            egui::Button::new(egui::RichText::new(label).size(11.5)),
                        )
                        .on_hover_text(format!("{label} all listed models"))
                        .clicked()
                    {
                        commands.push(widgets::cmd(&[verb, &spec, "models"]));
                    }
                }
                ui.add_space(4.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.filter)
                        .hint_text("Filter by name or #id")
                        .desired_width(ui.available_width()),
                );
            })
        });
        ui.add_space(2.0);
        if self.table_view {
            self.table(ui, scene, &mut commands);
        } else {
            self.outliner(ui, scene, &mut commands);
        }
        commands
    }

    fn outliner(&mut self, ui: &mut egui::Ui, scene: &Scene, commands: &mut Vec<String>) {
        let mut toggle_group = None;
        let models = scene.models();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                let mut i = 0;
                while i < models.len() {
                    let m = &models[i];
                    if m.id.sub == 0 {
                        if self.matches(m) {
                            model_row(ui, scene, m, 0.0, commands);
                        }
                        i += 1;
                        continue;
                    }
                    // Submodels of one number (an ensemble, an assembly).
                    let top = m.id.top;
                    let end = models[i..]
                        .iter()
                        .position(|x| x.id.top != top)
                        .map_or(models.len(), |k| i + k);
                    let members: Vec<&Model> =
                        models[i..end].iter().filter(|m| self.matches(m)).collect();
                    i = end;
                    if members.is_empty() {
                        continue;
                    }
                    let open = self.expanded.contains(&top) || !self.filter.trim().is_empty();
                    if group_row(ui, scene, &members, open, commands) {
                        toggle_group = Some(top);
                    }
                    if open {
                        for m in members {
                            model_row(ui, scene, m, 14.0, commands);
                        }
                    }
                }
            });
        if let Some(top) = toggle_group {
            if !self.expanded.remove(&top) {
                self.expanded.insert(top);
            }
        }
    }

    /// Score names over all models, in first-seen order.
    fn score_names(scene: &Scene) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for m in scene.models() {
            for k in m.scores.keys() {
                if !names.contains(k) {
                    names.push(k.clone());
                }
            }
        }
        names
    }

    /// Score columns to show: the chosen ones that exist; by default the
    /// first two (`iptm`, `ptm` and the like first).
    fn visible_scores(&self, all: &[String]) -> Vec<String> {
        if let Some(chosen) = &self.score_columns {
            return chosen.iter().filter(|c| all.contains(c)).cloned().collect();
        }
        let preferred = ["iptm", "ptm", "ranking_score", "confidence_score"];
        let mut v: Vec<String> = preferred
            .iter()
            .filter_map(|p| all.iter().find(|a| a.eq_ignore_ascii_case(p)).cloned())
            .collect();
        let rest: Vec<String> = all.iter().filter(|a| !v.contains(a)).cloned().collect();
        v.extend(rest);
        v.truncate(2);
        v
    }

    /// "Columns" menu: which scores the table shows.
    fn columns_menu(&mut self, ui: &mut egui::Ui, all: &[String]) {
        if all.is_empty() {
            ui.label(
                egui::RichText::new(
                    "No scores loaded. File ▸ Load attributes or scores, or\n\
                     File ▸ Read confidence scores (AlphaFold, Boltz, ColabFold).",
                )
                .color(TEXT_FAINT),
            );
            return;
        }
        let mut visible = self.visible_scores(all);
        for name in all {
            let mut on = visible.contains(name);
            if ui.checkbox(&mut on, name).changed() {
                if on {
                    visible.push(name.clone());
                } else {
                    visible.retain(|v| v != name);
                }
                // Keep the order of `all`.
                visible.sort_by_key(|v| all.iter().position(|a| a == v));
                self.score_columns = Some(visible.clone());
            }
        }
    }

    /// Sortable table: length, mean pLDDT, RMSD and score columns.
    fn table(&mut self, ui: &mut egui::Ui, scene: &Scene, commands: &mut Vec<String>) {
        use flexview_core::metrics::metrics;
        let all_scores = Self::score_names(scene);
        let scores = self.visible_scores(&all_scores);
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(if all_scores.is_empty() {
                    "Metrics".to_string()
                } else {
                    format!("{} score columns", scores.len())
                })
                .size(11.5)
                .color(TEXT_FAINT),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button(egui::RichText::new("Columns ▾").size(11.5), |ui| {
                    self.columns_menu(ui, &all_scores)
                })
                .response
                .on_hover_text("Score columns to show (from defattr / scores)");
            });
        });
        let mut rows: Vec<(&Model, flexview_core::metrics::ModelMetrics)> = scene
            .models()
            .iter()
            .filter(|m| self.matches(m))
            .map(|m| (m, metrics(m)))
            .collect();
        let key = self.sort_key.clone();
        let nan_last = |v: Option<f32>| v.unwrap_or(f32::NAN);
        rows.sort_by(|(a, ma), (b, mb)| {
            let ord = match &key {
                SortKey::Id => a.id.cmp(&b.id),
                SortKey::Name => natural(&a.structure.name, &b.structure.name),
                SortKey::Length => ma.residues.cmp(&mb.residues),
                SortKey::Plddt => nan_last(ma.plddt).total_cmp(&nan_last(mb.plddt)),
                SortKey::Rmsd => {
                    nan_last(ma.rmsd.map(|r| r.1)).total_cmp(&nan_last(mb.rmsd.map(|r| r.1)))
                }
                SortKey::Score(k) => nan_last(a.scores.get(k).copied())
                    .total_cmp(&nan_last(b.scores.get(k).copied())),
            };
            ord.then(a.id.cmp(&b.id))
        });
        if !self.sort_ascending {
            // Missing values stay last either way.
            rows.reverse();
            let missing = |(m, x): &(&Model, flexview_core::metrics::ModelMetrics)| match &key {
                SortKey::Plddt => x.plddt.is_none(),
                SortKey::Rmsd => x.rmsd.is_none(),
                SortKey::Score(k) => !m.scores.contains_key(k),
                _ => false,
            };
            rows.sort_by_key(|r| missing(r));
        }
        let width = ui.available_width();
        let cols = TableCols::new(width, &scores);
        // Header.
        let (hrect, _) = ui.allocate_exact_size(Vec2::new(width, 22.0), Sense::hover());
        ui.painter().hline(
            hrect.x_range(),
            hrect.bottom() - 0.5,
            Stroke::new(1.0, theme::DIVIDER),
        );
        for (k, label, (x0, x1), right) in cols.headers() {
            let r =
                egui::Rect::from_x_y_ranges(hrect.left() + x0..=hrect.left() + x1, hrect.y_range());
            let resp = ui.interact(r, ui.scope_id().with(("sort", &label)), Sense::click());
            let active = self.sort_key == k;
            let text = if active {
                format!("{label} {}", if self.sort_ascending { "▴" } else { "▾" })
            } else {
                label.clone()
            };
            let color = if active || resp.hovered() {
                TEXT
            } else {
                TEXT_WEAK
            };
            let (anchor, pos) = if right {
                (
                    egui::Align2::RIGHT_CENTER,
                    Pos2::new(r.right() - 4.0, r.center().y),
                )
            } else {
                (
                    egui::Align2::LEFT_CENTER,
                    Pos2::new(r.left() + 4.0, r.center().y),
                )
            };
            let galley = truncated(
                ui,
                &text,
                r.width() - 6.0,
                FontId::proportional(11.5),
                color,
            );
            let pos = match anchor {
                egui::Align2::RIGHT_CENTER => {
                    pos - Vec2::new(galley.size().x, galley.size().y / 2.0)
                }
                _ => pos - Vec2::new(0.0, galley.size().y / 2.0),
            };
            ui.painter().galley(pos, galley, color);
            if resp.on_hover_text(format!("Sort by {label}")).clicked() {
                if active {
                    self.sort_ascending = !self.sort_ascending;
                } else {
                    // Higher is better for confidence-like columns.
                    self.sort_ascending = !matches!(k, SortKey::Plddt)
                        && !matches!(&k, SortKey::Score(n) if !lower_is_better(n));
                    self.sort_key = k;
                }
            }
        }
        let stops = flexview_core::Palette::builtin("alphafold")
            .map(|p| p.stops((0.0, 100.0)))
            .unwrap_or_default();
        let row_h = 22.0;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, row_h, rows.len(), |ui, range| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (idx, (m, x)) in rows[range.clone()].iter().enumerate() {
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(width, row_h), Sense::click());
                    let p = ui.painter();
                    if resp.hovered() {
                        p.rect_filled(rect, CornerRadius::same(3), theme::HOVER);
                    } else if (range.start + idx) % 2 == 1 {
                        p.rect_filled(rect, CornerRadius::ZERO, Color32::from_white_alpha(4));
                    }
                    if scene.selection.mask(m.id).is_some() {
                        p.rect_filled(
                            egui::Rect::from_min_size(rect.min, Vec2::new(2.0, rect.height())),
                            CornerRadius::ZERO,
                            theme::SELECTED,
                        );
                    }
                    let y = rect.center().y;
                    let at = |x: f32| rect.left() + x;
                    // Visibility: model color filled when shown.
                    let dot = Pos2::new(at(9.0), y);
                    if m.shown {
                        p.rect_filled(
                            egui::Rect::from_center_size(dot, Vec2::splat(9.0)),
                            CornerRadius::same(2),
                            theme::color32(m.color),
                        );
                    } else {
                        p.rect_stroke(
                            egui::Rect::from_center_size(dot, Vec2::splat(8.0)),
                            CornerRadius::same(2),
                            Stroke::new(1.0, theme::color32(m.color)),
                            egui::StrokeKind::Inside,
                        );
                    }
                    let dim = |c: Color32| if m.shown { c } else { c.gamma_multiply(0.5) };
                    let text = |x: f32, s: String, color: Color32, right: bool| {
                        let (anchor, px) = if right {
                            (egui::Align2::RIGHT_CENTER, x - 4.0)
                        } else {
                            (egui::Align2::LEFT_CENTER, x + 4.0)
                        };
                        p.text(Pos2::new(px, y), anchor, s, FontId::monospace(11.5), color);
                    };
                    text(at(cols.id.0), m.id.to_string(), dim(TEXT_FAINT), false);
                    let name = truncated(
                        ui,
                        &m.structure.name,
                        cols.name.1 - cols.name.0 - 8.0,
                        FontId::proportional(12.5),
                        dim(TEXT),
                    );
                    p.galley(
                        Pos2::new(at(cols.name.0) + 4.0, y - name.size().y / 2.0),
                        name,
                        TEXT,
                    );
                    text(at(cols.len.1), x.residues.to_string(), dim(TEXT_WEAK), true);
                    if let Some(v) = x.plddt {
                        let c = flexview_core::Palette::map(&stops, v);
                        let chip = egui::Rect::from_center_size(
                            Pos2::new(at(cols.plddt.0) + 7.0, y),
                            Vec2::new(4.0, 12.0),
                        );
                        p.rect_filled(chip, CornerRadius::same(1), theme::color32(c));
                        text(at(cols.plddt.1), format!("{v:.1}"), dim(TEXT), true);
                    }
                    if let Some((_, r)) = x.rmsd {
                        text(at(cols.rmsd.1), format!("{r:.2}"), dim(TEXT_WEAK), true);
                    }
                    for (name, (_, x1)) in &cols.scores {
                        if let Some(v) = m.scores.get(name) {
                            text(
                                at(*x1),
                                flexview_core::attributes::fmt_value(*v),
                                dim(TEXT),
                                true,
                            );
                        }
                    }
                    let id = m.id;
                    let resp = resp.on_hover_text(format!(
                        "{}\nClick: view · Double-click: show only · Right-click: actions",
                        m.structure.name
                    ));
                    if resp.double_clicked() {
                        commands.push(show_only(id));
                    } else if resp.clicked() {
                        commands.push(format!("view {id}"));
                    }
                    resp.context_menu(|ui| model_menu(ui, scene, m, commands));
                }
            });
    }
}

/// Scores where smaller is better (errors, energies, RMSDs), sorted
/// ascending on the first click.
fn lower_is_better(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    [
        "pae", "rmsd", "score", "energy", "dg", "ddg", "clash", "disorder",
    ]
    .iter()
    .any(|k| n.contains(k))
        && !n.contains("ranking_score")
        && !n.contains("confidence")
}

fn show_only(id: ModelId) -> String {
    format!("hide models; show {id} models; view {id}")
}

fn truncated(
    ui: &egui::Ui,
    text: &str,
    width: f32,
    font: FontId,
    color: Color32,
) -> std::sync::Arc<egui::Galley> {
    let job = egui::text::LayoutJob {
        wrap: egui::text::TextWrapping::truncate_at_width(width.max(10.0)),
        ..egui::text::LayoutJob::single_section(
            text.to_string(),
            egui::TextFormat::simple(font, color),
        )
    };
    ui.fonts_mut(|f| f.layout_job(job))
}

/// Short description of a model for the right column and tooltip.
fn model_info(m: &Model) -> (String, String) {
    let st = &m.structure;
    match &m.volume {
        Some(v) => {
            let g = &v.grid;
            (
                "map".into(),
                format!(
                    "Map {}×{}×{}, {} Å voxels, level {}",
                    g.size[0],
                    g.size[1],
                    g.size[2],
                    flexview_core::volume::fmt_g3(g.step.x),
                    flexview_core::volume::fmt_g3(v.display.level)
                ),
            )
        }
        None => {
            let chains = {
                let mut ids: Vec<_> = st.chains.id.iter().collect();
                ids.sort();
                ids.dedup();
                ids.len()
            };
            let mut tip = format!(
                "{} chain{}, {} residues, {} atoms",
                chains,
                if chains == 1 { "" } else { "s" },
                widgets::thousands(st.residues.len()),
                widgets::thousands(st.atoms.len())
            );
            if let Some((to, r)) = m.rmsd {
                tip.push_str(&format!("\nRMSD to {to}: {r:.2} Å"));
            }
            if m.pae.is_some() {
                tip.push_str("\nPAE loaded");
            }
            (widgets::thousands(st.residues.len()), tip)
        }
    }
}

/// One model as a list row: eye, color, id, name, length.
fn model_row(ui: &mut egui::Ui, scene: &Scene, m: &Model, indent: f32, commands: &mut Vec<String>) {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, ROW_H), Sense::click());
    let id = m.id;
    let selected = scene.selection.mask(id).is_some();
    let p = ui.painter();
    widgets::row_fill(p, rect, resp.hovered(), false);
    if selected {
        p.rect_filled(
            egui::Rect::from_min_size(rect.min, Vec2::new(2.0, rect.height())),
            CornerRadius::ZERO,
            theme::SELECTED,
        );
    }
    let y = rect.center().y;
    let x0 = rect.left() + indent;

    // Visibility toggle.
    let eye = egui::Rect::from_center_size(Pos2::new(x0 + 13.0, y), Vec2::new(22.0, ROW_H));
    let eye_resp = ui.interact(eye, ui.scope_id().with(("eye", id)), Sense::click());
    widgets::eye_icon(p, eye.center(), m.shown, eye_resp.hovered());
    let eye_resp = eye_resp.on_hover_text(if m.shown { "Hide model" } else { "Show model" });
    if eye_resp.clicked() {
        let verb = if m.shown { "hide" } else { "show" };
        commands.push(format!("{verb} {id} models"));
    }

    // Model color.
    let chip = egui::Rect::from_center_size(Pos2::new(x0 + 32.0, y), Vec2::splat(9.0));
    let mut color = theme::color32(m.color);
    if !m.shown {
        color = color.gamma_multiply(0.45);
    }
    p.rect_filled(chip, CornerRadius::same(2), color);

    let dim = |c: Color32| if m.shown { c } else { c.gamma_multiply(0.55) };
    let id_text = p.layout_no_wrap(id.to_string(), FontId::monospace(11.5), dim(TEXT_FAINT));
    let id_x = chip.right() + 7.0;
    let id_w = id_text.size().x;
    p.galley(
        Pos2::new(id_x, y - id_text.size().y / 2.0),
        id_text,
        TEXT_FAINT,
    );

    let (right, tip) = model_info(m);
    let right_text = p.layout_no_wrap(right, FontId::proportional(11.5), dim(TEXT_FAINT));
    let right_x = rect.right() - 6.0 - right_text.size().x;
    p.galley(
        Pos2::new(right_x, y - right_text.size().y / 2.0),
        right_text,
        TEXT_FAINT,
    );
    let name_x = id_x + id_w.max(18.0) + 6.0;
    let name = truncated(
        ui,
        &m.structure.name,
        right_x - name_x - 8.0,
        FontId::proportional(12.5),
        dim(TEXT),
    );
    ui.painter()
        .galley(Pos2::new(name_x, y - name.size().y / 2.0), name, TEXT);

    let resp = resp.on_hover_text(format!(
        "{} {}\n{tip}\nClick: view · Double-click: show only · Right-click: actions",
        id, m.structure.name
    ));
    if resp.double_clicked() {
        commands.push(show_only(id));
    } else if resp.clicked() && !eye_resp.hovered() {
        commands.push(format!("view {id}"));
    }
    resp.context_menu(|ui| model_menu(ui, scene, m, commands));
}

/// Row for a group of submodels (`#2.1-38`): disclosure triangle, group
/// visibility, name and count. Returns true when it should toggle open.
fn group_row(
    ui: &mut egui::Ui,
    scene: &Scene,
    members: &[&Model],
    open: bool,
    commands: &mut Vec<String>,
) -> bool {
    let first = members[0];
    let top = first.id.top;
    let shown = members.iter().filter(|m| m.shown).count();
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, ROW_H), Sense::click());
    let p = ui.painter();
    widgets::row_fill(p, rect, resp.hovered(), false);
    if members.iter().any(|m| scene.selection.mask(m.id).is_some()) {
        p.rect_filled(
            egui::Rect::from_min_size(rect.min, Vec2::new(2.0, rect.height())),
            CornerRadius::ZERO,
            theme::SELECTED,
        );
    }
    let y = rect.center().y;
    let eye =
        egui::Rect::from_center_size(Pos2::new(rect.left() + 13.0, y), Vec2::new(22.0, ROW_H));
    let eye_resp = ui.interact(eye, ui.scope_id().with(("group eye", top)), Sense::click());
    widgets::eye_icon(p, eye.center(), shown > 0, eye_resp.hovered());
    let eye_resp = eye_resp.on_hover_text(if shown > 0 {
        "Hide all models of the group"
    } else {
        "Show all models of the group"
    });
    if eye_resp.clicked() {
        let verb = if shown > 0 { "hide" } else { "show" };
        commands.push(format!("{verb} #{top} models"));
    }
    // Disclosure triangle in place of the color chip's left margin.
    let c = Pos2::new(rect.left() + 30.0, y);
    let s = 3.5;
    let pts = if open {
        vec![
            c + Vec2::new(-s, -s * 0.6),
            c + Vec2::new(s, -s * 0.6),
            c + Vec2::new(0.0, s * 0.8),
        ]
    } else {
        vec![
            c + Vec2::new(-s * 0.6, -s),
            c + Vec2::new(-s * 0.6, s),
            c + Vec2::new(s * 0.8, 0.0),
        ]
    };
    p.add(egui::Shape::convex_polygon(pts, TEXT_WEAK, Stroke::NONE));
    let chip = egui::Rect::from_center_size(Pos2::new(rect.left() + 42.0, y), Vec2::splat(9.0));
    p.rect_filled(chip, CornerRadius::same(2), theme::color32(first.color));

    let id_text = p.layout_no_wrap(format!("#{top}"), FontId::monospace(11.5), TEXT_FAINT);
    let id_x = chip.right() + 7.0;
    let id_w = id_text.size().x;
    p.galley(
        Pos2::new(id_x, y - id_text.size().y / 2.0),
        id_text,
        TEXT_FAINT,
    );
    let count = if shown == members.len() {
        format!("{} models", members.len())
    } else {
        format!("{shown}/{} shown", members.len())
    };
    let right_text = p.layout_no_wrap(count, FontId::proportional(11.5), TEXT_FAINT);
    let right_x = rect.right() - 6.0 - right_text.size().x;
    p.galley(
        Pos2::new(right_x, y - right_text.size().y / 2.0),
        right_text,
        TEXT_FAINT,
    );
    let name_x = id_x + id_w + 6.0;
    let name = truncated(
        ui,
        &first.structure.name,
        right_x - name_x - 8.0,
        FontId::proportional(12.5),
        TEXT,
    );
    ui.painter()
        .galley(Pos2::new(name_x, y - name.size().y / 2.0), name, TEXT);

    let resp = resp.on_hover_text("Click: expand · Double-click: view all · Right-click: actions");
    let mut toggle = false;
    if resp.double_clicked() {
        commands.push(format!("view #{top}"));
    } else if resp.clicked() && !eye_resp.hovered() {
        toggle = true;
    }
    resp.context_menu(|ui| {
        let g = format!("#{top}");
        menu_cmd(ui, "View all", format!("view {g}"), commands);
        menu_cmd(ui, "Show all", format!("show {g} models"), commands);
        menu_cmd(
            ui,
            "Show first only",
            format!("hide {g} models; show {} models", first.id),
            commands,
        );
        menu_cmd(
            ui,
            "Play through (mseries)",
            format!("mseries {g}"),
            commands,
        );
        ui.separator();
        menu_cmd(
            ui,
            "Superpose on first",
            format!("matchmaker {g} to {}", first.id),
            commands,
        );
        menu_cmd(ui, "Tile", format!("tile {g}"), commands);
        ui.menu_button("Color", |ui| color_menu(ui, &g, commands));
        menu_cmd(ui, "Select", format!("select {g}"), commands);
        ui.separator();
        menu_cmd(ui, "Close group", format!("close {g}"), commands);
    });
    toggle
}

/// Coloring choices for one spec (model context menus, viewport menu).
pub fn color_menu(ui: &mut egui::Ui, spec: &str, commands: &mut Vec<String>) {
    use widgets::cmd;
    menu_cmd(
        ui,
        "pLDDT / B-factor (AlphaFold)",
        cmd(&["color bfactor", spec, "palette alphafold"]),
        commands,
    );
    menu_cmd(ui, "By chain", cmd(&["color bychain", spec]), commands);
    menu_cmd(ui, "Rainbow", cmd(&["rainbow", spec]), commands);
    menu_cmd(ui, "Heteroatoms", cmd(&["color byhetero", spec]), commands);
    menu_cmd(ui, "By element", cmd(&["color byelement", spec]), commands);
    menu_cmd(
        ui,
        "Hydrophobicity",
        cmd(&["color byhydrophobicity", spec]),
        commands,
    );
    ui.separator();
    if let Some(name) = widgets::swatch_grid(ui, 8) {
        ui.close();
        commands.push(cmd(&["color", spec, name]));
    }
}

/// Display choices for one spec.
pub fn display_menu(ui: &mut egui::Ui, spec: &str, commands: &mut Vec<String>) {
    use widgets::cmd;
    let and = |k: &str| {
        if spec.is_empty() {
            k.to_string()
        } else {
            format!("{spec} & {k}")
        }
    };
    menu_cmd(ui, "Show cartoon", cmd(&["cartoon", spec]), commands);
    menu_cmd(ui, "Hide cartoon", cmd(&["cartoon hide", spec]), commands);
    menu_cmd(ui, "Show atoms", cmd(&["show", spec, "atoms"]), commands);
    menu_cmd(ui, "Hide atoms", cmd(&["hide", spec, "atoms"]), commands);
    menu_cmd(
        ui,
        "Show side chains",
        cmd(&["show", &and("sidechain"), "atoms"]),
        commands,
    );
    menu_cmd(
        ui,
        "Show ligands",
        cmd(&["show", &and("(ligand | ions)"), "atoms"]),
        commands,
    );
    ui.separator();
    menu_cmd(ui, "Sticks", cmd(&["style", spec, "stick"]), commands);
    menu_cmd(
        ui,
        "Ball and stick",
        cmd(&["style", spec, "ball"]),
        commands,
    );
    menu_cmd(ui, "Spheres", cmd(&["style", spec, "sphere"]), commands);
    ui.separator();
    menu_cmd(ui, "Show surface", cmd(&["surface", spec]), commands);
    menu_cmd(ui, "Hide surface", cmd(&["surface hide", spec]), commands);
}

/// Context menu of one model row.
fn model_menu(ui: &mut egui::Ui, scene: &Scene, m: &Model, commands: &mut Vec<String>) {
    let id = m.id;
    let s = id.to_string();
    ui.label(theme::section_label(&format!("{id} {}", m.structure.name)));
    menu_cmd(ui, "View", format!("view {id}"), commands);
    menu_cmd(ui, "Show only this", show_only(id), commands);
    menu_cmd(
        ui,
        if m.shown { "Hide" } else { "Show" },
        format!("{} {id} models", if m.shown { "hide" } else { "show" }),
        commands,
    );
    ui.separator();
    if m.volume.is_some() {
        menu_cmd(
            ui,
            "Volume viewer",
            "ui tool show volume".to_string(),
            commands,
        );
        ui.menu_button("Color", |ui| {
            if let Some(name) = widgets::swatch_grid(ui, 8) {
                ui.close();
                commands.push(format!("volume {id} color {name}"));
            }
        });
        if ui.button("Save map…").clicked() {
            ui.close();
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("MRC map", &["mrc"])
                .set_file_name(format!("{}.mrc", m.structure.name))
                .save_file()
            {
                commands.push(format!("save {} models {id}", quoted(&path)));
            }
        }
        ui.separator();
        menu_cmd(ui, "Close", format!("close {id}"), commands);
        return;
    }
    ui.menu_button("Color", |ui| color_menu(ui, &s, commands));
    ui.menu_button("Display", |ui| display_menu(ui, &s, commands));
    menu_cmd(
        ui,
        "Label residues",
        format!("label {id} residues"),
        commands,
    );
    ui.separator();
    if scene.models().len() > 1 {
        menu_cmd(
            ui,
            "Superpose all onto this",
            format!("matchmaker all to {id}"),
            commands,
        );
        if let Some(first) = scene
            .models()
            .iter()
            .find(|o| o.id != id && o.volume.is_none())
        {
            menu_cmd(
                ui,
                &format!("Superpose onto {}", first.id),
                format!("matchmaker {id} to {}", first.id),
                commands,
            );
        }
    }
    ui.menu_button("Predicted error (PAE)", |ui| {
        menu_cmd(ui, "Show PAE plot", format!("alphafold pae {id}"), commands);
        menu_cmd(
            ui,
            "Color PAE domains",
            format!("alphafold pae {id} colorDomains true"),
            commands,
        );
        if ui.button("Load PAE file…").clicked() {
            ui.close();
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("PAE JSON", &["json"])
                .pick_file()
            {
                commands.push(format!("alphafold pae {id} file {}", quoted(&path)));
            }
        }
    });
    ui.menu_button("Attributes and scores", |ui| {
        if ui.button("Load file for this model…").clicked() {
            ui.close();
            if let Some(c) = crate::inspector::load_attributes_dialog(&s) {
                commands.push(c);
            }
        }
        menu_cmd(
            ui,
            "Read confidence scores",
            format!("scores {id}"),
            commands,
        );
        for name in m.structure.residue_attrs.keys() {
            menu_cmd(
                ui,
                &format!("Color by {name}"),
                format!("color byattribute {name} {id}"),
                commands,
            );
        }
    });
    ui.menu_button("Assemblies", |ui| {
        menu_cmd(ui, "List assemblies", format!("sym {id}"), commands);
        menu_cmd(
            ui,
            "Build assembly 1",
            format!("sym {id} assembly 1"),
            commands,
        );
        menu_cmd(ui, "Fill unit cell", format!("unitcell {id}"), commands);
    });
    ui.menu_button("Info", |ui| {
        menu_cmd(ui, "Metrics", format!("info models {id}"), commands);
        menu_cmd(ui, "Sequence", format!("info sequence {id}"), commands);
        menu_cmd(
            ui,
            "Secondary structure",
            format!("dssp {id} report true"),
            commands,
        );
        menu_cmd(
            ui,
            "Solvent accessible area",
            format!("measure sasa {id}"),
            commands,
        );
        menu_cmd(ui, "Interfaces", format!("interfaces {id}"), commands);
    });
    menu_cmd(ui, "Select", format!("select {id}"), commands);
    ui.separator();
    menu_cmd(ui, "Close", format!("close {id}"), commands);
}

/// Column ranges (x from the row's left edge) of the model table.
struct TableCols {
    id: (f32, f32),
    name: (f32, f32),
    len: (f32, f32),
    plddt: (f32, f32),
    rmsd: (f32, f32),
    scores: Vec<(String, (f32, f32))>,
}

impl TableCols {
    fn new(width: f32, scores: &[String]) -> TableCols {
        // From the right: scores, RMSD, pLDDT, length; the name gets the rest.
        let mut right = width;
        let mut score_cols: Vec<(String, (f32, f32))> = Vec::new();
        for s in scores.iter().rev() {
            score_cols.push((s.clone(), (right - 50.0, right)));
            right -= 50.0;
        }
        score_cols.reverse();
        let rmsd = (right - 44.0, right);
        let plddt = (rmsd.0 - 52.0, rmsd.0);
        let len = (plddt.0 - 40.0, plddt.0);
        let id = (18.0, 52.0);
        TableCols {
            id,
            name: (id.1, len.0.max(id.1 + 20.0)),
            len,
            plddt,
            rmsd,
            scores: score_cols,
        }
    }

    fn headers(&self) -> Vec<(SortKey, String, (f32, f32), bool)> {
        let mut h = vec![
            (SortKey::Id, "#".to_string(), (0.0, self.id.1), false),
            (SortKey::Name, "Name".to_string(), self.name, false),
            (SortKey::Length, "Len".to_string(), self.len, true),
            (SortKey::Plddt, "pLDDT".to_string(), self.plddt, true),
            (SortKey::Rmsd, "RMSD".to_string(), self.rmsd, true),
        ];
        for (name, range) in &self.scores {
            h.push((SortKey::Score(name.clone()), name.clone(), *range, true));
        }
        h
    }
}

/// Natural order for names ("d_2" before "d_10").
pub(crate) fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let key = |s: &str| {
        let mut parts: Vec<(String, u64)> = Vec::new();
        let mut text = String::new();
        let mut num = String::new();
        for c in s.chars() {
            if c.is_ascii_digit() {
                num.push(c);
            } else {
                if !num.is_empty() {
                    parts.push((std::mem::take(&mut text), num.parse().unwrap_or(0)));
                    num.clear();
                }
                text.push(c.to_ascii_lowercase());
            }
        }
        parts.push((text, num.parse().unwrap_or(0)));
        parts
    };
    key(a).cmp(&key(b))
}
