//! `save x.svg`: vector export by tracing a high-resolution ID render
//! (docs/ARCHITECTURE.md § SVG export).
//!
//! 1. The renderer draws the frame at `trace_scale`× size: pick IDs and
//!    depth (what every pixel shows) and, for shade bands, a lighting-only
//!    image (surfaces gray, ambient occlusion kept).
//! 2. Pixels get labels: one per (object, shade band), where an object is
//!    a ribbon residue, an atom or the bonds' halves of one atom. Bands
//!    come from the lighting, blurred along each surface; specks below
//!    about one output pixel are merged into a neighbor.
//! 3. `flexview_vector` traces the labels into shared boundary curves;
//!    boundaries with a depth jump (or against the background) become
//!    silhouette strokes, like `graphics silhouettes` on screen.
//! 4. The SVG groups paths by model, chain and residue. Fills are the
//!    display color times one lighting level per band (the same for the
//!    whole picture, so a band runs on smoothly across residues); `flat`
//!    uses the display color alone.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;

use flexview_core::{ModelId, Rgba, Scene};
use flexview_vector::{FitOptions, Labels, OUTSIDE, path, trace};
use rayon::prelude::*;

use crate::renderer::{PassOptions, TraceImages, encode_png};
use crate::{GfxError, Renderer};

/// Most pixels traced; about 30 bytes per pixel are held during export.
const MAX_TRACE_PIXELS: u64 = 16_000_000;
/// Width (output px) of the stroke each fill gets in its own color, so
/// antialiasing does not show hairline seams between neighbors.
const SEAM: f32 = 0.5;

const KIND_ATOM: u8 = 1;
const KIND_BOND: u8 = 2;
const KIND_RIBBON: u8 = 3;
/// Map and molecular surfaces (index: residue of a molecular surface patch).
const KIND_SURFACE: u8 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SvgStyle {
    /// Flat shade bands from the lighting (with ambient occlusion), each
    /// filled with the mean rendered color.
    Banded,
    /// One fill per residue / atom in its display color.
    Flat,
    /// Embedded image of the render under vector outlines.
    Raster,
}

#[derive(Clone, Copy, Debug)]
pub struct SvgOptions {
    pub width: u32,
    pub height: u32,
    /// Trace resolution, in trace pixels per output pixel.
    pub trace_scale: u32,
    /// Shade bands per surface (`Banded` only).
    pub bands: u32,
    pub style: SvgStyle,
    /// Supersampling of the embedded image (`Raster` only).
    pub supersample: u32,
    /// No background rectangle (the page shows through).
    pub transparent_background: bool,
}

#[derive(Clone, Debug)]
pub struct SvgSummary {
    pub paths: usize,
    pub bytes: usize,
    /// The trace scale used (lowered for very large images).
    pub trace_scale: u32,
    /// What was not exported, for the log.
    pub notes: Vec<String>,
}

pub struct SvgDocument {
    pub text: String,
    pub summary: SvgSummary,
}

impl Renderer {
    /// Render the scene as an SVG document. Images too large to trace at
    /// once (more than `MAX_TRACE_PIXELS` trace pixels) are traced in tiles
    /// at full `traceScale`; band thresholds, band colors and depth fades
    /// then come from one overview of the whole frame, so tiles match.
    pub fn render_svg(&mut self, scene: &Scene, o: &SvgOptions) -> Result<SvgDocument, GfxError> {
        let (w, h) = (o.width, o.height);
        let max = self.device().limits().max_texture_dimension_2d;
        if w == 0 || h == 0 || w > max || h > max {
            return Err(GfxError::Size(w, h));
        }
        let s = o.trace_scale.clamp(1, 8);
        let bands = match o.style {
            SvgStyle::Banded => o.bands.clamp(1, 8),
            _ => 1,
        };
        let fits = |a: u32, b: u32| a <= max && b <= max && a as u64 * b as u64 <= MAX_TRACE_PIXELS;
        let full = [w * s, h * s];
        let t0 = std::time::Instant::now();
        let (globals, tiles) = if fits(full[0], full[1]) {
            let img = self.render_trace(scene, full, s as f32, bands > 1)?;
            timing("render + read back", t0);
            let g = Globals::new(scene, &img, s, bands);
            let tile = trace_tile(
                scene,
                &img,
                [0, 0, full[0], full[1]],
                [0.0; 2],
                s,
                bands,
                &g,
            );
            (g, vec![tile])
        } else {
            // Overview at the largest scale that fits.
            let mut s0 = s;
            while s0 > 1 && !fits(w * s0, h * s0) {
                s0 -= 1;
            }
            let overview = self.render_trace(scene, [w * s0, h * s0], s0 as f32, bands > 1)?;
            let g = Globals::new(scene, &overview, s0, bands);
            drop(overview);
            // Tiles with a margin (blur, specks and occlusion see past the
            // tile edge), cropped before tracing.
            let margin = 8 * s;
            let span = |n: u32, total: u32| total.div_ceil(n);
            let (mut nx, mut ny) = (1u32, 1u32);
            while !fits(span(nx, w) * s + 2 * margin, span(ny, h) * s + 2 * margin) {
                if span(nx, w) >= span(ny, h) {
                    nx += 1;
                } else {
                    ny += 1;
                }
            }
            let mut tiles = Vec::with_capacity((nx * ny) as usize);
            for ty in 0..ny {
                for tx in 0..nx {
                    let (x0, x1) = (tx * span(nx, w), ((tx + 1) * span(nx, w)).min(w));
                    let (y0, y1) = (ty * span(ny, h), ((ty + 1) * span(ny, h)).min(h));
                    if x0 >= x1 || y0 >= y1 {
                        continue;
                    }
                    let r = [
                        (x0 * s).saturating_sub(margin),
                        (y0 * s).saturating_sub(margin),
                        (x1 * s + margin).min(full[0]),
                        (y1 * s + margin).min(full[1]),
                    ];
                    self.frame_region = Some((full, [r[0], r[1]]));
                    let img =
                        self.render_trace(scene, [r[2] - r[0], r[3] - r[1]], s as f32, bands > 1);
                    self.frame_region = None;
                    let img = img?;
                    let crop = [x0 * s - r[0], y0 * s - r[1], x1 * s - r[0], y1 * s - r[1]];
                    tiles.push(trace_tile(
                        scene,
                        &img,
                        crop,
                        [x0 as f32, y0 as f32],
                        s,
                        bands,
                        &g,
                    ));
                }
            }
            timing("tiles", t0);
            (g, tiles)
        };
        let raster = match o.style {
            SvgStyle::Raster => {
                let opts = PassOptions {
                    white: false,
                    outlines: false,
                    labels: false,
                };
                let pixels = self.render_image_with(scene, w, h, o.supersample, opts)?;
                let mut png = Vec::new();
                encode_png(&mut png, w, h, &pixels)?;
                Some(png)
            }
            _ => None,
        };
        let t = std::time::Instant::now();
        let doc = assemble(scene, tiles, &globals, s, bands, o, raster.as_deref());
        timing("document", t);
        Ok(doc)
    }

