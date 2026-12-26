//! Normalized coordinate space (`[0, 1000]` integers and `[0.0, 1.0]` floats)
//! mapped deterministically onto multi-monitor HiDPI physical pixels.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Upper bound of the canonical integer normalized coordinate space.
pub const NORMALIZED_MAX: u16 = 1000;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum CoordinateError {
    #[error("normalized coordinate out of range [0, {NORMALIZED_MAX}]: ({x}, {y})")]
    OutOfRange { x: u16, y: u16 },
    #[error("no monitors registered in coordinate mapper")]
    NoMonitors,
    #[error("invalid virtual desktop dimensions: {width}x{height}")]
    InvalidDimensions { width: i32, height: i32 },
    #[error("invalid DPI scale factor: {0}")]
    InvalidScale(String),
}

/// Canonical normalized coordinate in `[0, 1000] x [0, 1000]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NormalizedPoint {
    pub x: u16,
    pub y: u16,
}

impl NormalizedPoint {
    pub fn new(x: u16, y: u16) -> Result<Self, CoordinateError> {
        if x > NORMALIZED_MAX || y > NORMALIZED_MAX {
            return Err(CoordinateError::OutOfRange { x, y });
        }
        Ok(Self { x, y })
    }

    pub fn clamped(x: i32, y: i32) -> Self {
        Self {
            x: x.clamp(0, NORMALIZED_MAX as i32) as u16,
            y: y.clamp(0, NORMALIZED_MAX as i32) as u16,
        }
    }

    pub fn from_unit_float(nx: f64, ny: f64) -> Self {
        let x = (nx.clamp(0.0, 1.0) * NORMALIZED_MAX as f64).round() as u16;
        let y = (ny.clamp(0.0, 1.0) * NORMALIZED_MAX as f64).round() as u16;
        Self { x, y }
    }

    pub fn to_unit_float(self) -> (f64, f64) {
        (
            self.x as f64 / NORMALIZED_MAX as f64,
            self.y as f64 / NORMALIZED_MAX as f64,
        )
    }
}

/// Canonical normalized bounding box in `[0, 1000]` space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NormalizedRect {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

impl NormalizedRect {
    pub fn new(x: u16, y: u16, width: u16, height: u16) -> Result<Self, CoordinateError> {
        if x > NORMALIZED_MAX || y > NORMALIZED_MAX {
            return Err(CoordinateError::OutOfRange { x, y });
        }
        let max_w = NORMALIZED_MAX.saturating_sub(x);
        let max_h = NORMALIZED_MAX.saturating_sub(y);
        Ok(Self {
            x,
            y,
            width: width.min(max_w),
            height: height.min(max_h),
        })
    }

    pub fn from_unit_floats(x: f64, y: f64, w: f64, h: f64) -> Self {
        let cx = x.clamp(0.0, 1.0);
        let cy = y.clamp(0.0, 1.0);
        let cw = w.clamp(0.0, 1.0 - cx);
        let ch = h.clamp(0.0, 1.0 - cy);
        Self {
            x: (cx * NORMALIZED_MAX as f64).round() as u16,
            y: (cy * NORMALIZED_MAX as f64).round() as u16,
            width: (cw * NORMALIZED_MAX as f64).round() as u16,
            height: (ch * NORMALIZED_MAX as f64).round() as u16,
        }
    }

    pub fn center(self) -> NormalizedPoint {
        NormalizedPoint {
            x: self.x.saturating_add(self.width / 2).min(NORMALIZED_MAX),
            y: self.y.saturating_add(self.height / 2).min(NORMALIZED_MAX),
        }
    }

    pub fn to_unit_floats(self) -> (f64, f64, f64, f64) {
        let d = NORMALIZED_MAX as f64;
        (
            self.x as f64 / d,
            self.y as f64 / d,
            self.width as f64 / d,
            self.height as f64 / d,
        )
    }

    pub fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }
}

/// Physical pixel coordinate in the OS virtual desktop (may be negative on left/above monitors).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PhysicalPoint {
    pub x: i32,
    pub y: i32,
}

/// Physical pixel rectangle in the OS virtual desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PhysicalRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl PhysicalRect {
    pub fn right(self) -> i32 {
        self.x + self.width
    }

    pub fn bottom(self) -> i32 {
        self.y + self.height
    }

    pub fn contains_point(self, p: PhysicalPoint) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }
}

/// Describes a single physical display attached to the system.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub id: String,
    pub name: String,
    pub is_primary: bool,
    /// Physical bounds inside the OS virtual desktop coordinate space.
    pub bounds: PhysicalRect,
    /// HiDPI scale factor (e.g., 1.0, 1.25, 1.5, 2.0).
    pub scale_factor: f64,
}

/// Converts strictly between canonical normalized `[0, 1000]` coordinates and
/// multi-monitor HiDPI physical desktop coordinates.
#[derive(Debug, Clone)]
pub struct CoordinateMapper {
    monitors: Vec<MonitorInfo>,
    virtual_bounds: PhysicalRect,
    active_monitor_index: Option<usize>,
}

