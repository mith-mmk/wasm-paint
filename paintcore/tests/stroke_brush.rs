use paintcore::prelude::*;

fn line_commands() -> Vec<Command> {
    vec![Command::MoveTo(10.0, 10.0), Command::Line(30.0, 10.0)]
}

#[test]
fn stroke_caps_have_distinct_endpoint_coverage() {
    let mut style = StrokeStyle {
        width: 8.0,
        ..StrokeStyle::default()
    };
    style.cap = StrokeCap::Butt;
    let butt = rasterize_stroke_mask(&line_commands(), 48, 24, 0.0, 0.0, &style);
    style.cap = StrokeCap::Round;
    let round = rasterize_stroke_mask(&line_commands(), 48, 24, 0.0, 0.0, &style);
    style.cap = StrokeCap::Square;
    let square = rasterize_stroke_mask(&line_commands(), 48, 24, 0.0, 0.0, &style);
    assert_eq!(butt.get(7, 10), 0);
    assert!(round.get(7, 10) > 0);
    assert!(square.get(7, 10) > 0);
}

#[test]
fn miter_limit_falls_back_to_bevel() {
    let commands = vec![
        Command::MoveTo(10.0, 30.0),
        Command::Line(20.0, 20.0),
        Command::Line(30.0, 30.0),
    ];
    let sharp = rasterize_stroke_mask(
        &commands,
        40,
        40,
        0.0,
        0.0,
        &StrokeStyle {
            width: 10.0,
            join: StrokeJoin::Miter,
            miter_limit: 10.0,
            ..StrokeStyle::default()
        },
    );
    let limited = rasterize_stroke_mask(
        &commands,
        40,
        40,
        0.0,
        0.0,
        &StrokeStyle {
            width: 10.0,
            join: StrokeJoin::Miter,
            miter_limit: 1.0,
            ..StrokeStyle::default()
        },
    );
    assert!(sharp.get(20, 13) > limited.get(20, 13));
}

#[test]
fn closed_strokes_join_at_the_close_seam() {
    let commands = vec![
        Command::MoveTo(8.0, 8.0),
        Command::Line(16.0, 8.0),
        Command::Line(16.0, 16.0),
        Command::Line(8.0, 16.0),
        Command::Close,
    ];
    let mask = rasterize_stroke_mask(
        &commands,
        24,
        24,
        0.0,
        0.0,
        &StrokeStyle {
            width: 4.0,
            join: StrokeJoin::Miter,
            cap: StrokeCap::Butt,
            ..StrokeStyle::default()
        },
    );
    assert!(mask.get(6, 6) > 0);
}

#[test]
fn offscreen_strokes_are_clipped_before_raster_allocation() {
    let commands = vec![Command::MoveTo(-1.0e10, 2.0), Command::Line(1.0e10, 2.0)];
    let mask = rasterize_stroke_mask(&commands, 4, 4, 0.0, 0.0, &StrokeStyle::default());
    assert_eq!(mask.coverage().len(), 16);
}

#[test]
fn dash_and_offset_define_on_off_intervals() {
    let commands = vec![Command::MoveTo(5.0, 10.0), Command::Line(45.0, 10.0)];
    let style = StrokeStyle {
        width: 4.0,
        cap: StrokeCap::Butt,
        dash: vec![5.0, 5.0],
        ..StrokeStyle::default()
    };
    let mask = rasterize_stroke_mask(&commands, 52, 20, 0.0, 0.0, &style);
    assert!(mask.get(7, 10) > 0);
    assert_eq!(mask.get(12, 10), 0);

    let offset = rasterize_stroke_mask(
        &commands,
        52,
        20,
        0.0,
        0.0,
        &StrokeStyle {
            dash_offset: 5.0,
            ..style
        },
    );
    assert_eq!(offset.get(7, 10), 0);
    assert!(offset.get(12, 10) > 0);
}

