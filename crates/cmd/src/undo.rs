//! `undo` / `redo` for commands run from the command line, the GUI and
//! scripts given with `--cmd` (everything that goes through
//! [`crate::run_logged`]).
//!
//! A step stores the scene state before the command: per model the display
//! (colors, shown atoms, styles, cartoons, labels, cartoon style), shown
//! flag, position, model color, molecular surface, residue attributes and
//! scores; and the selection,
//! graphics settings, pseudobonds, color key, tiling and model series.
//! Displays are shared (`Arc`) and only copied when a model's revision
//! changed, so a step costs about the models the command touched.
//!
//! Not undone: the camera (as ChimeraX), opening and closing models
//! (commands that add or remove models make no step), maps' levels. The state before a command is the state after
//! the previous one, so GUI previews (dragged sliders, scrubbing a series)
//! undo together with the command they end in.

use std::collections::HashMap;
use std::sync::Arc;

use flexview_core::attributes::ColorKey;
use flexview_core::glam::Affine3A;
use flexview_core::molsurf::MolSurface;
use flexview_core::motion::SeriesState;
use flexview_core::structure::Display;
use flexview_core::{Graphics, ModelId, PseudobondGroup, Rgba, Scene, Selection, Tiling};

/// Residue attributes of a structure.
type Attrs = std::collections::BTreeMap<String, Vec<f32>>;

/// Steps kept.
const MAX_STEPS: usize = 50;

#[derive(Clone)]
struct ModelState {
    id: ModelId,
    atoms: usize,
    revision: u64,
    display: Arc<Display>,
    residue_attrs: Arc<Attrs>,
    scores: std::collections::BTreeMap<String, f32>,
    surface: Option<MolSurface>,
    shown: bool,
    position: Affine3A,
    color: Rgba,
}

#[derive(Clone)]
struct SceneState {
    models: Vec<ModelState>,
    selection: Selection,
    graphics: Graphics,
    pseudobonds: Vec<PseudobondGroup>,
    color_key: Option<ColorKey>,
    tiling: Option<Tiling>,
    independent_rotation: bool,
    series: Option<SeriesState>,
}

impl SceneState {
    fn ids(&self) -> Vec<ModelId> {
        self.models.iter().map(|m| m.id).collect()
    }

    /// Whether the scene differs from this state in anything undo restores.
    fn differs(&self, scene: &Scene) -> bool {
        let models = scene.models();
        models.len() != self.models.len()
            || models.iter().zip(&self.models).any(|(m, s)| {
                m.id != s.id
                    || m.revision != s.revision
                    || m.shown != s.shown
                    || m.position != s.position
                    || m.color != s.color
                    || m.scores != s.scores
            })
            || scene.selection.revision() != self.selection.revision()
            || scene.graphics != self.graphics
            || scene.pseudobonds != self.pseudobonds
            || scene.color_key != self.color_key
            || scene.independent_rotation != self.independent_rotation
            || scene.series != self.series
            || scene.tiling.is_some() != self.tiling.is_some()
    }
}

struct Step {
    label: String,
    state: SceneState,
}

#[derive(Default)]
pub struct UndoStack {
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The state after the last logged command.
    last: Option<SceneState>,
    /// Display per model at a revision, shared between steps.
    cache: HashMap<ModelId, (u64, Arc<Display>, Arc<Attrs>)>,
}

impl UndoStack {
    fn capture(&mut self, scene: &Scene) -> SceneState {
        let mut models = Vec::with_capacity(scene.models().len());
        for m in scene.models() {
            let (display, residue_attrs) = match self.cache.get(&m.id) {
                Some((rev, d, at)) if *rev == m.revision => (d.clone(), at.clone()),
                _ => {
                    let d = Arc::new(m.structure.display.clone());
                    let at = Arc::new(m.structure.residue_attrs.clone());
                    self.cache.insert(m.id, (m.revision, d.clone(), at.clone()));
                    (d, at)
                }
            };
            models.push(ModelState {
                id: m.id,
                atoms: m.structure.atoms.len(),
                revision: m.revision,
                display,
                residue_attrs,
                scores: m.scores.clone(),
                surface: m.surface.clone(),
                shown: m.shown,
                position: m.position,
                color: m.color,
            });
        }
        self.cache
            .retain(|id, _| scene.models().iter().any(|m| m.id == *id));
        SceneState {
            models,
            selection: scene.selection.clone(),
            graphics: scene.graphics,
            pseudobonds: scene.pseudobonds.clone(),
            color_key: scene.color_key.clone(),
            tiling: scene.tiling.clone(),
            independent_rotation: scene.independent_rotation,
            series: scene.series.clone(),
        }
    }

