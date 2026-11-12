//! Look of the UI: a neutral graphite theme in the manner of desktop
//! design tools. Compact metrics, small radii, the platform's UI font where
//! it can be found, and one restrained accent for focus and selection, so
//! attention stays on the 3D view.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow,
    Stroke, TextStyle, Vec2,
};

pub const ACCENT: Color32 = Color32::from_rgb(78, 140, 230);
pub const ACCENT_DIM: Color32 = Color32::from_rgb(41, 63, 99);
/// Behind the panels; wells (log, inputs).
pub const BG: Color32 = Color32::from_rgb(28, 29, 32);
/// Panels.
pub const PANEL: Color32 = Color32::from_rgb(37, 38, 41);
/// Buttons and other raised controls.
pub const RAISED: Color32 = Color32::from_rgb(50, 52, 56);
pub const HOVER: Color32 = Color32::from_rgb(60, 62, 67);
/// Lines between panels and around controls.
pub const BORDER: Color32 = Color32::from_rgb(22, 23, 25);
/// Lines inside panels (between sections).
pub const DIVIDER: Color32 = Color32::from_rgb(50, 51, 55);
pub const TEXT: Color32 = Color32::from_rgb(222, 223, 226);
pub const TEXT_WEAK: Color32 = Color32::from_rgb(160, 162, 168);
pub const TEXT_FAINT: Color32 = Color32::from_rgb(112, 114, 121);
pub const WARN: Color32 = Color32::from_rgb(232, 178, 72);
pub const ERROR: Color32 = Color32::from_rgb(235, 100, 96);
/// The selection outline color of the 3D view (green, as ChimeraX).
pub const SELECTED: Color32 = Color32::from_rgb(86, 186, 102);

/// Font family for emphasized text (semibold when the platform has it).
pub fn strong_family() -> FontFamily {
    FontFamily::Name("strong".into())
}

/// Use the platform UI font (Segoe UI / Consolas on Windows, DejaVu on
/// Linux); egui's own fonts stay as fallbacks for symbols, and are used
/// alone on macOS.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let dirs: Vec<std::path::PathBuf> = if cfg!(windows) {
        let root = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
        vec![std::path::Path::new(&root).join("Fonts")]
    } else {
        vec![
            "/usr/share/fonts/truetype/dejavu".into(),
            "/usr/share/fonts/TTF".into(),
        ]
    };
    let load = |names: &[&str]| {
        names.iter().find_map(|n| {
            dirs.iter()
                .find_map(|d| std::fs::read(d.join(n)).ok())
                .map(|bytes| (n.to_string(), bytes))
        })
    };
    let mut add = |family: FontFamily, names: &[&str]| -> bool {
        let Some((name, bytes)) = load(names) else {
            return false;
        };
        fonts
            .font_data
            .insert(name.clone(), FontData::from_owned(bytes).into());
        fonts.families.entry(family).or_default().insert(0, name);
        true
    };
    add(FontFamily::Proportional, &["segoeui.ttf", "DejaVuSans.ttf"]);
    add(
        FontFamily::Monospace,
        &["consola.ttf", "CascadiaMono.ttf", "DejaVuSansMono.ttf"],
    );
    // Semibold for headings; falls back to the regular face.
    let strong_found = add(strong_family(), &["seguisb.ttf", "DejaVuSans-Bold.ttf"]);
    let proportional = fonts.families[&FontFamily::Proportional].clone();
    let strong = fonts.families.entry(strong_family()).or_default();
    if !strong_found {
        strong.clear();
    }
    strong.extend(proportional);
    ctx.set_fonts(fonts);
}

pub fn apply(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        style.text_styles = [
            (
                TextStyle::Small,
                FontId::new(11.0, FontFamily::Proportional),
            ),
            (TextStyle::Body, FontId::new(13.0, FontFamily::Proportional)),
            (
                TextStyle::Button,
                FontId::new(13.0, FontFamily::Proportional),
            ),
            (TextStyle::Heading, FontId::new(15.0, strong_family())),
            (
                TextStyle::Monospace,
                FontId::new(12.5, FontFamily::Monospace),
            ),
        ]
        .into();

        let s = &mut style.spacing;
        s.item_spacing = Vec2::new(6.0, 4.0);
        s.button_padding = Vec2::new(8.0, 3.0);
        s.interact_size = Vec2::new(36.0, 22.0);
        s.icon_width = 13.0;
        s.icon_width_inner = 7.0;
        s.slider_width = 120.0;
        s.combo_width = 120.0;
        s.menu_margin = Margin::same(4);
        s.window_margin = Margin::same(8);
        s.indent = 14.0;

        let v = &mut style.visuals;
        v.dark_mode = true;
        v.panel_fill = PANEL;
        v.window_fill = PANEL;
        v.extreme_bg_color = BG;
        v.faint_bg_color = Color32::from_rgb(41, 42, 46);
        v.code_bg_color = RAISED;
        v.text_edit_bg_color = Some(BG);
        v.window_stroke = Stroke::new(1.0, BORDER);
        v.window_corner_radius = CornerRadius::same(6);
        v.menu_corner_radius = CornerRadius::same(5);
        v.window_shadow = Shadow {
            offset: [0, 4],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(120),
        };
        v.popup_shadow = Shadow {
            offset: [0, 3],
            blur: 12,
            spread: 0,
            color: Color32::from_black_alpha(110),
        };
        v.selection.bg_fill = ACCENT_DIM;
        v.selection.stroke = Stroke::new(1.0, ACCENT);
        v.hyperlink_color = ACCENT;
        v.warn_fg_color = WARN;
        v.error_fg_color = ERROR;
        v.override_text_color = None;
        v.striped = true;
        v.slider_trailing_fill = true;
        v.handle_shape = egui::style::HandleShape::Rect { aspect_ratio: 0.5 };
        v.collapsing_header_frame = false;

        let radius = CornerRadius::same(3);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = PANEL;
        w.noninteractive.weak_bg_fill = PANEL;
        w.noninteractive.bg_stroke = Stroke::new(1.0, DIVIDER);
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        w.noninteractive.corner_radius = radius;

        w.inactive.bg_fill = RAISED;
        w.inactive.weak_bg_fill = RAISED;
        w.inactive.bg_stroke = Stroke::new(1.0, BORDER);
        w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        w.inactive.corner_radius = radius;

        w.hovered.bg_fill = HOVER;
        w.hovered.weak_bg_fill = HOVER;
        w.hovered.bg_stroke = Stroke::new(1.0, BORDER);
        w.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        w.hovered.corner_radius = radius;
        w.hovered.expansion = 0.0;

        w.active.bg_fill = ACCENT_DIM;
        w.active.weak_bg_fill = ACCENT_DIM;
        w.active.bg_stroke = Stroke::new(1.0, ACCENT);
        w.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        w.active.corner_radius = radius;
        w.active.expansion = 0.0;

        w.open.bg_fill = HOVER;
        w.open.weak_bg_fill = HOVER;
        w.open.bg_stroke = Stroke::new(1.0, BORDER);
        w.open.fg_stroke = Stroke::new(1.0, TEXT);
        w.open.corner_radius = radius;
    });
}

/// Small caption above a group of controls or menu items.
pub fn section_label(text: &str) -> egui::RichText {
    egui::RichText::new(text).size(11.0).color(TEXT_FAINT)
}

/// Semibold text for panel titles and section headers.
pub fn strong(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into())
        .family(strong_family())
        .size(12.5)
        .color(TEXT)
}

pub fn color32(c: flexview_core::Rgba) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}
