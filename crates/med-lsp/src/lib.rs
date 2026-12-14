//! A minimal LSP client transport: spawn a language server and speak
//! JSON-RPC with it over stdio. No UI or executor dependencies; replies and
//! server messages come back through `futures` channels.

use anyhow::{Result, anyhow};
use futures::channel::{mpsc, oneshot};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub use lsp_types;

#[derive(Clone, Debug)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    /// What else the error says, in a shape of its own for each code.
    pub data: Option<Value>,
}

impl RpcError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (code {})", self.message, self.code)
    }
}

impl std::error::Error for RpcError {}

/// A message initiated by the server.
#[derive(Debug)]
pub enum Incoming {
    Notification {
        method: String,
        params: Value,
    },
    /// Must be answered with [`Client::respond`].
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    /// A line the server wrote to its stderr, where servers log.
    Stderr(String),
    /// The server closed its stdout; no more messages will arrive.
    Exited,
}

type Pending = Arc<Mutex<HashMap<i64, oneshot::Sender<Result<Value, RpcError>>>>>;

/// How long a server has to answer `shutdown`, and then to end after
/// `exit`, before it is killed.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(2);
const EXIT_WAIT: Duration = Duration::from_secs(1);

/// The longest line of a server's stderr that is kept whole.
const STDERR_LINE: usize = 4096;

pub struct Client {
    name: String,
    outgoing: Sender<Vec<u8>>,
    pending: Pending,
    next_id: AtomicI64,
    /// Taken when the client is dropped, by what stops the server.
    child: Mutex<Option<Child>>,
}

/// A request that is taken back if it is dropped before its answer came:
/// the server is told with `$/cancelRequest` that nothing waits for it.
struct Cancel {
    id: i64,
    pending: Pending,
    outgoing: Sender<Vec<u8>>,
}

impl Drop for Cancel {
    fn drop(&mut self) {
        // Answered, or the server is gone: the request is not there.
        let waiting = self
            .pending
            .lock()
            .is_ok_and(|mut pending| pending.remove(&self.id).is_some());
        if waiting {
            let _ = self.outgoing.send(encode(&json!({
                "jsonrpc": "2.0",
                "method": "$/cancelRequest",
                "params": { "id": self.id },
            })));
        }
    }
}

/// How many servers are being stopped: see [`wait_for_stops`].
static STOPPING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

/// Wait until every server whose client was dropped has ended, or `limit`
/// has passed: for a program about to end, whose servers would otherwise
/// be left half stopped. Whether they all ended.
pub fn wait_for_stops(limit: Duration) -> bool {
    let (count, changed) = &STOPPING;
    let Ok(count) = count.lock() else {
        return false;
    };
    changed
        .wait_timeout_while(count, limit, |count| *count > 0)
        .is_ok_and(|(_, timeout)| !timeout.timed_out())
}

/// Sleep until `done` says so, or `limit` has passed.
fn wait_until(limit: Duration, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + limit;
    while !done() && Instant::now() < end {
        thread::sleep(Duration::from_millis(5));
    }
}

/// End a server as the protocol says: `shutdown`, and once that is
/// answered `exit`. One that does not answer, or does not end, is killed.
fn stop(mut child: Child, outgoing: Sender<Vec<u8>>, pending: Pending, id: i64) {
    let ended = |child: &mut Child| !matches!(child.try_wait(), Ok(None));
    let (reply, mut answer) = oneshot::channel();
    if let Ok(mut pending) = pending.lock() {
        pending.insert(id, reply);
    }
    let _ = outgoing.send(encode(
        &json!({ "jsonrpc": "2.0", "id": id, "method": "shutdown" }),
    ));
    wait_until(SHUTDOWN_WAIT, || {
        !matches!(answer.try_recv(), Ok(None)) || ended(&mut child)
    });
    let _ = outgoing.send(encode(&json!({ "jsonrpc": "2.0", "method": "exit" })));
    // Its stdin closes once that is written: nothing more will be sent.
    drop(outgoing);
    wait_until(EXIT_WAIT, || ended(&mut child));
    let _ = child.kill();
    let _ = child.wait();
}

