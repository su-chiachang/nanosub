use std::path::PathBuf;

use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::*;

actions!(nanosub, [Save, Quit]);

struct Document {
    editor: Entity<EditorState>,
    path: Option<PathBuf>,
}

impl Document {
    fn new(path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let language = path
            .as_ref()
            .and_then(|path| path.extension())
            .and_then(|extension| extension.to_str())
            .unwrap_or("plaintext")
            .to_owned();
        let text = path
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .unwrap_or_default();
        let editor = cx.new(|cx| {
            let mut state = EditorState::new(window, cx).language(language);
            state.set_value(text, window, cx);
            state
        });
        Self { editor, path }
    }

    fn save(&mut self, _: &Save, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = &self.path else {
            return;
        };
        let text = self.editor.read(cx).value();
        if let Err(error) = std::fs::write(path, text.as_bytes()) {
            eprintln!("failed to save {}: {error}", path.display());
        }
    }
}

impl Render for Document {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .on_action(cx.listener(Self::save))
            .child(Editor::new(&self.editor).h(relative(1.0)).bordered(false))
    }
}

fn main() {
    let path = std::env::args_os().nth(1).map(PathBuf::from);
    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        cx.bind_keys([
            KeyBinding::new("cmd-s", Save, None),
            KeyBinding::new("cmd-q", Quit, None),
        ]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
            cx.new(|cx| Document::new(path.clone(), window, cx))
        })
        .expect("failed to open window");
        cx.activate(true);
    });
}
