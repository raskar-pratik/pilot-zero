//! Hybrid Cascade Router:
//! 1. Attempts deterministic A11y Tree execution first (< 15ms latency, $0 cost).
//! 2. Falls back to visual grounding via the active `AgentProvider` when no
//!    unambiguous semantic UI node matches.

use crate::{AgentProvider, AgentRequest, LlmError};
use pilotzero_a11y::A11yIndex;
use pilotzero_core::{ActionCommand, AgentMode, ProviderKind};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteSource {
    A11yFastPath,
    VisionProvider(ProviderKind),
}

#[derive(Debug, Clone)]
pub struct RouteDecision {
    pub source: RouteSource,
    pub actions: Vec<ActionCommand>,
    pub reasoning: String,
    pub latency_us: u64,
    pub model: String,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct RouterMetrics {
    pub a11y_hits: u64,
    pub vlm_fallbacks: u64,
    pub last_latency_us: u64,
}

impl RouterMetrics {
    pub fn a11y_hit_rate(&self) -> f32 {
        let total = self.a11y_hits + self.vlm_fallbacks;
        if total == 0 {
            0.0
        } else {
            self.a11y_hits as f32 / total as f32
        }
    }
}

#[derive(Debug)]
pub struct HybridCascadeRouter {
    a11y_hits: AtomicU64,
    vlm_fallbacks: AtomicU64,
    last_latency_us: AtomicU64,
}

impl Default for HybridCascadeRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl HybridCascadeRouter {
    pub fn new() -> Self {
        Self {
            a11y_hits: AtomicU64::new(0),
            vlm_fallbacks: AtomicU64::new(0),
            last_latency_us: AtomicU64::new(0),
        }
    }

    pub fn metrics(&self) -> RouterMetrics {
        RouterMetrics {
            a11y_hits: self.a11y_hits.load(Ordering::Relaxed),
            vlm_fallbacks: self.vlm_fallbacks.load(Ordering::Relaxed),
            last_latency_us: self.last_latency_us.load(Ordering::Relaxed),
        }
    }

    /// Executes the cascade: deterministic A11y first (when enabled), then VLM provider.
    pub async fn route(
        &self,
        request: &AgentRequest,
        enable_a11y_fast_path: bool,
        provider: Arc<dyn AgentProvider>,
    ) -> Result<RouteDecision, LlmError> {
        let started = Instant::now();

        if enable_a11y_fast_path && !request.a11y_tree.nodes.is_empty() {
            let index = A11yIndex::new(&request.a11y_tree);
            if let Some(hit) = index.resolve_instruction(&request.instruction) {
                let actions = match request.mode {
                    AgentMode::Act => vec![hit.action],
                    AgentMode::Guide => vec![
                        ActionCommand::Highlight {
                            rect: hit.node.bounds,
                            label: Some(hit.node.name.clone()),
                            color: Some("#38bdf8".into()),
                        },
                        ActionCommand::Callout {
                            point: hit.node.bounds.center(),
                            title: format!("Found: {}", hit.node.name),
                            body: hit.reason.clone(),
                        },
                    ],
                };
                let latency_us = started.elapsed().as_micros() as u64;
                self.a11y_hits.fetch_add(1, Ordering::Relaxed);
                self.last_latency_us.store(latency_us, Ordering::Relaxed);
                return Ok(RouteDecision {
                    source: RouteSource::A11yFastPath,
                    actions,
                    reasoning: hit.reason,
                    latency_us,
                    model: "a11y-deterministic".into(),
                });
            }
        }

        let resp = provider.plan_next_actions(request).await?;
        let latency_us = started.elapsed().as_micros() as u64;
        self.vlm_fallbacks.fetch_add(1, Ordering::Relaxed);
        self.last_latency_us.store(latency_us, Ordering::Relaxed);

        Ok(RouteDecision {
            source: RouteSource::VisionProvider(resp.provider),
            actions: resp.actions,
            reasoning: resp.reasoning,
            latency_us,
            model: resp.model,
        })
    }
}