fn encode(message: &Value) -> Vec<u8> {
    let body = message.to_string();
    let mut out = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend_from_slice(body.as_bytes());
    out
}

/// Read one framed message. `Ok(None)` on a clean EOF.
fn read_message(reader: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut content_length: Option<usize> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            content_length = value.trim().parse().ok();
        }
    }
    let len = content_length
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing Content-Length"))?;
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

fn dispatch(message: Value, pending: &Pending, incoming: &mpsc::UnboundedSender<Incoming>) {
    let method = message.get("method").and_then(Value::as_str);
    let id = message.get("id").cloned();
    match (method, id) {
        (Some(method), Some(id)) => {
            let _ = incoming.unbounded_send(Incoming::Request {
                id,
                method: method.to_string(),
                params: message.get("params").cloned().unwrap_or(Value::Null),
            });
        }
        (Some(method), None) => {
            let _ = incoming.unbounded_send(Incoming::Notification {
                method: method.to_string(),
                params: message.get("params").cloned().unwrap_or(Value::Null),
            });
        }
        (None, Some(id)) => {
            let Some(id) = id.as_i64() else { return };
            let Some(reply) = pending.lock().unwrap().remove(&id) else {
                return;
            };
            let result = match message.get("error") {
                Some(error) => Err(RpcError {
                    code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
                    message: error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown error")
                        .to_string(),
                    data: error.get("data").cloned(),
                }),
                None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
            };
            let _ = reply.send(result);
        }
        (None, None) => {}
    }
}

impl Client {
    /// Start `program` in `cwd`. Server-initiated messages arrive on the
    /// returned receiver, ending with [`Incoming::Exited`].
    pub fn spawn(
        program: &str,
        args: &[String],
        cwd: &Path,
    ) -> io::Result<(Self, mpsc::UnboundedReceiver<Incoming>)> {
        let mut command = Command::new(program);
        command.args(args).current_dir(cwd);
        Self::spawn_command(program, command)
    }

    /// Start a server from a command made ready but for its stdio: one
    /// with an environment of its own, say. `name` names its threads.
    pub fn spawn_command(
        name: &str,
        mut command: Command,
    ) -> io::Result<(Self, mpsc::UnboundedReceiver<Incoming>)> {
        let program = name;
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");

        let (outgoing, outgoing_rx) = std::sync::mpsc::channel::<Vec<u8>>();
        let (incoming_tx, incoming_rx) = mpsc::unbounded();
        let pending: Pending = Arc::default();

        thread::Builder::new()
            .name(format!("lsp-write-{program}"))
            .spawn(move || {
                for bytes in outgoing_rx {
                    if stdin.write_all(&bytes).and_then(|_| stdin.flush()).is_err() {
                        break;
                    }
                }
            })?;

        // Servers log to stderr. It is read to its end, so that they never
        // block on a full pipe, and passed on line by line.
        let stderr_tx = incoming_tx.clone();
        thread::Builder::new()
            .name(format!("lsp-stderr-{program}"))
            .spawn(move || {
                let mut reader = BufReader::new(stderr);
                let mut line = Vec::new();
                loop {
                    line.clear();
                    // No more of a line without an end than is kept of it.
                    let mut limited = (&mut reader).take(STDERR_LINE as u64);
                    match limited.read_until(b'\n', &mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                    let text = String::from_utf8_lossy(&line);
                    let text = text.trim_end_matches(['\n', '\r']);
                    if !text.is_empty() {
                        let _ = stderr_tx.unbounded_send(Incoming::Stderr(text.to_string()));
                    }
                }
            })?;

        let reader_pending = pending.clone();
        thread::Builder::new()
            .name(format!("lsp-read-{program}"))
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                while let Ok(Some(message)) = read_message(&mut reader) {
                    dispatch(message, &reader_pending, &incoming_tx);
                }
                // Fail every in-flight request.
                reader_pending.lock().unwrap().clear();
                let _ = incoming_tx.unbounded_send(Incoming::Exited);
            })?;

