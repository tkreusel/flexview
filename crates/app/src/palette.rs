//! Quick Open and the command palette, as in VS Code: one box that
//! searches the project's files (Ctrl+P) or, after a `>`, the app's actions
//! and flexview's commands (Ctrl+Shift+P). Text after `>` that is not in the
//! list can be run as a command directly, so the palette is also a
//! one-shot command line when the terminal panel is closed.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Key, Margin, Modifiers, Order, Pos2, Sense,
    Stroke, Vec2, text::LayoutJob,
};
use flexview_cmd::{COMMANDS, Session};

use crate::explorer::{FileKind, scan_files};
use crate::theme::{
    self, ACCENT, ACCENT_DIM, LIST_HOVER, POPUP, RAISED, TEXT, TEXT_FAINT, TEXT_WEAK,
};

const MAX_RESULTS: usize = 80;
const FILE_LIMIT: usize = 100_000;

/// Things the window can do besides running commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppAction {
    OpenFiles,
    OpenFolder,
    Fetch,
    SaveSession,
    ExportImage,
    ToggleSideBar,
    ShowExplorer,
    ShowModels,
    ToggleInspector,
    TogglePanel,
    FocusCommandLine,
    ShowSequence,
    ShowScorePlot,
    ShowPae,
    ShowVolume,
    ShowClusters,
    MaximizePanel,
    ResetLayout,
    CommandReference,
    QuickOpen,
    NewViewer,
    CloseViewer,
    ReopenViewer,
    NextViewer,
    PreviousViewer,
    SplitViewer,
    UnsplitViewers,
    MoveViewerToSide,
    LinkViews,
    FocusLeftViewer,
    FocusRightViewer,
}

/// The palette's list of app actions: label and shortcut.
pub const ACTIONS: &[(&str, &str, AppAction)] = &[
    ("File: Open Files…", "Ctrl+O", AppAction::OpenFiles),
    ("File: Open Folder…", "Ctrl+Shift+O", AppAction::OpenFolder),
    ("File: Go to File…", "Ctrl+P", AppAction::QuickOpen),
    ("Viewer: New Viewer", "Ctrl+T", AppAction::NewViewer),
    ("Viewer: Close Viewer", "Ctrl+W", AppAction::CloseViewer),
    (
        "Viewer: Reopen Closed Viewer",
        "Ctrl+Shift+T",
        AppAction::ReopenViewer,
    ),
    ("Viewer: Next Viewer", "Ctrl+Tab", AppAction::NextViewer),
    (
        "Viewer: Previous Viewer",
        "Ctrl+Shift+Tab",
        AppAction::PreviousViewer,
    ),
    (
        "Viewer: Split Viewer Right",
        "Ctrl+\\",
        AppAction::SplitViewer,
    ),
    ("Viewer: Join Viewer Groups", "", AppAction::UnsplitViewers),
    (
        "Viewer: Move Viewer to Other Side",
        "",
        AppAction::MoveViewerToSide,
    ),
    ("Viewer: Link Cameras (on/off)", "", AppAction::LinkViews),
    (
        "Viewer: Focus Left Viewer",
        "Ctrl+1",
        AppAction::FocusLeftViewer,
    ),
    (
        "Viewer: Focus Right Viewer",
        "Ctrl+2",
        AppAction::FocusRightViewer,
    ),
    ("File: Fetch by ID…", "Ctrl+F", AppAction::Fetch),
    ("File: Save Session…", "Ctrl+S", AppAction::SaveSession),
    (
        "File: Export Image…",
        "Ctrl+Shift+S",
        AppAction::ExportImage,
    ),
    ("View: Toggle Side Bar", "Ctrl+B", AppAction::ToggleSideBar),
    (
        "View: Show Explorer",
        "Ctrl+Shift+E",
        AppAction::ShowExplorer,
    ),
    ("View: Show Models", "Ctrl+Shift+M", AppAction::ShowModels),
    (
        "View: Toggle Inspector",
        "Ctrl+I",
        AppAction::ToggleInspector,
    ),
    ("View: Toggle Panel", "Ctrl+J", AppAction::TogglePanel),
    (
        "View: Focus Command Line",
        "Ctrl+` or Ctrl+Ö",
        AppAction::FocusCommandLine,
    ),
    ("View: Show Sequence Viewer", "", AppAction::ShowSequence),
    ("View: Show Score Plot", "", AppAction::ShowScorePlot),
    ("View: Show PAE Plot", "", AppAction::ShowPae),
    ("View: Show Volume Viewer", "", AppAction::ShowVolume),
    ("View: Show Cluster RMSD Map", "", AppAction::ShowClusters),
    ("View: Maximize Panel", "", AppAction::MaximizePanel),
    ("View: Reset Layout", "", AppAction::ResetLayout),
    ("Help: Command Reference", "", AppAction::CommandReference),
];

