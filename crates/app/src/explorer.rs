//! The Explorer: the project folder as a tree, limited to the files
//! flexview can open (structures, DesignData, maps, sessions, scripts,
//! attribute tables) unless "show all files" is on. Opening a file runs
//! `open`, so the log records it like everything else.
//!
//! Folders are read when expanded and re-read every couple of seconds
//! while the window is in front, so designs a pipeline writes show up
//! on their own. Rows are flattened and drawn virtualized, which keeps a
//! folder of thousands of designs smooth.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Key, Layout, Modifiers, Pos2, Rect, Sense,
    UiBuilder, Vec2,
};

use crate::icons::{self, Doc, Icon};
use crate::theme::{
    self, ACCENT, ACCENT_DIM, LIST_HOVER, LIST_INACTIVE, TEXT, TEXT_FAINT, TEXT_WEAK,
};
use crate::widgets::quoted;

const ROW_H: f32 = 22.0;
const INDENT: f32 = 12.0;
const REFRESH_EVERY: Duration = Duration::from_secs(2);
/// Most recently opened folders kept.
const RECENT: usize = 8;

/// What a file is to flexview.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Structure,
    Design,
    Map,
    Session,
    Script,
    Table,
    Other,
}

impl FileKind {
    /// Kind from the file name (a trailing `.gz` is looked through).
    pub fn of(name: &str) -> FileKind {
        let lower = name.to_ascii_lowercase();
        let base = lower.strip_suffix(".gz").unwrap_or(&lower);
        match base.rsplit_once('.').map(|(_, e)| e) {
            Some("pdb" | "ent" | "pdb1" | "cif" | "mmcif") => FileKind::Structure,
            Some("npz") => FileKind::Design,
            Some("mrc" | "map" | "ccp4" | "mrcs") => FileKind::Map,
            Some("fvs") => FileKind::Session,
            Some("cxc" | "py") => FileKind::Script,
            Some("defattr" | "csv" | "tsv" | "sc") => FileKind::Table,
            _ => FileKind::Other,
        }
    }

    /// Something `open` knows what to do with.
    pub fn relevant(self) -> bool {
        self != FileKind::Other
    }

    /// Models appear in the scene for these.
    pub fn is_model(self) -> bool {
        matches!(self, FileKind::Structure | FileKind::Design | FileKind::Map)
    }

    fn doc(self) -> Doc {
        match self {
            FileKind::Structure => Doc::Structure,
            FileKind::Design => Doc::Design,
            FileKind::Map => Doc::Map,
            FileKind::Session => Doc::Session,
            FileKind::Script => Doc::Script,
            FileKind::Table => Doc::Table,
            FileKind::Other => Doc::Plain,
        }
    }

    pub fn color(self) -> Color32 {
        match self {
            FileKind::Structure => Color32::from_rgb(86, 156, 214),
            FileKind::Design => Color32::from_rgb(180, 142, 230),
            FileKind::Map => Color32::from_rgb(230, 150, 70),
            FileKind::Session => Color32::from_rgb(106, 190, 120),
            FileKind::Script => Color32::from_rgb(222, 196, 90),
            FileKind::Table => Color32::from_rgb(80, 190, 190),
            FileKind::Other => TEXT_FAINT,
        }
    }

    /// Draw the icon of this kind.
    pub fn paint_icon(self, p: &egui::Painter, center: Pos2, size: f32) {
        icons::paint(p, Icon::Doc(self.doc()), center, size, self.color());
    }
}

fn trim_zeros(d: &[u8]) -> &[u8] {
    let z = d.iter().take_while(|&&c| c == b'0').count();
    &d[z.min(d.len().saturating_sub(1))..]
}

/// `design_2` before `design_10`, case-insensitive.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    loop {
        match (a.first(), b.first()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let la = a.iter().take_while(|c| c.is_ascii_digit()).count();
                let lb = b.iter().take_while(|c| c.is_ascii_digit()).count();
                let (ta, tb) = (trim_zeros(&a[..la]), trim_zeros(&b[..lb]));
                let ord = ta
                    .len()
                    .cmp(&tb.len())
                    .then_with(|| ta.cmp(tb))
                    .then(la.cmp(&lb));
                if ord != Ordering::Equal {
                    return ord;
                }
                a = &a[la..];
                b = &b[lb..];
            }
            (Some(x), Some(y)) => {
                let ord = x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
                a = &a[1..];
                b = &b[1..];
            }
        }
    }
}

/// Names never worth listing (unless "show all files" is on).
fn hidden_name(name: &str) -> bool {
    name.starts_with('.')
        || matches!(
            name,
            "__pycache__" | "$RECYCLE.BIN" | "System Volume Information" | "node_modules"
        )
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    name: String,
    path: PathBuf,
    is_dir: bool,
    kind: FileKind,
}

