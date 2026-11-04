//! distance, angle, torsion, contacts, clashes, hbonds (and `~` forms).

use flexview_core::atomspec::Spec;
use flexview_core::contacts::{AtomRef, PairOptions, Restrict, contacts, hbonds};
use flexview_core::glam::Vec3;
use flexview_core::residue::{ResidueKind, is_protein_backbone_atom};
use flexview_core::{ModelId, PseudobondGroup, Rgba, Scene, Selection};

use super::resolve;
use crate::args::{Args, parse_bool};
use crate::{CmdError, Session};

const DISTANCES: &str = "distances";

/// `#1/A LYS 23 NZ`.
pub(crate) fn atom_label(scene: &Scene, (id, a): AtomRef) -> String {
    let Some(m) = scene.get(id) else {
        return format!("{id}@{a}");
    };
    let st = &m.structure;
    let a = a as usize;
    let r = st.atoms.residue[a] as usize;
    let chain = st.chains.id[st.residues.chain[r] as usize].as_str().trim();
    let ins = st.residues.insertion[r];
    let ins = if ins == b' ' {
        String::new()
    } else {
        (ins as char).to_string()
    };
    format!(
        "{id}/{chain} {} {}{ins} {}",
        st.residues.name[r].as_str(),
        st.residues.number[r],
        st.atoms.name[a].as_str()
    )
}

fn position(scene: &Scene, (id, a): AtomRef) -> Vec3 {
    scene
        .get(id)
        .map_or(Vec3::ZERO, |m| m.scene_coord(a as usize))
}

/// The atoms of a spec in the order written: each term of `a b c` in turn
/// (selections themselves are unordered).
fn ordered_atoms(s: &Session, spec: &Spec) -> Vec<AtomRef> {
    let terms: Vec<&Spec> = match spec {
        Spec::Union(v) => v.iter().collect(),
        other => vec![other],
    };
    let mut out: Vec<AtomRef> = Vec::new();
    for t in terms {
        let sel = t.resolve(&s.scene);
        for (id, mask) in sel.iter() {
            for (a, &on) in mask.iter().enumerate() {
                if on && !out.contains(&(id, a as u32)) {
                    out.push((id, a as u32));
                }
            }
        }
    }
    out
}

fn atoms_of(s: &Session, a: &mut Args, n: usize, what: &str) -> Result<Vec<AtomRef>, CmdError> {
    let spec = a
        .spec()?
        .ok_or_else(|| CmdError::Usage(format!("{what} needs {n} atoms")))?;
    a.finish()?;
    let atoms = ordered_atoms(s, &spec);
    if atoms.len() != n {
        let words = ["", "", "two", "three", "four"];
        return Err(CmdError::Failed(format!(
            "Exactly {} atoms must be specified ({} given)",
            words[n],
            atoms.len()
        )));
    }
    Ok(atoms)
}

/// `distance spec` (two atoms): a dashed line labeled with its length.
pub fn distance(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    if a.eat("delete") {
        return undistance(s, a);
    }
    let atoms = atoms_of(s, a, 2, "distance")?;
    let (p, q) = (position(&s.scene, atoms[0]), position(&s.scene, atoms[1]));
    s.log.info(format!(
        "Distance between {} and {}: {:.3}Å",
        atom_label(&s.scene, atoms[0]),
        atom_label(&s.scene, atoms[1]),
        p.distance(q)
    ));
    let mut group = s
        .scene
        .pseudobonds
        .iter()
        .find(|g| g.name == DISTANCES)
        .cloned()
        .unwrap_or(PseudobondGroup {
            name: DISTANCES.into(),
            color: [255, 215, 0, 255],
            radius: 0.1,
            dashes: 9,
            show_distance: true,
            bonds: Vec::new(),
        });
    let pair = (atoms[0], atoms[1]);
    if !group
        .bonds
        .iter()
        .any(|&(x, y)| (x, y) == pair || (y, x) == pair)
    {
        group.bonds.push(pair);
    }
    s.scene.set_pseudobonds(group);
    Ok(())
}

/// `~distance [spec]`: remove distances (those involving `spec`, or all).
pub fn undistance(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    remove_group(s, a, DISTANCES)
}

/// Drop a group, or only its bonds touching the spec's atoms.
fn remove_group(s: &mut Session, a: &mut Args, name: &str) -> Result<(), CmdError> {
    let spec = a.spec()?;
    a.finish()?;
    let Some(mut group) = s.scene.pseudobonds.iter().find(|g| g.name == name).cloned() else {
        return Ok(());
    };
    match spec {
        None => group.bonds.clear(),
        Some(spec) => {
            let sel = resolve(s, Some(&spec));
            let hit = |(id, at): AtomRef| sel.mask(id).is_some_and(|m| m[at as usize]);
            group.bonds.retain(|&(x, y)| !hit(x) && !hit(y));
        }
    }
    s.scene.set_pseudobonds(group);
    Ok(())
}