#[test]
fn a_continuous_dash_preserves_joins_and_only_caps_its_endpoints() {
    let commands = vec![
        Command::MoveTo(10.0, 30.0),
        Command::Line(20.0, 20.0),
        Command::Line(30.0, 30.0),
    ];
    for join in [StrokeJoin::Miter, StrokeJoin::Round, StrokeJoin::Bevel] {
        for cap in [StrokeCap::Butt, StrokeCap::Round, StrokeCap::Square] {
            let solid = StrokeStyle {
                width: 10.0,
                join,
                cap,
                miter_limit: 10.0,
                ..StrokeStyle::default()
            };
            let dashed = StrokeStyle {
                dash: vec![100.0, 1.0],
                ..solid.clone()
            };
            let solid_mask = rasterize_stroke_mask(&commands, 40, 40, 0.0, 0.0, &solid);
            let dash_mask = rasterize_stroke_mask(&commands, 40, 40, 0.0, 0.0, &dashed);
            assert_eq!(solid_mask, dash_mask, "join={join:?}, cap={cap:?}");
        }
    }
}

#[test]
fn dash_gaps_do_not_receive_a_join() {
    let commands = vec![
        Command::MoveTo(10.0, 30.0),
        Command::Line(20.0, 20.0),
        Command::Line(30.0, 30.0),
    ];
    let mask = rasterize_stroke_mask(
        &commands,
        40,
        40,
        0.0,
        0.0,
        &StrokeStyle {
            width: 10.0,
            dash: vec![10.0, 10.0],
            miter_limit: 10.0,
            ..StrokeStyle::default()
        },
    );
    assert_eq!(mask.get(20, 13), 0);
}

#[test]
fn a_continuous_dash_joins_across_the_close_seam() {
    let commands = vec![
        Command::MoveTo(8.0, 8.0),
        Command::Line(16.0, 8.0),
        Command::Line(16.0, 16.0),
        Command::Line(8.0, 16.0),
        Command::Close,
    ];
    let solid = StrokeStyle {
        width: 4.0,
        cap: StrokeCap::Square,
        ..StrokeStyle::default()
    };
    let dashed = StrokeStyle {
        dash: vec![100.0, 1.0],
        ..solid.clone()
    };
    assert_eq!(
        rasterize_stroke_mask(&commands, 24, 24, 0.0, 0.0, &solid),
        rasterize_stroke_mask(&commands, 24, 24, 0.0, 0.0, &dashed)
    );
}

#[test]
fn public_fill_path_honors_fill_rule_and_paint() {
    let commands = vec![
        Command::MoveTo(2.0, 2.0),
        Command::Line(18.0, 2.0),
        Command::Line(18.0, 18.0),
        Command::Line(2.0, 18.0),
        Command::Close,
        Command::MoveTo(6.0, 6.0),
        Command::Line(14.0, 6.0),
        Command::Line(14.0, 14.0),
        Command::Line(6.0, 14.0),
        Command::Close,
    ];
    let even_odd = rasterize_path_mask(&commands, 20, 20, 0.0, 0.0, FillRule::EvenOdd);
    let non_zero = rasterize_path_mask(&commands, 20, 20, 0.0, 0.0, FillRule::NonZero);
    assert_eq!(even_odd.get(10, 10), 0);
    assert!(non_zero.get(10, 10) > 0);

    let mut target = Layer::new("path".to_string(), 20, 20);
    fill_path(
        &mut target,
        &commands,
        &Paint::Solid(Color::rgb(20, 40, 60)),
        FillRule::EvenOdd,
        0.0,
        0.0,
        DrawOptions::default(),
    );
    assert_eq!(&target.buffer()[0..4], &[0, 0, 0, 0]);
    assert_eq!(target.buffer()[(3 * 20 + 3) * 4], 20);
}

#[test]
fn public_fill_path_uses_shape_bounds_for_object_bounding_box_paint() {
    let commands = vec![
        Command::MoveTo(5.0, 2.0),
        Command::Line(15.0, 2.0),
        Command::Line(15.0, 8.0),
        Command::Line(5.0, 8.0),
        Command::Close,
    ];
    let paint = Paint::LinearGradient(LinearGradient {
        start: (0.0, 0.0),
        end: (1.0, 0.0),
        stops: vec![
            ColorStop::new(0.0, Color::rgb(255, 0, 0)),
            ColorStop::new(1.0, Color::rgb(0, 0, 255)),
        ],
        spread: SpreadMode::Pad,
        units: PaintUnits::ObjectBoundingBox,
        transform: PaintTransform::IDENTITY,
        interpolation: GradientInterpolation::Srgb,
    });
    let mut target = Layer::new("object-bounds".to_string(), 20, 10);
    fill_path(
        &mut target,
        &commands,
        &paint,
        FillRule::NonZero,
        0.0,
        0.0,
        DrawOptions::default(),
    );
    let left = &target.buffer()[(4 * 20 + 5) * 4..(4 * 20 + 5) * 4 + 4];
    let right = &target.buffer()[(4 * 20 + 14) * 4..(4 * 20 + 14) * 4 + 4];
    assert!(left[0] > 220 && right[2] > 220);
}

