//! Cross-platform screen capture, Per-Monitor V2 DPI awareness helper,
//! monitor/DPI enumeration, overlay exclusion, DXGI/WGC/BitBlt fallback chain,
//! 64-bit perceptual dHash frame diffing, and sub-10ms SIMD resize + JPEG encoding.

pub mod dhash;
pub mod encoder;
pub mod platform;

pub use dhash::{DHash, DHashDiffer, DiffResult};
pub use encoder::{encode_frame_jpeg, EncodeOptions, EncodedFrame, LIVE_MAX_HEIGHT, LIVE_MAX_WIDTH};

use pilotzero_core::{CoordinateMapper, MonitorInfo, NormalizedRect, PhysicalRect};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CaptureError {
    #[error("monitor index {0} out of range")]
    InvalidMonitor(usize),
    #[error("platform capture failure: {0}")]
    Platform(String),
    #[error("image encoding failure: {0}")]
    Encode(String),
    #[error("coordinate mapping failure: {0}")]
    Coordinate(#[from] pilotzero_core::CoordinateError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureBackendKind {
    Dxgi,
    Wgc,
    BitBlt,
    PlatformNative,
}

/// Result of a non-blocking / low-wait continuous streaming capture poll.
#[derive(Debug, Clone)]
pub enum CaptureOutcome {
    Frame(RawFrame),
    /// Desktop did not change during the wait window (`DXGI_ERROR_WAIT_TIMEOUT`);
    /// zero GPU-to-CPU staging copy performed.
    Unchanged,
}

/// Raw RGBA8 frame residing strictly in RAM (Invariant 4: ephemeral privacy).
#[derive(Debug, Clone)]
pub struct RawFrame {
    pub width: u32,
    pub height: u32,
    /// Tightly packed RGBA8 pixel buffer (`width * height * 4` bytes).
    pub rgba: Vec<u8>,
    /// Physical bounds of this frame in the OS virtual desktop coordinate space.
    pub bounds: PhysicalRect,
    pub captured_at_ms: u64,
    pub capture_latency_us: u64,
}

impl RawFrame {
    /// Zeroizes and clears pixel memory immediately.
    pub fn wipe(&mut self) {
        self.rgba.fill(0);
        self.rgba.clear();
    }

    /// Crops a full-resolution region of interest directly from RAM without downscaling.
    pub fn crop_physical(&self, rect: PhysicalRect) -> Option<RawFrame> {
        let rel_x = (rect.x - self.bounds.x).clamp(0, self.width as i32) as u32;
        let rel_y = (rect.y - self.bounds.y).clamp(0, self.height as i32) as u32;
        let max_w = self.width.saturating_sub(rel_x);
        let max_h = self.height.saturating_sub(rel_y);
        let crop_w = (rect.width.max(1) as u32).min(max_w);
        let crop_h = (rect.height.max(1) as u32).min(max_h);
        if crop_w == 0 || crop_h == 0 {
            return None;
        }
        let mut rgba = Vec::with_capacity((crop_w * crop_h * 4) as usize);
        let src_stride = (self.width * 4) as usize;
        let row_bytes = (crop_w * 4) as usize;
        for row in 0..crop_h {
            let off = ((rel_y + row) as usize) * src_stride + (rel_x * 4) as usize;
            rgba.extend_from_slice(&self.rgba[off..off + row_bytes]);
        }
        Some(RawFrame {
            width: crop_w,
            height: crop_h,
            rgba,
            bounds: PhysicalRect {
                x: self.bounds.x + rel_x as i32,
                y: self.bounds.y + rel_y as i32,
                width: crop_w as i32,
                height: crop_h as i32,
            },
            captured_at_ms: self.captured_at_ms,
            capture_latency_us: self.capture_latency_us,
        })
    }
}

/// Trait implemented by native OS screen capture backends.
pub trait CaptureBackend: Send + Sync {
    /// Lists all attached monitors with physical pixel bounds and HiDPI scale factors.
    fn enumerate_monitors(&self) -> Result<Vec<MonitorInfo>, CaptureError>;

    /// Builds a fresh `CoordinateMapper` from live display topology.
    fn build_coordinate_mapper(&self) -> Result<CoordinateMapper, CaptureError> {
        let monitors = self.enumerate_monitors()?;
        Ok(CoordinateMapper::new(monitors)?)
    }

    /// Captures a single monitor by index into an ephemeral RAM `RawFrame`.
    fn capture_monitor(&self, monitor_index: usize) -> Result<RawFrame, CaptureError>;

    /// Captures the primary display into an ephemeral RAM `RawFrame`.
    fn capture_primary(&self) -> Result<RawFrame, CaptureError> {
        let monitors = self.enumerate_monitors()?;
        let idx = monitors.iter().position(|m| m.is_primary).unwrap_or(0);
        self.capture_monitor(idx)
    }

    /// Low-wait continuous streaming capture: returns `CaptureOutcome::Unchanged` on
    /// `DXGI_ERROR_WAIT_TIMEOUT` without performing redundant GPU-to-CPU staging copies.
    fn capture_monitor_if_changed(
        &self,
        monitor_index: usize,
        _timeout_ms: u32,
    ) -> Result<CaptureOutcome, CaptureError> {
        self.capture_monitor(monitor_index).map(CaptureOutcome::Frame)
    }

    fn capture_primary_if_changed(
        &self,
        timeout_ms: u32,
    ) -> Result<CaptureOutcome, CaptureError> {
        let monitors = self.enumerate_monitors()?;
        let idx = monitors.iter().position(|m| m.is_primary).unwrap_or(0);
        self.capture_monitor_if_changed(idx, timeout_ms)
    }

    /// Captures a full-resolution cropped ROI around small UI targets for precise grounding.
    fn capture_roi_highres(
        &self,
        monitor_index: usize,
        roi: NormalizedRect,
    ) -> Result<RawFrame, CaptureError> {
        let mut full = self.capture_monitor(monitor_index)?;
        let mut mapper = self.build_coordinate_mapper()?;
        let _ = mapper.set_active_monitor(Some(monitor_index));
        let phys = mapper.rect_to_physical(roi);
        let cropped = full
            .crop_physical(phys)
            .ok_or_else(|| CaptureError::Platform("empty high-res ROI crop".into()))?;
        full.wipe();
        Ok(cropped)
    }

    /// Returns the currently active capture strategy.
    fn active_backend_kind(&self) -> CaptureBackendKind {
        CaptureBackendKind::PlatformNative
    }

    /// Escalates capture backend automatically if `WDA_EXCLUDEFROMCAPTURE` leaks overlay pixels
    /// under a specific GPU driver (`DXGI` -> `WGC` -> `BitBlt`).
    fn escalate_on_overlay_leak(&self) -> CaptureBackendKind {
        self.active_backend_kind()
    }

    /// Marks a native window handle (HWND / NSWindow) so the OS compositor excludes
    /// Pilot Zero's own HUD/pill from screen captures.
    fn exclude_window_from_capture(&self, raw_window_handle: isize) -> Result<(), CaptureError> {
        self.set_window_capture_excluded(raw_window_handle, true)
    }

    /// Toggles OS compositor capture exclusion on a window handle (`WDA_EXCLUDEFROMCAPTURE`
    /// when `excluded == true`, `WDA_NONE` when `excluded == false` for Screen-Record Mode).
    fn set_window_capture_excluded(
        &self,
        raw_window_handle: isize,
        excluded: bool,
    ) -> Result<(), CaptureError>;
}

/// Enables Per-Monitor V2 DPI awareness on Windows so DXGI physical pixels,
/// UIA rects, and Win32 `SendInput` never drift across mixed-DPI monitors.
pub fn enable_per_monitor_v2_dpi() -> bool {
    platform::enable_per_monitor_v2_dpi()
}

/// Returns `true` when the calling process/thread runs with Per-Monitor V2 DPI awareness.
pub fn is_per_monitor_v2_dpi() -> bool {
    platform::is_per_monitor_v2_dpi()
}

/// Creates the platform-native capture backend.
pub fn default_capture_backend() -> Box<dyn CaptureBackend> {
    platform::create_backend()
}

pub(crate) fn now_unix_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
