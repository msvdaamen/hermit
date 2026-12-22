//! Checks that what the user wrote stays out of the log. The only test here:
//! others that run beside it could turn off what it listens to.

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyView, AppContext as _, ClipboardItem, Context, IntoElement, ParentElement as _, Render,
    Styled as _, Subscription, TestAppContext, Window, WindowOptions, div,
};
use hermit_ai::{ErrorKind, FakeAi};
use hermit_selection::{Reading, Reason, Replacement, set_replacement_for_test};
use hermit_writing::FIX_SPELLING_AND_GRAMMAR;

/// The log so far.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Shows the command's page, and closes when that asks for it.
struct Launcher {
    page: AnyView,
    _events: Subscription,
}

impl Render for Launcher {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.page.clone())
    }
}

/// Runs the command, and presses Enter on what it shows until it closes.
fn run(cx: &mut TestAppContext, ai: &FakeAi, answer: Result<&str, ErrorKind>, reading: Reading) {
    // Text from the clipboard has to be agreed to first.
    let presses = if reading == Reading::Nothing { 2 } else { 1 };
    ai.set_answer(answer);
    let (window, _) = cx.update(|cx| {
        hermit_selection::init_for_test(reading, cx);
        let failed = Replacement::NotReplaced {
            reason: Reason::Failed,
            is_copied: true,
        };
        set_replacement_for_test(failed, cx);
        cx.write_to_clipboard(ClipboardItem::new_string("Copied befor.".into()));
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            let page = FIX_SPELLING_AND_GRAMMAR.run(window, cx).unwrap().unwrap();
            let (page, events) = page.into_view(window, cx, |_, window, _| window.remove_window());
            cx.new(|_| Launcher {
                page,
                _events: events,
            })
        })
        .expect("open a window")
    });
    cx.run_until_parked();
    for _ in 0..presses {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
    assert!(cx.update_window(window, |_, _, _| ()).is_err());
}

#[gpui_kit::test]
fn the_text_is_not_logged(cx: &mut TestAppContext) {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    let ai = cx.update(|cx| {
        gpui_kit::init(cx);
        hermit_ui::theme::init(cx);
        hermit_ai::init_for_test(cx)
    });
    ai.set_error_detail("quotes the text");
    let selected = Reading::Text("Teh cat.".into());
    run(cx, &ai, Ok("The cat."), selected.clone());
    run(cx, &ai, Ok("Teh cat."), selected.clone());
    run(cx, &ai, Err(ErrorKind::Other), selected);
    run(cx, &ai, Ok("Copied before."), Reading::Nothing);
    let too_long = Reading::Text("Teh cat.".repeat(10_000));
    run(cx, &ai, Ok("The cat."), too_long);
    assert_eq!(ai.questions().len(), 4);

    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    // It does show what is logged.
    assert!(log.contains("could not replace the selected text"), "{log}");
    for private in ["cat.", "befor", "quotes"] {
        assert!(!log.contains(private), "{private:?} in {log}");
    }
}
