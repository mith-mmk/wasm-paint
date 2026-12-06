type Error = Box<dyn std::error::Error>;

use js_sys::{Array, Reflect};
#[cfg(feature = "font")]
use paintcore::math;
#[cfg(feature = "font")]
use paintcore::path::{
    FontFaceDescriptor, FontFamily, FontOptions, FontStretch, FontStyle, FontWeight, LoadedFont,
    load_font_from_buffer,
};
use paintcore::{path, prelude::*};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use wasm_bindgen::Clamped;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen::prelude::*;
use web_sys::CanvasRenderingContext2d;
use web_sys::HtmlElement;
use web_sys::ImageData;
use wml2::draw::*;

pub(crate) fn write_log(
    str: &str,
    _: Option<VerboseOptions>,
) -> Result<Option<CallbackResponse>, Error> {
    if web_sys::window().is_some() {
        let window = web_sys::window().unwrap();
        if window.document().is_some() {
            let document = window.document().unwrap();
            if document.get_element_by_id("wasm_verbose").is_some() {
                let elmid = document.get_element_by_id("wasm_verbose").unwrap();
                if elmid.dyn_ref::<HtmlElement>().is_some() {
                    let elm = elmid.dyn_ref::<HtmlElement>().unwrap();
                    let mut text = elm.inner_text();
                    text = text + "\n" + str;
                    elm.set_inner_text(&text);
                    return Ok(None);
                }
            }
        }
    }
    log(str);
    Ok(None)
}

pub(crate) fn flush_log() -> Result<Option<CallbackResponse>, Error> {
    if web_sys::window().is_some() {
        let window = web_sys::window().unwrap();
        if window.document().is_some() {
            let document = window.document().unwrap();
            if document.get_element_by_id("wasm_verbose").is_some() {
                let elmid = document.get_element_by_id("wasm_verbose").unwrap();
                if elmid.dyn_ref::<HtmlElement>().is_some() {
                    let elm = elmid.dyn_ref::<HtmlElement>().unwrap();
                    elm.set_inner_text("");
                    return Ok(None);
                }
            }
        }
    }
    Ok(None)
}

fn _rand_u32(range: u32) -> u32 {
    (random() * (range as f64)) as u32
}

#[wasm_bindgen]
extern "C" {
    fn alert(s: &str);
    #[wasm_bindgen(js_namespace = Math)]
    fn random() -> f64;
    #[wasm_bindgen(js_namespace = console)]
    fn log(s: &str);
}

fn js_error(message: &str) -> JsValue {
    JsValue::from_str(message)
}

fn paint_spread(name: &str) -> Result<SpreadMode, JsValue> {
    match name.to_ascii_lowercase().as_str() {
        "pad" => Ok(SpreadMode::Pad),
        "repeat" => Ok(SpreadMode::Repeat),
        "reflect" | "mirror" => Ok(SpreadMode::Reflect),
        _ => Err(js_error("unknown gradient spread")),
    }
}

fn paint_tile_mode(name: &str) -> Result<TileMode, JsValue> {
    match name.to_ascii_lowercase().as_str() {
        "repeat" => Ok(TileMode::Repeat),
        "mirror" | "reflect" => Ok(TileMode::Mirror),
        "clamp" => Ok(TileMode::Clamp),
        "decal" => Ok(TileMode::Decal),
        _ => Err(js_error("unknown pattern tile mode")),
    }
}

fn paint_stops(start: u32, end: u32) -> Vec<ColorStop> {
    vec![
        ColorStop::new(0.0, Color::from_argb_u32(start)),
        ColorStop::new(1.0, Color::from_argb_u32(end)),
    ]
}

#[cfg(feature = "font")]
fn extend_bounds(bounds: &mut Option<paintcore::path::GlyphBounds>, x: f32, y: f32) {
    if let Some(bounds) = bounds.as_mut() {
        bounds.min_x = bounds.min_x.min(x);
        bounds.min_y = bounds.min_y.min(y);
        bounds.max_x = bounds.max_x.max(x);
        bounds.max_y = bounds.max_y.max(y);
    } else {
        *bounds = Some(paintcore::path::GlyphBounds {
            min_x: x,
            min_y: y,
            max_x: x,
            max_y: y,
        });
    }
}

#[cfg(feature = "font")]
fn glyph_run_bounds(run: &path::GlyphRun) -> Option<paintcore::path::GlyphBounds> {
    let mut bounds = None;

    for glyph in &run.glyphs {
        if let Some(glyph_bounds) = glyph.glyph.metrics.bounds {
            extend_bounds(
                &mut bounds,
                glyph_bounds.min_x + glyph.x,
                glyph_bounds.min_y + glyph.y,
            );
            extend_bounds(
                &mut bounds,
                glyph_bounds.max_x + glyph.x,
                glyph_bounds.max_y + glyph.y,
            );
            continue;
        }

        for layer in &glyph.glyph.layers {
            match layer {
                path::GlyphLayer::Path(path) => {
                    for command in &path.commands {
                        match command {
                            path::Command::MoveTo(x, y) | path::Command::Line(x, y) => {
                                extend_bounds(
                                    &mut bounds,
                                    *x + glyph.x + path.offset_x,
                                    *y + glyph.y + path.offset_y,
                                );
                            }
                            path::Command::Bezier((cx, cy), (x, y)) => {
                                extend_bounds(
                                    &mut bounds,
                                    *cx + glyph.x + path.offset_x,
                                    *cy + glyph.y + path.offset_y,
                                );
                                extend_bounds(
                                    &mut bounds,
                                    *x + glyph.x + path.offset_x,
                                    *y + glyph.y + path.offset_y,
                                );
                            }
                            path::Command::CubicBezier((ax, ay), (bx, by), (x, y)) => {
                                extend_bounds(
                                    &mut bounds,
                                    *ax + glyph.x + path.offset_x,
                                    *ay + glyph.y + path.offset_y,
                                );
                                extend_bounds(
                                    &mut bounds,
                                    *bx + glyph.x + path.offset_x,
                                    *by + glyph.y + path.offset_y,
                                );
                                extend_bounds(
                                    &mut bounds,
                                    *x + glyph.x + path.offset_x,
                                    *y + glyph.y + path.offset_y,
                                );
                            }
                            path::Command::Close => {}
                        }
                    }
                }
                path::GlyphLayer::Raster(raster) => {
                    let width = raster.width.unwrap_or(0) as f32;
                    let height = raster.height.unwrap_or(0) as f32;
                    extend_bounds(
                        &mut bounds,
                        glyph.x + raster.offset_x,
                        glyph.y + raster.offset_y,
                    );
                    extend_bounds(
                        &mut bounds,
                        glyph.x + raster.offset_x + width,
                        glyph.y + raster.offset_y + height,
                    );
                }
                #[cfg(feature = "svg-font")]
                path::GlyphLayer::Svg(svg) => {
                    extend_bounds(&mut bounds, glyph.x + svg.offset_x, glyph.y + svg.offset_y);
                    extend_bounds(
                        &mut bounds,
                        glyph.x + svg.offset_x + svg.width,
                        glyph.y + svg.offset_y + svg.height,
                    );
                }
            }
        }
    }

    bounds
}

#[cfg(feature = "font")]
enum TextFlowLayout {
    Plain(path::GlyphRun),
    #[cfg(feature = "svg-font")]
    Svg(path::SvgTextRun),
}
#[cfg(feature = "font")]
impl TextFlowLayout {
    fn glyph_run(&self) -> &path::GlyphRun {
        match self {
            Self::Plain(run) => run,
            #[cfg(feature = "svg-font")]
            Self::Svg(run) => run.glyph_run(),
        }
    }

    fn draw(&self, layer: &mut Layer, x: f32, y: f32, color: u32) -> Result<(), Error> {
        match self {
            Self::Plain(run) => path::draw_glyphs(layer, run, x, y, color),
            #[cfg(feature = "svg-font")]
            Self::Svg(run) => run.draw(layer, x, y, color),
        }
    }
}

#[cfg(feature = "font")]
fn format_glyph_run_bounds(run: &path::GlyphRun) -> String {
    if let Some(bounds) = glyph_run_bounds(run) {
        format!(
            "glyphs={} bounds=({:.2},{:.2})-({:.2},{:.2}) size=({:.2}x{:.2})",
            run.glyphs.len(),
            bounds.min_x,
            bounds.min_y,
            bounds.max_x,
            bounds.max_y,
            bounds.max_x - bounds.min_x,
            bounds.max_y - bounds.min_y,
        )
    } else {
        format!("glyphs={} bounds=none", run.glyphs.len())
    }
}

#[cfg(feature = "font")]
fn parse_font_style(style: Option<&str>) -> Result<FontStyle, JsValue> {
    match style
        .unwrap_or("normal")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "normal" => Ok(FontStyle::Normal),
        "italic" => Ok(FontStyle::Italic),
        "oblique" => Ok(FontStyle::Oblique),
        other => Err(js_error(&format!(
            "unsupported font style '{}'; expected normal, italic, or oblique",
            other
        ))),
    }
}

fn normalize_path_text(commands: &str) -> String {
    let mut normalized = String::with_capacity(commands.len() * 2);
    let mut prev = None;

    for ch in commands.chars() {
        match ch {
            ',' => normalized.push(' '),
            'A'..='Z' | 'a'..='z' => {
                normalized.push(' ');
                normalized.push(ch);
                normalized.push(' ');
            }
            '-' | '+' => {
                let split =
                    matches!(prev, Some('0'..='9' | '.')) && !matches!(prev, Some('e' | 'E'));
                if split {
                    normalized.push(' ');
                }
                normalized.push(ch);
            }
            _ => normalized.push(ch),
        }
        prev = Some(ch);
    }

    normalized
}

fn parse_number<'a, I>(tokens: &mut I, command: &str) -> Result<f32, String>
where
    I: Iterator<Item = &'a str>,
{
    let token = tokens
        .next()
        .ok_or_else(|| format!("missing numeric argument for path command {}", command))?;

    token.parse::<f32>().map_err(|_| {
        format!(
            "invalid numeric argument '{}' for path command {}",
            token, command
        )
    })
}

fn parse_path_commands(commands: &str) -> Result<Vec<path::Command>, String> {
    let normalized = normalize_path_text(commands);
    let mut tokens = normalized.split_whitespace();
    let mut parsed = Vec::new();
    let mut current_point = (0.0_f32, 0.0_f32);
    let mut start_point = (0.0_f32, 0.0_f32);
    let mut last_quad_control = None;

    while let Some(command) = tokens.next() {
        match command {
            "M" | "m" => {
                let mut x = parse_number(&mut tokens, command)?;
                let mut y = parse_number(&mut tokens, command)?;
                if command == "m" {
                    x += current_point.0;
                    y += current_point.1;
                }
                current_point = (x, y);
                start_point = current_point;
                parsed.push(path::Command::MoveTo(x, y));
                last_quad_control = None;
            }
            "L" | "l" => {
                let mut x = parse_number(&mut tokens, command)?;
                let mut y = parse_number(&mut tokens, command)?;
                if command == "l" {
                    x += current_point.0;
                    y += current_point.1;
                }
                current_point = (x, y);
                parsed.push(path::Command::Line(x, y));
                last_quad_control = None;
            }
            "C" | "c" => {
                let mut cx1 = parse_number(&mut tokens, command)?;
                let mut cy1 = parse_number(&mut tokens, command)?;
                let mut cx2 = parse_number(&mut tokens, command)?;
                let mut cy2 = parse_number(&mut tokens, command)?;
                let mut ex = parse_number(&mut tokens, command)?;
                let mut ey = parse_number(&mut tokens, command)?;
                if command == "c" {
                    cx1 += current_point.0;
                    cy1 += current_point.1;
                    cx2 += current_point.0;
                    cy2 += current_point.1;
                    ex += current_point.0;
                    ey += current_point.1;
                }
                current_point = (ex, ey);
                parsed.push(path::Command::CubicBezier((cx1, cy1), (cx2, cy2), (ex, ey)));
                last_quad_control = None;
            }
            "Q" | "q" => {
                let mut cx = parse_number(&mut tokens, command)?;
                let mut cy = parse_number(&mut tokens, command)?;
                let mut ex = parse_number(&mut tokens, command)?;
                let mut ey = parse_number(&mut tokens, command)?;
                if command == "q" {
                    cx += current_point.0;
                    cy += current_point.1;
                    ex += current_point.0;
                    ey += current_point.1;
                }
                current_point = (ex, ey);
                last_quad_control = Some((cx, cy));
                parsed.push(path::Command::Bezier((cx, cy), (ex, ey)));
            }
            "T" | "t" => {
                let mut ex = parse_number(&mut tokens, command)?;
                let mut ey = parse_number(&mut tokens, command)?;
                if command == "t" {
                    ex += current_point.0;
                    ey += current_point.1;
                }
                let (cx, cy) = if let Some((px, py)) = last_quad_control {
                    (
                        current_point.0 + (current_point.0 - px),
                        current_point.1 + (current_point.1 - py),
                    )
                } else {
                    current_point
                };
                current_point = (ex, ey);
                last_quad_control = Some((cx, cy));
                parsed.push(path::Command::Bezier((cx, cy), (ex, ey)));
            }
            "Z" | "z" => {
                current_point = start_point;
                last_quad_control = None;
                parsed.push(path::Command::Close);
            }
            _ => {
                return Err(format!("unsupported path command '{}'", command));
            }
        }
    }

    Ok(parsed)
}

