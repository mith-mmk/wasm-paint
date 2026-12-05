//! A canvas is base on image.
/*
 * canvas.rs  Mith@mmk (C) 2022
 * update 2022/03/13
 */

type Error = Box<dyn std::error::Error>;
use crate::clear::clear_layer;
use crate::clear::fillrect;
use crate::draw::draw_over_screen;
use crate::draw::*;
//use crate::layer;
use crate::layer::{AnimationControl, Layer, allocate_buffer, checked_buffer_len};
use crate::pen::Pen;
use crate::rect;
use crate::spline;
use std::collections::HashMap;
use wml2::draw::*;
use wml2::error::ImgError;
use wml2::error::ImgErrorKind;
use wml2::metadata::DataMap;
use wml2::metadata::Metadata;

use super::line;

pub trait Screen {
    fn width(&self) -> u32;
    fn height(&self) -> u32;

    fn reinit(&mut self, width: u32, height: u32);
    fn buffer(&self) -> &[u8];
    fn buffer_mut(&mut self) -> &mut [u8];
    fn clear(&mut self);
    fn clear_with_color(&mut self, color: u32);

    fn alpha(&self) -> Option<u8>;
    fn set_alpha(&mut self, alpha: u8);
}

struct AnimationLayer {
    pub x: i32,
    pub y: i32,
    layer: Layer,
    layers: Vec<Layer>,
    frame_no: usize,
    enable: bool,
}

impl AnimationLayer {
    fn try_new(label: String, width: u32, height: u32) -> Result<Self, crate::error::Error> {
        let frame = Layer::try_new(label.clone(), width, height)?;
        let layer = Layer::try_new(label, width, height)?;

        Ok(Self {
            x: 0,
            y: 0,
            layer,
            layers: vec![frame],
            frame_no: 0,
            enable: true,
        })
    }

    pub fn new(label: String, width: u32, height: u32) -> Self {
        Self::try_new(label.clone(), width, height).unwrap_or_else(|_| {
            let frame = Layer::new(label.clone(), 0, 0);
            let layer = Layer::new(label, 0, 0);
            Self {
                x: 0,
                y: 0,
                layer,
                layers: vec![frame],
                frame_no: 0,
                enable: true,
            }
        })
    }

    pub fn new_in(label: String, buffer: Vec<u8>, width: u32, height: u32) -> Self {
        let layer = Layer::new_in(label.to_string(), buffer, width, height);
        let layers = vec![layer];
        let layer = Layer::new(label.to_string(), width, height);

        Self {
            x: 0,
            y: 0,
            layer,
            layers,
            frame_no: 0,
            enable: true,
        }
    }

    pub fn set_frame_no(&mut self, no: usize) -> usize {
        if no >= self.layers.len() {
            self.frame_no = 0;
        } else {
            self.frame_no = no;
        }
        self.frame_no
    }

    pub fn layer(&mut self) -> &Layer {
        &self.layers[self.frame_no]
    }

    pub fn layer_mut(&mut self) -> &mut Layer {
        &mut self.layers[self.frame_no]
    }

    pub fn wait(&mut self) -> u64 {
        if let Some(control) = &self.layers[self.frame_no].control {
            control.await_time
        } else {
            0
        }
    }

    pub fn next(&mut self) -> usize {
        let control = self.layers[self.frame_no].control.as_ref();
        if let Some(control) = control {
            if let Some(dispose) = &control.dispose_option {
                match dispose {
                    NextDispose::Previous => {
                        self.layers[self.frame_no].set_disable();
                    }
                    NextDispose::Background => {
                        for i in 0..self.frame_no {
                            self.layers[i].set_disable();
                        }
                    }
                    _ => {}
                }
            }
        }

        self.frame_no += 1;
        if self.frame_no >= self.layers.len() {
            self.reset();
        }
        self.layers[self.frame_no].set_enable();
        self.frame_no
    }

    pub fn reset(&mut self) {
        for i in 1..self.layers.len() {
            self.layers[i].set_disable();
        }
        self.set_frame_no(0);
        self.layers[self.frame_no].set_enable();
    }

    pub fn truncate(&mut self) {
        self.frame_no = 0;
        self.layers.truncate(1);
    }

    pub fn combined_layer(&mut self) -> &mut Layer {
        let layers = &mut self.layers;
        if layers.len() == 1 {
            return &mut layers[0];
        }

        if self.layer.width() != layers[0].width() || self.layer.height() != layers[0].height() {
            self.layer.reinit(layers[0].width(), layers[0].height());
        }

        clear_layer(&mut self.layer);
        for layer in layers {
            let x = layer.x;
            let y = layer.y;
            if layer.enable() {
                if let Some(control) = &layer.control {
                    if let Some(NextBlend::Source) = &control.blend {
                        draw_over_screen_with_alpha(layer, &mut self.layer, x, y);
                    } else {
                        draw_over_screen(layer, &mut self.layer, x, y);
                    }
                } else {
                    draw_over_screen(layer, &mut self.layer, x, y);
                }
            }
        }
        &mut self.layer
    }

