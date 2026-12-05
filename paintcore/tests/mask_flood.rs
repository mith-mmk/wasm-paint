use paintcore::prelude::*;

fn layer(width: u32, height: u32, pixels: &[[u8; 4]]) -> Layer {
    let mut layer = Layer::new("test".to_string(), width, height);
    for (target, pixel) in layer.buffer_mut().chunks_exact_mut(4).zip(pixels) {
        target.copy_from_slice(pixel);
    }
    layer
}

#[test]
fn mask_boolean_operations_preserve_coverage() {
    let a = Mask::from_coverage(3, 1, vec![255, 128, 0]).unwrap();
    let b = Mask::from_coverage(3, 1, vec![0, 128, 255]).unwrap();
    assert_eq!(a.union(&b).unwrap().coverage(), &[255, 128, 255]);
    assert_eq!(a.intersect(&b).unwrap().coverage(), &[0, 128, 0]);
    assert_eq!(a.difference(&b).unwrap().coverage(), &[255, 64, 0]);
    assert!(a.union(&Mask::new(1, 1)).is_err());
}

#[test]
fn rect_mask_clips_and_inverts() {
    let mut mask = Mask::from_rect(3, 2, -1, 0, 3, 1);
    assert_eq!(mask.coverage(), &[255, 255, 0, 0, 0, 0]);
    mask.invert();
    assert_eq!(mask.coverage(), &[0, 0, 255, 255, 255, 255]);
}

#[test]
fn grow_shrink_and_feather_have_defined_edges() {
    let mut point = Mask::new(5, 5);
    point.set(2, 2, 255);
    let grown = point.grow(1);
    assert_eq!(grown.coverage().iter().filter(|&&v| v == 255).count(), 9);
    assert_eq!(grown.shrink(1).get(2, 2), 255);
    assert_eq!(grown.shrink(1).get(1, 1), 0);

    let feathered = point.feather(1);
    assert!(feathered.get(2, 2) > feathered.get(1, 2));
    assert!(feathered.get(1, 2) > 0);
    assert_eq!(feathered.get(0, 0), 0);
}

#[test]
fn morphology_handles_unbounded_radius() {
    let mut point = Mask::new(64, 64);
    point.set(32, 32, 255);
    let grown = point.grow(u32::MAX);
    assert!(grown.coverage().iter().all(|&value| value == 255));

    let full = Mask::from_rect(64, 64, 0, 0, 64, 64);
    let shrunk = full.shrink(u32::MAX);
    assert!(shrunk.coverage().iter().all(|&value| value == 0));
}

#[test]
fn fill_mask_uses_gradient_and_coverage() {
    let mut target = Layer::new("target".to_string(), 3, 1);
    let mask = Mask::from_coverage(3, 1, vec![255, 128, 0]).unwrap();
    let paint = Paint::LinearGradient(LinearGradient {
        start: (0.0, 0.0),
        end: (3.0, 0.0),
        stops: vec![
            ColorStop::new(0.0, Color::rgb(255, 0, 0)),
            ColorStop::new(1.0, Color::rgb(0, 0, 255)),
        ],
        spread: SpreadMode::Pad,
        units: PaintUnits::UserSpaceOnUse,
        transform: PaintTransform::IDENTITY,
        interpolation: GradientInterpolation::Srgb,
    });
    fill_mask(&mut target, &mask, 0, 0, &paint, DrawOptions::default());
    assert_eq!(target.buffer()[3], 255);
    assert!((126..=129).contains(&target.buffer()[7]));
    assert_eq!(&target.buffer()[8..12], &[0, 0, 0, 0]);
}

#[test]
fn draw_options_clip_mask_multiplies_source_coverage() {
    let mut target = Layer::new("target".to_string(), 3, 1);
    let clip = Mask::from_coverage(2, 1, vec![255, 128]).unwrap();
    fill_rect_with_options(
        &mut target,
        0,
        0,
        3,
        1,
        Color::rgb(255, 0, 0),
        DrawOptions {
            clip_mask: Some(ClipMask::new(&clip, 1, 0)),
            ..DrawOptions::default()
        },
    );
    assert_eq!(&target.buffer()[0..4], &[0, 0, 0, 0]);
    assert_eq!(&target.buffer()[4..8], &[255, 0, 0, 255]);
    assert_eq!(&target.buffer()[8..11], &[255, 0, 0]);
    assert!((127..=128).contains(&target.buffer()[11]));
}

#[test]
fn flood_tolerance_and_reference_surface_are_independent() {
    let reference = layer(
        3,
        1,
        &[[10, 10, 10, 255], [14, 10, 10, 255], [20, 10, 10, 255]],
    );
    let exact = flood_mask(&reference, 0, 0, FloodOptions::default());
    assert_eq!(exact.coverage(), &[255, 0, 0]);
    let tolerant = flood_mask(
        &reference,
        0,
        0,
        FloodOptions {
            tolerance: 4,
            ..FloodOptions::default()
        },
    );
    assert_eq!(tolerant.coverage(), &[255, 255, 0]);

    let mut target = Layer::new("target".to_string(), 3, 1);
    fill_mask(
        &mut target,
        &tolerant,
        0,
        0,
        &Paint::Solid(Color::rgb(0, 255, 0)),
        DrawOptions::default(),
    );
    assert_eq!(&target.buffer()[0..4], &[0, 255, 0, 255]);
    assert_eq!(reference.buffer()[0], 10);
}

#[test]
fn flood_rgb_and_rgba_comparison_differ_on_alpha() {
    let reference = layer(2, 1, &[[40, 50, 60, 10], [40, 50, 60, 200]]);
    let rgb = flood_mask(&reference, 0, 0, FloodOptions::default());
    assert_eq!(rgb.coverage(), &[255, 255]);
    let rgba = flood_mask(
        &reference,
        0,
        0,
        FloodOptions {
            color_mode: FloodColorMode::Rgba,
            ..FloodOptions::default()
        },
    );
    assert_eq!(rgba.coverage(), &[255, 0]);
}

