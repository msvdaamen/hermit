//! Tries reading and replacing the text selected in another app, by hand:
//!
//! ```sh
//! cargo run -p hermit-selection --example replace
//! ```
//!
//! Select some text in another app within the five seconds this waits. It then
//! notes that app and opens a window with the text. Enter replaces the text
//! with itself in capitals, and Escape leaves it alone. What came of it is
//! printed.
//!
//! On Linux, this is Hermit to the desktop: the permission it is given is the
//! one Hermit will use, and without an installed package, the `.desktop` entry
//! of Hermit points here until Hermit starts again.

use std::time::Duration;

use gpui_kit::*;
use hermit_selection::Reading;

actions!(replace, [Confirm, Cancel]);

const CONTEXT: &str = "Replace";

/// Time to go to another app and select something there.
const DELAY: Duration = Duration::from_secs(5);

fn main() {
    // Shows what the crate logs, such as why the text was not replaced.
    tracing_subscriber::fmt()
        .with_env_filter("hermit_selection=debug,hermit_desktop=debug")
        .init();
    gpui_kit::application().run(|cx| {
        gpui_kit::init(cx);
        // The window closes before the text is replaced, and that has to go on.
        cx.set_quit_mode(QuitMode::Explicit);
        cx.bind_keys([
            KeyBinding::new("enter", Confirm, Some(CONTEXT)),
            KeyBinding::new("escape", Cancel, Some(CONTEXT)),
        ]);
        println!("Select some text in another app, and stay there…");
        cx.spawn(async move |cx| {
            cx.background_executor().timer(DELAY).await;
            cx.update(|cx| {
                hermit_selection::note_source(cx);
                open(cx);
            });
        })
        .detach();
    });
}

/// Opens the window as Hermit opens the launcher, so focus moves the same way.
fn open(cx: &mut App) {
    #[cfg(target_os = "linux")]
    {
        use gpui_kit::layer_shell::{KeyboardInteractivity, Layer, LayerShellOptions};

        let kind = WindowKind::LayerShell(LayerShellOptions {
            namespace: "hermit".to_owned(),
            layer: Layer::Overlay,
            keyboard_interactivity: KeyboardInteractivity::Exclusive,
            ..LayerShellOptions::default()
        });
        match open_as(kind, cx) {
            Ok(()) => return,
            Err(error) => println!("No layer shell, so using a popup window: {error:#}"),
        }
    }
    open_as(WindowKind::PopUp, cx).expect("open a window");
}

fn open_as(kind: WindowKind, cx: &mut App) -> Result<()> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(480.), px(240.)), cx)),
        titlebar: None,
        kind,
        app_id: Some("dev.hermit.Hermit".to_owned()),
        ..WindowOptions::default()
    };
    gpui_kit::open_window(options, cx, |window, cx| {
        cx.new(|cx| Launcher::new(window, cx))
    })?;
    Ok(())
}

/// Stands in for the launcher with a page open.
struct Launcher {
    /// `None` until the app has answered.
    reading: Option<Reading>,
    focus_handle: FocusHandle,
    _read: Task<()>,
}

impl Launcher {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let read = cx.spawn(async move |this, cx| {
            let reading = cx.update(|cx| hermit_selection::read(cx)).await;
            this.update(cx, |this, cx| {
                this.reading = Some(reading);
                cx.notify();
            })
            .ok();
        });
        Self {
            reading: None,
            focus_handle,
            _read: read,
        }
    }

    fn confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Reading::Text(text)) = &self.reading else {
            return;
        };
        let replaced = hermit_selection::replace(text.to_uppercase(), cx);
        cx.spawn(async move |_, cx| {
            println!("Outcome: {:?}", replaced.await);
            cx.update(|cx| cx.quit());
        })
        .detach();
        window.remove_window();
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.quit();
    }
}

impl Render for Launcher {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (heading, text) = match &self.reading {
            None => ("Reading the selected text…", ""),
            Some(Reading::Text(text)) => {
                ("Enter replaces this with capitals, Escape quits", &**text)
            }
            Some(Reading::Nothing) => ("Nothing is selected. Escape quits", ""),
            Some(Reading::NotAllowed) => (
                "Allow this under Privacy & Security → Accessibility. Escape quits",
                "",
            ),
        };
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::cancel))
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .bg(rgb(0x202124))
            .text_color(rgb(0xffffff))
            .child(heading)
            .child(div().overflow_hidden().child(text.to_owned()))
    }
}
