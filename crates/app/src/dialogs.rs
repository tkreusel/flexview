//! Dialog windows for commands with many options: fetch by ID, image
//! export, folder watching, and the command reference. Each builds the
//! command text and returns it; nothing changes the scene directly.

use eframe::egui::{self, Key, Vec2};
use flexview_cmd::{COMMANDS, Session};

use crate::theme::{self, TEXT, TEXT_FAINT, TEXT_WEAK};
use crate::widgets::{self, hint, num, prop_row, quoted, segmented};

/// What a dialog asks the app to do.
pub enum DialogAction {
    Run(String),
    /// Put text on the command line for the user to complete.
    Insert(String),
}

fn window<'a>(title: &'a str, open: &'a mut bool) -> egui::Window<'a> {
    egui::Window::new(title)
        .open(open)
        .collapsible(false)
        .resizable(false)
        .pivot(egui::Align2::CENTER_TOP)
        .default_pos(egui::pos2(0.0, 0.0))
}

fn place<'a>(ctx: &egui::Context, w: egui::Window<'a>) -> egui::Window<'a> {
    let r = ctx.content_rect();
    w.default_pos(egui::pos2(r.center().x, r.top() + 90.0))
}

fn primary_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(egui::RichText::new(label).color(egui::Color32::WHITE))
            .fill(theme::ACCENT_DIM)
            .min_size(Vec2::new(88.0, 24.0)),
    )
}

// -------------------------------------------------------------------- Fetch

pub struct FetchDialog {
    pub open: bool,
    source: usize,
    ids: String,
    focus: bool,
}

impl Default for FetchDialog {
    fn default() -> Self {
        FetchDialog {
            open: false,
            source: 0,
            ids: String::new(),
            focus: true,
        }
    }
}

impl FetchDialog {
    pub fn show_dialog(&mut self) {
        self.open = true;
        self.focus = true;
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Option<DialogAction> {
        if !self.open {
            return None;
        }
        let mut action = None;
        let mut open = self.open;
        place(ctx, window("Fetch by ID", &mut open)).show(ctx, |ui| {
            ui.set_width(360.0);
            prop_row(ui, "Database", |ui| {
                if let Some(i) = segmented(ui, &["PDB", "AlphaFold DB", "EMDB"], Some(self.source))
                {
                    self.source = i;
                }
            });
            let (hint_text, prefix) = match self.source {
                0 => ("e.g. 1a0m 3fx2", ""),
                1 => ("UniProt accession, e.g. P69905", "alphafold:"),
                _ => ("EMDB number, e.g. 1080", "emdb:"),
            };
            let resp = prop_row(ui, "IDs", |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.ids)
                        .hint_text(hint_text)
                        .desired_width(ui.available_width()),
                )
            });
            if std::mem::take(&mut self.focus) {
                resp.request_focus();
            }
            let ids: Vec<String> = self
                .ids
                .split([' ', ',', ';', '\t'])
                .filter(|s| !s.is_empty())
                .map(|s| {
                    let s = s.trim_start_matches("emd_").trim_start_matches("EMD-");
                    format!("{prefix}{s}")
                })
                .collect();
            let c = format!("open {}", ids.join(" "));
            hint(
                ui,
                "Downloads are cached in ~/.flexview/cache and work offline afterwards. \
                 Several IDs download in parallel.",
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if (primary_button(ui, "Open", !ids.is_empty())
                        .on_hover_text(&c)
                        .clicked()
                        || enter)
                        && !ids.is_empty()
                    {
                        action = Some(DialogAction::Run(c.clone()));
                        self.ids.clear();
                    }
                });
            });
        });
        self.open = open && action.is_none();
        action
    }
}

// ------------------------------------------------------------------- Export

pub struct ExportDialog {
    pub open: bool,
    svg: bool,
    custom_size: bool,
    width: u32,
    height: u32,
    supersample: u32,
    /// 0 banded, 1 flat, 2 raster.
    svg_style: usize,
    bands: u32,
    trace_scale: u32,
    transparent: bool,
}

impl Default for ExportDialog {
    fn default() -> Self {
        ExportDialog {
            open: false,
            svg: false,
            custom_size: false,
            width: 1920,
            height: 1080,
            supersample: 3,
            svg_style: 0,
            bands: 3,
            trace_scale: 3,
            transparent: true,
        }
    }
}

