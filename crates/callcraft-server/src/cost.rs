//! Provider cost estimation for pilot accounting.
//!
//! Local inference providers and loopback endpoints carry $0.00 API cost.
//! Remote cloud providers compute USD estimates from published list rates
//! using token/character/audio volume so pilot reports replace hardcoded zero.

use crate::providers::CallerConfig;
use crate::speech::{SttConfig, TtsConfig};

/// Estimate USD cost for one caller LLM decision turn.
///
/// Uses UTF-8 character counts (approximating ~4 chars/token) against
/// conservative per-million-token list rates for remote providers.
pub(crate) fn estimate_llm_cost_usd(
    config: &CallerConfig,
    input_chars: usize,
    output_chars: usize,
) -> f64 {
    let provider_id = config.provider_id.as_deref().unwrap_or_default();
    if is_local_provider(provider_id) {
        return 0.0;
    }
    let (input_per_m, output_per_m) = llm_rates_per_million(provider_id, &config.model);
    if input_per_m == 0.0 && output_per_m == 0.0 {
        return 0.0;
    }
    let input_tokens = (input_chars as f64 / 4.0).max(1.0);
    let output_tokens = (output_chars as f64 / 4.0).max(1.0);
    round_usd((input_tokens * input_per_m + output_tokens * output_per_m) / 1_000_000.0)
}

/// Estimate USD cost for one speech-to-text transcription turn.
///
/// Audio duration is approximated from encoded byte size (~12 KB/s for compressed
/// webm/opus voice, minimum 2 seconds) when the provider does not return duration.
pub(crate) fn estimate_stt_cost_usd(config: &SttConfig, audio_bytes: usize) -> f64 {
    let provider_id = config.provider_id.as_deref().unwrap_or_default();
    let per_minute = match provider_id {
        "openai" => 0.006,
        "deepgram" => 0.0043,
        _ => return 0.0,
    };
    let seconds = (audio_bytes as f64 / 12_000.0).max(2.0);
    round_usd((seconds / 60.0) * per_minute)
}

/// Estimate USD cost for one text-to-speech synthesis turn.
pub(crate) fn estimate_tts_cost_usd(config: &TtsConfig, text: &str) -> f64 {
    let provider_id = config.provider_id.as_deref().unwrap_or_default();
    let per_million_chars = match provider_id {
        "openai" => {
            if config.model.contains("hd") {
                30.0
            } else {
                15.0
            }
        }
        "elevenlabs" => 180.0,
        _ => return 0.0,
    };
    let chars = text.chars().count() as f64;
    round_usd((chars / 1_000_000.0) * per_million_chars)
}

fn is_local_provider(provider_id: &str) -> bool {
    matches!(
        provider_id,
        "" | "ollama" | "llama-cpp" | "lm-studio" | "vllm" | "openai-compatible"
    )
}

fn llm_rates_per_million(provider_id: &str, model: &str) -> (f64, f64) {
    let model = model.to_lowercase();
    match provider_id {
        "openai" => {
            if model.contains("mini") || model.contains("nano") {
                (0.15, 0.60)
            } else {
                (2.50, 10.00)
            }
        }
        "anthropic" => {
            if model.contains("haiku") {
                (0.80, 4.00)
            } else if model.contains("opus") {
                (15.00, 75.00)
            } else {
                (3.00, 15.00)
            }
        }
        "openrouter" => (1.00, 4.00),
        _ => (0.0, 0.0),
    }
}

fn round_usd(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::ProviderKind;

    #[test]
    fn local_providers_cost_zero_and_remote_providers_meter_usage() {
        let local = CallerConfig {
            provider_id: Some("ollama".to_string()),
            kind: Some(ProviderKind::OpenAiCompatible),
            base_url: "http://127.0.0.1:11434".to_string(),
            model: "llama3".to_string(),
            api_key: None,
        };
        assert_eq!(estimate_llm_cost_usd(&local, 2_000, 200), 0.0);

        let openai = CallerConfig {
            provider_id: Some("openai".to_string()),
            kind: Some(ProviderKind::OpenAi),
            base_url: "https://api.openai.com".to_string(),
            model: "gpt-4o-mini".to_string(),
            api_key: Some("k".to_string()),
        };
        assert!(estimate_llm_cost_usd(&openai, 4_000, 400) > 0.0);

        let stt = SttConfig {
            provider_id: Some("openai".to_string()),
            api: crate::speech::SttApi::OpenAiCompatible,
            base_url: "https://api.openai.com".to_string(),
            model: "whisper-1".to_string(),
            language: None,
            api_key: Some("k".to_string()),
        };
        assert!(estimate_stt_cost_usd(&stt, 36_000) > 0.0);

        let tts = TtsConfig {
            provider_id: Some("openai".to_string()),
            api: crate::speech::TtsApi::OpenAiCompatible,
            base_url: "https://api.openai.com".to_string(),
            model: "tts-1".to_string(),
            voice: Some("alloy".to_string()),
            api_key: Some("k".to_string()),
        };
        assert!(estimate_tts_cost_usd(&tts, "1234 Firwood Lane, Cedar Hollow") > 0.0);
    }
}
