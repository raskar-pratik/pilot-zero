//! Pure-Rust low-latency 20ms frame Voice Activity Detector (300Hz–3400Hz speech band)
//! with adaptive noise floor, zero-crossing rate check, 200ms pre-roll ring buffer,
//! >=500ms end-of-speech hangover (default 550ms), and live playback RMS anti-echo guard.

use std::collections::VecDeque;
use std::f32::consts::PI;

pub const FRAME_SAMPLES_16K_20MS: usize = 320;
pub const SAMPLE_RATE_16K: f32 = 16_000.0;

#[derive(Debug, Clone, PartialEq)]
pub enum AudioEvent {
    SpeechStart,
    /// Little-endian 16-bit mono PCM chunk at 16 kHz.
    Pcm16Chunk(Vec<u8>),
    SpeechEnd,
    BargeInTriggered,
    MicLevel(f32),
}

#[derive(Debug, Clone, Copy)]
pub struct VadConfig {
    /// Pre-roll ring buffer duration in ms (default 200ms = 10 frames).
    pub prefix_padding_ms: u32,
    /// Trailing silence required to close a turn (enforced >= 500ms, default 550ms).
    pub end_of_speech_silence_ms: u32,
    /// Minimum RMS speech-band threshold over noise floor.
    pub min_speech_rms: f32,
    /// Multiplier above adaptive noise floor required to trigger speech.
    pub noise_floor_multiplier: f32,
    /// While assistant audio plays above `echo_playback_rms_threshold`, mic speech-band RMS
    /// must exceed `playback_rms * barge_in_ratio` to avoid speaker self-interruption.
    pub echo_playback_rms_threshold: f32,
    pub barge_in_ratio: f32,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            prefix_padding_ms: 200,
            end_of_speech_silence_ms: 550,
            min_speech_rms: 0.014,
            noise_floor_multiplier: 2.6,
            echo_playback_rms_threshold: 0.015,
            barge_in_ratio: 2.2,
        }
    }
}

