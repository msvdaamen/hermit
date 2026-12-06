//! Image files drawn at exactly the size they are shown at.
//!
//! `img(path)` uploads a file at its own resolution (an SVG at its intrinsic
//! size) and lets the GPU shrink it, without smoothing. App icons are often
//! 48 to 512 pixels shown at 24, and come out jagged. Here the file is
//! rasterized for the display's pixels instead: SVGs rendered at that size,
//! bitmaps resampled with a smoothing filter, and macOS app bundles and
//! Windows shortcuts drawn by the system at that size.

use std::path::Path;
use std::sync::Arc;

use anyhow::Context as _;
use gpui_kit::*;
use image::imageops::{self, FilterType};
use image::{Frame, Rgba32FImage};

use crate::icon_set::IconSet;

/// An icon shown as a `size` square, sharp at any display scale: drawn from
/// the file made for the display's size, rasterized at exactly that size.
/// Non-square images keep their aspect ratio, centered.
pub fn crisp_image(icon: IconSet, size: Rems) -> Img {
    let source = ImageSource::Custom(Arc::new(move |window, cx| {
        let pixels = size
            .to_pixels(window.rem_size())
            .scale(window.scale_factor())
            .as_f32()
            .round()
            .max(1.) as u32;
        let request = Request {
            path: icon.for_pixels(pixels).clone(),
            pixels,
        };
        window.use_asset::<Rasterized>(&request, cx)
    }));
    img(source).size(size)
}

/// One file at one size. The asset cache keys on it, so a display with a
/// different scale gets its own copy.
#[derive(Clone, Hash, PartialEq, Eq)]
struct Request {
    path: Arc<Path>,
    /// The width and height of the box, in device pixels.
    pixels: u32,
}

enum Rasterized {}

impl Asset for Rasterized {
    type Source = Request;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(request: Request, cx: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let svg_renderer = cx.svg_renderer();
        // GPUI runs this on a background thread.
        async move {
            rasterize(&request, &svg_renderer)
                .map_err(|error| ImageCacheError::Other(Arc::new(error)))
        }
    }
}

fn rasterize(request: &Request, svg_renderer: &SvgRenderer) -> anyhow::Result<Arc<RenderImage>> {
    #[cfg(target_os = "macos")]
    if request
        .path
        .extension()
        .is_some_and(|extension| extension == "app")
    {
        let icon = crate::bundle_icon::render(&request.path, request.pixels)
            .context("drawing the app's icon")?;
        return Ok(Arc::new(RenderImage::new(vec![Frame::new(resample(
            icon.into(),
            request.pixels,
        ))])));
    }
    #[cfg(target_os = "windows")]
    if request
        .path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"))
    {
        let icon = crate::shortcut_icon::render(&request.path, request.pixels)
            .context("drawing the shortcut's icon")?;
        return Ok(Arc::new(RenderImage::new(vec![Frame::new(resample(
            icon.into(),
            request.pixels,
        ))])));
    }
    let bytes = std::fs::read(&request.path).context("reading the image")?;
    let is_svg = request.path.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("svg") || extension.eq_ignore_ascii_case("svgz")
    });
    if is_svg {
        let svg = svg_renderer.parse_svg(&bytes).context("parsing the SVG")?;
        let width = DevicePixels(request.pixels as i32);
        // Fits the width; app icons are square, and taller ones are rare.
        return Ok(svg_renderer.render_parsed(&svg, SvgSize::Size(size(width, width)))?);
    }
    let image = image::load_from_memory(&bytes).context("decoding the image")?;
    Ok(Arc::new(RenderImage::new(vec![Frame::new(resample(
        image,
        request.pixels,
    ))])))
}

/// Scales a bitmap to fit a `pixels` square, as BGRA for GPUI.
///
/// Resamples with premultiplied alpha: otherwise the color of transparent
/// pixels (usually black) bleeds into the icon's edges as a dark fringe.
fn resample(image: image::DynamicImage, pixels: u32) -> image::RgbaImage {
    let (width, height) = (image.width(), image.height());
    let scale = pixels as f32 / width.max(height) as f32;
    let target_width = ((width as f32 * scale).round() as u32).max(1);
    let target_height = ((height as f32 * scale).round() as u32).max(1);

    let mut premultiplied: Rgba32FImage = image.into_rgba32f();
    for pixel in premultiplied.pixels_mut() {
        let alpha = pixel[3];
        for channel in &mut pixel.0[..3] {
            *channel *= alpha;
        }
    }
    let resized = imageops::resize(
        &premultiplied,
        target_width,
        target_height,
        FilterType::CatmullRom,
    );

    let mut bgra = image::RgbaImage::new(target_width, target_height);
    for (out, pixel) in bgra.pixels_mut().zip(resized.pixels()) {
        let alpha = pixel[3].clamp(0., 1.);
        let straight = |channel: f32| {
            let value = if alpha > 0. { channel / alpha } else { 0. };
            (value.clamp(0., 1.) * 255.).round() as u8
        };
        *out = image::Rgba([
            straight(pixel[2]),
            straight(pixel[1]),
            straight(pixel[0]),
            (alpha * 255.).round() as u8,
        ]);
    }
    bgra
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's `test` macro would shadow Rust's `#[test]`.
    use super::resample;

    #[test]
    fn fits_the_box_and_keeps_the_aspect_ratio() {
        let image = image::DynamicImage::new_rgba8(256, 128);
        let resized = resample(image, 24);
        assert_eq!(resized.dimensions(), (24, 12));
    }

    #[test]
    fn keeps_edges_free_of_a_dark_fringe() {
        // An opaque white square on a transparent black background.
        let mut image = image::RgbaImage::new(64, 64);
        for (x, y, pixel) in image.enumerate_pixels_mut() {
            if (16..48).contains(&x) && (16..48).contains(&y) {
                *pixel = image::Rgba([255, 255, 255, 255]);
            }
        }
        let resized = resample(image::DynamicImage::ImageRgba8(image), 16);
        // Every partly covered pixel is still white, only less opaque.
        for pixel in resized.pixels().filter(|pixel| pixel[3] > 0) {
            assert!(
                pixel[0] > 250 && pixel[1] > 250 && pixel[2] > 250,
                "{pixel:?}"
            );
        }
    }

    #[test]
    fn swaps_to_bgra() {
        let image = image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]));
        let resized = resample(image::DynamicImage::ImageRgba8(image), 2);
        assert_eq!(resized.get_pixel(0, 0).0, [0, 0, 255, 255]);
    }
}