#[derive(Default)]
struct Dir {
    entries: Vec<Entry>,
}

/// Directories first, then files, each in natural order.
fn read_dir(path: &Path) -> Dir {
    let mut entries: Vec<Entry> = std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let path = e.path();
            let ft = e.file_type().ok()?;
            // Links count as what they point to.
            let is_dir = if ft.is_symlink() {
                path.is_dir()
            } else {
                ft.is_dir()
            };
            let kind = if is_dir {
                FileKind::Other
            } else {
                FileKind::of(&name)
            };
            Some(Entry {
                name,
                path,
                is_dir,
                kind,
            })
        })
        .collect();
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| natural_cmp(&a.name, &b.name))
    });
    Dir { entries }
}

/// Every file `open` knows under `root`, for Quick Open: at most `limit`
/// files, depth 8, no hidden folders.
pub fn scan_files(root: &Path, limit: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let listing = read_dir(&dir);
        let mut subdirs = Vec::new();
        for e in listing.entries {
            if hidden_name(&e.name) {
                continue;
            }
            if e.is_dir {
                if depth < 8 {
                    subdirs.push((e.path, depth + 1));
                }
            } else if e.kind.relevant() {
                out.push(e.path);
                if out.len() >= limit {
                    return out;
                }
            }
        }
        // Reverse so the first folder pops first.
        stack.extend(subdirs.into_iter().rev());
    }
    out
}

struct Row {
    path: PathBuf,
    name: String,
    depth: u16,
    is_dir: bool,
    expanded: bool,
    kind: FileKind,
    /// Lowercase file name, to match the models in the scene.
    key: String,
}

fn push_rows(
    dirs: &HashMap<PathBuf, Dir>,
    expanded: &BTreeSet<PathBuf>,
    show_all: bool,
    dir: &Path,
    depth: u16,
    rows: &mut Vec<Row>,
) {
    let Some(d) = dirs.get(dir) else { return };
    for e in &d.entries {
        if !show_all && (hidden_name(&e.name) || (!e.is_dir && !e.kind.relevant())) {
            continue;
        }
        let open = e.is_dir && expanded.contains(&e.path);
        rows.push(Row {
            path: e.path.clone(),
            name: e.name.clone(),
            depth,
            is_dir: e.is_dir,
            expanded: open,
            kind: e.kind,
            key: e.name.to_lowercase(),
        });
        if open {
            push_rows(dirs, expanded, show_all, &e.path, depth + 1, rows);
        }
    }
}

/// What the Explorer asks the app to do.
pub enum Event {
    /// Run a command (`open "…"`, `cd "…"`).
    Run(String),
    /// Put text on the command line.
    Insert(String),
    /// Run a command in a new viewer tab (`open …`).
    RunInNewViewer(String),
    /// Run a command in a new viewer in the other side-by-side group.
    RunToSide(String),
    OpenFolderDialog,
    FetchDialog,
}

pub struct Explorer {
    root: Option<PathBuf>,
    expanded: BTreeSet<PathBuf>,
    dirs: HashMap<PathBuf, Dir>,
    rows: Vec<Row>,
    dirty: bool,
    selected: HashSet<PathBuf>,
    anchor: Option<PathBuf>,
    cursor: Option<PathBuf>,
    scroll_to: Option<usize>,
    pub show_all: bool,
    root_open: bool,
    focused: bool,
    scanned: Instant,
    /// Recently opened folders, newest first.
    pub recent: Vec<PathBuf>,
}

impl Default for Explorer {
    fn default() -> Self {
        Explorer {
            root: None,
            expanded: BTreeSet::new(),
            dirs: HashMap::new(),
            rows: Vec::new(),
            dirty: true,
            selected: HashSet::new(),
            anchor: None,
            cursor: None,
            scroll_to: None,
            show_all: false,
            root_open: true,
            focused: false,
            scanned: Instant::now(),
            recent: Vec::new(),
        }
    }
}

impl Explorer {
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// Open `root` as the project folder (`None` closes it).
    pub fn set_root(&mut self, root: Option<PathBuf>) {
        if self.root == root {
            return;
        }
        self.expanded.clear();
        self.dirs.clear();
        self.selected.clear();
        self.anchor = None;
        self.cursor = None;
        self.root_open = true;
        if let Some(r) = &root {
            self.recent.retain(|p| p != r);
            self.recent.insert(0, r.clone());
            self.recent.truncate(RECENT);
            self.dirs.insert(r.clone(), read_dir(r));
        }
        self.root = root;
        self.dirty = true;
        self.scanned = Instant::now();
    }

    /// Folders that are expanded, for the saved layout.
    pub fn expanded(&self) -> Vec<PathBuf> {
        self.expanded.iter().take(200).cloned().collect()
    }