#[test]
fn flood_four_and_eight_connectivity_differ_for_diagonals() {
    let reference = layer(
        2,
        2,
        &[
            [1, 1, 1, 255],
            [2, 2, 2, 255],
            [2, 2, 2, 255],
            [1, 1, 1, 255],
        ],
    );
    let four = flood_mask(&reference, 0, 0, FloodOptions::default());
    assert_eq!(four.coverage().iter().filter(|&&v| v != 0).count(), 1);
    let eight = flood_mask(
        &reference,
        0,
        0,
        FloodOptions {
            connectivity: FloodConnectivity::Eight,
            ..FloodOptions::default()
        },
    );
    assert_eq!(eight.coverage().iter().filter(|&&v| v != 0).count(), 2);
}

#[test]
fn flood_boundaries_and_huge_masks_fail_safely() {
    let reference = layer(1, 1, &[[1, 2, 3, 4]]);
    assert_eq!(
        flood_mask(&reference, -1, 0, FloodOptions::default()).coverage(),
        &[0]
    );
    assert_eq!(
        flood_mask(&reference, 1, 0, FloodOptions::default()).coverage(),
        &[0]
    );
    assert!(Mask::try_new(u32::MAX, u32::MAX).is_err());
    assert!(Mask::from_coverage(2, 2, vec![0; 3]).is_err());
}

#[test]
fn flood_gap_closing_seals_small_gaps_without_leaking() {
    let mut reference = Layer::new("lines".to_string(), 16, 16);
    {
        let mut p = Painter::new(&mut reference);
        p.clear_color(Color::rgb(255, 255, 255));
        p.set_rgb(0, 0, 0);
        // Box from (3, 3) to (12, 12) with a 2px gap on the right wall at (12, 7..=8)
        p.line(3, 3, 12, 3)
            .line(3, 3, 3, 12)
            .line(3, 12, 12, 12)
            .line(12, 3, 12, 6)
            .line(12, 9, 12, 12);
    }

    let leaked = flood_mask(&reference, 7, 7, FloodOptions::default());
    assert_eq!(leaked.get(0, 0), 255);

    let sealed = flood_mask(
        &reference,
        7,
        7,
        FloodOptions {
            gap_closing: 1,
            ..FloodOptions::default()
        },
    );
    assert_eq!(sealed.get(7, 7), 255);
    assert_eq!(sealed.get(0, 0), 0);
    assert_eq!(sealed.get(15, 15), 0);
}

#[test]
fn flood_mask_layers_combines_multiple_reference_layers() {
    let mut top_left = Layer::new("tl".to_string(), 16, 16);
    Painter::new(&mut top_left)
        .set_rgb(0, 0, 0)
        .line(3, 3, 12, 3)
        .line(3, 3, 3, 12);

    let mut bottom_right = Layer::new("br".to_string(), 16, 16);
    Painter::new(&mut bottom_right)
        .set_rgb(0, 0, 0)
        .line(3, 12, 12, 12)
        .line(12, 3, 12, 12);

    let mask = flood_mask_layers(
        &[&top_left, &bottom_right],
        7,
        7,
        FloodOptions {
            color_mode: FloodColorMode::Rgba,
            ..FloodOptions::default()
        },
    );
    assert_eq!(mask.get(7, 7), 255);
    assert_eq!(mask.get(0, 0), 0);

    let mut fill_target = Layer::new("fill".to_string(), 16, 16);
    Painter::new(&mut fill_target)
        .set_rgb(255, 0, 0)
        .flood_fill_layers(
            &[&top_left, &bottom_right],
            7,
            7,
            FloodOptions {
                color_mode: FloodColorMode::Rgba,
                ..FloodOptions::default()
            },
        );
    assert_eq!(
        Painter::new(&mut fill_target).pick(7, 7),
        Some(Color::rgb(255, 0, 0))
    );
    assert_eq!(
        Painter::new(&mut fill_target).pick(0, 0),
        Some(Color::rgba(0, 0, 0, 0))
    );
}

#[test]
fn canvas_flood_mask_uses_enabled_layers_only() {
    let mut canvas = Canvas::new(16, 16);
    canvas.add_layer("a".to_string(), 16, 16, 0, 0).unwrap();
    canvas.add_layer("b".to_string(), 16, 16, 0, 0).unwrap();
    canvas
        .add_layer("disabled".to_string(), 16, 16, 0, 0)
        .unwrap();

    if let Some(a) = canvas.layer_mut("a".to_string()) {
        Painter::new(a)
            .set_rgb(0, 0, 0)
            .line(3, 3, 12, 3)
            .line(3, 3, 3, 12);
    }
    if let Some(b) = canvas.layer_mut("b".to_string()) {
        Painter::new(b)
            .set_rgb(0, 0, 0)
            .line(3, 12, 12, 12)
            .line(12, 3, 12, 12);
    }
    if let Some(d) = canvas.layer_mut("disabled".to_string()) {
        Painter::new(d).set_rgb(255, 0, 0).line(7, 3, 7, 12);
    }
    canvas.set_disable("disabled".to_string()).unwrap();

    let mask = canvas.flood_mask(
        5,
        7,
        FloodOptions {
            color_mode: FloodColorMode::Rgba,
            ..FloodOptions::default()
        },
    );
    // Disabled divider at x=7 should not block flood across to x=9
    assert_eq!(mask.get(5, 7), 255);
    assert_eq!(mask.get(9, 7), 255);
    assert_eq!(mask.get(0, 0), 0);
}
