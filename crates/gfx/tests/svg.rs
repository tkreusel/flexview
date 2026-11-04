//! SVG export round trip: render the SVG back with resvg and compare it to
//! the PNG render of the same view. Skips without a GPU adapter.

use flexview_core::Scene;
use flexview_gfx::{Renderer, SvgOptions, SvgStyle};

const W: u32 = 400;
const H: u32 = 300;

fn renderer() -> Option<Renderer> {
    match Renderer::headless() {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("skipping GPU test: {e}");
            None
        }
    }
}

/// 3fx2 on white, without silhouettes and depth cue (neither is a fill
/// color, so the two images can be compared pixel by pixel).
fn scene() -> Scene {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/3fx2.pdb");
    let st = flexview_io::read_path(std::path::Path::new(path))
        .unwrap()
        .structure;
    let mut scene = Scene::new();
    scene.add(st);
    scene.camera.aspect = W as f32 / H as f32;
    scene.view_all();
    scene.graphics.background = [255, 255, 255, 255];
    scene.graphics.silhouettes = false;
    scene.graphics.lighting.depth_cue = false;
    scene
}

fn rasterize(svg: &str) -> Vec<u8> {
    let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default()).unwrap();
    assert_eq!(tree.size().width(), W as f32);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(W, H).unwrap();
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    pixmap.data().to_vec()
}

fn is_background(p: &[u8]) -> bool {
    p[0] > 245 && p[1] > 245 && p[2] > 245
}

fn options(style: SvgStyle) -> SvgOptions {
    SvgOptions {
        width: W,
        height: H,
        trace_scale: 3,
        bands: 3,
        style,
        supersample: 3,
        transparent_background: false,
    }
}

#[test]
fn svg_matches_the_render() {
    let Some(mut r) = renderer() else { return };
    let scene = scene();
    let png = r.render_image(&scene, W, H, 3).unwrap();
    let doc = r.render_svg(&scene, &options(SvgStyle::Banded)).unwrap();
    assert!(doc.summary.paths > 100, "{} paths", doc.summary.paths);
    for id in ["id=\"model-1\"", "id=\"m1-A\"", "id=\"m1-A-50\""] {
        assert!(doc.text.contains(id), "missing {id}");
    }
    let svg = rasterize(&doc.text);

    // Same shape: a covered pixel in one image has a covered pixel within
    // one pixel in the other (edges may shift by antialiasing and the seam
    // strokes; thin coils are only ~3 px wide at this size).
    let covered =
        |img: &[u8]| -> Vec<bool> { img.chunks_exact(4).map(|p| !is_background(p)).collect() };
    let (ca, cb) = (covered(&png), covered(&svg));
    let near = |c: &[bool], x: i32, y: i32| {
        (-1..=1).any(|dy| {
            (-1..=1).any(|dx| {
                let (nx, ny) = (x + dx, y + dy);
                nx >= 0
                    && ny >= 0
                    && nx < W as i32
                    && ny < H as i32
                    && c[(ny * W as i32 + nx) as usize]
            })
        })
    };
    let (mut missing, mut total) = (0u32, 0u32);
    for y in 0..H as i32 {
        for x in 0..W as i32 {
            let i = (y * W as i32 + x) as usize;
            for (a, b) in [(&ca, &cb), (&cb, &ca)] {
                if a[i] {
                    total += 1;
                    missing += !near(b, x, y) as u32;
                }
            }
        }
    }
    let miss = missing as f32 / total as f32;
    assert!(
        miss < 0.01,
        "{:.1}% of covered pixels unmatched",
        miss * 100.0
    );
    let mut diff = 0u64;
    for (a, b) in png.chunks_exact(4).zip(svg.chunks_exact(4)) {
        diff += (0..3).map(|k| a[k].abs_diff(b[k]) as u64).sum::<u64>();
    }
    // Similar colors: banding loses gradients and specular highlights,
    // so allow a small mean difference (0-255 scale, per channel; ~2 now).
    let mean = diff as f32 / (W * H * 3) as f32;
    eprintln!(
        "unmatched {:.2}%, mean color difference {mean:.1}",
        miss * 100.0
    );
    assert!(mean < 6.0, "mean color difference {mean}");
}

#[test]
fn flat_and_raster_styles() {
    let Some(mut r) = renderer() else { return };
    let mut scene = scene();
    scene.graphics.silhouettes = true;
    let flat = r.render_svg(&scene, &options(SvgStyle::Flat)).unwrap();
    assert!(flat.text.contains("id=\"outlines\""));
    assert!(flat.text.contains("id=\"background\""));
    rasterize(&flat.text);
    let clear = r
        .render_svg(
            &scene,
            &SvgOptions {
                transparent_background: true,
                ..options(SvgStyle::Flat)
            },
        )
        .unwrap();
    assert!(!clear.text.contains("id=\"background\""));
    // Corners show the page: fully transparent.
    let pixels = rasterize(&clear.text);
    assert_eq!(pixels[3], 0);
    let raster = r.render_svg(&scene, &options(SvgStyle::Raster)).unwrap();
    assert!(raster.text.contains("data:image/png;base64,"));
    // Only the outlines are vector paths.
    assert_eq!(raster.summary.paths, 1);
    rasterize(&raster.text);
}

