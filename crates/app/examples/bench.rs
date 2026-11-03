//! Renderer benchmark (roadmap M1): N tiled designs of ~1000 residues.
//!
//! ```text
//! cargo run --release -p flexview --example bench -- [models] [width] [height]
//! ```
//! Builds a ~1000-residue structure from seven copies of 3fx2 (chains A–G),
//! opens it `models` times (default 100), runs `tile`, then renders frames
//! headless at the given size (default 1920×1080, 4× MSAA) while rotating
//! the models independently, as when dragging after `tile`. Each frame is
//! timed until the GPU has finished it.

use std::time::Instant;

use flexview_cmd::{Session, run};
use flexview_core::glam::{Affine3A, Quat, Vec3};
use flexview_core::{AtomRecord, Structure, StructureBuilder};
use flexview_gfx::Renderer;

fn design() -> Structure {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/3fx2.pdb");
    let src = flexview_io::read_path(std::path::Path::new(path))
        .expect("testdata/3fx2.pdb")
        .structure;
    let mut b = StructureBuilder::new("design.pdb");
    for (k, chain) in ["A", "B", "C", "D", "E", "F", "G"].iter().enumerate() {
        let shift = Vec3::new(0.0, 0.0, 45.0 * k as f32);
        for r in 0..src.residues.len() {
            if !src.residues.kind[r].is_polymer() {
                continue;
            }
            for a in src.residues.atoms(r) {
                b.add_atom(AtomRecord {
                    chain_id: chain,
                    residue_name: src.residues.name[r].as_str(),
                    residue_number: src.residues.number[r],
                    insertion: src.residues.insertion[r],
                    atom_name: src.atoms.name[a].as_str(),
                    element: src.atoms.element[a],
                    coord: src.atoms.coord[a] + shift,
                    bfactor: src.atoms.bfactor[a],
                    occupancy: 1.0,
                    hetero: false,
                });
            }
            let ss = src.residues.ss[r];
            if ss != flexview_core::SecStruct::Coil {
                let n = src.residues.number[r];
                b.add_ss_range(ss, chain, n, n);
            }
        }
    }
    b.finish()
}

fn time_frames(r: &mut Renderer, s: &mut Session, width: u32, height: u32, label: &str) {
    for _ in 0..5 {
        r.render(&s.scene, [width, height], 1.0, None);
        r.wait_idle();
    }
    let frames = 120;
    let mut times = Vec::with_capacity(frames);
    let q = Quat::from_rotation_y(0.02);
    for _ in 0..frames {
        // Independent rotation, like dragging after `tile`.
        let updates: Vec<_> = s
            .scene
            .models()
            .iter()
            .filter_map(|m| {
                let c = m.bounds()?.center;
                let about = Affine3A::from_translation(c)
                    * Affine3A::from_quat(q)
                    * Affine3A::from_translation(-c);
                Some((m.id, about * m.position))
            })
            .collect();
        let t = Instant::now();
        for (id, pos) in updates {
            s.scene.set_position(id, pos);
        }
        r.render(&s.scene, [width, height], 1.0, None);
        r.wait_idle();
        times.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(f64::total_cmp);
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    println!(
        "{label}: {frames} frames at {width}x{height}: mean {mean:.2} ms, median {:.2} ms, p95 {:.2} ms",
        times[frames / 2],
        times[frames * 95 / 100]
    );
}

fn main() {
    let mut args = std::env::args()
        .skip(1)
        .map(|a| a.parse::<u32>().expect("number"));
    let models = args.next().unwrap_or(100);
    let width = args.next().unwrap_or(1920);
    let height = args.next().unwrap_or(1080);

    let st = design();
    println!(
        "design: {} residues, {} atoms; {models} models",
        st.residues.len(),
        st.atoms.len()
    );
    let mut s = Session::new();
    for _ in 0..models {
        s.scene.add(st.clone());
    }
    s.scene.camera.aspect = width as f32 / height as f32;
    run(&mut s, "tile; color bfactor palette alphafold").expect("tile");

    // Secondary structure: DSSP over all models (parallel), compared with
    // building one design from atoms (parsing excluded).
    let t = Instant::now();
    run(&mut s, "dssp").expect("dssp");
    let dssp_ms = t.elapsed().as_secs_f64() * 1000.0;
    let t = Instant::now();
    let rebuilt = design();
    let build_ms = t.elapsed().as_secs_f64() * 1000.0;
    let t = Instant::now();
    let one = flexview_core::dssp::compute(&rebuilt, &Default::default());
    let one_ms = t.elapsed().as_secs_f64() * 1000.0;
    println!(
        "DSSP: {dssp_ms:.1} ms for {models} models in parallel; one design {one_ms:.2} ms ({} helices, {} strands) vs {build_ms:.1} ms to build it",
        one.helices, one.strands
    );

    let mut r = Renderer::headless().expect("GPU");
    println!("adapter: {}", r.adapter_info());
    let t = Instant::now();
    r.render(&s.scene, [width, height], 1.0, None);
    r.wait_idle();
    let stats = r.stats();
    println!(
        "first frame (builds all buffers): {:.0} ms (buffer build {:.0} ms); {} triangles, {} atoms drawn",
        t.elapsed().as_secs_f64() * 1000.0,
        stats.rebuild_ms,
        stats.triangles,
        stats.atoms
    );

    for (label, setup) in [
        ("default", ""),
        ("no ambient occlusion", "lighting multiShadow 0"),
        ("no occlusion, no silhouettes", "graphics silhouettes false"),
        ("nothing drawn (post pass only)", "hide cartoons"),
    ] {
        if !setup.is_empty() {
            run(&mut s, setup).expect("setup");
        }
        time_frames(&mut r, &mut s, width, height, label);
    }
    run(
        &mut s,
        "graphics silhouettes true; lighting multiShadow 64; cartoon",
    )
    .expect("restore");
    r.render(&s.scene, [width, height], 1.0, None);
    r.wait_idle();

    // Recoloring rebuilds instances and residue colors, not ribbon meshes.
    run(&mut s, "color bychain").expect("color");
    let t = Instant::now();
    r.render(&s.scene, [width, height], 1.0, None);
    r.wait_idle();
    println!(
        "frame after recoloring all models: {:.1} ms (buffer update {:.1} ms)",
        t.elapsed().as_secs_f64() * 1000.0,
        r.stats().rebuild_ms
    );
}
