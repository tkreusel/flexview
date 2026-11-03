//! Density from atoms as a sum of Gaussians (ChimeraX `molmap`), also the
//! basis of Gaussian molecular surfaces.

use glam::Vec3;
use rayon::prelude::*;

use crate::volume::Grid;

/// ChimeraX's default: standard deviation / resolution = 1/(π√2).
pub const SIGMA_FACTOR: f32 = 0.225_079_08;

/// Parameters of a molmap-style grid.
#[derive(Clone, Copy, Debug)]
pub struct GaussianParams {
    /// Resolution (Å); σ = resolution × `sigma_factor`.
    pub resolution: f32,
    /// Grid spacing (Å), default resolution / 3.
    pub spacing: f32,
    /// Margin around the atoms (Å), default 3 × resolution.
    pub pad: f32,
    pub sigma_factor: f32,
    /// Gaussians are cut off at this many σ.
    pub cutoff: f32,
}

impl GaussianParams {
    pub fn for_resolution(resolution: f32) -> GaussianParams {
        GaussianParams {
            resolution,
            spacing: resolution / 3.0,
            pad: 3.0 * resolution,
            sigma_factor: SIGMA_FACTOR,
            cutoff: 5.0,
        }
    }
}

/// Sum of normalized Gaussians, `weight × (2π)^-1.5 σ^-3 exp(-r²/2σ²)`, on a
/// grid bounding the points plus padding. Parallel over z layers (each
/// layer only sums the atoms within the cutoff of it).
pub fn gaussian_grid(points: &[Vec3], weights: &[f32], p: &GaussianParams) -> Grid {
    let spacing = p.spacing.max(1e-3);
    let (lo, hi) = points.iter().fold(
        (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
        |(lo, hi), &q| (lo.min(q), hi.max(q)),
    );
    if points.is_empty() {
        return Grid::new([1, 1, 1], vec![0.0], Vec3::ZERO, Vec3::splat(spacing));
    }
    let origin = lo - Vec3::splat(p.pad);
    let extent = hi + Vec3::splat(p.pad) - origin;
    let size = extent.to_array().map(|e| (e / spacing).ceil() as usize + 1);
    let [nx, ny, nz] = size;
    let sdev = (p.resolution * p.sigma_factor).max(1e-3);
    let reach = p.cutoff * sdev;
    let norm = (2.0 * std::f32::consts::PI).powf(-1.5) / (sdev * sdev * sdev);
    let inv2s2 = 1.0 / (2.0 * sdev * sdev);
    // Grid index range of each atom along an axis.
    let range = |c: f32, o: f32, n: usize| -> (usize, usize) {
        let a = ((c - reach - o) / spacing).ceil().max(0.0) as usize;
        let b = (((c + reach - o) / spacing).floor() as isize).min(n as isize - 1);
        (a, b.max(-1) as usize)
    };
    // Atoms touching each z layer.
    let mut layers: Vec<Vec<u32>> = vec![Vec::new(); nz];
    for (i, q) in points.iter().enumerate() {
        let (a, b) = range(q.z, origin.z, nz);
        for layer in layers.iter_mut().take(b + 1).skip(a) {
            layer.push(i as u32);
        }
    }
    let mut data = vec![0f32; nx * ny * nz];
    data.par_chunks_mut(nx * ny)
        .zip(layers.par_iter())
        .enumerate()
        .for_each(|(k, (plane, atoms))| {
            let z = origin.z + k as f32 * spacing;
            for &i in atoms {
                let q = points[i as usize];
                let w = weights[i as usize] * norm;
                let dz2 = (q.z - z) * (q.z - z);
                let (x0, x1) = range(q.x, origin.x, nx);
                let (y0, y1) = range(q.y, origin.y, ny);
                if x0 > x1 || y0 > y1 {
                    continue;
                }
                for j in y0..=y1 {
                    let dy = q.y - (origin.y + j as f32 * spacing);
                    let dyz2 = dy * dy + dz2;
                    let row = &mut plane[j * nx..(j + 1) * nx];
                    for (ii, v) in row.iter_mut().enumerate().take(x1 + 1).skip(x0) {
                        let dx = q.x - (origin.x + ii as f32 * spacing);
                        *v += w * (-(dx * dx + dyz2) * inv2s2).exp();
                    }
                }
            }
        });
    Grid::new(size, data, origin, Vec3::splat(spacing))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_atom_integrates_to_its_weight() {
        let p = GaussianParams::for_resolution(3.0);
        let g = gaussian_grid(&[Vec3::new(1.0, 2.0, 3.0)], &[6.0], &p);
        let voxel = p.spacing.powi(3);
        let total: f32 = g.data.iter().sum::<f32>() * voxel;
        assert!((total - 6.0).abs() < 0.05, "{total}");
        // Peak at the atom.
        let peak = g.interpolate(Vec3::new(1.0, 2.0, 3.0)).unwrap();
        assert!(peak > 0.9 * g.data.iter().cloned().fold(0.0, f32::max));
        // Padding: the grid reaches 3 × resolution past the atom.
        assert!((g.origin - Vec3::new(-8.0, -7.0, -6.0)).abs().max_element() < 1e-4);
    }
}
