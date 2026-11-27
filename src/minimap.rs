//! The minimap: a narrow strip at the right edge of an editor pane that draws the document as
//! tiny bars, with a translucent box over the part the editor shows. This module is the pure
//! part (no gpui, no rope): what a line looks like as bars, which rows of the strip are drawn,
//! where the box is, and which scroll position a click or a drag in the strip asks for. The
//! glue in `main.rs` reads the editor's scroll position and lines and paints the result.
//!
//! Nothing is cached: every frame summarizes only the lines of the rows that are drawn (the
//! strip's height divided by `ROW_HEIGHT`), and each line is read only up to the last column
//! the strip can show, so the cost of a frame depends on the strip's size, not the file's.
//!
//! When the document has more rows than fit, the strip scrolls with the editor like a
//! scrollbar: the box sits at `fraction * (strip height - box height)`, where `fraction` is
//! how far the editor is scrolled, and the strip is offset so the bars under the box are the
//! lines the editor shows. A drag maps the mouse back to that fraction, so the box stays
//! under the mouse.

// Tunables, in logical pixels unless stated otherwise.

/// Width of the strip.
pub const WIDTH: f32 = 90.0;
/// Height of one row of the strip (one line, or one bucket of lines in a big file).
pub const ROW_HEIGHT: f32 = 2.0;
/// Height of a bar inside its row.
pub const BAR_HEIGHT: f32 = 1.0;
/// Width of one text column.
pub const COLUMN_WIDTH: f32 = 0.8;
/// Empty space left and right of the bars.
pub const PADDING: f32 = 4.0;
/// Opacity of the bars (the theme's text colour at this opacity).
pub const TEXT_OPACITY: f32 = 0.4;
/// Opacity of the visible-range box (the theme's text colour at this opacity).
pub const BOX_OPACITY: f32 = 0.1;
/// Opacity of the box while it is dragged.
pub const BOX_DRAG_OPACITY: f32 = 0.18;
/// The box is never shorter than this, so it can be grabbed.
pub const MIN_BOX_HEIGHT: f32 = 8.0;
/// A line with more words than this draws the rest as one bar.
pub const MAX_RUNS_PER_LINE: usize = 12;
/// Up to this many lines get a row each; a longer document puts several lines in one row (and
/// draws the first of them), so it never has more rows than this.
pub const BUCKET_THRESHOLD: usize = 20_000;

/// The text columns the strip can show; a line is not read past this.
pub fn max_columns() -> usize {
    (((WIDTH - 2.0 * PADDING) / COLUMN_WIDTH).ceil() as usize).max(1)
}

/// A stretch of non-blank characters on one line, in columns (tabs expanded).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub start: usize,
    pub len: usize,
}

/// The bars of one line: every run of non-blank characters, with tabs expanded to the next
/// multiple of `tab_size`. Reading stops at `max_columns`; runs after the first
/// `MAX_RUNS_PER_LINE - 1` are joined into the last one. `out` is cleared first.
pub fn summarize_line(chars: impl Iterator<Item = char>, tab_size: usize, max_columns: usize, out: &mut Vec<Run>) {
    out.clear();
    let tab_size = tab_size.max(1);
    let mut column = 0usize;
    let mut start: Option<usize> = None;
    let close = |start: &mut Option<usize>, end: usize, out: &mut Vec<Run>| {
        if let Some(begin) = start.take() {
            if out.len() >= MAX_RUNS_PER_LINE.max(1) {
                let last = out.last_mut().expect("at least one run");
                last.len = end - last.start;
            } else {
                out.push(Run { start: begin, len: end - begin });
            }
        }
    };
    for ch in chars {
        if column >= max_columns {
            break;
        }
        match ch {
            '\n' => break,
            '\t' => {
                close(&mut start, column, out);
                column = (column / tab_size + 1) * tab_size;
            }
            ch if ch.is_whitespace() || ch.is_control() => {
                close(&mut start, column, out);
                column += 1;
            }
            _ => {
                start.get_or_insert(column);
                column += 1;
            }
        }
    }
    close(&mut start, column.min(max_columns), out);
}

/// How many lines share one row: 1 up to `BUCKET_THRESHOLD` lines, then just enough that
/// there are at most `BUCKET_THRESHOLD` rows.
pub fn lines_per_row(line_count: usize) -> usize {
    if line_count <= BUCKET_THRESHOLD {
        1
    } else {
        line_count.div_ceil(BUCKET_THRESHOLD)
    }
}

