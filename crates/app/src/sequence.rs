//! Sequence viewer: one row per polymer chain, residues as letters on their
//! cartoon color, helix/strand stripes, selection outlines.
//!
//! Made for many models and long chains:
//! - a Rows menu limits rows to shown models (default: flipping through
//!   designs keeps one row), selected models, or all;
//! - columns are residue numbers, so chains line up even with different
//!   start numbers or missing residues; "Differences" dims residues equal
//!   to the first row and shows them as `·`, so mutations stand out;
//! - an overview strip shows the whole length when it does not fit;
//!   click or drag it to jump;
//! - a search box highlights a motif (`.` matches any residue); Enter
//!   selects the matches;
//! - rows and columns are virtualized (only visible cells are drawn).
//!
//! Linked to the 3D view both ways: the residue under the pointer in 3D is
//! outlined here, the residue under the pointer here is ringed in 3D
//! (`hovered`). Click selects a residue, drag selects a block (several
//! rows at once), shift adds, double-click views, a row label selects its
//! chain. Ctrl+C (handled by the app) copies the selected residues.

use std::hash::{Hash, Hasher};

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Key, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2,
};
use flexview_core::{ModelId, Scene, SecStruct};

use crate::theme::{self, ACCENT, BORDER, PANEL, TEXT_FAINT, TEXT_WEAK};

const CELL_W: f32 = 10.0;
const ROW_H: f32 = 18.0;
const LABEL_W: f32 = 64.0;
const RULER_H: f32 = 16.0;
const OVERVIEW_H: f32 = 10.0;
const HELIX: Color32 = Color32::from_rgb(232, 110, 190);
const STRAND: Color32 = Color32::from_rgb(240, 200, 80);
const MATCH: Color32 = Color32::from_rgb(255, 214, 90);
/// Residue-number columns are abandoned for a row whose numbers jump more
/// than this (index columns instead).
const MAX_SPAN: i64 = 100_000;

/// The selection a drag would make, shown live in 3D while dragging (the
/// app applies it without logging; release runs the `select` command).
#[derive(Clone, Debug, PartialEq)]
pub struct DragPreview {
    /// Atom spec of the dragged residues.
    pub spec: String,
    /// Shift held: add to the selection from before the drag.
    pub add: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RowFilter {
    #[default]
    Shown,
    Selected,
    All,
}

impl RowFilter {
    fn label(self) -> &'static str {
        match self {
            RowFilter::Shown => "Shown models",
            RowFilter::Selected => "Selected models",
            RowFilter::All => "All models",
        }
    }
}

struct Row {
    model: ModelId,
    label: String,
    /// Polymer residue indices of the chain, in order.
    residues: Vec<u32>,
    /// Column of each residue, strictly increasing.
    cols: Vec<u32>,
    letters: Vec<u8>,
}

impl Row {
    /// Residue positions (indices into `residues`) with columns in `c0..c1`.
    fn span(&self, c0: usize, c1: usize) -> std::ops::Range<usize> {
        let lo = self.cols.partition_point(|&c| (c as usize) < c0);
        let hi = self.cols.partition_point(|&c| (c as usize) < c1);
        lo..hi.max(lo)
    }

    fn at(&self, col: usize) -> Option<usize> {
        self.cols.binary_search(&(col as u32)).ok()
    }
}

#[derive(Default)]
pub struct SequenceView {
    rows: Vec<Row>,
    rows_key: u64,
    n_cols: usize,
    /// Letter per column of the first row (0: none), for "Differences".
    reference: Vec<u8>,
    filter: RowFilter,
    differences: bool,
    search: String,
    /// Per row: (first position, length) of each search match.
    matches: Vec<Vec<(usize, usize)>>,
    matches_key: (u64, String),
    /// Residue under the pointer in this panel (ringed in 3D).
    pub hovered: Option<(ModelId, u32)>,
    /// (row, column) where a drag started.
    drag_from: Option<(usize, usize)>,
    /// Selection of the drag in progress.
    pub preview: Option<DragPreview>,
    /// Visible part of the content last frame, for the overview strip.
    last_viewport: Option<Rect>,
    scroll_to_x: Option<f32>,
}

