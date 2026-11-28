//! What's behind the glass.
//! - `snapshot`: instant GDI grab of the screen region (used on open, before the window is visible).
//! - `Live`: Windows.Graphics.Capture of the monitor while Glare is open; Glare's own window is
//!   excluded from capture, so the glass refracts live content without seeing itself. No frames
//!   arrive while the screen is static, and capture is stopped entirely when hidden.

use windows::core::Interface;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::*;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::WinRT::Direct3D11::*;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::*;

/// BGRA pixels of a screen rectangle (physical pixels).
pub fn snapshot(x: i32, y: i32, w: i32, h: i32) -> Option<Vec<u8>> {
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp.into());
        let ok = BitBlt(mem, 0, 0, w, h, Some(screen), x, y, SRCCOPY | CAPTUREBLT).is_ok();
        SelectObject(mem, old);
        let mut out = None;
        if ok {
            let mut bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut data = vec![0u8; (w * h * 4) as usize];
            if GetDIBits(mem, bmp, 0, h as u32, Some(data.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS) != 0 {
                out = Some(data);
            }
        }
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        out
    }
}

pub struct Live {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    /// monitor origin in screen coordinates
    pub origin: (i32, i32),
}

pub const WM_APP_FRAME: u32 = WM_APP + 2;

impl Live {
    pub fn start(dxgi: &IDXGIDevice, monitor: HMONITOR, origin: (i32, i32), notify: HWND) -> windows::core::Result<Live> {
        unsafe {
            let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            let item: GraphicsCaptureItem = interop.CreateForMonitor(monitor)?;
            let insp = CreateDirect3D11DeviceFromDXGIDevice(dxgi)?;
            let device: IDirect3DDevice = insp.cast()?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&device, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, item.Size()?)?;
            let session = pool.CreateCaptureSession(&item)?;
            let _ = session.SetIsCursorCaptureEnabled(false);
            let _ = session.SetIsBorderRequired(false); // Windows 11: no yellow capture border
            let hwnd_val = notify.0 as isize;
            let pending = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let p2 = pending.clone();
            pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
                if !p2.swap(true, std::sync::atomic::Ordering::AcqRel) {
                    let _ = PostMessageW(Some(HWND(hwnd_val as _)), WM_APP_FRAME, WPARAM(0), LPARAM(0));
                }
                // UI thread clears the flag when it consumes the frame
                Ok(())
            }))?;
            PENDING.with(|p| *p.borrow_mut() = Some(pending));
            session.StartCapture()?;
            Ok(Live { pool, session, origin })
        }
    }

    /// Newest frame as a D3D texture (drops older ones).
    pub fn latest(&self) -> Option<ID3D11Texture2D> {
        PENDING.with(|p| {
            if let Some(f) = p.borrow().as_ref() {
                f.store(false, std::sync::atomic::Ordering::Release);
            }
        });
        let mut last = None;
        while let Ok(f) = self.pool.TryGetNextFrame() {
            last = Some(f);
        }
        let frame = last?;
        let surface = frame.Surface().ok()?;
        let access: IDirect3DDxgiInterfaceAccess = surface.cast().ok()?;
        unsafe { access.GetInterface::<ID3D11Texture2D>().ok() }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

thread_local! {
    static PENDING: std::cell::RefCell<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>> = const { std::cell::RefCell::new(None) };
}

/// Ask once for borderless capture (Windows 11). Harmless if unsupported.
pub fn request_borderless() {
    std::thread::spawn(|| {
        if let Ok(op) = GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless) {
            let _ = op.join();
        }
    });
}
