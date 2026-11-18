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
    /// `frequency true`: per-residue fraction of models in contact,
    /// stored as a residue attribute (`contact_frequency`, …).
    frequency: bool,
}

const PAIR_KEYS: [&str; 13] = [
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
    "frequency",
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
    let frequency = flag("frequency", false)?;
    let cmd = PairCommand {
        test: resolve(s, spec.as_ref()),
        opts: PairOptions {
            restrict,
            // Frequencies count contacts within each model (complex).
            inter_model: !frequency && flag("interModel", true)?,
            intra_mol: flag("intraMol", true)?,
            intra_res: flag("intraRes", false)?,
        },
        reveal: flag("reveal", false)?,
        select: flag("select", false)?,
        pseudobonds: flag("makePseudobonds", !frequency)?,
        log: flag("log", false)?,
        name: kw.str("name").unwrap_or(name).to_string(),
        color,
        radius: kw.parse("radius")?.unwrap_or(radius),
        dashes: kw.parse("dashes")?.unwrap_or(6),
        frequency,
    };
    if cmd.test.is_empty() {
        return Err(CmdError::Failed("no atoms specified".into()));
    }
    Ok((cmd, kw))
}

/// `frequency true`: for each residue position (chain, number, insertion
/// code), the fraction of the specified models in which it is in a found
/// pair, as residue attribute `attr` of every specified model (0 where
/// never in contact). Logs the most frequent positions.
fn frequency(s: &mut Session, c: &PairCommand, pairs: &[(AtomRef, AtomRef)], attr: &str) {
    use std::collections::{HashMap, HashSet};
    type Key = (String, i32, u8);
    let key = |st: &flexview_core::Structure, r: usize| -> Key {
        (
            st.chains.id[st.residues.chain[r] as usize]
                .as_str()
                .trim()
                .to_string(),
            st.residues.number[r],
            st.residues.insertion[r],
        )
    };
    let models: Vec<ModelId> = c.test.models();
    // Residues in contact, per model.
    let mut hit: HashMap<ModelId, HashSet<usize>> = HashMap::new();
    for &(x, y) in pairs {
        for (id, a) in [x, y] {
            if let Some(m) = s.scene.get(id) {
                hit.entry(id)
                    .or_default()
                    .insert(m.structure.atoms.residue[a as usize] as usize);
            }
        }
    }
    // Per position: models having it, models with it in contact.
    let mut seen: HashMap<Key, (u32, u32, String)> = HashMap::new();
    for &id in &models {
        let Some(m) = s.scene.get(id) else { continue };
        let st = &m.structure;
        let mask = c.test.mask(id).unwrap_or(&[]);
        let in_contact = hit.get(&id);
        for r in 0..st.residues.len() {
            if !st
                .residues
                .atoms(r)
                .any(|a| mask.get(a).copied().unwrap_or(false))
                && !in_contact.is_some_and(|h| h.contains(&r))
            {
                continue;
            }
            let e = seen
                .entry(key(st, r))
                .or_insert_with(|| (0, 0, st.residues.name[r].as_str().to_string()));
            e.0 += 1;
            if in_contact.is_some_and(|h| h.contains(&r)) {
                e.1 += 1;
            }
        }
    }
    let freq = |k: &Key| seen.get(k).map(|&(n, h, _)| h as f32 / n.max(1) as f32);
    for &id in &models {
        let Some(m) = s.scene.get_mut(id) else {
            continue;
        };
        let st = &mut m.structure;
        let values: Vec<f32> = (0..st.residues.len())
            .map(|r| freq(&key(st, r)).unwrap_or(f32::NAN))
            .collect();
        st.residue_attrs.insert(attr.to_string(), values);
    }
    let mut top: Vec<(&Key, &(u32, u32, String))> = seen.iter().filter(|(_, v)| v.1 > 0).collect();
    top.sort_by(|a, b| {
        let fa = a.1.1 as f32 / a.1.0 as f32;
        let fb = b.1.1 as f32 / b.1.0 as f32;
        fb.total_cmp(&fa).then(a.0.cmp(b.0))
    });
    let list: Vec<String> = top
        .iter()
        .take(10)
        .map(|((chain, num, ins), (n, h, name))| {
            let ins = if *ins == b' ' {
                String::new()
            } else {
                (*ins as char).to_string()
            };
            format!(
                "/{chain} {name} {num}{ins} {:.0}%",
                100.0 * *h as f32 / *n as f32
            )
        })
        .collect();
    s.log.info(format!(
        "{attr} over {}: {} residue positions in contact; most frequent: {}\n\
         (color byattribute {attr} to show it)",
        super::plural(models.len(), "model"),
        top.len(),
        if list.is_empty() {
            "none".to_string()
        } else {
            list.join(", ")
        }
    ));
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
    if c.frequency {
        let attr = if what == "clashes" {
            "clash_frequency"
        } else {
            "contact_frequency"
        };
        frequency(s, &c, &pairs, attr);
    }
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
    if c.frequency {
        frequency(s, &c, &pairs, "hbond_frequency");
    }
    Ok(())
}

