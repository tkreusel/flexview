//! Molecular surfaces (ChimeraX `surface`): per chain, the solvent
//! excluded surface computed on a grid, or with a resolution a Gaussian
//! surface. Vertices carry the residue of the nearest atom for coloring.
//!
//! SES on a grid (as ChimeraX does): mark the points inside the
//! solvent-accessible volume (atom radius + probe), take each point's
//! Euclidean distance to the nearest point outside it (exact separable
//! distance transform), and contour `distance = probe`: convex patches
//! follow the atoms, concave ones the rolling probe.

use std::sync::Arc;

use glam::Vec3;
use rayon::prelude::*;

use crate::gaussian::{GaussianParams, gaussian_grid};
use crate::isosurface::{SurfaceMesh, contour};
use crate::volume::Grid;

/// A model's molecular surface and how it is shown.
#[derive(Clone, Debug)]
pub struct MolSurface {
    pub mesh: Arc<SurfaceMesh>,
    /// Residue index of each vertex (nearest atom's residue).
    pub vertex_residue: Arc<Vec<u32>>,
    /// 0 = opaque.
    pub transparency: f32,
    pub shown: bool,
    /// How it was computed (sessions recompute it).
    pub params: SurfaceParams,
    /// Chain IDs enclosed.
    pub chains: Vec<String>,
    /// Per-vertex colors (`coulombic`), overriding the residue colors;
    /// cleared when residues are recolored.
    pub vertex_colors: Option<Arc<Vec<crate::color::Rgba>>>,
    /// Mean vertex color per residue (for SVG export of colored surfaces).
    pub residue_colors: Option<Arc<std::collections::HashMap<u32, crate::color::Rgba>>>,
}

/// Options of `surface`.
#[derive(Clone, Copy, Debug)]
pub struct SurfaceParams {
    pub probe: f32,
    pub spacing: f32,
    /// Gaussian surface at this resolution instead of SES.
    pub resolution: Option<f32>,
}

impl Default for SurfaceParams {
    fn default() -> Self {
        SurfaceParams {
            probe: 1.4,
            spacing: 0.5,
            resolution: None,
        }
    }
}

/// Surface of one set of atoms (one chain).
pub fn surface(points: &[Vec3], radii: &[f32], weights: &[f32], p: &SurfaceParams) -> SurfaceMesh {
    if points.is_empty() {
        return SurfaceMesh::default();
    }
    match p.resolution {
        Some(res) if res > 0.0 => {
            // ChimeraX: grid 0.1 × resolution, level half the lowest density
            // at an atom center.
            let mut g = GaussianParams::for_resolution(res);
            g.spacing = if p.spacing > 0.0 {
                p.spacing.min(0.1 * res).max(0.1 * res)
            } else {
                0.1 * res
            };
            let grid = gaussian_grid(points, weights, &g);
            let level = 0.5
                * points
                    .iter()
                    .filter_map(|&q| grid.interpolate(q))
                    .fold(f32::INFINITY, f32::min);
            contour(&grid, level, 1, false)
        }
        _ => ses(points, radii, p.probe, p.spacing),
    }
}