fn js_get(target: &JsValue, key: &str) -> Result<JsValue, JsValue> {
    Reflect::get(target, &JsValue::from_str(key))
        .map_err(|_| js_error(&format!("failed to read property '{}'", key)))
}

fn js_get_optional_f32(target: &JsValue, key: &str) -> Result<Option<f32>, JsValue> {
    let value = js_get(target, key)?;
    if value.is_null() || value.is_undefined() {
        return Ok(None);
    }
    value
        .as_f64()
        .map(|value| value as f32)
        .ok_or_else(|| js_error(&format!("property '{}' must be a number", key)))
        .map(Some)
}

fn js_get_optional_u32(target: &JsValue, key: &str) -> Result<Option<u32>, JsValue> {
    let value = js_get(target, key)?;
    if value.is_null() || value.is_undefined() {
        return Ok(None);
    }
    value
        .as_f64()
        .map(|value| value as u32)
        .ok_or_else(|| js_error(&format!("property '{}' must be a number", key)))
        .map(Some)
}

fn js_get_optional_string(target: &JsValue, key: &str) -> Result<Option<String>, JsValue> {
    let value = js_get(target, key)?;
    if value.is_null() || value.is_undefined() {
        return Ok(None);
    }
    value
        .as_string()
        .ok_or_else(|| js_error(&format!("property '{}' must be a string", key)))
        .map(Some)
}

fn parse_js_layer(layer: &JsValue) -> Result<path::GlyphLayer, JsValue> {
    let commands = js_get_optional_string(layer, "commands")?
        .or_else(|| js_get_optional_string(layer, "path").ok().flatten())
        .ok_or_else(|| js_error("glyph layer.commands is required"))?;

    let fill_rule = match js_get_optional_string(layer, "fillRule")?.as_deref() {
        Some("evenodd") | Some("even-odd") => path::FillRule::EvenOdd,
        _ => path::FillRule::NonZero,
    };
    let paint = match js_get_optional_u32(layer, "color")? {
        Some(color) => path::GlyphPaint::Solid(color),
        None => path::GlyphPaint::CurrentColor,
    };
    let offset_x = js_get_optional_f32(layer, "offsetX")?.unwrap_or(0.0);
    let offset_y = js_get_optional_f32(layer, "offsetY")?.unwrap_or(0.0);

    let commands = parse_path_commands(&commands)
        .map_err(|error| js_error(&format!("invalid path layer: {}", error)))?;

    Ok(path::GlyphLayer::Path(path::PathGlyphLayer {
        commands,
        clip_commands: Vec::new(),
        paint,
        paint_mode: path::PathPaintMode::Fill,
        fill_rule,
        stroke_width: 1.0,
        offset_x,
        offset_y,
    }))
}

fn parse_js_glyph(glyph: &JsValue) -> Result<path::PositionedGlyph, JsValue> {
    if let Some(commands) = glyph.as_string() {
        let layer = path::GlyphLayer::Path(path::PathGlyphLayer::new(
            parse_path_commands(&commands)
                .map_err(|error| js_error(&format!("invalid glyph path: {}", error)))?,
            path::GlyphPaint::CurrentColor,
        ));
        return Ok(path::PositionedGlyph::new(
            path::Glyph::new(vec![layer]),
            0.0,
            0.0,
        ));
    }

    let x = js_get_optional_f32(glyph, "x")?.unwrap_or(0.0);
    let y = js_get_optional_f32(glyph, "y")?.unwrap_or(0.0);
    let layers_value = js_get(glyph, "layers")?;

    let layers = if layers_value.is_null() || layers_value.is_undefined() {
        vec![parse_js_layer(glyph)?]
    } else {
        Array::from(&layers_value)
            .iter()
            .map(|layer| parse_js_layer(&layer))
            .collect::<Result<Vec<_>, _>>()?
    };

    Ok(path::PositionedGlyph::new(path::Glyph::new(layers), x, y))
}

fn parse_js_glyph_run(glyphs: &Array) -> Result<path::GlyphRun, JsValue> {
    let glyphs = glyphs
        .iter()
        .map(|glyph| parse_js_glyph(&glyph))
        .collect::<Result<Vec<_>, _>>()?;

    Ok(path::GlyphRun::new(glyphs))
}

/*
 * If you use Struct in Vec,you happen bollow error for function call multiple same Sturct.
 *
 * It is specification of Rust,
 *
 * ex1) let result = foo(s[0] ,s[0] ); -> borrow error
 * ex2) let result = foo(s[i] ,s[j] ); -> borrow error
 *
 * Workaround:
 *
 * Wrap Arc(Rc) + Mutex or RWLock
 *
 * 解説：
 * StructをVecに保存した場合、複数の同じ構造体をわたす、関数を呼び出すときにborrowエラーが発生する。
 * Rustの仕様である。Rustは同時参照を認めていないので、特定出来ない場合コンパイラがエラーを出す。
 *
 * 例1）let result = foo(s[0] ,s[0] ); はborrowエラーになる
 * 例2）let result = foo(s[i] ,s[j] ); はborrowエラーになる i==jになる可能性があるかららしい。
 *
 * 回避するにはArcでラップする。書き換える場合(mut)は、その前にMutexやRWLockでラップする。
 * なお、このアプリケーションはマルチスレッドではないのでLock Errorが出る可能性が低いので特にチェックしていない。
 * （先に弾いている）
 * そもそもwasm_bindgen 0.3はマルチスレッドに対応していない。
 *
 * borrow エラー対策はいくつかあり
 * 　- 参照するだけなら、構造体を丸ごとコピーしてしまえば良い。コストが低い場合はこれで処理している（Arcでラップする方が重い）
 * 　- 処理順を入れかえるだけでも回避出来る場合がある
 *
 * ちなみにArcから構造体を取り出す方法が面倒すぎる。Rustのサンプル読んでも解りにくい。
 *
 */

#[wasm_bindgen]
pub struct Universe {
    canvas: Canvas,
    on_worker: bool,
    //    input_buffer: Vec<u8>,
    append_canvas: Vec<Arc<RwLock<Canvas>>>,
    //    #[cfg(target="web")]
    ctx: Option<CanvasRenderingContext2d>,
    ctx2: Option<CanvasRenderingContext2d>,
    affine: Affine,
    tmp_canvas: Option<(Canvas, Option<InterpolationAlgorithm>, ImageAlign)>,
    masks: HashMap<u32, Mask>,
    next_mask_id: u32,
    brushes: HashMap<u32, BrushStroke>,
    next_brush_id: u32,
    #[cfg(feature = "font")]
    font: Option<LoadedFont>,
    #[cfg(feature = "font")]
    font_family: Option<FontFamily>,
}

#[wasm_bindgen]
impl Universe {
    #[wasm_bindgen(constructor)]
    pub fn new(width: u32, height: u32) -> Universe {
        let mut canvas = Canvas::new(width, height);
        let pen = Pen::new(
            9,
            9,
            vec![
                0x00, 0x00, 0x00, 0x3f, 0x7f, 0x3f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x7f, 0xff,
                0x7f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x7f, 0xff, 0x7f, 0x00, 0x00, 0x00, 0x3f,
                0x7f, 0x7f, 0x7f, 0x7f, 0xff, 0x7f, 0x7f, 0x3f, 0x7f, 0xff, 0xff, 0xff, 0xff, 0xff,
                0xff, 0xff, 0x7f, 0x3f, 0x7f, 0x7f, 0x7f, 0x7f, 0x7f, 0x7f, 0x7f, 0x3f, 0x00, 0x00,
                0x00, 0x00, 0x7f, 0x7f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x7f, 0x7f, 0x00,
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x7f, 0x3f, 0x00, 0x00, 0x00,
            ],
        );

        canvas.set_pen(pen);
        let _ = canvas.add_layer("main".to_string(), width, height, 0, 0);
        canvas.set_current("main".to_string());
        Universe {
            canvas,
            on_worker: false,
            //            input_buffer: Vec::new(),
            append_canvas: Vec::new(),
            //           #[cfg(target="web")]
            ctx: None,
            ctx2: None,
            affine: Affine::new(),
            tmp_canvas: None,
            masks: HashMap::new(),
            next_mask_id: 1,
            brushes: HashMap::new(),
            next_brush_id: 1,
            #[cfg(feature = "font")]
            font: None,
            #[cfg(feature = "font")]
            font_family: None,
        }
    }

    #[wasm_bindgen(js_name = newOnWorker)]
    pub fn new_on_worker(width: u32, height: u32) -> Universe {
        let mut universe = Self::new(width, height);
        universe.on_worker = true;
        universe
    }

    #[wasm_bindgen(js_name = appendCanvas)]
    pub fn append_canvas(&mut self, width: u32, height: u32) -> usize {
        let canvas = Canvas::new(width, height);
        self.append_canvas.push(Arc::new(RwLock::new(canvas)));
        self.append_canvas.len()
    }

    /* Wrappers */
    fn layer_mut(&mut self) -> &mut Layer {
        self.canvas.layer_mut(self.canvas.current()).unwrap()
    }

    fn store_mask(&mut self, mask: Mask) -> u32 {
        let id = self.next_mask_id;
        self.next_mask_id = self.next_mask_id.wrapping_add(1).max(1);
        self.masks.insert(id, mask);
        id
    }

    fn brush_sample_with_paint(
        &mut self,
        brush_id: u32,
        sample: StrokeSample,
        paint: &Paint,
    ) -> Result<u32, JsValue> {
        self.brush_sample_with_options(
            brush_id,
            sample,
            paint,
            paintcore::composite::DrawOptions::default(),
        )
    }

    fn brush_sample_with_options(
        &mut self,
        brush_id: u32,
        sample: StrokeSample,
        paint: &Paint,
        options: paintcore::composite::DrawOptions<'_>,
    ) -> Result<u32, JsValue> {
        let mut brush = self
            .brushes
            .remove(&brush_id)
            .ok_or_else(|| js_error("unknown brush"))?;
        let count = brush.draw_sample(self.layer_mut(), sample, paint, options);
        self.brushes.insert(brush_id, brush);
        Ok(count as u32)
    }

    #[wasm_bindgen(js_name = setEnable)]
    pub fn set_enable(&mut self, label: String) {
        let _ = self.canvas.set_enable(label);
    }

    #[wasm_bindgen(js_name = setLayerAlpha)]
    pub fn set_layer_alpha(&mut self, label: String, alpha: u8) {
        let _ = self.canvas.set_layer_alpha(label, alpha);
    }

    #[wasm_bindgen(js_name = getLayerAlpha)]
    pub fn layer_alpha(&mut self, label: String) -> u8 {
        let r = self.canvas.get_layer_alpha(label);
        if let Ok(alpha) = r {
            alpha.unwrap_or(0xff)
        } else {
            0
        }
    }

    #[wasm_bindgen(js_name = setDisable)]
    pub fn set_disable(&mut self, label: String) {
        let _ = self.canvas.set_disable(label);
    }

    #[wasm_bindgen(js_name = getEnable)]
    pub fn enable(&self, label: String) -> bool {
        let r = self.canvas.enable(label);
        r.unwrap_or_default()
    }

    #[wasm_bindgen(js_name = setCurrentLayer)]
    pub fn set_current(&mut self, label: String) -> String {
        let prev = &self.canvas.current();
        self.canvas.set_current(label);
        prev.to_string()
    }

    #[wasm_bindgen(js_name = setPos)]
    pub fn set_pos(&mut self, label: String, x: i32, y: i32) {
        self.canvas.set_pos(label, x, y);
    }

    pub fn clear(&mut self, color: u32) {
        self.canvas.set_buckground_color(color);
        self.canvas.clear();
    }

    #[wasm_bindgen(js_name = clearLayer)]
    pub fn clear_layer(&mut self, label: String) {
        let _ = self.canvas.clear_layer(label);
    }

    #[wasm_bindgen(js_name = deleteLayer)]
    pub fn delete_layer(&mut self, label: String) -> Result<(), JsValue> {
        if label == "main" {
            return Err(js_error("the main layer cannot be deleted"));
        }
        if self.canvas.layer(label.clone()).is_none() {
            return Err(js_error("unknown layer"));
        }
        let was_current = self.canvas.current() == label;
        self.canvas.delete_layer(label);
        if was_current {
            self.canvas.set_current("main".to_string());
        }
        Ok(())
    }

    #[wasm_bindgen(js_name = moveLayer)]
    pub fn move_layer(&mut self, label: String, direction: String) -> Result<bool, JsValue> {
        let direction = match direction.as_str() {
            "up" => 1,
            "down" => -1,
            _ => return Err(js_error("layer move direction must be 'up' or 'down'")),
        };
        self.canvas
            .move_layer(label, direction)
            .map_err(|error| js_error(&error.to_string()))
    }

    #[wasm_bindgen(js_name = getLayerImageData)]
    pub fn get_layer_image_data(&mut self, label: String) -> Result<ImageData, JsValue> {
        let layer = self
            .canvas
            .layer(label)
            .ok_or_else(|| js_error("unknown layer"))?;
        ImageData::new_with_u8_clamped_array_and_sh(
            Clamped(layer.buffer()),
            layer.width(),
            layer.height(),
        )
    }

