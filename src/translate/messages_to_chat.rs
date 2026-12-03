//! An Anthropic client (such as Claude Code) talking to a provider that speaks OpenAI.

use serde_json::{Map, Value, json};

use super::{array, copy, text};
use crate::{config::Provider, usage::Usage};

pub fn request(body: &Value, model: &str, provider: &Provider) -> Result<Value, String> {
    let mut out = Map::new();
    out.insert("model".into(), model.into());
    let mut messages = Vec::new();

    let system = joined_text(&body["system"]);
    if !system.is_empty() {
        messages.push(json!({"role": "system", "content": system}));
    }
    for message in array(&body["messages"]) {
        match text(&message["role"]) {
            "assistant" => messages.push(assistant(message, provider)),
            // Many on-prem chat templates refuse a system message after the first one.
            "system" => {
                let note = format!("<system-reminder>\n{}\n</system-reminder>", joined_text(&message["content"]));
                push_user(note.into(), &mut messages);
            }
            _ => user(message, &mut messages)?,
        }
    }
    out.insert("messages".into(), messages.into());

    // Tools without a schema, such as web_search, run on Anthropic's own servers.
    let all = array(&body["tools"]);
    let tools: Vec<Value> = all
        .iter()
        .filter(|t| t.get("input_schema").is_some())
        .map(|t| {
            json!({"type": "function", "function": {
                "name": t["name"], "description": t["description"], "parameters": t["input_schema"]}})
        })
        .collect();
    if tools.is_empty() && !all.is_empty() {
        return Err(format!("{} runs only on Anthropic, and this model is served elsewhere", text(&all[0]["name"])));
    }
    if !tools.is_empty() {
        out.insert("tools".into(), tools.into());
        let choice = &body["tool_choice"];
        let mapped = match text(&choice["type"]) {
            "any" => Some(json!("required")),
            "none" => Some(json!("none")),
            "tool" => Some(json!({"type": "function", "function": {"name": choice["name"]}})),
            _ => None,
        };
        out.extend(mapped.map(|c| ("tool_choice".to_string(), c)));
        if choice["disable_parallel_tool_use"] == true {
            out.insert("parallel_tool_calls".into(), false.into());
        }
    }

    copy(
        body,
        &mut out,
        &[
            ("max_tokens", &provider.max_tokens_field),
            ("temperature", "temperature"),
            ("top_p", "top_p"),
            ("stop_sequences", "stop"),
        ],
        &provider.drop_params,
    );
    let config = &body["output_config"];
    if provider.reasoning_effort && config["effort"].is_string() {
        let effort = match text(&config["effort"]) {
            "low" => "low",
            "medium" => "medium",
            _ => "high",
        };
        out.insert("reasoning_effort".into(), effort.into());
    }
    if config["format"]["type"] == "json_schema" {
        out.insert(
            "response_format".into(),
            json!({"type": "json_schema", "json_schema": {
                "name": "output", "strict": true, "schema": config["format"]["schema"]}}),
        );
    }
    if body["stream"] == true {
        out.insert("stream".into(), true.into());
        out.insert("stream_options".into(), json!({"include_usage": true}));
    }
    Ok(out.into())
}

fn joined_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        _ => array(content)
            .iter()
            .filter(|b| b["type"] == "text")
            .map(|b| text(&b["text"]))
            .collect::<Vec<_>>()
            .join("\n\n"),
    }
}

fn assistant(message: &Value, provider: &Provider) -> Value {
    let blocks = array(&message["content"]);
    let mut out = json!({"role": "assistant", "content": joined_text(&message["content"])});
    let calls: Vec<Value> = blocks
        .iter()
        .filter(|b| b["type"] == "tool_use")
        .map(|b| {
            json!({"id": b["id"], "type": "function",
                   "function": {"name": b["name"], "arguments": b["input"].to_string()}})
        })
        .collect();
    if !calls.is_empty() {
        out["tool_calls"] = calls.into();
    }
    // Reasoning models expect their own earlier reasoning back while they use tools.
    if let Some(field) = &provider.reasoning_field {
        let thinking: String =
            blocks.iter().filter(|b| b["type"] == "thinking").map(|b| text(&b["thinking"])).collect();
        if !thinking.is_empty() {
            out[field.as_str()] = thinking.into();
        }
    }
    out
}

