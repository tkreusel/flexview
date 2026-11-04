//! Solvent accessible surface area (Shrake–Rupley) and buried areas
//! between groups of atoms (ChimeraX `measure sasa`, `interfaces`).
//!
//! Each atom's sphere (van der Waals radius + probe) gets 256 test points
//! on a golden spiral; a point counts if no neighbor sphere covers it.
//! Atoms run in parallel; neighbors come from a spatial hash.

use std::collections::HashMap;

use glam::Vec3;
use rayon::prelude::*;

const POINTS: usize = 256;

fn unit_sphere() -> Vec<Vec3> {
    let golden = std::f32::consts::PI * (3.0 - 5f32.sqrt());
    (0..POINTS)
        .map(|i| {
            let y = 1.0 - 2.0 * (i as f32 + 0.5) / POINTS as f32;
            let r = (1.0 - y * y).sqrt();
            let t = golden * i as f32;
            Vec3::new(r * t.cos(), y, r * t.sin())
        })
        .collect()
}

/// Accessible area (Å²) of each sphere (`radii` already include the
/// probe).
pub fn sphere_areas(centers: &[Vec3], radii: &[f32]) -> Vec<f32> {
    if centers.is_empty() {
        return Vec::new();
    }
    let rmax = radii.iter().cloned().fold(0.0, f32::max);
    let cell = (2.0 * rmax).max(1.0);
    let key = |p: Vec3| (p / cell).floor().as_ivec3().to_array();
    let mut grid: HashMap<[i32; 3], Vec<u32>> = HashMap::new();
    for (i, &c) in centers.iter().enumerate() {
        grid.entry(key(c)).or_default().push(i as u32);
    }
    let sphere = unit_sphere();
    (0..centers.len())
        .into_par_iter()
        .map(|i| {
            let (c, r) = (centers[i], radii[i]);
            let [x, y, z] = key(c);
            let mut near: Vec<(Vec3, f32)> = Vec::new();
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        for &j in grid.get(&[x + dx, y + dy, z + dz]).into_iter().flatten() {
                            let j = j as usize;
                            let rj = radii[j];
                            if j != i && c.distance_squared(centers[j]) < (r + rj) * (r + rj) {
                                near.push((centers[j], rj * rj));
                            }
                        }
                    }
                }
            }
            // Last blocker first: neighboring points are often covered by
            // the same sphere.
            let mut last = 0usize;
            let free = sphere
                .iter()
                .filter(|&&u| {
                    let p = c + u * r;
                    if let Some(&(q, r2)) = near.get(last) {
                        if p.distance_squared(q) < r2 {
                            return false;
                        }
                    }
                    match near.iter().position(|&(q, r2)| p.distance_squared(q) < r2) {
                        Some(k) => {
                            last = k;
                            false
                        }
                        None => true,
                    }
                })
                .count();
            4.0 * std::f32::consts::PI * r * r * free as f32 / POINTS as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_and_touching_spheres() {
        let a = sphere_areas(&[Vec3::ZERO], &[2.0]);
        let full = 4.0 * std::f32::consts::PI * 4.0;
        assert!((a[0] - full).abs() < 1e-3);
        // Two spheres of radius 2 at distance 2: each loses a cap of height 1
        // (area 2πrh = 4π), so each keeps 12π of 16π.
        let b = sphere_areas(&[Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0)], &[2.0, 2.0]);
        for v in b {
            assert!(
                (v / (12.0 * std::f32::consts::PI) - 1.0).abs() < 0.02,
                "{v}"
            );
        }
        // Buried entirely.
        let c = sphere_areas(&[Vec3::ZERO, Vec3::ZERO], &[1.0, 3.0]);
        assert_eq!(c[0], 0.0);
    }
}
