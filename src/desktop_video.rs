//! Present the decoded NV12 planes directly at desktop resolution. No
//! readback, intermediate RGB frame, JPEG recompression or disk cache.
use crate::video::Decoder;
use anyhow::{Context, Result};
use std::path::Path;
use windows::{
    core::Interface,
    Win32::{
        Foundation::*,
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        UI::WindowsAndMessaging::GetClientRect,
    },
};

struct Target {
    window: HWND,
    size: (i32, i32),
    swap: IDXGISwapChain1,
    view: ID3D11RenderTargetView,
    viewport: D3D11_VIEWPORT,
}

pub struct Video {
    targets: Vec<Target>,
    pub decoder: Decoder,
    pub ctx: ID3D11DeviceContext,
    vertex: ID3D11VertexShader,
    sampler: ID3D11SamplerState,
    device: ID3D11Device,
}
impl Video {
    pub fn open(path: &Path) -> Result<Self> {
        unsafe {
            // Use the adapter that drives the desktop, also on hybrid laptops.
            let (mut device, mut ctx) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )?;
            let device = device.context("video device")?;
            let ctx = ctx.context("video context")?;
            let _ = ctx
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true);
            // Allow the next frame while the compositor finishes the prior
            // one. Mirrored displays share this device and submit in turn.
            device.cast::<IDXGIDevice1>()?.SetMaximumFrameLatency(2)?;
            let decoder = Decoder::open(&device, path, None)?;
            let mut vertex = None;
            device.CreateVertexShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/desktop.cso")),
                None,
                Some(&mut vertex),
            )?;
            let mut sampler = None;
            device.CreateSamplerState(
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
                    AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    ComparisonFunc: D3D11_COMPARISON_NEVER,
                    MaxAnisotropy: 1,
                    ..Default::default()
                },
                Some(&mut sampler),
            )?;
            Ok(Self {
                targets: vec![],
                decoder,
                ctx,
                device,
                vertex: vertex.context("desktop shader")?,
                sampler: sampler.context("desktop sampler")?,
            })
        }
    }
    fn target(&self, window: HWND, size: (i32, i32)) -> Result<Target> {
        unsafe {
            let factory: IDXGIFactory2 = self
                .device
                .cast::<IDXGIDevice>()?
                .GetAdapter()?
                .GetParent()?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: size.0 as u32,
                Height: size.1 as u32,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 1,
                SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            let swap = factory.CreateSwapChainForHwnd(&self.device, window, &desc, None, None)?;
            let _ = factory.MakeWindowAssociation(window, DXGI_MWA_NO_ALT_ENTER);
            let back: ID3D11Texture2D = swap.GetBuffer(0)?;
            let mut view = None;
            self.device
                .CreateRenderTargetView(&back, None, Some(&mut view))?;
            let (w, h) = self.decoder.size;
            let (dw, dh) = (size.0 as f32, size.1 as f32);
            let scale = (dw / w as f32).max(dh / h as f32);
            let (width, height) = (w as f32 * scale, h as f32 * scale);
            let viewport = D3D11_VIEWPORT {
                TopLeftX: (dw - width) * 0.5,
                TopLeftY: (dh - height) * 0.5,
                Width: width,
                Height: height,
                MaxDepth: 1.,
                ..Default::default()
            };
            Ok(Target {
                window,
                size,
                swap,
                view: view.context("desktop target")?,
                viewport,
            })
        }
    }
    pub fn discard_targets(&mut self) {
        self.targets.clear();
        unsafe {
            self.ctx.Flush();
        }
    }
    pub fn draw(&mut self, window: HWND) -> Result<()> {
        unsafe {
            let mut rect = RECT::default();
            GetClientRect(window, &mut rect)?;
            let size = (rect.right, rect.bottom);
            if size.0 <= 0 || size.1 <= 0 {
                return Ok(());
            }
            self.targets
                .retain(|t| t.window != window || t.size == size);
            let index = if let Some(index) = self.targets.iter().position(|t| t.window == window) {
                index
            } else {
                self.ctx.Flush();
                self.targets.push(self.target(window, size)?);
                self.targets.len() - 1
            };
            let target = &self.targets[index];
            let c = &self.ctx;
            let planes = &self.decoder.planes;
            c.OMSetRenderTargets(Some(&[Some(target.view.clone())]), None);
            c.RSSetViewports(Some(&[target.viewport]));
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            c.VSSetShader(&self.vertex, None);
            c.PSSetShader(&planes.shader, None);
            c.PSSetShaderResources(0, Some(&planes.views));
            c.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            c.Draw(4, 0);
            c.OMSetRenderTargets(None, None);
            c.PSSetShaderResources(0, Some(&[None, None]));
            target.swap.Present(0, DXGI_PRESENT(0)).ok()?;
        }
        Ok(())
    }
}
