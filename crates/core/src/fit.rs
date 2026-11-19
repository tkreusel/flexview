//! Rigid fitting of atoms into a density map (`fitmap`, atom mode as in
//! ChimeraX): maximize the mean map value at the atom positions by steepest
//! ascent in translation and rotation about the atoms' center, with step
//! sizes that halve when a step does not improve; and a global search from
//! random placements.

use glam::{Affine3A, Quat, Vec3};

use crate::volume::Grid;

/// A map in the scene: its grid and the scene → grid-frame transform.
pub struct MapFrame<'a> {
    pub grid: &'a Grid,
    pub scene_to_grid: Affine3A,
    pub grid_to_scene: Affine3A,
}

impl MapFrame<'_> {
    /// Map value at a scene point (0 outside the grid).
    pub fn value(&self, p: Vec3) -> f32 {
        self.grid
            .interpolate(self.scene_to_grid.transform_point3(p))
            .unwrap_or(0.0)
    }

    /// Gradient at a scene point (central differences, half a voxel).
    fn gradient(&self, p: Vec3) -> Vec3 {
        let q = self.scene_to_grid.transform_point3(p);
        let h = self.grid.step * 0.5;
        let v = |d: Vec3| self.grid.interpolate(q + d).unwrap_or(0.0);
        let g = Vec3::new(
            (v(Vec3::X * h.x) - v(-Vec3::X * h.x)) / (2.0 * h.x),
            (v(Vec3::Y * h.y) - v(-Vec3::Y * h.y)) / (2.0 * h.y),
            (v(Vec3::Z * h.z) - v(-Vec3::Z * h.z)) / (2.0 * h.z),
        );
        // Grid-frame direction back to the scene (rotation part only).
        self.grid_to_scene.transform_vector3(g)
    }

    fn mean(&self, points: &[Vec3], t: &Affine3A) -> f32 {
        points
            .iter()
            .map(|&p| self.value(t.transform_point3(p)))
            .sum::<f32>()
            / points.len().max(1) as f32
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Fit {
    /// Scene transform to apply to the atoms (and their models).
    pub transform: Affine3A,
    /// The metric at the fit: mean map value at the atoms, or correlation.
    pub mean: f32,
    pub steps: usize,
}

impl Fit {
    /// Shift of the atoms' center (Å) and rotation angle (degrees).
    pub fn motion(&self, points: &[Vec3]) -> (f32, f32) {
        let c = centroid(points);
        let shift = self.transform.transform_point3(c).distance(c);
        let (_, rot, _) = self.transform.to_scale_rotation_translation();
        (shift, rot.to_axis_angle().1.to_degrees().abs())
    }
}

pub fn centroid(points: &[Vec3]) -> Vec3 {
    points.iter().copied().sum::<Vec3>() / points.len().max(1) as f32
}

/// What a fit maximizes.
#[derive(Clone, Copy, Debug)]
pub enum Metric<'a> {
    /// Mean map value at the points (atom mode).
    Mean,
    /// Correlation about zero (cosine) between these weights (a map
    /// simulated from the atoms, sampled at `points`) and the map there.
    Correlation(&'a [f32]),
}

impl Metric<'_> {
    fn weight(&self, i: usize) -> f32 {
        match self {
            Metric::Mean => 1.0,
            Metric::Correlation(w) => w[i],
        }
    }

    fn score(&self, map: &MapFrame, points: &[Vec3], t: &Affine3A) -> f32 {
        match self {
            Metric::Mean => map.mean(points, t),
            Metric::Correlation(w) => correlation(map, points, w, t).0,
        }
    }
}

/// Correlation about zero, correlation about the mean and overlap (sum of
/// products) between `weights` at `points` and the map there.
pub fn correlation(
    map: &MapFrame,
    points: &[Vec3],
    weights: &[f32],
    t: &Affine3A,
) -> (f32, f32, f32) {
    let v: Vec<f32> = points
        .iter()
        .map(|&p| map.value(t.transform_point3(p)))
        .collect();
    let n = v.len().max(1) as f64;
    let (mut wv, mut ww, mut vv, mut sw, mut sv) = (0f64, 0f64, 0f64, 0f64, 0f64);
    for (&a, &b) in weights.iter().zip(&v) {
        let (a, b) = (a as f64, b as f64);
        wv += a * b;
        ww += a * a;
        vv += b * b;
        sw += a;
        sv += b;
    }
    let cos = if ww > 0.0 && vv > 0.0 {
        wv / (ww * vv).sqrt()
    } else {
        0.0
    };
    let (mw, mv) = (sw / n, sv / n);
    let cov = wv - n * mw * mv;
    let (dw, dv) = (ww - n * mw * mw, vv - n * mv * mv);
    let about_mean = if dw > 0.0 && dv > 0.0 {
        cov / (dw * dv).sqrt()
    } else {
        0.0
    };
    (cos as f32, about_mean as f32, wv as f32)
}

