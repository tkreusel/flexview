//! The classic (legacy) window layout, the one flexview had before the
//! VS Code arrangement: a toolbar over the menus, the model list on the left,
//! the inspector on the right, the log and command line below, the sequence
//! on top of the view, and the system window frame. It reuses the panels of
//! the default layout (model list, inspector, terminal, status bar); only
//! the arrangement and the toolbar differ. Switch with `ui layout
//! classic|default` or View > Classic layout; kept in `ui-dock.json`.

use eframe::egui::{self, Align, Frame, Margin, Stroke};

use super::{FlexviewApp, STATUS_H, contained};
use crate::theme::{self, BORDER, PANEL, TEXT};
use crate::widgets::{Target, cmd, tool_button, tool_toggle, vrule};

/// A named toolbar group: (label, tooltip, command) per button.
type ToolGroup = (&'static str, Vec<(String, String, String)>);

/// Height of the toolbar row.
const TOP_H: f32 = 34.0;

impl FlexviewApp {
    /// Toolbar actions in groups; groups that do not fit the window go
    /// into a "More" menu, last group first.
    fn classic_toolbar_groups(&self) -> Vec<ToolGroup> {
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

    pub(super) fn classic_top_bar(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        let font = egui::FontId::proportional(12.5);
        let pad = ui.spacing().button_padding.x * 2.0 + 2.0;
        let text_w = |ui: &egui::Ui, s: &str| {
            ui.fonts_mut(|f| f.layout_no_wrap(s.to_string(), font.clone(), TEXT).size().x) + pad
        };
        let groups = self.classic_toolbar_groups();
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

            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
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

    /// The panels around the view, in the classic arrangement.
    pub(super) fn classic_panels(&mut self, ui: &mut egui::Ui, out: &mut Vec<String>) {
        theme::content_style(ui);
        let top = egui::Panel::top("classic_top")
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .inner_margin(Margin::symmetric(6, 3))
                    .stroke(Stroke::new(1.0, BORDER)),
            )
            .exact_size(TOP_H)
            .show(ui, |ui| self.classic_top_bar(ui, out));
        self.track("title", Some(&top));
        let status = egui::Panel::bottom("status")
            .frame(Frame::new().fill(PANEL))
            .exact_size(STATUS_H)
            .show(ui, |ui| {
                theme::content_style(ui);
                self.status_bar(ui, out);
            });
        self.track("status", Some(&status));
        if self.sidebar_open {
            let shown = egui::Panel::left("classic_models")
                .frame(
                    Frame::new()
                        .fill(PANEL)
                        .inner_margin(Margin::symmetric(8, 6)),
                )
                .resizable(true)
                .default_size(self.layout.sidebar_width)
                .size_range(180.0..=520.0)
                .show(ui, |ui| {
                    theme::content_style(ui);
                    contained(ui, |ui| {
                        out.extend(self.models.show(ui, &self.session.scene));
                    });
                });
            self.track("sidebar", Some(&shown));
            self.layout.sidebar_width = shown.response.rect.width();
        }
        if self.show_inspector {
            let shown = egui::Panel::right("classic_inspector")
                .frame(
                    Frame::new()
                        .fill(PANEL)
                        .inner_margin(Margin::symmetric(8, 4)),
                )
                .resizable(true)
                .default_size(self.layout.inspector_width)
                .size_range(270.0..=480.0)
                .show(ui, |ui| {
                    theme::content_style(ui);
                    contained(ui, |ui| {
                        egui::ScrollArea::horizontal()
                            .id_salt("classic_inspector_h")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                out.extend(self.inspector.show(ui, &mut self.session));
                            });
                    });
                });
            self.track("inspector", Some(&shown));
            self.layout.inspector_width = shown.response.rect.width();
        }
        if self.panel_open {
            let shown = egui::Panel::bottom("classic_log")
                .frame(Frame::new().fill(PANEL))
                .resizable(true)
                .default_size(self.layout.panel_height)
                .size_range(100.0..=700.0)
                .show(ui, |ui| {
                    theme::content_style(ui);
                    self.terminal_rect = Some(ui.max_rect());
                    contained(ui, |ui| self.terminal(ui));
                });
            self.track("panel", Some(&shown));
            self.layout.panel_height = shown.response.rect.height();
        } else {
            self.terminal_rect = None;
            egui::Panel::bottom("classic_command_line")
                .frame(
                    Frame::new()
                        .fill(PANEL)
                        .inner_margin(Margin::symmetric(14, 6)),
                )
                .show(ui, |ui| {
                    theme::content_style(ui);
                    self.command_line(ui);
                });
        }
        if self.show_sequence {
            let hovered_3d = self.viewport().hovered_residue(&self.session.scene);
            let mut result = (Vec::new(), None);
            egui::Panel::top("classic_sequence")
                .frame(
                    Frame::new()
                        .fill(PANEL)
                        .inner_margin(Margin::symmetric(8, 4))
                        .stroke(Stroke::new(1.0, BORDER)),
                )
                .resizable(true)
                .default_size(140.0)
                .size_range(70.0..=520.0)
                .show(ui, |ui| {
                    theme::content_style(ui);
                    contained(ui, |ui| {
                        result = self.sequence.show(ui, &self.session.scene, hovered_3d);
                    });
                });
            let (commands, copy) = result;
            if let Some(text) = copy {
                self.copy_text(&ui.ctx().clone(), text);
            }
            out.extend(commands);
        }
        if self.show_plot {
            let mut open = true;
            let mut commands = Vec::new();
            egui::Window::new("Score plot")
                .open(&mut open)
                .default_size([460.0, 400.0])
                .resizable(true)
                .show(&ui.ctx().clone(), |ui| {
                    commands = self.score_plot.show(ui, &self.session.scene);
                });
            self.show_plot = open;
            out.extend(commands);
        }
    }

    /// The 3D view alone, without viewer tabs: the focused viewer.
    pub(super) fn classic_central(
        &mut self,
        ui: &mut egui::Ui,
        frame: &mut eframe::Frame,
        out: &mut Vec<String>,
    ) {
        let g = self.tabs.focused;
        self.group_rects[g] = ui.available_rect_before_wrap();
        let marked = self
            .pae_plot
            .hovered
            .or(self.sequence.hovered)
            .or(self.score_plot.hovered.filter(|_| self.show_plot));
        out.extend(self.viewports[g].show(ui, frame, &mut self.session.scene, marked, true));
    }
}

impl FlexviewApp {
    pub(crate) fn layout_is_classic(&self) -> bool {
        self.layout.classic
    }
}
