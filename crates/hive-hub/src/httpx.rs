#![allow(unused_variables, dead_code, unused_imports)]

use anyhow::{Result, anyhow};
use bytes::Bytes;
use futures::{Stream, StreamExt};
use hive_bus::CancellationToken;
use http_body_util::{BodyExt, Full, StreamBody, combinators::BoxBody};
use hyper::body::{Frame, Incoming};
use hyper::header::{self, HeaderName, HeaderValue};
use hyper::http::{HeaderMap, Method, Response, StatusCode};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use std::convert::Infallible;
use std::io;
use std::net::{SocketAddr, TcpListener};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context as TaskContext, Poll};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};
use url::Url;

pub struct Request {
    pub method: String,
    pub url: Url,
    path: String,
    pub header: HeaderMap,
    pub body: Vec<u8>,
    pub remote_addr: SocketAddr,
    pub ctx: CancellationToken,
    pub force_query: bool,
    /// The request reached the hub on its front listener (ADR-070 rule 5,
    /// `hub.allow_remote`): it came through the hosted front's relay, so no
    /// header of it is trusted to say otherwise and every write must carry
    /// a member's passkey signature.
    pub via_front: bool,
}

impl Request {
    pub fn path(&self) -> &str {
        &self.path
    }
    pub fn raw_query(&self) -> &str {
        self.url.query().unwrap_or("")
    }
    pub fn force_query(&self) -> bool {
        self.force_query
    }
    pub fn query(&self, key: &str) -> String {
        self.query_all(key).into_iter().next().unwrap_or_default()
    }
    pub fn query_all(&self, key: &str) -> Vec<String> {
        self.url
            .query_pairs()
            .filter(|(k, _)| k == key)
            .map(|(_, v)| v.into_owned())
            .collect()
    }
    pub fn header(&self, name: &str) -> String {
        self.header
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string()
    }
    /// A header's value when the request carries one that says something:
    /// `None` for a header that is missing, empty or not text. For a value
    /// that must be there (a nonce, a credential), so that "absent" is never
    /// an empty string a later step could take for a value.
    pub fn header_opt(&self, name: &str) -> Option<String> {
        self.header
            .get(name)
            .and_then(|v| v.to_str().ok())
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    }
    pub fn host(&self) -> String {
        self.header(header::HOST.as_str())
    }
}

struct Head {
    status: u16,
    headers: HeaderMap,
    rx: mpsc::UnboundedReceiver<Bytes>,
    ctx: CancellationToken,
}

struct ResponseInner {
    status: u16,
    wrote_header: bool,
    headers: HeaderMap,
    buffer: Vec<u8>,
    streaming: bool,
    head_tx: Option<oneshot::Sender<Head>>,
    body_tx: Option<mpsc::UnboundedSender<Bytes>>,
    body_rx: Option<mpsc::UnboundedReceiver<Bytes>>,
    ctx: CancellationToken,
}

pub struct ResponseWriter {
    inner: Arc<Mutex<ResponseInner>>,
}

impl ResponseWriter {
    fn new(ctx: CancellationToken, head_tx: oneshot::Sender<Head>) -> Self {
        let (body_tx, body_rx) = mpsc::unbounded_channel();
        Self {
            inner: Arc::new(Mutex::new(ResponseInner {
                status: 200,
                wrote_header: false,
                headers: HeaderMap::new(),
                buffer: Vec::new(),
                streaming: false,
                head_tx: Some(head_tx),
                body_tx: Some(body_tx),
                body_rx: Some(body_rx),
                ctx,
            })),
        }
    }