/// Local optimization of the mean map value from `start` (applied to
/// `points`, scene coordinates).
pub fn local_fit(map: &MapFrame, points: &[Vec3], start: Affine3A, max_steps: usize) -> Fit {
    local_fit_metric(map, points, Metric::Mean, start, max_steps)
}

/// Local optimization of `metric`: steps along the (weighted) map
/// gradient force and torque, accepted when the metric improves.
pub fn local_fit_metric(
    map: &MapFrame,
    points: &[Vec3],
    metric: Metric,
    start: Affine3A,
    max_steps: usize,
) -> Fit {
    let mut t = start;
    let mut best = metric.score(map, points, &t);
    let min_step = map.grid.step.min_element() * 0.01;
    let mut shift = map.grid.step.min_element() * 0.5;
    let mut angle = 2.0f32.to_radians();
    let mut steps = 0;
    while steps < max_steps && (shift > min_step || angle > 0.01f32.to_radians()) {
        steps += 1;
        let moved: Vec<Vec3> = points.iter().map(|&p| t.transform_point3(p)).collect();
        let c = centroid(&moved);
        let (mut force, mut torque) = (Vec3::ZERO, Vec3::ZERO);
        for (i, &p) in moved.iter().enumerate() {
            let g = map.gradient(p) * metric.weight(i);
            force += g;
            torque += (p - c).cross(g);
        }
        let mut improved = false;
        if let Some(dir) = force.try_normalize() {
            let trial = Affine3A::from_translation(dir * shift) * t;
            let v = metric.score(map, points, &trial);
            if v > best {
                (t, best, improved) = (trial, v, true);
            }
        }
        if let Some(axis) = torque.try_normalize() {
            let r = Affine3A::from_translation(c)
                * Affine3A::from_quat(Quat::from_axis_angle(axis, angle))
                * Affine3A::from_translation(-c);
            let trial = r * t;
            let v = metric.score(map, points, &trial);
            if v > best {
                (t, best, improved) = (trial, v, true);
            }
        }
        if improved {
            shift *= 1.2;
            angle *= 1.2;
        } else {
            shift *= 0.5;
            angle *= 0.5;
        }
    }
    Fit {
        transform: t,
        mean: best,
        steps,
    }
}

/// Small deterministic random numbers (xorshift64*), for reproducible
/// searches.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next_f32(&mut self) -> f32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        ((self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32) / (1u64 << 24) as f32
    }

    /// Uniformly random rotation (Shoemake).
    pub fn rotation(&mut self) -> Quat {
        let (u1, u2, u3) = (self.next_f32(), self.next_f32(), self.next_f32());
        let tau = std::f32::consts::TAU;
        let (a, b) = ((1.0 - u1).sqrt(), u1.sqrt());
        Quat::from_xyzw(
            a * (tau * u2).sin(),
            a * (tau * u2).cos(),
            b * (tau * u3).sin(),
            b * (tau * u3).cos(),
        )
        .normalize()
    }
}