impl CoordinateMapper {
    pub fn new(monitors: Vec<MonitorInfo>) -> Result<Self, CoordinateError> {
        if monitors.is_empty() {
            return Err(CoordinateError::NoMonitors);
        }
        for m in &monitors {
            if m.bounds.width <= 0 || m.bounds.height <= 0 {
                return Err(CoordinateError::InvalidDimensions {
                    width: m.bounds.width,
                    height: m.bounds.height,
                });
            }
            if !m.scale_factor.is_finite() || m.scale_factor <= 0.0 {
                return Err(CoordinateError::InvalidScale(m.scale_factor.to_string()));
            }
        }

        let min_x = monitors.iter().map(|m| m.bounds.x).min().unwrap_or(0);
        let min_y = monitors.iter().map(|m| m.bounds.y).min().unwrap_or(0);
        let max_x = monitors.iter().map(|m| m.bounds.right()).max().unwrap_or(0);
        let max_y = monitors.iter().map(|m| m.bounds.bottom()).max().unwrap_or(0);

        let virtual_bounds = PhysicalRect {
            x: min_x,
            y: min_y,
            width: max_x - min_x,
            height: max_y - min_y,
        };

        let primary_idx = monitors.iter().position(|m| m.is_primary).or(Some(0));

        Ok(Self {
            monitors,
            virtual_bounds,
            active_monitor_index: primary_idx,
        })
    }

    pub fn single_monitor(width: i32, height: i32, scale_factor: f64) -> Result<Self, CoordinateError> {
        Self::new(vec![MonitorInfo {
            id: "primary".to_string(),
            name: "Primary Display".to_string(),
            is_primary: true,
            bounds: PhysicalRect {
                x: 0,
                y: 0,
                width,
                height,
            },
            scale_factor,
        }])
    }

    pub fn monitors(&self) -> &[MonitorInfo] {
        &self.monitors
    }

    pub fn virtual_bounds(&self) -> PhysicalRect {
        self.virtual_bounds
    }

    pub fn set_active_monitor(&mut self, index: Option<usize>) -> bool {
        match index {
            None => {
                self.active_monitor_index = None;
                true
            }
            Some(i) if i < self.monitors.len() => {
                self.active_monitor_index = Some(i);
                true
            }
            Some(_) => false,
        }
    }

    /// Reference bounds used for normalization: the active monitor if selected,
    /// otherwise the full virtual desktop rectangle.
    pub fn reference_bounds(&self) -> PhysicalRect {
        if let Some(idx) = self.active_monitor_index {
            if let Some(m) = self.monitors.get(idx) {
                return m.bounds;
            }
        }
        self.virtual_bounds
    }

    /// Converts a normalized `[0, 1000]` point to physical virtual desktop pixels.
    pub fn to_physical(&self, pt: NormalizedPoint) -> PhysicalPoint {
        let b = self.reference_bounds();
        let max_dx = (b.width - 1).max(0) as f64;
        let max_dy = (b.height - 1).max(0) as f64;
        let (nx, ny) = pt.to_unit_float();
        PhysicalPoint {
            x: b.x + (nx * max_dx).round() as i32,
            y: b.y + (ny * max_dy).round() as i32,
        }
    }

    /// Converts a physical desktop pixel coordinate into normalized `[0, 1000]` space.
    pub fn to_normalized(&self, pt: PhysicalPoint) -> NormalizedPoint {
        let b = self.reference_bounds();
        let denom_x = (b.width - 1).max(1) as f64;
        let denom_y = (b.height - 1).max(1) as f64;
        let nx = (pt.x - b.x) as f64 / denom_x;
        let ny = (pt.y - b.y) as f64 / denom_y;
        NormalizedPoint::from_unit_float(nx, ny)
    }

    /// Converts a physical pixel rectangle (e.g. from UIAutomation/AXUIElement)
    /// into a normalized `[0, 1000]` rectangle relative to reference bounds.
    pub fn rect_to_normalized(&self, rect: PhysicalRect) -> NormalizedRect {
        let b = self.reference_bounds();
        let bw = b.width.max(1) as f64;
        let bh = b.height.max(1) as f64;
        let nx = (rect.x - b.x) as f64 / bw;
        let ny = (rect.y - b.y) as f64 / bh;
        let nw = rect.width.max(0) as f64 / bw;
        let nh = rect.height.max(0) as f64 / bh;
        NormalizedRect::from_unit_floats(nx, ny, nw, nh)
    }

    /// Converts a normalized rectangle to physical desktop pixel bounds.
    pub fn rect_to_physical(&self, rect: NormalizedRect) -> PhysicalRect {
        let b = self.reference_bounds();
        let (nx, ny, nw, nh) = rect.to_unit_floats();
        PhysicalRect {
            x: b.x + (nx * b.width as f64).round() as i32,
            y: b.y + (ny * b.height as f64).round() as i32,
            width: (nw * b.width as f64).round() as i32,
            height: (nh * b.height as f64).round() as i32,
        }
    }