    pub fn add_frame(
        &mut self,
        label: String,
        width: u32,
        height: u32,
        start_x: i32,
        start_y: i32,
    ) -> Result<(), crate::error::Error> {
        let mut layer = Layer::try_new(label, width, height)?;
        layer.x = start_x;
        layer.y = start_y;
        layer.enable = false;
        self.frame_no = self.layers.len();
        self.layers.push(layer);
        Ok(())
    }

    pub fn z_index(&self) -> i32 {
        self.layers[0].z_index
    }

    pub fn set_z_index(&mut self, z_index: i32) {
        self.layers[0].set_z_index(z_index);
    }

    pub fn set_enable(&mut self) {
        self.enable = true;
    }
    pub fn set_disable(&mut self) {
        self.enable = false;
    }

    pub fn enable(&self) -> bool {
        self.enable
    }
}

struct PackedLayers {
    layers: HashMap<String, AnimationLayer>,
    sorted: Vec<String>,
}

impl PackedLayers {
    fn new() -> Self {
        Self {
            layers: HashMap::new(),
            sorted: Vec::new(),
        }
    }

    fn sort(&mut self) {
        let mut vector: Vec<(&String, i32)> =
            self.layers.iter().map(|(k, v)| (k, v.z_index())).collect();
        vector.sort_by_key(|a| a.1);
        let sorted: Vec<String> = vector.iter().map(|x| x.0.to_string()).collect();
        self.sorted = sorted;
    }

    fn set_z_index(&mut self, label: String, z_index: i32) -> Result<(), Error> {
        match self.layers.get_mut(&label) {
            Some(layer) => {
                layer.set_z_index(z_index);
                self.sort();
                Ok(())
            }
            _ => Err(Box::new(crate::error::Error {
                message: "No exist Layer".to_string(),
            })),
        }
    }

    fn move_layer(&mut self, label: String, direction: i8) -> Result<bool, Error> {
        if label == "__base__" {
            return Err(Box::new(crate::error::Error {
                message: "The base canvas layer cannot be moved".to_string(),
            }));
        }
        if direction != -1 && direction != 1 {
            return Err(Box::new(crate::error::Error {
                message: "Layer move direction must be -1 or 1".to_string(),
            }));
        }
        let index = self
            .sorted
            .iter()
            .position(|current| current == &label)
            .ok_or_else(|| {
                Box::new(crate::error::Error {
                    message: "No exist Layer name".to_string(),
                }) as Error
            })?;
        let target = if direction > 0 {
            index + 1
        } else {
            index.saturating_sub(1)
        };
        if target == 0 || target >= self.sorted.len() {
            return Ok(false);
        }

        self.sorted.swap(index, target);
        self.reindex();
        Ok(true)
    }

    fn reindex(&mut self) {
        for (index, label) in self.sorted.iter().enumerate() {
            if let Some(layer) = self.layers.get_mut(label) {
                layer.set_z_index(index as i32);
            }
        }
    }

    fn add(&mut self, label: String, width: u32, height: u32, x: i32, y: i32) -> Result<(), Error> {
        if self.layers.contains_key(&label) {
            return Err(Box::new(crate::error::Error {
                message: "Exist Layer name".to_string(),
            }));
        }
        let mut layer = AnimationLayer::try_new(label.clone(), width, height)
            .map_err(|err| Box::new(err) as Error)?;
        layer.set_z_index(self.layers.len() as i32);
        layer.x = x;
        layer.y = y;
        self.layers.insert(label.clone(), layer);
        self.sorted.push(label);
        self.sort();
        Ok(())
    }

    fn add_layer(&mut self, mut layer: AnimationLayer) -> Result<(), Error> {
        let label = layer.layer().label.to_string();
        if self.layers.contains_key(&label) {
            return Err(Box::new(crate::error::Error {
                message: "Exist Layer name".to_string(),
            }));
        }
        self.layers.insert(label.to_string(), layer);
        self.sorted.push(label.to_string());
        self.sort();
        Ok(())
    }

    fn add_frame(
        &mut self,
        label: String,
        width: u32,
        height: u32,
        x: i32,
        y: i32,
    ) -> Result<(), Error> {
        match self.layers.get_mut(&label) {
            Some(layer) => {
                layer
                    .add_frame(label, width, height, x, y)
                    .map_err(|err| Box::new(err) as Error)?;
            }
            _ => {
                return Err(Box::new(crate::error::Error {
                    message: "Layer is none".to_string(),
                }));
            }
        };
        Ok(())
    }

    /// Sets the frame no of this [`PackedLayers`].
    fn set_frame_no(&mut self, label: String, no: usize) -> usize {
        let layer = self.layers.get_mut(&label);
        if let Some(layer) = layer {
            layer.set_frame_no(no)
        } else {
            0
        }
    }

    fn reset(&mut self, label: String) -> Result<(), Error> {
        match self.layers.get_mut(&label) {
            Some(layer) => {
                layer.reset();
                Ok(())
            }
            _ => Err(Box::new(crate::error::Error {
                message: "No exist Layer name".to_string(),
            })),
        }
    }

