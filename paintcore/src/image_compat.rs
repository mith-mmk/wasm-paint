//! A small image-rs-style workflow backed by paintcore and WML2.
//!
//! This is functional compatibility, not a source-compatible replacement for
//! the `image` crate. Storage is straight RGBA8. Decoding preserves warnings;
//! processing uses paintcore's existing algorithms and their pixel semantics.
//! No `image` dependency or second raster-processing implementation is used.
//!
//! ```
//! use paintcore::image_compat::{load_from_memory, ImageFormat, RgbaImage};
//!
//! let image = RgbaImage::from_raw(1, 1, vec![255, 0, 0, 128])?;
//! let png = image.encode_to_vec(ImageFormat::Png)?;
//! let decoded = load_from_memory(&png)?;
//! assert_eq!(decoded.image.as_raw(), image.as_raw());
//! let lighter = decoded.image.brighten(16)?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use crate::affine::{Affine, InterpolationAlgorithm};
use crate::canvas::Screen;
use crate::layer::{Layer, checked_buffer_len};
use bin_rs::reader::StreamReader;
use std::collections::HashMap;
use std::io::Write;
use wml2::draw::DecodeOptions;
use wml2::draw::{ImageBuffer, image_to};
use wml2::metadata::DataMap;

pub use wml2::error::{ImgError, ImgErrorKind};
pub use wml2::limits::{DecodeLimitExceeded, DecodeLimits};
pub use wml2::util::ImageFormat;
pub use wml2::warning::{ImgWarning, ImgWarnings};

/// Preserves original WML2, callback, allocation, and I/O error types.
pub type ImageResult<T> = Result<T, Box<dyn std::error::Error>>;

/// A decoded first image plus all warnings returned by the decoder.
///
/// Animation is deliberately limited to the first image in this API. Use the
/// existing `Canvas` and WML2 callback APIs when animation frames are needed.
pub struct DecodedImage {
    pub image: RgbaImage,
    pub warnings: Option<ImgWarnings>,
}

/// An owned, checked, straight-alpha RGBA8 raster backed by a paintcore `Layer`.
pub struct RgbaImage {
    layer: Layer,
}

/// A read-only rectangle borrowing an existing [`RgbaImage`] without copying.
///
/// Coordinates are local to the view. Each row is packed RGBA8, but neighboring
/// rows may have gaps in the parent buffer. Use [`Self::rows`] rather than
/// assuming the whole rectangle is contiguous. Layer position/opacity are not
/// applied. A view cannot outlive its image or coexist with mutable pixel access.
#[derive(Clone, Copy)]
pub struct RgbaView<'a> {
    image: &'a RgbaImage,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

impl RgbaView<'_> {
    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Borrows one pixel, or returns `None` outside this view's dimensions.
    pub fn get_pixel(&self, x: u32, y: u32) -> Option<&[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        self.image.get_pixel(self.x + x, self.y + y)
    }

    /// Borrows a row of exactly `width * 4` bytes, excluding parent-row padding.
    /// An in-bounds row of a zero-width view is empty; other invalid rows are `None`.
    pub fn row(&self, y: u32) -> Option<&[u8]> {
        if y >= self.height {
            return None;
        }
        if self.width == 0 {
            return Some(&self.image.as_raw()[..0]);
        }
        let start = self.image.pixel_offset(self.x, self.y + y)?;
        Some(&self.image.as_raw()[start..start + self.width as usize * 4])
    }

    /// Iterates exactly `height` rows, from top to bottom, without allocating.
    pub fn rows(&self) -> impl ExactSizeIterator<Item = &[u8]> + DoubleEndedIterator + '_ {
        (0..self.height).map(|y| self.row(y).expect("validated view row"))
    }

    /// Copies this rectangle into an independent packed image.
    /// Raw samples, including RGB at zero alpha, are unchanged. Source metadata
    /// is not copied because its dimensions/orientation may no longer apply.
    pub fn to_image(&self) -> ImageResult<RgbaImage> {
        let mut result = RgbaImage::new(self.width, self.height)?;
        if self.width != 0 && self.height != 0 {
            for (source, destination) in self.rows().zip(
                result
                    .as_raw_mut()
                    .chunks_exact_mut(self.width as usize * 4),
            ) {
                destination.copy_from_slice(source);
            }
        }
        Ok(result)
    }
}

