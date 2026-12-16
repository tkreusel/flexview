//! alias, preset: user-defined commands and display presets.

use crate::args::Args;
use crate::{CmdError, Session};

/// Handle a whole `alias …` line (the definition keeps its semicolons, as
/// in ChimeraX): `alias name wordlist`, `alias name` (show), `alias list`,
/// `alias delete name|all`.
pub fn alias_line(s: &mut Session, text: &str) -> Result<(), CmdError> {
    let rest = text.trim_start()["alias".len()..].trim();
    let (first, definition) = match rest.split_once(char::is_whitespace) {
        Some((f, d)) => (f, d.trim()),
        None => (rest, ""),
    };
    match first {
        "" | "list" => {
            if s.aliases.is_empty() {
                s.log.info("No aliases defined");
            } else {
                let lines: Vec<String> = s
                    .aliases
                    .iter()
                    .map(|(name, def)| format!("{name}: {def}"))
                    .collect();
                s.log.info(lines.join("\n"));
            }
            Ok(())
        }
        "delete" => match definition {
            "" => Err(CmdError::Usage(
                "alias delete needs a name or all\nUsage: alias delete name|all".into(),
            )),
            "all" => {
                s.aliases.clear();
                Ok(())
            }
            name => s
                .aliases
                .remove(name)
                .map(|_| ())
                .ok_or_else(|| CmdError::Failed(format!("no alias named \"{name}\""))),
        },
        name if definition.is_empty() => {
            let def = s
                .aliases
                .get(name)
                .ok_or_else(|| CmdError::Failed(format!("no alias named \"{name}\"")))?;
            let line = format!("{name}: {def}");
            s.log.info(line);
            Ok(())
        }
        name => {
            if !name
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '-' || c == '~')
            {
                return Err(CmdError::Usage(format!("bad alias name \"{name}\"")));
            }
            s.aliases.insert(name.to_string(), definition.to_string());
            Ok(())
        }
    }
}

/// Substitute `$1`…`$9` and `$*` (all arguments). A section `$[ … $]` is
/// kept only if every `$n` in it was given.
pub fn expand_alias(def: &str, args: &[String]) -> Result<String, CmdError> {
    let mut out = String::new();
    let mut rest = def;
    while let Some(start) = rest.find("$[") {
        out.push_str(&substitute(&rest[..start], args, true)?);
        let after = &rest[start + 2..];
        let end = after
            .find("$]")
            .ok_or_else(|| CmdError::Failed("alias has \"$[\" without \"$]\"".into()))?;
        let section = &after[..end];
        if let Ok(text) = substitute(section, args, false) {
            out.push_str(&text);
        }
        rest = &after[end + 2..];
    }
    out.push_str(&substitute(rest, args, true)?);
    Ok(out)
}

/// `$n` / `$*` replacement; a missing `$n` is an error (`required`) or
/// makes the whole piece fail (optional sections).
fn substitute(text: &str, args: &[String], required: bool) -> Result<String, CmdError> {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '$' {
            out.push(c);
            continue;
        }
        match chars.peek().copied() {
            Some('*') => {
                chars.next();
                out.push_str(&args.join(" "));
            }
            Some(d) if d.is_ascii_digit() && d != '0' => {
                chars.next();
                let i = d as usize - '1' as usize;
                match args.get(i) {
                    Some(a) => out.push_str(a),
                    None if required => {
                        return Err(CmdError::Usage(format!(
                            "alias needs at least {} argument{}",
                            i + 1,
                            if i == 0 { "" } else { "s" }
                        )));
                    }
                    None => return Err(CmdError::Failed(String::new())),
                }
            }
            _ => out.push('$'),
        }
    }
    Ok(out)
}

/// Built-in presets (names as in ChimeraX where one exists).
const PRESETS: &[(&str, &str)] = &[
    (
        "cartoon",
        "hide atoms; cartoon; show ligand | ions; style ligand stick; style ions ball",
    ),
    ("sticks", "~cartoon; show; hide solvent; style stick"),
    (
        "space-filling",
        "~cartoon; show; hide solvent; style sphere; color bychain",
    ),
    (
        // Quiet and neutral for multi-panel journal figures: thin dark
        // outlines, soft shading, no depth fade, ligands as sticks.
        "journal figure",
        "~surface; hide atoms; cartoon; show ligand | ions; style ligand stick; style ions ball;          cartoon style width 2.4 thickness 0.5; set bgColor white; lighting default;          lighting depthCue false; material dull; graphics silhouettes true width 1.5          color #1c1c1c; color bychain; color byhetero ligand | ions",
    ),
    (
        // Bold and graphic for slides and posters: flat shade bands, thick
        // black outlines, chunky ribbons.
        "flat illustration",
        "~surface; hide atoms; cartoon; show ligand | ions; style ligand stick; style ions ball;          cartoon style width 3 thickness 0.9; set bgColor white; lighting toon; lighting multiShadow 0; lighting depthCue false; material dull; graphics silhouettes true width 3          color black; color bychain; color byhetero ligand | ions",
    ),
    (
        // The binder-design figure: chain A (the target) as a pale
        // translucent surface with a tinted footprint where the other chains
        // sit, those chains as bold cartoons with their contact side chains
        // as sticks, shadows for depth.
        "interface complex",
        "~surface; hide atoms; cartoon; hide solvent; cartoon style width 2.6 thickness 0.6;          set bgColor white; lighting default; lighting shadows true; lighting depthCue false;          material default; graphics silhouettes true width 1.5 color #202020;          color bychain; color /$T #d9dce2; color ~/$T #ee5a8a;          color /$T & (~/$T :<4.5) #86a0d6; surface /$T transparency 0.55;          show ~/$T & (/$T :<4.5) & sidechain atoms; style stick; color byhetero;          show ligand | ions; hide solvent; style ions ball",
    ),
    (
        "interactive",
        "set bgColor black; graphics silhouettes true; lighting depthCue true",
    ),
    ("plddt", "color bfactor palette alphafold"),
];

