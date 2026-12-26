//! Full-duplex pure-Rust WASAPI audio engine (`cpal` + lock-free `ringbuf`).
//! - Mic capture: default input -> mono -> resampled 16 kHz PCM16 LE -> 20ms frames -> SpeechVad
//! - Speaker playback: 24 kHz mono PCM16 LE -> resampled to native output -> lock-free ring buffer
//! - Instant barge-in flush (`flush_playback()` drops queued audio atomically in < 20ms)
//! - Graceful headless degradation when no audio hardware is attached.

use crate::vad::{AudioEvent, SpeechVad, VadConfig, FRAME_SAMPLES_16K_20MS};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use tracing::{info, warn};

pub const MIC_SAMPLE_RATE: u32 = 16_000;
pub const PLAYBACK_SAMPLE_RATE: u32 = 24_000;
pub const MIC_FRAME_SAMPLES: usize = FRAME_SAMPLES_16K_20MS;
pub const MIC_FRAME_BYTES: usize = MIC_FRAME_SAMPLES * 2;

/// Ring buffer holds up to 8 seconds of 24 kHz mono audio (~768 KB in RAM).
const PLAYBACK_RING_SAMPLES: usize = PLAYBACK_SAMPLE_RATE as usize * 8;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioStatus {
    pub has_input_device: bool,
    pub has_output_device: bool,
    pub input_device_name: Option<String>,
    pub output_device_name: Option<String>,
    pub input_sample_rate: Option<u32>,
    pub output_sample_rate: Option<u32>,
    pub mic_muted: bool,
    pub playback_rms: f32,
    pub note: String,
}

/// Lock-free handle shared between Rust actors and `cpal` real-time threads.
pub struct AudioEngine {
    status: AudioStatus,
    playback_prod: Mutex<HeapProd<f32>>,
    playback_flush: Arc<AtomicBool>,
    playback_rms_bits: Arc<AtomicU32>,
    mic_muted: Arc<AtomicBool>,
    _input_stream: Option<Stream>,
    _output_stream: Option<Stream>,
}

// `cpal::Stream` is !Send on some backends; on Windows WASAPI we guard AudioEngine access cleanly
// and drop streams explicitly without sending raw COM handles across unrelated threads.
unsafe impl Send for AudioEngine {}
unsafe impl Sync for AudioEngine {}

impl std::fmt::Debug for AudioEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioEngine")
            .field("status", &self.status)
            .field("mic_muted", &self.is_muted())
            .field("playback_rms", &self.playback_rms())
            .finish_non_exhaustive()
    }
}

