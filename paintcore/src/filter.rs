use crate::canvas::*;
use crate::color::{
    auto_brightness, brightness_control, color_curve, gamma_control, invert_crcb,
    saturation_control,
};
use crate::grayscale::to_grayscale;
use crate::layer::Layer;
use std::{collections::HashMap, io::Error};

const MAX_KERNEL_SIZE: usize = 31;

#[derive(Clone)]
enum FilterType {
    Copy,
    Median(usize),
    Erode(usize),
    Dilate(usize),
    Sharpness,
    Blur,
    Average,
    Smooth,
    Sharpen,
    Shadow,
    Canny,
    Edges,
    EdgeX,
    EdgeY,
    Gaussian,
    Laplacian,
    Laplacian8,
    Emboss,
    Outline,
    Grayscale,
    ObjectExtract,
    CornerDetect,
    Harris,
    Gamma,
    ColorCurve,
    InvertCrCb,
    Saturation,
    Brightness,
    AutoBrightness,
    Threshold,
    Noise,
    Mosaic,
    DropShadow,
    RGBCustom(Kernel),
    LUMCustom(Kernel),
    Unknown,
}

impl From<&str> for FilterType {
    fn from(s: &str) -> Self {
        match s {
            "copy" => FilterType::Copy,
            "median" => FilterType::Median(3),
            "erode" => FilterType::Erode(3),
            "dilate" => FilterType::Dilate(3),
            "sharpness" => FilterType::Sharpness,
            "blur" => FilterType::Blur,
            "average" => FilterType::Average,
            "smooth" => FilterType::Smooth,
            "sharpen" => FilterType::Sharpen,
            "shadow" => FilterType::Shadow,
            "canny" => FilterType::Canny,
            "edge" => FilterType::Edges,
            "edgeX" => FilterType::EdgeX,
            "edgeY" => FilterType::EdgeY,
            "gaussian" => FilterType::Gaussian,
            "laplacian" => FilterType::Laplacian,
            "laplacian8" => FilterType::Laplacian8,
            "emboss" => FilterType::Emboss,
            "outline" => FilterType::Outline,
            "grayscale" => FilterType::Grayscale,
            "objectExtract" | "object_extract" => FilterType::ObjectExtract,
            "cornerDetect" | "corner_detect" => FilterType::CornerDetect,
            "harris" | "harrisEdge" | "harris_edge" => FilterType::Harris,
            "gamma" | "gammaControl" | "gamma_control" => FilterType::Gamma,
            "colorCurve" | "color_curve" => FilterType::ColorCurve,
            "invertCrCb" | "invert_crcb" => FilterType::InvertCrCb,
            "saturation" | "saturationControl" | "saturation_control" => FilterType::Saturation,
            "brightness" | "brightnessControl" | "brightness_control" => FilterType::Brightness,
            "autoBrightness" | "auto_brightness" | "autoLevels" | "auto_levels" => {
                FilterType::AutoBrightness
            }
            "threshold" | "binarize" => FilterType::Threshold,
            "noise" => FilterType::Noise,
            "mosaic" | "pixelate" => FilterType::Mosaic,
            "dropShadow" | "drop_shadow" | "dropshadow" => FilterType::DropShadow,
            "custom" => FilterType::RGBCustom(Kernel::empty()),
            "lumCustom" => FilterType::LUMCustom(Kernel::empty()),
            _ => FilterType::Unknown,
        }
    }
}

/// A convolution kernel stored in column-major form: `matrix[x][y]`.
///
/// The outer vector must contain `width` columns, and every column must
/// contain `height` coefficients. Shape validation is deferred until a
/// filter uses the kernel so the existing constructor API remains intact.
#[derive(Clone)]
pub struct Kernel {
    pub width: usize,
    pub height: usize,
    pub matrix: Vec<Vec<f32>>,
    pub already_nomarized: bool,
}

impl Kernel {
    pub fn new(matrix: [[f32; 3]; 3]) -> Self {
        let matrix = vec![matrix[0].to_vec(), matrix[1].to_vec(), matrix[2].to_vec()];
        Self::from(3, 3, matrix, false)
    }

    pub fn new_already_normalized(matrix: [[f32; 3]; 3]) -> Self {
        let matrix = vec![matrix[0].to_vec(), matrix[1].to_vec(), matrix[2].to_vec()];
        Self::from(3, 3, matrix, true)
    }

    pub fn empty() -> Self {
        let matrix = vec![
            vec![0.0, 0.0, 0.0],
            vec![0.0, 0.0, 0.0],
            vec![0.0, 0.0, 0.0],
        ];
        Self::from(3, 3, matrix, false)
    }
    /// Creates a kernel without changing the legacy infallible constructor.
    ///
    /// `matrix` is column-major: its outer length must equal `width`, and
    /// every inner vector must have length `height`. Invalid dimensions are
    /// reported by the filter that consumes the kernel.
    pub fn from(
        width: usize,
        height: usize,
        matrix: Vec<Vec<f32>>,
        already_nomarized: bool,
    ) -> Self {
        Self {
            width,
            height,
            matrix,
            already_nomarized,
        }
    }

    pub fn gaussian_kernel(size: usize, sigma: f32) -> Result<Self, Error> {
        check_kernel_size(size)?;
        if !sigma.is_finite() || sigma <= 0.0 {
            return Err(Error::other("sigma must be finite and positive"));
        }
        let mut matrix = vec![vec![0.0; size]; size];
        let k = (size / 2) as i32;
        let mut sum = 0.0;
        for y in -k..=k {
            for x in -k..=k {
                let v = (-((x * x + y * y) as f32) / (2.0 * sigma * sigma)).exp();
                matrix[(y + k) as usize][(x + k) as usize] = v;
                sum += v;
            }
        }
        for y in 0..size {
            for x in 0..size {
                matrix[y][x] /= sum;
            }
        }
        Ok(Kernel::from(size, size, matrix, true))
    }

    pub fn average_kernel(size: usize) -> Result<Self, Error> {
        check_kernel_size(size)?;
        let matrix = vec![vec![1.0; size]; size];
        Ok(Kernel::from(size, size, matrix, false))
    }
}

#[inline]
fn rgb_to_yuv(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let r = r as f32;
    let g = g as f32;
    let b = b as f32;
    let y = 0.29900 * r + 0.58700 * g + 0.11400 * b;
    let u = -0.16874 * r - 0.33126 * g + 0.50000 * b;
    let v = 0.50000 * r - 0.41869 * g - 0.081 * b;
    (y, u, v)
}

