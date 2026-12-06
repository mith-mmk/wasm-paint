//! Stateful, distance-spaced brush dabs.

use crate::{
    canvas::Screen,
    composite::{DrawOptions, blend_pixel},
    error::Error,
    mask::Mask,
    paint::{Color, Paint, PaintBounds, PreparedPaint},
    pen::Pen,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrushTip {
    mask: Mask,
}

impl BrushTip {
    pub fn circle(diameter: u32) -> Self {
        let mut mask = Mask::new(diameter, diameter);
        if diameter == 0 {
            return Self { mask };
        }
        let center = diameter as f32 * 0.5;
        let radius = center;
        for y in 0..diameter as i32 {
            for x in 0..diameter as i32 {
                let mut covered = 0u32;
                for sy in 0..4 {
                    for sx in 0..4 {
                        let px = x as f32 + (sx as f32 + 0.5) / 4.0 - center;
                        let py = y as f32 + (sy as f32 + 0.5) / 4.0 - center;
                        if px * px + py * py <= radius * radius {
                            covered += 1;
                        }
                    }
                }
                mask.set(x, y, ((covered * 255 + 8) / 16) as u8);
            }
        }
        Self { mask }
    }

    pub fn rectangle(width: u32, height: u32) -> Self {
        Self {
            mask: Mask::from_rect(width, height, 0, 0, width, height),
        }
    }

    /// Creates an anti-aliased calligraphy (angled chisel) tip.
    pub fn calligraphy(width: u32, height: u32, angle: f32) -> Self {
        if width == 0 || height == 0 {
            return Self {
                mask: Mask::new(0, 0),
            };
        }
        let side = ((width as f32).hypot(height as f32).ceil() as u32).max(1);
        let mut mask = Mask::new(side, side);
        let center = side as f32 * 0.5;
        let half_w = width as f32 * 0.5;
        let half_h = height as f32 * 0.5;
        let (sin, cos) = angle.sin_cos();
        for y in 0..side as i32 {
            for x in 0..side as i32 {
                let mut covered = 0u32;
                for sy in 0..4 {
                    for sx in 0..4 {
                        let dx = x as f32 + (sx as f32 + 0.5) / 4.0 - center;
                        let dy = y as f32 + (sy as f32 + 0.5) / 4.0 - center;
                        let lx = cos * dx + sin * dy;
                        let ly = -sin * dx + cos * dy;
                        if lx.abs() <= half_w && ly.abs() <= half_h {
                            covered += 1;
                        }
                    }
                }
                mask.set(x, y, ((covered * 255 + 8) / 16) as u8);
            }
        }
        Self { mask }
    }

    /// Creates a deterministic bristle cluster tip within `diameter`.
    pub fn bristle(diameter: u32, count: u32, seed: u64) -> Self {
        let mut mask = Mask::new(diameter, diameter);
        if diameter == 0 || count == 0 {
            return Self { mask };
        }
        let mut state = if seed == 0 {
            0x9e37_79b9_7f4a_7c15
        } else {
            seed
        };
        let mut next_unit = || -> f32 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            ((state >> 40) as u32) as f32 / 16_777_215.0
        };
        let center = diameter as f32 * 0.5;
        let max_r = (center - 0.5).max(0.5);
        for _ in 0..count {
            let theta = next_unit() * std::f32::consts::TAU;
            let r = next_unit().sqrt() * max_r;
            let bx = center + theta.cos() * r;
            let by = center + theta.sin() * r;
            let bristle_r = 0.6 + next_unit() * (diameter as f32 * 0.08).clamp(0.4, 1.8);
            let intensity = (150.0 + next_unit() * 105.0).round() as u8;
            let min_x = (bx - bristle_r - 1.0).floor().max(0.0) as i32;
            let max_x = (bx + bristle_r + 1.0).ceil().min(diameter as f32 - 1.0) as i32;
            let min_y = (by - bristle_r - 1.0).floor().max(0.0) as i32;
            let max_y = (by + bristle_r + 1.0).ceil().min(diameter as f32 - 1.0) as i32;
            for py in min_y..=max_y {
                for px in min_x..=max_x {
                    let d = (px as f32 + 0.5 - bx).hypot(py as f32 + 0.5 - by);
                    if d <= bristle_r {
                        let falloff = (1.0 - d / bristle_r).clamp(0.0, 1.0);
                        let cov = (intensity as f32 * (0.4 + 0.6 * falloff)).round() as u8;
                        let prev = mask.get(px, py);
                        if cov > prev {
                            mask.set(px, py, cov);
                        }
                    }
                }
            }
        }
        Self { mask }
    }

    pub fn from_mask(mask: Mask) -> Self {
        Self { mask }
    }

    pub fn from_pen(pen: &Pen) -> Result<Self, Error> {
        Ok(Self {
            mask: Mask::from_coverage(pen.width(), pen.height(), pen.pen().to_vec())?,
        })
    }

    pub fn mask(&self) -> &Mask {
        &self.mask
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StrokeSample {
    pub x: f32,
    pub y: f32,
    pub pressure: f32,
    pub tilt_x: f32,
    pub tilt_y: f32,
    pub rotation: f32,
    pub timestamp: f64,
}

impl StrokeSample {
    pub fn new(x: f32, y: f32, pressure: f32, timestamp: f64) -> Self {
        Self {
            x,
            y,
            pressure,
            tilt_x: 0.0,
            tilt_y: 0.0,
            rotation: 0.0,
            timestamp,
        }
    }

    fn interpolate(self, other: Self, t: f32) -> Self {
        let lerp = |a: f32, b: f32| a + (b - a) * t;
        Self {
            x: lerp(self.x, other.x),
            y: lerp(self.y, other.y),
            pressure: lerp(self.pressure, other.pressure),
            tilt_x: lerp(self.tilt_x, other.tilt_x),
            tilt_y: lerp(self.tilt_y, other.tilt_y),
            rotation: lerp(self.rotation, other.rotation),
            timestamp: self.timestamp + (other.timestamp - self.timestamp) * t as f64,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PressureMapping {
    pub size: f32,
    pub opacity: f32,
    pub flow: f32,
}

impl Default for PressureMapping {
    fn default() -> Self {
        Self {
            size: 1.0,
            opacity: 0.0,
            flow: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[non_exhaustive]
pub enum BrushMode {
    #[default]
    Normal,
    /// Picks up color under the brush and drags/smudges it along the stroke.
    Smudge { strength: f32 },
    /// Mixes canvas color with the active paint color and carries pickup forward.
    WetMix { mix: f32, load: f32 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct BrushSettings {
    pub size: f32,
    pub opacity: f32,
    pub flow: f32,
    /// Dab distance as a fraction of the unpressured brush size.
    pub spacing: f32,
    pub rotation: f32,
    /// Maximum deterministic displacement as a fraction of dab size.
    pub scatter: f32,
    /// Stroke smoothing / stabilizer factor in `0.0..=1.0` (`0.0` = disabled).
    pub stabilizer: f32,
    /// Base aspect ratio (`scale_x / scale_y`, `1.0` = isotropic).
    pub aspect: f32,
    /// How strongly pen tilt elongates and orients the brush tip (`0.0` = disabled).
    pub tilt_sensitivity: f32,
    pub mode: BrushMode,
    pub pressure: PressureMapping,
}

impl Default for BrushSettings {
    fn default() -> Self {
        Self {
            size: 16.0,
            opacity: 1.0,
            flow: 1.0,
            spacing: 0.2,
            rotation: 0.0,
            scatter: 0.0,
            stabilizer: 0.0,
            aspect: 1.0,
            tilt_sensitivity: 0.0,
            mode: BrushMode::Normal,
            pressure: PressureMapping::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BrushDab {
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub opacity: f32,
    pub flow: f32,
    pub rotation: f32,
    pub timestamp: f64,
}

#[derive(Debug, Clone)]
pub struct BrushStroke {
    tip: BrushTip,
    settings: BrushSettings,
    previous: Option<StrokeSample>,
    smoothed: Option<StrokeSample>,
    pickup_color: Option<[f32; 4]>,
    distance_since_dab: f32,
    random_state: u64,
}

impl BrushStroke {
    pub fn new(tip: BrushTip, settings: BrushSettings, seed: u64) -> Self {
        Self {
            tip,
            settings,
            previous: None,
            smoothed: None,
            pickup_color: None,
            distance_since_dab: 0.0,
            random_state: if seed == 0 {
                0x9e37_79b9_7f4a_7c15
            } else {
                seed
            },
        }
    }

    pub fn tip(&self) -> &BrushTip {
        &self.tip
    }

    pub fn settings(&self) -> &BrushSettings {
        &self.settings
    }

    fn random_unit(&mut self) -> f32 {
        let mut value = self.random_state;
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        self.random_state = value;
        ((value >> 40) as u32) as f32 / 16_777_215.0
    }

    fn apply_stabilizer(&mut self, sample: StrokeSample) -> StrokeSample {
        let stabilizer = if self.settings.stabilizer.is_finite() {
            self.settings.stabilizer.clamp(0.0, 0.98)
        } else {
            0.0
        };
        if stabilizer <= 0.0 || !sample.x.is_finite() || !sample.y.is_finite() {
            self.smoothed = Some(sample);
            return sample;
        }
        let smoothed = match self.smoothed {
            Some(prev) if prev.x.is_finite() && prev.y.is_finite() => {
                let alpha = 1.0 - stabilizer;
                StrokeSample {
                    x: prev.x + (sample.x - prev.x) * alpha,
                    y: prev.y + (sample.y - prev.y) * alpha,
                    pressure: prev.pressure + (sample.pressure - prev.pressure) * alpha,
                    tilt_x: prev.tilt_x + (sample.tilt_x - prev.tilt_x) * alpha,
                    tilt_y: prev.tilt_y + (sample.tilt_y - prev.tilt_y) * alpha,
                    rotation: sample.rotation,
                    timestamp: sample.timestamp,
                }
            }
            _ => sample,
        };
        self.smoothed = Some(smoothed);
        smoothed
    }

    fn tilt_scale_and_rotation(&self, sample: StrokeSample) -> (f32, f32, f32) {
        let base_aspect = if self.settings.aspect.is_finite() && self.settings.aspect > 0.0 {
            self.settings.aspect
        } else {
            1.0
        };
        let sensitivity = if self.settings.tilt_sensitivity.is_finite() {
            self.settings.tilt_sensitivity.max(0.0)
        } else {
            0.0
        };
        if sensitivity <= 0.0 || !sample.tilt_x.is_finite() || !sample.tilt_y.is_finite() {
            return (base_aspect, 1.0, self.settings.rotation + sample.rotation);
        }
        let tilt_mag = sample.tilt_x.hypot(sample.tilt_y).clamp(0.0, 1.0);
        if tilt_mag <= 1.0e-4 {
            return (base_aspect, 1.0, self.settings.rotation + sample.rotation);
        }
        let scale_x = base_aspect * (1.0 + tilt_mag * sensitivity);
        let scale_y = (1.0 / (1.0 + tilt_mag * sensitivity * 0.5)).max(0.25);
        let tilt_angle = sample.tilt_y.atan2(sample.tilt_x);
        (
            scale_x,
            scale_y,
            self.settings.rotation + sample.rotation + tilt_angle,
        )
    }

    fn dab_from_sample(&mut self, sample: StrokeSample) -> Option<(BrushDab, f32, f32)> {
        if !sample.x.is_finite() || !sample.y.is_finite() {
            return None;
        }
        let pressure = if sample.pressure.is_finite() {
            sample.pressure.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let pressure_value = |amount: f32| 1.0 + (pressure - 1.0) * amount.clamp(0.0, 1.0);
        let size =
            (self.settings.size.max(0.0) * pressure_value(self.settings.pressure.size)).max(0.0);
        let mut x = sample.x;
        let mut y = sample.y;
        let scatter = self.settings.scatter.max(0.0) * size;
        if scatter > 0.0 {
            let angle = self.random_unit() * std::f32::consts::TAU;
            let radius = self.random_unit().sqrt() * scatter;
            x += angle.cos() * radius;
            y += angle.sin() * radius;
        }
        let (scale_x, scale_y, rotation) = self.tilt_scale_and_rotation(sample);
        Some((
            BrushDab {
                x,
                y,
                size,
                opacity: (self.settings.opacity * pressure_value(self.settings.pressure.opacity))
                    .clamp(0.0, 1.0),
                flow: (self.settings.flow * pressure_value(self.settings.pressure.flow))
                    .clamp(0.0, 1.0),
                rotation,
                timestamp: sample.timestamp,
            },
            scale_x,
            scale_y,
        ))
    }

    fn push_sample_scaled(&mut self, sample: StrokeSample) -> Vec<(BrushDab, f32, f32)> {
        let sample = self.apply_stabilizer(sample);
        let Some(previous) = self.previous else {
            self.previous = Some(sample);
            self.distance_since_dab = 0.0;
            return self.dab_from_sample(sample).into_iter().collect();
        };
        self.previous = Some(sample);
        if !previous.x.is_finite()
            || !previous.y.is_finite()
            || !sample.x.is_finite()
            || !sample.y.is_finite()
        {
            return Vec::new();
        }
        let dx = sample.x - previous.x;
        let dy = sample.y - previous.y;
        let distance = dx.hypot(dy);
        if !distance.is_finite() || distance <= f32::EPSILON {
            return Vec::new();
        }
        let spacing = (self.settings.size.max(0.0) * self.settings.spacing.max(0.0)).max(0.1);
        let mut next_distance = spacing - self.distance_since_dab;
        let mut dabs = Vec::new();
        while next_distance <= distance + 1.0e-5 {
            let interpolated =
                previous.interpolate(sample, (next_distance / distance).clamp(0.0, 1.0));
            if let Some(dab) = self.dab_from_sample(interpolated) {
                dabs.push(dab);
            }
            next_distance += spacing;
        }
        self.distance_since_dab = (self.distance_since_dab + distance).rem_euclid(spacing);
        dabs
    }

    pub fn push_sample(&mut self, sample: StrokeSample) -> Vec<BrushDab> {
        self.push_sample_scaled(sample)
            .into_iter()
            .map(|(dab, _, _)| dab)
            .collect()
    }

    pub fn draw_sample(
        &mut self,
        screen: &mut dyn Screen,
        sample: StrokeSample,
        paint: &Paint,
        options: DrawOptions<'_>,
    ) -> usize {
        let dabs = self.push_sample_scaled(sample);
        let prepared = paint.prepare(PaintBounds::new(
            0.0,
            0.0,
            screen.width() as f32,
            screen.height() as f32,
        ));
        for &(dab, scale_x, scale_y) in &dabs {
            match self.settings.mode {
                BrushMode::Normal => {
                    draw_prepared_dab_scaled(
                        screen, &self.tip, dab, scale_x, scale_y, &prepared, options,
                    );
                }
                BrushMode::Smudge { strength } => {
                    let strength = if strength.is_finite() {
                        strength.clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let canvas_rgba = sample_screen_rgba(screen, dab.x, dab.y);
                    if let Some(pickup) = self.pickup_color {
                        let color = Color::rgba(
                            pickup[0].round().clamp(0.0, 255.0) as u8,
                            pickup[1].round().clamp(0.0, 255.0) as u8,
                            pickup[2].round().clamp(0.0, 255.0) as u8,
                            pickup[3].round().clamp(0.0, 255.0) as u8,
                        );
                        let smudge_paint = Paint::solid(color).prepare(PaintBounds::new(
                            0.0,
                            0.0,
                            screen.width() as f32,
                            screen.height() as f32,
                        ));
                        let mut smudge_dab = dab;
                        smudge_dab.flow *= strength;
                        draw_prepared_dab_scaled(
                            screen,
                            &self.tip,
                            smudge_dab,
                            scale_x,
                            scale_y,
                            &smudge_paint,
                            options,
                        );
                        if let Some(canvas) = canvas_rgba {
                            self.pickup_color = Some(lerp_rgba(canvas, pickup, strength));
                        }
                    } else {
                        self.pickup_color = canvas_rgba;
                    }
                }
                BrushMode::WetMix { mix, load } => {
                    let mix = if mix.is_finite() {
                        mix.clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let load = if load.is_finite() {
                        load.clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let paint_color = prepared.sample(dab.x, dab.y);
                    let paint_rgba = [
                        paint_color.red as f32,
                        paint_color.green as f32,
                        paint_color.blue as f32,
                        paint_color.alpha as f32,
                    ];
                    let canvas_rgba =
                        sample_screen_rgba(screen, dab.x, dab.y).unwrap_or(paint_rgba);
                    let ref_rgba = self.pickup_color.unwrap_or(canvas_rgba);
                    let mixed = lerp_rgba(paint_rgba, ref_rgba, mix);
                    let mixed_color = Color::rgba(
                        mixed[0].round().clamp(0.0, 255.0) as u8,
                        mixed[1].round().clamp(0.0, 255.0) as u8,
                        mixed[2].round().clamp(0.0, 255.0) as u8,
                        mixed[3].round().clamp(0.0, 255.0) as u8,
                    );
                    let wet_paint = Paint::solid(mixed_color).prepare(PaintBounds::new(
                        0.0,
                        0.0,
                        screen.width() as f32,
                        screen.height() as f32,
                    ));
                    draw_prepared_dab_scaled(
                        screen, &self.tip, dab, scale_x, scale_y, &wet_paint, options,
                    );
                    self.pickup_color = Some(lerp_rgba(canvas_rgba, mixed, load));
                }
            }
        }
        dabs.len()
    }
}

fn lerp_rgba(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ]
}

fn sample_screen_rgba(screen: &dyn Screen, x: f32, y: f32) -> Option<[f32; 4]> {
    let width = screen.width();
    let height = screen.height();
    if width == 0 || height == 0 || !x.is_finite() || !y.is_finite() {
        return None;
    }
    let ix = x.round() as i32;
    let iy = y.round() as i32;
    if ix < 0 || iy < 0 || ix >= width as i32 || iy >= height as i32 {
        return None;
    }
    let offset = (iy as usize * width as usize + ix as usize) * 4;
    let px = screen.buffer().get(offset..offset + 4)?;
    Some([px[0] as f32, px[1] as f32, px[2] as f32, px[3] as f32])
}

fn tip_coverage(tip: &BrushTip, x: f32, y: f32) -> f32 {
    if x < -0.5
        || y < -0.5
        || x > tip.mask.width() as f32 - 0.5
        || y > tip.mask.height() as f32 - 0.5
    {
        return 0.0;
    }
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let tx = x - x0 as f32;
    let ty = y - y0 as f32;
    let sample = |sx, sy| tip.mask.get(sx, sy) as f32 / 255.0;
    let top = sample(x0, y0) * (1.0 - tx) + sample(x0 + 1, y0) * tx;
    let bottom = sample(x0, y0 + 1) * (1.0 - tx) + sample(x0 + 1, y0 + 1) * tx;
    top * (1.0 - ty) + bottom * ty
}

fn draw_prepared_dab_scaled(
    screen: &mut dyn Screen,
    tip: &BrushTip,
    dab: BrushDab,
    scale_x: f32,
    scale_y: f32,
    paint: &PreparedPaint,
    options: DrawOptions<'_>,
) {
    if dab.size <= 0.0 || tip.mask.is_empty() {
        return;
    }
    let base_size = tip.mask.width().max(tip.mask.height()) as f32;
    if base_size <= 0.0 {
        return;
    }
    let scale = dab.size / base_size;
    let sx = scale * scale_x.max(0.05);
    let sy = scale * scale_y.max(0.05);
    let extent = (tip.mask.width() as f32 * sx).hypot(tip.mask.height() as f32 * sy) * 0.5;
    let left = (dab.x - extent).floor() as i32;
    let right = (dab.x + extent).ceil() as i32;
    let top = (dab.y - extent).floor() as i32;
    let bottom = (dab.y + extent).ceil() as i32;
    let (sin, cos) = dab.rotation.sin_cos();
    for y in top..=bottom {
        for x in left..=right {
            let dx = x as f32 + 0.5 - dab.x;
            let dy = y as f32 + 0.5 - dab.y;
            let local_x = (cos * dx + sin * dy) / sx + tip.mask.width() as f32 * 0.5 - 0.5;
            let local_y = (-sin * dx + cos * dy) / sy + tip.mask.height() as f32 * 0.5 - 0.5;
            let coverage = tip_coverage(tip, local_x, local_y) * dab.opacity * dab.flow;
            if coverage > 0.0 {
                blend_pixel(
                    screen,
                    x,
                    y,
                    paint.sample(x as f32 + 0.5, y as f32 + 0.5),
                    coverage,
                    options,
                );
            }
        }
    }
}

pub fn draw_brush_dabs(
    screen: &mut dyn Screen,
    tip: &BrushTip,
    dabs: &[BrushDab],
    paint: &Paint,
    options: DrawOptions<'_>,
) {
    let prepared = paint.prepare(PaintBounds::new(
        0.0,
        0.0,
        screen.width() as f32,
        screen.height() as f32,
    ));
    for &dab in dabs {
        draw_prepared_dab_scaled(screen, tip, dab, 1.0, 1.0, &prepared, options);
    }
}