/// `angle spec` (three atoms, angle at the middle one).
pub fn angle(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let atoms = atoms_of(s, a, 3, "angle")?;
    let p: Vec<Vec3> = atoms.iter().map(|&x| position(&s.scene, x)).collect();
    let deg = (p[0] - p[1]).angle_between(p[2] - p[1]).to_degrees();
    let names: Vec<String> = atoms.iter().map(|&x| atom_label(&s.scene, x)).collect();
    s.log.info(format!(
        "Angle between {}, {} and {}: {deg:.3}",
        names[0], names[1], names[2]
    ));
    Ok(())
}

/// `torsion spec` (four atoms): the dihedral angle about the middle bond.
pub fn torsion(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let atoms = atoms_of(s, a, 4, "torsion")?;
    let p: Vec<Vec3> = atoms.iter().map(|&x| position(&s.scene, x)).collect();
    let (b1, b2, b3) = (p[1] - p[0], p[2] - p[1], p[3] - p[2]);
    let (n1, n2) = (b1.cross(b2), b2.cross(b3));
    let m1 = n1.cross(b2.normalize_or_zero());
    let deg = m1.dot(n2).atan2(n1.dot(n2)).to_degrees();
    let names: Vec<String> = atoms.iter().map(|&x| atom_label(&s.scene, x)).collect();
    s.log.info(format!(
        "Torsion angle for atoms {}: {deg:.3}",
        names.join(", ")
    ));
    Ok(())
}

/// Options shared by contacts, clashes and hbonds.
struct PairCommand {
    test: Selection,
    opts: PairOptions,
    reveal: bool,
    select: bool,
    pseudobonds: bool,
    log: bool,
    name: String,
    color: Rgba,
    radius: f32,
    dashes: u32,
}

const PAIR_KEYS: [&str; 12] = [
    "restrict",
    "interModel",
    "intraMol",
    "intraRes",
    "reveal",
    "select",
    "makePseudobonds",
    "log",
    "name",
    "color",
    "radius",
    "dashes",
];

fn pair_command(
    s: &Session,
    a: &mut Args,
    extra: &[&str],
    name: &str,
    color: Rgba,
    radius: f32,
) -> Result<(PairCommand, crate::args::Keywords), CmdError> {
    let spec = a.spec()?;
    let keys: Vec<&str> = PAIR_KEYS.iter().chain(extra).copied().collect();
    let kw = a.keywords(&keys)?;
    let flag = |key: &str, default: bool| -> Result<bool, CmdError> {
        kw.str(key)
            .map(parse_bool)
            .transpose()
            .map(|v| v.unwrap_or(default))
    };
    let restrict = match kw.str("restrict").map(str::to_ascii_lowercase).as_deref() {
        None | Some("any") => Restrict::Any,
        Some("cross") => Restrict::Cross,
        Some("both") => Restrict::Both,
        Some(_) => {
            let text = kw.str("restrict").expect("present");
            let other = flexview_core::atomspec::parse(text)?;
            Restrict::Other(resolve(s, Some(&other)))
        }
    };
    let color = match kw.str("color") {
        Some(c) => flexview_core::color::parse_color(c)
            .ok_or_else(|| CmdError::Usage(format!("unknown color \"{c}\"")))?,
        None => color,
    };
    let cmd = PairCommand {
        test: resolve(s, spec.as_ref()),
        opts: PairOptions {
            restrict,
            inter_model: flag("interModel", true)?,
            intra_mol: flag("intraMol", true)?,
            intra_res: flag("intraRes", false)?,
        },
        reveal: flag("reveal", false)?,
        select: flag("select", false)?,
        pseudobonds: flag("makePseudobonds", true)?,
        log: flag("log", false)?,
        name: kw.str("name").unwrap_or(name).to_string(),
        color,
        radius: kw.parse("radius")?.unwrap_or(radius),
        dashes: kw.parse("dashes")?.unwrap_or(6),
    };
    if cmd.test.is_empty() {
        return Err(CmdError::Failed("no atoms specified".into()));
    }
    Ok((cmd, kw))
}

/// Pseudobonds, reveal, select and the log for found pairs.
fn report(
    s: &mut Session,
    c: &PairCommand,
    pairs: &[(AtomRef, AtomRef)],
    what: &str,
    details: Vec<String>,
) {
    if c.pseudobonds {
        s.scene.set_pseudobonds(PseudobondGroup {
            name: c.name.clone(),
            color: c.color,
            radius: c.radius,
            dashes: c.dashes,
            show_distance: false,
            bonds: pairs.to_vec(),
        });
    } else {
        s.scene.pseudobonds.retain(|g| g.name != c.name);
    }
    let atoms: Vec<AtomRef> = pairs.iter().flat_map(|&(x, y)| [x, y]).collect();
    if c.reveal {
        reveal(&mut s.scene, &atoms);
    }
    if c.select {
        let mut sel = Selection::new();
        for m in s.scene.models() {
            let mut mask = vec![false; m.structure.atoms.len()];
            for &(id, a) in &atoms {
                if id == m.id {
                    mask[a as usize] = true;
                }
            }
            sel.set_mask(m.id, mask);
        }
        s.scene.selection = sel;
    }
    let summary = if pairs.is_empty() {
        format!("No {what}")
    } else {
        format!("{} {what}", pairs.len())
    };
    if c.log && !details.is_empty() {
        s.log.info(format!("{summary}\n{}", details.join("\n")));
    } else {
        s.log.info(summary);
    }
}

