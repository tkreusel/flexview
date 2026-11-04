//! Planar map of a label image.
//!
//! Boundaries run along pixel edges ("cracks") on the lattice of pixel
//! corners: vertex (x, y) is the top-left corner of pixel (x, y), with x
//! right and y down. A crack edge exists where the pixels on its two sides
//! have different labels; pixels outside the image have label [`OUTSIDE`].
//!
//! A vertex is a *node* when it has more than two crack edges (three or
//! four labels meet, or a diagonal pinch) or when the outline class changes
//! there. Chains run from node to node through degree-2 vertices, so each
//! chain separates exactly two labels and has one outline class. Boundary
//! loops without any node become closed chains.
//!
//! Region loops follow chains with the region on the left. At a pinch
//! (the same label on two diagonal pixels) the walk turns left first,
//! which keeps the two pixels apart (4-connectivity): loops may touch but
//! never cross.

use std::collections::HashMap;

use rayon::prelude::*;

use crate::fit::{self, FitOptions, Seg};

/// Label of the pixels outside the image.
pub const OUTSIDE: u32 = u32::MAX;

/// A row-major label image.
pub struct Labels<'a> {
    pub width: usize,
    pub height: usize,
    pub data: &'a [u32],
}

/// A boundary between two labels.
pub struct Chain {
    /// Label on the left of the chain's direction (y down: walking east,
    /// the left side is the pixel row above).
    pub left: u32,
    pub right: u32,
    /// Class from the outline callback (drawn as a silhouette stroke).
    pub outline: bool,
    /// A loop without nodes; `points` then ends where it starts.
    pub closed: bool,
    /// Pixel-corner lattice points.
    pub points: Vec<[i32; 2]>,
    /// The fitted curve, from `points[0]` to the last point.
    pub curve: Vec<Seg>,
    start_dir: Dir,
    end_dir: Dir,
}

impl Chain {
    /// Pixel on the left / right side of the first crack edge (None if
    /// outside the image).
    pub fn first_sides(&self, width: usize, height: usize) -> (Option<usize>, Option<usize>) {
        let [x, y] = self.points[0];
        sides(width as i32, height as i32, x, y, self.start_dir)
    }
}

/// A region boundary loop: `(chain index, reversed)` in order, with the
/// region on the left.
pub type Loop = Vec<(u32, bool)>;

/// A traced label image.
pub struct Trace {
    pub chains: Vec<Chain>,
    /// Per label (sorted, without [`OUTSIDE`]): its boundary loops, each a
    /// list of `(chain index, reversed)` with the label on the left.
    pub regions: Vec<(u32, Vec<Loop>)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Dir {
    E = 0,
    S = 1,
    W = 2,
    N = 3,
}

const DIRS: [Dir; 4] = [Dir::E, Dir::S, Dir::W, Dir::N];

impl Dir {
    fn step(self) -> (i32, i32) {
        match self {
            Dir::E => (1, 0),
            Dir::S => (0, 1),
            Dir::W => (-1, 0),
            Dir::N => (0, -1),
        }
    }

    /// Turn left (counterclockwise on screen, where y points down).
    fn left(self) -> Dir {
        match self {
            Dir::E => Dir::N,
            Dir::N => Dir::W,
            Dir::W => Dir::S,
            Dir::S => Dir::E,
        }
    }

    fn right(self) -> Dir {
        self.left().back()
    }

    fn back(self) -> Dir {
        match self {
            Dir::E => Dir::W,
            Dir::W => Dir::E,
            Dir::S => Dir::N,
            Dir::N => Dir::S,
        }
    }

    /// Candidate continuations, left turn first.
    fn turns(self) -> [Dir; 3] {
        [self.left(), self, self.right()]
    }
}

/// Pixels left and right of the crack edge leaving vertex (x, y) in `d`.
fn sides(w: i32, h: i32, x: i32, y: i32, d: Dir) -> (Option<usize>, Option<usize>) {
    let ((lx, ly), (rx, ry)) = match d {
        Dir::E => ((x, y - 1), (x, y)),
        Dir::W => ((x - 1, y), (x - 1, y - 1)),
        Dir::S => ((x, y), (x - 1, y)),
        Dir::N => ((x - 1, y - 1), (x, y - 1)),
    };
    let pixel =
        |px: i32, py: i32| (px >= 0 && py >= 0 && px < w && py < h).then(|| (py * w + px) as usize);
    (pixel(lx, ly), pixel(rx, ry))
}

struct Grid<'a, F> {
    labels: &'a [u32],
    w: i32,
    h: i32,
    outline: F,
}

