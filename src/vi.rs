//! Vi-style modal editing, a first subset of Sublime Text's "Vintage" mode, with no gpui in
//! it: the engine gets the text, the editor's selection and one key, and answers with at most
//! one replacement and the selection to show. `main.rs` feeds it keys and applies the result.
//!
//! Positions are UTF-8 byte offsets on character boundaries. A line ends at `\n`; a `\r` just
//! before it belongs to the line ending, not to the text of the line. The normal-mode cursor
//! sits on a character (never on the line ending, except on an empty line); the editor draws
//! it as a caret just before that character.
//!
//! Built: normal, insert, visual and visual-line modes; the motions `h j k l w W b B e E 0 ^ $
//! gg G f F t T ; , % { } + - * # n N` with counts; the operators `d c y > <` with a motion, a
//! text object (`iw aw iW aW i" a" i' a' i( a( ib i[ a[ i{ a{ iB i< a<`) or doubled; `x X D C
//! s S Y p P u ctrl-r r J ~ o O a A i I .` and `v V` with `o`, operators, `~ u U J r p`.
//! One register (the unnamed one), no `/` search, no marks, no macros, no ex commands.

use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Normal,
    Insert,
    Visual,
    VisualLine,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Char(char),
    Esc,
    Enter,
    Backspace,
    Delete,
    Tab,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    CtrlR,
}

/// Turns the parts of a gpui keystroke into a vi key. None means "not for vi": the key goes
/// on to the editor and the app's bindings (cmd and alt chords, other ctrl chords, function
/// keys, page up and down).
///
/// With a non-ASCII input source (Zhuyin, Japanese...) gpui puts the ASCII key in `key` and
/// the typed character in `key_char`, so `key_char` is used only when it is one ASCII
/// character, and `key` (upper-cased with shift) otherwise.
pub fn key_from(key: &str, key_char: Option<&str>, ctrl: bool, alt: bool, cmd: bool, shift: bool) -> Option<Key> {
    if cmd || alt {
        return None;
    }
    if ctrl {
        return match key {
            "r" => Some(Key::CtrlR),
            "[" => Some(Key::Esc),
            _ => None,
        };
    }
    let named = match key {
        "escape" => Some(Key::Esc),
        "enter" => Some(Key::Enter),
        "backspace" => Some(Key::Backspace),
        "delete" => Some(Key::Delete),
        "tab" => Some(Key::Tab),
        "left" => Some(Key::Left),
        "right" => Some(Key::Right),
        "up" => Some(Key::Up),
        "down" => Some(Key::Down),
        "home" => Some(Key::Home),
        "end" => Some(Key::End),
        "space" => Some(Key::Char(' ')),
        _ => None,
    };
    if named.is_some() {
        return named;
    }
    let single = |text: &str| {
        let mut chars = text.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) if c.is_ascii() && !c.is_ascii_control() => Some(c),
            _ => None,
        }
    };
    if let Some(c) = key_char.and_then(single) {
        return Some(Key::Char(c));
    }
    single(key).map(|c| Key::Char(if shift { c.to_ascii_uppercase() } else { c }))
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Register {
    pub text: String,
    /// Whole lines (from `dd`, `yy`, `V`...): put above or below the line, not in it.
    pub linewise: bool,
}

#[derive(Clone, Debug)]
struct Change {
    /// The keys of the command without its count.
    keys: Vec<Key>,
    count: Option<usize>,
    /// What was typed in the insert mode the command started, if it could be worked out.
    inserted: Option<String>,
}

/// State shared by every tab: the register, the last change (for `.`), the last `f`/`t`
/// (for `;` and `,`) and the last `*`/`#` word (for `n` and `N`).
#[derive(Default)]
pub struct Shared {
    pub register: Register,
    last_change: Option<Change>,
    last_find: Option<(char, char)>,
    last_search: Option<(String, bool)>,
    replaying: bool,
}

/// What the editor needs to know about the file.
pub struct Config {
    /// One level of indentation for `>` and `<` (a tab or spaces).
    pub indent: String,
    /// Spaces that `<` removes when a line is indented with spaces.
    pub tab_size: usize,
    /// The file's line ending, for `o`, `O`, `J` and linewise puts.
    pub newline: &'static str,
}

impl Default for Config {
    fn default() -> Self {
        Self { indent: "    ".to_owned(), tab_size: 4, newline: "\n" }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
}

/// The result of one key: replace `edit.range` (offsets in the text the key was given) with
/// `edit.text`, then show `selection` (offsets in the new text), then undo or redo the given
/// number of times.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub edit: Option<Edit>,
    pub selection: Range<usize>,
    /// The caret is at the start of `selection`.
    pub reversed: bool,
    pub undo: usize,
    pub redo: usize,
    /// Escape was pressed: the editor should also get its own Escape (closes popups,
    /// collapses extra cursors).
    pub escape_editor: bool,
}

struct InsertSession {
    /// The text when insert mode started, to work out what was typed.
    before: String,
    count: usize,
    change: Option<Change>,
}

pub struct Vi {
    mode: Mode,
    cursor: usize,
    anchor: usize,
    /// Column (in characters) that `j` and `k` keep; `usize::MAX` after `$`.
    want_col: Option<usize>,
    pending: Vec<Key>,
    /// The selection last handed to the editor, to notice changes made outside vi (mouse).
    shown: Option<(Range<usize>, bool)>,
    insert: Option<InsertSession>,
}

impl Default for Vi {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------------------
// Text helpers.

fn next(t: &str, p: usize) -> usize {
    t[p..].chars().next().map_or(p, |c| p + c.len_utf8())
}

fn prev(t: &str, p: usize) -> usize {
    t[..p].chars().next_back().map_or(p, |c| p - c.len_utf8())
}

fn char_at(t: &str, p: usize) -> Option<char> {
    t.get(p..)?.chars().next()
}

fn line_start(t: &str, p: usize) -> usize {
    t[..p].rfind('\n').map_or(0, |i| i + 1)
}

/// Offset of the `\n` that ends the line holding `p`, or the end of the text.
fn line_break(t: &str, p: usize) -> usize {
    t[p..].find('\n').map_or(t.len(), |i| p + i)
}

/// End of the line's text (before `\r\n` or `\n`).
fn line_end(t: &str, p: usize) -> usize {
    let start = line_start(t, p);
    let nl = line_break(t, p);
    if nl < t.len() && nl > start && t.as_bytes()[nl - 1] == b'\r' {
        nl - 1
    } else {
        nl
    }
}

/// Start of the next line, or the end of the text.
fn after_line(t: &str, p: usize) -> usize {
    let nl = line_break(t, p);
    if nl < t.len() { nl + 1 } else { t.len() }
}

fn line_index(t: &str, p: usize) -> usize {
    memchr::memchr_iter(b'\n', &t.as_bytes()[..p]).count()
}

fn last_line(t: &str) -> usize {
    memchr::memchr_iter(b'\n', t.as_bytes()).count()
}

fn nth_line_start(t: &str, n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    memchr::memchr_iter(b'\n', t.as_bytes()).nth(n - 1).map_or(t.len(), |i| i + 1)
}

fn is_blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

fn line_is_empty(t: &str, p: usize) -> bool {
    line_start(t, p) == line_end(t, p)
}

fn first_non_blank(t: &str, p: usize) -> usize {
    let start = line_start(t, p);
    let end = line_end(t, p);
    match t[start..end].char_indices().find(|(_, c)| !is_blank(*c)) {
        Some((i, _)) => start + i,
        None => clamp_normal(t, end),
    }
}

/// Where the normal-mode cursor may be: on a character of the line, or at the start of an
/// empty line.
fn clamp_normal(t: &str, p: usize) -> usize {
    let mut p = p.min(t.len());
    while !t.is_char_boundary(p) {
        p -= 1;
    }
    let start = line_start(t, p);
    let end = line_end(t, p);
    if p >= end {
        if end > start { prev(t, end) } else { start }
    } else {
        p
    }
}

fn column(t: &str, p: usize) -> usize {
    t[line_start(t, p)..p].chars().count()
}

/// The position `col` characters into the line starting at `start`, clamped to its last
/// character.
fn at_column(t: &str, start: usize, col: usize) -> usize {
    let end = line_end(t, start);
    let p = t[start..end].char_indices().nth(col).map_or(end, |(i, _)| start + i);
    clamp_normal(t, p)
}

fn class(c: char, big: bool) -> u8 {
    if c.is_whitespace() {
        0
    } else if big || c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

fn is_keyword(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn word_fwd(t: &str, p: usize, big: bool) -> usize {
    let len = t.len();
    let mut p = p;
    if p >= len {
        return len;
    }
    let first = class(char_at(t, p).unwrap_or(' '), big);
    if first != 0 {
        while p < len && class(char_at(t, p).unwrap_or(' '), big) == first {
            p = next(t, p);
        }
    }
    while p < len {
        let c = char_at(t, p).unwrap_or(' ');
        if c == '\n' {
            p = next(t, p);
            // An empty line counts as a word.
            if p < len && line_is_empty(t, p) {
                return p;
            }
        } else if c.is_whitespace() {
            p = next(t, p);
        } else {
            break;
        }
    }
    p
}

fn word_back(t: &str, p: usize, big: bool) -> usize {
    if p == 0 {
        return 0;
    }
    let mut p = prev(t, p);
    loop {
        let c = char_at(t, p).unwrap_or(' ');
        if !c.is_whitespace() {
            break;
        }
        if line_is_empty(t, p) {
            return line_start(t, p);
        }
        if p == 0 {
            return 0;
        }
        p = prev(t, p);
    }
    let kind = class(char_at(t, p).unwrap_or(' '), big);
    while p > 0 {
        let q = prev(t, p);
        if class(char_at(t, q).unwrap_or(' '), big) == kind {
            p = q;
        } else {
            break;
        }
    }
    p
}

/// The end of the word after `p`. With `stop`, a cursor already on the last character of a
/// word stays there (`cw`).
fn word_end(t: &str, p: usize, big: bool, stop: bool) -> Option<usize> {
    let len = t.len();
    if p >= len {
        return None;
    }
    if stop {
        let kind = class(char_at(t, p)?, big);
        let q = next(t, p);
        if kind != 0 && (q >= len || class(char_at(t, q)?, big) != kind) {
            return Some(p);
        }
    }
    let mut p = next(t, p);
    while p < len && char_at(t, p)?.is_whitespace() {
        p = next(t, p);
    }
    if p >= len {
        return None;
    }
    let kind = class(char_at(t, p)?, big);
    loop {
        let q = next(t, p);
        if q < len && class(char_at(t, q)?, big) == kind {
            p = q;
        } else {
            return Some(p);
        }
    }
}

fn matching_bracket(t: &str, p: usize) -> Option<usize> {
    let end = line_end(t, p);
    let (at, c) = t[p..end].char_indices().find(|(_, c)| "()[]{}".contains(*c)).map(|(i, c)| (p + i, c))?;
    let (open, close, forward) = match c {
        '(' => ('(', ')', true),
        '[' => ('[', ']', true),
        '{' => ('{', '}', true),
        ')' => ('(', ')', false),
        ']' => ('[', ']', false),
        _ => ('{', '}', false),
    };
    let mut depth = 0usize;
    if forward {
        for (i, ch) in t[at..].char_indices() {
            if ch == open {
                depth += 1;
            } else if ch == close {
                depth -= 1;
                if depth == 0 {
                    return Some(at + i);
                }
            }
        }
    } else {
        for (i, ch) in t[..next(t, at)].char_indices().rev() {
            if ch == close {
                depth += 1;
            } else if ch == open {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
        }
    }
    None
}

/// The innermost `open`/`close` pair around `p` (a bracket under the cursor counts).
fn enclosing(t: &str, p: usize, open: char, close: char) -> Option<(usize, usize)> {
    let mut depth = 0usize;
    let mut start = None;
    for (i, ch) in t[..next(t, p)].char_indices().rev() {
        if ch == close && i != p {
            depth += 1;
        } else if ch == open {
            if depth == 0 {
                start = Some(i);
                break;
            }
            depth -= 1;
        }
    }
    let start = start?;
    let mut depth = 0usize;
    for (i, ch) in t[start..].char_indices() {
        if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
            if depth == 0 {
                return Some((start, start + i));
            }
        }
    }
    None
}

fn text_object(t: &str, p: usize, inner: bool, object: char) -> Option<Range<usize>> {
    match object {
        'w' | 'W' => word_object(t, p, inner, object == 'W'),
        '"' | '\'' | '`' => quote_object(t, p, inner, object),
        _ => {
            let (open, close) = match object {
                '(' | ')' | 'b' => ('(', ')'),
                '[' | ']' => ('[', ']'),
                '{' | '}' | 'B' => ('{', '}'),
                '<' | '>' => ('<', '>'),
                _ => return None,
            };
            let (a, b) = enclosing(t, p, open, close)?;
            Some(if inner { next(t, a)..b } else { a..next(t, b) })
        }
    }
}

fn word_object(t: &str, p: usize, inner: bool, big: bool) -> Option<Range<usize>> {
    let start = line_start(t, p);
    let end = line_end(t, p);
    if p >= end {
        return None;
    }
    let kind_at = |q: usize| class(char_at(t, q).unwrap_or(' '), big);
    let run = |q: usize| {
        let kind = kind_at(q);
        let mut a = q;
        while a > start && kind_at(prev(t, a)) == kind {
            a = prev(t, a);
        }
        let mut b = next(t, q);
        while b < end && kind_at(b) == kind {
            b = next(t, b);
        }
        (a, b)
    };
    let (a, b) = run(p);
    if inner {
        return Some(a..b);
    }
    if kind_at(p) == 0 {
        // Blanks and the word after them.
        if b < end {
            let (_, word_end) = run(b);
            return Some(a..word_end);
        }
        return Some(a..b);
    }
    if b < end && kind_at(b) == 0 {
        let (_, blank_end) = run(b);
        return Some(a..blank_end);
    }
    // No blanks after the word: take the ones before it.
    if a > start && kind_at(prev(t, a)) == 0 {
        let (blank_start, _) = run(prev(t, a));
        return Some(blank_start..b);
    }
    Some(a..b)
}

fn quote_object(t: &str, p: usize, inner: bool, quote: char) -> Option<Range<usize>> {
    let start = line_start(t, p);
    let end = line_end(t, p);
    let mut quotes = Vec::new();
    let mut escaped = false;
    for (i, c) in t[start..end].char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == quote {
            quotes.push(start + i);
        }
    }
    let pairs: Vec<(usize, usize)> = quotes.chunks_exact(2).map(|pair| (pair[0], pair[1])).collect();
    let (a, b) = pairs
        .iter()
        .find(|(a, b)| *a <= p && p <= *b)
        .or_else(|| pairs.iter().find(|(a, _)| *a > p))
        .copied()?;
    Some(if inner { a + quote.len_utf8()..b } else { a..b + quote.len_utf8() })
}

fn toggle_case(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_lowercase() {
                c.to_uppercase().collect::<String>()
            } else if c.is_uppercase() {
                c.to_lowercase().collect::<String>()
            } else {
                c.to_string()
            }
        })
        .collect()
}

