//! Window layout, modeled on VS Code: a title bar (menus, search box,
//! layout toggles), an activity bar with the side bar views (Explorer,
//! Models), the editor area with the 3D view and its actions, a secondary
//! side bar on the right (Inspector), a panel at the bottom (command line
//! and log, sequence viewer, score plot) and a status bar. Region edges
//! are dragged to resize; dragging past the minimum collapses a region,
//! dragging its edge (or double-clicking it) brings it back.
//!
//! The GUI never mutates the scene directly for user-visible actions; it
//! issues commands (`show #2 models`, `view #3`, `open "..."`) so that the
//! log records everything and scripts can reproduce it. Camera dragging and
//! slider previews (one command on release) are the exceptions.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Frame, Key, KeyboardShortcut, Layout,
    Margin, Modifiers, Rangef, RichText, Sense, Stroke, UiBuilder, Vec2,
};
use flexview_cmd::{COMMANDS, Effect, Level, Session, Tool, run_logged};
use flexview_gfx::Renderer;

mod classic;

/// The app icon (256 px PNG): window icon and title bar logo.
pub const ICON_PNG: &[u8] = include_bytes!("../../../assets/icon/png/256.png");

use crate::dialogs::{CommandReference, DialogAction, ExportDialog, FetchDialog, WatchDialog};
use crate::explorer::{self, Explorer};
use crate::icons::{self, Icon};
use crate::inspector::Inspector;
use crate::models::ModelPanel;
use crate::palette::{AppAction, Palette, Pick};
use crate::saver::WindowSaver;
use crate::tabs::{TabEvent, Tabs};
use crate::theme::{self, ACCENT, ACCENT_TEXT, PANEL, TEXT, TEXT_BRIGHT, TEXT_FAINT, TEXT_WEAK};
use crate::viewport::Viewport;
use crate::widgets::{self, Target, cmd, menu_cmd, quoted, tool_button};

pub(crate) const OPEN_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
pub(crate) const OPEN_FOLDER_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::O);
pub(crate) const SAVE_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
pub(crate) const EXPORT_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::S);
pub(crate) const FETCH_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, Key::F);
pub(crate) const INSPECTOR_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, Key::I);
pub(crate) const QUICK_OPEN_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, Key::P);
pub(crate) const PALETTE_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::P);
pub(crate) const SIDEBAR_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, Key::B);
pub(crate) const EXPLORER_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::E);
pub(crate) const MODELS_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::M);
pub(crate) const PANEL_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, Key::J);
pub(crate) const TERMINAL_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, Key::Backtick);
/// Ctrl+Ö on a German keyboard (VS Code's key for the terminal there): egui reports
/// the key by its position, the one of `;` on a US keyboard.
pub(crate) const TERMINAL_ALT_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, Key::Semicolon);
pub(crate) const NEW_VIEWER_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, Key::T);
pub(crate) const CLOSE_VIEWER_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, Key::W);
pub(crate) const REOPEN_VIEWER_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::T);
pub(crate) const SPLIT_VIEWER_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, Key::Backslash);
pub(crate) const NEXT_VIEWER_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, Key::Tab);
pub(crate) const PREV_VIEWER_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Tab);
const CMD_ID: &str = "command_line";

/// Narrowest side bar / inspector: what their content needs (a narrower panel
/// pushes the content out of it). Dragging further hides them (below the
/// `*_CLOSE_BELOW` width), so the region sticks at its minimum first.
const SIDEBAR_MIN: f32 = 170.0;
const SIDEBAR_CLOSE_BELOW: f32 = 80.0;
const INSPECTOR_MIN: f32 = 270.0;
const INSPECTOR_CLOSE_BELOW: f32 = 110.0;
/// Least height of the bottom panel: its tab row and the command line fit.
const PANEL_MIN: f32 = 100.0;
/// Dragging the panel's edge below this height hides it.
const PANEL_CLOSE_BELOW: f32 = 60.0;
/// Room left for the 3D view when a region is dragged wide.
const VIEW_MIN_W: f32 = 240.0;
const VIEW_MIN_H: f32 = 140.0;
/// Least width of a side-by-side viewer.
const GROUP_MIN_W: f32 = 260.0;
const TITLE_H: f32 = 35.0;
const STATUS_H: f32 = 24.0;
const TAB_H: f32 = 35.0;
/// Width of the window buttons at the right end of the title bar.
const WINDOW_BTN_W: f32 = 46.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SidebarView {
    Explorer,
    Models,
}

impl SidebarView {
    fn key(self) -> &'static str {
        match self {
            SidebarView::Explorer => "explorer",
            SidebarView::Models => "models",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanelTab {
    Terminal,
    Sequence,
    Plot,
}

impl PanelTab {
    fn label(self) -> &'static str {
        match self {
            PanelTab::Terminal => "Command line",
            PanelTab::Sequence => "Sequence",
            PanelTab::Plot => "Score plot",
        }
    }
}

/// One action in the editor's tab bar.
struct Act {
    /// Button text, or menu entry when it overflows.
    label: String,
    tip: String,
    kind: ActKind,
}

/// Short button text of an action shown with words.
fn short_label(a: &Act) -> &str {
    match &a.kind {
        ActKind::Cmd {
            icon: Some(Icon::Fit),
            ..
        } => "Fit",
        ActKind::Cmd {
            icon: Some(Icon::Target),
            ..
        } => "Reset",
        ActKind::Cmd {
            icon: Some(Icon::Superpose),
            ..
        } => "Superpose",
        ActKind::Cmd {
            icon: Some(Icon::ChevronLeft),
            ..
        } => "Prev",
        ActKind::Cmd {
            icon: Some(Icon::ChevronRight),
            ..
        } => "Next",
        ActKind::Export => "Export",
        _ => &a.label,
    }
}

enum ActKind {
    Cmd { icon: Option<Icon>, cmd: String },
    Export,
    ColorMenu,
    DisplayMenu,
    Gap,
}

pub struct FlexviewApp {
    pub(crate) session: Session,
    /// One per side-by-side group (index = group).
    viewports: [Viewport; 2],
    /// Cameras of the two viewers follow each other.
    pub(crate) link_views: bool,
    /// Focused group and camera at the last sync, to see what changed.
    last_camera: Option<(usize, flexview_core::camera::Camera)>,
    /// Where each group was drawn last frame (a press there focuses it) and
    /// where its tab strip was (tabs are dragged between strips).
    group_rects: [egui::Rect; 2],
    strip_rects: [egui::Rect; 2],
    sequence: crate::sequence::SequenceView,
    pae_plot: crate::pae_plot::PaePlot,
    pub(crate) score_plot: crate::plot::ScorePlot,
    cluster_plot: crate::cluster_plot::ClusterPlot,
    volume_panel: crate::volume_panel::VolumePanel,
    pub(crate) models: ModelPanel,
    pub(crate) inspector: Inspector,
    pub(crate) explorer: Explorer,
    pub(crate) tabs: Tabs,
    pub(crate) palette: Palette,
    pub(crate) fetch: FetchDialog,
    pub(crate) export: ExportDialog,
    pub(crate) watch: WatchDialog,
    pub(crate) reference: CommandReference,
    pub(crate) sidebar_open: bool,
    pub(crate) sidebar_view: SidebarView,
    pub(crate) show_inspector: bool,
    pub(crate) panel_open: bool,
    pub(crate) panel_tab: PanelTab,
    panel_maximized: bool,
    /// The panel has a Sequence / Score plot tab.
    pub(crate) show_sequence: bool,
    pub(crate) show_plot: bool,
    pub(crate) show_pae: bool,
    pub(crate) show_volume: bool,
    pub(crate) show_clusters: bool,
    /// Selection from before a drag in the sequence viewer or PAE plot,
    /// restored when the drag ends (the release runs the real command),
    /// and the preview currently applied.
    drag_base: Option<flexview_core::Selection>,
    applied_preview: Option<crate::sequence::DragPreview>,
    pub(crate) input: String,
    history: Vec<String>,
    /// Position while browsing history with Up/Down; `None` = editing new input.
    history_pos: Option<usize>,
    pub(crate) focus_command_line: bool,
    /// Put the text cursor at the end after the input was replaced.
    pub(crate) cursor_to_end: bool,
    /// Command-line arguments, run after the first frame so `view` fits the
    /// real window size.
    startup: Vec<String>,
    /// Region layout, kept in ~/.flexview/ui-dock.json; sizes are updated
    /// from the regions each frame.
    layout: crate::layout::Layout,
    /// What the file holds now, and when it was last compared.
    layout_saved: String,
    layout_checked: std::time::Instant,
    /// Changing this gives the regions new ids, so they take their default
    /// sizes again (Reset Layout).
    layout_epoch: u32,
    /// The working folder as last seen: when a command changes it, the
    /// Explorer follows.
    last_cwd: PathBuf,
    /// Folder the window title was last set for.
    title_for: Option<PathBuf>,
    /// Where the terminal was drawn last frame (Ctrl+C there copies text).
    terminal_rect: Option<egui::Rect>,
    /// Where each region actually is this frame (tests compare it with the size
    /// it was given: content must never push a region around).
    #[cfg(test)]
    regions: Vec<(&'static str, egui::Rect)>,
    /// Last window frame state sent (system frame in the classic layout);
    /// the window is created without one (main.rs).
    decorations_sent: Option<bool>,
    /// The app icon as a texture, for the title bar.
    logo: Option<egui::TextureHandle>,
}

impl FlexviewApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        session: Session,
        startup: Vec<String>,
        restore_project: bool,
    ) -> Self {
        theme::apply(&cc.egui_ctx);
        let renderer = cc.wgpu_render_state.as_ref().map(|rs| {
            let info = rs.adapter.get_info();
            Rc::new(RefCell::new(Renderer::new(
                rs.device.clone(),
                rs.queue.clone(),
                format!("{} ({:?})", info.name, info.backend),
            )))
        });
        Self::with_renderer(session, startup, restore_project, renderer)
    }

    /// The app around an existing renderer (`None`: no GPU, as in tests).
    pub(crate) fn with_renderer(
        mut session: Session,
        startup: Vec<String>,
        restore_project: bool,
        renderer: Option<Rc<RefCell<Renderer>>>,
    ) -> Self {
        let viewport = Viewport::new(renderer.clone(), 0);
        let mut second = Viewport::new(renderer.clone(), 1);
        second.share_view_size(&viewport);
        match renderer {
            Some(r) => {
                session.image_saver = Some(Box::new(WindowSaver {
                    renderer: r,
                    view_size: viewport.view_size.clone(),
                }))
            }
            None => session
                .log
                .error("No GPU renderer: wgpu could not be initialized".to_string()),
        }
        let history = crate::history::load(&session.config_dir);
        let layout = crate::layout::Layout::load(&session.config_dir);
        let mut models = ModelPanel::default();
        models.table_view = layout.table_view;
        models.score_columns =
            (!layout.score_columns.is_empty()).then(|| layout.score_columns.clone());
        let mut inspector = Inspector::default();
        inspector.tab = crate::inspector::Tab::parse(&layout.inspector_tab).unwrap_or_default();

        // The project folder: the one from last time when started without
        // files (so a shortcut or a double-click comes back to the work),
        // else the folder the program was started in, as VS Code's
        // `code .`. Relative file arguments need the folder they were
        // given in, so they keep it.
        let mut explorer = Explorer::default();
        explorer.recent = layout.recent.iter().map(PathBuf::from).collect();
        explorer.show_all = layout.show_all_files;
        let saved = layout
            .project_dir
            .as_ref()
            .map(PathBuf::from)
            .filter(|p| p.is_dir());
        let root = if restore_project {
            if let Some(p) = &saved {
                session.cwd = p.clone();
            }
            saved
        } else {
            Some(session.cwd.clone())
        };
        if root.is_some() {
            explorer.set_root(root);
            explorer.restore_expanded(layout.expanded.iter().map(PathBuf::from).collect());
        }
        let last_cwd = session.cwd.clone();

        FlexviewApp {
            session,
            viewports: [viewport, second],
            link_views: false,
            last_camera: None,
            group_rects: [egui::Rect::NOTHING; 2],
            strip_rects: [egui::Rect::NOTHING; 2],
            sequence: Default::default(),
            pae_plot: Default::default(),
            score_plot: Default::default(),
            cluster_plot: Default::default(),
            volume_panel: Default::default(),
            models,
            inspector,
            explorer,
            tabs: Tabs::default(),
            palette: Default::default(),
            fetch: Default::default(),
            export: Default::default(),
            watch: Default::default(),
            reference: Default::default(),
            sidebar_open: layout.sidebar_open,
            sidebar_view: if layout.sidebar_view == "models" {
                SidebarView::Models
            } else {
                SidebarView::Explorer
            },
            show_inspector: layout.show_inspector,
            panel_open: layout.panel_open,
            panel_tab: match layout.panel_tab.as_str() {
                "sequence" if layout.show_sequence => PanelTab::Sequence,
                _ => PanelTab::Terminal,
            },
            panel_maximized: false,
            show_sequence: layout.show_sequence,
            show_plot: false,
            show_pae: false,
            show_volume: false,
            show_clusters: false,
            drag_base: None,
            applied_preview: None,
            input: String::new(),
            history,
            history_pos: None,
            focus_command_line: true,
            cursor_to_end: false,
            startup,
            layout_saved: layout.to_json(),
            layout,
            layout_checked: std::time::Instant::now(),
            layout_epoch: 0,
            last_cwd,
            title_for: None,
            terminal_rect: None,
            #[cfg(test)]
            regions: Vec::new(),
            decorations_sent: Some(false),
            logo: None,
        }
    }

    pub(crate) fn execute(&mut self, text: &str) {
        run_logged(&mut self.session, text);
    }

    /// Run a command and say whether it failed (for tests).
    #[cfg(test)]
    fn execute_err(&mut self, text: &str) -> bool {
        flexview_cmd::run(&mut self.session, text).is_err()
    }

    // ------------------------------------------------------ Region state

    /// Show a side bar view (opening the side bar if needed).
    pub(crate) fn show_view(&mut self, view: SidebarView) {
        self.sidebar_view = view;
        self.sidebar_open = true;
    }

    /// Activity bar click: switch view, or close the side bar when the
    /// view is already showing.
    fn activity_click(&mut self, view: SidebarView) {
        if self.sidebar_open && self.sidebar_view == view {
            self.sidebar_open = false;
        } else {
            self.show_view(view);
        }
    }

    /// View menu checkbox: show the view, or close the side bar if it is showing it.
    pub(crate) fn activity_click_from_menu(&mut self, view: SidebarView, on: bool) {
        if on {
            self.show_view(view);
        } else if self.sidebar_view == view {
            self.sidebar_open = false;
        }
    }

    /// Show a tab of the bottom panel (opening the panel if needed).
    pub(crate) fn show_tab(&mut self, tab: PanelTab) {
        match tab {
            PanelTab::Sequence => self.show_sequence = true,
            PanelTab::Plot => self.show_plot = true,
            PanelTab::Terminal => {}
        }
        self.panel_tab = tab;
        self.panel_open = true;
    }

