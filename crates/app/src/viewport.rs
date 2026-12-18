//! The 3D view in the central panel: GPU rendering (flexview-gfx) into a
//! texture shown by egui, mouse navigation, hover labels, ctrl-click
//! selection and overlays.
//!
//! Mouse (as in ChimeraX): left-drag rotates (each model about its own
//! center after `tile`), right/middle-drag pans, scroll zooms, ctrl-click
//! selects an atom or a ribbon residue (ctrl-shift-click adds), ctrl-click
//! on empty space clears the selection.

use std::cell::{Cell, RefCell};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, PointerButton, Pos2, Rect, Sense, Stroke, Vec2,
};
use flexview_core::glam::Vec3;
use flexview_core::structure::NONE;
use flexview_core::{ModelId, Scene, Structure};
use flexview_gfx::{Hit, HitKind, Renderer, wgpu};

use crate::theme;

/// Radians of rotation per point dragged.
const ROTATE_SPEED: f32 = 0.008;

/// Width of the strip along the view's left, right and bottom edge that the
/// view leaves to the panel edges next to it (points).
const EDGE_GUARD: f32 = 10.0;

pub struct Viewport {
    renderer: Option<Rc<RefCell<Renderer>>>,
    /// Which of the renderer's view targets this viewport draws into (one per
    /// side-by-side viewer).
    slot: usize,
    /// Pixel size of the view, shared with the `save` image saver.
    pub view_size: Rc<Cell<[u32; 2]>>,
    texture: Option<(egui::TextureId, u64)>,
    hover: Option<([u32; 2], Option<Hit>)>,
    /// What the pointer is over now (the last pick, if it is for the
    /// pointer position); `None` when the pointer is elsewhere.
    hit_now: Option<Hit>,
    last_pick_key: u64,
    /// What was under the pointer when the context menu opened.
    context_hit: Option<Hit>,
    /// The residue of the last plain Ctrl-click: where a Ctrl-Shift-click
    /// range starts.
    anchor: Option<(ModelId, usize)>,
    /// What was drawn last frame (for the status bar).
    pub stats: flexview_gfx::FrameStats,
    /// Surfaces are being computed in the background.
    pub busy: bool,
    /// Where the view was drawn last frame (for overlays the app adds).
    pub rect: Rect,
}

impl Viewport {
    pub fn new(renderer: Option<Rc<RefCell<Renderer>>>, slot: usize) -> Self {
        Viewport {
            renderer,
            slot,
            view_size: Rc::new(Cell::new([1200, 900])),
            texture: None,
            hover: None,
            hit_now: None,
            last_pick_key: 0,
            context_hit: None,
            anchor: None,
            stats: Default::default(),
            busy: false,
            rect: Rect::NOTHING,
        }
    }

    /// Forget what the pointer was over (another scene is shown now).
    pub fn reset_hover(&mut self) {
        self.hover = None;
        self.hit_now = None;
        self.last_pick_key = 0;
        self.context_hit = None;
    }

    /// Use `other`'s size cell, so `save` sees the size of whichever of the
    /// two is focused.
    pub fn share_view_size(&mut self, other: &Viewport) {
        self.view_size = other.view_size.clone();
    }

    pub fn renderer(&self) -> Option<&Rc<RefCell<Renderer>>> {
        self.renderer.as_ref()
    }

    /// Residue under the pointer (for the sequence viewer).
    pub fn hovered_residue(&self, scene: &Scene) -> Option<(ModelId, u32)> {
        let hit = self.hit_now?;
        let st = &scene.get(hit.model)?.structure;
        let r = match hit.kind {
            HitKind::Residue => hit.index,
            HitKind::Atom | HitKind::Bond => *st.atoms.residue.get(hit.index as usize)?,
        };
        ((r as usize) < st.residues.len()).then_some((hit.model, r))
    }

