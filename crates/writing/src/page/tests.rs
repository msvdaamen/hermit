//! The whole flow, with the AI and the other apps played by fakes. Closing
//! the window when the page asks for it is the launcher's work, which the
//! tests do here in its place.

use std::time::Duration;

use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, ClipboardItem, SystemNotification, TestAppContext,
    WeakEntity, Window, WindowOptions,
};
use hermit_ai::{ErrorKind, FakeAi, Provider};
use hermit_search::PageEvent;
use hermit_selection::{Reading, Reason, Replacement, replaced_for_test, set_replacement_for_test};

use super::{COPY_SHORTCUT, Content, CorrectionPage, DONE, RELEASE_TIMEOUT, WAITING};
use crate::correction::MAX_LENGTH;

const TEXT: &str = "Teh cat.";
const CORRECTED: &str = "The cat.";
const COPIED: &str = "Copied befor.";

const SELECTION_RESULT: &str =
    "Corrected the selected text. Enter replaces it with this, Escape leaves it as it is.";
const CLIPBOARD_RESULT: &str = "Corrected the text on the clipboard. Enter copies this and closes \
     Hermit, Escape leaves it as it is.";

const QUESTION: &str = "This is the text on the clipboard. Enter sends it to Claude to correct, \
     Escape goes back without sending it.";

/// Copies the result, as the page's button does.
const COPY: &str = if cfg!(target_os = "macos") {
    "cmd-shift-c"
} else {
    "ctrl-shift-c"
};

/// How long the AI takes to answer when a test wants to do something first.
const DELAY: Duration = Duration::from_secs(3);

struct Test<'a> {
    cx: &'a mut TestAppContext,
    window: AnyWindowHandle,
    page: WeakEntity<CorrectionPage>,
    ai: FakeAi,
}

impl<'a> Test<'a> {
    /// Opens the page with `reading` selected, `copied` on the clipboard, and
    /// an AI that `set_up` prepares, and waits for as long as nothing takes
    /// time.
    fn open(
        reading: Reading,
        copied: Option<&str>,
        cx: &'a mut TestAppContext,
        set_up: impl FnOnce(&FakeAi, &mut App),
    ) -> Self {
        let ai = cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_app_identity("dev.hermit.Test", "Test");
            hermit_ui::theme::init(cx);
            hermit_selection::init_for_test(reading, cx);
            let ai = hermit_ai::init_for_test(cx);
            ai.set_answer(Ok(CORRECTED));
            set_up(&ai, cx);
            if let Some(copied) = copied {
                cx.write_to_clipboard(ClipboardItem::new_string(copied.into()));
            }
            ai
        });
        let (window, page) = cx.update(|cx| {
            let (window, page) =
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    cx.new(|cx| CorrectionPage::new(window, cx))
                })
                .expect("open a window");
            window
                .update(cx, |_, window, cx| {
                    window.activate_window();
                    let close = |_, event: &PageEvent, window: &mut Window, _: &mut App| {
                        assert_eq!(*event, PageEvent::Close);
                        window.remove_window();
                    };
                    window.subscribe(&page, cx, close).detach();
                })
                .expect("the window is open");
            (window, page.downgrade())
        });
        let mut test = Self {
            cx,
            window,
            page,
            ai,
        };
        test.settle();
        test
    }

    /// Opens the page on [`TEXT`], selected, with [`COPIED`] on the clipboard.
    fn open_selected(cx: &'a mut TestAppContext, set_up: impl FnOnce(&FakeAi, &mut App)) -> Self {
        Self::open(Reading::Text(TEXT.into()), Some(COPIED), cx, set_up)
    }

    fn settle(&mut self) {
        self.cx.run_until_parked();
        // Fails when the window has closed.
        self.cx
            .update_window(self.window, |_, window, cx| window.render_frame(cx))
            .ok();
    }

    fn pass(&mut self, time: Duration) {
        self.cx.executor().advance_clock(time);
        self.settle();
    }

    fn act(&mut self, act: impl FnOnce(&mut Window, &mut App)) {
        self.cx
            .update_window(self.window, |_, window, cx| act(window, cx))
            .expect("the window is open");
        self.settle();
    }

    /// Presses Enter and lets go of it.
    fn enter(&mut self) {
        self.act(|window, cx| window.press("enter", cx));
    }

    /// Presses Enter, or repeats it as a key that is held does.
    fn enter_down(&mut self, is_held: bool) {
        self.act(|window, cx| window.key_down("enter", is_held, cx));
    }

    fn enter_up(&mut self) {
        self.act(|window, cx| window.key_up("enter", cx));
    }

    fn has(&mut self, id: &'static str) -> bool {
        self.cx
            .update_window(self.window, |_, window, _| window.try_find(id).is_some())
            .expect("the window is open")
    }

    fn is_open(&mut self) -> bool {
        self.cx.update_window(self.window, |_, _, _| ()).is_ok()
    }

    fn label(&mut self, id: &'static str) -> Option<String> {
        self.cx
            .update_window(self.window, |_, window, _| {
                window
                    .try_find(id)
                    .and_then(|element| element.label().map(str::to_owned))
            })
            .expect("the window is open")
    }

    fn message(&mut self) -> String {
        self.label("correction-message").expect("a message")
    }

    fn status(&mut self) -> Option<String> {
        self.label("correction-status")
    }

    /// The text that can be read and scrolled.
    fn shown_text(&mut self) -> String {
        let page = self.page.upgrade().expect("the page is open");
        self.cx.read_entity(&page, |page, cx| match &page.content {
            Content::Asking { shown, .. } | Content::Corrected { shown, .. } => {
                shown.read(cx).value().to_string()
            }
            _ => panic!("no text is shown"),
        })
    }

    fn clipboard(&mut self) -> Option<String> {
        self.cx.read_from_clipboard().and_then(|item| item.text())
    }

    fn replaced(&mut self) -> Vec<String> {
        self.cx.update(|cx| replaced_for_test(cx))
    }

    /// What the AI was given to correct.
    fn asked(&self) -> Vec<String> {
        let questions = self.ai.questions();
        questions.iter().map(|q| q.text().to_owned()).collect()
    }

    fn notifications(&self) -> Vec<SystemNotification> {
        self.cx.shown_system_notifications()
    }

    /// Checks that neither the selected text nor the clipboard was touched.
    #[track_caller]
    fn assert_untouched(&mut self) {
        assert!(self.replaced().is_empty());
        assert_eq!(self.clipboard().as_deref(), Some(COPIED));
        assert!(self.notifications().is_empty());
    }
}