#[inline]
fn rgb_to_y(r: u8, g: u8, b: u8) -> f32 {
    let r = r as f32;
    let g = g as f32;
    let b = b as f32;

    0.29900 * r + 0.58700 * g + 0.11400 * b
}

#[inline]
fn check_kernel_size(size: usize) -> Result<(), Error> {
    if size == 0 || size.is_multiple_of(2) || size > MAX_KERNEL_SIZE {
        Err(Error::other(
            "kernel size must be an odd value from 1 to 31",
        ))
    } else {
        Ok(())
    }
}

#[inline]
fn validate_kernel(kernel: &Kernel) -> Result<(), Error> {
    check_kernel_size(kernel.width)?;
    check_kernel_size(kernel.height)?;
    if kernel.matrix.len() != kernel.width
        || kernel.matrix.iter().any(|row| row.len() != kernel.height)
    {
        return Err(Error::other(
            "kernel matrix dimensions do not match kernel size",
        ));
    }
    Ok(())
}

#[inline]
fn kernel_coefficient(kernel: &Kernel) -> Result<f32, Error> {
    validate_kernel(kernel)?;
    if kernel.already_nomarized {
        return Ok(1.0);
    }

    let coeff: f32 = kernel.matrix.iter().flatten().copied().sum();
    if !coeff.is_finite() || coeff.abs() <= f32::EPSILON {
        return Err(Error::other(
            "kernel coefficient must be finite and non-zero",
        ));
    }
    Ok(coeff)
}

#[inline]
fn common_extent(src: &dyn Screen, dest: &dyn Screen) -> (usize, usize) {
    (
        (src.width() as usize).min(dest.width() as usize),
        (src.height() as usize).min(dest.height() as usize),
    )
}

#[inline]
fn ensure_dest_initialized(src: &dyn Screen, dest: &mut dyn Screen) -> Result<(), Error> {
    if dest.width() == 0 || dest.height() == 0 {
        dest.reinit(src.width(), src.height());
        if dest.width() != src.width() || dest.height() != src.height() {
            return Err(Error::other("destination buffer initialization failed"));
        }
    }
    Ok(())
}

fn option_kernel_size(options: &Option<HashMap<&str, f32>>) -> Result<usize, Error> {
    let Some(value) = options.as_ref().and_then(|options| options.get("size")) else {
        return Ok(3);
    };
    if !value.is_finite() || value.fract() != 0.0 || *value < 0.0 {
        return Err(Error::other(
            "kernel size must be a finite non-negative integer",
        ));
    }
    let size = *value as usize;
    check_kernel_size(size)?;
    Ok(size)
}

#[inline]
fn yuv_to_rgb(y: f32, u: f32, v: f32) -> (u8, u8, u8) {
    let crr = 1.402;
    let cbg = -0.34414;
    let crg = -0.71414;
    let cbb = 1.772;

    let r = (y + (crr * v)) as i32;
    let g = (y + (cbg * u) + crg * v) as i32;
    let b = (y + (cbb * u)) as i32;

    let r = r.clamp(0, 255) as u8;
    let g = g.clamp(0, 255) as u8;
    let b = b.clamp(0, 255) as u8;

    (r, g, b)
}

pub fn lum_filter(src: &dyn Screen, dest: &mut dyn Screen, kernel: &Kernel) -> Result<(), Error> {
    ensure_dest_initialized(src, dest)?;
    let (width, height) = common_extent(src, dest);

    let matrix = &kernel.matrix;
    let u0 = (kernel.height / 2) as i32;
    let v0 = (kernel.width / 2) as i32;
    let coeff = kernel_coefficient(kernel)?;
    let src_buffer = src.buffer();
    let dest_width = dest.width() as usize;
    let dest_buffer = dest.buffer_mut();

    for y in 0..height {
        for x in 0..width {
            let src_offset = (y * src.width() as usize + x) * 4;
            let dest_offset = (y * dest_width + x) * 4;
            let r = src_buffer[src_offset];
            let g = src_buffer[src_offset + 1];
            let b = src_buffer[src_offset + 2];
            let a = src_buffer[src_offset + 3];
            let mut l = 0.0;
            for u in 0..kernel.height {
                let uu = (y as i32 + u as i32 - u0).clamp(0, src.height() as i32 - 1) as usize
                    * src.width() as usize
                    * 4;
                for v in 0..kernel.width {
                    let vv =
                        (x as i32 + v as i32 - v0).clamp(0, src.width() as i32 - 1) as usize * 4;
                    let r = src_buffer[uu + vv];
                    let g = src_buffer[uu + vv + 1];
                    let b = src_buffer[uu + vv + 2];
                    let ln = rgb_to_y(r, g, b);
                    l += ln * matrix[v][u];
                }
            }
            let l = l / coeff;
            let (_, u, v) = rgb_to_yuv(r, g, b);
            let (r, g, b) = yuv_to_rgb(l, u, v);

            dest_buffer[dest_offset] = r;
            dest_buffer[dest_offset + 1] = g;
            dest_buffer[dest_offset + 2] = b;
            dest_buffer[dest_offset + 3] = a;
        }
    }
    Ok(())
}

pub fn edge_filter(src: &dyn Screen, dest: &mut dyn Screen, kernel: &Kernel) -> Result<(), Error> {
    ensure_dest_initialized(src, dest)?;
    let (width, height) = common_extent(src, dest);

    let matrix = &kernel.matrix;
    let u0 = (kernel.height / 2) as i32;
    let v0 = (kernel.width / 2) as i32;
    let coeff = kernel_coefficient(kernel)?;
    let src_buffer = src.buffer();
    let dest_width = dest.width() as usize;
    let dest_buffer = dest.buffer_mut();

    for y in 0..height {
        for x in 0..width {
            let src_offset = (y * src.width() as usize + x) * 4;
            let dest_offset = (y * dest_width + x) * 4;
            let a = src_buffer[src_offset + 3];
            let mut l = 0.0;
            for u in 0..kernel.height {
                let uu = (y as i32 + u as i32 - u0).clamp(0, src.height() as i32 - 1) as usize
                    * src.width() as usize
                    * 4;
                for v in 0..kernel.width {
                    let vv =
                        (x as i32 + v as i32 - v0).clamp(0, src.width() as i32 - 1) as usize * 4;
                    let r = src_buffer[uu + vv];
                    let g = src_buffer[uu + vv + 1];
                    let b = src_buffer[uu + vv + 2];
                    let ln = rgb_to_y(r, g, b);
                    l += ln * matrix[v][u];
                }
            }
            let l = ((l / coeff).round() as i16 * 255).clamp(0, 255) as u8;

            dest_buffer[dest_offset] = l;
            dest_buffer[dest_offset + 1] = l;
            dest_buffer[dest_offset + 2] = l;
            dest_buffer[dest_offset + 3] = a;
        }
    }
    Ok(())
}