    #[wasm_bindgen(js_name = setLayerImageData)]
    pub fn set_layer_image_data(
        &mut self,
        label: String,
        pixels: Clamped<Vec<u8>>,
    ) -> Result<(), JsValue> {
        let layer = self
            .canvas
            .layer_mut(label)
            .ok_or_else(|| js_error("unknown layer"))?;
        if pixels.0.len() != layer.buffer().len() {
            return Err(js_error("layer image data has an invalid size"));
        }
        layer.buffer_mut().copy_from_slice(&pixels.0);
        Ok(())
    }

    #[wasm_bindgen(js_name = layersLength)]
    pub fn layers_len(&self) -> usize {
        self.canvas.layers_len()
    }

    #[wasm_bindgen(js_name = clearSelectCanvas)]
    pub fn clear_with_number(&mut self, number: i32) {
        if number > self.append_canvas.len() as i32 {
            return;
        }
        if number == 0 {
            self.clear(0xcccccc);
        }
        let number = (number - 1_i32) as u32;
        self.append_canvas[number as usize]
            .as_ref()
            .write()
            .unwrap()
            .set_buckground_color(0);
        self.append_canvas[number as usize]
            .as_ref()
            .write()
            .unwrap()
            .clear();
    }

    #[wasm_bindgen(js_name = pointAntialias)]
    pub fn point_antialias(&mut self, x: f32, y: f32, color: u32, alpha: u8) {
        point_antialias(self.layer_mut(), x, y, color, alpha, 1.0);
    }

    #[wasm_bindgen(js_name = pointWithPen)]
    pub fn point_with_pen(&mut self, x: f32, y: f32, color: u32) {
        //        point_pen(&mut self.canvas,x as i32,y as i32,color);
        let pen = self.canvas.pen();
        point_with_pen(self.layer_mut(), x as i32, y as i32, color, &pen);
    }

    pub fn line(&mut self, sx: i32, sy: i32, ex: i32, ey: i32, color: u32) {
        line(self.layer_mut(), sx, sy, ex, ey, color);
    }

    #[wasm_bindgen(js_name = lineAntialias)]
    pub fn line_antialias(&mut self, sx: f32, sy: f32, ex: f32, ey: f32, color: u32) {
        line_antialias(self.layer_mut(), sx, sy, ex, ey, color, 0xff, 1.0);
    }

    #[wasm_bindgen(js_name = lineWithPen)]
    pub fn line_with_pen(&mut self, sx: i32, sy: i32, ey: i32, ex: i32, color: u32) {
        line_pen(&mut self.canvas, sx, sy, ex, ey, color);
    }

    pub fn rect(&mut self, sx: i32, sy: i32, ey: i32, ex: i32, color: u32) {
        rect(self.layer_mut(), sx, sy, ex, ey, color);
    }

    #[wasm_bindgen(js_name = fillRectComposite)]
    pub fn fill_rect_composite(
        &mut self,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        argb: u32,
        opacity: f32,
        blend_mode: String,
    ) -> Result<(), JsValue> {
        let blend_mode =
            BlendMode::from_name(&blend_mode).ok_or_else(|| js_error("unknown blend mode"))?;
        fill_rect_with_options(
            self.layer_mut(),
            x,
            y,
            width,
            height,
            Color::from_argb_u32(argb),
            paintcore::composite::DrawOptions {
                opacity,
                blend_mode,
                ..paintcore::composite::DrawOptions::default()
            },
        );
        Ok(())
    }

    #[wasm_bindgen(js_name = fillLinearGradientRect)]
    pub fn fill_linear_gradient_rect(
        &mut self,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        start_x: f32,
        start_y: f32,
        end_x: f32,
        end_y: f32,
        start_argb: u32,
        end_argb: u32,
        spread: String,
        linear_rgb: bool,
    ) -> Result<(), JsValue> {
        let paint = Paint::LinearGradient(LinearGradient {
            start: (start_x, start_y),
            end: (end_x, end_y),
            stops: paint_stops(start_argb, end_argb),
            spread: paint_spread(&spread)?,
            units: PaintUnits::UserSpaceOnUse,
            transform: PaintTransform::IDENTITY,
            interpolation: if linear_rgb {
                GradientInterpolation::LinearSrgb
            } else {
                GradientInterpolation::Srgb
            },
        });
        fill_paint_rect(
            self.layer_mut(),
            x,
            y,
            width,
            height,
            &paint,
            paintcore::composite::DrawOptions::default(),
        );
        Ok(())
    }

    #[wasm_bindgen(js_name = fillRadialGradientRect)]
    pub fn fill_radial_gradient_rect(
        &mut self,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        center_x: f32,
        center_y: f32,
        radius: f32,
        start_argb: u32,
        end_argb: u32,
        spread: String,
    ) -> Result<(), JsValue> {
        let paint = Paint::RadialGradient(RadialGradient {
            center: (center_x, center_y),
            radius,
            focal: (center_x, center_y),
            focal_radius: 0.0,
            stops: paint_stops(start_argb, end_argb),
            spread: paint_spread(&spread)?,
            units: PaintUnits::UserSpaceOnUse,
            transform: PaintTransform::IDENTITY,
            interpolation: GradientInterpolation::Srgb,
        });
        fill_paint_rect(
            self.layer_mut(),
            x,
            y,
            width,
            height,
            &paint,
            paintcore::composite::DrawOptions::default(),
        );
        Ok(())
    }

    #[wasm_bindgen(js_name = fillSweepGradientRect)]
    pub fn fill_sweep_gradient_rect(
        &mut self,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        center_x: f32,
        center_y: f32,
        start_angle: f32,
        end_angle: f32,
        start_argb: u32,
        end_argb: u32,
        spread: String,
    ) -> Result<(), JsValue> {
        let paint = Paint::SweepGradient(SweepGradient {
            center: (center_x, center_y),
            start_angle,
            end_angle,
            stops: paint_stops(start_argb, end_argb),
            spread: paint_spread(&spread)?,
            units: PaintUnits::UserSpaceOnUse,
            transform: PaintTransform::IDENTITY,
            interpolation: GradientInterpolation::Srgb,
        });
        fill_paint_rect(
            self.layer_mut(),
            x,
            y,
            width,
            height,
            &paint,
            paintcore::composite::DrawOptions::default(),
        );
        Ok(())
    }

    #[wasm_bindgen(js_name = fillPatternRect)]
    pub fn fill_pattern_rect(
        &mut self,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        pattern_width: u32,
        pattern_height: u32,
        pixels: Vec<u8>,
        tile_x: String,
        tile_y: String,
        sampling: String,
        scale_x: f32,
        scale_y: f32,
        offset_x: f32,
        offset_y: f32,
    ) -> Result<(), JsValue> {
        let sampling = match sampling.to_ascii_lowercase().as_str() {
            "nearest" => SamplingMode::Nearest,
            "bilinear" => SamplingMode::Bilinear,
            _ => return Err(js_error("unknown pattern sampling mode")),
        };
        let image = PatternImage::new(pattern_width, pattern_height, pixels)
            .map_err(|error| js_error(&error.to_string()))?;
        let paint = Paint::Pattern(Pattern {
            image,
            tile_x: paint_tile_mode(&tile_x)?,
            tile_y: paint_tile_mode(&tile_y)?,
            sampling,
            transform: PaintTransform::new([scale_x, 0.0, 0.0, scale_y, offset_x, offset_y]),
        });
        fill_paint_rect(
            self.layer_mut(),
            x,
            y,
            width,
            height,
            &paint,
            paintcore::composite::DrawOptions::default(),
        );
        Ok(())
    }

    #[wasm_bindgen(js_name = createRectMask)]
    pub fn create_rect_mask(&mut self, x: i32, y: i32, width: u32, height: u32) -> u32 {
        self.store_mask(Mask::from_rect(
            self.canvas.width(),
            self.canvas.height(),
            x,
            y,
            width,
            height,
        ))
    }

    /// Fills the connected region on the selected layer. Returns whether any pixels changed.
    #[wasm_bindgen(js_name = floodFill)]
    pub fn flood_fill(
        &mut self,
        x: i32,
        y: i32,
        tolerance: u8,
        compare_alpha: bool,
        eight_connected: bool,
        argb: u32,
    ) -> bool {
        let options = FloodOptions {
            tolerance,
            color_mode: if compare_alpha {
                FloodColorMode::Rgba
            } else {
                FloodColorMode::Rgb
            },
            connectivity: if eight_connected {
                FloodConnectivity::Eight
            } else {
                FloodConnectivity::Four
            },
            ..FloodOptions::default()
        };
        let mask = flood_mask(self.layer_mut(), x, y, options);
        let color = Color::from_argb_u32(argb);
        let changed = self
            .layer_mut()
            .buffer()
            .chunks_exact(4)
            .zip(mask.coverage())
            .any(|(pixel, &coverage)| {
                coverage != 0
                    && (color.alpha != u8::MAX
                        || pixel[0] != color.red
                        || pixel[1] != color.green
                        || pixel[2] != color.blue
                        || pixel[3] != color.alpha)
            });
        if !changed {
            return false;
        }

        fill_mask(
            self.layer_mut(),
            &mask,
            0,
            0,
            &Paint::Solid(color),
            paintcore::composite::DrawOptions::default(),
        );
        true
    }

    #[wasm_bindgen(js_name = createFloodMask)]
    pub fn create_flood_mask(
        &mut self,
        x: i32,
        y: i32,
        tolerance: u8,
        compare_alpha: bool,
        eight_connected: bool,
    ) -> u32 {
        self.create_flood_mask_with_gap(x, y, tolerance, compare_alpha, eight_connected, 0)
    }

    #[wasm_bindgen(js_name = floodFillWithGap)]
    pub fn flood_fill_with_gap(
        &mut self,
        x: i32,
        y: i32,
        tolerance: u8,
        compare_alpha: bool,
        eight_connected: bool,
        gap_closing: u32,
        argb: u32,
    ) -> bool {
        let options = FloodOptions {
            tolerance,
            color_mode: if compare_alpha {
                FloodColorMode::Rgba
            } else {
                FloodColorMode::Rgb
            },
            connectivity: if eight_connected {
                FloodConnectivity::Eight
            } else {
                FloodConnectivity::Four
            },
            gap_closing,
        };
        let mask = flood_mask(self.layer_mut(), x, y, options);
        let color = Color::from_argb_u32(argb);
        let changed = self
            .layer_mut()
            .buffer()
            .chunks_exact(4)
            .zip(mask.coverage())
            .any(|(pixel, &coverage)| {
                coverage != 0
                    && (color.alpha != u8::MAX
                        || pixel[0] != color.red
                        || pixel[1] != color.green
                        || pixel[2] != color.blue
                        || pixel[3] != color.alpha)
            });
        if !changed {
            return false;
        }
        fill_mask(
            self.layer_mut(),
            &mask,
            0,
            0,
            &Paint::Solid(color),
            paintcore::composite::DrawOptions::default(),
        );
        true
    }

    #[wasm_bindgen(js_name = createFloodMaskWithGap)]
    pub fn create_flood_mask_with_gap(
        &mut self,
        x: i32,
        y: i32,
        tolerance: u8,
        compare_alpha: bool,
        eight_connected: bool,
        gap_closing: u32,
    ) -> u32 {
        let options = FloodOptions {
            tolerance,
            color_mode: if compare_alpha {
                FloodColorMode::Rgba
            } else {
                FloodColorMode::Rgb
            },
            connectivity: if eight_connected {
                FloodConnectivity::Eight
            } else {
                FloodConnectivity::Four
            },
            gap_closing,
        };
        let mask = flood_mask(self.layer_mut(), x, y, options);
        self.store_mask(mask)
    }

    #[wasm_bindgen(js_name = createCanvasFloodMask)]
    pub fn create_canvas_flood_mask(
        &mut self,
        x: i32,
        y: i32,
        tolerance: u8,
        compare_alpha: bool,
        eight_connected: bool,
        gap_closing: u32,
    ) -> u32 {
        let options = FloodOptions {
            tolerance,
            color_mode: if compare_alpha {
                FloodColorMode::Rgba
            } else {
                FloodColorMode::Rgb
            },
            connectivity: if eight_connected {
                FloodConnectivity::Eight
            } else {
                FloodConnectivity::Four
            },
            gap_closing,
        };
        let mask = self.canvas.flood_mask(x, y, options);
        self.store_mask(mask)
    }

    #[wasm_bindgen(js_name = maskUnion)]
    pub fn mask_union(&mut self, left: u32, right: u32) -> Result<u32, JsValue> {
        let left = self
            .masks
            .get(&left)
            .ok_or_else(|| js_error("unknown left mask"))?;
        let right = self
            .masks
            .get(&right)
            .ok_or_else(|| js_error("unknown right mask"))?;
        let result = left
            .union(right)
            .map_err(|error| js_error(&error.to_string()))?;
        Ok(self.store_mask(result))
    }

    #[wasm_bindgen(js_name = maskIntersect)]
    pub fn mask_intersect(&mut self, left: u32, right: u32) -> Result<u32, JsValue> {
        let left = self
            .masks
            .get(&left)
            .ok_or_else(|| js_error("unknown left mask"))?;
        let right = self
            .masks
            .get(&right)
            .ok_or_else(|| js_error("unknown right mask"))?;
        let result = left
            .intersect(right)
            .map_err(|error| js_error(&error.to_string()))?;
        Ok(self.store_mask(result))
    }

