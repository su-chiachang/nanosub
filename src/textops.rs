//! Text commands that change the lines around the selection: comments, line operations,
//! sorting, case. Each takes the whole text and the active selection (byte offsets) and
//! returns one edit, so the command is a single undo step. gpui-kit cannot list extra cursors,
//! so these act on the active selection only.

use std::ops::Range;

/// Replace `range` with `text`, then select `selection` (offsets in the new text).
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
    pub selection: Range<usize>,
}

/// The line comment and block comment markers for a language name (a file extension, as the
/// highlighter uses).
pub fn comment_tokens(language: &str) -> (Option<&'static str>, Option<(&'static str, &'static str)>) {
    const C: Option<(&str, &str)> = Some(("/*", "*/"));
    const HTML: Option<(&str, &str)> = Some(("<!--", "-->"));
    match language {
        "rs" | "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "m" | "mm"
        | "go" | "java" | "swift" | "kt" | "kts" | "cs" | "scala" | "dart" | "php" | "scss" | "less" | "zig" | "proto"
        | "groovy" | "gradle" | "jsonc" | "json5" | "glsl" | "wgsl" | "sol" => (Some("//"), C),
        "css" => (None, C),
        "py" | "rb" | "sh" | "bash" | "zsh" | "fish" | "toml" | "yml" | "yaml" | "pl" | "pm" | "r" | "conf" | "cfg"
        | "mk" | "make" | "cmake" | "dockerfile" | "nim" | "ex" | "exs" | "jl" | "tf" | "ps1" | "gitignore" | "env" | "awk"
        | "coffee" | "cr" | "graphql" => (Some("#"), None),
        "sql" | "lua" | "hs" | "elm" | "ada" => (Some("--"), None),
        "ini" | "lisp" | "el" | "clj" | "cljs" | "scm" | "asm" | "s" => (Some(";"), None),
        "tex" | "sty" | "erl" | "hrl" => (Some("%"), None),
        "vim" => (Some("\""), None),
        "html" | "htm" | "xml" | "svg" | "md" | "markdown" | "vue" | "xhtml" | "plist" => (None, HTML),
        _ => (None, None),
    }
}

/// The start of the line holding `offset`.
pub fn line_start(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())].rfind('\n').map_or(0, |at| at + 1)
}

/// The end of the line holding `offset`, before its line break (and before a `\r`).
pub fn line_end(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    let end = text[offset..].find('\n').map_or(text.len(), |at| offset + at);
    if end > 0 && text.as_bytes()[end - 1] == b'\r' && end - 1 >= offset { end - 1 } else { end }
}

/// The whole lines a selection touches, without the last line's break. A selection over
/// several lines that ends at the start of a line leaves that line out, as Sublime does.
pub fn line_span(text: &str, selection: &Range<usize>) -> Range<usize> {
    let start = line_start(text, selection.start);
    let mut end = selection.end.min(text.len());
    if end > selection.start && end > start && line_start(text, end) == end {
        end -= 1;
    }
    start..line_end(text, end)
}

/// The lines in `span` (each without its `\n`, a `\r` kept) and the span's text rebuilt.
fn lines(text: &str, span: &Range<usize>) -> Vec<String> {
    text[span.clone()].split('\n').map(str::to_string).collect()
}

fn content(line: &str) -> &str {
    line.strip_suffix('\r').unwrap_or(line)
}

fn indent_len(line: &str) -> usize {
    line.len() - line.trim_start_matches([' ', '\t']).len()
}

/// Where the cursor or selection goes after the lines in `span` became `new_text`: a cursor
/// on one line moves with the text at or after `at` by `delta` (never before `at`); a
/// selection over lines selects the changed lines.
fn follow(selection: &Range<usize>, span: &Range<usize>, new_text: &str, at: usize, delta: isize) -> Range<usize> {
    if selection.is_empty() && !new_text.contains('\n') {
        let cursor = selection.start;
        let moved = if cursor >= at { (cursor as isize + delta).max(at as isize) as usize } else { cursor };
        return moved..moved;
    }
    span.start..span.start + new_text.len()
}

/// Sublime's cmd-/: comments out the selected lines with the language's line comment, or
/// removes it when every non-blank line already has it. Languages with only a block comment
/// (CSS, HTML) wrap the lines in one instead.
pub fn toggle_line_comment(text: &str, selection: Range<usize>, language: &str) -> Option<Edit> {
    let (line, block) = comment_tokens(language);
    let Some(token) = line else {
        let span = line_span(text, &selection);
        let inner = span.start + indent_len(&text[span.clone()]);
        return toggle_block(text, selection, inner..span.end, block?);
    };
    let span = line_span(text, &selection);
    let mut rows = lines(text, &span);
    let filled: Vec<&String> = rows.iter().filter(|row| !content(row).trim().is_empty()).collect();
    if filled.is_empty() {
        return None;
    }
    let commented = filled.iter().all(|row| content(row).trim_start().starts_with(token));
    let column = filled.iter().map(|row| indent_len(row)).min().unwrap_or(0);
    let first_row_start = span.start;
    let mut first_delta = 0isize;
    let mut first_at = first_row_start;
    for (index, row) in rows.iter_mut().enumerate() {
        if content(row).trim().is_empty() {
            continue;
        }
        let (at, delta) = if commented {
            let at = indent_len(row);
            let mut remove = token.len();
            if row[at + remove..].starts_with(' ') {
                remove += 1;
            }
            row.replace_range(at..at + remove, "");
            (at, -(remove as isize))
        } else {
            row.insert_str(column, &format!("{token} "));
            (column, token.len() as isize + 1)
        };
        if index == 0 {
            first_at = first_row_start + at;
            first_delta = delta;
        }
    }
    let new_text = rows.join("\n");
    let selection = follow(&selection, &span, &new_text, first_at, first_delta);
    Some(Edit { range: span, text: new_text, selection })
}

