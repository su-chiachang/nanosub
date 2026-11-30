//! The read-only viewer for files too large for the editor: draws only the rows on screen,
//! straight from the memory-mapped file (see `paged`).
//!
//! The scroll position is the byte offset of the first visible row plus a fraction of a row,
//! never a pixel offset (an `f32` pixel offset loses whole rows past about 16 million pixels).
//! The scrollbar thumb shows that byte offset as a fraction of the file.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::paged::{self, DisplayLine, Matcher, PagedText, SearchJob};

actions!(
    huge_view,
    [
        LineUp,
        LineDown,
        PageUp,
        PageDown,
        FileStart,
        FileEnd,
        ScrollLeft,
        ScrollRight,
        Find,
        FindNext,
        FindPrevious,
        CopySelection,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        SelectPageUp,
        SelectPageDown,
        SelectLineStart,
        SelectLineEnd,
        SelectFileStart,
        SelectFileEnd,
        SelectAll
    ]
);

pub const KEY_CONTEXT: &str = "HugeView";

/// The viewer's bindings for `os`, written as on macOS (see `crate::keys`).
pub fn key_bindings(os: crate::keys::Os) -> Vec<KeyBinding> {
    let context = Some(KEY_CONTEXT);
    fn bind<A: Action>(os: crate::keys::Os, mac: &'static str, action: A, context: Option<&'static str>) -> Option<KeyBinding> {
        crate::keys::keys_for(mac, os).map(|keys| KeyBinding::new(keys, action, context))
    }
    [
        bind(os, "up", LineUp, context),
        bind(os, "down", LineDown, context),
        bind(os, "pageup", PageUp, context),
        bind(os, "pagedown", PageDown, context),
        bind(os, "home", FileStart, context),
        bind(os, "end", FileEnd, context),
        bind(os, "cmd-up", FileStart, context),
        bind(os, "cmd-down", FileEnd, context),
        bind(os, "left", ScrollLeft, context),
        bind(os, "right", ScrollRight, context),
        bind(os, "cmd-f", Find, context),
        bind(os, "cmd-g", FindNext, context),
        bind(os, "f3", FindNext, context),
        bind(os, "shift-f3", FindPrevious, context),
        bind(os, "cmd-shift-g", FindPrevious, context),
        bind(os, "cmd-c", CopySelection, context),
        bind(os, "shift-left", SelectLeft, context),
        bind(os, "shift-right", SelectRight, context),
        bind(os, "shift-up", SelectUp, context),
        bind(os, "shift-down", SelectDown, context),
        bind(os, "shift-pageup", SelectPageUp, context),
        bind(os, "shift-pagedown", SelectPageDown, context),
        bind(os, "cmd-shift-left", SelectLineStart, context),
        bind(os, "cmd-shift-right", SelectLineEnd, context),
        bind(os, "shift-home", SelectFileStart, context),
        bind(os, "shift-end", SelectFileEnd, context),
        bind(os, "cmd-shift-up", SelectFileStart, context),
        bind(os, "cmd-shift-down", SelectFileEnd, context),
        bind(os, "cmd-a", SelectAll, context),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Most bytes cmd-c puts on the clipboard.
const MAX_COPY_BYTES: u64 = 16 * 1024 * 1024;
const SCROLLBAR_WIDTH: f32 = 12.0;
const MIN_THUMB: f32 = 24.0;

#[derive(Clone, Copy)]
enum Drag {
    /// Dragging the scrollbar thumb, grabbed this far below its top.
    Thumb(f32),
    Select,
}

/// One row as drawn in the last frame, kept for mouse hit testing.
struct DrawnRow {
    range: Range<u64>,
    display: DisplayLine,
    /// For a row with characters other than ASCII (CJK, emoji, accents from a fallback font):
    /// the x position of every character boundary as the font lays them out, since such
    /// characters are not one column wide. None for ASCII rows, which use columns.
    xs: Option<Vec<f32>>,
}

impl DrawnRow {
    /// x of character boundary `index` (0 is the row's start).
    fn x_of(&self, index: usize, char_width: f32) -> f32 {
        match &self.xs {
            Some(xs) => xs.get(index).or(xs.last()).copied().unwrap_or(0.0),
            None => index as f32 * char_width,
        }
    }

    /// Width of the whole row.
    fn width(&self, char_width: f32) -> f32 {
        self.x_of(self.display.columns(), char_width)
    }

    /// The character boundary closest to `x`.
    fn index_at(&self, x: f32, char_width: f32) -> usize {
        match &self.xs {
            Some(xs) => {
                let after = xs.partition_point(|edge| *edge < x);
                match after {
                    0 => 0,
                    _ if after >= xs.len() => xs.len() - 1,
                    _ if x - xs[after - 1] <= xs[after] - x => after - 1,
                    _ => after,
                }
            }
            None => (x / char_width).round().max(0.0) as usize,
        }
    }
}

/// Layout numbers from the last frame.
#[derive(Clone, Copy)]
struct Metrics {
    line_height: f32,
    char_width: f32,
    gutter_width: f32,
}

struct FindBar {
    input: Entity<InputState>,
    _subscription: Subscription,
}

/// `NANOSUB_BENCH_HUGE_SWEEP`: moves the view through the whole file in equal byte steps, one
/// per frame (like dragging the thumb from top to bottom), then reports and quits.
struct Sweep {
    /// A next-frame callback is waiting (so render does not add a second one).
    scheduled: bool,
    step: usize,
    steps: usize,
    last: Option<Instant>,
    frames: Vec<f64>,
    /// When the last render started, and how long the view's own render code took.
    render_started: Option<Instant>,
    render_ms: Vec<f64>,
    /// From the start of a render until the frame was done (render, layout and paint).
    work_ms: Vec<f64>,
}

pub struct HugeView {
    text: PagedText,
    /// Set when the file can no longer be read safely; nothing is read while it is.
    broken: Option<String>,
    focus: FocusHandle,
    top: u64,
    /// How far (in rows, 0 to 1) the first row is scrolled out of view.
    fraction: f32,
    scroll_x: f32,
    tab_size: usize,
    font_family: Option<SharedString>,
    font_size: Option<f32>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    metrics: Metrics,
    rows: Vec<DrawnRow>,
    /// `max_top()` as of the last frame, for drawing the thumb without reading the file.
    max_top_value: Cell<u64>,
    drag: Option<Drag>,
    selection: Option<(u64, u64)>,
    /// The row a go-to-line landed on, drawn highlighted.
    marked: Option<u64>,
    find: Option<FindBar>,
    matcher: Option<Arc<Matcher>>,
    current: Option<Range<u64>>,
    job: Option<SearchJob>,
    job_task: Option<Task<()>>,
    pending_goto: Option<u64>,
    message: Option<String>,
    index_task: Option<Task<()>>,
    first_frame_reported: bool,
    sweep: Option<Sweep>,
    /// The file's language, for colouring the visible rows.
    language: Option<String>,
    /// The legacy encoding chosen with File: Reopen with Encoding (None: lossy UTF-8).
    legacy: Option<&'static encoding_rs::Encoding>,
    /// Keep this offset (the end of the selection moved by the keyboard) in view horizontally.
    reveal_byte: Option<u64>,
    /// Colour spans of a window of the file (absolute offsets), parsed from a fresh state.
    colours: Option<(Range<u64>, Colours)>,
    /// The window being parsed in the background.
    colour_job: Option<(Range<u64>, Task<()>)>,
}

type Colours = Arc<Vec<(Range<u64>, &'static str)>>;

impl Focusable for HugeView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Advances the sweep benchmark after each frame. The callback schedules the next one itself,
/// so the chain does not depend on this view being rendered in every frame.
fn schedule_sweep(entity: Entity<HugeView>, window: &Window) {
    window.on_next_frame(move |window, cx| {
        let again = entity.update(cx, |this, cx| {
            this.advance_sweep(cx);
            this.sweep.is_some()
        });
        if again {
            schedule_sweep(entity, window);
        }
    });
}

/// `NANOSUB_BENCH_HUGE` quits by itself once the index (and `NANOSUB_BENCH_FIND`) are done,
/// unless a scroll benchmark is running too.
fn bench_quits() -> bool {
    std::env::var("NANOSUB_BENCH_HUGE").is_ok_and(|value| value != "stay")
        && std::env::var_os("NANOSUB_BENCH_SCROLL").is_none()
        && std::env::var_os("NANOSUB_BENCH_HUGE_SWEEP").is_none()
}

/// The parsed find input: `case:` at the start makes it case-sensitive, like project search.
fn parse_needle(query: &str) -> (String, bool) {
    match query.strip_prefix("case:") {
        Some(rest) => (rest.to_owned(), false),
        None => (query.to_owned(), true),
    }
}

/// Splits ordered, possibly overlapping styled ranges into ordered non-overlapping pieces,
/// combining the styles where they overlap (later entries on top). Ranges must lie within
/// `len` and on character boundaries of the text; empty and out-of-range ones are dropped.
pub fn flatten_styles(len: usize, layers: &[(Range<usize>, HighlightStyle)]) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut points: Vec<usize> = layers
        .iter()
        .filter(|(range, _)| range.start < range.end && range.end <= len)
        .flat_map(|(range, _)| [range.start, range.end])
        .collect();
    points.sort_unstable();
    points.dedup();
    let mut out: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    for pair in points.windows(2) {
        let piece = pair[0]..pair[1];
        let mut style: Option<HighlightStyle> = None;
        for (range, layer) in layers {
            if range.start <= piece.start && piece.end <= range.end && range.end <= len {
                style = Some(match style {
                    Some(below) => below.highlight(*layer),
                    None => *layer,
                });
            }
        }
        if let Some(style) = style {
            match out.last_mut() {
                Some((last, last_style)) if last.end == piece.start && *last_style == style => last.end = piece.end,
                _ => out.push((piece, style)),
            }
        }
    }
    out
}

/// Character and row steps through the file for keyboard selection, in the encoding shown.
struct Nav<'a> {
    text: &'a PagedText,
    legacy: Option<&'static encoding_rs::Encoding>,
}

impl Nav<'_> {
    /// Offsets (relative to the row) where the characters of the row starting at `start` begin,
    /// in the encoding shown, plus the row's content end.
    fn char_starts(&self, start: u64) -> (Range<u64>, Vec<usize>) {
        let (row, _) = self.text.row_at(start);
        let bytes = self.text.bytes(row.clone());
        let mut starts: Vec<usize> = match self.legacy {
            Some(encoding) => {
                let mut starts: Vec<usize> = paged::decode_chars(bytes, encoding).into_iter().map(|(_, at)| at).collect();
                starts.dedup();
                starts
            }
            None => bytes.iter().enumerate().filter(|(_, byte)| (**byte & 0xc0) != 0x80).map(|(at, _)| at).collect(),
        };
        starts.push(bytes.len());
        (row, starts)
    }

    /// One character to the left or right of `at`; across a row end it goes to the
    /// neighbouring row (a line ending counts as one step).
    fn step_char(&self, at: u64, forward: bool) -> u64 {
        let start = self.text.line_start(at);
        let (row, starts) = self.char_starts(start);
        let offset = (at.min(row.end) - row.start) as usize;
        if forward {
            match starts.iter().find(|edge| **edge > offset) {
                Some(edge) => row.start + *edge as u64,
                None => self.text.next_line(start).unwrap_or(self.text.len()),
            }
        } else if offset == 0 {
            self.text.prev_line(start).map_or(0, |previous| self.text.row_at(previous).0.end)
        } else {
            row.start + starts.iter().rev().find(|edge| **edge < offset).copied().unwrap_or(0) as u64
        }
    }

    /// The same character column `rows` rows up (negative) or down.
    fn step_rows(&self, at: u64, rows: i64) -> u64 {
        let start = self.text.line_start(at);
        let (row, starts) = self.char_starts(start);
        let offset = (at.min(row.end) - row.start) as usize;
        let column = starts.partition_point(|edge| *edge < offset);
        let mut target = start;
        for _ in 0..rows.unsigned_abs() {
            let next = if rows > 0 { self.text.next_line(target) } else { self.text.prev_line(target) };
            match next {
                Some(next) => target = next,
                None => return if rows > 0 { self.text.len() } else { 0 },
            }
        }
        let (row, starts) = self.char_starts(target);
        row.start + starts.get(column).copied().unwrap_or(*starts.last().unwrap_or(&0)) as u64
    }

    /// The word around `at` (letters, digits and `_`, in the shown encoding), or the single
    /// character there.
    fn word_at(&self, at: u64) -> (u64, u64) {
        let start = self.text.line_start(at);
        let (row, _) = self.text.row_at(start);
        let bytes = self.text.bytes(row.clone());
        let chars: Vec<(char, usize)> = match self.legacy {
            Some(encoding) => paged::decode_chars(bytes, encoding),
            None => String::from_utf8_lossy(bytes).char_indices().map(|(index, character)| (character, index)).collect(),
        };
        // The lossy decoding can shift offsets after an invalid byte; clamp to the row.
        let offset = (at.min(row.end) - row.start) as usize;
        let Some(here) = chars.iter().rposition(|(_, from)| *from <= offset) else {
            return (at, at);
        };
        let is_word = |character: char| character.is_alphanumeric() || character == '_';
        let end_of = |index: usize| chars.get(index + 1).map_or(bytes.len(), |(_, from)| *from).min(bytes.len());
        if !is_word(chars[here].0) {
            return (row.start + chars[here].1.min(bytes.len()) as u64, row.start + end_of(here) as u64);
        }
        let mut first = here;
        while first > 0 && is_word(chars[first - 1].0) {
            first -= 1;
        }
        let mut last = here;
        while last + 1 < chars.len() && is_word(chars[last + 1].0) {
            last += 1;
        }
        (row.start + chars[first].1.min(bytes.len()) as u64, row.start + end_of(last) as u64)
    }

}

