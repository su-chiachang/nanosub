//! Bookmarks: marked lines of a tab, kept as editor decorations so that they move with
//! the text. These helpers turn lines into decoration ranges and back.

use std::ops::Range;

/// The byte range of line `line` (zero-based) with its line break, which a bookmark marks.
/// None past the end, and for an empty last line, which has nothing to mark.
pub fn line_range(text: &str, line: usize) -> Option<Range<usize>> {
    let mut start = 0;
    for _ in 0..line {
        start += text[start..].find('\n')? + 1;
    }
    let end = text[start..].find('\n').map_or(text.len(), |at| start + at + 1);
    (end > start).then_some(start..end)
}

/// The line (zero-based) that `offset` is on.
pub fn line_of(text: &str, offset: usize) -> usize {
    text.as_bytes()[..offset.min(text.len())].iter().filter(|byte| **byte == b'\n').count()
}

/// The bookmarked lines, in order and once each, from the decorations' ranges. A range
/// that an edit emptied (its line was deleted) is no bookmark.
pub fn lines_of(text: &str, ranges: &[Range<usize>]) -> Vec<usize> {
    let mut lines: Vec<usize> = ranges.iter().filter(|range| !range.is_empty()).map(|range| line_of(text, range.start)).collect();
    lines.sort_unstable();
    lines.dedup();
    lines
}

/// The decoration ranges for these lines; lines past the end are dropped.
pub fn ranges_of(text: &str, lines: &[usize]) -> Vec<Range<usize>> {
    let mut lines = lines.to_vec();
    lines.sort_unstable();
    lines.dedup();
    lines.into_iter().filter_map(|line| line_range(text, line)).collect()
}

/// The bookmark after (or before) line `current`, wrapping around; None without bookmarks.
pub fn next(lines: &[usize], current: usize, forward: bool) -> Option<usize> {
    if forward {
        lines.iter().copied().find(|line| *line > current).or_else(|| lines.first().copied())
    } else {
        lines.iter().rev().copied().find(|line| *line < current).or_else(|| lines.last().copied())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bookmark_marks_a_whole_line_with_its_break() {
        let text = "one\n\nthree\r\nfour";
        assert_eq!(line_range(text, 0), Some(0..4));
        assert_eq!(line_range(text, 1), Some(4..5), "an empty line is marked by its break");
        assert_eq!(line_range(text, 2), Some(5..12), "CR and LF both belong to the line");
        assert_eq!(line_range(text, 3), Some(12..16), "the last line has no break");
        assert_eq!(line_range(text, 4), None);
        assert_eq!(line_range("a\n", 1), None, "the empty last line has nothing to mark");
        assert_eq!(line_range("", 0), None);
    }

    #[test]
    fn lines_come_back_from_ranges_in_order_once_each() {
        let text = "a\nb\nc\nd\n";
        assert_eq!(lines_of(text, &[6..8, 2..4, 3..4, 5..5, 0..1]), vec![0, 1, 3], "an emptied range is dropped; two on one line count once");
        assert_eq!(ranges_of(text, &[3, 0, 3, 9]), vec![0..2, 6..8]);
        assert_eq!(lines_of(text, &ranges_of(text, &[2, 1])), vec![1, 2]);
    }

    #[test]
    fn next_and_previous_wrap_around() {
        let lines = [2, 5, 9];
        assert_eq!(next(&lines, 0, true), Some(2));
        assert_eq!(next(&lines, 5, true), Some(9), "not the line the cursor is on");
        assert_eq!(next(&lines, 9, true), Some(2));
        assert_eq!(next(&lines, 5, false), Some(2));
        assert_eq!(next(&lines, 1, false), Some(9));
        assert_eq!(next(&[], 1, false), None);
    }
}
