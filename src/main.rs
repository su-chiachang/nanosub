use std::path::PathBuf;
use std::time::Instant;

use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::*;

actions!(nanosub, [Save, Quit]);

const BENCH_FRAMES: usize = 600;
const BENCH_SCROLL_PIXELS: f64 = 40.0;

struct ScrollBench {
    last_frame: Option<Instant>,
    frame_milliseconds: Vec<f64>,
}

impl ScrollBench {
    fn report(&self) {
        let mut sorted = self.frame_milliseconds.clone();
        sorted.sort_by(f64::total_cmp);
        let percentile = |fraction: f64| sorted[((sorted.len() - 1) as f64 * fraction) as usize];
        let median = percentile(0.5);
        let slow_frames = sorted.iter().filter(|value| **value > median * 1.5).count();
        println!(
            "scroll bench: {} frames, median {:.2} ms, p95 {:.2} ms, p99 {:.2} ms, max {:.2} ms, frames slower than 1.5x median: {}",
            sorted.len(),
            median,
            percentile(0.95),
            percentile(0.99),
            sorted[sorted.len() - 1],
            slow_frames
        );
    }
}

struct Document {
    editor: Entity<EditorState>,
    path: Option<PathBuf>,
    bench: Option<ScrollBench>,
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
        let bench = std::env::var_os("NANOSUB_BENCH_SCROLL").map(|_| ScrollBench {
            last_frame: None,
            frame_milliseconds: Vec::new(),
        });
        Self { editor, path, bench }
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(bench) = &mut self.bench {
            let now = Instant::now();
            if let Some(last_frame) = bench.last_frame {
                bench
                    .frame_milliseconds
                    .push(now.duration_since(last_frame).as_secs_f64() * 1000.0);
            }
            bench.last_frame = Some(now);
            if bench.frame_milliseconds.len() >= BENCH_FRAMES {
                bench.report();
                cx.quit();
            } else {
                self.editor
                    .update(cx, |editor, cx| editor.scroll_by_y_f64(-BENCH_SCROLL_PIXELS, cx));
                window.request_animation_frame();
            }
        }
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