impl HugeView {
    pub fn new(text: PagedText, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let sweep = std::env::var_os("NANOSUB_BENCH_HUGE_SWEEP").map(|_| Sweep {
            scheduled: false,
            step: 0,
            steps: 600,
            last: None,
            frames: Vec::new(),
            render_started: None,
            render_ms: Vec::new(),
            work_ms: Vec::new(),
        });
        let mut view = Self {
            text,
            broken: None,
            focus: cx.focus_handle(),
            top: 0,
            fraction: 0.0,
            scroll_x: 0.0,
            tab_size: 4,
            font_family: None,
            font_size: None,
            bounds: Rc::new(Cell::new(Bounds::default())),
            metrics: Metrics { line_height: 20.0, char_width: 8.0, gutter_width: 60.0 },
            rows: Vec::new(),
            max_top_value: Cell::new(0),
            drag: None,
            selection: None,
            marked: None,
            find: None,
            matcher: None,
            current: None,
            job: None,
            job_task: None,
            pending_goto: None,
            message: None,
            index_task: None,
            first_frame_reported: false,
            sweep,
            language: None,
            legacy: None,
            reveal_byte: None,
            colours: None,
            colour_job: None,
        };
        if !view.text.encoding().supported() {
            view.broken = Some(
                "This file is UTF-16, which the large-file viewer does not support. \
                 Use File: Open in Editor Anyway to open it in the normal editor."
                    .to_owned(),
            );
        }
        view.watch_index(window, cx);
        view
    }

