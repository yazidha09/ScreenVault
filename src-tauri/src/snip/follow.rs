//! A continuous view of one window, wherever it goes. Windows' own window capture sees the window even
//! where others cover it, and keeps up when it moves or changes size. While it runs, Windows draws a thin
//! border around the window, so it is always clear what is being recorded.

use super::geometry::Rect;
use std::time::{Duration, Instant};
use windows::core::{factory, Interface, Result};
use windows::Graphics::Capture::{Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, DXGI_ERROR_UNSUPPORTED};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, IsWindow, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN};

const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
/// How long to wait for the first picture before starting with a black one (a minimised window sends none).
const FIRST: Duration = Duration::from_millis(1_000);

/// Whether this version of Windows can do it (since Windows 10 version 1903).
pub fn supported() -> bool {
    GraphicsCaptureSession::IsSupported().unwrap_or(false)
}

/// Keeps COM ready on this thread for as long as the objects that need it; dropped last.
struct Com(bool);

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful CoInitializeEx in `Follow::open`, on the same thread.
            unsafe { CoUninitialize() };
        }
    }
}

/// Must live on a thread other than the window's own: once such a window has been closed, ending the
/// watch can wait forever for that thread, which is waiting for the end of the watch.
pub struct Follow {
    window: HWND,
    context: ID3D11DeviceContext,
    device: ID3D11Device,
    graphics: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    _item: GraphicsCaptureItem,
    /// The size the frame pool was made for: room for the window to grow, as Windows sends no new picture
    /// of a window that has grown but not changed otherwise.
    size: SizeInt32,
    /// Memory the processor can read, and its size.
    staging: Option<(ID3D11Texture2D, i32, i32)>,
    /// Latest picture, as `0x00RRGGBB`, `width` × `height`.
    pixels: Vec<u32>,
    width: i32,
    height: i32,
    _com: Com,
}

impl Drop for Follow {
    fn drop(&mut self) {
        let _ = self.session.Close(); // the border goes away at once
        let _ = self.pool.Close();
        // SAFETY: our own context. Drivers otherwise hold on to what it used for an unspecified time.
        unsafe {
            self.context.ClearState();
            self.context.Flush();
        }
    }
}

