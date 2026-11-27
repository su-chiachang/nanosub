//! Incremental syntax highlighting for files of any size.
//!
//! gpui-kit's own syntect highlighter reparses the whole document from the top on every
//! edit once it is larger than 64 KB, and shows no colour until that finishes, so a large
//! file waits seconds for colour (the practical meaning of its "50,000 lines" limit). This
//! replacement keeps a syntect parse state at a checkpoint every `INTERVAL_LINES` lines:
//!
//! * the file is parsed from the top in small time slices, so the UI never blocks and the
//!   first screen is coloured at once;
//! * after an edit only the edited interval is parsed again, and parsing stops as soon as
//!   the state at an old checkpoint is identical to the new one, so everything after it
//!   keeps its colours (shifted) without being parsed;
//! * until the first full parse reaches a place the user jumped to, a small window around
//!   it is parsed from a fresh state, which is right except just after a construct that
//!   started earlier (a block comment, say).
//!
//! The scope-to-colour-name mapping and the brace folding are taken from gpui-component's
//! syntect backend (Apache-2.0), which keeps them private.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ops::Range,
    rc::Rc,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread::Thread,
    time::{Duration, Instant},
};

use gpui_kit::component::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter,
    InputHighlighterFactory, Rope,
};
use gpui_kit::{Context, HighlightStyle, SharedString, Task, Window};
use syntect::{
    parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet},
    util::LinesWithEndings,
};

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// Lines between two checkpoints.
const INTERVAL_LINES: usize = 256;
/// Lines longer than this are left uncoloured (minified files), as gpui-kit does at paint time.
const MAX_PARSED_LINE_BYTES: usize = 20_000;
const CHUNK_BYTES: usize = 64 * 1024;
const FOLD_DEBOUNCE: Duration = Duration::from_millis(300);
/// Most text parsed on the spot for a place the main parse has not reached.
const PROVISIONAL_MAX_BYTES: usize = 48 * 1024;
/// Text parsed before and after the visible range, so a construct that began just above it
/// (a comment, a string) is usually still known.
const PROVISIONAL_CONTEXT: usize = 4 * 1024;
/// How many 10 ms waits a parallel parse allows for the theme lookup.
const THEME_WAITS: u32 = 100;
/// Texts at least this large get their first parse spread over several threads.
const PARALLEL_MIN_BYTES: usize = 512 * 1024;
/// Segments per thread a parallel first parse cuts the text into; threads take them from a
/// queue. One is fastest on sqlite3.c: each boundary is a chance of a wrong guess, and
/// smaller segments only help when the threads outnumber them.
const PARALLEL_SEGMENTS_PER_THREAD: usize = 1;
/// How far past its nominal place a segment boundary may move to land just after a line `}`.
const SNAP_WINDOW: usize = 64 * 1024;
/// Parallel first parses tried while the text keeps changing, before parsing in slices.
const PARALLEL_TRIES: u8 = 3;

type Spans = Vec<(Range<usize>, &'static str)>;

/// Every highlight name `semantic_name` can return. A stored span keeps an index into this
/// instead of a string pointer, and a name's bit (at most 64 names) lets the parser skip names
/// the theme does not colour.
const NAMES: &[&str] = &[
    "comment.doc", "comment", "string.escape", "string.regex", "string", "number", "boolean",
    "constant", "operator", "preproc", "keyword", "type", "function", "tag", "attribute", "label",
    "title", "variable.special", "property", "variable", "emphasis.strong", "emphasis",
    "link_uri", "text.literal", "punctuation.list_marker", "punctuation.bracket",
    "punctuation.delimiter", "punctuation",
];

fn name_index(scope: Scope) -> Option<u8> {
    let name = semantic_name(scope)?;
    let index = NAMES.iter().position(|known| *known == name);
    debug_assert!(index.is_some(), "{name} is missing from NAMES");
    index.map(|index| index as u8)
}

/// Whether names the theme draws in the default style may be left out of the stored spans.
/// Off when the user supplies a colour scheme, which may colour any name.
pub static SKIP_UNSTYLED_NAMES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Whether a large file's first parse may use several threads (setting `parallel_parse`). It is
/// about five times faster and keeps roughly 35 MB more memory afterwards (measured on a 10 MB file).
pub static PARALLEL_PARSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// A colour span in 12 bytes, relative to the start of its interval.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Compact {
    start: u32,
    len: u32,
    name: u8,
}

/// Where `parse_line` puts the spans it finds.
trait Sink {
    fn push(&mut self, range: Range<usize>, name: u8);
}

impl Sink for Vec<Compact> {
    fn push(&mut self, range: Range<usize>, name: u8) {
        let (Ok(start), Ok(len)) = (u32::try_from(range.start), u32::try_from(range.end - range.start)) else {
            return;
        };
        match self.last_mut() {
            Some(last) if last.name == name && last.start + last.len == start => last.len += len,
            _ => Vec::push(self, Compact { start, len, name }),
        }
    }
}

/// Parses a line only for the state it leaves behind.
struct Discard;

impl Sink for Discard {
    fn push(&mut self, _: Range<usize>, _: u8) {}
}

impl Sink for Spans {
    fn push(&mut self, range: Range<usize>, name: u8) {
        let name = NAMES[name as usize];
        match self.last_mut() {
            Some((last, last_name)) if last.end == range.start && *last_name == name => last.end = range.end,
            _ => Vec::push(self, (range, name)),
        }
    }
}

struct Checkpoint {
    /// Offset of the first byte of this interval (always the start of a line).
    byte: usize,
    /// Parser state at `byte`.
    state: (ParseState, ScopeStack),
    /// Colour spans of this interval, relative to `byte`.
    spans: Vec<Compact>,
    /// The interval was parsed to its end with a state that is known to be right.
    complete: bool,
}

struct Cursor {
    /// Start of the next line to parse.
    byte: usize,
    /// Index of the open interval in `Model::cps`.
    cp: usize,
    lines: usize,
    state: ParseState,
    scopes: ScopeStack,
}

/// Text the model reads. Chunks always start at a line start and end after a `\n` (or at the
/// end of the text).
pub trait Source {
    fn len(&self) -> usize;
    fn slice(&self, range: Range<usize>) -> String;

    fn chunk(&self, from: usize) -> Option<String> {
        let len = self.len();
        if from >= len {
            return None;
        }
        let mut end = (from + CHUNK_BYTES).min(len);
        loop {
            let mut text = self.slice(from..end);
            if end == len {
                return Some(text);
            }
            if let Some(last_newline) = text.rfind('\n') {
                text.truncate(last_newline + 1);
                return Some(text);
            }
            end = (end + (end - from)).min(len); // a very long line: look further
        }
    }
}

impl Source for Rope {
    fn len(&self) -> usize {
        Rope::len(self)
    }

    fn slice(&self, range: Range<usize>) -> String {
        // Callers pass line starts, which are char boundaries; the floor only guards the end.
        let end = self.floor_char_boundary(range.end.min(Rope::len(self)));
        let start = self.floor_char_boundary(range.start.min(end));
        Rope::slice(self, start..end).to_string()
    }
}

#[cfg(test)]
impl Source for String {
    fn len(&self) -> usize {
        str::len(self)
    }

    fn slice(&self, range: Range<usize>) -> String {
        self[range].to_owned()
    }
}

pub struct Model {
    syntax: &'static SyntaxReference,
    cps: Vec<Checkpoint>,
    /// Checkpoints from before the last edit, shifted to their new offsets: shown until the
    /// new parse passes them, and adopted as soon as it converges with one.
    stale: Vec<Checkpoint>,
    stale_pos: usize,
    cursor: Option<Cursor>,
    names: HashMap<Scope, Option<u8>>,
    /// Names (bit per `NAMES` entry) the theme draws in the default style; not stored.
    skip: u64,
    skip_probed: bool,
    /// Parallel first parses started since the last `reset`.
    parallel_tries: u8,
}

impl Model {
    pub fn new(syntax: &'static SyntaxReference) -> Self {
        let mut model = Self {
            syntax,
            cps: Vec::new(),
            stale: Vec::new(),
            stale_pos: 0,
            cursor: None,
            names: HashMap::new(),
            skip: 0,
            skip_probed: false,
            parallel_tries: 0,
        };
        model.reset();
        model
    }

    /// Forget everything (the whole text was replaced).
    pub fn reset(&mut self) {
        let state = ParseState::new(self.syntax);
        let scopes = ScopeStack::new();
        self.cps = vec![Checkpoint {
            byte: 0,
            state: (state.clone(), scopes.clone()),
            spans: Vec::new(),
            complete: false,
        }];
        self.stale.clear();
        self.stale_pos = 0;
        self.cursor = Some(Cursor { byte: 0, cp: 0, lines: 0, state, scopes });
        self.parallel_tries = 0;
    }

    /// Whether a parallel parse of the whole text is worth starting: the text is large and the
    /// parse in slices has barely begun (`update` gives it a couple of milliseconds after a
    /// reset, and an edit near the top rewinds it), with no earlier parse to adopt.
    fn wants_parallel(&self, len: usize, config: &ParallelConfig) -> bool {
        len >= config.min_bytes
            && self.parallel_tries < PARALLEL_TRIES
            && self.stale.is_empty()
            && self.cps.len() <= 2
            && self.cursor.is_some()
    }

