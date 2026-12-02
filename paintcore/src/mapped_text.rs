//! Metadata-preserving text rendering and caret queries (requires `font`).
//!
//! A layout retains its original fontcore data and a read-only paintcore render
//! run. Rendering and queries share the same baseline translation. These APIs
//! do not implement editing, IME, soft wrapping or arbitrary canvas transforms.
//! ```
//! # fn example(engine: &fontcore::FontEngine<'_>, screen: &mut dyn paintcore::canvas::Screen)
//! # -> Result<(), Box<dyn std::error::Error>> {
//! use paintcore::mapped_text::{MappedTextLayout, TextPosition, CaretAffinity};
//! let layout = MappedTextLayout::shape(engine, "fi")?;
//! let placed = layout.placed(100.0, 80.0)?;
//! placed.draw(screen, 0xff000000)?;
//! let caret = placed.hit_test(108.0, 80.0)?;
//! let positions = placed.caret_positions(TextPosition::new(1, CaretAffinity::Downstream))?;
//! # let _ = (caret, positions);
//! # Ok(()) }
//! ```
//!
//! UTF-8 positions, affinity, approximation and Unsupported errors are inherited
//! from fontcore. Source envelopes are not exact scalar causality.
use crate::{
    path::{self, GlyphRun},
    prelude::Screen,
};
pub use fontcore::{
    BidiBaseDirection, CaretAffinity, CaretQuality, GlyphSource, LineBreakKind, TextPosition,
    WrapMode,
};
use std::io::{Error, ErrorKind};

/// The original layout, retained without flattening its source metadata.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum TextLayoutSource {
    Single(fontcore::ShapedText),
    HardLines(fontcore::HardLineLayout),
    WrappedLines(fontcore::WrappedLineLayout),
    Bidi(fontcore::BidiParagraphLayout),
    VerticalMixed(fontcore::VerticalMappedLayout),
}

/// A caret in screen coordinates. Line/group identity is available where relevant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextCaret {
    position: TextPosition,
    x: f32,
    y: f32,
    quality: CaretQuality,
    line_index: Option<usize>,
    group_index: Option<usize>,
}
impl TextCaret {
    pub fn text_position(self) -> TextPosition {
        self.position
    }
    pub fn x(self) -> f32 {
        self.x
    }
    pub fn y(self) -> f32 {
        self.y
    }
    pub fn quality(self) -> CaretQuality {
        self.quality
    }
    pub fn line_index(self) -> Option<usize> {
        self.line_index
    }
    pub fn group_index(self) -> Option<usize> {
        self.group_index
    }
}

