//! A client of OpenAI's Responses protocol (such as Codex) talking to a provider that only speaks Chat Completions.
//! Through `chat_to_messages`, it also reaches Anthropic.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use super::{array, copy, messages_to_chat::push_user, text};
use crate::{config::Provider, server::Api, usage::Usage};

/// What Chat Completions cannot say about a tool. By the name the model sees.
#[derive(Default)]
pub struct Tools {
    /// These take plain text instead of JSON.
    custom: Vec<String>,
    /// Group and own name.
    grouped: HashMap<String, (String, String)>,
}

fn full_name(group: &str, name: &str) -> String {
    format!("{}__{name}", group.trim_end_matches('_'))
}

pub fn request(body: &Value, model: &str, provider: &Provider) -> Result<(Value, Tools), String> {
    if !body["previous_response_id"].is_null() || !body["conversation"].is_null() {
        return Err("this model's provider does not store conversations, so send all messages each time".into());
    }
    let mut out = Map::new();
    out.insert("model".into(), model.into());
    let mut messages = vec![];
    if !text(&body["instructions"]).is_empty() {
        messages.push(json!({"role": "system", "content": body["instructions"]}));
    }
    let whole = [json!({"role": "user", "content": body["input"]})];
    let items = if body["input"].is_string() { &whole } else { array(&body["input"]) };
    let mut thinking = String::new();
    // Tool messages hold only text and must follow the call directly, so images wait until after them.
    let mut later: Vec<Value> = vec![];
    for item in items {
        let kind = item["type"].as_str().unwrap_or("message");
        let is_result = kind.ends_with("_output");
        if !is_result && !later.is_empty() {
            messages.push(json!({"role": "user", "content": std::mem::take(&mut later)}));
        }
        match kind {
            "message" => {
                let content = content(&item["content"])?;
                match text(&item["role"]) {
                    "assistant" => assistant(&mut messages, provider, &mut thinking, |m| m["content"] = content),
                    "user" => push_user(content, &mut messages),
                    // Many on-prem chat templates refuse a system message after the first one.
                    _ if messages.is_empty() => messages.push(json!({"role": "system", "content": content})),
                    _ if messages.len() == 1 && messages[0]["role"] == "system" => {
                        let all = format!("{}\n\n{}", text(&messages[0]["content"]), plain(&content));
                        messages[0]["content"] = all.into();
                    }
                    _ => push_user(format!("<system-reminder>\n{}\n</system-reminder>", plain(&content)).into(), &mut messages),
                }
            }
            "reasoning" => {
                let parts = array(&item["summary"]).iter().chain(array(&item["content"]));
                thinking.extend(parts.map(|p| text(&p["text"])));
            }
            "function_call" | "custom_tool_call" => {
                let name = match item["namespace"].as_str() {
                    Some(group) => full_name(group, text(&item["name"])),
                    None => text(&item["name"]).into(),
                };
                let arguments = match kind {
                    "function_call" => item["arguments"].clone(),
                    _ => json!({"input": item["input"]}).to_string().into(),
                };
                let call = json!({"id": item["call_id"], "type": "function", "function": {"name": name, "arguments": arguments}});
                assistant(&mut messages, provider, &mut thinking, |m| match m["tool_calls"].as_array_mut() {
                    Some(calls) => calls.push(call),
                    None => m["tool_calls"] = json!([call]),
                });
            }
            "function_call_output" | "custom_tool_call_output" => {
                let content = content(&item["output"])?;
                later.extend(array(&content).iter().filter(|p| p["type"] != "text").cloned());
                messages.push(json!({"role": "tool", "tool_call_id": item["call_id"], "content": plain(&content)}));
            }
            // What OpenAI's own tools did stays with OpenAI.
            _ => {}
        }
    }
    if !later.is_empty() {
        messages.push(json!({"role": "user", "content": later}));
    }
    out.insert("messages".into(), messages.into());

    let mut names = Tools::default();
    let mut tools = vec![];
    for tool in array(&body["tools"]) {
        let name = text(&tool["name"]);
        match text(&tool["type"]) {
            "function" => tools.push(function(tool, name)),
            "custom" => {
                // Models without plain text tools get the same as one JSON field.
                let description = format!("{}\n{}", text(&tool["description"]), text(&tool["format"]["definition"]));
                let parameters = json!({"type": "object", "properties": {"input": {"type": "string"}}, "required": ["input"]});
                tools.push(function(&json!({"description": description.trim(), "parameters": parameters}), name));
                names.custom.push(name.into());
            }
            "namespace" => {
                for inner in array(&tool["tools"]).iter().filter(|t| t["type"] == "function") {
                    let full = full_name(name, text(&inner["name"]));
                    tools.push(function(inner, &full));
                    names.grouped.insert(full, (name.into(), text(&inner["name"]).into()));
                }
            }
            // Web search and the like run on OpenAI's own servers.
            _ => {}
        }
    }
    if !tools.is_empty() {
        out.insert("tools".into(), tools.into());
        let choice = &body["tool_choice"];
        match choice {
            Value::String(_) => _ = out.insert("tool_choice".into(), choice.clone()),
            Value::Object(_) if choice["name"].is_string() => {
                out.insert("tool_choice".into(), json!({"type": "function", "function": {"name": choice["name"]}}));
            }
            _ => {}
        }
        copy(body, &mut out, &[("parallel_tool_calls", "parallel_tool_calls")], &provider.drop_params);
    }
    copy(
        body,
        &mut out,
        &[("max_output_tokens", &provider.max_tokens_field), ("temperature", "temperature"), ("top_p", "top_p")],
        &provider.drop_params,
    );
    let effort = &body["reasoning"]["effort"];
    if effort.is_string() && (provider.reasoning_effort || !provider.endpoints.contains_key(&Api::Chat)) {
        out.insert("reasoning_effort".into(), effort.clone());
    }
    let format = &body["text"]["format"];
    match text(&format["type"]) {
        "json_schema" => {
            let schema = json!({"name": format["name"], "strict": format["strict"], "schema": format["schema"]});
            out.insert("response_format".into(), json!({"type": "json_schema", "json_schema": schema}));
        }
        "json_object" => _ = out.insert("response_format".into(), json!({"type": "json_object"})),
        _ => {}
    }
    if body["stream"] == true {
        out.insert("stream".into(), true.into());
        out.insert("stream_options".into(), json!({"include_usage": true}));
    }
    Ok((out.into(), names))
}

