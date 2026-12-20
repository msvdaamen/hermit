//! Windows backend: UI Automation, which asks the app itself.
//!
//! Windows forgets which element an app had focused once another window takes
//! focus, so a thread of its own finds that element as the launcher opens and
//! keeps it until the next time. Microsoft asks for such a thread: UI
//! Automation should not run on one that has windows.

use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use futures::channel::oneshot;
use gpui_kit::{App, Task};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation2, IUIAutomationElement, IUIAutomationTextPattern,
    TreeScope_Descendants, UIA_IsTextPatternAvailablePropertyId, UIA_TextPatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GW_HWNDNEXT, GWL_EXSTYLE, GetClassNameW, GetForegroundWindow, GetTopWindow, GetWindow,
    GetWindowLongW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};
use windows::core::Result;

use crate::Reading;

/// How long the launcher may wait to open while the focused element is being
/// found. That takes a few milliseconds, unless the app is busy; a read then
/// searches its whole window instead.
const FOCUS_TIMEOUT: Duration = Duration::from_millis(50);

/// How long an app may take to answer one question, in milliseconds. The
/// default for an answer is 20 seconds.
const ANSWER_TIMEOUT: u32 = 1_000;

/// How long to keep looking for the selected text in all, and the pause
/// before looking again.
const READ_TIMEOUT: Duration = Duration::from_secs(2);
const READ_INTERVAL: Duration = Duration::from_millis(100);

/// How often to look before settling on there being none. Apps made from
/// Chromium describe what is on a page only after they were first asked, and
/// need a moment for it.
const MAX_ATTEMPTS: usize = 6;

/// How many elements around the focused one to ask for the selected text.
const MAX_ANCESTORS: usize = 16;

/// How many windows to go through for the one the user was in.
const MAX_WINDOWS: usize = 1_000;

/// The classes of the taskbar, the notification area's overflow and the
/// desktop, which come to the front when the user goes for the tray icon.
const SHELL_CLASSES: &[&str] = &[
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "Progman",
    "WorkerW",
];

/// Asks the thread that holds on to where the user was for the text selected
/// there. That thread ends when this is dropped.
pub(crate) struct Source {
    reads: mpsc::Sender<oneshot::Sender<Reading>>,
}

impl Source {
    /// `None` when no other app has a window open.
    pub(crate) fn current() -> Option<Self> {
        let place = Place::current()?;
        let (reads, requests) = mpsc::channel::<oneshot::Sender<Reading>>();
        let (found, is_found) = mpsc::channel();
        let spawned = thread::Builder::new()
            .name("hermit-selection".to_owned())
            .spawn(move || serve(place, &found, &requests));
        if let Err(error) = spawned {
            tracing::warn!("could not start the thread that reads the selected text: {error}");
            return None;
        }
        is_found.recv_timeout(FOCUS_TIMEOUT).ok();
        Some(Self { reads })
    }

    pub(crate) fn read(&self, cx: &App) -> Task<Reading> {
        let (reply, reading) = oneshot::channel();
        // Fails only once the thread has ended, which drops `reply` too.
        self.reads.send(reply).ok();
        cx.background_executor()
            .spawn(async move { reading.await.unwrap_or(Reading::Nothing) })
    }
}

/// The window the user was in.
#[derive(Clone, Copy)]
struct Place {
    window: HWND,
    /// Whether it was in front, so the element that has focus is in it.
    is_foreground: bool,
}

// SAFETY: a window handle is a number that any thread may use. Windows checks
// it on every call, so one whose window has closed is refused.
unsafe impl Send for Place {}

impl Place {
    /// The window in front, or the topmost one behind it when that is
    /// Hermit's own or the shell's: opening the tray icon's menu brings a
    /// hidden window of Hermit's to the front, and clicking the icon the
    /// taskbar.
    ///
    /// Besides having nothing to read, Hermit could not be asked: the thread
    /// its windows live on waits while the focused element is being found.
    fn current() -> Option<Self> {
        // SAFETY: passes no pointers.
        let foreground = unsafe { GetForegroundWindow() };
        if !foreground.is_invalid() && !is_own(foreground) && !is_shell(foreground) {
            return Some(Self {
                window: foreground,
                is_foreground: true,
            });
        }
        // SAFETY: as above. The order may change on the way, which at worst
        // ends the walk early or repeats a window; the limit ends a loop.
        let topmost = unsafe { GetTopWindow(None) }.ok();
        std::iter::successors(topmost, |window| {
            unsafe { GetWindow(*window, GW_HWNDNEXT) }.ok()
        })
        .take(MAX_WINDOWS)
        .find(|window| is_ordinary(*window) && !is_own(*window) && !is_shell(*window))
        .map(|window| Self {
            window,
            is_foreground: false,
        })
    }
}

