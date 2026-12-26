//! Platform-specific native screen capture implementations.
//! Windows provides a 3-tier automatic capture chain:
//!   1. **DXGI Desktop Duplication** (`IDXGIOutputDuplication`) — primary lowest-latency path
//!   2. **Windows Graphics Capture (WGC)** (`GraphicsCaptureItem`) — automatic driver-safe fallback
//!      when `WDA_EXCLUDEFROMCAPTURE` leaks overlay pixels or DXGI access is restricted
//!   3. **GDI `BitBlt`** — universal fallback

use crate::CaptureBackend;

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::CaptureBackend;
    use crate::{now_unix_ms, CaptureBackendKind, CaptureError, CaptureOutcome, RawFrame};
    use pilotzero_core::{MonitorInfo, PhysicalRect};
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::sync::atomic::{AtomicU8, Ordering};
    use std::sync::Mutex;
    use std::time::Instant;
    use windows::core::Interface;
    use windows::Graphics::Capture::{
        Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
    };
    use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
    use windows::Graphics::DirectX::DirectXPixelFormat;
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
        D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
        D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
    use windows::Win32::Graphics::Dxgi::{
        IDXGIDevice, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_ACCESS_LOST,
        DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
    };
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EnumDisplayMonitors,
        GetDC, GetMonitorInfoW, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS, HDC, HMONITOR, MONITORINFOEXW, SRCCOPY,
    };
    use windows::Win32::System::WinRT::Direct3D11::{
        CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
    };
    use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
    use windows::Win32::UI::HiDpi::{
        AreDpiAwarenessContextsEqual, GetDpiForMonitor, GetThreadDpiAwarenessContext,
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        MDT_EFFECTIVE_DPI,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowDisplayAffinity, MONITORINFOF_PRIMARY, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    };

    const MODE_DXGI: u8 = 0;
    const MODE_WGC: u8 = 1;
    const MODE_BITBLT: u8 = 2;

    pub fn enable_per_monitor_v2_dpi() -> bool {
        // If already set via app manifest, SetProcessDpiAwarenessContext returns ERROR_ACCESS_DENIED;
        // check actual active context directly.
        let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        is_per_monitor_v2_dpi()
    }

    pub fn is_per_monitor_v2_dpi() -> bool {
        unsafe {
            let ctx = GetThreadDpiAwarenessContext();
            AreDpiAwarenessContextsEqual(ctx, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).as_bool()
        }
    }

    struct DxgiSession {
        monitor_index: usize,
        width: u32,
        height: u32,
        bounds: PhysicalRect,
        _device: ID3D11Device,
        context: ID3D11DeviceContext,
        duplication: IDXGIOutputDuplication,
        staging: ID3D11Texture2D,
    }

    // COM objects created on a multithreaded D3D11 device are serialized by our Mutex.
    unsafe impl Send for DxgiSession {}

    impl DxgiSession {
        fn create(monitor_index: usize, bounds: PhysicalRect) -> Result<Self, CaptureError> {
            let (device, context) = create_d3d11_device()?;
            let dxgi_device: IDXGIDevice = device
                .cast()
                .map_err(|e| CaptureError::Platform(format!("IDXGIDevice cast: {e}")))?;
            let adapter = unsafe { dxgi_device.GetAdapter() }
                .map_err(|e| CaptureError::Platform(format!("GetAdapter: {e}")))?;
            let output = unsafe { adapter.EnumOutputs(monitor_index as u32) }
                .map_err(|e| CaptureError::Platform(format!("EnumOutputs({monitor_index}): {e}")))?;
            let output1: IDXGIOutput1 = output
                .cast()
                .map_err(|e| CaptureError::Platform(format!("IDXGIOutput1 cast: {e}")))?;
            let duplication = unsafe { output1.DuplicateOutput(&device) }
                .map_err(|e| CaptureError::Platform(format!("DuplicateOutput: {e}")))?;

            let dup_desc = unsafe { duplication.GetDesc() };
            let width = dup_desc.ModeDesc.Width;
            let height = dup_desc.ModeDesc.Height;

            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: dup_desc.ModeDesc.Format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };

            let mut staging_opt: Option<ID3D11Texture2D> = None;
            unsafe { device.CreateTexture2D(&desc, None, Some(&mut staging_opt)) }
                .map_err(|e| CaptureError::Platform(format!("CreateTexture2D staging: {e}")))?;
            let staging = staging_opt.ok_or_else(|| {
                CaptureError::Platform("CreateTexture2D returned null staging texture".into())
            })?;

            Ok(Self {
                monitor_index,
                width,
                height,
                bounds,
                _device: device,
                context,
                duplication,
                staging,
            })
        }

        fn capture_frame(&mut self, timeout_ms: u32) -> Result<RawFrame, DxgiCaptureErr> {
            let started = Instant::now();
            let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut desktop_res: Option<IDXGIResource> = None;

            if let Err(e) = unsafe {
                self.duplication
                    .AcquireNextFrame(timeout_ms, &mut frame_info, &mut desktop_res)
            } {
                if e.code() == DXGI_ERROR_WAIT_TIMEOUT {
                    return Err(DxgiCaptureErr::Timeout);
                }
                if e.code() == DXGI_ERROR_ACCESS_LOST {
                    return Err(DxgiCaptureErr::AccessLost);
                }
                return Err(DxgiCaptureErr::Other(format!("AcquireNextFrame: {e}")));
            }

            let copy_res: Result<RawFrame, DxgiCaptureErr> = (|| {
                let res = desktop_res.ok_or_else(|| {
                    DxgiCaptureErr::Other("AcquireNextFrame returned null resource".into())
                })?;
                let tex: ID3D11Texture2D = res
                    .cast()
                    .map_err(|e| DxgiCaptureErr::Other(format!("ID3D11Texture2D cast: {e}")))?;

                read_texture_to_rgba(
                    &self.context,
                    &self.staging,
                    &tex,
                    self.width,
                    self.height,
                    self.bounds,
                    started,
                )
                .map_err(DxgiCaptureErr::Other)
            })();

            unsafe {
                let _ = self.duplication.ReleaseFrame();
            }
            copy_res
        }
    }

    struct WgcSession {
        monitor_index: usize,
        bounds: PhysicalRect,
        _device: ID3D11Device,
        context: ID3D11DeviceContext,
        frame_pool: Direct3D11CaptureFramePool,
        session: GraphicsCaptureSession,
        staging: Option<ID3D11Texture2D>,
        staging_size: (u32, u32),
    }

    unsafe impl Send for WgcSession {}

    impl Drop for WgcSession {
        fn drop(&mut self) {
            let _ = self.session.Close();
            let _ = self.frame_pool.Close();
        }
    }

    impl WgcSession {
        fn create(
            monitor_index: usize,
            hmonitor: HMONITOR,
            bounds: PhysicalRect,
        ) -> Result<Self, CaptureError> {
            let (device, context) = create_d3d11_device()?;
            let dxgi_device: IDXGIDevice = device
                .cast()
                .map_err(|e| CaptureError::Platform(format!("WGC IDXGIDevice cast: {e}")))?;
            let inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device) }
                .map_err(|e| CaptureError::Platform(format!("CreateDirect3D11Device: {e}")))?;
            let d3d_device: IDirect3DDevice = inspectable
                .cast()
                .map_err(|e| CaptureError::Platform(format!("IDirect3DDevice cast: {e}")))?;

            let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
                .map_err(|e| CaptureError::Platform(format!("WGC interop factory: {e}")))?;
            let item: GraphicsCaptureItem = unsafe { interop.CreateForMonitor(hmonitor) }
                .map_err(|e| CaptureError::Platform(format!("CreateForMonitor: {e}")))?;
            let size = item
                .Size()
                .map_err(|e| CaptureError::Platform(format!("WGC item.Size: {e}")))?;

            let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &d3d_device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                size,
            )
            .map_err(|e| CaptureError::Platform(format!("WGC CreateFreeThreaded: {e}")))?;
            let session = frame_pool
                .CreateCaptureSession(&item)
                .map_err(|e| CaptureError::Platform(format!("WGC CreateCaptureSession: {e}")))?;
            let _ = session.SetIsCursorCaptureEnabled(true);
            session
                .StartCapture()
                .map_err(|e| CaptureError::Platform(format!("WGC StartCapture: {e}")))?;

            Ok(Self {
                monitor_index,
                bounds,
                _device: device,
                context,
                frame_pool,
                session,
                staging: None,
                staging_size: (0, 0),
            })
        }

        fn capture_frame(&mut self) -> Result<RawFrame, String> {
            let started = Instant::now();
            let frame = self
                .frame_pool
                .TryGetNextFrame()
                .map_err(|e| format!("WGC TryGetNextFrame: {e}"))?;
            let surface = frame
                .Surface()
                .map_err(|e| format!("WGC Surface: {e}"))?;
            let access: IDirect3DDxgiInterfaceAccess = surface
                .cast()
                .map_err(|e| format!("WGC IDirect3DDxgiInterfaceAccess: {e}"))?;
            let tex: ID3D11Texture2D = unsafe { access.GetInterface() }
                .map_err(|e| format!("WGC GetInterface: {e}"))?;

            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { tex.GetDesc(&mut desc) };
            let (w, h) = (desc.Width, desc.Height);

            if self.staging.is_none() || self.staging_size != (w, h) {
                desc.Usage = D3D11_USAGE_STAGING;
                desc.BindFlags = 0;
                desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                desc.MiscFlags = 0;
                desc.SampleDesc = DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                };
                let mut staging_opt = None;
                unsafe { self._device.CreateTexture2D(&desc, None, Some(&mut staging_opt)) }
                    .map_err(|e| format!("WGC CreateTexture2D staging: {e}"))?;
                self.staging = staging_opt;
                self.staging_size = (w, h);
            }

            let staging = self
                .staging
                .as_ref()
                .ok_or_else(|| "WGC staging texture missing".to_string())?;
            read_texture_to_rgba(&self.context, staging, &tex, w, h, self.bounds, started)
        }
    }

    fn create_d3d11_device() -> Result<(ID3D11Device, ID3D11DeviceContext), CaptureError> {
        let mut device_opt: Option<ID3D11Device> = None;
        let mut context_opt: Option<ID3D11DeviceContext> = None;
        let levels = [D3D_FEATURE_LEVEL_11_0];
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device_opt),
                None,
                Some(&mut context_opt),
            )
        }
        .map_err(|e| CaptureError::Platform(format!("D3D11CreateDevice: {e}")))?;

        let device = device_opt
            .ok_or_else(|| CaptureError::Platform("D3D11CreateDevice returned null".into()))?;
        let context = context_opt
            .ok_or_else(|| CaptureError::Platform("D3D11CreateDevice context null".into()))?;
        Ok((device, context))
    }

    fn read_texture_to_rgba(
        context: &ID3D11DeviceContext,
        staging: &ID3D11Texture2D,
        src_tex: &ID3D11Texture2D,
        width: u32,
        height: u32,
        bounds: PhysicalRect,
        started: Instant,
    ) -> Result<RawFrame, String> {
        unsafe { context.CopyResource(staging, src_tex) };

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe { context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }
            .map_err(|e| format!("Map staging: {e}"))?;

        let w = width as usize;
        let h = height as usize;
        let pitch = mapped.RowPitch as usize;
        let base = mapped.pData as *const u8;
        let mut rgba = vec![255u8; w * h * 4];

        for y in 0..h {
            let src_row = unsafe { std::slice::from_raw_parts(base.add(y * pitch), w * 4) };
            let dst_row = &mut rgba[y * w * 4..(y + 1) * w * 4];
            bgra_row_to_rgba(src_row, dst_row);
        }

        unsafe { context.Unmap(staging, 0) };

        Ok(RawFrame {
            width,
            height,
            rgba,
            bounds,
            captured_at_ms: now_unix_ms(),
            capture_latency_us: started.elapsed().as_micros() as u64,
        })
    }

    enum DxgiCaptureErr {
        Timeout,
        AccessLost,
        Other(String),
    }

    #[inline]
    fn bgra_row_to_rgba(src_bgra: &[u8], dst_rgba: &mut [u8]) {
        for (dst, src) in dst_rgba
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(src_bgra.as_chunks::<4>().0)
        {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = 255;
        }
    }

    struct MonitorEntry {
        info: MonitorInfo,
        handle: HMONITOR,
    }

    pub struct WindowsCaptureBackend {
        mode: AtomicU8,
        dxgi: Mutex<Option<DxgiSession>>,
        wgc: Mutex<Option<WgcSession>>,
    }

    impl WindowsCaptureBackend {
        pub fn new() -> Self {
            enable_per_monitor_v2_dpi();
            Self {
                mode: AtomicU8::new(MODE_DXGI),
                dxgi: Mutex::new(None),
                wgc: Mutex::new(None),
            }
        }

        fn enumerate_with_handles() -> Result<Vec<MonitorEntry>, CaptureError> {
            let mut entries: Vec<MonitorEntry> = Vec::new();
            let res = unsafe {
                EnumDisplayMonitors(
                    HDC::default(),
                    None,
                    Some(monitor_enum_proc),
                    LPARAM(&mut entries as *mut _ as isize),
                )
            };
            if !res.as_bool() || entries.is_empty() {
                return Err(CaptureError::Platform(
                    "EnumDisplayMonitors returned no displays".into(),
                ));
            }
            Ok(entries)
        }

        fn capture_bitblt(mon: &MonitorInfo, started: Instant) -> Result<RawFrame, CaptureError> {
            let width = mon.bounds.width;
            let height = mon.bounds.height;
            if width <= 0 || height <= 0 {
                return Err(CaptureError::Platform("invalid monitor dimensions".into()));
            }

            let screen_dc = unsafe { GetDC(HWND::default()) };
            if screen_dc.is_invalid() {
                return Err(CaptureError::Platform("GetDC failed".into()));
            }

            let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
            if mem_dc.is_invalid() {
                unsafe { ReleaseDC(HWND::default(), screen_dc) };
                return Err(CaptureError::Platform("CreateCompatibleDC failed".into()));
            }

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            let mut bits_ptr: *mut c_void = std::ptr::null_mut();
            let bitmap =
                unsafe { CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) };
            let bitmap = match bitmap {
                Ok(b) if !bits_ptr.is_null() => b,
                Ok(b) => {
                    unsafe {
                        let _ = DeleteObject(b);
                        let _ = DeleteDC(mem_dc);
                        ReleaseDC(HWND::default(), screen_dc);
                    }
                    return Err(CaptureError::Platform(
                        "CreateDIBSection null buffer".into(),
                    ));
                }
                Err(e) => {
                    unsafe {
                        let _ = DeleteDC(mem_dc);
                        ReleaseDC(HWND::default(), screen_dc);
                    }
                    return Err(CaptureError::Platform(format!("CreateDIBSection: {e}")));
                }
            };

            let old_obj = unsafe { SelectObject(mem_dc, bitmap) };
            let blt = unsafe {
                BitBlt(
                    mem_dc,
                    0,
                    0,
                    width,
                    height,
                    screen_dc,
                    mon.bounds.x,
                    mon.bounds.y,
                    SRCCOPY,
                )
            };

            let result = if let Err(e) = blt {
                Err(CaptureError::Platform(format!("BitBlt failed: {e}")))
            } else {
                let pixel_count = (width as usize) * (height as usize);
                let byte_len = pixel_count * 4;
                let bgra = unsafe { std::slice::from_raw_parts(bits_ptr as *const u8, byte_len) };
                let mut rgba = vec![0u8; byte_len];
                bgra_row_to_rgba(bgra, &mut rgba);
                Ok(RawFrame {
                    width: width as u32,
                    height: height as u32,
                    rgba,
                    bounds: mon.bounds,
                    captured_at_ms: now_unix_ms(),
                    capture_latency_us: started.elapsed().as_micros() as u64,
                })
            };

            unsafe {
                let _ = SelectObject(mem_dc, old_obj);
                let _ = DeleteObject(bitmap);
                let _ = DeleteDC(mem_dc);
                ReleaseDC(HWND::default(), screen_dc);
            }

            result
        }
    }

    unsafe extern "system" fn monitor_enum_proc(
        hmonitor: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let list = unsafe { &mut *(data.0 as *mut Vec<MonitorEntry>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(hmonitor, &mut info.monitorInfo as *mut _ as *mut _) }.as_bool()
        {
            let r = info.monitorInfo.rcMonitor;
            let mut dpi_x = 96u32;
            let mut dpi_y = 96u32;
            let scale_factor = unsafe {
                if GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok()
                    && dpi_x > 0
                {
                    dpi_x as f64 / 96.0
                } else {
                    1.0
                }
            };
            let end = info
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.szDevice.len());
            let name = String::from_utf16_lossy(&info.szDevice[..end]);
            let id = format!("win-mon-{}", list.len());
            list.push(MonitorEntry {
                info: MonitorInfo {
                    id,
                    name,
                    is_primary: (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0,
                    bounds: PhysicalRect {
                        x: r.left,
                        y: r.top,
                        width: r.right - r.left,
                        height: r.bottom - r.top,
                    },
                    scale_factor,
                },
                handle: hmonitor,
            });
        }
        BOOL(1)
    }

    impl CaptureBackend for WindowsCaptureBackend {
        fn enumerate_monitors(&self) -> Result<Vec<MonitorInfo>, CaptureError> {
            Ok(Self::enumerate_with_handles()?
                .into_iter()
                .map(|e| e.info)
                .collect())
        }

        fn active_backend_kind(&self) -> CaptureBackendKind {
            match self.mode.load(Ordering::Relaxed) {
                MODE_DXGI => CaptureBackendKind::Dxgi,
                MODE_WGC => CaptureBackendKind::Wgc,
                _ => CaptureBackendKind::BitBlt,
            }
        }

        fn escalate_on_overlay_leak(&self) -> CaptureBackendKind {
            let next = match self.mode.load(Ordering::Acquire) {
                MODE_DXGI => MODE_WGC,
                MODE_WGC => MODE_BITBLT,
                _ => MODE_BITBLT,
            };
            self.mode.store(next, Ordering::Release);
            tracing::warn!(
                "Overlay affinity leak reported; switching capture backend to {:?}",
                self.active_backend_kind()
            );
            self.active_backend_kind()
        }

        fn capture_monitor_if_changed(
            &self,
            monitor_index: usize,
            timeout_ms: u32,
        ) -> Result<CaptureOutcome, CaptureError> {
            let started = Instant::now();
            let entries = Self::enumerate_with_handles()?;
            let entry = entries
                .get(monitor_index)
                .ok_or(CaptureError::InvalidMonitor(monitor_index))?;
            let mon = &entry.info;
            let active_mode = self.mode.load(Ordering::Acquire);

            if active_mode == MODE_DXGI {
                if let Ok(mut guard) = self.dxgi.lock() {
                    let needs_init = match guard.as_ref() {
                        Some(s) => s.monitor_index != monitor_index || s.bounds != mon.bounds,
                        None => true,
                    };
                    if needs_init {
                        *guard = DxgiSession::create(monitor_index, mon.bounds).ok();
                    }
                    if let Some(session) = guard.as_mut() {
                        match session.capture_frame(timeout_ms) {
                            Ok(frame) => return Ok(CaptureOutcome::Frame(frame)),
                            Err(DxgiCaptureErr::Timeout) => return Ok(CaptureOutcome::Unchanged),
                            Err(DxgiCaptureErr::AccessLost) => {
                                *guard = None;
                            }
                            Err(DxgiCaptureErr::Other(e)) => {
                                tracing::debug!("DXGI frame failed, trying WGC/BitBlt: {e}");
                            }
                        }
                    }
                }
            }

            if active_mode <= MODE_WGC {
                if let Ok(mut guard) = self.wgc.lock() {
                    let needs_init = match guard.as_ref() {
                        Some(s) => s.monitor_index != monitor_index || s.bounds != mon.bounds,
                        None => true,
                    };
                    if needs_init {
                        *guard = WgcSession::create(monitor_index, entry.handle, mon.bounds).ok();
                    }
                    if let Some(session) = guard.as_mut() {
                        match session.capture_frame() {
                            Ok(frame) => return Ok(CaptureOutcome::Frame(frame)),
                            Err(e) => tracing::debug!("WGC frame unavailable: {e}"),
                        }
                    }
                }
            }

            Self::capture_bitblt(mon, started).map(CaptureOutcome::Frame)
        }

        fn capture_monitor(&self, monitor_index: usize) -> Result<RawFrame, CaptureError> {
            let started = Instant::now();
            let entries = Self::enumerate_with_handles()?;
            let entry = entries
                .get(monitor_index)
                .ok_or(CaptureError::InvalidMonitor(monitor_index))?;
            let mon = &entry.info;
            let active_mode = self.mode.load(Ordering::Acquire);

            // 1. DXGI Desktop Duplication (lowest latency).
            if active_mode == MODE_DXGI {
                if let Ok(mut guard) = self.dxgi.lock() {
                    let needs_init = match guard.as_ref() {
                        Some(s) => s.monitor_index != monitor_index || s.bounds != mon.bounds,
                        None => true,
                    };
                    if needs_init {
                        *guard = DxgiSession::create(monitor_index, mon.bounds).ok();
                    }

                    if let Some(session) = guard.as_mut() {
                        match session.capture_frame(16) {
                            Ok(frame) => return Ok(frame),
                            Err(DxgiCaptureErr::AccessLost) => {
                                *guard = None;
                            }
                            Err(DxgiCaptureErr::Timeout) => {}
                            Err(DxgiCaptureErr::Other(e)) => {
                                tracing::debug!("DXGI frame failed, trying WGC/BitBlt: {e}");
                            }
                        }
                    }
                }
            }

            // 2. Windows Graphics Capture (WGC) driver-safe fallback.
            if active_mode <= MODE_WGC {
                if let Ok(mut guard) = self.wgc.lock() {
                    let needs_init = match guard.as_ref() {
                        Some(s) => s.monitor_index != monitor_index || s.bounds != mon.bounds,
                        None => true,
                    };
                    if needs_init {
                        *guard = WgcSession::create(monitor_index, entry.handle, mon.bounds).ok();
                    }
                    if let Some(session) = guard.as_mut() {
                        match session.capture_frame() {
                            Ok(frame) => return Ok(frame),
                            Err(e) => tracing::debug!("WGC frame unavailable, falling back: {e}"),
                        }
                    }
                }
            }

            // 3. GDI BitBlt universal fallback.
            Self::capture_bitblt(mon, started)
        }

        fn set_window_capture_excluded(
            &self,
            raw_window_handle: isize,
            excluded: bool,
        ) -> Result<(), CaptureError> {
            let hwnd = HWND(raw_window_handle as *mut c_void);
            let affinity = if excluded {
                WDA_EXCLUDEFROMCAPTURE
            } else {
                WDA_NONE
            };
            unsafe { SetWindowDisplayAffinity(hwnd, affinity) }
                .map_err(|e| CaptureError::Platform(format!("SetWindowDisplayAffinity: {e}")))
        }
    }

    pub fn create_backend() -> Box<dyn CaptureBackend> {
        Box::new(WindowsCaptureBackend::new())
    }
}

