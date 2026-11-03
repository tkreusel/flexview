//! Contour surfaces of a grid (maps at a level, Gaussian molecular
//! surfaces) by naive surface nets: one vertex per cell the surface passes
//! through (the mean of its edge crossings), one quad per grid edge that
//! crosses the level. Watertight, about half the triangles of marching
//! cubes, and its quads are the square mesh ChimeraX draws in mesh style.
//! Normals are the interpolated density gradient, pointing to lower values.
//! Both passes run in parallel over z layers.

use glam::Vec3;
use rayon::prelude::*;

use crate::volume::Grid;

#[derive(Clone, Debug, Default)]
pub struct SurfaceMesh {
    /// Å, in the grid's coordinate frame.
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub triangles: Vec<u32>,
    /// Quad edges as line pairs (mesh style).
    pub lines: Vec<u32>,
}

impl SurfaceMesh {
    pub fn triangle_count(&self) -> usize {
        self.triangles.len() / 3
    }

    /// Enclosed volume (Å³) and area (Å²) of the triangles.
    pub fn volume_area(&self) -> (f64, f64) {
        let p = |i: u32| Vec3::from(self.positions[i as usize]).as_dvec3();
        let mut volume = 0.0;
        let mut area = 0.0;
        for t in self.triangles.chunks_exact(3) {
            let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
            volume += a.dot(b.cross(c)) / 6.0;
            area += (b - a).cross(c - a).length() / 2.0;
        }
        (volume.abs(), area)
    }
}

/// Corner offsets of a cell, bit 0 = x, bit 1 = y, bit 2 = z.
const CORNERS: [[usize; 3]; 8] = [
    [0, 0, 0],
    [1, 0, 0],
    [0, 1, 0],
    [1, 1, 0],
    [0, 0, 1],
    [1, 0, 1],
    [0, 1, 1],
    [1, 1, 1],
];

/// The 12 cell edges as corner pairs.
const EDGES: [(usize, usize); 12] = [
    (0, 1),
    (2, 3),
    (4, 5),
    (6, 7),
    (0, 2),
    (1, 3),
    (4, 6),
    (5, 7),
    (0, 4),
    (1, 5),
    (2, 6),
    (3, 7),
];

/// The grid sampled at every `step`-th point.
struct Sampled<'a> {
    grid: &'a Grid,
    step: usize,
    /// Sampled points per axis.
    m: [usize; 3],
}

impl Sampled<'_> {
    fn value(&self, i: usize, j: usize, k: usize) -> f32 {
        let s = self.step;
        self.grid.value(i * s, j * s, k * s)
    }

    /// Central-difference gradient at a sampled point, per sampled index.
    fn gradient(&self, i: usize, j: usize, k: usize) -> Vec3 {
        let d = |lo: f32, hi: f32, span: usize| (hi - lo) / span as f32;
        let axis =
            |c: usize, n: usize| -> (usize, usize) { (c.saturating_sub(1), (c + 1).min(n - 1)) };
        let (x0, x1) = axis(i, self.m[0]);
        let (y0, y1) = axis(j, self.m[1]);
        let (z0, z1) = axis(k, self.m[2]);
        Vec3::new(
            d(self.value(x0, j, k), self.value(x1, j, k), (x1 - x0).max(1)),
            d(self.value(i, y0, k), self.value(i, y1, k), (y1 - y0).max(1)),
            d(self.value(i, j, z0), self.value(i, j, z1), (z1 - z0).max(1)),
        )
    }
}

