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
| cmd-f | Find in the file (gpui-kit's find panel: match count, previous and next, `Aa` for case-sensitive) |
| cmd-alt-f | Replace in the file: the same panel with a replace field, Replace (one, then the next) and Replace All |
| cmd-shift-f | Find in project (text, or `re:` regex; add `case:` and `word:`; up to 200 matches; Enter opens the match at its line) |
| cmd-k cmd-b | Toggle the sidebar file tree |
| cmd-b, cmd-shift-b | Run the first build system, choose one (see Build systems) |
| f4, shift-f4 | Jump to the next, previous error in the build output |
| ctrl-cmd-shift-f | Toggle distraction-free mode (only a centred column of text) |
| ctrl-. , ctrl-, | Jump to the next, previous changed block (see Change markers) |
| cmd-shift-t | Reopen the most recently closed tab |
| cmd-alt-1, 2, 3, 5, 8, 9 | Layout: single, 2 columns, 3 columns, 2x2 grid, 2 rows, 3 rows (see Split panes) |
| ctrl-1 to ctrl-4, f7, f8 | Focus group 1 to 4, the previous, the next group |
| ctrl-alt-1 to ctrl-alt-4, shift-f7, shift-f8 | Move the active tab to group 1 to 4, the previous, the next group |
| cmd-, | Show or hide the settings screen (Preferences: Open Settings File (JSON) opens the file itself) |
| cmd-q | Quit (the session is saved, so it does not ask) |

A dot after a tab title means unsaved changes. Quitting or closing the window saves the session (every tab, unsaved and untitled text in full, cursor positions, the active tab) to `~/Library/Application Support/nanosub/session.json` and the next start restores it, then opens any files given on the command line; it is also written every 30 seconds. Only if the session file cannot be written does quitting fall back to asking about unsaved tabs. Files that cannot be read or written show an error dialog. Each tab has a close button (an unsaved tab asks first). `cmd-alt-up` and `cmd-alt-down` add a cursor above or below. A status bar shows line and column (with the selection length), line ending, encoding and syntax. In the palettes, up and down (or ctrl-p and ctrl-n) move the selection, Enter accepts, Escape or clicking away closes. Not there yet: drag to reorder tabs (gpui-kit's `Tab` has no drag support), a minimap, snippets, regex in the file-level find bar, multiple windows, and Sublime's own `.sublime-color-scheme` files. Saving under a new extension re-applies syntax highlighting (compiles; not exercised). Escape closing a prompt, cmd-q and `--wait` being released by closing the tab (rather than quitting) have never been checked with real input, because the test tool cannot send Escape or cmd-q.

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

`NANOSUB_SELFTEST=1` runs a scripted sequence (open extra files from `NANOSUB_SELFTEST_FILES`, new tab, insert text, previous and next tab, close) through the same methods the key bindings call and prints the tab state after each step. `NANOSUB_SELFTEST_DIALOG=1` finishes by opening the file dialog. Other self-tests are described in their sections, the newest being `NANOSUB_SELFTEST_THEMES` (Themes and fonts).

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

Goto Anything lists the files under the nearest ancestor of the active file that has a `.git` directory (otherwise that file's directory, otherwise the working directory), at most 20,000 files and 10 levels deep, skipping `.git`, `.svn`, `.hg`, `CVS`, `.Trash`, `.DS_Store` and `target`, `node_modules`, `build`, `dist` (other dot files were skipped too until the sidebar work; see Sidebar). The match is a case-insensitive subsequence with bonuses for consecutive letters and path-segment starts. Verified with real input on a five-file test project: the list excludes `target/`, `rs` narrows to the two Rust files, up and down move the highlight, `todo:2` opens `notes/todo.txt` at Line 2, Column 1, and the command palette run from `tab` + down + Enter performed Previous Tab. Text goes through gpui-kit's `Input` (so input methods work), and up, down and Escape are rebound for it with the key context `Prompt > Input`, which overrides the input's own bindings. Escape is the one thing I could not verify: the key tool's Escape never reaches nanosub (even when the prompt was open), so closing with Escape is written but untested; clicking away was verified for the go-to-line prompt.

## Find in project

Same palette, same project root as Goto Anything. Verified with real input: `LINE` matched `second line` and `third line` in `notes/todo.txt` (case-insensitive), down selected the second hit and Enter opened the file at Line 3. A query starting with `re:` is a regular expression (case-insensitive, Rust `regex` syntax; an invalid one shows the error in the list). Verified with real input: `re:ba[rz] =` matched only lines 2 and 3 of a three-line file and `re:(` showed `unclosed group`. Limits: no whole-word toggle, no case toggle, files over 2 MB and non-UTF-8 files are skipped, the scan stops after 64 MB or 200 hits, and it runs synchronously on every keystroke once the query has two characters, so a very large project would stutter; I did not measure that.

## Sidebar

`cmd-k cmd-b` (or View: Toggle Sidebar in the command palette) shows a 240 px tree of the same project files as Goto Anything, laid out like Sublime's: a FOLDERS heading, a row for the project folder itself (click it to fold the whole tree), then folders before files at every level in case-insensitive order, with chevrons and folder and file icons (gpui-kit's component icons, which needed the app to register `gpui_kit::assets::Assets`; before that every icon was blank). The folders that contain the active file start open and the active file is highlighted.

Right-click a row for its menu:

- **New File…** and **New Folder…** in the clicked folder (or the clicked file's folder). A box at the top right asks for the name; a relative path such as `sub/name.rs` also makes the folders on the way. The new file opens in a tab. Absolute paths, `..` and names that already exist are refused with a dialog.
- **Rename…** (not on the project folder): the box starts with the current name; a relative path moves the item within its folder. Nothing is replaced, except that a change of letter case only goes through. Tabs of the file, or of files inside a renamed folder, follow it to the new path and keep their unsaved edits; the syntax is re-picked from the new extension. A tab in the large-file viewer is reopened at the new path.
- **Delete File / Delete Folder** (not on the project folder) asks first, then moves the item to the Trash with macOS's `/usr/bin/trash` (macOS 15 and later), so Finder's Put Back restores it. Tabs of what went away close if they have no unsaved changes; tabs with unsaved changes stay open.
- **Reveal in Finder** and **Copy Path**.

After each operation the file list is read again and the git badges refreshed. Dot files are now listed (`.gitignore`, `.github/` and so on), here and in Goto Anything and find in project; only `.git`, `.svn`, `.hg`, `CVS`, `.Trash` and `.DS_Store` are left out, as in Sublime's default exclude patterns, and `.gitignore` still applies.

Checked: 5 unit tests in `src/sidebar.rs` (tree order and folding, a folder with no files, names kept inside the folder, create and rename refusing to overwrite plus a case-only rename, paths moved with their folder) and the updated file-list tests. On screen in a test build with a scratch project: the tree showed the root row, icons and `.gitignore`; New File in `src` made `util.rs` and opened it; Rename of that open, edited file to `helpers.rs` moved the tab with its unsaved text; New Folder on the root showed the empty `assets` folder; Delete File on the open, clean `main.rs` asked, moved it to the Trash and closed its tab; Rename of the folder `docs` to `notes` kept `notes.txt` inside it. The first Delete run found that `/usr/bin/trash` does not accept `--` (it reported a failure after trashing the file); that is fixed. Limits: no drag and drop, no multi-select, no Duplicate, no Undo; Escape in the name box is untested (the tool cannot send it), clicking away cancels.

## App icon and bundle

<img src="assets/icon/nanosub-256.png" width="128" alt="nanosub icon: a white lower-case n and an apricot caret on a Nord-blue rounded square">

`assets/icon/nanosub.svg` is the icon: a white lower-case n with a caret beside it, on a Nord-blue gradient (the colours come from the Foxberry palette, see Themes and fonts). `assets/icon/make-icns.sh` renders it at 16 to 1024 px with AppKit (`render.swift`, no other tools needed) and packs `nanosub.icns` with `iconutil`; run it again after editing the SVG. `scripts/make-app.sh` builds the release binary and wraps it in `target/release/nanosub.app` (bundle id `dev.local.nanosub`, the icon, ad-hoc signed); `--no-build` skips the cargo build. The bare binary still works as before and has no icon. Checked on screen: the bundle launched with scratch settings and session files and the Dock showed the icon. Not checked: the Finder icon at every size, and the command-line client and `-w` started from inside the bundle.

## Settings

`cmd-,` (or Preferences: Open Settings) shows the settings screen described below; Preferences: Open Settings File (JSON), or the screen's "Open settings.json" button, opens `~/Library/Application Support/nanosub/settings.json` in a tab, creating it with the defaults if it is missing; `NANOSUB_SETTINGS_FILE` overrides the path. Keys: `font_size` (6 to 72, null keeps the theme size), `font_family`, `tab_size` (1 to 16, default 4), `translate_tabs_to_spaces` (default true), `word_wrap`, `line_numbers`, `show_whitespace`, `trim_trailing_white_space_on_save`, `ensure_newline_at_eof_on_save`, `default_line_ending` (`lf` or `crlf`, for new and empty files), `detect_indentation` (default true), `mini_diff` and `auto_complete` (both default true; they apply to tabs opened afterwards), `parallel_parse` (default true, see Large files), `hot_exit` (default true; false asks about unsaved tabs on quit and does not restore a session), `large_file_threshold_mb` (default 16; files this size or larger open in the read-only viewer described under Huge files, 0 turns the viewer off), `sidebar_on_right`, `open_tabs_after_current` (default true; false puts new tabs at the end of the tab bar), `theme` (`light`, `dark`, `system`, `foxberry` or `foxberry-contrast`, default light; see Themes and fonts), `theme_file` (a colour scheme, see below), `vi_mode` (default false, see Vi mode), `minimap` (default false, see Minimap). Unknown keys and wrong types are ignored. Saving the settings file inside nanosub re-applies it to every open tab at once. Verified with real input: a file with `font_size` 22 and `show_whitespace` true started with the larger font and `·` marks for spaces; opening the file with cmd-, and saving `{"font_size": 12, "show_whitespace": false}` made every tab smaller immediately. Not checked: `font_family`, `word_wrap`, `tab_size` and `translate_tabs_to_spaces` by eye (they go through the same apply path); editing the file outside nanosub does not reload it until the next start. With `theme` set to `dark` the editor, tab bar and status bar are dark and the syntax colours switch to a palette for dark backgrounds (checked on screen with a three-line Rust file). `system` and switching live after saving the settings file were not checked. (Live switching through the palette is now checked: see Themes and fonts.)

## Measurements after the feature work

Same machine, screen unlocked, release build with tabs, status bar, session restore, palettes, sidebar and settings: binary 8.66 MB; window on screen 351 and 357 ms on warm runs (the first run after a build took 864 ms with a cold cache); RSS 94 to 95 MB 4 s after start; scroll benchmark on the 40,000-line file, 3 runs, median 8.33 ms every time, p95 8.37 ms, p99 8.4 to 9.2 ms, 3 to 4 frames over 1.5x the median, worst frame 60 to 65 ms (earlier runs: 75 to 77 ms; I did not look at which frame it is). Save fidelity re-run on all ten fixtures including both UTF-16 files: byte-identical after an unedited save. Sublime Text numbers in the first table were not re-measured.

## What is still missing compared with Sublime Text

Multiple selections and column select, block and per-language folding controls beyond what gpui-kit's editor offers, multiple windows, snippets and completion, regex find and replace across files, build systems and themes (a plugin API now exists: see Plugins). This prototype only claims the features listed in the sections above, and several of those were checked only partly (see each section's "not verified" notes).

## Already in gpui-kit's editor

Checked with real input: `cmd-f` opens the editor's own search bar, and typing `foo` highlights all three matches in a three-line file and shows `1/3`. Multi-cursor works: with the cursor at the start of line 1, `cmd-alt-down` twice and typing `X` put an `X` at the start of all three lines. The search bar shows only a find field in the state I saw (no replace field appeared after `cmd-f`), so I do not claim replace; whether another shortcut reveals it, and whether `Escape` collapses extra cursors, I did not check.

## Replace in project

`cmd-shift-h` (or Find: Replace in Project): type `find => replacement`. `find` is plain text (case-insensitive, replaced literally) or starts with `re:` for a regular expression whose replacement can use `$1`. The list shows a summary row (`Replace N match(es) in M file(s)`) and then every changed line as it would read after the change. The selection starts on the first preview row, so a stray Enter only opens that match; writing needs a deliberate Up to the summary row and Enter. Files open in a tab are skipped (so unsaved text is never overwritten) and are named in the result dialog; files over 2 MB and files that are not valid UTF-8 are not touched. Line endings are kept per line.

Verified on a scratch project with real input and a byte comparison afterwards: `foo => qux` previewed 7 matches in 4 files; Enter on the summary row reported `Replaced in 3 file(s)` and skipped the file that was open; `a.txt` (CRLF) kept its CRLF, `b.txt` (no trailing newline) still had none, `sub/c.txt` changed, the open file and the non-UTF-8 file were byte-identical to before. Not tested: regex replacement with `$1`, an empty or very large match count, files that changed on disk between preview and apply (the preview text is what gets written), and undo (there is none; use version control).

## Find and replace in open files

Notepad++'s Find All and Replace All in All Opened Documents, as **Find: Find in Open Files** and **Find: Replace in Open Files** (palette only, no default keys). They take the same input as Find in Project and Replace in Project (`re:`, `case:`, `word:`, `find => replacement`) but search the text of every editor tab as it is in the editor: unsaved edits count and untitled tabs are included, in tab-bar order. Large-file viewer tabs are left out. Rows are labelled with the path inside a project folder (or the tab's name) and the line, and Enter on one goes to that tab and line. Replace previews each changed line; Enter on the summary row (one move up, as in Replace in Project) puts the new text into each tab as one undo step and marks it unsaved. It writes nothing to disk, and the cursor in each tab keeps its line and column. The manual does not say whether Notepad++ saves after Replace All or includes new documents; leaving the tabs unsaved and including untitled ones is my choice.

Checked by three unit tests (rows and their tab targets, an untitled tab, `case:`, a broken pattern, the replace plan with CRLF kept, the summary count, no matches, a query without `=>`; the cursor's line and column) and on screen with F8 and F9 bound in a scratch keymap. With `one.txt`, `two.txt` (` apple pie` typed and unsaved) and an untitled tab holding `apple untitled`, searching `apple` listed five rows, including `pear apple pie` from the unsaved text and `untitled 1:1`. Enter on `two.txt:2` went to line 2. `apple => kiwi` previewed 5 matches in 3 tabs, and applying it changed all three, including `one.txt`, which was not the active tab and got its unsaved dot. cmd-z in `one.txt` brought back both lines at once, and `od -c` showed both files unchanged on disk (CRLF kept in `two.txt`). Not checked: viewer tabs being left out, and more than 200 rows.

## Phase 1 items built so far

Checked by bytes through the self-test save path (`bench` fixtures in a scratch folder): with `trim_trailing_white_space_on_save` and `ensure_newline_at_eof_on_save` on, `x  \ny\t\n` became `x\ny\n`, a CRLF file without a final newline got `\r\n` added and lost its trailing spaces, a file without a newline got `\n`, an empty file stayed empty. The buffer is rewritten to match (`set_value` does not emit a change event, which I checked, so the tab is not marked unsaved) and the cursor position is restored; undo history after such a save was not checked. `sidebar_on_right` and `cmd-shift-t` (reopen the last closed file, skipping files that are open again or gone) were checked with real input. `hot_exit` false and the 30-second session autosave were not run.

## Line endings when you type

Found with real input and fixed: pressing Enter in a CRLF file inserted a bare `\n`, so saving gave `line one\nNEW\r\nline two...` (mixed endings, no warning). Now a file that was consistently CRLF when opened has every bare `\n` turned into `\r\n` on save (so typed and pasted line breaks match), and the buffer is rewritten to match. Checked with real input and a byte comparison: Enter plus typing in a CRLF file saved as `line one\r\nNEW\r\nline two\r\nline three\r\n`, and in an LF file as `a\nZ\nb\n`. Files that were Mixed or CR-only when opened are not normalized, and there is still no command to convert a file's line endings.

## Indentation and line-ending commands

When a file is opened its indentation is guessed from the first 1,000 lines (tabs if more lines start with a tab than a space, otherwise the most common step of 2, 3, 4 or 8 spaces between consecutive indented lines) and used for that tab instead of `tab_size`; `detect_indentation` false turns it off. The command palette has Edit: Convert Line Endings to LF / CRLF and Convert Indentation to Spaces / Tabs (leading whitespace only, using the detected or configured tab size); each marks the tab as unsaved. Checked with real input and a byte comparison: Tab at the start of a line in a file indented by 2 spaces inserted 2 spaces; in a tab-indented file the conversion to spaces produced 4-space columns; Convert to CRLF changed an LF file to CRLF, showed `CRLF` in the status bar and saved `p\r\nq\r\n`. Not checked: `default_line_ending` crlf on a new untitled file, conversion to tabs, undo after a conversion, and a file whose guess is wrong (mixed tabs and spaces).

## Phase 2 items built so far (without the Goto Anything and Find docs)

- Project file lists (Goto Anything, find, replace, sidebar) now come from `git ls-files --cached --others --exclude-standard` when the project root has a `.git` and the `git` binary works, so `.gitignore` (including nested ones) is respected; otherwise the old directory walk is used. Dot files were hidden then (they are listed now, see Sidebar). Covered by a unit test that makes a real repository with an ignored file and an ignored folder.
- With nothing typed, Goto Anything lists the most recently used files first (checked with real input: after opening `lib.rs` then `README.md`, the list started with `README.md`, `src/lib.rs`). A typed query is still ordered by match score only.
- Find and replace accept prefixes in any combination: `re:` regular expression, `case:` case-sensitive, `word:` whole word (for example `word:case:foo`, `re:word:fo+`). A prefix with nothing after it shows a message instead of matching every line. Checked with real input: `word:fo` found nothing, `word:case:foo` found the three `foo` lines, `case:FOO` found nothing.
- `cargo test --release` now runs 10 unit tests (fuzzy scoring, indentation detection and conversion, trailing white space, line-ending classification, encodings including UTF-16 and BOM, find prefixes, replace planning with CRLF and non-UTF-8 files, git and plain file lists). `gpui_kit::*` shadows `#[test]`, so the tests use `#[core::prelude::v1::test]`.

Not built from phase 2: Goto Anything's prefix modes (symbol, word, line), file preview, context lines for find-in-files.

## Files changed outside nanosub

Every two seconds each tab's file is compared (modified time and size) with what nanosub last read or wrote. A tab with no unsaved changes is reloaded in place (cursor kept; encoding and line-ending label refreshed). A tab with unsaved changes gets a warning sign in the tab and window title, and saving it first asks `<path> changed on disk` with Cancel (the default) or Overwrite; the self-test and the save path used by every other feature go through the same check. Checked with real input and the files on disk: an external write to a clean tab showed the new text within a few seconds with no unsaved marker; after typing in the tab and writing the file again from outside the warning sign appeared, cmd-s showed the prompt, Cancel left the outside version on disk untouched, and a second cmd-s with Overwrite wrote the tab's text and cleared the warning. Not handled or not checked: a file deleted while open (a clean tab is kept and a save recreates the file, which I did not run), a restored session whose dirty tab's file changed while nanosub was closed (the tab is compared against the file as it is at restore time, so no warning appears), undo history after an automatic reload, and many tabs on a slow network disk (the check is two `stat` calls per tab on the UI thread).

## Monitoring a file (tail -f)

**File: Toggle Monitoring (tail -f)** (Notepad++'s Monitoring, palette only) makes the active tab read-only and follows its file: on the two-second check for outside changes, a changed file is read again and the cursor goes to the end, with the last line on the bottom edge (the space below the last line is turned off while monitoring). The status bar shows "Monitoring (tail -f), read-only". Run the command again to stop. Typing is refused by the editor, and Toggle Comment, the line, sort and case commands, the Column Editor and the two conversions show a dialog instead. Replace in Open Files leaves monitored tabs out. It is refused for a tab with unsaved changes, an untitled tab and a large-file viewer tab. Not kept in the session.

Limits: each change reads the whole file again (fine for logs of a few megabytes), and a file that grows past `large_file_threshold_mb` moves to the large-file viewer, which stops the monitoring. A background tab is reloaded too and scrolls to the end when shown, but I did not check that by eye. The manual does not say how Notepad++ scrolls or how often it checks, so the end-following and the two-second interval are my choice.

Checked on screen with F8 bound in a scratch keymap, on a 60-line log. Turning it on with the cursor at the top jumped to line 61 with line 60 at the bottom. 40 lines appended from a shell loop showed up within the check, with the cursor on line 101 and line 100 at the bottom; 60 more went to line 121. Typing `x` and Backspace changed nothing, and Sort Lines (F9) showed the refusal. After toggling off, `y` was typed. Two bugs were found and fixed on the way: the first scroll used the layout from before the reload and stopped at line 82, and gpui-kit's editor element resets the read-only flag on every render, so it is now passed to the element. No unit test: the logic is the reload path plus flags, checked in the GUI. Not checked: the refusals for unsaved, untitled and viewer tabs; a deleted and recreated file; a background tab.

## Other encodings

A file that is not valid UTF-8 and has no UTF-16 mark now opens (it used to be refused), read as windows-1252, in which every byte maps to a character and back, so opening and saving such a file never changes its bytes. The window title and status bar show the encoding. File: Reopen with Encoding (command palette) re-reads the active tab's file from disk as UTF-8, UTF-16 LE/BE, Windows 1250/1251/1253/1252, ISO 8859-1 (same table as 1252), KOI8-R, GBK, GB18030, Big5, Shift JIS, EUC-JP or EUC-KR; decoding is strict (malformed bytes are an error, never a replacement character), and it is refused while the tab has unsaved changes. Saving writes the tab's encoding; if the text contains a character that encoding cannot hold, the save is refused with a dialog instead of writing `?`. The encoding is stored in the session.

Checked: 11 unit tests (round trip of arbitrary bytes through the fallback, GBK and Shift JIS, strict decoding, refusal of unencodable text). Checked with real input: a GBK file opened as garbled windows-1252, Reopen with Encoding then GBK showed the Chinese text correctly with `GBK` in the title and status bar, and after cmd-s the file was byte-identical to the original. Not checked with real input: Shift JIS and the other listed encodings, the refusal dialog, a session restored with a non-UTF-8 tab, and no automatic detection (a GBK file always opens as windows-1252 until you reopen it). The earlier note that undecodable files are refused no longer holds.

## Command line and a single running instance

A folder argument (`nsub .`, `nsub ~/src/lib`) adds the folder to the project instead of failing to open it as a file; see Project folders. `-w` waits only for files, never for folders.

`nanosub file:12:5 other.txt` opens the files in the nanosub that is already running (and brings it forward), or starts one if none is. `file:12` and `file:12:5` jump to that line and column; a real file whose name ends in `:12` is taken literally. `-w` (`--wait`) does not return until every file named has been closed in nanosub, or nanosub quits, so `EDITOR="nanosub -w"` is meant to work for `git commit`. Running `nanosub` with no files just brings the running instance forward. The instance listens on a Unix socket at `~/Library/Application Support/nanosub/nanosub.sock` (`NANOSUB_SOCKET` overrides it; paths over 100 bytes, a macOS limit, fall back to `nanosub.sock` in the per-user temporary directory). The self-test and the scroll benchmark never use the socket.

Checked: 12 unit tests (argument parsing, including a real file named `log:12`); an end-to-end run where a client started from a shell handed `b.txt:2:3` to the running app and returned in under a second, and the app's saved session then listed `b.txt` as the active tab with the cursor at line 2, column 3 (read from the session file, not a screenshot); a `--wait` client stayed blocked and returned with status 0 once the app quit. Found on the way: my first attempt used a socket path longer than macOS allows, `bind` failed, and the client then started a second full instance and hung, which is why the fallback path exists; a failed `bind` is still silent (the app just runs without a socket). The visible result and the release of a `--wait` client on closing the tab were later checked through `nsub` (below); `git commit` with `EDITOR` set is still not checked end to end. No protection against another user's process writing to the socket beyond its location in the user's own directory.

### The `nsub` command

`nsub` is the command to use from a terminal, like Sublime's `subl`. It is the same binary under another name (a symlink): started as `nsub` it only ever hands files over and never turns into the editor in your terminal. With nanosub running it passes the files (`file`, `file:line`, `file:line:column`, relative to the current folder) to it, brings it forward and returns at once. With none running it starts `nanosub.app` in the background through LaunchServices (or, for a binary outside a bundle, the binary in its own process group), with the files on its command line so no empty tab is added, and returns. `-w` waits until every file named has been closed, so `EDITOR="nsub -w"` works; with no instance running it first starts one, then asks it for the same files again once its socket answers, which only registers the wait. `nsub` alone brings nanosub forward (or starts it). `-h` prints the usage and `-v` the version (the main binary accepts both too). `NANOSUB_*` variables, such as test socket and session paths, are passed on to an instance it starts.

Installing: `scripts/make-app.sh` puts the symlink at `nanosub.app/Contents/SharedSupport/bin/nsub`, and `scripts/install-nsub.sh [app] [directory]` links it into the first writable directory on `PATH` among `/usr/local/bin`, `/opt/homebrew/bin`, `~/.local/bin` and `~/bin` (the app defaults to `/Applications/nanosub.app`, then this checkout's `target/release/nanosub.app`). Without the bundle, `ln -s "$PWD/target/release/nanosub" ~/bin/nsub` does the same for the bare binary.

Checked end to end with the bundle, scratch socket, session and settings files, and `nsub` installed by the script into a scratch folder: with no instance running, `nsub a.txt:3` returned in 0.5 s, nanosub.app started with only `a.txt` open and the cursor on line 3 (an earlier version, which started the app first and sent the files after, also added an empty untitled tab, hence the command line); with it running, `nsub b.txt:2:6` returned in 0.01 s and the window came forward on `b.txt` at line 2, column 6; `nsub -w b.txt` stayed blocked until the `b.txt` tab was closed with its close button and then returned with status 0, both with nanosub already running and with nanosub started by that same command. 1 new unit test (the name check, finding the bundle, turning requests back into arguments). Not checked: `git commit` with `EDITOR="nsub -w"`, the install script's automatic choice of directory on a clean machine, and `nsub` on a folder (it opens it like a file, which fails; there is no folder-as-project yet).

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

## Sidebar follows the disk

Every six seconds, with the git badges, each sidebar folder's file list is read again on a background thread, and the tree is rebuilt only if the list changed; open folders stay open. Files and folders made, deleted or renamed outside nanosub (a terminal, Finder, `git checkout`) therefore show up within a few seconds. Folders with no files are listed too, now from the disk rather than only when made with New Folder: in a git work tree from `git ls-files --others --directory --exclude-standard` (ignored folders stay out; git names only the top of a chain of empty folders, so the folders inside it are walked), elsewhere by walking the folder with the same skips as the file list. A project's `exclude_patterns` apply to them. Goto Anything already read the files afresh each time it opened.

Checked: 2 unit tests (empty folders with and without git, including a chain, an ignored folder, an excluded folder and `node_modules`; a tree that gains a file and an empty folder, then loses a file and the folder, with its open folder kept open). On screen in a test build: with the sidebar open, a new `src/b.rs`, a renamed `README.md` → `NOTES.md` and an empty `assets/icons` made in a shell all appeared within one refresh (about six seconds), `assets` expanded to show `icons`, and deleting `src/a.rs` and the empty folders in the shell removed them from the tree. Limits: up to six seconds of delay (polling, no file-system events), and a very large work tree costs one `git ls-files` and one `git status` per folder every six seconds.

## Editing commands

These act on the active selection (gpui-kit cannot list extra cursors), each as one undo step.

- **Edit: Toggle Comment** (`cmd-/`) puts the language's line comment (`//`, `#`, `--`, `;`, `%` and so on, chosen by file extension) in front of every non-blank line the selection touches, at the shallowest indent, or takes it off when all of them already have it. A selection that ends at the start of a line leaves that line out. CSS and HTML, which have only block comments, get the lines wrapped in one. **Edit: Toggle Block Comment** (`cmd-alt-/`) wraps the selection, or the current line's text, in `/* */` or `<!-- -->`, or unwraps it. Plain text and unknown extensions are left alone. Checked: 4 unit tests (indent, blank lines, a cursor that stays on its character, CRLF, CSS, HTML, block wrap and unwrap); on screen with the commands on F5 and F6: a cursor line, three selected lines (one being `}` at column 0, so the comment went at column 0) and back, and a block comment on and off.
- **Line operations** (Sublime's keys): **Edit: Duplicate Line** (`cmd-shift-d`) copies the selection after itself, or the cursor's line below it with the cursor on the copy; **Edit: Delete Line** (`ctrl-shift-k`) deletes the lines the selection touches; **Edit: Swap Line Up** and **Down** (`ctrl-cmd-up`, `ctrl-cmd-down`) move those lines past the neighbouring line, the selection moving with them; **Edit: Join Lines** (`cmd-j`) joins the selected lines, or the cursor's line and the next, replacing each break and the following indent with one space. CRLF endings stay with their line slots. Checked: 3 unit tests (CRLF, last line without a break, the first and last line, several lines); on screen with the commands on F-keys: duplicate, swap down, swap up, delete, and join twice turning `fn a() {` / `    x();` / `}` into `fn a() { x(); }`.
- **Sorting and filtering lines**: **Edit: Sort Lines** (`F5`, ignoring case, ties keep their order), **Edit: Sort Lines (Case Sensitive)** (`ctrl-F5`), **Edit: Reverse Lines**, **Edit: Remove Duplicate Lines** (keeps the first) and **Edit: Remove Empty Lines** (also lines of only spaces and tabs) work on the selected lines, or on the whole file when nothing is selected. Checked: a unit test (case, ties, a part of the file, CRLF, nothing to do); on screen with the real `F5` and the others on F-keys: duplicates, empty lines, sort and reverse on a six-line list.
- **Case**: **Edit: Convert Case: Upper Case** (`cmd-k cmd-u`), **Lower Case** (`cmd-k cmd-l`), **Title Case** and **Swap Case** change the selection, or the word under the cursor; a selection stays on the changed text even when it grows (`ß` becomes `SS`). Checked: a unit test; on screen with the commands on F-keys: upper case on the word under the cursor (`foo_bar`), then title, swap and lower case on a selected line.
- **Brackets and expanding the selection**: **Goto: Jump to Matching Bracket** (`ctrl-m`) goes from just before a bracket to just before its match and back, from just after one to just after its match, and from anywhere else to the closer of the enclosing pair. **Selection: Expand Selection to Brackets** (`ctrl-shift-m`) selects what is inside the enclosing `()`, `[]` or `{}`, then the brackets too, then the next pair out. **Expand Selection to Line** (`cmd-l`) selects the line with its break and adds the next line on each press; **Expand Selection to Indentation** (`cmd-shift-j`) selects the run of lines indented at least as deep as the cursor's. Brackets inside strings and comments are counted too (there is no parse). Checked: 2 unit tests; on screen with the commands on F-keys: three presses of Expand to Brackets in `f(1, [2, 3])`, a jump from inside an `if` to the function's closing brace and back to its opening one, indentation on a nested line and two presses of Expand to Line.
- **Find next without the panel**: **Find: Use Selection for Find** (`cmd-e`) makes the selection, or the word under the cursor, the search text and highlights its matches (with the find panel open, the panel takes it up). **Find: Find Next** (`cmd-g`) and **Find: Find Previous** (`cmd-shift-g`) select the next or previous match from the selection, wrapping around, using the panel's text (or the one `cmd-e` set) and its case setting; the panel's `n/m` follows. **Find: Incremental Find** (`cmd-i`) opens the find panel, which already searches as you type. Checked: a unit test (wrapping both ways, case folding, a non-ASCII word); on screen with the commands on F-keys in a 62-line file: `cmd-e` on `foo` then Find Next jumped to `Foo` on the last line (scrolling there), wrapped back to line 1, and Find Previous wrapped to the end; with text typed in the panel, Find Next and Previous moved between `filler 5` and `filler 50` with the counter showing 1/11, 2/11, 1/11.
- **View: Set Syntax...** lists every bundled grammar (Plain Text first, then by name) and highlights the active tab with the one picked; the status bar shows its name and Toggle Comment uses its comment markers. The choice stays with the tab through saving, renaming in the sidebar and the session, and is dropped when it matches what the extension picks anyway. Status-bar names for extensions nanosub has no name for now come from the grammar (`pl` shows Perl). Checked: a unit test (order, Plain Text first, every key finding its grammar, names); on screen: a Rust snippet in `syn.txt` turned coloured after choosing Rust, Toggle Comment put `//`, saving kept Rust, and closing the window and starting again restored Rust from the session.
- **Edit: Column Editor...** (Notepad++'s Column Editor, palette only) asks for what to put on each line the selection touches, or on every line from the cursor's to the end of the file when nothing is selected (an empty line after the final line break is left out). The text goes in at the selection start's column, counted in characters (a tab counts as one, not as its width), and shorter lines are padded with spaces first. Typed text is inserted as it is; `num:START,STEP,REPEAT` inserts numbers (STEP defaults to 1 and 0 repeats the number; REPEAT, default 1, is how many lines share each number), `num0:` pads them with zeros to the widest one, and a `0x`, `0o` or `0b` prefix on START counts in hex (upper case), octal or binary. The prompt's row shows how many lines and which column, with the first values. One undo step. Not built: Notepad++'s leading spaces and lower-case hex, and acting on an option-drag column block (gpui-kit cannot list the block's cursors, so only the main selection counts). Checked by two unit tests (the number syntax with steps, repeats, negative numbers, zero padding and the three bases, errors; columns, padding, CRLF lines, tabs, accented and CJK characters, no selection) and on screen with an F8 binding in a scratch keymap: a selection from line 1 column 3 into line 4 and `num0:9` gave `al09pha`, `be10`, `\tg11amma`, `de12lta`, and cmd-z took all four back at once; with no selection and `|`, lines 2 to 5 got the bar and the empty last line did not.
- **Saving and closing several tabs**: **File: Save All** (`cmd-alt-s`) saves every tab with unsaved changes that has a file (untitled tabs are left alone, as each would need a Save As dialog). **File: Close Other Tabs**, **Close Tabs to the Right** (both within the active tab's group) and **Close All** are in the palette and, with Close, in a right-click menu on each tab's title. Saved tabs close at once; if some have unsaved changes, one dialog offers Discard, Keep Unsaved Tabs or Cancel. Checked on screen with four files: two edited tabs written by Save All (checked on disk), Close Tabs to the Right from the menu on the second tab, Close Other Tabs with an unsaved tab answered with Keep Unsaved Tabs (it stayed), and Close All answered with Discard. Not checked: untitled tabs in Save All, a write error during Save All.
- **Where new tabs go**: a tab that opens (a file from anywhere, New, Reopen Closed Tab) goes right after the focused group's active tab, as in Sublime; `open_tabs_after_current` set to false puts it at the end of the tab bar, as before. A file that is already open keeps its place. Default true, which is my memory of Sublime's default and not checked against its settings docs (not obtained, see the ROADMAP). Checked by a unit test of the group bookkeeping (in order when each new tab is the active one, after an earlier active tab, an open tab not moved, the setting off), a settings test (default, the settings file turns it off, a project file and a wrong type cannot), and `NANOSUB_SELFTEST_GROUPS`, whose Reopen Closed Tab step now expects the tab after the active one, run once with the default (0 failures; the session restored in a second process with the same order) and once with the setting false (0 failures, tab at the end); `NANOSUB_SELFTEST` gave the same tab states as before. Not looked at on screen.
- **File: Open Recent...** lists recently used files (most recent first) and then folders added to the window; choosing a file opens it, choosing a folder adds it to the window. Both lists are kept in the session (files that no longer exist drop out) and **File: Clear Recent Items** empties them. Checked: a unit test (order, missing and repeated paths, folder rows); on screen: after closing a tab and the window, the list in the next start held both files and the folder, `b.txt` opened from it, and after Remove All Folders the folder came back from it (the session then listed it under `folders`).
- **Commands on the current file**: **File: Rename...** (the sidebar's rename box, for the tab's file), **File: Reveal in Side Bar** (opens the sidebar if needed and the folders down to the file, which is highlighted), **File: Reveal in Finder**, **File: Copy Path** and **File: Copy Relative Path** (from the project folder holding the file). They are in the palette and in the tab's right-click menu, where they act on that tab. Checked on screen: Reveal in Side Bar opened `src/deep` down to the file, Copy Relative Path put `src/deep/inner.txt` on the clipboard (read with `pbpaste`), Rename turned it into `moved.txt` on disk with the tab and the sidebar following, and the tab menu shows all five. Reveal in Finder is the sidebar's command, not run again here.

## Column selection

Option-drag selects a block: one selection per line, from the column where the press started to the column under the mouse, so typing replaces the same columns on every line. Option-click adds a cursor. `ctrl-shift-up` and `ctrl-shift-down` (Sublime's keys) add a cursor on the line above or below, as do gpui-kit's `cmd-alt-up` and `cmd-alt-down`. The mouse part is gpui-kit's editor, which already did this; nanosub adds the Sublime keys and a check.

Checked: `NANOSUB_SELFTEST_COLUMN=1 NANOSUB_SELFTEST_FILES=<scratch file>` (with scratch settings, session, keymap and socket paths) writes seven lines to the file, finds where line 2 column 8 and line 4 column 12 are drawn, and sends an option-press, a drag with the left button and a release there through the window's real event path, then types `X` through the editor's text input; all three lines had columns 8 to 12 replaced (0 failures; `=keep` leaves the window open). On screen: option-click on a second line and typing `Z` put `Z` at both cursors; `ctrl-shift-down` twice from line 2 and typing `Q` put `Q` at the start of lines 2 to 4. A real option-drag with the mouse could not be done, because the test tool cannot hold a key during a drag. Not built: Sublime's add-to-block (`cmd-option`-drag), subtract (`cmd-option-shift`-drag) and middle-button drag. Lines shorter than the block get a cursor at their end; whether Sublime skips such lines was not checked.

## Find and replace in the file

`cmd-f` (Find: Find...) opens gpui-kit's find panel above the editor; `cmd-alt-f` (Find: Replace..., Sublime's key) opens it with the replace field, Replace and Replace All. The panel's own button switches between the two, and `Aa` makes the match case-sensitive (off by default). The panel was always there; its replace button and toggles were blank because the app did not register gpui-kit's icons (fixed with the sidebar work), and gpui-kit also bound `cmd-shift-f` to this replace panel inside the editor, which beat nanosub's global Find in Project binding. `cmd-shift-f` is now bound to Find in Project in the editor too. In the large-file viewer, Find: Find... opens the viewer's own find bar and Find: Replace... is refused (the viewer is read-only).

Checked: a unit test for the commands and their keys; on screen, with the commands bound to F-keys in a scratch keymap (the Zhuyin input source keeps cmd chords from reaching the app in testing): Replace on `foo` in a three-line file showed both fields and 1/5 matches; `Aa` gave 1/4 (`Foo` left out); Replace changed the first match and moved to 1/3; Replace All changed the rest and kept `Foo`; Find: Find... reopened the panel without the replace row and with case-sensitive still on. Not checked: the real `cmd-f`, `cmd-alt-f` and `cmd-shift-f` keys, and Undo after Replace All. Missing against Sublime: regular-expression, whole-word and in-selection toggles in this panel (gpui-kit's matcher is literal text; project-wide find and replace have `re:`, `case:` and `word:`), preserve case, and Find All / Replace in selection.

## Project folders

A project can hold several folders, as in Sublime. Add one with **Project: Add Folder to Project...** in the command palette (a folder picker, several at once), with **Add Folder to Project…** on a folder row's right-click menu in the sidebar, or from the command line with `nsub some/folder` (`-a` is accepted for `subl` compatibility; there is one window, so a folder is always added to it). Each folder gets its own tree in the sidebar, with its own git badges (each folder may be its own repository), and its root row's menu has **Remove Folder from Project**; **Project: Remove All Folders from Project** empties the list. Goto Anything, find in project and replace in project cover every folder; with more than one folder the labels start with the folder's name (`alpha/src/lib.rs`), and two folders with the same name also get their parent's name (`one/src/a.rs`, `two/src/a.rs`). A file inside two nested folders is listed once. The folders, and whether the sidebar was open, are kept in the session and come back on the next start (folders that no longer exist are dropped). Build systems run in the project folder that holds the active file, else the folder found from the file, else the first project folder.

With no folders added, nothing changes: the project is the folder found from the active file (the nearest `.git` or `.nanosub-project`). Once folders are added they are the project, so a file opened from another repository no longer changes what Goto Anything lists.

Checked: 4 unit tests (labels with one and several folders, same-name folders, nested folders listed once, search and replace across folders, session folders with a missing and a repeated entry, the usage text) and the updated replace test. On screen in a test build with two scratch git repositories that both have a `src` folder: starting with `alpha` given as a `/tmp/...` path (a symlinked form of the real `/private/tmp` path) showed it in the sidebar; `nsub -a beta` over a scratch socket added the second tree; each `lib.rs` showed its own orange `M`; beta's root menu opened at beta and New File there created `beta/notes.md`; `nsub -w beta` returned at once instead of waiting; after quitting, the session held both folders (alpha in its canonical form) and a restart brought back both trees and the open sidebar; Goto Anything for `lib` listed `beta/src/lib.rs` and `alpha/src/lib.rs`; Remove Folder from Project on alpha left only beta. Not done: a `folders` list inside `.nanosub-project` (Sublime's project file holds its folders; here the list lives in the session), more than one window (`-n`), per-folder exclude settings beyond each folder's own `.nanosub-project`, and the folder picker itself was not opened on screen.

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

The status bar shows the git branch of the active file next to the line and column (`Line 1, Column 1    main`): it reads `.git/HEAD` of the nearest work tree, follows a `.git` file that points at the real directory (worktrees, submodules), shows `0123456 (detached)` for a detached head, and re-checks every two seconds, so a checkout in a terminal shows up. `ctrl-cmd-shift-f` (or View: Toggle Distraction Free) hides the tab bar, status bar and sidebar and centres the text in a column at most 900 px wide; pressing it again restores everything. Checked with real input on this repository (branch `main` shown; the toggle hid the chrome and brought it back) and with two unit tests for the branch logic. Not done: branch changes made while the file is not the active tab, a configurable width and the other `draw_centered` and `wrap_width` settings of Sublime's distraction-free mode, and remembering the mode between runs.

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

`"theme_file": "~/path/scheme.json"` in the settings file applies a colour scheme in gpui-component's theme-set format: a JSON object with a `themes` list whose entries have `name`, `mode` (`light` or `dark`), `colors` (interface colours) and `highlight` (`editor.background`, `editor.foreground`, line number colours and `syntax`, a map from highlight names such as `comment`, `keyword`, `string`, `number`, `function`, `type`, `tag`, `property`, `variable` to `{ "color": "#rrggbb", "font_style": "italic", "font_weight": 700 }`). Every theme in the file is applied, later ones win for the same mode, and `theme` still picks light or dark. The format and a full example (`default-theme.json`) are in the gpui-component crate; this is not Sublime's `.sublime-color-scheme` or TextMate `.tmTheme`, which are not read. A file that is missing or does not parse is ignored without a message. Note that gpui-component 0.11 does not actually read `editor.background`, `editor.foreground` or the line-number colours from `highlight` (see Themes and fonts); set the interface `background` and `foreground` colours instead. Checked with real input: a scheme copied from the default and changed to red comments, magenta keywords, orange strings and teal numbers showed exactly those colours in a Python file. Not checked: a dark scheme, reloading the scheme after editing the file while the app runs (it is read at start and when the settings file is saved in nanosub), and that every interface colour in a hand-written scheme behaves. While a scheme file is in use, the optimisation that drops uncoloured names from the stored highlights is off, because a scheme may colour any name.

## Settings screen

`cmd-,` shows the settings over the editor: a sidebar with Appearance (theme, font, font size, line numbers, white space, minimap, sidebar side), Editing (tab size, indent with spaces, detect indentation, word wrap, word completion, change markers, vi mode) and Files (trim trailing white space, newline at end of file, default line ending, restore the session, large-file viewer threshold, parallel first parse), and a search field over all of them. It is gpui-component's `Settings` element (`src/settings_ui.rs`). Every change is written straight away, one key at a time, through the same path as Select Theme (see Themes and fonts): the other keys of `settings.json` keep their values and order, and a file that is broken or open with unsaved changes is refused with a message. Each item has a reset button when it differs from the default; for the font size, reset writes `null` (the theme's size). The screen shows the user settings, not a project's `.nanosub-project` overrides. Done, `cmd-,` again or Escape closes it. `theme_file` is the one setting not on the screen; set it in the file.

Checked on screen in a test build with a scratch settings file (with the Zhuyin input source `cmd-,` did not reach the app, so the screen was opened through F12 bound to Preferences: Open Settings in `keymap.json`): the three pages and their groups were drawn; choosing Foxberry in the theme list recoloured the screen itself at once; Show white space and Minimap switched on; the font list (scrollable, monospaced families marked) set JetBrains Mono; typing 16 in Font size and Enter wrote 16; on Editing, Word wrap switched on; Done closed the screen and the editor showed Foxberry, JetBrains Mono at 16 px, `·` for spaces and the minimap. The file then held `"theme": "foxberry"`, `"font_family": "JetBrains Mono"`, `"font_size": 16`, `"show_whitespace": true`, `"minimap": true`, `"word_wrap": true`. Not checked: Escape (the test tool cannot send it), the search field, the reset buttons, the Files page by hand, and the refusal message when the file is open with unsaved changes. Twice, clicking the font list right after the theme change brought another app to the front instead of opening the list; the third click opened it. I could not tell whether that was nanosub or the other apps.

## Themes and fonts

The command palette has Preferences: Select Theme, Preferences: Select Font, and Increase / Decrease / Reset Font Size (`cmd-=`, `cmd--`, `cmd-0`; like any palette command they can be rebound in `keymap.json`). Each one writes a single key (`theme`, `font_family` or `font_size`) into the user's settings file and applies it at once, exactly as if the file had been edited and saved: the other keys keep their values and their order (serde_json's `preserve_order` feature), a missing file starts from the defaults, and a file that is not a JSON object, or that is open in a tab with unsaved changes, is left alone with a message. If the active file's `.nanosub-project` sets the same key, a notice says that the project still wins for its files.

- **Themes**: Light, Dark, System (follows the macOS appearance, and now also when it changes while nanosub runs), Foxberry and Foxberry Contrast. When the theme changes, every editor's highlighter is rebuilt (it decides once which highlight names the theme leaves uncoloured) and the change markers are redrawn. The git badges, change markers and build-error links were fixed colours for a light background; on a dark theme they are now drawn lighter.
- **Foxberry** (<https://github.com/miskiewiczm/foxberry>, MIT, a light Nord variant) is bundled: `src/themes/foxberry.json` is converted by `src/themes/convert_foxberry.py` from the project's Zed theme (`themes/zed/foxberry.json`, palette version 2.4), mapping Zed's interface keys onto gpui-component's and keeping Zed's `syntax` map as it is. Licences, including those of Nord and nightfox.zed that the Zed theme is adapted from, are in `src/themes/FOXBERRY-LICENSE.md`. Foxberry has no dark variant, so System still uses the built-in dark theme at night. A `theme_file` colour scheme replaces whichever mode it defines, Foxberry included.
- **Fonts**: the list is every installed family (names starting with `.` left out), monospaced ones first and marked, after a "Default (Menlo)" entry that writes `null`. A family counts as monospaced when `i` and `M` are equally wide, so CJK families such as BIZ UDGothic, whose Latin letters are fixed width, are marked too. Listing and measuring 252 families took 378 ms the first time the list opened (cached after that), and the palette is unresponsive meanwhile. Font size steps by 1 from the current size, or from the theme's 13 when `font_size` is null, and stays within 6 to 72.

Found on the way: gpui-component 0.11 drops most `editor.*` keys of a theme's `highlight` section when it parses them (`editor.background`, `editor.foreground` and the line-number colours come back empty, also with its own default theme's values; only `editor.gutter.background` survives). The editor then uses the theme's `background` and `foreground` colours, so the converter sets those to Foxberry's editor colours. That also applies to `theme_file` schemes.

Checked: 4 unit tests (one key changed in place, a missing or blank file, broken JSON and a non-object refused, every theme value accepted and both Foxberry themes parse with syntax colours, font-size steps and limits); `NANOSUB_SELFTEST_THEMES=1` with `NANOSUB_SETTINGS_FILE` pointing at a scratch file goes through the palette for all five themes, checking the file, the loaded settings, the active theme name, dark or light and Foxberry's background colour, then Select Font (Menlo), Increase twice, Decrease and Reset, and that the other keys stay in order (0 failures). On screen, in a test build with a scratch settings file and the commands bound to F-keys: Dark made the editor, tabs and status bar dark; Foxberry gave the blue-grey background with Foxberry's colours (teal keywords, green strings, orange numbers, purple constants, grey comments, checked in this repository's `main.rs`); Select Font listed the families with "monospace" marks, and typing `JetBrains` and Enter switched the editor to JetBrains Mono (its `->` ligature appeared); F9 three times made the text visibly larger and the file held `"font_size": 16`; back to Dark, the syntax colours changed again and a typed character got a light-orange change marker that is easy to see. The default shortcuts, pressed for real in a second run with no keymap file (and the Zhuyin input source selected): `cmd-=` twice made the text larger and wrote `"font_size": 15`, `cmd--` gave 14 and `cmd-0` wrote `null`. After the change the existing self-tests still pass with scratch paths: `NANOSUB_SELFTEST` (expected tab states), `NANOSUB_SELFTEST_GROUPS`, `NANOSUB_SELFTEST_MINIMAP`, `NANOSUB_SELFTEST_PLUGINS` and `NANOSUB_SELFTEST_VI`, all 0 failures. The macOS title bar stays light on dark themes (the system draws it). Not checked: following a live macOS appearance change under System, the refusal messages on screen, a project file overriding the font, and the git badges and build links on a dark theme by eye.

## Multiple selections

`cmd-d` selects the word under the cursor, and each further press adds the next occurrence of the selected text (wrapping around), as Sublime's Quick Add Next; typing then edits every selection at once. `ctrl-cmd-g` selects every occurrence (up to 10,000) and `cmd-shift-l` turns a selection over several lines into one cursor at the end of each line (before a carriage return on CRLF lines). They are built on gpui-kit's `add_selection`, which has no way to list the selections, so Quick Add Next remembers where it last added and continues from there only while the first selection of the run is still the active one. Checked with real input: four presses of `cmd-d` selected all four `foo` and one typed `X` replaced them; select all then `cmd-shift-l` then `!` appended to the end of three lines; `ctrl-cmd-g` on a word then `Z` replaced all four occurrences; and 4 unit tests cover the text arithmetic. `cmd-k cmd-d` (Quick Skip Next) drops the occurrence Quick Add Next added last and selects the one after it, and `cmd-u` (Undo Selection) drops the last one added. gpui-kit cannot list or remove selections, so nanosub keeps the run's own list (the first selection and each one added) and rebuilds the selections from it; the run is dropped once the text under any of them changes or the active selection is no longer the run's first, and a plain selection starts a new run. Checked with real keys bound to F5 to F7 in a scratch keymap (the Zhuyin input source keeps `cmd` chords from reaching the app; real `cmd-k cmd-d` and `cmd-u` became select-all): in four lines starting with `foo`, add, add, skip, add, undo and typing `X` changed lines 1 and 3 only; a unit test covers add, skip, undo, wrapping and staleness. Unlike Sublime's soft undo, `cmd-u` does not bring back a skipped occurrence or undo cursor moves. Not done: whole-word matching when the selection came from the automatic word pick.

### Parallel first parse (built by a research agent, reviewed and merged)

A large file's first full parse (text over 512 KB) runs on several threads: the file is cut into one segment per thread (boundaries snapped to just after a line that is only `}`), each segment is parsed from a guessed start state (the state after one empty line, plus every `#if`, `#ifdef`, `#ifndef`, `#elif`, `#else` and `#endif` line above it replayed so C's invisible nesting contexts are right), and then each segment's guess is compared with the true end state of the one before; a wrong guess is parsed again from the true state until the two parses agree. The result is identical to the single-threaded parse, checkpoint for checkpoint (it is tested against it, including cases built to make every guess wrong and a mutation of the comparison, which made 5 tests fail). The worker releases the lock during the pass, so painting and typing do not wait; the view uses the on-the-spot colouring meanwhile; a text change during the pass makes it start again (three tries, then the single-threaded slices); and it waits up to a second for the first paint to look up the theme, so it does not store names the theme leaves uncoloured.

Measured on `sqlite3.c` on this 10-core machine: first full parse 2.6 to 2.8 s with 9 threads and no segment needing a second parse, against 14 s single-threaded (about 5x, not 9x: the efficiency cores are slower, the last segment replays 7,853 preprocessor lines, and the cost per byte is uneven). Typing after the parse and the scroll benchmark are unchanged. The price is memory: about 35 MB more resident (RSS 240 to 250 MB against 208 MB; physical footprint about 210 against 180 MB) that the allocator does not give back, which I could not remove (a `malloc_zone_pressure_relief` call after the pass freed nothing, and starting the pass after the theme lookup did not help); I think it is fragmentation between the temporary and the kept allocations but did not prove it. `"parallel_parse": false` in the settings (or `NANOSUB_NO_PARALLEL=1`) keeps the single-threaded parse and the smaller footprint. Limits from its author: if every guess is wrong (an unclosed `/*` at the top of the file) it is slower than the single-threaded parse; typing during the first 3 s uses up the three tries and the file then takes the 14 s path; the replay helps only C-preprocessor languages (elsewhere it only costs time); a result that is one edit behind is discarded rather than patched. The test `big_file_timing` prints the parallel time and accepts `NANOSUB_BIG_PARALLEL_ONLY`, `NANOSUB_BIG_SEQUENTIAL_ONLY`, `NANOSUB_BIG_SEGMENTS` and `NANOSUB_BIG_THREADS`.

## Huge files (paged, memory-mapped viewer)

The editor keeps the whole text in gpui-base's `EditorState`, which costs about 9 bytes of memory per byte of text (`sqlite3.c`, 9.6 MB, adds about 82 MB). Files at or above `large_file_threshold_mb` (default 16 MB) therefore open in a separate read-only viewer that never loads the file: it is memory-mapped, and only the rows on screen are read, decoded and drawn. The tab title ends in a lock (U+1F512), the window title says `read-only large file`, and the status bar shows `Large file (read-only, memory-mapped)`, the line of the top row, the line count, the size and the encoding (`UTF-8 (lossy)` unless another one was chosen).

How it works (`src/paged.rs`, no gpui, and `src/huge.rs`, the view):

- Rows are lines without their ending (`\n` or `\r\n`). A line longer than 64 KB is shown as several rows (a boundary at every 64 KB multiple with no newline in the 64 KB before it), so moving one row never scans more than 128 KB, even inside a 1 GB line. Each row draws at most 4,000 bytes and then an ellipsis; continuation rows show a midline ellipsis in the gutter instead of a number. Bytes are decoded as UTF-8 lossily per row (or in the encoding chosen with File: Reopen with Encoding, see below), tabs expanded, control characters and bidirectional or zero-width characters drawn as a middle dot. A file with a UTF-16 byte order mark shows a message instead (not supported in the viewer). Binary files open and show replacement characters.
- Line numbers come from a sparse index (newline counts per 64 KB block) built on all cores with `pread`, not through the mapping, so it does not leave the file resident. Until it is done, line numbers are estimated from the byte offset and shown with `~`, and go to line waits and says so.
- The scroll position is the byte offset of the top row plus a fraction of a row, never a pixel offset; the scrollbar thumb is the byte fraction. Wheel and trackpad (also sideways), up, down, page up, page down, home and cmd-up (top), end and cmd-down (bottom), left and right (sideways), dragging the thumb and clicking the track.
- Go to line (`ctrl-g`, `cmd-alt-g`, `file:line` on the command line, Goto Anything `name:line`) puts the line a third of the way down and highlights it.
- `cmd-f` opens a find field: Enter finds the next match, shift-Enter the previous one (`cmd-g` and `cmd-shift-g` too), wrapping around. It ignores the case of ASCII letters (other bytes must match exactly); `case:` in front makes it exact. The search runs on a background thread with `pread` and shows its progress; matches in the visible rows are highlighted and the current one more strongly.
- Mouse drag selects (within the drawn rows; shift-click extends, also after scrolling), double-click selects a word and triple-click a row, and the keyboard extends the selection (see below). `cmd-c` copies the selected bytes as text, decoded in the shown encoding, at most 16 MB.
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

Read-only: no editing, no replace, no save. Go to line ignores the column. There is no caret: the keyboard moves the end of a selection, and plain arrows still scroll. There is no horizontal scrollbar (sideways wheel, trackpad and the arrow keys only). A lone CR is not a line break. UTF-16 is not shown (open such a file with File: Open in Editor Anyway); syntax colours are off while a legacy encoding is shown, since the grammars read UTF-8. The SIGBUS risk of a mapped file is reduced, not removed: if another program truncates the file between the `fstat` check and a read in the same frame, the process is killed.

### Keyboard selection, legacy encodings, wide characters

- **Keyboard selection**: shift with left and right moves the end of the selection by a character (in the shown encoding; a line ending is one step), shift with up and down by a row keeping the character column, shift with page up and page down by a screen, cmd-shift-left and cmd-shift-right to the start and end of the row, shift-home, shift-end, cmd-shift-up and cmd-shift-down to the start and end of the file, and `cmd-a` selects the whole file (with a notice that `cmd-c` copies its first 16 MB when it is larger). Without a selection the first key starts one at the top of the view. The view scrolls to keep the moved end visible, also sideways. Double-click selects a word (letters of any script, digits and `_`), triple-click a row with its line ending.
- **Legacy encodings**: File: Reopen with Encoding on a viewer tab now shows the file in that encoding instead of refusing: every encoding the editor offers except UTF-16 (Windows 1250 to 1253, KOI8-R, GBK, GB18030, Big5, Shift JIS, EUC-JP, EUC-KR, and UTF-8 again). Nothing is read up front; each drawn row is decoded with `encoding_rs`, a byte at a time so every character keeps its source offset (a malformed sequence shows one U+FFFD). Rows are still split at newline bytes, which is right for these encodings: all are ASCII-compatible and none uses 0x0A inside a character. Find encodes the typed text into the file's encoding first; `case:`-less search folds ASCII letters only, so in Shift JIS, GBK and Big5, whose second bytes can be ASCII letters, a case-insensitive search can, rarely, match across a character boundary. The chosen encoding is kept in the session.
- **Wide characters**: rows with anything other than ASCII (CJK, emoji, letters taken from a fallback font) are laid out by the font once per frame and their character positions are taken from that layout, so clicks, drag, double-click, the selection and the find highlight line up with what is drawn; ASCII rows keep the cheaper column arithmetic. A laid-out row is drawn whole rather than only its visible columns.
- **Mouse fix found on the way**: a click whose button came up before the next frame was painted left the drag on, so the next mouse movement (for example while the command palette was open) changed the selection. The view now also ends a drag on its own mouse-up.

Checked: 5 new unit tests (decoding GBK, Big5, Shift JIS and Windows 1252 rows with their source offsets and a malformed byte; byte needles in GBK text with and without case folding; character and row steps over UTF-8 with CRLF and over GBK; word boundaries; x positions of laid-out rows). On screen, in a test build with `large_file_threshold_mb` 1 and an English input source: a 1.6 MB GBK file showed replacement characters, and Reopen with Encoding then GBK (through F12 in `keymap.json`) showed the Chinese text with `GBK` in the status bar; after quitting and starting again the tab came back as GBK; `cmd-f` with `第25行` found line 26 and highlighted exactly those characters. shift-right one press at a time moved over one Chinese character each, shift-down kept the column, and a click before the emoji then shift-right selected just the emoji; in a 3.3 MB file of mixed Chinese, emoji and ASCII rows, double-click on `ASCII` (after the wide characters) and on `寬字元` selected exactly those words, triple-click selected the row, and cmd-shift-down selected to the end and scrolled to the last line. Speed (sweep benchmark, 601 frames through the file, 120 Hz display): the mixed file and the GBK file both ran at a median of 8.33 ms per frame like an ASCII file (view render 1.7 and 0.7 ms); a worst case of 1,500 rows of 3,000 Chinese characters each ran at a median of 17.45 ms (p95 21.4 ms; view render 15 ms), because every row of such a file is laid out in full in every frame of a sweep. Not checked: `cmd-c` of a legacy-encoded selection pasted elsewhere, shift-page keys and `cmd-a` by hand, Shift JIS, EUC and Big5 files on screen, and right-to-left text.

### The find field on a 115 MB file, with real keys

With the English input source: `cmd-f` opened the field; typing `SQLITE_SOURCE_ID` and Enter went to the first match (line 458) and marked the others; `cmd-g` moved the current match to line 460 and `cmd-shift-g` back to 458; dragging over text and `cmd-c` put exactly the selected 28 bytes on the clipboard. Escape: the test tool cannot send it to this app, so I did not see it myself; the owner pressed `cmd-f` and then `Esc` in this same 115 MB window by hand and reported that the find field disappeared, so Escape closes it.

### Cold page cache

Measured after the owner ran `sudo purge`, on the 115 MB, 3,253,572-line copy, with `NANOSUB_BENCH_HUGE=1`: first frame 384 ms after process start (228 ms when run again at once), full line index 23.7 ms (3.3 ms warm), RSS 71 MB after the first frame and 98 MB after the index in both runs. So a cold cache adds about 150 ms to opening a large file and stays well under the 0.5 s target. The owner ran `sudo purge` a second time later and the same measurement gave 378 ms and 23.7 ms cold (255 ms and 3.0 ms warm), so it repeats. Two cautions: the index finished in 24 ms for 115 MB, about 4.8 GB/s, which is very fast for a cold read, so either this SSD is that fast or `purge` did not drop every page of this file; and I measured the viewer on one file once, not the editor path for a mid-size file, nor a 1 GB file cold.

### The 256 MB confirmation

`File: Open in Editor Anyway` on a 274 MB copy of sqlite3.c (8,133,930 lines), bound to F6 through `keymap.json`, showed the dialog "The editor keeps the whole file in memory, about 9 bytes for every byte of text: roughly 2.6 GB for this 274 MB file. Opening can take a long time." with `Open in Editor` and `Cancel` (Cancel is the default button). Cancel closed it and the viewer kept working (arrow keys scrolled). Not pressed: `Open in Editor` on that size (it would use about 2.6 GB), and the editor tab that grows past the threshold and turns into a viewer tab.

### Single-line huge file: resident size

A 1 GB file that is one line without a newline (split into 64 KB rows) reads the first page of every row while the view sweeps through it, so a sweep ends at RSS about 350 to 365 MB with a physical footprint of about 160 MB: the difference is clean file-backed pages the system can drop at any time. I tried giving the pages back as the view moves (`madvise` with `MADV_DONTNEED` on everything farther than 16 MB from the view, every 32 MB of travel): RSS went from 365 to 351 MB, which on macOS is within the noise, because the call is only a hint for file mappings there, so the change was reverted. Getting RSS lower would need a sliding mapping (unmap and map again), which I did not do because the footprint already is low.

### Checked after the merge

On a 1,054 MB, 29,824,410-line file (sqlite3.c repeated 110 times), in the merged build with real input: the window opened with the lock icon, the read-only status bar and coloured text; RSS was 121 MB 4 s after launch; dragging the scrollbar thumb landed on line 15,844,223 with correct colours at once; cmd-down went to the last line and cmd-up back to line 1; arrow keys scroll. Benchmarks (no UI): first frame 222 ms after start, full line index 22 ms, a search for a string whose first match is 1 MB in took 33 ms, and a sweep through the whole file ran 601 frames at a median of 8.33 ms (p95 8.37 ms, one 85 ms frame) with RSS 149 MB. With the Zhuyin input source selected, the automation's `cmd`+letter chords did not reach nanosub at all (the same cmd-f did nothing in a normal editor tab), so cmd-f, cmd-g and cmd-c were not pressed. The find flow was then checked on a 115 MB copy (3,253,572 lines) through the new palette command `Find: In Large File` bound to F6 in `keymap.json`: the find field opened at the top right, typing `SQLITE_SOURCE_ID` and Enter jumped to the first match (line 458) and marked every match in the window (the current one darker; lower-case `sqlite_source_id` was matched too, as the field's placeholder says), and `F3` (new in the viewer, as in Sublime) moved the current match to line 460 and `Shift-F3` back to 458. Not seen: Escape to close the field, cmd-g and cmd-shift-g as such, and cmd-c.

## Custom key bindings

`Preferences: Open Key Bindings` opens `~/Library/Application Support/nanosub/keymap.json` (created with commented examples; `NANOSUB_KEYMAP_FILE` overrides the path). It is a JSON array of `{"keys": "cmd-shift-x", "command": "File: Save"}`: `command` is the title of any palette command, in any case, so everything in the command palette can be bound; `null` unbinds the keys (for example `{"keys": "cmd-s", "command": null}`); an optional `"context"` limits a binding to a key context such as `Input`. Key names are gpui's (`cmd`, `ctrl`, `alt`, `shift`, `f6`, `pageup`...) and a space makes a chord (`cmd-k cmd-b`). The bindings are added after the built-in ones, so they win. The file is read at start only (restart to apply a change), a bad entry is reported on stderr as `nanosub: keymap.json: binding 3: ...` and skipped while the rest apply, and the shortcut column in the palette still shows the built-in keys. Verified with real input: with `f6` bound to `file: new` two presses opened two new tabs, `f9` bound to Open Key Bindings opened the file, and a bad entry in the same file was reported without affecting them; 4 unit tests cover the parser. Not checked on screen: `null` unbinding and `context` (the parser tests cover them, gpui's `NoAction` is what unbinds), and letter chords like `cmd-shift-x` because the automation's `cmd`+letter keys did not arrive under the Zhuyin input source. Not done: bindings to actions with arguments, such as Sublime's `insert` snippets or `run_command` with parameters.

## Snippets

Type a trigger word and press Tab: `fn` in a `.rs` file becomes `fn name() { }` with `name` selected; Tab moves to the next stop (`${2}` the parameters, then `$0` inside the body), and the Tab after the last stop indents as usual. A body may use `$1`, `${1:default}` (the default is selected so typing replaces it), `$0` (where the cursor ends; the end of the text if absent), `\$` for a literal dollar sign, a tab character for one level of the file's indentation (tabs or the detected number of spaces), and later lines get the indentation of the line the trigger stood on. Built in: a few for Rust (`fn`, `test`, `impl`, `pl`), Python (`def`, `class`, `main`), C-like languages and JavaScript (`for`, `if`, `fn`, `log`, `main`) and HTML (`html`). `Preferences: Open Snippets` opens `~/Library/Application Support/nanosub/snippets.json` (`NANOSUB_SNIPPETS_FILE` overrides it), a list of `{"trigger": "todo", "content": "// TODO: ${1:what}$0", "languages": ["rs"]}`; `languages` (file extensions) is optional, a user snippet beats a built-in one with the same trigger, and one for the file's language beats one for every file. The file is read at start only. When no snippet matches, Tab does what it did before (indent).

How the stops are tracked: gpui-kit gives no edit positions, so at each Tab the change in the text's length since the last stop is taken as made inside the current stop, and the current stop's end and the later ones are moved by it. If the selection has left the current stop the snippet ends and Tab indents. Checked with real input in a `.rs` file: `fn`, Tab, `hello`, Tab, `a: i32`, Tab, `a + 1` gave `fn hello(a: i32) {` and `    a + 1` and `}` with the extra Tab only indenting; a user snippet `todo` with two stops gave `// TODO: fix by me!` with `!` typed at the `$0`; 9 unit tests cover the template parsing, the trigger word, snippet lookup and the stop shifting. Not done: mirrors (the same number twice are not kept in sync, the later ones just get the default text), nested placeholders, `$TM_...` variables, shift-Tab to go back, snippets with several cursors, Sublime's `.sublime-snippet` XML files and scope selectors, and showing snippets in the completion list. A snippet whose trigger contains anything but letters, digits and `_` cannot expand.

## Split panes

The window can show several groups side by side, each with its own tab bar and active tab, as Sublime Text's layouts do. Command palette: View: Layout: Single, Columns: 2, Columns: 3, Rows: 2, Rows: 3 and Grid: 4 (bound to `cmd-alt-1`, `cmd-alt-2`, `cmd-alt-3`, `cmd-alt-8`, `cmd-alt-9` and `cmd-alt-5`); View: Focus Group 1 to 4 (`ctrl-1` to `ctrl-4`), View: Focus Next Group and Previous Group (`f8`, `f7`); View: Move Tab to Group 1 to 4 (`ctrl-alt-1` to `ctrl-alt-4`), View: Move Tab to Next Group and Previous Group (`shift-f8`, `shift-f7`). Sublime uses `ctrl-shift-1` and so on to move a tab, but gpui (like macOS) reports shift plus a digit as the shifted character (`ctrl-!` on a US layout, something else on others), so that binding could not be matched reliably and `ctrl-alt-N` is used instead. Every one of these is a palette command, so `keymap.json` can rebind it.

How it behaves:

- Opening a file (cmd-o, Goto Anything, the sidebar, find results, build errors, the command line, Reopen Closed Tab, New) puts it in the focused group, right after that group's active tab (at the end of the tab bar with `open_tabs_after_current` set to false). A file that is already open in any group is not opened twice: that group gets the focus and shows it.
- One tab lives in exactly one group. gpui-kit's `EditorState` cannot be shown by two views with shared text, so the same file cannot be open in two groups; moving a tab moves the tab (with its undo history, cursor and unsaved text), it does not copy it.
- Clicking anywhere in a pane (its tabs, the text, the empty area) focuses that group first. The focused pane has a coloured line above its tab bar. Every command (save, find, the palettes, build, Goto Symbol, completion, snippets, the multi-selection commands, Reopen with Encoding, the conversions, go to line, the status bar, the window title, Open in Editor Anyway for the large-file viewer) works on the active tab of the focused group.
- Next and Previous Tab and Move Tab Left and Right stay inside the focused group.
- A new layout with more groups adds empty ones; one with fewer groups moves the tabs of the groups that go away to the end of the last group that stays. Moving the only tab out of a group leaves that group open and empty. Closing the last tab of a group closes the group (2 columns become a single pane, 3 columns become 2, the grid becomes 3 columns), unless it is the only group; `cmd-w` in an empty group closes the group. Move Tab to Next Group (or to Group 2) in a single pane first splits the window into two columns.
- In an empty focused group, commands that need a tab do nothing, the status bar is hidden and the window title is `nanosub`.
- Distraction-free mode shows only the focused group's tab. With one group the window looks exactly as before (the tab bar runs across the top, over the sidebar); with several, each pane has its tab bar above its own text.
- Panes start equal (50/50, thirds, quarters). A 5 px strip on each edge between two panes can be dragged to resize them. It shows a resize cursor and turns the border colour on hover, and the accent colour while it is being dragged. Only the two panes on either side of a divider change size. Each keeps at least 160 px or 12% of the pane area, whichever is larger. The 2x2 grid has one vertical and one horizontal divider, each running across the whole area, as in Sublime. Double-clicking a divider makes all the panes equal again. Choosing a layout, including the one already shown, also makes them equal. So does closing a group, which happens when its last tab is closed or when cmd-w is pressed in an empty group. Moving tabs between groups, reordering them and closing a tab whose group stays open all keep the sizes. While a divider is dragged, it follows the mouse through capture-phase listeners, as the large-file viewer's scrollbar does. A fast drag over an editor therefore keeps the divider, and if the button is released somewhere the window does not see, the next mouse move ends the drag. The window's own mouse-up and mouse-move handlers also end a drag, which covers the panes being taken away in the middle of one, for example by a layout key or distraction-free mode.
- The session (hot exit) also stores the layout, which tab is in which group and the active tab of each group, plus the focused group and the pane sizes (`layout`, `groups`, `active_group`, `pane_sizes` as `{"columns": [...], "rows": [...]}`). Pane sizes that are missing (a file from before the dividers) give equal panes. So does an axis with the wrong number of entries or any entry that is not a positive finite number, and so does a size below 6% once the entries are scaled to add up to 1. It still writes the old `active` entry, so an older nanosub can read the new file, and a session file from before this change (no `layout`) opens as one group in the old order. A tab that cannot be restored is left out of its group, and a restored tab that no group lists goes to the focused group, so no tab is lost.

How it was checked: `cargo test --release` runs 99 tests (88 before, 2 ignored as before); 11 are new, in `src/layout.rs`, the layout and group bookkeeping with no gpui: every layout tiles the window without overlap, layout names round-trip, opening, cycling, reordering, closing with the right neighbour becoming active, collapsing an emptied group (and where the focus goes), moving tabs, shrinking a layout merges tabs, a session round trip, an old-format session, and a damaged one (duplicate tabs, unknown positions, a missing group, an unknown layout). `NANOSUB_SELFTEST_GROUPS=1 NANOSUB_SELFTEST_FILES=a:b:c:d:e nanosub` runs the same methods the commands call, in a real window (each step is drawn before the next): three files in one group; two columns; Move Tab to Next Group; Focus Group 1; opening a file into group 1; opening a file that is in group 2 only focuses it; a new tab and typing in group 2; Move Tab Left, Next Tab and Previous Tab inside the group; the grid with the empty group 4 focused, where Save, Next Tab, Move Tab Right, Move Tab to Next Group, Convert Line Endings, Quick Add Next and go to line change nothing; `cmd-w` closing that empty group; opening a file into group 3 and closing it, which closes the group; Reopen Closed Tab bringing it back into the focused group; three rows and back to two columns; saving the session (only when `NANOSUB_SESSION_FILE` is set). All 18 checks passed. `NANOSUB_SELFTEST_GROUPS=restore` then read that session in a second process and printed exactly the same groups (`columns:2`, group 1 `a b d` with `d` active, group 2 `untitled 2 (unsaved) c e` with `e` active, group 2 focused); the same file with `layout`, `groups` and `active_group` removed restored as one group of all six tabs with `e` active. A normal start (no test switches) on that scratch session restored the two groups and kept running with them drawn. The existing `NANOSUB_SELFTEST` sequence gives the same tab states as before, and the save-fidelity check (`NANOSUB_SELFTEST_SAVE_ALL` on the eleven fixtures of `bench/make-fixtures.sh`) left every file byte-identical. Viewer tabs after the change (a 1.96 MB file with `large_file_threshold_mb` 1): `NANOSUB_SELFTEST_EDITOR_ANYWAY` turned the viewer tab into an editor tab holding all 1,960,000 bytes and the tab stayed in its group at the same place (that path replaces the tab in place and keeps its id); `NANOSUB_SELFTEST_HUGE_GUARDS` refused every write as before, the tab never became dirty, and the file's SHA-1 and modification time were unchanged. `NANOSUB_SELFTEST_GROUPS=restore` refuses to run without `NANOSUB_SESSION_FILE`, so it never reads the real session. All of this ran on scratch files with scratch session, settings and socket paths.

Focus when a group is empty: the window's own focus handle is tracked only by the focused empty pane (also in distraction-free mode), not by the window's root element, because gpui moves the focus to a tracking element on every click inside it, which would have taken the keyboard away from the editor after a click in the sidebar or the status bar. This comes from reading gpui's source, not from clicking.

Not seen on screen (no screenshots or input on this run), for the owner to look at: the panes themselves (borders, the focus line, the `Group N: no tabs` text in an empty pane, tab bars in narrow thirds and in the grid), that a click in another pane really focuses its group (the capture-phase mouse handler is written, never clicked), the closing buttons of tabs in a second pane, the large-file viewer inside a pane, distraction-free mode with several groups, and every new key binding: `ctrl-1` to `ctrl-4` could be taken by macOS (Mission Control's Switch to Desktop, off by default on this machine's settings as far as `defaults` shows) or another app, and `f7`, `f8` need the fn key unless the keyboard sends F-keys by default. `cmd-alt-digit` and `ctrl-alt-digit` were chosen because nothing in nanosub, gpui-kit or the large-file viewer binds them, not because they were tried.

Limits: no custom layouts, at most 3 columns or 3 rows or a 2x2 grid, no 4 columns, no dragging tabs between groups (gpui-kit's `Tab` has no drag), one view per file (no cloned views), the sidebar and build panel belong to the window rather than to a group, and Tab multi-select (several selected tabs shown side by side) is not built.

Re-run after the merge into `main` (99 unit tests pass): the group self-test ran its 18 checks with 0 failures, a second process restored the same two columns with the same tabs and active tabs, and the same session file with the layout keys removed came back as one group. The panes were still not looked at on screen: the screen was locked when I tried, so every visual item in the list above remains open.

Dividers, how they were checked. `cargo test --release` runs 202 tests (196 before). The 6 new ones are in `src/layout.rs`:
- cells tile the area with no gap or overlap after every divider of every layout is dragged to a series of positions, some out of range;
- a drag moves only the two neighbouring panes, stops at the minimum on either side, goes halfway when both panes cannot keep the minimum, and ignores a divider that does not exist and a position that is not a number;
- the minimum is the larger of 160 px and 12%;
- a layout command, a closed group, cmd-w in an empty group and a reset make the panes equal, while moving, reordering and closing tabs keep the sizes;
- sizes round-trip through the session, for the grid and for three columns whose saved entries do not add up to 1;
- old and damaged sessions give equal panes. The damaged cases are a NaN size, which is written as null and read back as equal panes, a missing key, null, a string, too few and too many entries, null, string, negative and zero entries, 1e39 (finite as an f64 but infinite as an f32), a 0.1% pane and nested arrays. A good axis next to a bad one is kept, sizes that do not fit the saved layout are dropped, and an unknown layout gives one pane. NaN cannot occur in valid JSON: serde_json writes it as null, and a file that contains `NaN` does not parse at all.

`NANOSUB_SELFTEST_GROUPS=1` has a new step after "three rows and back". It drags the divider of the two columns through `drag_pane_divider`, the method the mouse-move listener calls, with window coordinates:
- to 30%, giving 0.3/0.7;
- past the left edge and past the right edge, where it stops at the minimum;
- along a row divider that two columns do not have, which changes nothing;
- a reset (what a double click does), giving 0.5/0.5;
- 30% again, which is then saved.

All 24 checks passed. `NANOSUB_SELFTEST_GROUPS=restore` in a second process printed `sizes=columns[0.300,0.700]`. The same session with `pane_sizes` removed, and again with `pane_sizes` set to `{"columns": [-1, "x"]}`, restored as 0.5/0.5 with the same groups.

The screen was locked during this run. The window rendered only twice, both times before the split, and never again. So the split panes, the divider strips and the canvas that records the pane area were never built or painted at run time. The step reports this and stands in the window's area (1443 x 906) for the pane area. That means the drag arithmetic, the clamp, the reset and the session were checked. The real recorded bounds, the strips and the mouse listeners were not. When the panes are painted, the step also checks that the recorded area lies inside the window; that check could not run here. `NANOSUB_SELFTEST` gives the same tab states as before. With a 1.96 MB file and `large_file_threshold_mb` 1, `NANOSUB_SELFTEST_EDITOR_ANYWAY` again turned the viewer tab into an editor tab holding all 1,960,000 bytes; that runs in a single pane, which has no dividers. `NANOSUB_SELFTEST_HUGE_GUARDS` hung with the screen locked (it calls Save As, whose dialog presumably waits) and was stopped with no output; the file's SHA-1 and modification time were unchanged afterwards. The divider code does not touch the viewer, apart from drawing over the edge of a viewer pane. Everything ran on scratch files with scratch session, settings, keymap, snippets, plugins and socket paths.

Dividers, not seen on screen, for the owner to try:
- the strips themselves: their place on the pane edges, the resize cursor, the hover and drag colours;
- a real mouse drag, including a fast drag, a drag over a large-file viewer pane and a release outside the window;
- a double click;
- whether the strip, which is drawn over the panes and blocks the mouse beneath it, takes clicks away from about 2.5 px on each side of the edge: the start of the right-hand pane's text or tab bar, and the end of the left-hand pane, where the editor's or viewer's vertical scrollbar is;
- whether gpui's layout honours the negative margin (`ml(px(-2.5))`) on an absolutely positioned element; if it does not, the strip sits entirely inside the right-hand pane;
- in the grid, the crossing point, where the horizontal divider is on top.

The panes keep their shares when the window is resized, so a pane can end up narrower than 160 px in a small window. Only a drag applies the minimum.

Looked at on screen (screen unlocked, input source irrelevant, mouse and `cmd-alt`/`ctrl` digit keys only): `cmd-alt-2` made two columns with "Group 2: no tabs" in the new one; `ctrl-alt-2` moved the tab there and the focus followed; a click on the left pane switched the focus (the status bar changed between Rust and Python); `ctrl-1`, `ctrl-2` and `f8` moved the focus; `cmd-alt-5` drew the 2x2 grid with "Group 3/4: no tabs"; `cmd-alt-1` went back to one pane with both tabs kept. Dividers: a real drag moved the column divider from the middle to about 400 px and the panes followed, dragging all the way left stopped the left pane at about 160 px (the minimum), a double click on the divider restored equal halves, and in the grid the vertical line dragged to 900 px and the horizontal line to 300 px, each running the full width or height. Not looked at: the focus line colour in a dark theme, a drag over a large-file viewer pane, and releasing the button outside the window.

## Vi mode

An optional vi-style modal layer, a first subset of Sublime Text's Vintage mode. It is off by default. Turn it on with `"vi_mode": true` in the settings file, or with Preferences: Toggle Vi Mode in the command palette. The palette toggle lasts until quit and is not written to the file. Saving the settings file applies its `vi_mode` only when that value changed. A project file cannot turn vi mode on. When vi mode turns on, every tab starts in normal mode. The status bar shows the mode before the line and column: `NORMAL`, `-- INSERT --`, `-- VISUAL --` or `-- VISUAL LINE --`, followed by the keys of an unfinished command (`NORMAL    2d`).

What it does (`src/vi.rs`, no gpui in it):

- **Modes:** normal, insert, characterwise visual (`v`) and visual line (`V`). Escape returns to normal mode, and so does `ctrl-[`, which matters because the automation tool on this machine cannot send Escape.
- **Motions**, all with counts:
  - `h j k l` (also the arrow keys, backspace and space), `w W b B e E`;
  - `0 ^ $` (also home and end), `gg G {count}G`, `+ - Enter`, `{ }`;
  - `f F t T` plus a character, with `;` and `,`;
  - `%` for brackets, and `{count}%` to jump that far into the file;
  - `* # n N`, which search for the whole word under the cursor, wrapping around.
  - `j` and `k` keep the column, and `$` sticks to the line end.
- **Operators:** `d c y > <` with a motion, a text object or doubled (`dd cc yy >> <<`). Counts multiply (`2d3w`). vi's special cases are kept: `cw` acts like `ce`, `dw` on a line's last word does not join lines, and `cc` keeps the indentation.
- **Text objects:** `iw aw iW aW`, quotes `i" a" i' a'` and `` i` a` ``, brackets `i( a( ib`, `i[ a[`, `i{ a{ iB`, `i< a<`.
- **Other normal-mode commands:**
  - `x X D C s S Y`;
  - `p P`, characterwise or linewise according to how the text was taken;
  - `u` and `ctrl-r`, using the editor's own undo and redo;
  - `r{char}` (`r` Enter splits the line), `J` with vi's whitespace rules, `~`;
  - `o O a A i I`, where `o` and `O` copy the indentation and a count repeats `i a A I`;
  - `.`, which repeats the last change including the text typed in its insert mode.
- **Visual mode:** motions and text objects extend the selection, and `o` swaps its ends. Then use `d x y c s > < ~ u U J r p P`, or `X D Y C S` for whole lines. A selection made with the mouse in normal mode becomes a visual selection at the next key.
- **Registers:** one register, shared by all tabs. It is separate from the system clipboard.
- **Line endings and indentation:** `o`, `O` and linewise puts use the file's line ending. `>` and `<` use the tab's detected or configured indentation.

How keys are caught (taken from gpui-pre 0.3.14 and gpui-base 0.11's source):

- **Interceptor.** While vi mode is on, nanosub registers `cx.intercept_keystrokes`. gpui calls interceptors before it matches any key binding. For the focused editor of the active tab, the interceptor turns the keystroke into a vi key and calls `stop_propagation`:
  - in normal and visual mode, for every key except `cmd` and `alt` chords, `ctrl` chords other than `ctrl-r` and `ctrl-[`, function keys and page up and down;
  - in insert mode, only for Escape and `ctrl-[`.
- **Why that stops insertion.** A stopped event makes `Window::dispatch_event` report "not propagated". The macOS `handle_key_event` then returns that the key was handled and never passes it to `insertText`. `Window::dispatch_keystroke`, which the self-test uses, returns before its `dispatch_input` for the same reason.
- **Why not the other ways.** A `capture_key_down` listener on an ancestor would run too late: gpui runs key listeners after the key bindings, so the editor's `escape`, `enter`, `backspace` and `tab` bindings, and the Tab snippet binding, would fire first. Making the editor read-only in normal mode would block text, but the editor registers its Undo, Redo, Backspace and Paste handlers only while it is editable, so `u` would need the editor made editable for a frame and then restored. That is fragile, and a missed restore would leave a tab uneditable.
- **Second guard: input methods.** When an input-method source such as Zhuyin or Japanese is active, macOS gives printable keys to the input method *before* gpui's dispatch, and the input method inserts text through the input handler without the interceptor seeing the key. So in vi mode a canvas painted after the editor registers a wrapper around the editor's own input handler. gpui keeps the last handler registered for the focused element.
  - The wrapper drops `replace_text_in_range`, `replace_and_mark_text_in_range` and `paste` outside insert mode.
  - It answers `prefers_ime_for_printable_keys` with false outside insert mode, so the platform sends printable keys to gpui's key dispatch first and they reach vi. gpui's own documentation of that method describes exactly this: true in vim's insert mode, false in normal mode.
  - It reads the mode at the moment of the call, so a frame drawn before a mode change cannot leave a stale answer.
  - Every other method is passed to the editor's handler, with the editor's own text bounds.
- **When vi mode is off,** neither the interceptor nor the wrapper exists, and the editor element is drawn exactly as before.
- **What vi never touches:** palettes, the go-to-line prompt, the editor's find field (they have their own focus) and the large-file viewer.
- **Several cursors.** Quick Add Next, Select All Occurrences, Split into Lines and the editor's `cmd-alt-up`/`cmd-alt-down` switch the tab to insert mode, so typing edits every cursor as usual. Escape collapses the cursors and returns to normal mode. gpui-kit has no way to count the selections, so cursors added with alt-click are not noticed. A vi command then collapses them to the active one.
- **One undo step per change.** Each vi command becomes one `replace` on the editor, so one undo step. `u` dispatches the editor's own Undo action, then puts the cursor at the start of what came back.

How it was checked:

- **Unit tests.** `cargo test --release` runs 161 tests (99 before). 61 are new in `src/vi.rs` and one in `main.rs` (the setting is off by default, a project cannot turn it on, a value of the wrong type is ignored, the palette command exists).
  - The vi tests run the engine against a stand-in editor that types characters in insert mode. They cover every motion at buffer edges, in an empty buffer and on empty lines, on a last line without a line break, on CRLF lines and on multi-byte text (CJK, accents, emoji, `~` on `ß` becoming `SS`).
  - They also cover counts, including `0` inside a count and a clamped huge count, and pending and cancelled operators. Every operator is tested with motions, doubled forms and text objects, and so are linewise and characterwise registers and puts, `.` with counts and with typed text, both visual modes, a mouse selection taken over, and the gpui key mapping under a non-ASCII input source.
  - One test sends every printable ASCII key in normal mode and checks that none of them was typed into the text.
  - The stand-in editor asserts after every key that no edit or selection puts an offset between `\r` and `\n`, which the real editor would move. This found a bug before the editor did: visual mode on an empty CRLF line selected only the `\r`. Now it takes the whole line ending, as vim selects the line break.
- **`NANOSUB_SELFTEST_VI=1 NANOSUB_SELFTEST_FILES=<scratch file>[:<file of 1 MB or more>]`.** Use it with scratch `NANOSUB_SESSION_FILE`, `NANOSUB_SETTINGS_FILE` (a file that does not exist yet), `NANOSUB_KEYMAP_FILE`, `NANOSUB_SNIPPETS_FILE` and `NANOSUB_SOCKET`.
  - It opens the file in a real window and replaces its text in the buffer. It sends `Keystroke`s through `Window::dispatch_keystroke`, which goes through the interceptor, the key bindings and then the platform input handler, the same path as a real key press.
  - It checks text, caret and mode after each step, and exits with the number of failures as its status. With both files, all 36 checks passed (exit status 0):
    1. vi is off by default and `jk` is typed into the document.
    2. Toggle Vi Mode turns it on, and `zqQ!Z` is not typed.
       The editor's text bounds are the same with vi on as with it off, so the wrapper element changes no layout and the input method gets the editor's own bounds.
    3. `w`, then a pending `2d` shown in the status, then Escape, then `dw`, which marks the tab unsaved.
    4. `u` and `ctrl-r` through the editor's own undo and redo.
    5. `ciwGAMMA` Escape, where the typed letters went through the vi input handler. Its call counter rose by 5, which shows it is the handler gpui installed and that it passes text on in insert mode.
    6. `i` shows insert mode, and `ctrl-[` leaves it.
    7. `j dd P $ x .`, `gg v e y`, then `V j` and `>`.
    8. A key deliberately let past the interceptor reaches the wrapper, which counts it, and is dropped: the document is unchanged.
    9. Keys typed with the command palette open go into the palette, not the document.
    10. Quick Add Next steps aside into insert mode, and Escape returns to normal mode.
        After `cmd-f`, the editor's find field has the keyboard, and `jx` typed there leaves the document alone.
        With the second file, the large-file viewer (threshold set to 1 MB in the process) still scrolls with `down`, and `jx` does nothing to it. Its tab has no vi state, and the file is unchanged.
    11. The toggle turns vi off again, and so does saving `vi_mode` true and then false in the scratch settings file.
    12. With vi off, `k` is typed again, and the file on disk was never written.
  - As a deliberate break, I made the wrapper pass text in every mode. The self-test then failed 5 checks: the leaked `x` appeared in the document. The fix was restored.
- **Other self-tests.** The existing split-pane self-test still has 0 failures. One run of the full test suite had a failure in a build-system test that runs real commands (`a_missing_program_and_a_cancelled_build_end_cleanly`). It did not touch vi code and passed in the next three runs.

Not checked, because nothing could be seen or typed on this run (the screen was locked):

- anything on screen: the status bar text, the caret, the visual selection, scrolling after `G`;
- real key presses arriving through macOS, the physical Escape key, and key repeat;
- typing with an input-method source (Zhuyin) active. The input-method guard comes from reading gpui's macOS code; the self-test's simulated keys never go through the macOS input context. That includes where the candidate window appears in insert mode, and whether `shift-4` under such a source arrives as `$` or `4`: without an ASCII `key_char` the key name is used, upper-cased with shift.
- the time a key takes in a big file. Each vi key copies the whole text once (twice for an edit), which is a few milliseconds for 10 MB, not measured.

Limits:

- **Not built:** no block cursor (gpui-kit has no caret-shape option), so the thin caret stands before the character a command acts on. No `/` or `?` search (it would need a new prompt), no marks, macros, named registers, ex (`:`) commands, `ge`, `gJ`, `H M L`, block visual mode or `gv`.
- **`.` repeat:** visual-mode changes are not repeated by `.`, and a count on `o` and `O` is ignored. The text for `.` is taken by comparing the buffer at the start and the end of insert mode, so moving around with the arrows during an insert drops the typed part from the repeat.
- **Undo:** `cw` followed by typing is two undo steps (the change, then the editor's coalesced typing), not one as in vim, because the editor's transaction API is private.
- **Editor shortcuts in normal mode:** `cmd` and `alt` chords keep their editor meaning there. `cmd-v` pastes and `cmd-x` cuts, because the editor handles them as actions and not as text input. `cmd-z` undoes, `cmd-backspace` and `alt-backspace` delete, and `cmd-]` and `cmd-[` indent and outdent, all at the cursor. vi resyncs at the next key. Shift-Tab is caught (it does nothing) so it cannot outdent.
- **Input methods:** Escape during an input-method composition goes to the input method first, so leaving insert mode can take two presses.
- **Modes and cursors:** modes are per tab, so switching tabs keeps each tab's mode. Cursors added with alt-click are not detected.

Re-run after the merge into `main`: 161 unit tests pass, `NANOSUB_SELFTEST_VI` finished with 0 failures (exit 0) and the split-pane self-test still had 0 failures. No key was pressed on a real keyboard and nothing was looked at on screen (the screen was locked), so the caret, the status text, the visual selection, the physical Escape key and typing under an input method such as Zhuyin remain unchecked. Turn it on with `"vi_mode": true` or `Preferences: Toggle Vi Mode` and look before relying on it.

Looked at on screen with the Zhuyin input source selected: with `"vi_mode": true` a tab starts in `NORMAL` (the status bar said so right after a click), but the automation's key presses could not be used to check the commands: a `k` sent by the test tool reached nanosub as `key = "a"` with `key_char = "ㄇ"` (the Zhuyin letter on the `a` key), so vi saw `a` (append), went to `-- INSERT --`, and the following keys were composed by the input method (underlined bopomofo in the text). That is the key the layout reports, not something vi got wrong: vi falls back to the physical key when the character is not ASCII, so with Zhuyin selected the physical `a` key is vi's `a`. To use vi mode, select an English (ABC) input source. The commands themselves have therefore only been checked by the unit tests and the in-process self-test, not by real key presses.

`NANOSUB_SELFTEST_VI` is not stable across environments: it passed with 0 failures while the screen was locked (twice, before and after the vi merge), and later, with the screen on and the Zhuyin input source selected, the same three checks failed every time ("Toggle Vi Mode turns it on in normal mode", "the editor's text bounds are the same with vi on" where the bounds read `None`, and "the find field had the keyboard") on the build from before the plugin merge as well as after it, run directly and through the `.app` wrapper. The plugin merge did not cause it. Cause not found; I suspect the input source or the window not being drawn, but did not prove either. Treat the self-test as a check to run on an English input source with the window visible.

Looked at on screen with real key presses after the input source was switched to ABC (`"vi_mode": true`): a tab starts in `NORMAL`; `g g` went to line 1 and `x` deleted the character under the caret without typing anything into the text; `j` then `d d` deleted line 2 and `u` brought it back; `i` showed `-- INSERT --` and typed text (with the completion popup, as in any tab); `ctrl-[` returned to `NORMAL`; `0`, `v`, `e`, `d` deleted a word; `shift+g` jumped to the last line. The earlier failures with the Zhuyin source were the input source: the test tool's keys arrived as `key = "a"` with the Zhuyin letter. Not checked: the physical Escape key (the test tool cannot send it), `.`, counts, `p`/`P` and the visual-line commands by hand (they are covered by the unit tests).

## Plugins

nanosub's counterpart of Sublime Text's Python plugins, but out of process and in any language: a plugin is a program that nanosub starts and talks to over the program's standard input and output, one JSON-RPC 2.0 message per line (a much smaller cousin of LSP). Nothing happens unless the plugins folder has plugins in it. The pure parts are in `src/plugin.rs` (no gpui): the manifest, line framing, message parsing, request matching with timeouts, the checks on every editor call, and the per-plugin state machine (lazy start, restarts, the command in flight). The glue is in `main.rs`.

**Safety.** A plugin is an ordinary program that runs with your user account's privileges, exactly like a command you type in a shell. It can read and write any of your files, start other programs and use the network, whatever nanosub's API allows. Install only plugins you trust. What nanosub itself guarantees:

- Plugins are loaded only from your plugins folder. Nothing in an opened project (including `.nanosub-project`) can add or start one.
- The API has no call that writes a file or runs a command. A plugin's edits go into the buffer like typing, and you save as usual.
- The API refuses to read or edit a tab shown in the read-only large-file viewer.
- A plugin that sends broken or oversized messages, hangs or crashes cannot crash or freeze nanosub. The self-test below checks each of these.

### Installing a plugin

Each plugin is a folder `~/Library/Application Support/nanosub/plugins/<folder>/` with a `plugin.json` (`NANOSUB_PLUGINS_DIR` points nanosub at another plugins folder):

```json
{
  "name": "Word Count",
  "command": ["python3", "word_count.py"],
  "commands": [{"id": "count", "title": "Count Words"}],
  "events": ["on_save", "on_load"],
  "timeout_ms": 10000
}
```

- `name` (required) is shown before every command title: the palette lists `Word Count: Count Words`, and `keymap.json` binds that title like any other command, for example `{"keys": "f6", "command": "Word Count: Count Words"}`.
- `command` (required) is the program and its arguments. The program runs in the plugin's folder. A program with a `/` in it (`./run.sh`) is taken relative to that folder. A bare name (`python3`) is looked up on `PATH`. A nanosub started from the Finder gets the system's short `PATH` (`/usr/bin:/bin:/usr/sbin:/sbin`), so write `/opt/homebrew/bin/node` and the like in full.
- `commands` lists `{"id", "title"}`, both non-empty strings.
- `events` can hold `on_save` and `on_load`. Other names are reported and ignored.
- `timeout_ms` is how long nanosub waits for the answer to a command. The default is 10,000 and the allowed range is 100 to 120,000.

Plugins are read once at start, in folder-name order, at most 64. Restart nanosub to add, remove or change one. A plugin whose `plugin.json` is broken is skipped, and the reason is printed on stderr (`nanosub: plugins: <folder>: ...`) and shown in the status bar at start. The same happens to a command whose full title is already taken (by a built-in command or an earlier plugin) and to a second plugin with the same name.

### How a plugin runs

- **Start.** A plugin is started on first use: when one of its commands runs or an event it subscribed to happens. It is never started at launch for nothing.
- **The process.** Its standard input and output are pipes to nanosub. Its standard error is nanosub's own, which goes to the terminal when nanosub was started from one and nowhere useful when it was started from the Finder. `NANOSUB_PLUGIN_NAME` holds its name. It runs in a process group of its own.
- **Staying up.** It should keep running and read messages until its standard input closes, then exit.
- **Quit.** When nanosub quits, every plugin's process group is killed (`SIGKILL`), so programs a plugin started go too. If nanosub itself dies, the plugins see their input close.
- **Exits and timeouts.** If a plugin exits, or does not answer a command in time (nanosub then kills it), the status bar says so and the next use starts it again. After 3 such ends it is turned off until nanosub restarts, with a dialog saying so. A plugin whose program cannot be started (missing, not executable) gets a dialog once and is turned off.
- **Busy.** A plugin runs one command at a time. A second command of the same plugin while the first is still running is refused with a notice.
- **Polling.** Nothing waits for a plugin on the window's thread. Writes go through a writer thread per plugin, and a reader thread cuts and parses the plugin's output. The window picks the results up every 10 ms while a command runs and every 100 ms when the plugin is idle.

### Messages

One JSON object per line, UTF-8, ending in `\n`. A line may be at most 32 MB (33,554,432 bytes). A longer line from a plugin is dropped without being kept in memory and reported in the status bar, and the next line is read normally. nanosub keeps to the same limit: an answer that would be longer once escaped as JSON (16 MB of quotes is 32 MB of `\"`) is replaced by a `-32004` error. Blank lines are ignored. `"jsonrpc": "2.0"` is sent on every message; on messages from plugins it may be left out, but if present it must be `"2.0"`.

From nanosub to the plugin:

| Message | Kind | `params` |
|---|---|---|
| `run_command` | request (has an `id`, answer it) | `id` (the command id from `plugin.json`), `file` (path or `null` for an untitled tab), `language` (the file extension in lower case, or `null`), `selection` (`{"start", "end"}`, byte offsets), `cursor_line` (1-based), `read_only` (true for the large-file viewer) |
| `on_load` | notification (no `id`, do not answer) | `file`: a file was opened in a tab |
| `on_save` | notification | `file`: a tab was written to disk successfully |

Answer `run_command` with `{"jsonrpc": "2.0", "id": <the same id>, "result": <anything>}`, or with `"error": {"code": <number>, "message": "..."}`, which the status bar shows as `<Plugin>: <Command> failed: <message> (<code>)`. Until that answer arrives, the plugin can call the editor.

From the plugin to nanosub, requests with an `id` (a number or a string) that nanosub answers on the plugin's standard input:

| Method | `params` | `result` |
|---|---|---|
| `get_text` | none for the whole text, or `start` and `end` | `text`, `start`, `end`, `length` (of the whole text). More than 16 MB is refused: ask for a range |
| `get_selection` | | `start`, `end` |
| `replace_range` | `start`, `end`, `text` | `start`, `end` of the new text. One undo step; the caret ends after the new text |
| `set_selection` | `start`, `end` | `{}` |
| `insert_at_cursor` | `text` | `start`, `end`. Replaces the selection, as typing does; one undo step |
| `get_file_path` | | `file` (path or `null`) |
| `show_message` | `text`, optional `dialog: true` | `{}`. The status bar for 8 seconds (one line, 2,000 characters at most), or a dialog |

Rules for these calls:

- **Offsets.** Every offset is a UTF-8 byte offset into the tab's text. In Python that is `len(text[:i].encode())`, not `i`. An offset inside a character, between the `\r` and `\n` of a line ending, or past the end is refused.
- **Which tab.** Every call except `show_message` works only while the plugin's own `run_command` is unanswered. It works on the tab that was active when the command started, even if you switched tabs since.
- **When the tab changes.** If that tab was closed, or its text was changed by anything other than this plugin's own calls (your typing, a reload from disk, trim on save), every further call of that command is refused and nothing is changed. This is checked with a hash of the whole text at each call, not with a counter of change events, because the editor reports its own changes a frame late and some changes, such as a reload, report none.
- **Saving.** Edits mark the tab unsaved. nanosub never saves for a plugin.
- **Other messages.** Notifications from a plugin are ignored. An answer whose `id` nanosub is not waiting for (never sent, or already timed out) is ignored and reported in the status bar. So is any line that is not valid JSON-RPC.

Error codes in answers to the plugin: `-32601` unknown method (for example `write_file`, which does not exist), `-32602` bad parameters (wrong type, a range out of bounds or not on a character boundary), `-32001` no command is running, `-32002` the tab was closed or its text changed, `-32003` read-only large-file viewer, `-32004` the text asked for is over 16 MB.

A conversation for the command above with `hello world` selected in `notes.txt`. nanosub's lines start with `>` and the plugin's with `<`. The plugin lines are what the example below printed when these nanosub lines (written from the code, not captured from a running nanosub) were piped into it. Key order is not part of the protocol, so parse with a JSON library:

```
> {"jsonrpc":"2.0","id":1,"method":"run_command","params":{"file":"/Users/me/notes.txt","language":"txt","selection":{"start":0,"end":11},"cursor_line":1,"read_only":false,"id":"count"}}
< {"id": 1, "method": "get_text", "params": {"start": 0, "end": 11}, "jsonrpc": "2.0"}
> {"jsonrpc":"2.0","id":1,"result":{"text":"hello world","start":0,"end":11,"length":12}}
< {"id": 2, "method": "show_message", "params": {"text": "2 words in the selection"}, "jsonrpc": "2.0"}
> {"jsonrpc":"2.0","id":2,"result":{}}
< {"id": 1, "result": null, "jsonrpc": "2.0"}
```

The plugin's request ids and nanosub's are separate: `"id": 1` from the plugin is the plugin's own request, while `"id": 1` with `"result"` answers nanosub's request 1.

### A complete example: Word Count in Python

`~/Library/Application Support/nanosub/plugins/word-count/plugin.json`:

```json
{
  "name": "Word Count",
  "command": ["python3", "word_count.py"],
  "commands": [{"id": "count", "title": "Count Words"}]
}
```

`~/Library/Application Support/nanosub/plugins/word-count/word_count.py` (no need to make it executable, since `python3` runs it). This is, character for character, the file the self-test below installs and runs. It uses only the standard library. The self-test ran it with the `python3` first on the PATH, which on this machine is python.org's 3.13.1. Piping the conversation above into it by hand used `/usr/bin/python3` (3.9.6):

```python
#!/usr/bin/env python3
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
```

Then run Word Count: Count Words from the command palette (cmd-shift-p), or bind it in `keymap.json`. With nothing selected it counts the whole file, and the status bar shows `Word Count: 3 words in the file`.

### How it was checked

- **Unit tests.** `cargo test --release` runs 196 tests (161 before). The 35 new ones are in `src/plugin.rs`:
  - manifests: valid, broken in ten ways, partly bad (warnings), the timeout clamped, the folder override;
  - discovery: folder order, a broken folder, a duplicate name, a title that clashes with a built-in;
  - framing: partial lines, several messages per read, a byte at a time, CRLF, blank lines, an oversized line dropped without being buffered while the next line survives;
  - message parsing: 13 kinds of malformed input, all errors and none a panic;
  - id matching and timeouts on a fake clock: a string id is not a numeric id, answered twice, a late answer after the timeout;
  - parameter types (negative, fractional, missing), unknown methods including `write_file`;
  - ranges on character boundaries and not inside CRLF; the 16 MB `get_text` limit;
  - the stale, closed and read-only checks; an answer over the line limit once escaped;
  - the state machine, driven through a fake process: lazy start, one command at a time, timeout then stop then restart, a disabled plugin after 3 exits, a plugin that cannot start, events only to subscribers, a flood handled 64 messages per poll, and calls sent just before the answer still running inside the command;
  - three with real `/bin/sh` processes: an echo and its exit code, killing the process group (a backgrounded `sleep` dies with it), a missing program.
- **`NANOSUB_SELFTEST_PLUGINS=1 target/release/nanosub`.** It writes a scratch folder in the temporary directory (removed at the end when every check passed, kept otherwise) and points the settings, snippets, keymap and session files there itself, so it never reads the real Application Support folder. The single-instance socket is never used under a self-test. The folder holds six plugins, a broken `plugin.json`, two text files, a 1.26 MB file for the large-file viewer (threshold set to 1 MB in the scratch settings), and a keymap binding `f6` to `Edit Demo: Stamp Selection`. The plugins are real processes: Edit Demo, Crash Demo, Hang Demo and Garbage Demo are `/bin/sh` scripts using `sed`, Missing Demo names a program that does not exist, and Word Count is the Python example above. The test opens the files in a real window and runs every command through `run_palette_command`, the function the palette and key bindings call. It quits through `cx.quit()` so the real quit hook stops the plugins, then checks from outside that every recorded plugin process (and the hanging plugin's `sleep`) is gone, and exits with the number of failures. It takes about 9 seconds. All 32 checks passed (exit status 0) in the last two runs; three earlier runs, before the `insert_at_cursor` checks were added, passed all 30 they had:
  1. The plugin commands are listed with their plugin's name; the broken `plugin.json` is reported at start; no plugin runs before it is used.
  2. Opening a file delivers `on_load` with the canonical path to the one plugin that subscribed, which starts then, and to no other.
  3. In the real command palette, typing `stamp selection` puts `Edit Demo: Stamp Selection` on top, and Enter runs it. The plugin reads the selection with `get_text`, replaces it with `replace_range` (`hello` became `[hello]`) and calls `show_message`. The tab is unsaved and the file on disk unchanged.
  4. One Undo (the editor's own action) brings back `hello world`. A command that calls `set_selection` (6 to 11), `get_selection` (answered `6 11`) and `insert_at_cursor` gives `hello X`, and one Undo brings back `hello world` again.
  5. `f6`, sent through `Window::dispatch_keystroke`, runs the command through the `keymap.json` binding.
  6. `get_file_path` gives the file. After a save, `on_save` arrives and the file has the plugin's edit.
  7. Typing into the tab while the plugin sleeps between `get_text` and `replace_range` makes the edit fail with `-32002`, and the text has only the typing.
  8. An edit sent after the plugin answered `run_command` fails with `-32001`. `write_file` fails with `-32601`, a range past the end with `-32602`, and no file appears.
  9. A second command while one runs is refused. Closing the tab while the plugin sleeps makes its edit fail with `-32002`.
  10. On the large-file viewer tab, `get_text` fails with `-32003`, the tab stays clean and the file's bytes are unchanged.
  11. A plugin that exits with code 7 is reported three times and restarted twice. After the third exit it is turned off with a dialog, and a fourth run does not start it.
  12. A plugin that never answers: during the wait a 100 ms timer on the window's thread fired at most 6 ms late (so the window was not blocked). After the 1 s `timeout_ms` the command failed with the timeout message and the plugin was stopped.
  13. A plugin that sends non-JSON, a cut-off object, a JSON array, a 33,554,500-byte line, an answer to an id nanosub never used and a notification, then its real answer: each problem is a notice, nothing crashes, and the real answer still ends the command normally.
  14. The plugin whose program is missing gets the "could not be started" dialog.
  15. The Python example reports `3 words in the file`. (It is installed only if `python3` on the PATH starts and exits cleanly, because on a Mac without the command line tools `/usr/bin/python3` is a stub that offers to install them; otherwise the test prints that it skipped it.)
  16. After quit, all 7 recorded plugin processes are gone. I also checked from the shell that no plugin process (including Python) was left after the runs. After an earlier run where nanosub was killed with `SIGTERM` instead of quitting, the shell and Python plugins all exited by themselves when their input closed.
- **A deliberate break.** I removed the stale-text check from `plugin_call`. The self-test then failed exactly one check: the late edit went into the buffer (`STALEUSER hello [world]`). The check was restored.
- **The other self-tests.** The split-pane self-test still has 0 failures. The vi self-test (`NANOSUB_SELFTEST_VI`, one scratch file) failed the same 3 checks in 3 runs in a row: the status after Toggle Vi Mode, the editor's text bounds with vi on, and the find field having the keyboard. All three depend on a frame being drawn within the test's fixed pauses. Two of those runs were made while another build was compiling; the first was not, and I cannot explain it. Every later run passed with 0 failures: this branch's binary 3 times, the binary of the first plugin commit twice and `main`'s binary once. The plugin code does not run in that test (no plugins are loaded under a self-test unless `NANOSUB_PLUGINS_DIR` is set), so I take it to be timing, but that is not proven.

What the self-test cannot show:

- **Nothing was looked at.** The screen of the test machine was locked: the plugin rows in the palette as drawn, the notice in the status bar, and the dialogs. Under the self-test the dialogs are recorded instead of opened. The first run showed that an open dialog keeps `cx.quit()` from quitting, as the large-file guard self-test had already found. So the "could not be started", "turned off" and `"dialog": true` dialogs have never been opened.
- **No real input.** No key was pressed on a real keyboard: `f6` and the palette typing went through gpui's own keystroke dispatch, not macOS.
- **Other environments.** A nanosub started from the Finder (short `PATH`, standard error going nowhere) was not tried.
- **Not measured or not tried.** Several plugins with commands in flight at once; `get_text` on a large text (each call copies the whole text once to hash it, so a 10 MB file costs a few milliseconds per call); whether the editor merges two quick `replace_range` calls into one undo step (each call is one `replace`, so at least one step each).

### Limits

- Two events only (`on_save`, `on_load`). There is no `on_modified`, and opening a tab from a restored session, or a reload from disk, sends no `on_load`.
- Editor calls only inside a command. A plugin cannot change text in response to an event or on its own timer.
- Only the main selection is seen and set; extra cursors are ignored.
- No output panel or palette of its own: status-bar notices and dialogs only.
- Plugins are read at start only. A turned-off plugin stays off until nanosub restarts.
- The process is stopped with `SIGKILL` to its group, with no grace period. A plugin that wants to clean up should do it when its input closes.
- When a command starts while the plugin is idle, the first poll can be up to 100 ms away.
- A plugin's standard error is not captured or shown in nanosub.

Looked at on screen: with the README's Python example in a scratch plugins folder (`NANOSUB_PLUGINS_DIR`) and `{"keys": "f6", "command": "Word Count: Count Words"}` in `keymap.json`, pressing F6 in a 3-line Rust file made the status bar show `Word Count: 7 words in the file`. The palette rows, the "could not start" and "turned off" dialogs were not looked at.

## Minimap

A narrow strip (90 px) at the right edge of every editor pane draws the whole document as tiny bars, one per run of non-blank characters (tabs expanded with the tab's tab size), in the theme's text colour at 40% opacity, with a translucent box over the lines the editor shows. Clicking outside the box puts the clicked line in the middle of the editor; pressing on the box and dragging moves it, and the editor follows. Neither moves the cursor: both scroll the editor through `set_scroll_y_f64`, the same call the editor's own scrolling uses, and the editor clamps it. `minimap` in the settings file (default false) turns it on for the window, and View: Toggle Minimap (command palette, no key; bindable in `keymap.json`) flips it for the session. As with vi mode, saving the settings file changes the window only when the `minimap` value itself changed. With the minimap off, the element tree is exactly what it was before this change.

How it is laid out and drawn:
- The editor gets the pane's width less 90 px, so soft wrap wraps at the narrower width and nothing covers text. The editor keeps its own scrollbar and change ticks, so from left to right a pane is text, scrollbar, minimap. In Sublime the minimap sits inside the scrollbar, so this order differs.
- One strip per editor pane in split layouts, sized with the pane. There is none for an empty pane, none for a large-file viewer tab (which has its own scrollbar), and none in distraction-free mode.
- Nothing is cached. Each frame, a canvas painted after the editor reads the editor's scroll position, line height and display map (so wrapped and folded lines count right) and draws only the rows that fit: the strip's height divided by 2 px, about 425 rows. Each of those lines is read from the rope only up to the last column the strip can show (103 columns at 0.8 px each). The work per frame therefore depends on the strip's size, not the file's. There is nothing to invalidate either: `set_value` (reload, conversions, Reopen with Encoding, trim on save) sends no change event, so a cache driven by change events would go stale. The brief suggested a cache. I did not build one because the drawn rows are cheap to summarize and this way they cannot be stale.
- Up to 20,000 lines, each line gets a 2 px row. A longer file puts several lines in one row (sqlite3.c: 14 lines per row) and draws the first line of each bucket.
- When the rows are taller than the strip, the strip scrolls with the editor like a scrollbar: the box's top is at `fraction × (strip height − box height)`, where `fraction` is how far the editor is scrolled, and the rows are offset so the bars under the box are the lines on screen. A drag maps the mouse back to that fraction, so the box stays under the mouse and cannot run away. The box is at least 8 px tall.
- The tunables are constants at the top of `src/minimap.rs`: `WIDTH`, `ROW_HEIGHT`, `BAR_HEIGHT`, `COLUMN_WIDTH`, `PADDING`, `TEXT_OPACITY`, `BOX_OPACITY`, `BOX_DRAG_OPACITY`, `MIN_BOX_HEIGHT`, `MAX_RUNS_PER_LINE`, `BUCKET_THRESHOLD`.

How it was checked:
- `cargo test --release` runs 225 tests (202 before). 22 of the new ones are in `src/minimap.rs`: line summaries (blank lines, words, tab stops, a tab size of 0, line endings, the column cap, including an endless line that is read only up to the cap, merging past 12 runs, wide characters), clipping bars to the strip, bucket sizes up to 10 million lines, the box in a file that fits and in one that scrolls the strip (top, middle, bottom), the rows drawn staying within the strip's height for 1,000, 271,131 and 10 million lines, rows and lines mapping both ways, a click centring the clicked line, a drag keeping the box under the mouse in a file that fits, one that overflows and a bucketed one, with a second drag to the same place asking for the same scroll, drags past the ends, and a strip too small for its box. One more test in `main.rs` checks that `minimap` is off by default, is listed in the default settings file, is ignored in a project file or with the wrong type, and has a palette command.
- `NANOSUB_SELFTEST_MINIMAP=1 NANOSUB_SELFTEST_FILES=<a 1,000-line scratch file>` (with scratch settings, session, keymap, snippets, plugins and socket paths) runs in a real window and calls the methods the mouse handlers call. It found nothing drawn while the minimap was off. View: Toggle Minimap turned it on, and the strip was then painted 90 px wide at the right of the editor, whose text area shrank by exactly 90 px (1,427 to 1,337 px). The geometry had 1,001 rows with the box at the top. A press on row 300 mapped to line 300, and after the next frame the editor's middle line was 300 (first line 279.6, 41.8 lines shown) with the cursor still on line 1. A press in the box followed by a 120 px drag put the box's top exactly where the mouse asked (339.2 px), again without moving the cursor. Text typed at the top of the file showed in the next frame's bars. Toggling off removed the strip and gave the editor its 1,427 px back. Three columns with a tab in the first two gave two strips, each ending at its pane's right edge, and none in the empty third pane. All 19 checks passed with the window painting (the screen was unlocked). The self-test reports a step whose strip was never painted (for example on a locked screen) instead of passing it.
- Scroll benchmark on a copy of sqlite3.c (271,131 lines, 14 lines per row), two runs each: with the minimap off, median 8.33 ms, p99 8.5 and 9.3 ms, 4 and 5 frames over 1.5x the median; with it on, median 8.33 ms, p99 16.3 and 16.7 ms, 8 and 9 slow frames. The median frame did not change, but about four more frames in 600 miss the 120 Hz deadline. I did not look into which part (reading the lines or the roughly 3,000 quads) costs the time.

Not seen on screen: I could not look at the window, so how the bars and the box look (size, density, opacity, light and dark themes), whether 90 px is a good width, the order text, scrollbar, minimap, a real mouse click and drag (including a fast drag over the editor and releasing outside the window), the pointer shape over the strip, and soft wrap with the minimap on were all not seen. The geometry above was checked in a real window but not by eye. The self-test found that gpui sends a mouse move with no button down between steps, which ends a press as a release does; with a real button held that should not happen, but it was not tried.

Limits: no syntax colours (one colour for all text), no hover highlight, the box is always shown (Sublime shows it on hover by default), characters are one column each (wide CJK characters are drawn half as wide as in the editor), a bucketed file shows only the first line of each bucket, folded lines are still drawn in the strip (the box and the scrolling skip them), and there is no `minimap` key in project files (it is a window setting).

Looked at on screen by me after the merge (`"minimap": true`, a 400-line Rust file): the strip is drawn at the right edge with tiny bars and a translucent box for the visible lines; a click near the top scrolled the editor to about line 53 and a drag moved the box and the text together (lines 216 to 258 shown); in two columns each pane has its own strip and the 4-line file's strip is short and does not cover text; a large-file viewer tab shows no strip, only its own scrollbar; `View: Toggle Minimap` (bound to F6 in a scratch keymap) turned the strip off and on. One odd observation that did not repeat: the very first launch of a freshly copied test build showed the file scrolled to its end (lines 381 to 401) with the cursor on line 1; the same build then opened at line 1 in four more launches, and with the minimap off, so I could not find the cause and did not change anything for it. If a file ever opens scrolled to the end with the minimap on, that is this.