/// One-letter codes, residue-number columns.
fn build_rows(scene: &Scene, filter: RowFilter) -> Vec<Row> {
    let mut rows = Vec::new();
    for m in scene.models() {
        let keep = match filter {
            RowFilter::All => true,
            RowFilter::Shown => m.shown,
            RowFilter::Selected => scene.selection.mask(m.id).is_some(),
        };
        if !keep {
            continue;
        }
        let st = &m.structure;
        for c in 0..st.chains.len() {
            let residues: Vec<u32> = st
                .chains
                .residues(c)
                .filter(|&r| st.residues.kind[r].is_polymer())
                .map(|r| r as u32)
                .collect();
            if residues.is_empty() {
                continue;
            }
            let chain = st.chains.id[c].as_str().trim();
            let label = if chain.is_empty() {
                m.id.to_string()
            } else {
                format!("{}/{chain}", m.id)
            };
            let letters = residues
                .iter()
                .map(|&r| st.residues.letter(r as usize))
                .collect();
            rows.push(Row {
                model: m.id,
                label,
                cols: Vec::new(),
                residues,
                letters,
            });
        }
    }
    // Columns: residue number minus the smallest number shown. Rows with
    // repeated / decreasing numbers (insertion codes) or huge jumps use
    // consecutive columns from their first number.
    let number = |row: &Row, i: usize| -> i64 {
        let st = &scene.get(row.model).expect("row model").structure;
        st.residues.number[row.residues[i] as usize] as i64
    };
    let min = rows.iter().map(|r| number(r, 0)).min().unwrap_or(0);
    for row in &mut rows {
        let n = row.residues.len();
        let nums: Vec<i64> = (0..n).map(|i| number(row, i) - min).collect();
        let ordered = nums.windows(2).all(|w| w[0] < w[1]);
        row.cols = if ordered && nums[n - 1] < MAX_SPAN {
            nums.iter().map(|&c| c as u32).collect()
        } else {
            let start = nums[0].clamp(0, MAX_SPAN) as u32;
            (0..n as u32).map(|i| start + i).collect()
        };
    }
    rows
}

/// `#1/A:23` or `#1/A:23-30` (residue numbers of residues `a` and `b`).
fn range_spec(scene: &Scene, model: ModelId, a: u32, b: u32) -> Option<String> {
    let st = &scene.get(model)?.structure;
    let chain = st.chains.id[st.residues.chain[a as usize] as usize]
        .as_str()
        .trim();
    let mut spec = model.to_string();
    if !chain.is_empty() {
        spec.push('/');
        spec.push_str(chain);
    }
    let (na, nb) = (
        st.residues.number[a as usize],
        st.residues.number[b as usize],
    );
    let (lo, hi) = (na.min(nb), na.max(nb));
    if lo == hi {
        spec.push_str(&format!(":{lo}"));
    } else {
        spec.push_str(&format!(":{lo}-{hi}"));
    }
    Some(spec)
}

fn residue_text(scene: &Scene, model: ModelId, r: u32) -> String {
    let Some(m) = scene.get(model) else {
        return String::new();
    };
    let st = &m.structure;
    let r = r as usize;
    let chain = st.chains.id[st.residues.chain[r] as usize].as_str().trim();
    let ins = st.residues.insertion[r];
    let mut text = format!(
        "{}/{chain} {} {}",
        m.id,
        st.residues.name[r].as_str(),
        st.residues.number[r]
    );
    if ins != b' ' {
        text.push(ins as char);
    }
    let p = st.residues.principal[r];
    if p != flexview_core::structure::NONE {
        text.push_str(&format!("   B {:.1}", st.atoms.bfactor[p as usize]));
    }
    text
}

/// Black or white, whichever reads better on `bg`.
fn contrast(bg: Color32) -> Color32 {
    let l = 0.299 * bg.r() as f32 + 0.587 * bg.g() as f32 + 0.114 * bg.b() as f32;
    if l > 140.0 {
        Color32::from_rgb(20, 22, 27)
    } else {
        Color32::from_rgb(240, 242, 246)
    }
}

