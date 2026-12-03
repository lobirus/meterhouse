//! Finds personal data, secrets and forbidden words in requests and answers.
//!
//! What is hidden becomes a name such as `[EMAIL_1]` before it leaves for a provider,
//! and turns back into the real thing in the answer.

use std::{
    collections::HashMap,
    ops::Range,
    sync::{LazyLock, Mutex},
};

use anyhow::{Result, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::server::Api;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Guard {
    pub find: Vec<Find>,
    /// Words, or regular expressions between slashes.
    pub words: Vec<String>,
    /// What is not allowed, in plain language. `judge` is the model that decides.
    pub policy: String,
    pub judge: String,
    /// A service of your own that decides. It receives what is new in the conversation.
    pub url: String,
    pub then: Act,
    /// Check answers too. They arrive in one piece then.
    pub answers: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Find {
    Email,
    Phone,
    Card,
    Iban,
    Ip,
    Ssn,
    /// API keys, tokens and private keys.
    Secret,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Act {
    /// Hide it from the provider.
    #[default]
    Hide,
    Stop,
    /// Let it through and mark the request.
    Note,
}

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("built-in patterns are valid")
}

static EMAIL: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}\b"));
static PHONE: LazyLock<Regex> = LazyLock::new(|| pattern(r"\+\d{1,3}[ .-]?(?:\(?\d{1,4}\)?[ .-]?){1,5}\d{2,4}\b"));
static CARD: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b\d(?:[ -]?\d){12,18}\b"));
static IBAN: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b[A-Z]{2}\d{2}(?: ?[A-Z0-9]{4}){2,7}(?: ?[A-Z0-9]{1,3})?\b"));
static IP: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b(?:(?:25[0-5]|2[0-4]\d|1?\d?\d)\.){3}(?:25[0-5]|2[0-4]\d|1?\d?\d)\b"));
static SSN: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b\d{3}-\d{2}-\d{4}\b"));
static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    let kinds = [
        r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]+?-----END [A-Z ]*PRIVATE KEY-----",
        r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b",
        r"\bgh[pousr]_[A-Za-z0-9]{36,}\b",
        r"\bgithub_pat_[A-Za-z0-9_]{50,}\b",
        r"\bglpat-[A-Za-z0-9_-]{20,}",
        r"\bxox[abeprs]-[A-Za-z0-9-]{10,}",
        r"\b(?:sk|rk|pk)[-_](?:[a-z0-9]+[-_])*[A-Za-z0-9_-]{20,}",
        r"\bAIza[0-9A-Za-z_-]{35}",
        r"\b(?:npm|hf)_[A-Za-z0-9]{30,}\b",
        r"\bmh-[A-Za-z0-9]{40}\b",
        r"\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}",
        // The password in postgres://name:password@server
        r"[a-z][a-z0-9+]+://[^\s:/@]+:[^\s:/@]+@[^\s/]+",
    ];
    pattern(&kinds.join("|"))
});

fn luhn(text: &str) -> bool {
    let digits = text.chars().rev().filter_map(|c| c.to_digit(10)).enumerate();
    let sum: u32 = digits.map(|(i, d)| if i % 2 == 1 { if d > 4 { d * 2 - 9 } else { d * 2 } } else { d }).sum();
    sum % 10 == 0 && text.chars().any(|c| c.is_ascii_digit() && c != '0')
}

fn is_iban(text: &str) -> bool {
    let text: String = text.chars().filter(|c| *c != ' ').collect();
    let (start, rest) = text.split_at(4);
    let digits = rest.chars().chain(start.chars()).filter_map(|c| c.to_digit(36));
    (15..=34).contains(&text.len()) && digits.fold(0, |n, d| (n * if d > 9 { 100 } else { 10 } + d) % 97) == 1
}