    pub(crate) fn close_tab(&mut self, tab: PanelTab) {
        match tab {
            PanelTab::Sequence => self.show_sequence = false,
            PanelTab::Plot => self.show_plot = false,
            PanelTab::Terminal => return,
        }
        if self.panel_tab == tab {
            self.panel_tab = PanelTab::Terminal;
        }
    }

    /// Open the panel on the command line and put the cursor in it.
    pub(crate) fn focus_terminal(&mut self) {
        self.show_tab(PanelTab::Terminal);
        self.focus_command_line = true;
        self.cursor_to_end = true;
    }

    /// Replace the command line's text.
    pub(crate) fn set_input(&mut self, text: String) {
        self.input = text;
        self.focus_terminal();
    }

    fn reset_layout(&mut self) {
        let d = crate::layout::Layout::default();
        self.sidebar_open = d.sidebar_open;
        self.sidebar_view = SidebarView::Explorer;
        self.show_inspector = d.show_inspector;
        self.panel_open = d.panel_open;
        self.panel_tab = PanelTab::Terminal;
        self.panel_maximized = false;
        self.layout.sidebar_width = d.sidebar_width;
        self.layout.inspector_width = d.inspector_width;
        self.layout.panel_height = d.panel_height;
        self.layout_epoch += 1;
    }

    fn plot_visible(&self) -> bool {
        if self.layout.classic {
            return self.show_plot;
        }
        self.panel_open && self.panel_tab == PanelTab::Plot
    }

    fn sequence_visible(&self) -> bool {
        if self.layout.classic {
            return self.show_sequence;
        }
        self.panel_open && self.panel_tab == PanelTab::Sequence
    }

    pub(crate) fn do_action(&mut self, action: AppAction, out: &mut Vec<String>) {
        match action {
            AppAction::OpenFiles => self.open_dialog(out),
            AppAction::OpenFolder => self.open_folder_dialog(out),
            AppAction::Fetch => self.fetch.show_dialog(),
            AppAction::SaveSession => self.save_session_dialog(out),
            AppAction::ExportImage => self.export.open = true,
            AppAction::ToggleSideBar => self.sidebar_open = !self.sidebar_open,
            AppAction::ShowExplorer => self.show_view(SidebarView::Explorer),
            AppAction::ShowModels => self.show_view(SidebarView::Models),
            AppAction::ToggleInspector => self.show_inspector = !self.show_inspector,
            AppAction::TogglePanel => self.panel_open = !self.panel_open,
            AppAction::FocusCommandLine => self.focus_terminal(),
            AppAction::ShowSequence => self.show_tab(PanelTab::Sequence),
            AppAction::ShowScorePlot => self.show_tab(PanelTab::Plot),
            AppAction::ShowPae => self.show_pae = true,
            AppAction::ShowVolume => self.show_volume = true,
            AppAction::ShowClusters => self.show_clusters = true,
            AppAction::MaximizePanel => {
                self.panel_open = true;
                self.panel_maximized = !self.panel_maximized;
            }
            AppAction::ResetLayout => self.reset_layout(),
            AppAction::CommandReference => self.reference.open = true,
            AppAction::NewViewer => self.new_viewer(),
            AppAction::CloseViewer => self.close_active_viewer(),
            AppAction::ReopenViewer => self.reopen_viewer(),
            AppAction::NextViewer => self.cycle_viewer(1),
            AppAction::PreviousViewer => self.cycle_viewer(-1),
            AppAction::SplitViewer => self.split_viewer(),
            AppAction::UnsplitViewers => self.unsplit_viewers(),
            AppAction::MoveViewerToSide => self.move_viewer_to_side(),
            AppAction::LinkViews => self.set_link_views(!self.link_views),
            AppAction::FocusLeftViewer => self.focus_group(0),
            AppAction::FocusRightViewer => self.focus_group(1),
            AppAction::QuickOpen => self.palette.show_mode(false, self.explorer.root()),
        }
    }

    fn handle_effects(&mut self, ctx: &egui::Context) {
        for e in std::mem::take(&mut self.session.effects) {
            match e {
                Effect::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Effect::PaePlot(id) => {
                    self.pae_plot.model = Some(id);
                    self.show_pae = true;
                }
                Effect::ScorePlot { residues, x, y } => {
                    self.score_plot.set_axes(residues, x, y);
                    self.show_tab(PanelTab::Plot);
                }
                Effect::ClassicLayout(on) => self.layout.classic = on,
                Effect::Viewer(op) => {
                    use flexview_cmd::ViewerOp;
                    match op {
                        ViewerOp::New => self.new_viewer(),
                        ViewerOp::Close => self.close_active_viewer(),
                        ViewerOp::Reopen => self.reopen_viewer(),
                        ViewerOp::Next => self.cycle_viewer(1),
                        ViewerOp::Previous => self.cycle_viewer(-1),
                        ViewerOp::Split => self.split_viewer(),
                        ViewerOp::Unsplit => self.unsplit_viewers(),
                        ViewerOp::Side => self.move_viewer_to_side(),
                        ViewerOp::Link(on) => self.set_link_views(on),
                        ViewerOp::Goto(n) => self.focus_viewer(self.tabs.focused, n - 1),
                    }
                }
                Effect::ModelTable(table) => {
                    self.models.table_view = table;
                    self.show_view(SidebarView::Models);
                }
                Effect::Tool { tool, show } => match tool {
                    Tool::Models => {
                        if show {
                            self.show_view(SidebarView::Models);
                        } else if self.sidebar_view == SidebarView::Models {
                            self.sidebar_open = false;
                        }
                    }
                    Tool::Log => {
                        if show {
                            self.show_tab(PanelTab::Terminal);
                        } else {
                            self.panel_open = false;
                        }
                    }
                    Tool::Sequence => {
                        if show {
                            self.show_tab(PanelTab::Sequence);
                        } else {
                            self.close_tab(PanelTab::Sequence);
                        }
                    }
                    Tool::Pae => self.show_pae = show,
                    Tool::Volume => self.show_volume = show,
                    Tool::Inspector => self.show_inspector = show,
                    Tool::Commands => self.reference.open = show,
                    Tool::Plot => {
                        if show {
                            self.show_tab(PanelTab::Plot);
                        } else {
                            self.close_tab(PanelTab::Plot);
                        }
                    }
                    Tool::Clusters => self.show_clusters = show,
                },
            }
        }
    }

    pub(crate) fn quoted_open(paths: &[std::path::PathBuf]) -> String {
        let names: Vec<String> = paths.iter().map(|p| widgets::quoted(p)).collect();
        format!("open {}", names.join(" "))
    }

    /// Show the selection of a drag in progress without logging it; when
    /// the drag ends, put back the selection from before it, so the
    /// `select` command run on release applies to the right base.
    fn apply_drag_preview(&mut self, preview: Option<crate::sequence::DragPreview>) {
        let scene = &mut self.session.scene;
        let Some(p) = preview else {
            if let Some(base) = self.drag_base.take() {
                scene.selection = base;
            }
            self.applied_preview = None;
            return;
        };
        if self.applied_preview.as_ref() == Some(&p) {
            return;
        }
        let base = self
            .drag_base
            .get_or_insert_with(|| scene.selection.clone());
        let mut selection = if p.add {
            base.clone()
        } else {
            flexview_core::Selection::new()
        };
        if let Ok(spec) = flexview_core::atomspec::parse(&p.spec) {
            selection.union(&spec.resolve(scene));
        }
        scene.selection = selection;
        self.applied_preview = Some(p);
    }

    /// Put sequence text on the clipboard and say what was copied.
    fn copy_text(&mut self, ctx: &egui::Context, text: String) {
        if text.is_empty() {
            return;
        }
        let entries = text.matches('>').count().max(1);
        let residues: usize = text
            .lines()
            .filter(|l| !l.starts_with('>'))
            .map(str::len)
            .sum();
        self.session.log.info(format!(
            "Copied {residues} residues ({entries} sequence{}) to the clipboard",
            if entries == 1 { "" } else { "s" }
        ));
        ctx.copy_text(text);
    }

    pub(crate) fn open_dialog(&mut self, out: &mut Vec<String>) {
        if let Some(paths) = rfd::FileDialog::new()
            .set_directory(&self.session.cwd)
            .add_filter(
                "Structures, maps, scripts, sessions",
                &[
                    "pdb", "ent", "cif", "mmcif", "gz", "mrc", "map", "ccp4", "mrcs", "cxc", "py",
                    "fvs",
                ],
            )
            .add_filter("Structures", &["pdb", "ent", "cif", "mmcif", "gz"])
            .add_filter("Density maps", &["mrc", "map", "ccp4", "mrcs", "gz"])
            .add_filter("flexview session", &["fvs"])
            .add_filter("Scripts", &["cxc", "py"])
            .pick_files()
        {
            out.push(Self::quoted_open(&paths));
        }
    }

    /// Choose the project folder: the working folder (`cd`), which the
    /// Explorer then shows.
    pub(crate) fn open_folder_dialog(&mut self, out: &mut Vec<String>) {
        if let Some(dir) = rfd::FileDialog::new()
            .set_directory(&self.session.cwd)
            .pick_folder()
        {
            out.push(format!("cd {}", quoted(&dir)));
        }
    }

    pub(crate) fn save_session_dialog(&mut self, out: &mut Vec<String>) {
        if let Some(path) = rfd::FileDialog::new()
            .set_directory(&self.session.cwd)
            .add_filter("flexview session", &["fvs"])
            .set_file_name("session.fvs")
            .save_file()
        {
            let path = if path.extension().is_none() {
                path.with_extension("fvs")
            } else {
                path
            };
            out.push(format!("save {}", widgets::quoted(&path)));
        }
    }

    // ------------------------------------------------------------ Viewers

    /// The viewport of the focused group.
    pub(crate) fn viewport(&self) -> &Viewport {
        &self.viewports[self.tabs.focused]
    }

    /// Drop what refers to the viewer that was showing: hover, drag
    /// previews, the PAE window's model.
    fn viewer_changed(&mut self) {
        for v in &mut self.viewports {
            v.reset_hover();
        }
        self.sequence.hovered = None;
        self.sequence.preview = None;
        self.pae_plot.hovered = None;
        self.pae_plot.preview = None;
        self.drag_base = None;
        self.applied_preview = None;
    }

    fn forget_in_renderer(&mut self, gone: Option<flexview_core::SceneUid>) {
        if let (Some(uid), Some(r)) = (gone, self.viewport().renderer()) {
            r.borrow_mut().forget_scene(uid);
        }
    }

    pub(crate) fn new_viewer(&mut self) {
        self.tabs.new_tab(&mut self.session);
        self.viewer_changed();
    }

    /// A new empty viewer in the other group: the second group is made
    /// first when the editor is not split yet.
    pub(crate) fn new_viewer_to_side(&mut self) {
        self.tabs.split(&mut self.session);
        self.viewer_changed();
    }

    pub(crate) fn split_viewer(&mut self) {
        self.new_viewer_to_side();
    }

    pub(crate) fn unsplit_viewers(&mut self) {
        self.tabs.unsplit(&mut self.session);
        self.viewer_changed();
    }

    pub(crate) fn move_viewer_to_side(&mut self) {
        let (g, i) = (self.tabs.focused, self.tabs.active());
        self.tabs.move_to_side(g, i, &mut self.session);
        self.viewer_changed();
    }

    pub(crate) fn close_viewer(&mut self, g: usize, i: usize) {
        let gone = self.tabs.close(g, i, &mut self.session);
        self.forget_in_renderer(gone);
        self.viewer_changed();
    }

    pub(crate) fn close_active_viewer(&mut self) {
        self.close_viewer(self.tabs.focused, self.tabs.active());
    }

    pub(crate) fn reopen_viewer(&mut self) {
        if self.tabs.reopen(&mut self.session) {
            self.viewer_changed();
        }
    }

    pub(crate) fn cycle_viewer(&mut self, delta: isize) {
        if self.tabs.cycle(delta, &mut self.session) {
            self.viewer_changed();
        }
    }

    /// Show tab `i` of group `g` and focus the group.
    fn focus_viewer(&mut self, g: usize, i: usize) {
        if self.tabs.focus_tab(g, i, &mut self.session) {
            self.viewer_changed();
        }
    }

    /// Focus a group (Ctrl+1, Ctrl+2, or a click in it).
    pub(crate) fn focus_group(&mut self, g: usize) {
        if self.tabs.focus_group(g, &mut self.session) {
            self.viewer_changed();
        }
    }

    /// Cameras of the two viewers follow each other (or not).
    pub(crate) fn set_link_views(&mut self, on: bool) {
        self.link_views = on;
        // Start from the focused camera the next time.
        self.last_camera = None;
    }

    /// While linked, a camera change in the focused viewer is copied to the
    /// other one (keeping its own aspect ratio). Switching the focus
    /// changes nothing.
    fn sync_linked_cameras(&mut self) {
        if !self.link_views || self.tabs.groups() < 2 {
            self.last_camera = None;
            return;
        }
        let focused = self.tabs.focused;
        let cam = self.session.scene.camera;
        match self.last_camera {
            Some((g, c)) if g == focused && c == cam => return,
            Some((g, _)) if g != focused => {
                self.last_camera = Some((focused, cam));
                return;
            }
            _ => {}
        }
        if let Some(other) = self.tabs.other(focused) {
            if let Some(scene) = self.tabs.parked_scene_mut(other) {
                let aspect = scene.camera.aspect;
                scene.camera = cam;
                scene.camera.aspect = aspect;
            }
        }
        self.last_camera = Some((focused, cam));
    }

    fn apply_tab_events(&mut self, events: Vec<TabEvent>) {
        for e in events {
            match e {
                TabEvent::Switch { g, i } => self.focus_viewer(g, i),
                TabEvent::Close { g, i } => self.close_viewer(g, i),
                TabEvent::CloseOthers { g, i } => {
                    // Keep the tab; closing the others from the right keeps indices valid.
                    self.focus_viewer(g, i);
                    for j in (0..self.tabs.len_in(g)).rev() {
                        if j != self.tabs.active() {
                            self.close_viewer(g, j);
                        }
                    }
                }
                TabEvent::CloseRight { g, i } => {
                    for j in ((i + 1)..self.tabs.len_in(g)).rev() {
                        self.close_viewer(g, j);
                    }
                }
                TabEvent::New { g } => {
                    self.tabs.new_tab_in(g, &mut self.session);
                    self.viewer_changed();
                }
                TabEvent::Reopen => self.reopen_viewer(),
                TabEvent::Rename { g, i, name } => self.tabs.rename(g, i, name),
                TabEvent::Reorder { g, from, to } => self.tabs.reorder(g, from, to),
                TabEvent::MoveTo { g, i, to } => {
                    self.tabs.move_tab(g, i, to, &mut self.session);
                    self.viewer_changed();
                }
                TabEvent::ToSide { g, i } => {
                    self.tabs.move_to_side(g, i, &mut self.session);
                    self.viewer_changed();
                }
            }
        }
    }

    // ----------------------------------------------------------- Title bar

