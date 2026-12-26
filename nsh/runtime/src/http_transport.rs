//! Unified HTTP/1.1 & HTTPS (wolfSSL) transport with optional HTTP proxy
//! (`CONNECT` tunnel), custom headers, and RFC 9112 chunked transfer decoding.
//!
//! Shared by both `ewok.net.fetch` (`services.rs`) and `ewok.sse.open`
//! (`sse_client.rs`) so local EwokOS agents can call both cloud HTTPS LLM APIs
//! and local HTTP endpoints cleanly.

use std::collections::BTreeMap;

use crate::desk_ffi::{
    TcpRecv, sleep_ms, tcp_close, tcp_connect, tcp_recv, tcp_send, tcp_set_nonblock, time_us,
    tls_close, tls_recv, tls_send, tls_set_nonblock, tls_wrap,
};

const MAX_HEADER_BYTES: usize = 32 * 1024;
const MAX_FETCH_BODY_BYTES: usize = 2 * 1024 * 1024;

/// Parsed `http://` or `https://` URL components.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUrl {
    /// True for `https://`, false for `http://`.
    pub https: bool,
    /// Hostname or IPv4 literal.
    pub host: String,
    /// TCP port (defaults to 443 for HTTPS, 80 for HTTP).
    pub port: u16,
    /// Request path + optional query string.
    pub path: String,
}

