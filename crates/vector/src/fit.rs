//! Smoothing a lattice chain into Bézier curves.
//!
//! 1. Corner cutting: the staircase of pixel edges is replaced by the
//!    midpoints of its edges (end points stay, so chains still meet exactly
//!    at their nodes).
//! 2. A few rounds of Laplacian smoothing remove the remaining stair steps.
//! 3. Douglas–Peucker keeps the points needed to stay within `tolerance`.
//! 4. Cubic Béziers through the kept points, with tangents from the
//!    neighboring points (Catmull–Rom directions, handle length a third of
//!    the segment so curves do not overshoot). Turns sharper than
//!    `corner_angle` stay corners.

use crate::P;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Line(P, P),
    Cubic(P, P, P, P),
}

impl Seg {
    pub fn start(&self) -> P {
        match *self {
            Seg::Line(a, _) | Seg::Cubic(a, _, _, _) => a,
        }
    }

    pub fn end(&self) -> P {
        match *self {
            Seg::Line(_, b) | Seg::Cubic(_, _, _, b) => b,
        }
    }

    pub fn reversed(&self) -> Seg {
        match *self {
            Seg::Line(a, b) => Seg::Line(b, a),
            Seg::Cubic(a, b, c, d) => Seg::Cubic(d, c, b, a),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FitOptions {
    /// Maximum distance of the simplified polyline from the smoothed one,
    /// in trace pixels.
    pub tolerance: f32,
    /// Laplacian smoothing rounds.
    pub smoothing: u32,
    /// Turns sharper than this (degrees) are kept as corners.
    pub corner_angle: f32,
}

impl Default for FitOptions {
    fn default() -> Self {
        FitOptions {
            tolerance: 0.6,
            smoothing: 2,
            corner_angle: 60.0,
        }
    }
}

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}

fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}

fn scale(a: P, s: f32) -> P {
    [a[0] * s, a[1] * s]
}

fn len(a: P) -> f32 {
    a[0].hypot(a[1])
}

fn norm(a: P) -> P {
    let l = len(a);
    if l > 1e-12 {
        scale(a, 1.0 / l)
    } else {
        [0.0, 0.0]
    }
}

fn dot(a: P, b: P) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

/// Fit one chain. For `closed` chains the last point repeats the first.
pub fn fit(points: &[[i32; 2]], closed: bool, o: &FitOptions) -> Vec<Seg> {
    let pf = |p: [i32; 2]| [p[0] as f32, p[1] as f32];
    let mid = |a: [i32; 2], b: [i32; 2]| [(a[0] + b[0]) as f32 * 0.5, (a[1] + b[1]) as f32 * 0.5];
    if closed {
        let n = points.len() - 1;
        if n < 3 {
            return Vec::new();
        }
        let mut pts: Vec<P> = (0..n).map(|i| mid(points[i], points[i + 1])).collect();
        smooth(&mut pts, true, o.smoothing);
        let kept = simplify_closed(&pts, o.tolerance);
        beziers(&kept, true, o.corner_angle)
    } else {
        let n = points.len();
        let mut pts: Vec<P> = Vec::with_capacity(n + 1);
        pts.push(pf(points[0]));
        pts.extend(points.windows(2).map(|w| mid(w[0], w[1])));
        pts.push(pf(points[n - 1]));
        smooth(&mut pts, false, o.smoothing);
        let kept = simplify_open(&pts, o.tolerance);
        beziers(&kept, false, o.corner_angle)
    }
}

/// Laplacian smoothing (weights 1/4, 1/2, 1/4); open chains keep their
/// end points.
fn smooth(pts: &mut [P], closed: bool, rounds: u32) {
    let n = pts.len();
    if n < 3 {
        return;
    }
    let mut tmp = pts.to_vec();
    for _ in 0..rounds {
        for i in 0..n {
            if !closed && (i == 0 || i == n - 1) {
                tmp[i] = pts[i];
                continue;
            }
            let a = pts[(i + n - 1) % n];
            let b = pts[(i + 1) % n];
            let p = pts[i];
            tmp[i] = [
                0.25 * a[0] + 0.5 * p[0] + 0.25 * b[0],
                0.25 * a[1] + 0.5 * p[1] + 0.25 * b[1],
            ];
        }
        pts.copy_from_slice(&tmp);
    }
}

fn seg_dist(p: P, a: P, b: P) -> f32 {
    let ab = sub(b, a);
    let l2 = dot(ab, ab);
    let t = if l2 > 0.0 {
        (dot(sub(p, a), ab) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    len(sub(p, add(a, scale(ab, t))))
}

/// Douglas–Peucker on `pts[first..=last]`, marking kept indices.
fn dp(pts: &[P], first: usize, last: usize, tol: f32, keep: &mut [bool]) {
    let mut stack = vec![(first, last)];
    while let Some((i, j)) = stack.pop() {
        if j <= i + 1 {
            continue;
        }
        let (mut best, mut far) = (0.0, i);
        for k in i + 1..j {
            let d = seg_dist(pts[k], pts[i], pts[j]);
            if d > best {
                best = d;
                far = k;
            }
        }
        if best > tol {
            keep[far] = true;
            stack.push((i, far));
            stack.push((far, j));
        }
    }
}

fn simplify_open(pts: &[P], tol: f32) -> Vec<P> {
    let n = pts.len();
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    dp(pts, 0, n - 1, tol, &mut keep);
    pts.iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|(p, _)| *p)
        .collect()
}

/// Closed polyline: split at point 0 and the point farthest from it.
fn simplify_closed(pts: &[P], tol: f32) -> Vec<P> {
    let n = pts.len();
    let far = (1..n)
        .max_by(|&a, &b| len(sub(pts[a], pts[0])).total_cmp(&len(sub(pts[b], pts[0]))))
        .unwrap_or(n / 2);
    let mut ring: Vec<P> = pts.to_vec();
    ring.push(pts[0]);
    let mut keep = vec![false; n + 1];
    keep[0] = true;
    keep[far] = true;
    keep[n] = true;
    dp(&ring, 0, far, tol, &mut keep);
    dp(&ring, far, n, tol, &mut keep);
    let mut out: Vec<P> = ring
        .iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|(p, _)| *p)
        .collect();
    out.pop(); // the repeated first point
    // A closed curve needs at least three points to enclose anything.
    if out.len() < 3 && n >= 3 {
        return vec![pts[0], pts[n / 3], pts[2 * n / 3]];
    }
    out
}

/// Béziers through `q` (cyclic if `closed`).
fn beziers(q: &[P], closed: bool, corner_angle: f32) -> Vec<Seg> {
    let n = q.len();
    if n < 2 {
        return Vec::new();
    }
    let cos_corner = corner_angle.to_radians().cos();
    // Incoming and outgoing unit tangents per point.
    let mut tin = vec![[0.0f32; 2]; n];
    let mut tout = vec![[0.0f32; 2]; n];
    for i in 0..n {
        let prev = if closed || i > 0 {
            Some(norm(sub(q[i], q[(i + n - 1) % n])))
        } else {
            None
        };
        let next = if closed || i + 1 < n {
            Some(norm(sub(q[(i + 1) % n], q[i])))
        } else {
            None
        };
        match (prev, next) {
            (Some(a), Some(b)) if dot(a, b) >= cos_corner => {
                let t = norm(add(a, b));
                tin[i] = t;
                tout[i] = t;
            }
            (a, b) => {
                tin[i] = a.unwrap_or_default();
                tout[i] = b.unwrap_or_default();
            }
        }
    }
    let segs = if closed { n } else { n - 1 };
    let mut out = Vec::with_capacity(segs);
    for i in 0..segs {
        let j = (i + 1) % n;
        let (a, b) = (q[i], q[j]);
        let d = sub(b, a);
        let l = len(d);
        let dir = norm(d);
        // Straight enough: tangents within ~1° of the chord.
        if dot(tout[i], dir) > 0.9998 && dot(tin[j], dir) > 0.9998 {
            out.push(Seg::Line(a, b));
        } else {
            out.push(Seg::Cubic(
                a,
                add(a, scale(tout[i], l / 3.0)),
                sub(b, scale(tin[j], l / 3.0)),
                b,
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_chain_keeps_end_points() {
        let pts = [[0, 0], [1, 0], [1, 1], [2, 1], [2, 2], [3, 2]];
        let segs = fit(&pts, false, &FitOptions::default());
        assert_eq!(segs.first().unwrap().start(), [0.0, 0.0]);
        assert_eq!(segs.last().unwrap().end(), [3.0, 2.0]);
        for w in segs.windows(2) {
            assert_eq!(w[0].end(), w[1].start());
        }
    }

    #[test]
    fn straight_edge_is_one_line() {
        let pts: Vec<[i32; 2]> = (0..=10).map(|x| [x, 0]).collect();
        let segs = fit(&pts, false, &FitOptions::default());
        assert_eq!(segs, vec![Seg::Line([0.0, 0.0], [10.0, 0.0])]);
    }

    #[test]
    fn staircase_circle_becomes_few_curves() {
        // Lattice boundary of a radius-20 disk, walked around.
        let r = 20i32;
        let inside = |x: i32, y: i32| {
            let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
            cx * cx + cy * cy <= (r * r) as f32
        };
        // Moore-style walk is overkill here: collect boundary vertices by
        // angle instead.
        let mut verts: Vec<[i32; 2]> = Vec::new();
        for y in -r - 1..=r + 1 {
            for x in -r - 1..=r + 1 {
                let corner = [
                    inside(x - 1, y - 1),
                    inside(x, y - 1),
                    inside(x - 1, y),
                    inside(x, y),
                ];
                let n = corner.iter().filter(|c| **c).count();
                if n > 0 && n < 4 {
                    verts.push([x, y]);
                }
            }
        }
        verts.sort_by(|a, b| {
            (a[1] as f32)
                .atan2(a[0] as f32)
                .total_cmp(&(b[1] as f32).atan2(b[0] as f32))
        });
        verts.push(verts[0]);
        let segs = fit(&verts, true, &FitOptions::default());
        assert!(
            segs.len() >= 8 && segs.len() <= 60,
            "{} segments",
            segs.len()
        );
        for s in &segs {
            let p = s.start();
            let d = p[0].hypot(p[1]);
            assert!((d - r as f32).abs() < 1.5, "point at radius {d}");
        }
    }

    #[test]
    fn reversed_segments() {
        let s = Seg::Cubic([0.0, 0.0], [1.0, 0.0], [2.0, 1.0], [3.0, 1.0]);
        assert_eq!(s.reversed().reversed(), s);
        assert_eq!(s.reversed().start(), [3.0, 1.0]);
    }
}
