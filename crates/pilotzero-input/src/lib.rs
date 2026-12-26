//! Dedicated OS input injection engine + hardware-isolated human-priority
//! preemption and `Esc x 2` hard kill-switch thread (Invariant 6).

pub mod injector;
pub mod monitor;
pub mod safety_flags;

pub use injector::{default_input_injector, InputInjector};
pub use monitor::{HumanSafetyMonitor, SafetyMonitorEvent};
pub use safety_flags::SafetyFlags;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum InputError {
    #[error("input aborted: hardware kill switch is active")]
    KillSwitchActive,
    #[error("input aborted: paused by human preemption")]
    HumanPreempted,
    #[error("platform input error: {0}")]
    Platform(String),
    #[error("unsupported hotkey: {0}")]
    UnsupportedHotkey(String),
}

pub(crate) fn now_unix_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