    /// Colours the visible rows with this language's grammar (a fresh parse of a window
    /// around them, so a construct that began far above can be coloured wrongly).
    pub fn set_language(&mut self, language: String, cx: &mut Context<Self>) {
        self.language = Some(language);
        self.colours = None;
        self.colour_job = None;
        cx.notify();
    }

    /// Colour spans for the rows in `visible`: those of the last parsed window, and when that
    /// does not cover them, a new window is parsed on a background thread (syntect needs about
    /// a millisecond per kilobyte, too slow for a frame).
    fn colour_spans(&mut self, visible: Range<u64>, cx: &mut Context<Self>) -> Colours {
        const BEFORE: u64 = 8 * 1024;
        const AFTER: u64 = 24 * 1024;
        const MAX_WINDOW: u64 = 256 * 1024;
        let covers = |window: &Range<u64>| window.start <= visible.start && visible.end <= window.end;
        let ready = self.colours.as_ref().is_some_and(|(window, _)| covers(window));
        // One parse at a time: while the view jumps around, a parse for a window that is no
        // longer on screen finishes first, then the next render asks for the current one.
        if !ready && self.colour_job.is_none() && let Some(language) = self.language.clone() {
            let start = self.text.line_start(visible.start.saturating_sub(BEFORE));
            let start = if start + 2 * BEFORE < visible.start { visible.start } else { start };
            let end = self.text.next_line(visible.end + AFTER).unwrap_or(self.text.len()).max(start);
            let text = (end - start <= MAX_WINDOW)
                .then(|| std::str::from_utf8(self.text.bytes(start..end)).ok().map(str::to_owned))
                .flatten();
            match text {
                Some(text) => {
                    let task = cx.spawn(async move |this, cx| {
                        let spans = cx
                            .background_executor()
                            .spawn(async move { crate::highlight::window_spans(&language, &text).unwrap_or_default() })
                            .await;
                        this.update(cx, |this, cx| {
                            if this.colour_job.as_ref().is_some_and(|(window, _)| *window == (start..end)) {
                                let spans = spans
                                    .into_iter()
                                    .map(|(range, name)| (start + range.start as u64..start + range.end as u64, name))
                                    .collect();
                                this.colours = Some((start..end, Arc::new(spans)));
                                this.colour_job = None;
                                cx.notify();
                            }
                        })
                        .ok();
                    });
                    self.colour_job = Some((start..end, task));
                }
                // Not UTF-8 or too long a window: leave it plain, and do not try again each frame.
                None => self.colours = Some((start..end, Arc::new(Vec::new()))),
            }
        }
        self.colours.as_ref().map(|(_, spans)| spans.clone()).unwrap_or_default()
    }

    pub fn set_text_settings(&mut self, family: Option<String>, size: Option<f32>, tab_size: usize, cx: &mut Context<Self>) {
        self.font_family = family.map(SharedString::from);
        self.font_size = size;
        self.tab_size = tab_size.clamp(1, 16);
        cx.notify();
    }