    fn frame_last_no(&mut self, label: String) -> Option<usize> {
        let layer = self.layers.get_mut(&label);
        if let Some(layer) = layer {
            if !layer.layers.is_empty() {
                Some(layer.layers.len() - 1)
            } else {
                None
            }
        } else {
            None
        }
    }

    fn get(&self, label: String) -> Option<&Layer> {
        let layer = self.layers.get(&label);
        if let Some(frame) = layer {
            Some(&frame.layers[0])
        } else {
            None
        }
    }

    fn get_combined_layer(&mut self, label: String) -> Option<&mut Layer> {
        let layer = self.layers.get_mut(&label);
        if let Some(layer) = layer {
            Some(layer.combined_layer())
        } else {
            None
        }
    }

    fn get_mut(&mut self, label: String) -> Option<&mut Layer> {
        let layer = self.layers.get_mut(&label);
        if let Some(frame) = layer {
            Some(&mut frame.layers[0])
        } else {
            None
        }
    }

    fn get_frame(&mut self, label: String) -> Option<&Layer> {
        let layer = self.layers.get_mut(&label);
        if let Some(frame) = layer {
            Some(frame.layer())
        } else {
            None
        }
    }

    fn get_frame_mut(&mut self, label: String) -> Option<&mut Layer> {
        let layer = self.layers.get_mut(&label);
        if let Some(frame) = layer {
            Some(frame.layer_mut())
        } else {
            None
        }
    }

    fn sorted(&self) -> &Vec<String> {
        &self.sorted
    }

    fn len(&self) -> usize {
        self.layers.len()
    }

    fn truncate(&mut self, label: String) {
        let layer = self.layers.get_mut(&label);
        if let Some(frame) = layer {
            frame.truncate();
        }
    }

    fn clear(&mut self) {
        for key in &self.sorted().clone() {
            let layer = &mut self.get_mut(key.to_string()).unwrap();
            layer.clear();
        }
    }

    fn clear_layer(&mut self, label: String) -> Result<(), Error> {
        match self.get_mut(label) {
            Some(layer) => {
                layer.clear();
                Ok(())
            }
            _ => Err(Box::new(crate::error::Error {
                message: "No exist Layer name".to_string(),
            })),
        }
    }

    fn set_enable(&mut self, label: String) -> Result<(), Error> {
        match self.layers.get_mut(&label) {
            Some(layer) => {
                layer.set_enable();
                Ok(())
            }
            _ => Err(Box::new(crate::error::Error {
                message: "No exist Layer name".to_string(),
            })),
        }
    }

    fn set_disable(&mut self, label: String) -> Result<(), Error> {
        match self.layers.get_mut(&label) {
            Some(layer) => {
                layer.set_disable();
                Ok(())
            }
            _ => Err(Box::new(crate::error::Error {
                message: "No exist Layer name".to_string(),
            })),
        }
    }

    fn enable(&self, label: String) -> Result<bool, Error> {
        match self.layers.get(&label) {
            Some(layer) => Ok(layer.enable()),
            _ => Err(Box::new(crate::error::Error {
                message: "No exist Layer name".to_string(),
            })),
        }
    }

    fn remove(&mut self, label: String) {
        self.layers.remove(&label);
        self.sorted.retain(|key| key != &label);
        self.reindex();
    }

    fn set_next(&mut self, label: String) -> Result<usize, Error> {
        match self.layers.get_mut(&label) {
            Some(layer) => {
                layer.next();
                Ok(layer.frame_no)
            }
            _ => Err(Box::new(crate::error::Error {
                message: "No exist Layer name".to_string(),
            })),
        }
    }

    fn wait(&mut self, label: String) -> Result<u64, Error> {
        match self.layers.get_mut(&label) {
            Some(layer) => Ok(layer.wait()),
            _ => Err(Box::new(crate::error::Error {
                message: "No exist Layer name".to_string(),
            })),
        }
    }
}

pub struct Canvas {
    //canvas: Layer,  // 削除 関数で対処
    color: u32,
    background_color: u32,
    pen: Pen,
    layers: PackedLayers,          // ここに全部集約 変更による副作用を考える
    current_layer: Option<String>, // Noneは "__base__"を利用
    frame_no: usize,
    loop_count: Option<u32>,
    fnverbose: fn(&str, Option<VerboseOptions>) -> Result<Option<CallbackResponse>, Error>,
    draw_width: u32,
    draw_height: u32,
    use_canvas_alpha: bool,
    canvas_alpha: u8,
    metadata: Option<HashMap<String, DataMap>>,
    is_animation: bool,
}

pub(crate) fn default_verbose(
    _: &str,
    _: Option<VerboseOptions>,
) -> Result<Option<CallbackResponse>, Error> {
    Ok(None)
}