#[test]
fn brush_spacing_is_distance_based_and_input_frequency_independent() {
    let settings = BrushSettings {
        size: 10.0,
        spacing: 0.5,
        scatter: 0.0,
        ..BrushSettings::default()
    };
    let mut sparse = BrushStroke::new(BrushTip::circle(8), settings.clone(), 7);
    let mut sparse_dabs = sparse.push_sample(StrokeSample::new(0.0, 0.0, 1.0, 0.0));
    sparse_dabs.extend(sparse.push_sample(StrokeSample::new(20.0, 0.0, 1.0, 20.0)));

    let mut dense = BrushStroke::new(BrushTip::circle(8), settings, 7);
    let mut dense_dabs = dense.push_sample(StrokeSample::new(0.0, 0.0, 1.0, 0.0));
    for value in [7.0, 13.0, 20.0] {
        dense_dabs.extend(dense.push_sample(StrokeSample::new(value, 0.0, 1.0, value as f64)));
    }
    assert_eq!(sparse_dabs.len(), dense_dabs.len());
    for (sparse, dense) in sparse_dabs.iter().zip(&dense_dabs) {
        assert!((sparse.x - dense.x).abs() < 1.0e-5);
        assert!((sparse.y - dense.y).abs() < 1.0e-5);
        assert!((sparse.timestamp - dense.timestamp).abs() < 1.0e-5);
        assert_eq!(sparse.size, dense.size);
    }
    assert_eq!(sparse_dabs.len(), 5);
    assert_eq!(sparse_dabs.last().unwrap().x, 20.0);
}

#[test]
fn pressure_maps_size_opacity_and_flow() {
    let mut stroke = BrushStroke::new(
        BrushTip::rectangle(2, 2),
        BrushSettings {
            size: 20.0,
            opacity: 0.8,
            flow: 0.5,
            pressure: PressureMapping {
                size: 1.0,
                opacity: 1.0,
                flow: 1.0,
            },
            ..BrushSettings::default()
        },
        1,
    );
    let dab = stroke.push_sample(StrokeSample::new(5.0, 5.0, 0.5, 0.0))[0];
    assert_eq!(dab.size, 10.0);
    assert!((dab.opacity - 0.4).abs() < 1.0e-6);
    assert!((dab.flow - 0.25).abs() < 1.0e-6);
}

#[test]
fn brush_flow_and_opacity_use_premultiplied_compositing() {
    let mut target = Layer::new("flow".to_string(), 16, 16);
    draw_brush_dabs(
        &mut target,
        &BrushTip::rectangle(4, 4),
        &[BrushDab {
            x: 8.0,
            y: 8.0,
            size: 4.0,
            opacity: 0.5,
            flow: 0.5,
            rotation: 0.0,
            timestamp: 0.0,
        }],
        &Paint::Solid(Color::rgb(255, 0, 0)),
        DrawOptions::default(),
    );
    let alpha = target.buffer()[(7 * 16 + 7) * 4 + 3];
    assert!((63..=64).contains(&alpha));
}

