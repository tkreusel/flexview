//! SVG path data from traced chains.

use std::fmt::Write;

use crate::P;
use crate::fit::Seg;
use crate::trace::{Chain, Trace};

/// Append `v` with at most two decimals and no trailing zeros.
pub fn num(out: &mut String, v: f32) {
    let c = (v as f64 * 100.0).round() as i64;
    if c < 0 {
        out.push('-');
    }
    let c = c.unsigned_abs();
    let (int, frac) = (c / 100, c % 100);
    let _ = write!(out, "{int}");
    if frac != 0 {
        if frac % 10 == 0 {
            let _ = write!(out, ".{}", frac / 10);
        } else {
            let _ = write!(out, ".{frac:02}");
        }
    }
}

fn point(out: &mut String, p: P, s: f32, off: P) {
    num(out, p[0] * s + off[0]);
    out.push(' ');
    num(out, p[1] * s + off[1]);
}

fn seg(out: &mut String, sg: &Seg, s: f32, off: P) {
    match sg {
        Seg::Line(_, b) => {
            out.push('L');
            point(out, *b, s, off);
        }
        Seg::Cubic(_, c1, c2, b) => {
            out.push('C');
            point(out, *c1, s, off);
            out.push(' ');
            point(out, *c2, s, off);
            out.push(' ');
            point(out, *b, s, off);
        }
    }
}

/// One closed subpath for a region loop. `s` converts trace pixels to
/// output units; `off` is added after (where a tile starts).
pub fn region_loop(out: &mut String, trace: &Trace, lp: &[(u32, bool)], s: f32, off: P) {
    let mut started = false;
    for &(i, rev) in lp {
        let c = &trace.chains[i as usize];
        if c.curve.is_empty() {
            continue;
        }
        if !started {
            out.push('M');
            let first = if rev {
                c.curve.last().expect("non-empty").end()
            } else {
                c.curve[0].start()
            };
            point(out, first, s, off);
            started = true;
        }
        if rev {
            for sg in c.curve.iter().rev() {
                seg(out, &sg.reversed(), s, off);
            }
        } else {
            for sg in &c.curve {
                seg(out, sg, s, off);
            }
        }
    }
    if started {
        out.push('Z');
    }
}

/// An open (or, for closed chains, closed) subpath along one chain.
pub fn chain(out: &mut String, c: &Chain, s: f32, off: P) {
    let Some(first) = c.curve.first() else {
        return;
    };
    out.push('M');
    point(out, first.start(), s, off);
    for sg in &c.curve {
        seg(out, sg, s, off);
    }
    if c.closed {
        out.push('Z');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        let mut s = String::new();
        for v in [0.0, 1.0, -1.5, 2.25, 3.999, 0.1, -0.004] {
            num(&mut s, v);
            s.push(' ');
        }
        assert_eq!(s, "0 1 -1.5 2.25 4 0.1 0 ");
    }
}