    /// Draw the view and handle its input. `marked` is a residue to ring
    /// (hovered in the sequence viewer). Returns commands to run.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        frame: &eframe::Frame,
        scene: &mut Scene,
        marked: Option<(ModelId, u32)>,
        focused: bool,
    ) -> Vec<String> {
        let mut commands = Vec::new();
        let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        // The view does not take mouse input right at its edges: the grab
        // zones of the neighboring panels (side bar, inspector, command line,
        // the other group) reach into it, and rotating the model must not
        // win over resizing them.
        let guard = Rect::from_min_max(
            rect.min + Vec2::new(EDGE_GUARD, 0.0),
            rect.max - Vec2::new(EDGE_GUARD, EDGE_GUARD),
        );
        let response = ui.interact(
            guard,
            egui::Id::unique(("viewport", self.slot)),
            Sense::click_and_drag(),
        );
        self.rect = rect;
        // Pixels rendered per point: UI scale times `graphics quality
        // renderScale` (lower on slow GPUs; the texture is upscaled).
        let ppp = ui.ctx().pixels_per_point() * scene.graphics.quality.render_scale;
        let size_px = [
            ((rect.width() * ppp).round() as u32).max(1),
            ((rect.height() * ppp).round() as u32).max(1),
        ];
        if focused {
            self.view_size.set(size_px);
        }
        scene.camera.aspect = rect.width() / rect.height().max(1.0);
        let painter = ui.painter_at(rect);

        handle_navigation(ui, &response, rect, scene);

        let Some(renderer) = self.renderer.clone() else {
            painter.rect_filled(rect, 0.0, theme::BG);
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "No GPU renderer available (wgpu could not start)",
                FontId::proportional(15.0),
                theme::ERROR,
            );
            return commands;
        };
        let mut r = renderer.borrow_mut();

        if let Some(result) = r.poll_pick_in(self.slot) {
            self.hover = Some(result);
        }
        let pointer_px = response.hover_pos().map(|p| {
            let v = (p - rect.min) * ppp;
            [v.x.max(0.0) as u32, v.y.max(0.0) as u32]
        });
        let dragging = ui.input(|i| i.pointer.any_down());
        let mut pick = None;
        match pointer_px {
            // No picks while a button is down (rotating); keep the last
            // result so a click can use it on release.
            Some(px) if !dragging => {
                let key = pick_key(scene, px);
                if key != self.last_pick_key && !r.pick_pending() {
                    pick = Some(px);
                    self.last_pick_key = key;
                }
            }
            Some(_) => {}
            None => {
                self.hover = None;
                self.last_pick_key = 0;
            }
        }

        r.render_in(self.slot, scene, size_px, ppp, pick);
        if let (Some(rs), Some(view)) = (frame.wgpu_render_state(), r.view_texture_in(self.slot)) {
            let generation = r.view_generation_in(self.slot);
            let mut egui_renderer = rs.renderer.write();
            match self.texture {
                Some((id, g)) if g == generation => {
                    let _ = id;
                }
                Some((id, _)) => {
                    egui_renderer.update_egui_texture_from_wgpu_texture(
                        &rs.device,
                        view,
                        wgpu::FilterMode::Linear,
                        id,
                    );
                    self.texture = Some((id, generation));
                }
                None => {
                    let id = egui_renderer.register_native_texture(
                        &rs.device,
                        view,
                        wgpu::FilterMode::Linear,
                    );
                    self.texture = Some((id, generation));
                }
            }
        }
        // Pending pick readback or a map surface computing in the background.
        if r.pick_pending() || r.busy() {
            ui.ctx().request_repaint();
        }
        self.stats = r.stats();
        self.busy = r.busy();
        drop(r);

        if let Some((id, _)) = self.texture {
            painter.image(
                id,
                rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }

        // Hover label and ctrl-click selection use the last pick, if it is
        // for (about) the pixel under the pointer.
        let current_hit = match (self.hover, pointer_px) {
            (Some((at, hit)), Some(px))
                if at[0].abs_diff(px[0]) <= 3 && at[1].abs_diff(px[1]) <= 3 =>
            {
                Some(hit)
            }
            _ => None,
        };
        self.hit_now = current_hit.flatten().filter(|_| !dragging);
        if let Some((model, r)) = marked {
            mark_residue(&painter, rect, scene, model, r);
        }
        if let (Some(Some(hit)), Some(pos)) = (current_hit, response.hover_pos()) {
            if !dragging {
                if let Some(text) = describe(scene, hit) {
                    hover_label(&painter, pos, &text);
                }
            }
        }
        if response.clicked() && ui.input(|i| i.modifiers.command) {
            let (shift, alt) = ui.input(|i| (i.modifiers.shift, i.modifiers.alt));
            match current_hit {
                Some(Some(hit)) => {
                    let here = hit_residue(scene, hit);
                    // Ctrl-Shift: everything from the anchor to this residue.
                    let range = shift
                        .then(|| self.anchor.zip(here))
                        .flatten()
                        .and_then(|(a, b)| range_spec(scene, a, b));
                    if let Some(spec) = range {
                        commands.push(format!("select {spec}"));
                    } else if let Some(spec) = hit_spec(scene, hit) {
                        // Ctrl-Alt adds to the selection.
                        commands.push(if alt {
                            format!("select add {spec}")
                        } else {
                            format!("select {spec}")
                        });
                        // A new anchor, unless this click only added to the selection.
                        if !alt {
                            self.anchor = here;
                        }
                    }
                }
                Some(None) if !shift && !alt => {
                    self.anchor = None;
                    commands.push("select clear".into());
                }
                _ => {}
            }
        } else if response.clicked() && !scene.selection.is_empty() {
            // A plain click on empty space (not a drag) clears the selection.
            if matches!(current_hit, Some(None)) {
                commands.push("select clear".into());
            }
        }

        // Right-click (without dragging): actions for what is under the
        // pointer, the selection and the view.
        if response.secondary_clicked() {
            self.context_hit = current_hit.flatten();
        }
        let context_hit = self.context_hit;
        response.context_menu(|ui| context_menu(ui, scene, context_hit, &mut commands));

        if let Some(key) = scene.color_key.as_ref().filter(|k| k.shown) {
            draw_key(&painter, rect, key, scene.graphics.background);
        }
        if scene.is_empty() {
            empty_state(&painter, rect);
        }
        let files_hovering = ui.input(|i| !i.raw.hovered_files.is_empty());
        if files_hovering {
            drop_overlay(&painter, rect);
        }
        commands
    }
}