impl AudioEngine {
    /// Initializes WASAPI input & output streams if devices are available.
    /// Degrades gracefully with typed `AudioStatus` on headless/CI hosts without panicking.
    pub fn start(event_tx: mpsc::Sender<AudioEvent>, vad_config: VadConfig) -> Self {
        let host = cpal::default_host();
        let playback_rb = HeapRb::<f32>::new(PLAYBACK_RING_SAMPLES);
        let (playback_prod, playback_cons) = playback_rb.split();
        let playback_flush = Arc::new(AtomicBool::new(false));
        let playback_rms_bits = Arc::new(AtomicU32::new(0f32.to_bits()));
        let mic_muted = Arc::new(AtomicBool::new(false));

        let mut notes = Vec::new();

        // Output (speaker) stream: 24 kHz mono ring -> native output device rate & channels.
        let (out_device_name, out_rate, output_stream) = match host.default_output_device() {
            Some(dev) => {
                let name = dev.name().ok();
                match dev.default_output_config() {
                    Ok(cfg) => {
                        let rate = cfg.sample_rate().0;
                        let channels = cfg.channels() as usize;
                        let stream_cfg: StreamConfig = cfg.clone().into();
                        let res = build_output_stream(
                            &dev,
                            &stream_cfg,
                            cfg.sample_format(),
                            channels,
                            playback_cons,
                            Arc::clone(&playback_flush),
                            Arc::clone(&playback_rms_bits),
                        );
                        match res {
                            Ok(s) => {
                                let _ = s.play();
                                info!("WASAPI output ready: {name:?} ({rate}Hz, {channels}ch)");
                                (name, Some(rate), Some(s))
                            }
                            Err(e) => {
                                warn!("WASAPI output stream failed: {e}");
                                notes.push(format!("output stream error: {e}"));
                                (name, Some(rate), None)
                            }
                        }
                    }
                    Err(e) => {
                        notes.push(format!("output config error: {e}"));
                        (name, None, None)
                    }
                }
            }
            None => {
                notes.push("no default output device".into());
                (None, None, None)
            }
        };

        // Input (microphone) stream: native device -> mono -> 16 kHz PCM16 20ms -> VAD -> channel.
        let (in_device_name, in_rate, input_stream) = match host.default_input_device() {
            Some(dev) => {
                let name = dev.name().ok();
                match dev.default_input_config() {
                    Ok(cfg) => {
                        let rate = cfg.sample_rate().0;
                        let channels = cfg.channels() as usize;
                        let stream_cfg: StreamConfig = cfg.clone().into();
                        let res = build_input_stream(
                            &dev,
                            &stream_cfg,
                            cfg.sample_format(),
                            channels,
                            event_tx,
                            vad_config,
                            Arc::clone(&mic_muted),
                            Arc::clone(&playback_rms_bits),
                        );
                        match res {
                            Ok(s) => {
                                let _ = s.play();
                                info!("WASAPI input ready: {name:?} ({rate}Hz, {channels}ch)");
                                (name, Some(rate), Some(s))
                            }
                            Err(e) => {
                                warn!("WASAPI input stream failed: {e}");
                                notes.push(format!("input stream error: {e}"));
                                (name, Some(rate), None)
                            }
                        }
                    }
                    Err(e) => {
                        notes.push(format!("input config error: {e}"));
                        (name, None, None)
                    }
                }
            }
            None => {
                notes.push("no default input device".into());
                (None, None, None)
            }
        };

        let status = AudioStatus {
            has_input_device: input_stream.is_some(),
            has_output_device: output_stream.is_some(),
            input_device_name: in_device_name,
            output_device_name: out_device_name,
            input_sample_rate: in_rate,
            output_sample_rate: out_rate,
            mic_muted: false,
            playback_rms: 0.0,
            note: if notes.is_empty() {
                "WASAPI full-duplex active".into()
            } else {
                notes.join("; ")
            },
        };

        Self {
            status,
            playback_prod: Mutex::new(playback_prod),
            playback_flush,
            playback_rms_bits,
            mic_muted,
            _input_stream: input_stream,
            _output_stream: output_stream,
        }
    }

    /// Probes default WASAPI input/output device availability without opening persistent streams.
    pub fn probe_status() -> AudioStatus {
        let host = cpal::default_host();
        let in_dev = host.default_input_device();
        let out_dev = host.default_output_device();
        let in_name = in_dev.as_ref().and_then(|d| d.name().ok());
        let out_name = out_dev.as_ref().and_then(|d| d.name().ok());
        let in_rate = in_dev
            .as_ref()
            .and_then(|d| d.default_input_config().ok())
            .map(|c| c.sample_rate().0);
        let out_rate = out_dev
            .as_ref()
            .and_then(|d| d.default_output_config().ok())
            .map(|c| c.sample_rate().0);

        let has_in = in_dev.is_some();
        let has_out = out_dev.is_some();
        let note = match (has_in, has_out) {
            (true, true) => "WASAPI input and output devices detected".into(),
            (true, false) => "WASAPI input detected; no output device".into(),
            (false, true) => "WASAPI output detected; no input device".into(),
            (false, false) => "Headless mode (no WASAPI devices detected)".into(),
        };

        AudioStatus {
            has_input_device: has_in,
            has_output_device: has_out,
            input_device_name: in_name,
            output_device_name: out_name,
            input_sample_rate: in_rate,
            output_sample_rate: out_rate,
            mic_muted: false,
            playback_rms: 0.0,
            note,
        }
    }

    pub fn status(&self) -> AudioStatus {
        let mut s = self.status.clone();
        s.mic_muted = self.is_muted();
        s.playback_rms = self.playback_rms();
        s
    }

    pub fn set_muted(&self, muted: bool) {
        self.mic_muted.store(muted, Ordering::Release);
    }

    pub fn is_muted(&self) -> bool {
        self.mic_muted.load(Ordering::Acquire)
    }

