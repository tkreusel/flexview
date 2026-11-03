//! Window layout: top bar (menus + quick actions), model panel (left),
//! log + command line (bottom), 3D viewport (center).
//!
//! The GUI never mutates the scene directly for user-visible actions; it
//! issues commands (`show #2 models`, `view #3`, `open "..."`) so that the
//! log records everything and scripts can reproduce it. Camera dragging is
//! the exception, as in ChimeraX.

use std::cell::RefCell;
use std::rc::Rc;

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Key, KeyboardShortcut, Layout, Margin, Modifiers,
    RichText, Sense, Stroke, Vec2,
};
use flexview_cmd::{COMMANDS, Effect, Level, Session, run_logged};
use flexview_core::{Lighting, LightingPreset, Material, MaterialPreset, ModelId};
use flexview_gfx::Renderer;

use crate::saver::WindowSaver;
use crate::theme::{self, ACCENT, BORDER, HOVER, PANEL, RAISED, TEXT, TEXT_FAINT, TEXT_WEAK};
use crate::viewport::Viewport;

const OPEN_SHORTCUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const SAVE_SHORTCUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const CMD_ID: &str = "command_line";

pub struct FlexviewApp {
    session: Session,
    viewport: Viewport,
    input: String,
    history: Vec<String>,
    /// Position while browsing history with Up/Down; `None` = editing new input.
    history_pos: Option<usize>,
    focus_command_line: bool,
    /// Put the text cursor at the end after the input was replaced.
    cursor_to_end: bool,
    /// Command-line arguments, run after the first frame so `view` fits the
    /// real window size.
    startup: Vec<String>,
    show_models: bool,
    show_log: bool,
    /// Top-level numbers of submodel groups the user expanded.
    expanded: std::collections::HashSet<u32>,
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
        FlexviewApp {
            session,
            viewport,
            input: String::new(),
            history: Vec::new(),
            history_pos: None,
            focus_command_line: true,
            cursor_to_end: false,
            startup,
            show_models: true,
            show_log: true,
            expanded: Default::default(),
        }
    }

    fn execute(&mut self, text: &str) {
        run_logged(&mut self.session, text);
    }

    fn handle_effects(&mut self, ctx: &egui::Context) {
        for e in std::mem::take(&mut self.session.effects) {
            match e {
                Effect::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            }
        }
    }

    fn quoted_open(paths: &[std::path::PathBuf]) -> String {
        let names: Vec<String> = paths
            .iter()
            .map(|p| format!("\"{}\"", p.display()))
            .collect();
        format!("open {}", names.join(" "))
    }

    fn open_dialog(&mut self) {
        if let Some(paths) = rfd::FileDialog::new()
            .add_filter("Structures", &["pdb", "ent", "cif", "mmcif", "gz", "cxc"])
            .pick_files()
        {
            self.execute(&Self::quoted_open(&paths));
        }
    }

    fn save_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("PNG image", &["png"])
            .set_file_name("image.png")
            .save_file()
        {
            self.execute(&format!("save \"{}\" supersample 3", path.display()));
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            // Brand.
            let (r, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
            let c = r.center();
            ui.painter()
                .circle_filled(c + Vec2::new(-4.0, 3.0), 4.0, ACCENT);
            ui.painter().circle_filled(
                c + Vec2::new(4.5, -3.5),
                3.2,
                Color32::from_rgb(240, 120, 110),
            );
            ui.label(RichText::new("flexview").strong().size(15.0).color(TEXT));
            ui.add_space(10.0);

            ui.scope(|ui| {
                ui.visuals_mut().button_frame = false;
                self.menus(ui);
            });
            ui.add_space(6.0);
            separator(ui);

            let empty = self.session.scene.is_empty();
            let mut cmd = None;
            ui.add_enabled_ui(!empty, |ui| {
                for (label, tip, c) in [
                    ("Fit", "Fit all shown models in view (view)", "view"),
                    (
                        "Superpose",
                        "Superpose every model on #1 (matchmaker all to #1)",
                        "matchmaker all to #1",
                    ),
                    ("Tile", "Arrange models in a grid (tile)", "tile"),
                ] {
                    if tool_button(ui, label).on_hover_text(tip).clicked() {
                        cmd = Some(c);
                    }
                }
                separator(ui);
                ui.label(RichText::new("Color").color(TEXT_FAINT).size(12.0));
                for (label, tip, c, swatch) in [
                    (
                        "pLDDT",
                        "Color by B-factor with the AlphaFold palette",
                        "color bfactor palette alphafold",
                        [
                            Color32::from_rgb(0, 83, 214),
                            Color32::from_rgb(255, 125, 69),
                        ],
                    ),
                    (
                        "Chain",
                        "Color by chain",
                        "color bychain",
                        [
                            Color32::from_rgb(110, 200, 140),
                            Color32::from_rgb(200, 150, 230),
                        ],
                    ),
                    (
                        "Rainbow",
                        "N- to C-terminus rainbow",
                        "rainbow",
                        [
                            Color32::from_rgb(70, 90, 255),
                            Color32::from_rgb(255, 70, 60),
                        ],
                    ),
                    (
                        "Hetero",
                        "Color N, O, S… by element, keep carbons",
                        "color byhetero",
                        [
                            Color32::from_rgb(60, 90, 255),
                            Color32::from_rgb(255, 40, 40),
                        ],
                    ),
                ] {
                    if swatch_button(ui, label, swatch)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        cmd = Some(c);
                    }
                }
            });
            if let Some(c) = cmd {
                self.execute(c);
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(4.0);
                let g = self.session.scene.graphics;
                for (name, color) in [
                    ("white", Color32::WHITE),
                    ("gray", Color32::from_gray(128)),
                    ("black", Color32::BLACK),
                ] {
                    let current = theme::color32(g.background) == color;
                    if bg_dot(ui, color, current)
                        .on_hover_text(format!("Background {name} (set bgColor {name})"))
                        .clicked()
                    {
                        self.execute(&format!("set bgColor {name}"));
                    }
                }
                ui.label(RichText::new("Background").color(TEXT_FAINT).size(12.0));
                separator(ui);
                ui.menu_button("Lighting ▾", |ui| self.lighting_menu(ui))
                    .response
                    .on_hover_text("Lighting presets, ambient occlusion and surface material");
                let mut sil = g.silhouettes;
                if ui
                    .toggle_value(&mut sil, "Silhouettes")
                    .on_hover_text("Outline edges (graphics silhouettes)")
                    .clicked()
                {
                    self.execute(&format!("graphics silhouettes {sil}"));
                }
            });
        });
    }

    /// Lighting presets, ambient occlusion, depth cue and material, as
    /// commands (shared by the toolbar and the View menu).
    fn lighting_menu(&mut self, ui: &mut egui::Ui) {
        let g = self.session.scene.graphics;
        ui.label(theme::section_label("Lighting"));
        for (label, preset, tip) in [
            (
                "Default",
                LightingPreset::Default,
                "Soft key light + ambient occlusion",
            ),
            ("Full", LightingPreset::Full, "Default plus cast shadows"),
            (
                "Soft",
                LightingPreset::Soft,
                "Ambient light with occlusion only",
            ),
            (
                "Simple",
                LightingPreset::Simple,
                "Classic ChimeraX lighting, no occlusion",
            ),
            ("Flat", LightingPreset::Flat, "No shading"),
        ] {
            let mut current = Lighting::preset(preset);
            current.depth_cue = g.lighting.depth_cue;
            if ui
                .selectable_label(g.lighting == current, label)
                .on_hover_text(tip)
                .clicked()
            {
                ui.close();
                self.execute(&format!("lighting {}", label.to_lowercase()));
            }
        }
        ui.separator();
        let mut ao = g.lighting.ambient_occlusion;
        if ui.checkbox(&mut ao, "Ambient occlusion").clicked() {
            self.execute(&format!("lighting multiShadow {}", if ao { 64 } else { 0 }));
        }
        let mut shadows = g.lighting.shadows;
        if ui.checkbox(&mut shadows, "Shadows").clicked() {
            self.execute(&format!("lighting shadows {shadows}"));
        }
        let mut cue = g.lighting.depth_cue;
        if ui.checkbox(&mut cue, "Depth cue").clicked() {
            self.execute(&format!("lighting depthCue {cue}"));
        }
        ui.separator();
        ui.label(theme::section_label("Material"));
        for (label, preset, cmd) in [
            ("Matte", MaterialPreset::Default, "material default"),
            ("Dull", MaterialPreset::Dull, "material dull"),
            ("Shiny", MaterialPreset::Shiny, "material shiny"),
        ] {
            if ui
                .selectable_label(g.material == Material::preset(preset), label)
                .clicked()
            {
                ui.close();
                self.execute(cmd);
            }
        }
    }

    fn menus(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("File", |ui| {
            if ui
                .add(
                    egui::Button::new("Open…")
                        .shortcut_text(ui.ctx().format_shortcut(&OPEN_SHORTCUT)),
                )
                .clicked()
            {
                ui.close();
                self.open_dialog();
            }
            if ui
                .add(
                    egui::Button::new("Save image…")
                        .shortcut_text(ui.ctx().format_shortcut(&SAVE_SHORTCUT)),
                )
                .clicked()
            {
                ui.close();
                self.save_dialog();
            }
            ui.separator();
            if ui.button("Close all models").clicked() {
                ui.close();
                self.execute("close");
            }
            ui.separator();
            if ui.button("Quit").clicked() {
                ui.close();
                self.execute("exit");
            }
        });
        ui.menu_button("Actions", |ui| {
            for (label, cmd) in [
                ("Superpose all on #1", "matchmaker all to #1"),
                ("Tile", "tile"),
                ("View all", "view"),
                (
                    "Color by B-factor (pLDDT)",
                    "color bfactor palette alphafold",
                ),
                ("Color by chain", "color bychain"),
                ("Rainbow", "rainbow"),
                ("Color heteroatoms", "color byhetero"),
                ("Show side chains", "show sidechain"),
                ("Hide atoms", "hide atoms"),
                ("Show cartoons", "cartoon"),
                ("Clear selection", "select clear"),
            ] {
                if ui.button(label).clicked() {
                    ui.close();
                    self.execute(cmd);
                }
            }
        });
        ui.menu_button("View", |ui| {
            ui.checkbox(&mut self.show_models, "Models panel");
            ui.checkbox(&mut self.show_log, "Log panel");
            ui.separator();
            let g = self.session.scene.graphics;
            let mut sil = g.silhouettes;
            if ui.checkbox(&mut sil, "Silhouettes").clicked() {
                self.execute(&format!("graphics silhouettes {sil}"));
            }
            ui.menu_button("Lighting", |ui| self.lighting_menu(ui));
            ui.separator();
            for name in ["black", "gray", "white"] {
                if ui.button(format!("Background {name}")).clicked() {
                    ui.close();
                    self.execute(&format!("set bgColor {name}"));
                }
            }
        });
        ui.menu_button("Help", |ui| {
            if ui.button("List commands").clicked() {
                ui.close();
                self.execute("help");
            }
            ui.separator();
            ui.label(RichText::new("Mouse").color(TEXT_FAINT).size(11.0));
            for line in [
                "Left-drag: rotate",
                "Right/middle-drag: move",
                "Scroll: zoom",
                "Ctrl-click: select atom / residue",
                "Ctrl-Shift-click: add to selection",
            ] {
                ui.label(RichText::new(line).color(TEXT_WEAK));
            }
            if let Some(r) = self.viewport.renderer() {
                ui.separator();
                ui.label(
                    RichText::new(format!("GPU: {}", r.borrow().adapter_info()))
                        .color(TEXT_FAINT)
                        .size(11.0),
                );
            }
        });
    }

    fn model_panel(&mut self, ui: &mut egui::Ui) {
        let scene = &self.session.scene;
        let n = scene.models().len();
        let mut commands = Vec::new();
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(theme::section_label("Models"));
            if n > 0 {
                count_badge(ui, n);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small_button(ui, "None")
                        .on_hover_text("Hide all models")
                        .clicked()
                    {
                        commands.push("hide models".to_string());
                    }
                    if small_button(ui, "All")
                        .on_hover_text("Show all models")
                        .clicked()
                    {
                        commands.push("show models".to_string());
                    }
                });
            }
        });
        ui.add_space(4.0);
        if n == 0 {
            ui.add_space(12.0);
            ui.label(RichText::new("No models open").color(TEXT_WEAK));
            ui.label(
                RichText::new("Drop files on the window or use File ▸ Open.")
                    .color(TEXT_FAINT)
                    .size(12.0),
            );
        }
        let mut toggle_group = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let models = scene.models();
                let mut i = 0;
                while i < models.len() {
                    let m = &models[i];
                    if m.id.sub == 0 {
                        let selected = scene.selection.mask(m.id).is_some();
                        model_row(ui, m, selected, &mut commands);
                        i += 1;
                        continue;
                    }
                    // Submodels of one number (an ensemble) as a group card.
                    let top = m.id.top;
                    let end = models[i..]
                        .iter()
                        .position(|x| x.id.top != top)
                        .map_or(models.len(), |k| i + k);
                    let members = &models[i..end];
                    let open = self.expanded.contains(&top);
                    if group_row(ui, members, open, &mut commands) {
                        toggle_group = Some(top);
                    }
                    if open {
                        ui.indent(("group", top), |ui| {
                            for m in members {
                                let selected = scene.selection.mask(m.id).is_some();
                                model_row(ui, m, selected, &mut commands);
                            }
                        });
                    }
                    i = end;
                }
            });
        if let Some(top) = toggle_group {
            if !self.expanded.remove(&top) {
                self.expanded.insert(top);
            }
        }
        for c in commands {
            self.execute(&c);
        }
    }

    fn log_panel(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("command_line")
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(Margin::symmetric(10, 8)),
            )
            .show_separator_line(false)
            .show(ui, |ui| self.command_line(ui));

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(theme::section_label("Log"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if small_button(ui, "Clear").clicked() {
                    self.session.log.clear();
                }
            });
        });
        egui::Frame::new()
            .fill(theme::BG)
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let mut rerun = None;
                        for (level, text) in self.session.log.entries() {
                            let mono = |t: &str| RichText::new(t).monospace();
                            match level {
                                Level::Command => {
                                    ui.add_space(4.0);
                                    let resp = ui
                                        .horizontal(|ui| {
                                            ui.label(mono("›").color(ACCENT).strong());
                                            ui.add(
                                                egui::Label::new(mono(text).color(TEXT).strong())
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
            .corner_radius(CornerRadius::same(8))
            .stroke(Stroke::new(1.0, if focused { ACCENT } else { BORDER }))
            .inner_margin(Margin::symmetric(10, 6));
        frame.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("›").monospace().size(15.0).color(ACCENT).strong());
                let edit = egui::TextEdit::singleline(&mut self.input)
                    .id(id)
                    .font(egui::TextStyle::Monospace)
                    .frame(egui::Frame::NONE)
                    .desired_width(f32::INFINITY)
                    .hint_text(
                        "open designs/*.pdb; matchmaker all to #1; tile; color bfactor palette alphafold",
                    );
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
            "Tab completes command names · ↑/↓ history · help lists commands".to_string()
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
                    if matches.is_empty() {
                        format!("unknown command \"{word}\"")
                    } else {
                        matches.join("  ")
                    }
                }
            }
        };
        ui.add_space(2.0);
        ui.label(RichText::new(hint).monospace().size(11.0).color(TEXT_FAINT));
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
}

impl eframe::App for FlexviewApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let dropped: Vec<_> = ui.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if !dropped.is_empty() {
            self.execute(&Self::quoted_open(&dropped));
        }
        if ctx.input_mut(|i| i.consume_shortcut(&OPEN_SHORTCUT)) {
            self.open_dialog();
        }
        if ctx.input_mut(|i| i.consume_shortcut(&SAVE_SHORTCUT)) {
            self.save_dialog();
        }

        egui::Panel::top("top")
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(Margin::symmetric(10, 6))
                    .stroke(Stroke::new(1.0, BORDER)),
            )
            .exact_size(40.0)
            .show(ui, |ui| self.top_bar(ui));
        if self.show_models {
            egui::Panel::left("models")
                .frame(
                    egui::Frame::new()
                        .fill(PANEL)
                        .inner_margin(Margin::symmetric(10, 8)),
                )
                .resizable(true)
                .default_size(250.0)
                .size_range(180.0..=520.0)
                .show(ui, |ui| self.model_panel(ui));
        }
        if self.show_log {
            egui::Panel::bottom("log")
                .frame(
                    egui::Frame::new()
                        .fill(PANEL)
                        .inner_margin(Margin::symmetric(10, 6)),
                )
                .resizable(true)
                .default_size(210.0)
                .size_range(110.0..=700.0)
                .show(ui, |ui| self.log_panel(ui));
        } else {
            egui::Panel::bottom("command_line_only")
                .frame(
                    egui::Frame::new()
                        .fill(PANEL)
                        .inner_margin(Margin::symmetric(10, 8)),
                )
                .show(ui, |ui| self.command_line(ui));
        }
        // turn/move/roll over frames: one step per drawn frame.
        if !self.session.scene.motions.is_empty() {
            self.session.scene.step_motions();
            ctx.request_repaint();
        }
        let mut commands = Vec::new();
        egui::CentralPanel::no_frame().show(ui, |ui| {
            commands = self.viewport.show(ui, frame, &mut self.session.scene);
        });
        for c in commands {
            self.execute(&c);
        }

        if !self.startup.is_empty() {
            // The viewport has its real size now; `view` will fit it.
            for c in std::mem::take(&mut self.startup) {
                self.execute(&c);
            }
            ctx.request_repaint();
        }
        self.handle_effects(&ctx);
    }
}