#[test]
fn brush_dabs_accept_gradient_and_pattern_paints() {
    let tip = BrushTip::rectangle(8, 8);
    let dabs = [BrushDab {
        x: 8.0,
        y: 8.0,
        size: 8.0,
        opacity: 1.0,
        flow: 1.0,
        rotation: 0.0,
        timestamp: 0.0,
    }];
    let mut gradient_target = Layer::new("gradient".to_string(), 16, 16);
    draw_brush_dabs(
        &mut gradient_target,
        &tip,
        &dabs,
        &Paint::LinearGradient(LinearGradient {
            start: (0.0, 0.0),
            end: (16.0, 0.0),
            stops: vec![
                ColorStop::new(0.0, Color::rgb(255, 0, 0)),
                ColorStop::new(1.0, Color::rgb(0, 0, 255)),
            ],
            spread: SpreadMode::Pad,
            units: PaintUnits::UserSpaceOnUse,
            transform: PaintTransform::IDENTITY,
            interpolation: GradientInterpolation::Srgb,
        }),
        DrawOptions::default(),
    );
    assert!(
        gradient_target.buffer()[(8 * 16 + 5) * 4] > gradient_target.buffer()[(8 * 16 + 10) * 4]
    );

    let mut pattern_target = Layer::new("pattern".to_string(), 16, 16);
    let image = PatternImage::new(2, 1, vec![255, 255, 255, 255, 0, 0, 0, 255]).unwrap();
    draw_brush_dabs(
        &mut pattern_target,
        &tip,
        &dabs,
        &Paint::Pattern(Pattern {
            image,
            tile_x: TileMode::Repeat,
            tile_y: TileMode::Repeat,
            sampling: SamplingMode::Nearest,
            transform: PaintTransform::IDENTITY,
        }),
        DrawOptions::default(),
    );
    assert_ne!(
        pattern_target.buffer()[(8 * 16 + 6) * 4],
        pattern_target.buffer()[(8 * 16 + 7) * 4]
    );
}

#[test]
fn scatter_is_seeded_and_rotation_changes_rectangular_tip() {
    let settings = BrushSettings {
        size: 12.0,
        spacing: 0.25,
        scatter: 0.5,
        ..BrushSettings::default()
    };
    let samples = [
        StrokeSample::new(16.0, 16.0, 1.0, 0.0),
        StrokeSample::new(32.0, 16.0, 1.0, 1.0),
    ];
    let make_dabs = |seed| {
        let mut stroke = BrushStroke::new(BrushTip::circle(8), settings.clone(), seed);
        samples
            .into_iter()
            .flat_map(|sample| stroke.push_sample(sample))
            .collect::<Vec<_>>()
    };
    assert_eq!(make_dabs(42), make_dabs(42));
    assert_ne!(make_dabs(42), make_dabs(43));

    let tip = BrushTip::rectangle(8, 2);
    let mut horizontal = Layer::new("horizontal".to_string(), 32, 32);
    let mut vertical = Layer::new("vertical".to_string(), 32, 32);
    let dab = BrushDab {
        x: 16.0,
        y: 16.0,
        size: 16.0,
        opacity: 1.0,
        flow: 1.0,
        rotation: 0.0,
        timestamp: 0.0,
    };
    draw_brush_dabs(
        &mut horizontal,
        &tip,
        &[dab],
        &Paint::Solid(Color::rgb(255, 255, 255)),
        DrawOptions::default(),
    );
    draw_brush_dabs(
        &mut vertical,
        &tip,
        &[BrushDab {
            rotation: std::f32::consts::FRAC_PI_2,
            ..dab
        }],
        &Paint::Solid(Color::rgb(255, 255, 255)),
        DrawOptions::default(),
    );
    assert!(horizontal.buffer()[(16 * 32 + 22) * 4 + 3] > 0);
    assert_eq!(vertical.buffer()[(16 * 32 + 22) * 4 + 3], 0);
    assert!(vertical.buffer()[(22 * 32 + 16) * 4 + 3] > 0);
}

#[test]
fn brush_tip_constructors_and_nonfinite_samples_are_safe() {
    let pen = Pen::square_pen(3).unwrap();
    assert_eq!(BrushTip::from_pen(&pen).unwrap().mask().coverage().len(), 9);
    assert!(BrushTip::circle(0).mask().is_empty());
    let mut stroke = BrushStroke::new(
        BrushTip::from_mask(Mask::from_rect(1, 1, 0, 0, 1, 1)),
        BrushSettings::default(),
        1,
    );
    assert!(
        stroke
            .push_sample(StrokeSample::new(f32::NAN, 0.0, 1.0, 0.0))
            .is_empty()
    );
}

#[test]
fn calligraphy_and_bristle_tips_produce_expected_coverage() {
    let flat = BrushTip::calligraphy(12, 3, 0.0);
    let angled = BrushTip::calligraphy(12, 3, std::f32::consts::FRAC_PI_4);
    assert!(!flat.mask().is_empty());
    assert_ne!(flat.mask().coverage(), angled.mask().coverage());

    let bristle_a = BrushTip::bristle(16, 12, 77);
    let bristle_b = BrushTip::bristle(16, 12, 77);
    assert_eq!(bristle_a.mask().coverage(), bristle_b.mask().coverage());
    assert!(bristle_a.mask().coverage().iter().any(|&v| v > 0));
    assert!(bristle_a.mask().coverage().iter().any(|&v| v == 0));
}

