//! The icons Finder shows for app bundles, drawn by macOS.
//!
//! A bundle names its icon in `Info.plist`, as an `.icns` file or, in newer
//! apps, an entry in a compiled asset catalog (`Assets.car`) that only macOS
//! reads. Asking the system for the icon covers both, and gives the shape
//! Finder and the Dock show it in.

use std::path::Path;
use std::ptr;

use anyhow::Context as _;
use objc2::AnyThread as _;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{
    NSBitmapImageRep, NSCompositingOperation, NSDeviceRGBColorSpace, NSGraphicsContext,
    NSImageInterpolation, NSWorkspace,
};
use objc2_foundation::{NSInteger, NSPoint, NSRect, NSSize, NSString};

/// Draws the icon of the app bundle at `path` as a `pixels` square. `None`
/// for anything but a bundle.
pub(super) fn draw(path: &Path, pixels: u32) -> Option<anyhow::Result<image::RgbaImage>> {
    path.extension()
        .is_some_and(|extension| extension == "app")
        .then(|| render(path, pixels))
}

/// Draws the icon of the bundle at `bundle` as a `pixels` square.
///
/// GPUI calls this on its background threads, several at once. Apple
/// documents NSWorkspace's icon lookups as safe from any thread (Chromium's
/// icon loader relies on it too), and the bitmap drawn into belongs to the
/// calling thread alone.
fn render(bundle: &Path, pixels: u32) -> anyhow::Result<image::RgbaImage> {
    let path = bundle.to_str().context("the bundle's path is not UTF-8")?;
    let side = NSInteger::try_from(pixels).context("the icon is too large")?;
    // AppKit autoreleases objects it returns; nothing drains them on GPUI's
    // background threads otherwise.
    autoreleasepool(|_| {
        let icon = NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(path));

        // SAFETY: no planes, so AppKit allocates the pixels itself; the color
        // space name is an AppKit constant.
        let bitmap = unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(),
                ptr::null_mut(),
                side,
                side,
                8,
                4,
                true,
                false,
                NSDeviceRGBColorSpace,
                0,
                0,
            )
        }
        .context("allocating a bitmap for the icon")?;
        let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)
            .context("drawing into the icon's bitmap")?;

        // The current context is per thread; put back whatever was there.
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&context));
        context.setImageInterpolation(NSImageInterpolation::High);
        let size = f64::from(pixels);
        // The image picks the representation made for this size.
        icon.drawInRect_fromRect_operation_fraction(
            NSRect::new(NSPoint::new(0., 0.), NSSize::new(size, size)),
            NSRect::ZERO,
            NSCompositingOperation::Copy,
            1.,
        );
        context.flushGraphics();
        NSGraphicsContext::restoreGraphicsState_class();

        let stride = usize::try_from(bitmap.bytesPerRow()).context("reading the icon's bitmap")?;
        let data = bitmap.bitmapData();
        anyhow::ensure!(!data.is_null(), "the icon's bitmap has no pixels");
        // SAFETY: the bitmap holds `pixels` rows of `stride` bytes, and lives
        // until the end of this closure.
        let rows = unsafe { std::slice::from_raw_parts(data, stride * pixels as usize) };
        Ok(unpremultiply(rows, stride, pixels))
    })
}

/// Turns AppKit's premultiplied RGBA rows, each `stride` bytes long, into a
/// `pixels` square with straight alpha.
fn unpremultiply(rows: &[u8], stride: usize, pixels: u32) -> image::RgbaImage {
    let width = pixels as usize * 4;
    let mut image = image::RgbaImage::new(pixels, pixels);
    for (out, row) in image.chunks_exact_mut(width).zip(rows.chunks_exact(stride)) {
        let (out, _) = out.as_chunks_mut::<4>();
        let (row, _) = row[..width].as_chunks::<4>();
        for (out, pixel) in out.iter_mut().zip(row) {
            let alpha = pixel[3];
            for (out, &channel) in out[..3].iter_mut().zip(&pixel[..3]) {
                *out = if alpha == 0 {
                    0
                } else {
                    ((u32::from(channel) * 255 + u32::from(alpha) / 2) / u32::from(alpha)).min(255)
                        as u8
                };
            }
            out[3] = alpha;
        }
    }
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_an_app_icon_at_the_size_asked_for() {
        let icon =
            render(Path::new("/System/Applications/Calculator.app"), 48).expect("the icon draws");
        assert_eq!(icon.dimensions(), (48, 48));
        assert!(
            icon.pixels().any(|pixel| pixel[3] == 255),
            "the icon is blank"
        );
    }

    #[test]
    fn unpremultiplies_and_skips_row_padding() {
        // Two pixels a row, padded to 12 bytes: half-transparent red, then
        // fully transparent.
        let rows = [
            128, 0, 0, 128, 0, 0, 0, 0, 9, 9, 9, 9, //
            128, 0, 0, 128, 0, 0, 0, 0, 9, 9, 9, 9,
        ];
        let image = unpremultiply(&rows, 12, 2);
        assert_eq!(image.get_pixel(0, 0).0, [255, 0, 0, 128]);
        assert_eq!(image.get_pixel(1, 1).0, [0, 0, 0, 0]);
    }
}
