//! SigLIP 2 as published in <https://github.com/google-research/big_vision>, only for using it and not for training.
//!
//! All sizes follow from the weights, except for the number of heads.

use candle_core::{D, Device, Tensor};
use image::RgbImage;

use crate::{Result, Vector, VisionError, tokenizer::Tokenizer, weights::Weights};

struct Linear {
    kernel: Tensor,
    bias: Tensor,
}

impl Linear {
    /// `inputs` says how many numbers go in, because the kernels of attention are stored divided into heads.
    fn new(kernel: Tensor, bias: Tensor, inputs: usize) -> Result<Self> {
        Ok(Self { kernel: kernel.reshape((inputs, ()))?, bias: bias.flatten_all()? })
    }

    fn apply(&self, x: &Tensor) -> Result<Tensor> {
        Ok(x.matmul(&self.kernel)?.broadcast_add(&self.bias)?)
    }
}

struct Norm {
    scale: Tensor,
    bias: Tensor,
}

impl Norm {
    fn apply(&self, x: &Tensor) -> Result<Tensor> {
        let x = x.broadcast_sub(&x.mean_keepdim(D::Minus1)?)?;
        let deviation = (x.sqr()?.mean_keepdim(D::Minus1)? + 1e-6)?.sqrt()?;
        Ok(x.broadcast_div(&deviation)?.broadcast_mul(&self.scale)?.broadcast_add(&self.bias)?)
    }
}

struct Attention {
    heads: usize,
    query: Linear,
    key: Linear,
    value: Linear,
    out: Linear,
}

impl Attention {
    /// Each place in `x` gathers what it needs from all places in `from`. Both are lists of places without a batch.
    fn apply(&self, x: &Tensor, from: &Tensor) -> Result<Tensor> {
        let split = |x: Tensor| Ok::<_, VisionError>(x.reshape((x.dim(0)?, self.heads, ()))?.transpose(0, 1)?);
        let query = split(self.query.apply(x)?)?.contiguous()?;
        let key = split(self.key.apply(from)?)?.transpose(1, 2)?.contiguous()?;
        let value = split(self.value.apply(from)?)?.contiguous()?;
        let scale = (query.dim(D::Minus1)? as f64).sqrt();
        let scores = (query.matmul(&key)? / scale)?;
        let scores = scores.broadcast_sub(&scores.max_keepdim(D::Minus1)?)?.exp()?;
        let weights = scores.broadcast_div(&scores.sum_keepdim(D::Minus1)?)?;
        self.out.apply(&weights.matmul(&value)?.transpose(0, 1)?.flatten_from(1)?)
    }
}

struct Mlp(Linear, Linear);

impl Mlp {
    fn apply(&self, x: &Tensor) -> Result<Tensor> {
        self.1.apply(&self.0.apply(x)?.gelu()?)
    }
}

struct Block {
    before_attention: Norm,
    attention: Attention,
    before_mlp: Norm,
    mlp: Mlp,
}

struct Encoder {
    blocks: Vec<Block>,
    norm: Norm,
}

/// Reads the parts of a model. The weights of all blocks are stored together, so `layer` picks one.
struct Parts<'a> {
    weights: &'a Weights,
    path: String,
    layer: Option<usize>,
}

impl Parts<'_> {
    fn get(&self, name: &str) -> Result<Tensor> {
        let name = format!("{}/{name}", self.path);
        match self.layer {
            Some(layer) => self.weights.row(&name, layer),
            None => self.weights.get(&name),
        }
    }

    fn norm(&self, name: &str) -> Result<Norm> {
        Ok(Norm { scale: self.get(&format!("{name}/scale"))?, bias: self.get(&format!("{name}/bias"))? })
    }

    fn linear(&self, name: &str) -> Result<Linear> {
        let kernel = self.get(&format!("{name}/kernel"))?;
        let inputs = kernel.dim(0)?;
        Linear::new(kernel, self.get(&format!("{name}/bias"))?, inputs)
    }

    fn attention(&self, heads: usize) -> Result<Attention> {
        let name = "MultiHeadDotProductAttention_0";
        let out = self.get(&format!("{name}/out/kernel"))?;
        let inputs = out.dim(0)? * out.dim(1)?;
        Ok(Attention {
            heads,
            query: self.linear(&format!("{name}/query"))?,
            key: self.linear(&format!("{name}/key"))?,
            value: self.linear(&format!("{name}/value"))?,
            out: Linear::new(out, self.get(&format!("{name}/out/bias"))?, inputs)?,
        })
    }

    fn mlp(&self) -> Result<Mlp> {
        Ok(Mlp(self.linear("MlpBlock_0/Dense_0")?, self.linear("MlpBlock_0/Dense_1")?))
    }
}

