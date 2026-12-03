//! Answers that can be given again. They are only ever kept in memory.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::{body::Bytes, http::HeaderValue};

use crate::{routing::Target, usage::Usage};

const MOST: usize = 256 * 1024 * 1024;

#[derive(Clone)]
pub struct Answer {
    pub target: Target,
    pub usage: Usage,
    pub content_type: HeaderValue,
    pub body: Bytes,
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
            self.bytes -= answer.body.len();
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

    pub fn put(&self, key: Vec<u8>, answer: Answer, keep: Duration) {
        if answer.body.len() > MOST / 16 {
            return;
        }
        let mut state = self.0.lock().unwrap();
        state.remove(&key);
        state.bytes += answer.body.len();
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
            content_type: HeaderValue::from_static("application/json"), body: Bytes::from_static(b"{}"),
        };
        cache.put(vec![1], answer.clone(), Duration::from_secs(9));
        cache.put(vec![2], answer, Duration::ZERO);
        assert!(cache.get(&[1]).is_some() && cache.get(&[2]).is_none() && cache.get(&[3]).is_none());
        assert_eq!(cache.0.lock().unwrap().bytes, 2);
    }
}