impl Canvas {
    pub fn try_new(width: u32, height: u32) -> Result<Self, crate::error::Error> {
        let mut this = Self::empty();
        if width >= 0x8000000 || height >= 0x8000000 {
            return Err(crate::error::Error {
                message: format!("image dimensions are too large: {width}x{height}"),
            });
        }
        checked_buffer_len(width, height)?;
        this.layers
            .add("__base__".to_string(), width, height, 0, 0)
            .map_err(|err| crate::error::Error {
                message: err.to_string(),
            })?;
        Ok(this)
    }

    pub fn new(width: u32, height: u32) -> Self {
        Self::try_new(width, height).unwrap_or_else(|_| Self::zero_sized())
    }

    fn zero_sized() -> Self {
        let mut this = Self::empty();
        if this.layers.add("__base__".to_string(), 0, 0, 0, 0).is_err() {
            return Self::empty();
        }
        this
    }

    fn empty() -> Self {
        Self {
            color: 0x00ffffff,
            background_color: 0,
            use_canvas_alpha: false,
            canvas_alpha: 0xff,
            pen: Pen::new(1, 1, vec![255]),
            layers: PackedLayers::new(),
            current_layer: None,
            frame_no: 0,
            loop_count: None,
            fnverbose: default_verbose,
            draw_width: 0,
            draw_height: 0,
            metadata: None,
            is_animation: false,
        }
    }

    pub fn as_ptr(&self) -> *const u8 {
        self.canvas_ref().buffer.as_ptr()
    }

    pub fn layers_len(&self) -> usize {
        self.layers.len()
    }

    /// for Wml2
    pub fn set_verbose(
        &mut self,
        verbose: fn(&str, Option<VerboseOptions>) -> Result<Option<CallbackResponse>, Error>,
    ) {
        self.fnverbose = verbose;
    }

    pub fn set_buckground_color(&mut self, color: u32) {
        self.background_color = color;
    }

    pub fn background_color(&self) -> u32 {
        self.background_color
    }

    pub fn color(&self) -> u32 {
        self.color
    }

    pub fn set_color(&mut self, color: u32) {
        self.color = color;
    }

    pub fn set_pen(&mut self, pen: Pen) {
        self.pen = pen;
    }

    pub fn pen(&self) -> Pen {
        self.pen.clone()
    }

    pub fn set_current(&mut self, current: String) {
        self.current_layer = Some(current);
    }

    pub fn current(&self) -> String {
        if let Some(current) = &self.current_layer {
            current.to_string()
        } else {
            "__base__".to_string()
        }
    }

    pub fn add_frame(
        &mut self,
        label: String,
        width: u32,
        height: u32,
        x: i32,
        y: i32,
    ) -> Result<(), Error> {
        self.layers.add_frame(label.clone(), width, height, x, y)?;
        Ok(())
    }

    pub fn add_layer(
        &mut self,
        label: String,
        width: u32,
        height: u32,
        x: i32,
        y: i32,
    ) -> Result<(), Error> {
        self.layers.add(label.clone(), width, height, x, y)?;
        Ok(())
    }

    pub fn set_layer_alpha(&mut self, label: String, alpha: u8) -> Result<(), Error> {
        if let Some(layer) = self.layers.get_mut(label) {
            layer.set_alpha(alpha);
            Ok(())
        } else {
            Err(Box::new(crate::error::Error {
                message: "No exist Layer name".to_string(),
            }))
        }
    }

    pub fn set_z_index(&mut self, label: String, z_index: i32) -> Result<(), Error> {
        self.layers.set_z_index(label, z_index)
    }

    pub fn move_layer(&mut self, label: String, direction: i8) -> Result<bool, Error> {
        self.layers.move_layer(label, direction)
    }

    pub fn layer(&mut self, label: String) -> Option<&Layer> {
        self.layers.get(label)
    }

    pub fn frame(&mut self, label: String) -> Option<&Layer> {
        self.layers.get_frame(label)
    }

    pub fn layer_mut(&mut self, label: String) -> Option<&mut Layer> {
        self.layers.get_mut(label)
    }
    pub fn frame_mut(&mut self, label: String) -> Option<&mut Layer> {
        self.layers.get_frame_mut(label)
    }

    pub fn set_enable(&mut self, label: String) -> Result<(), Error> {
        self.layers.set_enable(label)
    }

    pub fn set_disable(&mut self, label: String) -> Result<(), Error> {
        self.layers.set_disable(label)
    }

    pub fn enable(&self, label: String) -> Result<bool, Error> {
        self.layers.enable(label)
    }
    pub fn canvas(&mut self) -> &mut Layer {
        self.layers.get_frame_mut("__base__".to_string()).unwrap()
    }

    pub fn canvas_ref(&self) -> &Layer {
        self.layers.get("__base__".to_string()).unwrap()
    }

    pub fn combine(&mut self) {
        self.combine_layers(false);
    }

    pub fn combine_transparent(&mut self) {
        self.combine_layers(true);
    }