impl Find {
    fn name(self) -> &'static str {
        match self {
            Find::Email => "EMAIL",
            Find::Phone => "PHONE",
            Find::Card => "CARD",
            Find::Iban => "IBAN",
            Find::Ip => "IP",
            Find::Ssn => "SSN",
            Find::Secret => "SECRET",
        }
    }

    fn all(self, text: &str) -> Vec<Range<usize>> {
        let (regex, real): (&Regex, fn(&str) -> bool) = match self {
            // git@github.com is not a person.
            Find::Email => (&EMAIL, |t| !t.starts_with("git@")),
            Find::Phone => (&PHONE, |t| (8..=15).contains(&t.chars().filter(char::is_ascii_digit).count())),
            Find::Card => (&CARD, luhn),
            Find::Iban => (&IBAN, is_iban),
            Find::Ip => (&IP, |t| !["127.", "0."].iter().any(|own| t.starts_with(own))),
            Find::Ssn => (&SSN, |_| true),
            Find::Secret => (&SECRET, |_| true),
        };
        regex.find_iter(text).filter(|m| real(m.as_str())).map(|m| m.range()).collect()
    }
}

/// Regular expressions from rules, which rarely change.
static WORDS: LazyLock<Mutex<HashMap<String, Option<Regex>>>> = LazyLock::new(Mutex::default);

fn word(text: &str) -> Option<Regex> {
    let mut words = WORDS.lock().unwrap();
    let made = words.entry(text.into()).or_insert_with(|| match text.strip_prefix('/').and_then(|t| t.strip_suffix('/')) {
        Some(regex) => Regex::new(regex).ok(),
        None => Regex::new(&format!(r"(?i)(?:^|\b){}(?:\b|$)", regex::escape(text))).ok(),
    });
    made.clone()
}

impl Guard {
    pub fn check(&self) -> Result<()> {
        if let Some(bad) = self.words.iter().find(|w| word(w).is_none()) {
            bail!("{bad} is not a valid regular expression");
        }
        if self.policy.is_empty() != self.judge.is_empty() {
            bail!("a policy needs a model that checks it");
        }
        if self.find.is_empty() && self.words.is_empty() && self.policy.is_empty() && self.url.is_empty() {
            bail!("choose what to look for");
        }
        if self.then == Act::Hide && !(self.policy.is_empty() && self.url.is_empty()) {
            bail!("only data and words can be hidden. Choose to stop the request instead");
        }
        Ok(())
    }

    /// What was found, without overlaps.
    fn all(&self, text: &str) -> Vec<(Range<usize>, &'static str)> {
        let data = self.find.iter().flat_map(|f| f.all(text).into_iter().map(|r| (r, f.name())));
        let words = self.words.iter().filter_map(|w| word(w));
        let words = words.flat_map(|w| w.find_iter(text).map(|m| (m.range(), "WORD")).collect::<Vec<_>>());
        let mut found: Vec<_> = data.chain(words).filter(|(r, _)| !r.is_empty()).collect();
        found.sort_by_key(|(r, _)| (r.start, usize::MAX - r.end));
        let mut end = 0;
        found.retain(|(r, _)| {
            let free = r.start >= end;
            end = if free { r.end } else { end };
            free
        });
        found
    }
}

/// Text in requests and answers is everywhere except under these names. Signed thoughts must stay as they are.
const NOT_TEXT: [&str; 27] = [
    "model", "role", "type", "id", "name", "tool_use_id", "tool_call_id", "call_id", "item_id", "data", "url", "image_url",
    "file_data", "signature", "encrypted_content", "media_type", "format", "tools", "tool_choice", "metadata", "thinking",
    "redacted_thinking", "cache_control", "response_format", "user", "object", "usage",
];

fn each_text(value: &mut Value, f: &mut impl FnMut(&mut String)) {
    match value {
        Value::String(text) => f(text),
        Value::Array(items) => items.iter_mut().for_each(|v| each_text(v, f)),
        Value::Object(fields) => {
            fields.iter_mut().filter(|(name, _)| !NOT_TEXT.contains(&name.as_str())).for_each(|(_, v)| each_text(v, f))
        }
        _ => {}
    }
}

