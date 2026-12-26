//! Provider-agnostic intelligence layer for Pilot Zero:
//! - `AgentProvider` trait
//! - `GeminiHeliumProvider` (`gemini-helium`, `thinking_level: minimal`)
//! - `GeminiLiveClient` (full-duplex `v1beta` `BidiGenerateContent` WebSocket with session resumption)
//! - `LocalOpenAiProvider` (Ollama / llama.cpp / vLLM + zero-config endpoint auto-discovery)
//! - `HybridCascadeRouter` (A11y deterministic fast-path <15ms -> VLM visual grounding fallback)

pub mod gemini_helium;
pub mod gemini_live;
pub mod local_openai;
pub mod router;
pub mod schema;

pub use gemini_helium::GeminiHeliumProvider;
pub use gemini_live::{
    GeminiLiveClient, LiveInboundEvent, LiveSessionConfig, ResumptionState, ThinkingLevel,
};
pub use local_openai::{
    parse_models_response, parse_ollama_pull_line, probe_local_endpoints, pull_ollama_model,
    rank_vision_model, DiscoveredLocalModel, LocalAudioBridge, LocalOpenAiConfig,
    LocalOpenAiProvider, OllamaPullProgress, MODEL_PRIORITY_ORDER,
};
pub use router::{HybridCascadeRouter, RouteDecision, RouteSource, RouterMetrics};

use async_trait::async_trait;
use pilotzero_core::{A11yTree, ActionCommand, AgentMode, ProviderKind};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum LlmError {
    #[error("missing API key for provider {0}")]
    MissingApiKey(String),
    #[error("network/HTTP error: {0}")]
    Http(String),
    #[error("websocket error: {0}")]
    WebSocket(String),
    #[error("provider returned error ({status}): {body}")]
    ProviderStatus { status: u16, body: String },
    #[error("invalid response payload: {0}")]
    Parse(String),
    #[error("timeout waiting for model response")]
    Timeout,
}

#[derive(Debug, Clone)]
pub struct AgentRequest {
    pub instruction: String,
    pub mode: AgentMode,
    pub a11y_tree: A11yTree,
    /// Optional downscaled JPEG screenshot bytes (strictly in RAM).
    pub frame_jpeg: Option<Vec<u8>>,
    pub history_summary: Vec<String>,
    pub custom_instructions: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentResponse {
    pub actions: Vec<ActionCommand>,
    pub reasoning: String,
    pub provider: ProviderKind,
    pub model: String,
    pub latency_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderCapabilities {
    pub supports_vision: bool,
    pub supports_full_duplex_audio: bool,
    pub supports_streaming_frames: bool,
    pub requires_api_key: bool,
}

#[async_trait]
pub trait AgentProvider: Send + Sync {
    fn kind(&self) -> ProviderKind;
    fn model_name(&self) -> &str;
    fn capabilities(&self) -> ProviderCapabilities;
    async fn plan_next_actions(&self, request: &AgentRequest) -> Result<AgentResponse, LlmError>;
    async fn health_check(&self) -> Result<String, LlmError>;
}
