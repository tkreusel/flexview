//! Window layout: one top bar (menus + toolbar), model panel (left),
//! inspector (right), log + command line (bottom), status bar, 3D viewport
//! (center), and tool windows (PAE, volume viewer, dialogs).
//!
//! The GUI never mutates the scene directly for user-visible actions; it
//! issues commands (`show #2 models`, `view #3`, `open "..."`) so that the
//! log records everything and scripts can reproduce it. Camera dragging and
//! slider previews (one command on release) are the exceptions.

use std::cell::RefCell;
use std::rc::Rc;

use eframe::egui::{
    self, Align, Color32, CornerRadius, Key, KeyboardShortcut, Layout, Margin, Modifiers, RichText,
    Sense, Stroke,
};
use flexview_cmd::{COMMANDS, Effect, Level, Session, Tool, run_logged};
use flexview_gfx::Renderer;

use crate::dialogs::{CommandReference, DialogAction, ExportDialog, FetchDialog, WatchDialog};
use crate::inspector::Inspector;
use crate::models::ModelPanel;
use crate::saver::WindowSaver;
use crate::theme::{self, ACCENT, BORDER, PANEL, TEXT, TEXT_FAINT, TEXT_WEAK};
use crate::viewport::Viewport;
use crate::widgets::{self, Target, cmd, tool_button, tool_toggle, vrule};

pub(crate) const OPEN_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
pub(crate) const SAVE_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
pub(crate) const EXPORT_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::S);
pub(crate) const FETCH_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, Key::F);
pub(crate) const INSPECTOR_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, Key::I);
const CMD_ID: &str = "command_line";