    #[wasm_bindgen(js_name = maskDifference)]
    pub fn mask_difference(&mut self, left: u32, right: u32) -> Result<u32, JsValue> {
        let left = self
            .masks
            .get(&left)
            .ok_or_else(|| js_error("unknown left mask"))?;
        let right = self
            .masks
            .get(&right)
            .ok_or_else(|| js_error("unknown right mask"))?;
        let result = left
            .difference(right)
            .map_err(|error| js_error(&error.to_string()))?;
        Ok(self.store_mask(result))
    }

    #[wasm_bindgen(js_name = maskInvert)]
    pub fn mask_invert(&mut self, mask_id: u32) -> Result<(), JsValue> {
        self.masks
            .get_mut(&mask_id)
            .ok_or_else(|| js_error("unknown mask"))?
            .invert();
        Ok(())
    }

    #[wasm_bindgen(js_name = maskGrow)]
    pub fn mask_grow(&mut self, mask_id: u32, radius: u32) -> Result<u32, JsValue> {
        let result = self
            .masks
            .get(&mask_id)
            .ok_or_else(|| js_error("unknown mask"))?
            .grow(radius);
        Ok(self.store_mask(result))
    }

    #[wasm_bindgen(js_name = maskShrink)]
    pub fn mask_shrink(&mut self, mask_id: u32, radius: u32) -> Result<u32, JsValue> {
        let result = self
            .masks
            .get(&mask_id)
            .ok_or_else(|| js_error("unknown mask"))?
            .shrink(radius);
        Ok(self.store_mask(result))
    }

    #[wasm_bindgen(js_name = maskFeather)]
    pub fn mask_feather(&mut self, mask_id: u32, radius: u32) -> Result<u32, JsValue> {
        let result = self
            .masks
            .get(&mask_id)
            .ok_or_else(|| js_error("unknown mask"))?
            .feather(radius);
        Ok(self.store_mask(result))
    }

    #[wasm_bindgen(js_name = maskCoverage)]
    pub fn mask_coverage(&self, mask_id: u32, x: i32, y: i32) -> Result<u8, JsValue> {
        Ok(self
            .masks
            .get(&mask_id)
            .ok_or_else(|| js_error("unknown mask"))?
            .get(x, y))
    }

    #[wasm_bindgen(js_name = fillMaskSolid)]
    pub fn fill_mask_solid(&mut self, mask_id: u32, argb: u32) -> Result<(), JsValue> {
        let mask = self
            .masks
            .get(&mask_id)
            .ok_or_else(|| js_error("unknown mask"))?
            .clone();
        fill_mask(
            self.layer_mut(),
            &mask,
            0,
            0,
            &Paint::Solid(Color::from_argb_u32(argb)),
            paintcore::composite::DrawOptions::default(),
        );
        Ok(())
    }

    #[wasm_bindgen(js_name = fillMaskLinearGradient)]
    pub fn fill_mask_linear_gradient(
        &mut self,
        mask_id: u32,
        start_x: f32,
        start_y: f32,
        end_x: f32,
        end_y: f32,
        start_argb: u32,
        end_argb: u32,
        spread: String,
    ) -> Result<(), JsValue> {
        let mask = self
            .masks
            .get(&mask_id)
            .ok_or_else(|| js_error("unknown mask"))?
            .clone();
        let paint = Paint::LinearGradient(LinearGradient {
            start: (start_x, start_y),
            end: (end_x, end_y),
            stops: paint_stops(start_argb, end_argb),
            spread: paint_spread(&spread)?,
            units: PaintUnits::UserSpaceOnUse,
            transform: PaintTransform::IDENTITY,
            interpolation: GradientInterpolation::Srgb,
        });
        fill_mask(
            self.layer_mut(),
            &mask,
            0,
            0,
            &paint,
            paintcore::composite::DrawOptions::default(),
        );
        Ok(())
    }

    #[wasm_bindgen(js_name = fillMaskPattern)]
    pub fn fill_mask_pattern(
        &mut self,
        mask_id: u32,
        pattern_width: u32,
        pattern_height: u32,
        pixels: Vec<u8>,
        tile_mode: String,
        sampling: String,
        scale: f32,
        rotation: f32,
        offset_x: f32,
        offset_y: f32,
    ) -> Result<(), JsValue> {
        let mask = self
            .masks
            .get(&mask_id)
            .ok_or_else(|| js_error("unknown mask"))?
            .clone();
        let sampling = match sampling.to_ascii_lowercase().as_str() {
            "nearest" => SamplingMode::Nearest,
            "bilinear" => SamplingMode::Bilinear,
            _ => return Err(js_error("unknown pattern sampling mode")),
        };
        let (sin, cos) = rotation.sin_cos();
        let image = PatternImage::new(pattern_width, pattern_height, pixels)
            .map_err(|error| js_error(&error.to_string()))?;
        let tile_mode = paint_tile_mode(&tile_mode)?;
        let paint = Paint::Pattern(Pattern {
            image,
            tile_x: tile_mode,
            tile_y: tile_mode,
            sampling,
            transform: PaintTransform::new([
                scale * cos,
                scale * sin,
                -scale * sin,
                scale * cos,
                offset_x,
                offset_y,
            ]),
        });
        fill_mask(
            self.layer_mut(),
            &mask,
            0,
            0,
            &paint,
            paintcore::composite::DrawOptions::default(),
        );
        Ok(())
    }

    #[wasm_bindgen(js_name = strokeStyledPath)]
    pub fn stroke_styled_path(
        &mut self,
        commands: String,
        argb: u32,
        width: f32,
        cap: String,
        join: String,
        miter_limit: f32,
        dash: Vec<f32>,
        dash_offset: f32,
    ) -> Result<(), JsValue> {
        let commands = parse_path_commands(&commands)
            .map_err(|error| js_error(&format!("invalid path: {error}")))?;
        let cap = match cap.to_ascii_lowercase().as_str() {
            "butt" => StrokeCap::Butt,
            "round" => StrokeCap::Round,
            "square" => StrokeCap::Square,
            _ => return Err(js_error("unknown stroke cap")),
        };
        let join = match join.to_ascii_lowercase().as_str() {
            "miter" => StrokeJoin::Miter,
            "round" => StrokeJoin::Round,
            "bevel" => StrokeJoin::Bevel,
            _ => return Err(js_error("unknown stroke join")),
        };
        stroke_path(
            self.layer_mut(),
            &commands,
            &Paint::Solid(Color::from_argb_u32(argb)),
            &StrokeStyle {
                width,
                cap,
                join,
                miter_limit,
                dash,
                dash_offset,
            },
            0.0,
            0.0,
            paintcore::composite::DrawOptions::default(),
        );
        Ok(())
    }

    #[wasm_bindgen(js_name = fillPathSolid)]
    pub fn fill_path_solid(&mut self, commands: String, argb: u32) -> Result<(), JsValue> {
        let commands = parse_path_commands(&commands)
            .map_err(|error| js_error(&format!("invalid path: {error}")))?;
        path::fill_path(
            self.layer_mut(),
            &commands,
            &Paint::Solid(Color::from_argb_u32(argb)),
            path::FillRule::NonZero,
            0.0,
            0.0,
            paintcore::composite::DrawOptions::default(),
        );
        Ok(())
    }

    #[wasm_bindgen(js_name = createBrush)]
    pub fn create_brush(
        &mut self,
        tip_kind: String,
        tip_width: u32,
        tip_height: u32,
        size: f32,
        opacity: f32,
        flow: f32,
        spacing: f32,
        rotation: f32,
        scatter: f32,
        pressure_size: f32,
        pressure_opacity: f32,
        pressure_flow: f32,
        seed: u32,
    ) -> Result<u32, JsValue> {
        let tip = match tip_kind.to_ascii_lowercase().as_str() {
            "circle" => BrushTip::circle(tip_width),
            "rectangle" | "rect" => BrushTip::rectangle(tip_width, tip_height),
            _ => return Err(js_error("unknown brush tip")),
        };
        let id = self.next_brush_id;
        self.next_brush_id = self.next_brush_id.wrapping_add(1).max(1);
        self.brushes.insert(
            id,
            BrushStroke::new(
                tip,
                BrushSettings {
                    size,
                    opacity,
                    flow,
                    spacing,
                    rotation,
                    scatter,
                    pressure: PressureMapping {
                        size: pressure_size,
                        opacity: pressure_opacity,
                        flow: pressure_flow,
                    },
                    ..BrushSettings::default()
                },
                seed as u64,
            ),
        );
        Ok(id)
    }

    fn release_brush(&mut self, brush_id: u32) -> bool {
        self.brushes.remove(&brush_id).is_some()
    }

    #[wasm_bindgen(js_name = destroyBrush)]
    pub fn destroy_brush(&mut self, brush_id: u32) {
        self.release_brush(brush_id);
    }

    #[wasm_bindgen(js_name = createMaskBrush)]
    pub fn create_mask_brush(
        &mut self,
        width: u32,
        height: u32,
        coverage: Vec<u8>,
        size: f32,
        spacing: f32,
        seed: u32,
    ) -> Result<u32, JsValue> {
        let mask = Mask::from_coverage(width, height, coverage)
            .map_err(|error| js_error(&error.to_string()))?;
        let id = self.next_brush_id;
        self.next_brush_id = self.next_brush_id.wrapping_add(1).max(1);
        self.brushes.insert(
            id,
            BrushStroke::new(
                BrushTip::from_mask(mask),
                BrushSettings {
                    size,
                    spacing,
                    ..BrushSettings::default()
                },
                seed as u64,
            ),
        );
        Ok(id)
    }

    fn store_brush(&mut self, stroke: BrushStroke) -> u32 {
        let id = self.next_brush_id;
        self.next_brush_id = self.next_brush_id.wrapping_add(1).max(1);
        self.brushes.insert(id, stroke);
        id
    }

    #[wasm_bindgen(js_name = createCalligraphyBrush)]
    pub fn create_calligraphy_brush(
        &mut self,
        tip_width: u32,
        tip_height: u32,
        tip_angle: f32,
        size: f32,
        opacity: f32,
        flow: f32,
        spacing: f32,
        stabilizer: f32,
        tilt_sensitivity: f32,
        seed: u32,
    ) -> u32 {
        let tip = BrushTip::calligraphy(tip_width, tip_height, tip_angle);
        self.store_brush(BrushStroke::new(
            tip,
            BrushSettings {
                size,
                opacity,
                flow,
                spacing,
                stabilizer,
                tilt_sensitivity,
                ..BrushSettings::default()
            },
            seed as u64,
        ))
    }

    #[wasm_bindgen(js_name = createBristleBrush)]
    pub fn create_bristle_brush(
        &mut self,
        diameter: u32,
        count: u32,
        size: f32,
        opacity: f32,
        flow: f32,
        spacing: f32,
        stabilizer: f32,
        tilt_sensitivity: f32,
        seed: u32,
    ) -> u32 {
        let tip = BrushTip::bristle(diameter, count, seed as u64);
        self.store_brush(BrushStroke::new(
            tip,
            BrushSettings {
                size,
                opacity,
                flow,
                spacing,
                stabilizer,
                tilt_sensitivity,
                ..BrushSettings::default()
            },
            seed as u64,
        ))
    }

    #[wasm_bindgen(js_name = createSmudgeBrush)]
    pub fn create_smudge_brush(
        &mut self,
        diameter: u32,
        size: f32,
        spacing: f32,
        strength: f32,
        stabilizer: f32,
        seed: u32,
    ) -> u32 {
        let tip = BrushTip::circle(diameter);
        self.store_brush(BrushStroke::new(
            tip,
            BrushSettings {
                size,
                spacing,
                stabilizer,
                mode: BrushMode::Smudge { strength },
                ..BrushSettings::default()
            },
            seed as u64,
        ))
    }

    #[wasm_bindgen(js_name = createWetMixBrush)]
    pub fn create_wet_mix_brush(
        &mut self,
        diameter: u32,
        size: f32,
        opacity: f32,
        flow: f32,
        spacing: f32,
        mix: f32,
        load: f32,
        stabilizer: f32,
        seed: u32,
    ) -> u32 {
        let tip = BrushTip::circle(diameter);
        self.store_brush(BrushStroke::new(
            tip,
            BrushSettings {
                size,
                opacity,
                flow,
                spacing,
                stabilizer,
                mode: BrushMode::WetMix { mix, load },
                ..BrushSettings::default()
            },
            seed as u64,
        ))
    }

    #[wasm_bindgen(js_name = brushSampleSolid)]
    pub fn brush_sample_solid(
        &mut self,
        brush_id: u32,
        x: f32,
        y: f32,
        pressure: f32,
        tilt_x: f32,
        tilt_y: f32,
        rotation: f32,
        timestamp: f64,
        argb: u32,
    ) -> Result<u32, JsValue> {
        self.brush_sample_with_paint(
            brush_id,
            StrokeSample {
                x,
                y,
                pressure,
                tilt_x,
                tilt_y,
                rotation,
                timestamp,
            },
            &Paint::Solid(Color::from_argb_u32(argb)),
        )
    }

