//! The settings screen (`cmd-,`): every user setting as a switch, list or number, written
//! back to `settings.json` one key at a time through `Nanosub::write_setting`, the same path
//! the theme and font pickers use. The file stays the source of truth; editing it by hand
//! (Preferences: Open Settings File) still works.

use super::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::setting::{
    NumberFieldOptions, SettingField, SettingGroup, SettingItem, SettingPage, Settings as SettingsView,
};

/// Writes one key from inside a setting field's callback, which gets no window: the write
/// runs right after the current event, when the window can be borrowed again.
type Writer = Rc<dyn Fn(&'static str, serde_json::Value, &mut App)>;

impl Nanosub {
    fn setting_writer(&self, window: &Window, cx: &Context<Self>) -> Writer {
        let this = cx.weak_entity();
        let handle = window.window_handle();
        Rc::new(move |key, value, cx: &mut App| {
            let this = this.clone();
            cx.defer(move |cx| {
                handle
                    .update(cx, |_, window, cx| {
                        this.update(cx, |this, cx| this.write_setting(key, value, window, cx)).ok();
                    })
                    .ok();
            });
        })
    }

    pub(super) fn render_settings_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let write = self.setting_writer(window, cx);
        let this = cx.weak_entity();
        // Reads the user settings (not a project's overrides) at render time.
        let read = {
            let this = this.clone();
            move |cx: &App| this.upgrade().map(|entity| entity.read(cx).settings.clone()).unwrap_or_default()
        };
        let switch = |title: &'static str, key: &'static str, get: fn(&Settings) -> bool, default: bool, note: &'static str| {
            let (read, write) = (read.clone(), write.clone());
            let item = SettingItem::new(
                title,
                SettingField::switch(move |cx| get(&read(cx)), move |value, cx| write(key, serde_json::json!(value), cx))
                    .default_value(default),
            );
            if note.is_empty() { item } else { item.description(note) }
        };
        let number = |title: &'static str, key: &'static str, get: fn(&Settings) -> f64, min: f64, max: f64, default: f64, note: &'static str| {
            let (read, write) = (read.clone(), write.clone());
            let item = SettingItem::new(
                title,
                SettingField::number_input(
                    NumberFieldOptions { min, max, step: 1.0 },
                    move |cx| get(&read(cx)),
                    move |value, cx| write(key, serde_json::json!(value.round().clamp(min, max) as u64), cx),
                )
                .default_value(default),
            );
            if note.is_empty() { item } else { item.description(note) }
        };
        let choice = |title: &'static str, key: &'static str, options: Vec<(SharedString, SharedString)>, get: fn(&Settings) -> String, default: &'static str| {
            let (read, write) = (read.clone(), write.clone());
            SettingItem::new(
                title,
                SettingField::dropdown(options, move |cx| get(&read(cx)).into(), move |value, cx| {
                    write(key, serde_json::json!(value.to_string()), cx)
                })
                .default_value(SharedString::from(default)),
            )
        };

        let themes = THEME_CHOICES.iter().map(|(name, label)| (SharedString::from(*name), SharedString::from(*label))).collect();
        let theme_font = cx.theme().mono_font_family.to_string();
        let theme_size = cx.theme().mono_font_size.as_f32() as f64;
        let fonts: Vec<(SharedString, SharedString)> = std::iter::once((SharedString::default(), SharedString::from(format!("Default ({theme_font})"))))
            .chain(self.font_families(cx).iter().map(|(name, mono)| {
                let label = if *mono { format!("{name}  (monospace)") } else { name.clone() };
                (SharedString::from(name.clone()), SharedString::from(label))
            }))
            .collect();
        let font_family = {
            let (read, write) = (read.clone(), write.clone());
            SettingItem::new(
                "Font",
                SettingField::scrollable_dropdown(
                    fonts,
                    move |cx| read(cx).font_family.unwrap_or_default().into(),
                    move |value, cx| {
                        let value = if value.is_empty() { serde_json::Value::Null } else { serde_json::json!(value.to_string()) };
                        write("font_family", value, cx)
                    },
                )
                .default_value(SharedString::default()),
            )
            .description("Monospaced families are marked. The editor and the large-file viewer use it.")
        };
        let font_size = {
            let (read, write, reset_read, reset_write) = (read.clone(), write.clone(), read.clone(), write.clone());
            SettingItem::new(
                "Font size",
                SettingField::number_input(
                    NumberFieldOptions { min: 6.0, max: 72.0, step: 1.0 },
                    move |cx| read(cx).font_size.map_or(theme_size, f64::from),
                    move |value, cx| write("font_size", serde_json::json!(value.round().clamp(6.0, 72.0) as u64), cx),
                )
                .on_reset(move |cx| reset_read(cx).font_size.is_some(), move |_, cx| reset_write("font_size", serde_json::Value::Null, cx)),
            )
            .description(format!("{0}-= and {0}-- step it; reset goes back to the theme's size.", keys::PRIMARY))
        };

        let rulers = {
            let (read, write) = (read.clone(), write.clone());
            SettingItem::new(
                "Rulers",
                SettingField::input(
                    move |cx| read(cx).rulers.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ").into(),
                    move |text: SharedString, cx| write("rulers", serde_json::json!(rulers_from_text(&text)), cx),
                )
                .default_value(SharedString::default()),
            )
            .description("Columns for vertical lines, such as 80, 120. Empty for none.")
        };

        let pages = vec![
            SettingPage::new("Appearance").default_open(true).groups([
                SettingGroup::new().title("Theme").items([
                    choice("Theme", "theme", themes, |s| s.theme.clone(), "light")
                        .description("System follows the macOS appearance. A theme_file colour scheme still overrides the mode it defines."),
                ]),
                SettingGroup::new().title("Text").items([font_family, font_size]),
                SettingGroup::new().title("Window").items([
                    switch("Line numbers", "line_numbers", |s| s.line_numbers, true, ""),
                    switch("Show white space", "show_whitespace", |s| s.show_whitespace, false, ""),
                    switch("Minimap", "minimap", |s| s.minimap, false, "View: Toggle Minimap changes it for this session only."),
                    switch("Sidebar on the right", "sidebar_on_right", |s| s.sidebar_on_right, false, ""),
                    switch("Open tabs after the current one", "open_tabs_after_current", |s| s.open_tabs_after_current, true, "Off puts new tabs at the end of the tab bar."),
                    switch("Highlight the current line", "highlight_line", |s| s.highlight_line, true, ""),
                    switch("Highlight matches of the selection", "match_selection", |s| s.match_selection, true, "Other places where the word at the cursor, or the selected text, appears."),
                    rulers,
                ]),
            ]),
            SettingPage::new("Editing").default_open(true).groups([
                SettingGroup::new().title("Indentation").items([
                    number("Tab size", "tab_size", |s| s.tab_size as f64, 1.0, 16.0, 4.0, ""),
                    switch("Indent with spaces", "translate_tabs_to_spaces", |s| s.translate_tabs_to_spaces, true, ""),
                    switch("Detect indentation", "detect_indentation", |s| s.detect_indentation, true, "Guess each file's indentation when it is opened."),
                ]),
                SettingGroup::new().title("Typing").items([
                    switch("Word wrap", "word_wrap", |s| s.word_wrap, false, ""),
                    switch("Word completion", "auto_complete", |s| s.auto_complete, true, "Applies to tabs opened afterwards."),
                    switch("Change markers", "mini_diff", |s| s.mini_diff, true, "Gutter marks for lines changed since the last save; applies to tabs opened afterwards."),
                    switch("Vi mode", "vi_mode", |s| s.vi_mode, false, "Select an English input source to use it."),
                ]),
            ]),
            SettingPage::new("Files").default_open(true).groups([
                SettingGroup::new().title("Saving").items([
                    switch("Trim trailing white space", "trim_trailing_white_space_on_save", |s| s.trim_trailing_white_space_on_save, false, ""),
                    switch("Newline at end of file", "ensure_newline_at_eof_on_save", |s| s.ensure_newline_at_eof_on_save, false, ""),
                    choice(
                        "Default line ending",
                        "default_line_ending",
                        vec![("lf".into(), "LF (Unix, macOS)".into()), ("crlf".into(), "CRLF (Windows)".into())],
                        |s| s.default_line_ending.to_lowercase(),
                        "lf",
                    )
                    .description("For new and empty files."),
                    switch("Restore the session", "hot_exit", |s| s.hot_exit, true, "Off: quitting asks about unsaved tabs and the next start is empty."),
                ]),
                SettingGroup::new().title("Large files").items([
                    number("Large-file viewer from (MB)", "large_file_threshold_mb", |s| s.large_file_threshold_mb as f64, 0.0, 1_000_000.0, 16.0, "Files this size or larger open read-only in the memory-mapped viewer; 0 turns it off."),
                    switch("Parallel first parse", "parallel_parse", |s| s.parallel_parse, true, "Colours large files about five times faster for about 35 MB more memory."),
                ]),
            ]),
        ];

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(16.0))
            .py(px(10.0))
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("Settings"))
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(Button::new("settings-open-file").outline().label("Open settings.json").on_click(cx.listener(
                        |this, _, window, cx| this.open_settings_file(&OpenSettingsFile, window, cx),
                    )))
                    .child(Button::new("settings-done").primary().label("Done").on_click(cx.listener(
                        |this, _, window, cx| this.close_settings(&CloseSettings, window, cx),
                    ))),
            );
        div()
            .id("settings-screen")
            .key_context("SettingsScreen")
            .track_focus(&self.settings_focus)
            .on_action(cx.listener(|this, _: &gpui_kit::component::input::Escape, window, cx| {
                this.close_settings(&CloseSettings, window, cx)
            }))
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(header)
            .child(div().flex_1().min_h_0().child(SettingsView::new("nanosub-settings").pages(pages)))
            .into_any_element()
    }
}
