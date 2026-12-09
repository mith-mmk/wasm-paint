//! Path and glyph rendering helpers.
//! (c) 2023-2026 by Mith@mmk

type Error = Box<dyn std::error::Error>;

use crate::{
    affine::InterpolationAlgorithm,
    composite::{BlendMode, CompositeOp, blend_pixel},
    draw::draw_over_screen_with_alpha,
    error::Error as PaintError,
    image,
    layer::Layer,
    line,
    mask::Mask,
    paint::{Color, Paint, PaintBounds},
    prelude::{DrawOptions, Screen},
    spline,
    utils::color_tuple,
};
use std::cmp::Ordering;

#[cfg(feature = "font")]
pub use fontcore::commands;
#[cfg(feature = "font")]
pub use fontcore::{
    FontEngine, FontFaceDescriptor, FontFamily, FontFile, FontOptions, FontRef, FontStretch,
    FontStyle, FontVariant, FontWeight, TextDirection, load_font_from_buffer,
};
#[cfg(feature = "font")]
pub type LoadedFont = fontcore::FontFace;

#[derive(Debug, Clone)]
pub enum Command {
    Line(f32, f32),
    MoveTo(f32, f32),
    Bezier((f32, f32), (f32, f32)),
    CubicBezier((f32, f32), (f32, f32), (f32, f32)),
    Close,
}

/// Text advance direction resolved by the font parser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlyphFlow {
    Horizontal,
    Vertical,
}

/// Font-level metrics. Keep this on the glyph so mixed fallback fonts can coexist in one run.
#[derive(Debug, Clone, Copy)]
pub struct FontMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub line_gap: f32,
    pub flow: GlyphFlow,
}

#[derive(Debug, Clone, Copy)]
pub struct GlyphBounds {
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
}

/// Glyph metrics after the font parser has resolved units and orientation.
#[derive(Debug, Clone, Copy)]
pub struct GlyphMetrics {
    pub advance_x: f32,
    pub advance_y: f32,
    pub bearing_x: f32,
    pub bearing_y: f32,
    pub bounds: Option<GlyphBounds>,
}

impl Default for GlyphMetrics {
    fn default() -> Self {
        Self {
            advance_x: 0.0,
            advance_y: 0.0,
            bearing_x: 0.0,
            bearing_y: 0.0,
            bounds: None,
        }
    }
}

/// Paint for vector glyph layers. `CurrentColor` maps to the color passed into `draw_glyphs`.
#[derive(Debug, Clone)]
pub enum GlyphPaint {
    Solid(u32),
    CurrentColor,
    LinearGradient(LinearGradientPaint),
    RadialGradient(RadialGradientPaint),
}

impl GlyphPaint {
    /// Resolves the glyph-specific paint into the generic paintcore paint source.
    pub fn to_paint(&self, default_color: u32) -> crate::paint::Paint {
        self.to_paint_impl(default_color, false)
    }

