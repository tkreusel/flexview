//! Window layout kept between runs in `~/.flexview/ui.json`: which panels
//! are open, their sizes, the inspector tab, and the model table's view
//! and score columns. Written when it changes (at most once a second) and
//! on exit; a missing or unreadable file gives the defaults.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub show_models: bool,
    pub show_log: bool,
    pub show_sequence: bool,
    pub show_inspector: bool,
    pub inspector_tab: String,
    pub table_view: bool,
    pub score_columns: Vec<String>,
    pub models_width: f32,
    pub inspector_width: f32,
    pub log_height: f32,
    pub sequence_height: f32,
}

impl Default for Layout {
    fn default() -> Self {
        Layout {
            show_models: true,
            show_log: true,
            show_sequence: false,
            show_inspector: true,
            inspector_tab: "Display".into(),
            table_view: false,
            score_columns: Vec::new(),
            models_width: 270.0,
            inspector_width: 290.0,
            log_height: 190.0,
            sequence_height: 130.0,
        }
    }
}

fn path(config_dir: &Path) -> PathBuf {
    config_dir.join("ui.json")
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
        // Sizes outside the panels' ranges (a broken file) are clamped
        // by the panels themselves.
        let size = |k: &str, def: f32| {
            v[k].as_f64()
                .map(|x| x as f32)
                .filter(|x| x.is_finite() && *x > 0.0)
                .unwrap_or(def)
        };
        Layout {
            show_models: flag("show_models", d.show_models),
            show_log: flag("show_log", d.show_log),
            show_sequence: flag("show_sequence", d.show_sequence),
            show_inspector: flag("show_inspector", d.show_inspector),
            inspector_tab: v["inspector_tab"]
                .as_str()
                .unwrap_or(&d.inspector_tab)
                .to_string(),
            table_view: flag("table_view", d.table_view),
            score_columns: v["score_columns"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect(),
            models_width: size("models_width", d.models_width),
            inspector_width: size("inspector_width", d.inspector_width),
            log_height: size("log_height", d.log_height),
            sequence_height: size("sequence_height", d.sequence_height),
        }
    }

    pub fn to_json(&self) -> String {
        json!({
            "show_models": self.show_models,
            "show_log": self.show_log,
            "show_sequence": self.show_sequence,
            "show_inspector": self.show_inspector,
            "inspector_tab": self.inspector_tab,
            "table_view": self.table_view,
            "score_columns": self.score_columns,
            // Whole points: sub-pixel jitter is not a change.
            "models_width": self.models_width.round(),
            "inspector_width": self.inspector_width.round(),
            "log_height": self.log_height.round(),
            "sequence_height": self.sequence_height.round(),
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
            show_log: false,
            inspector_tab: "Look".into(),
            table_view: true,
            score_columns: vec!["iptm".into()],
            models_width: 333.0,
            ..Layout::default()
        };
        l.save(&dir);
        assert_eq!(Layout::load(&dir), l);
        std::fs::write(dir.join("ui.json"), "not json").unwrap();
        assert_eq!(Layout::load(&dir), Layout::default());
        std::fs::remove_dir_all(&dir).ok();
    }
}