    #[wasm_bindgen(js_name = brushSampleEraser)]
    pub fn brush_sample_eraser(
        &mut self,
        brush_id: u32,
        x: f32,
        y: f32,
        pressure: f32,
        tilt_x: f32,
        tilt_y: f32,
        rotation: f32,
        timestamp: f64,
    ) -> Result<u32, JsValue> {
        self.brush_sample_with_options(
            brush_id,
            StrokeSample {
                x,
                y,
                pressure,
                tilt_x,
                tilt_y,
                rotation,
                timestamp,
            },
            &Paint::Solid(Color::from_argb_u32(0xffff_ffff)),
            paintcore::composite::DrawOptions {
                composite_op: paintcore::composite::CompositeOp::DestinationOut,
                ..paintcore::composite::DrawOptions::default()
            },
        )
    }

    #[wasm_bindgen(js_name = brushSampleLinearGradient)]
    pub fn brush_sample_linear_gradient(
        &mut self,
        brush_id: u32,
        x: f32,
        y: f32,
        pressure: f32,
        rotation: f32,
        timestamp: f64,
        start_x: f32,
        start_y: f32,
        end_x: f32,
        end_y: f32,
        start_argb: u32,
        end_argb: u32,
    ) -> Result<u32, JsValue> {
        let paint = Paint::LinearGradient(LinearGradient {
            start: (start_x, start_y),
            end: (end_x, end_y),
            stops: paint_stops(start_argb, end_argb),
            spread: SpreadMode::Pad,
            units: PaintUnits::UserSpaceOnUse,
            transform: PaintTransform::IDENTITY,
            interpolation: GradientInterpolation::Srgb,
        });
        self.brush_sample_with_paint(
            brush_id,
            StrokeSample {
                x,
                y,
                pressure,
                tilt_x: 0.0,
                tilt_y: 0.0,
                rotation,
                timestamp,
            },
            &paint,
        )
    }

    #[wasm_bindgen(js_name = brushSamplePattern)]
    pub fn brush_sample_pattern(
        &mut self,
        brush_id: u32,
        x: f32,
        y: f32,
        pressure: f32,
        rotation: f32,
        timestamp: f64,
        pattern_width: u32,
        pattern_height: u32,
        pixels: Vec<u8>,
        tile_mode: String,
        sampling: String,
        pattern_scale: f32,
    ) -> Result<u32, JsValue> {
        let sampling = match sampling.to_ascii_lowercase().as_str() {
            "nearest" => SamplingMode::Nearest,
            "bilinear" => SamplingMode::Bilinear,
            _ => return Err(js_error("unknown pattern sampling mode")),
        };
        let tile_mode = paint_tile_mode(&tile_mode)?;
        let paint = Paint::Pattern(Pattern {
            image: PatternImage::new(pattern_width, pattern_height, pixels)
                .map_err(|error| js_error(&error.to_string()))?,
            tile_x: tile_mode,
            tile_y: tile_mode,
            sampling,
            transform: PaintTransform::new([pattern_scale, 0.0, 0.0, pattern_scale, 0.0, 0.0]),
        });
        self.brush_sample_with_paint(
            brush_id,
            StrokeSample {
                x,
                y,
                pressure,
                tilt_x: 0.0,
                tilt_y: 0.0,
                rotation,
                timestamp,
            },
            &paint,
        )
    }

    pub fn pentagram(&mut self, ox: i32, oy: i32, r: f32, tilde: f32, color: u32) {
        pentagram(self.layer_mut(), ox, oy, r, tilde, color);
    }

    pub fn polygram(&mut self, p: u32, q: u32, ox: i32, oy: i32, r: f32, tilde: f32, color: u32) {
        polygram(self.layer_mut(), p, q, ox, oy, r, tilde, color);
    }

    #[wasm_bindgen(js_name = getBuffer)]
    pub fn output_buffer(&mut self) -> *const u8 {
        self.canvas.as_ptr()
    }

    #[wasm_bindgen(js_name = getBufferSelectCanvas)]
    pub fn buffer_with_number(&mut self, number: usize) -> *const u8 {
        if number == 0 {
            return self.canvas.as_ptr();
        };
        let canvas = &*self.append_canvas[number - 1].write().unwrap();
        canvas.as_ptr()
    }

    #[wasm_bindgen(js_name = addLayer)]
    pub fn add_layer(&mut self, label: String, width: u32, height: u32) {
        let ret = self.canvas.add_layer(label, width, height, 0, 0);
        if let Err(err) = ret {
            log(&format!("{:?}", err));
        }
    }

    #[wasm_bindgen(js_name = getWidth)]
    pub fn width(&self) -> u32 {
        self.canvas.width()
    }

    #[wasm_bindgen(js_name = getHeight)]
    pub fn height(&self) -> u32 {
        self.canvas.height()
    }

    pub fn fill(&mut self, sx: i32, sy: i32, color: u32) {
        fill(self.layer_mut(), sx, sy, color);
    }

    pub fn circle(&mut self, ox: i32, oy: i32, r: i32, color: u32) {
        circle(self.layer_mut(), ox, oy, r, color);
    }

    #[wasm_bindgen(js_name = circleAntialias)]
    pub fn circle_antialias(&mut self, ox: f32, oy: f32, r: f32, color: u32, alpha: u8, size: f32) {
        circle_antialias(self.layer_mut(), ox, oy, r, color, alpha, size);
    }

    pub fn ellipse(&mut self, ox: i32, oy: i32, rx: i32, ry: i32, tilde: f32, color: u32) {
        ellipse(self.layer_mut(), ox, oy, rx, ry, tilde, color);
    }

    #[wasm_bindgen(js_name = ellipseAntialias)]
    pub fn ellipse_antialias(
        &mut self,
        ox: f32,
        oy: f32,
        rx: f32,
        ry: f32,
        tilde: f32,
        color: u32,
        alpha: u8,
        size: f32,
    ) {
        ellipse_antialias(self.layer_mut(), ox, oy, rx, ry, tilde, color, alpha, size);
    }

    #[wasm_bindgen(js_name = quadraticCurve)]
    pub fn quadratic_curve(
        &mut self,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        x3: f32,
        y3: f32,
        a: f32,
        color: u32,
    ) {
        let p: [(f32, f32); 3] = [(x1, y1), (x2, y2), (x3, y3)];
        quadratic_curve(self.layer_mut(), p.to_vec(), a, color);
    }

    #[wasm_bindgen(js_name = quadraticCurveAntialias)]
    pub fn quadratic_curve_antialias(
        &mut self,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        x3: f32,
        y3: f32,
        a: f32,
        color: u32,
        size: f32,
    ) {
        let p: [(f32, f32); 3] = [(x1, y1), (x2, y2), (x3, y3)];
        quadratic_curve_with_alpha(
            self.layer_mut(),
            p.to_vec(),
            a,
            color,
            0xff,
            true,
            Some(size),
        );
    }

    #[wasm_bindgen(js_name = bezierCurve)]
    pub fn bezier_curve(
        &mut self,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        x3: f32,
        y3: f32,
        color: u32,
    ) {
        let p: [(f32, f32); 3] = [(x1, y1), (x2, y2), (x3, y3)];
        bezier_curve(self.layer_mut(), p.to_vec(), color);
    }

    #[wasm_bindgen(js_name = bezierCurveAntialias)]
    pub fn bezier_curve_antialias(
        &mut self,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        x3: f32,
        y3: f32,
        color: u32,
        size: f32,
    ) {
        let p: [(f32, f32); 3] = [(x1, y1), (x2, y2), (x3, y3)];
        bezier_curve_with_alpha(self.layer_mut(), p.to_vec(), color, 0xff, true, Some(size));
    }

    #[wasm_bindgen(js_name = bezierCurve3)]
    pub fn bezier_curve3(
        &mut self,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        x3: f32,
        y3: f32,
        x4: f32,
        y4: f32,
        color: u32,
    ) {
        let p: [(f32, f32); 4] = [(x1, y1), (x2, y2), (x3, y3), (x4, y4)];
        bezier_curve(self.layer_mut(), p.to_vec(), color);
    }

    #[wasm_bindgen(js_name = bezierCurve3Antialias)]
    pub fn bezier_curve3_antialias(
        &mut self,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        x3: f32,
        y3: f32,
        x4: f32,
        y4: f32,
        color: u32,
        size: f32,
    ) {
        let p: [(f32, f32); 4] = [(x1, y1), (x2, y2), (x3, y3), (x4, y4)];
        bezier_curve_with_alpha(self.layer_mut(), p.to_vec(), color, 0xff, true, Some(size));
    }

    #[wasm_bindgen(js_name = drawPath)]
    pub fn draw_path(&mut self, commands: String, color: u32) {
        match parse_path_commands(&commands) {
            Ok(commands) => path::draw(self.layer_mut(), &commands, color),
            Err(error) => log(&error),
        }
    }

    #[wasm_bindgen(js_name = drawGlyphs)]
    pub fn draw_glyphs_js(&mut self, glyphs: Array, color: u32) -> Result<(), JsValue> {
        let glyphs = parse_js_glyph_run(&glyphs)?;
        path::draw_glyphs(self.layer_mut(), &glyphs, 0.0, 0.0, color)
            .map_err(|error| js_error(&error.to_string()))
    }

    #[wasm_bindgen(js_name = hasFontFeature)]
    pub fn has_font_feature(&self) -> bool {
        cfg!(feature = "font")
    }

    #[wasm_bindgen(js_name = glyphRendererInfo)]
    pub fn glyph_renderer_info(&self) -> String {
        path::glyph_renderer_info()
    }

    #[cfg(feature = "font")]
    #[wasm_bindgen(js_name = loadFont)]
    pub fn load_font(&mut self, buffer: Vec<u8>) -> Result<(), JsValue> {
        let font = load_font_from_buffer(&buffer).map_err(|error| js_error(&error.to_string()))?;
        self.font = Some(font);
        Ok(())
    }

    #[cfg(feature = "font")]
    #[wasm_bindgen(js_name = resetFontFamily)]
    pub fn reset_font_family(&mut self, family_name: String) -> Result<(), JsValue> {
        let family_name = family_name.trim();
        if family_name.is_empty() {
            return Err(js_error("family_name must not be empty"));
        }
        self.font_family = Some(FontFamily::new(family_name));
        Ok(())
    }

    #[cfg(feature = "font")]
    #[wasm_bindgen(js_name = addFontToFamily)]
    pub fn add_font_to_family(&mut self, buffer: Vec<u8>) -> Result<(), JsValue> {
        let family = self
            .font_family
            .as_mut()
            .ok_or_else(|| js_error("font family is not initialized"))?;
        let font = load_font_from_buffer(&buffer).map_err(|error| js_error(&error.to_string()))?;
        family.add_font_face(font);
        Ok(())
    }

    #[cfg(feature = "font")]
    #[wasm_bindgen(js_name = addFontToFamilyWithDescriptor)]
    pub fn add_font_to_family_with_descriptor(
        &mut self,
        buffer: Vec<u8>,
        font_name: Option<String>,
        font_weight: u32,
        font_style: Option<String>,
        font_stretch: f32,
    ) -> Result<(), JsValue> {
        if !font_stretch.is_finite() || font_stretch <= 0.0 {
            return Err(js_error("font_stretch must be a positive finite value"));
        }

        let family = self
            .font_family
            .as_mut()
            .ok_or_else(|| js_error("font family is not initialized"))?;
        let font = load_font_from_buffer(&buffer).map_err(|error| js_error(&error.to_string()))?;
        let mut descriptor = FontFaceDescriptor::from_face(&font);
        if let Some(font_name) = font_name {
            let font_name = font_name.trim();
            if !font_name.is_empty() {
                descriptor = descriptor.with_font_name(font_name);
            }
        }
        descriptor = descriptor
            .with_font_weight(FontWeight(font_weight as u16))
            .with_font_style(parse_font_style(font_style.as_deref())?)
            .with_font_stretch(FontStretch(font_stretch));

        family.add_face(descriptor, font);
        Ok(())
    }

    #[cfg(feature = "font")]
    #[wasm_bindgen(js_name = beginFontFamilyFace)]
    pub fn begin_font_family_face(
        &mut self,
        face_id: String,
        total_size: usize,
        font_name: Option<String>,
        font_weight: u32,
        font_style: Option<String>,
        font_stretch: f32,
    ) -> Result<(), JsValue> {
        if total_size == 0 {
            return Err(js_error("total_size must be greater than zero"));
        }
        if !font_stretch.is_finite() || font_stretch <= 0.0 {
            return Err(js_error("font_stretch must be a positive finite value"));
        }

        let family = self
            .font_family
            .as_mut()
            .ok_or_else(|| js_error("font family is not initialized"))?;
        let mut descriptor = FontFaceDescriptor::new(family.name());
        if let Some(font_name) = font_name {
            let font_name = font_name.trim();
            if !font_name.is_empty() {
                descriptor = descriptor.with_font_name(font_name);
            }
        }
        descriptor = descriptor
            .with_font_weight(FontWeight(font_weight as u16))
            .with_font_style(parse_font_style(font_style.as_deref())?)
            .with_font_stretch(FontStretch(font_stretch));

        family
            .begin_chunked_face(face_id, descriptor, total_size)
            .map_err(|error| js_error(&error.to_string()))
    }

    #[cfg(feature = "font")]
    #[wasm_bindgen(js_name = appendFontFamilyChunk)]
    pub fn append_font_family_chunk(
        &mut self,
        face_id: String,
        offset: usize,
        chunk: Vec<u8>,
    ) -> Result<bool, JsValue> {
        let family = self
            .font_family
            .as_mut()
            .ok_or_else(|| js_error("font family is not initialized"))?;
        family
            .append_chunk(&face_id, offset, &chunk)
            .map_err(|error| js_error(&error.to_string()))
    }

