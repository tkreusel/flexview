//! Uniform grid for neighbor queries (bonds, DSSP). Points are sorted by
//! cell (counting sort), so a query touches 27 contiguous index ranges and
//! building is O(n) without hashing.

use glam::Vec3;

pub(crate) struct Grid {
    origin: Vec3,
    cell: f32,
    dims: [usize; 3],
    /// Points sorted by cell; `start[c]..start[c + 1]` are in cell `c`.
    start: Vec<u32>,
    items: Vec<u32>,
}

impl Grid {
    /// Cells of at least `min_cell`; enlarged when the bounding box is so
    /// sparse that there would be more than 8 cells per point.
    pub fn new(points: &[Vec3], min_cell: f32) -> Grid {
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        for p in points {
            lo = lo.min(*p);
            hi = hi.max(*p);
        }
        if points.is_empty() {
            lo = Vec3::ZERO;
            hi = Vec3::ZERO;
        }
        let mut cell = min_cell.max(1e-3);
        let dims = loop {
            let d = ((hi - lo) / cell).floor() + Vec3::ONE;
            let dims = [d.x as usize, d.y as usize, d.z as usize];
            if dims[0].saturating_mul(dims[1]).saturating_mul(dims[2]) <= 8 * points.len().max(1) {
                break dims;
            }
            cell *= 1.5;
        };
        let ncells = dims[0] * dims[1] * dims[2];
        let cells: Vec<usize> = points
            .iter()
            .map(|p| {
                let c = ((*p - lo) / cell).floor();
                let c = [
                    (c.x as usize).min(dims[0] - 1),
                    (c.y as usize).min(dims[1] - 1),
                    (c.z as usize).min(dims[2] - 1),
                ];
                (c[2] * dims[1] + c[1]) * dims[0] + c[0]
            })
            .collect();
        let mut start = vec![0u32; ncells + 1];
        for &c in &cells {
            start[c + 1] += 1;
        }
        for c in 0..ncells {
            start[c + 1] += start[c];
        }
        let mut fill = start.clone();
        let mut items = vec![0u32; points.len()];
        for (i, &c) in cells.iter().enumerate() {
            items[fill[c] as usize] = i as u32;
            fill[c] += 1;
        }
        Grid {
            origin: lo,
            cell,
            dims,
            start,
            items,
        }
    }

    /// Whether `f(j)` holds for any point in the 27 cells around `p`
    /// (stops at the first hit).
    pub fn any_near(&self, p: Vec3, mut f: impl FnMut(usize) -> bool) -> bool {
        let c = ((p - self.origin) / self.cell).floor();
        let c = [c.x as isize, c.y as isize, c.z as isize];
        for dz in -1..=1 {
            let z = c[2] + dz;
            if z < 0 || z >= self.dims[2] as isize {
                continue;
            }
            for dy in -1..=1 {
                let y = c[1] + dy;
                if y < 0 || y >= self.dims[1] as isize {
                    continue;
                }
                let row = (z as usize * self.dims[1] + y as usize) * self.dims[0];
                let x0 = (c[0] - 1).max(0) as usize;
                let x1 = ((c[0] + 1).min(self.dims[0] as isize - 1)).max(-1);
                if x1 < x0 as isize {
                    continue;
                }
                let from = self.start[row + x0] as usize;
                let to = self.start[row + x1 as usize + 1] as usize;
                // Cells x0..=x1 of this row are contiguous in `items`.
                if self.items[from..to].iter().any(|&j| f(j as usize)) {
                    return true;
                }
            }
        }
        false
    }

    /// Calls `f(j)` for every point in the 27 cells around `p` (a superset
    /// of the points within `min_cell` of `p`).
    pub fn for_near(&self, p: Vec3, mut f: impl FnMut(usize)) {
        self.any_near(p, |j| {
            f(j);
            false
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_all_neighbors() {
        let pts: Vec<Vec3> = (0..500)
            .map(|i| {
                let f = i as f32;
                Vec3::new((f * 7.3) % 40.0, (f * 3.1) % 25.0, (f * 1.7) % 30.0)
            })
            .collect();
        let g = Grid::new(&pts, 4.0);
        for (i, p) in pts.iter().enumerate() {
            let mut found = Vec::new();
            g.for_near(*p, |j| {
                if pts[j].distance(*p) < 4.0 {
                    found.push(j);
                }
            });
            found.sort_unstable();
            let brute: Vec<usize> = (0..pts.len())
                .filter(|&j| pts[j].distance(*p) < 4.0)
                .collect();
            assert_eq!(found, brute, "point {i}");
        }
    }
}
