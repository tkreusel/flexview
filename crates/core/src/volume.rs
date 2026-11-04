//! Density maps (cryo-EM, X-ray, computed): a regular grid of values and
//! how it is shown (ChimeraX `volume`).

use std::sync::Arc;

use glam::Vec3;

use crate::color::Rgba;
use crate::structure::Sphere;

/// Values on a regular, axis-aligned grid. `data[x + nx * (y + ny * z)]`
/// is the value at `origin + (x, y, z) * step` (Å).
#[derive(Clone, Debug)]
pub struct Grid {
    pub size: [usize; 3],
    pub data: Vec<f32>,
    pub origin: Vec3,
    pub step: Vec3,
    /// Value type in the file ("float32", "int8", …), for the log.
    pub value_type: &'static str,
}

impl Grid {
    pub fn new(size: [usize; 3], data: Vec<f32>, origin: Vec3, step: Vec3) -> Grid {
        assert_eq!(data.len(), size[0] * size[1] * size[2]);
        Grid {
            size,
            data,
            origin,
            step,
            value_type: "float32",
        }
    }

    pub fn index(&self, x: usize, y: usize, z: usize) -> usize {
        x + self.size[0] * (y + self.size[1] * z)
    }

    pub fn value(&self, x: usize, y: usize, z: usize) -> f32 {
        self.data[self.index(x, y, z)]
    }

    /// Position of grid point (x, y, z), fractional allowed.
    pub fn point(&self, ijk: Vec3) -> Vec3 {
        self.origin + ijk * self.step
    }

    /// Trilinear interpolation at `p` (Å); `None` outside the grid.
    pub fn interpolate(&self, p: Vec3) -> Option<f32> {
        let g = (p - self.origin) / self.step;
        let [nx, ny, nz] = self.size;
        if g.min_element() < 0.0
            || g.x > (nx - 1) as f32
            || g.y > (ny - 1) as f32
            || g.z > (nz - 1) as f32
        {
            return None;
        }
        let i = (g.x as usize).min(nx.saturating_sub(2));
        let j = (g.y as usize).min(ny.saturating_sub(2));
        let k = (g.z as usize).min(nz.saturating_sub(2));
        let f = g - Vec3::new(i as f32, j as f32, k as f32);
        let at = |a: usize, b: usize, c: usize| {
            self.value(
                (i + a).min(nx - 1),
                (j + b).min(ny - 1),
                (k + c).min(nz - 1),
            )
        };
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let x00 = lerp(at(0, 0, 0), at(1, 0, 0), f.x);
        let x10 = lerp(at(0, 1, 0), at(1, 1, 0), f.x);
        let x01 = lerp(at(0, 0, 1), at(1, 0, 1), f.x);
        let x11 = lerp(at(0, 1, 1), at(1, 1, 1), f.x);
        Some(lerp(lerp(x00, x10, f.y), lerp(x01, x11, f.y), f.z))
    }

    /// Bounding sphere of the voxels at or above `level` (what the contour
    /// shows), or of the whole box if there are none. One parallel pass.
    pub fn bounds_above(&self, level: f32) -> Sphere {
        use rayon::prelude::*;
        let [nx, ny, _] = self.size;
        let found = self
            .data
            .par_chunks(nx * ny)
            .enumerate()
            .filter_map(|(k, plane)| {
                let mut lo = [usize::MAX; 3];
                let mut hi = [0usize; 3];
                for (idx, &v) in plane.iter().enumerate() {
                    if v >= level {
                        let p = [idx % nx, idx / nx, k];
                        for a in 0..3 {
                            lo[a] = lo[a].min(p[a]);
                            hi[a] = hi[a].max(p[a]);
                        }
                    }
                }
                (lo[0] != usize::MAX).then_some((lo, hi))
            })
            .reduce_with(|(la, ha), (lb, hb)| {
                (
                    std::array::from_fn(|a| la[a].min(lb[a])),
                    std::array::from_fn(|a| ha[a].max(hb[a])),
                )
            });
        let Some((lo, hi)) = found else {
            return self.bounds();
        };
        let to = |p: [usize; 3]| self.point(Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32));
        let (a, b) = (to(lo), to(hi));
        Sphere {
            center: (a + b) * 0.5,
            radius: ((b - a).length() * 0.5).max(self.step.max_element()),
        }
    }

    /// Bounding sphere of the grid box.
    pub fn bounds(&self) -> Sphere {
        let far = self.origin
            + Vec3::new(
                (self.size[0] - 1) as f32,
                (self.size[1] - 1) as f32,
                (self.size[2] - 1) as f32,
            ) * self.step;
        Sphere {
            center: (self.origin + far) * 0.5,
            radius: (far - self.origin).length() * 0.5,
        }
    }
}