    /// Expand folders from the saved layout (those that still exist).
    pub fn restore_expanded(&mut self, dirs: Vec<PathBuf>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        for d in dirs {
            if d.starts_with(&root) && d.is_dir() {
                self.expanded.insert(d.clone());
                self.dirs.entry(d.clone()).or_insert_with(|| read_dir(&d));
            }
        }
        self.dirty = true;
    }

    /// Read every shown folder again; rebuild the rows if anything changed.
    pub fn refresh(&mut self) {
        self.scanned = Instant::now();
        let Some(root) = self.root.clone() else {
            return;
        };
        let mut shown: Vec<PathBuf> = vec![root];
        shown.extend(self.expanded.iter().cloned());
        for p in shown {
            let new = read_dir(&p);
            let same = self
                .dirs
                .get(&p)
                .is_some_and(|old| old.entries == new.entries);
            if !same {
                self.dirs.insert(p, new);
                self.dirty = true;
            }
        }
        // Folders that vanished stop being expanded.
        let before = self.expanded.len();
        self.expanded.retain(|p| p.is_dir());
        if self.expanded.len() != before {
            self.dirty = true;
        }
    }

    pub fn collapse_all(&mut self) {
        self.expanded.clear();
        self.dirty = true;
    }

    fn toggle(&mut self, dir: &Path) {
        if !self.expanded.remove(dir) {
            self.expanded.insert(dir.to_path_buf());
            self.dirs
                .entry(dir.to_path_buf())
                .or_insert_with(|| read_dir(dir));
        }
        self.dirty = true;
    }

    fn rebuild(&mut self) {
        self.rows.clear();
        if let Some(root) = &self.root {
            push_rows(
                &self.dirs,
                &self.expanded,
                self.show_all,
                root,
                0,
                &mut self.rows,
            );
        }
        self.dirty = false;
    }

    /// Paths of the selected rows, in tree order.
    fn selection(rows: &[Row], selected: &HashSet<PathBuf>) -> Vec<usize> {
        rows.iter()
            .enumerate()
            .filter(|(_, r)| selected.contains(&r.path))
            .map(|(i, _)| i)
            .collect()
    }

    fn select_only(&mut self, rows: &[Row], i: usize) {
        self.selected.clear();
        self.selected.insert(rows[i].path.clone());
        self.anchor = Some(rows[i].path.clone());
        self.cursor = Some(rows[i].path.clone());
    }

    fn select_range(&mut self, rows: &[Row], to: usize) {
        let from = self
            .anchor
            .as_ref()
            .and_then(|a| rows.iter().position(|r| &r.path == a))
            .unwrap_or(to);
        let (lo, hi) = (from.min(to), from.max(to));
        self.selected = rows[lo..=hi].iter().map(|r| r.path.clone()).collect();
        self.cursor = Some(rows[to].path.clone());
    }

    /// `open` command for the openable files among `idx`.
    fn open_command(rows: &[Row], idx: &[usize]) -> Option<String> {
        let files: Vec<String> = idx
            .iter()
            .map(|&i| &rows[i])
            .filter(|r| !r.is_dir && r.kind.relevant())
            .map(|r| quoted(&r.path))
            .collect();
        (!files.is_empty()).then(|| format!("open {}", files.join(" ")))
    }

    /// `open` with one glob per structure extension found in `dir`.
    fn open_folder_command(&mut self, dir: &Path) -> Option<String> {
        let listing = self
            .dirs
            .entry(dir.to_path_buf())
            .or_insert_with(|| read_dir(dir));
        let mut exts: Vec<String> = Vec::new();
        for e in &listing.entries {
            if e.is_dir || !e.kind.is_model() {
                continue;
            }
            let lower = e.name.to_ascii_lowercase();
            // `x.pdb.gz` → `pdb.gz`.
            let ext = lower
                .strip_suffix(".gz")
                .map_or(lower.as_str(), |s| s)
                .rsplit_once('.')
                .map(|(_, ext)| {
                    if lower.ends_with(".gz") {
                        format!("{ext}.gz")
                    } else {
                        ext.to_string()
                    }
                });
            if let Some(ext) = ext {
                if !exts.contains(&ext) {
                    exts.push(ext);
                }
            }
        }
        if exts.is_empty() {
            return None;
        }
        // `[` is a glob metacharacter; `[[]` matches it literally.
        let base = dir.display().to_string().replace('[', "[[]");
        let patterns: Vec<String> = exts
            .iter()
            .map(|e| format!("\"{}/*.{e}\"", base.trim_end_matches(['/', '\\'])))
            .collect();
        Some(format!("open {}", patterns.join(" ")))
    }

