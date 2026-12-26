//! Non-blocking HTTP/1.1 & HTTPS Server-Sent Events (`text/event-stream`) client
//! over EwokOS `libsocket` + `wolfSSL`, exposed as `ewok.sse.{open,poll,close}`.
//!
//! Supports both `GET` event streams and `POST` streaming APIs (e.g. OpenAI-
//! compatible `/chat/completions` with custom `Authorization` headers, JSON body,
//! optional HTTP proxy CONNECT tunnel, and `Transfer-Encoding: chunked`).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::desk_ffi::TcpRecv;
use crate::http_transport::{ChunkedDecoder, ParsedUrl, StreamConn, build_request_head};

const MAX_STREAMS: usize = 8;
const MAX_RAW_BUFFER: usize = 512 * 1024;

/// One decoded Server-Sent Event frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    /// Event type (`event:` field, defaults to `"message"`).
    pub event: String,
    /// Optional event identifier (`id:` field).
    pub id: String,
    /// Event payload (`data:` lines joined by `'\n'`).
    pub data: String,
}

/// Options for opening an SSE stream (`GET` or `POST`, HTTP or HTTPS).
#[derive(Debug, Clone)]
pub struct SseOpenOptions {
    /// Target `http://` or `https://` URL.
    pub url: String,
    /// HTTP method (`"GET"` or `"POST"`).
    pub method: String,
    /// Extra HTTP request headers.
    pub headers: Vec<(String, String)>,
    /// Optional request payload (for `POST` streaming APIs).
    pub body: Option<Vec<u8>>,
    /// Optional `Last-Event-ID` resume header.
    pub last_event_id: Option<String>,
    /// Optional `http://host:port` proxy URL.
    pub proxy: Option<String>,
    /// Connect and header-read timeout in milliseconds.
    pub timeout_ms: i32,
}

#[derive(Debug, Default)]
struct SseParser {
    line_buf: Vec<u8>,
    cur_event: String,
    cur_id: String,
    cur_data: Vec<String>,
}

impl SseParser {
    fn feed(&mut self, bytes: &[u8]) -> Vec<SseEvent> {
        let mut events = Vec::new();
        self.line_buf.extend_from_slice(bytes);
        while let Some(nl) = self.line_buf.iter().position(|&b| b == b'\n') {
            let mut end = nl;
            if end > 0 && self.line_buf[end - 1] == b'\r' {
                end -= 1;
            }
            let line = String::from_utf8_lossy(&self.line_buf[..end]).into_owned();
            self.line_buf.drain(..nl + 1);
            self.process_line(&line, &mut events);
        }
        events
    }

    fn flush(&mut self) -> Vec<SseEvent> {
        let mut events = Vec::new();
        if !self.line_buf.is_empty() {
            let line = String::from_utf8_lossy(&self.line_buf)
                .trim_end_matches('\r')
                .to_string();
            self.line_buf.clear();
            self.process_line(&line, &mut events);
        }
        self.emit_pending(&mut events);
        events
    }

    fn process_line(&mut self, line: &str, out: &mut Vec<SseEvent>) {
        if line.is_empty() {
            self.emit_pending(out);
            return;
        }
        if line.starts_with(':') {
            return; // SSE comment / heartbeat
        }
        let (field, raw_val) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line, ""),
        };
        match field {
            "event" => {
                self.cur_event.clear();
                self.cur_event.push_str(raw_val);
            }
            "data" => {
                self.cur_data.push(raw_val.to_string());
            }
            "id" => {
                if !raw_val.contains('\0') {
                    self.cur_id.clear();
                    self.cur_id.push_str(raw_val);
                }
            }
            _ => {}
        }
    }

    fn emit_pending(&mut self, out: &mut Vec<SseEvent>) {
        if self.cur_data.is_empty() {
            self.cur_event.clear();
            return;
        }
        let event = if self.cur_event.is_empty() {
            "message".to_string()
        } else {
            std::mem::take(&mut self.cur_event)
        };
        let data = self.cur_data.join("\n");
        self.cur_data.clear();
        out.push(SseEvent {
            event,
            id: self.cur_id.clone(),
            data,
        });
    }
}

struct SseStream {
    conn: StreamConn,
    closed: bool,
    chunked: Option<ChunkedDecoder>,
    parser: SseParser,
    decoded_buf: Vec<u8>,
}

impl SseStream {
    fn ingest_raw(&mut self, raw: &[u8]) {
        if raw.is_empty() {
            return;
        }
        if let Some(dec) = self.chunked.as_mut() {
            if dec.feed(raw, &mut self.decoded_buf).is_err() || dec.eof {
                self.closed = true;
            }
        } else {
            self.decoded_buf.extend_from_slice(raw);
        }
    }