impl ExportDialog {
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        session: &Session,
        view_px: [u32; 2],
    ) -> Option<DialogAction> {
        if !self.open {
            return None;
        }
        let mut action = None;
        let mut open = self.open;
        place(ctx, window("Export image", &mut open)).show(ctx, |ui| {
            ui.set_width(380.0);
            prop_row(ui, "Format", |ui| {
                if let Some(i) = segmented(
                    ui,
                    &["PNG (raster)", "SVG (vector)"],
                    Some(self.svg as usize),
                ) {
                    self.svg = i == 1;
                }
            });
            prop_row(ui, "Size", |ui| {
                ui.checkbox(&mut self.custom_size, "Custom");
                if self.custom_size {
                    ui.add(
                        egui::DragValue::new(&mut self.width)
                            .range(16..=16384)
                            .suffix(" px"),
                    );
                    ui.label(egui::RichText::new("×").color(TEXT_FAINT));
                    ui.add(
                        egui::DragValue::new(&mut self.height)
                            .range(16..=16384)
                            .suffix(" px"),
                    );
                } else {
                    ui.label(
                        egui::RichText::new(format!("{} × {} px (view)", view_px[0], view_px[1]))
                            .color(TEXT_WEAK),
                    );
                }
            });
            let mut options = String::new();
            if self.custom_size {
                options.push_str(&format!(" width {} height {}", self.width, self.height));
            }
            if self.svg {
                prop_row(ui, "Style", |ui| {
                    if let Some(i) =
                        segmented(ui, &["Banded", "Flat", "Raster"], Some(self.svg_style))
                    {
                        self.svg_style = i;
                    }
                });
                if self.svg_style == 0 {
                    prop_row(ui, "Shade bands", |ui| {
                        ui.add(egui::Slider::new(&mut self.bands, 2..=8));
                    });
                }
                prop_row(ui, "Trace detail", |ui| {
                    ui.add(egui::Slider::new(&mut self.trace_scale, 1..=6).suffix("×"));
                });
                if self.svg_style != 2 {
                    ui.checkbox(&mut self.transparent, "Transparent background");
                }
                hint(
                    ui,
                    match self.svg_style {
                        0 => {
                            "Flat shade levels from the current lighting; groups per model, \
                              chain and residue, editable in Illustrator or Inkscape. \
                              Preview it with Look ▸ Lighting ▸ Toon."
                        }
                        1 => "One flat color per residue or atom, outlined.",
                        _ => "An embedded image of the render under vector outlines.",
                    },
                );
                let style = ["banded", "flat", "raster"][self.svg_style];
                if self.svg_style != 0 {
                    options.push_str(&format!(" style {style}"));
                } else if self.bands != 3 {
                    options.push_str(&format!(" bands {}", self.bands));
                }
                if self.trace_scale != 3 {
                    options.push_str(&format!(" traceScale {}", self.trace_scale));
                }
                if !self.transparent && self.svg_style != 2 {
                    options.push_str(" transparentBackground false");
                }
            } else {
                prop_row(ui, "Supersample", |ui| {
                    let cur = [1, 2, 3, 4].iter().position(|s| *s == self.supersample);
                    if let Some(i) = segmented(ui, &["1×", "2×", "3×", "4×"], cur) {
                        self.supersample = i as u32 + 1;
                    }
                });
                options.push_str(&format!(" supersample {}", self.supersample));
            }
            ui.add_space(2.0);
            let folder = session.settings.image_dir.clone();
            prop_row(ui, "Folder", |ui| {
                let text = folder
                    .as_ref()
                    .map_or("working folder".to_string(), |p| p.display().to_string());
                ui.add(
                    egui::Label::new(egui::RichText::new(text).color(TEXT_WEAK).size(12.0))
                        .truncate(),
                )
                .on_hover_text("Default folder of the save dialog (set imageDir)");
            });
            ui.horizontal(|ui| {
                ui.add_space(84.0);
                if widgets::small_button(ui, "Set image folder…")
                    .on_hover_text("set imageDir path: relative image paths go there")
                    .clicked()
                {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        action = Some(DialogAction::Run(format!("set imageDir {}", quoted(&dir))));
                    }
                }
                if folder.is_some()
                    && widgets::small_button(ui, "Use working folder")
                        .on_hover_text("set imageDir none")
                        .clicked()
                {
                    action = Some(DialogAction::Run("set imageDir none".into()));
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ext = if self.svg { "svg" } else { "png" };
                    if primary_button(ui, "Save…", true)
                        .on_hover_text(format!("save image.{ext}{options}"))
                        .clicked()
                    {
                        let dir = folder.clone().unwrap_or_else(|| session.cwd.clone());
                        if let Some(path) = rfd::FileDialog::new()
                            .set_directory(dir)
                            .add_filter(if self.svg { "SVG image" } else { "PNG image" }, &[ext])
                            .set_file_name(format!("image.{ext}"))
                            .save_file()
                        {
                            let path = if path.extension().is_none() {
                                path.with_extension(ext)
                            } else {
                                path
                            };
                            action = Some(DialogAction::Run(format!(
                                "save {}{options}",
                                quoted(&path)
                            )));
                        }
                    }
                });
            });
        });
        let saved = matches!(&action, Some(DialogAction::Run(c)) if c.starts_with("save "));
        self.open = open && !saved;
        action
    }
}