/// What was hidden, and the names it got.
#[derive(Debug, Clone, Default)]
pub struct Hidden(Vec<(String, String)>);

impl Hidden {
    fn name(&mut self, kind: &str, value: &str) -> String {
        if let Some((name, _)) = self.0.iter().find(|(_, v)| v == value) {
            return name.clone();
        }
        let count = self.0.iter().filter(|(n, _)| n.starts_with(&format!("[{kind}_"))).count();
        let name = format!("[{kind}_{}]", count + 1);
        self.0.push((name.clone(), value.into()));
        name
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn restore(&self, text: &mut String) {
        for (name, value) in &self.0 {
            if text.contains(name.as_str()) {
                *text = text.replace(name.as_str(), value);
            }
        }
    }

    pub fn restore_all(&self, json: &mut Value) {
        each_text(json, &mut |text| self.restore(text));
    }

    /// Where the end of this text could be the start of a name.
    fn unfinished(&self, text: &str) -> Option<usize> {
        let at = text.rfind('[')?;
        self.0.iter().any(|(name, _)| name.len() > text.len() - at && name.starts_with(&text[at..])).then_some(at)
    }
}

/// Looks through JSON and hides what the guard finds. Returns what kinds of things it found.
pub fn look(guard: &Guard, json: &mut Value, hidden: &mut Hidden) -> Vec<&'static str> {
    let mut kinds = vec![];
    each_text(json, &mut |text| {
        let found = guard.all(text);
        for (range, kind) in found.into_iter().rev() {
            if guard.then == Act::Hide {
                let name = hidden.name(kind, &text[range.clone()]);
                text.replace_range(range, &name);
            }
            kinds.push(kind);
        }
    });
    kinds.sort();
    kinds.dedup();
    kinds
}

/// The text in an event of a streamed answer, and which part of the answer each belongs to.
fn pieces(api: Api, event: &mut Value) -> Vec<(String, &mut String)> {
    let mut found = vec![];
    match api {
        Api::Chat => {
            for choice in event["choices"].as_array_mut().into_iter().flatten() {
                let part = choice["index"].to_string();
                for (name, value) in choice["delta"].as_object_mut().into_iter().flatten() {
                    match value {
                        Value::String(text) if name == "content" => found.push((part.clone(), text)),
                        Value::Array(calls) if name == "tool_calls" => found.extend(calls.iter_mut().filter_map(|call| {
                            let part = format!("{part} {}", call["index"]);
                            match call.get_mut("function")?.get_mut("arguments")? {
                                Value::String(text) => Some((part, text)),
                                _ => None,
                            }
                        })),
                        _ => {}
                    }
                }
            }
        }
        Api::Messages if event["type"] == "content_block_delta" => {
            let part = event["index"].to_string();
            let texts = event["delta"].as_object_mut().into_iter().flatten().filter(|(n, _)| *n == "text" || *n == "partial_json");
            found.extend(texts.filter_map(|(_, v)| if let Value::String(text) = v { Some((part.clone(), text)) } else { None }));
        }
        Api::Responses if event["type"].as_str().is_some_and(|t| t.ends_with(".delta") && !t.contains("reasoning")) => {
            let part = format!("{} {}", event["item_id"], event["content_index"]);
            if let Some(Value::String(text)) = event.get_mut("delta") {
                found.push((part, text));
            }
        }
        _ => {}
    }
    found
}