impl<F: Fn(Option<usize>, Option<usize>) -> bool> Grid<'_, F> {
    fn label(&self, p: Option<usize>) -> u32 {
        p.map_or(OUTSIDE, |i| self.labels[i])
    }

    /// Left and right labels if a crack edge leaves (x, y) in `d`.
    fn edge(&self, x: i32, y: i32, d: Dir) -> Option<(u32, u32)> {
        let (l, r) = sides(self.w, self.h, x, y, d);
        let (l, r) = (self.label(l), self.label(r));
        (l != r).then_some((l, r))
    }

    fn class(&self, x: i32, y: i32, d: Dir) -> bool {
        let (l, r) = sides(self.w, self.h, x, y, d);
        (self.outline)(l, r)
    }

    /// Index of the undirected edge in the visited table: horizontal edges
    /// first ((h+1) rows of w), then vertical ones (h rows of w+1).
    fn edge_index(&self, x: i32, y: i32, d: Dir) -> usize {
        let (w, h) = (self.w as usize, self.h as usize);
        let (x, y) = (x as usize, y as usize);
        match d {
            Dir::E => y * w + x,
            Dir::W => y * w + x - 1,
            Dir::S => (h + 1) * w + y * (w + 1) + x,
            Dir::N => (h + 1) * w + (y - 1) * (w + 1) + x,
        }
    }

    fn is_node(&self, x: i32, y: i32) -> bool {
        let mut found = [Dir::E; 4];
        let mut n = 0;
        for d in DIRS {
            if self.edge(x, y, d).is_some() {
                found[n] = d;
                n += 1;
            }
        }
        match n {
            0 => false,
            2 => self.class(x, y, found[0]) != self.class(x, y, found[1]),
            _ => true,
        }
    }

    fn walk(&self, visited: &mut [bool], x0: i32, y0: i32, d0: Dir, closed: bool) -> Chain {
        let (left, right) = self.edge(x0, y0, d0).expect("walk starts on an edge");
        let outline = self.class(x0, y0, d0);
        let mut points = vec![[x0, y0]];
        let (mut x, mut y, mut d) = (x0, y0, d0);
        loop {
            visited[self.edge_index(x, y, d)] = true;
            let (dx, dy) = d.step();
            x += dx;
            y += dy;
            points.push([x, y]);
            if (x, y) == (x0, y0) || (!closed && self.is_node(x, y)) {
                break;
            }
            let next = d.turns().into_iter().find(|&nd| {
                self.edge(x, y, nd)
                    .is_some_and(|(l, r)| l == left && r == right)
            });
            match next {
                Some(nd) => d = nd,
                // Cannot happen at a degree-2 vertex; stop rather than loop.
                None => break,
            }
        }
        Chain {
            left,
            right,
            outline,
            closed,
            points,
            curve: Vec::new(),
            start_dir: d0,
            end_dir: d,
        }
    }
}

