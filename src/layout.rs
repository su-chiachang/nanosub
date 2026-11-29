//! Split panes ("groups", as Sublime Text calls them): the layout of the window, which tab
//! is in which group, and the active tab of each group. Pure bookkeeping on buffer ids, with
//! no gpui, so it can be unit-tested. The window owns the buffers; a group only lists ids,
//! and every id is in at most one group (two editors cannot share one text in gpui-kit).

use serde_json::{Value, json};

/// How the window is divided: one pane, up to three columns or rows, or a two by two grid.
/// How big each pane is lives in [`Sizes`].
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

    /// How many columns and rows of panes the layout has.
    fn shape(self) -> (usize, usize) {
        match self.normal() {
            Layout::Single => (1, 1),
            Layout::Columns(n) => (n, 1),
            Layout::Rows(n) => (1, n),
            Layout::Grid => (2, 2),
        }
    }

    /// Where each group goes with equal panes, in group order (left to right, then top to
    /// bottom). The cells tile the unit square exactly. (The window uses `Groups::cells`,
    /// which has the dragged sizes.)
    #[cfg(test)]
    pub fn cells(self) -> Vec<Cell> {
        Sizes::equal(self).cells()
    }
}

/// The smallest a pane may be dragged to, in pixels...
pub const MIN_PANE_PIXELS: f32 = 160.0;
/// ...or as a share of the area the panes share, whichever is larger.
pub const MIN_PANE_SHARE: f32 = 0.12;

/// The smallest share of an area `extent` pixels long that a drag may leave one pane: the
/// larger of [`MIN_PANE_PIXELS`] and [`MIN_PANE_SHARE`]. An unknown or empty extent gives the
/// share alone.
pub fn min_share(extent: f32) -> f32 {
    if extent.is_finite() && extent > 0.0 { (MIN_PANE_PIXELS / extent).max(MIN_PANE_SHARE) } else { MIN_PANE_SHARE }
}

/// Which way a divider runs. A `Columns` divider is a vertical line between two columns, a
/// `Rows` divider a horizontal line between two rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Columns,
    Rows,
}

/// The divider after column (or row) `index`, between it and the next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Divider {
    pub axis: Axis,
    pub index: usize,
}

/// The widths of the columns and the heights of the rows of a layout, as shares of the area
/// that add up to 1. The 2x2 grid has one pair of widths and one pair of heights, so its
/// dividers are two straight lines across the whole area, as in Sublime Text.
#[derive(Clone, Debug, PartialEq)]
pub struct Sizes {
    columns: Vec<f32>,
    rows: Vec<f32>,
}

impl Sizes {
    /// Equal panes for `layout`.
    pub fn equal(layout: Layout) -> Self {
        let (columns, rows) = layout.shape();
        Self { columns: vec![1.0 / columns as f32; columns], rows: vec![1.0 / rows as f32; rows] }
    }

    pub fn columns(&self) -> &[f32] {
        &self.columns
    }

    pub fn rows(&self) -> &[f32] {
        &self.rows
    }

    /// Where the panes along one axis start and end: `sizes.len() + 1` edges from exactly 0
    /// to exactly 1, so neighbouring cells share one edge and nothing is left over.
    fn edges(sizes: &[f32]) -> Vec<f32> {
        let mut edges = Vec::with_capacity(sizes.len() + 1);
        let mut at = 0.0;
        edges.push(at);
        for size in &sizes[..sizes.len().saturating_sub(1)] {
            at += size;
            edges.push(at);
        }
        edges.push(1.0);
        edges
    }

    /// Where each group goes, in group order (left to right, then top to bottom). The cells
    /// tile the unit square exactly whatever the sizes are.
    pub fn cells(&self) -> Vec<Cell> {
        let columns = Self::edges(&self.columns);
        let rows = Self::edges(&self.rows);
        let mut cells = Vec::with_capacity(self.columns.len() * self.rows.len());
        for row in 0..self.rows.len() {
            for column in 0..self.columns.len() {
                cells.push(Cell {
                    group: row * self.columns.len() + column,
                    x: columns[column],
                    y: rows[row],
                    w: columns[column + 1] - columns[column],
                    h: rows[row + 1] - rows[row],
                });
            }
        }
        cells
    }