    fn title_bar(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        let full = ui.max_rect();
        // Empty parts of the bar move the window (created first, so buttons win).
        let drag = ui.interact(
            full,
            ui.scope_id().with("title_drag"),
            Sense::click_and_drag(),
        );
        let mut menus_end = full.left();
        ui.horizontal_centered(|ui| {
            ui.add_space(6.0);
            let (logo, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
            if self.logo.is_none() {
                if let Ok(icon) = eframe::icon_data::from_png_bytes(ICON_PNG) {
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [icon.width as usize, icon.height as usize],
                        &icon.rgba,
                    );
                    self.logo = Some(ui.ctx().load_texture(
                        "app_icon",
                        image,
                        egui::TextureOptions::LINEAR,
                    ));
                }
            }
            match &self.logo {
                Some(tex) => {
                    ui.painter().image(
                        tex.id(),
                        logo,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE,
                    );
                }
                None => icons::paint(ui.painter(), Icon::Models, logo.center(), 17.0, ACCENT_TEXT),
            }
            ui.add_space(4.0);
            ui.scope(|ui| {
                ui.visuals_mut().button_frame = false;
                ui.spacing_mut().item_spacing.x = 10.0;
                self.menus(ui, out);
            });
            menus_end = ui.min_rect().right();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // Room for the window buttons.
                ui.add_space(6.0 + 3.0 * WINDOW_BTN_W);
                ui.spacing_mut().item_spacing.x = 2.0;
                if icons::icon_button(
                    ui,
                    Icon::SidebarRight(self.show_inspector),
                    "Toggle Inspector (Ctrl+I)",
                    self.show_inspector,
                )
                .clicked()
                {
                    self.show_inspector = !self.show_inspector;
                }
                if icons::icon_button(
                    ui,
                    Icon::PanelBottom(self.panel_open),
                    "Toggle Panel (Ctrl+J)",
                    self.panel_open,
                )
                .clicked()
                {
                    self.panel_open = !self.panel_open;
                }
                if icons::icon_button(
                    ui,
                    Icon::SidebarLeft(self.sidebar_open),
                    "Toggle Side Bar (Ctrl+B)",
                    self.sidebar_open,
                )
                .clicked()
                {
                    self.sidebar_open = !self.sidebar_open;
                }
            });
        });
        self.window_controls(ui, full, &drag);
        // The search box in the middle of the bar.
        let right_reserved = 3.0 * 28.0 + 24.0 + 3.0 * WINDOW_BTN_W;
        let width = (full.width() * 0.36).clamp(180.0, 440.0);
        let mut left = full.center().x - width / 2.0;
        let min_left = menus_end + 20.0;
        let max_right = full.right() - right_reserved;
        if left < min_left {
            left = min_left;
        }
        let right = (left + width).min(max_right);
        if right - left >= 150.0 {
            let rect = egui::Rect::from_min_max(
                egui::pos2(left, full.center().y - 12.0),
                egui::pos2(right, full.center().y + 12.0),
            );
            let resp = ui.interact(rect, ui.scope_id().with("command_center"), Sense::click());
            ui.painter().rect(
                rect,
                CornerRadius::same(6),
                if resp.hovered() {
                    Color32::from_white_alpha(18)
                } else {
                    Color32::from_white_alpha(10)
                },
                Stroke::new(1.0, theme::WIDGET_BORDER),
                egui::StrokeKind::Inside,
            );
            let name = self
                .explorer
                .root()
                .and_then(|r| r.file_name())
                .map_or_else(
                    || "flexview".to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
            let galley = ui
                .painter()
                .layout_no_wrap(name, FontId::proportional(12.5), TEXT_WEAK);
            let total = galley.size().x + 22.0;
            let x = rect.center().x - total / 2.0;
            icons::paint(
                ui.painter(),
                Icon::Search,
                egui::pos2(x + 7.0, rect.center().y),
                14.0,
                TEXT_WEAK,
            );
            ui.painter().with_clip_rect(rect).galley(
                egui::pos2(x + 22.0, rect.center().y - galley.size().y / 2.0),
                galley,
                TEXT_WEAK,
            );
            if resp
                .on_hover_text(
                    "Go to file (Ctrl+P). Type > for commands and actions (Ctrl+Shift+P)",
                )
                .clicked()
            {
                self.palette.show_mode(false, self.explorer.root());
            }
        }
    }

    /// Minimize, maximize/restore and close at the right end of the title
    /// bar (the window has no frame of its own), and the bar's drag area.
    fn window_controls(&mut self, ui: &mut egui::Ui, full: egui::Rect, drag: &egui::Response) {
        let ctx = ui.ctx().clone();
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        if drag.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        }
        let buttons = [
            (Icon::Minimize, "Minimize", 0),
            (
                if maximized {
                    Icon::Restore
                } else {
                    Icon::Maximize
                },
                if maximized { "Restore" } else { "Maximize" },
                1,
            ),
            (Icon::Close, "Close", 2),
        ];
        for (i, (icon, tip, which)) in buttons.into_iter().enumerate() {
            let rect = egui::Rect::from_min_size(
                egui::pos2(full.right() - (3 - i) as f32 * WINDOW_BTN_W, full.top()),
                Vec2::new(WINDOW_BTN_W, full.height()),
            );
            let resp = ui.interact(
                rect,
                ui.scope_id().with(("window_button", which)),
                Sense::click(),
            );
            if resp.hovered() {
                ui.painter().rect_filled(
                    rect,
                    0.0,
                    if which == 2 {
                        Color32::from_rgb(232, 17, 35)
                    } else {
                        Color32::from_white_alpha(22)
                    },
                );
            }
            let color = if resp.hovered() { TEXT_BRIGHT } else { TEXT };
            icons::paint(ui.painter(), icon, rect.center(), 16.0, color);
            if resp.on_hover_text(tip).clicked() {
                ctx.send_viewport_cmd(match which {
                    0 => egui::ViewportCommand::Minimized(true),
                    1 => egui::ViewportCommand::Maximized(!maximized),
                    _ => egui::ViewportCommand::Close,
                });
            }
        }
    }

    /// Thin grab areas along the window's edges and corners (there is no
    /// system frame to resize by), and a one-pixel outline.
    fn window_edges(&self, ctx: &egui::Context) {
        use egui::viewport::ResizeDirection as D;
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let full = ctx.content_rect();
        if maximized {
            return;
        }
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::unique("window_outline"),
        ))
        .rect_stroke(
            full,
            CornerRadius::ZERO,
            Stroke::new(1.0, theme::WIDGET_BORDER),
            egui::StrokeKind::Inside,
        );
        let e = 5.0;
        let c = 10.0;
        let zones = [
            (
                D::North,
                egui::Rect::from_min_max(
                    full.left_top() + Vec2::new(c, 0.0),
                    full.right_top() + Vec2::new(-c, e),
                ),
                egui::CursorIcon::ResizeNorth,
            ),
            (
                D::South,
                egui::Rect::from_min_max(
                    full.left_bottom() + Vec2::new(c, -e),
                    full.right_bottom() + Vec2::new(-c, 0.0),
                ),
                egui::CursorIcon::ResizeSouth,
            ),
            (
                D::West,
                egui::Rect::from_min_max(
                    full.left_top() + Vec2::new(0.0, c),
                    full.left_bottom() + Vec2::new(e, -c),
                ),
                egui::CursorIcon::ResizeWest,
            ),
            (
                D::East,
                egui::Rect::from_min_max(
                    full.right_top() + Vec2::new(-e, c),
                    full.right_bottom() + Vec2::new(0.0, -c),
                ),
                egui::CursorIcon::ResizeEast,
            ),
            (
                D::NorthWest,
                egui::Rect::from_min_size(full.left_top(), Vec2::splat(c)),
                egui::CursorIcon::ResizeNorthWest,
            ),
            (
                D::NorthEast,
                egui::Rect::from_min_size(full.right_top() - Vec2::new(c, 0.0), Vec2::splat(c)),
                egui::CursorIcon::ResizeNorthEast,
            ),
            (
                D::SouthWest,
                egui::Rect::from_min_size(full.left_bottom() - Vec2::new(0.0, c), Vec2::splat(c)),
                egui::CursorIcon::ResizeSouthWest,
            ),
            (
                D::SouthEast,
                egui::Rect::from_min_size(full.right_bottom() - Vec2::splat(c), Vec2::splat(c)),
                egui::CursorIcon::ResizeSouthEast,
            ),
        ];
        for (dir, rect, cursor) in zones {
            egui::Area::new(egui::Id::unique(("window_edge", dir as u8)))
                .order(egui::Order::Tooltip)
                .fixed_pos(rect.min)
                .constrain(false)
                .show(ctx, |ui| {
                    let (_, resp) = ui.allocate_exact_size(rect.size(), Sense::drag());
                    if resp.hovered() || resp.dragged() {
                        ui.ctx().set_cursor_icon(cursor);
                    }
                    if resp.drag_started() {
                        ui.ctx()
                            .send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
                    }
                });
        }
    }

    // ---------------------------------------------------- Activity bar

    fn activity_bar(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let scene_models = self.session.scene.models().len();
        if icons::activity_button(
            ui,
            Icon::Files,
            self.sidebar_open && self.sidebar_view == SidebarView::Explorer,
            "Explorer (Ctrl+Shift+E)",
        )
        .clicked()
        {
            self.activity_click(SidebarView::Explorer);
        }
        let models_tip = if scene_models == 0 {
            "Models (Ctrl+Shift+M)".to_string()
        } else {
            format!("Models: {scene_models} open (Ctrl+Shift+M)")
        };
        let r = icons::activity_button(
            ui,
            Icon::Models,
            self.sidebar_open && self.sidebar_view == SidebarView::Models,
            &models_tip,
        );
        if scene_models > 0 {
            // Count badge, as VS Code's.
            let text = if scene_models > 99 {
                "99+".to_string()
            } else {
                scene_models.to_string()
            };
            let galley = ui.painter().layout_no_wrap(
                text,
                FontId::new(10.0, theme::strong_family()),
                Color32::WHITE,
            );
            let size = Vec2::new((galley.size().x + 8.0).max(16.0), 16.0);
            let badge = egui::Rect::from_min_size(
                egui::pos2(
                    r.rect.right() - size.x - 6.0,
                    r.rect.bottom() - size.y - 6.0,
                ),
                size,
            );
            ui.painter()
                .rect_filled(badge, CornerRadius::same(8), ACCENT);
            ui.painter()
                .galley(badge.center() - galley.size() / 2.0, galley, Color32::WHITE);
        }
        if r.clicked() {
            self.activity_click(SidebarView::Models);
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            if icons::activity_button(
                ui,
                Icon::Gear,
                self.palette.open,
                "Commands and actions (Ctrl+Shift+P)",
            )
            .clicked()
            {
                let root = self.explorer.root().map(std::path::Path::to_path_buf);
                self.palette.show_mode(true, root.as_deref());
            }
        });
    }

    // ------------------------------------------------------------ Side bar

    fn sidebar(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        match self.sidebar_view {
            SidebarView::Explorer => {
                let loaded: HashSet<String> = self
                    .session
                    .scene
                    .models()
                    .iter()
                    .map(|m| m.structure.name.to_lowercase())
                    .collect();
                let events = self.explorer.show(ui, &loaded);
                for e in events {
                    match e {
                        explorer::Event::Run(c) => out.push(c),
                        explorer::Event::Insert(text) => {
                            let mut s = self.input.trim_end().to_string();
                            if !s.is_empty() {
                                s.push(' ');
                            }
                            s.push_str(&text);
                            self.set_input(s);
                        }
                        explorer::Event::RunToSide(c) => {
                            self.new_viewer_to_side();
                            out.push(c);
                        }
                        explorer::Event::RunInNewViewer(c) => {
                            self.new_viewer();
                            out.push(c);
                        }
                        explorer::Event::OpenFolderDialog => self.open_folder_dialog(out),
                        explorer::Event::FetchDialog => self.fetch.show_dialog(),
                    }
                }
            }
            SidebarView::Models => {
                Frame::new()
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        out.extend(self.models.show(ui, &self.session.scene));
                    });
            }
        }
    }

    // ---------------------------------------------------------- Editor tabs

    /// Actions of the 3D view, in the order they give way to the overflow
    /// menu (the last go first).
    fn editor_actions(&self) -> Vec<Act> {
        let scene = &self.session.scene;
        let t = Target::of(scene);
        let s = t.spec;
        let tiled = scene.tiling.is_some();
        let tip = |what: &str| format!("{what} ({})", t.describe());
        let act = |label: &str, tip: String, icon: Option<Icon>, cmd: &str| Act {
            label: label.into(),
            tip,
            kind: ActKind::Cmd {
                icon,
                cmd: cmd.into(),
            },
        };
        let gap = || Act {
            label: String::new(),
            tip: String::new(),
            kind: ActKind::Gap,
        };
        vec![
            act(
                "Fit",
                "Fit all shown models in view".into(),
                Some(Icon::Fit),
                "view",
            ),
            act(
                "Reset orientation",
                "Stop motion and reset the orientation (view orient)".into(),
                Some(Icon::Target),
                "stop; view orient",
            ),
            act(
                "Superpose on #1",
                "Superpose every model on #1 (Arrange tab for options)".into(),
                Some(Icon::Superpose),
                "matchmaker all to #1",
            ),
            if tiled {
                act(
                    "Untile",
                    "Put models back where they were before tiling".into(),
                    Some(Icon::Tile),
                    "tile off",
                )
            } else {
                act(
                    "Tile",
                    "Arrange models in a grid".into(),
                    Some(Icon::Tile),
                    "tile",
                )
            },
            act(
                "Previous model",
                "Show the previous model only (PageUp)".into(),
                Some(Icon::ChevronLeft),
                "mseries previous",
            ),
            act(
                "Next model",
                "Show the next model only (PageDown)".into(),
                Some(Icon::ChevronRight),
                "mseries next",
            ),
            gap(),
            act(
                "pLDDT",
                tip("Color by B-factor / pLDDT, AlphaFold palette"),
                None,
                &cmd(&["color bfactor", s, "palette alphafold"]),
            ),
            act(
                "Chain",
                tip("Color by chain"),
                None,
                &cmd(&["color bychain", s]),
            ),
            act(
                "Rainbow",
                tip("N- to C-terminus rainbow"),
                None,
                &cmd(&["rainbow", s]),
            ),
            Act {
                label: "Color".into(),
                tip: format!("More colorings ({})", t.describe()),
                kind: ActKind::ColorMenu,
            },
            Act {
                label: "Display".into(),
                tip: format!(
                    "Show, hide and style atoms, cartoons and surfaces ({})",
                    t.describe()
                ),
                kind: ActKind::DisplayMenu,
            },
            gap(),
            Act {
                label: "Export image…".into(),
                tip: "Export a PNG or SVG image (Ctrl+Shift+S)".into(),
                kind: ActKind::Export,
            },
        ]
    }

    /// One side-by-side group: its tab bar and its 3D view. The focused
    /// group draws the scene in the session; the other draws its parked one.
    fn group_ui(
        &mut self,
        ui: &mut egui::Ui,
        g: usize,
        frame: &mut eframe::Frame,
        out: &mut Vec<String>,
    ) {
        // A button earlier in the frame may have joined the groups.
        if g >= self.tabs.groups() {
            return;
        }
        self.group_rects[g] = ui.available_rect_before_wrap();
        egui::Panel::top(("editor_tabs", g))
            .frame(Frame::new().fill(PANEL))
            .resizable(false)
            .exact_size(TAB_H)
            .show(ui, |ui| self.group_bar(ui, g, out));
        if g >= self.tabs.groups() {
            return;
        }
        let focused = g == self.tabs.focused;
        let marked = self
            .pae_plot
            .hovered
            .or(self.sequence.hovered)
            .or(self.score_plot.hovered.filter(|_| self.plot_visible()));
        let commands = if focused {
            self.viewports[g].show(ui, frame, &mut self.session.scene, marked, true)
        } else if let Some(scene) = self.tabs.parked_scene_mut(g) {
            self.viewports[g].show(ui, frame, scene, None, false)
        } else {
            Vec::new()
        };
        out.extend(commands);
        if focused && self.tabs.groups() > 1 {
            // Which viewer the inspector and commands act on.
            ui.painter().rect_stroke(
                self.viewports[g].rect,
                CornerRadius::ZERO,
                Stroke::new(1.0, ACCENT.gamma_multiply(0.7)),
                egui::StrokeKind::Inside,
            );
        }
    }

    /// The tab bar of group `g`: its viewer tabs, split / link / merge
    /// controls at the right end, and (in the focused group only) the
    /// actions of the 3D view.
    fn group_bar(&mut self, ui: &mut egui::Ui, g: usize, out: &mut Vec<String>) {
        let rect = ui.max_rect();
        let focused = g == self.tabs.focused;
        let groups = self.tabs.groups();
        self.strip_rects[g] = rect;
        // Controls at the right end.
        let ctrl_w = if groups == 1 { 34.0 } else { 62.0 };
        let mut controls = ui.new_child(
            UiBuilder::new()
                .max_rect(egui::Rect::from_min_max(
                    egui::pos2(rect.right() - ctrl_w, rect.top()),
                    rect.max,
                ))
                .layout(Layout::right_to_left(Align::Center)),
        );
        controls.spacing_mut().item_spacing.x = 0.0;
        controls.add_space(4.0);
        if groups == 1 {
            if icons::icon_button(
                &mut controls,
                Icon::SplitView,
                "Split the view: a second viewer on the right (Ctrl+\\)",
                false,
            )
            .clicked()
            {
                self.split_viewer();
            }
        } else {
            if icons::icon_button(
                &mut controls,
                Icon::MergeView,
                "Join the two groups into one (tabs side by side again)",
                false,
            )
            .clicked()
            {
                self.unsplit_viewers();
            }
            let tip = if self.link_views {
                "Cameras are linked: rotating or zooming one viewer moves the other. Click to unlink"
            } else {
                "Link the cameras of both viewers (compare superposed models)"
            };
            if icons::icon_button(&mut controls, Icon::Link, tip, self.link_views).clicked() {
                self.set_link_views(!self.link_views);
            }
        }
        // The controls may just have joined the groups (this one is gone).
        if g >= self.tabs.groups() {
            return;
        }
        let inner =
            egui::Rect::from_min_max(rect.min, egui::pos2(rect.right() - ctrl_w, rect.bottom()));
        // The viewer tabs take what they want, up to 60% of the bar in the
        // focused group (the actions get the rest).
        let views = self.tabs.views(&self.session, g);
        let wanted = self.tabs.wanted_width(ui, &views);
        let tabs_w = wanted.min(inner.width() * if focused { 0.6 } else { 1.0 });
        let tabs_area = egui::Rect::from_min_size(inner.min, Vec2::new(tabs_w, inner.height()));
        let events = self
            .tabs
            .show(ui, g, tabs_area, &views, focused, &self.strip_rects);
        self.apply_tab_events(events);
        if !focused || g != self.tabs.focused {
            return;
        }
        let rect = inner;
        let tab = tabs_area;

        // Actions on the right, those that do not fit in the overflow menu.
        let acts = self.editor_actions();
        let font = FontId::proportional(12.5);
        let text_w = |ui: &egui::Ui, s: &str| {
            ui.fonts_mut(|f| f.layout_no_wrap(s.to_string(), font.clone(), TEXT).size().x)
        };
        let area = egui::Rect::from_min_max(
            egui::pos2(tab.right() + 8.0, rect.top()),
            egui::pos2(rect.right() - 8.0, rect.bottom()),
        );
        // Words on the buttons when they all fit, else icons.
        let widths_for = |ui: &egui::Ui, words: bool| -> Vec<f32> {
            acts.iter()
                .map(|a| match &a.kind {
                    ActKind::Cmd { icon: Some(_), .. } | ActKind::Export => {
                        if words {
                            text_w(ui, short_label(a)) + 18.0
                        } else {
                            28.0
                        }
                    }
                    ActKind::Cmd { icon: None, .. } => text_w(ui, &a.label) + 18.0,
                    ActKind::ColorMenu | ActKind::DisplayMenu => text_w(ui, &a.label) + 30.0,
                    ActKind::Gap => 14.0,
                })
                .collect()
        };
        let words = widths_for(ui, true).iter().sum::<f32>() <= area.width();
        let widths = widths_for(ui, words);
        let more_w = 30.0;
        let total = |n: usize| widths[..n].iter().sum::<f32>();
        let mut n = acts.len();
        if total(n) > area.width() {
            while n > 0 && total(n) + more_w > area.width() {
                n -= 1;
            }
        }
        while n > 0 && matches!(acts[n - 1].kind, ActKind::Gap) {
            n -= 1;
        }
        let overflow = n < acts.len();
        let empty = self.session.scene.is_empty();
        let t = Target::of(&self.session.scene);
        let s = t.spec;

        let mut bar = ui.new_child(
            UiBuilder::new()
                .max_rect(area)
                .layout(Layout::right_to_left(Align::Center)),
        );
        bar.spacing_mut().item_spacing.x = 0.0;
        if overflow {
            let more = icons::icon_button(&mut bar, Icon::More, "More actions", false);
            egui::Popup::menu(&more).show(|ui| {
                ui.set_min_width(170.0);
                ui.add_enabled_ui(!empty, |ui| {
                    for a in &acts[n..] {
                        match &a.kind {
                            ActKind::Cmd { cmd, .. } => menu_cmd(ui, &a.label, cmd.clone(), out),
                            ActKind::Export => {
                                if ui.button(&a.label).clicked() {
                                    ui.close();
                                    self.export.open = true;
                                }
                            }
                            ActKind::ColorMenu => {
                                ui.menu_button("Color", |ui| crate::models::color_menu(ui, s, out));
                            }
                            ActKind::DisplayMenu => {
                                ui.menu_button("Display", |ui| {
                                    crate::models::display_menu(ui, s, out)
                                });
                            }
                            ActKind::Gap => {
                                ui.separator();
                            }
                        }
                    }
                });
            });
        }
        for a in acts[..n].iter().rev() {
            match &a.kind {
                ActKind::Gap => {
                    let (r, _) = bar.allocate_exact_size(Vec2::new(14.0, 16.0), Sense::hover());
                    bar.painter().vline(
                        r.center().x,
                        r.y_range(),
                        Stroke::new(1.0, theme::DIVIDER),
                    );
                }
                ActKind::Export => {
                    let clicked = if words {
                        tool_button(&mut bar, short_label(a))
                            .on_hover_text(&a.tip)
                            .clicked()
                    } else {
                        icons::icon_button(&mut bar, Icon::Export, &a.tip, false).clicked()
                    };
                    if clicked {
                        self.export.open = true;
                    }
                }
                kind => {
                    bar.scope(|ui| {
                        if empty {
                            ui.disable();
                        }
                        match kind {
                            ActKind::Cmd {
                                icon: Some(icon),
                                cmd,
                            } => {
                                let tip = format!("{}\n{cmd}", a.tip);
                                let clicked = if words {
                                    tool_button(ui, short_label(a)).on_hover_text(tip).clicked()
                                } else {
                                    icons::icon_button(ui, *icon, &tip, false).clicked()
                                };
                                if clicked {
                                    out.push(cmd.clone());
                                }
                            }
                            ActKind::Cmd { icon: None, cmd } => {
                                if tool_button(ui, &a.label)
                                    .on_hover_text(format!("{}\n{cmd}", a.tip))
                                    .clicked()
                                {
                                    out.push(cmd.clone());
                                }
                            }
                            ActKind::ColorMenu => {
                                let r = widgets::dropdown_button(ui, "Color").on_hover_text(&a.tip);
                                egui::Popup::menu(&r)
                                    .show(|ui| crate::models::color_menu(ui, s, out));
                            }
                            ActKind::DisplayMenu => {
                                let r =
                                    widgets::dropdown_button(ui, "Display").on_hover_text(&a.tip);
                                egui::Popup::menu(&r)
                                    .show(|ui| crate::models::display_menu(ui, s, out));
                            }
                            ActKind::Gap | ActKind::Export => {}
                        }
                    });
                }
            }
        }
    }

    // --------------------------------------------------------- Status bar

    /// One cell of the status bar: padded text (and icon) with a hover
    /// highlight when it does something.
    fn status_cell(
        ui: &mut egui::Ui,
        icon: Option<Icon>,
        text: &str,
        color: Color32,
        clickable: bool,
    ) -> egui::Response {
        let galley =
            ui.painter()
                .layout_no_wrap(text.to_string(), FontId::proportional(12.0), color);
        let icon_w = if icon.is_some() { 18.0 } else { 0.0 };
        let width = galley.size().x + icon_w + 16.0;
        let (rect, resp) = ui.allocate_exact_size(
            Vec2::new(width, STATUS_H),
            if clickable {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        if clickable && resp.hovered() {
            ui.painter()
                .rect_filled(rect, 0.0, Color32::from_white_alpha(22));
        }
        if let Some(i) = icon {
            icons::paint(
                ui.painter(),
                i,
                egui::pos2(rect.left() + 8.0 + 7.0, rect.center().y),
                14.0,
                color,
            );
        }
        ui.painter().galley(
            egui::pos2(
                rect.left() + 8.0 + icon_w,
                rect.center().y - galley.size().y / 2.0,
            ),
            galley,
            color,
        );
        resp
    }

    fn status_bar(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let cell = Self::status_cell;
            // The project folder, as VS Code shows the branch or remote.
            let folder = self.explorer.root().map(|r| {
                (
                    r.file_name().map_or_else(
                        || r.display().to_string(),
                        |n| n.to_string_lossy().into_owned(),
                    ),
                    r.display().to_string(),
                )
            });
            let r = match &folder {
                Some((name, _)) => cell(ui, Some(Icon::FolderOpen), name, TEXT, true),
                None => cell(ui, Some(Icon::FolderOpen), "No folder", TEXT_WEAK, true),
            };
            if r.on_hover_text(match &folder {
                Some((_, full)) => format!("{full}\nClick to open another folder"),
                None => "Open a folder".to_string(),
            })
            .clicked()
            {
                self.open_folder_dialog(out);
            }

            let scene = &self.session.scene;
            let total = scene.models().len();
            if total == 0 {
                cell(ui, None, "Ready", TEXT_FAINT, false);
            } else {
                let shown = scene.models().iter().filter(|m| m.shown).count();
                let models = if shown == total {
                    format!("{} model{}", total, if total == 1 { "" } else { "s" })
                } else {
                    format!("{shown} of {total} models shown")
                };
                let st = &self.viewport().stats;
                let r = cell(ui, None, &models, TEXT_WEAK, true).on_hover_text(format!(
                    "Drawn: {} atoms, {} bonds, {} triangles\nClick to show the models",
                    widgets::thousands(st.atoms),
                    widgets::thousands(st.bonds),
                    widgets::thousands(st.triangles)
                ));
                if r.clicked() {
                    self.show_view(SidebarView::Models);
                }
                let scene = &self.session.scene;
                cell(
                    ui,
                    None,
                    &format!(
                        "{} atoms",
                        widgets::thousands(
                            scene
                                .models()
                                .iter()
                                .filter(|m| m.shown)
                                .map(|m| m.structure.atoms.len())
                                .sum(),
                        )
                    ),
                    TEXT_FAINT,
                    false,
                );
                let selected = scene.selection.atom_count();
                if selected > 0 {
                    let r = cell(
                        ui,
                        None,
                        &format!("{} selected", widgets::thousands(selected)),
                        theme::SELECTED,
                        true,
                    )
                    .on_hover_text("Click to clear the selection");
                    if r.clicked() {
                        out.push("select clear".into());
                    }
                }
                if scene.independent_rotation {
                    cell(
                        ui,
                        None,
                        "Tiled: models rotate individually",
                        TEXT_FAINT,
                        false,
                    );
                }
                if !scene.motions.is_empty()
                    && cell(ui, None, "In motion (click to stop)", ACCENT_TEXT, true).clicked()
                {
                    out.push("stop".into());
                }
            }
            if self.viewport().busy {
                cell(ui, None, "Computing surfaces…", theme::WARN, false);
            }
            if !self.session.watches.is_empty() {
                let n = self.session.watches.len();
                let tip = self
                    .session
                    .watches
                    .iter()
                    .map(|w| w.dir.display().to_string())
                    .collect::<Vec<_>>()
                    .join("\n");
                let r = cell(
                    ui,
                    None,
                    &format!("Watching {n} folder{}", if n == 1 { "" } else { "s" }),
                    ACCENT_TEXT,
                    true,
                )
                .on_hover_text(tip);
                if r.clicked() {
                    self.watch.open = true;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                if let Some(r) = self.viewport().renderer() {
                    cell(ui, None, r.borrow().adapter_info(), TEXT_FAINT, false);
                }
            });
        });
    }

    // ------------------------------------------------------- Bottom panel

    fn panel_header(&mut self, ui: &mut egui::Ui) {
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::hover());
        let mut tabs = vec![PanelTab::Terminal];
        if self.show_sequence {
            tabs.push(PanelTab::Sequence);
        }
        if self.show_plot {
            tabs.push(PanelTab::Plot);
        }
        let mut x = rect.left() + 12.0;
        let mut close = None;
        let mut select = None;
        for tab in tabs {
            let closable = tab != PanelTab::Terminal;
            let active = self.panel_tab == tab;
            let title = tab.label().to_uppercase();
            let galley = ui.painter().layout_no_wrap(
                title,
                FontId::new(11.0, theme::strong_family()),
                TEXT_WEAK,
            );
            let w = galley.size().x + 16.0 + if closable { 18.0 } else { 0.0 };
            let r =
                egui::Rect::from_min_size(egui::pos2(x, rect.top()), Vec2::new(w, rect.height()));
            let resp = ui.interact(
                r,
                ui.scope_id().with(("panel_tab", tab.label())),
                Sense::click(),
            );
            let color = if active {
                TEXT_BRIGHT
            } else if resp.hovered() {
                TEXT
            } else {
                TEXT_WEAK
            };
            let text_pos = egui::pos2(r.left() + 8.0, r.center().y - galley.size().y / 2.0);
            ui.painter().galley(text_pos, galley.clone(), color);
            if active {
                ui.painter().hline(
                    r.x_range().shrink(8.0),
                    r.bottom() - 1.0,
                    Stroke::new(1.5, ACCENT),
                );
            }
            if resp.clicked() {
                select = Some(tab);
            }
            if closable {
                let cr = egui::Rect::from_center_size(
                    egui::pos2(r.right() - 14.0, r.center().y),
                    Vec2::splat(16.0),
                );
                let cresp = ui.interact(
                    cr,
                    ui.scope_id().with(("panel_close", tab.label())),
                    Sense::click(),
                );
                if active || resp.hovered() || cresp.hovered() {
                    if cresp.hovered() {
                        ui.painter().rect_filled(
                            cr,
                            CornerRadius::same(3),
                            Color32::from_white_alpha(25),
                        );
                    }
                    icons::paint(ui.painter(), Icon::Close, cr.center(), 10.0, color);
                }
                if cresp.on_hover_text("Close").clicked() {
                    close = Some(tab);
                }
            }
            x += w + 4.0;
        }
        // Actions on the right.
        let mut bar = ui.new_child(
            UiBuilder::new()
                .max_rect(egui::Rect::from_min_max(
                    egui::pos2(x, rect.top()),
                    egui::pos2(rect.right() - 6.0, rect.bottom()),
                ))
                .layout(Layout::right_to_left(Align::Center)),
        );
        bar.spacing_mut().item_spacing.x = 0.0;
        if icons::icon_button(&mut bar, Icon::Close, "Hide panel (Ctrl+J)", false).clicked() {
            self.panel_open = false;
        }
        if icons::icon_button(
            &mut bar,
            if self.panel_maximized {
                Icon::ChevronDown
            } else {
                Icon::ChevronUp
            },
            if self.panel_maximized {
                "Restore panel size"
            } else {
                "Maximize panel"
            },
            false,
        )
        .clicked()
        {
            self.panel_maximized = !self.panel_maximized;
        }
        if self.panel_tab == PanelTab::Terminal
            && icons::icon_button(&mut bar, Icon::Trash, "Clear the log (log clear)", false)
                .clicked()
        {
            self.session.log.clear();
        }
        if let Some(t) = select {
            self.panel_tab = t;
        }
        if let Some(t) = close {
            self.close_tab(t);
        }
    }

    /// Remember where a region was drawn (kept for tests only).
    fn track<T>(&mut self, name: &'static str, region: Option<&egui::InnerResponse<T>>) {
        #[cfg(test)]
        if let Some(r) = region {
            self.regions.push((name, r.response.rect));
        }
        #[cfg(not(test))]
        let _ = (name, region);
    }

    fn bottom_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, out: &mut Vec<String>) {
        self.panel_header(ui);
        self.terminal_rect = None;
        match self.panel_tab {
            PanelTab::Terminal => {
                self.terminal_rect = Some(ui.max_rect());
                self.terminal(ui);
            }
            PanelTab::Sequence => {
                let hovered_3d = self.viewport().hovered_residue(&self.session.scene);
                let mut result = (Vec::new(), None);
                scrolling_body(ui, "seq_body", |ui| {
                    Frame::new()
                        .inner_margin(Margin::symmetric(10, 4))
                        .show(ui, |ui| {
                            result = self.sequence.show(ui, &self.session.scene, hovered_3d);
                        });
                });
                let (commands, copy) = result;
                if let Some(text) = copy {
                    self.copy_text(ctx, text);
                }
                out.extend(commands);
            }
            PanelTab::Plot => {
                scrolling_body(ui, "plot_body", |ui| {
                    Frame::new()
                        .inner_margin(Margin::symmetric(10, 4))
                        .show(ui, |ui| {
                            out.extend(self.score_plot.show(ui, &self.session.scene));
                        });
                });
            }
        }
    }

    /// The log with the command line under it, like a terminal.
    fn terminal(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("prompt")
            .frame(Frame::new().fill(PANEL).inner_margin(Margin {
                left: 14,
                right: 14,
                top: 6,
                bottom: 6,
            }))
            .resizable(false)
            .show_separator_line(false)
            .show(ui, |ui| self.command_line(ui));

        Frame::new()
            .inner_margin(Margin {
                left: 14,
                right: 8,
                top: 0,
                bottom: 2,
            })
            .show(ui, |ui| {
                // In a short panel the log gets whatever is left above the
                // prompt: no minimum height (egui's default of 64 px would
                // push the log over the prompt) and nothing drawn outside.
                let room = ui.available_rect_before_wrap();
                ui.set_clip_rect(ui.clip_rect().intersect(room));
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .min_scrolled_height(0.0)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        let mut rerun = None;
                        for (level, text) in self.session.log.entries() {
                            let mono = |t: &str| RichText::new(t).monospace();
                            match level {
                                Level::Command => {
                                    ui.add_space(4.0);
                                    let resp = ui
                                        .horizontal(|ui| {
                                            ui.label(mono("›").color(ACCENT_TEXT));
                                            ui.add(
                                                egui::Label::new(mono(text).color(TEXT_BRIGHT))
                                                    .sense(Sense::click()),
                                            )
                                        })
                                        .inner;
                                    if resp
                                        .on_hover_text("Click to copy to the command line")
                                        .clicked()
                                    {
                                        rerun = Some(text.clone());
                                    }
                                }
                                Level::Info => {
                                    ui.label(mono(text).color(TEXT));
                                }
                                Level::Warning => {
                                    ui.label(mono(text).color(theme::WARN));
                                }
                                Level::Error => {
                                    ui.label(mono(text).color(theme::ERROR));
                                }
                            }
                        }
                        if let Some(t) = rerun {
                            self.input = t;
                            self.focus_command_line = true;
                            self.cursor_to_end = true;
                        }
                    });
            });
    }

    fn command_line(&mut self, ui: &mut egui::Ui) {
        let id = egui::Id::unique(CMD_ID);
        let focused = ui.memory(|m| m.has_focus(id));
        if focused && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab)) {
            self.complete();
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new("›").monospace().color(ACCENT_TEXT));
            let edit = egui::TextEdit::singleline(&mut self.input)
                .id(id)
                .font(egui::TextStyle::Monospace)
                .frame(egui::Frame::NONE)
                .desired_width(f32::INFINITY)
                // Keep focus on Tab (it completes command names below
                // instead of moving to the next widget).
                .lock_focus(true)
                .hint_text("Type a command, e.g. open designs/*.pdb; mm all to #1; tile");
            let resp = ui.add(edit);
            if self.focus_command_line {
                resp.request_focus();
                self.focus_command_line = false;
            }
            if resp.has_focus() {
                self.browse_history(ui);
            }
            if std::mem::take(&mut self.cursor_to_end) {
                if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
                    let end = egui::text::CCursor::new(self.input.chars().count());
                    state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::one(end)));
                    state.store(ui.ctx(), id);
                }
            }
            if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                let text = std::mem::take(&mut self.input);
                if !text.trim().is_empty() {
                    if self.history.last() != Some(&text) {
                        self.history.push(text.clone());
                        crate::history::append(&self.session.config_dir, &text);
                    }
                    self.execute(&text);
                }
                self.history_pos = None;
                self.focus_command_line = true;
            }
        });
        // Usage of the command being typed.
        let current = self.input.rsplit(';').next().unwrap_or("").trim_start();
        let word = current.split_whitespace().next().unwrap_or("");
        let hint = if word.is_empty() {
            "Tab completes command names · ↑/↓ history · Ctrl+Shift+P command palette".to_string()
        } else {
            match flexview_cmd::COMMANDS.iter().find(|c| {
                c.name.eq_ignore_ascii_case(word)
                    || c.aliases.iter().any(|a| a.eq_ignore_ascii_case(word))
            }) {
                Some(c) => format!("{}  —  {}", c.usage, c.synopsis),
                None => {
                    let matches: Vec<&str> = COMMANDS
                        .iter()
                        .map(|c| c.name)
                        .filter(|n| n.starts_with(&word.to_ascii_lowercase()))
                        .collect();
                    if self.session.aliases.contains_key(word) {
                        format!("alias: {}", self.session.aliases[word])
                    } else if matches.is_empty() {
                        format!("unknown command \"{word}\"")
                    } else {
                        matches.join("  ")
                    }
                }
            }
        };
        ui.add_space(2.0);
        ui.add(
            egui::Label::new(RichText::new(hint).monospace().size(11.0).color(TEXT_FAINT))
                .truncate(),
        );
    }

    /// Tab: complete the command name of the last command on the line.
    fn complete(&mut self) {
        let start = self.input.rfind(';').map_or(0, |i| i + 1);
        let tail = &self.input[start..];
        let trimmed = tail.trim_start();
        if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
            return;
        }
        let prefix = trimmed.to_ascii_lowercase();
        let matches: Vec<&str> = COMMANDS
            .iter()
            .map(|c| c.name)
            .filter(|n| n.starts_with(&prefix))
            .collect();
        let completion = match matches.as_slice() {
            [one] => format!("{one} "),
            [] => return,
            many => {
                // Longest common prefix.
                let first = many[0];
                let len = (prefix.len()..=first.len())
                    .take_while(|&l| many.iter().all(|m| m.len() >= l && m[..l] == first[..l]))
                    .last()
                    .unwrap_or(prefix.len());
                first[..len].to_string()
            }
        };
        let lead = tail.len() - trimmed.len();
        self.input.truncate(start + lead);
        self.input.push_str(&completion);
        // Move the cursor to the end.
        self.focus_command_line = true;
        self.cursor_to_end = true;
    }

    /// Typing while no text field has the keyboard (after moving a model in
    /// the viewer, say) goes to the command line: the panel opens, the text
    /// is appended and the cursor follows. Enter alone only jumps there. flexview has no single-letter
    /// shortcuts, so nothing is taken from anything else; menus, the palette
    /// and text fields keep their keys.
    fn type_to_command_line(&mut self, ctx: &egui::Context) {
        if ctx.memory(|m| m.focused().is_some())
            || self.palette.open
            || egui::Popup::is_any_open(ctx)
        {
            return;
        }
        // Enter alone jumps to the command line, without typing anything.
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
            self.focus_terminal();
            return;
        }
        let typed: String = ctx.input(|i| {
            if i.modifiers.command || i.modifiers.alt {
                return String::new();
            }
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Text(t) => Some(t.as_str()),
                    _ => None,
                })
                .flat_map(str::chars)
                .filter(|c| !c.is_control())
                .collect()
        });
        // A lone space is not the start of a command.
        if typed.is_empty() || (self.input.is_empty() && typed.trim().is_empty()) {
            return;
        }
        self.input.push_str(&typed);
        self.focus_terminal();
    }

    fn browse_history(&mut self, ui: &egui::Ui) {
        let (up, down) = ui.input(|i| (i.key_pressed(Key::ArrowUp), i.key_pressed(Key::ArrowDown)));
        if self.history.is_empty() || !(up || down) {
            return;
        }
        let last = self.history.len() - 1;
        self.history_pos = match (self.history_pos, up) {
            (None, true) => Some(last),
            (Some(p), true) => Some(p.saturating_sub(1)),
            (Some(p), false) if p < last => Some(p + 1),
            _ => None,
        };
        self.input = self
            .history_pos
            .map(|p| self.history[p].clone())
            .unwrap_or_default();
        self.cursor_to_end = true;
    }

    // ------------------------------------------------------------- Layout

    /// Copy the region flags and table state into the layout.
    fn sync_layout(&mut self) {
        let l = &mut self.layout;
        l.sidebar_open = self.sidebar_open;
        l.sidebar_view = self.sidebar_view.key().to_string();
        l.show_inspector = self.show_inspector;
        l.inspector_tab = self.inspector.tab.label().to_string();
        l.panel_open = self.panel_open;
        l.panel_tab = match self.panel_tab {
            PanelTab::Sequence => "sequence",
            _ => "terminal",
        }
        .to_string();
        l.show_sequence = self.show_sequence;
        l.table_view = self.models.table_view;
        l.score_columns = self.models.score_columns.clone().unwrap_or_default();
        l.project_dir = self.explorer.root().map(|p| p.display().to_string());
        l.recent = self
            .explorer
            .recent
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        l.expanded = self
            .explorer
            .expanded()
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        l.show_all_files = self.explorer.show_all;
    }

    /// Write the file when the layout changed (checked once a second, so
    /// a drag of a region edge writes once or twice).
    fn keep_layout(&mut self) {
        if self.layout_checked.elapsed() < std::time::Duration::from_secs(1) {
            return;
        }
        self.layout_checked = std::time::Instant::now();
        self.sync_layout();
        let text = self.layout.to_json();
        if text != self.layout_saved {
            self.layout.save(&self.session.config_dir);
            self.layout_saved = text;
        }
    }

    /// While flipping through models (`mseries`): a bar over the top of
    /// the view with previous/next, a slider over the series, the model
    /// shown, play/pause and a way out (also Esc).
    fn series_bar(&mut self, ctx: &egui::Context, out: &mut Vec<String>) {
        let Some(series) = self.session.scene.series.clone() else {
            return;
        };
        let rect = self.viewport().rect;
        if !rect.is_positive() {
            return;
        }
        let n = series.ids.len();
        let current = series.current(&self.session.scene);
        let playing = self
            .session
            .scene
            .motions
            .iter()
            .any(|m| matches!(m.kind, flexview_core::motion::MotionKind::Series { .. }));
        egui::Area::new(egui::Id::unique("series_bar"))
            .order(egui::Order::Foreground)
            .pivot(Align2::CENTER_TOP)
            .fixed_pos(rect.center_top() + egui::vec2(0.0, 10.0))
            .show(ctx, |ui| {
                Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(32, 32, 32, 235))
                    .stroke(Stroke::new(1.0, theme::WIDGET_BORDER))
                    .corner_radius(CornerRadius::same(5))
                    .inner_margin(Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if widgets::small_button(ui, "Prev")
                                .on_hover_text("mseries previous (PageUp)")
                                .clicked()
                            {
                                out.push("mseries previous".into());
                            }
                            // Scrub: shows models while dragging, logs one
                            // `mseries goto` on release.
                            let value = current.unwrap_or(0) as f32;
                            let w = (rect.width() * 0.25).clamp(120.0, 320.0);
                            ui.spacing_mut().slider_width = w;
                            match widgets::cmd_slider(
                                ui,
                                "series_slider",
                                value,
                                0.0..=(n.max(2) - 1) as f32,
                                0,
                            ) {
                                widgets::SliderEvent::Preview(v) => {
                                    let id = series.ids[(v.round() as usize).min(n - 1)];
                                    self.session.scene.show_only(&series.ids, id);
                                }
                                widgets::SliderEvent::Commit(v) => {
                                    let id = series.ids[(v.round() as usize).min(n - 1)];
                                    out.push(format!("mseries goto {id}"));
                                }
                                widgets::SliderEvent::None => {}
                            }
                            if widgets::small_button(ui, "Next")
                                .on_hover_text("mseries next (PageDown)")
                                .clicked()
                            {
                                out.push("mseries next".into());
                            }
                            let label = match current {
                                Some(i) => {
                                    let id = series.ids[i];
                                    let name = self
                                        .session
                                        .scene
                                        .get(id)
                                        .map_or("", |m| m.structure.name.as_str());
                                    format!("{id} {name}   {} / {n}", i + 1)
                                }
                                None => format!("{n} models"),
                            };
                            ui.add(
                                egui::Label::new(RichText::new(label).size(12.0).color(TEXT))
                                    .truncate(),
                            );
                            ui.add_space(6.0);
                            if playing {
                                if widgets::small_button(ui, "Pause").on_hover_text("stop").clicked()
                                {
                                    out.push("stop".into());
                                }
                            } else if widgets::small_button(ui, "Play")
                                .on_hover_text("mseries: show each model for 10 frames")
                                .clicked()
                            {
                                let spec = flexview_cmd::id_list(&series.ids);
                                out.push(format!("mseries {spec}"));
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Show all  Esc").size(12.0).color(Color32::WHITE),
                                    )
                                    .fill(theme::ACCENT)
                                    .min_size(egui::vec2(0.0, 20.0)),
                                )
                                .on_hover_text(
                                    "Leave the series: show the models shown before it (mseries off)",
                                )
                                .clicked()
                            {
                                out.push("mseries off".into());
                            }
                        });
                    });
            });
    }

    fn dialogs(&mut self, ctx: &egui::Context, out: &mut Vec<String>) {
        let view_px = self.viewport().view_size.get();
        let actions = [
            self.fetch.show(ctx),
            self.export.show(ctx, &self.session, view_px),
            self.watch.show(ctx, &self.session),
            self.reference.show(ctx, &self.session),
        ];
        for a in actions.into_iter().flatten() {
            match a {
                DialogAction::Run(c) => out.push(c),
                DialogAction::Insert(text) => self.set_input(text),
            }
        }
        let root = self.explorer.root().map(std::path::Path::to_path_buf);
        match self.palette.show(ctx, root.as_deref(), &self.session) {
            Some(Pick::Run(c)) => out.push(c),
            Some(Pick::Insert(text)) => self.set_input(text),
            Some(Pick::Open(path)) => out.push(Self::quoted_open(&[path])),
            Some(Pick::App(a)) => self.do_action(a, out),
            None => {}
        }
    }

    /// Keyboard shortcuts of the window.
    fn shortcuts(&mut self, ctx: &egui::Context, out: &mut Vec<String>) {
        // Shortcuts with Shift first: a shorter one would also match them.
        let hit = |s: &KeyboardShortcut| ctx.input_mut(|i| i.consume_shortcut(s));
        if hit(&REOPEN_VIEWER_SHORTCUT) {
            self.reopen_viewer();
        }
        if hit(&PREV_VIEWER_SHORTCUT) {
            self.cycle_viewer(-1);
        }
        if hit(&NEXT_VIEWER_SHORTCUT) {
            self.cycle_viewer(1);
        }
        if hit(&SPLIT_VIEWER_SHORTCUT) {
            self.split_viewer();
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Num1)) {
            self.focus_group(0);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Num2)) {
            self.focus_group(1);
        }
        if hit(&NEW_VIEWER_SHORTCUT) {
            self.new_viewer();
        }
        if hit(&CLOSE_VIEWER_SHORTCUT) {
            self.close_active_viewer();
        }
        // Alt+1 … Alt+9 jump to a viewer.
        for (n, key) in [
            Key::Num1,
            Key::Num2,
            Key::Num3,
            Key::Num4,
            Key::Num5,
            Key::Num6,
            Key::Num7,
            Key::Num8,
            Key::Num9,
        ]
        .into_iter()
        .enumerate()
        {
            if ctx.input_mut(|i| i.consume_key(Modifiers::ALT, key)) {
                self.focus_viewer(self.tabs.focused, n);
            }
        }
        if hit(&EXPORT_SHORTCUT) {
            self.export.open = true;
        }
        if hit(&PALETTE_SHORTCUT) {
            let root = self.explorer.root().map(std::path::Path::to_path_buf);
            self.palette.show_mode(true, root.as_deref());
        }
        if hit(&OPEN_FOLDER_SHORTCUT) {
            self.open_folder_dialog(out);
        }
        if hit(&EXPLORER_SHORTCUT) {
            self.activity_click(SidebarView::Explorer);
        }
        if hit(&MODELS_SHORTCUT) {
            self.activity_click(SidebarView::Models);
        }
        if hit(&QUICK_OPEN_SHORTCUT) {
            self.palette.show_mode(false, self.explorer.root());
        }
        if hit(&OPEN_SHORTCUT) {
            self.open_dialog(out);
        }
        if hit(&SAVE_SHORTCUT) {
            self.save_session_dialog(out);
        }
        if hit(&FETCH_SHORTCUT) {
            self.fetch.show_dialog();
        }
        if hit(&INSPECTOR_SHORTCUT) {
            self.show_inspector = !self.show_inspector;
        }
        if hit(&SIDEBAR_SHORTCUT) {
            self.sidebar_open = !self.sidebar_open;
        }
        if hit(&PANEL_SHORTCUT) {
            if self.panel_open {
                self.panel_open = false;
            } else {
                // Opening it puts the cursor in the command line.
                self.panel_open = true;
                if self.panel_tab == PanelTab::Terminal {
                    self.focus_command_line = true;
                }
            }
        }
        if hit(&TERMINAL_SHORTCUT) || hit(&TERMINAL_ALT_SHORTCUT) {
            if self.panel_open
                && self.panel_tab == PanelTab::Terminal
                && ctx.memory(|m| m.has_focus(egui::Id::unique(CMD_ID)))
            {
                // Pressed again with the cursor already there: hide it.
                self.panel_open = false;
            } else {
                self.focus_terminal();
            }
        }
    }
}

