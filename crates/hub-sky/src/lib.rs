//! The sky over a place with its weather, moving: the sun, the moon and the stars where they stand, clouds that the light
//! goes through, and rain and snow that fall with the wind. Nothing in it is a photo or a drawing. The graphics card
//! works it out from the forecast.

mod scene;

use std::thread;

use anyhow::{Context, Result};
use hub_gpu::{COLOUR, Gpu, LIGHT, Painter, Paper, Scene, Step, wgpu};

pub use hub_gpu::Picture;
pub use scene::{Glass, Shot, Weather};

/// How many steps the noise that clouds are made of has in each direction.
const FINE: u32 = 128;
/// The light in the air changes so slowly from place to place that this is enough.
const AIR: (u32, u32) = (128, 96);

/// Everything that is needed to draw it, on the graphics card. It takes a moment to get there, so do this and
/// [`Scene::draw`] in the background.
pub struct Sky {
    gpu: Gpu,
    air: Painter,
    on_clouds: Painter,
    clouds: Painter,
    aurora: Painter,
    behind: Painter,
    stars: Painter,
    finish: Painter,
    block: wgpu::TextureView,
    around: wgpu::Sampler,
    edge: wgpu::Sampler,
    airs: wgpu::TextureView,
    lights: wgpu::TextureView,
    canvas: Option<Canvas>,
}

struct Canvas {
    /// As fine as the clouds. It stays as it was while there are none.
    aurora: wgpu::TextureView,
    behind: wgpu::TextureView,
    /// The clouds of the last picture and of this one, in turns.
    clouds: [wgpu::TextureView; 2],
    size: (u32, u32),
    /// The last picture on it.
    last: Option<Shot>,
}

/// What `view.wgsl` calls `View`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct View {
    size: [f32; 2],
    horizon: f32,
    dot: f32,
    life: f32,
    anew: f32,
    eye: f32,
    night: f32,
    sun: [f32; 4],
    moon: [f32; 4],
    clouds: [f32; 4],
    drift: [f32; 4],
    falls: [f32; 4],
    flash: [f32; 4],
    glass: [f32; 4],
    round: f32,
    shade: f32,
    words: [f32; 2],
    aurora: [f32; 4],
}

impl Sky {
    /// Say what the graphics card is called that draws the window, if you know. It is awake anyway.
    pub fn new(card: Option<&str>) -> Result<Self> {
        let gpu = Gpu::find(card)?;
        macro_rules! shader {
            ($name:literal) => {
                gpu.shader(concat!(include_str!("view.wgsl"), include_str!($name)))
            };
        }
        let painter = |module: &wgpu::ShaderModule, pixel| gpu.painter(module, ["corner", pixel], LIGHT, None);
        // Windows takes long to get a shader ready, so all of them at once.
        let (air, clouds, aurora, behind, stars, finish) = thread::scope(|scope| {
            let air = scope.spawn(|| {
                let module = shader!("air.wgsl");
                (painter(&module, "air"), painter(&module, "on_clouds"))
            });
            let clouds = scope.spawn(|| painter(&shader!("clouds.wgsl"), "clouds"));
            let aurora = scope.spawn(|| painter(&shader!("aurora.wgsl"), "aurora"));
            let behind = scope.spawn(|| painter(&shader!("behind.wgsl"), "behind"));
            let stars =
                scope.spawn(|| gpu.painter(&shader!("stars.wgsl"), ["star", "speck"], LIGHT, Some(hub_earth::STARS)));
            let finish = scope.spawn(|| gpu.painter(&shader!("finish.wgsl"), ["corner", "finish"], COLOUR, None));
            (air.join(), clouds.join(), aurora.join(), behind.join(), stars.join(), finish.join())
        });
        const BROKEN: &str = "a shader of the sky does not work";
        let (air, on_clouds) = air.ok().context(BROKEN)?;
        let block = gpu.volume(&gpu.shader(include_str!("noise.wgsl")), "fill", FINE);
        let sky = Self {
            air,
            on_clouds,
            clouds: clouds.ok().context(BROKEN)?,
            aurora: aurora.ok().context(BROKEN)?,
            behind: behind.ok().context(BROKEN)?,
            stars: stars.ok().context(BROKEN)?,
            finish: finish.ok().context(BROKEN)?,
            block,
            around: gpu.sampler(true),
            edge: gpu.edge(),
            airs: gpu.sheet(AIR, LIGHT),
            lights: gpu.sheet((2, 1), LIGHT),
            canvas: None,
            gpu,
        };
        sky.gpu.finish()?;
        Ok(sky)
    }
}

impl Scene for Sky {
    type Shot = Shot;

    fn gpu(&self) -> &Gpu {
        &self.gpu
    }

    fn size(shot: &Shot) -> (u32, u32) {
        shot.size
    }

    fn draw(&mut self, shot: &Shot, onto: &Paper) {
        let gpu = &self.gpu;
        let mut canvas = self.canvas.take().filter(|canvas| canvas.size == shot.size).unwrap_or_else(|| {
            // Clouds have no sharp edges, so a quarter of the pixels is enough.
            let small = (shot.size.0.div_ceil(2), shot.size.1.div_ceil(2));
            Canvas {
                aurora: gpu.sheet(small, LIGHT),
                behind: gpu.sheet(shot.size, LIGHT),
                clouds: [gpu.sheet(small, LIGHT), gpu.sheet(small, LIGHT)],
                size: shot.size,
                last: None,
            }
        });
        // The more is still as it was, the more of the last picture is good for this one.
        let anew = canvas.last.map_or(1., |last| shot.differs_from(&last));
        let (view, sky) = shot.view(anew);
        let view = gpu.uniform(bytemuck::bytes_of(&view));
        let sky = gpu.uniform(bytemuck::bytes_of(&sky));
        let seen = wgpu::BindingResource::TextureView;
        let (view, sky) = (view.as_entire_binding(), sky.as_entire_binding());
        let (around, edge) = (wgpu::BindingResource::Sampler(&self.around), wgpu::BindingResource::Sampler(&self.edge));
        let [before, now] = &canvas.clouds;
        let only_view = std::slice::from_ref(&view);
        let aurora = [view.clone(), seen(&self.block), around.clone()];
        let clouds = [
            view.clone(),
            seen(&self.block),
            around.clone(),
            seen(&self.airs),
            seen(&self.lights),
            edge.clone(),
            seen(before),
        ];
        let behind =
            [view.clone(), seen(&self.airs), edge.clone(), seen(&self.block), around.clone(), seen(&canvas.aurora)];
        let stars = [view.clone(), sky];
        let finish = [view.clone(), seen(&canvas.behind), seen(now), edge, seen(&self.block), around];

        let (air, on_clouds) = ([(&self.air, only_view)], [(&self.on_clouds, only_view)]);
        let (aurora, clouds) = ([(&self.aurora, &aurora[..])], [(&self.clouds, &clouds[..])]);
        let behind = [(&self.behind, &behind[..]), (&self.stars, &stars[..])];
        let mut sheets: Vec<(&wgpu::TextureView, &[Step<'_>])> = vec![(&self.airs, &air), (&self.lights, &on_clouds)];
        if shot.aurora() > 0. {
            sheets.push((&canvas.aurora, &aurora));
        }
        sheets.extend([(now, &clouds[..]), (&canvas.behind, &behind[..])]);
        gpu.paint(&sheets, onto, &[(&self.finish, &finish)]);
        canvas.clouds.swap(0, 1);
        canvas.last = Some(*shot);
        self.canvas = Some(canvas);
    }
}