    #[cfg(feature = "font")]
    #[wasm_bindgen(js_name = finalizeFontFamilyFace)]
    pub fn finalize_font_family_face(&mut self, face_id: String) -> Result<(), JsValue> {
        let family = self
            .font_family
            .as_mut()
            .ok_or_else(|| js_error("font family is not initialized"))?;
        family
            .finalize_chunked_face(&face_id)
            .map(|_| ())
            .map_err(|error| js_error(&error.to_string()))
    }

    #[cfg(feature = "font")]
    #[wasm_bindgen(js_name = fontFamilyFaceCount)]
    pub fn font_family_face_count(&self) -> usize {
        self.font_family
            .as_ref()
            .map(|family| family.cached_faces_len())
            .unwrap_or(0)
    }

    #[cfg(feature = "font")]
    #[wasm_bindgen(js_name = drawText)]
    pub fn draw_text(
        &mut self,
        text: String,
        x: f32,
        y: f32,
        font_size: f32,
        color: u32,
    ) -> Result<(), JsValue> {
        self.draw_loaded_text(&text, x, y, font_size, color, false)
    }

    #[cfg(feature = "font")]
    fn draw_loaded_text(
        &mut self,
        text: &str,
        x: f32,
        y: f32,
        font_size: f32,
        color: u32,
        vertical: bool,
    ) -> Result<(), JsValue> {
        if !font_size.is_finite() || font_size <= 0.0 {
            return Err(js_error("font_size must be a positive finite value"));
        }

        let font = self
            .font
            .as_ref()
            .ok_or_else(|| js_error("font is not loaded"))?;
        let mut options = FontOptions::new(font).with_font_size(font_size);
        if vertical {
            options = options.with_vertical_flow();
        }
        let layer = self.canvas.layer_mut(self.canvas.current()).unwrap();
        path::draw_text_with_options(layer, text, options, x, y, color)
            .map(|_| ())
            .map_err(|error| js_error(&error.to_string()))
    }

    /// Additive single-face flow API. Coordinates use the shaped run origin.
    #[cfg(feature = "font")]
    #[wasm_bindgen(js_name = drawTextFlow)]
    pub fn draw_text_flow(
        &mut self,
        text: String,
        x: f32,
        y: f32,
        font_size: f32,
        color: u32,
        flow: String,
    ) -> Result<(), JsValue> {
        if !x.is_finite() || !y.is_finite() {
            return Err(js_error("text origin must be finite"));
        }
        match flow.as_str() {
            "horizontal" => return self.draw_loaded_text(&text, x, y, font_size, color, false),
            "vertical" => return self.draw_loaded_text(&text, x, y, font_size, color, true),
            _ => {}
        }
        let layout = self.layout_text_flow(&text, font_size, &flow)?;
        layout
            .draw(self.layer_mut(), x, y, color)
            .map_err(|error| js_error(&error.to_string()))
    }

    /// Conservative ink bounds [min_x, min_y, max_x, max_y], or empty for no ink.
    #[cfg(feature = "font")]
    #[wasm_bindgen(js_name = measureTextFlow)]
    pub fn measure_text_flow(
        &self,
        text: String,
        font_size: f32,
        flow: String,
    ) -> Result<Vec<f32>, JsValue> {
        let layout = self.layout_text_flow(&text, font_size, &flow)?;
        Ok(glyph_run_bounds(layout.glyph_run())
            .map(|b| vec![b.min_x, b.min_y, b.max_x, b.max_y])
            .unwrap_or_default())
    }

    #[cfg(feature = "font")]
    fn layout_text_flow(
        &self,
        text: &str,
        font_size: f32,
        flow: &str,
    ) -> Result<TextFlowLayout, JsValue> {
        if !font_size.is_finite() || font_size <= 0.0 {
            return Err(js_error("font_size must be a positive finite value"));
        }
        let font = self
            .font
            .as_ref()
            .ok_or_else(|| js_error("font is not loaded"))?;
        let options = FontOptions::new(font).with_font_size(font_size);
        let result = match flow {
            "horizontal" => path::layout_text(text, options).map(TextFlowLayout::Plain),
            "vertical" => {
                path::layout_text(text, options.with_vertical_flow()).map(TextFlowLayout::Plain)
            }
            #[cfg(feature = "svg-font")]
            "mixed" => path::layout_text_vertical_mixed_ltr_with_svg_context(
                text,
                &path::FontEngine::new(font).with_options(options),
            )
            .map(TextFlowLayout::Svg),
            #[cfg(not(feature = "svg-font"))]
            "mixed" => path::layout_text_vertical_mixed_ltr(
                text,
                &path::FontEngine::new(font).with_options(options),
            )
            .map(TextFlowLayout::Plain),
            #[cfg(feature = "svg-font")]
            "sideways" => path::layout_text_sideways_ltr_with_svg_context(
                text,
                &path::FontEngine::new(font).with_options(options),
            )
            .map(TextFlowLayout::Svg),
            #[cfg(not(feature = "svg-font"))]
            "sideways" => path::layout_text_sideways_ltr(
                text,
                &path::FontEngine::new(font).with_options(options),
            )
            .map(TextFlowLayout::Plain),
            _ => {
                return Err(js_error(
                    "unknown text flow; expected horizontal, vertical, mixed, or sideways",
                ));
            }
        };
        result.map_err(|error| js_error(&error.to_string()))
    }

    #[cfg(feature = "font")]
    #[wasm_bindgen(js_name = drawTexLike)]
    pub fn draw_tex_like(
        &mut self,
        text: String,
        x: f32,
        y: f32,
        font_size: f32,
        color: u32,
    ) -> Result<(), JsValue> {
        if !font_size.is_finite() || font_size <= 0.0 {
            return Err(js_error("font_size must be a positive finite value"));
        }

        let font = self
            .font
            .clone()
            .ok_or_else(|| js_error("font is not loaded"))?;
        let glyphs = {
            let mut options = FontOptions::new(&font);
            options.font_size = font_size;
            math::draw_tex_like(self.layer_mut(), &text, options, x, y, color)
                .map_err(|error| js_error(&error.to_string()))?
        };

        if glyphs.glyphs.is_empty() {
            return Err(js_error("tex-like text produced no glyphs"));
        }
        Ok(())
    }

    #[cfg(feature = "font")]
    #[wasm_bindgen(js_name = drawTextFamily)]
    pub fn draw_text_family(
        &mut self,
        text: String,
        x: f32,
        y: f32,
        font_size: f32,
        color: u32,
        font_name: Option<String>,
        font_weight: u32,
        font_style: Option<String>,
        font_stretch: f32,
    ) -> Result<(), JsValue> {
        if !font_size.is_finite() || font_size <= 0.0 {
            return Err(js_error("font_size must be a positive finite value"));
        }
        if !font_stretch.is_finite() || font_stretch <= 0.0 {
            return Err(js_error("font_stretch must be a positive finite value"));
        }

        let family = self
            .font_family
            .as_ref()
            .ok_or_else(|| js_error("font family is not initialized"))?;
        let mut options = FontOptions::from_family(family);
        options.font_size = font_size;
        options.font_weight = FontWeight(font_weight as u16);
        options.font_style = parse_font_style(font_style.as_deref())?;
        options.font_stretch = FontStretch(font_stretch);
        options.font_name = font_name.as_deref();
        let layer = self.canvas.layer_mut(self.canvas.current()).unwrap();
        path::draw_text_with_options(layer, &text, options, x, y, color)
            .map(|_| ())
            .map_err(|error| js_error(&error.to_string()))
    }

    #[cfg(feature = "font")]
    #[wasm_bindgen(js_name = inspectTextFamily)]
    pub fn inspect_text_family(
        &self,
        text: String,
        font_size: f32,
        font_name: Option<String>,
        font_weight: u32,
        font_style: Option<String>,
        font_stretch: f32,
    ) -> Result<String, JsValue> {
        if !font_size.is_finite() || font_size <= 0.0 {
            return Err(js_error("font_size must be a positive finite value"));
        }
        if !font_stretch.is_finite() || font_stretch <= 0.0 {
            return Err(js_error("font_stretch must be a positive finite value"));
        }

        let family = self
            .font_family
            .as_ref()
            .ok_or_else(|| js_error("font family is not initialized"))?;
        let glyphs = {
            let mut options = FontOptions::from_family(family);
            options.font_size = font_size;
            options.font_weight = FontWeight(font_weight as u16);
            options.font_style = parse_font_style(font_style.as_deref())?;
            options.font_stretch = FontStretch(font_stretch);
            options.font_name = font_name.as_deref();
            path::layout_text(&text, options).map_err(|error| js_error(&error.to_string()))?
        };

        Ok(format_glyph_run_bounds(&glyphs))
    }

    #[wasm_bindgen(js_name = affineNew)]
    pub fn affine_new(&mut self) {
        self.affine = Affine::new();
    }

    #[wasm_bindgen(js_name = affineAdd)]
    pub fn affine_add(&mut self, no: usize, value1: f32, value2: f32) {
        match no {
            0 => self.affine.invert_xy(),
            1 => self.affine.rotate_by_degree(value1),
            2 => self.affine.scale(value1, value1),
            3 => self.affine.scale(value1, value2),
            4 => self.affine.translation(value1, value2),
            5 => self.affine.skew_y_by_degree(value1),
            6 => self.affine.skew_x_by_degree(value1),
            _ => {}
        }
    }

    #[wasm_bindgen(js_name = affineRun)]
    pub fn affine_run(&mut self, canvas_in: usize, canvas_out: usize, interpolation: usize) {
        let algorithm = match interpolation {
            0 => InterpolationAlgorithm::NearestNeighbor,
            1 => InterpolationAlgorithm::Bilinear,
            2 => InterpolationAlgorithm::Bicubic,
            3 => InterpolationAlgorithm::Lanczos3,

            _ => InterpolationAlgorithm::BicubicAlpha(Some(-1.0)),
        };

        if canvas_in == 0 {
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            self.affine
                .conversion(&self.canvas, output_canvas, algorithm);
        //            affine.conversion(&self.canvas,output_canvas,InterpolationAlgorithm::Bilinear);
        //            affine.conversion(&self.canvas,output_canvas,InterpolationAlgorithm::Bicubic(Some(-0.5)));
        } else if canvas_out == 0 {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            self.affine
                .conversion(input_canvas, &mut self.canvas, algorithm);
        } else {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            self.affine
                .conversion(input_canvas, output_canvas, algorithm);
        }
    }

    #[wasm_bindgen(js_name = sharpness)]
    pub fn sharpness(&mut self, canvas_in: usize, canvas_out: usize) {
        let filter_name = "sharpness";
        let res;
        if canvas_in == 0 {
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            res = filter(&self.canvas, output_canvas, filter_name);
        } else if canvas_out == 0 {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            res = filter(input_canvas, &mut self.canvas, filter_name);
        } else {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            res = filter(input_canvas, output_canvas, filter_name);
        }
        if let Err(err) = res {
            log(&format!("{:?}", err));
        }
    }

    #[wasm_bindgen(js_name = filter)]
    pub fn filter(&mut self, canvas_in: usize, canvas_out: usize, filter_name: String) {
        if canvas_in == 0 {
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            let _ = filter(&self.canvas, output_canvas, &filter_name);
        } else if canvas_out == 0 {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let _ = filter(input_canvas, &mut self.canvas, &filter_name);
        } else {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            let _ = filter(input_canvas, output_canvas, &filter_name);
        }
    }

    #[wasm_bindgen(js_name = filterEx)]
    pub fn filter_with_option(
        &mut self,
        canvas_in: usize,
        canvas_out: usize,
        filter_name: String,
        _options: Vec<f32>,
    ) {
        // 0 size
        // 1 gaussian: sigma
        // 2..size*size+2 custom kernel size*size

        if canvas_in == 0 {
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            let _ = filter(&self.canvas, output_canvas, &filter_name);
        } else if canvas_out == 0 {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let _ = filter(input_canvas, &mut self.canvas, &filter_name);
        } else {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            let _ = filter(input_canvas, output_canvas, &filter_name);
        }
    }

    #[wasm_bindgen(js_name = filters)]
    pub fn filters(&mut self, canvas_in: usize, canvas_out: usize, filter_names: Vec<String>) {
        if canvas_in == 0 {
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            let _ = filters(&self.canvas, output_canvas, filter_names);
        } else if canvas_out == 0 {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let _ = filters(input_canvas, &mut self.canvas, filter_names);
        } else {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            let _ = filters(input_canvas, output_canvas, filter_names);
        }
    }

    #[wasm_bindgen(js_name = gammaControl)]
    pub fn gamma_control(&mut self, canvas_in: usize, canvas_out: usize, gamma: f32) {
        if canvas_in == 0 {
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            let _ = paintcore::color::gamma_control(&self.canvas, output_canvas, gamma);
        } else if canvas_out == 0 {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let _ = paintcore::color::gamma_control(input_canvas, &mut self.canvas, gamma);
        } else {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            let _ = paintcore::color::gamma_control(input_canvas, output_canvas, gamma);
        }
    }