fn separator(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(9.0, 20.0), Sense::hover());
    ui.painter()
        .vline(r.center().x, r.y_range(), Stroke::new(1.0, BORDER));
}

fn tool_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(label).size(13.0)).corner_radius(CornerRadius::same(6)))
}

fn small_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(11.5).color(TEXT_WEAK))
            .fill(RAISED)
            .corner_radius(CornerRadius::same(5))
            .min_size(Vec2::new(0.0, 20.0)),
    )
}

/// A button with a two-color gradient chip before its label.
fn swatch_button(ui: &mut egui::Ui, label: &str, colors: [Color32; 2]) -> egui::Response {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), FontId::proportional(13.0), TEXT);
    let size = Vec2::new(galley.size().x + 34.0, 26.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let fill = if resp.is_pointer_button_down_on() {
        theme::ACCENT_DIM
    } else if resp.hovered() {
        HOVER
    } else {
        RAISED
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(6), fill);
    let chip = egui::Rect::from_min_size(rect.min + Vec2::new(8.0, 8.0), Vec2::new(14.0, 10.0));
    let half = chip.width() / 2.0;
    p.rect_filled(
        egui::Rect::from_min_size(chip.min, Vec2::new(half, chip.height())),
        CornerRadius {
            nw: 3,
            sw: 3,
            ne: 0,
            se: 0,
        },
        colors[0],
    );
    p.rect_filled(
        egui::Rect::from_min_size(
            chip.min + Vec2::new(half, 0.0),
            Vec2::new(half, chip.height()),
        ),
        CornerRadius {
            nw: 0,
            sw: 0,
            ne: 3,
            se: 3,
        },
        colors[1],
    );
    p.galley(
        egui::pos2(chip.max.x + 6.0, rect.center().y - galley.size().y / 2.0),
        galley,
        TEXT,
    );
    resp
}