#[test]
fn brush_stabilizer_smooths_jittery_samples() {
    let tip = BrushTip::circle(4);
    let mut raw = BrushStroke::new(
        tip.clone(),
        BrushSettings {
            size: 4.0,
            spacing: 0.5,
            stabilizer: 0.0,
            ..BrushSettings::default()
        },
        1,
    );
    let mut smooth = BrushStroke::new(
        tip,
        BrushSettings {
            size: 4.0,
            spacing: 0.5,
            stabilizer: 0.8,
            ..BrushSettings::default()
        },
        1,
    );

    let inputs = [
        StrokeSample::new(0.0, 10.0, 1.0, 0.0),
        StrokeSample::new(10.0, 20.0, 1.0, 10.0),
        StrokeSample::new(20.0, 0.0, 1.0, 20.0),
    ];
    let mut raw_dabs = Vec::new();
    let mut smooth_dabs = Vec::new();
    for s in inputs {
        raw_dabs.extend(raw.push_sample(s));
        smooth_dabs.extend(smooth.push_sample(s));
    }
    let raw_max_y = raw_dabs
        .iter()
        .map(|d| d.y)
        .fold(f32::NEG_INFINITY, f32::max);
    let smooth_max_y = smooth_dabs
        .iter()
        .map(|d| d.y)
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(smooth_max_y < raw_max_y);
}

#[test]
fn brush_tilt_deforms_dab_footprint() {
    let mut flat_layer = Layer::new("flat".to_string(), 32, 32);
    let mut tilted_layer = Layer::new("tilted".to_string(), 32, 32);
    let settings = BrushSettings {
        size: 8.0,
        tilt_sensitivity: 1.5,
        ..BrushSettings::default()
    };
    let paint = Paint::solid(Color::rgb(255, 0, 0));

    let mut flat_stroke = BrushStroke::new(BrushTip::circle(8), settings.clone(), 1);
    flat_stroke.draw_sample(
        &mut flat_layer,
        StrokeSample::new(16.0, 16.0, 1.0, 0.0),
        &paint,
        DrawOptions::default(),
    );

    let mut tilted_stroke = BrushStroke::new(BrushTip::circle(8), settings, 1);
    let mut tilted_sample = StrokeSample::new(16.0, 16.0, 1.0, 0.0);
    tilted_sample.tilt_x = 1.0;
    tilted_stroke.draw_sample(
        &mut tilted_layer,
        tilted_sample,
        &paint,
        DrawOptions::default(),
    );

    // Tilting along X stretches footprint horizontally past the upright circle radius (4px -> >5px)
    assert_eq!(flat_layer.buffer()[(16 * 32 + 23) * 4 + 3], 0);
    assert!(tilted_layer.buffer()[(16 * 32 + 23) * 4 + 3] > 0);
}

#[test]
fn smudge_and_wet_mix_modes_blend_canvas_colors() {
    // Smudge: drag red from x=4 into white at x=16
    let mut smudge_layer = Layer::new("smudge".to_string(), 32, 16);
    Painter::new(&mut smudge_layer)
        .clear_color(Color::rgb(255, 255, 255))
        .set_rgb(255, 0, 0)
        .fill_rect(0, 0, 10, 16);

    let mut smudge = BrushStroke::new(
        BrushTip::circle(6),
        BrushSettings {
            size: 6.0,
            spacing: 0.25,
            mode: BrushMode::Smudge { strength: 0.8 },
            ..BrushSettings::default()
        },
        1,
    );
    let unused_paint = Paint::solid(Color::rgb(0, 0, 0));
    smudge.draw_sample(
        &mut smudge_layer,
        StrokeSample::new(5.0, 8.0, 1.0, 0.0),
        &unused_paint,
        DrawOptions::default(),
    );
    smudge.draw_sample(
        &mut smudge_layer,
        StrokeSample::new(15.0, 8.0, 1.0, 10.0),
        &unused_paint,
        DrawOptions::default(),
    );
    let dragged = Painter::new(&mut smudge_layer).pick(14, 8).unwrap();
    assert!(dragged.red > dragged.green);

    // WetMix: blue paint over yellow canvas produces greenish mix (not pure blue)
    let mut wet_layer = Layer::new("wet".to_string(), 16, 16);
    Painter::new(&mut wet_layer).clear_color(Color::rgb(255, 255, 0));
    let mut wet = BrushStroke::new(
        BrushTip::circle(6),
        BrushSettings {
            size: 6.0,
            mode: BrushMode::WetMix {
                mix: 0.5,
                load: 0.5,
            },
            ..BrushSettings::default()
        },
        1,
    );
    wet.draw_sample(
        &mut wet_layer,
        StrokeSample::new(8.0, 8.0, 1.0, 0.0),
        &Paint::solid(Color::rgb(0, 0, 255)),
        DrawOptions::default(),
    );
    let mixed = Painter::new(&mut wet_layer).pick(8, 8).unwrap();
    assert!(mixed.red > 50 && mixed.green > 50 && mixed.blue > 50);
}

