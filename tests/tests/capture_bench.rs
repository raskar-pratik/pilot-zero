//! Real-world Windows capture pipeline latency benchmark:
//! measures Per-Monitor V2 DPI setup + native screen capture (DXGI/WGC/BitBlt)
//! + SIMD 1280x720 downscale + 64-bit dHash + SIMD JPEG encoding (quality 72).
//!
//! Release gate: post-capture total < 10ms and 720p JPEG size < 75 KB.

use pilotzero_capture::{
    default_capture_backend, enable_per_monitor_v2_dpi, encode_frame_jpeg, DHashDiffer,
    EncodeOptions, RawFrame, LIVE_MAX_HEIGHT, LIVE_MAX_WIDTH,
};
use pilotzero_core::PhysicalRect;
use std::time::Instant;

fn realistic_desktop_frame(width: u32, height: u32) -> RawFrame {
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let idx = ((y * width + x) * 4) as usize;
            let (r, g, b) = if y < 44 {
                // Title bar / chrome
                (18, 22, 32)
            } else if x < 240 {
                // Sidebar with subtle horizontal item stripes
                if (y % 40) < 20 && x > 20 && x < 200 {
                    (40, 48, 68)
                } else {
                    (22, 26, 36)
                }
            } else if y > 90 && y < height - 60 && x > 280 && x < width - 48 {
                // Main workspace card with clean text-like bands
                if (y % 28) < 4 && x > 320 && x < width - 180 {
                    (190, 200, 215)
                } else {
                    (28, 33, 46)
                }
            } else {
                // Neutral background
                (14, 17, 24)
            };
            rgba[idx] = r;
            rgba[idx + 1] = g;
            rgba[idx + 2] = b;
            rgba[idx + 3] = 255;
        }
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

fn bench_post_capture(label: &str, frame: &RawFrame, iterations: usize) {
    let mut differ = DHashDiffer::new(5);
    let mut hash_us = Vec::with_capacity(iterations);
    let mut enc_us = Vec::with_capacity(iterations);
    let mut jpeg_sizes = Vec::with_capacity(iterations);

    // Warm up SIMD resizer / encoder paths once.
    let _ = differ.evaluate(frame);
    let _ = encode_frame_jpeg(frame, EncodeOptions::default()).expect("warmup encode succeeds");

    for _ in 0..iterations {
        let t0 = Instant::now();
        let _diff = differ.evaluate(frame);
        let t1 = Instant::now();
        let encoded = encode_frame_jpeg(frame, EncodeOptions::default()).expect("JPEG encode ok");
        let t2 = Instant::now();
        assert!(encoded.width <= LIVE_MAX_WIDTH);
        assert!(encoded.height <= LIVE_MAX_HEIGHT);
        hash_us.push(t1.duration_since(t0).as_micros() as u64);
        enc_us.push(t2.duration_since(t1).as_micros() as u64);
        jpeg_sizes.push(encoded.jpeg_bytes.len());
    }

    let avg = |v: &[u64]| -> f64 { v.iter().sum::<u64>() as f64 / v.len().max(1) as f64 / 1000.0 };
    let avg_hash = avg(&hash_us);
    let avg_enc = avg(&enc_us);
    let avg_total = avg_hash + avg_enc;
    let avg_kb = jpeg_sizes.iter().sum::<usize>() as f64 / jpeg_sizes.len().max(1) as f64 / 1024.0;

    println!(
        "{label} ({}x{} -> <=1280x720, n={iterations}): dhash avg={avg_hash:.2}ms | jpeg avg={avg_enc:.2}ms ({avg_kb:.1} KB) | post-capture total={avg_total:.2}ms",
        frame.width, frame.height,
    );

    #[cfg(not(debug_assertions))]
    {
        assert!(
            avg_total < 10.0,
            "release post-capture latency {avg_total:.2}ms exceeded 10.0ms budget"
        );
        assert!(
            avg_kb < 75.0,
            "encoded 720p JPEG size {avg_kb:.1} KB exceeded 75.0 KB budget"
        );
    }
}

