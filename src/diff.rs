//! Line-level change tracking against the text a file had when it was last read or saved,
//! like Sublime's mini diff: lines added, lines changed, and the places where lines were
//! deleted.

use std::ops::Range;

/// Past this size no diff is kept: it would double the memory of the file and the
/// comparison would not be cheap.
pub const MAX_DIFF_BYTES: usize = 5 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Added,
    Modified,
    /// Lines were removed here; the hunk's range is empty.
    Deleted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub kind: Kind,
    /// Bytes of the current text the hunk covers (empty for `Deleted`).
    pub range: Range<usize>,
    /// Zero-based first line of the hunk in the current text.
    pub line: usize,
}

/// Offsets of the start of every line of `text`, followed by the end of the last line, so
/// line `n` is `starts[n]..starts[n + 1]`.
fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(text.bytes().enumerate().filter(|(_, byte)| *byte == b'\n').map(|(at, _)| at + 1));
    if starts.last() != Some(&text.len()) {
        starts.push(text.len());
    }
    starts
}

pub fn compute_hunks(base: &str, current: &str) -> Vec<Hunk> {
    use similar::{DiffOp, TextDiff};
    if base == current {
        return Vec::new();
    }
    let starts = line_starts(current);
    let last_line = starts.len() - 1;
    let offset = |line: usize| starts[line.min(last_line)];
    let mut hunks = Vec::new();
    for op in TextDiff::from_lines(base, current).ops() {
        match *op {
            DiffOp::Equal { .. } => {}
            DiffOp::Insert { new_index, new_len, .. } => hunks.push(Hunk {
                kind: Kind::Added,
                range: offset(new_index)..offset(new_index + new_len),
                line: new_index,
            }),
            DiffOp::Replace { old_len, new_index, new_len, .. } => {
                hunks.push(Hunk {
                    kind: Kind::Modified,
                    range: offset(new_index)..offset(new_index + new_len),
                    line: new_index,
                });
                if old_len > new_len {
                    // Some of the old lines are gone, not changed.
                    let at = offset(new_index + new_len);
                    hunks.push(Hunk { kind: Kind::Deleted, range: at..at, line: new_index + new_len });
                }
            }
            DiffOp::Delete { new_index, .. } => hunks.push(Hunk {
                kind: Kind::Deleted,
                range: offset(new_index)..offset(new_index),
                line: new_index,
            }),
        }
    }
    hunks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hunk(kind: Kind, range: Range<usize>, line: usize) -> Hunk {
        Hunk { kind, range, line }
    }

    #[core::prelude::v1::test]
    fn identical_text_has_no_changes() {
        assert!(compute_hunks("a\nb\n", "a\nb\n").is_empty());
        assert!(compute_hunks("", "").is_empty());
    }

    #[core::prelude::v1::test]
    fn added_modified_and_deleted_lines_are_found() {
        let base = "one\ntwo\nthree\nfour\n";
        // two is changed, three is gone, five is new.
        let current = "one\ntwo!\nfour\nfive\n";
        assert_eq!(
            compute_hunks(base, current),
            vec![
                hunk(Kind::Modified, 4..9, 1),
                hunk(Kind::Deleted, 9..9, 2),
                hunk(Kind::Added, 14..19, 3),
            ]
        );
    }

    #[core::prelude::v1::test]
    fn the_last_line_without_a_newline_is_covered() {
        assert_eq!(compute_hunks("a\n", "a\nb"), vec![hunk(Kind::Added, 2..3, 1)]);
        assert_eq!(compute_hunks("a\nb", "a\nb\n"), vec![hunk(Kind::Modified, 2..4, 1)]);
    }

    #[core::prelude::v1::test]
    fn an_empty_base_marks_everything_added() {
        assert_eq!(compute_hunks("", "x\ny\n"), vec![hunk(Kind::Added, 0..4, 0)]);
        assert_eq!(compute_hunks("x\ny\n", ""), vec![hunk(Kind::Deleted, 0..0, 0)]);
    }

    #[core::prelude::v1::test]
    fn line_endings_are_part_of_the_line() {
        // A file that was CRLF and gets one LF line shows that line as changed.
        let hunks = compute_hunks("a\r\nb\r\n", "a\r\nb\n");
        assert_eq!(hunks, vec![hunk(Kind::Modified, 3..5, 1)]);
    }

    #[core::prelude::v1::test]
    fn ranges_are_valid_offsets_into_the_current_text() {
        let base = "a\nb\nc\nd\ne\nf\n";
        let current = "a\nB\nc\nd\nx\ny\nf\n";
        for hunk in compute_hunks(base, current) {
            assert!(hunk.range.start <= hunk.range.end && hunk.range.end <= current.len());
            assert!(current.is_char_boundary(hunk.range.start) && current.is_char_boundary(hunk.range.end));
        }
    }
}