/// Horizontal place of a run's bar inside the strip, clipped to the strip; None when nothing
/// of it is visible.
pub fn bar_span(run: Run) -> Option<(f32, f32)> {
    let left = PADDING + run.start as f32 * COLUMN_WIDTH;
    let right = (PADDING + (run.start + run.len) as f32 * COLUMN_WIDTH).min(WIDTH - PADDING);
    (right > left).then_some((left, right - left))
}

/// What the editor shows, in buffer lines (fractions mean part of a line is scrolled off).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub line_count: usize,
    /// The line at the top of the viewport, with the part of it scrolled off as a fraction.
    pub first_line: f64,
    /// How many lines the viewport holds.
    pub visible_lines: f64,
    /// How far the editor is scrolled: 0 at the top, 1 at the bottom.
    pub scroll_fraction: f64,
}

/// Where the editor should scroll to, as asked by a click or a drag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScrollTarget {
    /// Put this (fractional) line at the top of the viewport.
    Line(f64),
    /// Scroll this far: 0 is the top, 1 the bottom.
    Fraction(f64),
}

/// The layout of one strip for one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub strip_height: f32,
    pub lines_per_row: usize,
    pub rows: usize,
    /// The document is taller than the strip, so the strip scrolls with the editor.
    pub overflow: bool,
    /// How far the rows are scrolled up, in pixels.
    pub offset: f32,
    pub box_top: f32,
    pub box_height: f32,
    view: View,
}

impl Geometry {
    pub fn new(view: View, strip_height: f32) -> Self {
        let strip_height = strip_height.max(0.0);
        let lines_per_row = lines_per_row(view.line_count);
        let rows = view.line_count.div_ceil(lines_per_row);
        let first_row = (view.first_line / lines_per_row as f64) as f32;
        let visible_rows = (view.visible_lines / lines_per_row as f64) as f32;
        let content = rows as f32 * ROW_HEIGHT;
        let box_height = (visible_rows * ROW_HEIGHT).max(MIN_BOX_HEIGHT).min(strip_height);
        let overflow = content > strip_height;
        let (box_top, offset) = if overflow {
            let fraction = view.scroll_fraction.clamp(0.0, 1.0) as f32;
            let box_top = fraction * (strip_height - box_height);
            (box_top, (first_row * ROW_HEIGHT - box_top).max(0.0))
        } else {
            (first_row * ROW_HEIGHT, 0.0)
        };
        Self { strip_height, lines_per_row, rows, overflow, offset, box_top, box_height, view }
    }

    /// The rows that are at least partly inside the strip.
    pub fn rows_to_draw(&self) -> std::ops::Range<usize> {
        let first = ((self.offset / ROW_HEIGHT).floor().max(0.0) as usize).min(self.rows);
        let end = (((self.offset + self.strip_height) / ROW_HEIGHT).ceil().max(0.0) as usize).min(self.rows);
        first..end.max(first)
    }

    /// Top of row `row`, relative to the top of the strip.
    pub fn row_y(&self, row: usize) -> f32 {
        row as f32 * ROW_HEIGHT - self.offset
    }

    /// The line drawn in row `row` (the first line of its bucket).
    pub fn line_of_row(&self, row: usize) -> usize {
        row * self.lines_per_row
    }

    /// The (fractional) line under `y` (relative to the top of the strip), within the document.
    pub fn line_at(&self, y: f32) -> f64 {
        let row = ((y + self.offset) / ROW_HEIGHT).max(0.0) as f64;
        (row * self.lines_per_row as f64).min(self.view.line_count as f64)
    }

    pub fn box_contains(&self, y: f32) -> bool {
        y >= self.box_top && y < self.box_top + self.box_height
    }

    /// Where the mouse holds the box during a drag: its distance from the box's top, kept
    /// inside the box.
    pub fn grab_at(&self, y: f32) -> f32 {
        (y - self.box_top).clamp(0.0, self.box_height)
    }

    /// A click outside the box: put the line under the mouse in the middle of the editor.
    pub fn click_target(&self, y: f32) -> ScrollTarget {
        ScrollTarget::Line((self.line_at(y) - self.view.visible_lines / 2.0).max(0.0))
    }

