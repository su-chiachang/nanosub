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

/// The lines a selection touches as a byte range that keeps the last line's `\r` (but not
/// its `\n`), so lines can be moved without touching the endings.
fn raw_span(text: &str, selection: &Range<usize>) -> Range<usize> {
    let span = line_span(text, selection);
    let end = text[span.end..].find('\n').map_or(text.len(), |at| span.end + at);
    span.start..end
}

/// Splits raw lines into their text and whether each ended in `\r`.
fn split_raw(raw: &str) -> Vec<(&str, bool)> {
    raw.split('\n').map(|line| match line.strip_suffix('\r') {
        Some(body) => (body, true),
        None => (line, false),
    }).collect()
}

/// Puts line texts back into the given slots' endings.
fn join_raw(bodies: &[&str], endings: &[bool]) -> String {
    bodies.iter().zip(endings).map(|(body, cr)| if *cr { format!("{body}\r") } else { body.to_string() }).collect::<Vec<_>>().join("\n")
}

/// Sublime's cmd-shift-d: duplicates the selected text after itself, or the cursor's line
/// below it (the cursor moves to the copy).
pub fn duplicate_line(text: &str, selection: Range<usize>, _: &str) -> Option<Edit> {
    if !selection.is_empty() {
        let copy = text[selection.clone()].to_string();
        let end = selection.end;
        return Some(Edit { range: end..end, selection: end..end + copy.len(), text: copy });
    }
    let raw = raw_span(text, &selection);
    let line = &text[raw.clone()];
    let ending = if line.ends_with('\r') { "\r\n" } else { "\n" };
    let body = line.strip_suffix('\r').unwrap_or(line);
    let at = raw.start + body.len();
    let inserted = format!("{ending}{body}");
    let cursor = selection.start + inserted.len();
    Some(Edit { range: at..at, text: inserted, selection: cursor..cursor })
}

/// Sublime's ctrl-shift-k: deletes the lines the selection touches, with their line break.
pub fn delete_line(text: &str, selection: Range<usize>, _: &str) -> Option<Edit> {
    if text.is_empty() {
        return None;
    }
    let raw = raw_span(text, &selection);
    let range = if raw.end < text.len() {
        raw.start..raw.end + 1
    } else if raw.start > 0 {
        let before = if text[..raw.start - 1].ends_with('\r') { 2 } else { 1 };
        raw.start - before..raw.end
    } else {
        raw
    };
    let cursor = range.start.min(text.len() - range.len());
    let cursor = line_start(&format!("{}{}", &text[..range.start], &text[range.end..]), cursor);
    Some(Edit { range, text: String::new(), selection: cursor..cursor })
}

/// Sublime's ctrl-cmd-up and ctrl-cmd-down: moves the selected lines above the line before
/// them or below the line after them; the selection moves with them.
pub fn swap_lines(text: &str, selection: Range<usize>, up: bool) -> Option<Edit> {
    let raw = raw_span(text, &selection);
    let range = if up {
        if raw.start == 0 {
            return None;
        }
        line_start(text, raw.start - 1)..raw.end
    } else {
        if raw.end >= text.len() {
            return None;
        }
        let next_end = text[raw.end + 1..].find('\n').map_or(text.len(), |at| raw.end + 1 + at);
        raw.start..next_end
    };
    let lines = split_raw(&text[range.clone()]);
    let endings: Vec<bool> = lines.iter().map(|(_, cr)| *cr).collect();
    let mut bodies: Vec<&str> = lines.iter().map(|(body, _)| *body).collect();
    let moved_by;
    if up {
        let first = bodies.remove(0);
        moved_by = -((first.len() + 1 + usize::from(endings[0])) as isize);
        bodies.push(first);
    } else {
        let last = bodies.pop()?;
        moved_by = (last.len() + 1 + usize::from(*endings.last()?)) as isize;
        bodies.insert(0, last);
    }
    let new_text = join_raw(&bodies, &endings);
    // Endings stay with their slots, so the shift is the moved-over line's length plus its own
    // break; when the endings differ the shift is only approximate, so clamp it.
    let shift = |offset: usize| ((offset as isize + moved_by).max(range.start as isize) as usize).min(range.start + new_text.len());
    let selection = shift(selection.start)..shift(selection.end);
    Some(Edit { range, text: new_text, selection })
}