impl Follow {
    /// Starts watching `window` and takes its first picture.
    pub fn open(window: isize) -> Result<Self> {
        let window = HWND(window as *mut _);
        // SAFETY: balanced by `Com`, which is dropped after everything created here.
        let com = Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok());
        // SAFETY: COM calls on objects created here; descriptions are fully initialised.
        let (device, context, graphics) = unsafe {
            let (mut device, mut context) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let unsupported = || windows::core::Error::from(DXGI_ERROR_UNSUPPORTED);
            let (device, context) = (device.ok_or_else(unsupported)?, context.ok_or_else(unsupported)?);
            let graphics: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&device.cast::<IDXGIDevice>()?)?.cast()?;
            (device, context, graphics)
        };
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        // SAFETY: a window handle; Windows checks it.
        let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(window)? };
        let size = item.Size()?;
        // SAFETY: plain queries.
        let desktop = unsafe { (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN)) };
        let room = SizeInt32 { Width: size.Width.max(desktop.0), Height: size.Height.max(desktop.1) };
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&graphics, FORMAT, 2, room)?;
        let session = pool.CreateCaptureSession(&item)?;
        // The recording draws the pointer itself, or leaves it out, as set.
        let _ = session.SetIsCursorCaptureEnabled(false);
        session.StartCapture()?;
        let (width, height) = (size.Width.max(1), size.Height.max(1));
        let mut follow = Self {
            window,
            context,
            device,
            graphics,
            pool,
            session,
            _item: item,
            size: room,
            staging: None,
            pixels: vec![0; (width * height) as usize],
            width,
            height,
            _com: com,
        };
        let started = Instant::now();
        while !follow.update()? && started.elapsed() < FIRST {
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(follow)
    }

    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    /// Where the window is on the desktop, with the size of its picture.
    pub fn area(&self) -> Rect {
        let mut r = RECT::default();
        // SAFETY: the output has the size the attribute requires.
        let _ = unsafe { DwmGetWindowAttribute(self.window, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut r).cast(), size_of::<RECT>() as u32) };
        Rect::new(r.left, r.top, self.width, self.height)
    }

    /// The window has been closed.
    pub fn gone(&self) -> bool {
        // SAFETY: plain query.
        !unsafe { IsWindow(Some(self.window)) }.as_bool()
    }

    /// Brings `pixels` up to date. True if a new picture came.
    pub fn update(&mut self) -> Result<bool> {
        // Only the newest picture counts; older ones are given back at once.
        let mut latest: Option<Direct3D11CaptureFrame> = None;
        while let Ok(frame) = self.pool.TryGetNextFrame() {
            if let Some(older) = latest.replace(frame) {
                let _ = older.Close();
            }
        }
        let Some(frame) = latest else { return Ok(false) };
        let copied = self.copy(&frame);
        let content = frame.ContentSize();
        let _ = frame.Close();
        copied?;
        // Larger than there is room for: later pictures get more.
        if let Ok(c) = content {
            if c.Width > self.size.Width || c.Height > self.size.Height {
                self.size = SizeInt32 { Width: c.Width.max(self.size.Width), Height: c.Height.max(self.size.Height) };
                self.pool.Recreate(&self.graphics, FORMAT, 2, self.size)?;
            }
        }
        Ok(true)
    }

    fn copy(&mut self, frame: &Direct3D11CaptureFrame) -> Result<()> {
        let texture: ID3D11Texture2D = frame.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>().and_then(|a| {
            // SAFETY: asks the surface for the texture behind it.
            unsafe { a.GetInterface() }
        })?;
        let mut description = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: the output is a complete description.
        unsafe { texture.GetDesc(&mut description) };
        let content = frame.ContentSize()?;
        // A window larger than the room there is: its picture is cut, until there is more room.
        let w = content.Width.min(description.Width as i32).max(1);
        let h = content.Height.min(description.Height as i32).max(1);
        if self.staging.as_ref().is_none_or(|s| (s.1, s.2) != (w, h)) {
            let size = D3D11_TEXTURE2D_DESC {
                Width: w as u32,
                Height: h as u32,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut staging = None;
            // SAFETY: a complete description; the texture is ours.
            unsafe { self.device.CreateTexture2D(&size, None, Some(&mut staging))? };
            self.staging = staging.map(|s| (s, w, h));
        }
        let Some((staging, _, _)) = &self.staging else { return Ok(()) };
        let region = D3D11_BOX { left: 0, top: 0, front: 0, right: w as u32, bottom: h as u32, back: 1 };
        // SAFETY: both textures are alive and the region lies within both. The mapped memory is read
        // within its row pitch while it is mapped.
        unsafe {
            self.context.CopySubresourceRegion(staging, 0, 0, 0, 0, &texture, 0, Some(&region));
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            self.pixels.resize((w * h) as usize, 0);
            for (y, row) in self.pixels.chunks_exact_mut(w as usize).enumerate() {
                let source = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize).cast::<u32>();
                for (to, from) in row.iter_mut().zip(std::slice::from_raw_parts(source, w as usize)) {
                    *to = from & 0xff_ffff;
                }
            }
            self.context.Unmap(staging, 0);
        }
        (self.width, self.height) = (w, h);
        Ok(())
    }
}

/// A plain window of one colour, for tests that watch a window.
#[cfg(test)]
pub(crate) mod testing {
    use super::super::gdi::Wide;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::CreateSolidBrush;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::*;

    pub struct ColorWindow(pub HWND);

    extern "system" fn proc(w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        // SAFETY: default handling with the arguments we were given.
        unsafe { DefWindowProcW(w, m, wp, lp) }
    }

    impl ColorWindow {
        /// `rgb` as `0xRRGGBB`; shown without taking the focus from what the user is doing.
        pub fn new(rgb: u32, (x, y, w, h): (i32, i32, i32, i32)) -> Self {
            use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
            // SAFETY: a window of our own, destroyed on drop. Real pixels, as in ScreenVault itself; setting
            // that fails harmlessly when it is already set.
            unsafe {
                let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
                let class = Wide::new(&format!("ScreenVaultTestWindow{rgb:06x}"));
                let instance = GetModuleHandleW(None).unwrap().into();
                let bgr = (rgb & 0xff) << 16 | (rgb & 0xff00) | (rgb >> 16 & 0xff);
                RegisterClassExW(&WNDCLASSEXW {
                    cbSize: size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(proc),
                    hInstance: instance,
                    hbrBackground: CreateSolidBrush(COLORREF(bgr)),
                    lpszClassName: class.ptr(),
                    ..Default::default()
                });
                let window = CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    class.ptr(),
                    Wide::new("ScreenVault test window").ptr(),
                    WS_POPUP | WS_VISIBLE,
                    x, y, w, h,
                    None, None, Some(instance), None,
                )
                .unwrap();
                let made = Self(window);
                made.pump(Duration::from_millis(300));
                made
            }
        }

