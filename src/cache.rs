//! Answers that can be given again. They are only ever kept in memory.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::{body::Bytes, http::HeaderValue};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{routing::Target, usage::Usage};

const MOST: usize = 256 * 1024 * 1024;

#[derive(Clone)]
pub struct Answer {
    pub target: Target,
    pub usage: Usage,
    pub content_type: HeaderValue,
    pub body: Bytes,
    pub meaning: Option<Meaning>,
}

/// What a question is about, for finding others like it.
#[derive(Debug, Clone)]
pub struct Meaning {
    /// Everything else has to be the same.
    rest: Vec<u8>,
    numbers: Vec<f32>,
}

impl Meaning {
    pub fn new(rest: &str, mut numbers: Vec<f32>) -> Self {
        let length = numbers.iter().map(|n| n * n).sum::<f32>().sqrt().max(f32::MIN_POSITIVE);
        numbers.iter_mut().for_each(|n| *n /= length);
        Self { rest: Sha256::digest(rest).to_vec(), numbers }
    }

    /// From -1 to 1.
    fn like(&self, other: &Self) -> f32 {
        match self.rest == other.rest && self.numbers.len() == other.numbers.len() {
            true => self.numbers.iter().zip(&other.numbers).map(|(a, b)| a * b).sum(),
            false => -1.0,
        }
    }
}

/// The last question of a request, if it is only text, and the rest of the request.
pub fn question(body: &[u8]) -> Option<(String, String)> {
    let mut json: Value = serde_json::from_slice(body).ok()?;
    let name = if json.get("messages").is_some() { "messages" } else { "input" };
    let last = match &mut json[name] {
        Value::Array(messages) => messages.pop().filter(|m| m["role"] == "user")?["content"].take(),
        other => other.take(),
    };
    let text = match last {
        Value::String(text) => text,
        Value::Array(parts) => parts.iter().map(|p| p["text"].as_str()).collect::<Option<Vec<_>>>()?.join("\n"),
        _ => return None,
    };
    Some((text, json.to_string()))
}

impl Answer {
    fn size(&self) -> usize {
        self.body.len() + self.meaning.as_ref().map_or(0, |m| m.numbers.len() * 4)
    }
}

#[derive(Default)]
pub struct Cache(Mutex<State>);

#[derive(Default)]
struct State {
    answers: HashMap<Vec<u8>, (Instant, Answer)>,
    bytes: usize,
}

impl State {
    fn remove(&mut self, key: &[u8]) {
        if let Some((_, answer)) = self.answers.remove(key) {
            self.bytes -= answer.size();
        }
    }
}

impl Cache {
    pub fn get(&self, key: &[u8]) -> Option<Answer> {
        let mut state = self.0.lock().unwrap();
        match state.answers.get(key) {
            Some((until, answer)) if *until > Instant::now() => Some(answer.clone()),
            Some(_) => {
                state.remove(key);
                None
            }
            None => None,
        }
    }

    /// The answer to the question that is most like this one, if it is close enough.
    pub fn similar(&self, meaning: &Meaning, close: f64) -> Option<Answer> {
        let state = self.0.lock().unwrap();
        let good = state.answers.values().filter(|(until, _)| *until > Instant::now());
        let all = good.filter_map(|(_, answer)| Some((answer.meaning.as_ref()?.like(meaning), answer)));
        all.filter(|(like, _)| f64::from(*like) >= close).max_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, answer)| answer.clone())
    }

    pub fn put(&self, key: Vec<u8>, answer: Answer, keep: Duration) {
        if answer.body.len() > MOST / 16 {
            return;
        }
        let mut state = self.0.lock().unwrap();
        state.remove(&key);
        state.bytes += answer.size();
        state.answers.insert(key, (Instant::now() + keep, answer));
        while state.bytes > MOST {
            let soonest = state.answers.iter().min_by_key(|(_, (until, _))| *until).map(|(key, _)| key.clone());
            state.remove(&soonest.expect("bytes are only counted for answers"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_expire() {
        let cache = Cache::default();
        let answer = Answer {
            target: Default::default(), usage: Usage::default(),
            content_type: HeaderValue::from_static("application/json"), body: Bytes::from_static(b"{}"), meaning: None,
        };
        cache.put(vec![1], answer.clone(), Duration::from_secs(9));
        cache.put(vec![2], answer, Duration::ZERO);
        assert!(cache.get(&[1]).is_some() && cache.get(&[2]).is_none() && cache.get(&[3]).is_none());
        assert_eq!(cache.0.lock().unwrap().bytes, 2);
    }

    #[test]
    fn questions_like_each_other() {
        let of = |body: &str, numbers: &[f32]| Meaning::new(&question(body.as_bytes()).unwrap().1, numbers.to_vec());
        let a = of(r#"{"model":"m","messages":[{"role":"user","content":"a"}]}"#, &[1.0, 2.0]);
        let b = of(r#"{"model":"m","messages":[{"role":"user","content":[{"type":"text","text":"b"}]}]}"#, &[2.0, 4.1]);
        let c = of(r#"{"model":"other","messages":[{"role":"user","content":"a"}]}"#, &[1.0, 2.0]);
        assert!(a.like(&b) > 0.99 && a.like(&c) < 0.0);
        assert!(question(br#"{"messages":[{"role":"user","content":[{"type":"image"}]}]}"#).is_none());
    }
}
