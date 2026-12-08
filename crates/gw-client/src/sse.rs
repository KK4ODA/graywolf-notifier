//! A reader for server-sent events, the format of Graywolf's `GET /api/messages/events`.
//!
//! Graywolf writes `: connected` when the stream opens, `: keepalive` every 15 seconds, and
//! each change as `event: <name>` and one `data: <json>` line followed by a blank line. The
//! reader follows the WHATWG rules so a proxy that splits or re-joins lines changes nothing:
//! lines end in LF or CRLF, a field's one leading space is dropped, several `data` lines join
//! with newlines, and an event is complete only at its blank line, however the bytes were cut.

/// What one line or event of the stream was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SseItem {
    /// A comment line (`: keepalive`), which says the connection is alive.
    Comment(String),
    /// A complete event: its name (`message` when the server named none) and its data.
    Event {
        /// The `event:` field.
        name: String,
        /// The `data:` lines, joined by newlines.
        data: String,
    },
}

/// Turns bytes into events, holding a part line or part event between calls.
#[derive(Debug, Default)]
pub struct SseParser {
    line: Vec<u8>,
    name: String,
    data: String,
    has_data: bool,
}

impl SseParser {
    /// A reader at the start of a stream.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the next bytes and returns every comment and complete event they finish.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<SseItem> {
        let mut items = Vec::new();
        for &b in bytes {
            if b == b'\n' {
                if self.line.last() == Some(&b'\r') {
                    self.line.pop();
                }
                let line = String::from_utf8_lossy(&self.line).into_owned();
                self.line.clear();
                if let Some(item) = self.take_line(&line) {
                    items.push(item);
                }
            } else {
                self.line.push(b);
            }
        }
        items
    }

    fn take_line(&mut self, line: &str) -> Option<SseItem> {
        if line.is_empty() {
            return self.dispatch();
        }
        if let Some(comment) = line.strip_prefix(':') {
            return Some(SseItem::Comment(comment.trim_start().to_owned()));
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line, ""),
        };
        match field {
            "event" => value.clone_into(&mut self.name),
            "data" => {
                if self.has_data {
                    self.data.push('\n');
                }
                self.data.push_str(value);
                self.has_data = true;
            }
            // `id` and `retry` mean nothing here: Graywolf sends neither and replays nothing.
            _ => {}
        }
        None
    }

    fn dispatch(&mut self) -> Option<SseItem> {
        let name = std::mem::take(&mut self.name);
        let data = std::mem::take(&mut self.data);
        if !std::mem::replace(&mut self.has_data, false) {
            return None;
        }
        let name = if name.is_empty() { "message".to_owned() } else { name };
        Some(SseItem::Event { name, data })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(name: &str, data: &str) -> SseItem {
        SseItem::Event { name: name.to_owned(), data: data.to_owned() }
    }

    #[test]
    fn reads_graywolfs_stream() {
        let mut p = SseParser::new();
        let items = p.feed(
            b": connected\n\nevent: message.received\ndata: {\"id\":7}\n\n: keepalive\n\n",
        );
        assert_eq!(
            items,
            vec![
                SseItem::Comment("connected".into()),
                event("message.received", "{\"id\":7}"),
                SseItem::Comment("keepalive".into()),
            ]
        );
    }

    #[test]
    fn an_event_cut_anywhere_comes_out_whole() {
        let stream = b"event: message.acked\r\ndata: {\"id\":1}\r\n\r\nevent: x\ndata: a\ndata: b\n\n";
        for cut in 0..stream.len() {
            let mut p = SseParser::new();
            let mut items = p.feed(&stream[..cut]);
            items.extend(p.feed(&stream[cut..]));
            assert_eq!(items, vec![event("message.acked", "{\"id\":1}"), event("x", "a\nb")], "cut at {cut}");
        }
    }

    #[test]
    fn an_event_without_data_or_a_name_follows_the_rules() {
        let mut p = SseParser::new();
        assert_eq!(p.feed(b"event: lonely\n\n"), vec![]);
        assert_eq!(p.feed(b"data:no space\n\n"), vec![event("message", "no space")]);
        assert_eq!(p.feed(b"id: 4\nretry: 10\ndata: x\n\n"), vec![event("message", "x")]);
    }

    #[test]
    fn an_unfinished_event_is_held() {
        let mut p = SseParser::new();
        assert_eq!(p.feed(b"event: message.received\ndata: {}\n"), vec![]);
        assert_eq!(p.feed(b"\n"), vec![event("message.received", "{}")]);
    }
}
