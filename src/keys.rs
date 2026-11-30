//! Key bindings per platform. The built-in bindings are written once, as on macOS (Sublime's
//! macOS keys); `keys_for` turns each into the keys used on Windows and Linux: Ctrl where
//! macOS has Cmd, with exceptions where the plain swap would collide with another binding,
//! with gpui's own editor keys there, or with AltGr (Ctrl+Alt) on Windows keyboards.
//! `keymap.json` is not translated: what the user writes is what is bound.

use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Mac,
    Windows,
    Linux,
}

pub const CURRENT: Os = if cfg!(target_os = "macos") {
    Os::Mac
} else if cfg!(windows) {
    Os::Windows
} else {
    Os::Linux
};

/// The modifier most shortcuts use here, for messages: `cmd` on macOS, `ctrl` elsewhere.
pub const PRIMARY: &str = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };

/// macOS keys whose Windows and Linux keys are not the plain Cmd-to-Ctrl swap. None leaves
/// the command without keys there (it stays in the command palette).
const OTHER_KEYS: &[(&str, Option<&str>)] = &[
    // ctrl-g is Goto Line.
    ("cmd-g", Some("f3")),
    ("cmd-shift-g", Some("shift-f3")),
    ("ctrl-cmd-g", Some("alt-f3")),
    ("cmd-alt-g", None),
    // ctrl-shift-f is Find in Project.
    ("ctrl-cmd-shift-f", Some("shift-f11")),
    // Swapping lines takes ctrl-shift-up/down; the editor adds cursors with ctrl-alt-up/down
    // (Windows) or shift-alt-up/down (Linux) by itself.
    ("ctrl-cmd-up", Some("ctrl-shift-up")),
    ("ctrl-cmd-down", Some("ctrl-shift-down")),
    ("ctrl-shift-up", None),
    ("ctrl-shift-down", None),
    // The editor binds ctrl-. itself, and ctrl-, opens the settings.
    ("ctrl-.", Some("ctrl-k ctrl-.")),
    ("ctrl-,", Some("ctrl-k ctrl-,")),
    // The editor's own Replace key there.
    ("cmd-alt-f", Some("ctrl-h")),
    ("cmd-shift-]", Some("ctrl-pagedown")),
    ("cmd-shift-[", Some("ctrl-pageup")),
    // Ctrl+Alt is AltGr on many Windows keyboards, which types characters; these stay in
    // the palette. Layouts and moving tabs between groups too: shifted digits are reported
    // differently per keyboard layout.
    ("cmd-alt-s", None),
    // Shift with a sign arrives as the shifted sign (ctrl-? for ctrl-shift-/), per layout.
    ("cmd-alt-/", None),
    ("cmd-alt-1", None),
    ("cmd-alt-2", None),
    ("cmd-alt-3", None),
    ("cmd-alt-5", None),
    ("cmd-alt-8", None),
    ("cmd-alt-9", None),
    ("ctrl-alt-1", None),
    ("ctrl-alt-2", None),
    ("ctrl-alt-3", None),
    ("ctrl-alt-4", None),
    // Hiding the app is a macOS thing, and ctrl-h is Replace.
    ("cmd-h", None),
    ("cmd-alt-h", None),
    // The large-file viewer: Windows and Linux line and file keys.
    ("cmd-up", Some("ctrl-home")),
    ("cmd-down", Some("ctrl-end")),
    ("cmd-shift-up", Some("ctrl-shift-home")),
    ("cmd-shift-down", Some("ctrl-shift-end")),
    ("cmd-shift-left", Some("shift-home")),
    ("cmd-shift-right", Some("shift-end")),
    ("shift-home", None),
    ("shift-end", None),
];

