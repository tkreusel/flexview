//! Inspector: the right-hand panel with the controls for what commands can
//! do, in four tabs. The common actions of each tab come first; options
//! are in collapsible sections.
//!
//! - Display: show/hide, atom style, coloring, labels, cartoon shape,
//!   surfaces. Applies to the selection, or everything when nothing is
//!   selected (shown at the top).
//! - Look: presets, background, lighting, material, silhouettes, quality.
//!   Sliders preview while dragging and run one command on release.
//! - Arrange: superposition, tiling, rotation, model series, assemblies.
//! - Analyze: measurements, contacts/clashes/H-bonds, areas, secondary
//!   structure, PAE, simulated maps.
//!
//! Every action is a command, so it is logged and can be replayed.

use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, FontId, Sense, Stroke, Vec2};
use flexview_cmd::Session;
use flexview_core::structure::{HelixMode, XSection};
use flexview_core::{Lighting, LightingPreset, Material, MaterialPreset, ModelId, Scene};

use crate::theme::{self, ACCENT, TEXT, TEXT_FAINT, TEXT_WEAK};
use crate::widgets::{
    self, SliderEvent, Target, cmd, cmd_slider, grid_button, hint, num, prop_row, section,
    segmented,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Display,
    Look,
    Arrange,
    Analyze,
}

impl Tab {
    pub(crate) const ALL: [Tab; 4] = [Tab::Display, Tab::Look, Tab::Arrange, Tab::Analyze];
    pub fn parse(s: &str) -> Option<Tab> {
        Tab::ALL
            .into_iter()
            .find(|t| t.label().eq_ignore_ascii_case(s))
    }

    pub fn label(self) -> &'static str {
        match self {
            Tab::Display => "Display",
            Tab::Look => "Look",
            Tab::Arrange => "Arrange",
            Tab::Analyze => "Analyze",
        }
    }
}

/// Palettes offered for `color bfactor`.
const PALETTES: &[(&str, &str)] = &[
    ("alphafold", "AlphaFold pLDDT (0–100)"),
    ("esmfold", "ESMFold pLDDT (0–1)"),
    ("bluered", "Blue–red"),
    ("redblue", "Red–blue"),
    ("rainbow", "Rainbow"),
    ("cyanmaroon", "Cyan–maroon"),
    ("gray", "Gray"),
];

