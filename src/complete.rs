//! Word completion: while typing, offers the words of the document that start with what is
//! already typed, nearest to the cursor first (like Sublime's default completions).

use std::{collections::HashMap, ops::Range, rc::Rc};

use anyhow::Result;
use gpui_kit::component::input::{CompletionProvider, Rope, RopeExt};
use gpui_kit::{App, AppContext as _, Task, Window};
use lsp_types::{
    CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse, CompletionTextEdit,
    TextEdit,
};

/// Documents larger than this are searched only around the cursor.
const WINDOW_BYTES: usize = 300 * 1024;
const MAX_ITEMS: usize = 40;
const MIN_PREFIX_CHARS: usize = 2;

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

fn floor_boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// The word fragment just before `cursor` (byte range), or None when it is too short.
pub fn prefix_range(text: &str, cursor: usize) -> Option<Range<usize>> {
    let cursor = floor_boundary(text, cursor);
    let start = text[..cursor]
        .char_indices()
        .rev()
        .take_while(|(_, character)| is_word(*character))
        .last()
        .map_or(cursor, |(index, _)| index);
    (text[start..cursor].chars().count() >= MIN_PREFIX_CHARS).then_some(start..cursor)
}

fn starts_with_ignore_case(word: &str, prefix: &str) -> bool {
    let mut word_chars = word.chars().flat_map(char::to_lowercase);
    prefix.chars().flat_map(char::to_lowercase).all(|wanted| word_chars.next() == Some(wanted))
}

/// Words that continue the fragment before `cursor`, best first: same-case prefixes before
/// other-case ones, then by distance from the cursor. The fragment being typed is not offered
/// as a completion of itself.
pub fn word_completions(text: &str, cursor: usize, limit: usize) -> Vec<String> {
    let cursor = floor_boundary(text, cursor);
    let Some(prefix) = prefix_range(text, cursor) else {
        return Vec::new();
    };
    let (from, to) = if text.len() > 2 * WINDOW_BYTES {
        (floor_boundary(text, cursor.saturating_sub(WINDOW_BYTES)), floor_boundary(text, cursor + WINDOW_BYTES))
    } else {
        (0, text.len())
    };
    let typed = &text[prefix.clone()];
    let mut nearest: HashMap<&str, usize> = HashMap::new();
    let mut start = None;
    let window = &text[from..to];
    let mut visit = |begin: usize, end: usize| {
        let (begin, end) = (from + begin, from + end);
        if begin == prefix.start && end == prefix.end {
            return; // the fragment under the cursor
        }
        let word = &text[begin..end];
        if word.len() > typed.len() && starts_with_ignore_case(word, typed) {
            let distance = begin.abs_diff(cursor);
            nearest.entry(word).and_modify(|best| *best = (*best).min(distance)).or_insert(distance);
        }
    };
    for (index, character) in window.char_indices() {
        match (is_word(character), start) {
            (true, None) => start = Some(index),
            (false, Some(begin)) => {
                visit(begin, index);
                start = None;
            }
            _ => {}
        }
    }
    if let Some(begin) = start {
        visit(begin, window.len());
    }
    let mut words: Vec<(&str, usize)> = nearest.into_iter().collect();
    words.sort_by_key(|(word, distance)| (!word.starts_with(typed), *distance, word.len(), *word));
    words.into_iter().take(limit).map(|(word, _)| word.to_owned()).collect()
}

pub struct WordCompletion;

impl CompletionProvider for WordCompletion {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        _: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        let rope = text.clone();
        cx.background_spawn(async move {
            // Look at a bounded slice of a big document, then map offsets back.
            let from = rope.floor_char_boundary(offset.saturating_sub(WINDOW_BYTES));
            let to = rope.floor_char_boundary((offset + WINDOW_BYTES).min(rope.len()));
            let slice = rope.slice(from..to).to_string();
            let local = offset - from;
            let Some(prefix) = prefix_range(&slice, local) else {
                return Ok(CompletionResponse::Array(Vec::new()));
            };
            let range = lsp_types::Range {
                start: rope.offset_to_position(from + prefix.start),
                end: rope.offset_to_position(from + prefix.end),
            };
            let items = word_completions(&slice, local, MAX_ITEMS)
                .into_iter()
                .map(|word| CompletionItem {
                    label: word.clone(),
                    kind: Some(CompletionItemKind::TEXT),
                    text_edit: Some(CompletionTextEdit::Edit(TextEdit { range, new_text: word })),
                    ..Default::default()
                })
                .collect();
            Ok(CompletionResponse::Array(items))
        })
    }

    fn is_completion_trigger(&self, _offset: usize, new_text: &str, _: &mut App) -> bool {
        let mut characters = new_text.chars();
        matches!((characters.next(), characters.next()), (Some(character), None) if is_word(character))
    }
}

pub fn provider() -> Rc<dyn CompletionProvider> {
    Rc::new(WordCompletion)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn the_typed_fragment_is_found() {
        assert_eq!(prefix_range("let value_x = va", 16), Some(14..16));
        assert_eq!(prefix_range("a", 1), None, "one character is too little");
        assert_eq!(prefix_range("foo bar", 3), Some(0..3));
        assert_eq!(prefix_range("foo.", 4), None);
        // "中文字" is nine bytes and a space is one: "ab" is bytes 10..12.
        assert_eq!(prefix_range("中文字 ab", 12), Some(10..12));
        assert_eq!(prefix_range("中文字", 9), Some(0..9));
    }

    #[core::prelude::v1::test]
    fn words_are_offered_nearest_first_and_never_the_fragment_itself() {
        let text = "alpha_one\nalphabet\nfunction alpha_two() { alp";
        let cursor = text.len();
        let words = word_completions(text, cursor, 10);
        assert_eq!(words, vec!["alpha_two", "alphabet", "alpha_one"]);
        assert!(!words.contains(&"alp".to_owned()));
    }

    #[core::prelude::v1::test]
    fn matching_ignores_case_but_prefers_the_typed_case() {
        let text = "Value valid VALUE vx va";
        let words = word_completions(text, text.len(), 10);
        // "va" matches Value, valid and VALUE; lower-case "va" prefixes come first.
        assert_eq!(words[0], "valid");
        assert!(words.contains(&"Value".to_owned()) && words.contains(&"VALUE".to_owned()));
        assert!(!words.contains(&"vx".to_owned()));
    }

    #[core::prelude::v1::test]
    fn the_limit_and_unicode_are_respected() {
        let text = "naïve naïveté naïvely na";
        let words = word_completions(text, text.len(), 2);
        assert_eq!(words.len(), 2);
        assert!(words.iter().all(|word| word.starts_with("naï")));
    }

    #[core::prelude::v1::test]
    fn a_big_document_is_searched_only_near_the_cursor() {
        let far = "farword ".repeat(10);
        let filler = "x ".repeat(WINDOW_BYTES); // pushes the first words out of the window
        let text = format!("{far}{filler}near nearby ne");
        let words = word_completions(&text, text.len(), 10);
        assert_eq!(words, vec!["nearby", "near"], "nearest to the cursor first");
        assert!(word_completions(&format!("{far}{filler}fa"), text.len().min(far.len() + filler.len() + 2), 10).is_empty());
    }
}