    #[wasm_bindgen(js_name = colorCurve)]
    pub fn color_curve(
        &mut self,
        canvas_in: usize,
        canvas_out: usize,
        shadows: f32,
        midtones: f32,
        highlights: f32,
    ) {
        if canvas_in == 0 {
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            let _ = paintcore::color::color_curve(
                &self.canvas,
                output_canvas,
                shadows,
                midtones,
                highlights,
            );
        } else if canvas_out == 0 {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let _ = paintcore::color::color_curve(
                input_canvas,
                &mut self.canvas,
                shadows,
                midtones,
                highlights,
            );
        } else {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            let _ = paintcore::color::color_curve(
                input_canvas,
                output_canvas,
                shadows,
                midtones,
                highlights,
            );
        }
    }

    #[wasm_bindgen(js_name = invertCrCb)]
    pub fn invert_crcb(&mut self, canvas_in: usize, canvas_out: usize) {
        if canvas_in == 0 {
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            let _ = paintcore::color::invert_crcb(&self.canvas, output_canvas);
        } else if canvas_out == 0 {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let _ = paintcore::color::invert_crcb(input_canvas, &mut self.canvas);
        } else {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            let _ = paintcore::color::invert_crcb(input_canvas, output_canvas);
        }
    }

    #[wasm_bindgen(js_name = saturationControl)]
    pub fn saturation_control(&mut self, canvas_in: usize, canvas_out: usize, saturation: f32) {
        if canvas_in == 0 {
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            let _ = paintcore::color::saturation_control(&self.canvas, output_canvas, saturation);
        } else if canvas_out == 0 {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let _ =
                paintcore::color::saturation_control(input_canvas, &mut self.canvas, saturation);
        } else {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            let _ = paintcore::color::saturation_control(input_canvas, output_canvas, saturation);
        }
    }

    #[wasm_bindgen(js_name = brightnessControl)]
    pub fn brightness_control(&mut self, canvas_in: usize, canvas_out: usize, brightness: f32) {
        if canvas_in == 0 {
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            let _ = paintcore::color::brightness_control(&self.canvas, output_canvas, brightness);
        } else if canvas_out == 0 {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let _ =
                paintcore::color::brightness_control(input_canvas, &mut self.canvas, brightness);
        } else {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            let _ = paintcore::color::brightness_control(input_canvas, output_canvas, brightness);
        }
    }

    #[wasm_bindgen(js_name = autoBrightness)]
    pub fn auto_brightness(&mut self, canvas_in: usize, canvas_out: usize) {
        if canvas_in == 0 {
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            let _ = paintcore::color::auto_brightness(&self.canvas, output_canvas);
        } else if canvas_out == 0 {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let _ = paintcore::color::auto_brightness(input_canvas, &mut self.canvas);
        } else {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            let _ = paintcore::color::auto_brightness(input_canvas, output_canvas);
        }
    }

    fn apply_canvas_filter<F>(&mut self, canvas_in: usize, canvas_out: usize, op: F)
    where
        F: FnOnce(&dyn Screen, &mut dyn Screen) -> Result<(), std::io::Error>,
    {
        if canvas_in == 0 && canvas_out == 0 {
            let _ = Painter::new(&mut self.canvas).apply_filter("copy");
            let mut snapshot = Layer::tmp(self.canvas.width(), self.canvas.height());
            snapshot.buffer_mut().copy_from_slice(self.canvas.buffer());
            let _ = op(&snapshot, &mut self.canvas);
        } else if canvas_in == 0 {
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            let _ = op(&self.canvas, output_canvas);
        } else if canvas_out == 0 {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let _ = op(input_canvas, &mut self.canvas);
        } else {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            let _ = op(input_canvas, output_canvas);
        }
    }

    #[wasm_bindgen(js_name = threshold)]
    pub fn threshold(&mut self, canvas_in: usize, canvas_out: usize, level: u8) {
        self.apply_canvas_filter(canvas_in, canvas_out, |src, dest| {
            paintcore::filter::threshold(src, dest, level)
        });
    }

    #[wasm_bindgen(js_name = noise)]
    pub fn noise(&mut self, canvas_in: usize, canvas_out: usize, amount: f32, seed: u32) {
        self.apply_canvas_filter(canvas_in, canvas_out, |src, dest| {
            paintcore::filter::noise(src, dest, amount, seed as u64)
        });
    }

    #[wasm_bindgen(js_name = mosaic)]
    pub fn mosaic(&mut self, canvas_in: usize, canvas_out: usize, block_size: u32) {
        self.apply_canvas_filter(canvas_in, canvas_out, |src, dest| {
            paintcore::filter::mosaic(src, dest, block_size)
        });
    }

    #[wasm_bindgen(js_name = dropShadow)]
    pub fn drop_shadow(
        &mut self,
        canvas_in: usize,
        canvas_out: usize,
        offset_x: i32,
        offset_y: i32,
        blur_radius: u32,
        argb: u32,
    ) {
        let color = Color::from_argb_u32(argb);
        self.apply_canvas_filter(canvas_in, canvas_out, |src, dest| {
            paintcore::filter::drop_shadow(src, dest, offset_x, offset_y, blur_radius, color)
        });
    }

    #[wasm_bindgen(js_name = histogramLuminance)]
    pub fn histogram_luminance(&self) -> Vec<u32> {
        paintcore::color::histogram(&self.canvas).luminance.to_vec()
    }

    #[wasm_bindgen(js_name = histogramChannel)]
    pub fn histogram_channel(&self, channel: u8) -> Vec<u32> {
        let hist = paintcore::color::histogram(&self.canvas);
        match channel {
            0 => hist.red.to_vec(),
            1 => hist.green.to_vec(),
            2 => hist.blue.to_vec(),
            3 => hist.alpha.to_vec(),
            _ => hist.luminance.to_vec(),
        }
    }

    #[wasm_bindgen(js_name = affineTest2)]
    pub fn affine_test2(
        &mut self,
        canvas_in: usize,
        canvas_out: usize,
        no: usize,
        interpolation: usize,
    ) {
        let mut affine = Affine::new();

        match no {
            0 => {
                affine.invert_xy();
            }
            1 => {
                affine.rotate_by_degree(30.0);
            }
            2 => {
                affine.scale(1.0 / 3.0, 1.0 / 3.0);
            }
            3 => {
                affine.scale(4.5, 4.5);
            }
            4 => affine.translation(20.0, 20.0),
            5 => affine.skew_y_by_degree(30.0),
            6 => affine.skew_x_by_degree(-50.0),
            7 => {
                affine.invert_xy();
                affine.rotate_by_degree(30.0);
                affine.scale(1.0 / 3.0, 1.0 / 3.0);
                affine.scale(4.5, 4.5);
                affine.translation(20.0, 20.0);
                affine.skew_y_by_degree(30.0);
                affine.skew_x_by_degree(-50.0);
            }
            _ => {}
        }

        let algorithm = match interpolation {
            0 => InterpolationAlgorithm::NearestNeighbor,
            1 => InterpolationAlgorithm::Bilinear,
            2 => InterpolationAlgorithm::Bicubic,
            3 => InterpolationAlgorithm::Lanczos3,

            _ => InterpolationAlgorithm::BicubicAlpha(Some(-1.0)),
        };

        if canvas_in == 0 {
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            affine.conversion(&self.canvas, output_canvas, algorithm);
        //            affine.conversion(&self.canvas,output_canvas,InterpolationAlgorithm::Bilinear);
        //            affine.conversion(&self.canvas,output_canvas,InterpolationAlgorithm::Bicubic(Some(-0.5)));
        } else if canvas_out == 0 {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            affine.conversion(input_canvas, &mut self.canvas, algorithm);
        } else {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            affine.conversion(input_canvas, output_canvas, algorithm);
        }
    }

    #[wasm_bindgen(js_name = affineTest)]
    pub fn affine_test(&mut self, canvas_in: usize, canvas_out: usize) {
        let mut affine = Affine::new();
        affine.invert_xy();
        affine.scale(5.3, 5.3);
        affine.rotate_by_degree(12.0);

        if canvas_in == 0 {
            self.combine();
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            affine.conversion(
                &self.canvas,
                output_canvas,
                InterpolationAlgorithm::Lanczos(Some(3)),
            );
        //            affine.conversion(&self.canvas,output_canvas,InterpolationAlgorithm::Bilinear);
        //            affine.conversion(&self.canvas,output_canvas,InterpolationAlgorithm::Bicubic(Some(-0.5)));
        } else if canvas_out == 0 {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            affine.conversion(
                input_canvas,
                self.canvas.layer_mut(self.canvas.current()).unwrap(),
                InterpolationAlgorithm::Bilinear,
            );
        } else {
            let input_canvas = &*self.append_canvas[canvas_in - 1].read().unwrap();
            let output_canvas = &mut *self.append_canvas[canvas_out - 1].write().unwrap();
            affine.conversion(
                input_canvas,
                output_canvas,
                InterpolationAlgorithm::Bilinear,
            );
        }
    }

    #[wasm_bindgen(js_name = imageLoader)]
    pub fn image_loader(&mut self, buffer: &[u8], interpolation: usize) {
        let interpolation = match interpolation {
            0 => Some(InterpolationAlgorithm::NearestNeighbor),
            1 => Some(InterpolationAlgorithm::Bilinear),
            2 => Some(InterpolationAlgorithm::Bicubic),
            3 => Some(InterpolationAlgorithm::Lanczos3),
            4 => Some(InterpolationAlgorithm::BicubicAlpha(Some(-1.0))),
            _ => None,
        };

        let r = draw_image_fit_screen(
            self.layer_mut(),
            buffer,
            interpolation.clone(),
            ImageAlign::Center,
        );
        match r {
            Err(error) => {
                if self.on_worker {
                    log(&format!("{:?}", error));
                } else {
                    alert(&format!("{:?}", error));
                }
            }
            Ok(image_buffer) => {
                log(&format!("{:?}", image_buffer.metadata()));
                self.tmp_canvas = Some((image_buffer, interpolation, ImageAlign::Center));
                self.combine();
            }
        }
    }

    #[wasm_bindgen(js_name = nextFrame)]
    pub fn next_frame(&mut self) -> f32 {
        let r = self.canvas.set_next(self.canvas.current());
        if r.is_ok() {
            self.canvas.wait(self.canvas.current()).unwrap_or(0) as f32 / 1000.0
        } else {
            0.0
        }
    }

    #[wasm_bindgen(js_name = imageDecoder)]
    pub fn image_decoder(&mut self, buffer: &[u8], verbose: usize) {
        self.image_decoder_select_canvas(buffer, verbose, 0);
        self.combine();
    }

    #[wasm_bindgen(js_name = imageEncoder)]
    pub fn image_encoder(&mut self, verbose: usize) -> Vec<u8> {
        self.image_encoder_select_canvas(0, verbose)
    }

    #[wasm_bindgen(js_name = jpegDecoder)]
    pub fn jpeg_decoder(&mut self, buffer: &[u8], verbose: usize) {
        self.image_decoder_select_canvas(buffer, verbose, 0);
    }

    #[wasm_bindgen(js_name = jpegDecoderSelectCanvas)]
    pub fn image_decoder_select_canvas(&mut self, buffer: &[u8], verbose: usize, number: usize) {
        if number > self.append_canvas.len() {
            return;
        }

        if number != 0 {
            let mut option = DecodeOptions {
                debug_flag: 0,
                drawer: &mut *self.append_canvas[number - 1].write().unwrap(),
            };
            let r = image_loader(buffer, &mut option);
            match r {
                Err(error) => {
                    log(&format!("{:?}", error));
                }
                Ok(s) => {
                    if let Some(warning) = s {
                        log(&format!("{:?}", warning));
                    }
                }
            }
        } else {
            let worker = self.on_worker;
            if !worker {
                let _ = flush_log();
                let _ = &self.canvas.set_verbose(write_log);
            }
            let mut option = DecodeOptions {
                debug_flag: verbose,
                drawer: &mut self.canvas,
            };

            let r = image_loader(buffer, &mut option);
            match r {
                Err(error) => {
                    if self.on_worker {
                        log(&format!("{:?}", error));
                    } else {
                        alert(&format!("{:?}", error));
                    }
                }
                Ok(s) => {
                    if let Some(warning) = s {
                        log(&format!("{:?}", warning));
                    }
                    log(&format!("{:?}", self.canvas.layers_len()));
                    self.combine();
                }
            }
        }
    }

    #[wasm_bindgen(js_name = imageEncoderSelectCanvas)]
    pub fn image_encoder_select_canvas(&mut self, number: usize, verbose: usize) -> Vec<u8> {
        if number > self.append_canvas.len() {
            return vec![0];
        }

        let worker = self.on_worker;
        if !worker {
            let _ = flush_log();
            let _ = &self.canvas.set_verbose(write_log);
        }

        if number == 0 {
            self.canvas.combine();
            let width = self.canvas.width() as usize;
            let height = self.canvas.height() as usize;
            let mut image = ImageBuffer::from_buffer(width, height, self.canvas.buffer().to_vec());
            let mut option = EncodeOptions {
                debug_flag: verbose,
                drawer: &mut image,
                options: None,
            };
            match image_encoder(&mut option, wml2::util::ImageFormat::Jpeg) {
                Ok(buffer) => buffer,
                Err(error) => {
                    log(&format!("{:?}", error));
                    vec![0]
                }
            }
        } else {
            let canvas = self.append_canvas[number - 1].write().unwrap();
            let width = canvas.width() as usize;
            let height = canvas.height() as usize;
            let mut image = ImageBuffer::from_buffer(width, height, canvas.buffer().to_vec());
            let mut option = EncodeOptions {
                debug_flag: verbose,
                drawer: &mut image,
                options: None,
            };
            match image_encoder(&mut option, wml2::util::ImageFormat::Jpeg) {
                Ok(buffer) => buffer,
                Err(error) => {
                    log(&format!("{:?}", error));
                    vec![0]
                }
            }
        }
    }