#[cfg(not(target_os = "windows"))]
mod unix_impl {
    use super::CaptureBackend;
    use crate::{CaptureError, RawFrame};
    use pilotzero_core::MonitorInfo;

    pub fn enable_per_monitor_v2_dpi() -> bool {
        true
    }

    pub fn is_per_monitor_v2_dpi() -> bool {
        true
    }

    pub struct NativeUnixCaptureBackend;

    impl CaptureBackend for NativeUnixCaptureBackend {
        fn enumerate_monitors(&self) -> Result<Vec<MonitorInfo>, CaptureError> {
            Err(CaptureError::Platform(
                "compile on macOS/Linux host for native ScreenCaptureKit/X11 capture".into(),
            ))
        }

        fn capture_monitor(&self, _monitor_index: usize) -> Result<RawFrame, CaptureError> {
            Err(CaptureError::Platform(
                "compile on macOS/Linux host for native ScreenCaptureKit/X11 capture".into(),
            ))
        }

        fn set_window_capture_excluded(
            &self,
            _raw_window_handle: isize,
            _excluded: bool,
        ) -> Result<(), CaptureError> {
            Ok(())
        }
    }

    pub fn create_backend() -> Box<dyn CaptureBackend> {
        Box::new(NativeUnixCaptureBackend)
    }
}

#[cfg(not(target_os = "windows"))]
pub use unix_impl::{create_backend, enable_per_monitor_v2_dpi, is_per_monitor_v2_dpi};
#[cfg(target_os = "windows")]
pub use windows_impl::{create_backend, enable_per_monitor_v2_dpi, is_per_monitor_v2_dpi};