fn user(message: &Value, out: &mut Vec<Value>) -> Result<(), String> {
    if let Value::String(s) = &message["content"] {
        push_user(s.clone().into(), out);
        return Ok(());
    }
    let mut parts = Vec::new();
    for block in array(&message["content"]) {
        if block["type"] == "tool_result" {
            let content = &block["content"];
            out.push(json!({"role": "tool", "tool_call_id": block["tool_use_id"], "content": joined_text(content)}));
            // Tool messages hold only text, so anything else follows in a user message.
            for inner in array(content).iter().filter(|b| b["type"] != "text") {
                parts.extend(part(inner)?);
            }
        } else {
            parts.extend(part(block)?);
        }
    }
    if parts.is_empty() {
        return Ok(());
    }
    // Plain text is what every on-prem chat template accepts.
    let content = if parts.iter().all(|p| p["type"] == "text") {
        parts.iter().map(|p| text(&p["text"])).collect::<Vec<_>>().join("\n\n").into()
    } else {
        Value::from(parts)
    };
    push_user(content, out);
    Ok(())
}

/// Some chat templates also refuse two user messages in a row, so text is joined to the last one.
pub fn push_user(content: Value, out: &mut Vec<Value>) {
    if let (Some(last), Value::String(new)) = (out.last_mut(), &content) {
        if let (true, Value::String(old)) = (last["role"] == "user", &mut last["content"]) {
            old.push_str("\n\n");
            old.push_str(new);
            return;
        }
    }
    out.push(json!({"role": "user", "content": content}));
}

fn part(block: &Value) -> Result<Option<Value>, String> {
    let source = &block["source"];
    Ok(match (text(&block["type"]), text(&source["type"])) {
        ("text", _) => Some(json!({"type": "text", "text": block["text"]})),
        ("image", "base64") => {
            let url = format!("data:{};base64,{}", text(&source["media_type"]), text(&source["data"]));
            Some(json!({"type": "image_url", "image_url": {"url": url}}))
        }
        ("image", "url") => Some(json!({"type": "image_url", "image_url": {"url": source["url"]}})),
        ("document", "text") => Some(json!({"type": "text", "text": source["data"]})),
        // Names of tools the client loaded on demand. The tools themselves are in `tools`.
        ("tool_reference", _) => None,
        (kind, _) => return Err(format!("this model's provider does not accept {kind} content")),
    })
}

fn stop_reason(finish: &str) -> &'static str {
    match finish {
        "length" => "max_tokens",
        "tool_calls" | "function_call" => "tool_use",
        "content_filter" => "refusal",
        _ => "end_turn",
    }
}

fn usage_json(u: &Usage) -> Value {
    json!({
        "input_tokens": u.input.unwrap_or(0),
        "cache_read_input_tokens": u.cache_read,
        "cache_creation_input_tokens": u.cache_write,
        "output_tokens": u.output.unwrap_or(0),
    })
}

fn reasoning(v: &Value) -> &str {
    v["reasoning_content"].as_str().or(v["reasoning"].as_str()).unwrap_or_default()
}

pub fn response(body: &Value, model: &str, usage: &Usage) -> Value {
    let choice = &body["choices"][0];
    let message = &choice["message"];
    let mut content = Vec::new();
    if !reasoning(message).is_empty() {
        content.push(json!({"type": "thinking", "thinking": reasoning(message), "signature": ""}));
    }
    if !text(&message["content"]).is_empty() {
        content.push(json!({"type": "text", "text": message["content"]}));
    }
    for call in array(&message["tool_calls"]) {
        let input: Value = serde_json::from_str(text(&call["function"]["arguments"])).unwrap_or(json!({}));
        content.push(json!({"type": "tool_use", "id": call["id"], "name": call["function"]["name"], "input": input}));
    }
    json!({
        "id": body["id"], "type": "message", "role": "assistant", "model": model, "content": content,
        "stop_reason": stop_reason(text(&choice["finish_reason"])), "stop_sequence": null,
        "usage": usage_json(usage),
    })
}

#[derive(PartialEq, Clone, Copy)]
enum Block {
    Thinking,
    Text,
    Tool(i64),
}