fn function(tool: &Value, name: &str) -> Value {
    json!({"type": "function", "function": {"name": name, "description": tool["description"], "parameters": tool["parameters"]}})
}

/// Text and calls of one turn belong in one message.
fn assistant(messages: &mut Vec<Value>, provider: &Provider, thinking: &mut String, change: impl FnOnce(&mut Value)) {
    if messages.last().is_none_or(|m| m["role"] != "assistant") {
        messages.push(json!({"role": "assistant", "content": ""}));
    }
    let message = messages.last_mut().expect("there is at least one");
    let thinking = std::mem::take(thinking);
    if let Some(field) = provider.reasoning_field.as_deref().filter(|_| !thinking.is_empty()) {
        message[field] = thinking.into();
    }
    change(message);
}

/// Plain text where possible, because every on-prem chat template accepts it.
fn content(content: &Value) -> Result<Value, String> {
    if !content.is_array() {
        return Ok(text(content).into());
    }
    let mut parts = vec![];
    for part in array(content) {
        parts.push(match text(&part["type"]) {
            "input_text" | "output_text" | "text" => json!({"type": "text", "text": part["text"]}),
            "refusal" => json!({"type": "text", "text": part["refusal"]}),
            "input_image" if part["image_url"].is_string() => json!({"type": "image_url", "image_url": {"url": part["image_url"]}}),
            "input_file" if part["file_data"].is_string() => {
                json!({"type": "file", "file": {"filename": part["filename"], "file_data": part["file_data"]}})
            }
            kind => return Err(format!("this model's provider does not accept {kind} content like this")),
        });
    }
    let value = Value::from(parts);
    Ok(if array(&value).iter().all(|p| p["type"] == "text") { plain(&value).into() } else { value })
}

fn plain(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        parts => array(parts).iter().filter(|p| p["type"] == "text").map(|p| text(&p["text"])).collect::<Vec<_>>().join("\n\n"),
    }
}

pub fn response(body: &Value, model: &str, usage: &Usage, tools: Tools) -> Value {
    let mut stream = Stream::new(model, tools);
    let mut chunk = body.clone();
    let choice = &mut chunk["choices"][0];
    choice["delta"] = choice["message"].take();
    for (i, call) in choice["delta"]["tool_calls"].as_array_mut().into_iter().flatten().enumerate() {
        call["index"] = i.into();
    }
    stream.feed(&chunk);
    stream.stop.get_or_insert("stop".into());
    stream.finish(usage).and_then(|mut events| Some(events.last_mut()?["response"].take())).unwrap_or_default()
}

