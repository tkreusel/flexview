//! flexview-cmd: the command language.
//!
//! Every user action (typed, scripted, or triggered by a GUI widget) goes
//! through [`run`] as command text, mirroring ChimeraX. That keeps the GUI
//! thin, makes everything scriptable and lets tests drive the program
//! without a window. Command syntax is documented in docs/COMMANDS.md.
//!
//! Commands mutate the [`Session`]. Things only the app can do (quitting)
//! are queued as [`Effect`]s for the app to carry out. Rendering images
//! goes through an [`ImageSaver`] the front end installs, so `save` runs in
//! order with the commands around it (`save a.png; turn y 90; save b.png`)
//! while this crate stays free of GPU code.

pub mod args;
mod commands;
pub mod log;
pub mod python;
mod session_file;
pub mod settings;
pub mod undo;
pub mod watch;

use std::path::{Path, PathBuf};

use flexview_core::Scene;
use flexview_core::atomspec::SpecError;
use thiserror::Error;

pub use commands::{COMMANDS, CommandDef, Resolved, id_list, lookup, match_command};
pub use log::{Level, Log};

pub struct Session {
    pub scene: Scene,
    pub log: Log,
    /// Relative paths in commands resolve against this (`cd` changes it).
    pub cwd: PathBuf,
    /// Downloads from `open pdb:…` / `alphafold:…` are kept here.
    pub fetch_cache: PathBuf,
    /// User settings: `startup.cxc`, `presets/*.cxc` (`$FLEXVIEW_HOME` or
    /// `~/.flexview`).
    pub config_dir: PathBuf,
    /// Preferences kept across runs (`set imageDir`).
    pub settings: settings::Settings,
    /// `alias name wordlist` definitions.
    pub aliases: std::collections::BTreeMap<String, String>,
    /// Folders `watch` opens new files from (polled by the app).
    pub watches: Vec<watch::Watch>,
    pub effects: Vec<Effect>,
    /// Renders images for `save`; installed by the app (window or headless).
    pub image_saver: Option<Box<dyn ImageSaver>>,
    /// Python helper process, started on first use (`py`, `runscript`).
    python: Option<std::rc::Rc<python::Bridge>>,
    /// Interpreter to use instead of [`python::find_python`]'s choice.
    pub python_path: Option<PathBuf>,
    /// Commands added by plugins (`~/.flexview/plugins/*.py`).
    pub plugin_commands: std::collections::BTreeMap<String, python::PluginCommand>,
    plugins_loaded: bool,
    /// `undo` / `redo` steps of logged commands.
    pub undo: undo::UndoStack,
    /// Pairwise RMSDs of the last `cluster`, for the heatmap window.
    pub cluster_matrix: Option<std::sync::Arc<ClusterMatrix>>,
}

/// Result of `cluster`: models in cluster order and their RMSDs.
#[derive(Clone, Debug, PartialEq)]
pub struct ClusterMatrix {
    /// Models, grouped by cluster (largest first), center first in each.
    pub ids: Vec<flexview_core::ModelId>,
    /// RMSD (Å) between `ids[i]` and `ids[j]` at `i * n + j`.
    pub rmsd: Vec<f32>,
    /// Index in `ids` where each cluster starts.
    pub starts: Vec<usize>,
    pub cutoff: f32,
}

/// An image to render, as given to `save`. Missing width/height are filled
/// in by the saver from the window size, keeping its aspect ratio.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageRequest {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub supersample: u32,
}

/// How `save x.svg` draws surfaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SvgStyle {
    /// Flat shade bands from the lighting, ambient occlusion included.
    Banded,
    /// One flat color per residue / atom.
    Flat,
    /// Vector outlines over an embedded image of the render.
    Raster,
}

/// A vector image to render, as given to `save x.svg`.
#[derive(Clone, Debug, PartialEq)]
pub struct SvgRequest {
    /// Output size (and supersampling of the `raster` image).
    pub image: ImageRequest,
    /// Trace pixels per output pixel.
    pub trace_scale: u32,
    pub bands: u32,
    pub style: SvgStyle,
    /// Leave out the background rectangle.
    pub transparent_background: bool,
}

