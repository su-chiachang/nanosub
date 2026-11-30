//! Read-only access to files too large for the editor, without loading them.
//!
//! The file is memory-mapped, and the viewer only ever touches the bytes of the rows it shows
//! plus short scans next to them. Everything that has to look at the whole file (the line
//! index and search) reads it with `pread` into a small reused buffer on background threads
//! instead of through the mapping, so those passes do not leave the whole file resident in the
//! process and a file that shrinks under them gives a short read, not a crash.
//!
//! Rows. A row is a line without its line ending. A line longer than `SEGMENT` bytes is split
//! into several rows: a row boundary is the start of the file, every byte after a `\n`, and
//! every multiple of `SEGMENT` that has no `\n` in the `SEGMENT` bytes before it. That rule
//! only ever needs to look at most two segments back or ahead, so moving one row never scans
//! more than 128 KB, even inside a 1 GB line, and walking forward or backward visits the same
//! row starts.
//!
//! Line numbers come from a sparse index: the number of `\n` before every `BLOCK` boundary,
//! counted on all cores. A lookup counts newlines in at most one block.
//!
//! The mapping and SIGBUS. If another program truncates the file while it is mapped, reading a
//! mapped page past the new end raises SIGBUS and kills the process. `PagedText` cannot rule
//! that out completely, but it narrows the window: the viewer calls `intact()` (one `fstat`)
//! before it reads rows in a frame and remaps instead when the file got shorter, it never keeps
//! a slice of the mapping across frames, and the whole-file passes do not use the mapping.

use std::fs::File;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use memmap2::{Mmap, MmapOptions};

/// Longest row: a longer line is shown as several rows.
pub const SEGMENT: u64 = 64 * 1024;
/// Granularity of the line index. Equal to `SEGMENT`, so every scan the row functions make
/// lies inside one block and the index can tell that a block has no newline at all.
pub const BLOCK: u64 = SEGMENT;
/// Bytes of a row that are decoded and drawn; the rest is replaced by an ellipsis.
pub const MAX_DISPLAY_BYTES: usize = 4000;
/// Buffer each index thread reads the file into (a multiple of `BLOCK`). Small, because one
/// is live per core and macOS keeps freed medium-sized blocks in the process.
const READ_CHUNK: usize = 1024 * 1024;
/// Buffer the search reads the file into.
const SEARCH_CHUNK: usize = 1024 * 1024;
/// Bytes one index worker takes at a time (a multiple of `READ_CHUNK`).
const INDEX_TASK: u64 = 16 * 1024 * 1024;
/// Bytes read at open to estimate line numbers before the index is ready.
const SAMPLE_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Encoding {
    /// UTF-8, decoded lossily row by row (also used for binary and legacy-encoded files).
    Utf8,
    Utf16Le,
    Utf16Be,
}

impl Encoding {
    pub fn supported(self) -> bool {
        self == Encoding::Utf8
    }
}

/// A line position: zero-based line number, and whether it is exact or estimated from the
/// byte offset because the index is not ready yet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LinePos {
    pub line: u64,
    pub exact: bool,
}

pub struct LineIndex {
    /// `blocks[k]` is the number of `\n` in bytes `0..k * BLOCK`; the last entry is the total.
    blocks: Vec<u64>,
    ends_with_newline: bool,
}

impl LineIndex {
    pub fn newlines(&self) -> u64 {
        self.blocks.last().copied().unwrap_or(0)
    }
}

/// The state of a background index build, shared with its threads.
struct IndexBuild {
    cancel: AtomicBool,
    done_bytes: AtomicU64,
    seen_newlines: AtomicU64,
    result: Mutex<Option<Result<Arc<LineIndex>, String>>>,
    /// How long the build took, once it has finished.
    elapsed: Mutex<Option<std::time::Duration>>,
}

impl IndexBuild {
    fn new() -> Self {
        Self {
            cancel: AtomicBool::new(false),
            done_bytes: AtomicU64::new(0),
            seen_newlines: AtomicU64::new(0),
            result: Mutex::new(None),
            elapsed: Mutex::new(None),
        }
    }
}

pub struct PagedText {
    path: PathBuf,
    file: Arc<File>,
    /// None for an empty file, which is never mapped.
    map: Option<Mmap>,
    len: u64,
    modified: Option<SystemTime>,
    encoding: Encoding,
    /// Newlines per byte in the first megabyte, for line numbers before the index is ready.
    density: f64,
    build: Arc<IndexBuild>,
    /// The index once it is complete, read without taking the lock.
    ready: std::sync::OnceLock<Arc<LineIndex>>,
}

impl Drop for PagedText {
    fn drop(&mut self) {
        self.build.cancel.store(true, Ordering::Relaxed);
    }
}

impl PagedText {
    /// Maps the file and starts indexing its lines on background threads.
    pub fn open(path: &Path) -> io::Result<Self> {
        let text = Self::open_unindexed(path)?;
        text.spawn_index();
        Ok(text)
    }

