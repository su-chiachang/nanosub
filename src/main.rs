// Windows: a GUI program, without a console window of its own (see platform::attach_console).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod build;
mod keymap;
mod snippet;
mod complete;
mod diff;
mod highlight;
mod multi;
mod symbols;
mod huge;
mod paged;
mod layout;
mod vi;
mod plugin;
mod minimap;
mod settings_ui;
mod sidebar;
mod column_selftest;
mod textops;
mod bookmarks;
mod occurrences;
mod keys;
mod platform;
use sidebar::Sidebar;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{
    Editor, EditorState, GutterDecoration, GutterDecorationCollection, Input, InputEvent, InputState,
    OverviewRulerDecoration, OverviewRulerDecorationCollection, OverviewRulerLane,
    Position as CursorPosition, RangeDecoration, RangeDecorationCollection, RangeDecorationStyle, TabSize,
};
use gpui_kit::component::RopeExt as _;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Theme, ThemeConfig, ThemeMode, ThemeRegistry, ThemeSet};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

actions!(
    nanosub,
    [
        Save,
        SaveAs,
        Open,
        NewFile,
        CloseTab,
        NextTab,
        PreviousTab,
        MoveTabLeft,
        MoveTabRight,
        GotoLine,
        GotoAnything,
        CommandPalette,
        FindInProject,
        ToggleSidebar,
        OpenSettings,
        OpenSettingsFile,
        CloseSettings,
        OpenKeyBindings,
        OpenSnippets,
        ExpandSnippet,
        FindInLargeFile,
        ReplaceInProject,
        FindInOpenFiles,
        ReplaceInOpenFiles,
        ReopenClosedTab,
        ConvertLineEndingsLf,
        ConvertLineEndingsCrlf,
        ConvertIndentToSpaces,
        ConvertIndentToTabs,
        ReopenWithEncoding,
        NextChange,
        PreviousChange,
        ToggleDistractionFree,
        RunBuild,
        ChooseBuild,
        CancelBuild,
        NextBuildError,
        PreviousBuildError,
        CloseBuildOutput,
        GotoSymbol,
        ToggleComment,
        ColumnEditor,
        ToggleMonitoring,
        ToggleBlockComment,
        DuplicateLine,
        DeleteLine,
        SwapLineUp,
        SwapLineDown,
        JoinLines,
        SortLines,
        SortLinesCaseSensitive,
        ReverseLines,
        UniqueLines,
        RemoveEmptyLines,
        UpperCase,
        LowerCase,
        TitleCase,
        SwapCase,
        JumpToMatchingBracket,
        ExpandSelectionToBrackets,
        ExpandSelectionToLine,
        ExpandSelectionToIndentation,
        UseSelectionForFind,
        FindNext,
        FindPrevious,
        IncrementalFind,
        SetSyntax,
        SaveAll,
        CloseOtherTabs,
        CloseTabsToRight,
        CloseAll,
        OpenRecent,
        ClearRecent,
        RenameFile,
        RevealInSidebar,
        RevealInFinder,
        CopyFilePath,
        CopyRelativePath,
        QuickAddNext,
        QuickSkipNext,
        UndoSelection,
        SelectAllOccurrences,
        SplitSelectionIntoLines,
        OpenInEditorAnyway,
        PromptUp,
        PromptDown,
        PromptCancel,
        Quit,
        AboutNanosub,
        HideApp,
        HideOtherApps,
        ShowAllApps
    ]
);

const BENCH_FRAMES: usize = 600;

static PROCESS_START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

/// Milliseconds since `main` started, for the benchmarks.
fn since_start_ms() -> f64 {
    PROCESS_START.get().map_or(0.0, |start| start.elapsed().as_secs_f64() * 1000.0)
}

/// Resident memory and the physical footprint of this process, from `ps` and `footprint`
/// (benchmarks only).
fn memory_report() -> String {
    let pid = std::process::id().to_string();
    let run = |program: &str, args: &[&str]| {
        std::process::Command::new(program)
            .args(args)
            .output()
            .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
            .unwrap_or_default()
    };
    let rss_kb: u64 = run("ps", &["-o", "rss=", "-p", &pid]).trim().parse().unwrap_or(0);
    let footprint = run("footprint", &[&pid]);
    let footprint = footprint
        .split("Footprint:")
        .nth(1)
        .and_then(|rest| rest.split('(').next())
        .map_or("?".to_owned(), |value| value.trim().to_owned());
    format!("RSS {:.1} MB, footprint {footprint}", rss_kb as f64 / 1024.0)
}

/// The pause between self-test steps, so every step is drawn before the next one runs.
fn step_pause() -> Duration {
    Duration::from_millis(300)
}

/// Every benchmark and self-test switch: none of them may read or write the real session or
/// talk to a running nanosub.
fn automation_running() -> bool {
    [
        "NANOSUB_SELFTEST",
        "NANOSUB_SELFTEST_GROUPS",
        "NANOSUB_SELFTEST_VI",
        "NANOSUB_SELFTEST_PLUGINS",
        "NANOSUB_SELFTEST_MINIMAP",
        "NANOSUB_SELFTEST_THEMES",
        "NANOSUB_SELFTEST_COLUMN",
        "NANOSUB_BENCH_SCROLL",
        "NANOSUB_BENCH_TYPE",
        "NANOSUB_BENCH_HUGE",
        "NANOSUB_BENCH_HUGE_SWEEP",
    ]
    .iter()
    .any(|name| std::env::var_os(name).is_some())
}

/// Shown whenever something would write or change a file open in the large-file viewer.
const READ_ONLY_MESSAGE: &str = "This is a read-only large file shown in the memory-mapped viewer. To edit it, open it with the normal editor via File: Open in Editor Anyway (command palette). Nothing was changed.";
/// Above this, File: Open in Editor Anyway asks first.
const EDITOR_ANYWAY_CONFIRM_BYTES: u64 = 256 * 1024 * 1024;
const BENCH_SCROLL_PIXELS: f64 = 40.0;

struct ScrollBench {
    last_frame: Option<Instant>,
    frame_milliseconds: Vec<f64>,
}

impl ScrollBench {
    fn report(&self) {
        let mut sorted = self.frame_milliseconds.clone();
        sorted.sort_by(f64::total_cmp);
        let percentile = |fraction: f64| sorted[((sorted.len() - 1) as f64 * fraction) as usize];
        let median = percentile(0.5);
        let slow_frames = sorted.iter().filter(|value| **value > median * 1.5).count();
        println!(
            "scroll bench: {} frames, median {:.2} ms, p95 {:.2} ms, p99 {:.2} ms, max {:.2} ms, frames slower than 1.5x median: {}",
            sorted.len(),
            median,
            percentile(0.95),
            percentile(0.99),
            sorted[sorted.len() - 1],
            slow_frames
        );
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
    Legacy(&'static encoding_rs::Encoding),
}

/// Used for files that are not valid UTF-8 and carry no UTF-16 mark. Every byte maps to a
/// character and back, so opening and saving such a file never changes its bytes.
const FALLBACK_ENCODING: &encoding_rs::Encoding = encoding_rs::WINDOWS_1252;

/// What "Reopen with Encoding" offers.
const ENCODING_CHOICES: &[(&str, Encoding)] = &[
    ("UTF-8", Encoding::Utf8),
    ("UTF-16 LE", Encoding::Utf16Le),
    ("UTF-16 BE", Encoding::Utf16Be),
    ("Western (Windows 1252)", Encoding::Legacy(encoding_rs::WINDOWS_1252)),
    ("Western (ISO 8859-1)", Encoding::Legacy(encoding_rs::WINDOWS_1252)),
    ("Central European (Windows 1250)", Encoding::Legacy(encoding_rs::WINDOWS_1250)),
    ("Cyrillic (Windows 1251)", Encoding::Legacy(encoding_rs::WINDOWS_1251)),
    ("Cyrillic (KOI8-R)", Encoding::Legacy(encoding_rs::KOI8_R)),
    ("Greek (Windows 1253)", Encoding::Legacy(encoding_rs::WINDOWS_1253)),
    ("Chinese Simplified (GBK)", Encoding::Legacy(encoding_rs::GBK)),
    ("Chinese Simplified (GB18030)", Encoding::Legacy(encoding_rs::GB18030)),
    ("Chinese Traditional (Big5)", Encoding::Legacy(encoding_rs::BIG5)),
    ("Japanese (Shift JIS)", Encoding::Legacy(encoding_rs::SHIFT_JIS)),
    ("Japanese (EUC-JP)", Encoding::Legacy(encoding_rs::EUC_JP)),
    ("Korean (EUC-KR)", Encoding::Legacy(encoding_rs::EUC_KR)),
];

impl Encoding {
    fn key(self) -> String {
        match self {
            Encoding::Utf8 => "utf8".to_owned(),
            Encoding::Utf16Le => "utf16le".to_owned(),
            Encoding::Utf16Be => "utf16be".to_owned(),
            Encoding::Legacy(encoding) => encoding.name().to_owned(),
        }
    }

    fn from_key(key: &str) -> Self {
        match key {
            "utf16le" => Encoding::Utf16Le,
            "utf16be" => Encoding::Utf16Be,
            "utf8" => Encoding::Utf8,
            other => encoding_rs::Encoding::for_label(other.as_bytes())
                .map_or(Encoding::Utf8, Encoding::Legacy),
        }
    }

    fn label(self) -> String {
        match self {
            Encoding::Utf8 => "UTF-8".to_owned(),
            Encoding::Utf16Le => "UTF-16 LE".to_owned(),
            Encoding::Utf16Be => "UTF-16 BE".to_owned(),
            Encoding::Legacy(encoding) => encoding.name().to_owned(),
        }
    }
}

/// UTF-16 is recognised by its byte order mark only, and the mark is written back on save.
/// A UTF-8 byte order mark stays in the text as U+FEFF so it round-trips untouched. Bytes that
/// are not valid UTF-8 are read with the fallback encoding.
fn decode(bytes: Vec<u8>) -> Result<(String, Encoding), String> {
    let (encoding, body) = match bytes.as_slice() {
        [0xff, 0xfe, rest @ ..] => (Encoding::Utf16Le, rest),
        [0xfe, 0xff, rest @ ..] => (Encoding::Utf16Be, rest),
        _ => {
            return match String::from_utf8(bytes) {
                Ok(text) => Ok((text, Encoding::Utf8)),
                Err(error) => {
                    let bytes = error.into_bytes();
                    decode_as(&bytes, Encoding::Legacy(FALLBACK_ENCODING))
                        .map(|text| (text, Encoding::Legacy(FALLBACK_ENCODING)))
                }
            };
        }
    };
    decode_utf16(body, encoding).map(|text| (text, encoding))
}

fn decode_utf16(body: &[u8], encoding: Encoding) -> Result<String, String> {
    if body.len() % 2 != 0 {
        return Err("The file has a UTF-16 byte order mark but an odd number of bytes.".to_owned());
    }
    let units = body.chunks_exact(2).map(|pair| match encoding {
        Encoding::Utf16Le => u16::from_le_bytes([pair[0], pair[1]]),
        _ => u16::from_be_bytes([pair[0], pair[1]]),
    });
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .map_err(|error| format!("Invalid UTF-16: {error}"))
}

/// Strict decoding with a chosen encoding: malformed input is an error, never U+FFFD.
fn decode_as(bytes: &[u8], encoding: Encoding) -> Result<String, String> {
    match encoding {
        Encoding::Utf8 => String::from_utf8(bytes.to_vec()).map_err(|error| error.to_string()),
        Encoding::Utf16Le | Encoding::Utf16Be => {
            let body = match (encoding, bytes) {
                (Encoding::Utf16Le, [0xff, 0xfe, rest @ ..]) | (Encoding::Utf16Be, [0xfe, 0xff, rest @ ..]) => rest,
                _ => bytes,
            };
            decode_utf16(body, encoding)
        }
        Encoding::Legacy(legacy) => legacy
            .decode_without_bom_handling_and_without_replacement(bytes)
            .map(|text| text.into_owned())
            .ok_or_else(|| format!("Some bytes are not valid {}.", legacy.name())),
    }
}

fn encode(text: &str, encoding: Encoding) -> Result<Vec<u8>, String> {
    Ok(match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf16Le => [0xff, 0xfe]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect(),
        Encoding::Utf16Be => [0xfe, 0xff]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_be_bytes))
            .collect(),
        Encoding::Legacy(legacy) => {
            let (bytes, _, had_errors) = legacy.encode(text);
            if had_errors {
                return Err(format!(
                    "Some characters cannot be written in {}. Nothing was saved.",
                    legacy.name()
                ));
            }
            bytes.into_owned()
        }
    })
}

fn line_ending_label(text: &str) -> &'static str {
    let crlf = text.matches("\r\n").count();
    let lf = text.matches('\n').count() - crlf;
    let cr = text.matches('\r').count() - crlf;
    match (crlf > 0, lf > 0, cr > 0) {
        (false, _, false) => "LF",
        (true, false, false) => "CRLF",
        (false, false, true) => "CR",
        _ => "Mixed",
    }
}

/// Puts the cursor at the end of the text and scrolls to the bottom, without taking the
/// focus. The scroll is applied after the next layout and clamped there; scrolling to the
/// cursor right away would use the layout of the text before a reload. A monitored tab has
/// no space below its last line, so the bottom is the last line.
fn follow_end(editor: &mut EditorState, cx: &mut Context<EditorState>) {
    let end = editor.value().len();
    editor.set_selected_range(end..end, cx);
    editor.set_scroll_y_f64(-1.0e12, cx);
}

type DiskStamp = Option<(std::time::SystemTime, u64)>;

fn disk_stamp(path: &Path) -> DiskStamp {
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

/// `NANOSUB_BENCH_TYPE=<line>`: jumps to that line, then inserts one character per frame 300
/// times, prints how long the insertions and the frames took, and quits. It goes through the
/// same editor methods as typing but needs no input events or accessibility queries.
/// `NANOSUB_BENCH_TYPE_DELAY_MS` waits first (for example until the first parse has finished).
struct TypeBench {
    line: u32,
    start_at: Instant,
    jumped: bool,
    typed: usize,
    last_frame: Option<Instant>,
    insert_ms: Vec<f64>,
    frame_ms: Vec<f64>,
}

impl TypeBench {
    fn from_env() -> Option<Self> {
        let line = std::env::var("NANOSUB_BENCH_TYPE").ok()?.parse().ok()?;
        let delay = std::env::var("NANOSUB_BENCH_TYPE_DELAY_MS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        Some(Self {
            line,
            start_at: Instant::now() + Duration::from_millis(delay),
            jumped: false,
            typed: 0,
            last_frame: None,
            insert_ms: Vec::new(),
            frame_ms: Vec::new(),
        })
    }

    fn report(&self) {
        let summary = |values: &[f64]| {
            let mut sorted = values.to_vec();
            sorted.sort_by(f64::total_cmp);
            let at = |fraction: f64| sorted[((sorted.len() - 1) as f64 * fraction) as usize];
            format!("median {:.2} ms, p95 {:.2} ms, max {:.2} ms", at(0.5), at(0.95), sorted[sorted.len() - 1])
        };
        println!("type bench at line {}: {} characters", self.line, self.typed);
        println!("  insert call: {}", summary(&self.insert_ms));
        println!("  frame interval: {}", summary(&self.frame_ms));
    }
}

/// The change markers of one tab: bars in the gutter and ticks on the scrollbar.
struct DiffMarks {
    gutter: GutterDecorationCollection,
    ruler: OverviewRulerDecorationCollection,
    /// First line (zero-based) of every changed block, in order, for Next/Previous Change.
    hunk_lines: Vec<usize>,
    task: Option<Task<()>>,
}

/// The bookmarks of one tab: marks in the gutter and on the scrollbar. The editor moves
/// them with the text; `task` tidies them up after an edit (see `tidy_bookmarks`).
struct BookmarkMarks {
    gutter: GutterDecorationCollection,
    ruler: OverviewRulerDecorationCollection,
    task: Option<Task<()>>,
}

/// The highlighted occurrences of the word at the cursor or the selected text in one tab
/// (see `occurrences.rs`). `key` is the selection, text length and setting they were last
/// looked for at, so that the editor's other notifications do not search again.
#[derive(Default)]
struct OccurrenceMarks {
    ranges: Option<RangeDecorationCollection>,
    key: Option<(std::ops::Range<usize>, usize, bool)>,
    task: Option<Task<()>>,
}

struct BuildRun {
    title: String,
    /// Where relative file names in the output are taken from.
    base: PathBuf,
    regex: Option<regex::Regex>,
    lines: Vec<(String, Option<build::ErrorLocation>)>,
    /// Indexes into `lines` of the lines that name a location.
    errors: Vec<usize>,
    current_error: Option<usize>,
    running: Option<build::Running>,
    status: String,
    scroll: ScrollHandle,
    _poll: Option<Task<()>>,
}

struct Buffer {
    /// Stable identity of the tab, used by the groups (indexes into `buffers` shift).
    id: u64,
    editor: Entity<EditorState>,
    path: Option<PathBuf>,
    encoding: Encoding,
    line_ending: &'static str,
    detected_indent: Option<(usize, bool)>,
    /// The text the file had when it was last read or saved, for change markers.
    base_text: Option<Arc<str>>,
    marks: Option<DiffMarks>,
    /// User settings with this file's project settings on top.
    settings: Settings,
    /// What the file looked like on disk when we last read or wrote it.
    stamp: DiskStamp,
    /// The file changed on disk while this tab had unsaved changes.
    conflict: bool,
    untitled_number: usize,
    dirty: bool,
    /// Set for a file shown in the read-only large-file viewer. `editor` is then an empty
    /// placeholder that is never shown, and nothing may read text from it or write it out.
    huge: Option<Entity<huge::HugeView>>,
    /// A syntax chosen with View: Set Syntax (a highlighter language key), kept over the one
    /// the file's extension picks.
    syntax: Option<String>,
    /// File: Toggle Monitoring (tail -f): the tab is read-only, reloads when the file
    /// changes and keeps the end of the file in view.
    following: bool,
    /// Made when the tab gets its first bookmark.
    bookmarks: Option<BookmarkMarks>,
    occurrences: OccurrenceMarks,
    _subscription: Subscription,
    _observation: Subscription,
}

impl Buffer {
    fn window_title(&self) -> String {
        if self.huge.is_some() {
            return format!("{} \u{2014} read-only large file", self.title());
        }
        match self.encoding {
            Encoding::Utf8 => self.title(),
            other => format!("{} \u{2014} {}", self.title(), other.label()),
        }
    }

    /// The tab's name without its markers: the file name, or "untitled N".
    fn title_name(&self) -> String {
        match &self.path {
            Some(path) => path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string()),
            None => format!("untitled {}", self.untitled_number),
        }
    }

    fn title(&self) -> String {
        let name = match &self.path {
            Some(path) => path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
            None => format!("untitled {}", self.untitled_number),
        };
        let name = if self.conflict { format!("{name} \u{26a0}") } else { name };
        if self.huge.is_some() {
            return format!("{name} \u{1f512}");
        }
        if self.dirty {
            format!("{name} \u{25cf}")
        } else {
            name
        }
    }
}

struct Nanosub {
    /// Every tab of the window, in no particular order; `groups` says which pane shows which
    /// tab, in what order, and which tab is active. Use `active_buffer()` for the focused one.
    buffers: Vec<Buffer>,
    groups: layout::Groups,
    next_buffer_id: u64,
    /// Focused when the focused group is empty, so the window's key bindings still work; it is
    /// tracked by that group's empty pane (see `empty_pane`).
    focus_handle: FocusHandle,
    next_untitled_number: usize,
    bench: Option<ScrollBench>,
    type_bench: Option<TypeBench>,
    goto: Option<GotoPrompt>,
    palette: Option<Palette>,
    sidebar: Option<Sidebar>,
    /// Folders added to the project (canonical, in the order added). Empty: the project is
    /// the folder found from the active file, as before.
    folders: Vec<PathBuf>,
    closed_paths: Vec<PathBuf>,
    /// The git branch of the active file, shown in the status bar.
    branch: Option<String>,
    distraction_free: bool,
    /// Counts the two-second checks, to run slower work every few of them.
    tick: u32,
    build: Option<BuildRun>,
    pending_symbols: Option<(PathBuf, Vec<symbols::Symbol>)>,
    /// Quick Add Next: the editor, the selection the run started from (it stays the active
    /// one) and where the last added occurrence ended.
    quick_add: Option<(Entity<EditorState>, multi::Run)>,
    /// A snippet being filled in: Tab visits its stops one after another.
    snippet_session: Option<SnippetSession>,
    user_snippets: Vec<snippet::Snippet>,
    sidebar_width: f32,
    sidebar_resizing: bool,
    /// The split-pane divider being dragged, if any.
    pane_drag: Option<layout::Divider>,
    /// Where the split panes were last drawn (window coordinates), to turn the mouse position
    /// of a divider drag into a share of their area.
    pane_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// How many times the window has been rendered, for the self-tests' notes.
    renders: u64,
    /// Most recently used files first, for ordering Goto Anything when nothing is typed yet.
    recent_paths: Vec<PathBuf>,
    /// Folders added to the window, most recent first, for File: Open Recent.
    recent_folders: Vec<PathBuf>,
    /// `--wait` clients: the files they wait for and the connection to close afterwards.
    waiters: Vec<(std::collections::HashSet<PathBuf>, platform::ipc::Stream)>,
    settings: Settings,
    /// False under the self-test and the scroll benchmark, which must not read or write the real session.
    session_enabled: bool,
    /// Vi mode is on (from `vi_mode` in the settings, or Preferences: Toggle Vi Mode).
    vi_enabled: bool,
    /// Each editor tab's vi state, by tab id; filled in while vi mode is on.
    vi_states: std::collections::HashMap<u64, ViBuffer>,
    /// The register and the last change, shared by every tab.
    vi_shared: vi::Shared,
    /// The keystroke interceptor; it exists only while vi mode is on.
    vi_interceptor: Option<Subscription>,
    vi_probe: Rc<ViProbe>,
    /// One state machine per plugin found at start (see `plugin.rs`); none run until used.
    plugins: Vec<plugin::Host>,
    /// Every plugin command: plugin index, command index, palette title.
    plugin_commands: Vec<(usize, usize, String)>,
    /// A task polls the plugin processes while any of them runs (every 10 ms while busy,
    /// every 100 ms when idle).
    plugin_polling: bool,
    /// A short message in the status bar (plugin messages and plugin errors), and when it
    /// was set; it disappears after `NOTICE_SECONDS`.
    notice: Option<(String, Instant)>,
    /// Every notice and plugin dialog text, newest last (for the plugin self-test).
    notice_log: Vec<String>,
    /// The minimap is shown (from `minimap` in the settings, or View: Toggle Minimap).
    minimap_enabled: bool,
    /// A press in a minimap that has not been released yet.
    minimap_drag: Option<MinimapDrag>,
    /// Installed font families and whether each is monospaced, listed once on first use.
    font_families: Option<Vec<(String, bool)>>,
    /// The theme last applied (name and whether it is dark), to notice a change.
    applied_theme: (SharedString, bool),
    _appearance: Option<Subscription>,
    /// The settings screen (`cmd-,`) is shown over the editor.
    settings_open: bool,
    settings_focus: FocusHandle,
    /// Where each tab's minimap was painted this frame (window coordinates), by tab id. Cleared
    /// at the start of every render, so it lists only the strips on screen.
    minimap_bounds: Rc<RefCell<std::collections::HashMap<u64, Bounds<Pixels>>>>,
}

/// A press in tab `buffer`'s minimap. `grab` is where the mouse holds the box (pixels below its
/// top); None after a click outside the box, until the first move after the editor scrolled.
#[derive(Clone, Copy, Debug, PartialEq)]
struct MinimapDrag {
    buffer: u64,
    grab: Option<f32>,
}

#[derive(Default)]
struct ViBuffer {
    engine: vi::Vi,
    /// Read by the tab's input handler at the moment text arrives: true only in insert mode.
    text_allowed: Rc<Cell<bool>>,
}

/// For `NANOSUB_SELFTEST_VI`: counts calls into the vi input handler, and can let one key go
/// past the interceptor to show that the handler, not only the interceptor, keeps text out.
#[derive(Default)]
struct ViProbe {
    handler_calls: Cell<usize>,
    pass_next_key: Cell<bool>,
}

/// What the interceptor does after the engine has run: things that must happen outside the
/// `Nanosub` update (dispatching the editor's own actions).
struct ViAfter {
    escape: bool,
    undo: usize,
    redo: usize,
}

/// The editor's own input handler with one change: outside insert mode it takes no text and
/// tells the platform to send printable keys to key handling before an input method, so a vi
/// command key never becomes text. gpui documents `prefers_ime_for_printable_keys` for exactly
/// this (vim insert mode true, normal mode false). Every other call goes to the editor's own
/// handler unchanged. `text_allowed` is read at the moment of the call, so a frame drawn
/// before a mode change cannot leave a stale answer behind.
struct ViInputHandler {
    inner: ElementInputHandler<EditorState>,
    text_allowed: Rc<Cell<bool>>,
    probe: Rc<ViProbe>,
}

impl InputHandler for ViInputHandler {
    fn selected_text_range(&mut self, ignore_disabled_input: bool, window: &mut Window, cx: &mut App) -> Option<UTF16Selection> {
        self.inner.selected_text_range(ignore_disabled_input, window, cx)
    }

    fn marked_text_range(&mut self, window: &mut Window, cx: &mut App) -> Option<std::ops::Range<usize>> {
        self.inner.marked_text_range(window, cx)
    }

    fn text_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        adjusted_range: &mut Option<std::ops::Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<String> {
        self.inner.text_for_range(range_utf16, adjusted_range, window, cx)
    }

    fn replace_text_in_range(&mut self, replacement_range: Option<std::ops::Range<usize>>, text: &str, window: &mut Window, cx: &mut App) {
        self.probe.handler_calls.set(self.probe.handler_calls.get() + 1);
        if self.text_allowed.get() {
            self.inner.replace_text_in_range(replacement_range, text, window, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        new_text: &str,
        new_selected_range: Option<std::ops::Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.probe.handler_calls.set(self.probe.handler_calls.get() + 1);
        if self.text_allowed.get() {
            self.inner.replace_and_mark_text_in_range(range_utf16, new_text, new_selected_range, window, cx);
        }
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut App) {
        self.inner.unmark_text(window, cx)
    }

    fn paste(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut App) {
        if self.text_allowed.get() {
            self.inner.paste(item, window, cx);
        }
    }

    fn bounds_for_range(&mut self, range_utf16: std::ops::Range<usize>, window: &mut Window, cx: &mut App) -> Option<Bounds<Pixels>> {
        self.inner.bounds_for_range(range_utf16, window, cx)
    }

    fn selection_bounds_for_range(&mut self, range_utf16: std::ops::Range<usize>, window: &mut Window, cx: &mut App) -> Vec<Bounds<Pixels>> {
        self.inner.selection_bounds_for_range(range_utf16, window, cx)
    }

    fn character_index_for_point(&mut self, point: Point<Pixels>, window: &mut Window, cx: &mut App) -> Option<usize> {
        self.inner.character_index_for_point(point, window, cx)
    }

    fn set_selected_text_range(&mut self, range_utf16: std::ops::Range<usize>, window: &mut Window, cx: &mut App) {
        self.inner.set_selected_text_range(range_utf16, window, cx)
    }

    fn element_bounds(&mut self, window: &mut Window, cx: &mut App) -> Option<Bounds<Pixels>> {
        self.inner.element_bounds(window, cx)
    }

    fn text_length_utf16(&mut self, window: &mut Window, cx: &mut App) -> Option<usize> {
        self.inner.text_length_utf16(window, cx)
    }

    fn apple_press_and_hold_enabled(&mut self) -> bool {
        self.inner.apple_press_and_hold_enabled()
    }

    fn accepts_text_input(&mut self, window: &mut Window, cx: &mut App) -> bool {
        self.inner.accepts_text_input(window, cx)
    }

    fn text_input_editable_range(&mut self, window: &mut Window, cx: &mut App) -> Option<std::ops::Range<usize>> {
        self.inner.text_input_editable_range(window, cx)
    }

    fn prefers_ime_for_printable_keys(&mut self, window: &mut Window, cx: &mut App) -> bool {
        self.text_allowed.get() && self.inner.prefers_ime_for_printable_keys(window, cx)
    }

    fn text_input_configuration(&mut self, window: &mut Window, cx: &mut App) -> TextInputConfiguration {
        self.inner.text_input_configuration(window, cx)
    }
}


struct SnippetSession {
    editor: Entity<EditorState>,
    /// Byte ranges of the stops still ahead, in visiting order; `current` is the one filled in now.
    stops: Vec<std::ops::Range<usize>>,
    current: usize,
    /// Length of the text when the stops were last known to be right.
    len: usize,
}

fn snippets_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("NANOSUB_SNIPPETS_FILE") {
        return Some(PathBuf::from(path));
    }
    Some(platform::app_dir()?.join("snippets.json"))
}

const DEFAULT_SNIPPETS_JSON: &str = "[\n  {\"trigger\": \"todo\", \"content\": \"// TODO: ${1:what}$0\"}\n]\n";

fn load_user_snippets() -> Vec<snippet::Snippet> {
    snippets_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|text| snippet::parse_user(&text))
        .unwrap_or_default()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PaletteMode {
    Files,
    Commands,
    Search,
    Replace,
    Encodings,
    Builds,
    Symbols,
    Themes,
    Fonts,
    Syntaxes,
    Recent,
    /// The Column Editor's input: text or a number sequence for each selected line.
    Column,
    /// Find in Open Files: the tabs' text, saved or not.
    SearchOpen,
    /// Replace in Open Files.
    ReplaceOpen,
    /// Go to Bookmark: the active tab's bookmarked lines.
    Bookmarks,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum FileCommand {
    Rename,
    RevealInSidebar,
    RevealInFinder,
    CopyPath,
    CopyRelativePath,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum CloseWhich {
    Others,
    ToTheRight,
    All,
}

#[derive(Clone, Copy)]
enum PaletteCommand {
    Open,
    NewFile,
    Save,
    SaveAs,
    CloseTab,
    NextTab,
    PreviousTab,
    MoveTabLeft,
    MoveTabRight,
    GotoLine,
    GotoAnything,
    FindInProject,
    ToggleSidebar,
    OpenSettings,
    OpenKeyBindings,
    OpenSnippets,
    FindInLargeFile,
    ReplaceInProject,
    FindInOpenFiles,
    ReplaceInOpenFiles,
    ReopenClosedTab,
    ConvertLineEndingsLf,
    ConvertLineEndingsCrlf,
    ConvertIndentToSpaces,
    ConvertIndentToTabs,
    ReopenWithEncoding,
    NextChange,
    PreviousChange,
    ToggleDistractionFree,
    RunBuild,
    ChooseBuild,
    CancelBuild,
    NextBuildError,
    PreviousBuildError,
    CloseBuildOutput,
    GotoSymbol,
    ToggleComment,
    ColumnEditor,
    ToggleMonitoring,
    ToggleBookmark,
    NextBookmark,
    PreviousBookmark,
    ClearBookmarks,
    GotoBookmark,
    ToggleBlockComment,
    DuplicateLine,
    DeleteLine,
    SwapLineUp,
    SwapLineDown,
    JoinLines,
    SortLines,
    SortLinesCaseSensitive,
    ReverseLines,
    UniqueLines,
    RemoveEmptyLines,
    UpperCase,
    LowerCase,
    TitleCase,
    SwapCase,
    JumpToMatchingBracket,
    ExpandSelectionToBrackets,
    ExpandSelectionToLine,
    ExpandSelectionToIndentation,
    UseSelectionForFind,
    FindNext,
    FindPrevious,
    IncrementalFind,
    SetSyntax,
    SaveAll,
    CloseOtherTabs,
    CloseTabsToRight,
    CloseAll,
    OpenRecent,
    ClearRecent,
    RenameFile,
    RevealInSidebar,
    RevealInFinder,
    CopyFilePath,
    CopyRelativePath,
    QuickAddNext,
    QuickSkipNext,
    UndoSelection,
    SelectAllOccurrences,
    SplitSelectionIntoLines,
    OpenInEditorAnyway,
    SetLayout(layout::Layout),
    FocusGroup(usize),
    MoveTabToGroup(usize),
    FocusNextGroup,
    FocusPreviousGroup,
    MoveTabToNextGroup,
    MoveTabToPreviousGroup,
    ToggleViMode,
    ToggleMinimap,
    OpenSettingsFile,
    SelectTheme,
    SelectFont,
    IncreaseFontSize,
    DecreaseFontSize,
    ResetFontSize,
    AddFolder,
    RemoveAllFolders,
    FindInFile,
    ReplaceInFile,
    /// The plugin command at this index of `plugin_commands()`.
    Plugin(usize),
    Quit,
}

/// A command from the table, bound to keys by the user's keymap file.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = nanosub, no_json)]
struct RunCommand {
    index: usize,
}

const COMMANDS: &[(&str, &str, PaletteCommand)] = &[
    ("File: Open...", "cmd-o", PaletteCommand::Open),
    ("File: New", "cmd-n", PaletteCommand::NewFile),
    ("File: Save", "cmd-s", PaletteCommand::Save),
    ("File: Save As...", "cmd-shift-s", PaletteCommand::SaveAs),
    ("File: Close Tab", "cmd-w", PaletteCommand::CloseTab),
    ("View: Next Tab", "ctrl-tab", PaletteCommand::NextTab),
    ("View: Previous Tab", "ctrl-shift-tab", PaletteCommand::PreviousTab),
    ("View: Move Tab Left", "ctrl-shift-pageup", PaletteCommand::MoveTabLeft),
    ("View: Move Tab Right", "ctrl-shift-pagedown", PaletteCommand::MoveTabRight),
    ("Goto: Line...", "ctrl-g", PaletteCommand::GotoLine),
    ("Goto: Anything...", "cmd-p", PaletteCommand::GotoAnything),
    ("Goto: Symbol...", "cmd-r", PaletteCommand::GotoSymbol),
    ("Edit: Toggle Comment", "cmd-/", PaletteCommand::ToggleComment),
    ("Edit: Column Editor...", "", PaletteCommand::ColumnEditor),
    ("File: Toggle Monitoring (tail -f)", "", PaletteCommand::ToggleMonitoring),
    ("Edit: Toggle Block Comment", "cmd-alt-/", PaletteCommand::ToggleBlockComment),
    ("Edit: Duplicate Line", "cmd-shift-d", PaletteCommand::DuplicateLine),
    ("Edit: Delete Line", "ctrl-shift-k", PaletteCommand::DeleteLine),
    ("Edit: Swap Line Up", "ctrl-cmd-up", PaletteCommand::SwapLineUp),
    ("Edit: Swap Line Down", "ctrl-cmd-down", PaletteCommand::SwapLineDown),
    ("Edit: Join Lines", "cmd-j", PaletteCommand::JoinLines),
    ("Edit: Sort Lines", "f5", PaletteCommand::SortLines),
    ("Edit: Sort Lines (Case Sensitive)", "ctrl-f5", PaletteCommand::SortLinesCaseSensitive),
    ("Edit: Reverse Lines", "", PaletteCommand::ReverseLines),
    ("Edit: Remove Duplicate Lines", "", PaletteCommand::UniqueLines),
    ("Edit: Remove Empty Lines", "", PaletteCommand::RemoveEmptyLines),
    ("Edit: Convert Case: Upper Case", "cmd-k cmd-u", PaletteCommand::UpperCase),
    ("Edit: Convert Case: Lower Case", "cmd-k cmd-l", PaletteCommand::LowerCase),
    ("Edit: Convert Case: Title Case", "", PaletteCommand::TitleCase),
    ("Edit: Convert Case: Swap Case", "", PaletteCommand::SwapCase),
    ("Goto: Jump to Matching Bracket", "ctrl-m", PaletteCommand::JumpToMatchingBracket),
    ("Selection: Expand Selection to Brackets", "ctrl-shift-m", PaletteCommand::ExpandSelectionToBrackets),
    ("Selection: Expand Selection to Line", "cmd-l", PaletteCommand::ExpandSelectionToLine),
    ("Selection: Expand Selection to Indentation", "cmd-shift-j", PaletteCommand::ExpandSelectionToIndentation),
    ("Find: Use Selection for Find", "cmd-e", PaletteCommand::UseSelectionForFind),
    ("Find: Find Next", "cmd-g", PaletteCommand::FindNext),
    ("Find: Find Previous", "cmd-shift-g", PaletteCommand::FindPrevious),
    ("Find: Incremental Find", "cmd-i", PaletteCommand::IncrementalFind),
    ("View: Set Syntax...", "", PaletteCommand::SetSyntax),
    ("File: Save All", "cmd-alt-s", PaletteCommand::SaveAll),
    ("File: Close Other Tabs", "", PaletteCommand::CloseOtherTabs),
    ("File: Close Tabs to the Right", "", PaletteCommand::CloseTabsToRight),
    ("File: Close All", "", PaletteCommand::CloseAll),
    ("File: Open Recent...", "", PaletteCommand::OpenRecent),
    ("File: Clear Recent Items", "", PaletteCommand::ClearRecent),
    ("File: Rename...", "", PaletteCommand::RenameFile),
    ("File: Reveal in Side Bar", "", PaletteCommand::RevealInSidebar),
    ("File: Reveal in Finder", "", PaletteCommand::RevealInFinder),
    ("File: Copy Path", "", PaletteCommand::CopyFilePath),
    ("File: Copy Relative Path", "", PaletteCommand::CopyRelativePath),
    ("Selection: Quick Add Next", "cmd-d", PaletteCommand::QuickAddNext),
    ("Selection: Quick Skip Next", "cmd-k cmd-d", PaletteCommand::QuickSkipNext),
    ("Selection: Undo Selection", "cmd-u", PaletteCommand::UndoSelection),
    ("Selection: Select All Occurrences", "ctrl-cmd-g", PaletteCommand::SelectAllOccurrences),
    ("Selection: Split into Lines", "cmd-shift-l", PaletteCommand::SplitSelectionIntoLines),
    ("Find: In Project...", "cmd-shift-f", PaletteCommand::FindInProject),
    ("Find: Replace in Project...", "cmd-shift-h", PaletteCommand::ReplaceInProject),
    ("Find: Find in Open Files", "", PaletteCommand::FindInOpenFiles),
    ("Find: Replace in Open Files", "", PaletteCommand::ReplaceInOpenFiles),
    ("File: Reopen Closed Tab", "cmd-shift-t", PaletteCommand::ReopenClosedTab),
    ("Edit: Convert Line Endings to LF", "", PaletteCommand::ConvertLineEndingsLf),
    ("Edit: Convert Line Endings to CRLF", "", PaletteCommand::ConvertLineEndingsCrlf),
    ("Edit: Convert Indentation to Spaces", "", PaletteCommand::ConvertIndentToSpaces),
    ("Edit: Convert Indentation to Tabs", "", PaletteCommand::ConvertIndentToTabs),
    ("File: Reopen with Encoding...", "", PaletteCommand::ReopenWithEncoding),
    ("File: Open in Editor Anyway", "", PaletteCommand::OpenInEditorAnyway),
    ("View: Next Change", "ctrl-.", PaletteCommand::NextChange),
    ("View: Previous Change", "ctrl-,", PaletteCommand::PreviousChange),
    ("Bookmarks: Toggle Bookmark", "cmd-f2", PaletteCommand::ToggleBookmark),
    ("Bookmarks: Next Bookmark", "f2", PaletteCommand::NextBookmark),
    ("Bookmarks: Previous Bookmark", "shift-f2", PaletteCommand::PreviousBookmark),
    ("Bookmarks: Clear Bookmarks", "cmd-shift-f2", PaletteCommand::ClearBookmarks),
    ("Bookmarks: Go to Bookmark...", "", PaletteCommand::GotoBookmark),
    ("View: Toggle Distraction Free", "ctrl-cmd-shift-f", PaletteCommand::ToggleDistractionFree),
    ("Build: Run", "cmd-b", PaletteCommand::RunBuild),
    ("Build: Choose Build System...", "cmd-shift-b", PaletteCommand::ChooseBuild),
    ("Build: Cancel", "", PaletteCommand::CancelBuild),
    ("Build: Next Error", "f4", PaletteCommand::NextBuildError),
    ("Build: Previous Error", "shift-f4", PaletteCommand::PreviousBuildError),
    ("Build: Close Output", "", PaletteCommand::CloseBuildOutput),
    ("View: Toggle Sidebar", "cmd-k cmd-b", PaletteCommand::ToggleSidebar),
    ("Preferences: Open Settings", "cmd-,", PaletteCommand::OpenSettings),
    ("Preferences: Open Key Bindings", "", PaletteCommand::OpenKeyBindings),
    ("Preferences: Open Snippets", "", PaletteCommand::OpenSnippets),
    ("Find: In Large File", "cmd-f", PaletteCommand::FindInLargeFile),
    ("View: Layout: Single", "cmd-alt-1", PaletteCommand::SetLayout(layout::Layout::Single)),
    ("View: Layout: Columns: 2", "cmd-alt-2", PaletteCommand::SetLayout(layout::Layout::Columns(2))),
    ("View: Layout: Columns: 3", "cmd-alt-3", PaletteCommand::SetLayout(layout::Layout::Columns(3))),
    ("View: Layout: Rows: 2", "cmd-alt-8", PaletteCommand::SetLayout(layout::Layout::Rows(2))),
    ("View: Layout: Rows: 3", "cmd-alt-9", PaletteCommand::SetLayout(layout::Layout::Rows(3))),
    ("View: Layout: Grid: 4", "cmd-alt-5", PaletteCommand::SetLayout(layout::Layout::Grid)),
    ("View: Focus Group 1", "ctrl-1", PaletteCommand::FocusGroup(0)),
    ("View: Focus Group 2", "ctrl-2", PaletteCommand::FocusGroup(1)),
    ("View: Focus Group 3", "ctrl-3", PaletteCommand::FocusGroup(2)),
    ("View: Focus Group 4", "ctrl-4", PaletteCommand::FocusGroup(3)),
    ("View: Focus Next Group", "f8", PaletteCommand::FocusNextGroup),
    ("View: Focus Previous Group", "f7", PaletteCommand::FocusPreviousGroup),
    ("View: Move Tab to Group 1", "ctrl-alt-1", PaletteCommand::MoveTabToGroup(0)),
    ("View: Move Tab to Group 2", "ctrl-alt-2", PaletteCommand::MoveTabToGroup(1)),
    ("View: Move Tab to Group 3", "ctrl-alt-3", PaletteCommand::MoveTabToGroup(2)),
    ("View: Move Tab to Group 4", "ctrl-alt-4", PaletteCommand::MoveTabToGroup(3)),
    ("View: Move Tab to Next Group", "shift-f8", PaletteCommand::MoveTabToNextGroup),
    ("View: Move Tab to Previous Group", "shift-f7", PaletteCommand::MoveTabToPreviousGroup),
    ("Quit", "cmd-q", PaletteCommand::Quit),
    ("Preferences: Toggle Vi Mode", "", PaletteCommand::ToggleViMode),
    ("View: Toggle Minimap", "", PaletteCommand::ToggleMinimap),
    ("Preferences: Select Theme...", "", PaletteCommand::SelectTheme),
    ("Preferences: Select Font...", "", PaletteCommand::SelectFont),
    ("Preferences: Increase Font Size", "cmd-=", PaletteCommand::IncreaseFontSize),
    ("Preferences: Decrease Font Size", "cmd--", PaletteCommand::DecreaseFontSize),
    ("Preferences: Reset Font Size", "cmd-0", PaletteCommand::ResetFontSize),
    ("Preferences: Open Settings File (JSON)", "", PaletteCommand::OpenSettingsFile),
    ("Project: Add Folder to Project...", "", PaletteCommand::AddFolder),
    ("Project: Remove All Folders from Project", "", PaletteCommand::RemoveAllFolders),
    ("Find: Find...", "cmd-f", PaletteCommand::FindInFile),
    ("Find: Replace...", "cmd-alt-f", PaletteCommand::ReplaceInFile),
];

/// The built-in bindings for `os`, written as on macOS and translated by `keys::keys_for`.
fn builtin_key_bindings(os: keys::Os) -> Vec<KeyBinding> {
    [
        bind(os, "cmd-s", Save, None),
        bind(os, "cmd-shift-s", SaveAs, None),
        bind(os, "cmd-o", Open, None),
        bind(os, "cmd-n", NewFile, None),
        bind(os, "cmd-t", NewFile, None),
        bind(os, "cmd-w", CloseTab, None),
        bind(os, "ctrl-tab", NextTab, None),
        bind(os, "ctrl-shift-tab", PreviousTab, None),
        bind(os, "cmd-shift-]", NextTab, None),
        bind(os, "cmd-shift-[", PreviousTab, None),
        bind(os, "ctrl-shift-pageup", MoveTabLeft, None),
        bind(os, "ctrl-shift-pagedown", MoveTabRight, None),
        bind(os, "ctrl-g", GotoLine, None),
        bind(os, "cmd-alt-g", GotoLine, None),
        bind(os, "up", PromptUp, Some("Prompt > Input")),
        bind(os, "down", PromptDown, Some("Prompt > Input")),
        bind(os, "ctrl-p", PromptUp, Some("Prompt > Input")),
        bind(os, "ctrl-n", PromptDown, Some("Prompt > Input")),
        bind(os, "escape", PromptCancel, Some("Prompt > Input")),
        bind(os, "cmd-p", GotoAnything, None),
        bind(os, "cmd-shift-p", CommandPalette, None),
        bind(os, "cmd-shift-f", FindInProject, None),
        // gpui-kit binds cmd-shift-f to its Replace panel inside an editor, which would win
        // over the global binding; Sublime's keys are cmd-shift-f find in files and
        // cmd-alt-f replace.
        bind(os, "cmd-shift-f", FindInProject, Some("Input")),
        bind(os, "cmd-alt-f", gpui_kit::component::input::Replace, Some("Input")),
        // Sublime's keyboard column selection; gpui-kit's own cmd-alt-up/down stay.
        bind(os, "ctrl-shift-up", gpui_kit::base::input::AddCursorAbove, Some("Input")),
        bind(os, "ctrl-shift-down", gpui_kit::base::input::AddCursorBelow, Some("Input")),
        bind(os, "cmd-k cmd-b", ToggleSidebar, None),
        bind(os, "cmd-,", OpenSettings, None),
        bind(os, "escape", CloseSettings, Some("SettingsScreen")),
        bind(os, "cmd-shift-h", ReplaceInProject, None),
        bind(os, "cmd-shift-t", ReopenClosedTab, None),
        bind(os, "ctrl-cmd-shift-f", ToggleDistractionFree, None),
        bind(os, "cmd-r", GotoSymbol, None),
        bind(os, "cmd-/", ToggleComment, None),
        bind(os, "cmd-alt-/", ToggleBlockComment, None),
        bind(os, "cmd-shift-d", DuplicateLine, None),
        bind(os, "ctrl-shift-k", DeleteLine, None),
        bind(os, "ctrl-cmd-up", SwapLineUp, None),
        bind(os, "ctrl-cmd-down", SwapLineDown, None),
        bind(os, "cmd-j", JoinLines, None),
        bind(os, "f5", SortLines, None),
        bind(os, "ctrl-f5", SortLinesCaseSensitive, None),
        bind(os, "cmd-k cmd-u", UpperCase, None),
        bind(os, "cmd-k cmd-l", LowerCase, None),
        bind(os, "ctrl-m", JumpToMatchingBracket, None),
        bind(os, "ctrl-shift-m", ExpandSelectionToBrackets, None),
        bind(os, "cmd-l", ExpandSelectionToLine, None),
        bind(os, "cmd-shift-j", ExpandSelectionToIndentation, None),
        bind(os, "cmd-e", UseSelectionForFind, None),
        bind(os, "cmd-g", FindNext, None),
        bind(os, "cmd-shift-g", FindPrevious, None),
        bind(os, "cmd-i", IncrementalFind, None),
        bind(os, "cmd-alt-s", SaveAll, None),
        bind(os, "cmd-d", QuickAddNext, None),
        bind(os, "cmd-k cmd-d", QuickSkipNext, None),
        bind(os, "cmd-u", UndoSelection, None),
        bind(os, "ctrl-cmd-g", SelectAllOccurrences, None),
        bind(os, "cmd-shift-l", SplitSelectionIntoLines, None),
        bind(os, "cmd-b", RunBuild, None),
        bind(os, "cmd-shift-b", ChooseBuild, None),
        bind(os, "f4", NextBuildError, None),
        bind(os, "shift-f4", PreviousBuildError, None),
        bind(os, "ctrl-.", NextChange, None),
        bind(os, "ctrl-,", PreviousChange, None),
        bind(os, "cmd-q", Quit, None),
        bind(os, "cmd-h", HideApp, None),
        bind(os, "cmd-alt-h", HideOtherApps, None),
        bind(os, "tab", ExpandSnippet, Some("Input")),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// One binding written as on macOS, with its keys on `os`; None when it has none there.
fn bind<A: Action>(os: keys::Os, mac: &'static str, action: A, context: Option<&'static str>) -> Option<KeyBinding> {
    keys::keys_for(mac, os).map(|keys| KeyBinding::new(keys, action, context))
}

/// Key bindings of the split-pane, font-size and bookmark commands, taken from the shortcut column of
/// `COMMANDS` so the palette shows what is bound. They go through `RunCommand`, as custom bindings do.
/// Shifted digits are avoided on purpose: macOS reports ctrl-shift-1 as `ctrl-!` on a US
/// layout (and as something else on others), so Sublime's ctrl-shift-N cannot be matched
/// reliably; ctrl-alt-N moves a tab instead.
fn group_key_bindings(os: keys::Os) -> Vec<KeyBinding> {
    COMMANDS
        .iter()
        .enumerate()
        .filter(|(_, (_, keys, command))| {
            !keys.is_empty()
                && matches!(
                    command,
                    PaletteCommand::SetLayout(_)
                        | PaletteCommand::FocusGroup(_)
                        | PaletteCommand::MoveTabToGroup(_)
                        | PaletteCommand::FocusNextGroup
                        | PaletteCommand::FocusPreviousGroup
                        | PaletteCommand::MoveTabToNextGroup
                        | PaletteCommand::MoveTabToPreviousGroup
                        | PaletteCommand::IncreaseFontSize
                        | PaletteCommand::DecreaseFontSize
                        | PaletteCommand::ResetFontSize
                        | PaletteCommand::ToggleBookmark
                        | PaletteCommand::NextBookmark
                        | PaletteCommand::PreviousBookmark
                        | PaletteCommand::ClearBookmarks
                )
        })
        .filter_map(|(index, (_, mac, _))| keys::keys_for(mac, os).map(|keys| KeyBinding::new(keys, RunCommand { index }, None)))
        .collect()
}

enum PaletteTarget {
    File(PathBuf, Option<u32>),
    /// This line (1-based) of the tab with this id.
    Tab(u64, u32),
    Message,
    ApplyReplace,
    /// Runs the Column Editor with the palette's text.
    ColumnInsert,
    Encoding(Encoding),
    Build(build::BuildSystem, PathBuf),
    Command(PaletteCommand),
    /// Writes this value of this key to the user's settings file.
    Setting(&'static str, serde_json::Value),
    /// Highlights the active tab with this language key.
    Syntax(String),
    /// Adds this folder to the window.
    Folder(PathBuf),
}

struct PaletteItem {
    label: String,
    hint: String,
    target: PaletteTarget,
}

struct Palette {
    mode: PaletteMode,
    query: String,
    items: Vec<PaletteItem>,
    matches: Vec<usize>,
    selected: usize,
    /// The project's files for Goto Anything, find and replace.
    files: Vec<ListedFile>,
    /// For Replace mode: every file whose text would change, with the new text.
    plan: Vec<(PathBuf, String)>,
    /// For the Column Editor: how many lines it would change, and at which column.
    column: (usize, usize),
    /// For Find and Replace in Open Files: the editor tabs' text when the palette opened.
    tabs: Vec<OpenText>,
    /// For Replace in Open Files: every tab whose text would change, with the new text.
    tab_plan: Vec<(u64, String)>,
    input: Entity<InputState>,
    _subscription: Subscription,
}

const PALETTE_ROWS: usize = 10;
const MAX_LISTED_FILES: usize = 20_000;
const MAX_WALK_DEPTH: usize = 10;

/// Subsequence match, case-insensitive. Consecutive letters and letters that start a path
/// segment score higher, and shorter paths win ties. Returns None when the query is not a
/// subsequence of the text.
fn fuzzy_score(query: &str, text: &str) -> Option<i64> {
    if query.is_empty() {
        return Some(0);
    }
    let text: Vec<char> = text.chars().collect();
    let mut score = 0i64;
    let mut position = 0usize;
    let mut previous_match: Option<usize> = None;
    for wanted in query.chars().flat_map(char::to_lowercase) {
        let found = (position..text.len()).find(|&index| {
            text[index].to_lowercase().next() == Some(wanted)
        })?;
        score += 10;
        if previous_match.is_some_and(|previous| previous + 1 == found) {
            score += 15;
        }
        if found == 0 || matches!(text[found - 1], '/' | '_' | '-' | '.' | ' ') {
            score += 12;
        }
        previous_match = Some(found);
        position = found + 1;
    }
    Some(score * 100 - text.len() as i64)
}

/// Project root for Goto Anything: the nearest ancestor with a `.git` directory, otherwise
/// the directory of the active file, otherwise the working directory.
fn project_root(active_file: Option<&Path>) -> Option<PathBuf> {
    let start = match active_file.and_then(Path::parent) {
        Some(directory) => directory.to_path_buf(),
        None => std::env::current_dir().ok()?,
    };
    let root = start
        .ancestors()
        .take(8)
        .find(|candidate| candidate.join(".git").exists() || candidate.join(PROJECT_FILE).is_file())
        .map(Path::to_path_buf)
        .unwrap_or(start);
    (root.parent().is_some()).then_some(root)
}

/// Files git would show (tracked plus untracked, minus everything ignored), so `.gitignore`
/// is respected including nested ones. None when the folder is not a git work tree or the
/// `git` binary is missing, and the caller falls back to walking the directory.
fn list_git_files(root: &Path) -> Option<Vec<PathBuf>> {
    if !root.join(".git").exists() {
        return None;
    }
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let mut files: Vec<PathBuf> = output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
        .filter_map(|entry| std::str::from_utf8(entry).ok())
        .map(PathBuf::from)
        .filter(|path| !path.components().any(|part| is_hidden_name(&part.as_os_str().to_string_lossy())))
        .filter(|path| root.join(path).is_file())
        .take(MAX_LISTED_FILES)
        .collect();
    files.sort();
    files.dedup();
    Some(files)
}

/// Folders the plain directory walk does not enter (build output and dependencies).
const SKIPPED_DIRS: &[&str] = &["target", "node_modules", "build", "dist", ".git"];

/// Folders under `root` that hold no listed file (empty, or holding only empty folders), for
/// the sidebar. In a git work tree they come from `git ls-files --others --directory`, which
/// names the top of a chain of empty folders and skips ignored ones; the folders inside such a
/// chain are walked. Elsewhere every folder is walked. The project's exclude patterns apply.
fn empty_dirs(root: &Path, files: &[PathBuf]) -> Vec<PathBuf> {
    const MAX_DIRS: usize = 2_000;
    let with_files: std::collections::HashSet<&Path> = files.iter().flat_map(|file| file.ancestors().skip(1)).collect();
    let skipped = |name: &str| is_hidden_name(name) || SKIPPED_DIRS.contains(&name);
    // Every folder under `dir` (relative to the root), depth-limited, skipping as list_files does.
    let walk = |start: PathBuf, out: &mut Vec<PathBuf>| {
        let mut pending = vec![(start, 0usize)];
        while let Some((dir, depth)) = pending.pop() {
            let Ok(entries) = std::fs::read_dir(root.join(&dir)) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if skipped(&name) || !entry.file_type().is_ok_and(|kind| kind.is_dir()) || out.len() >= MAX_DIRS {
                    continue;
                }
                let relative = dir.join(&name);
                out.push(relative.clone());
                if depth < MAX_WALK_DEPTH {
                    pending.push((relative, depth + 1));
                }
            }
        }
    };
    let mut found = Vec::new();
    let git = root.join(".git").exists().then(|| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["ls-files", "-z", "--others", "--directory", "--exclude-standard"])
            .output()
            .ok()
            .filter(|output| output.status.success())
    });
    match git {
        Some(Some(output)) => {
            for entry in output.stdout.split(|byte| *byte == 0).filter_map(|entry| std::str::from_utf8(entry).ok()) {
                let Some(dir) = entry.strip_suffix('/') else {
                    continue;
                };
                let dir = PathBuf::from(dir);
                if with_files.contains(dir.as_path()) || dir.components().any(|part| skipped(&part.as_os_str().to_string_lossy())) {
                    continue;
                }
                found.push(dir.clone());
                walk(dir, &mut found);
            }
        }
        Some(None) => {}
        None => walk(PathBuf::new(), &mut found),
    }
    found.retain(|dir| !with_files.contains(dir.as_path()));
    if let Some(config) = load_project_at(root) {
        found.retain(|dir| {
            let shown = format!("{}/", platform::slashed(dir));
            !config.exclude.iter().any(|pattern| file_pattern_matches(pattern, &shown))
        });
    }
    found.sort();
    found.dedup();
    found.truncate(MAX_DIRS);
    found
}

/// Names left out of the file list, as Sublime's default `folder_exclude_patterns` and
/// `file_exclude_patterns` leave them out of its sidebar. Other dot files are listed.
fn is_hidden_name(name: &str) -> bool {
    matches!(name, ".git" | ".svn" | ".hg" | "CVS" | ".Trash" | ".DS_Store")
}

fn list_files(root: &Path) -> Vec<PathBuf> {
    if let Some(files) = list_git_files(root) {
        return files;
    }
    const SKIPPED: &[&str] = SKIPPED_DIRS;
    let mut files = Vec::new();
    let mut pending = vec![(root.to_path_buf(), 0usize)];
    while let Some((directory, depth)) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_hidden_name(&name) {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if depth < MAX_WALK_DEPTH && !SKIPPED.contains(&name.as_str()) {
                    pending.push((entry.path(), depth + 1));
                }
            } else if kind.is_file() {
                if let Ok(relative) = entry.path().strip_prefix(root) {
                    files.push(relative.to_path_buf());
                }
                if files.len() >= MAX_LISTED_FILES {
                    return files;
                }
            }
        }
    }
    files
}

const MAX_SEARCH_RESULTS: usize = 200;
const MAX_SEARCH_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_SEARCH_TOTAL_BYTES: u64 = 64 * 1024 * 1024;

/// Case-insensitive substring search over the project's files. Files over 2 MB or that are not
/// valid UTF-8 are skipped, and the scan stops after 64 MB or 200 hits.
/// Parses the find part of a project search or replace. Prefixes, in any order and
/// combination: `re:` regular expression, `case:` case-sensitive, `word:` whole word. Without
/// `re:` the rest is plain text. Returns the compiled matcher and whether it is a regex.
fn parse_find(query: &str) -> Result<(regex::Regex, bool), String> {
    let (mut rest, mut is_regex, mut case_sensitive, mut whole_word) = (query, false, false, false);
    loop {
        if let Some(after) = rest.strip_prefix("re:") {
            (rest, is_regex) = (after, true);
        } else if let Some(after) = rest.strip_prefix("case:") {
            (rest, case_sensitive) = (after, true);
        } else if let Some(after) = rest.strip_prefix("word:") {
            (rest, whole_word) = (after, true);
        } else {
            break;
        }
    }
    if rest.is_empty() {
        return Err("type something after the prefix".to_owned());
    }
    let body = if is_regex { rest.to_owned() } else { regex::escape(rest) };
    let body = if whole_word { format!(r"\b(?:{body})\b") } else { body };
    let flags = if case_sensitive { "" } else { "(?i)" };
    let regex = regex::Regex::new(&format!("{flags}{body}")).map_err(|error| {
        let text = error.to_string();
        text.lines().last().unwrap_or("invalid pattern").to_owned()
    })?;
    Ok((regex, is_regex))
}

/// The project folders kept in a session file: the ones that still exist, once each. A file
/// without the key (older nanosub) gives none.
fn session_folders(session: &serde_json::Value) -> Vec<PathBuf> {
    session_paths(session, "folders", true)
}

/// The paths listed under `key` in the session that still exist (as folders, or as files),
/// each once, in order.
fn session_paths(session: &serde_json::Value, key: &str, folders: bool) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = Vec::new();
    for path in session[key].as_array().into_iter().flatten().filter_map(|value| value.as_str()) {
        let path = PathBuf::from(path);
        let exists = if folders { path.is_dir() } else { path.is_file() };
        if exists && !paths.contains(&path) {
            paths.push(path);
        }
    }
    paths
}

/// Shows a path with the home folder as `~`.
fn tilde_path(path: &Path) -> String {
    match std::env::var_os("HOME").map(PathBuf::from) {
        Some(home) if path.starts_with(&home) => format!("~/{}", path.strip_prefix(&home).unwrap_or(path).display()),
        _ => path.display().to_string(),
    }
}

/// The rows of File: Open Recent: files first (most recent first), then folders, each
/// labelled by name with where it is as the hint.
fn recent_items(files: &[PathBuf], folders: &[PathBuf]) -> Vec<PaletteItem> {
    let name = |path: &Path| path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned());
    // Long places keep their end, which tells more than their start.
    let place = |path: &Path| {
        let place = path.parent().map(tilde_path).unwrap_or_default();
        let count = place.chars().count();
        if count > 48 { format!("\u{2026}{}", place.chars().skip(count - 47).collect::<String>()) } else { place }
    };
    files
        .iter()
        .map(|path| PaletteItem { label: name(path), hint: place(path), target: PaletteTarget::File(path.clone(), None) })
        .chain(folders.iter().map(|path| PaletteItem {
            label: format!("{}/", name(path)),
            hint: format!("folder in {}", place(path)),
            target: PaletteTarget::Folder(path.clone()),
        }))
        .collect()
}

/// A project file as the palette lists it: the path, and the label shown (relative to its
/// folder, prefixed with the folder's name when the project has more than one folder).
#[derive(Clone, Debug, PartialEq)]
struct ListedFile {
    label: String,
    path: PathBuf,
}

/// The files of every project folder, each listed once (folders may nest or overlap), at
/// most `MAX_LISTED_FILES` in all. Two folders with the same name get their parent's name
/// too, so `a/src/x.rs` and `b/src/x.rs` can be told apart.
fn listed_files(folders: &[PathBuf]) -> Vec<ListedFile> {
    let prefix = |folder: &Path| -> String {
        if folders.len() < 2 {
            return String::new();
        }
        let name = |path: &Path| path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let shared = folders.iter().filter(|other| name(other) == name(folder)).count() > 1;
        match (shared, folder.parent()) {
            (true, Some(parent)) => format!("{}/{}/", name(parent), name(folder)),
            _ => format!("{}/", name(folder)),
        }
    };
    let mut seen = std::collections::HashSet::new();
    let mut listed = Vec::new();
    for folder in folders {
        let prefix = prefix(folder);
        for relative in project_files(folder) {
            let path = folder.join(&relative);
            if listed.len() >= MAX_LISTED_FILES {
                return listed;
            }
            if seen.insert(path.clone()) {
                listed.push(ListedFile { label: format!("{prefix}{}", platform::slashed(&relative)), path });
            }
        }
    }
    listed
}

/// Adds a row for every line of `text` that `matcher` matches, labelled `label:line`, until
/// `results` holds `MAX_SEARCH_RESULTS`. Returns false once it is full.
fn search_lines(text: &str, matcher: &regex::Regex, label: &str, open: impl Fn(u32) -> PaletteTarget, results: &mut Vec<PaletteItem>) -> bool {
    for (index, line) in text.lines().enumerate() {
        if matcher.is_match(line) {
            let snippet: String = line.trim().chars().take(70).collect();
            results.push(PaletteItem { label: format!("{label}:{}", index + 1), hint: snippet, target: open(index as u32 + 1) });
            if results.len() >= MAX_SEARCH_RESULTS {
                return false;
            }
        }
    }
    true
}

fn cannot_search(message: String) -> Vec<PaletteItem> {
    vec![PaletteItem { label: format!("Cannot search: {message}"), hint: String::new(), target: PaletteTarget::Message }]
}

fn search_project(files: &[ListedFile], query: &str) -> Vec<PaletteItem> {
    let matcher = match parse_find(query) {
        Ok((regex, _)) => regex,
        Err(message) => return cannot_search(message),
    };
    let mut results = Vec::new();
    let mut scanned = 0u64;
    for file in files {
        let path = file.path.clone();
        let Ok(metadata) = std::fs::metadata(&path) else {
            continue;
        };
        if metadata.len() > MAX_SEARCH_FILE_BYTES {
            continue;
        }
        scanned += metadata.len();
        if scanned > MAX_SEARCH_TOTAL_BYTES {
            break;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if !search_lines(&text, &matcher, &file.label, |line| PaletteTarget::File(path.clone(), Some(line)), &mut results) {
            break;
        }
    }
    results
}

/// An open tab as Find in Open Files sees it: its id, its label in result rows and its
/// current text (unsaved edits included).
struct OpenText {
    id: u64,
    label: String,
    text: String,
}

/// Notepad++'s Find All in All Opened Documents: the same search as Find in Project over the
/// tabs' text as it is in the editor, saved or not, untitled tabs included.
fn search_open(tabs: &[OpenText], query: &str) -> Vec<PaletteItem> {
    let matcher = match parse_find(query) {
        Ok((regex, _)) => regex,
        Err(message) => return cannot_search(message),
    };
    let mut results = Vec::new();
    for tab in tabs {
        if !search_lines(&tab.text, &matcher, &tab.label, |line| PaletteTarget::Tab(tab.id, line), &mut results) {
            break;
        }
    }
    results
}

/// The offset in `new` at the same line and column (in bytes, kept inside the line and on a
/// character boundary) as `offset` in `old`, so a cursor stays put when other lines change.
fn same_place(old: &str, offset: usize, new: &str) -> usize {
    let offset = offset.min(old.len());
    let line = old[..offset].matches('\n').count();
    let column = offset - old[..offset].rfind('\n').map_or(0, |at| at + 1);
    let start = new.match_indices('\n').nth(line.wrapping_sub(1)).map_or(if line == 0 { 0 } else { new.len() }, |(at, _)| at + 1);
    let end = new[start..].find('\n').map_or(new.len(), |at| start + at);
    let mut at = (start + column).min(end);
    while !new.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// A parsed `find => replacement` query.
struct Replacer {
    regex: regex::Regex,
    literal: bool,
    replacement: String,
}

impl Replacer {
    /// Parses the query, or gives the message row to show instead.
    fn parse(query: &str) -> Result<Self, String> {
        let Some((find, replacement)) = query.split_once(" => ") else {
            return Err("Type: find => replacement  (find may start with re: case: word:)".to_owned());
        };
        if find.is_empty() {
            return Err("Type what to find before ' => '".to_owned());
        }
        let (regex, is_regex) = parse_find(find).map_err(|error| format!("Cannot search: {error}"))?;
        if regex.is_match("") {
            return Err("The pattern matches empty text; make it more specific".to_owned());
        }
        Ok(Self { regex, literal: !is_regex, replacement: replacement.to_owned() })
    }

    fn replace_line(&self, line: &str) -> String {
        if self.literal {
            self.regex.replace_all(line, regex::NoExpand(&self.replacement)).into_owned()
        } else {
            self.regex.replace_all(line, self.replacement.as_str()).into_owned()
        }
    }

    /// The text with every match replaced line by line (line endings kept as they are) and
    /// how many matches there were; None when nothing matched. Adds a preview row per changed
    /// line to `rows` while it holds fewer than `MAX_SEARCH_RESULTS`.
    fn replace_text(&self, text: &str, label: &str, open: impl Fn(u32) -> PaletteTarget, rows: &mut Vec<PaletteItem>) -> Option<(String, usize)> {
        let mut matches = 0usize;
        let mut new_text = String::with_capacity(text.len());
        for (index, raw) in text.split_inclusive('\n').enumerate() {
            let (content, ending) = match raw.strip_suffix("\r\n") {
                Some(content) => (content, "\r\n"),
                None => match raw.strip_suffix('\n') {
                    Some(content) => (content, "\n"),
                    None => (raw, ""),
                },
            };
            let count = self.regex.find_iter(content).count();
            if count == 0 {
                new_text.push_str(raw);
                continue;
            }
            matches += count;
            let replaced = self.replace_line(content);
            if rows.len() < MAX_SEARCH_RESULTS {
                let snippet: String = replaced.trim().chars().take(70).collect();
                rows.push(PaletteItem { label: format!("{label}:{}", index + 1), hint: snippet, target: open(index as u32 + 1) });
            }
            new_text.push_str(&replaced);
            new_text.push_str(ending);
        }
        (matches > 0).then_some((new_text, matches))
    }
}

fn message_row(text: String) -> Vec<PaletteItem> {
    vec![PaletteItem { label: text, hint: String::new(), target: PaletteTarget::Message }]
}

/// The summary row that applies a replace, followed by the preview rows.
fn replace_rows(total: usize, places: usize, place: &str, hint: &str, rows: Vec<PaletteItem>) -> Vec<PaletteItem> {
    let mut items = vec![PaletteItem {
        label: format!("Replace {total} match(es) in {places} {place}  \u{2014} press Enter to apply"),
        hint: hint.to_owned(),
        target: PaletteTarget::ApplyReplace,
    }];
    items.extend(rows);
    items
}

/// Builds the replace preview. The query is `find => replacement`; `find` may start with `re:`
/// for a case-insensitive regular expression whose replacement can use `$1`. Plain text is
/// matched case-insensitively and replaced literally. Line endings are kept as they are.
fn plan_replace(
    files: &[ListedFile],
    query: &str,
) -> (Vec<PaletteItem>, Vec<(PathBuf, String)>) {
    let replacer = match Replacer::parse(query) {
        Ok(replacer) => replacer,
        Err(message) => return (message_row(message), Vec::new()),
    };
    let mut rows = Vec::new();
    let mut plan = Vec::new();
    let mut total_matches = 0usize;
    let mut scanned = 0u64;
    for file in files {
        let path = file.path.clone();
        let Ok(metadata) = std::fs::metadata(&path) else {
            continue;
        };
        if metadata.len() > MAX_SEARCH_FILE_BYTES {
            continue;
        }
        scanned += metadata.len();
        if scanned > MAX_SEARCH_TOTAL_BYTES {
            break;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if let Some((new_text, matches)) = replacer.replace_text(&text, &file.label, |line| PaletteTarget::File(path.clone(), Some(line)), &mut rows) {
            total_matches += matches;
            plan.push((path, new_text));
        }
    }
    if plan.is_empty() {
        return (message_row("No matches".to_owned()), plan);
    }
    let items = replace_rows(total_matches, plan.len(), "file(s)", "files open in a tab are skipped", rows);
    (items, plan)
}

/// Notepad++'s Replace All in All Opened Documents: the replace preview over the tabs' text
/// as it is in the editor. Applying it edits the tabs (one undo step each) and saves nothing.
fn plan_replace_open(tabs: &[OpenText], query: &str) -> (Vec<PaletteItem>, Vec<(u64, String)>) {
    let replacer = match Replacer::parse(query) {
        Ok(replacer) => replacer,
        Err(message) => return (message_row(message), Vec::new()),
    };
    let mut rows = Vec::new();
    let mut plan = Vec::new();
    let mut total_matches = 0usize;
    for tab in tabs {
        if let Some((new_text, matches)) = replacer.replace_text(&tab.text, &tab.label, |line| PaletteTarget::Tab(tab.id, line), &mut rows) {
            total_matches += matches;
            plan.push((tab.id, new_text));
        }
    }
    if plan.is_empty() {
        return (message_row("No matches".to_owned()), plan);
    }
    let items = replace_rows(total_matches, plan.len(), "tab(s)", "edits the tabs; nothing is saved", rows);
    (items, plan)
}

/// `.nanosub-project` at a project's root: `exclude_patterns`, `include_patterns` (file
/// patterns in Sublime's syntax) and `settings` (editor settings only).
struct ProjectConfig {
    build_systems: Vec<build::BuildSystem>,
    exclude: Vec<String>,
    include: Vec<String>,
    settings: serde_json::Value,
}

const PROJECT_FILE: &str = ".nanosub-project";

fn load_project_at(root: &Path) -> Option<ProjectConfig> {
    let text = std::fs::read_to_string(root.join(PROJECT_FILE)).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let strings = |key: &str| -> Vec<String> {
        value[key]
            .as_array()
            .map(|items| items.iter().filter_map(|item| item.as_str().map(str::to_owned)).collect())
            .unwrap_or_default()
    };
    Some(ProjectConfig {
        build_systems: build::from_project_json(&value),
        exclude: strings("exclude_patterns"),
        include: strings("include_patterns"),
        settings: value["settings"].clone(),
    })
}

/// The project that contains `path`: the nearest ancestor holding a `.nanosub-project` file.
fn load_project(path: &Path) -> Option<ProjectConfig> {
    path.ancestors()
        .skip(1)
        .take(12)
        .find(|candidate| candidate.join(PROJECT_FILE).is_file())
        .and_then(load_project_at)
}

/// `*` matches any run of characters and `?` exactly one.
fn glob_match(pattern: &[char], text: &[char]) -> bool {
    match pattern.split_first() {
        None => text.is_empty(),
        Some(('*', rest)) => (0..=text.len()).any(|skip| glob_match(rest, &text[skip..])),
        Some(('?', rest)) => !text.is_empty() && glob_match(rest, &text[1..]),
        Some((literal, rest)) => text.first() == Some(literal) && glob_match(rest, &text[1..]),
    }
}

fn glob(pattern: &str, text: &str) -> bool {
    glob_match(&pattern.chars().collect::<Vec<_>>(), &text.chars().collect::<Vec<_>>())
}

/// Sublime's file patterns, as documented: without a `/` the pattern is matched against the
/// name only (for a pattern ending in `/`, against any folder name on the way); with a `/` it
/// is matched against the whole path, where `*` also crosses `/`; a trailing `/` means a folder
/// and everything in it; a leading `//` anchors the pattern at the project root.
fn file_pattern_matches(pattern: &str, relative: &str) -> bool {
    let (pattern, anchored) = match pattern.strip_prefix("//") {
        Some(rest) => (rest, true),
        None => (pattern, false),
    };
    let (pattern, directory) = match pattern.strip_suffix('/') {
        Some(rest) => (rest, true),
        None => (pattern, false),
    };
    if pattern.is_empty() {
        return false;
    }
    let parts: Vec<&str> = relative.split('/').collect();
    let (name, folders) = parts.split_last().map_or(("", &parts[..0]), |(name, folders)| (*name, folders));
    if !anchored && !pattern.contains('/') {
        return if directory {
            folders.iter().any(|folder| glob(pattern, folder))
        } else {
            glob(pattern, name)
        };
    }
    if directory {
        // Any leading run of folders that matches the whole pattern.
        (1..=folders.len()).any(|count| glob(pattern, &folders[..count].join("/")))
    } else {
        glob(pattern, relative) || (!anchored && relative.ends_with(&format!("/{pattern}")))
    }
}

fn project_filter(config: &ProjectConfig, relative: &Path) -> bool {
    let relative = platform::slashed(relative);
    if config.exclude.iter().any(|pattern| file_pattern_matches(pattern, &relative)) {
        return false;
    }
    config.include.is_empty()
        || config.include.iter().any(|pattern| file_pattern_matches(pattern, &relative))
}

/// The files of a project, with its include and exclude patterns applied.
fn project_files(root: &Path) -> Vec<PathBuf> {
    let files = list_files(root);
    match load_project_at(root) {
        Some(config) => files.into_iter().filter(|file| project_filter(&config, file)).collect(),
        None => files,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum GitStatus {
    Modified,
    Added,
    Untracked,
    Deleted,
    Renamed,
    Conflict,
}

impl GitStatus {
    fn badge(self) -> &'static str {
        match self {
            GitStatus::Modified => "M",
            GitStatus::Added => "A",
            GitStatus::Untracked => "U",
            GitStatus::Deleted => "D",
            GitStatus::Renamed => "R",
            GitStatus::Conflict => "!",
        }
    }

    fn color(self, dark: bool) -> Hsla {
        for_mode(match self {
            GitStatus::Modified | GitStatus::Renamed => hsla(0.09, 0.85, 0.42, 1.0),
            GitStatus::Added | GitStatus::Untracked => hsla(0.36, 0.6, 0.38, 1.0),
            GitStatus::Deleted => hsla(0.0, 0.7, 0.45, 1.0),
            GitStatus::Conflict => hsla(0.83, 0.65, 0.45, 1.0),
        }, dark)
    }
}

/// A fixed status colour, chosen for a light background, made lighter on a dark one so it
/// keeps about the same contrast.
fn for_mode(color: Hsla, dark: bool) -> Hsla {
    if dark { Hsla { l: (color.l + 0.2).min(0.75), ..color } } else { color }
}

/// Parses `git status --porcelain=v1 -z` output. Paths are relative to the work tree's top;
/// `prefix` (like `src/`, empty at the top) is stripped, and paths outside it are dropped.
fn parse_porcelain(output: &[u8], prefix: &str) -> std::collections::HashMap<PathBuf, GitStatus> {
    let mut statuses = std::collections::HashMap::new();
    let mut fields = output.split(|byte| *byte == 0).filter(|field| !field.is_empty());
    while let Some(field) = fields.next() {
        if field.len() < 4 || field[2] != b' ' {
            continue;
        }
        let (index, tree) = (field[0], field[1]);
        let Ok(path) = std::str::from_utf8(&field[3..]) else {
            continue;
        };
        if matches!(index, b'R' | b'C') {
            fields.next(); // the path it was renamed or copied from
        }
        let status = match (index, tree) {
            (b'?', b'?') => GitStatus::Untracked,
            (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D') => GitStatus::Conflict,
            (b'D', _) | (_, b'D') => GitStatus::Deleted,
            (b'R', _) | (_, b'R') => GitStatus::Renamed,
            (b'A', _) => GitStatus::Added,
            _ => GitStatus::Modified,
        };
        if let Some(relative) = path.strip_prefix(prefix) {
            statuses.insert(PathBuf::from(relative), status);
        }
    }
    statuses
}

/// Changed paths of the work tree around `root`, relative to `root`. None when `root` is not in
/// a git work tree or `git` is not available.
fn git_statuses(root: &Path) -> Option<std::collections::HashMap<PathBuf, GitStatus>> {
    let run = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .output()
            .ok()
            .filter(|output| output.status.success())
    };
    let prefix = String::from_utf8(run(&["rev-parse", "--show-prefix"])?.stdout).ok()?;
    let output = run(&["status", "--porcelain=v1", "-z", "--untracked-files=all"])?;
    Some(parse_porcelain(&output.stdout, prefix.trim()))
}

/// The columns of a `rulers` setting: whole numbers from 1 to 1000, in order, once each.
fn parse_rulers(values: &[serde_json::Value]) -> Vec<usize> {
    let mut rulers: Vec<usize> = values.iter().filter_map(|value| value.as_u64()).filter(|column| (1..=1000).contains(column)).map(|column| column as usize).collect();
    rulers.sort_unstable();
    rulers.dedup();
    rulers
}

/// `rulers` as typed on the settings screen: "80, 120" (commas or spaces).
fn rulers_from_text(text: &str) -> Vec<usize> {
    let values: Vec<serde_json::Value> = text
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter_map(|part| part.trim().parse::<u64>().ok())
        .map(serde_json::Value::from)
        .collect();
    parse_rulers(&values)
}

/// User settings from `settings.json` next to the session file. Unknown keys and values of the
/// wrong type are ignored, so a half-edited file never stops the editor from starting.
#[derive(Clone)]
struct Settings {
    font_size: Option<f32>,
    font_family: Option<String>,
    tab_size: usize,
    translate_tabs_to_spaces: bool,
    word_wrap: bool,
    line_numbers: bool,
    show_whitespace: bool,
    theme: String,
    trim_trailing_white_space_on_save: bool,
    ensure_newline_at_eof_on_save: bool,
    hot_exit: bool,
    sidebar_on_right: bool,
    /// New tabs go right after the active one (Sublime's default) rather than at the end.
    open_tabs_after_current: bool,
    default_line_ending: &'static str,
    detect_indentation: bool,
    mini_diff: bool,
    auto_complete: bool,
    parallel_parse: bool,
    theme_file: Option<PathBuf>,
    /// Files this size or larger open in the read-only viewer; 0 turns the viewer off.
    large_file_threshold_mb: u64,
    /// Vi-style modal editing (see `vi.rs`); off unless the settings file turns it on.
    vi_mode: bool,
    /// The minimap strip at the right of each editor pane (see `minimap.rs`); off by default.
    minimap: bool,
    /// Sublime's `highlight_line`: a background on the cursor's line. On by default here, as
    /// in Notepad++ (Sublime's default is off).
    highlight_line: bool,
    /// Sublime's `rulers`: vertical lines at these columns.
    rulers: Vec<usize>,
    /// Sublime's `match_selection`: highlight the other places where the word at the cursor
    /// or the selected text appears.
    match_selection: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            font_size: None,
            font_family: None,
            tab_size: 4,
            translate_tabs_to_spaces: true,
            word_wrap: false,
            line_numbers: true,
            show_whitespace: false,
            theme: "light".to_owned(),
            trim_trailing_white_space_on_save: false,
            ensure_newline_at_eof_on_save: false,
            hot_exit: true,
            sidebar_on_right: false,
            open_tabs_after_current: true,
            default_line_ending: "LF",
            detect_indentation: true,
            mini_diff: true,
            auto_complete: true,
            parallel_parse: true,
            theme_file: None,
            large_file_threshold_mb: 16,
            vi_mode: false,
            minimap: false,
            highlight_line: true,
            rulers: Vec::new(),
            match_selection: true,
        }
    }
}

/// The values the `theme` setting takes, with the name Preferences: Select Theme shows.
const THEME_CHOICES: &[(&str, &str)] = &[
    ("light", "Light"),
    ("dark", "Dark"),
    ("system", "System (follow the macOS appearance)"),
    ("foxberry", "Foxberry (light)"),
    ("foxberry-contrast", "Foxberry Contrast (light)"),
];

/// Foxberry, converted from its Zed theme (see `src/themes/FOXBERRY-LICENSE.md`).
const FOXBERRY_THEMES: &str = include_str!("themes/foxberry.json");

/// The bundled theme a `theme` value names, if it names one rather than a built-in mode.
fn bundled_theme(name: &str) -> Option<ThemeConfig> {
    let wanted = match name {
        "foxberry" => "Foxberry",
        "foxberry-contrast" => "Foxberry Contrast",
        _ => return None,
    };
    serde_json::from_str::<ThemeSet>(FOXBERRY_THEMES)
        .ok()?
        .themes
        .into_iter()
        .find(|theme| theme.name.as_ref() == wanted)
}

/// The settings file text with `key` set to `value`, every other key kept as it was and in
/// its place. `text` is the file's current text (None when there is no file yet, which starts
/// from the defaults). A file that is not a JSON object is refused rather than overwritten.
fn set_setting(text: Option<&str>, key: &str, value: serde_json::Value) -> Result<String, String> {
    let text = text.filter(|text| !text.trim().is_empty()).unwrap_or(DEFAULT_SETTINGS_JSON);
    let mut root: serde_json::Value = serde_json::from_str(text)
        .map_err(|error| format!("The settings file is not valid JSON ({error}). Fix or delete it first; nothing was changed."))?;
    let object = root
        .as_object_mut()
        .ok_or_else(|| "The settings file is not a JSON object. Fix or delete it first; nothing was changed.".to_owned())?;
    object.insert(key.to_owned(), value);
    let mut out = serde_json::to_string_pretty(&root).map_err(|error| error.to_string())?;
    out.push('\n');
    Ok(out)
}

/// The next font size after `current` (`step` of +1 or -1), kept to what `font_size` accepts.
fn step_font_size(current: f32, step: f32) -> f32 {
    (current.round() + step).clamp(6.0, 72.0)
}

const DEFAULT_SETTINGS_JSON: &str = "{\n  \"font_size\": null,\n  \"font_family\": null,\n  \"tab_size\": 4,\n  \"translate_tabs_to_spaces\": true,\n  \"word_wrap\": false,\n  \"line_numbers\": true,\n  \"show_whitespace\": false,\n  \"theme\": \"light\",\n  \"trim_trailing_white_space_on_save\": false,\n  \"ensure_newline_at_eof_on_save\": false,\n  \"hot_exit\": true,\n  \"sidebar_on_right\": false,\n  \"open_tabs_after_current\": true,\n  \"detect_indentation\": true,\n  \"mini_diff\": true,\n  \"auto_complete\": true,\n  \"parallel_parse\": true,\n  \"theme_file\": null,\n  \"default_line_ending\": \"lf\",\n  \"large_file_threshold_mb\": 16,\n  \"vi_mode\": false,\n  \"minimap\": false,\n  \"highlight_line\": true,\n  \"rulers\": [],\n  \"match_selection\": true\n}\n";

fn settings_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("NANOSUB_SETTINGS_FILE") {
        return Some(PathBuf::from(path));
    }
    Some(platform::app_dir()?.join("settings.json"))
}

fn keymap_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("NANOSUB_KEYMAP_FILE") {
        return Some(PathBuf::from(path));
    }
    Some(platform::app_dir()?.join("keymap.json"))
}

/// The plugins found at start, and what was wrong with the others.
#[derive(Default)]
struct PluginSet {
    manifests: Vec<plugin::Manifest>,
    problems: Vec<String>,
}

static PLUGINS: std::sync::OnceLock<PluginSet> = std::sync::OnceLock::new();

fn plugin_set() -> &'static PluginSet {
    PLUGINS.get_or_init(PluginSet::default)
}

/// Finds the plugins, once, before the key bindings are read (they can name plugin
/// commands). Only the user's plugins folder is read, never a project folder; a benchmark or
/// self-test reads none unless `NANOSUB_PLUGINS_DIR` says where.
fn load_plugins(dir: Option<PathBuf>) {
    let dir = dir.or_else(|| {
        if automation_running() && std::env::var_os("NANOSUB_PLUGINS_DIR").is_none() {
            return None;
        }
        plugin::plugins_dir(std::env::var_os("NANOSUB_PLUGINS_DIR"), platform::app_dir())
    });
    let set = match dir {
        Some(dir) => {
            let titles: Vec<&str> = COMMANDS.iter().map(|(title, _, _)| *title).collect();
            let (manifests, problems) = plugin::discover(&dir, &titles);
            for problem in &problems {
                eprintln!("nanosub: plugins: {problem}");
            }
            PluginSet { manifests, problems }
        }
        None => PluginSet::default(),
    };
    let _ = PLUGINS.set(set);
}

/// Every plugin command as (plugin index, command index, palette title), in plugin order.
fn plugin_commands() -> Vec<(usize, usize, String)> {
    plugin_set()
        .manifests
        .iter()
        .enumerate()
        .flat_map(|(plugin, manifest)| manifest.commands.iter().enumerate().map(move |(command, spec)| (plugin, command, manifest.full_title(spec))))
        .collect()
}

/// How long a status-bar notice stays.
const NOTICE_SECONDS: u64 = 8;

/// The keymap file a new user gets. On Windows and Linux `cmd` would mean the Win or Super
/// key, so the examples there use `ctrl`.
const DEFAULT_KEYMAP_JSON: &str = if cfg!(target_os = "macos") {
    "[\n  // Examples (remove the leading // to use them):\n  // {\"keys\": \"cmd-shift-x\", \"command\": \"File: Save\"},\n  // {\"keys\": \"cmd-s\", \"command\": null}\n]\n"
} else {
    "[\n  // Examples (remove the leading // to use them):\n  // {\"keys\": \"ctrl-shift-x\", \"command\": \"File: Save\"},\n  // {\"keys\": \"ctrl-s\", \"command\": null}\n]\n"
};

/// Key bindings from the user's keymap file, added after the built-in ones so they win.
/// Problems are printed to stderr; the valid bindings still apply.
fn user_key_bindings() -> Vec<KeyBinding> {
    let Some(text) = keymap_path().and_then(|path| std::fs::read_to_string(path).ok()) else {
        return Vec::new();
    };
    // Plugin commands follow the built-in ones, so a plugin command is RunCommand index
    // `COMMANDS.len() + i`.
    let plugin_titles: Vec<String> = plugin_commands().into_iter().map(|(_, _, title)| title).collect();
    let titles: Vec<&str> = COMMANDS.iter().map(|(title, _, _)| *title).chain(plugin_titles.iter().map(String::as_str)).collect();
    // gpui wants 'static strings for key bindings; they live as long as the app does anyway.
    let valid = |keys: &str| {
        let keys: &'static str = Box::leak(keys.to_owned().into_boxed_str());
        keys.split_whitespace().all(|key| Keystroke::parse(key).is_ok())
    };
    let (entries, errors) = keymap::parse(&text, &titles, &valid);
    for error in errors {
        eprintln!("nanosub: keymap.json: {error}");
    }
    entries
        .into_iter()
        .map(|entry| {
            let keys: &'static str = Box::leak(entry.keys.into_boxed_str());
            let context: Option<&'static str> = entry.context.map(|c| &*Box::leak(c.into_boxed_str()));
            match entry.command {
                Some(index) => KeyBinding::new(keys, RunCommand { index }, context),
                None => KeyBinding::new(keys, NoAction, context),
            }
        })
        .collect()
}

impl Settings {
    fn load() -> Self {
        let mut settings = Self::default();
        if let Some(value) = settings_path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        {
            settings.overlay(&value, false);
        }
        settings
    }

    /// Applies the keys present in `value`. A project's settings may only change editor
    /// behaviour (`editor_only`), never the theme, hot exit or sidebar side.
    fn overlay(&mut self, value: &serde_json::Value, editor_only: bool) {
        let settings = self;
        if let Some(size) = value["font_size"].as_f64().filter(|size| (6.0..=72.0).contains(size)) {
            settings.font_size = Some(size as f32);
        }
        if let Some(family) = value["font_family"].as_str().filter(|family| !family.is_empty()) {
            settings.font_family = Some(family.to_owned());
        }
        if let Some(size) = value["tab_size"].as_u64().filter(|size| (1..=16).contains(size)) {
            settings.tab_size = size as usize;
        }
        if let Some(flag) = value["translate_tabs_to_spaces"].as_bool() {
            settings.translate_tabs_to_spaces = flag;
        }
        if let Some(flag) = value["word_wrap"].as_bool() {
            settings.word_wrap = flag;
        }
        if let Some(flag) = value["line_numbers"].as_bool() {
            settings.line_numbers = flag;
        }
        if let Some(flag) = value["show_whitespace"].as_bool() {
            settings.show_whitespace = flag;
        }
        for (key, field) in [
            ("trim_trailing_white_space_on_save", &mut settings.trim_trailing_white_space_on_save),
            ("ensure_newline_at_eof_on_save", &mut settings.ensure_newline_at_eof_on_save),
            ("detect_indentation", &mut settings.detect_indentation),
            ("mini_diff", &mut settings.mini_diff),
            ("auto_complete", &mut settings.auto_complete),
            ("parallel_parse", &mut settings.parallel_parse),
            ("match_selection", &mut settings.match_selection),
        ] {
            if let Some(flag) = value[key].as_bool() {
                *field = flag;
            }
        }
        if !editor_only
            && let Some(path) = value["theme_file"].as_str().filter(|path| !path.is_empty())
        {
            settings.theme_file = Some(match path.strip_prefix("~/") {
                Some(rest) => std::env::var_os("HOME").map_or_else(|| PathBuf::from(path), |home| PathBuf::from(home).join(rest)),
                None => PathBuf::from(path),
            });
        }
        if let Some(rulers) = value["rulers"].as_array() {
            settings.rulers = parse_rulers(rulers);
        }
        match value["default_line_ending"].as_str() {
            Some("crlf") => settings.default_line_ending = "CRLF",
            Some("lf") => settings.default_line_ending = "LF",
            _ => {}
        }
        if let Some(theme) = value["theme"].as_str().filter(|theme| !editor_only && THEME_CHOICES.iter().any(|(name, _)| name == theme)) {
            settings.theme = theme.to_owned();
        }
        if !editor_only && let Some(megabytes) = value["large_file_threshold_mb"].as_u64() {
            settings.large_file_threshold_mb = megabytes;
        }
        if !editor_only {
            for (key, field) in [
                ("hot_exit", &mut settings.hot_exit),
                ("sidebar_on_right", &mut settings.sidebar_on_right),
                ("open_tabs_after_current", &mut settings.open_tabs_after_current),
                ("vi_mode", &mut settings.vi_mode),
                ("minimap", &mut settings.minimap),
                ("highlight_line", &mut settings.highlight_line),
            ] {
                if let Some(flag) = value[key].as_bool() {
                    *field = flag;
                }
            }
        }
    }

    /// Applies the theme and publishes the settings the highlighter reads as globals.
    fn apply_theme(&self, window: &mut Window, cx: &mut App) {
        highlight::PARALLEL_PARSE.store(self.parallel_parse, std::sync::atomic::Ordering::Relaxed);
        // Start from the built-in light and dark themes, so that leaving Foxberry or a colour
        // scheme file goes back to them; then put the chosen bundled theme in the light slot.
        let registry = ThemeRegistry::global(cx);
        let mut light = registry.default_light_theme().clone();
        let dark = registry.default_dark_theme().clone();
        if let Some(config) = bundled_theme(&self.theme) {
            light = std::rc::Rc::new(config);
        }
        {
            let theme = Theme::global_mut(cx);
            theme.light_theme = light;
            theme.dark_theme = dark;
        }
        // A colour scheme file: gpui-component's theme-set JSON (`themes`, each with `mode`,
        // `colors` and `highlight`). A file that cannot be read or parsed is ignored. It
        // replaces whichever of the light and dark themes it has a mode for.
        let custom = self
            .theme_file
            .as_deref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str::<ThemeSet>(&text).ok());
        highlight::SKIP_UNSTYLED_NAMES.store(custom.is_none(), std::sync::atomic::Ordering::Relaxed);
        if let Some(set) = custom {
            for config in set.themes {
                Theme::global_mut(cx).apply_config(&std::rc::Rc::new(config));
            }
        }
        let mode = match self.theme.as_str() {
            "dark" => ThemeMode::Dark,
            "system" => window.appearance().into(),
            _ => ThemeMode::Light,
        };
        Theme::change(mode, Some(window), cx);
        // The cursor line's background comes from the theme (`editor.active_line.background`);
        // the built-in light and dark themes have none, so one is made from the foreground.
        let theme = Theme::global_mut(cx);
        let mut highlight = (*theme.highlight_theme).clone();
        highlight.style.editor_active_line = match (self.highlight_line, highlight.style.editor_active_line) {
            (false, _) => None,
            (true, Some(color)) => Some(color),
            (true, None) => Some(theme.foreground.opacity(if theme.mode.is_dark() { 0.07 } else { 0.05 })),
        };
        theme.highlight_theme = Arc::new(highlight);
        window.refresh();
    }

    fn apply(
        &self,
        editor: &Entity<EditorState>,
        detected: Option<(usize, bool)>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (tab_size, hard_tabs) = detected.unwrap_or((self.tab_size, !self.translate_tabs_to_spaces));
        editor.update(cx, |editor, cx| {
            editor.set_tab_size(TabSize { tab_size, hard_tabs }, cx);
            editor.set_soft_wrap(self.word_wrap, window, cx);
            editor.set_line_number(self.line_numbers, window, cx);
            editor.set_show_whitespaces(self.show_whitespace, window, cx);
        });
    }
}

struct GotoPrompt {
    input: Entity<InputState>,
    /// A line above the input saying what the name is for (none for Go to Line).
    title: Option<String>,
    _subscription: Subscription,
}

fn show_error(window: &mut Window, message: &str, detail: &str, cx: &mut App) {
    // The only answer is "OK", so the selected index carries no information.
    drop(window.prompt(PromptLevel::Critical, message, Some(detail), &["OK"], cx));
}

/// Where the session is kept. `NANOSUB_SESSION_FILE` overrides it so tests do not touch the real one.
fn session_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("NANOSUB_SESSION_FILE") {
        return Some(PathBuf::from(path));
    }
    Some(platform::app_dir()?.join("session.json"))
}

/// Removes spaces and tabs at the end of every line, keeping each line's own ending.
fn trim_trailing_white_space(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for raw in text.split_inclusive('\n') {
        let (content, ending) = match raw.strip_suffix("\r\n") {
            Some(content) => (content, "\r\n"),
            None => match raw.strip_suffix('\n') {
                Some(content) => (content, "\n"),
                None => (raw, ""),
            },
        };
        out.push_str(content.trim_end_matches([' ', '\t']));
        out.push_str(ending);
    }
    out
}

/// Guesses the indentation of a file from its first 1,000 lines: tabs when more lines start
/// with a tab than with a space, otherwise the most common step between the indentation of
/// consecutive indented lines (2, 3, 4 or 8 spaces). None when there is nothing to go on.
fn detect_indentation(text: &str) -> Option<(usize, bool)> {
    let (mut tab_lines, mut space_lines) = (0usize, 0usize);
    let mut steps = [0usize; 9];
    let mut previous = 0usize;
    for line in text.lines().take(1000) {
        if line.trim().is_empty() {
            continue;
        }
        if line.starts_with('\t') {
            tab_lines += 1;
            previous = 0;
            continue;
        }
        let spaces = line.len() - line.trim_start_matches(' ').len();
        if spaces > 0 {
            space_lines += 1;
            let step = spaces.abs_diff(previous);
            if (2..=8).contains(&step) {
                steps[step] += 1;
            }
        }
        previous = spaces;
    }
    if tab_lines > space_lines {
        return Some((4, true));
    }
    let (best, count) = [2usize, 3, 4, 8]
        .into_iter()
        .map(|step| (step, steps[step]))
        .max_by_key(|(step, count)| (*count, usize::MAX - *step))?;
    (count > 0).then_some((best, false))
}

fn convert_indentation(text: &str, tab_size: usize, to_tabs: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for raw in text.split_inclusive('\n') {
        let content_start = raw.len() - raw.trim_start_matches([' ', '\t']).len();
        let (indent, rest) = raw.split_at(content_start);
        let mut columns = 0usize;
        for character in indent.chars() {
            columns += if character == '\t' { tab_size - columns % tab_size } else { 1 };
        }
        if to_tabs {
            out.push_str(&"\t".repeat(columns / tab_size));
            out.push_str(&" ".repeat(columns % tab_size));
        } else {
            out.push_str(&" ".repeat(columns));
        }
        out.push_str(rest);
    }
    out
}

/// The branch a `.git/HEAD` names, or the short hash of a detached head.
fn parse_head(head: &str) -> Option<String> {
    let head = head.trim();
    match head.strip_prefix("ref:") {
        Some(reference) => {
            let reference = reference.trim();
            Some(reference.strip_prefix("refs/heads/").unwrap_or(reference).to_owned())
        }
        None if head.len() >= 7 && head.bytes().all(|byte| byte.is_ascii_hexdigit()) => {
            Some(format!("{} (detached)", &head[..7]))
        }
        None => None,
    }
}

/// The git branch of the work tree that contains `path`: the nearest ancestor with `.git`,
/// either a folder or a file pointing at the real git directory (worktrees, submodules).
fn git_branch(path: &Path) -> Option<String> {
    let start = if path.is_dir() { path } else { path.parent()? };
    let dot_git = start.ancestors().take(16).map(|directory| directory.join(".git")).find(|candidate| candidate.exists())?;
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else {
        let pointer = std::fs::read_to_string(&dot_git).ok()?;
        let target = PathBuf::from(pointer.trim().strip_prefix("gitdir:")?.trim());
        if target.is_absolute() { target } else { dot_git.parent()?.join(target) }
    };
    parse_head(&std::fs::read_to_string(git_dir.join("HEAD")).ok()?)
}

fn language_display_name(language: &str) -> String {
    let name = match language {
        "plaintext" | "txt" | "text" => "Plain Text",
        "rs" => "Rust",
        "py" => "Python",
        "js" | "mjs" | "cjs" => "JavaScript",
        "ts" => "TypeScript",
        "tsx" => "TSX",
        "jsx" => "JSX",
        "json" => "JSON",
        "toml" => "TOML",
        "yml" | "yaml" => "YAML",
        "md" | "markdown" => "Markdown",
        "html" | "htm" => "HTML",
        "css" => "CSS",
        "c" | "h" => "C",
        "cc" | "cpp" | "cxx" | "hpp" => "C++",
        "go" => "Go",
        "java" => "Java",
        "rb" => "Ruby",
        "sh" | "bash" | "zsh" => "Shell",
        "swift" => "Swift",
        "xml" => "XML",
        "sql" => "SQL",
        other => {
            return highlight::syntax_for(other).map_or_else(|| other.to_owned(), |syntax| syntax.name.clone());
        }
    };
    name.to_owned()
}

/// The syntaxes View: Set Syntax offers: (name, language key), Plain Text first, then by
/// name. The key is the grammar's first file extension (so comment markers follow it), or its
/// name when it has none.
fn syntax_choices() -> Vec<(String, String)> {
    let mut choices: Vec<(String, String)> = highlight::syntax_set()
        .syntaxes()
        .iter()
        .filter(|syntax| !syntax.hidden && syntax.name != "Plain Text")
        .map(|syntax| (syntax.name.clone(), syntax.file_extensions.first().cloned().unwrap_or_else(|| syntax.name.clone())))
        .collect();
    choices.sort_by_key(|(name, _)| name.to_lowercase());
    choices.dedup_by(|a, b| a.0 == b.0);
    choices.insert(0, ("Plain Text".to_owned(), "plaintext".to_owned()));
    choices
}

fn language_for(path: &Path) -> String {
    path.extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("plaintext")
        .to_owned()
}

impl Nanosub {
    fn new(
        requests: Vec<OpenRequest>,
        wait: bool,
        incoming: Option<std::sync::mpsc::Receiver<Incoming>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let _ = wait; // a waiting client only ever forwards; the process that starts the app has no one to tell
        let bench = std::env::var_os("NANOSUB_BENCH_SCROLL").map(|_| ScrollBench {
            last_frame: None,
            frame_milliseconds: Vec::new(),
        });
        let mut this = Self {
            buffers: Vec::new(),
            groups: layout::Groups::new(),
            next_buffer_id: 1,
            focus_handle: cx.focus_handle(),
            next_untitled_number: 1,
            bench,
            type_bench: TypeBench::from_env(),
            goto: None,
            palette: None,
            sidebar: None,
            folders: Vec::new(),
            closed_paths: Vec::new(),
            branch: None,
            distraction_free: false,
            tick: 0,
            build: None,
            pending_symbols: None,
            quick_add: None,
            snippet_session: None,
            user_snippets: load_user_snippets(),
            sidebar_width: 240.0,
            sidebar_resizing: false,
            pane_drag: None,
            pane_bounds: Rc::new(Cell::new(Bounds::default())),
            renders: 0,
            recent_paths: Vec::new(),
            recent_folders: Vec::new(),
            waiters: Vec::new(),
            settings: Settings::load(),
            session_enabled: false,
            vi_enabled: false,
            vi_states: std::collections::HashMap::new(),
            vi_shared: vi::Shared::default(),
            vi_interceptor: None,
            vi_probe: Rc::new(ViProbe::default()),
            plugins: plugin_set().manifests.iter().cloned().map(plugin::Host::new).collect(),
            plugin_commands: plugin_commands(),
            plugin_polling: false,
            notice: None,
            notice_log: Vec::new(),
            minimap_enabled: false,
            minimap_drag: None,
            font_families: None,
            applied_theme: (SharedString::default(), false),
            _appearance: None,
            settings_open: false,
            settings_focus: cx.focus_handle(),
            minimap_bounds: Rc::new(RefCell::new(std::collections::HashMap::new())),
        };
        this.minimap_enabled = this.settings.minimap;
        if !this.plugins.is_empty() {
            // Plugins are ordinary processes: make sure none outlives nanosub.
            cx.on_app_quit(|this, _| {
                this.stop_plugins();
                finish_plugin_self_test(); // returns at once unless the plugin self-test runs
                async {}
            })
            .detach();
        }
        if let Some(problem) = plugin_set().problems.first() {
            let more = plugin_set().problems.len() - 1;
            let text = if more > 0 { format!("Plugins: {problem} (and {more} more; see the log)") } else { format!("Plugins: {problem}") };
            this.show_notice(&text, cx);
        }
        if this.settings.vi_mode {
            this.set_vi_enabled(true, cx);
        }
        let weak_this = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            weak_this
                .update(cx, |this, cx| this.ready_to_exit(window, cx))
                .unwrap_or(true)
        });
        this.settings.apply_theme(window, cx);
        this.theme_maybe_changed(window, cx);
        this._appearance = Some(cx.observe_window_appearance(window, |this, window, cx| {
            if this.settings.theme == "system" {
                this.settings.apply_theme(window, cx);
                this.theme_maybe_changed(window, cx);
            }
        }));
        this.session_enabled = !automation_running();
        if this.session_enabled && this.settings.hot_exit {
            this.restore_session(window, cx);
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(30)).await;
                    if this
                        .update(cx, |this, cx| {
                            this.save_session(cx).ok();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        if std::env::var_os("NANOSUB_BENCH_SCROLL").is_none() && std::env::var_os("NANOSUB_BENCH_HUGE_SWEEP").is_none() {
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(2)).await;
                    if this
                        .update_in(cx, |this, window, cx| this.check_external_changes(window, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        if let Some(incoming) = incoming {
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(100)).await;
                    while let Ok(request) = incoming.try_recv() {
                        if this
                            .update_in(cx, |this, window, cx| this.handle_incoming(request, window, cx))
                            .is_err()
                        {
                            return;
                        }
                    }
                }
            })
            .detach();
        }
        this.open_requests(requests, window, cx);
        if this.buffers.is_empty() {
            this.new_buffer(None, String::new(), Encoding::Utf8, window, cx);
        }
        if std::env::var_os("NANOSUB_SELFTEST").is_some() {
            this.start_self_test(window, cx);
        } else if let Ok(mode) = std::env::var("NANOSUB_SELFTEST_GROUPS") {
            this.start_groups_self_test(mode == "restore", window, cx);
        } else if std::env::var_os("NANOSUB_SELFTEST_VI").is_some() {
            this.start_vi_self_test(window, cx);
        } else if std::env::var_os("NANOSUB_SELFTEST_PLUGINS").is_some() {
            this.start_plugin_self_test(window, cx);
        } else if std::env::var_os("NANOSUB_SELFTEST_MINIMAP").is_some() {
            this.start_minimap_self_test(window, cx);
        } else if std::env::var_os("NANOSUB_SELFTEST_THEMES").is_some() {
            this.start_themes_self_test(window, cx);
        } else if std::env::var_os("NANOSUB_SELFTEST_COLUMN").is_some() {
            this.start_column_self_test(window, cx);
        }
        if std::env::var_os("NANOSUB_PRINT_TABS").is_some() {
            println!("tabs at start: {}", this.summary());
        }
        this
    }

    fn new_buffer(
        &mut self,
        path: Option<PathBuf>,
        text: String,
        encoding: Encoding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let buffer = self.make_buffer(path, text, encoding, window, cx);
        self.buffers.push(buffer);
        self.activate(self.buffers.len() - 1, window, cx);
    }

    fn take_buffer_id(&mut self) -> u64 {
        let id = self.next_buffer_id;
        self.next_buffer_id += 1;
        id
    }

    /// A new editor tab, not yet in `buffers` or in any group.
    fn make_buffer(
        &mut self,
        path: Option<PathBuf>,
        text: String,
        encoding: Encoding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Buffer {
        let language = path
            .as_deref()
            .map(language_for)
            .unwrap_or_else(|| "plaintext".to_owned());
        let path_stamp = path.as_deref().and_then(|path| disk_stamp(path));
        let settings = self.settings_for(path.as_deref());
        let line_ending = if text.is_empty() {
            settings.default_line_ending
        } else {
            line_ending_label(&text)
        };
        let detected_indent = if settings.detect_indentation {
            detect_indentation(&text)
        } else {
            None
        };
        let auto_complete = settings.auto_complete;
        let track_changes = settings.mini_diff && text.len() <= diff::MAX_DIFF_BYTES;
        let base_text: Option<Arc<str>> = track_changes.then(|| Arc::from(text.as_str()));
        let editor = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .language(language)
                .gutter_decorations_width(px(4.0));
            if auto_complete {
                state.lsp_mut().completion_provider = Some(complete::provider());
            }
            if std::env::var_os("NANOSUB_STOCK_HL").is_none() {
                state.set_highlighter_factory(highlight::factory(), cx);
            }
            state.set_value(text, window, cx);
            state
        });
        let subscription = cx.subscribe_in(
            &editor,
            window,
            |this, editor, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                let Some(index) = this.buffers.iter().position(|buffer| buffer.editor == *editor) else {
                    return;
                };
                if this.buffers[index].huge.is_some() {
                    return; // the placeholder of a viewer tab: never dirty, never saved
                }
                if !this.buffers[index].dirty {
                    this.buffers[index].dirty = true;
                    if Some(index) == this.active_index() {
                        window.set_window_title(&this.buffers[index].window_title());
                    }
                    cx.notify();
                }
                this.schedule_diff(index, window, cx);
                this.tidy_bookmarks(index, window, cx);
            },
        );
        let marks = track_changes.then(|| {
            editor.update(cx, |state, cx| DiffMarks {
                gutter: state.create_gutter_decorations_collection(Vec::new(), cx),
                ruler: state.create_overview_ruler_decorations_collection(Vec::new(), cx),
                hunk_lines: Vec::new(),
                task: None,
            })
        });
        settings.apply(&editor, detected_indent, window, cx);
        let observation = cx.observe(&editor, |this, editor, cx| {
            if let Some(index) = this.buffers.iter().position(|buffer| buffer.editor == editor) {
                this.schedule_occurrences(index, cx);
            }
            cx.notify()
        });
        let untitled_number = if path.is_none() {
            let number = self.next_untitled_number;
            self.next_untitled_number += 1;
            number
        } else {
            0
        };
        Buffer {
            id: self.take_buffer_id(),
            editor,
            path,
            encoding,
            line_ending,
            base_text,
            marks,
            settings,
            stamp: path_stamp,
            conflict: false,
            detected_indent,
            untitled_number,
            dirty: false,
            huge: None,
            syntax: None,
            following: false,
            bookmarks: None,
            occurrences: OccurrenceMarks::default(),
            _subscription: subscription,
            _observation: observation,
        }
    }

    /// Files of at least this many bytes open in the viewer; None when the viewer is off.
    fn huge_threshold(&self) -> Option<u64> {
        let megabytes = self.settings.large_file_threshold_mb;
        (megabytes > 0).then(|| megabytes.saturating_mul(1024 * 1024))
    }

    /// Whether `path` is a regular file large enough for the viewer.
    fn should_view(&self, path: &Path) -> bool {
        let Some(threshold) = self.huge_threshold() else {
            return false;
        };
        std::fs::metadata(path).is_ok_and(|metadata| metadata.is_file() && metadata.len() >= threshold)
    }

    /// A tab for `path` in the read-only, memory-mapped viewer. Its `editor` is an empty
    /// placeholder that is never shown; every path that reads or writes buffer text checks
    /// `huge` first.
    fn make_huge_buffer(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Result<Buffer, String> {
        let text = paged::PagedText::open(&path).map_err(|error| error.to_string())?;
        let settings = self.settings_for(Some(&path));
        let view = cx.new(|cx| {
            let mut view = huge::HugeView::new(text, window, cx);
            view.set_text_settings(settings.font_family.clone(), settings.font_size, settings.tab_size, cx);
            if std::env::var_os("NANOSUB_STOCK_HL").is_none() {
                view.set_language(language_for(&path), cx);
            }
            view
        });
        let editor = cx.new(|cx| EditorState::new(window, cx));
        let subscription = cx.subscribe_in(&editor, window, |_, _, _: &InputEvent, _, _| {});
        let observation = cx.observe(&view, |_, _, cx| cx.notify());
        Ok(Buffer {
            id: self.take_buffer_id(),
            editor,
            stamp: disk_stamp(&path),
            path: Some(path),
            encoding: Encoding::Utf8,
            line_ending: "",
            detected_indent: None,
            base_text: None,
            marks: None,
            settings,
            conflict: false,
            untitled_number: 0,
            dirty: false,
            huge: Some(view),
            syntax: None,
            following: false,
            bookmarks: None,
            occurrences: OccurrenceMarks::default(),
            _subscription: subscription,
            _observation: observation,
        })
    }

    fn open_huge(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        match self.make_huge_buffer(path.clone(), window, cx) {
            Ok(buffer) => {
                self.buffers.push(buffer);
                self.activate(self.buffers.len() - 1, window, cx);
            }
            Err(detail) => {
                let message = format!("Could not open {}", path.display());
                show_error(window, &message, &detail, cx);
            }
        }
    }

    /// Tells the user that a viewer tab cannot be changed or saved.
    fn refuse_read_only(&self, operation: &str, window: &mut Window, cx: &mut Context<Self>) {
        if std::env::var_os("NANOSUB_SELFTEST").is_some() {
            println!("selftest read-only refusal: {operation}");
        }
        show_error(window, &format!("{operation}: read-only large file"), READ_ONLY_MESSAGE, cx);
    }

    /// Refuses a change to the active tab while it is monitored (tail -f). True if refused.
    fn refuse_following(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.active_buffer().is_some_and(|buffer| buffer.following) {
            return false;
        }
        if std::env::var_os("NANOSUB_SELFTEST").is_none() {
            show_error(window, "This tab is being monitored (tail -f)", "It is read-only while monitored. Run File: Toggle Monitoring (tail -f) again to edit it.", cx);
        }
        true
    }

    /// The bookmarked lines (zero-based) of tab `index`, in order.
    fn bookmark_lines(&self, index: usize, cx: &App) -> Vec<usize> {
        let Some(marks) = self.buffers.get(index).and_then(|buffer| buffer.bookmarks.as_ref()) else {
            return Vec::new();
        };
        let ranges = marks.gutter.get_ranges(cx);
        if ranges.is_empty() {
            return Vec::new();
        }
        bookmarks::lines_of(&self.buffers[index].editor.read(cx).value(), &ranges)
    }

    /// Makes these lines (zero-based) the bookmarks of tab `index`. Lines past the end and
    /// the empty last line are left out. A viewer tab has no bookmarks.
    fn set_bookmarks(&mut self, index: usize, lines: &[usize], cx: &mut Context<Self>) {
        let color = for_mode(hsla(0.6, 0.85, 0.55, 1.0), cx.theme().is_dark());
        let Some(buffer) = self.buffers.get_mut(index).filter(|buffer| buffer.huge.is_none()) else {
            return;
        };
        if lines.is_empty() && buffer.bookmarks.is_none() {
            return;
        }
        let editor = buffer.editor.clone();
        let marks = buffer.bookmarks.get_or_insert_with(|| {
            // Made after the change markers, so a bookmark draws over a change bar.
            editor.update(cx, |state, cx| BookmarkMarks {
                gutter: state.create_gutter_decorations_collection(Vec::new(), cx),
                ruler: state.create_overview_ruler_decorations_collection(Vec::new(), cx),
                task: None,
            })
        });
        let ranges = bookmarks::ranges_of(&editor.read(cx).value(), lines);
        marks.gutter.set(ranges.iter().map(|range| GutterDecoration::new(range.clone()).with_color(color)).collect(), cx);
        marks.ruler.set(
            ranges
                .into_iter()
                .map(|range| OverviewRulerDecoration::new(range).with_lane(OverviewRulerLane::Right).with_color(color))
                .collect(),
            cx,
        );
        cx.notify();
    }

    /// Looks again for the occurrences of tab `index` when its selection, text or setting
    /// changed since the last look; the search runs off the main thread once the cursor rests.
    fn schedule_occurrences(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(buffer) = self.buffers.get_mut(index).filter(|buffer| buffer.huge.is_none()) else {
            return;
        };
        let (selection, text) = {
            let state = buffer.editor.read(cx);
            (state.selected_range(), state.text().clone())
        };
        let enabled = buffer.settings.match_selection && text.len() <= occurrences::MAX_TEXT;
        let key = (selection.clone(), text.len(), enabled);
        let marks = &mut buffer.occurrences;
        if marks.key.as_ref() == Some(&key) {
            return;
        }
        marks.key = Some(key);
        if !enabled {
            marks.task = None;
            if let Some(ranges) = &marks.ranges {
                ranges.clear(cx);
            }
            return;
        }
        let editor = buffer.editor.clone();
        marks.task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let found = cx
                .background_executor()
                .spawn(async move { occurrences::highlights(&text.to_string(), &selection) })
                .await;
            this.update(cx, |this, cx| {
                let Some(buffer) = this.buffers.iter_mut().find(|buffer| buffer.editor == editor) else {
                    return;
                };
                if found.is_empty() && buffer.occurrences.ranges.is_none() {
                    return;
                }
                let decorations = found.into_iter().map(|range| RangeDecoration::new(range).with_style(RangeDecorationStyle::Fill)).collect();
                match &buffer.occurrences.ranges {
                    Some(ranges) => ranges.set(decorations, cx),
                    None => {
                        let ranges = editor.update(cx, |state, cx| state.create_range_decorations_collection(decorations, cx));
                        buffer.occurrences.ranges = Some(ranges);
                    }
                }
            })
            .ok();
        }));
    }

    /// After an edit, puts every bookmark back on exactly one whole line: the editor moves
    /// the marks with the text, but a deleted line leaves an empty mark behind and text
    /// pasted into a line stretches its mark. Waits for typing to pause.
    fn tidy_bookmarks(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(buffer) = self.buffers.get_mut(index) else {
            return;
        };
        let editor = buffer.editor.clone();
        let Some(marks) = buffer.bookmarks.as_mut() else {
            return;
        };
        if marks.gutter.get_ranges(cx).is_empty() {
            return;
        }
        marks.task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            this.update(cx, |this, cx| {
                if let Some(index) = this.buffers.iter().position(|buffer| buffer.editor == editor) {
                    let lines = this.bookmark_lines(index, cx);
                    this.set_bookmarks(index, &lines, cx);
                }
            })
            .ok();
        }));
    }

    /// Notepad++'s Toggle Bookmark: marks the cursor's line, or unmarks it.
    fn toggle_bookmark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.active_index() else {
            return;
        };
        if self.buffers[index].huge.is_some() {
            show_error(window, "No bookmarks in the large-file viewer", "Bookmarks need the normal editor (File: Open in Editor Anyway).", cx);
            return;
        }
        let line = self.buffers[index].editor.read(cx).cursor_position().line as usize;
        let mut lines = self.bookmark_lines(index, cx);
        match lines.binary_search(&line) {
            Ok(at) => {
                lines.remove(at);
            }
            Err(at) => lines.insert(at, line),
        }
        self.set_bookmarks(index, &lines, cx);
    }

    /// Next/Previous Bookmark: moves the cursor to the next marked line, wrapping around.
    fn jump_to_bookmark(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.active_index() else {
            return;
        };
        let lines = self.bookmark_lines(index, cx);
        let editor = self.buffers[index].editor.clone();
        let current = editor.read(cx).cursor_position().line as usize;
        if let Some(line) = bookmarks::next(&lines, current, forward) {
            editor.update(cx, |editor, cx| editor.set_cursor_position(CursorPosition::new(line as u32, 0), window, cx));
        }
    }

    /// Go to Bookmark: each bookmarked line of the active tab with its text.
    fn bookmark_items(&self, cx: &App) -> Vec<PaletteItem> {
        let Some(index) = self.active_index() else {
            return Vec::new();
        };
        let lines = self.bookmark_lines(index, cx);
        if lines.is_empty() {
            return vec![PaletteItem {
                label: "No bookmarks in this tab (Bookmarks: Toggle Bookmark adds one)".to_owned(),
                hint: String::new(),
                target: PaletteTarget::Message,
            }];
        }
        let text = self.buffers[index].editor.read(cx).value();
        let id = self.buffers[index].id;
        lines
            .into_iter()
            .map(|line| {
                let content = bookmarks::line_range(&text, line).map_or("", |range| text[range].trim());
                PaletteItem {
                    label: if content.is_empty() { "(empty line)".to_owned() } else { content.chars().take(160).collect() },
                    hint: format!(":{}", line + 1),
                    target: PaletteTarget::Tab(id, line as u32 + 1),
                }
            })
            .collect()
    }

    /// Notepad++'s Monitoring (tail -f) for the active tab: makes it read-only, reloads it
    /// whenever its file changes (on the two-second check) and puts the cursor at the end so
    /// new lines stay in view. Run again to stop. Refused for a tab with unsaved changes, one
    /// without a file, and a large-file viewer tab.
    fn toggle_monitoring(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.active_index() else {
            return;
        };
        let buffer = &self.buffers[index];
        if buffer.following {
            self.buffers[index].following = false;
            let editor = self.buffers[index].editor.clone();
            // Read-only goes with `following` (see the editor element in `group_editor`).
            editor.update(cx, |editor, cx| editor.set_scroll_beyond_last_line(None, window, cx));
            cx.notify();
            return;
        }
        let refusal = if buffer.huge.is_some() {
            Some("The large-file viewer already shows changes to the file as they happen.")
        } else if buffer.path.is_none() {
            Some("Save the tab to a file first.")
        } else if buffer.dirty {
            Some("Save or discard the unsaved changes first; monitoring reloads the file from disk.")
        } else {
            None
        };
        if let Some(detail) = refusal {
            show_error(window, "Cannot monitor this tab", detail, cx);
            return;
        }
        self.buffers[index].following = true;
        // Read the file now, even if it has not changed, and jump to its end.
        self.buffers[index].stamp = None;
        let editor = self.buffers[index].editor.clone();
        editor.update(cx, |editor, cx| {
            // The last line rests on the bottom edge instead of mid-window.
            editor.set_scroll_beyond_last_line(Some(0), window, cx);
            follow_end(editor, cx);
        });
        self.check_external_changes(window, cx);
        cx.notify();
    }

    fn active_is_huge(&self) -> bool {
        self.active_buffer().is_some_and(|buffer| buffer.huge.is_some())
    }

    /// File: Open in Editor Anyway: replaces the active viewer tab with the normal editor,
    /// after a warning when the file is large enough for that to hurt.
    fn open_in_editor_anyway(&mut self, _: &OpenInEditorAnyway, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.active_buffer().filter(|buffer| buffer.huge.is_some()).and_then(|buffer| buffer.path.clone()) else {
            show_error(window, "This tab is already in the normal editor", "File: Open in Editor Anyway only applies to files shown in the large-file viewer.", cx);
            return;
        };
        let size = std::fs::metadata(&path).map_or(0, |metadata| metadata.len());
        if size <= EDITOR_ANYWAY_CONFIRM_BYTES {
            self.reopen_in_editor(&path, window, cx);
            return;
        }
        let message = format!("Open {} in the editor?", path.display());
        let detail = format!(
            "The editor keeps the whole file in memory, about 9 bytes for every byte of text: roughly {:.1} GB for this {:.0} MB file. Opening can take a long time.",
            size as f64 * 9.0 / 1e9,
            size as f64 / (1024.0 * 1024.0)
        );
        let receiver = window.prompt(PromptLevel::Warning, &message, Some(&detail), &["Open in Editor", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| {
            if receiver.await == Ok(0) {
                this.update_in(cx, |this, window, cx| this.reopen_in_editor(&path, window, cx)).ok();
            }
        })
        .detach();
    }

    fn reopen_in_editor(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.buffers.iter().position(|buffer| buffer.huge.is_some() && buffer.path.as_deref() == Some(path)) else {
            return;
        };
        let (text, encoding) = match std::fs::read(path).map_err(|error| error.to_string()).and_then(decode) {
            Ok(decoded) => decoded,
            Err(detail) => {
                let message = format!("Could not open {}", path.display());
                show_error(window, &message, &detail, cx);
                return;
            }
        };
        let mut buffer = self.make_buffer(Some(path.to_path_buf()), text, encoding, window, cx);
        buffer.id = self.buffers[index].id; // same tab, same place in its group
        self.buffers[index] = buffer;
        self.activate(index, window, cx);
    }

    /// Index in `buffers` of the focused group's active tab; None when that group is empty.
    fn active_index(&self) -> Option<usize> {
        let id = self.groups.active()?;
        self.buffers.iter().position(|buffer| buffer.id == id)
    }

    /// The tab that commands act on: the active tab of the focused group.
    fn active_buffer(&self) -> Option<&Buffer> {
        self.active_index().map(|index| &self.buffers[index])
    }

    fn index_of(&self, id: u64) -> Option<usize> {
        self.buffers.iter().position(|buffer| buffer.id == id)
    }

    /// Gives the keyboard back to the focused group: its active tab, or the window itself
    /// when the group is empty.
    fn refocus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_index() {
            Some(index) => self.activate(index, window, cx),
            None => {
                self.branch = None;
                window.focus(&self.focus_handle, cx);
                window.set_window_title("nanosub");
                cx.notify();
            }
        }
    }

    /// Shows tab `index` and gives it the keyboard. A tab that is in no group yet (just
    /// opened) joins the focused group; one in another group moves the focus to that group.
    fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.buffers.len() {
            return;
        }
        self.groups.activate_placed(self.buffers[index].id, self.settings.open_tabs_after_current);
        self.branch = self.buffers[index].path.as_deref().and_then(git_branch);
        if let Some(path) = self.buffers[index].path.clone() {
            self.recent_paths.retain(|recent| *recent != path);
            self.recent_paths.insert(0, path);
            self.recent_paths.truncate(50);
        }
        if let Some(view) = self.buffers[index].huge.clone() {
            let handle = view.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        } else {
            let editor = self.buffers[index].editor.clone();
            editor.update(cx, |editor, cx| editor.focus(window, cx));
        }
        window.set_window_title(&self.buffers[index].window_title());
        cx.notify();
    }

    /// Opens files and moves to the requested line and column in each.
    fn open_requests(&mut self, requests: Vec<OpenRequest>, window: &mut Window, cx: &mut Context<Self>) {
        // A folder joins the project instead of being opened as a file.
        let (folders, requests): (Vec<OpenRequest>, Vec<OpenRequest>) = requests.into_iter().partition(|request| request.path.is_dir());
        if !folders.is_empty() {
            self.add_folders(folders.into_iter().map(|request| request.path).collect(), window, cx);
        }
        for request in requests {
            self.open_paths(vec![request.path.clone()], window, cx);
            if let Some(line) = request.line {
                let target = format!("{line}:{}", request.column.unwrap_or(1));
                let opened = std::fs::canonicalize(&request.path).unwrap_or(request.path);
                if self.active_buffer().and_then(|buffer| buffer.path.as_deref()) == Some(opened.as_path()) {
                    self.jump_to(&target, window, cx);
                }
            }
        }
    }

    fn handle_incoming(&mut self, request: Incoming, window: &mut Window, cx: &mut Context<Self>) {
        // A folder has no tab to close, so `-w` never waits for one.
        let wanted: std::collections::HashSet<PathBuf> = request
            .files
            .iter()
            .filter(|file| !file.path.is_dir())
            .map(|file| std::fs::canonicalize(&file.path).unwrap_or_else(|_| file.path.clone()))
            .collect();
        self.open_requests(request.files, window, cx);
        cx.activate(true);
        window.activate_window();
        if let Some(stream) = request.waiter {
            if wanted.is_empty() {
                drop(stream);
            } else {
                self.waiters.push((wanted, stream));
            }
        }
    }

    /// Tells `--wait` clients that a file they are waiting for was closed.
    fn release_waiters(&mut self, closed: &Path) {
        for (files, _) in &mut self.waiters {
            files.remove(closed);
        }
        self.waiters.retain(|(files, _)| !files.is_empty());
    }

    fn open_paths(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        for path in paths {
            let path = std::fs::canonicalize(&path).unwrap_or(path);
            if let Some(index) = self
                .buffers
                .iter()
                .position(|buffer| buffer.path.as_deref() == Some(path.as_path()))
            {
                self.activate(index, window, cx);
                continue;
            }
            if self.should_view(&path) {
                self.open_huge(path.clone(), window, cx);
                if self.buffers.iter().any(|buffer| buffer.path.as_deref() == Some(path.as_path())) {
                    self.plugin_event(plugin::Event::Load, &path, window, cx);
                }
                continue;
            }
            match std::fs::read(&path)
                .map_err(|error| error.to_string())
                .and_then(decode)
            {
                Ok((text, encoding)) => {
                    self.new_buffer(Some(path.clone()), text, encoding, window, cx);
                    self.plugin_event(plugin::Event::Load, &path, window, cx);
                }
                Err(detail) => {
                    let message = format!("Could not open {}", path.display());
                    show_error(window, &message, &detail, cx);
                }
            }
        }
    }

    fn open(&mut self, _: &Open, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            this.update_in(cx, |this, window, cx| this.open_paths(paths, window, cx))
                .ok();
        })
        .detach();
    }

    fn new_file(&mut self, _: &NewFile, window: &mut Window, cx: &mut Context<Self>) {
        self.new_buffer(None, String::new(), Encoding::Utf8, window, cx);
    }

    fn save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        self.save_active(false, window, cx);
    }

    fn save_as(&mut self, _: &SaveAs, window: &mut Window, cx: &mut Context<Self>) {
        self.save_active(true, window, cx);
    }

    fn save_active(&mut self, force_prompt: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(buffer) = self.active_buffer() else {
            return;
        };
        if buffer.huge.is_some() {
            self.refuse_read_only(if force_prompt { "Save As" } else { "Save" }, window, cx);
            return;
        }
        let editor = buffer.editor.clone();
        match (&buffer.path, force_prompt) {
            (Some(path), false) => {
                let path = path.clone();
                self.write_buffer(editor, path, window, cx);
            }
            _ => {
                let directory = buffer
                    .path
                    .as_deref()
                    .and_then(Path::parent)
                    .map(Path::to_path_buf)
                    .or_else(|| std::env::current_dir().ok())
                    .unwrap_or_default();
                let suggested_name = buffer
                    .path
                    .as_deref()
                    .and_then(Path::file_name)
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "untitled.txt".to_owned());
                let receiver = cx.prompt_for_new_path(&directory, Some(&suggested_name));
                cx.spawn_in(window, async move |this, cx| {
                    let Ok(Ok(Some(path))) = receiver.await else {
                        return;
                    };
                    this.update_in(cx, |this, window, cx| {
                        this.write_buffer(editor, path, window, cx)
                    })
                    .ok();
                })
                .detach();
            }
        }
    }

    /// Saves, but first asks when the file on disk changed since we read it, so a newer
    /// version made elsewhere is never replaced without a decision.
    fn write_buffer(
        &mut self,
        editor: Entity<EditorState>,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stale = self
            .buffers
            .iter()
            .find(|buffer| buffer.editor == editor)
            .is_some_and(|buffer| buffer.path.as_deref() == Some(path.as_path()) && disk_stamp(&path) != buffer.stamp);
        if !stale {
            self.write_buffer_now(editor, path, window, cx);
            return;
        }
        let message = format!("{} changed on disk", path.display());
        let receiver = window.prompt(
            PromptLevel::Warning,
            &message,
            Some("Saving now replaces the newer version on disk with this tab's text."),
            &["Overwrite", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if receiver.await == Ok(0) {
                this.update_in(cx, |this, window, cx| {
                    this.write_buffer_now(editor, path, window, cx)
                })
                .ok();
            }
        })
        .detach();
    }

    fn write_buffer_now(
        &mut self,
        editor: Entity<EditorState>,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The one place that writes a tab to disk: a viewer tab's placeholder is never written.
        if self.buffers.iter().any(|buffer| buffer.editor == editor && buffer.huge.is_some()) {
            self.refuse_read_only("Save", window, cx);
            return;
        }
        let canonical = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        let open_elsewhere = self
            .buffers
            .iter()
            .any(|buffer| buffer.editor != editor && buffer.path.as_deref() == Some(canonical.as_path()));
        if open_elsewhere {
            let message = format!("{} is already open in another tab", path.display());
            show_error(window, &message, "Close that tab first, or save under a different name.", cx);
            return;
        }
        let encoding = self
            .buffers
            .iter()
            .find(|buffer| buffer.editor == editor)
            .map_or(Encoding::Utf8, |buffer| buffer.encoding);
        let buffer_settings = self
            .buffers
            .iter()
            .find(|buffer| buffer.editor == editor)
            .map_or_else(|| self.settings.clone(), |buffer| buffer.settings.clone());
        let mut text = editor.read(cx).value().to_string();
        let original = text.clone();
        if buffer_settings.trim_trailing_white_space_on_save {
            text = trim_trailing_white_space(&text);
        }
        if buffer_settings.ensure_newline_at_eof_on_save && !text.is_empty() && !text.ends_with(['\n', '\r']) {
            let crlf = self
                .buffers
                .iter()
                .find(|buffer| buffer.editor == editor)
                .is_some_and(|buffer| buffer.line_ending == "CRLF");
            text.push_str(if crlf { "\r\n" } else { "\n" });
        }
        // The editor inserts a bare "\n" on Enter and on paste, so a CRLF file would end up with
        // mixed endings. Files that were consistently CRLF when opened stay consistently CRLF.
        let was_crlf = self
            .buffers
            .iter()
            .find(|buffer| buffer.editor == editor)
            .is_some_and(|buffer| buffer.line_ending == "CRLF");
        if was_crlf {
            text = text.replace("\r\n", "\n").replace('\n', "\r\n");
        }
        if text != original {
            // set_value does not emit a Change event, so this does not mark the tab dirty.
            let index = self.buffers.iter().position(|buffer| buffer.editor == editor);
            let kept = index.map(|index| self.bookmark_lines(index, cx)).unwrap_or_default();
            let cursor = editor.read(cx).cursor_position();
            editor.update(cx, |editor, cx| {
                editor.set_value(text.clone(), window, cx);
                editor.set_cursor_position(cursor, window, cx);
            });
            if let Some(index) = index {
                self.set_bookmarks(index, &kept, cx);
            }
        }
        let bytes = match encode(&text, encoding) {
            Ok(bytes) => bytes,
            Err(detail) => {
                let message = format!("Could not save {}", path.display());
                show_error(window, &message, &detail, cx);
                return;
            }
        };
        if let Err(error) = std::fs::write(&path, bytes) {
            let message = format!("Could not save {}", path.display());
            let detail = error.to_string();
            show_error(window, &message, &detail, cx);
            return;
        }
        let saved = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        let is_settings_file = settings_path()
            .and_then(|path| std::fs::canonicalize(path).ok())
            .as_deref()
            == Some(canonical.as_path());
        if is_settings_file || canonical.file_name().is_some_and(|name| name == PROJECT_FILE) {
            self.refresh_settings(window, cx);
        }
        if let Some(index) = self.buffers.iter().position(|buffer| buffer.editor == editor) {
            let language = self.buffers[index].syntax.clone().unwrap_or_else(|| language_for(&path));
            editor.update(cx, |editor, cx| {
                if editor.language_name().as_ref() != language {
                    editor.set_highlighter(language, cx);
                }
            });
            self.buffers[index].stamp = disk_stamp(&path);
            self.buffers[index].conflict = false;
            self.set_base_text(index, &text, window, cx);
            self.buffers[index].path = Some(std::fs::canonicalize(&path).unwrap_or(path));
            self.buffers[index].dirty = false;
            if Some(index) == self.active_index() {
                window.set_window_title(&self.buffers[index].window_title());
            }
            cx.notify();
        }
        self.plugin_event(plugin::Event::Save, &saved, window, cx);
    }

    fn close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_index() {
            Some(index) => self.close_index(index, window, cx),
            // cmd-w in an empty pane closes the pane (unless it is the only one).
            None => {
                if self.groups.close_focused_if_empty() {
                    self.refocus(window, cx);
                }
            }
        }
    }

    fn close_index(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(buffer) = self.buffers.get(index) else {
            return;
        };
        if !buffer.dirty {
            self.remove_buffer(index, window, cx);
            return;
        }
        let editor = buffer.editor.clone();
        let message = format!("Discard changes to {}?", buffer.title().trim_end_matches(" \u{25cf}"));
        let receiver = window.prompt(
            PromptLevel::Warning,
            &message,
            Some("Your changes will be lost if you close this tab."),
            &["Discard", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if receiver.await != Ok(0) {
                return;
            }
            this.update_in(cx, |this, window, cx| {
                if let Some(index) = this.buffers.iter().position(|buffer| buffer.editor == editor)
                {
                    this.remove_buffer(index, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Which tabs Close Other Tabs, Close Tabs to the Right and Close All mean, around the tab
    /// `id` (the active one for the palette): the same group for the first two, every tab for
    /// the last.
    fn tabs_to_close(&self, id: Option<u64>, which: CloseWhich) -> Vec<u64> {
        if which == CloseWhich::All {
            return self.buffers.iter().map(|buffer| buffer.id).collect();
        }
        let Some(id) = id else {
            return Vec::new();
        };
        let Some(group) = self.groups.groups().iter().find(|group| group.tabs.contains(&id)) else {
            return Vec::new();
        };
        let position = group.tabs.iter().position(|tab| *tab == id).unwrap_or(0);
        match which {
            CloseWhich::Others => group.tabs.iter().copied().filter(|tab| *tab != id).collect(),
            CloseWhich::ToTheRight => group.tabs[position + 1..].to_vec(),
            CloseWhich::All => unreachable!(),
        }
    }

    /// Closes these tabs. Saved ones close at once; if some have unsaved changes, one dialog
    /// asks whether to discard them, keep those open, or cancel.
    fn close_tabs(&mut self, ids: Vec<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let dirty: Vec<u64> = ids.iter().copied().filter(|id| self.index_of(*id).is_some_and(|index| self.buffers[index].dirty)).collect();
        let close = |this: &mut Self, ids: &[u64], window: &mut Window, cx: &mut Context<Self>| {
            for id in ids {
                if let Some(index) = this.index_of(*id) {
                    this.remove_buffer(index, window, cx);
                }
            }
        };
        if dirty.is_empty() {
            close(self, &ids, window, cx);
            return;
        }
        let names: Vec<String> = dirty
            .iter()
            .filter_map(|id| self.index_of(*id))
            .map(|index| self.buffers[index].title().trim_end_matches(" \u{25cf}").to_owned())
            .collect();
        let message = if names.len() == 1 {
            format!("Discard changes to {}?", names[0])
        } else {
            format!("Discard changes to {} tabs?", names.len())
        };
        let detail = if names.len() == 1 { "The other tabs close either way.".to_owned() } else { names.join(", ") };
        let receiver = window.prompt(PromptLevel::Warning, &message, Some(&detail), &["Discard", "Keep Unsaved Tabs", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| {
            let answer = receiver.await;
            this.update_in(cx, |this, window, cx| match answer {
                Ok(0) => close(this, &ids, window, cx),
                Ok(1) => {
                    let saved: Vec<u64> = ids.iter().copied().filter(|id| !dirty.contains(id)).collect();
                    close(this, &saved, window, cx);
                }
                _ => {}
            })
            .ok();
        })
        .detach();
    }

    fn close_some(&mut self, which: CloseWhich, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.active_buffer().map(|buffer| buffer.id);
        let ids = self.tabs_to_close(active, which);
        self.close_tabs(ids, window, cx);
    }

    /// Sublime's cmd-alt-s: saves every tab with unsaved changes that has a file. Untitled tabs
    /// are left alone (they would each need a Save As dialog).
    fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let targets: Vec<(Entity<EditorState>, PathBuf)> = self
            .buffers
            .iter()
            .filter(|buffer| buffer.dirty && buffer.huge.is_none())
            .filter_map(|buffer| buffer.path.clone().map(|path| (buffer.editor.clone(), path)))
            .collect();
        for (editor, path) in targets {
            self.write_buffer(editor, path, window, cx);
        }
    }

    /// What File: Rename, Reveal and Copy Path act on: the tab `id`, or the active tab.
    fn file_of(&self, id: Option<u64>) -> Option<PathBuf> {
        let index = match id {
            Some(id) => self.index_of(id)?,
            None => self.active_index()?,
        };
        self.buffers[index].path.clone()
    }

    fn file_command(&mut self, command: FileCommand, id: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.file_of(id) else {
            return;
        };
        match command {
            FileCommand::Rename => self.start_file_op(sidebar::FileOp::Rename(path), window, cx),
            FileCommand::RevealInFinder => {
                platform::reveal(&path);
            }
            FileCommand::CopyPath => cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string())),
            FileCommand::CopyRelativePath => {
                let folders = self.project_folders();
                let root = folders.iter().filter(|folder| path.starts_with(folder)).max_by_key(|folder| folder.components().count());
                let shown = root.and_then(|root| path.strip_prefix(root).ok()).unwrap_or(&path);
                cx.write_to_clipboard(ClipboardItem::new_string(shown.display().to_string()));
            }
            FileCommand::RevealInSidebar => {
                match self.sidebar.as_mut().and_then(|sidebar| sidebar.tree_of(&path)) {
                    Some(tree) => tree.reveal(&path),
                    // Closed (or the file is outside its folders): open it, around the file if
                    // one of the folders holds it.
                    None => {
                        self.open_sidebar(window, cx);
                        if let Some(tree) = self.sidebar.as_mut().and_then(|sidebar| sidebar.tree_of(&path)) {
                            tree.reveal(&path);
                        }
                    }
                }
                cx.notify();
            }
        }
    }

    /// The right-click menu on a tab's title.
    fn tab_menu(&self, id: u64, cx: &Context<Self>) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let this = cx.weak_entity();
        move |menu, _, _| {
            let item = |label: &'static str, which: Option<CloseWhich>| {
                let this = this.clone();
                PopupMenuItem::new(label).on_click(move |_, window, cx| {
                    this.update(cx, |this, cx| match which {
                        None => {
                            if let Some(index) = this.index_of(id) {
                                this.close_index(index, window, cx);
                            }
                        }
                        Some(which) => {
                            let ids = this.tabs_to_close(Some(id), which);
                            this.close_tabs(ids, window, cx);
                        }
                    })
                    .ok();
                })
            };
            let file_item = |label: &'static str, command: FileCommand| {
                let this = this.clone();
                PopupMenuItem::new(label).on_click(move |_, window, cx| {
                    this.update(cx, |this, cx| this.file_command(command, Some(id), window, cx)).ok();
                })
            };
            menu.item(item("Close", None))
                .item(item("Close Other Tabs", Some(CloseWhich::Others)))
                .item(item("Close Tabs to the Right", Some(CloseWhich::ToTheRight)))
                .separator()
                .item(item("Close All", Some(CloseWhich::All)))
                .separator()
                .item(file_item("Rename\u{2026}", FileCommand::Rename))
                .item(file_item("Reveal in Side Bar", FileCommand::RevealInSidebar))
                .item(file_item("Reveal in Finder", FileCommand::RevealInFinder))
                .item(file_item("Copy Path", FileCommand::CopyPath))
                .item(file_item("Copy Relative Path", FileCommand::CopyRelativePath))
        }
    }

    fn remove_buffer(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let removed = self.buffers.remove(index);
        // The group picks its next active tab, and closes if this was its last one.
        self.groups.remove(removed.id);
        if let Some(path) = removed.path {
            self.release_waiters(&path);
            self.closed_paths.push(path);
        }
        if self.buffers.is_empty() {
            self.new_buffer(None, String::new(), Encoding::Utf8, window, cx);
            return;
        }
        self.refocus(window, cx);
    }

    fn next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.groups.cycle(1).and_then(|id| self.index_of(id)) {
            self.activate(index, window, cx);
        }
    }

    fn previous_tab(&mut self, _: &PreviousTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.groups.cycle(-1).and_then(|id| self.index_of(id)) {
            self.activate(index, window, cx);
        }
    }

    fn move_tab_left(&mut self, _: &MoveTabLeft, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.groups.active() {
            self.groups.move_within(id, -1);
            cx.notify();
        }
    }

    fn move_tab_right(&mut self, _: &MoveTabRight, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.groups.active() {
            self.groups.move_within(id, 1);
            cx.notify();
        }
    }

    /// View: Layout: switches between one pane, columns, rows and the grid.
    fn set_layout(&mut self, layout: layout::Layout, window: &mut Window, cx: &mut Context<Self>) {
        self.groups.set_layout(layout);
        self.refocus(window, cx);
    }

    /// Focuses pane `group` (zero-based), if the layout has it.
    fn focus_group(&mut self, group: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.groups.focus_group(group) {
            self.refocus(window, cx);
        }
    }

    fn focus_group_step(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.groups.focus_step(delta);
        self.refocus(window, cx);
    }

    /// Moves the active tab to pane `group`, which gets the focus. A layout with one pane
    /// first becomes two columns, as in Sublime Text.
    fn move_tab_to_group(&mut self, group: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.groups.active() else {
            return;
        };
        if self.groups.groups().len() == 1 && group == 1 {
            self.groups.set_layout(layout::Layout::Columns(2));
        }
        if self.groups.move_to_group(id, group) {
            self.refocus(window, cx);
        }
    }

    /// Moves the active tab to the next (`delta` 1) or previous (-1) pane, wrapping around.
    fn move_tab_step(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.groups.groups().len();
        if count == 1 {
            if delta > 0 {
                self.move_tab_to_group(1, window, cx);
            }
            return;
        }
        let target = (self.groups.focused() as isize + delta).rem_euclid(count as isize) as usize;
        self.move_tab_to_group(target, window, cx);
    }

    /// Writes every tab to the session file. Unsaved and untitled text is stored in full so
    /// quitting never loses it; clean files are stored by path and read from disk again.
    fn save_session(&self, cx: &App) -> Result<(), String> {
        let path = session_path().ok_or("no home directory")?;
        let mut saved_ids: Vec<u64> = Vec::new();
        let buffers: Vec<serde_json::Value> = self
            .buffers
            .iter()
            .filter_map(|buffer| {
                let entry = Self::session_entry(buffer, cx)?;
                saved_ids.push(buffer.id);
                Some(entry)
            })
            .collect();
        let position = |id: u64| saved_ids.iter().position(|saved| *saved == id);
        // "active" is the focused tab, as before split panes, so an older nanosub can still
        // read the file; "layout", "groups" and "active_group" are new.
        let active = self.groups.active().and_then(position);
        let mut session = serde_json::json!({
            "active": active,
            "buffers": buffers,
            "sidebar_width": self.sidebar_width,
            "folders": self.folders.iter().map(|folder| folder.to_string_lossy().into_owned()).collect::<Vec<_>>(),
            "sidebar_open": self.sidebar.is_some(),
            "recent_files": self.recent_paths.iter().map(|path| path.to_string_lossy().into_owned()).collect::<Vec<_>>(),
            "recent_folders": self.recent_folders.iter().map(|path| path.to_string_lossy().into_owned()).collect::<Vec<_>>(),
        });
        if let (Some(session), serde_json::Value::Object(groups)) = (session.as_object_mut(), self.groups.to_session(position)) {
            session.extend(groups);
        }
        let directory = path.parent().ok_or("bad session path")?;
        std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, session.to_string()).map_err(|error| error.to_string())?;
        std::fs::rename(&temporary, &path).map_err(|error| error.to_string())
    }

    /// One tab as stored in the session; None for an empty untitled tab, which is not kept.
    fn session_entry(buffer: &Buffer, cx: &App) -> Option<serde_json::Value> {
        if buffer.huge.is_some() {
            // By path only, never text: restored in the viewer from the file on disk.
            return Some(serde_json::json!({
                "path": buffer.path.as_ref().map(|path| path.to_string_lossy().into_owned()),
                "encoding": buffer.encoding.key(),
                "untitled_number": 0,
                "dirty": false,
                "huge": true,
            }));
        }
        let state = buffer.editor.read(cx);
        let text = state.value();
        if buffer.path.is_none() && !buffer.dirty && text.is_empty() {
            return None;
        }
        let cursor = state.cursor_position();
        let mut entry = serde_json::json!({
            "path": buffer.path.as_ref().map(|path| path.to_string_lossy().into_owned()),
            "encoding": buffer.encoding.key(),
            "untitled_number": buffer.untitled_number,
            "dirty": buffer.dirty,
            "cursor": [cursor.line, cursor.character],
        });
        if let Some(syntax) = &buffer.syntax {
            entry["syntax"] = serde_json::Value::String(syntax.clone());
        }
        if let Some(marks) = &buffer.bookmarks {
            let lines = bookmarks::lines_of(&text, &marks.gutter.get_ranges(cx));
            if !lines.is_empty() {
                entry["bookmarks"] = serde_json::json!(lines);
            }
        }
        if buffer.dirty || buffer.path.is_none() {
            entry["text"] = serde_json::Value::String(text.to_string());
        }
        Some(entry)
    }

    fn restore_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = session_path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        else {
            return;
        };
        let Some(entries) = session["buffers"].as_array() else {
            return;
        };
        let mut restored_indexes = Vec::new();
        for (position, entry) in entries.iter().enumerate() {
            let path = entry["path"].as_str().map(PathBuf::from);
            let dirty = entry["dirty"].as_bool().unwrap_or(false);
            if entry["text"].is_null()
                && let Some(path) = &path
                && self.should_view(path)
            {
                let before = self.buffers.len();
                self.open_huge(path.clone(), window, cx);
                if self.buffers.len() > before {
                    restored_indexes.push((position, before));
                    // A legacy encoding chosen for the viewer is kept across restarts.
                    if let Encoding::Legacy(legacy) = Encoding::from_key(entry["encoding"].as_str().unwrap_or("utf8"))
                        && let Some(view) = self.buffers[before].huge.clone()
                        && view.update(cx, |view, cx| view.set_legacy_encoding(Some(legacy), cx)).is_ok()
                    {
                        self.buffers[before].encoding = Encoding::Legacy(legacy);
                    }
                }
                continue;
            }
            let (text, encoding) = match (entry["text"].as_str(), &path) {
                (Some(text), _) => (
                    text.to_owned(),
                    Encoding::from_key(entry["encoding"].as_str().unwrap_or("utf8")),
                ),
                (None, Some(path)) => match std::fs::read(path).map_err(|e| e.to_string()).and_then(decode) {
                    Ok(decoded) => decoded,
                    Err(_) => continue,
                },
                (None, None) => continue,
            };
            let before = self.buffers.len();
            self.new_buffer(path, text, encoding, window, cx);
            if self.buffers.len() == before {
                continue;
            }
            if dirty && let Some(path) = self.buffers[before].path.clone()
                && std::fs::metadata(&path).is_ok_and(|metadata| metadata.len() <= diff::MAX_DIFF_BYTES as u64)
                && let Ok((on_disk, _)) = std::fs::read(&path).map_err(|e| e.to_string()).and_then(decode)
            {
                self.set_base_text(before, &on_disk, window, cx);
            }
            let buffer = &mut self.buffers[before];
            buffer.dirty = dirty;
            if buffer.untitled_number != 0 {
                let saved = entry["untitled_number"].as_u64().unwrap_or(0) as usize;
                if saved > 0 {
                    buffer.untitled_number = saved;
                    self.next_untitled_number = self.next_untitled_number.max(saved + 1);
                }
            }
            if let Some([line, column]) = entry["cursor"].as_array().map(Vec::as_slice) {
                let position = CursorPosition::new(
                    line.as_u64().unwrap_or(0) as u32,
                    column.as_u64().unwrap_or(0) as u32,
                );
                self.buffers[before]
                    .editor
                    .update(cx, |editor, cx| editor.set_cursor_position(position, window, cx));
            }
            if let Some(syntax) = entry["syntax"].as_str() {
                self.set_buffer_syntax(before, syntax.to_owned(), cx);
            }
            if let Some(lines) = entry["bookmarks"].as_array() {
                let lines: Vec<usize> = lines.iter().filter_map(|line| line.as_u64()).map(|line| line as usize).collect();
                self.set_bookmarks(before, &lines, cx);
            }
            restored_indexes.push((position, before));
        }
        if let Some(width) = session["sidebar_width"].as_f64().filter(|width| (120.0..=640.0).contains(width)) {
            self.sidebar_width = width as f32;
        }
        self.folders = session_folders(&session);
        // Tabs restored above were just put first; the saved order follows.
        for path in session_paths(&session, "recent_files", false) {
            if !self.recent_paths.contains(&path) {
                self.recent_paths.push(path);
            }
        }
        self.recent_paths.truncate(50);
        self.recent_folders = session_paths(&session, "recent_folders", true);
        // Which tab goes in which group: positions in the file become the new tabs' ids.
        // A file without "layout" (written before split panes) gives one group, as before.
        let mut ids: Vec<Option<u64>> = vec![None; entries.len()];
        for (position, index) in &restored_indexes {
            ids[*position] = Some(self.buffers[*index].id);
        }
        // Tabs that were open before the restore (none today) must not drop out of the window.
        let unlisted: Vec<Option<u64>> = self.buffers.iter().map(|buffer| Some(buffer.id)).filter(|id| !ids.contains(id)).collect();
        ids.extend(unlisted);
        self.groups = layout::Groups::from_session(&session, &ids);
        self.refocus(window, cx);
        if session["sidebar_open"].as_bool() == Some(true) && !self.project_folders().is_empty() {
            self.open_sidebar(window, cx);
        }
    }

    /// Whether the app may exit now. The session is saved first; only if that fails do we fall
    /// back to asking about unsaved tabs.
    fn ready_to_exit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.session_enabled && self.settings.hot_exit && self.save_session(cx).is_ok() {
            return true;
        }
        self.confirm_unsaved(window, cx)
    }

    fn goto_anything(&mut self, _: &GotoAnything, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(PaletteMode::Files, window, cx);
    }

    fn toggle_sidebar(&mut self, _: &ToggleSidebar, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar.take().is_none() && !self.project_folders().is_empty() {
            self.open_sidebar(window, cx);
        }
        cx.notify();
    }

    /// Re-reads `git status` for each folder in the sidebar on a background thread (each
    /// folder may be its own repository).
    /// Also re-reads each folder's file list, so files made, deleted or renamed outside
    /// nanosub show up; the tree is only rebuilt when the list changed.
    fn refresh_git_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let roots = self.sidebar.as_ref().map(Sidebar::roots).unwrap_or_default();
        for root in roots {
            cx.spawn_in(window, async move |this, cx| {
                let lookup = root.clone();
                let (statuses, listing) = cx
                    .background_executor()
                    .spawn(async move { (git_statuses(&lookup), sidebar::tree_listing(&lookup)) })
                    .await;
                this.update(cx, |this, cx| {
                    if let Some(tree) = this.sidebar.as_mut().and_then(|sidebar| sidebar.folders.iter_mut().find(|tree| tree.root == root)) {
                        tree.set_listing(listing);
                        tree.set_git(statuses.unwrap_or_default());
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    /// The project's folders: the ones added, or else the folder found from the active file.
    fn project_folders(&self) -> Vec<PathBuf> {
        if !self.folders.is_empty() {
            return self.folders.clone();
        }
        let active = self.active_buffer().and_then(|buffer| buffer.path.as_deref());
        project_root(active).into_iter().collect()
    }

    /// Adds folders to the project and shows them in the sidebar. Paths that are not folders,
    /// or already in the project, are skipped.
    fn add_folders(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.folders.len();
        for path in paths {
            let path = std::fs::canonicalize(&path).unwrap_or(path);
            if path.is_dir() {
                self.recent_folders.retain(|recent| *recent != path);
                self.recent_folders.insert(0, path.clone());
                self.recent_folders.truncate(20);
            }
            if path.is_dir() && !self.folders.contains(&path) {
                self.folders.push(path);
            }
        }
        if self.folders.len() != before || self.sidebar.is_none() {
            self.open_sidebar(window, cx);
        }
    }

    fn add_folder_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Add to Project".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            this.update_in(cx, |this, window, cx| this.add_folders(paths, window, cx)).ok();
        })
        .detach();
    }

    fn remove_folder(&mut self, folder: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.folders.retain(|kept| kept != folder);
        self.after_folders_removed(window, cx);
    }

    fn remove_all_folders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.folders.clear();
        self.after_folders_removed(window, cx);
    }

    /// With no folders left the sidebar goes back to the folder of the active file.
    fn after_folders_removed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar.is_some() {
            if self.project_folders().is_empty() {
                self.sidebar = None;
            } else {
                self.open_sidebar(window, cx);
            }
        }
        cx.notify();
    }

    /// Runs a command from the table; the palette and custom key bindings both come here.
    fn run_palette_command(&mut self, command: PaletteCommand, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            PaletteCommand::Open => self.open(&Open, window, cx),
            PaletteCommand::NewFile => self.new_file(&NewFile, window, cx),
            PaletteCommand::Save => self.save(&Save, window, cx),
            PaletteCommand::SaveAs => self.save_as(&SaveAs, window, cx),
            PaletteCommand::CloseTab => self.close_tab(&CloseTab, window, cx),
            PaletteCommand::NextTab => self.next_tab(&NextTab, window, cx),
            PaletteCommand::PreviousTab => self.previous_tab(&PreviousTab, window, cx),
            PaletteCommand::MoveTabLeft => self.move_tab_left(&MoveTabLeft, window, cx),
            PaletteCommand::MoveTabRight => self.move_tab_right(&MoveTabRight, window, cx),
            PaletteCommand::GotoLine => self.goto_line(&GotoLine, window, cx),
            PaletteCommand::GotoAnything => self.goto_anything(&GotoAnything, window, cx),
            PaletteCommand::FindInProject => self.find_in_project(&FindInProject, window, cx),
            PaletteCommand::ToggleSidebar => self.toggle_sidebar(&ToggleSidebar, window, cx),
            PaletteCommand::OpenSettings => self.open_settings(&OpenSettings, window, cx),
            PaletteCommand::OpenSettingsFile => self.open_settings_file(&OpenSettingsFile, window, cx),
            PaletteCommand::AddFolder => self.add_folder_dialog(window, cx),
            PaletteCommand::RemoveAllFolders => self.remove_all_folders(window, cx),
            PaletteCommand::FindInFile | PaletteCommand::ReplaceInFile => {
                let replace = matches!(command, PaletteCommand::ReplaceInFile);
                if self.active_is_huge() {
                    if replace {
                        self.refuse_read_only("Replace", window, cx);
                    } else {
                        window.dispatch_action(Box::new(huge::Find), cx);
                    }
                } else if let Some(editor) = self.active_buffer().map(|buffer| buffer.editor.clone()) {
                    // gpui-kit's find panel; in replace mode it shows the replace field too.
                    editor.update(cx, |editor, cx| editor.open_search(replace, cx));
                }
            }
            PaletteCommand::OpenKeyBindings => self.open_key_bindings(&OpenKeyBindings, window, cx),
            PaletteCommand::OpenSnippets => self.open_snippets(&OpenSnippets, window, cx),
            PaletteCommand::FindInLargeFile => {
                // The viewer listens for its own Find action; the palette has closed, so it has focus.
                if self.active_is_huge() {
                    window.dispatch_action(Box::new(huge::Find), cx);
                }
            }
            PaletteCommand::ReplaceInProject => self.replace_in_project(&ReplaceInProject, window, cx),
            PaletteCommand::FindInOpenFiles => self.open_palette(PaletteMode::SearchOpen, window, cx),
            PaletteCommand::ReplaceInOpenFiles => self.open_palette(PaletteMode::ReplaceOpen, window, cx),
            PaletteCommand::ReopenClosedTab => self.reopen_closed_tab(&ReopenClosedTab, window, cx),
            PaletteCommand::ConvertLineEndingsLf => self.convert_line_endings(false, window, cx),
            PaletteCommand::ConvertLineEndingsCrlf => self.convert_line_endings(true, window, cx),
            PaletteCommand::ConvertIndentToSpaces => self.convert_indentation_command(false, window, cx),
            PaletteCommand::ConvertIndentToTabs => self.convert_indentation_command(true, window, cx),
            PaletteCommand::ReopenWithEncoding => self.open_palette(PaletteMode::Encodings, window, cx),
            PaletteCommand::ToggleDistractionFree => self.toggle_distraction_free(&ToggleDistractionFree, window, cx),
            PaletteCommand::GotoSymbol => self.goto_symbol(&GotoSymbol, window, cx),
            PaletteCommand::ToggleComment => self.run_text_command(textops::toggle_line_comment, window, cx),
            PaletteCommand::ToggleMonitoring => self.toggle_monitoring(window, cx),
            PaletteCommand::ToggleBookmark => self.toggle_bookmark(window, cx),
            PaletteCommand::NextBookmark => self.jump_to_bookmark(true, window, cx),
            PaletteCommand::PreviousBookmark => self.jump_to_bookmark(false, window, cx),
            PaletteCommand::ClearBookmarks => {
                if let Some(index) = self.active_index() {
                    self.set_bookmarks(index, &[], cx);
                }
            }
            PaletteCommand::GotoBookmark => self.open_palette(PaletteMode::Bookmarks, window, cx),
            PaletteCommand::ColumnEditor => {
                if self.active_is_huge() {
                    self.refuse_read_only("Column Editor", window, cx);
                } else if !self.refuse_following(window, cx) {
                    self.open_palette(PaletteMode::Column, window, cx);
                }
            }
            PaletteCommand::ToggleBlockComment => self.run_text_command(textops::toggle_block_comment, window, cx),
            PaletteCommand::DuplicateLine => self.run_text_command(textops::duplicate_line, window, cx),
            PaletteCommand::DeleteLine => self.run_text_command(textops::delete_line, window, cx),
            PaletteCommand::SwapLineUp => self.run_text_command(textops::swap_line_up, window, cx),
            PaletteCommand::SwapLineDown => self.run_text_command(textops::swap_line_down, window, cx),
            PaletteCommand::JoinLines => self.run_text_command(textops::join_lines, window, cx),
            PaletteCommand::SortLines => self.run_text_command(textops::sort_lines, window, cx),
            PaletteCommand::SortLinesCaseSensitive => self.run_text_command(textops::sort_lines_case_sensitive, window, cx),
            PaletteCommand::ReverseLines => self.run_text_command(textops::reverse_lines, window, cx),
            PaletteCommand::UniqueLines => self.run_text_command(textops::unique_lines, window, cx),
            PaletteCommand::RemoveEmptyLines => self.run_text_command(textops::remove_empty_lines, window, cx),
            PaletteCommand::UpperCase => self.run_text_command(textops::upper_case, window, cx),
            PaletteCommand::LowerCase => self.run_text_command(textops::lower_case, window, cx),
            PaletteCommand::TitleCase => self.run_text_command(textops::title_case, window, cx),
            PaletteCommand::SwapCase => self.run_text_command(textops::swap_case, window, cx),
            PaletteCommand::JumpToMatchingBracket => self.run_text_command(textops::jump_to_matching_bracket, window, cx),
            PaletteCommand::ExpandSelectionToBrackets => self.run_text_command(textops::expand_to_brackets, window, cx),
            PaletteCommand::ExpandSelectionToLine => self.run_text_command(textops::expand_to_line, window, cx),
            PaletteCommand::ExpandSelectionToIndentation => self.run_text_command(textops::expand_to_indentation, window, cx),
            PaletteCommand::UseSelectionForFind => self.use_selection_for_find(window, cx),
            PaletteCommand::FindNext => self.find_next(true, window, cx),
            PaletteCommand::FindPrevious => self.find_next(false, window, cx),
            PaletteCommand::IncrementalFind => self.run_palette_command(PaletteCommand::FindInFile, window, cx),
            PaletteCommand::SetSyntax => self.open_palette(PaletteMode::Syntaxes, window, cx),
            PaletteCommand::SaveAll => self.save_all(window, cx),
            PaletteCommand::CloseOtherTabs => self.close_some(CloseWhich::Others, window, cx),
            PaletteCommand::CloseTabsToRight => self.close_some(CloseWhich::ToTheRight, window, cx),
            PaletteCommand::CloseAll => self.close_some(CloseWhich::All, window, cx),
            PaletteCommand::OpenRecent => self.open_palette(PaletteMode::Recent, window, cx),
            PaletteCommand::ClearRecent => { self.recent_paths.clear(); self.recent_folders.clear(); },
            PaletteCommand::RenameFile => self.file_command(FileCommand::Rename, None, window, cx),
            PaletteCommand::RevealInSidebar => self.file_command(FileCommand::RevealInSidebar, None, window, cx),
            PaletteCommand::RevealInFinder => self.file_command(FileCommand::RevealInFinder, None, window, cx),
            PaletteCommand::CopyFilePath => self.file_command(FileCommand::CopyPath, None, window, cx),
            PaletteCommand::CopyRelativePath => self.file_command(FileCommand::CopyRelativePath, None, window, cx),
            PaletteCommand::QuickAddNext => self.quick_add_next(&QuickAddNext, window, cx),
            PaletteCommand::QuickSkipNext => self.quick_skip_next(&QuickSkipNext, window, cx),
            PaletteCommand::UndoSelection => self.undo_selection(&UndoSelection, window, cx),
            PaletteCommand::SelectAllOccurrences => self.select_all_occurrences(&SelectAllOccurrences, window, cx),
            PaletteCommand::SplitSelectionIntoLines => self.split_selection_into_lines(&SplitSelectionIntoLines, window, cx),
            PaletteCommand::RunBuild => self.run_build(&RunBuild, window, cx),
            PaletteCommand::ChooseBuild => self.open_palette(PaletteMode::Builds, window, cx),
            PaletteCommand::CancelBuild => self.cancel_build(&CancelBuild, window, cx),
            PaletteCommand::NextBuildError => self.jump_to_build_error(true, window, cx),
            PaletteCommand::PreviousBuildError => self.jump_to_build_error(false, window, cx),
            PaletteCommand::CloseBuildOutput => self.close_build_output(&CloseBuildOutput, window, cx),
            PaletteCommand::OpenInEditorAnyway => self.open_in_editor_anyway(&OpenInEditorAnyway, window, cx),
            PaletteCommand::NextChange => self.jump_to_change(true, window, cx),
            PaletteCommand::PreviousChange => self.jump_to_change(false, window, cx),
            PaletteCommand::SetLayout(layout) => self.set_layout(layout, window, cx),
            PaletteCommand::FocusGroup(group) => self.focus_group(group, window, cx),
            PaletteCommand::MoveTabToGroup(group) => self.move_tab_to_group(group, window, cx),
            PaletteCommand::FocusNextGroup => self.focus_group_step(1, window, cx),
            PaletteCommand::FocusPreviousGroup => self.focus_group_step(-1, window, cx),
            PaletteCommand::MoveTabToNextGroup => self.move_tab_step(1, window, cx),
            PaletteCommand::MoveTabToPreviousGroup => self.move_tab_step(-1, window, cx),
            PaletteCommand::ToggleViMode => {
                self.set_vi_enabled(!self.vi_enabled, cx);
                self.refocus(window, cx);
            }
            PaletteCommand::ToggleMinimap => {
                self.minimap_enabled = !self.minimap_enabled;
                self.minimap_drag = None;
                cx.notify();
            }
            PaletteCommand::SelectTheme => self.open_palette(PaletteMode::Themes, window, cx),
            PaletteCommand::SelectFont => self.open_palette(PaletteMode::Fonts, window, cx),
            PaletteCommand::IncreaseFontSize | PaletteCommand::DecreaseFontSize => {
                let step = if matches!(command, PaletteCommand::IncreaseFontSize) { 1.0 } else { -1.0 };
                let current = self.settings.font_size.unwrap_or(cx.theme().mono_font_size.as_f32());
                let size = step_font_size(current, step);
                self.write_setting("font_size", serde_json::json!(size as u32), window, cx);
            }
            PaletteCommand::ResetFontSize => self.write_setting("font_size", serde_json::Value::Null, window, cx),
            PaletteCommand::Plugin(index) => self.run_plugin_command(index, window, cx),
            PaletteCommand::Quit => self.quit(&Quit, window, cx),
        }
    }

    fn open_snippets(&mut self, _: &OpenSnippets, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = snippets_path() else {
            return;
        };
        if !path.exists() {
            let created = path
                .parent()
                .map(std::fs::create_dir_all)
                .transpose()
                .and_then(|_| std::fs::write(&path, DEFAULT_SNIPPETS_JSON));
            if let Err(error) = created {
                let message = format!("Could not create {}", path.display());
                show_error(window, &message, &error.to_string(), cx);
                return;
            }
        }
        self.open_paths(vec![path], window, cx);
    }

    /// Tab: expands the snippet whose trigger stands before the cursor, or moves to the next
    /// stop of the snippet being filled in. Anything else is left to the editor (indent).
    fn expand_snippet(&mut self, _: &ExpandSnippet, window: &mut Window, cx: &mut Context<Self>) {
        let Some(buffer) = self.active_buffer() else {
            cx.propagate();
            return;
        };
        let editor = buffer.editor.clone();
        if self.active_is_huge() || !editor.focus_handle(cx).contains_focused(window, cx) {
            cx.propagate();
            return;
        }
        let (tab_size, hard_tabs) = buffer.detected_indent.unwrap_or((buffer.settings.tab_size, !buffer.settings.translate_tabs_to_spaces));
        let tab = if hard_tabs { "\t".to_owned() } else { " ".repeat(tab_size) };
        let language = editor.read(cx).language_name().to_string();
        let user = &self.user_snippets;
        let session = self.snippet_session.take().filter(|session| session.editor == editor);
        let next_session = editor.update(cx, |state, cx| -> Option<Option<SnippetSession>> {
            let text = state.value().to_string();
            let selected = state.selected_range();
            if let Some(mut session) = session {
                snippet::shift_stops(&mut session.stops, session.current, text.len() as isize - session.len as isize);
                let here = &session.stops[session.current];
                if selected.start >= here.start && selected.end <= here.end && session.current + 1 < session.stops.len() {
                    session.current += 1;
                    session.len = text.len();
                    state.set_selected_range(session.stops[session.current].clone(), cx);
                    // The last stop ends the snippet; the next Tab indents again.
                    return Some((session.current + 1 < session.stops.len()).then_some(session));
                }
            }
            if !selected.is_empty() {
                return None;
            }
            let word = snippet::trigger_before(&text, selected.start)?;
            let found = snippet::find(user, &text[word.clone()], &language)?;
            let line_start = text[..word.start].rfind('\n').map_or(0, |at| at + 1);
            let indent: String = text[line_start..word.start].chars().take_while(|ch| *ch == ' ' || *ch == '\t').collect();
            let expanded = snippet::expand(&found.content, &indent, &tab);
            state.set_selected_range(word.clone(), cx);
            state.replace(expanded.text.clone(), window, cx);
            let stops: Vec<_> = expanded.stops.iter().map(|stop| stop.start + word.start..stop.end + word.start).collect();
            state.set_selected_range(stops[0].clone(), cx);
            let len = text.len() - word.len() + expanded.text.len();
            Some((stops.len() > 1).then_some(SnippetSession { editor: cx.entity(), stops, current: 0, len }))
        });
        match next_session {
            Some(session) => self.snippet_session = session,
            None => cx.propagate(),
        }
    }

    fn open_key_bindings(&mut self, _: &OpenKeyBindings, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = keymap_path() else {
            return;
        };
        if !path.exists() {
            let created = path
                .parent()
                .map(std::fs::create_dir_all)
                .transpose()
                .and_then(|_| std::fs::write(&path, DEFAULT_KEYMAP_JSON));
            if let Err(error) = created {
                let message = format!("Could not create {}", path.display());
                show_error(window, &message, &error.to_string(), cx);
                return;
            }
        }
        self.open_paths(vec![path], window, cx);
    }

    /// Shows or hides the settings screen (`cmd-,`).
    fn open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.close_settings(&CloseSettings, window, cx);
            return;
        }
        self.close_palette(window, cx);
        self.goto = None;
        self.font_families(cx);
        self.settings_open = true;
        self.settings_focus.focus(window, cx);
        cx.notify();
    }

    fn close_settings(&mut self, _: &CloseSettings, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.settings_open = false;
            self.refocus(window, cx);
            cx.notify();
        }
    }

    /// Opens `settings.json` in a tab, creating it with the defaults if it is missing.
    fn open_settings_file(&mut self, _: &OpenSettingsFile, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = false;
        let Some(path) = settings_path() else {
            return;
        };
        if !path.exists() {
            let created = path
                .parent()
                .map(std::fs::create_dir_all)
                .transpose()
                .and_then(|_| std::fs::write(&path, DEFAULT_SETTINGS_JSON));
            if let Err(error) = created {
                let message = format!("Could not create {}", path.display());
                show_error(window, &message, &error.to_string(), cx);
                return;
            }
        }
        self.open_paths(vec![path], window, cx);
    }

    /// The editor tabs' current text for Find and Replace in Open Files, in tab-bar order
    /// (group by group). Viewer tabs are left out: their text is not in memory; so are tabs
    /// being monitored (tail -f) when replacing, as they are read-only. A file tab is
    /// labelled by its path inside a project folder, or its name.
    fn open_texts(&self, replacing: bool, cx: &App) -> Vec<OpenText> {
        let folders = self.project_folders();
        let ids = self.groups.groups().iter().flat_map(|group| group.tabs.clone());
        ids.filter_map(|id| self.index_of(id))
            .map(|index| &self.buffers[index])
            .filter(|buffer| buffer.huge.is_none() && !(replacing && buffer.following))
            .map(|buffer| {
                let label = match &buffer.path {
                    Some(path) => folders
                        .iter()
                        .find_map(|folder| path.strip_prefix(folder).ok())
                        .map_or_else(|| buffer.title_name(), |relative| relative.display().to_string()),
                    None => buffer.title_name(),
                };
                OpenText { id: buffer.id, label, text: buffer.editor.read(cx).value().to_string() }
            })
            .collect()
    }

    /// Puts the planned text into each tab as one undo step (select all, replace), keeping the
    /// cursor where it was, and marks the tab unsaved. Nothing is written to disk. A tab
    /// closed or turned into a viewer since the preview is skipped.
    fn apply_replace_open(&mut self, plan: &[(u64, String)], window: &mut Window, cx: &mut Context<Self>) {
        let mut changed = 0;
        for (id, text) in plan {
            let Some(index) = self.index_of(*id).filter(|index| self.buffers[*index].huge.is_none() && !self.buffers[*index].following) else {
                continue;
            };
            let editor = self.buffers[index].editor.clone();
            editor.update(cx, |state, cx| {
                let cursor = same_place(&state.value().to_string(), state.selected_range().start, text);
                let all = state.value().len();
                state.set_selected_range(0..all, cx);
                state.replace(text.clone(), window, cx);
                state.set_selected_range(cursor..cursor, cx);
            });
            // `replace` may not report a change for a tab that is not shown, so mark it here.
            self.buffers[index].dirty = true;
            self.schedule_diff(index, window, cx);
            changed += 1;
        }
        if let Some(buffer) = self.active_buffer() {
            window.set_window_title(&buffer.window_title());
        }
        let message = format!("Replaced in {changed} tab(s)");
        drop(window.prompt(PromptLevel::Info, &message, Some(&format!("The tabs are changed but not saved; {}-z undoes each one.", keys::PRIMARY)), &["OK"], cx));
        cx.notify();
    }

    /// Writes the planned files. Files open in a tab are skipped, so unsaved text is never
    /// overwritten and an open buffer never goes stale.
    fn apply_replace(&mut self, plan: &[(PathBuf, String)], window: &mut Window, cx: &mut Context<Self>) {
        let open: Vec<&Path> = self
            .buffers
            .iter()
            .filter_map(|buffer| buffer.path.as_deref())
            .collect();
        let (mut written, mut skipped, mut failed) = (Vec::new(), Vec::new(), Vec::new());
        for (path, text) in plan {
            let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
            if open.contains(&canonical.as_path()) {
                skipped.push(path.display().to_string());
            } else if let Err(error) = std::fs::write(path, text) {
                failed.push(format!("{}: {error}", path.display()));
            } else {
                written.push(path.display().to_string());
            }
        }
        let mut detail = String::new();
        if !skipped.is_empty() {
            detail.push_str(&format!("Skipped (open in a tab): {}\n", skipped.join(", ")));
        }
        if !failed.is_empty() {
            detail.push_str(&format!("Failed: {}\n", failed.join(", ")));
        }
        let message = format!("Replaced in {} file(s)", written.len());
        drop(window.prompt(PromptLevel::Info, &message, Some(detail.as_str()), &["OK"], cx));
    }

    fn convert_line_endings(&mut self, crlf: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_is_huge() {
            self.refuse_read_only("Convert Line Endings", window, cx);
            return;
        }
        if self.refuse_following(window, cx) {
            return;
        }
        let Some(buffer) = self.active_index().map(|index| &mut self.buffers[index]) else {
            return;
        };
        let editor = buffer.editor.clone();
        let text = editor.read(cx).value().to_string().replace("\r\n", "\n");
        let text = if crlf { text.replace('\n', "\r\n") } else { text };
        buffer.line_ending = if crlf { "CRLF" } else { "LF" };
        buffer.dirty = true;
        let index = self.active_index().unwrap_or_default();
        let kept = self.bookmark_lines(index, cx);
        let cursor = editor.read(cx).cursor_position();
        editor.update(cx, |editor, cx| {
            editor.set_value(text, window, cx);
            editor.set_cursor_position(cursor, window, cx);
        });
        self.set_bookmarks(index, &kept, cx);
        self.refocus(window, cx);
    }

    fn convert_indentation_command(&mut self, to_tabs: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_is_huge() {
            self.refuse_read_only("Convert Indentation", window, cx);
            return;
        }
        if self.refuse_following(window, cx) {
            return;
        }
        let Some(buffer) = self.active_index().map(|index| &mut self.buffers[index]) else {
            return;
        };
        let editor = buffer.editor.clone();
        let tab_size = buffer.detected_indent.map_or(buffer.settings.tab_size, |(size, _)| size);
        let text = editor.read(cx).value().to_string();
        let converted = convert_indentation(&text, tab_size, to_tabs);
        if converted != text {
            buffer.dirty = true;
            let index = self.active_index().unwrap_or_default();
            let kept = self.bookmark_lines(index, cx);
            let cursor = editor.read(cx).cursor_position();
            editor.update(cx, |editor, cx| {
                editor.set_value(converted, window, cx);
                editor.set_cursor_position(cursor, window, cx);
            });
            self.set_bookmarks(index, &kept, cx);
        }
        self.refocus(window, cx);
    }

    /// Called every two seconds. A clean tab whose file changed is reloaded; a tab with unsaved
    /// changes is marked instead and asks before it saves over the newer file.
    fn check_external_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tick = self.tick.wrapping_add(1);
        if self.tick % 3 == 0 {
            self.refresh_git_status(window, cx);
        }
        let mut changed = false;
        let branch = self.active_buffer().and_then(|buffer| buffer.path.as_deref()).and_then(git_branch);
        if branch != self.branch {
            self.branch = branch;
            changed = true;
        }
        for index in 0..self.buffers.len() {
            let Some(path) = self.buffers[index].path.clone() else {
                continue;
            };
            let now = disk_stamp(&path);
            if now == self.buffers[index].stamp {
                continue;
            }
            if let Some(view) = self.buffers[index].huge.clone() {
                // Remap; the placeholder editor is never filled.
                view.update(cx, |view, cx| view.check_disk(cx));
                self.buffers[index].stamp = now;
                changed = true;
                continue;
            }
            if !self.buffers[index].dirty && self.should_view(&path) {
                // A clean tab whose file grew past the threshold: show it in the viewer
                // instead of reading it all into the editor.
                if let Ok(mut buffer) = self.make_huge_buffer(path.clone(), window, cx) {
                    buffer.id = self.buffers[index].id; // same tab, same place in its group
                    self.buffers[index] = buffer;
                    if Some(index) == self.active_index() {
                        self.activate(index, window, cx);
                    }
                    changed = true;
                }
                continue;
            }
            if self.buffers[index].dirty {
                if now.is_some() && !self.buffers[index].conflict {
                    self.buffers[index].conflict = true;
                    changed = true;
                }
                continue;
            }
            let Some(now_stamp) = now else {
                // Deleted while clean: keep the tab, remember that it is gone.
                self.buffers[index].stamp = None;
                continue;
            };
            let Ok((text, encoding)) = std::fs::read(&path).map_err(|e| e.to_string()).and_then(decode) else {
                self.buffers[index].stamp = Some(now_stamp);
                continue;
            };
            let editor = self.buffers[index].editor.clone();
            let cursor = editor.read(cx).cursor_position();
            let buffer = &mut self.buffers[index];
            buffer.stamp = Some(now_stamp);
            buffer.encoding = encoding;
            buffer.line_ending = line_ending_label(&text);
            let reloaded = text.clone();
            let following = buffer.following;
            let kept = self.bookmark_lines(index, cx);
            editor.update(cx, |editor, cx| {
                editor.set_value(text, window, cx);
                if following {
                    follow_end(editor, cx);
                } else {
                    editor.set_cursor_position(cursor, window, cx);
                }
            });
            self.set_base_text(index, &reloaded, window, cx);
            self.set_bookmarks(index, &kept, cx);
            changed = true;
        }
        if changed {
            if let Some(buffer) = self.active_buffer() {
                window.set_window_title(&buffer.window_title());
            }
            cx.notify();
        }
    }

    /// Reads the active tab's file again with the chosen encoding. Refused while the tab has
    /// unsaved changes, so nothing typed is thrown away.
    fn reopen_with_encoding(&mut self, encoding: Encoding, window: &mut Window, cx: &mut Context<Self>) {
        let Some(buffer) = self.active_buffer() else {
            return;
        };
        if let Some(view) = buffer.huge.clone() {
            // The viewer decodes the visible rows itself; nothing is read up front.
            let legacy = match encoding {
                Encoding::Utf8 => Ok(None),
                Encoding::Legacy(legacy) => Ok(Some(legacy)),
                Encoding::Utf16Le | Encoding::Utf16Be => Err("The large-file viewer shows UTF-8 and the single- and multi-byte legacy encodings, not UTF-16. Use File: Open in Editor Anyway for a UTF-16 file.".to_owned()),
            };
            let applied = legacy.and_then(|legacy| view.update(cx, |view, cx| view.set_legacy_encoding(legacy, cx)));
            match applied {
                Ok(()) => {
                    if let Some(index) = self.active_index() {
                        self.buffers[index].encoding = encoding;
                    }
                }
                Err(detail) => show_error(window, &format!("Cannot show this file as {}", encoding.label()), &detail, cx),
            }
            self.refocus(window, cx);
            return;
        }
        let Some(path) = buffer.path.clone() else {
            show_error(window, "This tab has no file", "Save it first, then reopen it with another encoding.", cx);
            return;
        };
        if buffer.dirty {
            show_error(window, "This tab has unsaved changes", "Save or discard them first; reopening reads the file from disk.", cx);
            return;
        }
        let decoded = std::fs::read(&path)
            .map_err(|error| error.to_string())
            .and_then(|bytes| decode_as(&bytes, encoding));
        let text = match decoded {
            Ok(text) => text,
            Err(detail) => {
                let message = format!("Could not read {} as {}", path.display(), encoding.label());
                show_error(window, &message, &detail, cx);
                return;
            }
        };
        let Some(index) = self.active_index() else {
            return;
        };
        let buffer = &mut self.buffers[index];
        buffer.encoding = encoding;
        buffer.line_ending = line_ending_label(&text);
        buffer.stamp = disk_stamp(&path);
        let editor = buffer.editor.clone();
        let reopened = text.clone();
        let kept = self.bookmark_lines(index, cx);
        editor.update(cx, |editor, cx| editor.set_value(text, window, cx));
        self.set_base_text(index, &reopened, window, cx);
        self.set_bookmarks(index, &kept, cx);
        self.refocus(window, cx);
    }

    /// User settings, with the settings of the project that contains `path` on top.
    fn settings_for(&self, path: Option<&Path>) -> Settings {
        let mut settings = self.settings.clone();
        if let Some(project) = path.and_then(load_project) {
            settings.overlay(&project.settings, true);
        }
        settings
    }

    /// Installed font families, monospaced ones first, each group in name order. Measured
    /// once: a family is monospaced when `i` and `M` are equally wide.
    fn font_families(&mut self, cx: &App) -> &[(String, bool)] {
        self.font_families.get_or_insert_with(|| {
            let started = Instant::now();
            let text_system = cx.text_system();
            let mut names = text_system.all_font_names();
            names.retain(|name| !name.starts_with('.'));
            names.sort_by_key(|name| name.to_lowercase());
            names.dedup();
            let size = px(20.0);
            let mut families: Vec<(String, bool)> = names
                .into_iter()
                .map(|name| {
                    let id = text_system.resolve_font(&font(SharedString::from(name.clone())));
                    let width = |ch| text_system.advance(id, size, ch).map(|advance| advance.width.as_f32()).ok();
                    let mono = matches!((width('i'), width('M')), (Some(i), Some(m)) if i > 0.0 && (i - m).abs() < 0.01);
                    (name, mono)
                })
                .collect();
            families.sort_by_key(|(_, mono)| !mono);
            if std::env::var_os("NANOSUB_SELFTEST_THEMES").is_some() {
                println!("selftest themes: listed {} font families in {:?}", families.len(), started.elapsed());
            }
            families
        })
    }

    /// Sets one key in the user's settings file and applies the result, as if the file had
    /// been edited and saved. Refused while the settings file is open with unsaved changes.
    fn write_setting(&mut self, key: &str, value: serde_json::Value, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = settings_path() else {
            return;
        };
        let canonical = std::fs::canonicalize(&path).ok();
        let open_and_dirty = self.buffers.iter().any(|buffer| {
            buffer.dirty && buffer.path.as_deref().is_some_and(|open| Some(open) == canonical.as_deref() || open == path)
        });
        if open_and_dirty {
            show_error(window, "settings.json has unsaved changes", "Save or revert it first; nothing was changed.", cx);
            return;
        }
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                show_error(window, &format!("Could not read {}", path.display()), &error.to_string(), cx);
                return;
            }
        };
        let written = set_setting(text.as_deref(), key, value).and_then(|text| {
            path.parent()
                .map(std::fs::create_dir_all)
                .transpose()
                .and_then(|_| std::fs::write(&path, text))
                .map_err(|error| error.to_string())
        });
        if let Err(detail) = written {
            show_error(window, &format!("Could not change {}", path.display()), &detail, cx);
            return;
        }
        self.refresh_settings(window, cx);
        let project_overrides = self
            .active_buffer()
            .and_then(|buffer| buffer.path.as_deref())
            .and_then(load_project)
            .is_some_and(|project| !project.settings[key].is_null());
        if project_overrides {
            self.show_notice(&format!("{key} saved, but this project's {PROJECT_FILE} sets it for its files"), cx);
        }
    }

    /// Called after the theme may have changed: when it did, every editor's highlighter is
    /// rebuilt (it decides once which names the theme leaves uncoloured, and the new theme may
    /// colour them) and the change markers are redrawn in the new mode's colours.
    fn theme_maybe_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = (cx.theme().theme_name().clone(), cx.theme().is_dark());
        if now == self.applied_theme {
            return;
        }
        let first = self.applied_theme.0.is_empty();
        self.applied_theme = now;
        if first {
            return;
        }
        for index in 0..self.buffers.len() {
            if self.buffers[index].huge.is_some() {
                continue;
            }
            self.buffers[index].editor.update(cx, |editor, cx| {
                let language = editor.language_name().clone();
                editor.set_highlighter(language, cx);
            });
            self.schedule_diff(index, window, cx);
        }
    }

    /// Re-reads the user settings and every tab's project settings and applies them.
    fn refresh_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let vi_before = self.settings.vi_mode;
        let minimap_before = self.settings.minimap;
        self.settings = Settings::load();
        if self.settings.vi_mode != vi_before {
            self.set_vi_enabled(self.settings.vi_mode, cx);
        }
        // Like vi mode: only a change of the setting itself overrides View: Toggle Minimap.
        if self.settings.minimap != minimap_before {
            self.minimap_enabled = self.settings.minimap;
            self.minimap_drag = None;
        }
        self.settings.apply_theme(window, cx);
        self.theme_maybe_changed(window, cx);
        for index in 0..self.buffers.len() {
            let settings = self.settings_for(self.buffers[index].path.as_deref());
            if let Some(view) = self.buffers[index].huge.clone() {
                view.update(cx, |view, cx| {
                    view.set_text_settings(settings.font_family.clone(), settings.font_size, settings.tab_size, cx)
                });
                self.buffers[index].settings = settings;
                continue;
            }
            let detected = self.buffers[index]
                .detected_indent
                .filter(|_| settings.detect_indentation);
            settings.apply(&self.buffers[index].editor, detected, window, cx);
            self.buffers[index].settings = settings;
            self.schedule_occurrences(index, cx);
        }
        cx.notify();
    }

    /// Recomputes the change markers of tab `index` shortly after the last edit.
    fn schedule_diff(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(buffer) = self.buffers.get_mut(index) else {
            return;
        };
        let (Some(base), Some(marks)) = (buffer.base_text.clone(), buffer.marks.as_mut()) else {
            return;
        };
        let editor = buffer.editor.clone();
        marks.task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(200)).await;
            let Ok(current) = this.update(cx, |_, cx| editor.read(cx).value().to_string()) else {
                return;
            };
            if current.len() > diff::MAX_DIFF_BYTES {
                return;
            }
            let hunks = cx
                .background_executor()
                .spawn(async move { diff::compute_hunks(&base, &current) })
                .await;
            this.update(cx, |this, cx| this.apply_hunks(&editor, hunks, cx)).ok();
        }));
    }

    fn apply_hunks(&mut self, editor: &Entity<EditorState>, hunks: Vec<diff::Hunk>, cx: &mut Context<Self>) {
        let Some(marks) = self
            .buffers
            .iter_mut()
            .find(|buffer| buffer.editor == *editor)
            .and_then(|buffer| buffer.marks.as_mut())
        else {
            return;
        };
        let dark = cx.theme().is_dark();
        let color = |kind: diff::Kind| for_mode(match kind {
            diff::Kind::Added => hsla(0.36, 0.65, 0.42, 1.0),
            diff::Kind::Modified => hsla(0.09, 0.9, 0.5, 1.0),
            diff::Kind::Deleted => hsla(0.0, 0.75, 0.5, 1.0),
        }, dark);
        marks.hunk_lines = hunks.iter().map(|hunk| hunk.line).collect();
        marks.gutter.set(
            hunks
                .iter()
                .map(|hunk| GutterDecoration::new(hunk.range.clone()).with_color(color(hunk.kind)))
                .collect(),
            cx,
        );
        marks.ruler.set(
            hunks
                .iter()
                .filter(|hunk| !hunk.range.is_empty())
                .map(|hunk| {
                    OverviewRulerDecoration::new(hunk.range.clone())
                        .with_lane(OverviewRulerLane::Left)
                        .with_color(color(hunk.kind))
                })
                .collect(),
            cx,
        );
    }

    /// The text on disk is now this: changes are measured from it.
    fn set_base_text(&mut self, index: usize, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(buffer) = self.buffers.get_mut(index) else {
            return;
        };
        if buffer.marks.is_some() {
            buffer.base_text = (text.len() <= diff::MAX_DIFF_BYTES).then(|| Arc::from(text));
            self.schedule_diff(index, window, cx);
        }
    }

    fn jump_to_change(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(buffer) = self.active_buffer() else {
            return;
        };
        let Some(marks) = buffer.marks.as_ref().filter(|marks| !marks.hunk_lines.is_empty()) else {
            return;
        };
        let current = buffer.editor.read(cx).cursor_position().line as usize;
        let lines = &marks.hunk_lines;
        let target = if forward {
            lines.iter().copied().find(|line| *line > current).unwrap_or(lines[0])
        } else {
            lines.iter().rev().copied().find(|line| *line < current).unwrap_or(lines[lines.len() - 1])
        };
        buffer.editor.update(cx, |editor, cx| {
            editor.set_cursor_position(CursorPosition::new(target as u32, 0), window, cx);
        });
    }

    /// The project folder and the build systems available for the active file: the ones in
    /// `.nanosub-project` first, then those the files in the folder suggest.
    fn build_systems(&self) -> (PathBuf, Vec<build::BuildSystem>) {
        let active = self.active_buffer().and_then(|buffer| buffer.path.as_deref());
        // The project folder holding the active file, else the folder found from the file,
        // else the first project folder.
        let root = active
            .and_then(|active| self.folders.iter().filter(|folder| active.starts_with(folder)).max_by_key(|folder| folder.components().count()).cloned())
            .or_else(|| project_root(active))
            .or_else(|| self.folders.first().cloned())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        let mut systems = load_project_at(&root).map(|config| config.build_systems).unwrap_or_default();
        systems.extend(build::defaults(&root));
        (root, systems)
    }

    fn run_build(&mut self, _: &RunBuild, window: &mut Window, cx: &mut Context<Self>) {
        let (root, systems) = self.build_systems();
        match systems.into_iter().next() {
            Some(system) => self.start_build(system, root, window, cx),
            None => show_error(
                window,
                "No build system here",
                "Add `build_systems` to a .nanosub-project file in the project folder, or open a folder with a Cargo.toml, Makefile, go.mod or package.json.",
                cx,
            ),
        }
    }

    fn start_build(&mut self, system: build::BuildSystem, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(previous) = self.build.as_ref().and_then(|build| build.running.as_ref()) {
            previous.cancel();
        }
        let file = self.active_buffer().and_then(|buffer| buffer.path.clone());
        let context = build::Context { file: file.as_deref(), project: &root };
        let command: Vec<String> = system.command.iter().map(|part| build::expand(part, &context)).collect();
        let dir = system
            .working_dir
            .as_deref()
            .map_or_else(|| root.clone(), |dir| PathBuf::from(build::expand(dir, &context)));
        let regex = system.file_regex.as_deref().and_then(|pattern| regex::Regex::new(pattern).ok());
        let running = build::spawn(&command, system.shell, &dir);
        let poll = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(50)).await;
                let Ok(finished) = this.update(cx, |this, cx| this.drain_build(cx)) else {
                    return;
                };
                if finished {
                    return;
                }
            }
        });
        self.build = Some(BuildRun {
            title: format!("{}: {}", system.name, command.join(" ")),
            base: dir,
            regex,
            lines: Vec::new(),
            errors: Vec::new(),
            current_error: None,
            running: Some(running),
            status: "Running...".to_owned(),
            scroll: ScrollHandle::new(),
            _poll: Some(poll),
        });
        cx.notify();
    }

    /// Moves new output into the panel. True once the build has ended and nothing is left.
    fn drain_build(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(build) = self.build.as_mut() else {
            return true;
        };
        let Some(running) = build.running.as_ref() else {
            return true;
        };
        let mut done = false;
        for _ in 0..5000 {
            match running.events.try_recv() {
                Ok(build::Event::Line(line)) => {
                    let location = build
                        .regex
                        .as_ref()
                        .and_then(|regex| build::parse_error(regex, &line, &build.base));
                    if location.is_some() {
                        build.errors.push(build.lines.len());
                    }
                    build.lines.push((line, location));
                }
                Ok(build::Event::Done(text)) => {
                    build.status = text;
                    done = true;
                    break;
                }
                Err(_) => break,
            }
        }
        if done {
            build.running = None;
        }
        build.scroll.scroll_to_bottom();
        cx.notify();
        done
    }

    fn cancel_build(&mut self, _: &CancelBuild, _: &mut Window, _: &mut Context<Self>) {
        if let Some(running) = self.build.as_ref().and_then(|build| build.running.as_ref()) {
            running.cancel();
        }
    }

    fn close_build_output(&mut self, _: &CloseBuildOutput, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(running) = self.build.as_ref().and_then(|build| build.running.as_ref()) {
            running.cancel();
        }
        self.build = None;
        cx.notify();
    }

    fn next_build_error(&mut self, _: &NextBuildError, window: &mut Window, cx: &mut Context<Self>) {
        self.jump_to_build_error(true, window, cx);
    }

    fn previous_build_error(&mut self, _: &PreviousBuildError, window: &mut Window, cx: &mut Context<Self>) {
        self.jump_to_build_error(false, window, cx);
    }

    fn jump_to_build_error(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(build) = self.build.as_mut().filter(|build| !build.errors.is_empty()) else {
            return;
        };
        let count = build.errors.len();
        let next = match (build.current_error, forward) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(at), true) => (at + 1) % count,
            (Some(at), false) => (at + count - 1) % count,
        };
        build.current_error = Some(next);
        let line = build.errors[next];
        let location = build.lines[line].1.clone();
        cx.notify();
        if let Some(location) = location {
            self.open_requests(
                vec![OpenRequest { path: location.file, line: Some(location.line), column: location.column }],
                window,
                cx,
            );
        }
    }

    /// Finds the definitions in the active file on a background thread, then opens the list.
    /// Sublime's cmd-d: with nothing selected, selects the word under the cursor; otherwise adds
    /// the next occurrence of the selected text (wrapping around) as another selection.
    fn quick_add_next(&mut self, _: &QuickAddNext, _: &mut Window, cx: &mut Context<Self>) {
        let Some(buffer) = self.active_buffer() else {
            return;
        };
        let editor = buffer.editor.clone();
        let previous = self.quick_add.take();
        let run = editor.update(cx, |state, cx| {
            let text = state.value().to_string();
            let selected = state.selected_range();
            if selected.is_empty() {
                let word = multi::word_range_at(&text, selected.start)?;
                state.set_selected_range(word.clone(), cx);
                return multi::Run::new(&text, word);
            }
            // Carry on with the run while it is still what the editor shows; otherwise start
            // a new one from this selection.
            let mut run = match previous {
                Some((previous_editor, run)) if previous_editor == cx.entity() && run.is_current(&text, &selected) => run,
                _ => multi::Run::new(&text, selected)?,
            };
            if let Some(next) = run.add_next(&text) {
                state.add_selection(next, cx);
            }
            Some(run)
        });
        self.quick_add = run.map(|run| (editor, run));
        if self.quick_add.is_some() {
            self.vi_step_aside(cx);
        }
    }

    /// Sublime's cmd-e: the selection, or the word under the cursor, becomes the search text
    /// (its matches are highlighted) for Find Next and Find Previous. With the find panel open,
    /// the panel takes it up instead.
    fn use_selection_for_find(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.active_is_huge() {
            return;
        }
        let Some(buffer) = self.active_buffer() else {
            return;
        };
        buffer.editor.update(cx, |state, cx| {
            let text = state.value().to_string();
            let mut selected = state.selected_range();
            if selected.is_empty() {
                let Some(word) = multi::word_range_at(&text, selected.start) else {
                    return;
                };
                selected = word;
            }
            if state.search_session().open {
                state.set_selected_range(selected, cx);
                state.open_search(false, cx);
            } else {
                let case_insensitive = state.search_session().case_insensitive;
                state.set_search_query(text[selected].to_string(), case_insensitive, cx);
            }
        });
    }

    /// Sublime's cmd-g and cmd-shift-g: selects the next (or previous) match of the search text
    /// from the selection, wrapping around. The search text is the find panel's, or the one
    /// cmd-e set; the panel's case setting applies.
    fn find_next(&mut self, forward: bool, _: &mut Window, cx: &mut Context<Self>) {
        if self.active_is_huge() {
            return;
        }
        let Some(buffer) = self.active_buffer() else {
            return;
        };
        let editor = buffer.editor.clone();
        editor.update(cx, |state, cx| {
            let session = state.search_session();
            let (query, case_insensitive) = (session.query.clone(), session.case_insensitive);
            if query.is_empty() {
                return;
            }
            let text = state.value().to_string();
            let selected = state.selected_range();
            let from = if forward { selected.end } else { selected.start };
            if let Some(found) = multi::find_from(&text, &query, from, case_insensitive, forward) {
                state.set_search_query(query, case_insensitive, cx);
                // Step the panel's own matcher onto this match so its `n/m` agrees (it has no
                // setter); skipped for very many matches.
                let count = state.search_session().matcher.len();
                if count <= 2_000 && state.search_session().matcher.matched_ranges().contains(&found) {
                    for _ in 0..count {
                        if state.next_search_match(cx).as_ref() == Some(&found) {
                            break;
                        }
                    }
                }
                state.set_selected_range(found, cx);
            }
        });
    }

    /// Highlights a tab with a language key from View: Set Syntax and remembers it, unless it
    /// is the one the file's extension already picks.
    fn set_buffer_syntax(&mut self, index: usize, key: String, cx: &mut Context<Self>) {
        let buffer = &mut self.buffers[index];
        let by_extension = buffer.path.as_deref().map(language_for);
        buffer.syntax = (by_extension.as_deref() != Some(key.as_str())).then(|| key.clone());
        if let Some(view) = &buffer.huge {
            view.update(cx, |view, cx| view.set_language(key, cx));
        } else {
            buffer.editor.update(cx, |editor, cx| editor.set_highlighter(key, cx));
        }
    }

    /// Runs a text command from `textops` on the active tab: one edit, one undo step, then the
    /// selection the command asked for. The large-file viewer is read-only.
    fn run_text_command(
        &mut self,
        command: impl FnOnce(&str, std::ops::Range<usize>, &str) -> Option<textops::Edit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_is_huge() {
            self.refuse_read_only("This command", window, cx);
            return;
        }
        if self.refuse_following(window, cx) {
            return;
        }
        let Some(buffer) = self.active_buffer() else {
            return;
        };
        let editor = buffer.editor.clone();
        let (text, selection, language) = {
            let state = editor.read(cx);
            (state.value().to_string(), state.selected_range(), state.language_name().to_string())
        };
        let Some(edit) = command(&text, selection, &language) else {
            return;
        };
        editor.update(cx, |state, cx| {
            if text[edit.range.clone()] != edit.text {
                state.set_selected_range(edit.range.clone(), cx);
                state.replace(edit.text.clone(), window, cx);
            }
            state.set_selected_range(edit.selection.clone(), cx);
        });
    }

    /// Sublime's cmd-k cmd-d: drops the selection Quick Add Next added last and selects the
    /// next occurrence instead (with one selection, moves it to the next occurrence).
    fn quick_skip_next(&mut self, _: &QuickSkipNext, _: &mut Window, cx: &mut Context<Self>) {
        self.change_quick_add_run(cx, |run, text| run.skip_next(text));
    }

    /// Sublime's cmd-u: drops the selection Quick Add Next added last.
    fn undo_selection(&mut self, _: &UndoSelection, _: &mut Window, cx: &mut Context<Self>) {
        self.change_quick_add_run(cx, |run, _| run.undo());
    }

    /// Changes the current Quick Add Next run and, when it changed, rebuilds the editor's
    /// selections from it. A selection that did not come from Quick Add Next starts a run of
    /// its own, so cmd-k cmd-d also works on a plain selection.
    fn change_quick_add_run(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut multi::Run, &str) -> bool) {
        let Some(buffer) = self.active_buffer() else {
            return;
        };
        let editor = buffer.editor.clone();
        let previous = self.quick_add.take();
        let run = editor.update(cx, |state, cx| {
            let text = state.value().to_string();
            let selected = state.selected_range();
            let mut run = match previous {
                Some((previous_editor, run)) if previous_editor == cx.entity() && run.is_current(&text, &selected) => run,
                _ if selected.is_empty() => return None,
                _ => multi::Run::new(&text, selected)?,
            };
            if change(&mut run, &text) {
                let mut ranges = run.ranges.iter().cloned();
                if let Some(first) = ranges.next() {
                    state.set_selected_range(first, cx);
                }
                for range in ranges {
                    state.add_selection(range, cx);
                }
            }
            Some(run)
        });
        self.quick_add = run.map(|run| (editor, run));
        if self.quick_add.is_some() {
            self.vi_step_aside(cx);
        }
    }

    /// Sublime's ctrl-cmd-g: selects every occurrence of the selected text (or word).
    fn select_all_occurrences(&mut self, _: &SelectAllOccurrences, _: &mut Window, cx: &mut Context<Self>) {
        let Some(buffer) = self.active_buffer() else {
            return;
        };
        let selected_some = buffer.editor.update(cx, |editor, cx| {
            let text = editor.value().to_string();
            let mut selected = editor.selected_range();
            if selected.is_empty() {
                match multi::word_range_at(&text, selected.start) {
                    Some(word) => selected = word,
                    None => return false,
                }
            }
            let occurrences = multi::all_occurrences(&text, &text[selected.clone()], 10_000);
            let mut occurrences = occurrences.into_iter();
            if let Some(first) = occurrences.next() {
                editor.set_selected_range(first, cx);
            }
            for occurrence in occurrences {
                editor.add_selection(occurrence, cx);
            }
            true
        });
        if selected_some {
            self.vi_step_aside(cx);
        }
    }

    /// Sublime's cmd-shift-l: a selection over several lines becomes one cursor at the end of
    /// each line.
    fn split_selection_into_lines(&mut self, _: &SplitSelectionIntoLines, _: &mut Window, cx: &mut Context<Self>) {
        let Some(buffer) = self.active_buffer() else {
            return;
        };
        let split = buffer.editor.update(cx, |editor, cx| {
            let text = editor.value().to_string();
            let selected = editor.selected_range();
            if selected.is_empty() {
                return false;
            }
            let mut ends = multi::line_ends_within(&text, selected).into_iter();
            if let Some(first) = ends.next() {
                editor.set_selected_range(first..first, cx);
            }
            for end in ends {
                editor.add_selection(end..end, cx);
            }
            true
        });
        if split {
            self.vi_step_aside(cx);
        }
    }

    fn goto_symbol(&mut self, _: &GotoSymbol, window: &mut Window, cx: &mut Context<Self>) {
        let Some(buffer) = self.active_buffer() else {
            return;
        };
        let Some(path) = buffer.path.clone() else {
            show_error(window, "Save the file first", "Goto Symbol needs a file name to know the language.", cx);
            return;
        };
        let language = buffer.editor.read(cx).language_name().to_string();
        let text = buffer.editor.read(cx).value().to_string();
        cx.spawn_in(window, async move |this, cx| {
            let symbols = cx
                .background_executor()
                .spawn(async move { symbols::extract(&language, &text) })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.pending_symbols = Some((path, symbols));
                this.open_palette(PaletteMode::Symbols, window, cx);
            })
            .ok();
        })
        .detach();
    }

    fn choose_build(&mut self, _: &ChooseBuild, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(PaletteMode::Builds, window, cx);
    }

    fn toggle_distraction_free(&mut self, _: &ToggleDistractionFree, _: &mut Window, cx: &mut Context<Self>) {
        self.distraction_free = !self.distraction_free;
        cx.notify();
    }

    fn next_change(&mut self, _: &NextChange, window: &mut Window, cx: &mut Context<Self>) {
        self.jump_to_change(true, window, cx);
    }

    fn previous_change(&mut self, _: &PreviousChange, window: &mut Window, cx: &mut Context<Self>) {
        self.jump_to_change(false, window, cx);
    }

    fn reopen_closed_tab(&mut self, _: &ReopenClosedTab, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(path) = self.closed_paths.pop() {
            let already_open = self
                .buffers
                .iter()
                .any(|buffer| buffer.path.as_deref() == Some(path.as_path()));
            if !already_open && path.exists() {
                self.open_paths(vec![path], window, cx);
                return;
            }
        }
    }

    fn replace_in_project(&mut self, _: &ReplaceInProject, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(PaletteMode::Replace, window, cx);
    }

    fn find_in_project(&mut self, _: &FindInProject, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(PaletteMode::Search, window, cx);
    }

    fn command_palette(&mut self, _: &CommandPalette, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(PaletteMode::Commands, window, cx);
    }

    fn open_palette(&mut self, mode: PaletteMode, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.as_ref().is_some_and(|palette| palette.mode == mode) {
            self.close_palette(window, cx);
            return;
        }
        self.goto = None;
        let files = match mode {
            PaletteMode::Commands
            | PaletteMode::Encodings
            | PaletteMode::Builds
            | PaletteMode::Symbols
            | PaletteMode::Themes
            | PaletteMode::Fonts
            | PaletteMode::Syntaxes
            | PaletteMode::Recent
            | PaletteMode::Column
            | PaletteMode::SearchOpen
            | PaletteMode::ReplaceOpen
            | PaletteMode::Bookmarks => Vec::new(),
            _ => {
                let mut files = listed_files(&self.project_folders());
                // Recently used files first (stable, so the rest keep their order).
                let rank = |file: &ListedFile| {
                    self.recent_paths.iter().position(|recent| *recent == file.path).unwrap_or(usize::MAX)
                };
                files.sort_by_key(rank);
                files
            }
        };
        let items = match mode {
            PaletteMode::Commands => COMMANDS
                .iter()
                .map(|(label, hint, command)| PaletteItem {
                    label: (*label).to_owned(),
                    hint: keys::shown(hint),
                    target: PaletteTarget::Command(*command),
                })
                .chain(self.plugin_commands.iter().enumerate().map(|(index, (_, _, title))| PaletteItem {
                    label: title.clone(),
                    hint: "plugin".to_owned(),
                    target: PaletteTarget::Command(PaletteCommand::Plugin(index)),
                }))
                .collect(),
            PaletteMode::Files => files
                .iter()
                .map(|file| PaletteItem {
                    label: file.label.clone(),
                    hint: String::new(),
                    target: PaletteTarget::File(file.path.clone(), None),
                })
                .collect(),
            PaletteMode::Encodings => ENCODING_CHOICES
                .iter()
                .map(|(label, encoding)| PaletteItem {
                    label: (*label).to_owned(),
                    hint: encoding.label(),
                    target: PaletteTarget::Encoding(*encoding),
                })
                .collect(),
            PaletteMode::Symbols => {
                let (path, symbols) = self.pending_symbols.take().unwrap_or_default();
                if symbols.is_empty() {
                    vec![PaletteItem {
                        label: "No symbols found".to_owned(),
                        hint: String::new(),
                        target: PaletteTarget::Message,
                    }]
                } else {
                    symbols
                        .into_iter()
                        .map(|symbol| PaletteItem {
                            label: symbol.name,
                            hint: format!("{}  :{}", symbol.kind, symbol.line + 1),
                            target: PaletteTarget::File(path.clone(), Some(symbol.line as u32 + 1)),
                        })
                        .collect()
                }
            }
            PaletteMode::Builds => {
                let (root, systems) = self.build_systems();
                systems
                    .into_iter()
                    .map(|system| PaletteItem {
                        label: system.name.clone(),
                        hint: system.command.join(" "),
                        target: PaletteTarget::Build(system, root.clone()),
                    })
                    .collect()
            }
            PaletteMode::Themes => THEME_CHOICES
                .iter()
                .map(|(name, label)| PaletteItem {
                    label: (*label).to_owned(),
                    hint: if self.settings.theme == *name { "current".to_owned() } else { String::new() },
                    target: PaletteTarget::Setting("theme", serde_json::json!(name)),
                })
                .collect(),
            PaletteMode::Fonts => {
                let default_font = cx.theme().mono_font_family.to_string();
                let current = self.settings.font_family.clone();
                let mark = |family: Option<&str>| if current.as_deref() == family { "current" } else { "" };
                std::iter::once(PaletteItem {
                    label: format!("Default ({default_font})"),
                    hint: mark(None).to_owned(),
                    target: PaletteTarget::Setting("font_family", serde_json::Value::Null),
                })
                .chain(self.font_families(cx).iter().map(|(family, mono)| PaletteItem {
                    label: family.clone(),
                    hint: match (mark(Some(family)), mono) {
                        ("", true) => "monospace".to_owned(),
                        ("", false) => String::new(),
                        (mark, true) => format!("{mark}, monospace"),
                        (mark, false) => mark.to_owned(),
                    },
                    target: PaletteTarget::Setting("font_family", serde_json::json!(family)),
                }))
                .collect()
            }
            PaletteMode::Syntaxes => {
                let current = self.active_buffer().map(|buffer| buffer.editor.read(cx).language_name().to_string()).unwrap_or_default();
                syntax_choices()
                    .into_iter()
                    .map(|(name, key)| PaletteItem {
                        hint: if language_display_name(&current) == name { "current".to_owned() } else { String::new() },
                        label: name,
                        target: PaletteTarget::Syntax(key),
                    })
                    .collect()
            }
            PaletteMode::Recent => {
                let items = recent_items(&self.recent_paths, &self.recent_folders);
                if items.is_empty() {
                    vec![PaletteItem { label: "No recent files or folders".to_owned(), hint: String::new(), target: PaletteTarget::Message }]
                } else {
                    items
                }
            }
            PaletteMode::Bookmarks => self.bookmark_items(cx),
            PaletteMode::Search | PaletteMode::Replace | PaletteMode::Column | PaletteMode::SearchOpen | PaletteMode::ReplaceOpen => Vec::new(),
        };
        let placeholder = match mode {
            PaletteMode::Files => "Go to file (name or name:line)",
            PaletteMode::Commands => "Run command",
            PaletteMode::Encodings => "Reopen the file with encoding",
            PaletteMode::Builds => "Run a build system",
            PaletteMode::Symbols => "Go to symbol",
            PaletteMode::Themes => "Select a theme",
            PaletteMode::Fonts => "Select the editor font (monospaced fonts first)",
            PaletteMode::Syntaxes => "Set the syntax of this tab",
            PaletteMode::Recent => "Open a recent file, or add a recent folder",
            PaletteMode::Search => "Find in project (text; prefixes re: case: word:)",
            PaletteMode::Replace => "find => replacement  (find may start with re: case: word:)",
            PaletteMode::Column => "Text for each line, or num:START,STEP,REPEAT  (num0: pads with zeros; 0x 0o 0b)",
            PaletteMode::SearchOpen => "Find in open files (text; prefixes re: case: word:)",
            PaletteMode::ReplaceOpen => "In open files: find => replacement  (find may start with re: case: word:)",
            PaletteMode::Bookmarks => "Go to a bookmark in this tab",
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let subscription = cx.subscribe_in(&input, window, |this, input, event: &InputEvent, window, cx| {
            match event {
                InputEvent::Change => {
                    let query = input.read(cx).value().to_string();
                    if let Some(palette) = this.palette.as_mut() {
                        palette.query = query;
                        Self::refilter(palette);
                        cx.notify();
                    }
                }
                InputEvent::PressEnter { .. } => this.accept_palette(window, cx),
                InputEvent::Blur => this.close_palette(window, cx),
                _ => {}
            }
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        let column = match (mode, self.active_buffer()) {
            (PaletteMode::Column, Some(buffer)) => {
                let state = buffer.editor.read(cx);
                let text = state.value().to_string();
                let (span, column) = textops::column_target(&text, &state.selected_range());
                (text[span].split('\n').count(), column)
            }
            _ => (0, 0),
        };
        let tabs = if matches!(mode, PaletteMode::SearchOpen | PaletteMode::ReplaceOpen) { self.open_texts(mode == PaletteMode::ReplaceOpen, cx) } else { Vec::new() };
        let mut palette = Palette {
            mode,
            query: String::new(),
            items,
            matches: Vec::new(),
            selected: 0,
            files,
            plan: Vec::new(),
            column,
            tabs,
            tab_plan: Vec::new(),
            input,
            _subscription: subscription,
        };
        Self::refilter(&mut palette);
        self.palette = Some(palette);
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        self.refocus(window, cx);
    }

    fn refilter(palette: &mut Palette) {
        if palette.mode == PaletteMode::SearchOpen {
            palette.items = match palette.query.trim() {
                query if query.chars().count() >= 2 && !palette.tabs.is_empty() => search_open(&palette.tabs, query),
                _ => Vec::new(),
            };
            palette.matches = (0..palette.items.len()).collect();
            palette.selected = 0;
            return;
        }
        if palette.mode == PaletteMode::ReplaceOpen {
            let (items, plan) = match palette.query.as_str() {
                query if query.chars().count() >= 2 && !palette.tabs.is_empty() => plan_replace_open(&palette.tabs, query),
                _ => (Vec::new(), Vec::new()),
            };
            palette.items = items;
            palette.tab_plan = plan;
            palette.matches = (0..palette.items.len()).collect();
            // As in Replace in Project: a stray Enter opens a match, not the apply row.
            let has_summary = matches!(palette.items.first().map(|item| &item.target), Some(PaletteTarget::ApplyReplace));
            palette.selected = usize::from(has_summary && palette.items.len() > 1);
            return;
        }
        if palette.mode == PaletteMode::Column {
            let (rows, column) = palette.column;
            let item = match textops::parse_column_insert(&palette.query) {
                Ok(insert) => {
                    // Every value, so zero padding is the one the whole run gets.
                    let mut sample: Vec<String> = insert.values(rows).into_iter().take(4).collect();
                    if rows > 4 {
                        sample.push("\u{2026}".to_owned());
                    }
                    PaletteItem {
                        label: format!("Insert on {rows} line(s) at column {}  \u{2014} press Enter", column + 1),
                        hint: sample.join(" "),
                        target: PaletteTarget::ColumnInsert,
                    }
                }
                Err(message) => PaletteItem { label: message, hint: String::new(), target: PaletteTarget::Message },
            };
            palette.items = vec![item];
            palette.matches = vec![0];
            palette.selected = 0;
            return;
        }
        if palette.mode == PaletteMode::Replace {
            let (items, plan) = match palette.query.as_str() {
                query if query.chars().count() >= 2 && !palette.files.is_empty() => plan_replace(&palette.files, query),
                _ => (Vec::new(), Vec::new()),
            };
            palette.items = items;
            palette.plan = plan;
            palette.matches = (0..palette.items.len()).collect();
            // Start on the first preview row so that a stray Enter only opens a match; writing
            // needs a deliberate move up to the summary row.
            let has_summary = matches!(
                palette.items.first().map(|item| &item.target),
                Some(PaletteTarget::ApplyReplace)
            );
            palette.selected = usize::from(has_summary && palette.items.len() > 1);
            return;
        }
        if palette.mode == PaletteMode::Search {
            palette.items = match palette.query.trim() {
                query if query.chars().count() >= 2 && !palette.files.is_empty() => search_project(&palette.files, query),
                _ => Vec::new(),
            };
            palette.matches = (0..palette.items.len()).collect();
            palette.selected = 0;
            return;
        }
        // "name:12" filters by "name"; the line number is used on accept.
        let query = match palette.query.rsplit_once(':') {
            Some((name, line)) if line.chars().all(|c| c.is_ascii_digit()) => name,
            _ => palette.query.as_str(),
        };
        let mut scored: Vec<(i64, usize)> = palette
            .items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| Some((fuzzy_score(query, &item.label)?, index)))
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        palette.matches = scored.into_iter().map(|(_, index)| index).collect();
        palette.selected = 0;
    }

    fn prompt_up(&mut self, _: &PromptUp, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(palette) = self.palette.as_mut() {
            palette.selected = palette.selected.saturating_sub(1);
            cx.notify();
        }
    }

    fn prompt_down(&mut self, _: &PromptDown, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(palette) = self.palette.as_mut()
            && palette.selected + 1 < palette.matches.len()
        {
            palette.selected += 1;
            cx.notify();
        }
    }

    fn prompt_cancel(&mut self, _: &PromptCancel, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            self.close_palette(window, cx);
        } else if self.goto.is_some() {
            self.close_goto(window, cx);
        }
    }

    fn accept_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(palette) = self.palette.take() else {
            return;
        };
        let line = (palette.mode == PaletteMode::Files)
            .then_some(&palette.query)
            .and_then(|query| query.rsplit_once(':'))
            .map(|(_, line)| line.to_owned())
            .filter(|line| !line.is_empty() && line.chars().all(|c| c.is_ascii_digit()));
        let chosen = palette
            .matches
            .get(palette.selected)
            .map(|index| &palette.items[*index].target);
        match chosen {
            Some(PaletteTarget::File(path, known_line)) => {
                self.open_paths(vec![path.clone()], window, cx);
                let line = known_line.map(|line| line.to_string()).or(line);
                if let Some(line) = line {
                    self.jump_to(&line, window, cx);
                }
            }
            Some(PaletteTarget::Message) => self.refocus(window, cx),
            Some(PaletteTarget::Build(system, root)) => {
                self.refocus(window, cx);
                self.start_build(system.clone(), root.clone(), window, cx);
            }
            Some(PaletteTarget::Encoding(encoding)) => {
                self.refocus(window, cx);
                self.reopen_with_encoding(*encoding, window, cx);
            }
            Some(PaletteTarget::ColumnInsert) => {
                self.refocus(window, cx);
                if let Ok(insert) = textops::parse_column_insert(&palette.query) {
                    self.run_text_command(|text, selection, _| textops::column_edit(text, selection, &insert), window, cx);
                }
            }
            Some(PaletteTarget::ApplyReplace) if palette.mode == PaletteMode::ReplaceOpen => {
                self.refocus(window, cx);
                self.apply_replace_open(&palette.tab_plan, window, cx);
            }
            Some(PaletteTarget::ApplyReplace) => {
                self.refocus(window, cx);
                self.apply_replace(&palette.plan, window, cx);
            }
            Some(PaletteTarget::Tab(id, line)) => {
                match self.index_of(*id) {
                    Some(index) => {
                        self.activate(index, window, cx);
                        self.jump_to(&line.to_string(), window, cx);
                    }
                    None => self.refocus(window, cx),
                }
            }
            Some(PaletteTarget::Command(command)) => {
                self.refocus(window, cx);
                self.run_palette_command(*command, window, cx);
            }
            Some(PaletteTarget::Setting(key, value)) => {
                self.refocus(window, cx);
                self.write_setting(key, value.clone(), window, cx);
            }
            Some(PaletteTarget::Folder(path)) => {
                self.refocus(window, cx);
                self.add_folders(vec![path.clone()], window, cx);
            }
            Some(PaletteTarget::Syntax(key)) => {
                self.refocus(window, cx);
                if let Some(index) = self.active_index() {
                    self.set_buffer_syntax(index, key.clone(), cx);
                    cx.notify();
                }
            }
            None => {
                // Nothing matched; a bare ":12" still means go to line 12 here.
                self.refocus(window, cx);
                if let Some(line) = line {
                    self.jump_to(&line, window, cx);
                }
            }
        }
    }

    fn goto_line(&mut self, _: &GotoLine, window: &mut Window, cx: &mut Context<Self>) {
        if self.goto.is_some() {
            self.close_goto(window, cx);
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Go to line (line or line:column)"));
        let subscription = cx.subscribe_in(&input, window, |this, input, event: &InputEvent, window, cx| {
            match event {
                InputEvent::PressEnter { .. } => {
                    let text = input.read(cx).value();
                    this.close_goto(window, cx);
                    this.jump_to(text.as_ref(), window, cx);
                }
                // Escape and clicking elsewhere both take focus away from the prompt.
                InputEvent::Blur => this.close_goto(window, cx),
                _ => {}
            }
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        self.goto = Some(GotoPrompt {
            input,
            title: None,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn close_goto(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.goto = None;
        self.refocus(window, cx);
    }

    /// Accepts "line" or "line:column", both 1-based; values past the end clamp.
    fn jump_to(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut parts = text.trim().splitn(2, ':');
        let Some(line) = parts.next().and_then(|part| part.trim().parse::<u32>().ok()) else {
            return;
        };
        let column = parts
            .next()
            .and_then(|part| part.trim().parse::<u32>().ok())
            .unwrap_or(1);
        let Some(buffer) = self.active_buffer() else {
            return;
        };
        if let Some(view) = buffer.huge.clone() {
            view.update(cx, |view, cx| view.goto_line(u64::from(line), cx));
            return;
        }
        buffer.editor.update(cx, |editor, cx| {
            let position = CursorPosition::new(line.saturating_sub(1), column.saturating_sub(1));
            editor.set_cursor_position(position, window, cx);
        });
    }

    /// The app menu's About nanosub: the version, since gpui has no standard About panel.
    fn about(&mut self, _: &AboutNanosub, window: &mut Window, cx: &mut Context<Self>) {
        let message = format!("nanosub {}", env!("CARGO_PKG_VERSION"));
        drop(window.prompt(PromptLevel::Info, &message, Some("A small Sublime Text-like editor built on gpui-kit."), &["OK"], cx));
    }

    fn quit(&mut self, _: &Quit, window: &mut Window, cx: &mut Context<Self>) {
        if self.ready_to_exit(window, cx) {
            cx.quit();
        }
    }

    /// Returns true when nothing is unsaved. Otherwise asks the user, quits the app if they
    /// choose to discard, and returns false so the caller does not proceed on its own.
    fn confirm_unsaved(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let dirty_count = self.buffers.iter().filter(|buffer| buffer.dirty).count();
        if dirty_count == 0 {
            return true;
        }
        let message = format!("Quit with {dirty_count} unsaved tab(s)?");
        let receiver = window.prompt(
            PromptLevel::Warning,
            &message,
            Some("Unsaved changes will be lost."),
            &["Quit", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |_, cx| {
            if receiver.await == Ok(0) {
                cx.update(|_, cx| cx.quit()).ok();
            }
        })
        .detach();
        false
    }

    fn summary(&self) -> String {
        let titles: Vec<String> = self.buffers.iter().map(Buffer::title).collect();
        let active = self.active_index().map_or_else(|| "none".to_owned(), |index| index.to_string());
        let mut summary = format!("tabs={} active={active} titles={titles:?}", titles.len());
        if self.groups.groups().len() > 1 || std::env::var_os("NANOSUB_SELFTEST_GROUPS").is_some() {
            let title_of = |id: u64| self.index_of(id).map_or_else(|| format!("#{id}?"), |index| self.buffers[index].title());
            let groups: Vec<String> = self
                .groups
                .groups()
                .iter()
                .map(|group| {
                    let tabs: Vec<String> = group.tabs.iter().map(|id| title_of(*id)).collect();
                    let active = group.active.map_or_else(|| "-".to_owned(), title_of);
                    format!("{tabs:?} active {active}")
                })
                .collect();
            let shares = |sizes: &[f32]| sizes.iter().map(|size| format!("{size:.3}")).collect::<Vec<_>>().join(",");
            summary.push_str(&format!(
                " layout={} sizes=columns[{}]rows[{}] focused={} groups=[{}]",
                self.groups.layout().key(),
                shares(self.groups.sizes().columns()),
                shares(self.groups.sizes().rows()),
                self.groups.focused(),
                groups.join("; ")
            ));
        }
        summary
    }

    /// The tab titles of every group, for the split-pane self-test.
    fn group_titles(&self) -> Vec<Vec<String>> {
        self.groups
            .groups()
            .iter()
            .map(|group| group.tabs.iter().filter_map(|id| self.index_of(*id)).map(|index| self.buffers[index].title()).collect())
            .collect()
    }

    fn active_title(&self) -> Option<String> {
        self.active_buffer().map(Buffer::title)
    }

    /// Turns vi mode on or off. While it is on, a keystroke interceptor (which runs before any
    /// key binding and before text input) feeds keys to the active tab's vi engine; while it is
    /// off nothing is registered at all, so the editor behaves exactly as without vi.
    fn set_vi_enabled(&mut self, on: bool, cx: &mut Context<Self>) {
        self.vi_enabled = on;
        self.vi_states.clear();
        self.vi_interceptor = None;
        if on {
            let weak = cx.weak_entity();
            self.vi_interceptor = Some(cx.intercept_keystrokes(move |event, window, cx| {
                let Some(this) = weak.upgrade() else {
                    return;
                };
                let Some(after) = this.update(cx, |this, cx| this.vi_keystroke(&event.keystroke, window, cx)) else {
                    return; // not for vi: bindings and text input see the key as usual
                };
                // The editor's own actions, dispatched to the focused editor after this
                // keystroke (deferred, so nothing here is re-entered).
                if after.escape {
                    window.dispatch_action(Box::new(gpui_kit::component::input::Escape), cx);
                }
                for _ in 0..after.undo {
                    window.dispatch_action(Box::new(gpui_kit::component::input::Undo), cx);
                }
                for _ in 0..after.redo {
                    window.dispatch_action(Box::new(gpui_kit::component::input::Redo), cx);
                }
                if after.undo + after.redo > 0 {
                    let weak = weak.clone();
                    window.defer(cx, move |window, cx| {
                        weak.update(cx, |this, cx| this.vi_after_history(window, cx)).ok();
                    });
                }
                // Stops key bindings, and makes the platform report the key as handled so it
                // is not turned into text either.
                cx.stop_propagation();
            }));
        }
        cx.notify();
    }

    /// The active editor tab if it has the keyboard (not its find field, not a palette, not
    /// the large-file viewer).
    fn vi_target(&self, window: &Window, cx: &App) -> Option<(u64, Entity<EditorState>)> {
        let buffer = self.active_buffer()?;
        if buffer.huge.is_some() {
            return None;
        }
        let editor = buffer.editor.clone();
        editor.focus_handle(cx).is_focused(window).then_some((buffer.id, editor))
    }

    /// One keystroke while vi mode is on. None lets the key go on as if vi were off.
    fn vi_keystroke(&mut self, keystroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> Option<ViAfter> {
        if !self.vi_enabled || keystroke.is_modifier_key() {
            return None;
        }
        let (id, editor) = self.vi_target(window, cx)?;
        if self.vi_probe.pass_next_key.take() {
            return None;
        }
        let modifiers = keystroke.modifiers;
        if keys::adds_cursor(keys::CURRENT, &keystroke.key, modifiers.control, modifiers.alt, modifiers.shift, modifiers.platform) {
            // The editor adds a cursor above or below: several cursors, so vi steps aside.
            self.vi_step_aside(cx);
            return None;
        }
        let key = vi::key_from(
            &keystroke.key,
            keystroke.key_char.as_deref(),
            modifiers.control,
            modifiers.alt,
            modifiers.platform,
            modifiers.shift,
        )?;
        let buffer = self.active_buffer()?;
        let (tab_size, hard_tabs) = buffer.detected_indent.unwrap_or((buffer.settings.tab_size, !buffer.settings.translate_tabs_to_spaces));
        let config = vi::Config {
            indent: if hard_tabs { "\t".to_owned() } else { " ".repeat(tab_size) },
            tab_size,
            newline: if buffer.line_ending == "CRLF" { "\r\n" } else { "\n" },
        };
        let state = self.vi_states.entry(id).or_default();
        if state.engine.mode() == vi::Mode::Insert && key != vi::Key::Esc {
            return None; // insert mode: the key types or runs its binding as usual
        }
        let (text, selection, reversed) = {
            let editor = editor.read(cx);
            (editor.value().to_string(), editor.selected_range(), editor.is_selection_reversed())
        };
        let outcome = state.engine.key(&mut self.vi_shared, &text, selection, reversed, key, &config);
        state.text_allowed.set(state.engine.mode() == vi::Mode::Insert);
        editor.update(cx, |editor, cx| {
            if let Some(edit) = &outcome.edit
                && !(edit.range.is_empty() && edit.text.is_empty())
            {
                // One replacement per command, so one undo step.
                editor.set_selected_range(edit.range.clone(), cx);
                editor.replace(edit.text.clone(), window, cx);
            }
            editor.set_selected_range_with_direction(outcome.selection.clone(), outcome.reversed, cx);
        });
        cx.notify();
        Some(ViAfter { escape: outcome.escape_editor, undo: outcome.undo, redo: outcome.redo })
    }

    /// After `u` or `ctrl-r` ran the editor's undo or redo: normal mode at the restored spot.
    fn vi_after_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, editor)) = self.vi_target(window, cx) else {
            return;
        };
        let (text, selection) = {
            let editor = editor.read(cx);
            (editor.value().to_string(), editor.selected_range())
        };
        let state = self.vi_states.entry(id).or_default();
        let caret = state.engine.after_history(&text, selection);
        state.text_allowed.set(false);
        editor.update(cx, |editor, cx| editor.set_selected_range(caret, cx));
        cx.notify();
    }

    /// Several cursors now exist in the active tab: vi switches to insert mode so typing edits
    /// every cursor as usual; Escape collapses them and returns to normal mode.
    fn vi_step_aside(&mut self, cx: &mut Context<Self>) {
        if !self.vi_enabled {
            return;
        }
        let Some(buffer) = self.active_buffer().filter(|buffer| buffer.huge.is_none()) else {
            return;
        };
        let state = self.vi_states.entry(buffer.id).or_default();
        state.engine.step_aside();
        state.text_allowed.set(true);
        cx.notify();
    }

    /// `NANOSUB_SELFTEST_VI=1` with `NANOSUB_SELFTEST_FILES=<scratch file>`: opens the file,
    /// replaces its text in the buffer (the file is never saved), and sends keystrokes through
    /// `Window::dispatch_keystroke`, the same dispatch a real key press goes through: the
    /// interceptor, the key bindings, then the platform input handler for text. Checks the
    /// text, the cursor and the mode after each step, prints the results and exits with the
    /// number of failures as the status.
    fn start_vi_self_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let files: Vec<PathBuf> = std::env::var("NANOSUB_SELFTEST_FILES")
            .unwrap_or_default()
            .split(':')
            .filter(|path| !path.is_empty())
            .map(|path| std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path)))
            .collect();
        let file = files.first().cloned();
        // Optional: a file of at least 1 MB, opened in the large-file viewer with vi on.
        let big = files.get(1).cloned();
        cx.spawn_in(window, async move |this, cx| {
            let Some(file) = file else {
                println!("selftest vi: NANOSUB_SELFTEST_FILES needs a scratch file");
                std::process::exit(2);
            };
            let on_disk = std::fs::read(&file).ok();
            let failures = Rc::new(Cell::new(0usize));
            const START: &str = "alpha beta gamma\ndelta epsilon\nzeta\n";
            // The editor's text with `|` at the caret, the vi status and whether the tab is dirty.
            let state = |this: &Nanosub, cx: &App| -> (String, String, bool) {
                let Some(buffer) = this.active_buffer() else {
                    return (String::new(), String::new(), false);
                };
                let editor = buffer.editor.read(cx);
                let mut text = editor.value().to_string();
                let range = editor.selected_range();
                let caret = if editor.is_selection_reversed() { range.start } else { range.end };
                text.insert(caret, '|');
                let status = this.vi_states.get(&buffer.id).filter(|_| this.vi_enabled).map(|state| state.engine.status()).unwrap_or_default();
                (text, status, buffer.dirty)
            };
            let check = {
                let failures = failures.clone();
                move |label: &str, ok: bool, detail: String| {
                    if !ok {
                        failures.set(failures.get() + 1);
                    }
                    println!("selftest vi {} {label}: {detail}", if ok { "ok  " } else { "FAIL" });
                }
            };
            // Keys as typed: `<esc>`, `<cr>`, `<c-r>`, `<c-[>`, other characters as themselves
            // (upper case and symbols with shift and the character in `key_char`, as macOS
            // reports them).
            let keystrokes = |spec: &str| -> Vec<Keystroke> {
                let mut out = Vec::new();
                let mut rest = spec;
                while let Some(c) = rest.chars().next() {
                    if c == '<'
                        && let Some(close) = rest.find('>')
                    {
                        let name: Option<&'static str> = match &rest[1..close] {
                            "esc" => Some("escape"),
                            "cr" => Some("enter"),
                            "c-r" => Some("ctrl-r"),
                            "c-[" => Some("ctrl-["),
                            "bs" => Some("backspace"),
                            "down" => Some("down"),
                            "cmd-f" => Some("cmd-f"),
                            _ => None,
                        };
                        if let Some(keystroke) = name.and_then(|name| Keystroke::parse(name).ok()) {
                            out.push(keystroke);
                        }
                        rest = &rest[close + 1..];
                        continue;
                    }
                    let shifted = c.is_ascii_uppercase() || "~!@#$%^&*()_+{}|:\"<>?".contains(c);
                    out.push(Keystroke {
                        modifiers: Modifiers { shift: shifted, ..Modifiers::default() },
                        key: if c == ' ' { "space".to_owned() } else { c.to_ascii_lowercase().to_string() },
                        key_char: Some(c.to_string()),
                    });
                    rest = &rest[c.len_utf8()..];
                }
                out
            };
            macro_rules! pause {
                () => {
                    cx.background_executor().timer(step_pause())
                };
            }
            macro_rules! press {
                ($spec:expr) => {
                    for keystroke in keystrokes($spec) {
                        cx.update(|window, cx| {
                            window.dispatch_keystroke(keystroke, cx);
                        })
                        .ok();
                    }
                    pause!().await;
                };
            }
            macro_rules! expect {
                ($label:expr, $text:expr, $status:expr) => {
                    let (text, status, _) = this.update(cx, |this, cx| state(this, cx)).unwrap_or_default();
                    check($label, text == $text && status == $status, format!("{text:?} {status:?}"));
                };
            }

            pause!().await;
            this.update_in(cx, |this, window, cx| {
                this.open_paths(vec![file.clone()], window, cx);
                if let Some(editor) = this.active_buffer().map(|buffer| buffer.editor.clone()) {
                    editor.update(cx, |editor, cx| {
                        editor.set_value(START, window, cx);
                        editor.set_selected_range(0..0, cx);
                    });
                }
                this.refocus(window, cx);
            })
            .ok();
            pause!().await;
            let off = this.update(cx, |this, _| !this.vi_enabled && this.vi_interceptor.is_none() && !this.settings.vi_mode).unwrap_or(false);
            check("vi mode is off by default (no interceptor)", off, String::new());
            let text_bounds = |this: &Nanosub, cx: &App| this.active_buffer().and_then(|buffer| buffer.editor.read(cx).text_bounds());
            let bounds_off = this.update(cx, |this, cx| text_bounds(this, cx)).ok().flatten();
            press!("jk");
            expect!("with vi off, j and k are typed", "jk|alpha beta gamma\ndelta epsilon\nzeta\n", "");
            this.update_in(cx, |this, window, cx| {
                if let Some(editor) = this.active_buffer().map(|buffer| buffer.editor.clone()) {
                    editor.update(cx, |editor, cx| {
                        editor.set_value(START, window, cx);
                        editor.set_selected_range(0..0, cx);
                    });
                }
                this.buffers.iter_mut().for_each(|buffer| buffer.dirty = false);
                this.run_palette_command(PaletteCommand::ToggleViMode, window, cx);
            })
            .ok();
            pause!().await;
            expect!("Toggle Vi Mode turns it on in normal mode", "|alpha beta gamma\ndelta epsilon\nzeta\n", "NORMAL");
            let bounds_on = this.update(cx, |this, cx| text_bounds(this, cx)).ok().flatten();
            check(
                "the editor's text bounds are the same with vi on (the wrapper element changes no layout)",
                bounds_off.is_some() && bounds_on == bounds_off,
                format!("{bounds_off:?} / {bounds_on:?}"),
            );
            press!("zqQ!Z");
            expect!("printable keys without a command are not typed", "|alpha beta gamma\ndelta epsilon\nzeta\n", "NORMAL");
            press!("w");
            expect!("w", "alpha |beta gamma\ndelta epsilon\nzeta\n", "NORMAL");
            press!("2d");
            expect!("a pending operator shows in the status bar", "alpha |beta gamma\ndelta epsilon\nzeta\n", "NORMAL    2d");
            press!("<esc>dw");
            let dirty = this.update(cx, |this, _| this.active_buffer().is_some_and(|buffer| buffer.dirty)).unwrap_or(false);
            expect!("Escape cancels, then dw", "alpha |gamma\ndelta epsilon\nzeta\n", "NORMAL");
            check("the edit marks the tab unsaved", dirty, String::new());
            press!("u");
            expect!("u undoes through the editor's own undo", "alpha |beta gamma\ndelta epsilon\nzeta\n", "NORMAL");
            press!("<c-r>");
            expect!("ctrl-r redoes", "alpha |gamma\ndelta epsilon\nzeta\n", "NORMAL");
            let calls_before = this.update(cx, |this, _| this.vi_probe.handler_calls.get()).unwrap_or(0);
            press!("ciwGAMMA<esc>");
            let calls_after = this.update(cx, |this, _| this.vi_probe.handler_calls.get()).unwrap_or(0);
            expect!("ciw, typing in insert mode, Escape", "alpha GAMM|A\ndelta epsilon\nzeta\n", "NORMAL");
            check(
                "insert-mode text went through the vi input handler (it is the one installed)",
                calls_after >= calls_before + 5,
                format!("{calls_before} -> {calls_after} calls"),
            );
            press!("i");
            expect!("i shows insert mode", "alpha GAMM|A\ndelta epsilon\nzeta\n", "-- INSERT --");
            press!("<c-[>");
            expect!("ctrl-[ leaves insert mode like Escape", "alpha GAM|MA\ndelta epsilon\nzeta\n", "NORMAL");
            press!("jdd");
            expect!("j then dd", "alpha GAMMA\n|zeta\n", "NORMAL");
            press!("P");
            expect!("P puts the deleted line above", "alpha GAMMA\n|delta epsilon\nzeta\n", "NORMAL");
            press!("$x.");
            expect!("$, x and . repeat", "alpha GAMMA\ndelta epsi|l\nzeta\n", "NORMAL");
            press!("ggvey");
            expect!("visual e then y", "|alpha GAMMA\ndelta epsil\nzeta\n", "NORMAL");
            press!("Vj");
            expect!("visual line mode over two lines", "alpha GAMMA\ndelta epsil\n|zeta\n", "-- VISUAL LINE --");
            press!(">");
            expect!("> indents both lines", "    |alpha GAMMA\n    delta epsil\nzeta\n", "NORMAL");
            // The input handler on its own: let one key past the interceptor. It reaches the
            // platform input handler as text, which must drop it in normal mode.
            let calls_before = this.update(cx, |this, _| {
                this.vi_probe.pass_next_key.set(true);
                this.vi_probe.handler_calls.get()
            })
            .unwrap_or(0);
            press!("x");
            let calls_after = this.update(cx, |this, _| this.vi_probe.handler_calls.get()).unwrap_or(0);
            expect!("a key past the interceptor is dropped by the input handler", "    |alpha GAMMA\n    delta epsil\nzeta\n", "NORMAL");
            check("the vi input handler saw that text", calls_after == calls_before + 1, format!("{calls_before} -> {calls_after} calls"));
            // A palette has its own input: vi must leave it alone.
            this.update_in(cx, |this, window, cx| this.open_palette(PaletteMode::Commands, window, cx)).ok();
            pause!().await;
            press!("jx");
            let palette_query = this.update(cx, |this, cx| this.palette.as_ref().map(|palette| palette.input.read(cx).value().to_string())).unwrap_or_default();
            expect!("keys in the command palette leave the document alone", "    |alpha GAMMA\n    delta epsil\nzeta\n", "NORMAL");
            check("and are typed into the palette", palette_query.as_deref() == Some("jx"), format!("{palette_query:?}"));
            this.update_in(cx, |this, window, cx| this.close_palette(window, cx)).ok();
            pause!().await;
            this.update_in(cx, |this, window, cx| this.quick_add_next(&QuickAddNext, window, cx)).ok();
            pause!().await;
            expect!("Quick Add Next makes vi step aside into insert mode", "    |alpha GAMMA\n    delta epsil\nzeta\n".replace("|alpha", "alpha|"), "-- INSERT --");
            press!("<esc>");
            expect!("Escape after stepping aside", "    alph|a GAMMA\n    delta epsil\nzeta\n", "NORMAL");
            // The editor's own find field (cmd-f) has its own focus: vi leaves it alone.
            press!("<cmd-f>");
            let editor_focused = this
                .update_in(cx, |this, window, cx| this.active_buffer().is_some_and(|buffer| buffer.editor.focus_handle(cx).is_focused(window)))
                .unwrap_or(true);
            press!("jx");
            expect!("keys typed in the editor's find field leave the document alone", "    alph|a GAMMA\n    delta epsil\nzeta\n", "NORMAL");
            check("the find field had the keyboard, not the editor", !editor_focused, String::new());
            press!("<esc>");
            this.update_in(cx, |this, window, cx| this.refocus(window, cx)).ok();
            pause!().await;
            // The large-file viewer: vi must not touch it.
            if let Some(big) = &big {
                let big_before = std::fs::read(big).ok();
                let threshold = this.update(cx, |this, _| std::mem::replace(&mut this.settings.large_file_threshold_mb, 1)).unwrap_or(16);
                this.update_in(cx, |this, window, cx| this.open_paths(vec![big.clone()], window, cx)).ok();
                pause!().await;
                let viewer_status = |this: &Nanosub, cx: &App| this.active_buffer().and_then(|buffer| buffer.huge.as_ref().map(|view| view.read(cx).status()));
                let status_before = this.update(cx, |this, cx| viewer_status(this, cx)).ok().flatten();
                press!("<down><down>jx");
                let (status_after, has_vi_state) = this
                    .update(cx, |this, cx| (viewer_status(this, cx), this.active_buffer().is_some_and(|buffer| this.vi_states.contains_key(&buffer.id))))
                    .unwrap_or((None, true));
                check(
                    "the large-file viewer still gets its keys (down scrolls), with no vi state",
                    status_before.is_some() && status_after != status_before && !has_vi_state,
                    format!("{status_before:?} -> {status_after:?}"),
                );
                check("and the large file is unchanged", std::fs::read(big).ok() == big_before, String::new());
                this.update_in(cx, |this, window, cx| {
                    this.close_tab(&CloseTab, window, cx);
                    this.settings.large_file_threshold_mb = threshold;
                    this.refocus(window, cx);
                })
                .ok();
                pause!().await;
                expect!("back in the scratch tab, still in normal mode", "    alph|a GAMMA\n    delta epsil\nzeta\n", "NORMAL");
            }
            this.update_in(cx, |this, window, cx| this.run_palette_command(PaletteCommand::ToggleViMode, window, cx)).ok();
            pause!().await;
            let off = this.update(cx, |this, _| !this.vi_enabled && this.vi_interceptor.is_none()).unwrap_or(false);
            check("Toggle Vi Mode again turns it off", off, String::new());
            // Saving the settings file applies `vi_mode`. Only with NANOSUB_SETTINGS_FILE naming
            // a file that does not exist yet, so a real settings file is never touched.
            if let Some(path) = std::env::var_os("NANOSUB_SETTINGS_FILE").map(PathBuf::from).filter(|path| !path.exists()) {
                let mut flags = Vec::new();
                for on in [true, false] {
                    std::fs::write(&path, format!("{{\"vi_mode\": {on}}}\n")).ok();
                    this.update_in(cx, |this, window, cx| this.refresh_settings(window, cx)).ok();
                    flags.push(this.update(cx, |this, _| this.vi_enabled && this.vi_interceptor.is_some()).unwrap_or(false));
                }
                std::fs::remove_file(&path).ok();
                this.update_in(cx, |this, window, cx| {
                    this.refresh_settings(window, cx);
                    this.refocus(window, cx);
                })
                .ok();
                pause!().await;
                check("saving vi_mode true, then false, in the settings file turns it on, then off", flags == [true, false], format!("{flags:?}"));
            }
            press!("k");
            expect!("with vi off again, k is typed", "    alphk|a GAMMA\n    delta epsil\nzeta\n", "");
            let unchanged = std::fs::read(&file).ok() == on_disk;
            check("the scratch file on disk was never written", unchanged, String::new());
            println!("selftest vi: {} failure(s)", failures.get());
            std::process::exit(failures.get().min(100) as i32);
        })
        .detach();
    }

    /// `NANOSUB_SELFTEST_GROUPS=1`: opens the five files of `NANOSUB_SELFTEST_FILES` into split
    /// panes through the same methods the commands and key bindings call, checks the groups
    /// after every step, saves the session to `NANOSUB_SESSION_FILE` (only when that is set)
    /// and quits. `NANOSUB_SELFTEST_GROUPS=restore` reads that session back the way a normal
    /// start does, prints the groups and quits, so the two summaries can be compared.
    fn start_groups_self_test(&mut self, restore: bool, window: &mut Window, cx: &mut Context<Self>) {
        let files: Vec<PathBuf> = std::env::var("NANOSUB_SELFTEST_FILES")
            .unwrap_or_default()
            .split(':')
            .filter(|path| !path.is_empty())
            .map(|path| std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path)))
            .collect();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(step_pause()).await;
            if restore && std::env::var_os("NANOSUB_SESSION_FILE").is_none() {
                println!("selftest groups: restore needs NANOSUB_SESSION_FILE (the real session is never read)");
                cx.update(|_, cx| cx.quit()).ok();
                return;
            }
            if restore {
                this.update_in(cx, |this, window, cx| {
                    // A normal start restores into a window that has no tabs yet.
                    while let Some(index) = this.buffers.len().checked_sub(1) {
                        let removed = this.buffers.remove(index);
                        this.groups.remove(removed.id);
                    }
                    this.restore_session(window, cx);
                    println!("selftest groups restored: {}", this.summary());
                })
                .ok();
                cx.background_executor().timer(step_pause()).await;
                cx.update(|_, cx| cx.quit()).ok();
                return;
            }
            if files.len() < 5 {
                println!("selftest groups: NANOSUB_SELFTEST_FILES needs five files");
                cx.update(|_, cx| cx.quit()).ok();
                return;
            }
            let failures = std::rc::Rc::new(std::cell::Cell::new(0));
            let check = {
                let failures = failures.clone();
                move |label: &str, ok: bool, this: &Nanosub| {
                    if !ok {
                        failures.set(failures.get() + 1);
                    }
                    println!("selftest groups {} {label}: {}", if ok { "ok  " } else { "FAIL" }, this.summary());
                }
            };
            let name = |index: usize| files[index].file_name().unwrap().to_string_lossy().into_owned();
            let (a, b, c, d, e) = (name(0), name(1), name(2), name(3), name(4));
            let titles = |names: &[&String]| names.iter().map(|name| name.to_string()).collect::<Vec<String>>();
            type Step = Box<dyn FnMut(&mut Nanosub, &mut Window, &mut Context<Nanosub>)>;
            let mut steps: Vec<Step> = Vec::new();
            {
                let (files, check, a, b, c) = (files.clone(), check.clone(), a.clone(), b.clone(), c.clone());
                steps.push(Box::new(move |this, window, cx| {
                    // Start like a normal start: one empty untitled tab; open three files, close it.
                    this.open_paths(files[..3].to_vec(), window, cx);
                    if let Some(index) = this.buffers.iter().position(|buffer| buffer.path.is_none()) {
                        this.remove_buffer(index, window, cx);
                    }
                    this.open_paths(vec![files[2].clone()], window, cx);
                    check("three files in one group", this.group_titles() == vec![titles(&[&a, &b, &c])] && this.active_title() == Some(c.clone()), this);
                }));
            }
            {
                let (check, a, b, c) = (check.clone(), a.clone(), b.clone(), c.clone());
                steps.push(Box::new(move |this, window, cx| {
                    this.run_palette_command(PaletteCommand::SetLayout(layout::Layout::Columns(2)), window, cx);
                    check("two columns, the new group is empty", this.group_titles() == vec![titles(&[&a, &b, &c]), vec![]] && this.groups.focused() == 0, this);
                    this.run_palette_command(PaletteCommand::MoveTabToNextGroup, window, cx);
                    check(
                        "the active tab moved to group 2 with the focus",
                        this.group_titles() == vec![titles(&[&a, &b]), titles(&[&c])] && this.groups.focused() == 1 && this.active_title() == Some(c.clone()),
                        this,
                    );
                }));
            }
            {
                let (files, check, a, b, c, d) = (files.clone(), check.clone(), a.clone(), b.clone(), c.clone(), d.clone());
                steps.push(Box::new(move |this, window, cx| {
                    this.run_palette_command(PaletteCommand::FocusGroup(0), window, cx);
                    check("focus group 1", this.groups.focused() == 0 && this.active_title() == Some(b.clone()), this);
                    this.open_paths(vec![files[3].clone()], window, cx);
                    check(
                        "a file opens in the focused group",
                        this.group_titles() == vec![titles(&[&a, &b, &d]), titles(&[&c])] && this.active_title() == Some(d.clone()),
                        this,
                    );
                    this.open_paths(vec![files[2].clone()], window, cx);
                    check(
                        "opening a file open in another group only focuses it",
                        this.buffers.len() == 4 && this.groups.focused() == 1 && this.active_title() == Some(c.clone()),
                        this,
                    );
                }));
            }
            {
                let (check, c) = (check.clone(), c.clone());
                steps.push(Box::new(move |this, window, cx| {
                    this.new_file(&NewFile, window, cx);
                    if let Some(editor) = this.active_buffer().map(|buffer| buffer.editor.clone()) {
                        editor.update(cx, |editor, cx| editor.insert("text in group 2", window, cx));
                    }
                    let untitled = this.active_buffer().is_some_and(|buffer| buffer.path.is_none());
                    check("a new tab opens in group 2", untitled && this.group_titles()[1].len() == 2, this);
                    this.move_tab_left(&MoveTabLeft, window, cx);
                    check("move tab left stays inside the group", this.group_titles()[1].get(1) == Some(&c) && this.groups.focused() == 1, this);
                    this.next_tab(&NextTab, window, cx);
                    check("next tab stays inside the group", this.active_title() == Some(c.clone()), this);
                    this.previous_tab(&PreviousTab, window, cx);
                    // (The unsaved marker comes with the editor's change event, a frame later.)
                    let untitled = this.active_buffer().is_some_and(|buffer| buffer.path.is_none());
                    check("previous tab, back to the typed tab", untitled, this);
                }));
            }
            {
                let check = check.clone();
                steps.push(Box::new(move |this, window, cx| {
                    this.run_palette_command(PaletteCommand::SetLayout(layout::Layout::Grid), window, cx);
                    this.run_palette_command(PaletteCommand::FocusGroup(3), window, cx);
                    let typed_is_dirty = this.buffers.iter().any(|buffer| buffer.path.is_none() && buffer.dirty);
                    check("grid, empty group 4 focused", this.groups.groups().len() == 4 && this.active_index().is_none() && typed_is_dirty, this);
                    // With no active tab, commands do nothing (and do not act on another group).
                    let before = this.group_titles();
                    this.save(&Save, window, cx);
                    this.next_tab(&NextTab, window, cx);
                    this.move_tab_right(&MoveTabRight, window, cx);
                    this.run_palette_command(PaletteCommand::MoveTabToNextGroup, window, cx);
                    this.convert_line_endings(true, window, cx);
                    this.quick_add_next(&QuickAddNext, window, cx);
                    this.jump_to("2", window, cx);
                    let clean = this.buffers.iter().all(|buffer| buffer.path.is_none() || !buffer.dirty);
                    check("commands in an empty group change nothing", this.group_titles() == before && clean, this);
                    this.close_tab(&CloseTab, window, cx);
                    check("cmd-w in an empty group closes it", this.groups.layout() == layout::Layout::Columns(3) && this.groups.focused() == 2, this);
                }));
            }
            {
                let (files, check, e) = (files.clone(), check.clone(), e.clone());
                steps.push(Box::new(move |this, window, cx| {
                    this.open_paths(vec![files[4].clone()], window, cx);
                    check("a file opens in group 3", this.group_titles()[2] == titles(&[&e]), this);
                    this.close_tab(&CloseTab, window, cx);
                    check("closing its only tab closes group 3", this.groups.layout() == layout::Layout::Columns(2) && this.groups.focused() == 1, this);
                    this.reopen_closed_tab(&ReopenClosedTab, window, cx);
                    // With `open_tabs_after_current` (the default) it goes right after the active tab
                    // ("untitled 2"), otherwise at the end.
                    let titles = this.group_titles()[1].clone();
                    let placed = if this.settings.open_tabs_after_current { titles.get(1) } else { titles.last() };
                    check("reopen closed tab opens it in the focused group, placed by open_tabs_after_current", placed == Some(&e) && this.groups.focused() == 1, this);
                }));
            }
            {
                let check = check.clone();
                steps.push(Box::new(move |this, window, cx| {
                    this.run_palette_command(PaletteCommand::SetLayout(layout::Layout::Rows(3)), window, cx);
                    this.run_palette_command(PaletteCommand::SetLayout(layout::Layout::Columns(2)), window, cx);
                    check("three rows and back keeps every tab", this.groups.groups().len() == 2 && this.group_titles()[1].len() == 3, this);
                }));
            }
            {
                let check = check.clone();
                steps.push(Box::new(move |this, window, cx| {
                    // Once the two columns are drawn their area is known. Move the divider
                    // through the method the mouse handlers call, with window coordinates.
                    let painted = this.pane_bounds.get().size.width.as_f32() > 0.0;
                    if painted {
                        println!("selftest groups note: {} renders, the panes were painted at {:?}", this.renders, this.pane_bounds.get());
                        let window_width = window.viewport_size().width.as_f32();
                        let bounds = this.pane_bounds.get();
                        check(
                            "the recorded pane area lies inside the window",
                            bounds.size.width.as_f32() <= window_width && bounds.origin.x.as_f32() >= 0.0,
                            this,
                        );
                    } else {
                        // Nothing is painted while the screen is locked; stand in the window's
                        // own area so the drag arithmetic and the session still get checked.
                        this.pane_bounds.set(Bounds::new(point(px(0.0), px(0.0)), window.viewport_size()));
                        println!(
                            "selftest groups note: {} renders but the panes were never painted (screen locked?), using the window area {:?} instead",
                            this.renders,
                            window.viewport_size()
                        );
                    }
                    let bounds = this.pane_bounds.get();
                    let width = bounds.size.width.as_f32();
                    let at = |share: f32| point(bounds.origin.x + px(width * share), bounds.origin.y + px(10.0));
                    let first = layout::Divider { axis: layout::Axis::Columns, index: 0 };
                    let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
                    let columns = |this: &Nanosub| this.groups.sizes().columns().to_vec();
                    this.drag_pane_divider(first, at(0.3), cx);
                    check("divider dragged to 30%", near(columns(this)[0], 0.3) && near(columns(this)[1], 0.7), this);
                    this.drag_pane_divider(first, at(-0.5), cx);
                    let min = layout::min_share(width);
                    check("dragged past the left edge stops at the minimum", near(columns(this)[0], min), this);
                    this.drag_pane_divider(first, at(1.5), cx);
                    check("dragged past the right edge stops at the minimum", near(columns(this)[1], min), this);
                    this.drag_pane_divider(layout::Divider { axis: layout::Axis::Rows, index: 0 }, at(0.5), cx);
                    check("two columns have no row divider", this.groups.sizes().rows() == [1.0], this);
                    this.reset_pane_sizes(cx);
                    check("double click evens the panes", columns(this) == [0.5, 0.5], this);
                    this.drag_pane_divider(first, at(0.3), cx);
                    check("divider dragged to 30% again, for the session", near(columns(this)[0], 0.3), this);
                }));
            }
            {
                let check = check.clone();
                steps.push(Box::new(move |this, _, cx| {
                    if std::env::var_os("NANOSUB_SESSION_FILE").is_some() {
                        let saved = this.save_session(cx);
                        check("session saved", saved.is_ok(), this);
                    }
                }));
            }
            for mut step in steps {
                this.update_in(cx, |this, window, cx| step(this, window, cx)).ok();
                cx.background_executor().timer(step_pause()).await;
            }
            println!("selftest groups final: {}", this.update(cx, |this, _| this.summary()).unwrap_or_default());
            println!("selftest groups: {} failure(s)", failures.get());
            cx.update(|_, cx| cx.quit()).ok();
        })
        .detach();
    }

    /// Drives the same code paths as the menu and key bindings so the tab logic can be
    /// exercised without synthetic input events. Enabled by `NANOSUB_SELFTEST`; extra files
    /// to open come from `NANOSUB_SELFTEST_FILES` (separated by `:`).
    fn start_self_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let extra_files: Vec<PathBuf> = std::env::var("NANOSUB_SELFTEST_FILES")
            .unwrap_or_default()
            .split(':')
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .collect();
        cx.spawn_in(window, async move |this, cx| {
            let step = Duration::from_millis(1500);
            let report = |label: &'static str, this: &WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                this.update(cx, |this, _| println!("selftest {label}: {}", this.summary()))
                    .ok();
            };
            cx.background_executor().timer(step).await;
            report("start", &this, cx);
            this.update_in(cx, |this, window, cx| this.open_paths(extra_files, window, cx))
                .ok();
            cx.background_executor().timer(step).await;
            report("after open", &this, cx);
            if std::env::var_os("NANOSUB_SELFTEST_HUGE_GUARDS").is_some() {
                // Every command that could change or write a file, run on each viewer tab:
                // each must be refused and leave the file on disk untouched.
                this.update_in(cx, |this, window, cx| {
                    let viewer_tabs: Vec<usize> = (0..this.buffers.len()).filter(|index| this.buffers[*index].huge.is_some()).collect();
                    for index in viewer_tabs {
                        this.activate(index, window, cx);
                        this.save(&Save, window, cx);
                        this.save_as(&SaveAs, window, cx);
                        this.convert_line_endings(false, window, cx);
                        this.convert_line_endings(true, window, cx);
                        this.convert_indentation_command(false, window, cx);
                        this.convert_indentation_command(true, window, cx);
                        this.reopen_with_encoding(Encoding::Utf16Le, window, cx);
                        this.jump_to("1000", window, cx);
                        let editor = this.buffers[index].editor.clone();
                        editor.update(cx, |editor, cx| editor.insert("typed into the placeholder", window, cx));
                        let path = this.buffers[index].path.clone();
                        if let Some(path) = path {
                            this.write_buffer(editor, path, window, cx);
                        }
                        println!("selftest viewer tab {index}: dirty={}", this.buffers[index].dirty);
                    }
                    if std::env::var_os("NANOSUB_SESSION_FILE").is_some() {
                        println!("selftest session save: {:?}", this.save_session(cx));
                    }
                })
                .ok();
                report("after the read-only guards", &this, cx);
            }
            if std::env::var_os("NANOSUB_SELFTEST_EDITOR_ANYWAY").is_some() {
                // File: Open in Editor Anyway on the first viewer tab (small enough that it
                // does not ask): the tab must come back in the editor with the whole file.
                this.update_in(cx, |this, window, cx| {
                    if let Some(index) = this.buffers.iter().position(|buffer| buffer.huge.is_some()) {
                        this.activate(index, window, cx);
                        this.open_in_editor_anyway(&OpenInEditorAnyway, window, cx);
                        let Some(buffer) = this.active_buffer() else {
                            return;
                        };
                        println!(
                            "selftest open in editor anyway: viewer={} editor holds {} bytes, file has {} bytes",
                            buffer.huge.is_some(),
                            buffer.editor.read(cx).value().len(),
                            buffer.path.as_deref().and_then(|path| std::fs::metadata(path).ok()).map_or(0, |metadata| metadata.len())
                        );
                    }
                })
                .ok();
                report("after open in editor anyway", &this, cx);
            }
            if std::env::var_os("NANOSUB_SELFTEST_SAVE_ALL").is_some() {
                this.update_in(cx, |this, window, cx| {
                    let targets: Vec<(Entity<EditorState>, PathBuf)> = this
                        .buffers
                        .iter()
                        .filter_map(|buffer| Some((buffer.editor.clone(), buffer.path.clone()?)))
                        .collect();
                    for (editor, path) in targets {
                        this.write_buffer(editor, path, window, cx);
                    }
                })
                .ok();
                report("after saving every buffer without edits", &this, cx);
            }
            if std::env::var_os("NANOSUB_SELFTEST_EDIT_ALL").is_some() {
                // Inserts "X" after the first column of line 0 and "Y" at the start of line 1
                // (right after the first line break), then saves, so edits next to CRLF and
                // other line endings can be compared byte for byte with the originals.
                this.update_in(cx, |this, window, cx| {
                    let targets: Vec<(Entity<EditorState>, PathBuf)> = this
                        .buffers
                        .iter()
                        .filter_map(|buffer| Some((buffer.editor.clone(), buffer.path.clone()?)))
                        .collect();
                    for (editor, path) in targets {
                        editor.update(cx, |editor, cx| {
                            editor.set_cursor_position(CursorPosition::new(0, 1), window, cx);
                            editor.insert("X", window, cx);
                            editor.set_cursor_position(CursorPosition::new(1, 0), window, cx);
                            editor.insert("Y", window, cx);
                        });
                        this.write_buffer(editor, path, window, cx);
                    }
                })
                .ok();
                report("after editing and saving every buffer", &this, cx);
            }
            this.update_in(cx, |this, window, cx| this.new_file(&NewFile, window, cx))
                .ok();
            cx.background_executor().timer(step).await;
            report("after new file", &this, cx);
            this.update_in(cx, |this, window, cx| {
                let Some(editor) = this.active_buffer().map(|buffer| buffer.editor.clone()) else {
                    return;
                };
                editor.update(cx, |editor, cx| editor.insert("typed text", window, cx));
            })
            .ok();
            cx.background_executor().timer(step).await;
            report("after typing", &this, cx);
            this.update_in(cx, |this, window, cx| this.previous_tab(&PreviousTab, window, cx))
                .ok();
            cx.background_executor().timer(step).await;
            report("after previous tab", &this, cx);
            this.update_in(cx, |this, window, cx| this.next_tab(&NextTab, window, cx))
                .ok();
            cx.background_executor().timer(step).await;
            report("after next tab", &this, cx);
            this.update_in(cx, |this, window, cx| {
                if let Some(index) = this.active_index() {
                    this.remove_buffer(index, window, cx)
                }
            })
            .ok();
            cx.background_executor().timer(step).await;
            report("after closing the active tab", &this, cx);
            if std::env::var_os("NANOSUB_SELFTEST_DIALOG").is_some() {
                this.update_in(cx, |this, window, cx| this.open(&Open, window, cx))
                    .ok();
                return;
            }
            cx.update(|_, cx| cx.quit()).ok();
        })
        .detach();
    }
}

/// Starts a real plugin process (the `plugin::Spawner` used outside the unit tests).
fn spawn_plugin(manifest: &plugin::Manifest) -> Result<Box<dyn plugin::Link>, String> {
    plugin::Process::spawn(manifest).map(|process| Box::new(process) as Box<dyn plugin::Link>)
}

/// The plugins: commands from the palette and key bindings, events, and the editor calls
/// plugins make back. Nothing here waits for a plugin: requests go out through the plugin's
/// writer thread, and answers are read by a task every 10 ms while a plugin runs.
impl Nanosub {
    /// Shows `text` in the status bar for a few seconds.
    fn show_notice(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = plugin::notice_text(text);
        if std::env::var_os("NANOSUB_SELFTEST_PLUGINS").is_some() {
            println!("selftest plugins notice: {text}");
        }
        self.notice_log.push(text.clone());
        if self.notice_log.len() > 200 {
            self.notice_log.remove(0);
        }
        self.notice = Some((text, Instant::now()));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(NOTICE_SECONDS)).await;
            this.update(cx, |_, cx| cx.notify()).ok();
        })
        .detach();
        cx.notify();
    }

    /// The status-bar notice while it is fresh, cut to fit.
    fn current_notice(&self) -> Option<String> {
        let (text, at) = self.notice.as_ref()?;
        if at.elapsed() >= Duration::from_secs(NOTICE_SECONDS) {
            return None;
        }
        Some(if text.chars().count() > 160 { format!("{}\u{2026}", text.chars().take(160).collect::<String>()) } else { text.clone() })
    }

    /// A plugin problem worth a dialog: it cannot start, it was turned off, or it asked for one.
    fn plugin_dialog(&mut self, message: &str, detail: &str, window: &mut Window, cx: &mut Context<Self>) {
        if std::env::var_os("NANOSUB_SELFTEST_PLUGINS").is_some() {
            println!("selftest plugins dialog: {message}: {detail}");
        }
        self.notice_log.push(format!("{message}: {detail}"));
        if std::env::var_os("NANOSUB_SELFTEST_PLUGINS").is_some() {
            return; // an open dialog would stop the self-test's cx.quit()
        }
        show_error(window, message, &plugin::notice_text(detail), cx);
    }

    fn stop_plugins(&mut self) {
        for host in &mut self.plugins {
            host.stop(None);
        }
    }

    fn plugin_refused(&mut self, refusal: plugin::Refusal, window: &mut Window, cx: &mut Context<Self>) {
        match refusal {
            plugin::Refusal::CannotStart(reason) => self.plugin_dialog("A plugin could not be started", &reason, window, cx),
            plugin::Refusal::Disabled(reason) | plugin::Refusal::Busy(reason) => self.show_notice(&reason, cx),
        }
    }

    /// Runs plugin command `index` (of `plugin_commands`) on the active tab: sends the plugin
    /// `run_command` and returns at once; the answer arrives through `pump_plugins`.
    fn run_plugin_command(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((plugin, command, title)) = self.plugin_commands.get(index).cloned() else {
            return;
        };
        let Some(buffer) = self.active_buffer() else {
            self.show_notice(&format!("{title}: no tab is open"), cx);
            return;
        };
        let file = buffer.path.as_ref().map(|path| path.to_string_lossy().into_owned());
        let language = buffer.path.as_deref().and_then(Path::extension).map(|extension| extension.to_string_lossy().to_lowercase());
        let read_only = buffer.huge.is_some();
        let (selection, cursor_line, fingerprint) = if read_only {
            (0..0, 1, None)
        } else {
            let editor = buffer.editor.read(cx);
            (editor.selected_range(), editor.cursor_position().line + 1, Some(plugin::fingerprint(&editor.value())))
        };
        let params = serde_json::json!({
            "file": file,
            "language": language,
            "selection": {"start": selection.start, "end": selection.end},
            "cursor_line": cursor_line,
            "read_only": read_only,
        });
        let buffer_id = buffer.id;
        let mut spawn = spawn_plugin;
        match self.plugins[plugin].run_command(command, Instant::now(), params, buffer_id, fingerprint, file, &mut spawn) {
            Ok(()) => self.ensure_plugin_poll(window, cx),
            Err(refusal) => self.plugin_refused(refusal, window, cx),
        }
    }

    /// Tells every plugin that subscribed to `event` about `path` (starting it if needed).
    fn plugin_event(&mut self, event: plugin::Event, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if self.plugins.is_empty() {
            return;
        }
        let params = serde_json::json!({"file": path.to_string_lossy()});
        let mut spawn = spawn_plugin;
        let mut sent = false;
        let mut refusals = Vec::new();
        for host in &mut self.plugins {
            match host.notify(event, params.clone(), &mut spawn) {
                Ok(delivered) => sent |= delivered,
                // A disabled plugin was reported when it was disabled; events stay quiet.
                Err(plugin::Refusal::CannotStart(reason)) => refusals.push(reason),
                Err(_) => {}
            }
        }
        for reason in refusals {
            self.plugin_dialog("A plugin could not be started", &reason, window, cx);
        }
        if sent {
            self.ensure_plugin_poll(window, cx);
        }
    }

    fn ensure_plugin_poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.plugin_polling {
            return;
        }
        self.plugin_polling = true;
        cx.spawn_in(window, async move |this, cx| {
            // Every 10 ms while a command runs or messages came in during the last second,
            // otherwise every 100 ms (an idle plugin only hears about events).
            let mut last_busy = Instant::now();
            loop {
                let fast = last_busy.elapsed() < Duration::from_secs(1);
                cx.background_executor().timer(Duration::from_millis(if fast { 10 } else { 100 })).await;
                let (keep, busy) = this
                    .update_in(cx, |this, window, cx| {
                        let busy = this.pump_plugins(window, cx);
                        let keep = this.plugins.iter().any(plugin::Host::is_running);
                        this.plugin_polling = keep;
                        (keep, busy)
                    })
                    .unwrap_or((false, false));
                if busy {
                    last_busy = Instant::now();
                }
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }

    /// Handles what the plugins sent since the last poll. True if anything arrived or a
    /// command is in flight.
    fn pump_plugins(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let now = Instant::now();
        let mut busy = self.plugins.iter().any(|host| host.command.is_some());
        for index in 0..self.plugins.len() {
            for output in self.plugins[index].poll(now) {
                busy = true;
                match output {
                    plugin::Output::Call { id, method, params } => {
                        let outcome = self.plugin_call(index, &method, &params, window, cx);
                        self.plugins[index].reply(&id, &outcome);
                    }
                    plugin::Output::CommandDone { outcome: Ok(_), .. } => {}
                    plugin::Output::CommandDone { title, outcome: Err(error) } => {
                        self.show_notice(&format!("{title} failed: {} ({})", error.message, error.code), cx);
                    }
                    plugin::Output::CommandFailed { title, reason } => self.show_notice(&format!("{title} failed: {reason}"), cx),
                    plugin::Output::Problem(text) => self.show_notice(&text, cx),
                    plugin::Output::Disabled(text) => self.plugin_dialog("A plugin was turned off", &text, window, cx),
                }
            }
        }
        busy
    }

    /// Carries out one editor call of plugin `index`. Only `show_message` works at any time;
    /// everything else works on the tab of the command in flight, and is refused once that
    /// tab was closed or its text changed by anything but the plugin's own edits.
    fn plugin_call(&mut self, index: usize, method: &str, params: &serde_json::Value, window: &mut Window, cx: &mut Context<Self>) -> Result<serde_json::Value, plugin::RpcError> {
        let call = plugin::parse_call(method, params)?;
        if let plugin::Call::ShowMessage { text, dialog } = &call {
            let name = self.plugins[index].manifest.name.clone();
            if *dialog {
                self.plugin_dialog(&name, text, window, cx);
            } else {
                self.show_notice(&format!("{name}: {text}"), cx);
            }
            return Ok(serde_json::json!({}));
        }
        let Some(context) = self.plugins[index].command.clone() else {
            return Err(plugin::RpcError::new(
                plugin::NO_COMMAND,
                "no command of this plugin is running: the editor can only be read or changed until the plugin answers run_command",
            ));
        };
        let Some(buffer_index) = self.index_of(context.buffer) else {
            return plugin::check_target(&context, plugin::TargetNow::Closed).map(|()| serde_json::Value::Null);
        };
        let buffer = &self.buffers[buffer_index];
        if buffer.huge.is_some() {
            return plugin::check_target(&context, plugin::TargetNow::ReadOnly).map(|()| serde_json::Value::Null);
        }
        let editor = buffer.editor.clone();
        let file = buffer.path.as_ref().map(|path| path.to_string_lossy().into_owned());
        let (text, selection) = {
            let editor = editor.read(cx);
            (editor.value(), editor.selected_range())
        };
        plugin::check_target(&context, plugin::TargetNow::Text(&text))?;
        let plan = plugin::plan_call(&call, &plugin::Snapshot { text: &text, selection, file: file.as_deref() })?;
        if plan.edit.is_some() || plan.select.is_some() {
            editor.update(cx, |editor, cx| {
                if let Some((range, new_text)) = &plan.edit {
                    // One replacement, so one undo step.
                    editor.set_selected_range(range.clone(), cx);
                    editor.replace(new_text.clone(), window, cx);
                }
                if let Some(range) = &plan.select {
                    editor.set_selected_range(range.clone(), cx);
                }
            });
        }
        if plan.edit.is_some() {
            let now = plugin::fingerprint(&editor.read(cx).value());
            if let Some(command) = self.plugins[index].command.as_mut() {
                command.fingerprint = Some(now);
            }
            cx.notify();
        }
        Ok(plan.reply)
    }
}

/// The scratch folder of `NANOSUB_SELFTEST_PLUGINS` (plugins, files, settings, keymap).
static PLUGIN_SELFTEST_ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
/// Failed checks of the plugin self-test; the process exits with this status after quitting.
static PLUGIN_SELFTEST_FAILURES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The README's worked example, run by the self-test when `/usr/bin/python3` works.
const WORD_COUNT_PY: &str = r#"#!/usr/bin/env python3
"""Word Count: a nanosub plugin that counts the words of the selection, or of the file."""
import json
import sys

next_id = 0


def send(message):
    message["jsonrpc"] = "2.0"
    sys.stdout.write(json.dumps(message) + "\n")
    sys.stdout.flush()


def call(method, **params):
    """Calls nanosub and returns its answer (events that arrive meanwhile are skipped)."""
    global next_id
    next_id += 1
    send({"id": next_id, "method": method, "params": params})
    while True:
        line = sys.stdin.readline()
        if not line:
            sys.exit(0)  # nanosub has gone
        message = json.loads(line)
        if message.get("id") == next_id and "method" not in message:
            if "error" in message:
                raise RuntimeError(message["error"]["message"])
            return message["result"]


def count_words(params):
    selection = params["selection"]
    if selection["start"] < selection["end"]:
        text = call("get_text", start=selection["start"], end=selection["end"])["text"]
        where = "selection"
    else:
        text = call("get_text")["text"]
        where = "file"
    call("show_message", text=f"{len(text.split())} words in the {where}")


while True:
    line = sys.stdin.readline()
    if not line:
        break  # nanosub closed our input: quit
    message = json.loads(line)
    if message.get("method") != "run_command":
        continue  # events and anything else this plugin does not use
    try:
        if message["params"]["id"] == "count":
            count_words(message["params"])
        send({"id": message["id"], "result": None})
    except Exception as error:
        send({"id": message["id"], "error": {"code": -32000, "message": str(error)}})
"#;

const WORD_COUNT_JSON: &str = r#"{
  "name": "Word Count",
  "command": ["python3", "word_count.py"],
  "commands": [{"id": "count", "title": "Count Words"}]
}
"#;

/// The plugin the self-test edits with, in plain `/bin/sh` and `sed` (it relies on nanosub's
/// own messages being simple; a real plugin should use a JSON library).
const EDIT_DEMO_SH: &str = r#"#!/bin/sh
echo $$ >> ../../pids.txt
num() { printf '%s\n' "$1" | sed -n "s/.*\"$2\":\([0-9][0-9]*\).*/\1/p"; }
str() { printf '%s\n' "$1" | sed -n "s/.*\"$2\":\"\([^\"]*\)\".*/\1/p"; }
code() { printf '%s\n' "$1" | sed -n 's/.*"code":\(-[0-9]*\).*/\1/p'; }
call() { printf '{"jsonrpc":"2.0","id":"%s","method":"%s","params":%s}\n' "$1" "$2" "$3"; IFS= read -r reply; }
answer() { printf '{"jsonrpc":"2.0","id":%s,"result":{"ok":true}}\n' "$1"; }
while IFS= read -r line; do
  case "$line" in
  *'"method":"on_load"'*|*'"method":"on_save"'*)
    printf '%s\n' "$line" >> events.log
    call e1 show_message "{\"text\":\"saw $(str "$line" method)\"}"
    ;;
  *'"method":"run_command"'*)
    id=$(num "$line" id)
    case "$(str "$line" id)" in
    stamp)
      start=$(num "$line" start); end=$(num "$line" end)
      call t1 get_text "{\"start\":$start,\"end\":$end}"
      case "$reply" in *'"error"'*)
        call m1 show_message "{\"text\":\"refused $(code "$reply")\"}"; answer "$id"; continue;;
      esac
      text=$(str "$reply" text)
      call r1 replace_range "{\"start\":$start,\"end\":$end,\"text\":\"[$text]\"}"
      call m1 show_message "{\"text\":\"stamped $text\"}"
      answer "$id";;
    path)
      call p1 get_file_path '{}'
      call m1 show_message "{\"text\":\"path $(str "$reply" file)\"}"
      answer "$id";;
    stale)
      call t1 get_text '{}'
      sleep 1
      call r1 replace_range '{"start":0,"end":0,"text":"STALE"}'
      call m1 show_message "{\"text\":\"stale edit answered $(code "$reply")\"}"
      answer "$id";;
    late)
      answer "$id"
      call r1 replace_range '{"start":0,"end":0,"text":"LATE"}'
      call m1 show_message "{\"text\":\"late edit answered $(code "$reply")\"}";;
    bad)
      call b1 write_file '{"path":"/tmp/nanosub-never","text":"x"}'
      first=$(code "$reply")
      call b2 replace_range '{"start":0,"end":999999,"text":"x"}'
      call m1 show_message "{\"text\":\"bad calls answered $first $(code "$reply")\"}"
      answer "$id";;
    insert)
      call s1 set_selection '{"start":6,"end":11}'
      call g1 get_selection '{}'
      selection="$(num "$reply" start) $(num "$reply" end)"
      call i1 insert_at_cursor '{"text":"X"}'
      call m1 show_message "{\"text\":\"inserted over $selection\"}"
      answer "$id";;
    esac;;
  esac
done
"#;

const EDIT_DEMO_JSON: &str = r#"{
  "name": "Edit Demo",
  "command": ["./run.sh"],
  "commands": [
    {"id": "stamp", "title": "Stamp Selection"},
    {"id": "path", "title": "Show Path"},
    {"id": "stale", "title": "Stale Edit"},
    {"id": "late", "title": "Late Edit"},
    {"id": "bad", "title": "Bad Calls"},
    {"id": "insert", "title": "Insert X"}
  ],
  "events": ["on_load", "on_save"]
}
"#;

const CRASH_SH: &str = "#!/bin/sh\necho $$ >> ../../pids.txt\nwhile IFS= read -r line; do exit 7; done\n";
const HANG_SH: &str = "#!/bin/sh\necho $$ >> ../../pids.txt\nwhile IFS= read -r line; do sleep 30 & echo $! >> ../../pids.txt; wait; done\n";
const GARBAGE_SH: &str = r#"#!/bin/sh
echo $$ >> ../../pids.txt
while IFS= read -r line; do
  id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  printf 'this is not json\n{"id":\n[1,2,3]\n'
  head -c 33554500 /dev/zero | tr '\000' x
  printf '\n{"jsonrpc":"2.0","id":424242,"result":1}\n{"jsonrpc":"2.0","method":"log","params":{}}\n'
  printf '{"jsonrpc":"2.0","id":%s,"result":null}\n' "$id"
done
"#;

/// Writes the scratch folder for `NANOSUB_SELFTEST_PLUGINS` and points every file nanosub
/// reads at start (settings, snippets, session, keymap) into it. Returns the plugins folder.
fn plugin_self_test_setup() -> std::io::Result<PathBuf> {
    let root = std::env::temp_dir().join(format!("nanosub-selftest-plugins-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let plugins = root.join("plugins");
    let script = |folder: &str, manifest: &str, file: &str, body: &str| -> std::io::Result<()> {
        let dir = plugins.join(folder);
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("plugin.json"), manifest)?;
        if !file.is_empty() {
            std::fs::write(dir.join(file), body)?;
            #[cfg(unix)]
            std::fs::set_permissions(dir.join(file), std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
        }
        Ok(())
    };
    script("edit", EDIT_DEMO_JSON, "run.sh", EDIT_DEMO_SH)?;
    script("crash", r#"{"name":"Crash Demo","command":["./run.sh"],"commands":[{"id":"crash","title":"Crash"}]}"#, "run.sh", CRASH_SH)?;
    script("hang", r#"{"name":"Hang Demo","command":["./run.sh"],"commands":[{"id":"hang","title":"Hang"}],"timeout_ms":1000}"#, "run.sh", HANG_SH)?;
    script("garbage", r#"{"name":"Garbage Demo","command":["./run.sh"],"commands":[{"id":"garbage","title":"Garbage"}]}"#, "run.sh", GARBAGE_SH)?;
    script("missing", r#"{"name":"Missing Demo","command":["./does-not-exist.sh"],"commands":[{"id":"x","title":"Start"}]}"#, "", "")?;
    script("broken", "{ this is not json", "", "")?;
    // The Python example runs only if `python3` on the PATH really works (on a Mac without
    // the command line tools, /usr/bin/python3 is a stub that offers to install them).
    let python = std::process::Command::new("python3").args(["-c", "import sys; print(sys.executable, sys.version.split()[0])"]).output();
    match python {
        Ok(output) if output.status.success() => {
            println!("selftest plugins: the Python example runs with {}", String::from_utf8_lossy(&output.stdout).trim());
            script("wordcount", WORD_COUNT_JSON, "word_count.py", WORD_COUNT_PY)?;
        }
        _ => println!("selftest plugins: no working python3 on the PATH, so the Python example is skipped"),
    }
    std::fs::write(root.join("doc.txt"), "hello world\n")?;
    std::fs::write(root.join("other.txt"), "other text\n")?;
    std::fs::write(root.join("big.txt"), "a large file line\n".repeat(70_000))?; // 1.26 MB
    std::fs::write(root.join("settings.json"), "{\"large_file_threshold_mb\": 1}\n")?;
    std::fs::write(root.join("snippets.json"), "[]\n")?;
    std::fs::write(root.join("keymap.json"), "[{\"keys\": \"f6\", \"command\": \"Edit Demo: Stamp Selection\"}]\n")?;
    // SAFETY: this runs in `main` before any other thread exists (the single-instance
    // listener is never started under a self-test, and gpui has not started yet).
    unsafe {
        std::env::set_var("NANOSUB_SETTINGS_FILE", root.join("settings.json"));
        std::env::set_var("NANOSUB_SNIPPETS_FILE", root.join("snippets.json"));
        std::env::set_var("NANOSUB_KEYMAP_FILE", root.join("keymap.json"));
        std::env::set_var("NANOSUB_SESSION_FILE", root.join("session.json"));
    }
    println!("selftest plugins: scratch folder {}", root.display());
    let _ = PLUGIN_SELFTEST_ROOT.set(root);
    Ok(plugins)
}

/// After quitting: every process a self-test plugin started (they wrote their pids) must be
/// gone. Prints the result and exits with the number of failed checks.
fn finish_plugin_self_test() {
    let Some(root) = PLUGIN_SELFTEST_ROOT.get() else {
        return;
    };
    let pids: Vec<u32> = std::fs::read_to_string(root.join("pids.txt"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.trim().parse().ok())
        .collect();
    let alive = |pid: u32| platform::process_alive(pid);
    let deadline = Instant::now() + Duration::from_secs(2);
    while pids.iter().any(|pid| alive(*pid)) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let left: Vec<u32> = pids.iter().copied().filter(|pid| alive(*pid)).collect();
    let ok = !pids.is_empty() && left.is_empty();
    if !ok {
        PLUGIN_SELFTEST_FAILURES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
    println!("selftest plugins {} after quit, every plugin process is gone: {} started, still alive {left:?}", if ok { "ok  " } else { "FAIL" }, pids.len());
    let failures = PLUGIN_SELFTEST_FAILURES.load(std::sync::atomic::Ordering::SeqCst);
    println!("selftest plugins: {failures} failure(s)");
    if failures == 0 {
        let _ = std::fs::remove_dir_all(root); // kept for a look when something failed
    }
    std::process::exit(failures.min(100) as i32);
}

impl Nanosub {
    /// `NANOSUB_SELFTEST_PLUGINS=1`: real plugin processes from a scratch folder (written by
    /// `plugin_self_test_setup`), driven through the palette, a key binding and
    /// `run_palette_command`, with the buffer, undo, notices and events checked after each
    /// step. Quits through `cx.quit()` so the real quit hook stops the plugins, then checks
    /// that their processes are gone and exits with the number of failures.
    fn start_plugin_self_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = PLUGIN_SELFTEST_ROOT.get().cloned() else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let check = |label: &str, ok: bool, detail: String| {
                if !ok {
                    PLUGIN_SELFTEST_FAILURES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                println!("selftest plugins {} {label}: {detail}", if ok { "ok  " } else { "FAIL" });
            };
            let text = |this: &Nanosub, cx: &App| this.active_buffer().map(|buffer| buffer.editor.read(cx).value().to_string()).unwrap_or_default();
            let logged = |this: &Nanosub, needle: &str| this.notice_log.iter().any(|line| line.contains(needle));
            let index_of = |this: &Nanosub, title: &str| this.plugin_commands.iter().position(|(_, _, known)| known == title);
            macro_rules! pause {
                ($ms:expr) => {
                    cx.background_executor().timer(Duration::from_millis($ms)).await
                };
            }
            // Waits up to `$secs` seconds for the condition; evaluates to whether it held.
            macro_rules! wait_for {
                ($secs:expr, |$this:ident, $cx:ident| $cond:expr) => {{
                    let deadline = Instant::now() + Duration::from_secs_f64($secs);
                    loop {
                        let ok = this.update(cx, |$this, $cx| $cond).unwrap_or(false);
                        if ok || Instant::now() >= deadline {
                            break ok;
                        }
                        pause!(20);
                    }
                }};
            }
            // Runs a plugin command now, as the palette does.
            macro_rules! run_now {
                ($title:expr) => {
                    this.update_in(cx, |this, window, cx| match index_of(this, $title) {
                        Some(index) => this.run_palette_command(PaletteCommand::Plugin(index), window, cx),
                        None => println!("selftest plugins: no command {}", $title),
                    })
                    .ok();
                };
            }
            // Waits for every command in flight to end (a plugin shows its message before it
            // answers run_command), then runs one.
            macro_rules! run {
                ($title:expr) => {
                    let _ = wait_for!(5.0, |this, _cx| this.plugins.iter().all(|host| host.command.is_none()));
                    run_now!($title);
                };
            }
            let doc = root.join("doc.txt");
            let doc_text = || std::fs::read_to_string(root.join("doc.txt")).unwrap_or_default();
            pause!(300);

            // Discovery.
            let (titles, broken) = this
                .update(cx, |this, _| (this.plugin_commands.iter().map(|(_, _, title)| title.clone()).collect::<Vec<_>>(), logged(this, "broken: plugin.json is not valid JSON")))
                .unwrap_or_default();
            check(
                "plugin commands are found, prefixed with the plugin name",
                titles.iter().any(|title| title == "Edit Demo: Stamp Selection") && titles.iter().any(|title| title == "Hang Demo: Hang"),
                format!("{titles:?}"),
            );
            check("a broken plugin.json is reported at start", broken, String::new());
            let running = this.update(cx, |this, _| this.plugins.iter().filter(|host| host.is_running()).count()).unwrap_or(9);
            check("no plugin runs before it is used", running == 0, format!("{running} running"));

            // on_load starts the subscribed plugin lazily and delivers the event.
            this.update_in(cx, |this, window, cx| {
                this.open_paths(vec![doc.clone()], window, cx);
                if let Some(index) = this.buffers.iter().position(|buffer| buffer.path.is_none()) {
                    this.remove_buffer(index, window, cx);
                }
            })
            .ok();
            let events = root.join("plugins/edit/events.log");
            let canonical_doc = std::fs::canonicalize(&doc).unwrap_or(doc.clone());
            let delivered = wait_for!(3.0, |this, _cx| std::fs::read_to_string(&events).unwrap_or_default().contains("on_load") && logged(this, "Edit Demo: saw on_load"));
            let log = std::fs::read_to_string(&events).unwrap_or_default();
            check("on_load reached the plugin with the file", delivered && log.contains(&*canonical_doc.to_string_lossy()), log.trim().to_owned());
            let only_edit = this.update(cx, |this, _| this.plugins.iter().filter(|host| host.is_running()).map(|host| host.manifest.name.clone()).collect::<Vec<_>>()).unwrap_or_default();
            check("only the subscribed plugin was started", only_edit == vec!["Edit Demo".to_owned()], format!("{only_edit:?}"));

            // Through the real command palette: type, then Enter.
            this.update_in(cx, |this, window, cx| {
                if let Some(editor) = this.active_buffer().map(|buffer| buffer.editor.clone()) {
                    editor.update(cx, |editor, cx| editor.set_selected_range(0..5, cx));
                }
                this.open_palette(PaletteMode::Commands, window, cx);
            })
            .ok();
            pause!(200);
            for key in "stamp selection".chars() {
                let keystroke = Keystroke {
                    modifiers: Modifiers::default(),
                    key: if key == ' ' { "space".to_owned() } else { key.to_string() },
                    key_char: Some(key.to_string()),
                };
                cx.update(|window, cx| {
                    window.dispatch_keystroke(keystroke, cx);
                })
                .ok();
            }
            pause!(200);
            let top = this
                .update(cx, |this, _| this.palette.as_ref().and_then(|palette| palette.matches.first().map(|index| palette.items[*index].label.clone())))
                .ok()
                .flatten();
            check("the palette lists the plugin command", top.as_deref() == Some("Edit Demo: Stamp Selection"), format!("{top:?}"));
            cx.update(|window, cx| {
                if let Ok(enter) = Keystroke::parse("enter") {
                    window.dispatch_keystroke(enter, cx);
                }
            })
            .ok();
            let done = wait_for!(3.0, |this, _cx| logged(this, "Edit Demo: stamped hello"));
            let now = this.update(cx, |this, cx| text(this, cx)).unwrap_or_default();
            check("the palette ran the plugin, which read and replaced the selection", done && now == "[hello] world\n", format!("{now:?}"));
            pause!(100);
            let dirty = this.update(cx, |this, _| this.active_buffer().is_some_and(|buffer| buffer.dirty)).unwrap_or(false);
            check("the plugin's edit marks the tab unsaved, the file is untouched", dirty && doc_text() == "hello world\n", String::new());

            // One Undo reverts the plugin's edit.
            cx.update(|window, cx| window.dispatch_action(Box::new(gpui_kit::component::input::Undo), cx)).ok();
            pause!(150);
            let now = this.update(cx, |this, cx| text(this, cx)).unwrap_or_default();
            check("one undo reverts the plugin edit", now == "hello world\n", format!("{now:?}"));

            // set_selection, get_selection and insert_at_cursor, then one Undo.
            run!("Edit Demo: Insert X");
            let done = wait_for!(3.0, |this, _cx| logged(this, "Edit Demo: inserted over 6 11"));
            let now = this.update(cx, |this, cx| text(this, cx)).unwrap_or_default();
            check("set_selection, get_selection and insert_at_cursor", done && now == "hello X\n", format!("{now:?}"));
            let _ = wait_for!(3.0, |this, _cx| this.plugins.iter().all(|host| host.command.is_none()));
            this.update_in(cx, |this, window, cx| this.refocus(window, cx)).ok();
            cx.update(|window, cx| window.dispatch_action(Box::new(gpui_kit::component::input::Undo), cx)).ok();
            pause!(150);
            let now = this.update(cx, |this, cx| text(this, cx)).unwrap_or_default();
            check("one undo reverts insert_at_cursor", now == "hello world\n", format!("{now:?}"));

            // Through a key binding to the plugin title in keymap.json.
            this.update_in(cx, |this, window, cx| {
                if let Some(editor) = this.active_buffer().map(|buffer| buffer.editor.clone()) {
                    editor.update(cx, |editor, cx| editor.set_selected_range(6..11, cx));
                }
                this.refocus(window, cx);
                if let Some(editor) = this.active_buffer().map(|buffer| buffer.editor.clone()) {
                    editor.update(cx, |editor, cx| editor.set_selected_range(6..11, cx));
                }
            })
            .ok();
            pause!(100);
            cx.update(|window, cx| {
                if let Ok(f6) = Keystroke::parse("f6") {
                    window.dispatch_keystroke(f6, cx);
                }
            })
            .ok();
            let done = wait_for!(3.0, |this, _cx| logged(this, "Edit Demo: stamped world"));
            let now = this.update(cx, |this, cx| text(this, cx)).unwrap_or_default();
            check("f6 from keymap.json ran the plugin command", done && now == "hello [world]\n", format!("{now:?}"));

            run!("Edit Demo: Show Path");
            let done = wait_for!(3.0, |this, _cx| logged(this, &format!("Edit Demo: path {}", canonical_doc.display())));
            check("get_file_path gives the tab's file", done, String::new());

            // on_save after a successful save.
            this.update_in(cx, |this, window, cx| {
                if let Some((editor, path)) = this.active_buffer().and_then(|buffer| Some((buffer.editor.clone(), buffer.path.clone()?))) {
                    this.write_buffer(editor, path, window, cx);
                }
            })
            .ok();
            let saved = wait_for!(3.0, |this, _cx| logged(this, "Edit Demo: saw on_save"));
            check("on_save arrives after the save", saved && std::fs::read_to_string(&events).unwrap_or_default().contains("on_save") && doc_text() == "hello [world]\n", doc_text());

            // The text changes while the command runs: the plugin's later edit is refused.
            run!("Edit Demo: Stale Edit");
            pause!(400);
            this.update_in(cx, |this, window, cx| {
                if let Some(editor) = this.active_buffer().map(|buffer| buffer.editor.clone()) {
                    editor.update(cx, |editor, cx| {
                        editor.set_selected_range(0..0, cx);
                        editor.insert("USER ", window, cx);
                    });
                }
            })
            .ok();
            let refused = wait_for!(4.0, |this, _cx| logged(this, "stale edit answered -32002"));
            let now = this.update(cx, |this, cx| text(this, cx)).unwrap_or_default();
            check("an edit after the user changed the text is refused (-32002)", refused && now == "USER hello [world]\n", format!("{now:?}"));

            run!("Edit Demo: Late Edit");
            let refused = wait_for!(3.0, |this, _cx| logged(this, "late edit answered -32001"));
            let now = this.update(cx, |this, cx| text(this, cx)).unwrap_or_default();
            check("an edit after the plugin answered run_command is refused (-32001)", refused && !now.contains("LATE"), format!("{now:?}"));

            run!("Edit Demo: Bad Calls");
            let refused = wait_for!(3.0, |this, _cx| logged(this, "bad calls answered -32601 -32602"));
            check("an unknown method (write_file) and a range past the end are refused", refused && !root.join("plugins/edit/x").exists(), String::new());
            check("nothing was written to /tmp/nanosub-never", !Path::new("/tmp/nanosub-never").exists(), String::new());

            // Busy: a second command while one runs.
            run!("Edit Demo: Stale Edit");
            run_now!("Edit Demo: Show Path");
            let busy = wait_for!(1.0, |this, _cx| logged(this, "Edit Demo is still running Edit Demo: Stale Edit"));
            check("a second command of a busy plugin is refused", busy, String::new());
            let _ = wait_for!(4.0, |this, _cx| this.plugins.iter().all(|host| host.command.is_none()));

            // The tab closes while the command runs.
            this.update_in(cx, |this, window, cx| this.open_paths(vec![root.join("other.txt")], window, cx)).ok();
            pause!(200);
            this.update(cx, |this, _| this.notice_log.clear()).ok();
            run!("Edit Demo: Stale Edit");
            pause!(400);
            this.update_in(cx, |this, window, cx| {
                if let Some(index) = this.active_index() {
                    this.remove_buffer(index, window, cx);
                }
            })
            .ok();
            let refused = wait_for!(4.0, |this, _cx| logged(this, "stale edit answered -32002"));
            check("an edit after its tab was closed is refused (-32002)", refused && std::fs::read_to_string(root.join("other.txt")).unwrap_or_default() == "other text\n", String::new());

            // The read-only large-file viewer.
            let big = root.join("big.txt");
            let before = std::fs::read(&big).unwrap_or_default();
            this.update_in(cx, |this, window, cx| this.open_paths(vec![big.clone()], window, cx)).ok();
            pause!(300);
            let viewer = this.update(cx, |this, _| this.active_is_huge()).unwrap_or(false);
            run!("Edit Demo: Stamp Selection");
            let refused = wait_for!(3.0, |this, _cx| logged(this, "Edit Demo: refused -32003"));
            let dirty = this.update(cx, |this, _| this.active_buffer().is_some_and(|buffer| buffer.dirty)).unwrap_or(true);
            check("the large-file viewer refuses plugin reads and edits (-32003)", viewer && refused && !dirty && std::fs::read(&big).unwrap_or_default() == before, format!("viewer={viewer}"));
            this.update_in(cx, |this, window, cx| this.open_paths(vec![doc.clone()], window, cx)).ok();

            // A plugin that exits: reported each time, restarted, then turned off.
            for round in 1..=plugin::MAX_EXITS {
                run!("Crash Demo: Crash");
                let failed = wait_for!(3.0, |this, _cx| this.notice_log.iter().filter(|line| line.contains("Crash Demo: Crash failed: Crash Demo exited (exit code 7)")).count() >= round as usize);
                check(&format!("crash {round} is reported"), failed, String::new());
            }
            let disabled = wait_for!(1.0, |this, _cx| logged(this, "A plugin was turned off: Crash Demo stopped 3 times"));
            let starts = this.update(cx, |this, _| this.plugins.iter().find(|host| host.manifest.name == "Crash Demo").map_or(0, |host| host.starts)).unwrap_or(0);
            check("after 3 exits the plugin is turned off with a dialog", disabled && starts == 3, format!("{starts} starts"));
            run!("Crash Demo: Crash");
            pause!(100);
            let starts = this.update(cx, |this, _| this.plugins.iter().find(|host| host.manifest.name == "Crash Demo").map_or(0, |host| host.starts)).unwrap_or(0);
            check("a turned-off plugin is not started again", starts == 3, format!("{starts} starts"));

            // A plugin that never answers: the window keeps running, the command times out.
            run!("Hang Demo: Hang");
            let mut worst = Duration::ZERO;
            for _ in 0..5 {
                let started = Instant::now();
                pause!(100);
                worst = worst.max(started.elapsed().saturating_sub(Duration::from_millis(100)));
            }
            check("the window is not blocked while a plugin hangs", worst < Duration::from_millis(60), format!("worst timer lateness {} ms", worst.as_millis()));
            let timed_out = wait_for!(3.0, |this, _cx| logged(this, "Hang Demo: Hang failed: no answer within 1.0 s"));
            let running = this.update(cx, |this, _| this.plugins.iter().any(|host| host.manifest.name == "Hang Demo" && host.is_running())).unwrap_or(true);
            check("a hanging command times out and the plugin is stopped", timed_out && !running, String::new());

            // Garbage: malformed lines, a 32 MB+ line, an unknown answer; the real answer works.
            run!("Garbage Demo: Garbage");
            let survived = wait_for!(10.0, |this, _cx| this.plugins.iter().any(|host| host.manifest.name == "Garbage Demo" && host.command.is_none()));
            let (malformed, oversized, unknown, failed) = this
                .update(cx, |this, _| {
                    (
                        logged(this, "Garbage Demo sent a message nanosub cannot read: not valid JSON"),
                        logged(this, "bytes or more; the limit is 33554432"),
                        logged(this, "answered a request that is not waiting (id 424242"),
                        logged(this, "Garbage Demo: Garbage failed"),
                    )
                })
                .unwrap_or_default();
            check("garbage is reported, never fatal, and the real answer still ends the command", survived && malformed && oversized && unknown && !failed, format!("{malformed} {oversized} {unknown} {failed}"));

            run!("Missing Demo: Start");
            let reported = wait_for!(1.0, |this, _cx| logged(this, "A plugin could not be started: Missing Demo could not be started"));
            check("a plugin that cannot start says so in a dialog", reported, String::new());

            if titles.iter().any(|title| title == "Word Count: Count Words") {
                this.update_in(cx, |this, window, cx| {
                    this.open_paths(vec![doc.clone()], window, cx);
                    if let Some(editor) = this.active_buffer().map(|buffer| buffer.editor.clone()) {
                        editor.update(cx, |editor, cx| editor.set_selected_range(0..0, cx));
                    }
                })
                .ok();
                run!("Word Count: Count Words");
                let counted = wait_for!(5.0, |this, _cx| logged(this, "Word Count: 3 words in the file"));
                check("the README's Python example counts the words of the file", counted, String::new());
            } else {
                println!("selftest plugins skip the Python example: /usr/bin/python3 is missing");
            }

            let running = this.update(cx, |this, _| this.plugins.iter().filter(|host| host.is_running()).count()).unwrap_or(0);
            println!("selftest plugins: quitting with {running} plugin process(es) running");
            cx.update(|_, cx| cx.quit()).ok();
        })
        .detach();
    }
}

impl Nanosub {
    /// Moves a split-pane divider to the mouse position `position` (window coordinates), as a
    /// drag does: the position becomes a share of the panes' area as last drawn, and each pane
    /// keeps at least 160 px or 12% of that area (see `layout::min_share`).
    fn drag_pane_divider(&mut self, divider: layout::Divider, position: Point<Pixels>, cx: &mut Context<Self>) {
        let bounds = self.pane_bounds.get();
        let (offset, extent) = match divider.axis {
            layout::Axis::Columns => (position.x - bounds.origin.x, bounds.size.width),
            layout::Axis::Rows => (position.y - bounds.origin.y, bounds.size.height),
        };
        let extent = extent.as_f32();
        if extent <= 0.0 {
            return;
        }
        if self.groups.set_divider(divider, offset.as_f32() / extent, layout::min_share(extent)) {
            cx.notify();
        }
    }

    /// Makes the split panes equal again (a double click on a divider).
    fn reset_pane_sizes(&mut self, cx: &mut Context<Self>) {
        if self.groups.reset_sizes() {
            cx.notify();
        }
    }

    /// The dividers between the split panes, laid over them, and an invisible canvas that
    /// records where the panes are and, during a drag, follows the mouse with capture-phase
    /// listeners (as the large-file viewer's scrollbar does), so a fast drag over an editor or
    /// out of the window does not lose the divider.
    fn pane_dividers(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let dragging = self.pane_drag;
        let bounds_cell = self.pane_bounds.clone();
        let weak = cx.entity().downgrade();
        let tracker = canvas(
            move |bounds, _, _| bounds,
            move |_, bounds, window, _| {
                bounds_cell.set(bounds);
                let Some(divider) = dragging else {
                    return;
                };
                let this = weak.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    this.update(cx, |this, cx| {
                        if event.pressed_button == Some(MouseButton::Left) {
                            this.drag_pane_divider(divider, event.position, cx);
                        } else {
                            // The button went up somewhere the up event did not reach.
                            this.pane_drag = None;
                            cx.notify();
                        }
                    })
                    .ok();
                });
                let this = weak.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        this.update(cx, |this, cx| {
                            this.pane_drag = None;
                            cx.notify();
                        })
                        .ok();
                    }
                });
            },
        )
        .absolute()
        .size_full()
        .into_any_element();
        let mut elements = vec![tracker];
        for (divider, at) in self.groups.sizes().dividers() {
            let id = match divider.axis {
                layout::Axis::Columns => divider.index,
                layout::Axis::Rows => 10 + divider.index,
            };
            let strip = div().id(("pane-divider", id)).absolute().occlude();
            let strip = match divider.axis {
                layout::Axis::Columns => strip.top_0().h_full().left(relative(at)).ml(px(-2.5)).w(px(5.0)).cursor_col_resize(),
                layout::Axis::Rows => strip.left_0().w_full().top(relative(at)).mt(px(-2.5)).h(px(5.0)).cursor_row_resize(),
            };
            let strip = if dragging == Some(divider) {
                strip.bg(cx.theme().accent)
            } else {
                strip.hover(|style| style.bg(cx.theme().border))
            };
            elements.push(
                strip
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if event.click_count >= 2 {
                                this.pane_drag = None;
                                this.reset_pane_sizes(cx);
                            } else {
                                this.pane_drag = Some(divider);
                            }
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
            );
        }
        elements
    }

    /// The tab bar of pane `group`.
    fn group_tab_bar(&self, group: usize, cx: &mut Context<Self>) -> TabBar {
        let this = cx.entity();
        let shown = &self.groups.groups()[group];
        let ids: Vec<u64> = shown.tabs.iter().copied().filter(|id| self.index_of(*id).is_some()).collect();
        let selected = ids.iter().position(|id| Some(*id) == shown.active);
        let tabs: Vec<Tab> = ids
            .iter()
            .filter_map(|id| self.index_of(*id).map(|index| (*id, &self.buffers[index])))
            .map(|(id, buffer)| {
                let this = this.clone();
                let close_button = div()
                    .id(("close-tab", id as usize))
                    .size(px(16.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.0))
                    .cursor_pointer()
                    .opacity(0.5)
                    .hover(|style| style.opacity(1.0))
                    .child("\u{00d7}")
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        this.update(cx, |this, cx| {
                            if let Some(index) = this.index_of(id) {
                                this.close_index(index, window, cx);
                            }
                        });
                    });
                let menu = self.tab_menu(id, cx);
                let label = div().id(("tab-label", id as usize)).child(buffer.title()).context_menu(menu);
                Tab::new().child(label).suffix(close_button)
            })
            .collect();
        let bar = TabBar::new(("tabs", group)).children(tabs).on_click(move |position, window, cx| {
            let Some(id) = ids.get(*position).copied() else {
                return;
            };
            this.update(cx, |this, cx| {
                if let Some(index) = this.index_of(id) {
                    this.activate(index, window, cx);
                }
            });
        });
        match selected {
            Some(selected) => bar.selected_index(selected),
            None => bar,
        }
    }

    /// What an empty pane shows. The focused one holds the window's focus handle, so key
    /// bindings still reach the window. Only that element tracks the handle: gpui moves the
    /// focus to a tracking element on every click inside it, so tracking it on the root would
    /// take the keyboard away from the editor whenever the sidebar or a status bar is clicked.
    fn empty_pane(&self, group: usize, cx: &mut Context<Self>) -> AnyElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(12.0))
            .text_color(cx.theme().muted_foreground)
            .when(group == self.groups.focused(), |pane| pane.track_focus(&self.focus_handle))
            .child(format!("Group {}: no tabs", group + 1))
            .into_any_element()
    }

    /// The editor (or large-file viewer) of pane `group`'s active tab; None for an empty pane.
    fn group_editor(&self, group: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.groups.groups().get(group)?.active?;
        let buffer = &self.buffers[self.index_of(id)?];
        if let Some(view) = &buffer.huge {
            return Some(div().size_full().child(view.clone()).into_any_element());
        }
        // The element sets the state's read-only flag on every render, so it is given here.
        let mut editor = Editor::new(&buffer.editor).h(relative(1.0)).bordered(false).readonly(buffer.following);
        if let Some(size) = buffer.settings.font_size {
            editor = editor.text_size(px(size));
        }
        if let Some(family) = &buffer.settings.font_family {
            editor = editor.font_family(family.clone());
        }
        let Some(vi) = self.vi_states.get(&buffer.id).filter(|_| self.vi_enabled) else {
            let element = self.with_rulers(buffer, editor.into_any_element(), cx);
            return Some(self.with_minimap(buffer, element, cx));
        };
        // Vi mode: after the editor has registered its input handler, an element painted after
        // it registers the vi wrapper, which then wins (gpui keeps the last one registered for
        // the focused element).
        let state = buffer.editor.clone();
        let text_allowed = vi.text_allowed.clone();
        let probe = self.vi_probe.clone();
        let wrapper = canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                let focus = state.focus_handle(cx);
                // The bounds the editor gave its own handler, so IME windows land in the same place.
                let Some(bounds) = state.read(cx).text_bounds() else {
                    return;
                };
                let inner = ElementInputHandler::new(bounds, state.clone());
                window.handle_input(&focus, ViInputHandler { inner, text_allowed, probe }, cx);
            },
        )
        .absolute()
        .size_full();
        let element = div().relative().size_full().child(editor).child(wrapper).into_any_element();
        let element = self.with_rulers(buffer, element, cx);
        Some(self.with_minimap(buffer, element, cx))
    }

    /// Draws the `rulers` columns over the editor of tab `buffer`: a one-pixel line at each
    /// column, measured with the editor's font from where its text starts, following the
    /// horizontal scroll. Painted after the editor reads its layout, so it is never a frame behind.
    fn with_rulers(&self, buffer: &Buffer, element: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let rulers = buffer.settings.rulers.clone();
        if rulers.is_empty() {
            return element;
        }
        let state = buffer.editor.clone();
        let theme = cx.theme();
        let family = buffer.settings.font_family.clone().map(SharedString::from).unwrap_or_else(|| theme.mono_font_family.clone());
        let font_size = buffer.settings.font_size.unwrap_or(theme.mono_font_size.as_f32());
        let color = theme.foreground.opacity(0.15);
        let overlay = canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                let state = state.read(cx);
                let (Some(bounds), Some(offset)) = (state.text_bounds(), state.text_origin_offset()) else {
                    return;
                };
                let text_system = window.text_system();
                let font_id = text_system.resolve_font(&font(family.clone()));
                let Ok(advance) = text_system.advance(font_id, px(font_size), 'm') else {
                    return;
                };
                // The text bounds move with the horizontal scroll; the visible area does not.
                let origin = bounds.origin.x + offset;
                let visible = bounds.origin.x - state.scroll_offset().x;
                for column in &rulers {
                    let x = origin + advance.width * (*column as f32);
                    if x < visible + offset || x >= visible + bounds.size.width {
                        continue;
                    }
                    window.paint_quad(fill(Bounds::new(point(x, bounds.origin.y), size(px(1.0), bounds.size.height)), color));
                }
            },
        )
        .absolute()
        .size_full();
        div().relative().size_full().child(element).child(overlay).into_any_element()
    }
}

/// What `state`'s editor shows, for the minimap: its first and last visible lines from the
/// scroll position and the display map (so soft-wrapped and folded lines count right), and how
/// far it is scrolled. None before the editor's first layout.
fn minimap_view(state: &EditorState) -> Option<minimap::View> {
    let line_height = f64::from(state.line_height()?.as_f32());
    let viewport = f64::from(state.text_bounds()?.size.height.as_f32());
    let map = state.display_map();
    let rows = map.display_row_count();
    let line_count = map.buffer_line_count();
    if line_height <= 0.0 || rows == 0 || line_count == 0 {
        return None;
    }
    // A display row (fractional) as a buffer line plus the share of that line above it.
    let line_at = |display_row: f64| {
        let row = (display_row.max(0.0).floor() as usize).min(rows - 1);
        let line = map.display_row_to_buffer_line(row);
        let range = map.buffer_line_to_display_row_range(line).unwrap_or(row..row + 1);
        let into = (display_row - range.start as f64) / range.len().max(1) as f64;
        line as f64 + into.clamp(0.0, 1.0)
    };
    let top = (-state.scroll_y_f64()).max(0.0);
    let max_scroll = (state.content_height_f64() - viewport).max(0.0);
    let first_line = line_at(top / line_height);
    let last_line = line_at((top + viewport) / line_height);
    Some(minimap::View {
        line_count,
        first_line,
        visible_lines: (last_line - first_line).max(0.0),
        scroll_fraction: if max_scroll > 0.0 { (top / max_scroll).clamp(0.0, 1.0) } else { 0.0 },
    })
}

/// Scrolls `state`'s editor as a minimap click or drag asks, without moving the cursor. Goes
/// through `set_scroll_y_f64`, which the editor clamps and applies at its next layout.
fn minimap_scroll(state: &mut EditorState, target: minimap::ScrollTarget, cx: &mut Context<EditorState>) -> Option<()> {
    let line_height = f64::from(state.line_height()?.as_f32());
    let viewport = f64::from(state.text_bounds()?.size.height.as_f32());
    let max_scroll = (state.content_height_f64() - viewport).max(0.0);
    let top = match target {
        minimap::ScrollTarget::Fraction(fraction) => fraction * max_scroll,
        minimap::ScrollTarget::Line(line) => {
            let map = state.display_map();
            let count = map.buffer_line_count();
            if count == 0 {
                return None;
            }
            let whole = (line.max(0.0).floor() as usize).min(count - 1);
            let range = map.buffer_line_to_display_row_range(whole).unwrap_or_else(|| {
                let row = map.buffer_line_to_display_row(whole);
                row..row + 1
            });
            let into = (line - whole as f64).clamp(0.0, 1.0);
            (range.start as f64 + into * range.len() as f64) * line_height
        }
    };
    state.set_scroll_y_f64(-top.clamp(0.0, max_scroll), cx);
    Some(())
}

impl Nanosub {
    /// `element` (an editor tab's editor) with the minimap at its right when the minimap is on;
    /// `element` itself when it is off or in distraction-free mode. The editor gets the width
    /// that is left, so its text, scrollbar and change ticks stay clear of the strip.
    fn with_minimap(&self, buffer: &Buffer, element: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        if !self.minimap_enabled || self.distraction_free || buffer.huge.is_some() {
            return element;
        }
        div()
            .flex()
            .size_full()
            .child(div().flex_1().min_w_0().h_full().relative().child(element))
            .child(self.minimap_strip(buffer, cx))
            .into_any_element()
    }

    /// The minimap strip of tab `buffer`: a canvas that draws, every frame, only the rows that
    /// fit (see `minimap.rs`), reading the editor's state after the editor's own layout.
    fn minimap_strip(&self, buffer: &Buffer, cx: &mut Context<Self>) -> AnyElement {
        let id = buffer.id;
        let state = buffer.editor.clone();
        let tab_size = buffer
            .detected_indent
            .filter(|_| buffer.settings.detect_indentation)
            .map_or(buffer.settings.tab_size, |(size, _)| size);
        let dragging = self.minimap_drag.filter(|drag| drag.buffer == id).is_some();
        let text_color = cx.theme().foreground.opacity(minimap::TEXT_OPACITY);
        let box_color = cx
            .theme()
            .foreground
            .opacity(if dragging { minimap::BOX_DRAG_OPACITY } else { minimap::BOX_OPACITY });
        let bounds_map = self.minimap_bounds.clone();
        let weak = cx.entity().downgrade();
        let painter = canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                bounds_map.borrow_mut().insert(id, bounds);
                let editor = state.read(cx);
                if let Some(view) = minimap_view(editor) {
                    let geometry = minimap::Geometry::new(view, bounds.size.height.as_f32());
                    let text = editor.text();
                    let columns = minimap::max_columns();
                    let mut runs = Vec::new();
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        for row in geometry.rows_to_draw() {
                            let line = geometry.line_of_row(row);
                            minimap::summarize_line(text.slice_line(line).chars(), tab_size, columns, &mut runs);
                            let y = bounds.origin.y + px(geometry.row_y(row));
                            for run in &runs {
                                if let Some((left, width)) = minimap::bar_span(*run) {
                                    let bar = Bounds::new(
                                        point(bounds.origin.x + px(left), y),
                                        size(px(width), px(minimap::BAR_HEIGHT)),
                                    );
                                    window.paint_quad(fill(bar, text_color).corner_radii(px(minimap::BAR_HEIGHT / 2.0)));
                                }
                            }
                        }
                        let frame = Bounds::new(
                            point(bounds.origin.x, bounds.origin.y + px(geometry.box_top)),
                            size(bounds.size.width, px(geometry.box_height)),
                        );
                        window.paint_quad(fill(frame, box_color));
                    });
                }
                if !dragging {
                    return;
                }
                // While the box is held, follow the mouse anywhere in the window (as the pane
                // dividers do), so a fast drag over the editor does not lose it.
                let this = weak.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    this.update(cx, |this, cx| {
                        if event.pressed_button == Some(MouseButton::Left) {
                            this.minimap_drag_to(event.position, cx);
                        } else {
                            this.minimap_drag = None;
                            cx.notify();
                        }
                    })
                    .ok();
                });
                let this = weak.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        this.update(cx, |this, cx| {
                            this.minimap_drag = None;
                            cx.notify();
                        })
                        .ok();
                    }
                });
            },
        )
        .size_full();
        div()
            .id(("minimap", id as usize))
            .flex_none()
            .w(px(minimap::WIDTH))
            .h_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.minimap_press(id, event.position, cx);
                }),
            )
            .child(painter)
            .into_any_element()
    }

    /// The minimap of tab `id` as it is now, and the top of its strip (window coordinates).
    /// None when it was not painted in the last frame or the editor has no layout yet.
    fn minimap_geometry(&self, id: u64, cx: &App) -> Option<(minimap::Geometry, f32)> {
        let bounds = *self.minimap_bounds.borrow().get(&id)?;
        let buffer = &self.buffers[self.index_of(id)?];
        if buffer.huge.is_some() {
            return None;
        }
        let view = minimap_view(buffer.editor.read(cx))?;
        Some((minimap::Geometry::new(view, bounds.size.height.as_f32()), bounds.origin.y.as_f32()))
    }

    fn minimap_scroll_to(&mut self, id: u64, target: minimap::ScrollTarget, cx: &mut Context<Self>) {
        if let Some(index) = self.index_of(id) {
            let editor = self.buffers[index].editor.clone();
            editor.update(cx, |state, cx| minimap_scroll(state, target, cx));
        }
    }

    /// A press in tab `id`'s minimap at `position` (window coordinates): inside the box it
    /// takes hold of the box; elsewhere it centres the line under the mouse in the editor, and
    /// a drag that follows moves the box from where it then is.
    fn minimap_press(&mut self, id: u64, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some((geometry, top)) = self.minimap_geometry(id, cx) else {
            return;
        };
        let y = position.y.as_f32() - top;
        let grab = if geometry.box_contains(y) {
            Some(geometry.grab_at(y))
        } else {
            self.minimap_scroll_to(id, geometry.click_target(y), cx);
            None
        };
        self.minimap_drag = Some(MinimapDrag { buffer: id, grab });
        cx.notify();
    }

    /// The mouse moved to `position` (window coordinates) while a minimap press is held.
    fn minimap_drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.minimap_drag else {
            return;
        };
        let Some((geometry, top)) = self.minimap_geometry(drag.buffer, cx) else {
            return;
        };
        let y = position.y.as_f32() - top;
        let grab = match drag.grab {
            Some(grab) => grab,
            None => {
                let grab = geometry.grab_at(y);
                self.minimap_drag = Some(MinimapDrag { grab: Some(grab), ..drag });
                grab
            }
        };
        self.minimap_scroll_to(drag.buffer, geometry.drag_target(y, grab), cx);
    }
}

impl Nanosub {
    /// `NANOSUB_SELFTEST_MINIMAP=1` with `NANOSUB_SELFTEST_FILES=<scratch file of about 1,000
    /// lines>`: turns the minimap on, then, through the methods the mouse handlers call, clicks
    /// a line in the strip, drags the box, checks the editor followed and the cursor did not
    /// move, turns the minimap off and checks the editor got its width back, and splits the
    /// window to check there is one strip per editor pane and none in an empty pane. Each step
    /// waits for a frame; a strip that was never painted (a locked screen) is reported as such.
    fn start_minimap_self_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let file = std::env::var("NANOSUB_SELFTEST_FILES")
            .unwrap_or_default()
            .split(':')
            .find(|path| !path.is_empty())
            .map(|path| std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path)));
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(step_pause()).await;
            let Some(file) = file else {
                println!("selftest minimap: NANOSUB_SELFTEST_FILES needs a scratch file");
                cx.update(|_, cx| cx.quit()).ok();
                return;
            };
            let failures = Rc::new(Cell::new(0usize));
            let unpainted = Rc::new(Cell::new(0usize));
            let check = {
                let failures = failures.clone();
                move |label: &str, ok: bool, detail: String| {
                    if !ok {
                        failures.set(failures.get() + 1);
                    }
                    println!("selftest minimap {} {label}: {detail}", if ok { "ok  " } else { "FAIL" });
                }
            };
            // The id of the file's tab, its strip and geometry, the editor's text bounds and view.
            type Probe = (u64, Option<Bounds<Pixels>>, Option<(minimap::Geometry, f32)>, Option<Bounds<Pixels>>, Option<minimap::View>, u32);
            let probe_file = file.clone();
            let probe = move |this: &Nanosub, cx: &App| -> Option<Probe> {
                let file = &probe_file;
                let buffer = this.buffers.iter().find(|buffer| buffer.path.as_deref() == Some(file.as_path()))?;
                let state = buffer.editor.read(cx);
                Some((
                    buffer.id,
                    this.minimap_bounds.borrow().get(&buffer.id).copied(),
                    this.minimap_geometry(buffer.id, cx),
                    state.text_bounds(),
                    minimap_view(state),
                    state.cursor_position().line,
                ))
            };
            type Step = Box<dyn FnMut(&mut Nanosub, &mut Window, &mut Context<Nanosub>)>;
            let mut steps: Vec<Step> = Vec::new();
            {
                let (check, file) = (check.clone(), file.clone());
                steps.push(Box::new(move |this, window, cx| {
                    check("off by default", !Settings::default().minimap, String::new());
                    this.open_paths(vec![file.clone()], window, cx);
                    if let Some(index) = this.buffers.iter().position(|buffer| buffer.path.is_none()) {
                        this.remove_buffer(index, window, cx);
                    }
                    check("no strip while it is off", this.minimap_bounds.borrow().is_empty(), format!("renders {}", this.renders));
                }));
            }
            let width_off = Rc::new(Cell::new(0.0f32));
            {
                let (probe, width_off) = (probe.clone(), width_off.clone());
                steps.push(Box::new(move |this, window, cx| {
                    if let Some((_, _, _, Some(text), _, _)) = probe(this, cx) {
                        width_off.set(text.size.width.as_f32());
                    }
                    this.run_palette_command(PaletteCommand::ToggleMinimap, window, cx);
                }));
            }
            let clicked = Rc::new(Cell::new(None::<f64>));
            {
                let (check, probe, unpainted, width_off, clicked) = (check.clone(), probe.clone(), unpainted.clone(), width_off.clone(), clicked.clone());
                steps.push(Box::new(move |this, _, cx| {
                    check("View: Toggle Minimap turns it on", this.minimap_enabled, String::new());
                    let Some((id, Some(strip), Some((geometry, top)), Some(text), Some(view), _)) = probe(this, cx) else {
                        unpainted.set(unpainted.get() + 1);
                        println!("selftest minimap NOT PAINTED: the strip or the editor was not laid out (renders {}); geometry checks skipped", this.renders);
                        return;
                    };
                    check(
                        "the strip is painted at the right of the editor",
                        (strip.size.width.as_f32() - minimap::WIDTH).abs() < 0.5 && text.right().as_f32() <= strip.left().as_f32() + 0.5,
                        format!("strip {strip:?}, text {text:?}"),
                    );
                    check(
                        "the editor gave up the strip's width",
                        width_off.get() > 0.0 && (width_off.get() - text.size.width.as_f32() - minimap::WIDTH).abs() < 1.0,
                        format!("text width {} with, {} without", text.size.width.as_f32(), width_off.get()),
                    );
                    check(
                        "the geometry matches the file",
                        view.line_count >= 1_000 && geometry.rows == view.line_count && view.first_line == 0.0 && geometry.box_top == 0.0,
                        format!("{view:?}, rows {}, box {}+{}", geometry.rows, geometry.box_top, geometry.box_height),
                    );
                    // Click row 300 while the strip is at the top: line 300 should end up in the middle.
                    let y = geometry.row_y(300) + minimap::ROW_HEIGHT / 2.0;
                    let line = geometry.line_at(y);
                    clicked.set(Some(line));
                    check("the click maps to line 300", line.floor() == 300.0, format!("line {line}"));
                    this.minimap_press(id, point(strip.left() + px(10.0), px(top + y)), cx);
                    check(
                        "a click outside the box holds the strip, with no grab point yet",
                        this.minimap_drag == Some(MinimapDrag { buffer: id, grab: None }),
                        format!("{:?}", this.minimap_drag),
                    );
                }));
            }
            let grab_y = Rc::new(Cell::new(None::<(f32, f32)>));
            {
                let (check, probe, clicked, grab_y) = (check.clone(), probe.clone(), clicked.clone(), grab_y.clone());
                steps.push(Box::new(move |this, _, cx| {
                    let (Some(line), Some((id, Some(strip), Some((geometry, top)), _, Some(view), cursor))) = (clicked.get(), probe(this, cx)) else {
                        return;
                    };
                    let middle = view.first_line + view.visible_lines / 2.0;
                    check("the clicked line is in the middle of the editor", (middle - line).abs() <= 1.5, format!("{view:?}"));
                    check("the cursor did not move", cursor == 0, format!("cursor line {cursor}"));
                    // Press in the middle of the box and drag it 120 px down, in one step: between
                    // steps gpui sends mouse moves with no button down, which end a press (as a
                    // real release would).
                    let start = geometry.box_top + geometry.box_height / 2.0;
                    this.minimap_press(id, point(strip.left() + px(10.0), px(top + start)), cx);
                    let grab = this.minimap_drag.filter(|drag| drag.buffer == id).and_then(|drag| drag.grab).unwrap_or(f32::NAN);
                    check("a press inside the box takes hold of it", (grab - geometry.box_height / 2.0).abs() < 0.5, format!("grab {grab}"));
                    let target = start + 120.0;
                    this.minimap_drag_to(point(strip.left() + px(10.0), px(top + target)), cx);
                    grab_y.set(Some((grab, target)));
                }));
            }
            {
                let (check, probe, grab_y) = (check.clone(), probe.clone(), grab_y.clone());
                steps.push(Box::new(move |this, _, cx| {
                    let (Some((grab, target)), Some((_, _, Some((geometry, _)), _, Some(view), cursor))) = (grab_y.get(), probe(this, cx)) else {
                        return;
                    };
                    check(
                        "the box followed the drag",
                        (geometry.box_top - (target - grab)).abs() < 1.0,
                        format!("box top {}, wanted {}, {view:?}", geometry.box_top, target - grab),
                    );
                    check("the drag did not move the cursor either", cursor == 0, format!("cursor line {cursor}"));
                    this.minimap_drag = None;
                }));
            }
            {
                let (check, probe) = (check.clone(), probe.clone());
                steps.push(Box::new(move |this, window, cx| {
                    // Typing at the top of the file shows in the strip at once: nothing is cached.
                    if let Some((id, ..)) = probe(this, cx)
                        && let Some(index) = this.index_of(id)
                    {
                        let editor = this.buffers[index].editor.clone();
                        editor.update(cx, |editor, cx| {
                            editor.set_cursor_position(CursorPosition::new(0, 0), window, cx);
                            editor.insert("minimap_marker_word ", window, cx);
                        });
                        let mut runs = Vec::new();
                        minimap::summarize_line(editor.read(cx).text().slice_line(0).chars(), 4, minimap::max_columns(), &mut runs);
                        check("an edit is seen by the next frame's bars", runs.first().is_some_and(|run| run.start == 0 && run.len == 19), format!("{runs:?}"));
                    }
                    this.run_palette_command(PaletteCommand::ToggleMinimap, window, cx);
                }));
            }
            {
                let (check, probe, width_off, unpainted) = (check.clone(), probe.clone(), width_off.clone(), unpainted.clone());
                steps.push(Box::new(move |this, window, cx| {
                    check("toggled off", !this.minimap_enabled, String::new());
                    match probe(this, cx) {
                        Some((_, strip, _, Some(text), _, _)) if this.renders > 0 => check(
                            "off again: no strip, and the editor has its full width back",
                            strip.is_none() && (text.size.width.as_f32() - width_off.get()).abs() < 1.0,
                            format!("strip {strip:?}, text width {}", text.size.width.as_f32()),
                        ),
                        _ => unpainted.set(unpainted.get() + 1),
                    }
                    this.run_palette_command(PaletteCommand::ToggleMinimap, window, cx);
                    this.run_palette_command(PaletteCommand::SetLayout(layout::Layout::Columns(3)), window, cx);
                    // Group 2 gets a new tab; group 3 stays empty.
                    this.run_palette_command(PaletteCommand::FocusGroup(1), window, cx);
                    this.new_file(&NewFile, window, cx);
                }));
            }
            {
                let (check, unpainted) = (check.clone(), unpainted.clone());
                steps.push(Box::new(move |this, window, cx| {
                    let strips: Vec<Bounds<Pixels>> = this.minimap_bounds.borrow().values().copied().collect();
                    if strips.is_empty() {
                        unpainted.set(unpainted.get() + 1);
                        println!("selftest minimap NOT PAINTED: no strip in the split window (renders {})", this.renders);
                        return;
                    }
                    let panes = this.pane_bounds.get();
                    check(
                        "three columns, two tabs: two strips, none in the empty pane, each inside the panes",
                        strips.len() == 2
                            && strips.iter().all(|strip| (strip.size.width.as_f32() - minimap::WIDTH).abs() < 0.5)
                            && strips.iter().all(|strip| strip.right().as_f32() <= panes.right().as_f32() + 0.5 && strip.left().as_f32() >= panes.left().as_f32()),
                        format!("{strips:?} in {panes:?}"),
                    );
                    // The strips sit at the right edge of the first two columns.
                    let mut rights: Vec<f32> = strips.iter().map(|strip| strip.right().as_f32() - panes.left().as_f32()).collect();
                    rights.sort_by(f32::total_cmp);
                    let third = panes.size.width.as_f32() / 3.0;
                    check(
                        "each strip ends at its pane's right edge",
                        rights.len() == 2 && (rights[0] - third).abs() < 2.0 && (rights[1] - 2.0 * third).abs() < 2.0,
                        format!("right edges {rights:?}, pane width {third}"),
                    );
                    this.toggle_distraction_free(&ToggleDistractionFree, window, cx);
                }));
            }
            {
                let (check, unpainted) = (check.clone(), unpainted.clone());
                steps.push(Box::new(move |this, window, cx| {
                    if this.renders == 0 {
                        unpainted.set(unpainted.get() + 1);
                    }
                    check(
                        "distraction-free mode shows no strip",
                        this.distraction_free && this.minimap_bounds.borrow().is_empty(),
                        format!("strips {:?}", this.minimap_bounds.borrow().keys().collect::<Vec<_>>()),
                    );
                    this.toggle_distraction_free(&ToggleDistractionFree, window, cx);
                    // A file of at least 1 MB now opens in the read-only viewer, in group 2.
                    let big = std::env::var("NANOSUB_SELFTEST_FILES").unwrap_or_default().split(':').filter(|path| !path.is_empty()).nth(1).map(PathBuf::from);
                    match big {
                        Some(big) => {
                            this.settings.large_file_threshold_mb = 1;
                            this.open_paths(vec![big], window, cx);
                        }
                        None => println!("selftest minimap: no second (large) file in NANOSUB_SELFTEST_FILES; viewer step skipped"),
                    }
                }));
            }
            {
                let (check, unpainted) = (check.clone(), unpainted.clone());
                steps.push(Box::new(move |this, _, _| {
                    let Some(viewer) = this.buffers.iter().find(|buffer| buffer.huge.is_some()).map(|buffer| buffer.id) else {
                        return;
                    };
                    let strips: Vec<u64> = this.minimap_bounds.borrow().keys().copied().collect();
                    if strips.is_empty() {
                        unpainted.set(unpainted.get() + 1);
                        println!("selftest minimap NOT PAINTED: no strip after opening the viewer (renders {})", this.renders);
                        return;
                    }
                    check(
                        "a large-file viewer tab has no strip; the editor pane beside it keeps its own",
                        !strips.contains(&viewer) && strips.len() == 1 && this.groups.groups()[1].active == Some(viewer),
                        format!("strips {strips:?}, viewer tab {viewer}"),
                    );
                }));
            }
            for mut step in steps {
                this.update_in(cx, |this, window, cx| step(this, window, cx)).ok();
                cx.background_executor().timer(step_pause()).await;
            }
            println!("selftest minimap: {} failure(s), {} step(s) not painted", failures.get(), unpainted.get());
            cx.update(|_, cx| cx.quit()).ok();
        })
        .detach();
    }
}

impl Nanosub {
    /// `NANOSUB_SELFTEST_THEMES=1` with `NANOSUB_SETTINGS_FILE=<scratch file>` (required, as the
    /// commands rewrite it): runs Preferences: Select Theme for every choice, Select Font and
    /// the font-size commands through the same path as the palette, and checks the settings
    /// file, the loaded settings and the active theme after each step.
    fn start_themes_self_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(step_pause()).await;
            if std::env::var_os("NANOSUB_SETTINGS_FILE").is_none() {
                println!("selftest themes: set NANOSUB_SETTINGS_FILE to a scratch file first");
                cx.update(|_, cx| cx.quit()).ok();
                return;
            }
            let failures = Rc::new(Cell::new(0usize));
            let check = {
                let failures = failures.clone();
                move |label: &str, ok: bool, detail: String| {
                    if !ok {
                        failures.set(failures.get() + 1);
                    }
                    println!("selftest themes {} {label}: {detail}", if ok { "ok  " } else { "FAIL" });
                }
            };
            let on_disk = |key: &str| -> serde_json::Value {
                settings_path()
                    .and_then(|path| std::fs::read_to_string(path).ok())
                    .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                    .map(|value| value[key].clone())
                    .unwrap_or(serde_json::Value::Null)
            };
            let pick = |mode: PaletteMode, label: String| -> Box<dyn FnMut(&mut Nanosub, &mut Window, &mut Context<Nanosub>)> {
                Box::new(move |this, window, cx| {
                    this.open_palette(mode, window, cx);
                    if let Some(palette) = this.palette.as_mut() {
                        palette.selected = palette
                            .matches
                            .iter()
                            .position(|index| palette.items[*index].label == label)
                            .unwrap_or(usize::MAX);
                    }
                    this.accept_palette(window, cx);
                })
            };
            type Step = Box<dyn FnMut(&mut Nanosub, &mut Window, &mut Context<Nanosub>)>;
            let mut steps: Vec<Step> = Vec::new();
            {
                let check = check.clone();
                steps.push(Box::new(move |this, window, cx| {
                    this.open_palette(PaletteMode::Themes, window, cx);
                    let labels: Vec<String> = this.palette.as_ref().map(|palette| palette.items.iter().map(|item| item.label.clone()).collect()).unwrap_or_default();
                    check("the theme list has every choice", labels.len() == THEME_CHOICES.len(), format!("{labels:?}"));
                    this.close_palette(window, cx);
                }));
            }
            let mut expect_theme = |label: &str, value: &'static str, name: &'static str, dark: Option<bool>| {
                steps.push(pick(PaletteMode::Themes, label.to_owned()));
                let check = check.clone();
                steps.push(Box::new(move |this, window, cx| {
                    let theme = cx.theme();
                    let dark_now = theme.is_dark();
                    let wanted_dark = dark.unwrap_or(ThemeMode::from(window.appearance()).is_dark());
                    check(
                        &format!("theme {value}"),
                        on_disk("theme") == value
                            && this.settings.theme == value
                            && (name.is_empty() || theme.theme_name().as_ref() == name)
                            && dark_now == wanted_dark
                            && this.applied_theme == (theme.theme_name().clone(), dark_now),
                        format!("file {}, active {:?}, dark {dark_now}, background {:?}", on_disk("theme"), theme.theme_name(), theme.background),
                    );
                }));
            };
            expect_theme("Dark", "dark", "", Some(true));
            expect_theme("Foxberry (light)", "foxberry", "Foxberry", Some(false));
            expect_theme("Foxberry Contrast (light)", "foxberry-contrast", "Foxberry Contrast", Some(false));
            expect_theme("Light", "light", "", Some(false));
            expect_theme("System (follow the macOS appearance)", "system", "", None);
            {
                let check = check.clone();
                steps.push(Box::new(move |this, window, cx| {
                    // Back to Foxberry, to see the colours it brings.
                    this.write_setting("theme", serde_json::json!("foxberry"), window, cx);
                    let background = cx.theme().background;
                    let wanted: Hsla = Rgba::try_from("#EFF2F6").map(Into::into).unwrap_or_default();
                    check(
                        "Foxberry's editor background is applied",
                        (background.l - wanted.l).abs() < 0.01 && (background.h - wanted.h).abs() < 0.01,
                        format!("{background:?}"),
                    );
                    let families = this.font_families(cx).to_vec();
                    let mono = families.iter().filter(|(_, mono)| *mono).count();
                    check(
                        "the font list puts monospaced families first and knows Menlo",
                        mono > 0
                            && families.iter().take(mono).all(|(_, mono)| *mono)
                            && families.iter().any(|(name, mono)| name == "Menlo" && *mono)
                            && families.iter().any(|(name, mono)| name == "Helvetica" && !*mono),
                        format!("{} families, {mono} monospaced", families.len()),
                    );
                }));
            }
            steps.push(pick(PaletteMode::Fonts, "Menlo".to_owned()));
            {
                let check = check.clone();
                steps.push(Box::new(move |this, window, cx| {
                    check(
                        "Select Font writes and applies the family",
                        on_disk("font_family") == "Menlo"
                            && this.settings.font_family.as_deref() == Some("Menlo")
                            && this.buffers.iter().all(|buffer| buffer.settings.font_family.as_deref() == Some("Menlo")),
                        format!("file {}", on_disk("font_family")),
                    );
                    let base = cx.theme().mono_font_size.as_f32();
                    this.run_palette_command(PaletteCommand::IncreaseFontSize, window, cx);
                    this.run_palette_command(PaletteCommand::IncreaseFontSize, window, cx);
                    let up = this.settings.font_size;
                    this.run_palette_command(PaletteCommand::DecreaseFontSize, window, cx);
                    let down = this.settings.font_size;
                    check(
                        "Increase and Decrease Font Size step from the theme size",
                        up == Some(base + 2.0) && down == Some(base + 1.0) && on_disk("font_size").as_f64() == Some(f64::from(base + 1.0)),
                        format!("theme size {base}, up {up:?}, down {down:?}, file {}", on_disk("font_size")),
                    );
                    this.run_palette_command(PaletteCommand::ResetFontSize, window, cx);
                    check(
                        "Reset Font Size writes null",
                        this.settings.font_size.is_none() && on_disk("font_size").is_null() && on_disk("theme") == "foxberry",
                        format!("file {}", on_disk("font_size")),
                    );
                    let keys = settings_path()
                        .and_then(|path| std::fs::read_to_string(path).ok())
                        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                        .and_then(|value| value.as_object().map(|object| object.keys().cloned().collect::<Vec<_>>()))
                        .unwrap_or_default();
                    check("the file keeps its other keys in order", keys.first().map(String::as_str) == Some("font_size") && keys.len() >= 20, format!("{keys:?}"));
                    this.run_palette_command(PaletteCommand::SelectFont, window, cx);
                    let first = this.palette.as_ref().and_then(|palette| palette.items.first()).map(|item| (item.label.clone(), item.hint.clone()));
                    check("the font list starts with the default", first.as_ref().is_some_and(|(label, _)| label.starts_with("Default (")), format!("{first:?}"));
                    this.close_palette(window, cx);
                }));
            }
            for mut step in steps {
                this.update_in(cx, |this, window, cx| step(this, window, cx)).ok();
                cx.background_executor().timer(step_pause()).await;
            }
            println!("selftest themes: {} failure(s)", failures.get());
            cx.update(|_, cx| cx.quit()).ok();
        })
        .detach();
    }
}

impl Render for Nanosub {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        self.minimap_bounds.borrow_mut().clear();
        if let Some(bench) = &mut self.bench {
            let now = Instant::now();
            if let Some(last_frame) = bench.last_frame {
                bench
                    .frame_milliseconds
                    .push(now.duration_since(last_frame).as_secs_f64() * 1000.0);
            }
            bench.last_frame = Some(now);
            if bench.frame_milliseconds.len() >= BENCH_FRAMES {
                bench.report();
                if self.active_is_huge() {
                    println!("after the scroll bench: {}", memory_report());
                }
                cx.quit();
            } else if let Some(buffer) = self.active_buffer() {
                if let Some(view) = buffer.huge.clone() {
                    view.update(cx, |view, cx| view.bench_scroll(BENCH_SCROLL_PIXELS as f32, cx));
                } else {
                    buffer
                        .editor
                        .update(cx, |editor, cx| editor.scroll_by_y_f64(-BENCH_SCROLL_PIXELS, cx));
                }
                window.request_animation_frame();
            }
        }

        let active_is_huge = self.active_is_huge();
        let active_editor = self.active_buffer().map(|buffer| buffer.editor.clone());
        if let Some(type_bench) = &mut self.type_bench {
            let now = Instant::now();
            if active_is_huge {
                println!("type bench: not available in the read-only large-file viewer");
                cx.quit();
            } else if now < type_bench.start_at {
                window.request_animation_frame();
            } else if let Some(editor) = active_editor {
                if let Some(last) = type_bench.last_frame {
                    type_bench.frame_ms.push(now.duration_since(last).as_secs_f64() * 1000.0);
                }
                type_bench.last_frame = Some(now);
                if !type_bench.jumped {
                    type_bench.jumped = true;
                    let line = type_bench.line.saturating_sub(1);
                    editor.update(cx, |editor, cx| {
                        editor.set_cursor_position(CursorPosition::new(line, 0), window, cx)
                    });
                } else {
                    let started = Instant::now();
                    editor.update(cx, |editor, cx| editor.insert("x", window, cx));
                    type_bench.insert_ms.push(started.elapsed().as_secs_f64() * 1000.0);
                    type_bench.typed += 1;
                }
                if type_bench.typed >= 300 {
                    type_bench.report();
                    cx.quit();
                } else {
                    window.request_animation_frame();
                }
            }
        }

        if self.vi_enabled {
            let ids: Vec<u64> = self.buffers.iter().filter(|buffer| buffer.huge.is_none()).map(|buffer| buffer.id).collect();
            self.vi_states.retain(|id, _| ids.contains(id));
            for id in ids {
                self.vi_states.entry(id).or_default();
            }
        }
        let distraction_free = self.distraction_free;
        let this = cx.entity();
        let multi = self.groups.groups().len() > 1;
        let focused_group = self.groups.focused();
        let editor = Some(self.group_editor(focused_group, cx).unwrap_or_else(|| self.empty_pane(focused_group, cx)));
        let tab_bar = (!multi).then(|| self.group_tab_bar(0, cx));
        let panes = multi.then(|| {
            let cells = self.groups.cells();
            let panes: Vec<AnyElement> = cells
                .into_iter()
                .filter(|cell| cell.group < self.groups.groups().len())
                .map(|cell| {
                    let group = cell.group;
                    let content = self.group_editor(group, cx).unwrap_or_else(|| self.empty_pane(group, cx));
                    let marker = if group == focused_group { cx.theme().accent } else { cx.theme().tab_bar };
                    div()
                        .absolute()
                        .left(relative(cell.x))
                        .top(relative(cell.y))
                        .w(relative(cell.w))
                        .h(relative(cell.h))
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .border_color(cx.theme().border)
                        .when(cell.x > 0.0, |pane| pane.border_l_1())
                        .when(cell.y > 0.0, |pane| pane.border_t_1())
                        // A click anywhere in a pane (tab, editor, empty space) focuses its group
                        // first, so commands act on the tab the user is looking at.
                        .capture_any_mouse_down(cx.listener(move |this, _, window, cx| {
                            if this.groups.focused() != group && this.groups.focus_group(group) {
                                this.refocus(window, cx);
                            }
                        }))
                        .child(div().h(px(2.0)).flex_none().bg(marker))
                        .child(self.group_tab_bar(group, cx))
                        .child(div().flex_1().min_h_0().child(content))
                        .into_any_element()
                })
                .collect();
            div().flex_1().min_w_0().h_full().relative().children(panes).children(self.pane_dividers(cx))
        });

        let status_bar = self.active_buffer().map(|buffer| {
            if let Some(view) = &buffer.huge {
                let view = view.read(cx);
                let left = match &self.branch {
                    Some(branch) => format!("{}    {branch}", view.status()),
                    None => view.status(),
                };
                let left = match self.current_notice() {
                    Some(notice) => format!("{left}    {notice}"),
                    None => left,
                };
                return div()
                    .flex()
                    .flex_none()
                    .justify_between()
                    .px(px(10.0))
                    .h(px(22.0))
                    .items_center()
                    .text_size(px(12.0))
                    .text_color(cx.theme().muted_foreground)
                    .bg(cx.theme().tab_bar)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(left)
                    .child(format!("{}    Read-only", view.encoding_label()));
            }
            let state = buffer.editor.read(cx);
            let position = state.cursor_position();
            let selected = state.selected_text().len_chars();
            let left = if selected > 0 {
                format!("Line {}, Column {} ({selected} selected)", position.line + 1, position.character + 1)
            } else {
                format!("Line {}, Column {}", position.line + 1, position.character + 1)
            };
            let left = match &self.branch {
                Some(branch) => format!("{left}    {branch}"),
                None => left,
            };
            let left = if buffer.following { format!("{left}    Monitoring (tail -f), read-only") } else { left };
            let left = match self.vi_states.get(&buffer.id).filter(|_| self.vi_enabled) {
                Some(vi) => format!("{}    {left}", vi.engine.status()),
                None => left,
            };
            let left = match self.current_notice() {
                Some(notice) => format!("{left}    {notice}"),
                None => left,
            };
            let language = state.language_name();
            let right = format!(
                "{}    {}    {}",
                buffer.line_ending,
                buffer.encoding.label(),
                language_display_name(&language)
            );
            div()
                .flex()
                .flex_none()
                .justify_between()
                .px(px(10.0))
                .h(px(22.0))
                .items_center()
                .text_size(px(12.0))
                .text_color(cx.theme().muted_foreground)
                .bg(cx.theme().tab_bar)
                .border_t_1()
                .border_color(cx.theme().border)
                .child(left)
                .child(right)
        });

        let build_panel = self.build.as_ref().filter(|_| !distraction_free).map(|build| {
            let rows = build.lines.iter().enumerate().map(|(index, (line, location))| {
                let this = this.clone();
                let is_current = build.current_error.is_some_and(|at| build.errors[at] == index);
                let row = div()
                    .id(("build-line", index))
                    .px(px(10.0))
                    .whitespace_nowrap()
                    .when(is_current, |row| row.bg(cx.theme().border))
                    .child(if line.is_empty() { " ".to_owned() } else { line.clone() });
                match location.clone() {
                    Some(location) => row
                        .text_color(for_mode(hsla(0.58, 0.8, 0.4, 1.0), cx.theme().is_dark()))
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
                            let location = location.clone();
                            this.update(cx, |this, cx| {
                                if let Some(build) = this.build.as_mut() {
                                    build.current_error = build.errors.iter().position(|at| *at == index);
                                }
                                this.open_requests(
                                    vec![OpenRequest {
                                        path: location.file,
                                        line: Some(location.line),
                                        column: location.column,
                                    }],
                                    window,
                                    cx,
                                );
                            });
                        }),
                    None => row,
                }
            });
            div()
                .flex()
                .flex_col()
                .flex_none()
                .h(px(220.0))
                .border_t_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().background)
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .justify_between()
                        .items_center()
                        .h(px(24.0))
                        .px(px(10.0))
                        .bg(cx.theme().tab_bar)
                        .text_size(px(12.0))
                        .text_color(cx.theme().muted_foreground)
                        .child(build.title.clone())
                        .child(
                            div()
                                .flex()
                                .gap(px(12.0))
                                .child(build.status.clone())
                                .child(
                                    div()
                                        .id("close-build")
                                        .cursor_pointer()
                                        .child("\u{00d7}")
                                        .on_click({
                                            let this = this.clone();
                                            move |_, _, cx| {
                                                this.update(cx, |this, cx| {
                                                    if let Some(running) = this.build.as_ref().and_then(|build| build.running.as_ref()) {
                                                        running.cancel();
                                                    }
                                                    this.build = None;
                                                    cx.notify();
                                                });
                                            }
                                        }),
                                ),
                        ),
                )
                .child(
                    div()
                        .id("build-output")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&build.scroll)
                        .text_size(px(12.0))
                        .font_family(cx.theme().mono_font_family.clone())
                        .children(rows),
                )
        });

        let goto_overlay = self.goto.as_ref().map(|goto| {
            div()
                .absolute()
                .top(px(34.0))
                .right(px(12.0))
                .w(px(280.0))
                .p(px(6.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().background)
                .shadow_md()
                .key_context("Prompt")
                .on_action(cx.listener(Self::prompt_cancel))
                .when_some(goto.title.clone(), |prompt, title| {
                    prompt
                        .w(px(420.0))
                        .child(div().px(px(2.0)).pb(px(4.0)).text_size(px(11.5)).text_color(cx.theme().muted_foreground).overflow_hidden().text_ellipsis().whitespace_nowrap().child(title))
                })
                .child(Input::new(&goto.input))
        });

        let sidebar_panel = self.render_sidebar_panel(cx);

        let on_right = self.settings.sidebar_on_right;
        let sidebar_panel = sidebar_panel.map(|panel| {
            if on_right {
                panel.border_r_0().border_l_1()
            } else {
                panel
            }
        });
        // A thin strip on the edge facing the editor: drag it to change the width.
        let handle = || {
            div()
                .id("sidebar-handle")
                .w(px(5.0))
                .h_full()
                .flex_none()
                .cursor_col_resize()
                .hover(|style| style.bg(cx.theme().border))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.sidebar_resizing = true;
                        cx.stop_propagation();
                    }),
                )
        };
        let (sidebar_left, sidebar_right) = if on_right {
            (
                None,
                sidebar_panel.map(|panel| div().flex().h_full().flex_none().child(handle()).child(panel)),
            )
        } else {
            (
                sidebar_panel.map(|panel| div().flex().h_full().flex_none().child(panel).child(handle())),
                None,
            )
        };

        let palette_overlay = self.palette.as_ref().map(|palette| {
            let first = palette
                .selected
                .saturating_sub(PALETTE_ROWS - 1);
            let rows = palette
                .matches
                .iter()
                .enumerate()
                .skip(first)
                .take(PALETTE_ROWS)
                .map(|(row, index)| {
                    let item = &palette.items[*index];
                    let selected = row == palette.selected;
                    div()
                        .flex()
                        .justify_between()
                        .px(px(10.0))
                        .h(px(24.0))
                        .items_center()
                        .when(selected, |row| row.bg(cx.theme().accent).text_color(cx.theme().accent_foreground))
                        .child(item.label.clone())
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(cx.theme().muted_foreground)
                                .child(item.hint.clone()),
                        )
                });
            let empty = palette.matches.is_empty().then(|| {
                div()
                    .px(px(10.0))
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .text_color(cx.theme().muted_foreground)
                    .child("No matches")
            });
            div()
                .absolute()
                .top(px(40.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("palette")
                        .key_context("Prompt")
                        .on_action(cx.listener(Self::prompt_up))
                        .on_action(cx.listener(Self::prompt_down))
                        .on_action(cx.listener(Self::prompt_cancel))
                        .w(px(560.0))
                        .py(px(6.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().background)
                        .shadow_lg()
                        .text_size(px(13.0))
                        .child(div().px(px(6.0)).pb(px(6.0)).child(Input::new(&palette.input)))
                        .children(rows)
                        .children(empty),
                )
        });

        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if event.pressed_button != Some(MouseButton::Left) {
                    // Also ends a divider drag whose panes stopped being drawn mid-drag (a
                    // layout change or distraction-free mode), so no listener saw the release.
                    if this.pane_drag.take().is_some() {
                        cx.notify();
                    }
                    if this.minimap_drag.take().is_some() {
                        cx.notify();
                    }
                }
                if !this.sidebar_resizing || event.pressed_button != Some(MouseButton::Left) {
                    this.sidebar_resizing = false;
                    return;
                }
                let window_width: f32 = window.bounds().size.width.into();
                let x: f32 = event.position.x.into();
                let width = if this.settings.sidebar_on_right { window_width - x } else { x };
                this.sidebar_width = width.clamp(120.0, 640.0);
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.sidebar_resizing = false;
                    if this.pane_drag.take().is_some() {
                        cx.notify();
                    }
                    if this.minimap_drag.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::save_as))
            .on_action(cx.listener(Self::open))
            .on_action(cx.listener(Self::new_file))
            .on_action(cx.listener(Self::close_tab))
            .on_action(cx.listener(Self::next_tab))
            .on_action(cx.listener(Self::previous_tab))
            .on_action(cx.listener(Self::move_tab_left))
            .on_action(cx.listener(Self::move_tab_right))
            .on_action(cx.listener(Self::goto_line))
            .on_action(cx.listener(Self::goto_anything))
            .on_action(cx.listener(Self::command_palette))
            .on_action(cx.listener(Self::find_in_project))
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(Self::open_settings))
            .on_action(cx.listener(Self::open_settings_file))
            .on_action(cx.listener(Self::close_settings))
            .on_action(cx.listener(Self::open_key_bindings))
            .on_action(cx.listener(Self::open_snippets))
            .on_action(cx.listener(Self::expand_snippet))
            .on_action(cx.listener(|this, action: &RunCommand, window, cx| {
                if let Some((_, _, command)) = COMMANDS.get(action.index) {
                    this.run_palette_command(*command, window, cx);
                } else if let Some(plugin) = action.index.checked_sub(COMMANDS.len()).filter(|index| *index < this.plugin_commands.len()) {
                    this.run_palette_command(PaletteCommand::Plugin(plugin), window, cx);
                }
            }))
            .on_action(cx.listener(Self::replace_in_project))
            .on_action(cx.listener(Self::reopen_closed_tab))
            .on_action(cx.listener(Self::toggle_distraction_free))
            .on_action(cx.listener(Self::goto_symbol))
            .on_action(cx.listener(|this, _: &ToggleComment, window, cx| this.run_palette_command(PaletteCommand::ToggleComment, window, cx)))
            .on_action(cx.listener(|this, _: &ColumnEditor, window, cx| this.run_palette_command(PaletteCommand::ColumnEditor, window, cx)))
            .on_action(cx.listener(|this, _: &ToggleMonitoring, window, cx| this.run_palette_command(PaletteCommand::ToggleMonitoring, window, cx)))
            .on_action(cx.listener(|this, _: &ToggleBlockComment, window, cx| this.run_palette_command(PaletteCommand::ToggleBlockComment, window, cx)))
            .on_action(cx.listener(|this, _: &DuplicateLine, window, cx| this.run_palette_command(PaletteCommand::DuplicateLine, window, cx)))
            .on_action(cx.listener(|this, _: &DeleteLine, window, cx| this.run_palette_command(PaletteCommand::DeleteLine, window, cx)))
            .on_action(cx.listener(|this, _: &SwapLineUp, window, cx| this.run_palette_command(PaletteCommand::SwapLineUp, window, cx)))
            .on_action(cx.listener(|this, _: &SwapLineDown, window, cx| this.run_palette_command(PaletteCommand::SwapLineDown, window, cx)))
            .on_action(cx.listener(|this, _: &JoinLines, window, cx| this.run_palette_command(PaletteCommand::JoinLines, window, cx)))
            .on_action(cx.listener(|this, _: &SortLines, window, cx| this.run_palette_command(PaletteCommand::SortLines, window, cx)))
            .on_action(cx.listener(|this, _: &SortLinesCaseSensitive, window, cx| this.run_palette_command(PaletteCommand::SortLinesCaseSensitive, window, cx)))
            .on_action(cx.listener(|this, _: &ReverseLines, window, cx| this.run_palette_command(PaletteCommand::ReverseLines, window, cx)))
            .on_action(cx.listener(|this, _: &UniqueLines, window, cx| this.run_palette_command(PaletteCommand::UniqueLines, window, cx)))
            .on_action(cx.listener(|this, _: &RemoveEmptyLines, window, cx| this.run_palette_command(PaletteCommand::RemoveEmptyLines, window, cx)))
            .on_action(cx.listener(|this, _: &UpperCase, window, cx| this.run_palette_command(PaletteCommand::UpperCase, window, cx)))
            .on_action(cx.listener(|this, _: &LowerCase, window, cx| this.run_palette_command(PaletteCommand::LowerCase, window, cx)))
            .on_action(cx.listener(|this, _: &TitleCase, window, cx| this.run_palette_command(PaletteCommand::TitleCase, window, cx)))
            .on_action(cx.listener(|this, _: &SwapCase, window, cx| this.run_palette_command(PaletteCommand::SwapCase, window, cx)))
            .on_action(cx.listener(|this, _: &JumpToMatchingBracket, window, cx| this.run_palette_command(PaletteCommand::JumpToMatchingBracket, window, cx)))
            .on_action(cx.listener(|this, _: &ExpandSelectionToBrackets, window, cx| this.run_palette_command(PaletteCommand::ExpandSelectionToBrackets, window, cx)))
            .on_action(cx.listener(|this, _: &ExpandSelectionToLine, window, cx| this.run_palette_command(PaletteCommand::ExpandSelectionToLine, window, cx)))
            .on_action(cx.listener(|this, _: &ExpandSelectionToIndentation, window, cx| this.run_palette_command(PaletteCommand::ExpandSelectionToIndentation, window, cx)))
            .on_action(cx.listener(|this, _: &UseSelectionForFind, window, cx| this.run_palette_command(PaletteCommand::UseSelectionForFind, window, cx)))
            .on_action(cx.listener(|this, _: &FindNext, window, cx| this.run_palette_command(PaletteCommand::FindNext, window, cx)))
            .on_action(cx.listener(|this, _: &FindPrevious, window, cx| this.run_palette_command(PaletteCommand::FindPrevious, window, cx)))
            .on_action(cx.listener(|this, _: &IncrementalFind, window, cx| this.run_palette_command(PaletteCommand::IncrementalFind, window, cx)))
            .on_action(cx.listener(|this, _: &SetSyntax, window, cx| this.run_palette_command(PaletteCommand::SetSyntax, window, cx)))
            .on_action(cx.listener(|this, _: &SaveAll, window, cx| this.run_palette_command(PaletteCommand::SaveAll, window, cx)))
            .on_action(cx.listener(|this, _: &CloseOtherTabs, window, cx| this.run_palette_command(PaletteCommand::CloseOtherTabs, window, cx)))
            .on_action(cx.listener(|this, _: &CloseTabsToRight, window, cx| this.run_palette_command(PaletteCommand::CloseTabsToRight, window, cx)))
            .on_action(cx.listener(|this, _: &CloseAll, window, cx| this.run_palette_command(PaletteCommand::CloseAll, window, cx)))
            .on_action(cx.listener(|this, _: &OpenRecent, window, cx| this.run_palette_command(PaletteCommand::OpenRecent, window, cx)))
            .on_action(cx.listener(|this, _: &ClearRecent, window, cx| this.run_palette_command(PaletteCommand::ClearRecent, window, cx)))
            .on_action(cx.listener(|this, _: &FindInOpenFiles, window, cx| this.run_palette_command(PaletteCommand::FindInOpenFiles, window, cx)))
            .on_action(cx.listener(|this, _: &ReplaceInOpenFiles, window, cx| this.run_palette_command(PaletteCommand::ReplaceInOpenFiles, window, cx)))
            .on_action(cx.listener(|this, _: &RenameFile, window, cx| this.run_palette_command(PaletteCommand::RenameFile, window, cx)))
            .on_action(cx.listener(|this, _: &RevealInSidebar, window, cx| this.run_palette_command(PaletteCommand::RevealInSidebar, window, cx)))
            .on_action(cx.listener(|this, _: &RevealInFinder, window, cx| this.run_palette_command(PaletteCommand::RevealInFinder, window, cx)))
            .on_action(cx.listener(|this, _: &CopyFilePath, window, cx| this.run_palette_command(PaletteCommand::CopyFilePath, window, cx)))
            .on_action(cx.listener(|this, _: &CopyRelativePath, window, cx| this.run_palette_command(PaletteCommand::CopyRelativePath, window, cx)))
            .on_action(cx.listener(Self::quick_add_next))
            .on_action(cx.listener(Self::quick_skip_next))
            .on_action(cx.listener(Self::undo_selection))
            .on_action(cx.listener(Self::select_all_occurrences))
            .on_action(cx.listener(Self::split_selection_into_lines))
            .on_action(cx.listener(Self::run_build))
            .on_action(cx.listener(Self::choose_build))
            .on_action(cx.listener(Self::cancel_build))
            .on_action(cx.listener(Self::next_build_error))
            .on_action(cx.listener(Self::previous_build_error))
            .on_action(cx.listener(Self::close_build_output))
            .on_action(cx.listener(Self::next_change))
            .on_action(cx.listener(Self::previous_change))
            .on_action(cx.listener(Self::open_in_editor_anyway))
            .on_action(cx.listener(Self::quit))
            .on_action(cx.listener(Self::about))
            .children(tab_bar.filter(|_| !distraction_free))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .children(sidebar_left.filter(|_| !distraction_free))
                    .child(if distraction_free {
                        // A centred column of text, nothing else on screen.
                        div().flex_1().min_w_0().h_full().flex().justify_center().child(
                            div().w_full().max_w(px(900.0)).h_full().children(editor),
                        )
                    } else if let Some(panes) = panes {
                        panes
                    } else {
                        div().flex_1().min_w_0().h_full().children(editor)
                    })
                    .children(sidebar_right.filter(|_| !distraction_free)),
            )
            .children(build_panel)
            .children(status_bar.filter(|_| !distraction_free))
            .children(goto_overlay)
            .children(palette_overlay)
            .children(self.settings_open.then(|| self.render_settings_screen(window, cx)))
    }
}

/// One file named on the command line or sent by another nanosub process.
#[derive(Clone, Debug, PartialEq, Eq)]
struct OpenRequest {
    path: PathBuf,
    line: Option<u32>,
    column: Option<u32>,
}

/// Splits `path:line` and `path:line:column`. A file whose real name ends in digits after a
/// colon wins over the suffix reading.
fn parse_path_arg(argument: &str) -> OpenRequest {
    let plain = || OpenRequest { path: PathBuf::from(argument), line: None, column: None };
    if Path::new(argument).exists() {
        return plain();
    }
    let parts: Vec<&str> = argument.rsplitn(3, ':').collect();
    let number = |text: &str| text.parse::<u32>().ok().filter(|value| *value > 0);
    match parts.as_slice() {
        [column, line, path] if number(column).is_some() && number(line).is_some() => OpenRequest {
            path: PathBuf::from(path),
            line: number(line),
            column: number(column),
        },
        [line, path, ..] if number(line).is_some() && !path.is_empty() => {
            // "a:b:12" is a file called "a:b" at line 12; "a:12:x" falls through below.
            OpenRequest {
                path: PathBuf::from(argument[..argument.len() - line.len() - 1].to_owned()),
                line: number(line),
                column: None,
            }
        }
        _ => plain(),
    }
}

/// Unix socket paths are limited to about 104 bytes on macOS, so a long home directory falls
/// back to the per-user temporary directory (never the shared /tmp, where another user could
/// create the socket first).
fn socket_path() -> Option<PathBuf> {
    let preferred = match std::env::var_os("NANOSUB_SOCKET") {
        Some(path) => PathBuf::from(path),
        None => platform::app_dir()?.join("nanosub.sock"),
    };
    if preferred.as_os_str().len() <= 100 {
        return Some(preferred);
    }
    Some(std::env::temp_dir().join("nanosub.sock"))
}

/// Whether this process may talk to, or become, the single running instance. The self-test and
/// the scroll benchmark never do, so they cannot hijack or be hijacked by a real session.
fn single_instance_enabled() -> bool {
    !automation_running()
}

/// A request from another nanosub process. `waiter` is kept open until every file named in a
/// `--wait` request has been closed.
struct Incoming {
    files: Vec<OpenRequest>,
    waiter: Option<platform::ipc::Stream>,
}

fn forward_to_running_instance(files: &[OpenRequest], wait: bool) -> bool {
    use std::io::{Read, Write};
    let Some(path) = socket_path() else {
        return false;
    };
    let Some(mut stream) = platform::ipc::connect(&path) else {
        return false;
    };
    let message = serde_json::json!({
        "wait": wait,
        "files": files.iter().map(|file| serde_json::json!({
            "path": file.path.to_string_lossy(),
            "line": file.line,
            "column": file.column,
        })).collect::<Vec<_>>(),
    });
    if writeln!(stream, "{message}").is_err() {
        return false;
    }
    if wait {
        // The server closes the connection when the last file is closed (or nanosub quits).
        let mut sink = Vec::new();
        stream.read_to_end(&mut sink).ok();
    }
    true
}

fn start_listener() -> Option<std::sync::mpsc::Receiver<Incoming>> {
    let path = socket_path()?;
    std::fs::create_dir_all(path.parent()?).ok()?;
    let listener = platform::ipc::bind(&path)?;
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        while let Some(stream) = listener.accept() {
            let sender = sender.clone();
            std::thread::spawn(move || {
                let Some(line) = platform::ipc::read_line(&stream) else {
                    return;
                };
                let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) else {
                    return;
                };
                let files = value["files"]
                    .as_array()
                    .map(|files| {
                        files
                            .iter()
                            .filter_map(|file| {
                                Some(OpenRequest {
                                    path: PathBuf::from(file["path"].as_str()?),
                                    line: file["line"].as_u64().map(|n| n as u32),
                                    column: file["column"].as_u64().map(|n| n as u32),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let waiter = value["wait"].as_bool().unwrap_or(false).then_some(stream);
                sender.send(Incoming { files, waiter }).ok();
            });
        }
    });
    Some(receiver)
}

/// Whether the program was started under the name of the command-line client (`nsub`, a
/// symlink to this binary), which hands files to nanosub and never becomes the editor itself.
fn is_cli_name(arg0: &std::ffi::OsStr) -> bool {
    Path::new(arg0).file_stem().is_some_and(|name| name == "nsub")
}

/// The `.app` bundle an executable at `exe` (symlinks resolved) lives in, if it is the
/// bundle's main executable (`X.app/Contents/MacOS/<exe>`).
fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    (macos.file_name()? == "MacOS" && contents.file_name()? == "Contents" && bundle.extension()? == "app").then(|| bundle.to_path_buf())
}

const CLI_USAGE: &str = "usage: nsub [-w] [-a] [file[:line[:column]] | folder ...]

Opens the files in nanosub: in the one that is running, or in a new one started in the
background. A folder is added to the project and shown in the sidebar. Returns at once
unless -w is given.

  -w, --wait      wait until every file named has been closed (for EDITOR=\"nsub -w\");
                  folders are not waited for
  -a, --add       accepted for subl compatibility; folders are always added
  -h, --help      show this help
  -v, --version   show the version
";

/// `nsub`: hands the files to the running nanosub, starting one first if there is none.
/// Returns the process exit status.
fn run_cli(requests: &[OpenRequest], wait: bool) -> i32 {
    if forward_to_running_instance(requests, wait) {
        return 0;
    }
    // The files go on the new instance's command line, so it opens them instead of an empty tab.
    if let Err(error) = launch_gui(requests) {
        eprintln!("nsub: could not start nanosub: {error}");
        return 1;
    }
    if !wait {
        return 0;
    }
    // To wait, ask the new instance for the same files again once its socket is up: they are
    // already open, so this only registers the wait. It binds the socket before its window.
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(100));
        if forward_to_running_instance(requests, wait) {
            return 0;
        }
    }
    eprintln!("nsub: nanosub started but did not answer on its socket within 20 seconds");
    1
}

/// Starts the editor detached from this terminal: through LaunchServices when this binary is
/// inside `nanosub.app` (so it gets its Dock icon), otherwise the binary itself in a new
/// process group. `NANOSUB_*` variables (test paths such as `NANOSUB_SOCKET`) go along.
fn launch_gui(requests: &[OpenRequest]) -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let quiet = |command: &mut std::process::Command| {
        command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    };
    match bundle_of(&exe) {
        Some(bundle) => {
            let mut command = std::process::Command::new("/usr/bin/open");
            for (key, value) in std::env::vars_os() {
                if key.to_str().is_some_and(|key| key.starts_with("NANOSUB_")) {
                    let mut pair = key.clone();
                    pair.push("=");
                    pair.push(&value);
                    command.arg("--env").arg(pair);
                }
            }
            command.arg("-a").arg(bundle);
            if !requests.is_empty() {
                command.arg("--args").args(requests.iter().map(request_arg));
            }
            quiet(&mut command);
            let status = command.status()?;
            if status.success() { Ok(()) } else { Err(std::io::Error::other(format!("open exited with {status}"))) }
        }
        None => {
            let mut command = std::process::Command::new(exe);
            command.args(requests.iter().map(request_arg));
            platform::detach(&mut command);
            quiet(&mut command);
            command.spawn().map(|_| ())
        }
    }
}

/// A request as a command-line argument again (`path`, `path:line` or `path:line:column`).
fn request_arg(request: &OpenRequest) -> std::ffi::OsString {
    let mut argument = request.path.clone().into_os_string();
    if let Some(line) = request.line {
        argument.push(format!(":{line}"));
        if let Some(column) = request.column {
            argument.push(format!(":{column}"));
        }
    }
    argument
}

/// The macOS app menu. The key equivalents shown come from the key bindings of the same
/// actions, and the menu reaches them even when the input source (Zhuyin, for one) keeps
/// `cmd-,` from arriving as a key press. Quit goes through the window, so the session is saved.
fn app_menus() -> Vec<Menu> {
    vec![Menu::new("nanosub").items([
        MenuItem::action("About nanosub", AboutNanosub),
        MenuItem::separator(),
        MenuItem::action("Settings\u{2026}", OpenSettings),
        MenuItem::separator(),
        MenuItem::os_submenu("Services", SystemMenuType::Services),
        MenuItem::separator(),
        MenuItem::action("Hide nanosub", HideApp),
        MenuItem::action("Hide Others", HideOtherApps),
        MenuItem::action("Show All", ShowAllApps),
        MenuItem::separator(),
        MenuItem::action("Quit nanosub", Quit),
    ])]
}

fn main() {
    PROCESS_START.get_or_init(Instant::now);
    platform::attach_console();
    let cli = std::env::args_os().next().is_some_and(|arg0| is_cli_name(&arg0));
    let mut wait = false;
    let mut requests = Vec::new();
    let current_dir = std::env::current_dir().unwrap_or_default();
    for argument in std::env::args_os().skip(1) {
        match argument.to_str() {
            Some("-w" | "--wait") => wait = true,
            // One window: adding to "the current window" is what every folder argument does.
            Some("-a" | "--add") => {}
            Some("-h" | "--help") => {
                print!("{CLI_USAGE}");
                return;
            }
            Some("-v" | "--version") => {
                println!("nanosub {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            Some(text) => {
                let mut request = parse_path_arg(text);
                if request.path.is_relative() {
                    request.path = current_dir.join(&request.path);
                }
                requests.push(request);
            }
            None => requests.push(OpenRequest { path: PathBuf::from(argument), line: None, column: None }),
        }
    }
    if cli {
        std::process::exit(run_cli(&requests, wait));
    }
    let incoming = if single_instance_enabled() {
        if forward_to_running_instance(&requests, wait) {
            return;
        }
        start_listener()
    } else {
        None
    };
    let plugin_dir = if std::env::var_os("NANOSUB_SELFTEST_PLUGINS").is_some() {
        match plugin_self_test_setup() {
            Ok(dir) => Some(dir),
            Err(error) => {
                println!("selftest plugins: could not set up the scratch folder: {error}");
                std::process::exit(2);
            }
        }
    } else {
        None
    };
    load_plugins(plugin_dir);
    let incoming = std::sync::Arc::new(std::sync::Mutex::new(incoming));
    // The component icons (the sidebar's folder and file icons) come from this asset source.
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.bind_keys(builtin_key_bindings(keys::CURRENT));
        cx.on_action(|_: &HideApp, cx| cx.hide());
        cx.on_action(|_: &HideOtherApps, cx| cx.hide_other_apps());
        cx.on_action(|_: &ShowAllApps, cx| cx.unhide_other_apps());
        cx.set_menus(app_menus());
        cx.bind_keys(group_key_bindings(keys::CURRENT));
        cx.bind_keys(user_key_bindings());
        cx.bind_keys(huge::key_bindings(keys::CURRENT));
        gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
            let incoming = incoming.lock().ok().and_then(|mut guard| guard.take());
            cx.new(|cx| Nanosub::new(requests.clone(), wait, incoming, window, cx))
        })
        .expect("failed to open window");
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!("nanosub-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[core::prelude::v1::test]
    fn file_patterns_follow_the_documented_rules() {
        // No slash: the name only.
        assert!(file_pattern_matches("*.log", "a/b/c.log"));
        assert!(!file_pattern_matches("*.log", "a/b/c.txt"));
        assert!(file_pattern_matches("?.rs", "src/a.rs"));
        assert!(!file_pattern_matches("?.rs", "src/ab.rs"));
        // Trailing slash: a folder anywhere on the way, and everything in it.
        assert!(file_pattern_matches("build/", "build/out.o"));
        assert!(file_pattern_matches("build/", "crates/x/build/out.o"));
        assert!(!file_pattern_matches("build/", "builder/out.o"));
        assert!(!file_pattern_matches("build/", "build"));
        // With a slash: the whole path, and * crosses folders.
        assert!(file_pattern_matches("src/*.rs", "src/a.rs"));
        assert!(file_pattern_matches("src/*.rs", "src/deep/a.rs"));
        assert!(!file_pattern_matches("src/*.rs", "lib/a.rs"));
        // A leading // anchors at the project root.
        assert!(file_pattern_matches("//docs/", "docs/a.md"));
        assert!(!file_pattern_matches("//docs/", "src/docs/a.md"));
        assert!(!file_pattern_matches("", "anything"));
    }

    #[core::prelude::v1::test]
    fn projects_filter_files_and_limit_overrides_to_editor_settings() {
        let root = scratch("project");
        std::fs::create_dir_all(root.join("vendor")).unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/a.rs"), "a").unwrap();
        std::fs::write(root.join("src/b.log"), "b").unwrap();
        std::fs::write(root.join("vendor/c.rs"), "c").unwrap();
        std::fs::write(
            root.join(PROJECT_FILE),
            r#"{"exclude_patterns": ["*.log", "vendor/"], "include_patterns": ["*.rs"],
                "settings": {"tab_size": 8, "theme": "dark", "hot_exit": false, "word_wrap": true}}"#,
        )
        .unwrap();
        assert_eq!(project_files(&root), vec![PathBuf::from("src/a.rs")]);
        let config = load_project(&root.join("src/a.rs")).unwrap();
        let mut settings = Settings::default();
        settings.overlay(&config.settings, true);
        assert_eq!(settings.tab_size, 8);
        assert!(settings.word_wrap);
        assert_eq!(settings.theme, "light", "a project cannot change the theme");
        assert!(settings.hot_exit, "a project cannot turn off hot exit");
        // A broken project file is ignored instead of hiding every file.
        std::fs::write(root.join(PROJECT_FILE), "{ not json").unwrap();
        assert!(load_project_at(&root).is_none());
        assert_eq!(project_files(&root).len(), 4, "three files and the project file");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[core::prelude::v1::test]
    fn vi_mode_is_off_by_default_and_only_the_user_settings_turn_it_on() {
        assert!(!Settings::default().vi_mode);
        let defaults: serde_json::Value = serde_json::from_str(DEFAULT_SETTINGS_JSON).unwrap();
        assert_eq!(defaults["vi_mode"], serde_json::Value::Bool(false), "the default settings file lists it, off");
        let mut settings = Settings::default();
        settings.overlay(&serde_json::json!({"vi_mode": true}), true);
        assert!(!settings.vi_mode, "a project cannot turn on vi mode");
        settings.overlay(&serde_json::json!({"vi_mode": "yes"}), false);
        assert!(!settings.vi_mode, "a wrong type is ignored");
        settings.overlay(&serde_json::json!({"vi_mode": true}), false);
        assert!(settings.vi_mode);
        assert!(COMMANDS.iter().any(|(title, keys, _)| *title == "Preferences: Toggle Vi Mode" && keys.is_empty()), "a palette command with no key");
    }

    #[core::prelude::v1::test]
    fn tabs_open_after_the_current_one_unless_the_user_settings_say_otherwise() {
        assert!(Settings::default().open_tabs_after_current);
        let defaults: serde_json::Value = serde_json::from_str(DEFAULT_SETTINGS_JSON).unwrap();
        assert_eq!(defaults["open_tabs_after_current"], serde_json::Value::Bool(true), "the default settings file lists it, on");
        let mut settings = Settings::default();
        settings.overlay(&serde_json::json!({"open_tabs_after_current": false}), true);
        assert!(settings.open_tabs_after_current, "a project cannot change a window setting");
        settings.overlay(&serde_json::json!({"open_tabs_after_current": 0}), false);
        assert!(settings.open_tabs_after_current, "a wrong type is ignored");
        settings.overlay(&serde_json::json!({"open_tabs_after_current": false}), false);
        assert!(!settings.open_tabs_after_current);
    }

    #[core::prelude::v1::test]
    fn the_current_line_is_highlighted_and_rulers_come_from_the_settings() {
        let defaults: serde_json::Value = serde_json::from_str(DEFAULT_SETTINGS_JSON).unwrap();
        assert_eq!(defaults["highlight_line"], serde_json::Value::Bool(true));
        assert_eq!(defaults["rulers"], serde_json::json!([]));
        let mut settings = Settings::default();
        assert!(settings.highlight_line && settings.rulers.is_empty());
        settings.overlay(&serde_json::json!({"highlight_line": false, "rulers": [120, 80, 0, 80, "x", 5000]}), true);
        assert!(settings.highlight_line, "a project cannot change the theme's line highlight");
        assert_eq!(settings.rulers, vec![80, 120], "in order, once each, out-of-range and wrong types dropped; a project may set them");
        settings.overlay(&serde_json::json!({"highlight_line": false, "rulers": []}), false);
        assert!(!settings.highlight_line && settings.rulers.is_empty());
        assert_eq!(rulers_from_text(" 100,80  72 , x"), vec![72, 80, 100]);
        assert!(rulers_from_text("").is_empty());
    }

    #[core::prelude::v1::test]
    fn the_minimap_is_off_by_default_and_the_user_settings_turn_it_on() {
        assert!(!Settings::default().minimap);
        let defaults: serde_json::Value = serde_json::from_str(DEFAULT_SETTINGS_JSON).unwrap();
        assert_eq!(defaults["minimap"], serde_json::Value::Bool(false), "the default settings file lists it, off");
        let mut settings = Settings::default();
        settings.overlay(&serde_json::json!({"minimap": true}), true);
        assert!(!settings.minimap, "a project cannot change a window setting");
        settings.overlay(&serde_json::json!({"minimap": 1}), false);
        assert!(!settings.minimap, "a wrong type is ignored");
        settings.overlay(&serde_json::json!({"minimap": true}), false);
        assert!(settings.minimap);
        assert!(COMMANDS.iter().any(|(title, keys, _)| *title == "View: Toggle Minimap" && keys.is_empty()), "a palette command with no key");
    }

    #[core::prelude::v1::test]
    fn path_arguments_carry_line_and_column() {
        let at = |path: &str, line, column| OpenRequest { path: PathBuf::from(path), line, column };
        assert_eq!(parse_path_arg("src/main.rs"), at("src/main.rs", None, None));
        assert_eq!(parse_path_arg("src/main.rs:12"), at("src/main.rs", Some(12), None));
        assert_eq!(parse_path_arg("src/main.rs:12:5"), at("src/main.rs", Some(12), Some(5)));
        assert_eq!(parse_path_arg("a:b:7"), at("a:b", Some(7), None));
        assert_eq!(parse_path_arg("notes:x"), at("notes:x", None, None));
        assert_eq!(parse_path_arg("f:0"), at("f:0", None, None));
        // A real file whose name ends in digits after a colon is taken literally.
        let directory = scratch("colon");
        let literal = directory.join("log:12");
        std::fs::write(&literal, "x").unwrap();
        assert_eq!(parse_path_arg(literal.to_str().unwrap()).line, None);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[core::prelude::v1::test]
    fn git_status_output_is_parsed() {
        let output = b" M src/a.rs\0A  new.txt\0?? notes/todo.md\0 D gone.txt\0R  moved.rs\0old.rs\0UU clash.c\0MM both.rs\0";
        let statuses = parse_porcelain(output, "");
        assert_eq!(statuses[Path::new("src/a.rs")], GitStatus::Modified);
        assert_eq!(statuses[Path::new("new.txt")], GitStatus::Added);
        assert_eq!(statuses[Path::new("notes/todo.md")], GitStatus::Untracked);
        assert_eq!(statuses[Path::new("gone.txt")], GitStatus::Deleted);
        assert_eq!(statuses[Path::new("moved.rs")], GitStatus::Renamed);
        assert!(!statuses.contains_key(Path::new("old.rs")), "the old name of a rename is not a path of its own");
        assert_eq!(statuses[Path::new("clash.c")], GitStatus::Conflict);
        assert_eq!(statuses[Path::new("both.rs")], GitStatus::Modified);
        // Run from a sub-folder: only what is under it, with the prefix removed.
        let inside = parse_porcelain(b" M src/a.rs\0 M other/b.rs\0", "src/");
        assert_eq!(inside.len(), 1);
        assert_eq!(inside[Path::new("a.rs")], GitStatus::Modified);
    }

    #[core::prelude::v1::test]
    fn a_real_repository_reports_its_changes() {
        let root = scratch("gitstatus");
        let git = |args: &[&str]| std::process::Command::new("git").arg("-C").arg(&root).args(args).output();
        if !git(&["init", "-q"]).is_ok_and(|output| output.status.success()) {
            return; // no git here
        }
        let _ = git(&["config", "user.email", "t@example.com"]);
        let _ = git(&["config", "user.name", "t"]);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/a.rs"), "one\n").unwrap();
        std::fs::write(root.join("keep.txt"), "k\n").unwrap();
        let _ = git(&["add", "-A"]);
        let _ = git(&["commit", "-q", "-m", "first"]);
        std::fs::write(root.join("src/a.rs"), "changed\n").unwrap();
        std::fs::write(root.join("fresh.txt"), "n\n").unwrap();
        let statuses = git_statuses(&root).unwrap();
        assert_eq!(statuses[Path::new("src/a.rs")], GitStatus::Modified);
        assert_eq!(statuses[Path::new("fresh.txt")], GitStatus::Untracked);
        assert!(!statuses.contains_key(Path::new("keep.txt")));
        // From inside src/, paths are relative to it.
        let inside = git_statuses(&root.join("src")).unwrap();
        assert_eq!(inside.len(), 1);
        assert_eq!(inside[Path::new("a.rs")], GitStatus::Modified);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[core::prelude::v1::test]
    fn git_heads_are_read() {
        assert_eq!(parse_head("ref: refs/heads/main\n").as_deref(), Some("main"));
        assert_eq!(parse_head("ref: refs/heads/feature/x-1").as_deref(), Some("feature/x-1"));
        assert_eq!(
            parse_head("0123456789abcdef0123456789abcdef01234567\n").as_deref(),
            Some("0123456 (detached)")
        );
        assert_eq!(parse_head("garbage"), None);
        assert_eq!(parse_head(""), None);
    }

    #[core::prelude::v1::test]
    fn the_branch_comes_from_the_nearest_git_directory() {
        let root = scratch("branch");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(root.join("src/deep")).unwrap();
        std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/topic\n").unwrap();
        std::fs::write(root.join("src/deep/a.rs"), "x").unwrap();
        assert_eq!(git_branch(&root.join("src/deep/a.rs")).as_deref(), Some("topic"));
        // A worktree or submodule: `.git` is a file naming the real directory.
        let linked = root.join("linked");
        std::fs::create_dir_all(&linked).unwrap();
        std::fs::create_dir_all(root.join("elsewhere")).unwrap();
        std::fs::write(root.join("elsewhere/HEAD"), "ref: refs/heads/wt\n").unwrap();
        std::fs::write(linked.join(".git"), "gitdir: ../elsewhere\n").unwrap();
        std::fs::write(linked.join("f.txt"), "x").unwrap();
        assert_eq!(git_branch(&linked.join("f.txt")).as_deref(), Some("wt"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[core::prelude::v1::test]
    fn fuzzy_prefers_consecutive_and_segment_starts() {
        assert!(fuzzy_score("rs", "src/main.rs").is_some());
        assert!(fuzzy_score("zz", "src/main.rs").is_none());
        let tight = fuzzy_score("main", "src/main.rs").unwrap();
        let loose = fuzzy_score("main", "src/a_m_a_i_n.rs").unwrap();
        assert!(tight > loose);
        assert_eq!(fuzzy_score("", "anything"), Some(0));
        assert!(fuzzy_score("MAIN", "src/main.rs").is_some());
    }

    #[core::prelude::v1::test]
    fn indentation_is_detected() {
        assert_eq!(detect_indentation("a:\n  b\n  c\n    d\n"), Some((2, false)));
        assert_eq!(detect_indentation("a\n    b\n    c\n        d\n"), Some((4, false)));
        assert_eq!(detect_indentation("a\n\tb\n\tc\n"), Some((4, true)));
        assert_eq!(detect_indentation("no indent\nat all\n"), None);
    }

    #[core::prelude::v1::test]
    fn indentation_converts_both_ways() {
        assert_eq!(convert_indentation("\ta\n\t\tb\n", 4, false), "    a\n        b\n");
        assert_eq!(convert_indentation("    a\n      b\n", 4, true), "\ta\n\t  b\n");
        assert_eq!(convert_indentation("x\r\n\ty\r\n", 2, false), "x\r\n  y\r\n");
    }

    #[core::prelude::v1::test]
    fn trailing_white_space_is_trimmed_per_line_ending() {
        assert_eq!(trim_trailing_white_space("a  \nb\t\r\nc  "), "a\nb\r\nc");
        assert_eq!(trim_trailing_white_space(""), "");
        assert_eq!(trim_trailing_white_space("  keep leading  \n"), "  keep leading\n");
    }

    #[core::prelude::v1::test]
    fn line_endings_are_classified() {
        assert_eq!(line_ending_label("a\nb\n"), "LF");
        assert_eq!(line_ending_label("a\r\nb\r\n"), "CRLF");
        assert_eq!(line_ending_label("a\rb\r"), "CR");
        assert_eq!(line_ending_label("a\r\nb\n"), "Mixed");
        assert_eq!(line_ending_label(""), "LF");
    }

    #[core::prelude::v1::test]
    fn encodings_round_trip() {
        let (text, encoding) = decode(vec![0xff, 0xfe, b'h', 0, 0x3d, 0xd8, 0x80, 0xdc]).unwrap();
        assert_eq!((text.as_str(), encoding), ("h\u{1f480}", Encoding::Utf16Le));
        assert_eq!(encode(&text, encoding).unwrap(), vec![0xff, 0xfe, b'h', 0, 0x3d, 0xd8, 0x80, 0xdc]);
        let (text, encoding) = decode(vec![0xfe, 0xff, 0, b'h']).unwrap();
        assert_eq!((text.as_str(), encoding), ("h", Encoding::Utf16Be));
        // Not UTF-8 and no UTF-16 mark: read with the fallback and written back unchanged.
        let raw = vec![b'a', 0xff, 0x81, b'z'];
        let (text, encoding) = decode(raw.clone()).unwrap();
        assert_eq!(encoding, Encoding::Legacy(FALLBACK_ENCODING));
        assert_eq!(encode(&text, encoding).unwrap(), raw);
        assert!(decode(vec![0xff, 0xfe, 1]).is_err());
        let (text, encoding) = decode(vec![0xef, 0xbb, 0xbf, b'x']).unwrap();
        assert_eq!(encoding, Encoding::Utf8);
        assert_eq!(encode(&text, encoding).unwrap(), vec![0xef, 0xbb, 0xbf, b'x']);
    }

    #[core::prelude::v1::test]
    fn legacy_encodings_decode_strictly_and_refuse_unencodable_text() {
        let gbk = Encoding::Legacy(encoding_rs::GBK);
        let bytes = encode("\u{4e2d}\u{6587}", gbk).unwrap();
        assert_eq!(bytes, vec![0xd6, 0xd0, 0xce, 0xc4]);
        assert_eq!(decode_as(&bytes, gbk).unwrap(), "\u{4e2d}\u{6587}");
        let sjis = Encoding::Legacy(encoding_rs::SHIFT_JIS);
        assert_eq!(decode_as(&encode("\u{65e5}\u{672c}", sjis).unwrap(), sjis).unwrap(), "\u{65e5}\u{672c}");
        // Malformed bytes are an error, never U+FFFD.
        assert!(decode_as(&[0xff, 0xff], Encoding::Utf8).is_err());
        assert!(decode_as(&[0x81, 0x20], sjis).is_err());
        // Characters the encoding cannot hold stop the save instead of becoming "?".
        assert!(encode("\u{1f480}", Encoding::Legacy(encoding_rs::WINDOWS_1252)).is_err());
        // Keys round trip, including the labels encoding_rs knows.
        assert_eq!(Encoding::from_key(&gbk.key()), gbk);
        assert_eq!(Encoding::from_key("latin1"), Encoding::Legacy(encoding_rs::WINDOWS_1252));
        assert_eq!(Encoding::from_key("utf16be"), Encoding::Utf16Be);
    }

    #[core::prelude::v1::test]
    fn find_prefixes_combine() {
        let (plain, is_regex) = parse_find("a.b").unwrap();
        assert!(!is_regex && plain.is_match("A.B") && !plain.is_match("axb"));
        let (case, _) = parse_find("case:Foo").unwrap();
        assert!(case.is_match("Foo") && !case.is_match("foo"));
        let (word, _) = parse_find("word:foo").unwrap();
        assert!(word.is_match("a foo b") && !word.is_match("foobar"));
        let (both, is_regex) = parse_find("re:word:case:fo+").unwrap();
        assert!(is_regex && both.is_match("foo") && !both.is_match("FOO") && !both.is_match("foox"));
        assert!(parse_find("case:").is_err());
        assert!(parse_find("re:(").is_err());
    }

    #[core::prelude::v1::test]
    fn replace_plan_keeps_endings_and_skips_non_matches() {
        let root = scratch("replace");
        std::fs::write(root.join("a.txt"), "foo bar\r\nFoo\r\nnone").unwrap();
        std::fs::write(root.join("b.txt"), "nothing here\n").unwrap();
        std::fs::write(root.join("bin.txt"), b"ab\xff foo\n").unwrap();
        let files: Vec<ListedFile> = ["a.txt", "b.txt", "bin.txt"]
            .iter()
            .map(|name| ListedFile { label: (*name).to_owned(), path: root.join(name) })
            .collect();
        let (items, plan) = plan_replace(&files, "foo => qux");
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].1, "qux bar\r\nqux\r\nnone");
        assert!(items[0].label.contains("2 match"));
        let (_, plan) = plan_replace(&files, "word:case:foo => x");
        assert_eq!(plan[0].1, "x bar\r\nFoo\r\nnone");
        let (_, plan) = plan_replace(&files, "re:(f)(o+) => $2$1");
        assert_eq!(plan[0].1, "oof bar\r\nooF\r\nnone");
        let (items, plan) = plan_replace(&files, "re:x* => y");
        assert!(plan.is_empty() && items[0].label.contains("empty"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[core::prelude::v1::test]
    fn a_cursor_keeps_its_line_and_column_when_other_lines_change() {
        let old = "pear apple pie\napple three\r\n";
        let new = "pear kiwi pie\nkiwi three\r\n";
        assert_eq!(same_place(old, 15, new), 14, "line 2, column 1");
        assert_eq!(same_place(old, 3, new), 3);
        assert_eq!(same_place("abcdef", 6, "ab"), 2, "kept inside the line");
        assert_eq!(same_place("a\nb\nc", 4, "a"), 1, "a line that is gone puts it at the end");
        assert_eq!(same_place("xx\nab", 4, "xx\né"), 3, "never inside a character");
    }

    #[core::prelude::v1::test]
    fn find_and_replace_in_open_files_use_the_tabs_text() {
        let tabs = vec![
            OpenText { id: 7, label: "src/a.rs".to_owned(), text: "foo\r\nbar Foo\r\n".to_owned() },
            OpenText { id: 9, label: "untitled 2".to_owned(), text: "no match\nfoo".to_owned() },
            OpenText { id: 3, label: "b.txt".to_owned(), text: "nothing".to_owned() },
        ];
        let hits = search_open(&tabs, "foo");
        let rows: Vec<(String, bool)> = hits.iter().map(|hit| (hit.label.clone(), matches!(hit.target, PaletteTarget::Tab(_, _)))).collect();
        assert_eq!(rows, [("src/a.rs:1".to_owned(), true), ("src/a.rs:2".to_owned(), true), ("untitled 2:2".to_owned(), true)]);
        assert!(matches!(hits[2].target, PaletteTarget::Tab(9, 2)), "an untitled tab is reached by its id");
        assert_eq!(search_open(&tabs, "case:Foo").len(), 1);
        assert!(search_open(&tabs, "re:(").first().is_some_and(|row| row.label.starts_with("Cannot search")));
        let (items, plan) = plan_replace_open(&tabs, "foo => qux");
        assert_eq!(plan, [(7, "qux\r\nbar qux\r\n".to_owned()), (9, "no match\nqux".to_owned())], "line endings kept");
        assert!(matches!(items[0].target, PaletteTarget::ApplyReplace));
        assert!(items[0].label.contains("3 match(es) in 2 tab(s)"), "{}", items[0].label);
        assert_eq!(items.len(), 4, "the summary and one row per changed line");
        let (items, plan) = plan_replace_open(&tabs, "zzz => y");
        assert!(plan.is_empty() && items[0].label == "No matches");
        let (items, _) = plan_replace_open(&tabs, "foo");
        assert!(items[0].label.starts_with("Type: find => replacement"));
    }

    #[core::prelude::v1::test]
    fn several_folders_list_each_file_once_with_telling_labels() {
        let base = scratch("folders");
        for (dir, file) in [("one/src", "a.rs"), ("two/src", "a.rs"), ("lib", "b.rs"), ("lib/inner", "c.rs")] {
            std::fs::create_dir_all(base.join(dir)).unwrap();
            std::fs::write(base.join(dir).join(file), "needle\n").unwrap();
        }
        let one = vec![base.join("lib")];
        let labels = |files: &[ListedFile]| files.iter().map(|file| file.label.clone()).collect::<Vec<_>>();
        let mut single = labels(&listed_files(&one));
        single.sort();
        assert_eq!(single, vec!["b.rs", "inner/c.rs"], "one folder: no prefix");
        // Same folder name twice gets the parent's name; a nested folder adds nothing twice.
        let folders = vec![base.join("one/src"), base.join("two/src"), base.join("lib"), base.join("lib/inner")];
        let listed = listed_files(&folders);
        let mut all = labels(&listed);
        all.sort();
        assert_eq!(all, vec!["lib/b.rs", "lib/inner/c.rs", "one/src/a.rs", "two/src/a.rs"]);
        let hits = search_project(&listed, "needle");
        assert_eq!(hits.len(), 4, "search covers every folder, each file once");
        let (items, plan) = plan_replace(&listed, "needle => pin");
        assert_eq!(plan.len(), 4);
        assert!(items[0].label.contains("4 match"), "{}", items[0].label);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[core::prelude::v1::test]
    fn session_folders_drop_missing_and_repeated_ones() {
        let base = scratch("session-folders");
        let kept = base.join("kept");
        std::fs::create_dir_all(&kept).unwrap();
        let kept_text = kept.to_string_lossy().into_owned();
        let gone = base.join("gone").to_string_lossy().into_owned();
        let session = serde_json::json!({ "folders": [kept_text, gone, kept_text, 7] });
        assert_eq!(session_folders(&session), vec![kept.clone()]);
        assert!(session_folders(&serde_json::json!({ "buffers": [] })).is_empty(), "older session files have no folders");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[core::prelude::v1::test]
    fn empty_folders_are_found_with_and_without_git() {
        for use_git in [false, true] {
            let root = scratch(if use_git { "empty-git" } else { "empty-walk" });
            if use_git && std::process::Command::new("git").arg("-C").arg(&root).args(["init", "-q"]).status().map_or(true, |status| !status.success()) {
                continue; // no git here
            }
            for dir in ["empty", "chain/inner", "full", "node_modules/pkg", "skipme"] {
                std::fs::create_dir_all(root.join(dir)).unwrap();
            }
            std::fs::write(root.join("full/a.txt"), "a").unwrap();
            std::fs::write(root.join(".gitignore"), "skipme/\n").unwrap();
            std::fs::write(root.join(PROJECT_FILE), r#"{"exclude_patterns": ["skipme/"]}"#).unwrap();
            let files = list_files(&root);
            let dirs = empty_dirs(&root, &files);
            let expected: Vec<PathBuf> = ["chain", "chain/inner", "empty"].iter().map(PathBuf::from).collect();
            assert_eq!(dirs, expected, "git: {use_git}");
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[core::prelude::v1::test]
    fn the_built_in_keys_do_not_collide_on_any_platform() {
        use gpui_kit::AsKeystroke as _;
        for os in [keys::Os::Mac, keys::Os::Windows, keys::Os::Linux] {
            let bindings: Vec<KeyBinding> =
                builtin_key_bindings(os).into_iter().chain(group_key_bindings(os)).chain(huge::key_bindings(os)).collect();
            let mut seen: Vec<(Vec<Keystroke>, String, &KeyBinding)> = Vec::new();
            for binding in &bindings {
                let strokes: Vec<Keystroke> = binding.keystrokes().iter().map(|stroke| stroke.as_keystroke().clone()).collect();
                let context = format!("{:?}", binding.predicate());
                if os != keys::Os::Mac {
                    assert!(strokes.iter().all(|stroke| !stroke.modifiers.platform), "{os:?}: {strokes:?} uses the Win or Super key");
                    // gpui reports shift with a sign as the shifted sign there (ctrl-? for
                    // ctrl-shift-/), which differs per keyboard layout.
                    assert!(
                        strokes.iter().all(|stroke| !(stroke.modifiers.shift && stroke.key.chars().count() == 1 && !stroke.key.chars().all(char::is_alphanumeric))),
                        "{os:?}: {strokes:?} needs shift with a sign"
                    );
                }
                if os == keys::Os::Windows {
                    assert!(strokes.iter().all(|stroke| !(stroke.modifiers.control && stroke.modifiers.alt)), "{os:?}: {strokes:?} is AltGr");
                }
                for (other_strokes, other_context, other) in &seen {
                    if *other_strokes == strokes && *other_context == context {
                        assert!(
                            other.action().partial_eq(binding.action()),
                            "{os:?}: {strokes:?} in {context} runs both {} and {}",
                            other.action().name(),
                            binding.action().name()
                        );
                    }
                }
                // A global key that the editor binds itself never reaches a focused editor.
                // ctrl-f is the one meant: Find opens the editor's own find bar there.
                if os != keys::Os::Mac && binding.predicate().is_none() && strokes.len() == 1 {
                    let shadowed = keys::EDITOR_KEYS.iter().any(|keys| Keystroke::parse(keys).unwrap() == strokes[0]);
                    let meant = strokes[0] == Keystroke::parse("ctrl-f").unwrap();
                    assert!(!shadowed || meant, "{os:?}: {strokes:?} ({}) is taken by the editor", binding.action().name());
                }
                seen.push((strokes, context, binding));
            }
        }
    }

    #[core::prelude::v1::test]
    fn find_and_replace_in_the_file_are_palette_commands_with_sublime_keys() {
        let keys = |title: &str| COMMANDS.iter().find(|(name, _, _)| *name == title).map(|(_, keys, _)| *keys);
        assert_eq!(keys("Find: Find..."), Some("cmd-f"));
        assert_eq!(keys("Find: Replace..."), Some("cmd-alt-f"));
        assert_eq!(keys("Find: In Project..."), Some("cmd-shift-f"));
    }

    #[core::prelude::v1::test]
    fn set_syntax_lists_plain_text_first_and_keys_by_extension() {
        let choices = syntax_choices();
        assert_eq!(choices[0], ("Plain Text".to_owned(), "plaintext".to_owned()));
        assert!(choices.iter().any(|(name, key)| name == "Rust" && key == "rs"));
        assert!(choices.iter().any(|(name, _)| name == "Python"));
        let names: Vec<&String> = choices.iter().map(|(name, _)| name).collect();
        let mut sorted = names[1..].to_vec();
        sorted.sort_by_key(|name| name.to_lowercase());
        assert_eq!(names[1..], sorted[..]);
        // Every key finds its grammar again, and an unmapped extension shows the grammar's name.
        assert!(choices[1..].iter().all(|(_, key)| highlight::syntax_for(key).is_some()));
        assert_eq!(language_display_name("pl"), "Perl");
        assert_eq!(language_display_name("nosuchthing"), "nosuchthing");
    }

    #[core::prelude::v1::test]
    fn open_recent_lists_files_then_folders_that_still_exist() {
        let dir = std::env::temp_dir().join(format!("nanosub-recent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("proj")).unwrap();
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        let file = dir.join("a.txt").to_string_lossy().into_owned();
        let folder = dir.join("proj").to_string_lossy().into_owned();
        let gone = dir.join("gone.txt").to_string_lossy().into_owned();
        let session = serde_json::json!({
            "recent_files": [file, gone, file, folder],
            "recent_folders": [folder, file],
        });
        let files = session_paths(&session, "recent_files", false);
        let folders = session_paths(&session, "recent_folders", true);
        assert_eq!(files, vec![dir.join("a.txt")]);
        assert_eq!(folders, vec![dir.join("proj")]);
        let items = recent_items(&files, &folders);
        assert_eq!(items.iter().map(|item| item.label.as_str()).collect::<Vec<_>>(), ["a.txt", "proj/"]);
        assert!(matches!(&items[1].target, PaletteTarget::Folder(path) if *path == dir.join("proj")));
        assert!(items[1].hint.starts_with("folder in "));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[core::prelude::v1::test]
    fn the_usage_mentions_folders_and_the_add_flag() {
        assert!(CLI_USAGE.contains("folder") && CLI_USAGE.contains("-a, --add"));
    }

    #[core::prelude::v1::test]
    fn project_files_respect_gitignore_when_git_is_available() {
        let root = scratch("git");
        let git = |args: &[&str]| {
            std::process::Command::new("git").arg("-C").arg(&root).args(args).output()
        };
        if !git(&["init", "-q"]).is_ok_and(|output| output.status.success()) {
            return; // no git on this machine: nothing to check
        }
        std::fs::write(root.join(".gitignore"), "ignored.txt\nbuild/\n").unwrap();
        std::fs::write(root.join("kept.txt"), "k").unwrap();
        std::fs::write(root.join("ignored.txt"), "i").unwrap();
        std::fs::create_dir_all(root.join("build")).unwrap();
        std::fs::write(root.join("build/out.txt"), "o").unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/lib.rs"), "l").unwrap();
        let files = list_files(&root);
        assert_eq!(files, vec![PathBuf::from(".gitignore"), PathBuf::from("kept.txt"), PathBuf::from("src/lib.rs")]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[core::prelude::v1::test]
    fn plain_folders_list_dot_files_but_skip_vcs_and_build_dirs() {
        let root = scratch("walk");
        std::fs::write(root.join("a.txt"), "a").unwrap();
        std::fs::write(root.join(".hidden"), "h").unwrap();
        std::fs::write(root.join(".DS_Store"), "d").unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join(".git/HEAD"), "x").unwrap();
        std::fs::create_dir_all(root.join("target")).unwrap();
        std::fs::write(root.join("target/x"), "x").unwrap();
        let mut files = list_files(&root);
        files.sort();
        assert_eq!(files, vec![PathBuf::from(".hidden"), PathBuf::from("a.txt")]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[core::prelude::v1::test]
    fn set_setting_changes_one_key_in_place() {
        let text = "{\n  \"tab_size\": 2,\n  \"theme\": \"light\",\n  \"word_wrap\": true\n}\n";
        let out = set_setting(Some(text), "theme", serde_json::json!("dark")).unwrap();
        assert_eq!(out, "{\n  \"tab_size\": 2,\n  \"theme\": \"dark\",\n  \"word_wrap\": true\n}\n");
        // A new key goes at the end; null is written as null.
        let out = set_setting(Some(text), "font_size", serde_json::Value::Null).unwrap();
        assert!(out.ends_with("\"word_wrap\": true,\n  \"font_size\": null\n}\n"), "{out}");
    }

    #[core::prelude::v1::test]
    fn set_setting_starts_from_the_defaults_and_refuses_broken_files() {
        let out = set_setting(None, "theme", serde_json::json!("foxberry")).unwrap();
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        let defaults: serde_json::Value = serde_json::from_str(DEFAULT_SETTINGS_JSON).unwrap();
        assert_eq!(value["theme"], "foxberry");
        assert_eq!(value.as_object().unwrap().len(), defaults.as_object().unwrap().len());
        assert_eq!(value.as_object().unwrap().keys().next().map(String::as_str), Some("font_size"));
        assert!(set_setting(Some("  \n"), "theme", serde_json::json!("dark")).is_ok());
        assert!(set_setting(Some("{\"theme\": \"light\","), "theme", serde_json::json!("dark")).is_err());
        assert!(set_setting(Some("[1, 2]"), "theme", serde_json::json!("dark")).is_err());
    }

    #[core::prelude::v1::test]
    fn every_theme_choice_is_accepted_and_the_bundled_ones_load() {
        for (name, _) in THEME_CHOICES {
            let mut settings = Settings::default();
            settings.overlay(&serde_json::json!({ "theme": name }), false);
            assert_eq!(settings.theme, *name);
        }
        let parsed = serde_json::from_str::<ThemeSet>(FOXBERRY_THEMES);
        assert!(parsed.is_ok(), "{:?}", parsed.err());
        let mut settings = Settings::default();
        settings.overlay(&serde_json::json!({ "theme": "solarized" }), false);
        assert_eq!(settings.theme, "light");
        for name in ["foxberry", "foxberry-contrast"] {
            let theme = bundled_theme(name).unwrap_or_else(|| panic!("{name} is missing"));
            assert!(!theme.mode.is_dark());
            let highlight = theme.highlight.expect("syntax colours");
            // gpui-component 0.11 drops most `editor.*` keys of this section (its own default
            // theme's too), so the check is on the syntax colours; the editor background
            // falls back to the theme's `background`, which the conversion sets to the same colour.
            assert!(highlight.syntax.style("keyword").is_some_and(|style| style.color.is_some()), "{highlight:?}");
        }
        assert!(bundled_theme("light").is_none());
    }

    #[core::prelude::v1::test]
    fn font_size_steps_stay_in_range() {
        assert_eq!(step_font_size(13.0, 1.0), 14.0);
        assert_eq!(step_font_size(13.4, -1.0), 12.0);
        assert_eq!(step_font_size(72.0, 1.0), 72.0);
        assert_eq!(step_font_size(6.0, -1.0), 6.0);
    }

    #[core::prelude::v1::test]
    fn the_cli_is_recognised_by_name_and_finds_its_bundle() {
        assert!(is_cli_name(std::ffi::OsStr::new("nsub")));
        assert!(is_cli_name(std::ffi::OsStr::new("/usr/local/bin/nsub")));
        assert!(!is_cli_name(std::ffi::OsStr::new("/Applications/nanosub.app/Contents/MacOS/nanosub")));
        assert!(!is_cli_name(std::ffi::OsStr::new("nsubx")));
        assert_eq!(
            bundle_of(Path::new("/Applications/nanosub.app/Contents/MacOS/nanosub")),
            Some(PathBuf::from("/Applications/nanosub.app"))
        );
        assert_eq!(bundle_of(Path::new("/repo/target/release/nanosub")), None);
        assert_eq!(bundle_of(Path::new("/x/Contents/MacOS/nanosub")), None);
        for argument in ["/tmp/a.txt", "/tmp/a.txt:12", "/tmp/a.txt:12:5"] {
            assert_eq!(request_arg(&parse_path_arg(argument)), std::ffi::OsString::from(argument));
        }
    }
}