/// Value statistics and a histogram (for levels and the histogram panel).
#[derive(Clone, Debug)]
pub struct MapStats {
    pub min: f32,
    pub max: f32,
    pub mean: f32,
    /// Standard deviation from the mean.
    pub sd: f32,
    /// Root mean square (deviation from zero).
    pub rms: f32,
    /// Counts in `HISTOGRAM_BINS` equal bins from `min` to `max`.
    pub histogram: Vec<u64>,
    /// Sum of the values in each bin (for mass-based levels).
    pub bin_sums: Vec<f64>,
}

pub const HISTOGRAM_BINS: usize = 10_000;

impl MapStats {
    pub fn of(data: &[f32]) -> MapStats {
        use rayon::prelude::*;
        let (min, max, sum, sum2) = data
            .par_chunks(1 << 16)
            .map(|c| {
                c.iter().fold(
                    (f32::INFINITY, f32::NEG_INFINITY, 0f64, 0f64),
                    |(lo, hi, s, s2), &v| {
                        (
                            lo.min(v),
                            hi.max(v),
                            s + v as f64,
                            s2 + (v as f64) * (v as f64),
                        )
                    },
                )
            })
            .reduce(
                || (f32::INFINITY, f32::NEG_INFINITY, 0.0, 0.0),
                |a, b| (a.0.min(b.0), a.1.max(b.1), a.2 + b.2, a.3 + b.3),
            );
        let n = data.len().max(1) as f64;
        let mean = sum / n;
        let width = (max - min) as f64;
        let bins = HISTOGRAM_BINS;
        let (histogram, bin_sums) = data
            .par_chunks(1 << 16)
            .map(|c| {
                let mut h = vec![0u64; bins];
                let mut sums = vec![0f64; bins];
                for &v in c {
                    let b = if width > 0.0 {
                        ((((v - min) as f64 / width) * bins as f64) as usize).min(bins - 1)
                    } else {
                        0
                    };
                    h[b] += 1;
                    sums[b] += v as f64;
                }
                (h, sums)
            })
            .reduce(
                || (vec![0u64; bins], vec![0f64; bins]),
                |(mut a, mut sa), (b, sb)| {
                    a.iter_mut().zip(b).for_each(|(x, y)| *x += y);
                    sa.iter_mut().zip(sb).for_each(|(x, y)| *x += y);
                    (a, sa)
                },
            );
        MapStats {
            min,
            max,
            mean: mean as f32,
            sd: (sum2 / n - mean * mean).max(0.0).sqrt() as f32,
            rms: (sum2 / n).sqrt() as f32,
            histogram,
            bin_sums,
        }
    }

    /// Level enclosing `1 - fraction` of the total (positive) mass: the
    /// value where the cumulative mass of lower values reaches `fraction`
    /// (ChimeraX molmap uses 0.05: the surface holds 95% of the mass).
    pub fn mass_rank_value(&self, fraction: f64) -> f32 {
        let bins = self.histogram.len();
        let width = (self.max - self.min) as f64 / bins as f64;
        let mass = |b: usize| self.bin_sums[b].max(0.0);
        let total: f64 = (0..bins).map(mass).sum();
        let mut acc = 0.0;
        for b in 0..bins {
            acc += mass(b);
            if acc >= fraction * total {
                return (self.min as f64 + (b as f64 + 1.0) * width) as f32;
            }
        }
        self.max
    }

