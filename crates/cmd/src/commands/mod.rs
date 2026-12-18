//! Command table and shared helpers. One module per command family.

mod align;
mod alphafold;
mod attrs;
mod cluster;
mod color;
mod display;
mod files;
mod fitmap;
mod graphics;
mod label;
mod loops;
mod matchmaker;
mod measure;
mod misc;
mod morph;
mod select;
mod series;
mod user;

pub(crate) use attrs::load as load_attributes;
pub(crate) use files::natural_cmp;
pub(crate) use loops::for_line;
pub(crate) use surface::compute as compute_surfaces;
pub(crate) use user::{alias_line, expand_alias};
mod ss;
mod surface;
mod sym;
mod view;
mod volume;

use flexview_core::atomspec::{Keyword, Spec};
use flexview_core::{ModelId, Selection};

use crate::args::Args;
use crate::{CmdError, Session};

pub type Handler = fn(&mut Session, &mut Args) -> Result<(), CmdError>;

pub struct CommandDef {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub usage: &'static str,
    pub synopsis: &'static str,
    pub handler: Handler,
}

const fn def(
    name: &'static str,
    aliases: &'static [&'static str],
    usage: &'static str,
    synopsis: &'static str,
    handler: Handler,
) -> CommandDef {
    CommandDef {
        name,
        aliases,
        usage,
        synopsis,
        handler,
    }
}

