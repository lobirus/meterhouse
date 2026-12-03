//! Token counts, as each protocol reports them, and what they cost.

use serde_json::Value;

use crate::config::{ModelPrice, Price};

/// `input` never includes cached tokens, whichever way the provider counts them.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Usage {
    pub input: Option<i64>,
    pub cache_read: i64,
    pub cache_write: i64,
    pub cache_write_1h: i64,
    pub output: Option<i64>,
    /// Dollars, when the provider states the cost itself.
    pub reported_cost: Option<f64>,
}

impl Usage {
    /// Reads a `usage` object from any supported API. Anthropic streams report usage in
    /// parts, so fields that are absent keep their earlier value.
    pub fn read(&mut self, usage: &Value) {
        let n = |path: &str| usage.pointer(path).and_then(Value::as_i64);
        if let Some(cost) = usage.get("cost").and_then(Value::as_f64) {
            self.reported_cost = Some(cost);
        }
        // Chat Completions
        if let Some(prompt) = n("/prompt_tokens") {
            self.cache_read = n("/prompt_tokens_details/cached_tokens").unwrap_or(0);
            self.cache_write = n("/prompt_tokens_details/cache_write_tokens").unwrap_or(0);
            self.input = Some((prompt - self.cache_read - self.cache_write).max(0));
            self.output = Some(n("/completion_tokens").unwrap_or(0));
            return;
        }
        // Responses, and the Realtime API
        if let Some(cached) = n("/input_tokens_details/cached_tokens").or_else(|| n("/input_token_details/cached_tokens")) {
            self.cache_read = cached;
            self.input = n("/input_tokens").map(|i| (i - cached).max(0));
            self.output = n("/output_tokens");
            return;
        }
        // Messages
        self.input = n("/input_tokens").or(self.input);
        self.output = n("/output_tokens").or(self.output);
        self.cache_read = n("/cache_read_input_tokens").unwrap_or(self.cache_read);
        if let Some(total) = n("/cache_creation_input_tokens") {
            if let Some(hour) = n("/cache_creation/ephemeral_1h_input_tokens") {
                self.cache_write_1h = hour;
            }
            self.cache_write = (total - self.cache_write_1h).max(0);
        }
    }

    pub fn prompt(&self) -> i64 {
        self.input.unwrap_or(0) + self.cache_read + self.cache_write + self.cache_write_1h
    }

    /// Cost in billionths of a dollar, or None when tokens are unknown.
    pub fn cost(&self, model: &ModelPrice) -> Option<i64> {
        let (input, output) = (self.input?, self.output?);
        let prompt = self.prompt();
        let p: &Price = model
            .tiers
            .iter()
            .filter(|t| prompt >= t.min_prompt_tokens)
            .max_by_key(|t| t.min_prompt_tokens)
            .map_or(&model.price, |t| &t.price);
        let write = p.cache_write.unwrap_or(p.input);
        let dollars_per_million = input as f64 * p.input
            + output as f64 * p.output
            + self.cache_read as f64 * p.cache_read.unwrap_or(p.input)
            + self.cache_write as f64 * write
            + self.cache_write_1h as f64 * p.cache_write_1h.unwrap_or(write);
        Some((dollars_per_million * 1000.0).round() as i64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(v: Value) -> Usage {
        let mut u = Usage::default();
        u.read(&v);
        u
    }

    #[test]
    fn cached_tokens_are_never_counted_twice() {
        let chat = read(json!({"prompt_tokens": 100, "completion_tokens": 7,
                               "prompt_tokens_details": {"cached_tokens": 60}}));
        let responses = read(json!({"input_tokens": 100, "output_tokens": 7,
                                    "input_tokens_details": {"cached_tokens": 60}}));
        let messages = read(json!({"input_tokens": 40, "output_tokens": 7, "cache_read_input_tokens": 60}));
        for u in [chat, responses, messages] {
            assert_eq!((u.input, u.cache_read, u.output, u.prompt()), (Some(40), 60, Some(7), 100));
        }
    }

    #[test]
    fn anthropic_stream_usage_arrives_in_parts() {
        let mut u = read(json!({"input_tokens": 10, "output_tokens": 1, "cache_creation_input_tokens": 500,
            "cache_creation": {"ephemeral_5m_input_tokens": 200, "ephemeral_1h_input_tokens": 300}}));
        u.read(&json!({"output_tokens": 42}));
        assert_eq!((u.input, u.output, u.cache_write, u.cache_write_1h), (Some(10), Some(42), 200, 300));
        // A later cumulative total must not erase the one-hour split.
        u.read(&json!({"output_tokens": 43, "cache_creation_input_tokens": 500}));
        assert_eq!((u.cache_write, u.cache_write_1h), (200, 300));
    }

    #[test]
    fn long_prompts_use_the_higher_tier() {
        let model: ModelPrice = toml::from_str(
            "input = 0.1\noutput = 0.5\n[[tiers]]\nmin_prompt_tokens = 100_001\ninput = 0.5\noutput = 2.5",
        )
        .unwrap();
        let cost = |input| Usage { input: Some(input), output: Some(1000), ..Default::default() }.cost(&model);
        assert_eq!(cost(100_000), Some(10_500_000)); // $0.0105
        assert_eq!(cost(200_000), Some(102_500_000)); // $0.1025
    }

    #[test]
    fn unknown_tokens_have_no_cost() {
        let model = ModelPrice { price: Price::default(), tiers: vec![] };
        assert_eq!(Usage::default().cost(&model), None);
    }
}
