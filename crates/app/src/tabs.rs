//! Viewer tabs: each tab is its own scene (models, camera, selection,
//! look, undo history), as an editor tab is its own file in VS Code.
//!
//! The session always holds the scene of the active tab, so every command,
//! panel and widget works on "the viewer that is open" without knowing
//! about tabs. The other tabs keep their state parked here; switching swaps
//! the state in and out (no copying). The renderer keeps the GPU buffers of
//! scenes it has drawn, so going back to a tab rebuilds nothing.
//!
//! The strip: tabs with a close button, a "+" for a new viewer, drag to
//! reorder, middle-click or the button to close, double-click to rename,
//! a context menu, scrolling when there are too many. Closed viewers can be
//! brought back (Ctrl+Shift+T), so closing never loses work.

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
const TAB_MIN_W: f32 = 96.0;
const TAB_MAX_W: f32 = 230.0;
const PLUS_W: f32 = 30.0;

/// State of a viewer that is not showing (or a placeholder while it is).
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

/// What the user did in the strip.
#[derive(Debug, PartialEq)]
pub enum TabEvent {
    Switch(usize),
    Close(usize),
    CloseOthers(usize),
    CloseRight(usize),
    New,
    Reopen,
    Rename(usize, String),
    Reorder { from: usize, to: usize },
}

pub struct Tabs {
    tabs: Vec<ViewerTab>,
    pub active: usize,
    closed: Vec<ViewerTab>,
    next_id: u64,
    next_number: u32,
    /// Horizontal scroll of the strip when the tabs do not fit.
    scroll: f32,
    scroll_to_active: bool,
    /// Tab id and text while one is being renamed.
    renaming: Option<(u64, String)>,
    rename_fresh: bool,
}