/// What choosing an entry does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    Run(String),
    /// Put on the command line for the user to complete.
    Insert(String),
    Open(PathBuf),
    App(AppAction),
}

#[derive(Clone, Debug)]
struct Item {
    label: String,
    detail: String,
    /// Positions (in chars of `label`) the query matched.
    hits: Vec<usize>,
    kind: ItemKind,
    pick: Pick,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ItemKind {
    File(FileKind),
    Command,
    Action,
    Run,
}

/// Subsequence match of `query` in `text`, case-insensitive. The score
/// favors matches that start words and run on, and file names over folders.
/// Returns the score and the matched char positions.
pub fn fuzzy(query: &str, text: &str) -> Option<(i32, Vec<usize>)> {
    let q: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if q.is_empty() {
        return Some((0, Vec::new()));
    }
    let chars: Vec<char> = text.chars().collect();
    let lower: Vec<char> = chars.iter().flat_map(|c| c.to_lowercase()).collect();
    if lower.len() != chars.len() {
        // Characters whose lowercase has several chars: no match.
        return None;
    }
    let name_start = chars
        .iter()
        .rposition(|&c| c == '/' || c == '\\')
        .map_or(0, |i| i + 1);
    // Greedy match from `from`: letters are taken as early as possible.
    let run = |from: usize| -> Option<(i32, Vec<usize>)> {
        let mut hits = Vec::with_capacity(q.len());
        let mut score = 0i32;
        let mut pos = from;
        let mut prev: Option<usize> = None;
        for &qc in &q {
            let found = (pos..lower.len()).find(|&i| lower[i] == qc)?;
            score += 1;
            if prev == Some(found.wrapping_sub(1)) {
                score += 6; // runs on
            }
            let boundary = found == 0
                || matches!(chars[found - 1], '/' | '\\' | '_' | '-' | ' ' | '.' | ':')
                || (chars[found].is_uppercase() && chars[found - 1].is_lowercase());
            if boundary {
                score += 8;
            }
            if let Some(p) = prev {
                score -= ((found - p - 1) as i32).min(6); // gaps
            }
            hits.push(found);
            prev = Some(found);
            pos = found + 1;
        }
        // Shorter texts first among equals.
        Some((score - (chars.len() / 16) as i32, hits))
    };
    let in_name = if name_start > 0 {
        run(name_start)
    } else {
        None
    };
    let whole = run(0);
    match (in_name, whole) {
        // The whole query in the file name beats a match spread over folders.
        (Some((s, h)), Some((ws, _))) if s + 15 >= ws => Some((s + 15, h)),
        (_, Some((ws, wh))) => Some((
            ws + if wh.iter().all(|&h| h >= name_start) {
                15
            } else {
                0
            },
            wh,
        )),
        (Some((s, h)), None) => Some((s + 15, h)),
        (None, None) => None,
    }
}

/// Entries for `query` (a `>` prefix selects commands).
fn build_items(
    query: &str,
    files: &[PathBuf],
    root: Option<&Path>,
    session: &Session,
) -> Vec<Item> {
    if let Some(rest) = query.strip_prefix('>') {
        let q = rest.trim_start();
        let mut scored: Vec<(i32, Item)> = Vec::new();
        for &(label, shortcut, action) in ACTIONS {
            if let Some((s, hits)) = fuzzy(q, label) {
                scored.push((
                    s + 3,
                    Item {
                        label: label.to_string(),
                        detail: shortcut.to_string(),
                        hits,
                        kind: ItemKind::Action,
                        pick: Pick::App(action),
                    },
                ));
            }
        }
        for c in COMMANDS {
            if let Some((s, hits)) = fuzzy(q, c.name) {
                let pick = if c.usage.trim() == c.name {
                    Pick::Run(c.name.to_string())
                } else {
                    Pick::Insert(format!("{} ", c.name))
                };
                scored.push((
                    s,
                    Item {
                        label: c.name.to_string(),
                        detail: c.synopsis.to_string(),
                        hits,
                        kind: ItemKind::Command,
                        pick,
                    },
                ));
            }
        }
        for (name, def) in &session.aliases {
            if let Some((s, hits)) = fuzzy(q, name) {
                scored.push((
                    s,
                    Item {
                        label: name.clone(),
                        detail: format!("alias: {def}"),
                        hits,
                        kind: ItemKind::Command,
                        pick: Pick::Insert(format!("{name} ")),
                    },
                ));
            }
        }
        // Stable: equal scores keep the table's order.
        scored.sort_by_key(|s| std::cmp::Reverse(s.0));
        let mut items: Vec<Item> = Vec::new();
        if !q.is_empty() {
            items.push(Item {
                label: format!("Run: {q}"),
                detail: "as a command".into(),
                hits: Vec::new(),
                kind: ItemKind::Run,
                pick: Pick::Run(q.to_string()),
            });
        }
        items.extend(scored.into_iter().map(|(_, i)| i).take(MAX_RESULTS));
        return items;
    }
    let q = query.trim();
    let relative = |p: &Path| {
        root.and_then(|r| p.strip_prefix(r).ok())
            .unwrap_or(p)
            .display()
            .to_string()
            .replace('\\', "/")
    };
    let kind_of = |p: &Path| {
        FileKind::of(
            &p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        )
    };
    let item = |p: &PathBuf, hits: Vec<usize>| {
        let rel = relative(p);
        // Label: the file name; detail: its folder. Hits are on the whole
        // relative path, so shift them into the name.
        let (dir, name) = rel.rsplit_once('/').unwrap_or(("", rel.as_str()));
        let offset = if dir.is_empty() {
            0
        } else {
            dir.chars().count() + 1
        };
        let name_hits = hits
            .iter()
            .filter(|&&h| h >= offset)
            .map(|h| h - offset)
            .collect();
        Item {
            label: name.to_string(),
            detail: dir.to_string(),
            hits: name_hits,
            kind: ItemKind::File(kind_of(p)),
            pick: Pick::Open(p.clone()),
        }
    };
    if q.is_empty() {
        return files
            .iter()
            .take(MAX_RESULTS)
            .map(|p| item(p, Vec::new()))
            .collect();
    }
    let mut scored: Vec<(i32, usize, Vec<usize>)> = files
        .iter()
        .enumerate()
        .filter_map(|(i, p)| fuzzy(q, &relative(p)).map(|(s, h)| (s, i, h)))
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored
        .into_iter()
        .take(MAX_RESULTS)
        .map(|(_, i, h)| item(&files[i], h))
        .collect()
}

#[derive(Default)]
pub struct Palette {
    pub open: bool,
    query: String,
    selected: usize,
    files: Vec<PathBuf>,
    scan: Option<Receiver<Vec<PathBuf>>>,
    items: Vec<Item>,
    /// What `items` was built from: the query and the file count.
    built_for: Option<(String, usize)>,
    focus: bool,
    scroll_to_selected: bool,
}

impl Palette {
    /// Open for files (Ctrl+P) or commands (Ctrl+Shift+P).
    pub fn show_mode(&mut self, commands: bool, root: Option<&Path>) {
        self.open = true;
        self.query = if commands { ">".into() } else { String::new() };
        self.selected = 0;
        self.focus = true;
        self.built_for = None;
        self.files.clear();
        self.scan = root.map(|r| {
            let (tx, rx) = channel();
            let r = r.to_path_buf();
            std::thread::spawn(move || {
                let _ = tx.send(scan_files(&r, FILE_LIMIT));
            });
            rx
        });
    }