/// Sublime's cmd-alt-/: wraps the selection (or the current line's text) in the language's
/// block comment, or unwraps it when it is already one.
pub fn toggle_block_comment(text: &str, selection: Range<usize>, language: &str) -> Option<Edit> {
    let (_, block) = comment_tokens(language);
    let block = block?;
    let target = if selection.is_empty() {
        let span = line_span(text, &selection);
        span.start + indent_len(&text[span.clone()])..span.end
    } else {
        selection.clone()
    };
    toggle_block(text, selection, target, block)
}

fn toggle_block(text: &str, selection: Range<usize>, target: Range<usize>, (open, close): (&str, &str)) -> Option<Edit> {
    let inner = &text[target.clone()];
    let trimmed = inner.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with(open) && trimmed.ends_with(close) && trimmed.len() >= open.len() + close.len() {
        let lead = inner.len() - inner.trim_start().len();
        let body = &trimmed[open.len()..trimmed.len() - close.len()];
        let body = body.strip_prefix(' ').unwrap_or(body);
        let body = body.strip_suffix(' ').unwrap_or(body);
        let range = target.start + lead..target.start + lead + trimmed.len();
        let removed_before = (trimmed.len() - open.len() - close.len() - body.len()) / 2 + open.len();
        let new_selection = if selection.is_empty() {
            let cursor = selection.start.saturating_sub(removed_before).max(range.start).min(range.start + body.len());
            cursor..cursor
        } else {
            range.start..range.start + body.len()
        };
        return Some(Edit { range, text: body.to_string(), selection: new_selection });
    }
    let wrapped = format!("{open} {inner} {close}");
    let new_selection = if selection.is_empty() {
        let cursor = selection.start + open.len() + 1;
        cursor..cursor
    } else {
        target.start..target.start + wrapped.len()
    };
    Some(Edit { range: target, text: wrapped, selection: new_selection })
}

/// Applies an edit to a string (for tests and for callers that want the result).
#[cfg(test)]
pub fn apply(text: &str, edit: &Edit) -> String {
    let mut out = text.to_string();
    out.replace_range(edit.range.clone(), &edit.text);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, selection: Range<usize>, f: impl Fn(&str, Range<usize>) -> Option<Edit>) -> (String, Range<usize>) {
        let edit = f(text, selection).expect("an edit");
        (apply(text, &edit), edit.selection)
    }

    #[core::prelude::v1::test]
    fn line_comments_go_at_the_shallowest_indent_and_come_off_again() {
        let text = "fn a() {\n    let x = 1;\n\n        y();\n}\n";
        let start = text.find("    let").unwrap();
        let end = text.find("}").unwrap(); // ends at the start of the last line: left out
        let (commented, selection) = run(text, start..end, |t, s| toggle_line_comment(t, s, "rs"));
        assert_eq!(commented, "fn a() {\n    // let x = 1;\n\n    //     y();\n}\n");
        assert_eq!(&commented[selection.clone()], "    // let x = 1;\n\n    //     y();");
        let (back, _) = run(&commented, selection, |t, s| toggle_line_comment(t, s, "rs"));
        assert_eq!(back, text);
    }

    #[core::prelude::v1::test]
    fn a_cursor_stays_on_its_character_and_mixed_lines_get_commented() {
        let text = "x = 1\n# y = 2\n";
        let (once, cursor) = run(text, 2..2, |t, s| toggle_line_comment(t, s, "py"));
        assert_eq!(once, "# x = 1\n# y = 2\n");
        assert_eq!(cursor, 4..4);
        let (twice, cursor) = run(&once, cursor, |t, s| toggle_line_comment(t, s, "py"));
        assert_eq!(twice, text);
        assert_eq!(cursor, 2..2);
        // One commented and one plain line: both get a comment.
        let (both, _) = run(&twice, 0..text.len(), |t, s| toggle_line_comment(t, s, "py"));
        assert_eq!(both, "# x = 1\n# # y = 2\n");
    }

    #[core::prelude::v1::test]
    fn crlf_lines_keep_their_endings() {
        let text = "a\r\nb\r\n";
        let (once, _) = run(text, 0..text.len(), |t, s| toggle_line_comment(t, s, "sh"));
        assert_eq!(once, "# a\r\n# b\r\n");
    }

    #[core::prelude::v1::test]
    fn block_comments_wrap_and_unwrap() {
        let text = "a { color: red; }\n";
        let (once, cursor) = run(text, 3..3, |t, s| toggle_line_comment(t, s, "css"));
        assert_eq!(once, "/* a { color: red; } */\n");
        assert_eq!(cursor, 6..6);
        let (back, cursor) = run(&once, cursor, |t, s| toggle_line_comment(t, s, "css"));
        assert_eq!(back, text);
        assert_eq!(cursor, 3..3);
        let html = "  <p>hi</p>\n";
        let (wrapped, _) = run(html, 4..4, |t, s| toggle_line_comment(t, s, "html"));
        assert_eq!(wrapped, "  <!-- <p>hi</p> -->\n");
        let text = "let a = b + c;";
        let (selected, selection) = run(text, 8..13, |t, s| toggle_block_comment(t, s, "rs"));
        assert_eq!(selected, "let a = /* b + c */;");
        let (back, _) = run(&selected, selection, |t, s| toggle_block_comment(t, s, "rs"));
        assert_eq!(back, text);
        assert!(toggle_line_comment("plain", 0..0, "txt").is_none());
        assert!(toggle_block_comment("x", 0..0, "py").is_none());
    }
}