    /// Computes a flood-fill [`crate::mask::Mask`] across all enabled layers of this canvas
    /// (including the base canvas when active) without modifying any layer pixels.
    pub fn flood_mask(
        &mut self,
        start_x: i32,
        start_y: i32,
        options: crate::fill::FloodOptions,
    ) -> crate::mask::Mask {
        let width = self.width();
        let height = self.height();
        let Ok(mut combined) = Layer::try_new("__flood_ref__".to_string(), width, height) else {
            return crate::mask::Mask::new(0, 0);
        };
        if self.current_layer.is_none() {
            let base = self.canvas_ref();
            crate::composite::composite_screen(
                base,
                &mut combined,
                0,
                0,
                crate::composite::DrawOptions::default(),
            );
        }
        let sorted = self.layers.sorted().clone();
        for label in sorted {
            if label == "__base__" || !self.layers.enable(label.clone()).unwrap_or_default() {
                continue;
            }
            let Some(layer) = self.layers.get_combined_layer(label) else {
                continue;
            };
            if !layer.enable() {
                continue;
            }
            let (x, y) = layer.pos();
            crate::composite::composite_screen(
                layer,
                &mut combined,
                x,
                y,
                crate::composite::DrawOptions::default(),
            );
        }
        crate::fill::flood_mask(&combined, start_x, start_y, options)
    }

    fn combine_layers(&mut self, transparent_background: bool) {
        let background_color = self.background_color();
        let preserve_base = self.current_layer.is_none();
        let (base_width, base_height, base_buffer) = if preserve_base {
            let canvas = self.canvas_ref();
            (canvas.width(), canvas.height(), canvas.buffer().to_vec())
        } else {
            (0, 0, Vec::new())
        };

        {
            let canvas = self.canvas();
            if transparent_background {
                clear_layer(canvas);
            } else {
                fillrect(canvas, background_color);
            }
        }

        if !base_buffer.is_empty() {
            let base_layer =
                Layer::new_in("__base__".to_string(), base_buffer, base_width, base_height);
            let canvas = self.canvas();
            if transparent_background {
                crate::composite::composite_screen(
                    &base_layer,
                    canvas,
                    0,
                    0,
                    crate::composite::DrawOptions::default(),
                );
            } else {
                draw_over_screen_with_alpha(&base_layer, canvas, 0, 0);
            }
        }

        let sorted = self.layers.sorted().clone();

        for label in sorted {
            if label == "__base__" {
                continue;
            }
            if !self.layers.enable(label.clone()).unwrap_or_default() {
                continue;
            }
            let (x, y, enabled, layer_ptr) = {
                let layer = self.layers.get_combined_layer(label.clone());
                match layer {
                    Some(layer) => {
                        let (x, y) = layer.pos();
                        let enabled = layer.enable();
                        (x, y, enabled, layer as *mut Layer)
                    }
                    None => continue,
                }
            };

            if enabled {
                let canvas = self.canvas();
                let layer = unsafe { &mut *layer_ptr };
                if transparent_background {
                    crate::composite::composite_screen(
                        layer,
                        canvas,
                        x,
                        y,
                        crate::composite::DrawOptions::default(),
                    );
                } else {
                    draw_over_screen_with_alpha(layer, canvas, x, y);
                }
            }
        }
    }
    pub fn clear_layer(&mut self, label: String) -> Result<(), Error> {
        self.layers.clear_layer(label)
    }

    pub fn delete_layer(&mut self, label: String) {
        if self.layers.get_mut(label.clone()).is_some() {
            self.layers.remove(label);
        }
    }

    pub fn set_pos(&mut self, label: String, x: i32, y: i32) {
        if let Some(layer) = self.layers.get_mut(label) {
            layer.set_pos(x, y);
        }
    }

    pub fn move_pos(&mut self, label: String, dx: i32, dy: i32) {
        if let Some(layer) = self.layers.get_mut(label) {
            layer.move_pos(dx, dy);
        }
    }

    pub fn pos(&mut self, label: String) -> Option<(i32, i32)> {
        self.layers.get_mut(label).map(|layer| layer.pos())
    }

    pub fn get_layer_alpha(&mut self, label: String) -> Result<Option<u8>, Error> {
        if let Some(layer) = self.layers.get_mut(label) {
            Ok(layer.alpha())
        } else {
            Err(Box::new(crate::error::Error {
                message: "No exist Layer name".to_string(),
            }))
        }
    }

    pub fn set_next(&mut self, label: String) -> Result<usize, Error> {
        self.layers.set_next(label)
    }

    pub fn wait(&mut self, label: String) -> Result<u64, Error> {
        self.layers.wait(label)
    }

    pub fn is_animation(&self) -> bool {
        self.is_animation
    }

    pub fn metadata(&self) -> Option<&Metadata> {
        self.metadata.as_ref()
    }