/// Built-in presets (`preset name`), with the words that select them.
pub(crate) const PRESETS: &[(&str, &str, &str)] = &[
    (
        "Cartoon",
        "cartoon",
        "Cartoons, ligands as sticks, ions as balls",
    ),
    ("Sticks", "sticks", "All atoms as sticks, no cartoons"),
    (
        "Spheres",
        "space-filling",
        "Space-filling atoms colored by chain",
    ),
    ("pLDDT", "plddt", "Color by pLDDT (AlphaFold palette)"),
    (
        "Journal",
        "journal figure",
        "Publication: quiet, neutral, thin outlines, soft shading",
    ),
    (
        "Illustration",
        "flat illustration",
        "Publication: flat shade bands, thick outlines, chunky ribbons (slides, posters)",
    ),
    (
        "Complex",
        "interface complex",
        "Publication: target chains (field below) as translucent surface, the rest as cartoon, interface as sticks",
    ),
    (
        "Interactive",
        "interactive",
        "Black background, silhouettes, depth cue",
    ),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Moving {
    All,
    Shown,
    Selected,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ContactKind {
    Contacts,
    Clashes,
    Hbonds,
}

impl ContactKind {
    fn command(self) -> &'static str {
        match self {
            ContactKind::Contacts => "contacts",
            ContactKind::Clashes => "clashes",
            ContactKind::Hbonds => "hbonds",
        }
    }
}

pub struct Inspector {
    pub tab: Tab,
    // Display
    custom_color: Color32,
    /// 0 atoms and cartoons, 1 atoms, 2 cartoons.
    color_target: usize,
    palette: usize,
    /// `range` for color bfactor: empty = full.
    bfactor_range: String,
    label_size: f32,
    gaussian: bool,
    resolution: f32,
    // Look
    custom_bg: Color32,
    /// Chain IDs of the target for the Complex preset ("A", "A,B").
    complex_target: String,
    user_presets: Option<(Instant, Vec<String>)>,
    // Arrange
    reference: Option<ModelId>,
    moving: Moving,
    chain_ref: String,
    chain_moving: String,
    use_ss: bool,
    prune: bool,
    cutoff: f32,
    tile_columns: u32,
    tile_spacing: f32,
    turn_angle: f32,
    move_distance: f32,
    align_match: String,
    align_to: String,
    animate: bool,
    pause_frames: u32,
    sym_model: Option<ModelId>,
    assembly: String,
    dihedral: bool,
    fold: u32,
    cells: [u32; 3],
    // Analyze
    contact_kind: ContactKind,
    /// 0 any, 1 cross, 2 both.
    restrict: usize,
    inter_model: bool,
    reveal: bool,
    select_found: bool,
    log_pairs: bool,
    probe: f32,
    select_interface: bool,
    buried_a: String,
    buried_b: String,
    molmap_resolution: f32,
    frequency: bool,
    fit_map: Option<ModelId>,
    fit_search: usize,
    cluster_spec: String,
    cluster_align: String,
    cluster_cutoff: f32,
    cluster_color: bool,
    morph_frames: usize,
    // Color by attribute
    attribute: String,
    attr_palette: usize,
    attr_range: String,
    attr_no_value_gray: bool,
}

impl Default for Inspector {
    fn default() -> Self {
        Inspector {
            tab: Tab::Display,
            custom_color: Color32::from_rgb(230, 160, 70),
            color_target: 0,
            palette: 0,
            bfactor_range: String::new(),
            label_size: 18.0,
            gaussian: false,
            resolution: 4.0,
            custom_bg: Color32::from_rgb(40, 44, 52),
            complex_target: "A".into(),
            user_presets: None,
            reference: None,
            moving: Moving::All,
            chain_ref: String::new(),
            chain_moving: String::new(),
            use_ss: true,
            prune: true,
            cutoff: 2.0,
            tile_columns: 0,
            tile_spacing: 1.3,
            turn_angle: 90.0,
            move_distance: 10.0,
            align_match: String::new(),
            align_to: String::new(),
            animate: false,
            pause_frames: 10,
            sym_model: None,
            assembly: "1".into(),
            dihedral: false,
            fold: 3,
            cells: [1, 1, 1],
            contact_kind: ContactKind::Contacts,
            restrict: 0,
            inter_model: true,
            reveal: false,
            select_found: false,
            log_pairs: false,
            probe: 1.4,
            select_interface: false,
            buried_a: "/A".into(),
            buried_b: "/B".into(),
            molmap_resolution: 6.0,
            frequency: false,
            fit_map: None,
            fit_search: 0,
            cluster_spec: String::new(),
            cluster_align: String::new(),
            cluster_cutoff: 2.0,
            cluster_color: true,
            morph_frames: 20,
            attribute: String::new(),
            attr_palette: 2,
            attr_range: String::new(),
            attr_no_value_gray: true,
        }
    }
}

impl Inspector {
    /// Draw the panel; returns commands to run. Look sliders preview by
    /// changing `session.scene.graphics` directly.
    pub fn show(&mut self, ui: &mut egui::Ui, session: &mut Session) -> Vec<String> {
        let mut out = Vec::new();
        // Sliders give way when the panel is narrow (the label column and the
        // value box stay), so the content never needs more than the panel has.
        ui.spacing_mut().slider_width = (ui.available_width() - 200.0).clamp(60.0, 120.0);
        self.tab_bar(ui);
        let mut graphics = session.scene.graphics;
        egui::ScrollArea::vertical()
            // One scroll position per tab, so switching does not carry one over.
            .id_salt(("inspector_scroll", self.tab.label()))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(4.0);
                match self.tab {
                    Tab::Display => self.display(ui, &session.scene, &mut out),
                    Tab::Look => self.look(ui, session, &mut graphics, &mut out),
                    Tab::Arrange => self.arrange(ui, &session.scene, &mut out),
                    Tab::Analyze => self.analyze(ui, &session.scene, &mut out),
                }
                ui.add_space(12.0);
            });
        session.scene.graphics = graphics;
        out
    }

    fn tab_bar(&mut self, ui: &mut egui::Ui) {
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 28.0), Sense::hover());
        let w = width / Tab::ALL.len() as f32;
        let p = ui.painter();
        p.hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            Stroke::new(1.0, theme::DIVIDER),
        );
        for (i, tab) in Tab::ALL.into_iter().enumerate() {
            let r = egui::Rect::from_min_size(
                rect.min + Vec2::new(i as f32 * w, 0.0),
                Vec2::new(w, rect.height()),
            );
            let resp = ui.interact(r, ui.scope_id().with(("tab", i)), Sense::click());
            let active = self.tab == tab;
            let color = if active {
                TEXT
            } else if resp.hovered() {
                theme::TEXT
            } else {
                TEXT_WEAK
            };
            let font = if active {
                FontId::new(12.5, theme::strong_family())
            } else {
                FontId::proportional(12.5)
            };
            ui.painter()
                .text(r.center(), Align2::CENTER_CENTER, tab.label(), font, color);
            if active {
                ui.painter().hline(
                    r.x_range().shrink(6.0),
                    r.bottom() - 1.0,
                    Stroke::new(2.0, ACCENT),
                );
            }
            if resp.clicked() {
                self.tab = tab;
            }
        }
    }

    /// "Applies to" line with a way to clear the selection.
    fn target_line(ui: &mut egui::Ui, t: &Target, out: &mut Vec<String>) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Applies to")
                    .size(12.0)
                    .color(TEXT_FAINT),
            );
            let color = if t.is_selection() {
                theme::SELECTED
            } else {
                TEXT
            };
            ui.label(egui::RichText::new(t.describe()).size(12.0).color(color))
                .on_hover_text(
                    "Actions apply to the selection, or to everything when nothing is \
                     selected. Ctrl-click in the 3D view or use the Select menu.",
                );
            if t.is_selection() {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::small_button(ui, "Clear")
                        .on_hover_text("select clear")
                        .clicked()
                    {
                        out.push("select clear".into());
                    }
                });
            }
        });
        ui.add_space(2.0);
    }

    // ---------------------------------------------------------------- Display

    fn display(&mut self, ui: &mut egui::Ui, scene: &Scene, out: &mut Vec<String>) {
        let t = Target::of(scene);
        Self::target_line(ui, &t, out);
        let s = t.spec;

        section(ui, "Show and hide", true, |ui| {
            let rows: [(&str, String, String); 7] = [
                ("Cartoon", cmd(&["cartoon", s]), cmd(&["cartoon hide", s])),
                (
                    "Atoms",
                    cmd(&["show", s, "atoms"]),
                    cmd(&["hide", s, "atoms"]),
                ),
                (
                    "Side chains",
                    cmd(&["show", &t.and("sidechain"), "atoms"]),
                    cmd(&["hide", &t.and("sidechain"), "atoms"]),
                ),
                (
                    "Ligands, ions",
                    cmd(&["show", &t.and("(ligand | ions)"), "atoms"]),
                    cmd(&["hide", &t.and("(ligand | ions)"), "atoms"]),
                ),
                (
                    "Hydrogens",
                    cmd(&["show", &t.and("H"), "atoms"]),
                    cmd(&["hide", &t.and("H"), "atoms"]),
                ),
                (
                    "Bases",
                    cmd(&["nucleotides", s, "ladder"]),
                    cmd(&["nucleotides", s, "off"]),
                ),
                ("Surface", self.surface_cmd(s), cmd(&["surface hide", s])),
            ];
            for (label, show, hide) in rows {
                prop_row(ui, label, |ui| {
                    if grid_button(ui, "Show", 2).on_hover_text(&show).clicked() {
                        out.push(show);
                    }
                    if grid_button(ui, "Hide", 2).on_hover_text(&hide).clicked() {
                        out.push(hide);
                    }
                });
            }
            prop_row(ui, "Atom style", |ui| {
                if let Some(i) = segmented(ui, &["Stick", "Ball", "Sphere"], None) {
                    let style = ["stick", "ball", "sphere"][i];
                    out.push(cmd(&["style", s, style]));
                }
            });
        });

        section(ui, "Color", true, |ui| {
            let what = ["", "atoms", "cartoons"][self.color_target];
            for row in [
                [
                    (
                        "pLDDT",
                        cmd(&["color bfactor", s, "palette alphafold", what]),
                    ),
                    ("Chain", cmd(&["color bychain", s])),
                    ("Rainbow", cmd(&["rainbow", s])),
                ],
                [
                    ("Hetero", cmd(&["color byhetero", s])),
                    ("Element", cmd(&["color byelement", s])),
                    ("Hydropathy", cmd(&["color byhydrophobicity", s, what])),
                ],
            ] {
                ui.horizontal(|ui| {
                    for (label, c) in row {
                        if grid_button(ui, label, 3).on_hover_text(&c).clicked() {
                            out.push(c);
                        }
                    }
                });
            }
            ui.add_space(4.0);
            if let Some(name) = widgets::swatch_grid(ui, 12) {
                out.push(cmd(&["color", s, name, what]));
            }
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                egui::color_picker::color_edit_button_srgba(
                    ui,
                    &mut self.custom_color,
                    egui::color_picker::Alpha::Opaque,
                );
                let c = cmd(&["color", s, &widgets::hex(self.custom_color), what]);
                if widgets::small_button(ui, "Apply color")
                    .on_hover_text(&c)
                    .clicked()
                {
                    out.push(c);
                }
                egui::ComboBox::from_id_salt("color_target")
                    .width(ui.available_width())
                    .selected_text(
                        ["Atoms + cartoons", "Atoms only", "Cartoons only"][self.color_target],
                    )
                    .show_ui(ui, |ui| {
                        for (i, l) in ["Atoms + cartoons", "Atoms only", "Cartoons only"]
                            .into_iter()
                            .enumerate()
                        {
                            ui.selectable_value(&mut self.color_target, i, l);
                        }
                    })
                    .response
                    .on_hover_text("What colors apply to");
            });
            ui.add_space(4.0);
            ui.label(theme::section_label("By B-factor / pLDDT"));
            prop_row(ui, "Palette", |ui| {
                egui::ComboBox::from_id_salt("bfactor_palette")
                    .width(ui.available_width())
                    .selected_text(PALETTES[self.palette].1)
                    .show_ui(ui, |ui| {
                        for (i, (_, l)) in PALETTES.iter().enumerate() {
                            ui.selectable_value(&mut self.palette, i, *l);
                        }
                    });
            });
            prop_row(ui, "Range", |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.bfactor_range)
                        .hint_text("full, or e.g. 50,90")
                        .desired_width(ui.available_width() - 64.0),
                );
                let range = self.bfactor_range.trim().replace(' ', "");
                let range = if range.is_empty() {
                    String::new()
                } else {
                    format!("range {range}")
                };
                let c = cmd(&[
                    "color bfactor",
                    s,
                    "palette",
                    PALETTES[self.palette].0,
                    &range,
                    what,
                ]);
                if ui
                    .add_sized([58.0, 20.0], egui::Button::new("Apply"))
                    .on_hover_text(&c)
                    .clicked()
                {
                    out.push(c);
                }
            });
        });

        section(ui, "Color by attribute", false, |ui| {
            self.attribute_section(ui, scene, &t, out);
        });

        section(ui, "Labels", false, |ui| {
            prop_row(ui, "Size", |ui| {
                ui.add(
                    egui::Slider::new(&mut self.label_size, 8.0..=48.0)
                        .fixed_decimals(0)
                        .suffix(" px"),
                );
            });
            let size = if (self.label_size - 18.0).abs() < 0.5 {
                String::new()
            } else {
                format!("size {}", self.label_size.round())
            };
            ui.horizontal(|ui| {
                for (label, c) in [
                    ("Residues", cmd(&["label", s, "residues", &size])),
                    ("Atoms", cmd(&["label", s, "atoms", &size])),
                    ("Remove", cmd(&["~label", s])),
                ] {
                    if grid_button(ui, label, 3).on_hover_text(&c).clicked() {
                        out.push(c);
                    }
                }
            });
        });

        section(ui, "Cartoon shape", false, |ui| {
            self.cartoon_shape(ui, scene, &t, out);
        });

        section(ui, "Surfaces", false, |ui| {
            prop_row(ui, "Type", |ui| {
                if let Some(i) =
                    segmented(ui, &["Molecular", "Gaussian"], Some(self.gaussian as usize))
                {
                    self.gaussian = i == 1;
                }
            });
            if self.gaussian {
                prop_row(ui, "Resolution", |ui| {
                    ui.add(
                        egui::Slider::new(&mut self.resolution, 1.0..=20.0)
                            .fixed_decimals(1)
                            .suffix(" Å"),
                    );
                });
            }
            ui.horizontal(|ui| {
                for (label, c) in [
                    ("Show", self.surface_cmd(s)),
                    ("Hide", cmd(&["surface hide", s])),
                    ("Close", cmd(&["surface close", s])),
                ] {
                    if grid_button(ui, label, 3).on_hover_text(&c).clicked() {
                        out.push(c);
                    }
                }
            });
            let current = scene
                .models()
                .iter()
                .find_map(|m| m.surface.as_ref().map(|s| s.transparency * 100.0))
                .unwrap_or(0.0);
            prop_row(ui, "Transparency", |ui| {
                if let SliderEvent::Commit(v) =
                    cmd_slider(ui, "surface_transparency", current, 0.0..=90.0, 0)
                {
                    out.push(cmd(&["transparency", s, &format!("{}", v.round())]));
                }
            });
            ui.horizontal(|ui| {
                let c = cmd(&["coulombic", s]);
                if grid_button(ui, "Electrostatics", 2)
                    .on_hover_text(format!("{c}\nColor surfaces by Coulombic potential"))
                    .clicked()
                {
                    out.push(c);
                }
                let c = cmd(&["color byhydrophobicity", s]);
                if grid_button(ui, "Hydropathy", 2).on_hover_text(&c).clicked() {
                    out.push(c);
                }
            });
        });
    }

    /// Attribute names offered for coloring: loaded residue attributes and
    /// model scores of the target's models, then built-ins.
    fn attribute_choices(scene: &Scene, t: &Target) -> Vec<(String, &'static str)> {
        let mut residue: Vec<String> = Vec::new();
        let mut model: Vec<String> = Vec::new();
        for m in scene.models() {
            if t.is_selection() && scene.selection.mask(m.id).is_none() {
                continue;
            }
            for k in m.structure.residue_attrs.keys() {
                if !residue.contains(k) {
                    residue.push(k.clone());
                }
            }
            for k in m.scores.keys() {
                if !model.contains(k) {
                    model.push(k.clone());
                }
            }
        }
        let mut out: Vec<(String, &'static str)> =
            residue.into_iter().map(|n| (n, "residue")).collect();
        out.extend(model.into_iter().map(|n| (n, "model")));
        for b in ["bfactor", "kdHydrophobicity", "occupancy", "number"] {
            out.push((b.to_string(), "built-in"));
        }
        for b in ["plddt", "rmsd", "residues"] {
            out.push((b.to_string(), "model, built-in"));
        }
        out
    }

    fn attribute_section(
        &mut self,
        ui: &mut egui::Ui,
        scene: &Scene,
        t: &Target,
        out: &mut Vec<String>,
    ) {
        let choices = Self::attribute_choices(scene, t);
        if !choices.iter().any(|c| c.0 == self.attribute) {
            self.attribute = choices.first().map(|c| c.0.clone()).unwrap_or_default();
        }
        prop_row(ui, "Attribute", |ui| {
            let kind = choices
                .iter()
                .find(|c| c.0 == self.attribute)
                .map_or("", |c| c.1);
            egui::ComboBox::from_id_salt("attr_name")
                .width(ui.available_width())
                .selected_text(format!("{}  ({kind})", self.attribute))
                .show_ui(ui, |ui| {
                    for (name, kind) in &choices {
                        ui.selectable_value(
                            &mut self.attribute,
                            name.clone(),
                            format!("{name}  ({kind})"),
                        );
                    }
                });
        });
        prop_row(ui, "Palette", |ui| {
            egui::ComboBox::from_id_salt("attr_palette")
                .width(ui.available_width())
                .selected_text(PALETTES[self.attr_palette].1)
                .show_ui(ui, |ui| {
                    for (i, (_, l)) in PALETTES.iter().enumerate() {
                        ui.selectable_value(&mut self.attr_palette, i, *l);
                    }
                });
        });
        prop_row(ui, "Range", |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.attr_range)
                    .hint_text("full, or e.g. 0,1")
                    .desired_width(ui.available_width()),
            );
        });
        ui.checkbox(&mut self.attr_no_value_gray, "Gray where there is no value");
        let range = self.attr_range.trim().replace(' ', "");
        let range = if range.is_empty() {
            String::new()
        } else {
            format!("range {range}")
        };
        let c = cmd(&[
            "color byattribute",
            &self.attribute,
            t.spec,
            "palette",
            PALETTES[self.attr_palette].0,
            &range,
            if self.attr_no_value_gray {
                "noValueColor gray"
            } else {
                ""
            },
        ]);
        ui.horizontal(|ui| {
            if grid_button(ui, "Color", 2).on_hover_text(&c).clicked() && !self.attribute.is_empty()
            {
                out.push(c.clone());
            }
            if grid_button(ui, "Load file…", 2)
                .on_hover_text(
                    "Residue attributes or model scores from .csv/.tsv, Rosetta .sc, \
                     ChimeraX .defattr, .npz or confidence .json (defattr)",
                )
                .clicked()
            {
                if let Some(c) = load_attributes_dialog(t.spec) {
                    out.push(c);
                }
            }
        });
        if widgets::small_button(ui, "Read confidence scores next to models")
            .on_hover_text(
                "scores: iptm, ptm, ranking_score … from AlphaFold 3 / Server, Boltz and \
                 ColabFold files next to each model",
            )
            .clicked()
        {
            out.push(cmd(&["scores", t.spec]));
        }
        ui.add_space(4.0);
        ui.label(theme::section_label("Color key"));
        match &scene.color_key {
            None => hint(
                ui,
                "Appears after coloring with a palette (pLDDT, attribute).",
            ),
            Some(k) => {
                ui.horizontal(|ui| {
                    let mut shown = k.shown;
                    if ui.checkbox(&mut shown, "Show key").changed() {
                        out.push(if shown { "key" } else { "~key" }.into());
                    }
                    let positions = [
                        ("Bottom right", "bottomRight"),
                        ("Bottom left", "bottomLeft"),
                        ("Top right", "topRight"),
                        ("Top left", "topLeft"),
                    ];
                    let current = positions
                        .iter()
                        .find(|p| p.1 == k.position.name())
                        .map_or("", |p| p.0);
                    egui::ComboBox::from_id_salt("key_position")
                        .width(ui.available_width())
                        .selected_text(current)
                        .show_ui(ui, |ui| {
                            for (label, name) in positions {
                                if ui
                                    .selectable_label(name == k.position.name(), label)
                                    .clicked()
                                {
                                    out.push(format!("key position {name}"));
                                }
                            }
                        });
                });
                prop_row(ui, "Title", |ui| {
                    let id = ui.make_persistent_id("key_title");
                    let mut text: String = ui
                        .data(|d| d.get_temp(id))
                        .unwrap_or_else(|| k.title.clone());
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut text).desired_width(ui.available_width()),
                    );
                    if r.changed() {
                        ui.data_mut(|d| d.insert_temp(id, text.clone()));
                    }
                    if r.lost_focus() {
                        ui.data_mut(|d| d.remove::<String>(id));
                        if text != k.title {
                            out.push(format!("key title \"{}\"", text.replace('"', "'")));
                        }
                    }
                });
            }
        }
    }

    fn surface_cmd(&self, s: &str) -> String {
        if self.gaussian {
            cmd(&[
                "surface",
                s,
                &format!("resolution {}", num(self.resolution)),
            ])
        } else {
            cmd(&["surface", s])
        }
    }

    fn cartoon_shape(
        &mut self,
        ui: &mut egui::Ui,
        scene: &Scene,
        t: &Target,
        out: &mut Vec<String>,
    ) {
        // Current values: the first structure of the target.
        let style = scene
            .models()
            .iter()
            .find(|m| {
                m.volume.is_none() && (!t.is_selection() || scene.selection.mask(m.id).is_some())
            })
            .map(|m| m.structure.display.ribbon_style)
            .unwrap_or_default();
        let helix = t.and("helix");
        let strand = t.and("strand");
        let coil = t.and("coil");
        prop_row(ui, "Helices", |ui| {
            let cur = Some((style.helix_mode == HelixMode::Tube) as usize);
            if let Some(i) = segmented(ui, &["Ribbon", "Tube"], cur) {
                let mode = ["default", "tube"][i];
                out.push(cmd(&["cartoon style", t.spec, "modeHelix", mode]));
            }
        });
        let xs = |x: XSection| match x {
            XSection::Oval => 0,
            XSection::Rectangle => 1,
            XSection::Barbell => 2,
        };
        for (label, spec, cur) in [
            ("Helix shape", &helix, style.helix.xsection),
            ("Strand shape", &strand, style.strand.xsection),
        ] {
            prop_row(ui, label, |ui| {
                if let Some(i) = segmented(ui, &["Oval", "Flat", "Barbell"], Some(xs(cur))) {
                    let x = ["oval", "rectangle", "barbell"][i];
                    out.push(cmd(&["cartoon style", spec, "xsection", x]));
                }
            });
        }
        for (label, id, spec, value, range) in [
            (
                "Helix width",
                "helix_w",
                &helix,
                style.helix.width,
                0.4..=4.0,
            ),
            (
                "Strand width",
                "strand_w",
                &strand,
                style.strand.width,
                0.4..=4.0,
            ),
            (
                "Thickness",
                "ss_thick",
                &t.and("(helix | strand)"),
                style.helix.thickness,
                0.1..=1.5,
            ),
            ("Coil", "coil_thick", &coil, style.coil.thickness, 0.1..=2.0),
        ] {
            prop_row(ui, label, |ui| {
                if let SliderEvent::Commit(v) = cmd_slider(ui, id, value, range, 2) {
                    let key = if id.ends_with("_w") {
                        "width"
                    } else {
                        "thickness"
                    };
                    out.push(cmd(&["cartoon style", spec, key, &num(v)]));
                }
            });
        }
        ui.horizontal(|ui| {
            let mut arrows = style.strand.arrow;
            if ui.checkbox(&mut arrows, "Strand arrows").changed() {
                out.push(cmd(&[
                    "cartoon style",
                    &strand,
                    "arrows",
                    &arrows.to_string(),
                ]));
            }
            let mut harrows = style.helix.arrow;
            if ui.checkbox(&mut harrows, "Helix arrows").changed() {
                out.push(cmd(&[
                    "cartoon style",
                    &helix,
                    "arrowsHelix",
                    &harrows.to_string(),
                ]));
            }
        });
        if widgets::small_button(ui, "Reset to defaults").clicked() {
            out.push(format!(
                "{}; {}; {}; {}",
                cmd(&[
                    "cartoon style",
                    &helix,
                    "width 2 thickness 0.4 xsection oval modeHelix default arrowsHelix false"
                ]),
                cmd(&[
                    "cartoon style",
                    &strand,
                    "width 2 thickness 0.5 xsection rectangle arrows true arrowScale 1.7"
                ]),
                cmd(&["cartoon style", &coil, "thickness 0.5"]),
                cmd(&[
                    "cartoon style",
                    &t.and("nucleic"),
                    "width 1.8 thickness 0.5 xsection rectangle"
                ]),
            ));
        }
    }

    // ------------------------------------------------------------------- Look

    fn user_presets(&mut self, session: &Session) -> Vec<String> {
        let stale = self
            .user_presets
            .as_ref()
            .is_none_or(|(t, _)| t.elapsed() > Duration::from_secs(3));
        if stale {
            let mut names: Vec<String> = std::fs::read_dir(session.config_dir.join("presets"))
                .into_iter()
                .flatten()
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cxc")))
                .filter_map(|p| Some(p.file_stem()?.to_string_lossy().to_string()))
                .collect();
            names.sort();
            self.user_presets = Some((Instant::now(), names));
        }
        self.user_presets
            .as_ref()
            .map(|(_, n)| n.clone())
            .unwrap_or_default()
    }

    fn look(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        g: &mut flexview_core::Graphics,
        out: &mut Vec<String>,
    ) {
        let user = self.user_presets(session);
        section(ui, "Presets", true, |ui| {
            for row in PRESETS.chunks(3) {
                ui.horizontal(|ui| {
                    for (label, name, tip) in row {
                        if grid_button(ui, label, 3)
                            .on_hover_text(format!("{tip}\npreset {name}"))
                            .clicked()
                        {
                            if *name == "interface complex" {
                                let t = self.complex_target.trim();
                                let t = if t.is_empty() { "A" } else { t };
                                out.push(format!("preset {name} target {t}"));
                            } else {
                                out.push(format!("preset {name}"));
                            }
                        }
                    }
                });
            }
            ui.horizontal(|ui| {
                ui.label("Complex target chains");
                ui.add(
                    egui::TextEdit::singleline(&mut self.complex_target)
                        .desired_width(52.0)
                        .hint_text("A,B"),
                )
                .on_hover_text(
                    "Chain IDs of the target for the Complex preset, separated by commas                      (the other chains are the binder)",
                );
            });
            if !user.is_empty() {
                ui.label(theme::section_label("Your presets (~/.flexview/presets)"));
                for row in user.chunks(3) {
                    ui.horizontal(|ui| {
                        for name in row {
                            if grid_button(ui, name, 3).clicked() {
                                out.push(format!("preset {name}"));
                            }
                        }
                    });
                }
            }
        });

        section(ui, "Background", true, |ui| {
            ui.horizontal(|ui| {
                for (name, color) in [
                    ("black", Color32::BLACK),
                    ("gray", Color32::from_gray(128)),
                    ("white", Color32::WHITE),
                ] {
                    let current = theme::color32(g.background) == color;
                    let r = widgets::selectable_chip(ui, color, 20.0, current);
                    if r.on_hover_text(format!("set bgColor {name}")).clicked() {
                        out.push(format!("set bgColor {name}"));
                    }
                }
                ui.add_space(8.0);
                egui::color_picker::color_edit_button_srgba(
                    ui,
                    &mut self.custom_bg,
                    egui::color_picker::Alpha::Opaque,
                );
                let c = format!("set bgColor {}", widgets::hex(self.custom_bg));
                if widgets::small_button(ui, "Apply")
                    .on_hover_text(&c)
                    .clicked()
                {
                    out.push(c);
                }
            });
        });

        section(ui, "Lighting", true, |ui| {
            let presets = [
                ("Default", LightingPreset::Default),
                ("Full", LightingPreset::Full),
                ("Soft", LightingPreset::Soft),
                ("Simple", LightingPreset::Simple),
                ("Flat", LightingPreset::Flat),
                ("Toon", LightingPreset::Toon),
            ];
            let current = presets.iter().position(|(_, p)| {
                let mut l = Lighting::preset(*p);
                l.depth_cue = g.lighting.depth_cue;
                l == g.lighting
            });
            for (row, base) in [(&presets[..3], 0usize), (&presets[3..], 3)] {
                let labels: Vec<&str> = row.iter().map(|(l, _)| *l).collect();
                let cur = current.and_then(|c| c.checked_sub(base)).filter(|c| *c < 3);
                if let Some(i) = segmented(ui, &labels, cur) {
                    out.push(format!("lighting {}", labels[i].to_lowercase()));
                }
            }
            ui.add_space(2.0);
            let l = &mut g.lighting;
            for (label, id, value, range, key) in [
                ("Key light", "key", l.key_intensity, 0.0..=2.0, "intensity"),
                (
                    "Fill light",
                    "fill",
                    l.fill_intensity,
                    0.0..=1.5,
                    "fillIntensity",
                ),
                (
                    "Ambient",
                    "ambient",
                    l.ambient_intensity,
                    0.0..=2.0,
                    "ambientIntensity",
                ),
            ] {
                prop_row(ui, label, |ui| match cmd_slider(ui, id, value, range, 2) {
                    SliderEvent::Preview(v) => match id {
                        "key" => l.key_intensity = v,
                        "fill" => l.fill_intensity = v,
                        _ => l.ambient_intensity = v,
                    },
                    SliderEvent::Commit(v) => out.push(format!("lighting {key} {}", num(v))),
                    SliderEvent::None => {}
                });
            }
            prop_row(ui, "Shade bands", |ui| {
                match cmd_slider(ui, "bands", l.toon_bands as f32, 0.0..=8.0, 0) {
                    SliderEvent::Preview(v) => l.toon_bands = v.round() as u32,
                    SliderEvent::Commit(v) => {
                        out.push(format!("lighting bands {}", v.round() as u32))
                    }
                    SliderEvent::None => {}
                }
            });
            hint(
                ui,
                "Shade bands: 0 = smooth; 2–8 flat bands as in banded SVG export.",
            );
            ui.horizontal_wrapped(|ui| {
                let mut ao = l.ambient_occlusion;
                if ui
                    .checkbox(&mut ao, "Ambient occlusion")
                    .on_hover_text("lighting multiShadow 64 / 0")
                    .changed()
                {
                    out.push(format!("lighting multiShadow {}", if ao { 64 } else { 0 }));
                }
                let mut shadows = l.shadows;
                if ui.checkbox(&mut shadows, "Shadows").changed() {
                    out.push(format!("lighting shadows {shadows}"));
                }
                let mut cue = l.depth_cue;
                if ui.checkbox(&mut cue, "Depth cue").changed() {
                    out.push(format!("lighting depthCue {cue}"));
                }
            });
        });

        section(ui, "Material", false, |ui| {
            let presets = [
                ("Matte", MaterialPreset::Default, "default"),
                ("Dull", MaterialPreset::Dull, "dull"),
                ("Shiny", MaterialPreset::Shiny, "shiny"),
            ];
            let cur = presets
                .iter()
                .position(|(_, p, _)| g.material == Material::preset(*p));
            if let Some(i) = segmented(ui, &["Matte", "Dull", "Shiny"], cur) {
                out.push(format!("material {}", presets[i].2));
            }
            let m = &mut g.material;
            prop_row(ui, "Specular", |ui| {
                match cmd_slider(ui, "specular", m.specular, 0.0..=1.0, 2) {
                    SliderEvent::Preview(v) => m.specular = v,
                    SliderEvent::Commit(v) => out.push(format!("material specular {}", num(v))),
                    SliderEvent::None => {}
                }
            });
            prop_row(ui, "Exponent", |ui| {
                match cmd_slider(ui, "exponent", m.exponent, 1.0..=100.0, 0) {
                    SliderEvent::Preview(v) => m.exponent = v,
                    SliderEvent::Commit(v) => out.push(format!("material exponent {}", num(v))),
                    SliderEvent::None => {}
                }
            });
        });

        section(ui, "Silhouettes", false, |ui| {
            ui.horizontal(|ui| {
                let mut on = g.silhouettes;
                if ui.checkbox(&mut on, "Outline edges").changed() {
                    out.push(format!("graphics silhouettes {on}"));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut c = theme::color32(g.silhouette_color);
                    if egui::color_picker::color_edit_button_srgba(
                        ui,
                        &mut c,
                        egui::color_picker::Alpha::Opaque,
                    )
                    .on_hover_text("Silhouette color")
                    .changed()
                    {
                        // The picker changes continuously: preview, and log
                        // the color once the popup closes (next frames).
                        g.silhouette_color = [c.r(), c.g(), c.b(), 255];
                        ui.data_mut(|d| d.insert_temp(egui::Id::unique("sil_color_dirty"), true));
                    }
                });
            });
            let dirty: bool = ui
                .data(|d| d.get_temp(egui::Id::unique("sil_color_dirty")))
                .unwrap_or(false);
            if dirty && !egui::Popup::is_any_open(ui.ctx()) {
                ui.data_mut(|d| d.remove::<bool>(egui::Id::unique("sil_color_dirty")));
                out.push(format!(
                    "graphics silhouettes color {}",
                    widgets::hex(theme::color32(g.silhouette_color))
                ));
            }
            prop_row(ui, "Width", |ui| {
                match cmd_slider(ui, "sil_width", g.silhouette_width, 0.5..=6.0, 1) {
                    SliderEvent::Preview(v) => g.silhouette_width = v,
                    SliderEvent::Commit(v) => {
                        out.push(format!("graphics silhouettes width {}", num(v)))
                    }
                    SliderEvent::None => {}
                }
            });
            prop_row(ui, "Depth jump", |ui| {
                match cmd_slider(ui, "sil_jump", g.silhouette_depth_jump, 0.005..=0.2, 3) {
                    SliderEvent::Preview(v) => g.silhouette_depth_jump = v,
                    SliderEvent::Commit(v) => {
                        out.push(format!("graphics silhouettes depthJump {}", num(v)))
                    }
                    SliderEvent::None => {}
                }
            });
        });

        section(ui, "Quality and speed", false, |ui| {
            let q = &mut g.quality;
            let mut msaa = q.antialias > 1;
            if ui.checkbox(&mut msaa, "Antialiasing (4× MSAA)").changed() {
                out.push(format!(
                    "graphics quality antialias {}",
                    if msaa { 4 } else { 1 }
                ));
            }
            prop_row(ui, "Render scale", |ui| {
                match cmd_slider(ui, "render_scale", q.render_scale, 0.25..=1.0, 2) {
                    SliderEvent::Preview(v) => q.render_scale = v,
                    SliderEvent::Commit(v) => {
                        out.push(format!("graphics quality renderScale {}", num(v)))
                    }
                    SliderEvent::None => {}
                }
            });
            let mut auto = q.ribbon_divisions.is_none();
            if ui
                .checkbox(&mut auto, "Cartoon detail follows zoom")
                .changed()
            {
                out.push(if auto {
                    "graphics quality ribbonDivisions auto".into()
                } else {
                    "graphics quality ribbonDivisions 10".into()
                });
            }
            if let Some(n) = q.ribbon_divisions {
                prop_row(ui, "Divisions", |ui| {
                    if let SliderEvent::Commit(v) =
                        cmd_slider(ui, "ribbon_div", n as f32, 2.0..=20.0, 0)
                    {
                        out.push(format!(
                            "graphics quality ribbonDivisions {}",
                            v.round() as u32
                        ));
                    }
                });
            }
            hint(
                ui,
                "On integrated GPUs, turn off antialiasing or lower the render scale \
                 for large scenes.",
            );
        });
    }

    // ---------------------------------------------------------------- Arrange

    fn arrange(&mut self, ui: &mut egui::Ui, scene: &Scene, out: &mut Vec<String>) {
        let structures: Vec<(ModelId, String)> = scene
            .models()
            .iter()
            .filter(|m| m.volume.is_none())
            .map(|m| (m.id, m.structure.name.clone()))
            .collect();
        if structures.is_empty() {
            hint(ui, "Open structures to superpose, tile or rotate them.");
            return;
        }
        let name_of = |id: ModelId| {
            structures
                .iter()
                .find(|(i, _)| *i == id)
                .map_or(String::new(), |(_, n)| format!("{id} {n}"))
        };

        section(ui, "Superpose (matchmaker)", true, |ui| {
            if self.reference.is_none_or(|r| scene.get(r).is_none()) {
                self.reference = Some(structures[0].0);
            }
            let reference = self.reference.unwrap();
            prop_row(ui, "Reference", |ui| {
                egui::ComboBox::from_id_salt("mm_reference")
                    .width(ui.available_width())
                    .selected_text(name_of(reference))
                    .show_ui(ui, |ui| {
                        for (id, name) in &structures {
                            ui.selectable_value(
                                &mut self.reference,
                                Some(*id),
                                format!("{id} {name}"),
                            );
                        }
                    });
            });
            prop_row(ui, "Move", |ui| {
                let cur = [Moving::All, Moving::Shown, Moving::Selected]
                    .iter()
                    .position(|m| *m == self.moving);
                if let Some(i) = segmented(ui, &["All others", "Shown", "Selected"], cur) {
                    self.moving = [Moving::All, Moving::Shown, Moving::Selected][i];
                }
            });
            prop_row(ui, "Chains", |ui| {
                let w = (ui.available_width() - 30.0) / 2.0;
                ui.add(
                    egui::TextEdit::singleline(&mut self.chain_moving)
                        .hint_text("moving, e.g. B")
                        .desired_width(w),
                );
                ui.label(egui::RichText::new("to").color(TEXT_FAINT));
                ui.add(
                    egui::TextEdit::singleline(&mut self.chain_ref)
                        .hint_text("reference")
                        .desired_width(w),
                );
            });
            ui.checkbox(&mut self.use_ss, "Score secondary structure (30%)");
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.prune, "Prune pairs beyond");
                ui.add_enabled(
                    self.prune,
                    egui::DragValue::new(&mut self.cutoff)
                        .range(0.5..=10.0)
                        .speed(0.05)
                        .suffix(" Å"),
                );
            });
            let moving = match self.moving {
                Moving::All => "all".to_string(),
                Moving::Shown => scene
                    .models()
                    .iter()
                    .filter(|m| m.shown && m.volume.is_none() && m.id != reference)
                    .map(|m| m.id.to_string())
                    .collect::<Vec<_>>()
                    .join(" "),
                Moving::Selected => "sel".to_string(),
            };
            let chain = |spec: String, c: &str| {
                let c = c.trim().trim_start_matches('/');
                if c.is_empty() {
                    spec
                } else if spec.contains(' ') {
                    format!("({spec}) & /{c}")
                } else if spec.starts_with('#') {
                    format!("{spec}/{c}")
                } else {
                    format!("{spec} & /{c}")
                }
            };
            let mut options = String::new();
            if !self.use_ss {
                options.push_str(" ssFraction false");
            }
            if !self.prune {
                options.push_str(" cutoffDistance none");
            } else if (self.cutoff - 2.0).abs() > 1e-3 {
                options.push_str(&format!(" cutoffDistance {}", num(self.cutoff)));
            }
            let enabled = !moving.is_empty()
                && (self.moving != Moving::Selected || !scene.selection.is_empty());
            let c = format!(
                "matchmaker {} to {}{options}",
                chain(moving, &self.chain_moving),
                chain(reference.to_string(), &self.chain_ref)
            );
            ui.add_space(2.0);
            if ui
                .add_enabled(
                    enabled,
                    egui::Button::new("Superpose").min_size(Vec2::new(ui.available_width(), 24.0)),
                )
                .on_hover_text(&c)
                .clicked()
            {
                out.push(c);
            }
        });

        section(ui, "Tile", true, |ui| {
            prop_row(ui, "Columns", |ui| {
                ui.add(
                    egui::DragValue::new(&mut self.tile_columns)
                        .range(0..=50)
                        .custom_formatter(|v, _| {
                            if v == 0.0 {
                                "auto".into()
                            } else {
                                format!("{v}")
                            }
                        }),
                );
            });
            prop_row(ui, "Spacing", |ui| {
                ui.add(
                    egui::Slider::new(&mut self.tile_spacing, 0.8..=3.0)
                        .fixed_decimals(1)
                        .suffix("×"),
                );
            });
            let mut c = "tile".to_string();
            if self.tile_columns > 0 {
                c.push_str(&format!(" columns {}", self.tile_columns));
            }
            if (self.tile_spacing - 1.3).abs() > 0.01 {
                c.push_str(&format!(" spacingFactor {}", num(self.tile_spacing)));
            }
            ui.horizontal(|ui| {
                if grid_button(ui, "Tile", 2).on_hover_text(&c).clicked() {
                    out.push(c.clone());
                }
                if ui
                    .add_enabled(
                        scene.tiling.is_some(),
                        egui::Button::new("Untile").min_size(Vec2::new(ui.available_width(), 22.0)),
                    )
                    .on_hover_text("tile off: back to the positions before tiling")
                    .clicked()
                {
                    out.push("tile off".into());
                }
            });
        });

        section(ui, "Align atom pairs", false, |ui| {
            hint(
                ui,
                "Superpose atoms paired in order (counts must match), e.g. the CA atoms \
                 of a motif onto another copy.",
            );
            prop_row(ui, "Move", |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.align_match)
                        .hint_text("#2:10-20@CA")
                        .desired_width(ui.available_width()),
                );
            });
            prop_row(ui, "Onto", |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.align_to)
                        .hint_text("#1:30-40@CA")
                        .desired_width(ui.available_width()),
                );
            });
            let c = format!(
                "align {} toAtoms {}",
                self.align_match.trim(),
                self.align_to.trim()
            );
            let ok = !self.align_match.trim().is_empty() && !self.align_to.trim().is_empty();
            if ui
                .add_enabled(
                    ok,
                    egui::Button::new("Align").min_size(Vec2::new(ui.available_width(), 22.0)),
                )
                .on_hover_text(&c)
                .clicked()
            {
                out.push(c);
            }
        });

        section(ui, "Rotate and move", false, |ui| {
            prop_row(ui, "Angle", |ui| {
                ui.add(
                    egui::DragValue::new(&mut self.turn_angle)
                        .range(1.0..=360.0)
                        .speed(1.0)
                        .suffix("°"),
                );
                ui.checkbox(&mut self.animate, "Animate");
            });
            let turn = |axis: &str, sign: f32| {
                let a = self.turn_angle * sign;
                if self.animate {
                    format!("turn {axis} {} 30", num(a / 30.0))
                } else {
                    format!("turn {axis} {}", num(a))
                }
            };
            for axis in ["x", "y", "z"] {
                prop_row(ui, &format!("About {}", axis.to_uppercase()), |ui| {
                    for (label, sign) in [("−", -1.0), ("+", 1.0)] {
                        let c = turn(axis, sign);
                        if grid_button(ui, label, 2).on_hover_text(&c).clicked() {
                            out.push(c);
                        }
                    }
                });
            }
            prop_row(ui, "Distance", |ui| {
                ui.add(
                    egui::DragValue::new(&mut self.move_distance)
                        .range(0.5..=500.0)
                        .speed(0.5)
                        .suffix(" Å"),
                );
            });
            for axis in ["x", "y", "z"] {
                prop_row(ui, &format!("Along {}", axis.to_uppercase()), |ui| {
                    for (label, sign) in [("−", -1.0), ("+", 1.0)] {
                        let c = format!("move {axis} {}", num(self.move_distance * sign));
                        if grid_button(ui, label, 2).on_hover_text(&c).clicked() {
                            out.push(c);
                        }
                    }
                });
            }
            let spinning = !scene.motions.is_empty();
            ui.horizontal(|ui| {
                if grid_button(ui, if spinning { "Stop" } else { "Spin" }, 3)
                    .on_hover_text(if spinning { "stop" } else { "roll" })
                    .clicked()
                {
                    out.push(if spinning { "stop" } else { "roll" }.into());
                }
                if grid_button(ui, "Fit view", 3)
                    .on_hover_text("view")
                    .clicked()
                {
                    out.push("view".into());
                }
                if grid_button(ui, "Reset", 3)
                    .on_hover_text("Stop motion and look down the z axis again (stop; view orient)")
                    .clicked()
                {
                    out.push("stop; view orient".into());
                }
            });
        });

        section(ui, "Model series", scene.series.is_some(), |ui| {
            if scene.series.is_some()
                && ui
                    .add(
                        egui::Button::new("Leave series, show all again (Esc)")
                            .min_size(Vec2::new(ui.available_width(), 22.0)),
                    )
                    .on_hover_text("mseries off: show the models shown before the series")
                    .clicked()
            {
                out.push("mseries off".into());
            }
            ui.horizontal(|ui| {
                if grid_button(ui, "Previous", 3)
                    .on_hover_text("mseries previous (PageUp)")
                    .clicked()
                {
                    out.push("mseries previous".into());
                }
                if grid_button(ui, "Next", 3)
                    .on_hover_text("mseries next (PageDown)")
                    .clicked()
                {
                    out.push("mseries next".into());
                }
                let c = if self.pause_frames == 10 {
                    "mseries".to_string()
                } else {
                    format!("mseries pauseFrames {}", self.pause_frames)
                };
                if grid_button(ui, "Play", 3).on_hover_text(&c).clicked() {
                    out.push(c);
                }
            });
            prop_row(ui, "Frames each", |ui| {
                ui.add(egui::DragValue::new(&mut self.pause_frames).range(1..=600));
            });
        });

        section(ui, "Morph", false, |ui| {
            prop_row(ui, "Frames", |ui| {
                ui.add(egui::DragValue::new(&mut self.morph_frames).range(2..=200));
            });
            let shown: Vec<ModelId> = scene
                .models()
                .iter()
                .filter(|m| m.shown && m.volume.is_none())
                .map(|m| m.id)
                .collect();
            let selected: Vec<ModelId> = scene
                .selection
                .models()
                .into_iter()
                .filter(|id| scene.get(*id).is_some_and(|m| m.volume.is_none()))
                .collect();
            ui.horizontal(|ui| {
                for (label, ids) in [("Morph shown", &shown), ("Morph selected", &selected)] {
                    let c = format!(
                        "morph {} frames {}",
                        flexview_cmd::id_list(ids),
                        self.morph_frames
                    );
                    let r = ui
                        .add_enabled_ui(ids.len() >= 2, |ui| grid_button(ui, label, 2))
                        .inner;
                    if r.on_hover_text(&c)
                        .on_disabled_hover_text("Needs at least 2 structures")
                        .clicked()
                    {
                        out.push(c);
                    }
                }
            });
            hint(
                ui,
                "Frames between conformations, in model order, played as a model series \
                 (Esc leaves it). Superpose the models first.",
            );
        });

        section(ui, "Assemblies and symmetry", false, |ui| {
            if self.sym_model.is_none_or(|r| scene.get(r).is_none()) {
                self.sym_model = Some(structures[0].0);
            }
            let id = self.sym_model.unwrap();
            prop_row(ui, "Model", |ui| {
                egui::ComboBox::from_id_salt("sym_model")
                    .width(ui.available_width())
                    .selected_text(name_of(id))
                    .show_ui(ui, |ui| {
                        for (i, name) in &structures {
                            ui.selectable_value(
                                &mut self.sym_model,
                                Some(*i),
                                format!("{i} {name}"),
                            );
                        }
                    });
            });
            prop_row(ui, "Assembly", |ui| {
                ui.add(egui::TextEdit::singleline(&mut self.assembly).desired_width(40.0));
                let c = format!("sym {id} assembly {}", self.assembly.trim());
                if widgets::small_button(ui, "Build")
                    .on_hover_text(&c)
                    .clicked()
                {
                    out.push(c);
                }
                if widgets::small_button(ui, "List")
                    .on_hover_text(format!("sym {id}: list the file's assemblies"))
                    .clicked()
                {
                    out.push(format!("sym {id}"));
                }
            });
            prop_row(ui, "Point group", |ui| {
                ui.spacing_mut().item_spacing.x = 1.0;
                for (label, d) in [("C", false), ("D", true)] {
                    if ui
                        .add(egui::Button::new(label).selected(self.dihedral == d))
                        .clicked()
                    {
                        self.dihedral = d;
                    }
                }
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add(egui::DragValue::new(&mut self.fold).range(2..=60));
                let c = format!(
                    "sym {id} {}{}",
                    if self.dihedral { "D" } else { "C" },
                    self.fold
                );
                if widgets::small_button(ui, "Build")
                    .on_hover_text(format!("{c}\nAbout the z axis through the origin"))
                    .clicked()
                {
                    out.push(c);
                }
            });
            prop_row(ui, "Unit cells", |ui| {
                for v in &mut self.cells {
                    ui.add(egui::DragValue::new(v).range(1..=4));
                }
                let c = if self.cells == [1, 1, 1] {
                    format!("unitcell {id}")
                } else {
                    format!(
                        "unitcell {id} cells {},{},{}",
                        self.cells[0], self.cells[1], self.cells[2]
                    )
                };
                if widgets::small_button(ui, "Fill")
                    .on_hover_text(&c)
                    .clicked()
                {
                    out.push(c);
                }
            });
        });
    }

    // ---------------------------------------------------------------- Analyze

    /// Residues with a selected atom, counted up to `limit` + 1 (0 when many atoms
    /// are selected: nothing to measure then).
    fn selected_residues(scene: &Scene, limit: usize) -> usize {
        if scene.selection.atom_count() > 2000 {
            return 0;
        }
        let mut n = 0;
        for (id, mask) in scene.selection.iter() {
            let Some(m) = scene.get(id) else { continue };
            let res = &m.structure.atoms.residue;
            let mut last = u32::MAX;
            for (i, &on) in mask.iter().enumerate() {
                if on && res[i] != last {
                    last = res[i];
                    n += 1;
                    if n > limit {
                        return n;
                    }
                }
            }
        }
        n
    }

    fn analyze(&mut self, ui: &mut egui::Ui, scene: &Scene, out: &mut Vec<String>) {
        let t = Target::of(scene);
        Self::target_line(ui, &t, out);
        let s = t.spec;

        section(ui, "Measure", true, |ui| {
            hint(
                ui,
                "Ctrl-click atoms (show them first) or residues on the cartoon in the 3D \
                 view (Ctrl-Shift-click adds), then measure; residues are measured \
                 between their CA atoms.",
            );
            let residues = Self::selected_residues(scene, 12);
            ui.horizontal(|ui| {
                for (label, n, word) in [
                    ("Distance", 2, "distance"),
                    ("Angle", 3, "angle"),
                    ("Torsion", 4, "torsion"),
                ] {
                    let gap = ui.spacing().item_spacing.x;
                    let w = (ui.available_width() - 2.0 * gap) / 3.0;
                    // N atoms, or N residues (picked on the cartoon), which are
                    // measured between their CA atoms.
                    let by_atoms = t.atoms == n;
                    let by_residues = !by_atoms && residues == n;
                    let r = ui
                        .add_enabled(
                            by_atoms || by_residues,
                            egui::Button::new(label).min_size(Vec2::new(w.max(40.0), 22.0)),
                        )
                        .on_hover_text(if by_residues {
                            format!("select sel & @CA; {word} sel")
                        } else {
                            format!("{word} sel")
                        })
                        .on_disabled_hover_text(format!(
                            "Select exactly {n} atoms, or {n} residues on the cartoon"
                        ));
                    if r.clicked() {
                        if by_residues {
                            out.push(format!("select sel & @CA; {word} sel"));
                        } else {
                            out.push(format!("{word} sel"));
                        }
                    }
                }
            });
            if widgets::small_button(ui, "Remove distances")
                .on_hover_text("~distance")
                .clicked()
            {
                out.push("~distance".into());
            }
        });

        section(ui, "Contacts, clashes, H-bonds", true, |ui| {
            let kinds = [
                ContactKind::Contacts,
                ContactKind::Clashes,
                ContactKind::Hbonds,
            ];
            let cur = kinds.iter().position(|k| *k == self.contact_kind);
            if let Some(i) = segmented(ui, &["Contacts", "Clashes", "H-bonds"], cur) {
                self.contact_kind = kinds[i];
            }
            prop_row(ui, "Pairs", |ui| {
                egui::ComboBox::from_id_salt("contacts_restrict")
                    .width(ui.available_width())
                    .selected_text(
                        ["Any", "Target to the rest", "Within the target"][self.restrict],
                    )
                    .show_ui(ui, |ui| {
                        for (i, l) in ["Any", "Target to the rest", "Within the target"]
                            .into_iter()
                            .enumerate()
                        {
                            ui.selectable_value(&mut self.restrict, i, l);
                        }
                    });
            });
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.inter_model, "Between models");
                ui.checkbox(&mut self.reveal, "Show atoms");
                ui.checkbox(&mut self.select_found, "Select");
                ui.checkbox(&mut self.log_pairs, "List");
                ui.checkbox(&mut self.frequency, "Frequency over models")
                    .on_hover_text(
                        "Per residue position, the fraction of the models (complexes) in \n                         contact, as a residue attribute to color by; no lines",
                    );
            });
            let word = self.contact_kind.command();
            let mut c = cmd(&[word, s]);
            match self.restrict {
                1 => c.push_str(" restrict cross"),
                2 => c.push_str(" restrict both"),
                _ => {}
            }
            if !self.inter_model {
                c.push_str(" interModel false");
            }
            for (on, key) in [
                (self.reveal, "reveal"),
                (self.select_found, "select"),
                (self.log_pairs, "log"),
                (self.frequency, "frequency"),
            ] {
                if on {
                    c.push_str(&format!(" {key} true"));
                }
            }
            ui.horizontal(|ui| {
                if grid_button(ui, "Find", 2).on_hover_text(&c).clicked() {
                    out.push(c.clone());
                }
                let rm = format!("~{word}");
                if grid_button(ui, "Remove lines", 2)
                    .on_hover_text(&rm)
                    .clicked()
                {
                    out.push(rm);
                }
            });
        });

        section(ui, "Surface area", false, |ui| {
            prop_row(ui, "Probe radius", |ui| {
                ui.add(
                    egui::DragValue::new(&mut self.probe)
                        .range(0.5..=5.0)
                        .speed(0.05)
                        .suffix(" Å"),
                );
            });
            let probe = if (self.probe - 1.4).abs() < 1e-3 {
                String::new()
            } else {
                format!("probeRadius {}", num(self.probe))
            };
            let c = cmd(&["measure sasa", s, &probe]);
            if ui
                .add(
                    egui::Button::new("Solvent accessible area")
                        .min_size(Vec2::new(ui.available_width(), 22.0)),
                )
                .on_hover_text(&c)
                .clicked()
            {
                out.push(c);
            }
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.select_interface, "Select residues");
                let mut c = cmd(&["interfaces", s, &probe]);
                if self.select_interface {
                    c.push_str(" select true");
                }
                if ui
                    .add(
                        egui::Button::new("Chain interfaces")
                            .min_size(Vec2::new(ui.available_width(), 22.0)),
                    )
                    .on_hover_text(&c)
                    .clicked()
                {
                    out.push(c);
                }
            });
            ui.label(theme::section_label("Buried area between two sets"));
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 80.0) / 2.0;
                ui.add(egui::TextEdit::singleline(&mut self.buried_a).desired_width(w));
                ui.label(egui::RichText::new("and").color(TEXT_FAINT));
                ui.add(egui::TextEdit::singleline(&mut self.buried_b).desired_width(w));
                let c = cmd(&[
                    "measure buriedarea",
                    self.buried_a.trim(),
                    "withAtoms2",
                    self.buried_b.trim(),
                    &probe,
                ]);
                let ok = !self.buried_a.trim().is_empty() && !self.buried_b.trim().is_empty();
                if ui
                    .add_enabled(ok, egui::Button::new("Go"))
                    .on_hover_text(&c)
                    .clicked()
                {
                    out.push(c);
                }
            });
            hint(ui, "Atom specs, e.g. /A and /B, or #1 and #2.");
        });

        section(ui, "Secondary structure", false, |ui| {
            let c = cmd(&["dssp", s, "report true"]);
            if ui
                .add(
                    egui::Button::new("Recompute (DSSP)")
                        .min_size(Vec2::new(ui.available_width(), 22.0)),
                )
                .on_hover_text(&c)
                .clicked()
            {
                out.push(c);
            }
        });

        section(ui, "Predicted aligned error", false, |ui| {
            hint(
                ui,
                "Loading PAE also scores multi-chain models: ipae (mean inter-chain PAE), \n                 ipae_min, ipsae, iplddt (interface pLDDT).",
            );
            if widgets::small_button(ui, "Plot ipsae against iplddt")
                .on_hover_text("plot ipsae iplddt")
                .clicked()
            {
                out.push("plot ipsae iplddt".into());
            }
            let spec = if s.is_empty() { "all" } else { s };
            ui.horizontal(|ui| {
                for (label, c) in [
                    ("Plot", format!("alphafold pae {spec}")),
                    (
                        "Color domains",
                        format!("alphafold pae {spec} colorDomains true"),
                    ),
                ] {
                    if grid_button(ui, label, 2).on_hover_text(&c).clicked() {
                        out.push(c);
                    }
                }
            });
            hint(
                ui,
                "Reads the PAE JSON found next to each model file (AlphaFold, ColabFold, \
                 AF3). Other files: right-click a model ▸ Predicted error ▸ Load PAE file.",
            );
        });

        section(ui, "Maps", false, |ui| {
            prop_row(ui, "Resolution", |ui| {
                ui.add(
                    egui::Slider::new(&mut self.molmap_resolution, 1.0..=20.0)
                        .fixed_decimals(1)
                        .suffix(" Å"),
                );
            });
            let spec = if s.is_empty() { "protein" } else { s };
            let c = format!("molmap {spec} {}", num(self.molmap_resolution));
            ui.horizontal(|ui| {
                if grid_button(ui, "Simulate map", 3)
                    .on_hover_text(&c)
                    .clicked()
                {
                    out.push(c);
                }
                if grid_button(ui, "Map stats", 3)
                    .on_hover_text("measure mapstats")
                    .clicked()
                {
                    out.push("measure mapstats".into());
                }
                if grid_button(ui, "Volume viewer", 3)
                    .on_hover_text("ui tool show volume")
                    .clicked()
                {
                    out.push("ui tool show volume".into());
                }
            });
        });

        section(ui, "Fit into map", false, |ui| {
            let maps: Vec<(ModelId, String)> = scene
                .models()
                .iter()
                .filter(|m| m.volume.is_some())
                .map(|m| (m.id, m.structure.name.clone()))
                .collect();
            if maps.is_empty() {
                hint(ui, "Open a map (.mrc, EMDB) or simulate one (Maps above).");
                return;
            }
            if self
                .fit_map
                .is_none_or(|id| !maps.iter().any(|m| m.0 == id))
            {
                self.fit_map = Some(maps[0].0);
            }
            let map = self.fit_map.expect("set");
            prop_row(ui, "Map", |ui| {
                let name = maps
                    .iter()
                    .find(|m| m.0 == map)
                    .map_or("", |m| m.1.as_str());
                egui::ComboBox::from_id_salt("fit_map")
                    .width(ui.available_width())
                    .selected_text(format!("{map} {name}"))
                    .show_ui(ui, |ui| {
                        for (id, name) in &maps {
                            ui.selectable_value(
                                &mut self.fit_map,
                                Some(*id),
                                format!("{id} {name}"),
                            );
                        }
                    });
            });
            prop_row(ui, "Search", |ui| {
                ui.add(
                    egui::DragValue::new(&mut self.fit_search)
                        .range(0..=500)
                        .custom_formatter(|v, _| {
                            if v == 0.0 {
                                "local only".into()
                            } else {
                                format!("{v} placements")
                            }
                        }),
                );
            });
            // The selection, else the shown structures.
            let spec = if t.is_selection() {
                "sel".to_string()
            } else {
                let ids: Vec<ModelId> = scene
                    .models()
                    .iter()
                    .filter(|m| m.shown && m.volume.is_none())
                    .map(|m| m.id)
                    .collect();
                flexview_cmd::id_list(&ids)
            };
            let mut c = format!("fitmap {spec} inMap {map}");
            if self.fit_search > 0 {
                c.push_str(&format!(" search {}", self.fit_search));
            }
            if ui
                .add_enabled(
                    !spec.is_empty(),
                    egui::Button::new(if t.is_selection() {
                        "Fit selection"
                    } else {
                        "Fit shown structures"
                    })
                    .min_size(Vec2::new(ui.available_width(), 22.0)),
                )
                .on_hover_text(&c)
                .clicked()
            {
                out.push(c);
            }
            hint(
                ui,
                "Rigid fit maximizing the map value at the atoms. A search tries random \
                 placements over the contoured map.",
            );
        });

        section(ui, "Cluster by structure", false, |ui| {
            prop_row(ui, "Atoms", |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.cluster_spec)
                        .hint_text("all structures, or e.g. /B")
                        .desired_width(ui.available_width()),
                );
            });
            prop_row(ui, "Superpose on", |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.cluster_align)
                        .hint_text("same atoms, or e.g. /A")
                        .desired_width(ui.available_width()),
                );
            });
            prop_row(ui, "RMSD cutoff", |ui| {
                ui.add(
                    egui::DragValue::new(&mut self.cluster_cutoff)
                        .range(0.1..=20.0)
                        .speed(0.05)
                        .suffix(" Å"),
                );
                ui.checkbox(&mut self.cluster_color, "Color");
            });
            hint(
                ui,
                "Binder poses: atoms /B, superpose on /A (the target). Residues are \
                 paired by position, or by sequence alignment when lengths differ.",
            );
            let mut c = cmd(&["cluster", self.cluster_spec.trim()]);
            if (self.cluster_cutoff - 2.0).abs() > 1e-3 {
                c.push_str(&format!(" cutoff {}", num(self.cluster_cutoff)));
            }
            if !self.cluster_align.trim().is_empty() {
                c.push_str(&format!(" alignOn {}", self.cluster_align.trim()));
            }
            if self.cluster_color {
                c.push_str(" color true");
            }
            ui.horizontal(|ui| {
                if grid_button(ui, "Cluster", 3).on_hover_text(&c).clicked() {
                    out.push(c.clone());
                }
                let clustered = scene
                    .models()
                    .iter()
                    .any(|m| m.scores.contains_key("cluster"));
                ui.add_enabled_ui(clustered, |ui| {
                    if grid_button(ui, "Centers only", 3)
                        .on_hover_text("Show one model per cluster")
                        .clicked()
                    {
                        out.push("hide models; show ##cluster_center=1 models; view".into());
                    }
                    if grid_button(ui, "Plot", 3)
                        .on_hover_text("plot cluster cluster_rmsd")
                        .clicked()
                    {
                        out.push("plot cluster cluster_rmsd".into());
                    }
                });
            });
        });
    }
}

/// File dialog for `defattr`: residue attributes or model scores.
pub fn load_attributes_dialog(spec: &str) -> Option<String> {
    let path = rfd::FileDialog::new()
        .add_filter(
            "Attributes and scores",
            &["csv", "tsv", "tab", "sc", "txt", "defattr", "npz", "json"],
        )
        .pick_file()?;
    Some(cmd(&["defattr", &crate::widgets::quoted(&path), spec]))
}
