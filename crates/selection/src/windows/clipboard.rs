//! The clipboard: putting text on it for a moment, and what was there back.
//!
//! What is on it is the user's and stays out of the log.

use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::Graphics::Gdi::{
    DeleteEnhMetaFile, GetEnhMetaFileBits, HENHMETAFILE, SetEnhMetaFileBits,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::{
    CF_BITMAP, CF_DSPBITMAP, CF_DSPENHMETAFILE, CF_DSPMETAFILEPICT, CF_DSPTEXT, CF_ENHMETAFILE,
    CF_GDIOBJFIRST, CF_GDIOBJLAST, CF_METAFILEPICT, CF_OWNERDISPLAY, CF_PALETTE, CF_PRIVATEFIRST,
    CF_PRIVATELAST, CF_UNICODETEXT, CLIPBOARD_FORMAT,
};
use windows::core::{PCWSTR, w};

use super::CLIPBOARD_TIMEOUT;

/// How long to wait for another app to close the clipboard, and how often to
/// look.
const OPEN_TIMEOUT: Duration = Duration::from_millis(500);
const OPEN_INTERVAL: Duration = Duration::from_millis(10);

/// How long the app that copied the contents may take over them: some are
/// made only when asked for.
const SAVE_TIMEOUT: Duration = Duration::from_secs(2);

/// Names Hermit's text for as long as it is there: whoever copies something
/// else empties the clipboard first.
const OWN: PCWSTR = w!("Hermit Passing Text");

/// Tells what watches the clipboard to leave the contents alone, by being
/// there: the first is Windows' own, the second is older and what password
/// managers go by too.
const EXCLUDED: PCWSTR = w!("ExcludeClipboardContentFromMonitorProcessing");
const IGNORED: PCWSTR = w!("Clipboard Viewer Ignore");

/// Whether Windows may keep the contents in its clipboard history, and send
/// them to the user's other devices. A number, which is 0 for no.
const IN_HISTORY: PCWSTR = w!("CanIncludeInClipboardHistory");
const IN_CLOUD: PCWSTR = w!("CanUploadToCloudClipboard");

/// Where an app offers files that are nowhere on the disk, such as those
/// attached to an email. It hands them over through COM only.
const VIRTUAL_FILES: PCWSTR = w!("FileGroupDescriptorW");

/// What is on the clipboard for the app to paste.
pub(super) struct Lent {
    /// What to put there afterwards. Empty to empty it.
    before: Vec<(u32, Data)>,
}

/// The contents in one format.
enum Data {
    Memory(Vec<u8>),
    Metafile(Vec<u8>),
}

/// Puts `text` in the place of what is on the clipboard. Waits for the app
/// that copied that, so this is for the background.
pub(super) fn lend(text: &str) -> anyhow::Result<Lent> {
    let started = Instant::now();
    let mut clipboard = Clipboard::open()?;
    let before = clipboard.save().unwrap_or_else(|error| {
        tracing::info!("the clipboard will be empty after this: {error:#}");
        Vec::new()
    });
    // By now, the replacement has been given up.
    anyhow::ensure!(started.elapsed() < CLIPBOARD_TIMEOUT, "it took too long");
    let text = with_windows_line_ends(text);
    let text = text.encode_utf16().chain([0]);
    let text = text.flat_map(u16::to_le_bytes).collect();
    let no = || Data::Memory(0u32.to_le_bytes().into());
    let lent = clipboard.replace(&[
        (CF_UNICODETEXT.0.into(), Data::Memory(text)),
        (format(OWN), no()),
        (format(EXCLUDED), no()),
        (format(IGNORED), no()),
        (format(IN_HISTORY), no()),
        (format(IN_CLOUD), no()),
    ]);
    if let Err(error) = lent {
        clipboard.replace(&before).ok();
        return Err(error);
    }
    Ok(Lent { before })
}

/// Windows wants text on the clipboard to have these: a plain text field shows
/// lines that end otherwise as one.
fn with_windows_line_ends(text: &str) -> String {
    super::with_unix_line_ends(text).replace('\n', "\r\n")
}

impl Lent {
    /// Whether the text is still there.
    pub(super) fn is_there(&self) -> bool {
        is_available(format(OWN))
    }

    /// Puts back what was there, unless something else is by now.
    pub(super) fn give_back(self) -> anyhow::Result<()> {
        let mut clipboard = Clipboard::open()?;
        // While it is open, no one else can change it.
        if self.is_there() {
            clipboard.replace(&self.before)?;
        }
        Ok(())
    }
}

/// The clipboard, open to this thread alone until this is dropped.
struct Clipboard {
    /// It is open to one thread, which has to close it.
    _not_send: std::marker::PhantomData<*const ()>,
}

impl Clipboard {
    fn open() -> anyhow::Result<Self> {
        let deadline = Instant::now() + OPEN_TIMEOUT;
        loop {
            // SAFETY: passes no pointers. Closed when the value is dropped.
            match unsafe { OpenClipboard(None) } {
                Ok(()) => {
                    return Ok(Self {
                        _not_send: std::marker::PhantomData,
                    });
                }
                Err(error) if Instant::now() >= deadline => {
                    return Err(error).context("another app keeps the clipboard open");
                }
                Err(_) => thread::sleep(OPEN_INTERVAL),
            }
        }
    }

    /// Everything on it. Fails when that cannot be kept.
    fn save(&self) -> anyhow::Result<Vec<(u32, Data)>> {
        let deadline = Instant::now() + SAVE_TIMEOUT;
        // Before any of it is read. A password manager clears a secret after
        // a while, and would not recognize it any more.
        anyhow::ensure!(!self.is_secret(), "it holds a secret");
        anyhow::ensure!(
            !is_available(format(VIRTUAL_FILES)),
            "it holds files that only their app can hand over"
        );

        let mut saved = Vec::new();
        let mut last = 0;
        loop {
            // SAFETY: passes no pointers; the clipboard is open.
            last = unsafe { EnumClipboardFormats(last) };
            if last == 0 {
                break;
            }
            anyhow::ensure!(Instant::now() < deadline, "the app took too long");
            match kind(last) {
                Kind::Made => {}
                Kind::Unkeepable => anyhow::bail!("its app has to draw it"),
                Kind::Metafile => saved.extend(metafile(last).map(|data| (last, data))),
                // What the app does not hand over here is for apps that ask
                // it through COM, beside formats for all.
                Kind::Memory => saved.extend(memory(last).map(|data| (last, data))),
            }
        }
        Ok(saved)
    }

    fn is_secret(&self) -> bool {
        let is_kept_out = matches!(
            memory(format(IN_HISTORY)),
            Some(Data::Memory(value)) if value.starts_with(&0u32.to_le_bytes())
        );
        is_available(format(EXCLUDED)) || is_available(format(IGNORED)) || is_kept_out
    }

    /// Puts `contents` in the place of what is there.
    fn replace(&mut self, contents: &[(u32, Data)]) -> anyhow::Result<()> {
        // SAFETY: passes no pointers; the clipboard is open.
        unsafe { EmptyClipboard() }.context("emptying the clipboard")?;
        for (format, data) in contents {
            data.put(*format).context("filling the clipboard")?;
        }
        Ok(())
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        // SAFETY: passes no pointers; this thread opened it.
        if let Err(error) = unsafe { CloseClipboard() } {
            tracing::warn!("could not close the clipboard: {error}");
        }
    }
}

/// How to keep a format.
#[derive(Debug, PartialEq)]
enum Kind {
    Memory,
    Metafile,
    /// Windows makes it from another format when an app asks for it.
    Made,
    /// Only the app that copied it can do something with it.
    Unkeepable,
}

fn kind(format: u32) -> Kind {
    let Ok(format) = u16::try_from(format) else {
        return Kind::Memory;
    };
    match CLIPBOARD_FORMAT(format) {
        // From a device independent bitmap, which is there whenever one of
        // these is, and from an enhanced metafile.
        CF_BITMAP | CF_PALETTE | CF_METAFILEPICT => Kind::Made,
        CF_ENHMETAFILE => Kind::Metafile,
        CF_OWNERDISPLAY | CF_DSPTEXT | CF_DSPBITMAP | CF_DSPMETAFILEPICT | CF_DSPENHMETAFILE => {
            Kind::Unkeepable
        }
        CLIPBOARD_FORMAT(format)
            if (CF_PRIVATEFIRST.0..=CF_PRIVATELAST.0).contains(&format)
                || (CF_GDIOBJFIRST.0..=CF_GDIOBJLAST.0).contains(&format) =>
        {
            Kind::Unkeepable
        }
        _ => Kind::Memory,
    }
}

/// The number that goes with a name, the same in every app.
fn format(name: PCWSTR) -> u32 {
    // SAFETY: the names here are constants that end with a zero.
    unsafe { RegisterClipboardFormatW(name) }
}

fn is_available(format: u32) -> bool {
    // SAFETY: passes no pointers.
    unsafe { IsClipboardFormatAvailable(format) }.is_ok()
}

/// What is on the clipboard in `format`, which holds memory. `None` when the
/// app does not hand it over. The clipboard must be open.
fn memory(format: u32) -> Option<Data> {
    // SAFETY: the handle is the clipboard's and stays valid until that is
    // closed. It is one of memory in every format this is called with, which
    // is as long as `GlobalSize` says while it is locked.
    unsafe {
        let memory = HGLOBAL(GetClipboardData(format).ok()?.0);
        let start = GlobalLock(memory);
        if start.is_null() {
            return None;
        }
        let contents = std::slice::from_raw_parts(start.cast::<u8>(), GlobalSize(memory)).to_vec();
        // "Fails" when nothing else has it locked.
        let _ = GlobalUnlock(memory);
        Some(Data::Memory(contents))
    }
}

/// As [`memory`], for a format that holds an enhanced metafile.
fn metafile(format: u32) -> Option<Data> {
    // SAFETY: as above, for a handle of a metafile. The binding passes the
    // length of the buffer along.
    unsafe {
        let metafile = HENHMETAFILE(GetClipboardData(format).ok()?.0);
        let mut contents = vec![0; usize::try_from(GetEnhMetaFileBits(metafile, None)).ok()?];
        let length = GetEnhMetaFileBits(metafile, Some(&mut contents));
        (length > 0).then_some(Data::Metafile(contents))
    }
}

impl Data {
    /// Puts it on the clipboard, which must be open and Hermit's.
    fn put(&self, format: u32) -> windows::core::Result<()> {
        match self {
            // SAFETY: the memory is ours and as long as `contents`, or longer.
            // The clipboard owns it once it took it, and we do when not.
            Self::Memory(contents) => unsafe {
                // Of no bytes at all, it could not be locked.
                let memory = GlobalAlloc(GMEM_MOVEABLE, contents.len().max(1))?;
                let start = GlobalLock(memory);
                if start.is_null() {
                    let error = windows::core::Error::from_thread();
                    GlobalFree(Some(memory)).ok();
                    return Err(error);
                }
                std::ptr::copy_nonoverlapping(contents.as_ptr(), start.cast(), contents.len());
                let _ = GlobalUnlock(memory);
                SetClipboardData(format, Some(HANDLE(memory.0))).inspect_err(|_| {
                    GlobalFree(Some(memory)).ok();
                })?;
            },
            // SAFETY: as above, for a handle of a metafile.
            Self::Metafile(contents) => unsafe {
                let metafile = SetEnhMetaFileBits(contents);
                if metafile.is_invalid() {
                    // Without a handle, it would promise the contents for later.
                    return Err(windows::core::Error::from_thread());
                }
                SetClipboardData(format, Some(HANDLE(metafile.0))).inspect_err(|_| {
                    let _ = DeleteEnhMetaFile(Some(metafile));
                })?;
            },
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Ole::{
        CF_BITMAP, CF_DIB, CF_HDROP, CF_OWNERDISPLAY, CF_PRIVATEFIRST,
    };

    use super::{Kind, kind, with_windows_line_ends};

    #[test]
    fn line_ends_become_windows_ones() {
        assert_eq!(with_windows_line_ends("a\nb\r\nc\r"), "a\r\nb\r\nc\r\n");
    }

    #[test]
    fn each_format_is_kept_the_way_it_can_be() {
        assert_eq!(kind(CF_DIB.0.into()), Kind::Memory);
        assert_eq!(kind(CF_HDROP.0.into()), Kind::Memory);
        // One an app registered, such as "HTML Format".
        assert_eq!(kind(0xC001), Kind::Memory);
        assert_eq!(kind(CF_BITMAP.0.into()), Kind::Made);
        assert_eq!(kind(CF_OWNERDISPLAY.0.into()), Kind::Unkeepable);
        assert_eq!(kind(CF_PRIVATEFIRST.0.into()), Kind::Unkeepable);
    }
}