        Ok((
            Self {
                name: program.to_string(),
                outgoing,
                pending,
                next_id: AtomicI64::new(1),
                child: Mutex::new(Some(child)),
            },
            incoming_rx,
        ))
    }

    fn send(&self, message: Value) {
        let _ = self.outgoing.send(encode(&message));
    }

    /// Send a request, and say what it is known by.
    fn ask(
        &self,
        method: &str,
        params: Value,
    ) -> (i64, oneshot::Receiver<Result<Value, RpcError>>) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        (id, rx)
    }

    /// Send a request. The server goes on with it even when what is
    /// returned is dropped.
    pub fn request_raw(
        &self,
        method: &str,
        params: Value,
    ) -> oneshot::Receiver<Result<Value, RpcError>> {
        self.ask(method, params).1
    }

    /// Send a typed request; the future resolves with the server's reply.
    /// Dropped before that, it takes the request back: the server is told
    /// that nothing waits for the answer (`$/cancelRequest`).
    pub fn request<R>(&self, params: R::Params) -> impl Future<Output = Result<R::Result>> + use<R>
    where
        R: lsp_types::request::Request,
    {
        let asked = serde_json::to_value(params).map(|params| self.ask(R::METHOD, params));
        let cancel = asked.as_ref().ok().map(|(id, _)| Cancel {
            id: *id,
            pending: self.pending.clone(),
            outgoing: self.outgoing.clone(),
        });
        async move {
            let _cancel = cancel;
            let (_, reply) = asked?;
            let value = reply
                .await
                .map_err(|_| anyhow!("language server exited"))??;
            Ok(serde_json::from_value(value)?)
        }
    }

    /// Send a typed request that is never taken back: one the server is
    /// to go through with whether or not its answer is waited for, as
    /// `initialize`, or a command it was asked to run.
    pub fn request_kept<R>(
        &self,
        params: R::Params,
    ) -> impl Future<Output = Result<R::Result>> + use<R>
    where
        R: lsp_types::request::Request,
    {
        let reply = serde_json::to_value(params).map(|params| self.request_raw(R::METHOD, params));
        async move {
            let value = reply?
                .await
                .map_err(|_| anyhow!("language server exited"))??;
            Ok(serde_json::from_value(value)?)
        }
    }

    pub fn notify<N>(&self, params: N::Params)
    where
        N: lsp_types::notification::Notification,
    {
        if let Ok(params) = serde_json::to_value(params) {
            self.send(json!({ "jsonrpc": "2.0", "method": N::METHOD, "params": params }));
        }
    }

    /// Answer a server-initiated request.
    pub fn respond(&self, id: Value, result: Result<Value, RpcError>) {
        let message = match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(error) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": error.code, "message": error.message },
            }),
        };
        self.send(message);
    }
}

