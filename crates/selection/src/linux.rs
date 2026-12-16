//! Linux backend: Wayland's primary selection.
//!
//! The app that holds the text writes it into a pipe. An app that hangs never
//! does, so the text is read in the background and only for so long.

use std::io::{self, Read};
use std::os::fd::AsFd;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use gpui_kit::{App, Task};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use wl_clipboard_rs::paste::{self, ClipboardType, MimeType, Seat};

use crate::Reading;

/// How long the app that holds the text may take to hand all of it over.
const READ_TIMEOUT: Duration = Duration::from_secs(2);

/// Nothing to note: the compositor keeps the selection, whichever app it is in.
pub(crate) struct Source;

impl Source {
    pub(crate) fn current() -> Option<Self> {
        Some(Self)
    }

    pub(crate) fn read(&self, cx: &App) -> Task<Reading> {
        let text = cx
            .background_executor()
            .spawn(async { primary_selection() });
        cx.spawn(async move |cx| {
            let text = match text.await {
                Ok(text) => text,
                Err(Unavailable) => cx.update(|cx| {
                    // Waits for the other app on the main thread, for up to
                    // four seconds; GPUI has no other way.
                    cx.read_from_primary().and_then(|item| item.text())
                }),
            };
            Reading::from_text(text)
        })
    }
}

/// The compositor does not let apps read the selection in the background.
/// GNOME does not: there, only the focused app is told of it, through GPUI.
struct Unavailable;

/// The selected text, or `None` when there is none or it did not arrive.
fn primary_selection() -> Result<Option<String>, Unavailable> {
    use paste::Error::{ClipboardEmpty, NoMimeType, NoSeats};

    let contents = paste::get_contents(ClipboardType::Primary, Seat::Unspecified, MimeType::Text);
    match contents {
        Ok((pipe, _)) => match read_until(pipe, Instant::now() + READ_TIMEOUT) {
            Ok(text) => Ok(Some(String::from_utf8_lossy(&text).into_owned())),
            Err(error) => {
                tracing::warn!("could not read the selected text: {error:#}");
                Ok(None)
            }
        },
        Err(ClipboardEmpty | NoMimeType | NoSeats) => Ok(None),
        Err(error) => {
            tracing::debug!("could not ask for the selection in the background: {error}");
            Err(Unavailable)
        }
    }
}

/// Everything written to `pipe`, if its other end closes before `deadline`.
fn read_until(mut pipe: impl Read + AsFd, deadline: Instant) -> anyhow::Result<Vec<u8>> {
    let mut contents = Vec::new();
    let mut chunk = [0; 16 * 1024];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        anyhow::ensure!(!left.is_zero(), "the app took too long to hand it over");
        let timeout = Timespec::try_from(left).context("waiting for the app")?;
        match poll(&mut [PollFd::new(&pipe, PollFlags::IN)], Some(&timeout)) {
            // Out of time, which the check above reports.
            Ok(0) | Err(rustix::io::Errno::INTR) => continue,
            Ok(_) => {}
            Err(error) => return Err(error).context("waiting for the app"),
        }
        match pipe.read(&mut chunk) {
            Ok(0) => return Ok(contents),
            Ok(count) => contents.extend_from_slice(&chunk[..count]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error).context("reading from the app"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::thread;
    use std::time::{Duration, Instant};

    use super::read_until;

    #[test]
    fn text_longer_than_a_pipe_holds_is_read_whole() {
        let (reader, mut writer) = std::io::pipe().unwrap();
        let text = "0123456789".repeat(50_000);
        let written = text.clone();
        let app = thread::spawn(move || writer.write_all(written.as_bytes()));

        let read = read_until(reader, Instant::now() + Duration::from_secs(10)).unwrap();
        app.join().unwrap().unwrap();
        assert_eq!(read, text.as_bytes());
    }

    #[test]
    fn an_app_that_never_finishes_is_given_up_on() {
        // Writing some and then nothing must not start the wait over.
        let (reader, mut writer) = std::io::pipe().unwrap();
        writer.write_all(b"some").unwrap();

        let started = Instant::now();
        assert!(read_until(reader, started + Duration::from_millis(50)).is_err());
        assert!(started.elapsed() >= Duration::from_millis(50));
        drop(writer);
    }
}