// -------------------------------------------------------------------- Watch

pub struct WatchDialog {
    pub open: bool,
    folder: String,
    pattern: String,
    align: bool,
    align_to: String,
    existing: bool,
    interval: f32,
}

impl Default for WatchDialog {
    fn default() -> Self {
        WatchDialog {
            open: false,
            folder: String::new(),
            pattern: String::new(),
            align: true,
            align_to: "#1".into(),
            existing: false,
            interval: 1.0,
        }
    }
}

impl WatchDialog {
    pub fn show(&mut self, ctx: &egui::Context, session: &Session) -> Option<DialogAction> {
        if !self.open {
            return None;
        }
        let mut action = None;
        let mut open = self.open;
        place(ctx, window("Watch folder", &mut open)).show(ctx, |ui| {
            ui.set_width(400.0);
            hint(
                ui,
                "Open structure files as they appear in a folder, e.g. while a design \
                 pipeline writes them. Files open once they stop growing.",
            );
            ui.add_space(4.0);
            prop_row(ui, "Folder", |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.folder)
                        .hint_text("path")
                        .desired_width(ui.available_width() - 70.0),
                );
                if widgets::small_button(ui, "Browse…").clicked() {
                    if let Some(dir) = rfd::FileDialog::new()
                        .set_directory(&session.cwd)
                        .pick_folder()
                    {
                        self.folder = dir.display().to_string();
                    }
                }
            });
            prop_row(ui, "File pattern", |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.pattern)
                        .hint_text("all structure files, or e.g. design_*.pdb")
                        .desired_width(ui.available_width()),
                );
            });
            prop_row(ui, "Superpose", |ui| {
                ui.checkbox(&mut self.align, "onto");
                ui.add_enabled(
                    self.align,
                    egui::TextEdit::singleline(&mut self.align_to).desired_width(60.0),
                );
            });
            prop_row(ui, "Interval", |ui| {
                ui.add(
                    egui::DragValue::new(&mut self.interval)
                        .range(0.2..=60.0)
                        .speed(0.1)
                        .suffix(" s"),
                );
                ui.checkbox(&mut self.existing, "Also open files already there");
            });
            let mut c = format!("watch \"{}\"", self.folder.trim());
            if !self.pattern.trim().is_empty() {
                c.push_str(&format!(" pattern {}", self.pattern.trim()));
            }
            if self.align && !self.align_to.trim().is_empty() {
                c.push_str(&format!(" alignTo {}", self.align_to.trim()));
            }
            if self.existing {
                c.push_str(" existing true");
            }
            if (self.interval - 1.0).abs() > 1e-3 {
                c.push_str(&format!(" interval {}", num(self.interval)));
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_button(ui, "Start watching", !self.folder.trim().is_empty())
                        .on_hover_text(&c)
                        .clicked()
                    {
                        action = Some(DialogAction::Run(c.clone()));
                    }
                });
            });
            if !session.watches.is_empty() {
                ui.add_space(6.0);
                ui.label(theme::section_label("Watching"));
                for w in &session.watches {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(w.dir.display().to_string()).color(TEXT),
                            )
                            .truncate(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if widgets::small_button(ui, "Stop").clicked() {
                                action = Some(DialogAction::Run(format!(
                                    "watch stop {}",
                                    quoted(&w.dir)
                                )));
                            }
                        });
                    });
                }
            }
        });
        self.open = open;
        action
    }
}

// --------------------------------------------------------- Command reference

