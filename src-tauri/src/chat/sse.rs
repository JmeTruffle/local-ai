//! Incremental Server-Sent Events parser (only the `event` and `data`
//! fields llama-server uses). Bytes arrive in arbitrary chunks; a line longer
//! than the limit is an error instead of unbounded buffering.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    /// `None` for the default `message` event.
    pub event: Option<String>,
    pub data: String,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SseError {
    #[error("SSE line longer than {0} bytes")]
    LineTooLong(usize),
    #[error("SSE stream is not UTF-8")]
    NotUtf8,
}

#[derive(Debug)]
pub struct SseParser {
    max_line: usize,
    line: Vec<u8>,
    event: Option<String>,
    data: Option<String>,
    /// A `\r` ended the last chunk; a following `\n` belongs to it.
    after_cr: bool,
}

impl SseParser {
    pub fn new(max_line: usize) -> Self {
        Self {
            max_line,
            line: Vec::new(),
            event: None,
            data: None,
            after_cr: false,
        }
    }

    /// Feeds bytes and appends complete events to `out`.
    pub fn feed(&mut self, bytes: &[u8], out: &mut Vec<SseEvent>) -> Result<(), SseError> {
        for &byte in bytes {
            if self.after_cr {
                self.after_cr = false;
                if byte == b'\n' {
                    continue;
                }
            }
            match byte {
                b'\n' => self.end_line(out)?,
                b'\r' => {
                    self.after_cr = true;
                    self.end_line(out)?;
                }
                _ => {
                    if self.line.len() >= self.max_line {
                        return Err(SseError::LineTooLong(self.max_line));
                    }
                    self.line.push(byte);
                }
            }
        }
        Ok(())
    }

    fn end_line(&mut self, out: &mut Vec<SseEvent>) -> Result<(), SseError> {
        let line = std::mem::take(&mut self.line);
        if line.is_empty() {
            if let Some(data) = self.data.take() {
                out.push(SseEvent {
                    event: self.event.take(),
                    data,
                });
            }
            self.event = None;
            return Ok(());
        }
        let line = String::from_utf8(line).map_err(|_| SseError::NotUtf8)?;
        if line.starts_with(':') {
            return Ok(());
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line.as_str(), ""),
        };
        match field {
            "data" => match &mut self.data {
                Some(data) => {
                    if data.len() + 1 + value.len() > self.max_line {
                        return Err(SseError::LineTooLong(self.max_line));
                    }
                    data.push('\n');
                    data.push_str(value);
                }
                None => self.data = Some(value.to_owned()),
            },
            "event" => self.event = Some(value.to_owned()),
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_in_pieces(input: &[u8], piece: usize) -> Vec<SseEvent> {
        let mut parser = SseParser::new(1024);
        let mut out = Vec::new();
        for chunk in input.chunks(piece) {
            parser.feed(chunk, &mut out).expect("feed");
        }
        out
    }

    #[test]
    fn events_survive_any_chunking_and_line_endings() {
        let input = "data: {\"a\":1}\n\n: comment\r\nevent: error\r\ndata: {\"b\":\"Привет\"}\r\n\r\ndata: [DONE]\n\n";
        let expected = vec![
            SseEvent {
                event: None,
                data: "{\"a\":1}".into(),
            },
            SseEvent {
                event: Some("error".into()),
                data: "{\"b\":\"Привет\"}".into(),
            },
            SseEvent {
                event: None,
                data: "[DONE]".into(),
            },
        ];
        for piece in [1, 2, 3, 7, input.len()] {
            assert_eq!(
                parse_in_pieces(input.as_bytes(), piece),
                expected,
                "piece {piece}"
            );
        }
    }

    #[test]
    fn multi_line_data_is_joined() {
        assert_eq!(parse_in_pieces(b"data: a\ndata:b\n\n", 4)[0].data, "a\nb");
    }

    #[test]
    fn long_line_is_rejected_without_buffering_it() {
        let mut parser = SseParser::new(8);
        let mut out = Vec::new();
        assert_eq!(
            parser.feed(b"data: 0123456789", &mut out),
            Err(SseError::LineTooLong(8))
        );
    }

    #[test]
    fn invalid_utf8_is_an_error() {
        let mut parser = SseParser::new(64);
        let mut out = Vec::new();
        assert_eq!(
            parser.feed(b"data: \xff\n", &mut out),
            Err(SseError::NotUtf8)
        );
    }
}