    pub fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, color: u32) {
        line::line(self, x0, y0, x1, y1, color)
    }

    pub fn line_antialias(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: u32, size: f32) {
        let alpha = self.alpha().unwrap_or(0xff);
        line::line_antialias(self, x0, y0, x1, y1, color, alpha, size)
    }

    pub fn rect(&mut self, x: i32, y: i32, width: i32, height: i32, color: u32) {
        rect::rect(self, x, y, width, height, color)
    }

    pub fn bezier_curve_2(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        color: u32,
    ) {
        let p = vec![(x0, y0), (x1, y1), (x2, y2)];
        spline::bezier_curve_with_alpha(self, p, color, 0xff, false, None)
    }

    pub fn bezier_curve_3(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        x3: f32,
        y3: f32,
        color: u32,
    ) {
        let p = vec![(x0, y0), (x1, y1), (x2, y2), (x3, y3)];
        spline::bezier_curve_with_alpha(self, p, color, 0xff, false, None)
    }
}

impl Screen for Canvas {
    fn width(&self) -> u32 {
        self.canvas_ref().width
    }

    fn height(&self) -> u32 {
        self.canvas_ref().height
    }

    fn reinit(&mut self, width: u32, height: u32) {
        match allocate_buffer(width, height) {
            Ok(buffer) => {
                self.canvas().width = width;
                self.canvas().height = height;
                self.canvas().buffer = buffer;
            }
            Err(_) => {
                self.canvas().width = 0;
                self.canvas().height = 0;
                self.canvas().buffer.clear();
            }
        }
    }

    fn buffer(&self) -> &[u8] {
        &self.canvas_ref().buffer
    }

    fn buffer_mut(&mut self) -> &mut [u8] {
        &mut self.canvas().buffer
    }

    fn clear(&mut self) {
        self.clear_with_color(self.background_color);
        self.layers.clear();
    }

    fn clear_with_color(&mut self, color: u32) {
        fillrect(self, color);
    }

    fn alpha(&self) -> Option<u8> {
        if self.use_canvas_alpha {
            Some(self.canvas_alpha)
        } else {
            None
        }
    }

    fn set_alpha(&mut self, alpha: u8) {
        self.canvas_alpha = alpha;
        self.use_canvas_alpha = true;
    }
}

impl DrawCallback for Canvas {
    fn init(
        &mut self,
        width: usize,
        height: usize,
        opt: Option<InitOptions>,
    ) -> Result<Option<CallbackResponse>, Error> {
        if width == 0 || height == 0 {
            return Err(Box::new(ImgError::new_const(
                ImgErrorKind::SizeZero,
                "image size zero or minus".to_string(),
            )));
        }

        let width_u32 = u32::try_from(width).map_err(|_| {
            Box::new(crate::error::Error {
                message: "image width is too large".to_string(),
            }) as Error
        })?;
        let height_u32 = u32::try_from(height).map_err(|_| {
            Box::new(crate::error::Error {
                message: "image height is too large".to_string(),
            }) as Error
        })?;
        if self.width() == 0 || self.height() == 0 {
            let buffer =
                allocate_buffer(width_u32, height_u32).map_err(|err| Box::new(err) as Error)?;
            self.canvas().width = width_u32;
            self.canvas().height = height_u32;
            self.canvas().buffer = buffer;
        }

        if let Some(option) = opt {
            self.loop_count = Some(option.loop_count);
            self.frame_no = 0;
            if let Some(background) = &option.background {
                let background_color = (background.red as u32) << 16
                    | (background.green as u32) << 8
                    | (background.blue as u32);
                self.background_color = background_color;
            }
            self.is_animation = option.animation;
        } else {
            self.loop_count = Some(0);
            self.frame_no = 0;
            self.is_animation = false;
        }

        match &self.current_layer.clone() {
            None => {
                self.draw_width = width as u32;
                self.draw_height = height as u32;
            }
            Some(label) => {
                self.layers.truncate(label.to_string());
                let layer = self.layer_mut(label.to_string()).unwrap();
                if layer.width == 0 || layer.height == 0 {
                    let buffer = allocate_buffer(width_u32, height_u32)
                        .map_err(|err| Box::new(err) as Error)?;
                    layer.width = width_u32;
                    layer.height = height_u32;
                    layer.buffer = buffer;
                }
            }
        }
        Ok(None)
    }

    fn draw(
        &mut self,
        start_x: usize,
        start_y: usize,
        width: usize,
        height: usize,
        data: &[u8],
        _: Option<DrawOptions>,
    ) -> Result<Option<CallbackResponse>, Error> {
        let layer;
        let current_layer = &self.current_layer.clone();
        match current_layer {
            Some(label) => {
                if self.frame_no == 0 {
                    layer = self.layer_mut(label.to_string()).unwrap();
                } else {
                    layer = self.frame_mut(label.to_string()).unwrap();
                }
            }
            _ => {
                layer = self.canvas();
            }
        }

        let self_width = layer.width() as usize;
        let self_height = layer.height() as usize;

        let buffer = &mut layer.buffer_mut();
        if start_x >= self_width || start_y >= self_height {
            return Ok(None);
        }
        let w = if self_width < width + start_x {
            self_width - start_x
        } else {
            width
        };
        let h = if self_height < height + start_y {
            self_height - start_y
        } else {
            height
        };
        for y in 0..h {
            let scanline_src = y * width * 4;
            let scanline_dest = (start_y + y) * self_width * 4;
            for x in 0..w {
                let offset_src = scanline_src + x * 4;
                let offset_dest = scanline_dest + (x + start_x) * 4;
                if offset_src + 3 >= data.len() {
                    return Err(Box::new(ImgError::new_const(
                        ImgErrorKind::OutboundIndex,
                        "decoder buffer in draw".to_string(),
                    )));
                }
                buffer[offset_dest] = data[offset_src];
                buffer[offset_dest + 1] = data[offset_src + 1];
                buffer[offset_dest + 2] = data[offset_src + 2];
                buffer[offset_dest + 3] = data[offset_src + 3];
            }
        }
        Ok(None)
    }