/// Content of a region, held to the room the region has: it is clipped to it
/// and cannot make it bigger. egui sizes a panel by what is drawn in it and
/// shifts one whose content outgrows it (out of the window, under the status
/// bar, away from its sash), so every region draws its content through this.
fn contained<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let rect = ui.available_rect_before_wrap();
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
    child.set_clip_rect(ui.clip_rect().intersect(rect));
    let result = add(&mut child);
    ui.allocate_rect(rect, Sense::hover());
    result
}

/// The body of a bottom panel tab: scrolls when the panel is shorter than
/// the content wants, instead of the content overflowing the panel. The
/// content gets a finite size to lay itself out in.
fn scrolling_body<R>(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let avail = ui.available_size();
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
        .min_scrolled_height(0.0)
        .show(ui, |ui| {
            let rect = egui::Rect::from_min_size(
                ui.cursor().min,
                Vec2::new(ui.available_width(), avail.y),
            );
            ui.scope_builder(UiBuilder::new().max_rect(rect), add).inner
        })
        .inner
}

/// A panel that is simply not drawn while hidden: the regions slide by the
/// sash themselves (egui's slide animation looked broken with our sizes).
trait ShowIf {
    fn show_if<R>(
        self,
        open: bool,
        ui: &mut egui::Ui,
        add: impl FnOnce(&mut egui::Ui) -> R,
    ) -> Option<egui::InnerResponse<R>>;
}

