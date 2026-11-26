# nanosub

A small prototype of a Sublime Text style editor built on [gpui-kit](https://gpui-kit.com/component/editor/)'s `Editor` component with the `syntect` highlighter (the engine that reads Sublime's `.sublime-syntax` grammars).

Current scope: open one file given on the command line, highlight it by file extension, edit, `cmd-s` saves, `cmd-q` quits. No tabs, file tree, project search, command palette or settings yet.

```
cargo build --release
target/release/nanosub path/to/file.rs
```

## Measurements (Apple Silicon, one machine, release build)

| | nanosub | Sublime Text 4 build 4215 | nanozed 0.1.0 |
|---|---|---|---|
| Main binary | 8 MB | 27.8 MB (`sublime_text`) | 126 MB |
| Whole app | 8 MB (bare binary) | 140 MB (includes Python hosts and libs) | 129 MB |
| Window on screen | about 310 ms (about 270 ms with a 40k-line file) | not measured | about 260 ms to first frame (different measurement) |
| RSS | about 81 MB 4 s after start (about 102 MB with a 40k-line, 1.2 MB file) | 77 MB for the whole process tree of an instance that has run 5 days with the owner's own session (not a fresh start) | about 170 MB 20 s after start |

Not verified: that highlighting renders correctly (screen capture is blocked on the test machine, so it needs a visual check), Sublime's fresh-start memory and startup (measuring them means quitting the owner's running instance), and behavior beyond the gpui-kit documented limit of about 50,000 lines.

## Scroll benchmark

`NANOSUB_BENCH_SCROLL=1 target/release/nanosub big-file.rs` scrolls 40 px per frame for 600 frames, prints the frame interval median, p95, p99, max and the count of frames slower than 1.5x the median, then quits.

Not run yet: the test machine's screen was locked (`CGSSessionScreenIsLocked` true), so macOS delivered no frames to the window and the run stalled. This also means the startup and memory numbers above were taken without any frame having been drawn; they are window-on-screen times, not first-frame times. Rerun everything with the screen unlocked.
