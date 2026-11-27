//! Snippets: a short trigger word expands on Tab into a template with tab stops, like
//! Sublime's snippets. A body may hold `$1`, `${1:default}` and `$0` (where the cursor ends);
//! Tab moves from one stop to the next. Mirrors (the same number twice) are not kept in sync.
//!
//! User snippets come from `snippets.json`, a list of `{"trigger", "content", "languages"}`
//! where `languages` (file extensions such as `rs`) is optional.

use std::ops::Range;

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    pub trigger: String,
    pub content: String,
    /// File extensions the snippet applies to; empty means every file.
    pub languages: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Expanded {
    pub text: String,
    /// Tab stops in the order Tab visits them, the last being `$0` (or the end of the text).
    pub stops: Vec<Range<usize>>,
}

/// Builds the text to insert. `indent` is put after every newline of the body (the line the
/// trigger stood on), and a tab character of the body becomes `tab`.
pub fn expand(body: &str, indent: &str, tab: &str) -> Expanded {
    let chars: Vec<char> = body.chars().collect();
    let mut text = String::new();
    let mut numbered: Vec<(u32, Range<usize>)> = Vec::new();
    let mut final_stop: Option<Range<usize>> = None;
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' if matches!(chars.get(i + 1), Some('$' | '\\' | '}')) => {
                text.push(chars[i + 1]);
                i += 2;
            }
            '$' => match stop_at(&chars, i) {
                Some((number, default, next)) => {
                    let start = text.len();
                    push_text(&mut text, &default, indent, tab);
                    let range = start..text.len();
                    if number == 0 {
                        final_stop.get_or_insert(range);
                    } else if !numbered.iter().any(|(n, _)| *n == number) {
                        numbered.push((number, range));
                    }
                    i = next;
                }
                None => {
                    text.push('$');
                    i += 1;
                }
            },
            other => {
                push_text(&mut text, &other.to_string(), indent, tab);
                i += 1;
            }
        }
    }
    numbered.sort_by_key(|(number, _)| *number);
    let mut stops: Vec<Range<usize>> = numbered.into_iter().map(|(_, range)| range).collect();
    stops.push(final_stop.unwrap_or(text.len()..text.len()));
    Expanded { text, stops }
}

fn push_text(out: &mut String, text: &str, indent: &str, tab: &str) {
    for ch in text.chars() {
        match ch {
            '\n' => {
                out.push('\n');
                out.push_str(indent);
            }
            '\t' => out.push_str(tab),
            other => out.push(other),
        }
    }
}

/// Reads `$1`, `${1}` or `${1:default}` at `at`; returns the number, the default text and the
/// index after it.
fn stop_at(chars: &[char], at: usize) -> Option<(u32, String, usize)> {
    let mut i = at + 1;
    let braced = chars.get(i) == Some(&'{');
    if braced {
        i += 1;
    }
    let digits_start = i;
    while chars.get(i).is_some_and(char::is_ascii_digit) {
        i += 1;
    }
    if i == digits_start {
        return None;
    }
    let number: u32 = chars[digits_start..i].iter().collect::<String>().parse().ok()?;
    if !braced {
        return Some((number, String::new(), i));
    }
    match chars.get(i) {
        Some('}') => Some((number, String::new(), i + 1)),
        Some(':') => {
            i += 1;
            let mut default = String::new();
            while let Some(&ch) = chars.get(i) {
                match ch {
                    '}' => return Some((number, default, i + 1)),
                    '\\' if matches!(chars.get(i + 1), Some('}' | '$' | '\\')) => {
                        default.push(chars[i + 1]);
                        i += 2;
                    }
                    other => {
                        default.push(other);
                        i += 1;
                    }
                }
            }
            None
        }
        _ => None,
    }
}