    fn to_paint_impl(&self, default_color: u32, exact_argb: bool) -> crate::paint::Paint {
        let convert_color = |color| {
            crate::paint::Color::from_argb_u32(if exact_argb {
                color
            } else {
                normalize_solid_color(color)
            })
        };
        let convert_stops = |stops: &[GradientStop]| {
            stops
                .iter()
                .map(|stop| crate::paint::ColorStop::new(stop.offset, convert_color(stop.color)))
                .collect()
        };
        let convert_spread = |spread| match spread {
            GradientSpread::Pad => crate::paint::SpreadMode::Pad,
            GradientSpread::Repeat => crate::paint::SpreadMode::Repeat,
            GradientSpread::Reflect => crate::paint::SpreadMode::Reflect,
        };
        let convert_units = |units| match units {
            GradientUnits::ObjectBoundingBox => crate::paint::PaintUnits::ObjectBoundingBox,
            GradientUnits::UserSpaceOnUse => crate::paint::PaintUnits::UserSpaceOnUse,
        };

        match self {
            Self::Solid(color) => crate::paint::Paint::solid(convert_color(*color)),
            Self::CurrentColor => crate::paint::Paint::solid(crate::paint::Color::from_argb_u32(
                normalize_paint_color(default_color),
            )),
            Self::LinearGradient(gradient) => {
                crate::paint::Paint::LinearGradient(crate::paint::LinearGradient {
                    start: (gradient.x1, gradient.y1),
                    end: (gradient.x2, gradient.y2),
                    stops: convert_stops(&gradient.stops),
                    spread: convert_spread(gradient.spread),
                    units: convert_units(gradient.units),
                    transform: crate::paint::PaintTransform::new(gradient.transform),
                    interpolation: crate::paint::GradientInterpolation::Srgb,
                })
            }
            Self::RadialGradient(gradient) => {
                crate::paint::Paint::RadialGradient(crate::paint::RadialGradient {
                    center: (gradient.cx, gradient.cy),
                    radius: gradient.r,
                    focal: (gradient.fx, gradient.fy),
                    focal_radius: gradient.fr,
                    stops: convert_stops(&gradient.stops),
                    spread: convert_spread(gradient.spread),
                    units: convert_units(gradient.units),
                    transform: crate::paint::PaintTransform::new(gradient.transform),
                    interpolation: crate::paint::GradientInterpolation::Srgb,
                })
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillRule {
    NonZero,
    EvenOdd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StrokeCap {
    #[default]
    Butt,
    Round,
    Square,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StrokeJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StrokeStyle {
    pub width: f32,
    pub cap: StrokeCap,
    pub join: StrokeJoin,
    pub miter_limit: f32,
    pub dash: Vec<f32>,
    pub dash_offset: f32,
}

impl Default for StrokeStyle {
    fn default() -> Self {
        Self {
            width: 1.0,
            cap: StrokeCap::Butt,
            join: StrokeJoin::Miter,
            miter_limit: 4.0,
            dash: Vec::new(),
            dash_offset: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathPaintMode {
    Fill,
    Stroke,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradientSpread {
    Pad,
    Repeat,
    Reflect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradientUnits {
    ObjectBoundingBox,
    UserSpaceOnUse,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradientStop {
    pub offset: f32,
    pub color: u32,
}

#[derive(Debug, Clone)]
pub struct LinearGradientPaint {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
    pub units: GradientUnits,
    pub transform: [f32; 6],
    pub spread: GradientSpread,
    pub stops: Vec<GradientStop>,
}

#[derive(Debug, Clone)]
pub struct RadialGradientPaint {
    pub cx: f32,
    pub cy: f32,
    pub r: f32,
    pub fx: f32,
    pub fy: f32,
    pub fr: f32,
    pub units: GradientUnits,
    pub transform: [f32; 6],
    pub spread: GradientSpread,
    pub stops: Vec<GradientStop>,
}

/// Vector glyph layer.
///
/// This is used for normal outline fonts and for SVG emoji after the SVG has been converted
/// into path commands by the font parser.
#[derive(Debug, Clone)]
pub struct PathGlyphLayer {
    pub commands: Vec<Command>,
    pub clip_commands: Vec<Command>,
    pub paint: GlyphPaint,
    pub paint_mode: PathPaintMode,
    pub fill_rule: FillRule,
    pub stroke_width: f32,
    pub offset_x: f32,
    pub offset_y: f32,
}

impl PathGlyphLayer {
    pub fn new(commands: Vec<Command>, paint: GlyphPaint) -> Self {
        Self {
            commands,
            clip_commands: Vec::new(),
            paint,
            paint_mode: PathPaintMode::Fill,
            fill_rule: FillRule::NonZero,
            stroke_width: 1.0,
            offset_x: 0.0,
            offset_y: 0.0,
        }
    }

    pub fn stroke(commands: Vec<Command>, paint: GlyphPaint, stroke_width: f32) -> Self {
        Self {
            commands,
            clip_commands: Vec::new(),
            paint,
            paint_mode: PathPaintMode::Stroke,
            fill_rule: FillRule::NonZero,
            stroke_width,
            offset_x: 0.0,
            offset_y: 0.0,
        }
    }
}

/// Raster glyph payload.
///
/// `Encoded` is decoded through the format-neutral image loader.
#[derive(Debug, Clone)]
pub enum RasterGlyphSource {
    Encoded(Vec<u8>),
    Rgba {
        width: u32,
        height: u32,
        data: Vec<u8>,
    },
}

#[derive(Clone)]
pub struct RasterGlyphLayer {
    pub source: RasterGlyphSource,
    pub offset_x: f32,
    pub offset_y: f32,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

impl RasterGlyphLayer {
    pub fn from_encoded(data: Vec<u8>) -> Self {
        Self {
            source: RasterGlyphSource::Encoded(data),
            offset_x: 0.0,
            offset_y: 0.0,
            width: None,
            height: None,
        }
    }

    pub fn from_rgba(width: u32, height: u32, data: Vec<u8>) -> Self {
        Self {
            source: RasterGlyphSource::Rgba {
                width,
                height,
                data,
            },
            offset_x: 0.0,
            offset_y: 0.0,
            width: None,
            height: None,
        }
    }
}

#[cfg(feature = "svg-font")]
#[derive(Debug, Clone)]
pub struct SvgGlyphLayer {
    pub document: String,
    pub view_box_min_x: f32,
    pub view_box_min_y: f32,
    pub view_box_width: f32,
    pub view_box_height: f32,
    pub width: f32,
    pub height: f32,
    pub offset_x: f32,
    pub offset_y: f32,
}

/// Extensible glyph layer model.
///
/// - `Path`: monochrome outlines and SVG emoji vector layers.
/// - `Raster`: PNG bitmap emoji and other image-based glyph layers.
#[derive(Clone)]
pub enum GlyphLayer {
    Path(PathGlyphLayer),
    Raster(RasterGlyphLayer),
    #[cfg(feature = "svg-font")]
    Svg(SvgGlyphLayer),
}

/// A single glyph as prepared by the font parser.
///
/// Coordinates in each layer are already in screen space relative to the glyph origin.
/// Metrics are preserved for layout and future extensions, but drawing only uses the resolved
/// positioned origin plus the layer offsets.
#[derive(Clone)]
pub struct Glyph {
    pub font: Option<FontMetrics>,
    pub metrics: GlyphMetrics,
    pub layers: Vec<GlyphLayer>,
}

impl Glyph {
    pub fn new(layers: Vec<GlyphLayer>) -> Self {
        Self {
            font: None,
            metrics: GlyphMetrics::default(),
            layers,
        }
    }
}

#[derive(Clone)]
pub struct PositionedGlyph {
    pub glyph: Glyph,
    pub x: f32,
    pub y: f32,
}

impl PositionedGlyph {
    pub fn new(glyph: Glyph, x: f32, y: f32) -> Self {
        Self { glyph, x, y }
    }
}

#[derive(Clone, Default)]
pub struct GlyphRun {
    pub glyphs: Vec<PositionedGlyph>,
}

impl GlyphRun {
    pub fn new(glyphs: Vec<PositionedGlyph>) -> Self {
        Self { glyphs }
    }
}

#[cfg(feature = "font")]
impl From<fontcore::Command> for Command {
    fn from(command: fontcore::Command) -> Self {
        match command {
            fontcore::Command::Line(x, y) => Self::Line(x, y),
            fontcore::Command::MoveTo(x, y) => Self::MoveTo(x, y),
            fontcore::Command::Bezier(control, end) => Self::Bezier(control, end),
            fontcore::Command::CubicBezier(control1, control2, end) => {
                Self::CubicBezier(control1, control2, end)
            }
            fontcore::Command::Close => Self::Close,
        }
    }
}

#[cfg(feature = "font")]
impl From<fontcore::GlyphFlow> for GlyphFlow {
    fn from(flow: fontcore::GlyphFlow) -> Self {
        match flow {
            fontcore::GlyphFlow::Horizontal => Self::Horizontal,
            fontcore::GlyphFlow::Vertical => Self::Vertical,
            _ => Self::Horizontal,
        }
    }
}

#[cfg(feature = "font")]
impl From<fontcore::FontMetrics> for FontMetrics {
    fn from(metrics: fontcore::FontMetrics) -> Self {
        Self {
            ascent: metrics.ascent,
            descent: metrics.descent,
            line_gap: metrics.line_gap,
            flow: metrics.flow.into(),
        }
    }
}

#[cfg(feature = "font")]
impl From<fontcore::GlyphBounds> for GlyphBounds {
    fn from(bounds: fontcore::GlyphBounds) -> Self {
        Self {
            min_x: bounds.min_x,
            min_y: bounds.min_y,
            max_x: bounds.max_x,
            max_y: bounds.max_y,
        }
    }
}

#[cfg(feature = "font")]
impl From<fontcore::GlyphMetrics> for GlyphMetrics {
    fn from(metrics: fontcore::GlyphMetrics) -> Self {
        Self {
            advance_x: metrics.advance_x,
            advance_y: metrics.advance_y,
            bearing_x: metrics.bearing_x,
            bearing_y: metrics.bearing_y,
            bounds: metrics.bounds.map(Into::into),
        }
    }
}

#[cfg(feature = "font")]
impl From<fontcore::GlyphPaint> for GlyphPaint {
    fn from(paint: fontcore::GlyphPaint) -> Self {
        match paint {
            fontcore::GlyphPaint::Solid(color) => Self::Solid(color),
            fontcore::GlyphPaint::CurrentColor => Self::CurrentColor,
            fontcore::GlyphPaint::LinearGradient(gradient) => Self::LinearGradient(gradient.into()),
            fontcore::GlyphPaint::RadialGradient(gradient) => Self::RadialGradient(gradient.into()),
            _ => Self::CurrentColor,
        }
    }
}

#[cfg(feature = "font")]
impl From<fontcore::GlyphGradientStop> for GradientStop {
    fn from(stop: fontcore::GlyphGradientStop) -> Self {
        Self {
            offset: stop.offset,
            color: stop.color,
        }
    }
}

#[cfg(feature = "font")]
impl From<fontcore::GlyphGradientSpread> for GradientSpread {
    fn from(spread: fontcore::GlyphGradientSpread) -> Self {
        match spread {
            fontcore::GlyphGradientSpread::Pad => Self::Pad,
            fontcore::GlyphGradientSpread::Repeat => Self::Repeat,
            fontcore::GlyphGradientSpread::Reflect => Self::Reflect,
            _ => Self::Pad,
        }
    }
}

#[cfg(feature = "font")]
impl From<fontcore::GlyphGradientUnits> for GradientUnits {
    fn from(units: fontcore::GlyphGradientUnits) -> Self {
        match units {
            fontcore::GlyphGradientUnits::ObjectBoundingBox => Self::ObjectBoundingBox,
            fontcore::GlyphGradientUnits::UserSpaceOnUse => Self::UserSpaceOnUse,
            _ => Self::ObjectBoundingBox,
        }
    }
}

#[cfg(feature = "font")]
impl From<fontcore::GlyphLinearGradient> for LinearGradientPaint {
    fn from(gradient: fontcore::GlyphLinearGradient) -> Self {
        Self {
            x1: gradient.x1,
            y1: gradient.y1,
            x2: gradient.x2,
            y2: gradient.y2,
            units: gradient.units.into(),
            transform: gradient.transform,
            spread: gradient.spread.into(),
            stops: gradient.stops.into_iter().map(Into::into).collect(),
        }
    }
}

#[cfg(feature = "font")]
impl From<fontcore::GlyphRadialGradient> for RadialGradientPaint {
    fn from(gradient: fontcore::GlyphRadialGradient) -> Self {
        Self {
            cx: gradient.cx,
            cy: gradient.cy,
            r: gradient.r,
            fx: gradient.fx,
            fy: gradient.fy,
            fr: 0.0,
            units: gradient.units.into(),
            transform: gradient.transform,
            spread: gradient.spread.into(),
            stops: gradient.stops.into_iter().map(Into::into).collect(),
        }
    }
}

#[cfg(feature = "font")]
impl From<fontcore::FillRule> for FillRule {
    fn from(rule: fontcore::FillRule) -> Self {
        match rule {
            fontcore::FillRule::NonZero => Self::NonZero,
            fontcore::FillRule::EvenOdd => Self::EvenOdd,
        }
    }
}

#[cfg(feature = "font")]
impl From<fontcore::PathPaintMode> for PathPaintMode {
    fn from(mode: fontcore::PathPaintMode) -> Self {
        match mode {
            fontcore::PathPaintMode::Fill => Self::Fill,
            fontcore::PathPaintMode::Stroke => Self::Stroke,
            _ => Self::Fill,
        }
    }
}

#[cfg(feature = "font")]
impl From<fontcore::PathGlyphLayer> for PathGlyphLayer {
    fn from(layer: fontcore::PathGlyphLayer) -> Self {
        Self {
            commands: layer.commands.into_iter().map(Into::into).collect(),
            clip_commands: layer.clip_commands.into_iter().map(Into::into).collect(),
            paint: layer.paint.into(),
            paint_mode: layer.paint_mode.into(),
            fill_rule: layer.fill_rule.into(),
            stroke_width: layer.stroke_width,
            offset_x: layer.offset_x,
            offset_y: layer.offset_y,
        }
    }
}

#[cfg(feature = "font")]
impl From<fontcore::RasterGlyphSource> for RasterGlyphSource {
    fn from(source: fontcore::RasterGlyphSource) -> Self {
        match source {
            fontcore::RasterGlyphSource::Encoded(data) => Self::Encoded(data),
            fontcore::RasterGlyphSource::Rgba {
                width,
                height,
                data,
            } => Self::Rgba {
                width,
                height,
                data,
            },
            _ => Self::Encoded(Vec::new()),
        }
    }
}

#[cfg(feature = "font")]
impl From<fontcore::RasterGlyphLayer> for RasterGlyphLayer {
    fn from(layer: fontcore::RasterGlyphLayer) -> Self {
        Self {
            source: layer.source.into(),
            offset_x: layer.offset_x,
            offset_y: layer.offset_y,
            width: layer.width,
            height: layer.height,
        }
    }
}

#[cfg(all(feature = "font", feature = "svg-font"))]
impl From<fontcore::SvgGlyphLayer> for SvgGlyphLayer {
    fn from(layer: fontcore::SvgGlyphLayer) -> Self {
        Self {
            document: layer.document,
            view_box_min_x: layer.view_box_min_x,
            view_box_min_y: layer.view_box_min_y,
            view_box_width: layer.view_box_width,
            view_box_height: layer.view_box_height,
            width: layer.width,
            height: layer.height,
            offset_x: layer.offset_x,
            offset_y: layer.offset_y,
        }
    }
}

#[cfg(feature = "font")]
impl From<fontcore::GlyphLayer> for GlyphLayer {
    fn from(layer: fontcore::GlyphLayer) -> Self {
        match layer {
            fontcore::GlyphLayer::Path(path) => Self::Path(path.into()),
            fontcore::GlyphLayer::Raster(raster) => Self::Raster(raster.into()),
            #[cfg(feature = "svg-font")]
            fontcore::GlyphLayer::Svg(svg) => Self::Svg(svg.into()),
            // Intentional no-op fallback for `#[non_exhaustive]` forward compatibility
            // or feature unification where `fontcore/svg-fonts` is enabled without `paintcore/svg-font`.
            _ => Self::Path(PathGlyphLayer {
                commands: Vec::new(),
                clip_commands: Vec::new(),
                paint: GlyphPaint::CurrentColor,
                paint_mode: PathPaintMode::Fill,
                fill_rule: FillRule::NonZero,
                stroke_width: 0.0,
                offset_x: 0.0,
                offset_y: 0.0,
            }),
        }
    }
}

#[cfg(feature = "font")]
impl From<fontcore::Glyph> for Glyph {
    fn from(glyph: fontcore::Glyph) -> Self {
        Self {
            font: glyph.font.map(Into::into),
            metrics: glyph.metrics.into(),
            layers: glyph.layers.into_iter().map(Into::into).collect(),
        }
    }
}

#[cfg(feature = "font")]
impl From<fontcore::PositionedGlyph> for PositionedGlyph {
    fn from(glyph: fontcore::PositionedGlyph) -> Self {
        Self {
            glyph: glyph.glyph.into(),
            x: glyph.x,
            y: glyph.y,
        }
    }
}

#[cfg(feature = "font")]
impl From<fontcore::GlyphRun> for GlyphRun {
    fn from(run: fontcore::GlyphRun) -> Self {
        Self {
            glyphs: run.glyphs.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Edge {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    winding: i32,
}

#[derive(Debug, Clone)]
struct FlattenedSubpath {
    points: Vec<(f32, f32)>,
    closed: bool,
}

struct CoverageMask {
    origin_x: i32,
    origin_y: i32,
    width: u32,
    height: u32,
    coverage: Vec<f32>,
}

fn paint_error(message: &str) -> Error {
    Box::new(PaintError {
        message: message.to_string(),
    })
}

fn normalize_paint_color(color: u32) -> u32 {
    if color <= 0x00ff_ffff {
        0xff00_0000 | color
    } else {
        color
    }
}

fn normalize_solid_color(color: u32) -> u32 {
    let color = normalize_paint_color(color);
    let alpha_hi = ((color >> 24) & 0xff) as u8;
    let alpha_lo = (color & 0xff) as u8;

    // `paintcore` colors are ARGB, but FontReader COLR/CPAL layers currently arrive as RGBA.
    // Keep explicit ARGB input intact and only reinterpret the unambiguous RGBA cases.
    if alpha_hi != 0x00 && alpha_hi != 0xff && (alpha_lo == 0x00 || alpha_lo == 0xff) {
        ((alpha_lo as u32) << 24) | (color >> 8)
    } else {
        color
    }
}

fn resolve_paint(paint: &GlyphPaint, default_color: u32) -> u32 {
    match paint {
        GlyphPaint::Solid(color) => normalize_solid_color(*color),
        GlyphPaint::CurrentColor => normalize_paint_color(default_color),
        GlyphPaint::LinearGradient(_) | GlyphPaint::RadialGradient(_) => {
            normalize_paint_color(default_color)
        }
    }
}

fn interpolate_channel(start: u8, end: u8, t: f32) -> u8 {
    (start as f32 + (end as f32 - start as f32) * t)
        .round()
        .clamp(0.0, 255.0) as u8
}

fn gradient_spread_t(mut t: f32, spread: GradientSpread) -> f32 {
    match spread {
        GradientSpread::Pad => t.clamp(0.0, 1.0),
        GradientSpread::Repeat => {
            t = t - t.floor();
            if t < 0.0 { t + 1.0 } else { t }
        }
        GradientSpread::Reflect => {
            let period = t.rem_euclid(2.0);
            if period <= 1.0 { period } else { 2.0 - period }
        }
    }
}

fn sample_gradient_stops(stops: &[GradientStop], t: f32) -> u32 {
    if stops.is_empty() {
        return 0;
    }
    if stops.len() == 1 {
        return normalize_solid_color(stops[0].color);
    }

    let mut stops: Vec<GradientStop> = stops.to_vec();
    stops.sort_by(|left, right| {
        left.offset
            .partial_cmp(&right.offset)
            .unwrap_or(Ordering::Equal)
    });
    let t = t.clamp(0.0, 1.0);
    if t <= stops[0].offset {
        return normalize_solid_color(stops[0].color);
    }

    for pair in stops.windows(2) {
        let start = pair[0];
        let end = pair[1];
        if t > end.offset {
            continue;
        }

        let start_color = normalize_solid_color(start.color);
        let end_color = normalize_solid_color(end.color);
        let span = (end.offset - start.offset).abs();
        let local_t = if span <= f32::EPSILON {
            0.0
        } else {
            ((t - start.offset) / (end.offset - start.offset)).clamp(0.0, 1.0)
        };

        let start_a = ((start_color >> 24) & 0xff) as u8;
        let start_r = ((start_color >> 16) & 0xff) as u8;
        let start_g = ((start_color >> 8) & 0xff) as u8;
        let start_b = (start_color & 0xff) as u8;
        let end_a = ((end_color >> 24) & 0xff) as u8;
        let end_r = ((end_color >> 16) & 0xff) as u8;
        let end_g = ((end_color >> 8) & 0xff) as u8;
        let end_b = (end_color & 0xff) as u8;

        return ((interpolate_channel(start_a, end_a, local_t) as u32) << 24)
            | ((interpolate_channel(start_r, end_r, local_t) as u32) << 16)
            | ((interpolate_channel(start_g, end_g, local_t) as u32) << 8)
            | interpolate_channel(start_b, end_b, local_t) as u32;
    }

    normalize_solid_color(stops.last().unwrap().color)
}

fn inverse_affine_point(transform: [f32; 6], x: f32, y: f32) -> (f32, f32) {
    let [a, b, c, d, e, f] = transform;
    let det = a * d - b * c;
    if det.abs() <= f32::EPSILON {
        return (x, y);
    }

    let px = x - e;
    let py = y - f;
    ((d * px - c * py) / det, (-b * px + a * py) / det)
}

fn sample_linear_gradient(gradient: &LinearGradientPaint, x: f32, y: f32) -> u32 {
    let (x, y) = inverse_affine_point(gradient.transform, x, y);
    let dx = gradient.x2 - gradient.x1;
    let dy = gradient.y2 - gradient.y1;
    let denom = dx * dx + dy * dy;
    let t = if denom <= f32::EPSILON {
        0.0
    } else {
        ((x - gradient.x1) * dx + (y - gradient.y1) * dy) / denom
    };
    sample_gradient_stops(&gradient.stops, gradient_spread_t(t, gradient.spread))
}

fn solve_radial_gradient_t(gradient: &RadialGradientPaint, x: f32, y: f32) -> f32 {
    let px = x - gradient.fx;
    let py = y - gradient.fy;
    let dcx = gradient.cx - gradient.fx;
    let dcy = gradient.cy - gradient.fy;
    let dr = gradient.r - gradient.fr;

    let a = dcx * dcx + dcy * dcy - dr * dr;
    let b = -2.0 * (px * dcx + py * dcy + gradient.fr * dr);
    let c = px * px + py * py - gradient.fr * gradient.fr;

    if a.abs() <= f32::EPSILON {
        if b.abs() <= f32::EPSILON {
            return 0.0;
        }
        return (-c / b).clamp(-1_000_000.0, 1_000_000.0);
    }

    let discriminant = b * b - 4.0 * a * c;
    if discriminant < 0.0 {
        return 0.0;
    }

    let sqrt_d = discriminant.sqrt();
    let t0 = (-b - sqrt_d) / (2.0 * a);
    let t1 = (-b + sqrt_d) / (2.0 * a);

    match (t0.is_finite(), t1.is_finite()) {
        (true, true) => {
            if t0 >= 0.0 && t1 >= 0.0 {
                t0.min(t1)
            } else if t0 >= 0.0 {
                t0
            } else {
                t1
            }
        }
        (true, false) => t0,
        (false, true) => t1,
        (false, false) => 0.0,
    }
}

fn sample_radial_gradient(gradient: &RadialGradientPaint, x: f32, y: f32) -> u32 {
    let (x, y) = inverse_affine_point(gradient.transform, x, y);
    let t = solve_radial_gradient_t(gradient, x, y);
    sample_gradient_stops(&gradient.stops, gradient_spread_t(t, gradient.spread))
}

fn resolve_paint_at(paint: &GlyphPaint, default_color: u32, x: f32, y: f32) -> u32 {
    match paint {
        GlyphPaint::Solid(_) | GlyphPaint::CurrentColor => resolve_paint(paint, default_color),
        GlyphPaint::LinearGradient(gradient) => sample_linear_gradient(gradient, x, y),
        GlyphPaint::RadialGradient(gradient) => sample_radial_gradient(gradient, x, y),
    }
}

fn push_point(points: &mut Vec<(f32, f32)>, point: (f32, f32)) {
    const EPSILON: f32 = 0.001;
    if let Some(last) = points.last() {
        if (last.0 - point.0).abs() <= EPSILON && (last.1 - point.1).abs() <= EPSILON {
            return;
        }
    }
    points.push(point);
}

fn point_segment_distance_sq(point: (f32, f32), start: (f32, f32), end: (f32, f32)) -> f32 {
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    let length_sq = dx * dx + dy * dy;
    if length_sq <= f32::EPSILON {
        let px = point.0 - start.0;
        let py = point.1 - start.1;
        return px * px + py * py;
    }

    let t = (((point.0 - start.0) * dx + (point.1 - start.1) * dy) / length_sq).clamp(0.0, 1.0);
    let projection = (start.0 + dx * t, start.1 + dy * t);
    let px = point.0 - projection.0;
    let py = point.1 - projection.1;
    px * px + py * py
}

// Font outlines already arrive in device space. Estimate a bounded segment count once, then
// sample the curve directly. This avoids recursive half-pixel subdivision on long smooth curves.
const CURVE_FLATNESS_TOLERANCE_SQ: f32 = 0.25;
const CURVE_MAX_SEGMENTS: usize = 64;
const CURVE_SEGMENT_LENGTH: f32 = 4.0;

fn distance(a: (f32, f32), b: (f32, f32)) -> f32 {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    (dx * dx + dy * dy).sqrt()
}

fn curve_segment_count(control_polygon_length: f32, flatness_sq: f32) -> usize {
    let length_steps = (control_polygon_length / CURVE_SEGMENT_LENGTH).ceil() as usize;
    let flatness_steps = (flatness_sq / CURVE_FLATNESS_TOLERANCE_SQ).sqrt().ceil() as usize;
    length_steps
        .max(flatness_steps)
        .clamp(1, CURVE_MAX_SEGMENTS)
}

fn quadratic_point(start: (f32, f32), control: (f32, f32), end: (f32, f32), t: f32) -> (f32, f32) {
    let mt = 1.0 - t;
    let a = mt * mt;
    let b = 2.0 * mt * t;
    let c = t * t;
    (
        a * start.0 + b * control.0 + c * end.0,
        a * start.1 + b * control.1 + c * end.1,
    )
}

fn cubic_point(
    start: (f32, f32),
    control1: (f32, f32),
    control2: (f32, f32),
    end: (f32, f32),
    t: f32,
) -> (f32, f32) {
    let mt = 1.0 - t;
    let a = mt * mt * mt;
    let b = 3.0 * mt * mt * t;
    let c = 3.0 * mt * t * t;
    let d = t * t * t;
    (
        a * start.0 + b * control1.0 + c * control2.0 + d * end.0,
        a * start.1 + b * control1.1 + c * control2.1 + d * end.1,
    )
}

fn flatten_quadratic_segment(
    points: &mut Vec<(f32, f32)>,
    start: (f32, f32),
    control: (f32, f32),
    end: (f32, f32),
) {
    let flatness = point_segment_distance_sq(control, start, end);
    let control_polygon_length = distance(start, control) + distance(control, end);
    let segment_count = curve_segment_count(control_polygon_length, flatness);
    for step in 1..segment_count {
        let t = step as f32 / segment_count as f32;
        push_point(points, quadratic_point(start, control, end, t));
    }
    push_point(points, end);
}

fn flatten_cubic_segment(
    points: &mut Vec<(f32, f32)>,
    start: (f32, f32),
    control1: (f32, f32),
    control2: (f32, f32),
    end: (f32, f32),
) {
    let flatness = point_segment_distance_sq(control1, start, end)
        .max(point_segment_distance_sq(control2, start, end));
    let control_polygon_length =
        distance(start, control1) + distance(control1, control2) + distance(control2, end);
    let segment_count = curve_segment_count(control_polygon_length, flatness);
    for step in 1..segment_count {
        let t = step as f32 / segment_count as f32;
        push_point(points, cubic_point(start, control1, control2, end, t));
    }
    push_point(points, end);
}

fn flush_subpath(subpaths: &mut Vec<FlattenedSubpath>, points: &mut Vec<(f32, f32)>, closed: bool) {
    if points.len() < 2 {
        points.clear();
        return;
    }
    subpaths.push(FlattenedSubpath {
        points: std::mem::take(points),
        closed,
    });
}

fn flatten_commands(commands: &[Command], offset_x: f32, offset_y: f32) -> Vec<FlattenedSubpath> {
    let mut subpaths = Vec::new();
    let mut points = Vec::new();
    let mut current_point = None;
    let mut start_point = None;

    for command in commands {
        match command {
            Command::MoveTo(x, y) => {
                flush_subpath(&mut subpaths, &mut points, false);
                let point = (x + offset_x, y + offset_y);
                points.push(point);
                current_point = Some(point);
                start_point = Some(point);
            }
            Command::Line(x, y) => {
                if let Some(current) = current_point {
                    let point = (x + offset_x, y + offset_y);
                    if points.is_empty() {
                        points.push(current);
                    }
                    push_point(&mut points, point);
                    current_point = Some(point);
                }
            }
            Command::Bezier(control, end) => {
                if let Some(start) = current_point {
                    let control = (control.0 + offset_x, control.1 + offset_y);
                    let end = (end.0 + offset_x, end.1 + offset_y);
                    if points.is_empty() {
                        points.push(start);
                    }
                    flatten_quadratic_segment(&mut points, start, control, end);
                    current_point = Some(end);
                }
            }
            Command::CubicBezier(control1, control2, end) => {
                if let Some(start) = current_point {
                    let control1 = (control1.0 + offset_x, control1.1 + offset_y);
                    let control2 = (control2.0 + offset_x, control2.1 + offset_y);
                    let end = (end.0 + offset_x, end.1 + offset_y);
                    if points.is_empty() {
                        points.push(start);
                    }
                    flatten_cubic_segment(&mut points, start, control1, control2, end);
                    current_point = Some(end);
                }
            }
            Command::Close => {
                if let Some(start) = start_point {
                    if points.is_empty() {
                        points.push(start);
                    }
                    push_point(&mut points, start);
                }
                flush_subpath(&mut subpaths, &mut points, true);
                current_point = start_point;
                start_point = None;
            }
        }
    }

    flush_subpath(&mut subpaths, &mut points, false);
    subpaths
}

fn subpath_bounds(subpaths: &[FlattenedSubpath]) -> Option<GlyphBounds> {
    let mut iter = subpaths
        .iter()
        .flat_map(|subpath| subpath.points.iter().copied());
    let first = iter.next()?;

    let mut bounds = GlyphBounds {
        min_x: first.0,
        min_y: first.1,
        max_x: first.0,
        max_y: first.1,
    };

    for (x, y) in iter {
        bounds.min_x = bounds.min_x.min(x);
        bounds.min_y = bounds.min_y.min(y);
        bounds.max_x = bounds.max_x.max(x);
        bounds.max_y = bounds.max_y.max(y);
    }

    Some(bounds)
}

fn contour_edges(contours: &[Vec<(f32, f32)>]) -> Vec<Edge> {
    let mut edges = Vec::new();

    for contour in contours {
        for window in contour.windows(2) {
            let (x0, y0) = window[0];
            let (x1, y1) = window[1];
            if (y0 - y1).abs() <= f32::EPSILON {
                continue;
            }
            let winding = if y1 > y0 { 1 } else { -1 };
            edges.push(Edge {
                x0,
                y0,
                x1,
                y1,
                winding,
            });
        }
    }

    edges
}

fn subpaths_to_fill_contours(subpaths: &[FlattenedSubpath]) -> Vec<Vec<(f32, f32)>> {
    subpaths
        .iter()
        .filter_map(|subpath| {
            if subpath.points.len() < 2 {
                return None;
            }
            let mut contour = subpath.points.clone();
            if contour.first() != contour.last() {
                contour.push(contour[0]);
            }
            Some(contour)
        })
        .collect()
}

fn stroke_segments(subpaths: &[FlattenedSubpath]) -> Vec<((f32, f32), (f32, f32))> {
    let mut segments = Vec::new();

    for subpath in subpaths {
        for window in subpath.points.windows(2) {
            if window[0] != window[1] {
                segments.push((window[0], window[1]));
            }
        }
    }

    segments
}

// We rasterize vector glyphs in device space, so rounded low-resolution glyphs benefit from
// denser vertical supersampling than generic shapes.
const GLYPH_AA_SUBPIXEL_ROW_COUNT: usize = 32;

fn coverage_bounds_for_target(
    bounds: &GlyphBounds,
    target_size: Option<(u32, u32)>,
) -> Option<(i32, i32, u32, u32)> {
    let origin_x = bounds.min_x.floor() as i32;
    let origin_y = bounds.min_y.floor() as i32;
    let max_x = bounds.max_x.ceil() as i32;
    let max_y = bounds.max_y.ceil() as i32;

    let (origin_x, origin_y, max_x, max_y) =
        if let Some((target_width, target_height)) = target_size {
            let target_width = target_width.min(i32::MAX as u32) as i32;
            let target_height = target_height.min(i32::MAX as u32) as i32;
            (
                origin_x.clamp(0, target_width),
                origin_y.clamp(0, target_height),
                max_x.clamp(0, target_width),
                max_y.clamp(0, target_height),
            )
        } else {
            (origin_x, origin_y, max_x, max_y)
        };

    let width = max_x.saturating_sub(origin_x) as u32;
    let height = max_y.saturating_sub(origin_y) as u32;
    if width == 0 || height == 0 {
        return None;
    }

    Some((origin_x, origin_y, width, height))
}

fn coverage_bounds(bounds: &GlyphBounds) -> Option<(i32, i32, u32, u32)> {
    coverage_bounds_for_target(bounds, None)
}

fn blend_coverage_pixel(screen: &mut dyn Screen, x: i32, y: i32, color: u32, coverage: f32) {
    if x < 0 || y < 0 || x >= screen.width() as i32 || y >= screen.height() as i32 {
        return;
    }

    let coverage = coverage.clamp(0.0, 1.0);
    if coverage <= 0.0 {
        return;
    }

    let (red, green, blue, alpha) = color_tuple(color);
    let src_alpha = (alpha as f32 / 255.0) * coverage;
    if src_alpha <= f32::EPSILON {
        return;
    }

    let width = screen.width();
    let pos = (y as u32 * width * 4 + x as u32 * 4) as usize;
    let buf = screen.buffer_mut();
    let dst_alpha = buf[pos + 3] as f32 / 255.0;
    let out_alpha = src_alpha + dst_alpha * (1.0 - src_alpha);
    if out_alpha <= f32::EPSILON {
        return;
    }

    let dst_scale = dst_alpha * (1.0 - src_alpha);
    let red = ((red as f32 * src_alpha + buf[pos] as f32 * dst_scale) / out_alpha)
        .round()
        .clamp(0.0, 255.0) as u8;
    let green = ((green as f32 * src_alpha + buf[pos + 1] as f32 * dst_scale) / out_alpha)
        .round()
        .clamp(0.0, 255.0) as u8;
    let blue = ((blue as f32 * src_alpha + buf[pos + 2] as f32 * dst_scale) / out_alpha)
        .round()
        .clamp(0.0, 255.0) as u8;
    let alpha = (out_alpha * 255.0).round().clamp(0.0, 255.0) as u8;

    buf[pos] = red;
    buf[pos + 1] = green;
    buf[pos + 2] = blue;
    buf[pos + 3] = alpha;
}

fn contour_bounds(contours: &[Vec<(f32, f32)>]) -> Option<GlyphBounds> {
    let mut iter = contours.iter().flat_map(|points| points.iter().copied());
    let first = iter.next()?;
    let mut bounds = GlyphBounds {
        min_x: first.0,
        min_y: first.1,
        max_x: first.0,
        max_y: first.1,
    };
    for (x, y) in iter {
        bounds.min_x = bounds.min_x.min(x);
        bounds.min_y = bounds.min_y.min(y);
        bounds.max_x = bounds.max_x.max(x);
        bounds.max_y = bounds.max_y.max(y);
    }
    Some(bounds)
}

#[derive(Debug, Clone, Copy)]
struct PreparedFillEdge {
    x0: f32,
    y0: f32,
    dx: f32,
    y_min: f32,
    y_max: f32,
    inv_dy: f32,
    direction: i32,
    is_vertical: bool,
}

impl PreparedFillEdge {
    fn from_edge(edge: Edge, origin_x: i32, origin_y: i32) -> Self {
        let x0 = edge.x0 - origin_x as f32;
        let y0 = edge.y0 - origin_y as f32;
        let x1 = edge.x1 - origin_x as f32;
        let y1 = edge.y1 - origin_y as f32;
        let dx = x1 - x0;
        Self {
            x0,
            y0,
            dx,
            y_min: y0.min(y1),
            y_max: y0.max(y1),
            inv_dy: 1.0 / (y1 - y0),
            direction: edge.winding,
            is_vertical: dx.abs() <= 1.0e-6,
        }
    }
}

#[derive(Default)]
struct FillRowScratch {
    active_edges: Vec<PreparedFillEdge>,
    intersections: Vec<(f32, i32)>,
    grouped: Vec<(f32, i32)>,
}

#[inline]
fn accumulate_row_span(row: &mut [f32], start_x: f32, end_x: f32, row_weight: f32) {
    if start_x >= end_x || row.is_empty() {
        return;
    }
    let sx = start_x.max(0.0);
    let ex = end_x.min(row.len() as f32);
    if sx >= ex {
        return;
    }
    let first = (sx.floor() as usize).min(row.len() - 1);
    let last = ((ex.ceil() as usize).saturating_sub(1)).min(row.len() - 1);
    if first == last {
        let overlap = (ex.min((first + 1) as f32) - sx.max(first as f32)).clamp(0.0, 1.0);
        if overlap > 0.0 {
            row[first] += overlap * row_weight;
        }
        return;
    }
    let left_overlap = ((first + 1) as f32 - sx).clamp(0.0, 1.0);
    if left_overlap > 0.0 {
        row[first] += left_overlap * row_weight;
    }
    for cell in &mut row[(first + 1)..last] {
        *cell += row_weight;
    }
    let right_overlap = (ex - last as f32).clamp(0.0, 1.0);
    if right_overlap > 0.0 {
        row[last] += right_overlap * row_weight;
    }
}

fn accumulate_scanline_intersections(
    row_coverage: &mut [f32],
    rule: FillRule,
    row_weight: f32,
    intersections: &mut Vec<(f32, i32)>,
    grouped: &mut Vec<(f32, i32)>,
) {
    if intersections.is_empty() {
        return;
    }
    intersections.sort_by(|a, b| a.0.total_cmp(&b.0));

    match rule {
        FillRule::EvenOdd => {
            let mut i = 0;
            while i + 1 < intersections.len() {
                accumulate_row_span(
                    row_coverage,
                    intersections[i].0,
                    intersections[i + 1].0,
                    row_weight,
                );
                i += 2;
            }
        }
        FillRule::NonZero => {
            grouped.clear();
            for &(x, delta) in intersections.iter() {
                if let Some(last) = grouped.last_mut() {
                    if (last.0 - x).abs() <= 0.001 {
                        last.1 += delta;
                        continue;
                    }
                }
                grouped.push((x, delta));
            }

            let mut winding = 0;
            let mut start_x = None;
            for &(x, delta) in grouped.iter() {
                let previous = winding;
                winding += delta;
                if previous == 0 && winding != 0 {
                    start_x = Some(x);
                } else if previous != 0 && winding == 0 {
                    if let Some(sx) = start_x.take() {
                        accumulate_row_span(row_coverage, sx, x, row_weight);
                    }
                }
            }
        }
    }
}

const SUBPIXEL_ALPHA_LUT: [u8; GLYPH_AA_SUBPIXEL_ROW_COUNT + 1] = [
    0, 8, 16, 24, 32, 40, 48, 56, 64, 72, 80, 88, 96, 104, 112, 120, 128, 135, 143, 151, 159, 167,
    175, 183, 191, 199, 207, 215, 223, 231, 239, 247, 255,
];

#[inline]
fn quantize_coverage(cov: f32) -> u8 {
    if cov <= 0.0 {
        0
    } else if cov >= 1.0 {
        255
    } else {
        (cov * 255.0 + 0.5) as u8
    }
}

#[inline]
fn fill_opaque_solid_span(
    screen: &mut dyn Screen,
    screen_y: i32,
    origin_x: i32,
    mask_w: u32,
    start_x: f32,
    end_x: f32,
    rgba: [u8; 4],
    paint_color: Color,
    options: DrawOptions<'_>,
) {
    if start_x >= end_x || mask_w == 0 {
        return;
    }
    let sx = start_x.max(0.0);
    let ex = end_x.min(mask_w as f32);
    if sx >= ex {
        return;
    }
    let mask_w_usize = mask_w as usize;
    let first = (sx.floor() as usize).min(mask_w_usize - 1);
    let last = ((ex.ceil() as usize).saturating_sub(1)).min(mask_w_usize - 1);
    let screen_w = screen.width() as i32;
    let row_base = screen_y as usize * screen.width() as usize;

    let (full_start, full_end) = if first == last {
        let overlap = (ex.min((first + 1) as f32) - sx.max(first as f32)).clamp(0.0, 1.0);
        let q = quantize_coverage(overlap);
        if q == 255 {
            (first, first + 1)
        } else {
            if q > 0 {
                let screen_x = origin_x.saturating_add(first as i32);
                blend_pixel(
                    screen,
                    screen_x,
                    screen_y,
                    paint_color,
                    q as f32 / 255.0,
                    options,
                );
            }
            return;
        }
    } else {
        let left_q = quantize_coverage(((first + 1) as f32 - sx).clamp(0.0, 1.0));
        let full_start = if left_q == 255 {
            first
        } else {
            if left_q > 0 {
                let screen_x = origin_x.saturating_add(first as i32);
                blend_pixel(
                    screen,
                    screen_x,
                    screen_y,
                    paint_color,
                    left_q as f32 / 255.0,
                    options,
                );
            }
            first + 1
        };

        let right_q = quantize_coverage((ex - last as f32).clamp(0.0, 1.0));
        let full_end = if right_q == 255 {
            last + 1
        } else {
            if right_q > 0 {
                let screen_x = origin_x.saturating_add(last as i32);
                blend_pixel(
                    screen,
                    screen_x,
                    screen_y,
                    paint_color,
                    right_q as f32 / 255.0,
                    options,
                );
            }
            last
        };
        (full_start, full_end)
    };

    if full_start >= full_end {
        return;
    }
    let sx_start = origin_x
        .saturating_add(full_start as i32)
        .clamp(0, screen_w) as usize;
    let sx_end = origin_x.saturating_add(full_end as i32).clamp(0, screen_w) as usize;
    if sx_start < sx_end {
        let buf = screen.buffer_mut();
        let byte_start = (row_base + sx_start) * 4;
        let byte_end = (row_base + sx_end) * 4;
        for px in buf[byte_start..byte_end].chunks_exact_mut(4) {
            px.copy_from_slice(&rgba);
        }
    }
}

fn fill_uniform_row_opaque_solid(
    rule: FillRule,
    scratch: &mut FillRowScratch,
    screen: &mut dyn Screen,
    screen_y: i32,
    origin_x: i32,
    mask_w: u32,
    rgba: [u8; 4],
    paint_color: Color,
    options: DrawOptions<'_>,
) {
    scratch.intersections.clear();
    for edge in &scratch.active_edges {
        scratch.intersections.push((edge.x0, edge.direction));
    }
    if scratch.intersections.is_empty() {
        return;
    }
    scratch.intersections.sort_by(|a, b| a.0.total_cmp(&b.0));

    match rule {
        FillRule::EvenOdd => {
            let mut i = 0;
            while i + 1 < scratch.intersections.len() {
                fill_opaque_solid_span(
                    screen,
                    screen_y,
                    origin_x,
                    mask_w,
                    scratch.intersections[i].0,
                    scratch.intersections[i + 1].0,
                    rgba,
                    paint_color,
                    options,
                );
                i += 2;
            }
        }
        FillRule::NonZero => {
            scratch.grouped.clear();
            for &(x, delta) in scratch.intersections.iter() {
                if let Some(last) = scratch.grouped.last_mut() {
                    if (last.0 - x).abs() <= 0.001 {
                        last.1 += delta;
                        continue;
                    }
                }
                scratch.grouped.push((x, delta));
            }

            let mut winding = 0;
            let mut start_x = None;
            for &(x, delta) in scratch.grouped.iter() {
                let previous = winding;
                winding += delta;
                if previous == 0 && winding != 0 {
                    start_x = Some(x);
                } else if previous != 0 && winding == 0 {
                    if let Some(sx) = start_x.take() {
                        fill_opaque_solid_span(
                            screen,
                            screen_y,
                            origin_x,
                            mask_w,
                            sx,
                            x,
                            rgba,
                            paint_color,
                            options,
                        );
                    }
                }
            }
        }
    }
}

fn rasterize_fill_row(
    y: u32,
    edges: &[PreparedFillEdge],
    rule: FillRule,
    scratch: &mut FillRowScratch,
    row_coverage: &mut [f32],
) -> bool {
    let row_top = y as f32;
    let row_bottom = (y + 1) as f32;
    scratch.active_edges.clear();
    for &edge in edges {
        if edge.y_min < row_bottom && edge.y_max > row_top {
            scratch.active_edges.push(edge);
        }
    }
    if scratch.active_edges.is_empty() {
        return false;
    }

    row_coverage.fill(0.0);

    let all_vertical_full_row = scratch
        .active_edges
        .iter()
        .all(|edge| edge.is_vertical && edge.y_min <= row_top && edge.y_max >= row_bottom);

    if all_vertical_full_row {
        scratch.intersections.clear();
        for edge in &scratch.active_edges {
            scratch.intersections.push((edge.x0, edge.direction));
        }
        accumulate_scanline_intersections(
            row_coverage,
            rule,
            1.0,
            &mut scratch.intersections,
            &mut scratch.grouped,
        );
        return true;
    }

    let row_weight = 1.0 / GLYPH_AA_SUBPIXEL_ROW_COUNT as f32;
    for subpixel_index in 0..GLYPH_AA_SUBPIXEL_ROW_COUNT {
        let scan_y = row_top + (subpixel_index as f32 + 0.5) / GLYPH_AA_SUBPIXEL_ROW_COUNT as f32;
        scratch.intersections.clear();
        for edge in &scratch.active_edges {
            if scan_y < edge.y_min || scan_y >= edge.y_max {
                continue;
            }
            let x = if edge.is_vertical {
                edge.x0
            } else {
                edge.x0 + edge.dx * ((scan_y - edge.y0) * edge.inv_dy)
            };
            scratch.intersections.push((x, edge.direction));
        }
        accumulate_scanline_intersections(
            row_coverage,
            rule,
            row_weight,
            &mut scratch.intersections,
            &mut scratch.grouped,
        );
    }

    true
}

fn prepare_fill_edges(
    contours: &[Vec<(f32, f32)>],
    target_size: Option<(u32, u32)>,
) -> Option<(i32, i32, u32, u32, Vec<PreparedFillEdge>)> {
    let bounds = contour_bounds(contours)?;
    let (origin_x, origin_y, width, height) = coverage_bounds_for_target(&bounds, target_size)?;
    let edges = contour_edges(contours);
    if edges.is_empty() {
        return None;
    }
    let prepared = edges
        .into_iter()
        .map(|edge| PreparedFillEdge::from_edge(edge, origin_x, origin_y))
        .collect();
    Some((origin_x, origin_y, width, height, prepared))
}

fn rasterize_fill_coverage(
    contours: &[Vec<(f32, f32)>],
    rule: FillRule,
    target_size: Option<(u32, u32)>,
) -> Option<CoverageMask> {
    let (origin_x, origin_y, width, height, prepared_edges) =
        prepare_fill_edges(contours, target_size)?;
    let mut coverage = vec![0.0_f32; width as usize * height as usize];
    let mut scratch = FillRowScratch::default();
    let stride = width as usize;

    for y in 0..height {
        let row_offset = y as usize * stride;
        let row_slice = &mut coverage[row_offset..row_offset + stride];
        rasterize_fill_row(y, &prepared_edges, rule, &mut scratch, row_slice);
    }

    Some(CoverageMask {
        origin_x,
        origin_y,
        width,
        height,
        coverage,
    })
}

#[inline]
fn dist_sq(a: (f32, f32), b: (f32, f32)) -> f32 {
    let dx = a.0 - b.0;
    let dy = a.1 - b.1;
    dx * dx + dy * dy
}

fn clamp_local_range(
    min_world: f32,
    max_world: f32,
    origin: i32,
    limit: u32,
) -> Option<(i32, i32)> {
    if !min_world.is_finite() || !max_world.is_finite() || limit == 0 {
        return None;
    }
    let max_local = limit.saturating_sub(1).min(i32::MAX as u32) as i32;
    let start_world = origin as f32;
    let end_world = (origin + max_local) as f32 + 1.0;
    if max_world < start_world || min_world > end_world {
        return None;
    }
    let lo = (min_world
        .floor()
        .clamp(start_world, (origin + max_local) as f32) as i32)
        - origin;
    let hi = (max_world
        .ceil()
        .clamp(start_world, (origin + max_local) as f32) as i32)
        - origin;
    (lo <= hi).then_some((lo, hi))
}

const STROKE_TILE_SHIFT: usize = 4;
const STROKE_TILE_SIZE: usize = 1 << STROKE_TILE_SHIFT;
const STROKE_TILE_MASK: usize = STROKE_TILE_SIZE - 1;
const STROKE_TILE_AREA: usize = STROKE_TILE_SIZE * STROKE_TILE_SIZE;

struct SparseStrokeBits {
    origin_x: i32,
    origin_y: i32,
    width: u32,
    height: u32,
    tiles_x: usize,
    tile_indices: Vec<u32>,
    tiles: Vec<(u32, u32, [u32; STROKE_TILE_AREA])>,
}

impl SparseStrokeBits {
    fn new(origin_x: i32, origin_y: i32, width: u32, height: u32) -> Self {
        let tiles_x = (width as usize).div_ceil(STROKE_TILE_SIZE);
        let tiles_y = (height as usize).div_ceil(STROKE_TILE_SIZE);
        Self {
            origin_x,
            origin_y,
            width,
            height,
            tiles_x,
            tile_indices: vec![u32::MAX; tiles_x * tiles_y],
            tiles: Vec::new(),
        }
    }

    #[inline]
    fn get_bits(&self, x: usize, y: usize) -> u32 {
        let tx = x >> STROKE_TILE_SHIFT;
        let ty = y >> STROKE_TILE_SHIFT;
        let idx = self.tile_indices[ty * self.tiles_x + tx];
        if idx == u32::MAX {
            0
        } else {
            let local = ((y & STROKE_TILE_MASK) << STROKE_TILE_SHIFT) | (x & STROKE_TILE_MASK);
            self.tiles[idx as usize].2[local]
        }
    }

    #[inline]
    fn set_bits(&mut self, x: usize, y: usize, bits: u32) {
        let tx = x >> STROKE_TILE_SHIFT;
        let ty = y >> STROKE_TILE_SHIFT;
        let grid_idx = ty * self.tiles_x + tx;
        let tile_idx = self.tile_indices[grid_idx];
        let tile = if tile_idx != u32::MAX {
            &mut self.tiles[tile_idx as usize].2
        } else {
            let new_idx = self.tiles.len() as u32;
            self.tile_indices[grid_idx] = new_idx;
            self.tiles
                .push((tx as u32, ty as u32, [0u32; STROKE_TILE_AREA]));
            &mut self.tiles[new_idx as usize].2
        };
        let local = ((y & STROKE_TILE_MASK) << STROKE_TILE_SHIFT) | (x & STROKE_TILE_MASK);
        tile[local] = bits;
    }

    #[inline]
    fn or_bits(&mut self, x: usize, y: usize, bits: u32) {
        if bits == 0 {
            return;
        }
        let tx = x >> STROKE_TILE_SHIFT;
        let ty = y >> STROKE_TILE_SHIFT;
        let grid_idx = ty * self.tiles_x + tx;
        let tile_idx = self.tile_indices[grid_idx];
        let tile = if tile_idx != u32::MAX {
            &mut self.tiles[tile_idx as usize].2
        } else {
            let new_idx = self.tiles.len() as u32;
            self.tile_indices[grid_idx] = new_idx;
            self.tiles
                .push((tx as u32, ty as u32, [0u32; STROKE_TILE_AREA]));
            &mut self.tiles[new_idx as usize].2
        };
        let local = ((y & STROKE_TILE_MASK) << STROKE_TILE_SHIFT) | (x & STROKE_TILE_MASK);
        tile[local] |= bits;
    }

    fn into_coverage_mask(self) -> CoverageMask {
        let row_weight = 1.0 / GLYPH_AA_SUBPIXEL_ROW_COUNT as f32;
        let stride = self.width as usize;
        let mut coverage = vec![0.0_f32; stride * self.height as usize];
        for &(tx, ty, ref tile_bits) in &self.tiles {
            let tile_x = (tx as usize) << STROKE_TILE_SHIFT;
            let tile_y = (ty as usize) << STROKE_TILE_SHIFT;
            let max_ly = (self.height as usize - tile_y).min(STROKE_TILE_SIZE);
            let max_lx = (stride - tile_x).min(STROKE_TILE_SIZE);
            for ly in 0..max_ly {
                let dst_row = (tile_y + ly) * stride + tile_x;
                let tile_row = ly << STROKE_TILE_SHIFT;
                for lx in 0..max_lx {
                    let bits = tile_bits[tile_row | lx];
                    if bits != 0 {
                        coverage[dst_row + lx] = bits.count_ones() as f32 * row_weight;
                    }
                }
            }
        }
        CoverageMask {
            origin_x: self.origin_x,
            origin_y: self.origin_y,
            width: self.width,
            height: self.height,
            coverage,
        }
    }
}

#[inline]
fn rasterize_segment_bits(
    hit_bits: &mut SparseStrokeBits,
    start: (f32, f32),
    dx: f32,
    dy: f32,
    min_t: f32,
    max_t: f32,
    radius: f32,
    mut covers: impl FnMut((f32, f32)) -> bool,
) {
    let origin_x = hit_bits.origin_x;
    let origin_y = hit_bits.origin_y;
    let width = hit_bits.width;
    let height = hit_bits.height;
    let seg_y0 = start.1 + min_t * dy;
    let seg_y1 = start.1 + max_t * dy;
    let pad = radius + 1.0;
    let Some((y_start, y_end)) = clamp_local_range(
        seg_y0.min(seg_y1) - pad,
        seg_y0.max(seg_y1) + pad,
        origin_y,
        height,
    ) else {
        return;
    };
    let is_horizontal = dy.abs() <= 1.0e-6 && dx.abs() > f32::EPSILON;
    let is_vertical = dx.abs() <= 1.0e-6 && dy.abs() > f32::EPSILON;
    let near_horizontal = dy.abs() <= 1.0e-4;
    let inv_dy = if near_horizontal { 0.0 } else { 1.0 / dy };
    let full_x0 = start.0 + min_t * dx;
    let full_x1 = start.0 + max_t * dx;
    let full_min_x = full_x0.min(full_x1) - pad;
    let full_max_x = full_x0.max(full_x1) + pad;
    let radius_sq = radius * radius;

    if is_horizontal {
        let y0 = start.1;
        let seg_min_x = full_x0.min(full_x1);
        let seg_max_x = full_x0.max(full_x1);
        let Some((x_start, x_end)) = clamp_local_range(full_min_x, full_max_x, origin_x, width)
        else {
            return;
        };
        for y in y_start..=y_end {
            let world_y = origin_y as f32 + y as f32;
            let mut row_bits = 0u32;
            for subpixel_index in 0..GLYPH_AA_SUBPIXEL_ROW_COUNT {
                let sample_y =
                    world_y + (subpixel_index as f32 + 0.5) / GLYPH_AA_SUBPIXEL_ROW_COUNT as f32;
                let dist_y = sample_y - y0;
                if dist_y * dist_y <= radius_sq {
                    row_bits |= 1u32 << subpixel_index;
                }
            }
            let y_usize = y as usize;
            for x in x_start..=x_end {
                let x_usize = x as usize;
                let sample_x = origin_x as f32 + x as f32 + 0.5;
                if sample_x >= seg_min_x && sample_x <= seg_max_x {
                    if row_bits != 0 {
                        hit_bits.or_bits(x_usize, y_usize, row_bits);
                    }
                    continue;
                }
                let prev_bits = hit_bits.get_bits(x_usize, y_usize);
                if prev_bits == u32::MAX {
                    continue;
                }
                let mut bits = prev_bits;
                for subpixel_index in 0..GLYPH_AA_SUBPIXEL_ROW_COUNT {
                    let bit = 1u32 << subpixel_index;
                    if (bits & bit) != 0 {
                        continue;
                    }
                    let sample_y = world_y
                        + (subpixel_index as f32 + 0.5) / GLYPH_AA_SUBPIXEL_ROW_COUNT as f32;
                    if covers((sample_x, sample_y)) {
                        bits |= bit;
                    }
                }
                if bits != prev_bits {
                    hit_bits.set_bits(x_usize, y_usize, bits);
                }
            }
        }
        return;
    }

    if is_vertical {
        let x0 = start.0;
        let full_y0 = start.1 + min_t * dy;
        let full_y1 = start.1 + max_t * dy;
        let seg_min_y = full_y0.min(full_y1);
        let seg_max_y = full_y0.max(full_y1);
        let Some((x_start, x_end)) = clamp_local_range(full_min_x, full_max_x, origin_x, width)
        else {
            return;
        };
        for y in y_start..=y_end {
            let world_y = origin_y as f32 + y as f32;
            let y_usize = y as usize;
            if world_y >= seg_min_y && world_y + 1.0 <= seg_max_y {
                for x in x_start..=x_end {
                    let sample_x = origin_x as f32 + x as f32 + 0.5;
                    let dist_x = sample_x - x0;
                    if dist_x * dist_x <= radius_sq {
                        hit_bits.set_bits(x as usize, y_usize, u32::MAX);
                    }
                }
                continue;
            }
            for x in x_start..=x_end {
                let x_usize = x as usize;
                let prev_bits = hit_bits.get_bits(x_usize, y_usize);
                if prev_bits == u32::MAX {
                    continue;
                }
                let mut bits = prev_bits;
                let sample_x = origin_x as f32 + x as f32 + 0.5;
                for subpixel_index in 0..GLYPH_AA_SUBPIXEL_ROW_COUNT {
                    let bit = 1u32 << subpixel_index;
                    if (bits & bit) != 0 {
                        continue;
                    }
                    let sample_y = world_y
                        + (subpixel_index as f32 + 0.5) / GLYPH_AA_SUBPIXEL_ROW_COUNT as f32;
                    if covers((sample_x, sample_y)) {
                        bits |= bit;
                    }
                }
                if bits != prev_bits {
                    hit_bits.set_bits(x_usize, y_usize, bits);
                }
            }
        }
        return;
    }

    for y in y_start..=y_end {
        let world_y = origin_y as f32 + y as f32;
        let (min_x, max_x) = if near_horizontal {
            (full_min_x, full_max_x)
        } else {
            let t_a = (world_y - pad - start.1) * inv_dy;
            let t_b = (world_y + 1.0 + pad - start.1) * inv_dy;
            let t_lo = t_a.min(t_b).clamp(min_t, max_t);
            let t_hi = t_a.max(t_b).clamp(min_t, max_t);
            let x0 = start.0 + t_lo * dx;
            let x1 = start.0 + t_hi * dx;
            (x0.min(x1) - pad, x0.max(x1) + pad)
        };
        let Some((x_start, x_end)) = clamp_local_range(min_x, max_x, origin_x, width) else {
            continue;
        };
        let y_usize = y as usize;
        for x in x_start..=x_end {
            let x_usize = x as usize;
            let prev_bits = hit_bits.get_bits(x_usize, y_usize);
            if prev_bits == u32::MAX {
                continue;
            }
            let mut bits = prev_bits;
            let sample_x = origin_x as f32 + x as f32 + 0.5;
            for subpixel_index in 0..GLYPH_AA_SUBPIXEL_ROW_COUNT {
                let bit = 1u32 << subpixel_index;
                if (bits & bit) != 0 {
                    continue;
                }
                let sample_y =
                    world_y + (subpixel_index as f32 + 0.5) / GLYPH_AA_SUBPIXEL_ROW_COUNT as f32;
                if covers((sample_x, sample_y)) {
                    bits |= bit;
                }
            }
            if bits != prev_bits {
                hit_bits.set_bits(x_usize, y_usize, bits);
            }
        }
    }
}

fn rasterize_stroke_coverage(
    subpaths: &[FlattenedSubpath],
    stroke_width: f32,
) -> Option<CoverageMask> {
    const { assert!(GLYPH_AA_SUBPIXEL_ROW_COUNT == 32) };
    let radius = (stroke_width.max(0.0) * 0.5).max(0.5);
    let radius_sq = radius * radius;
    let mut bounds = subpath_bounds(subpaths)?;
    bounds.min_x -= radius;
    bounds.min_y -= radius;
    bounds.max_x += radius;
    bounds.max_y += radius;
    let (origin_x, origin_y, width, height) = coverage_bounds(&bounds)?;
    let segments = stroke_segments(subpaths);
    if segments.is_empty() {
        return None;
    }

    let mut hit_bits = SparseStrokeBits::new(origin_x, origin_y, width, height);
    for (start, end) in segments {
        let dx = end.0 - start.0;
        let dy = end.1 - start.1;
        let length_sq = dx * dx + dy * dy;
        rasterize_segment_bits(&mut hit_bits, start, dx, dy, 0.0, 1.0, radius, |sample| {
            if length_sq <= f32::EPSILON {
                dist_sq(sample, start) <= radius_sq
            } else {
                let t = (((sample.0 - start.0) * dx + (sample.1 - start.1) * dy) / length_sq)
                    .clamp(0.0, 1.0);
                dist_sq(sample, (start.0 + t * dx, start.1 + t * dy)) <= radius_sq
            }
        });
    }

    Some(hit_bits.into_coverage_mask())
}

#[derive(Debug, Clone, Copy)]
struct StyledStrokeSegment {
    start: (f32, f32),
    end: (f32, f32),
    start_cap: bool,
    end_cap: bool,
}

fn normalized_dash(style: &StrokeStyle) -> Vec<f32> {
    let mut dash: Vec<f32> = style
        .dash
        .iter()
        .copied()
        .filter(|value| value.is_finite() && *value > f32::EPSILON)
        .collect();
    if dash.len() % 2 == 1 {
        dash.extend_from_within(..);
    }
    dash
}

type StyledStrokeJoin = ((f32, f32), (f32, f32), (f32, f32));

fn styled_stroke_geometry(
    subpaths: &[FlattenedSubpath],
    style: &StrokeStyle,
) -> (Vec<StyledStrokeSegment>, Vec<StyledStrokeJoin>) {
    let dash = normalized_dash(style);
    let dash_total: f32 = dash.iter().sum();
    if !dash.is_empty() && (!dash_total.is_finite() || dash_total <= f32::EPSILON) {
        return (Vec::new(), Vec::new());
    }
    let mut result: Vec<StyledStrokeSegment> = Vec::new();
    let mut joins = Vec::new();
    for subpath in subpaths {
        let subpath_start = result.len();
        let mut dash_index = 0usize;
        let mut dash_remaining = f32::INFINITY;
        if !dash.is_empty() {
            let mut offset = style.dash_offset.rem_euclid(dash_total);
            while offset >= dash[dash_index] {
                offset -= dash[dash_index];
                dash_index = (dash_index + 1) % dash.len();
            }
            dash_remaining = dash[dash_index] - offset;
        }
        let mut continuing_segment: Option<usize> = None;

        for points in subpath.points.windows(2) {
            let start = points[0];
            let end = points[1];
            let dx = end.0 - start.0;
            let dy = end.1 - start.1;
            let length = dx.hypot(dy);
            if !length.is_finite() || length <= f32::EPSILON {
                continue;
            }
            let mut position = 0.0;
            while position < length {
                let take = dash_remaining.min(length - position);
                if dash_index & 1 == 0 && take > f32::EPSILON {
                    let from = position / length;
                    let to = (position + take) / length;
                    let segment_start = if position == 0.0 {
                        start
                    } else {
                        (start.0 + dx * from, start.1 + dy * from)
                    };
                    let segment_end = if take >= length - position {
                        end
                    } else {
                        (start.0 + dx * to, start.1 + dy * to)
                    };
                    let connected =
                        continuing_segment.filter(|&index| result[index].end == segment_start);
                    if let Some(index) = connected {
                        result[index].end_cap = false;
                    }
                    result.push(StyledStrokeSegment {
                        start: segment_start,
                        end: segment_end,
                        start_cap: connected.is_none(),
                        end_cap: true,
                    });
                    continuing_segment = Some(result.len() - 1);
                }
                position += take;
                dash_remaining -= take;
                if dash_remaining <= f32::EPSILON {
                    dash_index = (dash_index + 1) % dash.len();
                    dash_remaining = dash[dash_index];
                    continuing_segment = None;
                }
            }
        }

        let segments = &mut result[subpath_start..];
        if segments.len() >= 2 {
            let last = segments.len() - 1;
            let closes = subpath.closed
                && segments[0].start == subpath.points[0]
                && segments[last].end == subpath.points[0];
            if closes {
                segments[0].start_cap = false;
                segments[last].end_cap = false;
                joins.push((segments[last].start, segments[0].start, segments[0].end));
            }
            for pair in segments.windows(2) {
                if !pair[0].end_cap && !pair[1].start_cap && pair[0].end == pair[1].start {
                    joins.push((pair[0].start, pair[0].end, pair[1].end));
                }
            }
        }
    }
    (result, joins)
}

fn styled_segment_covers(
    point: (f32, f32),
    segment: StyledStrokeSegment,
    radius: f32,
    cap: StrokeCap,
) -> bool {
    let dx = segment.end.0 - segment.start.0;
    let dy = segment.end.1 - segment.start.1;
    let length_sq = dx * dx + dy * dy;
    if length_sq <= f32::EPSILON {
        return false;
    }
    let length = length_sq.sqrt();
    let t = ((point.0 - segment.start.0) * dx + (point.1 - segment.start.1) * dy) / length_sq;
    let extension = radius / length;
    let min_t = if segment.start_cap && cap == StrokeCap::Square {
        -extension
    } else {
        0.0
    };
    let max_t = if segment.end_cap && cap == StrokeCap::Square {
        1.0 + extension
    } else {
        1.0
    };
    if t < min_t {
        return segment.start_cap
            && cap == StrokeCap::Round
            && (point.0 - segment.start.0).hypot(point.1 - segment.start.1) <= radius;
    }
    if t > max_t {
        return segment.end_cap
            && cap == StrokeCap::Round
            && (point.0 - segment.end.0).hypot(point.1 - segment.end.1) <= radius;
    }
    let projected = (segment.start.0 + t * dx, segment.start.1 + t * dy);
    (point.0 - projected.0).hypot(point.1 - projected.1) <= radius
}

fn triangle_contains(point: (f32, f32), a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> bool {
    fn cross(a: (f32, f32), b: (f32, f32), point: (f32, f32)) -> f32 {
        (b.0 - a.0) * (point.1 - a.1) - (b.1 - a.1) * (point.0 - a.0)
    }
    let ab = cross(a, b, point);
    let bc = cross(b, c, point);
    let ca = cross(c, a, point);
    (ab >= -f32::EPSILON && bc >= -f32::EPSILON && ca >= -f32::EPSILON)
        || (ab <= f32::EPSILON && bc <= f32::EPSILON && ca <= f32::EPSILON)
}

fn join_covers(
    point: (f32, f32),
    previous: (f32, f32),
    vertex: (f32, f32),
    next: (f32, f32),
    radius: f32,
    style: &StrokeStyle,
) -> bool {
    if style.join == StrokeJoin::Round {
        return (point.0 - vertex.0).hypot(point.1 - vertex.1) <= radius;
    }
    let incoming_length = (vertex.0 - previous.0).hypot(vertex.1 - previous.1);
    let outgoing_length = (next.0 - vertex.0).hypot(next.1 - vertex.1);
    if incoming_length <= f32::EPSILON || outgoing_length <= f32::EPSILON {
        return false;
    }
    let incoming = (
        (vertex.0 - previous.0) / incoming_length,
        (vertex.1 - previous.1) / incoming_length,
    );
    let outgoing = (
        (next.0 - vertex.0) / outgoing_length,
        (next.1 - vertex.1) / outgoing_length,
    );
    let turn = incoming.0 * outgoing.1 - incoming.1 * outgoing.0;
    if turn.abs() <= 1.0e-5 {
        return false;
    }
    let side = if turn > 0.0 { -1.0 } else { 1.0 };
    let normal_in = (-incoming.1 * side, incoming.0 * side);
    let normal_out = (-outgoing.1 * side, outgoing.0 * side);
    let offset_in = (
        vertex.0 + normal_in.0 * radius,
        vertex.1 + normal_in.1 * radius,
    );
    let offset_out = (
        vertex.0 + normal_out.0 * radius,
        vertex.1 + normal_out.1 * radius,
    );
    if style.join == StrokeJoin::Bevel {
        return triangle_contains(point, vertex, offset_in, offset_out);
    }
    let sum = (normal_in.0 + normal_out.0, normal_in.1 + normal_out.1);
    let sum_length = sum.0.hypot(sum.1);
    if sum_length <= f32::EPSILON {
        return triangle_contains(point, vertex, offset_in, offset_out);
    }
    let miter_direction = (sum.0 / sum_length, sum.1 / sum_length);
    let denominator = miter_direction.0 * normal_in.0 + miter_direction.1 * normal_in.1;
    if denominator.abs() <= f32::EPSILON {
        return triangle_contains(point, vertex, offset_in, offset_out);
    }
    let miter_length = (radius / denominator.abs()).abs();
    if miter_length > radius * style.miter_limit.max(1.0) {
        return triangle_contains(point, vertex, offset_in, offset_out);
    }
    let miter = (
        vertex.0 + miter_direction.0 * miter_length,
        vertex.1 + miter_direction.1 * miter_length,
    );
    triangle_contains(point, vertex, offset_in, miter)
        || triangle_contains(point, vertex, miter, offset_out)
}

struct PreparedStrokeSegment {
    start: (f32, f32),
    end: (f32, f32),
    dx: f32,
    dy: f32,
    inv_length_sq: f32,
    min_t: f32,
    max_t: f32,
    radius_sq: f32,
    start_cap: bool,
    end_cap: bool,
    cap: StrokeCap,
}

impl PreparedStrokeSegment {
    fn new(segment: StyledStrokeSegment, radius: f32, cap: StrokeCap) -> Option<Self> {
        let dx = segment.end.0 - segment.start.0;
        let dy = segment.end.1 - segment.start.1;
        let length_sq = dx * dx + dy * dy;
        if length_sq <= f32::EPSILON {
            return None;
        }
        let extension = radius / length_sq.sqrt();
        let min_t = if segment.start_cap && cap == StrokeCap::Square {
            -extension
        } else {
            0.0
        };
        let max_t = if segment.end_cap && cap == StrokeCap::Square {
            1.0 + extension
        } else {
            1.0
        };
        Some(Self {
            start: segment.start,
            end: segment.end,
            dx,
            dy,
            inv_length_sq: 1.0 / length_sq,
            min_t,
            max_t,
            radius_sq: radius * radius,
            start_cap: segment.start_cap,
            end_cap: segment.end_cap,
            cap,
        })
    }

    #[inline]
    fn covers(&self, point: (f32, f32)) -> bool {
        let t = ((point.0 - self.start.0) * self.dx + (point.1 - self.start.1) * self.dy)
            * self.inv_length_sq;
        if t < self.min_t {
            return self.start_cap
                && self.cap == StrokeCap::Round
                && dist_sq(point, self.start) <= self.radius_sq;
        }
        if t > self.max_t {
            return self.end_cap
                && self.cap == StrokeCap::Round
                && dist_sq(point, self.end) <= self.radius_sq;
        }
        let projected = (self.start.0 + t * self.dx, self.start.1 + t * self.dy);
        dist_sq(point, projected) <= self.radius_sq
    }
}

enum PreparedStrokeJoin {
    Round {
        vertex: (f32, f32),
        radius_sq: f32,
        bounds: GlyphBounds,
    },
    OneTriangle {
        a: (f32, f32),
        b: (f32, f32),
        c: (f32, f32),
        bounds: GlyphBounds,
    },
    TwoTriangles {
        a: (f32, f32),
        b: (f32, f32),
        c: (f32, f32),
        d: (f32, f32),
        e: (f32, f32),
        f: (f32, f32),
        bounds: GlyphBounds,
    },
}

fn points_bounds(points: &[(f32, f32)]) -> GlyphBounds {
    let mut bounds = GlyphBounds {
        min_x: f32::INFINITY,
        min_y: f32::INFINITY,
        max_x: f32::NEG_INFINITY,
        max_y: f32::NEG_INFINITY,
    };
    for &(x, y) in points {
        bounds.min_x = bounds.min_x.min(x);
        bounds.min_y = bounds.min_y.min(y);
        bounds.max_x = bounds.max_x.max(x);
        bounds.max_y = bounds.max_y.max(y);
    }
    bounds.min_x -= 1.0;
    bounds.min_y -= 1.0;
    bounds.max_x += 1.0;
    bounds.max_y += 1.0;
    bounds
}

impl PreparedStrokeJoin {
    fn new(
        previous: (f32, f32),
        vertex: (f32, f32),
        next: (f32, f32),
        radius: f32,
        style: &StrokeStyle,
    ) -> Option<Self> {
        if style.join == StrokeJoin::Round {
            return Some(Self::Round {
                vertex,
                radius_sq: radius * radius,
                bounds: GlyphBounds {
                    min_x: vertex.0 - radius - 1.0,
                    min_y: vertex.1 - radius - 1.0,
                    max_x: vertex.0 + radius + 1.0,
                    max_y: vertex.1 + radius + 1.0,
                },
            });
        }
        let incoming_length = (vertex.0 - previous.0).hypot(vertex.1 - previous.1);
        let outgoing_length = (next.0 - vertex.0).hypot(next.1 - vertex.1);
        if incoming_length <= f32::EPSILON || outgoing_length <= f32::EPSILON {
            return None;
        }
        let incoming = (
            (vertex.0 - previous.0) / incoming_length,
            (vertex.1 - previous.1) / incoming_length,
        );
        let outgoing = (
            (next.0 - vertex.0) / outgoing_length,
            (next.1 - vertex.1) / outgoing_length,
        );
        let turn = incoming.0 * outgoing.1 - incoming.1 * outgoing.0;
        if turn.abs() <= 1.0e-5 {
            return None;
        }
        let side = if turn > 0.0 { -1.0 } else { 1.0 };
        let normal_in = (-incoming.1 * side, incoming.0 * side);
        let normal_out = (-outgoing.1 * side, outgoing.0 * side);
        let offset_in = (
            vertex.0 + normal_in.0 * radius,
            vertex.1 + normal_in.1 * radius,
        );
        let offset_out = (
            vertex.0 + normal_out.0 * radius,
            vertex.1 + normal_out.1 * radius,
        );
        if style.join == StrokeJoin::Bevel {
            return Some(Self::OneTriangle {
                a: vertex,
                b: offset_in,
                c: offset_out,
                bounds: points_bounds(&[vertex, offset_in, offset_out]),
            });
        }
        let sum = (normal_in.0 + normal_out.0, normal_in.1 + normal_out.1);
        let sum_length = sum.0.hypot(sum.1);
        if sum_length <= f32::EPSILON {
            return Some(Self::OneTriangle {
                a: vertex,
                b: offset_in,
                c: offset_out,
                bounds: points_bounds(&[vertex, offset_in, offset_out]),
            });
        }
        let miter_direction = (sum.0 / sum_length, sum.1 / sum_length);
        let denominator = miter_direction.0 * normal_in.0 + miter_direction.1 * normal_in.1;
        if denominator.abs() <= f32::EPSILON {
            return Some(Self::OneTriangle {
                a: vertex,
                b: offset_in,
                c: offset_out,
                bounds: points_bounds(&[vertex, offset_in, offset_out]),
            });
        }
        let miter_length = (radius / denominator.abs()).abs();
        if miter_length > radius * style.miter_limit.max(1.0) {
            return Some(Self::OneTriangle {
                a: vertex,
                b: offset_in,
                c: offset_out,
                bounds: points_bounds(&[vertex, offset_in, offset_out]),
            });
        }
        let miter = (
            vertex.0 + miter_direction.0 * miter_length,
            vertex.1 + miter_direction.1 * miter_length,
        );
        Some(Self::TwoTriangles {
            a: vertex,
            b: offset_in,
            c: miter,
            d: vertex,
            e: miter,
            f: offset_out,
            bounds: points_bounds(&[vertex, offset_in, miter, offset_out]),
        })
    }

    #[inline]
    fn bounds(&self) -> &GlyphBounds {
        match self {
            Self::Round { bounds, .. }
            | Self::OneTriangle { bounds, .. }
            | Self::TwoTriangles { bounds, .. } => bounds,
        }
    }

    #[inline]
    fn covers(&self, point: (f32, f32)) -> bool {
        match *self {
            Self::Round {
                vertex, radius_sq, ..
            } => dist_sq(point, vertex) <= radius_sq,
            Self::OneTriangle { a, b, c, .. } => triangle_contains(point, a, b, c),
            Self::TwoTriangles {
                a, b, c, d, e, f, ..
            } => triangle_contains(point, a, b, c) || triangle_contains(point, d, e, f),
        }
    }
}

fn rasterize_styled_stroke_bits(
    subpaths: &[FlattenedSubpath],
    style: &StrokeStyle,
    target_size: Option<(u32, u32)>,
) -> Option<SparseStrokeBits> {
    const { assert!(GLYPH_AA_SUBPIXEL_ROW_COUNT == 32) };
    if !style.width.is_finite() || style.width <= 0.0 {
        return None;
    }
    let radius = style.width * 0.5;
    let mut bounds = subpath_bounds(subpaths)?;
    let miter_limit = if style.miter_limit.is_finite() {
        style.miter_limit.clamp(1.0, 1_000.0)
    } else {
        1.0
    };
    let expansion = radius * miter_limit;
    bounds.min_x -= expansion;
    bounds.min_y -= expansion;
    bounds.max_x += expansion;
    bounds.max_y += expansion;
    let (origin_x, origin_y, width, height) = coverage_bounds_for_target(&bounds, target_size)?;
    let (segments, joins) = styled_stroke_geometry(subpaths, style);
    if segments.is_empty() {
        return None;
    }

    let mut hit_bits = SparseStrokeBits::new(origin_x, origin_y, width, height);
    for segment in segments {
        let Some(prepared) = PreparedStrokeSegment::new(segment, radius, style.cap) else {
            continue;
        };
        rasterize_segment_bits(
            &mut hit_bits,
            prepared.start,
            prepared.dx,
            prepared.dy,
            prepared.min_t,
            prepared.max_t,
            radius,
            |sample| prepared.covers(sample),
        );
    }

    for (previous, vertex, next) in joins {
        let Some(join) = PreparedStrokeJoin::new(previous, vertex, next, radius, style) else {
            continue;
        };
        let b = join.bounds();
        let Some((y_start, y_end)) = clamp_local_range(b.min_y, b.max_y, origin_y, height) else {
            continue;
        };
        let Some((x_start, x_end)) = clamp_local_range(b.min_x, b.max_x, origin_x, width) else {
            continue;
        };
        for y in y_start..=y_end {
            let world_y = origin_y as f32 + y as f32;
            let y_usize = y as usize;
            for x in x_start..=x_end {
                let x_usize = x as usize;
                let prev_bits = hit_bits.get_bits(x_usize, y_usize);
                if prev_bits == u32::MAX {
                    continue;
                }
                let mut bits = prev_bits;
                let sample_x = origin_x as f32 + x as f32 + 0.5;
                for subpixel_index in 0..GLYPH_AA_SUBPIXEL_ROW_COUNT {
                    let bit = 1u32 << subpixel_index;
                    if (bits & bit) != 0 {
                        continue;
                    }
                    let sample_y = world_y
                        + (subpixel_index as f32 + 0.5) / GLYPH_AA_SUBPIXEL_ROW_COUNT as f32;
                    if join.covers((sample_x, sample_y)) {
                        bits |= bit;
                    }
                }
                if bits != prev_bits {
                    hit_bits.set_bits(x_usize, y_usize, bits);
                }
            }
        }
    }

    Some(hit_bits)
}

fn rasterize_styled_stroke_coverage(
    subpaths: &[FlattenedSubpath],
    style: &StrokeStyle,
    target_size: Option<(u32, u32)>,
) -> Option<CoverageMask> {
    rasterize_styled_stroke_bits(subpaths, style, target_size)
        .map(SparseStrokeBits::into_coverage_mask)
}

fn coverage_mask_to_surface(mask: CoverageMask, width: u32, height: u32) -> Mask {
    let mut result = Mask::new(width, height);
    for y in 0..mask.height as i32 {
        for x in 0..mask.width as i32 {
            let value = (mask.coverage[y as usize * mask.width as usize + x as usize]
                .clamp(0.0, 1.0)
                * 255.0)
                .round() as u8;
            result.set(
                mask.origin_x.saturating_add(x),
                mask.origin_y.saturating_add(y),
                value,
            );
        }
    }
    result
}

pub fn rasterize_path_mask(
    commands: &[Command],
    width: u32,
    height: u32,
    offset_x: f32,
    offset_y: f32,
    fill_rule: FillRule,
) -> Mask {
    if !offset_x.is_finite() || !offset_y.is_finite() {
        return Mask::new(width, height);
    }
    let subpaths = flatten_commands(commands, offset_x, offset_y);
    let contours = subpaths_to_fill_contours(&subpaths);
    let Some((origin_x, origin_y, mask_w, mask_h, prepared_edges)) =
        prepare_fill_edges(&contours, Some((width, height)))
    else {
        return Mask::new(width, height);
    };

    let mut result = Mask::new(width, height);
    let mut row_coverage = vec![0.0_f32; mask_w as usize];
    let mut scratch = FillRowScratch::default();
    for y in 0..mask_h {
        if !rasterize_fill_row(
            y,
            &prepared_edges,
            fill_rule,
            &mut scratch,
            &mut row_coverage,
        ) {
            continue;
        }
        let dst_y = origin_y.saturating_add(y as i32);
        for (x, &cov) in row_coverage.iter().enumerate() {
            let value = quantize_coverage(cov);
            if value > 0 {
                result.set(origin_x.saturating_add(x as i32), dst_y, value);
            }
        }
    }
    result
}

pub fn rasterize_stroke_mask(
    commands: &[Command],
    width: u32,
    height: u32,
    offset_x: f32,
    offset_y: f32,
    style: &StrokeStyle,
) -> Mask {
    if !offset_x.is_finite() || !offset_y.is_finite() {
        return Mask::new(width, height);
    }
    let subpaths = flatten_commands(commands, offset_x, offset_y);
    let Some(sparse) = rasterize_styled_stroke_bits(&subpaths, style, Some((width, height))) else {
        return Mask::new(width, height);
    };
    let mut result = Mask::new(width, height);
    for &(tx, ty, ref tile_bits) in &sparse.tiles {
        let tile_x = (tx as usize) << STROKE_TILE_SHIFT;
        let tile_y = (ty as usize) << STROKE_TILE_SHIFT;
        let max_ly = (sparse.height as usize - tile_y).min(STROKE_TILE_SIZE);
        let max_lx = (sparse.width as usize - tile_x).min(STROKE_TILE_SIZE);
        for ly in 0..max_ly {
            let dst_y = sparse.origin_y.saturating_add((tile_y + ly) as i32);
            let tile_row = ly << STROKE_TILE_SHIFT;
            for lx in 0..max_lx {
                let bits = tile_bits[tile_row | lx];
                if bits == 0 {
                    continue;
                }
                let value = SUBPIXEL_ALPHA_LUT[bits.count_ones() as usize];
                if value > 0 {
                    result.set(
                        sparse.origin_x.saturating_add((tile_x + lx) as i32),
                        dst_y,
                        value,
                    );
                }
            }
        }
    }
    result
}

#[inline]
fn opaque_solid_rgba(paint: &Paint, options: DrawOptions<'_>) -> Option<([u8; 4], Color)> {
    match paint {
        Paint::Solid(color)
            if color.alpha == 255
                && options.composite_op == CompositeOp::SourceOver
                && options.blend_mode == BlendMode::Normal
                && options.opacity.is_finite()
                && options.opacity >= 1.0
                && options.clip_mask.is_none() =>
        {
            Some(([color.red, color.green, color.blue, 255], *color))
        }
        _ => None,
    }
}

pub fn fill_path(
    screen: &mut dyn Screen,
    commands: &[Command],
    paint: &Paint,
    fill_rule: FillRule,
    offset_x: f32,
    offset_y: f32,
    options: DrawOptions<'_>,
) {
    if !offset_x.is_finite() || !offset_y.is_finite() {
        return;
    }
    let screen_w = screen.width();
    let screen_h = screen.height();
    if screen_w == 0 || screen_h == 0 {
        return;
    }
    let subpaths = flatten_commands(commands, offset_x, offset_y);
    let contours = subpaths_to_fill_contours(&subpaths);
    let Some((origin_x, origin_y, mask_w, mask_h, prepared_edges)) =
        prepare_fill_edges(&contours, Some((screen_w, screen_h)))
    else {
        return;
    };

    let paint_bounds = subpath_bounds(&subpaths)
        .map(|bounds| {
            PaintBounds::new(
                bounds.min_x,
                bounds.min_y,
                (bounds.max_x - bounds.min_x).max(0.0),
                (bounds.max_y - bounds.min_y).max(0.0),
            )
        })
        .unwrap_or_else(|| PaintBounds::new(0.0, 0.0, 0.0, 0.0));
    let prepared = paint.prepare(paint_bounds);
    let opaque_solid = opaque_solid_rgba(paint, options);
    let mut row_coverage = vec![0.0_f32; mask_w as usize];
    let mut scratch = FillRowScratch::default();

    for y in 0..mask_h {
        let screen_y = origin_y.saturating_add(y as i32);
        if screen_y < 0 || screen_y >= screen_h as i32 {
            continue;
        }
        if let Some((rgba, paint_color)) = opaque_solid {
            let row_top = y as f32;
            let row_bottom = (y + 1) as f32;
            scratch.active_edges.clear();
            for &edge in &prepared_edges {
                if edge.y_min < row_bottom && edge.y_max > row_top {
                    scratch.active_edges.push(edge);
                }
            }
            if scratch.active_edges.is_empty() {
                continue;
            }
            let all_vertical_full_row = scratch
                .active_edges
                .iter()
                .all(|edge| edge.is_vertical && edge.y_min <= row_top && edge.y_max >= row_bottom);
            if all_vertical_full_row {
                fill_uniform_row_opaque_solid(
                    fill_rule,
                    &mut scratch,
                    screen,
                    screen_y,
                    origin_x,
                    mask_w,
                    rgba,
                    paint_color,
                    options,
                );
                continue;
            }
            row_coverage.fill(0.0);
            let row_weight = 1.0 / GLYPH_AA_SUBPIXEL_ROW_COUNT as f32;
            for subpixel_index in 0..GLYPH_AA_SUBPIXEL_ROW_COUNT {
                let scan_y =
                    row_top + (subpixel_index as f32 + 0.5) / GLYPH_AA_SUBPIXEL_ROW_COUNT as f32;
                scratch.intersections.clear();
                for edge in &scratch.active_edges {
                    if scan_y < edge.y_min || scan_y >= edge.y_max {
                        continue;
                    }
                    let x = if edge.is_vertical {
                        edge.x0
                    } else {
                        edge.x0 + edge.dx * ((scan_y - edge.y0) * edge.inv_dy)
                    };
                    scratch.intersections.push((x, edge.direction));
                }
                accumulate_scanline_intersections(
                    &mut row_coverage,
                    fill_rule,
                    row_weight,
                    &mut scratch.intersections,
                    &mut scratch.grouped,
                );
            }
            let row_base = screen_y as usize * screen_w as usize;
            let mut x = 0usize;
            while x < row_coverage.len() {
                let quantized = quantize_coverage(row_coverage[x]);
                if quantized == 0 {
                    x += 1;
                    continue;
                }
                if quantized == 255 {
                    let run_start = x;
                    x += 1;
                    while x < row_coverage.len() && quantize_coverage(row_coverage[x]) == 255 {
                        x += 1;
                    }
                    let sx_start = origin_x
                        .saturating_add(run_start as i32)
                        .clamp(0, screen_w as i32) as usize;
                    let sx_end =
                        origin_x.saturating_add(x as i32).clamp(0, screen_w as i32) as usize;
                    if sx_start < sx_end {
                        let buf = screen.buffer_mut();
                        let byte_start = (row_base + sx_start) * 4;
                        let byte_end = (row_base + sx_end) * 4;
                        for px in buf[byte_start..byte_end].chunks_exact_mut(4) {
                            px.copy_from_slice(&rgba);
                        }
                    }
                    continue;
                }
                let screen_x = origin_x.saturating_add(x as i32);
                if screen_x >= 0 && screen_x < screen_w as i32 {
                    blend_pixel(
                        screen,
                        screen_x,
                        screen_y,
                        paint_color,
                        quantized as f32 / 255.0,
                        options,
                    );
                }
                x += 1;
            }
            continue;
        }

        if !rasterize_fill_row(
            y,
            &prepared_edges,
            fill_rule,
            &mut scratch,
            &mut row_coverage,
        ) {
            continue;
        }
        for (x, &cov) in row_coverage.iter().enumerate() {
            let quantized = quantize_coverage(cov);
            if quantized == 0 {
                continue;
            }
            let screen_x = origin_x.saturating_add(x as i32);
            if screen_x < 0 || screen_x >= screen_w as i32 {
                continue;
            }
            blend_pixel(
                screen,
                screen_x,
                screen_y,
                prepared.sample(screen_x as f32 + 0.5, screen_y as f32 + 0.5),
                quantized as f32 / 255.0,
                options,
            );
        }
    }
}

pub fn stroke_path(
    screen: &mut dyn Screen,
    commands: &[Command],
    paint: &Paint,
    style: &StrokeStyle,
    offset_x: f32,
    offset_y: f32,
    options: DrawOptions<'_>,
) {
    if !offset_x.is_finite() || !offset_y.is_finite() {
        return;
    }
    let screen_w = screen.width();
    let screen_h = screen.height();
    if screen_w == 0 || screen_h == 0 {
        return;
    }
    let subpaths = flatten_commands(commands, offset_x, offset_y);
    let Some(sparse) = rasterize_styled_stroke_bits(&subpaths, style, Some((screen_w, screen_h)))
    else {
        return;
    };
    let miter_limit = if style.miter_limit.is_finite() {
        style.miter_limit.clamp(1.0, 1_000.0)
    } else {
        1.0
    };
    let expansion = (style.width.max(0.0) * 0.5 * miter_limit).max(0.0);
    let paint_bounds = subpath_bounds(&subpaths)
        .map(|bounds| {
            PaintBounds::new(
                bounds.min_x - expansion,
                bounds.min_y - expansion,
                (bounds.max_x - bounds.min_x + expansion * 2.0).max(0.0),
                (bounds.max_y - bounds.min_y + expansion * 2.0).max(0.0),
            )
        })
        .unwrap_or_else(|| PaintBounds::new(0.0, 0.0, 0.0, 0.0));
    let prepared = paint.prepare(paint_bounds);
    let opaque_solid = opaque_solid_rgba(paint, options).map(|(rgba, _)| rgba);

    for &(tx, ty, ref tile_bits) in &sparse.tiles {
        let tile_x = (tx as usize) << STROKE_TILE_SHIFT;
        let tile_y = (ty as usize) << STROKE_TILE_SHIFT;
        let max_ly = (sparse.height as usize - tile_y).min(STROKE_TILE_SIZE);
        let max_lx = (sparse.width as usize - tile_x).min(STROKE_TILE_SIZE);
        for ly in 0..max_ly {
            let screen_y = sparse.origin_y.saturating_add((tile_y + ly) as i32);
            if screen_y < 0 || screen_y >= screen_h as i32 {
                continue;
            }
            let row_base = screen_y as usize * screen_w as usize;
            let tile_row = ly << STROKE_TILE_SHIFT;
            for lx in 0..max_lx {
                let bits = tile_bits[tile_row | lx];
                if bits == 0 {
                    continue;
                }
                let quantized = SUBPIXEL_ALPHA_LUT[bits.count_ones() as usize];
                if quantized == 0 {
                    continue;
                }
                let screen_x = sparse.origin_x.saturating_add((tile_x + lx) as i32);
                if screen_x < 0 || screen_x >= screen_w as i32 {
                    continue;
                }
                if quantized == 255 {
                    if let Some(rgba) = opaque_solid {
                        let pos = (row_base + screen_x as usize) * 4;
                        screen.buffer_mut()[pos..pos + 4].copy_from_slice(&rgba);
                        continue;
                    }
                }
                blend_pixel(
                    screen,
                    screen_x,
                    screen_y,
                    prepared.sample(screen_x as f32 + 0.5, screen_y as f32 + 0.5),
                    quantized as f32 / 255.0,
                    options,
                );
            }
        }
    }
}

fn paint_coverage_mask(
    screen: &mut dyn Screen,
    mask: CoverageMask,
    paint: &GlyphPaint,
    default_color: u32,
) {
    if screen.width() == 0 || screen.height() == 0 {
        return;
    }

    let prepared = paint
        .to_paint(default_color)
        .prepare(crate::paint::PaintBounds::new(
            mask.origin_x as f32,
            mask.origin_y as f32,
            mask.width as f32,
            mask.height as f32,
        ));
    for y in 0..mask.height as i32 {
        let row_offset = y as usize * mask.width as usize;
        for x in 0..mask.width as i32 {
            let pixel_coverage = mask.coverage[row_offset + x as usize];
            if pixel_coverage <= 0.0 {
                continue;
            }
            let paint_x = mask.origin_x as f32 + x as f32 + 0.5;
            let paint_y = mask.origin_y as f32 + y as f32 + 0.5;
            let color = prepared.sample(paint_x, paint_y).to_argb_u32();
            blend_coverage_pixel(
                screen,
                mask.origin_x + x,
                mask.origin_y + y,
                color,
                pixel_coverage,
            );
        }
    }
}

fn mask_coverage_at(mask: &CoverageMask, x: i32, y: i32) -> f32 {
    if x < mask.origin_x
        || y < mask.origin_y
        || x >= mask.origin_x + mask.width as i32
        || y >= mask.origin_y + mask.height as i32
    {
        return 0.0;
    }

    let local_x = (x - mask.origin_x) as usize;
    let local_y = (y - mask.origin_y) as usize;
    mask.coverage[local_y * mask.width as usize + local_x]
}

fn apply_clip_mask(mask: &mut CoverageMask, clip_mask: &CoverageMask) {
    for y in 0..mask.height as i32 {
        let row_offset = y as usize * mask.width as usize;
        let abs_y = mask.origin_y + y;
        for x in 0..mask.width as i32 {
            let abs_x = mask.origin_x + x;
            let clip_coverage = mask_coverage_at(clip_mask, abs_x, abs_y);
            let index = row_offset + x as usize;
            mask.coverage[index] *= clip_coverage;
        }
    }
}

fn clip_mask_from_commands(
    commands: &[Command],
    offset_x: f32,
    offset_y: f32,
) -> Option<CoverageMask> {
    if commands.is_empty() {
        return None;
    }

    let subpaths = flatten_commands(commands, offset_x, offset_y);
    let contours = subpaths_to_fill_contours(&subpaths);
    rasterize_fill_coverage(&contours, FillRule::NonZero, None)
}

fn decode_raster(source: &RasterGlyphSource) -> Result<Layer, Error> {
    match source {
        RasterGlyphSource::Encoded(data) => {
            image::decode_image_layer("_glyph_raster_".to_string(), data, 0)
        }
        RasterGlyphSource::Rgba {
            width,
            height,
            data,
        } => {
            let expected = (*width as usize)
                .checked_mul(*height as usize)
                .and_then(|pixels| pixels.checked_mul(4))
                .ok_or_else(|| paint_error("rgba glyph buffer size overflow"))?;

            if data.len() != expected {
                return Err(paint_error("rgba glyph buffer size mismatch"));
            }

            Ok(Layer::new_in(
                "_glyph_raster_".to_string(),
                data.clone(),
                *width,
                *height,
            ))
        }
    }
}

fn scaled_size(
    source_width: u32,
    source_height: u32,
    width: Option<u32>,
    height: Option<u32>,
) -> (u32, u32) {
    match (width, height) {
        (Some(width), Some(height)) => (width.max(1), height.max(1)),
        (Some(width), None) => {
            let height =
                ((source_height as f32 * width as f32) / source_width as f32).round() as u32;
            (width.max(1), height.max(1))
        }
        (None, Some(height)) => {
            let width =
                ((source_width as f32 * height as f32) / source_height as f32).round() as u32;
            (width.max(1), height.max(1))
        }
        (None, None) => (source_width.max(1), source_height.max(1)),
    }
}

fn scale_raster(
    source: &Layer,
    width: u32,
    height: u32,
    _interpolation: InterpolationAlgorithm,
) -> Layer {
    if source.width() == width && source.height() == height {
        return Layer::new_in(
            "_glyph_raster_scaled_".to_string(),
            source.buffer().to_vec(),
            source.width(),
            source.height(),
        );
    }

    let mut target = Layer::tmp(width, height);
    scale_raster_premultiplied_bilinear(source, &mut target);
    target
}

fn raster_interpolation(_layer: &RasterGlyphLayer) -> InterpolationAlgorithm {
    InterpolationAlgorithm::Bilinear
}

fn scale_raster_premultiplied_bilinear(source: &Layer, target: &mut Layer) {
    let src_width = source.width() as usize;
    let src_height = source.height() as usize;
    let dst_width = target.width() as usize;
    let dst_height = target.height() as usize;
    if src_width == 0 || src_height == 0 || dst_width == 0 || dst_height == 0 {
        return;
    }

    let src_buffer = source.buffer();
    let dst_buffer = target.buffer_mut();
    let scale_x = src_width as f32 / dst_width as f32;
    let scale_y = src_height as f32 / dst_height as f32;

    for y in 0..dst_height {
        let sy = ((y as f32 + 0.5) * scale_y - 0.5).clamp(0.0, (src_height - 1) as f32);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(src_height - 1);
        let dy = sy - y0 as f32;

        for x in 0..dst_width {
            let sx = ((x as f32 + 0.5) * scale_x - 0.5).clamp(0.0, (src_width - 1) as f32);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(src_width - 1);
            let dx = sx - x0 as f32;

            let samples = [
                (x0, y0, (1.0 - dx) * (1.0 - dy)),
                (x1, y0, dx * (1.0 - dy)),
                (x0, y1, (1.0 - dx) * dy),
                (x1, y1, dx * dy),
            ];
            let mut premultiplied = [0.0f32; 3];
            let mut alpha = 0.0f32;

            for (sample_x, sample_y, weight) in samples {
                let src_offset = (sample_y * src_width + sample_x) * 4;
                let sample_alpha = src_buffer[src_offset + 3] as f32 * weight;
                premultiplied[0] += src_buffer[src_offset] as f32 * sample_alpha;
                premultiplied[1] += src_buffer[src_offset + 1] as f32 * sample_alpha;
                premultiplied[2] += src_buffer[src_offset + 2] as f32 * sample_alpha;
                alpha += sample_alpha;
            }

            let dst_offset = (y * dst_width + x) * 4;
            if alpha <= f32::EPSILON {
                dst_buffer[dst_offset] = 0;
                dst_buffer[dst_offset + 1] = 0;
                dst_buffer[dst_offset + 2] = 0;
                dst_buffer[dst_offset + 3] = 0;
                continue;
            }

            dst_buffer[dst_offset] = (premultiplied[0] / alpha).round().clamp(0.0, 255.0) as u8;
            dst_buffer[dst_offset + 1] = (premultiplied[1] / alpha).round().clamp(0.0, 255.0) as u8;
            dst_buffer[dst_offset + 2] = (premultiplied[2] / alpha).round().clamp(0.0, 255.0) as u8;
            dst_buffer[dst_offset + 3] = alpha.round().clamp(0.0, 255.0) as u8;
        }
    }
}

fn draw_path_layer(
    screen: &mut dyn Screen,
    layer: &PathGlyphLayer,
    origin_x: f32,
    origin_y: f32,
    default_color: u32,
) {
    let clip_mask = clip_mask_from_commands(
        &layer.clip_commands,
        origin_x + layer.offset_x,
        origin_y + layer.offset_y,
    );
    let subpaths = flatten_commands(
        &layer.commands,
        origin_x + layer.offset_x,
        origin_y + layer.offset_y,
    );
    match layer.paint_mode {
        PathPaintMode::Fill => {
            let contours = subpaths_to_fill_contours(&subpaths);
            if let Some(mut mask) = rasterize_fill_coverage(&contours, layer.fill_rule, None) {
                if let Some(clip_mask) = &clip_mask {
                    apply_clip_mask(&mut mask, clip_mask);
                }
                paint_coverage_mask(screen, mask, &layer.paint, default_color);
            }
        }
        PathPaintMode::Stroke => {
            if let Some(mut mask) = rasterize_stroke_coverage(&subpaths, layer.stroke_width) {
                if let Some(clip_mask) = &clip_mask {
                    apply_clip_mask(&mut mask, clip_mask);
                }
                paint_coverage_mask(screen, mask, &layer.paint, default_color);
            }
        }
    }
}

fn draw_raster_layer(
    screen: &mut dyn Screen,
    layer: &RasterGlyphLayer,
    origin_x: f32,
    origin_y: f32,
) -> Result<(), Error> {
    let source = decode_raster(&layer.source)?;
    let (target_width, target_height) =
        scaled_size(source.width(), source.height(), layer.width, layer.height);
    let raster = scale_raster(
        &source,
        target_width,
        target_height,
        raster_interpolation(layer),
    );

    draw_over_screen_with_alpha(
        &raster,
        screen,
        (origin_x + layer.offset_x).round() as i32,
        (origin_y + layer.offset_y).round() as i32,
    );
    Ok(())
}

/// Explicit SVG viewport-unit to positioned-run pixel transform, including the
/// glyph origin and SVG layer offsets exactly once. Never inferred from glyph
/// advance/ascender bounds or from untrusted data attributes inside the SVG.
#[cfg(feature = "svg-font")]
#[derive(Debug, Clone, Copy)]
pub struct SvgRenderTransform {
    pub viewport_units_to_pixels: [f32; 6],
}

#[cfg(feature = "svg-font")]
pub(crate) fn prepare_svg_glyph(
    glyph: &PositionedGlyph,
    transform: Option<SvgRenderTransform>,
) -> Result<Option<Vec<crate::svg_render::SvgPreparedNode>>, Error> {
    let svg: Vec<_> = glyph
        .glyph
        .layers
        .iter()
        .filter_map(|l| {
            if let GlyphLayer::Svg(svg) = l {
                Some(svg)
            } else {
                None
            }
        })
        .collect();
    if svg.is_empty() {
        return Ok(None);
    }
    let transform = transform.ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "raw SVG requires an explicit viewport-unit to pixel transform",
        )
    })?;
    if svg.len() != 1
        || glyph
            .glyph
            .layers
            .iter()
            .any(|l| matches!(l, GlyphLayer::Raster(_)))
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "ambiguous mixed SVG glyph representation",
        )
        .into());
    }
    let matrix = transform.viewport_units_to_pixels;
    Ok(Some(crate::svg_render::parse_document(
        &svg[0].document,
        matrix,
    )?))
}

/// Render a standalone SVG with an explicit viewport-unit to pixel transform.
/// SVG viewBox/width/height are resolved first, then this transform, then origin.
#[cfg(feature = "svg-font")]
pub fn draw_svg_document(
    screen: &mut dyn Screen,
    document: &str,
    transform: SvgRenderTransform,
    origin_x: f32,
    origin_y: f32,
    default_color: u32,
) -> Result<(), Error> {
    let layers = crate::svg_render::parse_document(document, transform.viewport_units_to_pixels)?;
    let mut scratch = svg_group_scratch(screen, std::iter::once(layers.as_slice()))?;
    draw_svg_nodes(
        screen,
        &layers,
        origin_x,
        origin_y,
        default_color,
        &mut scratch,
    );
    Ok(())
}

/// Draw a run with caller-provided SVG placement, one entry per positioned glyph.
/// A raw SVG replaces its approximate Path layers. All SVGs are validated before
/// drawing. Existing glyph bounds are not reinterpreted as SVG viewport metadata.
#[cfg(feature = "svg-font")]
pub fn draw_glyphs_with_svg_transforms(
    screen: &mut dyn Screen,
    glyphs: &GlyphRun,
    transforms: &[Option<SvgRenderTransform>],
    offset_x: f32,
    offset_y: f32,
    default_color: u32,
) -> Result<(), Error> {
    if transforms.len() != glyphs.glyphs.len() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "one SVG transform entry is required per glyph",
        )
        .into());
    }
    let prepared = glyphs
        .glyphs
        .iter()
        .zip(transforms)
        .map(|(g, t)| prepare_svg_glyph(g, *t))
        .collect::<Result<Vec<_>, _>>()?;
    // Preflight all documents and allocate the maximum reusable group stack
    // before an earlier glyph can change pixels.
    let mut scratch = svg_group_scratch(screen, prepared.iter().filter_map(|p| p.as_deref()))?;
    for (index, glyph) in glyphs.glyphs.iter().enumerate() {
        if let Some(layers) = &prepared[index] {
            draw_svg_nodes(
                screen,
                layers,
                offset_x,
                offset_y,
                default_color,
                &mut scratch,
            );
        } else {
            draw_prepared_glyph(screen, glyph, offset_x, offset_y, default_color)?;
        }
    }
    Ok(())
}

#[cfg(feature = "svg-font")]
fn svg_group_stats(nodes: &[crate::svg_render::SvgPreparedNode]) -> (usize, usize) {
    let mut depth = 0;
    let mut groups = 0;
    for node in nodes {
        if let crate::svg_render::SvgPreparedNode::Group { children, .. } = node {
            let (child_depth, child_groups) = svg_group_stats(children);
            depth = depth.max(child_depth + 1);
            groups += child_groups + 1;
        }
    }
    (depth, groups)
}

#[cfg(feature = "svg-font")]
fn svg_group_scratch<'a>(
    screen: &dyn Screen,
    documents: impl IntoIterator<Item = &'a [crate::svg_render::SvgPreparedNode]>,
) -> Result<Vec<Layer>, Error> {
    const MAX_GROUP_DEPTH: usize = 16;
    const MAX_SCRATCH_BYTES: u64 = 64 * 1024 * 1024;
    const MAX_GROUP_PIXELS: u64 = 64 * 1024 * 1024;
    let mut depth = 0;
    let mut groups = 0u64;
    for nodes in documents {
        let (d, g) = svg_group_stats(nodes);
        depth = depth.max(d);
        groups = groups.saturating_add(g as u64);
    }
    let pixels = u64::from(screen.width()) * u64::from(screen.height());
    let bytes = pixels.saturating_mul(4).saturating_mul(depth as u64);
    if depth > MAX_GROUP_DEPTH
        || bytes > MAX_SCRATCH_BYTES
        || pixels.saturating_mul(groups) > MAX_GROUP_PIXELS
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "SVG isolated-group surface/depth/work budget exceeded",
        )
        .into());
    }
    let mut scratch = Vec::with_capacity(depth);
    for _ in 0..depth {
        scratch.push(Layer::try_new(
            "svg-isolated-group".into(),
            screen.width(),
            screen.height(),
        )?);
    }
    Ok(scratch)
}

#[cfg(feature = "svg-font")]
fn svg_clip_mask(
    screen: &dyn Screen,
    clips: &[crate::svg_render::SvgPreparedClip],
    offset_x: f32,
    offset_y: f32,
) -> Option<Mask> {
    let mut mask: Option<Mask> = None;
    for clip in clips {
        let next = rasterize_path_mask(
            &clip.commands,
            screen.width(),
            screen.height(),
            offset_x,
            offset_y,
            clip.rule,
        );
        if let Some(current) = &mut mask {
            for (a, b) in current.coverage_mut().iter_mut().zip(next.coverage()) {
                *a = ((*a as u32 * *b as u32 + 127) / 255) as u8;
            }
        } else {
            mask = Some(next);
        }
    }
    mask
}

#[cfg(feature = "svg-font")]
fn draw_svg_nodes(
    screen: &mut dyn Screen,
    nodes: &[crate::svg_render::SvgPreparedNode],
    offset_x: f32,
    offset_y: f32,
    default_color: u32,
    scratch: &mut [Layer],
) {
    for node in nodes {
        match node {
            crate::svg_render::SvgPreparedNode::Paint(layer) => draw_svg_layers(
                screen,
                std::slice::from_ref(layer),
                offset_x,
                offset_y,
                default_color,
            ),
            crate::svg_render::SvgPreparedNode::Group {
                children,
                opacity,
                clips,
            } => {
                // Exact maximum depth was checked and allocated before drawing.
                let (surface, remaining) = scratch
                    .split_first_mut()
                    .expect("preflighted SVG group depth");
                surface.buffer_mut().fill(0);
                draw_svg_nodes(
                    surface,
                    children,
                    offset_x,
                    offset_y,
                    default_color,
                    remaining,
                );
                let clip = svg_clip_mask(screen, clips, offset_x, offset_y);
                crate::composite::composite_screen(
                    surface,
                    screen,
                    0,
                    0,
                    DrawOptions {
                        opacity: *opacity,
                        clip_mask: clip
                            .as_ref()
                            .map(|m| crate::composite::ClipMask::new(m, 0, 0)),
                        ..DrawOptions::default()
                    },
                );
            }
        }
    }
}

#[cfg(feature = "svg-font")]
fn draw_svg_layers(
    screen: &mut dyn Screen,
    layers: &[crate::svg_render::SvgPreparedLayer],
    offset_x: f32,
    offset_y: f32,
    default_color: u32,
) {
    for prepared in layers {
        let mut layer = prepared.path.clone();
        // Geometry and gradient must both move with the screen offset.
        match &mut layer.paint {
            GlyphPaint::LinearGradient(g) => {
                g.transform[4] += offset_x;
                g.transform[5] += offset_y;
            }
            GlyphPaint::RadialGradient(g) => {
                g.transform[4] += offset_x;
                g.transform[5] += offset_y;
            }
            _ => {}
        }
        let clip_mask = svg_clip_mask(screen, &prepared.clips, offset_x, offset_y);
        let options = DrawOptions {
            opacity: prepared.opacity,
            clip_mask: clip_mask
                .as_ref()
                .map(|mask| crate::composite::ClipMask::new(mask, 0, 0)),
            ..DrawOptions::default()
        };
        if let Some(style) = &prepared.stroke_style {
            stroke_path(
                screen,
                &layer.commands,
                &layer.paint.to_paint_impl(default_color, true),
                style,
                offset_x,
                offset_y,
                options,
            );
        } else {
            fill_path(
                screen,
                &layer.commands,
                &layer.paint.to_paint_impl(default_color, true),
                layer.fill_rule,
                offset_x,
                offset_y,
                options,
            );
        }
    }
}

fn draw_prepared_glyph(
    screen: &mut dyn Screen,
    glyph: &PositionedGlyph,
    offset_x: f32,
    offset_y: f32,
    default_color: u32,
) -> Result<(), Error> {
    let origin_x = glyph.x + offset_x;
    let origin_y = glyph.y + offset_y;
    for layer in &glyph.glyph.layers {
        match layer {
            GlyphLayer::Path(layer) => {
                draw_path_layer(screen, layer, origin_x, origin_y, default_color)
            }
            GlyphLayer::Raster(layer) => draw_raster_layer(screen, layer, origin_x, origin_y)?,
            #[cfg(feature = "svg-font")]
            GlyphLayer::Svg(_) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Unsupported,
                    "SVG glyph was not prepared",
                )
                .into());
            }
        }
    }
    Ok(())
}

/// Draw one legacy glyph. Raw SVG is rejected before changing destination pixels.
/// Raw SVG needs the separate explicit-transform API; legacy bounds are ambiguous.
pub fn draw_glyph(
    screen: &mut dyn Screen,
    glyph: &PositionedGlyph,
    offset_x: f32,
    offset_y: f32,
    default_color: u32,
) -> Result<(), Error> {
    #[cfg(feature = "svg-font")]
    prepare_svg_glyph(glyph, None)?;
    draw_prepared_glyph(screen, glyph, offset_x, offset_y, default_color)
}

/// Draws parsed glyphs prepared by the font parser.
///
/// With `svg-font`, raw SVG is rejected before drawing. Use the separate
/// explicit-transform API for supported SVG. This is not a
/// transaction guarantee for unrelated raster/decode errors.
/// The font parser supplies pixel-space outlines, metrics and bitmap payloads;
/// paintcore handles its supported subset of raw SVG payloads privately.
pub fn draw_glyphs(
    screen: &mut dyn Screen,
    glyphs: &GlyphRun,
    offset_x: f32,
    offset_y: f32,
    default_color: u32,
) -> Result<(), Error> {
    #[cfg(feature = "svg-font")]
    for glyph in &glyphs.glyphs {
        prepare_svg_glyph(glyph, None)?;
    }
    for glyph in &glyphs.glyphs {
        draw_prepared_glyph(screen, glyph, offset_x, offset_y, default_color)?;
    }
    Ok(())
}

pub fn glyph_renderer_info() -> String {
    format!(
        "curve_tol_sq={:.10};max_segments={};segment_length={:.4};aa_rows={}",
        CURVE_FLATNESS_TOLERANCE_SQ,
        CURVE_MAX_SEGMENTS,
        CURVE_SEGMENT_LENGTH,
        GLYPH_AA_SUBPIXEL_ROW_COUNT
    )
}

#[cfg(feature = "font")]
pub fn layout_text(text: &str, options: FontOptions<'_>) -> Result<GlyphRun, Error> {
    fontcore::text2commands(text, options)
        .map(Into::into)
        .map_err(|error| Box::new(error) as Error)
}

/// Shapes one LTR outline line and rotates it clockwise through fontcore.
///
/// Positions, paths, bounds and advances are already in y-down pixel coordinates;
/// pass the returned run directly to [`draw_glyphs`] without another rotation.
/// The engine's direction is overridden for this call only. This single-face API
/// rejects tabs/line breaks and non-current-color, clipped, stroked or raster/SVG
/// layers. See [`FontEngine::shape_sideways_ltr`] for the full contract.
#[cfg(feature = "font")]
pub fn layout_text_sideways_ltr(text: &str, engine: &FontEngine<'_>) -> Result<GlyphRun, Error> {
    engine
        .shape_sideways_ltr(text)
        .map(Into::into)
        .map_err(|error| Box::new(error) as Error)
}

/// Shapes one LTR outline line with upright CJK and clockwise sideways groups.
///
/// Orientation, vertical alternates, centering, kerning and glyph placement are
/// resolved by fontcore, not recomputed by the renderer. Pass the returned run
/// directly to [`draw_glyphs`]. This opt-in operation is single-face/single-line
/// only: no family fallback, BiDi, color layers or complete CSS text layout.
/// Fontcore errors are preserved; no partial run is returned. See
/// [`FontEngine::shape_vertical_mixed_ltr`] for the precise orientation policy.
#[cfg(feature = "font")]
pub fn layout_text_vertical_mixed_ltr(
    text: &str,
    engine: &FontEngine<'_>,
) -> Result<GlyphRun, Error> {
    engine
        .shape_vertical_mixed_ltr(text)
        .map(Into::into)
        .map_err(|error| Box::new(error) as Error)
}

/// Shaped text paired with an SVG viewport transform per glyph.
#[cfg(feature = "svg-font")]
#[derive(Clone)]
pub struct SvgTextRun {
    glyphs: GlyphRun,
    transforms: Vec<Option<SvgRenderTransform>>,
}

#[cfg(feature = "svg-font")]
impl SvgTextRun {
    fn from_context(context: fontcore::SvgGlyphRun) -> Self {
        let transforms =
            collect_svg_transforms(context.run(), |g, l| context.svg_layer_transform(g, l));
        Self {
            glyphs: context.into_run().into(),
            transforms,
        }
    }

