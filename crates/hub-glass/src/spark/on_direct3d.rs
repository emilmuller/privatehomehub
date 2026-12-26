//! Draws the icon with Direct3D 11, which gpui draws with on Windows.
#![allow(unsafe_code)]

use anyhow::{Context as _, Result};
use windows::Win32::Graphics::{Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP, Direct3D11::*};

use super::Drawn;

/// Where `spark.hlsl` has its numbers. gpui has its own in the places before this.
const SPARK: u32 = 4;

/// Draws the icons of one window. Costs nothing until there is one.
#[derive(Default)]
pub struct Painter {
    tools: Option<Tools>,
}

struct Tools {
    device: ID3D11Device,
    corner: ID3D11VertexShader,
    light: ID3D11PixelShader,
    /// Covers what is behind by as much as there is of the icon. Its colours are multiplied with that already.
    over: ID3D11BlendState,
    /// It stays behind whatever has a greater depth, and leaves the depth as it is.
    behind: ID3D11DepthStencilState,
    spark: ID3D11Buffer,
}

impl Painter {
    /// Draws these icons onto the render target that is set now, behind whatever has a greater depth there.
    ///
    /// The render target, the viewport and the rasterizer stay as they are. Everything else has to be set again.
    pub fn paint(
        &mut self,
        context: &ID3D11DeviceContext,
        size: (f32, f32),
        sparks: impl IntoIterator<Item = Drawn>,
    ) -> Result<()> {
        let mut sparks = sparks.into_iter().filter(Drawn::is_seen).map(|spark| spark.within(size)).peekable();
        if sparks.peek().is_none() {
            return Ok(());
        }
        // SAFETY: everything that is handed to Direct3D here lives until the call is over, the context keeps what is set on
        // it, and the buffer is as large as an icon and mapped until that is written.
        unsafe {
            let device = context.GetDevice()?;
            let tools = match &mut self.tools {
                Some(tools) if tools.device == device => tools,
                tools => tools.insert(Tools::new(device)?),
            };
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            context.IASetInputLayout(None);
            context.OMSetBlendState(&tools.over, None, u32::MAX);
            context.OMSetDepthStencilState(&tools.behind, 0);
            context.VSSetShader(&tools.corner, None);
            context.PSSetShader(&tools.light, None);
            let numbers = [Some(tools.spark.clone())];
            context.VSSetConstantBuffers(SPARK, Some(&numbers));
            context.PSSetConstantBuffers(SPARK, Some(&numbers));
            for spark in sparks {
                let mut written = D3D11_MAPPED_SUBRESOURCE::default();
                context.Map(&tools.spark, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut written))?;
                written.pData.cast::<Drawn>().write_unaligned(spark);
                context.Unmap(&tools.spark, 0);
                context.Draw(4, 0);
            }
            Ok(())
        }
    }
}

impl Tools {
    unsafe fn new(device: ID3D11Device) -> Result<Self> {
        // SAFETY: Direct3D reads the descriptions and the code of the shaders during the calls only.
        unsafe {
            let mut corner = None;
            let code = include_bytes!(concat!(env!("OUT_DIR"), "/spark_corner.cso"));
            device.CreateVertexShader(code, None, Some(&mut corner))?;
            let mut light = None;
            let code = include_bytes!(concat!(env!("OUT_DIR"), "/spark_light.cso"));
            device.CreatePixelShader(code, None, Some(&mut light))?;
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
            let mut over = None;
            device.CreateBlendState(&blend, Some(&mut over))?;
            let no_stencil = D3D11_DEPTH_STENCILOP_DESC {
                StencilFailOp: D3D11_STENCIL_OP_KEEP,
                StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
                StencilPassOp: D3D11_STENCIL_OP_KEEP,
                StencilFunc: D3D11_COMPARISON_ALWAYS,
            };
            let depth = D3D11_DEPTH_STENCIL_DESC {
                DepthEnable: true.into(),
                DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
                DepthFunc: D3D11_COMPARISON_GREATER,
                FrontFace: no_stencil,
                BackFace: no_stencil,
                ..Default::default()
            };
            let mut behind = None;
            device.CreateDepthStencilState(&depth, Some(&mut behind))?;
            let buffer = D3D11_BUFFER_DESC {
                ByteWidth: size_of::<Drawn>() as u32,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                ..Default::default()
            };
            let mut spark = None;
            device.CreateBuffer(&buffer, None, Some(&mut spark))?;
            Ok(Self {
                corner: corner.context("no shader")?,
                light: light.context("no shader")?,
                over: over.context("no blend state")?,
                behind: behind.context("no depth state")?,
                spark: spark.context("no buffer")?,
                device,
            })
        }
    }
}
