//! Local OpenAI-compatible VLM provider ($0 offline) for Ollama / llama.cpp / vLLM
//! (`Holo3-35B-A3B`, `MAI-UI-8B`, `Qwen3-VL-8B`), zero-config endpoint auto-discovery,
//! plus local `whisper.cpp` & RMS VAD bridge.

use crate::schema::{build_system_prompt, enforce_guide_mode_filter, parse_action_envelope};
use crate::{AgentProvider, AgentRequest, AgentResponse, LlmError, ProviderCapabilities};
use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use pilotzero_core::ProviderKind;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// Default local endpoints probed automatically for zero-config onboarding.
pub const DEFAULT_LOCAL_PROBE_ENDPOINTS: &[(&str, &str)] = &[
    ("ollama", "http://127.0.0.1:11434/v1"),
    ("llama.cpp", "http://127.0.0.1:8080/v1"),
];

/// Ordered 2026 computer-use / vision model priority table (lower index = higher rank).
pub const MODEL_PRIORITY_ORDER: &[&str] = &[
    "holo3",
    "mai-ui",
    "qwen3.5",
    "qwen3-vl",
    "gemma4",
    "phi-4-reasoning-vision",
    "glm-4.6v",
    "qwen2.5-vl",
    "llava",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredLocalModel {
    pub backend: String,
    pub endpoint_url: String,
    pub model_id: String,
    pub is_vision_capable: bool,
    pub priority_rank: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OllamaPullProgress {
    pub model: String,
    pub status: String,
    pub completed: u64,
    pub total: u64,
    pub percent: f32,
    pub done: bool,
}

/// Returns `(is_vision_capable, priority_rank)` where lower rank is preferred.
pub fn rank_vision_model(model_id: &str) -> (bool, usize) {
    let lower = model_id.to_ascii_lowercase();
    for (idx, needle) in MODEL_PRIORITY_ORDER.iter().enumerate() {
        if lower.contains(needle) {
            return (true, idx);
        }
    }
    let secondary_vision = lower.contains("vision")
        || lower.contains("pixtral")
        || lower.contains("gemma3")
        || lower.contains("ui-tars")
        || lower.contains("moondream");
    if secondary_vision {
        (true, MODEL_PRIORITY_ORDER.len())
    } else {
        (false, usize::MAX)
    }
}

/// Parses one NDJSON line emitted by Ollama's `POST /api/pull`.
pub fn parse_ollama_pull_line(model: &str, line: &str) -> Option<OllamaPullProgress> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let val = serde_json::from_str::<Value>(trimmed).ok()?;
    let status = val
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("pulling")
        .to_string();
    let completed = val.get("completed").and_then(Value::as_u64).unwrap_or(0);
    let total = val.get("total").and_then(Value::as_u64).unwrap_or(0);
    let done = status.eq_ignore_ascii_case("success");
    let percent = if done {
        100.0
    } else if total > 0 {
        ((completed as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
    } else {
        0.0
    };
    Some(OllamaPullProgress {
        model: model.to_string(),
        status,
        completed,
        total,
        percent,
        done,
    })
}

/// Streams download progress from Ollama's local `POST http://127.0.0.1:11434/api/pull`.
pub async fn pull_ollama_model<F>(model_tag: &str, mut on_progress: F) -> Result<(), LlmError>
where
    F: FnMut(OllamaPullProgress) + Send,
{
    let tag = model_tag.trim();
    if tag.is_empty() {
        return Err(LlmError::Parse("model_tag cannot be empty".into()));
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(3600))
        .build()
        .map_err(|e| LlmError::Http(e.to_string()))?;

    let mut resp = client
        .post("http://127.0.0.1:11434/api/pull")
        .json(&json!({ "name": tag, "stream": true }))
        .send()
        .await
        .map_err(|e| LlmError::Http(format!("Ollama unreachable: {e}")))?;

    if !resp.status().is_success() {
        return Err(LlmError::ProviderStatus {
            status: resp.status().as_u16(),
            body: resp.text().await.unwrap_or_default(),
        });
    }

    let mut buf = String::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| LlmError::Http(e.to_string()))? {
        buf.push_str(&String::from_utf8_lossy(&chunk));
        while let Some(nl) = buf.find('\n') {
            let line = buf[..nl].to_string();
            buf.drain(..=nl);
            if let Some(ev) = parse_ollama_pull_line(tag, &line) {
                let done = ev.done;
                on_progress(ev);
                if done {
                    return Ok(());
                }
            }
        }
    }
    if let Some(ev) = parse_ollama_pull_line(tag, &buf) {
        on_progress(ev);
    }
    Ok(())
}

/// Parses an OpenAI-compatible `/v1/models` JSON payload and ranks 2026 vision/CU models.
pub fn parse_models_response(
    backend: &str,
    endpoint_url: &str,
    json_body: &str,
) -> Vec<DiscoveredLocalModel> {
    let Ok(val) = serde_json::from_str::<Value>(json_body) else {
        return Vec::new();
    };
    let Some(data) = val.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut out: Vec<DiscoveredLocalModel> = data
        .iter()
        .filter_map(|item| {
            let id = item.get("id").and_then(Value::as_str)?.trim();
            if id.is_empty() {
                return None;
            }
            let (is_vision_capable, priority_rank) = rank_vision_model(id);
            Some(DiscoveredLocalModel {
                backend: backend.to_string(),
                endpoint_url: endpoint_url.trim_end_matches('/').to_string(),
                model_id: id.to_string(),
                is_vision_capable,
                priority_rank,
            })
        })
        .collect();
    out.sort_by_key(|m| (!m.is_vision_capable, m.priority_rank));
    out
}

/// Probes Ollama (`11434/v1/models`) and llama.cpp (`8080/v1/models`) concurrently
/// with a tight 800ms timeout so startup is never delayed.
pub async fn probe_local_endpoints() -> Vec<DiscoveredLocalModel> {
    let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_millis(800))
        .build()
    else {
        return Vec::new();
    };

    let mut handles = Vec::with_capacity(DEFAULT_LOCAL_PROBE_ENDPOINTS.len());
    for &(backend, base_url) in DEFAULT_LOCAL_PROBE_ENDPOINTS {
        let client = client.clone();
        let url = format!("{}/models", base_url.trim_end_matches('/'));
        handles.push(tokio::spawn(async move {
            let resp = client.get(&url).send().await.ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let body = resp.text().await.ok()?;
            Some(parse_models_response(backend, base_url, &body))
        }));
    }

    let mut discovered = Vec::new();
    for h in handles {
        if let Ok(Some(list)) = h.await {
            discovered.extend(list);
        }
    }
    // Sort by vision capability and 2026 GUI priority rank.
    discovered.sort_by_key(|m| (!m.is_vision_capable, m.priority_rank));
    discovered
}

#[derive(Debug, Clone)]
pub struct LocalOpenAiConfig {
    pub endpoint_url: String,
    pub model: String,
    pub api_key: Option<String>,
}

#[derive(Debug, Clone)]
pub struct LocalOpenAiProvider {
    config: LocalOpenAiConfig,
    client: reqwest::Client,
}

impl LocalOpenAiProvider {
    pub fn new(config: LocalOpenAiConfig) -> Result<Self, LlmError> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(45))
            .build()
            .map_err(|e| LlmError::Http(e.to_string()))?;
        Ok(Self { config, client })
    }

    fn chat_url(&self) -> String {
        let base = self.config.endpoint_url.trim_end_matches('/');
        if base.ends_with("/chat/completions") {
            base.to_string()
        } else {
            format!("{base}/chat/completions")
        }
    }

    fn models_url(&self) -> String {
        let base = self.config.endpoint_url.trim_end_matches('/');
        if let Some(prefix) = base.strip_suffix("/chat/completions") {
            format!("{prefix}/models")
        } else {
            format!("{base}/models")
        }
    }
}