/// Show the atoms involved: side chains for side-chain atoms, backbone for
/// backbone atoms, whole residues otherwise (as ChimeraX `reveal`).
fn reveal(scene: &mut Scene, atoms: &[AtomRef]) {
    let mut by_model: Vec<(ModelId, Vec<u32>)> = Vec::new();
    for &(id, a) in atoms {
        match by_model.iter_mut().find(|e| e.0 == id) {
            Some(e) => e.1.push(a),
            None => by_model.push((id, vec![a])),
        }
    }
    for (id, list) in by_model {
        let Some(m) = scene.get_mut(id) else { continue };
        let st = &mut m.structure;
        for a in list {
            let r = st.atoms.residue[a as usize] as usize;
            let protein = st.residues.kind[r] == ResidueKind::Protein;
            let backbone = is_protein_backbone_atom(st.atoms.name[a as usize].as_str());
            for b in st.residues.atoms(r) {
                let bb = is_protein_backbone_atom(st.atoms.name[b].as_str());
                let name = st.atoms.name[b].as_str();
                let show = !protein || bb == backbone || (!backbone && name == "CA");
                if show {
                    st.display.atom_shown[b] = true;
                }
            }
        }
    }
}

/// `contacts spec [restrict cross|both|any|spec] [overlapCutoff -0.4]
/// [hbondAllowance 0] …` (ChimeraX).
pub fn contacts_cmd(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    pair_finder(s, a, "contacts", [34, 139, 34, 255], 0.075, -0.4, 0.0)
}

/// `clashes spec …` (ChimeraX: overlap ≥ 0.6, H-bond allowance 0.4).
pub fn clashes(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    pair_finder(s, a, "clashes", [186, 85, 211, 255], 0.15, 0.6, 0.4)
}

#[allow(clippy::too_many_arguments)]
fn pair_finder(
    s: &mut Session,
    a: &mut Args,
    what: &str,
    color: Rgba,
    radius: f32,
    cutoff: f32,
    allowance: f32,
) -> Result<(), CmdError> {
    let (c, kw) = pair_command(
        s,
        a,
        &["overlapCutoff", "hbondAllowance"],
        what,
        color,
        radius,
    )?;
    let cutoff = kw.parse("overlapCutoff")?.unwrap_or(cutoff);
    let allowance = kw.parse("hbondAllowance")?.unwrap_or(allowance);
    let found = contacts(&s.scene, &c.test, &c.opts, cutoff, allowance);
    let pairs: Vec<(AtomRef, AtomRef)> = found.iter().map(|x| (x.a, x.b)).collect();
    let details = found
        .iter()
        .map(|x| {
            format!(
                "{}  {}  overlap {:.3}  distance {:.3}",
                atom_label(&s.scene, x.a),
                atom_label(&s.scene, x.b),
                x.overlap,
                x.distance
            )
        })
        .collect();
    report(s, &c, &pairs, what, details);
    Ok(())
}

/// `hbonds spec [restrict …] [distSlop 0.4] [angleSlop 20] …`.
pub fn hbonds_cmd(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let (c, kw) = pair_command(
        s,
        a,
        &["distSlop", "angleSlop"],
        "hbonds",
        [0, 191, 255, 255],
        0.075,
    )?;
    let found = hbonds(
        &s.scene,
        &c.test,
        &c.opts,
        kw.parse("distSlop")?.unwrap_or(0.4),
        kw.parse("angleSlop")?.unwrap_or(20.0),
    );
    let pairs: Vec<(AtomRef, AtomRef)> = found.iter().map(|x| (x.0, x.1)).collect();
    let details = found
        .iter()
        .map(|x| {
            format!(
                "{} (donor)  {} (acceptor)  {:.3}",
                atom_label(&s.scene, x.0),
                atom_label(&s.scene, x.1),
                x.2
            )
        })
        .collect();
    report(s, &c, &pairs, "hydrogen bonds found", details);
    Ok(())
}

/// `~contacts`, `~clashes`, `~hbonds` [name n]: remove their lines.
pub fn remove_named(s: &mut Session, a: &mut Args, default: &str) -> Result<(), CmdError> {
    let kw = a.keywords(&["name"])?;
    let name = kw.str("name").unwrap_or(default).to_string();
    s.scene.pseudobonds.retain(|g| g.name != name);
    Ok(())
}
