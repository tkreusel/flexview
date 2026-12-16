//! log, help, exit

use super::{COMMANDS, find};
use crate::args::Args;
use crate::{CmdError, Effect, Session, Tool};

pub fn log(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    if a.eat("clear") {
        a.finish()?;
        s.log.clear();
        return Ok(());
    }
    Err(CmdError::Usage("expected \"clear\"".into()))
}

pub fn help(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    match a.take() {
        Some(name) => {
            if let Some(p) = s.plugin_commands.get(&name) {
                let text = format!("{name} — {} (plugin)\nUsage: {}", p.description, p.usage);
                s.log.info(text);
                return Ok(());
            }
            let c = find(&name).ok_or_else(|| CmdError::UnknownCommand(name.clone()))?;
            s.log
                .info(format!("{} — {}\nUsage: {}", c.name, c.synopsis, c.usage));
        }
        None => {
            let mut lines: Vec<String> = COMMANDS
                .iter()
                .map(|c| format!("{:<12} {}", c.name, c.synopsis))
                .collect();
            lines.extend(
                s.plugin_commands
                    .iter()
                    .map(|(n, p)| format!("{n:<12} {} (plugin)", p.description)),
            );
            s.log.info(lines.join("\n"));
        }
    }
    Ok(())
}

pub fn exit(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    a.finish()?;
    s.effects.push(Effect::Quit);
    Ok(())
}

/// `ui tool show|hide models|log|sequence|pae`, `ui models table|cards`.
pub fn ui(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    if a.eat("tool") {
        let show = if a.eat("show") {
            true
        } else if a.eat("hide") {
            false
        } else {
            return Err(CmdError::Usage("expected show or hide".into()));
        };
        let name = a.rest().join(" ");
        let tool = Tool::parse(&name).ok_or_else(|| {
            CmdError::Usage(format!(
                "unknown tool \"{name}\" (models, log, sequence, pae, volume, inspector, commands, plot, clusters)"
            ))
        })?;
        s.effects.push(Effect::Tool { tool, show });
        return Ok(());
    }
    if a.eat("models") {
        let table = if a.eat("table") {
            true
        } else if a.eat("cards") {
            false
        } else {
            return Err(CmdError::Usage("expected table or cards".into()));
        };
        a.finish()?;
        s.effects.push(Effect::ModelTable(table));
        return Ok(());
    }
    if a.eat("layout") {
        let classic = match a.take().as_deref().map(str::to_ascii_lowercase).as_deref() {
            Some("classic" | "legacy" | "old") => true,
            Some("default" | "modern" | "vscode" | "new") => false,
            _ => return Err(CmdError::Usage("expected classic or default".into())),
        };
        a.finish()?;
        s.effects.push(Effect::ClassicLayout(classic));
        return Ok(());
    }
    if a.eat("viewer") {
        use crate::ViewerOp;
        let op = match a.take().as_deref() {
            Some("new") => ViewerOp::New,
            Some("close") => ViewerOp::Close,
            Some("reopen") => ViewerOp::Reopen,
            Some("next") => ViewerOp::Next,
            Some("previous") => ViewerOp::Previous,
            Some("split") => ViewerOp::Split,
            Some("unsplit") => ViewerOp::Unsplit,
            Some("side") => ViewerOp::Side,
            Some("link") => ViewerOp::Link(match a.take().as_deref() {
                None | Some("on") | Some("true") => true,
                Some("off") | Some("false") => false,
                _ => return Err(CmdError::Usage("link on|off".into())),
            }),
            Some("goto") => ViewerOp::Goto(
                a.take()
                    .and_then(|n| n.parse().ok())
                    .filter(|n| *n >= 1)
                    .ok_or_else(|| {
                        CmdError::Usage("goto needs a viewer number (1 is the first)".into())
                    })?,
            ),
            _ => {
                return Err(CmdError::Usage(
                    "expected new, close, reopen, next, previous, split, unsplit, side, link or goto N".into(),
                ));
            }
        };
        a.finish()?;
        s.effects.push(Effect::Viewer(op));
        return Ok(());
    }
    Err(CmdError::Usage("expected tool, models or viewer".into()))
}

/// `plot [models|residues] [x] [y]` (**Δ** flexview): show the score plot,
/// one point per structure (or per residue of the shown structures, with
/// residue attributes), with these attributes on the axes (scores such as
/// `iptm`, `ipae`, `cluster`, or `plddt`, `rmsd`, `residues`).
pub fn plot(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    let residues = a.eat("residues");
    let _ = residues || a.eat("models");
    let x = a.take();
    let y = a.take();
    a.finish()?;
    s.effects.push(crate::Effect::ScorePlot { residues, x, y });
    Ok(())
}