#[gpui_kit::test]
fn enter_puts_the_corrected_text_in_place_of_the_selected(cx: &mut TestAppContext) {
    let mut test = Test::open_selected(cx, |ai, _| ai.set_delay(DELAY));
    assert_eq!(test.asked(), [TEXT]);
    assert_eq!(test.message(), "Claude is correcting the selected text…");
    assert_eq!(test.status().as_deref(), Some(WAITING));

    test.pass(DELAY);
    assert_eq!(test.status().as_deref(), Some(SELECTION_RESULT));
    test.assert_untouched();

    // The text has the keyboard, and shows the result: it can be copied from.
    let keys = if cfg!(target_os = "macos") {
        ["cmd-a", "cmd-c"]
    } else {
        ["ctrl-a", "ctrl-c"]
    };
    test.cx
        .update_window(test.window, |_, window, cx| {
            window.input("x", cx);
            for key in keys {
                window.press(key, cx);
            }
        })
        .unwrap();
    assert_eq!(test.clipboard().as_deref(), Some(CORRECTED));

    test.enter();
    assert!(!test.is_open());
    assert_eq!(test.replaced(), [CORRECTED]);
    // The user sees that it worked.
    assert!(test.notifications().is_empty());
}

#[gpui_kit::test]
fn the_space_and_line_breaks_of_the_text_are_kept(cx: &mut TestAppContext) {
    let selected = Reading::Text("  Teh cat.\r\nTeh dog.\r\n".into());
    let mut test = Test::open(selected, None, cx, |ai, _| {
        ai.set_answer(Ok("The cat.\nThe dog."));
    });
    assert_eq!(test.asked(), ["Teh cat.\nTeh dog."]);
    test.enter();
    assert_eq!(test.replaced(), ["  The cat.\r\nThe dog.\r\n"]);
}

#[gpui_kit::test]
fn the_clipboard_is_used_when_nothing_is_selected(cx: &mut TestAppContext) {
    let mut test = Test::open(Reading::Nothing, Some(COPIED), cx, |ai, _| {
        ai.set_delay(DELAY);
    });
    // It may be a password, so it goes nowhere yet.
    assert_eq!(test.status().as_deref(), Some(QUESTION));
    assert_eq!(test.shown_text(), COPIED);
    assert!(!test.has("copy-correction"));
    test.pass(DELAY);
    assert!(test.asked().is_empty());

    // What the user saw is sent, whatever is on the clipboard by now.
    test.cx
        .write_to_clipboard(ClipboardItem::new_string("hunter2".into()));
    test.enter();
    assert_eq!(test.asked(), [COPIED]);
    assert_eq!(
        test.message(),
        "Claude is correcting the text on the clipboard…"
    );
    test.pass(DELAY);
    assert_eq!(test.status().as_deref(), Some(CLIPBOARD_RESULT));
    assert_eq!(test.shown_text(), CORRECTED);
    assert_eq!(test.clipboard().as_deref(), Some("hunter2"));

    // There is nothing to replace, so the result is only copied.
    test.enter();
    assert!(!test.is_open());
    assert_eq!(test.clipboard().as_deref(), Some(CORRECTED));
    assert!(test.replaced().is_empty());
}

