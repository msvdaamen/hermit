//! The clipboard: putting text on it for a moment, and what was there back.
//!
//! Wayland has no contents that stay by themselves: the app that copied them
//! hands them over each time another app pastes. So Hermit has to read all of
//! them before it takes their place, and hands them over itself from then on,
//! until something else is copied or Hermit quits.
//!
//! An app without focus reaches the clipboard in one of two ways, which are
//! the backends here: KDE, Sway and Hyprland have a protocol for it
//! ([`DataControl`]), and GNOME lets the user allow it for a session with the
//! portal ([`PortalClipboard`]).
//!
//! What is on the clipboard is the user's and stays out of the log.

mod data_control;
mod portal;

use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use futures::channel::mpsc;
use rustix::event::{PollFd, PollFlags, Timespec, poll};

pub(super) use self::data_control::DataControl;
pub(super) use self::portal::PortalClipboard;

/// How long the app that holds the clipboard may take to hand all of it over,
/// and how much that may be.
const SAVE_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_BYTES: usize = 128 * 1024 * 1024;

/// How long an app may take to read what it asked for.
const HAND_OVER_TIMEOUT: Duration = Duration::from_secs(30);

/// Says how a clipboard manager should treat the contents. Password managers
/// offer it with [`SECRET`], for KDE's to leave them out of its history.
const HINT_TYPE: &str = "x-kde-passwordManagerHint";
const SECRET: &[u8] = b"secret";

/// The names apps know plain text by, the newest first.
const TEXT_TYPES: [&str; 5] = [
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "TEXT",
    "STRING",
];

/// What an app offers beside contents: questions of X11, and an image that
/// only Qt itself can read.
const NOT_CONTENTS: [&str; 7] = [
    "TARGETS",
    "MULTIPLE",
    "TIMESTAMP",
    "SAVE_TARGETS",
    "DELETE",
    "INSERT_SELECTION",
    "application/x-qt-image",
];

/// Contents that Hermit hands over to the apps that paste them.
pub(super) struct Entry {
    /// In the order in which they are offered.
    formats: Vec<(String, Vec<u8>)>,
    /// Told when an app asked for the text, once it has all of it.
    reads: Option<mpsc::UnboundedSender<Instant>>,
}

impl Entry {
    /// Text that is on the clipboard as if the user copied it.
    pub(super) fn text(text: &str) -> Arc<Self> {
        Arc::new(Self {
            formats: text_formats(text),
            reads: None,
        })
    }

    /// Text that is there for a moment, which clipboard managers are asked to
    /// leave out of their history. The channel gives each time at which an
    /// app asked for it.
    pub(super) fn temporary(text: &str) -> (Arc<Self>, mpsc::UnboundedReceiver<Instant>) {
        let mut formats = text_formats(text);
        formats.push((HINT_TYPE.to_owned(), SECRET.to_vec()));
        let (reads, read_at) = mpsc::unbounded();
        let entry = Self {
            formats,
            reads: Some(reads),
        };
        (Arc::new(entry), read_at)
    }

    fn types(&self) -> impl Iterator<Item = &str> {
        self.formats.iter().map(|(name, _)| name.as_str())
    }

    /// Writes the contents of type `name` to `pipe`, which an app asked for
    /// just now. Waits for it to read them.
    fn hand_over(&self, name: &str, pipe: OwnedFd) -> anyhow::Result<()> {
        let asked_at = Instant::now();
        let (_, contents) = self
            .formats
            .iter()
            .find(|(format, _)| format == name)
            .context("this type was not offered")?;
        write_until(pipe.into(), contents, asked_at + HAND_OVER_TIMEOUT)?;
        if TEXT_TYPES.contains(&name)
            && let Some(reads) = &self.reads
        {
            // Fails when no one waits for it any more.
            reads.unbounded_send(asked_at).ok();
        }
        Ok(())
    }
}

fn text_formats(text: &str) -> Vec<(String, Vec<u8>)> {
    TEXT_TYPES
        .map(|name| (name.to_owned(), text.as_bytes().to_vec()))
        .into()
}

/// What is on the clipboard.
pub(super) enum Held {
    Nothing,
    /// What Hermit put there.
    Own(Arc<Entry>),
    /// Contents of another app, in these types.
    Other(Vec<String>),
    /// The desktop does not say.
    Unknown,
}

/// A way to the clipboard for an app without focus.
pub(super) trait Backend {
    /// What is there now, and a number that is another one after each change.
    async fn held(&self) -> anyhow::Result<(Held, u64)>;

    /// Asks the app that holds the clipboard for its contents of type `name`.
    async fn receive(&self, name: &str) -> anyhow::Result<PipeReader>;

    /// Puts `entry` there, or empties it.
    async fn set(&self, entry: Option<Arc<Entry>>) -> anyhow::Result<()>;
}

/// The one of the two that this desktop has.
#[derive(Clone)]
pub(super) enum Clipboard {
    DataControl(Arc<DataControl>),
    Portal(Arc<PortalClipboard>),
}

impl Backend for Clipboard {
    async fn held(&self) -> anyhow::Result<(Held, u64)> {
        match self {
            Self::DataControl(backend) => backend.held().await,
            Self::Portal(backend) => backend.held().await,
        }
    }

    async fn receive(&self, name: &str) -> anyhow::Result<PipeReader> {
        match self {
            Self::DataControl(backend) => backend.receive(name).await,
            Self::Portal(backend) => backend.receive(name).await,
        }
    }