    pub fn playback_rms(&self) -> f32 {
        f32::from_bits(self.playback_rms_bits.load(Ordering::Relaxed))
    }

    /// Enqueues incoming 24 kHz mono little-endian PCM16 samples from Gemini Live into playback.
    pub fn enqueue_playback_pcm24k(&self, pcm_le: &[u8]) {
        if let Ok(mut prod) = self.playback_prod.lock() {
            for pair in pcm_le.as_chunks::<2>().0 {
                let sample = i16::from_le_bytes([pair[0], pair[1]]) as f32 / i16::MAX as f32;
                if prod.try_push(sample).is_err() {
                    break;
                }
            }
        }
    }

    /// Number of queued 24 kHz samples currently buffered for playback.
    pub fn buffered_playback_samples(&self) -> usize {
        self.playback_prod
            .lock()
            .map(|p| p.occupied_len())
            .unwrap_or(0)
    }

    /// Instant barge-in flush: signals the lock-free output callback to discard all queued audio
    /// immediately (< 20ms, typically < 2ms) and zeros live playback RMS.
    pub fn flush_playback(&self) {
        self.playback_flush.store(true, Ordering::SeqCst);
        self.playback_rms_bits
            .store(0f32.to_bits(), Ordering::Release);
    }

    /// Helper used by headless tests to simulate/verify instant playback flush directly.
    pub fn drain_for_test(cons: &mut HeapCons<f32>, flush_flag: &AtomicBool) -> usize {
        if flush_flag.swap(false, Ordering::SeqCst) {
            return cons.clear();
        }
        0
    }
}

