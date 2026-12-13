//! Codex API estimates shared by session imports and missing-price backfills.

use super::calculator::ModelPricing;
use rust_decimal::Decimal;
use serde_json::Value;

pub(crate) fn fast_tier(settings: &Value) -> Option<bool> {
    settings
        .get("service_tier")
        .map(|tier| matches!(tier.as_str(), Some("priority" | "fast")))
}

/// `thread_settings_applied` carries a complete `ThreadSettingsSnapshot`.
pub(crate) fn snapshot_fast(thread_settings: &Value) -> bool {
    fast_tier(thread_settings).unwrap_or(false)
}

#[allow(dead_code)]
pub(crate) fn response_tier(value: &Value) -> Option<bool> {
    let reported = |v: &Value| {
        v.get("service_tier")?
            .as_str()
            .filter(|tier| !tier.is_empty())
            .map(|tier| matches!(tier, "priority" | "fast"))
    };
    value
        .get("response")
        .and_then(reported)
        .or_else(|| reported(value))
}

#[allow(dead_code)]
pub(crate) fn stream_fast(events: &[Value], requested_fast: bool) -> bool {
    events
        .iter()
        .rev()
        .find_map(response_tier)
        .unwrap_or(requested_fast)
}

#[allow(dead_code)]
pub(crate) fn proxy_multiplier(app: &str, model: &str, fast: bool, provider: Decimal) -> Decimal {
    if app == "codex" {
        provider * multiplier(model, fast)
    } else {
        provider
    }
}

pub(crate) fn supports_tiers(model: &str) -> bool {
    let normalized = crate::services::usage_stats::codex_pricing_model(model);
    matches!(
        normalized.as_str(),
        "gpt-6.3-astra"
            | "gpt-6.2-astra"
            | "gpt-6.2-sol"
            | "gpt-6.1-sol"
            | "gpt-6.1-terra"
            | "gpt-6-astra"
            | "gpt-6-sol"
            | "gpt-6-luna"
    )
}

pub(crate) fn multiplier(model: &str, fast: bool) -> Decimal {
    if fast && supports_tiers(model) {
        Decimal::TWO
    } else {
        Decimal::ONE
    }
}

pub(crate) const LONG_CONTEXT_THRESHOLD: u32 = 272_000;

pub(crate) fn adjust_context(price: &mut ModelPricing, app: &str, model: &str, input: u32) {
    if app == "codex" && input > LONG_CONTEXT_THRESHOLD && supports_tiers(model) {
        price.input_cost_per_million *= Decimal::TWO;
        price.output_cost_per_million *= Decimal::new(15, 1);
        price.cache_read_cost_per_million *= Decimal::TWO;
        price.cache_creation_cost_per_million *= Decimal::TWO;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fast_stacks_only_for_supported_codex_models() {
        let provider = Decimal::new(75, 2);
        for model in [
            "gpt-6.3-astra",
            "OpenAI/GPT-6.1-SOL@HIGH",
            "gpt-6.2-astra-2026-07-01",
        ] {
            assert_eq!(
                proxy_multiplier("codex", model, true, provider),
                Decimal::new(15, 1)
            );
            assert_eq!(proxy_multiplier("codex", model, false, provider), provider);
            assert_eq!(proxy_multiplier("claude", model, true, provider), provider);
        }
        assert_eq!(
            proxy_multiplier("codex", "gpt-6.3-astra-custom", true, provider),
            provider
        );
    }

    #[test]
    fn adjust_context_doubles_long_context_codex_tiers() {
        let mut price = ModelPricing::from_strings("2", "10", "0.10", "2.50").unwrap();
        adjust_context(&mut price, "codex", "gpt-6.2-sol", 300_000);
        assert_eq!(price.input_cost_per_million, Decimal::from(4));
        assert_eq!(price.output_cost_per_million, Decimal::from(15));
        assert_eq!(price.cache_read_cost_per_million, Decimal::new(20, 2));
        assert_eq!(price.cache_creation_cost_per_million, Decimal::from(5));
    }

    #[test]
    fn snapshot_fast_clears_when_service_tier_absent() {
        assert!(snapshot_fast(&json!({"service_tier": "priority"})));
        assert!(snapshot_fast(&json!({"service_tier": "fast"})));
        assert!(!snapshot_fast(&json!({"service_tier": "default"})));
        assert!(!snapshot_fast(&json!({})));
    }
}