pub fn swap_line_up(text: &str, selection: Range<usize>, _: &str) -> Option<Edit> {
    swap_lines(text, selection, true)
}

pub fn swap_line_down(text: &str, selection: Range<usize>, _: &str) -> Option<Edit> {
    swap_lines(text, selection, false)
}

/// Sublime's cmd-j: joins the selected lines (or the cursor's line and the next) into one,
/// replacing each break and the next line's indent with a single space.
pub fn join_lines(text: &str, selection: Range<usize>, _: &str) -> Option<Edit> {
    let mut raw = raw_span(text, &selection);
    if !text[raw.clone()].contains('\n') {
        if raw.end >= text.len() {
            return None;
        }
        raw.end = text[raw.end + 1..].find('\n').map_or(text.len(), |at| raw.end + 1 + at);
    }
    let lines = split_raw(&text[raw.clone()]);
    let last_cr = lines.last().is_some_and(|(_, cr)| *cr);
    let mut joined = String::new();
    let mut join_point = 0;
    for (index, (body, _)) in lines.iter().enumerate() {
        if index == 0 {
            joined.push_str(body.trim_end_matches([' ', '\t']));
            join_point = joined.len();
            continue;
        }
        let body = body.trim_matches([' ', '\t']);
        if body.is_empty() {
            continue;
        }
        if !joined.is_empty() {
            joined.push(' ');
        }
        joined.push_str(body);
    }
    if last_cr {
        joined.push('\r');
    }
    let selection = if selection.is_empty() || !text[selection.clone()].contains('\n') {
        let cursor = raw.start + join_point;
        cursor..cursor
    } else {
        raw.start..raw.start + joined.len() - usize::from(last_cr)
    };
    Some(Edit { range: raw, text: joined, selection })
}

/// The lines a whole-line command works on: those the selection touches, or the whole text
/// (without its final line break) when nothing is selected.
fn lines_or_all(text: &str, selection: &Range<usize>) -> Range<usize> {
    if selection.is_empty() {
        let end = text.strip_suffix('\n').map_or(text.len(), str::len);
        return 0..end;
    }
    raw_span(text, selection)
}

/// Rebuilds the lines from `pick`, which reorders or filters the line texts; endings stay
/// with their slots (the last slot keeps its own). The new lines end up selected when there
/// was a selection.
fn rework_lines(text: &str, selection: Range<usize>, pick: impl FnOnce(Vec<&str>) -> Vec<&str>) -> Option<Edit> {
    let range = lines_or_all(text, &selection);
    if range.is_empty() {
        return None;
    }
    let lines = split_raw(&text[range.clone()]);
    let endings: Vec<bool> = lines.iter().map(|(_, cr)| *cr).collect();
    let bodies = pick(lines.iter().map(|(body, _)| *body).collect());
    let mut slots: Vec<bool> = endings[..bodies.len().min(endings.len())].to_vec();
    if let (Some(last), Some(&cr)) = (slots.last_mut(), endings.last()) {
        *last = cr;
    }
    let new_text = join_raw(&bodies, &slots);
    if new_text == text[range.clone()] {
        return None;
    }
    let selection = if selection.is_empty() {
        let cursor = selection.start.min(range.start + new_text.len());
        cursor..cursor
    } else {
        range.start..range.start + new_text.len()
    };
    Some(Edit { range, text: new_text, selection })
}

/// Sublime's F5: sorts the lines, ignoring case (ties keep their order).
pub fn sort_lines(text: &str, selection: Range<usize>, _: &str) -> Option<Edit> {
    rework_lines(text, selection, |mut lines| {
        lines.sort_by_cached_key(|line| line.to_lowercase());
        lines
    })
}