/// Immutable render data and its original source mappings. Conversion is done
/// once, not on every draw. No additional rotation is applied to mixed vertical
/// glyphs: fontcore has already transformed their outlines and positions.
#[derive(Clone)]
pub struct MappedTextLayout {
    source: TextLayoutSource,
    glyphs: RenderGlyphs,
    single_carets: Option<fontcore::CaretLayout>,
}
impl MappedTextLayout {
    pub fn from_shaped(shaped: fontcore::ShapedText) -> Result<Self, Error> {
        let carets = fontcore::CaretLayout::new(&shaped)?;
        let mut glyphs = RenderGlyphs::default();
        glyphs.append_shaped(&shaped, 0.0, 0.0);
        Ok(Self {
            glyphs,
            source: TextLayoutSource::Single(shaped),
            single_carets: Some(carets),
        })
    }
    pub fn from_hard_lines(layout: fontcore::HardLineLayout) -> Self {
        let mut glyphs = RenderGlyphs::default();
        for line in layout.lines() {
            glyphs.append_shaped(line.shaped(), line.origin_x(), line.origin_y());
        }
        Self {
            source: TextLayoutSource::HardLines(layout),
            glyphs,
            single_carets: None,
        }
    }
    pub fn from_wrapped_lines(layout: fontcore::WrappedLineLayout) -> Self {
        let mut glyphs = RenderGlyphs::default();
        for line in layout.lines() {
            glyphs.append_shaped(line.shaped(), line.origin_x(), line.origin_y());
        }
        Self {
            source: TextLayoutSource::WrappedLines(layout),
            glyphs,
            single_carets: None,
        }
    }
    pub fn from_bidi(layout: fontcore::BidiParagraphLayout) -> Self {
        let mut glyphs = RenderGlyphs::default();
        for line in layout.lines() {
            for run in line.visual_runs() {
                glyphs.append_shaped(run.shaped(), run.origin_x(), run.origin_y());
            }
        }
        Self {
            source: TextLayoutSource::Bidi(layout),
            glyphs,
            single_carets: None,
        }
    }
    pub fn from_vertical_mixed(layout: fontcore::VerticalMappedLayout) -> Self {
        Self {
            glyphs: RenderGlyphs {
                run: layout.glyph_run().clone().into(),
                #[cfg(feature = "svg-font")]
                transforms: path::collect_svg_transforms(layout.glyph_run(), |g, l| {
                    layout.svg_layer_transform(g, l)
                }),
            },
            source: TextLayoutSource::VerticalMixed(layout),
            single_carets: None,
        }
    }
    pub fn shape(engine: &fontcore::FontEngine<'_>, text: &str) -> Result<Self, Error> {
        Self::from_shaped(engine.shape_mapped(text)?)
    }
    /// Single-direction family fallback; provenance is retained in `source()`.
    pub fn shape_family<'a>(
        family: &'a fontcore::FontFamily,
        text: &str,
        options: fontcore::FontOptions<'a>,
    ) -> Result<Self, Error> {
        Self::from_shaped(family.shape_mapped(text, options)?)
    }
    pub fn shape_hard_lines(engine: &fontcore::FontEngine<'_>, text: &str) -> Result<Self, Error> {
        Ok(Self::from_hard_lines(fontcore::HardLineLayout::shape(
            engine, text,
        )?))
    }
    pub fn shape_hard_lines_family<'a>(
        family: &'a fontcore::FontFamily,
        text: &str,
        options: fontcore::FontOptions<'a>,
    ) -> Result<Self, Error> {
        Ok(Self::from_hard_lines(
            fontcore::HardLineLayout::shape_family(family, text, options)?,
        ))
    }
    pub fn shape_hard_lines_composite_ltr(
        composite: &fontcore::CompositeFont<'_>,
        text: &str,
    ) -> Result<Self, Error> {
        Ok(Self::from_hard_lines(
            fontcore::HardLineLayout::shape_composite_ltr(composite, text)?,
        ))
    }
    pub fn shape_wrapped_lines(
        engine: &fontcore::FontEngine<'_>,
        text: &str,
        max_inline_extent: f32,
        wrap_mode: WrapMode,
    ) -> Result<Self, Error> {
        Ok(Self::from_wrapped_lines(
            fontcore::WrappedLineLayout::shape(engine, text, max_inline_extent, wrap_mode)?,
        ))
    }
    pub fn shape_wrapped_lines_family<'a>(
        family: &'a fontcore::FontFamily,
        text: &str,
        options: fontcore::FontOptions<'a>,
        max_inline_extent: f32,
        wrap_mode: WrapMode,
    ) -> Result<Self, Error> {
        Ok(Self::from_wrapped_lines(
            fontcore::WrappedLineLayout::shape_family(
                family,
                text,
                options,
                max_inline_extent,
                wrap_mode,
            )?,
        ))
    }
    pub fn shape_wrapped_lines_composite_ltr(
        composite: &fontcore::CompositeFont<'_>,
        text: &str,
        max_inline_extent: f32,
        wrap_mode: WrapMode,
    ) -> Result<Self, Error> {
        Ok(Self::from_wrapped_lines(
            fontcore::WrappedLineLayout::shape_composite_ltr(
                composite,
                text,
                max_inline_extent,
                wrap_mode,
            )?,
        ))
    }
    pub fn shape_bidi(
        engine: &fontcore::FontEngine<'_>,
        text: &str,
        base: BidiBaseDirection,
    ) -> Result<Self, Error> {
        Ok(Self::from_bidi(fontcore::BidiParagraphLayout::shape(
            engine, text, base,
        )?))
    }
    pub fn shape_vertical_mixed_ltr(
        engine: &fontcore::FontEngine<'_>,
        text: &str,
    ) -> Result<Self, Error> {
        #[cfg(feature = "svg-font")]
        let layout = engine.shape_vertical_mixed_ltr_mapped_with_svg_context(text)?;
        #[cfg(not(feature = "svg-font"))]
        let layout = engine.shape_vertical_mixed_ltr_mapped(text)?;
        Ok(Self::from_vertical_mixed(layout))
    }
    pub fn source(&self) -> &TextLayoutSource {
        &self.source
    }
    pub fn glyph_run(&self) -> &GlyphRun {
        &self.glyphs.run
    }
    pub fn text(&self) -> &str {
        match &self.source {
            TextLayoutSource::Single(x) => x.text(),
            TextLayoutSource::HardLines(x) => x.text(),
            TextLayoutSource::WrappedLines(x) => x.text(),
            TextLayoutSource::Bidi(x) => x.text(),
            TextLayoutSource::VerticalMixed(x) => x.text(),
        }
    }
    /// Place the baseline origin in screen coordinates. This is translation only;
    /// callers with a zoomed/rotated canvas must inverse-transform input first.
    pub fn placed(&self, x: f32, y: f32) -> Result<PlacedText<'_>, Error> {
        finite(x, y)?;
        for glyph in &self.glyphs.run.glyphs {
            finite(glyph.x + x, glyph.y + y)?;
        }
        Ok(PlacedText { layout: self, x, y })
    }
}