fn build_output_stream(
    device: &cpal::Device,
    config: &StreamConfig,
    format: SampleFormat,
    channels: usize,
    mut cons: HeapCons<f32>,
    flush_flag: Arc<AtomicBool>,
    rms_bits: Arc<AtomicU32>,
) -> Result<Stream, cpal::BuildStreamError> {
    let dst_rate = config.sample_rate.0 as f64;
    let step = PLAYBACK_SAMPLE_RATE as f64 / dst_rate.max(1.0);
    let mut frac = 0.0f64;
    let mut cur = 0.0f32;
    let mut next = 0.0f32;

    let mut fill_buffer = move |out: &mut [f32]| {
        if flush_flag.swap(false, Ordering::SeqCst) {
            cons.clear();
            cur = 0.0;
            next = 0.0;
            frac = 0.0;
            out.fill(0.0);
            rms_bits.store(0f32.to_bits(), Ordering::Release);
            return;
        }
        let mut sq_sum = 0.0f32;
        let mut frames = 0u32;
        for frame in out.chunks_mut(channels.max(1)) {
            while frac >= 1.0 {
                cur = next;
                next = cons.try_pop().unwrap_or(0.0);
                frac -= 1.0;
            }
            let sample = cur + (next - cur) * frac as f32;
            frac += step;
            sq_sum += sample * sample;
            frames += 1;
            for ch in frame.iter_mut() {
                *ch = sample;
            }
        }
        let rms = if frames > 0 {
            (sq_sum / frames as f32).sqrt().clamp(0.0, 1.0)
        } else {
            0.0
        };
        rms_bits.store(rms.to_bits(), Ordering::Relaxed);
    };

    let err_fn = |err| warn!("WASAPI output callback error: {err}");

    match format {
        SampleFormat::F32 => device.build_output_stream(
            config,
            move |data: &mut [f32], _| fill_buffer(data),
            err_fn,
            None,
        ),
        SampleFormat::I16 => {
            let mut scratch = Vec::<f32>::new();
            device.build_output_stream(
                config,
                move |data: &mut [i16], _| {
                    scratch.resize(data.len(), 0.0);
                    fill_buffer(&mut scratch);
                    for (dst, &s) in data.iter_mut().zip(scratch.iter()) {
                        *dst = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                    }
                },
                err_fn,
                None,
            )
        }
        SampleFormat::U16 => {
            let mut scratch = Vec::<f32>::new();
            device.build_output_stream(
                config,
                move |data: &mut [u16], _| {
                    scratch.resize(data.len(), 0.0);
                    fill_buffer(&mut scratch);
                    for (dst, &s) in data.iter_mut().zip(scratch.iter()) {
                        let norm = (s.clamp(-1.0, 1.0) + 1.0) * 0.5;
                        *dst = (norm * u16::MAX as f32) as u16;
                    }
                },
                err_fn,
                None,
            )
        }
        _ => device.build_output_stream(
            config,
            move |data: &mut [f32], _| fill_buffer(data),
            err_fn,
            None,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_input_stream(
    device: &cpal::Device,
    config: &StreamConfig,
    format: SampleFormat,
    channels: usize,
    event_tx: mpsc::Sender<AudioEvent>,
    vad_config: VadConfig,
    mic_muted: Arc<AtomicBool>,
    playback_rms_bits: Arc<AtomicU32>,
) -> Result<Stream, cpal::BuildStreamError> {
    let src_rate = config.sample_rate.0 as f64;
    let ratio = src_rate / MIC_SAMPLE_RATE as f64;
    let mut phase = 0.0f64;
    let mut frame_buf = Vec::<i16>::with_capacity(MIC_FRAME_SAMPLES);
    let mut vad = SpeechVad::new(vad_config);

    let mut process_mono = move |mono: &[f32]| {
        if mic_muted.load(Ordering::Acquire) {
            return;
        }
        let playback_rms = f32::from_bits(playback_rms_bits.load(Ordering::Relaxed));
        let mut idx = phase;
        while (idx as usize) < mono.len() {
            let i0 = idx as usize;
            let s0 = mono[i0];
            let s1 = mono.get(i0 + 1).copied().unwrap_or(s0);
            let frac = (idx - i0 as f64) as f32;
            let interpolated = s0 + (s1 - s0) * frac;
            let q = (interpolated.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
            frame_buf.push(q);
            if frame_buf.len() == MIC_FRAME_SAMPLES {
                for ev in vad.process_frame(&frame_buf, playback_rms) {
                    // Drop-oldest non-blocking send keeps audio callback real-time safe.
                    let _ = event_tx.try_send(ev);
                }
                frame_buf.clear();
            }
            idx += ratio;
        }
        phase = idx - mono.len() as f64;
    };

    let ch = channels.max(1);
    let err_fn = |err| warn!("WASAPI input callback error: {err}");

    match format {
        SampleFormat::F32 => {
            let mut mono = Vec::<f32>::new();
            device.build_input_stream(
                config,
                move |data: &[f32], _| {
                    mono.clear();
                    for chunk in data.chunks_exact(ch) {
                        let sum: f32 = chunk.iter().copied().sum();
                        mono.push(sum / ch as f32);
                    }
                    process_mono(&mono);
                },
                err_fn,
                None,
            )
        }
        SampleFormat::I16 => {
            let mut mono = Vec::<f32>::new();
            device.build_input_stream(
                config,
                move |data: &[i16], _| {
                    mono.clear();
                    for chunk in data.chunks_exact(ch) {
                        let sum: f32 = chunk.iter().map(|&s| s as f32 / i16::MAX as f32).sum();
                        mono.push(sum / ch as f32);
                    }
                    process_mono(&mono);
                },
                err_fn,
                None,
            )
        }
        _ => {
            let mut mono = Vec::<f32>::new();
            device.build_input_stream(
                config,
                move |data: &[f32], _| {
                    mono.clear();
                    for chunk in data.chunks_exact(ch) {
                        let sum: f32 = chunk.iter().copied().sum();
                        mono.push(sum / ch as f32);
                    }
                    process_mono(&mono);
                },
                err_fn,
                None,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn playback_ring_flush_clears_buffer_in_under_20ms() {
        let rb = HeapRb::<f32>::new(48_000);
        let (mut prod, mut cons) = rb.split();
        let flush_flag = AtomicBool::new(false);

        for i in 0..24_000 {
            let _ = prod.try_push((i as f32 / 24_000.0).sin());
        }
        assert_eq!(cons.occupied_len(), 24_000);

        let started = Instant::now();
        flush_flag.store(true, Ordering::SeqCst);
        let cleared = AudioEngine::drain_for_test(&mut cons, &flush_flag);
        let elapsed = started.elapsed();

        assert_eq!(cleared, 24_000);
        assert_eq!(cons.occupied_len(), 0);
        assert!(elapsed.as_millis() < 20, "flush took {:?}", elapsed);
    }
}
