use paintcore::canvas::Screen;
use paintcore::color::{
    auto_brightness, brightness_control, gamma_control, histogram, invert_crcb, saturation_control,
};
use paintcore::filter::{drop_shadow, filter, harris, mosaic, noise, object_extract, threshold};
use paintcore::layer::Layer;
use paintcore::paint::Color;
use paintcore::painter::Painter;

fn layer(width: u32, height: u32, pixels: &[[u8; 4]]) -> Layer {
    let buffer = pixels
        .iter()
        .flat_map(|pixel| pixel.iter().copied())
        .collect();
    Layer::new_in("test".to_string(), buffer, width, height)
}

#[test]
fn gamma_control_preserves_alpha_and_changes_channels() {
    let src = layer(1, 1, &[[64, 128, 192, 77]]);
    let mut dest = Layer::tmp(1, 1);

    gamma_control(&src, &mut dest, 2.0).unwrap();

    assert!(dest.buffer()[0] > src.buffer()[0]);
    assert!(dest.buffer()[1] > src.buffer()[1]);
    assert!(dest.buffer()[2] > src.buffer()[2]);
    assert_eq!(dest.buffer()[3], 77);
}

#[test]
fn saturation_zero_outputs_luminance_gray() {
    let src = layer(1, 1, &[[200, 100, 50, 255]]);
    let mut dest = Layer::tmp(1, 1);

    saturation_control(&src, &mut dest, 0.0).unwrap();

    assert_eq!(dest.buffer()[0], dest.buffer()[1]);
    assert_eq!(dest.buffer()[1], dest.buffer()[2]);
    assert_eq!(dest.buffer()[3], 255);
}

#[test]
fn brightness_and_auto_brightness_clamp_output() {
    let src = layer(2, 1, &[[10, 20, 30, 255], [200, 210, 220, 128]]);
    let mut bright = Layer::tmp(2, 1);
    let mut leveled = Layer::tmp(2, 1);

    brightness_control(&src, &mut bright, 80.0).unwrap();
    auto_brightness(&src, &mut leveled).unwrap();

    assert_eq!(&bright.buffer()[0..4], &[90, 100, 110, 255]);
    assert_eq!(bright.buffer()[7], 128);
    assert_eq!(leveled.buffer()[0], 0);
    assert_eq!(leveled.buffer()[6], 255);
}

#[test]
fn invert_crcb_changes_chroma_without_touching_alpha() {
    let src = layer(1, 1, &[[220, 40, 40, 99]]);
    let mut dest = Layer::tmp(1, 1);

    invert_crcb(&src, &mut dest).unwrap();

    assert_ne!(&dest.buffer()[0..3], &src.buffer()[0..3]);
    assert_eq!(dest.buffer()[3], 99);
}

#[test]
fn object_extract_makes_corner_colored_background_transparent() {
    let src = layer(
        3,
        3,
        &[
            [10, 10, 10, 255],
            [10, 10, 10, 255],
            [10, 10, 10, 255],
            [10, 10, 10, 255],
            [240, 240, 240, 255],
            [10, 10, 10, 255],
            [10, 10, 10, 255],
            [10, 10, 10, 255],
            [10, 10, 10, 255],
        ],
    );
    let mut dest = Layer::tmp(3, 3);

    object_extract(&src, &mut dest, 40.0).unwrap();

    assert_eq!(dest.buffer()[3], 0);
    assert_eq!(dest.buffer()[(4 * 4) + 3], 255);
}

#[test]
fn harris_corner_filter_outputs_corner_response() {
    let src = layer(
        5,
        5,
        &[
            [0, 0, 0, 255],
            [0, 0, 0, 255],
            [0, 0, 0, 255],
            [0, 0, 0, 255],
            [0, 0, 0, 255],
            [0, 0, 0, 255],
            [255, 255, 255, 255],
            [255, 255, 255, 255],
            [255, 255, 255, 255],
            [255, 255, 255, 255],
            [0, 0, 0, 255],
            [255, 255, 255, 255],
            [255, 255, 255, 255],
            [255, 255, 255, 255],
            [255, 255, 255, 255],
            [0, 0, 0, 255],
            [255, 255, 255, 255],
            [255, 255, 255, 255],
            [255, 255, 255, 255],
            [255, 255, 255, 255],
            [0, 0, 0, 255],
            [255, 255, 255, 255],
            [255, 255, 255, 255],
            [255, 255, 255, 255],
            [255, 255, 255, 255],
        ],
    );
    let mut dest = Layer::tmp(5, 5);

    harris(&src, &mut dest, 0.05, 0.04).unwrap();

    assert!(dest.buffer().chunks_exact(4).any(|pixel| pixel[0] == 255));
}