    pub fn show(&mut self, ui: &mut egui::Ui, loaded: &HashSet<String>) -> Vec<Event> {
        let mut ev = Vec::new();
        if self.root.is_some() {
            if self.scanned.elapsed() >= REFRESH_EVERY && ui.ctx().input(|i| i.focused) {
                self.refresh();
            }
            ui.ctx().request_repaint_after(REFRESH_EVERY);
        }
        if self.dirty {
            self.rebuild();
        }
        // Keys go to the tree after a click in it, until a click elsewhere.
        if ui.input(|i| i.pointer.any_pressed()) {
            self.focused = ui.rect_contains_pointer(ui.max_rect());
        }

        self.title_row(ui, &mut ev);
        let Some(root) = self.root.clone() else {
            self.empty_state(ui, &mut ev);
            return ev;
        };

        // Section row with the folder's name.
        let name = root.file_name().map_or_else(
            || root.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(rect, 0.0, LIST_HOVER);
        }
        icons::paint(
            ui.painter(),
            if self.root_open {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            },
            Pos2::new(rect.left() + 14.0, rect.center().y),
            11.0,
            TEXT,
        );
        ui.painter().text(
            Pos2::new(rect.left() + 26.0, rect.center().y),
            Align2::LEFT_CENTER,
            name.to_uppercase(),
            FontId::new(11.0, theme::strong_family()),
            TEXT,
        );
        if resp.clicked() {
            self.root_open = !self.root_open;
        }
        resp.on_hover_text(root.display().to_string());
        if !self.root_open {
            return ev;
        }

        // Background: click clears the selection, right-click has the
        // folder-wide actions. Created before the rows, so rows win.
        let tree_rect = ui.available_rect_before_wrap();
        let bg = ui.interact(tree_rect, ui.scope_id().with("tree_bg"), Sense::click());
        if bg.clicked() {
            self.selected.clear();
        }
        bg.context_menu(|ui| self.folder_menu(ui, &mut ev));

        let rows = std::mem::take(&mut self.rows);
        if rows.is_empty() {
            let hidden = !self.show_all;
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(if hidden {
                            "No structures, maps or scripts in this folder.\nThe filter icon shows all files."
                        } else {
                            "This folder is empty."
                        })
                        .size(12.0)
                        .color(TEXT_WEAK),
                    )
                    .wrap(),
                );
            });
            self.rows = rows;
            return ev;
        }

        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("explorer_rows")
            .auto_shrink([false, false]);
        if let Some(i) = self.scroll_to.take() {
            // Keep the row with the keyboard cursor in view.
            let top = i as f32 * ROW_H;
            let (offset, height) = ui
                .data(|d| d.get_temp::<(f32, f32)>(ui.scope_id().with("explorer_view")))
                .unwrap_or((0.0, 0.0));
            if top < offset {
                scroll = scroll.vertical_scroll_offset(top);
            } else if top + ROW_H > offset + height {
                scroll = scroll.vertical_scroll_offset(top + ROW_H - height);
            }
        }
        let out = scroll.show_rows(ui, ROW_H, rows.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for i in range {
                self.row(ui, &rows, i, loaded, &mut ev);
            }
        });
        ui.data_mut(|d| {
            d.insert_temp(
                ui.scope_id().with("explorer_view"),
                (out.state.clamped_offset().y, out.inner_rect.height()),
            )
        });
        self.keys(ui, &rows, &mut ev);
        // Rows may have changed while handling clicks.
        if self.dirty {
            self.rows = Vec::new();
            ui.ctx().request_repaint();
        } else {
            self.rows = rows;
        }
        ev
    }

    fn title_row(&mut self, ui: &mut egui::Ui, ev: &mut Vec<Event>) {
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 35.0), Sense::hover());
        ui.painter().text(
            Pos2::new(rect.left() + 20.0, rect.center().y),
            Align2::LEFT_CENTER,
            "EXPLORER",
            FontId::new(11.0, theme::strong_family()),
            TEXT_WEAK,
        );
        // Actions fill in from the right, only when the title leaves room.
        if rect.width() < 200.0 {
            return;
        }
        let mut bar = ui.new_child(
            UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    Pos2::new(rect.left() + 86.0, rect.top()),
                    Pos2::new(rect.right() - 6.0, rect.bottom()),
                ))
                .layout(Layout::right_to_left(Align::Center)),
        );
        bar.spacing_mut().item_spacing.x = 0.0;
        if icons::icon_button(
            &mut bar,
            Icon::Funnel,
            if self.show_all {
                "Showing all files: show only files flexview can open"
            } else {
                "Showing files flexview can open: show all files"
            },
            self.show_all,
        )
        .clicked()
        {
            self.show_all = !self.show_all;
            self.dirty = true;
        }
        if self.root.is_some() {
            if icons::icon_button(&mut bar, Icon::CollapseAll, "Collapse all folders", false)
                .clicked()
            {
                self.collapse_all();
            }
            if icons::icon_button(
                &mut bar,
                Icon::Refresh,
                "Refresh (folders also update by themselves)",
                false,
            )
            .clicked()
            {
                self.refresh();
            }
        }
        if icons::icon_button(
            &mut bar,
            Icon::Download,
            "Fetch by PDB, AlphaFold DB or EMDB ID (Ctrl+F)",
            false,
        )
        .clicked()
        {
            ev.push(Event::FetchDialog);
        }
        if icons::icon_button(
            &mut bar,
            Icon::FolderOpen,
            "Open folder… (Ctrl+Shift+O)",
            false,
        )
        .clicked()
        {
            ev.push(Event::OpenFolderDialog);
        }
    }

    fn empty_state(&mut self, ui: &mut egui::Ui, ev: &mut Vec<Event>) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            ui.vertical(|ui| {
                ui.set_max_width(ui.available_width() - 20.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(
                            "No folder opened.\nOpen the folder with your designs to browse and open them here.",
                        )
                        .size(12.5)
                        .color(TEXT_WEAK),
                    )
                    .wrap(),
                );
                ui.add_space(10.0);
                if primary_button(ui, "Open Folder").clicked() {
                    ev.push(Event::OpenFolderDialog);
                }
                ui.add_space(4.0);
                if ui
                    .add_sized([ui.available_width(), 26.0], egui::Button::new("Fetch by ID…"))
                    .clicked()
                {
                    ev.push(Event::FetchDialog);
                }
                if !self.recent.is_empty() {
                    ui.add_space(14.0);
                    ui.label(theme::view_title("Recent"));
                    ui.add_space(2.0);
                    for p in self.recent.clone() {
                        let name = p
                            .file_name()
                            .map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned());
                        let parent = p
                            .parent()
                            .map(|d| d.display().to_string())
                            .unwrap_or_default();
                        let r = ui
                            .add(
                                egui::Label::new(
                                    egui::RichText::new(format!("{name}  ")).color(theme::ACCENT_TEXT),
                                )
                                .sense(Sense::click()),
                            )
                            .on_hover_text(p.display().to_string());
                        if r.clicked() {
                            ev.push(Event::Run(format!("cd {}", quoted(&p))));
                        }
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(parent).size(11.0).color(TEXT_FAINT),
                            )
                            .truncate(),
                        );
                        ui.add_space(3.0);
                    }
                }
            });
        });
    }

    fn row(
        &mut self,
        ui: &mut egui::Ui,
        rows: &[Row],
        i: usize,
        loaded: &HashSet<String>,
        ev: &mut Vec<Event>,
    ) {
        let row = &rows[i];
        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), Sense::click());
        let selected = self.selected.contains(&row.path);
        let painter = ui.painter();
        if selected {
            painter.rect_filled(
                rect,
                0.0,
                if self.focused {
                    ACCENT_DIM
                } else {
                    LIST_INACTIVE
                },
            );
        } else if resp.hovered() {
            painter.rect_filled(rect, 0.0, LIST_HOVER);
        }
        if selected && self.focused && self.cursor.as_ref() == Some(&row.path) {
            painter.rect_stroke(
                rect.shrink(0.5),
                CornerRadius::ZERO,
                egui::Stroke::new(1.0, ACCENT),
                egui::StrokeKind::Inside,
            );
        }
        // Indent guides.
        for d in 0..row.depth {
            let x = rect.left() + 14.0 + d as f32 * INDENT;
            painter.vline(
                x,
                rect.y_range(),
                egui::Stroke::new(1.0, Color32::from_rgb(52, 52, 52)),
            );
        }
        let x0 = rect.left() + 6.0 + row.depth as f32 * INDENT;
        let mut x = x0;
        if row.is_dir {
            icons::paint(
                painter,
                if row.expanded {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                },
                Pos2::new(x + 8.0, rect.center().y),
                11.0,
                TEXT_WEAK,
            );
            x += 18.0;
            icons::paint(
                painter,
                if row.expanded {
                    Icon::FolderOpen
                } else {
                    Icon::Folder
                },
                Pos2::new(x + 8.0, rect.center().y),
                15.0,
                Color32::from_rgb(190, 160, 105),
            );
        } else {
            x += 18.0;
            row.kind
                .paint_icon(painter, Pos2::new(x + 8.0, rect.center().y), 15.0);
        }
        x += 22.0;
        let in_scene = !row.is_dir && loaded.contains(&row.key);
        let color = if row.is_dir || row.kind.relevant() {
            TEXT
        } else {
            TEXT_FAINT
        };
        let right = rect.right() - if in_scene { 20.0 } else { 6.0 };
        let galley = painter.layout_no_wrap(
            row.name.clone(),
            FontId::proportional(13.0),
            if selected && self.focused {
                theme::TEXT_BRIGHT
            } else {
                color
            },
        );
        let clip = Rect::from_min_max(Pos2::new(x, rect.top()), Pos2::new(right, rect.bottom()));
        painter.with_clip_rect(clip).galley(
            Pos2::new(x, rect.center().y - galley.size().y / 2.0),
            galley,
            color,
        );
        if in_scene {
            painter.circle_filled(
                Pos2::new(rect.right() - 11.0, rect.center().y),
                3.0,
                theme::ACCENT_TEXT,
            );
        }

        let resp = if in_scene {
            resp.on_hover_text("Open in the viewer")
        } else {
            resp
        };

        // Selection and activation.
        if resp.secondary_clicked() && !selected {
            self.select_only(rows, i);
            self.focused = true;
        }
        if resp.clicked() {
            self.focused = true;
            let mods = ui.input(|i| i.modifiers);
            if mods.shift {
                self.select_range(rows, i);
            } else if mods.command {
                if !self.selected.remove(&row.path) {
                    self.selected.insert(row.path.clone());
                }
                self.anchor = Some(row.path.clone());
                self.cursor = Some(row.path.clone());
            } else {
                self.select_only(rows, i);
                // The second click of a double-click must not undo the first.
                if row.is_dir && !resp.double_clicked() {
                    let p = row.path.clone();
                    self.toggle(&p);
                }
            }
        }
        if resp.double_clicked() && !row.is_dir && row.kind.relevant() {
            if let Some(c) = Self::open_command(rows, &[i]) {
                ev.push(Event::Run(c));
            }
        }
        resp.context_menu(|ui| self.row_menu(ui, rows, i, ev));
    }

    fn keys(&mut self, ui: &mut egui::Ui, rows: &[Row], ev: &mut Vec<Event>) {
        if !self.focused || rows.is_empty() || ui.ctx().egui_wants_keyboard_input() {
            return;
        }
        let cur = self
            .cursor
            .as_ref()
            .and_then(|c| rows.iter().position(|r| &r.path == c));
        let (down, up, left, right, enter, home, end, shift_down, shift_up) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowLeft),
                i.consume_key(Modifiers::NONE, Key::ArrowRight),
                i.consume_key(Modifiers::NONE, Key::Enter),
                i.consume_key(Modifiers::NONE, Key::Home),
                i.consume_key(Modifiers::NONE, Key::End),
                i.consume_key(Modifiers::SHIFT, Key::ArrowDown),
                i.consume_key(Modifiers::SHIFT, Key::ArrowUp),
            )
        });
        let last = rows.len() - 1;
        let target = if down {
            Some(cur.map_or(0, |c| (c + 1).min(last)))
        } else if up {
            Some(cur.map_or(last, |c| c.saturating_sub(1)))
        } else if home {
            Some(0)
        } else if end {
            Some(last)
        } else {
            None
        };
        if let Some(t) = target {
            self.select_only(rows, t);
            self.scroll_to = Some(t);
        }
        if (shift_down || shift_up)
            && let Some(c) = cur
        {
            let t = if shift_down {
                (c + 1).min(last)
            } else {
                c.saturating_sub(1)
            };
            self.select_range(rows, t);
            self.scroll_to = Some(t);
        }
        if let Some(c) = cur {
            let row = &rows[c];
            if right && row.is_dir {
                if row.expanded {
                    if c < last && rows[c + 1].depth > row.depth {
                        self.select_only(rows, c + 1);
                        self.scroll_to = Some(c + 1);
                    }
                } else {
                    let p = row.path.clone();
                    self.toggle(&p);
                }
            }
            if left {
                if row.is_dir && row.expanded {
                    let p = row.path.clone();
                    self.toggle(&p);
                } else if let Some(parent) = rows[..c]
                    .iter()
                    .rposition(|r| r.is_dir && r.depth + 1 == row.depth)
                {
                    self.select_only(rows, parent);
                    self.scroll_to = Some(parent);
                }
            }
            if enter {
                let sel = Self::selection(rows, &self.selected);
                if let Some(cmd) = Self::open_command(rows, &sel) {
                    ev.push(Event::Run(cmd));
                } else if row.is_dir {
                    let p = row.path.clone();
                    self.toggle(&p);
                }
            }
        }
    }

    fn row_menu(&mut self, ui: &mut egui::Ui, rows: &[Row], i: usize, ev: &mut Vec<Event>) {
        let sel = {
            let s = Self::selection(rows, &self.selected);
            if s.is_empty() { vec![i] } else { s }
        };
        let paths: Vec<&Path> = sel.iter().map(|&k| rows[k].path.as_path()).collect();
        let n_open = sel
            .iter()
            .filter(|&&k| !rows[k].is_dir && rows[k].kind.relevant())
            .count();
        if n_open > 0 {
            let label = if n_open == 1 {
                "Open".to_string()
            } else {
                format!("Open {n_open} files")
            };
            if let Some(c) = Self::open_command(rows, &sel) {
                if ui.button(label).on_hover_text(&c).clicked() {
                    ui.close();
                    ev.push(Event::Run(c.clone()));
                }
                if ui
                    .button("Open to the side")
                    .on_hover_text("A new viewer next to the current one, to compare")
                    .clicked()
                {
                    ui.close();
                    ev.push(Event::RunToSide(c.clone()));
                }
                if ui
                    .button("Open in new viewer")
                    .on_hover_text("A new tab next to the current one, with only these files")
                    .clicked()
                {
                    ui.close();
                    ev.push(Event::RunInNewViewer(c));
                }
            }
        }
        if sel.len() == 1 && rows[i].is_dir {
            let dir = rows[i].path.clone();
            if let Some(c) = self.open_folder_command(&dir) {
                if ui
                    .button("Open all structures in folder")
                    .on_hover_text(&c)
                    .clicked()
                {
                    ui.close();
                    ev.push(Event::Run(c.clone()));
                }
                if ui.button("Open all structures in new viewer").clicked() {
                    ui.close();
                    ev.push(Event::RunInNewViewer(c));
                }
            }
            let cd = format!("cd {}", quoted(&dir));
            if ui
                .button("Open as project folder")
                .on_hover_text(&cd)
                .clicked()
            {
                ui.close();
                ev.push(Event::Run(cd));
            }
            if ui.button("Refresh").clicked() {
                ui.close();
                self.refresh();
            }
        }
        ui.separator();
        if ui.button("Copy path").clicked() {
            ui.close();
            ui.ctx().copy_text(
                paths
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
        }
        if let Some(root) = self.root.clone() {
            if ui.button("Copy relative path").clicked() {
                ui.close();
                ui.ctx().copy_text(
                    paths
                        .iter()
                        .map(|p| p.strip_prefix(&root).unwrap_or(p).display().to_string())
                        .collect::<Vec<_>>()
                        .join("\n"),
                );
            }
        }
        if ui
            .button("Insert path into command line")
            .on_hover_text("Appends the quoted path to the command line")
            .clicked()
        {
            ui.close();
            ev.push(Event::Insert(
                paths
                    .iter()
                    .map(|p| quoted(p))
                    .collect::<Vec<_>>()
                    .join(" "),
            ));
        }
        if ui.button(reveal_label()).clicked() {
            ui.close();
            reveal(paths[0]);
        }
    }

    fn folder_menu(&mut self, ui: &mut egui::Ui, ev: &mut Vec<Event>) {
        if ui.button("Open folder…").clicked() {
            ui.close();
            ev.push(Event::OpenFolderDialog);
        }
        if ui.button("Refresh").clicked() {
            ui.close();
            self.refresh();
        }
        if ui.button("Collapse all folders").clicked() {
            ui.close();
            self.collapse_all();
        }
        if ui.checkbox(&mut self.show_all, "Show all files").changed() {
            ui.close();
            self.dirty = true;
        }
        if let Some(root) = self.root.clone() {
            ui.separator();
            if ui.button(reveal_label()).clicked() {
                ui.close();
                reveal(&root);
            }
        }
    }
}

