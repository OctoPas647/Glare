//! Direct3D 11 + DirectComposition + Direct2D/DirectWrite on one premultiplied-alpha swap chain.
//! The glass is drawn with HLSL (see shaders.hlsl), text/icons with Direct2D on top.

use windows::core::{Interface, PCSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::Fxc::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

const SHADERS: &str = include_str!("shaders.hlsl");

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
pub struct GlassConsts {
    pub bar: [f32; 4],
    pub panel: [f32; 4],
    pub radii: [f32; 4],
    pub tint: [f32; 4],
    pub params: [f32; 4],
    pub params2: [f32; 4],
    pub params3: [f32; 4],
    /// x = 1: chromatic refraction (3 taps, Full tier), 0: single tap (Lite)
    pub quality: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct BlurConsts {
    dir: [f32; 2],
    _pad: [f32; 2],
}

pub struct Tex {
    pub tex: ID3D11Texture2D,
    pub srv: ID3D11ShaderResourceView,
    pub rtv: Option<ID3D11RenderTargetView>,
    pub w: u32,
    pub h: u32,
}

pub struct Gfx {
    pub device: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    pub dxgi_device: IDXGIDevice,
    dcomp: IDCompositionDevice,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    effect: IDCompositionEffectGroup,
    swap: IDXGISwapChain1,
    back: Option<ID3D11Texture2D>,
    back_rtv: Option<ID3D11RenderTargetView>,
    visual: IDCompositionVisual,
    /// the glass rendered once and reused while only the text on top changes
    glass_cache: Option<Tex>,
    last_glass: std::cell::Cell<Option<GlassConsts>>,
    backdrop_dirty: std::cell::Cell<bool>,
    /// Direct3D fell back to WARP (no usable GPU)
    pub software: bool,
    /// Lite tier: quarter-resolution, single-round blur
    pub lite: bool,
    pub d2d: ID2D1DeviceContext,
    pub d2d_brush: ID2D1SolidColorBrush,
    pub dwrite: IDWriteFactory,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    vs: ID3D11VertexShader,
    blur_ps: ID3D11PixelShader,
    glass_ps: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    blend: ID3D11BlendState,
    blur_cb: ID3D11Buffer,
    glass_cb: ID3D11Buffer,
    /// full-res capture of what's behind the window
    pub sharp: Option<Tex>,
    blur_a: Option<Tex>,
    blur_b: Option<Tex>,
}

fn compile(entry: &str, target: &str) -> windows::core::Result<Vec<u8>> {
    let entry = std::ffi::CString::new(entry).unwrap();
    let target = std::ffi::CString::new(target).unwrap();
    let mut code = None;
    let mut errors = None;
    unsafe {
        let r = D3DCompile(
            SHADERS.as_ptr() as _,
            SHADERS.len(),
            PCSTR(b"glare.hlsl\0".as_ptr()),
            None,
            None,
            PCSTR(entry.as_ptr() as _),
            PCSTR(target.as_ptr() as _),
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut errors),
        );
        if let Err(e) = r {
            if let Some(err) = errors {
                let msg = std::slice::from_raw_parts(err.GetBufferPointer() as *const u8, err.GetBufferSize());
                crate::ui::app::log(&format!("shader {}: {}", entry.to_string_lossy(), String::from_utf8_lossy(msg)));
            }
            return Err(e);
        }
        let code = code.unwrap();
        Ok(std::slice::from_raw_parts(code.GetBufferPointer() as *const u8, code.GetBufferSize()).to_vec())
    }
}

/// Compiled HLSL bytecode cached once per process so Settings opens and GPU rebuilds
/// never re-run D3DCompile from source.
fn cached_shaders() -> windows::core::Result<&'static (Vec<u8>, Vec<u8>, Vec<u8>)> {
    static CACHE: std::sync::OnceLock<(Vec<u8>, Vec<u8>, Vec<u8>)> = std::sync::OnceLock::new();
    if let Some(c) = CACHE.get() {
        return Ok(c);
    }
    let vs = compile("VS", "vs_4_0")?;
    let blur = compile("BlurPS", "ps_4_0")?;
    let glass = compile("GlassPS", "ps_4_0")?;
    let _ = CACHE.set((vs, blur, glass));
    Ok(CACHE.get().unwrap())
}

/// Compile every shader (no GPU needed). Used by the self-test.
pub fn compile_check() -> Result<(), String> {
    cached_shaders().map(|_| ()).map_err(|err| format!("shaders: {err:?} (details in glare.log)"))
}

