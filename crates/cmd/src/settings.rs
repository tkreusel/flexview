//! Preferences kept across runs in `<config>/settings.json` (`set imageDir`).

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    /// Relative image paths in `save` (PNG, SVG) are relative to this.
    pub image_dir: Option<PathBuf>,
}

fn file(config_dir: &Path) -> PathBuf {
    config_dir.join("settings.json")
}

pub fn load(config_dir: &Path) -> Settings {
    let Ok(text) = std::fs::read_to_string(file(config_dir)) else {
        return Settings::default();
    };
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    Settings {
        image_dir: v["imageDir"].as_str().map(PathBuf::from),
    }
}

/// Write the settings, keeping keys this version does not know.
pub fn store(config_dir: &Path, settings: &Settings) -> std::io::Result<()> {
    let mut v: Value = std::fs::read_to_string(file(config_dir))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    v["imageDir"] = match &settings.image_dir {
        Some(d) => json!(d.to_string_lossy()),
        None => Value::Null,
    };
    std::fs::create_dir_all(config_dir)?;
    let text = serde_json::to_string_pretty(&v).map_err(std::io::Error::other)?;
    std::fs::write(file(config_dir), text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_keeps_unknown_keys() {
        let dir = std::env::temp_dir().join(format!("flexview-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load(&dir), Settings::default());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(file(&dir), r#"{"future": 1}"#).unwrap();
        let s = Settings {
            image_dir: Some(PathBuf::from("C:/pictures")),
        };
        store(&dir, &s).unwrap();
        assert_eq!(load(&dir), s);
        let text = std::fs::read_to_string(file(&dir)).unwrap();
        assert!(text.contains("future"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
