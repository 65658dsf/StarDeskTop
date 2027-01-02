//! The windows share one D3D11 device, one D2D context and a bounded cache.
//! Only the presentation buffers are per-window.
use anyhow::{ensure, Context, Result};
use std::{
    collections::HashMap,
    path::Path,
    time::{Duration, Instant},
};
use windows::{
    core::{w, Interface, HSTRING},
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::*,
            Direct3D11::*,
            DirectWrite::*,
            Dxgi::{Common::*, *},
            Imaging::*,
        },
        System::Com::*,
        UI::{HiDpi::GetDpiForWindow, Shell::SHCreateMemStream, WindowsAndMessaging::*},
    },
};
use windows_numerics::{Matrix3x2, Vector2};

pub type Rect = [f32; 4];
pub const WHITE: u32 = 0xf8f9ff;
pub const DARK: u32 = 0x11172c;
pub const PINK: u32 = 0xff8ba5;
const FORMAT: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;

fn color(rgb: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((rgb >> 16) & 255) as f32 / 255.,
        g: ((rgb >> 8) & 255) as f32 / 255.,
        b: (rgb & 255) as f32 / 255.,
        a,
    }
}
fn rect([x, y, w, h]: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
fn rounded(r: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rect(r),
        radiusX: radius,
        radiusY: radius,
    }
}
fn affine(s: f32, x: f32, y: f32) -> Matrix3x2 {
    Matrix3x2 {
        M11: s,
        M22: s,
        M31: x,
        M32: y,
        ..Default::default()
    }
}

pub struct Screen {
    pub hwnd: HWND,
    pub drops: Option<crate::file_drop::Registration>,
    swap: IDXGISwapChain1,
    target: Option<(ID3D11RenderTargetView, ID2D1Bitmap1)>,
    pub width: f32,
    pub height: f32,
    pub dpi: f32,
    size: [u32; 2],
    pub presented_at: Option<Instant>,
    retry_at: Option<Instant>,
    failures: u8,
}
pub struct Snapshot(ID2D1Bitmap1);

