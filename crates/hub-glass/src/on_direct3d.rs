//! Paints glass with Direct3D 11, which gpui draws with on Windows.
//!
//! All of it runs on the thread that draws the window, with a device that belongs to it.
#![allow(unsafe_code)]

use std::{
    slice::from_ref,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result};
use windows::Win32::{
    Foundation::RECT,
    Graphics::{
        Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
        Direct3D::D3D_SRV_DIMENSION_TEXTURE2D, Direct3D11::*, Dxgi::Common::*,
    },
};
use windows::core::Interface;

use crate::{
    blur::{HALVES, Part, Room},
    pane::{Pane, Step},
};

/// Light has more steps than the screen, so that a dark sky has no bands when it is blurred.
const LIGHT: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;

// Where `glass.hlsl` has its things. gpui has its own in the places before these.
const PANE: u32 = 4;
const STEP: u32 = 5;
const SHARP: u32 = 8;
const SOFT: u32 = 9;
const BEFORE: u32 = 10;
const SMOOTHLY: u32 = 4;

macro_rules! shader {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".cso"))
    };
}

/// Paints the glass of one window. Costs nothing until there is some.
#[derive(Default)]
pub struct Painter {
    tools: Option<Tools>,
    pictures: Option<Pictures>,
    /// When somebody last looked at the pictures.
    looked: Option<Instant>,
}

/// The pictures of a large window take some memory, so they go when nothing looked at them for so long.
const KEEPS: Duration = Duration::from_secs(5);

impl Painter {
    /// Paints these panes over what the window has drawn so far, onto the render target that is set now. They all look at
    /// the same, so panes that overlap need a call each. Glass stays behind whatever the depth test of now says is in
    /// front of it.
    ///
    /// The render target, the viewport, the depth test and the rasterizer are as before afterwards. Everything else has to
    /// be set again.
    pub fn paint(&mut self, context: &ID3D11DeviceContext, panes: &[Pane]) -> Result<()> {
        // SAFETY: everything that is handed to Direct3D here lives until the call is over, and the context keeps what is
        // set on it.
        unsafe {
            let mut onto = None;
            let mut depth = None;
            context.OMGetRenderTargets(Some(std::slice::from_mut(&mut onto)), Some(&mut depth));
            let onto = onto.context("nothing to paint glass on")?;
            let window: ID3D11Texture2D = onto.GetResource()?.cast()?;
            let mut looks = D3D11_TEXTURE2D_DESC::default();
            window.GetDesc(&mut looks);

            let room = Room::new((looks.Width, looks.Height));
            let parts = room.parts(panes);
            let device = context.GetDevice()?;
            let tools = match &mut self.tools {
                Some(tools) if tools.device == device => tools,
                tools => {
                    self.pictures = None;
                    tools.insert(Tools::new(device)?)
                }
            };
            let Some((of_window, halves)) = parts.split_first() else {
                if self.looked.is_some_and(|looked| looked.elapsed() > KEEPS) {
                    self.pictures = None;
                }
                return tools.paint(context, None, &room, panes);
            };
            self.looked = Some(Instant::now());
            let pictures = match &mut self.pictures {
                Some(pictures) if pictures.room == room && pictures.format == looks.Format => pictures,
                pictures => pictures.insert(Pictures::new(tools, room, looks.Format)?),
            };
            let before = Before::of(context);

            for part in of_window {
                let place = D3D11_BOX {
                    left: part.left,
                    top: part.top,
                    front: 0,
                    right: part.left + part.width,
                    bottom: part.top + part.height,
                    back: 1,
                };
                context.CopySubresourceRegion(
                    &pictures.sharp,
                    0,
                    part.left,
                    part.top,
                    0,
                    &window,
                    0,
                    Some(&raw const place),
                );
            }
            tools.halve(context, pictures, halves);

            context.OMSetRenderTargets(Some(&[Some(onto)]), depth.as_ref());
            before.restore(context);
            tools.paint(context, Some(pictures), &room, panes)
        }
    }
}

/// What has to be as before once the picture behind the glass is ready.
struct Before {
    viewports: Vec<D3D11_VIEWPORT>,
    scissors: Vec<RECT>,
    rasterizer: Option<ID3D11RasterizerState>,
    depth: Option<ID3D11DepthStencilState>,
}

impl Before {
    unsafe fn of(context: &ID3D11DeviceContext) -> Self {
        // SAFETY: the vectors are as long as Direct3D was told.
        unsafe {
            let mut count = 0;
            context.RSGetViewports(&mut count, None);
            let mut viewports = vec![D3D11_VIEWPORT::default(); count as usize];
            context.RSGetViewports(&mut count, Some(viewports.as_mut_ptr()));
            let mut count = 0;
            context.RSGetScissorRects(&mut count, None);
            let mut scissors = vec![RECT::default(); count as usize];
            context.RSGetScissorRects(&mut count, Some(scissors.as_mut_ptr()));
            let mut depth = None;
            context.OMGetDepthStencilState(Some(&mut depth), None);
            Self { viewports, scissors, rasterizer: context.RSGetState().ok(), depth }
        }
    }

