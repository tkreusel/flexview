//! The menubar: every command family has an entry here, so nothing needs
//! the command line. Entries show their command as a tooltip. Actions on
//! atoms apply to the selection, or to everything when nothing is selected.

use eframe::egui::{self, RichText};
use flexview_core::{Lighting, LightingPreset, Material, MaterialPreset};

use crate::app::{
    CLOSE_VIEWER_SHORTCUT, EXPLORER_SHORTCUT, EXPORT_SHORTCUT, FETCH_SHORTCUT, FlexviewApp,
    INSPECTOR_SHORTCUT, MODELS_SHORTCUT, NEW_VIEWER_SHORTCUT, OPEN_FOLDER_SHORTCUT, OPEN_SHORTCUT,
    PALETTE_SHORTCUT, PANEL_SHORTCUT, PanelTab, QUICK_OPEN_SHORTCUT, REOPEN_VIEWER_SHORTCUT,
    SAVE_SHORTCUT, SIDEBAR_SHORTCUT, SPLIT_VIEWER_SHORTCUT, SidebarView, TERMINAL_SHORTCUT,
};
use crate::inspector::{PRESETS, Tab};
use crate::models::{color_menu, display_menu};
use crate::theme::{self, TEXT_FAINT, TEXT_WEAK};
use crate::widgets::{Target, cmd, menu_cmd, quoted};

fn shortcut_button(ui: &mut egui::Ui, label: &str, shortcut: &egui::KeyboardShortcut) -> bool {
    let text = ui.ctx().format_shortcut(shortcut);
    ui.add(egui::Button::new(label).shortcut_text(text))
        .clicked()
}

impl FlexviewApp {
    fn open_inspector(&mut self, tab: Tab) {
        self.inspector.tab = tab;
        self.show_inspector = true;
    }

    pub(crate) fn menus(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        ui.menu_button("File", |ui| self.file_menu(ui, out));
        ui.menu_button("Edit", |ui| self.edit_menu(ui, out));
        ui.menu_button("Select", |ui| self.select_menu(ui, out));
        ui.menu_button("Actions", |ui| self.actions_menu(ui, out));
        ui.menu_button("Structure", |ui| self.structure_menu(ui, out));
        ui.menu_button("Analysis", |ui| self.analysis_menu(ui, out));
        ui.menu_button("View", |ui| self.view_menu(ui, out));
        ui.menu_button("Tools", |ui| self.tools_menu(ui, out));
        ui.menu_button("Help", |ui| self.help_menu(ui, out));
    }