impl Gfx {
    /// `force_software`: skip the GPU and use WARP (adaptive level "Software").
    pub fn new(hwnd: HWND, width: u32, height: u32, scale: f32, force_software: bool) -> windows::core::Result<Gfx> {
        unsafe {
            let mut device = None;
            let mut ctx = None;
            let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1];
            let mut r = if force_software {
                Err(windows::core::Error::from(E_FAIL))
            } else {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut ctx),
                )
            };
            let software = r.is_err();
            if software {
                // no usable GPU: WARP software rasterizer
                r = D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_WARP,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut ctx),
                );
            }
            r?;
            let device: ID3D11Device = device.unwrap();
            let ctx: ID3D11DeviceContext = ctx.unwrap();
            // Live capture (Windows.Graphics.Capture, free-threaded frame pool) uses this device
            // from a Windows worker thread while we draw on the UI thread. Without this the two
            // can hit the immediate context at the same time and crash inside the GPU driver.
            if let Ok(mt) = device.cast::<ID3D11Multithread>() {
                let _ = mt.SetMultithreadProtected(true);
            }
            let dxgi_device: IDXGIDevice = device.cast()?;
            let factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;

            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width,
                Height: height,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let swap = factory.CreateSwapChainForComposition(&device, &desc, None)?;

            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)?;
            let target = dcomp.CreateTargetForHwnd(hwnd, true)?;
            let visual = dcomp.CreateVisual()?;
            visual.SetContent(&swap)?;
            // crisp text while the open/close spring scales the visual
            let _ = visual.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR);
            let effect = dcomp.CreateEffectGroup()?;
            visual.SetEffect(&effect)?;
            target.SetRoot(&visual)?;
            dcomp.Commit()?;

            let d2d_factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, Some(&D2D1_FACTORY_OPTIONS::default()))?;
            let d2d_device = d2d_factory.CreateDevice(&dxgi_device)?;
            let d2d = d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let d2d_brush = d2d.CreateSolidColorBrush(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;

            // shaders (bytecode cached once per process)
            let (vs_code, blur_code, glass_code) = cached_shaders()?;
            let mut vs = None;
            device.CreateVertexShader(vs_code, None, Some(&mut vs))?;
            let mut blur_ps = None;
            device.CreatePixelShader(blur_code, None, Some(&mut blur_ps))?;
            let mut glass_ps = None;
            device.CreatePixelShader(glass_code, None, Some(&mut glass_ps))?;

            let sd = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            let mut sampler = None;
            device.CreateSamplerState(&sd, Some(&mut sampler))?;

            // glass output is premultiplied; we draw it onto a cleared target, so plain copy blend
            let mut bd = D3D11_BLEND_DESC::default();
            bd.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: false.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_ZERO,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_ZERO,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut blend = None;
            device.CreateBlendState(&bd, Some(&mut blend))?;

            let cb = |size: usize| -> windows::core::Result<ID3D11Buffer> {
                let d = D3D11_BUFFER_DESC {
                    ByteWidth: size as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                };
                let mut b = None;
                device.CreateBuffer(&d, None, Some(&mut b))?;
                Ok(b.unwrap())
            };
            let blur_cb = cb(std::mem::size_of::<BlurConsts>())?;
            let glass_cb = cb(std::mem::size_of::<GlassConsts>())?;

            let mut g = Gfx {
                device,
                ctx,
                dxgi_device,
                dcomp,
                _target: target,
                _visual: visual.clone(),
                visual,
                effect,
                swap,
                back: None,
                back_rtv: None,
                glass_cache: None,
                last_glass: std::cell::Cell::new(None),
                backdrop_dirty: std::cell::Cell::new(true),
                software,
                lite: false,
                d2d,
                d2d_brush,
                dwrite,
                width,
                height,
                scale,
                vs: vs.unwrap(),
                blur_ps: blur_ps.unwrap(),
                glass_ps: glass_ps.unwrap(),
                sampler: sampler.unwrap(),
                blend: blend.unwrap(),
                blur_cb,
                glass_cb,
                sharp: None,
                blur_a: None,
                blur_b: None,
            };
            g.bind_targets()?;
            g.make_backdrop_textures()?;
            Ok(g)
        }
    }

    fn bind_targets(&mut self) -> windows::core::Result<()> {
        unsafe {
            self.d2d.SetTarget(None);
            self.back_rtv = None;
            self.back = None;
            let back: ID3D11Texture2D = self.swap.GetBuffer(0)?;
            let mut rtv = None;
            self.device.CreateRenderTargetView(&back, None, Some(&mut rtv))?;
            self.back_rtv = rtv;
            self.back = Some(back);
            let surface: IDXGISurface = self.swap.GetBuffer(0)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0 * self.scale,
                dpiY: 96.0 * self.scale,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: std::mem::ManuallyDrop::new(None),
            };
            let bmp = self.d2d.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
            self.d2d.SetTarget(&bmp);
            self.d2d.SetDpi(96.0 * self.scale, 96.0 * self.scale);
            self.d2d.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }
        Ok(())
    }

    pub fn resize(&mut self, width: u32, height: u32, scale: f32) -> windows::core::Result<()> {
        if width == self.width && height == self.height && (scale - self.scale).abs() < 0.001 {
            return Ok(());
        }
        unsafe {
            self.d2d.SetTarget(None);
            self.back_rtv = None;
            self.back = None;
            self.glass_cache = None;
            self.ctx.ClearState();
            self.swap.ResizeBuffers(2, width, height, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SWAP_CHAIN_FLAG(0))?;
        }
        self.width = width;
        self.height = height;
        self.scale = scale;
        self.bind_targets()?;
        self.make_backdrop_textures()
    }

    fn tex(&self, w: u32, h: u32, render_target: bool) -> windows::core::Result<Tex> {
        unsafe {
            let d = D3D11_TEXTURE2D_DESC {
                Width: w.max(1),
                Height: h.max(1),
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | if render_target { D3D11_BIND_RENDER_TARGET.0 } else { 0 }) as u32,
                ..Default::default()
            };
            let mut tex = None;
            self.device.CreateTexture2D(&d, None, Some(&mut tex))?;
            let tex = tex.unwrap();
            let mut srv = None;
            self.device.CreateShaderResourceView(&tex, None, Some(&mut srv))?;
            let rtv = if render_target {
                let mut r = None;
                self.device.CreateRenderTargetView(&tex, None, Some(&mut r))?;
                r
            } else {
                None
            };
            Ok(Tex { tex, srv: srv.unwrap(), rtv, w, h })
        }
    }

    fn make_backdrop_textures(&mut self) -> windows::core::Result<()> {
        self.sharp = Some(self.tex(self.width, self.height, false)?);
        let div = if self.lite { 4 } else { 2 };
        let (hw, hh) = ((self.width / div).max(1), (self.height / div).max(1));
        self.blur_a = Some(self.tex(hw, hh, true)?);
        self.blur_b = Some(self.tex(hw, hh, true)?);
        self.glass_cache = Some(self.tex(self.width, self.height, true)?);
        self.last_glass.set(None);
        self.backdrop_dirty.set(true);
        Ok(())
    }

    /// Switch to the Lite tier (cheaper blur). Recreates the small blur targets once.
    pub fn set_lite(&mut self, lite: bool) {
        if self.lite != lite {
            self.lite = lite;
            let _ = self.make_backdrop_textures();
        }
    }

    /// Adapter name used to key the cached GPU benchmark across startups.
    pub fn adapter_name(&self) -> String {
        if self.software {
            return "WARP".into();
        }
        unsafe {
            self.dxgi_device
                .GetAdapter()
                .and_then(|a| a.GetDesc())
                .map(|d| crate::win::util::from_wide_buf(&d.Description))
                .unwrap_or_else(|_| "GPU".into())
        }
    }

    /// Milliseconds one glass pass takes on this PC (used to pick the tier once).
    pub fn bench_glass(&self, k: &GlassConsts) -> f32 {
        unsafe {
            let qd = D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 };
            let mut q = None;
            if self.device.CreateQuery(&qd, Some(&mut q)).is_err() {
                return 0.0;
            }
            let Some(q) = q else { return 0.0 };
            // warm up (shader compile in the driver), then time 2 passes
            self.backdrop_dirty.set(true);
            self.draw_glass(k);
            self.ctx.End(&q);
            let wait = |q: &ID3D11Query| {
                let t = std::time::Instant::now();
                loop {
                    let mut done = windows::core::BOOL(0);
                    let _ = self.ctx.GetData(q, Some(&mut done as *mut _ as _), 4, 0);
                    if done.as_bool() || t.elapsed().as_millis() > 1500 {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            };
            wait(&q);
            let t = std::time::Instant::now();
            for _ in 0..2 {
                self.backdrop_dirty.set(true);
                self.blur_backdrop(1.3);
                self.draw_glass(k);
            }
            self.ctx.End(&q);
            wait(&q);
            self.backdrop_dirty.set(true);
            t.elapsed().as_secs_f32() * 1000.0 / 2.0
        }
    }

    /// Upload CPU pixels (BGRA, top-down) of what's behind the window.
    pub fn upload_backdrop(&self, bgra: &[u8], w: u32, h: u32) {
        self.backdrop_dirty.set(true);
        if let Some(s) = &self.sharp {
            if w == s.w && h == s.h && bgra.len() >= (w * h * 4) as usize {
                unsafe { self.ctx.UpdateSubresource(&s.tex, 0, None, bgra.as_ptr() as _, w * 4, 0) };
            }
        }
    }

    /// Copy a region of a GPU texture (e.g. a screen capture frame) into the backdrop.
    /// `dst_x`/`dst_y` keep the refracted backdrop aligned 1:1 even when the window's transparent
    /// margin extends past the left or top edge of the monitor.
    pub fn copy_backdrop_from(&self, src: &ID3D11Texture2D, left: u32, top: u32, dst_x: u32, dst_y: u32) {
        self.backdrop_dirty.set(true);
        if let Some(s) = &self.sharp {
            if dst_x >= s.w || dst_y >= s.h {
                return;
            }
            let mut d = D3D11_TEXTURE2D_DESC::default();
            unsafe { src.GetDesc(&mut d) };
            let avail_w = s.w - dst_x;
            let avail_h = s.h - dst_y;
            let right = (left + avail_w).min(d.Width);
            let bottom = (top + avail_h).min(d.Height);
            if right <= left || bottom <= top {
                return;
            }
            let b = D3D11_BOX { left, top, front: 0, right, bottom, back: 1 };
            unsafe { self.ctx.CopySubresourceRegion(&s.tex, 0, dst_x, dst_y, 0, src, 0, Some(&b)) };
        }
    }

    fn fullscreen(&self, rtv: &ID3D11RenderTargetView, w: u32, h: u32, ps: &ID3D11PixelShader) {
        unsafe {
            let vp = D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: w as f32, Height: h as f32, MinDepth: 0.0, MaxDepth: 1.0 };
            self.ctx.RSSetViewports(Some(&[vp]));
            self.ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            self.ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.ctx.IASetInputLayout(None);
            self.ctx.VSSetShader(&self.vs, None);
            self.ctx.PSSetShader(ps, None);
            self.ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            self.ctx.Draw(3, 0);
        }
    }

    /// Two-pass Gaussian blur of the sharp backdrop into blur_b (half resolution).
    pub fn blur_backdrop(&self, spread: f32) {
        let (Some(s), Some(a), Some(b)) = (&self.sharp, &self.blur_a, &self.blur_b) else { return };
        unsafe {
            let unbind: [Option<ID3D11ShaderResourceView>; 2] = [None, None];
            // horizontal: sharp -> a
            let c = BlurConsts { dir: [spread / a.w as f32, 0.0], _pad: [0.0; 2] };
            self.ctx.UpdateSubresource(&self.blur_cb, 0, None, &c as *const _ as _, 0, 0);
            self.ctx.PSSetConstantBuffers(0, Some(&[Some(self.blur_cb.clone())]));
            self.ctx.PSSetShaderResources(0, Some(&[Some(s.srv.clone()), None]));
            self.fullscreen(a.rtv.as_ref().unwrap(), a.w, a.h, &self.blur_ps);
            self.ctx.PSSetShaderResources(0, Some(&unbind));
            // vertical: a -> b
            let c = BlurConsts { dir: [0.0, spread / a.h as f32], _pad: [0.0; 2] };
            self.ctx.UpdateSubresource(&self.blur_cb, 0, None, &c as *const _ as _, 0, 0);
            self.ctx.PSSetShaderResources(0, Some(&[Some(a.srv.clone()), None]));
            self.fullscreen(b.rtv.as_ref().unwrap(), b.w, b.h, &self.blur_ps);
            self.ctx.PSSetShaderResources(0, Some(&unbind));
            self.backdrop_dirty.set(true);
            if self.lite {
                return; // one round at quarter resolution is already very soft
            }
            // second, wider round for a creamier blur
            let c = BlurConsts { dir: [spread * 1.8 / a.w as f32, 0.0], _pad: [0.0; 2] };
            self.ctx.UpdateSubresource(&self.blur_cb, 0, None, &c as *const _ as _, 0, 0);
            self.ctx.PSSetShaderResources(0, Some(&[Some(b.srv.clone()), None]));
            self.fullscreen(a.rtv.as_ref().unwrap(), a.w, a.h, &self.blur_ps);
            self.ctx.PSSetShaderResources(0, Some(&unbind));
            let c = BlurConsts { dir: [0.0, spread * 1.8 / a.h as f32], _pad: [0.0; 2] };
            self.ctx.UpdateSubresource(&self.blur_cb, 0, None, &c as *const _ as _, 0, 0);
            self.ctx.PSSetShaderResources(0, Some(&[Some(a.srv.clone()), None]));
            self.fullscreen(b.rtv.as_ref().unwrap(), b.w, b.h, &self.blur_ps);
            self.ctx.PSSetShaderResources(0, Some(&unbind));
        }
    }

    /// Clear to transparent and draw the glass shapes. The result is cached: while only the text
    /// on top changes (typing, selection, row animations) the glass is copied, not re-rendered.
    pub fn draw_glass(&self, k: &GlassConsts) {
        let (Some(s), Some(b), Some(rtv), Some(back)) = (&self.sharp, &self.blur_b, &self.back_rtv, &self.back) else { return };
        unsafe {
            if let Some(cache) = &self.glass_cache {
                if !self.backdrop_dirty.get() && self.last_glass.get().as_ref() == Some(k) {
                    self.ctx.CopyResource(back, &cache.tex);
                    return;
                }
                let crtv = cache.rtv.as_ref().unwrap();
                self.ctx.ClearRenderTargetView(crtv, &[0.0, 0.0, 0.0, 0.0]);
                self.ctx.UpdateSubresource(&self.glass_cb, 0, None, k as *const _ as _, 0, 0);
                self.ctx.PSSetConstantBuffers(1, Some(&[Some(self.glass_cb.clone())]));
                self.ctx.PSSetShaderResources(0, Some(&[Some(b.srv.clone()), Some(s.srv.clone())]));
                self.ctx.OMSetBlendState(&self.blend, None, 0xffff_ffff);
                self.fullscreen(crtv, self.width, self.height, &self.glass_ps);
                let unbind: [Option<ID3D11ShaderResourceView>; 2] = [None, None];
                self.ctx.PSSetShaderResources(0, Some(&unbind));
                self.ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
                self.ctx.CopyResource(back, &cache.tex);
                self.last_glass.set(Some(*k));
                self.backdrop_dirty.set(false);
                return;
            }
            self.ctx.ClearRenderTargetView(rtv, &[0.0, 0.0, 0.0, 0.0]);
            self.ctx.UpdateSubresource(&self.glass_cb, 0, None, k as *const _ as _, 0, 0);
            self.ctx.PSSetConstantBuffers(1, Some(&[Some(self.glass_cb.clone())]));
            self.ctx.PSSetShaderResources(0, Some(&[Some(b.srv.clone()), Some(s.srv.clone())]));
            self.ctx.OMSetBlendState(&self.blend, None, 0xffff_ffff);
            self.fullscreen(rtv, self.width, self.height, &self.glass_ps);
            let unbind: [Option<ID3D11ShaderResourceView>; 2] = [None, None];
            self.ctx.PSSetShaderResources(0, Some(&unbind));
        }
    }

    /// Open/close spring: opacity and a scale around (cx, cy), applied by the compositor.
    pub fn set_visual(&self, opacity: f32, scale: f32, cx: f32, cy: f32) {
        let m = windows_numerics::Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: cx * (1.0 - scale), M32: cy * (1.0 - scale) };
        unsafe {
            let _ = self.visual.SetTransform2(&m);
            let _ = self.effect.SetOpacity2(opacity.clamp(0.0, 1.0));
            let _ = self.dcomp.Commit();
        }
    }

    /// Err(DXGI_ERROR_DEVICE_REMOVED / _RESET / _HUNG) means the GPU was lost (driver update,
    /// crash, GPU switched): the caller rebuilds the graphics.
    pub fn present(&self) -> windows::core::Result<()> {
        unsafe { self.swap.Present(1, DXGI_PRESENT(0)).ok() }
    }

    /// Like `present`, but never blocks the calling (UI) thread waiting for a free buffer or the
    /// next vblank. Ok(false) = the queue was full and this frame was not shown: draw it again on
    /// the next animation tick. (0.10: a blocking Present on the UI thread made typing and held
    /// arrows queue up behind the glass.)
    pub fn present_nowait(&self) -> windows::core::Result<bool> {
        let hr = unsafe { self.swap.Present(1, DXGI_PRESENT_DO_NOT_WAIT) };
        if hr == DXGI_ERROR_WAS_STILL_DRAWING {
            return Ok(false);
        }
        hr.ok().map(|_| true)
    }

    /// The GPU is gone (driver reset/removed): everything must be recreated.
    pub fn device_lost(&self) -> bool {
        unsafe { self.device.GetDeviceRemovedReason().is_err() }
    }
}