/// Mean brightness of all fill colors in an SVG (0..255).
fn mean_fill(svg: &str) -> f32 {
    let fills: Vec<f32> = svg
        .split("fill=\"#")
        .skip(1)
        .filter_map(|s| {
            let h = s.get(..6)?;
            let v = u32::from_str_radix(h, 16).ok()?;
            Some(((v >> 16 & 255) + (v >> 8 & 255) + (v & 255)) as f32 / 3.0)
        })
        .collect();
    fills.iter().sum::<f32>() / fills.len().max(1) as f32
}

#[test]
fn maps_surfaces_labels_and_depth_cue() {
    use flexview_core::gaussian::{GaussianParams, gaussian_grid};
    use flexview_core::volume::VolumeStyle;
    use flexview_core::{Label, LabelTarget, ModelId};
    let Some(mut r) = renderer() else { return };
    let mut scene = scene();
    let st = &scene.models()[0].structure;
    let weights = vec![6.0; st.atoms.len()];
    let grid = gaussian_grid(
        &st.atoms.coord,
        &weights,
        &GaussianParams::for_resolution(6.0),
    );
    let map = scene.add_volume("map", grid);
    {
        let m = scene.get_mut(ModelId::new(1)).unwrap();
        m.structure.display.labels.push(Label {
            target: LabelTarget::Residue(10),
            text: "A&B".into(),
            color: None,
            size: 18.0,
        });
    }
    let set = |scene: &mut Scene, color: [u8; 4], style: VolumeStyle| {
        let v = scene.get_mut(map).unwrap().volume.as_mut().unwrap();
        v.display.color = color;
        v.display.style = style;
    };

    // Transparent map: a layer of its own with its opacity.
    set(&mut scene, [100, 149, 237, 128], VolumeStyle::Surface);
    let doc = r.render_svg(&scene, &options(SvgStyle::Banded)).unwrap();
    assert!(doc.text.contains("id=\"transparent-surfaces\""));
    assert!(doc.text.contains("fill-opacity=\"0.50\""));
    assert!(doc.text.contains(">A&amp;B</text>"), "label as <text>");
    rasterize(&doc.text);

    // Opaque map: its own group, filled in its color (blue dominant).
    set(&mut scene, [100, 149, 237, 255], VolumeStyle::Surface);
    let doc = r.render_svg(&scene, &options(SvgStyle::Flat)).unwrap();
    assert!(doc.text.contains("id=\"m2-map\""));
    assert!(doc.text.contains("fill=\"#6495ed\""));

    // Mesh style is reported, not drawn.
    set(&mut scene, [100, 149, 237, 255], VolumeStyle::Mesh);
    let doc = r.render_svg(&scene, &options(SvgStyle::Flat)).unwrap();
    assert!(!doc.text.contains("m2-map"));
    assert!(doc.summary.notes.iter().any(|n| n.contains("mesh-style")));

    // Depth cue fades fills toward the (white) background.
    scene.get_mut(map).unwrap().shown = false;
    let plain = r.render_svg(&scene, &options(SvgStyle::Flat)).unwrap();
    scene.graphics.lighting.depth_cue = true;
    let cued = r.render_svg(&scene, &options(SvgStyle::Flat)).unwrap();
    let (a, b) = (mean_fill(&plain.text), mean_fill(&cued.text));
    assert!(b > a + 1.0, "depth cue should lighten fills: {a} → {b}");
}

/// Fraction of covered pixels in one image without a covered pixel within
/// one pixel in the other (both ways), for `w`×`h` RGBA images.
fn coverage_mismatch(a: &[u8], b: &[u8], w: i32, h: i32) -> f32 {
    let cov =
        |img: &[u8]| -> Vec<bool> { img.chunks_exact(4).map(|p| !is_background(p)).collect() };
    let (ca, cb) = (cov(a), cov(b));
    let near = |c: &[bool], x: i32, y: i32| {
        (-1..=1).any(|dy| {
            (-1..=1).any(|dx| {
                let (nx, ny) = (x + dx, y + dy);
                nx >= 0 && ny >= 0 && nx < w && ny < h && c[(ny * w + nx) as usize]
            })
        })
    };
    let (mut missing, mut total) = (0u32, 0u32);
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize;
            for (p, q) in [(&ca, &cb), (&cb, &ca)] {
                if p[i] {
                    total += 1;
                    missing += !near(q, x, y) as u32;
                }
            }
        }
    }
    missing as f32 / total.max(1) as f32
}

#[test]
fn tiled_trace_matches_the_render() {
    let Some(mut r) = renderer() else { return };
    let (w, h) = (800u32, 600u32);
    let mut scene = scene();
    scene.camera.aspect = w as f32 / h as f32;
    scene.view_all();
    // 8× would be 30 M trace pixels: traced in tiles at full scale.
    let o = SvgOptions {
        width: w,
        height: h,
        trace_scale: 8,
        ..options(SvgStyle::Banded)
    };
    let doc = r.render_svg(&scene, &o).unwrap();
    assert_eq!(doc.summary.trace_scale, 8, "not lowered");
    // One group per residue even though residues span tiles.
    assert_eq!(doc.text.matches("id=\"m1-A-50\"").count(), 1);
    assert!(!doc.text.contains("m1-A-50_2"));
    let png = r.render_image(&scene, w, h, 3).unwrap();
    let tree = resvg::usvg::Tree::from_str(&doc.text, &resvg::usvg::Options::default()).unwrap();
    let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h).unwrap();
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    let miss = coverage_mismatch(&png, pixmap.data(), w as i32, h as i32);
    assert!(
        miss < 0.01,
        "{:.2}% of covered pixels unmatched",
        miss * 100.0
    );
}