fn apply(t: &str, edit: &Edit) -> String {
    let mut out = String::with_capacity(t.len() + edit.text.len());
    out.push_str(&t[..edit.range.start]);
    out.push_str(&edit.text);
    out.push_str(&t[edit.range.end..]);
    out
}

/// What was inserted between `before` and `after`, if `after` is `before` with one piece of
/// text added (and nothing taken away).
fn inserted_text(before: &str, after: &str) -> Option<String> {
    let prefix = before.bytes().zip(after.bytes()).take_while(|(a, b)| a == b).count();
    let max_suffix = before.len().min(after.len()) - prefix;
    let suffix = before
        .bytes()
        .rev()
        .zip(after.bytes().rev())
        .take(max_suffix)
        .take_while(|(a, b)| a == b)
        .count();
    if before.len() - suffix != prefix {
        return None;
    }
    after.get(prefix..after.len() - suffix).map(str::to_owned)
}

/// The smallest single replacement that turns `before` into `after`.
fn diff_edit(before: &str, after: &str) -> Option<Edit> {
    if before == after {
        return None;
    }
    let mut prefix = before.bytes().zip(after.bytes()).take_while(|(a, b)| a == b).count();
    while !before.is_char_boundary(prefix) || !after.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let max_suffix = before.len().min(after.len()) - prefix;
    let mut suffix = before
        .bytes()
        .rev()
        .zip(after.bytes().rev())
        .take(max_suffix)
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(before.len() - suffix) || !after.is_char_boundary(after.len() - suffix) {
        suffix -= 1;
    }
    Some(Edit {
        range: prefix..before.len() - suffix,
        text: after[prefix..after.len() - suffix].to_owned(),
    })
}

/// Counts above this are cut down, so `99999999w` cannot hang the editor.
const MAX_COUNT: usize = 100_000;