    fn open_unindexed(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::other("not a regular file"));
        }
        let len = metadata.len();
        let map_len = usize::try_from(len).map_err(|_| io::Error::other("file too large to map"))?;
        let map = if len == 0 {
            None
        } else {
            // SAFETY: the mapping is read-only and private to this struct. Mapping a file is
            // only unsound if the file changes underneath; in-place writes just show up in the
            // bytes we read (we never assume they are stable or valid UTF-8), and truncation
            // can raise SIGBUS on a later read. See the module comment for how that window is
            // kept small (`intact()` before every frame's reads, remap on change, no slices
            // kept across frames, whole-file passes through `pread` instead of the mapping).
            Some(unsafe { MmapOptions::new().len(map_len).map(&file)? })
        };
        if let Some(map) = &map {
            // The viewer jumps around and reads a few kilobytes at a time: no read-ahead, so a
            // jump does not pull in (and keep resident) the pages around it. Only a hint.
            #[cfg(unix)]
            let _ = map.advise(memmap2::Advice::Random);
            #[cfg(not(unix))]
            let _ = map;
        }
        let mut head = [0u8; 2];
        let encoding = match crate::platform::read_exact_at(&file, &mut head, 0) {
            Ok(()) if head == [0xff, 0xfe] => Encoding::Utf16Le,
            Ok(()) if head == [0xfe, 0xff] => Encoding::Utf16Be,
            _ => Encoding::Utf8,
        };
        let sample_len = len.min(SAMPLE_BYTES) as usize;
        let mut sample = vec![0u8; sample_len];
        let density = match crate::platform::read_exact_at(&file, &mut sample, 0) {
            Ok(()) if sample_len > 0 => memchr::memchr_iter(b'\n', &sample).count() as f64 / sample_len as f64,
            _ => 0.0,
        };
        Ok(Self {
            path: path.to_path_buf(),
            file: Arc::new(file),
            map,
            len,
            modified: metadata.modified().ok(),
            encoding,
            density,
            build: Arc::new(IndexBuild::new()),
            ready: std::sync::OnceLock::new(),
        })
    }

    fn spawn_index(&self) {
        let file = self.file.clone();
        let build = self.build.clone();
        let len = self.len;
        let threads = std::thread::available_parallelism().map_or(4, |count| count.get());
        let spawned = std::thread::Builder::new().name("nanosub-index".into()).spawn(move || {
            let started = std::time::Instant::now();
            let result = build_index(&file, len, INDEX_TASK, threads, &build);
            if let Ok(mut elapsed) = build.elapsed.lock() {
                *elapsed = Some(started.elapsed());
            }
            if let Ok(mut slot) = build.result.lock() {
                *slot = Some(result.map(Arc::new));
            }
        });
        if spawned.is_err()
            && let Ok(mut slot) = self.build.result.lock()
        {
            *slot = Some(Err("could not start the indexing thread".to_owned()));
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    /// The file on disk is still at least as long as the mapping, so reading it is safe.
    pub fn intact(&self) -> bool {
        self.file.metadata().is_ok_and(|metadata| metadata.len() >= self.len)
    }

    /// The file's size or modification time differs from when it was mapped.
    pub fn changed_on_disk(&self) -> bool {
        match std::fs::metadata(&self.path) {
            Ok(metadata) => metadata.len() != self.len || metadata.modified().ok() != self.modified,
            Err(_) => true,
        }
    }

    /// The mapped bytes in `range`, clamped to the file. Do not keep the slice past the frame.
    pub fn bytes(&self, range: Range<u64>) -> &[u8] {
        let Some(map) = &self.map else {
            return &[];
        };
        let end = range.end.min(self.len) as usize;
        let start = (range.start as usize).min(end);
        &map[start..end]
    }

    fn byte(&self, at: u64) -> u8 {
        self.bytes(at..at + 1).first().copied().unwrap_or(0)
    }

    /// No `\n` in the `SEGMENT` bytes before `at`.
    fn segment_has_no_newline_before(&self, at: u64) -> bool {
        self.newline_in(at.saturating_sub(SEGMENT)..at, false).is_none()
    }

    /// Offset (within `range`) of the first or last `\n` in `range`, which lies inside one
    /// block. Once the index is ready a block without newlines is skipped without reading it,
    /// so moving through a very long line touches no pages.
    fn newline_in(&self, range: Range<u64>, last: bool) -> Option<usize> {
        if range.start >= range.end {
            return None;
        }
        if let Some(index) = self.ready.get() {
            let block = (range.start / BLOCK) as usize;
            if let (Some(before), Some(after)) = (index.blocks.get(block), index.blocks.get(block + 1))
                && before == after
            {
                return None;
            }
        }
        let bytes = self.bytes(range);
        if last { memchr::memrchr(b'\n', bytes) } else { memchr::memchr(b'\n', bytes) }
    }

    /// Start of the row that contains `at` (see the module comment for what a row is).
    pub fn line_start(&self, at: u64) -> u64 {
        if self.len == 0 {
            return 0;
        }
        let at = at.min(self.len - 1);
        let low = at / SEGMENT * SEGMENT;
        if let Some(found) = self.newline_in(low..at, true) {
            return low + found as u64 + 1;
        }
        if low == 0 {
            return 0;
        }
        match self.newline_in(low - SEGMENT..low, true) {
            // The segment before has no newline, so `low` is a boundary.
            None => low,
            Some(found) => low - SEGMENT + found as u64 + 1,
        }
    }

    /// Start of the row after the one containing `at`, or None on the last row.
    pub fn next_line(&self, at: u64) -> Option<u64> {
        let mut position = at;
        loop {
            if position >= self.len {
                return None;
            }
            let high = (position / SEGMENT + 1) * SEGMENT;
            let end = high.min(self.len);
            if let Some(found) = self.newline_in(position..end, false) {
                let next = position + found as u64 + 1;
                return (next < self.len).then_some(next);
            }
            if high >= self.len {
                return None;
            }
            if self.segment_has_no_newline_before(high) {
                return Some(high);
            }
            position = high;
        }
    }

    /// Start of the row before the one starting at (or containing) `at`.
    pub fn prev_line(&self, at: u64) -> Option<u64> {
        let start = self.line_start(at);
        (start > 0).then(|| self.line_start(start - 1))
    }

    /// Start of the last row.
    pub fn last_line_start(&self) -> u64 {
        self.line_start(self.len.saturating_sub(1))
    }

    /// Whether the row starting at `start` begins a line (rather than continuing a long one).
    pub fn is_line_start(&self, start: u64) -> bool {
        start == 0 || self.newline_in(start - 1..start, false).is_some()
    }

    /// The row starting at `start`, without its line ending, and where the next one starts.
    pub fn row_at(&self, start: u64) -> (Range<u64>, Option<u64>) {
        let next = self.next_line(start);
        let end = next.unwrap_or(self.len);
        let mut content_end = end;
        if content_end > start && self.newline_in(content_end - 1..content_end, false).is_some() {
            content_end -= 1;
            if content_end > start && self.byte(content_end - 1) == b'\r' {
                content_end -= 1;
            }
        }
        (start..content_end, next)
    }

    /// Up to `count` rows starting with the one that contains `at`, as byte ranges without
    /// line endings. An empty file has one empty row.
    pub fn lines_from(&self, at: u64, count: usize) -> Vec<Range<u64>> {
        let mut rows = Vec::with_capacity(count.min(1024));
        let mut start = Some(self.line_start(at));
        while rows.len() < count
            && let Some(row_start) = start
        {
            let (range, next) = self.row_at(row_start);
            rows.push(range);
            start = next;
        }
        rows
    }

    /// Fraction of the index build done, 0.0 to 1.0.
    pub fn index_progress(&self) -> f64 {
        if self.len == 0 {
            return 1.0;
        }
        self.build.done_bytes.load(Ordering::Relaxed) as f64 / self.len as f64
    }

    pub fn index(&self) -> Option<Arc<LineIndex>> {
        if let Some(index) = self.ready.get() {
            return Some(index.clone());
        }
        let slot = self.build.result.lock().ok()?;
        let index = slot.as_ref()?.as_ref().ok()?.clone();
        Some(self.ready.get_or_init(|| index).clone())
    }

    /// Why indexing failed, if it did.
    pub fn index_error(&self) -> Option<String> {
        let slot = self.build.result.lock().ok()?;
        slot.as_ref()?.as_ref().err().cloned()
    }

    /// How long building the index took, once it is done.
    pub fn index_time(&self) -> Option<std::time::Duration> {
        *self.build.elapsed.lock().ok()?
    }

    /// Blocks until the index is built (or failed). For tests and benchmarks.
    #[cfg(test)]
    pub fn wait_index(&self) -> Option<Arc<LineIndex>> {
        loop {
            if let Ok(slot) = self.build.result.lock()
                && slot.is_some()
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        self.index()
    }

    /// Lines in the file (a last line without a newline counts; an empty file has one).
    pub fn total_lines(&self) -> Option<u64> {
        let index = self.index()?;
        Some((index.newlines() + u64::from(!index.ends_with_newline && self.len > 0)).max(1))
    }

    /// Zero-based line number of the byte at `at`.
    pub fn byte_to_line(&self, at: u64) -> LinePos {
        let at = at.min(self.len);
        match self.index() {
            Some(index) => {
                let block = (at / BLOCK) as usize;
                let base = index.blocks.get(block).copied().unwrap_or_else(|| index.newlines());
                let counted = memchr::memchr_iter(b'\n', self.bytes(block as u64 * BLOCK..at)).count() as u64;
                LinePos { line: base + counted, exact: true }
            }
            None => {
                let done = self.build.done_bytes.load(Ordering::Relaxed);
                let seen = self.build.seen_newlines.load(Ordering::Relaxed);
                let density = if done > SAMPLE_BYTES { seen as f64 / done as f64 } else { self.density };
                LinePos { line: (at as f64 * density) as u64, exact: false }
            }
        }
    }

    /// Start of zero-based line `line` (the last line if it is past the end). None until the
    /// index is ready.
    pub fn line_to_byte(&self, line: u64) -> Option<u64> {
        let index = self.index()?;
        if line == 0 {
            return Some(0);
        }
        if line > index.newlines() {
            return Some(self.line_start_of_last_line(&index));
        }
        // The last block that starts with fewer than `line` newlines before it holds the
        // `line`-th newline.
        let block = index.blocks.partition_point(|count| *count < line).saturating_sub(1);
        let from = block as u64 * BLOCK;
        let skip = (line - index.blocks[block]) as usize;
        let found = memchr::memchr_iter(b'\n', self.bytes(from..from + BLOCK)).nth(skip.saturating_sub(1));
        let start = found.map_or(self.len, |at| from + at as u64 + 1);
        if start >= self.len {
            return Some(self.line_start_of_last_line(&index));
        }
        Some(start)
    }

    /// Start of the last line (not row), found from the index.
    fn line_start_of_last_line(&self, index: &LineIndex) -> u64 {
        let newlines = index.newlines();
        let target = if index.ends_with_newline { newlines.saturating_sub(1) } else { newlines };
        if target == 0 {
            return 0;
        }
        let block = index.blocks.partition_point(|count| *count < target).saturating_sub(1);
        let from = block as u64 * BLOCK;
        let skip = (target - index.blocks[block]) as usize;
        memchr::memchr_iter(b'\n', self.bytes(from..from + BLOCK))
            .nth(skip.saturating_sub(1))
            .map_or(0, |at| (from + at as u64 + 1).min(self.len.saturating_sub(1)))
    }

    /// Starts a search for `matcher` on a background thread: forward from `from` (a match
    /// starting at or after it) or backward (a match starting before it), wrapping around.
    pub fn start_search(&self, matcher: Matcher, from: u64, backward: bool) -> SearchJob {
        let job = SearchJob {
            cancel: Arc::new(AtomicBool::new(false)),
            scanned: Arc::new(AtomicU64::new(0)),
            total: self.len,
            result: Arc::new(Mutex::new(None)),
        };
        let (file, len) = (self.file.clone(), self.len);
        let (cancel, scanned, result) = (job.cancel.clone(), job.scanned.clone(), job.result.clone());
        let spawned = std::thread::Builder::new().name("nanosub-search".into()).spawn(move || {
            let found = search(&file, len, &matcher, from, backward, SEARCH_CHUNK, &cancel, &scanned);
            if let Ok(mut slot) = result.lock() {
                *slot = Some(found);
            }
        });
        if spawned.is_err()
            && let Ok(mut slot) = job.result.lock()
        {
            *slot = Some(Err("could not start the search thread".to_owned()));
        }
        job
    }
}

/// Counts the newlines of `0..len` of `file` per `BLOCK`, on `threads` threads that each take
/// `task_bytes` at a time, then sums them up.
fn build_index(file: &File, len: u64, task_bytes: u64, threads: usize, build: &IndexBuild) -> Result<LineIndex, String> {
    let block_count = len.div_ceil(BLOCK) as usize;
    let task_count = len.div_ceil(task_bytes) as usize;
    let blocks_per_task = (task_bytes / BLOCK) as usize;
    let counts: Vec<Mutex<Vec<u32>>> = (0..task_count).map(|_| Mutex::new(Vec::new())).collect();
    let next = AtomicUsize::new(0);
    let failed: Mutex<Option<String>> = Mutex::new(None);
    std::thread::scope(|scope| {
        for _ in 0..threads.clamp(1, 64).min(task_count.max(1)) {
            scope.spawn(|| {
                let mut buffer = vec![0u8; READ_CHUNK.min(task_bytes as usize).max(BLOCK as usize)];
                loop {
                    let task = next.fetch_add(1, Ordering::Relaxed);
                    if task >= task_count || build.cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    let start = task as u64 * task_bytes;
                    let end = (start + task_bytes).min(len);
                    let mut local = Vec::with_capacity(blocks_per_task);
                    let mut at = start;
                    while at < end {
                        let want = ((end - at) as usize).min(buffer.len());
                        if let Err(error) = crate::platform::read_exact_at(&file, &mut buffer[..want], at) {
                            let message = if error.kind() == io::ErrorKind::UnexpectedEof {
                                "the file got shorter while it was being indexed".to_owned()
                            } else {
                                error.to_string()
                            };
                            if let Ok(mut slot) = failed.lock() {
                                slot.get_or_insert(message);
                            }
                            build.cancel.store(true, Ordering::Relaxed);
                            return;
                        }
                        let mut newlines = 0u64;
                        for block in buffer[..want].chunks(BLOCK as usize) {
                            let count = memchr::memchr_iter(b'\n', block).count();
                            newlines += count as u64;
                            local.push(count as u32);
                        }
                        at += want as u64;
                        build.done_bytes.fetch_add(want as u64, Ordering::Relaxed);
                        build.seen_newlines.fetch_add(newlines, Ordering::Relaxed);
                    }
                    if let Ok(mut slot) = counts[task].lock() {
                        *slot = local;
                    }
                }
            });
        }
    });
    if let Some(message) = failed.lock().ok().and_then(|mut slot| slot.take()) {
        return Err(message);
    }
    if build.cancel.load(Ordering::Relaxed) {
        return Err("cancelled".to_owned());
    }
    let mut blocks = Vec::with_capacity(block_count + 1);
    let mut total = 0u64;
    blocks.push(0);
    for task in counts {
        let local = task.into_inner().map_err(|_| "an indexing thread failed".to_owned())?;
        for count in local {
            total += u64::from(count);
            blocks.push(total);
        }
    }
    if blocks.len() != block_count + 1 {
        return Err("the line index is incomplete".to_owned());
    }
    let mut last = [0u8; 1];
    let ends_with_newline = len > 0 && crate::platform::read_exact_at(&file, &mut last, len - 1).is_ok() && last[0] == b'\n';
    Ok(LineIndex { blocks, ends_with_newline })
}

/// What to search for: exact bytes, or ASCII letters in any case (other bytes exactly).
pub enum Matcher {
    Exact(memchr::memmem::Finder<'static>, memchr::memmem::FinderRev<'static>),
    /// The regex, and the needle's length in bytes (folding keeps it).
    IgnoreAsciiCase(regex::bytes::Regex, usize),
}

impl Matcher {
    /// None for an empty needle (or one the case-insensitive engine rejects).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn new(needle: &str, case_insensitive: bool) -> Option<Self> {
        Self::from_bytes(needle.as_bytes(), case_insensitive)
    }

    /// Like `new`, for a needle already encoded in the file's encoding.
    pub fn from_bytes(needle: &[u8], case_insensitive: bool) -> Option<Self> {
        if needle.is_empty() {
            return None;
        }
        if case_insensitive && needle.iter().any(|byte| byte.is_ascii_alphabetic()) {
            // Byte-level, so a needle that is not UTF-8 still works: escape every byte.
            let pattern: String = needle.iter().map(|byte| format!("\\x{byte:02x}")).collect();
            regex::bytes::RegexBuilder::new(&pattern)
                .case_insensitive(true)
                .unicode(false)
                .build()
                .ok()
                .map(|regex| Matcher::IgnoreAsciiCase(regex, needle.len()))
        } else {
            let bytes = needle.to_vec();
            Some(Matcher::Exact(
                memchr::memmem::Finder::new(&bytes).into_owned(),
                memchr::memmem::FinderRev::new(&bytes).into_owned(),
            ))
        }
    }

    /// Longest match minus one: how far chunks must overlap.
    fn overlap(&self) -> usize {
        match self {
            Matcher::Exact(finder, _) => finder.needle().len().saturating_sub(1),
            Matcher::IgnoreAsciiCase(_, len) => len.saturating_sub(1),
        }
    }

    /// Every match in `haystack`, in order and not overlapping.
    pub fn find_all(&self, haystack: &[u8]) -> Vec<Range<usize>> {
        match self {
            Matcher::Exact(finder, _) => {
                let len = finder.needle().len();
                let mut out = Vec::new();
                let mut at = 0;
                while let Some(found) = finder.find(&haystack[at..]) {
                    out.push(at + found..at + found + len);
                    at += found + len;
                }
                out
            }
            Matcher::IgnoreAsciiCase(regex, _) => regex.find_iter(haystack).map(|found| found.range()).collect(),
        }
    }

    /// First match in `haystack` starting before `max_start`.
    fn first(&self, haystack: &[u8], max_start: usize) -> Option<Range<usize>> {
        let found = match self {
            Matcher::Exact(finder, _) => finder.find(haystack).map(|at| at..at + finder.needle().len()),
            Matcher::IgnoreAsciiCase(regex, _) => regex.find(haystack).map(|found| found.range()),
        };
        found.filter(|range| range.start < max_start)
    }

    /// Last match in `haystack` starting before `max_start`.
    fn last(&self, haystack: &[u8], max_start: usize) -> Option<Range<usize>> {
        match self {
            Matcher::Exact(_, finder) => {
                let len = finder.needle().len();
                let limit = haystack.len().min(max_start + len.saturating_sub(1));
                finder.rfind(&haystack[..limit]).map(|at| at..at + len)
            }
            Matcher::IgnoreAsciiCase(regex, _) => regex
                .find_iter(haystack)
                .map(|found| found.range())
                .take_while(|range| range.start < max_start)
                .last(),
        }
    }
}

/// A search running on a background thread.
pub struct SearchJob {
    cancel: Arc<AtomicBool>,
    scanned: Arc<AtomicU64>,
    total: u64,
    result: Arc<Mutex<Option<Result<Option<Range<u64>>, String>>>>,
}

impl SearchJob {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn progress(&self) -> f64 {
        if self.total == 0 {
            return 1.0;
        }
        (self.scanned.load(Ordering::Relaxed) as f64 / self.total as f64).min(1.0)
    }

    /// The outcome once the search has finished: the match, None for no match, or an error.
    pub fn result(&self) -> Option<Result<Option<Range<u64>>, String>> {
        self.result.lock().ok()?.clone()
    }

    #[cfg(test)]
    pub fn wait(&self) -> Result<Option<Range<u64>>, String> {
        loop {
            if let Some(result) = self.result() {
                return result;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

impl Drop for SearchJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Searches `0..len` of `file` in chunks of `chunk` bytes (plus the needle's overlap). See
/// `PagedText::start_search`.
#[allow(clippy::too_many_arguments)]
fn search(
    file: &File,
    len: u64,
    matcher: &Matcher,
    from: u64,
    backward: bool,
    chunk: usize,
    cancel: &AtomicBool,
    scanned: &AtomicU64,
) -> Result<Option<Range<u64>>, String> {
    let from = from.min(len);
    let overlap = matcher.overlap();
    let mut buffer = vec![0u8; chunk + overlap];
    // Each pass: match starts in `starts`, in the given direction.
    let passes: [Range<u64>; 2] = if backward { [0..from, from..len] } else { [from..len, 0..from] };
    for starts in passes {
        if starts.is_empty() {
            continue;
        }
        let chunk_count = (starts.end - starts.start).div_ceil(chunk as u64);
        for step in 0..chunk_count {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".to_owned());
            }
            let index = if backward { chunk_count - 1 - step } else { step };
            let chunk_start = starts.start + index * chunk as u64;
            let chunk_starts_end = (chunk_start + chunk as u64).min(starts.end);
            let read_end = (chunk_starts_end + overlap as u64).min(len);
            let want = (read_end - chunk_start) as usize;
            crate::platform::read_exact_at(&file, &mut buffer[..want], chunk_start).map_err(|error| {
                if error.kind() == io::ErrorKind::UnexpectedEof {
                    "the file got shorter during the search".to_owned()
                } else {
                    error.to_string()
                }
            })?;
            let max_start = (chunk_starts_end - chunk_start) as usize;
            let found = if backward {
                matcher.last(&buffer[..want], max_start)
            } else {
                matcher.first(&buffer[..want], max_start)
            };
            scanned.fetch_add((chunk_starts_end - chunk_start).max(1), Ordering::Relaxed);
            if let Some(range) = found {
                return Ok(Some(chunk_start + range.start as u64..chunk_start + range.end as u64));
            }
        }
    }
    Ok(None)
}

/// A row prepared for drawing: lossy UTF-8, tabs expanded, control characters replaced, cut
/// at `MAX_DISPLAY_BYTES` with an ellipsis.
#[derive(Debug, Default, Clone)]
pub struct DisplayLine {
    pub text: String,
    /// For every character of `text`: its byte offset in `text` and the offset of the source
    /// byte it came from, relative to the start of the row.
    chars: Vec<(u32, u32)>,
    /// Source bytes covered (the whole row unless it was cut).
    shown: u32,
    pub truncated: bool,
}

/// Characters that could reorder or hide text, drawn as a dot instead.
fn is_hidden_control(character: char) -> bool {
    character.is_control()
        || matches!(character, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn display_line(bytes: &[u8], tab_size: usize) -> DisplayLine {
    display_line_in(bytes, tab_size, None)
}

/// The characters of `bytes` decoded with `encoding`, each with the offset of its first
/// source byte; a malformed sequence gives one U+FFFD. Fed a byte at a time so every
/// character's source is known (a row is at most `MAX_DISPLAY_BYTES` long).
pub fn decode_chars(bytes: &[u8], encoding: &'static encoding_rs::Encoding) -> Vec<(char, usize)> {
    let mut decoder = encoding.new_decoder_without_bom_handling();
    let mut out = Vec::with_capacity(bytes.len());
    let mut buffer = String::with_capacity(16);
    let mut char_start = 0usize;
    for (index, byte) in bytes.iter().enumerate() {
        let last = index + 1 == bytes.len();
        let mut input = std::slice::from_ref(byte);
        loop {
            buffer.clear();
            buffer.reserve(16);
            let (result, read) = decoder.decode_to_string_without_replacement(input, &mut buffer, last);
            for character in buffer.chars() {
                out.push((character, char_start));
            }
            if !buffer.is_empty() {
                char_start = index + 1;
            }
            input = &input[read..];
            match result {
                encoding_rs::DecoderResult::InputEmpty => break,
                encoding_rs::DecoderResult::OutputFull => continue,
                encoding_rs::DecoderResult::Malformed(_, extra) => {
                    out.push(('\u{fffd}', char_start));
                    // `extra` bytes after the bad sequence were read already; they belong to
                    // the next character, which the decoder emits later.
                    char_start = (index + 1 - input.len()).saturating_sub(extra as usize);
                    if input.is_empty() {
                        break;
                    }
                }
            }
        }
    }
    out
}

/// `display_line` for a file in a legacy encoding (`None` is lossy UTF-8).
pub fn display_line_in(bytes: &[u8], tab_size: usize, encoding: Option<&'static encoding_rs::Encoding>) -> DisplayLine {
    let Some(encoding) = encoding.filter(|encoding| *encoding != encoding_rs::UTF_8) else {
        return display_line_utf8(bytes, tab_size);
    };
    let tab_size = tab_size.clamp(1, 16);
    let cut = bytes.len().min(MAX_DISPLAY_BYTES);
    let mut line = DisplayLine {
        text: String::with_capacity(cut + 8),
        chars: Vec::with_capacity(cut + 1),
        shown: cut as u32,
        truncated: cut < bytes.len(),
    };
    let mut column = 0usize;
    for (character, at) in decode_chars(&bytes[..cut], encoding) {
        line.push_display(character, at, tab_size, &mut column);
    }
    if line.truncated {
        line.chars.push((line.text.len() as u32, cut as u32));
        line.text.push('\u{2026}');
    }
    line
}

fn display_line_utf8(bytes: &[u8], tab_size: usize) -> DisplayLine {
    let tab_size = tab_size.clamp(1, 16);
    let mut cut = bytes.len().min(MAX_DISPLAY_BYTES);
    if cut < bytes.len() {
        // Do not split a character: step back over continuation bytes (at most three).
        let floor = cut.saturating_sub(3);
        while cut > floor && (bytes[cut] & 0xc0) == 0x80 {
            cut -= 1;
        }
    }
    let mut line = DisplayLine {
        text: String::with_capacity(cut + 8),
        chars: Vec::with_capacity(cut + 1),
        shown: cut as u32,
        truncated: cut < bytes.len(),
    };
    let mut column = 0usize;
    let push = |line: &mut DisplayLine, character: char, source: usize| {
        line.chars.push((line.text.len() as u32, source as u32));
        line.text.push(character);
    };
    let mut source = 0usize;
    for chunk in bytes[..cut].utf8_chunks() {
        for (offset, character) in chunk.valid().char_indices() {
            let at = source + offset;
            if character == '\t' {
                let width = tab_size - column % tab_size;
                for _ in 0..width {
                    push(&mut line, ' ', at);
                }
                column += width;
            } else if is_hidden_control(character) {
                push(&mut line, '\u{b7}', at);
                column += 1;
            } else {
                push(&mut line, character, at);
                column += 1;
            }
        }
        source += chunk.valid().len();
        if !chunk.invalid().is_empty() {
            push(&mut line, '\u{fffd}', source);
            column += 1;
            source += chunk.invalid().len();
        }
    }
    if line.truncated {
        push(&mut line, '\u{2026}', cut);
    }
    line
}

impl DisplayLine {
    /// Appends one decoded character: tabs expanded, hidden controls drawn as a dot.
    fn push_display(&mut self, character: char, source: usize, tab_size: usize, column: &mut usize) {
        let mut push = |character: char| {
            self.chars.push((self.text.len() as u32, source as u32));
            self.text.push(character);
        };
        if character == '\t' {
            let width = tab_size - *column % tab_size;
            for _ in 0..width {
                push(' ');
            }
            *column += width;
        } else if is_hidden_control(character) {
            push('\u{b7}');
            *column += 1;
        } else {
            push(character);
            *column += 1;
        }
    }

    /// Whether every character is drawn one column wide in a monospace font (ASCII only), so
    /// columns can stand for positions.
    pub fn is_ascii(&self) -> bool {
        self.text.is_ascii()
    }

    /// Byte offset in `text` where character `index` starts (`text.len()` past the end).
    pub fn char_text_offset(&self, index: usize) -> usize {
        self.text_offset(index)
    }

    /// Number of characters (columns, for a monospace font) drawn.
    pub fn columns(&self) -> usize {
        self.chars.len()
    }

    /// Index of the first character that comes from source offset `source` or later.
    fn char_at_source(&self, source: usize) -> usize {
        self.chars.partition_point(|(_, from)| (*from as usize) < source)
    }

    fn text_offset(&self, char_index: usize) -> usize {
        self.chars.get(char_index).map_or(self.text.len(), |(offset, _)| *offset as usize)
    }

    /// The part of `text` drawn for source bytes `source` (relative to the row), on character
    /// boundaries; empty when nothing of it is shown.
    pub fn text_range(&self, source: Range<usize>) -> Range<usize> {
        let start = self.char_at_source(source.start);
        let end = self.char_at_source(source.end).max(start);
        self.text_offset(start)..self.text_offset(end)
    }

    /// Source offset (relative to the row) for a click at character column `column`.
    pub fn source_at_column(&self, column: usize, row_len: usize) -> usize {
        match self.chars.get(column) {
            Some((_, source)) => *source as usize,
            None if self.truncated => self.shown as usize,
            None => row_len,
        }
    }

    /// The part of `text` drawn in character columns `columns`.
    pub fn columns_range(&self, columns: Range<usize>) -> Range<usize> {
        let start = columns.start.min(self.chars.len());
        let end = columns.end.clamp(start, self.chars.len());
        self.text_offset(start)..self.text_offset(end)
    }

    /// Character column where source offset `source` (relative to the row) is drawn.
    pub fn column_of_source(&self, source: usize) -> usize {
        self.char_at_source(source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let directory = std::env::temp_dir().join(format!("nanosub-paged-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&directory);
            std::fs::create_dir_all(&directory).unwrap();
            Self(directory)
        }

        fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, limit: u64) -> u64 {
            self.next() % limit.max(1)
        }
    }

    /// Row starts by the definition in the module comment, computed directly.
    fn naive_row_starts(bytes: &[u8]) -> Vec<u64> {
        let segment = SEGMENT as usize;
        let mut starts = Vec::new();
        for at in 0..bytes.len() {
            let after_newline = at > 0 && bytes[at - 1] == b'\n';
            let segment_cut = at > 0 && at % segment == 0 && !bytes[at - segment..at].contains(&b'\n');
            if at == 0 || after_newline || segment_cut {
                starts.push(at as u64);
            }
        }
        if starts.is_empty() {
            starts.push(0);
        }
        starts
    }

    fn walk_forward(text: &PagedText) -> Vec<u64> {
        let mut starts = vec![0];
        while let Some(next) = text.next_line(*starts.last().unwrap()) {
            starts.push(next);
        }
        starts
    }

    fn walk_backward(text: &PagedText) -> Vec<u64> {
        let mut starts = vec![text.last_line_start()];
        while let Some(previous) = text.prev_line(*starts.last().unwrap()) {
            starts.push(previous);
        }
        starts.reverse();
        starts
    }

    fn naive_line(bytes: &[u8], at: usize) -> u64 {
        bytes[..at.min(bytes.len())].iter().filter(|byte| **byte == b'\n').count() as u64
    }

    fn check_everything(name: &str, bytes: &[u8], rng: &mut Rng) {
        let scratch = Scratch::new(name);
        let path = scratch.file("f", bytes);
        let text = PagedText::open(&path).unwrap();
        let expected = naive_row_starts(bytes);
        assert_eq!(walk_forward(&text), expected, "forward walk of {name}");
        assert_eq!(walk_backward(&text), expected, "backward walk of {name}");
        for _ in 0..200 {
            let at = rng.below(bytes.len() as u64 + 1);
            let want = expected[expected.partition_point(|start| *start <= at.min(bytes.len().saturating_sub(1) as u64)).saturating_sub(1)];
            assert_eq!(text.line_start(at), want, "line_start({at}) of {name}");
        }
        let index = text.wait_index().expect("index");
        assert_eq!(index.newlines(), naive_line(bytes, bytes.len()));
        // Again with the index, which lets the row functions skip blocks without newlines.
        assert_eq!(walk_forward(&text), expected, "forward walk with the index of {name}");
        assert_eq!(walk_backward(&text), expected, "backward walk with the index of {name}");
        for _ in 0..100 {
            let at = rng.below(bytes.len() as u64 + 1);
            let want = expected[expected.partition_point(|start| *start <= at.min(bytes.len().saturating_sub(1) as u64)).saturating_sub(1)];
            assert_eq!(text.line_start(at), want, "line_start({at}) with the index of {name}");
        }
        for _ in 0..200 {
            let at = rng.below(bytes.len() as u64 + 1);
            assert_eq!(text.byte_to_line(at), LinePos { line: naive_line(bytes, at as usize), exact: true });
        }
        let line_starts: Vec<u64> = std::iter::once(0)
            .chain(bytes.iter().enumerate().filter(|(_, byte)| **byte == b'\n').map(|(at, _)| at as u64 + 1))
            .filter(|start| *start < bytes.len() as u64 || *start == 0)
            .collect();
        for _ in 0..100 {
            let line = rng.below(line_starts.len() as u64 + 3);
            let want = line_starts.get(line as usize).copied().unwrap_or(*line_starts.last().unwrap());
            assert_eq!(text.line_to_byte(line), Some(want), "line_to_byte({line}) of {name}");
        }
        // Row contents never include a line ending.
        for row in text.lines_from(0, 10_000) {
            let content = text.bytes(row);
            assert!(!content.ends_with(b"\n") && !content.ends_with(b"\r\n"));
        }
    }

    #[core::prelude::v1::test]
    fn random_files_agree_with_a_direct_reading() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for round in 0..12 {
            let mut bytes = Vec::new();
            let target = rng.below(400_000) as usize;
            while bytes.len() < target {
                match rng.below(10) {
                    0 => bytes.extend(std::iter::repeat_n(b'x', rng.below(3 * SEGMENT) as usize)),
                    1 => bytes.extend_from_slice(b"\r\n"),
                    2 => bytes.extend_from_slice(b"\n\n"),
                    3 => bytes.extend_from_slice(&[0xff, 0xc3, b'\n', 0x80]),
                    4 => bytes.push(b'\r'),
                    _ => {
                        let line = rng.below(120) as usize;
                        bytes.extend(std::iter::repeat_n(b'a' + (rng.below(26) as u8), line));
                        bytes.push(b'\n');
                    }
                }
            }
            if rng.below(2) == 0 {
                bytes.push(b'z'); // no final newline
            }
            check_everything(&format!("random{round}"), &bytes, &mut rng);
        }
    }

    #[core::prelude::v1::test]
    fn edge_case_files_do_not_panic() {
        let mut rng = Rng(42);
        check_everything("empty", b"", &mut rng);
        check_everything("one-newline", b"\n", &mut rng);
        check_everything("no-final-newline", b"first\nsecond", &mut rng);
        check_everything("crlf", b"a\r\nbb\r\n\r\nccc\r\n", &mut rng);
        check_everything("short", b"one screen is more than this\n", &mut rng);
        check_everything("invalid-utf8", b"\xff\xfe\xfd\n\xc3\n\x80abc", &mut rng);
        // One line much longer than a segment, without a newline anywhere.
        let giant = vec![b'q'; (5 * SEGMENT + 123) as usize];
        check_everything("giant-line", &giant, &mut rng);
        let scratch = Scratch::new("giant-rows");
        let text = PagedText::open(&scratch.file("g", &giant)).unwrap();
        let rows = text.lines_from(0, 100);
        assert_eq!(rows.len(), 6, "split into segments");
        assert!(!text.is_line_start(rows[1].start));
        text.wait_index();
        assert_eq!(text.total_lines(), Some(1));
        // Exactly one segment long, then more.
        let mut exact = vec![b'y'; SEGMENT as usize - 1];
        exact.push(b'\n');
        exact.extend(vec![b'y'; SEGMENT as usize * 2]);
        check_everything("segment-exact", &exact, &mut rng);
    }

    #[core::prelude::v1::test]
    fn empty_and_short_files_have_rows() {
        let scratch = Scratch::new("empty-and-short");
        let empty = PagedText::open(&scratch.file("e", b"")).unwrap();
        assert_eq!(empty.lines_from(0, 10), vec![0..0]);
        assert_eq!(empty.next_line(0), None);
        assert_eq!(empty.prev_line(0), None);
        assert_eq!(empty.wait_index().map(|index| index.newlines()), Some(0));
        assert_eq!(empty.total_lines(), Some(1));
        assert_eq!(empty.line_to_byte(5), Some(0));
        let short = PagedText::open(&scratch.file("s", b"a\r\nb\n")).unwrap();
        assert_eq!(short.lines_from(0, 100), vec![0..1, 3..4]);
        short.wait_index();
        assert_eq!(short.total_lines(), Some(2));
        let unterminated = PagedText::open(&scratch.file("u", b"a\nb")).unwrap();
        unterminated.wait_index();
        assert_eq!(unterminated.total_lines(), Some(2));
        assert_eq!(unterminated.lines_from(1, 5), vec![0..1, 2..3]);
        assert_eq!(unterminated.lines_from(2, 5), vec![2..3]);
    }

    #[core::prelude::v1::test]
    fn a_parallel_index_with_many_small_tasks_matches() {
        let mut rng = Rng(7);
        let mut bytes = Vec::new();
        while bytes.len() < 3_000_000 {
            let line = rng.below(300) as usize;
            bytes.extend(std::iter::repeat_n(b'k', line));
            bytes.push(b'\n');
        }
        let scratch = Scratch::new("parallel");
        let path = scratch.file("p", &bytes);
        let file = File::open(&path).unwrap();
        let build = IndexBuild::new();
        let index = build_index(&file, bytes.len() as u64, BLOCK * 3, 8, &build).unwrap();
        assert_eq!(index.newlines(), naive_line(&bytes, bytes.len()));
        for (block, count) in index.blocks.iter().enumerate() {
            assert_eq!(*count, naive_line(&bytes, block * BLOCK as usize));
        }
        assert_eq!(build.done_bytes.load(Ordering::Relaxed), bytes.len() as u64);
    }

    #[core::prelude::v1::test]
    fn a_file_that_shrinks_is_reported_not_read() {
        let scratch = Scratch::new("shrink");
        let path = scratch.file("s", &vec![b'\n'; 1_000_000]);
        let text = PagedText::open(&path).unwrap();
        text.wait_index();
        assert!(text.intact());
        assert!(!text.changed_on_disk());
        let shrunk = std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(10);
        // Windows refuses to shrink a file while it is mapped, so there it cannot happen.
        if cfg!(windows) {
            assert!(shrunk.is_err());
            return;
        }
        shrunk.unwrap();
        assert!(!text.intact(), "the viewer must remap instead of reading");
        assert!(text.changed_on_disk());
        // Index and search read with pread, so a short file is an error, not SIGBUS.
        let file = File::open(&path).unwrap();
        let build = IndexBuild::new();
        assert!(build_index(&file, 1_000_000, INDEX_TASK, 4, &build).is_err());
        let matcher = Matcher::new("zz", false).unwrap();
        let (cancel, scanned) = (AtomicBool::new(false), AtomicU64::new(0));
        assert!(search(&file, 1_000_000, &matcher, 0, false, 4096, &cancel, &scanned).is_err());
        // Reopening picks up the new size.
        let reopened = PagedText::open(&path).unwrap();
        assert_eq!(reopened.len(), 10);
        assert_eq!(reopened.lines_from(0, 100).len(), 10);
    }

    #[core::prelude::v1::test]
    fn appending_while_open_is_noticed_and_safe() {
        let scratch = Scratch::new("append");
        let path = scratch.file("a", b"one\ntwo\n");
        let text = PagedText::open(&path).unwrap();
        text.wait_index();
        {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
            file.write_all(b"three\n").unwrap();
        }
        assert!(text.intact(), "a longer file is still safe to read");
        assert!(text.changed_on_disk());
        assert_eq!(text.lines_from(0, 10), vec![0..3, 4..7], "the old mapping is unchanged");
        let reopened = PagedText::open(&path).unwrap();
        reopened.wait_index();
        assert_eq!(reopened.total_lines(), Some(3));
    }

    #[core::prelude::v1::test]
    fn utf16_is_detected_by_its_mark() {
        let scratch = Scratch::new("utf16");
        let le = PagedText::open(&scratch.file("le", &[0xff, 0xfe, b'a', 0])).unwrap();
        assert_eq!(le.encoding(), Encoding::Utf16Le);
        assert!(!le.encoding().supported());
        let be = PagedText::open(&scratch.file("be", &[0xfe, 0xff, 0, b'a'])).unwrap();
        assert_eq!(be.encoding(), Encoding::Utf16Be);
        let plain = PagedText::open(&scratch.file("u8", b"\xef\xbb\xbfhi")).unwrap();
        assert_eq!(plain.encoding(), Encoding::Utf8);
    }

    #[core::prelude::v1::test]
    fn display_lines_are_safe_to_draw() {
        let line = display_line(b"a\tb\x01\xff\xc3\xa9", 4);
        assert_eq!(line.text, "a   b\u{b7}\u{fffd}\u{e9}");
        assert_eq!(line.text_range(1..2), 1..4, "the tab's spaces");
        assert_eq!(line.text_range(5..7), 10..12, "the e-acute is one character");
        assert_eq!(line.column_of_source(2), 4);
        assert_eq!(line.source_at_column(2, 7), 1);
        assert_eq!(line.source_at_column(99, 7), 7);
        // Every reachable range lands on character boundaries.
        for start in 0..=8 {
            for end in start..=8 {
                let range = line.text_range(start..end);
                assert!(line.text.is_char_boundary(range.start) && line.text.is_char_boundary(range.end));
                assert!(range.start <= range.end && range.end <= line.text.len());
            }
        }
        // Bidi overrides and zero-width characters are drawn as dots.
        assert_eq!(display_line("x\u{202e}y\u{200b}".as_bytes(), 4).text, "x\u{b7}y\u{b7}");
        // A long row is cut on a character boundary with an ellipsis.
        let mut long = vec![b'a'; MAX_DISPLAY_BYTES - 1];
        long.extend_from_slice("\u{e9}\u{e9}".as_bytes());
        let cut = display_line(&long, 4);
        assert!(cut.truncated);
        assert!(cut.text.ends_with("a\u{2026}"));
        assert_eq!(cut.source_at_column(cut.columns() + 5, long.len()), MAX_DISPLAY_BYTES - 1);
        assert_eq!(cut.text_range(MAX_DISPLAY_BYTES - 1..long.len()).len(), "\u{2026}".len());
        assert_eq!(display_line(b"", 4).text, "");
        assert_eq!(line.columns_range(1..4), 1..4);
        assert_eq!(line.columns_range(6..100), 7..12);
        assert_eq!(line.columns_range(50..60), 12..12);
    }

    #[core::prelude::v1::test]
    fn search_wraps_and_folds_ascii_case() {
        let scratch = Scratch::new("search");
        let mut bytes = vec![b'.'; 50_000];
        bytes[100..106].copy_from_slice(b"Needle");
        bytes[30_000..30_006].copy_from_slice(b"needle");
        // Across a chunk boundary of the small chunks below.
        bytes[4093..4099].copy_from_slice(b"NEEDLE");
        let path = scratch.file("s", &bytes);
        let file = File::open(&path).unwrap();
        let len = bytes.len() as u64;
        let run = |needle: &str, ci: bool, from: u64, backward: bool| {
            let matcher = Matcher::new(needle, ci).unwrap();
            let (cancel, scanned) = (AtomicBool::new(false), AtomicU64::new(0));
            search(&file, len, &matcher, from, backward, 4096, &cancel, &scanned).unwrap().map(|range| range.start)
        };
        assert_eq!(run("needle", false, 0, false), Some(30_000));
        assert_eq!(run("NEEDLE", false, 0, false), Some(4093), "across a chunk boundary");
        assert_eq!(run("needle", false, 30_001, false), Some(30_000), "wraps around");
        assert_eq!(run("needle", true, 0, false), Some(100));
        assert_eq!(run("needle", true, 101, false), Some(4093));
        assert_eq!(run("needle", true, 4094, false), Some(30_000));
        assert_eq!(run("needle", true, 30_000, true), Some(4093));
        assert_eq!(run("needle", true, 100, true), Some(30_000), "backward wraps too");
        assert_eq!(run("needle", true, 4093, true), Some(100));
        assert_eq!(run("absent", true, 0, false), None);
        assert_eq!(run("absent", false, 7, true), None);
        assert!(Matcher::new("", true).is_none());
        // Non-ASCII needles match exactly, also when ASCII letters fold.
        let unicode = Matcher::new("\u{e9}A", true).unwrap();
        assert_eq!(unicode.find_all("x\u{e9}a\u{c9}a".as_bytes()), vec![1..4]);
        let cancel = AtomicBool::new(true);
        let matcher = Matcher::new("needle", false).unwrap();
        assert!(search(&file, len, &matcher, 0, false, 4096, &cancel, &AtomicU64::new(0)).is_err());
        // Through the background job.
        let text = PagedText::open(&path).unwrap();
        let job = text.start_search(Matcher::new("NEEDLE", false).unwrap(), 0, false);
        assert_eq!(job.wait(), Ok(Some(4093..4099)));
        assert_eq!(Matcher::new("ab", true).unwrap().find_all(b"xABab"), vec![1..3, 3..5]);
    }

    fn rss_kb() -> String {
        std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &std::process::id().to_string()])
            .output()
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
            .unwrap_or_default()
    }

    /// `NANOSUB_HUGE_DIR=<dir> cargo test --release -- --ignored --nocapture huge_file`: builds a
    /// log-like file of `NANOSUB_HUGE_MB` (default 1024) megabytes in that folder unless it is
    /// already there, then prints index and search times and the resident memory.
    #[core::prelude::v1::test]
    #[ignore]
    fn huge_file_timings() {
        use std::io::Write;
        let Some(directory) = std::env::var_os("NANOSUB_HUGE_DIR").map(PathBuf::from) else {
            println!("set NANOSUB_HUGE_DIR");
            return;
        };
        let megabytes: u64 = std::env::var("NANOSUB_HUGE_MB").ok().and_then(|value| value.parse().ok()).unwrap_or(1024);
        let path = directory.join(format!("huge-{megabytes}mb.log"));
        let size = megabytes * 1024 * 1024;
        if std::fs::metadata(&path).map(|metadata| metadata.len()).unwrap_or(0) != size {
            let mut out = std::io::BufWriter::with_capacity(1 << 20, File::create(&path).unwrap());
            let mut written = 0u64;
            let mut number = 0u64;
            while written < size {
                let line = format!(
                    "2026-11-27T10:{:02}:{:02}.{:06}Z INFO worker-{} request id={} path=/api/v1/items/{} status=200 bytes={}\n",
                    (number / 60) % 60, number % 60, number % 1_000_000, number % 16, number, number * 7 % 100_000, number % 9973
                );
                let take = (line.len() as u64).min(size - written) as usize;
                out.write_all(&line.as_bytes()[..take]).unwrap();
                written += take as u64;
                number += 1;
            }
            out.flush().unwrap();
        }
        println!("rss before open: {} KB", rss_kb());
        let started = std::time::Instant::now();
        let text = PagedText::open(&path).unwrap();
        println!("open: {:?}, rss {} KB", started.elapsed(), rss_kb());
        let index = text.wait_index().unwrap();
        println!("index: {:?} for {} lines, rss {} KB", started.elapsed(), index.newlines(), rss_kb());
        let lookup = std::time::Instant::now();
        let middle = text.line_to_byte(index.newlines() / 2).unwrap();
        println!("line_to_byte middle: {:?} -> {middle}", lookup.elapsed());
        for (needle, ci) in [("needle-that-is-not-there", false), ("NEEDLE-that-is-not-there", true)] {
            let started = std::time::Instant::now();
            let job = text.start_search(Matcher::new(needle, ci).unwrap(), 0, false);
            let result = job.wait();
            println!("search {needle:?} case_insensitive={ci}: {:?} -> {result:?}, rss {} KB", started.elapsed(), rss_kb());
        }
        let walk = std::time::Instant::now();
        let mut at = text.line_start(text.len() / 3);
        for _ in 0..10_000 {
            at = text.next_line(at).unwrap_or(at);
        }
        println!("10,000 next_line from a third in: {:?}, rss {} KB", walk.elapsed(), rss_kb());
    }

    #[core::prelude::v1::test]
    fn legacy_rows_decode_with_sources() {
        // "a中b" in GBK: 'a', D6 D0, 'b'.
        let gbk = [b'a', 0xd6, 0xd0, b'b'];
        let chars = decode_chars(&gbk, encoding_rs::GBK);
        assert_eq!(chars, vec![('a', 0), ('中', 1), ('b', 3)]);
        // A lone lead byte before ASCII: one replacement, the ASCII kept with its own offset.
        let broken = [0xd6, b' ', b'y'];
        let chars = decode_chars(&broken, encoding_rs::GBK);
        assert_eq!(chars.iter().map(|(c, _)| *c).collect::<String>(), "\u{fffd} y");
        assert_eq!(chars[1].1, 1);
        assert_eq!(chars.last().map(|(_, at)| *at), Some(2));
        // Big5 with a tab: the tab expands, sources still point at the bytes.
        let (encoded, _, _) = encoding_rs::BIG5.encode("\t繁體");
        let line = display_line_in(&encoded, 4, Some(encoding_rs::BIG5));
        assert_eq!(line.text, "    繁體");
        assert_eq!(line.text_range(1..3), 4..7);
        assert_eq!(line.source_at_column(5, encoded.len()), 3);
        // Shift JIS and a single-byte encoding.
        let (encoded, _, _) = encoding_rs::SHIFT_JIS.encode("日本");
        assert_eq!(display_line_in(&encoded, 4, Some(encoding_rs::SHIFT_JIS)).text, "日本");
        assert_eq!(display_line_in(&[0xe9, b't', 0xe9], 4, Some(encoding_rs::WINDOWS_1252)).text, "été");
        // UTF-8 (or none) keeps the old path.
        assert_eq!(display_line_in("é".as_bytes(), 4, Some(encoding_rs::UTF_8)).text, "é");
    }

    #[core::prelude::v1::test]
    fn byte_needles_match_in_legacy_text() {
        let (needle, _, _) = encoding_rs::GBK.encode("中文");
        let (haystack, _, _) = encoding_rs::GBK.encode("abc中文def中文");
        let matcher = Matcher::from_bytes(&needle, true).unwrap();
        assert_eq!(matcher.find_all(&haystack), vec![3..7, 10..14]);
        let (needle, _, _) = encoding_rs::GBK.encode("Def");
        assert_eq!(Matcher::from_bytes(&needle, true).unwrap().find_all(&haystack), vec![7..10]);
        assert!(Matcher::from_bytes(&needle, false).unwrap().find_all(&haystack).is_empty());
    }
}
