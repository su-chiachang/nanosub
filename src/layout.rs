//! Split panes ("groups", as Sublime Text calls them): the layout of the window, which tab
//! is in which group, and the active tab of each group. Pure bookkeeping on buffer ids, with
//! no gpui, so it can be unit-tested. The window owns the buffers; a group only lists ids,
//! and every id is in at most one group (two editors cannot share one text in gpui-kit).

use serde_json::{Value, json};

/// How the window is divided. Columns and rows are equal; the grid is two by two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Single,
    Columns(usize),
    Rows(usize),
    Grid,
}

/// The largest number of columns or rows a layout may have.
pub const MAX_SPLIT: usize = 3;

/// One pane of a layout, as fractions of the area the panes share.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub group: usize,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Layout {
    /// The same layout written the canonical way (`Columns(1)` is `Single`, sizes clamped).
    fn normal(self) -> Self {
        match self {
            Layout::Columns(n) | Layout::Rows(n) if n <= 1 => Layout::Single,
            Layout::Columns(n) => Layout::Columns(n.min(MAX_SPLIT)),
            Layout::Rows(n) => Layout::Rows(n.min(MAX_SPLIT)),
            other => other,
        }
    }

    /// How many groups the layout shows.
    pub fn groups(self) -> usize {
        match self.normal() {
            Layout::Single => 1,
            Layout::Columns(n) | Layout::Rows(n) => n,
            Layout::Grid => 4,
        }
    }

    /// The layout left after one group of this one is closed.
    pub fn without_one(self) -> Self {
        match self.normal() {
            Layout::Single => Layout::Single,
            Layout::Columns(n) => Layout::Columns(n - 1).normal(),
            Layout::Rows(n) => Layout::Rows(n - 1).normal(),
            Layout::Grid => Layout::Columns(3),
        }
    }

    /// The name used in the session file.
    pub fn key(self) -> String {
        match self.normal() {
            Layout::Single => "single".to_owned(),
            Layout::Columns(n) => format!("columns:{n}"),
            Layout::Rows(n) => format!("rows:{n}"),
            Layout::Grid => "grid:4".to_owned(),
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        let (kind, count) = key.split_once(':').unwrap_or((key, "1"));
        let count: usize = count.parse().ok()?;
        let layout = match kind {
            "single" => Layout::Single,
            "columns" if (1..=MAX_SPLIT).contains(&count) => Layout::Columns(count),
            "rows" if (1..=MAX_SPLIT).contains(&count) => Layout::Rows(count),
            "grid" if count == 4 => Layout::Grid,
            _ => return None,
        };
        Some(layout.normal())
    }

    /// Where each group goes, in group order (left to right, then top to bottom). The cells
    /// tile the unit square exactly.
    pub fn cells(self) -> Vec<Cell> {
        let (columns, rows) = match self.normal() {
            Layout::Single => (1, 1),
            Layout::Columns(n) => (n, 1),
            Layout::Rows(n) => (1, n),
            Layout::Grid => (2, 2),
        };
        let mut cells = Vec::with_capacity(columns * rows);
        for row in 0..rows {
            for column in 0..columns {
                cells.push(Cell {
                    group: row * columns + column,
                    x: column as f32 / columns as f32,
                    y: row as f32 / rows as f32,
                    w: 1.0 / columns as f32,
                    h: 1.0 / rows as f32,
                });
            }
        }
        cells
    }
}

/// The tabs of one pane, in tab-bar order, and the one shown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Group {
    pub tabs: Vec<u64>,
    pub active: Option<u64>,
}

impl Group {
    /// Takes `id` out; if it was the active tab, the tab that slides into its place (or the
    /// one before it, at the end) becomes active, as closing a tab always did.
    fn take(&mut self, id: u64) -> bool {
        let Some(position) = self.tabs.iter().position(|tab| *tab == id) else {
            return false;
        };
        self.tabs.remove(position);
        if self.active == Some(id) {
            self.active = self
                .tabs
                .get(position)
                .or_else(|| position.checked_sub(1).and_then(|before| self.tabs.get(before)))
                .copied();
        }
        true
    }
}

/// What happened to a group when a tab was closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Removed {
    /// The group the tab was in (its index before any collapse).
    pub group: usize,
    /// The group became empty and was closed, so the layout has one group fewer.
    pub collapsed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Groups {
    layout: Layout,
    groups: Vec<Group>,
    focused: usize,
}

