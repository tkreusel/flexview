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
    /// Render the scene as an SVG document.
    pub fn render_svg(&mut self, scene: &Scene, o: &SvgOptions) -> Result<SvgDocument, GfxError> {
        let (w, h) = (o.width, o.height);
        let max = self.device().limits().max_texture_dimension_2d;
        if w == 0 || h == 0 || w > max || h > max {
            return Err(GfxError::Size(w, h));
        }
        let mut s = o.trace_scale.clamp(1, 8);
        while s > 1
            && (w * s > max || h * s > max || (w * s) as u64 * (h * s) as u64 > MAX_TRACE_PIXELS)
        {
            s -= 1;
        }
        let bands = match o.style {
            SvgStyle::Banded => o.bands.clamp(1, 8),
            _ => 1,
        };
        let t0 = std::time::Instant::now();
        let images = self.render_trace(scene, [w * s, h * s], s as f32, bands > 1)?;
        timing("render + read back", t0);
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
        Ok(build(scene, &images, s, bands, o, raster.as_deref()))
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

/// Shade bands from the lighting-only image. Lighting is blurred over
/// radius `r` within each surface (`surface` ids; no blurring across depth
/// jumps), which smooths ambient-occlusion noise, then split into `bands`
/// equal steps between the 2nd and 98th percentile. Returns the band per
/// pixel and the mean lighting factor of each band (1 = full display color).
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
    // The lighting pass draws surfaces at 0.5, so a factor f shows as f / 2.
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
    // Percentiles from a sample (every 7th surface pixel is plenty).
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
    let span = (hi - lo).max(1e-3);
    let band: Vec<u8> = smooth
        .par_iter()
        .map(|v| (((v - lo) / span * bands as f32).floor()).clamp(0.0, bands as f32 - 1.0) as u8)
        .collect();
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
    // Empty bands get the middle of their range.
    let levels = sums
        .iter()
        .enumerate()
        .map(|(b, &(sum, n))| {
            if n > 0 {
                (sum / n as f64) as f32
            } else {
                lo + span * (b as f32 + 0.5) / bands as f32
            }
        })
        .collect();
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

/// Per label: how much it shows through the depth cue (1 = not faded),
/// from its mean view depth, with the viewer's linear ramp; and the fog
/// color. Parallel over pixel chunks.
fn label_fade(
    labels: &[u32],
    depth: &[f32],
    [start, end]: [f32; 2],
    count: usize,
    fog: [f32; 3],
) -> (Vec<f32>, [u8; 3]) {
    let sums = labels
        .par_chunks(1 << 16)
        .zip(depth.par_chunks(1 << 16))
        .map(|(ls, ds)| {
            let mut acc = vec![(0f64, 0u32); count];
            for (&l, &d) in ls.iter().zip(ds) {
                if l != 0 && (l as usize) < count {
                    acc[l as usize].0 += d as f64;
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
        );
    let span = (end - start).max(1e-4);
    let dims = sums
        .iter()
        .map(|&(sum, n)| {
            if n == 0 {
                1.0
            } else {
                ((end - (sum / n as f64) as f32) / span).clamp(0.0, 1.0)
            }
        })
        .collect();
    let fog = fog.map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8);
    (dims, fog)
}

/// `color` faded toward the fog color for `label`, if depth cue is on.
fn faded(fade: &Option<(Vec<f32>, [u8; 3])>, label: u32, color: [u8; 3]) -> [u8; 3] {
    match fade {
        Some((dims, fog)) => {
            let t = dims.get(label as usize).copied().unwrap_or(1.0);
            std::array::from_fn(|i| {
                (fog[i] as f32 + (color[i] as f32 - fog[i] as f32) * t).round() as u8
            })
        }
        None => color,
    }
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

fn build(
    scene: &Scene,
    img: &TraceImages,
    s: u32,
    bands: u32,
    o: &SvgOptions,
    raster_png: Option<&[u8]>,
) -> SvgDocument {
    let style = o.style;
    let [tw, th] = [img.size[0] as usize, img.size[1] as usize];
    let t = std::time::Instant::now();
    let (obj, objs) = objects(&img.ids, &img.slots);
    timing("objects", t);
    let t = std::time::Instant::now();
    let g = &scene.graphics;
    let jump = g.silhouette_depth_jump * (img.far - img.near);
    let (band, levels) = match (&img.light, bands > 1) {
        (Some(light), true) => {
            // A model's ribbon is one surface; atoms and bonds are their own.
            let surface: Vec<u32> = obj
                .par_iter()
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
                .collect();
            let (b, l) = shade_bands(
                &surface,
                &img.depth,
                jump,
                light,
                tw,
                th,
                2 * s as usize,
                bands,
            );
            (Some(b), l)
        }
        _ => (None, vec![1.0]),
    };
    timing("shade bands", t);
    let mut labels: Vec<u32> = obj
        .par_iter()
        .enumerate()
        .map(|(i, &o)| match o {
            0 => 0,
            o => (o - 1) * bands + band.as_ref().map_or(0, |b| b[i] as u32) + 1,
        })
        .collect();
    let speck = (s * s).max(4) as usize;
    let band_speck = if bands > 1 { (4 * s * s) as usize } else { 0 };
    let t = std::time::Instant::now();
    clean_specks(&mut labels, tw, th, bands, speck, band_speck);
    timing("specks", t);

    let object_of = |l: u32| {
        if l == 0 || l == OUTSIDE {
            0
        } else {
            (l - 1) / bands + 1
        }
    };
    // Depth cue: each label fades toward the fog color by its mean depth.
    let fade = img.depth_cue.map(|(range, fog)| {
        label_fade(
            &labels,
            &img.depth,
            range,
            objs.len() * bands as usize + 1,
            fog,
        )
    });
    let silhouettes = g.silhouettes;
    let depth = &img.depth;
    let labels_ref = &labels;
    let outline = move |a: Option<usize>, b: Option<usize>| {
        let (Some(a), Some(b)) = (a, b) else {
            return false;
        };
        let (oa, ob) = (object_of(labels_ref[a]), object_of(labels_ref[b]));
        silhouettes && oa != ob && (oa == 0 || ob == 0 || (depth[a] - depth[b]).abs() > jump)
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
            width: tw,
            height: th,
            data: &labels,
        },
        outline,
        fit,
    );
    timing("trace", t);
    let t_doc = std::time::Instant::now();

    // Region fill colors: display color times the band's lighting level.
    let mut colors: Vec<[u8; 3]> = vec![[0; 3]; objs.len() * bands as usize + 1];
    for (k, o) in objs.iter().enumerate() {
        let Some(m) = scene.get(o.model) else {
            continue;
        };
        let base = object_color(m, o.kind, o.index);
        for (b, level) in levels.iter().enumerate() {
            colors[k * bands as usize + b + 1] =
                base.map(|c| (c as f32 * level).round().clamp(0.0, 255.0) as u8);
        }
    }

    let order: HashMap<ModelId, usize> = scene
        .models()
        .iter()
        .enumerate()
        .map(|(i, m)| (m.id, i))
        .collect();
    // (model order, residue, kind rank, index, label, region index)
    let mut entries: Vec<(usize, u32, u8, u32, u32, usize)> = Vec::new();
    for (ri, (label, _)) in tr.regions.iter().enumerate() {
        if *label == 0 {
            continue;
        }
        let o = objs[((label - 1) / bands) as usize];
        let Some(m) = scene.get(o.model) else {
            continue;
        };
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
        let mo = order.get(&o.model).copied().unwrap_or(usize::MAX);
        entries.push((mo, residue, rank, o.index, *label, ri));
    }
    entries.sort_unstable();

    let [w, h] = [o.width, o.height];
    let inv = 1.0 / s as f32;
    let mut out = String::with_capacity(1 << 20);
    let mut paths = 0usize;
    let mut d = String::new();
    let _ = write!(
        out,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
         width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">\n\
         <!-- flexview SVG export: style {}, {} shade band(s), traced at {s}x -->\n",
        match style {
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
            hex(rgb(g.background))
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
        // Path data for every region, in parallel (the bulk of the text).
        let path_data: Vec<String> = entries
            .par_iter()
            .map(|e| {
                let mut d = String::new();
                for lp in &tr.regions[e.5].1 {
                    path::region_loop(&mut d, &tr, lp, inv);
                }
                d
            })
            .collect();
        for (k, &(mo, residue, rank, _, label, _)) in entries.iter().enumerate() {
            let d = &path_data[k];
            let m = &models[mo];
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
                if !d.is_empty() {
                    let c = hex(faded(&fade, label, colors[label as usize]));
                    let _ = writeln!(out, "<path fill=\"{c}\" stroke=\"{c}\" d=\"{d}\"/>");
                    paths += 1;
                }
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
            if d.is_empty() {
                continue;
            }
            let c = hex(faded(&fade, label, colors[label as usize]));
            let _ = writeln!(out, "<path fill=\"{c}\" stroke=\"{c}\" d=\"{d}\"/>");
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
    }

    // Transparent surfaces: their own planar map over the opaque one, one
    // label per (model, color), filled with the surface's opacity.
    if let (Some(ov), None) = (&img.overlay, raster_png) {
        let mean_level = levels.iter().sum::<f32>() / levels.len().max(1) as f32;
        let (ov_obj, ov_objs) = objects(ov, &img.slots);
        let mut keys: HashMap<(u16, [u8; 3]), u32> = HashMap::new();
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
                    (None, Some(s)) => 1.0 - s.transparency,
                    _ => 1.0,
                };
                *keys.entry((o.slot, c)).or_insert_with(|| {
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
        let ov_fade = match (img.depth_cue, &img.overlay_depth) {
            (Some((range, fog)), Some(depth)) => {
                Some(label_fade(&ov_labels, depth, range, fills.len() + 1, fog))
            }
            _ => None,
        };
        let ov_tr = trace(
            &Labels {
                width: tw,
                height: th,
                data: &ov_labels,
            },
            |_, _| false,
            |_, _| edge_fit,
        );
        let mut body = String::new();
        for (label, loops) in &ov_tr.regions {
            if *label == 0 || *label == OUTSIDE {
                continue;
            }
            let (_, c, alpha) = fills[*label as usize - 1];
            d.clear();
            for lp in loops {
                path::region_loop(&mut d, &ov_tr, lp, inv);
            }
            if d.is_empty() {
                continue;
            }
            let c = c.map(|v| (v as f32 * mean_level).round().clamp(0.0, 255.0) as u8);
            let c = hex(faded(&ov_fade, *label, c));
            let _ = writeln!(
                body,
                "<path fill=\"{c}\" fill-opacity=\"{alpha:.2}\" d=\"{d}\"/>"
            );
            paths += 1;
        }
        if !body.is_empty() {
            out.push_str("<g id=\"transparent-surfaces\">\n");
            out.push_str(&body);
            out.push_str("</g>\n");
        }
    }

    // Silhouettes, one path per model (owned by the nearer side).
    let mut by_model: Vec<(usize, ModelId, String)> = Vec::new();
    // Outline crumbs shorter than ~1.5 output px are noise from tiny depth
    // steps (e.g. inside small, distant helices).
    let min_len = (1.5 * s as f32) as usize;
    for c in tr
        .chains
        .iter()
        .filter(|c| c.outline && c.points.len() > min_len)
    {
        let (a, b) = c.first_sides(tw, th);
        let side = |p: Option<usize>| p.filter(|&i| object_of(labels[i]) != 0);
        let owner = match (side(a), side(b)) {
            (Some(a), Some(b)) => {
                if img.depth[a] <= img.depth[b] {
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
        let k = match by_model.iter().position(|e| e.0 == mo) {
            Some(k) => k,
            None => {
                by_model.push((mo, o.model, String::new()));
                by_model.len() - 1
            }
        };
        path::chain(&mut by_model[k].2, c, inv);
    }
    if !by_model.is_empty() {
        by_model.sort_by_key(|e| e.0);
        let _ = writeln!(
            out,
            "<g id=\"outlines\" fill=\"none\" stroke=\"{}\" stroke-width=\"{}\" \
             stroke-linecap=\"round\" stroke-linejoin=\"round\">",
            hex(rgb(g.silhouette_color)),
            g.silhouette_width,
        );
        for (_, id, d) in &by_model {
            let _ = writeln!(out, "<path id=\"outline-model-{}\" d=\"{d}\"/>", tag(*id));
            paths += 1;
        }
        out.push_str("</g>\n");
    }
    timing("document", t_doc);
    let text = labels_svg(scene, o.width, o.height, img.near, img.far);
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
            notes: if img.meshes > 0 {
                vec![format!(
                    "{} mesh-style map{} not exported (use style surface)",
                    img.meshes,
                    if img.meshes == 1 { "" } else { "s" }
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