/// Positions where `pattern` (uppercase, `.` = any) occurs in `letters`.
fn find(letters: &[u8], pattern: &[u8]) -> Vec<(usize, usize)> {
    let n = pattern.len();
    if n == 0 || n > letters.len() {
        return Vec::new();
    }
    (0..=letters.len() - n)
        .filter(|&i| {
            pattern
                .iter()
                .zip(&letters[i..i + n])
                .all(|(p, l)| *p == b'.' || p == l)
        })
        .map(|i| (i, n))
        .collect()
}

impl SequenceView {
    fn refresh(&mut self, scene: &Scene) {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.filter.hash(&mut h);
        scene.uid().hash(&mut h);
        for m in scene.models() {
            (m.id, m.revision, m.shown).hash(&mut h);
        }
        if self.filter == RowFilter::Selected {
            scene.selection.models().hash(&mut h);
        }
        let key = h.finish();
        if key != self.rows_key {
            self.rows = build_rows(scene, self.filter);
            self.rows_key = key;
            self.n_cols = self
                .rows
                .iter()
                .filter_map(|r| r.cols.last())
                .map(|&c| c as usize + 1)
                .max()
                .unwrap_or(0);
            self.reference = vec![0; self.n_cols];
            if let Some(first) = self.rows.first() {
                for (&c, &l) in first.cols.iter().zip(&first.letters) {
                    self.reference[c as usize] = l;
                }
            }
        }
        let pattern = self.search.trim().to_ascii_uppercase();
        if self.matches_key != (key, pattern.clone()) {
            self.matches = self
                .rows
                .iter()
                .map(|r| find(&r.letters, pattern.as_bytes()))
                .collect();
            self.matches_key = (key, pattern);
        }
    }

    /// `select` command for all search matches.
    fn select_matches(&self, scene: &Scene) -> Option<String> {
        let specs: Vec<String> = self
            .rows
            .iter()
            .zip(&self.matches)
            .flat_map(|(row, ms)| {
                ms.iter().filter_map(|&(i, n)| {
                    range_spec(scene, row.model, row.residues[i], row.residues[i + n - 1])
                })
            })
            .collect();
        (!specs.is_empty()).then(|| format!("select {}", specs.join(" | ")))
    }

    /// Full sequences of the rows (FASTA), for Copy with nothing selected.
    pub fn rows_text(&self, scene: &Scene) -> String {
        let mut s = String::new();
        for row in &self.rows {
            let name = scene
                .get(row.model)
                .map(|m| m.structure.name.as_str())
                .unwrap_or_default();
            s.push_str(&format!(">{name} {}\n", row.label));
            s.push_str(&String::from_utf8_lossy(&row.letters));
            s.push('\n');
        }
        s
    }