    /// Value below which `fraction` of the voxels lie (right edge of the
    /// histogram bin where the rank is crossed, as ChimeraX).
    pub fn rank_value(&self, fraction: f64) -> f32 {
        let total: u64 = self.histogram.iter().sum();
        let target = fraction * total as f64;
        let mut acc = 0u64;
        let bins = self.histogram.len();
        let width = (self.max - self.min) / bins as f32;
        for (b, &c) in self.histogram.iter().enumerate() {
            acc += c;
            if acc as f64 >= target {
                return self.min + (b as f32 + 1.0) * width;
            }
        }
        self.max
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeStyle {
    Surface,
    Mesh,
}

/// How a map is shown (`volume` command).
#[derive(Clone, Debug, PartialEq)]
pub struct VolumeDisplay {
    pub level: f32,
    /// Alpha < 255 is transparency.
    pub color: Rgba,
    pub style: VolumeStyle,
    /// Use every `step`-th grid point along each axis (1, 2, 4, …).
    pub step: usize,
    pub surface_shown: bool,
}

/// A map model's data and display.
#[derive(Clone, Debug)]
pub struct Volume {
    pub grid: Arc<Grid>,
    pub stats: Arc<MapStats>,
    pub display: VolumeDisplay,
}

/// ChimeraX's initial map colors (cycled per opened map).
pub const MAP_COLORS: [Rgba; 9] = [
    [178, 178, 178, 255],
    [255, 255, 178, 255],
    [178, 255, 255, 255],
    [178, 178, 255, 255],
    [255, 178, 255, 255],
    [255, 178, 178, 255],
    [178, 255, 178, 255],
    [230, 191, 153, 255],
    [153, 191, 230, 255],
];

/// Shown voxels are limited to this (ChimeraX `voxel_limit` 16 Mvoxels).
pub const VOXEL_LIMIT: usize = 16 << 20;

/// Smallest power-of-two step that shows at most `VOXEL_LIMIT` voxels.
pub fn auto_step(size: [usize; 3]) -> usize {
    let mut step = 1;
    let count = |s: usize| size.iter().map(|&n| n.div_ceil(s)).product::<usize>();
    while count(step) > VOXEL_LIMIT && step < 64 {
        step *= 2;
    }
    step
}

impl Volume {
    /// New map display as ChimeraX opens it: level enclosing 1% of the
    /// voxels, step for the voxel limit, surface style.
    pub fn new(grid: Grid, color: Rgba) -> Volume {
        let stats = MapStats::of(&grid.data);
        let level = stats.rank_value(0.99);
        let step = auto_step(grid.size);
        Volume {
            grid: Arc::new(grid),
            stats: Arc::new(stats),
            display: VolumeDisplay {
                level,
                color,
                style: VolumeStyle::Surface,
                step,
                surface_shown: true,
            },
        }
    }

    /// `grid size 64,64,64, pixel 1.5, shown at level 0.0123, step 1,
    /// values float32` (ChimeraX wording).
    pub fn info(&self) -> String {
        let g = &self.grid;
        let s = g.step;
        let pixel = if s.x == s.y && s.y == s.z {
            fmt_g3(s.x)
        } else {
            format!("{},{},{}", fmt_g3(s.x), fmt_g3(s.y), fmt_g3(s.z))
        };
        format!(
            "grid size {},{},{}, pixel {pixel}, shown at level {}, step {}, values {}",
            g.size[0],
            g.size[1],
            g.size[2],
            fmt_g3(self.display.level),
            self.display.step,
            g.value_type
        )
    }
}

/// `%.3g`: three significant digits, no trailing zeros.
pub fn fmt_g3(v: f32) -> String {
    if v == 0.0 || !v.is_finite() {
        return format!("{v}");
    }
    let mag = v.abs().log10().floor() as i32;
    if !(-5..6).contains(&mag) {
        let s = format!("{v:.2e}");
        // 1.50e-6 → 1.5e-06 style is not needed; keep Rust's form.
        return s;
    }
    let decimals = (2 - mag).max(0) as usize;
    let s = format!("{v:.decimals$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp() -> Grid {
        // value = x, on a 10×4×3 grid with 2 Å spacing.
        let size = [10, 4, 3];
        let data = (0..120).map(|i| (i % 10) as f32).collect();
        Grid::new(size, data, Vec3::new(1.0, 0.0, 0.0), Vec3::splat(2.0))
    }

    #[test]
    fn interpolation_and_bounds() {
        let g = ramp();
        assert_eq!(g.interpolate(Vec3::new(1.0, 0.0, 0.0)), Some(0.0));
        assert_eq!(g.interpolate(Vec3::new(4.0, 1.0, 1.0)), Some(1.5));
        assert_eq!(g.interpolate(Vec3::new(19.0, 6.0, 4.0)), Some(9.0));
        assert_eq!(g.interpolate(Vec3::new(0.0, 0.0, 0.0)), None);
        let b = g.bounds();
        assert_eq!(b.center, Vec3::new(10.0, 3.0, 2.0));
        // Values ≥ 8 are at x = 8, 9 only: x from 17 to 19 Å.
        let above = g.bounds_above(8.0);
        assert_eq!(above.center, Vec3::new(18.0, 3.0, 2.0));
        assert_eq!(g.bounds_above(100.0).center, b.center);
    }

    #[test]
    fn stats_and_initial_level() {
        let g = ramp();
        let s = MapStats::of(&g.data);
        assert_eq!((s.min, s.max), (0.0, 9.0));
        assert!((s.mean - 4.5).abs() < 1e-5);
        assert!((s.sd - 8.25f32.sqrt()).abs() < 1e-4);
        // 99% of the values are below the top bin.
        assert!((s.rank_value(0.99) - 9.0).abs() < 1e-3);
        assert!((s.rank_value(0.5) - 4.0).abs() < 0.01);
        let v = Volume::new(g, MAP_COLORS[0]);
        assert_eq!(v.display.step, 1);
        assert!(
            v.info()
                .starts_with("grid size 10,4,3, pixel 2, shown at level 9, step 1")
        );
    }

    #[test]
    fn step_limits_voxels() {
        assert_eq!(auto_step([256, 256, 256]), 1);
        assert_eq!(auto_step([400, 400, 400]), 2);
        assert_eq!(auto_step([1024, 1024, 1024]), 4);
    }

    #[test]
    fn three_significant_digits() {
        assert_eq!(fmt_g3(0.012345), "0.0123");
        assert_eq!(fmt_g3(1.06), "1.06");
        assert_eq!(fmt_g3(2.0), "2");
        assert_eq!(fmt_g3(123.4), "123");
        assert_eq!(fmt_g3(-0.5), "-0.5");
    }
}