#[test]
fn benchmark_capture_dhash_jpeg_pipeline() {
    let dpi_v2 = enable_per_monitor_v2_dpi();
    println!("DPI PerMonitorV2 active: {dpi_v2}");

    let backend = default_capture_backend();
    let monitors = match backend.enumerate_monitors() {
        Ok(m) => m,
        Err(e) => {
            println!("Live monitor enumeration unavailable: {e}");
            let synth = realistic_desktop_frame(1920, 1080);
            bench_post_capture("SYNTH_POST_CAPTURE_BENCH", &synth, 15);
            return;
        }
    };
    let primary = monitors.iter().find(|m| m.is_primary).unwrap_or(&monitors[0]);
    println!(
        "Monitor: {} ({}x{}, scale={:.2}, backend={:?})",
        primary.name,
        primary.bounds.width,
        primary.bounds.height,
        primary.scale_factor,
        backend.active_backend_kind()
    );

    // Warm-up frame initializes DXGI/WGC session.
    let _ = backend.capture_primary();

    let iterations = 10usize;
    let mut differ = DHashDiffer::new(5);
    let mut cap_us = Vec::with_capacity(iterations);
    let mut hash_us = Vec::with_capacity(iterations);
    let mut resize_us = Vec::with_capacity(iterations);
    let mut jpeg_us = Vec::with_capacity(iterations);
    let mut enc_us = Vec::with_capacity(iterations);
    let mut total_us = Vec::with_capacity(iterations);
    let mut jpeg_sizes = Vec::with_capacity(iterations);
    let mut live_failed: Option<String> = None;

    for _ in 0..iterations {
        let t0 = Instant::now();
        let frame = match backend.capture_primary() {
            Ok(f) => f,
            Err(e) => {
                live_failed = Some(e.to_string());
                break;
            }
        };
        let t1 = Instant::now();
        let _diff = differ.evaluate(&frame);
        let t2 = Instant::now();
        let encoded = encode_frame_jpeg(&frame, EncodeOptions::default()).expect("JPEG encode ok");
        let t3 = Instant::now();

        cap_us.push(t1.duration_since(t0).as_micros() as u64);
        hash_us.push(t2.duration_since(t1).as_micros() as u64);
        resize_us.push(encoded.resize_time_us);
        jpeg_us.push(encoded.jpeg_time_us);
        enc_us.push(t3.duration_since(t2).as_micros() as u64);
        total_us.push(t3.duration_since(t0).as_micros() as u64);
        jpeg_sizes.push(encoded.jpeg_bytes.len());
    }

    if let Some(err) = live_failed {
        println!(
            "Live capture skipped in this session (non-interactive desktop handle): {err}"
        );
        let w = primary.bounds.width.max(1280) as u32;
        let h = primary.bounds.height.max(720) as u32;
        let synth = realistic_desktop_frame(w, h);
        bench_post_capture("SYNTH_POST_CAPTURE_BENCH", &synth, 15);
        return;
    }

    let avg = |v: &[u64]| -> f64 { v.iter().sum::<u64>() as f64 / v.len().max(1) as f64 / 1000.0 };
    let min = |v: &[u64]| -> f64 { *v.iter().min().unwrap_or(&0) as f64 / 1000.0 };
    let max = |v: &[u64]| -> f64 { *v.iter().max().unwrap_or(&0) as f64 / 1000.0 };
    let avg_hash = avg(&hash_us);
    let avg_resize = avg(&resize_us);
    let avg_jpeg = avg(&jpeg_us);
    let avg_enc = avg(&enc_us);
    let avg_post = avg_hash + avg_enc;
    let avg_kb = jpeg_sizes.iter().sum::<usize>() as f64 / jpeg_sizes.len().max(1) as f64 / 1024.0;

    println!(
        "CAPTURE_BENCH (n={iterations}): capture avg={:.2}ms (min={:.2}, max={:.2}) | dhash avg={avg_hash:.2}ms | resize avg={avg_resize:.2}ms | jpeg avg={avg_jpeg:.2}ms ({avg_kb:.1} KB) | post-capture={avg_post:.2}ms | total avg={:.2}ms",
        avg(&cap_us),
        min(&cap_us),
        max(&cap_us),
        avg(&total_us),
    );

    #[cfg(not(debug_assertions))]
    {
        assert!(avg_post < 10.0, "post-capture {avg_post:.2}ms exceeded 10ms budget");
        assert!(avg_kb < 75.0, "720p JPEG {avg_kb:.1} KB exceeded 75 KB budget");
    }
}
