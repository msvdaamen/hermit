//! macOS backend: the accessibility API, which asks the app itself, and Cmd+V
//! to paste into it.
//!
//! The user has to allow Hermit under System Settings → Privacy & Security →
//! Accessibility; the first read makes macOS ask. Pressing keys in other apps
//! needs the same permission.
//!
//! The accessibility API can also set the selected text, but Chrome, Electron
//! apps and others say they did without doing so, and one that is only slow
//! would get the text twice if Hermit then pasted it. Every app that takes text
//! takes a paste, and can undo it.

mod clipboard;
mod keyboard;

use std::ptr::{self, NonNull};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use gpui_kit::{App, AsyncApp, Task};
use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication, NSWorkspace};
use objc2_application_services::{
    AXError, AXIsProcessTrustedWithOptions, AXUIElement, kAXTrustedCheckOptionPrompt,
};
use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType};

use self::clipboard::Lent;
use crate::replace::{Obstacle, within};
use crate::{Reading, replace};

/// How long an app may take to answer one question, in seconds. The default
/// is six, which is long to wait for an app that hangs.
const ANSWER_TIMEOUT: f32 = 1.;

/// How long to keep asking an app that had to turn its accessibility on first,
/// and how often. Chromium waits two seconds before it does, in case the
/// request is taken back, and then has to describe the page.
const TURN_ON_TIMEOUT: Duration = Duration::from_secs(4);
const TURN_ON_INTERVAL: Duration = Duration::from_millis(250);

/// How long the app must have been in front before it is pasted into. macOS
/// gives its window the keyboard a moment after it closes Hermit's.
const SETTLE_TIME: Duration = Duration::from_millis(50);

/// How long it may take to get at the clipboard, which may wait for the app
/// that copied something last.
const CLIPBOARD_TIMEOUT: Duration = Duration::from_secs(5);

/// What the bundle ids of browsers made from Chromium start with: Chrome and
/// Chromium, Edge, Brave, Vivaldi, Opera and Arc, in every release channel.
const CHROMIUM_BROWSERS: &[&str] = &[
    "com.google.Chrome",
    "org.chromium.Chromium",
    "com.microsoft.edgemac",
    "com.brave.Browser",
    "com.vivaldi.Vivaldi",
    "com.operasoftware.Opera",
    "company.thebrowser.Browser",
];

/// The app that was in front. It keeps its selection, and knows which of its
/// elements has focus, while the launcher is over it.
pub(crate) struct Source {
    pid: i32,
    is_chromium_browser: bool,
}

impl Source {
    /// `None` when that is Hermit itself, such as its settings window.
    pub(crate) fn current() -> Option<Self> {
        let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
        let pid = app.processIdentifier();
        // An app without a process id has -1.
        if pid <= 0 || u32::try_from(pid) == Ok(std::process::id()) {
            return None;
        }
        let bundle_id = app.bundleIdentifier().map(|id| id.to_string());
        Some(Self {
            pid,
            is_chromium_browser: bundle_id.is_some_and(|id| is_chromium_browser(&id)),
        })
    }

    pub(crate) fn read(&self, cx: &App) -> Task<Reading> {
        let (pid, is_chromium_browser) = (self.pid, self.is_chromium_browser);
        // Waits for the other app, so not on the main thread.
        cx.background_executor()
            .spawn(async move { read(pid, is_chromium_browser) })
    }

    pub(crate) fn target(&self, _: &App) -> Target {
        Target {
            pid: self.pid,
            was_activated: false,
            lent: None,
        }
    }
}

/// The app that was in front, to paste into.
pub(crate) struct Target {
    pid: i32,
    /// Whether Hermit has brought it back to the front.
    was_activated: bool,
    lent: Option<Lent>,
}

impl replace::Target for Target {
    async fn prepare(&mut self, _: &mut AsyncApp) -> Result<(), Obstacle> {
        if is_allowed() {
            Ok(())
        } else {
            Err(Obstacle::NotAllowed)
        }
    }

    /// The launcher leaves the app in front, but another window of Hermit's
    /// does not, and Hermit stays in front once that has closed.
    fn is_ready(&mut self) -> bool {
        let front = NSWorkspace::sharedWorkspace()
            .frontmostApplication()
            .map(|app| app.processIdentifier());
        if front == Some(self.pid) {
            return true;
        }
        // Any other app is where the user went themselves, so it stays.
        let is_own = front.is_some_and(|pid| u32::try_from(pid) == Ok(std::process::id()));
        if is_own
            && !self.was_activated
            && let Some(app) =
                NSRunningApplication::runningApplicationWithProcessIdentifier(self.pid)
        {
            self.was_activated = true;
            app.activateWithOptions(NSApplicationActivationOptions::empty());
        }
        false
    }