impl ShowIf for egui::Panel {
    fn show_if<R>(
        self,
        open: bool,
        ui: &mut egui::Ui,
        add: impl FnOnce(&mut egui::Ui) -> R,
    ) -> Option<egui::InnerResponse<R>> {
        open.then(|| self.show(ui, add))
    }
}

/// Which side of the window a resizable region is attached to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Edge {
    Left,
    Right,
    Bottom,
}

/// A region whose edge can be dragged (and which can be pulled out from the
/// window edge while it is hidden).
struct RegionSash {
    id: &'static str,
    edge: Edge,
    /// Where the region sits: the space left when it is drawn.
    avail: egui::Rect,
    open: bool,
    size: f32,
    min: f32,
    max: f32,
    /// Dragging smaller than this hides it; pulling a hidden one out opens it
    /// a little beyond (so it does not flicker at the limit).
    close_below: f32,
}

enum Sashed {
    Nothing,
    Size(f32),
    Open(f32),
    Close,
    /// Double-click: default size (and open).
    Reset,
}

/// The grab zone along the edge of a region, as VS Code's sashes: the
/// resize cursor and a blue line while hovered or dragged; drag to resize,
/// past the minimum to hide, and from the window edge to bring a hidden
/// region back, growing under the pointer. Double-click: default size.
fn region_sash(ui: &mut egui::Ui, s: &RegionSash) -> Sashed {
    let a = s.avail;
    // Where the region's inner edge is, and the zone around it. The hidden
    // zone sits just inside the window edge, where the region would start.
    let (edge, zone) = match (s.edge, s.open) {
        (Edge::Left, true) => {
            let x = a.left() + s.size;
            (
                x,
                egui::Rect::from_x_y_ranges(x - 4.0..=x + 5.0, a.y_range()),
            )
        }
        (Edge::Left, false) => (
            a.left(),
            egui::Rect::from_x_y_ranges(a.left()..=a.left() + 8.0, a.y_range()),
        ),
        (Edge::Right, true) => {
            let x = a.right() - s.size;
            (
                x,
                egui::Rect::from_x_y_ranges(x - 5.0..=x + 4.0, a.y_range()),
            )
        }
        (Edge::Right, false) => {
            // A window that is not maximized resizes by its outermost few
            // points: keep clear of them.
            let inset = if ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false)) {
                0.0
            } else {
                6.0
            };
            (
                a.right() - inset,
                egui::Rect::from_x_y_ranges(
                    a.right() - inset - 12.0..=a.right() - inset,
                    a.y_range(),
                ),
            )
        }
        (Edge::Bottom, true) => {
            let y = a.bottom() - s.size;
            (
                y,
                egui::Rect::from_x_y_ranges(a.x_range(), y - 4.0..=y + 5.0),
            )
        }
        (Edge::Bottom, false) => (
            a.bottom(),
            egui::Rect::from_x_y_ranges(a.x_range(), a.bottom() - 8.0..=a.bottom()),
        ),
    };
    let resp = ui.interact(
        zone,
        egui::Id::unique(("region_sash", s.id)),
        Sense::click_and_drag(),
    );
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(if s.edge == Edge::Bottom {
            egui::CursorIcon::ResizeVertical
        } else {
            egui::CursorIcon::ResizeHorizontal
        });
        let line = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique(("region_sash_line", s.id)),
        ));
        let stroke = Stroke::new(2.0, ACCENT);
        // Inside the window, not half cut off by its edge.
        match s.edge {
            Edge::Bottom => {
                let y = if s.open { edge + 0.5 } else { edge - 1.0 };
                line.hline(a.x_range(), y, stroke);
            }
            Edge::Left => {
                let x = if s.open { edge + 0.5 } else { edge + 1.0 };
                line.vline(x, a.y_range(), stroke);
            }
            Edge::Right => {
                let x = if s.open { edge + 0.5 } else { edge - 1.0 };
                line.vline(x, a.y_range(), stroke);
            }
        }
    }
    if resp.double_clicked() {
        return Sashed::Reset;
    }
    if !resp.dragged() {
        return Sashed::Nothing;
    }
    let Some(p) = resp.interact_pointer_pos() else {
        return Sashed::Nothing;
    };
    let wanted = match s.edge {
        Edge::Left => p.x - a.left(),
        Edge::Right => a.right() - p.x,
        Edge::Bottom => a.bottom() - p.y,
    };
    if s.open {
        if wanted < s.close_below {
            Sashed::Close
        } else {
            Sashed::Size(wanted.clamp(s.min, s.max))
        }
    } else if wanted >= s.close_below + 20.0 {
        Sashed::Open(wanted.clamp(s.min, s.max))
    } else {
        Sashed::Nothing
    }
}