#[async_trait]
impl AgentProvider for LocalOpenAiProvider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::LocalOpenAi
    }

    fn model_name(&self) -> &str {
        &self.config.model
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            supports_vision: true,
            supports_full_duplex_audio: false,
            supports_streaming_frames: false,
            requires_api_key: false,
        }
    }

    async fn plan_next_actions(&self, request: &AgentRequest) -> Result<AgentResponse, LlmError> {
        let started = Instant::now();
        let system_prompt = build_system_prompt(request.mode, &request.custom_instructions);

        let mut user_content = Vec::with_capacity(2);
        let mut text = format!(
            "USER INSTRUCTION: {}\n\nACCESSIBILITY TREE:\n{}",
            request.instruction,
            request.a11y_tree.to_compact_digest(100)
        );
        if !request.history_summary.is_empty() {
            text.push_str("\nRECENT ACTIONS:\n");
            for h in request.history_summary.iter().rev().take(6).rev() {
                text.push_str("- ");
                text.push_str(h);
                text.push('\n');
            }
        }
        user_content.push(json!({ "type": "text", "text": text }));

        if let Some(jpeg) = &request.frame_jpeg {
            let uri = format!("data:image/jpeg;base64,{}", BASE64.encode(jpeg));
            user_content.push(json!({
                "type": "image_url",
                "image_url": { "url": uri }
            }));
        }

        let body = json!({
            "model": self.config.model,
            "temperature": 0.1,
            "response_format": { "type": "json_object" },
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": user_content }
            ]
        });

        let mut req = self.client.post(self.chat_url()).json(&body);
        if let Some(key) = &self.config.api_key {
            if !key.trim().is_empty() {
                req = req.bearer_auth(key);
            }
        }

        let resp = req.send().await.map_err(|e| {
            if e.is_timeout() {
                LlmError::Timeout
            } else {
                LlmError::Http(e.to_string())
            }
        })?;

        let status = resp.status();
        let raw = resp.text().await.map_err(|e| LlmError::Http(e.to_string()))?;
        if !status.is_success() {
            return Err(LlmError::ProviderStatus {
                status: status.as_u16(),
                body: raw,
            });
        }

        let parsed: Value =
            serde_json::from_str(&raw).map_err(|e| LlmError::Parse(e.to_string()))?;
        let content = parsed
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                LlmError::Parse(format!("missing content in local LLM response: {raw}"))
            })?;

        let (reasoning, actions) = parse_action_envelope(content).map_err(LlmError::Parse)?;
        let actions = enforce_guide_mode_filter(actions, request.mode);

        Ok(AgentResponse {
            actions,
            reasoning,
            provider: ProviderKind::LocalOpenAi,
            model: self.config.model.clone(),
            latency_ms: started.elapsed().as_millis() as u64,
        })
    }

    async fn health_check(&self) -> Result<String, LlmError> {
        let mut req = self.client.get(self.models_url());
        if let Some(key) = &self.config.api_key {
            if !key.trim().is_empty() {
                req = req.bearer_auth(key);
            }
        }
        let resp = req.send().await.map_err(|e| LlmError::Http(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(LlmError::ProviderStatus {
                status: resp.status().as_u16(),
                body: resp.text().await.unwrap_or_default(),
            });
        }
        Ok(format!(
            "Local endpoint '{}' reachable (model '{}')",
            self.config.endpoint_url, self.config.model
        ))
    }
}