fn bg_dot(ui: &mut egui::Ui, color: Color32, current: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
    let p = ui.painter();
    let ring = if current {
        Stroke::new(2.0, ACCENT)
    } else if resp.hovered() {
        Stroke::new(1.5, TEXT_WEAK)
    } else {
        Stroke::new(1.0, BORDER)
    };
    p.circle(rect.center(), 7.0, color, ring);
    resp
}

fn count_badge(ui: &mut egui::Ui, n: usize) {
    let text = n.to_string();
    let galley = ui
        .painter()
        .layout_no_wrap(text, FontId::proportional(10.5), TEXT_WEAK);
    let size = Vec2::new(galley.size().x + 12.0, 16.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(8), RAISED);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, TEXT_WEAK);
}

/// One model as a card: color strip, visibility toggle, id + name, size.
fn model_row(
    ui: &mut egui::Ui,
    m: &flexview_core::Model,
    selected: bool,
    commands: &mut Vec<String>,
) {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 44.0), Sense::click());
    let id = m.id;
    let p = ui.painter();
    let fill = if resp.hovered() { HOVER } else { RAISED };
    p.rect_filled(rect, CornerRadius::same(7), fill);
    if selected {
        p.rect_stroke(
            rect,
            CornerRadius::same(7),
            Stroke::new(1.0, Color32::from_rgb(70, 190, 90)),
            egui::StrokeKind::Inside,
        );
    }
    // Model color strip.
    let strip = egui::Rect::from_min_size(rect.min + Vec2::new(6.0, 8.0), Vec2::new(4.0, 28.0));
    p.rect_filled(strip, CornerRadius::same(2), theme::color32(m.color));

    // Visibility toggle.
    let eye = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 20.0, rect.center().y),
        Vec2::splat(22.0),
    );
    let eye_resp = ui.interact(eye, ui.scope_id().with(("eye", id)), Sense::click());
    let eye_color = if eye_resp.hovered() { TEXT } else { TEXT_WEAK };
    if m.shown {
        p.circle(eye.center(), 6.0, ACCENT, Stroke::new(1.5, ACCENT));
        p.circle_filled(eye.center(), 2.5, theme::BG);
    } else {
        p.circle_stroke(eye.center(), 6.0, Stroke::new(1.5, eye_color));
    }
    let eye_resp = eye_resp.on_hover_text(if m.shown { "Hide model" } else { "Show model" });
    if eye_resp.clicked() {
        let verb = if m.shown { "hide" } else { "show" };
        commands.push(format!("{verb} {id} models"));
    }

    let text_x = strip.right() + 9.0;
    let max_w = eye.left() - text_x - 6.0;
    let dim = |c: Color32| if m.shown { c } else { c.gamma_multiply(0.55) };
    let id_text = p.layout_no_wrap(format!("{id}"), FontId::monospace(12.0), dim(TEXT_FAINT));
    let id_w = id_text.size().x;
    p.galley(egui::pos2(text_x, rect.top() + 7.0), id_text, TEXT_FAINT);
    let name_job = egui::text::LayoutJob {
        wrap: egui::text::TextWrapping::truncate_at_width(max_w - id_w - 6.0),
        ..egui::text::LayoutJob::single_section(
            m.structure.name.clone(),
            egui::TextFormat::simple(FontId::proportional(13.5), dim(TEXT)),
        )
    };
    let name = ui.fonts_mut(|f| f.layout_job(name_job));
    p.galley(
        egui::pos2(text_x + id_w + 6.0, rect.top() + 6.0),
        name,
        TEXT,
    );
    let st = &m.structure;
    let chains = {
        let mut ids: Vec<_> = st.chains.id.iter().collect();
        ids.sort();
        ids.dedup();
        ids.len()
    };
    let info = format!(
        "{} chain{} · {} res · {} atoms",
        chains,
        if chains == 1 { "" } else { "s" },
        st.residues.len(),
        st.atoms.len()
    );
    p.text(
        egui::pos2(text_x, rect.bottom() - 8.0),
        egui::Align2::LEFT_BOTTOM,
        info,
        FontId::proportional(11.0),
        dim(TEXT_FAINT),
    );

    let resp =
        resp.on_hover_text("Click: view · Double-click: show only this model · Right-click: more");
    if resp.double_clicked() {
        commands.push(format!("hide models; show {id} models; view {id}"));
    } else if resp.clicked() && !eye_resp.hovered() {
        commands.push(format!("view {id}"));
    }
    resp.context_menu(|ui| model_menu(ui, id, m.shown, commands));
    ui.add_space(4.0);
}