    /// Every divider and where it is (a share of the area's width for a `Columns` divider, of
    /// its height for a `Rows` divider). A single pane has none.
    pub fn dividers(&self) -> Vec<(Divider, f32)> {
        let mut dividers = Vec::new();
        for (axis, sizes) in [(Axis::Columns, &self.columns), (Axis::Rows, &self.rows)] {
            let edges = Self::edges(sizes);
            for (index, edge) in edges[1..edges.len() - 1].iter().enumerate() {
                dividers.push((Divider { axis, index }, *edge));
            }
        }
        dividers
    }

    /// Moves `divider` to `position` (a share of the area), as a drag does. Only the two panes
    /// on either side of it change. Each keeps at least `min` (see [`min_share`]); when the two
    /// together have less than twice that, the divider goes halfway between their outer edges.
    /// False, and nothing changes, when the layout has no such divider or `position` is not a
    /// number.
    pub fn set_divider(&mut self, divider: Divider, position: f32, min: f32) -> bool {
        let sizes = match divider.axis {
            Axis::Columns => &mut self.columns,
            Axis::Rows => &mut self.rows,
        };
        if divider.index + 1 >= sizes.len() || !position.is_finite() {
            return false;
        }
        let edges = Self::edges(sizes);
        let (start, end) = (edges[divider.index], edges[divider.index + 2]);
        let min = if min.is_finite() { min.max(0.0) } else { 0.0 };
        let (low, high) = (start + min, end - min);
        let position = if low <= high { position.clamp(low, high) } else { (start + end) / 2.0 };
        sizes[divider.index] = position - start;
        sizes[divider.index + 1] = end - position;
        true
    }

    /// The session file's form: `{"columns": [...], "rows": [...]}`.
    fn to_session(&self) -> Value {
        json!({ "columns": self.columns, "rows": self.rows })
    }