/// Companion bridge for local `whisper.cpp` HTTP STT server and lightweight energy VAD.
#[derive(Debug, Clone)]
pub struct LocalAudioBridge {
    whisper_endpoint_url: String,
    client: reqwest::Client,
}

impl LocalAudioBridge {
    pub fn new(whisper_endpoint_url: impl Into<String>) -> Result<Self, LlmError> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| LlmError::Http(e.to_string()))?;
        Ok(Self {
            whisper_endpoint_url: whisper_endpoint_url.into(),
            client,
        })
    }

    /// Computes normalized RMS energy `[0.0, 1.0]` for a little-endian PCM16 frame
    /// used as a fast Silero-compatible pre-gate before invoking Whisper.
    pub fn pcm16_rms_energy(pcm_le: &[u8]) -> f32 {
        let samples = pcm_le.as_chunks::<2>().0;
        let count = samples.len();
        if count == 0 {
            return 0.0;
        }
        let sum_sq: f64 = samples
            .iter()
            .map(|c| {
                let s = i16::from_le_bytes([c[0], c[1]]) as f64 / i16::MAX as f64;
                s * s
            })
            .sum();
        (sum_sq / count as f64).sqrt().clamp(0.0, 1.0) as f32
    }

    /// Wraps raw PCM16 16kHz mono samples in an in-RAM WAV container and submits to `whisper.cpp`.
    pub async fn transcribe_pcm16_16k(&self, pcm16: &[u8]) -> Result<String, LlmError> {
        let wav = wrap_pcm16_wav(pcm16, 16_000, 1);
        let resp = self
            .client
            .post(&self.whisper_endpoint_url)
            .header("Content-Type", "audio/wav")
            .body(wav)
            .send()
            .await
            .map_err(|e| LlmError::Http(e.to_string()))?;

        if !resp.status().is_success() {
            return Err(LlmError::ProviderStatus {
                status: resp.status().as_u16(),
                body: resp.text().await.unwrap_or_default(),
            });
        }
        let val: Value = resp.json().await.map_err(|e| LlmError::Parse(e.to_string()))?;
        Ok(val
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string())
    }
}