#[test]
fn filter_dispatch_exposes_notion_todo_filter_names() {
    let src = layer(1, 1, &[[64, 128, 192, 255]]);
    let mut dest = Layer::tmp(1, 1);

    for name in [
        "gamma",
        "colorCurve",
        "invertCrCb",
        "saturation",
        "brightness",
        "autoBrightness",
        "objectExtract",
        "cornerDetect",
        "harris",
        "threshold",
        "noise",
        "mosaic",
        "dropShadow",
    ] {
        filter(&src, &mut dest, name).unwrap();
    }
}

#[test]
fn histogram_counts_channels_and_luminance() {
    let src = layer(2, 1, &[[10, 20, 30, 255], [200, 200, 200, 128]]);
    let hist = histogram(&src);
    assert_eq!(hist.pixel_count, 2);
    assert_eq!(hist.red[10], 1);
    assert_eq!(hist.red[200], 1);
    assert_eq!(hist.green[20], 1);
    assert_eq!(hist.blue[30], 1);
    assert_eq!(hist.alpha[255], 1);
    assert_eq!(hist.alpha[128], 1);
    assert_eq!(hist.luminance[200], 1);
}

#[test]
fn threshold_noise_and_mosaic_transform_pixels() {
    let src = layer(
        2,
        2,
        &[
            [20, 20, 20, 255],
            [220, 220, 220, 180],
            [40, 40, 40, 255],
            [200, 200, 200, 255],
        ],
    );

    let mut bin = Layer::tmp(2, 2);
    threshold(&src, &mut bin, 128).unwrap();
    assert_eq!(&bin.buffer()[0..4], &[0, 0, 0, 255]);
    assert_eq!(&bin.buffer()[4..8], &[255, 255, 255, 180]);

    let mut noisy = Layer::tmp(2, 2);
    noise(&src, &mut noisy, 20.0, 42).unwrap();
    assert_ne!(noisy.buffer(), src.buffer());
    assert_eq!(noisy.buffer()[7], 180);
    assert!(noise(&src, &mut noisy, -1.0, 1).is_err());

    let mut pix = Layer::tmp(2, 2);
    mosaic(&src, &mut pix, 2).unwrap();
    assert_eq!(&pix.buffer()[0..4], &pix.buffer()[4..8]);
    assert_eq!(&pix.buffer()[0..4], &pix.buffer()[12..16]);
    assert!(mosaic(&src, &mut pix, 0).is_err());
}

#[test]
fn drop_shadow_renders_offset_shadow_behind_foreground() {
    let mut src = Layer::new("fg".to_string(), 16, 16);
    Painter::new(&mut src)
        .set_rgb(255, 0, 0)
        .fill_rect(4, 4, 4, 4);

    let mut dest = Layer::tmp(16, 16);
    drop_shadow(&src, &mut dest, 3, 3, 1, Color::rgba(0, 0, 0, 200)).unwrap();

    // Foreground stays red
    assert_eq!(
        Painter::new(&mut dest).pick(5, 5),
        Some(Color::rgb(255, 0, 0))
    );
    // Shifted shadow area has dark alpha
    let shadow_px = Painter::new(&mut dest).pick(8, 8).unwrap();
    assert!(shadow_px.alpha > 0);
    assert_eq!(shadow_px.red, 0);
    // Far corner stays transparent
    assert_eq!(
        Painter::new(&mut dest).pick(0, 0),
        Some(Color::rgba(0, 0, 0, 0))
    );
}