/// A named toolbar group: (label, tooltip, command) per button.
type ToolGroup = (&'static str, Vec<(String, String, String)>);

pub struct FlexviewApp {
    pub(crate) session: Session,
    pub(crate) viewport: Viewport,
    sequence: crate::sequence::SequenceView,
    pae_plot: crate::pae_plot::PaePlot,
    pub(crate) score_plot: crate::plot::ScorePlot,
    pub(crate) show_plot: bool,
    cluster_plot: crate::cluster_plot::ClusterPlot,
    pub(crate) show_clusters: bool,
    volume_panel: crate::volume_panel::VolumePanel,
    pub(crate) models: ModelPanel,
    pub(crate) inspector: Inspector,
    pub(crate) fetch: FetchDialog,
    pub(crate) export: ExportDialog,
    pub(crate) watch: WatchDialog,
    pub(crate) reference: CommandReference,
    pub(crate) show_volume: bool,
    pub(crate) show_models: bool,
    pub(crate) show_log: bool,
    pub(crate) show_sequence: bool,
    pub(crate) show_pae: bool,
    pub(crate) show_inspector: bool,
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
    /// Panel layout, kept in ~/.flexview/ui.json; sizes are updated from
    /// the panels each frame.
    layout: crate::layout::Layout,
    /// What ui.json holds now, and when it was last compared.
    layout_saved: String,
    layout_checked: std::time::Instant,
}

impl FlexviewApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        mut session: Session,
        startup: Vec<String>,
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
        let viewport = Viewport::new(renderer.clone());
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
        FlexviewApp {
            session,
            viewport,
            sequence: Default::default(),
            pae_plot: Default::default(),
            score_plot: Default::default(),
            show_plot: false,
            cluster_plot: Default::default(),
            show_clusters: false,
            volume_panel: Default::default(),
            models,
            inspector,
            fetch: Default::default(),
            export: Default::default(),
            watch: Default::default(),
            reference: Default::default(),
            show_volume: false,
            show_models: layout.show_models,
            show_log: layout.show_log,
            show_sequence: layout.show_sequence,
            show_pae: false,
            show_inspector: layout.show_inspector,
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
        }
    }

    pub(crate) fn execute(&mut self, text: &str) {
        run_logged(&mut self.session, text);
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
                    self.show_plot = true;
                }
                Effect::ModelTable(table) => {
                    self.models.table_view = table;
                    self.show_models = true;
                }
                Effect::Tool { tool, show } => match tool {
                    Tool::Models => self.show_models = show,
                    Tool::Log => self.show_log = show,
                    Tool::Sequence => self.show_sequence = show,
                    Tool::Pae => self.show_pae = show,
                    Tool::Volume => self.show_volume = show,
                    Tool::Inspector => self.show_inspector = show,
                    Tool::Commands => self.reference.open = show,
                    Tool::Plot => self.show_plot = show,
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

    // ------------------------------------------------------------- Top bar

    /// Toolbar actions in groups; groups that do not fit the window go
    /// into a "More" menu, last group first.
    fn toolbar_groups(&self) -> Vec<ToolGroup> {
        let scene = &self.session.scene;
        let t = Target::of(scene);
        let s = t.spec;
        let tiled = scene.tiling.is_some();
        let tip = |what: &str| format!("{what} ({})", t.describe());
        vec![
            (
                "View",
                vec![
                    (
                        "Fit".into(),
                        "Fit all shown models in view".into(),
                        "view".into(),
                    ),
                    (
                        "Reset".into(),
                        "Stop motion and reset the orientation (view orient)".into(),
                        "stop; view orient".into(),
                    ),
                    (
                        "Superpose".into(),
                        "Superpose every model on #1 (Arrange tab for options)".into(),
                        "matchmaker all to #1".into(),
                    ),
                    if tiled {
                        (
                            "Untile".into(),
                            "Put models back where they were before tiling".into(),
                            "tile off".into(),
                        )
                    } else {
                        (
                            "Tile".into(),
                            "Arrange models in a grid".into(),
                            "tile".into(),
                        )
                    },
                    (
                        "Prev".into(),
                        "Show the previous model only (PageUp)".into(),
                        "mseries previous".into(),
                    ),
                    (
                        "Next".into(),
                        "Show the next model only (PageDown)".into(),
                        "mseries next".into(),
                    ),
                ],
            ),
            (
                "Color",
                vec![
                    (
                        "pLDDT".into(),
                        tip("Color by B-factor / pLDDT, AlphaFold palette"),
                        cmd(&["color bfactor", s, "palette alphafold"]),
                    ),
                    (
                        "Chain".into(),
                        tip("Color by chain"),
                        cmd(&["color bychain", s]),
                    ),
                    (
                        "Rainbow".into(),
                        tip("N- to C-terminus rainbow"),
                        cmd(&["rainbow", s]),
                    ),
                ],
            ),
        ]
    }

    fn top_bar(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        let font = egui::FontId::proportional(12.5);
        let pad = ui.spacing().button_padding.x * 2.0 + 2.0;
        let text_w = |ui: &egui::Ui, s: &str| {
            ui.fonts_mut(|f| f.layout_no_wrap(s.to_string(), font.clone(), TEXT).size().x) + pad
        };
        let groups = self.toolbar_groups();
        let empty = self.session.scene.is_empty();
        let t = Target::of(&self.session.scene);
        let s = t.spec;
        // Widths: menus, Open/Fetch, groups, the Color/Display dropdowns,
        // the right side. Rules between groups count 11 px each.
        let menus_w: f32 = [
            "File",
            "Edit",
            "Select",
            "Actions",
            "Structure",
            "Analysis",
            "View",
            "Tools",
            "Help",
        ]
        .iter()
        .map(|m| text_w(ui, m) - pad + 13.0)
        .sum::<f32>()
            + 11.0;
        let files_w = text_w(ui, "Open") + text_w(ui, "Fetch") + 11.0;
        let group_w: Vec<f32> = groups
            .iter()
            .map(|(_, items)| items.iter().map(|(l, _, _)| text_w(ui, l)).sum::<f32>() + 11.0)
            .collect();
        let drop_w = text_w(ui, "Color ▾") + text_w(ui, "Display ▾");
        let right_w =
            text_w(ui, "Export") + text_w(ui, "Sequence") + text_w(ui, "Inspector") + 30.0;
        let more_w = text_w(ui, "More ▾") + 6.0;
        let avail = ui.available_width();
        // Drop the dropdowns first, then groups from the last.
        let mut show_drops = true;
        let mut shown_groups = groups.len();
        let mut show_files = true;
        let total = |drops: bool, n: usize, files: bool| {
            menus_w
                + if files { files_w } else { 0.0 }
                + group_w[..n].iter().sum::<f32>()
                + if drops { drop_w } else { 0.0 }
                + right_w
                + if drops && n == groups.len() && files {
                    0.0
                } else {
                    more_w
                }
        };
        if total(show_drops, shown_groups, show_files) > avail {
            show_drops = false;
        }
        while shown_groups > 0 && total(show_drops, shown_groups, show_files) > avail {
            shown_groups -= 1;
        }
        if total(show_drops, shown_groups, show_files) > avail {
            show_files = false;
        }
        let overflow = !show_drops || shown_groups < groups.len() || !show_files;

        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.scope(|ui| {
                ui.visuals_mut().button_frame = false;
                ui.spacing_mut().item_spacing.x = 13.0;
                self.menus(ui, out);
            });
            vrule(ui);
            if show_files {
                if tool_button(ui, "Open")
                    .on_hover_text("Open structures, maps, scripts or sessions (Ctrl+O)")
                    .clicked()
                {
                    self.open_dialog(out);
                }
                if tool_button(ui, "Fetch")
                    .on_hover_text("Open by PDB, AlphaFold DB or EMDB ID (Ctrl+F)")
                    .clicked()
                {
                    self.fetch.show_dialog();
                }
                vrule(ui);
            }
            ui.add_enabled_ui(!empty, |ui| {
                for (_, items) in &groups[..shown_groups] {
                    for (label, tip, c) in items {
                        if tool_button(ui, label)
                            .on_hover_text(format!("{tip}\n{c}"))
                            .clicked()
                        {
                            out.push(c.clone());
                        }
                    }
                    vrule(ui);
                }
                if show_drops {
                    ui.visuals_mut().button_frame = false;
                    ui.menu_button("Color ▾", |ui| crate::models::color_menu(ui, s, out))
                        .response
                        .on_hover_text(format!("More colorings ({})", t.describe()));
                    ui.menu_button("Display ▾", |ui| crate::models::display_menu(ui, s, out))
                        .response
                        .on_hover_text(format!(
                            "Show, hide and style atoms, cartoons and surfaces ({})",
                            t.describe()
                        ));
                }
            });
            if overflow {
                ui.visuals_mut().button_frame = false;
                ui.menu_button("More ▾", |ui| {
                    if !show_files {
                        if ui.button("Open…").clicked() {
                            ui.close();
                            self.open_dialog(out);
                        }
                        if ui.button("Fetch by ID…").clicked() {
                            ui.close();
                            self.fetch.show_dialog();
                        }
                        ui.separator();
                    }
                    ui.add_enabled_ui(!empty, |ui| {
                        for (name, items) in &groups[shown_groups..] {
                            ui.label(theme::section_label(name));
                            for (label, tip, c) in items {
                                crate::widgets::menu_cmd(ui, label, c.clone(), out);
                                let _ = tip;
                            }
                            ui.separator();
                        }
                        if !show_drops {
                            ui.menu_button("Color", |ui| crate::models::color_menu(ui, s, out));
                            ui.menu_button("Display", |ui| crate::models::display_menu(ui, s, out));
                        }
                    });
                })
                .response
                .on_hover_text("Toolbar buttons that do not fit the window");
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(2.0);
                if tool_toggle(ui, self.show_inspector, "Inspector")
                    .on_hover_text("Display, look, arrange and analysis controls (Ctrl+I)")
                    .clicked()
                {
                    self.show_inspector = !self.show_inspector;
                }
                if tool_toggle(ui, self.show_sequence, "Sequence")
                    .on_hover_text("Sequence viewer")
                    .clicked()
                {
                    self.show_sequence = !self.show_sequence;
                }
                vrule(ui);
                if tool_button(ui, "Export")
                    .on_hover_text("Export a PNG or SVG image (Ctrl+Shift+S)")
                    .clicked()
                {
                    self.export.open = true;
                }
            });
        });
    }

    // --------------------------------------------------------- Status bar

    fn status_bar(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        let scene = &self.session.scene;
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            let small = |t: String, c: Color32| RichText::new(t).size(11.5).color(c);
            let total = scene.models().len();
            if total == 0 {
                ui.label(small("Ready".into(), TEXT_FAINT));
            } else {
                let shown = scene.models().iter().filter(|m| m.shown).count();
                let models = if shown == total {
                    format!("{} model{}", total, if total == 1 { "" } else { "s" })
                } else {
                    format!("{shown} of {total} models shown")
                };
                let st = &self.viewport.stats;
                ui.label(small(models, TEXT_WEAK)).on_hover_text(format!(
                    "Drawn: {} atoms, {} bonds, {} triangles",
                    widgets::thousands(st.atoms),
                    widgets::thousands(st.bonds),
                    widgets::thousands(st.triangles)
                ));
                ui.label(small(
                    format!(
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
                ));
                let selected = scene.selection.atom_count();
                if selected > 0 {
                    let r = ui
                        .add(
                            egui::Label::new(small(
                                format!("{} selected", widgets::thousands(selected)),
                                theme::SELECTED,
                            ))
                            .sense(Sense::click()),
                        )
                        .on_hover_text("Click to clear the selection");
                    if r.clicked() {
                        out.push("select clear".into());
                    }
                }
                if scene.independent_rotation {
                    ui.label(small(
                        "Tiled: models rotate individually".into(),
                        TEXT_FAINT,
                    ));
                }
                if !scene.motions.is_empty() {
                    let r = ui.add(
                        egui::Label::new(small("In motion (click to stop)".into(), ACCENT))
                            .sense(Sense::click()),
                    );
                    if r.clicked() {
                        out.push("stop".into());
                    }
                }
            }
            if self.viewport.busy {
                ui.label(small("Computing surfaces…".into(), theme::WARN));
            }
            if !self.session.watches.is_empty() {
                let n = self.session.watches.len();
                let r = ui
                    .add(
                        egui::Label::new(small(
                            format!("Watching {n} folder{}", if n == 1 { "" } else { "s" }),
                            ACCENT,
                        ))
                        .sense(Sense::click()),
                    )
                    .on_hover_text(
                        self.session
                            .watches
                            .iter()
                            .map(|w| w.dir.display().to_string())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    );
                if r.clicked() {
                    self.watch.open = true;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(r) = self.viewport.renderer() {
                    ui.label(small(r.borrow().adapter_info().to_string(), TEXT_FAINT));
                }
                let cwd = self.session.cwd.display().to_string();
                let r = ui
                    .add(
                        egui::Label::new(small(cwd, TEXT_WEAK))
                            .truncate()
                            .sense(Sense::click()),
                    )
                    .on_hover_text("Working folder (cd). Click to change.");
                if r.clicked() {
                    if let Some(dir) = rfd::FileDialog::new()
                        .set_directory(&self.session.cwd)
                        .pick_folder()
                    {
                        out.push(format!("cd {}", widgets::quoted(&dir)));
                    }
                }
            });
        });
    }

    // ------------------------------------------------------- Log + command

    fn log_panel(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("command_line")
            .frame(egui::Frame::new().fill(PANEL).inner_margin(Margin {
                left: 8,
                right: 8,
                top: 4,
                bottom: 6,
            }))
            .show_separator_line(false)
            .show(ui, |ui| self.command_line(ui));

        ui.horizontal(|ui| {
            ui.label(theme::strong("Log"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::small_button(ui, "Clear")
                    .on_hover_text("log clear")
                    .clicked()
                {
                    self.session.log.clear();
                }
                if widgets::small_button(ui, "Commands…")
                    .on_hover_text("Command reference (Help ▸ Command reference)")
                    .clicked()
                {
                    self.reference.open = true;
                }
            });
        });
        egui::Frame::new()
            .fill(theme::BG)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(CornerRadius::same(3))
            .inner_margin(Margin::symmetric(8, 4))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        let mut rerun = None;
                        for (level, text) in self.session.log.entries() {
                            let mono = |t: &str| RichText::new(t).monospace();
                            match level {
                                Level::Command => {
                                    ui.add_space(3.0);
                                    let resp = ui
                                        .horizontal(|ui| {
                                            ui.label(mono("›").color(ACCENT));
                                            ui.add(
                                                egui::Label::new(mono(text).color(TEXT))
                                                    .sense(Sense::click()),
                                            )
                                        })
                                        .inner;
                                    if resp
                                        .on_hover_text("Click to copy to the command line")
                                        .clicked()
                                    {
                                        rerun = Some(text.to_string());
                                    }
                                }
                                Level::Info => {
                                    ui.label(mono(text).color(TEXT_WEAK));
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
        let frame = egui::Frame::new()
            .fill(theme::BG)
            .corner_radius(CornerRadius::same(3))
            .stroke(Stroke::new(1.0, if focused { ACCENT } else { BORDER }))
            .inner_margin(Margin::symmetric(8, 4));
        frame.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("›").monospace().color(ACCENT));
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
        });
        // Usage of the command being typed.
        let current = self.input.rsplit(';').next().unwrap_or("").trim_start();
        let word = current.split_whitespace().next().unwrap_or("");
        let hint = if word.is_empty() {
            "Tab completes command names · ↑/↓ history · Help ▸ Command reference".to_string()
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

    /// Copy the panel flags and table state into the layout.
    fn sync_layout(&mut self) {
        let l = &mut self.layout;
        l.show_models = self.show_models;
        l.show_log = self.show_log;
        l.show_sequence = self.show_sequence;
        l.show_inspector = self.show_inspector;
        l.inspector_tab = self.inspector.tab.label().to_string();
        l.table_view = self.models.table_view;
        l.score_columns = self.models.score_columns.clone().unwrap_or_default();
    }

    /// Write ui.json when the layout changed (checked once a second, and
    /// not while a mouse button is down, so a panel drag writes once).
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
        let rect = self.viewport.rect;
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
            .pivot(egui::Align2::CENTER_TOP)
            .fixed_pos(rect.center_top() + egui::vec2(0.0, 10.0))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(37, 38, 41, 235))
                    .stroke(Stroke::new(1.0, BORDER))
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
                                    .fill(theme::ACCENT_DIM)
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
        let view_px = self.viewport.view_size.get();
        let actions = [
            self.fetch.show(ctx),
            self.export.show(ctx, &self.session, view_px),
            self.watch.show(ctx, &self.session),
            self.reference.show(ctx, &self.session),
        ];
        for a in actions.into_iter().flatten() {
            match a {
                DialogAction::Run(c) => out.push(c),
                DialogAction::Insert(text) => {
                    self.input = text;
                    self.focus_command_line = true;
                    self.cursor_to_end = true;
                }
            }
        }
    }
}

