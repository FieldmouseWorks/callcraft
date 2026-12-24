//! Provider cost estimation for pilot accounting.
//!
//! Local inference providers and loopback endpoints carry $0.00 API cost.
//! Remote cloud providers compute USD estimates from published list rates
//! using token/character/audio volume. Unrecognized remote endpoints set
//! `unpriced = true` rather than silently claiming $0.00.

use crate::providers::CallerConfig;
use crate::speech::{SttConfig, TtsConfig};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CostEstimate {
    pub usd: f64,
    pub unpriced: bool,
}

/// Estimate USD cost for one caller LLM decision turn.
pub(crate) fn estimate_llm_cost_usd(
    config: &CallerConfig,
    input_chars: usize,
    output_chars: usize,
) -> CostEstimate {
    let provider_id = config.provider_id.as_deref().unwrap_or_default();
    if is_local_endpoint(&config.base_url) && is_local_provider(provider_id) {
        return CostEstimate {
            usd: 0.0,
            unpriced: false,
        };
    }
    let (input_per_m, output_per_m) = llm_rates_per_million(provider_id, &config.model);
    if input_per_m == 0.0 && output_per_m == 0.0 {
        let remote = !is_local_endpoint(&config.base_url);
        return CostEstimate {
            usd: 0.0,
            unpriced: remote,
        };
    }
    let input_tokens = (input_chars as f64 / 4.0).max(1.0);
    let output_tokens = (output_chars as f64 / 4.0).max(1.0);
    CostEstimate {
        usd: round_usd((input_tokens * input_per_m + output_tokens * output_per_m) / 1_000_000.0),
        unpriced: false,
    }
}

/// Estimate USD cost for one speech-to-text transcription turn.
pub(crate) fn estimate_stt_cost_usd(config: &SttConfig, audio_bytes: usize) -> CostEstimate {
    let provider_id = config.provider_id.as_deref().unwrap_or_default();
    let per_minute = match provider_id {
        "openai" => 0.006,
        "deepgram" => 0.0043,
        "elevenlabs" => 0.0067,
        _ => {
            return CostEstimate {
                usd: 0.0,
                unpriced: !is_local_endpoint(&config.base_url),
            };
        }
    };
    let seconds = (audio_bytes as f64 / 12_000.0).max(2.0);
    CostEstimate {
        usd: round_usd((seconds / 60.0) * per_minute),
        unpriced: false,
    }
}

/// Estimate USD cost for one text-to-speech synthesis turn.
pub(crate) fn estimate_tts_cost_usd(config: &TtsConfig, text: &str) -> CostEstimate {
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
        _ => {
            return CostEstimate {
                usd: 0.0,
                unpriced: !is_local_endpoint(&config.base_url),
            };
        }
    };
    let chars = text.chars().count() as f64;
    CostEstimate {
        usd: round_usd((chars / 1_000_000.0) * per_million_chars),
        unpriced: false,
    }
}

fn is_local_provider(provider_id: &str) -> bool {
    matches!(
        provider_id,
        "" | "ollama" | "llama-cpp" | "lm-studio" | "vllm" | "openai-compatible"
    )
}

fn is_local_endpoint(base_url: &str) -> bool {
    let Ok(url) = url::Url::parse(base_url) else {
        return false;
    };
    let host = url.host_str().unwrap_or_default();
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    match host.trim_matches(['[', ']']).parse::<std::net::IpAddr>() {
        Ok(addr) => addr.is_loopback(),
        Err(_) => false,
    }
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
    fn distinguishes_local_metered_and_remote_unpriced_providers() {
        let local = CallerConfig {
            provider_id: Some("ollama".to_string()),
            kind: Some(ProviderKind::OpenAiCompatible),
            base_url: "http://127.0.0.1:11434".to_string(),
            model: "llama3".to_string(),
            api_key: None,
        };
        assert_eq!(
            estimate_llm_cost_usd(&local, 2_000, 200),
            CostEstimate {
                usd: 0.0,
                unpriced: false
            }
        );

        let remote_custom = CallerConfig {
            provider_id: Some("openai-compatible".to_string()),
            kind: Some(ProviderKind::OpenAiCompatible),
            base_url: "https://gateway.example.org".to_string(),
            model: "custom".to_string(),
            api_key: None,
        };
        assert!(estimate_llm_cost_usd(&remote_custom, 2_000, 200).unpriced);

        let openai = CallerConfig {
            provider_id: Some("openai".to_string()),
            kind: Some(ProviderKind::OpenAi),
            base_url: "https://api.openai.com".to_string(),
            model: "gpt-4o-mini".to_string(),
            api_key: Some("k".to_string()),
        };
        let openai_est = estimate_llm_cost_usd(&openai, 4_000, 400);
        assert!(openai_est.usd > 0.0 && !openai_est.unpriced);

        let elevenlabs_stt = SttConfig {
            provider_id: Some("elevenlabs".to_string()),
            api: crate::speech::SttApi::ElevenLabs,
            base_url: "https://api.elevenlabs.io".to_string(),
            model: "scribe_v1".to_string(),
            language: None,
            api_key: Some("k".to_string()),
        };
        let stt_est = estimate_stt_cost_usd(&elevenlabs_stt, 36_000);
        assert!(stt_est.usd > 0.0 && !stt_est.unpriced);

        let tts = TtsConfig {
            provider_id: Some("openai".to_string()),
            api: crate::speech::TtsApi::OpenAiCompatible,
            base_url: "https://api.openai.com".to_string(),
            model: "tts-1".to_string(),
            voice: Some("alloy".to_string()),
            api_key: Some("k".to_string()),
        };
        let tts_est = estimate_tts_cost_usd(&tts, "1234 Firwood Lane, Cedar Hollow");
        assert!(tts_est.usd > 0.0 && !tts_est.unpriced);
    }
}