    /// [`Self::render_svg`] and write it to `path`.
    pub fn save_svg(
        &mut self,
        scene: &Scene,
        path: &Path,
        o: &SvgOptions,
    ) -> Result<SvgSummary, GfxError> {
        let doc = self.render_svg(scene, o)?;
        std::fs::write(path, doc.text.as_bytes())?;
        Ok(doc.summary)
    }
}

/// Phase times on stderr with `FLEXVIEW_SVG_TIMING=1` (profiling).
fn timing(what: &str, since: std::time::Instant) {
    if std::env::var_os("FLEXVIEW_SVG_TIMING").is_some() {
        eprintln!(
            "svg {what}: {:.0} ms",
            since.elapsed().as_secs_f64() * 1000.0
        );
    }
}

/// What a traced region shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Obj {
    model: ModelId,
    /// Pick slot of the model in this frame (small, unique per model).
    slot: u16,
    kind: u8,
    /// Residue for ribbons, atom for atoms and bond halves.
    index: u32,
}

/// Per pixel: 0 for background, else 1 + index into the object list.
/// Pick IDs hold a model slot; slot n is `slots[n - 1]`.
fn objects(ids: &[[u16; 4]], slots: &[ModelId]) -> (Vec<u32>, Vec<Obj>) {
    let mut map: HashMap<Obj, u32> = HashMap::new();
    let mut list = Vec::new();
    let mut out = Vec::with_capacity(ids.len());
    let mut last: Option<([u16; 4], u32)> = None;
    for id in ids {
        if id[0] == 0 {
            out.push(0);
            continue;
        }
        // Ignore the selection bit.
        let key = [id[0], id[1] & !1, id[2], id[3]];
        if let Some((k, v)) = last
            && k == key
        {
            out.push(v);
            continue;
        }
        let obj = Obj {
            model: slots
                .get(key[0] as usize - 1)
                .copied()
                .unwrap_or(ModelId::new(0)),
            slot: key[0],
            kind: (key[1] >> 1) as u8,
            index: key[2] as u32 | (key[3] as u32) << 16,
        };
        let v = *map.entry(obj).or_insert_with(|| {
            list.push(obj);
            list.len() as u32
        });
        last = Some((key, v));
        out.push(v);
    }
    (out, list)
}

/// Lighting factor per pixel (the lighting pass draws surfaces at 0.5, so
/// a factor f shows as f / 2) and its blur over radius `r` within each
/// surface (`surface` ids; not across depth jumps), which smooths
/// ambient-occlusion noise.
#[allow(clippy::too_many_arguments)]
fn smooth_light(
    surface: &[u32],
    depth: &[f32],
    jump: f32,
    light: &[u8],
    w: usize,
    h: usize,
    r: usize,
) -> (Vec<f32>, Vec<f32>) {
    let l: Vec<f32> = light
        .par_chunks_exact(4)
        .map(|c| c[0] as f32 / 255.0 * 2.0)
        .collect();
    // Box blur along rows or columns, row-parallel, straight into the
    // output (neighbors count only on the same surface and depth).
    let blur = |src: &[f32], horizontal: bool| -> Vec<f32> {
        let mut dst = vec![0.0f32; src.len()];
        dst.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            for (x, out) in row.iter_mut().enumerate() {
                let me = y * w + x;
                if surface[me] == 0 {
                    continue;
                }
                let (mut sum, mut n) = (0.0f32, 0u32);
                let (lo, hi, stride) = if horizontal {
                    (x.saturating_sub(r), (x + r + 1).min(w), 1)
                } else {
                    (y.saturating_sub(r), (y + r + 1).min(h), w)
                };
                let base = if horizontal { y * w } else { x };
                for j in lo..hi {
                    let p = base + j * stride;
                    if surface[p] == surface[me] && (depth[p] - depth[me]).abs() <= jump {
                        sum += src[p];
                        n += 1;
                    }
                }
                *out = sum / n.max(1) as f32;
            }
        });
        dst
    };
    let smooth = blur(&blur(&l, true), false);
    (l, smooth)
}

/// Band thresholds: the 2nd percentile and the span to the 98th of the
/// smoothed lighting on surfaces (from a sample: every 7th pixel).
fn thresholds(smooth: &[f32], surface: &[u32]) -> (f32, f32) {
    let mut values: Vec<f32> = smooth
        .par_iter()
        .zip(surface)
        .enumerate()
        .filter(|(i, (_, s))| **s != 0 && i % 7 == 0)
        .map(|(_, (v, _))| *v)
        .collect();
    let (lo, hi) = if values.is_empty() {
        (0.0, 1.0)
    } else {
        let n = values.len();
        let (_, lo, _) = values.select_nth_unstable_by(n / 50, f32::total_cmp);
        let lo = *lo;
        let (_, hi, _) = values.select_nth_unstable_by(n - 1 - n / 50, f32::total_cmp);
        (lo, *hi)
    };
    (lo, (hi - lo).max(1e-3))
}

/// Band per pixel: `bands` equal steps of `span` from `lo`.
fn band_of(smooth: &[f32], lo: f32, span: f32, bands: u32) -> Vec<u8> {
    smooth
        .par_iter()
        .map(|v| (((v - lo) / span * bands as f32).floor()).clamp(0.0, bands as f32 - 1.0) as u8)
        .collect()
}

/// Mean lighting factor of each band (1 = full display color); empty bands
/// get the middle of their range.
fn band_levels(
    band: &[u8],
    l: &[f32],
    surface: &[u32],
    bands: u32,
    lo: f32,
    span: f32,
) -> Vec<f32> {
    let sums = band
        .par_chunks(1 << 16)
        .zip(l.par_chunks(1 << 16))
        .zip(surface.par_chunks(1 << 16))
        .map(|((bs, vs), ss)| {
            let mut acc = vec![(0.0f64, 0u64); bands as usize];
            for ((b, v), s) in bs.iter().zip(vs).zip(ss) {
                if *s != 0 {
                    let e = &mut acc[*b as usize];
                    e.0 += *v as f64;
                    e.1 += 1;
                }
            }
            acc
        })
        .reduce(
            || vec![(0.0f64, 0u64); bands as usize],
            |mut a, b| {
                a.iter_mut().zip(b).for_each(|(x, y)| {
                    x.0 += y.0;
                    x.1 += y.1;
                });
                a
            },
        );
    sums.iter()
        .enumerate()
        .map(|(b, &(sum, n))| {
            if n > 0 {
                (sum / n as f64) as f32
            } else {
                lo + span * (b as f32 + 0.5) / bands as f32
            }
        })
        .collect()
}

