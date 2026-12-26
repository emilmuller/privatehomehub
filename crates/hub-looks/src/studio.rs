use std::{mem::swap, path::PathBuf, time::Duration};

use anyhow::{Context, Result};
use bytemuck::{Pod, Zeroable};
use hub_extras::Extra;

use crate::{
    Behind, Look, Scene,
    glance::Glance,
    gpu::{FINE, Gpu, Painter},
    people::{self, People},
    seen::Light,
};

/// How tall the pictures are that only hold colours without edges. What is blurred anyway does not get better by
/// blurring more of it.
const BLURRED: u32 = 270;
const COLOURS: u32 = 135;
/// The size of a painted background.
const SCENE: (u32, u32) = (768, 432);
/// Those could move, but what is behind somebody should not draw the eye. So they show this moment, in seconds.
const MOMENT: f32 = 3.6;
/// With less than this, nobody can tell whether the noise is gone.
const LITTLE: f32 = 0.004;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Settling {
    size: [u32; 2],
    kept: f32,
    unused: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Blurring {
    radius: f32,
    count: f32,
    wide: f32,
    turned: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Dressing {
    behind: [f32; 4],
    kind: u32,
    light: f32,
    light_behind: f32,
    grain: f32,
    lamp: [f32; 4],
    moment: f32,
    unused: [f32; 3],
}

/// Gives every picture of a camera the look that somebody chose, before anybody else gets to see it.
pub struct Studio {
    gpu: Gpu,
    people: People,
    seeing: wgpu::ComputePipeline,
    glance: Glance,
    settle: Painter,
    edge: Painter,
    even: Painter,
    split: Painter,
    spread: Painter,
    far: Painter,
    blur: Painter,
    calm: Painter,
    dress: Painter,
    between: wgpu::Sampler,
    canvases: Option<Canvases>,
    /// When the last picture was taken.
    last: Option<Duration>,
    /// The picture that somebody chose for behind them.
    own: Option<(PathBuf, wgpu::Texture)>,
    /// The painted background that is on.
    scene: Option<(Scene, wgpu::TextureView)>,
    /// The best light for what was seen last, and the light right now.
    light: [Light; 2],
}

struct Canvases {
    size: (u32, u32),
    found: wgpu::Texture,
    found_before: wgpu::Texture,
    edge: [wgpu::TextureView; 2],
    people: [wgpu::TextureView; 2],
    room: [wgpu::TextureView; 2],
    blurred: [wgpu::TextureView; 2],
    calm: wgpu::TextureView,
}

impl Canvases {
    fn new(gpu: &Gpu, size: (u32, u32), found: (u32, u32)) -> Self {
        let canvas = |size| gpu.canvas(size, FINE).create_view(&Default::default());
        let as_tall_as = |height: u32| (height * size.0 / size.1.max(1), height);
        let two = |size| [canvas(size), canvas(size)];
        Self {
            size,
            found: gpu.canvas(found, FINE),
            found_before: gpu.canvas(found, FINE),
            edge: two(found),
            people: two(as_tall_as(COLOURS)),
            room: two(as_tall_as(COLOURS)),
            blurred: two(as_tall_as(BLURRED)),
            calm: canvas(as_tall_as(BLURRED)),
        }
    }
}

impl Studio {
    /// What has to be on this computer before a studio can open.
    pub fn extra(gpu: &Gpu) -> Extra {
        people::extra(gpu)
    }

    /// Gets everything ready, which takes a moment. `format` is that of the pictures it makes.
    pub fn open(gpu: Gpu, format: wgpu::TextureFormat) -> Result<Self> {
        let light = |shader: &str| format!("{}\n{shader}", include_str!("shaders/light.wgsl"));
        let painter = |shader: &str| gpu.painter(shader, &[FINE]);
        Ok(Self {
            people: People::new(&gpu)?,
            seeing: gpu.counter(include_str!("shaders/look.wgsl")),
            glance: Glance::new(&gpu),
            settle: painter(include_str!("shaders/settle.wgsl")),
            edge: painter(include_str!("shaders/edge.wgsl")),
            even: painter(include_str!("shaders/even.wgsl")),
            split: gpu.painter(include_str!("shaders/split.wgsl"), &[FINE; 2]),
            spread: gpu.painter(include_str!("shaders/spread.wgsl"), &[FINE; 2]),
            far: painter(&light(include_str!("shaders/far.wgsl"))),
            blur: painter(include_str!("shaders/blur.wgsl")),
            calm: painter(&light(include_str!("shaders/calm.wgsl"))),
            dress: gpu.painter(&light(include_str!("shaders/dress.wgsl")), &[format]),
            between: gpu.sampler(),
            canvases: None,
            last: None,
            own: None,
            scene: None,
            light: [Light::NONE; 2],
            gpu,
        })
    }

    pub fn gpu(&self) -> &Gpu {
        &self.gpu
    }

    /// Paints the picture that was taken at this moment onto another one. If this fails, the picture must not be sent.
    pub fn dress(&mut self, picture: &wgpu::Texture, onto: &wgpu::Texture, look: &Look, at: Duration) -> Result<()> {
        let size = (picture.width(), picture.height());
        if self.canvases.as_ref().is_none_or(|canvases| canvases.size != size) {
            self.canvases = Some(Canvases::new(&self.gpu, size, self.people.picture.size()));
            self.last = None;
        }
        self.bring(look)?;
        let passed = self.last.replace(at).map(|last| at.saturating_sub(last));
        // Whoever made the two may use them again in between, and wants them back as they were.
        let borrowed = [picture, onto];
        let view = |texture: &wgpu::Texture| texture.create_view(&Default::default());
        let (picture, onto) = (view(picture), view(onto));

        self.follow(look, passed.unwrap_or_default());
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        self.find(&mut encoder, &picture, passed);
        let canvases = self.canvases.as_ref().context("no canvases")?;
        let nothing = view(&canvases.found);
        let own = self.own.as_ref().map(|(_, texture)| (view(texture), (texture.width(), texture.height())));
        let (kind, behind, behind_part) = match (&look.behind, &own) {
            (Behind::Room, _) => (0, &nothing, [0.0, 0.0, 1.0, 1.0]),
            (Behind::Soft, _) => {
                self.blur(&mut encoder, &picture, 0.014);
                (1, &canvases.blurred[1], [0.0, 0.0, 1.0, 1.0])
            }
            (Behind::Blurred, _) => {
                self.blur(&mut encoder, &picture, 0.055);
                (1, &canvases.blurred[1], [0.0, 0.0, 1.0, 1.0])
            }
            (Behind::Scene(_), _) => {
                let (_, scene) = self.scene.as_ref().context("the background is not painted")?;
                (2, scene, middle(SCENE, size))
            }
            (Behind::Picture(_), Some((view, own))) => (2, view, middle(*own, size)),
            (Behind::Picture(_), None) => anyhow::bail!("the picture for behind is not there"),
        };
        let [_, light] = self.light;
        let dressing = self.gpu.uniform(&Dressing {
            behind: behind_part,
            kind,
            light: light.people,
            // Another place has its own light already.
            light_behind: if kind == 2 { 1.0 } else { light.room },
            grain: if light.grain > LITTLE { light.grain } else { 0.0 },
            lamp: light.lamp,
            moment: at.as_secs_f32().fract() * 61.0,
            unused: [0.0; 3],
        });
        let things = [
            dressing.as_entire_binding(),
            wgpu::BindingResource::Sampler(&self.between),
            wgpu::BindingResource::TextureView(&picture),
            wgpu::BindingResource::TextureView(&canvases.edge[1]),
            wgpu::BindingResource::TextureView(&canvases.people[0]),
            wgpu::BindingResource::TextureView(&canvases.room[0]),
            wgpu::BindingResource::TextureView(&canvases.calm),
            wgpu::BindingResource::TextureView(behind),
        ];
        self.dress.paint(&self.gpu, &mut encoder, &[&onto], &things);
        if look.light {
            self.glance.look(&self.gpu, &mut encoder, &canvases.found);
        }
        if cfg!(windows) {
            let state = wgpu::TextureUses::PRESENT;
            let back = borrowed.map(|texture| wgpu::TextureTransition { texture, selector: None, state });
            encoder.transition_resources(std::iter::empty(), back.into_iter());
        }
        self.gpu.queue.submit([encoder.finish()]);
        anyhow::ensure!(!self.gpu.is_lost(), "the graphics card began anew");
        Ok(())
    }

    /// Lets the light follow what was seen last.
    fn follow(&mut self, look: &Look, passed: Duration) {
        if let Some(seen) = self.glance.last(&self.gpu) {
            self.light[0] = seen.best_light();
        }
        let [best, now] = self.light;
        self.light[1] = now.towards(if look.light { best } else { Light::NONE }, passed);
    }

    /// Gets what somebody chose for behind them, once.
    fn bring(&mut self, look: &Look) -> Result<()> {
        match &look.behind {
            Behind::Picture(path) if self.own.as_ref().is_none_or(|(own, _)| own != path) => {
                let picture = image::open(path).with_context(|| format!("can't read {}", path.display()))?;
                let texture = self.gpu.take(&picture.to_rgba8(), wgpu::TextureFormat::Rgba8UnormSrgb);
                self.own = Some((path.clone(), texture));
            }
            Behind::Scene(wanted) if self.scene.as_ref().is_none_or(|(scene, _)| scene != wanted) => {
                let shader = format!("{}\n{}", include_str!("shaders/scenes/base.wgsl"), wanted.shader());
                let view = self.gpu.canvas(SCENE, FINE).create_view(&Default::default());
                let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
                let how = self.gpu.uniform(&[SCENE.0 as f32, SCENE.1 as f32, MOMENT, 0.0]);
                let painter = self.gpu.painter(&shader, &[FINE]);
                painter.paint(&self.gpu, &mut encoder, &[&view], &[how.as_entire_binding()]);
                self.gpu.queue.submit([encoder.finish()]);
                self.scene = Some((*wanted, view));
            }
            _ => {}
        }
        Ok(())
    }

    /// Finds people, and everything about them that does not depend on what is behind.
    fn find(&mut self, encoder: &mut wgpu::CommandEncoder, picture: &wgpu::TextureView, passed: Option<Duration>) {
        let Some(canvases) = &mut self.canvases else { return };
        swap(&mut canvases.found, &mut canvases.found_before);
        let found = canvases.found.create_view(&Default::default());
        let found_before = canvases.found_before.create_view(&Default::default());
        let gpu = &self.gpu;
        let texture = wgpu::BindingResource::TextureView;
        let between = || wgpu::BindingResource::Sampler(&self.between);
        let (width, height) = self.people.picture.size();

        let mut pass = encoder.begin_compute_pass(&Default::default());
        let sizes = gpu.uniform(&[width, height, 0, 0]);
        let things =
            [sizes.as_entire_binding(), texture(picture), between(), self.people.picture.buffer.as_entire_binding()];
        pass.set_pipeline(&self.seeing);
        pass.set_bind_group(0, &gpu.bind(&self.seeing.get_bind_group_layout(0), &things), &[]);
        pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
        self.people.find(&mut pass);
        drop(pass);

        // As much is kept over a second, whether there are 30 or 15 pictures in it.
        let kept = passed.map_or(0.0, |passed| 0.8_f32.powf(passed.as_secs_f32() * 30.0));
        let settling = gpu.uniform(&Settling { size: [width, height], kept, unused: 0.0 });
        let things = [
            settling.as_entire_binding(),
            self.people.picture.buffer.as_entire_binding(),
            self.people.share.buffer.as_entire_binding(),
            texture(&found_before),
        ];
        self.settle.paint(gpu, encoder, &[&found], &things);

        let [first, second] = &canvases.edge;
        self.edge.paint(gpu, encoder, &[first], &[texture(&found)]);
        self.even.paint(gpu, encoder, &[second], &[texture(first), between()]);

        let ([people, people_beside], [room, room_beside]) = (&canvases.people, &canvases.room);
        let things = [texture(picture), texture(&found), between()];
        self.split.paint(gpu, encoder, &[people, room], &things);
        for (direction, from, to) in [
            ([1.0, 0.0], [people, room], [people_beside, room_beside]),
            ([0.0, 1.0], [people_beside, room_beside], [people, room]),
        ] {
            let spreading = gpu.uniform(&[direction, [0.0; 2]]);
            let things = [spreading.as_entire_binding(), texture(from[0]), texture(from[1]), between()];
            self.spread.paint(gpu, encoder, &to, &things);
        }
        if self.light[1].grain > LITTLE {
            self.calm.paint(gpu, encoder, &[&canvases.calm], &[texture(picture), between()]);
        }
    }

    fn blur(&self, encoder: &mut wgpu::CommandEncoder, picture: &wgpu::TextureView, radius: f32) {
        let Some(canvases) = &self.canvases else { return };
        let found = canvases.found.create_view(&Default::default());
        let gpu = &self.gpu;
        let texture = wgpu::BindingResource::TextureView;
        let between = || wgpu::BindingResource::Sampler(&self.between);
        let [first, second] = &canvases.blurred;
        self.far.paint(gpu, encoder, &[first], &[texture(picture), texture(&found), between()]);
        for (from, to, blurring) in [
            (first, second, Blurring { radius, count: 48.0, wide: 12.0, turned: 0.0 }),
            (second, first, Blurring { radius: radius * 0.22, count: 16.0, wide: 0.0, turned: 1.0 }),
            (first, second, Blurring { radius: radius * 0.1, count: 8.0, wide: 0.0, turned: 2.0 }),
        ] {
            let blurring = gpu.uniform(&blurring);
            let things = [blurring.as_entire_binding(), texture(from), between()];
            self.blur.paint(gpu, encoder, &[to], &things);
        }
    }
}

/// The middle of a picture that has the shape of another one: its upper left corner and its size.
fn middle((width, height): (u32, u32), (like_width, like_height): (u32, u32)) -> [f32; 4] {
    let shape = (like_width as f32 / like_height as f32) / (width as f32 / height as f32);
    let (wide, tall) = if shape > 1.0 { (1.0, 1.0 / shape) } else { (shape, 1.0) };
    [(1.0 - wide) / 2.0, (1.0 - tall) / 2.0, wide, tall]
}
