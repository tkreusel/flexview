//! log, help, exit

use super::{COMMANDS, find};
use crate::args::Args;
use crate::{CmdError, Effect, Session};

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
            let c = find(&name).ok_or_else(|| CmdError::UnknownCommand(name.clone()))?;
            s.log
                .info(format!("{} — {}\nUsage: {}", c.name, c.synopsis, c.usage));
        }
        None => {
            let lines: Vec<String> = COMMANDS
                .iter()
                .map(|c| format!("{:<12} {}", c.name, c.synopsis))
                .collect();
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