fn handle_navigation(ui: &egui::Ui, response: &egui::Response, rect: Rect, scene: &mut Scene) {
    if response.dragged_by(PointerButton::Primary) {
        let d = response.drag_delta();
        let mut angle = d.length() * ROTATE_SPEED;
        // As in ChimeraX: a drag that starts within 10% of the window edge
        // (or with Ctrl held) rolls about the screen normal instead; decided
        // once at the start of the drag.
        let roll_id = response.id.with("roll");
        if response.drag_started() {
            let edge = response.interact_pointer_pos().is_some_and(|p| {
                let (fx, fy) = (
                    (p.x - rect.min.x) / rect.width(),
                    (p.y - rect.min.y) / rect.height(),
                );
                fx <= 0.1 || fx >= 0.9 || fy <= 0.1 || fy >= 0.9
            });
            ui.memory_mut(|m| m.data.insert_temp(roll_id, edge));
        }
        let roll = ui.input(|i| i.modifiers.ctrl)
            || ui
                .memory(|m| m.data.get_temp::<bool>(roll_id))
                .unwrap_or(false);
        if angle > 0.0 {
            // Screen y points down; see Camera::rotate for the axis convention.
            let mut axis = Vec3::new(d.y, d.x, 0.0);
            if roll {
                axis = Vec3::Z;
                if let Some(p) = response.interact_pointer_pos() {
                    let (ex, ey) = (p.x - rect.center().x, p.y - rect.center().y);
                    if -d.y * ex + d.x * ey < 0.0 {
                        angle = -angle;
                    }
                }
            }
            if scene.independent_rotation {
                rotate_models_independently(scene, axis, angle);
            } else {
                scene.camera.rotate(axis, angle);
            }
        }
    }
    if response.dragged_by(PointerButton::Secondary) || response.dragged_by(PointerButton::Middle) {
        let d = response.drag_delta();
        let px = scene.camera.pixel_size(rect.height());
        scene.camera.translate(d.x * px, -d.y * px);
    }
    if response.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll != 0.0 {
            scene.camera.zoom((-scroll * 0.002).exp());
        }
    }
}