/// User presets: `<config>/presets/<name>.cxc`.
fn user_presets(s: &Session) -> Vec<(String, std::path::PathBuf)> {
    let Ok(dir) = std::fs::read_dir(s.config_dir.join("presets")) else {
        return Vec::new();
    };
    let mut out: Vec<(String, std::path::PathBuf)> = dir
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cxc")))
        .filter_map(|p| Some((p.file_stem()?.to_string_lossy().to_string(), p)))
        .collect();
    out.sort();
    out
}

/// `preset name` (case-insensitive; a unique part of the name is enough),
/// `preset list`. User presets in `~/.flexview/presets/*.cxc` come first.
pub fn preset(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let mut words = a.rest();
    // `target A,B`: chains of the target in presets that have one (`$T`).
    let mut target = "A".to_string();
    if let Some(i) = words.iter().position(|w| w.eq_ignore_ascii_case("target")) {
        let value = words.get(i + 1).cloned().ok_or_else(|| {
            CmdError::Usage("target needs chain IDs, e.g. preset complex target A,B".into())
        })?;
        if value.is_empty() || !value.chars().all(|c| c.is_ascii_alphanumeric() || c == ',') {
            return Err(CmdError::Usage(format!(
                "target chains: IDs separated by commas, e.g. A,B (got \"{value}\")"
            )));
        }
        target = value;
        words.drain(i..=i + 1);
    }
    let query = words.join(" ").to_ascii_lowercase();
    let user = user_presets(s);
    if query.is_empty() || query == "list" {
        let mut names: Vec<String> = user.iter().map(|(n, _)| format!("{n} (user)")).collect();
        names.extend(PRESETS.iter().map(|(n, _)| n.to_string()));
        s.log.info(format!("Presets: {}", names.join(", ")));
        return Ok(());
    }
    if let Some((_, path)) = user.iter().find(|(n, _)| n.to_ascii_lowercase() == query) {
        let path = path.clone();
        return crate::run(s, &format!("open \"{}\"", path.display()));
    }
    let matches: Vec<&(&str, &str)> = PRESETS
        .iter()
        .filter(|(n, _)| n.to_ascii_lowercase() == query)
        .chain(PRESETS.iter().filter(|(n, _)| {
            let n = n.to_ascii_lowercase();
            n != query && n.contains(&query)
        }))
        .collect();
    match matches.as_slice() {
        [] => Err(CmdError::Failed(format!(
            "no preset matching \"{query}\" (preset list shows them)"
        ))),
        [(_, cmds), ..] if matches.len() == 1 || matches[0].0.eq_ignore_ascii_case(&query) => {
            // Step by step: a step that matches nothing (ligands in a design
            // with none) is not an error of the preset.
            for step in cmds.split(';') {
                match crate::run(s, &step.replace("$T", &target)) {
                    Err(CmdError::Failed(m)) if m.starts_with("no atoms specified") => {}
                    other => other?,
                }
            }
            Ok(())
        }
        many => Err(CmdError::Failed(format!(
            "\"{query}\" matches several presets: {}",
            many.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ")
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn expansion() {
        assert_eq!(
            expand_alias("color $1 $2 target c", &args(&["/A & helix", "red"])).unwrap(),
            "color /A & helix red target c"
        );
        assert_eq!(
            expand_alias("show $*", &args(&["#1", "#2"])).unwrap(),
            "show #1 #2"
        );
        assert!(expand_alias("color $2", &args(&["a"])).is_err());
        let def = "view $1 $[pad $2$]; select $1";
        assert_eq!(
            expand_alias(def, &args(&["#1"])).unwrap(),
            "view #1 ; select #1"
        );
        assert_eq!(
            expand_alias(def, &args(&["#1", "5"])).unwrap(),
            "view #1 pad 5; select #1"
        );
        assert!(expand_alias("cost $5 dollars", &args(&["a"])).is_err());
        assert_eq!(expand_alias("price $ 3", &args(&[])).unwrap(), "price $ 3");
    }
}
