//! Core types, normalized coordinate mapping, deterministic session state machine,
//! wire protocol, and RAM-only ephemeral ring buffer for Pilot Zero.

pub mod coords;
pub mod protocol;
pub mod ring;
pub mod state;
pub mod types;
pub mod verifier;

pub use coords::{
    CoordinateError, CoordinateMapper, MonitorInfo, NormalizedPoint, NormalizedRect, PhysicalPoint,
    PhysicalRect,
};
pub use protocol::{
    ApprovalBanner, ClientRequest, OverlayAnnotation, OverlayCommand, SafetyTier, TelemetryMetrics,
    UiStateSnapshot, MAX_OVERLAY_PAYLOAD_BYTES,
};
pub use ring::RingBuffer;
pub use state::{AgentState, SessionStateMachine, TransitionError, TransitionEvent};
pub use types::{
    A11yNode, A11yTree, ActionCommand, AgentMode, AgentSettings, HotkeyModifier, InputModality,
    MouseButton, ProviderKind, ScrollDirection, SpeedPreset,
};
pub use verifier::{ActionObservation, ActionVerifier, VerificationOutcome};