impl Drop for Screen {
    fn drop(&mut self) {
        self.close_window();
    }
}
impl Screen {
    // Unlink all Explorer children before waiting on COM or GPU resources.
    pub fn close_window(&mut self) {
        self.drops.take();
        let hwnd = std::mem::take(&mut self.hwnd);
        if !hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
    pub fn new(g: &Gpu, hwnd: HWND) -> Result<Self> {
        Self::create(g, hwnd, DXGI_SWAP_EFFECT_DISCARD)
    }
    pub fn manager(g: &Gpu, hwnd: HWND) -> Result<Self> {
        // Only the manager samples its last presented frame on a tab change.
        Self::create(g, hwnd, DXGI_SWAP_EFFECT_SEQUENTIAL)
    }
    fn create(g: &Gpu, hwnd: HWND, effect: DXGI_SWAP_EFFECT) -> Result<Self> {
        unsafe {
            let factory: IDXGIFactory2 =
                g.device.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
            let child = GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_CHILD.0 != 0;
            let mut r = RECT::default();
            GetClientRect(hwnd, &mut r)?;
            let k = if child {
                (1600. / r.right as f32)
                    .min(1000. / r.bottom as f32)
                    .min(1.)
            } else {
                1.
            };
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: (r.right as f32 * k) as u32,
                Height: (r.bottom as f32 * k) as u32,
                Format: FORMAT,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 1,
                SwapEffect: effect,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            let swap = factory.CreateSwapChainForHwnd(&g.device, hwnd, &desc, None, None)?;
            let _ = factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);
            let mut s = Self {
                hwnd,
                drops: None,
                swap,
                target: None,
                width: 0.,
                height: 0.,
                dpi: 96.,
                size: [desc.Width, desc.Height],
                presented_at: None,
                retry_at: None,
                failures: 0,
            };
            s.resize(g)?;
            Ok(s)
        }
    }
    fn resize(&mut self, g: &Gpu) -> Result<bool> {
        unsafe {
            let mut r = RECT::default();
            GetClientRect(self.hwnd, &mut r)?;
            if r.right <= 0 || r.bottom <= 0 {
                return Ok(false);
            }
            let child = GetWindowLongW(self.hwnd, GWL_STYLE) as u32 & WS_CHILD.0 != 0;
            let k = if child {
                (1600. / r.right as f32)
                    .min(1000. / r.bottom as f32)
                    .min(1.)
            } else {
                1.
            };
            let size = [(r.right as f32 * k) as u32, (r.bottom as f32 * k) as u32];
            self.dpi = GetDpiForWindow(self.hwnd).max(96) as f32;
            self.width = r.right as f32 * 96. / self.dpi;
            self.height = r.bottom as f32 * 96. / self.dpi;
            if size == self.size && self.target.is_some() {
                return Ok(true);
            }
            g.dc.SetTarget(None);
            g.ctx.OMSetRenderTargets(None, None);
            self.target = None;
            if self.size != size {
                self.swap
                    .ResizeBuffers(0, size[0], size[1], FORMAT, DXGI_SWAP_CHAIN_FLAG(0))?;
                self.size = size;
            }
            let surface: IDXGISurface = self.swap.GetBuffer(0)?;
            let tex: ID3D11Texture2D = surface.cast()?;
            let mut view = None;
            g.device
                .CreateRenderTargetView(&tex, None, Some(&mut view))?;
            let properties = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: FORMAT,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: self.dpi,
                dpiY: self.dpi,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let bitmap =
                g.dc.CreateBitmapFromDxgiSurface(&surface, Some(&properties))?;
            self.target = Some((view.context("swap chain")?, bitmap));
            Ok(true)
        }
    }
    pub fn awaiting_first_frame(&self) -> bool {
        self.presented_at.is_none() && self.retry_at.is_none()
    }
    pub fn wake(&mut self) {
        self.retry_at = None;
    }
    pub fn snapshot(&self, g: &Gpu) -> Result<Snapshot> {
        let source = &self.target.as_ref().context("窗口尚未绘制")?.1;
        unsafe {
            let bitmap = g.dc.CreateBitmap(
                source.GetPixelSize(),
                None,
                0,
                &D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: source.GetPixelFormat(),
                    dpiX: self.dpi,
                    dpiY: self.dpi,
                    ..Default::default()
                },
            )?;
            bitmap.CopyFromBitmap(None, source, None)?;
            Ok(Snapshot(bitmap))
        }
    }
    pub fn retry_delay(&self) -> Option<u32> {
        self.retry_at.map(|due| {
            due.saturating_duration_since(Instant::now())
                .as_nanos()
                .div_ceil(1_000_000) as u32
        })
    }
    /// An occluded swap chain reports a successful HRESULT, but no frame
    /// was displayed. Keep the redraw pending and avoid spinning while hidden.
    pub fn frame(
        &mut self,
        g: &mut Gpu,
        optional: bool,
        draw: impl FnOnce(&mut Gpu, &Self) -> Result<()>,
    ) -> Result<bool> {
        if self.retry_delay().is_some_and(|delay| delay > 0) {
            return Ok(false);
        }
        let mut busy = false;
        let result = self.resize(g).and_then(|ready| {
            if !ready {
                return Ok(false);
            }
            #[cfg(test)]
            let before = Instant::now();
            draw(g, self)?;
            #[cfg(test)]
            let after = Instant::now();
            let flags = if optional {
                DXGI_PRESENT_DO_NOT_WAIT
            } else {
                DXGI_PRESENT(0)
            };
            let mut status = unsafe { self.swap.Present(0, flags) };
            if flags == DXGI_PRESENT_DO_NOT_WAIT && status == DXGI_ERROR_INVALID_CALL {
                status = unsafe { self.swap.Present(0, DXGI_PRESENT(0)) };
            }
            #[cfg(test)]
            crate::desktop_test::preview_perf::note(
                self.hwnd,
                after.duration_since(before),
                after.elapsed(),
                status == DXGI_STATUS_OCCLUDED
                    || (status.is_err() && status != DXGI_ERROR_WAS_STILL_DRAWING),
                status == DXGI_ERROR_WAS_STILL_DRAWING,
            );
            if status == DXGI_ERROR_WAS_STILL_DRAWING {
                busy = true;
                return Ok(false);
            }
            status.ok()?;
            Ok(status != DXGI_STATUS_OCCLUDED)
        });
        match result {
            Ok(true) => {
                self.presented_at = Some(Instant::now());
                self.failures = 0;
                self.retry_at = None;
                return Ok(true);
            }
            Ok(false) if busy => return Ok(false),
            Ok(false) => {}
            Err(e) => {
                // A failed ResizeBuffers or EndDraw can leave the target
                // detached even when the client size hasn't changed.
                if self.failures >= 2 {
                    return Err(e);
                }
                self.failures += 1;
                self.target = None;
            }
        }
        self.retry_at = Some(Instant::now() + Duration::from_millis(100));
        Ok(false)
    }
    pub fn texture(&self) -> Result<ID3D11Texture2D> {
        ensure!(self.target.is_some(), "窗口正在重新绘制，请稍后再试");
        Ok(unsafe { self.swap.GetBuffer(0)? })
    }
}

