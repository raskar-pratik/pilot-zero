//! OS native keyring secret storage (Invariant 5).
//! API keys are never persisted in plaintext config files, never logged,
//! and never returned in plaintext over IPC to the WebView.

use keyring::Entry;
use serde::{Deserialize, Serialize};
use thiserror::Error;

const SERVICE_NAME: &str = "pilotzero";
const GEMINI_KEY_USER: &str = "gemini_api_key";
const LOCAL_KEY_USER: &str = "local_api_key";

#[derive(Debug, Error)]
pub enum SecretError {
    #[error("OS keyring error: {0}")]
    Keyring(String),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct SecretStatus {
    pub has_gemini_key: bool,
    pub has_local_key: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretSlot {
    GeminiApiKey,
    LocalApiKey,
}

impl SecretSlot {
    fn account_name(self) -> &'static str {
        match self {
            SecretSlot::GeminiApiKey => GEMINI_KEY_USER,
            SecretSlot::LocalApiKey => LOCAL_KEY_USER,
        }
    }
}

pub fn set_secret(slot: SecretSlot, value: &str) -> Result<(), SecretError> {
    let entry = Entry::new(SERVICE_NAME, slot.account_name())
        .map_err(|e| SecretError::Keyring(e.to_string()))?;
    if value.trim().is_empty() {
        let _ = entry.delete_credential();
        return Ok(());
    }
    entry
        .set_password(value.trim())
        .map_err(|e| SecretError::Keyring(e.to_string()))
}

pub fn get_secret(slot: SecretSlot) -> Option<String> {
    let entry = Entry::new(SERVICE_NAME, slot.account_name()).ok()?;
    entry.get_password().ok().filter(|s| !s.trim().is_empty())
}

pub fn delete_secret(slot: SecretSlot) -> Result<(), SecretError> {
    let entry = Entry::new(SERVICE_NAME, slot.account_name())
        .map_err(|e| SecretError::Keyring(e.to_string()))?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(SecretError::Keyring(e.to_string())),
    }
}

pub fn status() -> SecretStatus {
    SecretStatus {
        has_gemini_key: get_secret(SecretSlot::GeminiApiKey).is_some(),
        has_local_key: get_secret(SecretSlot::LocalApiKey).is_some(),
    }
}

/// Runs a non-destructive read/write/delete round-trip against a temporary probe account.
pub fn self_test_roundtrip() -> Result<(), SecretError> {
    const PROBE_ACCOUNT: &str = "pilotzero_self_test_probe";
    let entry = Entry::new(SERVICE_NAME, PROBE_ACCOUNT)
        .map_err(|e| SecretError::Keyring(e.to_string()))?;
    let sentinel = "pilotzero-probe-ok";
    entry
        .set_password(sentinel)
        .map_err(|e| SecretError::Keyring(e.to_string()))?;
    let fetched = entry
        .get_password()
        .map_err(|e| SecretError::Keyring(e.to_string()))?;
    let _ = entry.delete_credential();
    if fetched != sentinel {
        return Err(SecretError::Keyring("round-trip mismatch".into()));
    }
    Ok(())
}
