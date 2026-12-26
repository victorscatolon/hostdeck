//! Parser of `text/event-stream` (WHATWG HTML, 9.2.6).
use portopus_core::api::ApiServerEvent;

/// Of one event, so that a server cannot fill the memory.
const MAX_EVENT: usize = 16 << 20;

#[derive(Default)]
pub struct Parser {
    buffer: Vec<u8>,
    started: bool,
    /// The previous piece ended in `\r`: a `\n` right after belongs to it.
    after_cr: bool,
    data: String,
    has_data: bool,
    event: String,
    last_id: Option<String>,
}

impl Parser {
    /// Events completed by `piece`.
    pub fn push(&mut self, piece: &[u8]) -> Vec<ApiServerEvent> {
        let mut events = Vec::new();
        for &byte in piece {
            if std::mem::take(&mut self.after_cr) && byte == b'\n' {
                continue;
            }
            match byte {
                b'\n' | b'\r' => {
                    self.after_cr = byte == b'\r';
                    let line = std::mem::take(&mut self.buffer);
                    events.extend(self.line(&line));
                }
                _ if self.buffer.len() < MAX_EVENT => self.buffer.push(byte),
                _ => {}
            }
        }
        events
    }

    fn line(&mut self, line: &[u8]) -> Option<ApiServerEvent> {
        let line = if std::mem::replace(&mut self.started, true) {
            line
        } else {
            line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line)
        };
        if line.is_empty() {
            return self.dispatch();
        }
        let line = String::from_utf8_lossy(line);
        let (field, value) = line.split_once(':').unwrap_or((&line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => self.event = value.to_owned(),
            "data" => {
                if std::mem::replace(&mut self.has_data, true) {
                    self.data.push('\n');
                }
                if self.data.len() + value.len() <= MAX_EVENT {
                    self.data.push_str(value);
                }
            }
            "id" if !value.contains('\0') => {
                self.last_id = Some(value.to_owned()).filter(|v| !v.is_empty());
            }
            // Comments, `retry` (nothing here reconnects) and unknown fields.
            _ => {}
        }
        None
    }

    fn dispatch(&mut self) -> Option<ApiServerEvent> {
        let event = std::mem::take(&mut self.event);
        let data = std::mem::take(&mut self.data);
        std::mem::take(&mut self.has_data).then(|| ApiServerEvent {
            at: crate::now(),
            id: self.last_id.clone(),
            event: if event.is_empty() {
                "message".into()
            } else {
                event
            },
            data,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STREAM: &[u8] = "\u{feff}: comment\n\nevent: add\ndata: 73857293\nid: 1\n\ndata:first\r\ndata:  second\r\n\r\nevent: no data\n\ndata\n\rdata: é\r\rid\ndata: last\n\ndata: unfinished\n".as_bytes();

    #[test]
    fn parses_in_any_pieces() {
        for size in [1, 2, 3, 1000] {
            let mut parser = Parser::default();
            let events: Vec<_> = STREAM
                .chunks(size)
                .flat_map(|c| parser.push(c))
                .map(|e| (e.event, e.data, e.id))
                .collect();
            let one = Some("1".to_owned());
            let event = |name: &str, data: &str, id: &Option<String>| {
                (name.to_owned(), data.to_owned(), id.clone())
            };
            assert_eq!(
                events,
                [
                    event("add", "73857293", &one),
                    event("message", "first\n second", &one),
                    event("message", "", &one),
                    event("message", "é", &one),
                    event("message", "last", &None),
                ],
                "{size}"
            );
        }
    }
}
