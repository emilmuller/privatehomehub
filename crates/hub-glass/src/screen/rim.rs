//! The round edge of a window, which bends the screen behind it.
//!
//! Windows has no effect that moves the parts of a picture by different lengths. It does draw things in three dimensions,
//! for other programs than ours, and those can have a picture on them that is live. So the edge is a flat mesh of
//! triangles, and each of its points shows the place where the light comes from that somebody sees there. Red, green and
//! blue have a mesh each, because glass doesn't bend them equally.

use std::cell::Cell;

use windows::{
    Foundation::MemoryBuffer,
    Graphics::{
        DirectX::{DirectXPixelFormat, DirectXPrimitiveTopology},
        Effects::IGraphicsEffectSource,
    },
    UI::Composition::{
        CompositionBitmapInterpolationMode, CompositionStretch, CompositionSurfaceBrush, CompositionVisualSurface,
        Compositor, ContainerVisual,
        Scenes::{
            SceneAttributeSemantic, SceneMesh, SceneMeshRendererComponent, SceneMetallicRoughnessMaterial, SceneNode,
            SceneSurfaceMaterialInput, SceneVisual, SceneWrappingMode,
        },
        SpriteVisual, Visual,
    },
    Win32::System::WinRT::IMemoryBufferByteAccess,
    core::{HSTRING, Interface, Result},
};
use windows_numerics::{Vector2, Vector3, Vector4};

use super::effects::{blur, factory, flood, given, mixed, vivid};
use crate::{Edge, INDEX, Mesh};

/// The colors, and how much more or less the glass slows each of them down.
const PARTS: [(&str, [f32; 4], f32); 3] =
    [("Red", [1., 0., 0., 1.], -0.5), ("Green", [0., 1., 0., 1.], 0.), ("Blue", [0., 0., 1., 1.], 0.5)];

/// How bright a picture has to shine by itself to look as it is. Windows shows it 3.36 times as bright otherwise, which
/// is measured, because it doesn't say so.
const AS_IT_IS: f32 = 1. / 3.36;

/// Only the red of the first picture, the green of the second and the blue of the third.
fn together() -> IGraphicsEffectSource {
    let only = |(name, color, _): (&str, [f32; 4], f32)| {
        mixed(&format!("Only{name}"), [1., 0., 0., 0.], given(name), flood(&format!("Color{name}"), color))
    };
    let sum = |name, a, b| mixed(name, [0., 1., 1., 0.], a, b);
    let [red, green, blue] = PARTS.map(only);
    sum("Three", sum("Two", red, green), blue)
}

/// The edge as one color sees it.
struct Part {
    mesh: SceneMesh,
    index: f32,
    scene: SceneVisual,
    around: ContainerVisual,
    picture: CompositionVisualSurface,
}

pub struct Rim {
    pub all: SpriteVisual,
    parts: Vec<Part>,
    /// The part of the screen that is behind the window.
    pub behind: CompositionVisualSurface,
    radius: f32,
    edge: Edge,
    size: Cell<Vector2>,
}

impl Rim {
    /// Lengths are in pixels.
    pub fn new(
        compositor: &Compositor,
        others: &Visual,
        radius: f32,
        edge: &Edge,
        soft: f32,
        vividly: f32,
    ) -> Result<Self> {
        let behind = compositor.CreateVisualSurface()?;
        behind.SetSourceVisual(others)?;
        let effect = blur("Blur", soft.max(0.1), vivid("Vivid", vividly, together()));
        let brush = factory(compositor, &effect)?.CreateBrush()?;
        let mut parts = Vec::new();
        for (name, _, spread) in PARTS {
            let part = Part::new(compositor, &behind, INDEX + spread * edge.apart)?;
            brush.SetSourceParameter(&HSTRING::from(name), &as_it_is(compositor, &part.picture)?)?;
            parts.push(part);
        }
        let all = compositor.CreateSpriteVisual()?;
        all.SetRelativeSizeAdjustment(Vector2 { X: 1., Y: 1. })?;
        all.SetBrush(&brush)?;
        Ok(Self { all, parts, behind, radius, edge: *edge, size: Cell::default() })
    }

    /// Fits it to a window of this size that is here on the picture of the screen.
    pub fn fit(&self, at: Vector2, size: Vector2) -> Result<()> {
        self.behind.SetSourceOffset(at)?;
        if self.size.replace(size) == size {
            return Ok(());
        }
        self.behind.SetSourceSize(size)?;
        self.parts.iter().try_for_each(|part| part.fit(size, self.radius, &self.edge))
    }
}