    /// Takes a finished parse of the current text, parsed with the skip mask `skip`.
    fn install(&mut self, mut cps: Vec<Checkpoint>, skip: u64) {
        // The theme may have been probed meanwhile: drop what it leaves uncoloured, exactly
        // what parsing with the new mask would have left out.
        let extra = self.skip & !skip;
        if extra != 0 {
            for cp in &mut cps {
                cp.spans.retain(|span| extra & (1 << span.name) == 0);
            }
        }
        // Pieces were grown by pushing; give back the spare room, as the sequential parse does.
        for cp in &mut cps {
            cp.spans.shrink_to_fit();
        }
        self.cps = cps;
        self.stale.clear();
        self.stale_pos = 0;
        self.cursor = None;
        // Edits re-parse locally from here on, however few checkpoints the text has.
        self.parallel_tries = PARALLEL_TRIES;
    }

    pub fn finished(&self) -> bool {
        self.cursor.is_none()
    }

    /// Byte offset up to which the text has been parsed in order.
    fn frontier(&self) -> Option<usize> {
        self.cursor.as_ref().map(|cursor| cursor.byte)
    }

    /// Whether `range` lies beyond what has been parsed and no earlier parse can stand in.
    pub fn needs_provisional(&self, range: &Range<usize>) -> bool {
        match self.frontier() {
            Some(frontier) => range.end > frontier && self.stale_pos >= self.stale.len(),
            None => false,
        }
    }

    /// Records an edit made to the text: bytes `start..old_end` became `start..new_end`.
    pub fn edit(&mut self, start: usize, old_end: usize, new_end: usize) -> bool {
        let delta = new_end as isize - old_end as isize;
        if let Some(frontier) = self.frontier()
            && start >= frontier
        {
            // Past everything parsed so far: nothing parsed is affected, only the old colours
            // still waiting beyond the edit have to move. The parse will read the new text.
            let tail = self.stale.split_off(self.stale_pos);
            self.stale.clear();
            self.stale_pos = 0;
            for mut cp in tail {
                if cp.byte < old_end {
                    continue;
                }
                cp.byte = (cp.byte as isize + delta) as usize;
                self.stale.push(cp);
            }
            return false;
        }
        let mut all = std::mem::take(&mut self.cps);
        all.extend(self.stale.drain(self.stale_pos..));
        self.stale.clear();
        self.stale_pos = 0;
        // The interval that holds the edit is the last one starting at or before it.
        let at = all.partition_point(|cp| cp.byte <= start).saturating_sub(1);
        let tail = all.split_off(at + 1);
        for mut cp in tail {
            if cp.byte < old_end {
                continue; // inside the replaced text
            }
            cp.byte = (cp.byte as isize + delta) as usize;
            self.stale.push(cp);
        }
        let first = &mut all[at];
        first.spans.clear();
        first.complete = false;
        self.cursor = Some(Cursor {
            byte: first.byte,
            cp: at,
            lines: 0,
            state: first.state.0.clone(),
            scopes: first.state.1.clone(),
        });
        self.cps = all;
        true
    }

    /// Parses forward until `deadline` or the end of the text. True when nothing is left.
    pub fn step(&mut self, source: &dyn Source, deadline: Instant) -> bool {
        let Some(mut cur) = self.cursor.take() else {
            return true;
        };
        let mut parsed = 0u32;
        loop {
            let Some(chunk) = source.chunk(cur.byte) else {
                self.cps[cur.cp].complete = true;
                self.stale.clear();
                self.stale_pos = 0;
                return true;
            };
            for line in LinesWithEndings::from(&chunk) {
                while self.stale.get(self.stale_pos).is_some_and(|old| old.byte < cur.byte) {
                    self.stale_pos += 1;
                }
                if let Some(old) = self.stale.get(self.stale_pos)
                    && old.byte == cur.byte
                    && old.complete
                    && old.state.0 == cur.state
                    && old.state.1 == cur.scopes
                {
                    // Same state at the same place: the rest of the file is unchanged.
                    self.cps[cur.cp].complete = true;
                    self.cps.extend(self.stale.drain(self.stale_pos..));
                    self.stale.clear();
                    self.stale_pos = 0;
                    return true;
                }
                if cur.lines == INTERVAL_LINES {
                    self.cps[cur.cp].complete = true;
                    self.cps[cur.cp].spans.shrink_to_fit();
                    self.cps.push(Checkpoint {
                        byte: cur.byte,
                        state: (cur.state.clone(), cur.scopes.clone()),
                        spans: Vec::new(),
                        complete: false,
                    });
                    cur.cp += 1;
                    cur.lines = 0;
                }
                let base = cur.byte - self.cps[cur.cp].byte;
                parse_line(
                    &mut cur.state,
                    &mut cur.scopes,
                    line,
                    base,
                    &mut self.names,
                    self.skip,
                    &mut self.cps[cur.cp].spans,
                );
                cur.byte += line.len();
                cur.lines += 1;
                parsed += 1;
                if parsed.is_multiple_of(4) && Instant::now() >= deadline {
                    self.cursor = Some(cur);
                    return false;
                }
            }
        }
    }

    /// Colour spans for `range`, as absolute offsets, ordered and merged.
    pub fn collect(&self, range: &Range<usize>) -> Spans {
        let mut out = Spans::new();
        let frontier = self.frontier();
        collect_from(&self.cps, range, &mut out);
        if let Some(frontier) = frontier {
            // Old colours, shifted, for the part the new parse has not reached yet.
            let stale = &self.stale[self.stale_pos.min(self.stale.len())..];
            let skip = stale.partition_point(|cp| cp.byte < frontier);
            collect_from(&stale[skip..], range, &mut out);
        }
        out
    }
}

fn collect_from(cps: &[Checkpoint], range: &Range<usize>, out: &mut Spans) {
    let first = cps.partition_point(|cp| cp.byte <= range.start).saturating_sub(1);
    for cp in &cps[first..] {
        if cp.byte >= range.end {
            break;
        }
        for compact in &cp.spans {
            let (start, end) = (cp.byte + compact.start as usize, cp.byte + (compact.start + compact.len) as usize);
            let name = NAMES[compact.name as usize];
            if end <= range.start {
                continue;
            }
            if start >= range.end {
                break;
            }
            let span = start.max(range.start)..end.min(range.end);
            match out.last_mut() {
                Some((last, last_name)) if last.end == span.start && *last_name == name => {
                    last.end = span.end;
                }
                Some((last, _)) if last.end > span.start => {} // already covered
                _ => out.push((span, name)),
            }
        }
    }
}

fn parse_line(
    state: &mut ParseState,
    scopes: &mut ScopeStack,
    line: &str,
    base: usize,
    names: &mut HashMap<Scope, Option<u8>>,
    skip: u64,
    spans: &mut impl Sink,
) {
    if line.len() > MAX_PARSED_LINE_BYTES {
        return;
    }
    let mut push = |range: Range<usize>, scopes: &ScopeStack, spans: &mut dyn FnMut(Range<usize>, u8)| {
        if range.is_empty() {
            return;
        }
        // The innermost scope that names something decides, even if that name is then skipped.
        let name = scopes
            .scopes
            .iter()
            .rev()
            .find_map(|scope| *names.entry(*scope).or_insert_with(|| name_index(*scope)));
        if let Some(name) = name
            && skip & (1 << name) == 0
        {
            spans(range, name);
        }
    };
    let mut emit = |range: Range<usize>, name: u8| spans.push(range, name);
    // A line syntect cannot parse keeps the scopes it started with.
    if let Ok(operations) = state.parse_line(line, &SYNTAXES) {
        let mut cursor = 0;
        for (index, operation) in operations {
            push(base + cursor..base + index, scopes, &mut emit);
            let _ = scopes.apply(&operation);
            cursor = index;
        }
        push(base + cursor..base + line.len(), scopes, &mut emit);
    }
}

/// Parses `text` from a fresh state; offsets are shifted by `offset`.
fn parse_fresh(syntax: &'static SyntaxReference, text: &str, offset: usize, skip: u64) -> Spans {
    let mut state = ParseState::new(syntax);
    let mut scopes = ScopeStack::new();
    let mut names = HashMap::new();
    let mut spans = Spans::new();
    let mut at = 0;
    for line in LinesWithEndings::from(text) {
        parse_line(&mut state, &mut scopes, line, offset + at, &mut names, skip, &mut spans);
        at += line.len();
    }
    spans
}

/// The grammar for a language name or file extension (shared with the symbol finder).
pub fn syntax_for(language: &str) -> Option<&'static SyntaxReference> {
    find_syntax(language)
}

pub fn syntax_set() -> &'static SyntaxSet {
    &SYNTAXES
}

/// How a parallel first parse is spread out. Tests use small values.
#[derive(Clone, Copy)]
struct ParallelConfig {
    threads: usize,
    segments: usize,
    min_bytes: usize,
    snap_window: usize,
}