/// `~contacts`, `~clashes`, `~hbonds` [name n]: remove their lines.
pub fn remove_named(s: &mut Session, a: &mut Args, default: &str) -> Result<(), CmdError> {
    let kw = a.keywords(&["name"])?;
    let name = kw.str("name").unwrap_or(default).to_string();
    s.scene.pseudobonds.retain(|g| g.name != name);
    Ok(())
}

/// Atoms of a selection for area calculations: references, scene
/// positions and radii (van der Waals + probe).
struct AreaAtoms {
    refs: Vec<AtomRef>,
    centers: Vec<Vec3>,
    radii: Vec<f32>,
}

fn area_atoms(scene: &Scene, sel: &Selection, probe: f32, keep_water: bool) -> AreaAtoms {
    let mut out = AreaAtoms {
        refs: Vec::new(),
        centers: Vec::new(),
        radii: Vec::new(),
    };
    for (id, mask) in sel.iter() {
        let Some(m) = scene.get(id) else { continue };
        let st = &m.structure;
        for (a, &on) in mask.iter().enumerate() {
            let r = st.atoms.residue[a] as usize;
            if on && (keep_water || st.residues.kind[r] != ResidueKind::Water) {
                out.refs.push((id, a as u32));
                out.centers.push(m.scene_coord(a));
                out.radii
                    .push(st.atoms.element[a].data().vdw_radius + probe);
            }
        }
    }
    out
}

