//! Tells people from the room they are in.
//!
//! The network is Longpipe, which was made for calls: it is small, it knows hair, headphones and hands with things in
//! them, and it is better at every size than the one that most apps in browsers use. It first makes the picture smaller,
//! finds what belongs to people, and then uses the larger picture to find where exactly they end.

use anyhow::{Context, Result, ensure};
use hub_extras::Extra;

use crate::{
    gpu::Gpu,
    net::{After, Layer, Net, Numbers, Second, Steps, Weights, Window},
};

/// A network, and the size of the picture that it was taught with.
struct Model {
    extra: Extra,
    file: &'static str,
    size: (u32, u32),
}

const SMALL: Model = Model { extra: Extra::SMALL_BACKGROUND_EFFECTS, file: "small.bin", size: (384, 224) };
/// Sees ears and fingers more clearly, for about four times the work.
const MEDIUM: Model = Model { extra: Extra::BACKGROUND_EFFECTS, file: "medium.bin", size: (512, 320) };

impl Model {
    fn best_for(gpu: &Gpu) -> &'static Self {
        if gpu.is_strong { &MEDIUM } else { &SMALL }
    }
}

/// What a computer with this graphics card needs before it can find anybody.
pub(crate) fn extra(gpu: &Gpu) -> Extra {
    Model::best_for(gpu).extra
}

pub(crate) struct People {
    /// Where the picture goes, as red, green and blue between 0 and 1.
    pub picture: Numbers,
    /// How much of each place belongs to people, in the first channel.
    pub share: Numbers,
    steps: Steps,
}

impl People {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let model = Model::best_for(gpu);
        let file = model.extra.files().context("the network isn't on this computer yet")?.read(model.file)?;
        let weights = Weights::read(&file)?;
        let picture = Numbers::new(gpu, model.size, 1);
        let mut net = Net::new(gpu);

        let smaller = Window { size: 3, step: 2, edge: 1 };
        let layer = weights.layer("wrapper.down1")?;
        let half = net.mix(&picture, Second::None, layer, smaller, After::NotNegative)?;
        let half = net.mix(&half, Second::None, weights.layer("wrapper.adapter")?, Window::ONE, After::Nothing)?;

        let found = Finder { net: &mut net, weights: &weights }.find(&half)?;

        let layer = two_of_four(weights.layer("wrapper.expandFeat")?);
        let found = net.resize(&found, half.size(), After::Nothing);
        let found = net.mix(&found, Second::None, layer, Window::new(3, 1), After::NotNegative)?;
        let found = net.resize(&found, model.size, After::Nothing);
        let layer = one_of_four(weights.layer("wrapper.upCombine")?)?;
        let share = net.mix(&found, Second::Beside(&picture), layer, Window::new(3, 1), After::ZeroToOne)?;
        Ok(Self { picture, share, steps: net.done() })
    }

    pub fn find(&self, pass: &mut wgpu::ComputePass<'_>) {
        self.steps.run(pass);
    }
}

struct Finder<'a, 'b> {
    net: &'a mut Net<'b>,
    weights: &'a Weights<'a>,
}

impl Finder<'_, '_> {
    /// An EfficientNet looks at the picture from closer and closer up to further and further away. Then every step back to
    /// finer numbers adds what it saw at that distance.
    fn find(&mut self, picture: &Numbers) -> Result<Numbers> {
        let layer = self.weights.layer("base.encoder.stem")?;
        let seen = self.net.mix(picture, Second::None, layer, Window::new(3, 2), After::UpToSix)?;
        let seen = self.net.each(&seen, self.weights.layer("base.encoder.s0.dw")?, Window::new(3, 1))?;
        let mut seen = self.plain(&seen, "base.encoder.s0.pw", After::Nothing)?;

        // The last one of every size, except for the last size of all.
        let mut sizes: Vec<Numbers> = Vec::new();
        for stage in 1.. {
            if !self.weights.has(&format!("base.encoder.s{stage}.0.expand")) {
                break;
            }
            let step = if stage == 4 || stage == 6 { 1 } else { 2 };
            if step == 2 && stage > 1 {
                sizes.push(seen.clone());
            }
            for block in 0.. {
                let name = format!("base.encoder.s{stage}.{block}");
                if !self.weights.has(&format!("{name}.expand")) {
                    break;
                }
                seen = self.block(&seen, &name, if block == 0 { step } else { 1 })?;
            }
        }

        let mut found = self.plain(&seen, "base.bottleneck", After::UpToSix)?;
        for (block, size) in sizes.iter().rev().enumerate() {
            let name = format!("base.decoder.blocks.{block}");
            let finer = self.net.resize(&found, size.size(), After::Nothing);
            let first = self.weights.layer(&format!("{name}.conv1"))?;
            let both = self.net.mix(&finer, Second::Beside(size), first, Window::new(3, 1), After::UpToSix)?;
            let second = self.weights.layer(&format!("{name}.conv2"))?;
            found = self.net.mix(&both, Second::None, second, Window::new(3, 1), After::UpToSix)?;
        }
        // The network makes the numbers finer and mixes them then. The other way round it is the same, and less work.
        let found = self.plain(&found, "base.decoder.finalUpsample", After::Nothing)?;
        Ok(self.net.resize(&found, (found.width * 2, found.height * 2), After::UpToSix))
    }

    /// More channels, each of them looks around, and back to fewer channels. What came is added if it fits.
    fn block(&mut self, from: &Numbers, name: &str, step: u32) -> Result<Numbers> {
        let wide = self.plain(from, &format!("{name}.expand"), After::UpToSix)?;
        let layer = self.weights.layer(&format!("{name}.dw"))?;
        let size = ((layer.mixed.len() / layer.added.len()) as u32).isqrt();
        ensure!(size % 2 == 1, "{name} has a window of {size}");
        let around = self.net.each(&wide, layer, Window::new(size, step))?;
        let layer = self.weights.layer(&format!("{name}.proj"))?;
        let fits = step == 1 && layer.added.len() as u32 == from.groups * 4;
        let second = if fits { Second::Added(from) } else { Second::None };
        self.net.mix(&around, second, layer, Window::ONE, After::Nothing)
    }

    fn plain(&mut self, from: &Numbers, name: &str, after: After) -> Result<Numbers> {
        self.net.mix(from, Second::None, self.weights.layer(name)?, Window::ONE, after)
    }
}

/// Some layers make only two channels, and their blocks have only two rows.
fn two_of_four(layer: Layer) -> Layer {
    let mixed = layer.mixed.as_chunks().0.iter().flat_map(|&[a, b]| [a, b, 0.0, 0.0]).collect();
    Layer { mixed, ..layer }
}

/// The last layer makes one channel out of two that were found and the three colours. Its weights lie the other way: for
/// each place of the window the two, and after all of these the three.
fn one_of_four(layer: Layer) -> Result<Layer> {
    let fours = layer.mixed.as_chunks::<4>().0;
    ensure!(fours.len() == 18, "the last layer has {} blocks", fours.len());
    let (found, colours) = fours.split_at(9);
    let column = |&weight: &f32| [weight, 0.0, 0.0, 0.0];
    let mixed = found.iter().zip(colours).flat_map(|(a, b)| a.iter().chain(b).flat_map(column)).collect();
    Ok(Layer { mixed, ..layer })
}