    fn file_menu(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        if shortcut_button(ui, "Open…", &OPEN_SHORTCUT) {
            ui.close();
            self.open_dialog(out);
        }
        if shortcut_button(ui, "New Viewer", &NEW_VIEWER_SHORTCUT) {
            ui.close();
            self.new_viewer();
        }
        ui.add_enabled_ui(self.tabs.total() > 1, |ui| {
            if shortcut_button(ui, "Close Viewer", &CLOSE_VIEWER_SHORTCUT) {
                ui.close();
                self.close_active_viewer();
            }
        });
        ui.add_enabled_ui(self.tabs.can_reopen(), |ui| {
            if shortcut_button(ui, "Reopen Closed Viewer", &REOPEN_VIEWER_SHORTCUT) {
                ui.close();
                self.reopen_viewer();
            }
        });
        ui.separator();
        if shortcut_button(ui, "Open Folder…", &OPEN_FOLDER_SHORTCUT) {
            ui.close();
            self.open_folder_dialog(out);
        }
        if shortcut_button(ui, "Go to File…", &QUICK_OPEN_SHORTCUT) {
            ui.close();
            self.palette.show_mode(false, self.explorer.root());
        }
        if shortcut_button(ui, "Fetch by ID…", &FETCH_SHORTCUT) {
            ui.close();
            self.fetch.show_dialog();
        }
        ui.separator();
        if shortcut_button(ui, "Save session…", &SAVE_SHORTCUT) {
            ui.close();
            self.save_session_dialog(out);
        }
        if shortcut_button(ui, "Export image…", &EXPORT_SHORTCUT) {
            ui.close();
            self.export.open = true;
        }
        let maps: Vec<(flexview_core::ModelId, String)> = self
            .session
            .scene
            .models()
            .iter()
            .filter(|m| m.volume.is_some())
            .map(|m| (m.id, m.structure.name.clone()))
            .collect();
        ui.add_enabled_ui(!maps.is_empty(), |ui| {
            ui.menu_button("Save map", |ui| {
                for (id, name) in &maps {
                    if ui.button(format!("{id} {name}…")).clicked() {
                        ui.close();
                        if let Some(path) = rfd::FileDialog::new()
                            .set_directory(&self.session.cwd)
                            .add_filter("MRC map", &["mrc"])
                            .set_file_name(format!("{name}.mrc"))
                            .save_file()
                        {
                            out.push(format!("save {} models {id}", quoted(&path)));
                        }
                    }
                }
            });
        });
        ui.separator();
        if ui
            .button("Run script…")
            .on_hover_text("runscript file.py|file.cxc")
            .clicked()
        {
            ui.close();
            if let Some(path) = rfd::FileDialog::new()
                .set_directory(&self.session.cwd)
                .add_filter("Scripts", &["py", "cxc"])
                .pick_file()
            {
                out.push(format!("runscript {}", quoted(&path)));
            }
        }
        if ui
            .button("Load attributes or scores…")
            .on_hover_text("Residue attributes or model scores from a table, .defattr, .npz or .json (defattr)")
            .clicked()
        {
            ui.close();
            if let Some(c) = crate::inspector::load_attributes_dialog("") {
                out.push(c);
            }
        }
        menu_cmd(ui, "Read confidence scores", "scores".into(), out);
        if ui
            .button("Watch folder…")
            .on_hover_text("Open new files as a pipeline writes them (watch)")
            .clicked()
        {
            ui.close();
            self.watch.open = true;
        }
        ui.separator();
        menu_cmd(ui, "List working folder", "ls".into(), out);
        if ui
            .button("Image folder…")
            .on_hover_text("set imageDir: where relative image paths are saved")
            .clicked()
        {
            ui.close();
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                out.push(format!("set imageDir {}", quoted(&dir)));
            }
        }
        ui.separator();
        let sel = !self.session.scene.selection.is_empty();
        ui.add_enabled_ui(sel, |ui| {
            menu_cmd(ui, "Close selected models", "close sel".into(), out);
        });
        menu_cmd(ui, "Close all models", "close".into(), out);
        ui.separator();
        menu_cmd(ui, "Quit", "exit".into(), out);
    }

    fn edit_menu(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        let undo = self.session.undo.can_undo().map(str::to_string);
        let redo = self.session.undo.can_redo().map(str::to_string);
        let short = |s: &str| {
            let s: String = s.chars().take(40).collect();
            if s.len() < 40 { s } else { format!("{s}…") }
        };
        ui.add_enabled_ui(undo.is_some(), |ui| {
            let label = undo
                .as_deref()
                .map_or("Undo".to_string(), |u| format!("Undo {}", short(u)));
            if ui
                .add(egui::Button::new(label).shortcut_text("Ctrl+Z"))
                .clicked()
            {
                ui.close();
                out.push("undo".into());
            }
        });
        ui.add_enabled_ui(redo.is_some(), |ui| {
            let label = redo
                .as_deref()
                .map_or("Redo".to_string(), |r| format!("Redo {}", short(r)));
            if ui
                .add(egui::Button::new(label).shortcut_text("Ctrl+Y"))
                .clicked()
            {
                ui.close();
                out.push("redo".into());
            }
        });
        ui.label(
            RichText::new(
                "Undoes colors, display, positions, selection, graphics;
not opening or closing models, or the camera",
            )
            .size(11.0)
            .color(TEXT_FAINT),
        );
        ui.separator();
        menu_cmd(ui, "Select all", "select all".into(), out);
        menu_cmd(ui, "Clear selection", "select clear".into(), out);
    }

    fn select_menu(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        let scene = &self.session.scene;
        menu_cmd(ui, "All", "select all".into(), out);
        menu_cmd(ui, "Clear", "select clear".into(), out);
        ui.add_enabled_ui(!scene.selection.is_empty(), |ui| {
            menu_cmd(ui, "Invert", "select ~sel".into(), out);
            menu_cmd(
                ui,
                "Residues within 5 Å of selection",
                "select sel :<5".into(),
                out,
            );
        });
        ui.separator();
        ui.label(theme::section_label("Structure"));
        for (label, spec) in [
            ("Protein", "protein"),
            ("Nucleic acid", "nucleic"),
            ("Ligands", "ligand"),
            ("Ions", "ions"),
            ("Solvent", "solvent"),
        ] {
            menu_cmd(ui, label, format!("select {spec}"), out);
        }
        ui.menu_button("Backbone / side chains", |ui| {
            menu_cmd(ui, "Backbone", "select backbone".into(), out);
            menu_cmd(ui, "Side chains", "select sidechain".into(), out);
            menu_cmd(ui, "Hydrogens", "select H".into(), out);
        });
        ui.menu_button("Secondary structure", |ui| {
            menu_cmd(ui, "Helices", "select helix".into(), out);
            menu_cmd(ui, "Strands", "select strand".into(), out);
            menu_cmd(ui, "Coil", "select coil".into(), out);
        });
        let mut chains: Vec<String> = scene
            .models()
            .iter()
            .flat_map(|m| {
                m.structure
                    .chains
                    .id
                    .iter()
                    .map(|c| c.as_str().trim().to_string())
            })
            .filter(|c| !c.is_empty())
            .collect();
        chains.sort();
        chains.dedup();
        ui.add_enabled_ui(!chains.is_empty(), |ui| {
            ui.menu_button("Chain", |ui| {
                egui::ScrollArea::vertical()
                    .max_height(400.0)
                    .show(ui, |ui| {
                        for c in chains.iter().take(200) {
                            menu_cmd(ui, &format!("Chain {c}"), format!("select /{c}"), out);
                        }
                    });
            });
        });
        ui.separator();
        ui.label(theme::section_label("Confidence (pLDDT in B-factor)"));
        menu_cmd(
            ui,
            "Residues below 70",
            "select protein & @@bfactor<70".into(),
            out,
        );
        menu_cmd(
            ui,
            "Residues below 50",
            "select protein & @@bfactor<50".into(),
            out,
        );
        ui.separator();
        menu_cmd(
            ui,
            "Interface residues",
            "interfaces select true".into(),
            out,
        );
        ui.separator();
        ui.label(
            RichText::new("Ctrl-click: select · Ctrl-Shift: range · Ctrl-Alt: add")
                .size(11.0)
                .color(TEXT_FAINT),
        );
    }

    fn actions_menu(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        let t = Target::of(&self.session.scene);
        let s = t.spec;
        ui.label(theme::section_label(&format!(
            "Applies to: {}",
            t.describe()
        )));
        display_menu(ui, s, out);
        ui.separator();
        ui.menu_button("Color", |ui| color_menu(ui, s, out));
        ui.menu_button("Labels", |ui| {
            menu_cmd(ui, "Label residues", cmd(&["label", s, "residues"]), out);
            menu_cmd(ui, "Label atoms", cmd(&["label", s, "atoms"]), out);
            menu_cmd(ui, "Remove labels", cmd(&["~label", s]), out);
        });
        ui.menu_button("Nucleic acids", |ui| {
            menu_cmd(
                ui,
                "Bases as ladder",
                cmd(&["nucleotides", s, "ladder"]),
                out,
            );
            menu_cmd(ui, "Hide bases", cmd(&["nucleotides", s, "off"]), out);
        });
        ui.menu_button("Surface", |ui| {
            menu_cmd(ui, "Molecular surface", cmd(&["surface", s]), out);
            menu_cmd(
                ui,
                "Gaussian surface (5 Å)",
                cmd(&["surface", s, "resolution 5"]),
                out,
            );
            menu_cmd(ui, "Hide", cmd(&["surface hide", s]), out);
            menu_cmd(ui, "Close", cmd(&["surface close", s]), out);
            ui.separator();
            menu_cmd(ui, "Electrostatic coloring", cmd(&["coulombic", s]), out);
            menu_cmd(
                ui,
                "Hydrophobicity coloring",
                cmd(&["color byhydrophobicity", s]),
                out,
            );
            for pct in [0, 50, 70] {
                menu_cmd(
                    ui,
                    &format!("Transparency {pct}%"),
                    cmd(&["transparency", s, &pct.to_string()]),
                    out,
                );
            }
        });
        if ui.button("Color by attribute…").clicked() {
            ui.close();
            self.open_inspector(Tab::Display);
        }
        if ui.button("Cartoon shape…").clicked() {
            ui.close();
            self.open_inspector(Tab::Display);
        }
        ui.separator();
        menu_cmd(ui, "View", cmd(&["view", s]), out);
        menu_cmd(ui, "Show models", cmd(&["show", s, "models"]), out);
        menu_cmd(ui, "Hide models", cmd(&["hide", s, "models"]), out);
    }

    fn structure_menu(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        let tiled = self.session.scene.tiling.is_some();
        menu_cmd(
            ui,
            "Superpose all on #1",
            "matchmaker all to #1".into(),
            out,
        );
        if ui
            .button("Superpose…")
            .on_hover_text("Reference, chains and options")
            .clicked()
        {
            ui.close();
            self.open_inspector(Tab::Arrange);
        }
        ui.separator();
        if tiled {
            menu_cmd(ui, "Untile", "tile off".into(), out);
        } else {
            menu_cmd(ui, "Tile", "tile".into(), out);
        }
        if ui
            .button("Morph between models…")
            .on_hover_text("morph (Arrange tab)")
            .clicked()
        {
            ui.close();
            self.open_inspector(Tab::Arrange);
        }
        ui.menu_button("Model series", |ui| {
            menu_cmd(ui, "Previous model", "mseries previous".into(), out);
            menu_cmd(ui, "Next model", "mseries next".into(), out);
            menu_cmd(ui, "Play through all", "mseries".into(), out);
            ui.add_enabled_ui(self.session.scene.series.is_some(), |ui| {
                menu_cmd(
                    ui,
                    "Leave series, show all again (Esc)",
                    "mseries off".into(),
                    out,
                );
            });
        });
        ui.separator();
        menu_cmd(
            ui,
            "Recompute secondary structure",
            "dssp report true".into(),
            out,
        );
        menu_cmd(ui, "List assemblies", "sym".into(), out);
        if ui.button("Assemblies and symmetry…").clicked() {
            ui.close();
            self.open_inspector(Tab::Arrange);
        }
        ui.separator();
        menu_cmd(ui, "Model metrics", "info models".into(), out);
        menu_cmd(ui, "Sequences", "info sequence".into(), out);
    }

    fn analysis_menu(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        let t = Target::of(&self.session.scene);
        let s = t.spec;
        ui.label(theme::section_label("Measure selected atoms"));
        for (label, n, word) in [
            ("Distance", 2, "distance"),
            ("Angle", 3, "angle"),
            ("Torsion", 4, "torsion"),
        ] {
            ui.add_enabled_ui(t.atoms == n, |ui| {
                menu_cmd(ui, label, format!("{word} sel"), out);
            })
            .response
            .on_disabled_hover_text(format!("Select exactly {n} atoms (Ctrl-click)"));
        }
        menu_cmd(ui, "Remove distances", "~distance".into(), out);
        ui.separator();
        ui.label(theme::section_label(&format!(
            "On {}",
            t.describe().to_lowercase()
        )));
        menu_cmd(ui, "Contacts", cmd(&["contacts", s]), out);
        menu_cmd(ui, "Clashes", cmd(&["clashes", s]), out);
        menu_cmd(ui, "Hydrogen bonds", cmd(&["hbonds", s]), out);
        menu_cmd(
            ui,
            "Remove contact lines",
            "~contacts; ~clashes; ~hbonds".into(),
            out,
        );
        ui.separator();
        menu_cmd(
            ui,
            "Solvent accessible area",
            cmd(&["measure sasa", s]),
            out,
        );
        menu_cmd(ui, "Chain interfaces", cmd(&["interfaces", s]), out);
        if ui
            .button("Contact frequency over models…")
            .on_hover_text("Which residues are in contact across many complexes (Analyze tab)")
            .clicked()
        {
            ui.close();
            self.open_inspector(Tab::Analyze);
        }
        if ui.button("Buried area and options…").clicked() {
            ui.close();
            self.open_inspector(Tab::Analyze);
        }
        ui.separator();
        ui.label(theme::section_label("Designs"));
        if ui
            .button("Score plot")
            .on_hover_text("Model scores against each other (plot)")
            .clicked()
        {
            ui.close();
            self.show_tab(PanelTab::Plot);
        }
        if ui.button("Cluster by structure…").clicked() {
            ui.close();
            self.open_inspector(Tab::Analyze);
        }
        ui.separator();
        ui.label(theme::section_label("Predicted structures"));
        menu_cmd(ui, "PAE plot", "alphafold pae all".into(), out);
        menu_cmd(
            ui,
            "Color PAE domains",
            "alphafold pae all colorDomains true".into(),
            out,
        );
        ui.separator();
        ui.label(theme::section_label("Maps"));
        menu_cmd(
            ui,
            "Simulate map (6 Å)",
            format!("molmap {} 6", if s.is_empty() { "protein" } else { s }),
            out,
        );
        if ui
            .button("Fit into map…")
            .on_hover_text("fitmap (Analyze tab)")
            .clicked()
        {
            ui.close();
            self.open_inspector(Tab::Analyze);
        }
        menu_cmd(ui, "Map statistics", "measure mapstats".into(), out);
        menu_cmd(ui, "Volume viewer", "ui tool show volume".into(), out);
    }

    fn view_menu(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        let shortcut_toggle =
            |ui: &mut egui::Ui, on: &mut bool, label: &str, s: &egui::KeyboardShortcut| {
                let text = ui.ctx().format_shortcut(s);
                ui.add(egui::Checkbox::new(on, label)).on_hover_text(text);
            };
        if shortcut_button(ui, "Command Palette…", &PALETTE_SHORTCUT) {
            ui.close();
            let root = self.explorer.root().map(std::path::Path::to_path_buf);
            self.palette.show_mode(true, root.as_deref());
        }
        ui.separator();
        ui.label(theme::section_label("Viewers"));
        let split = self.tabs.groups() > 1;
        if ui
            .add(
                egui::Button::new(if split {
                    "Join viewer groups"
                } else {
                    "Split viewer right"
                })
                .shortcut_text(ui.ctx().format_shortcut(&SPLIT_VIEWER_SHORTCUT)),
            )
            .clicked()
        {
            ui.close();
            if split {
                self.unsplit_viewers();
            } else {
                self.split_viewer();
            }
        }
        ui.add_enabled_ui(self.tabs.total() > 1, |ui| {
            if ui.button("Move viewer to the other side").clicked() {
                ui.close();
                self.move_viewer_to_side();
            }
        });
        ui.add_enabled_ui(split, |ui| {
            let mut link = self.link_views;
            if ui
                .checkbox(&mut link, "Link cameras of both viewers")
                .on_hover_text("ui viewer link on|off")
                .changed()
            {
                self.set_link_views(link);
            }
        });
        ui.separator();
        ui.label(theme::section_label("Side bar"));
        let mut explorer = self.sidebar_open && self.sidebar_view == SidebarView::Explorer;
        if ui
            .add(egui::Checkbox::new(&mut explorer, "Explorer"))
            .on_hover_text(ui.ctx().format_shortcut(&EXPLORER_SHORTCUT))
            .changed()
        {
            self.activity_click_from_menu(SidebarView::Explorer, explorer);
        }
        let mut models = self.sidebar_open && self.sidebar_view == SidebarView::Models;
        if ui
            .add(egui::Checkbox::new(&mut models, "Models"))
            .on_hover_text(ui.ctx().format_shortcut(&MODELS_SHORTCUT))
            .changed()
        {
            self.activity_click_from_menu(SidebarView::Models, models);
        }
        shortcut_toggle(
            ui,
            &mut self.show_inspector,
            "Inspector",
            &INSPECTOR_SHORTCUT,
        );
        shortcut_toggle(
            ui,
            &mut self.sidebar_open,
            "Show side bar",
            &SIDEBAR_SHORTCUT,
        );
        ui.separator();
        ui.label(theme::section_label("Panel"));
        shortcut_toggle(ui, &mut self.panel_open, "Show panel", &PANEL_SHORTCUT);
        if ui
            .add(
                egui::Button::new("Command line")
                    .shortcut_text(ui.ctx().format_shortcut(&TERMINAL_SHORTCUT)),
            )
            .clicked()
        {
            ui.close();
            self.focus_terminal();
        }
        let mut sequence = self.show_sequence;
        if ui.checkbox(&mut sequence, "Sequence").changed() {
            if sequence {
                self.show_tab(PanelTab::Sequence);
            } else {
                self.close_tab(PanelTab::Sequence);
            }
        }
        let mut plot = self.show_plot;
        if ui.checkbox(&mut plot, "Score plot").changed() {
            if plot {
                self.show_tab(PanelTab::Plot);
            } else {
                self.close_tab(PanelTab::Plot);
            }
        }
        ui.separator();
        ui.label(theme::section_label("Windows"));
        ui.checkbox(&mut self.show_pae, "PAE plot");
        ui.checkbox(&mut self.show_volume, "Volume viewer");
        ui.checkbox(&mut self.show_clusters, "Cluster RMSD map");
        ui.separator();
        let mut classic = self.layout_is_classic();
        if ui
            .checkbox(&mut classic, "Classic layout (legacy)")
            .on_hover_text("The earlier arrangement: toolbar on top, model list left, inspector right, log below. ui layout classic|default")
            .changed()
        {
            ui.close();
            out.push(format!("ui layout {}", if classic { "classic" } else { "default" }));
        }
        if ui
            .button("Reset layout")
            .on_hover_text("Default region sizes: side bar, panel and inspector")
            .clicked()
        {
            ui.close();
            self.do_action(crate::palette::AppAction::ResetLayout, out);
        }
        ui.separator();
        menu_cmd(ui, "Fit all", "view".into(), out);
        menu_cmd(ui, "Reset orientation", "stop; view orient".into(), out);
        if self.session.scene.series.is_some() {
            menu_cmd(ui, "Leave model series (Esc)", "mseries off".into(), out);
        }
        let key = self.session.scene.color_key.as_ref().map(|k| k.shown);
        ui.add_enabled_ui(key.is_some(), |ui| {
            let mut shown = key.unwrap_or(false);
            if ui
                .checkbox(&mut shown, "Color key")
                .on_disabled_hover_text("Color with a palette first (pLDDT, by attribute)")
                .changed()
            {
                out.push(if shown { "key" } else { "~key" }.into());
            }
        });
        ui.add_enabled_ui(!self.session.scene.selection.is_empty(), |ui| {
            menu_cmd(ui, "Fit selection", "view sel".into(), out);
        });
        ui.menu_button("Turn", |ui| {
            for (label, c) in [
                ("Left 90°", "turn y -90"),
                ("Right 90°", "turn y 90"),
                ("Up 90°", "turn x -90"),
                ("Down 90°", "turn x 90"),
                ("Clockwise 90°", "turn z -90"),
                ("Counterclockwise 90°", "turn z 90"),
            ] {
                menu_cmd(ui, label, c.into(), out);
            }
        });
        if self.session.scene.motions.is_empty() {
            menu_cmd(ui, "Spin", "roll".into(), out);
        } else {
            menu_cmd(ui, "Stop motion", "stop".into(), out);
        }
        ui.separator();
        ui.menu_button("Presets", |ui| {
            for (label, name, tip) in PRESETS {
                if ui.button(*label).on_hover_text(*tip).clicked() {
                    ui.close();
                    out.push(format!("preset {name}"));
                }
            }
        });
        ui.menu_button("Lighting", |ui| self.lighting_menu(ui, out));
        ui.menu_button("Background", |ui| {
            for name in ["black", "gray", "white"] {
                menu_cmd(ui, name, format!("set bgColor {name}"), out);
            }
        });
        let mut sil = self.session.scene.graphics.silhouettes;
        if ui.checkbox(&mut sil, "Silhouettes").changed() {
            out.push(format!("graphics silhouettes {sil}"));
        }
        if ui.button("Graphics settings…").clicked() {
            ui.close();
            self.open_inspector(Tab::Look);
        }
    }

    /// Lighting presets, ambient occlusion, depth cue and material.
    fn lighting_menu(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        let g = self.session.scene.graphics;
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
            (
                "Toon",
                LightingPreset::Toon,
                "Flat shade bands: preview of SVG export",
            ),
        ] {
            let mut current = Lighting::preset(preset);
            current.depth_cue = g.lighting.depth_cue;
            if ui
                .selectable_label(g.lighting == current, label)
                .on_hover_text(tip)
                .clicked()
            {
                ui.close();
                out.push(format!("lighting {}", label.to_lowercase()));
            }
        }
        ui.separator();
        let mut ao = g.lighting.ambient_occlusion;
        if ui.checkbox(&mut ao, "Ambient occlusion").changed() {
            out.push(format!("lighting multiShadow {}", if ao { 64 } else { 0 }));
        }
        let mut shadows = g.lighting.shadows;
        if ui.checkbox(&mut shadows, "Shadows").changed() {
            out.push(format!("lighting shadows {shadows}"));
        }
        let mut cue = g.lighting.depth_cue;
        if ui.checkbox(&mut cue, "Depth cue").changed() {
            out.push(format!("lighting depthCue {cue}"));
        }
        ui.separator();
        ui.label(theme::section_label("Material"));
        for (label, preset, c) in [
            ("Matte", MaterialPreset::Default, "material default"),
            ("Dull", MaterialPreset::Dull, "material dull"),
            ("Shiny", MaterialPreset::Shiny, "material shiny"),
        ] {
            if ui
                .selectable_label(g.material == Material::preset(preset), label)
                .clicked()
            {
                ui.close();
                out.push(c.into());
            }
        }
    }

    fn tools_menu(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        if ui.button("Command reference…").clicked() {
            ui.close();
            self.reference.open = true;
        }
        ui.menu_button("Aliases", |ui| {
            if self.session.aliases.is_empty() {
                ui.label(RichText::new("No aliases (alias name commands…)").color(TEXT_FAINT));
            }
            let names: Vec<(String, String)> = self
                .session
                .aliases
                .iter()
                .map(|(n, d)| (n.clone(), d.clone()))
                .collect();
            for (name, def) in names {
                if ui.button(&name).on_hover_text(&def).clicked() {
                    ui.close();
                    self.set_input(format!("{name} "));
                }
            }
            ui.separator();
            menu_cmd(ui, "List aliases", "alias list".into(), out);
        });
        ui.menu_button("Python", |ui| {
            if ui.button("Run script…").clicked() {
                ui.close();
                if let Some(path) = rfd::FileDialog::new()
                    .set_directory(&self.session.cwd)
                    .add_filter("Python script", &["py"])
                    .pick_file()
                {
                    out.push(format!("runscript {}", quoted(&path)));
                }
            }
            menu_cmd(ui, "Interpreter info", "python info".into(), out);
            menu_cmd(ui, "Restart interpreter", "python restart".into(), out);
            menu_cmd(ui, "Reload plugins", "python plugins".into(), out);
            if ui.button("Use interpreter…").clicked() {
                ui.close();
                if let Some(path) = rfd::FileDialog::new().pick_file() {
                    out.push(format!("python use {}", quoted(&path)));
                }
            }
            let plugins: Vec<(String, String)> = self
                .session
                .plugin_commands
                .iter()
                .map(|(n, p)| (n.clone(), p.usage.clone()))
                .collect();
            if !plugins.is_empty() {
                ui.separator();
                ui.label(theme::section_label("Plugin commands"));
                for (name, usage) in plugins {
                    if ui.button(&name).on_hover_text(&usage).clicked() {
                        ui.close();
                        self.set_input(format!("{name} "));
                    }
                }
            }
        });
        ui.separator();
        ui.checkbox(&mut self.models.table_view, "Model metrics table");
        menu_cmd(ui, "Clear log", "log clear".into(), out);
    }

    fn help_menu(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        if ui.button("Command reference…").clicked() {
            ui.close();
            self.reference.open = true;
        }
        menu_cmd(ui, "List commands in the log", "help".into(), out);
        ui.separator();
        ui.label(theme::section_label("Mouse"));
        for line in [
            "Left-drag: rotate (each model after Tile)",
            "Right- or middle-drag: move",
            "Scroll: zoom",
            "Ctrl-click: select atom or residue",
            "Ctrl-Shift-click: select the range from the last Ctrl-click",
            "Ctrl-Alt-click: add to selection",
            "Right-click: actions for what is under the pointer",
        ] {
            ui.label(RichText::new(line).color(TEXT_WEAK));
        }
        ui.separator();
        ui.label(theme::section_label("Keys"));
        for line in [
            "PageUp / PageDown: previous / next model",
            "Ctrl+C: copy the selected sequence",
            "Tab: complete a command · ↑/↓: history",
        ] {
            ui.label(RichText::new(line).color(TEXT_WEAK));
        }
        if let Some(r) = self.viewport().renderer() {
            ui.separator();
            ui.label(
                RichText::new(format!("GPU: {}", r.borrow().adapter_info()))
                    .color(TEXT_FAINT)
                    .size(11.0),
            );
        }
    }
}