/// A borrowed placement guarantees drawing and hit testing use the same origin.
#[derive(Clone, Copy)]
pub struct PlacedText<'a> {
    layout: &'a MappedTextLayout,
    x: f32,
    y: f32,
}
impl PlacedText<'_> {
    pub fn draw(
        &self,
        screen: &mut dyn Screen,
        color: u32,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let glyphs = &self.layout.glyphs;
        #[cfg(feature = "svg-font")]
        {
            path::draw_glyphs_with_svg_transforms(
                screen,
                &glyphs.run,
                &glyphs.transforms,
                self.x,
                self.y,
                color,
            )
        }
        #[cfg(not(feature = "svg-font"))]
        {
            path::draw_glyphs(screen, &glyphs.run, self.x, self.y, color)
        }
    }
    pub fn caret_positions(&self, position: TextPosition) -> Result<Vec<TextCaret>, Error> {
        let carets = match &self.layout.source {
            TextLayoutSource::Single(_) => self
                .layout
                .single_carets
                .as_ref()
                .expect("single layout invariant")
                .caret_positions(position)?
                .into_iter()
                .map(TextCaret::from)
                .collect(),
            TextLayoutSource::HardLines(x) => x
                .caret_positions(position)?
                .into_iter()
                .map(TextCaret::from)
                .collect(),
            TextLayoutSource::WrappedLines(x) => x
                .caret_positions(position)?
                .into_iter()
                .map(TextCaret::from)
                .collect(),
            TextLayoutSource::Bidi(x) => x
                .caret_positions(position)?
                .into_iter()
                .map(TextCaret::from)
                .collect(),
            TextLayoutSource::VerticalMixed(x) => x
                .caret_positions(position)?
                .into_iter()
                .map(TextCaret::from)
                .collect(),
        };
        let carets: Vec<TextCaret> = carets;
        carets.into_iter().map(|c| self.translate(c)).collect()
    }
    /// Nearest caret, not ink containment. Off-layout coordinates clamp according
    /// to fontcore's baseline/inline rules; non-finite or overflowing input fails.
    pub fn hit_test(&self, x: f32, y: f32) -> Result<TextCaret, Error> {
        finite(x, y)?;
        let (x, y) = (x - self.x, y - self.y);
        finite(x, y)?;
        let caret = match &self.layout.source {
            TextLayoutSource::Single(_) => self
                .layout
                .single_carets
                .as_ref()
                .expect("single layout invariant")
                .hit_test(x, y)?
                .into(),
            TextLayoutSource::HardLines(l) => l.hit_test(x, y)?.into(),
            TextLayoutSource::WrappedLines(l) => l.hit_test(x, y)?.into(),
            TextLayoutSource::Bidi(l) => l.hit_test(x, y)?.into(),
            TextLayoutSource::VerticalMixed(l) => l.hit_test(x, y)?.into(),
        };
        self.translate(caret)
    }
    fn translate(&self, mut caret: TextCaret) -> Result<TextCaret, Error> {
        caret.x += self.x;
        caret.y += self.y;
        finite(caret.x, caret.y)?;
        Ok(caret)
    }
}

