//! The line to the browser: commands out, answers and events back, as
//! JSON messages that end in a NUL byte (Chromium's
//! `--remote-debugging-pipe`).
//!
//! One thread reads. It hands every event to the handler the connection
//! was started with and every answer to whoever waits for it, and it
//! never waits for anything itself: a handler that needs an answer asks
//! with [`Conn::send_with`] and is called back when it comes.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// What the browser sends by itself.
pub enum Event {
    /// A protocol event; `session` is empty for the browser's own.
    Message {
        method: String,
        params: Value,
        session: String,
    },
    /// The browser's end of the line closed: it has ended.
    Closed,
}

/// Why a call brought no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallError {
    /// The browser has ended.
    Closed,
    /// No answer within the time given; the method asked.
    Timeout(String),
    /// The caller's `stop` said to give up waiting.
    Stopped,
    /// The browser refused; its words.
    Failed(String),
}

impl CallError {
    pub fn words(&self) -> String {
        match self {
            CallError::Closed => "the browser has closed".to_string(),
            CallError::Timeout(method) => {
                format!("the browser did not answer in time ({method})")
            }
            CallError::Stopped => "the page stopped answering".to_string(),
            CallError::Failed(message) => message.clone(),
        }
    }
}

type Callback = Box<dyn FnOnce(Result<Value, CallError>) + Send>;

enum Waiter {
    Channel(mpsc::Sender<Result<Value, CallError>>),
    Callback(Callback),
}

struct Shared {
    writer: Mutex<Option<File>>,
    next: AtomicU64,
    pending: Mutex<HashMap<u64, Waiter>>,
    closed: AtomicBool,
}

impl Shared {
    fn fail_all(&self) {
        let waiting: Vec<Waiter> = {
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            pending.drain().map(|(_, w)| w).collect()
        };
        for w in waiting {
            match w {
                Waiter::Channel(tx) => {
                    let _ = tx.send(Err(CallError::Closed));
                }
                Waiter::Callback(cb) => cb(Err(CallError::Closed)),
            }
        }
    }
}

/// The connection. Cheap to clone; the line closes when the browser ends
/// or [`Conn::shutdown`] is called.
#[derive(Clone)]
pub struct Conn {
    shared: Arc<Shared>,
}

impl Conn {
    /// Takes the two pipe ends and starts the reading thread. `on_event`
    /// runs on that thread: it must not wait for an answer.
    pub fn start(
        commands: File,
        answers: File,
        on_event: impl Fn(&Conn, Event) + Send + 'static,
    ) -> std::io::Result<Conn> {
        let conn = Conn {
            shared: Arc::new(Shared {
                writer: Mutex::new(Some(commands)),
                next: AtomicU64::new(1),
                pending: Mutex::new(HashMap::new()),
                closed: AtomicBool::new(false),
            }),
        };
        let reader = conn.clone();
        std::thread::Builder::new()
            .name("hive-browser-read".to_string())
            .spawn(move || {
                let mut input = BufReader::with_capacity(1 << 16, answers);
                let mut message = Vec::new();
                loop {
                    message.clear();
                    match input.read_until(0, &mut message) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                    if message.last() == Some(&0) {
                        message.pop();
                    }
                    let Ok(value) = serde_json::from_slice::<Value>(&message) else {
                        continue;
                    };
                    reader.dispatch(value, &on_event);
                }
                reader.shared.closed.store(true, Ordering::SeqCst);
                reader
                    .shared
                    .writer
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take();
                reader.shared.fail_all();
                on_event(&reader, Event::Closed);
            })?;
        Ok(conn)
    }

    fn dispatch(&self, mut value: Value, on_event: &impl Fn(&Conn, Event)) {
        if let Some(id) = value.get("id").and_then(Value::as_u64) {
            let waiter = self
                .shared
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            let Some(waiter) = waiter else {
                return;
            };
            let answer = match value.get("error") {
                Some(error) => Err(CallError::Failed(
                    error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("the browser refused")
                        .to_string(),
                )),
                None => Ok(value
                    .get_mut("result")
                    .map(Value::take)
                    .unwrap_or(Value::Null)),
            };
            match waiter {
                Waiter::Channel(tx) => {
                    let _ = tx.send(answer);
                }
                Waiter::Callback(cb) => cb(answer),
            }
            return;
        }
        let Some(method) = value
            .get("method")
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            return;
        };
        let session = value
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let params = value
            .get_mut("params")
            .map(Value::take)
            .unwrap_or(Value::Null);
        on_event(
            self,
            Event::Message {
                method,
                params,
                session,
            },
        );
    }

    pub fn is_closed(&self) -> bool {
        self.shared.closed.load(Ordering::SeqCst)
    }

    fn write(&self, method: &str, params: Value, session: &str, waiter: Option<Waiter>) {
        let id = self.shared.next.fetch_add(1, Ordering::SeqCst);
        let mut message = json!({"id": id, "method": method, "params": params});
        if !session.is_empty() {
            message["sessionId"] = json!(session);
        }
        let mut bytes = serde_json::to_vec(&message).unwrap_or_default();
        bytes.push(0);
        if let Some(w) = waiter {
            self.shared
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, w);
        }
        let written = {
            let mut writer = self.shared.writer.lock().unwrap_or_else(|e| e.into_inner());
            match writer.as_mut() {
                Some(file) => file.write_all(&bytes).is_ok(),
                None => false,
            }
        };
        if !written {
            // Nobody will answer: whoever waits is told now.
            let waiter = self
                .shared
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            match waiter {
                Some(Waiter::Channel(tx)) => {
                    let _ = tx.send(Err(CallError::Closed));
                }
                Some(Waiter::Callback(cb)) => cb(Err(CallError::Closed)),
                None => {}
            }
        }
    }

    /// Sends a command whose answer nobody needs.
    pub fn send(&self, method: &str, params: Value, session: &str) {
        self.write(method, params, session, None);
    }

    /// Sends a command; `then` runs on the reading thread with the answer.
    pub fn send_with(
        &self,
        method: &str,
        params: Value,
        session: &str,
        then: impl FnOnce(Result<Value, CallError>) + Send + 'static,
    ) {
        self.write(
            method,
            params,
            session,
            Some(Waiter::Callback(Box::new(then))),
        );
    }

    /// Sends a command and waits up to `limit` for its answer.
    pub fn call(
        &self,
        method: &str,
        params: Value,
        session: &str,
        limit: Duration,
    ) -> Result<Value, CallError> {
        self.call_until(method, params, session, limit, &|| false)
    }

    /// [`Conn::call`] that also gives up when `stop` says so: a page
    /// that shows a dialog answers nothing until the dialog is gone.
    pub fn call_until(
        &self,
        method: &str,
        params: Value,
        session: &str,
        limit: Duration,
        stop: &dyn Fn() -> bool,
    ) -> Result<Value, CallError> {
        let (tx, rx) = mpsc::channel();
        self.write(method, params, session, Some(Waiter::Channel(tx)));
        let deadline = Instant::now() + limit;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left.min(Duration::from_millis(40))) {
                Ok(answer) => return answer,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(CallError::Closed),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if self.is_closed() {
                        return Err(CallError::Closed);
                    }
                    if stop() {
                        return Err(CallError::Stopped);
                    }
                    if left.is_zero() {
                        return Err(CallError::Timeout(method.to_string()));
                    }
                }
            }
        }
    }

    /// Closes this side of the line: the browser sees its commands end
    /// and exits.
    pub fn shutdown(&self) {
        self.shared
            .writer
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
    }
}