pub struct Texture {
    pub tex: ID3D11Texture2D,
    pub srv: ID3D11ShaderResourceView,
    target: ID3D11RenderTargetView,
    pub w: u32,
    pub h: u32,
    pub tone: [f32; 4],
}
impl Texture {
    // BC1 is sampled by D3D directly; avoid a full 4K BGRA copy in system RAM.
    pub fn from_scene(g: &Gpu, image: &crate::scene::Blocks) -> Result<Self> {
        let (w, h) = (image.stored_width, image.stored_height);
        ensure!(
            w.is_multiple_of(4)
                && h.is_multiple_of(4)
                && w > 0
                && h > 0
                && u64::from(w) * u64::from(h) / 2 == image.bytes.len() as u64
        );
        let k = (2560. / image.width as f32)
            .min(1440. / image.height as f32)
            .min(1.);
        let mut result = Self::new(
            g,
            (image.width as f32 * k).round().max(1.) as u32,
            (image.height as f32 * k).round().max(1.) as u32,
        )?;
        unsafe {
            let mut tex = None;
            g.device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: w,
                    Height: h,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_BC1_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    Usage: D3D11_USAGE_IMMUTABLE,
                    ..Default::default()
                },
                Some(&D3D11_SUBRESOURCE_DATA {
                    pSysMem: image.bytes.as_ptr().cast(),
                    SysMemPitch: w * 2,
                    SysMemSlicePitch: 0,
                }),
                Some(&mut tex),
            )?;
            let mut view = None;
            g.device.CreateShaderResourceView(
                &tex.context("无法创建场景图像")?,
                None,
                Some(&mut view),
            )?;
            let mut ps = None;
            g.device.CreatePixelShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/picture.cso")),
                None,
                Some(&mut ps),
            )?;
            g.blit(
                &result,
                &ps.context("无法创建场景预览着色器")?,
                &[view, None],
                [
                    image.width as f32 / w as f32,
                    image.height as f32 / h as f32,
                ],
            )?;
        }
        result.tone = g
            .readback(
                &result.tex,
                result.w.max(result.h).ilog2().saturating_sub(4),
            )?
            .tone();
        Ok(result)
    }
    pub fn new(g: &Gpu, w: u32, h: u32) -> Result<Self> {
        unsafe {
            let tex = g.texture(w, h, true)?;
            let mut srv = None;
            g.device
                .CreateShaderResourceView(&tex, None, Some(&mut srv))?;
            let mut target = None;
            g.device
                .CreateRenderTargetView(&tex, None, Some(&mut target))?;
            Ok(Self {
                tex,
                target: target.context("无法创建壁纸渲染目标")?,
                srv: srv.context("无法创建壁纸纹理")?,
                w,
                h,
                tone: [0.35, 0.41, 0.62, 0.],
            })
        }
    }
    pub fn upload(&mut self, g: &Gpu, p: &Pixels) {
        unsafe {
            g.ctx
                .UpdateSubresource(&self.tex, 0, None, p.bytes.as_ptr().cast(), p.w * 4, 0);
            g.ctx.GenerateMips(&self.srv);
        }
        self.tone = p.tone();
    }
}
pub struct Pixels {
    pub w: u32,
    pub h: u32,
    pub bytes: Vec<u8>,
}
impl Pixels {
    pub fn tone(&self) -> [f32; 4] {
        let mut c = [0.; 4];
        let mut n = 0.;
        for p in self
            .bytes
            .as_chunks::<4>()
            .0
            .iter()
            .step_by((self.bytes.len() / 4096).max(1))
        {
            for k in 0..3 {
                c[k] += p[2 - k] as f32 / 255.;
            }
            n += 1.;
        }
        for k in &mut c[..3] {
            *k /= n;
        }
        c[3] = if c[0] * 0.21 + c[1] * 0.72 + c[2] * 0.07 > 0.72 {
            1.
        } else {
            0.
        };
        c
    }
}
pub fn decoder(wic: &IWICImagingFactory, path: &Path) -> Result<IWICBitmapDecoder> {
    Ok(unsafe {
        wic.CreateDecoderFromFilename(
            &HSTRING::from(path.as_os_str()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )?
    })
}
pub fn pixels(
    wic: &IWICImagingFactory,
    dec: &IWICBitmapDecoder,
    index: u32,
    max: u32,
) -> Result<Pixels> {
    let frame = unsafe { dec.GetFrame(index)? };
    frame_pixels(wic, &frame, max, 1.)
}
pub fn pixel_scale(w: u32, h: u32, max: u32) -> Result<f32> {
    ensure!(
        w > 0 && h > 0 && u64::from(w) * u64::from(h) <= 96_000_000,
        "图片尺寸超限"
    );
    // Match the engine's frame budget even for square and portrait images.
    Ok((max as f64 / w.max(h) as f64)
        .min((4_194_304.0 / (w as f64 * h as f64)).sqrt())
        .min(1.) as f32)
}
pub fn frame_pixels(
    wic: &IWICImagingFactory,
    frame: &IWICBitmapFrameDecode,
    max: u32,
    scale: f32,
) -> Result<Pixels> {
    unsafe {
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        let scale = pixel_scale(w, h, max)?.min(scale);
        let mut input: IWICBitmapSource = frame.cast()?;
        if scale < 1. {
            w = ((w as f32 * scale).round() as u32).max(1);
            h = ((h as f32 * scale).round() as u32).max(1);
            let scaler = wic.CreateBitmapScaler()?;
            scaler.Initialize(&input, w, h, WICBitmapInterpolationModeLinear)?;
            input = scaler.cast()?;
        }
        let source = WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &input)?;
        let mut bytes = vec![0; (w * h * 4) as usize];
        source.CopyPixels(std::ptr::null(), w * 4, &mut bytes)?;
        Ok(Pixels { w, h, bytes })
    }
}