    /// Draw the panel. `hovered_3d` is the residue under the pointer in the
    /// 3D view. Returns commands to run and text to copy (Copy button).
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        scene: &Scene,
        hovered_3d: Option<(ModelId, u32)>,
    ) -> (Vec<String>, Option<String>) {
        let mut commands = Vec::new();
        let mut copy = None;
        self.refresh(scene);
        let hovered_before = self.hovered.take();

        // Header: title, rows menu, differences, search, info, copy, close.
        ui.horizontal(|ui| {
            ui.label(crate::theme::strong("Sequence"));
            egui::ComboBox::from_id_salt("sequence_rows")
                .selected_text(self.filter.label())
                .width(118.0)
                .show_ui(ui, |ui| {
                    for f in [RowFilter::Shown, RowFilter::Selected, RowFilter::All] {
                        ui.selectable_value(&mut self.filter, f, f.label());
                    }
                })
                .response
                .on_hover_text("Which models get rows");
            ui.toggle_value(&mut self.differences, "Differences")
                .on_hover_text("Show residues equal to the first row as ·");
            let search = ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Find motif (. = any)")
                    .desired_width(130.0),
            );
            if search.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                commands.extend(self.select_matches(scene));
            }
            if !self.search.trim().is_empty() {
                let n: usize = self.matches.iter().map(Vec::len).sum();
                ui.label(
                    egui::RichText::new(format!("{n} found"))
                        .size(12.0)
                        .color(TEXT_WEAK),
                )
                .on_hover_text("Enter selects them");
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(egui::Button::new("✕").frame(false))
                    .on_hover_text("Hide (ui tool hide sequence)")
                    .clicked()
                {
                    commands.push("ui tool hide sequence".to_string());
                }
                if ui
                    .small_button("Copy")
                    .on_hover_text("Copy the selected residues (Ctrl+C), or all rows as FASTA")
                    .clicked()
                {
                    let segs = flexview_core::sequence::segments(scene, &scene.selection);
                    copy = Some(if segs.is_empty() {
                        self.rows_text(scene)
                    } else {
                        flexview_core::sequence::to_text(&segs)
                    });
                }
                if let Some((m, r)) = hovered_before.or(hovered_3d) {
                    ui.label(
                        egui::RichText::new(residue_text(scene, m, r))
                            .size(12.0)
                            .color(TEXT_WEAK),
                    );
                }
            });
        });
        if self.rows.is_empty() {
            let text = match self.filter {
                RowFilter::Shown => "No shown chains",
                RowFilter::Selected => "No selected models",
                RowFilter::All => "No chains",
            };
            ui.label(egui::RichText::new(text).color(TEXT_FAINT));
            return (commands, copy);
        }

        let content = Vec2::new(
            LABEL_W + self.n_cols as f32 * CELL_W + 8.0,
            RULER_H + self.rows.len() as f32 * ROW_H,
        );
        // Overview strip when the chains are wider than the panel.
        let visible_w = (ui.available_width() - LABEL_W).max(1.0);
        if content.x - LABEL_W > visible_w + 1.0 {
            self.overview(ui, scene, visible_w);
        }

        let mut area = egui::ScrollArea::both().auto_shrink([false, false]);
        if let Some(x) = self.scroll_to_x.take() {
            area = area.horizontal_scroll_offset(x);
        }
        let rows = &self.rows;
        let matches = &self.matches;
        let reference = &self.reference;
        let differences = self.differences;
        let mut hovered = None;
        let mut drag_from = self.drag_from;
        let mut preview = self.preview.take();
        let mut last_viewport = self.last_viewport;
        area.show_viewport(ui, |ui, viewport| {
            last_viewport = Some(viewport);
            let (rect, response) = ui.allocate_exact_size(content, Sense::click_and_drag());
            let origin = rect.min;
            let clip = Rect::from_min_size(origin + viewport.min.to_vec2(), viewport.size());
            let painter = ui.painter_at(clip);
            let first_row = ((viewport.min.y - RULER_H).max(0.0) / ROW_H) as usize;
            let last_row =
                (((viewport.max.y - RULER_H) / ROW_H).ceil().max(0.0) as usize).min(rows.len());
            let first_col = ((viewport.min.x).max(0.0) / CELL_W) as usize;
            let last_col = ((viewport.max.x - LABEL_W).max(0.0) / CELL_W).ceil() as usize + 1;
            let col_x = |c: usize| origin.x + LABEL_W + c as f32 * CELL_W;
            let row_y = |i: usize| origin.y + RULER_H + i as f32 * ROW_H;

            // Pointer → (row, column); column usize::MAX is the row label.
            // Label column and ruler stay at the visible edges.
            let cell_at = |p: Pos2| -> Option<(usize, usize)> {
                if p.y < clip.top() + RULER_H {
                    return None;
                }
                let i = ((p.y - origin.y - RULER_H) / ROW_H) as usize;
                rows.get(i)?;
                let x = p.x - origin.x - LABEL_W;
                if p.x < clip.left() + LABEL_W || x < 0.0 {
                    return Some((i, usize::MAX));
                }
                Some((i, (x / CELL_W) as usize))
            };
            let pointer = response.hover_pos().filter(|p| clip.contains(*p));
            let pointer_cell = pointer.and_then(cell_at);
            if let Some((i, c)) = pointer_cell {
                if let Some(k) = rows[i].at(c) {
                    hovered = Some((rows[i].model, rows[i].residues[k]));
                }
            }

            for i in first_row..last_row {
                let row = &rows[i];
                let Some(m) = scene.get(row.model) else {
                    continue;
                };
                let st = &m.structure;
                let d = &st.display;
                let sel = scene.selection.mask(row.model);
                let y = row_y(i);
                let span = row.span(first_col, last_col);
                for k in span.clone() {
                    let r = row.residues[k] as usize;
                    let c = row.cols[k] as usize;
                    let x = col_x(c);
                    let cell =
                        Rect::from_min_size(Pos2::new(x, y + 1.0), Vec2::new(CELL_W, ROW_H - 4.0));
                    let letter = row.letters[k];
                    let same = differences && i > 0 && reference[c] == letter;
                    let mut bg = theme::color32(d.ribbon_color[r]);
                    if !m.shown || same {
                        bg = bg.gamma_multiply(0.3);
                    }
                    painter.rect_filled(cell, CornerRadius::ZERO, bg);
                    let (glyph, color) = if same {
                        ('·', TEXT_FAINT)
                    } else {
                        (letter as char, contrast(bg))
                    };
                    painter.text(
                        cell.center(),
                        Align2::CENTER_CENTER,
                        glyph,
                        FontId::monospace(11.0),
                        color,
                    );
                    let stripe = match st.residues.ss[r] {
                        SecStruct::Helix => Some(HELIX),
                        SecStruct::Strand => Some(STRAND),
                        SecStruct::Coil => None,
                    };
                    if let Some(color) = stripe {
                        painter.rect_filled(
                            Rect::from_min_size(
                                Pos2::new(x, y + ROW_H - 3.0),
                                Vec2::new(CELL_W, 2.0),
                            ),
                            CornerRadius::ZERO,
                            color,
                        );
                    }
                    if sel.is_some_and(|mask| st.residues.atoms(r).any(|a| mask[a])) {
                        painter.rect_stroke(
                            cell.shrink(0.5),
                            CornerRadius::ZERO,
                            Stroke::new(1.5, ACCENT),
                            StrokeKind::Inside,
                        );
                    }
                    let here = Some((row.model, r as u32));
                    if here == hovered || here == hovered_3d {
                        painter.rect_stroke(
                            cell.expand(1.0),
                            CornerRadius::same(2),
                            Stroke::new(1.5, Color32::WHITE),
                            StrokeKind::Outside,
                        );
                    }
                }
                // Search matches: one outline per match.
                for &(k, n) in &matches[i] {
                    if k + n <= span.start || k >= span.end {
                        continue;
                    }
                    let x0 = col_x(row.cols[k] as usize);
                    let x1 = col_x(row.cols[k + n - 1] as usize) + CELL_W;
                    painter.rect_stroke(
                        Rect::from_min_max(Pos2::new(x0, y), Pos2::new(x1, y + ROW_H - 2.0)),
                        CornerRadius::same(3),
                        Stroke::new(1.5, MATCH),
                        StrokeKind::Outside,
                    );
                }
                // Sticky row label.
                let label_rect =
                    Rect::from_min_size(Pos2::new(clip.left(), y), Vec2::new(LABEL_W - 4.0, ROW_H));
                painter.rect_filled(label_rect, CornerRadius::ZERO, PANEL);
                let color = if m.shown { TEXT_WEAK } else { TEXT_FAINT };
                painter.text(
                    label_rect.left_center() + Vec2::new(2.0, 0.0),
                    Align2::LEFT_CENTER,
                    &row.label,
                    FontId::proportional(11.5),
                    color,
                );
            }

            // Sticky ruler: residue numbers of the row under the pointer (or
            // the first visible row), every 10.
            let ruler = Rect::from_min_size(clip.min, Vec2::new(clip.width(), RULER_H));
            painter.rect_filled(ruler, CornerRadius::ZERO, PANEL);
            let ruler_row = pointer_cell.map_or(first_row, |(i, _)| i);
            if let Some(row) = rows.get(ruler_row) {
                if let Some(m) = scene.get(row.model) {
                    let numbers = &m.structure.residues.number;
                    for k in row.span(first_col, last_col) {
                        let n = numbers[row.residues[k] as usize];
                        if n % 10 == 0 {
                            painter.text(
                                Pos2::new(
                                    col_x(row.cols[k] as usize) + CELL_W / 2.0,
                                    clip.top() + RULER_H / 2.0,
                                ),
                                Align2::CENTER_CENTER,
                                n.to_string(),
                                FontId::proportional(10.0),
                                TEXT_FAINT,
                            );
                        }
                    }
                }
            }

            // Clicks and drags.
            if response.drag_started() {
                drag_from = response
                    .interact_pointer_pos()
                    .and_then(cell_at)
                    .filter(|(_, c)| *c != usize::MAX);
            }
            let shift = ui.input(|i| i.modifiers.shift);
            let select = if shift { "select add" } else { "select" };
            let block = |(i, a): (usize, usize), (j, b): (usize, usize)| -> Vec<String> {
                let (r0, r1) = (i.min(j), i.max(j));
                let b = if b == usize::MAX { 0 } else { b };
                let (c0, c1) = (a.min(b), a.max(b) + 1);
                (r0..=r1)
                    .filter_map(|k| {
                        let row = &rows[k];
                        let span = row.span(c0, c1);
                        if span.is_empty() {
                            return None;
                        }
                        range_spec(
                            scene,
                            row.model,
                            row.residues[span.start],
                            row.residues[span.end - 1],
                        )
                    })
                    .collect()
            };
            // Live selection while dragging (kept when the pointer leaves).
            if let (Some(start), true) = (drag_from, response.dragged()) {
                if let Some(end) = pointer_cell {
                    let specs = block(start, end);
                    if !specs.is_empty() {
                        preview = Some(DragPreview {
                            spec: specs.join(" | "),
                            add: shift,
                        });
                    }
                }
            } else {
                preview = None;
            }
            if response.drag_stopped() {
                let end = response.interact_pointer_pos().and_then(cell_at);
                if let (Some(start), Some(end)) = (drag_from.take(), end) {
                    let specs = block(start, end);
                    if !specs.is_empty() {
                        commands.push(format!("{select} {}", specs.join(" | ")));
                    }
                }
            } else if response.double_clicked() {
                if let Some((i, c)) = pointer_cell {
                    if let Some(k) = rows[i].at(c) {
                        let r = rows[i].residues[k];
                        if let Some(spec) = range_spec(scene, rows[i].model, r, r) {
                            commands.push(format!("view {spec}"));
                        }
                    }
                }
            } else if response.clicked() {
                match pointer_cell {
                    Some((i, usize::MAX)) => {
                        let row = &rows[i];
                        let first = row.residues[0];
                        let last = *row.residues.last().expect("non-empty row");
                        if let Some(spec) = range_spec(scene, row.model, first, last) {
                            commands.push(format!("{select} {spec}"));
                        }
                    }
                    Some((i, c)) => {
                        if let Some(k) = rows[i].at(c) {
                            let r = rows[i].residues[k];
                            if let Some(spec) = range_spec(scene, rows[i].model, r, r) {
                                commands.push(format!("{select} {spec}"));
                            }
                        }
                    }
                    None if !shift => commands.push("select clear".into()),
                    None => {}
                }
            }
            // Drag preview: the block being selected.
            if let (Some((i, a)), Some((j, b))) = (drag_from, pointer_cell) {
                if response.dragged() {
                    let b = if b == usize::MAX { first_col } else { b };
                    let (lo, hi) = (a.min(b), a.max(b));
                    let block = Rect::from_min_max(
                        Pos2::new(col_x(lo), row_y(i.min(j))),
                        Pos2::new(col_x(hi + 1), row_y(i.max(j)) + ROW_H - 2.0),
                    );
                    painter.rect_stroke(
                        block,
                        CornerRadius::same(2),
                        Stroke::new(1.5, ACCENT),
                        StrokeKind::Outside,
                    );
                }
            }
        });
        self.last_viewport = last_viewport;
        self.drag_from = drag_from;
        // While dragging, the growing selection shows in 3D, not a ring.
        self.hovered = if drag_from.is_some() { None } else { hovered };
        self.preview = preview;
        (commands, copy)
    }

    /// The whole length of one row (the hovered one, else the first),
    /// compressed to the panel width, with the visible window outlined.
    /// Click or drag to scroll there.
    fn overview(&mut self, ui: &mut egui::Ui, scene: &Scene, visible_w: f32) {
        let (rect, response) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), OVERVIEW_H + 4.0),
            Sense::click_and_drag(),
        );
        let strip = Rect::from_min_max(
            Pos2::new(rect.left() + LABEL_W, rect.top() + 2.0),
            Pos2::new(rect.right(), rect.bottom() - 2.0),
        );
        let painter = ui.painter_at(rect);
        painter.rect_filled(strip, CornerRadius::same(2), BORDER);
        let n = self.n_cols.max(1) as f32;
        let row_index = self
            .hovered
            .and_then(|(m, r)| {
                self.rows
                    .iter()
                    .position(|row| row.model == m && row.residues.binary_search(&r).is_ok())
            })
            .unwrap_or(0);
        if let (Some(row), Some(m)) = (
            self.rows.get(row_index),
            self.rows
                .get(row_index)
                .and_then(|row| scene.get(row.model)),
        ) {
            let colors = &m.structure.display.ribbon_color;
            let px = strip.width().max(1.0) as usize;
            // One rect per pixel column: the residue at that column.
            for x in 0..px {
                let c = ((x as f32 + 0.5) / px as f32 * n) as u32;
                let k = row.cols.partition_point(|&rc| rc < c);
                let Some(&r) = row.residues.get(k) else {
                    break;
                };
                if row.cols[k] > c + (n / px as f32).ceil() as u32 {
                    continue; // gap in numbering
                }
                let x0 = strip.left() + x as f32;
                painter.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(x0, strip.top()),
                        Pos2::new(x0 + 1.0, strip.bottom()),
                    ),
                    CornerRadius::ZERO,
                    theme::color32(colors[r as usize]),
                );
            }
        }
        // Visible window.
        let total = n * CELL_W;
        let x0 = strip.left()
            + (self.last_viewport.map_or(0.0, |v| v.min.x.max(0.0)) / total) * strip.width();
        let w = (visible_w / total * strip.width()).max(4.0);
        painter.rect_stroke(
            Rect::from_min_size(
                Pos2::new(x0, rect.top() + 1.0),
                Vec2::new(w, OVERVIEW_H + 2.0),
            ),
            CornerRadius::same(2),
            Stroke::new(1.5, Color32::WHITE),
            StrokeKind::Inside,
        );
        painter.text(
            Pos2::new(rect.left(), rect.center().y),
            Align2::LEFT_CENTER,
            "Overview",
            FontId::proportional(10.0),
            TEXT_FAINT,
        );
        if let Some(p) = response.interact_pointer_pos() {
            if response.clicked() || response.dragged() {
                let f = ((p.x - strip.left()) / strip.width()).clamp(0.0, 1.0);
                self.scroll_to_x = Some((f * total - visible_w / 2.0).max(0.0));
            }
        }
        let _ = response.on_hover_text("Whole length: click or drag to scroll");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motif_search_with_wildcard() {
        assert_eq!(find(b"GCCSDPRCC", b"CC"), vec![(1, 2), (7, 2)]);
        assert_eq!(find(b"GCCSDPRCC", b"S.P"), vec![(3, 3)]);
        assert!(find(b"GC", b"GCC").is_empty());
        assert!(find(b"GC", b"").is_empty());
    }
}