/// Shade bands from the lighting-only image: band per pixel and the mean
/// lighting factor of each band (the steps above in one call).
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn shade_bands(
    surface: &[u32],
    depth: &[f32],
    jump: f32,
    light: &[u8],
    w: usize,
    h: usize,
    r: usize,
    bands: u32,
) -> (Vec<u8>, Vec<f32>) {
    let (l, smooth) = smooth_light(surface, depth, jump, light, w, h, r);
    let (lo, span) = thresholds(&smooth, surface);
    let band = band_of(&smooth, lo, span, bands);
    let levels = band_levels(&band, &l, surface, bands, lo, span);
    (band, levels)
}

/// Per stripe: merges (component pixels, new label) and the starts of small
/// components that touch the stripe's edges.
type StripeResult = (Vec<(Vec<usize>, u32)>, Vec<usize>);

/// Merge small connected components into a neighbor: shade-band specks
/// below `band_speck` pixels into another band of the same object, any
/// component below `speck` pixels into its most common neighbor.
///
/// Parallel over horizontal stripes: components inside a stripe are
/// decided there (from the labels before any merge); the few small ones
/// that touch a stripe edge are finished in one sequential pass.
fn clean_specks(
    labels: &mut [u32],
    w: usize,
    h: usize,
    bands: u32,
    speck: usize,
    band_speck: usize,
) {
    let limit = speck.max(band_speck);
    if limit == 0 || w == 0 || h == 0 {
        return;
    }
    const STRIPE: usize = 64;
    let stripes = h.div_ceil(STRIPE);
    let snapshot: &[u32] = labels;
    // (pixels, new label) per merged component; starts of deferred ones.
    let results: Vec<StripeResult> = (0..stripes)
        .into_par_iter()
        .map(|k| {
            let (y0, y1) = (k * STRIPE, ((k + 1) * STRIPE).min(h));
            let mut visited = vec![false; (y1 - y0) * w];
            let mut merges = Vec::new();
            let mut deferred = Vec::new();
            let mut comp = Vec::new();
            for start in y0 * w..y1 * w {
                if visited[start - y0 * w] {
                    continue;
                }
                let touches = flood(
                    snapshot,
                    w,
                    (y0, y1),
                    start,
                    &mut visited,
                    &mut comp,
                    usize::MAX,
                );
                if comp.len() >= limit {
                    continue;
                }
                if touches {
                    deferred.push(start);
                    continue;
                }
                if let Some(c) = merge_target(snapshot, w, h, &comp, bands, speck, band_speck) {
                    merges.push((std::mem::take(&mut comp), c));
                }
            }
            (merges, deferred)
        })
        .collect();
    let mut deferred = Vec::new();
    for (merges, d) in results {
        for (pixels, c) in merges {
            for p in pixels {
                labels[p] = c;
            }
        }
        deferred.extend(d);
    }
    // Small components crossing stripe edges: grow them over the whole
    // image (stopping once they are big enough to keep).
    let mut visited = vec![false; w * h];
    let mut comp = Vec::new();
    for start in deferred {
        if visited[start] {
            continue;
        }
        flood(labels, w, (0, h), start, &mut visited, &mut comp, limit);
        if comp.len() >= limit {
            continue;
        }
        if let Some(c) = merge_target(labels, w, h, &comp, bands, speck, band_speck) {
            for &p in &comp {
                labels[p] = c;
            }
        }
    }
}

/// 4-connected component of `start` within rows `y0..y1` into `comp`
/// (stops after `cap` pixels). `visited` covers those rows. Returns whether
/// it reaches a row edge of the range that is not an image edge.
fn flood(
    labels: &[u32],
    w: usize,
    (y0, y1): (usize, usize),
    start: usize,
    visited: &mut [bool],
    comp: &mut Vec<usize>,
    cap: usize,
) -> bool {
    let h_total = labels.len() / w;
    let lab = labels[start];
    comp.clear();
    let base = y0 * w;
    let mut stack = vec![start];
    visited[start - base] = true;
    let mut touches = false;
    while let Some(p) = stack.pop() {
        comp.push(p);
        if comp.len() >= cap {
            break;
        }
        let (x, y) = (p % w, p / w);
        if (y == y0 && y0 > 0) || (y + 1 == y1 && y1 < h_total) {
            touches = true;
        }
        let mut visit = |q: usize| {
            if !visited[q - base] && labels[q] == lab {
                visited[q - base] = true;
                stack.push(q);
            }
        };
        if x > 0 {
            visit(p - 1);
        }
        if x + 1 < w {
            visit(p + 1);
        }
        if y > y0 {
            visit(p - w);
        }
        if y + 1 < y1 {
            visit(p + w);
        }
    }
    touches
}

/// The label a small component merges into, if any.
fn merge_target(
    labels: &[u32],
    w: usize,
    h: usize,
    comp: &[usize],
    bands: u32,
    speck: usize,
    band_speck: usize,
) -> Option<u32> {
    let object_of = |l: u32| if l == 0 { 0 } else { (l - 1) / bands + 1 };
    let lab = labels[comp[0]];
    let mut counts: Vec<(u32, u32)> = Vec::new();
    for &p in comp {
        let (x, y) = (p % w, p / w);
        let mut add = |q: usize| {
            let l = labels[q];
            if l != lab {
                match counts.iter_mut().find(|c| c.0 == l) {
                    Some(c) => c.1 += 1,
                    None => counts.push((l, 1)),
                }
            }
        };
        if x > 0 {
            add(p - 1);
        }
        if x + 1 < w {
            add(p + 1);
        }
        if y > 0 {
            add(p - w);
        }
        if y + 1 < h {
            add(p + w);
        }
    }
    let best = |same_object: bool| {
        counts
            .iter()
            .filter(|c| !same_object || object_of(c.0) == object_of(lab))
            .max_by_key(|c| (c.1, std::cmp::Reverse(c.0)))
            .map(|c| c.0)
    };
    let mut choice = None;
    if lab != 0 && comp.len() < band_speck {
        choice = best(true);
    }
    if choice.is_none() && comp.len() < speck {
        choice = best(false);
    }
    choice
}