type Label = (String, u16, u16, u16, u8, u8);
pub struct Backdrop {
    pub dim: f32,
    pub glass: bool,
    pub follow: bool,
}

pub struct Gpu {
    // Rust drops fields in declaration order. Release every cached layout,
    // document and brush while its drawing context and factory are still alive.
    labels: HashMap<Label, IDWriteTextLayout>,
    formats: HashMap<(u16, u8, u8), IDWriteTextFormat>,
    svgs: HashMap<(String, u32), ID2D1SvgDocument>,
    pub images: HashMap<String, (ID2D1Bitmap1, Instant)>,
    brush: ID2D1SolidColorBrush,
    bitmap_brush: ID2D1BitmapBrush1,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    constants: ID3D11Buffer,
    panel_blend: ID3D11BlendState,
    write: IDWriteFactory,
    pub wic: IWICImagingFactory,
    dc: ID2D1DeviceContext5,
    pub ctx: ID3D11DeviceContext,
    pub device: ID3D11Device,
    icons: HashMap<String, String>,
    pub fg: u32,
    pub font: u8,
    scene: [f32; 28],
}
impl Gpu {
    pub fn new() -> Result<Self> {
        unsafe {
            let (mut device, mut ctx) = (None, None);
            let adapter = CreateDXGIFactory2::<IDXGIFactory6>(DXGI_CREATE_FACTORY_FLAGS(0))
                .and_then(|f| {
                    f.EnumAdapterByGpuPreference::<IDXGIAdapter>(
                        0,
                        DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                    )
                })
                .ok();
            for (adapter, driver) in [
                (adapter.as_ref(), D3D_DRIVER_TYPE_UNKNOWN),
                (None, D3D_DRIVER_TYPE_HARDWARE),
                (None, D3D_DRIVER_TYPE_WARP),
            ] {
                if D3D11CreateDevice(
                    adapter,
                    driver,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                    Some(&[D3D_FEATURE_LEVEL_11_0]),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut ctx),
                )
                .is_ok()
                {
                    break;
                }
            }
            let device = device.context("Direct3D 11 初始化失败")?;
            let ctx = ctx.context("设备上下文创建失败")?;
            if let Ok(protect) = ctx.cast::<ID3D11Multithread>() {
                let _ = protect.SetMultithreadProtected(true);
            }
            let dx: IDXGIDevice = device.cast()?;
            // Leave room for the manager and one independent widget swap chain.
            dx.cast::<IDXGIDevice1>()?.SetMaximumFrameLatency(2)?;
            let d2d = D2D1CreateDevice(&dx, None)?;
            d2d.SetMaximumTextureMemory(10 * 1024 * 1024);
            let dc: ID2D1DeviceContext5 = d2d
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?
                .cast()?;
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = dc.CreateSolidColorBrush(&color(WHITE, 1.), None)?;
            let bitmap_brush = dc.CreateBitmapBrush(None, None, None)?;
            let write = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wic = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let (mut vs, mut ps, mut sampler, mut constants) = (None, None, None, None);
            device.CreateVertexShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/vertex.cso")),
                None,
                Some(&mut vs),
            )?;
            device.CreatePixelShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/glass.cso")),
                None,
                Some(&mut ps),
            )?;
            device.CreateSamplerState(
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                    AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    MaxLOD: f32::MAX,
                    ComparisonFunc: D3D11_COMPARISON_NEVER,
                    MaxAnisotropy: 1,
                    ..Default::default()
                },
                Some(&mut sampler),
            )?;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: 28 * 4,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut constants),
            )?;
            let mut blend = D3D11_BLEND_DESC::default();
            blend.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_SRC_ALPHA,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                // The wallpaper pass already filled an opaque window. Blend the glass
                // over it without punching holes in the DWM extended client area.
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut panel_blend = None;
            device.CreateBlendState(&blend, Some(&mut panel_blend))?;
            Ok(Self {
                panel_blend: panel_blend.unwrap(),
                device,
                ctx,
                dc,
                write,
                wic,
                brush,
                bitmap_brush,
                vs: vs.unwrap(),
                ps: ps.unwrap(),
                sampler: sampler.unwrap(),
                constants: constants.unwrap(),
                formats: HashMap::new(),
                labels: HashMap::new(),
                svgs: HashMap::new(),
                images: HashMap::new(),
                icons: serde_json::from_str(include_str!("../ui/icons.json"))?,
                fg: WHITE,
                font: 0,
                scene: [0.; 28],
            })
        }
    }
    pub fn texture(&self, w: u32, h: u32, mips: bool) -> Result<ID3D11Texture2D> {
        unsafe {
            let mut out = None;
            self.device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: w,
                    Height: h,
                    MipLevels: if mips { 0 } else { 1 },
                    ArraySize: 1,
                    Format: FORMAT,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
                    MiscFlags: if mips {
                        D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32
                    } else {
                        0
                    },
                    ..Default::default()
                },
                None,
                Some(&mut out),
            )?;
            out.context("纹理初始化失败")
        }
    }
    pub fn wallpaper(&mut self, s: &Screen, tex: &Texture, mouse: [f32; 2], style: Backdrop) {
        let Backdrop { dim, glass, follow } = style;
        unsafe {
            let (w, h) = (s.width, s.height);
            let ratio = (w / h) / (tex.w as f32 / tex.h as f32);
            let mut tone = if follow {
                tex.tone
            } else {
                [0.36, 0.4, 0.62, 0.]
            };
            if dim < 0. {
                tone[3] = 0.;
            }
            self.fg = if tone[3] > 0. { DARK } else { WHITE };
            self.scene = [
                w,
                h,
                ratio.min(1.),
                (1. / ratio).min(1.),
                0.,
                0.,
                w,
                h,
                0.,
                1.,
                dim.max(0.),
                glass as u8 as f32,
                mouse[0],
                mouse[1],
                (32. * (tex.w as f32 / w).min(tex.h as f32 / h)).log2(),
                (dim >= 0.) as u8 as f32,
                tone[0],
                tone[1],
                tone[2],
                tone[3],
                0.,
                0.,
                w,
                h,
                0.,
                0.,
                w,
                h,
            ];
            self.bind_scene(s, tex);
            self.ctx.OMSetBlendState(None, None, u32::MAX);
            self.panel([0., 0., w, h], 0., 1.);
            self.ctx.OMSetBlendState(&self.panel_blend, None, u32::MAX);
        }
    }
    fn bind_scene(&self, s: &Screen, tex: &Texture) {
        unsafe {
            let c = &self.ctx;
            c.OMSetRenderTargets(Some(&[Some(s.target.as_ref().unwrap().0.clone())]), None);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: s.size[0] as f32,
                Height: s.size[1] as f32,
                MaxDepth: 1.,
                ..Default::default()
            }]));
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            c.VSSetShader(&self.vs, None);
            c.PSSetShader(&self.ps, None);
            c.PSSetShaderResources(0, Some(&[Some(tex.srv.clone())]));
            c.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            let buffer = [Some(self.constants.clone())];
            c.VSSetConstantBuffers(0, Some(&buffer));
            c.PSSetConstantBuffers(0, Some(&buffer));
        }
    }

    /// Reuse the page's wallpaper, mip chain, and lighting above the dimmed
    /// controls. No readback or full-window blur texture is needed.
    pub fn dialog_glass(&mut self, s: &Screen, tex: &Texture, area: Rect) -> Result<()> {
        self.end()?;
        self.bind_scene(s, tex);
        unsafe {
            self.ctx.OMSetBlendState(&self.panel_blend, None, u32::MAX);
        }
        self.panel(area, 24., 1.);
        self.begin(s);
        Ok(())
    }
    pub fn widget_glass(
        &mut self,
        s: &Screen,
        tex: &Texture,
        follow: bool,
        theme: &crate::config::Theme,
    ) -> Result<()> {
        let scale = s.dpi / 96.;
        let rect = crate::native::bounds(s.hwnd)?;
        let mut pt = POINT::default();
        let (w, h) = unsafe {
            let _ = GetCursorPos(&mut pt);
            (
                GetSystemMetrics(SM_CXSCREEN) as f32 / scale,
                GetSystemMetrics(SM_CYSCREEN) as f32 / scale,
            )
        };
        let mouse = [
            (pt.x - rect.left) as f32 / scale,
            (pt.y - rect.top) as f32 / scale,
        ];
        self.wallpaper(
            s,
            tex,
            mouse,
            Backdrop {
                dim: 0.,
                glass: true,
                follow,
            },
        );
        let ratio = (w / h) / (tex.w as f32 / tex.h as f32);
        self.scene[2] = ratio.min(1.);
        self.scene[3] = (1. / ratio).min(1.);
        self.scene[14] = (32. * (tex.w as f32 / w).min(tex.h as f32 / h)).log2();
        self.scene[20..24].copy_from_slice(&[
            rect.left as f32 / scale,
            rect.top as f32 / scale,
            w,
            h,
        ]);
        // Zero is reserved by the shader for the backdrop pass.
        let radius = (theme.radius() as f32).clamp(0.01, s.height.min(s.width).max(1.) * 0.5);
        let level = theme.glass.unwrap_or(100) as f32 * 0.01;
        self.scene[14] *= level;
        self.scene[11] = level;
        self.panel([0., 0., s.width, s.height], radius, 1.);
        Ok(())
    }
    pub fn panel(&mut self, r: Rect, radius: f32, alpha: f32) {
        self.clipped_panel(r, radius, alpha, None);
    }
    pub fn clipped_panel(&mut self, r: Rect, radius: f32, alpha: f32, clip: Option<Rect>) {
        let [x, y, w, h] = clip.unwrap_or([0., 0., self.scene[0], self.scene[1]]);
        if r[0] >= x + w || r[1] >= y + h || r[0] + r[2] <= x || r[1] + r[3] <= y {
            return;
        }
        self.scene[24..28].copy_from_slice(&[x, y, x + w, y + h]);
        self.scene[4..8].copy_from_slice(&r);
        self.scene[8] = radius;
        self.scene[9] = alpha;
        unsafe {
            self.ctx
                .UpdateSubresource(&self.constants, 0, None, self.scene.as_ptr().cast(), 0, 0);
            self.ctx.Draw(4, 0);
        }
    }
    pub fn begin(&mut self, s: &Screen) {
        unsafe {
            self.ctx.PSSetShaderResources(0, Some(&[None]));
            self.ctx.OMSetRenderTargets(None, None);
            self.dc.SetTarget(&s.target.as_ref().unwrap().1);
            self.ctx.OMSetBlendState(None, None, u32::MAX);
            self.dc.SetDpi(
                96. * s.size[0] as f32 / s.width,
                96. * s.size[1] as f32 / s.height,
            );
            self.dc.BeginDraw();
        }
    }
    /// Use another monitor's DPI for the remainder of this draw. The next
    /// begin() restores the scale of its own render target.
    pub fn set_draw_scale(&self, scale: f32) {
        unsafe { self.dc.SetDpi(96. * scale, 96. * scale) }
    }
    pub fn blend(&self, frame: &Snapshot, area: Rect, opacity: f32) {
        self.clip(area);
        unsafe {
            self.dc.DrawBitmap(
                &frame.0,
                None,
                opacity,
                D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                None,
                None,
            );
        }
        self.unclip();
    }
    /// Uncached: a frozen desktop or clipboard preview belongs only to its popup.
    pub fn capture_bitmap(&self, w: u32, h: u32, bytes: &[u8]) -> Result<Snapshot> {
        ensure!(u64::from(w) * u64::from(h) <= bytes.len() as u64 / 4 && w <= u32::MAX / 4);
        unsafe {
            Ok(Snapshot(self.dc.CreateBitmap(
                D2D_SIZE_U {
                    width: w,
                    height: h,
                },
                Some(bytes.as_ptr().cast()),
                w * 4,
                &D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: FORMAT,
                        alphaMode: D2D1_ALPHA_MODE_IGNORE,
                    },
                    dpiX: 96.,
                    dpiY: 96.,
                    ..Default::default()
                },
            )?))
        }
    }
    pub fn draw_capture(&self, frame: &Snapshot, area: Rect) {
        self.draw_capture_region(frame, area, None);
    }
    pub fn draw_capture_region(&self, frame: &Snapshot, area: Rect, source: Option<Rect>) {
        let source = source.map(rect);
        unsafe {
            self.dc.DrawBitmap(
                &frame.0,
                Some(&rect(area)),
                1.,
                D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                source.as_ref().map(std::ptr::from_ref),
                None,
            );
        }
    }
    pub fn stroke(&self, a: [f32; 2], b: [f32; 2], width: f32, rgb: u32, alpha: f32) {
        unsafe {
            self.brush.SetColor(&color(rgb, alpha));
            self.dc.DrawLine(
                Vector2 { X: a[0], Y: a[1] },
                Vector2 { X: b[0], Y: b[1] },
                &self.brush,
                width,
                None,
            );
        }
    }
    pub fn end(&self) -> Result<()> {
        unsafe {
            let res = self.dc.EndDraw(None, None);
            self.dc.SetTarget(None);
            res?;
        }
        Ok(())
    }
    pub fn clip(&self, r: Rect) {
        unsafe {
            self.dc
                .PushAxisAlignedClip(&rect(r), D2D1_ANTIALIAS_MODE_ALIASED);
        }
    }
    pub fn unclip(&self) {
        unsafe {
            self.dc.PopAxisAlignedClip();
        }
    }
    pub fn fill(&self, r: Rect, round: f32, rgb: u32, a: f32) {
        unsafe {
            self.brush.SetColor(&color(rgb, a));
            self.dc
                .FillRoundedRectangle(&rounded(r, round), &self.brush);
        }
    }
    pub fn border(&self, r: Rect, round: f32, rgb: u32, a: f32) {
        unsafe {
            self.brush.SetColor(&color(rgb, a));
            self.dc
                .DrawRoundedRectangle(&rounded(r, round), &self.brush, 1., None);
        }
    }
    /// Clipboard strings and annotations must not live in the persistent layout cache.
    pub fn private_text(&mut self, r: Rect, text: &str, size: u16, flags: u8, rgb: u32) {
        self.text(r, text, size, flags | 16, rgb, 1.);
    }
    pub fn text(&mut self, r: Rect, text: &str, size: u16, flags: u8, rgb: u32, a: f32) {
        if text.is_empty() || r[2] < 1. || r[3] < 1. {
            return;
        }
        let key = (
            text.to_string(),
            size,
            r[2] as u16,
            r[3] as u16,
            flags,
            self.font,
        );
        unsafe {
            if !self.labels.contains_key(&key) {
                if self.labels.len() >= 480 {
                    self.labels.clear();
                }
                let f = (size, flags, self.font);
                if !self.formats.contains_key(&f) {
                    let Ok(fmt) = self.write.CreateTextFormat(
                        match self.font {
                            1 => w!("Segoe UI"),
                            2 => w!("KaiTi"),
                            3 => w!("SimSun"),
                            _ => w!("Microsoft YaHei UI"),
                        },
                        None,
                        if flags & 1 > 0 {
                            DWRITE_FONT_WEIGHT_BOLD
                        } else {
                            DWRITE_FONT_WEIGHT_NORMAL
                        },
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        size as f32,
                        w!("zh-CN"),
                    ) else {
                        return;
                    };
                    if flags & 2 > 0 {
                        let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                    } else if flags & 8 > 0 {
                        let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
                    }
                    if flags & 4 == 0 {
                        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                        if let Ok(dots) = self.write.CreateEllipsisTrimmingSign(&fmt) {
                            let _ = fmt.SetTrimming(
                                &DWRITE_TRIMMING {
                                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                                    ..Default::default()
                                },
                                &dots,
                            );
                        }
                    }
                    self.formats.insert(f, fmt);
                }
                let fmt = &self.formats[&f];
                let Ok(layout) = self.write.CreateTextLayout(
                    &text.encode_utf16().collect::<Vec<_>>(),
                    fmt,
                    r[2],
                    r[3],
                ) else {
                    return;
                };
                self.labels.insert(key.clone(), layout);
            }
            self.brush.SetColor(&color(rgb, a));
            let rt: &ID2D1RenderTarget = &self.dc;
            rt.DrawTextLayout(
                Vector2 { X: r[0], Y: r[1] },
                &self.labels[&key],
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
            if flags & 16 != 0 {
                self.labels.remove(&key);
            }
        }
    }
    pub fn icon(&mut self, name: &str, x: f32, y: f32, size: f32, rgb: u32) {
        let key = (name.to_string(), rgb);
        unsafe {
            if !self.svgs.contains_key(&key) {
                let content = if name == "logo" {
                    include_str!("../ui/logo.svg").to_owned()
                } else {
                    let Some(parts) = self.icons.get(name) else {
                        return;
                    };
                    let fill = if rgb == PINK { "#ff8ba5" } else { "none" };
                    format!(
                        r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="{fill}" stroke="#{rgb:06x}" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">{parts}</svg>"##
                    )
                };
                let Some(stream) = SHCreateMemStream(Some(content.as_bytes())) else {
                    return;
                };
                let Ok(svg) = self.dc.CreateSvgDocument(
                    &stream,
                    D2D_SIZE_F {
                        width: 24.,
                        height: 24.,
                    },
                ) else {
                    return;
                };
                self.svgs.insert(key.clone(), svg);
            }
            self.dc.SetTransform(&affine(size / 24., x, y));
            self.dc.DrawSvgDocument(&self.svgs[&key]);
            self.dc.SetTransform(&affine(1., 0., 0.));
        }
    }
    pub fn add_bitmap(&mut self, key: String, p: &Pixels) -> Result<()> {
        unsafe {
            let bmp = self.dc.CreateBitmap(
                D2D_SIZE_U {
                    width: p.w,
                    height: p.h,
                },
                Some(p.bytes.as_ptr().cast()),
                p.w * 4,
                &D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: FORMAT,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.,
                    dpiY: 96.,
                    ..Default::default()
                },
            )?;
            // Keep the visible shelf and frequently used icons in place.
            if self.images.len() >= 128 && !self.images.contains_key(&key) {
                if let Some(oldest) = self
                    .images
                    .iter()
                    .min_by_key(|(_, (_, at))| *at)
                    .map(|(id, _)| id.clone())
                {
                    self.images.remove(&oldest);
                }
            }
            self.images.insert(key, (bmp, Instant::now()));
        }
        Ok(())
    }
    pub fn app_icon(&mut self, key: &str, png: &str, r: Rect) {
        if !self.images.contains_key(key) {
            use base64::{engine::general_purpose::STANDARD, Engine};
            unsafe {
                let Some(raw) = png.split_once(',').and_then(|p| STANDARD.decode(p.1).ok()) else {
                    return;
                };
                let Some(stream) = SHCreateMemStream(Some(&raw)) else {
                    return;
                };
                let Ok(dec) = self.wic.CreateDecoderFromStream(
                    &stream,
                    std::ptr::null(),
                    WICDecodeMetadataCacheOnLoad,
                ) else {
                    return;
                };
                if let Ok(p) = pixels(&self.wic, &dec, 0, 32) {
                    let _ = self.add_bitmap(key.to_owned(), &p);
                }
            }
        }
        self.image(key, r, 4.);
    }
    pub fn image(&mut self, key: &str, r: Rect, radius: f32) -> bool {
        let Some((bitmap, used)) = self.images.get_mut(key) else {
            return false;
        };
        *used = Instant::now();
        let bitmap = &*bitmap;
        unsafe {
            let sz = bitmap.GetSize();
            let k = (r[2] / sz.width).max(r[3] / sz.height);
            self.bitmap_brush.SetBitmap(bitmap);
            self.bitmap_brush.SetTransform(&affine(
                k,
                r[0] + (r[2] - sz.width * k) * 0.5,
                r[1] + (r[3] - sz.height * k) * 0.5,
            ));
            self.dc
                .FillRoundedRectangle(&rounded(r, radius), &self.bitmap_brush);
            self.bitmap_brush.SetBitmap(None);
        }
        true
    }
}
pub struct Readback {
    texture: ID3D11Texture2D,
    w: u32,
    h: u32,
}
impl Readback {
    pub fn pixels(&self, g: &Gpu, wait: bool) -> Result<Option<Pixels>> {
        unsafe {
            let mut data = D3D11_MAPPED_SUBRESOURCE::default();
            let flags = if wait {
                0
            } else {
                D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32
            };
            if let Err(err) = g
                .ctx
                .Map(&self.texture, 0, D3D11_MAP_READ, flags, Some(&mut data))
            {
                if !wait && err.code() == DXGI_ERROR_WAS_STILL_DRAWING {
                    return Ok(None);
                }
                return Err(err.into());
            }
            let (w, h) = (self.w, self.h);
            let mut bytes = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h {
                let from = data.pData.cast::<u8>().add((data.RowPitch * y) as usize);
                bytes.extend_from_slice(std::slice::from_raw_parts(from, w as usize * 4));
            }
            g.ctx.Unmap(&self.texture, 0);
            Ok(Some(Pixels { w, h, bytes }))
        }
    }
}
impl Gpu {
    pub fn readback(&self, tex: &ID3D11Texture2D, level: u32) -> Result<Pixels> {
        self.copy_for_readback(tex, level)?
            .pixels(self, true)?
            .context("无法读取壁纸像素")
    }