/// Rotate each shown model about its own center (after `tile`).
fn rotate_models_independently(scene: &mut Scene, axis_view: Vec3, angle: f32) {
    let q = scene.camera.world_rotation(axis_view, angle);
    scene.rotate_independently(q);
}

/// Changes when anything that could change what is under the pointer
/// changes, so picks are only requested when needed.
fn pick_key(scene: &Scene, px: [u32; 2]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    px.hash(&mut h);
    let c = &scene.camera;
    for v in c.rotation.to_array().into_iter().chain(c.center.to_array()) {
        v.to_bits().hash(&mut h);
    }
    c.distance.to_bits().hash(&mut h);
    c.aspect.to_bits().hash(&mut h);
    scene.uid().hash(&mut h);
    scene.revision().hash(&mut h);
    scene.selection.revision().hash(&mut h);
    for m in scene.models() {
        m.shown.hash(&mut h);
        for v in m.position.to_cols_array() {
            v.to_bits().hash(&mut h);
        }
    }
    h.finish() | 1
}

fn chain_and_residue(st: &Structure, r: usize) -> (String, String, String) {
    let chain = st.chains.id[st.residues.chain[r] as usize]
        .as_str()
        .trim()
        .to_string();
    let ins = st.residues.insertion[r];
    let mut num = st.residues.number[r].to_string();
    if ins != b' ' {
        num.push(ins as char);
    }
    (chain, st.residues.name[r].as_str().to_string(), num)
}

/// ChimeraX-style hover text: `#1/A LYS 23 CA` for atoms, `#1/A LYS 23` for
/// residues, plus the B-factor (pLDDT for predicted models).
pub fn describe(scene: &Scene, hit: Hit) -> Option<String> {
    let m = scene.get(hit.model)?;
    let st = &m.structure;
    let i = hit.index as usize;
    match hit.kind {
        HitKind::Atom | HitKind::Bond => {
            if i >= st.atoms.len() {
                return None;
            }
            let r = st.atoms.residue[i] as usize;
            let (chain, name, num) = chain_and_residue(st, r);
            Some(format!(
                "{}/{chain} {name} {num} {}   B {:.1}",
                m.id,
                st.atoms.name[i].as_str(),
                st.atoms.bfactor[i]
            ))
        }
        HitKind::Residue => {
            if i >= st.residues.len() {
                return None;
            }
            let (chain, name, num) = chain_and_residue(st, i);
            let p = st.residues.principal[i];
            let b = if p == NONE {
                st.residue_bfactors()[i]
            } else {
                st.atoms.bfactor[p as usize]
            };
            Some(format!("{}/{chain} {name} {num}   B {b:.1}", m.id))
        }
    }
}

/// The residue a pick is on (the residue of the atom for atom and bond picks).
fn hit_residue(scene: &Scene, hit: Hit) -> Option<(ModelId, usize)> {
    let st = &scene.get(hit.model)?.structure;
    let i = hit.index as usize;
    let r = match hit.kind {
        HitKind::Residue => i,
        HitKind::Atom | HitKind::Bond => *st.atoms.residue.get(i)? as usize,
    };
    (r < st.residues.len()).then_some((hit.model, r))
}

