//! High-level stateful drawing facade (`Painter`) over any [`Screen`].
//!
//! `Painter` bundles paintcore's free drawing, path, brush, flood-fill,
//! compositing, text, filter, and image-saving functions into one consistent
//! interface for `Canvas`, `Layer`, `RgbaImage`, or any custom [`Screen`].

use std::collections::HashMap;
use std::io::Write;

use crate::affine::InterpolationAlgorithm;
use crate::brush::{BrushDab, BrushStroke, BrushTip, StrokeSample, draw_brush_dabs};
use crate::canvas::{Canvas, Screen};
use crate::circle::{
    arc_antialias, arc_with_alpha, circle_antialias, circle_with_alpha, ellipse_antialias,
    ellipse_with_alpha,
};
use crate::clear::{clear as clear_screen, fillrect_with_alpha};
use crate::color::{
    Histogram, auto_brightness, brightness_control, gamma_control, histogram as compute_histogram,
    saturation_control,
};
use crate::composite::{
    BlendMode, ClipMask, CompositeOp, DrawOptions, composite_screen, fill_rect_with_options,
};
use crate::draw::draw_over_screen_with_alpha;
type BoxError = Box<dyn std::error::Error>;
use crate::fill::{
    FloodOptions, fill_with_alpha, flood_mask as compute_flood_mask,
    flood_mask_layers as compute_flood_mask_layers,
};
use crate::filter::{
    blur as filter_blur, drop_shadow as filter_drop_shadow, filter, filter_with_option,
    grayscale as filter_grayscale, mosaic as filter_mosaic, noise as filter_noise,
    sharpness as filter_sharpness, threshold as filter_threshold,
};
use crate::image::{ImageAlign, draw_image_fit_screen};
use crate::image_compat::{ImageFormat, ImageResult, encode_screen_to_vec, write_screen_to};
use crate::layer::Layer;
use crate::line::{line_antialias, line_with_alpha, line_with_pen};
use crate::mask::{Mask, fill_mask};
use crate::paint::{Color, Paint};
use crate::path::{
    Command, FillRule, StrokeCap, StrokeJoin, StrokeStyle, draw as draw_path_commands, fill_path,
    stroke_path,
};
use crate::pen::{Pen, point_with_pen};
use crate::point::{point_antialias, point_with_alpha};
use crate::polygram::{
    hexagram_with_alpha, pentagram_with_alpha, polygram_with_alpha, reglar_polygon_with_alpha,
};
use crate::rect::rect_with_alpha;
use crate::spline::{bezier_curve_with_alpha, quadratic_curve_with_alpha};
use crate::utils::pick_tuple;

#[cfg(feature = "font")]
use crate::path::{
    FontFamily, FontOptions, FontRef, GlyphRun, draw_text_with_family, draw_text_with_options,
};

#[cfg(not(target_family = "wasm"))]
use crate::image_compat::{save_screen, save_screen_with_format};

/// High-level stateful drawing facade targeting any [`Screen`] (`Canvas`, `Layer`, `RgbaImage`).
pub struct Painter<'a> {
    screen: &'a mut dyn Screen,
    color: Color,
    paint: Paint,
    draw_options: DrawOptions<'a>,
    stroke_style: StrokeStyle,
    fill_rule: FillRule,
    pen: Pen,
    brush_tip: BrushTip,
}

impl<'a> Painter<'a> {
    /// Creates a new `Painter` targeting `screen` with default opaque black state.
    pub fn new(screen: &'a mut dyn Screen) -> Self {
        let color = Color::rgb(0, 0, 0);
        Self {
            screen,
            color,
            paint: Paint::solid(color),
            draw_options: DrawOptions::default(),
            stroke_style: StrokeStyle::default(),
            fill_rule: FillRule::NonZero,
            pen: Pen::default_pen(),
            brush_tip: BrushTip::circle(4),
        }
    }

    pub fn screen(&self) -> &dyn Screen {
        self.screen
    }

    pub fn screen_mut(&mut self) -> &mut dyn Screen {
        self.screen
    }

    pub fn width(&self) -> u32 {
        self.screen.width()
    }