impl ParallelConfig {
    /// One thread fewer than the machine has (the UI keeps one), at least two.
    fn standard() -> Self {
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(1)).max(2);
        Self {
            threads,
            segments: threads * PARALLEL_SEGMENTS_PER_THREAD,
            // `NANOSUB_NO_PARALLEL=1` keeps the single-threaded first parse (for comparisons).
            min_bytes: if std::env::var_os("NANOSUB_NO_PARALLEL").is_some()
                || !PARALLEL_PARSE.load(std::sync::atomic::Ordering::Relaxed)
            {
                usize::MAX
            } else {
                PARALLEL_MIN_BYTES
            },
            snap_window: SNAP_WINDOW,
        }
    }
}

type State = (ParseState, ScopeStack);

/// Part of a segment, from its start or a checkpoint line to the next checkpoint line or the
/// segment's end.
struct Piece {
    byte: usize,
    state: State,
    spans: Vec<Compact>,
}

struct SegmentParse {
    /// The first starts at the segment's start, the others at the lines where the sequential
    /// parse puts a checkpoint (every `INTERVAL_LINES` lines from the top).
    pieces: Vec<Piece>,
    /// State after the last line parsed.
    end: State,
    /// Index into `against` where the parse found the same state and stopped.
    converged: Option<usize>,
    lines: usize,
}

#[derive(Debug, Default)]
struct ParallelStats {
    #[cfg_attr(not(test), allow(dead_code, reason = "reported by the tests"))]
    segments: usize,
    /// Segments whose guessed start state was wrong and had to be parsed again.
    fixups: usize,
    reparsed_lines: usize,
}

/// Parses the lines of `text[range]` from `state`; `first_line` is the number of the line at
/// `range.start`. When the state at the start of a piece equals that of the piece of
/// `against` at the same place, stops there: everything after is what `against` has.
fn parse_segment(
    text: &str,
    range: Range<usize>,
    first_line: usize,
    state: State,
    skip: u64,
    against: &[Piece],
    abort: &(dyn Fn() -> bool + Sync),
) -> Option<SegmentParse> {
    let (mut state, mut scopes) = state;
    let mut names = HashMap::new();
    let mut pieces = vec![Piece { byte: range.start, state: (state.clone(), scopes.clone()), spans: Vec::new() }];
    let mut byte = range.start;
    let mut old = 1; // the first piece of `against` starts from a state known to differ
    let mut count = 0;
    for line in LinesWithEndings::from(&text[range.clone()]) {
        if count > 0 && (first_line + count).is_multiple_of(INTERVAL_LINES) {
            while against.get(old).is_some_and(|piece| piece.byte < byte) {
                old += 1;
            }
            if let Some(piece) = against.get(old)
                && piece.byte == byte
                && piece.state.0 == state
                && piece.state.1 == scopes
            {
                return Some(SegmentParse { pieces, end: (state, scopes), converged: Some(old), lines: count });
            }
            let last = pieces.last_mut().expect("a piece");
            last.spans.shrink_to_fit();
            pieces.push(Piece { byte, state: (state.clone(), scopes.clone()), spans: Vec::new() });
        }
        if count % 1024 == 0 && abort() {
            return None;
        }
        let piece = pieces.last_mut().expect("a piece");
        parse_line(&mut state, &mut scopes, line, byte - piece.byte, &mut names, skip, &mut piece.spans);
        byte += line.len();
        count += 1;
    }
    Some(SegmentParse { pieces, end: (state, scopes), converged: None, lines: count })
}

/// Segment boundaries: line starts from 0 to `text.len()`, strictly increasing. Each one is
/// moved, if it can be within `snap_window`, to just after a line that is only `}`, where
/// C-like code is back at the top level and a guessed start state is most likely right.
fn segment_bounds(text: &str, segments: usize, snap_window: usize) -> Vec<usize> {
    let bytes = text.as_bytes();
    let line_end = |at: usize| {
        bytes[at..].iter().position(|&byte| byte == b'\n').map_or(bytes.len(), |offset| at + offset + 1)
    };
    let mut bounds = vec![0];
    for index in 1..segments {
        let last = *bounds.last().expect("a bound");
        let nominal = (text.len() / segments * index).max(last);
        if nominal >= bytes.len() {
            break;
        }
        let start = line_end(nominal);
        let mut cut = start;
        let mut at = start;
        while at < bytes.len() && at - start <= snap_window {
            let end = line_end(at);
            if matches!(&bytes[at..end], b"}\n" | b"}\r\n") {
                cut = end;
                break;
            }
            at = end;
        }
        if cut > last && cut < bytes.len() {
            bounds.push(cut);
        }
    }
    bounds.push(text.len());
    bounds
}

/// Byte ranges of the preprocessor conditional lines (`#if`, `#ifdef`, `#ifndef`, `#elif`,
/// `#else`, `#endif`) and the `\` lines continuing them.
fn conditional_lines(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut at = 0;
    let mut continued = false;
    for line in LinesWithEndings::from(text) {
        let conditional = line
            .trim_start()
            .strip_prefix('#')
            .map(str::trim_start)
            .is_some_and(|rest| ["if", "elif", "else", "endif"].iter().any(|word| rest.starts_with(word)));
        if continued || conditional {
            out.push(at..at + line.len());
            continued = line.trim_end_matches(['\n', '\r']).ends_with('\\');
        }
        at += line.len();
    }
    out
}

/// A guess at the state at `byte` (a line start): the state at the top level of a file, after
/// replaying the conditional lines above it so the grammar rebuilds its `#if` nesting.
fn guess_state(syntax: &'static SyntaxReference, text: &str, conditionals: &[Range<usize>], byte: usize) -> State {
    let mut state = ParseState::new(syntax);
    let mut scopes = ScopeStack::new();
    if byte == 0 {
        return (state, scopes);
    }
    // A fresh state still has to push the syntax's own scope on its first line.
    let mut names = HashMap::new();
    parse_line(&mut state, &mut scopes, "\n", 0, &mut names, u64::MAX, &mut Discard);
    for range in conditionals.iter().take_while(|range| range.start < byte) {
        parse_line(&mut state, &mut scopes, &text[range.clone()], 0, &mut names, u64::MAX, &mut Discard);
    }
    (state, scopes)
}

/// The whole first parse of `source`, cut into segments parsed at once on `config.threads`
/// threads, each from a guessed state. Then, in order, a segment whose guess differs from the
/// true state (where the one before ended) is parsed again from the true state until its
/// state is the same as the guessed parse's at a checkpoint line. The result is exactly what
/// `Model::step` produces from the top. `None` when `abort` said so.
fn parse_parallel(
    source: &dyn Source,
    syntax: &'static SyntaxReference,
    skip: u64,
    config: &ParallelConfig,
    abort: &(dyn Fn() -> bool + Sync),
) -> Option<(Vec<Checkpoint>, ParallelStats)> {
    let text = source.slice(0..source.len());
    let text = text.as_str();
    let bounds = segment_bounds(text, config.segments.max(1), config.snap_window);
    let count = bounds.len() - 1;
    let mut first_lines = Vec::with_capacity(count);
    let mut lines = 0;
    for pair in bounds.windows(2) {
        first_lines.push(lines);
        lines += text.as_bytes()[pair[0]..pair[1]].iter().filter(|&&byte| byte == b'\n').count();
    }
    let conditionals = conditional_lines(text);
    let next = AtomicUsize::new(0);
    let (bounds, first_lines, conditionals) = (&bounds, &first_lines, &conditionals);
    let parsed = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..config.threads.clamp(1, count))
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        if index >= count {
                            return Some(mine);
                        }
                        let start = guess_state(syntax, text, conditionals, bounds[index]);
                        let range = bounds[index]..bounds[index + 1];
                        mine.push((index, parse_segment(text, range, first_lines[index], start, skip, &[], abort)?));
                    }
                })
            })
            .collect();
        threads.into_iter().map(|thread| thread.join().ok().flatten()).collect::<Vec<_>>()
    });
    let mut guessed: Vec<Option<SegmentParse>> = (0..count).map(|_| None).collect();
    for (index, segment) in parsed.into_iter().flatten().flatten() {
        guessed[index] = Some(segment);
    }

    let mut stats = ParallelStats { segments: count, ..ParallelStats::default() };
    let mut cps: Vec<Checkpoint> = Vec::new();
    let mut truth: Option<State> = None; // where the previous segment really ended
    for (index, guess) in guessed.into_iter().enumerate() {
        let mut guess = guess?;
        let (pieces, end) = match truth.take() {
            Some(truth) if truth != guess.pieces[0].state => {
                stats.fixups += 1;
                let range = bounds[index]..bounds[index + 1];
                let redo = parse_segment(text, range, first_lines[index], truth, skip, &guess.pieces, abort)?;
                stats.reparsed_lines += redo.lines;
                let mut pieces = redo.pieces;
                match redo.converged {
                    Some(at) => {
                        pieces.extend(guess.pieces.drain(at..));
                        (pieces, guess.end)
                    }
                    None => (pieces, redo.end),
                }
            }
            _ => (guess.pieces, guess.end),
        };
        truth = Some(end);
        for (position, piece) in pieces.into_iter().enumerate() {
            if position == 0 && !first_lines[index].is_multiple_of(INTERVAL_LINES) {
                // The rest of the interval the previous segment opened.
                let last = cps.last_mut().expect("the first segment starts at line 0");
                let base = piece.byte - last.byte;
                for span in piece.spans {
                    let start = base + span.start as usize;
                    Sink::push(&mut last.spans, start..start + span.len as usize, span.name);
                }
            } else {
                cps.push(Checkpoint { byte: piece.byte, state: piece.state, spans: piece.spans, complete: true });
            }
        }
    }
    Some((cps, stats))
}

