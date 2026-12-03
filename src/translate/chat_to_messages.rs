//! An OpenAI client talking to a provider that speaks Anthropic.

use serde_json::{Map, Value, json};

use super::{array, copy, text};
use crate::{config::Provider, usage::Usage};

/// Anthropic requires a limit. This one is used when an OpenAI client sends none.
const DEFAULT_MAX_TOKENS: u32 = 16_384;

pub fn request(body: &Value, model: &str, provider: &Provider) -> Result<Value, String> {
    let mut out = Map::new();
    out.insert("model".into(), model.into());
    let mut system = Vec::new();
    let mut messages: Vec<Value> = Vec::new();

    for message in array(&body["messages"]) {
        let content = &message["content"];
        let (role, blocks) = match text(&message["role"]) {
            "system" | "developer" => {
                system.extend(blocks(content)?);
                continue;
            }
            "assistant" => {
                let mut b = blocks(content)?;
                for call in array(&message["tool_calls"]) {
                    let function = &call["function"];
                    let arguments = match text(&function["arguments"]) {
                        "" => "{}",
                        a => a,
                    };
                    let input: Value = serde_json::from_str(arguments)
                        .map_err(|_| format!("arguments for {} are not valid JSON", function["name"]))?;
                    b.push(json!({"type": "tool_use", "id": call["id"], "name": function["name"], "input": input}));
                }
                ("assistant", b)
            }
            "tool" => {
                let result = json!({"type": "tool_result", "tool_use_id": message["tool_call_id"],
                                    "content": blocks(content)?});
                ("user", vec![result])
            }
            _ => ("user", blocks(content)?),
        };
        // Results of parallel tool calls must arrive together in one message.
        match messages.last_mut() {
            Some(last) if last["role"] == role => {
                last["content"].as_array_mut().expect("always built as an array").extend(blocks);
            }
            _ => messages.push(json!({"role": role, "content": blocks})),
        }
    }
    if !system.is_empty() {
        out.insert("system".into(), system.into());
    }
    out.insert("messages".into(), messages.into());

    let tools: Vec<Value> = array(&body["tools"])
        .iter()
        .filter(|t| t["type"] == "function")
        .map(|t| {
            let f = &t["function"];
            let schema = f.get("parameters").cloned().unwrap_or(json!({"type": "object"}));
            json!({"name": f["name"], "description": text(&f["description"]), "input_schema": schema})
        })
        .collect();
    if !tools.is_empty() {
        out.insert("tools".into(), tools.into());
        let choice = &body["tool_choice"];
        let mut mapped = match choice.as_str() {
            Some("required") => json!({"type": "any"}),
            Some("none") => json!({"type": "none"}),
            None if choice.is_object() => json!({"type": "tool", "name": choice["function"]["name"]}),
            _ => json!({"type": "auto"}),
        };
        if body["parallel_tool_calls"] == false && mapped["type"] != "none" {
            mapped["disable_parallel_tool_use"] = true.into();
        }
        out.insert("tool_choice".into(), mapped);
    }

    let limit = [&body["max_completion_tokens"], &body["max_tokens"]].into_iter().find(|v| v.is_number());
    out.insert("max_tokens".into(), limit.cloned().unwrap_or(DEFAULT_MAX_TOKENS.into()));
    copy(
        body,
        &mut out,
        &[("temperature", "temperature"), ("top_p", "top_p"), ("stream", "stream")],
        &provider.drop_params,
    );
    match &body["stop"] {
        Value::String(s) => drop(out.insert("stop_sequences".into(), json!([s]))),
        Value::Array(a) => drop(out.insert("stop_sequences".into(), a.clone().into())),
        _ => {}
    }
    let mut config = Map::new();
    match text(&body["reasoning_effort"]) {
        "" => {}
        "none" | "minimal" => drop(config.insert("effort".into(), "low".into())),
        effort => drop(config.insert("effort".into(), effort.into())),
    }
    if body["response_format"]["type"] == "json_schema" {
        let schema = &body["response_format"]["json_schema"]["schema"];
        config.insert("format".into(), json!({"type": "json_schema", "schema": schema}));
    }
    if !config.is_empty() {
        out.insert("output_config".into(), config.into());
    }
    Ok(out.into())
}

