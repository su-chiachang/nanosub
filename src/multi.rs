//! The text arithmetic behind Sublime's multiple-selection commands: Quick Add Next,
//! Find All and Split Selection into Lines.

use std::ops::Range;

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

/// The word that contains or touches `offset`, if any.
pub fn word_range_at(text: &str, offset: usize) -> Option<Range<usize>> {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let start = text[..offset]
        .char_indices()
        .rev()
        .take_while(|(_, character)| is_word(*character))
        .last()
        .map_or(offset, |(index, _)| index);
    let end = text[offset..]
        .char_indices()
        .take_while(|(_, character)| is_word(*character))
        .last()
        .map_or(offset, |(index, character)| offset + index + character.len_utf8());
    (start < end).then_some(start..end)
}

/// The next place `needle` occurs at or after `from`, wrapping around to the start of the
/// text. None when it does not occur.
pub fn next_occurrence(text: &str, needle: &str, from: usize) -> Option<Range<usize>> {
    if needle.is_empty() {
        return None;
    }
    let from = from.min(text.len());
    let found = text
        .get(from..)
        .and_then(|rest| rest.find(needle).map(|at| from + at))
        .or_else(|| text.find(needle))?;
    Some(found..found + needle.len())
}

/// The selections one run of Quick Add Next made, in the order they were added: the first is
/// the one the run started from. gpui-kit cannot list or remove selections, so Quick Skip Next
/// and Undo Selection work from this list and rebuild the selections from it.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub needle: String,
    pub ranges: Vec<Range<usize>>,
}

impl Run {
    pub fn new(text: &str, first: Range<usize>) -> Option<Self> {
        let needle = text.get(first.clone())?.to_string();
        (!needle.is_empty()).then(|| Run { needle, ranges: vec![first] })
    }

    /// Whether the editor still shows this run: the active selection is the run's first one
    /// and every range still holds the text (nothing was typed since).
    pub fn is_current(&self, text: &str, active: &Range<usize>) -> bool {
        self.ranges.first() == Some(active)
            && self.ranges.iter().all(|range| text.get(range.clone()) == Some(self.needle.as_str()))
    }

    fn next_after_last(&self, text: &str) -> Option<Range<usize>> {
        let last = self.ranges.last()?;
        next_occurrence(text, &self.needle, last.end)
    }

    /// Quick Add Next: the next occurrence after the last one added. None when every
    /// occurrence is already selected.
    pub fn add_next(&mut self, text: &str) -> Option<Range<usize>> {
        let next = self.next_after_last(text)?;
        if self.ranges.contains(&next) {
            return None;
        }
        self.ranges.push(next.clone());
        Some(next)
    }

    /// Quick Skip Next: drops the last one added and selects the occurrence after it instead.
    /// False when there is no other occurrence to move to.
    pub fn skip_next(&mut self, text: &str) -> bool {
        let Some(next) = self.next_after_last(text) else {
            return false;
        };
        if self.ranges.last() == Some(&next) {
            return false;
        }
        self.ranges.pop();
        if !self.ranges.contains(&next) {
            self.ranges.push(next);
        }
        true
    }

    /// Undo Selection: drops the last one added, keeping at least the first.
    pub fn undo(&mut self) -> bool {
        if self.ranges.len() < 2 {
            return false;
        }
        self.ranges.pop();
        true
    }
}

/// Every non-overlapping place `needle` occurs, at most `limit` of them.
pub fn all_occurrences(text: &str, needle: &str, limit: usize) -> Vec<Range<usize>> {
    if needle.is_empty() {
        return Vec::new();
    }
    text.match_indices(needle)
        .take(limit)
        .map(|(at, matched)| at..at + matched.len())
        .collect()
}