/// Colour spans for a window of text parsed from a fresh state, for the large-file viewer,
/// which never has the text above the window. None when the language has no grammar.
pub fn window_spans(language: &str, text: &str) -> Option<Vec<(Range<usize>, &'static str)>> {
    Some(parse_fresh(find_syntax(language)?, text, 0, 0))
}

fn find_syntax(language: &str) -> Option<&'static SyntaxReference> {
    SYNTAXES
        .find_syntax_by_token(language)
        .filter(|syntax| syntax.name != "Plain Text")
}

/// Gap-free style runs covering `range`, from ordered non-overlapping spans.
fn resolve_styles(
    spans: &[(Range<usize>, &'static str)],
    range: &Range<usize>,
    resolver: &dyn HighlightStyleResolver,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let first = spans.partition_point(|(span, _)| span.end <= range.start);
    let mut runs = Vec::new();
    let mut cursor = range.start;
    for (span, name) in &spans[first..] {
        if span.start >= range.end {
            break;
        }
        let start = span.start.max(range.start);
        let end = span.end.min(range.end);
        if start >= end || end <= cursor {
            continue;
        }
        if cursor < start {
            runs.push((cursor..start, HighlightStyle::default()));
        }
        runs.push((start..end, resolver.style(name).unwrap_or_default()));
        cursor = end;
    }
    if cursor < range.end {
        runs.push((cursor..range.end, HighlightStyle::default()));
    }
    runs
}

struct Shared {
    model: Model,
    text: Rope,
    /// Bumped whenever `text` changes, so a parse of a snapshot knows whether it still applies.
    version: u64,
    /// How many times a parallel parse has waited for the theme lookup.
    theme_waits: u32,
}

/// A parallel first parse running on a snapshot of the text, without the lock.
struct ParallelJob {
    text: Rope,
    version: u64,
    syntax: &'static SyntaxReference,
    skip: u64,
}

impl Shared {
    /// Takes the editor's new text; `edit` is `(start, old_end, new_end)`, or `None` when the
    /// whole text was replaced. True when parsing is left to do.
    fn apply(&mut self, edit: Option<(usize, usize, usize)>, text: &Rope) -> bool {
        self.text = text.clone();
        self.version += 1;
        let Shared { model, text, .. } = self;
        let rewound = match edit {
            Some((start, old_end, new_end)) => model.edit(start, old_end, new_end),
            None => {
                model.reset();
                true
            }
        };
        if rewound {
            // Enough to have the edited lines coloured before they are painted.
            model.step(&*text, Instant::now() + Duration::from_millis(2));
        }
        !model.finished()
    }

    /// Whether a parallel job should wait a moment for the theme lookup that decides which
    /// names are stored (the first paint does it). Starting earlier would store every name,
    /// then throw half away, and the allocator keeps those freed pages (about 50 MB for a
    /// 10 MB file). Gives up after about a second, for an editor that is never painted.
    fn awaiting_theme(&mut self, config: &ParallelConfig) -> bool {
        let skipping = SKIP_UNSTYLED_NAMES.load(std::sync::atomic::Ordering::Relaxed);
        if !skipping || self.model.skip_probed || self.theme_waits >= THEME_WAITS {
            return false;
        }
        if !self.model.wants_parallel(self.text.len(), config) {
            return false;
        }
        self.theme_waits += 1;
        true
    }

    /// A snapshot to parse in parallel, when that is worth it now.
    fn parallel_job(&mut self, config: &ParallelConfig) -> Option<ParallelJob> {
        if !self.model.wants_parallel(self.text.len(), config) {
            return None;
        }
        self.model.parallel_tries += 1;
        Some(ParallelJob {
            text: self.text.clone(),
            version: self.version,
            syntax: self.model.syntax,
            skip: self.model.skip,
        })
    }

    /// Installs the job's result if the text is still the one it parsed.
    fn finish_parallel(&mut self, job: &ParallelJob, cps: Vec<Checkpoint>) -> bool {
        if self.version != job.version {
            return false;
        }
        self.model.install(cps, job.skip);
        true
    }
}

/// Runs a job; gives up early when the text changes or the highlighter is dropped.
fn run_parallel(
    job: &ParallelJob,
    shared: &std::sync::Weak<Mutex<Shared>>,
    config: &ParallelConfig,
) -> Option<(Vec<Checkpoint>, ParallelStats)> {
    let abort = || match shared.upgrade() {
        None => true,
        // Never waits: a busy lock just means "not now".
        Some(shared) => shared.try_lock().is_ok_and(|shared| shared.version != job.version),
    };
    parse_parallel(&job.text, job.syntax, job.skip, config, &abort)
}

struct Provisional {
    window: Range<usize>,
    spans: Spans,
}

struct IncrementalHighlighter {
    language: SharedString,
    syntax: &'static SyntaxReference,
    shared: Arc<Mutex<Shared>>,
    /// The thread that parses ahead of the view; parked while there is nothing to parse.
    worker: Option<Thread>,
    provisional: RefCell<Option<Provisional>>,
    /// A task is repainting the editor while the worker makes progress.
    repainting: Rc<Cell<bool>>,
    repaint_task: Option<Task<()>>,
    folds: Rc<RefCell<Vec<FoldRange>>>,
    fold_task: Option<Task<()>>,
}

pub fn factory() -> InputHighlighterFactory {
    Rc::new(|language| {
        find_syntax(language).map(|syntax| {
            Box::new(IncrementalHighlighter {
                language: language.to_owned().into(),
                syntax,
                shared: Arc::new(Mutex::new(Shared {
                    theme_waits: 0,
                    model: Model::new(syntax),
                    text: Rope::new(),
                    version: 0,
                })),
                worker: None,
                provisional: RefCell::new(None),
                repainting: Rc::new(Cell::new(false)),
                repaint_task: None,
                folds: Rc::default(),
                fold_task: None,
            }) as Box<dyn InputHighlighter>
        })
    })
}

/// Parses ahead of the view on its own thread, a slice at a time, leaving the lock free
/// between slices so painting and typing never wait long. Ends when the highlighter is gone.
///
/// The first parse of a large text runs on several threads instead, on a snapshot and without
/// the lock (the view colours on the spot meanwhile); it is installed only if the text did not
/// change, else tried again on the new text, and after `PARALLEL_TRIES` the slices take over.
fn spawn_worker(shared: &Arc<Mutex<Shared>>, config: ParallelConfig) -> Thread {
    let weak = Arc::downgrade(shared);
    std::thread::Builder::new()
        .name("nanosub-highlight".into())
        .spawn(move || {
            loop {
                let Some(shared) = weak.upgrade() else {
                    return;
                };
                let (job, waiting) = match shared.lock() {
                    Ok(mut guard) => {
                        if guard.awaiting_theme(&config) {
                            (None, true)
                        } else {
                            (guard.parallel_job(&config), false)
                        }
                    }
                    Err(_) => return,
                };
                if waiting {
                    drop(shared);
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
                if let Some(job) = job {
                    drop(shared); // closing the file must not wait for the parse
                    let result = run_parallel(&job, &weak, &config);
                    if let (Some((cps, _)), Some(shared)) = (result, weak.upgrade())
                        && let Ok(mut guard) = shared.lock()
                    {
                        guard.finish_parallel(&job, cps);
                    }
                    continue;
                }
                let done = {
                    let Ok(mut guard) = shared.lock() else {
                        return;
                    };
                    let Shared { model, text, .. } = &mut *guard;
                    model.step(&*text, Instant::now() + Duration::from_millis(1))
                };
                drop(shared);
                if done {
                    std::thread::park_timeout(Duration::from_millis(500));
                } else {
                    std::thread::sleep(Duration::from_micros(200));
                }
            }
        })
        .expect("spawn the highlight thread")
        .thread()
        .clone()
}

impl IncrementalHighlighter {
    /// Parses a window around `range` from a fresh state, for a place the main parse has not
    /// reached yet. Cached until the text changes or the view leaves the window.
    fn provisional_spans(&self, shared: &Shared, range: &Range<usize>) -> Spans {
        let mut cache = self.provisional.borrow_mut();
        if let Some(cached) = cache.as_ref()
            && cached.window.start <= range.start
            && range.end <= cached.window.end
        {
            let mut out = Spans::new();
            collect_spans(&cached.spans, range, &mut out);
            return out;
        }
        let len = shared.text.len();
        let want = range.start.saturating_sub(PROVISIONAL_CONTEXT)..(range.end + PROVISIONAL_CONTEXT).min(len);
        let text = Source::slice(&shared.text, want.start..want.end);
        // Start at a line start and end after a newline.
        let skip = if want.start == 0 { 0 } else { text.find('\n').map_or(text.len(), |at| at + 1) };
        let end = if want.end == len { text.len() } else { text.rfind('\n').map_or(skip, |at| at + 1) };
        let window = want.start + skip..want.start + end.max(skip);
        let spans = parse_fresh(self.syntax, &text[skip..end.max(skip)], window.start, shared.model.skip);
        let mut out = Spans::new();
        collect_spans(&spans, range, &mut out);
        *cache = Some(Provisional { window, spans });
        out
    }
}

/// After an edit, moves the on-the-spot colours that follow it and drops the ones it touched,
/// so typing does not trigger another parse of the window.
fn shift_provisional(cache: &mut Option<Provisional>, start: usize, old_end: usize, new_end: usize) {
    let Some(cached) = cache.as_mut() else {
        return;
    };
    let delta = new_end as isize - old_end as isize;
    let moved = |value: usize| (value as isize + delta).max(0) as usize;
    cached.spans.retain_mut(|(range, _)| {
        if range.end <= start {
            true
        } else if range.start >= old_end {
            *range = moved(range.start)..moved(range.end);
            true
        } else {
            false
        }
    });
    if old_end <= cached.window.start {
        cached.window = moved(cached.window.start)..moved(cached.window.end);
    } else if start < cached.window.end {
        cached.window.end = moved(cached.window.end).max(cached.window.start);
    }
}

fn collect_spans(spans: &Spans, range: &Range<usize>, out: &mut Spans) {
    let first = spans.partition_point(|(span, _)| span.end <= range.start);
    for (span, name) in &spans[first..] {
        if span.start >= range.end {
            break;
        }
        out.push((span.start.max(range.start)..span.end.min(range.end), name));
    }
}

impl InputHighlighter for IncrementalHighlighter {
    fn language(&self) -> SharedString {
        self.language.clone()
    }

    fn update(
        &mut self,
        edit: Option<InputEdit>,
        text: &Rope,
        folding: bool,
        window: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        let unfinished = self
            .shared
            .lock()
            .expect("highlight state")
            .apply(edit.as_ref().map(|edit| (edit.start_byte, edit.old_end_byte, edit.new_end_byte)), text);
        match edit {
            Some(edit) => shift_provisional(
                &mut self.provisional.borrow_mut(),
                edit.start_byte,
                edit.old_end_byte,
                edit.new_end_byte,
            ),
            None => *self.provisional.borrow_mut() = None,
        }

        if unfinished {
            match &self.worker {
                Some(worker) => worker.unpark(),
                None => self.worker = Some(spawn_worker(&self.shared, ParallelConfig::standard())),
            }
            if !self.repainting.get() {
                self.repainting.set(true);
                let shared = self.shared.clone();
                let repainting = self.repainting.clone();
                self.repaint_task = Some(cx.spawn_in(window, async move |entity, cx| {
                    loop {
                        cx.background_executor().timer(Duration::from_millis(150)).await;
                        let done = shared.lock().map_or(true, |shared| shared.model.finished());
                        let _ = entity.update(cx, |_, cx| cx.notify());
                        if done {
                            break;
                        }
                    }
                    repainting.set(false);
                }));
            }
        }

        if folding {
            let rope = text.clone();
            let folds = self.folds.clone();
            self.fold_task = Some(cx.spawn_in(window, async move |entity, cx| {
                cx.background_executor().timer(FOLD_DEBOUNCE).await;
                let folded = cx
                    .background_executor()
                    .spawn(async move { brace_fold_ranges(&rope.to_string()) })
                    .await;
                *folds.borrow_mut() = folded.clone();
                let _ = entity.update(cx, |state, cx| {
                    state.apply_highlighter_fold_candidates(folded, cx);
                });
            }));
        }
    }

    fn styles(
        &self,
        range: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let mut shared = self.shared.lock().expect("highlight state");
        if !shared.model.skip_probed {
            // Names the theme draws in the default style never need a stored span. Skipped
            // when the theme answers for none of them (it may not be loaded yet).
            let default = HighlightStyle::default();
            let mask = NAMES
                .iter()
                .enumerate()
                .filter(|(_, name)| resolver.style(name).is_none_or(|style| style == default))
                .fold(0u64, |mask, (index, _)| mask | 1 << index);
            let allowed = SKIP_UNSTYLED_NAMES.load(std::sync::atomic::Ordering::Relaxed);
            if allowed && mask.count_ones() < NAMES.len() as u32 {
                shared.model.skip = mask;
                shared.model.skip_probed = true;
            }
        }
        let frontier = shared.model.frontier().unwrap_or(usize::MAX);
        let mut spans = Spans::new();
        if range.start < frontier {
            spans = shared.model.collect(&(range.start..range.end.min(frontier)));
        }
        if shared.model.needs_provisional(range) {
            // Past what has been parsed: a bounded window from a fresh state. The range can be
            // the whole document, so never parse more than `PROVISIONAL_MAX_BYTES` of it.
            let from = range.start.max(frontier);
            let to = range.end.min(from + PROVISIONAL_MAX_BYTES);
            if from < to {
                spans.extend(self.provisional_spans(&shared, &(from..to)));
            }
        }
        resolve_styles(&spans, range, resolver)
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        self.folds.borrow().clone()
    }
}

/// The highlight name the theme defines for a TextMate scope, or `None` to let an enclosing
/// scope decide. (From gpui-component's syntect backend.)
fn semantic_name(scope: Scope) -> Option<&'static str> {
    let scope = scope.build_string();
    let is = |prefix: &str| {
        scope == prefix
            || scope
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('.'))
    };

    let name = if is("punctuation.definition.string")
        || is("punctuation.definition.comment")
        || is("invalid")
        || is("meta")
        || is("source")
        || is("text")
    {
        return None;
    } else if is("comment.block.documentation") || is("comment.line.documentation") {
        "comment.doc"
    } else if is("comment") {
        "comment"
    } else if is("constant.character.escape") {
        "string.escape"
    } else if is("string.regexp") {
        "string.regex"
    } else if is("string") {
        "string"
    } else if is("constant.numeric") {
        "number"
    } else if is("constant.language.boolean") {
        "boolean"
    } else if is("constant") || is("support.constant") || is("entity.name.constant") {
        "constant"
    } else if is("keyword.operator") {
        "operator"
    } else if is("keyword.control.import") || is("meta.preprocessor") {
        "preproc"
    } else if is("keyword") || is("storage.modifier") {
        "keyword"
    } else if is("storage.type") {
        if [
            "class", "enum", "function", "impl", "interface", "module", "namespace", "struct",
            "trait", "type", "let", "var", "const",
        ]
        .iter()
        .any(|word| scope.contains(word))
        {
            "keyword"
        } else {
            "type"
        }
    } else if is("entity.name.function")
        || is("support.function")
        || is("variable.function")
        || is("meta.function-call")
    {
        "function"
    } else if is("entity.name.type")
        || is("entity.name.class")
        || is("entity.name.struct")
        || is("entity.name.enum")
        || is("entity.name.trait")
        || is("entity.name.interface")
        || is("entity.other.inherited-class")
        || is("support.type")
        || is("support.class")
    {
        "type"
    } else if is("entity.name.tag") {
        "tag"
    } else if is("entity.other.attribute-name") {
        "attribute"
    } else if is("entity.name.label") {
        "label"
    } else if is("entity.name.section") || is("markup.heading") {
        "title"
    } else if is("variable.language") {
        "variable.special"
    } else if is("variable.other.member")
        || is("variable.other.property")
        || is("support.variable.property")
        || is("meta.mapping.key")
    {
        "property"
    } else if is("variable") {
        "variable"
    } else if is("markup.bold") {
        "emphasis.strong"
    } else if is("markup.italic") {
        "emphasis"
    } else if is("markup.underline.link") {
        "link_uri"
    } else if is("markup.raw") {
        "text.literal"
    } else if is("markup.list") {
        "punctuation.list_marker"
    } else if is("punctuation.section") || is("punctuation.definition.block") {
        "punctuation.bracket"
    } else if is("punctuation.separator") || is("punctuation.terminator") {
        "punctuation.delimiter"
    } else if is("punctuation") {
        "punctuation"
    } else {
        return None;
    };
    Some(name)
}

/// Fold candidates from matching braces outside strings and line comments. (From
/// gpui-component's syntect backend.)
fn brace_fold_ranges(text: &str) -> Vec<FoldRange> {
    let mut starts = Vec::new();
    let mut ranges = Vec::new();
    for (line_number, line) in text.lines().enumerate() {
        let mut chars = line.chars().peekable();
        let mut quote = None;
        let mut escaped = false;
        while let Some(character) = chars.next() {
            match quote {
                Some(open) => {
                    if escaped {
                        escaped = false;
                    } else if character == '\\' {
                        escaped = true;
                    } else if character == open {
                        quote = None;
                    }
                }
                None => match character {
                    '/' if chars.peek() == Some(&'/') => break,
                    '#' => break,
                    '"' | '\'' | '`' => quote = Some(character),
                    '{' => starts.push(line_number),
                    '}' => {
                        if let Some(start) = starts.pop()
                            && line_number.saturating_sub(start) >= 2
                        {
                            ranges.push(FoldRange::new(start, line_number));
                        }
                    }
                    _ => {}
                },
            }
        }
    }
    ranges.sort_by_key(|range| range.start_line);
    ranges.dedup_by_key(|range| range.start_line);
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "/* header\n   comment */\n#include <stdio.h>\n#define MAX 10\n\nstatic int add(int a, int b) {\n  /* inner\n     block */\n  char *s = \"text // not a comment\";\n  return a + b; // trailing\n}\n\nint main(void) {\n  int x = add(1, 2);\n  printf(\"%d\\n\", x);\n  return 0;\n}\n";

    fn syntax() -> &'static SyntaxReference {
        find_syntax("c").expect("C syntax")
    }

    /// Straightforward whole-text parse, independent of the checkpoint machinery.
    fn full(text: &str) -> Spans {
        normalise(parse_fresh(syntax(), text, 0, 0))
    }

    fn normalise(spans: Spans) -> Spans {
        let mut out: Spans = Vec::new();
        for (range, name) in spans {
            match out.last_mut() {
                Some((last, last_name)) if last.end == range.start && *last_name == name => last.end = range.end,
                _ => out.push((range, name)),
            }
        }
        out
    }

    fn finish(model: &mut Model, text: &String) {
        while !model.step(text, Instant::now() + Duration::from_secs(60)) {}
    }

    fn model_spans(model: &Model, text: &String) -> Spans {
        normalise(model.collect(&(0..text.len())))
    }

    #[core::prelude::v1::test]
    fn every_name_the_parser_can_produce_is_in_the_table() {
        let samples = [
            ("c", SAMPLE),
            ("rs", "use std::io;\n/// doc\nfn main() -> Result<(), String> {\n    let x: Vec<u8> = vec![1, 2];\n    println!(\"{x:?}\\n\"); 'a: loop { break 'a; }\n    Ok(())\n}\n#[derive(Debug)] struct S { a: i32 }\n"),
            ("py", "import os\n@decorator\nclass A(B):\n    def f(self, x: int = 3) -> None:\n        '''doc'''\n        return lambda y: y + 1 if x else None\n"),
            ("md", "# T\n\n*a* **b** `c` [d](http://e) \n\n- x\n\n```c\nint x;\n```\n"),
            ("json", "{\"a\": [1, 2.5e3, true, null], \"b\": \"s\\n\"}\n"),
            ("html", "<!DOCTYPE html><div class=\"a\" id=x>text &amp; <b>more</b></div><script>var a = 1;</script>\n"),
            ("sh", "#!/bin/sh\nfor i in 1 2; do echo \"$i\" | grep -q x && exit 1; done\n"),
            ("yml", "a: 1\nb:\n  - c\n  - {d: e}\n"),
            ("toml", "[a]\nb = 1\nc = \"d\"\n"),
            ("js", "const f = (a, b) => { return `x${a}` + /re/g.test(b); };\nclass A extends B {}\n"),
        ];
        let mut seen = std::collections::HashSet::new();
        for (language, text) in samples {
            let syntax = find_syntax(language).unwrap_or_else(|| panic!("no syntax for {language}"));
            let mut state = ParseState::new(syntax);
            let mut scopes = ScopeStack::new();
            for line in LinesWithEndings::from(text) {
                for (_, operation) in state.parse_line(line, &SYNTAXES).unwrap() {
                    let _ = scopes.apply(&operation);
                    for scope in &scopes.scopes {
                        if let Some(name) = semantic_name(*scope) {
                            assert!(NAMES.contains(&name), "{name} (from {}) is not in NAMES", scope.build_string());
                            seen.insert(name);
                        }
                    }
                }
            }
        }
        assert!(seen.len() > 12, "only {} names were exercised: {seen:?}", seen.len());
        assert!(NAMES.len() <= 64);
    }

    #[core::prelude::v1::test]
    fn skipped_names_are_exactly_the_names_left_out() {
        let text = SAMPLE.repeat(30);
        let skipped = ["punctuation", "punctuation.delimiter", "punctuation.bracket", "operator"];
        let mask = NAMES
            .iter()
            .enumerate()
            .filter(|(_, name)| skipped.contains(name))
            .fold(0u64, |mask, (index, _)| mask | 1 << index);
        let mut model = Model::new(syntax());
        model.skip = mask;
        finish(&mut model, &text);
        let got = model_spans(&model, &text);
        assert!(got.iter().all(|(_, name)| !skipped.contains(name)));
        assert_eq!(got, normalise(parse_fresh(syntax(), &text, 0, mask)));
        // And it is a strict subset of the unfiltered result: skipping removes spans, it never moves them.
        let everything = full(&text);
        assert!(got.len() < everything.len());
        for span in &got {
            assert!(everything.contains(span), "{span:?} is not in the unfiltered result");
        }
    }

    #[core::prelude::v1::test]
    fn a_span_takes_twelve_bytes() {
        assert_eq!(std::mem::size_of::<Compact>(), 12);
    }

    #[core::prelude::v1::test]
    fn the_model_can_move_to_another_thread() {
        fn is_send<T: Send>() {}
        is_send::<Model>();
        is_send::<Rope>();
    }

    #[core::prelude::v1::test]
    fn first_parse_matches_a_full_parse() {
        let text = SAMPLE.repeat(60); // several checkpoint intervals
        let mut model = Model::new(syntax());
        finish(&mut model, &text);
        assert!(model.cps.len() > 3);
        assert_eq!(model_spans(&model, &text), full(&text));
    }

    #[core::prelude::v1::test]
    fn edits_give_the_same_result_as_parsing_everything_again() {
        let mut text = SAMPLE.repeat(40);
        let mut model = Model::new(syntax());
        finish(&mut model, &text);
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |bound: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % bound as u64) as usize
        };
        let inserts = ["/*", "*/", "\n", "\"", "x", "{", "}", "//", "#if 0\n", "'"];
        for round in 0..120 {
            let mut start = next(text.len());
            while !text.is_char_boundary(start) {
                start += 1;
            }
            let mut end = start;
            if next(3) == 0 {
                end = (start + 1 + next(30)).min(text.len());
                while !text.is_char_boundary(end) {
                    end += 1;
                }
            }
            let insert = if next(4) == 0 { "" } else { inserts[next(inserts.len())] };
            text.replace_range(start..end, insert);
            model.edit(start, end, start + insert.len());
            // Sometimes look in between, as the editor does while a parse is still running.
            if next(2) == 0 {
                model.step(&text, Instant::now() + Duration::from_micros(200));
                let _ = model.collect(&(0..text.len()));
            }
            finish(&mut model, &text);
            assert_eq!(
                model_spans(&model, &text),
                full(&text),
                "round {round}: replaced {start}..{end} with {insert:?}"
            );
        }
    }

    #[core::prelude::v1::test]
    fn edits_while_the_first_parse_is_still_running_give_the_same_result() {
        let mut text = SAMPLE.repeat(40);
        let mut model = Model::new(syntax());
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move |bound: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % bound as u64) as usize
        };
        let inserts = ["/*", "*/", "\n", "\"", "x", "{", "}", "//", "'"];
        for round in 0..200 {
            // Parse a little, so edits land both before and after the frontier.
            model.step(&text, Instant::now() + Duration::from_micros(150 + next(400) as u64));
            let mut start = next(text.len());
            while !text.is_char_boundary(start) {
                start += 1;
            }
            let mut end = start;
            if next(3) == 0 {
                end = (start + 1 + next(40)).min(text.len());
                while !text.is_char_boundary(end) {
                    end += 1;
                }
            }
            let insert = if next(4) == 0 { "" } else { inserts[next(inserts.len())] };
            text.replace_range(start..end, insert);
            model.edit(start, end, start + insert.len());
            let _ = model.collect(&(0..text.len()));
            if round % 25 == 24 {
                finish(&mut model, &text);
                assert_eq!(model_spans(&model, &text), full(&text), "after round {round}");
            }
        }
        finish(&mut model, &text);
        assert_eq!(model_spans(&model, &text), full(&text));
    }

    #[core::prelude::v1::test]
    fn a_far_edit_does_not_reparse_the_whole_file() {
        let mut text = SAMPLE.repeat(400); // about 6,000 lines, 24 intervals
        let mut model = Model::new(syntax());
        finish(&mut model, &text);
        // Typing a letter in an identifier near the top changes nothing after its interval.
        let at = text.find("add").unwrap();
        text.insert(at, 'z');
        model.edit(at, at, at + 1);
        // How far the parse runs before it converges with an old checkpoint.
        let mut reached = at;
        loop {
            if let Some(cursor) = model.cursor.as_ref() {
                reached = cursor.byte;
            }
            if model.step(&text, Instant::now()) {
                break;
            }
        }
        assert_eq!(model_spans(&model, &text), full(&text));
        let reparsed = reached - at;
        assert!(
            reparsed < 40_000,
            "re-parsed {reparsed} bytes of a {} byte file after one letter near the top",
            text.len()
        );
    }

    #[core::prelude::v1::test]
    fn a_block_comment_opened_near_the_top_recolours_what_follows() {
        let mut text = SAMPLE.repeat(30);
        let mut model = Model::new(syntax());
        finish(&mut model, &text);
        text.insert_str(0, "/* never closed here ");
        model.edit(0, 0, 21);
        finish(&mut model, &text);
        assert_eq!(model_spans(&model, &text), full(&text));
        // The comment ends at the first "*/" in SAMPLE, so later code is coloured again.
        text.replace_range(0..21, "");
        model.edit(0, 21, 0);
        finish(&mut model, &text);
        assert_eq!(model_spans(&model, &text), full(&text));
    }

    #[core::prelude::v1::test]
    fn very_long_lines_are_skipped_not_parsed() {
        let text = format!("int a;\n{}\nint b;\n", "x".repeat(MAX_PARSED_LINE_BYTES + 1));
        let mut model = Model::new(syntax());
        finish(&mut model, &text);
        let spans = model_spans(&model, &text);
        let long_start = "int a;\n".len();
        assert!(spans.iter().all(|(range, _)| range.end <= long_start || range.start > long_start + MAX_PARSED_LINE_BYTES));
        assert_eq!(spans, full(&text));
    }

    fn config(segments: usize, snap_window: usize) -> ParallelConfig {
        ParallelConfig { threads: 4, segments, min_bytes: 0, snap_window }
    }

    fn parallel(text: &String, config: &ParallelConfig) -> (Vec<Checkpoint>, ParallelStats) {
        parse_parallel(text, syntax(), 0, config, &|| false).expect("not aborted")
    }

    fn sequential(text: &String) -> Model {
        let mut model = Model::new(syntax());
        finish(&mut model, text);
        model
    }

    /// Checkpoint for checkpoint the same as `want`, with every state also checked against a
    /// plain line-by-line parse.
    fn assert_same_checkpoints(got: &[Checkpoint], want: &[Checkpoint], text: &str) {
        assert_eq!(got.len(), want.len(), "number of checkpoints");
        for (index, (got, want)) in got.iter().zip(want).enumerate() {
            assert_eq!(got.byte, want.byte, "checkpoint {index}: byte");
            assert!(got.state == want.state, "checkpoint {index}: state at {}", got.byte);
            assert_eq!(got.spans, want.spans, "checkpoint {index}: spans");
            assert!(got.complete && want.complete, "checkpoint {index}: complete");
        }
        let mut state = ParseState::new(syntax());
        let mut scopes = ScopeStack::new();
        let mut names = HashMap::new();
        let mut at = 0;
        let mut next = got.iter().peekable();
        for line in LinesWithEndings::from(text) {
            if let Some(cp) = next.next_if(|cp| cp.byte == at) {
                assert!(cp.state.0 == state && cp.state.1 == scopes, "state at {at}");
            }
            parse_line(&mut state, &mut scopes, line, 0, &mut names, 0, &mut Discard);
            at += line.len();
        }
        assert!(next.peek().is_none_or(|cp| cp.byte == 0), "a checkpoint is not at a line start");
    }

    fn installed(text: &String, config: &ParallelConfig) -> (Model, ParallelStats) {
        let (cps, stats) = parallel(text, config);
        let mut model = Model::new(syntax());
        model.install(cps, 0);
        (model, stats)
    }

    /// Checks a parallel first parse against the sequential one and a full parse.
    fn check_parallel(text: &String, config: &ParallelConfig) -> ParallelStats {
        let (model, stats) = installed(text, config);
        assert!(model.finished());
        assert_same_checkpoints(&model.cps, &sequential(text).cps, text);
        assert_eq!(model_spans(&model, text), full(text));
        stats
    }

    /// C with include guards, nested `#if`/`#elif`/`#else`/`#endif` (some indented, some
    /// continued with `\`), block comments and continued strings, all over the text.
    fn nested_text(blocks: usize) -> String {
        let mut text = String::from("#ifndef GUARD_H\n#define GUARD_H\n#if defined(A) \\\n    && defined(B)\n");
        for index in 0..blocks {
            text.push_str(SAMPLE);
            text.push_str(&format!(
                "#ifdef FEATURE_{index}\nstatic int a{index} = 1;\n#elif LEVEL > {index}\n# if INNER\nint b{index};\n#  else\nint c{index};\n# endif\n#else\n/* a comment\n   over lines */\nint d{index};\n#endif\nconst char *s{index} = \"abc \\\n   def\";\n"
            ));
        }
        text.push_str("#endif\n#endif\n");
        text
    }

    #[core::prelude::v1::test]
    fn a_parallel_first_parse_is_the_sequential_one() {
        let text = nested_text(120); // about 4,000 lines
        for segments in [1, 2, 7, 16] {
            let stats = check_parallel(&text, &config(segments, 4096));
            assert!(stats.segments >= segments.min(2), "{stats:?}");
            // Snapped to the top level and with the conditionals replayed, every guess is right.
            assert_eq!(stats.fixups, 0, "{segments} segments: {stats:?}");
        }
        // Without snapping, segments start inside functions and comments: guesses are wrong and
        // the fix-up runs, but the result is the same.
        let stats = check_parallel(&text, &config(16, 0));
        assert!(stats.fixups > 0, "{stats:?}");
        // So it is with the C sample alone, in more segments than threads.
        check_parallel(&SAMPLE.repeat(300), &config(13, 0));
    }

    #[core::prelude::v1::test]
    fn a_wrong_guess_is_parsed_again_until_it_agrees() {
        // Every line `}` is inside a comment, so each boundary snaps into one and
        // the guessed state is wrong; the states agree again once the comment is closed.
        let mut text = String::new();
        for index in 0..1200 {
            text.push_str(&format!("/* comment {index}\n}}\nint not_code_{index};\n*/\nint code_{index} = {index};\n"));
        }
        let lines = text.lines().count();
        let stats = check_parallel(&text, &config(8, 4096));
        assert!(stats.fixups >= 6, "{stats:?}");
        assert!(stats.reparsed_lines < lines / 2, "the fix-ups did not stop early: {stats:?}");
        // Every boundary inside a string continued with `\`.
        let text = "const char *s = \"abc \\\n   def\";\n".repeat(1000);
        let bounds = segment_bounds(&text, 8, 0);
        assert_eq!(bounds.len(), 9);
        assert!(bounds[1..8].iter().all(|&at| text[at..].starts_with("   def")), "{bounds:?}");
        let stats = check_parallel(&text, &config(8, 0));
        assert!(stats.fixups > 0, "{stats:?}");
        // A comment that never ends: no guess is ever right, every segment is parsed again.
        let text = format!("/* never closed\n{}", "int x = 1;\n}\n".repeat(2000));
        let stats = check_parallel(&text, &config(8, 4096));
        assert_eq!(stats.fixups, stats.segments - 1, "{stats:?}");
    }

    #[core::prelude::v1::test]
    fn a_parallel_parse_handles_the_edges() {
        for text in ["", "int x;", "int x;\n", "}\n", "\n\n\n"] {
            check_parallel(&text.to_owned(), &config(4, 4096));
        }
        check_parallel(&"int x = 1;\n}\nint y".repeat(500), &config(9, 64));
        // A boundary exactly on a checkpoint line: 511 lines of 8 bytes cut in two at line 256.
        let text = "int ab;\n".repeat(511);
        assert_eq!(segment_bounds(&text, 2, 0), vec![0, 256 * 8, text.len()]);
        check_parallel(&text, &config(2, 0));
        // More segments than lines.
        check_parallel(&SAMPLE.to_owned(), &config(64, 0));
        // Long lines are skipped in both.
        let text = format!("int a;\n{}\nint b;\n", "x".repeat(MAX_PARSED_LINE_BYTES + 1)).repeat(4);
        check_parallel(&text, &config(5, 0));
    }

    #[core::prelude::v1::test]
    fn a_parallel_parse_with_skipped_names_is_the_sequential_one() {
        let text = nested_text(40);
        let mask = NAMES
            .iter()
            .enumerate()
            .filter(|(_, name)| name.starts_with("punctuation") || **name == "operator")
            .fold(0u64, |mask, (index, _)| mask | 1 << index);
        let mut want = Model::new(syntax());
        want.skip = mask;
        finish(&mut want, &text);
        // Parsed with the mask, or masked when installed (the theme was probed meanwhile).
        let (cps, _) = parse_parallel(&text, syntax(), mask, &config(6, 4096), &|| false).unwrap();
        assert_same_checkpoints(&cps, &want.cps, &text);
        let (cps, _) = parallel(&text, &config(6, 4096));
        let mut model = Model::new(syntax());
        model.skip = mask;
        model.install(cps, 0);
        assert_same_checkpoints(&model.cps, &want.cps, &text);
    }

    #[core::prelude::v1::test]
    fn an_abandoned_parallel_parse_returns_nothing() {
        let text = nested_text(80);
        assert!(parse_parallel(&text, syntax(), 0, &config(4, 4096), &|| true).is_none());
    }

    /// Random edits, each checked against a full parse.
    fn random_edits(model: &mut Model, text: &mut String, mut seed: u64, rounds: usize) {
        let mut next = move |bound: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % bound as u64) as usize
        };
        let inserts = ["/*", "*/", "\n", "\"", "x", "{", "}", "//", "#if 0\n", "#endif\n", "#else\n", "'", "\\\n"];
        for round in 0..rounds {
            let mut start = next(text.len().max(1));
            while !text.is_char_boundary(start) {
                start += 1;
            }
            let mut end = start;
            if next(3) == 0 {
                end = (start + 1 + next(30)).min(text.len());
                while !text.is_char_boundary(end) {
                    end += 1;
                }
            }
            let insert = if next(4) == 0 { "" } else { inserts[next(inserts.len())] };
            text.replace_range(start..end, insert);
            model.edit(start, end, start + insert.len());
            if next(2) == 0 {
                model.step(text, Instant::now() + Duration::from_micros(200));
                let _ = model.collect(&(0..text.len()));
            }
            finish(model, text);
            assert_eq!(model_spans(model, text), full(text), "round {round}: replaced {start}..{end} with {insert:?}");
        }
    }

    #[core::prelude::v1::test]
    fn edits_after_a_parallel_first_parse_give_the_same_result_as_parsing_everything_again() {
        let mut text = nested_text(60);
        let (mut model, _) = installed(&text, &config(7, 4096));
        random_edits(&mut model, &mut text, 0x1234_5678_9abc_def1, 120);
        // Some of them after a parse that needed its fix-up.
        let mut text = SAMPLE.repeat(150);
        let (mut model, stats) = installed(&text, &config(9, 0));
        assert!(stats.fixups > 0);
        random_edits(&mut model, &mut text, 0x0f0f_1234_8765_abcd, 80);
    }

    fn shared(text: &str) -> Shared {
        let mut shared = Shared { model: Model::new(syntax()), text: Rope::new(), version: 0, theme_waits: THEME_WAITS };
        shared.apply(None, &Rope::from_str(text));
        shared
    }

    /// What the worker does in one parallel attempt, with `meanwhile` run while the lock is
    /// free. True when the result was installed.
    fn attempt(shared: &mut Shared, config: &ParallelConfig, meanwhile: impl FnOnce(&mut Shared)) -> Option<bool> {
        let job = shared.parallel_job(config)?;
        let (cps, _) = parse_parallel(&job.text, job.syntax, job.skip, config, &|| false).unwrap();
        meanwhile(shared);
        Some(shared.finish_parallel(&job, cps))
    }

    fn type_at(shared: &mut Shared, at: usize, insert: &str) {
        let mut text = shared.text.to_string();
        text.insert_str(at, insert);
        shared.apply(Some((at, at, at + insert.len())), &Rope::from_str(&text));
    }

    fn check_shared(shared: &mut Shared) {
        let text = shared.text.to_string();
        finish(&mut shared.model, &text);
        assert_eq!(model_spans(&shared.model, &text), full(&text));
    }

    #[core::prelude::v1::test]
    fn an_edit_during_a_parallel_parse_makes_it_try_again() {
        let config = ParallelConfig { threads: 3, segments: 6, min_bytes: 10_000, snap_window: 4096 };
        let mut shared = shared(&nested_text(60));
        // The text changes while it parses: not installed, tried again on the new text.
        assert_eq!(attempt(&mut shared, &config, |shared| type_at(shared, 5, "/*")), Some(false));
        assert!(!shared.model.finished());
        assert_eq!(attempt(&mut shared, &config, |_| {}), Some(true));
        assert!(shared.model.finished());
        check_shared(&mut shared);
        let installed = shared.model.cps.iter().map(|cp| cp.byte).collect::<Vec<_>>();
        let sequential = sequential(&shared.text.to_string()).cps.iter().map(|cp| cp.byte).collect::<Vec<_>>();
        assert_eq!(installed, sequential);
        // Once parsed, edits never start another parallel parse.
        type_at(&mut shared, 3, "*/");
        assert_eq!(attempt(&mut shared, &config, |_| {}), None);
        check_shared(&mut shared);
    }

    #[core::prelude::v1::test]
    fn a_text_that_keeps_changing_falls_back_to_slices() {
        let config = ParallelConfig { threads: 3, segments: 6, min_bytes: 10_000, snap_window: 4096 };
        let mut shared = shared(&nested_text(60));
        for at in [0, 1000, 20_000] {
            assert_eq!(attempt(&mut shared, &config, |shared| type_at(shared, at, "\"")), Some(false));
        }
        assert_eq!(attempt(&mut shared, &config, |_| {}), None, "only {PARALLEL_TRIES} tries");
        check_shared(&mut shared);
        // A new text starts over, and a small one is parsed in slices from the start.
        shared.apply(None, &Rope::from_str(&nested_text(60)));
        assert_eq!(attempt(&mut shared, &config, |_| {}), Some(true));
        check_shared(&mut shared);
        shared.apply(None, &Rope::from_str(SAMPLE));
        assert_eq!(attempt(&mut shared, &config, |_| {}), None);
        check_shared(&mut shared);
    }

    #[core::prelude::v1::test]
    fn the_worker_installs_a_parallel_first_parse() {
        let config = ParallelConfig { threads: 3, segments: 6, min_bytes: 10_000, snap_window: 4096 };
        let text = nested_text(60);
        let shared = Arc::new(Mutex::new(shared(&text)));
        spawn_worker(&shared, config);
        let started = Instant::now();
        while !shared.lock().unwrap().model.finished() {
            assert!(started.elapsed() < Duration::from_secs(60), "the worker did not finish");
            std::thread::sleep(Duration::from_millis(5));
        }
        let guard = shared.lock().unwrap();
        assert_eq!(guard.model.parallel_tries, PARALLEL_TRIES, "not installed from a parallel parse");
        assert_eq!(model_spans(&guard.model, &text), full(&text));
        assert_same_checkpoints(&guard.model.cps, &sequential(&text).cps, &text);
    }

    /// Prints how long parsing a big file takes. Run with
    /// `NANOSUB_BIG_FILE=path cargo test --release -- --ignored --nocapture big_file`.
    #[core::prelude::v1::test]
    #[ignore]
    fn big_file_timing() {
        let path = std::env::var("NANOSUB_BIG_FILE").expect("set NANOSUB_BIG_FILE");
        let text = std::fs::read_to_string(&path).unwrap();
        let language = std::path::Path::new(&path).extension().and_then(|e| e.to_str()).unwrap_or("txt");
        let syntax = find_syntax(language).expect("a syntax");
        let mut config = ParallelConfig::standard();
        if let Some(segments) = std::env::var("NANOSUB_BIG_SEGMENTS").ok().and_then(|value| value.parse().ok()) {
            config.segments = segments;
        }
        if let Some(threads) = std::env::var("NANOSUB_BIG_THREADS").ok().and_then(|value| value.parse().ok()) {
            config.threads = threads;
        }
        // Each `_ONLY` switch runs one first parse, for measuring its peak memory on its own.
        if std::env::var("NANOSUB_BIG_SEQUENTIAL_ONLY").is_ok() {
            let mut model = Model::new(syntax);
            let started = Instant::now();
            while !model.step(&text, Instant::now() + Duration::from_secs(600)) {}
            println!("incremental first parse alone: {:?} ({} checkpoints)", started.elapsed(), model.cps.len());
            return;
        }
        let started = Instant::now();
        let (cps, stats) = parse_parallel(&text, syntax, 0, &config, &|| false).unwrap();
        println!(
            "parallel first parse: {:?} on {} threads ({} segments, {} needed a fix-up, {} lines parsed again, {} checkpoints)",
            started.elapsed(),
            config.threads,
            stats.segments,
            stats.fixups,
            stats.reparsed_lines,
            cps.len()
        );
        if std::env::var("NANOSUB_BIG_PARALLEL_ONLY").is_ok() {
            return;
        }
        let started = Instant::now();
        let reference = parse_fresh(syntax, &text, 0, 0);
        println!("whole-file parse (what gpui-kit does after every edit): {:?}", started.elapsed());
        let text = text.to_owned();
        let mut model = Model::new(syntax);
        let started = Instant::now();
        while !model.step(&text, Instant::now() + Duration::from_secs(600)) {}
        println!("incremental first parse: {:?} ({} checkpoints)", started.elapsed(), model.cps.len());
        assert_eq!(model_spans(&model, &text), normalise(reference));
        assert_eq!(cps.len(), model.cps.len());
        for (index, (got, want)) in cps.iter().zip(&model.cps).enumerate() {
            assert!(got.byte == want.byte && got.state == want.state && got.spans == want.spans, "checkpoint {index}");
        }
        drop(cps);
        // One keystroke in the middle.
        let mut edited = text.clone();
        let at = edited.len() / 2;
        let at = (at..).find(|i| edited.is_char_boundary(*i)).unwrap();
        edited.insert(at, 'q');
        model.edit(at, at, at + 1);
        let started = Instant::now();
        while !model.step(&edited, Instant::now() + Duration::from_secs(600)) {}
        println!("one edit in the middle, re-parse until converged: {:?}", started.elapsed());
        let at = 100;
        let at = (at..).find(|i| edited.is_char_boundary(*i)).unwrap();
        let mut edited2 = edited.clone();
        edited2.insert_str(at, "/*");
        model.edit(at, at, at + 2);
        let started = Instant::now();
        while !model.step(&edited2, Instant::now() + Duration::from_secs(600)) {}
        println!("opening a block comment near the top (worst case): {:?}", started.elapsed());
    }
}