fn blocks(content: &Value) -> Result<Vec<Value>, String> {
    if let Value::String(s) = content {
        // Anthropic rejects empty text.
        return Ok(if s.is_empty() { vec![] } else { vec![json!({"type": "text", "text": s})] });
    }
    array(content)
        .iter()
        .map(|part| match text(&part["type"]) {
            "text" => Ok(json!({"type": "text", "text": part["text"]})),
            "image_url" => {
                let url = text(&part["image_url"]["url"]);
                let source = match url.strip_prefix("data:").and_then(|d| d.split_once(";base64,")) {
                    Some((kind, data)) => json!({"type": "base64", "media_type": kind, "data": data}),
                    None => json!({"type": "url", "url": url}),
                };
                Ok(json!({"type": "image", "source": source}))
            }
            kind => Err(format!("this model's provider does not accept {kind} content")),
        })
        .collect()
}

fn finish_reason(stop: &str) -> &'static str {
    match stop {
        "max_tokens" | "model_context_window_exceeded" => "length",
        "tool_use" => "tool_calls",
        "refusal" => "content_filter",
        _ => "stop",
    }
}

fn usage_json(u: &Usage) -> Value {
    let output = u.output.unwrap_or(0);
    json!({
        "prompt_tokens": u.prompt(), "completion_tokens": output, "total_tokens": u.prompt() + output,
        "prompt_tokens_details": {"cached_tokens": u.cache_read},
    })
}

pub fn response(body: &Value, model: &str, usage: &Usage) -> Value {
    let content = array(&body["content"]);
    let all = |kind: &str, field: &str| -> String {
        content.iter().filter(|b| b["type"] == kind).map(|b| text(&b[field])).collect()
    };
    let calls: Vec<Value> = content
        .iter()
        .filter(|b| b["type"] == "tool_use")
        .map(|b| {
            json!({"id": b["id"], "type": "function",
                   "function": {"name": b["name"], "arguments": b["input"].to_string()}})
        })
        .collect();
    let answer = all("text", "text");
    let mut message = json!({"role": "assistant", "content": answer});
    if !calls.is_empty() {
        message["tool_calls"] = calls.into();
        if answer.is_empty() {
            message["content"] = Value::Null;
        }
    }
    let thinking = all("thinking", "thinking");
    if !thinking.is_empty() {
        message["reasoning_content"] = thinking.into();
    }
    json!({
        "id": body["id"], "object": "chat.completion", "created": chrono::Utc::now().timestamp(), "model": model,
        "choices": [{"index": 0, "message": message, "finish_reason": finish_reason(text(&body["stop_reason"]))}],
        "usage": usage_json(usage),
    })
}

/// Turns an Anthropic stream into an OpenAI one.
pub struct Stream {
    id: String,
    created: i64,
    model: String,
    tools: i64,
    /// Whether the open tool call has received any arguments yet.
    arguments: Option<bool>,
    finish: Option<&'static str>,
}

impl Stream {
    pub fn new(model: &str) -> Self {
        Self {
            id: format!("chatcmpl-{:016x}", rand::random::<u64>()),
            created: chrono::Utc::now().timestamp(),
            model: model.into(),
            tools: 0,
            arguments: None,
            finish: None,
        }
    }

    pub fn feed(&mut self, event: &Value) -> Option<Value> {
        let call = |index: i64, v: Value| {
            let mut v = v;
            v["index"] = index.into();
            json!({"tool_calls": [v]})
        };
        let delta = match text(&event["type"]) {
            "message_start" => json!({"role": "assistant", "content": ""}),
            "content_block_start" if event["content_block"]["type"] == "tool_use" => {
                let block = &event["content_block"];
                self.tools += 1;
                self.arguments = Some(false);
                let function = json!({"name": block["name"], "arguments": ""});
                call(self.tools - 1, json!({"id": block["id"], "type": "function", "function": function}))
            }
            "content_block_delta" => {
                let d = &event["delta"];
                match text(&d["type"]) {
                    "text_delta" => json!({"content": d["text"]}),
                    "thinking_delta" => json!({"reasoning_content": d["thinking"]}),
                    "input_json_delta" if self.arguments.is_some() && d["partial_json"] != "" => {
                        self.arguments = Some(true);
                        call(self.tools - 1, json!({"function": {"arguments": d["partial_json"]}}))
                    }
                    _ => return None,
                }
            }
            // A tool without parameters sends none, but OpenAI clients parse the arguments as JSON.
            "content_block_stop" if self.arguments.take() == Some(false) => {
                call(self.tools - 1, json!({"function": {"arguments": "{}"}}))
            }
            "message_delta" => {
                self.finish = event["delta"]["stop_reason"].as_str().map(finish_reason).or(self.finish);
                return None;
            }
            _ => return None,
        };
        Some(self.chunk(json!([{"index": 0, "delta": delta, "finish_reason": null}])))
    }