/// The blue button of VS Code's empty states.
pub fn primary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add_sized(
        [ui.available_width(), 26.0],
        egui::Button::new(egui::RichText::new(label).color(Color32::WHITE))
            .fill(ACCENT)
            .stroke(egui::Stroke::NONE),
    )
}

fn reveal_label() -> &'static str {
    if cfg!(windows) {
        "Reveal in File Explorer"
    } else if cfg!(target_os = "macos") {
        "Reveal in Finder"
    } else {
        "Open containing folder"
    }
}

/// Show `path` in the system file manager.
fn reveal(path: &Path) {
    let result = if cfg!(windows) {
        std::process::Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
            .spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn()
    } else {
        std::process::Command::new("xdg-open")
            .arg(path.parent().unwrap_or(path))
            .spawn()
    };
    let _ = result;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fv_explorer_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"x").unwrap();
    }

    #[test]
    fn kinds() {
        assert_eq!(FileKind::of("1A0M.PDB"), FileKind::Structure);
        assert_eq!(FileKind::of("x.cif.gz"), FileKind::Structure);
        assert_eq!(FileKind::of("emd_1.map"), FileKind::Map);
        assert_eq!(FileKind::of("run.npz"), FileKind::Design);
        assert_eq!(FileKind::of("s.fvs"), FileKind::Session);
        assert_eq!(FileKind::of("look.cxc"), FileKind::Script);
        assert_eq!(FileKind::of("scores.csv"), FileKind::Table);
        assert_eq!(FileKind::of("notes.txt"), FileKind::Other);
        assert_eq!(FileKind::of("README"), FileKind::Other);
        assert_eq!(FileKind::of("x.gz"), FileKind::Other);
    }

    #[test]
    fn natural_order() {
        let mut v = vec!["d_10.pdb", "d_2.pdb", "D_1.pdb", "d_02b.pdb", "d_02a.pdb"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            v,
            ["D_1.pdb", "d_2.pdb", "d_02a.pdb", "d_02b.pdb", "d_10.pdb"]
        );
    }

    #[test]
    fn tree_filters_sorts_and_expands() {
        let root = tmp("tree");
        touch(&root.join("b_10.pdb"));
        touch(&root.join("b_2.pdb"));
        touch(&root.join("notes.txt"));
        touch(&root.join(".hidden.pdb"));
        touch(&root.join("runs/r1/x.cif"));
        touch(&root.join("runs/readme.md"));
        let mut ex = Explorer::default();
        ex.set_root(Some(root.clone()));
        ex.rebuild();
        let names = |ex: &Explorer| ex.rows.iter().map(|r| r.name.clone()).collect::<Vec<_>>();
        // Folders first, only openable files, natural order, no dotfiles.
        assert_eq!(names(&ex), ["runs", "b_2.pdb", "b_10.pdb"]);
        ex.toggle(&root.join("runs"));
        ex.rebuild();
        assert_eq!(names(&ex), ["runs", "r1", "b_2.pdb", "b_10.pdb"]);
        assert_eq!(ex.rows[1].depth, 1);
        ex.toggle(&root.join("runs/r1"));
        ex.rebuild();
        assert_eq!(names(&ex)[2], "x.cif");
        assert_eq!(ex.rows[2].depth, 2);
        ex.show_all = true;
        ex.rebuild();
        assert!(names(&ex).contains(&"notes.txt".to_string()));
        assert!(names(&ex).contains(&".hidden.pdb".to_string()));
        ex.collapse_all();
        ex.show_all = false;
        ex.rebuild();
        assert_eq!(names(&ex), ["runs", "b_2.pdb", "b_10.pdb"]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn refresh_sees_new_files_and_dropped_folders() {
        let root = tmp("refresh");
        touch(&root.join("a.pdb"));
        touch(&root.join("sub/b.pdb"));
        let mut ex = Explorer::default();
        ex.set_root(Some(root.clone()));
        ex.toggle(&root.join("sub"));
        ex.rebuild();
        assert_eq!(ex.rows.len(), 3);
        touch(&root.join("c.pdb"));
        touch(&root.join("sub/d.pdb"));
        ex.refresh();
        assert!(ex.dirty);
        ex.rebuild();
        assert_eq!(ex.rows.len(), 5);
        std::fs::remove_dir_all(root.join("sub")).unwrap();
        ex.refresh();
        ex.rebuild();
        assert!(ex.expanded.is_empty());
        assert_eq!(ex.rows.len(), 2);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn commands() {
        let root = tmp("cmds");
        touch(&root.join("a.pdb"));
        touch(&root.join("b.pdb.gz"));
        touch(&root.join("c.cif"));
        touch(&root.join("d.txt"));
        let mut ex = Explorer::default();
        ex.set_root(Some(root.clone()));
        ex.rebuild();
        let cmd = ex.open_folder_command(&root).unwrap();
        assert!(cmd.starts_with("open \""));
        assert!(cmd.contains("/*.pdb\""), "{cmd}");
        assert!(cmd.contains("/*.pdb.gz\""), "{cmd}");
        assert!(cmd.contains("/*.cif\""), "{cmd}");
        assert!(!cmd.contains("txt"));
        let all: Vec<usize> = (0..ex.rows.len()).collect();
        let open = Explorer::open_command(&ex.rows, &all).unwrap();
        assert_eq!(open.matches('"').count(), 6);
        let empty = tmp("cmds_empty");
        assert!(ex.open_folder_command(&empty).is_none());
        std::fs::remove_dir_all(&root).ok();
        std::fs::remove_dir_all(&empty).ok();
    }

    #[test]
    fn quick_open_scan() {
        let root = tmp("scan");
        touch(&root.join("a.pdb"));
        touch(&root.join("x/y/z/deep.cif"));
        touch(&root.join(".git/hidden.pdb"));
        touch(&root.join("x/readme.md"));
        let mut found: Vec<String> = scan_files(&root, 100)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        found.sort();
        assert_eq!(found, ["a.pdb", "deep.cif"]);
        assert_eq!(scan_files(&root, 1).len(), 1);
        std::fs::remove_dir_all(&root).ok();
    }
}