    pub fn copy_for_readback(&self, tex: &ID3D11Texture2D, level: u32) -> Result<Readback> {
        self.read_region(tex, level, None)
    }
    pub fn read_region(
        &self,
        tex: &ID3D11Texture2D,
        level: u32,
        area: Option<RECT>,
    ) -> Result<Readback> {
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut desc);
            let mut w = (desc.Width >> level).max(1);
            let mut h = (desc.Height >> level).max(1);
            let source = if let Some(r) = area {
                ensure!(
                    r.left >= 0
                        && r.top >= 0
                        && r.right > r.left
                        && r.bottom > r.top
                        && r.right as u32 <= w
                        && r.bottom as u32 <= h,
                    "选区超出屏幕"
                );
                w = (r.right - r.left) as u32;
                h = (r.bottom - r.top) as u32;
                Some(D3D11_BOX {
                    left: r.left as u32,
                    top: r.top as u32,
                    right: r.right as u32,
                    bottom: r.bottom as u32,
                    front: 0,
                    back: 1,
                })
            } else {
                None
            };
            let mut temp = None;
            self.device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: w,
                    Height: h,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: FORMAT,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    Usage: D3D11_USAGE_STAGING,
                    ..Default::default()
                },
                None,
                Some(&mut temp),
            )?;
            let temp = temp.unwrap();
            self.ctx.CopySubresourceRegion(
                &temp,
                0,
                0,
                0,
                0,
                tex,
                level,
                source.as_ref().map(std::ptr::from_ref),
            );
            Ok(Readback {
                texture: temp,
                w,
                h,
            })
        }
    }
}
impl crate::video::Planes {
    pub fn convert(&self, g: &Gpu, dst: &Texture) -> Result<()> {
        g.blit(dst, &self.shader, &self.views, [1., 1.])
    }
}
impl Gpu {
    fn blit(
        &self,
        dst: &Texture,
        shader: &ID3D11PixelShader,
        views: &[Option<ID3D11ShaderResourceView>; 2],
        scale: [f32; 2],
    ) -> Result<()> {
        unsafe {
            let c = &self.ctx;
            c.OMSetRenderTargets(Some(&[Some(dst.target.clone())]), None);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: dst.w as f32,
                Height: dst.h as f32,
                MaxDepth: 1.,
                ..Default::default()
            }]));
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            c.VSSetShader(&self.vs, None);
            c.PSSetShader(shader, None);
            c.PSSetShaderResources(0, Some(views));
            c.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            c.VSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            c.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            let mut values = [0f32; 28];
            values[0] = 1.;
            values[1] = 1.;
            values[2..4].copy_from_slice(&scale);
            values[6] = 1.;
            values[7] = 1.;
            c.UpdateSubresource(&self.constants, 0, None, values.as_ptr().cast(), 0, 0);
            c.Draw(4, 0);
            c.OMSetRenderTargets(None, None);
            c.PSSetShaderResources(0, Some(&[None, None]));
            c.GenerateMips(&dst.srv);
        }
        Ok(())
    }
}
