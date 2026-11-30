# nanosub: feature list and implementation phases

Compared against Sublime Text 4 using its official documentation and release blog (read 2026-11-27 by research agents; paraphrased, not copied). Status words mean what the README's "verified" notes say: **done** = built and checked with real input, **partial** = built, parts unchecked, **none** = not started, **skip** = not feasible or not worth it here.

## Sources and gaps

Read: docs index, Settings, Indentation, Key Bindings, Multiple Selection, Column Selection, Tab Multi-Select, Git Integration, Incremental Diff, Indexing, Command Line, Completions, Distraction Free, Vintage, Projects, Font, Spell Checking, Build Systems, Packages, File Patterns, Themes, Color Schemes, and the release posts for builds 4142 to 4213.

**Not obtained**: the pages for Goto Anything, Command Palette, Find / Find in Files / Replace, Bookmarks, Code Folding, Snippets, Auto Complete, and the full default-settings list (the official index does not list them and the unofficial docs site gave no usable links). Phase 2 and the settings in phase 1 that are marked "check" therefore need those pages before work starts; nothing below about them is taken from memory.

## Feature list

| Area | Sublime Text | nanosub now | Status |
|---|---|---|---|
| Tabs | tabs, close button, reorder by drag, reopen closed file, open tabs after current | tabs, close button, keyboard reorder, `open_tabs_after_current`, Save All, close other / to the right / all (palette and tab menu) | partial; drag is **skip** (gpui-kit `Tab`) |
| Split panes (layouts, groups) | layouts (`alt-cmd-1` and so on), focus group N (`ctrl-N`), move tab to group N (`ctrl-shift-N`); other details (divider dragging, cloned views) not checked against the docs | single, 2 or 3 columns, 2 or 3 rows, 2x2 grid; a tab bar per group; focus and move tab to group N, next, previous; draggable dividers between panes (double click evens them); layout, groups and pane sizes kept in the session | partial (no custom layouts, no cloned views: one file is in one group; dividers dragged and double-clicked on screen with a real mouse) |
| Tab multi-select | several tabs shown split | none | none (split panes now exist) |
| Goto Anything | fuzzy file open, `:line`, symbol and word prefixes, preview, `goto_anything_exclude_gitignore` | fuzzy open, `name:line`, project root by `.git` | partial |
| Command palette | all commands | 116 commands, fuzzy filtered, each with its key binding | partial |
| Multiple selection | add line above/below (ctrl-shift-up/down), Quick Add Next (cmd-d), Skip, Find All, Split into lines, Undo Selection, Esc to one | ctrl-shift-up/down and cmd-alt-up/down, Quick Add Next (cmd-d), Find All (ctrl-cmd-g), Split into lines (cmd-shift-l), Quick Skip Next (cmd-k cmd-d), Undo Selection (cmd-u) for Quick Add Next runs | partial (Undo Selection only drops the last added; real cmd chords not tried under the Zhuyin input source) |
| Column selection | option-drag | option-drag (gpui-kit), option-click adds a cursor, `ctrl-shift-up`/`down` | partial (no add or subtract with `cmd-option`, no middle-button drag; the drag checked by a self-test through the window's event path, not with a real mouse) |
| Editing commands | toggle comment, line operations, sort, case, brackets | toggle line and block comment; duplicate, delete, swap and join lines; sort, reverse, unique, remove empty lines; upper, lower, title and swap case; matching bracket, expand to brackets, line and indentation; Notepad++'s Column Editor (text or numbers on each selected line) | partial (active selection only) |
| Find | find bar with regex/case/word/in-selection toggles | gpui-kit find panel with replace (`cmd-f`, `cmd-alt-f`): case toggle, Replace, Replace All; `cmd-e`, `cmd-g`, `cmd-shift-g`, `cmd-i` | partial (no regex, whole-word or in-selection toggles) |
| Find in files | context lines, side by side, max file size, binary patterns, history | `re:` regex, 200 hits, 2 MB cap, no toggles; Find and Replace in Open Files over the tabs' unsaved text (Notepad++) | partial |
| Replace in files | with preview | `find => replacement`, preview, explicit apply | done |
| Indentation | detect, tab/space conversion, auto indent, smart indent, `use_tab_stops`, `indent_to_bracket` | `tab_size`, `translate_tabs_to_spaces`, `detect_indentation`, tab/space conversion commands | partial (no smart indent, `use_tab_stops` or `indent_to_bracket`) |
| Settings | layered user, syntax-specific and project settings | one JSON file, live reload, editor-settings overrides in `.nanosub-project`, and a settings screen (`cmd-,`) with search that writes the file key by key | partial (no syntax-specific settings; the screen does not show project overrides) |
| Key bindings | `.sublime-keymap` | `keymap.json`: any palette command to any keys, `null` unbinds, optional context | partial (no command arguments, restart to apply) |
| Hot exit and session | `hot_exit`, remember open files, per-project | session restore, autosave 30 s, `hot_exit` setting (off: quitting asks about unsaved tabs) | done (not per project) |
| External changes | `reload_file_in_background`, no undo restore if file changed | reload when the tab is clean, warn and confirm when it has unsaved edits; Notepad++'s Monitoring (tail -f): read-only, follows the end | done (no setting to turn it off) |
| Encodings | many, reopen with encoding, default encoding | UTF-8, UTF-16 with BOM, fallback for non-UTF-8 files, Reopen with Encoding for 15 encodings (also in the large-file viewer), strict decoding, refusal to save unencodable text | partial (no `fallback_encoding` setting) |
| Line endings | indicator, convert, default line ending | indicator, convert to LF or CRLF, `default_line_ending` | done |
| Recent files | Open Recent files and projects | File: Open Recent (files, then folders), kept in the session, Clear Recent Items | done (folders instead of project files) |
| Set syntax | syntax menu per view | View: Set Syntax over the bundled grammars, kept in the session | done |
| Status bar | line, column, selections, syntax, indentation, branch | line, column, selection length, git branch, ending, encoding, syntax | partial |
| Sidebar | folders, git badges, `sidebar_on_right`, resize | a tree per project folder with a root row, icons, git badges and folders without files, refreshed from disk every few seconds, `sidebar_on_right`, drag to resize; right-click New File, New Folder, Rename, Delete (to the Trash), Reveal in Finder, Copy Path | partial (no drag and drop; outside changes show within about six seconds, by polling) |
| Projects | `.sublime-project` folders, include/exclude, settings overrides | several folders per window (palette, sidebar menu, `nsub folder`), kept in the session; Goto Anything, find and replace across them; `.nanosub-project` with include/exclude patterns, editor-settings overrides and build systems | partial (no `folders` key in the project file, so no project file to open; one window) |
| Command line | `subl file:line`, `-w`, `-n`, `-a`, EDITOR, single instance | `nsub file:line:col` and `nsub folder` (starts the app in the background when needed), `-w`, `-a`, single instance over a Unix socket | partial (no `-n`: one window) |
| Git | status badges, branch name, diff against index or HEAD | branch name, sidebar badges | partial (no diff against git) |
| Incremental diff | gutter markers, next/previous change, hunk view and revert | gutter markers against the saved text (`mini_diff`), next/previous change (`ctrl-.`, `ctrl-,`) | partial (no hunk view or revert, not against git) |
| Completions and snippets | word and index completions, snippets with tab stops | word completion from the current file; snippets (`$1`, `${1:default}`, `$0`, built-in and `snippets.json`) expanded with Tab | partial (no mirrors, no project index, no `.sublime-snippet` files) |
| Indexing, Goto Definition and Symbol | background symbol index | Goto Symbol in the active file (`cmd-r`) | partial (no project index, no Goto Definition) |
| Build systems | `.sublime-build`, `file_regex`, output panel | `build_systems` in the project file, defaults, output panel, F4 | partial (no variants, no save-before-build) |
| Distraction free | centered, no chrome | centred column, no chrome (`ctrl-cmd-shift-f`) | partial |
| Vintage mode | vi subset | normal, insert, visual and visual-line modes; motions, operators and text objects with counts, `.`, one register, `* # n N`; `vi_mode` setting and Preferences: Toggle Vi Mode | partial (no `/` search, marks, macros, ex commands or block cursor; core motions and operators checked on screen with real keys under an English input source, `.`, counts, `p`/`P` and Escape only by tests) |
| Bookmarks | toggle, next/previous, clear, select all (Sublime); also Notepad++'s bookmark line operations | toggle, next/previous, clear, Go to Bookmark list; gutter and scrollbar marks that follow edits; kept in the session | partial (no select all, no bookmarked-line operations) |
| Rulers and line highlight | `rulers`, `highlight_line` | `rulers` (vertical lines, follow horizontal scroll), `highlight_line` (on by default), both on the settings screen | done |
| Matches of the selection | `match_selection` | highlights the word at the cursor or the selected text elsewhere in the tab; on the settings screen | done |
| Spell checking | Hunspell | none | none |
| Themes and colour schemes | `.sublime-theme`, `.sublime-color-scheme` | light, dark, system, bundled Foxberry and Foxberry Contrast, and a theme-set JSON file (`theme_file`); Preferences: Select Theme and Select Font, font size up, down and reset, written back to `settings.json` | partial (Sublime's own formats are not read; no live preview while moving through the lists) |
| Plugin API | Python plugins in a bundled host, many events and APIs | out-of-process plugins in any language over JSON-RPC on stdin/stdout: palette commands (bindable in `keymap.json`), `on_save` and `on_load`, get and replace text, selection, messages; lazy start, timeouts, restart limit | partial (two events, edits only inside a command, no panels; a keymap-bound example plugin seen working on screen, palette rows and error dialogs not looked at) |
| Minimap | yes | strip at the right of each editor pane, visible-range box, click and drag to scroll, buckets above 20,000 lines; `minimap` setting (default off), View: Toggle Minimap | partial (no syntax colours, no hover box; click, drag, split panes and toggle checked on screen) |

## Implementation phases

Each phase ends with real-input checks where the tool allows them, and a README note that says what was not checked. Known tool limits on this machine: the key tool cannot send Escape, `cmd-q` needs a system grant, and `ctrl-g` is swallowed by another app.

**Phase 1: cheap editing parity. Done except `rulers` and `highlight_line` (need custom drawing and their settings docs, which I did not get).** Built and checked: trim on save, newline at end of file, `hot_exit`, `sidebar_on_right`, Reopen Closed Tab, line-ending and indentation conversion commands, `default_line_ending`, indentation detection, and a fix so CRLF files stay CRLF when lines are typed.

**Phase 2: Goto Anything and Find depth. Partly done:** `.gitignore` respected, recent files first, `case:` and `word:` flags for find and replace are built and checked. Still open and still blocked on the missing Goto Anything / Find docs: prefix modes inside Goto Anything, file preview, a replace field in the file-level find bar, find-in-files context lines and size settings.

**Phase 3: robustness. Mostly done:** external change detection (reload when clean, warn and confirm when dirty) and encodings (fallback for non-UTF-8 files, Reopen with Encoding for 15 choices, strict decoding, refusal to save unencodable text) are built and checked, and so is `open_tabs_after_current` (self-tests, not on screen). Still open: deleted-file handling in restored sessions, the large-unsaved-file prompt on quit, a `fallback_encoding` setting.

**Phase 4: command line and projects. Mostly done.** `nanosub file:line:col`, single instance over a Unix socket and `-w` are built, and the `nsub` command (starts nanosub.app in the background when it is not running) was checked on screen, including `-w` released by closing the tab. Several project folders per window are built (Add Folder, Remove Folder, `nsub folder`, `-a`, kept in the session, Goto Anything, find and replace across them) and checked on screen. `.nanosub-project` (include/exclude patterns, editor-settings overrides) is built and unit-tested but not tried in the GUI. Still open: a `folders` key in `.nanosub-project`, and `-n` (needs more than one window).

**Phase 5: visual and git-aware UX. Mostly done:** change markers against the saved text with next/previous change, branch name in the status bar, git status badges in the sidebar, distraction-free mode and a resizable sidebar are built. Still open: revert hunk and a diff against git.

**Phase 6: completions and snippets.** Word completion from the open file through gpui-kit's completion provider, then a snippet subset (tab stops, default text, mirrored fields, a few variables). Exit: typing and Tab in a scratch file.

**Phase 7: decide with the user before starting.** Symbol index and Goto Definition (per-language extraction), build systems (run a command, `file_regex`, output panel), Vintage-style modal editing (a first subset built, see the README's Vi mode section), split panes (built, see the README's Split panes section) and tab multi-select, spell checking, a colour-scheme file format. Each is a subsystem; cost and value should be weighed once phases 1 to 6 are in.

**Never (for this prototype):** an in-process Python plugin host and Sublime's Python API (a small out-of-process plugin protocol was built instead, see the README's Plugins section), Sublime Merge links, tab drag reorder unless gpui-kit adds it.

**Platforms (not in Sublime's list).** Done: CI on macOS, Ubuntu and Windows; a Linux build (app folder, Reveal, Trash); a Windows build (localhost socket with a token instead of the Unix socket, process groups ended with `taskkill /T`, positioned reads in the viewer, Explorer and the Recycle Bin, `%APPDATA%`, GUI subsystem attaching to a parent console); Windows and Linux keys (Ctrl for Cmd, with listed exceptions and a collision test). Both builds pass the tests in CI and have never been run on a desktop. A pushed `v*` tag makes a draft GitHub release with the three builds and checksums (not yet run on a real tag). Next: signing (Apple notarization, a Windows certificate) and an Intel or universal macOS build, if wanted.

## Performance and measurement plan

After each phase: rerun the startup, memory and scroll benchmarks and the ten-fixture save fidelity check, and record them in the README. The 4200 post highlights multi-cursor editing with very large cursor counts, so before adding more multi-cursor features, time gpui-kit's cursor handling with a few thousand cursors. Sublime numbers in the README's first table have not been re-measured.

## Large-file follow-ups (from the sqlite3.c work)

Done: incremental background highlighter, viewport-first colouring, speed-optimised syntect build (see the README's large-file section), a parallel first parse (2.7 s instead of 14 s on sqlite3.c, at about 35 MB more memory; `parallel_parse` setting), and a read-only, memory-mapped viewer for files of `large_file_threshold_mb` (16 MB) and more, measured on 1 GB files (see the README's Huge files section). Also done since: on-screen checks of the viewer, keyboard selection (shift and cmd-shift keys, `cmd-a`, double- and triple-click), legacy encodings in the viewer (Reopen with Encoding, kept in the session), and correct positions for wide characters and emoji. Open: an upstream fix for the accessibility cost on huge documents, accessible text for the visible rows in the viewer, files over 1 GB, faster layout of very long rows of wide characters, and editing huge files (would need a piece table over the mapping instead of gpui-base's `EditorState`).