/// Sublime's ctrl-F5: sorts the lines by their bytes.
pub fn sort_lines_case_sensitive(text: &str, selection: Range<usize>, _: &str) -> Option<Edit> {
    rework_lines(text, selection, |mut lines| {
        lines.sort();
        lines
    })
}

pub fn reverse_lines(text: &str, selection: Range<usize>, _: &str) -> Option<Edit> {
    rework_lines(text, selection, |mut lines| {
        lines.reverse();
        lines
    })
}

/// Keeps the first of each repeated line.
pub fn unique_lines(text: &str, selection: Range<usize>, _: &str) -> Option<Edit> {
    rework_lines(text, selection, |lines| {
        let mut seen = std::collections::HashSet::new();
        lines.into_iter().filter(|line| seen.insert(*line)).collect()
    })
}

/// Drops lines that are empty or hold only spaces and tabs.
pub fn remove_empty_lines(text: &str, selection: Range<usize>, _: &str) -> Option<Edit> {
    rework_lines(text, selection, |lines| lines.into_iter().filter(|line| !line.trim_matches([' ', '\t']).is_empty()).collect())
}

/// Changes the case of the selection, or of the word under the cursor. A selection stays on
/// the changed text; a cursor stays where it was.
fn change_case(text: &str, selection: Range<usize>, convert: impl Fn(&str) -> String) -> Option<Edit> {
    let target = if selection.is_empty() { crate::multi::word_range_at(text, selection.start)? } else { selection.clone() };
    let new_text = convert(&text[target.clone()]);
    if new_text == text[target.clone()] {
        return None;
    }
    let selection = if selection.is_empty() {
        let cursor = selection.start.min(target.start + new_text.len());
        cursor..cursor
    } else {
        target.start..target.start + new_text.len()
    };
    Some(Edit { range: target, text: new_text, selection })
}

pub fn upper_case(text: &str, selection: Range<usize>, _: &str) -> Option<Edit> {
    change_case(text, selection, str::to_uppercase)
}

pub fn lower_case(text: &str, selection: Range<usize>, _: &str) -> Option<Edit> {
    change_case(text, selection, str::to_lowercase)
}

/// First letter of each word upper case, the rest lower case.
pub fn title_case(text: &str, selection: Range<usize>, _: &str) -> Option<Edit> {
    change_case(text, selection, |source| {
        let mut out = String::with_capacity(source.len());
        let mut at_word_start = true;
        for character in source.chars() {
            if character.is_alphanumeric() {
                if at_word_start {
                    out.extend(character.to_uppercase());
                } else {
                    out.extend(character.to_lowercase());
                }
                at_word_start = false;
            } else {
                out.push(character);
                at_word_start = character != '\'';
            }
        }
        out
    })
}