    pub fn height(&self) -> u32 {
        self.screen.height()
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.screen.width(), self.screen.height())
    }

    // ---- Drawing state ----

    pub fn color(&self) -> Color {
        self.color
    }

    /// Sets the active color and updates the active solid [`Paint`] to match.
    pub fn set_color(&mut self, color: Color) -> &mut Self {
        self.color = color;
        self.paint = Paint::solid(color);
        self
    }

    pub fn set_rgb(&mut self, r: u8, g: u8, b: u8) -> &mut Self {
        self.set_color(Color::rgb(r, g, b))
    }

    pub fn set_rgba(&mut self, r: u8, g: u8, b: u8, a: u8) -> &mut Self {
        self.set_color(Color::rgba(r, g, b, a))
    }

    pub fn set_argb_u32(&mut self, argb: u32) -> &mut Self {
        self.set_color(Color::from_argb_u32(argb))
    }

    pub fn set_rgb_u32(&mut self, rgb: u32) -> &mut Self {
        self.set_color(Color::from_rgb_u32(rgb))
    }

    pub fn paint(&self) -> &Paint {
        &self.paint
    }

    pub fn set_paint(&mut self, paint: Paint) -> &mut Self {
        self.paint = paint;
        self
    }

    pub fn opacity(&self) -> f32 {
        self.draw_options.opacity
    }

    pub fn set_opacity(&mut self, opacity: f32) -> &mut Self {
        self.draw_options.opacity = if opacity.is_finite() {
            opacity.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self
    }

    pub fn composite_op(&self) -> CompositeOp {
        self.draw_options.composite_op
    }

    pub fn set_composite_op(&mut self, composite_op: CompositeOp) -> &mut Self {
        self.draw_options.composite_op = composite_op;
        self
    }

    pub fn blend_mode(&self) -> BlendMode {
        self.draw_options.blend_mode
    }

    pub fn set_blend_mode(&mut self, blend_mode: BlendMode) -> &mut Self {
        self.draw_options.blend_mode = blend_mode;
        self
    }

    pub fn set_clip_mask(&mut self, clip_mask: ClipMask<'a>) -> &mut Self {
        self.draw_options.clip_mask = Some(clip_mask);
        self
    }

    pub fn clear_clip_mask(&mut self) -> &mut Self {
        self.draw_options.clip_mask = None;
        self
    }

    pub fn draw_options(&self) -> DrawOptions<'a> {
        self.draw_options
    }

    pub fn set_draw_options(&mut self, options: DrawOptions<'a>) -> &mut Self {
        self.draw_options = options;
        self
    }

    pub fn stroke_style(&self) -> &StrokeStyle {
        &self.stroke_style
    }

    pub fn set_stroke_style(&mut self, style: StrokeStyle) -> &mut Self {
        self.stroke_style = style;
        self
    }

    pub fn set_stroke_width(&mut self, width: f32) -> &mut Self {
        self.stroke_style.width = width;
        self
    }

    pub fn set_stroke_cap(&mut self, cap: StrokeCap) -> &mut Self {
        self.stroke_style.cap = cap;
        self
    }

    pub fn set_stroke_join(&mut self, join: StrokeJoin) -> &mut Self {
        self.stroke_style.join = join;
        self
    }

    pub fn set_miter_limit(&mut self, limit: f32) -> &mut Self {
        self.stroke_style.miter_limit = limit;
        self
    }

    pub fn fill_rule(&self) -> FillRule {
        self.fill_rule
    }

    pub fn set_fill_rule(&mut self, fill_rule: FillRule) -> &mut Self {
        self.fill_rule = fill_rule;
        self
    }

    pub fn pen(&self) -> &Pen {
        &self.pen
    }

    pub fn set_pen(&mut self, pen: Pen) -> &mut Self {
        self.pen = pen;
        self
    }

    pub fn brush_tip(&self) -> &BrushTip {
        &self.brush_tip
    }

    pub fn set_brush_tip(&mut self, tip: BrushTip) -> &mut Self {
        self.brush_tip = tip;
        self
    }

    // ---- Clear, background, pixel inspection ----

    /// Clears the target screen to transparent black (`0x00000000`).
    pub fn clear(&mut self) -> &mut Self {
        clear_screen(self.screen);
        self
    }

    /// Clears the target screen to `color` without blending.
    pub fn clear_color(&mut self, color: Color) -> &mut Self {
        fillrect_with_alpha(self.screen, color.to_argb_u32(), color.alpha);
        self
    }

    /// Fills the entire screen with the active color (direct overwrite).
    pub fn fill_screen(&mut self) -> &mut Self {
        fillrect_with_alpha(self.screen, self.color.to_argb_u32(), self.color.alpha);
        self
    }

    /// Fills a rectangle using the active color and [`DrawOptions`].
    pub fn fill_rect(&mut self, x: i32, y: i32, width: u32, height: u32) -> &mut Self {
        fill_rect_with_options(
            self.screen,
            x,
            y,
            width,
            height,
            self.color,
            self.draw_options,
        );
        self
    }

    /// Reads the RGBA pixel at `(x, y)`, returning `None` if out of bounds.
    pub fn pick(&mut self, x: u32, y: u32) -> Option<Color> {
        if x >= self.screen.width() || y >= self.screen.height() {
            return None;
        }
        let (r, g, b, a) = pick_tuple(self.screen, x, y);
        Some(Color::rgba(r, g, b, a))
    }

    // ---- Primitives & shapes ----

    pub fn point(&mut self, x: i32, y: i32) -> &mut Self {
        point_with_alpha(
            self.screen,
            x,
            y,
            self.color.to_argb_u32(),
            self.color.alpha,
        );
        self
    }

    pub fn point_antialias(&mut self, x: f32, y: f32, size: f32) -> &mut Self {
        point_antialias(
            self.screen,
            x,
            y,
            self.color.to_argb_u32(),
            self.color.alpha,
            size,
        );
        self
    }

    pub fn point_pen(&mut self, x: i32, y: i32) -> &mut Self {
        point_with_pen(self.screen, x, y, self.color.to_argb_u32(), &self.pen);
        self
    }

    pub fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32) -> &mut Self {
        line_with_alpha(
            self.screen,
            x0,
            y0,
            x1,
            y1,
            self.color.to_argb_u32(),
            self.color.alpha,
        );
        self
    }

    pub fn line_antialias(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, size: f32) -> &mut Self {
        line_antialias(
            self.screen,
            x0,
            y0,
            x1,
            y1,
            self.color.to_argb_u32(),
            self.color.alpha,
            size,
        );
        self
    }

    pub fn line_pen(&mut self, x0: i32, y0: i32, x1: i32, y1: i32) -> &mut Self {
        line_with_pen(
            self.screen,
            x0,
            y0,
            x1,
            y1,
            self.color.to_argb_u32(),
            &self.pen,
        );
        self
    }

    pub fn rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32) -> &mut Self {
        rect_with_alpha(
            self.screen,
            x0,
            y0,
            x1,
            y1,
            self.color.to_argb_u32(),
            self.color.alpha,
        );
        self
    }

    pub fn circle(&mut self, ox: i32, oy: i32, r: i32) -> &mut Self {
        circle_with_alpha(
            self.screen,
            ox,
            oy,
            r,
            self.color.to_argb_u32(),
            self.color.alpha,
        );
        self
    }

    pub fn circle_antialias(&mut self, ox: f32, oy: f32, r: f32, size: f32) -> &mut Self {
        circle_antialias(
            self.screen,
            ox,
            oy,
            r,
            self.color.to_argb_u32(),
            self.color.alpha,
            size,
        );
        self
    }

    pub fn ellipse(&mut self, ox: i32, oy: i32, rx: i32, ry: i32, tilde: f32) -> &mut Self {
        ellipse_with_alpha(
            self.screen,
            ox,
            oy,
            rx,
            ry,
            tilde,
            self.color.to_argb_u32(),
            self.color.alpha,
        );
        self
    }

    pub fn ellipse_antialias(
        &mut self,
        ox: f32,
        oy: f32,
        rx: f32,
        ry: f32,
        tilde: f32,
        size: f32,
    ) -> &mut Self {
        ellipse_antialias(
            self.screen,
            ox,
            oy,
            rx,
            ry,
            tilde,
            self.color.to_argb_u32(),
            self.color.alpha,
            size,
        );
        self
    }

    pub fn arc(&mut self, ox: i32, oy: i32, rx: i32, ry: i32, t0: f32, t1: f32) -> &mut Self {
        arc_with_alpha(
            self.screen,
            ox,
            oy,
            rx,
            ry,
            t0,
            t1,
            self.color.to_argb_u32(),
            self.color.alpha,
        );
        self
    }

    pub fn arc_antialias(
        &mut self,
        ox: f32,
        oy: f32,
        rx: f32,
        ry: f32,
        t0: f32,
        t1: f32,
        size: f32,
    ) -> &mut Self {
        arc_antialias(
            self.screen,
            ox,
            oy,
            rx,
            ry,
            t0,
            t1,
            self.color.to_argb_u32(),
            self.color.alpha,
            size,
        );
        self
    }

    pub fn regular_polygon(
        &mut self,
        sides: u32,
        ox: i32,
        oy: i32,
        r: f32,
        tilde: f32,
        antialias: bool,
        size: Option<f32>,
    ) -> &mut Self {
        reglar_polygon_with_alpha(
            self.screen,
            sides,
            ox,
            oy,
            r,
            tilde,
            self.color.to_argb_u32(),
            self.color.alpha,
            antialias,
            size,
        );
        self
    }

    pub fn polygram(
        &mut self,
        p: u32,
        q: u32,
        ox: i32,
        oy: i32,
        r: f32,
        tilde: f32,
        antialias: bool,
        size: Option<f32>,
    ) -> &mut Self {
        polygram_with_alpha(
            self.screen,
            p,
            q,
            ox,
            oy,
            r,
            tilde,
            self.color.to_argb_u32(),
            self.color.alpha,
            antialias,
            size,
        );
        self
    }

    pub fn pentagram(
        &mut self,
        ox: i32,
        oy: i32,
        r: f32,
        tilde: f32,
        antialias: bool,
        size: Option<f32>,
    ) -> &mut Self {
        pentagram_with_alpha(
            self.screen,
            ox,
            oy,
            r,
            tilde,
            self.color.to_argb_u32(),
            self.color.alpha,
            antialias,
            size,
        );
        self
    }

    pub fn hexagram(
        &mut self,
        ox: i32,
        oy: i32,
        r: f32,
        tilde: f32,
        antialias: bool,
        size: Option<f32>,
    ) -> &mut Self {
        hexagram_with_alpha(
            self.screen,
            ox,
            oy,
            r,
            tilde,
            self.color.to_argb_u32(),
            self.color.alpha,
            antialias,
            size,
        );
        self
    }

    pub fn quadratic_curve(
        &mut self,
        points: &[(f32, f32)],
        a: f32,
        antialias: bool,
        size: Option<f32>,
    ) -> &mut Self {
        quadratic_curve_with_alpha(
            self.screen,
            points.to_vec(),
            a,
            self.color.to_argb_u32(),
            self.color.alpha,
            antialias,
            size,
        );
        self
    }

    pub fn bezier_curve(
        &mut self,
        points: &[(f32, f32)],
        antialias: bool,
        size: Option<f32>,
    ) -> &mut Self {
        bezier_curve_with_alpha(
            self.screen,
            points.to_vec(),
            self.color.to_argb_u32(),
            self.color.alpha,
            antialias,
            size,
        );
        self
    }

    // ---- Paths, masks, brushes, flood fill ----

    pub fn fill_path(&mut self, commands: &[Command]) -> &mut Self {
        self.fill_path_at(commands, 0.0, 0.0)
    }

    pub fn fill_path_at(
        &mut self,
        commands: &[Command],
        offset_x: f32,
        offset_y: f32,
    ) -> &mut Self {
        fill_path(
            self.screen,
            commands,
            &self.paint,
            self.fill_rule,
            offset_x,
            offset_y,
            self.draw_options,
        );
        self
    }

    pub fn stroke_path(&mut self, commands: &[Command]) -> &mut Self {
        self.stroke_path_at(commands, 0.0, 0.0)
    }

    pub fn stroke_path_at(
        &mut self,
        commands: &[Command],
        offset_x: f32,
        offset_y: f32,
    ) -> &mut Self {
        stroke_path(
            self.screen,
            commands,
            &self.paint,
            &self.stroke_style,
            offset_x,
            offset_y,
            self.draw_options,
        );
        self
    }

    pub fn draw_commands(&mut self, commands: &[Command]) -> &mut Self {
        draw_path_commands(self.screen, commands, self.color.to_argb_u32());
        self
    }

    pub fn fill_mask(&mut self, mask: &Mask, x: i32, y: i32) -> &mut Self {
        fill_mask(self.screen, mask, x, y, &self.paint, self.draw_options);
        self
    }

    pub fn draw_brush_dabs(&mut self, dabs: &[BrushDab]) -> &mut Self {
        draw_brush_dabs(
            self.screen,
            &self.brush_tip,
            dabs,
            &self.paint,
            self.draw_options,
        );
        self
    }

    pub fn draw_brush_sample(
        &mut self,
        stroke: &mut BrushStroke,
        sample: StrokeSample,
    ) -> &mut Self {
        stroke.draw_sample(self.screen, sample, &self.paint, self.draw_options);
        self
    }

    pub fn draw_brush_stroke(
        &mut self,
        stroke: &mut BrushStroke,
        samples: &[StrokeSample],
    ) -> &mut Self {
        for &sample in samples {
            stroke.draw_sample(self.screen, sample, &self.paint, self.draw_options);
        }
        self
    }

    pub fn flood_fill(&mut self, x: i32, y: i32) -> &mut Self {
        fill_with_alpha(
            self.screen,
            x,
            y,
            self.color.to_argb_u32(),
            self.color.alpha,
        );
        self
    }

    pub fn flood_mask(&self, x: i32, y: i32, options: FloodOptions) -> Mask {
        compute_flood_mask(self.screen, x, y, options)
    }

    pub fn flood_mask_layers(
        &self,
        references: &[&dyn Screen],
        x: i32,
        y: i32,
        options: FloodOptions,
    ) -> Mask {
        compute_flood_mask_layers(references, x, y, options)
    }

    /// Generates a flood mask using `options` (including `gap_closing`) and fills
    /// it onto the target screen with the active [`Paint`] and [`DrawOptions`].
    pub fn flood_fill_with_options(&mut self, x: i32, y: i32, options: FloodOptions) -> &mut Self {
        let mask = compute_flood_mask(self.screen, x, y, options);
        fill_mask(self.screen, &mask, 0, 0, &self.paint, self.draw_options);
        self
    }

    /// Generates a flood mask across `references` using `options` and fills it
    /// onto the target screen with the active [`Paint`] and [`DrawOptions`].
    pub fn flood_fill_layers(
        &mut self,
        references: &[&dyn Screen],
        x: i32,
        y: i32,
        options: FloodOptions,
    ) -> &mut Self {
        let mask = compute_flood_mask_layers(references, x, y, options);
        fill_mask(self.screen, &mask, 0, 0, &self.paint, self.draw_options);
        self
    }

    // ---- Compositing & images ----

    pub fn draw_screen(&mut self, src: &dyn Screen, dx: i32, dy: i32) -> &mut Self {
        draw_over_screen_with_alpha(src, self.screen, dx, dy);
        self
    }

    pub fn composite_screen(&mut self, src: &dyn Screen, dx: i32, dy: i32) -> &mut Self {
        composite_screen(src, self.screen, dx, dy, self.draw_options);
        self
    }

    pub fn draw_image_bytes(
        &mut self,
        data: &[u8],
        align: ImageAlign,
        interpolation: Option<InterpolationAlgorithm>,
    ) -> Result<Canvas, BoxError> {
        draw_image_fit_screen(self.screen, data, interpolation, align)
    }

    // ---- Text ----

    #[cfg(feature = "font")]
    pub fn draw_text(
        &mut self,
        text: &str,
        options: FontOptions<'_>,
        x: f32,
        y: f32,
    ) -> Result<GlyphRun, BoxError> {
        draw_text_with_options(self.screen, text, options, x, y, self.color.to_argb_u32())
    }

    #[cfg(feature = "font")]
    pub fn draw_text_with_family<'b>(
        &mut self,
        family: &'b FontFamily,
        text: &str,
        mut options: FontOptions<'b>,
        x: f32,
        y: f32,
    ) -> Result<GlyphRun, BoxError> {
        options.font = Some(FontRef::Family(family));
        if options.font_family.is_none() {
            options.font_family = Some(family.name());
        }
        draw_text_with_family(
            self.screen,
            family,
            text,
            options,
            x,
            y,
            self.color.to_argb_u32(),
        )
    }

    // ---- In-place filters & color adjustments ----

    fn apply_in_place<F>(&mut self, op: F) -> Result<&mut Self, BoxError>
    where
        F: FnOnce(&dyn Screen, &mut dyn Screen) -> Result<(), std::io::Error>,
    {
        let mut snapshot = Layer::try_new(
            "painter-snapshot".to_string(),
            self.screen.width(),
            self.screen.height(),
        )?;
        snapshot.buffer_mut().copy_from_slice(self.screen.buffer());
        op(&snapshot, self.screen)?;
        Ok(self)
    }

    pub fn apply_filter(&mut self, filter_name: &str) -> Result<&mut Self, BoxError> {
        self.apply_in_place(|src, dest| filter(src, dest, filter_name))
    }

    pub fn apply_filter_with_option(
        &mut self,
        filter_name: &str,
        options: Option<HashMap<&str, f32>>,
    ) -> Result<&mut Self, BoxError> {
        self.apply_in_place(|src, dest| filter_with_option(src, dest, filter_name, options))
    }

    pub fn grayscale(&mut self) -> Result<&mut Self, BoxError> {
        self.apply_in_place(filter_grayscale)
    }

    pub fn blur(&mut self) -> Result<&mut Self, BoxError> {
        self.apply_in_place(filter_blur)
    }

    pub fn sharpness(&mut self) -> Result<&mut Self, BoxError> {
        self.apply_in_place(filter_sharpness)
    }

    pub fn gamma(&mut self, gamma: f32) -> Result<&mut Self, BoxError> {
        self.apply_in_place(|src, dest| gamma_control(src, dest, gamma))
    }

    pub fn brightness(&mut self, brightness: f32) -> Result<&mut Self, BoxError> {
        self.apply_in_place(|src, dest| brightness_control(src, dest, brightness))
    }

    pub fn saturation(&mut self, saturation: f32) -> Result<&mut Self, BoxError> {
        self.apply_in_place(|src, dest| saturation_control(src, dest, saturation))
    }

    pub fn auto_brightness(&mut self) -> Result<&mut Self, BoxError> {
        self.apply_in_place(auto_brightness)
    }

    pub fn histogram(&self) -> Histogram {
        compute_histogram(self.screen)
    }

    pub fn threshold(&mut self, level: u8) -> Result<&mut Self, BoxError> {
        self.apply_in_place(|src, dest| filter_threshold(src, dest, level))
    }

    pub fn noise(&mut self, amount: f32, seed: u64) -> Result<&mut Self, BoxError> {
        self.apply_in_place(|src, dest| filter_noise(src, dest, amount, seed))
    }

    pub fn mosaic(&mut self, block_size: u32) -> Result<&mut Self, BoxError> {
        self.apply_in_place(|src, dest| filter_mosaic(src, dest, block_size))
    }

    pub fn drop_shadow(
        &mut self,
        offset_x: i32,
        offset_y: i32,
        blur_radius: u32,
        color: Color,
    ) -> Result<&mut Self, BoxError> {
        self.apply_in_place(|src, dest| {
            filter_drop_shadow(src, dest, offset_x, offset_y, blur_radius, color)
        })
    }

    // ---- Encoding & saving ----

    pub fn encode_to_vec(&self, format: ImageFormat) -> ImageResult<Vec<u8>> {
        encode_screen_to_vec(self.screen, format)
    }

    pub fn write_to<W: Write>(&self, writer: &mut W, format: ImageFormat) -> ImageResult<()> {
        write_screen_to(self.screen, writer, format)
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn save<P: AsRef<std::path::Path>>(&self, path: P) -> ImageResult<()> {
        save_screen(self.screen, path)
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn save_with_format<P: AsRef<std::path::Path>>(
        &self,
        path: P,
        format: ImageFormat,
    ) -> ImageResult<()> {
        save_screen_with_format(self.screen, path, format)
    }
}