/// Five significant digits (ChimeraX's area precision).
fn g5(v: f32) -> String {
    let digits = if v.abs() < 1.0 {
        5
    } else {
        (4 - v.abs().log10().floor() as i32).max(0) as usize
    };
    let s = format!("{v:.digits$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

fn count_atoms(n: usize) -> String {
    format!("{n} atom{}", if n == 1 { "" } else { "s" })
}

/// `measure sasa [spec] [probeRadius 1.4] [sum spec]` (ChimeraX).
pub fn measure_sasa(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let (spec, name) = match a.spec_with_text()? {
        Some((spec, text)) => (Some(spec), text),
        None => (None, "all atoms".to_string()),
    };
    let kw = a.keywords(&["probeRadius", "sum"])?;
    let probe: f32 = kw.parse("probeRadius")?.unwrap_or(1.4);
    let sel = resolve(s, spec.as_ref());
    let atoms = area_atoms(&s.scene, &sel, probe, true);
    if atoms.refs.is_empty() {
        return Err(CmdError::Failed("no atoms specified".into()));
    }
    let areas = flexview_core::sasa::sphere_areas(&atoms.centers, &atoms.radii);
    let total: f32 = areas.iter().sum();
    s.log.info(format!(
        "Solvent accessible area for {name} ({}) = {}",
        count_atoms(atoms.refs.len()),
        g5(total)
    ));
    if let Some(sum_text) = kw.str("sum") {
        let part = resolve(s, Some(&flexview_core::atomspec::parse(sum_text)?));
        let mut n = 0;
        let mut area = 0.0;
        for (r, v) in atoms.refs.iter().zip(&areas) {
            if part.mask(r.0).is_some_and(|m| m[r.1 as usize]) {
                n += 1;
                area += v;
            }
        }
        s.log.info(format!(
            "Solvent accessible area for {sum_text} ({}) of {name} ({}) = {}",
            count_atoms(n),
            count_atoms(atoms.refs.len()),
            g5(area)
        ));
    }
    Ok(())
}

/// `measure buriedarea spec withAtoms2 spec [probeRadius 1.4]` (ChimeraX):
/// accessible area lost when the two sets come together, halved.
pub fn measure_buried(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let (spec, first) = a
        .spec_with_text()?
        .ok_or_else(|| CmdError::Usage("give the first atoms".into()))?;
    let kw = a.keywords(&["withAtoms2", "probeRadius"])?;
    let other = kw
        .str("withAtoms2")
        .ok_or_else(|| CmdError::Usage("give the second atoms with withAtoms2".into()))?
        .to_string();
    let probe: f32 = kw.parse("probeRadius")?.unwrap_or(1.4);
    let s1 = resolve(s, Some(&spec));
    let s2 = resolve(s, Some(&flexview_core::atomspec::parse(&other)?));
    let a1 = area_atoms(&s.scene, &s1, probe, false);
    let a2 = area_atoms(&s.scene, &s2, probe, false);
    if a1.refs.is_empty() || a2.refs.is_empty() {
        return Err(CmdError::Failed("no atoms specified".into()));
    }
    let sum = |v: Vec<f32>| v.iter().sum::<f32>();
    let area1 = sum(flexview_core::sasa::sphere_areas(&a1.centers, &a1.radii));
    let area2 = sum(flexview_core::sasa::sphere_areas(&a2.centers, &a2.radii));
    let centers: Vec<Vec3> = a1.centers.iter().chain(&a2.centers).copied().collect();
    let radii: Vec<f32> = a1.radii.iter().chain(&a2.radii).copied().collect();
    let both = sum(flexview_core::sasa::sphere_areas(&centers, &radii));
    s.log.info(format!(
        "Buried area between {first} and {other} = {}\n\
         area of {first} = {}, area of {other} = {}, area of both = {}",
        g5(0.5 * (area1 + area2 - both)),
        g5(area1),
        g5(area2),
        g5(both)
    ));
    Ok(())
}

/// A chain's atoms for `interfaces`.
struct ChainGroup {
    name: String,
    atoms: AreaAtoms,
    lo: Vec3,
    hi: Vec3,
}

/// One chain pair: indices, buried area, atoms that lost area.
type BuriedPair = (usize, usize, f32, Vec<(AtomRef, f32)>);

/// `interfaces [spec] [probeRadius 1.4] [areaCutoff 300]
/// [interfaceResidueAreaCutoff 15] [select false]` (ChimeraX): buried
/// areas between chains (also across models), largest first.
pub fn interfaces(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    use rayon::prelude::*;
    let spec = a.spec()?;
    let kw = a.keywords(&[
        "probeRadius",
        "areaCutoff",
        "interfaceResidueAreaCutoff",
        "select",
    ])?;
    let probe: f32 = kw.parse("probeRadius")?.unwrap_or(1.4);
    let cutoff: f32 = kw.parse("areaCutoff")?.unwrap_or(300.0);
    let res_cutoff: f32 = kw.parse("interfaceResidueAreaCutoff")?.unwrap_or(15.0);
    let select = kw
        .str("select")
        .map(parse_bool)
        .transpose()?
        .unwrap_or(false);
    let sel = resolve(s, spec.as_ref());
    // One group per (model, chain ID), water left out.
    let mut groups: Vec<ChainGroup> = Vec::new();
    for (id, mask) in sel.iter() {
        let Some(m) = s.scene.get(id) else { continue };
        let st = &m.structure;
        let mut by_chain: Vec<(String, Vec<bool>)> = Vec::new();
        for (at, &on) in mask.iter().enumerate() {
            if !on {
                continue;
            }
            let r = st.atoms.residue[at] as usize;
            let chain = st.chains.id[st.residues.chain[r] as usize]
                .as_str()
                .trim()
                .to_string();
            let k = match by_chain.iter().position(|(c, _)| *c == chain) {
                Some(k) => k,
                None => {
                    by_chain.push((chain, vec![false; mask.len()]));
                    by_chain.len() - 1
                }
            };
            by_chain[k].1[at] = true;
        }
        for (chain, cmask) in by_chain {
            let mut csel = Selection::new();
            csel.set_mask(id, cmask);
            let atoms = area_atoms(&s.scene, &csel, probe, false);
            if atoms.refs.is_empty() {
                continue;
            }
            let lo = atoms
                .centers
                .iter()
                .fold(Vec3::splat(f32::INFINITY), |a, &b| a.min(b));
            let hi = atoms
                .centers
                .iter()
                .fold(Vec3::splat(f32::NEG_INFINITY), |a, &b| a.max(b));
            groups.push(ChainGroup {
                name: format!("{id}/{chain}"),
                atoms,
                lo,
                hi,
            });
        }
    }
    if groups.len() < 2 {
        return Err(CmdError::Failed(
            "interfaces needs at least two chains".into(),
        ));
    }
    let alone: Vec<Vec<f32>> = groups
        .par_iter()
        .map(|g| flexview_core::sasa::sphere_areas(&g.atoms.centers, &g.atoms.radii))
        .collect();
    let reach = Vec3::splat(2.0 * (2.3 + probe));
    let pairs: Vec<(usize, usize)> = (0..groups.len())
        .flat_map(|i| (i + 1..groups.len()).map(move |j| (i, j)))
        .filter(|&(i, j)| {
            let (a, b) = (&groups[i], &groups[j]);
            (a.lo - reach).cmple(b.hi).all() && (b.lo - reach).cmple(a.hi).all()
        })
        .collect();
    let results: Vec<BuriedPair> = pairs
        .par_iter()
        .map(|&(i, j)| {
            let (a, b) = (&groups[i].atoms, &groups[j].atoms);
            let centers: Vec<Vec3> = a.centers.iter().chain(&b.centers).copied().collect();
            let radii: Vec<f32> = a.radii.iter().chain(&b.radii).copied().collect();
            let both = flexview_core::sasa::sphere_areas(&centers, &radii);
            let before = alone[i].iter().chain(&alone[j]);
            let refs = a.refs.iter().chain(&b.refs);
            let lost: Vec<(AtomRef, f32)> = refs
                .zip(before.zip(&both).map(|(x, y)| x - y))
                .filter(|(_, d)| *d > 0.0)
                .map(|(r, d)| (*r, d))
                .collect();
            let buried = 0.5 * lost.iter().map(|(_, d)| d).sum::<f32>();
            (i, j, buried, lost)
        })
        .collect();
    let mut found: Vec<&BuriedPair> = results.iter().filter(|r| r.2 >= cutoff).collect();
    found.sort_by(|x, y| y.2.total_cmp(&x.2));
    let list: Vec<String> = found
        .iter()
        .map(|(i, j, area, _)| format!("{} {} {:.0}", groups[*i].name, groups[*j].name, area))
        .collect();
    s.log
        .info(format!("{} buried areas: {}", found.len(), list.join(", ")));
    if select {
        // Residues burying at least the residue cutoff in a reported pair.
        let mut residue_area: std::collections::HashMap<(ModelId, u32), f32> = Default::default();
        for (_, _, _, lost) in &found {
            for &((id, at), d) in lost {
                let r = s
                    .scene
                    .get(id)
                    .map_or(0, |m| m.structure.atoms.residue[at as usize]);
                *residue_area.entry((id, r)).or_default() += d;
            }
        }
        let mut sel = Selection::new();
        for m in s.scene.models() {
            let st = &m.structure;
            let mask: Vec<bool> = (0..st.atoms.len())
                .map(|at| {
                    residue_area
                        .get(&(m.id, st.atoms.residue[at]))
                        .is_some_and(|&v| v >= res_cutoff)
                })
                .collect();
            sel.set_mask(m.id, mask);
        }
        let n = sel.atom_count();
        s.scene.selection = sel;
        s.log.info(format!("Selected {n} interface atoms"));
    }
    Ok(())
}