/// Text labels as editable `<text>` (on top, as on screen): a little right
/// of and above the anchor, in the label color with a contrasting halo
/// (`paint-order: stroke`), Ubuntu as in the viewer.
fn labels_svg(scene: &Scene, w: u32, h: u32, near: f32, far: f32) -> String {
    let g = &scene.graphics;
    let bg = g.background;
    let luminance = |c: Rgba| 0.299 * c[0] as f32 + 0.587 * c[1] as f32 + 0.114 * c[2] as f32;
    let auto = if luminance(bg) < 127.5 {
        [255, 255, 255, 255]
    } else {
        [0, 0, 0, 255]
    };
    let mut cam = scene.camera;
    cam.aspect = w as f32 / h as f32;
    let vp = cam.projection(near, far) * cam.view_matrix();
    let mut out = String::new();
    for m in scene.models().iter().filter(|m| m.shown) {
        let st = &m.structure;
        for l in st
            .display
            .labels
            .iter()
            .filter(|l| st.label_visible(l.target))
        {
            let world = m.position.transform_point3(st.label_anchor(l.target));
            let clip = vp * world.extend(1.0);
            if clip.w <= 0.0 {
                continue;
            }
            let x = (clip.x / clip.w + 1.0) * 0.5 * w as f32;
            let y = (1.0 - clip.y / clip.w) * 0.5 * h as f32;
            if !(0.0..=w as f32).contains(&x) || !(0.0..=h as f32).contains(&y) {
                continue;
            }
            let color = l.color.unwrap_or(auto);
            let halo = if luminance(color) > 140.0 {
                ("#000000", 0.67)
            } else {
                ("#ffffff", 0.75)
            };
            let gap = 4.0;
            let _ = writeln!(
                out,
                "<text x=\"{:.1}\" y=\"{:.1}\" font-size=\"{:.1}\" fill=\"{}\" \
                 stroke=\"{}\" stroke-opacity=\"{}\" stroke-width=\"{:.1}\">{}</text>",
                x + gap,
                y - gap,
                l.size,
                hex(rgb(color)),
                halo.0,
                halo.1,
                (l.size * 0.2).max(1.5),
                xml_escape(&l.text)
            );
        }
    }
    if out.is_empty() {
        return out;
    }
    format!(
        "<g id=\"labels\" font-family=\"Ubuntu, Arial, sans-serif\" \
         paint-order=\"stroke\" stroke-linejoin=\"round\">\n{out}</g>\n"
    )
}