fn invalid_parameter(message: &str) -> Box<dyn std::error::Error> {
    Box::new(ImgError::new_const(
        ImgErrorKind::InvalidParameter,
        message.to_owned(),
    ))
}

impl RgbaImage {
    /// Allocates a transparent raster. Allocation and size overflow are errors.
    pub fn new(width: u32, height: u32) -> ImageResult<Self> {
        Ok(Self {
            layer: Layer::try_new("_image_".into(), width, height)?,
        })
    }

    /// Takes ownership without copying. The length must be exactly width*height*4.
    pub fn from_raw(width: u32, height: u32, bytes: Vec<u8>) -> ImageResult<Self> {
        if checked_buffer_len(width, height)? != bytes.len() {
            return Err(invalid_parameter(
                "RGBA8 buffer length does not match dimensions",
            ));
        }
        Ok(Self {
            layer: Layer::new_in("_image_".into(), bytes, width, height),
        })
    }

    /// Takes an existing paintcore layer after validating its pixel buffer.
    /// Layer position, visibility and global opacity do not change raw pixels.
    pub fn from_layer(layer: Layer) -> ImageResult<Self> {
        if checked_buffer_len(layer.width(), layer.height())? != layer.buffer().len() {
            return Err(invalid_parameter(
                "layer buffer length does not match dimensions",
            ));
        }
        Ok(Self { layer })
    }

    pub fn width(&self) -> u32 {
        self.layer.width()
    }

