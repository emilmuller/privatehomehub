//! The passes of the graphics card, one after the other.

use std::thread;

use anyhow::{Context, Result};
use hub_gpu::{COLOUR, Gpu, LIGHT, Painter, Paper, Scene, Step, wgpu};

use crate::scene::Shot;

/// How many steps the noise that clouds are made of has in each direction.
const FINE: u32 = 128;
/// The light in the air changes so slowly from place to place that this is enough.
const AIR: (u32, u32) = (128, 96);
/// After so many turns it starts to count again, while a shader can still tell one from the next.
const TURNS: u32 = 1 << 16;

/// Everything that is needed to draw it, on the graphics card. It takes a moment to get there, so do this and
/// [`Scene::draw`] in the background.
pub struct Sky {
    gpu: Gpu,
    air: Painter,
    on_clouds: Painter,
    clouds: Painter,
    aurora: Painter,
    /// Put what is new of each of the two between what was there before.
    weave: [Painter; 2],
    behind: Painter,
    stars: Painter,
    small: Painter,
    frost: Painter,
    finish: Painter,
    block: wgpu::TextureView,
    around: wgpu::Sampler,
    edge: wgpu::Sampler,
    airs: wgpu::TextureView,
    lights: wgpu::TextureView,
    /// The sun that the light in the air is from.
    lit: Option<[f32; 3]>,
    canvas: Option<Canvas>,
}

struct Canvas {
    clouds: Woven,
    /// It stays as it was while there are no northern lights.
    aurora: Woven,
    behind: wgpu::TextureView,
    /// What is seen through frosted glass: the scene in small, and what the glass makes of it.
    frost: [wgpu::TextureView; 2],
    size: (u32, u32),
    /// How often clouds were painted on it.
    turn: u32,
    /// The last picture on it.
    last: Option<Shot>,
}

/// A sheet on which only one dot out of four is new each time. See `weave.wgsl`.
struct Woven {
    fresh: wgpu::TextureView,
    /// The last one and this one, in turns.
    sheets: [wgpu::TextureView; 2],
    /// How often it was painted since there was something else to see.
    times: u32,
}

impl Woven {
    fn new(gpu: &Gpu, (width, height): (u32, u32)) -> Self {
        let fresh = gpu.sheet((width.div_ceil(2), height.div_ceil(2)), LIGHT);
        Self { fresh, sheets: [gpu.sheet((width, height), LIGHT), gpu.sheet((width, height), LIGHT)], times: 0 }
    }

    /// How much a dot takes on when it is its turn, and when it is not, from 0 to 1. While everything moves, `least` keeps
    /// what is old from staying for long. When nothing does, every dot becomes the average of all that it ever was.
    fn weigh(&mut self, change: f32, least: f32) -> [f32; 2] {
        if change >= 1. {
            self.times = 0;
        }
        let rounds = (self.times / 4) as f32;
        let others = if self.times == 0 { 1. } else { change };
        self.times += 1;
        [(1. / (rounds + 1.)).max(least).max(change), others]
    }
}

/// What `view.wgsl` calls `View`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct View {
    pub size: [f32; 2],
    pub horizon: f32,
    pub dot: f32,
    pub life: f32,
    pub turn: f32,
    pub eye: f32,
    pub night: f32,
    pub sun: [f32; 4],
    pub moon: [f32; 4],
    pub clouds: [f32; 4],
    pub drift: [f32; 4],
    pub falls: [f32; 4],
    pub flash: [f32; 4],
    pub glass: [f32; 4],
    pub round: f32,
    pub shade: f32,
    pub words: [f32; 2],
    pub aurora: [f32; 4],
    pub weave: [[f32; 2]; 2],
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
        let (air, clouds, aurora, weave, behind, stars, frost, finish) = thread::scope(|scope| {
            let air = scope.spawn(|| {
                let module = shader!("air.wgsl");
                (painter(&module, "air"), painter(&module, "on_clouds"))
            });
            let clouds = scope.spawn(|| painter(&shader!("clouds.wgsl"), "clouds"));
            let aurora = scope.spawn(|| painter(&shader!("aurora.wgsl"), "aurora"));
            let weave = scope.spawn(|| {
                let module = shader!("weave.wgsl");
                [painter(&module, "weave_clouds"), painter(&module, "weave_aurora")]
            });
            let behind = scope.spawn(|| painter(&shader!("behind.wgsl"), "behind"));
            let stars =
                scope.spawn(|| gpu.painter(&shader!("stars.wgsl"), ["star", "speck"], LIGHT, Some(hub_earth::STARS)));
            let frost = scope.spawn(|| painter(&shader!("frost.wgsl"), "frost"));
            let finish = scope.spawn(|| {
                let module = shader!("finish.wgsl");
                let paint = |pixel, format| gpu.painter(&module, ["seen", pixel], format, None);
                (paint("small", LIGHT), paint("finish", COLOUR))
            });
            (
                air.join(),
                clouds.join(),
                aurora.join(),
                weave.join(),
                behind.join(),
                stars.join(),
                frost.join(),
                finish.join(),
            )
        });
        const BROKEN: &str = "a shader of the sky does not work";
        let (air, on_clouds) = air.ok().context(BROKEN)?;
        let (small, finish) = finish.ok().context(BROKEN)?;
        let block = gpu.volume(&gpu.shader(include_str!("noise.wgsl")), "fill", FINE);
        let sky = Self {
            air,
            on_clouds,
            clouds: clouds.ok().context(BROKEN)?,
            aurora: aurora.ok().context(BROKEN)?,
            weave: weave.ok().context(BROKEN)?,
            behind: behind.ok().context(BROKEN)?,
            stars: stars.ok().context(BROKEN)?,
            small,
            frost: frost.ok().context(BROKEN)?,
            finish,
            block,
            around: gpu.sampler(true),
            edge: gpu.edge(),
            airs: gpu.sheet(AIR, LIGHT),
            lights: gpu.sheet((2, 1), LIGHT),
            lit: None,
            canvas: None,
            gpu,
        };
        sky.gpu.finish()?;
        Ok(sky)
    }
}

