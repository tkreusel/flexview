//! Rotations and translations spread over frames (`turn y 1 360`,
//! `roll`, `move x 2 50`). The app advances them once per drawn frame;
//! `wait` advances them immediately (scripts, `--nogui`).

use glam::{Affine3A, Quat, Vec3};

use crate::scene::{ModelId, Scene};

#[derive(Clone, Debug, PartialEq)]
pub enum MotionKind {
    /// Rotate by `angle` radians per frame about `axis` (screen
    /// coordinates: x right, y up, z toward the viewer).
    Turn { axis: Vec3, angle: f32 },
    /// Move by `distance` Å per frame along `axis` (screen coordinates).
    Move { axis: Vec3, distance: f32 },
    /// Show `ids` one at a time for `pause` frames each (`mseries`);
    /// `total` is the motion's frame count at the start.
    Series {
        ids: Vec<ModelId>,
        pause: u32,
        total: u32,
    },
}

/// Flipping through models one at a time (`mseries`): the models in
/// order and which were shown before (restored by `mseries off`).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SeriesState {
    pub ids: Vec<ModelId>,
    pub before: Vec<(ModelId, bool)>,
}

impl SeriesState {
    /// Start a series over `ids`, remembering what is shown now.
    pub fn new(scene: &Scene, ids: Vec<ModelId>) -> SeriesState {
        let before = ids
            .iter()
            .filter_map(|&id| Some((id, scene.get(id)?.shown)))
            .collect();
        SeriesState { ids, before }
    }

