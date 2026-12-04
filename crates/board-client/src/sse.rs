//! Server-sent events, as `GET /events` streams them: frames of `id`, `event` and `data` lines,
//! each ended by a blank line. A frame with only an `id` moves the cursor past events the filters
//! skipped; comments (`: ping`) keep the connection alive.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub id: Option<String>,
    pub event: Option<String>,
    pub data: Option<String>,
}

/// A line longer than this is dropped, so a broken server can't grow the buffer without end.
const LINE_MAX: usize = 4 << 20;

#[derive(Default)]
pub struct Parser {
    line: Vec<u8>,
    /// The last byte was a CR, so an LF right after it ends nothing.
    cr: bool,
    overflow: bool,
    cur: Frame,
}

impl Parser {
    /// Takes the next bytes of the stream; the frames they complete go to `out`.
    pub fn feed(&mut self, bytes: &[u8], out: &mut Vec<Frame>) {
        for &b in bytes {
            match b {
                b'\n' if self.cr => self.cr = false,
                b'\n' | b'\r' => {
                    self.cr = b == b'\r';
                    self.end_line(out);
                }
                _ => {
                    self.cr = false;
                    if self.line.len() < LINE_MAX {
                        self.line.push(b);
                    } else {
                        self.overflow = true;
                    }
                }
            }
        }
    }

    fn end_line(&mut self, out: &mut Vec<Frame>) {
        let line = std::mem::take(&mut self.line);
        if std::mem::take(&mut self.overflow) {
            return;
        }
        if line.is_empty() {
            let f = std::mem::take(&mut self.cur);
            if f.id.is_some() || f.data.is_some() {
                out.push(f);
            }
            return;
        }
        if line[0] == b':' {
            return;
        }
        let line = String::from_utf8_lossy(&line);
        let (field, value) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line.as_ref(), ""),
        };
        match field {
            "id" => self.cur.id = Some(value.to_string()),
            "event" => self.cur.event = Some(value.to_string()),
            "data" => match &mut self.cur.data {
                Some(d) => {
                    d.push('\n');
                    d.push_str(value);
                }
                None => self.cur.data = Some(value.to_string()),
            },
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_documented_stream() {
        let stream = ": connected\n\nid: 812\n\nid: 813\nevent: board\ndata: {\"cursor\":\"813\"}\n\nid: 814\n\n: ping\n\n";
        let mut p = Parser::default();
        let mut out = Vec::new();
        // In pieces that split lines and the CRLF the other way.
        for chunk in stream.as_bytes().chunks(5) {
            p.feed(chunk, &mut out);
        }
        assert_eq!(out.len(), 3);
        assert_eq!(out[0], Frame { id: Some("812".into()), ..Default::default() });
        assert_eq!(out[1].event.as_deref(), Some("board"));
        assert_eq!(out[1].data.as_deref(), Some("{\"cursor\":\"813\"}"));
        assert_eq!(out[2].id.as_deref(), Some("814"));
    }

    #[test]
    fn handles_crlf_and_multiline_data() {
        let mut p = Parser::default();
        let mut out = Vec::new();
        p.feed(b"id: 1\r\ndata: a\r", &mut out);
        p.feed(b"\ndata:b\r\n\r\n", &mut out);
        assert_eq!(out, vec![Frame { id: Some("1".into()), event: None, data: Some("a\nb".into()) }]);
    }
}