fn is_own(window: HWND) -> bool {
    let mut process_id = 0;
    // SAFETY: `process_id` is valid to write to for the call.
    unsafe { GetWindowThreadProcessId(window, Some(&mut process_id)) };
    process_id == std::process::id()
}

fn is_shell(window: HWND) -> bool {
    let mut name = [0; 64];
    // SAFETY: the binding passes the buffer's length along.
    let length = unsafe { GetClassNameW(window, &mut name) };
    let name = String::from_utf16_lossy(&name[..usize::try_from(length).unwrap_or(0)]);
    SHELL_CLASSES.contains(&name.as_str())
}

/// Whether the user sees `window` as one they work in, rather than as a
/// tooltip, an overlay, or one that is minimized or on another desktop.
fn is_ordinary(window: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: `cloaked` is valid to write to for the call, and is the `DWORD`
    // the attribute is documented to be. The rest pass no pointers.
    let (is_shown, style) = unsafe {
        let asked = DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        );
        let is_cloaked = asked.is_ok() && cloaked != 0;
        let is_shown =
            IsWindowVisible(window).as_bool() && !IsIconic(window).as_bool() && !is_cloaked;
        (
            is_shown,
            GetWindowLongW(window, GWL_EXSTYLE).cast_unsigned(),
        )
    };
    let overlay = WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0 | WS_EX_NOACTIVATE.0;
    is_shown && style & overlay == 0
}

/// Finds the focused element, reports that on `found`, and reads the text
/// selected in `place` for each of the `requests`.
fn serve(
    place: Place,
    found: &mpsc::Sender<()>,
    requests: &mpsc::Receiver<oneshot::Sender<Reading>>,
) {
    let reader = match Reader::new(place) {
        Ok(reader) => reader,
        Err(error) => {
            tracing::warn!("could not prepare to read selected text: {error:#}");
            return;
        }
    };
    found.send(()).ok();
    while let Ok(reply) = requests.recv() {
        // Fails when whoever asked gave up before the text arrived.
        reply.send(Reading::from_text(reader.selected_text())).ok();
    }
}

/// Reads from the window the user was in when the launcher opened.
struct Reader {
    window: HWND,
    /// The element that had focus, if it could be found.
    focused: Option<IUIAutomationElement>,
    automation: IUIAutomation2,
    /// Last, so COM is left only after the two above are released.
    _com: Com,
}

impl Reader {
    fn new(place: Place) -> anyhow::Result<Self> {
        let com = Com::enter().context("entering COM")?;
        let automation = automation().context("starting UI Automation")?;
        let focused = place.is_foreground.then(|| focused(&automation)).flatten();
        Ok(Self {
            window: place.window,
            focused,
            automation,
            _com: com,
        })
    }

    fn selected_text(&self) -> Option<String> {
        let deadline = Instant::now() + READ_TIMEOUT;
        for attempt in 0..MAX_ATTEMPTS {
            if attempt > 0 {
                thread::sleep(READ_INTERVAL);
            }
            // The text next to where the user was comes first: a window may
            // have some selected in more than one place.
            let text = self
                .focused
                .as_ref()
                .and_then(|focused| selected_text_around(&self.automation, focused, deadline))
                .or_else(|| {
                    selected_text_within(&self.automation, self.window, deadline)
                        .inspect_err(|error| {
                            tracing::debug!("could not search the window for text: {error}");
                        })
                        .ok()
                        .flatten()
                });
            if text.is_some() || Instant::now() >= deadline {
                return text;
            }
        }
        None
    }
}

/// The element that has focus, unless that is Hermit's: finding it may have
/// outlasted the launcher opening.
fn focused(automation: &IUIAutomation2) -> Option<IUIAutomationElement> {
    // SAFETY: plain calls on interfaces this thread holds.
    let (element, process_id) = unsafe {
        let element = automation.GetFocusedElement().ok()?;
        let process_id = element.CurrentProcessId().ok()?;
        (element, process_id)
    };
    (u32::try_from(process_id) != Ok(std::process::id())).then_some(element)
}

/// Membership of this thread in COM's multithreaded apartment.
struct Com;