    /// Reads sizes written by [`Sizes::to_session`] for `layout`. An axis is taken only if it
    /// has exactly as many entries as the layout has columns (or rows) and every one is a
    /// finite number above zero (also after narrowing to `f32`); the entries are then scaled
    /// to add up to 1, and none may then be below half of [`MIN_PANE_SHARE`] (a drag never
    /// leaves a pane that small, so such a file was not written by a drag). An axis that is
    /// missing or damaged in any way is equal.
    fn from_session(value: &Value, layout: Layout) -> Self {
        let mut sizes = Self::equal(layout);
        let read = |saved: &Value, count: usize| -> Option<Vec<f32>> {
            let saved = saved.as_array().filter(|saved| saved.len() == count)?;
            let sizes: Vec<f32> = saved
                .iter()
                .map(|size| size.as_f64().map(|size| size as f32).filter(|size| size.is_finite() && *size > 0.0))
                .collect::<Option<_>>()?;
            let total: f32 = sizes.iter().sum();
            if !total.is_finite() || total <= 0.0 {
                return None;
            }
            let sizes: Vec<f32> = sizes.into_iter().map(|size| size / total).collect();
            sizes.iter().all(|size| *size >= MIN_PANE_SHARE / 2.0).then_some(sizes)
        };
        if let Some(columns) = read(&value["columns"], sizes.columns.len()) {
            sizes.columns = columns;
        }
        if let Some(rows) = read(&value["rows"], sizes.rows.len()) {
            sizes.rows = rows;
        }
        sizes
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

#[derive(Clone, Debug, PartialEq)]
pub struct Groups {
    layout: Layout,
    sizes: Sizes,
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
        Self { layout: Layout::Single, sizes: Sizes::equal(Layout::Single), groups: vec![Group::default()], focused: 0 }
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    pub fn sizes(&self) -> &Sizes {
        &self.sizes
    }

    /// Where each group goes, with the current sizes.
    pub fn cells(&self) -> Vec<Cell> {
        self.sizes.cells()
    }

    /// Moves a divider (see [`Sizes::set_divider`]).
    pub fn set_divider(&mut self, divider: Divider, position: f32, min: f32) -> bool {
        self.sizes.set_divider(divider, position, min)
    }

    /// Makes every pane the same size again. False if they already were.
    pub fn reset_sizes(&mut self) -> bool {
        let equal = Sizes::equal(self.layout);
        let changed = self.sizes != equal;
        self.sizes = equal;
        changed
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
    #[cfg(test)]
    pub fn activate(&mut self, id: u64) {
        self.activate_placed(id, false);
    }

    /// [`Groups::activate`], except that with `after_current` a tab new to the groups goes
    /// right after the focused group's active tab instead of at the end (Sublime's
    /// `open_tabs_after_current`).
    pub fn activate_placed(&mut self, id: u64, after_current: bool) {
        if let Some(group) = self.group_of(id) {
            self.focused = group;
        } else {
            let group = &mut self.groups[self.focused];
            let at = after_current
                .then(|| group.tabs.iter().position(|tab| Some(*tab) == group.active))
                .flatten()
                .map_or(group.tabs.len(), |active| active + 1);
            group.tabs.insert(at, id);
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
        // A pane went away: the layout left starts with equal panes.
        self.sizes = Sizes::equal(self.layout);
        if self.focused > group || (self.focused == group && group > 0) {
            self.focused -= 1;
        }
        self.focused = self.focused.min(self.groups.len() - 1);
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

    /// Switches to `layout`, with equal panes (also when it is the layout already shown, so
    /// choosing it again evens the panes out). New groups start empty. When there are fewer groups than before,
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
        self.sizes = Sizes::equal(layout);
    }

    /// The part of the session file that describes the groups and the pane sizes. `position` gives a tab's index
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
        json!({
            "layout": self.layout.key(),
            "pane_sizes": self.sizes.to_session(),
            "active_group": self.focused,
            "groups": groups
        })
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
            // After set_layout, which makes the panes equal. Sizes that are absent (a file
            // from before the dividers) or damaged stay equal.
            this.sizes = Sizes::from_session(&session["pane_sizes"], layout);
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

    const ALL: [Layout; 6] = [Layout::Single, Layout::Columns(2), Layout::Columns(3), Layout::Rows(2), Layout::Rows(3), Layout::Grid];

    /// The cells tile the unit square: every one inside it, no two overlapping, areas adding
    /// up to 1, and each edge shared exactly with the neighbour's.
    fn assert_tiles(sizes: &Sizes, layout: Layout) {
        let cells = sizes.cells();
        assert_eq!(cells.len(), layout.groups(), "{layout:?} {sizes:?}");
        let area: f32 = cells.iter().map(|cell| cell.w * cell.h).sum();
        assert!((area - 1.0).abs() < 1e-5, "{layout:?} {sizes:?} covers {area}");
        let columns = sizes.columns().len();
        for (index, cell) in cells.iter().enumerate() {
            assert_eq!(cell.group, index);
            assert!(cell.w > 0.0 && cell.h > 0.0, "{cell:?}");
            assert!(cell.x >= 0.0 && cell.y >= 0.0 && cell.x + cell.w <= 1.0 + 1e-6 && cell.y + cell.h <= 1.0 + 1e-6);
            // The first column starts at 0, the last ends at 1, each starts where the left one ends.
            if index % columns == 0 {
                assert_eq!(cell.x, 0.0);
            } else {
                let left = &cells[index - 1];
                assert!((left.x + left.w - cell.x).abs() < 1e-6, "{layout:?}: gap or overlap between {left:?} and {cell:?}");
                assert_eq!(left.y, cell.y);
            }
            if index % columns == columns - 1 {
                assert!((cell.x + cell.w - 1.0).abs() < 1e-6);
            }
            if index < columns {
                assert_eq!(cell.y, 0.0);
            } else {
                let above = &cells[index - columns];
                assert!((above.y + above.h - cell.y).abs() < 1e-6, "{layout:?}: gap or overlap between {above:?} and {cell:?}");
            }
            for other in &cells[index + 1..] {
                let overlap_x = cell.x.max(other.x) < (cell.x + cell.w).min(other.x + other.w) - 1e-6;
                let overlap_y = cell.y.max(other.y) < (cell.y + cell.h).min(other.y + other.h) - 1e-6;
                assert!(!(overlap_x && overlap_y), "{layout:?}: cells {cell:?} and {other:?} overlap");
            }
        }
    }

    fn close(a: &[f32], b: &[f32]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5)
    }

    #[test]
    fn panes_of_any_size_still_tile_the_window() {
        for layout in ALL {
            assert_tiles(&Sizes::equal(layout), layout);
            // Drag every divider to a series of places, the clamp and all.
            let mut sizes = Sizes::equal(layout);
            for (step, position) in [0.3, 0.71, 0.05, 0.99, 0.5, -3.0, 4.0, 0.123].into_iter().enumerate() {
                for (divider, _) in sizes.dividers() {
                    let min = if step % 2 == 0 { 0.12 } else { 0.01 };
                    assert!(sizes.set_divider(divider, position, min));
                    assert_tiles(&sizes, layout);
                }
            }
        }
        assert!(Sizes::equal(Layout::Single).dividers().is_empty());
        assert_eq!(Sizes::equal(Layout::Columns(3)).dividers().len(), 2);
        let grid: Vec<Divider> = Sizes::equal(Layout::Grid).dividers().into_iter().map(|(divider, _)| divider).collect();
        assert_eq!(grid, [Divider { axis: Axis::Columns, index: 0 }, Divider { axis: Axis::Rows, index: 0 }]);
    }

    #[test]
    fn a_divider_moves_its_two_neighbours_and_keeps_a_minimum() {
        let mut sizes = Sizes::equal(Layout::Columns(3));
        let first = Divider { axis: Axis::Columns, index: 0 };
        let second = Divider { axis: Axis::Columns, index: 1 };
        assert!(sizes.set_divider(first, 0.2, 0.12));
        assert!(close(sizes.columns(), &[0.2, 1.0 / 3.0 + 0.1333333, 1.0 / 3.0]), "{sizes:?}");
        assert_eq!(sizes.rows(), &[1.0]);
        // Dragged past the next divider: stops min short of it.
        assert!(sizes.set_divider(first, 0.9, 0.12));
        assert!(close(sizes.columns(), &[2.0 / 3.0 - 0.12, 0.12, 1.0 / 3.0]), "{sizes:?}");
        // And short of the left edge.
        assert!(sizes.set_divider(first, -1.0, 0.12));
        assert!(close(sizes.columns(), &[0.12, 2.0 / 3.0 - 0.12, 1.0 / 3.0]), "{sizes:?}");
        assert!(sizes.set_divider(second, 1.0, 0.12));
        assert!(close(sizes.columns(), &[0.12, 0.76, 0.12]), "{sizes:?}");
        // A minimum the two neighbours cannot both keep puts the divider halfway.
        assert!(sizes.set_divider(second, 0.3, 0.5));
        assert!(close(sizes.columns(), &[0.12, 0.44, 0.44]), "{sizes:?}");
        // No such divider, not a number: nothing changes.
        let before = sizes.clone();
        assert!(!sizes.set_divider(Divider { axis: Axis::Columns, index: 2 }, 0.5, 0.1));
        assert!(!sizes.set_divider(Divider { axis: Axis::Rows, index: 0 }, 0.5, 0.1));
        assert!(!sizes.set_divider(first, f32::NAN, 0.1));
        assert_eq!(sizes, before);
        // A minimum that is not a number counts as none.
        assert!(sizes.set_divider(first, 0.01, f32::NAN));
        assert!(close(&sizes.columns()[..1], &[0.01]));
        // The grid has one column divider and one row divider, each across the whole area.
        let mut grid = Sizes::equal(Layout::Grid);
        assert!(grid.set_divider(Divider { axis: Axis::Rows, index: 0 }, 0.7, 0.12));
        assert!(grid.set_divider(Divider { axis: Axis::Columns, index: 0 }, 0.25, 0.12));
        let cells = grid.cells();
        assert_eq!((cells[0].w, cells[2].w), (0.25, 0.25));
        assert!((cells[1].h - 0.7).abs() < 1e-6 && (cells[3].y - 0.7).abs() < 1e-6);
    }

    #[test]
    fn the_minimum_share_is_160_pixels_or_12_percent() {
        assert_eq!(min_share(1600.0), 0.12, "160 px of 1600 is 10%, less than 12%");
        assert_eq!(min_share(800.0), 0.2);
        assert_eq!(min_share(0.0), 0.12);
        assert_eq!(min_share(f32::NAN), 0.12);
        assert_eq!(min_share(-5.0), 0.12);
    }

    #[test]
    fn a_new_layout_or_a_closed_group_evens_the_panes_but_moving_tabs_does_not() {
        let mut groups = Groups::new();
        for id in [1, 2, 3, 4] {
            groups.activate(id);
        }
        groups.set_layout(Layout::Columns(3));
        let first = Divider { axis: Axis::Columns, index: 0 };
        assert!(groups.set_divider(first, 0.5, 0.12));
        let dragged = groups.sizes().clone();
        assert_ne!(dragged, Sizes::equal(Layout::Columns(3)));
        // Moving tabs, cycling, focusing and closing a tab that leaves its group open keep them.
        assert!(groups.move_to_group(2, 1));
        assert!(groups.move_to_group(3, 2));
        assert!(groups.move_within(4, -1));
        groups.focus_step(1);
        assert_eq!(groups.remove(1), Some(Removed { group: 0, collapsed: false }));
        assert_eq!(groups.sizes(), &dragged);
        assert_eq!(groups.cells()[1].x, 0.5);
        // Closing the last tab of a group closes the group: equal panes in the layout left.
        assert_eq!(groups.remove(2), Some(Removed { group: 1, collapsed: true }));
        assert_eq!(groups.layout(), Layout::Columns(2));
        assert_eq!(groups.sizes(), &Sizes::equal(Layout::Columns(2)));
        // So does cmd-w in an empty group.
        groups.set_layout(Layout::Rows(3));
        assert!(groups.set_divider(Divider { axis: Axis::Rows, index: 1 }, 0.9, 0.12));
        groups.focus_group(2);
        assert!(groups.close_focused_if_empty());
        assert_eq!(groups.sizes(), &Sizes::equal(Layout::Rows(2)));
        // Any layout command, the same layout again included, evens them out.
        assert!(groups.set_divider(Divider { axis: Axis::Rows, index: 0 }, 0.3, 0.12));
        groups.set_layout(Layout::Rows(2));
        assert_eq!(groups.sizes(), &Sizes::equal(Layout::Rows(2)));
        assert!(groups.set_divider(Divider { axis: Axis::Rows, index: 0 }, 0.3, 0.12));
        assert!(groups.reset_sizes());
        assert!(!groups.reset_sizes(), "already equal");
        assert_eq!(groups.sizes(), &Sizes::equal(Layout::Rows(2)));
    }

    #[test]
    fn pane_sizes_round_trip_through_the_session() {
        let mut groups = Groups::new();
        groups.activate(10);
        groups.set_layout(Layout::Grid);
        assert!(groups.set_divider(Divider { axis: Axis::Columns, index: 0 }, 0.3, 0.12));
        assert!(groups.set_divider(Divider { axis: Axis::Rows, index: 0 }, 0.65, 0.12));
        let text = groups.to_session(|id| (id == 10).then_some(0)).to_string();
        let parsed: Value = serde_json::from_str(&text).unwrap();
        assert!(parsed["pane_sizes"]["columns"].is_array(), "{text}");
        let restored = Groups::from_session(&parsed, &[Some(10)]);
        assert_eq!(restored.layout(), Layout::Grid);
        assert!(close(restored.sizes().columns(), groups.sizes().columns()), "{restored:?}");
        assert!(close(restored.sizes().rows(), groups.sizes().rows()), "{restored:?}");
        assert!((restored.cells()[1].x - 0.3).abs() < 1e-6);
        // Three columns too, and a file whose sizes do not add up to 1 is scaled.
        let value = json!({"layout": "columns:3", "groups": [], "pane_sizes": {"columns": [2, 1, 1], "rows": [5]}});
        let restored = Groups::from_session(&value, &[]);
        assert!(close(restored.sizes().columns(), &[0.5, 0.25, 0.25]), "{restored:?}");
        assert_eq!(restored.sizes().rows(), &[1.0]);
    }

    #[test]
    fn a_session_without_or_with_damaged_pane_sizes_has_equal_panes() {
        let equal = Sizes::equal(Layout::Columns(2));
        // Written before the dividers existed.
        let old = json!({"layout": "columns:2", "groups": [{"tabs": [0]}, {"tabs": [1]}]});
        assert_eq!(Groups::from_session(&old, &[Some(1), Some(2)]).sizes(), &equal);
        let damaged = [
            json!(null),
            json!("0.5,0.5"),
            json!({"columns": null}),
            json!({"columns": [0.5]}),
            json!({"columns": [0.3, 0.3, 0.4]}),
            json!({"columns": [0.5, null]}),
            json!({"columns": [0.5, "0.5"]}),
            json!({"columns": [0.5, -0.5]}),
            json!({"columns": [-1, -1]}),
            json!({"columns": [0, 1]}),
            json!({"columns": [0.0, 0.0]}),
            json!({"columns": [1e39, 1]}),
            json!({"columns": [0.001, 0.999]}),
            json!({"columns": [[0.5], [0.5]]}),
        ];
        for sizes in damaged {
            let value = json!({"layout": "columns:2", "groups": [{"tabs": [0]}, {"tabs": [1]}], "pane_sizes": sizes});
            let restored = Groups::from_session(&value, &[Some(1), Some(2)]);
            assert_eq!(restored.sizes(), &equal, "{sizes}");
            assert_eq!(restored.groups().len(), 2, "the groups themselves still restore");
        }
        // A NaN size (were one ever to get in) is written as null and read back as equal panes.
        let mut groups = Groups::new();
        groups.set_layout(Layout::Columns(2));
        groups.sizes.columns[0] = f32::NAN;
        let text = groups.to_session(|_| None).to_string();
        assert!(text.contains(r#""columns":[null,0.5]"#), "{text}");
        let parsed: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(Groups::from_session(&parsed, &[]).sizes(), &equal);
        // NaN cannot be written as JSON (serde_json writes null), but text with NaN or
        // Infinity in it does not parse at all, so the whole file is unreadable, not just this.
        assert!(serde_json::from_str::<Value>(r#"{"columns": [NaN, 1]}"#).is_err());
        // A good axis survives next to a bad one.
        let value = json!({"layout": "grid:4", "groups": [], "pane_sizes": {"columns": [3, 1], "rows": [1, -1]}});
        let restored = Groups::from_session(&value, &[]);
        assert!(close(restored.sizes().columns(), &[0.75, 0.25]));
        assert_eq!(restored.sizes().rows(), &[0.5, 0.5]);
        // Sizes for another layout than the saved one do not apply.
        let value = json!({"layout": "rows:2", "groups": [], "pane_sizes": {"columns": [0.3, 0.7], "rows": [1]}});
        assert_eq!(Groups::from_session(&value, &[]).sizes(), &Sizes::equal(Layout::Rows(2)));
        // An unknown layout falls back to one pane, whatever the sizes say.
        let value = json!({"layout": "hexagon", "groups": [], "pane_sizes": {"columns": [0.3, 0.7]}});
        assert_eq!(Groups::from_session(&value, &[]).sizes(), &Sizes::equal(Layout::Single));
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
    fn tabs_can_open_after_the_active_one() {
        let mut groups = Groups::new();
        groups.activate_placed(1, true);
        groups.activate_placed(2, true);
        groups.activate_placed(3, true);
        assert_eq!(groups.groups()[0], group(&[1, 2, 3], Some(3)));
        groups.activate(1);
        groups.activate_placed(4, true);
        assert_eq!(groups.groups()[0], group(&[1, 4, 2, 3], Some(4)));
        // A tab already open keeps its place.
        groups.activate_placed(3, true);
        assert_eq!(groups.groups()[0], group(&[1, 4, 2, 3], Some(3)));
        groups.activate(1);
        groups.activate_placed(5, false);
        assert_eq!(groups.groups()[0], group(&[1, 4, 2, 3, 5], Some(5)));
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
