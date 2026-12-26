//! Fast 64-bit perceptual difference hash (`dHash`) frame differ.
//! Drops static frames in sub-millisecond time without allocations.

use crate::RawFrame;
use serde::{Deserialize, Serialize};

/// 64-bit perceptual difference hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DHash(pub u64);

impl DHash {
    /// Computes the Hamming distance (0..=64) between two hashes.
    #[inline]
    pub fn hamming_distance(self, other: DHash) -> u32 {
        (self.0 ^ other.0).count_ones()
    }

    /// Computes a 64-bit dHash directly from tightly-packed RGBA8 bytes.
    /// Samples a 9x8 luma grid using box averaging to resist single-pixel jitter.
    pub fn from_rgba(rgba: &[u8], width: u32, height: u32) -> Self {
        if width < 9 || height < 8 || rgba.len() < (width as usize * height as usize * 4) {
            return DHash(0);
        }

        let w = width as usize;
        let h = height as usize;
        let mut grid = [0u32; 9 * 8];

        for gy in 0..8usize {
            let y0 = (gy * h) / 8;
            let y1 = (((gy + 1) * h) / 8).max(y0 + 1).min(h);
            for gx in 0..9usize {
                let x0 = (gx * w) / 9;
                let x1 = (((gx + 1) * w) / 9).max(x0 + 1).min(w);

                // Stride sampling inside large cells keeps 4K hashing under ~0.5ms.
                let step_y = ((y1 - y0) / 8).max(1);
                let step_x = ((x1 - x0) / 8).max(1);

                let mut sum: u64 = 0;
                let mut count: u64 = 0;
                let mut y = y0;
                while y < y1 {
                    let row_off = y * w * 4;
                    let mut x = x0;
                    while x < x1 {
                        let idx = row_off + x * 4;
                        let r = rgba[idx] as u64;
                        let g = rgba[idx + 1] as u64;
                        let b = rgba[idx + 2] as u64;
                        // Integer Rec.709-like luma approximation.
                        sum += (r * 54 + g * 183 + b * 19) >> 8;
                        count += 1;
                        x += step_x;
                    }
                    y += step_y;
                }
                grid[gy * 9 + gx] = sum.checked_div(count).unwrap_or(0) as u32;
            }
        }

        let mut hash = 0u64;
        let mut bit = 0u32;
        for gy in 0..8usize {
            for gx in 0..8usize {
                let left = grid[gy * 9 + gx];
                let right = grid[gy * 9 + gx + 1];
                if left > right {
                    hash |= 1u64 << bit;
                }
                bit += 1;
            }
        }
        DHash(hash)
    }

    pub fn from_frame(frame: &RawFrame) -> Self {
        Self::from_rgba(&frame.rgba, frame.width, frame.height)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiffResult {
    pub hash: DHash,
    pub distance: u32,
    pub changed: bool,
}

/// Stateful differ that drops static frames whose Hamming distance stays below threshold.
#[derive(Debug, Clone)]
pub struct DHashDiffer {
    last_hash: Option<DHash>,
    threshold: u32,
    total_frames: u64,
    dropped_frames: u64,
}

impl DHashDiffer {
    pub fn new(threshold: u32) -> Self {
        Self {
            last_hash: None,
            threshold: threshold.min(64),
            total_frames: 0,
            dropped_frames: 0,
        }
    }

    pub fn set_threshold(&mut self, threshold: u32) {
        self.threshold = threshold.min(64);
    }

    pub fn total_frames(&self) -> u64 {
        self.total_frames
    }

    pub fn dropped_frames(&self) -> u64 {
        self.dropped_frames
    }

    pub fn reset(&mut self) {
        self.last_hash = None;
    }

    pub fn evaluate(&mut self, frame: &RawFrame) -> DiffResult {
        let hash = DHash::from_frame(frame);
        self.total_frames += 1;
        match self.last_hash {
            None => {
                self.last_hash = Some(hash);
                DiffResult {
                    hash,
                    distance: 64,
                    changed: true,
                }
            }
            Some(prev) => {
                let distance = prev.hamming_distance(hash);
                let changed = distance >= self.threshold;
                if changed {
                    self.last_hash = Some(hash);
                } else {
                    self.dropped_frames += 1;
                }
                DiffResult {
                    hash,
                    distance,
                    changed,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pilotzero_core::PhysicalRect;

    fn solid_frame(r: u8, g: u8, b: u8) -> RawFrame {
        let width = 64u32;
        let height = 36u32;
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..(width * height) {
            rgba.extend_from_slice(&[r, g, b, 255]);
        }
        RawFrame {
            width,
            height,
            rgba,
            bounds: PhysicalRect {
                x: 0,
                y: 0,
                width: width as i32,
                height: height as i32,
            },
            captured_at_ms: 0,
            capture_latency_us: 0,
        }
    }

    #[test]
    fn static_frames_dropped_changed_frames_kept() {
        let mut differ = DHashDiffer::new(4);
        let a = solid_frame(12, 12, 12);
        assert!(differ.evaluate(&a).changed);
        assert!(!differ.evaluate(&a).changed);
        assert_eq!(differ.dropped_frames(), 1);

        let mut b = solid_frame(12, 12, 12);
        // Paint high-contrast gradient on left half to flip multiple dHash bits
        for y in 0..b.height {
            for x in 0..b.width {
                let idx = ((y * b.width + x) * 4) as usize;
                let v = if (x / 8 + y / 8) % 2 == 0 { 250 } else { 5 };
                b.rgba[idx] = v;
                b.rgba[idx + 1] = v;
                b.rgba[idx + 2] = v;
            }
        }
        assert!(differ.evaluate(&b).changed);
    }
}
