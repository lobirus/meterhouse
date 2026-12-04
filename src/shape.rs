//! What a request looks like from the outside: what fills it, and who sent it.

use std::borrow::Cow;

use axum::http::{HeaderMap, header};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::proxy::Fields;

/// Kinds of requests that a model name can have a model for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum When {
    #[default]
    Any,
    /// A question without tools or much else.
    Short,
    /// About 100,000 tokens or more.
    Long,
    Pictures,
    Tools,
    /// The app asked for a lot of thinking.
    Thinking,
}

const INSTRUCTIONS: usize = 0;
const TOOLS: usize = 1;
const RESULTS: usize = 2;
const MESSAGES: usize = 3;
/// A picture is far longer as text than in tokens.
const PICTURE: usize = 4000;
/// A picture can be in the result of a tool, in a message. Nobody needs more than that.
const DEEPEST: usize = 3;

#[derive(Debug, Default)]
pub struct Shape {
    /// Characters of each part.
    parts: [usize; 4],
    pictures: bool,
    thinking: bool,
}

/// A message, or something in one.
#[derive(Deserialize)]
struct Item<'a> {
    #[serde(borrow, rename = "type")]
    kind: Option<Cow<'a, str>>,
    #[serde(borrow)]
    role: Option<Cow<'a, str>>,
    #[serde(borrow)]
    content: Option<&'a RawValue>,
}

impl Shape {
    pub fn read(fields: &Fields) -> Self {
        let mut shape = Self::default();
        let mut length = |part: usize, names: [&str; 2]| {
            shape.parts[part] += names.iter().filter_map(|name| fields.get(*name)).map(|v| v.get().len()).sum::<usize>();
        };
        length(INSTRUCTIONS, ["system", "instructions"]);
        length(TOOLS, ["tools", "functions"]);
        for name in ["messages", "input", "prompt"] {
            if let Some(value) = fields.get(name) {
                shape.add_all(value, MESSAGES, 0);
            }
        }
        #[derive(Deserialize)]
        struct Effort<'a> {
            #[serde(borrow)]
            effort: Option<Cow<'a, str>>,
        }
        let inside = ["reasoning", "output_config"].iter().filter_map(|name| fields.get(*name));
        let mut efforts: Vec<Cow<str>> = inside.filter_map(|v| serde_json::from_str::<Effort>(v.get()).ok()?.effort).collect();
        efforts.extend(fields.get("reasoning_effort").and_then(|v| serde_json::from_str::<Cow<str>>(v.get()).ok()));
        shape.thinking = efforts.iter().any(|e| ["high", "xhigh", "max"].contains(&e.as_ref()));
        shape
    }

    /// A text, or a list of messages or of what is in one.
    fn add_all(&mut self, value: &RawValue, part: usize, depth: usize) {
        match serde_json::from_str::<Vec<&RawValue>>(value.get()) {
            Ok(items) => items.into_iter().for_each(|item| self.add(item, part, depth)),
            Err(_) => self.parts[part] += value.get().len(),
        }
    }

    fn add(&mut self, value: &RawValue, part: usize, depth: usize) {
        let length = value.get().len();
        let Ok(item) = serde_json::from_str::<Item>(value.get()) else { return self.parts[part] += length };
        let (kind, role) = (item.kind.unwrap_or_default(), item.role.unwrap_or_default());
        let part = match role.as_ref() {
            "system" | "developer" => INSTRUCTIONS,
            "tool" | "function" => RESULTS,
            _ if kind.ends_with("_result") || kind.ends_with("_output") => RESULTS,
            _ => part,
        };
        if ["image", "image_url", "input_image"].contains(&kind.as_ref()) {
            self.pictures = true;
            self.parts[part] += length.min(PICTURE);
        } else if let Some(content) = item.content.filter(|c| c.get().starts_with('[') && depth < DEEPEST) {
            self.parts[part] += length - content.get().len();
            self.add_all(content, part, depth + 1);
        } else {
            self.parts[part] += length;
        }
    }

    pub fn is(&self, when: When) -> bool {
        let length: usize = self.parts.iter().sum();
        match when {
            When::Any => true,
            When::Short => length < 4_000 && self.parts[TOOLS] == 0,
            When::Long => length >= 400_000,
            When::Pictures => self.pictures,
            When::Tools => self.parts[TOOLS] > 0,
            When::Thinking => self.thinking,
        }
    }

    /// How many of these tokens each part took.
    pub fn split(&self, tokens: i64) -> Option<Vec<i64>> {
        let all: usize = self.parts.iter().sum();
        (all > 0 && tokens > 0).then(|| self.parts.iter().map(|part| (tokens as f64 * *part as f64 / all as f64).round() as i64).collect())
    }
}