// ---------------------------------------------------------------------------------------
// Parsing keys into commands.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Motion {
    Left,
    Right,
    Up,
    Down,
    WordFwd(bool),
    WordBack(bool),
    WordEnd(bool),
    LineStart,
    FirstNonBlank,
    LineEnd,
    FileStart,
    FileEnd,
    Find(char, char),
    RepeatFind(bool),
    Match,
    NextLine,
    PrevLine,
    ParaFwd,
    ParaBack,
    SearchWord(bool),
    SearchNext(bool),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Exclusive,
    Inclusive,
    Linewise,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Op {
    Delete,
    Change,
    Yank,
    Indent,
    Outdent,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Target {
    Motion(Motion, Option<usize>),
    Lines(Option<usize>),
    Object(bool, char),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    Esc,
    Redo,
    Move(Motion),
    Operate(Op, Target),
    Simple(char),
    Replace(char),
    Object(bool, char),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Cmd {
    count: Option<usize>,
    action: Action,
}

enum Parsed {
    Incomplete,
    Invalid,
    Done(Cmd),
}

fn read_count(keys: &[Key], i: &mut usize) -> Option<usize> {
    let mut count: Option<usize> = None;
    while let Some(Key::Char(c)) = keys.get(*i) {
        let Some(digit) = c.to_digit(10) else { break };
        if count.is_none() && digit == 0 {
            break;
        }
        count = Some((count.unwrap_or(0).saturating_mul(10).saturating_add(digit as usize)).min(MAX_COUNT));
        *i += 1;
    }
    count
}

fn parse_motion(keys: &[Key], i: usize) -> Result<Motion, Parsed> {
    let Some(key) = keys.get(i) else {
        return Err(Parsed::Incomplete);
    };
    let motion = match key {
        Key::Left | Key::Backspace | Key::Char('h') => Motion::Left,
        Key::Right | Key::Char('l') | Key::Char(' ') => Motion::Right,
        Key::Down | Key::Char('j') => Motion::Down,
        Key::Up | Key::Char('k') => Motion::Up,
        Key::Home | Key::Char('0') => Motion::LineStart,
        Key::End | Key::Char('$') => Motion::LineEnd,
        Key::Enter | Key::Char('+') => Motion::NextLine,
        Key::Char(c) => match c {
            'w' => Motion::WordFwd(false),
            'W' => Motion::WordFwd(true),
            'b' => Motion::WordBack(false),
            'B' => Motion::WordBack(true),
            'e' => Motion::WordEnd(false),
            'E' => Motion::WordEnd(true),
            '^' => Motion::FirstNonBlank,
            'G' => Motion::FileEnd,
            '%' => Motion::Match,
            '-' => Motion::PrevLine,
            '}' => Motion::ParaFwd,
            '{' => Motion::ParaBack,
            ';' => Motion::RepeatFind(false),
            ',' => Motion::RepeatFind(true),
            '*' => Motion::SearchWord(true),
            '#' => Motion::SearchWord(false),
            'n' => Motion::SearchNext(true),
            'N' => Motion::SearchNext(false),
            'g' => match keys.get(i + 1) {
                None => return Err(Parsed::Incomplete),
                Some(Key::Char('g')) => Motion::FileStart,
                Some(_) => return Err(Parsed::Invalid),
            },
            'f' | 'F' | 't' | 'T' => match keys.get(i + 1) {
                None => return Err(Parsed::Incomplete),
                Some(Key::Char(target)) => Motion::Find(*c, *target),
                Some(_) => return Err(Parsed::Invalid),
            },
            _ => return Err(Parsed::Invalid),
        },
        _ => return Err(Parsed::Invalid),
    };
    Ok(motion)
}

/// Number of keys a motion took (for checking nothing follows it).
fn motion_len(keys: &[Key], i: usize) -> usize {
    match keys.get(i) {
        Some(Key::Char('g' | 'f' | 'F' | 't' | 'T')) => 2,
        _ => 1,
    }
}

fn parse(keys: &[Key], visual: bool) -> Parsed {
    let mut i = 0;
    let count = read_count(keys, &mut i);
    let Some(key) = keys.get(i).copied() else {
        return Parsed::Incomplete;
    };
    let done = |action| Parsed::Done(Cmd { count, action });
    match key {
        Key::Esc => return done(Action::Esc),
        Key::CtrlR if !visual => return done(Action::Redo),
        Key::Delete => return done(Action::Simple('x')),
        Key::Char('r') => {
            return match keys.get(i + 1) {
                None => Parsed::Incomplete,
                Some(Key::Char(c)) => done(Action::Replace(*c)),
                Some(Key::Enter) => done(Action::Replace('\n')),
                Some(_) => Parsed::Invalid,
            };
        }
        _ => {}
    }
    if visual {
        if let Key::Char(c) = key {
            if "vVodxXDyYcsCS><~uUJpP".contains(c) {
                return done(Action::Simple(c));
            }
            if c == 'i' || c == 'a' {
                return match keys.get(i + 1) {
                    None => Parsed::Incomplete,
                    Some(Key::Char(object)) => done(Action::Object(c == 'i', *object)),
                    Some(_) => Parsed::Invalid,
                };
            }
        }
    } else if let Key::Char(c) = key {
        if "xXDCsSYpPuJ~oOaAiI.vV".contains(c) {
            return done(Action::Simple(c));
        }
        let op = match c {
            'd' => Some(Op::Delete),
            'c' => Some(Op::Change),
            'y' => Some(Op::Yank),
            '>' => Some(Op::Indent),
            '<' => Some(Op::Outdent),
            _ => None,
        };
        if let Some(op) = op {
            let mut j = i + 1;
            let inner_count = read_count(keys, &mut j);
            return match keys.get(j) {
                None => Parsed::Incomplete,
                Some(Key::Char(same)) if *same == c => done(Action::Operate(op, Target::Lines(inner_count))),
                Some(Key::Char(which @ ('i' | 'a'))) => match keys.get(j + 1) {
                    None => Parsed::Incomplete,
                    Some(Key::Char(object)) => done(Action::Operate(op, Target::Object(*which == 'i', *object))),
                    Some(_) => Parsed::Invalid,
                },
                Some(_) => match parse_motion(keys, j) {
                    Ok(motion) => done(Action::Operate(op, Target::Motion(motion, inner_count))),
                    Err(parsed) => parsed,
                },
            };
        }
    }
    match parse_motion(keys, i) {
        Ok(motion) if i + motion_len(keys, i) == keys.len() => done(Action::Move(motion)),
        Ok(_) => Parsed::Invalid,
        Err(parsed) => parsed,
    }
}

fn multiply(a: Option<usize>, b: Option<usize>) -> Option<usize> {
    match (a, b) {
        (None, None) => None,
        (a, b) => Some((a.unwrap_or(1).saturating_mul(b.unwrap_or(1))).min(MAX_COUNT)),
    }
}

// ---------------------------------------------------------------------------------------
// The engine.

struct Exec {
    edit: Option<Edit>,
    cursor: usize,
    mode: Mode,
    undo: usize,
    redo: usize,
    insert_count: usize,
}

impl Exec {
    fn moved(cursor: usize, mode: Mode) -> Self {
        Self { edit: None, cursor, mode, undo: 0, redo: 0, insert_count: 1 }
    }

    fn edited(edit: Edit, cursor: usize, mode: Mode) -> Self {
        Self { edit: Some(edit), cursor, mode, undo: 0, redo: 0, insert_count: 1 }
    }
}

impl Vi {
    pub fn new() -> Self {
        Self {
            mode: Mode::Normal,
            cursor: 0,
            anchor: 0,
            want_col: None,
            pending: Vec::new(),
            shown: None,
            insert: None,
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The status-bar text: the mode and any keys of an unfinished command.
    pub fn status(&self) -> String {
        let mode = match self.mode {
            Mode::Normal => "NORMAL",
            Mode::Insert => "-- INSERT --",
            Mode::Visual => "-- VISUAL --",
            Mode::VisualLine => "-- VISUAL LINE --",
        };
        let pending: String = self
            .pending
            .iter()
            .map(|key| match key {
                Key::Char(c) => *c,
                _ => '?',
            })
            .collect();
        if pending.is_empty() { mode.to_owned() } else { format!("{mode}    {pending}") }
    }

    /// Several cursors exist: vi steps aside and the editor types as usual until Escape.
    pub fn step_aside(&mut self) {
        self.mode = Mode::Insert;
        self.insert = None;
        self.pending.clear();
    }

    /// After the editor undid or redid a change: back to normal mode at the start of the
    /// restored selection. Returns the caret to show.
    pub fn after_history(&mut self, text: &str, selection: Range<usize>) -> Range<usize> {
        self.mode = Mode::Normal;
        self.pending.clear();
        self.want_col = None;
        self.cursor = clamp_normal(text, selection.start);
        let shown = self.cursor..self.cursor;
        self.shown = Some((shown.clone(), false));
        shown
    }

    /// One key. `selection` and `reversed` are the editor's current selection.
    pub fn key(&mut self, shared: &mut Shared, text: &str, selection: Range<usize>, reversed: bool, key: Key, config: &Config) -> Outcome {
        if self.mode == Mode::Insert {
            let caret = if reversed { selection.start } else { selection.end };
            if key == Key::Esc {
                return self.leave_insert(shared, text, caret);
            }
            return Outcome { edit: None, selection, reversed, undo: 0, redo: 0, escape_editor: false };
        }
        self.sync(text, selection, reversed);
        self.pending.push(key);
        let visual = matches!(self.mode, Mode::Visual | Mode::VisualLine);
        let cmd = match parse(&self.pending, visual) {
            Parsed::Incomplete => return self.unchanged(text),
            Parsed::Invalid => {
                self.pending.clear();
                return self.unchanged(text);
            }
            Parsed::Done(cmd) => cmd,
        };
        let keys = std::mem::take(&mut self.pending);
        let escape_editor = key == Key::Esc;
        if cmd.action == Action::Simple('.') && !visual {
            return self.repeat(shared, text, cmd.count, config);
        }
        let exec = if visual { self.exec_visual(shared, text, cmd, config) } else { self.exec_normal(shared, text, cmd, config) };
        let Some(exec) = exec else {
            let mut outcome = self.unchanged(text);
            outcome.escape_editor = escape_editor;
            return outcome;
        };
        let change = (!visual && !shared.replaying && is_change(cmd.action)).then(|| {
            let mut i = 0;
            read_count(&keys, &mut i);
            Change { keys: keys[i..].to_vec(), count: cmd.count, inserted: None }
        });
        let new_text_owned;
        let new_text: &str = match &exec.edit {
            Some(edit) => {
                new_text_owned = apply(text, edit);
                &new_text_owned
            }
            None => text,
        };
        self.cursor = exec.cursor.min(new_text.len());
        self.mode = exec.mode;
        if exec.edit.is_some() {
            self.want_col = None;
        }
        if self.mode == Mode::Insert {
            self.insert = Some(InsertSession { before: new_text.to_owned(), count: exec.insert_count, change });
        } else if let Some(change) = change {
            shared.last_change = Some(change);
        }
        let (selection, reversed) = self.selection(new_text);
        self.shown = Some((selection.clone(), reversed));
        Outcome { edit: exec.edit, selection, reversed, undo: exec.undo, redo: exec.redo, escape_editor }
    }

    /// Takes over the editor's selection if it changed outside vi (a click, a mouse drag).
    fn sync(&mut self, text: &str, selection: Range<usize>, reversed: bool) {
        let selection = selection.start.min(text.len())..selection.end.min(text.len());
        if self.shown.as_ref() == Some(&(selection.clone(), reversed)) && self.cursor <= text.len() && text.is_char_boundary(self.cursor) {
            return;
        }
        self.pending.clear();
        self.want_col = None;
        if selection.is_empty() {
            self.mode = Mode::Normal;
            self.cursor = clamp_normal(text, selection.start);
        } else {
            if self.mode == Mode::Normal {
                self.mode = Mode::Visual;
            }
            let last = prev(text, selection.end);
            if reversed {
                self.cursor = selection.start;
                self.anchor = last;
            } else {
                self.anchor = selection.start;
                self.cursor = last;
            }
        }
    }

    fn unchanged(&mut self, text: &str) -> Outcome {
        let (selection, reversed) = self.selection(text);
        self.shown = Some((selection.clone(), reversed));
        Outcome { edit: None, selection, reversed, undo: 0, redo: 0, escape_editor: false }
    }

    /// The editor selection that shows the vi state.
    fn selection(&self, t: &str) -> (Range<usize>, bool) {
        match self.mode {
            Mode::Normal | Mode::Insert => (self.cursor..self.cursor, false),
            Mode::Visual => {
                let (lo, hi) = (self.anchor.min(self.cursor), self.anchor.max(self.cursor));
                let mut end = next(t, hi.min(t.len())).max(lo);
                if t.as_bytes().get(hi) == Some(&b'\r') && t.as_bytes().get(end) == Some(&b'\n') {
                    // On an empty CRLF line the cursor is on the `\r`: take the whole line
                    // ending (the editor never splits it, and vim selects the line break).
                    end += 1;
                }
                (lo..end, self.cursor < self.anchor)
            }
            Mode::VisualLine => {
                let (lo, hi) = (self.anchor.min(self.cursor), self.anchor.max(self.cursor));
                (line_start(t, lo)..after_line(t, hi), self.cursor < self.anchor)
            }
        }
    }

    fn leave_insert(&mut self, shared: &mut Shared, text: &str, caret: usize) -> Outcome {
        let session = self.insert.take();
        let inserted = session.as_ref().and_then(|session| inserted_text(&session.before, text));
        let mut edit = None;
        let mut caret = caret.min(text.len());
        let mut owned = None;
        if let (Some(session), Some(typed)) = (&session, &inserted)
            && session.count > 1
            && !typed.is_empty()
        {
            let more = typed.repeat(session.count - 1);
            let e = Edit { range: caret..caret, text: more };
            owned = Some(apply(text, &e));
            caret += e.text.len();
            edit = Some(e);
        }
        let new_text = owned.as_deref().unwrap_or(text);
        if let Some(mut change) = session.and_then(|session| session.change)
            && !shared.replaying
        {
            change.inserted = inserted;
            shared.last_change = Some(change);
        }
        let start = line_start(new_text, caret);
        let back = if caret > start { prev(new_text, caret) } else { caret };
        self.cursor = clamp_normal(new_text, back);
        self.mode = Mode::Normal;
        self.want_col = None;
        let selection = self.cursor..self.cursor;
        self.shown = Some((selection.clone(), false));
        Outcome { edit, selection, reversed: false, undo: 0, redo: 0, escape_editor: true }
    }

    fn repeat(&mut self, shared: &mut Shared, text: &str, count: Option<usize>, config: &Config) -> Outcome {
        let Some(change) = shared.last_change.clone() else {
            return self.unchanged(text);
        };
        let mut keys: Vec<Key> = Vec::new();
        if let Some(n) = count.or(change.count) {
            keys.extend(n.to_string().chars().map(Key::Char));
        }
        keys.extend(change.keys.iter().copied());
        let mut sandbox = Vi::new();
        sandbox.cursor = self.cursor;
        sandbox.shown = Some((self.cursor..self.cursor, false));
        let mut current = text.to_owned();
        shared.replaying = true;
        for key in keys {
            let caret = sandbox.cursor..sandbox.cursor;
            let outcome = sandbox.key(shared, &current, caret, false, key, config);
            if let Some(edit) = &outcome.edit {
                current = apply(&current, edit);
            }
            sandbox.shown = Some((sandbox.cursor..sandbox.cursor, false));
        }
        if sandbox.mode == Mode::Insert {
            let mut caret = sandbox.cursor;
            if let Some(typed) = &change.inserted {
                current.insert_str(caret, typed);
                caret += typed.len();
            }
            let outcome = sandbox.leave_insert(shared, &current, caret);
            if let Some(edit) = &outcome.edit {
                current = apply(&current, edit);
            }
        }
        shared.replaying = false;
        self.mode = Mode::Normal;
        self.cursor = clamp_normal(&current, sandbox.cursor);
        self.want_col = None;
        let selection = self.cursor..self.cursor;
        self.shown = Some((selection.clone(), false));
        Outcome { edit: diff_edit(text, &current), selection, reversed: false, undo: 0, redo: 0, escape_editor: false }
    }

    /// Where a motion goes from `from`, and how an operator treats the span. None when the
    /// motion cannot move (vi would beep).
    fn motion(&mut self, shared: &mut Shared, t: &str, from: usize, motion: Motion, count: Option<usize>, for_operator: bool) -> Option<(usize, Kind)> {
        let n = count.unwrap_or(1).max(1);
        let start = line_start(t, from);
        let end = line_end(t, from);
        let result = match motion {
            Motion::Left => {
                if from <= start {
                    return None;
                }
                let mut p = from;
                for _ in 0..n {
                    if p <= start {
                        break;
                    }
                    p = prev(t, p);
                }
                (p, Kind::Exclusive)
            }
            Motion::Right => {
                let limit = if for_operator { end } else { clamp_normal(t, end) };
                if from >= limit {
                    return None;
                }
                let mut p = from;
                for _ in 0..n {
                    if p >= limit {
                        break;
                    }
                    p = next(t, p);
                }
                (p.min(limit), Kind::Exclusive)
            }
            Motion::Up | Motion::Down => {
                let line = line_index(t, from);
                let target = if motion == Motion::Down { (line + n).min(last_line(t)) } else { line.saturating_sub(n) };
                if target == line {
                    return None;
                }
                let col = *self.want_col.get_or_insert_with(|| column(t, from));
                (at_column(t, nth_line_start(t, target), col), Kind::Linewise)
            }
            Motion::WordFwd(big) => {
                let mut p = from;
                for _ in 0..n {
                    if p >= t.len() {
                        break;
                    }
                    p = word_fwd(t, p, big);
                }
                if p == from {
                    return None;
                }
                (p, Kind::Exclusive)
            }
            Motion::WordBack(big) => {
                let mut p = from;
                for _ in 0..n {
                    if p == 0 {
                        break;
                    }
                    p = word_back(t, p, big);
                }
                if p == from {
                    return None;
                }
                (p, Kind::Exclusive)
            }
            Motion::WordEnd(big) => {
                let mut p = from;
                for _ in 0..n {
                    match word_end(t, p, big, false) {
                        Some(q) => p = q,
                        None => break,
                    }
                }
                if p == from {
                    return None;
                }
                (p, Kind::Inclusive)
            }
            Motion::LineStart => (start, Kind::Exclusive),
            Motion::FirstNonBlank => (first_non_blank(t, from), Kind::Exclusive),
            Motion::LineEnd => {
                self.want_col = Some(usize::MAX);
                let line = (line_index(t, from) + n - 1).min(last_line(t));
                let line_end = line_end(t, nth_line_start(t, line));
                if for_operator {
                    (line_end, Kind::Exclusive)
                } else {
                    (clamp_normal(t, line_end), Kind::Inclusive)
                }
            }
            Motion::FileStart | Motion::FileEnd => {
                let last = last_line(t);
                let line = match count {
                    Some(n) => (n.max(1) - 1).min(last),
                    None if motion == Motion::FileStart => 0,
                    None => last,
                };
                (first_non_blank(t, nth_line_start(t, line)), Kind::Linewise)
            }
            Motion::Find(kind, target) => {
                shared.last_find = Some((kind, target));
                (find_in_line(t, from, kind, target, n, false)?, if kind == 'f' || kind == 't' { Kind::Inclusive } else { Kind::Exclusive })
            }
            Motion::RepeatFind(reverse) => {
                let (kind, target) = shared.last_find?;
                let kind = if reverse {
                    match kind {
                        'f' => 'F',
                        'F' => 'f',
                        't' => 'T',
                        _ => 't',
                    }
                } else {
                    kind
                };
                (find_in_line(t, from, kind, target, n, true)?, if kind == 'f' || kind == 't' { Kind::Inclusive } else { Kind::Exclusive })
            }
            Motion::Match => match count {
                Some(percent) => {
                    let lines = last_line(t) + 1;
                    let line = ((percent.min(100) * lines).div_ceil(100)).max(1) - 1;
                    (first_non_blank(t, nth_line_start(t, line)), Kind::Linewise)
                }
                None => (matching_bracket(t, from)?, Kind::Inclusive),
            },
            Motion::NextLine | Motion::PrevLine => {
                let line = line_index(t, from);
                let target = if motion == Motion::NextLine { (line + n).min(last_line(t)) } else { line.saturating_sub(n) };
                if target == line {
                    return None;
                }
                (first_non_blank(t, nth_line_start(t, target)), Kind::Linewise)
            }
            Motion::ParaFwd | Motion::ParaBack => {
                let last = last_line(t);
                let mut line = line_index(t, from);
                let blank = |line: usize| line_is_empty(t, nth_line_start(t, line));
                let mut position = from;
                for _ in 0..n {
                    if motion == Motion::ParaFwd {
                        while line < last && blank(line) {
                            line += 1;
                        }
                        while line < last && !blank(line) {
                            line += 1;
                        }
                        position = if blank(line) { nth_line_start(t, line) } else { t.len() };
                    } else {
                        while line > 0 && blank(line) {
                            line -= 1;
                        }
                        while line > 0 && !blank(line) {
                            line -= 1;
                        }
                        position = nth_line_start(t, line);
                    }
                }
                if position == from {
                    return None;
                }
                (position, Kind::Exclusive)
            }
            Motion::SearchWord(forward) => {
                let word = word_for_search(t, from)?;
                shared.last_search = Some((word.clone(), forward));
                (search_word(t, from, &word, forward, n)?, Kind::Exclusive)
            }
            Motion::SearchNext(same) => {
                let (word, forward) = shared.last_search.clone()?;
                (search_word(t, from, &word, forward == same, n)?, Kind::Exclusive)
            }
        };
        if !matches!(motion, Motion::Up | Motion::Down | Motion::LineEnd) {
            self.want_col = None;
        }
        Some(result)
    }

    fn exec_normal(&mut self, shared: &mut Shared, t: &str, cmd: Cmd, config: &Config) -> Option<Exec> {
        let cursor = self.cursor;
        let n = cmd.count.unwrap_or(1).max(1);
        match cmd.action {
            Action::Esc => Some(Exec::moved(cursor, Mode::Normal)),
            Action::Redo => Some(Exec { redo: n, ..Exec::moved(cursor, Mode::Normal) }),
            Action::Move(motion) => {
                let (target, _) = self.motion(shared, t, cursor, motion, cmd.count, false)?;
                Some(Exec::moved(clamp_normal(t, target), Mode::Normal))
            }
            Action::Operate(op, target) => self.operate(shared, t, op, target, cmd.count, config),
            Action::Object(..) => None,
            Action::Replace(c) => {
                let end = line_end(t, cursor);
                let chars: Vec<(usize, char)> = t[cursor..end].char_indices().take(n).collect();
                if chars.len() < n {
                    return None;
                }
                let stop = cursor + chars.last().map_or(0, |(i, c)| i + c.len_utf8());
                if c == '\n' {
                    let edit = Edit { range: cursor..stop, text: config.newline.to_owned() };
                    return Some(Exec::edited(edit, cursor + config.newline.len(), Mode::Normal));
                }
                let text: String = std::iter::repeat_n(c, n).collect();
                let last = cursor + text.len() - c.len_utf8();
                Some(Exec::edited(Edit { range: cursor..stop, text }, last, Mode::Normal))
            }
            Action::Simple(c) => self.simple(shared, t, c, cmd.count, config),
        }
    }

    fn simple(&mut self, shared: &mut Shared, t: &str, c: char, count: Option<usize>, config: &Config) -> Option<Exec> {
        let cursor = self.cursor;
        let n = count.unwrap_or(1).max(1);
        let start = line_start(t, cursor);
        let end = line_end(t, cursor);
        let motion = |m| Target::Motion(m, None);
        match c {
            'x' => self.operate(shared, t, Op::Delete, motion(Motion::Right), count, config),
            'X' => self.operate(shared, t, Op::Delete, motion(Motion::Left), count, config),
            'D' => self.operate(shared, t, Op::Delete, motion(Motion::LineEnd), count, config),
            'C' => self.operate(shared, t, Op::Change, motion(Motion::LineEnd), count, config),
            's' => {
                if start == end {
                    return Some(Exec::moved(cursor, Mode::Insert));
                }
                self.operate(shared, t, Op::Change, motion(Motion::Right), count, config)
            }
            'S' => self.operate(shared, t, Op::Change, Target::Lines(None), count, config),
            'Y' => self.operate(shared, t, Op::Yank, Target::Lines(None), count, config),
            'u' => Some(Exec { undo: n, ..Exec::moved(cursor, Mode::Normal) }),
            'i' => Some(Exec { insert_count: n, ..Exec::moved(cursor, Mode::Insert) }),
            'a' => {
                let at = if start == end { cursor } else { next(t, cursor) };
                Some(Exec { insert_count: n, ..Exec::moved(at, Mode::Insert) })
            }
            'A' => Some(Exec { insert_count: n, ..Exec::moved(end, Mode::Insert) }),
            'I' => {
                let at = t[start..end].char_indices().find(|(_, c)| !is_blank(*c)).map_or(end, |(i, _)| start + i);
                Some(Exec { insert_count: n, ..Exec::moved(at, Mode::Insert) })
            }
            'o' | 'O' => {
                let indent: String = t[start..end].chars().take_while(|c| is_blank(*c)).collect();
                if c == 'o' {
                    let text = format!("{}{indent}", config.newline);
                    let at = end + text.len();
                    Some(Exec::edited(Edit { range: end..end, text }, at, Mode::Insert))
                } else {
                    let text = format!("{indent}{}", config.newline);
                    Some(Exec::edited(Edit { range: start..start, text }, start + indent.len(), Mode::Insert))
                }
            }
            'v' | 'V' => {
                self.anchor = cursor;
                Some(Exec::moved(cursor, if c == 'v' { Mode::Visual } else { Mode::VisualLine }))
            }
            'p' | 'P' => put(t, cursor, &shared.register, c == 'p', n, config),
            'J' => join(t, line_index(t, cursor), n.max(2), config),
            '~' => {
                let chars: Vec<(usize, char)> = t[cursor..end].char_indices().take(n).collect();
                let (i, ch) = *chars.last()?;
                let stop = cursor + i + ch.len_utf8();
                let text = toggle_case(&t[cursor..stop]);
                let after = cursor + text.len();
                let edit = Edit { range: cursor..stop, text };
                let new_text = apply(t, &edit);
                Some(Exec::edited(edit, clamp_normal(&new_text, after), Mode::Normal))
            }
            _ => None,
        }
    }

    /// The span an operator covers, as (range, linewise), from `cursor`.
    fn operator_span(&mut self, shared: &mut Shared, t: &str, op: Op, target: Target, count: Option<usize>) -> Option<(Range<usize>, bool, usize)> {
        let cursor = self.cursor;
        match target {
            Target::Lines(inner) => {
                let n = multiply(count, inner).unwrap_or(1).max(1);
                let first = line_index(t, cursor);
                let last = (first + n - 1).min(last_line(t));
                let start = nth_line_start(t, first);
                Some((start..after_line(t, nth_line_start(t, last)), true, cursor))
            }
            Target::Object(inner, object) => {
                let range = text_object(t, cursor, inner, object)?;
                Some((range.clone(), false, range.start))
            }
            Target::Motion(motion, inner) => {
                let total = multiply(count, inner);
                let on_blank = char_at(t, cursor).is_none_or(char::is_whitespace);
                if op == Op::Change && !on_blank && let Motion::WordFwd(big) = motion {
                    // `cw` changes to the end of the word, like `ce`, but stays on a word's
                    // last character.
                    let mut p = word_end(t, cursor, big, true)?;
                    for _ in 1..total.unwrap_or(1).max(1) {
                        match word_end(t, p, big, false) {
                            Some(q) => p = q,
                            None => break,
                        }
                    }
                    return Some((cursor..next(t, p), false, cursor));
                }
                let (target, kind) = self.motion(shared, t, cursor, motion, total, true)?;
                let (lo, hi) = (cursor.min(target), cursor.max(target));
                match kind {
                    Kind::Linewise => {
                        let start = line_start(t, lo);
                        Some((start..after_line(t, hi), true, target))
                    }
                    Kind::Inclusive => Some((lo..next(t, hi), false, target)),
                    Kind::Exclusive => {
                        let mut hi = hi;
                        if matches!(motion, Motion::WordFwd(_)) && target > cursor && line_index(t, target) > line_index(t, cursor) {
                            // `dw` on the last word of a line stops at the line's end.
                            let adjusted = line_end(t, prev(t, line_start(t, target)));
                            if adjusted > cursor {
                                hi = adjusted;
                            }
                        }
                        Some((lo..hi, false, target))
                    }
                }
            }
        }
    }

    fn operate(&mut self, shared: &mut Shared, t: &str, op: Op, target: Target, count: Option<usize>, config: &Config) -> Option<Exec> {
        let (range, linewise, motion_target) = self.operator_span(shared, t, op, target, count)?;
        if linewise {
            let first = line_index(t, range.start);
            let last = line_index(t, prev(t, range.end).max(range.start));
            let last = if range.end > range.start && t.as_bytes()[range.end - 1] == b'\n' {
                line_index(t, range.end - 1)
            } else {
                last
            };
            let shift = match op {
                Op::Indent | Op::Outdent => 1,
                _ => 0,
            };
            if shift > 0 {
                return shift_lines(t, first, last, op == Op::Indent, 1, config);
            }
            return self.lines_op(shared, t, op, first, last, motion_target, config);
        }
        let text = t[range.clone()].to_owned();
        match op {
            Op::Yank => {
                shared.register = Register { text, linewise: false };
                Some(Exec::moved(clamp_normal(t, range.start), Mode::Normal))
            }
            Op::Delete => {
                if range.is_empty() {
                    return None;
                }
                shared.register = Register { text, linewise: false };
                let edit = Edit { range: range.clone(), text: String::new() };
                let new_text = apply(t, &edit);
                Some(Exec::edited(edit, clamp_normal(&new_text, range.start), Mode::Normal))
            }
            Op::Change => {
                if !range.is_empty() {
                    shared.register = Register { text, linewise: false };
                }
                Some(Exec::edited(Edit { range: range.clone(), text: String::new() }, range.start, Mode::Insert))
            }
            Op::Indent | Op::Outdent => {
                let first = line_index(t, range.start);
                let last = line_index(t, range.end.max(range.start));
                shift_lines(t, first, last, op == Op::Indent, 1, config)
            }
        }
    }

    /// d, c or y on whole lines `first..=last`.
    fn lines_op(&mut self, shared: &mut Shared, t: &str, op: Op, first: usize, last: usize, motion_target: usize, config: &Config) -> Option<Exec> {
        let start = nth_line_start(t, first);
        let last_start = nth_line_start(t, last);
        let end = after_line(t, last_start);
        let mut text = t[start..end].to_owned();
        if !text.ends_with('\n') {
            text.push_str(config.newline);
        }
        shared.register = Register { text, linewise: true };
        match op {
            Op::Yank => {
                let cursor = if motion_target < self.cursor { clamp_normal(t, motion_target) } else { self.cursor };
                Some(Exec::moved(cursor, Mode::Normal))
            }
            Op::Change => {
                let indent: String = t[start..line_end(t, start)].chars().take_while(|c| is_blank(*c)).collect();
                let stop = line_end(t, last_start);
                let at = start + indent.len();
                Some(Exec::edited(Edit { range: start..stop, text: indent }, at, Mode::Insert))
            }
            _ => {
                // The last line has no line break after it: take the one before it instead.
                let range = if end == t.len() && !t[start..end].ends_with('\n') && start > 0 {
                    let mut from = start - 1;
                    if from > 0 && t.as_bytes()[from - 1] == b'\r' {
                        from -= 1;
                    }
                    from..end
                } else {
                    start..end
                };
                let edit = Edit { range: range.clone(), text: String::new() };
                let new_text = apply(t, &edit);
                let at = range.start.min(new_text.len());
                let cursor = first_non_blank(&new_text, line_start(&new_text, at));
                Some(Exec::edited(edit, cursor, Mode::Normal))
            }
        }
    }

    fn exec_visual(&mut self, shared: &mut Shared, t: &str, cmd: Cmd, config: &Config) -> Option<Exec> {
        let n = cmd.count.unwrap_or(1).max(1);
        let (lo, hi) = (self.anchor.min(self.cursor), self.anchor.max(self.cursor));
        let first = line_index(t, lo);
        let last = line_index(t, hi);
        let line_mode = self.mode == Mode::VisualLine;
        let span = self.selection(t).0;
        let mode = self.mode;
        match cmd.action {
            Action::Esc => Some(Exec::moved(clamp_normal(t, self.cursor), Mode::Normal)),
            Action::Redo => None,
            Action::Move(motion) => {
                let (target, _) = self.motion(shared, t, self.cursor, motion, cmd.count, false)?;
                Some(Exec::moved(clamp_normal(t, target), mode))
            }
            Action::Object(inner, object) => {
                let range = text_object(t, self.cursor, inner, object)?;
                if range.is_empty() {
                    return None;
                }
                self.anchor = range.start;
                Some(Exec::moved(prev(t, range.end), Mode::Visual))
            }
            Action::Operate(..) => None,
            Action::Replace(c) => {
                let replaced: String = t[span.clone()].chars().map(|ch| if ch == '\n' || ch == '\r' { ch } else { c }).collect();
                Some(Exec::edited(Edit { range: span.clone(), text: replaced }, clamp_normal(t, span.start), Mode::Normal))
            }
            Action::Simple(c) => match c {
                'o' => {
                    std::mem::swap(&mut self.anchor, &mut self.cursor);
                    Some(Exec::moved(self.cursor, mode))
                }
                'v' => Some(Exec::moved(self.cursor, if mode == Mode::Visual { Mode::Normal } else { Mode::Visual })),
                'V' => Some(Exec::moved(self.cursor, if mode == Mode::VisualLine { Mode::Normal } else { Mode::VisualLine })),
                'd' | 'x' | 'c' | 's' | 'y' if !line_mode => {
                    let op = match c {
                        'y' => Op::Yank,
                        'c' | 's' => Op::Change,
                        _ => Op::Delete,
                    };
                    let text = t[span.clone()].to_owned();
                    shared.register = Register { text, linewise: false };
                    match op {
                        Op::Yank => Some(Exec::moved(clamp_normal(t, span.start), Mode::Normal)),
                        Op::Change => Some(Exec::edited(Edit { range: span.clone(), text: String::new() }, span.start, Mode::Insert)),
                        _ => {
                            let edit = Edit { range: span.clone(), text: String::new() };
                            let new_text = apply(t, &edit);
                            Some(Exec::edited(edit, clamp_normal(&new_text, span.start), Mode::Normal))
                        }
                    }
                }
                'd' | 'x' | 'X' | 'D' => {
                    self.cursor = lo;
                    self.lines_op(shared, t, Op::Delete, first, last, lo, config)
                }
                'y' | 'Y' => {
                    self.cursor = lo;
                    self.lines_op(shared, t, Op::Yank, first, last, lo, config)?;
                    Some(Exec::moved(clamp_normal(t, lo), Mode::Normal))
                }
                'c' | 's' | 'C' | 'S' => {
                    self.cursor = lo;
                    self.lines_op(shared, t, Op::Change, first, last, lo, config)
                }
                '>' | '<' => shift_lines(t, first, last, c == '>', n, config),
                '~' | 'u' | 'U' => {
                    let source = &t[span.clone()];
                    let text = match c {
                        '~' => toggle_case(source),
                        'u' => source.to_lowercase(),
                        _ => source.to_uppercase(),
                    };
                    let edit = Edit { range: span.clone(), text };
                    let new_text = apply(t, &edit);
                    Some(Exec::edited(edit, clamp_normal(&new_text, span.start), Mode::Normal))
                }
                'J' => join(t, first, (last - first + 1).max(2), config),
                'p' | 'P' => {
                    let register = shared.register.clone();
                    let mut text = register.text.clone();
                    if register.linewise && !line_mode {
                        // Lines put over part of a line go on lines of their own.
                        text = format!("{}{}", config.newline, text);
                    } else if !register.linewise && line_mode {
                        text.push_str(config.newline);
                    }
                    if line_mode && !t[span.clone()].ends_with('\n') {
                        // The last line has no line break; neither does what replaces it.
                        let cut = if text.ends_with("\r\n") { 2 } else { usize::from(text.ends_with('\n')) };
                        text.truncate(text.len() - cut);
                    }
                    if c == 'p' {
                        shared.register = Register { text: t[span.clone()].to_owned(), linewise: line_mode };
                    }
                    let edit = Edit { range: span.clone(), text };
                    let new_text = apply(t, &edit);
                    Some(Exec::edited(edit, clamp_normal(&new_text, span.start), Mode::Normal))
                }
                _ => None,
            },
        }
    }
}

fn is_change(action: Action) -> bool {
    match action {
        Action::Operate(op, _) => op != Op::Yank,
        Action::Replace(_) => true,
        Action::Simple(c) => "xXDCsSpPJ~oOaAiI".contains(c),
        _ => false,
    }
}

fn find_in_line(t: &str, from: usize, kind: char, target: char, n: usize, repeat: bool) -> Option<usize> {
    let start = line_start(t, from);
    let end = line_end(t, from);
    if kind == 'f' || kind == 't' {
        let mut search_from = next(t, from);
        if repeat && kind == 't' {
            search_from = next(t, search_from.min(end));
        }
        let search_from = search_from.min(end);
        let found = t[search_from..end].char_indices().filter(|(_, c)| *c == target).nth(n - 1)?;
        let position = search_from + found.0;
        Some(if kind == 't' { prev(t, position) } else { position })
    } else {
        let mut search_to = from;
        if repeat && kind == 'T' && search_to > start {
            search_to = prev(t, search_to);
        }
        let found = t[start..search_to].char_indices().rev().filter(|(_, c)| *c == target).nth(n - 1)?;
        let position = start + found.0;
        Some(if kind == 'T' { next(t, position) } else { position })
    }
}

/// The keyword under or after the cursor on its line, for `*` and `#`.
fn word_for_search(t: &str, from: usize) -> Option<String> {
    let end = line_end(t, from);
    let start = line_start(t, from);
    let at = t[from..end].char_indices().find(|(_, c)| is_keyword(*c)).map(|(i, _)| from + i)?;
    let mut a = at;
    while a > start && is_keyword(char_at(t, prev(t, a))?) {
        a = prev(t, a);
    }
    let mut b = at;
    while b < end && is_keyword(char_at(t, b)?) {
        b = next(t, b);
    }
    Some(t[a..b].to_owned())
}

/// The n-th whole-word occurrence of `word` after (or before) `from`, wrapping around.
fn search_word(t: &str, from: usize, word: &str, forward: bool, n: usize) -> Option<usize> {
    let whole = |at: usize| {
        let before = t[..at].chars().next_back().is_none_or(|c| !is_keyword(c));
        let after = t[at + word.len()..].chars().next().is_none_or(|c| !is_keyword(c));
        before && after
    };
    let hits: Vec<usize> = t.match_indices(word).map(|(i, _)| i).filter(|i| whole(*i)).collect();
    if hits.is_empty() {
        return None;
    }
    let mut position = from;
    for _ in 0..n.min(hits.len() + 1) {
        position = if forward {
            *hits.iter().find(|i| **i > position).unwrap_or(&hits[0])
        } else {
            *hits.iter().rev().find(|i| **i < position).unwrap_or(hits.last()?)
        };
    }
    Some(position)
}

fn put(t: &str, cursor: usize, register: &Register, after: bool, n: usize, config: &Config) -> Option<Exec> {
    if register.text.is_empty() {
        return None;
    }
    let n = n.min(10_000);
    if register.linewise {
        let mut lines = register.text.repeat(n);
        let at = if after { after_line(t, cursor) } else { line_start(t, cursor) };
        let (at, prefix) = if after && at == t.len() && !t.ends_with('\n') {
            // Below the last line, which has no line break: add one first.
            lines.truncate(lines.len() - if lines.ends_with("\r\n") { 2 } else { 1 });
            (at, config.newline)
        } else {
            (at, "")
        };
        let text = format!("{prefix}{lines}");
        let first_line = at + prefix.len();
        let edit = Edit { range: at..at, text };
        let new_text = apply(t, &edit);
        return Some(Exec::edited(edit, first_non_blank(&new_text, first_line), Mode::Normal));
    }
    let text = register.text.repeat(n);
    let empty_line = line_is_empty(t, cursor);
    let at = if after && !empty_line && cursor < t.len() { next(t, cursor) } else { cursor };
    let cursor = if text.contains('\n') { at } else { at + text.len() - text.chars().next_back().map_or(0, char::len_utf8) };
    Some(Exec::edited(Edit { range: at..at, text }, cursor, Mode::Normal))
}

/// `J`: joins `lines` lines starting at line `first` into one.
fn join(t: &str, first: usize, lines: usize, config: &Config) -> Option<Exec> {
    let last = last_line(t);
    if first >= last {
        return None;
    }
    let final_line = (first + lines - 1).min(last);
    let start = nth_line_start(t, first);
    let range_start = line_end(t, start);
    let range_end = line_end(t, nth_line_start(t, final_line));
    let mut joined = t[start..range_start].to_owned();
    let mut cursor_in_joined = 0;
    for line in first + 1..=final_line {
        let line_start = nth_line_start(t, line);
        let content = t[line_start..line_end(t, line_start)].trim_start_matches(is_blank);
        let needs_space = !joined.is_empty() && !joined.ends_with(is_blank) && !content.is_empty() && !content.starts_with(')');
        cursor_in_joined = joined.len();
        if needs_space {
            joined.push(' ');
        }
        joined.push_str(content);
    }
    let _ = config;
    let text = joined[range_start - start..].to_owned();
    let edit = Edit { range: range_start..range_end, text };
    let new_text = apply(t, &edit);
    Some(Exec::edited(edit, clamp_normal(&new_text, start + cursor_in_joined), Mode::Normal))
}

/// `>` and `<` on lines `first..=last`, `times` levels.
fn shift_lines(t: &str, first: usize, last: usize, indent: bool, times: usize, config: &Config) -> Option<Exec> {
    let start = nth_line_start(t, first);
    let stop = line_end(t, nth_line_start(t, last));
    let block = &t[start..stop];
    let times = times.min(100);
    let shifted: Vec<String> = block
        .split('\n')
        .map(|line| {
            let content = line.trim_end_matches('\r');
            if indent {
                if content.is_empty() { line.to_owned() } else { format!("{}{line}", config.indent.repeat(times)) }
            } else {
                let mut rest = line;
                for _ in 0..times {
                    if let Some(after) = rest.strip_prefix('\t') {
                        rest = after;
                    } else {
                        let spaces = rest.bytes().take(config.tab_size.max(1)).take_while(|b| *b == b' ').count();
                        rest = &rest[spaces..];
                    }
                }
                rest.to_owned()
            }
        })
        .collect();
    let text = shifted.join("\n");
    if text == block {
        return Some(Exec::moved(first_non_blank(t, start), Mode::Normal));
    }
    let edit = Edit { range: start..stop, text };
    let new_text = apply(t, &edit);
    Some(Exec::edited(edit, first_non_blank(&new_text, start), Mode::Normal))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parses `<esc>`, `<cr>`, `<bs>`, `<del>`, `<c-r>`, `<left>`... and plain characters.
    fn keys(spec: &str) -> Vec<Key> {
        let mut out = Vec::new();
        let mut rest = spec;
        while let Some(c) = rest.chars().next() {
            if c == '<'
                && let Some(close) = rest.find('>')
                && close > 1
            {
                let name = &rest[1..close];
                let key = match name {
                    "esc" => Some(Key::Esc),
                    "cr" => Some(Key::Enter),
                    "bs" => Some(Key::Backspace),
                    "del" => Some(Key::Delete),
                    "tab" => Some(Key::Tab),
                    "c-r" => Some(Key::CtrlR),
                    "left" => Some(Key::Left),
                    "right" => Some(Key::Right),
                    "up" => Some(Key::Up),
                    "down" => Some(Key::Down),
                    "home" => Some(Key::Home),
                    "end" => Some(Key::End),
                    _ => None,
                };
                if let Some(key) = key {
                    out.push(key);
                    rest = &rest[close + 1..];
                    continue;
                }
            }
            out.push(Key::Char(c));
            rest = &rest[c.len_utf8()..];
        }
        out
    }

    /// An editor stand-in: the text, the selection, and what typing in insert mode does.
    struct Sim {
        text: String,
        selection: Range<usize>,
        reversed: bool,
        vi: Vi,
        shared: Shared,
        config: Config,
        undo: usize,
        redo: usize,
    }

    impl Sim {
        /// `|` marks the cursor.
        fn new(marked: &str) -> Self {
            let at = marked.find('|').expect("cursor mark");
            let text = marked.replacen('|', "", 1);
            Self {
                text,
                selection: at..at,
                reversed: false,
                vi: Vi::new(),
                shared: Shared::default(),
                config: Config::default(),
                undo: 0,
                redo: 0,
            }
        }

        /// Sends keys; in insert mode, characters are typed into the text like the editor
        /// would, and `<esc>` goes to vi.
        fn keys(&mut self, spec: &str) -> &mut Self {
            for key in keys(spec) {
                if self.vi.mode() == Mode::Insert && key != Key::Esc {
                    match key {
                        Key::Char(c) => {
                            let at = self.selection.end;
                            self.text.insert(at, c);
                            let after = at + c.len_utf8();
                            self.selection = after..after;
                        }
                        Key::Enter => {
                            let at = self.selection.end;
                            self.text.insert(at, '\n');
                            self.selection = at + 1..at + 1;
                        }
                        Key::Backspace => {
                            let at = self.selection.end;
                            let before = prev(&self.text, at);
                            self.text.replace_range(before..at, "");
                            self.selection = before..before;
                        }
                        _ => {}
                    }
                    continue;
                }
                let outcome = self.vi.key(&mut self.shared, &self.text, self.selection.clone(), self.reversed, key, &self.config);
                // The editor refuses offsets between `\r` and `\n` (it moves them back), so
                // vi must never hand it one.
                let splits_crlf = |t: &str, p: usize| p > 0 && t.as_bytes().get(p - 1) == Some(&b'\r') && t.as_bytes().get(p) == Some(&b'\n');
                if let Some(edit) = &outcome.edit {
                    assert!(edit.range.end <= self.text.len() && edit.range.start <= edit.range.end, "bad edit {edit:?}");
                    assert!(!splits_crlf(&self.text, edit.range.start) && !splits_crlf(&self.text, edit.range.end), "edit {edit:?} splits a CRLF");
                    self.text = apply(&self.text, edit);
                }
                assert!(outcome.selection.end <= self.text.len(), "selection {:?} past {}", outcome.selection, self.text.len());
                assert!(self.text.is_char_boundary(outcome.selection.start) && self.text.is_char_boundary(outcome.selection.end));
                assert!(
                    !splits_crlf(&self.text, outcome.selection.start) && !splits_crlf(&self.text, outcome.selection.end),
                    "selection {:?} splits a CRLF in {:?}",
                    outcome.selection,
                    self.text
                );
                self.selection = outcome.selection;
                self.reversed = outcome.reversed;
                self.undo += outcome.undo;
                self.redo += outcome.redo;
            }
            self
        }

        /// The text with `|` at the cursor (the caret end of the selection in visual mode).
        fn shown(&self) -> String {
            let mut text = self.text.clone();
            let at = match self.vi.mode() {
                Mode::Visual | Mode::VisualLine => self.vi.cursor,
                _ => self.selection.start,
            };
            text.insert(at, '|');
            text
        }

        fn mode(&self) -> Mode {
            self.vi.mode()
        }
    }

    fn run(marked: &str, spec: &str) -> String {
        Sim::new(marked).keys(spec).shown()
    }

    // --- key mapping ---

    #[core::prelude::v1::test]
    fn keystrokes_map_to_vi_keys() {
        assert_eq!(key_from("a", Some("a"), false, false, false, false), Some(Key::Char('a')));
        assert_eq!(key_from("a", Some("A"), false, false, false, true), Some(Key::Char('A')));
        assert_eq!(key_from("4", Some("$"), false, false, false, true), Some(Key::Char('$')));
        assert_eq!(key_from("escape", None, false, false, false, false), Some(Key::Esc));
        assert_eq!(key_from("[", None, true, false, false, false), Some(Key::Esc));
        assert_eq!(key_from("r", None, true, false, false, false), Some(Key::CtrlR));
        assert_eq!(key_from("g", None, true, false, false, false), None, "ctrl-g goes to the app");
        assert_eq!(key_from("s", None, false, false, true, false), None, "cmd chords go to the app");
        assert_eq!(key_from("f", Some("ƒ"), false, true, false, false), None, "alt chords go to the app");
        assert_eq!(key_from("space", Some(" "), false, false, false, false), Some(Key::Char(' ')));
        assert_eq!(key_from("enter", Some("\n"), false, false, false, false), Some(Key::Enter));
        assert_eq!(key_from("tab", Some("\t"), false, false, false, false), Some(Key::Tab));
        assert_eq!(key_from("f4", None, false, false, false, false), None);
        assert_eq!(key_from("pageup", None, false, false, false, false), None);
        // A non-ASCII input source: the ASCII key is in `key`.
        assert_eq!(key_from("1", Some("ㄅ"), false, false, false, false), Some(Key::Char('1')));
        assert_eq!(key_from("j", Some("ㄨ"), false, false, false, false), Some(Key::Char('j')));
        assert_eq!(key_from("a", Some("ㄇ"), false, false, false, true), Some(Key::Char('A')));
    }

    // --- motions ---

    #[core::prelude::v1::test]
    fn h_and_l_stay_on_the_line() {
        assert_eq!(run("ab|c\nde", "l"), "ab|c\nde", "l at the last character does not move");
        assert_eq!(run("a|bc\nde", "5l"), "ab|c\nde", "a big count stops at the last character");
        assert_eq!(run("ab\n|cd", "h"), "ab\n|cd", "h at the line start does not move");
        assert_eq!(run("abc|d", "2h"), "a|bcd");
        assert_eq!(run("|", "hjkl"), "|", "empty buffer");
        assert_eq!(run("a|b", "<left><right><right>"), "a|b");
    }

    #[core::prelude::v1::test]
    fn j_and_k_keep_the_column() {
        assert_eq!(run("ab|cd\nx\nabcd", "jj"), "abcd\nx\nab|cd", "column 2 comes back after a short line");
        assert_eq!(run("abcd\nx\nab|cd", "kk"), "ab|cd\nx\nabcd");
        assert_eq!(run("a|b\ncd", "k"), "a|b\ncd", "k on the first line does not move");
        assert_eq!(run("a|b\ncd\nef", "9j"), "ab\ncd\ne|f", "a count stops at the last line");
        assert_eq!(run("ab|c\n\nabc", "j"), "abc\n|\nabc", "an empty line");
        assert_eq!(run("a|bc\nxyzw\nq", "$jj"), "abc\nxyzw\n|q", "$ sticks to the line end");
        assert_eq!(run("a|bc\nxyzw", "$j"), "abc\nxyz|w");
    }

    #[core::prelude::v1::test]
    fn word_motions() {
        assert_eq!(run("|foo bar.baz", "w"), "foo |bar.baz");
        assert_eq!(run("|foo bar.baz", "ww"), "foo bar|.baz");
        assert_eq!(run("|foo bar.baz", "W"), "foo |bar.baz");
        assert_eq!(run("|foo bar.baz qux", "WW"), "foo bar.baz |qux");
        assert_eq!(run("foo bar.ba|z", "b"), "foo bar.|baz");
        assert_eq!(run("foo bar.ba|z", "B"), "foo |bar.baz");
        assert_eq!(run("|foo bar", "e"), "fo|o bar");
        assert_eq!(run("fo|o bar", "e"), "foo ba|r");
        assert_eq!(run("|a.b c", "E"), "a.|b c");
        assert_eq!(run("foo\n\n|bar", "b"), "foo\n|\nbar", "an empty line is a word");
        assert_eq!(run("|foo\n\nbar", "w"), "foo\n|\nbar");
        assert_eq!(run("foo b|ar", "w"), "foo ba|r", "w at the last word goes to the end");
        assert_eq!(run("|foo", "b"), "|foo", "b at the start does not move");
        assert_eq!(run("|one two three four", "3w"), "one two three |four");
        assert_eq!(run("|中文 字", "w"), "中文 |字", "multi-byte words");
        assert_eq!(run("中文 |字", "b"), "|中文 字");
    }

    #[core::prelude::v1::test]
    fn line_motions() {
        assert_eq!(run("  ab|c", "0"), "|  abc");
        assert_eq!(run("|  abc", "^"), "  |abc");
        assert_eq!(run("|abc\ndef", "$"), "ab|c\ndef");
        assert_eq!(run("|abc\ndef", "2$"), "abc\nde|f");
        assert_eq!(run("|ab\r\ncd\r\n", "$"), "a|b\r\ncd\r\n", "CRLF: the cursor stays before the \\r");
        assert_eq!(run("a\n  b\nc|", "gg"), "|a\n  b\nc");
        assert_eq!(run("|a\n  b\nc", "G"), "a\n  b\n|c");
        assert_eq!(run("|a\n  b\nc", "2G"), "a\n  |b\nc");
        assert_eq!(run("|a\n  b\nc", "99G"), "a\n  b\n|c");
        assert_eq!(run("a\nb\n|c", "2gg"), "a\n|b\nc");
        assert_eq!(run("|a\n  b", "<cr>"), "a\n  |b");
        assert_eq!(run("  a\n|b", "-"), "  |a\nb");
        assert_eq!(run("1\n2\n3\n4\n5\n6\n7\n8\n9\n|10", "50%"), "1\n2\n3\n4\n|5\n6\n7\n8\n9\n10");
    }

    #[core::prelude::v1::test]
    fn find_motions() {
        assert_eq!(run("|a,b,c,d", "f,"), "a|,b,c,d");
        assert_eq!(run("|a,b,c,d", "2f,"), "a,b|,c,d");
        assert_eq!(run("|a,b,c,d", "t,"), "|a,b,c,d", "t to the next character does not move");
        assert_eq!(run("|ab,c", "t,"), "a|b,c");
        assert_eq!(run("a,b,c,|d", "F,"), "a,b,c|,d");
        assert_eq!(run("a,b,c,|d", "T,"), "a,b,c,|d");
        assert_eq!(run("a,b,|c", "T,"), "a,b,|c");
        assert_eq!(run("|a,b,c,d", "f,;;"), "a,b,c|,d");
        assert_eq!(run("|a,b,c,d", "f,;,"), "a|,b,c,d");
        assert_eq!(run("|a,bb,c", "t,;"), "a,b|b,c", "; after t moves past the next match");
        assert_eq!(run("|abc", "fz"), "|abc", "not found");
        assert_eq!(run("|a\nb", "fb"), "|a\nb", "f stays on the line");
        assert_eq!(run("|x 中文", "f文"), "x 中|文", "a multi-byte target");
    }

    #[core::prelude::v1::test]
    fn percent_and_paragraphs() {
        assert_eq!(run("|f(a[1], b)", "%"), "f(a[1], b|)");
        assert_eq!(run("f(a[1], b|)", "%"), "f|(a[1], b)");
        assert_eq!(run("f(a|[1], b)", "%"), "f(a[1|], b)");
        assert_eq!(run("|{\n  x\n}", "%"), "{\n  x\n|}");
        assert_eq!(run("|abc", "%"), "|abc", "no bracket");
        assert_eq!(run("|a\nb\n\nc\nd", "}"), "a\nb\n|\nc\nd");
        assert_eq!(run("a\nb\n\nc\n|d", "{"), "a\nb\n|\nc\nd");
        assert_eq!(run("|a\nb", "}"), "a\n|b", "no blank line: the end");
    }

    #[core::prelude::v1::test]
    fn star_and_n_search_whole_words() {
        assert_eq!(run("|foo food foo x foo", "*"), "foo food |foo x foo");
        assert_eq!(run("|foo food foo x foo", "*n"), "foo food foo x |foo");
        assert_eq!(run("|foo food foo x foo", "*nn"), "|foo food foo x foo", "wraps around");
        assert_eq!(run("|foo food foo x foo", "*N"), "|foo food foo x foo");
        assert_eq!(run("foo food foo x |foo", "#"), "foo food |foo x foo");
        assert_eq!(run("|  ", "*"), "|  ", "no word");
    }

    // --- operators ---

    #[core::prelude::v1::test]
    fn delete_with_motions() {
        assert_eq!(run("|foo bar baz", "dw"), "|bar baz");
        assert_eq!(run("|foo bar baz", "d2w"), "|baz");
        assert_eq!(run("|foo bar baz", "2dw"), "|baz");
        assert_eq!(run("|a b c d e f g", "2d3w"), "|g", "counts multiply");
        assert_eq!(run("foo |bar\nbaz", "dw"), "foo| \nbaz", "dw on the last word does not join lines");
        assert_eq!(run("|foo\n  bar", "dw"), "|\n  bar");
        assert_eq!(run("foo b|ar", "de"), "foo |b");
        assert_eq!(run("foo b|ar", "db"), "foo |ar");
        assert_eq!(run("foo b|ar", "d0"), "|ar");
        assert_eq!(run("foo b|ar", "d$"), "foo |b");
        assert_eq!(run("|a,b,c", "dt,"), "|,b,c");
        assert_eq!(run("|a,b,c", "df,"), "|b,c");
        assert_eq!(run("a,b,|c", "dF,"), "a,b|c");
        assert_eq!(run("|f(a, b) x", "d%"), "| x");
        assert_eq!(run("|abc", "dl"), "|bc");
        assert_eq!(run("ab|c", "dl"), "a|b", "dl at the last character");
        assert_eq!(run("|abc", "dh"), "|abc", "dh at the line start does nothing");
        assert_eq!(run("|x", "dfz"), "|x", "a failed motion deletes nothing");
    }

    #[core::prelude::v1::test]
    fn delete_lines() {
        assert_eq!(run("a\n|b\nc", "dd"), "a\n|c");
        assert_eq!(run("a\nb\n|c", "dd"), "a\n|b", "the last line takes the line break before it");
        assert_eq!(run("|only", "dd"), "|");
        assert_eq!(run("|a\nb\nc\nd", "2dd"), "|c\nd");
        assert_eq!(run("|a\nb\nc", "9dd"), "|", "a count past the end deletes what is there");
        assert_eq!(run("|a\nb\nc", "dj"), "|c");
        assert_eq!(run("a\nb\n|c", "dk"), "|a");
        assert_eq!(run("a\n|b\nc\nd", "dG"), "|a");
        assert_eq!(run("a\nb\n|c", "dgg"), "|");
        assert_eq!(run("a\r\n|b\r\nc\r\n", "dd"), "a\r\n|c\r\n", "CRLF lines");
        assert_eq!(run("a\r\n|b", "dd"), "|a", "the last CRLF line");
        assert_eq!(run("x\n  |y\nz", "dd"), "x\n|z");
        assert_eq!(run("|a\nb", "d<cr>"), "|");
        let mut sim = Sim::new("a\n|b\nc");
        sim.keys("dd");
        assert_eq!(sim.shared.register, Register { text: "b\n".into(), linewise: true });
        let mut sim = Sim::new("a\n|b");
        sim.keys("dd");
        assert_eq!(sim.shared.register, Register { text: "b\n".into(), linewise: true }, "a line break is added");
    }

    #[core::prelude::v1::test]
    fn change_commands() {
        let mut sim = Sim::new("|foo bar");
        sim.keys("cw");
        assert_eq!(sim.mode(), Mode::Insert);
        assert_eq!(sim.keys("baz<esc>").shown(), "ba|z bar", "cw changes to the word end, like ce");
        assert_eq!(sim.mode(), Mode::Normal);
        assert_eq!(run("fo|o bar", "cwX<esc>"), "fo|X bar", "cw on the last character of a word");
        assert_eq!(run("foo|   bar", "cwX<esc>"), "foo|Xbar", "cw on blanks changes the blanks");
        assert_eq!(run("|a b c", "c2wX<esc>"), "|X c");
        assert_eq!(run("  |foo\nbar", "ccX<esc>"), "  |X\nbar", "cc keeps the indentation");
        assert_eq!(run("ab|cd", "CX<esc>"), "ab|X");
        assert_eq!(run("ab|cd", "sX<esc>"), "ab|Xd");
        assert_eq!(run("ab|cd", "2sX<esc>"), "ab|X");
        assert_eq!(run("a\n|\nb", "sX<esc>"), "a\n|X\nb", "s on an empty line inserts");
        assert_eq!(run("  |foo", "SX<esc>"), "  |X");
        assert_eq!(run("x (a|bc) y", "ci(Z<esc>"), "x (|Z) y");
        assert_eq!(run("say \"he|llo\" now", "ci\"bye<esc>"), "say \"by|e\" now");
        assert_eq!(run("foo b|ar baz", "ciwX<esc>"), "foo |X baz");
        assert_eq!(run("|foo", "c<esc>"), "|foo", "a cancelled operator");
    }

    #[core::prelude::v1::test]
    fn yank_and_put() {
        assert_eq!(run("|foo bar", "ywP"), "foo| foo bar");
        assert_eq!(run("|foo bar", "ywp"), "ffoo| oo bar");
        assert_eq!(run("|foo bar", "yw$p"), "foo barfoo| ");
        assert_eq!(run("|a\nb", "yyp"), "a\n|a\nb");
        assert_eq!(run("|a\nb", "yyP"), "|a\na\nb");
        assert_eq!(run("a\n|b", "yyp"), "a\nb\n|b", "below a last line without a line break");
        assert_eq!(run("|a\nb", "Yjp"), "a\nb\n|a");
        assert_eq!(run("|a\nb", "yy3p"), "a\n|a\na\na\nb");
        assert_eq!(run("|  x\ny", "yyjp"), "  x\ny\n  |x", "the cursor goes to the first non-blank");
        assert_eq!(run("|ab", "x3p"), "baa|a");
        assert_eq!(run("|ab", "p"), "|ab", "an empty register puts nothing");
        assert_eq!(run("a|b\n", "xp"), "a|b\n", "x then p on the last character swaps nothing back");
        let mut sim = Sim::new("x |foo y");
        sim.keys("yiw");
        assert_eq!(sim.shared.register.text, "foo");
        assert_eq!(sim.shown(), "x |foo y", "yank does not move a cursor that starts the span");
        let mut sim = Sim::new("a b|c");
        sim.keys("yb");
        assert_eq!(sim.shown(), "a |bc", "yank backwards moves to the start");
        assert_eq!(sim.shared.register.text, "b");
    }

    #[core::prelude::v1::test]
    fn x_and_friends() {
        assert_eq!(run("a|bc", "x"), "a|c");
        assert_eq!(run("a|bc", "5x"), "|a", "a count stops at the line end");
        assert_eq!(run("ab|c", "x"), "a|b", "x on the last character moves back");
        assert_eq!(run("a\n|\nb", "x"), "a\n|\nb", "x on an empty line does nothing");
        assert_eq!(run("ab|c", "X"), "a|c");
        assert_eq!(run("|abc", "X"), "|abc");
        assert_eq!(run("a|bc\nd", "D"), "|a\nd");
        assert_eq!(run("a|bc\nde\nf", "2D"), "|a\nf");
        assert_eq!(run("a|é中", "x"), "a|中", "multi-byte");
        assert_eq!(run("a|b", "<del>"), "|a");
    }

    #[core::prelude::v1::test]
    fn replace_join_and_case() {
        assert_eq!(run("|abcd", "rx"), "|xbcd");
        assert_eq!(run("|abcd", "3rx"), "xx|xd");
        assert_eq!(run("|ab", "3rx"), "|ab", "not enough characters: nothing");
        assert_eq!(run("a|bc", "r<cr>"), "a\n|c");
        assert_eq!(run("|a中", "r文"), "|文中");
        assert_eq!(run("|foo\n  bar", "J"), "foo| bar");
        assert_eq!(run("|foo \nbar", "J"), "foo |bar", "no extra space after a blank");
        assert_eq!(run("|foo\n)", "J"), "foo|)", "no space before )");
        assert_eq!(run("|foo\n\nbar", "J"), "fo|o\nbar", "an empty line adds nothing");
        assert_eq!(run("|\nbar", "J"), "|bar", "an empty first line takes no space");
        assert_eq!(run("|a\nb\nc\nd", "3J"), "a b| c\nd");
        assert_eq!(run("|a\r\nb\r\n", "J"), "a| b\r\n", "CRLF");
        assert_eq!(run("a\n|b", "J"), "a\n|b", "J on the last line does nothing");
        assert_eq!(run("|aBc", "~"), "A|Bc");
        assert_eq!(run("|aBc", "3~"), "Ab|C");
        assert_eq!(run("|ßx", "~"), "SS|x", "ß becomes SS: the length changes");
        assert_eq!(run("|1x", "~"), "1|x");
    }

    #[core::prelude::v1::test]
    fn insert_commands() {
        assert_eq!(run("a|bc", "iX<esc>"), "a|Xbc");
        assert_eq!(run("a|bc", "aX<esc>"), "ab|Xc");
        assert_eq!(run("a|bc", "AX<esc>"), "abc|X");
        assert_eq!(run("  a|bc", "IX<esc>"), "  |Xabc");
        assert_eq!(run("a|bc", "i<esc>"), "|abc", "Escape moves one back");
        assert_eq!(run("|abc", "i<esc>"), "|abc", "but not past the line start");
        assert_eq!(run("  |a\nb", "oX<esc>"), "  a\n  |X\nb", "o keeps the indentation");
        assert_eq!(run("  |a\nb", "OX<esc>"), "  |X\n  a\nb");
        assert_eq!(run("|", "ihello<esc>"), "hell|o", "empty buffer");
        assert_eq!(run("|", "a!<esc>"), "|!");
        assert_eq!(run("a|b", "3ix<esc>"), "axx|xb", "a count repeats the insertion");
        assert_eq!(run("|ab", "3Ax<esc>"), "abxx|x");
        let mut sim = Sim::new("|a");
        sim.config.newline = "\r\n";
        assert_eq!(sim.keys("ob<esc>").shown(), "a\r\n|b", "o uses the file's line ending");
    }

    #[core::prelude::v1::test]
    fn indent_and_outdent() {
        assert_eq!(run("|a\nb", ">>"), "    |a\nb");
        assert_eq!(run("|a\nb", ">j"), "    |a\n    b");
        assert_eq!(run("|a\n\nb", "3>>"), "    |a\n\n    b", "empty lines stay empty");
        assert_eq!(run("      |a", "<<"), "  |a");
        assert_eq!(run("\t|a", "<<"), "|a");
        assert_eq!(run(" |a", "<<"), "|a");
        assert_eq!(run("|a", "<<"), "|a");
        let mut sim = Sim::new("|a");
        sim.config.indent = "\t".into();
        assert_eq!(sim.keys(">>").shown(), "\t|a");
    }

    #[core::prelude::v1::test]
    fn text_objects() {
        assert_eq!(run("foo b|ar baz", "diw"), "foo | baz");
        assert_eq!(run("foo b|ar baz", "daw"), "foo |baz");
        assert_eq!(run("foo b|ar", "daw"), "fo|o", "aw at the line end takes the blanks before");
        assert_eq!(run("a.b|c d", "diW"), "| d");
        assert_eq!(run("f(a, (b|), c)", "di("), "f(a, (|), c)");
        assert_eq!(run("f(a, (b|), c)", "da("), "f(a, |, c)");
        assert_eq!(run("f(a|, (b), c)", "dib"), "f(|)");
        assert_eq!(run("x[1|2]", "di]"), "x[|]");
        assert_eq!(run("{ a| }", "diB"), "{|}");
        assert_eq!(run("<a|b>", "di<"), "<|>");
        assert_eq!(run("a 'b|c' d", "di'"), "a '|' d");
        assert_eq!(run("a 'b|c' d", "da'"), "a | d");
        assert_eq!(run("|a \"bc\" d", "di\""), "a \"|\" d", "the next quoted string on the line");
        assert_eq!(run("say \"a\\\"|b\" x", "di\""), "say \"|\" x", "an escaped quote");
        assert_eq!(run("no| brackets", "di("), "no| brackets");
    }

    // --- undo, redo, repeat ---

    #[core::prelude::v1::test]
    fn undo_and_redo_are_left_to_the_editor() {
        let mut sim = Sim::new("|abc");
        sim.keys("u");
        assert_eq!(sim.undo, 1);
        sim.keys("3u");
        assert_eq!(sim.undo, 4);
        sim.keys("<c-r>2<c-r>");
        assert_eq!(sim.redo, 3);
        let mut vi = Vi::new();
        let caret = vi.after_history("ab\ncd", 1..4);
        assert_eq!(caret, 1..1, "after undo the cursor goes to the start of the restored selection");
        let caret = vi.after_history("ab\ncd", 2..2);
        assert_eq!(caret, 1..1, "and stays off the line end");
    }

    #[core::prelude::v1::test]
    fn dot_repeats_the_last_change() {
        assert_eq!(run("|a b c d", "dw."), "|c d");
        assert_eq!(run("|a b c d e", "dw2."), "|d e", "a count replaces the old one");
        assert_eq!(run("|a\nb\nc\nd", "dd."), "|c\nd");
        assert_eq!(run("|abcd", "x.."), "|d");
        assert_eq!(run("|foo bar baz", "cwX<esc>w."), "X |X baz");
        assert_eq!(run("|a\nb", "AX<esc>j."), "aX\nb|X");
        assert_eq!(run("|a\nb", "oZ<esc>j."), "a\nZ\nb\n|Z");
        assert_eq!(run("|aaa", "rx.."), "|xaa", "r repeats on the same spot");
        assert_eq!(run("|aaa", "rxl."), "x|xa");
        assert_eq!(run("|a b", "~."), "A |b", "the blank is toggled and the cursor moves on");
        assert_eq!(run("|a\nb", ">>j."), "    a\n    |b");
        assert_eq!(run("|x", "."), "|x", "nothing to repeat");
        assert_eq!(run("|foo foo", "yw."), "|foo foo", "a yank is not a change");
        let mut sim = Sim::new("|ab cd");
        sim.keys("ciwXY<bs>Z<esc>");
        assert_eq!(sim.shown(), "X|Z cd");
        assert_eq!(sim.keys("w.").shown(), "XZ X|Z", "typing with a backspace repeats as typed");
    }

    // --- visual modes ---

    #[core::prelude::v1::test]
    fn visual_selects_and_operates() {
        let mut sim = Sim::new("a|bcd");
        sim.keys("vl");
        assert_eq!(sim.mode(), Mode::Visual);
        assert_eq!(sim.selection, 1..3, "the character under the cursor is selected");
        assert_eq!(sim.keys("d").shown(), "a|d");
        assert_eq!(sim.mode(), Mode::Normal);
        assert_eq!(sim.shared.register.text, "bc");
        assert_eq!(run("ab|cd", "vhd"), "a|d");
        let mut sim = Sim::new("ab|cd");
        sim.keys("vh");
        assert!(sim.reversed, "the caret is at the start when the cursor is before the anchor");
        assert_eq!(run("|abc", "vy$p"), "abc|a");
        assert_eq!(run("|abc def", "veU"), "|ABC def");
        assert_eq!(run("|ABC def", "veu"), "|abc def");
        assert_eq!(run("|aBc", "v$~"), "|AbC");
        assert_eq!(run("|abc", "vlcX<esc>"), "|Xc");
        assert_eq!(run("|abc", "vlrx"), "|xxc");
        assert_eq!(run("a|bc", "v<esc>"), "a|bc");
        assert_eq!(run("a|bcd", "vlohd"), "|d", "o swaps the ends");
        assert_eq!(run("foo b|ar baz", "viwd"), "foo | baz");
        assert_eq!(run("|abc", "vvx"), "|bc", "v again leaves visual mode");
    }

    #[core::prelude::v1::test]
    fn visual_line_mode() {
        let mut sim = Sim::new("a\n|b\nc");
        sim.keys("V");
        assert_eq!(sim.mode(), Mode::VisualLine);
        assert_eq!(sim.selection, 2..4);
        assert_eq!(sim.keys("jd").shown(), "|a");
        assert_eq!(sim.shared.register, Register { text: "b\nc\n".into(), linewise: true });
        assert_eq!(run("|a\nb\nc", "Vjy2jp"), "a\nb\nc\n|a\nb");
        assert_eq!(run("|a\nb", "Vj>"), "    |a\n    b");
        assert_eq!(run("|a\nb\nc", "VjJ"), "a| b\nc");
        assert_eq!(run("|  a\nb", "VcX<esc>"), "  |X\nb");
        assert_eq!(run("a|b\ncd", "vjd"), "|a", "a characterwise selection over two lines");
        assert_eq!(run("a|b\ncde", "vjd"), "a|e");
        assert_eq!(run("a|b\ncd", "vjVd"), "|", "v then V");
        assert_eq!(run("|x\ny", "yyjVp"), "x\n|x");
    }

    #[core::prelude::v1::test]
    fn mouse_selection_becomes_visual_and_clicks_resync() {
        let mut sim = Sim::new("|hello world");
        // The user drags over "hello" with the mouse.
        sim.selection = 0..5;
        assert_eq!(sim.keys("d").shown(), "| world");
        let mut sim = Sim::new("|abc\ndef");
        sim.keys("vl");
        // A click elsewhere collapses the selection: back to normal mode there.
        sim.selection = 6..6;
        sim.keys("x");
        assert_eq!(sim.mode(), Mode::Normal);
        assert_eq!(sim.shown(), "abc\nd|e");
        let mut sim = Sim::new("|abc");
        // A click past the line end puts the cursor back on the last character.
        sim.selection = 3..3;
        assert_eq!(sim.keys("x").shown(), "a|b");
    }

    #[core::prelude::v1::test]
    fn counts_and_pending_keys() {
        let mut sim = Sim::new("|abcdef");
        sim.keys("2d");
        assert_eq!(sim.vi.status(), "NORMAL    2d");
        assert_eq!(sim.keys("<esc>").vi.status(), "NORMAL");
        assert_eq!(sim.text, "abcdef", "Escape cancels a pending operator");
        assert_eq!(run("|abc\nd", "0x"), "|bc\nd", "0 alone is a motion");
        assert_eq!(run("|a b c d e f g h i j k", "10w"), "a b c d e f g h i j |k", "0 inside a count");
        assert_eq!(run("|ab", "99999999999999999999l"), "a|b", "a huge count is clamped");
        assert_eq!(run("|ab", "zq"), "|ab", "unknown keys do nothing");
        assert_eq!(run("|ab", "gx"), "|ab");
        assert_eq!(run("|ab", "dz"), "|ab");
        assert_eq!(run("|ab", "<tab>"), "|ab", "tab does not insert");
        let mut sim = Sim::new("|ab");
        sim.keys("v");
        assert_eq!(sim.vi.status(), "-- VISUAL --");
        sim.keys("<esc>V");
        assert_eq!(sim.vi.status(), "-- VISUAL LINE --");
        sim.keys("<esc>i");
        assert_eq!(sim.vi.status(), "-- INSERT --");
    }

    #[core::prelude::v1::test]
    fn normal_mode_never_types_text() {
        // Every printable ASCII key, one at a time from a fresh state, then Escape: whatever
        // it does, the typed character itself must not appear unless a command put it there.
        for c in ' '..='~' {
            if "aiAIoOcsSCrR".contains(c) {
                continue;
            }
            let mut sim = Sim::new("|q\nq");
            sim.keys(&c.to_string());
            sim.keys("<esc><esc>");
            assert!(sim.text.len() <= 3, "{c:?} grew the text: {:?}", sim.text);
            assert!(!sim.text.contains(c) || "q\n".contains(c), "{c:?} was typed: {:?}", sim.text);
        }
    }

    #[core::prelude::v1::test]
    fn step_aside_for_multiple_cursors() {
        let mut sim = Sim::new("|ab");
        sim.vi.step_aside();
        assert_eq!(sim.mode(), Mode::Insert);
        sim.keys("x<esc>");
        assert_eq!(sim.mode(), Mode::Normal);
        assert_eq!(sim.text, "xab", "typing went to the editor; Escape returns to normal");
    }

    #[core::prelude::v1::test]
    fn edits_are_one_replacement_and_diffs_are_minimal() {
        assert_eq!(diff_edit("abcd", "abXd"), Some(Edit { range: 2..3, text: "X".into() }));
        assert_eq!(diff_edit("aaa", "aaaa"), Some(Edit { range: 3..3, text: "a".into() }));
        assert_eq!(diff_edit("中文", "中x文"), Some(Edit { range: 3..3, text: "x".into() }));
        assert_eq!(diff_edit("é", "è"), Some(Edit { range: 0..2, text: "è".into() }), "never splits a character");
        assert_eq!(diff_edit("x", "x"), None);
        assert_eq!(inserted_text("ab", "aXYb"), Some("XY".into()));
        assert_eq!(inserted_text("ab", "b"), None, "a deletion is not an insertion");
        assert_eq!(inserted_text("ab", "abb"), Some("b".into()));
    }

    // --- edges: empty buffers, empty and last lines, CRLF, multi-byte text ---

    #[core::prelude::v1::test]
    fn every_motion_is_safe_in_an_empty_buffer() {
        assert_eq!(run("|", "wbeWBE0^$ggG%{}+-*#n;"), "|");
        assert_eq!(run("|", "fx"), "|");
    }

    #[core::prelude::v1::test]
    fn every_edit_is_safe_in_an_empty_buffer() {
        assert_eq!(run("|", "ddxXDJ~>><<rx"), "|");
        assert_eq!(run("|", "ddp"), "\n|", "dd on the one empty line yanks an empty line, as in vim");
        assert_eq!(run("|", "oa<esc>"), "\n|a");
        assert_eq!(run("|", "Oa<esc>"), "|a\n");
        assert_eq!(run("|", "ccx<esc>"), "|x");
        assert_eq!(run("|", "vd"), "|");
        assert_eq!(run("|", "Vd"), "|");
    }

    #[core::prelude::v1::test]
    fn empty_lines() {
        assert_eq!(run("a\n|\nb", "j"), "a\n\n|b");
        assert_eq!(run("a\n|\nb", "$"), "a\n|\nb");
        assert_eq!(run("a\n|\nb", "dd"), "a\n|b");
        assert_eq!(run("a\n|\nb", "w"), "a\n\n|b");
        assert_eq!(run("a\n|\nb", "e"), "a\n\n|b");
        assert_eq!(run("a\n|\nb", "aX<esc>"), "a\n|X\nb", "a on an empty line inserts at its start");
        assert_eq!(run("a\n|\nb", "~"), "a\n|\nb");
    }

    #[core::prelude::v1::test]
    fn the_last_line_without_a_line_break() {
        assert_eq!(run("a\nb|", "x"), "a\n|", "a cursor past the end is put on the last character first");
        assert_eq!(run("|a", "ob<esc>"), "a\n|b");
        assert_eq!(run("|a", "Ob<esc>"), "|b\na");
        assert_eq!(run("a\n|b", "ccX<esc>"), "a\n|X");
        assert_eq!(run("a\n|b", "G$"), "a\n|b");
    }

    #[core::prelude::v1::test]
    fn crlf_motions_never_stop_inside_the_line_ending() {
        assert_eq!(run("|ab\r\ncd", "j"), "ab\r\n|cd");
        assert_eq!(run("ab\r\n|cd", "k"), "|ab\r\ncd");
        assert_eq!(run("a|b\r\ncd", "l"), "a|b\r\ncd");
        assert_eq!(run("|ab\r\ncd", "w"), "ab\r\n|cd");
        assert_eq!(run("|a\r\n\r\nb", "w"), "a\r\n|\r\nb", "an empty CRLF line is a word");
        assert_eq!(run("a\r\n\r\n|b", "b"), "a\r\n|\r\nb");
    }

    #[core::prelude::v1::test]
    fn visual_mode_on_an_empty_crlf_line_takes_the_whole_line_ending() {
        let mut sim = Sim::new("a\r\n|\r\nb");
        sim.keys("v");
        assert_eq!(sim.selection, 3..5);
        assert_eq!(run("a\r\n|\r\nb", "vd"), "a\r\n|b");
        assert_eq!(run("a\r\n|\r\nb", "vjd"), "a\r\n|");
        assert_eq!(run("|a\r\n\r\nb", "vjd"), "|b", "both line breaks go, as in vim");
        assert_eq!(run("a\r\n|\r\nb", "vy"), "a\r\n|\r\nb");
    }

    #[core::prelude::v1::test]
    fn crlf_edits_keep_the_line_endings() {
        assert_eq!(run("|ab\r\ncd", "AX<esc>"), "ab|X\r\ncd");
        assert_eq!(run("|ab\r\ncd", "D"), "|\r\ncd");
        assert_eq!(run("|a\r\nb\r\n", ">j"), "    |a\r\n    b\r\n");
        let mut sim = Sim::new("|a\r\nb");
        sim.config.newline = "\r\n";
        assert_eq!(sim.keys("yyp").shown(), "a\r\n|a\r\nb");
    }

    #[core::prelude::v1::test]
    fn multi_byte_text() {
        assert_eq!(run("|中文字", "vld"), "|字");
        assert_eq!(run("|中文字", "2x"), "|字");
        assert_eq!(run("|中文字", "2rx"), "x|x字");
        assert_eq!(run("|éa", "~"), "É|a");
        assert_eq!(run("|😀x", "x"), "|x");
        assert_eq!(run("|😀x", "l"), "😀|x");
        assert_eq!(run("😀|x", "h"), "|😀x");
        assert_eq!(run("|中\n文字", "jl"), "中\n文|字");
        let mut sim = Sim::new("|中文字");
        sim.keys("v$y");
        assert_eq!(sim.shared.register.text, "中文字");
    }

    // --- more motions ---

    #[core::prelude::v1::test]
    fn punctuation_runs_are_words() {
        assert_eq!(run("|a...b", "w"), "a|...b");
        assert_eq!(run("|a...b", "ww"), "a...|b");
        assert_eq!(run("|a...b", "e"), "a..|.b");
        assert_eq!(run("|a.b\nc", "W"), "a.b\n|c");
    }

    #[core::prelude::v1::test]
    fn word_motions_cross_lines() {
        assert_eq!(run("ab\n|cd", "b"), "|ab\ncd");
        assert_eq!(run("a|b\ncd", "e"), "ab\nc|d");
        assert_eq!(run("a|b\n  cd", "w"), "ab\n  |cd");
    }

    #[core::prelude::v1::test]
    fn unsupported_motions_do_nothing() {
        assert_eq!(run("ab |cd", "ge"), "ab |cd");
        assert_eq!(run("|a\nb", "L"), "|a\nb");
        assert_eq!(run("|a\nb", "H"), "|a\nb");
        assert_eq!(run("|ab", "/"), "|ab", "no search prompt");
    }

    #[core::prelude::v1::test]
    fn line_motions_with_counts_and_edges() {
        assert_eq!(run("|a\nb\nc", "2<cr>"), "a\nb\n|c");
        assert_eq!(run("|a", "-"), "|a");
        assert_eq!(run("|a", "+"), "|a");
        assert_eq!(run("  ab|cd", "d^"), "  |cd");
        assert_eq!(run("|  ", "^"), " | ", "^ on a blank line goes to its last character");
    }

    #[core::prelude::v1::test]
    fn repeating_a_find_needs_a_find() {
        assert_eq!(run("|a,b", ";"), "|a,b");
        assert_eq!(run("|a,b", "n"), "|a,b");
        assert_eq!(run("|a,b", "N"), "|a,b");
    }

    // --- more operators ---

    #[core::prelude::v1::test]
    fn operators_with_find_search_and_brackets() {
        assert_eq!(run("|a,b,c,d", "d2t,"), "|,c,d");
        assert_eq!(run("|foo x foo", "d*"), "|foo");
        assert_eq!(run("f(a|)", "d%"), "|f");
        assert_eq!(run("|a\nb\n\nc", "d}"), "|\nc");
        assert_eq!(run("|a\nb\nc", "cjX<esc>"), "|X\nc");
        assert_eq!(run("|a,b;c", "c2f,X<esc>"), "|a,b;c", "no second comma: the change is cancelled (X at the line start does nothing)");
    }

    #[core::prelude::v1::test]
    fn delete_word_at_the_end_of_the_buffer() {
        assert_eq!(run("foo |bar", "dw"), "foo| ");
        assert_eq!(run("foo |bar", "cwX<esc>"), "foo |X");
        assert_eq!(run("foo |bar", "de"), "foo| ");
    }

    #[core::prelude::v1::test]
    fn yank_never_changes_the_text() {
        assert_eq!(run("|abc", "yy"), "|abc");
        assert_eq!(run("|abc", "yl"), "|abc");
        assert_eq!(run("|abc", "yiw"), "|abc");
        assert_eq!(run("a|bc", "y$P"), "ab|cbc");
    }

    #[core::prelude::v1::test]
    fn the_register_survives_other_commands() {
        assert_eq!(run("|ab cd", "dwwP"), "cab| d");
        assert_eq!(run("|a\nb", "yy2P"), "|a\na\na\nb");
    }

    #[core::prelude::v1::test]
    fn join_whitespace_rules() {
        assert_eq!(run("|a\t\n  b", "J"), "a\t|b");
        assert_eq!(run("|a\n   \nb", "3J"), "a| b", "a blank line in the middle adds nothing");
    }

    #[core::prelude::v1::test]
    fn outdent_takes_one_level() {
        assert_eq!(run("\t  |a", "<<"), "  |a");
        assert_eq!(run("        |a", "2<<"), "    |a", "2<< is two lines one level each; only one line exists");
    }

    // --- more text objects ---

    #[core::prelude::v1::test]
    fn word_objects_at_edges() {
        assert_eq!(run("|foo", "daw"), "|");
        assert_eq!(run("a  |  b", "diw"), "a|b");
        assert_eq!(run("a  |  b", "daw"), "|a", "blanks and the word after them");
        assert_eq!(run("|", "diw"), "|");
    }

    #[core::prelude::v1::test]
    fn bracket_objects_on_the_bracket_and_across_lines() {
        assert_eq!(run("f|(a)", "di("), "f(|)");
        assert_eq!(run("f(a|)", "di("), "f(|)");
        assert_eq!(run("f(\n  a|\n)", "di("), "f(|)");
        assert_eq!(run("{a {b|} c}", "di{"), "{a {|} c}");
        assert_eq!(run("{a {b} |c}", "di{"), "{|}");
    }

    #[core::prelude::v1::test]
    fn quote_object_on_the_quote() {
        assert_eq!(run("x |\"a\" y", "di\""), "x \"|\" y");
        assert_eq!(run("x \"a|\" y", "da\""), "x | y");
        assert_eq!(run("x |y", "di\""), "x |y", "no quotes");
    }

    // --- more repeat ---

    #[core::prelude::v1::test]
    fn dot_with_counts_puts_and_joins() {
        assert_eq!(run("|a\nb\nc\nd\ne", "dd2."), "|d\ne");
        assert_eq!(run("|ab", "ylp."), "aa|ab");
        assert_eq!(run("|a\nb\nc", "J."), "a b| c");
        assert_eq!(run("|  a\n  b", "IX<esc>j."), "  Xa\n  |Xb");
    }

    #[core::prelude::v1::test]
    fn stepping_aside_records_no_change() {
        let mut sim = Sim::new("|ab");
        sim.keys("x");
        sim.vi.step_aside();
        sim.keys("Q<esc>");
        assert_eq!(sim.text, "Qb");
        assert_eq!(sim.keys("l.").text, "Q", "the last change is still the x");
    }

    #[core::prelude::v1::test]
    fn visual_operations_are_not_recorded_for_dot() {
        assert_eq!(run("|abcd", "vld."), "|cd");
    }

    // --- more visual ---

    #[core::prelude::v1::test]
    fn visual_with_counts_and_backwards() {
        assert_eq!(run("|abcdef", "v3ld"), "|ef");
        let mut sim = Sim::new("abc|d");
        sim.keys("vhh");
        assert_eq!((sim.selection.clone(), sim.reversed), (1..4, true));
        let mut sim = Sim::new("|abcd");
        sim.selection = 1..4;
        sim.reversed = true;
        assert_eq!(sim.keys("d").shown(), "|a", "a reversed mouse selection");
    }

    #[core::prelude::v1::test]
    fn visual_put_and_case_over_lines() {
        let mut sim = Sim::new("|foo bar");
        sim.keys("yiwwviwp");
        assert_eq!(sim.shown(), "foo |foo");
        assert_eq!(sim.shared.register.text, "bar", "the replaced text goes to the register");
        assert_eq!(run("|ab\ncd", "vj~"), "|AB\nCd");
        assert_eq!(run("|a\nb", "VJ"), "a| b");
        assert_eq!(run("|a\nb", "V<"), "|a\nb");
    }

    // --- outcome flags ---

    #[core::prelude::v1::test]
    fn escape_asks_for_the_editor_escape_too() {
        let mut vi = Vi::new();
        let mut shared = Shared::default();
        let config = Config::default();
        let outcome = vi.key(&mut shared, "ab", 0..0, false, Key::Esc, &config);
        assert!(outcome.escape_editor, "in normal mode");
        let outcome = vi.key(&mut shared, "ab", 0..0, false, Key::Char('i'), &config);
        assert!(!outcome.escape_editor);
        assert_eq!(vi.mode(), Mode::Insert);
        let outcome = vi.key(&mut shared, "ab", 0..0, false, Key::Esc, &config);
        assert!(outcome.escape_editor, "leaving insert mode");
        assert_eq!(vi.mode(), Mode::Normal);
        assert_eq!(Vi::new().after_history("", 0..0), 0..0);
    }

    #[core::prelude::v1::test]
    fn yank_to_the_end_of_the_file_and_put_above() {
        assert_eq!(run("a\n|b\nc", "yGP"), "a\n|b\nc\nb\nc");
    }

    #[core::prelude::v1::test]
    fn change_lines_with_counts() {
        assert_eq!(run("|a\nb\nc", "2ccX<esc>"), "|X\nc");
        assert_eq!(run("a|b\ncd\nef", "2CX<esc>"), "a|X\nef");
        assert_eq!(run("|a\nb", "ccX<esc>j."), "X\n|X");
    }

    #[core::prelude::v1::test]
    fn percent_with_a_count_goes_to_that_part_of_the_file() {
        assert_eq!(run("|a\nb\nc", "100%"), "a\nb\n|c");
        assert_eq!(run("a\nb\n|c", "1%"), "|a\nb\nc");
    }

    #[core::prelude::v1::test]
    fn visual_with_file_motions() {
        assert_eq!(run("a\nb|c", "vggd"), "|");
        assert_eq!(run("|a\nb\nc\nd", "V2jd"), "|d");
        assert_eq!(run("|a\nb", "vGd"), "|");
    }

    #[core::prelude::v1::test]
    fn visual_line_shift_and_replace() {
        assert_eq!(run("|a", "V2>"), "        |a");
        assert_eq!(run("|ab\ncd", "Vrx"), "|xx\ncd");
    }

    #[core::prelude::v1::test]
    fn pending_keys_in_visual_mode() {
        let mut sim = Sim::new("|a,b");
        sim.keys("vf");
        assert_eq!(sim.vi.status(), "-- VISUAL --    f");
        assert_eq!(sim.keys(",d").shown(), "|b");
    }

    #[core::prelude::v1::test]
    fn more_keystroke_mapping() {
        assert_eq!(key_from("tab", None, false, false, false, true), Some(Key::Tab), "shift-tab is caught too: it would outdent");
        assert_eq!(key_from("4", None, false, false, false, true), Some(Key::Char('4')));
        assert_eq!(key_from("delete", None, false, false, false, false), Some(Key::Delete));
        assert_eq!(key_from("home", None, false, false, false, false), Some(Key::Home));
        assert_eq!(key_from("a", Some("a"), true, false, false, false), None, "ctrl-a goes to the editor");
        assert_eq!(key_from("shift", None, false, false, false, true), None);
    }
}