    unsafe fn restore(&self, context: &ID3D11DeviceContext) {
        // SAFETY: Direct3D copies the slices and keeps the states.
        unsafe {
            context.RSSetViewports(Some(&self.viewports));
            context.RSSetScissorRects(Some(&self.scissors));
            context.RSSetState(self.rasterizer.as_ref());
            context.OMSetDepthStencilState(self.depth.as_ref(), 0);
        }
    }
}

/// What stays the same for windows of any size.
struct Tools {
    device: ID3D11Device,
    whole: ID3D11VertexShader,
    first_half: ID3D11PixelShader,
    next_half: ID3D11PixelShader,
    corner: ID3D11VertexShader,
    glass: ID3D11PixelShader,
    smoothly: ID3D11SamplerState,
    /// Covers what is behind by as much as there is of the glass. Its colours are multiplied with that already.
    over: ID3D11BlendState,
    only_in_part: ID3D11RasterizerState,
    pane: ID3D11Buffer,
}

impl Tools {
    unsafe fn new(device: ID3D11Device) -> Result<Self> {
        // SAFETY: Direct3D reads the descriptions and the code of the shaders during the calls only.
        unsafe {
            let vertex = |code: &[u8]| -> Result<ID3D11VertexShader> {
                let mut shader = None;
                device.CreateVertexShader(code, None, Some(&mut shader))?;
                shader.context("no shader")
            };
            let pixel = |code: &[u8]| -> Result<ID3D11PixelShader> {
                let mut shader = None;
                device.CreatePixelShader(code, None, Some(&mut shader))?;
                shader.context("no shader")
            };
            let mut smoothly = None;
            let sampler = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                MaxLOD: D3D11_FLOAT32_MAX,
                ..Default::default()
            };
            device.CreateSamplerState(&sampler, Some(&mut smoothly))?;
            let mut over = None;
            let mut blend = D3D11_BLEND_DESC::default();
            blend.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            device.CreateBlendState(&blend, Some(&mut over))?;
            let mut only_in_part = None;
            let rasterizer = D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_SOLID,
                CullMode: D3D11_CULL_NONE,
                ScissorEnable: true.into(),
                DepthClipEnable: true.into(),
                ..Default::default()
            };
            device.CreateRasterizerState(&rasterizer, Some(&mut only_in_part))?;
            let mut pane = None;
            let buffer = D3D11_BUFFER_DESC {
                ByteWidth: size_of::<Pane>() as u32,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                ..Default::default()
            };
            device.CreateBuffer(&buffer, None, Some(&mut pane))?;
            Ok(Self {
                whole: vertex(shader!("whole"))?,
                first_half: pixel(shader!("first_half"))?,
                next_half: pixel(shader!("next_half"))?,
                corner: vertex(shader!("glass_corner"))?,
                glass: pixel(shader!("glass"))?,
                smoothly: smoothly.context("no sampler")?,
                over: over.context("no blend state")?,
                only_in_part: only_in_part.context("no rasterizer state")?,
                pane: pane.context("no buffer")?,
                device,
            })
        }
    }

    /// Makes the picture half as large again and again, as far as these parts need it.
    unsafe fn halve(&self, context: &ID3D11DeviceContext, pictures: &Pictures, halves: &[Vec<Part>]) {
        // SAFETY: see `Painter::paint`.
        unsafe {
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.IASetInputLayout(None);
            context.OMSetBlendState(None, None, u32::MAX);
            context.OMSetDepthStencilState(None, 0);
            context.RSSetState(&self.only_in_part);
            context.VSSetShader(&self.whole, None);
            context.PSSetSamplers(SMOOTHLY, Some(&[Some(self.smoothly.clone())]));
            // Direct3D doesn't draw onto what it could also look at.
            context.PSSetShaderResources(SHARP, Some(&[None, None, None]));
            for (at, parts) in halves.iter().enumerate() {
                let Half { onto, step, size, .. } = &pictures.halves[at];
                let from = if at == 0 { &pictures.sharp_view } else { &pictures.halves[at - 1].view };
                context.PSSetShaderResources(BEFORE, Some(&[None]));
                context.OMSetRenderTargets(Some(&[Some(onto.clone())]), None);
                context.PSSetShaderResources(BEFORE, Some(&[Some(from.clone())]));
                context.PSSetConstantBuffers(STEP, Some(&[Some(step.clone())]));
                context.PSSetShader(if at == 0 { &self.first_half } else { &self.next_half }, None);
                let viewport =
                    D3D11_VIEWPORT { Width: size.0 as f32, Height: size.1 as f32, MaxDepth: 1., ..Default::default() };
                context.RSSetViewports(Some(from_ref(&viewport)));
                for part in parts {
                    let part = RECT {
                        left: part.left as i32,
                        top: part.top as i32,
                        right: (part.left + part.width) as i32,
                        bottom: (part.top + part.height) as i32,
                    };
                    context.RSSetScissorRects(Some(from_ref(&part)));
                    context.Draw(3, 0);
                }
            }
            context.PSSetShaderResources(BEFORE, Some(&[None]));
        }
    }

    unsafe fn paint(
        &self,
        context: &ID3D11DeviceContext,
        pictures: Option<&Pictures>,
        room: &Room,
        panes: &[Pane],
    ) -> Result<()> {
        // SAFETY: the buffer is as large as a pane, and mapped until it is written.
        unsafe {
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            context.IASetInputLayout(None);
            context.OMSetBlendState(&self.over, None, u32::MAX);
            context.VSSetShader(&self.corner, None);
            context.PSSetShader(&self.glass, None);
            let pane = [Some(self.pane.clone())];
            context.VSSetConstantBuffers(PANE, Some(&pane));
            context.PSSetConstantBuffers(PANE, Some(&pane));
            context.PSSetSamplers(SMOOTHLY, Some(&[Some(self.smoothly.clone())]));
            const { assert!(SOFT == SHARP + 1) };
            let looks = [pictures.map(|it| it.sharp_view.clone()), pictures.map(|it| it.soft_view.clone())];
            context.PSSetShaderResources(SHARP, Some(&looks));
            for pane in panes {
                let mut written = D3D11_MAPPED_SUBRESOURCE::default();
                context.Map(&self.pane, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut written))?;
                written.pData.cast::<Pane>().write_unaligned(room.place(*pane));
                context.Unmap(&self.pane, 0);
                context.Draw(4, 0);
            }
            context.PSSetShaderResources(SHARP, Some(&[None, None]));
            Ok(())
        }
    }
}