/// Pseudobonds (distances, contacts, H-bonds) as dashed `<line>`s on top,
/// one group per pseudobond group, and distance labels as `<text>`. Width:
/// the line's diameter at its depth (at least 1 px).
fn pseudobonds_svg(scene: &Scene, w: u32, h: u32, g: &Globals) -> String {
    if scene.pseudobonds.is_empty() {
        return String::new();
    }
    let (near, far) = (g.near, g.far);
    // Whether a point at output (x, y) and view depth d is in front of
    // what the frame shows there.
    let visible = |x: f32, y: f32, d: f32| -> bool {
        let Some((depth, [dw, dh])) = &g.depth else {
            return true;
        };
        let (sx, sy) = (*dw as f32 / w as f32, *dh as f32 / h as f32);
        let (px, py) = ((x * sx) as isize, (y * sy) as isize);
        if px < 0 || py < 0 || px >= *dw as isize || py >= *dh as isize {
            return true;
        }
        d <= depth[py as usize * dw + px as usize] + 0.3
    };
    let mut cam = scene.camera;
    cam.aspect = w as f32 / h as f32;
    let vp = cam.projection(near, far) * cam.view_matrix();
    let focal = h as f32 / (2.0 * (cam.fov_y * 0.5).tan());
    let project = |p: flexview_core::glam::Vec3| {
        let c = vp * p.extend(1.0);
        (c.w > 0.0).then(|| {
            (
                (c.x / c.w + 1.0) * 0.5 * w as f32,
                (1.0 - c.y / c.w) * 0.5 * h as f32,
                c.w,
            )
        })
    };
    let bg = scene.graphics.background;
    let lum = 0.299 * bg[0] as f32 + 0.587 * bg[1] as f32 + 0.114 * bg[2] as f32;
    let text_color = if lum < 127.5 { "#ffffff" } else { "#000000" };
    let mut out = String::new();
    for grp in &scene.pseudobonds {
        let mut body = String::new();
        let mut labels = String::new();
        for &(a, b) in &grp.bonds {
            let (Some(ma), Some(mb)) = (scene.get(a.0), scene.get(b.0)) else {
                continue;
            };
            if !ma.shown || !mb.shown {
                continue;
            }
            let (p, q) = (ma.scene_coord(a.1 as usize), mb.scene_coord(b.1 as usize));
            let (Some((x0, y0, d0)), Some((x1, y1, d1))) = (project(p), project(q)) else {
                continue;
            };
            let width = (2.0 * grp.radius * focal / (0.5 * (d0 + d1))).max(1.0);
            let len = ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt();
            let seg = if grp.dashes > 0 {
                len / (2 * grp.dashes - 1) as f32
            } else {
                0.0
            };
            // Visible stretches (sampled about every output pixel); each
            // keeps the dash pattern's phase from the line's start.
            let n = (len.ceil() as usize).clamp(2, 4000);
            let at = |t: f32| {
                let pt = p.lerp(q, t);
                project(pt).unwrap_or((0.0, 0.0, f32::INFINITY))
            };
            let mut start: Option<f32> = None;
            for k in 0..=n {
                let t = k as f32 / n as f32;
                let (x, y, d) = at(t);
                let vis = visible(x, y, d);
                match (vis, start) {
                    (true, None) => start = Some(t),
                    (false, Some(t0)) | (true, Some(t0)) if !vis || k == n => {
                        let t1 = if vis {
                            t
                        } else {
                            (k as f32 - 1.0).max(0.0) / n as f32
                        };
                        if t1 > t0 {
                            let (ax, ay, _) = at(t0);
                            let (bx, by, _) = at(t1);
                            let dash = if seg > 0.0 {
                                format!(
                                    " stroke-dasharray=\"{seg:.2}\" stroke-dashoffset=\"{:.2}\"",
                                    -(t0 * len)
                                )
                            } else {
                                String::new()
                            };
                            let _ = writeln!(
                                body,
                                "<line x1=\"{ax:.1}\" y1=\"{ay:.1}\" x2=\"{bx:.1}\" y2=\"{by:.1}\"                                  stroke-width=\"{width:.2}\"{dash}/>"
                            );
                        }
                        start = None;
                    }
                    _ => {}
                }
            }
            if grp.show_distance {
                let _ = writeln!(
                    labels,
                    "<text x=\"{:.1}\" y=\"{:.1}\">{:.3}Å</text>",
                    0.5 * (x0 + x1) + 4.0,
                    0.5 * (y0 + y1) - 4.0,
                    p.distance(q)
                );
            }
        }
        if body.is_empty() {
            continue;
        }
        let _ = writeln!(
            out,
            "<g id=\"pseudobonds-{}\" stroke=\"{}\" stroke-linecap=\"butt\">",
            id_part(&grp.name),
            hex(rgb(grp.color))
        );
        out.push_str(&body);
        out.push_str(
            "</g>
",
        );
        if !labels.is_empty() {
            let _ = writeln!(
                out,
                "<g id=\"labels-{}\" font-family=\"Ubuntu, Arial, sans-serif\" font-size=\"18\"                  fill=\"{text_color}\">",
                id_part(&grp.name)
            );
            out.push_str(&labels);
            out.push_str(
                "</g>
",
            );
        }
    }
    out
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Display color of a traced object: a map's color, a residue's cartoon
/// color (ribbons, molecular surface patches) or an atom's color.
fn object_color(m: &flexview_core::Model, kind: u8, index: u32) -> [u8; 3] {
    if let Some(v) = &m.volume {
        return rgb(v.display.color);
    }
    if kind == KIND_SURFACE {
        if let Some(c) = m
            .surface
            .as_ref()
            .and_then(|x| x.residue_colors.as_ref())
            .and_then(|c| c.get(&index))
        {
            return rgb(*c);
        }
    }
    let d = &m.structure.display;
    let i = index as usize;
    match kind {
        KIND_RIBBON | KIND_SURFACE => d.ribbon_color.get(i),
        _ => d.atom_color.get(i),
    }
    .copied()
    .map(rgb)
    .unwrap_or([128; 3])
}

/// `1` for #1, `1.2` for submodel #1.2 (used in element ids).
fn tag(id: ModelId) -> String {
    if id.sub == 0 {
        id.top.to_string()
    } else {
        format!("{}.{}", id.top, id.sub)
    }
}

fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn rgb(c: Rgba) -> [u8; 3] {
    [c[0], c[1], c[2]]
}

/// XML id characters only.
fn id_part(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn unique_id(used: &mut HashSet<String>, base: String) -> String {
    if used.insert(base.clone()) {
        return base;
    }
    for n in 2.. {
        let id = format!("{base}_{n}");
        if used.insert(id.clone()) {
            return id;
        }
    }
    unreachable!()
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// What is decided once for the whole picture (from the full frame, or an
/// overview when tracing in tiles), so that tiles agree.
struct Globals {
    /// Shade bands: thresholds of the blurred lighting and the mean
    /// lighting factor of each band.
    lo: f32,
    span: f32,
    levels: Vec<f32>,
    /// Mean view depth of each object, for depth cue.
    obj_depth: HashMap<(ModelId, u8, u32), f32>,
    /// Mean view depth of each transparent surface fill (model, color).
    ov_depth: HashMap<(ModelId, [u8; 3]), f32>,
    depth_cue: Option<([f32; 2], [f32; 3])>,
    jump: f32,
    near: f32,
    far: f32,
    meshes: usize,
    /// The frame's depth (whole frame, at `depth_size`), kept only when
    /// there are pseudobonds: their lines are cut where geometry is in front.
    depth: Option<(Vec<f32>, [usize; 2])>,
}

/// Shade-band surfaces: a model's ribbon is one surface, its map or
/// molecular surface another; atoms and bonds are their own.
fn surface_ids(obj: &[u32], objs: &[Obj]) -> Vec<u32> {
    obj.par_iter()
        .map(|&o| match o {
            0 => 0,
            o => {
                let ob = objs[o as usize - 1];
                match ob.kind {
                    KIND_RIBBON => 0x8000_0000 | ob.slot as u32,
                    KIND_SURFACE => 0x4000_0000 | ob.slot as u32,
                    _ => o,
                }
            }
        })
        .collect()
}

/// Sum and count of `values` per label (parallel).
fn sums_by(labels: &[u32], values: &[f32], count: usize) -> Vec<(f64, u32)> {
    labels
        .par_chunks(1 << 16)
        .zip(values.par_chunks(1 << 16))
        .map(|(ls, vs)| {
            let mut acc = vec![(0f64, 0u32); count];
            for (&l, &v) in ls.iter().zip(vs) {
                if l != 0 && (l as usize) < count {
                    acc[l as usize].0 += v as f64;
                    acc[l as usize].1 += 1;
                }
            }
            acc
        })
        .reduce(
            || vec![(0f64, 0u32); count],
            |mut a, b| {
                a.iter_mut().zip(b).for_each(|(x, y)| {
                    x.0 += y.0;
                    x.1 += y.1;
                });
                a
            },
        )
}

impl Globals {
    fn new(scene: &Scene, img: &TraceImages, s: u32, bands: u32) -> Globals {
        let [w, h] = [img.size[0] as usize, img.size[1] as usize];
        let t = std::time::Instant::now();
        let (obj, objs) = objects(&img.ids, &img.slots);
        let jump = scene.graphics.silhouette_depth_jump * (img.far - img.near);
        let (lo, span, levels) = match (&img.light, bands > 1) {
            (Some(light), true) => {
                let surface = surface_ids(&obj, &objs);
                let (l, smooth) =
                    smooth_light(&surface, &img.depth, jump, light, w, h, 2 * s as usize);
                let (lo, span) = thresholds(&smooth, &surface);
                let band = band_of(&smooth, lo, span, bands);
                let levels = band_levels(&band, &l, &surface, bands, lo, span);
                (lo, span, levels)
            }
            _ => (0.0, 1.0, vec![1.0]),
        };
        let mean = |sum: f64, n: u32| (sum / n.max(1) as f64) as f32;
        let obj_depth = sums_by(&obj, &img.depth, objs.len() + 1)
            .into_iter()
            .enumerate()
            .skip(1)
            .filter(|(_, (_, n))| *n > 0)
            .map(|(k, (sum, n))| {
                let o = objs[k - 1];
                ((o.model, o.kind, o.index), mean(sum, n))
            })
            .collect();
        let mut ov_depth = HashMap::new();
        if let (Some(ov), Some(depth)) = (&img.overlay, &img.overlay_depth) {
            let (ov_obj, ov_objs) = objects(ov, &img.slots);
            let mut acc: HashMap<(ModelId, [u8; 3]), (f64, u32)> = HashMap::new();
            for (k, (sum, n)) in sums_by(&ov_obj, depth, ov_objs.len() + 1)
                .into_iter()
                .enumerate()
                .skip(1)
            {
                let o = ov_objs[k - 1];
                let Some(m) = scene.get(o.model) else {
                    continue;
                };
                let e = acc
                    .entry((o.model, object_color(m, o.kind, o.index)))
                    .or_default();
                e.0 += sum;
                e.1 += n;
            }
            ov_depth = acc
                .into_iter()
                .map(|(k, (sum, n))| (k, mean(sum, n)))
                .collect();
        }
        timing("overview", t);
        Globals {
            lo,
            span,
            levels,
            obj_depth,
            ov_depth,
            depth_cue: img.depth_cue,
            jump,
            near: img.near,
            far: img.far,
            meshes: img.meshes,
            depth: (!scene.pseudobonds.is_empty()).then(|| (img.depth.clone(), [w, h])),
        }
    }

    /// `color` faded toward the background by depth cue at depth `d`.
    fn fade(&self, color: [u8; 3], d: Option<f32>) -> [u8; 3] {
        let (Some(([start, end], fog)), Some(d)) = (self.depth_cue, d) else {
            return color;
        };
        let t = ((end - d) / (end - start).max(1e-4)).clamp(0.0, 1.0);
        std::array::from_fn(|i| {
            let f = fog[i] * 255.0;
            (f + (color[i] as f32 - f) * t).round().clamp(0.0, 255.0) as u8
        })
    }
}

/// One traced fill: where it goes in the document and its path data.
struct Entry {
    /// Model order, residue (`u32::MAX` for surfaces), kind rank, index.
    key: (usize, u32, u8, u32),
    color: [u8; 3],
    d: String,
}

/// What one tile contributes.
struct TileOut {
    entries: Vec<Entry>,
    /// (model order, model, outline path data).
    outlines: Vec<(usize, ModelId, String)>,
    /// Transparent surface fills: color, opacity, path data.
    overlay: Vec<([u8; 3], f32, String)>,
}

/// Trace one (tile) image: label, clean, crop to `crop` (trace pixels in
/// the image), trace, and write path data placed at `offset` (output px).
#[allow(clippy::too_many_arguments)]
fn trace_tile(
    scene: &Scene,
    img: &TraceImages,
    crop: [u32; 4],
    offset: [f32; 2],
    s: u32,
    bands: u32,
    g: &Globals,
) -> TileOut {
    let [tw, th] = [img.size[0] as usize, img.size[1] as usize];
    let t = std::time::Instant::now();
    let (obj, objs) = objects(&img.ids, &img.slots);
    let band = match (&img.light, bands > 1) {
        (Some(light), true) => {
            let surface = surface_ids(&obj, &objs);
            let (_, smooth) =
                smooth_light(&surface, &img.depth, g.jump, light, tw, th, 2 * s as usize);
            Some(band_of(&smooth, g.lo, g.span, bands))
        }
        _ => None,
    };
    let mut labels: Vec<u32> = obj
        .par_iter()
        .enumerate()
        .map(|(i, &o)| match o {
            0 => 0,
            o => (o - 1) * bands + band.as_ref().map_or(0, |b| b[i] as u32) + 1,
        })
        .collect();
    timing("labels", t);
    let speck = (s * s).max(4) as usize;
    let band_speck = if bands > 1 { (4 * s * s) as usize } else { 0 };
    let t = std::time::Instant::now();
    clean_specks(&mut labels, tw, th, bands, speck, band_speck);
    timing("specks", t);

    // Crop to the tile proper (the margin only fed blur and specks).
    let [cx0, cy0, cx1, cy1] = crop.map(|v| v as usize);
    let (cw, ch) = (cx1 - cx0, cy1 - cy0);
    let cropped = |v: &[u32]| -> Vec<u32> {
        if cw == tw && ch == th {
            return v.to_vec();
        }
        (cy0..cy1)
            .flat_map(|y| v[y * tw + cx0..y * tw + cx1].iter().copied())
            .collect()
    };
    let labels = cropped(&labels);
    let depth: Vec<f32> = if cw == tw && ch == th {
        img.depth.clone()
    } else {
        (cy0..cy1)
            .flat_map(|y| img.depth[y * tw + cx0..y * tw + cx1].iter().copied())
            .collect()
    };

    let object_of = |l: u32| {
        if l == 0 || l == OUTSIDE {
            0
        } else {
            (l - 1) / bands + 1
        }
    };
    let silhouettes = scene.graphics.silhouettes;
    let jump = g.jump;
    let (labels_ref, depth_ref) = (&labels, &depth);
    let outline = move |a: Option<usize>, b: Option<usize>| {
        let (Some(a), Some(b)) = (a, b) else {
            return false;
        };
        let (oa, ob) = (object_of(labels_ref[a]), object_of(labels_ref[b]));
        silhouettes
            && oa != ob
            && (oa == 0 || ob == 0 || (depth_ref[a] - depth_ref[b]).abs() > jump)
    };
    // Object outlines follow the pixels closely; shade band edges are
    // smoothed harder (they come from blurred, noisy lighting).
    let edge_fit = FitOptions {
        tolerance: (0.25 * s as f32).max(0.5),
        ..FitOptions::default()
    };
    let band_fit = FitOptions {
        tolerance: s as f32,
        smoothing: 4 + 2 * s,
        corner_angle: 90.0,
    };
    let fit = |a: u32, b: u32| {
        if object_of(a) == object_of(b) {
            band_fit
        } else {
            edge_fit
        }
    };
    let t = std::time::Instant::now();
    let tr = trace(
        &Labels {
            width: cw,
            height: ch,
            data: &labels,
        },
        outline,
        fit,
    );
    timing("trace", t);

    let order: HashMap<ModelId, usize> = scene
        .models()
        .iter()
        .enumerate()
        .map(|(i, m)| (m.id, i))
        .collect();
    let inv = 1.0 / s as f32;
    let entries: Vec<Entry> = tr
        .regions
        .par_iter()
        .filter_map(|(label, loops)| {
            if *label == 0 || *label == OUTSIDE {
                return None;
            }
            let k = ((label - 1) / bands) as usize;
            let o = objs[k];
            let m = scene.get(o.model)?;
            let residue = match o.kind {
                KIND_RIBBON => o.index,
                // After the model's residues, in their own group.
                KIND_SURFACE => u32::MAX,
                _ => m
                    .structure
                    .atoms
                    .residue
                    .get(o.index as usize)
                    .copied()
                    .unwrap_or(0),
            };
            let rank = match o.kind {
                KIND_RIBBON => 0,
                KIND_BOND => 1,
                KIND_ATOM => 2,
                KIND_SURFACE => 3,
                _ => 4,
            };
            let level = g.levels[((label - 1) % bands) as usize];
            let base = object_color(m, o.kind, o.index);
            let lit = base.map(|c| (c as f32 * level).round().clamp(0.0, 255.0) as u8);
            let color = g.fade(lit, g.obj_depth.get(&(o.model, o.kind, o.index)).copied());
            let mut d = String::new();
            for lp in loops {
                path::region_loop(&mut d, &tr, lp, inv, offset);
            }
            (!d.is_empty()).then(|| Entry {
                key: (
                    order.get(&o.model).copied().unwrap_or(usize::MAX),
                    residue,
                    rank,
                    o.index,
                ),
                color,
                d,
            })
        })
        .collect();

    // Silhouettes, one path per model (owned by the nearer side). Crumbs
    // shorter than ~1.5 output px are noise from tiny depth steps.
    let mut outlines: Vec<(usize, ModelId, String)> = Vec::new();
    let min_len = (1.5 * s as f32) as usize;
    for c in tr
        .chains
        .iter()
        .filter(|c| c.outline && c.points.len() > min_len)
    {
        let (a, b) = c.first_sides(cw, ch);
        let side = |p: Option<usize>| p.filter(|&i| object_of(labels[i]) != 0);
        let owner = match (side(a), side(b)) {
            (Some(a), Some(b)) => {
                if depth[a] <= depth[b] {
                    a
                } else {
                    b
                }
            }
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => continue,
        };
        let o = objs[(object_of(labels[owner]) - 1) as usize];
        let mo = order.get(&o.model).copied().unwrap_or(usize::MAX);
        let k = match outlines.iter().position(|e| e.0 == mo) {
            Some(k) => k,
            None => {
                outlines.push((mo, o.model, String::new()));
                outlines.len() - 1
            }
        };
        path::chain(&mut outlines[k].2, c, inv, offset);
    }

    // Transparent surfaces: their own planar map, one label per (model,
    // color), drawn with the surface's opacity.
    let mut overlay = Vec::new();
    if let Some(ov) = &img.overlay {
        let mean_level = g.levels.iter().sum::<f32>() / g.levels.len().max(1) as f32;
        let (ov_obj, ov_objs) = objects(ov, &img.slots);
        let mut keys: HashMap<(ModelId, [u8; 3]), u32> = HashMap::new();
        let mut fills: Vec<(ModelId, [u8; 3], f32)> = Vec::new();
        let label_of: Vec<u32> = ov_objs
            .iter()
            .map(|o| {
                let Some(m) = scene.get(o.model) else {
                    return 0;
                };
                let c = object_color(m, o.kind, o.index);
                let alpha = match (&m.volume, &m.surface) {
                    (Some(v), _) => v.display.color[3] as f32 / 255.0,
                    (None, Some(x)) => 1.0 - x.transparency,
                    _ => 1.0,
                };
                *keys.entry((o.model, c)).or_insert_with(|| {
                    fills.push((o.model, c, alpha));
                    fills.len() as u32
                })
            })
            .collect();
        let mut ov_labels: Vec<u32> = ov_obj
            .par_iter()
            .map(|&o| if o == 0 { 0 } else { label_of[o as usize - 1] })
            .collect();
        clean_specks(&mut ov_labels, tw, th, 1, speck, 0);
        let ov_labels = cropped(&ov_labels);
        let ov_tr = trace(
            &Labels {
                width: cw,
                height: ch,
                data: &ov_labels,
            },
            |_, _| false,
            |_, _| edge_fit,
        );
        for (label, loops) in &ov_tr.regions {
            if *label == 0 || *label == OUTSIDE {
                continue;
            }
            let (model, c, alpha) = fills[*label as usize - 1];
            let mut d = String::new();
            for lp in loops {
                path::region_loop(&mut d, &ov_tr, lp, inv, offset);
            }
            if d.is_empty() {
                continue;
            }
            let lit = c.map(|v| (v as f32 * mean_level).round().clamp(0.0, 255.0) as u8);
            let color = g.fade(lit, g.ov_depth.get(&(model, c)).copied());
            overlay.push((color, alpha, d));
        }
    }
    TileOut {
        entries,
        outlines,
        overlay,
    }
}

/// The document from all tiles' paths, grouped by model, chain, residue.
fn assemble(
    scene: &Scene,
    tiles: Vec<TileOut>,
    g: &Globals,
    s: u32,
    bands: u32,
    o: &SvgOptions,
    raster_png: Option<&[u8]>,
) -> SvgDocument {
    let gr = &scene.graphics;
    let [w, h] = [o.width, o.height];
    let mut entries: Vec<Entry> = Vec::new();
    let mut outlines: Vec<(usize, ModelId, String)> = Vec::new();
    let mut overlay = Vec::new();
    for t in tiles {
        entries.extend(t.entries);
        for (mo, id, d) in t.outlines {
            match outlines.iter_mut().find(|e| e.0 == mo) {
                Some(e) => e.2.push_str(&d),
                None => outlines.push((mo, id, d)),
            }
        }
        overlay.extend(t.overlay);
    }
    entries.sort_by_key(|e| e.key);

    let mut out = String::with_capacity(1 << 20);
    let mut paths = 0usize;
    let _ = write!(
        out,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
         width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">\n\
         <!-- flexview SVG export: style {}, {} shade band(s), traced at {s}x -->\n",
        match o.style {
            SvgStyle::Banded => "banded",
            SvgStyle::Flat => "flat",
            SvgStyle::Raster => "raster",
        },
        bands,
    );
    if !o.transparent_background {
        let _ = writeln!(
            out,
            "<rect id=\"background\" width=\"{w}\" height=\"{h}\" fill=\"{}\"/>",
            hex(rgb(gr.background))
        );
    }
    if let Some(png) = raster_png {
        let _ = writeln!(
            out,
            "<image id=\"render\" width=\"{w}\" height=\"{h}\" xlink:href=\"data:image/png;base64,{}\"/>",
            base64(png)
        );
    } else {
        let mut used = HashSet::new();
        let mut cur_model: Option<usize> = None;
        let mut cur_chain: Option<u32> = None;
        let mut cur_res: Option<u32> = None;
        let mut in_surface = false;
        let models = scene.models();
        for e in &entries {
            let (mo, residue, rank, _) = e.key;
            let Some(m) = models.get(mo) else { continue };
            let st = &m.structure;
            let chain = st
                .residues
                .chain
                .get(residue as usize)
                .copied()
                .unwrap_or(0);
            if cur_model != Some(mo) {
                if cur_res.is_some() {
                    out.push_str("</g>\n</g>\n");
                }
                if in_surface {
                    out.push_str("</g>\n");
                    in_surface = false;
                }
                if cur_model.is_some() {
                    out.push_str("</g>\n");
                }
                let id = unique_id(&mut used, format!("model-{}", tag(m.id)));
                let _ = writeln!(
                    out,
                    "<g id=\"{id}\" stroke-width=\"{SEAM}\" stroke-linejoin=\"round\">"
                );
                cur_model = Some(mo);
                cur_chain = None;
                cur_res = None;
            }
            let c = hex(e.color);
            if rank == 3 {
                // A map's or molecular surface's patches: one group.
                if !in_surface {
                    if cur_res.is_some() {
                        out.push_str("</g>\n</g>\n");
                        cur_res = None;
                        cur_chain = None;
                    }
                    let what = if m.volume.is_some() { "map" } else { "surface" };
                    let id = unique_id(&mut used, format!("m{}-{what}", tag(m.id)));
                    let _ = writeln!(out, "<g id=\"{id}\">");
                    in_surface = true;
                }
                let _ = writeln!(out, "<path fill=\"{c}\" stroke=\"{c}\" d=\"{}\"/>", e.d);
                paths += 1;
                continue;
            }
            let chain_name = st
                .chains
                .id
                .get(chain as usize)
                .map(|n| id_part(&n.to_string()))
                .unwrap_or_default();
            if cur_chain != Some(chain) {
                if cur_res.is_some() {
                    out.push_str("</g>\n</g>\n");
                }
                let id = unique_id(&mut used, format!("m{}-{chain_name}", tag(m.id)));
                let _ = writeln!(out, "<g id=\"{id}\">");
                cur_chain = Some(chain);
                cur_res = None;
            }
            if cur_res != Some(residue) {
                if cur_res.is_some() {
                    out.push_str("</g>\n");
                }
                let r = residue as usize;
                let number = st.residues.number.get(r).copied().unwrap_or(0);
                let ins = st.residues.insertion.get(r).copied().unwrap_or(b' ');
                let ins = if ins == b' ' || ins == 0 {
                    String::new()
                } else {
                    id_part(&(ins as char).to_string())
                };
                let id = unique_id(
                    &mut used,
                    format!("m{}-{chain_name}-{number}{ins}", tag(m.id)),
                );
                let _ = writeln!(out, "<g id=\"{id}\">");
                cur_res = Some(residue);
            }
            let _ = writeln!(out, "<path fill=\"{c}\" stroke=\"{c}\" d=\"{}\"/>", e.d);
            paths += 1;
        }
        if cur_res.is_some() {
            out.push_str("</g>\n</g>\n");
        }
        if in_surface {
            out.push_str("</g>\n");
        }
        if cur_model.is_some() {
            out.push_str("</g>\n");
        }
        if !overlay.is_empty() {
            out.push_str("<g id=\"transparent-surfaces\">\n");
            for (c, alpha, d) in &overlay {
                let _ = writeln!(
                    out,
                    "<path fill=\"{}\" fill-opacity=\"{alpha:.2}\" d=\"{d}\"/>",
                    hex(*c)
                );
                paths += 1;
            }
            out.push_str("</g>\n");
        }
    }
    if !outlines.is_empty() {
        outlines.sort_by_key(|e| e.0);
        let _ = writeln!(
            out,
            "<g id=\"outlines\" fill=\"none\" stroke=\"{}\" stroke-width=\"{}\" \
             stroke-linecap=\"round\" stroke-linejoin=\"round\">",
            hex(rgb(gr.silhouette_color)),
            gr.silhouette_width,
        );
        for (_, id, d) in &outlines {
            let _ = writeln!(out, "<path id=\"outline-model-{}\" d=\"{d}\"/>", tag(*id));
            paths += 1;
        }
        out.push_str("</g>\n");
    }
    let lines = pseudobonds_svg(scene, w, h, g);
    if !lines.is_empty() {
        paths += lines.matches("<line").count();
        out.push_str(&lines);
    }
    let key = crate::key::svg(scene, w, h);
    if !key.is_empty() {
        paths += 1;
        out.push_str(&key);
    }
    let text = labels_svg(scene, w, h, g.near, g.far);
    if !text.is_empty() {
        paths += text.matches("<text").count();
        out.push_str(&text);
    }
    out.push_str("</svg>\n");
    let bytes = out.len();
    SvgDocument {
        text: out,
        summary: SvgSummary {
            paths,
            bytes,
            trace_scale: s,
            notes: if g.meshes > 0 {
                vec![format!(
                    "{} mesh-style map{} not exported (use style surface)",
                    g.meshes,
                    if g.meshes == 1 { "" } else { "s" }
                )]
            } else {
                Vec::new()
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn objects_ignore_selection_and_share_indices() {
        let ids = [
            [0, 0, 0, 0],
            [1, 3 << 1, 5, 0],
            [1, (3 << 1) | 1, 5, 0],
            [2, 1 << 1, 7, 1],
        ];
        let (px, list) = objects(&ids, &[ModelId::new(1), ModelId::sub(7, 2)]);
        assert_eq!(px, vec![0, 1, 1, 2]);
        assert_eq!(list[1].index, 7 + 65536);
        assert_eq!(list[1].kind, KIND_ATOM);
        assert_eq!(list[1].model, ModelId::sub(7, 2));
        assert_eq!(tag(list[1].model), "7.2");
    }

    #[test]
    fn specks_merge_into_neighbors() {
        // A one-pixel band speck inside object 1 (bands = 2) and a lone
        // pixel of another object.
        let bands = 2;
        #[rustfmt::skip]
        let mut labels = vec![
            1, 1, 1, 1,
            1, 2, 1, 1,
            1, 1, 1, 3,
            1, 1, 1, 1,
        ];
        clean_specks(&mut labels, 4, 4, bands, 2, 4);
        assert!(labels.iter().all(|&l| l == 1), "{labels:?}");
    }

    #[test]
    fn specks_across_stripe_edges_merge_too() {
        // 4 × 130 of label 1, a 2-pixel speck of 5 straddling rows 63/64
        // (a stripe edge) and a 2-row band of 7 also crossing it (kept: 8 px).
        let (w, h) = (4, 130);
        let mut labels = vec![1u32; w * h];
        labels[63 * w + 1] = 5;
        labels[64 * w + 1] = 5;
        for y in 62..66 {
            labels[y * w + 3] = 7;
            labels[y * w + 2] = 7;
        }
        clean_specks(&mut labels, w, h, 1, 4, 0);
        assert_eq!(labels[63 * w + 1], 1);
        assert_eq!(labels[64 * w + 1], 1);
        assert_eq!(labels.iter().filter(|&&l| l == 7).count(), 8);
    }

    #[test]
    fn bands_follow_lighting() {
        // One surface, lighting increasing left to right.
        let (w, h) = (8, 2);
        let surface = vec![1u32; w * h];
        let depth = vec![10.0f32; w * h];
        let light: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                let v = ((i % w) * 30) as u8;
                [v, v, v, 255]
            })
            .collect();
        let (b, levels) = shade_bands(&surface, &depth, 0.1, &light, w, h, 0, 2);
        assert_eq!(&b[..w], &[0, 0, 0, 0, 1, 1, 1, 1]);
        // Means of 0,30,60,90 and 120..210, as lighting factors (× 2 / 255).
        assert!((levels[0] - 45.0 * 2.0 / 255.0).abs() < 1e-4);
        assert!((levels[1] - 165.0 * 2.0 / 255.0).abs() < 1e-4);
    }
}