/// Turns an OpenAI stream into an Anthropic one.
#[derive(Default)]
pub struct Stream {
    open: Option<Block>,
    index: usize,
    stop: Option<&'static str>,
}

type Events = Vec<Value>;

impl Stream {
    pub fn start(&self, model: &str) -> Value {
        json!({"type": "message_start", "message": {
            "id": format!("msg_{:016x}", rand::random::<u64>()), "type": "message", "role": "assistant",
            "model": model, "content": [], "stop_reason": null, "stop_sequence": null,
            "usage": usage_json(&Usage::default())}})
    }

    pub fn feed(&mut self, chunk: &Value) -> Events {
        let mut out = Vec::new();
        let choice = &chunk["choices"][0];
        let delta = &choice["delta"];
        if !reasoning(delta).is_empty() {
            self.switch(Block::Thinking, || json!({"type": "thinking", "thinking": "", "signature": ""}), &mut out);
            self.delta(json!({"type": "thinking_delta", "thinking": reasoning(delta)}), &mut out);
        }
        if !text(&delta["content"]).is_empty() {
            self.switch(Block::Text, || json!({"type": "text", "text": ""}), &mut out);
            self.delta(json!({"type": "text_delta", "text": delta["content"]}), &mut out);
        }
        for call in array(&delta["tool_calls"]) {
            let function = &call["function"];
            let start = || {
                let id = match call["id"].as_str() {
                    Some(id) => id.to_string(),
                    None => format!("call_{:016x}", rand::random::<u64>()),
                };
                json!({"type": "tool_use", "id": id, "name": function["name"], "input": {}})
            };
            self.switch(Block::Tool(call["index"].as_i64().unwrap_or(0)), start, &mut out);
            if !text(&function["arguments"]).is_empty() {
                self.delta(json!({"type": "input_json_delta", "partial_json": function["arguments"]}), &mut out);
            }
        }
        if let Some(finish) = choice["finish_reason"].as_str() {
            self.stop = Some(stop_reason(finish));
        }
        out
    }

    /// None when the provider stopped before finishing its answer.
    pub fn finish(&mut self, usage: &Usage) -> Option<Events> {
        let stop = self.stop?;
        let mut out = Vec::new();
        self.close(&mut out);
        out.push(json!({"type": "message_delta", "delta": {"stop_reason": stop, "stop_sequence": null},
                        "usage": usage_json(usage)}));
        out.push(json!({"type": "message_stop"}));
        Some(out)
    }

    fn switch(&mut self, block: Block, start: impl FnOnce() -> Value, out: &mut Events) {
        if self.open != Some(block) {
            self.close(out);
            self.open = Some(block);
            out.push(json!({"type": "content_block_start", "index": self.index, "content_block": start()}));
        }
    }

    fn delta(&self, delta: Value, out: &mut Events) {
        out.push(json!({"type": "content_block_delta", "index": self.index, "delta": delta}));
    }