pub fn grayscale(src: &dyn Screen, dest: &mut dyn Screen) -> Result<(), Error> {
    ensure_dest_initialized(src, dest)?;
    let (width, height) = common_extent(src, dest);

    let src_buffer = src.buffer();
    let dest_width = dest.width() as usize;
    let dest_buffer = dest.buffer_mut();

    for y in 0..height {
        for x in 0..width {
            let src_offset = (y * src.width() as usize + x) * 4;
            let dest_offset = (y * dest_width + x) * 4;
            let r = src_buffer[src_offset];
            let g = src_buffer[src_offset + 1];
            let b = src_buffer[src_offset + 2];
            let a = src_buffer[src_offset + 3];
            let (l, _, _) = rgb_to_yuv(r, g, b);
            let l = (l.round() as i16).clamp(0, 255) as u8;

            dest_buffer[dest_offset] = l;
            dest_buffer[dest_offset + 1] = l;
            dest_buffer[dest_offset + 2] = l;
            dest_buffer[dest_offset + 3] = a;
        }
    }
    Ok(())
}

pub fn rgb_filter(src: &dyn Screen, dest: &mut dyn Screen, kernel: &Kernel) -> Result<(), Error> {
    ensure_dest_initialized(src, dest)?;
    let (width, height) = common_extent(src, dest);

    let matrix = &kernel.matrix;
    let u0 = (kernel.height / 2) as i32;
    let v0 = (kernel.width / 2) as i32;
    let coeff = kernel_coefficient(kernel)?;
    let src_buffer = src.buffer();
    let dest_width = dest.width() as usize;
    let dest_buffer = dest.buffer_mut();
    let src_width = src.width() as usize;
    for y in 0..height {
        for x in 0..width {
            let src_offset = (y * src.width() as usize + x) * 4;
            let dest_offset = (y * dest_width + x) * 4;
            let mut r = 0.0;
            let mut g = 0.0;
            let mut b = 0.0;
            let a = src_buffer[src_offset + 3];
            for u in 0..kernel.height {
                let uu = (y as i32 + u as i32 - u0).clamp(0, src.height() as i32 - 1) as usize
                    * src_width
                    * 4;
                for v in 0..kernel.width {
                    let vv = (x as i32 + v as i32 - v0).clamp(0, src_width as i32 - 1) as usize * 4;
                    r += src_buffer[uu + vv] as f32 * matrix[v][u];
                    g += src_buffer[uu + vv + 1] as f32 * matrix[v][u];
                    b += src_buffer[uu + vv + 2] as f32 * matrix[v][u];
                }
            }
            let r = ((r / coeff).round() as i32).clamp(0, 255) as u8;
            let g = ((g / coeff).round() as i32).clamp(0, 255) as u8;
            let b = ((b / coeff).round() as i32).clamp(0, 255) as u8;

            dest_buffer[dest_offset] = r;
            dest_buffer[dest_offset + 1] = g;
            dest_buffer[dest_offset + 2] = b;
            dest_buffer[dest_offset + 3] = a;
        }
    }
    Ok(())
}

pub fn sharpness(src: &dyn Screen, dest: &mut dyn Screen) -> Result<(), Error> {
    let matrix = [[-1.0, -1.0, -1.0], [-1.0, 10.0, -1.0], [-1.0, -1.0, -1.0]];
    lum_filter(src, dest, &Kernel::new(matrix))
}

pub fn blur(src: &dyn Screen, dest: &mut dyn Screen) -> Result<(), Error> {
    let matrix = [[1.0, 1.0, 1.0], [1.0, 1.0, 1.0], [1.0, 1.0, 1.0]];
    lum_filter(src, dest, &Kernel::new(matrix))
}

pub fn copy_to(src: &dyn Screen, dest: &mut dyn Screen) -> Result<(), Error> {
    ensure_dest_initialized(src, dest)?;
    let (width, height) = common_extent(src, dest);

    let src_buffer = src.buffer();
    let dest_width = dest.width() as usize;
    let dest_buffer = dest.buffer_mut();

    for y in 0..height {
        for x in 0..width {
            let src_offset = (y * src.width() as usize + x) * 4;
            let dest_offset = (y * dest_width + x) * 4;
            dest_buffer[dest_offset] = src_buffer[src_offset];
            dest_buffer[dest_offset + 1] = src_buffer[src_offset + 1];
            dest_buffer[dest_offset + 2] = src_buffer[src_offset + 2];
            dest_buffer[dest_offset + 3] = src_buffer[src_offset + 3];
        }
    }
    Ok(())
}

pub fn combine(src1: &dyn Screen, src2: &dyn Screen, dest: &mut dyn Screen) -> Result<(), Error> {
    // √(src1^2 + src2^2) arctan (src2/src1)
    ensure_dest_initialized(src1, dest)?;
    let width = (src1.width() as usize)
        .min(src2.width() as usize)
        .min(dest.width() as usize);
    let height = (src1.height() as usize)
        .min(src2.height() as usize)
        .min(dest.height() as usize);
    let src1_buffer = src1.buffer();
    let src2_buffer = src2.buffer();
    let dest_width = dest.width() as usize;
    let dest_buffer = dest.buffer_mut();
    for y in 0..height {
        for x in 0..width {
            let src1_offset = (y * src1.width() as usize + x) * 4;
            let src2_offset = (y * src2.width() as usize + x) * 4;
            let dest_offset = (y * dest_width + x) * 4;
            let r1 = src1_buffer[src1_offset] as f32;
            let g1 = src1_buffer[src1_offset + 1] as f32;
            let b1 = src1_buffer[src1_offset + 2] as f32;

            let r2 = src2_buffer[src2_offset] as f32;
            let g2 = src2_buffer[src2_offset + 1] as f32;
            let b2 = src2_buffer[src2_offset + 2] as f32;

            let r = ((r1 * r1 + r2 * r2).sqrt().round() as i32).clamp(0, 255) as u8;
            let g = ((g1 * g1 + g2 * g2).sqrt().round() as i32).clamp(0, 255) as u8;
            let b = ((b1 * b1 + b2 * b2).sqrt().round() as i32).clamp(0, 255) as u8;
            let a = src1_buffer[src1_offset + 3];

            dest_buffer[dest_offset] = r;
            dest_buffer[dest_offset + 1] = g;
            dest_buffer[dest_offset + 2] = b;
            dest_buffer[dest_offset + 3] = a;
        }
    }
    Ok(())
}