#[derive(PartialEq, Clone, Copy)]
enum Kind {
    Thinking,
    Text,
    Tool(i64),
}

/// The part of the answer that is being written.
struct Open {
    kind: Kind,
    item: Value,
    text: String,
}

/// Turns a chat stream into a Responses one.
pub struct Stream {
    id: String,
    created: i64,
    model: String,
    tools: Tools,
    output: Vec<Value>,
    open: Option<Open>,
    sequence: i64,
    stop: Option<String>,
}

type Events = Vec<Value>;

fn new_id(start: &str) -> String {
    format!("{start}_{:032x}", rand::random::<u128>())
}

impl Stream {
    pub fn new(model: &str, tools: Tools) -> Self {
        let created = chrono::Utc::now().timestamp();
        Self { id: new_id("resp"), created, model: model.into(), tools, output: vec![], open: None, sequence: 0, stop: None }
    }

    fn event(&mut self, out: &mut Events, kind: &str, mut event: Value) {
        event["type"] = kind.into();
        event["sequence_number"] = self.sequence.into();
        self.sequence += 1;
        out.push(event);
    }

    fn part(&mut self, out: &mut Events, kind: &str, mut event: Value) {
        event["item_id"] = self.open.as_ref().map_or(Value::Null, |o| o.item["id"].clone());
        event["output_index"] = self.output.len().into();
        self.event(out, kind, event);
    }

    fn response(&self, status: &str) -> Value {
        json!({"id": self.id, "object": "response", "created_at": self.created, "status": status, "model": self.model,
               "output": self.output, "error": null, "incomplete_details": null, "usage": null})
    }

    pub fn start(&mut self) -> Events {
        let mut out = vec![];
        let response = self.response("in_progress");
        self.event(&mut out, "response.created", json!({"response": response}));
        self.event(&mut out, "response.in_progress", json!({"response": response}));
        out
    }

    pub fn feed(&mut self, chunk: &Value) -> Events {
        let mut out = vec![];
        let choice = &chunk["choices"][0];
        let delta = &choice["delta"];
        let thinking = delta["reasoning_content"].as_str().or(delta["reasoning"].as_str()).unwrap_or_default();
        if !thinking.is_empty() {
            self.switch(Kind::Thinking, &json!({}), &mut out);
            self.write(thinking, &mut out);
        }
        if !text(&delta["content"]).is_empty() {
            self.switch(Kind::Text, &json!({}), &mut out);
            self.write(text(&delta["content"]), &mut out);
        }
        for call in array(&delta["tool_calls"]) {
            self.switch(Kind::Tool(call["index"].as_i64().unwrap_or(0)), call, &mut out);
            self.write(text(&call["function"]["arguments"]), &mut out);
        }
        if let Some(finish) = choice["finish_reason"].as_str() {
            self.stop = Some(finish.into());
        }
        out
    }

    fn switch(&mut self, kind: Kind, call: &Value, out: &mut Events) {
        if self.open.as_ref().is_some_and(|o| o.kind == kind) {
            return;
        }
        self.close(out);
        let name = text(&call["function"]["name"]);
        let call_id = call["id"].as_str().map_or_else(|| new_id("call"), String::from);
        let item = match kind {
            Kind::Thinking => json!({"id": new_id("rs"), "type": "reasoning", "summary": []}),
            Kind::Text => json!({"id": new_id("msg"), "type": "message", "status": "in_progress", "role": "assistant", "content": []}),
            Kind::Tool(_) if self.tools.custom.iter().any(|t| t == name) => {
                json!({"id": new_id("ctc"), "type": "custom_tool_call", "status": "in_progress", "call_id": call_id, "name": name, "input": ""})
            }
            Kind::Tool(_) => {
                let mut item = json!({"id": new_id("fc"), "type": "function_call", "status": "in_progress", "call_id": call_id, "name": name, "arguments": ""});
                if let Some((group, name)) = self.tools.grouped.get(name) {
                    item["namespace"] = group.as_str().into();
                    item["name"] = name.as_str().into();
                }
                item
            }
        };
        let added = json!({"output_index": self.output.len(), "item": item});
        self.event(out, "response.output_item.added", added);
        self.open = Some(Open { kind, item, text: String::new() });
        match kind {
            Kind::Thinking => self.part(out, "response.reasoning_summary_part.added", json!({"summary_index": 0, "part": {"type": "summary_text", "text": ""}})),
            Kind::Text => self.part(out, "response.content_part.added", json!({"content_index": 0, "part": {"type": "output_text", "text": "", "annotations": []}})),
            Kind::Tool(_) => {}
        }
    }