/// Looks through a complete streamed answer.
pub fn look_at_stream(guard: &Guard, api: Api, events: &mut [Value], hidden: &mut Hidden) -> Vec<&'static str> {
    let mut texts: HashMap<String, Value> = HashMap::new();
    for (part, text) in events.iter_mut().flat_map(|e| pieces(api, e)) {
        match texts.entry(part).or_insert_with(|| Value::String(String::new())) {
            Value::String(all) => all.push_str(text),
            _ => unreachable!("only text is inserted"),
        }
    }
    let mut kinds: Vec<&str> = texts.values_mut().flat_map(|text| look(guard, text, hidden)).collect();
    for event in events.iter_mut() {
        let mut found = pieces(api, event);
        // The first piece gets the whole text, and the others become empty.
        for (part, text) in &mut found {
            **text = texts.remove(part).and_then(|t| t.as_str().map(String::from)).unwrap_or_default();
        }
        if found.is_empty() {
            kinds.extend(look(guard, event, hidden));
        }
    }
    kinds.sort();
    kinds.dedup();
    kinds
}

/// Puts hidden things back while an answer streams. Names can arrive in pieces.
#[derive(Default)]
pub struct Restore {
    hidden: Hidden,
    /// The start of a possible name, for each part of the answer, with the event it came in.
    held: HashMap<String, (String, Value)>,
}

impl Restore {
    pub fn new(hidden: Hidden) -> Self {
        Self { hidden, held: HashMap::new() }
    }

    /// Changes an event of this protocol. Sometimes another one has to go first.
    pub fn event(&mut self, api: Api, event: &mut Value) -> Option<Value> {
        let original = event.clone();
        let mut pieces = pieces(api, event);
        for (part, text) in &mut pieces {
            if let Some((start, _)) = self.held.remove(part) {
                text.insert_str(0, &start);
            }
            self.hidden.restore(text);
            if let Some(at) = self.hidden.unfinished(text) {
                self.held.insert(part.clone(), (text.split_off(at), original.clone()));
            }
        }
        let none = pieces.is_empty();
        match (api, event["type"].as_str()) {
            (Api::Chat, _) => {
                for choice in event["choices"].as_array_mut().into_iter().flatten().filter(|c| c["finish_reason"].is_string()) {
                    if let Some((rest, _)) = self.held.remove(&choice["index"].to_string()) {
                        let text = choice["delta"]["content"].as_str().unwrap_or_default();
                        choice["delta"]["content"] = format!("{text}{rest}").into();
                    }
                }
                None
            }
            (Api::Messages, Some("content_block_stop")) => {
                let (rest, mut last) = self.held.remove(&event["index"].to_string())?;
                let field = if last["delta"]["text"].is_string() { "text" } else { "partial_json" };
                last["delta"][field] = rest.into();
                Some(last)
            }
            (Api::Responses, _) if none => {
                self.hidden.restore_all(event);
                let (rest, mut last) = self.held.remove(&format!("{} {}", event["item_id"], event["content_index"]))?;
                last["delta"] = rest.into();
                Some(last)
            }
            _ => None,
        }
    }
}