fn ses(points: &[Vec3], radii: &[f32], probe: f32, spacing: f32) -> SurfaceMesh {
    let spacing = spacing.max(0.1);
    let rmax = radii.iter().cloned().fold(0.0, f32::max);
    let pad = rmax + probe + 3.0 * spacing;
    let (lo, hi) = points.iter().fold(
        (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
        |(lo, hi), &q| (lo.min(q), hi.max(q)),
    );
    let origin = lo - Vec3::splat(pad);
    let size = (hi + Vec3::splat(pad) - origin)
        .to_array()
        .map(|e| (e / spacing).ceil() as usize + 1);
    let [nx, ny, nz] = size;

    // Inside the solvent-accessible volume, per z layer (atoms bucketed).
    let reach = rmax + probe;
    let mut layers: Vec<Vec<u32>> = vec![Vec::new(); nz];
    for (i, q) in points.iter().enumerate() {
        let a = (((q.z - reach - origin.z) / spacing).floor().max(0.0)) as usize;
        let b = (((q.z + reach - origin.z) / spacing).ceil() as usize).min(nz - 1);
        for layer in layers.iter_mut().take(b + 1).skip(a) {
            layer.push(i as u32);
        }
    }
    const FAR: f32 = 1e12;
    // Exact depth inside the atoms' spheres (r - distance) near them, so
    // convex patches follow the atoms exactly.
    let near = 2.0 * spacing;
    let mut vdw = vec![f32::NEG_INFINITY; nx * ny * nz];
    // Squared distance seeds: 0 outside the SAS, FAR inside.
    let mut d2 = vec![0f32; nx * ny * nz];
    d2.par_chunks_mut(nx * ny)
        .zip(vdw.par_chunks_mut(nx * ny))
        .zip(layers.par_iter())
        .enumerate()
        .for_each(|(k, ((plane, depth), atoms))| {
            let z = origin.z + k as f32 * spacing;
            for &i in atoms {
                let q = points[i as usize];
                let ra = radii[i as usize];
                let sas = ra + probe;
                let r = sas.max(ra + near);
                let dz = q.z - z;
                let rr = r * r - dz * dz;
                if rr <= 0.0 {
                    continue;
                }
                let rxy = rr.sqrt();
                let j0 = (((q.y - rxy - origin.y) / spacing).ceil().max(0.0)) as usize;
                let j1 =
                    ((((q.y + rxy - origin.y) / spacing).floor()) as isize).min(ny as isize - 1);
                for j in j0..=(j1.max(-1) as usize).min(ny - 1) {
                    if j1 < 0 {
                        break;
                    }
                    let dy = q.y - (origin.y + j as f32 * spacing);
                    let rx2 = rr - dy * dy;
                    if rx2 <= 0.0 {
                        continue;
                    }
                    let rx = rx2.sqrt();
                    let i0 = (((q.x - rx - origin.x) / spacing).ceil().max(0.0)) as usize;
                    let i1 =
                        (((q.x + rx - origin.x) / spacing).floor() as isize).min(nx as isize - 1);
                    if i1 < i0 as isize {
                        continue;
                    }
                    for ii in i0..=i1 as usize {
                        let x = origin.x + ii as f32 * spacing;
                        let d = Vec3::new(q.x - x, dy, dz).length();
                        let at = j * nx + ii;
                        if d < sas {
                            plane[at] = FAR;
                        }
                        if d < ra + near {
                            depth[at] = depth[at].max(ra - d);
                        }
                    }
                }
            }
        });
    distance_transform(&mut d2, size);
    // Field (> 0 inside the SES): distance to the outside minus probe. The
    // outside grid points lie just beyond the true boundary, which biases
    // distances up by about a quarter voxel; take that off, and use the
    // exact atom depth where it is larger (convex patches).
    let bias = 0.25 * spacing;
    let data: Vec<f32> = d2
        .par_iter()
        .zip(vdw.par_iter())
        .map(|(&v, &depth)| (v.sqrt() * spacing - probe - bias).max(depth))
        .collect();
    let grid = Grid::new(size, data, origin, Vec3::splat(spacing));
    contour(&grid, 0.0, 1, false)
}

/// Exact squared Euclidean distance transform (Felzenszwalb–Huttenlocher),
/// in voxel units, separably along x, y and z, each line in parallel.
fn distance_transform(d2: &mut [f32], size: [usize; 3]) {
    let [nx, ny, nz] = size;
    // x: contiguous lines.
    d2.par_chunks_mut(nx).for_each(dt_1d);
    // y: within each z plane.
    d2.par_chunks_mut(nx * ny).for_each(|plane| {
        let mut col = vec![0f32; ny];
        for i in 0..nx {
            for j in 0..ny {
                col[j] = plane[i + nx * j];
            }
            dt_1d(&mut col);
            for j in 0..ny {
                plane[i + nx * j] = col[j];
            }
        }
    });
    // z: columns across planes; computed per (x, y) from a copy.
    let src = d2.to_vec();
    let columns: Vec<Vec<f32>> = (0..nx * ny)
        .into_par_iter()
        .map(|xy| {
            let mut col: Vec<f32> = (0..nz).map(|k| src[xy + nx * ny * k]).collect();
            dt_1d(&mut col);
            col
        })
        .collect();
    for (xy, col) in columns.into_iter().enumerate() {
        for (k, v) in col.into_iter().enumerate() {
            d2[xy + nx * ny * k] = v;
        }
    }
}

/// 1D squared distance transform of sampled function `f` in place: the
/// lower envelope of parabolas `(p - q)² + f(q)`.
fn dt_1d(f: &mut [f32]) {
    let n = f.len();
    if n == 0 {
        return;
    }
    let src = f.to_vec();
    let mut v = vec![0usize; n]; // parabola vertices
    let mut z = vec![0f32; n + 1]; // boundaries
    let mut k = 0;
    z[0] = f32::NEG_INFINITY;
    z[1] = f32::INFINITY;
    let inter = |q: usize, p: usize| -> f32 {
        ((src[q] + (q * q) as f32) - (src[p] + (p * p) as f32)) / (2.0 * q as f32 - 2.0 * p as f32)
    };
    for q in 1..n {
        let mut s = inter(q, v[k]);
        while s <= z[k] {
            if k == 0 {
                break;
            }
            k -= 1;
            s = inter(q, v[k]);
        }
        if s <= z[k] {
            // k == 0 and still dominated: replace the first parabola.
            v[0] = q;
            z[0] = f32::NEG_INFINITY;
            z[1] = f32::INFINITY;
            continue;
        }
        k += 1;
        v[k] = q;
        z[k] = s;
        z[k + 1] = f32::INFINITY;
    }
    k = 0;
    for (q, out) in f.iter_mut().enumerate() {
        while z[k + 1] < q as f32 {
            k += 1;
        }
        let d = q as f32 - v[k] as f32;
        *out = d * d + src[v[k]];
    }
}

/// Residue of the nearest atom for each vertex (spatial hash, 4 Å cells).
pub fn vertex_residues(mesh: &SurfaceMesh, points: &[Vec3], residues: &[u32]) -> Vec<u32> {
    if points.is_empty() {
        return vec![0; mesh.positions.len()];
    }
    const CELL: f32 = 4.0;
    let key = |p: Vec3| ((p / CELL).floor()).as_ivec3();
    let mut cells: std::collections::HashMap<glam::IVec3, Vec<u32>> = Default::default();
    for (i, &p) in points.iter().enumerate() {
        cells.entry(key(p)).or_default().push(i as u32);
    }
    mesh.positions
        .par_iter()
        .map(|&v| {
            let v = Vec3::from(v);
            let c = key(v);
            let mut best = (f32::INFINITY, 0u32);
            for radius in 1..=3 {
                for dx in -radius..=radius {
                    for dy in -radius..=radius {
                        for dz in -radius..=radius {
                            if let Some(list) = cells.get(&(c + glam::IVec3::new(dx, dy, dz))) {
                                for &i in list {
                                    let d = (points[i as usize] - v).length_squared();
                                    if d < best.0 {
                                        best = (d, i);
                                    }
                                }
                            }
                        }
                    }
                }
                if best.0.is_finite() {
                    break;
                }
            }
            residues[best.1 as usize]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_transform_is_exact() {
        // One outside voxel at the center of a 9³ block.
        let n = 9;
        let mut d2 = vec![1e12f32; n * n * n];
        d2[4 + n * (4 + n * 4)] = 0.0;
        distance_transform(&mut d2, [n, n, n]);
        assert_eq!(d2[0], 48.0); // (4² + 4² + 4²)
        assert_eq!(d2[4 + n * (4 + n)], 9.0); // 3 planes away
        let mut line = vec![1e12, 0.0, 1e12, 1e12, 1e12, 0.0];
        dt_1d(&mut line);
        assert_eq!(line, vec![1.0, 0.0, 1.0, 4.0, 1.0, 0.0]);
    }

    #[test]
    fn single_atom_ses_is_its_sphere() {
        let p = SurfaceParams::default();
        let mesh = surface(&[Vec3::new(1.0, 2.0, 3.0)], &[1.7], &[6.0], &p);
        let (vol, _) = mesh.volume_area();
        let expect = 4.0 / 3.0 * std::f64::consts::PI * 1.7f64.powi(3);
        // A 1.7 Å sphere is only 3.4 voxels across: polygons lose a few %.
        assert!((vol / expect - 1.0).abs() < 0.08, "{vol} vs {expect}");
        // Two touching atoms: the probe fills the crevice (SES bigger than
        // the two spheres' union).
        let two = surface(
            &[Vec3::ZERO, Vec3::new(3.2, 0.0, 0.0)],
            &[1.7, 1.7],
            &[6.0, 6.0],
            &p,
        );
        let (v2, _) = two.volume_area();
        assert!(v2 > 2.0 * expect * 0.95, "{v2}");
        let g = surface(
            &[Vec3::ZERO],
            &[1.7],
            &[6.0],
            &SurfaceParams {
                resolution: Some(4.0),
                ..Default::default()
            },
        );
        assert!(g.triangle_count() > 50);
    }
}
