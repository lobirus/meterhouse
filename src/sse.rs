//! Splits a byte stream into server-sent events without changing a byte.

use bytes::{Bytes, BytesMut};

pub struct Event {
    /// Exactly what the provider sent, including the blank line.
    pub raw: Bytes,
    pub data: String,
}

#[derive(Default)]
pub struct Parser {
    buf: BytesMut,
    scanned: usize,
}

impl Parser {
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<Event> {
        self.buf.extend_from_slice(chunk);
        let mut events = Vec::new();
        while let Some(end) = self.find_end() {
            events.push(event(self.buf.split_to(end).freeze()));
            self.scanned = 0;
        }
        events
    }

    /// Whatever is left when the stream ends without a final blank line.
    pub fn finish(&mut self) -> Option<Event> {
        (!self.buf.is_empty()).then(|| event(self.buf.split().freeze()))
    }

    fn find_end(&mut self) -> Option<usize> {
        for i in self.scanned..self.buf.len() {
            if self.buf[i] == b'\n' {
                let line = &self.buf[..i];
                if line.ends_with(b"\n") || line.ends_with(b"\n\r") {
                    return Some(i + 1);
                }
            }
        }
        self.scanned = self.buf.len();
        None
    }
}

fn event(raw: Bytes) -> Event {
    let text = String::from_utf8_lossy(&raw);
    let data: Vec<&str> = text
        .lines()
        .filter_map(|l| l.strip_prefix("data:"))
        .map(|d| d.strip_prefix(' ').unwrap_or(d))
        .collect();
    Event { data: data.join("\n"), raw: raw.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_survive_any_chunking() {
        let stream = "event: a\ndata: {\"x\":\"é\"}\n\n: ping\n\ndata: 1\r\ndata: 2\r\n\r\ndata: [DONE]";
        for size in 1..stream.len() {
            let mut p = Parser::default();
            let mut events: Vec<Event> = stream.as_bytes().chunks(size).flat_map(|c| p.feed(c)).collect();
            events.extend(p.finish());
            let data: Vec<&str> = events.iter().map(|e| e.data.as_str()).collect();
            assert_eq!(data, ["{\"x\":\"é\"}", "", "1\n2", "[DONE]"], "chunk size {size}");
            let raw: Vec<u8> = events.iter().flat_map(|e| e.raw.to_vec()).collect();
            assert_eq!(raw, stream.as_bytes());
        }
    }
}
