//! Incremental Server-Sent Events (SSE) parser shared across Gemini Interactions, OpenAI
//! Responses, and Anthropic Messages streaming clients.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    pub event: Option<String>,
    pub data: String,
}

#[derive(Debug, Default)]
pub struct SseParser {
    buffer: Vec<u8>,
    current_event: Option<String>,
    data_lines: Vec<String>,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds raw bytes from an HTTP chunk and returns every complete SSE event parsed so far.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        self.buffer.extend_from_slice(chunk);
        let mut events = Vec::new();
        while let Some(pos) = self.buffer.iter().position(|&b| b == b'\n') {
            let mut line = self.buffer.drain(..=pos).collect::<Vec<u8>>();
            if line.ends_with(b"\n") {
                line.pop();
            }
            if line.ends_with(b"\r") {
                line.pop();
            }
            let text = String::from_utf8_lossy(&line);
            self.process_line(&text, &mut events);
        }
        events
    }

    /// Flushes any trailing buffered event at end-of-stream.
    pub fn finish(&mut self) -> Vec<SseEvent> {
        let mut events = Vec::new();
        if !self.buffer.is_empty() {
            let mut line = std::mem::take(&mut self.buffer);
            if line.ends_with(b"\r") {
                line.pop();
            }
            let text = String::from_utf8_lossy(&line);
            self.process_line(&text, &mut events);
        }
        self.dispatch(&mut events);
        events
    }

    fn process_line(&mut self, line: &str, out: &mut Vec<SseEvent>) {
        if line.is_empty() {
            self.dispatch(out);
            return;
        }
        if line.starts_with(':') {
            return;
        }
        let (field, rest) = match line.split_once(':') {
            Some((f, r)) => (f, r.strip_prefix(' ').unwrap_or(r)),
            None => (line, ""),
        };
        match field {
            "event" => self.current_event = Some(rest.to_owned()),
            "data" => self.data_lines.push(rest.to_owned()),
            _ => {}
        }
    }

    fn dispatch(&mut self, out: &mut Vec<SseEvent>) {
        if self.data_lines.is_empty() {
            self.current_event = None;
            return;
        }
        let data = self.data_lines.join("\n");
        self.data_lines.clear();
        let event = self.current_event.take();
        out.push(SseEvent { event, data });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_chunked_crlf_and_multiline_events() {
        let mut parser = SseParser::new();
        let first = parser.push(b"event: step.delta\r\ndata: {\"a\":");
        assert!(first.is_empty());
        let second = parser.push(b"1}\r\n\r\n: keepalive\ndata: line1\ndata: line2\n\n");
        assert_eq!(second.len(), 2);
        assert_eq!(second[0].event.as_deref(), Some("step.delta"));
        assert_eq!(second[0].data, "{\"a\":1}");
        assert_eq!(second[1].event, None);
        assert_eq!(second[1].data, "line1\nline2");
    }
}