impl Com {
    fn enter() -> Result<Self> {
        // SAFETY: paired with `CoUninitialize` on drop. That runs on the same
        // thread: nothing in this module moves a `Com` to another.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
        Ok(Self)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: `enter` succeeded on this thread.
        unsafe { CoUninitialize() };
    }
}

fn automation() -> Result<IUIAutomation2> {
    // SAFETY: the caller entered COM; the rest are plain calls.
    unsafe {
        let automation: IUIAutomation2 =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        automation.SetConnectionTimeout(ANSWER_TIMEOUT)?;
        automation.SetTransactionTimeout(ANSWER_TIMEOUT)?;
        Ok(automation)
    }
}

/// The text selected in `element` or the nearest element around it that has
/// any: on a web page, focus may be on a link, and the text in the document.
fn selected_text_around(
    automation: &IUIAutomation2,
    element: &IUIAutomationElement,
    deadline: Instant,
) -> Option<String> {
    // SAFETY: plain calls on interfaces this thread holds.
    let walker = unsafe { automation.RawViewWalker() }.ok()?;
    let mut element = element.clone();
    for _ in 0..MAX_ANCESTORS {
        if let Some(text) = selected_text_in(&element) {
            return Some(text);
        }
        if Instant::now() >= deadline {
            return None;
        }
        // SAFETY: as above. Fails at the root, which has no parent.
        element = unsafe { walker.GetParentElement(&element) }.ok()?;
    }
    None
}

/// The first text selected anywhere in `window`. Fails when the window cannot
/// be searched, such as once it has closed.
fn selected_text_within(
    automation: &IUIAutomation2,
    window: HWND,
    deadline: Instant,
) -> Result<Option<String>> {
    // SAFETY: plain calls on interfaces this thread holds. A window that has
    // closed is refused.
    let holders = unsafe {
        let holds_text = automation
            .CreatePropertyCondition(UIA_IsTextPatternAvailablePropertyId, &VARIANT::from(true))?;
        let window = automation.ElementFromHandle(window)?;
        window.FindAll(TreeScope_Descendants, &holds_text)?
    };
    // SAFETY: as above.
    let count = unsafe { holders.Length() }?;
    Ok((0..count)
        .take_while(|_| Instant::now() < deadline)
        .filter_map(|ix| unsafe { holders.GetElement(ix) }.ok())
        .find_map(|holder| selected_text_in(&holder)))
}

/// The text selected in `element` itself. `None` when there is none, or the
/// element holds no text, or a password.
fn selected_text_in(element: &IUIAutomationElement) -> Option<String> {
    let mut text = String::new();
    // SAFETY: plain calls on interfaces this thread holds. -1 asks for all of
    // a range's text, however long.
    unsafe {
        if element.CurrentIsPassword().ok()?.as_bool() {
            return None;
        }
        let pattern: IUIAutomationTextPattern =
            element.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
        // More than one range where an app can select several, such as Word.
        let ranges = pattern.GetSelection().ok()?;
        for ix in 0..ranges.Length().ok()? {
            let range = ranges.GetElement(ix).ok()?.GetText(-1).ok()?.to_string();
            if !text.is_empty() && !range.is_empty() {
                text.push('\n');
            }
            text.push_str(&range);
        }
    }
    (!text.is_empty()).then(|| with_unix_line_ends(&text))
}