    /// The state to undo to, before running a command.
    pub(crate) fn before(&mut self, scene: &Scene) -> SceneStateHandle {
        let ids = scene.ids();
        let state = match self.last.take() {
            Some(s) if s.ids() == ids => s,
            _ => self.capture(scene),
        };
        SceneStateHandle(state)
    }

    /// After a command: a step if it changed something undo restores and
    /// did not add or remove models.
    pub(crate) fn after(&mut self, before: SceneStateHandle, label: &str, scene: &Scene) {
        let before = before.0;
        let ids = scene.ids();
        let models_changed = before.ids() != ids;
        if models_changed && before.ids().iter().any(|id| !ids.contains(id)) {
            // Closed models: older steps may name ids now reused.
            self.undo.clear();
            self.redo.clear();
        }
        if !models_changed && before.differs(scene) {
            self.undo.push(Step {
                label: label.trim().to_string(),
                state: before,
            });
            if self.undo.len() > MAX_STEPS {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
        self.last = Some(self.capture(scene));
    }

    pub fn can_undo(&self) -> Option<&str> {
        self.undo.last().map(|s| s.label.as_str())
    }

    pub fn can_redo(&self) -> Option<&str> {
        self.redo.last().map(|s| s.label.as_str())
    }

    fn restore(&mut self, state: &SceneState, scene: &mut Scene) {
        for ms in &state.models {
            let Some(m) = scene.get(ms.id) else { continue };
            if m.structure.atoms.len() != ms.atoms {
                continue;
            }
            let display_changed = m.revision != ms.revision;
            let other_changed = m.color != ms.color
                || m.scores != ms.scores
                || m.surface.as_ref().map(|x| (x.transparency, x.shown))
                    != ms.surface.as_ref().map(|x| (x.transparency, x.shown))
                || m.surface.is_some() != ms.surface.is_some();
            if display_changed || other_changed {
                let m = scene.get_mut(ms.id).expect("present");
                m.structure.display = (*ms.display).clone();
                m.structure.residue_attrs = (*ms.residue_attrs).clone();
                m.scores = ms.scores.clone();
                m.surface = ms.surface.clone();
                m.color = ms.color;
                // The restored state is the one cached: share it.
                self.cache.insert(
                    ms.id,
                    (m.revision, ms.display.clone(), ms.residue_attrs.clone()),
                );
            }
            scene.set_shown(ms.id, ms.shown);
            scene.set_position(ms.id, ms.position);
        }
        scene.selection = state.selection.clone();
        scene.graphics = state.graphics;
        scene.pseudobonds = state.pseudobonds.clone();
        scene.color_key = state.color_key.clone();
        scene.tiling = state.tiling.clone();
        scene.independent_rotation = state.independent_rotation;
        scene.series = state.series.clone();
    }

    /// Undo the last step; returns its label.
    pub(crate) fn undo(&mut self, scene: &mut Scene) -> Option<String> {
        let step = self.undo.pop()?;
        let current = self.capture(scene);
        self.restore(&step.state, scene);
        self.redo.push(Step {
            label: step.label.clone(),
            state: current,
        });
        self.last = Some(self.capture(scene));
        Some(step.label)
    }

    pub(crate) fn redo(&mut self, scene: &mut Scene) -> Option<String> {
        let step = self.redo.pop()?;
        let current = self.capture(scene);
        self.restore(&step.state, scene);
        self.undo.push(Step {
            label: step.label.clone(),
            state: current,
        });
        self.last = Some(self.capture(scene));
        Some(step.label)
    }
}

/// The state before a command (opaque outside this module).
pub(crate) struct SceneStateHandle(SceneState);

/// `undo` (ChimeraX).
pub(crate) fn undo(
    s: &mut crate::Session,
    a: &mut crate::args::Args,
) -> Result<(), crate::CmdError> {
    a.finish()?;
    match s.undo.undo(&mut s.scene) {
        Some(label) => {
            s.log.info(format!("Undo {label}"));
            Ok(())
        }
        None => Err(crate::CmdError::Failed("nothing to undo".into())),
    }
}

/// `redo` (ChimeraX).
pub(crate) fn redo(
    s: &mut crate::Session,
    a: &mut crate::args::Args,
) -> Result<(), crate::CmdError> {
    a.finish()?;
    match s.undo.redo(&mut s.scene) {
        Some(label) => {
            s.log.info(format!("Redo {label}"));
            Ok(())
        }
        None => Err(crate::CmdError::Failed("nothing to redo".into())),
    }
}