    pub fn header_mut(&mut self) -> impl std::ops::DerefMut<Target = HeaderMap> + '_ {
        parking_lot_style_header_guard(self.inner.lock().expect("response writer poisoned"))
    }

    pub fn write_header(&mut self, status: u16) {
        let mut inner = self.inner.lock().expect("response writer poisoned");
        if !inner.wrote_header {
            inner.status = status;
            inner.wrote_header = true;
        }
    }

    pub fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let mut inner = self.inner.lock().expect("response writer poisoned");
        if !inner.wrote_header {
            inner.status = 200;
            inner.wrote_header = true;
        }
        if inner.streaming {
            if let Some(tx) = &inner.body_tx {
                tx.send(Bytes::copy_from_slice(data)).map_err(|_| {
                    inner.ctx.cancel();
                    io::Error::new(io::ErrorKind::BrokenPipe, "client disconnected")
                })?;
            }
        } else {
            inner.buffer.extend_from_slice(data);
        }
        Ok(data.len())
    }

    pub fn flush(&mut self) -> io::Result<()> {
        let mut inner = self.inner.lock().expect("response writer poisoned");
        if !inner.wrote_header {
            inner.status = 200;
            inner.wrote_header = true;
        }
        if !inner.streaming {
            inner.streaming = true;
            let Some(tx) = inner.head_tx.take() else {
                return Ok(());
            };
            let Some(rx) = inner.body_rx.take() else {
                return Ok(());
            };
            let head = Head {
                status: inner.status,
                headers: inner.headers.clone(),
                rx,
                ctx: inner.ctx.clone(),
            };
            let _ = tx.send(head);
        }
        if !inner.buffer.is_empty() {
            let bytes = Bytes::from(std::mem::take(&mut inner.buffer));
            if let Some(body_tx) = &inner.body_tx {
                body_tx.send(bytes).map_err(|_| {
                    inner.ctx.cancel();
                    io::Error::new(io::ErrorKind::BrokenPipe, "client disconnected")
                })?;
            }
        }
        Ok(())
    }

    fn finish(&mut self) {
        let mut inner = self.inner.lock().expect("response writer poisoned");
        if !inner.streaming {
            let Some(tx) = inner.head_tx.take() else {
                return;
            };
            let Some(rx) = inner.body_rx.take() else {
                return;
            };
            inner.streaming = true;
            let head = Head {
                status: if inner.wrote_header {
                    inner.status
                } else {
                    200
                },
                headers: inner.headers.clone(),
                rx,
                ctx: inner.ctx.clone(),
            };
            let body = Bytes::from(std::mem::take(&mut inner.buffer));
            if !body.is_empty()
                && let Some(body_tx) = &inner.body_tx
            {
                let _ = body_tx.send(body);
            }
            let _ = tx.send(head);
        }
        inner.body_tx.take();
    }
}

struct HeaderGuard<'a>(std::sync::MutexGuard<'a, ResponseInner>);
fn parking_lot_style_header_guard(g: std::sync::MutexGuard<'_, ResponseInner>) -> HeaderGuard<'_> {
    HeaderGuard(g)
}
impl std::ops::Deref for HeaderGuard<'_> {
    type Target = HeaderMap;
    fn deref(&self) -> &Self::Target {
        &self.0.headers
    }
}
impl std::ops::DerefMut for HeaderGuard<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0.headers
    }
}

pub type HandlerFn = Arc<dyn Fn(&mut ResponseWriter, &Request) + Send + Sync>;

pub fn http_redirect(w: &mut ResponseWriter, r: &Request, target: &str, code: u16) {
    if let Ok(v) = HeaderValue::from_str(target) {
        w.header_mut().insert(header::LOCATION, v);
    }
    if r.method == "GET" {
        w.header_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        );
        w.write_header(code);
        let escaped = target
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&#34;")
            .replace('\'', "&#39;");
        let _ = w.write(format!("<a href=\"{}\">{}</a>.\n", escaped, status_text(code)).as_bytes());
    } else {
        w.write_header(code);
    }
}

pub fn http_error(w: &mut ResponseWriter, msg: &str, code: u16) {
    w.header_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    w.header_mut().insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    w.write_header(code);
    let _ = w.write(format!("{}\n", msg).as_bytes());
}