    /// Repaints while the index is being built, then runs a go-to-line that was waiting for it.
    fn watch_index(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.index_task = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let finished = this.update(cx, |this, cx| {
                    let done = this.text.index().is_some() || this.text.index_error().is_some();
                    if done {
                        if std::env::var_os("NANOSUB_BENCH_HUGE").is_some() {
                            println!(
                                "huge index: {:?} for {} lines, {}",
                                this.text.index_time().unwrap_or_default(),
                                this.text.total_lines().unwrap_or(0),
                                crate::memory_report()
                            );
                        }
                        if let Some(line) = this.pending_goto.take() {
                            this.goto_line(line, cx);
                        }
                        if bench_quits() && this.broken.is_some() {
                            cx.quit();
                        } else if bench_quits() {
                            match std::env::var("NANOSUB_BENCH_FIND") {
                                Ok(needle) => this.search_for(&needle, false, false, cx),
                                Err(_) => cx.quit(),
                            }
                        }
                    }
                    cx.notify();
                    done
                });
                if finished.unwrap_or(true) {
                    break;
                }
            }
        }));
    }

    /// True when the mapping may be read. If the file got shorter it is remapped first, and
    /// if that fails nothing is read any more.
    fn ensure_safe(&mut self, cx: &mut Context<Self>) -> bool {
        if self.broken.is_some() {
            return false;
        }
        if !self.text.intact() {
            self.remap(cx);
        }
        self.broken.is_none()
    }

    /// Called every two seconds by the app: remaps when the file changed on disk.
    pub fn check_disk(&mut self, cx: &mut Context<Self>) {
        if self.text.encoding().supported() && self.text.changed_on_disk() {
            self.remap(cx);
        }
    }

    /// Maps the file again (it changed on disk), keeping the position as far as it exists.
    fn remap(&mut self, cx: &mut Context<Self>) {
        let path = self.text.path().to_path_buf();
        match PagedText::open(&path) {
            Ok(text) => {
                self.text = text;
                self.broken = (!self.text.encoding().supported()).then(|| "The file is now UTF-16, which the large-file viewer does not support.".to_owned());
                if self.broken.is_none() {
                    self.top = self.text.line_start(self.top.min(self.text.len()));
                    self.top = self.top.min(self.max_top());
                }
                self.stop_search();
                self.current = None;
                self.selection = None;
                self.marked = None;
                self.rows.clear();
                self.colours = None;
                self.colour_job = None;
                self.message = Some("Reloaded: the file changed on disk".to_owned());
                if std::env::var_os("NANOSUB_BENCH_HUGE").is_some() {
                    println!("huge remap: {} bytes, top {}", self.text.len(), self.top);
                }
                let task = cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor().timer(Duration::from_millis(100)).await;
                        let finished = this.update(cx, |this, cx| {
                            cx.notify();
                            this.text.index().is_some() || this.text.index_error().is_some()
                        });
                        if finished.unwrap_or(true) {
                            break;
                        }
                    }
                });
                self.index_task = Some(task);
            }
            Err(error) => {
                self.rows.clear();
                self.broken = Some(format!("The file can no longer be read ({error}). Close this tab."));
                if std::env::var_os("NANOSUB_BENCH_HUGE").is_some() {
                    println!("huge remap failed: {error}");
                }
            }
        }
        cx.notify();
    }

    fn visible_rows(&self) -> usize {
        let height = self.bounds.get().size.height.as_f32();
        let height = if height > 0.0 { height } else { 800.0 };
        ((height / self.metrics.line_height).floor() as usize).max(1)
    }

    /// The last top row at which the end of the file is still at the bottom of the view.
    fn max_top(&self) -> u64 {
        let mut top = self.text.last_line_start();
        for _ in 1..self.visible_rows() {
            match self.text.prev_line(top) {
                Some(previous) => top = previous,
                None => break,
            }
        }
        top
    }

    /// Scrolls by `rows` (positive is down), keeping fractions for smooth trackpad scrolling.
    fn scroll_rows(&mut self, rows: f32, cx: &mut Context<Self>) {
        if !self.ensure_safe(cx) || !rows.is_finite() {
            return;
        }
        // The go-to-line mark (and the line the status bar shows for it) lasts until the view moves.
        self.marked = None;
        let total = self.fraction + rows.clamp(-100_000.0, 100_000.0);
        let whole = total.floor();
        self.fraction = total - whole;
        let max_top = self.max_top();
        let mut steps = whole as i64;
        while steps > 0 {
            if self.top >= max_top {
                break;
            }
            match self.text.next_line(self.top) {
                Some(next) => self.top = next,
                None => break,
            }
            steps -= 1;
        }
        while steps < 0 {
            match self.text.prev_line(self.top) {
                Some(previous) => self.top = previous,
                None => {
                    self.fraction = 0.0;
                    break;
                }
            }
            steps += 1;
        }
        if self.top >= max_top {
            self.top = max_top;
            self.fraction = 0.0;
        }
        cx.notify();
    }

    /// Puts `byte`'s row near the top of the view (a third of the way down).
    fn reveal(&mut self, byte: u64) {
        let mut top = self.text.line_start(byte);
        for _ in 0..self.visible_rows() / 3 {
            match self.text.prev_line(top) {
                Some(previous) => top = previous,
                None => break,
            }
        }
        self.top = top.min(self.max_top());
        self.fraction = 0.0;
    }

    /// Sets the view to a byte fraction of the file (the scrollbar).
    fn scroll_to_fraction(&mut self, fraction: f64, cx: &mut Context<Self>) {
        if !self.ensure_safe(cx) {
            return;
        }
        self.marked = None;
        let max_top = self.max_top();
        let target = (fraction.clamp(0.0, 1.0) * max_top as f64) as u64;
        self.top = self.text.line_start(target).min(max_top);
        self.fraction = 0.0;
        cx.notify();
    }

    /// Bench: scroll by pixels, as the editor's scroll benchmark does.
    pub fn bench_scroll(&mut self, pixels: f32, cx: &mut Context<Self>) {
        let rows = pixels / self.metrics.line_height;
        self.scroll_rows(rows, cx);
    }

    /// Goes to one-based `line`; waits for the index if it is not ready.
    pub fn goto_line(&mut self, line: u64, cx: &mut Context<Self>) {
        if !self.ensure_safe(cx) {
            return;
        }
        match self.text.line_to_byte(line.saturating_sub(1)) {
            Some(byte) => {
                self.reveal(byte);
                self.marked = Some(self.text.line_start(byte));
                self.message = None;
            }
            None => {
                self.pending_goto = Some(line);
                self.message = Some(match self.text.index_error() {
                    Some(error) => format!("Cannot go to a line: {error}"),
                    None => format!(
                        "Counting lines ({:.0}%); going to line {line} when done",
                        self.text.index_progress() * 100.0
                    ),
                });
            }
        }
        cx.notify();
    }

    /// Text for the status bar.
    pub fn status(&self) -> String {
        // Called from the app's own frames, which may come before this view has remapped a
        // file that got shorter, so it checks before reading.
        if self.broken.is_some() || !self.text.intact() {
            return "Large file (read-only, memory-mapped)".to_owned();
        }
        let line = self.text.byte_to_line(self.marked.unwrap_or(self.top));
        let total = match self.text.total_lines() {
            Some(total) => format!("{total}"),
            None => format!(
                "~{} (counting lines, {:.0}%)",
                (self.text.byte_to_line(self.text.len()).line + 1),
                self.text.index_progress() * 100.0
            ),
        };
        let approximate = if line.exact { "" } else { "~" };
        format!(
            "Large file (read-only, memory-mapped)    Line {approximate}{} of {total}    {:.1} MB",
            line.line + 1,
            self.text.len() as f64 / (1024.0 * 1024.0)
        )
    }

    pub fn encoding_label(&self) -> String {
        match (self.text.encoding(), self.legacy) {
            (paged::Encoding::Utf8, Some(encoding)) => encoding.name().to_owned(),
            (paged::Encoding::Utf8, None) => "UTF-8 (lossy)".to_owned(),
            (paged::Encoding::Utf16Le, _) => "UTF-16 LE (not supported)".to_owned(),
            (paged::Encoding::Utf16Be, _) => "UTF-16 BE (not supported)".to_owned(),
        }
    }

    /// Shows the file in a legacy encoding (None or UTF-8: lossy UTF-8 again). Rows are split
    /// at newline bytes, which is right for every encoding offered (all are ASCII-compatible,
    /// and none uses 0x0A inside a character). UTF-16 files stay unsupported.
    pub fn set_legacy_encoding(&mut self, encoding: Option<&'static encoding_rs::Encoding>, cx: &mut Context<Self>) -> Result<(), String> {
        if !self.text.encoding().supported() {
            return Err("This file is UTF-16, which the large-file viewer does not support.".to_owned());
        }
        self.legacy = encoding.filter(|encoding| *encoding != encoding_rs::UTF_8);
        self.stop_search();
        self.matcher = None;
        self.current = None;
        self.colours = None;
        self.colour_job = None;
        self.message = Some(format!("Showing the file as {}", self.encoding_label()));
        cx.notify();
        Ok(())
    }

    /// A find needle as the bytes it has in the file.
    fn encode_needle(&self, needle: &str) -> Vec<u8> {
        match self.legacy {
            Some(encoding) => encoding.encode(needle).0.into_owned(),
            None => needle.as_bytes().to_vec(),
        }
    }

    fn line_up(&mut self, _: &LineUp, _: &mut Window, cx: &mut Context<Self>) {
        self.fraction = 0.0;
        self.scroll_rows(-1.0, cx);
    }

    fn line_down(&mut self, _: &LineDown, _: &mut Window, cx: &mut Context<Self>) {
        self.fraction = 0.0;
        self.scroll_rows(1.0, cx);
    }

    fn page_up(&mut self, _: &PageUp, _: &mut Window, cx: &mut Context<Self>) {
        self.fraction = 0.0;
        self.scroll_rows(-(self.visible_rows().saturating_sub(1).max(1) as f32), cx);
    }

    fn page_down(&mut self, _: &PageDown, _: &mut Window, cx: &mut Context<Self>) {
        self.fraction = 0.0;
        self.scroll_rows(self.visible_rows().saturating_sub(1).max(1) as f32, cx);
    }

    fn file_start(&mut self, _: &FileStart, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        self.top = 0;
        self.fraction = 0.0;
        cx.notify();
    }

    fn file_end(&mut self, _: &FileEnd, _: &mut Window, cx: &mut Context<Self>) {
        if self.ensure_safe(cx) {
            self.marked = None;
            self.top = self.max_top();
            self.fraction = 0.0;
            cx.notify();
        }
    }

    fn scroll_left(&mut self, _: &ScrollLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.scroll_x = (self.scroll_x - 4.0 * self.metrics.char_width).max(0.0);
        cx.notify();
    }

    fn scroll_right(&mut self, _: &ScrollRight, _: &mut Window, cx: &mut Context<Self>) {
        self.scroll_x = (self.scroll_x + 4.0 * self.metrics.char_width).min(self.max_scroll_x());
        cx.notify();
    }

    fn max_scroll_x(&self) -> f32 {
        let char_width = self.metrics.char_width;
        let widest = self.rows.iter().map(|row| row.width(char_width)).fold(0.0, f32::max);
        let text_width = self.bounds.get().size.width.as_f32() - self.metrics.gutter_width - SCROLLBAR_WIDTH;
        (widest - text_width + 4.0 * char_width).max(0.0)
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(px(self.metrics.line_height));
        let (dx, dy) = (delta.x.as_f32(), delta.y.as_f32());
        if dy != 0.0 {
            self.scroll_rows(-dy / self.metrics.line_height, cx);
        }
        if dx != 0.0 {
            self.scroll_x = (self.scroll_x - dx).clamp(0.0, self.max_scroll_x());
            cx.notify();
        }
    }

    // ----- scrollbar -----

    fn thumb(&self) -> (f32, f32) {
        let height = self.bounds.get().size.height.as_f32().max(1.0);
        let len = self.text.len().max(1) as f64;
        let shown = self.rows.last().map_or(0, |row| row.range.end.saturating_sub(self.top)) as f64;
        let thumb = ((shown / len) as f32 * height).clamp(MIN_THUMB.min(height), height);
        let max_top = self.max_top_cached();
        let fraction = if max_top == 0 { 0.0 } else { (self.top as f64 / max_top as f64).min(1.0) as f32 };
        (fraction * (height - thumb), thumb)
    }

    /// `max_top` without touching the file, from what the last frame drew.
    fn max_top_cached(&self) -> u64 {
        self.max_top_value.get()
    }

    fn drag_thumb(&mut self, y: f32, grab: f32, cx: &mut Context<Self>) {
        let bounds = self.bounds.get();
        let (_, thumb) = self.thumb();
        let room = bounds.size.height.as_f32() - thumb;
        let fraction = if room > 0.0 { (y - bounds.origin.y.as_f32() - grab) / room } else { 0.0 };
        self.scroll_to_fraction(f64::from(fraction), cx);
    }

    fn on_scrollbar_down(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let bounds = self.bounds.get();
        let y = event.position.y.as_f32() - bounds.origin.y.as_f32();
        let (thumb_top, thumb) = self.thumb();
        let grab = if (thumb_top..thumb_top + thumb).contains(&y) { y - thumb_top } else { thumb / 2.0 };
        self.drag = Some(Drag::Thumb(grab));
        self.drag_thumb(event.position.y.as_f32(), grab, cx);
    }

    // ----- selection -----

    /// The file offset under a point of the text area, clamped to the drawn rows.
    fn byte_at(&self, position: Point<Pixels>) -> Option<u64> {
        let bounds = self.bounds.get();
        let metrics = self.metrics;
        let row_float = (position.y.as_f32() - bounds.origin.y.as_f32()) / metrics.line_height + self.fraction;
        let last = self.rows.len().checked_sub(1)?;
        let row = (row_float.max(0.0) as usize).min(last);
        let drawn = &self.rows[row];
        let x = position.x.as_f32() - bounds.origin.x.as_f32() - metrics.gutter_width + self.scroll_x;
        let column = drawn.index_at(x, metrics.char_width);
        let row_len = (drawn.range.end - drawn.range.start) as usize;
        Some(drawn.range.start + drawn.display.source_at_column(column, row_len) as u64)
    }

    fn on_text_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some(byte) = self.byte_at(event.position) else {
            return;
        };
        self.selection = match (event.modifiers.shift, self.selection, event.click_count) {
            (true, Some((anchor, _)), _) => Some((anchor, byte)),
            (_, _, 2) => Some(self.nav().word_at(byte)),
            (_, _, count) if count >= 3 => {
                let start = self.text.line_start(byte);
                let (row, next) = self.text.row_at(start);
                Some((start, next.unwrap_or(row.end)))
            }
            _ => Some((byte, byte)),
        };
        self.drag = Some(Drag::Select);
        cx.notify();
    }

    fn on_mouse_move(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        match self.drag {
            Some(Drag::Thumb(grab)) => self.drag_thumb(position.y.as_f32(), grab, cx),
            Some(Drag::Select) => {
                if let (Some(byte), Some((anchor, _))) = (self.byte_at(position), self.selection) {
                    self.selection = Some((anchor, byte));
                    cx.notify();
                }
            }
            None => {}
        }
    }

    fn copy_selection(&mut self, _: &CopySelection, _: &mut Window, cx: &mut Context<Self>) {
        let Some((anchor, head)) = self.selection else {
            return;
        };
        if anchor == head || !self.ensure_safe(cx) {
            return;
        }
        let start = anchor.min(head);
        let end = anchor.max(head).min(start + MAX_COPY_BYTES);
        let bytes = self.text.bytes(start..end);
        let text = match self.legacy {
            Some(encoding) => encoding.decode_without_bom_handling(bytes).0.into_owned(),
            None => String::from_utf8_lossy(bytes).into_owned(),
        };
        if anchor.max(head) > end {
            self.message = Some("Copied the first 16 MB of the selection".to_owned());
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        cx.notify();
    }

    // ----- keyboard selection -----

    fn nav(&self) -> Nav<'_> {
        Nav { text: &self.text, legacy: self.legacy }
    }

    /// Moves the end of the selection (starting one at the top of the view if there is none)
    /// and scrolls so it stays visible.
    fn move_head(&mut self, cx: &mut Context<Self>, motion: impl FnOnce(&Self, u64) -> u64) {
        if !self.ensure_safe(cx) {
            return;
        }
        let (anchor, head) = self.selection.unwrap_or((self.top, self.top));
        let head = motion(self, head).min(self.text.len());
        self.selection = Some((anchor, head));
        self.marked = None;
        self.reveal_byte = Some(head);
        let visible = self.visible_rows();
        let shown = self.rows.get(..visible.min(self.rows.len())).unwrap_or(&[]);
        let in_view = shown.first().zip(shown.last()).is_some_and(|(first, last)| first.range.start <= head && head <= last.range.end)
            && self.fraction == 0.0;
        if !in_view {
            let row = self.text.line_start(head);
            if row <= self.top {
                self.top = row;
            } else {
                let mut top = row;
                for _ in 1..visible {
                    match self.text.prev_line(top) {
                        Some(previous) => top = previous,
                        None => break,
                    }
                }
                self.top = top.min(self.max_top());
            }
            self.fraction = 0.0;
        }
        cx.notify();
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_head(cx, |this, at| this.nav().step_char(at, false));
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_head(cx, |this, at| this.nav().step_char(at, true));
    }

    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_head(cx, |this, at| this.nav().step_rows(at, -1));
    }

    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_head(cx, |this, at| this.nav().step_rows(at, 1));
    }

    fn select_page_up(&mut self, _: &SelectPageUp, _: &mut Window, cx: &mut Context<Self>) {
        let rows = self.visible_rows().saturating_sub(1).max(1) as i64;
        self.move_head(cx, |this, at| this.nav().step_rows(at, -rows));
    }

    fn select_page_down(&mut self, _: &SelectPageDown, _: &mut Window, cx: &mut Context<Self>) {
        let rows = self.visible_rows().saturating_sub(1).max(1) as i64;
        self.move_head(cx, |this, at| this.nav().step_rows(at, rows));
    }

    fn select_line_start(&mut self, _: &SelectLineStart, _: &mut Window, cx: &mut Context<Self>) {
        self.move_head(cx, |this, at| this.text.line_start(at));
    }

    fn select_line_end(&mut self, _: &SelectLineEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.move_head(cx, |this, at| this.text.row_at(this.text.line_start(at)).0.end);
    }

    fn select_file_start(&mut self, _: &SelectFileStart, _: &mut Window, cx: &mut Context<Self>) {
        self.move_head(cx, |_, _| 0);
    }

    fn select_file_end(&mut self, _: &SelectFileEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.move_head(cx, |this, _| this.text.len());
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        if self.ensure_safe(cx) {
            self.selection = Some((0, self.text.len()));
            if self.text.len() > MAX_COPY_BYTES {
                self.message = Some(format!("Selected the whole file; {}-c copies its first 16 MB", crate::keys::PRIMARY));
            }
            cx.notify();
        }
    }

    // ----- find -----

    fn open_find(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(find) = &self.find {
            find.input.update(cx, |input, cx| input.focus(window, cx));
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find (case-insensitive; case: for exact case)"));
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { shift, .. } = event {
                this.search(*shift, window, cx);
            }
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        self.find = Some(FindBar { input, _subscription: subscription });
        cx.notify();
    }

    fn close_find(&mut self, _: &crate::PromptCancel, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        self.stop_search();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn find_next(&mut self, _: &FindNext, window: &mut Window, cx: &mut Context<Self>) {
        self.search(false, window, cx);
    }

    fn find_previous(&mut self, _: &FindPrevious, window: &mut Window, cx: &mut Context<Self>) {
        self.search(true, window, cx);
    }

    fn stop_search(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel();
        }
        self.job_task = None;
    }

    /// Searches for the find input's text.
    fn search(&mut self, backward: bool, _: &mut Window, cx: &mut Context<Self>) {
        let Some(find) = &self.find else {
            return;
        };
        let (needle, case_insensitive) = parse_needle(&find.input.read(cx).value());
        self.search_for(&needle, case_insensitive, backward, cx);
    }

    /// Starts searching from the current match (or the top of the view), on a background thread.
    fn search_for(&mut self, needle: &str, case_insensitive: bool, backward: bool, cx: &mut Context<Self>) {
        if !self.ensure_safe(cx) {
            return;
        }
        let needle_bytes = self.encode_needle(needle);
        let Some(matcher) = Matcher::from_bytes(&needle_bytes, case_insensitive) else {
            self.matcher = None;
            self.current = None;
            self.message = Some("Type something to find".to_owned());
            cx.notify();
            return;
        };
        let from = match &self.current {
            Some(current) if !backward => current.start + 1,
            Some(current) => current.start,
            None => self.top,
        };
        self.stop_search();
        // A second matcher for the visible rows; the first one goes to the search thread.
        self.matcher = Matcher::from_bytes(&needle_bytes, case_insensitive).map(Arc::new);
        let job = self.text.start_search(matcher, from, backward);
        self.job = Some(job);
        let started = Instant::now();
        self.job_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(30)).await;
                let finished = this.update(cx, |this, cx| {
                    let Some(job) = &this.job else {
                        return true;
                    };
                    match job.result() {
                        None => {
                            this.message = Some(format!("Searching ({:.0}%)", job.progress() * 100.0));
                            cx.notify();
                            false
                        }
                        Some(result) => {
                            this.job = None;
                            if std::env::var_os("NANOSUB_BENCH_HUGE").is_some() {
                                println!("huge find: {:?} -> {result:?}, {}", started.elapsed(), crate::memory_report());
                                if bench_quits() {
                                    cx.quit();
                                }
                            }
                            match result {
                                Ok(Some(range)) => {
                                    this.message = None;
                                    if this.ensure_safe(cx) {
                                        let visible = this.rows.first().zip(this.rows.last()).is_some_and(|(first, last)| {
                                            first.range.start <= range.start && range.start < last.range.end
                                        }) && this.rows.len() >= this.visible_rows();
                                        if !visible {
                                            this.reveal(range.start);
                                        }
                                        this.current = Some(range);
                                    }
                                }
                                Ok(None) => this.message = Some("Not found".to_owned()),
                                Err(error) => this.message = Some(format!("Search stopped: {error}")),
                            }
                            cx.notify();
                            true
                        }
                    }
                });
                if finished.unwrap_or(true) {
                    break;
                }
            }
        }));
        cx.notify();
    }

    /// Keeps the current match, or the end of a selection moved by the keyboard, horizontally
    /// in view after the rows are laid out.
    fn reveal_current_column(&mut self) {
        let Some(at) = self.reveal_byte.take().or(self.current.as_ref().map(|current| current.start)) else {
            return;
        };
        let Some(row) = self.rows.iter().find(|row| row.range.start <= at && at <= row.range.end) else {
            return;
        };
        let column = row.display.column_of_source((at - row.range.start) as usize);
        let x = row.x_of(column, self.metrics.char_width);
        let width = self.bounds.get().size.width.as_f32() - self.metrics.gutter_width - SCROLLBAR_WIDTH;
        if x < self.scroll_x || x > self.scroll_x + width - 8.0 * self.metrics.char_width {
            self.scroll_x = (x - width / 3.0).max(0.0);
        }
    }

    fn advance_sweep(&mut self, cx: &mut Context<Self>) {
        let Some(sweep) = self.sweep.as_mut() else {
            return;
        };
        let now = Instant::now();
        if let Some(last) = sweep.last {
            sweep.frames.push(now.duration_since(last).as_secs_f64() * 1000.0);
        }
        sweep.last = Some(now);
        if let Some(started) = sweep.render_started.take() {
            sweep.work_ms.push(now.duration_since(started).as_secs_f64() * 1000.0);
        }
        if sweep.step > sweep.steps {
            let mut sorted = sweep.frames.clone();
            sorted.sort_by(f64::total_cmp);
            let median = |values: &[f64]| {
                let mut values = values.to_vec();
                values.sort_by(f64::total_cmp);
                values.get(values.len() / 2).copied().unwrap_or(0.0)
            };
            println!(
                "huge sweep: view render median {:.2} ms, render to end of frame median {:.2} ms",
                median(&sweep.render_ms),
                median(&sweep.work_ms)
            );
            if !sorted.is_empty() {
                let at = |fraction: f64| sorted[((sorted.len() - 1) as f64 * fraction) as usize];
                println!(
                    "huge sweep: {} frames through the file, median {:.2} ms, p95 {:.2} ms, max {:.2} ms, {}",
                    sorted.len(),
                    at(0.5),
                    at(0.95),
                    sorted[sorted.len() - 1],
                    crate::memory_report()
                );
            }
            self.sweep = None;
            cx.quit();
            return;
        }
        let fraction = sweep.step as f64 / sweep.steps as f64;
        sweep.step += 1;
        // Not `request_animation_frame`: this runs outside of a render. The notify draws the
        // next frame, which schedules the next step.
        self.scroll_to_fraction(fraction, cx);
        cx.notify();
    }
}