fn wrap_pcm16_wav(pcm: &[u8], sample_rate: u32, channels: u16) -> Vec<u8> {
    let byte_rate = sample_rate * channels as u32 * 2;
    let block_align = channels * 2;
    let data_len = pcm.len() as u32;
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(pcm);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_ranks_2026_vision_models() {
        let raw = r#"{"object":"list","data":[
            {"id":"llama3.2:3b"},
            {"id":"llava:13b"},
            {"id":"qwen2.5-vl:7b"},
            {"id":"glm-4.6v:9b"},
            {"id":"phi-4-reasoning-vision:15b"},
            {"id":"gemma4:e2b"},
            {"id":"qwen3-vl:8b"},
            {"id":"qwen3.5:9b"},
            {"id":"MAI-UI-8B"},
            {"id":"Holo3-35B-A3B"}
        ]}"#;
        let models = parse_models_response("ollama", "http://127.0.0.1:11434/v1/", raw);
        assert_eq!(models.len(), 10);
        let ids: Vec<&str> = models.iter().map(|m| m.model_id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "Holo3-35B-A3B",
                "MAI-UI-8B",
                "qwen3.5:9b",
                "qwen3-vl:8b",
                "gemma4:e2b",
                "phi-4-reasoning-vision:15b",
                "glm-4.6v:9b",
                "qwen2.5-vl:7b",
                "llava:13b",
                "llama3.2:3b",
            ]
        );
        assert!(models[0].is_vision_capable);
        assert!(!models[9].is_vision_capable);
        assert_eq!(models[0].endpoint_url, "http://127.0.0.1:11434/v1");
    }

    #[test]
    fn parses_ollama_pull_ndjson_progress_lines() {
        let mid = parse_ollama_pull_line(
            "qwen3-vl:8b",
            r#"{"status":"pulling abcdef","digest":"sha256:1","total":1000,"completed":250}"#,
        )
        .unwrap();
        assert_eq!(mid.percent, 25.0);
        assert!(!mid.done);

        let done = parse_ollama_pull_line("qwen3-vl:8b", r#"{"status":"success"}"#).unwrap();
        assert_eq!(done.percent, 100.0);
        assert!(done.done);
    }
}