    /// Read-only glyph run for metrics or inspection.
    pub fn glyph_run(&self) -> &GlyphRun {
        &self.glyphs
    }

    /// Draw with the context generated by shaping, plus the caller's origin.
    pub fn draw(
        &self,
        screen: &mut dyn Screen,
        offset_x: f32,
        offset_y: f32,
        default_color: u32,
    ) -> Result<(), Error> {
        draw_glyphs_with_svg_transforms(
            screen,
            &self.glyphs,
            &self.transforms,
            offset_x,
            offset_y,
            default_color,
        )
    }
}

#[cfg(feature = "svg-font")]
pub(crate) fn collect_svg_transforms(
    run: &fontcore::GlyphRun,
    mut transform: impl FnMut(usize, usize) -> Option<[f32; 6]>,
) -> Vec<Option<SvgRenderTransform>> {
    run.glyphs
        .iter()
        .enumerate()
        .map(|(glyph, positioned)| {
            positioned
                .glyph
                .layers
                .iter()
                .enumerate()
                .find_map(|(layer, _)| {
                    transform(glyph, layer).map(|viewport_units_to_pixels| SvgRenderTransform {
                        viewport_units_to_pixels,
                    })
                })
        })
        .collect()
}

/// Like `layout_text_sideways_ltr`, carrying the rotation and placement needed
/// to draw a supported raw SVG. Use `SvgTextRun::draw` rather than a detached run.
#[cfg(feature = "svg-font")]
pub fn layout_text_sideways_ltr_with_svg_context(
    text: &str,
    engine: &FontEngine<'_>,
) -> Result<SvgTextRun, Error> {
    Ok(SvgTextRun::from_context(
        engine.shape_sideways_ltr_with_svg_context(text)?,
    ))
}

/// Like `layout_text_vertical_mixed_ltr`, retaining raw SVG placement through
/// the existing upright/sideways layout policy.
#[cfg(feature = "svg-font")]
pub fn layout_text_vertical_mixed_ltr_with_svg_context(
    text: &str,
    engine: &FontEngine<'_>,
) -> Result<SvgTextRun, Error> {
    Ok(SvgTextRun::from_context(
        engine.shape_vertical_mixed_ltr_with_svg_context(text)?,
    ))
}

/// Shapes and draws text. With `svg-font`, loaded faces and family fallback
/// carry the typed SVG placement through to rendering.
#[cfg(feature = "font")]
pub fn draw_text_with_options(
    screen: &mut dyn Screen,
    text: &str,
    options: FontOptions<'_>,
    offset_x: f32,
    offset_y: f32,
    default_color: u32,
) -> Result<GlyphRun, Error> {
    #[cfg(feature = "svg-font")]
    {
        let context = match options.font {
            Some(FontRef::Loaded(face)) => Some(
                face.engine()
                    .with_options(options.clone())
                    .shape_with_svg_context(text)?,
            ),
            Some(FontRef::Family(family)) => {
                Some(family.shape_with_svg_context(text, options.clone())?)
            }
            _ => None,
        };
        if let Some(context) = context {
            let shaped = SvgTextRun::from_context(context);
            shaped.draw(screen, offset_x, offset_y, default_color)?;
            return Ok(shaped.glyphs);
        }
    }

    let glyphs = layout_text(text, options)?;
    draw_glyphs(screen, &glyphs, offset_x, offset_y, default_color)?;
    Ok(glyphs)
}

#[cfg(feature = "font")]
pub fn draw_text_with_family<'a>(
    screen: &mut dyn Screen,
    family: &'a FontFamily,
    text: &str,
    mut options: FontOptions<'a>,
    offset_x: f32,
    offset_y: f32,
    default_color: u32,
) -> Result<GlyphRun, Error> {
    options.font = Some(FontRef::Family(family));
    if options.font_family.is_none() {
        options.font_family = Some(family.name());
    }
    draw_text_with_options(screen, text, options, offset_x, offset_y, default_color)
}