/// All commands. Keep docs/COMMANDS.md in sync when adding one.
pub static COMMANDS: &[CommandDef] = &[
    def(
        "open",
        &[],
        "open path|glob|pdb:ID|alphafold:UniProt ...",
        "open structure files (.pdb .cif, .gz), PDB / AlphaFold DB entries, .cxc scripts or .fvs sessions",
        files::open,
    ),
    def(
        "close",
        &[],
        "close [spec]",
        "close models (all if no spec)",
        files::close,
    ),
    def(
        "save",
        &[],
        "save file.png|file.svg|file.fvs [width w] [height h] [supersample n] [traceScale 3] [bands 3] [style banded|flat|raster] [transparentBackground true|false]",
        "save an image (PNG, SVG vector graphics) or a session (.fvs)",
        files::save,
    ),
    def(
        "cd",
        &[],
        "cd [directory]",
        "change or show the working directory",
        files::cd,
    ),
    def("pwd", &[], "pwd", "show the working directory", files::pwd),
    def(
        "ls",
        &[],
        "ls [folder|pattern]",
        "list files and folders (working directory by default)",
        files::ls,
    ),
    def(
        "matchmaker",
        &["mm"],
        "matchmaker spec to spec [cutoffDistance d|none] [gapOpen n] [gapExtend n]",
        "superpose models by sequence alignment",
        matchmaker::matchmaker,
    ),
    def(
        "dssp",
        &[],
        "dssp [spec] [energyCutoff e] [minHelixLen n] [minStrandLen n] [report true|false]",
        "compute secondary structure from backbone H-bonds",
        ss::dssp,
    ),
    def(
        "align",
        &[],
        "align matchAtoms toAtoms refAtoms [cutoffDistance d|none]",
        "superpose atoms paired in order",
        align::align,
    ),
    def(
        "tile",
        &[],
        "tile [spec] [columns n] [spacingFactor f] [independentRotation true|false] | tile off [spec]",
        "arrange models in a grid",
        view::tile,
    ),
    def(
        "view",
        &[],
        "view [spec] | view orient",
        "fit the view to the spec or all shown models; orient: reset the rotation",
        view::view,
    ),
    def(
        "turn",
        &[],
        "turn [x|y|z|ax,ay,az] [angle] [frames] [models spec] [center x,y,z|spec]",
        "rotate the view or models about a screen axis (default y, 90 degrees)",
        view::turn,
    ),
    def(
        "roll",
        &[],
        "roll [axis] [angle] [frames] [models spec] [center x,y,z|spec]",
        "rotate continuously (until stop)",
        view::roll,
    ),
    def(
        "move",
        &[],
        "move x|y|z|ax,ay,az distance [frames] [models spec]",
        "shift the view or models along a screen axis",
        view::move_,
    ),
    def(
        "stop",
        &[],
        "stop",
        "stop turn/move/roll motion",
        view::stop,
    ),
    def(
        "wait",
        &[],
        "wait [frames]",
        "advance running motions (until finished)",
        view::wait,
    ),
    def(
        "color",
        &["colour"],
        "color [spec] color [atoms|cartoons] | color bfactor|bychain|byelement|byhetero|byhydrophobicity [spec] ... | color byattribute name [spec] [palette p] [range lo,hi|full] [noValueColor c] [key true]",
        "color atoms and cartoons",
        color::color,
    ),
    def(
        "rainbow",
        &[],
        "rainbow [spec] [palette p]",
        "color each chain N- to C-terminus",
        color::rainbow,
    ),
    def(
        "show",
        &["display"],
        "show [spec] [atoms|cartoons|models]",
        "show atoms, cartoons or models",
        display::show,
    ),
    def(
        "hide",
        &["~show", "~display"],
        "hide [spec] [atoms|cartoons|models]",
        "hide atoms, cartoons or models",
        display::hide,
    ),
    def(
        "cartoon",
        &[],
        "cartoon [hide] [spec] | cartoon style [spec] [width w] [thickness t] [xsection oval|rectangle|barbell] [arrows b] [arrowsHelix b] [arrowScale s] [modeHelix default|tube] [radius r|auto]",
        "show (or hide) cartoons",
        display::cartoon,
    ),
    def(
        "nucleotides",
        &["nuc"],
        "nucleotides [spec] [ladder|off]",
        "show nucleic acid bases as a ladder along the cartoon",
        display::nucleotides,
    ),
    def(
        "surface",
        &[],
        "surface [spec] [probeRadius 1.4] [gridSpacing 0.5] [resolution r] [transparency 0-1] | surface hide|close [spec]",
        "molecular surfaces (solvent excluded, or Gaussian with resolution)",
        surface::surface,
    ),
    def(
        "coulombic",
        &[],
        "coulombic [spec] [offset 1.4] [distDep true] [dielectric 4] [palette red-white-blue] [range -10,10]",
        "color molecular surfaces by electrostatic potential",
        surface::coulombic,
    ),
    def(
        "~surface",
        &[],
        "~surface [spec]",
        "hide molecular surfaces",
        surface::hide_surface,
    ),
    def(
        "transparency",
        &[],
        "transparency [spec] percent [target s]",
        "make molecular and map surfaces transparent",
        surface::transparency,
    ),
    def(
        "~tile",
        &[],
        "~tile [spec]",
        "put tiled models back where they were (tile off)",
        view::untile,
    ),
    def(
        "~cartoon",
        &[],
        "~cartoon [spec]",
        "hide cartoons",
        display::uncartoon,
    ),
    def(
        "style",
        &[],
        "style [spec] stick|ball|sphere",
        "set atom style",
        display::style,
    ),
    def(
        "select",
        &["sel"],
        "select [spec] | select clear | select add|subtract spec",
        "set the selection",
        select::select,
    ),
    def(
        "~select",
        &["unselect"],
        "~select [spec]",
        "deselect (all if no spec)",
        select::unselect,
    ),
    def(
        "set",
        &[],
        "set bgColor color | set imageDir path|none",
        "set the background color or the folder for images",
        graphics::set,
    ),
    def(
        "graphics",
        &[],
        "graphics silhouettes [true|false] [width w] [color c] [depthJump f] | graphics quality [antialias 1|4] [renderScale f] [ribbonDivisions n|auto]",
        "silhouette edges; speed/quality settings",
        graphics::graphics,
    ),
    def(
        "lighting",
        &[],
        "lighting [default|full|simple|soft|flat|toon] [intensity x] [fillIntensity x] [ambientIntensity x] [multiShadow n] [shadows true|false] [depthCue true|false] [bands n]",
        "lighting presets and intensities",
        graphics::lighting,
    ),
    def(
        "material",
        &[],
        "material [default|dull|shiny] [specular x] [exponent x]",
        "surface reflectivity (highlights)",
        graphics::material,
    ),
    def(
        "label",
        &[],
        "label [spec] [atoms|residues] [text t] [color c|auto] [size px] | label delete [spec]",
        "label residues or atoms",
        label::label,
    ),
    def(
        "~label",
        &[],
        "~label [spec] [atoms|residues]",
        "remove labels",
        label::unlabel,
    ),
    def(
        "morph",
        &[],
        "morph spec [frames 20] [method corkscrew|linear] [play true] [pauseFrames 2]",
        "frames between conformations (as submodels, played as a model series)",
        morph::morph,
    ),
    def(
        "mseries",
        &[],
        "mseries spec [step i] [pauseFrames M] [loop N] | mseries next|previous [spec] | mseries goto spec | mseries off",
        "show models one at a time",
        series::mseries,
    ),
    def(
        "~mseries",
        &[],
        "~mseries",
        "leave the model series (mseries off)",
        series::unmseries,
    ),
    def(
        "info",
        &[],
        "info models [spec] | info sequence [spec]",
        "list models with length, mean pLDDT and RMSD, or print sequences",
        series::info,
    ),
    def(
        "distance",
        &[],
        "distance spec (two atoms) | distance delete [spec]",
        "measure and show a distance",
        measure::distance,
    ),
    def(
        "~distance",
        &[],
        "~distance [spec]",
        "remove distances",
        measure::undistance,
    ),
    def(
        "angle",
        &[],
        "angle spec (three atoms)",
        "measure an angle",
        measure::angle,
    ),
    def(
        "torsion",
        &[],
        "torsion spec (four atoms)",
        "measure a dihedral angle",
        measure::torsion,
    ),
    def(
        "contacts",
        &[],
        "contacts [spec] [restrict cross|both|any|spec] [interModel true] [intraMol true] [intraRes false] [overlapCutoff -0.4] [hbondAllowance 0] [reveal false] [select false] [makePseudobonds true] [log false] [color c] [radius r] [dashes n] [name n] [frequency false]",
        "find atoms in contact (van der Waals overlap)",
        measure::contacts_cmd,
    ),
    def(
        "~contacts",
        &[],
        "~contacts [name n]",
        "remove contact lines",
        |s, a| measure::remove_named(s, a, "contacts"),
    ),
    def(
        "clashes",
        &[],
        "clashes [spec] [restrict …] [overlapCutoff 0.6] [hbondAllowance 0.4] … (as contacts)",
        "find clashing atoms",
        measure::clashes,
    ),
    def(
        "~clashes",
        &[],
        "~clashes [name n]",
        "remove clash lines",
        |s, a| measure::remove_named(s, a, "clashes"),
    ),
    def(
        "hbonds",
        &["hb"],
        "hbonds [spec] [restrict cross|both|any|spec] [interModel true] [intraMol true] [intraRes false] [distSlop 0.4] [angleSlop 20] [reveal false] [select false] [makePseudobonds true] [log false] [color c] [radius r] [dashes n] [name n] [frequency false]",
        "find hydrogen bonds",
        measure::hbonds_cmd,
    ),
    def(
        "~hbonds",
        &["~hb"],
        "~hbonds [name n]",
        "remove hydrogen bond lines",
        |s, a| measure::remove_named(s, a, "hbonds"),
    ),
    def(
        "interfaces",
        &[],
        "interfaces [spec] [probeRadius 1.4] [areaCutoff 300] [interfaceResidueAreaCutoff 15] [select false]",
        "buried areas between chains (also across models)",
        measure::interfaces,
    ),
    def(
        "volume",
        &[],
        "volume [spec] [level v | rmsLevel x | sdLevel x] [color c] [style surface|mesh] [step n] [transparency 0-1] [show|hide]",
        "show density maps: contour level, color, style",
        volume::volume,
    ),
    def(
        "fitmap",
        &[],
        "fitmap spec inMap #map [resolution r] [search n] [seed s] [maxSteps 2000]",
        "fit atoms into a density map (rigid, maximizing the map value at the atoms)",
        fitmap::fitmap,
    ),
    def(
        "molmap",
        &[],
        "molmap spec resolution [gridSpacing s] [edgePadding p] [sigmaFactor f] [cutoffRange c]",
        "simulate a density map from atoms",
        volume::molmap,
    ),
    def(
        "measure",
        &[],
        "measure mapstats [spec] | measure sasa [spec] [probeRadius 1.4] [sum spec] | measure buriedarea spec withAtoms2 spec [probeRadius 1.4]",
        "map statistics, solvent accessible and buried areas",
        volume::measure,
    ),
    def(
        "alphafold",
        &[],
        "alphafold pae [spec] [file path] [plot true|false] [colorDomains true|false] [minSize 10] [connectMaxPae 5] [cluster 0.5]",
        "predicted aligned error: plot, color domains",
        alphafold::alphafold,
    ),
    def(
        "defattr",
        &[],
        "defattr file.defattr|.csv|.tsv|.sc|.npz|.json [spec] [attrName name] [columns a,b]",
        "assign residue attributes or model scores from a file",
        attrs::defattr,
    ),
    def(
        "scores",
        &[],
        "scores [spec] [file path] [columns a,b]",
        "model scores from confidence files next to the models, or from a table",
        attrs::scores,
    ),
    def(
        "key",
        &[],
        "key [true|false] [title text] [position bottomRight|bottomLeft|topRight|topLeft]",
        "show the color key of the last palette coloring",
        attrs::key,
    ),
    def("~key", &[], "~key", "hide the color key", attrs::unkey),
    def(
        "cluster",
        &[],
        "cluster spec [cutoff 2] [alignOn spec] [pairing auto|index|sequence] [color true]",
        "group models by pairwise RMSD (scores cluster, cluster_center, …)",
        cluster::cluster,
    ),
    def(
        "watch",
        &[],
        "watch folder [pattern glob] [alignTo spec] [existing true|false] [interval 1] | watch stop [folder]",
        "open new structure files as they appear in a folder",
        crate::watch::watch,
    ),
    def(
        "for",
        &[],
        "for var in values: commands…",
        "loop over numbers (1-100, range(0,10,2)), models, words or files; {var} in the commands",
        |_, _| Ok(()),
    ),
    def(
        "alias",
        &[],
        "alias name wordlist… | alias name | alias list | alias delete name|all",
        "define a command ($1… $* arguments, $[optional$] sections)",
        |_, _| Ok(()),
    ),
    def(
        "preset",
        &[],
        "preset name | preset list",
        "apply a display preset (user presets: ~/.flexview/presets/*.cxc)",
        user::preset,
    ),
    def(
        "plot",
        &[],
        "plot [models|residues] [x] [y]",
        "score plot of two model attributes (iptm, ipae, plddt, cluster, …)",
        misc::plot,
    ),
    def(
        "ui",
        &[],
        "ui tool show|hide models|log|sequence|pae|volume|inspector|commands|plot|clusters | ui models table|cards | ui viewer new|close|reopen|next|previous|split|unsplit|side|link on|off|goto N | ui layout classic|default",
        "show or hide panels, switch or open viewer tabs",
        misc::ui,
    ),
    def("log", &[], "log clear", "manage the log", misc::log),
    def(
        "py",
        &[],
        "py python code…",
        "run a line of Python (variables persist; flexview API imported)",
        |_, _| Ok(()),
    ),
    def(
        "runscript",
        &[],
        "runscript file.py|file.cxc [args…]",
        "run a Python script (arguments in sys.argv) or command file",
        files::runscript,
    ),
    def(
        "python",
        &[],
        "python [info] | python restart | python plugins | python use path/to/python",
        "the Python used by py, runscript and plugins",
        crate::python::python,
    ),
    def(
        "sym",
        &[],
        "sym [spec] | sym [spec] assembly id | sym [spec] C<n>|D<n> [center x,y,z|spec] [axis x,y,z]",
        "list or build biological assemblies; symmetric copies",
        sym::sym,
    ),
    def(
        "unitcell",
        &[],
        "unitcell [spec] [cells nx,ny,nz]",
        "copies filling the crystal unit cell",
        sym::unitcell,
    ),
    def(
        "undo",
        &[],
        "undo",
        "undo the last command's changes to colors, display, positions, selection, graphics",
        crate::undo::undo,
    ),
    def(
        "redo",
        &[],
        "redo",
        "redo what undo undid",
        crate::undo::redo,
    ),
    def(
        "help",
        &["usage"],
        "help [command]",
        "list commands or show usage",
        misc::help,
    ),
    def("exit", &["quit"], "exit", "quit flexview", misc::exit),
];