/// Start placements for a global search: the atoms' center on random map
/// points at or above `level` (scene coordinates), random orientations.
pub fn random_starts(
    map: &MapFrame,
    points: &[Vec3],
    level: f32,
    count: usize,
    seed: u64,
) -> Vec<Affine3A> {
    let g = map.grid;
    let [nx, ny, nz] = g.size;
    let mut above = Vec::new();
    let stride = ((nx * ny * nz) / 200_000).max(1);
    for (k, &v) in g.data.iter().enumerate().step_by(stride) {
        if v >= level {
            let (x, y, z) = (k % nx, (k / nx) % ny, k / (nx * ny));
            above.push(
                map.grid_to_scene
                    .transform_point3(g.point(Vec3::new(x as f32, y as f32, z as f32))),
            );
        }
    }
    if above.is_empty() {
        return Vec::new();
    }
    let c = centroid(points);
    let mut rng = Rng::new(seed);
    (0..count)
        .map(|_| {
            let target =
                above[((rng.next_f32() * above.len() as f32) as usize).min(above.len() - 1)];
            Affine3A::from_translation(target)
                * Affine3A::from_quat(rng.rotation())
                * Affine3A::from_translation(-c)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A map of Gaussian blobs at `centers`.
    fn blob_map(centers: &[Vec3]) -> Grid {
        let n = 40;
        let step = 0.5;
        let origin = Vec3::splat(-10.0);
        let mut data = vec![0.0f32; n * n * n];
        for z in 0..n {
            for y in 0..n {
                for x in 0..n {
                    let p = origin + Vec3::new(x as f32, y as f32, z as f32) * step;
                    data[x + n * (y + n * z)] = centers
                        .iter()
                        .map(|c| (-(p.distance_squared(*c)) / 2.0).exp())
                        .sum();
                }
            }
        }
        Grid::new([n, n, n], data, origin, Vec3::splat(step))
    }

    #[test]
    fn local_fit_recovers_a_displacement() {
        let truth = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(3.8, 0.0, 0.0),
            Vec3::new(3.8, 3.8, 0.0),
            Vec3::new(0.0, 3.8, 2.0),
            Vec3::new(-2.0, 1.0, 3.0),
        ];
        let grid = blob_map(&truth);
        let map = MapFrame {
            grid: &grid,
            scene_to_grid: Affine3A::IDENTITY,
            grid_to_scene: Affine3A::IDENTITY,
        };
        let off = Affine3A::from_translation(Vec3::new(0.8, -0.6, 0.5))
            * Affine3A::from_quat(Quat::from_rotation_z(8f32.to_radians()));
        let start: Vec<Vec3> = truth.iter().map(|&p| off.transform_point3(p)).collect();
        let fit = local_fit(&map, &start, Affine3A::IDENTITY, 2000);
        let err = start
            .iter()
            .zip(&truth)
            .map(|(p, q)| fit.transform.transform_point3(*p).distance(*q))
            .fold(0.0f32, f32::max);
        assert!(err < 0.15, "max error {err} after {} steps", fit.steps);
        assert!(fit.mean > map.mean(&start, &Affine3A::IDENTITY));
        let (shift, angle) = fit.motion(&start);
        assert!(shift > 0.5 && angle > 5.0, "{shift} {angle}");

        // A search from random placements finds it too.
        let starts = random_starts(&map, &start, 0.5, 30, 7);
        assert_eq!(starts.len(), 30);
        let best = starts
            .iter()
            .map(|s| local_fit(&map, &start, *s, 2000))
            .max_by(|a, b| a.mean.total_cmp(&b.mean))
            .unwrap();
        assert!(best.mean > 0.9 * fit.mean, "{} vs {}", best.mean, fit.mean);
    }

    #[test]
    fn correlation_fit_recovers_a_displacement() {
        let truth = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(3.8, 0.0, 0.0),
            Vec3::new(3.8, 3.8, 0.0),
            Vec3::new(-2.0, 1.0, 3.0),
        ];
        let grid = blob_map(&truth);
        let map = MapFrame {
            grid: &grid,
            scene_to_grid: Affine3A::IDENTITY,
            grid_to_scene: Affine3A::IDENTITY,
        };
        // The "simulated" map is the same blobs, sampled where dense.
        let [n, _, _] = grid.size;
        let (mut pts, mut w) = (Vec::new(), Vec::new());
        for (k, &v) in grid.data.iter().enumerate() {
            if v > 0.3 {
                let ijk = Vec3::new((k % n) as f32, ((k / n) % n) as f32, (k / (n * n)) as f32);
                pts.push(grid.point(ijk));
                w.push(v);
            }
        }
        let off = Affine3A::from_translation(Vec3::new(0.7, 0.4, -0.5))
            * Affine3A::from_quat(Quat::from_rotation_x(6f32.to_radians()));
        let moved: Vec<Vec3> = pts.iter().map(|&p| off.transform_point3(p)).collect();
        let before = correlation(&map, &moved, &w, &Affine3A::IDENTITY).0;
        let fit = local_fit_metric(
            &map,
            &moved,
            Metric::Correlation(&w),
            Affine3A::IDENTITY,
            2000,
        );
        let (cos, about_mean, _) = correlation(&map, &moved, &w, &fit.transform);
        assert!(cos > 0.999 && cos > before, "{before} -> {cos}");
        assert!(about_mean > 0.99, "{about_mean}");
        let err = (fit.transform * off)
            .transform_point3(truth[3])
            .distance(truth[3]);
        assert!(err < 0.15, "{err}");
    }

    #[test]
    fn random_rotations_are_unit() {
        let mut r = Rng::new(1);
        for _ in 0..100 {
            assert!((r.rotation().length() - 1.0).abs() < 1e-4);
            let x = r.next_f32();
            assert!((0.0..1.0).contains(&x));
        }
    }
}