impl ParsedUrl {
    /// Parses `http://host[:port][/path]` or `https://host[:port][/path]`.
    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        let (https, rest) = if let Some(r) = s.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = s.strip_prefix("http://") {
            (false, r)
        } else {
            return None;
        };
        let (host_port, path) = match rest.find(|c| ['/', '?'].contains(&c)) {
            Some(idx) if rest.as_bytes()[idx] == b'?' => (&rest[..idx], format!("/{}", &rest[idx..])),
            Some(idx) => (&rest[..idx], rest[idx..].to_string()),
            None => (rest, "/".to_string()),
        };
        let default_port = if https { 443u16 } else { 80u16 };
        let (host, port) = match host_port.rsplit_once(':') {
            Some((h, p)) => (h.trim(), p.parse::<u16>().ok()?),
            None => (host_port.trim(), default_port),
        };
        if host.is_empty()
            || port == 0
            || host.contains('\r')
            || host.contains('\n')
            || path.contains('\r')
            || path.contains('\n')
        {
            return None;
        }
        Some(Self {
            https,
            host: host.to_string(),
            port,
            path,
        })
    }

    /// Formats the HTTP `Host` header value (omits default ports `:80` / `:443`).
    pub fn host_header(&self) -> String {
        let is_default = (!self.https && self.port == 80) || (self.https && self.port == 443);
        if is_default {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    /// Formats the full absolute URL (used for plain HTTP proxy requests).
    pub fn absolute_uri(&self) -> String {
        let scheme = if self.https { "https" } else { "http" };
        format!("{scheme}://{}{}", self.host_header(), self.path)
    }
}

#[derive(Copy, Clone)]
enum ConnKind {
    Plain(i32),
    Tls(i32),
    Closed,
}

/// Active TCP or TLS stream connection (automatically closed on drop).
pub struct StreamConn {
    kind: ConnKind,
}

impl StreamConn {
    /// Connects to `target`, optionally tunneling through an HTTP `proxy`
    /// (`http://host:port`). Returns `(conn, use_absolute_proxy_uri)`.
    pub fn connect(
        target: &ParsedUrl,
        proxy: Option<&str>,
        timeout_ms: i32,
    ) -> Result<(Self, bool), String> {
        let proxy_trimmed = proxy.map(str::trim).filter(|s| !s.is_empty());
        if let Some(proxy_str) = proxy_trimmed {
            let proxy_url = ParsedUrl::parse(proxy_str)
                .ok_or_else(|| format!("invalid proxy url: {proxy_str}"))?;
            if proxy_url.https {
                return Err("https proxy itself is not supported; use http://host:port".to_string());
            }
            let fd = tcp_connect(&proxy_url.host, proxy_url.port, timeout_ms)
                .map_err(|rc| format!("proxy tcp connect failed (rc={rc})"))?;
            if !target.https {
                return Ok((Self { kind: ConnKind::Plain(fd) }, true));
            }
            // Establish HTTP CONNECT tunnel for HTTPS target.
            let connect_req = format!(
                "CONNECT {}:{} HTTP/1.1\r\nHost: {}:{}\r\nProxy-Connection: Keep-Alive\r\n\r\n",
                target.host, target.port, target.host, target.port
            );
            if let Err(rc) = tcp_send(fd, connect_req.as_bytes()) {
                tcp_close(fd);
                return Err(format!("proxy CONNECT send failed (rc={rc})"));
            }
            let mut plain = Self { kind: ConnKind::Plain(fd) };
            let (resp_buf, header_end) = match plain.read_response_headers(timeout_ms) {
                Ok(v) => v,
                Err(e) => {
                    plain.close();
                    return Err(format!("proxy CONNECT failed: {e}"));
                }
            };
            let head = String::from_utf8_lossy(&resp_buf[..header_end]);
            let status_line = head.lines().next().unwrap_or("").trim();
            let status = status_line
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or(0);
            if !(200..300).contains(&status) {
                plain.close();
                return Err(format!("proxy CONNECT rejected: {status_line}"));
            }
            // Detach raw fd from `plain` without closing and wrap with wolfSSL TLS.
            let raw_fd = match std::mem::replace(&mut plain.kind, ConnKind::Closed) {
                ConnKind::Plain(f) => f,
                _ => unreachable!(),
            };
            match tls_wrap(raw_fd, &target.host) {
                Ok(handle) => Ok((Self { kind: ConnKind::Tls(handle) }, false)),
                Err(rc) => {
                    tcp_close(raw_fd);
                    Err(format!("tls handshake over proxy failed (rc={rc})"))
                }
            }
        } else {
            let fd = tcp_connect(&target.host, target.port, timeout_ms)
                .map_err(|rc| format!("tcp connect failed (rc={rc})"))?;
            if target.https {
                match tls_wrap(fd, &target.host) {
                    Ok(handle) => Ok((Self { kind: ConnKind::Tls(handle) }, false)),
                    Err(rc) => {
                        tcp_close(fd);
                        Err(format!("tls handshake failed (rc={rc})"))
                    }
                }
            } else {
                Ok((Self { kind: ConnKind::Plain(fd) }, false))
            }
        }
    }

    /// Enables or disables non-blocking I/O on the underlying socket.
    pub fn set_nonblock(&self, enable: bool) -> i32 {
        match self.kind {
            ConnKind::Plain(fd) => tcp_set_nonblock(fd, enable),
            ConnKind::Tls(h) => tls_set_nonblock(h, enable),
            ConnKind::Closed => -1,
        }
    }

    /// Writes all bytes in `data` to the connection.
    pub fn send_all(&self, data: &[u8]) -> Result<usize, i32> {
        match self.kind {
            ConnKind::Plain(fd) => tcp_send(fd, data),
            ConnKind::Tls(h) => tls_send(h, data),
            ConnKind::Closed => Err(-1),
        }
    }

    /// Reads one available chunk into `out`.
    pub fn recv(&self, out: &mut [u8]) -> TcpRecv {
        match self.kind {
            ConnKind::Plain(fd) => tcp_recv(fd, out),
            ConnKind::Tls(h) => tls_recv(h, out),
            ConnKind::Closed => TcpRecv::Eof,
        }
    }

    /// Shuts down and closes the connection.
    pub fn close(&mut self) {
        match std::mem::replace(&mut self.kind, ConnKind::Closed) {
            ConnKind::Plain(fd) if fd >= 0 => tcp_close(fd),
            ConnKind::Tls(h) if h > 0 => tls_close(h),
            _ => {}
        }
    }

    /// Reads until `\r\n\r\n` (or `\n\n`) and returns `(accumulated_bytes, header_end_offset)`.
    pub fn read_response_headers(&self, timeout_ms: i32) -> Result<(Vec<u8>, usize), String> {
        let mut resp = Vec::with_capacity(1024);
        let mut tmp = [0u8; 2048];
        let deadline_us = time_us().saturating_add((timeout_ms.max(200) as u64) * 1000);
        loop {
            match self.recv(&mut tmp) {
                TcpRecv::Data(n) => {
                    resp.extend_from_slice(&tmp[..n]);
                    if let Some(end) = find_header_end(&resp) {
                        return Ok((resp, end));
                    }
                    if resp.len() > MAX_HEADER_BYTES {
                        return Err("http response header too large".to_string());
                    }
                }
                TcpRecv::WouldBlock => {
                    if time_us() >= deadline_us {
                        return Err("timed out waiting for http response headers".to_string());
                    }
                    sleep_ms(5);
                }
                TcpRecv::Eof => {
                    return Err("connection closed before response headers".to_string());
                }
                TcpRecv::Err(rc) => {
                    return Err(format!("socket read error while reading headers (rc={rc})"));
                }
            }
        }
    }
}

impl Drop for StreamConn {
    fn drop(&mut self) {
        self.close();
    }
}

/// Incremental RFC 9112 `Transfer-Encoding: chunked` decoder.
#[derive(Debug, Default)]
pub struct ChunkedDecoder {
    pending: Vec<u8>,
    state: ChunkState,
    /// True once the terminating `0\r\n\r\n` chunk has been decoded.
    pub eof: bool,
}

#[derive(Debug, Default)]
enum ChunkState {
    #[default]
    ReadingSize,
    ReadingData { remaining: usize },
    ReadingDataCrlf,
    ReadingTrailers,
    Done,
}

impl ChunkedDecoder {
    /// Feeds raw wire bytes and appends decoded body bytes into `out`.
    pub fn feed(&mut self, input: &[u8], out: &mut Vec<u8>) -> Result<(), String> {
        self.pending.extend_from_slice(input);
        loop {
            match self.state {
                ChunkState::ReadingSize => {
                    let Some(pos) = find_crlf(&self.pending) else {
                        break;
                    };
                    let line = String::from_utf8_lossy(&self.pending[..pos]).into_owned();
                    self.pending.drain(..pos + 2);
                    let size_hex = line.split(';').next().unwrap_or("").trim();
                    let size = usize::from_str_radix(size_hex, 16)
                        .map_err(|_| format!("invalid chunk size: {size_hex}"))?;
                    if size == 0 {
                        self.state = ChunkState::ReadingTrailers;
                    } else {
                        self.state = ChunkState::ReadingData { remaining: size };
                    }
                }
                ChunkState::ReadingData { remaining } => {
                    if self.pending.is_empty() {
                        break;
                    }
                    let take = remaining.min(self.pending.len());
                    out.extend_from_slice(&self.pending[..take]);
                    self.pending.drain(..take);
                    let left = remaining - take;
                    if left == 0 {
                        self.state = ChunkState::ReadingDataCrlf;
                    } else {
                        self.state = ChunkState::ReadingData { remaining: left };
                    }
                }
                ChunkState::ReadingDataCrlf => {
                    if self.pending.len() < 2 {
                        break;
                    }
                    if &self.pending[..2] == b"\r\n" {
                        self.pending.drain(..2);
                    } else if self.pending[0] == b'\n' {
                        self.pending.drain(..1);
                    }
                    self.state = ChunkState::ReadingSize;
                }
                ChunkState::ReadingTrailers => {
                    if self.pending.starts_with(b"\r\n") {
                        self.pending.drain(..2);
                        self.state = ChunkState::Done;
                        self.eof = true;
                        break;
                    }
                    if self.pending.starts_with(b"\n") {
                        self.pending.drain(..1);
                        self.state = ChunkState::Done;
                        self.eof = true;
                        break;
                    }
                    let Some(pos) = find_crlf(&self.pending) else {
                        break;
                    };
                    self.pending.drain(..pos + 2);
                }
                ChunkState::Done => {
                    self.eof = true;
                    break;
                }
            }
        }
        Ok(())
    }
}

/// Validates and formats an HTTP/1.1 request head (excluding body bytes).
pub fn build_request_head(
    url: &ParsedUrl,
    use_abs_proxy_uri: bool,
    method: &str,
    headers: &[(String, String)],
    body_len: usize,
    default_accept: Option<&str>,
    connection_value: &str,
) -> Result<Vec<u8>, String> {
    let target = if use_abs_proxy_uri {
        url.absolute_uri()
    } else {
        url.path.clone()
    };

    let mut has_host = false;
    let mut has_ua = false;
    let mut has_ct = false;
    let mut has_accept = false;
    let mut has_accept_enc = false;
    let mut has_conn = false;

    for (k, v) in headers {
        if k.is_empty()
            || k.contains('\r')
            || k.contains('\n')
            || k.contains(':')
            || v.contains('\r')
            || v.contains('\n')
        {
            return Err(format!("invalid http header: {k}"));
        }
        if k.eq_ignore_ascii_case("host") {
            has_host = true;
        } else if k.eq_ignore_ascii_case("user-agent") {
            has_ua = true;
        } else if k.eq_ignore_ascii_case("content-type") {
            has_ct = true;
        } else if k.eq_ignore_ascii_case("accept") {
            has_accept = true;
        } else if k.eq_ignore_ascii_case("accept-encoding") {
            has_accept_enc = true;
        } else if k.eq_ignore_ascii_case("connection") {
            has_conn = true;
        }
    }

    let mut req = format!("{method} {target} HTTP/1.1\r\n");
    if !has_host {
        req.push_str(&format!("Host: {}\r\n", url.host_header()));
    }
    if !has_ua {
        req.push_str("User-Agent: EwokOS-NSH/1.4\r\n");
    }
    if !has_accept_enc {
        req.push_str("Accept-Encoding: identity\r\n");
    }
    if !has_accept
        && let Some(accept) = default_accept
    {
        req.push_str(&format!("Accept: {accept}\r\n"));
    }
    if !has_conn {
        req.push_str(&format!("Connection: {connection_value}\r\n"));
    }
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("content-length") {
            continue;
        }
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    let needs_cl = body_len > 0 || matches!(method, "POST" | "PUT" | "PATCH");
    if body_len > 0 && !has_ct {
        req.push_str("Content-Type: application/json\r\n");
    }
    if needs_cl {
        req.push_str(&format!("Content-Length: {body_len}\r\n"));
    }
    req.push_str("\r\n");
    Ok(req.into_bytes())
}

/// Decoded HTTP response for `ewok.net.fetch`.
pub struct HttpResponse {
    /// Numeric HTTP status code (e.g. 200).
    pub status: u16,
    /// Raw status line (e.g. `HTTP/1.1 200 OK`).
    pub status_line: String,
    /// Lowercased response header map.
    pub headers: BTreeMap<String, String>,
    /// Decoded UTF-8 response body.
    pub body: String,
    /// End-to-end request latency in milliseconds.
    pub latency_ms: u64,
}

/// Executes a full HTTP/HTTPS request with custom headers, optional proxy,
/// and automatic chunked transfer decoding.
pub fn http_fetch(
    url: &ParsedUrl,
    method: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
    proxy: Option<&str>,
    timeout_ms: i32,
) -> Result<HttpResponse, String> {
    let t0 = time_us();
    let (mut conn, use_abs_proxy) = StreamConn::connect(url, proxy, timeout_ms)?;
    let body_bytes = body.unwrap_or(&[]);
    let mut wire = build_request_head(
        url,
        use_abs_proxy,
        method,
        headers,
        body_bytes.len(),
        None,
        "close",
    )?;
    if !body_bytes.is_empty() {
        wire.extend_from_slice(body_bytes);
    }

    if let Err(rc) = conn.send_all(&wire) {
        conn.close();
        return Err(format!("http request send failed (rc={rc})"));
    }

    let (resp_buf, header_end) = match conn.read_response_headers(timeout_ms) {
        Ok(v) => v,
        Err(e) => {
            conn.close();
            return Err(e);
        }
    };

    let head_str = String::from_utf8_lossy(&resp_buf[..header_end]);
    let mut lines = head_str.lines();
    let status_line = lines.next().unwrap_or("").trim().to_string();
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);

    let mut resp_headers = BTreeMap::new();
    let mut is_chunked = false;
    let mut content_length: Option<usize> = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "transfer-encoding" && val.to_ascii_lowercase().contains("chunked") {
                is_chunked = true;
            } else if key == "content-length" {
                content_length = val.parse::<usize>().ok();
            }
            resp_headers.insert(key, val);
        }
    }

    let mut body_out = Vec::new();
    let mut chunk_dec = is_chunked.then(ChunkedDecoder::default);
    let leftover = &resp_buf[header_end..];

    if method != "HEAD" && status != 204 && status != 304 {
        if let Some(dec) = chunk_dec.as_mut() {
            if !leftover.is_empty() {
                dec.feed(leftover, &mut body_out)?;
            }
        } else {
            body_out.extend_from_slice(leftover);
        }

        let deadline_us = time_us().saturating_add((timeout_ms.max(200) as u64) * 1000);
        let mut tmp = [0u8; 8192];
        loop {
            if body_out.len() >= MAX_FETCH_BODY_BYTES {
                break;
            }
            if let Some(dec) = chunk_dec.as_ref()
                && dec.eof
            {
                break;
            }
            if chunk_dec.is_none()
                && let Some(cl) = content_length
                && body_out.len() >= cl
            {
                body_out.truncate(cl);
                break;
            }
            match conn.recv(&mut tmp) {
                TcpRecv::Data(n) => {
                    if let Some(dec) = chunk_dec.as_mut() {
                        dec.feed(&tmp[..n], &mut body_out)?;
                    } else {
                        body_out.extend_from_slice(&tmp[..n]);
                    }
                }
                TcpRecv::WouldBlock => {
                    if time_us() >= deadline_us {
                        break;
                    }
                    sleep_ms(5);
                }
                TcpRecv::Eof | TcpRecv::Err(_) => break,
            }
        }
    }

    conn.close();
    let latency_ms = time_us().saturating_sub(t0) / 1000;
    Ok(HttpResponse {
        status,
        status_line,
        headers: resp_headers,
        body: String::from_utf8_lossy(&body_out).into_owned(),
        latency_ms,
    })
}

