//! Command-line history kept across runs in `<config>/history.txt`
//! (`~/.flexview`), one command per line, as ChimeraX does.

use std::io::Write;
use std::path::{Path, PathBuf};

/// Commands loaded at startup (Up arrow reaches this far back).
const KEEP: usize = 1000;

fn file(config_dir: &Path) -> PathBuf {
    config_dir.join("history.txt")
}

/// The last `KEEP` commands. Rewrites the file when it has grown to twice
/// that, so it stays small.
pub fn load(config_dir: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(file(config_dir)) else {
        return Vec::new();
    };
    let lines: Vec<String> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect();
    let start = lines.len().saturating_sub(KEEP);
    let kept = lines[start..].to_vec();
    if lines.len() >= 2 * KEEP {
        let _ = std::fs::write(file(config_dir), kept.join("\n") + "\n");
    }
    kept
}

/// Add one command (best effort: history is a convenience).
pub fn append(config_dir: &Path, command: &str) {
    let line = command.replace(['\r', '\n'], " ");
    let _ = std::fs::create_dir_all(config_dir);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file(config_dir))
    {
        let _ = writeln!(f, "{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_load_and_trim() {
        let dir = std::env::temp_dir().join(format!("flexview-history-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(load(&dir).is_empty());
        append(&dir, "open 1abc");
        append(&dir, "color red\nview");
        assert_eq!(load(&dir), vec!["open 1abc", "color red view"]);
        for i in 0..2 * KEEP {
            append(&dir, &format!("turn y {i}"));
        }
        let h = load(&dir);
        assert_eq!(h.len(), KEEP);
        assert_eq!(h.last().unwrap(), &format!("turn y {}", 2 * KEEP - 1));
        // The file was trimmed to what is kept.
        let lines = std::fs::read_to_string(file(&dir)).unwrap().lines().count();
        assert_eq!(lines, KEEP);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