fn text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok().map(str::trim).filter(|t| !t.is_empty())
}

/// The program that sent a request. Apps can give their name, as they do for OpenRouter.
pub fn app(headers: &HeaderMap) -> Option<String> {
    let name = match text(headers, "x-title") {
        Some(title) => title,
        None => {
            let product = text(headers, header::USER_AGENT.as_str())?.split([' ', '(']).next()?;
            // Without the version.
            match product.rsplit_once('/') {
                Some((name, version)) if version.trim_start_matches('v').starts_with(|c: char| c.is_ascii_digit()) => name,
                _ => product,
            }
        }
    };
    let name = match name {
        "claude-cli" => "Claude Code",
        "codex_cli_rs" | "codex_exec" | "codex-tui" => "Codex",
        "opencode" => "OpenCode",
        "Mozilla" => "Browser",
        name => name,
    };
    Some(name.chars().take(64).collect())
}

/// The conversation a request belongs to, if the client says which one it is.
pub fn session(headers: &HeaderMap) -> Option<String> {
    let names = ["x-session-id", "session_id", "x-session-affinity", "x-opencode-session", "x-claude-code-session-id", "session-id", "conversation_id"];
    Some(names.iter().find_map(|name| text(headers, name))?.chars().take(100).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn shape(body: serde_json::Value) -> Shape {
        Shape::read(&serde_json::from_str(&body.to_string()).unwrap())
    }

    #[test]
    fn every_api_has_the_same_parts() {
        let (long, tool) = ("x".repeat(900), json!([{"name": "find", "description": "y".repeat(2000)}]));
        let messages = shape(json!({"model": "m", "system": long, "tools": tool, "messages": [
            {"role": "user", "content": "hello"},
            {"role": "user", "content": [{"type": "tool_result", "content": [{"type": "text", "text": "z".repeat(4000)}]}]},
        ]}));
        let chat = shape(json!({"tools": tool, "messages": [
            {"role": "system", "content": long}, {"role": "user", "content": "hello"}, {"role": "tool", "content": "z".repeat(4000)},
        ]}));
        let responses = shape(json!({"instructions": long, "tools": tool, "input": [
            {"role": "user", "content": "hello"}, {"type": "function_call_output", "output": "z".repeat(4000)},
        ]}));
        for s in [messages, chat, responses] {
            let parts = s.split(1000).unwrap();
            assert!(parts.iter().zip([130, 290, 575, 5]).all(|(part, about)| part.abs_diff(about) < 15), "{parts:?}");
            assert!(s.is(When::Tools) && !s.is(When::Short) && !s.is(When::Pictures));
        }
    }

    #[test]
    fn pictures_and_thinking_are_noticed() {
        let picture = shape(json!({"messages": [{"role": "user", "content": [{"type": "image_url", "image_url": {"url": "x".repeat(900_000)}}]}]}));
        assert!(picture.is(When::Pictures) && !picture.is(When::Long));
        assert!(shape(json!({"input": "why?", "reasoning": {"effort": "high"}})).is(When::Thinking));
        assert!(shape(json!({"input": "why?"})).is(When::Short));
        assert!(Shape::default().split(5).is_none());
    }

    #[test]
    fn a_request_can_be_nested_deeply() {
        let deep = format!(r#"{{"messages": {}"hi"{}}}"#, r#"[{"content":"#.repeat(200_000), "}]".repeat(200_000));
        assert!(Shape::read(&serde_json::from_str(&deep).unwrap()).is(When::Long));
    }

    #[test]
    fn apps_are_known_by_name() {
        let name = |agent: &str| app(&HeaderMap::from_iter([(header::USER_AGENT, agent.parse().unwrap())]));
        assert_eq!(name("claude-cli/2.1.4 (external, cli)").unwrap(), "Claude Code");
        assert_eq!(name("OpenAI/Python 1.99.0").unwrap(), "OpenAI/Python");
        assert_eq!(name("curl/8.7.1").unwrap(), "curl");
        assert_eq!(app(&HeaderMap::new()), None);
    }
}
