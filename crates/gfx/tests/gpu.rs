//! End-to-end GPU tests with a headless device. They pass trivially (with
//! a note) on machines without a usable GPU adapter.

use flexview_core::{ModelId, Scene};
use flexview_gfx::{HitKind, Renderer};

fn renderer() -> Option<Renderer> {
    match Renderer::headless() {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("skipping GPU test: {e}");
            None
        }
    }
}

fn scene() -> Scene {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/3fx2.pdb");
    let st = flexview_io::read_path(std::path::Path::new(path))
        .unwrap()
        .structure;
    let mut scene = Scene::new();
    scene.add(st);
    scene.camera.aspect = 4.0 / 3.0;
    scene.view_all();
    scene
}

fn pick(r: &mut Renderer, scene: &Scene, px: [u32; 2]) -> Option<flexview_gfx::Hit> {
    r.render(scene, [400, 300], 1.0, Some(px));
    for _ in 0..100 {
        r.wait_idle();
        if let Some((at, hit)) = r.poll_pick() {
            assert_eq!(at, px);
            return hit;
        }
    }
    panic!("pick result never arrived");
}

#[test]
fn picks_ribbon_and_background() {
    let Some(mut r) = renderer() else { return };
    let scene = scene();
    // Scan the middle row for a ribbon hit; the corner is background.
    let hit = (100..300)
        .step_by(4)
        .find_map(|x| pick(&mut r, &scene, [x, 150]))
        .expect("something under the middle row");
    assert_eq!(hit.model, ModelId::new(1));
    assert!(matches!(
        hit.kind,
        HitKind::Residue | HitKind::Atom | HitKind::Bond
    ));
    assert_eq!(pick(&mut r, &scene, [1, 1]), None);
}

#[test]
fn image_has_background_and_content() {
    let Some(mut r) = renderer() else { return };
    let mut scene = scene();
    scene.graphics.background = [255, 255, 255, 255];
    let px = r.render_image(&scene, 160, 120, 2).unwrap();
    assert_eq!(px.len(), 160 * 120 * 4);
    assert_eq!(&px[..4], &[255, 255, 255, 255]);
    let non_white = px.chunks(4).filter(|p| p[..3] != [255, 255, 255]).count();
    assert!(non_white > 500, "{non_white}");
}

/// Every lighting preset renders, including the shadow pass of `full`
/// (its pipelines are built on first use), with a map in mesh style and
/// one as a transparent surface so every pipeline is exercised.
#[test]
fn every_lighting_preset_renders() {
    use flexview_core::gaussian::{GaussianParams, gaussian_grid};
    use flexview_core::volume::VolumeStyle;
    use flexview_core::{Lighting, LightingPreset};
    let Some(mut r) = renderer() else { return };
    let mut scene = scene();
    let st = &scene.models()[0].structure;
    let weights = vec![6.0; st.atoms.len()];
    let grid = gaussian_grid(
        &st.atoms.coord,
        &weights,
        &GaussianParams::for_resolution(6.0),
    );
    let mesh = scene.add_volume("mesh", grid.clone());
    scene
        .get_mut(mesh)
        .unwrap()
        .volume
        .as_mut()
        .unwrap()
        .display
        .style = VolumeStyle::Mesh;
    let glass = scene.add_volume("glass", grid);
    // Pseudobonds (dashed, with a distance label) between two atoms.
    let first = scene.models()[0].id;
    scene.set_pseudobonds(flexview_core::PseudobondGroup {
        name: "distances".into(),
        color: [255, 215, 0, 255],
        radius: 0.1,
        dashes: 9,
        show_distance: true,
        bonds: vec![((first, 0), (first, 40))],
    });
    scene
        .get_mut(glass)
        .unwrap()
        .volume
        .as_mut()
        .unwrap()
        .display
        .color[3] = 100;
    for p in [
        LightingPreset::Default,
        LightingPreset::Full,
        LightingPreset::Simple,
        LightingPreset::Soft,
        LightingPreset::Flat,
        LightingPreset::Toon,
    ] {
        scene.graphics.lighting = Lighting::preset(p);
        let px = r.render_image(&scene, 96, 72, 1).unwrap();
        assert_eq!(px.len(), 96 * 72 * 4, "{p:?}");
    }
}
