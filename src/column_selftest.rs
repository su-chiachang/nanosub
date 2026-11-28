//! `NANOSUB_SELFTEST_COLUMN=1` with `NANOSUB_SELFTEST_FILES=<scratch file>`: column selection
//! through the window's real mouse path. It finds where two text positions are drawn, sends an
//! option-press at the first, a drag with the left button to the second and a release, types
//! one letter through the editor's text input, and checks every line of the block was replaced.
//! The scratch file must hold the seven lines this module writes into it.

use super::*;

pub(super) const LINES: [&str; 7] = [
    "fn main() {",
    "    let alpha = 1;",
    "    let b = 22;",
    "    let gamma_long = 333;",
    "    x();",
    "    let delta = 4444;",
    "}",
];

/// The text after the block from line 2, column 8 to line 4, column 12 is replaced by "X".
pub(super) fn expected_after_block() -> String {
    let mut lines: Vec<String> = LINES.iter().map(|line| line.to_string()).collect();
    for line in &mut lines[1..=3] {
        line.replace_range(8..12, "X");
    }
    lines.join("\n") + "\n"
}

impl Nanosub {
    pub(super) fn start_column_self_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let file = std::env::var("NANOSUB_SELFTEST_FILES")
            .unwrap_or_default()
            .split(':')
            .find(|path| !path.is_empty())
            .map(PathBuf::from);
        let Some(file) = file else {
            println!("selftest column: NANOSUB_SELFTEST_FILES needs a scratch file");
            cx.quit();
            return;
        };
        if std::fs::write(&file, LINES.join("\n") + "\n").is_err() {
            println!("selftest column: cannot write {}", file.display());
            cx.quit();
            return;
        }
        let file = std::fs::canonicalize(&file).unwrap_or(file);
        self.open_paths(vec![file.clone()], window, cx);
        if let Some(index) = self.buffers.iter().position(|buffer| buffer.path.is_none()) {
            self.remove_buffer(index, window, cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            let pause = || step_pause();
            // Wait until the file's tab is active, holds the seven lines and has been laid out.
            let written = LINES.join("\n") + "\n";
            let mut ready = None;
            for _ in 0..20 {
                cx.background_executor().timer(pause()).await;
                ready = this
                    .update(cx, |this, cx| {
                        let buffer = this.active_buffer()?;
                        let editor = buffer.editor.read(cx);
                        (buffer.path.as_deref() == Some(file.as_path())).then(|| (editor.text().to_string(), editor.text_bounds().is_some()))
                    })
                    .ok()
                    .flatten();
                if matches!(&ready, Some((text, true)) if *text == written) {
                    break;
                }
            }
            if !matches!(&ready, Some((text, true)) if *text == written) {
                println!("selftest column FAIL the file's tab never became ready: {ready:?}");
                println!("selftest column: 1 failure(s)");
                cx.update(|_, cx| cx.quit()).ok();
                return;
            }
            // Where the caret is drawn at (line, column), in window coordinates.
            let mut points = Vec::new();
            for (line, column) in [(1u32, 8u32), (3, 12)] {
                this.update_in(cx, |this, window, cx| {
                    if let Some(buffer) = this.active_buffer() {
                        buffer.editor.update(cx, |editor, cx| {
                            editor.set_cursor_position(CursorPosition::new(line, column), window, cx)
                        });
                    }
                })
                .ok();
                cx.background_executor().timer(pause()).await;
                let point = this
                    .update(cx, |this, cx| {
                        let editor = this.active_buffer()?.editor.read(cx);
                        // Already in window coordinates.
                        let (caret, line_height) = editor.cursor_layout()?;
                        Some(caret.origin + point(px(1.0), line_height / 2.0))
                    })
                    .ok()
                    .flatten();
                points.push(point);
            }
            let (Some(Some(from)), Some(Some(to))) = (points.first().copied(), points.get(1).copied()) else {
                println!("selftest column NOT PAINTED: no caret geometry");
                cx.update(|_, cx| cx.quit()).ok();
                return;
            };
            let alt = Modifiers { alt: true, ..Default::default() };
            // Not inside `this.update`: the window dispatches into this view.
            cx.update(|window, cx| {
                window.dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position: from,
                        modifiers: alt,
                        click_count: 1,
                        first_mouse: false,
                    }),
                    cx,
                );
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: to,
                        pressed_button: Some(MouseButton::Left),
                        modifiers: alt,
                    }),
                    cx,
                );
                window.dispatch_event(
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position: to,
                        modifiers: alt,
                        click_count: 1,
                    }),
                    cx,
                );
            })
            .ok();
            cx.background_executor().timer(pause()).await;
            let result = this
                .update_in(cx, |this, window, cx| {
                    let buffer = this.active_buffer()?;
                    let editor = buffer.editor.clone();
                    let range = editor.read(cx).selected_range();
                    editor.update(cx, |editor, cx| editor.replace_text_in_range(None, "X", window, cx));
                    Some((range, editor.read(cx).text().to_string()))
                })
                .ok()
                .flatten();
            let expected = expected_after_block();
            let ok = match &result {
                Some((_, text)) => *text == expected,
                None => false,
            };
            println!(
                "selftest column {} option-drag from {from:?} to {to:?} replaces the block on lines 2 to 4: {result:?}",
                if ok { "ok  " } else { "FAIL" }
            );
            println!("selftest column: {} failure(s)", if ok { 0 } else { 1 });
            if std::env::var("NANOSUB_SELFTEST_COLUMN").as_deref() != Ok("keep") {
                cx.update(|_, cx| cx.quit()).ok();
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn the_expected_block_edit_replaces_four_columns_on_three_lines() {
        let text = expected_after_block();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[1], "    let Xa = 1;");
        assert_eq!(lines[2], "    let X22;");
        assert_eq!(lines[3], "    let Xa_long = 333;");
        assert_eq!(lines[4], "    x();");
    }
}
