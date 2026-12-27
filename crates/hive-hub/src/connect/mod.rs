//! Connect has its own listener: the guest server has no dispatch path to
//! the console, even for a request from localhost. Rooms never mount a folder.
mod agent;
mod membership;
mod rooms;
#[cfg(test)]
mod tests;
mod tunnel;

use crate::{
    folders::loopback_host,
    httpx::{self, Request, ResponseWriter},
    server::{Handler, new_handler, write_json},
};
use anyhow::{Context, Result, ensure};
use hive_bus::CancellationToken;
use hyper::header::HeaderValue;
use serde_json::{Value, json};
use std::{
    net::TcpListener,
    sync::{Arc, Mutex},
};

#[derive(Default)]
pub(crate) struct Bridge(Mutex<Option<Connection>>);
struct Connection {
    origin: String,
    port: u16,
    stop: CancellationToken,
    tunnel: Option<tunnel::Tunnel>,
}
impl Drop for Connection {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl Bridge {
    fn state(&self, handler: &Handler, body: &Value) -> Result<Value> {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if guard
            .as_mut()
            .is_some_and(|c| c.stop.is_cancelled() || c.tunnel.as_mut().is_some_and(|t| !t.alive()))
        {
            *guard = None;
        }
        match body["op"].as_str() {
            Some("stop") => *guard = None,
            Some("start") => {
                ensure!(guard.is_none(), "Disconnect first.");
                let store = handler.store.clone().context("Hive isn’t ready.")?;
                let listener = TcpListener::bind("127.0.0.1:0")
                    .context("Couldn’t start the guest listener.")?;
                let port = listener.local_addr()?.port();
                let (origin, tunnel) = match body["method"].as_str() {
                    Some("quick") => {
                        let (t, o) = tunnel::start(port)?;
                        (o, Some(t))
                    }
                    Some("local") => (format!("http://127.0.0.1:{port}"), None),
                    Some("proxy") => {
                        let address = body["origin"]
                            .as_str()
                            .unwrap_or("")
                            .trim()
                            .trim_end_matches('/');
                        let url =
                            url::Url::parse(address).context("Enter a dedicated HTTPS address.")?;
                        ensure!(
                            url.scheme() == "https"
                                && url.domain().is_some()
                                && url.origin().ascii_serialization() == address,
                            "Use only the HTTPS origin, e.g. https://rooms.example.org"
                        );
                        (address.to_string(), None)
                    }
                    _ => anyhow::bail!("Choose how to connect."),
                };
                let stop = CancellationToken::new();
                let ctx = stop.clone();
                let base = origin.clone();
                let guest = new_handler(Some(store), None);
                std::thread::Builder::new()
                    .name("connect-guest".into())
                    .spawn(move || {
                        let gate = ctx.clone();
                        let service: httpx::HandlerFn =
                            Arc::new(move |w: &mut ResponseWriter, r: &Request| {
                                if gate.is_cancelled() {
                                    w.write_header(403);
                                    return;
                                }
                                // No forwarding, host overrides, owner headers or generic router.
                                serve(&guest, w, r, Some(&base));
                            });
                        let _ =
                            httpx::serve_bounded(&ctx, listener, service, false, 7 * 1024 * 1024);
                        ctx.cancel();
                    })?;
                *guard = Some(Connection {
                    origin,
                    port,
                    stop,
                    tunnel,
                });
            }
            _ => {}
        }
        Ok(guard
            .as_ref()
            .map(|c| json!({"origin":c.origin,"port":c.port}))
            .unwrap_or_else(|| json!({"origin":""})))
    }
}

pub(crate) fn local(handler: &Handler, w: &mut ResponseWriter, r: &Request) {
    if r.via_front || !loopback_host(r) {
        w.write_header(403);
        return;
    }
    serve(handler, w, r, None);
}

fn serve(handler: &Handler, w: &mut ResponseWriter, r: &Request, guest: Option<&str>) {
    for (key, value) in [
        ("cache-control", "no-store"),
        ("referrer-policy", "no-referrer"),
        ("x-content-type-options", "nosniff"),
        (
            "content-security-policy",
            "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; font-src 'self'; img-src 'self' data:; base-uri 'none'; frame-ancestors 'none'; form-action 'none'",
        ),
    ] {
        w.header_mut().insert(key, HeaderValue::from_static(value));
    }
    if r.method == "GET" {
        let font;
        let (mime, bytes): (&str, &[u8]) = match r.path() {
            "/connect/" => ("text/html; charset=utf-8", include_bytes!("room.html")),
            "/connect/room.css" => ("text/css", include_bytes!("room.css")),
            "/connect/main.js" => ("text/javascript", include_bytes!("main.js")),
            "/connect/room.js" => ("text/javascript", include_bytes!("room.js")),
            "/connect/geist.woff2" => {
                let Ok(bytes) = handler.ui.read_file("fonts/geist-sans-variable.woff2") else {
                    w.write_header(404);
                    return;
                };
                font = bytes;
                ("font/woff2", &font)
            }
            _ => {
                w.write_header(404);
                return;
            }
        };
        w.header_mut()
            .insert("content-type", HeaderValue::from_static(mime));
        let _ = w.write(bytes);
        return;
    }
    let local_origin = format!("http://{}", r.host());
    if r.path() != "/connect/api"
        || r.method != "POST"
        || r.header("origin") != guest.unwrap_or(&local_origin)
        || r.header("x-hive-connect") != "1"
        || r.body.len() > 7 * 1024 * 1024
    {
        w.write_header(403);
        return;
    }
    let Ok(body) = serde_json::from_slice::<Value>(&r.body) else {
        w.write_header(400);
        return;
    };
    let result = (|| {
        if body["op"] == "where" {
            return Ok(json!({"guest":guest.is_some()}));
        }
        let origin = if let Some(base) = guest {
            base.to_owned()
        } else {
            let state = handler.connect.state(handler, &body)?;
            if matches!(body["op"].as_str(), Some("start" | "stop" | "state")) {
                return Ok(state);
            }
            state["origin"].as_str().unwrap_or("").to_owned()
        };
        rooms::request(
            handler,
            &body,
            guest.is_none(),
            &origin,
            &r.header("x-room-session"),
        )
    })();
    match result {
        Ok(response) => write_json(w, 200, response),
        Err(e) => {
            let msg = e.to_string();
            let expired = msg == rooms::EXPIRED;
            let error = if guest.is_none() || expired || e.is::<rooms::Notice>() {
                msg
            } else {
                "Not available. Check the link, permissions and room limits.".into()
            };
            write_json(w, if expired { 401 } else { 400 }, json!({"error":error}));
        }
    }
}