    /// Javascript bindCanvas() is bind rust canvas and Web Canvas.
    /// This function cannnot run on web worker.
    #[wasm_bindgen(js_name = bindCanvas)]
    pub fn bind_canvas(&mut self, canvas: &str) {
        let window = web_sys::window().unwrap();
        let document = window.document().unwrap();
        let canvas = document.get_element_by_id(canvas).unwrap();
        let canvas: web_sys::HtmlCanvasElement = canvas
            .dyn_into::<web_sys::HtmlCanvasElement>()
            .map_err(|_| ())
            .unwrap();

        let context = canvas
            .get_context("2d")
            .unwrap()
            .unwrap()
            .dyn_into::<web_sys::CanvasRenderingContext2d>()
            .unwrap();
        self.ctx = Some(context)
    }

    /// Javascript bindCanvas2() is bind rust canvas and Web Canvas 2nd.
    /// This function cannnot run on web worker.
    #[wasm_bindgen(js_name = bindCanvas2)]
    pub fn bind_canvas2(&mut self, canvas: &str) {
        let window = web_sys::window().unwrap();
        let document = window.document().unwrap();
        let canvas = document.get_element_by_id(canvas).unwrap();
        let canvas: web_sys::HtmlCanvasElement = canvas
            .dyn_into::<web_sys::HtmlCanvasElement>()
            .map_err(|_| ())
            .unwrap();

        let context = canvas
            .get_context("2d")
            .unwrap()
            .unwrap()
            .dyn_into::<web_sys::CanvasRenderingContext2d>()
            .unwrap();
        self.ctx2 = Some(context)
    }

    /// Javascript drawCanvas() draws binded WebCanvas.
    /// Must call bindCanvas2 before.
    /// This function cannnot run on web worker.
    #[wasm_bindgen(js_name = drawCanvas)]
    pub fn draw_canvas(&mut self, width: u32, height: u32) -> Result<(), JsValue> {
        if let Some(ctx) = &self.ctx {
            self.canvas.combine();
            let clamped = Clamped(self.canvas.buffer());
            let img = ImageData::new_with_u8_clamped_array_and_sh(clamped, width, height)?;
            ctx.put_image_data(&img, 0_f64, 0_f64)
        } else {
            Err(JsValue::FALSE)
        }
    }

    /// Javascript drawSelectCanvas() draws binded WebCanvas 1st.
    /// A no selects main canvas or append canvases
    /// Must call bindCanvas() before.
    /// This function cannnot run on web worker.
    #[wasm_bindgen(js_name = drawSelectCanvas)]
    pub fn draw_canvas_with_number(
        &mut self,
        width: u32,
        height: u32,
        no: usize,
    ) -> Result<(), JsValue> {
        if let Some(ctx) = &self.ctx {
            if no == 0 {
                let canvas = &mut self.canvas;
                canvas.combine();
                let clamped = Clamped(canvas.buffer());
                let img = ImageData::new_with_u8_clamped_array_and_sh(clamped, width, height)?;
                ctx.put_image_data(&img, 0_f64, 0_f64)
            } else {
                if self.append_canvas.len() > no {
                    return Err(JsValue::FALSE);
                }
                let canvas = &mut self.append_canvas[no - 1].write().unwrap();
                //                canvas.combine(); no impl
                let clamped = Clamped(canvas.buffer());
                let img = ImageData::new_with_u8_clamped_array_and_sh(clamped, width, height)?;
                ctx.put_image_data(&img, 0_f64, 0_f64)
            }
        } else {
            Err(JsValue::FALSE)
        }
    }

    #[wasm_bindgen(js_name = getImageData)]
    pub fn get_imagedata(&mut self, no: usize) -> Result<ImageData, JsValue> {
        if no == 0 {
            let width = self.width();
            let height = self.height();
            let canvas = &mut self.canvas;
            canvas.combine();
            let clamped = Clamped(canvas.buffer());
            ImageData::new_with_u8_clamped_array_and_sh(clamped, width, height)
        } else {
            if self.append_canvas.len() > no {
                return Err(JsValue::FALSE);
            }
            let canvas = &mut self.append_canvas[no - 1].write().unwrap();
            //            canvas.combine(); noimpl
            let clamped = Clamped(canvas.buffer());
            ImageData::new_with_u8_clamped_array_and_sh(clamped, self.width(), self.height())
        }
    }

    #[wasm_bindgen(js_name = getImageDataTransparent)]
    pub fn get_imagedata_transparent(&mut self, no: usize) -> Result<ImageData, JsValue> {
        if no == 0 {
            let width = self.width();
            let height = self.height();
            let canvas = &mut self.canvas;
            canvas.combine_transparent();
            let clamped = Clamped(canvas.buffer());
            ImageData::new_with_u8_clamped_array_and_sh(clamped, width, height)
        } else {
            if self.append_canvas.len() > no {
                return Err(JsValue::FALSE);
            }
            let canvas = &mut self.append_canvas[no - 1].write().unwrap();
            let clamped = Clamped(canvas.buffer());
            ImageData::new_with_u8_clamped_array_and_sh(clamped, self.width(), self.height())
        }
    }

    pub fn combine(&mut self) {
        self.canvas.combine();
    }

    #[wasm_bindgen(js_name = isAnimation)]
    pub fn is_animation(&self) -> bool {
        self.canvas.is_animation()
    }

    #[wasm_bindgen(js_name = drawCanvas2)]
    pub fn draw_canvas2(&mut self, width: u32, height: u32) -> Result<(), JsValue> {
        if self.append_canvas.is_empty() {
            return Err(JsValue::FALSE);
        }
        if let Some(ctx) = &self.ctx2 {
            let canvas = &mut self.append_canvas[0].write().unwrap();
            let clamped = Clamped(canvas.buffer());
            let img = ImageData::new_with_u8_clamped_array_and_sh(clamped, width, height)?;
            ctx.put_image_data(&img, 0_f64, 0_f64)
        } else {
            Err(JsValue::FALSE)
        }
    }

    #[wasm_bindgen(js_name = drawSelectCanvas2)]
    pub fn draw_canvas2_with_number(
        &mut self,
        width: u32,
        height: u32,
        no: usize,
    ) -> Result<(), JsValue> {
        if let Some(ctx) = &self.ctx2 {
            if no == 0 {
                let canvas = &mut self.canvas;
                canvas.combine();
                let clamped = Clamped(canvas.buffer());
                let img = ImageData::new_with_u8_clamped_array_and_sh(clamped, width, height)?;
                ctx.put_image_data(&img, 0_f64, 0_f64)
            } else {
                if self.append_canvas.len() > no {
                    return Err(JsValue::FALSE);
                }
                let canvas = &mut self.append_canvas[no - 1].write().unwrap();
                //canvas.combine();
                let clamped = Clamped(canvas.buffer());
                let img = ImageData::new_with_u8_clamped_array_and_sh(clamped, width, height)?;
                ctx.put_image_data(&img, 0_f64, 0_f64)
            }
        } else {
            Err(JsValue::FALSE)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Universe;
    use paintcore::canvas::Screen;

    use paintcore::prelude::*;

    fn create_test_brush(universe: &mut Universe) -> u32 {
        universe
            .create_brush(
                "circle".to_string(),
                9,
                9,
                9.0,
                1.0,
                1.0,
                0.2,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                42,
            )
            .unwrap()
    }

    fn paint_center(universe: &mut Universe, brush_id: u32, argb: u32) {
        let dab_count = universe
            .brush_sample_solid(brush_id, 8.5, 8.5, 1.0, 0.0, 0.0, 0.0, 0.0, argb)
            .unwrap();
        assert_eq!(dab_count, 1);
    }

    #[test]
    fn eraser_brush_removes_alpha_from_only_the_current_layer() {
        let mut universe = Universe::new(16, 16);
        let base_brush = create_test_brush(&mut universe);
        paint_center(&mut universe, base_brush, 0xffff_0000);

        universe.add_layer("top".to_string(), 16, 16);
        universe.set_current("top".to_string());
        let top_brush = create_test_brush(&mut universe);
        paint_center(&mut universe, top_brush, 0xff00_00ff);

        let eraser = create_test_brush(&mut universe);
        universe
            .brush_sample_eraser(eraser, 8.5, 8.5, 1.0, 0.0, 0.0, 0.0, 0.0)
            .unwrap();

        let offset = (8 * 16 + 8) * 4;
        let base = universe
            .canvas
            .layer_mut("main".to_string())
            .unwrap()
            .buffer();
        assert_eq!(&base[offset..offset + 4], &[255, 0, 0, 255]);

        let top = universe
            .canvas
            .layer_mut("top".to_string())
            .unwrap()
            .buffer();
        assert_eq!(&top[offset..offset + 4], &[0, 0, 0, 0]);
    }

    #[test]
    fn deleting_current_layer_keeps_drawing_on_main() {
        let mut universe = Universe::new(16, 16);
        universe.add_layer("top".to_string(), 16, 16);
        universe.set_current("top".to_string());

        universe.delete_layer("top".to_string()).unwrap();

        assert_eq!(universe.canvas.current(), "main");
        let brush = create_test_brush(&mut universe);
        paint_center(&mut universe, brush, 0xffff_0000);
    }

    #[test]
    fn deleting_other_layer_preserves_current_selection() {
        let mut universe = Universe::new(16, 16);
        universe.add_layer("top".to_string(), 16, 16);
        universe.add_layer("keep".to_string(), 16, 16);
        universe.set_current("keep".to_string());

        universe.delete_layer("top".to_string()).unwrap();

        assert_eq!(universe.canvas.current(), "keep");
    }

    #[test]
    fn destroy_brush_releases_the_brush_id() {
        let mut universe = Universe::new(16, 16);
        let brush_id = create_test_brush(&mut universe);

        assert!(universe.release_brush(brush_id));
        assert!(!universe.release_brush(brush_id));
    }

    #[test]
    fn flood_with_gap_and_canvas_flood_mask_work() {
        let mut universe = Universe::new(16, 16);
        {
            let layer = universe.layer_mut();
            Painter::new(layer)
                .clear_color(Color::rgb(255, 255, 255))
                .set_rgb(0, 0, 0)
                .line(3, 3, 12, 3)
                .line(3, 3, 3, 12)
                .line(3, 12, 12, 12)
                .line(12, 3, 12, 6)
                .line(12, 9, 12, 12);
        }
        assert!(universe.flood_fill_with_gap(7, 7, 0, false, false, 1, 0xffff_0000));
        assert_eq!(
            Painter::new(universe.layer_mut()).pick(7, 7),
            Some(Color::rgb(255, 0, 0))
        );
        assert_eq!(
            Painter::new(universe.layer_mut()).pick(0, 0),
            Some(Color::rgb(255, 255, 255))
        );

        let mask_id = universe.create_canvas_flood_mask(0, 0, 0, false, false, 0);
        assert_eq!(universe.mask_coverage(mask_id, 0, 0).unwrap(), 255);
        assert_eq!(universe.mask_coverage(mask_id, 7, 7).unwrap(), 0);
    }

    #[test]
    fn enhanced_brushes_and_effects_work() {
        let mut universe = Universe::new(16, 16);
        let cal = universe.create_calligraphy_brush(8, 2, 0.5, 8.0, 1.0, 1.0, 0.2, 0.5, 1.0, 1);
        let bristle = universe.create_bristle_brush(8, 6, 8.0, 1.0, 1.0, 0.2, 0.0, 0.0, 2);
        let smudge = universe.create_smudge_brush(6, 6.0, 0.25, 0.8, 0.0, 3);
        let wet = universe.create_wet_mix_brush(6, 6.0, 1.0, 1.0, 0.25, 0.5, 0.5, 0.0, 4);

        assert!(
            universe
                .brush_sample_solid(cal, 8.0, 8.0, 1.0, 0.5, 0.0, 0.0, 0.0, 0xffff_0000)
                .unwrap()
                >= 1
        );
        assert!(
            universe
                .brush_sample_solid(bristle, 4.0, 4.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0xff00_ff00)
                .unwrap()
                >= 1
        );
        assert!(
            universe
                .brush_sample_solid(smudge, 8.0, 8.0, 1.0, 0.0, 0.0, 0.0, 2.0, 0xff00_0000)
                .unwrap()
                >= 1
        );
        assert!(
            universe
                .brush_sample_solid(wet, 12.0, 12.0, 1.0, 0.0, 0.0, 0.0, 3.0, 0xff00_00ff)
                .unwrap()
                >= 1
        );

        let hist = universe.histogram_luminance();
        assert_eq!(hist.len(), 256);
        assert_eq!(hist.iter().sum::<u32>(), 16 * 16);

        universe.threshold(0, 0, 128);
        universe.mosaic(0, 0, 2);
        let px = Painter::new(&mut universe.canvas).pick(0, 0).unwrap();
        assert!(px.red == 0 || px.red == 255);
    }
}
