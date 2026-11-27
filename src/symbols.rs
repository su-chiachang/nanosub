//! Goto Symbol: the definitions in a file (functions, classes, structs, ...), found from the
//! `entity.name.*` scopes of the syntax grammar.

use syntect::parsing::{ParseState, Scope, ScopeStack};
use syntect::util::LinesWithEndings;

use crate::highlight::{syntax_for, syntax_set};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub kind: &'static str,
    /// Zero-based line of the definition.
    pub line: usize,
}

/// Files larger than this are not scanned (the scan parses the whole file).
pub const MAX_SYMBOL_BYTES: usize = 8 * 1024 * 1024;

fn kind_of(scope: Scope) -> Option<&'static str> {
    let name = scope.build_string();
    let kind = [
        ("entity.name.function", "function"),
        ("entity.name.class", "class"),
        ("entity.name.struct", "struct"),
        ("entity.name.enum", "enum"),
        ("entity.name.trait", "trait"),
        ("entity.name.interface", "interface"),
        ("entity.name.module", "module"),
        ("entity.name.namespace", "namespace"),
        ("entity.name.type", "type"),
        ("entity.name.constant", "constant"),
        ("entity.name.section", "heading"),
        ("markup.heading", "heading"),
    ]
    .into_iter()
    .find(|(prefix, _)| name == *prefix || name.strip_prefix(*prefix).is_some_and(|rest| rest.starts_with('.')))?;
    Some(kind.1)
}

/// The definitions in `text`, in file order. Unknown languages and over-large files give none.
pub fn extract(language: &str, text: &str) -> Vec<Symbol> {
    let Some(syntax) = syntax_for(language) else {
        return Vec::new();
    };
    if text.len() > MAX_SYMBOL_BYTES {
        return Vec::new();
    }
    let syntaxes = syntax_set();
    let mut state = ParseState::new(syntax);
    let mut scopes = ScopeStack::new();
    let mut symbols: Vec<Symbol> = Vec::new();
    for (line_number, line) in LinesWithEndings::from(text).enumerate() {
        if line.len() > 10_000 {
            continue;
        }
        let Ok(operations) = state.parse_line(line, syntaxes) else {
            continue;
        };
        let mut cursor = 0;
        let mut pending: Option<(usize, &'static str)> = None; // (start in line, kind) of the name being read
        let flush = |start: usize, end: usize, kind: &'static str, symbols: &mut Vec<Symbol>| {
            let name = line[start..end].trim();
            if !name.is_empty() {
                symbols.push(Symbol { name: name.to_owned(), kind, line: line_number });
            }
        };
        for (index, operation) in operations {
            // The text from `cursor` to `index` has the scopes in force before this operation.
            let kind = scopes.scopes.iter().rev().find_map(|scope| kind_of(*scope));
            match (kind, pending) {
                (Some(kind), None) => pending = Some((cursor, kind)),
                (Some(_), Some(_)) => {}
                (None, Some((start, kind))) => {
                    flush(start, cursor, kind, &mut symbols);
                    pending = None;
                }
                (None, None) => {}
            }
            let _ = scopes.apply(&operation);
            cursor = index;
        }
        let kind = scopes.scopes.iter().rev().find_map(|scope| kind_of(*scope));
        match (kind, pending) {
            (Some(kind), None) => flush(cursor, line.trim_end().len().max(cursor), kind, &mut symbols),
            (Some(_), Some((start, kind))) => flush(start, line.trim_end().len().max(start), kind, &mut symbols),
            (None, Some((start, kind))) => flush(start, cursor, kind, &mut symbols),
            (None, None) => {}
        }
    }
    // A name can arrive in pieces on one line; keep the first piece of each definition.
    symbols.dedup_by(|later, earlier| later.line == earlier.line && later.kind == earlier.kind && earlier.name.contains(&later.name));
    symbols
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(symbols: &[Symbol]) -> Vec<(&str, &str, usize)> {
        symbols.iter().map(|symbol| (symbol.name.as_str(), symbol.kind, symbol.line)).collect()
    }

    #[core::prelude::v1::test]
    fn rust_definitions_are_found() {
        let text = "use std::io;\n\nstruct Point { x: i32 }\n\nenum Shape { A, B }\n\ntrait Draw { fn draw(&self); }\n\nimpl Point {\n    fn new() -> Self { Point { x: 0 } }\n}\n\nfn main() {\n    let p = Point::new();\n    println!(\"{}\", p.x);\n}\n";
        let found = extract("rs", text);
        let found = names(&found);
        assert!(found.contains(&("Point", "struct", 2)), "{found:?}");
        assert!(found.contains(&("Shape", "enum", 4)), "{found:?}");
        assert!(found.contains(&("Draw", "trait", 6)), "{found:?}");
        assert!(found.contains(&("new", "function", 9)), "{found:?}");
        assert!(found.contains(&("main", "function", 12)), "{found:?}");
        assert!(!found.iter().any(|(name, _, line)| *name == "println" || *line == 13), "calls are not definitions: {found:?}");
    }

    #[core::prelude::v1::test]
    fn c_and_python_definitions_are_found() {
        let c = extract("c", "#include <stdio.h>\nstatic int add(int a, int b) {\n  return a + b;\n}\nint main(void) {\n  return add(1, 2);\n}\n");
        let c = names(&c);
        assert!(c.contains(&("add", "function", 1)), "{c:?}");
        assert!(c.contains(&("main", "function", 4)), "{c:?}");
        assert_eq!(c.iter().filter(|(name, _, _)| *name == "add").count(), 1, "the call is not a definition: {c:?}");

        let py = extract("py", "import os\n\nclass Foo(Base):\n    def bar(self, x):\n        return helper(x)\n\ndef helper(y):\n    return y\n");
        let py = names(&py);
        assert!(py.contains(&("Foo", "class", 2)), "{py:?}");
        assert!(py.contains(&("bar", "function", 3)), "{py:?}");
        assert!(py.contains(&("helper", "function", 6)), "{py:?}");
    }

    #[core::prelude::v1::test]
    fn markdown_headings_and_unknown_languages() {
        let md = extract("md", "# Title\n\ntext\n\n## Second part\n");
        let md = names(&md);
        assert!(md.iter().any(|(name, kind, line)| name.contains("Title") && *kind == "heading" && *line == 0), "{md:?}");
        assert!(md.iter().any(|(name, _, line)| name.contains("Second") && *line == 4), "{md:?}");
        assert!(extract("definitely-unknown", "fn main() {}").is_empty());
        assert!(extract("rs", "").is_empty());
    }

    #[core::prelude::v1::test]
    fn a_file_over_the_limit_is_not_scanned() {
        let text = "fn a() {}\n".repeat(MAX_SYMBOL_BYTES / 10 + 10);
        assert!(extract("rs", &text).is_empty());
    }
}