impl Render for HugeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let render_started = Instant::now();
        if let Some(sweep) = self.sweep.as_mut() {
            sweep.render_started = Some(render_started);
        }
        let theme = cx.theme();
        let family = self.font_family.clone().unwrap_or_else(|| theme.mono_font_family.clone());
        let font_size = self.font_size.unwrap_or(theme.mono_font_size.as_f32());
        let line_height = (font_size * 1.5).round().max(4.0);
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&font(family.clone()));
        let char_width = text_system
            .advance(font_id, px(font_size), 'm')
            .map(|size| size.width.as_f32())
            .unwrap_or(font_size * 0.6)
            .max(1.0);

        let background = theme.highlight_theme.style.editor_background.unwrap_or(theme.background);
        let foreground = theme.highlight_theme.style.editor_foreground.unwrap_or(theme.foreground);
        let line_number_color = theme.highlight_theme.style.editor_line_number.unwrap_or(theme.muted_foreground);
        let match_style = HighlightStyle { background_color: Some(theme.warning.opacity(0.35)), ..Default::default() };
        let current_style = HighlightStyle { background_color: Some(theme.warning.opacity(0.8)), ..Default::default() };
        let selection_style = HighlightStyle { background_color: Some(theme.selection), ..Default::default() };
        let marked_background = theme.highlight_theme.style.editor_active_line.unwrap_or(theme.muted);
        let (border, scrollbar_thumb, muted_foreground, popover) = (theme.border, theme.scrollbar_thumb, theme.muted_foreground, theme.background);

        let safe = self.ensure_safe(cx);
        let mut gutter = Vec::new();
        self.rows.clear();
        if safe {
            let wanted = self.visible_rows() + 2;
            let mut line = self.text.byte_to_line(self.top);
            for (index, range) in self.text.lines_from(self.top, wanted).into_iter().enumerate() {
                let starts_line = self.text.is_line_start(range.start);
                if index > 0 && starts_line {
                    line.line += 1;
                }
                let shown_end = range.end.min(range.start + paged::MAX_DISPLAY_BYTES as u64 + 4);
                let display = paged::display_line_in(self.text.bytes(range.start..shown_end), self.tab_size, self.legacy);
                gutter.push(match (starts_line, line.exact) {
                    (false, _) => "\u{22ef}".to_owned(),
                    (true, true) => format!("{}", line.line + 1),
                    (true, false) => format!("~{}", line.line + 1),
                });
                let xs = (!display.is_ascii()).then(|| {
                    let run = TextRun {
                        len: display.text.len(),
                        font: font(family.clone()),
                        color: foreground,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let shaped = text_system.shape_line(SharedString::from(display.text.clone()), px(font_size), &[run], None);
                    (0..=display.columns()).map(|index| shaped.x_for_index(display.char_text_offset(index)).as_f32()).collect()
                });
                self.rows.push(DrawnRow { range, display, xs });
            }
        }
        let digits = match self.text.total_lines() {
            Some(total) => total,
            None if safe => self.text.byte_to_line(self.text.len()).line + 1,
            None => 1,
        }
        .to_string()
        .len()
            + 1;
        self.metrics = Metrics { line_height, char_width, gutter_width: (digits as f32 + 2.0) * char_width };
        self.max_top_value.set(if safe { self.max_top() } else { 0 });
        self.reveal_current_column();
        self.scroll_x = self.scroll_x.clamp(0.0, self.max_scroll_x());

        if !self.first_frame_reported && !self.rows.is_empty() {
            self.first_frame_reported = true;
            if std::env::var_os("NANOSUB_BENCH_HUGE").is_some() {
                println!(
                    "huge first frame: {} rows, {:.1} ms after process start, {}",
                    self.rows.len(),
                    crate::since_start_ms(),
                    crate::memory_report()
                );
            }
        }

        // Not for a legacy encoding: the grammar reads UTF-8.
        let colour_layers: Vec<Vec<(Range<usize>, HighlightStyle)>> = match (self.language.is_some() && safe && self.legacy.is_none(), self.rows.first(), self.rows.last()) {
            (true, Some(first), Some(last)) => {
                let visible = first.range.start..last.range.end;
                let spans = self.colour_spans(visible, cx);
                let highlight_theme = cx.theme().highlight_theme.clone();
                self.rows
                    .iter()
                    .map(|row| {
                        let from = spans.partition_point(|(span, _)| span.end <= row.range.start);
                        spans[from..]
                            .iter()
                            .take_while(|(span, _)| span.start < row.range.end)
                            .filter_map(|(span, name)| {
                                let style = highlight_theme.style(name)?;
                                let start = (span.start.max(row.range.start) - row.range.start) as usize;
                                let end = (span.end.min(row.range.end) - row.range.start) as usize;
                                Some((row.display.text_range(start..end), style))
                            })
                            .collect()
                    })
                    .collect()
            }
            _ => Vec::new(),
        };
        let selection = self.selection.map(|(anchor, head)| anchor.min(head)..anchor.max(head)).filter(|range| !range.is_empty());
        let matcher = self.matcher.clone();
        let current = self.current.clone();
        let marked = self.marked;
        let view_width = match self.bounds.get().size.width.as_f32() {
            width if width > 0.0 => width,
            _ => window.viewport_size().width.as_f32(),
        };
        let first_column = ((self.scroll_x / char_width) as usize).saturating_sub(4);
        let column_count = (view_width / char_width).ceil() as usize + 8;
        let rows = self.rows.iter().enumerate().map(|(index, row)| {
            let mut layers: Vec<(Range<usize>, HighlightStyle)> = colour_layers.get(index).cloned().unwrap_or_default();
            let shown = row.range.start..row.range.end.min(row.range.start + paged::MAX_DISPLAY_BYTES as u64);
            if let Some(matcher) = &matcher {
                // Only the drawn bytes are searched (plus enough to see a match that starts there).
                let bytes = self.text.bytes(shown.start..row.range.end.min(shown.end + 256));
                for found in matcher.find_all(bytes) {
                    if found.start as u64 + shown.start >= shown.end {
                        break;
                    }
                    let absolute = shown.start + found.start as u64..shown.start + found.end as u64;
                    let style = if current.as_ref() == Some(&absolute) { current_style } else { match_style };
                    layers.push((row.display.text_range(found), style));
                }
            }
            if let Some(selection) = &selection
                && selection.start < row.range.end.max(row.range.start + 1)
                && selection.end > row.range.start
            {
                let start = selection.start.max(row.range.start) - row.range.start;
                let end = selection.end.min(row.range.end) - row.range.start;
                layers.push((row.display.text_range(start as usize..end as usize), selection_style));
            }
            // Only the columns that can be on screen are shaped, so a 4,000-character row costs
            // no more than a short one. (Columns are a monospace assumption.)
            // Rows laid out by the font (`xs`) are drawn whole: their columns are not positions.
            let (window, pad_columns) = match row.xs {
                Some(_) => (0..row.display.text.len(), 0),
                None => (row.display.columns_range(first_column..first_column + column_count), first_column),
            };
            let highlights: Vec<(Range<usize>, HighlightStyle)> = flatten_styles(row.display.text.len(), &layers)
                .into_iter()
                .filter_map(|(range, style)| {
                    let start = range.start.max(window.start);
                    let end = range.end.min(window.end);
                    (start < end).then(|| (start - window.start..end - window.start, style))
                })
                .collect();
            div()
                .h(px(line_height))
                .w_full()
                .flex_none()
                .whitespace_nowrap()
                .pl(px(pad_columns as f32 * char_width))
                .when(marked == Some(row.range.start), |row| row.bg(marked_background))
                .child(StyledText::new(row.display.text[window].to_owned()).with_highlights(highlights))
        });
        let gutter_rows = gutter.into_iter().map(|label| {
            div()
                .h(px(line_height))
                .flex_none()
                .flex()
                .justify_end()
                .pr(px(char_width))
                .whitespace_nowrap()
                .child(label)
        });

        let offset_y = -self.fraction * line_height;
        let (thumb_top, thumb_height) = self.thumb();
        let notice = self.broken.clone().or_else(|| self.message.clone());
        let this = cx.weak_entity();
        let bounds_cell = self.bounds.clone();
        let dragging = self.drag.is_some();
        if let Some(sweep) = self.sweep.as_mut() {
            sweep.render_ms.push(render_started.elapsed().as_secs_f64() * 1000.0);
            if !sweep.scheduled {
                sweep.scheduled = true;
                schedule_sweep(cx.entity(), window);
            }
        }

        let text_area = div()
            .id("huge-text")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_text_down))
            .child(
                div()
                    .absolute()
                    .top(px(offset_y))
                    .left(px(-self.scroll_x))
                    .flex()
                    .flex_col()
                    .children(rows),
            );

        let scrollbar = div()
            .id("huge-scrollbar")
            .absolute()
            .top_0()
            .right_0()
            .w(px(SCROLLBAR_WIDTH))
            .h_full()
            .bg(background)
            .border_l_1()
            .border_color(border)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_scrollbar_down))
            .child(
                div()
                    .absolute()
                    .top(px(thumb_top))
                    .left(px(2.0))
                    .right(px(2.0))
                    .h(px(thumb_height))
                    .rounded(px(4.0))
                    .bg(scrollbar_thumb),
            );

        let find_bar = self.find.as_ref().map(|find| {
            div()
                .absolute()
                .top(px(6.0))
                .right(px(SCROLLBAR_WIDTH + 8.0))
                .w(px(320.0))
                .p(px(6.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(border)
                .bg(popover)
                .shadow_md()
                .key_context("Prompt")
                .on_action(cx.listener(Self::close_find))
                .child(Input::new(&find.input))
        });
        let notice = notice.map(|text| {
            div()
                .absolute()
                .bottom(px(6.0))
                .right(px(SCROLLBAR_WIDTH + 8.0))
                .max_w(px(520.0))
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(4.0))
                .border_1()
                .border_color(border)
                .bg(popover)
                .text_size(px(12.0))
                .text_color(muted_foreground)
                .child(text)
        });

        div()
            .id("huge-view")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::line_up))
            .on_action(cx.listener(Self::line_down))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::file_start))
            .on_action(cx.listener(Self::file_end))
            .on_action(cx.listener(Self::scroll_left))
            .on_action(cx.listener(Self::scroll_right))
            .on_action(cx.listener(Self::open_find))
            .on_action(cx.listener(Self::find_next))
            .on_action(cx.listener(Self::find_previous))
            .on_action(cx.listener(Self::copy_selection))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_page_up))
            .on_action(cx.listener(Self::select_page_down))
            .on_action(cx.listener(Self::select_line_start))
            .on_action(cx.listener(Self::select_line_end))
            .on_action(cx.listener(Self::select_file_start))
            .on_action(cx.listener(Self::select_file_end))
            .on_action(cx.listener(Self::select_all))
            .on_scroll(cx.listener(Self::on_scroll))
            // The capture-phase handler below is only registered once a frame has been painted
            // with the drag on; a click whose button comes up before that frame would otherwise
            // leave the drag on, and the next mouse move would change the selection.
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| {
                if this.drag.take().is_some() {
                    cx.notify();
                }
            }))
            .relative()
            .size_full()
            .flex()
            .overflow_hidden()
            .bg(background)
            .text_color(foreground)
            .font_family(family)
            .text_size(px(font_size))
            .line_height(px(line_height))
            .child(
                div()
                    .w(px(self.metrics.gutter_width))
                    .h_full()
                    .flex_none()
                    .overflow_hidden()
                    .text_color(line_number_color)
                    .child(div().absolute().top(px(offset_y)).w_full().flex().flex_col().children(gutter_rows)),
            )
            .child(text_area)
            .child(scrollbar)
            .child(
                canvas(
                    move |bounds, _, _| bounds,
                    move |_, bounds, window, _| {
                        bounds_cell.set(bounds);
                        if dragging {
                            let this_move = this.clone();
                            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                                if phase == DispatchPhase::Capture {
                                    this_move.update(cx, |this, cx| this.on_mouse_move(event.position, cx)).ok();
                                }
                            });
                            let this_up = this.clone();
                            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                                if phase == DispatchPhase::Capture {
                                    this_up
                                        .update(cx, |this, cx| {
                                            this.drag = None;
                                            cx.notify();
                                        })
                                        .ok();
                                }
                            });
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .children(find_bar)
            .children(notice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn styles_are_flattened_in_order_without_overlap() {
        let red = HighlightStyle { color: Some(hsla(0.0, 1.0, 0.5, 1.0)), ..Default::default() };
        let back = HighlightStyle { background_color: Some(hsla(0.5, 1.0, 0.5, 1.0)), ..Default::default() };
        let flat = flatten_styles(10, &[(2..6, red), (4..8, back), (9..20, red), (3..3, red)]);
        assert_eq!(flat.iter().map(|(range, _)| range.clone()).collect::<Vec<_>>(), vec![2..4, 4..6, 6..8]);
        assert_eq!(flat[1].1.color, red.color);
        assert_eq!(flat[1].1.background_color, back.background_color);
        assert!(flatten_styles(0, &[(0..1, red)]).is_empty());
    }

    #[core::prelude::v1::test]
    fn the_needle_prefix_selects_case() {
        assert_eq!(parse_needle("abc"), ("abc".to_owned(), true));
        assert_eq!(parse_needle("case:Abc"), ("Abc".to_owned(), false));
    }

    fn scratch(name: &str, bytes: &[u8]) -> (std::path::PathBuf, PagedText) {
        let directory = std::env::temp_dir().join(format!("nanosub-huge-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("file.txt");
        std::fs::write(&path, bytes).unwrap();
        let text = PagedText::open(&path).unwrap();
        (directory, text)
    }

    #[core::prelude::v1::test]
    fn keyboard_steps_follow_characters_rows_and_line_endings() {
        // "aé中\r\nxy\nlast": é is 2 bytes, 中 3, CRLF counts as one step.
        let bytes = "aé中\r\nxy\nlast".as_bytes();
        let (directory, text) = scratch("steps", bytes);
        let nav = Nav { text: &text, legacy: None };
        let rights: Vec<u64> = std::iter::successors(Some(0u64), |at| (*at < text.len()).then(|| nav.step_char(*at, true))).collect();
        assert_eq!(rights, vec![0, 1, 3, 6, 8, 9, 10, 11, 12, 13, 14, 15]);
        assert_eq!(nav.step_char(8, false), 6, "left from the next row lands before the CRLF");
        assert_eq!(nav.step_char(3, false), 1);
        assert_eq!(nav.step_char(0, false), 0);
        // Up and down keep the character column: column 2 (after é) of row 0 is column 2 of row 1.
        assert_eq!(nav.step_rows(3, 1), 10);
        assert_eq!(nav.step_rows(10, -1), 3);
        assert_eq!(nav.step_rows(6, 1), 10, "a column past the end of a short row stops at its end");
        assert_eq!(nav.step_rows(11, 1), 15);
        assert_eq!(nav.step_rows(15, 1), text.len());
        assert_eq!(nav.step_rows(1, -1), 0);
        // Words: letters (any script), digits and _.
        assert_eq!(nav.word_at(12), (11, 15));
        assert_eq!(nav.word_at(0), (0, 6));
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[core::prelude::v1::test]
    fn keyboard_steps_use_the_legacy_encoding() {
        // "a中文 b" in GBK: a, D6D0, CEC4, space, b.
        let (bytes, _, _) = encoding_rs::GBK.encode("a中文 b\n二");
        let (directory, text) = scratch("gbk", &bytes);
        let nav = Nav { text: &text, legacy: Some(encoding_rs::GBK) };
        let rights: Vec<u64> = std::iter::successors(Some(0u64), |at| (*at < text.len()).then(|| nav.step_char(*at, true))).collect();
        assert_eq!(rights, vec![0, 1, 3, 5, 6, 7, 8, 10]);
        assert_eq!(nav.word_at(4), (0, 5));
        assert_eq!(nav.step_rows(3, 1), 10, "column 2 of the next row is past its one character");
        // Read as UTF-8 the same bytes step one byte at a time (all invalid).
        let utf8 = Nav { text: &text, legacy: None };
        assert_eq!(utf8.step_char(1, true), 2);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[core::prelude::v1::test]
    fn laid_out_rows_map_x_to_characters() {
        let display = paged::display_line("a中b".as_bytes(), 4);
        let row = DrawnRow { range: 0..5, display: display.clone(), xs: Some(vec![0.0, 8.0, 24.0, 32.0]) };
        assert_eq!(row.index_at(15.0, 8.0), 1);
        assert_eq!(row.index_at(17.0, 8.0), 2);
        assert_eq!(row.index_at(100.0, 8.0), 3);
        assert_eq!(row.x_of(2, 8.0), 24.0);
        assert_eq!(row.width(8.0), 32.0);
        let ascii = DrawnRow { range: 0..3, display: paged::display_line(b"abc", 4), xs: None };
        assert_eq!(ascii.index_at(13.0, 8.0), 2);
        assert_eq!(ascii.width(8.0), 24.0);
        assert!(!display.is_ascii());
    }
}