    /// A drag with the box held `grab` pixels below its top: move the box's top to `y - grab`.
    pub fn drag_target(&self, y: f32, grab: f32) -> ScrollTarget {
        let top = y - grab;
        if self.overflow {
            let room = self.strip_height - self.box_height;
            if room <= 0.0 {
                return ScrollTarget::Fraction(0.0);
            }
            ScrollTarget::Fraction((top / room).clamp(0.0, 1.0) as f64)
        } else {
            ScrollTarget::Line((top / ROW_HEIGHT).max(0.0) as f64 * self.lines_per_row as f64)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(text: &str) -> Vec<Run> {
        runs_with(text, 4, 1000)
    }

    fn runs_with(text: &str, tab: usize, columns: usize) -> Vec<Run> {
        let mut out = Vec::new();
        summarize_line(text.chars(), tab, columns, &mut out);
        out
    }

    fn run(start: usize, len: usize) -> Run {
        Run { start, len }
    }

    /// A plain editor with no wrapping: `viewport` lines tall, the top at `top`, and no scrolling
    /// past the last line.
    fn view(lines: usize, viewport: f64, top: f64) -> View {
        let max = (lines as f64 - viewport).max(0.0);
        let top = top.clamp(0.0, max);
        View {
            line_count: lines,
            first_line: top,
            visible_lines: viewport,
            scroll_fraction: if max > 0.0 { top / max } else { 0.0 },
        }
    }

    /// What that editor shows after being asked to scroll to `target`.
    fn scrolled(lines: usize, viewport: f64, target: ScrollTarget) -> View {
        let max = (lines as f64 - viewport).max(0.0);
        let top = match target {
            ScrollTarget::Line(line) => line,
            ScrollTarget::Fraction(fraction) => fraction * max,
        };
        view(lines, viewport, top)
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn a_blank_line_has_no_bars() {
        assert!(runs("").is_empty());
        assert!(runs("    \t  ").is_empty());
        assert!(runs("\r").is_empty());
    }

    #[test]
    fn words_become_runs_after_the_indentation() {
        assert_eq!(runs("    let x = 1;"), vec![run(4, 3), run(8, 1), run(10, 1), run(12, 2)]);
        assert_eq!(runs("word"), vec![run(0, 4)]);
    }

    #[test]
    fn tabs_expand_to_the_next_stop() {
        assert_eq!(runs_with("\tx", 4, 100), vec![run(4, 1)]);
        assert_eq!(runs_with("ab\tc", 4, 100), vec![run(0, 2), run(4, 1)]);
        assert_eq!(runs_with("\t\tx", 8, 100), vec![run(16, 1)]);
        // A tab size of 0 is treated as 1 rather than dividing by zero.
        assert_eq!(runs_with("\tx", 0, 100), vec![run(1, 1)]);
    }

    #[test]
    fn line_endings_are_not_drawn() {
        assert_eq!(runs("ab\r"), vec![run(0, 2)]);
        assert_eq!(runs("ab\r\n"), vec![run(0, 2)]);
        assert_eq!(runs("ab\ncd"), vec![run(0, 2)]);
    }

    #[test]
    fn reading_stops_at_the_last_column_shown() {
        assert_eq!(runs_with("abcdefghij", 4, 4), vec![run(0, 4)]);
        assert_eq!(runs_with("ab cdefgh", 4, 5), vec![run(0, 2), run(3, 2)]);
        // A tab that jumps past the edge ends the line.
        assert_eq!(runs_with("ab\tcd", 8, 6), vec![run(0, 2)]);
        // An endless line is read only up to the cap.
        let mut out = Vec::new();
        let mut read = 0;
        summarize_line(std::iter::repeat('x').inspect(|_| read += 1), 4, 50, &mut out);
        assert_eq!(out, vec![run(0, 50)]);
        assert!(read <= 51, "read {read} characters");
    }

    #[test]
    fn many_words_merge_into_the_last_bar() {
        let line = "a ".repeat(MAX_RUNS_PER_LINE + 5);
        let out = runs(&line);
        assert_eq!(out.len(), MAX_RUNS_PER_LINE);
        let last = out[MAX_RUNS_PER_LINE - 1];
        assert_eq!(last.start, 2 * (MAX_RUNS_PER_LINE - 1));
        assert_eq!(last.start + last.len, 2 * (MAX_RUNS_PER_LINE + 5) - 1);
    }

    #[test]
    fn the_output_is_reused() {
        let mut out = vec![run(9, 9)];
        summarize_line("x".chars(), 4, 10, &mut out);
        assert_eq!(out, vec![run(0, 1)]);
    }

    #[test]
    fn wide_and_combining_text_counts_one_column_per_character() {
        assert_eq!(runs("中文 x"), vec![run(0, 2), run(3, 1)]);
        assert_eq!(runs("\u{a0}x"), vec![run(1, 1)]);
    }

    #[test]
    fn bars_are_clipped_to_the_strip() {
        let (left, width) = bar_span(run(0, 3)).unwrap();
        assert!(near(left, PADDING) && near(width, 3.0 * COLUMN_WIDTH));
        let (left, width) = bar_span(run(0, 100_000)).unwrap();
        assert!(near(left + width, WIDTH - PADDING));
        assert_eq!(bar_span(run(100_000, 5)), None);
        assert!(max_columns() as f32 * COLUMN_WIDTH >= WIDTH - 2.0 * PADDING);
    }

    #[test]
    fn small_files_get_a_row_per_line_and_big_ones_share_rows() {
        assert_eq!(lines_per_row(0), 1);
        assert_eq!(lines_per_row(1), 1);
        assert_eq!(lines_per_row(BUCKET_THRESHOLD), 1);
        assert_eq!(lines_per_row(BUCKET_THRESHOLD + 1), 2);
        assert_eq!(lines_per_row(271_131), 14);
        for lines in [20_001usize, 40_000, 40_001, 271_131, 10_000_000] {
            assert!(lines.div_ceil(lines_per_row(lines)) <= BUCKET_THRESHOLD, "{lines}");
        }
    }

    #[test]
    fn a_short_file_fits_and_the_box_follows_the_lines() {
        // 100 lines in a 900 px strip: 200 px of rows, no scrolling of the strip.
        let geometry = Geometry::new(view(100, 40.0, 30.0), 900.0);
        assert!(!geometry.overflow);
        assert_eq!(geometry.offset, 0.0);
        assert_eq!(geometry.rows, 100);
        assert!(near(geometry.box_top, 30.0 * ROW_HEIGHT));
        assert!(near(geometry.box_height, 40.0 * ROW_HEIGHT));
        assert_eq!(geometry.rows_to_draw(), 0..100);
        assert!(near(geometry.row_y(10), 10.0 * ROW_HEIGHT));
    }

    #[test]
    fn the_box_is_never_too_small_to_grab_or_taller_than_the_strip() {
        let geometry = Geometry::new(view(100, 1.0, 0.0), 900.0);
        assert!(near(geometry.box_height, MIN_BOX_HEIGHT));
        let geometry = Geometry::new(view(10_000, 5_000.0, 0.0), 300.0);
        assert!(near(geometry.box_height, 300.0));
    }

    #[test]
    fn a_long_file_scrolls_the_strip_and_the_box_moves_like_a_scrollbar() {
        // 1,000 lines = 2,000 px of rows in a 900 px strip.
        let strip = 900.0;
        let top = Geometry::new(view(1_000, 45.0, 0.0), strip);
        assert!(top.overflow);
        assert_eq!(top.offset, 0.0);
        assert_eq!(top.box_top, 0.0);
        let bottom = Geometry::new(view(1_000, 45.0, 955.0), strip);
        assert!(near(bottom.box_top, strip - bottom.box_height));
        assert!(near(bottom.offset, 2_000.0 - strip), "offset {}", bottom.offset);
        let middle = Geometry::new(view(1_000, 45.0, 477.5), strip);
        assert!(near(middle.box_top, (strip - middle.box_height) / 2.0));
        // The rows under the box are the lines the editor shows.
        assert!(near(middle.line_at(middle.box_top) as f32, 477.5));
    }

    #[test]
    fn only_the_rows_inside_the_strip_are_drawn() {
        let strip = 900.0;
        for (lines, top) in [(1_000, 500.0), (271_131, 135_000.0), (10_000_000, 9_999_000.0)] {
            let geometry = Geometry::new(view(lines, 45.0, top), strip);
            let rows = geometry.rows_to_draw();
            assert!(rows.len() as f32 <= strip / ROW_HEIGHT + 1.0, "{lines}: {rows:?}");
            assert!(geometry.row_y(rows.start) <= 0.0 && geometry.row_y(rows.start) > -ROW_HEIGHT);
            assert!(geometry.row_y(rows.end - 1) < strip);
            assert!(rows.end <= geometry.rows);
        }
        assert_eq!(Geometry::new(view(0, 45.0, 0.0), strip).rows_to_draw(), 0..0);
    }

    #[test]
    fn rows_and_lines_map_both_ways() {
        for lines in [100, 1_000, 50_000, 271_131] {
            let geometry = Geometry::new(view(lines, 45.0, lines as f64 / 3.0), 900.0);
            for row in geometry.rows_to_draw().step_by(37) {
                let y = geometry.row_y(row) + ROW_HEIGHT / 2.0;
                let line = geometry.line_at(y);
                assert_eq!((line as usize) / geometry.lines_per_row, row, "{lines} lines, row {row}");
                assert_eq!(geometry.line_of_row(row), row * geometry.lines_per_row);
            }
        }
    }

    #[test]
    fn line_at_stays_inside_the_document() {
        let geometry = Geometry::new(view(100, 40.0, 0.0), 900.0);
        assert_eq!(geometry.line_at(-50.0), 0.0);
        assert_eq!(geometry.line_at(5_000.0), 100.0);
    }

    #[test]
    fn a_click_centres_the_line_under_the_mouse() {
        let geometry = Geometry::new(view(1_000, 40.0, 0.0), 900.0);
        let y = 600.0; // row 300 while the strip is not scrolled
        assert_eq!(geometry.click_target(y), ScrollTarget::Line(300.0 - 20.0));
        let after = scrolled(1_000, 40.0, geometry.click_target(y));
        assert!(near((after.first_line + after.visible_lines / 2.0) as f32, 300.0));
        // Near the top the target does not go above the first line.
        assert_eq!(geometry.click_target(4.0), ScrollTarget::Line(0.0));
    }

    #[test]
    fn a_drag_keeps_the_box_under_the_mouse() {
        // Fits (100 lines), overflows (1,000 lines) and bucketed (100,000 lines, 5 per row).
        for lines in [100usize, 1_000, 100_000] {
            let strip = 900.0;
            let viewport = 45.0;
            let start = Geometry::new(view(lines, viewport, 0.0), strip);
            let grab = start.grab_at(start.box_top + 10.0);
            assert!(near(grab, 10.0));
            for y in [20.0f32, 150.0, 333.0, 600.0] {
                let before = Geometry::new(view(lines, viewport, 0.0), strip);
                let after = Geometry::new(scrolled(lines, viewport, before.drag_target(y, grab)), strip);
                // Where the box can go: anywhere in the strip when the strip scrolls, otherwise
                // as far as the editor can scroll.
                let expected = if after.overflow {
                    (y - grab).clamp(0.0, strip - after.box_height)
                } else {
                    let last_top = (lines as f64 - viewport) as f32 / after.lines_per_row as f32 * ROW_HEIGHT;
                    (y - grab).clamp(0.0, last_top)
                };
                assert!(near(after.box_top, expected), "{lines} lines, y {y}: box at {}, expected {expected}", after.box_top);
                // Dragging again from where it landed asks for the same place (no runaway).
                assert_eq!(after.drag_target(y, grab), before.drag_target(y, grab), "{lines} lines, y {y}");
            }
        }
    }

    #[test]
    fn a_drag_past_the_ends_stops_at_the_ends() {
        let geometry = Geometry::new(view(1_000, 45.0, 400.0), 900.0);
        assert_eq!(geometry.drag_target(-100.0, 5.0), ScrollTarget::Fraction(0.0));
        assert_eq!(geometry.drag_target(5_000.0, 5.0), ScrollTarget::Fraction(1.0));
        let short = Geometry::new(view(100, 45.0, 0.0), 900.0);
        assert_eq!(short.drag_target(-100.0, 5.0), ScrollTarget::Line(0.0));
    }

    #[test]
    fn the_grab_point_stays_inside_the_box() {
        let geometry = Geometry::new(view(1_000, 45.0, 0.0), 900.0);
        assert_eq!(geometry.grab_at(-30.0), 0.0);
        assert!(near(geometry.grab_at(10_000.0), geometry.box_height));
        assert!(geometry.box_contains(geometry.box_top + 1.0));
        assert!(!geometry.box_contains(geometry.box_top + geometry.box_height + 1.0));
    }

    #[test]
    fn a_strip_too_small_for_the_box_does_not_divide_by_zero() {
        let geometry = Geometry::new(view(1_000, 45.0, 10.0), 4.0);
        assert!(geometry.overflow);
        assert_eq!(geometry.drag_target(2.0, 1.0), ScrollTarget::Fraction(0.0));
        let empty = Geometry::new(view(1_000, 45.0, 10.0), 0.0);
        assert_eq!(empty.rows_to_draw().len(), 0);
    }

    #[test]
    fn a_bucketed_file_draws_the_first_line_of_each_bucket() {
        let geometry = Geometry::new(view(271_131, 45.0, 135_000.0), 900.0);
        assert_eq!(geometry.lines_per_row, 14);
        assert_eq!(geometry.rows, 271_131usize.div_ceil(14));
        let rows = geometry.rows_to_draw();
        assert_eq!(geometry.line_of_row(rows.start), rows.start * 14);
        // The box holds the editor's 45 lines, which is about 3 rows: the minimum applies.
        assert!(near(geometry.box_height, MIN_BOX_HEIGHT));
        // The line under the box's top is the editor's first line, to within one bucket.
        assert!((geometry.line_at(geometry.box_top) - 135_000.0).abs() <= 14.0);
    }
}