    /// Converts a physical virtual desktop coordinate into Win32 `SendInput`
    /// absolute virtual-desk coordinate space `[0, 65535]`.
    pub fn to_win32_virtual_absolute(&self, pt: PhysicalPoint) -> (i32, i32) {
        let vb = self.virtual_bounds;
        let denom_x = (vb.width - 1).max(1) as f64;
        let denom_y = (vb.height - 1).max(1) as f64;
        let ax = (((pt.x - vb.x) as f64 / denom_x) * 65535.0).round() as i32;
        let ay = (((pt.y - vb.y) as f64 / denom_y) * 65535.0).round() as i32;
        (ax.clamp(0, 65535), ay.clamp(0, 65535))
    }

    /// Returns the DPI scale factor of the monitor containing the given physical point.
    pub fn scale_at(&self, pt: PhysicalPoint) -> f64 {
        self.monitors
            .iter()
            .find(|m| m.bounds.contains_point(pt))
            .map(|m| m.scale_factor)
            .unwrap_or(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_multi_monitor_negative_origin() {
        let mapper = CoordinateMapper::new(vec![
            MonitorInfo {
                id: "left".into(),
                name: "Left 4K".into(),
                is_primary: false,
                bounds: PhysicalRect {
                    x: -1920,
                    y: 0,
                    width: 1920,
                    height: 1080,
                },
                scale_factor: 1.5,
            },
            MonitorInfo {
                id: "primary".into(),
                name: "Primary QHD".into(),
                is_primary: true,
                bounds: PhysicalRect {
                    x: 0,
                    y: 0,
                    width: 2560,
                    height: 1440,
                },
                scale_factor: 1.25,
            },
        ])
        .unwrap();

        let p = NormalizedPoint::new(500, 500).unwrap();
        let phys = mapper.to_physical(p);
        assert_eq!(phys.x, 1280);
        assert_eq!(phys.y, 720);
        let back = mapper.to_normalized(phys);
        assert_eq!(back, p);

        // Win32 virtual absolute spans [-1920, 2559] => width 4480
        let (ax, ay) = mapper.to_win32_virtual_absolute(PhysicalPoint { x: -1920, y: 0 });
        assert_eq!((ax, ay), (0, 0));
        let (rx, ry) = mapper.to_win32_virtual_absolute(PhysicalPoint { x: 2559, y: 1439 });
        assert_eq!((rx, ry), (65535, 65535));
    }

    #[test]
    fn zero_drift_across_125_150_200_dpi_scales() {
        // Three mixed-DPI monitors spanning [-1920, 5760] horizontally.
        let monitors = vec![
            MonitorInfo {
                id: "m125".into(),
                name: "125% FHD".into(),
                is_primary: true,
                bounds: PhysicalRect {
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                },
                scale_factor: 1.25,
            },
            MonitorInfo {
                id: "m150".into(),
                name: "150% QHD".into(),
                is_primary: false,
                bounds: PhysicalRect {
                    x: 1920,
                    y: 0,
                    width: 2560,
                    height: 1440,
                },
                scale_factor: 1.5,
            },
            MonitorInfo {
                id: "m200".into(),
                name: "200% 4K".into(),
                is_primary: false,
                bounds: PhysicalRect {
                    x: -3840,
                    y: 0,
                    width: 3840,
                    height: 2160,
                },
                scale_factor: 2.0,
            },
        ];

        let mut mapper = CoordinateMapper::new(monitors).unwrap();

        for (idx, expected_scale) in [(0, 1.25), (1, 1.5), (2, 2.0)] {
            assert!(mapper.set_active_monitor(Some(idx)));
            let b = mapper.reference_bounds();

            // Verify DXGI physical == UIA rect -> Normalized -> HUD CSS logical -> SendInput.
            let sample_rect = PhysicalRect {
                x: b.x + b.width / 4,
                y: b.y + b.height / 4,
                width: b.width / 2,
                height: b.height / 2,
            };
            let norm_rect = mapper.rect_to_normalized(sample_rect);
            let phys_back = mapper.rect_to_physical(norm_rect);
            assert!((phys_back.x - sample_rect.x).abs() <= 2);
            assert!((phys_back.y - sample_rect.y).abs() <= 2);

            // CSS logical pixels divide physical offset by monitor DPI scale factor.
            let center_phys = mapper.to_physical(norm_rect.center());
            let scale = mapper.scale_at(center_phys);
            assert!((scale - expected_scale).abs() < f64::EPSILON);
            let css_x = (center_phys.x - b.x) as f64 / scale;
            let css_y = (center_phys.y - b.y) as f64 / scale;
            let roundtrip_phys_x = b.x + (css_x * scale).round() as i32;
            let roundtrip_phys_y = b.y + (css_y * scale).round() as i32;
            assert_eq!(roundtrip_phys_x, center_phys.x);
            assert_eq!(roundtrip_phys_y, center_phys.y);

            // Win32 virtual desktop absolute mapping stays strictly inside [0, 65535].
            let (wx, wy) = mapper.to_win32_virtual_absolute(center_phys);
            assert!((0..=65535).contains(&wx));
            assert!((0..=65535).contains(&wy));
        }
    }
}