#[gpui_kit::test]
fn the_enter_that_ran_the_command_sends_nothing(cx: &mut TestAppContext) {
    let mut test = Test::open(Reading::Nothing, Some(COPIED), cx, |_, _| ());
    test.enter_down(true);
    test.enter_down(true);
    test.enter_up();
    assert_eq!(test.status().as_deref(), Some(QUESTION));
    assert!(test.asked().is_empty());

    // The one that sends the text may be held for longer than that takes.
    test.enter_down(false);
    test.enter_down(true);
    assert_eq!(test.status().as_deref(), Some(CLIPBOARD_RESULT));
    test.enter_up();
    assert!(test.is_open());
    test.assert_untouched();
}

#[gpui_kit::test]
fn leaving_the_question_sends_nothing(cx: &mut TestAppContext) {
    let mut test = Test::open(Reading::Nothing, Some(COPIED), cx, |_, _| ());
    test.cx
        .update_window(test.window, |_, window, _| window.remove_window())
        .unwrap();
    test.settle();
    test.pass(DELAY);
    assert!(test.page.upgrade().is_none());
    assert!(test.asked().is_empty());
    test.assert_untouched();
}

#[gpui_kit::test]
fn the_question_names_the_provider_the_user_chose(cx: &mut TestAppContext) {
    let mut test = Test::open(Reading::Nothing, Some(COPIED), cx, |_, cx| {
        let mut settings = hermit_ai::settings(cx).clone();
        settings.set_provider(Provider::OpenAi);
        hermit_ai::set_settings(settings, cx);
    });
    let question = test.status().unwrap();
    assert!(question.contains("sends it to OpenAI"), "{question}");
}

#[gpui_kit::test]
fn the_clipboard_works_without_permission_to_read_other_apps(cx: &mut TestAppContext) {
    let mut test = Test::open(Reading::NotAllowed, Some(COPIED), cx, |_, _| ());
    let status = test.status().unwrap();
    assert!(status.starts_with(QUESTION), "{status}");
    // The user may wonder why it is not the text they selected.
    assert!(status.contains("Accessibility"), "{status}");
    assert!(test.asked().is_empty());
    test.enter();
    let status = test.status().unwrap();
    assert!(status.starts_with(CLIPBOARD_RESULT), "{status}");
    assert!(status.contains("Accessibility"), "{status}");
    test.enter();
    assert_eq!(test.clipboard().as_deref(), Some(CORRECTED));
}

/// Copies the result in each way there is, from the selected text and from
/// text on the clipboard.
#[gpui_kit::test]
fn the_result_can_be_copied(cx: &mut TestAppContext) {
    let ways: [fn(&mut Test); 4] = [
        |test| test.act(|window, cx| window.click("copy-correction", cx)),
        |test| test.act(|window, cx| window.press(COPY, cx)),
        |test| {
            test.act(|window, cx| window.press("tab", cx));
            test.enter();
        },
        |test| {
            test.act(|window, cx| window.press("tab", cx));
            test.act(|window, cx| window.press("space", cx));
        },
    ];
    for reading in [Reading::Text(TEXT.into()), Reading::Nothing] {
        for copy in ways {
            let mut test = Test::open(reading.clone(), Some(COPIED), cx, |_, _| ());
            if reading == Reading::Nothing {
                test.enter();
            }
            assert_eq!(test.clipboard().as_deref(), Some(COPIED));
            copy(&mut test);
            assert!(!test.is_open());
            assert_eq!(test.clipboard().as_deref(), Some(CORRECTED));
            assert!(test.replaced().is_empty());
        }
    }
}

#[gpui_kit::test]
fn enter_replaces_the_text_again_once_focus_has_left_the_copy_button(cx: &mut TestAppContext) {
    let mut test = Test::open_selected(cx, |_, _| ());
    test.act(|window, cx| window.press("tab", cx));
    test.act(|window, cx| window.press("shift-tab", cx));
    test.enter();
    assert_eq!(test.replaced(), [CORRECTED]);
}

