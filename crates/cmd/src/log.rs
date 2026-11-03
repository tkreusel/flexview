//! The session log shown in the GUI (and printed in `--nogui` mode).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Command,
    Info,
    Warning,
    Error,
}

#[derive(Default, Debug)]
pub struct Log {
    entries: Vec<(Level, String)>,
    /// Entries before this index were already handed out by `take_new`.
    read: usize,
}

impl Log {
    pub fn push(&mut self, level: Level, text: impl Into<String>) {
        self.entries.push((level, text.into()));
    }

    pub fn command(&mut self, text: impl Into<String>) {
        self.push(Level::Command, text);
    }

    pub fn info(&mut self, text: impl Into<String>) {
        self.push(Level::Info, text);
    }

    pub fn warn(&mut self, text: impl Into<String>) {
        self.push(Level::Warning, text);
    }

    pub fn error(&mut self, text: impl Into<String>) {
        self.push(Level::Error, text);
    }

    pub fn entries(&self) -> &[(Level, String)] {
        &self.entries
    }

    /// Entries added since the last call (for printing to a terminal).
    pub fn take_new(&mut self) -> &[(Level, String)] {
        let start = self.read.min(self.entries.len());
        self.read = self.entries.len();
        &self.entries[start..]
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.read = 0;
    }

    /// All text, one entry per line (tests use this).
    pub fn text(&self) -> String {
        self.entries
            .iter()
            .map(|(_, t)| t.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}