pub fn draw(screen: &mut dyn Screen, commands: &[Command], color: u32) {
    let mut current_point = (0.0, 0.0);
    let mut start_point = (0.0, 0.0);
    for command in commands.iter() {
        match command {
            Command::Line(ex, ey) => {
                let x0 = current_point.0 as i32;
                let y0 = current_point.1 as i32;
                let x1 = *ex as i32;
                let y1 = *ey as i32;
                line::line(screen, x0, y0, x1, y1, color);
                current_point = (*ex, *ey);
            }
            Command::MoveTo(x, y) => {
                current_point = (*x, *y);
                start_point = (*x, *y);
            }
            Command::Bezier(control, end) => {
                let points = vec![current_point, *control, *end];
                spline::bezier_curve(screen, points, color);
                current_point = *end;
            }
            Command::CubicBezier(control1, control2, end) => {
                let points = vec![current_point, *control1, *control2, *end];
                spline::bezier_curve(screen, points, color);
                current_point = *end;
            }
            Command::Close => {
                let x0 = current_point.0 as i32;
                let y0 = current_point.1 as i32;
                let x1 = start_point.0 as i32;
                let y1 = start_point.1 as i32;
                line::line(screen, x0, y0, x1, y1, color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subpixel_alpha_lut_and_quantize_coverage_match_rounding() {
        for (i, &actual) in SUBPIXEL_ALPHA_LUT.iter().enumerate() {
            let expected = ((i as f32 / GLYPH_AA_SUBPIXEL_ROW_COUNT as f32) * 255.0).round() as u8;
            assert_eq!(actual, expected, "mismatch at subpixel count {i}");
        }
        for step in -2..=34 {
            let cov = step as f32 / 32.0;
            let expected = (cov.clamp(0.0, 1.0) * 255.0).round() as u8;
            assert_eq!(quantize_coverage(cov), expected, "mismatch at cov {cov}");
        }
    }
}
