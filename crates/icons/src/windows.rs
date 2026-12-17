//! The icons Explorer shows for Start menu shortcuts, drawn by Windows.
//!
//! A shortcut's icon can come from the shortcut, from the program it points
//! to, or from an `.ico` or a DLL either of them names. Asking the shell for
//! the shortcut's image follows all of those, and picks the icon made for the
//! size asked for.

use std::ffi::c_void;
use std::path::Path;

use anyhow::Context as _;
use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, SIZE};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HBITMAP,
};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY,
};
use windows::core::HSTRING;

/// Draws the icon of the shortcut at `path` to fit a `pixels` square. `None`
/// for anything but a shortcut.
pub(super) fn draw(path: &Path, pixels: u32) -> Option<anyhow::Result<image::RgbaImage>> {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"))
        .then(|| render(path, pixels))
}

/// Draws the icon of the file at `path`, usually a shortcut, to fit a
/// `pixels` square.
fn render(path: &Path, pixels: u32) -> anyhow::Result<image::RgbaImage> {
    let side = i32::try_from(pixels).context("the icon is too large")?;
    // Dropped last, after the shell objects below.
    let _com = Com::start()?;

    // SAFETY: the path is a valid wide string for the length of the call.
    let item: IShellItemImageFactory =
        unsafe { SHCreateItemFromParsingName(&HSTRING::from(path), None) }
            .context("finding the shortcut")?;
    // SAFETY: plain call on a live COM object; the bitmap is ours to delete.
    let bitmap = Bitmap(
        unsafe { item.GetImage(SIZE { cx: side, cy: side }, SIIGBF_ICONONLY) }
            .context("drawing the shortcut's icon")?,
    );
    bitmap.read()
}

/// COM on the calling thread, for as long as this lives. GPUI runs icon work
/// on the Windows thread pool, whose threads must be left as they were found.
struct Com {
    started: bool,
}

impl Com {
    fn start() -> anyhow::Result<Self> {
        // SAFETY: balanced by `CoUninitialize` in `drop` when it succeeds.
        let result =
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        // The thread already joined the multithreaded apartment, where the
        // shell works too; that isn't ours to leave.
        if result == RPC_E_CHANGED_MODE {
            return Ok(Self { started: false });
        }
        result.ok().context("starting COM")?;
        Ok(Self { started: true })
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.started {
            // SAFETY: matches the successful `CoInitializeEx` in `start`.
            unsafe { CoUninitialize() };
        }
    }
}

/// A bitmap the shell handed over, deleted when dropped.
struct Bitmap(HBITMAP);

