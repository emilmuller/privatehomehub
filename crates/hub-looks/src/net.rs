//! Runs a neural network on the graphics card, whatever make it is of.
//!
//! It knows the three kinds of layers that a network needs to find something in a picture, and nothing more. That is why
//! it fits into a few pages, needs no library from the maker of the card, and starts in a moment.

use std::collections::HashMap;

use anyhow::{Context, Result, ensure};
use half::f16;

use crate::gpu::Gpu;

/// What a network has learned, by the names of its layers.
pub(crate) struct Weights<'a> {
    places: HashMap<String, (usize, usize)>,
    numbers: &'a [u8],
}

impl<'a> Weights<'a> {
    /// Reads the files of Longpipe with numbers of half size: the length of a table of contents, the table, the numbers.
    pub fn read(file: &'a [u8]) -> Result<Self> {
        let (length, rest) = file.split_first_chunk::<4>().context("the model is empty")?;
        let (table, numbers) = rest.split_at_checked(u32::from_le_bytes(*length) as usize).context("a short model")?;
        let table: serde_json::Value = serde_json::from_slice(table)?;
        ensure!(table["__dtype__"] == "f16", "the model has numbers of another size");
        let mut places = HashMap::new();
        list(&table, &mut String::new(), &mut places);
        Ok(Self { places, numbers })
    }

    pub fn has(&self, name: &str) -> bool {
        self.places.contains_key(&format!("{name}.weights"))
    }

    fn get(&self, name: &str) -> Result<Vec<f32>> {
        let &(from, length) = self.places.get(name).with_context(|| format!("the model has no {name}"))?;
        let bytes = self.numbers.get(from * 2..(from + length) * 2).context("a short model")?;
        Ok(bytes.as_chunks().0.iter().map(|&two| f16::from_le_bytes(two).to_f32()).collect())
    }

    /// What is added at the end of a layer, one number for each channel, and what the layer mixes with.
    pub fn layer(&self, name: &str) -> Result<Layer> {
        Ok(Layer { added: self.get(&format!("{name}.bias"))?, mixed: self.get(&format!("{name}.weights"))? })
    }
}

fn list(value: &serde_json::Value, name: &mut String, places: &mut HashMap<String, (usize, usize)>) {
    let mut inside = |key: &str, value: &serde_json::Value| {
        let length = name.len();
        if !name.is_empty() {
            name.push('.');
        }
        name.push_str(key);
        list(value, name, places);
        name.truncate(length);
    };
    match value {
        serde_json::Value::Object(things) => {
            if let (Some(offset), Some(length)) = (things.get("offset"), things.get("length")) {
                if let (Some(offset), Some(length)) = (offset.as_u64(), length.as_u64()) {
                    places.insert(name.clone(), (offset as usize, length as usize));
                }
                return;
            }
            things.iter().for_each(|(key, value)| inside(key, value));
        }
        serde_json::Value::Array(things) => {
            things.iter().enumerate().for_each(|(index, value)| inside(&index.to_string(), value));
        }
        _ => {}
    }
}

pub(crate) struct Layer {
    pub added: Vec<f32>,
    pub mixed: Vec<f32>,
}

impl Layer {
    /// With what is added in front, and as many channels as fit into groups of four.
    fn together(mut self) -> Vec<f32> {
        self.added.resize(self.added.len().next_multiple_of(4), 0.0);
        self.added.extend(self.mixed);
        self.added
    }
}

/// The numbers between two layers: some channels, in groups of four, for every place of a grid.
#[derive(Clone)]
pub(crate) struct Numbers {
    pub buffer: wgpu::Buffer,
    pub width: u32,
    pub height: u32,
    pub groups: u32,
}

impl Numbers {
    pub fn new(gpu: &Gpu, (width, height): (u32, u32), groups: u32) -> Self {
        Self { buffer: gpu.room_for(u64::from(width * height * groups) * 16), width, height, groups }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}

/// Which numbers a layer looks at for one place, and how far it goes from there to the next one.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Window {
    pub size: u32,
    pub step: u32,
    /// How far it reaches over the upper and the left edge at the first place.
    pub edge: u32,
}

impl Window {
    pub const ONE: Self = Self { size: 1, step: 1, edge: 0 };

    /// The same number of places as before, or half as many. Then the edge is where TensorFlow puts it.
    pub fn new(size: u32, step: u32) -> Self {
        Self { size, step, edge: (size - step) / 2 }
    }
}

/// What a layer does with its numbers at the end.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum After {
    Nothing,
    UpToSix,
    NotNegative,
    ZeroToOne,
}

/// What else a layer looks at.
#[derive(Clone, Copy)]
pub(crate) enum Second<'a> {
    None,
    Beside(&'a Numbers),
    Added(&'a Numbers),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Kind {
    shader: &'static str,
    window: Window,
    second: u32,
    after: u32,
}

struct Step {
    pipeline: wgpu::ComputePipeline,
    bound: wgpu::BindGroup,
    times: [u32; 3],
}

/// Puts layers together. Those of one kind share what the graphics card has to be taught.
pub(crate) struct Net<'a> {
    gpu: &'a Gpu,
    kinds: HashMap<Kind, wgpu::ComputePipeline>,
    steps: Vec<Step>,
}