pub fn status_text(code: u16) -> &'static str {
    match code {
        100 => "Continue",
        101 => "Switching Protocols",
        102 => "Processing",
        103 => "Early Hints",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        203 => "Non-Authoritative Information",
        204 => "No Content",
        205 => "Reset Content",
        206 => "Partial Content",
        207 => "Multi-Status",
        208 => "Already Reported",
        226 => "IM Used",
        300 => "Multiple Choices",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        305 => "Use Proxy",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        407 => "Proxy Authentication Required",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Request Entity Too Large",
        414 => "Request URI Too Long",
        415 => "Unsupported Media Type",
        416 => "Requested Range Not Satisfiable",
        417 => "Expectation Failed",
        418 => "I'm a teapot",
        421 => "Misdirected Request",
        422 => "Unprocessable Entity",
        423 => "Locked",
        424 => "Failed Dependency",
        425 => "Too Early",
        426 => "Upgrade Required",
        428 => "Precondition Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        451 => "Unavailable For Legal Reasons",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        506 => "Variant Also Negotiates",
        507 => "Insufficient Storage",
        508 => "Loop Detected",
        510 => "Not Extended",
        511 => "Network Authentication Required",
        _ => "",
    }
}

#[allow(clippy::collapsible_if)]
pub fn serve_content(w: &mut ResponseWriter, r: &Request, _name: &str, data: &[u8]) {
    let n = data.len() as u64;
    w.header_mut()
        .insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    let mut start = 0u64;
    let mut end = n.saturating_sub(1);
    let mut status = 200u16;
    if let Some(range) = r.header.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        if let Some(spec) = range.strip_prefix("bytes=") {
            if !spec.contains(',') {
                let ok = if let Some((a, b)) = spec.split_once('-') {
                    if a.is_empty() {
                        b.parse::<u64>()
                            .ok()
                            .filter(|&suffix| suffix > 0)
                            .map(|suffix| {
                                start = n.saturating_sub(suffix);
                                end = n.saturating_sub(1);
                            })
                            .is_some()
                    } else if let Ok(s) = a.parse::<u64>() {
                        start = s;
                        end = if b.is_empty() {
                            n.saturating_sub(1)
                        } else {
                            b.parse::<u64>().unwrap_or(n)
                        };
                        start < n && start <= end && end < n
                    } else {
                        false
                    }
                } else {
                    false
                };
                if ok {
                    status = 206;
                    w.header_mut().insert(
                        header::CONTENT_RANGE,
                        HeaderValue::from_str(&format!("bytes {}-{}/{}", start, end, n)).unwrap(),
                    );
                } else {
                    w.header_mut().insert(
                        header::CONTENT_RANGE,
                        HeaderValue::from_str(&format!("bytes */{}", n)).unwrap(),
                    );
                    w.write_header(416);
                    return;
                }
            } else {
                w.header_mut().insert(
                    header::CONTENT_RANGE,
                    HeaderValue::from_str(&format!("bytes */{}", n)).unwrap(),
                );
                w.write_header(416);
                return;
            }
        }
    }
    let len = if n == 0 { 0 } else { end - start + 1 };
    w.header_mut().insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&len.to_string()).unwrap(),
    );
    w.write_header(status);
    if r.method != "HEAD" && len > 0 {
        let _ = w.write(&data[start as usize..=end as usize]);
    }
}

pub fn mime_type_by_extension(ext: &str) -> String {
    let e = ext.to_ascii_lowercase();
    let exact = match e.as_str() {
        ".avif" => "image/avif",
        ".css" => "text/css; charset=utf-8",
        ".gif" => "image/gif",
        ".htm" | ".html" => "text/html; charset=utf-8",
        ".jpeg" | ".jpg" => "image/jpeg",
        ".js" | ".mjs" => "text/javascript; charset=utf-8",
        ".json" => "application/json",
        ".pdf" => "application/pdf",
        ".png" => "image/png",
        ".svg" => "image/svg+xml",
        ".wasm" => "application/wasm",
        ".webp" => "image/webp",
        ".xml" => "text/xml; charset=utf-8",
        _ => "",
    };
    if !exact.is_empty() {
        return exact.to_string();
    }
    let guessed = mime_guess::from_ext(e.trim_start_matches('.'))
        .first_raw()
        .unwrap_or("");
    if guessed.is_empty() {
        return String::new();
    }
    if guessed.starts_with("text/") && !guessed.contains("charset=") {
        format!("{}; charset=utf-8", guessed)
    } else {
        guessed.to_string()
    }
}

