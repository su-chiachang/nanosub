# nanosub

See [ROADMAP.md](ROADMAP.md) for the feature comparison with Sublime Text and the planned implementation phases.

A small prototype of a Sublime Text style editor built on [gpui-kit](https://gpui-kit.com/component/editor/)'s `Editor` component with the `syntect` highlighter (the engine that reads Sublime's `.sublime-syntax` grammars).

What it is now: a multi-tab editor with a command palette, fuzzy file open, project search and replace, a sidebar with git status, change markers, word completion, session restore, a command line that talks to a running instance, UTF-8, UTF-16 and legacy encodings, and incremental syntax highlighting that copes with very large files. Each feature has a section below that says what was checked with real input and what was not. `cargo test --release` runs the unit tests.

| Key | Action |
|---|---|
| cmd-o | Open files (native dialog, multiple selection; an already open file just gets focus) |
| cmd-n, cmd-t | New untitled tab |
| cmd-s, cmd-shift-s | Save, Save As (untitled tabs always ask for a path) |
| cmd-w | Close tab (asks before discarding unsaved changes) |
| ctrl-tab, cmd-shift-] | Next tab |
| ctrl-shift-tab, cmd-shift-[ | Previous tab |
| ctrl-shift-pageup, ctrl-shift-pagedown | Move the active tab left, right |
| ctrl-g, cmd-alt-g | Go to line (`line` or `line:column`) |
| cmd-p | Goto Anything: fuzzy file open in the project (`name` or `name:line`) |
| cmd-shift-p | Command palette |
| cmd-d | Quick Add Next: select the word, then add the next occurrence each press |
| ctrl-cmd-g | Select all occurrences of the selected text or word |
| cmd-shift-l | Split a multi-line selection into one cursor per line |
| cmd-r | Goto Symbol: the functions, classes, structs and headings of the active file |
| cmd-shift-h | Replace in project (`find => replacement`, preview first) |
| cmd-shift-f | Find in project (text, or `re:` regex; add `case:` and `word:`; up to 200 matches; Enter opens the match at its line) |
| cmd-k cmd-b | Toggle the sidebar file tree |
| cmd-b, cmd-shift-b | Run the first build system, choose one (see Build systems) |
| f4, shift-f4 | Jump to the next, previous error in the build output |
| ctrl-cmd-shift-f | Toggle distraction-free mode (only a centred column of text) |
| ctrl-. , ctrl-, | Jump to the next, previous changed block (see Change markers) |
| cmd-shift-t | Reopen the most recently closed tab |
| cmd-, | Open the settings file |
| cmd-q | Quit (the session is saved, so it does not ask) |

A dot after a tab title means unsaved changes. Quitting or closing the window saves the session (every tab, unsaved and untitled text in full, cursor positions, the active tab) to `~/Library/Application Support/nanosub/session.json` and the next start restores it, then opens any files given on the command line; it is also written every 30 seconds. Only if the session file cannot be written does quitting fall back to asking about unsaved tabs. Files that cannot be read or written show an error dialog. Each tab has a close button (an unsaved tab asks first). `cmd-alt-up` and `cmd-alt-down` add a cursor above or below. A status bar shows line and column (with the selection length), line ending, encoding and syntax. In the palettes, up and down (or ctrl-p and ctrl-n) move the selection, Enter accepts, Escape or clicking away closes. Not there yet: drag to reorder tabs (gpui-kit's `Tab` has no drag support), split panes, a minimap, snippets, regex in the file-level find bar, multiple windows, plugins, and Sublime's own `.sublime-color-scheme` files. Saving under a new extension re-applies syntax highlighting (compiles; not exercised). Escape closing a prompt, cmd-q and `--wait` being released by closing the tab (rather than quitting) have never been checked with real input, because the test tool cannot send Escape or cmd-q.

```
cargo build --release
target/release/nanosub [-w] [file[:line[:column]] ...]
```

## Measurements (Apple Silicon, one machine, release build)

| | nanosub | Sublime Text 4 build 4215 | nanozed 0.1.0 |
|---|---|---|---|
| Main binary | 8.7 MB | 27.8 MB (`sublime_text`) | 126 MB |
| Whole app | 8 MB (bare binary) | 140 MB (includes Python hosts and libs) | 129 MB |
| Window on screen | about 370 ms with the screen unlocked (earlier 310 ms was taken while locked) | 430 to 570 ms (3 runs, first run slowest) | about 260 ms to first frame (different measurement) |
| RSS | about 93 MB 4 s after start, screen unlocked | 215 to 240 MB for the process tree 4 s after start (main process 164 to 177 MB, plus the Python plugin host). The same app had used 77 MB after 5 days of running, so the fresh-start figure is not a steady state | about 170 MB 20 s after start |

Caveat on the Sublime column: it was launched with the sample file but restores the owner's previous session and loads its Python plugin host, so its workload is larger than nanosub's single file. Not verified: Sublime's scrolling and typing latency. Files beyond gpui-kit's documented limit of about 50,000 lines are covered in the large-file section below.

## Scroll benchmark

`NANOSUB_BENCH_SCROLL=1 target/release/nanosub big-file.rs` scrolls 40 px per frame for 600 frames, prints the frame interval median, p95, p99, max and the count of frames slower than 1.5x the median, then quits.

Result (screen unlocked, 120 Hz display, 40,000-line 1.2 MB Rust file, release build, 3 runs): every run had median 8.33 ms (one 120 Hz frame), p95 8.38 ms, p99 8.4 to 8.5 ms, and 2 to 3 frames slower than 1.5x the median. The single worst frame was 75 to 77 ms in all three runs; I did not check which frame it is (the first frame is the likely one).

Verified by screenshot: Rust syntax highlighting renders (keywords, strings, comments, numbers, format placeholders, line numbers, indent guides).

Not measured: scrolling with long lines, soft wrap, typing latency while editing a large file, and the same test in Sublime Text.

## Tests

`NANOSUB_SELFTEST=1` runs a scripted sequence (open extra files from `NANOSUB_SELFTEST_FILES`, new tab, insert text, previous and next tab, close) through the same methods the key bindings call and prints the tab state after each step. `NANOSUB_SELFTEST_DIALOG=1` finishes by opening the file dialog.

Verified on the unlocked test machine: the self-test sequence gives the expected tab state at every step, including de-duplicating an already open file and a dirty marker after an edit; screenshots show the tab bar, the dirty marker, the missing-file error dialog and the native open dialog. Release binary 8.2 MB, window on screen about 370 ms, 94 to 95 MB resident, scroll benchmark unchanged (median 8.33 ms).

Not verified, because there is no input automation on the test machine: real key presses and mouse clicks reaching the bindings and the tab bar, choosing a file in the open dialog, the save dialog, and the discard and quit confirmations.

## Save fidelity and bench tools

`bench/make-fixtures.sh DIR` writes files with CRLF, mixed line endings, no trailing newline, tabs, a UTF-8 BOM, non-ASCII text and an empty file, plus `sample.rs` and a 40,000-line `big.rs`. Copy the fixtures, open the copies with `NANOSUB_SELFTEST=1 NANOSUB_SELFTEST_SAVE_ALL=1 NANOSUB_SELFTEST_FILES=a:b:c nanosub first`, and `cmp` them with the originals. Result: all seven fixtures came back byte-identical after an unedited save. `NANOSUB_SELFTEST_EDIT_ALL=1` inserts `X` after the first character of line 0 and `Y` at the start of line 1, then saves, so edits right next to line breaks can be compared with the originals. Result on the same fixtures: every insertion landed where expected and nothing else changed, including CRLF, a lone CR, mixed endings, no trailing newline, tabs, the BOM (the `X` goes after it) and a combining accent. In the self-test the tab titles show a dirty marker again after that save; the change event seems to arrive after the save clears the flag. Typing and then saving as separate user actions was not tested. Opening `./file` and its absolute path gives one tab, not two.

`bench/startup.swift` (build with `swiftc -O bench/startup.swift -o bench/startup`) runs a program, reports the time until its window is on screen and the memory of the process tree 4 seconds later: `bench/startup target/release/nanosub file`.

Closing the window with the red button runs the same unsaved-changes prompt as cmd-q, and closing the last window quits. That path is written but not exercised, because there is no input automation on the test machine.

## Real-input verification

Computer use is available on the test machine now, so these ran with real clicks and key presses against a local `.app` wrapper of the release binary (a bare binary cannot be targeted): clicking a tab's close button closes that tab and keeps the active one; closing an edited tab shows the discard prompt (Cancel keeps it); typing marks the tab and the window title as unsaved; cmd-s clears the marker and writes the bytes to disk; ctrl-shift-pagedown and ctrl-shift-pageup reorder tabs and the active tab follows. Still not run with real input: the open and save dialogs, Discard, cmd-q and the red close button.

## Encodings

Files open as UTF-8, or as UTF-16 LE or BE when they start with a byte order mark; the window title shows a non-UTF-8 encoding, and saving writes the same encoding and mark back. A UTF-8 byte order mark stays in the text and is written back. Anything else (invalid UTF-8, a UTF-16 file without a mark, an odd byte count) is refused with an error dialog instead of being decoded lossily, so a save can never replace bytes the editor could not read. Checked with `bench/make-fixtures.sh` (`utf16le.txt` and `utf16be.txt` include an emoji surrogate pair and CRLF; `invalid_utf8.txt` is refused): unedited saves are byte-identical, and after the `X`/`Y` edit test the saved bytes equal what an independent Python re-encode of the expected text gives.

## Status bar and go to line

Verified with real input: the status bar follows clicks and shift-arrow selection and switches per tab (`LF / UTF-8 / Rust`, `CRLF / UTF-16 LE / Plain Text`); go to line with `7:5` moves the cursor to Line 7, Column 5 and closes the prompt; clicking back in the editor closes the prompt and typing goes to the editor. Line ending is detected when the file is opened (it does not change if you type a newline). Two things I could not verify: on this machine `ctrl-g` never reaches nanosub, probably because another app has registered it globally (Ghostty came to the front during one attempt), so `cmd-alt-g` is bound as well; and Escape closing the prompt, because the synthetic Escape key did not do anything in the app at all (the same key did nothing to the input either), so the Escape handler is written but untested.

## Session restore

Verified with real input: with two files open, one edited and one untitled tab with text, closing the window with the red button exited with no prompt, the session file held the three tabs (clean file by path only, edited file and untitled with full text, cursors, active tab), and a start with no arguments brought back the same three tabs with unsaved markers, `untitled 1`, the text and the cursor (Line 1, Column 14). `NANOSUB_SESSION_FILE` points the session elsewhere; the self-test and the scroll benchmark never read or write it. Not run: cmd-q itself (the input tool needs a system-shortcut grant I did not request; it calls the same code as the red button), the 30-second autosave, a restored file that changed or vanished on disk (a vanished clean file is skipped, an edited one keeps its saved text), and two nanosub processes sharing one session file (the last one to quit wins).

A crash report from a `nanosub` run started from a shell at 07:22 on 2026-11-27 (SIGABRT about six seconds after launch, `~/Library/Logs/DiagnosticReports/nanosub-2026-11-27-072302.ips`) is unexplained: it matches a self-test run from this session but I could not reproduce it, and another project's binary on this machine is also named `nanosub`.

## Goto Anything and command palette

Goto Anything lists the files under the nearest ancestor of the active file that has a `.git` directory (otherwise that file's directory, otherwise the working directory), at most 20,000 files and 10 levels deep, skipping dot files and `target`, `node_modules`, `build`, `dist`. The match is a case-insensitive subsequence with bonuses for consecutive letters and path-segment starts. Verified with real input on a five-file test project: the list excludes `target/`, `rs` narrows to the two Rust files, up and down move the highlight, `todo:2` opens `notes/todo.txt` at Line 2, Column 1, and the command palette run from `tab` + down + Enter performed Previous Tab. Text goes through gpui-kit's `Input` (so input methods work), and up, down and Escape are rebound for it with the key context `Prompt > Input`, which overrides the input's own bindings. Escape is the one thing I could not verify: the key tool's Escape never reaches nanosub (even when the prompt was open), so closing with Escape is written but untested; clicking away was verified for the go-to-line prompt.

## Find in project

Same palette, same project root as Goto Anything. Verified with real input: `LINE` matched `second line` and `third line` in `notes/todo.txt` (case-insensitive), down selected the second hit and Enter opened the file at Line 3. A query starting with `re:` is a regular expression (case-insensitive, Rust `regex` syntax; an invalid one shows the error in the list). Verified with real input: `re:ba[rz] =` matched only lines 2 and 3 of a three-line file and `re:(` showed `unclosed group`. Limits: no whole-word toggle, no case toggle, files over 2 MB and non-UTF-8 files are skipped, the scan stops after 64 MB or 200 hits, and it runs synchronously on every keystroke once the query has two characters, so a very large project would stutter; I did not measure that.

## Sidebar

`cmd-k cmd-b` (or View: Toggle Sidebar in the command palette) shows a 240 px tree of the same project files as Goto Anything: folders before files at every level, the folders that contain the active file open, click a folder to expand or collapse it, click a file to open it, the active file is highlighted. Verified with real input on the test project (the chord opens it, expanding `deep` and opening `inner.txt` work, the highlight shows). The file list is read when the sidebar is opened and is not refreshed when files change on disk; there is no rename, create or delete, no drag, and no resizing.

## Settings

`cmd-,` (or Preferences: Open Settings) opens `~/Library/Application Support/nanosub/settings.json`, creating it with the defaults if it is missing; `NANOSUB_SETTINGS_FILE` overrides the path. Keys: `font_size` (6 to 72, null keeps the theme size), `font_family`, `tab_size` (1 to 16, default 4), `translate_tabs_to_spaces` (default true), `word_wrap`, `line_numbers`, `show_whitespace`, `trim_trailing_white_space_on_save`, `ensure_newline_at_eof_on_save`, `default_line_ending` (`lf` or `crlf`, for new and empty files), `detect_indentation` (default true), `mini_diff` and `auto_complete` (both default true; they apply to tabs opened afterwards), `parallel_parse` (default true, see Large files), `hot_exit` (default true; false asks about unsaved tabs on quit and does not restore a session), `large_file_threshold_mb` (default 16; files this size or larger open in the read-only viewer described under Huge files, 0 turns the viewer off), `sidebar_on_right`, `theme` (`light`, `dark` or `system`, default light), `theme_file` (a colour scheme, see below). Unknown keys and wrong types are ignored. Saving the settings file inside nanosub re-applies it to every open tab at once. Verified with real input: a file with `font_size` 22 and `show_whitespace` true started with the larger font and `·` marks for spaces; opening the file with cmd-, and saving `{"font_size": 12, "show_whitespace": false}` made every tab smaller immediately. Not checked: `font_family`, `word_wrap`, `tab_size` and `translate_tabs_to_spaces` by eye (they go through the same apply path); editing the file outside nanosub does not reload it until the next start. With `theme` set to `dark` the editor, tab bar and status bar are dark and the syntax colours switch to a palette for dark backgrounds (checked on screen with a three-line Rust file). `system` and switching live after saving the settings file were not checked.

## Measurements after the feature work

Same machine, screen unlocked, release build with tabs, status bar, session restore, palettes, sidebar and settings: binary 8.66 MB; window on screen 351 and 357 ms on warm runs (the first run after a build took 864 ms with a cold cache); RSS 94 to 95 MB 4 s after start; scroll benchmark on the 40,000-line file, 3 runs, median 8.33 ms every time, p95 8.37 ms, p99 8.4 to 9.2 ms, 3 to 4 frames over 1.5x the median, worst frame 60 to 65 ms (earlier runs: 75 to 77 ms; I did not look at which frame it is). Save fidelity re-run on all ten fixtures including both UTF-16 files: byte-identical after an unedited save. Sublime Text numbers in the first table were not re-measured.

## What is still missing compared with Sublime Text

Multiple selections and column select, block and per-language folding controls beyond what gpui-kit's editor offers, a minimap, split panes and multiple windows, snippets and completion, regex find and replace across files, build systems, a plugin API and themes. This prototype only claims the features listed in the sections above, and several of those were checked only partly (see each section's "not verified" notes).

## Already in gpui-kit's editor

Checked with real input: `cmd-f` opens the editor's own search bar, and typing `foo` highlights all three matches in a three-line file and shows `1/3`. Multi-cursor works: with the cursor at the start of line 1, `cmd-alt-down` twice and typing `X` put an `X` at the start of all three lines. The search bar shows only a find field in the state I saw (no replace field appeared after `cmd-f`), so I do not claim replace; whether another shortcut reveals it, and whether `Escape` collapses extra cursors, I did not check.

## Replace in project

`cmd-shift-h` (or Find: Replace in Project): type `find => replacement`. `find` is plain text (case-insensitive, replaced literally) or starts with `re:` for a regular expression whose replacement can use `$1`. The list shows a summary row (`Replace N match(es) in M file(s)`) and then every changed line as it would read after the change. The selection starts on the first preview row, so a stray Enter only opens that match; writing needs a deliberate Up to the summary row and Enter. Files open in a tab are skipped (so unsaved text is never overwritten) and are named in the result dialog; files over 2 MB and files that are not valid UTF-8 are not touched. Line endings are kept per line.

Verified on a scratch project with real input and a byte comparison afterwards: `foo => qux` previewed 7 matches in 4 files; Enter on the summary row reported `Replaced in 3 file(s)` and skipped the file that was open; `a.txt` (CRLF) kept its CRLF, `b.txt` (no trailing newline) still had none, `sub/c.txt` changed, the open file and the non-UTF-8 file were byte-identical to before. Not tested: regex replacement with `$1`, an empty or very large match count, files that changed on disk between preview and apply (the preview text is what gets written), and undo (there is none; use version control).

## Phase 1 items built so far

Checked by bytes through the self-test save path (`bench` fixtures in a scratch folder): with `trim_trailing_white_space_on_save` and `ensure_newline_at_eof_on_save` on, `x  \ny\t\n` became `x\ny\n`, a CRLF file without a final newline got `\r\n` added and lost its trailing spaces, a file without a newline got `\n`, an empty file stayed empty. The buffer is rewritten to match (`set_value` does not emit a change event, which I checked, so the tab is not marked unsaved) and the cursor position is restored; undo history after such a save was not checked. `sidebar_on_right` and `cmd-shift-t` (reopen the last closed file, skipping files that are open again or gone) were checked with real input. `hot_exit` false and the 30-second session autosave were not run.

## Line endings when you type

Found with real input and fixed: pressing Enter in a CRLF file inserted a bare `\n`, so saving gave `line one\nNEW\r\nline two...` (mixed endings, no warning). Now a file that was consistently CRLF when opened has every bare `\n` turned into `\r\n` on save (so typed and pasted line breaks match), and the buffer is rewritten to match. Checked with real input and a byte comparison: Enter plus typing in a CRLF file saved as `line one\r\nNEW\r\nline two\r\nline three\r\n`, and in an LF file as `a\nZ\nb\n`. Files that were Mixed or CR-only when opened are not normalized, and there is still no command to convert a file's line endings.

## Indentation and line-ending commands

When a file is opened its indentation is guessed from the first 1,000 lines (tabs if more lines start with a tab than a space, otherwise the most common step of 2, 3, 4 or 8 spaces between consecutive indented lines) and used for that tab instead of `tab_size`; `detect_indentation` false turns it off. The command palette has Edit: Convert Line Endings to LF / CRLF and Convert Indentation to Spaces / Tabs (leading whitespace only, using the detected or configured tab size); each marks the tab as unsaved. Checked with real input and a byte comparison: Tab at the start of a line in a file indented by 2 spaces inserted 2 spaces; in a tab-indented file the conversion to spaces produced 4-space columns; Convert to CRLF changed an LF file to CRLF, showed `CRLF` in the status bar and saved `p\r\nq\r\n`. Not checked: `default_line_ending` crlf on a new untitled file, conversion to tabs, undo after a conversion, and a file whose guess is wrong (mixed tabs and spaces).

## Phase 2 items built so far (without the Goto Anything and Find docs)

- Project file lists (Goto Anything, find, replace, sidebar) now come from `git ls-files --cached --others --exclude-standard` when the project root has a `.git` and the `git` binary works, so `.gitignore` (including nested ones) is respected; otherwise the old directory walk is used. Dot files are still hidden. Covered by a unit test that makes a real repository with an ignored file and an ignored folder.
- With nothing typed, Goto Anything lists the most recently used files first (checked with real input: after opening `lib.rs` then `README.md`, the list started with `README.md`, `src/lib.rs`). A typed query is still ordered by match score only.
- Find and replace accept prefixes in any combination: `re:` regular expression, `case:` case-sensitive, `word:` whole word (for example `word:case:foo`, `re:word:fo+`). A prefix with nothing after it shows a message instead of matching every line. Checked with real input: `word:fo` found nothing, `word:case:foo` found the three `foo` lines, `case:FOO` found nothing.
- `cargo test --release` now runs 10 unit tests (fuzzy scoring, indentation detection and conversion, trailing white space, line-ending classification, encodings including UTF-16 and BOM, find prefixes, replace planning with CRLF and non-UTF-8 files, git and plain file lists). `gpui_kit::*` shadows `#[test]`, so the tests use `#[core::prelude::v1::test]`.

Not built from phase 2: Goto Anything's prefix modes (symbol, word, line), file preview, a replace field in the file-level find bar, context lines for find-in-files.

## Files changed outside nanosub

Every two seconds each tab's file is compared (modified time and size) with what nanosub last read or wrote. A tab with no unsaved changes is reloaded in place (cursor kept; encoding and line-ending label refreshed). A tab with unsaved changes gets a warning sign in the tab and window title, and saving it first asks `<path> changed on disk` with Cancel (the default) or Overwrite; the self-test and the save path used by every other feature go through the same check. Checked with real input and the files on disk: an external write to a clean tab showed the new text within a few seconds with no unsaved marker; after typing in the tab and writing the file again from outside the warning sign appeared, cmd-s showed the prompt, Cancel left the outside version on disk untouched, and a second cmd-s with Overwrite wrote the tab's text and cleared the warning. Not handled or not checked: a file deleted while open (a clean tab is kept and a save recreates the file, which I did not run), a restored session whose dirty tab's file changed while nanosub was closed (the tab is compared against the file as it is at restore time, so no warning appears), undo history after an automatic reload, and many tabs on a slow network disk (the check is two `stat` calls per tab on the UI thread).

## Other encodings

A file that is not valid UTF-8 and has no UTF-16 mark now opens (it used to be refused), read as windows-1252, in which every byte maps to a character and back, so opening and saving such a file never changes its bytes. The window title and status bar show the encoding. File: Reopen with Encoding (command palette) re-reads the active tab's file from disk as UTF-8, UTF-16 LE/BE, Windows 1250/1251/1253/1252, ISO 8859-1 (same table as 1252), KOI8-R, GBK, GB18030, Big5, Shift JIS, EUC-JP or EUC-KR; decoding is strict (malformed bytes are an error, never a replacement character), and it is refused while the tab has unsaved changes. Saving writes the tab's encoding; if the text contains a character that encoding cannot hold, the save is refused with a dialog instead of writing `?`. The encoding is stored in the session.

Checked: 11 unit tests (round trip of arbitrary bytes through the fallback, GBK and Shift JIS, strict decoding, refusal of unencodable text). Checked with real input: a GBK file opened as garbled windows-1252, Reopen with Encoding then GBK showed the Chinese text correctly with `GBK` in the title and status bar, and after cmd-s the file was byte-identical to the original. Not checked with real input: Shift JIS and the other listed encodings, the refusal dialog, a session restored with a non-UTF-8 tab, and no automatic detection (a GBK file always opens as windows-1252 until you reopen it). The earlier note that undecodable files are refused no longer holds.

## Command line and a single running instance

`nanosub file:12:5 other.txt` opens the files in the nanosub that is already running (and brings it forward), or starts one if none is. `file:12` and `file:12:5` jump to that line and column; a real file whose name ends in `:12` is taken literally. `-w` (`--wait`) does not return until every file named has been closed in nanosub, or nanosub quits, so `EDITOR="nanosub -w"` is meant to work for `git commit`. Running `nanosub` with no files just brings the running instance forward. The instance listens on a Unix socket at `~/Library/Application Support/nanosub/nanosub.sock` (`NANOSUB_SOCKET` overrides it; paths over 100 bytes, a macOS limit, fall back to `nanosub.sock` in the per-user temporary directory). The self-test and the scroll benchmark never use the socket.

Checked: 12 unit tests (argument parsing, including a real file named `log:12`); an end-to-end run where a client started from a shell handed `b.txt:2:3` to the running app and returned in under a second, and the app's saved session then listed `b.txt` as the active tab with the cursor at line 2, column 3 (read from the session file, not a screenshot); a `--wait` client stayed blocked and returned with status 0 once the app quit. Found on the way: my first attempt used a socket path longer than macOS allows, `bind` failed, and the client then started a second full instance and hung, which is why the fallback path exists; a failed `bind` is still silent (the app just runs without a socket). Not checked, because the screen could not be captured when I got to it: that the new file visibly opens and the window comes forward, and that closing the waited-for tab (rather than quitting) releases a `--wait` client, and `git commit` with `EDITOR="nanosub -w"` end to end. No protection against another user's process writing to the socket beyond its location in the user's own directory.

## Large files (the "50,000 lines" limit)

Tested with SQLite's amalgamation `sqlite3.c`: 271,131 lines, 9.6 MB (a copy; the original was only read).

What the limit really was: gpui-kit's highlighter reparses the whole document with syntect after every edit once it is over 64 KB, in one thread, and shows no colour until that finishes. For `sqlite3.c` that was 26.9 seconds of all-black text after opening and again after each pause in typing. Opening the file itself was fast (about 400 ms to a window, 200 MB), and scrolling was already smooth.

What changed (`src/highlight.rs`, a replacement for gpui-kit's highlighter): a parser state is kept every 256 lines; the file is parsed from the top on a background thread in 1 ms slices; a place the parse has not reached yet (for example after jumping to line 270,000) is coloured at once from a small window around it parsed from a fresh state (right except just after a construct that began earlier, for instance inside a block comment); after an edit only the edited interval is parsed again, stopping as soon as the state equals the old checkpoint's, so the rest keeps its colours. Brace folding is computed on a background thread 300 ms after the last edit. The release profile now compiles syntect and its regex crates for speed instead of size.

Measured on `sqlite3.c` (release build, Apple Silicon, 120 Hz display):

| | gpui-kit as shipped | now |
|---|---|---|
| first full parse (build set for size) | 26.9 s, no colour until done | 12.9 s on a background thread; the top is coloured about 3 s after launch |
| after one edit in the middle | 26.9 s again | 11.5 ms |
| jump to line 270,000 right after opening | no colour | colours immediately (one 37 ms window parse) |
| typing 300 characters at line 270,000 while the first parse still runs | insert 0.18 ms, frames 8.33 ms | insert 0.71 ms, frames 8.33 ms (worst frame 145 ms at the jump) |
| typing 300 characters after the first parse, lines 100, 135,000, 270,000 | not measured | insert 2.5 to 3.0 ms, frames 8.33 ms (p95 8.35 ms, worst 17 ms) |
| scroll benchmark | median 8.33 ms | median 8.33 ms, p99 8.4 ms, worst 84 ms |

The typing numbers come from `NANOSUB_BENCH_TYPE=<line>` (optionally `NANOSUB_BENCH_TYPE_DELAY_MS=<ms>` to wait for the first parse): it jumps to that line and inserts one character per frame 300 times through the editor's own methods, prints the insert and frame times, and quits. `NANOSUB_STOCK_HL=1` keeps gpui-kit's highlighter so the two can be compared. `cargo test --release` has 21 tests; the highlighter's are checked against an independent whole-text parse: after 120 random edits on a parsed file, and after 200 random edits made while the first parse is still running, the colours are identical. A deliberate break of the convergence test made that test fail, so it does catch errors. `NANOSUB_BIG_FILE=path cargo test --release -- --ignored --nocapture big_file` prints the parse timings.

Found on the way, not fixed here: while any accessibility client is attached (a screen reader, or a UI automation tool such as the one I test with), gpui-base copies the whole document every frame and builds per-line text runs, and `Input` resets the option that controls this on every render. With `sqlite3.c` one automation click took the process from 224 MB to about 1 GB at 100% CPU. Without such a client nothing like it happens (every measurement above had none). It needs a change in gpui-base or gpui-component (expose only the visible lines, or let the application turn the value off for large documents); I did not vendor a patched copy.

Not checked in the large-file work: files over about 10 MB, a file of one very long line (lines over 20,000 bytes are left uncoloured), and typing at the far end of a large file through real keyboard events (the in-process benchmark was used because automation queries distort it).

## Project files

A `.nanosub-project` file (JSON) at the root of a project (found by walking up from a file) can hold `exclude_patterns`, `include_patterns` (Sublime's file-pattern syntax: a pattern without `/` matches the name, a trailing `/` means a folder, `*` also crosses `/` in a pattern with a slash, a leading `//` anchors at the project root) and `settings` (editor settings only: `tab_size`, `translate_tabs_to_spaces`, `word_wrap`, `line_numbers`, `show_whitespace`, `font_size`, `font_family`, `trim_trailing_white_space_on_save`, `ensure_newline_at_eof_on_save`, `detect_indentation`, `default_line_ending`; `theme`, `hot_exit` and `sidebar_on_right` are ignored). The patterns filter Goto Anything, project search, replace and the sidebar; the settings apply to files under that folder and are re-read when the project file is saved in nanosub. A broken project file is ignored. Checked by unit tests (pattern rules, filtering, the editor-only limit, a broken file); not exercised in the GUI, and `folders`, `-n` and `-a` are not implemented.

## Change markers (Sublime's mini diff)

A thin bar in the gutter and a tick on the scrollbar mark lines that differ from the text the file had when nanosub last read or saved it: green for added lines, orange for changed lines, a small red mark where lines were deleted. The comparison is a line diff (`similar`), run on a background thread 200 ms after the last edit; saving, reloading a changed file, Reopen with Encoding and restoring a session (the unsaved tab is compared with the file on disk) reset the baseline. No markers are kept for files over 5 MB (the baseline would double the memory). `ctrl-.` and `ctrl-,` (also in the command palette as View: Next Change and Previous Change) jump between changed blocks. Checked with real input: edits showed orange bars, cmd-s cleared them, an appended line showed green, a deleted line showed red, and `ctrl-.` moved from line 1 to line 5 and then line 9. 6 unit tests cover the diff (added, changed, deleted, a last line without a newline, CRLF). Not done: diff against git (HEAD or the index), showing a hunk inline, reverting a hunk. Not checked: what the markers look like in the dark theme, and on very large files.

## Against Sublime Text on sqlite3.c

Baseline: the Sublime Text 4 that was already running on this machine, with `sqlite3.c` (271,131 lines, 9.6 MB; a copy opened with `subl`). This is a live session, not a fresh start (it already had another copy of the file open and the Python plugin host running), and I can only click and take screenshots in it, so some things could not be measured.

| | Sublime Text | nanosub (this build) |
|---|---|---|
| file open, first screen drawn and coloured | roughly 2 to 4 s after `subl` returned (screenshot polling, coarse; includes handing the file to the running app) | window with the file about 0.4 s from a fresh process; the top of the file coloured about 3 s after launch |
| colour right after jumping to line 270,000 | immediate (the view scrolls there with an animation, about 1 to 2 s) | immediate, but approximate until the first parse reaches that place (about 13 s after open) |
| memory the file adds | main process 119 to 173 MB (+54 MB); closing the tab did not give it back, and opening the same file again added nothing | RSS about 210 MB against 97 MB for a tiny file, so +113 MB, about 2 times more (it was +144 MB before the span change below) |
| whole-file syntax parse | not observable: colour was right everywhere I looked | 2.7 s on 9 threads in the background (14 s single-threaded; 26.9 s before the build change) |
| typing latency in a 270k-line file | not measured (no way to time keystrokes in it) | insert 2.5 to 3.0 ms, frame interval 8.33 ms (120 Hz), worst frame 17 ms |
| scrolling | smooth; not measured numerically | median frame 8.33 ms, p99 8.4 ms, worst 84 ms |
| minimap | yes | none |

So on this file nanosub opens it faster and keeps typing at full frame rate, but uses about 2 to 2.5 times the memory and takes 2.7 s (14 s with `parallel_parse` off) to finish colouring where Sublime colours everything at once. Sublime's parser is clearly much faster than syntect here. Sublime's own scroll and typing latency are still unmeasured, so those rows are a gap, not a win.

### Where the memory goes (sqlite3.c, RSS after the first parse)

97 MB for a tiny file (the app itself); 179 MB with the 9.6 MB file as plain text, so the editor holds the text and its line data for +82 MB (inside gpui-base; not something this project controls); 241 MB with the first version of the highlighter, so it cost +62 MB; 210 MB now, +31 MB. Two changes made the difference: a colour span is stored in 12 bytes (a start, a length and a name number) instead of 32, and names that the theme draws in the default style (punctuation and the like) are not stored at all. The second is decided from the first theme lookup, so a theme switched later that colours such a name will not show it until the file is reopened; the colours in the screenshots I compared (Python, C) did not change. Eleven tests cover this: every name the parser can produce is in the name table (checked on C, Rust, Python, Markdown, JSON, HTML, shell, YAML, TOML and JavaScript samples), the skipped result is exactly the full result minus those names, and a span is 12 bytes. The first full parse takes the same 12.7 s as before.

## Git branch and distraction-free mode

The status bar shows the git branch of the active file next to the line and column (`Line 1, Column 1    main`): it reads `.git/HEAD` of the nearest work tree, follows a `.git` file that points at the real directory (worktrees, submodules), shows `0123456 (detached)` for a detached head, and re-checks every two seconds, so a checkout in a terminal shows up. `ctrl-cmd-shift-f` (or View: Toggle Distraction Free) hides the tab bar, status bar and sidebar and centres the text in a column at most 900 px wide; pressing it again restores everything. Checked with real input on this repository (branch `main` shown; the toggle hid the chrome and brought it back) and with two unit tests for the branch logic. Not done: git status badges in the sidebar, branch changes made while the file is not the active tab, a configurable width and the other `draw_centered` and `wrap_width` settings of Sublime's distraction-free mode, and remembering the mode between runs.

## Git status in the sidebar

With the sidebar open, files show a coloured name and a badge from `git status`: orange `M` modified, green `A` added or `U` untracked, red `D` deleted, `R` renamed, magenta `!` conflict; a folder that contains any change takes the orange colour. It runs `git status --porcelain=v1 -z --untracked-files=all` on a background thread when the sidebar opens and again about every six seconds (every third two-second check), for the project root found as for Goto Anything, with paths made relative to a sub-folder root. Checked with real input on a scratch repository (an untracked file and folder showed green, then edited, deleted and untracked files showed orange `M`, red `D` and green `U` within one refresh) and by two unit tests (the porcelain parser including renames, conflicts and sub-folder roots; a real repository). Limits: a deleted file stays in the list until the sidebar is reopened (the file list is read once), no staged versus unstaged distinction, no badge for ignored files, a very large repository will make each refresh slow, and `git` must be on the path.

## Word completion

While you type, a popup offers the words of the document that continue what is typed (at least two characters, case-insensitive; same-case matches first, then nearest to the cursor, at most 40; the fragment under the cursor is never offered as its own completion). Enter accepts the highlighted item (Tab still indents; I did not find a way to rebind it for the popup), arrow keys move, and typing keeps filtering. In a document over 600 KB only the 300 KB on each side of the cursor is searched, on a background thread, so it does not slow typing in big files. Implemented as a gpui-kit `CompletionProvider` (`src/complete.rs`), switched off with `"auto_complete": false`. Checked with real input in a C file (typing `sqlite3_fi` offered only `sqlite3_finalize`, and Enter replaced the fragment with it) and by 5 unit tests (fragment detection with multi-byte text, ordering, the case rules, the limit, the large-document window). Not done: completions from other open files or from the project, snippets, completion for the language's own keywords, and measuring the popup latency on a 270,000-line file.

## Resizable sidebar

Drag the thin strip on the sidebar's inner edge to change its width (120 to 640 px, default 240); the strip highlights on hover and the width is kept in the session file and restored on the next start. Checked with real input: dragging from the edge to the right made the sidebar about twice as wide. Not checked: dragging with the sidebar on the right (`sidebar_on_right`), and the width restoring after a restart.

## Build systems

`cmd-b` runs the first build system of the project (or reports that there is none), `cmd-shift-b` (Build: Choose Build System) lists them. Output (standard output and standard error together) streams into a 220 px panel at the bottom, which follows new output; lines that name `file:line:column` are blue, click one or press `f4` / `shift-f4` to jump to it (the current error is highlighted), and the panel header shows `[Finished in 1.0 s, exit code 1]`, `[Cancelled ...]` or `[Could not start]`; the x closes it and Build: Cancel stops a running command. Build systems come from `build_systems` in `.nanosub-project` (each with `name`, `cmd` as a list or `shell_cmd` as one string for `/bin/sh -c`, `working_dir`, and `file_regex` with groups for file, line and optional column), then from the files in the project folder: `Cargo.toml` gives Cargo build, test and release build (with rustc's `-->` locations), a `Makefile` gives Make, `go.mod` Go build and test, `package.json` npm run build. The variables `$file`, `$file_path`, `$file_name`, `$file_base_name`, `$file_extension`, `$folder`, `$project` and `$project_path` are expanded in commands and the working directory (`\$` is a literal dollar sign). Checked: 8 unit tests (settings, variables, defaults, error parsing for rustc and gcc style lines, real commands for output order, exit codes, the working directory, a missing program, cancelling, invalid UTF-8 and CRLF), and with real input on a demo project: `cmd-b` showed the streamed output and exit code, `f4` went to line 3 column 6 and then line 7 column 1, and clicking an error line jumped to it. Not done: saving modified files before a build, a variant list per system, an `$` environment table, interactive input, building from the palette with an argument, kill of a command's child processes (only the direct process is stopped), and scrolling the panel horizontally.

## Goto Symbol

`cmd-r` lists the definitions in the active file (functions, classes, structs, enums, traits, interfaces, modules, types, constants, Markdown headings) in a palette; type to filter, Enter jumps to the line. They come from the `entity.name.*` and heading scopes of the syntax grammar (the same syntect grammars used for colours), found by parsing the whole file on a background thread when you press the key, so a call to a function is not listed, only its definition. Files over 8 MB give an empty list rather than a long wait. Checked with 4 unit tests (Rust, C, Python, Markdown, an unknown language, the size limit) and with real input on a Rust file (`spawn` found the one definition and Enter went to line 204). Not done: an `@` prefix inside Goto Anything, symbols across the whole project (that needs an index), nested names such as `impl Type { fn name }` shown as `Type::name`, and a mapping that cares about languages whose grammar does not use `entity.name` scopes.

## Colour schemes

`"theme_file": "~/path/scheme.json"` in the settings file applies a colour scheme in gpui-component's theme-set format: a JSON object with a `themes` list whose entries have `name`, `mode` (`light` or `dark`), `colors` (interface colours) and `highlight` (`editor.background`, `editor.foreground`, line number colours and `syntax`, a map from highlight names such as `comment`, `keyword`, `string`, `number`, `function`, `type`, `tag`, `property`, `variable` to `{ "color": "#rrggbb", "font_style": "italic", "font_weight": 700 }`). Every theme in the file is applied, later ones win for the same mode, and `theme` still picks light or dark. The format and a full example (`default-theme.json`) are in the gpui-component crate; this is not Sublime's `.sublime-color-scheme` or TextMate `.tmTheme`, which are not read. A file that is missing or does not parse is ignored without a message. Checked with real input: a scheme copied from the default and changed to red comments, magenta keywords, orange strings and teal numbers showed exactly those colours in a Python file. Not checked: a dark scheme, reloading the scheme after editing the file while the app runs (it is read at start and when the settings file is saved in nanosub), and that every interface colour in a hand-written scheme behaves. While a scheme file is in use, the optimisation that drops uncoloured names from the stored highlights is off, because a scheme may colour any name.

## Multiple selections

`cmd-d` selects the word under the cursor, and each further press adds the next occurrence of the selected text (wrapping around), as Sublime's Quick Add Next; typing then edits every selection at once. `ctrl-cmd-g` selects every occurrence (up to 10,000) and `cmd-shift-l` turns a selection over several lines into one cursor at the end of each line (before a carriage return on CRLF lines). They are built on gpui-kit's `add_selection`, which has no way to list the selections, so Quick Add Next remembers where it last added and continues from there only while the first selection of the run is still the active one. Checked with real input: four presses of `cmd-d` selected all four `foo` and one typed `X` replaced them; select all then `cmd-shift-l` then `!` appended to the end of three lines; `ctrl-cmd-g` on a word then `Z` replaced all four occurrences; and 4 unit tests cover the text arithmetic. Not done: Quick Skip Next (cmd-k cmd-d), Undo Selection (cmd-u), column selection with the mouse, and whole-word matching when the selection came from the automatic word pick.

### Parallel first parse (built by a research agent, reviewed and merged)

A large file's first full parse (text over 512 KB) runs on several threads: the file is cut into one segment per thread (boundaries snapped to just after a line that is only `}`), each segment is parsed from a guessed start state (the state after one empty line, plus every `#if`, `#ifdef`, `#ifndef`, `#elif`, `#else` and `#endif` line above it replayed so C's invisible nesting contexts are right), and then each segment's guess is compared with the true end state of the one before; a wrong guess is parsed again from the true state until the two parses agree. The result is identical to the single-threaded parse, checkpoint for checkpoint (it is tested against it, including cases built to make every guess wrong and a mutation of the comparison, which made 5 tests fail). The worker releases the lock during the pass, so painting and typing do not wait; the view uses the on-the-spot colouring meanwhile; a text change during the pass makes it start again (three tries, then the single-threaded slices); and it waits up to a second for the first paint to look up the theme, so it does not store names the theme leaves uncoloured.

Measured on `sqlite3.c` on this 10-core machine: first full parse 2.6 to 2.8 s with 9 threads and no segment needing a second parse, against 14 s single-threaded (about 5x, not 9x: the efficiency cores are slower, the last segment replays 7,853 preprocessor lines, and the cost per byte is uneven). Typing after the parse and the scroll benchmark are unchanged. The price is memory: about 35 MB more resident (RSS 240 to 250 MB against 208 MB; physical footprint about 210 against 180 MB) that the allocator does not give back, which I could not remove (a `malloc_zone_pressure_relief` call after the pass freed nothing, and starting the pass after the theme lookup did not help); I think it is fragmentation between the temporary and the kept allocations but did not prove it. `"parallel_parse": false` in the settings (or `NANOSUB_NO_PARALLEL=1`) keeps the single-threaded parse and the smaller footprint. Limits from its author: if every guess is wrong (an unclosed `/*` at the top of the file) it is slower than the single-threaded parse; typing during the first 3 s uses up the three tries and the file then takes the 14 s path; the replay helps only C-preprocessor languages (elsewhere it only costs time); a result that is one edit behind is discarded rather than patched. The test `big_file_timing` prints the parallel time and accepts `NANOSUB_BIG_PARALLEL_ONLY`, `NANOSUB_BIG_SEQUENTIAL_ONLY`, `NANOSUB_BIG_SEGMENTS` and `NANOSUB_BIG_THREADS`.

## Huge files (paged, memory-mapped viewer)

The editor keeps the whole text in gpui-base's `EditorState`, which costs about 9 bytes of memory per byte of text (`sqlite3.c`, 9.6 MB, adds about 82 MB). Files at or above `large_file_threshold_mb` (default 16 MB) therefore open in a separate read-only viewer that never loads the file: it is memory-mapped, and only the rows on screen are read, decoded and drawn. The tab title ends in a lock (U+1F512), the window title says `read-only large file`, and the status bar shows `Large file (read-only, memory-mapped)`, the line of the top row, the line count, the size and `UTF-8 (lossy)`.

How it works (`src/paged.rs`, no gpui, and `src/huge.rs`, the view):

- Rows are lines without their ending (`\n` or `\r\n`). A line longer than 64 KB is shown as several rows (a boundary at every 64 KB multiple with no newline in the 64 KB before it), so moving one row never scans more than 128 KB, even inside a 1 GB line. Each row draws at most 4,000 bytes and then an ellipsis; continuation rows show a midline ellipsis in the gutter instead of a number. Bytes are decoded as UTF-8 lossily per row, tabs expanded, control characters and bidirectional or zero-width characters drawn as a middle dot. A file with a UTF-16 byte order mark shows a message instead (not supported in the viewer). Binary files open and show replacement characters.
- Line numbers come from a sparse index (newline counts per 64 KB block) built on all cores with `pread`, not through the mapping, so it does not leave the file resident. Until it is done, line numbers are estimated from the byte offset and shown with `~`, and go to line waits and says so.
- The scroll position is the byte offset of the top row plus a fraction of a row, never a pixel offset; the scrollbar thumb is the byte fraction. Wheel and trackpad (also sideways), up, down, page up, page down, home and cmd-up (top), end and cmd-down (bottom), left and right (sideways), dragging the thumb and clicking the track.
- Go to line (`ctrl-g`, `cmd-alt-g`, `file:line` on the command line, Goto Anything `name:line`) puts the line a third of the way down and highlights it.
- `cmd-f` opens a find field: Enter finds the next match, shift-Enter the previous one (`cmd-g` and `cmd-shift-g` too), wrapping around. It ignores the case of ASCII letters (other bytes must match exactly); `case:` in front makes it exact. The search runs on a background thread with `pread` and shows its progress; matches in the visible rows are highlighted and the current one more strongly.
- Mouse drag selects (within the drawn rows; shift-click extends, also after scrolling) and `cmd-c` copies the selected bytes as text, at most 16 MB.
- Syntax colours: the visible rows are coloured from a window around them, parsed from a fresh state by the existing highlighter on a background thread, one window at a time. Inside a construct that began more than about 8 KB above the window (a long block comment) the colours can be wrong, and they can change when the window moves.
- File: Open in Editor Anyway (command palette) replaces the viewer tab with the normal editor; above 256 MB it first asks, giving the expected memory (9 bytes per byte).
- A file that changes on disk is remapped (the position kept as far as it still exists, the index rebuilt). Before reading in a frame the viewer checks with one `fstat` that the file is not shorter than the mapping, and remaps first if it is. A deleted file stops the tab with a message.
- Accessibility, by design and not verified: the view gives no element an accessible role, and gpui only reports elements that have an id and a role, so an accessibility client should get none of the text (in particular not the whole file). I did not run it with an accessibility client attached. If that holds, a screen reader also sees no text at all, which is a gap.

### Guarded code paths (nothing can write the placeholder over the file)

A viewer tab still has an `EditorState`, empty and never shown, so the rest of the tab code stays valid. Every path that writes or replaces text checks the tab first: Save and Save As (`save_active`); `write_buffer_now`, the one function that writes a tab to disk (also reached through the changed-on-disk prompt and both self-test save loops), which includes trim and newline on save; Convert Line Endings to LF and CRLF; Convert Indentation to Spaces and Tabs; Reopen with Encoding; the editor Change subscription (a viewer tab can never become dirty); the session (a viewer tab is stored by path with `"huge": true`, never with text); session restore (a file at or above the threshold is size-checked before it is read and reopened in the viewer; the base text of a restored dirty tab is not read for a file over 5 MB); the external-change reload (remaps the viewer; a clean editor tab whose file grew past the threshold becomes a viewer tab instead of being read in); go to line; settings apply (font and tab size go to the viewer); change markers (none for viewer tabs); the scroll and typing benchmarks; the status bar. Replace in Project already skips files that are open in a tab and files over 2 MB, and Find in Project skips files over 2 MB.

Checked with the self-test on a copy of `sqlite3.c` with `large_file_threshold_mb` set to 1: `NANOSUB_SELFTEST_HUGE_GUARDS=1` runs Save, Save As, both conversions in both directions, Reopen with Encoding, go to line, typing into the placeholder and then saving it, and then the existing `NANOSUB_SELFTEST_SAVE_ALL` and `NANOSUB_SELFTEST_EDIT_ALL` loops. Every one was refused, the tab never became dirty, and the file's SHA-1 and modification time were identical afterwards. The session written by that run held the file by path with `"huge": true` and no text, and a normal start with that session (no test switches, a scratch socket) reopened it in the viewer. `NANOSUB_SELFTEST_EDITOR_ANYWAY=1` turned the viewer tab into an editor tab holding all 9,582,521 bytes. A 2 MB file open in the viewer was truncated in place to 1,000 bytes, appended to by 3 MB, emptied and deleted: the viewer remapped each time and stopped cleanly at the deletion, without a crash. (The guard self-test leaves its refusal dialogs open and does not quit by itself; I stopped it after 25 s.)

### Measurements (release build, this Apple Silicon Mac, 120 Hz display, files in the page cache)

Test files: a 1 GiB log-like file (9,938,310 lines of about 108 bytes) and a 1 GB file of `sqlite3.c` repeated 112 times (30,366,672 lines).

| | target | measured |
|---|---|---|
| window on screen, 1 GB file (`bench/startup`, 3 runs each) | < 0.5 s | 344 to 389 ms (log), 348 to 397 ms (sqlite); 343 ms for a 2 MB file in the viewer |
| first frame with rows, from process start (`NANOSUB_BENCH_HUGE=1`) | | 233 and 247 ms; 511 ms on the first run after a build |
| RSS 4 s after opening (`bench/startup`) | < 150 MB | 97 to 103 MB (93 MB for a 2 MB file in the viewer) |
| after a sweep through the whole file in 600 jumps (`NANOSUB_BENCH_HUGE_SWEEP=1` under `/usr/bin/time -l`) | RSS < 300 MB | log: RSS 136 MB at the end, maximum 142 MB, peak memory footprint 175 MB; sqlite: RSS 147 MB, maximum 154 MB, peak footprint 190 MB |
| full line index of 1 GB | < 3 s | 21 to 235 ms in the app (it shares the cores with startup, and varied between runs); 21 ms in the ignored unit test |
| scroll frame interval (`NANOSUB_BENCH_SCROLL=1`, 600 frames of 40 px) | median 8.33 ms | median 8.33 ms on both files, p95 8.38 and 8.46 ms, p99 9.7 and 9.3 ms, 3 to 5 frames over 1.5x the median, worst 69 and 84 ms; RSS afterwards 99 and 108 MB |
| frame interval while jumping to a new place every frame (the sweep) | | median 8.33 ms, p95 8.36 to 8.37 ms on both files |
| search for a string that is not in the file, 1 GB | < 2 s | 129 and 132 ms in the app (`NANOSUB_BENCH_FIND`); 100 ms exact and 186 ms case-insensitive in the unit test |

On `sqlite3.c` (9.6 MB) with the threshold set to 1 MB, the viewer process is at 95 to 97 MB 4 s after start, about the same as with a tiny file, against 210 MB in the editor with colours (Sublime Text: +54 MB). Edge cases opened and swept without a crash: a 300 MB file that is one line without a newline (sweep median 8.33 ms; RSS 176 MB afterwards, because each 64 KB row reads its first page), 50 MB of random bytes (sweep median 8.34 ms, p95 14.6 ms, RSS 212 MB), a 20 MB CRLF file, and a 20 MB UTF-16 file (message, nothing decoded). A 1 GB file that is a single line misses the RSS target: after the sweep RSS was 365 MB (footprint 164 MB), because every 64 KB row reads its first 16 KB page and those clean file pages stay counted in RSS (the system can drop them; they are not in the footprint). Frames were still a median 8.33 ms there.

The new regression check of the editor path: with default settings (so every fixture stays in the editor) all twelve files from `bench/make-fixtures.sh` (including `big.rs`) came back byte-identical after `NANOSUB_SELFTEST_SAVE_ALL`, and that self-test quit by itself (exit 0).

Not measured: a cold page cache (I cannot purge it without root; at SSD speed the 1 GB index and search would take a few hundred milliseconds), files over 1 GB, Sublime Text on the same 1 GB files, and anything with real input events.

### Tests

`cargo test --release` runs 43 tests, 11 of them new. In `paged.rs`: random files mixing very long lines, CRLF, empty lines, invalid UTF-8 and lone CRs, checked against a direct reading (forward and backward row walks give the same row starts, before and after the index is ready, and `line_start`, `byte_to_line`, `line_to_byte` agree); an empty file, one newline, no final newline, CRLF, a file shorter than a screen, invalid UTF-8, a line of five segments without a newline, a line of exactly one segment; a parallel index with many small tasks; a file that shrinks while mapped (`intact()` turns false, index and search return errors instead of reading); a file appended to while open; UTF-16 marks; display lines (tabs, controls, bidi characters, a cut on a character boundary, every range on character boundaries); search forward, backward, wrapping, across a chunk boundary, ASCII case folding with non-ASCII bytes matched exactly, cancelling. In `huge.rs`: flattening overlapping highlight styles, and the `case:` prefix. `NANOSUB_HUGE_DIR=dir cargo test --release -- --ignored --nocapture huge_file` writes a 1 GB log into that folder and prints index, lookup and search times and RSS.

### Limits

Read-only: no editing, no replace, no save. Go to line ignores the column. Selection is by mouse only (no keyboard selection, no select all, no double-click). Columns assume a monospace font, so clicks land beside wide (CJK) characters and emoji; there is no horizontal scrollbar (sideways wheel, trackpad and the arrow keys only). A lone CR is not a line break. Only UTF-8 is decoded; legacy encodings show replacement characters. The SIGBUS risk of a mapped file is reduced, not removed: if another program truncates the file between the `fstat` check and a read in the same frame, the process is killed.

### Needs a visual check by the owner

I could not take screenshots or click on this run, so none of this has been seen: the rows, the gutter and its `~` and continuation markers, the lock in the tab title, the status bar text, the scrollbar thumb, dragging it and clicking the track, how wheel and trackpad scrolling feel, the keys, the find field (`cmd-f`, Enter, shift-Enter, Escape) and the match colours in the light and dark themes, drag selection and `cmd-c`, the go-to-line highlight, the notices (counting lines, searching, not found, reloaded), the UTF-16 message, the colours of the visible rows, the confirmation of File: Open in Editor Anyway above 256 MB (not run at all), the refusal dialogs, and what a screen reader or other accessibility client gets from the viewer. Also never run: a clean editor tab whose file grows past the threshold on disk turning into a viewer tab (written, not exercised). Everything above comes from the in-process benchmarks, the self-tests, `bench/startup`, `/usr/bin/time -l` and the unit tests.

### Checked after the merge

On a 1,054 MB, 29,824,410-line file (sqlite3.c repeated 110 times), in the merged build with real input: the window opened with the lock icon, the read-only status bar and coloured text; RSS was 121 MB 4 s after launch; dragging the scrollbar thumb landed on line 15,844,223 with correct colours at once; cmd-down went to the last line and cmd-up back to line 1; arrow keys scroll. Benchmarks (no UI): first frame 222 ms after start, full line index 22 ms, a search for a string whose first match is 1 MB in took 33 ms, and a sweep through the whole file ran 601 frames at a median of 8.33 ms (p95 8.37 ms, one 85 ms frame) with RSS 149 MB. Not seen on screen: the find field and the other `cmd`+letter keys (cmd-f, cmd-g, cmd-c). With the Zhuyin input source selected, the automation's `cmd`+letter chords did not reach nanosub at all (the same cmd-f did nothing in a normal editor tab), so this is untested rather than known to work; the search itself is covered by the unit tests and the benchmark above.

## Custom key bindings

`Preferences: Open Key Bindings` opens `~/Library/Application Support/nanosub/keymap.json` (created with commented examples; `NANOSUB_KEYMAP_FILE` overrides the path). It is a JSON array of `{"keys": "cmd-shift-x", "command": "File: Save"}`: `command` is the title of any palette command, in any case, so everything in the command palette can be bound; `null` unbinds the keys (for example `{"keys": "cmd-s", "command": null}`); an optional `"context"` limits a binding to a key context such as `Input`. Key names are gpui's (`cmd`, `ctrl`, `alt`, `shift`, `f6`, `pageup`...) and a space makes a chord (`cmd-k cmd-b`). The bindings are added after the built-in ones, so they win. The file is read at start only (restart to apply a change), a bad entry is reported on stderr as `nanosub: keymap.json: binding 3: ...` and skipped while the rest apply, and the shortcut column in the palette still shows the built-in keys. Verified with real input: with `f6` bound to `file: new` two presses opened two new tabs, `f9` bound to Open Key Bindings opened the file, and a bad entry in the same file was reported without affecting them; 4 unit tests cover the parser. Not checked on screen: `null` unbinding and `context` (the parser tests cover them, gpui's `NoAction` is what unbinds), and letter chords like `cmd-shift-x` because the automation's `cmd`+letter keys did not arrive under the Zhuyin input source. Not done: bindings to actions with arguments, such as Sublime's `insert` snippets or `run_command` with parameters.
