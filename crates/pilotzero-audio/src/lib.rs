//! Pure-Rust, zero-DLL full-duplex WASAPI audio engine (`cpal` + lock-free `ringbuf`)
//! with a 20ms spectral speech-band VAD, 200ms pre-roll, and anti-echo barge-in guard.

pub mod engine;
pub mod vad;

pub use engine::{
    AudioEngine, AudioStatus, MIC_FRAME_BYTES, MIC_FRAME_SAMPLES, MIC_SAMPLE_RATE,
    PLAYBACK_SAMPLE_RATE,
};
pub use vad::{AudioEvent, SpeechVad, VadConfig};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("audio device unavailable: {0}")]
    DeviceUnavailable(String),
    #[error("audio stream error: {0}")]
    Stream(String),
}