    fn poll(&mut self) -> Vec<SseEvent> {
        if !self.closed {
            let mut chunk = [0u8; 8192];
            for _ in 0..32 {
                if self.decoded_buf.len() >= MAX_RAW_BUFFER {
                    break;
                }
                match self.conn.recv(&mut chunk) {
                    TcpRecv::Data(n) => {
                        self.ingest_raw(&chunk[..n]);
                        if self.closed {
                            break;
                        }
                    }
                    TcpRecv::WouldBlock => break,
                    TcpRecv::Eof | TcpRecv::Err(_) => {
                        self.closed = true;
                        break;
                    }
                }
            }
        }

        let mut events = if self.decoded_buf.is_empty() {
            Vec::new()
        } else {
            let bytes = std::mem::take(&mut self.decoded_buf);
            self.parser.feed(&bytes)
        };
        if self.closed {
            events.extend(self.parser.flush());
            self.conn.close();
        }
        events
    }

    fn close_now(&mut self) {
        self.closed = true;
        self.conn.close();
    }
}

struct SseRegistry {
    next_id: u32,
    streams: HashMap<u32, SseStream>,
}

fn registry() -> &'static Mutex<SseRegistry> {
    static REG: OnceLock<Mutex<SseRegistry>> = OnceLock::new();
    REG.get_or_init(|| {
        Mutex::new(SseRegistry {
            next_id: 1,
            streams: HashMap::new(),
        })
    })
}

/// Opens a new non-blocking SSE stream (`GET` or `POST`, `http://` or `https://`).
pub fn sse_open_with_options(opts: SseOpenOptions) -> Result<u32, String> {
    let url = ParsedUrl::parse(&opts.url)
        .ok_or_else(|| "invalid sse url (expected http:// or https://)".to_string())?;
    let method = opts.method.trim().to_ascii_uppercase();
    let method = match method.as_str() {
        "" => "GET",
        "GET" | "POST" => method.as_str(),
        _ => return Err("unsupported sse HTTP method (expected GET or POST)".to_string()),
    };

    let (mut conn, use_abs_proxy) =
        StreamConn::connect(&url, opts.proxy.as_deref(), opts.timeout_ms)?;

    let mut headers = opts.headers;
    if !headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("cache-control"))
    {
        headers.push(("Cache-Control".to_string(), "no-cache".to_string()));
    }
    if let Some(id) = opts
        .last_event_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        headers.push(("Last-Event-ID".to_string(), id.to_string()));
    }

    let body_bytes = opts.body.as_deref().unwrap_or(&[]);
    let mut wire = build_request_head(
        &url,
        use_abs_proxy,
        method,
        &headers,
        body_bytes.len(),
        Some("text/event-stream"),
        "keep-alive",
    )?;
    if !body_bytes.is_empty() {
        wire.extend_from_slice(body_bytes);
    }

    if let Err(rc) = conn.send_all(&wire) {
        conn.close();
        return Err(format!("sse request send failed (rc={rc})"));
    }

    let (resp, header_end) = match conn.read_response_headers(opts.timeout_ms) {
        Ok(v) => v,
        Err(e) => {
            conn.close();
            return Err(format!("sse {e}"));
        }
    };

    let head_str = String::from_utf8_lossy(&resp[..header_end]);
    let mut lines = head_str.lines();
    let status_line = lines.next().unwrap_or("").trim().to_string();
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);

    let mut is_chunked = false;
    for line in lines {
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("transfer-encoding")
            && v.to_ascii_lowercase().contains("chunked")
        {
            is_chunked = true;
        }
    }

    if !(200..300).contains(&status) {
        // Drain a short snippet of the error body so API auth/model errors are clear.
        let mut err_raw = resp[header_end..].to_vec();
        let _ = conn.set_nonblock(true);
        let mut tmp = [0u8; 2048];
        for _ in 0..8 {
            if err_raw.len() >= 4096 {
                break;
            }
            match conn.recv(&mut tmp) {
                TcpRecv::Data(n) => err_raw.extend_from_slice(&tmp[..n]),
                TcpRecv::WouldBlock => {
                    crate::desk_ffi::sleep_ms(10);
                }
                TcpRecv::Eof | TcpRecv::Err(_) => break,
            }
        }
        conn.close();
        let decoded = if is_chunked {
            let mut dec = ChunkedDecoder::default();
            let mut out = Vec::new();
            if dec.feed(&err_raw, &mut out).is_ok() && !out.is_empty() {
                out
            } else {
                err_raw
            }
        } else {
            err_raw
        };
        let snippet = String::from_utf8_lossy(&decoded).trim().to_string();
        if snippet.is_empty() {
            return Err(format!("sse rejected ({status}): {status_line}"));
        }
        let short = if snippet.len() > 400 {
            format!("{}...", &snippet[..400])
        } else {
            snippet
        };
        return Err(format!("sse rejected ({status}): {short}"));
    }

    let _ = conn.set_nonblock(true);
    let leftover = &resp[header_end..];

    let mut stream = SseStream {
        conn,
        closed: false,
        chunked: is_chunked.then(ChunkedDecoder::default),
        parser: SseParser::default(),
        decoded_buf: Vec::new(),
    };
    stream.ingest_raw(leftover);

    let mut reg = registry()
        .lock()
        .map_err(|_| "sse lock poisoned".to_string())?;
    if reg.streams.len() >= MAX_STREAMS {
        let stale: Vec<u32> = reg
            .streams
            .iter()
            .filter(|(_, s)| s.closed)
            .map(|(&id, _)| id)
            .collect();
        for id in stale {
            reg.streams.remove(&id);
        }
        if reg.streams.len() >= MAX_STREAMS {
            stream.close_now();
            return Err("too many open sse streams".to_string());
        }
    }
    let id = reg.next_id;
    reg.next_id = reg.next_id.wrapping_add(1).max(1);
    reg.streams.insert(id, stream);
    Ok(id)
}