#[gpui_kit::test]
fn the_shortcut_copies_only_a_result(cx: &mut TestAppContext) {
    let mut test = Test::open(Reading::Nothing, Some(COPIED), cx, |_, _| ());
    test.act(|window, cx| window.press(COPY, cx));
    assert!(test.is_open());
    test.assert_untouched();
    // It is shown as it is pressed.
    let shown = if cfg!(target_os = "macos") {
        "⌘C"
    } else {
        "Shift+C"
    };
    assert!(COPY_SHORTCUT.ends_with(shown));
}

#[gpui_kit::test]
fn the_page_says_when_there_is_no_text(cx: &mut TestAppContext) {
    for (reading, copied, message) in [
        (Reading::Nothing, None, "No text found."),
        (Reading::Nothing, Some(" \n"), "No text found."),
        (Reading::NotAllowed, Some(""), "Hermit may not read text"),
    ] {
        let mut test = Test::open(reading, copied, cx, |_, _| ());
        let shown = test.message();
        assert!(shown.starts_with(message), "{shown}");
        assert_eq!(test.status().as_deref(), Some(DONE));
        assert!(test.asked().is_empty());
        test.enter();
        assert!(!test.is_open());
    }
}

#[gpui_kit::test]
fn nothing_changes_when_there_is_nothing_to_correct(cx: &mut TestAppContext) {
    // The AI leaves out the space around the text, which is no correction.
    let selected = Reading::Text(" The cat.\r\nThe dog.\n".into());
    let mut test = Test::open(selected, Some(COPIED), cx, |ai, _| {
        ai.set_answer(Ok("The cat.\nThe dog.\n\n"));
    });
    assert_eq!(
        test.message(),
        "There is nothing to correct in the selected text."
    );
    assert_eq!(test.status().as_deref(), Some(DONE));
    test.enter();
    assert!(!test.is_open());
    test.assert_untouched();
}

#[gpui_kit::test]
fn a_text_that_is_too_long_is_not_sent(cx: &mut TestAppContext) {
    let longer = "a".repeat(MAX_LENGTH + 1);
    let mut test = Test::open(Reading::Text(longer.clone()), Some(COPIED), cx, |_, _| ());
    let message = test.message();
    assert!(
        message.starts_with("The selected text is longer than 10,000 characters."),
        "{message}"
    );
    assert!(message.contains("Select a smaller part"), "{message}");
    assert_eq!(test.status().as_deref(), Some(DONE));
    assert!(test.asked().is_empty());
    test.enter();
    test.assert_untouched();

    let test = &mut Test::open(Reading::Nothing, Some(&longer), test.cx, |_, _| ());
    let message = test.message();
    assert!(message.contains("Copy a smaller part"), "{message}");
    assert!(test.asked().is_empty());
}

#[gpui_kit::test]
fn an_error_is_shown_with_its_detail(cx: &mut TestAppContext) {
    let mut test = Test::open_selected(cx, |ai, _| {
        ai.set_answer(Err(ErrorKind::Other));
        ai.set_error_detail("The provider's words.");
    });
    assert_eq!(
        test.message(),
        "Claude could not do this. The provider's words."
    );
    assert_eq!(test.status().as_deref(), Some(DONE));
    test.enter();
    assert!(!test.is_open());
    test.assert_untouched();
}

#[gpui_kit::test]
fn a_missing_key_points_to_the_settings(cx: &mut TestAppContext) {
    let mut test = Test::open_selected(cx, |ai, cx| ai.set_key(Provider::Claude, None, cx));
    assert_eq!(
        test.message(),
        "Add an API key for Claude in Hermit Settings first."
    );
    assert!(test.asked().is_empty());
}

#[gpui_kit::test]
fn leaving_early_changes_nothing(cx: &mut TestAppContext) {
    let mut test = Test::open_selected(cx, |ai, _| ai.set_delay(DELAY));
    assert_eq!(test.asked(), [TEXT]);
    // As when another window takes focus: the launcher closes.
    test.cx
        .update_window(test.window, |_, window, _| window.remove_window())
        .unwrap();
    test.settle();
    // The request goes with the page, which holds its task.
    assert!(test.page.upgrade().is_none());
    test.pass(DELAY);
    test.assert_untouched();
}

#[gpui_kit::test]
fn leaving_a_finished_answer_changes_nothing(cx: &mut TestAppContext) {
    let mut test = Test::open_selected(cx, |_, _| ());
    assert_eq!(test.status().as_deref(), Some(SELECTION_RESULT));
    test.cx
        .update_window(test.window, |_, window, _| window.remove_window())
        .unwrap();
    test.settle();
    test.assert_untouched();
}