impl eframe::App for FlexviewApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        #[cfg(test)]
        self.regions.clear();
        let ctx = ui.ctx().clone();
        // Commands from widgets, run after the UI pass in order.
        let mut out: Vec<String> = Vec::new();
        let dropped: Vec<_> = ui.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if !dropped.is_empty() {
            // A folder dropped on the window becomes the project folder.
            let (dirs, files): (Vec<_>, Vec<_>) = dropped.into_iter().partition(|p| p.is_dir());
            if let Some(d) = dirs.first() {
                out.push(format!("cd {}", quoted(d)));
            }
            if !files.is_empty() {
                out.push(Self::quoted_open(&files));
            }
        }
        self.shortcuts(&ctx, &mut out);
        // A press in the other side-by-side group focuses it, before anything is
        // drawn, so what the press does acts on that viewer.
        if !self.layout.classic && self.tabs.groups() > 1 && ctx.input(|i| i.pointer.any_pressed())
        {
            if let Some(p) = ctx.input(|i| i.pointer.interact_pos()) {
                if let Some(g) = (0..2).find(|&g| self.group_rects[g].contains(p)) {
                    if g != self.tabs.focused {
                        self.focus_group(g);
                    }
                }
            }
        }
        // Undo / redo, unless a text field has the keys (an empty command
        // line passes them on).
        let focus = ctx.memory(|m| m.focused());
        if focus.is_none() || (focus == Some(egui::Id::unique(CMD_ID)) && self.input.is_empty()) {
            let (undo, redo) = ctx.input_mut(|i| {
                let z = i.consume_key(Modifiers::COMMAND, Key::Z);
                let shift_z = i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
                let y = i.consume_key(Modifiers::COMMAND, Key::Y);
                (z, shift_z || y)
            });
            if undo {
                out.push("undo".into());
            }
            if redo {
                out.push("redo".into());
            }
        }
        // Esc leaves a model series (unless a text field or menu has it).
        if self.session.scene.series.is_some()
            && ctx.memory(|m| m.focused().is_none())
            && !egui::Popup::is_any_open(&ctx)
            && !self.palette.open
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            out.push("mseries off".into());
        }
        // Flip through models one at a time.
        if !self.session.scene.is_empty() {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::PageDown)) {
                out.push("mseries next".into());
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::PageUp)) {
                out.push("mseries previous".into());
            }
        }

        self.type_to_command_line(&ctx);

        // The Explorer follows the working folder (`cd`, Open Folder).
        if self.session.cwd != self.last_cwd {
            self.last_cwd = self.session.cwd.clone();
            self.explorer.set_root(Some(self.last_cwd.clone()));
        }
        if self.title_for.as_deref() != self.explorer.root() {
            self.title_for = self.explorer.root().map(std::path::Path::to_path_buf);
            let title = match self.title_for.as_ref().and_then(|p| p.file_name()) {
                Some(n) => format!("{} — flexview", n.to_string_lossy()),
                None => "flexview".to_string(),
            };
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }

        // Region edges light up in the accent color while hovered or
        // dragged; the contents of each region get the normal strokes back.
        theme::sash_style(ui);
        let epoch = self.layout_epoch;

        // The system window frame belongs to the classic layout; the default
        // one draws its own title bar.
        let classic = self.layout.classic;
        if self.decorations_sent != Some(classic) {
            self.decorations_sent = Some(classic);
            ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(classic));
        }
        if classic {
            self.classic_panels(ui, &mut out);
        } else {
            let title = egui::Panel::top("title_bar")
                .frame(Frame::new().fill(PANEL))
                .exact_size(TITLE_H)
                .show(ui, |ui| {
                    theme::content_style(ui);
                    self.title_bar(ui, &mut out);
                });
            self.track("title", Some(&title));
            let status = egui::Panel::bottom("status")
                .frame(Frame::new().fill(PANEL))
                .exact_size(STATUS_H)
                .show(ui, |ui| {
                    theme::content_style(ui);
                    self.status_bar(ui, &mut out);
                });
            self.track("status", Some(&status));
            let activity = egui::Panel::left("activity_bar")
                .frame(Frame::new().fill(PANEL))
                .resizable(false)
                .exact_size(48.0)
                .show(ui, |ui| {
                    theme::content_style(ui);
                    self.activity_bar(ui);
                });
            self.track("activity", Some(&activity));

            let defaults = crate::layout::Layout::default();

            // The side bar, inspector and command line panel are sized by us
            // (`exact_size`) and dragged by `region_sash`, which also pulls a
            // hidden one out from its edge, as VS Code does.
            let avail = ui.available_rect_before_wrap();
            let open = self.sidebar_open;
            let max_w = (avail.width() - VIEW_MIN_W).max(SIDEBAR_MIN);
            let width = self.layout.sidebar_width.clamp(SIDEBAR_MIN, max_w);
            let sidebar = egui::Panel::left(("sidebar", epoch))
                .resizable(false)
                .exact_size(width)
                .frame(Frame::new().fill(PANEL))
                .show_if(open, ui, |ui| {
                    theme::content_style(ui);
                    // The region keeps its size, whatever its content.
                    contained(ui, |ui| self.sidebar(ui, &mut out));
                });
            self.track("sidebar", sidebar.as_ref());
            match region_sash(
                ui,
                &RegionSash {
                    id: "sidebar",
                    edge: Edge::Left,
                    avail,
                    open,
                    size: width,
                    min: SIDEBAR_MIN,
                    max: max_w,
                    close_below: SIDEBAR_CLOSE_BELOW,
                },
            ) {
                Sashed::Nothing => {}
                Sashed::Size(w) => self.layout.sidebar_width = w,
                Sashed::Open(w) => {
                    self.layout.sidebar_width = w;
                    self.sidebar_open = true;
                }
                Sashed::Close => self.sidebar_open = false,
                Sashed::Reset => {
                    self.layout.sidebar_width = defaults.sidebar_width;
                    self.sidebar_open = true;
                }
            }

            let avail = ui.available_rect_before_wrap();
            let open = self.show_inspector;
            let max_w = (avail.width() - VIEW_MIN_W).max(INSPECTOR_MIN);
            let width = self.layout.inspector_width.clamp(INSPECTOR_MIN, max_w);
            let inspector = egui::Panel::right(("inspector", epoch))
                .resizable(false)
                .exact_size(width)
                .frame(Frame::new().fill(PANEL))
                .show_if(open, ui, |ui| {
                    theme::content_style(ui);
                    // The region keeps its size, whatever its content.
                    contained(ui, |ui| {
                        let (rect, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), TAB_H),
                            Sense::hover(),
                        );
                        let title_rect = ui.painter().text(
                            egui::pos2(rect.left() + 20.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            "INSPECTOR",
                            FontId::new(11.0, theme::strong_family()),
                            TEXT_WEAK,
                        );
                        if self.tabs.groups() > 1 {
                            // Two viewers are open: say which one the controls act on.
                            let name = self.tabs.focused_title(&self.session);
                            ui.painter().with_clip_rect(rect).text(
                                egui::pos2(title_rect.right() + 8.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                format!("· {name}"),
                                FontId::proportional(12.0),
                                TEXT_FAINT,
                            );
                        }
                        Frame::new()
                            .inner_margin(Margin::symmetric(10, 0))
                            .show(ui, |ui| {
                                // Content wider than the panel scrolls instead of pushing the
                                // panel out of the window (egui shifts an overflowing panel).
                                egui::ScrollArea::horizontal()
                                    .id_salt("inspector_h")
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        out.extend(self.inspector.show(ui, &mut self.session));
                                    });
                            });
                    });
                });
            self.track("inspector", inspector.as_ref());
            match region_sash(
                ui,
                &RegionSash {
                    id: "inspector",
                    edge: Edge::Right,
                    avail,
                    open,
                    size: width,
                    min: INSPECTOR_MIN,
                    max: max_w,
                    close_below: INSPECTOR_CLOSE_BELOW,
                },
            ) {
                Sashed::Nothing => {}
                Sashed::Size(w) => self.layout.inspector_width = w,
                Sashed::Open(w) => {
                    self.layout.inspector_width = w;
                    self.show_inspector = true;
                }
                Sashed::Close => self.show_inspector = false,
                Sashed::Reset => {
                    self.layout.inspector_width = defaults.inspector_width;
                    self.show_inspector = true;
                }
            }

            let avail = ui.available_rect_before_wrap();
            let open = self.panel_open;
            let max_h = (avail.height() - TAB_H - VIEW_MIN_H).max(PANEL_MIN);
            let maximized = self.panel_maximized;
            let height = if maximized {
                (avail.height() - TAB_H - 60.0).max(PANEL_MIN)
            } else {
                self.layout.panel_height.clamp(PANEL_MIN, max_h)
            };
            let shown = egui::Panel::bottom(("panel", epoch))
                .resizable(false)
                .exact_size(height)
                .frame(Frame::new().fill(PANEL))
                .show_if(open, ui, |ui| {
                    theme::content_style(ui);
                    // The region keeps its size, whatever its content.
                    contained(ui, |ui| self.bottom_panel(ui, &ctx, &mut out));
                });
            self.track("panel", shown.as_ref());
            if shown.is_none() {
                self.terminal_rect = None;
            }
            match region_sash(
                ui,
                &RegionSash {
                    id: "panel",
                    edge: Edge::Bottom,
                    avail,
                    open,
                    size: height,
                    min: PANEL_MIN,
                    max: max_h,
                    close_below: PANEL_CLOSE_BELOW,
                },
            ) {
                Sashed::Nothing => {}
                Sashed::Size(h) => {
                    self.layout.panel_height = h;
                    self.panel_maximized = false;
                }
                Sashed::Open(h) => {
                    self.layout.panel_height = h;
                    self.panel_open = true;
                    self.panel_maximized = false;
                }
                Sashed::Close => {
                    self.panel_open = false;
                    self.panel_maximized = false;
                }
                Sashed::Reset => {
                    self.layout.panel_height = defaults.panel_height;
                    self.panel_open = true;
                    self.panel_maximized = false;
                }
            }
            if !self.sequence_visible() {
                self.sequence.hovered = None;
                self.sequence.preview = None;
            }
        }
        if self.show_pae {
            let mut open = true;
            let mut commands = Vec::new();
            egui::Window::new("Predicted aligned error")
                .open(&mut open)
                .default_size([440.0, 500.0])
                .resizable(true)
                .show(&ctx, |ui| {
                    commands = self.pae_plot.show(ui, &self.session.scene);
                });
            self.show_pae = open;
            out.extend(commands);
        } else {
            self.pae_plot.hovered = None;
            self.pae_plot.preview = None;
        }
        if self.show_clusters {
            let mut open = true;
            let mut commands = Vec::new();
            egui::Window::new("Cluster RMSD")
                .open(&mut open)
                .default_size([420.0, 460.0])
                .resizable(true)
                .show(&ctx, |ui| {
                    commands = self.cluster_plot.show(
                        ui,
                        &self.session.scene,
                        self.session.cluster_matrix.as_ref(),
                    );
                });
            self.show_clusters = open;
            out.extend(commands);
        }
        if self.show_volume {
            let mut open = true;
            let mut actions = Vec::new();
            egui::Window::new("Volume viewer")
                .open(&mut open)
                .default_size([380.0, 260.0])
                .default_pos(ctx.content_rect().right_top() + egui::vec2(-700.0, 60.0))
                .resizable(true)
                .show(&ctx, |ui| {
                    actions = self.volume_panel.show(ui, &self.session.scene);
                });
            self.show_volume = open;
            for a in actions {
                match a {
                    crate::volume_panel::VolumeAction::Preview(id, level) => {
                        if let Some(v) = self
                            .session
                            .scene
                            .get_mut(id)
                            .and_then(|m| m.volume.as_mut())
                        {
                            v.display.level = level;
                        }
                    }
                    crate::volume_panel::VolumeAction::Command(c) => out.push(c),
                }
            }
        }
        self.dialogs(&ctx, &mut out);
        // Enter with the cursor nowhere goes to the command line.
        if ctx.memory(|m| m.focused().is_none())
            && !self.palette.open
            && !egui::Popup::is_any_open(&ctx)
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter))
        {
            self.focus_terminal();
        }
        let preview = self
            .sequence
            .preview
            .clone()
            .or(self.pae_plot.preview.clone());
        self.apply_drag_preview(preview);
        // Ctrl+C with residues selected copies their sequence, unless a
        // text field has focus or the pointer is over the log (text copy).
        let copy_pressed = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)));
        let over_log = self
            .terminal_rect
            .zip(ctx.pointer_hover_pos())
            .is_some_and(|(r, p)| r.contains(p));
        if copy_pressed && !over_log && ctx.memory(|m| m.focused().is_none()) {
            let scene = &self.session.scene;
            let segments = flexview_core::sequence::segments(scene, &scene.selection);
            if !segments.is_empty() {
                let text = flexview_core::sequence::to_text(&segments);
                self.copy_text(&ctx, text);
            }
        }
        // Folders being watched: open files that appeared (`watch`).
        if !self.session.watches.is_empty() {
            flexview_cmd::watch::poll(&mut self.session, false);
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        // turn/move/roll over frames: one step per drawn frame.
        if !self.session.scene.motions.is_empty() {
            self.session.scene.step_motions();
            ctx.request_repaint();
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            theme::content_style(ui);
            if classic {
                self.classic_central(ui, frame, &mut out);
            } else if self.tabs.groups() < 2 {
                self.group_ui(ui, 0, frame, &mut out);
            } else {
                // Two groups side by side with a draggable edge between them.
                theme::sash_style(ui);
                let avail = ui.available_width();
                egui::Panel::left(("editor_group", epoch))
                    .frame(Frame::new())
                    .default_size(avail / 2.0)
                    .size_range(Rangef::new(
                        GROUP_MIN_W,
                        (avail - GROUP_MIN_W).max(GROUP_MIN_W),
                    ))
                    .show(ui, |ui| {
                        theme::content_style(ui);
                        ui.take_available_space();
                        self.group_ui(ui, 0, frame, &mut out);
                    });
                theme::content_style(ui);
                self.group_ui(ui, 1, frame, &mut out);
            }
        });
        self.series_bar(&ctx, &mut out);
        for c in out {
            self.execute(&c);
        }
        self.sync_linked_cameras();

        if !self.startup.is_empty() {
            // The viewport has its real size now; `view` fits it.
            for c in std::mem::take(&mut self.startup) {
                self.execute(&c);
                // So `--cmd "ui viewer new" --cmd "open x"` opens x in the new viewer.
                self.handle_effects(&ctx);
            }
            ctx.request_repaint();
        }
        if !classic {
            self.window_edges(&ctx);
        }
        self.handle_effects(&ctx);
        self.keep_layout();
    }

    fn on_exit(&mut self) {
        self.sync_layout();
        self.layout.save(&self.session.config_dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::App;

    /// The real window layout run without a window: frames with pointer
    /// input injected, to check what dragging the edges does.
    struct Rig {
        ctx: egui::Context,
        app: FlexviewApp,
        frame: eframe::Frame,
        time: f64,
        size: egui::Vec2,
    }

    impl Rig {
        fn new() -> Rig {
            let dir = std::env::temp_dir().join(format!("fv_rig_{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let mut session = Session::new();
            session.config_dir = dir;
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            let app = FlexviewApp::with_renderer(session, Vec::new(), false, None);
            let mut rig = Rig {
                ctx,
                app,
                frame: eframe::Frame::_new_kittest(),
                time: 0.0,
                size: egui::vec2(1500.0, 900.0),
            };
            for _ in 0..5 {
                rig.step(vec![]);
            }
            rig
        }

        fn step(&mut self, events: Vec<egui::Event>) {
            self.time += 1.0 / 60.0;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
                time: Some(self.time),
                events,
                focused: true,
                ..Default::default()
            };
            let (app, frame) = (&mut self.app, &mut self.frame);
            let mut out = self.ctx.run_ui(input, |ui| app.ui(ui, frame));
            out.textures_delta.clear();
        }

        fn button(p: egui::Pos2, pressed: bool) -> egui::Event {
            egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }
        }

        /// Press at `from`, drag to `to` in steps, release.
        fn drag(&mut self, from: egui::Pos2, to: egui::Pos2) {
            self.step(vec![egui::Event::PointerMoved(from)]);
            self.step(vec![egui::Event::PointerMoved(from)]);
            self.step(vec![Self::button(from, true)]);
            for i in 1..=10 {
                let p = from + (to - from) * (i as f32 / 10.0);
                self.step(vec![egui::Event::PointerMoved(p)]);
            }
            self.step(vec![Self::button(to, false)]);
            for _ in 0..3 {
                self.step(vec![]);
            }
        }

        /// y of the top edge of the bottom panel at its current height.
        fn panel_edge(&self) -> f32 {
            self.size.y - STATUS_H - self.app.layout.panel_height
        }
    }

    /// The classic layout draws, runs a command from its toolbar, opens
    /// and hides its regions, and leaves again; the choice is kept.
    #[test]
    fn classic_layout_switches_and_persists() {
        let mut rig = Rig::new();
        assert!(!rig.app.layout.classic);
        rig.app.execute("ui layout classic");
        rig.app.handle_effects(&rig.ctx.clone());
        for _ in 0..5 {
            rig.step(vec![]);
        }
        assert!(rig.app.layout.classic);
        assert_eq!(rig.app.decorations_sent, Some(true));
        // Regions of the classic arrangement come and go.
        rig.app.show_sequence = true;
        rig.app.show_inspector = false;
        rig.app.panel_open = false;
        rig.app.sidebar_open = true;
        for _ in 0..3 {
            rig.step(vec![]);
        }
        rig.app.show_inspector = true;
        rig.app.panel_open = true;
        for _ in 0..3 {
            rig.step(vec![]);
        }
        // A viewer tab command still works while the tabs are hidden.
        rig.app.execute("ui viewer new");
        rig.app.handle_effects(&rig.ctx.clone());
        for _ in 0..3 {
            rig.step(vec![]);
        }
        rig.app.sync_layout();
        let json = rig.app.layout.to_json();
        assert!(json.contains("\"classic\":true"));
        assert!(rig.app.execute_err("ui layout nonsense"));
        rig.app.execute("ui layout default");
        rig.app.handle_effects(&rig.ctx.clone());
        for _ in 0..5 {
            rig.step(vec![]);
        }
        assert!(!rig.app.layout.classic);
        assert_eq!(rig.app.decorations_sent, Some(false));
    }

    #[test]
    fn dragging_the_side_bar_edge_resizes_it() {
        let mut rig = Rig::new();
        let w0 = rig.app.layout.sidebar_width;
        let edge_x = 48.0 + w0;
        rig.drag(
            egui::pos2(edge_x - 2.0, 300.0),
            egui::pos2(edge_x + 60.0, 300.0),
        );
        let w1 = rig.app.layout.sidebar_width;
        assert!(w1 > w0 + 40.0, "side bar {w0} -> {w1}");
    }

    /// Where a region was drawn last frame.
    fn region(rig: &Rig, name: &str) -> Option<egui::Rect> {
        rig.app.regions.iter().find(|r| r.0 == name).map(|r| r.1)
    }

    /// What must hold in every configuration: each region sits where it
    /// belongs and has the size it was given, whatever it contains. A
    /// region whose content outgrows it used to be shifted out of place
    /// (plot tab in a short panel), taking its tabs and sash with it.
    fn check_layout(rig: &Rig, what: &str) {
        let win = egui::Rect::from_min_size(egui::Pos2::ZERO, rig.size);
        // Panels are a pixel taller than asked (their separator line).
        let e = 1.6;
        let near = |a: f32, b: f32| (a - b).abs() <= e;
        let title = region(rig, "title").expect("title bar");
        let status = region(rig, "status").expect("status bar");
        assert!(
            near(title.top(), 0.0) && near(title.height(), TITLE_H),
            "{what}: title {title:?}"
        );
        assert!(near(title.width(), win.width()), "{what}: title {title:?}");
        assert!(
            near(status.bottom(), win.bottom()) && near(status.height(), STATUS_H),
            "{what}: status {status:?}"
        );
        let (top, bottom) = (title.bottom(), status.top());
        let activity = region(rig, "activity").expect("activity bar");
        let mut left = activity.right();
        let mut right = win.right();
        assert!(
            near(activity.top(), top) && near(activity.bottom(), bottom),
            "{what}: activity {activity:?}"
        );
        if let Some(s) = region(rig, "sidebar") {
            assert!(near(s.left(), left), "{what}: sidebar {s:?}");
            assert!(
                near(s.top(), top) && near(s.bottom(), bottom),
                "{what}: sidebar {s:?}"
            );
            left = s.right();
        }
        if let Some(i) = region(rig, "inspector") {
            assert!(near(i.right(), right), "{what}: inspector {i:?}");
            assert!(
                near(i.top(), top) && near(i.bottom(), bottom),
                "{what}: inspector {i:?}"
            );
            right = i.left();
        }
        if let Some(p) = region(rig, "panel") {
            assert!(
                near(p.bottom(), bottom),
                "{what}: panel {p:?} (status top {bottom})"
            );
            assert!(
                near(p.left(), left) && near(p.right(), right),
                "{what}: panel {p:?} (between {left} and {right})"
            );
            assert!(p.top() >= top - e, "{what}: panel {p:?}");
        }
        assert!(
            left < right,
            "{what}: no room left between regions ({left}..{right})"
        );
    }

    #[test]
    fn no_configuration_of_the_regions_breaks_the_layout() {
        let mut rig = Rig::new();
        rig.app
            .execute("open ../../testdata/1a0m.pdb ../../testdata/3fx2.pdb");
        rig.app.handle_effects(&rig.ctx.clone());
        rig.app.show_sequence = true;
        rig.app.show_plot = true;
        let tabs = [PanelTab::Terminal, PanelTab::Sequence, PanelTab::Plot];
        let heights = [0.0, PANEL_MIN, 140.0, 220.0, 1000.0];
        for size in [
            (1500.0, 900.0),
            (1000.0, 620.0),
            (800.0, 520.0), // the smallest window the app allows
        ] {
            rig.size = egui::vec2(size.0, size.1);
            for sidebar in [None, Some(SidebarView::Explorer), Some(SidebarView::Models)] {
                for inspector in [
                    None,
                    Some(crate::inspector::Tab::Display),
                    Some(crate::inspector::Tab::Analyze),
                ] {
                    for tab in tabs {
                        for h in heights {
                            for (maximized, plot_level) in [
                                (false, crate::plot::Level::Models),
                                (false, crate::plot::Level::Residues),
                                (true, crate::plot::Level::Models),
                            ] {
                                rig.app.sidebar_open = sidebar.is_some();
                                if let Some(v) = sidebar {
                                    rig.app.sidebar_view = v;
                                }
                                rig.app.show_inspector = inspector.is_some();
                                if let Some(t) = inspector {
                                    rig.app.inspector.tab = t;
                                }
                                rig.app.panel_open = true;
                                rig.app.panel_tab = tab;
                                rig.app.panel_maximized = maximized;
                                rig.app.layout.panel_height = h;
                                rig.app.score_plot.level = plot_level;
                                for _ in 0..4 {
                                    rig.step(vec![]);
                                }
                                let what = format!(
                                    "{size:?} sidebar {sidebar:?} inspector {inspector:?} {tab:?} h={h} max={maximized}"
                                );
                                check_layout(&rig, &what);
                            }
                        }
                    }
                }
            }
        }
    }

    /// The classic arrangement: regions stay inside the window, above the
    /// status bar and beside each other, whatever they contain.
    #[test]
    fn the_classic_layout_does_not_break_either() {
        let mut rig = Rig::new();
        rig.app
            .execute("open ../../testdata/1a0m.pdb ../../testdata/3fx2.pdb; ui layout classic");
        rig.app.handle_effects(&rig.ctx.clone());
        rig.app.show_sequence = true;
        for size in [(1500.0, 900.0), (800.0, 520.0)] {
            rig.size = egui::vec2(size.0, size.1);
            for sidebar in [false, true] {
                for inspector in [false, true] {
                    for panel in [false, true] {
                        for h in [0.0, 140.0, 1000.0] {
                            rig.app.sidebar_open = sidebar;
                            rig.app.show_inspector = inspector;
                            rig.app.panel_open = panel;
                            rig.app.layout.panel_height = h;
                            for _ in 0..6 {
                                rig.step(vec![]);
                            }
                            let what = format!(
                                "{size:?} sidebar {sidebar} inspector {inspector} log {panel} h={h}"
                            );
                            let win = egui::Rect::from_min_size(egui::Pos2::ZERO, rig.size);
                            let status = region(&rig, "status").expect("status");
                            for (name, r) in &rig.app.regions {
                                assert!(
                                    win.expand(1.6).contains_rect(*r),
                                    "{what}: {name} {r:?} outside the window"
                                );
                                if *name != "status" {
                                    assert!(
                                        r.bottom() <= status.top() + 1.6,
                                        "{what}: {name} {r:?} reaches the status bar {status:?}"
                                    );
                                }
                            }
                            let l = region(&rig, "sidebar").map_or(0.0, |s| s.right());
                            let r = region(&rig, "inspector").map_or(win.right(), |s| s.left());
                            assert!(l + 100.0 < r, "{what}: view squeezed between {l} and {r}");
                        }
                    }
                }
            }
        }
    }

    /// The reported bug: the plot tab in a short panel used to push the
    /// panel out of place, so neither its tabs nor its edge could be used.
    #[test]
    fn a_short_plot_panel_can_still_be_switched_and_resized() {
        let mut rig = Rig::new();
        rig.app
            .execute("open ../../testdata/1a0m.pdb ../../testdata/3fx2.pdb");
        rig.app.handle_effects(&rig.ctx.clone());
        for tab in [PanelTab::Plot, PanelTab::Sequence] {
            rig.app.show_plot = true;
            rig.app.show_sequence = true;
            rig.app.panel_open = true;
            rig.app.panel_tab = tab;
            rig.app.layout.panel_height = PANEL_MIN;
            for _ in 0..4 {
                rig.step(vec![]);
            }
            // The edge can be dragged up...
            let x = 700.0;
            let y = rig.panel_edge();
            rig.drag(egui::pos2(x, y), egui::pos2(x, y - 60.0));
            let h = rig.app.layout.panel_height;
            assert!(h > PANEL_MIN + 40.0, "{tab:?}: panel {PANEL_MIN} -> {h}");
            // ...and back to the minimum.
            let y = rig.panel_edge();
            rig.drag(egui::pos2(x, y), egui::pos2(x, y + 60.0));
            assert!(
                rig.app.layout.panel_height < h - 40.0,
                "{tab:?}: dragged down"
            );
            // The first tab (command line) can be clicked.
            let p = region(&rig, "panel").expect("panel");
            let click = egui::pos2(p.left() + 30.0, p.top() + 17.0);
            rig.step(vec![egui::Event::PointerMoved(click)]);
            rig.step(vec![Rig::button(click, true)]);
            rig.step(vec![Rig::button(click, false)]);
            rig.step(vec![]);
            assert_eq!(
                rig.app.panel_tab,
                PanelTab::Terminal,
                "{tab:?}: back to the command line"
            );
        }
    }

    #[test]
    fn dragging_the_command_line_panel_edge_resizes_it() {
        let mut rig = Rig::new();
        let x = 700.0;
        // Anywhere along the zone around the edge.
        for dy in [-3.0, 0.0, 3.0] {
            let y = rig.panel_edge() + dy;
            let h = rig.app.layout.panel_height;
            rig.drag(egui::pos2(x, y), egui::pos2(x, y - 50.0));
            let h1 = rig.app.layout.panel_height;
            assert!(
                h1 > h + 40.0,
                "offset {dy}: panel {h} -> {h1} after dragging up"
            );
        }
        // And down again.
        let y = rig.panel_edge();
        let h1 = rig.app.layout.panel_height;
        rig.drag(egui::pos2(x, y), egui::pos2(x, y + 80.0));
        let h2 = rig.app.layout.panel_height;
        assert!(h2 < h1 - 60.0, "panel {h1} -> {h2} after dragging down");
        // Dragging to the very bottom hides the panel.
        let y = rig.panel_edge();
        rig.drag(egui::pos2(x, y), egui::pos2(x, 890.0));
        assert!(!rig.app.panel_open, "dragged shut");
    }

    #[test]
    fn the_panel_resizes_when_maximized_too() {
        let mut rig = Rig::new();
        rig.app.panel_maximized = true;
        for _ in 0..3 {
            rig.step(vec![]);
        }
        // Maximized: its top is a little below the editor's tab bar.
        let y = rig.size.y - STATUS_H - (rig.size.y - TITLE_H - STATUS_H - TAB_H - 60.0);
        rig.drag(egui::pos2(700.0, y), egui::pos2(700.0, y + 300.0));
        assert!(!rig.app.panel_maximized, "leaves maximized");
        let h = rig.app.layout.panel_height;
        assert!(
            h > PANEL_MIN && h < 500.0,
            "height after dragging down: {h}"
        );
    }

    #[test]
    fn ctrl_oe_opens_and_closes_the_command_line() {
        let mut rig = Rig::new();
        // Ctrl+Ö on a German keyboard arrives as the key at the place of `;`.
        let ctrl_oe = || {
            vec![egui::Event::Key {
                key: Key::Semicolon,
                physical_key: Some(Key::Semicolon),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            }]
        };
        rig.app.panel_open = false;
        rig.step(vec![]);
        rig.step(ctrl_oe());
        assert!(rig.app.panel_open, "opened");
        assert_eq!(rig.app.panel_tab, PanelTab::Terminal);
        // The cursor is in the command line after a frame; pressing again hides it.
        for _ in 0..3 {
            rig.step(vec![]);
        }
        rig.step(ctrl_oe());
        assert!(!rig.app.panel_open, "closed again");
    }

    #[test]
    fn hidden_regions_can_be_pulled_out_by_their_edge() {
        // Side bar: from the activity bar's edge to the right.
        let mut rig = Rig::new();
        rig.app.sidebar_open = false;
        for _ in 0..30 {
            rig.step(vec![]);
        }
        rig.drag(egui::pos2(50.0, 300.0), egui::pos2(300.0, 300.0));
        assert!(rig.app.sidebar_open, "side bar pulled out");
        // Inspector: from the window's right edge to the left.
        let mut rig = Rig::new();
        rig.app.show_inspector = false;
        for _ in 0..30 {
            rig.step(vec![]);
        }
        let x = rig.size.x - 7.0;
        rig.drag(egui::pos2(x, 300.0), egui::pos2(x - 300.0, 300.0));
        assert!(rig.app.show_inspector, "inspector pulled out");
        // Command line: from the status bar's top edge upwards.
        let mut rig = Rig::new();
        rig.app.panel_open = false;
        for _ in 0..30 {
            rig.step(vec![]);
        }
        let y = rig.size.y - STATUS_H - 2.0;
        rig.drag(egui::pos2(700.0, y), egui::pos2(700.0, y - 250.0));
        assert!(rig.app.panel_open, "command line pulled out");
        assert!(rig.app.layout.panel_height > 150.0);
    }

    #[test]
    fn dragging_the_inspector_edge_resizes_it_and_hiding_pulls_back() {
        let mut rig = Rig::new();
        let w0 = rig.app.layout.inspector_width;
        let edge_x = rig.size.x - w0;
        rig.drag(egui::pos2(edge_x, 300.0), egui::pos2(edge_x - 60.0, 300.0));
        let w1 = rig.app.layout.inspector_width;
        assert!(w1 > w0 + 40.0, "inspector {w0} -> {w1}");
        // Drag its edge to the right window edge: hidden. Pull it out again:
        // it grows under the pointer.
        let edge_x = rig.size.x - w1;
        rig.drag(
            egui::pos2(edge_x, 300.0),
            egui::pos2(rig.size.x - 2.0, 300.0),
        );
        assert!(!rig.app.show_inspector, "hidden by dragging");
        for _ in 0..30 {
            rig.step(vec![]);
        }
        let x = rig.size.x - 6.0;
        rig.drag(egui::pos2(x, 300.0), egui::pos2(rig.size.x - 330.0, 300.0));
        assert!(rig.app.show_inspector, "pulled out");
        let w = rig.app.layout.inspector_width;
        assert!((w - 324.0).abs() < 12.0, "grew with the pointer: {w}");
    }

    #[test]
    fn narrowing_the_inspector_never_pushes_it_out_of_the_window() {
        for tab in crate::inspector::Tab::ALL {
            narrow_inspector(tab);
        }
    }

    fn narrow_inspector(tab: crate::inspector::Tab) {
        let mut rig = Rig::new();
        rig.app.inspector.tab = tab;
        let w0 = rig.app.layout.inspector_width;
        let from = egui::pos2(rig.size.x - w0, 300.0);
        rig.step(vec![egui::Event::PointerMoved(from)]);
        rig.step(vec![egui::Event::PointerMoved(from)]);
        rig.step(vec![Rig::button(from, true)]);
        for i in 1..=40 {
            let p = from + egui::vec2(i as f32 * 8.0, 0.0);
            rig.step(vec![egui::Event::PointerMoved(p)]);
            if rig.app.show_inspector {
                let right = rig.app.viewports[0].rect.right();
                assert!(
                    right <= rig.size.x - INSPECTOR_MIN + 1.0,
                    "step {i}: the view reaches x={right}, into the inspector"
                );
            }
        }
        assert!(!rig.app.show_inspector, "dragged far enough: hidden");
    }
}