    fn terminate(
        &mut self,
        _: Option<TerminateOptions>,
    ) -> Result<Option<CallbackResponse>, Error> {
        self.frame_no = 0;
        if let Some(label) = &self.current_layer {
            self.layers.reset(label.to_string())?;
        }
        Ok(None)
    }

    fn next(&mut self, opt: Option<NextOptions>) -> Result<Option<CallbackResponse>, Error> {
        let current_layer = &self.current_layer.clone();
        if let Some(label) = current_layer {
            if let Some(opt) = opt {
                let (width, height, start_x, start_y);
                if let Some(rect) = opt.image_rect {
                    width = rect.width as u32;
                    height = rect.height as u32;
                    start_x = rect.start_x;
                    start_y = rect.start_y;
                } else {
                    width = self.layer(label.to_string()).unwrap().width();
                    height = self.layer(label.to_string()).unwrap().height();
                    start_x = 0;
                    start_y = 0;
                }
                let await_time = opt.await_time;
                let dispose_option = opt.dispose_option;
                let blend = opt.blend;
                self.add_frame(label.to_string(), width, height, start_x, start_y)?;
                let control = AnimationControl {
                    await_time,
                    dispose_option,
                    blend,
                };
                self.frame_mut(label.to_string()).unwrap().control = Some(control);
                self.frame_no = self.layers.frame_last_no(label.to_string()).unwrap_or(0);
                Ok(Some(CallbackResponse::cont()))
            } else {
                Ok(Some(CallbackResponse::abort()))
            }
        } else {
            Ok(Some(CallbackResponse::abort()))
        }
    }

    fn verbose(
        &mut self,
        str: &str,
        _: Option<VerboseOptions>,
    ) -> Result<Option<CallbackResponse>, Error> {
        (self.fnverbose)(str, None)
    }