/// The keys on `os` of a binding written for macOS; None when it has none there.
fn translate(mac: &'static str, os: Os) -> Option<Cow<'static, str>> {
    if os == Os::Mac {
        return Some(Cow::Borrowed(mac));
    }
    if let Some((_, other)) = OTHER_KEYS.iter().find(|(keys, _)| *keys == mac) {
        return other.map(Cow::Borrowed);
    }
    if !mac.contains("cmd") {
        return Some(Cow::Borrowed(mac));
    }
    let swapped: Vec<String> = mac
        .split(' ')
        .map(|stroke| {
            let parts: Vec<&str> = stroke.split('-').collect();
            assert!(!(parts.contains(&"cmd") && parts.contains(&"ctrl")), "{mac} holds both ctrl and cmd: list it in OTHER_KEYS");
            parts.iter().map(|part| if *part == "cmd" { "ctrl" } else { part }).collect::<Vec<_>>().join("-")
        })
        .collect();
    Some(Cow::Owned(swapped.join(" ")))
}

/// The keys for a binding on `os`, as gpui wants them: 'static. Called once per binding at
/// start-up, so the few translated strings it leaks live as long as the app does anyway.
pub fn keys_for(mac: &'static str, os: Os) -> Option<&'static str> {
    translate(mac, os).map(|keys| match keys {
        Cow::Borrowed(keys) => keys,
        Cow::Owned(keys) => &*Box::leak(keys.into_boxed_str()),
    })
}

/// The keys to show next to a command in the palette on this platform.
pub fn shown(mac: &'static str) -> String {
    if mac.is_empty() { String::new() } else { translate(mac, CURRENT).map(Cow::into_owned).unwrap_or_default() }
}

/// Whether this keystroke is the editor's "add a cursor above or below" on `os` (gpui's own
/// bindings: cmd-alt on macOS, ctrl-alt on Windows, shift-alt on Linux).
pub fn adds_cursor(os: Os, key: &str, control: bool, alt: bool, shift: bool, platform: bool) -> bool {
    let held = match os {
        Os::Mac => platform && alt,
        Os::Windows => control && alt,
        Os::Linux => shift && alt,
    };
    held && matches!(key, "up" | "down")
}

/// The keys gpui's editor (the `Input` context) binds by itself on Windows and Linux, from
/// gpui-base's `input/base/state.rs`. A global binding on one of these never reaches a
/// focused editor.
#[cfg(test)]
pub const EDITOR_KEYS: &[&str] = &[
    "ctrl-backspace", "ctrl-delete", "ctrl-]", "ctrl-[", "ctrl-home", "ctrl-end", "ctrl-shift-home", "ctrl-shift-end",
    "ctrl-shift-left", "ctrl-shift-right", "ctrl-a", "ctrl-c", "ctrl-x", "ctrl-v", "ctrl-left", "ctrl-right", "ctrl-z",
    "ctrl-y", "ctrl-.", "ctrl-f", "ctrl-h", "ctrl-alt-up", "ctrl-alt-down", "shift-alt-up", "shift-alt-down",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn cmd_becomes_ctrl_except_where_listed() {
        assert_eq!(keys_for("cmd-s", Os::Windows), Some("ctrl-s"));
        assert_eq!(keys_for("cmd-k cmd-u", Os::Linux), Some("ctrl-k ctrl-u"));
        assert_eq!(keys_for("cmd-shift-p", Os::Windows), Some("ctrl-shift-p"));
        assert_eq!(keys_for("f5", Os::Windows), Some("f5"));
        assert_eq!(keys_for("ctrl-g", Os::Linux), Some("ctrl-g"));
        assert_eq!(keys_for("cmd-g", Os::Windows), Some("f3"));
        assert_eq!(keys_for("cmd-h", Os::Windows), None);
        assert_eq!(keys_for("cmd-g", Os::Mac), Some("cmd-g"));
    }

    #[core::prelude::v1::test]
    fn the_listed_keys_are_valid_and_have_no_cmd() {
        for (mac, other) in OTHER_KEYS {
            assert!(mac.split(' ').all(|key| gpui_kit::Keystroke::parse(key).is_ok()), "{mac}");
            if let Some(other) = other {
                assert!(!other.contains("cmd"), "{other}");
                assert!(other.split(' ').all(|key| gpui_kit::Keystroke::parse(key).is_ok()), "{other}");
            }
        }
        assert_eq!(OTHER_KEYS.iter().map(|(mac, _)| mac).collect::<std::collections::HashSet<_>>().len(), OTHER_KEYS.len(), "each listed once");
    }

    #[core::prelude::v1::test]
    fn adding_cursors_follows_the_platform() {
        assert!(adds_cursor(Os::Mac, "up", false, true, false, true));
        assert!(adds_cursor(Os::Windows, "down", true, true, false, false));
        assert!(adds_cursor(Os::Linux, "up", false, true, true, false));
        assert!(!adds_cursor(Os::Windows, "up", false, true, false, true));
    }
}