impl Default for Tabs {
    fn default() -> Self {
        Tabs {
            tabs: vec![ViewerTab::new(1, 1, Scene::new())],
            active: 0,
            closed: Vec::new(),
            next_id: 2,
            next_number: 2,
            scroll: 0.0,
            scroll_to_active: false,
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
    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn can_reopen(&self) -> bool {
        !self.closed.is_empty()
    }

    /// Swap the session's per-viewer state with that parked in tab `i`.
    fn swap(&mut self, i: usize, session: &mut Session) {
        let t = &mut self.tabs[i];
        std::mem::swap(&mut session.scene, &mut t.scene);
        std::mem::swap(&mut session.undo, &mut t.undo);
        std::mem::swap(&mut session.cluster_matrix, &mut t.cluster_matrix);
    }

    pub fn views(&self, session: &Session) -> Vec<TabView> {
        self.tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let scene = if i == self.active {
                    &session.scene
                } else {
                    &t.scene
                };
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
                    active: i == self.active,
                }
            })
            .collect()
    }

    pub fn switch(&mut self, i: usize, session: &mut Session) -> bool {
        if i == self.active || i >= self.tabs.len() {
            return false;
        }
        self.swap(self.active, session);
        self.active = i;
        self.swap(i, session);
        self.scroll_to_active = true;
        true
    }

    /// A new, empty viewer right of the active one; it keeps the look
    /// (background, lighting) of the current one.
    pub fn new_tab(&mut self, session: &mut Session) {
        let graphics = session.scene.graphics;
        let mut scene = Scene::new();
        scene.graphics = graphics;
        let tab = ViewerTab::new(self.next_id, self.next_number, scene);
        self.next_id += 1;
        self.next_number += 1;
        self.insert_and_show(tab, session);
    }

    fn insert_and_show(&mut self, tab: ViewerTab, session: &mut Session) {
        self.swap(self.active, session);
        let at = self.active + 1;
        self.tabs.insert(at, tab);
        self.active = at;
        self.swap(at, session);
        self.scroll_to_active = true;
    }

    /// Close tab `i`. The last tab stays. Returns the scene to forget in
    /// the renderer.
    pub fn close(&mut self, i: usize, session: &mut Session) -> Option<SceneUid> {
        if self.tabs.len() <= 1 || i >= self.tabs.len() {
            return None;
        }
        let was_active = i == self.active;
        if was_active {
            // Its real state goes back into the tab, the session gets a placeholder.
            self.swap(i, session);
        }
        let tab = self.tabs.remove(i);
        let uid = tab.scene.uid();
        self.closed.push(tab);
        if self.closed.len() > KEEP_CLOSED {
            self.closed.remove(0);
        }
        if was_active {
            self.active = i.min(self.tabs.len() - 1);
            let a = self.active;
            self.swap(a, session);
            self.scroll_to_active = true;
        } else if i < self.active {
            self.active -= 1;
        }
        Some(uid)
    }

    pub fn reopen(&mut self, session: &mut Session) -> bool {
        let Some(tab) = self.closed.pop() else {
            return false;
        };
        self.insert_and_show(tab, session);
        true
    }

    /// Next or previous tab, wrapping.
    pub fn cycle(&mut self, delta: isize, session: &mut Session) -> bool {
        let n = self.tabs.len() as isize;
        let i = (self.active as isize + delta).rem_euclid(n) as usize;
        self.switch(i, session)
    }

    pub fn rename(&mut self, i: usize, name: String) {
        if let Some(t) = self.tabs.get_mut(i) {
            let name = name.trim().to_string();
            t.name = (!name.is_empty()).then_some(name);
        }
    }

    pub fn reorder(&mut self, from: usize, to: usize) {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return;
        }
        let t = self.tabs.remove(from);
        self.tabs.insert(to, t);
        // Follow the active tab.
        if self.active == from {
            self.active = to;
        } else if from < self.active && to >= self.active {
            self.active -= 1;
        } else if from > self.active && to <= self.active {
            self.active += 1;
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

    /// Draw the strip in `area` (the height of the editor's tab bar).
    pub fn show(&mut self, ui: &mut egui::Ui, area: Rect, views: &[TabView]) -> Vec<TabEvent> {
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
        if ui.rect_contains_pointer(area) {
            let d = ui.input(|i| i.smooth_scroll_delta);
            self.scroll -= d.x + d.y;
        }
        if self.scroll_to_active {
            self.scroll_to_active = false;
            let start: f32 = widths[..self.active.min(widths.len())].iter().sum();
            let end = start + widths.get(self.active).copied().unwrap_or(0.0);
            if start < self.scroll {
                self.scroll = start;
            } else if end > self.scroll + tabs_area.width() {
                self.scroll = end - tabs_area.width();
            }
        }
        self.scroll = self.scroll.clamp(0.0, max_scroll);

        let painter = ui.painter().with_clip_rect(tabs_area);
        let mut x = area.left() - self.scroll;
        let n = views.len();
        // Where each tab starts, for drag targets.
        let starts: Vec<f32> = {
            let mut s = Vec::with_capacity(n);
            let mut acc = area.left() - self.scroll;
            for w in &widths {
                s.push(acc);
                acc += w;
            }
            s
        };
        let pointer_x = ui.input(|i| i.pointer.hover_pos()).map(|p| p.x);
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
            let can_close = n > 1;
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
                painter.hline(rect.x_range(), rect.top() + 0.5, Stroke::new(1.0, ACCENT));
            }
            icons::paint(
                &painter,
                Icon::Models,
                Pos2::new(rect.left() + 14.0 + 8.0, rect.center().y + 0.5),
                15.0,
                if v.active {
                    ACCENT_TEXT
                } else if v.models > 0 {
                    TEXT_WEAK
                } else {
                    TEXT_FAINT
                },
            );
            let text_left = rect.left() + 14.0 + 16.0 + 7.0;
            let text_right = rect.right() - if can_close { 26.0 } else { 10.0 };
            let color = if v.active {
                TEXT_BRIGHT
            } else if hovered {
                TEXT
            } else {
                TEXT_WEAK
            };
            if renaming {
                let edit_rect = Rect::from_min_max(
                    Pos2::new(text_left - 3.0, rect.top() + 6.0),
                    Pos2::new(rect.right() - 8.0, rect.bottom() - 6.0),
                );
                self.rename_edit(ui, edit_rect, i, &mut events);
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
                    events.push(TabEvent::Close(i));
                }
            }
            if !renaming {
                if (resp.clicked() || resp.drag_started()) && !v.active {
                    events.push(TabEvent::Switch(i));
                }
                if resp.middle_clicked() && can_close {
                    events.push(TabEvent::Close(i));
                }
                if resp.double_clicked() {
                    self.start_rename(v.id, &v.title);
                }
                if dragging {
                    // Move past the neighbor when the pointer crosses its middle.
                    if let Some(px) = pointer_x {
                        let target = (0..n)
                            .find(|&j| px < starts[j] + widths[j])
                            .unwrap_or(n - 1);
                        if target != i {
                            events.push(TabEvent::Reorder {
                                from: i,
                                to: target,
                            });
                        }
                    }
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                }
                let resp = resp.on_hover_text(&v.tooltip);
                let can_reopen = !self.closed.is_empty();
                let id = v.id;
                let title = v.title.clone();
                let mut rename = false;
                resp.context_menu(|ui| {
                    if ui.button("New viewer").clicked() {
                        ui.close();
                        events.push(TabEvent::New);
                    }
                    if ui.button("Rename…").clicked() {
                        ui.close();
                        rename = true;
                    }
                    ui.separator();
                    ui.add_enabled_ui(can_close, |ui| {
                        if ui.button("Close").clicked() {
                            ui.close();
                            events.push(TabEvent::Close(i));
                        }
                        if ui.button("Close others").clicked() {
                            ui.close();
                            events.push(TabEvent::CloseOthers(i));
                        }
                        ui.add_enabled_ui(i + 1 < n, |ui| {
                            if ui.button("Close to the right").clicked() {
                                ui.close();
                                events.push(TabEvent::CloseRight(i));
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
            egui::Id::unique("viewer_tab_new"),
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
            events.push(TabEvent::New);
        }
        events
    }

    fn rename_edit(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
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
            let text = buf.clone();
            self.renaming = None;
            events.push(TabEvent::Rename(index, text));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sess() -> Session {
        Session::new()
    }

    #[test]
    fn viewers_keep_their_own_scenes() {
        let mut s = sess();
        let mut t = Tabs::default();
        s.cwd = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata"));
        flexview_cmd::run(&mut s, "open 1a0m.pdb").unwrap();
        let first = s.scene.uid();
        t.new_tab(&mut s);
        assert_eq!(t.len(), 2);
        assert_eq!(t.active, 1);
        assert!(s.scene.models().is_empty(), "a new viewer is empty");
        assert_ne!(s.scene.uid(), first);
        flexview_cmd::run(&mut s, "open 3fx2.pdb").unwrap();
        // Both have a model #1.
        assert_eq!(s.scene.models()[0].id.to_string(), "#1");
        assert!(t.switch(0, &mut s));
        assert_eq!(s.scene.uid(), first);
        assert_eq!(s.scene.models()[0].structure.name, "1a0m.pdb");
        let titles: Vec<String> = t.views(&s).into_iter().map(|v| v.title).collect();
        assert_eq!(titles, ["1a0m.pdb", "3fx2.pdb"]);
        // Closing the active one shows its neighbor; closing is undoable.
        let gone = t.close(0, &mut s).unwrap();
        assert_eq!(gone, first);
        assert_eq!(t.len(), 1);
        assert_eq!(s.scene.models()[0].structure.name, "3fx2.pdb");
        assert!(t.close(0, &mut s).is_none(), "the last viewer stays");
        assert!(t.reopen(&mut s));
        assert_eq!(t.len(), 2);
        assert_eq!(s.scene.uid(), first);
        assert_eq!(s.scene.models()[0].structure.name, "1a0m.pdb");
    }

    #[test]
    fn reorder_follows_the_active_tab() {
        let mut s = sess();
        let mut t = Tabs::default();
        t.new_tab(&mut s);
        t.new_tab(&mut s);
        assert_eq!(t.active, 2);
        let ids: Vec<u64> = t.views(&s).iter().map(|v| v.id).collect();
        t.reorder(2, 0);
        assert_eq!(t.active, 0);
        let after: Vec<u64> = t.views(&s).iter().map(|v| v.id).collect();
        assert_eq!(after, [ids[2], ids[0], ids[1]]);
        t.reorder(0, 2);
        assert_eq!(t.active, 2);
        // Moving another tab across the active one shifts it.
        t.switch(1, &mut s);
        t.reorder(0, 2);
        assert_eq!(t.active, 0);
        t.rename(0, "  binders ".into());
        assert_eq!(t.views(&s)[0].title, "binders");
        t.rename(0, " ".into());
        assert_ne!(t.views(&s)[0].title, "");
        // Cycling wraps.
        t.cycle(-1, &mut s);
        assert_eq!(t.active, 2);
        t.cycle(1, &mut s);
        assert_eq!(t.active, 0);
    }

    #[test]
    fn titles_of_empty_and_multi_model_viewers() {
        let mut s = sess();
        let mut t = Tabs::default();
        assert_eq!(t.views(&s)[0].title, "Viewer");
        t.new_tab(&mut s);
        assert_eq!(t.views(&s)[1].title, "Viewer 2");
        s.cwd = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata"));
        flexview_cmd::run(&mut s, "open 1a0m.pdb 3fx2.pdb").unwrap();
        assert_eq!(t.views(&s)[1].title, "1a0m.pdb +1");
    }
}
