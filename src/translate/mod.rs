//! Translation between OpenAI's two protocols and Anthropic's, for providers that do not speak all of them.

pub mod chat_to_messages;
pub mod messages_to_chat;
pub mod responses_to_chat;

use serde_json::{Map, Value};

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn array(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// Copies fields that mean the same in both protocols.
fn copy(from: &Value, to: &mut Map<String, Value>, fields: &[(&str, &str)], drop: &[String]) {
    for (source, target) in fields {
        match from.get(source) {
            Some(v) if !v.is_null() && !drop.iter().any(|d| d == source) => {
                to.insert(target.to_string(), v.clone());
            }
            _ => {}
        }
    }
}
