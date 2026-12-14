//! Viewer tabs: each tab is its own scene (models, camera, selection,
//! look, undo history), as an editor tab is its own file in VS Code, and
//! the tabs live in one or two side-by-side groups (split editor).
//!
//! The session always holds the scene of the *focused* group's active tab,
//! so every command, panel and widget works on "the viewer you are in"
//! without knowing about tabs. Everything else is parked here; the scene
//! shown in the other group is drawn from its parked state. Every change
//! to the structure follows one rule: park the session's state back into
//! its tab, edit the lists, load the state of the tab that should be
//! focused. The renderer keeps the GPU buffers of scenes it has drawn, so
//! going back to a tab rebuilds nothing.
//!
//! The strip: tabs with a close button, a "+" for a new viewer, drag to
//! reorder (or into the other group), middle-click or the button to close,
//! double-click to rename, a context menu, scrolling when there are too
//! many. Closed viewers can be brought back (Ctrl+Shift+T), so closing
//! never loses work.

use std::sync::Arc;

use eframe::egui::{self, Color32, CornerRadius, FontId, Key, Pos2, Rect, Sense, Stroke, Vec2};
use flexview_cmd::{ClusterMatrix, Session};
use flexview_core::{Scene, SceneUid};

use crate::icons::{self, Icon};
use crate::theme::{
    self, ACCENT, ACCENT_TEXT, BG, BORDER, PANEL, TEXT, TEXT_BRIGHT, TEXT_FAINT, TEXT_WEAK,
};

/// Viewers kept for "reopen closed viewer".
const KEEP_CLOSED: usize = 8;
/// Side-by-side groups at most.
pub const MAX_GROUPS: usize = 2;
const TAB_MIN_W: f32 = 96.0;
const TAB_MAX_W: f32 = 230.0;
const PLUS_W: f32 = 30.0;

/// State of a viewer that is not the one in the session.
pub struct ViewerTab {
    id: u64,
    /// 1 for the first viewer ever opened, and so on (titles of empty ones).
    number: u32,
    /// Chosen by the user (Rename).
    name: Option<String>,
    scene: Scene,
    undo: flexview_cmd::undo::UndoStack,
    cluster_matrix: Option<Arc<ClusterMatrix>>,
}

impl ViewerTab {
    fn new(id: u64, number: u32, scene: Scene) -> Self {
        ViewerTab {
            id,
            number,
            name: None,
            scene,
            undo: Default::default(),
            cluster_matrix: None,
        }
    }
}

/// What the strip shows for one tab.
pub struct TabView {
    pub id: u64,
    pub title: String,
    pub tooltip: String,
    pub models: usize,
    pub active: bool,
}

/// What the user did in a strip (`g` is the group, `i` the tab in it).
#[derive(Debug, PartialEq)]
pub enum TabEvent {
    Switch {
        g: usize,
        i: usize,
    },
    Close {
        g: usize,
        i: usize,
    },
    CloseOthers {
        g: usize,
        i: usize,
    },
    CloseRight {
        g: usize,
        i: usize,
    },
    New {
        g: usize,
    },
    Reopen,
    Rename {
        g: usize,
        i: usize,
        name: String,
    },
    Reorder {
        g: usize,
        from: usize,
        to: usize,
    },
    /// Dragged into the other group's strip.
    MoveTo {
        g: usize,
        i: usize,
        to: usize,
    },
    /// Context menu: into the other group (made if there is only one).
    ToSide {
        g: usize,
        i: usize,
    },
}

struct Group {
    tabs: Vec<ViewerTab>,
    active: usize,
    /// Horizontal scroll of the strip when the tabs do not fit.
    scroll: f32,
    scroll_to_active: bool,
}

impl Group {
    fn new(tab: ViewerTab) -> Self {
        Group {
            tabs: vec![tab],
            active: 0,
            scroll: 0.0,
            scroll_to_active: true,
        }
    }
}

pub struct Tabs {
    groups: Vec<Group>,
    /// The group whose active viewer is in the session.
    pub focused: usize,
    closed: Vec<ViewerTab>,
    next_id: u64,
    next_number: u32,
    /// Tab id and text while one is being renamed.
    renaming: Option<(u64, String)>,
    rename_fresh: bool,
}

impl Default for Tabs {
    fn default() -> Self {
        Tabs {
            groups: vec![Group::new(ViewerTab::new(1, 1, Scene::new()))],
            focused: 0,
            closed: Vec::new(),
            next_id: 2,
            next_number: 2,
            renaming: None,
            rename_fresh: false,
        }
    }
}

