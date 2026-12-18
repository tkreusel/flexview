//! The core design-review workflow, driven purely through commands:
//! open many files → matchmaker → tile → color bfactor.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use flexview_cmd::{Effect, ImageRequest, ImageSaver, Session, run};
use flexview_core::glam::{Affine3A, Quat, Vec3};
use flexview_core::{ModelId, Palette, SecStruct};

fn testdata() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata")
}

fn session() -> Session {
    let mut s = Session::new();
    s.cwd = testdata();
    // Not the user's preferences (e.g. their `set imageDir`).
    s.settings = Default::default();
    s
}

/// Copies of 1a0m.pdb named design_1, design_2, design_10 in a temp dir.
fn design_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("flexview-test-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for n in [10, 2, 1] {
        std::fs::copy(
            testdata().join("1a0m.pdb"),
            dir.join(format!("design_{n}.pdb")),
        )
        .unwrap();
    }
    dir
}

#[test]
fn open_glob_in_natural_order() {
    let dir = design_dir("glob");
    let mut s = session();
    run(
        &mut s,
        &format!("cd \"{}\"; open design_*.pdb", dir.display()),
    )
    .unwrap();
    let names: Vec<_> = s
        .scene
        .models()
        .iter()
        .map(|m| m.structure.name.clone())
        .collect();
    assert_eq!(names, ["design_1.pdb", "design_2.pdb", "design_10.pdb"]);
    assert_eq!(
        s.scene.ids(),
        [ModelId::new(1), ModelId::new(2), ModelId::new(3)]
    );
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn matchmaker_undoes_a_displacement() {
    let mut s = session();
    run(&mut s, "open 1a0m.pdb 1a0m.cif").unwrap();
    let moved = Affine3A::from_rotation_translation(
        Quat::from_rotation_y(1.2) * Quat::from_rotation_x(-0.4),
        Vec3::new(30.0, -5.0, 8.0),
    );
    s.scene.set_position(ModelId::new(2), moved);
    run(&mut s, "matchmaker #2 to #1").unwrap();
    let log = s.log.text();
    assert!(log.contains("RMSD between"), "{log}");
    assert!(log.contains("is 0.000 angstroms"), "{log}");
    let m1 = s.scene.get(ModelId::new(1)).unwrap();
    let m2 = s.scene.get(ModelId::new(2)).unwrap();
    for a in [0, 50, 200] {
        assert!(m1.scene_coord(a).distance(m2.scene_coord(a)) < 1e-2);
    }
}

#[test]
fn align_pairs_atoms_in_order() {
    let mut s = session();
    run(&mut s, "open 1a0m.pdb 1a0m.cif").unwrap();
    let moved =
        Affine3A::from_rotation_translation(Quat::from_rotation_z(0.8), Vec3::new(5.0, 9.0, -3.0));
    s.scene.set_position(ModelId::new(2), moved);
    run(&mut s, "align #2@CA toAtoms #1@CA").unwrap();
    assert!(
        s.log
            .text()
            .contains("RMSD between 32 atom pairs is 0.000 angstroms"),
        "{}",
        s.log.text()
    );
    let (m1, m2) = (
        s.scene.get(ModelId::new(1)).unwrap(),
        s.scene.get(ModelId::new(2)).unwrap(),
    );
    assert!(m1.scene_coord(10).distance(m2.scene_coord(10)) < 1e-2);
    // Pruning: one chain against itself plus a displaced copy pairs badly.
    run(&mut s, "align #2/A@CA toAtoms #1/A@CA cutoffDistance 2").unwrap();
    assert!(s.log.text().contains("pruned atom pairs"));
    assert!(run(&mut s, "align #2@CA toAtoms #1@CB").is_err()); // counts differ
    assert!(run(&mut s, "align #2@CA #1@CA").is_err()); // missing toAtoms
}

#[test]
fn matchmaker_chain_restriction_and_errors() {
    let mut s = session();
    run(&mut s, "open 1a0m.pdb 1a0m.cif").unwrap();
    run(&mut s, "mm #2/B to #1/A").unwrap();
    assert!(
        s.log
            .text()
            .contains("chain A (#1) with 1a0m.cif, chain B (#2)"),
        "{}",
        s.log.text()
    );
    assert!(run(&mut s, "matchmaker #2 to #1-2").is_err()); // two references
    assert!(run(&mut s, "matchmaker #2 #1").is_err()); // missing "to"
}

#[test]
fn matchmaker_secondary_structure_options() {
    let mut s = session();
    run(&mut s, "open 3fx2.pdb 3fx2.pdb").unwrap();
    // Default mixes in secondary structure: scores are fractional.
    run(&mut s, "mm #2 to #1").unwrap();
    let ss_score: f32 = score_from_log(&s);
    run(&mut s, "mm #2 to #1 ssFraction false").unwrap();
    let seq_score = score_from_log(&s);
    assert_ne!(ss_score, seq_score);
    run(
        &mut s,
        "mm #2 to #1 ssFraction 0.5 gapOpenHelix 20 gapOpenStrand 20 gapOpenOther 5",
    )
    .unwrap();
    assert!(s.log.text().contains("RMSD between"));
    assert!(run(&mut s, "mm #2 to #1 ssFraction 2").is_err());
    assert!(run(&mut s, "mm #2 to #1 ssFraction maybe").is_err());
}

/// The last "sequence alignment score = X" in the log.
fn score_from_log(s: &Session) -> f32 {
    let text = s.log.text();
    let tail = text.rsplit("sequence alignment score = ").next().unwrap();
    tail.split_whitespace().next().unwrap().parse().unwrap()
}

#[test]
fn tile_places_models_on_a_grid() {
    let mut s = session();
    run(&mut s, "open 1a0m.pdb 1a0m.pdb 1a0m.pdb 1a0m.pdb; tile").unwrap();
    assert!(s.scene.independent_rotation);
    let c: Vec<Vec3> = s
        .scene
        .models()
        .iter()
        .map(|m| m.bounds().unwrap().center)
        .collect();
    let (right, up) = (s.scene.camera.right(), s.scene.camera.up());
    // 2 columns: #2 right of #1, #3 below #1, #4 diagonal.
    assert!((c[1] - c[0]).dot(right) > 1.0 && (c[1] - c[0]).dot(up).abs() < 1e-3);
    assert!((c[2] - c[0]).dot(up) < -1.0 && (c[2] - c[0]).dot(right).abs() < 1e-3);
    assert!((c[3] - c[1]).dot(up) < -1.0);
    // Everything fits in view afterwards.
    let b = s.scene.bounds(None).unwrap();
    assert!((s.scene.camera.center - b.center).length() < 1e-3);
}

#[test]
fn color_bfactor_with_palette() {
    let mut s = session();
    run(
        &mut s,
        "open 1a0m.pdb; color bfactor palette 0,red:100,blue",
    )
    .unwrap();
    let m = s.scene.get(ModelId::new(1)).unwrap();
    let st = &m.structure;
    let stops = Palette::parse("0,red:100,blue").unwrap().stops((0.0, 1.0));
    for a in [0, 10, 100] {
        assert_eq!(
            st.display.atom_color[a],
            Palette::map(&stops, st.atoms.bfactor[a])
        );
    }
    let avg = st.residue_bfactors();
    assert_eq!(st.display.ribbon_color[3], Palette::map(&stops, avg[3]));
    assert!(s.log.text().contains("atom bfactor range"));

    run(&mut s, "color bfactor #1/A palette alphafold").unwrap();
    assert!(run(&mut s, "color bfactor palette nosuch").is_err());
}

#[test]
fn display_and_selection_commands() {
    let mut s = session();
    run(&mut s, "open 1a0m.pdb").unwrap();
    run(
        &mut s,
        "show :5-7 atoms; style :5-7 sphere; hide #1 cartoons",
    )
    .unwrap();
    let st = &s.scene.get(ModelId::new(1)).unwrap().structure;
    assert!(st.display.ribbon_shown.iter().all(|&b| !b));
    let r5 = (0..st.residues.len())
        .find(|&r| st.residues.number[r] == 5)
        .unwrap();
    let a = st.residues.atoms(r5).start;
    assert!(st.display.atom_shown[a]);

    run(&mut s, "select /A & backbone").unwrap();
    assert!(s.log.text().contains("selected"));
    let n = s.scene.selection.atom_count();
    assert!(n > 0);
    run(&mut s, "select add /B@CA; ~select /A").unwrap();
    assert!(s.scene.selection.atom_count() < n + 20);
    run(&mut s, "color sel red; select clear").unwrap();
    assert!(s.scene.selection.is_empty());
}

/// Records `save` requests instead of rendering.
struct Recorder(Rc<RefCell<Vec<(PathBuf, ImageRequest)>>>);

impl ImageSaver for Recorder {
    fn save_image(
        &mut self,
        _scene: &flexview_core::Scene,
        path: &Path,
        req: &ImageRequest,
    ) -> Result<(), String> {
        self.0.borrow_mut().push((path.to_path_buf(), req.clone()));
        Ok(())
    }
}

#[test]
fn dssp_recomputes_secondary_structure() {
    let mut s = session();
    run(&mut s, "open 3fx2.pdb 1a0m.pdb").unwrap();
    let before = s.scene.models()[0].revision;
    assert!(s.scene.models()[0].structure.ss_from_file);
    run(&mut s, "dssp #1 report true").unwrap();
    let m = &s.scene.models()[0];
    assert!(m.revision > before, "ribbons must rebuild");
    assert!(!m.structure.ss_from_file);
    assert!(s.log.text().contains("#1: "));
    assert!(s.log.text().contains("helices"));
    // Stricter H-bond cutoff never finds more helix residues.
    let count = |s: &Session| {
        s.scene.models()[0]
            .structure
            .residues
            .ss
            .iter()
            .filter(|&&x| x == SecStruct::Helix)
            .count()
    };
    let normal = count(&s);
    run(&mut s, "dssp #1 energyCutoff -2.5 minHelixLen 5").unwrap();
    assert!(count(&s) <= normal);
    run(&mut s, "dssp").unwrap();
    assert!(run(&mut s, "dssp #9").is_err());
    assert!(run(&mut s, "dssp minHelixLen x").is_err());
}

#[test]
fn element_and_attribute_specifiers() {
    let mut s = session();
    run(&mut s, "open 3fx2.pdb").unwrap();
    let st = &s.scene.models()[0].structure;
    let high_b = st.atoms.bfactor.iter().filter(|&&b| b > 30.0).count();
    let oxygens = (0..st.atoms.len())
        .filter(|&a| st.atoms.element[a] == flexview_core::Element::O)
        .count();
    let helix_atoms = (0..st.atoms.len())
        .filter(|&a| st.residues.ss[st.atoms.residue[a] as usize] == SecStruct::Helix)
        .count();
    run(&mut s, "select @@bfactor>30").unwrap();
    assert_eq!(s.scene.selection.atom_count(), high_b);
    run(&mut s, "select O").unwrap();
    assert_eq!(s.scene.selection.atom_count(), oxygens);
    run(&mut s, "select @@element=o").unwrap(); // attribute values ignore case
    assert_eq!(s.scene.selection.atom_count(), oxygens);
    run(&mut s, "select ::ss_type=1").unwrap();
    assert_eq!(s.scene.selection.atom_count(), helix_atoms);
    run(&mut s, "select #1/A:1-10@@name=CA").unwrap();
    assert_eq!(s.scene.selection.atom_count(), 9); // 3fx2 starts at residue 2
    run(&mut s, "color O red; select clear").unwrap();

    // Explicit hydrogens: `hide H` hides them (polar ones are shown at first).
    let dir = std::env::temp_dir().join(format!("flexview-h-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("ala.pdb"),
        "ATOM      1  N   ALA A   1       0.000   1.400   0.000  1.00  0.00           N
ATOM      2  CA  ALA A   1       0.000   0.000   0.000  1.00  0.00           C
ATOM      3  C   ALA A   1       1.500   0.000   0.000  1.00  0.00           C
ATOM      4  O   ALA A   1       2.100   1.000   0.000  1.00  0.00           O
ATOM      5  CB  ALA A   1      -0.700  -0.700   1.200  1.00  0.00           C
ATOM      6  H   ALA A   1      -0.900   1.800   0.000  1.00  0.00           H
ATOM      7  HA  ALA A   1      -0.400  -0.500  -0.900  1.00  0.00           H
END
",
    )
    .unwrap();
    s.cwd = dir.clone();
    run(&mut s, "close; open ala.pdb; show").unwrap();
    let shown_h = |s: &Session| {
        let st = &s.scene.models()[0].structure;
        (0..st.atoms.len())
            .filter(|&a| st.atoms.element[a].is_hydrogen() && st.display.atom_shown[a])
            .count()
    };
    assert_eq!(shown_h(&s), 2);
    run(&mut s, "hide H").unwrap();
    assert_eq!(shown_h(&s), 0);
    // Hydrogens are bonded to their heavy atom (template residue).
    let st = &s.scene.models()[0].structure;
    assert!(st.bonds.contains(&[0, 5]) && st.bonds.contains(&[1, 6]));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn nmr_ensemble_opens_as_submodels() {
    let mut s = session();
    run(&mut s, "open 3fx2.pdb 1l2y.pdb.gz").unwrap();
    let ids = s.scene.ids();
    assert_eq!(ids.len(), 39);
    assert_eq!(ids[1], ModelId::sub(2, 1));
    assert_eq!(ids[38], ModelId::sub(2, 38));
    assert!(
        s.log.text().contains("as #2.1-38 (38 models)"),
        "{}",
        s.log.text()
    );

    // Submodel specifiers.
    let atoms_per_model = s
        .scene
        .get(ModelId::sub(2, 1))
        .unwrap()
        .structure
        .atoms
        .len();
    run(&mut s, "select #2.3").unwrap();
    assert_eq!(s.scene.selection.atom_count(), atoms_per_model);
    run(&mut s, "select #2.1-3,10").unwrap();
    assert_eq!(s.scene.selection.models().len(), 4);
    run(&mut s, "select #2").unwrap();
    assert_eq!(s.scene.selection.models().len(), 38);
    run(&mut s, "select #1,2.1").unwrap();
    assert_eq!(s.scene.selection.models().len(), 1); // #1 has no submodel 1
    run(&mut s, "select clear; hide #2 models; show #2.5 models").unwrap();
    let shown: Vec<ModelId> = s
        .scene
        .models()
        .iter()
        .filter(|m| m.shown)
        .map(|m| m.id)
        .collect();
    assert_eq!(shown, vec![ModelId::new(1), ModelId::sub(2, 5)]);

    // Superpose the ensemble on its first model; close one submodel.
    run(&mut s, "show #2 models; mm #2.2-38 to #2.1").unwrap();
    assert!(s.log.text().contains("Superposed 37 models on #2.1"));
    run(&mut s, "close #2.7").unwrap();
    assert_eq!(s.scene.ids().len(), 38);
    assert!(s.scene.get(ModelId::sub(2, 7)).is_none());
    // A new model takes the next free top-level number.
    run(&mut s, "open 1a0m.pdb").unwrap();
    assert_eq!(s.scene.ids().last(), Some(&ModelId::new(3)));
}

#[test]
fn open_by_id_uses_the_cache() {
    use std::io::Write;
    let mut s = session();
    let cache = std::env::temp_dir().join(format!("flexview-fetch-{}", std::process::id()));
    std::fs::create_dir_all(cache.join("pdb")).unwrap();
    let mut enc = flate2::write::GzEncoder::new(
        std::fs::File::create(cache.join("pdb").join("9rsa.cif.gz")).unwrap(),
        flate2::Compression::fast(),
    );
    enc.write_all(&std::fs::read(testdata().join("9rsa.cif")).unwrap())
        .unwrap();
    enc.finish().unwrap();
    s.fetch_cache = cache.clone();
    run(&mut s, "open 9rsa pdb:9RSA").unwrap();
    let names: Vec<&str> = s
        .scene
        .models()
        .iter()
        .map(|m| m.structure.name.as_str())
        .collect();
    assert_eq!(names, vec!["9rsa", "9rsa"]);
    assert!(!s.log.text().contains("Fetched")); // cache hit, no download
    // A real file of that name wins over the database ID.
    assert!(run(&mut s, "open notanid:1abc").is_err());
    std::fs::remove_dir_all(&cache).ok();
}

#[test]
fn labels_on_residues_and_atoms() {
    use flexview_core::LabelTarget;
    let mut s = session();
    run(&mut s, "open 3fx2.pdb").unwrap();
    run(
        &mut s,
        "label :10-12; label :11@CA atoms; label :12 text 'site' color red size 30",
    )
    .unwrap();
    let labels = |s: &Session| s.scene.models()[0].structure.display.labels.clone();
    let l = labels(&s);
    assert_eq!(l.len(), 4); // residues 10, 11, 12 (relabelled) + one atom
    let st = &s.scene.models()[0].structure;
    let r10 = (0..st.residues.len())
        .find(|&r| st.residues.number[r] == 10)
        .unwrap();
    assert!(
        l.iter()
            .any(|x| x.target == LabelTarget::Residue(r10 as u32) && x.text == "SER 10")
    );
    assert!(
        l.iter()
            .any(|x| matches!(x.target, LabelTarget::Atom(_)) && x.text == "CA")
    );
    let site = l.iter().find(|x| x.text == "site").unwrap();
    assert_eq!((site.color, site.size), (Some([255, 0, 0, 255]), 30.0));
    run(&mut s, "~label :11 atoms").unwrap();
    assert_eq!(labels(&s).len(), 3);
    run(&mut s, "label delete :10").unwrap();
    assert_eq!(labels(&s).len(), 2);
    run(&mut s, "~label").unwrap();
    assert!(labels(&s).is_empty());
    assert!(run(&mut s, "label :10 size 0").is_err());
    assert!(run(&mut s, "label :10 color nope").is_err());
}

#[test]
fn flipping_and_metrics() {
    let mut s = session();
    run(&mut s, "open 1a0m.pdb 1a0m.cif 3fx2.pdb").unwrap();
    let shown = |s: &Session| -> Vec<u32> {
        s.scene
            .models()
            .iter()
            .filter(|m| m.shown)
            .map(|m| m.id.top)
            .collect()
    };
    run(&mut s, "mseries next").unwrap(); // all shown: start at the first
    assert_eq!(shown(&s), vec![1]);
    run(&mut s, "mseries next; mseries next").unwrap();
    assert_eq!(shown(&s), vec![3]);
    run(&mut s, "mseries next").unwrap(); // wraps around
    assert_eq!(shown(&s), vec![1]);
    run(&mut s, "mseries previous").unwrap();
    assert_eq!(shown(&s), vec![3]);
    assert!(s.log.text().contains("Showing #3 3fx2.pdb (3 of 3)"));
    // Played series: pauseFrames frames per model, then done.
    run(&mut s, "mseries #1-2 pauseFrames 3; wait 4").unwrap();
    assert_eq!(shown(&s), vec![2, 3]);
    run(&mut s, "wait").unwrap();
    assert!(s.scene.motions.is_empty());

    run(&mut s, "show models; mm #2 to #1; info models").unwrap();
    let log = s.log.text();
    assert!(log.contains("#2 1a0m.cif: 32 residues, pLDDT"), "{log}");
    assert!(log.contains("RMSD to #1 0.000"), "{log}");
    assert!(log.contains("#3 3fx2.pdb: 147 residues"), "{log}");
    assert!(run(&mut s, "mseries #1 step 0").is_err());
}

#[test]
fn aliases_and_presets() {
    let mut s = session();
    run(&mut s, "open 1a0m.pdb").unwrap();
    // A multi-command alias keeps its semicolons; $1 / $* arguments.
    run(&mut s, "alias rc color $1 $2; select $1").unwrap();
    assert!(s.aliases["rc"].contains("; select $1"));
    run(&mut s, "rc /A red").unwrap();
    let st = &s.scene.models()[0].structure;
    let a = st.residues.atoms(0).start;
    assert_eq!(st.display.atom_color[a], [255, 0, 0, 255]);
    assert!(s.scene.selection.atom_count() > 0);
    run(&mut s, "alias both rc $*").unwrap(); // alias of an alias
    run(&mut s, "alias").unwrap();
    run(&mut s, "both /B blue").unwrap();
    assert!(s.log.text().contains("both: rc $*"));
    assert!(run(&mut s, "rc /A").is_err()); // missing $2
    run(&mut s, "alias loop loop").unwrap();
    assert!(
        run(&mut s, "loop")
            .unwrap_err()
            .to_string()
            .contains("nested")
    );
    run(&mut s, "alias delete loop; alias delete all").unwrap();
    assert!(s.aliases.is_empty());

    // Built-in presets by unique part of the name, user presets from files.
    run(&mut s, "preset journal").unwrap();
    assert!(s.scene.graphics.silhouettes && s.scene.graphics.background == [255, 255, 255, 255]);
    run(&mut s, "preset flat illustration").unwrap();
    assert_eq!(s.scene.graphics.lighting.toon_bands, 3);
    assert!(!s.scene.graphics.lighting.ambient_occlusion);
    run(&mut s, "preset interface complex").unwrap();
    assert!(s.scene.graphics.lighting.shadows);
    assert!(s.scene.graphics.silhouettes);
    run(&mut s, "preset journal").unwrap(); // back: surfaces hidden again
    run(&mut s, "preset sticks").unwrap();
    assert!(
        !s.scene.models()[0]
            .structure
            .display
            .ribbon_shown
            .iter()
            .any(|&r| r)
    );
    assert!(run(&mut s, "preset i").is_err()); // ambiguous (illustration, interactive, ...)
    assert!(run(&mut s, "preset nope").is_err());
    let home = std::env::temp_dir().join(format!("flexview-home-{}", std::process::id()));
    std::fs::create_dir_all(home.join("presets")).unwrap();
    std::fs::write(
        home.join("presets").join("Mine.cxc"),
        "set bgColor gray
",
    )
    .unwrap();
    s.config_dir = home.clone();
    run(&mut s, "preset mine; preset list").unwrap();
    assert_eq!(s.scene.graphics.background, [128, 128, 128, 255]);
    assert!(s.log.text().contains("Mine (user)"));
    std::fs::remove_dir_all(&home).ok();
}

#[test]
fn turn_rotates_the_view() {
    let mut s = session();
    let cam = s.scene.camera;
    // A point in front of the center (toward the viewer) ...
    let front = cam.center + cam.rotation.inverse() * Vec3::Z;
    run(&mut s, "turn y 90").unwrap();
    // ... ends up on the right side of the screen, like ChimeraX `turn y 90`.
    let v = s.scene.camera.view_matrix().transform_point3(front);
    let c = s.scene.camera.view_matrix().transform_point3(cam.center);
    assert!((v - c - Vec3::X).length() < 1e-4, "{:?}", v - c);
    run(&mut s, "turn; turn x -45; turn 1,1,0 30").unwrap();
    assert!(run(&mut s, "turn y ninety").is_err());
    assert!(run(&mut s, "turn y 90 extra").is_err());
}

#[test]
fn motions_over_frames() {
    let mut s = session();
    run(&mut s, "open 1a0m.pdb 1a0m.pdb").unwrap();
    let rot = |s: &Session| s.scene.camera.rotation;
    // 2° per frame for 45 frames, run by `wait`: same as turning 90 once.
    let start = rot(&s);
    run(&mut s, "turn y 2 45").unwrap();
    assert_eq!(rot(&s), start, "nothing happens until frames run");
    run(&mut s, "wait").unwrap();
    let mut once = s.scene.camera;
    once.rotation = start;
    once.rotate(Vec3::Y, 90f32.to_radians());
    assert!(rot(&s).angle_between(once.rotation) < 1e-3);
    // Moving one model leaves the other and the camera alone.
    let cam = s.scene.camera;
    run(&mut s, "move x 3 10 models #2; wait 10").unwrap();
    assert_eq!(s.scene.camera, cam);
    let shift = Vec3::from(s.scene.get(ModelId::new(2)).unwrap().position.translation);
    assert!((shift.length() - 30.0).abs() < 1e-3, "{shift}");
    assert_eq!(
        s.scene.get(ModelId::new(1)).unwrap().position,
        Affine3A::IDENTITY
    );
    // Roll runs until stop.
    run(&mut s, "roll; wait 5").unwrap();
    assert_eq!(s.scene.motions.len(), 1);
    run(&mut s, "stop").unwrap();
    assert!(s.scene.motions.is_empty());
    // Turning models about their own center keeps that center fixed.
    let c = s
        .scene
        .get(ModelId::new(1))
        .unwrap()
        .bounds()
        .unwrap()
        .center;
    run(&mut s, "turn x 40 models #1 center #1").unwrap();
    let c2 = s
        .scene
        .get(ModelId::new(1))
        .unwrap()
        .bounds()
        .unwrap()
        .center;
    assert!(c.distance(c2) < 1e-3);
    run(&mut s, "turn z 10 center 1,2,3").unwrap();
    assert!(run(&mut s, "move").is_err());
    assert!(run(&mut s, "turn y 1 2.5").is_err());
}

#[test]
fn graphics_settings() {
    let mut s = session();
    run(&mut s, "set bgColor white; graphics silhouettes false").unwrap();
    assert_eq!(s.scene.graphics.background, [255, 255, 255, 255]);
    assert!(!s.scene.graphics.silhouettes);
    run(
        &mut s,
        "graphics silhouettes true width 2 color red depthJump 0.05",
    )
    .unwrap();
    let g = s.scene.graphics;
    assert!(g.silhouettes);
    assert_eq!(g.silhouette_width, 2.0);
    assert_eq!(g.silhouette_color, [255, 0, 0, 255]);
    assert_eq!(g.silhouette_depth_jump, 0.05);
    run(&mut s, "graphics silhouettes; lighting depthCue false").unwrap();
    assert!(s.log.text().contains("Silhouettes: true"));
    assert!(!s.scene.graphics.lighting.depth_cue);
    assert!(run(&mut s, "set bgColor notacolor").is_err());
    assert!(run(&mut s, "set").is_err());
    assert!(run(&mut s, "graphics silhouettes width -1").is_err());

    // Lighting presets keep the depth-cue setting; keywords adjust them.
    run(&mut s, "lighting simple").unwrap();
    let l = s.scene.graphics.lighting;
    assert!(!l.ambient_occlusion && !l.depth_cue);
    assert_eq!(l.key_intensity, 1.0);
    run(&mut s, "lighting soft intensity 0.2 multiShadow 64").unwrap();
    let l = s.scene.graphics.lighting;
    assert!(l.ambient_occlusion);
    assert_eq!((l.key_intensity, l.ambient_intensity), (0.2, 1.5));
    run(&mut s, "lighting full").unwrap();
    assert!(s.scene.graphics.lighting.shadows);
    run(&mut s, "lighting shadows false").unwrap();
    assert!(!s.scene.graphics.lighting.shadows);
    run(&mut s, "lighting multiShadow 0; lighting").unwrap();
    assert!(!s.scene.graphics.lighting.ambient_occlusion);
    assert!(s.log.text().contains("ambient occlusion false"));
    assert!(run(&mut s, "lighting fillIntensity -1").is_err());
    assert!(run(&mut s, "lighting bogus").is_err());

    run(
        &mut s,
        "graphics quality antialias 1 renderScale 0.5 ribbonDivisions 6",
    )
    .unwrap();
    let q = s.scene.graphics.quality;
    assert_eq!(
        (q.antialias, q.render_scale, q.ribbon_divisions),
        (1, 0.5, Some(6))
    );
    run(
        &mut s,
        "graphics quality ribbonDivisions auto; graphics quality",
    )
    .unwrap();
    assert!(s.log.text().contains("ribbon divisions auto"));
    assert!(run(&mut s, "graphics quality antialias 2").is_err());
    assert!(run(&mut s, "graphics quality renderScale 3").is_err());

    run(&mut s, "material shiny").unwrap();
    assert_eq!(s.scene.graphics.material.specular, 1.0);
    run(&mut s, "material dull exponent 10; material").unwrap();
    let m = s.scene.graphics.material;
    assert_eq!((m.specular, m.exponent), (0.0, 10.0));
    assert!(s.log.text().contains("Specular reflectivity 0"));
    assert!(run(&mut s, "material exponent 0").is_err());
}

#[test]
fn errors_and_effects() {
    let mut s = session();
    assert!(run(&mut s, "frobnicate").is_err());
    assert!(run(&mut s, "open nosuchfile.pdb").is_err());
    assert!(run(&mut s, "open 1a0m.pdb; color #1 notacolor").is_err());
    // No renderer installed: save fails cleanly.
    assert!(run(&mut s, "save out.png").is_err());
    let saved = Rc::new(RefCell::new(Vec::new()));
    s.image_saver = Some(Box::new(Recorder(saved.clone())));
    run(&mut s, "save out.png supersample 2 width 640; exit").unwrap();
    let (path, req) = saved.borrow()[0].clone();
    assert!(path.ends_with("out.png"));
    assert_eq!(
        req,
        ImageRequest {
            width: Some(640),
            height: None,
            supersample: 2
        }
    );
    assert!(run(&mut s, "save out.jpg").is_err());
    assert!(run(&mut s, "save out.png width 0").is_err());
    assert_eq!(s.effects[0], Effect::Quit);
    run(&mut s, "close; help; help tile").unwrap();
    assert!(s.scene.is_empty());
}

#[test]
fn cxc_scripts_run_commands() {
    let dir = design_dir("cxc");
    std::fs::write(
        dir.join("review.cxc"),
        "# comment\nopen design_*.pdb\nmm #2-3 to #1\ntile\n",
    )
    .unwrap();
    let mut s = session();
    s.cwd = dir.clone();
    run(&mut s, "open review.cxc").unwrap();
    assert_eq!(s.scene.models().len(), 3);
    assert!(s.log.text().contains("Superposed 2 models") || s.log.text().contains("RMSD"));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn session_round_trip() {
    let dir = design_dir("session");
    let mut s = session();
    s.cwd = dir.clone();
    run(
        &mut s,
        "open design_1.pdb design_2.pdb design_10.pdb; close #2; mm #3 to #1; \
         color #1 red; hide #3 models; show #1:10-12; style #1:10 sphere; label #1:11; \
         cartoon hide #1:1-3; set bgColor white; lighting full; alias zz view #1; turn y 40",
    )
    .unwrap();
    struct Snap {
        ids: Vec<ModelId>,
        shown: Vec<bool>,
        positions: Vec<Affine3A>,
        colors: Vec<[u8; 4]>,
        atom_shown: Vec<bool>,
        ribbon: Vec<bool>,
        labels: usize,
        rmsd: Option<(ModelId, f32)>,
        rotation: Quat,
    }
    let snap = |s: &Session| {
        let ms = s.scene.models();
        Snap {
            ids: ms.iter().map(|m| m.id).collect(),
            shown: ms.iter().map(|m| m.shown).collect(),
            positions: ms.iter().map(|m| m.position).collect(),
            colors: ms[0].structure.display.atom_color.clone(),
            atom_shown: ms[0].structure.display.atom_shown.clone(),
            ribbon: ms[0].structure.display.ribbon_shown.clone(),
            labels: ms[0].structure.display.labels.len(),
            rmsd: ms[1].rmsd,
            rotation: s.scene.camera.rotation,
        }
    };
    let before = snap(&s);
    run(&mut s, "save state.fvs").unwrap();
    run(
        &mut s,
        "close; alias delete all; set bgColor black; lighting default",
    )
    .unwrap();
    assert!(s.scene.is_empty());

    // Move the folder: models are found relative to the session file.
    let moved = dir.with_extension("moved");
    let _ = std::fs::remove_dir_all(&moved);
    std::fs::rename(&dir, &moved).unwrap();
    s.cwd = moved.clone();
    run(&mut s, "open state.fvs").unwrap();
    let after = snap(&s);
    assert_eq!(after.ids, vec![ModelId::new(1), ModelId::new(3)]);
    assert_eq!(after.ids, before.ids);
    assert_eq!(after.shown, before.shown);
    assert_eq!(after.positions, before.positions);
    assert_eq!(after.colors, before.colors);
    assert_eq!(after.atom_shown, before.atom_shown);
    assert_eq!(after.ribbon, before.ribbon);
    assert_eq!(after.labels, before.labels);
    assert!(after.labels > 0);
    assert_eq!(after.rmsd, before.rmsd);
    assert!(after.rotation.abs_diff_eq(before.rotation, 1e-6));
    assert_eq!(s.scene.graphics.background, [255, 255, 255, 255]);
    assert!(s.scene.graphics.lighting.shadows);
    assert!(s.aliases.contains_key("zz"));
    assert!(s.log.text().contains("Opened session"));
    // Newly opened models get a fresh number after the restored ones.
    run(&mut s, "open design_2.pdb").unwrap();
    assert_eq!(s.scene.ids().len(), 3);

    std::fs::write(moved.join("bad.fvs"), "{}").unwrap();
    assert!(run(&mut s, "open bad.fvs").is_err());
    let _ = std::fs::remove_dir_all(&moved);
}

#[test]
fn watch_opens_new_files() {
    use flexview_cmd::watch::poll;
    let dir = std::env::temp_dir().join(format!("flexview-watch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let pdb = testdata().join("1a0m.pdb");
    std::fs::copy(&pdb, dir.join("old.pdb")).unwrap();
    let mut s = session();
    run(&mut s, "open 1a0m.pdb").unwrap();
    run(&mut s, &format!("watch \"{}\" alignTo #1", dir.display())).unwrap();
    assert!(!poll(&mut s, true), "files already there are skipped");

    std::fs::copy(&pdb, dir.join("design_2.pdb")).unwrap();
    std::fs::write(dir.join("notes.txt"), "not a structure").unwrap();
    // First sighting: wait for the file to stop changing.
    assert!(!poll(&mut s, true));
    assert!(poll(&mut s, true));
    assert_eq!(s.scene.ids().len(), 2);
    let log = s.log.text();
    assert!(log.contains("Opened design_2.pdb as #2"), "{log}");
    assert!(
        s.scene.get(ModelId::new(2)).unwrap().rmsd.is_some(),
        "aligned to #1"
    );
    assert!(!poll(&mut s, true), "opened only once");

    run(&mut s, "watch stop").unwrap();
    std::fs::copy(&pdb, dir.join("design_3.pdb")).unwrap();
    poll(&mut s, true);
    poll(&mut s, true);
    assert_eq!(s.scene.ids().len(), 2);

    // existing true opens what is there; pattern filters by file name.
    run(
        &mut s,
        &format!("watch \"{}\" existing true pattern design_*", dir.display()),
    )
    .unwrap();
    assert!(poll(&mut s, true));
    assert_eq!(s.scene.ids().len(), 4);
    assert!(run(&mut s, "watch stop nowhere").is_err());
    assert!(run(&mut s, "watch no_such_folder").is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn info_sequence_prints_plain_or_fasta() {
    let mut s = session();
    run(&mut s, "open 1a0m.pdb; info sequence #1/A:1-4").unwrap();
    assert!(s.log.text().ends_with("GCCS"), "{}", s.log.text());
    run(&mut s, "log clear; info sequence #1:1-3,6").unwrap();
    let log = s.log.text();
    assert!(
        log.contains(">1a0m.pdb #1/A:1-3\nGCC\n>1a0m.pdb #1/A:6\nP\n>1a0m.pdb #1/B:1-3\nGCC"),
        "{log}"
    );
    assert!(run(&mut s, "info sequence #1@zz").is_err());
}

#[test]
fn alphafold_pae_finds_file_and_colors_domains() {
    let dir = std::env::temp_dir().join(format!("flexview-pae-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(testdata().join("1a0m.pdb"), dir.join("design.pdb")).unwrap();
    let mut s = session();
    s.cwd = dir.clone();
    run(&mut s, "open design.pdb").unwrap();
    assert!(run(&mut s, "alphafold pae #1").is_err(), "no PAE file yet");

    // Two confident chains, uncertain between them (ColabFold layout).
    let st = &s.scene.get(ModelId::new(1)).unwrap().structure;
    let chains: Vec<u32> = (0..st.residues.len())
        .filter(|&r| st.residues.kind[r].is_polymer())
        .map(|r| st.residues.chain[r])
        .collect();
    let n = chains.len();
    let rows: Vec<String> = (0..n)
        .map(|i| {
            let row: Vec<String> = (0..n)
                .map(|j| if chains[i] == chains[j] { "1.5" } else { "22" }.to_string())
                .collect();
            format!("[{}]", row.join(","))
        })
        .collect();
    std::fs::write(
        dir.join("design.json"),
        format!(
            "{{\"max_pae\": 31.75, \"pae\": [{}], \"ptm\": 0.8}}",
            rows.join(",")
        ),
    )
    .unwrap();

    s.effects.clear();
    run(&mut s, "alphafold pae #1").unwrap();
    assert!(
        s.log
            .text()
            .contains(&format!("Opened PAE design.json for #1 ({n}×{n})"))
    );
    // Interface scores from PAE, as model scores.
    let sc = &s.scene.get(ModelId::new(1)).unwrap().scores;
    assert_eq!(sc["ipae"], 22.0);
    assert_eq!(sc["ipae_min"], 22.0);
    assert!(sc["ipsae"] == 0.0, "no inter-chain PAE below 10");
    assert!(sc.contains_key("iplddt"));
    assert!(s.log.text().contains("Interface scores from PAE"));
    assert!(matches!(s.effects.as_slice(), [Effect::PaePlot(id)] if *id == ModelId::new(1)));

    s.effects.clear();
    run(&mut s, "alphafold pae #1 colorDomains true minSize 5").unwrap();
    assert!(s.effects.is_empty(), "colorDomains alone does not plot");
    assert!(
        s.log
            .text()
            .contains("#1: 2 PAE domains of at least 5 residues")
    );
    let st = &s.scene.get(ModelId::new(1)).unwrap().structure;
    let color_of_chain = |c: u32| {
        let r = (0..st.residues.len())
            .find(|&r| st.residues.chain[r] == c && st.residues.kind[r].is_polymer())
            .unwrap();
        st.display.ribbon_color[r]
    };
    assert_ne!(color_of_chain(0), color_of_chain(1));

    // Sessions keep the PAE.
    run(&mut s, "save pae.fvs; close; open pae.fvs").unwrap();
    assert!(s.scene.get(ModelId::new(1)).unwrap().pae.is_some());

    // A matrix of the wrong size is refused.
    std::fs::write(dir.join("small.json"), r#"{"pae": [[0, 1], [1, 0]]}"#).unwrap();
    let err = run(&mut s, "alphafold pae #1 file small.json").unwrap_err();
    assert!(
        err.to_string().contains("does not match PAE matrix size 2"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pwd_ls_cd() {
    let dir = design_dir("ls");
    std::fs::create_dir_all(dir.join("runs")).unwrap();
    std::fs::write(dir.join("notes.txt"), "x").unwrap();
    let mut s = session();
    run(
        &mut s,
        &format!("cd \"{}\"; log clear; pwd; ls", dir.display()),
    )
    .unwrap();
    let log = s.log.text();
    assert!(log.contains(&format!("Current working directory is: {}", dir.display())));
    assert!(log.contains("1 folder, 4 files (3 structures)"), "{log}");
    // Folders first, then natural order.
    let at = |name: &str| log.find(name).unwrap();
    assert!(at("runs/") < at("design_1.pdb"));
    assert!(at("design_2.pdb") < at("design_10.pdb"));
    run(&mut s, "log clear; ls design_*.pdb").unwrap();
    assert!(
        s.log
            .text()
            .contains("design_*.pdb: 0 folders, 3 files (3 structures)")
    );
    assert!(!s.log.text().contains("notes.txt"));
    // `cd ..` resolves the parent instead of keeping "..".
    run(&mut s, "cd runs; cd ..; log clear; pwd").unwrap();
    assert_eq!(s.cwd, dir);
    assert!(run(&mut s, "ls nowhere").is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn molecular_surfaces() {
    let dir = design_dir("surf");
    let mut s = session();
    s.cwd = dir.clone();
    run(&mut s, "open design_1.pdb; surface").unwrap();
    let surf = |s: &Session| {
        s.scene
            .get(ModelId::new(1))
            .unwrap()
            .surface
            .clone()
            .unwrap()
    };
    let x = surf(&s);
    // 1a0m has chains A and B: one surface per chain, merged.
    assert_eq!(x.chains, vec!["A".to_string(), "B".to_string()]);
    assert!(x.mesh.triangle_count() > 1000);
    assert_eq!(x.vertex_residue.len(), x.mesh.positions.len());
    let (vol, area) = x.mesh.volume_area();
    assert!(vol > 1000.0 && area > 500.0, "{vol} {area}");
    // Vertices are colored by the residue of their nearest atom.
    let st = &s.scene.get(ModelId::new(1)).unwrap().structure;
    assert!(
        x.vertex_residue
            .iter()
            .all(|&r| (r as usize) < st.residues.len())
    );

    run(&mut s, "transparency #1 40; ~surface #1").unwrap();
    assert!((surf(&s).transparency - 0.4).abs() < 1e-6);
    assert!(!surf(&s).shown);
    run(&mut s, "surface #1/A resolution 5").unwrap();
    assert_eq!(surf(&s).chains, vec!["A".to_string()]);
    assert_eq!(surf(&s).params.resolution, Some(5.0));
    assert!((surf(&s).transparency - 0.4).abs() < 1e-6, "kept");
    // Sessions recompute the surface with the same chains and options.
    run(&mut s, "save s.fvs; close; open s.fvs").unwrap();
    assert_eq!(surf(&s).chains, vec!["A".to_string()]);
    assert_eq!(surf(&s).params.resolution, Some(5.0));
    run(&mut s, "surface close #1").unwrap();
    assert!(s.scene.get(ModelId::new(1)).unwrap().surface.is_none());
    assert!(run(&mut s, "surface #1 gridSpacing 0").is_err());
    assert!(run(&mut s, "transparency #1 150").is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tile_keeps_maps_with_structures_and_untiles() {
    let mut s = session();
    run(&mut s, "open 1a0m.pdb 3fx2.pdb; molmap #1 5; mm #2 to #1").unwrap();
    let pos = |s: &Session, id: u32| s.scene.get(ModelId::new(id)).unwrap().position;
    let before: Vec<Affine3A> = (1..=3).map(|i| pos(&s, i)).collect();
    run(&mut s, "tile").unwrap();
    // The map (#3, made from #1) is one tile with #1: neither moved; #2 did.
    assert!(
        s.log.text().contains("Tiled 3 models in 2 columns"),
        "{}",
        s.log.text()
    );
    assert_eq!(pos(&s, 1), before[0]);
    assert_eq!(pos(&s, 3), before[2]);
    assert_ne!(pos(&s, 2), before[1]);
    // Independent rotation turns the map with its structure.
    s.scene.rotate_independently(Quat::from_rotation_y(0.7));
    assert!(pos(&s, 1).abs_diff_eq(pos(&s, 3) * before[2].inverse() * before[0], 1e-4));
    // Untile restores exact positions, superposition included.
    run(&mut s, "~tile").unwrap();
    for i in 1..=3 {
        assert!(pos(&s, i as u32).abs_diff_eq(before[i - 1], 1e-6), "#{i}");
    }
    assert!(s.scene.tiling.is_none() && !s.scene.independent_rotation);
    run(&mut s, "tile off").unwrap();
    assert!(s.log.text().contains("Models are not tiled"));
}

#[test]
fn image_dir_for_relative_image_paths() {
    let home = std::env::temp_dir().join(format!("flexview-imgdir-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let pictures = home.join("pictures");
    let saved = Rc::new(RefCell::new(Vec::new()));
    let mut s = session();
    s.config_dir = home.clone();
    s.image_saver = Some(Box::new(Recorder(saved.clone())));
    run(&mut s, "open 1a0m.pdb").unwrap();
    run(&mut s, &format!("set imageDir \"{}\"", pictures.display())).unwrap();
    // Relative image paths go there; subfolders are created.
    run(&mut s, "save project1/image1.png").unwrap();
    let path = saved.borrow().last().unwrap().0.clone();
    assert_eq!(path, pictures.join("project1/image1.png"));
    assert!(pictures.join("project1").is_dir());
    assert!(s.log.text().contains(&format!("Saved {}", path.display())));
    // Kept across runs.
    assert_eq!(
        flexview_cmd::settings::load(&home).image_dir,
        Some(pictures.clone())
    );
    // Absolute paths and non-images are unaffected.
    let abs = home.join("elsewhere.png");
    run(&mut s, &format!("save \"{}\"", abs.display())).unwrap();
    assert_eq!(saved.borrow().last().unwrap().0, abs);
    run(&mut s, "set imageDir none").unwrap();
    assert_eq!(flexview_cmd::settings::load(&home).image_dir, None);
    run(&mut s, "save x.png").unwrap();
    assert_eq!(saved.borrow().last().unwrap().0, testdata().join("x.png"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn for_loops() {
    let dir = design_dir("for");
    let mut s = session();
    s.cwd = dir.clone();
    run(&mut s, "open design_1.pdb design_2.pdb design_10.pdb").unwrap();
    // Body takes the rest of the line; {i} and arithmetic substituted.
    run(
        &mut s,
        "for i in 2-3: mm #{i} to #{i-1}; label #{i}:1 text m{i:03}",
    )
    .unwrap();
    let log = s.log.text();
    assert_eq!(log.matches("RMSD between").count(), 2, "{log}");
    let label = &s
        .scene
        .get(ModelId::new(3))
        .unwrap()
        .structure
        .display
        .labels[0];
    assert_eq!(label.text, "m003");
    // Models, nesting, words.
    run(
        &mut s,
        "log clear; for m in models: for c in red,blue: color #{m} {c}",
    )
    .unwrap();
    let st = &s.scene.get(ModelId::new(2)).unwrap().structure;
    assert_eq!(st.display.atom_color[0], [0, 0, 255, 255]);
    // Files, one at a time.
    run(&mut s, "close; for f in \"design_*.pdb\": open {f}").unwrap();
    assert_eq!(s.scene.ids().len(), 3);
    // Errors name the value.
    let err = run(&mut s, "for i in 1-9: show #{i} models").unwrap_err();
    assert!(err.to_string().starts_with("for i = 4:"), "{err}");
    assert!(run(&mut s, "for i 1-3: tile").is_err());
    assert!(run(&mut s, "for i in 1-3 tile").is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A 32³ map of a Gaussian blob (peak 1 at the center), 1.5 Å voxels.
fn blob_map(dir: &Path) -> PathBuf {
    use flexview_core::volume::Grid;
    let n = 32;
    let c = (n - 1) as f32 / 2.0;
    let data = (0..n * n * n)
        .map(|i| {
            let p = Vec3::new((i % n) as f32, ((i / n) % n) as f32, (i / (n * n)) as f32);
            (-(p - Vec3::splat(c)).length_squared() / 30.0).exp()
        })
        .collect();
    let grid = Grid::new([n; 3], data, Vec3::new(-5.0, 0.0, 0.0), Vec3::splat(1.5));
    let path = dir.join("blob.mrc");
    flexview_io::mrc::write_map(&path, &grid).unwrap();
    path
}

#[test]
fn density_maps() {
    let dir = design_dir("maps");
    blob_map(&dir);
    let mut s = session();
    s.cwd = dir.clone();
    run(&mut s, "open design_1.pdb blob.mrc").unwrap();
    let log = s.log.text();
    assert!(
        log.contains("Opened blob.mrc as #2, grid size 32,32,32, pixel 1.5, shown at level"),
        "{log}"
    );
    assert!(log.contains("step 1, values float32"));
    let map = |s: &Session| {
        s.scene
            .get(ModelId::new(2))
            .unwrap()
            .volume
            .clone()
            .unwrap()
    };
    assert_eq!(map(&s).display.color, [178, 178, 178, 255]);

    run(
        &mut s,
        "volume #2 level 0.5 style mesh step 2 transparency 0.5",
    )
    .unwrap();
    let v = map(&s);
    assert_eq!(v.display.level, 0.5);
    assert_eq!(v.display.style, flexview_core::volume::VolumeStyle::Mesh);
    assert_eq!((v.display.step, v.display.color[3]), (2, 128));
    run(&mut s, "volume #2 sdLevel 2").unwrap();
    let v = map(&s);
    assert!((v.display.level - (v.stats.mean + 2.0 * v.stats.sd)).abs() < 1e-6);

    // Model-level specs reach the map; atom-level ones do not.
    run(&mut s, "color #2 red").unwrap();
    assert_eq!(map(&s).display.color, [255, 0, 0, 128]);
    run(&mut s, "color protein blue; hide #2 models").unwrap();
    assert_eq!(map(&s).display.color[..3], [255, 0, 0]);
    assert!(!s.scene.get(ModelId::new(2)).unwrap().shown);
    run(
        &mut s,
        "volume #2 show; view #2; log clear; measure mapstats #2; volume #2",
    )
    .unwrap();
    let log = s.log.text();
    assert!(log.contains("blob.mrc #2, minimum"), "{log}");
    assert!(log.contains("maximum 0.975,"), "{log}");
    assert!(log.contains("blob.mrc #2, grid size 32,32,32"), "{log}");
    assert!(run(&mut s, "volume #1 level 1").is_err(), "#1 is not a map");
    assert!(run(&mut s, "volume #2 style dots").is_err());
    // Sessions keep the map and its display.
    run(
        &mut s,
        "volume #2 level 0.3 style mesh color tan; save m.fvs; close; open m.fvs",
    )
    .unwrap();
    let v = map(&s);
    assert_eq!(
        (v.display.level, v.display.style),
        (0.3, flexview_core::volume::VolumeStyle::Mesh)
    );
    assert_eq!(v.display.color[..3], [210, 180, 140]);
    assert_eq!(v.grid.size, [32, 32, 32]);
    // molmap: a map from atoms, at the level enclosing 95% of its mass.
    run(&mut s, "molmap #1 6").unwrap();
    assert!(
        s.log
            .text()
            .contains("Opened design_1.pdb map 6 as #3, grid size")
    );
    let mm = s
        .scene
        .get(ModelId::new(3))
        .unwrap()
        .volume
        .clone()
        .unwrap();
    assert!((mm.grid.step.x - 2.0).abs() < 1e-6);
    assert!(mm.display.level > 0.0 && mm.display.level < mm.stats.max);
    assert!(run(&mut s, "molmap #1 0").is_err());
    // Save the simulated map and read it back.
    run(&mut s, "save mm.mrc models #3; open mm.mrc").unwrap();
    let back = s
        .scene
        .get(ModelId::new(4))
        .unwrap()
        .volume
        .clone()
        .unwrap();
    assert_eq!(back.grid.size, mm.grid.size);
    assert!(
        run(&mut s, "save both.mrc").is_err(),
        "two maps need models"
    );
    run(&mut s, "close #2").unwrap();
    assert_eq!(
        s.scene.ids(),
        vec![ModelId::new(1), ModelId::new(3), ModelId::new(4)]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn zone_specifiers() {
    let mut s = session();
    run(&mut s, "open 3fx2.pdb 1a0m.pdb").unwrap();
    let count = |s: &mut Session, spec: &str| -> usize {
        run(s, &format!("select {spec}")).unwrap();
        s.scene.selection.atom_count()
    };
    // FMN (the ligand) and what surrounds it.
    let fmn = count(&mut s, "#1:FMN");
    assert!(fmn > 20);
    let atoms5 = count(&mut s, "#1:FMN @<5");
    let res5 = count(&mut s, "#1:FMN :<5");
    assert!(atoms5 > fmn, "the zone includes its own atoms and more");
    assert!(res5 > atoms5, "whole residues");
    assert!(count(&mut s, "#1:FMN @<3") < atoms5);
    // Beyond is the complement within the models.
    let all = count(&mut s, "#1");
    assert_eq!(count(&mut s, "#1 & (#1:FMN @>5)"), all - atoms5);
    // Zones reach other models (the two are far apart until superposed).
    assert_eq!(count(&mut s, "#2 & (#1:FMN #<5)"), 0);
    // A zone token ends the spec only where a keyword starts.
    run(&mut s, "color #1:FMN :<4 red target c").unwrap();
    assert!(
        run(&mut s, "select :<5").is_err(),
        "nothing to measure from"
    );
}

#[test]
fn measurements_contacts_and_hbonds() {
    let mut s = session();
    run(&mut s, "open 3fx2.pdb 1a0m.pdb").unwrap();
    let group = |s: &Session, name: &str| {
        s.scene
            .pseudobonds
            .iter()
            .find(|g| g.name == name)
            .map(|g| g.bonds.len())
    };
    // Distance, angle and torsion take atoms in the order written.
    run(&mut s, "distance #1:10@CA #1:60@CA").unwrap();
    assert!(
        s.log
            .text()
            .contains("Distance between #1/A SER 10 CA and #1/A TRP 60 CA: 10.721Å")
    );
    assert_eq!(group(&s, "distances"), Some(1));
    run(
        &mut s,
        "angle #1:10@N #1:10@CA #1:10@C; torsion #1:10@N #1:10@CA #1:10@C #1:11@N",
    )
    .unwrap();
    let log = s.log.text();
    assert!(log.contains("Angle between #1/A SER 10 N, #1/A SER 10 CA and #1/A SER 10 C: 111."));
    assert!(log.contains("Torsion angle for atoms #1/A SER 10 N"));
    assert!(run(&mut s, "distance #1@CA").is_err());
    // The flavin's phosphate sits on backbone NH of residues 10-15.
    run(
        &mut s,
        "hbonds #1:FMN restrict cross reveal true select true",
    )
    .unwrap();
    let n = group(&s, "hbonds").unwrap();
    assert!(n >= 15, "{n}");
    assert!(s.log.text().contains(&format!("{n} hydrogen bonds found")));
    assert!(s.scene.selection.atom_count() > n);
    // Contacts between the two chains of 1a0m; clashes are a subset.
    run(&mut s, "contacts #2/A restrict #2/B").unwrap();
    let c = group(&s, "contacts").unwrap();
    assert!(c > 10, "{c}");
    run(&mut s, "clashes #2/A restrict #2/B").unwrap();
    assert!(group(&s, "clashes").unwrap_or(0) < c);
    // Sessions keep the lines; ~ removes them; closing a model drops its.
    run(&mut s, "save pb.fvs; close; open pb.fvs").unwrap();
    assert_eq!(group(&s, "distances"), Some(1));
    assert_eq!(group(&s, "hbonds"), Some(n));
    run(&mut s, "~hbonds; ~distance").unwrap();
    assert_eq!(group(&s, "hbonds"), None);
    assert_eq!(group(&s, "distances"), None);
    run(&mut s, "close #2").unwrap();
    assert_eq!(group(&s, "contacts"), None);
    let _ = std::fs::remove_file(testdata().join("pb.fvs"));
}

#[test]
fn areas_and_interfaces() {
    let mut s = session();
    run(&mut s, "open 3fx2.pdb 1a0m.pdb").unwrap();
    run(&mut s, "measure sasa #1 & protein sum #1:10-15").unwrap();
    let log = s.log.text();
    assert!(
        log.contains("Solvent accessible area for #1 & protein (1102 atoms) = "),
        "{log}"
    );
    assert!(
        log.contains("Solvent accessible area for #1:10-15 ("),
        "{log}"
    );
    // The two chains of 1a0m bury about 230 A2: below the default cutoff.
    run(&mut s, "log clear; interfaces #2").unwrap();
    assert!(s.log.text().contains("0 buried areas"));
    run(&mut s, "interfaces #2 areaCutoff 100 select true").unwrap();
    let log = s.log.text();
    assert!(log.contains("1 buried areas: #2/A #2/B 2"), "{log}");
    assert!(s.scene.selection.atom_count() > 20);
    run(&mut s, "measure buriedarea #2/A withAtoms2 #2/B").unwrap();
    assert!(
        s.log
            .text()
            .contains("Buried area between #2/A and #2/B = 22")
    );
    // Across models: two copies of one chain side by side bury nothing.
    assert!(run(&mut s, "interfaces #2/A").is_err(), "one chain");
}

#[test]
fn surface_properties() {
    let mut s = session();
    run(&mut s, "open 3fx2.pdb").unwrap();
    // Makes the surface itself, then colors its vertices.
    run(&mut s, "coulombic #1 & protein").unwrap();
    let log = s.log.text();
    assert!(
        log.contains("Coulombic values for #1 surface: minimum "),
        "{log}"
    );
    let surf = s
        .scene
        .get(ModelId::new(1))
        .unwrap()
        .surface
        .as_ref()
        .unwrap();
    let colors = surf.vertex_colors.as_ref().expect("vertex colors");
    assert_eq!(colors.len(), surf.mesh.positions.len());
    // Flavodoxin is acidic: both ends of the palette appear.
    assert!(colors.iter().any(|c| c[0] > 200 && c[2] < 150), "red");
    assert!(surf.residue_colors.as_ref().is_some_and(|m| !m.is_empty()));
    // Plain residue colors take the surface back.
    run(&mut s, "color #1 tan").unwrap();
    let surf = s
        .scene
        .get(ModelId::new(1))
        .unwrap()
        .surface
        .as_ref()
        .unwrap();
    assert!(surf.vertex_colors.is_none() && surf.residue_colors.is_none());

    run(&mut s, "color byhydrophobicity #1").unwrap();
    let st = &s.scene.get(ModelId::new(1)).unwrap().structure;
    let res = |name: &str| {
        (0..st.residues.len())
            .find(|&r| st.residues.name[r] == name)
            .unwrap()
    };
    let (ile, arg) = (res("ILE"), res("ARG"));
    let c = &st.display;
    assert_eq!(
        c.ribbon_color[ile],
        [184, 134, 11, 255],
        "Ile is hydrophobic"
    );
    assert_eq!(
        c.ribbon_color[arg],
        [0, 139, 139, 255],
        "Arg is hydrophilic"
    );
    assert!(run(&mut s, "color byhydro #1 palette nope").is_err());
}

#[test]
fn cartoon_styles() {
    use flexview_core::{HelixMode, RibbonStyle, XSection};
    let dir = design_dir("cartoon");
    let mut s = session();
    std::fs::copy(testdata().join("3fx2.pdb"), dir.join("3fx2.pdb")).unwrap();
    s.cwd = dir.clone();
    run(&mut s, "open 3fx2.pdb").unwrap();
    run(&mut s, "cartoon style").unwrap();
    let log = s.log.text();
    assert!(
        log.contains("  - helix mode=default xsection=oval width=2.00 height=0.40 arrow=False"),
        "{log}"
    );
    assert!(log.contains("  - strand xsection=rectangle width=2.00 height=0.50 arrow=True"));
    let style = |s: &Session| {
        s.scene
            .get(ModelId::new(1))
            .unwrap()
            .structure
            .display
            .ribbon_style
    };

    // Only the kinds of secondary structure in the spec change.
    run(
        &mut s,
        "cartoon style #1 & helix xsection barbell width 2.5 arrowsHelix true",
    )
    .unwrap();
    let st = style(&s);
    assert_eq!(st.helix.xsection, XSection::Barbell);
    assert_eq!((st.helix.width, st.helix.arrow), (2.5, true));
    assert_eq!(st.strand, RibbonStyle::default().strand);
    run(
        &mut s,
        "cartoon style #1 & coil thickness 0.8 xsection barbell",
    )
    .unwrap();
    let st = style(&s);
    assert_eq!(st.coil.thickness, 0.8);
    assert_eq!(st.coil.xsection, XSection::Oval, "coil cannot be a barbell");
    assert_eq!(st.helix.thickness, 0.4);
    run(
        &mut s,
        "cartoon style modeHelix tube radius 1.5 arrows false",
    )
    .unwrap();
    let st = style(&s);
    assert_eq!(
        (st.helix_mode, st.tube_radius),
        (HelixMode::Tube, Some(1.5))
    );
    assert!(!st.strand.arrow);
    assert!(run(&mut s, "cartoon style xsection hexagon").is_err());
    assert!(run(&mut s, "cartoon style width -1").is_err());
    // The plain cartoon command still works.
    run(&mut s, "cartoon hide #1; cartoon #1").unwrap();

    let saved = style(&s);
    run(&mut s, "save st.fvs; close; open st.fvs").unwrap();
    assert_eq!(style(&s), saved);
    run(&mut s, "cartoon style radius auto").unwrap();
    assert_eq!(style(&s).tube_radius, None);
}

#[test]
fn assemblies_and_symmetry_copies() {
    let dir = design_dir("sym");
    for f in ["9rsa.cif", "1a0m.pdb"] {
        std::fs::copy(testdata().join(f), dir.join(f)).unwrap();
    }
    let mut s = session();
    s.cwd = dir.clone();
    run(&mut s, "open 9rsa.cif 1a0m.pdb; sym #1").unwrap();
    let log = s.log.text();
    assert!(log.contains("9rsa.cif #1 assemblies:"), "{log}");
    assert!(
        log.contains("  1  author_defined_assembly  1 copy of chains A,B"),
        "{log}"
    );
    run(&mut s, "sym #1 assembly 1").unwrap();
    assert!(
        s.log
            .text()
            .contains("Made 1 copy for 9rsa.cif assembly 1 as #3")
    );
    let atoms = |s: &Session, id: ModelId| s.scene.get(id).unwrap().structure.atoms.len();
    assert_eq!(atoms(&s, ModelId::new(3)), atoms(&s, ModelId::new(1)));
    assert!(
        !s.scene.get(ModelId::new(1)).unwrap().shown,
        "original hidden"
    );
    assert!(run(&mut s, "sym #1 assembly 7").is_err());
    assert!(run(&mut s, "sym #1 C3 assembly 1").is_err());

    // Crystal: 1a0m is I 4, 8 copies in the unit cell.
    run(&mut s, "unitcell #2").unwrap();
    assert!(
        s.log
            .text()
            .contains("Made 8 copies for 1a0m.pdb unit cell (I 4) as #4.1-8")
    );
    let p = |s: &Session, id: ModelId| s.scene.get(id).unwrap().position;
    assert_ne!(p(&s, ModelId::sub(4, 1)), p(&s, ModelId::sub(4, 2)));

    run(&mut s, "sym #2 C3 center 0,0,0 axis 0,0,1").unwrap();
    assert!(
        s.log
            .text()
            .contains("Made 3 copies for 1a0m.pdb symmetry C3 as #5.1-3")
    );
    let q = p(&s, ModelId::sub(5, 2)).transform_point3(Vec3::X);
    assert!(
        q.abs_diff_eq(Vec3::new(-0.5, 0.75f32.sqrt(), 0.0), 1e-4),
        "{q}"
    );
    run(&mut s, "sym #2 D2 center #2").unwrap();
    assert_eq!(s.scene.models().iter().filter(|m| m.id.top == 6).count(), 4);
    assert!(run(&mut s, "sym #2 C3 axis 0,0").is_err());
    assert!(run(&mut s, "sym #2 center 1,2,3").is_err());

    // Copies come back from sessions.
    let before: Vec<(ModelId, usize, bool)> = s
        .scene
        .models()
        .iter()
        .map(|m| (m.id, m.structure.atoms.len(), m.shown))
        .collect();
    run(&mut s, "save sym.fvs; close; open sym.fvs").unwrap();
    let after: Vec<(ModelId, usize, bool)> = s
        .scene
        .models()
        .iter()
        .map(|m| (m.id, m.structure.atoms.len(), m.shown))
        .collect();
    assert_eq!(before, after);
    assert_eq!(p(&s, ModelId::sub(5, 2)).transform_point3(Vec3::X), q);
}

/// The command forms the GUI generates (menus, inspector, context menus,
/// dialogs) must all parse and run; the app only builds these strings.
#[test]
fn gui_command_forms() {
    let mut s = session();
    run(&mut s, "open 1a0m.pdb 1a0m.pdb").unwrap();
    // Hex colors are colors, not model specs, when last.
    run(&mut s, "select #1/A:5-9; color sel #808080").unwrap();
    let st = &s.scene.get(ModelId::new(1)).unwrap().structure;
    let r5 = (0..st.residues.len())
        .find(|&r| st.residues.number[r] == 5)
        .unwrap();
    assert_eq!(st.display.ribbon_color[r5][..3], [128, 128, 128]);
    run(&mut s, "color #2 #4e8ce6 cartoons; color #ffa500").unwrap();
    for c in [
        // Display tab and Actions menu, on the selection and on everything.
        "cartoon sel",
        "cartoon hide sel",
        "show sel atoms",
        "show sel & sidechain atoms",
        "hide sel & (ligand | ions) atoms",
        "show H atoms",
        "hide sel & H atoms",
        "style sel ball",
        "color bfactor sel palette alphafold atoms",
        "color bfactor palette bluered range 10,40 cartoons",
        "color byhydrophobicity sel cartoons",
        "color sel salmon atoms",
        "label sel residues size 24",
        "label sel atoms",
        "~label sel",
        "cartoon style modeHelix tube",
        "cartoon style sel & helix xsection barbell",
        "cartoon style sel & (helix | strand) thickness 0.6",
        "cartoon style strand arrows false",
        "cartoon style helix width 2 thickness 0.4 xsection oval modeHelix default \
         arrowsHelix false; cartoon style strand width 2 thickness 0.5 xsection rectangle \
         arrows true arrowScale 1.7; cartoon style coil thickness 0.5",
        "nucleotides sel ladder",
        "nucleotides off",
        "cartoon style sel & nucleic width 1.8 thickness 0.5 xsection rectangle",
        "surface sel resolution 4",
        "transparency sel 50",
        "transparency 0",
        "surface hide sel",
        // Select menu and viewport context menu.
        "select ~sel",
        "select sel :<5",
        "select protein & @@bfactor<70",
        "select add #1/A:5",
        "show #1/A:5 :<5 atoms",
        "show #1/A:5 & sidechain atoms",
        "view #1/A:5",
        // Arrange tab.
        "matchmaker all to #1 ssFraction false cutoffDistance none",
        "matchmaker all & /A to #1/A cutoffDistance 2.5",
        "matchmaker (#2) & /A to #1/A",
        "tile columns 2 spacingFactor 1.5",
        "tile off",
        "turn y -90",
        "turn x 3 30",
        "move x -10",
        "align #2/A:5-9@CA toAtoms #1/A:5-9@CA",
        "wait",
        "mseries next",
        "mseries pauseFrames 5",
        "stop",
        // Analyze tab and menu.
        "contacts sel restrict cross interModel false reveal true select true log true",
        "~contacts; ~clashes; ~hbonds",
        "measure sasa sel probeRadius 1.6",
        "interfaces select true",
        "measure buriedarea /A withAtoms2 /B",
        "dssp sel report true",
        "select #1@CA & :5-6",
        "select clear",
        // Look tab.
        "lighting intensity 0.8",
        "lighting fillIntensity 0.2",
        "lighting ambientIntensity 1.1",
        "lighting bands 3",
        "lighting bands 0",
        "material specular 0.3",
        "material exponent 40",
        "graphics silhouettes width 2.5",
        "graphics silhouettes depthJump 0.05",
        "graphics silhouettes color #202020",
        "graphics quality renderScale 0.75",
        "graphics quality ribbonDivisions 10",
        "graphics quality ribbonDivisions auto",
        "graphics quality antialias 1",
        "set bgColor #282c34",
        "preset journal figure",
        "preset flat illustration",
        "preset interface complex",
        "preset space-filling",
        // Panels.
        // Attributes, key, reset, series (later GUI additions).
        "color byattribute bfactor sel palette bluered noValueColor gray",
        "color byattribute kdHydrophobicity palette redblue range -4,4 noValueColor gray",
        "color byattribute plddt",
        "key",
        "key position topLeft",
        "key title \"Hydropathy (KD)\"",
        "~key",
        "stop; view orient",
        "mseries next",
        "mseries goto #2",
        "mseries #1-2",
        "stop",
        "mseries off",
        "contacts sel restrict cross interModel false frequency true",
        "contacts frequency true",
        // Score plot, clustering, morph.
        "plot iptm plddt",
        "plot cluster cluster_rmsd",
        "plot residues number bfactor",
        "ui tool show plot",
        "cluster cutoff 1.5 color true",
        "cluster /A alignOn /A",
        "hide models; show ##cluster_center=1 models; view",
        "show models",
        "morph #1,2 frames 20",
        "mseries off",
        "ui tool show inspector",
        "ui tool hide commands",
    ] {
        // Parsed and ran; matching nothing in this test structure is fine.
        match run(&mut s, c) {
            Ok(()) => {}
            Err(e) if e.to_string().starts_with("no atoms specified") => {}
            Err(e) => panic!("{c}: {e}"),
        }
    }
    assert!(s.effects.contains(&Effect::Tool {
        tool: flexview_cmd::Tool::Inspector,
        show: true
    }));
    // Distance/angle/torsion from a selection of exactly 2/3/4 atoms.
    run(&mut s, "select #1/A:5-6@CA; distance sel").unwrap();
    run(&mut s, "select #1/A:5@N,CA,C; angle sel").unwrap();
    run(
        &mut s,
        "select #1/A:5@N,CA,C | #1/A:6@N; torsion sel; ~distance",
    )
    .unwrap();
}

#[test]
fn designdata_npz() {
    let mut s = session();
    s.cwd = testdata();
    // One design: same residues and coordinates as the PDB it came from.
    run(&mut s, "open designdata_1a0m.npz 1a0m.pdb").unwrap();
    let log = s.log.text();
    assert!(
        log.contains("Opened designdata_1a0m.npz as #1: 2 chains, 32 residues"),
        "{log}"
    );
    let (npz, pdb) = (
        &s.scene.get(ModelId::new(1)).unwrap().structure,
        &s.scene.get(ModelId::new(2)).unwrap().structure,
    );
    let ca = |st: &flexview_core::Structure, chain: &str, number: i32| {
        (0..st.residues.len())
            .find(|&r| {
                st.chains.id[st.residues.chain[r] as usize] == chain
                    && st.residues.number[r] == number
            })
            .map(|r| st.atoms.coord[st.residues.principal[r] as usize])
    };
    for r in 0..npz.residues.len() {
        let chain = npz.chains.id[npz.residues.chain[r] as usize];
        let number = npz.residues.number[r];
        assert_eq!(
            ca(npz, chain.as_str(), number),
            ca(pdb, chain.as_str(), number),
            "{chain} {number}"
        );
    }
    // pLDDT column became the B-factor; DSSP ran (no secondary structure in npz).
    assert!(npz.atoms.bfactor.iter().any(|&b| b > 1.0));
    assert!(!npz.ss_from_file);

    // Bindome layout: 3 stacked designs become #3.1-3.
    run(&mut s, "log clear; open designdata_stacked.npz").unwrap();
    assert!(
        s.log.text().contains("as #3.1-3 (3 models)"),
        "{}",
        s.log.text()
    );
    let design = |s: &Session, k: u32| s.scene.get(ModelId::sub(3, k)).unwrap().structure.clone();
    let (d1, d2, d3) = (design(&s, 1), design(&s, 2), design(&s, 3));
    assert_eq!((d1.residues.len(), d2.residues.len()), (32, 32));
    assert_eq!(
        d3.residues.len(),
        31,
        "padding residue (mask False) dropped"
    );
    // Design 2: the blank binder is UNK with backbone and CB, still a ribbon.
    let binder = |st: &flexview_core::Structure| {
        (0..st.residues.len())
            .filter(|&r| st.chains.id[st.residues.chain[r] as usize] == "B")
            .collect::<Vec<_>>()
    };
    assert!(binder(&d2).iter().all(|&r| d2.residues.name[r] == "UNK"));
    assert!(
        binder(&d2)
            .iter()
            .all(|&r| d2.residues.principal[r] != u32::MAX)
    );
    assert!(binder(&d2).iter().all(|&r| d2.residues.atoms(r).len() <= 5));
    // Each design shifted by 30 A along x.
    let dx = d2.atoms.coord[0].x - d1.atoms.coord[0].x;
    assert!((dx - 30.0).abs() < 1e-4, "{dx}");

    // A leading design axis works too.
    run(&mut s, "log clear; open designdata_batched.npz").unwrap();
    assert!(s.log.text().contains("as #4.1-2 (2 models)"));

    // Other npz files say what they are instead.
    let err = run(&mut s, "open profile.npz").unwrap_err().to_string();
    let log = s.log.text();
    assert!(
        log.contains(
            "not a DesignData file: no atom_positions (arrays: res_ids, boltz_mean, sequence)"
        ),
        "{err} / {log}"
    );

    // Sessions find the design by its index in the file.
    let dir = std::env::temp_dir().join(format!("flexview-npz-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let saved = dir.join("npz.fvs");
    run(
        &mut s,
        &format!("close #1,2,4; color #3.2 red; save \"{}\"", saved.display()),
    )
    .unwrap();
    run(&mut s, &format!("close; open \"{}\"", saved.display())).unwrap();
    assert_eq!(design(&s, 3).residues.len(), 31);
    let d2 = design(&s, 2);
    assert_eq!(d2.display.atom_color[0], [255, 0, 0, 255]);
    assert_eq!(d2.residues.name[d2.residues.len() - 1], "UNK");
}

/// Residue attributes and model scores from tables, defattr, npz and
/// confidence JSON; coloring by them, specs, the key, sessions.
#[test]
fn attributes_scores_and_key() {
    let dir = design_dir("attrs");
    let mut s = session();
    s.cwd = dir.clone();
    run(&mut s, "open design_1.pdb design_2.pdb").unwrap();
    // Residue attribute for both models from a table without a model column.
    std::fs::write(
        dir.join("cons.csv"),
        "chain,resnum,conservation\nA,2,0.9\nA,3,0.2\nB,2,0.5\n",
    )
    .unwrap();
    run(&mut s, "defattr cons.csv").unwrap();
    assert!(
        s.log
            .text()
            .contains("Assigned residue attribute conservation to 6 residues of 2 models")
    );
    run(&mut s, "select ::conservation>0.4").unwrap();
    let per_model = s.scene.selection.atom_count() / 2;
    assert!(per_model > 0);
    run(&mut s, "select ::^conservation & protein; select clear").unwrap();
    // Model scores from a Rosetta-style table, matched by name (+ _0001).
    std::fs::write(
        dir.join("scores.sc"),
        "SCORE: total_score iptm description\nSCORE: -10 0.85 design_1_0001\n\
         SCORE: -5 0.40 design_2\nSCORE: -1 0.1 other\n",
    )
    .unwrap();
    run(&mut s, "open scores.sc").unwrap();
    assert!(
        s.log.text().contains(
            "Read scores total_score, iptm for 2 of 2 models (1 row matched no open model)"
        )
    );
    assert_eq!(s.scene.get(ModelId::new(1)).unwrap().scores["iptm"], 0.85);
    run(&mut s, "select ##iptm>0.5").unwrap();
    assert_eq!(s.scene.selection.models(), [ModelId::new(1)]);
    run(&mut s, "info models").unwrap();
    assert!(s.log.text().contains("iptm 0.85"));
    // Coloring by residue attribute, by model score; the key.
    run(
        &mut s,
        "color byattribute conservation palette 0,red:1,blue noValueColor gray key true",
    )
    .unwrap();
    assert!(
        s.log
            .text()
            .contains("residue conservation range 0.200 to 0.900")
    );
    let key = s.scene.color_key.clone().unwrap();
    assert!(key.shown && key.title == "conservation");
    let st = &s.scene.get(ModelId::new(1)).unwrap().structure;
    let r2 = (0..st.residues.len())
        .find(|&r| st.residues.number[r] == 2 && st.chains.id[st.residues.chain[r] as usize] == "A")
        .unwrap();
    assert_eq!(st.display.ribbon_color[r2], Palette::map(&key.stops, 0.9));
    run(&mut s, "color byattribute iptm").unwrap();
    assert!(
        s.log
            .text()
            .contains("model iptm range 0.400 to 0.850 (2 models with a value)")
    );
    run(
        &mut s,
        "color byattribute r:number; color bfactor palette alphafold",
    )
    .unwrap();
    assert_eq!(s.scene.color_key.as_ref().unwrap().title, "pLDDT");
    run(&mut s, "key title Confidence position topLeft; ~key").unwrap();
    let key = s.scene.color_key.clone().unwrap();
    assert!(!key.shown && key.title == "Confidence");
    assert!(run(&mut s, "color byattribute nosuch").is_err());
    assert!(run(&mut s, "key position middle").is_err());
    // ChimeraX defattr, model recipient and residue recipient.
    std::fs::write(
        dir.join("x.defattr"),
        "attribute: hotspot\nrecipient: residues\n\t#1/A:5\t1\n\t:6\t2\n",
    )
    .unwrap();
    run(&mut s, "defattr x.defattr #1").unwrap();
    assert!(
        s.log
            .text()
            .contains("Assigned residue attribute hotspot to 3 residues")
    );
    // Confidence JSON next to the model files (AlphaFold 3 naming).
    std::fs::copy(dir.join("design_1.pdb"), dir.join("fold_a_model_0.pdb")).unwrap();
    std::fs::write(
        dir.join("fold_a_summary_confidences_0.json"),
        r#"{"iptm": 0.71, "ptm": 0.8, "ranking_score": 0.9, "chain_ptm": [0.8, 0.7]}"#,
    )
    .unwrap();
    run(&mut s, "open fold_a_model_0.pdb; scores #3").unwrap();
    assert!(s.log.text().contains("for 1 of 1 model"));
    assert_eq!(
        s.scene.get(ModelId::new(3)).unwrap().scores["ranking_score"],
        0.9
    );
    assert!(run(&mut s, "scores #1").is_err());
    // NPZ: one value per polymer residue (DesignData plddt, tie_weights).
    run(
        &mut s,
        &format!(
            "defattr \"{}\" #1",
            testdata().join("designdata_1a0m.npz").display()
        ),
    )
    .unwrap();
    assert!(
        s.scene
            .get(ModelId::new(1))
            .unwrap()
            .structure
            .residue_attrs
            .contains_key("plddt")
    );
    // Sessions keep attributes, scores and the key.
    run(&mut s, "key true; save attrs.fvs; close; open attrs.fvs").unwrap();
    let m = s.scene.get(ModelId::new(1)).unwrap();
    assert_eq!(m.scores["iptm"], 0.85);
    assert!(m.structure.residue_attrs["conservation"].contains(&0.9));
    assert!(s.scene.color_key.as_ref().unwrap().shown);
    std::fs::remove_dir_all(&dir).ok();
}

/// `contacts … frequency true` across complexes; `mseries` series mode;
/// `view orient`.
#[test]
fn contact_frequency_series_and_orient() {
    let mut s = session();
    run(&mut s, "open 1a0m.pdb 1a0m.pdb 1a0m.pdb").unwrap();
    run(&mut s, "contacts /A restrict /B frequency true").unwrap();
    let log = s.log.text();
    assert!(log.contains("contact_frequency over 3 models"), "{log}");
    assert!(s.scene.pseudobonds.is_empty(), "no lines by default");
    let st = &s.scene.get(ModelId::new(2)).unwrap().structure;
    let f = &st.residue_attrs["contact_frequency"];
    assert!(f.contains(&1.0), "identical copies: always in contact");
    run(
        &mut s,
        "select ::contact_frequency>0.5; color byattribute contact_frequency",
    )
    .unwrap();
    assert!(s.scene.selection.atom_count() > 0);

    // Series mode remembers what was shown and restores it.
    run(&mut s, "hide #3 models; mseries next").unwrap();
    let shown = |s: &Session| -> Vec<bool> { s.scene.models().iter().map(|m| m.shown).collect() };
    assert_eq!(shown(&s), [true, false, false]);
    assert!(s.scene.series.is_some());
    run(&mut s, "mseries next; mseries goto #3").unwrap();
    assert_eq!(shown(&s), [false, false, true]);
    assert_eq!(s.scene.series.as_ref().unwrap().current(&s.scene), Some(2));
    run(&mut s, "mseries off").unwrap();
    assert_eq!(shown(&s), [true, true, false]);
    assert!(s.scene.series.is_none());
    run(&mut s, "mseries pauseFrames 2; wait 1; ~mseries").unwrap();
    assert_eq!(shown(&s), [true, true, false]);
    assert!(s.scene.motions.is_empty());
    run(&mut s, "mseries off").unwrap();
    assert_eq!(shown(&s), [true, true, true]);

    // view orient undoes rotating the view.
    run(&mut s, "turn y 40; roll; wait 3; stop; view orient").unwrap();
    assert_eq!(s.scene.camera.rotation, Quat::IDENTITY);
}

/// cluster, morph, fitmap, undo/redo.
#[test]
fn cluster_morph_fitmap_undo() {
    let mut s = session();
    // Chain A and B of 1a0m are the same peptide in slightly different
    // conformations: #1/A and #3/A are identical, #2/B differs.
    run(&mut s, "open 1a0m.pdb 1a0m.pdb 1a0m.pdb").unwrap();
    run(&mut s, "turn y 50 models #3; move x 20 models #3").unwrap();
    run(&mut s, "cluster #1/A | #2/B | #3/A cutoff 0.01 color true").unwrap();
    let log = s.log.text();
    assert!(
        log.contains("2 clusters of 3 models at 0.01 Å RMSD (index pairing"),
        "{log}"
    );
    let score = |s: &Session, id: u32, k: &str| s.scene.get(ModelId::new(id)).unwrap().scores[k];
    assert_eq!(score(&s, 1, "cluster"), score(&s, 3, "cluster"));
    assert_ne!(score(&s, 1, "cluster"), score(&s, 2, "cluster"));
    assert!(score(&s, 3, "cluster_rmsd") < 1e-3);
    // The matrix for the heatmap, in cluster order (center first).
    let cm = s.cluster_matrix.clone().unwrap();
    assert_eq!(cm.ids.len(), 3);
    assert_eq!(cm.starts, [0, 2]);
    assert_eq!(cm.rmsd[0], 0.0);
    assert!(cm.rmsd[2] > 0.01, "other cluster is farther");
    assert!(s.effects.contains(&Effect::Tool {
        tool: flexview_cmd::Tool::Clusters,
        show: true
    }));
    run(&mut s, "select ##cluster_center=1").unwrap();
    assert_eq!(s.scene.selection.models().len(), 2);
    // alignOn: superpose on chain A, measure chain B; sequence pairing.
    run(&mut s, "cluster #1-3/B alignOn #1-3/A pairing sequence").unwrap();
    assert!(s.log.text().contains("1 cluster of 3 models"));
    assert!(run(&mut s, "cluster #1/A").is_err());

    // Morph between two placements: frames interpolate scene coordinates.
    run(&mut s, "morph #1,3 frames 4 method linear play false").unwrap();
    assert!(s.log.text().contains("Morph #1,3 in 5 frames as #4.1-5"));
    let at = |s: &Session, id: ModelId, k: usize| s.scene.get(id).unwrap().scene_coord(k);
    let (a, b) = (at(&s, ModelId::new(1), 0), at(&s, ModelId::new(3), 0));
    assert!(at(&s, ModelId::sub(4, 3), 0).distance((a + b) / 2.0) < 1e-3);
    // Corkscrew (default): a rigidly turned copy stays rigid mid-way.
    run(&mut s, "close #4; morph #1,3 frames 4 play false").unwrap();
    let d = |s: &Session, id: ModelId| at(s, id, 0).distance(at(s, id, 100));
    assert!((d(&s, ModelId::sub(4, 3)) - d(&s, ModelId::new(1))).abs() < 1e-3);
    assert!(at(&s, ModelId::sub(4, 5), 0).distance(b) < 1e-3);
    assert!(!s.scene.get(ModelId::new(1)).unwrap().shown);
    run(&mut s, "close #4; morph #1,2 frames 3").unwrap();
    assert!(s.scene.series.is_some(), "plays as a series");
    run(&mut s, "mseries off; close #4").unwrap();

    // fitmap: a map simulated from #1, #1 moved off it and fitted back.
    run(&mut s, "show #1,2 models; molmap #1 4").unwrap();
    let map = *s.scene.ids().last().unwrap();
    let start = s.scene.get(ModelId::new(1)).unwrap().scene_coord(10);
    run(&mut s, "move x 1.5 models #1; turn z 6 models #1").unwrap();
    run(&mut s, &format!("fitmap #1 inMap {map}")).unwrap();
    let log = s.log.text();
    assert!(log.contains("Fit molecule 1a0m.pdb (#1) to map"), "{log}");
    let end = s.scene.get(ModelId::new(1)).unwrap().scene_coord(10);
    assert!(
        end.distance(start) < 0.3,
        "fitted back: {}",
        end.distance(start)
    );
    // Correlation with a simulated map.
    run(&mut s, "move y 1 models #1").unwrap();
    run(&mut s, &format!("fitmap #1 inMap {map} resolution 4")).unwrap();
    let log = s.log.text();
    assert!(log.contains("Fit map 1a0m.pdb map 4 (#1) in map"), "{log}");
    assert!(
        log.contains("correlation = 0.99") || log.contains("correlation = 1.0"),
        "{log}"
    );
    let end = s.scene.get(ModelId::new(1)).unwrap().scene_coord(10);
    assert!(
        end.distance(start) < 0.3,
        "correlation fit: {}",
        end.distance(start)
    );
    // (1a0m is a dimer of identical chains: a search may find the swapped
    // pose, so it runs last.)
    run(&mut s, &format!("fitmap #1 inMap {map} search 8")).unwrap();
    assert!(s.log.text().contains("Search from 8 random placements"));
    assert!(run(&mut s, "fitmap #1 inMap #1").is_err());

    // undo / redo from logged commands.
    run(&mut s, "select clear").unwrap();
    let color = |s: &Session| {
        s.scene
            .get(ModelId::new(2))
            .unwrap()
            .structure
            .display
            .ribbon_color[0]
    };
    let before = color(&s);
    assert!(flexview_cmd::run_logged(&mut s, "color #2 red"));
    assert_eq!(color(&s), [255, 0, 0, 255]);
    assert!(flexview_cmd::run_logged(
        &mut s,
        "hide #2 models; select #2:5"
    ));
    // A GUI preview before a command is undone with it.
    s.scene.graphics.silhouette_width = 4.0;
    assert!(flexview_cmd::run_logged(
        &mut s,
        "graphics silhouettes width 4"
    ));
    assert!(flexview_cmd::run_logged(&mut s, "undo"));
    assert_eq!(s.scene.graphics.silhouette_width, 1.0);
    assert!(flexview_cmd::run_logged(&mut s, "undo"));
    assert!(s.scene.get(ModelId::new(2)).unwrap().shown);
    assert!(s.scene.selection.is_empty());
    assert!(flexview_cmd::run_logged(&mut s, "undo"));
    assert_eq!(color(&s), before);
    assert!(s.log.text().contains("Undo color #2 red"));
    assert!(flexview_cmd::run_logged(&mut s, "redo"));
    assert_eq!(color(&s), [255, 0, 0, 255]);
    // Scores and residue attributes undo too.
    let scores_before = s.scene.get(ModelId::new(2)).unwrap().scores.clone();
    assert!(flexview_cmd::run_logged(
        &mut s,
        "contacts /A restrict /B frequency true; cluster #1/A | #2/B cutoff 5"
    ));
    assert!(
        s.scene
            .get(ModelId::new(2))
            .unwrap()
            .scores
            .contains_key("cluster")
    );
    assert!(flexview_cmd::run_logged(&mut s, "undo"));
    let m2 = s.scene.get(ModelId::new(2)).unwrap();
    assert_eq!(m2.scores, scores_before);
    assert!(!m2.structure.residue_attrs.contains_key("contact_frequency"));
    assert!(flexview_cmd::run_logged(&mut s, "redo"));
    assert!(
        s.scene
            .get(ModelId::new(2))
            .unwrap()
            .structure
            .residue_attrs
            .contains_key("contact_frequency")
    );
    assert!(flexview_cmd::run_logged(&mut s, "undo"));
    // Commands that change nothing make no step; closing clears the steps.
    assert!(flexview_cmd::run_logged(&mut s, "info models"));
    assert!(flexview_cmd::run_logged(&mut s, "undo"));
    assert_eq!(color(&s), before);
    assert!(flexview_cmd::run_logged(&mut s, "close #3"));
    assert!(!flexview_cmd::run_logged(&mut s, "undo"));
}

/// The command strings the Explorer builds: `cd "dir"` for Open Folder,
/// `open "a" "b"` for the selected files, and one glob per extension for
/// "Open all structures in folder" (`[` escaped as `[[]`).
#[test]
fn explorer_command_forms() {
    let dir = design_dir("explorer");
    let mut s = session();
    run(&mut s, &format!("cd \"{}\"", dir.display())).unwrap();
    assert_eq!(s.cwd, dir);
    let (a, b) = (dir.join("design_1.pdb"), dir.join("design_2.pdb"));
    run(
        &mut s,
        &format!("open \"{}\" \"{}\"", a.display(), b.display()),
    )
    .unwrap();
    assert_eq!(s.scene.models().len(), 2);
    run(&mut s, "close").unwrap();
    run(&mut s, &format!("open \"{}/*.pdb\"", dir.display())).unwrap();
    assert_eq!(s.scene.models().len(), 3);
    // A folder with a glob metacharacter in its name.
    let odd = dir.join("run[1]");
    std::fs::create_dir_all(&odd).unwrap();
    std::fs::copy(&a, odd.join("x.pdb")).unwrap();
    let escaped = odd.display().to_string().replace('[', "[[]");
    run(&mut s, "close").unwrap();
    run(&mut s, &format!("open \"{escaped}/*.pdb\"")).unwrap();
    assert_eq!(s.scene.models().len(), 1);
    // The tool commands the window's regions answer to.
    for c in [
        "ui tool show models",
        "ui tool show sequence",
        "ui tool show log",
        "ui tool hide log",
        "ui tool show plot",
    ] {
        run(&mut s, c).unwrap_or_else(|e| panic!("{c}: {e}"));
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// Presets are not an error where a step matches nothing, e.g. the
/// ligands of a model without any (the Look tab's buttons run them).
#[test]
fn presets_skip_empty_steps() {
    let mut s = session();
    run(&mut s, "open 1l2y.pdb.gz").unwrap();
    for p in [
        "cartoon",
        "sticks",
        "space-filling",
        "plddt",
        "journal figure",
        "flat illustration",
        "interface complex",
    ] {
        run(&mut s, &format!("preset {p}")).unwrap_or_else(|e| panic!("preset {p}: {e}"));
    }
}

/// `ui viewer …` asks the window to open, close and switch viewer tabs.
#[test]
fn ui_viewer_commands() {
    use flexview_cmd::ViewerOp;
    let mut s = session();
    for (c, op) in [
        ("ui viewer new", ViewerOp::New),
        ("ui viewer close", ViewerOp::Close),
        ("ui viewer reopen", ViewerOp::Reopen),
        ("ui viewer next", ViewerOp::Next),
        ("ui viewer previous", ViewerOp::Previous),
        ("ui viewer split", ViewerOp::Split),
        ("ui viewer unsplit", ViewerOp::Unsplit),
        ("ui viewer side", ViewerOp::Side),
        ("ui viewer link on", ViewerOp::Link(true)),
        ("ui viewer link off", ViewerOp::Link(false)),
        ("ui viewer goto 2", ViewerOp::Goto(2)),
    ] {
        run(&mut s, c).unwrap();
        assert_eq!(s.effects.pop(), Some(Effect::Viewer(op)), "{c}");
    }
    assert!(run(&mut s, "ui viewer goto 0").is_err());
    assert!(run(&mut s, "ui viewer sideways").is_err());
}

/// Models superposed on each other keep their height and depth when tiled in
/// a row: the superposition is still visible as a row of equal heights.
#[test]
fn tile_keeps_superposed_models_level() {
    let mut s = session();
    // 3fx2 against itself, the copy shifted a little sideways and up in the view.
    run(&mut s, "open 3fx2.pdb 3fx2.pdb").unwrap();
    let (right, up) = (s.scene.camera.right(), s.scene.camera.up());
    let shift = flexview_core::glam::Affine3A::from_translation(up * 4.0 + right * 3.0);
    let id2 = ModelId::new(2);
    let pos = s.scene.get(id2).unwrap().position;
    s.scene.set_position(id2, shift * pos);
    let height = |s: &Session, id: u32| {
        let c = s
            .scene
            .get(ModelId::new(id))
            .unwrap()
            .bounds()
            .unwrap()
            .center;
        c.dot(s.scene.camera.up())
    };
    let before = height(&s, 2) - height(&s, 1);
    assert!((before - 4.0).abs() < 1e-3);
    run(&mut s, "tile").unwrap();
    let after = height(&s, 2) - height(&s, 1);
    assert!((after - before).abs() < 1e-3, "{before} -> {after}");
    let across = (s.scene.get(id2).unwrap().bounds().unwrap().center
        - s.scene
            .get(ModelId::new(1))
            .unwrap()
            .bounds()
            .unwrap()
            .center)
        .dot(s.scene.camera.right());
    assert!(across > 10.0, "still tiled apart: {across}");
    // Far apart models are centered on their grid cells as before.
    let mut s = session();
    run(&mut s, "open 3fx2.pdb 3fx2.pdb").unwrap();
    let pos = s.scene.get(id2).unwrap().position;
    let (up, right) = (s.scene.camera.up(), s.scene.camera.right());
    s.scene.set_position(
        id2,
        flexview_core::glam::Affine3A::from_translation(up * 500.0 + right * 500.0) * pos,
    );
    run(&mut s, "tile").unwrap();
    assert!(height(&s, 2).abs() - height(&s, 1).abs() < 1e-2 + height(&s, 1).abs());
    let dh = height(&s, 2) - height(&s, 1);
    assert!(dh.abs() < 1e-3, "{dh}");
}

/// ChimeraX-style spellings: `show x sticks`, `style x spheres`, `surfaces`,
/// `sidechain` anchored at CA, `sideonly`, and the Complex preset's target.
#[test]
fn display_aliases_and_target_chains() {
    use flexview_core::AtomStyle;
    let mut s = session();
    run(&mut s, "open 1a0m.pdb").unwrap();
    run(&mut s, "hide atoms; show /A:5-8 sticks").unwrap();
    let st = &s.scene.models()[0].structure;
    let shown = st.display.atom_shown.iter().filter(|&&x| x).count();
    assert!(shown > 0);
    assert!(
        (0..st.atoms.len())
            .filter(|&a| st.display.atom_shown[a])
            .all(|a| st.display.atom_style[a] == AtomStyle::Stick)
    );
    run(&mut s, "style /A:5-8 spheres; hide /A:5-8 sticks").unwrap();
    assert_eq!(
        s.scene.models()[0]
            .structure
            .display
            .atom_shown
            .iter()
            .filter(|&&x| x)
            .count(),
        0
    );
    run(&mut s, "show /A balls; style /A ball+stick").unwrap();
    assert!(run(&mut s, "style /A nonsense").is_err());
    run(
        &mut s,
        "show /A surfaces; hide /A surfaces; ~ribbon /A; ribbon /A",
    )
    .ok();
    // sidechain includes CA (the anchor), sideonly does not.
    let count = |s: &mut flexview_cmd::Session, spec: &str| {
        run(s, &format!("select {spec}")).unwrap();
        s.scene.selection.atom_count()
    };
    let with_ca = count(&mut s, "sidechain & /A:5");
    let only = count(&mut s, "sideonly & /A:5");
    let ca = count(&mut s, "@CA & /A:5");
    assert_eq!(with_ca, only + ca);
    assert_eq!(count(&mut s, "sc & /A:5"), with_ca);
    // Complex preset: any target chains, validated.
    run(&mut s, "preset complex target A").unwrap();
    run(&mut s, "preset complex target B").unwrap();
    run(&mut s, "preset complex target A,B").unwrap();
    assert!(run(&mut s, "preset complex target").is_err());
    assert!(run(&mut s, "preset complex target A;B").is_err());
}

/// A G·C pair as PDB text (three hydrogen bonds, C1' atoms 10.5 Å apart).
fn gc_pair_pdb() -> String {
    let atoms: [(&str, &str, &str, i32, [f32; 3]); 10] = [
        ("C4'", "G", "A", 1, [-1.0, 2.0, 0.0]),
        ("C1'", "G", "A", 1, [0.0, 0.0, 0.0]),
        ("N1", "G", "A", 1, [4.5, 0.5, 0.0]),
        ("N2", "G", "A", 1, [4.6, -2.0, 0.0]),
        ("O6", "G", "A", 1, [4.0, 2.5, 0.0]),
        ("C4'", "C", "B", 1, [11.5, 2.0, 0.0]),
        ("C1'", "C", "B", 1, [10.5, 0.0, 0.0]),
        ("N3", "C", "B", 1, [6.4, 0.5, 0.0]),
        ("N4", "C", "B", 1, [6.0, 2.5, 0.0]),
        ("O2", "C", "B", 1, [6.5, -2.0, 0.0]),
    ];
    let mut out = String::new();
    for (i, (name, res, chain, num, p)) in atoms.iter().enumerate() {
        out += &format!(
            "ATOM  {:>5} {:<4} {:>3} {}{:>4}    {:>8.3}{:>8.3}{:>8.3}  1.00  0.00          {:>2}\n",
            i + 1,
            format!(" {name}"),
            res,
            chain,
            num,
            p[0],
            p[1],
            p[2],
            &name[..1]
        );
    }
    out + "END\n"
}

#[test]
fn nucleotides_ladder_commands_and_session() {
    let dir = std::env::temp_dir().join(format!("flexview-nuc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("gc.pdb"), gc_pair_pdb()).unwrap();
    let mut s = session();
    run(&mut s, &format!("cd \"{}\"; open gc.pdb", dir.display())).unwrap();
    let ladder = |s: &Session| {
        s.scene
            .get(ModelId::new(1))
            .unwrap()
            .structure
            .display
            .ladder_shown
            .clone()
    };
    // Shown by default for nucleic acids with a cartoon.
    assert_eq!(ladder(&s), [true, true]);
    run(&mut s, "nucleotides /A off").unwrap();
    assert_eq!(ladder(&s), [false, true]);
    run(&mut s, "nuc ladder").unwrap();
    assert_eq!(ladder(&s), [true, true]);
    assert!(run(&mut s, "nucleotides sideways").is_err());
    // Cartoon style: nucleic acids take width, thickness and shape.
    run(
        &mut s,
        "cartoon style nucleic width 2.2 thickness 0.3 xsection oval",
    )
    .unwrap();
    let style = s
        .scene
        .get(ModelId::new(1))
        .unwrap()
        .structure
        .display
        .ribbon_style;
    assert_eq!((style.nucleic.width, style.nucleic.thickness), (2.2, 0.3));
    run(&mut s, "nucleotides off; save n.fvs; close; open n.fvs").unwrap();
    assert_eq!(ladder(&s), [false, false]);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn commands_can_be_abbreviated() {
    let mut s = session();
    // Any unambiguous prefix of a command name or alias runs it.
    run(&mut s, "ope 1a0m.pdb").unwrap();
    run(&mut s, "sele /A:5-9").unwrap();
    assert!(!s.scene.selection.is_empty());
    run(&mut s, "unsel").unwrap();
    assert!(s.scene.selection.is_empty());
    run(&mut s, "sel #1; hi #1 cartoons; sh #1 cartoons").unwrap();
    run(&mut s, "~sel").unwrap();
    assert!(s.scene.selection.is_empty());
    // `hi` is hide, never ~hide; `hb` is the short form of hbonds.
    run(&mut s, "hb #1 reveal false").unwrap();
    // Abbreviated undo does not become an undo step of its own.
    assert!(flexview_cmd::run_logged(&mut s, "color #1 red"));
    assert!(flexview_cmd::run_logged(&mut s, "und"));
    assert!(s.undo.can_redo().is_some(), "undone");
    assert!(s.undo.can_undo().is_none(), "und is not a step of its own");
    // Too short to tell apart, and not a command at all.
    let e = run(&mut s, "c #1").unwrap_err().to_string();
    assert!(
        e.contains("ambiguous") && e.contains("close") && e.contains("color"),
        "{e}"
    );
    assert!(run(&mut s, "zzz").is_err());
    // A user alias wins over an abbreviation of a built-in command.
    run(&mut s, "alias sho select #1").unwrap();
    run(&mut s, "sho").unwrap();
    assert!(!s.scene.selection.is_empty());
    // help takes abbreviations too.
    run(&mut s, "help matchm").unwrap();
}