/// What is behind the glass, for a window of one size.
struct Pictures {
    room: Room,
    format: DXGI_FORMAT,
    sharp: ID3D11Texture2D,
    sharp_view: ID3D11ShaderResourceView,
    /// All the halves, each one a mip level.
    soft_view: ID3D11ShaderResourceView,
    halves: Vec<Half>,
}

struct Half {
    size: (u32, u32),
    onto: ID3D11RenderTargetView,
    view: ID3D11ShaderResourceView,
    /// How to make it from the one before.
    step: ID3D11Buffer,
}

impl Pictures {
    unsafe fn new(tools: &Tools, room: Room, format: DXGI_FORMAT) -> Result<Self> {
        let device = &tools.device;
        // SAFETY: Direct3D reads the descriptions during the calls only, and the step is as large as its buffer.
        unsafe {
            let texture = |(width, height), levels, format, usage: D3D11_BIND_FLAG| -> Result<ID3D11Texture2D> {
                let description = D3D11_TEXTURE2D_DESC {
                    Width: width,
                    Height: height,
                    MipLevels: levels,
                    ArraySize: 1,
                    Format: format,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (usage.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                    ..Default::default()
                };
                let mut texture = None;
                device.CreateTexture2D(&description, None, Some(&mut texture))?;
                texture.context("no texture")
            };
            let view = |texture: &ID3D11Texture2D, format, first, levels| -> Result<ID3D11ShaderResourceView> {
                let description = D3D11_SHADER_RESOURCE_VIEW_DESC {
                    Format: format,
                    ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: first, MipLevels: levels },
                    },
                };
                let mut view = None;
                device.CreateShaderResourceView(texture, Some(&description), Some(&mut view))?;
                view.context("no view")
            };
            let half = (room.whole.0 / 2, room.whole.1 / 2);
            let sharp = texture(room.window, 1, format, D3D11_BIND_FLAG(0))?;
            let soft = texture(half, HALVES as u32, LIGHT, D3D11_BIND_RENDER_TARGET)?;
            let halves = (0..HALVES)
                .map(|at| {
                    let level = at as u32;
                    let onto = D3D11_RENDER_TARGET_VIEW_DESC {
                        Format: LIGHT,
                        ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
                        Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_RTV { MipSlice: level } },
                    };
                    let mut target = None;
                    device.CreateRenderTargetView(&soft, Some(&onto), Some(&mut target))?;
                    let how: Step = room.step(at + 1);
                    let buffer = D3D11_BUFFER_DESC {
                        ByteWidth: size_of::<Step>() as u32,
                        Usage: D3D11_USAGE_IMMUTABLE,
                        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                        ..Default::default()
                    };
                    let filled = D3D11_SUBRESOURCE_DATA { pSysMem: (&raw const how).cast(), ..Default::default() };
                    let mut step = None;
                    device.CreateBuffer(&buffer, Some(&filled), Some(&mut step))?;
                    Ok(Half {
                        size: (half.0 >> at, half.1 >> at),
                        onto: target.context("no render target")?,
                        view: view(&soft, LIGHT, level, 1)?,
                        step: step.context("no buffer")?,
                    })
                })
                .collect::<Result<_>>()?;
            Ok(Self {
                room,
                format,
                sharp_view: view(&sharp, format, 0, 1)?,
                soft_view: view(&soft, LIGHT, 0, HALVES as u32)?,
                sharp,
                halves,
            })
        }
    }
}