impl Bitmap {
    /// The bitmap's pixels, top row first, with straight alpha.
    fn read(&self) -> anyhow::Result<image::RgbaImage> {
        let mut info = BITMAP::default();
        // SAFETY: `info` is a `BITMAP` of the size passed.
        let written = unsafe {
            GetObjectW(
                self.0.into(),
                size_of::<BITMAP>() as i32,
                Some((&raw mut info).cast::<c_void>()),
            )
        };
        anyhow::ensure!(written != 0, "reading the icon's size");
        let width = info.bmWidth;
        let height = info.bmHeight.abs();
        anyhow::ensure!(width > 0 && height > 0, "the icon is empty");

        let mut header = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative: rows top to bottom.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        // 32-bit rows need no padding.
        let mut bgra = vec![0; width as usize * height as usize * 4];
        // SAFETY: `bgra` holds `height` rows of 32-bit pixels, as `header`
        // describes; the bitmap isn't selected into any device context.
        let rows = unsafe {
            let dc = CreateCompatibleDC(None);
            let rows = GetDIBits(
                dc,
                self.0,
                0,
                height as u32,
                Some(bgra.as_mut_ptr().cast()),
                &raw mut header,
                DIB_RGB_COLORS,
            );
            let _ = DeleteDC(dc);
            rows
        };
        anyhow::ensure!(rows == height, "reading the icon's pixels");
        straighten(&bgra, width as u32, height as u32)
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        // SAFETY: the shell gave up the bitmap to us, and nothing else uses it.
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

/// Turns the shell's premultiplied BGRA pixels into straight RGBA.
///
/// Old icons without an alpha channel come back with every alpha at zero;
/// those are opaque, not invisible. An image with nothing in it at all is an
/// error, so the result shows its fallback symbol rather than a black square.
fn straighten(bgra: &[u8], width: u32, height: u32) -> anyhow::Result<image::RgbaImage> {
    let (pixels, _) = bgra.as_chunks::<4>();
    let has_alpha = pixels.iter().any(|pixel| pixel[3] != 0);
    anyhow::ensure!(
        has_alpha || pixels.iter().any(|pixel| pixel[..3] != [0, 0, 0]),
        "the icon is blank"
    );
    let mut image = image::RgbaImage::new(width, height);
    let (out, _) = image.as_chunks_mut::<4>();
    for (out, pixel) in out.iter_mut().zip(pixels) {
        let [blue, green, red, alpha] = *pixel;
        if !has_alpha {
            *out = [red, green, blue, 255];
            continue;
        }
        let straight = |channel: u8| {
            if alpha == 0 {
                0
            } else {
                ((u32::from(channel) * 255 + u32::from(alpha) / 2) / u32::from(alpha)).min(255)
                    as u8
            }
        };
        *out = [straight(red), straight(green), straight(blue), alpha];
    }
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::path::PathBuf;

    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::Interface as _;

    fn explorer() -> PathBuf {
        let windows = std::env::var_os("SystemRoot").expect("SystemRoot is set");
        Path::new(&windows).join("explorer.exe")
    }

    /// Saves a shortcut to `target` at `path`, as installers do.
    fn create_shortcut(path: &Path, target: &Path) -> windows::core::Result<()> {
        let _com = Com::start().expect("COM starts");
        // SAFETY: plain calls on live COM objects, with valid wide strings.
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(target))?;
            link.cast::<IPersistFile>()?
                .Save(&HSTRING::from(path), true)
        }
    }

    #[test]
    fn draws_a_program_icon_at_the_size_asked_for() {
        let icon = render(&explorer(), 48).expect("the icon draws");
        assert_eq!(icon.dimensions(), (48, 48));
        assert!(
            icon.pixels().any(|pixel| pixel[3] == 255),
            "the icon is blank"
        );
    }

    #[test]
    fn draws_a_shortcut_as_its_target_without_the_arrow() {
        let shortcut = std::env::temp_dir().join(format!("hermit-test-{}.lnk", std::process::id()));
        create_shortcut(&shortcut, &explorer()).expect("the shortcut saves");
        let drawn = render(&shortcut, 48);
        let _ = std::fs::remove_file(&shortcut);

        // Start shows a shortcut's icon without the arrow Explorer adds.
        let drawn = drawn.expect("the shortcut's icon draws");
        let target = render(&explorer(), 48).expect("the program's icon draws");
        assert!(
            drawn == target,
            "the shortcut's icon differs from its target's"
        );
    }

    #[test]
    fn unpremultiplies_and_swaps_to_rgba() {
        // Half-transparent red, then fully transparent.
        let bgra = [0, 0, 128, 128, 0, 0, 0, 0];
        let image = straighten(&bgra, 2, 1).unwrap();
        assert_eq!(image.get_pixel(0, 0).0, [255, 0, 0, 128]);
        assert_eq!(image.get_pixel(1, 0).0, [0, 0, 0, 0]);
    }

    #[test]
    fn treats_an_icon_without_alpha_as_opaque() {
        let bgra = [10, 20, 30, 0, 40, 50, 60, 0];
        let image = straighten(&bgra, 2, 1).unwrap();
        assert_eq!(image.get_pixel(0, 0).0, [30, 20, 10, 255]);
        assert_eq!(image.get_pixel(1, 0).0, [60, 50, 40, 255]);
    }

    #[test]
    fn an_empty_icon_is_an_error() {
        assert!(straighten(&[0; 8], 2, 1).is_err());
    }
}