/// Dropping the client stops the server, in the background: see [`stop`]
/// and [`wait_for_stops`].
impl Drop for Client {
    fn drop(&mut self) {
        let Some(child) = self.child.get_mut().ok().and_then(Option::take) else {
            return;
        };
        let (outgoing, pending) = (self.outgoing.clone(), self.pending.clone());
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        // Handed to the thread only once it runs, so that a thread that
        // cannot be started leaves the server here to be killed.
        let child = Arc::new(Mutex::new(Some(child)));
        let theirs = child.clone();
        let (count, changed) = &STOPPING;
        *count.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        let done = move || {
            *count.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
            changed.notify_all();
        };
        let started = thread::Builder::new()
            .name(format!("lsp-stop-{}", self.name))
            .spawn(move || {
                if let Some(child) = theirs.lock().ok().and_then(|mut child| child.take()) {
                    stop(child, outgoing, pending, id);
                }
                done();
            });
        if started.is_err() {
            if let Some(mut child) = child.lock().ok().and_then(|mut child| child.take()) {
                let _ = child.kill();
                let _ = child.wait();
            }
            done();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;
    use futures::executor::block_on;

    #[test]
    fn framing_roundtrip() {
        let a = json!({ "jsonrpc": "2.0", "method": "x", "params": { "s": "好" } });
        let b = json!({ "jsonrpc": "2.0", "id": 1, "result": null });
        let mut bytes = encode(&a);
        bytes.extend(encode(&b));
        let mut reader = BufReader::new(bytes.as_slice());
        assert_eq!(read_message(&mut reader).unwrap(), Some(a));
        assert_eq!(read_message(&mut reader).unwrap(), Some(b));
        assert_eq!(read_message(&mut reader).unwrap(), None);
    }

    /// `cat` echoes our own frames back, which is enough to exercise the
    /// whole pipeline: a request we send comes back as a server request.
    #[test]
    fn talks_to_a_process() {
        let (client, mut incoming) = Client::spawn("cat", &[], Path::new("/")).unwrap();
        client.notify::<lsp_types::notification::Exit>(());
        match block_on(incoming.next()).unwrap() {
            Incoming::Notification { method, .. } => assert_eq!(method, "exit"),
            other => panic!("unexpected {other:?}"),
        }
        let _reply = client.request_raw("ping", json!({ "n": 1 }));
        match block_on(incoming.next()).unwrap() {
            Incoming::Request { id, method, params } => {
                assert_eq!(method, "ping");
                assert_eq!(params, json!({ "n": 1 }));
                assert_eq!(id, json!(1));
            }
            other => panic!("unexpected {other:?}"),
        }
        drop(client);
        // What stops it: `shutdown`, which `cat` never answers, and then
        // `exit`, after which its stdin is closed.
        match block_on(incoming.next()).unwrap() {
            Incoming::Request { method, .. } => assert_eq!(method, "shutdown"),
            other => panic!("unexpected {other:?}"),
        }
        match block_on(incoming.next()).unwrap() {
            Incoming::Notification { method, .. } => assert_eq!(method, "exit"),
            other => panic!("unexpected {other:?}"),
        }
        assert!(matches!(block_on(incoming.next()), Some(Incoming::Exited)));
        assert!(wait_for_stops(Duration::from_secs(5)));
    }

    /// A request dropped before its answer is taken back; one that was
    /// answered, or is to be kept, is not.
    #[test]
    fn a_dropped_request_is_taken_back() {
        use lsp_types::request::{HoverRequest, Shutdown};
        let (client, mut incoming) = Client::spawn("cat", &[], Path::new("/")).unwrap();
        let method = |message: Incoming| match message {
            Incoming::Request { id, method, .. } => (method, id),
            Incoming::Notification { method, params } => (method, params["id"].clone()),
            other => panic!("unexpected {other:?}"),
        };
        let hover: lsp_types::HoverParams = serde_json::from_value(json!({
            "textDocument": { "uri": "file:///a" },
            "position": { "line": 0, "character": 0 },
        }))
        .unwrap();
        drop(client.request::<HoverRequest>(hover));
        let (asked, id) = method(block_on(incoming.next()).unwrap());
        assert_eq!(asked, "textDocument/hover");
        assert_eq!(
            method(block_on(incoming.next()).unwrap()),
            ("$/cancelRequest".to_string(), id)
        );
        // Kept: nothing is said of it after it was dropped.
        drop(client.request_kept::<Shutdown>(()));
        client.notify::<lsp_types::notification::Exit>(());
        assert_eq!(method(block_on(incoming.next()).unwrap()).0, "shutdown");
        assert_eq!(method(block_on(incoming.next()).unwrap()).0, "exit");
    }

    /// What a server writes to its stderr comes line by line.
    #[test]
    fn stderr_is_passed_on() {
        let args = [
            "-c".to_string(),
            "echo one >&2; echo two >&2; cat".to_string(),
        ];
        let (_client, mut incoming) = Client::spawn("sh", &args, Path::new("/")).unwrap();
        for expected in ["one", "two"] {
            match block_on(incoming.next()).unwrap() {
                Incoming::Stderr(line) => assert_eq!(line, expected),
                other => panic!("unexpected {other:?}"),
            }
        }
    }
}