    fn write(&mut self, new: &str, out: &mut Events) {
        let Some(open) = self.open.as_mut().filter(|_| !new.is_empty()) else { return };
        open.text.push_str(new);
        match open.kind {
            Kind::Thinking => self.part(out, "response.reasoning_summary_text.delta", json!({"summary_index": 0, "delta": new})),
            Kind::Text => self.part(out, "response.output_text.delta", json!({"content_index": 0, "delta": new, "logprobs": []})),
            // Plain text only shows up once its JSON is complete.
            Kind::Tool(_) if open.item["type"] == "custom_tool_call" => {}
            Kind::Tool(_) => self.part(out, "response.function_call_arguments.delta", json!({"delta": new})),
        }
    }

    fn close(&mut self, out: &mut Events) {
        let Some(open) = &mut self.open else { return };
        let (kind, all) = (open.kind, std::mem::take(&mut open.text));
        if kind != Kind::Thinking {
            open.item["status"] = "completed".into();
        }
        match kind {
            Kind::Thinking => {
                let part = json!({"type": "summary_text", "text": all});
                open.item["summary"] = json!([part]);
                self.part(out, "response.reasoning_summary_text.done", json!({"summary_index": 0, "text": all}));
                self.part(out, "response.reasoning_summary_part.done", json!({"summary_index": 0, "part": part}));
            }
            Kind::Text => {
                let part = json!({"type": "output_text", "text": all, "annotations": []});
                open.item["content"] = json!([part]);
                self.part(out, "response.output_text.done", json!({"content_index": 0, "text": all, "logprobs": []}));
                self.part(out, "response.content_part.done", json!({"content_index": 0, "part": part}));
            }
            Kind::Tool(_) if open.item["type"] == "custom_tool_call" => {
                let input = serde_json::from_str::<Value>(&all).ok().and_then(|v| v["input"].as_str().map(String::from)).unwrap_or(all);
                open.item["input"] = input.as_str().into();
                self.part(out, "response.custom_tool_call_input.delta", json!({"delta": input}));
                self.part(out, "response.custom_tool_call_input.done", json!({"input": input}));
            }
            Kind::Tool(_) => {
                let arguments = if all.is_empty() { "{}".into() } else { all };
                open.item["arguments"] = arguments.as_str().into();
                self.part(out, "response.function_call_arguments.done", json!({"arguments": arguments}));
            }
        }
        let item = self.open.take().map(|o| o.item).unwrap_or_default();
        let done = json!({"output_index": self.output.len(), "item": item});
        self.event(out, "response.output_item.done", done);
        self.output.push(item);
    }

    /// None when the provider stopped before finishing its answer.
    pub fn finish(&mut self, usage: &Usage) -> Option<Events> {
        let stop = self.stop.clone()?;
        let mut out = vec![];
        self.close(&mut out);
        let reason = match stop.as_str() {
            "length" => Some("max_output_tokens"),
            "content_filter" => Some("content_filter"),
            _ => None,
        };
        let mut response = self.response(if reason.is_some() { "incomplete" } else { "completed" });
        if let Some(reason) = reason {
            response["incomplete_details"] = json!({"reason": reason});
        }
        let output = usage.output.unwrap_or(0);
        response["usage"] = json!({
            "input_tokens": usage.prompt(), "input_tokens_details": {"cached_tokens": usage.cache_read},
            "output_tokens": output, "output_tokens_details": {"reasoning_tokens": 0}, "total_tokens": usage.prompt() + output,
        });
        self.event(&mut out, if reason.is_some() { "response.incomplete" } else { "response.completed" }, json!({"response": response}));
        Some(out)
    }