struct CancelOnDropStream {
    rx: mpsc::UnboundedReceiver<Bytes>,
    ctx: CancellationToken,
}
impl Stream for CancelOnDropStream {
    type Item = Result<Frame<Bytes>, Infallible>;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Option<Self::Item>> {
        Pin::new(&mut self.rx)
            .poll_recv(cx)
            .map(|v| v.map(|b| Ok(Frame::data(b))))
    }
}
impl Drop for CancelOnDropStream {
    fn drop(&mut self) {
        self.ctx.cancel();
    }
}

fn boxed_body(head: Head) -> BoxBody<Bytes, Infallible> {
    let stream = CancelOnDropStream {
        rx: head.rx,
        ctx: head.ctx,
    };
    BodyExt::boxed(StreamBody::new(stream))
}

/// How long a request body may stand still on a bounded listener: the wait
/// for its first byte and between two reads. The same 5 s the headers get.
const BODY_STALL: Duration = Duration::from_secs(5);

/// The slowest average a bounded listener accepts for a body once
/// [`BODY_STALL`] has passed: 64 KiB/s, about 0.5 Mbit/s. A stall limit alone
/// would let one byte every few seconds hold a connection for ever, and one
/// short total would cut off a guest's upload on a slow link. At this rate a
/// body that sends nothing ends after 5 s and a full 7 MiB has 117 s, where
/// the console's flat 30 s would need four times the speed.
const BODY_MIN_BYTES_PER_SEC: u64 = 64 * 1024;

/// When a bounded listener gives up on a body that has brought `received`
/// bytes since `started`, the last of them at `last_read`.
fn body_deadline(started: Instant, last_read: Instant, received: usize) -> Instant {
    let earned = Duration::from_millis(received as u64 * 1000 / BODY_MIN_BYTES_PER_SEC);
    (last_read + BODY_STALL).min(started + BODY_STALL + earned)
}

/// Reads a body on a bounded listener. `Err` means it came too slowly and the
/// connection is to be closed; a body that is too large or breaks off is
/// empty, as on the console's listener.
async fn read_bounded_body(
    mut body: http_body_util::Limited<Incoming>,
) -> Result<Vec<u8>, io::Error> {
    let started = Instant::now();
    let mut last_read = started;
    let mut bytes = Vec::new();
    loop {
        let deadline = body_deadline(started, last_read, bytes.len());
        match tokio::time::timeout_at(deadline.into(), body.frame()).await {
            Err(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the request body came too slowly",
                ));
            }
            Ok(None) => return Ok(bytes),
            Ok(Some(Err(_))) => return Ok(Vec::new()),
            Ok(Some(Ok(frame))) => {
                if let Some(data) = frame.data_ref() {
                    bytes.extend_from_slice(data);
                }
                last_read = Instant::now();
            }
        }
    }
}