/// "1a0m.pdb", "design_1.pdb +11", or "Viewer 2" for an empty one.
fn auto_title(scene: &Scene, number: u32) -> String {
    let models = scene.models();
    match models.first() {
        None if number == 1 => "Viewer".to_string(),
        None => format!("Viewer {number}"),
        Some(m) if models.len() == 1 => m.structure.name.clone(),
        Some(m) => format!("{} +{}", m.structure.name, models.len() - 1),
    }
}

impl Tabs {
    /// Number of groups (1 or 2).
    pub fn groups(&self) -> usize {
        self.groups.len()
    }

    /// Tabs in all groups.
    pub fn total(&self) -> usize {
        self.groups.iter().map(|g| g.tabs.len()).sum()
    }

    pub fn len_in(&self, g: usize) -> usize {
        self.groups[g].tabs.len()
    }

    /// Index of the active tab in the focused group.
    pub fn active(&self) -> usize {
        self.groups[self.focused].active
    }

    pub fn can_reopen(&self) -> bool {
        !self.closed.is_empty()
    }

    /// The other group (when there are two).
    pub fn other(&self, g: usize) -> Option<usize> {
        (self.groups.len() == 2).then_some(1 - g)
    }

    /// The scene shown in group `g`, when it is not the focused one (that
    /// is in the session).
    pub fn parked_scene_mut(&mut self, g: usize) -> Option<&mut Scene> {
        if g == self.focused {
            return None;
        }
        let grp = self.groups.get_mut(g)?;
        grp.tabs.get_mut(grp.active).map(|t| &mut t.scene)
    }

    #[cfg(test)]
    pub fn parked_scene(&self, g: usize) -> Option<&Scene> {
        if g == self.focused {
            return None;
        }
        let grp = &self.groups[g];
        grp.tabs.get(grp.active).map(|t| &t.scene)
    }

    // ---------------------------------------------- Moving state in and out

    /// Put the session's viewer back into its tab (the session keeps an
    /// empty placeholder until `load`).
    fn park(&mut self, session: &mut Session) {
        let (g, i) = (self.focused, self.groups[self.focused].active);
        self.swap(g, i, session);
    }

    /// Focus tab `i` of group `g`: its state goes into the session.
    fn load(&mut self, g: usize, i: usize, session: &mut Session) {
        self.focused = g;
        self.groups[g].active = i;
        self.groups[g].scroll_to_active = true;
        self.swap(g, i, session);
    }

    /// Swap the session's per-viewer state with that parked in a tab.
    fn swap(&mut self, g: usize, i: usize, session: &mut Session) {
        let t = &mut self.groups[g].tabs[i];
        std::mem::swap(&mut session.scene, &mut t.scene);
        std::mem::swap(&mut session.undo, &mut t.undo);
        std::mem::swap(&mut session.cluster_matrix, &mut t.cluster_matrix);
    }

    fn make_tab(&mut self, graphics: flexview_core::Graphics) -> ViewerTab {
        let mut scene = Scene::new();
        scene.graphics = graphics;
        let tab = ViewerTab::new(self.next_id, self.next_number, scene);
        self.next_id += 1;
        self.next_number += 1;
        tab
    }

    // ------------------------------------------------------------- Queries