pub fn ranking(src: &dyn Screen, dest: &mut dyn Screen, rank: usize) -> Result<(), Error> {
    if rank >= 9 {
        return Err(Error::other("rank must be less than 9"));
    }
    ranking_with_size(src, dest, 3, Ranking::Ranking(rank))
}

pub fn median(src: &dyn Screen, dest: &mut dyn Screen, size: usize) -> Result<(), Error> {
    check_kernel_size(size)?;
    let rank = size * size / 2;
    ranking_with_size(src, dest, size, Ranking::Ranking(rank))
}

#[inline]
fn select_pixel<F>(
    src_buffer: &[u8],
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    size: i32,
    mut f: F,
) -> (u8, u8, u8)
where
    F: FnMut((f32, u8, u8, u8), (f32, u8, u8, u8)) -> (f32, u8, u8, u8),
{
    let mut best = (0.0, 0, 0, 0);
    let mut first = true;

    for u in 0..size {
        let yy = (y as i32 + u - size / 2).clamp(0, height as i32 - 1) as usize;

        for v in 0..size {
            let xx = (x as i32 + v - size / 2).clamp(0, width as i32 - 1) as usize;

            let idx = (yy * width + xx) * 4;
            let r = src_buffer[idx];
            let g = src_buffer[idx + 1];
            let b = src_buffer[idx + 2];
            let ln = rgb_to_y(r, g, b);

            let cur = (ln, r, g, b);

            if first {
                best = cur;
                first = false;
            } else {
                best = f(best, cur);
            }
        }
    }

    (best.1, best.2, best.3)
}

#[inline]
fn select_ranking_pixel(
    src_buffer: &[u8],
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    size: i32,
    rank: usize,
) -> (u8, u8, u8) {
    let mut pixels = Vec::with_capacity((size * size) as usize);

    for u in 0..size {
        let yy = (y as i32 + u - size / 2).clamp(0, height as i32 - 1) as usize;

        for v in 0..size {
            let xx = (x as i32 + v - size / 2).clamp(0, width as i32 - 1) as usize;

            let idx = (yy * width + xx) * 4;
            let r = src_buffer[idx];
            let g = src_buffer[idx + 1];
            let b = src_buffer[idx + 2];
            let ln = rgb_to_y(r, g, b);

            pixels.push((ln, r, g, b));
        }
    }

    pixels.select_nth_unstable_by(rank, |a, b| a.0.total_cmp(&b.0));
    let best = pixels[rank];

    (best.1, best.2, best.3)
}

#[derive(Clone, Copy)]
enum Ranking {
    Erode,
    Dilates,
    Ranking(usize),
}

#[inline]
fn min_pixel(a: (f32, u8, u8, u8), b: (f32, u8, u8, u8)) -> (f32, u8, u8, u8) {
    if a.0 < b.0 { a } else { b }
}

#[inline]
fn max_pixel(a: (f32, u8, u8, u8), b: (f32, u8, u8, u8)) -> (f32, u8, u8, u8) {
    if a.0 > b.0 { a } else { b }
}

fn ranking_with_size(
    src: &dyn Screen,
    dest: &mut dyn Screen,
    size: usize,
    scan_type: Ranking,
) -> Result<(), Error> {
    check_kernel_size(size)?;
    if let Ranking::Ranking(rank) = scan_type {
        if rank >= size * size {
            return Err(Error::other("rank is outside the kernel"));
        }
    }
    let size = size as i32;
    ensure_dest_initialized(src, dest)?;
    let (width, height) = common_extent(src, dest);
    let src_width = src.width() as usize;

    let src_buffer = src.buffer();
    let dest_width = dest.width() as usize;
    let dest_buffer = dest.buffer_mut();

    for y in 0..height {
        for x in 0..width {
            let src_offset = (y * src_width + x) * 4;
            let dest_offset = (y * dest_width + x) * 4;
            let a = src_buffer[src_offset + 3];
            let (r, g, b) = match scan_type {
                Ranking::Erode => select_pixel(
                    src_buffer,
                    x,
                    y,
                    src_width,
                    src.height() as usize,
                    size,
                    min_pixel,
                ),
                Ranking::Dilates => select_pixel(
                    src_buffer,
                    x,
                    y,
                    src_width,
                    src.height() as usize,
                    size,
                    max_pixel,
                ),
                Ranking::Ranking(rank) => select_ranking_pixel(
                    src_buffer,
                    x,
                    y,
                    src_width,
                    src.height() as usize,
                    size,
                    rank,
                ),
            };
            dest_buffer[dest_offset] = r;
            dest_buffer[dest_offset + 1] = g;
            dest_buffer[dest_offset + 2] = b;
            dest_buffer[dest_offset + 3] = a;
        }
    }
    Ok(())
}

pub fn erode(src: &dyn Screen, dest: &mut dyn Screen, size: usize) -> Result<(), Error> {
    ranking_with_size(src, dest, size, Ranking::Erode)
}

pub fn dilate(src: &dyn Screen, dest: &mut dyn Screen, size: usize) -> Result<(), Error> {
    ranking_with_size(src, dest, size, Ranking::Dilates)
}

#[derive(Clone)]
struct Grad {
    pub mag: f32,
    pub dir: u8, // 0,1,2,3 → 0°,45°,90°,135°
}

fn calc_grad(gx: Vec<f32>, gy: Vec<f32>, w: usize, h: usize) -> Vec<Grad> {
    let mut out = vec![Grad { mag: 0.0, dir: 0 }; w * h];

    for y in 0..h {
        let stride = y * w;

        for x in 0..w {
            let offset = stride + x;
            let g_x = gx[offset];
            let g_y = gy[offset];

            let mag = (g_x * g_x + g_y * g_y).sqrt();

            let angle = g_y.atan2(g_x) * 180.0 / std::f32::consts::PI;

            let dir = if (-22.5..22.5).contains(&angle) || angle >= 157.5 || angle <= -157.5 {
                0 // →
            } else if (22.5..67.5).contains(&angle) || (-157.5..-112.5).contains(&angle) {
                1 // ／
            } else if (67.5..112.5).contains(&angle) || (-112.5..-67.5).contains(&angle) {
                2 // ↑
            } else {
                3 // ＼
            };

            out[y * w + x] = Grad { mag, dir };
        }
    }

    out
}