/// Something that can render the scene to an image file.
pub trait ImageSaver {
    fn save_image(&mut self, scene: &Scene, path: &Path, req: &ImageRequest) -> Result<(), String>;

    /// Write an SVG; returns a summary line for the log.
    fn save_svg(
        &mut self,
        _scene: &Scene,
        _path: &Path,
        _req: &SvgRequest,
    ) -> Result<String, String> {
        Err("this front end cannot export SVG".into())
    }
}

impl Session {
    pub fn new() -> Self {
        Session {
            scene: Scene::new(),
            log: Log::default(),
            cwd: std::env::current_dir().unwrap_or_default(),
            fetch_cache: flexview_io::fetch::default_cache_dir(),
            config_dir: default_config_dir(),
            settings: settings::load(&default_config_dir()),
            aliases: Default::default(),
            watches: Vec::new(),
            effects: Vec::new(),
            image_saver: None,
            python: None,
            python_path: None,
            plugin_commands: Default::default(),
            plugins_loaded: false,
            undo: Default::default(),
            cluster_matrix: None,
        }
    }

    pub fn resolve_path(&self, p: &str) -> PathBuf {
        let path = PathBuf::from(p);
        if path.is_absolute() {
            path
        } else {
            self.cwd.join(path)
        }
    }
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

/// Requests from commands that need the app (renderer, window).
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Quit,
    /// Show or hide a tool panel (`ui tool show|hide name`).
    Tool {
        tool: Tool,
        show: bool,
    },
    /// Model panel as metrics table (`ui models table`) or cards.
    ModelTable(bool),
    /// Viewer tabs (`ui viewer new|close|…`), applied after the command line ends.
    Viewer(ViewerOp),
    /// Window layout: `true` is the classic (legacy) one, `false` the default.
    ClassicLayout(bool),
    /// Show the PAE plot of a model (`alphafold pae`).
    PaePlot(flexview_core::ModelId),
    /// Show the score plot with these axes (`plot x y`).
    ScorePlot {
        residues: bool,
        x: Option<String>,
        y: Option<String>,
    },
}

/// What `ui viewer` does to the viewer tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewerOp {
    New,
    /// Close the active viewer (the last one stays).
    Close,
    Reopen,
    Next,
    Previous,
    /// Split the editor: an empty viewer on the right (or a new one in the
    /// other group when already split).
    Split,
    /// Join the two groups into one.
    Unsplit,
    /// Move the active viewer to the other group.
    Side,
    /// Link the cameras of the two viewers.
    Link(bool),
    /// Show viewer number n (1 is the first tab).
    Goto(usize),
}

/// Panels the app can show (`ui tool`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Models,
    Log,
    Sequence,
    Pae,
    Volume,
    /// The right-hand panel with display, look, arrange and analyze controls.
    Inspector,
    /// The searchable command reference window.
    Commands,
    /// The score plot (model attributes against each other).
    Plot,
    /// The RMSD heatmap of the last `cluster`.
    Clusters,
}

impl Tool {
    pub fn parse(name: &str) -> Option<Tool> {
        Some(match name.to_ascii_lowercase().as_str() {
            "models" | "model panel" => Tool::Models,
            "log" => Tool::Log,
            "sequence" | "sequences" | "sequence viewer" => Tool::Sequence,
            "pae" | "pae plot" | "alphafold error plot" => Tool::Pae,
            "volume" | "volume viewer" | "maps" => Tool::Volume,
            "inspector" | "properties" => Tool::Inspector,
            "commands" | "command reference" | "reference" => Tool::Commands,
            "plot" | "score plot" | "scores" => Tool::Plot,
            "clusters" | "cluster" | "rmsd matrix" => Tool::Clusters,
            _ => return None,
        })
    }
}

#[derive(Debug, Error)]
pub enum CmdError {
    #[error("unknown command \"{0}\"")]
    UnknownCommand(String),
    #[error("{0}")]
    Usage(String),
    #[error(transparent)]
    Spec(#[from] SpecError),
    #[error("{0}")]
    Failed(String),
}

/// Run one line of commands separated by `;`. Stops at the first error.
/// The caller is responsible for echoing the command and logging the error.
pub fn run(session: &mut Session, text: &str) -> Result<(), CmdError> {
    run_depth(session, text, 0)
}

/// `$FLEXVIEW_HOME`, else `~/.flexview`.
pub fn default_config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("FLEXVIEW_HOME") {
        return PathBuf::from(dir);
    }
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map_or_else(|| PathBuf::from("."), PathBuf::from)
        .join(".flexview")
}