    pub fn height(&self) -> u32 {
        self.layer.height()
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width(), self.height())
    }

    pub fn as_raw(&self) -> &[u8] {
        self.layer.buffer()
    }

    /// Mutates samples without exposing a resizable buffer.
    pub fn as_raw_mut(&mut self) -> &mut [u8] {
        self.layer.buffer_mut()
    }

    // The validated full buffer bounds this multiplication, including on wasm32.
    // Check coordinates first so huge zero-area shapes cannot overflow offsets.
    fn pixel_offset(&self, x: u32, y: u32) -> Option<usize> {
        if x >= self.width() || y >= self.height() {
            return None;
        }
        Some((y as usize * self.width() as usize + x as usize) * 4)
    }

    /// Borrows a straight RGBA8 pixel, or returns `None` for invalid coordinates.
    pub fn get_pixel(&self, x: u32, y: u32) -> Option<&[u8; 4]> {
        let offset = self.pixel_offset(x, y)?;
        self.as_raw()[offset..offset + 4].try_into().ok()
    }

    /// Mutably borrows a pixel without blending or changing the buffer's shape.
    /// Invalid coordinates return `None` rather than clipping or panicking.
    pub fn get_pixel_mut(&mut self, x: u32, y: u32) -> Option<&mut [u8; 4]> {
        let offset = self.pixel_offset(x, y)?;
        (&mut self.as_raw_mut()[offset..offset + 4]).try_into().ok()
    }

    /// Iterates borrowed pixels in row-major order without allocating.
    pub fn pixels(&self) -> std::slice::Iter<'_, [u8; 4]> {
        self.as_raw().as_chunks::<4>().0.iter()
    }

    /// Iterates mutable pixels in row-major order without resizing the buffer.
    pub fn pixels_mut(&mut self) -> std::slice::IterMut<'_, [u8; 4]> {
        self.as_raw_mut().as_chunks_mut::<4>().0.iter_mut()
    }

    /// Borrows a rectangle without copying. Out-of-bounds rectangles are errors,
    /// not silently clamped. Empty rectangles may start on the right/bottom edge
    /// when both coordinate ranges still fit within the image.
    ///
    /// ```
    /// use paintcore::image_compat::RgbaImage;
    /// let mut image = RgbaImage::new(3, 2)?;
    /// *image.get_pixel_mut(2, 1).unwrap() = [10, 20, 30, 0];
    /// let view = image.view(1, 0, 2, 2)?;
    /// assert_eq!(view.get_pixel(1, 1), Some(&[10, 20, 30, 0]));
    /// let owned = view.to_image()?;
    /// assert_eq!(owned.dimensions(), (2, 2));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn view(&self, x: u32, y: u32, width: u32, height: u32) -> ImageResult<RgbaView<'_>> {
        if x > self.width()
            || y > self.height()
            || width > self.width() - x
            || height > self.height() - y
        {
            return Err(invalid_parameter(
                "view rectangle is outside image dimensions",
            ));
        }
        Ok(RgbaView {
            image: self,
            x,
            y,
            width,
            height,
        })
    }

    /// Returns an independent, checked rectangular copy with no source metadata.
    /// Uses the same bounds and empty-rectangle policy as [`Self::view`].
    pub fn crop(&self, x: u32, y: u32, width: u32, height: u32) -> ImageResult<Self> {
        self.view(x, y, width, height)?.to_image()
    }

    pub fn into_raw(self) -> Vec<u8> {
        self.layer.buffer
    }

    pub fn as_layer(&self) -> &Layer {
        &self.layer
    }

    /// Returns the original layer for paintcore's drawing APIs, without copying.
    pub fn into_layer(self) -> Layer {
        self.layer
    }

    /// Source metadata is retained on decoded images for explicit inspection.
    /// Processing results are new rasters and do not copy source metadata such
    /// as EXIF dimensions, orientation, or profiles that may no longer apply.
    pub fn metadata(&self) -> Option<&HashMap<String, DataMap>> {
        self.layer.metadata.as_ref()
    }

    /// Resizes to exact dimensions using the existing affine sampler.
    ///
    /// Sampling is paintcore's, not a promise of image-rs pixel equivalence.
    /// Empty images and dimensions outside the affine engine's signed range
    /// are rejected instead of silently producing an unchanged/empty result.
    /// Custom Lanczos radii are limited to 1..=64 in this checked adapter;
    /// custom bicubic parameters must be finite. Legacy APIs are unchanged.
    #[allow(deprecated)]
    pub fn resize_exact(
        &self,
        width: u32,
        height: u32,
        algorithm: InterpolationAlgorithm,
    ) -> ImageResult<Self> {
        if [self.width(), self.height(), width, height]
            .iter()
            .any(|&dimension| dimension == 0 || dimension > i32::MAX as u32)
        {
            return Err(invalid_parameter(
                "resize dimensions must be nonzero and fit i32",
            ));
        }
        match &algorithm {
            InterpolationAlgorithm::Lanczos(Some(radius))
            | InterpolationAlgorithm::Lanzcos(Some(radius))
                if !(1..=64).contains(radius) =>
            {
                return Err(invalid_parameter("custom Lanczos radius must be in 1..=64"));
            }
            InterpolationAlgorithm::BicubicAlpha(Some(alpha)) if !alpha.is_finite() => {
                return Err(invalid_parameter("custom bicubic parameter must be finite"));
            }
            _ => {}
        }
        let mut result = Self::new(width, height)?;
        let mut affine = Affine::new();
        affine.scale(
            width as f32 / self.width() as f32,
            height as f32 / self.height() as f32,
        );
        // A resize maps the source origin to the destination origin. The
        // general conversion helper instead pivots around the output center.
        // Use the same zero-origin sampling entry point as Affine::resize,
        // while allowing independent horizontal and vertical scales.
        affine.conversion_with_area_center(
            &self.layer,
            &mut result.layer,
            0.0,
            0.0,
            self.width() as f32,
            self.height() as f32,
            0,
            0,
            width as i32,
            height as i32,
            0.0,
            0.0,
            algorithm,
        );
        Ok(result)
    }

    /// Resizes to fit within `nwidth` x `nheight` while preserving aspect ratio.
    ///
    /// Uses the same checked affine sampler as [`RgbaImage::resize_exact`].
    pub fn resize(
        &self,
        nwidth: u32,
        nheight: u32,
        algorithm: InterpolationAlgorithm,
    ) -> ImageResult<Self> {
        let src_w = self.width();
        let src_h = self.height();
        if [src_w, src_h, nwidth, nheight]
            .iter()
            .any(|&dimension| dimension == 0 || dimension > i32::MAX as u32)
        {
            return Err(invalid_parameter(
                "resize dimensions must be nonzero and fit i32",
            ));
        }
        let ratio_w = nwidth as f64 / src_w as f64;
        let ratio_h = nheight as f64 / src_h as f64;
        let ratio = ratio_w.min(ratio_h);
        let target_w = ((src_w as f64 * ratio).round() as u32).clamp(1, nwidth);
        let target_h = ((src_h as f64 * ratio).round() as u32).clamp(1, nheight);
        self.resize_exact(target_w, target_h, algorithm)
    }

    /// Resizes to fit within `nwidth` x `nheight` using Lanczos3 resampling.
    pub fn thumbnail(&self, nwidth: u32, nheight: u32) -> ImageResult<Self> {
        self.resize(nwidth, nheight, InterpolationAlgorithm::Lanczos3)
    }

    fn permute_pixels(
        &self,
        out_w: u32,
        out_h: u32,
        map_dst: impl Fn(u32, u32) -> (u32, u32),
    ) -> ImageResult<Self> {
        let mut result = Self::new(out_w, out_h)?;
        let src_w = self.width() as usize;
        let dst_w = out_w as usize;
        let src = self.as_raw();
        let dst = result.as_raw_mut();
        for y in 0..self.height() {
            for x in 0..self.width() {
                let (dx, dy) = map_dst(x, y);
                let si = (y as usize * src_w + x as usize) * 4;
                let di = (dy as usize * dst_w + dx as usize) * 4;
                dst[di..di + 4].copy_from_slice(&src[si..si + 4]);
            }
        }
        Ok(result)
    }

    /// Rotates 90 degrees clockwise without interpolation loss.
    pub fn rotate90(&self) -> ImageResult<Self> {
        let h = self.height();
        self.permute_pixels(h, self.width(), |x, y| (h - 1 - y, x))
    }

    /// Rotates 180 degrees without interpolation loss.
    pub fn rotate180(&self) -> ImageResult<Self> {
        let (w, h) = self.dimensions();
        self.permute_pixels(w, h, |x, y| (w - 1 - x, h - 1 - y))
    }

    /// Rotates 270 degrees clockwise (90 degrees counter-clockwise) without interpolation loss.
    pub fn rotate270(&self) -> ImageResult<Self> {
        let w = self.width();
        self.permute_pixels(self.height(), w, |x, y| (y, w - 1 - x))
    }

    /// Flips horizontally (left-to-right) without interpolation loss.
    pub fn fliph(&self) -> ImageResult<Self> {
        let (w, h) = self.dimensions();
        self.permute_pixels(w, h, |x, y| (w - 1 - x, y))
    }

    /// Flips vertically (top-to-bottom) without interpolation loss.
    pub fn flipv(&self) -> ImageResult<Self> {
        let (w, h) = self.dimensions();
        self.permute_pixels(w, h, |x, y| (x, h - 1 - y))
    }

    fn overlap_bounds(
        &self,
        top: &RgbaImage,
        x: i64,
        y: i64,
    ) -> Option<(u32, u32, u32, u32, u32, u32)> {
        let dst_w = i64::from(self.width());
        let dst_h = i64::from(self.height());
        let src_w = i64::from(top.width());
        let src_h = i64::from(top.height());
        let dst_x0 = x.max(0);
        let dst_y0 = y.max(0);
        let dst_x1 = x.saturating_add(src_w).min(dst_w);
        let dst_y1 = y.saturating_add(src_h).min(dst_h);
        if dst_x0 >= dst_x1 || dst_y0 >= dst_y1 {
            return None;
        }
        let src_x0 = (dst_x0 - x) as u32;
        let src_y0 = (dst_y0 - y) as u32;
        let copy_w = (dst_x1 - dst_x0) as u32;
        let copy_h = (dst_y1 - dst_y0) as u32;
        Some((src_x0, src_y0, dst_x0 as u32, dst_y0 as u32, copy_w, copy_h))
    }

    /// Alpha-composites `top` onto `self` at `(x, y)` using SourceOver normal blending.
    pub fn overlay(&mut self, top: &RgbaImage, x: i64, y: i64) -> ImageResult<()> {
        let Some((sx0, sy0, dx0, dy0, copy_w, copy_h)) = self.overlap_bounds(top, x, y) else {
            return Ok(());
        };
        let top_w = top.width() as usize;
        let top_buf = top.as_raw();
        let options = crate::composite::DrawOptions::default();
        for row in 0..copy_h {
            let sy = (sy0 + row) as usize;
            let dy = (dy0 + row) as i32;
            for col in 0..copy_w {
                let si = (sy * top_w + (sx0 + col) as usize) * 4;
                crate::composite::blend_pixel(
                    &mut self.layer,
                    (dx0 + col) as i32,
                    dy,
                    crate::paint::Color::rgba(
                        top_buf[si],
                        top_buf[si + 1],
                        top_buf[si + 2],
                        top_buf[si + 3],
                    ),
                    1.0,
                    options,
                );
            }
        }
        Ok(())
    }

    /// Copies raw RGBA pixels from `top` onto `self` at `(x, y)` without alpha blending.
    pub fn replace(&mut self, top: &RgbaImage, x: i64, y: i64) -> ImageResult<()> {
        let Some((sx0, sy0, dx0, dy0, copy_w, copy_h)) = self.overlap_bounds(top, x, y) else {
            return Ok(());
        };
        let src_w = top.width() as usize;
        let dst_w = self.width() as usize;
        let row_bytes = copy_w as usize * 4;
        let src = top.as_raw();
        let dst = self.as_raw_mut();
        for row in 0..copy_h as usize {
            let si = ((sy0 as usize + row) * src_w + sx0 as usize) * 4;
            let di = ((dy0 as usize + row) * dst_w + dx0 as usize) * 4;
            dst[di..di + row_bytes].copy_from_slice(&src[si..si + row_bytes]);
        }
        Ok(())
    }

    /// Applies a Gaussian blur with standard deviation `sigma`; alpha is filtered via `rgb_filter`.
    pub fn blur(&self, sigma: f32) -> ImageResult<Self> {
        if !sigma.is_finite() || sigma < 0.0 {
            return Err(invalid_parameter("blur sigma must be finite and >= 0"));
        }
        if sigma == 0.0 || self.width() == 0 || self.height() == 0 {
            return Self::from_raw(self.width(), self.height(), self.as_raw().to_vec());
        }
        let size = ((sigma * 6.0).ceil() as usize | 1).clamp(3, 31);
        let kernel = crate::filter::Kernel::gaussian_kernel(size, sigma)?;
        let mut result = Self::new(self.width(), self.height())?;
        crate::filter::rgb_filter(&self.layer, &mut result.layer, &kernel)?;
        Ok(result)
    }

    /// Inverts RGB channels (`255 - c`) while leaving alpha unchanged.
    pub fn invert(&self) -> ImageResult<Self> {
        let mut result = Self::from_raw(self.width(), self.height(), self.as_raw().to_vec())?;
        for px in result.pixels_mut() {
            px[0] = 255 - px[0];
            px[1] = 255 - px[1];
            px[2] = 255 - px[2];
        }
        Ok(result)
    }

    /// Adjusts RGB contrast around midpoint 128 (`contrast` in `image-rs` convention); alpha is unchanged.
    pub fn contrast(&self, contrast: f32) -> ImageResult<Self> {
        if !contrast.is_finite() {
            return Err(invalid_parameter("contrast must be finite"));
        }
        let factor = ((100.0 + contrast) / 100.0).powi(2);
        let mut result = Self::from_raw(self.width(), self.height(), self.as_raw().to_vec())?;
        for px in result.pixels_mut() {
            for c in &mut px[..3] {
                let adjusted = 128.0 + factor * (f32::from(*c) - 128.0);
                *c = adjusted.round().clamp(0.0, 255.0) as u8;
            }
        }
        Ok(result)
    }

    /// Returns neutral RGB with unchanged alpha using paintcore's grayscale.
    pub fn grayscale(&self) -> ImageResult<Self> {
        let mut result = Self::new(self.width(), self.height())?;
        crate::filter::grayscale(&self.layer, &mut result.layer)?;
        Ok(result)
    }

    /// Adds a signed channel offset with saturation; alpha is unchanged.
    pub fn brighten(&self, value: i32) -> ImageResult<Self> {
        let mut result = Self::new(self.width(), self.height())?;
        crate::color::brightness_control(&self.layer, &mut result.layer, value as f32)?;
        Ok(result)
    }

    /// Encodes pixels through WML2. Codec support follows enabled WML2 features.
    /// Source metadata is not implicitly embedded. This initial adapter copies
    /// the pixel buffer into WML2's existing encoder buffer.
    pub fn encode_to_vec(&self, format: ImageFormat) -> ImageResult<Vec<u8>> {
        encode_screen_to_vec(self, format)
    }

    /// Encodes before writing so encoder failure does not modify the writer.
    /// Does not flush or close the caller-owned writer. Write failures may leave
    /// partial output, as with ordinary `Write::write_all`.
    pub fn write_to<W: Write>(&self, writer: &mut W, format: ImageFormat) -> ImageResult<()> {
        write_screen_to(self, writer, format)
    }

    /// Encodes and saves to `path`, inferring the format from the file extension.
    /// Encoding happens before opening/truncating `path`.
    #[cfg(not(target_family = "wasm"))]
    pub fn save<P: AsRef<std::path::Path>>(&self, path: P) -> ImageResult<()> {
        save_screen(self, path)
    }

    /// Encodes with `format` and writes to `path` (encoding before opening `path`).
    #[cfg(not(target_family = "wasm"))]
    pub fn save_with_format<P: AsRef<std::path::Path>>(
        &self,
        path: P,
        format: ImageFormat,
    ) -> ImageResult<()> {
        save_screen_with_format(self, path, format)
    }
}