    fn set_metadata(
        &mut self,
        key: &str,
        value: DataMap,
    ) -> Result<Option<CallbackResponse>, Error> {
        let hashmap = if let Some(ref mut hashmap) = self.metadata {
            hashmap
        } else {
            self.metadata = Some(HashMap::new());
            self.metadata.as_mut().unwrap()
        };
        hashmap.insert(key.to_string(), value);

        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wml2::draw::{DrawCallback, InitOptions, NextBlend, NextDispose, NextOption, NextOptions};

    fn rgba(r: u8, g: u8, b: u8, a: u8) -> [u8; 4] {
        [r, g, b, a]
    }

    #[test]
    fn canvas_new_zero_keeps_base_layer_and_initializes_on_draw() {
        let mut canvas = Canvas::new(0, 0);

        assert_eq!(canvas.width(), 0);
        assert_eq!(canvas.height(), 0);
        assert!(canvas.layer("__base__".to_string()).is_some());

        canvas.init(1, 1, None).unwrap();
        canvas
            .draw(0, 0, 1, 1, &rgba(0x12, 0x34, 0x56, 0xff), None)
            .unwrap();

        assert_eq!(canvas.width(), 1);
        assert_eq!(canvas.height(), 1);
        assert_eq!(&canvas.buffer()[0..4], &rgba(0x12, 0x34, 0x56, 0xff));
    }

    #[test]
    fn combine_preserves_pixels_drawn_directly_to_base_canvas() {
        let mut canvas = Canvas::new(0, 0);

        canvas.init(1, 1, None).unwrap();
        canvas
            .draw(0, 0, 1, 1, &rgba(0xaa, 0x44, 0x11, 0xff), None)
            .unwrap();

        canvas.combine();

        assert_eq!(&canvas.buffer()[0..4], &rgba(0xaa, 0x44, 0x11, 0xff));
    }

    #[test]
    fn transparent_combine_keeps_empty_pixels_transparent_and_layer_alpha() {
        let mut canvas = Canvas::new(1, 1);
        canvas.add_layer("main".to_string(), 1, 1, 0, 0).unwrap();
        canvas.set_current("main".to_string());
        canvas
            .layer_mut("main".to_string())
            .unwrap()
            .buffer_mut()
            .copy_from_slice(&rgba(0x12, 0x34, 0x56, 0x80));

        canvas.combine_transparent();

        assert_eq!(&canvas.buffer()[0..4], &rgba(0x12, 0x34, 0x56, 0x80));
        canvas.clear_layer("main".to_string()).unwrap();
        canvas.combine_transparent();
        assert_eq!(&canvas.buffer()[0..4], &rgba(0, 0, 0, 0));
    }

    #[test]
    fn transparent_combine_respects_layer_visibility() {
        let mut canvas = Canvas::new(1, 1);
        canvas.add_layer("ink".to_string(), 1, 1, 0, 0).unwrap();
        canvas.set_current("ink".to_string());
        canvas
            .layer_mut("ink".to_string())
            .unwrap()
            .buffer_mut()
            .copy_from_slice(&rgba(0x12, 0x34, 0x56, 0xff));

        canvas.combine_transparent();
        assert_eq!(&canvas.buffer()[0..4], &rgba(0x12, 0x34, 0x56, 0xff));

        canvas.set_disable("ink".to_string()).unwrap();
        canvas.combine_transparent();
        assert_eq!(&canvas.buffer()[0..4], &rgba(0, 0, 0, 0));

        canvas.set_enable("ink".to_string()).unwrap();
        canvas.combine_transparent();
        assert_eq!(&canvas.buffer()[0..4], &rgba(0x12, 0x34, 0x56, 0xff));
    }

    #[test]
    fn transparent_combine_preserves_alpha_of_pixels_on_the_base_canvas() {
        let mut canvas = Canvas::new(1, 1);
        canvas
            .canvas()
            .buffer_mut()
            .copy_from_slice(&rgba(0x70, 0x80, 0x90, 0x40));

        canvas.combine_transparent();

        assert_eq!(&canvas.buffer()[0..4], &rgba(0x70, 0x80, 0x90, 0x40));
    }

    #[test]
    fn animated_layer_switches_visible_frame_after_next() {
        let mut canvas = Canvas::new(0, 0);
        canvas.add_layer("main".to_string(), 0, 0, 0, 0).unwrap();
        canvas.set_current("main".to_string());

        canvas
            .init(
                1,
                1,
                Some(InitOptions {
                    loop_count: 0,
                    background: None,
                    animation: true,
                }),
            )
            .unwrap();
        canvas
            .draw(0, 0, 1, 1, &rgba(0xff, 0x00, 0x00, 0xff), None)
            .unwrap();
        canvas
            .next(Some(NextOptions {
                flag: NextOption::Next,
                await_time: 25,
                image_rect: None,
                dispose_option: Some(NextDispose::None),
                blend: Some(NextBlend::Override),
            }))
            .unwrap();
        canvas
            .draw(0, 0, 1, 1, &rgba(0x00, 0xff, 0x00, 0xff), None)
            .unwrap();
        canvas.terminate(None).unwrap();

        canvas.combine();
        assert_eq!(&canvas.buffer()[0..4], &rgba(0xff, 0x00, 0x00, 0xff));

        canvas.set_next("main".to_string()).unwrap();
        assert_eq!(canvas.wait("main".to_string()).unwrap(), 25);
        canvas.combine();
        assert_eq!(&canvas.buffer()[0..4], &rgba(0x00, 0xff, 0x00, 0xff));
    }

    #[test]
    fn clear_layer_removes_previous_frame_contents_from_composite() {
        let mut canvas = Canvas::new(2, 1);
        canvas.add_layer("main".to_string(), 2, 1, 0, 0).unwrap();
        canvas.set_current("main".to_string());

        canvas
            .draw(
                0,
                0,
                2,
                1,
                &[0xff, 0x00, 0x00, 0xff, 0x00, 0xff, 0x00, 0xff],
                None,
            )
            .unwrap();
        canvas.combine();
        assert_eq!(
            &canvas.buffer()[0..8],
            &[0xff, 0x00, 0x00, 0xff, 0x00, 0xff, 0x00, 0xff,]
        );

        canvas.clear_layer("main".to_string()).unwrap();
        canvas.combine();
        assert_eq!(&canvas.buffer()[0..8], &[0, 0, 0, 255, 0, 0, 0, 255]);
    }

    #[test]
    fn set_current_layer_draws_to_selected_layer_only() {
        let mut canvas = Canvas::new(1, 1);
        canvas.add_layer("main".to_string(), 1, 1, 0, 0).unwrap();
        canvas.add_layer("overlay".to_string(), 1, 1, 0, 0).unwrap();

        canvas.set_current("main".to_string());
        canvas
            .draw(0, 0, 1, 1, &rgba(0x11, 0x22, 0x33, 0xff), None)
            .unwrap();

        canvas.set_current("overlay".to_string());
        canvas
            .draw(0, 0, 1, 1, &rgba(0xaa, 0xbb, 0xcc, 0x80), None)
            .unwrap();

        assert_eq!(
            &canvas.layer("main".to_string()).unwrap().buffer()[0..4],
            &rgba(0x11, 0x22, 0x33, 0xff)
        );
        assert_eq!(
            &canvas.layer("overlay".to_string()).unwrap().buffer()[0..4],
            &rgba(0xaa, 0xbb, 0xcc, 0x80)
        );
    }
}