    fn close(&mut self, out: &mut Events) {
        if self.open.take().is_some() {
            out.push(json!({"type": "content_block_stop", "index": self.index}));
            self.index += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider(extra: &str) -> Provider {
        toml::from_str(&format!(
            "title = \"t\"\nbase_url = \"http://x\"\nauth = \"none\"\n{extra}\n[endpoints]\nchat = \"/c\""
        ))
        .unwrap()
    }

    #[test]
    fn a_coding_agent_turn_keeps_its_order() {
        let body = json!({
            "max_tokens": 100, "stream": true,
            "system": [{"type": "text", "text": "A"}, {"type": "text", "text": "B"}],
            "messages": [
                {"role": "user", "content": "hi"},
                {"role": "assistant", "content": [
                    {"type": "thinking", "thinking": "hmm", "signature": "s"},
                    {"type": "text", "text": "ok"},
                    {"type": "tool_use", "id": "t1", "name": "read", "input": {"p": 1}}]},
                {"role": "user", "content": [
                    {"type": "tool_result", "tool_use_id": "t1", "content": [
                        {"type": "text", "text": "file"},
                        {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AA"}}]},
                    {"type": "text", "text": "next"}]}
            ],
            "tools": [{"name": "read", "description": "d", "input_schema": {"type": "object"}},
                      {"type": "web_search_20250305", "name": "web_search"}],
            "tool_choice": {"type": "any"}
        });
        let out = request(&body, "m", &provider("reasoning_field = \"reasoning_content\"")).unwrap();
        let m = array(&out["messages"]);
        let roles: Vec<&str> = m.iter().map(|m| text(&m["role"])).collect();
        assert_eq!(roles, ["system", "user", "assistant", "tool", "user"]);
        assert_eq!(m[0]["content"], "A\n\nB");
        assert_eq!(m[2]["reasoning_content"], "hmm");
        assert_eq!(m[2]["tool_calls"][0]["function"]["arguments"], "{\"p\":1}");
        assert_eq!(m[3], json!({"role": "tool", "tool_call_id": "t1", "content": "file"}));
        assert_eq!(m[4]["content"][0]["image_url"]["url"], "data:image/png;base64,AA");
        assert_eq!(array(&out["tools"]).len(), 1);
        assert_eq!(out["tool_choice"], "required");
        assert_eq!(out["stream_options"]["include_usage"], true);
        assert_eq!(out["max_tokens"], 100);
    }

    #[test]
    fn later_system_messages_join_the_user_message() {
        let body = json!({"system": "S", "messages": [
            {"role": "user", "content": "hi"}, {"role": "system", "content": "note"}, {"role": "user", "content": "go"}]});
        let out = request(&body, "m", &provider("")).unwrap();
        assert_eq!(out["messages"], json!([
            {"role": "system", "content": "S"},
            {"role": "user", "content": "hi\n\n<system-reminder>\nnote\n</system-reminder>\n\ngo"}]));
    }

    #[test]
    fn what_cannot_be_translated_is_refused() {
        let search = json!({"messages": [], "tools": [{"type": "web_search_20250305", "name": "web_search"}]});
        assert!(request(&search, "m", &provider("")).unwrap_err().contains("web_search"));
        let pdf = json!({"messages": [{"role": "user", "content": [
            {"type": "document", "source": {"type": "base64", "data": "x"}}]}]});
        assert!(request(&pdf, "m", &provider("")).unwrap_err().contains("document"));
    }

    #[test]
    fn stream_has_one_block_at_a_time() {
        let mut s = Stream::default();
        let delta = |d: Value| json!({"choices": [{"delta": d}]});
        let call = |i: i64, v: Value| {
            let mut v = v;
            v["index"] = i.into();
            delta(json!({"tool_calls": [v]}))
        };
        let mut events = Vec::new();
        for chunk in [
            delta(json!({"role": "assistant", "content": ""})),
            delta(json!({"reasoning": "think"})),
            delta(json!({"content": "text"})),
            call(0, json!({"id": "a", "function": {"name": "f", "arguments": "{\"x\""}})),
            call(0, json!({"function": {"arguments": ":1}"}})),
            call(1, json!({"id": "b", "function": {"name": "g", "arguments": "{}"}})),
            json!({"choices": [{"delta": {}, "finish_reason": "tool_calls"}]}),
            json!({"choices": [], "usage": {}}),
        ] {
            events.extend(s.feed(&chunk));
        }
        events.extend(s.finish(&Usage { input: Some(5), output: Some(6), ..Default::default() }).unwrap());
        let got: Vec<String> = events
            .iter()
            .map(|e| {
                let kind = text(&e["type"]).trim_start_matches("content_block_");
                format!("{kind}{}", e["index"].as_i64().map(|i| i.to_string()).unwrap_or_default())
            })
            .collect();
        assert_eq!(
            got.join(" "),
            "start0 delta0 stop0 start1 delta1 stop1 start2 delta2 delta2 stop2 start3 delta3 stop3 message_delta message_stop"
        );
        let end = &events[events.len() - 2];
        assert_eq!((&end["delta"]["stop_reason"], &end["usage"]["input_tokens"]), (&json!("tool_use"), &json!(5)));
    }

    #[test]
    fn a_cut_off_stream_is_not_a_finished_answer() {
        let mut s = Stream::default();
        s.feed(&json!({"choices": [{"delta": {"content": "half"}}]}));
        assert!(s.finish(&Usage::default()).is_none());
    }
}