impl Encoder {
    fn load(weights: &Weights, path: &str, heads: usize) -> Result<Self> {
        let layers = weights.shape(&format!("{path}/encoderblock/LayerNorm_0/scale"))?[0];
        let blocks = (0..layers).map(|layer| {
            let parts = Parts { weights, path: format!("{path}/encoderblock"), layer: Some(layer) };
            Ok(Block {
                before_attention: parts.norm("LayerNorm_0")?,
                attention: parts.attention(heads)?,
                before_mlp: parts.norm("LayerNorm_1")?,
                mlp: parts.mlp()?,
            })
        });
        let blocks = blocks.collect::<Result<_>>()?;
        Ok(Self { blocks, norm: Parts { weights, path: path.into(), layer: None }.norm("encoder_norm")? })
    }

    fn apply(&self, mut x: Tensor) -> Result<Tensor> {
        for block in &self.blocks {
            let y = block.before_attention.apply(&x)?;
            x = (x + block.attention.apply(&y, &y)?)?;
            let y = block.before_mlp.apply(&x)?;
            x = (x + block.mlp.apply(&y)?)?;
        }
        self.norm.apply(&x)
    }
}

pub struct ImageTower {
    patch: usize,
    patches: Linear,
    positions: Tensor,
    encoder: Encoder,
    /// Asks all patches what matters about the picture as a whole.
    probe: Tensor,
    pool: Attention,
    before_mlp: Norm,
    mlp: Mlp,
}

impl ImageTower {
    pub fn load(weights: &Weights, heads: usize) -> Result<Self> {
        let img = Parts { weights, path: "img".into(), layer: None };
        let head = Parts { weights, path: "img/MAPHead_0".into(), layer: None };
        let kernel = img.get("embedding/kernel")?;
        let (patch, _, colors, _) = kernel.dims4()?;
        Ok(Self {
            patch,
            patches: Linear::new(kernel, img.get("embedding/bias")?, patch * patch * colors)?,
            positions: img.get("pos_embedding")?.squeeze(0)?,
            encoder: Encoder::load(weights, "img/Transformer", heads)?,
            probe: head.get("probe")?.squeeze(0)?,
            pool: head.attention(heads)?,
            before_mlp: head.norm("LayerNorm_0")?,
            mlp: head.mlp()?,
        })
    }

    /// The picture must have the resolution the model was made for.
    pub fn look(&self, picture: &RgbImage) -> Result<Vector> {
        let (width, height) = (picture.width() as usize, picture.height() as usize);
        let pixels = picture.as_raw().iter().map(|value| f32::from(*value) / 127.5 - 1.0).collect();
        let (rows, columns) = (height / self.patch, width / self.patch);
        let patches = Tensor::from_vec(pixels, (rows, self.patch, columns, self.patch * 3), &Device::Cpu)?
            .transpose(1, 2)?
            .reshape((rows * columns, ()))?;
        let x = self.encoder.apply((self.patches.apply(&patches)? + &self.positions)?)?;
        let x = self.pool.apply(&self.probe, &x)?;
        let x = (&x + self.mlp.apply(&self.before_mlp.apply(&x)?)?)?;
        Ok(Vector::new(&x.flatten_all()?.to_vec1()?))
    }
}

pub struct TextTower {
    tokenizer: Tokenizer,
    /// Kept open instead of loading the words, which are more than half of the model.
    weights: Weights,
    positions: Tensor,
    encoder: Encoder,
    head: Linear,
}

impl TextTower {
    pub fn load(weights: Weights, vocabulary: &[u8], heads: usize) -> Result<Self> {
        let txt = Parts { weights: &weights, path: "txt".into(), layer: None };
        Ok(Self {
            tokenizer: Tokenizer::new(vocabulary)?,
            positions: txt.get("pos_embedding")?.squeeze(0)?,
            encoder: Encoder::load(&weights, "txt/Encoder_0", heads)?,
            head: txt.linear("head")?,
            weights,
        })
    }

    pub fn read(&self, text: &str) -> Result<Vector> {
        let tokens = self.tokenizer.tokens(text, self.positions.dim(0)?);
        let words = tokens.iter().map(|token| self.weights.row("txt/Embed_0/embedding", *token));
        let words = Tensor::stack(&words.collect::<Result<Vec<_>>>()?, 0)?;
        let x = self.encoder.apply((words + &self.positions)?)?;
        let last = x.narrow(0, tokens.len() - 1, 1)?;
        Ok(Vector::new(&self.head.apply(&last)?.flatten_all()?.to_vec1()?))
    }
}