/// Simple 2nd-order RBJ biquad bandpass filter for the 300 Hz – 3400 Hz speech band.
#[derive(Debug, Clone, Copy)]
struct BiquadBandpass {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl BiquadBandpass {
    fn new(sample_rate: f32, f_low: f32, f_high: f32) -> Self {
        let f0 = (f_low * f_high).sqrt();
        let bw = (f_high - f_low).max(100.0);
        let q = (f0 / bw).max(0.2);
        let omega = 2.0 * PI * f0 / sample_rate;
        let alpha = omega.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: alpha / a0,
            b1: 0.0,
            b2: -alpha / a0,
            a1: (-2.0 * omega.cos()) / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

#[derive(Debug)]
pub struct SpeechVad {
    config: VadConfig,
    bandpass: BiquadBandpass,
    noise_floor: f32,
    speaking: bool,
    silence_ms: u32,
    preroll_frames: usize,
    preroll: VecDeque<Vec<i16>>,
}

impl SpeechVad {
    pub fn new(mut config: VadConfig) -> Self {
        // Hard invariant: never allow < 500ms end-of-speech hangover (avoids fragmented turns).
        config.end_of_speech_silence_ms = config.end_of_speech_silence_ms.max(500);
        let preroll_frames = (config.prefix_padding_ms / 20).max(1) as usize;
        Self {
            config,
            bandpass: BiquadBandpass::new(SAMPLE_RATE_16K, 300.0, 3400.0),
            noise_floor: 0.004,
            speaking: false,
            silence_ms: 0,
            preroll_frames,
            preroll: VecDeque::with_capacity(preroll_frames),
        }
    }

    pub fn is_speaking(&self) -> bool {
        self.speaking
    }

    pub fn reset(&mut self) {
        self.speaking = false;
        self.silence_ms = 0;
        self.preroll.clear();
    }

    /// Processes a single 20ms mono 16 kHz frame (320 samples) and returns emitted events.
    pub fn process_frame(&mut self, samples: &[i16], playback_rms: f32) -> Vec<AudioEvent> {
        let mut events = Vec::with_capacity(3);
        if samples.is_empty() {
            return events;
        }

        let mut raw_sq = 0.0f32;
        let mut band_sq = 0.0f32;
        let mut zcr_count = 0u32;
        let mut prev_sign = samples[0] >= 0;

        for &s in samples {
            let f = s as f32 / i16::MAX as f32;
            raw_sq += f * f;
            let bf = self.bandpass.process(f);
            band_sq += bf * bf;
            let sign = s >= 0;
            if sign != prev_sign {
                zcr_count += 1;
                prev_sign = sign;
            }
        }

        let n = samples.len() as f32;
        let raw_rms = (raw_sq / n).sqrt().clamp(0.0, 1.0);
        let band_rms = (band_sq / n).sqrt().clamp(0.0, 1.0);
        let zcr = zcr_count as f32 / n;

        events.push(AudioEvent::MicLevel(raw_rms));

        let assistant_speaking = playback_rms >= self.config.echo_playback_rms_threshold;
        let base_thresh = (self.noise_floor * self.config.noise_floor_multiplier)
            .max(self.config.min_speech_rms);
        let effective_thresh = if assistant_speaking {
            base_thresh.max(playback_rms * self.config.barge_in_ratio)
        } else {
            base_thresh
        };

        // Human speech ZCR sits well within [0.02, 0.45] on 20ms 16kHz frames.
        let speech_zcr_ok = (0.015..=0.52).contains(&zcr);
        let is_speech = band_rms >= effective_thresh && speech_zcr_ok;

        if !self.speaking {
            if is_speech {
                self.speaking = true;
                self.silence_ms = 0;
                if assistant_speaking {
                    events.push(AudioEvent::BargeInTriggered);
                }
                events.push(AudioEvent::SpeechStart);
                // Flush 200ms pre-roll so initial syllables are never clipped.
                for prev in self.preroll.drain(..) {
                    events.push(AudioEvent::Pcm16Chunk(i16_to_le_bytes(&prev)));
                }
                events.push(AudioEvent::Pcm16Chunk(i16_to_le_bytes(samples)));
            } else {
                // Slow adaptive noise floor update strictly during silence.
                if !assistant_speaking {
                    self.noise_floor = (self.noise_floor * 0.96 + band_rms * 0.04).clamp(0.002, 0.04);
                }
                if self.preroll.len() >= self.preroll_frames {
                    self.preroll.pop_front();
                }
                self.preroll.push_back(samples.to_vec());
            }
        } else {
            events.push(AudioEvent::Pcm16Chunk(i16_to_le_bytes(samples)));
            if is_speech {
                self.silence_ms = 0;
            } else {
                self.silence_ms = self.silence_ms.saturating_add(20);
                if self.silence_ms >= self.config.end_of_speech_silence_ms {
                    self.speaking = false;
                    self.silence_ms = 0;
                    self.preroll.clear();
                    events.push(AudioEvent::SpeechEnd);
                }
            }
        }

        events
    }
}

#[inline]
pub fn i16_to_le_bytes(samples: &[i16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn sine_frame(freq_hz: f32, amp: f32, phase_offset: usize) -> Vec<i16> {
        (0..FRAME_SAMPLES_16K_20MS)
            .map(|i| {
                let t = (phase_offset + i) as f32 / SAMPLE_RATE_16K;
                ((2.0 * PI * freq_hz * t).sin() * amp * i16::MAX as f32) as i16
            })
            .collect()
    }

    #[test]
    fn preroll_and_550ms_silence_hangover_work() {
        let mut vad = SpeechVad::new(VadConfig::default());
        let quiet = vec![0i16; FRAME_SAMPLES_16K_20MS];
        // Push 10 quiet frames (200ms pre-roll).
        for _ in 0..10 {
            let evs = vad.process_frame(&quiet, 0.0);
            assert!(evs.iter().all(|e| matches!(e, AudioEvent::MicLevel(_))));
        }

        // 1 kHz speech-band frame triggers SpeechStart + flushes 10 pre-roll + current = 11 chunks.
        let speech = sine_frame(1000.0, 0.25, 0);
        let evs = vad.process_frame(&speech, 0.0);
        assert!(evs.iter().any(|e| matches!(e, AudioEvent::SpeechStart)));
        let chunks = evs
            .iter()
            .filter(|e| matches!(e, AudioEvent::Pcm16Chunk(_)))
            .count();
        assert_eq!(chunks, 11);

        // 26 silent frames (520ms) must NOT end speech yet (default hangover is 550ms).
        for _ in 0..26 {
            let evs = vad.process_frame(&quiet, 0.0);
            assert!(evs.iter().all(|e| !matches!(e, AudioEvent::SpeechEnd)));
        }

        // Frame 28 (560ms >= 550ms) triggers SpeechEnd cleanly.
        let mut ended = false;
        for _ in 0..2 {
            let evs = vad.process_frame(&quiet, 0.0);
            if evs.iter().any(|e| matches!(e, AudioEvent::SpeechEnd)) {
                ended = true;
                break;
            }
        }
        assert!(ended, "SpeechEnd should trigger after >=550ms silence");
    }

    #[test]
    fn anti_echo_guard_blocks_quiet_echo_but_triggers_loud_barge_in() {
        let mut vad = SpeechVad::new(VadConfig::default());
        // Moderate mic energy (echo) while speaker plays loud (0.20 RMS).
        let echo = sine_frame(900.0, 0.12, 0);
        let evs = vad.process_frame(&echo, 0.20);
        assert!(!vad.is_speaking());
        assert!(evs.iter().all(|e| !matches!(e, AudioEvent::BargeInTriggered)));

        // Strong user voice overrides anti-echo guard and triggers BargeInTriggered.
        let loud_user = sine_frame(900.0, 0.85, 0);
        let evs2 = vad.process_frame(&loud_user, 0.20);
        assert!(vad.is_speaking());
        assert!(evs2.iter().any(|e| matches!(e, AudioEvent::BargeInTriggered)));
    }
}