/// Specifier for the residues from `a` to `b` (either order) when both are in
/// the same chain of the same model; `None` otherwise (or when the anchor is
/// stale because its model changed).
fn range_spec(scene: &Scene, a: (ModelId, usize), b: (ModelId, usize)) -> Option<String> {
    if a.0 != b.0 {
        return None;
    }
    let m = scene.get(a.0)?;
    let st = &m.structure;
    let (lo, hi) = (a.1.min(b.1), a.1.max(b.1));
    if hi >= st.residues.len() || st.residues.chain[lo] != st.residues.chain[hi] {
        return None;
    }
    let label = |r: usize| {
        let ins = st.residues.insertion[r];
        let ins = if ins == b' ' || ins == 0 {
            String::new()
        } else {
            (ins as char).to_string()
        };
        format!("{}{ins}", st.residues.number[r])
    };
    let chain = st.chains.id[st.residues.chain[lo] as usize].as_str().trim();
    let mut spec = m.id.to_string();
    if !chain.is_empty() {
        spec.push('/');
        spec.push_str(chain);
    }
    spec.push_str(&format!(":{}-{}", label(lo), label(hi)));
    Some(spec)
}

/// Atom specifier for a picked atom or residue.
pub fn hit_spec(scene: &Scene, hit: Hit) -> Option<String> {
    let m = scene.get(hit.model)?;
    let st = &m.structure;
    let i = hit.index as usize;
    let (residue, atom) = match hit.kind {
        HitKind::Atom | HitKind::Bond => {
            let r = *st.atoms.residue.get(i)? as usize;
            let name = st.atoms.name[i].as_str();
            // Names with quotes (C4') would need quoting; select the residue.
            let atom = (!name.contains(['\'', '"'])).then(|| name.to_string());
            (r, atom)
        }
        HitKind::Residue => (i.min(st.residues.len().checked_sub(1)?), None),
    };
    let chain = st.chains.id[st.residues.chain[residue] as usize]
        .as_str()
        .trim();
    let mut spec = format!("{}", m.id);
    if !chain.is_empty() {
        spec.push('/');
        spec.push_str(chain);
    }
    spec.push_str(&format!(":{}", st.residues.number[residue]));
    if let Some(a) = atom {
        spec.push('@');
        spec.push_str(&a);
    }
    Some(spec)
}

/// Ring around a residue's principal atom (CA), projected to the screen.
fn mark_residue(painter: &egui::Painter, rect: Rect, scene: &Scene, model: ModelId, r: u32) {
    let Some(m) = scene.get(model) else { return };
    if !m.shown {
        return;
    }
    let st = &m.structure;
    let r = r as usize;
    let atom = match st.residues.principal.get(r) {
        Some(&p) if p != NONE => p as usize,
        Some(_) => st.residues.atoms(r).start,
        None => return,
    };
    let cam = &scene.camera;
    let world = m.scene_coord(atom);
    let (near, far) = cam.near_far(None);
    let clip = cam.projection(near, far) * cam.view_matrix() * world.extend(1.0);
    if clip.w <= 0.0 {
        return;
    }
    let ndc = clip.truncate() / clip.w;
    let p = Pos2::new(
        rect.left() + (ndc.x + 1.0) * 0.5 * rect.width(),
        rect.top() + (1.0 - ndc.y) * 0.5 * rect.height(),
    );
    if !rect.contains(p) {
        return;
    }
    // About 2.5 Å on screen, at least 7 points.
    let px_per_a = rect.height() / (2.0 * clip.w * (cam.fov_y * 0.5).tan());
    let radius = (2.5 * px_per_a).clamp(7.0, 40.0);
    painter.circle_stroke(
        p,
        radius + 1.5,
        Stroke::new(3.5, Color32::from_black_alpha(140)),
    );
    painter.circle_stroke(p, radius, Stroke::new(2.0, Color32::WHITE));
}

fn hover_label(painter: &egui::Painter, pointer: Pos2, text: &str) {
    let font = FontId::monospace(12.0);
    let galley = painter.layout_no_wrap(text.to_string(), font, theme::TEXT);
    let pad = Vec2::new(7.0, 4.0);
    let mut min = pointer + Vec2::new(14.0, 14.0);
    let size = galley.size() + pad * 2.0;
    let clip = painter.clip_rect();
    if min.x + size.x > clip.right() {
        min.x = pointer.x - size.x - 10.0;
    }
    if min.y + size.y > clip.bottom() {
        min.y = pointer.y - size.y - 10.0;
    }
    let r = Rect::from_min_size(min, size);
    painter.rect(
        r,
        CornerRadius::same(3),
        Color32::from_rgba_unmultiplied(30, 31, 34, 240),
        Stroke::new(1.0, Color32::from_black_alpha(160)),
        egui::StrokeKind::Inside,
    );
    painter.galley(r.min + pad, galley, theme::TEXT);
}