/// A network that is ready to run.
pub(crate) struct Steps(Vec<Step>);

impl Steps {
    pub fn run(&self, pass: &mut wgpu::ComputePass<'_>) {
        for Step { pipeline, bound, times: [x, y, z] } in &self.0 {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bound, &[]);
            pass.dispatch_workgroups(*x, *y, *z);
        }
    }
}

impl<'a> Net<'a> {
    pub fn new(gpu: &'a Gpu) -> Self {
        Self { gpu, kinds: HashMap::new(), steps: Vec::new() }
    }

    pub fn done(self) -> Steps {
        Steps(self.steps)
    }

    /// Mixes all channels.
    pub fn mix(
        &mut self,
        from: &Numbers,
        second: Second<'_>,
        layer: Layer,
        window: Window,
        after: After,
    ) -> Result<Numbers> {
        let made = layer.added.len().div_ceil(4) as u32;
        let (kind, also, further) = match second {
            Second::None => (0, from, 0),
            Second::Beside(also) => (1, also, also.groups),
            Second::Added(also) => (2, also, 0),
        };
        ensure!(
            layer.mixed.len() as u32 == window.size.pow(2) * made * (from.groups + further) * 16,
            "a layer has {} numbers, which do not fit",
            layer.mixed.len()
        );
        let to = Self::room(self.gpu, from, window, made);
        let kind = Kind { shader: include_str!("shaders/mix.wgsl"), window, second: kind, after: after as u32 };
        let weights = self.gpu.numbers(&layer.together());
        let sizes = [from.width, from.height, to.width, to.height, from.groups, further, made, 0];
        self.step(kind, &[&from.buffer, &also.buffer, &weights, &to.buffer], sizes, made.div_ceil(4));
        Ok(to)
    }

    /// Mixes every channel only with itself.
    pub fn each(&mut self, from: &Numbers, layer: Layer, window: Window) -> Result<Numbers> {
        ensure!(layer.mixed.len() as u32 == window.size.pow(2) * from.groups * 4, "a layer does not fit");
        let to = Self::room(self.gpu, from, window, from.groups);
        let kind = Kind { shader: include_str!("shaders/each.wgsl"), window, second: 0, after: 0 };
        let weights = self.gpu.numbers(&layer.together());
        let sizes = [from.width, from.height, to.width, to.height, from.groups, 0, 0, 0];
        self.step(kind, &[&from.buffer, &weights, &to.buffer], sizes, from.groups);
        Ok(to)
    }

    pub fn resize(&mut self, from: &Numbers, size: (u32, u32), after: After) -> Numbers {
        let to = Numbers::new(self.gpu, size, from.groups);
        let shader = include_str!("shaders/resize.wgsl");
        let kind = Kind { shader, window: Window::ONE, second: 0, after: after as u32 };
        let sizes = [from.width, from.height, to.width, to.height, from.groups, 0, 0, 0];
        self.step(kind, &[&from.buffer, &to.buffer], sizes, from.groups);
        to
    }

    fn room(gpu: &Gpu, from: &Numbers, window: Window, groups: u32) -> Numbers {
        let size = |length: u32| length.div_ceil(window.step);
        Numbers::new(gpu, (size(from.width), size(from.height)), groups)
    }

    fn step(&mut self, kind: Kind, buffers: &[&wgpu::Buffer], sizes: [u32; 8], deep: u32) {
        let gpu = self.gpu;
        let pipeline = self.kinds.entry(kind).or_insert_with(|| {
            let Kind { shader, window, second, after } = kind;
            let named = [
                ("WINDOW", window.size),
                ("STEP", window.step),
                ("EDGE", window.edge),
                ("SECOND", second),
                ("AFTER", after),
            ];
            // Not every kind of layer has all of them.
            let constants: Vec<_> = named
                .into_iter()
                .filter(|(name, _)| shader.contains(&format!("override {name}:")))
                .map(|(name, value)| (name, f64::from(value)))
                .collect();
            gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: None,
                layout: None,
                module: &gpu.shader(shader),
                entry_point: Some("main"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &constants,
                    // Every number is written before it is read.
                    zero_initialize_workgroup_memory: false,
                },
                cache: None,
            })
        });
        let sizes_buffer = gpu.uniform(&sizes);
        let mut things = vec![sizes_buffer.as_entire_binding()];
        things.extend(buffers.iter().map(|buffer| buffer.as_entire_binding()));
        let bound = gpu.bind(&pipeline.get_bind_group_layout(0), &things);
        let [_, _, width, height, ..] = sizes;
        let times = [width.div_ceil(8), height.div_ceil(8), deep];
        self.steps.push(Step { pipeline: pipeline.clone(), bound, times });
    }
}