/// What people, or their tools, added since the last answer.
pub fn new_text(body: &Value) -> String {
    let list = |name: &str| body[name].as_array().map(|items| {
        let last = items.iter().rposition(|m| m["role"] == "assistant").map_or(0, |i| i + 1);
        Value::from(items[last..].to_vec())
    });
    let mut new = list("messages").or_else(|| list("input")).unwrap_or_else(|| body["input"].clone());
    let mut texts = vec![];
    each_text(&mut new, &mut |text| texts.push(std::mem::take(text)));
    texts.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn guard(find: &[Find]) -> Guard {
        Guard { find: find.to_vec(), ..Guard::default() }
    }

    #[test]
    fn finds_real_data_only() {
        let found = |f: Find, text: &str| f.all(text).iter().map(|r| text[r.clone()].to_string()).collect::<Vec<_>>();
        assert_eq!(found(Find::Email, "ask ana.b@example.co.uk, not git@github.com"), ["ana.b@example.co.uk"]);
        assert_eq!(found(Find::Phone, "call +36 30 123 4567 or +1 (212) 555-0100."), ["+36 30 123 4567", "+1 (212) 555-0100"]);
        assert_eq!(found(Find::Card, "4242 4242 4242 4242 and 4242 4242 4242 4241"), ["4242 4242 4242 4242"]);
        assert_eq!(found(Find::Iban, "GB82 WEST 1234 5698 7654 32, GB83 WEST 1234 5698 7654 32").len(), 1);
        assert_eq!(found(Find::Ip, "8.8.8.8 and 127.0.0.1"), ["8.8.8.8"]);
        let key = format!("ghp_{}", "a".repeat(36));
        assert_eq!(found(Find::Secret, &format!("use {key} or sk-ant-api03-{}", "b".repeat(30))).len(), 2);
        assert_eq!(found(Find::Secret, "see task-list and risk-based").len(), 0);
    }

    #[test]
    fn words_and_expressions() {
        let g = Guard { words: vec!["Project X".into(), r"/\bacct-\d+/".into()], then: Act::Stop, ..Guard::default() };
        let look = |text: &str| super::look(&g, &mut json!({"content": text}), &mut Hidden::default());
        assert_eq!(look("about project x"), ["WORD"]);
        assert_eq!(look("acct-12"), ["WORD"]);
        assert!(look("project xyz").is_empty());
        assert!(Guard { words: vec!["/(/".into()], ..Guard::default() }.check().is_err());
    }

    #[test]
    fn hides_and_restores() {
        let mut body = json!({"model": "a@b.com", "messages": [{"role": "user", "content": "a@b.com, c@d.com, a@b.com"}]});
        let mut hidden = Hidden::default();
        assert_eq!(look(&guard(&[Find::Email]), &mut body, &mut hidden), ["EMAIL"]);
        let text = body["messages"][0]["content"].as_str().unwrap().to_string();
        assert!(!text.contains('@') && body["model"] == "a@b.com");
        hidden.restore_all(&mut body);
        assert_eq!(body["messages"][0]["content"], "a@b.com, c@d.com, a@b.com");
    }

    #[test]
    fn restores_names_that_arrive_in_pieces() {
        let answer = "Write to [EMAIL_1] [now] or [EMAIL_2], ok [E";
        let hidden = || Hidden(vec![("[EMAIL_1]".into(), "a@b.com".into()), ("[EMAIL_2]".into(), "c@d.com".into())]);
        for size in 1..answer.len() {
            let pieces = answer.as_bytes().chunks(size).map(|c| std::str::from_utf8(c).unwrap());
            let (mut chat, mut messages) = (Restore::new(hidden()), Restore::new(hidden()));
            let (mut a, mut b) = (String::new(), String::new());
            for piece in pieces {
                let mut e = json!({"choices": [{"index": 0, "delta": {"content": piece}, "finish_reason": null}]});
                chat.event(Api::Chat, &mut e);
                a += e["choices"][0]["delta"]["content"].as_str().unwrap();
                let mut e = json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": piece}});
                assert!(messages.event(Api::Messages, &mut e).is_none());
                b += e["delta"]["text"].as_str().unwrap();
            }
            let mut e = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]});
            chat.event(Api::Chat, &mut e);
            a += e["choices"][0]["delta"]["content"].as_str().unwrap_or_default();
            let last = messages.event(Api::Messages, &mut json!({"type": "content_block_stop", "index": 0})).unwrap();
            b += last["delta"]["text"].as_str().unwrap();
            assert_eq!((a.as_str(), b.as_str()), ("Write to a@b.com [now] or c@d.com, ok [E", a.as_str()), "{size}");
        }
    }

    #[test]
    fn only_the_newest_text_is_judged() {
        let body = json!({"messages": [{"role": "user", "content": "old"}, {"role": "assistant", "content": "x"},
                                       {"role": "user", "content": [{"type": "text", "text": "new"}]}]});
        assert_eq!(new_text(&body), "new");
        assert_eq!(new_text(&json!({"input": "hi"})), "hi");
    }
}