/// Right-click menu of the 3D view: the residue/atom under the pointer,
/// the selection, and the view.
fn context_menu(ui: &mut egui::Ui, scene: &Scene, hit: Option<Hit>, out: &mut Vec<String>) {
    use crate::widgets::menu_cmd;
    let spec = hit.and_then(|h| hit_spec(scene, h));
    if let (Some(hit), Some(spec)) = (hit, spec) {
        let residue = spec.split('@').next().unwrap_or(&spec).to_string();
        let chain = residue.split(':').next().unwrap_or(&residue).to_string();
        let model = hit.model.to_string();
        let title = describe(scene, hit).unwrap_or_else(|| spec.clone());
        let title = title.split("   ").next().unwrap_or(&title).to_string();
        ui.label(theme::section_label(&title));
        menu_cmd(ui, "Select residue", format!("select {residue}"), out);
        menu_cmd(
            ui,
            "Add residue to selection",
            format!("select add {residue}"),
            out,
        );
        if spec.contains('@') {
            menu_cmd(ui, "Select atom", format!("select {spec}"), out);
        }
        menu_cmd(ui, "Select chain", format!("select {chain}"), out);
        menu_cmd(ui, "Select model", format!("select {model}"), out);
        ui.separator();
        menu_cmd(ui, "View residue", format!("view {residue}"), out);
        menu_cmd(
            ui,
            "Show side chain",
            format!("show {residue} & sidechain atoms"),
            out,
        );
        menu_cmd(
            ui,
            "Show residues within 5 Å",
            format!("show {residue} :<5 atoms"),
            out,
        );
        menu_cmd(ui, "Label residue", format!("label {residue}"), out);
        if spec.contains('@') {
            menu_cmd(ui, "Label atom", format!("label {spec} atoms"), out);
        }
        ui.menu_button("Color chain", |ui| {
            crate::models::color_menu(ui, &chain, out)
        });
        ui.menu_button("Color residue", |ui| {
            crate::models::color_menu(ui, &residue, out)
        });
        ui.separator();
    }
    if !scene.selection.is_empty() {
        ui.label(theme::section_label(&format!(
            "Selection ({} atoms)",
            crate::widgets::thousands(scene.selection.atom_count())
        )));
        menu_cmd(ui, "View selection", "view sel".into(), out);
        menu_cmd(ui, "Show atoms", "show sel atoms".into(), out);
        menu_cmd(ui, "Hide atoms", "hide sel atoms".into(), out);
        menu_cmd(
            ui,
            "Show residues within 5 Å",
            "show sel :<5 atoms".into(),
            out,
        );
        menu_cmd(ui, "Label residues", "label sel".into(), out);
        ui.menu_button("Color", |ui| crate::models::color_menu(ui, "sel", out));
        ui.menu_button("Display", |ui| crate::models::display_menu(ui, "sel", out));
        menu_cmd(ui, "Clear selection", "select clear".into(), out);
        ui.separator();
    }
    if scene.is_empty() {
        ui.label(theme::section_label("No models open"));
        return;
    }
    menu_cmd(ui, "Fit all in view", "view".into(), out);
    menu_cmd(ui, "Reset orientation", "view orient".into(), out);
    if scene.motions.is_empty() {
        menu_cmd(ui, "Spin", "roll".into(), out);
    } else {
        menu_cmd(ui, "Stop motion", "stop".into(), out);
        menu_cmd(
            ui,
            "Stop and reset orientation",
            "stop; view orient".into(),
            out,
        );
    }
    if scene.series.is_some() {
        menu_cmd(ui, "Leave model series (Esc)", "mseries off".into(), out);
    }
    if let Some(k) = &scene.color_key {
        let c = if k.shown { "~key" } else { "key" };
        menu_cmd(
            ui,
            if k.shown {
                "Hide color key"
            } else {
                "Show color key"
            },
            c.into(),
            out,
        );
    }
    ui.menu_button("Background", |ui| {
        for name in ["black", "gray", "white"] {
            menu_cmd(ui, name, format!("set bgColor {name}"), out);
        }
    });
}

