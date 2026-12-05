use paintcore::image_compat::{ImageFormat, RgbaImage, load_from_memory};
use paintcore::prelude::*;

#[test]
fn painter_draws_primitives_and_picks_pixels_on_layer() {
    let mut layer = Layer::new("draw".to_string(), 32, 32);
    let mut painter = Painter::new(&mut layer);

    painter
        .clear_color(Color::rgb(10, 20, 30))
        .set_rgb(200, 100, 50)
        .point(5, 6)
        .line(0, 0, 10, 0)
        .rect(12, 12, 20, 20)
        .circle(24, 24, 4);

    assert_eq!(painter.pick(5, 6), Some(Color::rgb(200, 100, 50)));
    assert_eq!(painter.pick(0, 0), Some(Color::rgb(200, 100, 50)));
    assert_eq!(painter.pick(12, 12), Some(Color::rgb(200, 100, 50)));
    assert_eq!(painter.pick(1, 1), Some(Color::rgb(10, 20, 30)));
    assert_eq!(painter.pick(32, 0), None);
}

#[test]
fn painter_fills_and_strokes_paths_with_paint_and_opacity() {
    let mut canvas = Canvas::new(32, 32);
    let rect_cmd = [
        Command::MoveTo(4.0, 4.0),
        Command::Line(20.0, 4.0),
        Command::Line(20.0, 20.0),
        Command::Line(4.0, 20.0),
        Command::Close,
    ];

    {
        let mut painter = Painter::new(&mut canvas);
        painter
            .clear_color(Color::rgb(0, 0, 0))
            .set_rgb(255, 0, 0)
            .fill_path(&rect_cmd)
            .set_rgb(0, 255, 0)
            .set_stroke_width(2.0)
            .stroke_path(&rect_cmd);
    }

    let mut reader = Painter::new(&mut canvas);
    assert_eq!(reader.pick(12, 12), Some(Color::rgb(255, 0, 0)));
    assert_eq!(reader.pick(4, 12), Some(Color::rgb(0, 255, 0)));
}

#[test]
fn painter_brush_stroke_and_flood_fill_work() {
    let mut layer = Layer::new("brush".to_string(), 32, 32);
    let mut painter = Painter::new(&mut layer);
    painter.clear_color(Color::rgb(255, 255, 255));

    // Draw a closed box and flood-fill its interior
    painter
        .set_rgb(0, 0, 0)
        .rect(4, 4, 16, 16)
        .set_rgb(0, 128, 255)
        .flood_fill(10, 10);
    assert_eq!(painter.pick(10, 10), Some(Color::rgb(0, 128, 255)));
    assert_eq!(painter.pick(1, 1), Some(Color::rgb(255, 255, 255)));

    // Draw a brush stroke on top
    let mut stroke = BrushStroke::new(BrushTip::circle(4), BrushSettings::default(), 42);
    let samples = [
        StrokeSample::new(20.0, 20.0, 1.0, 0.0),
        StrokeSample::new(28.0, 20.0, 1.0, 10.0),
    ];
    painter
        .set_rgb(255, 0, 128)
        .draw_brush_stroke(&mut stroke, &samples);
    let px = painter.pick(24, 20).expect("in bounds");
    assert!(px.red > 200);
}

#[test]
fn painter_filters_and_rgba_image_save_roundtrip() {
    let mut img = RgbaImage::new(16, 16).expect("create image");
    {
        let mut painter = Painter::new(&mut img);
        painter
            .clear_color(Color::rgb(100, 150, 200))
            .brightness(20.0)
            .expect("brightness")
            .grayscale()
            .expect("grayscale");

        let px = painter.pick(8, 8).expect("in bounds");
        assert_eq!(px.red, px.green);
        assert_eq!(px.green, px.blue);

        let png = painter.encode_to_vec(ImageFormat::Png).expect("encode png");
        let decoded = load_from_memory(&png).expect("decode png");
        assert_eq!(decoded.image.dimensions(), (16, 16));
    }

    let tmp_dir = std::env::temp_dir();
    let out_path = tmp_dir.join(format!("paintcore_painter_test_{}.png", std::process::id()));
    {
        let painter = Painter::new(&mut img);
        painter.save(&out_path).expect("save png");
    }
    let bytes = std::fs::read(&out_path).expect("read saved png");
    let _ = std::fs::remove_file(&out_path);
    let decoded = load_from_memory(&bytes).expect("decode saved png");
    assert_eq!(decoded.image.dimensions(), (16, 16));
}

#[test]
fn painter_composite_and_clip_mask_work() {
    let mut dst = Layer::new("dst".to_string(), 16, 16);
    let mut src = Layer::new("src".to_string(), 8, 8);
    Painter::new(&mut src).clear_color(Color::rgb(200, 100, 50));

    let mask = Mask::from_rect(16, 16, 4, 4, 8, 8);
    let mut painter = Painter::new(&mut dst);
    painter
        .clear_color(Color::rgb(20, 20, 20))
        .set_clip_mask(ClipMask::new(&mask, 0, 0))
        .composite_screen(&src, 0, 0)
        .clear_clip_mask();

    // (2, 2) is outside clip mask -> stays background
    assert_eq!(painter.pick(2, 2), Some(Color::rgb(20, 20, 20)));
    // (6, 6) is inside clip mask and src -> receives src
    assert_eq!(painter.pick(6, 6), Some(Color::rgb(200, 100, 50)));
}