#[gpui_kit::test]
fn enter_does_nothing_before_the_text_is_corrected(cx: &mut TestAppContext) {
    let mut test = Test::open_selected(cx, |ai, _| ai.set_delay(DELAY));
    test.enter();
    assert!(test.is_open());
    test.assert_untouched();

    // Nor is it remembered for when it is.
    test.pass(DELAY);
    assert_eq!(test.status().as_deref(), Some(SELECTION_RESULT));
    test.assert_untouched();
}

#[gpui_kit::test]
fn a_held_enter_does_nothing(cx: &mut TestAppContext) {
    let mut test = Test::open_selected(cx, |_, _| ());
    assert_eq!(test.status().as_deref(), Some(SELECTION_RESULT));
    test.enter_down(true);
    test.enter_down(true);
    test.enter_up();
    test.pass(RELEASE_TIMEOUT);
    assert!(test.is_open());
    test.assert_untouched();

    // Let go and pressed again, it counts.
    test.enter();
    assert!(!test.is_open());
    assert_eq!(test.replaced(), [CORRECTED]);
}

#[gpui_kit::test]
fn enter_works_once_it_is_let_go(cx: &mut TestAppContext) {
    let mut test = Test::open_selected(cx, |_, _| ());
    test.enter_down(false);
    // It would type line breaks over the text if Hermit closed now.
    for _ in 0..10 {
        test.pass(RELEASE_TIMEOUT / 2);
        test.enter_down(true);
    }
    assert!(test.is_open());
    test.assert_untouched();
    test.enter_up();
    assert!(!test.is_open());
    assert_eq!(test.replaced(), [CORRECTED]);
}

#[gpui_kit::test]
fn a_lost_release_does_not_leave_enter_dead(cx: &mut TestAppContext) {
    // It works by itself after a while,
    let mut test = Test::open_selected(cx, |_, _| ());
    test.enter_down(false);
    test.pass(RELEASE_TIMEOUT);
    assert!(!test.is_open());
    assert_eq!(test.replaced(), [CORRECTED]);

    // and at once when pressed again.
    let mut test = Test::open_selected(test.cx, |_, _| ());
    test.enter_down(false);
    assert!(test.is_open());
    test.enter_down(false);
    assert!(!test.is_open());
    assert_eq!(test.replaced(), [CORRECTED]);
}

#[gpui_kit::test]
fn a_held_enter_does_not_close_a_message(cx: &mut TestAppContext) {
    let mut test = Test::open_selected(cx, |ai, _| ai.set_answer(Err(ErrorKind::Busy)));
    test.enter_down(true);
    test.enter_up();
    assert!(test.is_open());
    test.enter();
    assert!(!test.is_open());
}

#[gpui_kit::test]
fn the_clipboard_is_as_it_was_after_the_text_was_replaced(cx: &mut TestAppContext) {
    let mut test = Test::open_selected(cx, |_, _| ());
    test.enter();
    test.pass(DELAY);
    assert_eq!(test.replaced(), [CORRECTED]);
    assert_eq!(test.clipboard().as_deref(), Some(COPIED));
}

#[gpui_kit::test]
fn the_user_is_told_when_the_text_was_not_replaced(cx: &mut TestAppContext) {
    for (reason, is_copied) in [
        (Reason::Failed, true),
        (Reason::NotAllowed, true),
        (Reason::Failed, false),
        (Reason::NotAllowed, false),
    ] {
        let replacement = Replacement::NotReplaced { reason, is_copied };
        let mut test = Test::open_selected(cx, |_, cx| set_replacement_for_test(replacement, cx));
        let told = test.notifications().len();
        test.enter();
        assert!(!test.is_open());
        assert!(test.replaced().is_empty());
        let copied = if is_copied { CORRECTED } else { COPIED };
        assert_eq!(test.clipboard().as_deref(), Some(copied));

        let notifications = test.notifications();
        let [notification] = &notifications[told..] else {
            panic!("{notifications:?}");
        };
        assert_eq!(notification.title, "Could not replace the selected text");
        let body = &notification.body;
        assert_eq!(body.contains("ready to paste"), is_copied, "{body}");
        let has_permission = !cfg!(target_os = "windows");
        assert_eq!(
            body.contains("allow it"),
            reason == Reason::NotAllowed && has_permission,
            "{body}"
        );
        // It may stay on the screen, so the text is not in it.
        assert!(!body.contains(CORRECTED));
    }
}