/// An `Err` closes the connection without an answer.
async fn handle_request(
    req: hyper::Request<Incoming>,
    remote_addr: SocketAddr,
    root_ctx: CancellationToken,
    handler: HandlerFn,
    via_front: bool,
    max_body: usize,
) -> Result<Response<BoxBody<Bytes, Infallible>>, io::Error> {
    let req_ctx = root_ctx.child();
    let (parts, body) = req.into_parts();
    let body = http_body_util::Limited::new(body, max_body);
    let body_bytes = if max_body != usize::MAX {
        read_bounded_body(body).await?
    } else {
        match tokio::time::timeout(Duration::from_secs(30), body.collect()).await {
            Ok(Ok(collected)) => collected.to_bytes().to_vec(),
            _ => Vec::new(),
        }
    };
    let target = parts.uri.to_string();
    let force_query = target.ends_with('?');
    let url = Url::parse(&format!(
        "http://hub{}",
        if target.starts_with('/') {
            target
        } else {
            format!("/{}", target)
        }
    ))
    .unwrap_or_else(|_| Url::parse("http://hub/").unwrap());
    let path = percent_decode_path(url.path());
    let request = Request {
        method: parts.method.as_str().to_string(),
        path,
        url,
        header: parts.headers,
        body: body_bytes,
        remote_addr,
        ctx: req_ctx.clone(),
        force_query,
        via_front,
    };
    let (head_tx, head_rx) = oneshot::channel();
    let mut writer = ResponseWriter::new(req_ctx.clone(), head_tx);
    let h = handler.clone();
    tokio::task::spawn_blocking(move || {
        (h)(&mut writer, &request);
        writer.finish();
    });
    let head = match head_rx.await {
        Ok(h) => h,
        Err(_) => Head {
            status: 500,
            headers: HeaderMap::new(),
            rx: mpsc::unbounded_channel().1,
            ctx: req_ctx,
        },
    };
    let mut builder = Response::builder()
        .status(StatusCode::from_u16(head.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR));
    for (k, v) in head.headers.iter() {
        builder = builder.header(k, v);
    }

    fn percent_decode_path(path: &str) -> String {
        let bytes = path.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%'
                && i + 2 < bytes.len()
                && let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
            {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
            out.push(bytes[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).to_string()
    }

    fn hex(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    }
    Ok(builder.body(boxed_body(head)).unwrap())
}

pub fn serve(ctx: &CancellationToken, listener: TcpListener, handler: HandlerFn) -> Result<()> {
    serve_on(ctx, listener, handler, false)
}

/// Serves like [`serve`], marking every request [`Request::via_front`] when
/// `via_front` is set: the listener the hosted front's relay reaches.
pub fn serve_on(
    ctx: &CancellationToken,
    listener: TcpListener,
    handler: HandlerFn,
    via_front: bool,
) -> Result<()> {
    serve_bounded(ctx, listener, handler, via_front, usize::MAX)
}

/// Serves like [`serve_on`]. With a `max_body` other than `usize::MAX` it is
/// a listener strangers can reach: at most 32 connections are open at once,
/// and one whose request body stalls or crawls is closed ([`body_deadline`]).
pub(crate) fn serve_bounded(
    ctx: &CancellationToken,
    listener: TcpListener,
    handler: HandlerFn,
    via_front: bool,
    max_body: usize,
) -> Result<()> {
    let addr = listener.local_addr()?;
    if addr.ip().to_string() != "127.0.0.1" {
        return Err(anyhow!(
            "hub refuses non-loopback listeners; use --host 127.0.0.1 (remote serving is not supported)"
        ));
    }
    listener.set_nonblocking(true)?;
    let root = ctx.clone();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    rt.block_on(async move {
        let listener = tokio::net::TcpListener::from_std(listener)?;
        let mut tasks = tokio::task::JoinSet::new();
        loop {
            if root.is_cancelled() { break; }
            tokio::select! {
                accepted = listener.accept() => {
                    let Ok((stream, remote)) = accepted else { continue; };
                    if max_body != usize::MAX && tasks.len() >= 32 { continue; }
                    let h = handler.clone();
                    let c = root.clone();
                    tasks.spawn(async move {
                        let service = service_fn(move |req| handle_request(req, remote, c.clone(), h.clone(), via_front, max_body));
                        let mut builder = http1::Builder::new();
                        builder.timer(TokioTimer::new()).header_read_timeout(Duration::from_secs(5)).keep_alive(true).max_buf_size(1 << 20);
                        let _ = builder.serve_connection(TokioIo::new(stream), service).await;
                    });
                }
                // Reap closed connections as they finish; otherwise the set
                // keeps every finished task until shutdown.
                Some(_) = tasks.join_next(), if !tasks.is_empty() => {}
                _ = tokio::time::sleep(Duration::from_millis(50)) => {}
            }
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while !tasks.is_empty() && Instant::now() < deadline {
            tokio::select! { _ = tasks.join_next() => {}, _ = tokio::time::sleep(Duration::from_millis(10)) => {} }
        }
        Ok::<(), anyhow::Error>(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    fn start(handler: HandlerFn) -> (String, CancellationToken, thread::JoinHandle<Result<()>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let ctx = CancellationToken::new();
        let server_ctx = ctx.clone();
        let join = thread::spawn(move || serve(&server_ctx, listener, handler));
        (url, ctx, join)
    }

    const GUEST_MAX_BODY: usize = 7 * 1024 * 1024;

    fn start_bounded(
        handler: HandlerFn,
    ) -> (String, CancellationToken, thread::JoinHandle<Result<()>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let ctx = CancellationToken::new();
        let server_ctx = ctx.clone();
        let join = thread::spawn(move || {
            serve_bounded(&server_ctx, listener, handler, false, GUEST_MAX_BODY)
        });
        (addr, ctx, join)
    }

    /// A connection that has sent a POST's headers and none of its body.
    fn post_headers(addr: &str, length: usize) -> TcpStream {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        stream
            .write_all(
                format!(
                    "POST /echo HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
                )
                .as_bytes(),
            )
            .unwrap();
        stream
    }

    fn client() -> reqwest::blocking::Client {
        reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap()
    }

    #[test]
    fn json_get_post_head_range_redirect() {
        let _serial = crate::test_helpers::serial();
        let handler: HandlerFn = Arc::new(|w, r| match r.path() {
            "/json" => {
                w.header_mut().insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("application/json"),
                );
                let _ = w.write(br#"{"ok":true}"#);
            }
            "/echo" => {
                let _ = w.write(&r.body);
            }
            "/head" => serve_content(w, r, "x.txt", b"abcdef"),
            "/range" => serve_content(w, r, "x.txt", b"abcdef"),
            "/redirect" => http_redirect(w, r, "/json", 302),
            _ => http_error(w, "missing", 404),
        });
        let (url, ctx, join) = start(handler);
        let c = client();
        let resp = c.get(format!("{url}/json")).send().unwrap();
        assert_eq!(resp.status(), 200);
        assert_eq!(resp.text().unwrap(), r#"{"ok":true}"#);
        assert_eq!(
            c.post(format!("{url}/echo"))
                .body("hello")
                .send()
                .unwrap()
                .text()
                .unwrap(),
            "hello"
        );
        let resp = c.head(format!("{url}/head")).send().unwrap();
        assert_eq!(resp.status(), 200);
        assert_eq!(resp.headers().get("content-length").unwrap(), "6");
        let resp = c
            .get(format!("{url}/range"))
            .header("Range", "bytes=1-3")
            .send()
            .unwrap();
        assert_eq!(resp.status(), 206);
        assert_eq!(resp.headers().get("content-range").unwrap(), "bytes 1-3/6");
        assert_eq!(resp.text().unwrap(), "bcd");
        let resp = c.get(format!("{url}/redirect")).send().unwrap();
        assert_eq!(resp.status(), 302);
        assert_eq!(resp.headers().get("location").unwrap(), "/json");
        ctx.cancel();
        join.join().unwrap().unwrap();
    }

    #[test]
    fn body_deadline_ends_a_stall_or_a_crawl_and_lets_a_slow_upload_through() {
        let start = Instant::now();
        let at = |secs: u64| start + Duration::from_secs(secs);
        assert_eq!(body_deadline(start, start, 0), at(5));
        // One byte a second never stands still, and still ends at 5 s.
        assert_eq!(body_deadline(start, at(4), 4), at(5));
        // Bytes sent early do not pay for standing still later.
        assert_eq!(body_deadline(start, at(1), GUEST_MAX_BODY - 1), at(6));
        // The largest body at the slowest rate is never overdue on its way.
        let rate = BODY_MIN_BYTES_PER_SEC as usize;
        let secs = (GUEST_MAX_BODY / rate) as u64;
        assert_eq!(secs, 112);
        for s in 1..=secs {
            assert!(body_deadline(start, at(s - 1), (s as usize - 1) * rate) > at(s));
        }
    }

    #[test]
    fn bounded_listener_closes_withheld_bodies_and_serves_the_next_guest() {
        let _serial = crate::test_helpers::serial();
        let handled = Arc::new(AtomicBool::new(false));
        let seen = handled.clone();
        let (addr, ctx, join) = start_bounded(Arc::new(move |w, r| {
            if r.method == "POST" {
                seen.store(true, Ordering::SeqCst);
            }
            let _ = w.write(b"hello");
        }));
        let (console_url, console_ctx, console_join) = start(Arc::new(|w, r| {
            let _ = w.write(&r.body);
        }));
        let console_addr = console_url.trim_start_matches("http://");
        let mut console = post_headers(console_addr, 5);

        // Every connection the listener takes, held by a body that never comes.
        let started = Instant::now();
        let mut held: Vec<TcpStream> = (0..32).map(|_| post_headers(&addr, 100)).collect();
        // One of them drips, so it never stands still for long.
        let mut drip = held[31].try_clone().unwrap();
        let dripping = thread::spawn(move || {
            while started.elapsed() < Duration::from_secs(20) && drip.write_all(b"x").is_ok() {
                thread::sleep(Duration::from_millis(500));
            }
        });
        for stream in &mut held {
            let mut got = Vec::new();
            // A reset is a close too; a read that times out is not.
            if let Err(e) = stream.read_to_end(&mut got) {
                assert_eq!(e.kind(), std::io::ErrorKind::ConnectionReset, "{e}");
            }
            assert!(got.is_empty(), "{}", String::from_utf8_lossy(&got));
        }
        let closed = started.elapsed();
        assert!(closed >= Duration::from_secs(4), "{closed:?}");
        assert!(closed < Duration::from_secs(15), "{closed:?}");
        assert!(
            !handled.load(Ordering::SeqCst),
            "a handler saw an empty body"
        );
        dripping.join().unwrap();

        // The places are free again. The listener may need a moment to count them.
        let guest = client();
        let answer = loop {
            match guest.get(format!("http://{addr}/")).send() {
                Ok(resp) => break resp.text().unwrap(),
                Err(e) => assert!(started.elapsed() < Duration::from_secs(20), "{e}"),
            }
            thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(answer, "hello");
        drop(guest); // its idle connection would hold up the shutdown

        // The console's listener waited past that deadline for its body.
        console.write_all(b"hello").unwrap();
        let mut got = String::new();
        console.read_to_string(&mut got).unwrap();
        assert!(got.starts_with("HTTP/1.1 200 OK"), "{got}");
        assert!(got.contains("hello"), "{got}");
        for ctx in [ctx, console_ctx] {
            ctx.cancel();
        }
        join.join().unwrap().unwrap();
        console_join.join().unwrap().unwrap();
    }

    #[test]
    fn bounded_listener_takes_a_body_that_arrives_in_pieces() {
        let _serial = crate::test_helpers::serial();
        let (addr, ctx, join) = start_bounded(Arc::new(|w, r| {
            let whole = r.body.iter().all(|b| *b == b'x');
            let _ = w.write(format!("{} {whole}", r.body.len()).as_bytes());
        }));
        let piece = vec![b'x'; 128 * 1024];
        let started = Instant::now();
        let mut stream = post_headers(&addr, 7 * piece.len());
        for _ in 0..7 {
            thread::sleep(Duration::from_secs(1));
            stream.write_all(&piece).unwrap();
        }
        assert!(started.elapsed() > BODY_STALL);
        let mut got = String::new();
        stream.read_to_string(&mut got).unwrap();
        assert!(got.starts_with("HTTP/1.1 200 OK"), "{got}");
        assert!(got.contains("917504 true"), "{got}");
        ctx.cancel();
        join.join().unwrap().unwrap();
    }

    #[test]
    fn header_opt_is_none_for_a_missing_or_empty_header() {
        let handler: HandlerFn = Arc::new(|w, r| {
            let said = match r.header_opt("X-Probe") {
                Some(v) => format!("some:{v}"),
                None => "none".to_string(),
            };
            let _ = w.write(format!("{said}|{}", r.header("X-Probe")).as_bytes());
        });
        let (url, ctx, join) = start(handler);
        let c = client();
        let ask = |value: Option<&str>| {
            let mut req = c.get(format!("{url}/"));
            if let Some(v) = value {
                req = req.header("X-Probe", v);
            }
            req.send().unwrap().text().unwrap()
        };
        assert_eq!(ask(None), "none|");
        assert_eq!(ask(Some("")), "none|");
        assert_eq!(ask(Some("n1")), "some:n1|n1");
        ctx.cancel();
        join.join().unwrap().unwrap();
    }

    #[test]
    fn sse_flush_and_disconnect_cancels_context() {
        let _serial = crate::test_helpers::serial();
        let seen_cancel = Arc::new(AtomicBool::new(false));
        let seen = seen_cancel.clone();
        let handler: HandlerFn = Arc::new(move |w, r| {
            w.header_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/event-stream"),
            );
            let _ = w.write(b"data: one\n\n");
            let _ = w.flush();
            std::thread::sleep(Duration::from_millis(100));
            let _ = w.write(b"data: two\n\n");
            let _ = w.flush();
            for _ in 0..50 {
                if r.ctx.is_cancelled() {
                    seen.store(true, Ordering::SeqCst);
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let (url, ctx, join) = start(handler);
        let resp = client().get(format!("{url}/sse")).send().unwrap();
        let mut reader = BufReader::new(resp);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert_eq!(line, "data: one\n");
        drop(reader);
        std::thread::sleep(Duration::from_millis(500));
        assert!(seen_cancel.load(Ordering::SeqCst));
        ctx.cancel();
        join.join().unwrap().unwrap();
    }

    #[test]
    fn sse_flush_sends_first_chunk_before_second_write() {
        let _serial = crate::test_helpers::serial();
        let second_written = Arc::new(AtomicBool::new(false));
        let (first_seen_tx, first_seen_rx) = std::sync::mpsc::sync_channel::<()>(1);
        let first_seen = Arc::new(Mutex::new(Some(first_seen_rx)));
        let flag = second_written.clone();
        let wait_for_first = first_seen.clone();
        let handler: HandlerFn = Arc::new(move |w, _r| {
            w.header_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/event-stream"),
            );
            let _ = w.write(b"data: 1\n\n");
            let _ = w.flush();
            let rx = wait_for_first.lock().expect("first seen lock").take();
            if let Some(rx) = rx {
                let _ = rx.recv_timeout(Duration::from_secs(30));
            }
            flag.store(true, Ordering::SeqCst);
            let _ = w.write(b"data: 2\n\n");
            let _ = w.flush();
        });
        let (url, ctx, join) = start(handler);
        let addr = url.trim_start_matches("http://");
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        stream
            .write_all(
                format!("GET /sse HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            )
            .unwrap();

        let mut buf = [0u8; 1024];
        let mut got = Vec::new();
        // Generous bound: under a loaded scheduler (full-suite pre-commit runs) the
        // handler thread may take well over a second to be scheduled; the test only
        // needs the first chunk to arrive before the second write, not quickly.
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline && !String::from_utf8_lossy(&got).contains("data: 1\n\n") {
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => got.extend_from_slice(&buf[..n]),
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut =>
                {
                    continue;
                }
                Err(e) => panic!("socket read: {e}"),
            }
        }
        // Sample the flag before releasing the handler: once the signal is
        // sent the handler thread may write the second chunk at any moment,
        // and reading the flag afterwards would race with it.
        let second_written_before_release = second_written.load(Ordering::SeqCst);
        first_seen_tx.send(()).unwrap();
        let text = String::from_utf8_lossy(&got);
        assert!(text.starts_with("HTTP/1.1 200 OK"), "{text}");
        assert!(text.contains("data: 1\n\n"), "{text}");
        assert!(
            !second_written_before_release,
            "first chunk was not observed before the second write"
        );

        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline && !String::from_utf8_lossy(&got).contains("data: 2\n\n") {
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => got.extend_from_slice(&buf[..n]),
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut =>
                {
                    continue;
                }
                Err(e) => panic!("socket read: {e}"),
            }
        }
        let text = String::from_utf8_lossy(&got);
        assert!(text.contains("data: 2\n\n"), "{text}");
        ctx.cancel();
        join.join().unwrap().unwrap();
    }

    #[test]
    fn serve_refuses_non_loopback_listener() {
        let _serial = crate::test_helpers::serial();
        let listener = TcpListener::bind("0.0.0.0:0").unwrap();
        let ctx = CancellationToken::new();
        let handler: HandlerFn = Arc::new(|_, _| {});
        let err = serve(&ctx, listener, handler).unwrap_err();
        assert_eq!(
            err.to_string(),
            "hub refuses non-loopback listeners; use --host 127.0.0.1 (remote serving is not supported)"
        );
        ctx.cancel();
    }
}
