//! Gemini Helium REST client (`gemini-helium`, `thinking_level: minimal`)
//! for ultra-fast structured desktop planning and visual grounding.

use crate::schema::{build_system_prompt, enforce_guide_mode_filter, parse_action_envelope};
use crate::{AgentProvider, AgentRequest, AgentResponse, LlmError, ProviderCapabilities};
use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use pilotzero_core::ProviderKind;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct GeminiHeliumProvider {
    api_key: String,
    model: String,
    base_url: String,
    client: reqwest::Client,
}

impl GeminiHeliumProvider {
    pub fn new(api_key: String, model: impl Into<String>) -> Result<Self, LlmError> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| LlmError::Http(e.to_string()))?;
        Ok(Self {
            api_key,
            model: model.into(),
            base_url: "https://generativelanguage.googleapis.com/v1beta".into(),
            client,
        })
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_string();
        self
    }
}

#[async_trait]
impl AgentProvider for GeminiHeliumProvider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::GeminiHelium
    }

    fn model_name(&self) -> &str {
        &self.model
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            supports_vision: true,
            supports_full_duplex_audio: false,
            supports_streaming_frames: false,
            requires_api_key: true,
        }
    }

    async fn plan_next_actions(&self, request: &AgentRequest) -> Result<AgentResponse, LlmError> {
        if self.api_key.trim().is_empty() {
            return Err(LlmError::MissingApiKey("Gemini".into()));
        }

        let started = Instant::now();
        let system_prompt = build_system_prompt(request.mode, &request.custom_instructions);

        let mut user_parts = Vec::with_capacity(3);
        let mut context_text = format!(
            "USER INSTRUCTION: {}\n\nACCESSIBILITY TREE:\n{}",
            request.instruction,
            request.a11y_tree.to_compact_digest(120)
        );
        if !request.history_summary.is_empty() {
            context_text.push_str("\nRECENT ACTIONS:\n");
            for entry in request.history_summary.iter().rev().take(6).rev() {
                context_text.push_str("- ");
                context_text.push_str(entry);
                context_text.push('\n');
            }
        }
        user_parts.push(json!({ "text": context_text }));

        if let Some(jpeg) = &request.frame_jpeg {
            user_parts.push(json!({
                "inlineData": {
                    "mimeType": "image/jpeg",
                    "data": BASE64.encode(jpeg),
                }
            }));
        }

        let body = json!({
            "systemInstruction": {
                "parts": [{ "text": system_prompt }]
            },
            "contents": [{
                "role": "user",
                "parts": user_parts
            }],
            "generationConfig": {
                "temperature": 0.1,
                "responseMimeType": "application/json",
                "thinkingConfig": {
                    "thinkingLevel": "MINIMAL"
                }
            }
        });

        let endpoint = format!(
            "{}/models/{}:generateContent",
            self.base_url, self.model
        );

        let resp = self
            .client
            .post(&endpoint)
            .header("x-goog-api-key", &self.api_key)
            .json(&body)
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    LlmError::Timeout
                } else {
                    LlmError::Http(e.to_string())
                }
            })?;

        let status = resp.status();
        let text = resp.text().await.map_err(|e| LlmError::Http(e.to_string()))?;
        if !status.is_success() {
            return Err(LlmError::ProviderStatus {
                status: status.as_u16(),
                body: text,
            });
        }

        let parsed: Value =
            serde_json::from_str(&text).map_err(|e| LlmError::Parse(e.to_string()))?;
        let candidate_text = parsed
            .pointer("/candidates/0/content/parts/0/text")
            .and_then(Value::as_str)
            .ok_or_else(|| LlmError::Parse(format!("no text part in Gemini response: {text}")))?;

        let (reasoning, actions) =
            parse_action_envelope(candidate_text).map_err(LlmError::Parse)?;
        let actions = enforce_guide_mode_filter(actions, request.mode);

        Ok(AgentResponse {
            actions,
            reasoning,
            provider: ProviderKind::GeminiHelium,
            model: self.model.clone(),
            latency_ms: started.elapsed().as_millis() as u64,
        })
    }

    async fn health_check(&self) -> Result<String, LlmError> {
        if self.api_key.trim().is_empty() {
            return Err(LlmError::MissingApiKey("Gemini".into()));
        }
        let endpoint = format!("{}/models/{}", self.base_url, self.model);
        let resp = self
            .client
            .get(&endpoint)
            .header("x-goog-api-key", &self.api_key)
            .send()
            .await
            .map_err(|e| LlmError::Http(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(LlmError::ProviderStatus {
                status: resp.status().as_u16(),
                body: resp.text().await.unwrap_or_default(),
            });
        }
        Ok(format!("Gemini model '{}' reachable", self.model))
    }
}