fn double_threshold(src: &[f32], low: f32, high: f32) -> Vec<u8> {
    let mut out = vec![0u8; src.len()];

    for i in 0..src.len() {
        out[i] = if src[i] >= high {
            2 // strong
        } else if src[i] >= low {
            1 // weak
        } else {
            0
        };
    }
    out
}

fn non_max_suppression(grad: &[Grad], w: usize, h: usize) -> Vec<f32> {
    let mut out = vec![0.0; w * h];

    if w < 3 || h < 3 {
        return out;
    }

    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            let g = &grad[i];

            let (a, b) = match g.dir {
                0 => (grad[i - 1].mag, grad[i + 1].mag),
                1 => (grad[i - w - 1].mag, grad[i + w + 1].mag),
                2 => (grad[i - w].mag, grad[i + w].mag),
                _ => (grad[i - w + 1].mag, grad[i + w - 1].mag),
            };

            if g.mag >= a && g.mag >= b {
                out[i] = g.mag;
            }
        }
    }

    out
}

fn hysteresis(src: &mut [u8], w: usize, h: usize) {
    if w == 0 || h == 0 {
        return;
    }

    let mut stack = Vec::new();

    for i in 0..src.len() {
        if src[i] == 2 {
            stack.push(i);

            while let Some(idx) = stack.pop() {
                let x = idx % w;
                let y = idx / w;

                for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                    for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                        let ni = ny * w + nx;
                        if src[ni] == 1 {
                            src[ni] = 2;
                            stack.push(ni);
                        }
                    }
                }
            }
        }
    }

    // weakを消す
    for v in src.iter_mut() {
        if *v != 2 {
            *v = 0;
        }
    }
}

fn edge_filter_f32(src: &dyn Screen) -> (Vec<f32>, Vec<f32>) {
    let w = src.width() as usize;
    let h = src.height() as usize;

    let buf = src.buffer();

    let mut gx = vec![0.0f32; w * h];
    let mut gy = vec![0.0f32; w * h];

    if w < 3 || h < 3 {
        return (gx, gy);
    }

    // Sobel kernel
    let kx = [[1.0, 0.0, -1.0], [2.0, 0.0, -2.0], [1.0, 0.0, -1.0]];
    let ky = [[1.0, 2.0, 1.0], [0.0, 0.0, 0.0], [-1.0, -2.0, -1.0]];

    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let mut sum_x = 0.0;
            let mut sum_y = 0.0;

            for ky_i in 0..3 {
                for kx_i in 0..3 {
                    let px = x + kx_i - 1;
                    let py = y + ky_i - 1;

                    let offset = (py * w + px) * 4;

                    // グレースケール化（ここ重要）
                    let r = buf[offset] as f32;
                    let g = buf[offset + 1] as f32;
                    let b = buf[offset + 2] as f32;
                    let gray = 0.299 * r + 0.587 * g + 0.114 * b;

                    sum_x += gray * kx[ky_i][kx_i];
                    sum_y += gray * ky[ky_i][kx_i];
                }
            }

            let i = y * w + x;
            gx[i] = sum_x;
            gy[i] = sum_y;
        }
    }

    (gx, gy)
}

pub fn canny(src: &dyn Screen, dest: &mut dyn Screen) -> Result<(), Error> {
    ensure_dest_initialized(src, dest)?;
    if src.width() < 3 || src.height() < 3 {
        return copy_to(src, dest);
    }
    let src_width = src.width() as usize;
    let src_height = src.height() as usize;
    let (width, height) = common_extent(src, dest);
    // ガウシアン
    let mut tmp_gaussian = Layer::tmp(src.width(), src.height());
    lum_filter(
        src,
        &mut tmp_gaussian,
        &Kernel::gaussian_kernel(3, 1.0).unwrap(),
    )?;
    let (gx, gy) = edge_filter_f32(src);
    let grad = calc_grad(gx, gy, src_width, src_height);
    let nms = non_max_suppression(&grad, src_width, src_height);
    let mut th = double_threshold(&nms, 20.0, 50.0);
    hysteresis(&mut th, src_width, src_height);

    // 書き戻し
    let dest_width = dest.width() as usize;
    let buffer = dest.buffer_mut();
    for y in 0..height {
        let stride = y * dest_width * 4;
        for x in 0..width {
            let offset = stride + x * 4;
            let v = if th[y * src_width + x] == 2 { 255 } else { 0 };
            buffer[offset] = v; // R
            buffer[offset + 1] = v; // G
            buffer[offset + 2] = v; //B
            buffer[offset + 3] = 255; // A
        }
    }
    Ok(())
}

pub fn object_extract(
    src: &dyn Screen,
    dest: &mut dyn Screen,
    threshold: f32,
) -> Result<(), Error> {
    ensure_dest_initialized(src, dest)?;

    let width = src.width() as usize;
    let height = src.height() as usize;
    let dest_width = dest.width() as usize;
    let dest_height = dest.height() as usize;
    if width == 0 || height == 0 {
        return Ok(());
    }

    let src_buffer = src.buffer();
    let dest_buffer = dest.buffer_mut();
    let corner_indices = [
        0,
        (width - 1) * 4,
        (height - 1) * width * 4,
        ((height - 1) * width + width - 1) * 4,
    ];
    let mut background = (0.0, 0.0, 0.0);
    for i in corner_indices {
        background.0 += src_buffer[i] as f32;
        background.1 += src_buffer[i + 1] as f32;
        background.2 += src_buffer[i + 2] as f32;
    }
    background.0 /= 4.0;
    background.1 /= 4.0;
    background.2 /= 4.0;

    for y in 0..height.min(dest_height) {
        for x in 0..width.min(dest_width) {
            let i = (y * width + x) * 4;
            let dest_i = (y * dest_width + x) * 4;
            let dr = src_buffer[i] as f32 - background.0;
            let dg = src_buffer[i + 1] as f32 - background.1;
            let db = src_buffer[i + 2] as f32 - background.2;
            let distance = (dr * dr + dg * dg + db * db).sqrt();
            dest_buffer[dest_i] = src_buffer[i];
            dest_buffer[dest_i + 1] = src_buffer[i + 1];
            dest_buffer[dest_i + 2] = src_buffer[i + 2];
            dest_buffer[dest_i + 3] = if distance >= threshold {
                src_buffer[i + 3]
            } else {
                0
            };
        }
    }

    Ok(())
}

