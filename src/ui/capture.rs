//! What's behind the glass.
//! - `Snap`: instant GDI grab of the screen region. The bar's only glass since 0.13: taken while it
//!   is hidden (open) or briefly hidden from captures (`set_excluded` around a drag or a resize),
//!   so it never sees itself while staying visible to screenshots (decision 160).
//! - `Live`: Windows.Graphics.Capture of a monitor, for the settings window's live glass. That
//!   window is excluded from capture (except while snipping), so its glass refracts live content
//!   without seeing itself. No frames arrive while the screen is static (decision 162).

use windows::core::Interface;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::*;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::WinRT::Direct3D11::*;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Grabs what's behind the window into one DIB section that is allocated once and reused, so
/// opening Glare never allocates a screen-sized buffer (no memory spike).
pub struct Snap {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    pub w: i32,
    pub h: i32,
}

impl Snap {
    pub fn new() -> Snap {
        Snap { dc: HDC::default(), bmp: HBITMAP::default(), old: HGDIOBJ::default(), bits: std::ptr::null_mut(), w: 0, h: 0 }
    }

    fn ensure(&mut self, w: i32, h: i32) -> bool {
        if self.w == w && self.h == h && !self.bits.is_null() {
            return true;
        }
        self.free();
        unsafe {
            let screen = GetDC(None);
            self.dc = CreateCompatibleDC(Some(screen));
            ReleaseDC(None, screen);
            let bi = BITMAPINFO {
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
            let mut bits = std::ptr::null_mut();
            match CreateDIBSection(Some(self.dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(b) if !bits.is_null() => {
                    self.bmp = b;
                    self.bits = bits as *mut u8;
                    self.old = SelectObject(self.dc, b.into());
                    self.w = w;
                    self.h = h;
                    true
                }
                _ => false,
            }
        }
    }

    /// BGRA pixels (top-down) of a screen rectangle in physical pixels.
    pub fn grab(&mut self, x: i32, y: i32, w: i32, h: i32) -> Option<&[u8]> {
        if !self.ensure(w, h) {
            return None;
        }
        unsafe {
            let screen = GetDC(None);
            let ok = BitBlt(self.dc, 0, 0, w, h, Some(screen), x, y, SRCCOPY | CAPTUREBLT).is_ok();
            ReleaseDC(None, screen);
            let _ = GdiFlush();
            ok.then(|| std::slice::from_raw_parts(self.bits, (w * h * 4) as usize))
        }
    }

    fn free(&mut self) {
        unsafe {
            if !self.dc.is_invalid() {
                if !self.old.is_invalid() {
                    SelectObject(self.dc, self.old);
                }
                let _ = DeleteDC(self.dc);
            }
            if !self.bmp.is_invalid() {
                let _ = DeleteObject(self.bmp.into());
            }
        }
        // Reset field by field. `*self = Snap::new()` would drop the old value, which runs
        // Drop → free → assign → drop … forever: the stack overflow that crashed every first
        // open of the bar from 0.2 to 0.5.10.
        self.dc = HDC::default();
        self.bmp = HBITMAP::default();
        self.old = HGDIOBJ::default();
        self.bits = std::ptr::null_mut();
        self.w = 0;
        self.h = 0;
    }
}

impl Drop for Snap {
    fn drop(&mut self) {
        self.free();
    }
}

/// Hide a window from screen captures (`true`) or show it in them again. With `flush`, waits for
/// the compositor to apply it (one frame at most) so an immediate `Snap::grab` already misses it.
pub fn set_excluded(hwnd: HWND, on: bool, flush: bool) {
    unsafe {
        let _ = SetWindowDisplayAffinity(hwnd, if on { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE });
        if flush {
            let _ = DwmFlush();
        }
    }
}

pub struct Live {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    /// set by the capture thread when a frame arrives, cleared when `latest` takes it (one
    /// WM_APP_FRAME in flight at most)
    pending: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// monitor origin in screen coordinates
    pub origin: (i32, i32),
    /// Windows reports dirty regions (24H2+): frames that don't touch the bar are skipped
    dirty: bool,
}

/// Minimum time between captured frames, in 100 ns units (33.3 ms = 30 per second).
const MIN_UPDATE_100NS: i64 = 333_333;

/// "Anywhere on the monitor" for `Live::latest` (self-test).
pub const WHOLE: RECT = RECT { left: i32::MIN / 2, top: i32::MIN / 2, right: i32::MAX / 2, bottom: i32::MAX / 2 };

pub const WM_APP_FRAME: u32 = WM_APP + 2;

impl Live {
    pub fn start(dxgi: &IDXGIDevice, monitor: HMONITOR, origin: (i32, i32), notify: HWND) -> windows::core::Result<Live> {
        unsafe {
            let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            let item: GraphicsCaptureItem = interop.CreateForMonitor(monitor)?;
            let insp = CreateDirect3D11DeviceFromDXGIDevice(dxgi)?;
            let device: IDirect3DDevice = insp.cast()?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&device, DirectXPixelFormat::B8G8R8A8UIntNormalized, 1, item.Size()?)?;
            let session = pool.CreateCaptureSession(&item)?;
            let _ = session.SetIsCursorCaptureEnabled(false);
            let _ = session.SetIsBorderRequired(false); // Windows 11: no yellow capture border
            // 0.10: the backdrop is blurred, so 30 updates a second look the same as 144 and cost
            // a fifth of the work (Windows 11 24H2+; older Windows ignores it)
            let _ = session.SetMinUpdateInterval(windows::Foundation::TimeSpan { Duration: MIN_UPDATE_100NS });
            // report which parts of the screen changed, so changes away from the bar draw nothing
            let dirty = session.SetDirtyRegionMode(GraphicsCaptureDirtyRegionMode::ReportOnly).is_ok();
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
            session.StartCapture()?;
            super::guard::live_running(true);
            Ok(Live { pool, session, pending, origin, dirty })
        }
    }

    /// Newest frame as a D3D texture (drops older ones), or None when no waiting frame changed
    /// anything inside `behind` (monitor coordinates: the part of the screen under the window).
    pub fn latest(&self, behind: &RECT) -> Option<ID3D11Texture2D> {
        self.pending.store(false, std::sync::atomic::Ordering::Release);
        let mut last = None;
        let mut touched = false;
        while let Ok(f) = self.pool.TryGetNextFrame() {
            touched = touched || !self.dirty || touches(&f, behind);
            last = Some(f);
        }
        if !touched {
            return None; // the change was somewhere else on the monitor
        }
        let frame = last?;
        let surface = frame.Surface().ok()?;
        let access: IDirect3DDxgiInterfaceAccess = surface.cast().ok()?;
        unsafe { access.GetInterface::<ID3D11Texture2D>().ok() }
    }
}

/// Did this frame change anything inside `r`? Unknown (no list, an error, an empty list) = yes.
fn touches(f: &Direct3D11CaptureFrame, r: &RECT) -> bool {
    let Ok(list) = f.DirtyRegions() else { return true };
    let n = list.Size().unwrap_or(0);
    if n == 0 {
        return true;
    }
    for i in 0..n {
        let Ok(d) = list.GetAt(i) else { return true };
        if d.X < r.right && d.X + d.Width > r.left && d.Y < r.bottom && d.Y + d.Height > r.top {
            return true;
        }
    }
    false
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
        super::guard::live_running(false);
    }
}

/// Ask once for borderless capture (Windows 11). Harmless if unsupported.
pub fn request_borderless() {
    std::thread::spawn(|| {
        if let Ok(op) = GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless) {
            let _ = op.join();
        }
    });
}