/// Aliases may use other aliases, up to this depth.
const MAX_ALIAS_DEPTH: usize = 16;

fn run_depth(session: &mut Session, text: &str, depth: usize) -> Result<(), CmdError> {
    // An alias definition (`alias name def; more`) keeps its semicolons;
    // `alias list` / `alias delete …` split like other commands.
    let mut words = text.split_whitespace();
    let first = words.next().unwrap_or("");
    let second = words.next().unwrap_or("");
    let defines = words.next().is_some() && !matches!(second, "list" | "delete");
    if first.eq_ignore_ascii_case("alias") && defines {
        return commands::alias_line(session, text);
    }
    for cmd in args::split_commands(text) {
        // `for …` takes the rest of the line, semicolons included.
        // So does `py …` (Python uses `;` too).
        let offset = cmd.as_ptr() as usize - text.as_ptr() as usize;
        if first_word_is(cmd, "for") {
            return commands::for_line(session, &text[offset..], depth);
        }
        if first_word_is(cmd, "py") {
            return python::py_line(session, &text[offset..]);
        }
        run_one(session, cmd, depth)?;
    }
    Ok(())
}

fn first_word_is(text: &str, word: &str) -> bool {
    text.split_whitespace()
        .next()
        .is_some_and(|w| w.eq_ignore_ascii_case(word))
}

/// [`run`], plus echo of the command and error into the log. This is what
/// interactive front ends call.
pub fn run_logged(session: &mut Session, text: &str) -> bool {
    session.log.command(text);
    let first = text.split_whitespace().next().unwrap_or("");
    let is_undo = commands::find(first)
        .or_else(|| match commands::match_command(first) {
            commands::Resolved::Prefix(c) => Some(c),
            _ => None,
        })
        .is_some_and(|c| matches!(c.name, "undo" | "redo"));
    let before = (!is_undo).then(|| session.undo.before(&session.scene));
    let result = run(session, text);
    if let Some(b) = before {
        session.undo.after(b, text, &session.scene);
    }
    match result {
        Ok(()) => true,
        Err(e) => {
            session.log.error(e.to_string());
            false
        }
    }
}

fn run_one(session: &mut Session, text: &str, depth: usize) -> Result<(), CmdError> {
    let toks = args::tokenize(text)?;
    let Some((name, rest)) = toks.split_first() else {
        return Ok(());
    };
    if name.eq_ignore_ascii_case("alias") {
        return commands::alias_line(session, text);
    }
    if let Some(def) = session.aliases.get(name).cloned() {
        if depth >= MAX_ALIAS_DEPTH {
            return Err(CmdError::Failed(format!(
                "alias \"{name}\" nested more than {MAX_ALIAS_DEPTH} deep"
            )));
        }
        let expanded = commands::expand_alias(&def, rest)?;
        return run_depth(session, &expanded, depth + 1);
    }
    // A plugin command that is already known by this name goes before an
    // abbreviation of a built-in one.
    let plugin = session.plugin_commands.contains_key(name.as_str());
    let def = match commands::match_command(name) {
        commands::Resolved::Exact(def) => def,
        commands::Resolved::Prefix(def) if !plugin => def,
        commands::Resolved::Ambiguous(names) if !plugin => {
            return Err(commands::ambiguous(name, &names));
        }
        _ => {
            // Not built in: a plugin command? Its function gets the raw text.
            let trimmed = text.trim_start();
            let args = trimmed[trimmed.find(char::is_whitespace).unwrap_or(trimmed.len())..].trim();
            return python::plugin_command(session, name, args);
        }
    };
    let mut a = args::Args::new(rest.to_vec());
    (def.handler)(session, &mut a).map_err(|e| match e {
        CmdError::Usage(msg) => CmdError::Usage(format!("{msg}\nUsage: {}", def.usage)),
        other => other,
    })
}