pub fn harris(
    src: &dyn Screen,
    dest: &mut dyn Screen,
    threshold: f32,
    k: f32,
) -> Result<(), Error> {
    ensure_dest_initialized(src, dest)?;

    let width = src.width() as usize;
    let height = src.height() as usize;
    let dest_width = dest.width() as usize;
    let dest_height = dest.height() as usize;
    if width < 3 || height < 3 {
        return copy_to(src, dest);
    }

    let (gx, gy) = edge_filter_f32(src);
    let mut responses = vec![0.0f32; width * height];
    let mut max_response = 0.0f32;

    for y in 1..height - 1 {
        for x in 1..width - 1 {
            let mut ix2 = 0.0;
            let mut iy2 = 0.0;
            let mut ixy = 0.0;
            for yy in y - 1..=y + 1 {
                for xx in x - 1..=x + 1 {
                    let i = yy * width + xx;
                    ix2 += gx[i] * gx[i];
                    iy2 += gy[i] * gy[i];
                    ixy += gx[i] * gy[i];
                }
            }
            let det = ix2 * iy2 - ixy * ixy;
            let trace = ix2 + iy2;
            let response = det - k * trace * trace;
            let i = y * width + x;
            responses[i] = response;
            max_response = max_response.max(response);
        }
    }

    let src_buffer = src.buffer();
    let dest_buffer = dest.buffer_mut();
    let cutoff = max_response * threshold;
    for y in 0..height.min(dest_height) {
        for x in 0..width.min(dest_width) {
            let i = (y * width + x) * 4;
            let dest_i = (y * dest_width + x) * 4;
            let response_index = y * width + x;
            let is_corner = responses[response_index] > cutoff
                && is_local_maximum(&responses, width, height, x, y);
            let v = if is_corner { 255 } else { 0 };
            dest_buffer[dest_i] = v;
            dest_buffer[dest_i + 1] = v;
            dest_buffer[dest_i + 2] = v;
            dest_buffer[dest_i + 3] = src_buffer[i + 3];
        }
    }

    Ok(())
}

#[inline]
fn is_local_maximum(values: &[f32], width: usize, height: usize, x: usize, y: usize) -> bool {
    if x == 0 || y == 0 || x + 1 >= width || y + 1 >= height {
        return false;
    }
    let center = values[y * width + x];
    for yy in y - 1..=y + 1 {
        for xx in x - 1..=x + 1 {
            if (xx != x || yy != y) && values[yy * width + xx] > center {
                return false;
            }
        }
    }
    true
}

#[inline]
fn option_or(options: &Option<HashMap<&str, f32>>, name: &str, default_value: f32) -> f32 {
    options
        .as_ref()
        .and_then(|options| options.get(name))
        .copied()
        .unwrap_or(default_value)
}

pub fn filter(src: &dyn Screen, dest: &mut dyn Screen, filter_name: &str) -> Result<(), Error> {
    let filter_type = FilterType::from(filter_name);
    _filter(src, dest, filter_type, None)
}

pub fn filter_with_option(
    src: &dyn Screen,
    dest: &mut dyn Screen,
    filter_name: &str,
    options: Option<HashMap<&str, f32>>,
) -> Result<(), Error> {
    let filter_type = FilterType::from(filter_name);
    _filter(src, dest, filter_type, options)
}

