//! Cross-platform Accessibility Tree extractor, semantic index, and deterministic
//! <15ms fast-path intent resolver.

pub mod index;
pub mod platform;

pub use index::{A11yIndex, FastPathMatch};

use pilotzero_core::{A11yNode, A11yTree, CoordinateMapper};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum A11yError {
    #[error("platform accessibility failure: {0}")]
    Platform(String),
    #[error("no foreground window available")]
    NoForegroundWindow,
    #[error("element not found or stale: {0}")]
    ElementNotFound(String),
    #[error("element does not support requested pattern: {0}")]
    UnsupportedPattern(String),
}

#[derive(Debug, Clone, Copy)]
pub struct ExtractOptions {
    pub max_nodes: usize,
    pub max_depth: usize,
    pub timeout_ms: u64,
}

impl Default for ExtractOptions {
    fn default() -> Self {
        Self {
            max_nodes: 250,
            max_depth: 10,
            timeout_ms: 40,
        }
    }
}

/// Trait implemented by native OS Accessibility backends (UIAutomation / AXUIElement / AT-SPI2).
pub trait A11yBackend: Send + Sync {
    /// Extracts a bounded semantic tree for the current foreground window with
    /// normalized `[0, 1000]` coordinates mapped through `mapper`.
    fn extract_foreground_tree(
        &self,
        mapper: &CoordinateMapper,
        options: ExtractOptions,
    ) -> Result<A11yTree, A11yError>;

    /// Deterministically invokes an element (e.g. Button Click) via its native A11y Invoke pattern
    /// without moving the user's cursor.
    fn invoke_node(&self, node: &A11yNode, mapper: &CoordinateMapper) -> Result<(), A11yError>;

    /// Deterministically sets text on an editable element via its native A11y Value pattern.
    fn set_node_value(
        &self,
        node: &A11yNode,
        value: &str,
        mapper: &CoordinateMapper,
    ) -> Result<(), A11yError>;
}

pub fn default_a11y_backend() -> Box<dyn A11yBackend> {
    platform::create_backend()
}

pub(crate) fn now_unix_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