/// Apps end lines with `\r\n`, or `\r` alone, as rich text fields do.
fn with_unix_line_ends(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, MutexGuard, PoisonError, mpsc};
    use std::thread;
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Accessibility::{IUIAutomationTextPattern, UIA_TextPatternId};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, ES_MULTILINE, GetMessageW, MSG,
        PostThreadMessageW, SendMessageW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_QUIT, WS_CHILD,
        WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };
    use windows::core::{HSTRING, PCWSTR, w};

    use super::{
        Com, automation, is_own, is_shell, selected_text_around, selected_text_in,
        selected_text_within, with_unix_line_ends,
    };

    const EM_SETSEL: u32 = 0x00B1;

    #[test]
    fn line_ends_become_unix_ones() {
        assert_eq!(with_unix_line_ends("a\r\nb\rc\n"), "a\nb\nc\n");
    }

    /// A window with a text field in it, on a thread of its own like another
    /// app's is. Closes when dropped.
    struct FieldWindow {
        window: HWND,
        field: HWND,
        thread_id: u32,
        thread: Option<thread::JoinHandle<()>>,
        _turn: MutexGuard<'static, ()>,
    }

    /// Held by the test whose window is open. UI Automation is started anew by
    /// each, which fails now and then when several do so at once; Hermit has
    /// one thread at it at a time.
    static TURN: Mutex<()> = Mutex::new(());

    impl FieldWindow {
        /// Shows `text`, of which everything from `selected_from` is selected.
        fn open(text: &'static str, selected_from: usize) -> Self {
            // A test that failed leaves nothing behind that matters here.
            let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
            let (created, windows) = mpsc::channel();
            let thread = thread::spawn(move || {
                // SAFETY: both windows are used and destroyed on this thread,
                // and the strings and `message` outlive the calls they are
                // passed to.
                unsafe {
                    let window = create(
                        w!("STATIC"),
                        "Window",
                        // UI Automation leaves hidden windows out.
                        WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                        None,
                    );
                    let style = WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_MULTILINE as u32);
                    let field = create(w!("EDIT"), text, style, Some(window));
                    // -1 is the end of the text.
                    SendMessageW(
                        field,
                        EM_SETSEL,
                        Some(WPARAM(selected_from)),
                        Some(LPARAM(-1)),
                    );
                    created
                        .send((window.0 as usize, field.0 as usize, GetCurrentThreadId()))
                        .unwrap();
                    let mut message = MSG::default();
                    while GetMessageW(&mut message, None, 0, 0).as_bool() {
                        DispatchMessageW(&message);
                    }
                    DestroyWindow(window).expect("destroy the window");
                }
            });
            let (window, field, thread_id) = windows.recv().unwrap();
            Self {
                window: HWND(window as *mut _),
                field: HWND(field as *mut _),
                thread_id,
                thread: Some(thread),
                _turn: turn,
            }
        }
    }

    impl Drop for FieldWindow {
        fn drop(&mut self) {
            // SAFETY: passes no pointers.
            unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) }.unwrap();
            self.thread.take().unwrap().join().unwrap();
        }
    }

    unsafe fn create(class: PCWSTR, text: &str, style: WINDOW_STYLE, parent: Option<HWND>) -> HWND {
        let (text, ex_style) = (HSTRING::from(text), WINDOW_EX_STYLE(0));
        // SAFETY: `class` is a literal, and `text` outlives the call.
        unsafe {
            CreateWindowExW(
                ex_style, class, &text, style, 0, 0, 300, 200, parent, None, None, None,
            )
        }
        .expect("create a window")
    }

    fn deadline() -> Instant {
        Instant::now() + Duration::from_secs(10)
    }

    #[test]
    fn the_text_selected_in_the_focused_field_is_read() {
        let app = FieldWindow::open("one two\r\nthree", 4);
        let _com = Com::enter().unwrap();
        let automation = automation().unwrap();
        // SAFETY: the field exists until `app` is dropped.
        let field = unsafe { automation.ElementFromHandle(app.field) }.unwrap();
        let text = selected_text_around(&automation, &field, deadline());
        assert_eq!(text.as_deref(), Some("two\nthree"));
    }

    #[test]
    fn the_selected_text_is_found_from_the_window_alone() {
        let app = FieldWindow::open("one two", 4);
        let _com = Com::enter().unwrap();
        let automation = automation().unwrap();
        let text = selected_text_within(&automation, app.window, deadline()).unwrap();
        assert_eq!(text.as_deref(), Some("two"));
    }

    #[test]
    fn a_field_with_nothing_selected_gives_no_text() {
        // Past the end of the text, so nothing is.
        let app = FieldWindow::open("one two", 7);
        let _com = Com::enter().unwrap();
        let automation = automation().unwrap();
        // SAFETY: the field exists until `app` is dropped.
        let field = unsafe { automation.ElementFromHandle(app.field) }.unwrap();
        // Its text can be read, so finding none says that none is selected.
        // SAFETY: plain calls on interfaces this thread holds.
        let whole = unsafe {
            let pattern: IUIAutomationTextPattern =
                field.GetCurrentPatternAs(UIA_TextPatternId).unwrap();
            pattern.DocumentRange().unwrap().GetText(-1).unwrap()
        };
        assert_eq!(whole.to_string().trim_end(), "one two");
        assert_eq!(selected_text_in(&field), None);
    }

    #[test]
    fn hermits_own_windows_are_told_apart() {
        // This process stands in for Hermit's.
        let own = FieldWindow::open("", 0);
        assert!(is_own(own.window));
        assert!(!is_shell(own.window));
    }
}