/// Draws positioned ruby and emphasis marks from a [`fontcore::AnnotatedLineLayout`]
/// translated by `(origin_x, origin_y)`.
pub fn draw_annotated_line_layout(
    screen: &mut dyn Screen,
    annotated: &fontcore::AnnotatedLineLayout,
    origin_x: f32,
    origin_y: f32,
    ruby_color: u32,
    emphasis_color: u32,
) -> Result<(), Box<dyn std::error::Error>> {
    finite(origin_x, origin_y)?;
    let mut prepared: Vec<(GlyphRun, f32, f32, u32)> = Vec::with_capacity(
        annotated.rubies().len()
            + annotated
                .emphases()
                .iter()
                .map(|e| e.placements().len())
                .sum::<usize>(),
    );
    let mut collect_run = |glyph_run: &fontcore::GlyphRun,
                           rel_x: f32,
                           rel_y: f32,
                           color: u32|
     -> Result<(), Box<dyn std::error::Error>> {
        let x = origin_x + rel_x;
        let y = origin_y + rel_y;
        finite(x, y)?;
        let run: GlyphRun = glyph_run.clone().into();
        for glyph in &run.glyphs {
            finite(x + glyph.x, y + glyph.y)?;
            #[cfg(feature = "svg-font")]
            path::prepare_svg_glyph(glyph, None)?;
        }
        prepared.push((run, x, y, color));
        Ok(())
    };

    for ruby in annotated.rubies() {
        collect_run(
            ruby.glyph_run(),
            ruby.origin_x(),
            ruby.origin_y(),
            ruby_color,
        )?;
    }
    for emphasis in annotated.emphases() {
        for placement in emphasis.placements() {
            collect_run(
                placement.glyph_run(),
                placement.origin_x(),
                placement.origin_y(),
                emphasis_color,
            )?;
        }
    }

    for (run, x, y, color) in &prepared {
        path::draw_glyphs(screen, run, *x, *y, *color)?;
    }
    Ok(())
}
fn finite(x: f32, y: f32) -> Result<(), Error> {
    if x.is_finite() && y.is_finite() {
        Ok(())
    } else {
        Err(Error::new(
            ErrorKind::InvalidInput,
            "text coordinates must remain finite",
        ))
    }
}
#[derive(Clone, Default)]
struct RenderGlyphs {
    run: GlyphRun,
    #[cfg(feature = "svg-font")]
    transforms: Vec<Option<path::SvgRenderTransform>>,
}

impl RenderGlyphs {
    fn append_shaped(&mut self, shaped: &fontcore::ShapedText, x: f32, y: f32) {
        let run = shaped.glyph_run();
        #[cfg(feature = "svg-font")]
        self.transforms
            .extend(path::collect_svg_transforms(run, |g, l| {
                let mut matrix = shaped.svg_layer_transform(g, l)?;
                matrix[4] += x;
                matrix[5] += y;
                Some(matrix)
            }));
        self.run
            .glyphs
            .extend(run.glyphs.iter().cloned().map(|mut g| {
                g.x += x;
                g.y += y;
                g.into()
            }));
    }
}
macro_rules! caret_conversion {
    ($ty:ty, $line:expr, $group:expr) => {
        impl From<$ty> for TextCaret {
            fn from(c: $ty) -> Self {
                Self {
                    position: c.text_position(),
                    x: c.x(),
                    y: c.y(),
                    quality: c.quality(),
                    line_index: ($line)(c),
                    group_index: ($group)(c),
                }
            }
        }
    };
}
caret_conversion!(fontcore::CaretPosition, |_| None, |_| None);
caret_conversion!(
    fontcore::LineCaretPosition,
    |c: fontcore::LineCaretPosition| Some(c.line_index()),
    |_| None
);
caret_conversion!(
    fontcore::BidiCaretPosition,
    |c: fontcore::BidiCaretPosition| Some(c.line_index()),
    |_| None
);
caret_conversion!(
    fontcore::VerticalCaretPosition,
    |_| None,
    |c: fontcore::VerticalCaretPosition| Some(c.group_index())
);