    async fn set(&self, entry: Option<Arc<Entry>>) -> anyhow::Result<()> {
        match self {
            Self::DataControl(backend) => backend.set(entry).await,
            Self::Portal(backend) => backend.set(entry).await,
        }
    }
}

/// Whether the clipboard holds `entry` still.
pub(super) async fn holds(backend: &impl Backend, entry: &Arc<Entry>) -> bool {
    matches!(backend.held().await, Ok((Held::Own(own), _)) if Arc::ptr_eq(&own, entry))
}

/// What to put on the clipboard later to have it as it is now: `None` to
/// empty it, when nothing is there, and when what is there cannot be kept.
/// Waits for the app that holds it, so this is for the background.
pub(super) async fn save(backend: &impl Backend) -> Option<Arc<Entry>> {
    match copy(backend).await {
        Ok(entry) => entry,
        Err(error) => {
            tracing::info!("the clipboard will be empty after this: {error:#}");
            None
        }
    }
}

async fn copy(backend: &impl Backend) -> anyhow::Result<Option<Arc<Entry>>> {
    let deadline = Instant::now() + SAVE_TIMEOUT;
    let (held, version) = backend.held().await?;
    let types = match held {
        Held::Nothing => return Ok(None),
        Held::Own(entry) => return Ok(Some(entry)),
        Held::Other(types) => types,
        Held::Unknown => anyhow::bail!("the desktop does not say what it holds"),
    };
    let mut formats = Vec::new();
    let mut room = MAX_BYTES;
    // The hint first, for a secret not to be read at all.
    if types.iter().any(|name| name == HINT_TYPE) {
        let hint = read_until(backend.receive(HINT_TYPE).await?, deadline, room)?;
        anyhow::ensure!(hint != SECRET, "it holds a secret");
        formats.push((HINT_TYPE.to_owned(), hint));
    }
    for name in worth_keeping(&types) {
        let contents = read_until(backend.receive(name).await?, deadline, room)?;
        room -= contents.len();
        formats.push((name.to_owned(), contents));
    }
    anyhow::ensure!(!formats.is_empty(), "it holds nothing that can be kept");
    // What was read last may be of something copied meanwhile.
    let (_, version_now) = backend.held().await?;
    anyhow::ensure!(version == version_now, "it changed while it was read");
    Ok(Some(Arc::new(Entry {
        formats,
        reads: None,
    })))
}

/// The types to read of those an app offers, to lose nothing.
///
/// Many apps offer an image in every format they can turn it into, and take a
/// moment for each. A PNG has all there is to it, and every app takes that. A
/// GIF is kept too, as it may move.
fn worth_keeping(types: &[String]) -> impl Iterator<Item = &str> {
    let has_png = types.iter().any(|name| name == "image/png");
    types.iter().map(String::as_str).filter(move |name| {
        let is_converted = has_png
            && name.starts_with("image/")
            && !["image/png", "image/gif", "image/svg+xml"].contains(name);
        *name != HINT_TYPE && !NOT_CONTENTS.contains(name) && !is_converted
    })
}

/// Everything written to `pipe`, if its other end closes before `deadline`
/// and after no more than `limit` bytes.
pub(super) fn read_until(
    mut pipe: impl Read + AsFd,
    deadline: Instant,
    limit: usize,
) -> anyhow::Result<Vec<u8>> {
    let mut contents = Vec::new();
    let mut chunk = [0; 16 * 1024];
    loop {
        wait_for(&pipe, PollFlags::IN, deadline)?;
        match pipe.read(&mut chunk) {
            Ok(0) => return Ok(contents),
            Ok(count) => contents.extend_from_slice(&chunk[..count]),
            Err(error) if is_passing(&error) => {}
            Err(error) => return Err(error).context("reading from the app"),
        }
        anyhow::ensure!(contents.len() <= limit, "it is too much to keep");
    }
}

/// Writes `contents` to `pipe`, if its other end reads all before `deadline`.
fn write_until(mut pipe: PipeWriter, contents: &[u8], deadline: Instant) -> anyhow::Result<()> {
    // No more at once than a pipe that has room at all takes without waiting.
    for mut chunk in contents.chunks(rustix::pipe::PIPE_BUF) {
        while !chunk.is_empty() {
            wait_for(&pipe, PollFlags::OUT, deadline)?;
            match pipe.write(chunk) {
                Ok(count) => chunk = &chunk[count..],
                Err(error) if is_passing(&error) => {}
                Err(error) => return Err(error).context("writing to the app"),
            }
        }
    }
    Ok(())
}

/// Waits until `pipe` can be read from or written to, or has been closed.
fn wait_for(pipe: impl AsFd, what: PollFlags, deadline: Instant) -> anyhow::Result<()> {
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        anyhow::ensure!(!left.is_zero(), "the app took too long");
        let timeout = Timespec::try_from(left).context("waiting for the app")?;
        match poll(&mut [PollFd::new(&pipe, what)], Some(&timeout)) {
            // Out of time, which the check above reports.
            Ok(0) | Err(rustix::io::Errno::INTR) => {}
            Ok(_) => return Ok(()),
            Err(error) => return Err(error).context("waiting for the app"),
        }
    }
}

/// Whether to try again. The other end may have made the pipe one that does
/// not wait.
fn is_passing(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
    )
}

#[cfg(test)]
mod tests;