pub fn swap_case(text: &str, selection: Range<usize>, _: &str) -> Option<Edit> {
    change_case(text, selection, |source| {
        source
            .chars()
            .flat_map(|character| {
                let swapped: Vec<char> = if character.is_uppercase() {
                    character.to_lowercase().collect()
                } else {
                    character.to_uppercase().collect()
                };
                swapped
            })
            .collect()
    })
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

    fn run(text: &str, selection: Range<usize>, f: impl Fn(&str, Range<usize>, &str) -> Option<Edit>) -> (String, Range<usize>) {
        let edit = f(text, selection, "").expect("an edit");
        (apply(text, &edit), edit.selection)
    }

    #[core::prelude::v1::test]
    fn line_comments_go_at_the_shallowest_indent_and_come_off_again() {
        let text = "fn a() {\n    let x = 1;\n\n        y();\n}\n";
        let start = text.find("    let").unwrap();
        let end = text.find("}").unwrap(); // ends at the start of the last line: left out
        let (commented, selection) = run(text, start..end, |t, s, _| toggle_line_comment(t, s, "rs"));
        assert_eq!(commented, "fn a() {\n    // let x = 1;\n\n    //     y();\n}\n");
        assert_eq!(&commented[selection.clone()], "    // let x = 1;\n\n    //     y();");
        let (back, _) = run(&commented, selection, |t, s, _| toggle_line_comment(t, s, "rs"));
        assert_eq!(back, text);
    }

    #[core::prelude::v1::test]
    fn a_cursor_stays_on_its_character_and_mixed_lines_get_commented() {
        let text = "x = 1\n# y = 2\n";
        let (once, cursor) = run(text, 2..2, |t, s, _| toggle_line_comment(t, s, "py"));
        assert_eq!(once, "# x = 1\n# y = 2\n");
        assert_eq!(cursor, 4..4);
        let (twice, cursor) = run(&once, cursor, |t, s, _| toggle_line_comment(t, s, "py"));
        assert_eq!(twice, text);
        assert_eq!(cursor, 2..2);
        // One commented and one plain line: both get a comment.
        let (both, _) = run(&twice, 0..text.len(), |t, s, _| toggle_line_comment(t, s, "py"));
        assert_eq!(both, "# x = 1\n# # y = 2\n");
    }

    #[core::prelude::v1::test]
    fn crlf_lines_keep_their_endings() {
        let text = "a\r\nb\r\n";
        let (once, _) = run(text, 0..text.len(), |t, s, _| toggle_line_comment(t, s, "sh"));
        assert_eq!(once, "# a\r\n# b\r\n");
    }

    #[core::prelude::v1::test]
    fn block_comments_wrap_and_unwrap() {
        let text = "a { color: red; }\n";
        let (once, cursor) = run(text, 3..3, |t, s, _| toggle_line_comment(t, s, "css"));
        assert_eq!(once, "/* a { color: red; } */\n");
        assert_eq!(cursor, 6..6);
        let (back, cursor) = run(&once, cursor, |t, s, _| toggle_line_comment(t, s, "css"));
        assert_eq!(back, text);
        assert_eq!(cursor, 3..3);
        let html = "  <p>hi</p>\n";
        let (wrapped, _) = run(html, 4..4, |t, s, _| toggle_line_comment(t, s, "html"));
        assert_eq!(wrapped, "  <!-- <p>hi</p> -->\n");
        let text = "let a = b + c;";
        let (selected, selection) = run(text, 8..13, |t, s, _| toggle_block_comment(t, s, "rs"));
        assert_eq!(selected, "let a = /* b + c */;");
        let (back, _) = run(&selected, selection, |t, s, _| toggle_block_comment(t, s, "rs"));
        assert_eq!(back, text);
        assert!(toggle_line_comment("plain", 0..0, "txt").is_none());
        assert!(toggle_block_comment("x", 0..0, "py").is_none());
    }

    #[core::prelude::v1::test]
    fn duplicate_and_delete_lines() {
        let (dup, cursor) = run("ab\ncd\n", 4..4, duplicate_line);
        assert_eq!(dup, "ab\ncd\ncd\n");
        assert_eq!(cursor, 7..7);
        let (dup, selection) = run("abc", 0..2, duplicate_line);
        assert_eq!((dup.as_str(), selection), ("ababc", 2..4));
        let (crlf, _) = run("a\r\nb", 0..0, duplicate_line);
        assert_eq!(crlf, "a\r\na\r\nb");
        let (gone, cursor) = run("one\ntwo\nthree\n", 5..5, delete_line);
        assert_eq!((gone.as_str(), cursor), ("one\nthree\n", 4..4));
        let (gone, cursor) = run("one\r\ntwo", 6..6, delete_line);
        assert_eq!((gone.as_str(), cursor), ("one", 0..0));
        let (gone, _) = run("one\ntwo\nthree", 1..6, delete_line);
        assert_eq!(gone, "three");
    }

    #[core::prelude::v1::test]
    fn lines_swap_and_keep_their_slots_endings() {
        let text = "a\nbb\nccc\n";
        let (up, selection) = run(text, 4..4, swap_line_up);
        assert_eq!((up.as_str(), selection.clone()), ("bb\na\nccc\n", 2..2));
        let (down, selection) = run(&up, selection, swap_line_down);
        assert_eq!((down.as_str(), selection), (text, 4..4));
        // Two lines at once, down past the last line.
        let (both, selection) = run(text, 0..4, swap_line_down);
        assert_eq!((both.as_str(), selection), ("ccc\na\nbb\n", 4..8));
        assert!(swap_line_up(text, 0..0, "").is_none());
        assert!(swap_line_down("a\nb", 3..3, "").is_none());
        let (crlf, _) = run("a\r\nb", 0..0, swap_line_down);
        assert_eq!(crlf, "b\r\na");
    }

    #[core::prelude::v1::test]
    fn joining_lines_collapses_breaks_and_indent() {
        let (joined, cursor) = run("fn a() {\n    x();\n}\n", 2..2, join_lines);
        assert_eq!((joined.as_str(), cursor), ("fn a() { x();\n}\n", 8..8));
        let (joined, _) = run("a\n\n  b  \nc\n", 0..10, join_lines);
        assert_eq!(joined, "a b c\n");
        assert!(join_lines("last", 0..0, "").is_none());
        let (crlf, _) = run("a\r\nb\r\n", 0..0, join_lines);
        assert_eq!(crlf, "a b\r\n");
    }

    #[core::prelude::v1::test]
    fn sorting_and_filtering_lines() {
        let text = "pear\nApple\nbanana\napple\n";
        let (sorted, cursor) = run(text, 0..0, sort_lines);
        assert_eq!((sorted.as_str(), cursor), ("Apple\napple\nbanana\npear\n", 0..0));
        let (bytes, _) = run(text, 0..0, sort_lines_case_sensitive);
        assert_eq!(bytes, "Apple\napple\nbanana\npear\n");
        let (bytes, _) = run("b\nB\na\n", 0..0, sort_lines_case_sensitive);
        assert_eq!(bytes, "B\na\nb\n");
        // Only the selected lines, which stay selected.
        let (part, selection) = run(text, 0..11, reverse_lines);
        assert_eq!(part, "Apple\npear\nbanana\napple\n");
        assert_eq!(&part[selection], "Apple\npear");
        let (unique, _) = run("a\nb\na\nb\nc", 0..0, unique_lines);
        assert_eq!(unique, "a\nb\nc");
        let (filled, _) = run("a\n\n  \nb\n\n", 0..0, remove_empty_lines);
        assert_eq!(filled, "a\nb\n");
        let (crlf, _) = run("b\r\na\r\n", 0..0, sort_lines);
        assert_eq!(crlf, "a\r\nb\r\n");
        assert!(sort_lines("a\nb\n", 0..0, "").is_none());
        assert!(sort_lines("", 0..0, "").is_none());
    }

    #[core::prelude::v1::test]
    fn case_changes_on_the_selection_or_the_word() {
        let (upper, cursor) = run("let foo_bar = 1;", 6..6, upper_case);
        assert_eq!((upper.as_str(), cursor), ("let FOO_BAR = 1;", 6..6));
        let (lower, selection) = run("ABC DEF", 0..7, lower_case);
        assert_eq!((lower.as_str(), selection), ("abc def", 0..7));
        let (title, _) = run("the QUICK brown-fox don't", 0..25, title_case);
        assert_eq!(title, "The Quick Brown-Fox Don't");
        let (swapped, _) = run("Hello World", 0..11, swap_case);
        assert_eq!(swapped, "hELLO wORLD");
        // A longer result keeps the whole of it selected.
        let (german, selection) = run("straße", 0..7, upper_case);
        assert_eq!((german.as_str(), selection), ("STRASSE", 0..7));
        assert!(upper_case("ABC", 0..3, "").is_none());
        assert!(upper_case("  ", 1..1, "").is_none());
    }
}