    /// None when the provider stopped before finishing its answer.
    pub fn finish(&self, usage: &Usage, include_usage: bool) -> Option<Vec<Value>> {
        let mut out = vec![self.chunk(json!([{"index": 0, "delta": {}, "finish_reason": self.finish?}]))];
        if include_usage {
            let mut last = self.chunk(json!([]));
            last["usage"] = usage_json(usage);
            out.push(last);
        }
        Some(out)
    }

    fn chunk(&self, choices: Value) -> Value {
        json!({"id": self.id, "object": "chat.completion.chunk", "created": self.created, "model": self.model,
               "choices": choices})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anthropic() -> Provider {
        toml::from_str(include_str!("../../providers/anthropic.toml")).unwrap()
    }

    #[test]
    fn parallel_tool_results_arrive_in_one_message() {
        let body = json!({
            "temperature": 0.7, "stop": "END", "reasoning_effort": "high",
            "messages": [
                {"role": "developer", "content": "rules"},
                {"role": "user", "content": [{"type": "text", "text": "look"},
                    {"type": "image_url", "image_url": {"url": "data:image/png;base64,AA"}}]},
                {"role": "assistant", "content": null, "tool_calls": [
                    {"id": "a", "type": "function", "function": {"name": "f", "arguments": "{\"x\":1}"}},
                    {"id": "b", "type": "function", "function": {"name": "g", "arguments": ""}}]},
                {"role": "tool", "tool_call_id": "a", "content": "1"},
                {"role": "tool", "tool_call_id": "b", "content": "2"}
            ],
            "tools": [{"type": "function", "function": {"name": "f"}}]
        });
        let out = request(&body, "claude-opus-5-5", &anthropic()).unwrap();
        let m = array(&out["messages"]);
        assert_eq!(m.len(), 3);
        assert_eq!(m[0]["content"][1]["source"]["media_type"], "image/png");
        assert_eq!(m[1]["content"][1]["input"], json!({}));
        assert_eq!(array(&m[2]["content"]).len(), 2);
        assert_eq!(out["system"][0]["text"], "rules");
        assert_eq!(out["stop_sequences"], json!(["END"]));
        assert_eq!(out["output_config"]["effort"], "high");
        assert!(out.get("temperature").is_none(), "Claude rejects it");
        assert_eq!(out["max_tokens"], DEFAULT_MAX_TOKENS);
    }

    #[test]
    fn stream_gives_openai_clients_valid_tool_calls() {
        let mut s = Stream::new("m");
        let block = |name: &str| json!({"type": "content_block_start",
            "content_block": {"type": "tool_use", "id": name, "name": name, "input": {}}});
        let json_delta = |j: &str| json!({"type": "content_block_delta",
            "delta": {"type": "input_json_delta", "partial_json": j}});
        let stop = json!({"type": "content_block_stop"});
        let events = [
            json!({"type": "message_start"}),
            json!({"type": "content_block_delta", "delta": {"type": "text_delta", "text": "hi"}}),
            stop.clone(),
            block("f"), json_delta(""), json_delta("{\"a\":"), json_delta("1}"), stop.clone(),
            block("g"), stop,
            json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"}}),
        ];
        let chunks: Vec<Value> = events.iter().filter_map(|e| s.feed(e)).collect();
        let mut arguments = vec![String::new(); 2];
        for call in chunks.iter().flat_map(|c| array(&c["choices"][0]["delta"]["tool_calls"])) {
            arguments[call["index"].as_u64().unwrap() as usize] += text(&call["function"]["arguments"]);
        }
        assert_eq!(arguments, ["{\"a\":1}", "{}"]);
        let end = s.finish(&Usage { input: Some(3), cache_read: 4, output: Some(5), ..Default::default() }, true);
        let end = end.unwrap();
        assert_eq!(end[0]["choices"][0]["finish_reason"], "tool_calls");
        assert_eq!(end[1]["usage"]["total_tokens"], 12);
        assert!(Stream::new("m").finish(&Usage::default(), true).is_none());
    }
}