/// Card for a group of submodels (`#2.1-38`): expand arrow, visibility of
/// the whole group, name and count. Returns true when the arrow was clicked.
fn group_row(
    ui: &mut egui::Ui,
    members: &[flexview_core::Model],
    open: bool,
    commands: &mut Vec<String>,
) -> bool {
    let first = &members[0];
    let top = first.id.top;
    let shown = members.iter().filter(|m| m.shown).count();
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 44.0), Sense::click());
    let p = ui.painter();
    p.rect_filled(
        rect,
        CornerRadius::same(7),
        if resp.hovered() { HOVER } else { RAISED },
    );
    let strip = egui::Rect::from_min_size(rect.min + Vec2::new(6.0, 8.0), Vec2::new(4.0, 28.0));
    p.rect_filled(strip, CornerRadius::same(2), theme::color32(first.color));
    // Expand arrow.
    let arrow_c = egui::pos2(strip.right() + 12.0, rect.center().y);
    let s = 4.5;
    let pts = if open {
        vec![
            arrow_c + Vec2::new(-s, -s * 0.5),
            arrow_c + Vec2::new(s, -s * 0.5),
            arrow_c + Vec2::new(0.0, s * 0.7),
        ]
    } else {
        vec![
            arrow_c + Vec2::new(-s * 0.5, -s),
            arrow_c + Vec2::new(-s * 0.5, s),
            arrow_c + Vec2::new(s * 0.7, 0.0),
        ]
    };
    p.add(egui::Shape::convex_polygon(pts, TEXT_WEAK, Stroke::NONE));

    let eye = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 20.0, rect.center().y),
        Vec2::splat(22.0),
    );
    let eye_resp = ui.interact(eye, ui.scope_id().with(("group eye", top)), Sense::click());
    if shown == members.len() {
        p.circle(eye.center(), 6.0, ACCENT, Stroke::new(1.5, ACCENT));
        p.circle_filled(eye.center(), 2.5, theme::BG);
    } else if shown > 0 {
        p.circle_stroke(eye.center(), 6.0, Stroke::new(1.5, ACCENT));
        p.circle_filled(eye.center(), 2.5, ACCENT);
    } else {
        p.circle_stroke(eye.center(), 6.0, Stroke::new(1.5, TEXT_WEAK));
    }
    let eye_resp = eye_resp.on_hover_text(if shown > 0 {
        "Hide all models of the group"
    } else {
        "Show all models of the group"
    });
    if eye_resp.clicked() {
        let verb = if shown > 0 { "hide" } else { "show" };
        commands.push(format!("{verb} #{top} models"));
    }

    let text_x = arrow_c.x + 12.0;
    let id_text = p.layout_no_wrap(format!("#{top}"), FontId::monospace(12.0), TEXT_FAINT);
    let id_w = id_text.size().x;
    p.galley(egui::pos2(text_x, rect.top() + 7.0), id_text, TEXT_FAINT);
    let max_w = eye.left() - text_x - id_w - 12.0;
    let name_job = egui::text::LayoutJob {
        wrap: egui::text::TextWrapping::truncate_at_width(max_w),
        ..egui::text::LayoutJob::single_section(
            first.structure.name.clone(),
            egui::TextFormat::simple(FontId::proportional(13.5), TEXT),
        )
    };
    let name = ui.fonts_mut(|f| f.layout_job(name_job));
    p.galley(
        egui::pos2(text_x + id_w + 6.0, rect.top() + 6.0),
        name,
        TEXT,
    );
    p.text(
        egui::pos2(text_x, rect.bottom() - 8.0),
        egui::Align2::LEFT_BOTTOM,
        format!(
            "{} models · {} shown · {} res each",
            members.len(),
            shown,
            first.structure.residues.len()
        ),
        FontId::proportional(11.0),
        TEXT_FAINT,
    );
    let resp = resp.on_hover_text("Click: expand · Double-click: view all · Right-click: more");
    let mut toggle = false;
    if resp.double_clicked() {
        commands.push(format!("view #{top}"));
    } else if resp.clicked() && !eye_resp.hovered() {
        toggle = true;
    }
    resp.context_menu(|ui| {
        for (label, cmd) in [
            ("View all", format!("view #{top}")),
            (
                "Superpose on first",
                format!("matchmaker #{top} to {}", first.id),
            ),
            ("Show all", format!("show #{top} models")),
            (
                "Show first only",
                format!("hide #{top} models; show {} models", first.id),
            ),
            (
                "Color by pLDDT",
                format!("color bfactor #{top} palette alphafold"),
            ),
            ("Close", format!("close #{top}")),
        ] {
            if ui.button(label).clicked() {
                ui.close();
                commands.push(cmd);
            }
        }
    });
    ui.add_space(4.0);
    toggle
}

fn model_menu(ui: &mut egui::Ui, id: ModelId, shown: bool, commands: &mut Vec<String>) {
    let items: [(&str, String); 7] = [
        ("View", format!("view {id}")),
        (
            "Show only this",
            format!("hide models; show {id} models; view {id}"),
        ),
        (
            if shown { "Hide" } else { "Show" },
            format!("{} {id} models", if shown { "hide" } else { "show" }),
        ),
        (
            "Color by pLDDT",
            format!("color bfactor {id} palette alphafold"),
        ),
        ("Rainbow", format!("rainbow {id}")),
        ("Select", format!("select {id}")),
        ("Close", format!("close {id}")),
    ];
    for (label, cmd) in items {
        if ui.button(label).clicked() {
            ui.close();
            commands.push(cmd);
        }
    }
}