/// Backward-compatible helper for simple `GET` SSE streams.
pub fn sse_open(url: &str, last_event_id: Option<&str>, timeout_ms: i32) -> Result<u32, String> {
    sse_open_with_options(SseOpenOptions {
        url: url.to_string(),
        method: "GET".to_string(),
        headers: Vec::new(),
        body: None,
        last_event_id: last_event_id.map(str::to_string),
        proxy: None,
        timeout_ms,
    })
}

/// Drains non-blocking incoming SSE events from stream `id`.
pub fn sse_poll(id: u32) -> Result<(Vec<SseEvent>, bool), String> {
    let mut reg = registry()
        .lock()
        .map_err(|_| "sse lock poisoned".to_string())?;
    let Some(stream) = reg.streams.get_mut(&id) else {
        return Err("unknown sse stream id".to_string());
    };
    let events = stream.poll();
    let closed = stream.closed;
    Ok((events, closed))
}

/// Closes and removes SSE stream `id`.
pub fn sse_close(id: u32) {
    if let Ok(mut reg) = registry().lock()
        && let Some(mut stream) = reg.streams.remove(&id)
    {
        stream.close_now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn decodes_chunked_sse_deltas_and_done_across_splits() {
        let payload = concat!(
            ": open\n\n",
            "event: delta\n",
            "id: 1\n",
            "data: {\"seq\":1,\"delta\":{\"type\":\"text-delta\",\"text\":\"你好\"}}\n\n",
            ": ping 123\n\n",
            "event: delta\n",
            "id: 2\n",
            "data: {\"seq\":2,\"delta\":{\"type\":\"text-delta\",\"text\":\"，世界\"}}\n\n",
            "event: done\n",
            "data: {\"runId\":\"r1\",\"status\":\"finished\"}\n\n",
        );
        let chunk1 = format!("{:x}\r\n{}\r\n", 40, &payload[..40]);
        let chunk2 = format!("{:x}\r\n{}\r\n0\r\n\r\n", payload.len() - 40, &payload[40..]);
        let wire = format!("{chunk1}{chunk2}");

        let mut dec = ChunkedDecoder::default();
        let mut parser = SseParser::default();
        let mut out = Vec::new();
        let mut events = Vec::new();
        for slice in wire.as_bytes().chunks(7) {
            dec.feed(slice, &mut out).expect("chunk decode");
            if !out.is_empty() {
                events.extend(parser.feed(&std::mem::take(&mut out)));
            }
        }
        assert!(dec.eof);
        events.extend(parser.flush());
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].event, "delta");
        assert_eq!(events[0].id, "1");
        assert!(events[0].data.contains("你好"));
        assert_eq!(events[1].event, "delta");
        assert_eq!(events[1].id, "2");
        assert!(events[1].data.contains("，世界"));
        assert_eq!(events[2].event, "done");
        assert!(events[2].data.contains("\"finished\""));
    }

    #[test]
    fn post_sse_with_auth_header_and_json_body_streams_openai_chunks() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();

        let srv = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().expect("accept");
            let mut req = vec![0u8; 4096];
            let n = sock.read(&mut req).expect("read");
            let req_text = String::from_utf8_lossy(&req[..n]).into_owned();
            assert!(req_text.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"));
            assert!(req_text.contains("Authorization: Bearer sk-local-test\r\n"));
            assert!(req_text.contains("\"stream\":true"));

            let sse_body = concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"Hello \"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"EwokOS\"}}]}\n\n",
                "data: [DONE]\n\n",
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n\
                 {:x}\r\n{}\r\n0\r\n\r\n",
                sse_body.len(),
                sse_body
            );
            sock.write_all(resp.as_bytes()).expect("write");
        });

        let id = sse_open_with_options(SseOpenOptions {
            url: format!("http://127.0.0.1:{port}/v1/chat/completions"),
            method: "POST".to_string(),
            headers: vec![
                ("Authorization".to_string(), "Bearer sk-local-test".to_string()),
                ("Content-Type".to_string(), "application/json".to_string()),
            ],
            body: Some(b"{\"model\":\"demo\",\"stream\":true}".to_vec()),
            last_event_id: None,
            proxy: None,
            timeout_ms: 5000,
        })
        .expect("sse_open_with_options");

        let mut all = Vec::new();
        for _ in 0..40 {
            let (evs, closed) = sse_poll(id).expect("poll");
            all.extend(evs);
            if closed {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        sse_close(id);
        srv.join().expect("server thread");

        assert_eq!(all.len(), 3);
        assert!(all[0].data.contains("Hello "));
        assert!(all[1].data.contains("EwokOS"));
        assert_eq!(all[2].data, "[DONE]");
    }
}