    /// Position of the one model of the series that is shown, if exactly
    /// one is.
    pub fn current(&self, scene: &Scene) -> Option<usize> {
        let mut shown = self
            .ids
            .iter()
            .enumerate()
            .filter(|(_, id)| scene.get(**id).is_some_and(|m| m.shown))
            .map(|(i, _)| i);
        match (shown.next(), shown.next()) {
            (Some(i), None) => Some(i),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Motion {
    pub kind: MotionKind,
    /// Frames still to do; `None` runs until `stop`.
    pub frames: Option<u32>,
    /// Move these models instead of the camera.
    pub models: Option<Vec<ModelId>>,
    /// Rotation center in scene coordinates (default: the center of
    /// rotation, `Camera::center`).
    pub center: Option<Vec3>,
}

impl Scene {
    /// Apply one step of a motion now.
    pub fn apply_motion(&mut self, m: &Motion) {
        match m.kind {
            MotionKind::Turn { axis, angle } => {
                self.turn(axis, angle, m.models.as_deref(), m.center)
            }
            MotionKind::Move { axis, distance } => self.shift(axis, distance, m.models.as_deref()),
            MotionKind::Series {
                ref ids,
                pause,
                total,
            } => {
                if ids.is_empty() {
                    return;
                }
                let done = total - m.frames.unwrap_or(total).min(total);
                let index = (done / pause.max(1)) as usize % ids.len();
                self.show_only(ids, ids[index]);
            }
        }
    }

    /// One frame of every running motion; finished motions are removed.
    /// Returns whether any motion is still running.
    pub fn step_motions(&mut self) -> bool {
        let motions = std::mem::take(&mut self.motions);
        let mut keep = Vec::with_capacity(motions.len());
        for mut m in motions {
            self.apply_motion(&m);
            match &mut m.frames {
                Some(n) if *n <= 1 => {}
                Some(n) => {
                    *n -= 1;
                    keep.push(m);
                }
                None => keep.push(m),
            }
        }
        // Commands run during the step may have queued new motions.
        keep.append(&mut self.motions);
        self.motions = keep;
        !self.motions.is_empty()
    }

    /// Show `id` and hide the other models of `ids`.
    pub fn show_only(&mut self, ids: &[ModelId], id: ModelId) {
        for &other in ids {
            self.set_shown(other, other == id);
        }
    }

    fn turn(
        &mut self,
        axis_view: Vec3,
        angle: f32,
        models: Option<&[ModelId]>,
        center: Option<Vec3>,
    ) {
        let Some(axis_view) = axis_view.try_normalize() else {
            return;
        };
        let q = self.camera.world_rotation(axis_view, angle);
        let c = center.unwrap_or(self.camera.center);
        match models {
            Some(ids) => {
                let about = Affine3A::from_translation(c)
                    * Affine3A::from_quat(q)
                    * Affine3A::from_translation(-c);
                for &id in ids {
                    if let Some(pos) = self.get(id).map(|m| m.position) {
                        self.set_position(id, about * pos);
                    }
                }
            }
            None => {
                // Rotate the view about `c`: the camera turns and its center
                // moves so that `c` stays where it is on screen.
                let r = self.camera.rotation;
                self.camera.rotate(axis_view, angle);
                let rq = Quat::from_axis_angle(axis_view, angle);
                let back = r.inverse() * rq.inverse() * r;
                self.camera.center = c - back * (c - self.camera.center);
            }
        }
    }

    fn shift(&mut self, axis_view: Vec3, distance: f32, models: Option<&[ModelId]>) {
        let Some(axis_view) = axis_view.try_normalize() else {
            return;
        };
        let world = self.camera.rotation.inverse() * axis_view * distance;
        match models {
            Some(ids) => {
                for &id in ids {
                    if let Some(pos) = self.get(id).map(|m| m.position) {
                        self.set_position(id, Affine3A::from_translation(world) * pos);
                    }
                }
            }
            // Moving the scene by +d equals moving the camera by -d.
            None => self.camera.center -= world,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::structure::Structure;

    fn view_of(scene: &Scene, p: Vec3) -> Vec3 {
        scene.camera.view_matrix().transform_point3(p)
    }

    #[test]
    fn turn_about_a_center_keeps_it_fixed() {
        let mut scene = Scene::new();
        let c = Vec3::new(3.0, -2.0, 5.0);
        let before = view_of(&scene, c);
        scene.apply_motion(&Motion {
            kind: MotionKind::Turn {
                axis: Vec3::Y,
                angle: 0.7,
            },
            frames: None,
            models: None,
            center: Some(c),
        });
        assert!((view_of(&scene, c) - before).length() < 1e-4);
        // Another point did move.
        assert!((view_of(&scene, Vec3::ZERO) - view_of(&Scene::new(), Vec3::ZERO)).length() > 0.1);
    }

    #[test]
    fn series_shows_one_model_at_a_time() {
        let mut scene = Scene::new();
        let ids: Vec<ModelId> = (0..3).map(|_| scene.add(Structure::default())).collect();
        scene.motions.push(Motion {
            kind: MotionKind::Series {
                ids: ids.clone(),
                pause: 2,
                total: 6,
            },
            frames: Some(6),
            models: None,
            center: None,
        });
        let mut seen = Vec::new();
        while !scene.motions.is_empty() {
            scene.step_motions();
            let shown: Vec<ModelId> = scene
                .models()
                .iter()
                .filter(|m| m.shown)
                .map(|m| m.id)
                .collect();
            assert_eq!(shown.len(), 1);
            seen.push(shown[0]);
        }
        assert_eq!(seen, vec![ids[0], ids[0], ids[1], ids[1], ids[2], ids[2]]);
    }

    #[test]
    fn frames_run_out_and_forever_runs_on() {
        let mut scene = Scene::new();
        let id = scene.add(Structure::default());
        scene.motions.push(Motion {
            kind: MotionKind::Move {
                axis: Vec3::X,
                distance: 1.0,
            },
            frames: Some(3),
            models: Some(vec![id]),
            center: None,
        });
        scene.motions.push(Motion {
            kind: MotionKind::Turn {
                axis: Vec3::Y,
                angle: 0.01,
            },
            frames: None,
            models: None,
            center: None,
        });
        for _ in 0..5 {
            assert!(scene.step_motions());
        }
        assert_eq!(scene.motions.len(), 1); // the move finished after 3 frames
        // 3 Å along screen x (which turns with the camera meanwhile).
        let moved = Vec3::from(scene.get(id).unwrap().position.translation);
        assert!((moved.length() - 3.0).abs() < 1e-3, "{moved}");
    }
}