#[test]
fn large_rectangle_stroke_path_is_fast_and_accurate() {
    let mut layer = Layer::new("large-rect".to_string(), 1024, 1024);
    let commands = [
        Command::MoveTo(16.0, 16.0),
        Command::Line(1008.0, 16.0),
        Command::Line(1008.0, 1008.0),
        Command::Line(16.0, 1008.0),
        Command::Close,
    ];
    let style = StrokeStyle {
        width: 4.0,
        join: StrokeJoin::Miter,
        ..StrokeStyle::default()
    };

    let started = std::time::Instant::now();
    stroke_path(
        &mut layer,
        &commands,
        &Paint::solid(Color::rgb(255, 64, 32)),
        &style,
        0.0,
        0.0,
        DrawOptions::default(),
    );
    let elapsed = started.elapsed();

    assert!(
        elapsed < std::time::Duration::from_millis(1000),
        "large rectangle stroke_path took too long: {elapsed:?}"
    );
    // Perimeter & miter corners are drawn
    let top_edge = Painter::new(&mut layer).pick(512, 16).unwrap();
    let corner = Painter::new(&mut layer).pick(15, 15).unwrap();
    assert_eq!(top_edge, Color::rgb(255, 64, 32));
    assert_eq!(corner, Color::rgb(255, 64, 32));
    // Interior and outside remain transparent
    assert_eq!(
        Painter::new(&mut layer).pick(512, 512),
        Some(Color::rgba(0, 0, 0, 0))
    );
    assert_eq!(
        Painter::new(&mut layer).pick(2, 2),
        Some(Color::rgba(0, 0, 0, 0))
    );
}

#[test]
fn large_diagonal_stroke_path_renders_along_diagonal() {
    let mut layer = Layer::new("large-diag".to_string(), 1024, 1024);
    let commands = [Command::MoveTo(8.0, 8.0), Command::Line(1016.0, 1016.0)];
    let style = StrokeStyle {
        width: 4.0,
        cap: StrokeCap::Round,
        ..StrokeStyle::default()
    };

    stroke_path(
        &mut layer,
        &commands,
        &Paint::solid(Color::rgb(0, 180, 255)),
        &style,
        0.0,
        0.0,
        DrawOptions::default(),
    );

    assert_eq!(
        Painter::new(&mut layer).pick(512, 512),
        Some(Color::rgb(0, 180, 255))
    );
    assert_eq!(
        Painter::new(&mut layer).pick(512, 100),
        Some(Color::rgba(0, 0, 0, 0))
    );
}