impl Part {
    fn new(compositor: &Compositor, behind: &CompositionVisualSurface, index: f32) -> Result<Self> {
        let shown = SceneSurfaceMaterialInput::Create(compositor)?;
        shown.SetSurface(behind)?;
        shown.SetBitmapInterpolationMode(CompositionBitmapInterpolationMode::Linear)?;
        shown.SetWrappingUMode(SceneWrappingMode::ClampToEdge)?;
        shown.SetWrappingVMode(SceneWrappingMode::ClampToEdge)?;
        // Black metal reflects nothing, so there is only what shines by itself.
        let material = SceneMetallicRoughnessMaterial::Create(compositor)?;
        material.SetBaseColorFactor(Vector4 { X: 0., Y: 0., Z: 0., W: 1. })?;
        material.SetMetallicFactor(1.)?;
        material.SetRoughnessFactor(1.)?;
        material.SetIsDoubleSided(true)?;
        material.SetEmissiveInput(&shown)?;
        material.SetEmissiveFactor(Vector3 { X: AS_IT_IS, Y: AS_IT_IS, Z: AS_IT_IS })?;

        let mesh = SceneMesh::Create(compositor)?;
        mesh.SetPrimitiveTopology(DirectXPrimitiveTopology::TriangleList)?;
        let part = SceneMeshRendererComponent::Create(compositor)?;
        part.SetMesh(&mesh)?;
        part.SetMaterial(&material)?;
        part.UVMappings()?.Insert(&HSTRING::from("EmissiveInput"), SceneAttributeSemantic::TexCoord0)?;
        let node = SceneNode::Create(compositor)?;
        node.Components()?.Append(&part)?;
        let scene = SceneVisual::Create(compositor)?;
        scene.SetRoot(&node)?;
        let around = compositor.CreateContainerVisual()?;
        around.Children()?.InsertAtTop(&scene)?;
        let picture = compositor.CreateVisualSurface()?;
        picture.SetSourceVisual(&around)?;
        Ok(Self { mesh, index, scene, around, picture })
    }

    fn fit(&self, size: Vector2, radius: f32, edge: &Edge) -> Result<()> {
        let Mesh { points, shows, triangles } = Mesh::of([size.X, size.Y], radius, edge, self.index);
        // Up is where numbers get larger here.
        let points: Vec<[f32; 3]> = points.into_iter().map(|[x, y]| [x, -y, 0.]).collect();
        let toward_us = vec![[0_f32, 0., 1.]; points.len()];
        let (three, two) = (DirectXPixelFormat::R32G32B32Float, DirectXPixelFormat::R32G32Float);
        let fill = |what, format, bytes: &[u8]| self.mesh.FillMeshAttribute(what, format, &memory(bytes)?);
        fill(SceneAttributeSemantic::Vertex, three, bytemuck::cast_slice(&points))?;
        fill(SceneAttributeSemantic::Normal, three, bytemuck::cast_slice(&toward_us))?;
        fill(SceneAttributeSemantic::TexCoord0, two, bytemuck::cast_slice(&shows))?;
        fill(SceneAttributeSemantic::Index, DirectXPixelFormat::R16UInt, bytemuck::cast_slice(&triangles))?;
        self.scene.SetSize(size)?;
        self.around.SetSize(size)?;
        self.picture.SetSourceSize(size)
    }
}

fn memory(bytes: &[u8]) -> Result<MemoryBuffer> {
    let memory = MemoryBuffer::Create(bytes.len() as u32)?;
    let access: IMemoryBufferByteAccess = memory.CreateReference()?.cast()?;
    let (mut to, mut size) = (std::ptr::null_mut(), 0);
    // SAFETY: the buffer is as long as it was asked for, nobody else has it yet, and it lives until this ends.
    unsafe {
        access.GetBuffer(&mut to, &mut size)?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len().min(size as usize));
    }
    Ok(memory)
}

/// A picture that begins in the upper left corner and is as large as it is.
pub fn as_it_is(compositor: &Compositor, picture: &CompositionVisualSurface) -> Result<CompositionSurfaceBrush> {
    let brush = compositor.CreateSurfaceBrushWithSurface(picture)?;
    brush.SetStretch(CompositionStretch::None)?;
    brush.SetHorizontalAlignmentRatio(0.)?;
    brush.SetVerticalAlignmentRatio(0.)?;
    Ok(brush)
}