/// The command with exactly this name or alias.
pub fn find(name: &str) -> Option<&'static CommandDef> {
    COMMANDS.iter().find(|c| {
        c.name.eq_ignore_ascii_case(name) || c.aliases.iter().any(|a| a.eq_ignore_ascii_case(name))
    })
}

/// How a typed command word matches the built-in commands.
pub enum Resolved {
    /// The name or an alias, spelled out.
    Exact(&'static CommandDef),
    /// A prefix of exactly one command (`sho` for `show`).
    Prefix(&'static CommandDef),
    /// A prefix of several commands; their names.
    Ambiguous(Vec<&'static str>),
    None,
}

/// Match a typed word: exactly, else as a prefix of a command name or alias
/// (ChimeraX allows any unambiguous abbreviation). `~` forms only match `~`
/// forms, so `hi` is `hide`, never `~hide`.
pub fn match_command(word: &str) -> Resolved {
    if let Some(c) = find(word) {
        return Resolved::Exact(c);
    }
    if word.is_empty() {
        return Resolved::None;
    }
    let w = word.to_ascii_lowercase();
    let starts =
        |s: &str| s.len() >= w.len() && s.as_bytes()[..w.len()].eq_ignore_ascii_case(w.as_bytes());
    let hits: Vec<&'static CommandDef> = COMMANDS
        .iter()
        .filter(|c| starts(c.name) || c.aliases.iter().any(|a| starts(a)))
        .collect();
    match hits.as_slice() {
        [] => Resolved::None,
        [c] => Resolved::Prefix(c),
        many => Resolved::Ambiguous(many.iter().map(|c| c.name).collect()),
    }
}

/// [`match_command`] as a result: the command, or the error to show.
pub fn lookup(word: &str) -> Result<&'static CommandDef, crate::CmdError> {
    match match_command(word) {
        Resolved::Exact(c) | Resolved::Prefix(c) => Ok(c),
        Resolved::Ambiguous(names) => Err(ambiguous(word, &names)),
        Resolved::None => Err(crate::CmdError::UnknownCommand(word.to_string())),
    }
}

pub(crate) fn ambiguous(word: &str, names: &[&str]) -> crate::CmdError {
    crate::CmdError::Failed(format!(
        "ambiguous command \"{word}\": could be {}",
        names.join(", ")
    ))
}

/// Resolve an optional spec; no spec means every atom of every model.
pub(crate) fn resolve(session: &Session, spec: Option<&Spec>) -> Selection {
    match spec {
        Some(s) => s.resolve(&session.scene),
        None => Spec::Keyword(Keyword::All).resolve(&session.scene),
    }
}

pub(crate) fn require_models(sel: &Selection) -> Result<Vec<ModelId>, CmdError> {
    let ids = sel.models();
    if ids.is_empty() {
        return Err(CmdError::Failed(
            "no atoms specified (or no models open)".into(),
        ));
    }
    Ok(ids)
}

/// "#1-3,5" style compact list for log messages; submodels as "#2.1-20".
pub fn id_list(ids: &[ModelId]) -> String {
    // Group by top-level number, then compress consecutive numbers.
    let ranges = |nums: &[u32]| {
        let mut parts = Vec::new();
        let mut i = 0;
        while i < nums.len() {
            let mut j = i;
            while j + 1 < nums.len() && nums[j + 1] == nums[j] + 1 {
                j += 1;
            }
            parts.push(if i == j {
                nums[i].to_string()
            } else {
                format!("{}-{}", nums[i], nums[j])
            });
            i = j + 1;
        }
        parts.join(",")
    };
    let tops: Vec<u32> = ids.iter().filter(|i| i.sub == 0).map(|i| i.top).collect();
    let mut groups: Vec<String> = Vec::new();
    if !tops.is_empty() {
        groups.push(format!("#{}", ranges(&tops)));
    }
    let mut subs: Vec<ModelId> = ids.iter().copied().filter(|i| i.sub != 0).collect();
    subs.sort();
    for chunk in subs.chunk_by(|a, b| a.top == b.top) {
        let nums: Vec<u32> = chunk.iter().map(|i| i.sub).collect();
        groups.push(format!("#{}.{}", chunk[0].top, ranges(&nums)));
    }
    groups.join(" ")
}

pub(crate) fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_lists() {
        let ids: Vec<ModelId> = [1, 2, 3, 5, 7, 8].into_iter().map(ModelId::new).collect();
        assert_eq!(id_list(&ids), "#1-3,5,7-8");
        let mut ids: Vec<ModelId> = (1..=20).map(|i| ModelId::sub(2, i)).collect();
        ids.push(ModelId::new(1));
        assert_eq!(id_list(&ids), "#1 #2.1-20");
    }

    #[test]
    fn names_are_unique() {
        let mut all: Vec<String> = COMMANDS
            .iter()
            .flat_map(|c| std::iter::once(c.name).chain(c.aliases.iter().copied()))
            .map(str::to_lowercase)
            .collect();
        let n = all.len();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), n);
    }
}