/// Returns the byte offset of the first `\r\n` sequence in `buf`.
pub fn find_crlf(buf: &[u8]) -> Option<usize> {
    buf.windows(2).position(|w| w == b"\r\n")
}

/// Returns the byte offset immediately after the HTTP header terminator.
pub fn find_header_end(buf: &[u8]) -> Option<usize> {
    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
        return Some(pos + 4);
    }
    buf.windows(2).position(|w| w == b"\n\n").map(|p| p + 2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn parses_http_and_https_urls_with_default_and_custom_ports() {
        let u1 = ParsedUrl::parse("https://api.openai.com/v1/chat/completions").unwrap();
        assert!(u1.https);
        assert_eq!(u1.host, "api.openai.com");
        assert_eq!(u1.port, 443);
        assert_eq!(u1.path, "/v1/chat/completions");
        assert_eq!(u1.host_header(), "api.openai.com");

        let u2 = ParsedUrl::parse("http://10.0.2.2:11434/v1/models?all=1").unwrap();
        assert!(!u2.https);
        assert_eq!(u2.host, "10.0.2.2");
        assert_eq!(u2.port, 11434);
        assert_eq!(u2.path, "/v1/models?all=1");
        assert_eq!(u2.host_header(), "10.0.2.2:11434");
    }

    #[test]
    fn http_fetch_sends_custom_headers_and_decodes_chunked_post_response() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();

        let srv = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().expect("accept");
            let mut req = vec![0u8; 4096];
            let n = sock.read(&mut req).expect("read");
            let req_text = String::from_utf8_lossy(&req[..n]).into_owned();
            assert!(req_text.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"));
            assert!(req_text.contains("Authorization: Bearer test-token-123\r\n"));
            assert!(req_text.contains("{\"model\":\"test\"}"));

            let body = "{\"ok\":true,\"reply\":\"你好 EwokAgent\"}";
            let part1 = &body[..12];
            let part2 = &body[12..];
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n\
                 {:x}\r\n{}\r\n{:x}\r\n{}\r\n0\r\n\r\n",
                part1.len(),
                part1,
                part2.len(),
                part2
            );
            sock.write_all(resp.as_bytes()).expect("write");
        });

        let url = ParsedUrl::parse(&format!("http://127.0.0.1:{port}/v1/chat/completions")).unwrap();
        let headers = vec![(
            "Authorization".to_string(),
            "Bearer test-token-123".to_string(),
        )];
        let resp = http_fetch(
            &url,
            "POST",
            &headers,
            Some(b"{\"model\":\"test\"}"),
            None,
            5000,
        )
        .expect("http_fetch");
        srv.join().expect("server thread");

        assert_eq!(resp.status, 200);
        assert_eq!(resp.body, "{\"ok\":true,\"reply\":\"你好 EwokAgent\"}");
    }
}
