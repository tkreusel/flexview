//! Window layout kept between runs in `~/.flexview/ui-dock.json`: which
//! regions are open and how big, the side bar view, the panel tab, the
//! project folder and what is expanded in it, the inspector tab, and the
//! model table's view and score columns. Written when it changes (at most
//! once a second) and on exit; a missing or unreadable file gives the
//! defaults.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub sidebar_open: bool,
    /// `explorer` or `models`.
    pub sidebar_view: String,
    pub sidebar_width: f32,
    pub show_inspector: bool,
    pub inspector_width: f32,
    pub inspector_tab: String,
    pub panel_open: bool,
    /// `terminal` or `sequence`.
    pub panel_tab: String,
    pub panel_height: f32,
    pub show_sequence: bool,
    pub table_view: bool,
    pub score_columns: Vec<String>,
    pub project_dir: Option<String>,
    pub recent: Vec<String>,
    pub expanded: Vec<String>,
    pub show_all_files: bool,
    /// The classic (legacy) arrangement: toolbar on top, models list left,
    /// inspector right, log below, no activity bar or viewer tabs.
    pub classic: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Layout {
            sidebar_open: true,
            sidebar_view: "explorer".into(),
            sidebar_width: 260.0,
            show_inspector: true,
            inspector_width: 300.0,
            inspector_tab: "Display".into(),
            panel_open: true,
            panel_tab: "terminal".into(),
            panel_height: 220.0,
            show_sequence: false,
            table_view: false,
            score_columns: Vec::new(),
            project_dir: None,
            recent: Vec::new(),
            expanded: Vec::new(),
            show_all_files: false,
            classic: false,
        }
    }
}

fn path(config_dir: &Path) -> PathBuf {
    config_dir.join("ui-dock.json")
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(str::to_string))
        .collect()
}

impl Layout {
    pub fn load(config_dir: &Path) -> Layout {
        let d = Layout::default();
        let Some(v) = std::fs::read_to_string(path(config_dir))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            return d;
        };
        let flag = |k: &str, def: bool| v[k].as_bool().unwrap_or(def);
        // Sizes outside the regions' ranges (a broken file) are clamped
        // by the regions themselves.
        let size = |k: &str, def: f32| {
            v[k].as_f64()
                .map(|x| x as f32)
                .filter(|x| x.is_finite() && *x > 0.0)
                .unwrap_or(def)
        };
        let one_of = |k: &str, allowed: &[&str], def: &str| {
            v[k].as_str()
                .filter(|s| allowed.contains(s))
                .unwrap_or(def)
                .to_string()
        };
        Layout {
            sidebar_open: flag("sidebar_open", d.sidebar_open),
            sidebar_view: one_of("sidebar_view", &["explorer", "models"], &d.sidebar_view),
            sidebar_width: size("sidebar_width", d.sidebar_width),
            show_inspector: flag("show_inspector", d.show_inspector),
            inspector_width: size("inspector_width", d.inspector_width),
            inspector_tab: v["inspector_tab"]
                .as_str()
                .unwrap_or(&d.inspector_tab)
                .to_string(),
            panel_open: flag("panel_open", d.panel_open),
            panel_tab: one_of("panel_tab", &["terminal", "sequence"], &d.panel_tab),
            panel_height: size("panel_height", d.panel_height),
            show_sequence: flag("show_sequence", d.show_sequence),
            table_view: flag("table_view", d.table_view),
            score_columns: strings(&v["score_columns"]),
            project_dir: v["project_dir"].as_str().map(str::to_string),
            recent: strings(&v["recent"]),
            expanded: strings(&v["expanded"]),
            show_all_files: flag("show_all_files", d.show_all_files),
            classic: flag("classic", d.classic),
        }
    }

    pub fn to_json(&self) -> String {
        json!({
            "sidebar_open": self.sidebar_open,
            "sidebar_view": self.sidebar_view,
            // Whole points: sub-pixel jitter is not a change.
            "sidebar_width": self.sidebar_width.round(),
            "show_inspector": self.show_inspector,
            "inspector_width": self.inspector_width.round(),
            "inspector_tab": self.inspector_tab,
            "panel_open": self.panel_open,
            "panel_tab": self.panel_tab,
            "panel_height": self.panel_height.round(),
            "show_sequence": self.show_sequence,
            "table_view": self.table_view,
            "score_columns": self.score_columns,
            "project_dir": self.project_dir,
            "recent": self.recent,
            "expanded": self.expanded,
            "show_all_files": self.show_all_files,
            "classic": self.classic,
        })
        .to_string()
    }

    /// Write the file (errors are ignored: the layout is a convenience).
    pub fn save(&self, config_dir: &Path) {
        let _ = std::fs::create_dir_all(config_dir);
        let _ = std::fs::write(path(config_dir), self.to_json());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_defaults() {
        let dir = std::env::temp_dir().join(format!("fv_layout_{}", std::process::id()));
        assert_eq!(Layout::load(&dir), Layout::default());
        let l = Layout {
            sidebar_open: false,
            sidebar_view: "models".into(),
            panel_tab: "sequence".into(),
            inspector_tab: "Look".into(),
            table_view: true,
            score_columns: vec!["iptm".into()],
            sidebar_width: 333.0,
            project_dir: Some("C:\\designs\\run 1".into()),
            recent: vec!["C:\\a".into(), "C:\\b".into()],
            expanded: vec!["C:\\designs\\run 1\\sub".into()],
            show_all_files: true,
            classic: true,
            ..Layout::default()
        };
        l.save(&dir);
        assert_eq!(Layout::load(&dir), l);
        std::fs::write(dir.join("ui-dock.json"), "not json").unwrap();
        assert_eq!(Layout::load(&dir), Layout::default());
        // Unknown view names fall back instead of breaking the window.
        std::fs::write(
            dir.join("ui-dock.json"),
            r#"{"sidebar_view":"nope","panel_tab":"plot","sidebar_width":-5}"#,
        )
        .unwrap();
        let l = Layout::load(&dir);
        assert_eq!(l.sidebar_view, "explorer");
        assert_eq!(l.panel_tab, "terminal");
        assert_eq!(l.sidebar_width, 260.0);
        std::fs::remove_dir_all(&dir).ok();
    }
}
