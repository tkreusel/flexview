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