    fn settle_time(&self) -> Duration {
        SETTLE_TIME
    }

    /// Does not turn on the accessibility of an app that has it off: the text
    /// is not worth the seconds that takes.
    async fn selected_text(&mut self, cx: &mut AsyncApp) -> Option<String> {
        let pid = self.pid;
        cx.background_executor()
            .spawn(async move { selected_text(&application(pid)) })
            .await
    }

    async fn lend_clipboard(&mut self, text: &str, cx: &mut AsyncApp) -> anyhow::Result<()> {
        let text = text.to_owned();
        let lent = cx
            .background_executor()
            .spawn(async move { clipboard::lend(&text) });
        let lent = within(CLIPBOARD_TIMEOUT, lent, cx)
            .await
            .context("the app that copied something last did not answer")??;
        self.lent = Some(lent);
        Ok(())
    }

    async fn paste(&mut self, _: &mut AsyncApp) -> anyhow::Result<()> {
        // The user may have copied something else in this very moment.
        anyhow::ensure!(
            self.lent.as_ref().is_some_and(Lent::is_there),
            "the clipboard no longer holds the text"
        );
        keyboard::paste()
    }

    async fn was_read(&mut self, _: &mut AsyncApp) -> Option<bool> {
        None
    }

    async fn give_clipboard_back(&mut self, _: &mut AsyncApp) {
        if let Some(Err(error)) = self.lent.take().map(Lent::give_back) {
            tracing::warn!("could not give the clipboard back: {error:#}");
        }
    }

    async fn leave_on_clipboard(&mut self, text: &str, cx: &mut AsyncApp) -> bool {
        // What the user copied meanwhile matters more to them.
        let is_changed = self.lent.take().is_some_and(|lent| !lent.is_there());
        !is_changed && replace::copy(text, cx)
    }

    async fn finish(self, _: &mut AsyncApp) {}
}

/// The app with the process id `pid`, given only so long to answer.
fn application(pid: i32) -> CFRetained<AXUIElement> {
    // SAFETY: both take no pointers; the timeout set on the system-wide
    // element applies to every element this process uses.
    unsafe {
        AXUIElement::new_system_wide().set_messaging_timeout(ANSWER_TIMEOUT);
        AXUIElement::new_application(pid)
    }
}

fn is_chromium_browser(bundle_id: &str) -> bool {
    CHROMIUM_BROWSERS
        .iter()
        .any(|browser| bundle_id.starts_with(browser))
}

fn read(pid: i32, is_chromium_browser: bool) -> Reading {
    if !is_allowed() {
        return Reading::NotAllowed;
    }
    let app = application(pid);
    let text = selected_text(&app).or_else(|| {
        // Kept until the text is read, then turned back off.
        let _accessibility = TurnedOn::new(&app, is_chromium_browser)?;
        let deadline = Instant::now() + TURN_ON_TIMEOUT;
        while Instant::now() < deadline {
            thread::sleep(TURN_ON_INTERVAL);
            if let Some(text) = selected_text(&app) {
                return Some(text);
            }
        }
        None
    });
    Reading::from_text(text)
}

/// The accessibility of an app made from Chromium, on for as long as this
/// lives.
///
/// These apps describe what is on a page only once asked to, since that costs
/// them memory and time, and some change how they work: VS Code switches to
/// its screen reader mode. So it goes back off after the read.
struct TurnedOn<'a> {
    app: &'a AXUIElement,
    attribute: &'static str,
}

impl<'a> TurnedOn<'a> {
    /// `None` when `app` is not made from Chromium, or its accessibility is on
    /// already, for a tool that still needs it.
    fn new(app: &'a AXUIElement, is_chromium_browser: bool) -> Option<Self> {
        // Electron made an attribute for the purpose, which only its apps have.
        const ELECTRON: &str = "AXManualAccessibility";
        // What Chromium goes by itself. Other apps may take it too, with side
        // effects of their own, so it is used on known browsers only.
        const CHROMIUM: &str = "AXEnhancedUserInterface";

        let (attribute, is_on) = match is_on(app, ELECTRON) {
            Some(is_on) => (ELECTRON, is_on),
            None if is_chromium_browser => (CHROMIUM, is_on(app, CHROMIUM) == Some(true)),
            None => return None,
        };
        if is_on {
            return None;
        }
        // Not judged by the result: apps report an error for attributes they
        // act on nonetheless.
        set(app, attribute, true);
        Some(Self { app, attribute })
    }
}