impl Default for Groups {
    fn default() -> Self {
        Self::new()
    }
}

impl Groups {
    /// One group with no tabs.
    pub fn new() -> Self {
        Self { layout: Layout::Single, groups: vec![Group::default()], focused: 0 }
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    pub fn focused(&self) -> usize {
        self.focused
    }

    /// The active tab of the focused group; None when that group is empty.
    pub fn active(&self) -> Option<u64> {
        self.groups[self.focused].active
    }

    pub fn group_of(&self, id: u64) -> Option<usize> {
        self.groups.iter().position(|group| group.tabs.contains(&id))
    }

    /// Makes `id` the focused group's active tab, adding it at the end of that group when it
    /// is in no group yet; an id that already is in a group just gets the focus there.
    pub fn activate(&mut self, id: u64) {
        if let Some(group) = self.group_of(id) {
            self.focused = group;
        } else {
            self.groups[self.focused].tabs.push(id);
        }
        self.groups[self.focused].active = Some(id);
    }

    /// Focuses group `index` (zero-based). False if there is no such group.
    pub fn focus_group(&mut self, index: usize) -> bool {
        if index >= self.groups.len() {
            return false;
        }
        self.focused = index;
        true
    }

    /// Focuses the next (`delta` 1) or previous (-1) group, wrapping around.
    pub fn focus_step(&mut self, delta: isize) {
        let count = self.groups.len() as isize;
        self.focused = (self.focused as isize + delta).rem_euclid(count) as usize;
    }

    /// The tab `delta` places from the focused group's active one, wrapping around.
    pub fn cycle(&self, delta: isize) -> Option<u64> {
        let group = &self.groups[self.focused];
        let count = group.tabs.len() as isize;
        if count < 2 {
            return None;
        }
        let at = group.tabs.iter().position(|tab| Some(*tab) == group.active)? as isize;
        Some(group.tabs[(at + delta).rem_euclid(count) as usize])
    }

    /// Moves `id` one place left (-1) or right (1) within its group.
    pub fn move_within(&mut self, id: u64, delta: isize) -> bool {
        let Some(group) = self.group_of(id) else {
            return false;
        };
        let tabs = &mut self.groups[group].tabs;
        let at = tabs.iter().position(|tab| *tab == id).unwrap_or(0) as isize;
        let to = at + delta;
        if to < 0 || to as usize >= tabs.len() {
            return false;
        }
        tabs.swap(at as usize, to as usize);
        true
    }

    /// Closes tab `id`. A group left with no tabs is closed too unless it is the only one; the
    /// focus then goes to the group before it.
    pub fn remove(&mut self, id: u64) -> Option<Removed> {
        let group = self.group_of(id)?;
        self.groups[group].take(id);
        let collapsed = self.groups[group].tabs.is_empty() && self.groups.len() > 1;
        if collapsed {
            self.close_group(group);
        }
        Some(Removed { group, collapsed })
    }

    /// Closes the focused group if it is empty and not the only one (cmd-w in an empty pane).
    pub fn close_focused_if_empty(&mut self) -> bool {
        if !self.groups[self.focused].tabs.is_empty() || self.groups.len() < 2 {
            return false;
        }
        self.close_group(self.focused);
        true
    }

    fn close_group(&mut self, group: usize) {
        self.groups.remove(group);
        self.layout = self.layout.without_one();
        if self.focused > group || (self.focused == group && group > 0) {
            self.focused -= 1;
        }
        self.focused = self.focused.min(self.groups.len() - 1);
    }

    /// Puts `new` where `old` was (same group, same place, active if `old` was).
    pub fn replace(&mut self, old: u64, new: u64) {
        for group in &mut self.groups {
            for tab in &mut group.tabs {
                if *tab == old {
                    *tab = new;
                }
            }
            if group.active == Some(old) {
                group.active = Some(new);
            }
        }
    }

    /// Moves `id` to the end of group `target`, where it becomes the active tab and gets the
    /// focus. The group it leaves may become empty; it stays open (only closing a tab closes
    /// a group). False when `target` does not exist or already holds the tab.
    pub fn move_to_group(&mut self, id: u64, target: usize) -> bool {
        let Some(source) = self.group_of(id) else {
            return false;
        };
        if target >= self.groups.len() || target == source {
            return false;
        }
        self.groups[source].take(id);
        self.groups[target].tabs.push(id);
        self.groups[target].active = Some(id);
        self.focused = target;
        true
    }

    /// Switches to `layout`. New groups start empty. When there are fewer groups than before,
    /// the tabs of the groups that go away are added to the last group that stays, and a
    /// focused group that went away hands the focus, and its active tab, to that group.
    pub fn set_layout(&mut self, layout: Layout) {
        let layout = layout.normal();
        let count = layout.groups();
        while self.groups.len() < count {
            self.groups.push(Group::default());
        }
        if self.groups.len() > count {
            let focused_active = (self.focused >= count).then(|| self.groups[self.focused].active).flatten();
            let surplus: Vec<Group> = self.groups.drain(count..).collect();
            let last = &mut self.groups[count - 1];
            for group in surplus {
                last.tabs.extend(group.tabs);
            }
            if self.focused >= count {
                self.focused = count - 1;
                if focused_active.is_some() {
                    last.active = focused_active;
                }
            }
            if last.active.is_none() {
                last.active = last.tabs.first().copied();
            }
        }
        self.layout = layout;
    }

    /// Drops every id for which `keep` is false (tabs that could not be restored). Groups are
    /// not closed by this.
    pub fn retain(&mut self, keep: impl Fn(u64) -> bool) {
        for group in &mut self.groups {
            group.tabs.retain(|tab| keep(*tab));
            if group.active.is_some_and(|active| !keep(active)) {
                group.active = group.tabs.first().copied();
            }
        }
    }

    /// The part of the session file that describes the groups. `position` gives a tab's index
    /// in the session's `buffers` list, or None for a tab that is not saved (an empty untitled
    /// one), which is then left out.
    pub fn to_session(&self, position: impl Fn(u64) -> Option<usize>) -> Value {
        let groups: Vec<Value> = self
            .groups
            .iter()
            .map(|group| {
                let tabs: Vec<usize> = group.tabs.iter().filter_map(|tab| position(*tab)).collect();
                json!({ "tabs": tabs, "active": group.active.and_then(&position) })
            })
            .collect();
        json!({ "layout": self.layout.key(), "active_group": self.focused, "groups": groups })
    }

    /// Rebuilds the groups from a session file. `ids[position]` is the id given to the tab
    /// saved at that position, or None when it could not be restored. A file written before
    /// split panes existed (no `layout`) gives one group holding every tab, with the old
    /// `active` entry as its active tab. Restored tabs that no group lists are added to the
    /// focused group, so nothing restored is ever left out of the window.
    pub fn from_session(session: &Value, ids: &[Option<u64>]) -> Self {
        let id_at = |position: &Value| position.as_u64().and_then(|position| ids.get(position as usize).copied().flatten());
        let mut this = Self::new();
        let layout = session["layout"].as_str().and_then(Layout::from_key);
        if let (Some(layout), Some(saved)) = (layout, session["groups"].as_array()) {
            this.groups = saved
                .iter()
                .map(|group| {
                    let mut tabs: Vec<u64> = Vec::new();
                    for id in group["tabs"].as_array().into_iter().flatten().filter_map(id_at) {
                        if !tabs.contains(&id) {
                            tabs.push(id);
                        }
                    }
                    Group { tabs, active: None }
                })
                .collect();
            // Each id in one group only: the first group that lists it keeps it.
            for later in 1..this.groups.len() {
                let (before, rest) = this.groups.split_at_mut(later);
                rest[0].tabs.retain(|tab| !before.iter().any(|group| group.tabs.contains(tab)));
            }
            for (group, saved) in this.groups.iter_mut().zip(saved) {
                group.active = id_at(&saved["active"])
                    .filter(|active| group.tabs.contains(active))
                    .or_else(|| group.tabs.first().copied());
            }
            if this.groups.is_empty() {
                this.groups.push(Group::default());
            }
            this.focused = session["active_group"].as_u64().map_or(0, |group| group as usize).min(this.groups.len() - 1);
            // The group count follows the layout; extra groups merge, missing ones are empty.
            this.set_layout(layout);
        } else if let Some(active) = id_at(&session["active"]) {
            this.groups[0].active = Some(active);
        }
        for id in ids.iter().flatten() {
            if this.group_of(*id).is_none() {
                this.groups[this.focused].tabs.push(*id);
            }
        }
        for group in &mut this.groups {
            if group.active.is_none() {
                group.active = group.tabs.first().copied();
            }
        }
        if this.groups[this.focused].active.is_none() {
            // Start in a group that shows something, if any does.
            if let Some(shown) = this.groups.iter().position(|group| group.active.is_some()) {
                this.focused = shown;
            }
        }
        this
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(tabs: &[u64], active: Option<u64>) -> Group {
        Group { tabs: tabs.to_vec(), active }
    }

    #[test]
    fn layouts_tile_the_window() {
        for layout in [Layout::Single, Layout::Columns(2), Layout::Columns(3), Layout::Rows(2), Layout::Rows(3), Layout::Grid] {
            let cells = layout.cells();
            assert_eq!(cells.len(), layout.groups(), "{layout:?}");
            let area: f32 = cells.iter().map(|cell| cell.w * cell.h).sum();
            assert!((area - 1.0).abs() < 1e-6, "{layout:?} covers {area}");
            for (index, cell) in cells.iter().enumerate() {
                assert_eq!(cell.group, index);
                assert!(cell.x >= 0.0 && cell.y >= 0.0 && cell.x + cell.w <= 1.0 + 1e-6 && cell.y + cell.h <= 1.0 + 1e-6);
                for other in &cells[index + 1..] {
                    let overlap_x = cell.x.max(other.x) < (cell.x + cell.w).min(other.x + other.w) - 1e-6;
                    let overlap_y = cell.y.max(other.y) < (cell.y + cell.h).min(other.y + other.h) - 1e-6;
                    assert!(!(overlap_x && overlap_y), "{layout:?}: cells {cell:?} and {other:?} overlap");
                }
            }
        }
        let grid = Layout::Grid.cells();
        assert_eq!((grid[1].x, grid[1].y), (0.5, 0.0));
        assert_eq!((grid[2].x, grid[2].y), (0.0, 0.5));
        let columns = Layout::Columns(2).cells();
        assert_eq!((columns[1].x, columns[1].w, columns[1].h), (0.5, 0.5, 1.0));
        let rows = Layout::Rows(2).cells();
        assert_eq!((rows[1].y, rows[1].w, rows[1].h), (0.5, 1.0, 0.5));
    }

    #[test]
    fn layout_keys_round_trip_and_collapse() {
        for layout in [Layout::Single, Layout::Columns(2), Layout::Columns(3), Layout::Rows(2), Layout::Rows(3), Layout::Grid] {
            assert_eq!(Layout::from_key(&layout.key()), Some(layout));
        }
        assert_eq!(Layout::from_key("columns:1"), Some(Layout::Single));
        assert_eq!(Layout::from_key("columns:9"), None);
        assert_eq!(Layout::from_key("grid:3"), None);
        assert_eq!(Layout::from_key("nonsense"), None);
        assert_eq!(Layout::Grid.without_one(), Layout::Columns(3));
        assert_eq!(Layout::Columns(3).without_one(), Layout::Columns(2));
        assert_eq!(Layout::Columns(2).without_one(), Layout::Single);
        assert_eq!(Layout::Rows(2).without_one(), Layout::Single);
        assert_eq!(Layout::Single.without_one(), Layout::Single);
    }

    #[test]
    fn tabs_open_in_the_focused_group_and_live_in_one_group() {
        let mut groups = Groups::new();
        groups.activate(1);
        groups.activate(2);
        groups.set_layout(Layout::Columns(2));
        assert_eq!(groups.groups()[1], group(&[], None));
        assert_eq!(groups.active(), Some(2));
        assert!(groups.focus_group(1));
        assert_eq!(groups.active(), None);
        groups.activate(3);
        assert_eq!(groups.groups()[1], group(&[3], Some(3)));
        // Activating a tab of another group moves the focus there, not the tab.
        groups.activate(1);
        assert_eq!(groups.focused(), 0);
        assert_eq!(groups.groups()[0], group(&[1, 2], Some(1)));
        assert_eq!(groups.group_of(3), Some(1));
        assert!(!groups.focus_group(2));
        groups.focus_step(1);
        assert_eq!(groups.focused(), 1);
        groups.focus_step(1);
        assert_eq!(groups.focused(), 0);
        groups.focus_step(-1);
        assert_eq!(groups.focused(), 1);
    }

    #[test]
    fn cycling_and_reordering_stay_inside_a_group() {
        let mut groups = Groups::new();
        for id in [1, 2, 3] {
            groups.activate(id);
        }
        groups.set_layout(Layout::Columns(2));
        groups.focus_group(1);
        groups.activate(9);
        assert_eq!(groups.cycle(1), None, "a group of one tab has nothing to cycle to");
        groups.focus_group(0);
        assert_eq!(groups.cycle(1), Some(1), "wraps around");
        assert_eq!(groups.cycle(-1), Some(2));
        assert!(groups.move_within(3, -1));
        assert_eq!(groups.groups()[0].tabs, vec![1, 3, 2]);
        assert!(!groups.move_within(1, -1));
        assert!(!groups.move_within(9, 1));
    }

    #[test]
    fn closing_picks_the_neighbour_and_collapses_an_emptied_group() {
        let mut groups = Groups::new();
        for id in [1, 2, 3] {
            groups.activate(id);
        }
        groups.activate(2);
        assert_eq!(groups.remove(2), Some(Removed { group: 0, collapsed: false }));
        assert_eq!(groups.active(), Some(3), "the tab that slides into place");
        assert_eq!(groups.remove(3), Some(Removed { group: 0, collapsed: false }));
        assert_eq!(groups.active(), Some(1), "the one before it at the end");

        groups.set_layout(Layout::Columns(3));
        groups.focus_group(1);
        groups.activate(5);
        groups.focus_group(2);
        groups.activate(6);
        // Closing the only tab of the middle group closes that group.
        groups.focus_group(1);
        assert_eq!(groups.remove(5), Some(Removed { group: 1, collapsed: true }));
        assert_eq!(groups.layout(), Layout::Columns(2));
        assert_eq!(groups.groups(), &[group(&[1], Some(1)), group(&[6], Some(6))]);
        assert_eq!(groups.focused(), 0, "the group before the closed one");
        // The focus index follows when an earlier group closes.
        groups.focus_group(1);
        assert_eq!(groups.remove(1), Some(Removed { group: 0, collapsed: true }));
        assert_eq!(groups.layout(), Layout::Single);
        assert_eq!(groups.focused(), 0);
        assert_eq!(groups.active(), Some(6));
        // The last group stays, empty.
        assert_eq!(groups.remove(6), Some(Removed { group: 0, collapsed: false }));
        assert_eq!(groups.groups(), &[group(&[], None)]);
        assert_eq!(groups.remove(42), None);
    }

    #[test]
    fn an_empty_group_closes_on_request_but_not_the_last_one() {
        let mut groups = Groups::new();
        groups.activate(1);
        assert!(!groups.close_focused_if_empty());
        groups.set_layout(Layout::Grid);
        groups.focus_group(3);
        assert!(groups.close_focused_if_empty());
        assert_eq!(groups.layout(), Layout::Columns(3));
        assert_eq!(groups.focused(), 2);
        groups.focus_group(0);
        assert!(!groups.close_focused_if_empty(), "group 0 has a tab");
    }

    #[test]
    fn moving_a_tab_takes_the_focus_along() {
        let mut groups = Groups::new();
        for id in [1, 2] {
            groups.activate(id);
        }
        groups.set_layout(Layout::Columns(2));
        assert!(groups.move_to_group(2, 1));
        assert_eq!(groups.groups(), &[group(&[1], Some(1)), group(&[2], Some(2))]);
        assert_eq!(groups.focused(), 1);
        assert!(!groups.move_to_group(2, 1), "already there");
        assert!(!groups.move_to_group(2, 5), "no such group");
        // Moving the only tab away leaves the group open and empty.
        assert!(groups.move_to_group(1, 1));
        assert_eq!(groups.groups(), &[group(&[], None), group(&[2, 1], Some(1))]);
        assert_eq!(groups.layout(), Layout::Columns(2));
    }

    #[test]
    fn fewer_groups_merge_their_tabs_into_the_last_one_kept() {
        let mut groups = Groups::new();
        groups.activate(1);
        groups.set_layout(Layout::Grid);
        for (group, id) in [(1, 2), (2, 3), (3, 4)] {
            groups.focus_group(group);
            groups.activate(id);
        }
        groups.activate(5); // group 3 now has 4 and 5, 5 active
        groups.set_layout(Layout::Columns(2));
        assert_eq!(groups.groups(), &[group(&[1], Some(1)), group(&[2, 3, 4, 5], Some(5))]);
        assert_eq!(groups.focused(), 1);
        groups.focus_group(0);
        groups.set_layout(Layout::Single);
        assert_eq!(groups.groups(), &[group(&[1, 2, 3, 4, 5], Some(1))]);
        groups.set_layout(Layout::Rows(2));
        assert_eq!(groups.groups().len(), 2);
        assert_eq!(groups.layout(), Layout::Rows(2));
    }

    #[test]
    fn replace_keeps_the_place_and_retain_drops_unknown_tabs() {
        let mut groups = Groups::new();
        for id in [1, 2, 3] {
            groups.activate(id);
        }
        groups.activate(2);
        groups.replace(2, 7);
        assert_eq!(groups.groups()[0], group(&[1, 7, 3], Some(7)));
        groups.retain(|id| id != 7);
        assert_eq!(groups.groups()[0], group(&[1, 3], Some(1)));
    }

    #[test]
    fn the_session_round_trips() {
        let mut groups = Groups::new();
        for id in [10, 11, 12] {
            groups.activate(id);
        }
        groups.set_layout(Layout::Rows(2));
        groups.move_to_group(11, 1);
        groups.activate(12);
        groups.focus_group(1);
        // Tab 12 is an empty untitled tab, which the session does not store.
        let saved = [10, 11];
        let position = |id: u64| saved.iter().position(|saved| *saved == id);
        let value = groups.to_session(position);
        assert_eq!(value["layout"], "rows:2");
        assert_eq!(value["active_group"], 1);
        assert_eq!(value["groups"][0]["tabs"], json!([0]));
        assert_eq!(value["groups"][0]["active"], Value::Null);
        // Restored under new ids.
        let text = value.to_string();
        let parsed: Value = serde_json::from_str(&text).unwrap();
        let restored = Groups::from_session(&parsed, &[Some(100), Some(101)]);
        assert_eq!(restored.layout(), Layout::Rows(2));
        assert_eq!(restored.groups(), &[group(&[100], Some(100)), group(&[101], Some(101))]);
        assert_eq!(restored.focused(), 1);
        assert_eq!(restored.active(), Some(101));
    }

    #[test]
    fn an_old_session_without_layout_is_one_group() {
        let old: Value = serde_json::from_str(
            r#"{"active": 1, "buffers": [{"path": "/a"}, {"path": "/b"}, {"path": "/c"}], "sidebar_width": 240.0}"#,
        )
        .unwrap();
        let restored = Groups::from_session(&old, &[Some(1), Some(2), Some(3)]);
        assert_eq!(restored.layout(), Layout::Single);
        assert_eq!(restored.groups(), &[group(&[1, 2, 3], Some(2))]);
        // A tab that failed to restore is skipped; a missing active falls back to the first.
        let restored = Groups::from_session(&old, &[Some(1), None, Some(3)]);
        assert_eq!(restored.groups(), &[group(&[1, 3], Some(1))]);
        let empty = Groups::from_session(&json!({}), &[]);
        assert_eq!(empty, Groups::new());
    }

    #[test]
    fn a_damaged_session_still_restores_every_tab_once() {
        let value = json!({
            "layout": "columns:2",
            "active_group": 7,
            "groups": [
                {"tabs": [0, 1, 1, 99], "active": 5},
                {"tabs": [1, 2], "active": 2},
                {"tabs": [3], "active": 3}
            ]
        });
        let restored = Groups::from_session(&value, &[Some(1), Some(2), None, Some(4), Some(5)]);
        assert_eq!(restored.layout(), Layout::Columns(2));
        // Group 2 does not fit in two columns and merges into the last kept group; tab 2
        // (position 1) stays in the first group that listed it; position 4 was in no group.
        assert_eq!(restored.groups(), &[group(&[1, 2], Some(1)), group(&[4, 5], Some(4))]);
        assert_eq!(restored.focused(), 1);
        let bad_layout = json!({"layout": "hexagon", "groups": [{"tabs": [0]}], "active": 1});
        let restored = Groups::from_session(&bad_layout, &[Some(1), Some(2)]);
        assert_eq!(restored.groups(), &[group(&[1, 2], Some(2))]);
    }
}
