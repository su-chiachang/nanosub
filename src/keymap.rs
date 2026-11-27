//! User key bindings, read from `keymap.json` like Sublime's "Key Bindings - User".
//!
//! The file is a JSON array of `{"keys": "cmd-shift-x", "command": "File: Save"}`. `command`
//! is a title from the command palette (any case), or `null` to unbind the keys. `context` is
//! optional and limits the binding to a key context such as `"Input"`.

use serde_json::Value;

#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub keys: String,
    /// Index into the command table; None unbinds the keys.
    pub command: Option<usize>,
    pub context: Option<String>,
}

/// Reads the entries that are valid and describes each one that is not. `titles` are the
/// command titles in table order; `valid_keys` says whether a key string can be bound.
pub fn parse(text: &str, titles: &[&str], valid_keys: &dyn Fn(&str) -> bool) -> (Vec<Entry>, Vec<String>) {
    let mut entries = Vec::new();
    let mut errors = Vec::new();
    let value: Value = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(error) => return (entries, vec![format!("not valid JSON: {error}")]),
    };
    let Some(items) = value.as_array() else {
        return (entries, vec!["expected a list of bindings".to_owned()]);
    };
    for (number, item) in items.iter().enumerate() {
        let at = number + 1;
        let Some(keys) = item.get("keys").and_then(Value::as_str).map(str::trim).filter(|k| !k.is_empty()) else {
            errors.push(format!("binding {at}: \"keys\" is missing"));
            continue;
        };
        if !valid_keys(keys) {
            errors.push(format!("binding {at}: \"{keys}\" is not a key combination"));
            continue;
        }
        let command = match item.get("command") {
            Some(Value::Null) => None,
            Some(Value::String(title)) => {
                match titles.iter().position(|known| known.eq_ignore_ascii_case(title.trim())) {
                    Some(index) => Some(index),
                    None => {
                        errors.push(format!("binding {at}: no command called \"{title}\""));
                        continue;
                    }
                }
            }
            _ => {
                errors.push(format!("binding {at}: \"command\" must be a command title or null"));
                continue;
            }
        };
        let context = item.get("context").and_then(Value::as_str).map(str::to_owned);
        entries.push(Entry { keys: keys.to_owned(), command, context });
    }
    (entries, errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TITLES: &[&str] = &["File: Save", "File: Open...", "Goto: Line..."];

    fn ok(_: &str) -> bool {
        true
    }

    #[core::prelude::v1::test]
    fn commands_are_found_by_title_in_any_case() {
        let (entries, errors) = parse(r#"[{"keys":"f6","command":"file: save"},{"keys":"f7","command":"Goto: Line...","context":"Input"}]"#, TITLES, &ok);
        assert!(errors.is_empty());
        assert_eq!(entries[0], Entry { keys: "f6".into(), command: Some(0), context: None });
        assert_eq!(entries[1], Entry { keys: "f7".into(), command: Some(2), context: Some("Input".into()) });
    }

    #[core::prelude::v1::test]
    fn null_unbinds() {
        let (entries, errors) = parse(r#"[{"keys":"cmd-s","command":null}]"#, TITLES, &ok);
        assert!(errors.is_empty());
        assert_eq!(entries[0].command, None);
    }

    #[core::prelude::v1::test]
    fn bad_entries_are_reported_and_the_rest_kept() {
        let text = r#"[{"keys":"f6","command":"Nope"},{"command":"File: Save"},{"keys":"zzz!","command":"File: Save"},{"keys":"f8","command":3},{"keys":"f9","command":"File: Open..."}]"#;
        let (entries, errors) = parse(text, TITLES, &|keys| keys != "zzz!");
        assert_eq!(errors.len(), 4);
        assert!(errors[0].contains("binding 1") && errors[0].contains("Nope"));
        assert!(errors[1].contains("binding 2"));
        assert!(errors[2].contains("binding 3"));
        assert!(errors[3].contains("binding 4"));
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].keys, "f9");
    }

    #[core::prelude::v1::test]
    fn broken_json_and_wrong_shape_give_one_error() {
        assert_eq!(parse("[{", TITLES, &ok).1.len(), 1);
        assert_eq!(parse("{}", TITLES, &ok).1, vec!["expected a list of bindings".to_owned()]);
        assert_eq!(parse("[]", TITLES, &ok), (vec![], vec![]));
    }
}