impl Drop for TurnedOn<'_> {
    fn drop(&mut self) {
        set(self.app, self.attribute, false);
    }
}

/// The value of an on/off attribute. `None` when `app` does not have it.
fn is_on(app: &AXUIElement, name: &'static str) -> Option<bool> {
    let value = attribute(app, name)?;
    if let Some(value) = value.downcast_ref::<CFBoolean>() {
        return Some(value.as_bool());
    }
    Some(value.downcast_ref::<CFNumber>()?.as_i32()? != 0)
}

fn set(app: &AXUIElement, name: &'static str, is_on: bool) {
    let name = CFString::from_static_str(name);
    // SAFETY: the attributes this is used with take a `CFBoolean`.
    unsafe { app.set_attribute_value(&name, CFBoolean::new(is_on)) };
}

/// Whether the user lets Hermit use the accessibility API. When not, macOS
/// asks them, and lists Hermit in System Settings so they can allow it.
fn is_allowed() -> bool {
    // SAFETY: the key is a constant of the framework, and the dictionary holds
    // what that key is documented to take: a `CFBoolean`.
    unsafe {
        let options =
            CFDictionary::from_slices(&[kAXTrustedCheckOptionPrompt], &[CFBoolean::new(true)]);
        AXIsProcessTrustedWithOptions(Some(options.as_opaque()))
    }
}

/// The text selected in the element of `app` that has focus.
fn selected_text(app: &AXUIElement) -> Option<String> {
    let focused = attribute(app, "AXFocusedUIElement")?
        .downcast::<AXUIElement>()
        .ok()?;
    // Text fields and native text views.
    attribute(&focused, "AXSelectedText")
        .and_then(text)
        // Web pages, where the selection is not inside a text field.
        .or_else(|| {
            let range = attribute(&focused, "AXSelectedTextMarkerRange")?;
            parameterized_attribute(&focused, "AXStringForTextMarkerRange", &range).and_then(text)
        })
}

/// The value's text, unless there is none: an empty selection is `""`.
fn text(value: CFRetained<CFType>) -> Option<String> {
    let text = value.downcast::<CFString>().ok()?.to_string();
    (!text.is_empty()).then_some(text)
}

fn attribute(element: &AXUIElement, name: &'static str) -> Option<CFRetained<CFType>> {
    let name = CFString::from_static_str(name);
    copied(|value| {
        // SAFETY: `value` is valid to write a pointer to.
        unsafe { element.copy_attribute_value(&name, value) }
    })
}

fn parameterized_attribute(
    element: &AXUIElement,
    name: &'static str,
    parameter: &CFType,
) -> Option<CFRetained<CFType>> {
    let name = CFString::from_static_str(name);
    copied(|value| {
        // SAFETY: `value` is valid to write a pointer to, and `parameter` is
        // what the caller got from the same element for this attribute.
        unsafe { element.copy_parameterized_attribute_value(&name, parameter, value) }
    })
}

/// Takes the value that `copy` writes, which must follow Core Foundation's
/// Create Rule: on success, the caller owns what it wrote.
fn copied(copy: impl FnOnce(NonNull<*const CFType>) -> AXError) -> Option<CFRetained<CFType>> {
    let mut value: *const CFType = ptr::null();
    if copy(NonNull::from(&mut value)) != AXError::Success {
        return None;
    }
    // SAFETY: a non-null value written on success is ours to release.
    NonNull::new(value.cast_mut()).map(|value| unsafe { CFRetained::from_raw(value) })
}

#[cfg(test)]
mod tests {
    use super::is_chromium_browser;

    #[test]
    fn browsers_are_known_in_every_release_channel() {
        assert!(is_chromium_browser("com.google.Chrome"));
        assert!(is_chromium_browser("com.google.Chrome.canary"));
        assert!(!is_chromium_browser("com.apple.Safari"));
        assert!(!is_chromium_browser("com.microsoft.VSCode"));
    }
}