impl eframe::App for FlexviewApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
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
            out.push(Self::quoted_open(&dropped));
        }
        if ctx.input_mut(|i| i.consume_shortcut(&EXPORT_SHORTCUT)) {
            self.export.open = true;
        }
        if ctx.input_mut(|i| i.consume_shortcut(&OPEN_SHORTCUT)) {
            self.open_dialog(&mut out);
        }
        if ctx.input_mut(|i| i.consume_shortcut(&SAVE_SHORTCUT)) {
            self.save_session_dialog(&mut out);
        }
        if ctx.input_mut(|i| i.consume_shortcut(&FETCH_SHORTCUT)) {
            self.fetch.show_dialog();
        }
        if ctx.input_mut(|i| i.consume_shortcut(&INSPECTOR_SHORTCUT)) {
            self.show_inspector = !self.show_inspector;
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

        egui::Panel::top("top")
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(Margin::symmetric(6, 3))
                    .stroke(Stroke::new(1.0, BORDER)),
            )
            .exact_size(34.0)
            .show(ui, |ui| self.top_bar(ui, &mut out));
        egui::Panel::bottom("status")
            .frame(
                egui::Frame::new()
                    .fill(theme::BG)
                    .inner_margin(Margin::symmetric(10, 2))
                    .stroke(Stroke::new(1.0, BORDER)),
            )
            .exact_size(22.0)
            .show(ui, |ui| self.status_bar(ui, &mut out));
        if self.show_models {
            let shown = egui::Panel::left("models")
                .frame(
                    egui::Frame::new()
                        .fill(PANEL)
                        .inner_margin(Margin::symmetric(8, 6)),
                )
                .resizable(true)
                .default_size(self.layout.models_width)
                .size_range(180.0..=520.0)
                .show(ui, |ui| {
                    out.extend(self.models.show(ui, &self.session.scene));
                });
            self.layout.models_width = shown.response.rect.width();
        }
        if self.show_inspector {
            let shown = egui::Panel::right("inspector")
                .frame(
                    egui::Frame::new()
                        .fill(PANEL)
                        .inner_margin(Margin::symmetric(8, 4)),
                )
                .resizable(true)
                .default_size(self.layout.inspector_width)
                .size_range(240.0..=480.0)
                .show(ui, |ui| {
                    out.extend(self.inspector.show(ui, &mut self.session));
                });
            self.layout.inspector_width = shown.response.rect.width();
        }
        let mut log_rect = None;
        if self.show_log {
            let shown = egui::Panel::bottom("log")
                .frame(
                    egui::Frame::new()
                        .fill(PANEL)
                        .inner_margin(Margin::symmetric(8, 4)),
                )
                .resizable(true)
                .default_size(self.layout.log_height)
                .size_range(100.0..=700.0)
                .show(ui, |ui| self.log_panel(ui));
            log_rect = Some(shown.response.rect);
            self.layout.log_height = shown.response.rect.height();
        } else {
            egui::Panel::bottom("command_line_only")
                .frame(
                    egui::Frame::new()
                        .fill(PANEL)
                        .inner_margin(Margin::symmetric(8, 6)),
                )
                .show(ui, |ui| self.command_line(ui));
        }
        if self.show_sequence {
            let hovered_3d = self.viewport.hovered_residue(&self.session.scene);
            let mut commands = Vec::new();
            let mut copy = None;
            let shown = egui::Panel::top("sequence")
                .frame(
                    egui::Frame::new()
                        .fill(PANEL)
                        .inner_margin(Margin::symmetric(8, 4))
                        .stroke(Stroke::new(1.0, BORDER)),
                )
                .resizable(true)
                .default_size(self.layout.sequence_height)
                .size_range(70.0..=520.0)
                .show(ui, |ui| {
                    (commands, copy) = self.sequence.show(ui, &self.session.scene, hovered_3d);
                });
            self.layout.sequence_height = shown.response.rect.height();
            if let Some(text) = copy {
                self.copy_text(&ctx, text);
            }
            out.extend(commands);
        } else {
            self.sequence.hovered = None;
            self.sequence.preview = None;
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
        if self.show_plot {
            let mut open = true;
            let mut commands = Vec::new();
            egui::Window::new("Score plot")
                .open(&mut open)
                .default_size([460.0, 400.0])
                .resizable(true)
                .show(&ctx, |ui| {
                    commands = self.score_plot.show(ui, &self.session.scene);
                });
            self.show_plot = open;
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
        let preview = self
            .sequence
            .preview
            .clone()
            .or(self.pae_plot.preview.clone());
        self.apply_drag_preview(preview);
        // Ctrl+C with residues selected copies their sequence, unless a
        // text field has focus or the pointer is over the log (text copy).
        let copy_pressed = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)));
        let over_log = log_rect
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
            let marked = self
                .pae_plot
                .hovered
                .or(self.sequence.hovered)
                .or(self.score_plot.hovered.filter(|_| self.show_plot));
            out.extend(
                self.viewport
                    .show(ui, frame, &mut self.session.scene, marked),
            );
        });
        self.series_bar(&ctx, &mut out);
        for c in out {
            self.execute(&c);
        }

        if !self.startup.is_empty() {
            // The viewport has its real size now; `view` fits it.
            for c in std::mem::take(&mut self.startup) {
                self.execute(&c);
            }
            ctx.request_repaint();
        }
        self.handle_effects(&ctx);
        self.keep_layout();
    }

    fn on_exit(&mut self) {
        self.sync_layout();
        self.layout.save(&self.session.config_dir);
    }
}
