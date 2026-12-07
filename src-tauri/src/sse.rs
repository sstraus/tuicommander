//! Shared, bounded SSE framing. Network chunks are bytes, not UTF-8 boundaries.

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Frame {
    pub id: String,
    pub event: String,
    pub data: String,
}

pub(crate) struct Decoder {
    line: Vec<u8>,
    frame: Frame,
    has_data: bool,
    after_cr: bool,
    pending_bytes: usize,
    max_bytes: usize,
}

impl Decoder {
    /// Limit bytes per frame, including metadata and unfinished lines.
    /// A CRLF pair counts as one line delimiter.
    pub(crate) fn new(max_bytes: usize) -> Self {
        Self {
            line: Vec::new(),
            frame: Frame::default(),
            has_data: false,
            after_cr: false,
            pending_bytes: 0,
            max_bytes,
        }
    }

    pub(crate) fn push(&mut self, bytes: &[u8]) -> Result<Vec<Frame>, String> {
        let mut frames = Vec::new();
        for &byte in bytes {
            let after_cr = std::mem::replace(&mut self.after_cr, byte == b'\r');
            if after_cr && byte == b'\n' {
                continue;
            }
            if self.pending_bytes == self.max_bytes {
                return Err(format!("SSE frame exceeds {} bytes", self.max_bytes));
            }
            self.pending_bytes += 1;
            if matches!(byte, b'\r' | b'\n') {
                if let Some(frame) = self.end_line() {
                    frames.push(frame);
                }
            } else {
                self.line.push(byte);
            }
        }
        Ok(frames)
    }

    /// Explicit compatibility for finite MCP replies without a final blank line.
    /// Live streams must not call this: an unfinished event is not dispatchable.
    pub(crate) fn finish(&mut self) -> Option<Frame> {
        self.end_line().or_else(|| self.take_frame())
    }

    fn end_line(&mut self) -> Option<Frame> {
        if self.line.is_empty() {
            self.pending_bytes = 0;
            return self.take_frame();
        }
        // Decode only complete lines, replacing invalid UTF-8 consistently for
        // all consumers without corrupting characters split between chunks.
        let line = String::from_utf8_lossy(&self.line);
        let (field, value) = line.split_once(':').unwrap_or((&line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "id" if !value.contains('\0') => self.frame.id = value.to_owned(),
            "event" => self.frame.event = value.to_owned(),
            "data" => {
                if self.has_data {
                    self.frame.data.push('\n');
                }
                self.frame.data.push_str(value);
                self.has_data = true;
            }
            _ => {}
        }
        self.line.clear();
        None
    }

    fn take_frame(&mut self) -> Option<Frame> {
        let frame = std::mem::take(&mut self.frame);
        std::mem::take(&mut self.has_data).then_some(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: consumers disagreeing on comments, newline joining, malformed
    // UTF-8, empty data, or network splits inside UTF-8 and CRLF sequences.
    #[test]
    fn conformance_preserves_frames_across_every_chunk_boundary_and_caps_wire_bytes() {
        let cases: &[(&[u8], Vec<Frame>)] = &[
            (b": keepalive\n\n", vec![]),
            (
                b"id: 7\nevent: update\n: comment\ndata: first\ndata: second\n\n",
                vec![Frame {
                    id: "7".into(),
                    event: "update".into(),
                    data: "first\nsecond".into(),
                }],
            ),
            (
                "event: update\r\ndata: caffè\r\n\r\n".as_bytes(),
                vec![Frame {
                    event: "update".into(),
                    data: "caffè".into(),
                    ..Frame::default()
                }],
            ),
            (
                b"data: \xff\n\n",
                vec![Frame {
                    data: "\u{fffd}".into(),
                    ..Frame::default()
                }],
            ),
            (
                b"data\ndata: next\r\rdata:\n\n",
                vec![
                    Frame {
                        data: "\nnext".into(),
                        ..Frame::default()
                    },
                    Frame::default(),
                ],
            ),
            (
                b"id: stale\nevent: stale\n\ndata:  one\n\n",
                vec![Frame {
                    data: " one".into(),
                    ..Frame::default()
                }],
            ),
        ];
        for (wire, expected) in cases {
            for cut in 0..=wire.len() {
                let mut decoder = Decoder::new(1024);
                let mut frames = decoder.push(&wire[..cut]).unwrap();
                frames.extend(decoder.push(&wire[cut..]).unwrap());
                assert_eq!(&frames, expected, "cut {cut} in {wire:?}");
            }
        }
        // Catches: limits checked only after dispatch, or ignoring metadata.
        for wire in [
            b"data: 12345\n\n".as_slice(),
            b"event: 12345\n\n",
            b"1234567890123",
        ] {
            assert!(Decoder::new(12).push(wire).is_err());
        }
        let mut decoder = Decoder::new(9);
        assert_eq!(decoder.push(b"data: a\n\ndata: b\n\n").unwrap().len(), 2);
        let mut decoder = Decoder::new(32);
        assert_eq!(decoder.push(b"data: trailing").unwrap(), [] as [Frame; 0]);
        assert_eq!(decoder.finish().unwrap().data, "trailing");
    }
}
