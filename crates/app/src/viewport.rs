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
use flexview_core::glam::{Affine3A, Vec3};
use flexview_core::structure::NONE;
use flexview_core::{ModelId, Scene, Structure};
use flexview_gfx::{Hit, HitKind, Renderer, wgpu};

use crate::theme;

/// Radians of rotation per point dragged.
const ROTATE_SPEED: f32 = 0.008;

pub struct Viewport {
    renderer: Option<Rc<RefCell<Renderer>>>,
    /// Pixel size of the view, shared with the `save` image saver.
    pub view_size: Rc<Cell<[u32; 2]>>,
    texture: Option<(egui::TextureId, u64)>,
    hover: Option<([u32; 2], Option<Hit>)>,
    /// What the pointer is over now (the last pick, if it is for the
    /// pointer position); `None` when the pointer is elsewhere.
    hit_now: Option<Hit>,
    last_pick_key: u64,
}

impl Viewport {
    pub fn new(renderer: Option<Rc<RefCell<Renderer>>>) -> Self {
        Viewport {
            renderer,
            view_size: Rc::new(Cell::new([1200, 900])),
            texture: None,
            hover: None,
            hit_now: None,
            last_pick_key: 0,
        }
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
    ) -> Vec<String> {
        let mut commands = Vec::new();
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        // Pixels rendered per point: UI scale times `graphics quality
        // renderScale` (lower on slow GPUs; the texture is upscaled).
        let ppp = ui.ctx().pixels_per_point() * scene.graphics.quality.render_scale;
        let size_px = [
            ((rect.width() * ppp).round() as u32).max(1),
            ((rect.height() * ppp).round() as u32).max(1),
        ];
        self.view_size.set(size_px);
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

        if let Some(result) = r.poll_pick() {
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

        r.render(scene, size_px, ppp, pick);
        if let (Some(rs), Some(view)) = (frame.wgpu_render_state(), r.view_texture()) {
            let generation = r.view_generation();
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
        let stats = r.stats();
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
            let add = ui.input(|i| i.modifiers.shift);
            match current_hit {
                Some(Some(hit)) => {
                    if let Some(spec) = hit_spec(scene, hit) {
                        commands.push(if add {
                            format!("select add {spec}")
                        } else {
                            format!("select {spec}")
                        });
                    }
                }
                Some(None) if !add => commands.push("select clear".into()),
                _ => {}
            }
        }

        if scene.is_empty() {
            empty_state(&painter, rect);
        } else {
            status_overlay(&painter, rect, scene, &stats);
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
        let angle = d.length() * ROTATE_SPEED;
        if angle > 0.0 {
            // Screen y points down; see Camera::rotate for the axis convention.
            let axis = Vec3::new(d.y, d.x, 0.0);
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
    let updates: Vec<_> = scene
        .models()
        .iter()
        .filter(|m| m.shown)
        .filter_map(|m| {
            let c = m.bounds()?.center;
            let about = Affine3A::from_translation(c)
                * Affine3A::from_quat(q)
                * Affine3A::from_translation(-c);
            Some((m.id, about * m.position))
        })
        .collect();
    for (id, pos) in updates {
        scene.set_position(id, pos);
    }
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
    let font = FontId::monospace(12.5);
    let galley = painter.layout_no_wrap(text.to_string(), font, theme::TEXT);
    let pad = Vec2::new(8.0, 5.0);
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
        CornerRadius::same(6),
        Color32::from_rgba_unmultiplied(22, 25, 31, 235),
        Stroke::new(1.0, theme::BORDER),
        egui::StrokeKind::Inside,
    );
    painter.galley(r.min + pad, galley, theme::TEXT);
}

fn pill(painter: &egui::Painter, anchor: Pos2, align: Align2, text: &str, color: Color32) {
    let galley = painter.layout_no_wrap(text.to_string(), FontId::proportional(11.5), color);
    let pad = Vec2::new(9.0, 4.0);
    let size = galley.size() + pad * 2.0;
    let r = align.anchor_size(anchor, size);
    painter.rect_filled(
        r,
        CornerRadius::same(10),
        Color32::from_rgba_unmultiplied(18, 20, 25, 190),
    );
    painter.galley(r.min + pad, galley, color);
}

fn thousands(n: usize) -> String {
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

fn status_overlay(
    painter: &egui::Painter,
    rect: Rect,
    scene: &Scene,
    stats: &flexview_gfx::FrameStats,
) {
    let shown = scene.models().iter().filter(|m| m.shown).count();
    let total = scene.models().len();
    let mut text = if shown == total {
        format!(
            "{} model{}",
            thousands(total),
            if total == 1 { "" } else { "s" }
        )
    } else {
        format!("{shown} of {total} models shown")
    };
    text.push_str(&format!(
        "  ·  {} atoms  ·  {} triangles",
        thousands(stats.atoms),
        thousands(stats.triangles)
    ));
    let selected = scene.selection.atom_count();
    if selected > 0 {
        text.push_str(&format!("  ·  {} selected", thousands(selected)));
    }
    if scene.independent_rotation {
        text.push_str("  ·  tiled");
    }
    pill(
        painter,
        rect.left_bottom() + Vec2::new(10.0, -10.0),
        Align2::LEFT_BOTTOM,
        &text,
        theme::TEXT_WEAK,
    );
    pill(
        painter,
        rect.right_bottom() + Vec2::new(-10.0, -10.0),
        Align2::RIGHT_BOTTOM,
        "drag rotate  ·  right-drag pan  ·  scroll zoom  ·  ctrl-click select",
        theme::TEXT_FAINT,
    );
}

fn empty_state(painter: &egui::Painter, rect: Rect) {
    let c = rect.center();
    let card = Rect::from_center_size(c, Vec2::new(500.0, 190.0));
    painter.rect(
        card,
        CornerRadius::same(14),
        Color32::from_rgba_unmultiplied(30, 34, 42, 200),
        Stroke::new(1.0, theme::BORDER),
        egui::StrokeKind::Inside,
    );
    // A small three-atom motif as a logo.
    let logo = card.center_top() + Vec2::new(0.0, 38.0);
    for (off, col) in [
        (Vec2::new(-16.0, 6.0), theme::ACCENT),
        (Vec2::new(0.0, -6.0), Color32::from_rgb(240, 120, 110)),
        (Vec2::new(16.0, 6.0), Color32::from_rgb(120, 210, 150)),
    ] {
        painter.line_segment([logo, logo + off], Stroke::new(3.0, theme::TEXT_FAINT));
        painter.circle_filled(logo + off, 7.0, col);
    }
    painter.circle_filled(logo, 5.0, theme::TEXT_WEAK);
    painter.text(
        card.center_top() + Vec2::new(0.0, 80.0),
        Align2::CENTER_CENTER,
        "Drop structures here",
        FontId::proportional(20.0),
        theme::TEXT,
    );
    painter.text(
        card.center_top() + Vec2::new(0.0, 110.0),
        Align2::CENTER_CENTER,
        "PDB · mmCIF · .cxc scripts   —   or File ▸ Open (Ctrl+O)",
        FontId::proportional(13.0),
        theme::TEXT_WEAK,
    );
    painter.text(
        card.center_top() + Vec2::new(0.0, 148.0),
        Align2::CENTER_CENTER,
        "open designs/*.pdb; mm all to #1; tile; color bfactor",
        FontId::monospace(11.5),
        theme::TEXT_FAINT,
    );
}

fn drop_overlay(painter: &egui::Painter, rect: Rect) {
    let r = rect.shrink(12.0);
    painter.rect(
        r,
        CornerRadius::same(14),
        Color32::from_rgba_unmultiplied(86, 156, 255, 28),
        Stroke::new(2.0, theme::ACCENT),
        egui::StrokeKind::Inside,
    );
    painter.text(
        r.center(),
        Align2::CENTER_CENTER,
        "Release to open",
        FontId::proportional(22.0),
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