    pub fn views(&self, session: &Session, g: usize) -> Vec<TabView> {
        let grp = &self.groups[g];
        grp.tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let in_session = g == self.focused && i == grp.active;
                let scene = if in_session { &session.scene } else { &t.scene };
                let title = t
                    .name
                    .clone()
                    .unwrap_or_else(|| auto_title(scene, t.number));
                let models = scene.models();
                let mut tooltip = title.clone();
                if t.name.is_some() || models.len() > 1 {
                    tooltip = format!(
                        "{title}\n{} model{}",
                        models.len(),
                        if models.len() == 1 { "" } else { "s" }
                    );
                }
                for m in models.iter().take(12) {
                    tooltip.push_str(&format!("\n{} {}", m.id, m.structure.name));
                }
                if models.len() > 12 {
                    tooltip.push_str(&format!("\n… {} more", models.len() - 12));
                }
                TabView {
                    id: t.id,
                    title,
                    tooltip,
                    models: models.len(),
                    active: i == grp.active,
                }
            })
            .collect()
    }

    /// Title of the focused viewer.
    pub fn focused_title(&self, session: &Session) -> String {
        self.views(session, self.focused)
            .into_iter()
            .find(|v| v.active)
            .map(|v| v.title)
            .unwrap_or_default()
    }

    // ----------------------------------------------------------- Operations

    /// Show tab `i` of group `g` and focus that group.
    pub fn focus_tab(&mut self, g: usize, i: usize, session: &mut Session) -> bool {
        if g >= self.groups.len() || i >= self.groups[g].tabs.len() {
            return false;
        }
        if g == self.focused && i == self.groups[g].active {
            return false;
        }
        self.park(session);
        self.load(g, i, session);
        true
    }

    /// Focus group `g` (its active tab).
    pub fn focus_group(&mut self, g: usize, session: &mut Session) -> bool {
        match self.groups.get(g) {
            Some(grp) => {
                let i = grp.active;
                self.focus_tab(g, i, session)
            }
            None => false,
        }
    }

    /// A new, empty viewer right of the active one in the focused group; it
    /// keeps the look (background, lighting) of the current one.
    pub fn new_tab(&mut self, session: &mut Session) {
        let g = self.focused;
        self.new_tab_in(g, session);
    }

    pub fn new_tab_in(&mut self, g: usize, session: &mut Session) {
        let graphics = session.scene.graphics;
        let tab = self.make_tab(graphics);
        self.park(session);
        let at = self.groups[g].active + 1;
        self.groups[g].tabs.insert(at, tab);
        self.load(g, at, session);
    }

    /// Split the editor: an empty viewer in a second group, focused. With
    /// two groups already, a new viewer in the other one.
    pub fn split(&mut self, session: &mut Session) {
        if self.groups.len() < MAX_GROUPS {
            let graphics = session.scene.graphics;
            let tab = self.make_tab(graphics);
            self.park(session);
            self.groups.push(Group::new(tab));
            let g = self.groups.len() - 1;
            self.load(g, 0, session);
        } else {
            let other = 1 - self.focused;
            self.new_tab_in(other, session);
        }
    }

    /// Join the groups: all tabs into the first, the focused viewer stays
    /// the one shown.
    pub fn unsplit(&mut self, session: &mut Session) {
        if self.groups.len() < 2 {
            return;
        }
        let (fg, fi) = (self.focused, self.groups[self.focused].active);
        self.park(session);
        let second = self.groups.remove(1);
        let offset = self.groups[0].tabs.len();
        self.groups[0].tabs.extend(second.tabs);
        let i = if fg == 0 { fi } else { offset + fi };
        self.load(0, i, session);
    }

    /// Move a tab to another group (made if `to` is the next free one).
    /// A group left empty goes away. The moved viewer is shown and focused.
    pub fn move_tab(&mut self, g: usize, i: usize, to: usize, session: &mut Session) {
        if g >= self.groups.len() || i >= self.groups[g].tabs.len() || to > self.groups.len() {
            return;
        }
        if to >= MAX_GROUPS || (to < self.groups.len() && to == g) {
            return;
        }
        self.park(session);
        let tab = self.groups[g].tabs.remove(i);
        let id = tab.id;
        // Fix the source group's active tab.
        {
            let grp = &mut self.groups[g];
            if i < grp.active {
                grp.active -= 1;
            }
            grp.active = grp.active.min(grp.tabs.len().saturating_sub(1));
        }
        let mut to = to;
        if to == self.groups.len() {
            // The new group takes the tab.
            self.groups.push(Group {
                tabs: Vec::new(),
                active: 0,
                scroll: 0.0,
                scroll_to_active: true,
            });
        }
        self.groups[to].tabs.push(tab);
        // Drop the source group if it is empty now.
        if self.groups[g].tabs.is_empty() {
            self.groups.remove(g);
            if to > g {
                to -= 1;
            }
        }
        let at = self.groups[to]
            .tabs
            .iter()
            .position(|t| t.id == id)
            .unwrap_or(0);
        self.load(to, at, session);
    }

    /// Move to the other group; a second group is made when there is none.
    pub fn move_to_side(&mut self, g: usize, i: usize, session: &mut Session) {
        // The only tab of a lone group has no side to go to.
        if self.groups.len() == 1 && self.groups[0].tabs.len() == 1 {
            return;
        }
        let to = if self.groups.len() == 2 { 1 - g } else { 1 };
        self.move_tab(g, i, to, session);
    }

    /// Close tab `i` of group `g`. The last tab stays; a group left empty
    /// goes away. Returns the scene to forget in the renderer.
    pub fn close(&mut self, g: usize, i: usize, session: &mut Session) -> Option<SceneUid> {
        if self.total() <= 1 || g >= self.groups.len() || i >= self.groups[g].tabs.len() {
            return None;
        }
        // Remember which tab to show afterwards (by id: indices shift).
        let focus_id = {
            let grp = &self.groups[self.focused];
            grp.tabs[grp.active].id
        };
        self.park(session);
        let tab = self.groups[g].tabs.remove(i);
        let uid = tab.scene.uid();
        let closed_id = tab.id;
        self.closed.push(tab);
        if self.closed.len() > KEEP_CLOSED {
            self.closed.remove(0);
        }
        {
            let grp = &mut self.groups[g];
            if i < grp.active {
                grp.active -= 1;
            }
            grp.active = grp.active.min(grp.tabs.len().saturating_sub(1));
        }
        if self.groups[g].tabs.is_empty() {
            self.groups.remove(g);
        }
        // Back to the viewer that was focused, or its neighbor.
        let found = self.groups.iter().enumerate().find_map(|(gi, grp)| {
            grp.tabs
                .iter()
                .position(|t| t.id == focus_id)
                .map(|ti| (gi, ti))
        });
        let (fg, fi) = match found {
            Some(p) if focus_id != closed_id => p,
            _ => {
                // The focused viewer was closed: its group's new active tab,
                // else whatever group remains.
                let fg = g.min(self.groups.len() - 1);
                (fg, self.groups[fg].active)
            }
        };
        self.load(fg, fi, session);
        Some(uid)
    }

    pub fn reopen(&mut self, session: &mut Session) -> bool {
        let Some(tab) = self.closed.pop() else {
            return false;
        };
        self.park(session);
        let g = self.focused;
        let at = self.groups[g].active + 1;
        self.groups[g].tabs.insert(at, tab);
        self.load(g, at, session);
        true
    }

    /// Next or previous tab in the focused group, wrapping.
    pub fn cycle(&mut self, delta: isize, session: &mut Session) -> bool {
        let g = self.focused;
        let n = self.groups[g].tabs.len() as isize;
        let i = (self.groups[g].active as isize + delta).rem_euclid(n) as usize;
        self.focus_tab(g, i, session)
    }

    pub fn rename(&mut self, g: usize, i: usize, name: String) {
        if let Some(t) = self.groups.get_mut(g).and_then(|grp| grp.tabs.get_mut(i)) {
            let name = name.trim().to_string();
            t.name = (!name.is_empty()).then_some(name);
        }
    }

    pub fn reorder(&mut self, g: usize, from: usize, to: usize) {
        let grp = &mut self.groups[g];
        if from >= grp.tabs.len() || to >= grp.tabs.len() || from == to {
            return;
        }
        let t = grp.tabs.remove(from);
        grp.tabs.insert(to, t);
        // Follow the active tab.
        if grp.active == from {
            grp.active = to;
        } else if from < grp.active && to >= grp.active {
            grp.active -= 1;
        } else if from > grp.active && to <= grp.active {
            grp.active += 1;
        }
    }

    pub fn start_rename(&mut self, id: u64, current: &str) {
        self.renaming = Some((id, current.to_string()));
        self.rename_fresh = true;
    }

    // ----------------------------------------------------------- Strip

    fn tab_width(ui: &egui::Ui, title: &str) -> f32 {
        let w = ui.fonts_mut(|f| {
            f.layout_no_wrap(title.to_string(), FontId::proportional(13.0), TEXT)
                .size()
                .x
        });
        (14.0 + 16.0 + 7.0 + w + 8.0 + 22.0).clamp(TAB_MIN_W, TAB_MAX_W)
    }

    /// Width the strip wants (tabs and the "+"), for the layout around it.
    pub fn wanted_width(&self, ui: &egui::Ui, views: &[TabView]) -> f32 {
        views
            .iter()
            .map(|v| Self::tab_width(ui, &v.title))
            .sum::<f32>()
            + PLUS_W
    }

    /// Draw the strip of group `g` in `area` (the height of the tab bar).
    /// `focused` says whether this is the group commands act on (its
    /// active tab gets the accent line); `strips` are the areas of all
    /// strips, to drag tabs between them.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        g: usize,
        area: Rect,
        views: &[TabView],
        focused: bool,
        strips: &[Rect],
    ) -> Vec<TabEvent> {
        let mut events = Vec::new();
        let mut widths: Vec<f32> = views
            .iter()
            .map(|v| Self::tab_width(ui, &v.title))
            .collect();
        let total: f32 = widths.iter().sum();
        let overflow = total + PLUS_W > area.width();
        // Squeeze the tabs down to the minimum first, then scroll.
        if overflow {
            let room = (area.width() - PLUS_W).max(0.0);
            let k = (room / total).clamp(TAB_MIN_W / TAB_MAX_W, 1.0);
            for w in &mut widths {
                *w = (*w * k).max(TAB_MIN_W);
            }
        }
        let total: f32 = widths.iter().sum();
        let tabs_area = if overflow {
            Rect::from_min_max(area.min, Pos2::new(area.right() - PLUS_W, area.bottom()))
        } else {
            area
        };
        let max_scroll = (total - tabs_area.width()).max(0.0);
        let active = self.groups[g].active;
        let mut scroll = self.groups[g].scroll;
        if ui.rect_contains_pointer(area) {
            let d = ui.input(|i| i.smooth_scroll_delta);
            scroll -= d.x + d.y;
        }
        if self.groups[g].scroll_to_active {
            self.groups[g].scroll_to_active = false;
            let start: f32 = widths[..active.min(widths.len())].iter().sum();
            let end = start + widths.get(active).copied().unwrap_or(0.0);
            if start < scroll {
                scroll = start;
            } else if end > scroll + tabs_area.width() {
                scroll = end - tabs_area.width();
            }
        }
        let scroll = scroll.clamp(0.0, max_scroll);
        self.groups[g].scroll = scroll;

        let painter = ui.painter().with_clip_rect(tabs_area);
        let mut x = area.left() - scroll;
        let n = views.len();
        // Where each tab starts, for drag targets.
        let starts: Vec<f32> = {
            let mut s = Vec::with_capacity(n);
            let mut acc = area.left() - scroll;
            for w in &widths {
                s.push(acc);
                acc += w;
            }
            s
        };
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let groups = self.groups.len();
        for (i, v) in views.iter().enumerate() {
            let w = widths[i];
            let rect = Rect::from_min_size(Pos2::new(x, area.top()), Vec2::new(w, area.height()));
            x += w;
            let visible = rect.intersect(tabs_area);
            if !visible.is_positive() {
                continue;
            }
            let renaming = self.renaming.as_ref().is_some_and(|(id, _)| *id == v.id);
            let resp = ui.interact(
                visible,
                egui::Id::unique(("viewer_tab", v.id)),
                if renaming {
                    Sense::hover()
                } else {
                    Sense::click_and_drag()
                },
            );
            let can_close = self.total() > 1;
            let close_rect = Rect::from_center_size(
                Pos2::new(rect.right() - 17.0, rect.center().y),
                Vec2::splat(18.0),
            );
            let close_resp = (can_close && !renaming).then(|| {
                ui.interact(
                    close_rect.intersect(tabs_area),
                    egui::Id::unique(("viewer_tab_close", v.id)),
                    Sense::click(),
                )
            });
            let hovered = resp.hovered() || close_resp.as_ref().is_some_and(|r| r.hovered());
            let dragging = resp.dragged();
            let fill = if v.active {
                BG
            } else if dragging {
                theme::LIST_INACTIVE
            } else if hovered {
                theme::LIST_HOVER
            } else {
                PANEL
            };
            painter.rect_filled(rect, 0.0, fill);
            painter.vline(rect.right() - 0.5, rect.y_range(), Stroke::new(1.0, BORDER));
            if v.active {
                // The accent marks the group commands act on.
                painter.hline(
                    rect.x_range(),
                    rect.top() + 0.5,
                    Stroke::new(
                        1.0,
                        if focused {
                            ACCENT
                        } else {
                            theme::WIDGET_BORDER
                        },
                    ),
                );
            }
            icons::paint(
                &painter,
                Icon::Models,
                Pos2::new(rect.left() + 14.0 + 8.0, rect.center().y + 0.5),
                15.0,
                if v.active && focused {
                    ACCENT_TEXT
                } else if v.models > 0 {
                    TEXT_WEAK
                } else {
                    TEXT_FAINT
                },
            );
            let text_left = rect.left() + 14.0 + 16.0 + 7.0;
            let text_right = rect.right() - if can_close { 26.0 } else { 10.0 };
            let color = if v.active && focused {
                TEXT_BRIGHT
            } else if v.active || hovered {
                TEXT
            } else {
                TEXT_WEAK
            };
            if renaming {
                let edit_rect = Rect::from_min_max(
                    Pos2::new(text_left - 3.0, rect.top() + 6.0),
                    Pos2::new(rect.right() - 8.0, rect.bottom() - 6.0),
                );
                self.rename_edit(ui, edit_rect, g, i, &mut events);
            } else {
                let galley =
                    painter.layout_no_wrap(v.title.clone(), FontId::proportional(13.0), color);
                painter
                    .with_clip_rect(
                        Rect::from_min_max(
                            Pos2::new(text_left, rect.top()),
                            Pos2::new(text_right, rect.bottom()),
                        )
                        .intersect(tabs_area),
                    )
                    .galley(
                        Pos2::new(text_left, rect.center().y - galley.size().y / 2.0 + 0.5),
                        galley,
                        color,
                    );
            }
            if let Some(cr) = &close_resp {
                if v.active || hovered || dragging {
                    if cr.hovered() {
                        painter.rect_filled(
                            close_rect,
                            CornerRadius::same(4),
                            Color32::from_white_alpha(28),
                        );
                    }
                    icons::paint(&painter, Icon::Close, close_rect.center(), 11.0, color);
                }
                if cr.clicked() {
                    events.push(TabEvent::Close { g, i });
                }
            }
            if !renaming {
                // Pressing a tab shows it, and focuses its group even when
                // it is the active one of the other group.
                if (resp.clicked() || resp.drag_started()) && !(v.active && focused) {
                    events.push(TabEvent::Switch { g, i });
                }
                if resp.middle_clicked() && can_close {
                    events.push(TabEvent::Close { g, i });
                }
                if resp.double_clicked() {
                    self.start_rename(v.id, &v.title);
                }
                if dragging {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    if let Some(p) = pointer {
                        // Over the other group's strip: move there.
                        let other = (0..groups)
                            .find(|&o| o != g && strips.get(o).is_some_and(|r| r.contains(p)));
                        if let Some(to) = other {
                            events.push(TabEvent::MoveTo { g, i, to });
                        } else if strips.get(g).is_some_and(|r| r.contains(p)) {
                            // Move past the neighbor when the pointer crosses it.
                            let target = (0..n)
                                .find(|&j| p.x < starts[j] + widths[j])
                                .unwrap_or(n - 1);
                            if target != i {
                                events.push(TabEvent::Reorder {
                                    g,
                                    from: i,
                                    to: target,
                                });
                            }
                        }
                    }
                }
                let resp = resp.on_hover_text(&v.tooltip);
                let can_reopen = !self.closed.is_empty();
                let id = v.id;
                let title = v.title.clone();
                let mut rename = false;
                let side_label = if groups == 2 {
                    if g == 0 {
                        "Move to the right group"
                    } else {
                        "Move to the left group"
                    }
                } else {
                    "Open to the side"
                };
                let can_side = !(groups == 1 && n == 1);
                resp.context_menu(|ui| {
                    if ui.button("New viewer").clicked() {
                        ui.close();
                        events.push(TabEvent::New { g });
                    }
                    ui.add_enabled_ui(can_side, |ui| {
                        if ui.button(side_label).clicked() {
                            ui.close();
                            events.push(TabEvent::ToSide { g, i });
                        }
                    });
                    if ui.button("Rename…").clicked() {
                        ui.close();
                        rename = true;
                    }
                    ui.separator();
                    ui.add_enabled_ui(can_close, |ui| {
                        if ui.button("Close").clicked() {
                            ui.close();
                            events.push(TabEvent::Close { g, i });
                        }
                        ui.add_enabled_ui(n > 1, |ui| {
                            if ui.button("Close others").clicked() {
                                ui.close();
                                events.push(TabEvent::CloseOthers { g, i });
                            }
                        });
                        ui.add_enabled_ui(i + 1 < n, |ui| {
                            if ui.button("Close to the right").clicked() {
                                ui.close();
                                events.push(TabEvent::CloseRight { g, i });
                            }
                        });
                    });
                    ui.add_enabled_ui(can_reopen, |ui| {
                        if ui.button("Reopen closed viewer").clicked() {
                            ui.close();
                            events.push(TabEvent::Reopen);
                        }
                    });
                });
                if rename {
                    self.start_rename(id, &title);
                }
            }
        }

        // The "+": right after the last tab, or pinned at the end when scrolling.
        let plus_rect = if overflow {
            Rect::from_min_max(Pos2::new(area.right() - PLUS_W, area.top()), area.max)
        } else {
            Rect::from_min_size(Pos2::new(x, area.top()), Vec2::new(PLUS_W, area.height()))
        };
        if overflow {
            ui.painter().rect_filled(plus_rect, 0.0, PANEL);
        }
        let plus = ui.interact(
            plus_rect,
            egui::Id::unique(("viewer_tab_new", g)),
            Sense::click(),
        );
        if plus.hovered() {
            ui.painter().rect_filled(
                Rect::from_center_size(plus_rect.center(), Vec2::new(24.0, 24.0)),
                CornerRadius::same(4),
                Color32::from_white_alpha(22),
            );
        }
        icons::paint(
            ui.painter(),
            Icon::Plus,
            plus_rect.center(),
            14.0,
            if plus.hovered() {
                TEXT_BRIGHT
            } else {
                TEXT_WEAK
            },
        );
        if plus
            .on_hover_text("New viewer (Ctrl+T)\nEach viewer has its own models, camera and look")
            .clicked()
        {
            events.push(TabEvent::New { g });
        }
        events
    }

    fn rename_edit(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        g: usize,
        index: usize,
        events: &mut Vec<TabEvent>,
    ) {
        let Some((_, buf)) = self.renaming.as_mut() else {
            return;
        };
        let edit_id = egui::Id::unique("viewer_tab_rename");
        let resp = ui.put(
            rect,
            egui::TextEdit::singleline(buf)
                .id(edit_id)
                .font(FontId::proportional(13.0))
                .margin(egui::Margin::symmetric(4, 2))
                .desired_width(rect.width()),
        );
        if self.rename_fresh {
            self.rename_fresh = false;
            resp.request_focus();
            if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), edit_id) {
                let end = egui::text::CCursor::new(buf.chars().count());
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        end,
                    )));
                state.store(ui.ctx(), edit_id);
            }
            return;
        }
        let escape = ui.input(|i| i.key_pressed(Key::Escape));
        let enter = ui.input(|i| i.key_pressed(Key::Enter));
        if escape {
            self.renaming = None;
        } else if enter || resp.lost_focus() {
            let name = buf.clone();
            self.renaming = None;
            events.push(TabEvent::Rename { g, i: index, name });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sess() -> Session {
        let mut s = Session::new();
        s.cwd = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata"));
        s
    }

    fn titles(t: &Tabs, s: &Session, g: usize) -> Vec<String> {
        t.views(s, g).into_iter().map(|v| v.title).collect()
    }

    #[test]
    fn viewers_keep_their_own_scenes() {
        let mut s = sess();
        let mut t = Tabs::default();
        flexview_cmd::run(&mut s, "open 1a0m.pdb").unwrap();
        let first = s.scene.uid();
        t.new_tab(&mut s);
        assert_eq!(t.total(), 2);
        assert_eq!(t.active(), 1);
        assert!(s.scene.models().is_empty(), "a new viewer is empty");
        assert_ne!(s.scene.uid(), first);
        flexview_cmd::run(&mut s, "open 3fx2.pdb").unwrap();
        // Both have a model #1.
        assert_eq!(s.scene.models()[0].id.to_string(), "#1");
        assert!(t.focus_tab(0, 0, &mut s));
        assert_eq!(s.scene.uid(), first);
        assert_eq!(s.scene.models()[0].structure.name, "1a0m.pdb");
        assert_eq!(titles(&t, &s, 0), ["1a0m.pdb", "3fx2.pdb"]);
        // Closing the active one shows its neighbor; closing is undoable.
        let gone = t.close(0, 0, &mut s).unwrap();
        assert_eq!(gone, first);
        assert_eq!(t.total(), 1);
        assert_eq!(s.scene.models()[0].structure.name, "3fx2.pdb");
        assert!(t.close(0, 0, &mut s).is_none(), "the last viewer stays");
        assert!(t.reopen(&mut s));
        assert_eq!(t.total(), 2);
        assert_eq!(s.scene.uid(), first);
        assert_eq!(s.scene.models()[0].structure.name, "1a0m.pdb");
    }

    #[test]
    fn reorder_follows_the_active_tab() {
        let mut s = sess();
        let mut t = Tabs::default();
        t.new_tab(&mut s);
        t.new_tab(&mut s);
        assert_eq!(t.active(), 2);
        let ids: Vec<u64> = t.views(&s, 0).iter().map(|v| v.id).collect();
        t.reorder(0, 2, 0);
        assert_eq!(t.active(), 0);
        let after: Vec<u64> = t.views(&s, 0).iter().map(|v| v.id).collect();
        assert_eq!(after, [ids[2], ids[0], ids[1]]);
        t.reorder(0, 0, 2);
        assert_eq!(t.active(), 2);
        // Moving another tab across the active one shifts it.
        t.focus_tab(0, 1, &mut s);
        t.reorder(0, 0, 2);
        assert_eq!(t.active(), 0);
        t.rename(0, 0, "  binders ".into());
        assert_eq!(t.views(&s, 0)[0].title, "binders");
        t.rename(0, 0, " ".into());
        assert_ne!(t.views(&s, 0)[0].title, "");
        // Cycling wraps.
        t.cycle(-1, &mut s);
        assert_eq!(t.active(), 2);
        t.cycle(1, &mut s);
        assert_eq!(t.active(), 0);
    }

    #[test]
    fn titles_of_empty_and_multi_model_viewers() {
        let mut s = sess();
        let mut t = Tabs::default();
        assert_eq!(t.views(&s, 0)[0].title, "Viewer");
        t.new_tab(&mut s);
        assert_eq!(t.views(&s, 0)[1].title, "Viewer 2");
        flexview_cmd::run(&mut s, "open 1a0m.pdb 3fx2.pdb").unwrap();
        assert_eq!(t.views(&s, 0)[1].title, "1a0m.pdb +1");
    }

    #[test]
    fn side_by_side_groups() {
        let mut s = sess();
        let mut t = Tabs::default();
        flexview_cmd::run(&mut s, "open 1a0m.pdb").unwrap();
        let left = s.scene.uid();
        // Split: an empty viewer on the right, focused; the left one is parked
        // and can be drawn from there.
        t.split(&mut s);
        assert_eq!((t.groups(), t.focused), (2, 1));
        assert!(s.scene.models().is_empty());
        assert_eq!(t.parked_scene(0).unwrap().uid(), left);
        assert!(t.parked_scene(1).is_none());
        flexview_cmd::run(&mut s, "open 3fx2.pdb").unwrap();
        assert_eq!(titles(&t, &s, 0), ["1a0m.pdb"]);
        assert_eq!(titles(&t, &s, 1), ["3fx2.pdb"]);
        // Clicking in the left group focuses it; commands now act on it.
        assert!(t.focus_group(0, &mut s));
        assert_eq!(s.scene.uid(), left);
        assert_eq!(
            t.parked_scene(1).unwrap().models()[0].structure.name,
            "3fx2.pdb"
        );
        // Moving the left viewer to the right group empties the left one,
        // which goes away; both viewers are tabs of one group then.
        t.move_tab(0, 0, 1, &mut s);
        assert_eq!(t.groups(), 1);
        assert_eq!(titles(&t, &s, 0), ["3fx2.pdb", "1a0m.pdb"]);
        assert_eq!(s.scene.uid(), left);
        // To the side: a new group again, the moved viewer focused.
        t.focus_tab(0, 0, &mut s);
        t.move_to_side(0, 0, &mut s);
        assert_eq!(t.groups(), 2);
        assert_eq!(titles(&t, &s, 0), ["1a0m.pdb"]);
        assert_eq!(titles(&t, &s, 1), ["3fx2.pdb"]);
        assert_eq!(t.focused, 1);
        assert_eq!(s.scene.models()[0].structure.name, "3fx2.pdb");
        // Unsplit keeps the focused viewer showing.
        t.unsplit(&mut s);
        assert_eq!(t.groups(), 1);
        assert_eq!(titles(&t, &s, 0), ["1a0m.pdb", "3fx2.pdb"]);
        assert_eq!(s.scene.models()[0].structure.name, "3fx2.pdb");
    }

    #[test]
    fn closing_in_groups() {
        let mut s = sess();
        let mut t = Tabs::default();
        flexview_cmd::run(&mut s, "open 1a0m.pdb").unwrap();
        t.split(&mut s);
        flexview_cmd::run(&mut s, "open 3fx2.pdb").unwrap();
        t.new_tab(&mut s);
        flexview_cmd::run(&mut s, "open 9rsa.cif").unwrap();
        assert_eq!(titles(&t, &s, 1), ["3fx2.pdb", "9rsa.cif"]);
        // Closing a tab of the unfocused group keeps the focus where it is.
        t.close(0, 0, &mut s).unwrap();
        assert_eq!(t.groups(), 1, "the emptied group is gone");
        assert_eq!(t.focused, 0);
        assert_eq!(s.scene.models()[0].structure.name, "9rsa.cif");
        assert_eq!(titles(&t, &s, 0), ["3fx2.pdb", "9rsa.cif"]);
        assert!(t.reopen(&mut s));
        assert_eq!(s.scene.models()[0].structure.name, "1a0m.pdb");
        // Closing the focused tab in the left group when two exist.
        t.move_to_side(0, 2, &mut s);
        assert_eq!(t.groups(), 2);
        assert_eq!(t.focused, 1);
        t.close(1, 0, &mut s).unwrap();
        assert_eq!(t.groups(), 1);
        assert_eq!(t.total(), 2);
    }
}