fn _filter(
    src: &dyn Screen,
    dest: &mut dyn Screen,
    filter_type: FilterType,
    options: Option<HashMap<&str, f32>>,
) -> Result<(), Error> {
    let size = option_kernel_size(&options)?;

    let result = match filter_type {
        FilterType::Copy => copy_to(src, dest),
        FilterType::Median(_) => median(src, dest, size),
        FilterType::Erode(_) => ranking_with_size(src, dest, size, Ranking::Erode),
        FilterType::Dilate(_) => ranking_with_size(src, dest, size, Ranking::Dilates),
        FilterType::Sharpness => {
            let matrix = [[-1.0, -1.0, -1.0], [-1.0, 10.0, -1.0], [-1.0, -1.0, -1.0]];
            lum_filter(src, dest, &Kernel::new(matrix))
        }
        FilterType::Blur => {
            // bilateral/ average/gaussian/ medien
            let matrix = [[1.0, 1.0, 1.0], [1.0, 1.0, 1.0], [1.0, 1.0, 1.0]];
            lum_filter(src, dest, &Kernel::new(matrix))
        }
        FilterType::Average => rgb_filter(src, dest, &Kernel::average_kernel(size)?),
        FilterType::Smooth => {
            let matrix = [[1.0, 1.0, 1.0], [1.0, 4.0, 1.0], [1.0, 1.0, 1.0]];
            lum_filter(src, dest, &Kernel::new(matrix))
        }
        FilterType::Sharpen => {
            let matrix = [[-1.0, -1.0, -1.0], [-1.0, 12.0, -1.0], [-1.0, -1.0, -1.0]];
            lum_filter(src, dest, &Kernel::new(matrix))
        }
        FilterType::Shadow => {
            let matrix = [[1.0, 2.0, 1.0], [0.0, 1.0, 0.0], [-1.0, -2.0, -1.0]];
            lum_filter(src, dest, &Kernel::new(matrix))
        }
        FilterType::Canny => canny(src, dest),
        FilterType::Edges => {
            let matrix_a = [[1.0, 2.0, 1.0], [0.0, 0.0, 0.0], [-1.0, -2.0, -1.0]];
            let matrix_b = [[1.0, 0.0, -1.0], [2.0, 0.0, -2.0], [1.0, 0.0, -1.0]];
            // ガウシアン
            let mut tmp_gaussian = Layer::tmp(src.width(), src.height());
            lum_filter(src, &mut tmp_gaussian, &Kernel::gaussian_kernel(3, 1.0)?)?;
            let mut tmp_a = Layer::tmp(src.width(), src.height());
            let mut tmp_b = Layer::tmp(src.width(), src.height());
            // SobelX
            edge_filter(
                &tmp_gaussian as &dyn Screen,
                &mut tmp_a,
                &Kernel::new_already_normalized(matrix_a),
            )?;
            // SobelY
            edge_filter(
                &tmp_gaussian as &dyn Screen,
                &mut tmp_b,
                &Kernel::new_already_normalized(matrix_b),
            )?;
            // combine
            combine(&tmp_a as &dyn Screen, &tmp_b as &dyn Screen, dest)
        }
        FilterType::EdgeX => {
            // Sobel X
            let matrix = [[-1.0, 0.0, 1.0], [-2.0, 0.0, 2.0], [-1.0, 0.0, 1.0]];
            edge_filter(src, dest, &Kernel::new_already_normalized(matrix))
        }
        FilterType::EdgeY => {
            // Sobel Y
            let matrix = [[-1.0, -2.0, -1.0], [0.0, 0.0, 0.0], [1.0, 2.0, 1.0]];
            edge_filter(src, dest, &Kernel::new_already_normalized(matrix))
        }
        FilterType::Gaussian => {
            let kernel = if let Some(options) = &options {
                let sigma: f32 = if let Some(sigma) = options.get("sigma") {
                    *sigma
                } else {
                    1.0
                };
                Kernel::gaussian_kernel(size, sigma)?
            } else {
                let matrix = [[1.0, 2.0, 1.0], [2.0, 4.0, 2.0], [1.0, 2.0, 1.0]];
                Kernel::new(matrix)
            };
            lum_filter(src, dest, &kernel)
        }
        FilterType::Laplacian => {
            let matrix = [[0.0, 1.0, 0.0], [1.0, -4.0, 1.0], [0.0, 1.0, 0.0]];
            edge_filter(src, dest, &Kernel::new_already_normalized(matrix))
        }
        FilterType::Laplacian8 => {
            let matrix = [[1.0, 1.0, 1.0], [1.0, -8.0, 1.0], [1.0, 1.0, 1.0]];
            edge_filter(src, dest, &Kernel::new_already_normalized(matrix))
        }
        FilterType::Emboss => {
            let matrix = [[-2.0, -1.0, 0.0], [-1.0, 1.0, 1.0], [0.0, 1.0, 2.0]];
            lum_filter(src, dest, &Kernel::new_already_normalized(matrix))
        }
        FilterType::Outline => {
            let mut tmp_gaussian = Layer::tmp(src.width(), src.height());
            lum_filter(
                src,
                &mut tmp_gaussian,
                &Kernel::new([[1.0, 2.0, 1.0], [2.0, 4.0, 2.0], [1.0, 2.0, 1.0]]),
            )?;
            let matrix = [[-1.0, -1.0, -1.0], [-1.0, 8.0, -1.0], [-1.0, -1.0, -1.0]];
            edge_filter(&tmp_gaussian, dest, &Kernel::new_already_normalized(matrix))
        }
        FilterType::Grayscale => {
            ensure_dest_initialized(src, dest)?;
            to_grayscale(src, dest, 0);
            Ok(())
        }
        FilterType::ObjectExtract => {
            object_extract(src, dest, option_or(&options, "threshold", 40.0))
        }
        FilterType::CornerDetect => harris(src, dest, option_or(&options, "threshold", 0.12), 0.04),
        FilterType::Harris => harris(
            src,
            dest,
            option_or(&options, "threshold", 0.10),
            option_or(&options, "k", 0.04),
        ),
        FilterType::Gamma => gamma_control(src, dest, option_or(&options, "gamma", 2.2)),
        FilterType::ColorCurve => color_curve(
            src,
            dest,
            option_or(&options, "shadows", 0.0),
            option_or(&options, "midtones", 24.0),
            option_or(&options, "highlights", 0.0),
        ),
        FilterType::InvertCrCb => invert_crcb(src, dest),
        FilterType::Saturation => {
            saturation_control(src, dest, option_or(&options, "saturation", 1.25))
        }
        FilterType::Brightness => {
            brightness_control(src, dest, option_or(&options, "brightness", 24.0))
        }
        FilterType::AutoBrightness => auto_brightness(src, dest),
        FilterType::Threshold => threshold(
            src,
            dest,
            option_or(&options, "threshold", 128.0)
                .round()
                .clamp(0.0, 255.0) as u8,
        ),
        FilterType::Noise => noise(
            src,
            dest,
            option_or(&options, "amount", 24.0),
            option_or(&options, "seed", 1.0).max(0.0) as u64,
        ),
        FilterType::Mosaic => mosaic(
            src,
            dest,
            option_or(&options, "size", option_or(&options, "block_size", 8.0))
                .round()
                .max(1.0) as u32,
        ),
        FilterType::DropShadow => drop_shadow(
            src,
            dest,
            option_or(&options, "offset_x", 4.0).round() as i32,
            option_or(&options, "offset_y", 4.0).round() as i32,
            option_or(&options, "radius", 2.0).round().max(0.0) as u32,
            crate::paint::Color::rgba(0, 0, 0, 160),
        ),
        FilterType::RGBCustom(kernel) => rgb_filter(src, dest, &kernel),
        FilterType::LUMCustom(kernel) => lum_filter(src, dest, &kernel),
        FilterType::Unknown => Err(std::io::Error::other("Unknown filter")),
    };
    result
}
/*

平均 (Box blur)	[[1,1,1],[1,1,1],[1,1,1]] / 9	均等平滑化
Gaussian (σ≈1)	[[1,2,1],[2,4,2],[1,2,1]] / 16	ノイズ除去＋自然なぼかし
Sharpen	[[0,-1,0],[-1,5,-1],[0,-1,0]]	輪郭強調
強Sharpen	[[-1,-1,-1],[-1,9,-1],[-1,-1,-1]]	より強めのシャープ
Edge (Sobel X)	[[-1,0,1],[-2,0,2],[-1,0,1]]	垂直エッジ検出
Edge (Sobel Y)	[[-1,-2,-1],[0,0,0],[1,2,1]]	水平エッジ検出
Edge (Laplacian)	[[0,1,0],[1,-4,1],[0,1,0]]	方向性を持たない輪郭検出
Emboss	[[-2,-1,0],[-1,1,1],[0,1,2]]	浮き出し効果
Outline	[[-1,-1,-1],[-1,8,-1],[-1,-1,-1]]	輪郭のみ抽出
 */

