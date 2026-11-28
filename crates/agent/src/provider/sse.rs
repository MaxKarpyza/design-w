//! Server-sent events, the framing OpenAI-compatible endpoints stream in.
//!
//! The parser is incremental and pure so the wire format can be tested without a socket. A blank
//! line ends an event; several `data:` lines in one event are joined (the SSE rule). `[DONE]` ends
//! the stream.

/// One complete server-sent event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SseItem {
    Data(String),
    Done,
}

#[derive(Default)]
pub struct SseParser {
    data: String,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds one line (without its trailing newline). Returns an item when the line completes an
    /// event.
    pub fn push_line(&mut self, line: &str) -> Option<SseItem> {
        // `BufRead::read_line` keeps the terminator; accept both that and a stripped line.
        let line = line.strip_suffix('\n').unwrap_or(line);
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            return self.flush();
        }
        if let Some(rest) = line.strip_prefix("data:") {
            let rest = rest.strip_prefix(' ').unwrap_or(rest);
            if rest == "[DONE]" {
                return Some(SseItem::Done);
            }
            if !self.data.is_empty() {
                self.data.push('\n');
            }
            self.data.push_str(rest);
        }
        // `event:`, `id:`, `retry:` and `:` comments carry nothing this client uses.
        None
    }

    /// Completes the event still open when the stream ends without a blank line.
    pub fn finish(&mut self) -> Option<SseItem> {
        self.flush()
    }

    fn flush(&mut self) -> Option<SseItem> {
        if self.data.is_empty() {
            return None;
        }
        let data = std::mem::take(&mut self.data);
        Some(SseItem::Data(data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_data_line_per_event() {
        let mut p = SseParser::new();
        assert_eq!(p.push_line("data: {\"a\":1}"), None);
        assert_eq!(p.push_line(""), Some(SseItem::Data("{\"a\":1}".into())));
    }

    #[test]
    fn done_ends_the_stream() {
        let mut p = SseParser::new();
        assert_eq!(p.push_line("data: [DONE]"), Some(SseItem::Done));
    }

    #[test]
    fn multi_line_data_is_joined() {
        let mut p = SseParser::new();
        assert_eq!(p.push_line("data: line1"), None);
        assert_eq!(p.push_line("data: line2"), None);
        assert_eq!(p.push_line(""), Some(SseItem::Data("line1\nline2".into())));
    }

    #[test]
    fn comments_and_fields_are_ignored() {
        let mut p = SseParser::new();
        assert_eq!(p.push_line(": keep-alive"), None);
        assert_eq!(p.push_line("event: message"), None);
        assert_eq!(p.push_line(""), None);
    }

    #[test]
    fn crlf_and_missing_space_are_accepted() {
        let mut p = SseParser::new();
        assert_eq!(p.push_line("data:{\"x\":2}\r"), None);
        assert_eq!(p.push_line(""), Some(SseItem::Data("{\"x\":2}".into())));
    }

    #[test]
    fn newline_terminated_lines_from_bufread_are_accepted() {
        let mut p = SseParser::new();
        assert_eq!(p.push_line("data: {\"a\":1}\n"), None);
        assert_eq!(p.push_line("\n"), Some(SseItem::Data("{\"a\":1}".into())));
        assert_eq!(p.push_line("data: {\"b\":2}\r\n"), None);
        assert_eq!(p.push_line("\r\n"), Some(SseItem::Data("{\"b\":2}".into())));
    }

    #[test]
    fn finish_returns_the_open_event() {
        let mut p = SseParser::new();
        assert_eq!(p.push_line("data: tail"), None);
        assert_eq!(p.finish(), Some(SseItem::Data("tail".into())));
    }
}