/// Lets a shader look at a sheet.
fn seen(sheet: &wgpu::TextureView) -> wgpu::BindingResource<'_> {
    wgpu::BindingResource::TextureView(sheet)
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
            let less = |many: u32| (shot.size.0.div_ceil(many), shot.size.1.div_ceil(many));
            Canvas {
                // Clouds have no sharp edges, so a quarter of the pixels is enough.
                clouds: Woven::new(gpu, less(2)),
                aurora: Woven::new(gpu, less(2)),
                behind: gpu.sheet(shot.size, LIGHT),
                frost: [gpu.sheet(less(8), LIGHT), gpu.sheet(less(8), LIGHT)],
                size: shot.size,
                turn: 0,
                last: None,
            }
        });
        let change = canvas.last.map_or(1., |last| shot.differs_from(&last));
        let is_still = canvas.last.is_some_and(|last| shot.is_as_still_as(&last));
        let least = |much| if is_still { 0. } else { much };
        let has_aurora = shot.aurora() > 0.;
        // It may have been long ago that there were any.
        let new_aurora = if canvas.last.is_some_and(|last| last.aurora() > 0.) { change } else { 1. };
        let (view, sky) = shot.view();
        let uniform = |view: View| gpu.uniform(bytemuck::bytes_of(&view));
        let (around, edge) = (wgpu::BindingResource::Sampler(&self.around), wgpu::BindingResource::Sampler(&self.edge));

        let whole = uniform(view);
        let whole = whole.as_entire_binding();
        let only_view = std::slice::from_ref(&whole);
        let [x, _, height, _] = view.sun;
        let lit = [x, height, view.eye.ln()];
        // The sun takes so long to get anywhere that this is hardly ever new.
        if self.lit.is_none_or(|before| before.iter().zip(lit).any(|(a, b)| (a - b).abs() > 0.0005)) {
            gpu.prepare(&[(&self.airs, &[(&self.air, only_view)]), (&self.lights, &[(&self.on_clouds, only_view)])]);
            self.lit = Some(lit);
        }

        for round in 0..shot.rounds.max(1) {
            let of = |change: f32| if round == 0 { change } else { 0. };
            let clouds = canvas.clouds.weigh(of(change), least(0.36));
            let aurora = if has_aurora { canvas.aurora.weigh(of(new_aurora), least(0.5)) } else { [0.; 2] };
            let turn = uniform(View { turn: canvas.turn as f32, weave: [clouds, aurora], ..view });
            canvas.turn = (canvas.turn + 1) % TURNS;
            let turn = turn.as_entire_binding();
            let looks =
                [turn.clone(), seen(&self.block), around.clone(), seen(&self.airs), seen(&self.lights), edge.clone()];
            let layers = [
                (true, &mut canvas.clouds, &self.clouds, &looks[..]),
                (has_aurora, &mut canvas.aurora, &self.aurora, &looks[..3]),
            ];
            for ((is_there, woven, painter, looks), weave) in layers.into_iter().zip(&self.weave) {
                if is_there {
                    let between = [turn.clone(), seen(&woven.fresh), seen(&woven.sheets[0]), edge.clone()];
                    let weave = (weave, &between[..]);
                    gpu.prepare(&[(&woven.fresh, &[(painter, looks)]), (&woven.sheets[1], &[weave])]);
                    woven.sheets.swap(0, 1);
                }
            }
        }

        let sky = gpu.uniform(bytemuck::bytes_of(&sky));
        let [clouds, _] = &canvas.clouds.sheets;
        let [small, frost] = &canvas.frost;
        let behind = [
            whole.clone(),
            seen(&self.airs),
            edge.clone(),
            seen(&self.block),
            around.clone(),
            seen(&canvas.aurora.sheets[0]),
        ];
        let stars = [whole.clone(), sky.as_entire_binding()];
        let scene = [whole.clone(), seen(&canvas.behind), seen(clouds), edge.clone()];
        let through = [whole.clone(), seen(small), edge.clone()];
        let [view, light, cover, side] = scene.clone();
        let finish = [view, light, cover, side, seen(&self.block), around, seen(frost)];

        let behind = [(&self.behind, &behind[..]), (&self.stars, &stars[..])];
        let (in_small, through) = ([(&self.small, &scene[..])], [(&self.frost, &through[..])]);
        let mut sheets: Vec<(&wgpu::TextureView, &[Step<'_>])> = vec![(&canvas.behind, &behind)];
        if shot.glass.right > shot.glass.left {
            sheets.extend([(small, &in_small[..]), (frost, &through[..])]);
        }
        gpu.paint(&sheets, onto, &[(&self.finish, &finish)]);
        canvas.last = Some(*shot);
        self.canvas = Some(canvas);
    }
}