/// Trace `labels` into chains and region loops. `outline(left, right)`
/// classifies the crack edge between two pixels (None = outside the image);
/// it must not depend on the order of its arguments. `fit(left, right)`
/// gives the curve fitting options for a chain between two labels.
pub fn trace<F, G>(labels: &Labels<'_>, outline: F, fit: G) -> Trace
where
    F: Fn(Option<usize>, Option<usize>) -> bool + Sync,
    G: Fn(u32, u32) -> FitOptions + Sync,
{
    assert_eq!(labels.data.len(), labels.width * labels.height);
    let grid = Grid {
        labels: labels.data,
        w: labels.width as i32,
        h: labels.height as i32,
        outline,
    };
    let (w, h) = (grid.w, grid.h);
    let nodes: Vec<[i32; 2]> = (0..=h)
        .into_par_iter()
        .flat_map_iter(|y| {
            let grid = &grid;
            (0..=w)
                .filter(move |&x| grid.is_node(x, y))
                .map(move |x| [x, y])
        })
        .collect();

    let mut visited = vec![false; (h as usize + 1) * w as usize + h as usize * (w as usize + 1)];
    let mut chains = Vec::new();
    for &[x, y] in &nodes {
        for d in DIRS {
            if grid.edge(x, y, d).is_some() && !visited[grid.edge_index(x, y, d)] {
                chains.push(grid.walk(&mut visited, x, y, d, false));
            }
        }
    }
    // Loops without nodes. Every lattice loop has a horizontal edge; find
    // the candidate edges in parallel, then walk the unvisited ones.
    let candidates: Vec<[i32; 2]> = (0..=h)
        .into_par_iter()
        .flat_map_iter(|y| {
            let grid = &grid;
            (0..w)
                .filter(move |&x| grid.edge(x, y, Dir::E).is_some())
                .map(move |x| [x, y])
        })
        .collect();
    for [x, y] in candidates {
        if !visited[grid.edge_index(x, y, Dir::E)] {
            chains.push(grid.walk(&mut visited, x, y, Dir::E, true));
        }
    }
    drop(visited);

    chains
        .par_iter_mut()
        .for_each(|c| c.curve = fit::fit(&c.points, c.closed, &fit(c.left, c.right)));

    let regions = assemble(&chains, labels.width);
    Trace { chains, regions }
}

fn assemble(chains: &[Chain], width: usize) -> Vec<(u32, Vec<Loop>)> {
    let key =
        |p: [i32; 2], d: Dir| ((p[1] as u64 * (width as u64 + 1) + p[0] as u64) << 2) | d as u64;
    let mut starts: HashMap<u64, (u32, bool)> = HashMap::with_capacity(chains.len() * 2);
    let mut by_label: HashMap<u32, Vec<(u32, bool)>> = HashMap::new();
    for (i, c) in chains.iter().enumerate() {
        let i = i as u32;
        if !c.closed {
            starts.insert(key(c.points[0], c.start_dir), (i, false));
            let last = *c.points.last().expect("chains have points");
            starts.insert(key(last, c.end_dir.back()), (i, true));
        }
        for (label, rev) in [(c.left, false), (c.right, true)] {
            if label != OUTSIDE {
                by_label.entry(label).or_default().push((i, rev));
            }
        }
    }
    let left_of = |(i, rev): (u32, bool)| {
        let c = &chains[i as usize];
        if rev { c.right } else { c.left }
    };
    // End vertex and last direction of an oriented chain.
    let end = |(i, rev): (u32, bool)| {
        let c = &chains[i as usize];
        if rev {
            (c.points[0], c.start_dir.back())
        } else {
            (*c.points.last().expect("chains have points"), c.end_dir)
        }
    };

    let mut used = vec![[false; 2]; chains.len()];
    let mut regions: Vec<(u32, Vec<(u32, bool)>)> = by_label.into_iter().collect();
    regions.sort_unstable_by_key(|r| r.0);
    let mut out = Vec::with_capacity(regions.len());
    for (label, oriented) in regions {
        let mut loops = Vec::new();
        for first in oriented {
            if used[first.0 as usize][first.1 as usize] {
                continue;
            }
            let mut lp = Vec::new();
            let mut cur = first;
            loop {
                used[cur.0 as usize][cur.1 as usize] = true;
                lp.push(cur);
                if chains[cur.0 as usize].closed {
                    break;
                }
                let (v, d) = end(cur);
                let next = d.turns().into_iter().find_map(|nd| {
                    starts
                        .get(&key(v, nd))
                        .copied()
                        .filter(|&o| left_of(o) == label)
                });
                match next {
                    Some(n) if n == first => break,
                    Some(n) if !used[n.0 as usize][n.1 as usize] => cur = n,
                    _ => break,
                }
            }
            loops.push(lp);
        }
        out.push((label, loops));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(w: usize, h: usize, data: &[u32]) -> Trace {
        trace(
            &Labels {
                width: w,
                height: h,
                data,
            },
            |_, _| false,
            |_, _| FitOptions::default(),
        )
    }

    fn region(t: &Trace, label: u32) -> &Vec<Loop> {
        &t.regions.iter().find(|r| r.0 == label).expect("region").1
    }

    /// Signed area of a loop from its lattice points (positive = the
    /// region is on the left, i.e. counterclockwise on screen).
    fn loop_area(t: &Trace, lp: &[(u32, bool)]) -> i64 {
        let mut pts: Vec<[i32; 2]> = Vec::new();
        for &(i, rev) in lp {
            let c = &t.chains[i as usize];
            let mut p = c.points.clone();
            if rev {
                p.reverse();
            }
            if let Some(last) = pts.last() {
                assert_eq!(*last, p[0], "loop is connected");
                pts.pop();
            }
            pts.extend(p);
        }
        assert_eq!(pts.first(), pts.last(), "loop is closed");
        let mut a = 0i64;
        for win in pts.windows(2) {
            a += win[0][0] as i64 * win[1][1] as i64 - win[1][0] as i64 * win[0][1] as i64;
        }
        // y points down, so counterclockwise on screen is negative here.
        -a / 2
    }

    #[test]
    fn single_pixel_is_one_closed_loop() {
        let t = run(1, 1, &[7]);
        assert_eq!(t.chains.len(), 1);
        assert!(t.chains[0].closed);
        let r = region(&t, 7);
        assert_eq!(r.len(), 1);
        assert_eq!(loop_area(&t, &r[0]), 1);
    }

    #[test]
    fn shared_boundaries_and_areas() {
        // Two labels side by side plus a third below: every region's loops
        // enclose exactly its pixel count.
        #[rustfmt::skip]
        let data = [
            1, 1, 2,
            1, 1, 2,
            3, 3, 3,
        ];
        let t = run(3, 3, &data);
        for (label, count) in [(1, 4), (2, 2), (3, 3)] {
            let loops = region(&t, label);
            let area: i64 = loops.iter().map(|lp| loop_area(&t, lp)).sum();
            assert_eq!(area, count, "label {label}");
        }
        // The 1|2 boundary is a single chain used by both regions.
        let shared: Vec<_> = t
            .chains
            .iter()
            .filter(|c| (c.left, c.right) == (1, 2) || (c.left, c.right) == (2, 1))
            .collect();
        assert_eq!(shared.len(), 1);
    }

    #[test]
    fn holes_have_opposite_orientation() {
        #[rustfmt::skip]
        let data = [
            1, 1, 1,
            1, 2, 1,
            1, 1, 1,
        ];
        let t = run(3, 3, &data);
        let loops = region(&t, 1);
        assert_eq!(loops.len(), 2);
        let mut areas: Vec<i64> = loops.iter().map(|lp| loop_area(&t, lp)).collect();
        areas.sort();
        assert_eq!(areas, vec![-1, 9]);
        assert_eq!(loop_area(&t, &region(&t, 2)[0]), 1);
    }

    #[test]
    fn diagonal_pinch_splits_into_touching_loops() {
        #[rustfmt::skip]
        let data = [
            1, 2,
            2, 1,
        ];
        let t = run(2, 2, &data);
        for label in [1, 2] {
            let loops = region(&t, label);
            assert_eq!(loops.len(), 2, "label {label}");
            for lp in loops {
                assert_eq!(loop_area(&t, lp), 1);
            }
        }
    }

    #[test]
    fn outline_class_splits_chains() {
        // Label 1 above label 2; the edge is an outline only for x >= 2.
        let data = [1, 1, 1, 1, 2, 2, 2, 2];
        let t = trace(
            &Labels {
                width: 4,
                height: 2,
                data: &data,
            },
            |l, r| match (l, r) {
                (Some(a), Some(b)) => a.min(b) % 4 >= 2,
                _ => false,
            },
            |_, _| FitOptions::default(),
        );
        let inner: Vec<&Chain> = t
            .chains
            .iter()
            .filter(|c| c.left != OUTSIDE && c.right != OUTSIDE)
            .collect();
        assert_eq!(inner.len(), 2);
        assert_eq!(inner.iter().filter(|c| c.outline).count(), 1);
        for label in [1, 2] {
            let area: i64 = region(&t, label).iter().map(|lp| loop_area(&t, lp)).sum();
            assert_eq!(area, 4);
        }
    }
}