    pub fn fail(&mut self, message: &str) -> Events {
        let mut out = vec![];
        let mut response = self.response("failed");
        response["error"] = json!({"code": "server_error", "message": message});
        self.event(&mut out, "response.failed", json!({"response": response}));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider() -> Provider {
        toml::from_str("title = \"t\"\nbase_url = \"http://x\"\nauth = \"none\"\nreasoning_field = \"reasoning\"\n[endpoints]\nchat = \"/c\"").unwrap()
    }

    #[test]
    fn a_codex_turn_keeps_its_order() {
        let body = json!({
            "instructions": "I", "stream": true, "max_output_tokens": 9,
            "input": [
                {"type": "message", "role": "developer", "content": [{"type": "input_text", "text": "D"}]},
                {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "fix"}]},
                {"type": "reasoning", "summary": [{"type": "summary_text", "text": "hmm"}]},
                {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "ok"}]},
                {"type": "function_call", "call_id": "1", "name": "search", "namespace": "mcp__git__", "arguments": "{}"},
                {"type": "custom_tool_call", "call_id": "2", "name": "apply_patch", "input": "*** a"},
                {"type": "function_call_output", "call_id": "1", "output": [{"type": "input_text", "text": "found"}, {"type": "input_image", "image_url": "data:x"}]},
                {"type": "custom_tool_call_output", "call_id": "2", "output": "done"}
            ],
            "tools": [{"type": "function", "name": "shell", "parameters": {}}, {"type": "web_search"},
                {"type": "custom", "name": "apply_patch", "description": "Edits files"},
                {"type": "namespace", "name": "mcp__git__", "tools": [{"type": "function", "name": "search"}]}]
        });
        let (out, tools) = request(&body, "m", &provider()).unwrap();
        let m = array(&out["messages"]);
        let roles: Vec<&str> = m.iter().map(|m| text(&m["role"])).collect();
        assert_eq!(roles, ["system", "user", "assistant", "tool", "tool", "user"]);
        assert_eq!((&m[0]["content"], &m[2]["reasoning"]), (&json!("I\n\nD"), &json!("hmm")));
        assert_eq!(m[2]["tool_calls"][0]["function"]["name"], "mcp__git__search");
        assert_eq!(m[2]["tool_calls"][1]["function"]["arguments"], "{\"input\":\"*** a\"}");
        assert_eq!((&m[3]["content"], &m[5]["content"][0]["type"]), (&json!("found"), &json!("image_url")));
        assert_eq!((array(&out["tools"]).len(), &out["max_tokens"]), (3, &json!(9)));
        assert_eq!((tools.custom, tools.grouped.len()), (vec!["apply_patch".to_string()], 1));
        assert!(request(&json!({"previous_response_id": "r", "input": "x"}), "m", &provider()).is_err());
    }

    #[test]
    fn answers_come_as_a_list_of_items() {
        let tools = Tools { custom: vec!["apply_patch".into()], grouped: HashMap::from([("mcp__git__search".into(), ("mcp__git__".into(), "search".into()))]) };
        let call = |name: &str, arguments: &str| json!({"id": name, "function": {"name": name, "arguments": arguments}});
        let message = json!({"reasoning": "hmm", "content": "hi", "tool_calls": [call("mcp__git__search", ""), call("apply_patch", "{\"input\":\"*** a\"}")]});
        let usage = Usage { input: Some(5), output: Some(6), ..Default::default() };
        let out = response(&json!({"choices": [{"message": message, "finish_reason": "tool_calls"}]}), "m", &usage, tools);
        let kinds: Vec<&str> = array(&out["output"]).iter().map(|i| text(&i["type"])).collect();
        assert_eq!(kinds, ["reasoning", "message", "function_call", "custom_tool_call"]);
        assert_eq!((&out["output"][2]["name"], &out["output"][2]["namespace"]), (&json!("search"), &json!("mcp__git__")));
        assert_eq!(out["output"][2]["arguments"], "{}");
        assert_eq!((&out["output"][3]["input"], &out["status"]), (&json!("*** a"), &json!("completed")));
        assert_eq!(out["usage"]["total_tokens"], 11);
    }

    #[test]
    fn a_stream_announces_every_item() {
        let mut s = Stream::new("m", Tools::default());
        let mut events = s.start();
        for delta in [json!({"content": "a"}), json!({"content": "b"}), json!({"tool_calls": [{"index": 0, "id": "c", "function": {"name": "f", "arguments": "{"}}]}), json!({"tool_calls": [{"index": 0, "function": {"arguments": "}"}}]})] {
            events.extend(s.feed(&json!({"choices": [{"delta": delta}]})));
        }
        assert!(s.finish(&Usage::default()).is_none(), "cut off");
        s.feed(&json!({"choices": [{"delta": {}, "finish_reason": "length"}]}));
        events.extend(s.finish(&Usage::default()).unwrap());
        let kinds: Vec<&str> = events.iter().map(|e| text(&e["type"]).trim_start_matches("response.")).collect();
        assert_eq!(kinds, ["created", "in_progress", "output_item.added", "content_part.added", "output_text.delta", "output_text.delta",
            "output_text.done", "content_part.done", "output_item.done", "output_item.added", "function_call_arguments.delta",
            "function_call_arguments.delta", "function_call_arguments.done", "output_item.done", "incomplete"]);
        assert!(events.iter().enumerate().all(|(i, e)| e["sequence_number"] == i));
    }
}