/// The identifier characters just before `cursor`: the word a Tab may expand.
pub fn trigger_before(text: &str, cursor: usize) -> Option<Range<usize>> {
    let before = text.get(..cursor)?;
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, ch)| ch.is_alphanumeric() || *ch == '_')
        .last()
        .map(|(at, _)| at)?;
    Some(start..cursor)
}

/// The snippets a user file defines; entries that are not objects with a trigger and content
/// are skipped.
pub fn parse_user(text: &str) -> Vec<Snippet> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let trigger = item.get("trigger")?.as_str()?.trim();
            let content = item.get("content")?.as_str()?;
            if trigger.is_empty() || trigger.contains(char::is_whitespace) {
                return None;
            }
            let languages = item
                .get("languages")
                .and_then(Value::as_array)
                .map(|list| list.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                .unwrap_or_default();
            Some(Snippet { trigger: trigger.to_owned(), content: content.to_owned(), languages })
        })
        .collect()
}

/// The snippet for `trigger` in a file with extension `language`: a user snippet beats a
/// built-in one, and one made for the language beats one for every file.
pub fn find<'a>(user: &'a [Snippet], trigger: &str, language: &str) -> Option<Snippet> {
    let applies = |snippet: &Snippet| snippet.trigger == trigger && (snippet.languages.is_empty() || snippet.languages.iter().any(|l| l == language));
    let specific = |snippet: &Snippet| !snippet.languages.is_empty();
    let builtin = builtins();
    user.iter()
        .filter(|s| applies(s))
        .max_by_key(|s| specific(s))
        .cloned()
        .or_else(|| builtin.iter().filter(|s| applies(s)).max_by_key(|s| specific(s)).cloned())
}

fn builtins() -> Vec<Snippet> {
    const TABLE: &[(&str, &str, &[&str])] = &[
        ("fn", "fn ${1:name}(${2}) {\n\t$0\n}", &["rs"]),
        ("test", "#[test]\nfn ${1:name}() {\n\t$0\n}", &["rs"]),
        ("impl", "impl ${1:Type} {\n\t$0\n}", &["rs"]),
        ("pl", "println!(\"${1}\");$0", &["rs"]),
        ("def", "def ${1:name}(${2}):\n\t${0:pass}", &["py"]),
        ("class", "class ${1:Name}:\n\tdef __init__(self${2}):\n\t\t$0", &["py"]),
        ("main", "if __name__ == \"__main__\":\n\t$0", &["py"]),
        ("for", "for (int ${1:i} = 0; $1 < ${2:n}; $1++) {\n\t$0\n}", &["c", "h", "cpp", "cc", "java", "js", "ts"]),
        ("if", "if (${1:condition}) {\n\t$0\n}", &["c", "h", "cpp", "cc", "java", "js", "ts"]),
        ("log", "console.log(${1});$0", &["js", "ts", "jsx", "tsx"]),
        ("fn", "function ${1:name}(${2}) {\n\t$0\n}", &["js", "ts"]),
        ("main", "int main(int argc, char **argv) {\n\t$0\n\treturn 0;\n}", &["c", "cpp", "cc"]),
        ("html", "<!DOCTYPE html>\n<html>\n<head>\n\t<title>${1:Title}</title>\n</head>\n<body>\n\t$0\n</body>\n</html>", &["html"]),
    ];
    TABLE
        .iter()
        .map(|(trigger, content, languages)| Snippet {
            trigger: (*trigger).to_owned(),
            content: (*content).to_owned(),
            languages: languages.iter().map(|l| (*l).to_owned()).collect(),
        })
        .collect()
}