#[test]
fn large_panel_fill_path_is_accurate_for_even_odd_and_nonzero() {
    let outer = [
        Command::MoveTo(9.0, 23.0),
        Command::Line(871.0, 23.0),
        Command::Line(871.0, 576.0),
        Command::Line(9.0, 576.0),
        Command::Close,
    ];
    let with_hole = [
        Command::MoveTo(9.0, 23.0),
        Command::Line(871.0, 23.0),
        Command::Line(871.0, 576.0),
        Command::Line(9.0, 576.0),
        Command::Close,
        Command::MoveTo(200.0, 150.0),
        Command::Line(600.0, 150.0),
        Command::Line(600.0, 400.0),
        Command::Line(200.0, 400.0),
        Command::Close,
    ];

    let mut solid_layer = Layer::new("panel-solid".to_string(), 880, 600);
    fill_path(
        &mut solid_layer,
        &outer,
        &Paint::solid(Color::rgb(36, 40, 48)),
        FillRule::NonZero,
        0.0,
        0.0,
        DrawOptions::default(),
    );
    assert_eq!(
        Painter::new(&mut solid_layer).pick(440, 300),
        Some(Color::rgb(36, 40, 48))
    );
    assert_eq!(
        Painter::new(&mut solid_layer).pick(9, 23),
        Some(Color::rgb(36, 40, 48))
    );
    assert_eq!(
        Painter::new(&mut solid_layer).pick(870, 575),
        Some(Color::rgb(36, 40, 48))
    );
    assert_eq!(
        Painter::new(&mut solid_layer).pick(8, 23),
        Some(Color::rgba(0, 0, 0, 0))
    );
    assert_eq!(
        Painter::new(&mut solid_layer).pick(871, 576),
        Some(Color::rgba(0, 0, 0, 0))
    );

    let mut even_odd_layer = Layer::new("panel-evenodd".to_string(), 880, 600);
    fill_path(
        &mut even_odd_layer,
        &with_hole,
        &Paint::solid(Color::rgba(42, 128, 220, 180)),
        FillRule::EvenOdd,
        0.0,
        0.0,
        DrawOptions::default(),
    );
    assert_eq!(
        Painter::new(&mut even_odd_layer).pick(100, 100),
        Some(Color::rgba(42, 128, 220, 180))
    );
    assert_eq!(
        Painter::new(&mut even_odd_layer).pick(400, 275),
        Some(Color::rgba(0, 0, 0, 0))
    );

    let mut nonzero_layer = Layer::new("panel-nonzero".to_string(), 880, 600);
    fill_path(
        &mut nonzero_layer,
        &with_hole,
        &Paint::solid(Color::rgba(42, 128, 220, 180)),
        FillRule::NonZero,
        0.0,
        0.0,
        DrawOptions::default(),
    );
    assert_eq!(
        Painter::new(&mut nonzero_layer).pick(400, 275),
        Some(Color::rgba(42, 128, 220, 180))
    );
}

#[test]
fn slanted_and_concave_fill_path_antialiases_edges() {
    let mut layer = Layer::new("slanted".to_string(), 64, 64);
    let commands = [
        Command::MoveTo(8.0, 8.0),
        Command::Line(56.0, 20.0),
        Command::Line(36.0, 32.0),
        Command::Line(56.0, 56.0),
        Command::Line(8.0, 56.0),
        Command::Close,
    ];
    fill_path(
        &mut layer,
        &commands,
        &Paint::solid(Color::rgb(200, 90, 40)),
        FillRule::NonZero,
        0.0,
        0.0,
        DrawOptions::default(),
    );
    assert_eq!(
        Painter::new(&mut layer).pick(16, 48),
        Some(Color::rgb(200, 90, 40))
    );
    assert_eq!(
        Painter::new(&mut layer).pick(52, 32),
        Some(Color::rgba(0, 0, 0, 0))
    );
    // Slanted top edge has partial anti-aliased alpha
    let edge_alpha = Painter::new(&mut layer).pick(24, 12).unwrap().alpha;
    assert!(edge_alpha > 0 && edge_alpha < 255);
}

#[test]
fn large_hollow_frame_stroke_path_renders_border_without_touching_interior() {
    let mut layer = Layer::new("hollow-2048".to_string(), 2048, 2048);
    let commands = [
        Command::MoveTo(16.0, 16.0),
        Command::Line(2032.0, 16.0),
        Command::Line(2032.0, 2032.0),
        Command::Line(16.0, 2032.0),
        Command::Close,
    ];
    let style = StrokeStyle {
        width: 2.0,
        join: StrokeJoin::Miter,
        ..StrokeStyle::default()
    };
    stroke_path(
        &mut layer,
        &commands,
        &Paint::solid(Color::rgb(140, 180, 240)),
        &style,
        0.0,
        0.0,
        DrawOptions::default(),
    );
    assert_eq!(
        Painter::new(&mut layer).pick(1024, 16),
        Some(Color::rgb(140, 180, 240))
    );
    assert_eq!(
        Painter::new(&mut layer).pick(1024, 1024),
        Some(Color::rgba(0, 0, 0, 0))
    );
}