impl Screen for RgbaImage {
    fn width(&self) -> u32 {
        self.layer.width()
    }

    fn height(&self) -> u32 {
        self.layer.height()
    }

    fn reinit(&mut self, width: u32, height: u32) {
        self.layer.reinit(width, height);
    }

    fn buffer(&self) -> &[u8] {
        self.layer.buffer()
    }

    fn buffer_mut(&mut self) -> &mut [u8] {
        self.layer.buffer_mut()
    }

    fn clear(&mut self) {
        self.layer.clear();
    }

    fn clear_with_color(&mut self, color: u32) {
        self.layer.clear_with_color(color);
    }

    fn alpha(&self) -> Option<u8> {
        self.layer.alpha()
    }

    fn set_alpha(&mut self, alpha: u8) {
        self.layer.set_alpha(alpha);
    }
}

pub(crate) fn encode_screen_to_vec(
    screen: &dyn Screen,
    format: ImageFormat,
) -> ImageResult<Vec<u8>> {
    let mut image = ImageBuffer::from_buffer(
        screen.width() as usize,
        screen.height() as usize,
        screen.buffer().to_vec(),
    );
    image_to(&mut image, format, None)
}

pub(crate) fn write_screen_to<W: Write>(
    screen: &dyn Screen,
    writer: &mut W,
    format: ImageFormat,
) -> ImageResult<()> {
    let encoded = encode_screen_to_vec(screen, format)?;
    writer.write_all(&encoded)?;
    Ok(())
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn save_screen<P: AsRef<std::path::Path>>(
    screen: &dyn Screen,
    path: P,
) -> ImageResult<()> {
    let path = path.as_ref();
    let format = format_from_extension(path)?;
    save_screen_with_format(screen, path, format)
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn save_screen_with_format<P: AsRef<std::path::Path>>(
    screen: &dyn Screen,
    path: P,
    format: ImageFormat,
) -> ImageResult<()> {
    let encoded = encode_screen_to_vec(screen, format)?;
    std::fs::write(path, &encoded)?;
    Ok(())
}

#[cfg(not(target_family = "wasm"))]
fn format_from_extension(path: &std::path::Path) -> ImageResult<ImageFormat> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .ok_or_else(|| invalid_parameter("missing image file extension"))?;
    match ext.as_str() {
        "png" => Ok(ImageFormat::Png),
        "jpg" | "jpeg" => Ok(ImageFormat::Jpeg),
        "gif" => Ok(ImageFormat::Gif),
        "bmp" => Ok(ImageFormat::Bmp),
        "tif" | "tiff" => Ok(ImageFormat::Tiff),
        "webp" => Ok(ImageFormat::Webp),
        _ => Err(invalid_parameter(&format!(
            "unsupported image extension: .{ext}"
        ))),
    }
}

/// Decodes the first image using the existing paintcore Layer callback.
/// WML2's default resource budgets apply; warnings are never silently discarded.
pub fn load_from_memory(bytes: &[u8]) -> ImageResult<DecodedImage> {
    let mut layer = Layer::try_new("_decoded_image_".into(), 0, 0)?;
    let warnings = crate::image::draw_image(&mut layer, bytes, 0)?;
    Ok(DecodedImage {
        image: RgbaImage::from_layer(layer)?,
        warnings,
    })
}

/// Decodes the first image with explicit WML2 resource budgets.
///
/// Input is borrowed through a seekable reader, not copied into a second input
/// buffer. The existing Layer callback still owns the decoded RGBA8 pixels.
/// Limits are independent budgets, not a total peak-memory bound; using
/// [`DecodeLimits::unlimited`] explicitly disables them. Warnings and original
/// errors are preserved, including [`DecodeLimitExceeded`] in error sources.
/// Unlike [`load_from_memory`], the borrowed reader can report `UnexpectedEof`
/// instead of `Other` for truncated input; low-level error text may also differ.
///
/// ```
/// use paintcore::image_compat::{load_from_memory_with_limits, DecodeLimits};
/// let limits = DecodeLimits { input_bytes: 1024 * 1024, ..DecodeLimits::default() };
/// assert!(load_from_memory_with_limits(b"not an image", limits).is_err());
/// ```
pub fn load_from_memory_with_limits(
    bytes: &[u8],
    limits: DecodeLimits,
) -> ImageResult<DecodedImage> {
    decode_reader_with_limits(std::io::Cursor::new(bytes), limits)
}

fn decode_reader_with_limits<R: std::io::BufRead + std::io::Seek>(
    reader: R,
    limits: DecodeLimits,
) -> ImageResult<DecodedImage> {
    let mut layer = Layer::try_new("_decoded_image_".into(), 0, 0)?;
    let warnings = wml2::draw::image_decoder_with_limits(
        &mut StreamReader::new(reader),
        &mut DecodeOptions {
            debug_flag: 0,
            drawer: &mut layer,
        },
        limits,
    )?;
    Ok(DecodedImage {
        image: RgbaImage::from_layer(layer)?,
        warnings,
    })
}

/// Decodes from a buffered seekable reader without reading the whole file first.
#[cfg(not(target_family = "wasm"))]
pub fn read<R: std::io::BufRead + std::io::Seek>(reader: R) -> ImageResult<DecodedImage> {
    read_with_limits(reader, DecodeLimits::default())
}

/// Decodes a native buffered seekable reader with explicit WML2 budgets.
/// I/O errors remain downcastable to their original type. Takes the reader by
/// value; pass `&mut reader` to retain ownership. Position follows the decoder.
#[cfg(not(target_family = "wasm"))]
pub fn read_with_limits<R: std::io::BufRead + std::io::Seek>(
    reader: R,
    limits: DecodeLimits,
) -> ImageResult<DecodedImage> {
    decode_reader_with_limits(reader, limits)
}

/// Opens a native path. Format detection is based on contents, not the suffix.
#[cfg(not(target_family = "wasm"))]
pub fn open<P: AsRef<std::path::Path>>(path: P) -> ImageResult<DecodedImage> {
    open_with_limits(path, DecodeLimits::default())
}

/// Opens and decodes a native path with explicit WML2 budgets.
/// File-open failures preserve their original I/O error type.
#[cfg(not(target_family = "wasm"))]
pub fn open_with_limits<P: AsRef<std::path::Path>>(
    path: P,
    limits: DecodeLimits,
) -> ImageResult<DecodedImage> {
    read_with_limits(std::io::BufReader::new(std::fs::File::open(path)?), limits)
}