/// The color key over the view, laid out as in saved images.
fn draw_key(
    painter: &egui::Painter,
    rect: Rect,
    key: &flexview_core::attributes::ColorKey,
    background: flexview_core::Rgba,
) {
    let l = key.layout(rect.width(), rect.height());
    let at = |x: f32, y: f32| rect.min + Vec2::new(x, y);
    let lum =
        0.299 * background[0] as f32 + 0.587 * background[1] as f32 + 0.114 * background[2] as f32;
    let text = if lum < 127.5 {
        Color32::WHITE
    } else {
        Color32::BLACK
    };
    let [x0, y0, x1, y1] = l.bar;
    let mut mesh = egui::Mesh::default();
    let n = 48;
    for i in 0..=n {
        let t = i as f32 / n as f32;
        let x = x0 + t * (x1 - x0);
        let c = key.color_at(t);
        let c = Color32::from_rgb(c[0], c[1], c[2]);
        let base = mesh.vertices.len() as u32;
        mesh.colored_vertex(at(x, y0), c);
        mesh.colored_vertex(at(x, y1), c);
        if i > 0 {
            mesh.add_triangle(base - 2, base - 1, base);
            mesh.add_triangle(base - 1, base, base + 1);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
    painter.rect_stroke(
        Rect::from_min_max(at(x0, y0), at(x1, y1)),
        CornerRadius::ZERO,
        Stroke::new(1.0, text.gamma_multiply(0.35)),
        egui::StrokeKind::Outside,
    );
    let font = FontId::proportional(l.font);
    for (x, top, s, anchor) in &l.ticks {
        let align = match *anchor {
            a if a < 0.25 => Align2::LEFT_TOP,
            a if a > 0.75 => Align2::RIGHT_TOP,
            _ => Align2::CENTER_TOP,
        };
        painter.text(at(*x, *top), align, s, font.clone(), text);
    }
    if !key.title.is_empty() {
        painter.text(
            at(l.title[0], l.title[1]),
            Align2::LEFT_BOTTOM,
            &key.title,
            font,
            text,
        );
    }
}

fn empty_state(painter: &egui::Painter, rect: Rect) {
    let c = rect.center();
    let top = c.y - 70.0;
    painter.text(
        Pos2::new(c.x, top),
        Align2::CENTER_CENTER,
        "No structures open",
        FontId::proportional(17.0),
        theme::TEXT_WEAK,
    );
    // Where to start, with the keys, as the empty editor of VS Code.
    let rows = [
        ("Open Folder", "Ctrl+Shift+O"),
        ("Go to File", "Ctrl+P"),
        ("Open Files", "Ctrl+O"),
        ("Fetch by ID", "Ctrl+F"),
        ("Command Palette", "Ctrl+Shift+P"),
        ("Command Line", "Enter, or just type"),
    ];
    for (i, (what, keys)) in rows.iter().enumerate() {
        let y = top + 34.0 + i as f32 * 22.0;
        painter.text(
            Pos2::new(c.x - 10.0, y),
            Align2::RIGHT_CENTER,
            what,
            FontId::proportional(13.0),
            theme::TEXT_WEAK,
        );
        painter.text(
            Pos2::new(c.x + 10.0, y),
            Align2::LEFT_CENTER,
            keys,
            FontId::proportional(13.0),
            theme::TEXT_FAINT,
        );
    }
    painter.text(
        Pos2::new(c.x, top + 34.0 + rows.len() as f32 * 22.0 + 14.0),
        Align2::CENTER_CENTER,
        "Double-click a file in the Explorer, or drop files on the window.",
        FontId::proportional(12.5),
        theme::TEXT_FAINT,
    );
}

fn drop_overlay(painter: &egui::Painter, rect: Rect) {
    let r = rect.shrink(10.0);
    painter.rect(
        r,
        CornerRadius::same(6),
        Color32::from_rgba_unmultiplied(78, 140, 230, 24),
        Stroke::new(1.5, theme::ACCENT),
        egui::StrokeKind::Inside,
    );
    painter.text(
        r.center(),
        Align2::CENTER_CENTER,
        "Drop to open",
        FontId::proportional(18.0),
        theme::ACCENT,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use flexview_core::ModelId;

    fn scene() -> Scene {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/1a0m.pdb");
        let st = flexview_io::read_path(std::path::Path::new(path))
            .unwrap()
            .structure;
        let mut scene = Scene::new();
        scene.add(st);
        scene
    }

    #[test]
    fn labels_and_specs_for_hits() {
        let scene = scene();
        let st = &scene.models()[0].structure;
        let ca = st.residues.principal[3];
        let hit = Hit {
            model: ModelId::new(1),
            kind: HitKind::Atom,
            index: ca,
        };
        let num = st.residues.number[3];
        let chain = st.chains.id[st.residues.chain[3] as usize].as_str();
        let label = describe(&scene, hit).unwrap();
        assert!(label.starts_with(&format!("#1/{chain} ")), "{label}");
        assert!(label.contains(&format!(" {num} CA")), "{label}");
        assert_eq!(
            hit_spec(&scene, hit).unwrap(),
            format!("#1/{chain}:{num}@CA")
        );

        let res = Hit {
            kind: HitKind::Residue,
            index: 3,
            ..hit
        };
        assert_eq!(hit_spec(&scene, res).unwrap(), format!("#1/{chain}:{num}"));
        assert!(!describe(&scene, res).unwrap().contains("CA"));

        // Stale hits (model closed, index out of range) give nothing.
        let gone = Hit {
            model: ModelId::new(9),
            ..hit
        };
        assert!(describe(&scene, gone).is_none() && hit_spec(&scene, gone).is_none());
        let bad = Hit {
            index: u32::MAX,
            ..hit
        };
        assert!(describe(&scene, bad).is_none() && hit_spec(&scene, bad).is_none());
    }

    #[test]
    fn ctrl_shift_range_selects_everything_between() {
        let mut s = flexview_cmd::Session::new();
        s.scene = scene();
        let id = ModelId::new(1);
        let st = &s.scene.models()[0].structure;
        let chain = st.residues.chain[0];
        let last = (0..st.residues.len())
            .rev()
            .find(|&r| st.residues.chain[r] == chain)
            .unwrap();
        let (a, b) = ((id, 2), (id, 7.min(last)));
        let spec = range_spec(&s.scene, b, a).expect("same chain");
        flexview_cmd::run(&mut s, &format!("select {spec}")).unwrap();
        let st = &s.scene.models()[0].structure;
        let mask = s.scene.selection.mask(id).unwrap();
        let picked: Vec<usize> = (0..st.residues.len())
            .filter(|&r| st.residues.atoms(r).all(|x| mask[x]))
            .collect();
        assert_eq!(picked, (2..=7.min(last)).collect::<Vec<_>>(), "{spec}");
        // Another model, or an out-of-range anchor, gives no range.
        assert!(range_spec(&s.scene, (ModelId::new(9), 0), a).is_none());
        assert!(range_spec(&s.scene, (id, 100_000), a).is_none());
    }

    #[test]
    fn spec_selects_the_picked_atom() {
        let mut s = flexview_cmd::Session::new();
        s.scene = scene();
        let ca = s.scene.models()[0].structure.residues.principal[3];
        let hit = Hit {
            model: ModelId::new(1),
            kind: HitKind::Bond,
            index: ca,
        };
        let spec = hit_spec(&s.scene, hit).unwrap();
        flexview_cmd::run(&mut s, &format!("select {spec}")).unwrap();
        assert_eq!(s.scene.selection.atom_count(), 1);
        assert!(s.scene.selection.mask(ModelId::new(1)).unwrap()[ca as usize]);
    }
}