/// For a selection spanning several lines: the offset of the end of each line it touches
/// (the selection's own end on the last one), where a cursor goes when splitting it.
pub fn line_ends_within(text: &str, selection: Range<usize>) -> Vec<usize> {
    let selection = selection.start.min(text.len())..selection.end.min(text.len());
    let mut ends = Vec::new();
    let mut line_start = text[..selection.start].rfind('\n').map_or(0, |at| at + 1);
    loop {
        let line_end = text[line_start..]
            .find('\n')
            .map_or(text.len(), |at| line_start + at);
        // A line ending in "\r\n" puts the cursor before the "\r".
        let content_end = if text[..line_end].ends_with('\r') { line_end - 1 } else { line_end };
        if line_start >= selection.end && !ends.is_empty() {
            break;
        }
        ends.push(content_end.min(selection.end.max(line_start)).max(line_start));
        if line_end >= selection.end || line_end >= text.len() {
            break;
        }
        line_start = line_end + 1;
    }
    ends.dedup();
    ends
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn the_word_around_an_offset_is_found() {
        let text = "let foo_bar = 12;";
        assert_eq!(word_range_at(text, 6), Some(4..11));
        assert_eq!(word_range_at(text, 4), Some(4..11), "at the start of the word");
        assert_eq!(word_range_at(text, 11), Some(4..11), "just after the word");
        assert_eq!(word_range_at(text, 3), Some(0..3), "touching the end of let");
        assert_eq!(word_range_at("a  b", 2), None, "between spaces");
        assert_eq!(word_range_at("中文 字", 3), Some(0..6));
        assert_eq!(word_range_at("", 0), None);
    }

    #[core::prelude::v1::test]
    fn a_run_adds_skips_and_undoes() {
        let text = "foo bar foo baz foo";
        let mut run = Run::new(text, 0..3).unwrap();
        assert_eq!(run.add_next(text), Some(8..11));
        assert!(run.skip_next(text));
        assert_eq!(run.ranges, vec![0..3, 16..19]);
        // Wrapping round to the first one adds nothing.
        assert_eq!(run.add_next(text), None);
        assert!(run.undo());
        assert_eq!(run.ranges, vec![0..3]);
        assert!(!run.undo());
        // Skipping the only selection moves it to the next occurrence.
        assert!(run.skip_next(text));
        assert_eq!(run.ranges, vec![8..11]);
        assert!(run.is_current(text, &(8..11)));
        assert!(!run.is_current("fox bar fox", &(8..11)));
        assert!(!run.is_current(text, &(0..3)));
        // A text with one occurrence has nothing to skip to.
        let mut lone = Run::new("foo bar", 0..3).unwrap();
        assert!(!lone.skip_next("foo bar"));
        assert_eq!(lone.ranges, vec![0..3]);
    }

    #[core::prelude::v1::test]
    fn the_next_occurrence_wraps_around() {
        let text = "ab cd ab ef ab";
        assert_eq!(next_occurrence(text, "ab", 2), Some(6..8));
        assert_eq!(next_occurrence(text, "ab", 8), Some(12..14));
        assert_eq!(next_occurrence(text, "ab", 14), Some(0..2), "wraps to the start");
        assert_eq!(next_occurrence(text, "zz", 0), None);
        assert_eq!(next_occurrence(text, "", 0), None);
        assert_eq!(next_occurrence("x", "x", 99), Some(0..1));
    }

    #[core::prelude::v1::test]
    fn all_occurrences_do_not_overlap_and_respect_the_limit() {
        assert_eq!(all_occurrences("aaaa", "aa", 10), vec![0..2, 2..4]);
        assert_eq!(all_occurrences("x y x y x", "x", 2), vec![0..1, 4..5]);
        assert!(all_occurrences("abc", "", 5).is_empty());
    }

    #[core::prelude::v1::test]
    fn splitting_a_selection_gives_one_cursor_per_line() {
        let text = "one\ntwo words\nthree\nfour";
        // From the middle of line 1 to the middle of line 3.
        assert_eq!(line_ends_within(text, 1..16), vec![3, 13, 16]);
        // A selection inside one line: its own end.
        assert_eq!(line_ends_within(text, 5..8), vec![8]);
        // CRLF lines put the cursor before the carriage return.
        assert_eq!(line_ends_within("a\r\nb\r\nc", 0..7), vec![1, 4, 7]);
        // A selection that ends exactly at a line start does not add a cursor on the next line.
        assert_eq!(line_ends_within("ab\ncd\n", 0..3), vec![2]);
    }
}