/// Where the stops are after the text changed by `delta` bytes inside the current stop: its end
/// and every later stop move by `delta`.
pub fn shift_stops(stops: &mut [Range<usize>], current: usize, delta: isize) {
    let moved = |value: usize| (value as isize + delta).max(0) as usize;
    for (index, stop) in stops.iter_mut().enumerate() {
        if index == current {
            stop.end = moved(stop.end).max(stop.start);
        } else if index > current {
            *stop = moved(stop.start)..moved(stop.end);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn stops_are_numbered_and_the_final_one_is_last() {
        let e = expand("fn ${1:name}($2) {\n\t$0\n}", "", "    ");
        assert_eq!(e.text, "fn name() {\n    \n}");
        assert_eq!(e.stops, vec![3..7, 8..8, 16..16]);
    }

    #[core::prelude::v1::test]
    fn without_a_final_stop_the_cursor_ends_after_the_text() {
        let e = expand("a$1b", "", "\t");
        assert_eq!(e.text, "ab");
        assert_eq!(e.stops, vec![1..1, 2..2]);
        let e = expand("plain", "", "\t");
        assert_eq!(e.stops, vec![5..5]);
    }

    #[core::prelude::v1::test]
    fn later_lines_get_the_triggers_indent() {
        let e = expand("if {\n\t$0\n}", "  ", "\t");
        assert_eq!(e.text, "if {\n  \t\n  }");
        assert_eq!(e.stops, vec![8..8]);
    }

    #[core::prelude::v1::test]
    fn escapes_and_stray_dollars_are_literal() {
        let e = expand(r"cost \$5 and $x and ${1:a\}b}", "", "\t");
        assert_eq!(e.text, "cost $5 and $x and a}b");
        assert_eq!(e.stops, vec![19..22, 22..22]);
    }

    #[core::prelude::v1::test]
    fn a_repeated_number_is_a_stop_only_once_but_keeps_its_default() {
        let e = expand("${1:i} < $1", "", "\t");
        assert_eq!(e.text, "i < ");
        assert_eq!(e.stops, vec![0..1, 4..4]);
        // The same number written twice with defaults keeps the first stop.
        let e = expand("${1:x} ${1:y}", "", "\t");
        assert_eq!(e.text, "x y");
        assert_eq!(e.stops[0], 0..1);
    }

    #[core::prelude::v1::test]
    fn unfinished_placeholders_are_literal() {
        assert_eq!(expand("${1:abc", "", "\t").text, "${1:abc");
        assert_eq!(expand("${x}", "", "\t").text, "${x}");
        assert_eq!(expand("é$1ü", "", "\t").stops, vec![2..2, 4..4]);
    }

    #[core::prelude::v1::test]
    fn the_trigger_is_the_word_before_the_cursor() {
        assert_eq!(trigger_before("let x = fn", 10), Some(8..10));
        assert_eq!(trigger_before("a fn", 4), Some(2..4));
        assert_eq!(trigger_before("a fn ", 5), None);
        assert_eq!(trigger_before("é_x", 4), Some(0..4));
        assert_eq!(trigger_before("", 0), None);
    }

    #[core::prelude::v1::test]
    fn user_snippets_override_built_in_ones_and_languages_filter() {
        let user = parse_user(r#"[{"trigger":"fn","content":"MINE","languages":["rs"]},{"trigger":"zz","content":"Z"},{"trigger":"bad trigger","content":"x"},{"trigger":"q"}]"#);
        assert_eq!(user.len(), 2);
        assert_eq!(find(&user, "fn", "rs").unwrap().content, "MINE");
        assert!(find(&user, "fn", "js").unwrap().content.starts_with("function"));
        assert_eq!(find(&user, "zz", "anything").unwrap().content, "Z");
        assert_eq!(find(&user, "def", "rs"), None);
        assert!(find(&user, "def", "py").is_some());
        assert!(parse_user("not json").is_empty());
    }

    #[core::prelude::v1::test]
    fn typing_in_a_stop_moves_the_later_ones() {
        let mut stops = vec![3..7, 10..10, 15..15];
        // "name" (4 bytes) became "foo" (3 bytes).
        shift_stops(&mut stops, 0, -1);
        assert_eq!(stops, vec![3..6, 9..9, 14..14]);
        shift_stops(&mut stops, 1, 5);
        assert_eq!(stops, vec![3..6, 9..14, 19..19]);
    }
}