    pub fn close(&mut self) {
        self.open = false;
        self.scan = None;
        self.files = Vec::new();
        self.items = Vec::new();
    }

    /// Draw the palette (when open). Returns what the user chose.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        root: Option<&Path>,
        session: &Session,
    ) -> Option<Pick> {
        if !self.open {
            return None;
        }
        let mut scanning = false;
        if let Some(rx) = &self.scan {
            match rx.try_recv() {
                Ok(files) => {
                    self.files = files;
                    self.scan = None;
                }
                Err(TryRecvError::Empty) => scanning = true,
                Err(TryRecvError::Disconnected) => self.scan = None,
            }
        }
        if scanning {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        let key = (self.query.clone(), self.files.len());
        if self.built_for.as_ref() != Some(&key) {
            self.items = build_items(&self.query, &self.files, root, session);
            self.built_for = Some(key);
            self.selected = self.selected.min(self.items.len().saturating_sub(1));
        }

        // Keys the list handles itself, before the text field sees them.
        let (down, up, page_down, page_up, enter, escape) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::PageDown),
                i.consume_key(Modifiers::NONE, Key::PageUp),
                i.consume_key(Modifiers::NONE, Key::Enter),
                i.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        let n = self.items.len();
        let before = self.selected;
        if n > 0 {
            if down {
                self.selected = (self.selected + 1) % n;
            }
            if up {
                self.selected = (self.selected + n - 1) % n;
            }
            if page_down {
                self.selected = (self.selected + 8).min(n - 1);
            }
            if page_up {
                self.selected = self.selected.saturating_sub(8);
            }
        }
        if self.selected != before {
            self.scroll_to_selected = true;
        }
        if escape {
            self.close();
            return None;
        }

        let mut picked: Option<Pick> = None;
        if enter {
            picked = self.items.get(self.selected).map(|i| i.pick.clone());
        }
        let width = (ctx.content_rect().width() - 40.0).clamp(300.0, 620.0);
        let area = egui::Area::new(egui::Id::unique("palette"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 46.0))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(POPUP)
                    .stroke(Stroke::new(1.0, theme::WIDGET_BORDER))
                    .corner_radius(CornerRadius::same(6))
                    .shadow(ctx.global_style().visuals.window_shadow)
                    .inner_margin(Margin::same(0))
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        self.input_row(ui, scanning);
                        if n > 0 || scanning || !self.query.is_empty() {
                            ui.painter().hline(
                                ui.min_rect().x_range(),
                                ui.cursor().top(),
                                Stroke::new(1.0, theme::BORDER),
                            );
                        }
                        self.list(ui, scanning, root, &mut picked);
                    })
                    .response
            });
        // A click outside closes it.
        let rect = area.response.rect;
        if ctx.input(|i| i.pointer.any_pressed())
            && ctx
                .input(|i| i.pointer.interact_pos())
                .is_some_and(|p| !rect.contains(p))
        {
            self.close();
            return None;
        }
        if picked.is_some() {
            self.close();
        }
        picked
    }

    fn input_row(&mut self, ui: &mut egui::Ui, scanning: bool) {
        egui::Frame::new()
            .inner_margin(Margin::same(6))
            .show(ui, |ui| {
                let commands = self.query.starts_with('>');
                let edit = egui::TextEdit::singleline(&mut self.query)
                    .id(egui::Id::unique("palette_input"))
                    .frame(egui::Frame::NONE)
                    .desired_width(f32::INFINITY)
                    .margin(Margin::symmetric(8, 5))
                    .font(FontId::proportional(14.0))
                    .hint_text(if commands {
                        "Type a command or action to run"
                    } else {
                        "Search files by name (type > for commands)"
                    });
                let rect = ui.available_rect_before_wrap();
                let resp = ui.add(edit);
                ui.painter().rect(
                    egui::Rect::from_min_size(
                        rect.min,
                        Vec2::new(rect.width(), resp.rect.height()),
                    ),
                    CornerRadius::same(3),
                    Color32::TRANSPARENT,
                    Stroke::new(1.0, ACCENT),
                    egui::StrokeKind::Inside,
                );
                if self.focus {
                    resp.request_focus();
                    // Put the cursor after the ">" of a prefilled query.
                    if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), resp.id) {
                        let end = egui::text::CCursor::new(self.query.chars().count());
                        state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::one(end)));
                        state.store(ui.ctx(), resp.id);
                    }
                    self.focus = false;
                }
                if resp.changed() {
                    self.selected = 0;
                    self.scroll_to_selected = true;
                }
                let _ = scanning;
            });
    }

    fn list(
        &mut self,
        ui: &mut egui::Ui,
        scanning: bool,
        root: Option<&Path>,
        picked: &mut Option<Pick>,
    ) {
        let commands = self.query.starts_with('>');
        if self.items.is_empty() {
            let text = if commands {
                "No matching commands"
            } else if root.is_none() {
                "Open a folder first (Ctrl+Shift+O); or type > for commands"
            } else if scanning {
                "Reading the folder…"
            } else {
                "No matching files"
            };
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.label(egui::RichText::new(text).size(12.5).color(TEXT_WEAK));
            });
            ui.add_space(10.0);
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt("palette_list")
            .max_height(26.0 * 12.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (i, item) in self.items.iter().enumerate() {
                    let (rect, resp) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::click());
                    let selected = i == self.selected;
                    if selected {
                        ui.painter().rect_filled(rect, 0.0, ACCENT_DIM);
                        if self.scroll_to_selected {
                            ui.scroll_to_rect(rect, None);
                        }
                    } else if resp.hovered() {
                        ui.painter().rect_filled(rect, 0.0, LIST_HOVER);
                    }
                    let mut x = rect.left() + 14.0;
                    match item.kind {
                        ItemKind::File(k) => {
                            k.paint_icon(ui.painter(), Pos2::new(x + 7.0, rect.center().y), 15.0);
                            x += 24.0;
                        }
                        ItemKind::Run => {
                            crate::icons::paint(
                                ui.painter(),
                                crate::icons::Icon::Terminal,
                                Pos2::new(x + 7.0, rect.center().y),
                                15.0,
                                theme::ACCENT_TEXT,
                            );
                            x += 24.0;
                        }
                        ItemKind::Command | ItemKind::Action => {}
                    }
                    let font = FontId::proportional(13.0);
                    let mono = item.kind == ItemKind::Command;
                    let mut job = LayoutJob::default();
                    let base = if selected { theme::TEXT_BRIGHT } else { TEXT };
                    for (ci, ch) in item.label.chars().enumerate() {
                        let hit = item.hits.contains(&ci);
                        job.append(
                            &ch.to_string(),
                            0.0,
                            egui::TextFormat {
                                font_id: if mono {
                                    FontId::monospace(12.5)
                                } else {
                                    font.clone()
                                },
                                color: if hit { theme::ACCENT_TEXT } else { base },
                                ..Default::default()
                            },
                        );
                    }
                    let galley = ui.painter().layout_job(job);
                    let label_w = galley.size().x;
                    let right_limit = rect.right() - 14.0;
                    ui.painter()
                        .with_clip_rect(egui::Rect::from_min_max(
                            Pos2::new(x, rect.top()),
                            Pos2::new(right_limit, rect.bottom()),
                        ))
                        .galley(
                            Pos2::new(x, rect.center().y - galley.size().y / 2.0),
                            galley,
                            base,
                        );
                    if !item.detail.is_empty() {
                        let right_detail = item.kind == ItemKind::Action;
                        let dx = x + label_w + 10.0;
                        let (pos, align) = if right_detail {
                            (
                                Pos2::new(right_limit, rect.center().y),
                                Align2::RIGHT_CENTER,
                            )
                        } else {
                            (Pos2::new(dx, rect.center().y), Align2::LEFT_CENTER)
                        };
                        if dx < right_limit || right_detail {
                            ui.painter()
                                .with_clip_rect(egui::Rect::from_min_max(
                                    Pos2::new(
                                        if right_detail { x + label_w } else { dx },
                                        rect.top(),
                                    ),
                                    Pos2::new(right_limit, rect.bottom()),
                                ))
                                .text(
                                    pos,
                                    align,
                                    &item.detail,
                                    FontId::proportional(12.0),
                                    if selected {
                                        Color32::from_gray(190)
                                    } else {
                                        TEXT_FAINT
                                    },
                                );
                        }
                    }
                    if resp.clicked() {
                        *picked = Some(item.pick.clone());
                    }
                    if resp.hovered() && ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
                        // Hover moves the highlight, as in VS Code.
                        self.selected = i;
                    }
                }
                self.scroll_to_selected = false;
            });
        let _ = (RAISED, ACCENT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_prefers_names_and_boundaries() {
        assert!(fuzzy("xyz", "design_001.pdb").is_none());
        let (a, hits) = fuzzy("d01", "design_001.pdb").unwrap();
        assert_eq!(hits.len(), 3);
        // The file name beats the folder.
        let in_name = fuzzy("rep", "runs/report.pdb").unwrap().0;
        let in_dir = fuzzy("rep", "report/x.pdb").unwrap().0;
        assert!(in_name > in_dir);
        let tight = fuzzy("des", "design_1.pdb").unwrap().0;
        let loose = fuzzy("des", "dxexsx.pdb").unwrap().0;
        assert!(tight > loose);
        assert!(a != 0);
        assert_eq!(fuzzy("", "anything").unwrap().1.len(), 0);
        // Case-insensitive.
        assert!(fuzzy("DESIGN", "design_1.pdb").is_some());
    }

    #[test]
    fn items_for_files_and_commands() {
        let session = Session::new();
        let root = Path::new("C:/proj");
        let files: Vec<PathBuf> = ["a/design_1.pdb", "a/design_2.pdb", "b/other.cif"]
            .iter()
            .map(|p| root.join(p))
            .collect();
        let items = build_items("des", &files, Some(root), &session);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].label, "design_1.pdb");
        assert_eq!(items[0].detail, "a");
        assert!(matches!(items[0].pick, Pick::Open(_)));
        assert_eq!(build_items("", &files, Some(root), &session).len(), 3);
        assert!(build_items("zzz", &files, Some(root), &session).is_empty());

        // Commands: the typed text can always run; commands without
        // arguments run at once, others are inserted.
        let items = build_items(">tile", &files, Some(root), &session);
        assert_eq!(items[0].pick, Pick::Run("tile".into()));
        assert!(items.iter().any(|i| i.label == "tile"));
        let items = build_items(">undo", &files, Some(root), &session);
        assert!(
            items
                .iter()
                .any(|i| i.label == "undo" && i.pick == Pick::Run("undo".into()))
        );
        let items = build_items(">matchmaker", &files, Some(root), &session);
        assert!(
            items.iter().any(|i| i.label == "matchmaker"
                && matches!(&i.pick, Pick::Insert(t) if t == "matchmaker "))
        );
        let items = build_items(">toggle side", &files, Some(root), &session);
        assert_eq!(items[1].pick, Pick::App(AppAction::ToggleSideBar));
        // Empty query after ">" lists actions first.
        let items = build_items(">", &files, Some(root), &session);
        assert!(matches!(items[0].pick, Pick::App(_)));
    }
}