/// Surface at `level` of `grid`, using every `step`-th grid point.
pub fn isosurface(grid: &Grid, level: f32, step: usize) -> SurfaceMesh {
    let step = step.max(1);
    let m = grid
        .size
        .map(|n| if n == 0 { 0 } else { (n - 1) / step + 1 });
    if m.iter().any(|&n| n < 2) {
        return SurfaceMesh::default();
    }
    let g = Sampled { grid, step, m };
    let cells = [m[0] - 1, m[1] - 1, m[2] - 1];
    let scale = grid.step * step as f32;

    // Pass 1: a vertex in every cell the surface crosses, per z layer.
    // `map` holds local vertex index + 1 (0: no vertex).
    struct Layer {
        map: Vec<u32>,
        positions: Vec<[f32; 3]>,
        normals: Vec<[f32; 3]>,
    }
    let layers: Vec<Layer> = (0..cells[2])
        .into_par_iter()
        .map(|k| {
            let mut layer = Layer {
                map: vec![0; cells[0] * cells[1]],
                positions: Vec::new(),
                normals: Vec::new(),
            };
            for j in 0..cells[1] {
                for i in 0..cells[0] {
                    let v: [f32; 8] = CORNERS.map(|[a, b, c]| g.value(i + a, j + b, k + c));
                    let inside = v.iter().filter(|&&x| x >= level).count();
                    if inside == 0 || inside == 8 {
                        continue;
                    }
                    let mut sum = Vec3::ZERO;
                    let mut n = 0;
                    for &(a, b) in &EDGES {
                        if (v[a] >= level) != (v[b] >= level) {
                            let t = (level - v[a]) / (v[b] - v[a]);
                            let pa = Vec3::from(CORNERS[a].map(|c| c as f32));
                            let pb = Vec3::from(CORNERS[b].map(|c| c as f32));
                            sum += pa + (pb - pa) * t;
                            n += 1;
                        }
                    }
                    let f = sum / n as f32; // within the cell, 0..1
                    // Gradient: trilinear blend of the corner gradients.
                    let mut grad = Vec3::ZERO;
                    for [a, b, cz] in CORNERS.iter() {
                        let w = (if *a == 1 { f.x } else { 1.0 - f.x })
                            * (if *b == 1 { f.y } else { 1.0 - f.y })
                            * (if *cz == 1 { f.z } else { 1.0 - f.z });
                        grad += w * g.gradient(i + a, j + b, k + cz);
                    }
                    let grad = grad / scale; // per Å
                    let normal = (-grad).normalize_or(Vec3::Z);
                    let p = grid.origin + (Vec3::new(i as f32, j as f32, k as f32) + f) * scale;
                    layer.positions.push(p.to_array());
                    layer.normals.push(normal.to_array());
                    layer.map[i + cells[0] * j] = layer.positions.len() as u32;
                }
            }
            layer
        })
        .collect();
    let mut offsets = Vec::with_capacity(layers.len());
    let mut total = 0u32;
    for l in &layers {
        offsets.push(total);
        total += l.positions.len() as u32;
    }
    let vertex = |i: usize, j: usize, k: usize| -> Option<u32> {
        let local = layers[k].map[i + cells[0] * j];
        (local != 0).then(|| offsets[k] + local - 1)
    };

    // Pass 2: a quad around every crossing grid edge with four cells.
    let pieces: Vec<(Vec<u32>, Vec<u32>)> = (0..m[2])
        .into_par_iter()
        .map(|k| {
            let mut tris = Vec::new();
            let mut lines = Vec::new();
            for j in 0..m[1] {
                for i in 0..m[0] {
                    let here = g.value(i, j, k) >= level;
                    let p = [i, j, k];
                    for axis in 0..3 {
                        let mut q = p;
                        q[axis] += 1;
                        if q[axis] >= m[axis] {
                            continue;
                        }
                        if (g.value(q[0], q[1], q[2]) >= level) == here {
                            continue;
                        }
                        // Cells around the edge: offsets (-1,-1), (0,-1),
                        // (0,0), (-1,0) in the two other axes (cyclic order).
                        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                        if p[u] == 0 || p[v] == 0 || p[u] > cells[u] || p[v] > cells[v] {
                            continue;
                        }
                        let cell = |du: usize, dv: usize| -> Option<u32> {
                            let mut c = p;
                            c[u] = p[u] - 1 + du;
                            c[v] = p[v] - 1 + dv;
                            if c[u] >= cells[u] || c[v] >= cells[v] || c[axis] >= cells[axis] {
                                return None;
                            }
                            vertex(c[0], c[1], c[2])
                        };
                        let (Some(a), Some(b), Some(c), Some(d)) =
                            (cell(0, 0), cell(1, 0), cell(1, 1), cell(0, 1))
                        else {
                            continue;
                        };
                        if here {
                            tris.extend([a, b, c, a, c, d]);
                        } else {
                            tris.extend([a, c, b, a, d, c]);
                        }
                        lines.extend([a, b, b, c, c, d, d, a]);
                    }
                }
            }
            (tris, lines)
        })
        .collect();

    let mut mesh = SurfaceMesh {
        positions: Vec::with_capacity(total as usize),
        normals: Vec::with_capacity(total as usize),
        triangles: Vec::with_capacity(pieces.iter().map(|p| p.0.len()).sum()),
        lines: Vec::with_capacity(pieces.iter().map(|p| p.1.len()).sum()),
    };
    for l in layers {
        mesh.positions.extend(l.positions);
        mesh.normals.extend(l.normals);
    }
    for (t, l) in pieces {
        mesh.triangles.extend(t);
        mesh.lines.extend(l);
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Distance-from-center field: the surface at level -r is a sphere of
    /// radius r (values are -distance, so inside is higher).
    fn sphere_grid(n: usize, spacing: f32) -> Grid {
        let c = (n - 1) as f32 / 2.0;
        let data = (0..n * n * n)
            .map(|idx| {
                let (x, y, z) = (idx % n, (idx / n) % n, idx / (n * n));
                -(Vec3::new(x as f32, y as f32, z as f32) - Vec3::splat(c)).length() * spacing
            })
            .collect();
        Grid::new([n; 3], data, Vec3::ZERO, Vec3::splat(spacing))
    }

    #[test]
    fn sphere_volume_area_and_normals() {
        let g = sphere_grid(41, 0.5);
        let r = 7.0;
        let mesh = isosurface(&g, -r, 1);
        let (vol, area) = mesh.volume_area();
        let pi = std::f64::consts::PI;
        let r = r as f64;
        assert!(
            (vol / (4.0 / 3.0 * pi * r.powi(3)) - 1.0).abs() < 0.03,
            "volume {vol}"
        );
        assert!(
            (area / (4.0 * pi * r * r) - 1.0).abs() < 0.08,
            "area {area}"
        );
        // Vertices lie on the sphere; normals point outward.
        let center = Vec3::splat(10.0);
        for (p, n) in mesh.positions.iter().zip(&mesh.normals) {
            let d = Vec3::from(*p) - center;
            assert!((d.length() - 7.0).abs() < 0.3);
            assert!(d.normalize().dot(Vec3::from(*n)) > 0.95);
        }
        // Watertight: every edge is shared by exactly two triangles.
        let mut edges = std::collections::HashMap::new();
        for t in mesh.triangles.chunks_exact(3) {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                *edges.entry((a.min(b), a.max(b))).or_insert(0) += 1;
            }
        }
        assert!(edges.values().all(|&c| c == 2));
        assert_eq!(mesh.lines.len(), mesh.triangles.len() / 6 * 8);
    }

    #[test]
    fn step_and_empty_cases() {
        let g = sphere_grid(41, 0.5);
        let coarse = isosurface(&g, -7.0, 2);
        let fine = isosurface(&g, -7.0, 1);
        assert!(coarse.triangle_count() * 3 < fine.triangle_count());
        let (vol, _) = coarse.volume_area();
        assert!((vol / 1436.75 - 1.0).abs() < 0.08, "{vol}");
        assert_eq!(isosurface(&g, 1.0, 1).triangle_count(), 0); // above all values
        assert_eq!(isosurface(&g, -100.0, 1).triangle_count(), 0); // below all
    }
}