pub fn filters(
    src: &dyn Screen,
    dest: &mut dyn Screen,
    filter_names: Vec<String>,
) -> Result<(), Error> {
    let mut intermediate_src = Layer::tmp(src.width(), src.height());
    let mut intermediate_dest = Layer::tmp(src.width(), src.height());
    copy_to(src, &mut intermediate_src)?;

    for (i, filter_name) in filter_names.iter().enumerate() {
        if i.is_multiple_of(2) {
            filter(&intermediate_src, &mut intermediate_dest, filter_name)?;
        } else {
            filter(&intermediate_dest, &mut intermediate_src, filter_name)?;
        }
    }

    if filter_names.len().is_multiple_of(2) {
        copy_to(&intermediate_src, dest)?;
    } else {
        copy_to(&intermediate_dest, dest)?;
    }

    Ok(())
}

/// Binarizes `src` into black/white based on luminance >= `level`, preserving alpha.
fn common_dimensions(src: &dyn Screen, dest: &dyn Screen) -> (u32, u32) {
    (
        src.width().min(dest.width()),
        src.height().min(dest.height()),
    )
}

pub fn threshold(src: &dyn Screen, dest: &mut dyn Screen, level: u8) -> Result<(), Error> {
    ensure_dest_initialized(src, dest)?;
    let (width, height) = common_dimensions(src, dest);
    let src_stride = src.width() as usize * 4;
    let dest_stride = dest.width() as usize * 4;
    let src_buf = src.buffer();
    let dest_buf = dest.buffer_mut();
    let level = level as f32;
    for y in 0..height as usize {
        for x in 0..width as usize {
            let si = y * src_stride + x * 4;
            let di = y * dest_stride + x * 4;
            let lum = 0.299 * src_buf[si] as f32
                + 0.587 * src_buf[si + 1] as f32
                + 0.114 * src_buf[si + 2] as f32;
            let v = if lum >= level { 255 } else { 0 };
            dest_buf[di] = v;
            dest_buf[di + 1] = v;
            dest_buf[di + 2] = v;
            dest_buf[di + 3] = src_buf[si + 3];
        }
    }
    Ok(())
}

/// Adds deterministic uniform RGB noise in `[-amount, +amount]`, preserving alpha.
pub fn noise(src: &dyn Screen, dest: &mut dyn Screen, amount: f32, seed: u64) -> Result<(), Error> {
    if !amount.is_finite() || amount < 0.0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "noise amount must be finite and non-negative",
        ));
    }
    ensure_dest_initialized(src, dest)?;
    let (width, height) = common_dimensions(src, dest);
    let src_stride = src.width() as usize * 4;
    let dest_stride = dest.width() as usize * 4;
    let src_buf = src.buffer();
    let dest_buf = dest.buffer_mut();
    let mut state = if seed == 0 {
        0x9e37_79b9_7f4a_7c15
    } else {
        seed
    };
    let mut next_signed = || -> f32 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let unit = ((state >> 40) as u32) as f32 / 16_777_215.0;
        unit * 2.0 - 1.0
    };
    for y in 0..height as usize {
        for x in 0..width as usize {
            let si = y * src_stride + x * 4;
            let di = y * dest_stride + x * 4;
            for c in 0..3 {
                let val = (src_buf[si + c] as f32 + next_signed() * amount)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                dest_buf[di + c] = val;
            }
            dest_buf[di + 3] = src_buf[si + 3];
        }
    }
    Ok(())
}

/// Pixelates `src` by averaging `block_size x block_size` tiles.
pub fn mosaic(src: &dyn Screen, dest: &mut dyn Screen, block_size: u32) -> Result<(), Error> {
    if block_size == 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "mosaic block_size must be at least 1",
        ));
    }
    ensure_dest_initialized(src, dest)?;
    let (width, height) = common_dimensions(src, dest);
    let src_stride = src.width() as usize * 4;
    let dest_stride = dest.width() as usize * 4;
    let src_buf = src.buffer();
    let dest_buf = dest.buffer_mut();
    let step = block_size as usize;
    let w = width as usize;
    let h = height as usize;

    for by in (0..h).step_by(step) {
        let y_end = (by + step).min(h);
        for bx in (0..w).step_by(step) {
            let x_end = (bx + step).min(w);
            let mut sum = [0u64; 4];
            let mut count = 0u64;
            for y in by..y_end {
                for x in bx..x_end {
                    let si = y * src_stride + x * 4;
                    for c in 0..4 {
                        sum[c] += src_buf[si + c] as u64;
                    }
                    count += 1;
                }
            }
            let avg = [
                (sum[0] / count) as u8,
                (sum[1] / count) as u8,
                (sum[2] / count) as u8,
                (sum[3] / count) as u8,
            ];
            for y in by..y_end {
                for x in bx..x_end {
                    let di = y * dest_stride + x * 4;
                    dest_buf[di..di + 4].copy_from_slice(&avg);
                }
            }
        }
    }
    Ok(())
}

/// Renders a feathered drop shadow from `src`'s alpha channel behind `src` into `dest`.
pub fn drop_shadow(
    src: &dyn Screen,
    dest: &mut dyn Screen,
    offset_x: i32,
    offset_y: i32,
    blur_radius: u32,
    color: crate::paint::Color,
) -> Result<(), Error> {
    ensure_dest_initialized(src, dest)?;
    let (width, height) = common_dimensions(src, dest);
    let mut alpha_mask = crate::mask::Mask::try_new(width, height).map_err(Error::other)?;
    let src_buf = src.buffer();
    let src_stride = src.width() as usize * 4;
    for y in 0..height as i32 {
        for x in 0..width as i32 {
            let sx = x - offset_x;
            let sy = y - offset_y;
            if sx >= 0 && sy >= 0 && (sx as u32) < width && (sy as u32) < height {
                let si = sy as usize * src_stride + sx as usize * 4;
                alpha_mask.set(x, y, src_buf[si + 3]);
            }
        }
    }
    let shadow_mask = if blur_radius > 0 {
        alpha_mask.feather(blur_radius)
    } else {
        alpha_mask
    };
    dest.clear();
    crate::mask::fill_mask(
        dest,
        &shadow_mask,
        0,
        0,
        &crate::paint::Paint::solid(color),
        crate::composite::DrawOptions::default(),
    );
    crate::composite::composite_screen(src, dest, 0, 0, crate::composite::DrawOptions::default());
    Ok(())
}

#[test]
fn gaussian_test() {
    let kernel = Kernel::gaussian_kernel(3, 1.0).unwrap();

    let mut sum = 0.0;
    for row in &kernel.matrix {
        for v in row {
            sum += *v;
        }
    }

    println!("sum = {}", sum);

    // 中心
    println!("center = {}", kernel.matrix[1][1]);

    // 角
    println!("corner = {}", kernel.matrix[0][0]);
}
