//! Occurrence highlighting (Sublime's `match_selection`): the other places in a tab where
//! the word at the cursor, or the selected text, appears. These helpers find them; the
//! editor paints them as range decorations.

use std::ops::Range;

/// No more than this many occurrences are highlighted; a word this common is noise.
pub const LIMIT: usize = 2000;
/// Texts larger than this (bytes) are not searched.
pub const MAX_TEXT: usize = 32 << 20;
/// Selections longer than this are not looked for.
const MAX_QUERY: usize = 256;

pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The word touching byte `offset`: the one it is in or at the start of, else the one that
/// ends there. None between non-word characters.
pub fn word_at(text: &str, offset: usize) -> Option<Range<usize>> {
    let offset = offset.min(text.len());
    if !text.is_char_boundary(offset) {
        return None;
    }
    let after = text[offset..].chars().next().filter(|c| is_word_char(*c));
    let before = text[..offset].chars().next_back().filter(|c| is_word_char(*c));
    if after.is_none() && before.is_none() {
        return None;
    }
    let start = text[..offset].char_indices().rev().take_while(|(_, c)| is_word_char(*c)).last().map_or(offset, |(at, _)| at);
    let end = text[offset..].char_indices().find(|(_, c)| !is_word_char(*c)).map_or(text.len(), |(at, _)| offset + at);
    Some(start..end)
}

fn is_whole_word(text: &str, range: &Range<usize>) -> bool {
    let before = text[..range.start].chars().next_back().is_some_and(is_word_char);
    let after = text[range.end..].chars().next().is_some_and(is_word_char);
    !before && !after && text[range.clone()].chars().all(is_word_char)
}

/// What to look for at this selection: the word at an empty selection, or the selected text
/// when it is on one line, not blank at either end and not too long. The flag says whether
/// only whole words match: always for the word at the cursor, and for a selection that is
/// exactly a word.
pub fn query(text: &str, selection: &Range<usize>) -> Option<(Range<usize>, bool)> {
    if selection.end > text.len() || !text.is_char_boundary(selection.start) || !text.is_char_boundary(selection.end) {
        return None;
    }
    if selection.is_empty() {
        return word_at(text, selection.start).map(|word| (word, true));
    }
    let selected = &text[selection.clone()];
    let trimmed = selected.trim();
    if selected.len() > MAX_QUERY || trimmed.len() != selected.len() || selected.contains('\n') {
        return None;
    }
    Some((selection.clone(), is_whole_word(text, selection)))
}

/// Where `needle` appears in `text`, without overlaps, at most `LIMIT` of them; None past
/// the limit. With `whole_word`, only where it is not part of a longer word.
pub fn find(text: &str, needle: &str, whole_word: bool) -> Option<Vec<Range<usize>>> {
    if needle.is_empty() {
        return Some(Vec::new());
    }
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find(needle) {
        let range = from + at..from + at + needle.len();
        from = range.end;
        if whole_word {
            let before = text[..range.start].chars().next_back().is_some_and(is_word_char);
            let after = text[range.end..].chars().next().is_some_and(is_word_char);
            if before || after {
                continue;
            }
        }
        if found.len() == LIMIT {
            return None;
        }
        found.push(range);
    }
    Some(found)
}

/// The ranges to highlight for this selection. Nothing when the text appears only once,
/// since there is no other place to show; the selection itself is left out, since it is
/// painted as a selection already.
pub fn highlights(text: &str, selection: &Range<usize>) -> Vec<Range<usize>> {
    let Some((range, whole_word)) = query(text, selection) else {
        return Vec::new();
    };
    match find(text, &text[range], whole_word) {
        Some(found) if found.len() > 1 => found.into_iter().filter(|range| selection.is_empty() || range != selection).collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_word_at_the_cursor_is_the_one_it_touches() {
        let text = "let foo_1 = bar(foo_1);";
        assert_eq!(word_at(text, 4), Some(4..9), "at the start");
        assert_eq!(word_at(text, 6), Some(4..9), "inside");
        assert_eq!(word_at(text, 9), Some(4..9), "at the end");
        assert_eq!(word_at(text, 10), None, "between spaces and signs");
        assert_eq!(word_at(text, 15), Some(12..15), "a word before a sign");
        assert_eq!(word_at("名前 x", 3), Some(0..6), "letters of any script");
        assert_eq!(word_at("", 0), None);
    }

    #[test]
    fn the_word_at_the_cursor_matches_whole_words_only() {
        let text = "foo food foo.bar xfoo foo";
        assert_eq!(highlights(text, &(1..1)), vec![0..3, 9..12, 22..25]);
        assert_eq!(highlights("foo bar", &(1..1)), Vec::<Range<usize>>::new(), "one place is nothing to show");
        assert_eq!(highlights(text, &(3..3)), vec![0..3, 9..12, 22..25], "at the end of the word");
    }

    #[test]
    fn a_selection_matches_its_text() {
        let text = "foo food foo";
        assert_eq!(highlights(text, &(0..3)), vec![9..12], "a selected word: whole words, not itself");
        assert_eq!(highlights(text, &(4..6)), vec![0..2, 9..11], "part of a word: anywhere");
        assert_eq!(highlights(text, &(3..5)), Vec::<Range<usize>>::new(), "blank at one end");
        assert_eq!(highlights("a\nb a\nb", &(0..3)), Vec::<Range<usize>>::new(), "more than one line");
        assert_eq!(highlights("a.b a.b", &(0..3)), vec![4..7], "signs too");
    }

    #[test]
    fn too_many_is_nothing() {
        let text = "x ".repeat(LIMIT + 1);
        assert_eq!(highlights(&text, &(0..0)), Vec::<Range<usize>>::new());
        assert_eq!(find(&"x ".repeat(LIMIT), "x", true).map(|found| found.len()), Some(LIMIT));
    }
}