#[derive(Default)]
pub struct CommandReference {
    pub open: bool,
    search: String,
    selected: Option<String>,
}

impl CommandReference {
    pub fn show(&mut self, ctx: &egui::Context, session: &Session) -> Option<DialogAction> {
        if !self.open {
            return None;
        }
        let mut action = None;
        let mut open = self.open;
        let r = ctx.content_rect();
        egui::Window::new("Command reference")
            .open(&mut open)
            .default_size([620.0, 460.0])
            .default_pos(egui::pos2(r.center().x - 310.0, r.top() + 80.0))
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text("Search commands")
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(4.0);
                let q = self.search.trim().to_lowercase();
                // name, usage, synopsis, kind
                let mut entries: Vec<(String, String, String, &str)> = COMMANDS
                    .iter()
                    .map(|c| {
                        (
                            c.name.to_string(),
                            c.usage.to_string(),
                            c.synopsis.to_string(),
                            "",
                        )
                    })
                    .collect();
                for (name, def) in &session.aliases {
                    entries.push((name.clone(), format!("{name} …"), def.clone(), "alias"));
                }
                for (name, p) in &session.plugin_commands {
                    entries.push((
                        name.clone(),
                        p.usage.clone(),
                        p.description.clone(),
                        "plugin",
                    ));
                }
                entries.retain(|(n, u, s, _)| {
                    q.is_empty()
                        || n.to_lowercase().contains(&q)
                        || s.to_lowercase().contains(&q)
                        || u.to_lowercase().contains(&q)
                });
                let avail = ui.available_size();
                ui.horizontal_top(|ui| {
                    // List.
                    ui.allocate_ui(Vec2::new(200.0, avail.y), |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("cmd_list")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                for (name, _, _, kind) in &entries {
                                    let on = self.selected.as_deref() == Some(name.as_str());
                                    let text = if kind.is_empty() {
                                        egui::RichText::new(name).monospace()
                                    } else {
                                        egui::RichText::new(format!("{name}  ({kind})")).monospace()
                                    };
                                    let r = ui.add_sized(
                                        [ui.available_width(), 20.0],
                                        egui::Button::new(text)
                                            .selected(on)
                                            .frame_when_inactive(false),
                                    );
                                    if r.clicked() {
                                        self.selected = Some(name.clone());
                                    }
                                    if r.double_clicked() {
                                        action = Some(DialogAction::Insert(format!("{name} ")));
                                    }
                                }
                            });
                    });
                    ui.separator();
                    // Details.
                    ui.vertical(|ui| {
                        let sel = self
                            .selected
                            .as_ref()
                            .and_then(|s| entries.iter().find(|e| &e.0 == s))
                            .or(entries.first());
                        let Some((name, usage, synopsis, kind)) = sel else {
                            ui.label(egui::RichText::new("No matching commands").color(TEXT_FAINT));
                            return;
                        };
                        ui.label(theme::strong(name.as_str()).size(15.0));
                        ui.add_space(2.0);
                        ui.add(
                            egui::Label::new(egui::RichText::new(synopsis).color(TEXT_WEAK)).wrap(),
                        );
                        ui.add_space(6.0);
                        ui.label(theme::section_label(if *kind == "alias" {
                            "Definition"
                        } else {
                            "Usage"
                        }));
                        egui::Frame::new()
                            .fill(theme::BG)
                            .corner_radius(egui::CornerRadius::same(3))
                            .inner_margin(egui::Margin::same(6))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(if *kind == "alias" {
                                            synopsis
                                        } else {
                                            usage
                                        })
                                        .monospace()
                                        .color(TEXT),
                                    )
                                    .wrap(),
                                );
                            });
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if widgets::small_button(ui, "Insert in command line")
                                .on_hover_text("Double-click a command does the same")
                                .clicked()
                            {
                                action = Some(DialogAction::Insert(format!("{name} ")));
                            }
                            if kind.is_empty() && widgets::small_button(ui, "Log usage").clicked() {
                                action = Some(DialogAction::Run(format!("help {name}")));
                            }
                        });
                        ui.add_space(8.0);
                        hint(
                            ui,
                            "Full syntax and examples: docs/COMMANDS.md. Atom specs: \
                             #1 models, /A chains, :10-20 residues, @CA atoms, sel the \
                             selection; combine with & | ~.",
                        );
                    });
                });
            });
        self.open = open;
        action
    }
}