        /// Handles the window's messages for a while, as a program's message loop would.
        pub fn pump(&self, time: Duration) {
            let start = Instant::now();
            let mut msg = MSG::default();
            // SAFETY: standard message handling for this thread's windows.
            unsafe {
                while start.elapsed() < time {
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&msg);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }

        pub fn place(&self, (x, y, w, h): (i32, i32, i32, i32)) {
            // SAFETY: our own window.
            let _ = unsafe { SetWindowPos(self.0, None, x, y, w, h, SWP_NOACTIVATE | SWP_NOZORDER) };
            self.pump(Duration::from_millis(50));
        }
    }

    impl Drop for ColorWindow {
        fn drop(&mut self) {
            // SAFETY: our own window.
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }
}

/// A coloured window on a thread of its own, as the windows of other programs are.
#[cfg(test)]
pub(crate) struct WindowThread {
    pub handle: isize,
    orders: std::sync::mpsc::Sender<Option<(i32, i32, i32, i32)>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[cfg(test)]
impl WindowThread {
    pub fn start(rgb: u32, place: (i32, i32, i32, i32)) -> Self {
        use std::sync::mpsc::{channel, TryRecvError};
        let (made, handle) = channel();
        let (orders, inbox) = channel();
        let thread = std::thread::spawn(move || {
            let window = testing::ColorWindow::new(rgb, place);
            let _ = made.send(window.0 .0 as isize);
            loop {
                window.pump(Duration::from_millis(10));
                match inbox.try_recv() {
                    Ok(Some(place)) => window.place(place),
                    Ok(None) | Err(TryRecvError::Disconnected) => break,
                    Err(TryRecvError::Empty) => {}
                }
            }
        });
        Self { handle: handle.recv().unwrap(), orders, thread: Some(thread) }
    }

    pub fn place(&self, place: (i32, i32, i32, i32)) {
        self.orders.send(Some(place)).unwrap();
        std::thread::sleep(Duration::from_millis(100));
    }

    /// Closes the window, as its program would.
    pub fn close(mut self) {
        let _ = self.orders.send(None);
        if let Some(t) = self.thread.take() {
            t.join().unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settle(follow: &mut Follow) {
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(15));
            let _ = follow.update().unwrap();
        }
    }

    /// Shows a coloured window for a moment and follows it as it moves and grows, until it is closed.
    #[test]
    #[ignore = "shows a window on the screen for a moment"]
    fn a_window_is_followed_wherever_it_goes() {
        assert!(supported());
        let window = WindowThread::start(0x3366cc, (120, 140, 320, 200));
        let mut follow = Follow::open(window.handle).unwrap();
        settle(&mut follow);
        let area = follow.area();
        assert_eq!((area.left, area.top, area.width(), area.height()), (120, 140, 320, 200));
        let blue = follow.pixels().iter().filter(|&&p| p == 0x3366cc).count();
        assert!(blue * 10 > follow.pixels().len() * 9, "{blue} of {} are the window's colour", follow.pixels().len());
        // Moved: the same picture, somewhere else.
        window.place((400, 300, 320, 200));
        settle(&mut follow);
        let area = follow.area();
        assert_eq!((area.left, area.top, area.width(), area.height()), (400, 300, 320, 200));
        // Larger: pictures come in the new size.
        window.place((400, 300, 480, 260));
        settle(&mut follow);
        assert_eq!((follow.area().width(), follow.area().height()), (480, 260));
        assert!(follow.pixels().iter().filter(|&&p| p == 0x3366cc).count() * 10 > 480 * 260 * 9);
        // Closed: noticed, and the watching ends as it should.
        assert!(!follow.gone());
        window.close();
        assert!(follow.gone());
        drop(follow);
    }
}
