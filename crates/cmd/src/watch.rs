//! `watch`: open structure files as they appear in a folder (pipeline
//! output). The app calls [`poll`] every frame; folders are listed once per
//! interval, and a file opens once its size and modification time are
//! unchanged between two listings, so half-written files are skipped.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crate::args::Args;
use crate::{CmdError, Session};

pub struct Watch {
    pub dir: PathBuf,
    pattern: Option<glob::Pattern>,
    /// Superpose new models onto this spec (`alignTo`).
    align_to: Option<String>,
    interval: Duration,
    last_poll: Option<Instant>,
    files: HashMap<PathBuf, FileState>,
}

#[derive(Clone, Copy, PartialEq)]
enum FileState {
    /// Seen with this size and time; opens if unchanged at the next listing.
    Pending(u64, Option<SystemTime>),
    Done,
}

impl Watch {
    fn wants(&self, path: &Path) -> bool {
        match &self.pattern {
            Some(p) => path
                .file_name()
                .is_some_and(|n| p.matches(&n.to_string_lossy())),
            // .npz only with a pattern: pipelines write many that are not
            // DesignData (profiles, distograms).
            None => flexview_io::Format::from_path(path)
                .is_some_and(|f| f != flexview_io::Format::DesignData),
        }
    }

    /// Files that became stable since the last listing, in natural order.
    fn scan(&mut self) -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut ready = Vec::new();
        for e in entries.flatten() {
            let path = e.path();
            let Ok(meta) = e.metadata() else { continue };
            if !meta.is_file() || !self.wants(&path) {
                continue;
            }
            let now = FileState::Pending(meta.len(), meta.modified().ok());
            match self.files.get(&path) {
                Some(FileState::Done) => {}
                Some(&before) if before == now && meta.len() > 0 => {
                    self.files.insert(path.clone(), FileState::Done);
                    ready.push(path);
                }
                _ => {
                    self.files.insert(path, now);
                }
            }
        }
        ready.sort_by(|a, b| {
            crate::commands::natural_cmp(&a.to_string_lossy(), &b.to_string_lossy())
        });
        ready
    }
}

/// `watch dir [pattern glob] [alignTo spec] [existing true|false]
/// [interval seconds]`, `watch stop [dir]`, `watch` (list).
pub fn watch(s: &mut Session, a: &mut Args) -> Result<(), CmdError> {
    if a.is_empty() {
        if s.watches.is_empty() {
            s.log.info("Not watching any folder");
        } else {
            let lines: Vec<String> = s
                .watches
                .iter()
                .map(|w| format!("Watching {}", w.dir.display()))
                .collect();
            s.log.info(lines.join("\n"));
        }
        return Ok(());
    }
    if a.eat("stop") {
        let dir = a.take().map(|d| s.resolve_path(&d));
        a.finish()?;
        let before = s.watches.len();
        match &dir {
            Some(d) => s.watches.retain(|w| !same_dir(&w.dir, d)),
            None => s.watches.clear(),
        }
        let stopped = before - s.watches.len();
        if dir.is_some() && stopped == 0 {
            return Err(CmdError::Failed("not watching that folder".into()));
        }
        s.log.info(format!(
            "Stopped watching {stopped} folder{}",
            if stopped == 1 { "" } else { "s" }
        ));
        return Ok(());
    }
    let name = a.take().expect("not empty");
    let dir = s.resolve_path(&name);
    if !dir.is_dir() {
        return Err(CmdError::Failed(format!(
            "no such folder: {}",
            dir.display()
        )));
    }
    let kw = a.keywords(&["pattern", "alignTo", "existing", "interval"])?;
    let pattern = kw
        .str("pattern")
        .map(|p| {
            glob::Pattern::new(p).map_err(|e| CmdError::Usage(format!("bad pattern \"{p}\": {e}")))
        })
        .transpose()?;
    let existing = kw
        .str("existing")
        .map(crate::args::parse_bool)
        .transpose()?;
    let interval: f32 = kw.parse("interval")?.unwrap_or(1.0);
    if !(0.1..=3600.0).contains(&interval) {
        return Err(CmdError::Usage(
            "interval must be 0.1 to 3600 seconds".into(),
        ));
    }
    let mut w = Watch {
        dir: dir.clone(),
        pattern,
        align_to: kw.str("alignTo").map(str::to_string),
        interval: Duration::from_secs_f32(interval),
        last_poll: None,
        files: HashMap::new(),
    };
    // Files already there are skipped unless `existing true`; then they
    // open at the next poll (they are stable).
    w.scan();
    if !existing.unwrap_or(false) {
        for state in w.files.values_mut() {
            *state = FileState::Done;
        }
    }
    s.watches.retain(|old| !same_dir(&old.dir, &dir));
    s.log
        .info(format!("Watching {} for new files", dir.display()));
    s.watches.push(w);
    Ok(())
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// List watched folders whose interval has passed (all with `force`) and
/// open the files that are ready. Returns true if any model was added.
pub fn poll(s: &mut Session, force: bool) -> bool {
    let mut opened = false;
    for i in 0..s.watches.len() {
        let w = &mut s.watches[i];
        if !force && w.last_poll.is_some_and(|t| t.elapsed() < w.interval) {
            continue;
        }
        w.last_poll = Some(Instant::now());
        let ready = w.scan();
        if ready.is_empty() {
            continue;
        }
        let align_to = w.align_to.clone();
        let before = s.scene.ids();
        let files: Vec<String> = ready
            .iter()
            .map(|p| format!("\"{}\"", p.display()))
            .collect();
        if let Err(e) = crate::run(s, &format!("open {}", files.join(" "))) {
            s.log.error(e.to_string());
        }
        let new: Vec<_> = s
            .scene
            .ids()
            .into_iter()
            .filter(|id| !before.contains(id))
            .collect();
        if new.is_empty() {
            continue;
        }
        opened = true;
        if let Some(reference) = align_to {
            let cmd = format!(
                "matchmaker {} to {reference}",
                crate::commands::id_list(&new)
            );
            if let Err(e) = crate::run(s, &cmd) {
                s.log.error(format!("watch alignTo: {e}"));
            }
        }
    }
    opened
}
