//! End-to-end tests for `lift-lsp`: drive `Backend` through
//! `tower_lsp::LspService` and `Server` over an in-memory transport — the same
//! `Content-Length`-framed JSON-RPC an editor speaks — and assert on what
//! comes back. Replaces the old `scripts/lsp_smoke.sh`.
//!
//! The server processes messages concurrently and drops its outgoing queue as
//! soon as the input ends, so the input side is scripted: each message is
//! released only once the output contains what the previous one must have
//! produced (a response with a given id, the n-th `publishDiagnostics`), and
//! end-of-input is held back the same way.
#![cfg(feature = "lsp")]

use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use lift_lang::lsp::backend::Backend;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tower_lsp::jsonrpc::{Id, Request, Response};
use tower_lsp::{LspService, Server};

const URI: &str = "file:///lsp_tests.lt";
const TIMEOUT: Duration = Duration::from_secs(120);

// ---------------------------------------------------------------------------
// Scripted transport
// ---------------------------------------------------------------------------

/// "The output must contain `needle` at least `count` times."
#[derive(Clone, Debug)]
struct Wait {
    needle: String,
    count: usize,
}

struct Step {
    /// Conditions on the output before this message is released.
    wait: Vec<Wait>,
    bytes: Vec<u8>,
}

#[derive(Default)]
struct Shared {
    output: Vec<u8>,
    waker: Option<Waker>,
    timed_out: Option<String>,
    finished: bool,
}

impl Shared {
    fn satisfied(&self, waits: &[Wait]) -> bool {
        waits
            .iter()
            .all(|w| count_occurrences(&self.output, w.needle.as_bytes()) >= w.count)
    }
}

fn count_occurrences(hay: &[u8], needle: &[u8]) -> usize {
    if needle.is_empty() {
        return 0;
    }
    let mut n = 0;
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        if &hay[i..i + needle.len()] == needle {
            n += 1;
            i += needle.len();
        } else {
            i += 1;
        }
    }
    n
}

/// The server's stdin: yields the scripted messages, each gated on the output.
struct ScriptedInput {
    steps: Vec<Step>,
    eof_wait: Vec<Wait>,
    next: usize,
    offset: usize,
    shared: Arc<Mutex<Shared>>,
    started: Instant,
}

impl AsyncRead for ScriptedInput {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let ready = {
            let waits: &[Wait] = match this.steps.get(this.next) {
                Some(step) if this.offset == 0 => &step.wait,
                Some(_) => &[],
                None => &this.eof_wait,
            };
            let mut shared = this.shared.lock().unwrap();
            if shared.satisfied(waits) {
                true
            } else if this.started.elapsed() > TIMEOUT {
                shared.timed_out = Some(format!("timed out waiting for {waits:?}"));
                true
            } else {
                shared.waker = Some(cx.waker().clone());
                false
            }
        };
        if !ready {
            return Poll::Pending;
        }
        if this.shared.lock().unwrap().timed_out.is_some() {
            return Poll::Ready(Ok(())); // EOF: let the server wind down
        }
        let Some(step) = this.steps.get(this.next) else {
            return Poll::Ready(Ok(())); // EOF
        };
        let rest = &step.bytes[this.offset..];
        let n = rest.len().min(buf.remaining());
        buf.put_slice(&rest[..n]);
        this.offset += n;
        if this.offset == step.bytes.len() {
            this.next += 1;
            this.offset = 0;
        }
        Poll::Ready(Ok(()))
    }
}

/// The server's stdout: collects everything and wakes the input side.
struct SharedOutput(Arc<Mutex<Shared>>);

impl AsyncWrite for SharedOutput {
    fn poll_write(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let mut shared = self.0.lock().unwrap();
        shared.output.extend_from_slice(data);
        if let Some(waker) = shared.waker.take() {
            waker.wake();
        }
        Poll::Ready(Ok(data.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

/// Re-polls the input periodically so a timeout is noticed even when the
/// server writes nothing.
fn start_ticker(shared: Arc<Mutex<Shared>>) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(20));
        let mut s = shared.lock().unwrap();
        if s.finished {
            break;
        }
        if let Some(waker) = s.waker.take() {
            waker.wake();
        }
    });
}

fn frame(json: &str) -> Vec<u8> {
    format!("Content-Length: {}\r\n\r\n{json}", json.len()).into_bytes()
}

/// Split the server's output back into message bodies.
fn frames(bytes: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let header_end = (i..bytes.len())
            .find(|&j| bytes[j..].starts_with(b"\r\n\r\n"))
            .unwrap_or_else(|| panic!("unterminated header in output: {:?}", &bytes[i..]));
        let header = std::str::from_utf8(&bytes[i..header_end]).expect("ascii header");
        let len: usize = header
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse().ok())
                    .flatten()
            })
            .unwrap_or_else(|| panic!("no Content-Length in header {header:?}"));
        let body_start = header_end + 4;
        out.push(String::from_utf8(bytes[body_start..body_start + len].to_vec()).expect("utf-8"));
        i = body_start + len;
    }
    out
}

enum Message {
    Response(Response),
    Notification(Request),
}

struct Transcript(Vec<Message>);

impl Transcript {
    fn parse(bytes: &[u8]) -> Transcript {
        let messages = frames(bytes)
            .into_iter()
            .map(|text| {
                if let Ok(response) = text.parse::<Response>() {
                    Message::Response(response)
                } else if let Ok(request) = text.parse::<Request>() {
                    Message::Notification(request)
                } else {
                    panic!("unparseable message from server: {text}");
                }
            })
            .collect();
        Transcript(messages)
    }

    fn response(&self, id: i64) -> &Response {
        self.0
            .iter()
            .find_map(|m| match m {
                Message::Response(r) if r.clone().into_parts().0 == Id::Number(id) => Some(r),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no response with id {id}"))
    }

    fn notifications(&self, method: &str) -> Vec<&Request> {
        self.0
            .iter()
            .filter_map(|m| match m {
                Message::Notification(r) if r.method() == method => Some(r),
                _ => None,
            })
            .collect()
    }
}

struct Script {
    steps: Vec<Step>,
    pending_wait: Vec<Wait>,
}

impl Script {
    fn new() -> Script {
        Script {
            steps: Vec::new(),
            pending_wait: Vec::new(),
        }
    }

    /// Hold the next message (or end-of-input) until the output contains
    /// `needle` at least `count` times.
    fn wait(mut self, needle: &str, count: usize) -> Script {
        self.pending_wait.push(Wait {
            needle: needle.to_string(),
            count,
        });
        self
    }

    fn send(mut self, json: String) -> Script {
        let wait = std::mem::take(&mut self.pending_wait);
        self.steps.push(Step {
            wait,
            bytes: frame(&json),
        });
        self
    }

    async fn run(self) -> Transcript {
        let shared = Arc::new(Mutex::new(Shared::default()));
        start_ticker(shared.clone());
        let input = ScriptedInput {
            steps: self.steps,
            eof_wait: self.pending_wait,
            next: 0,
            offset: 0,
            shared: shared.clone(),
            started: Instant::now(),
        };
        let output = SharedOutput(shared.clone());
        let (service, socket) = LspService::new(Backend::new);
        Server::new(input, output, socket)
            .concurrency_level(1)
            .serve(service)
            .await;
        let mut shared = shared.lock().unwrap();
        shared.finished = true;
        if let Some(message) = shared.timed_out.take() {
            panic!(
                "{message}\nserver output so far:\n{}",
                String::from_utf8_lossy(&shared.output)
            );
        }
        Transcript::parse(&shared.output)
    }
}

// ---------------------------------------------------------------------------
// JSON-RPC message builders
// ---------------------------------------------------------------------------

fn json_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn request(id: i64, method: &str, params: &str) -> String {
    format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{params}}}"#)
}

fn notification(method: &str, params: &str) -> String {
    format!(r#"{{"jsonrpc":"2.0","method":"{method}","params":{params}}}"#)
}

fn initialize(id: i64) -> String {
    request(
        id,
        "initialize",
        r#"{"capabilities":{},"processId":null,"rootUri":null}"#,
    )
}

fn did_open(version: i32, text: &str) -> String {
    notification(
        "textDocument/didOpen",
        &format!(
            r#"{{"textDocument":{{"uri":"{URI}","languageId":"lift","version":{version},"text":{}}}}}"#,
            json_str(text)
        ),
    )
}

fn did_change(version: i32, text: &str) -> String {
    notification(
        "textDocument/didChange",
        &format!(
            r#"{{"textDocument":{{"uri":"{URI}","version":{version}}},"contentChanges":[{{"text":{}}}]}}"#,
            json_str(text)
        ),
    )
}

fn did_close() -> String {
    notification(
        "textDocument/didClose",
        &format!(r#"{{"textDocument":{{"uri":"{URI}"}}}}"#),
    )
}

fn at(line: u32, character: u32) -> String {
    format!(
        r#"{{"textDocument":{{"uri":"{URI}"}},"position":{{"line":{line},"character":{character}}}}}"#
    )
}

fn shutdown(id: i64) -> String {
    format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"shutdown"}}"#)
}

fn exit() -> String {
    r#"{"jsonrpc":"2.0","method":"exit"}"#.to_string()
}

fn response_id(id: i64) -> String {
    format!(r#""id":{id}"#)
}

const PUBLISH: &str = "textDocument/publishDiagnostics";

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

const BROKEN: &str = "let z: Int = true;\noutput(z)";
const CLEAN: &str = "let s = 'hi';\n\
function greet(who: Str): Str { who + '!' };\n\
let r = greet(who: s);\n\
output(r)";
/// `CLEAN` with a member access being typed on the last line (no closing
/// paren yet). Does not parse, so the server must answer from the snapshot of
/// `CLEAN`.
const EDITING: &str = "let s = 'hi';\n\
function greet(who: Str): Str { who + '!' };\n\
let r = greet(who: s);\n\
output(s.up";

#[tokio::test]
async fn editing_session() {
    let transcript = Script::new()
        .send(initialize(1))
        .wait(&response_id(1), 1)
        .send(notification("initialized", "{}"))
        .send(did_open(1, BROKEN))
        .wait(PUBLISH, 1)
        .send(did_change(2, CLEAN))
        .wait(PUBLISH, 2)
        .send(did_change(3, EDITING))
        .wait(PUBLISH, 3)
        .send(request(
            2,
            "textDocument/completion",
            &format!(
                r#"{{"textDocument":{{"uri":"{URI}"}},"position":{{"line":3,"character":11}},"context":{{"triggerKind":1}}}}"#
            ),
        ))
        .wait(&response_id(2), 1)
        .send(request(3, "textDocument/hover", &at(2, 9)))
        .wait(&response_id(3), 1)
        .send(request(4, "textDocument/definition", &at(2, 19)))
        .wait(&response_id(4), 1)
        .send(request(
            5,
            "textDocument/documentSymbol",
            &format!(r#"{{"textDocument":{{"uri":"{URI}"}}}}"#),
        ))
        .wait(&response_id(5), 1)
        .send(did_close())
        .wait(PUBLISH, 4)
        .send(shutdown(6))
        .wait(&response_id(6), 1)
        .send(exit())
        .run()
        .await;

    // initialize: the advertised capabilities.
    let (_, result) = transcript.response(1).clone().into_parts();
    let caps = &result.expect("initialize succeeds")["capabilities"];
    assert_eq!(caps["textDocumentSync"].as_i64(), Some(1), "FULL sync");
    assert_eq!(caps["hoverProvider"].as_bool(), Some(true));
    assert_eq!(caps["definitionProvider"].as_bool(), Some(true));
    assert_eq!(caps["documentSymbolProvider"].as_bool(), Some(true));
    assert_eq!(
        caps["completionProvider"]["triggerCharacters"][0].as_str(),
        Some(".")
    );

    let published = transcript.notifications(PUBLISH);
    assert_eq!(published.len(), 4, "open, two changes, close");

    // didOpen with a type error: one diagnostic on `true`, tagged version 1.
    let params = published[0].params().expect("params");
    assert_eq!(params["uri"].as_str(), Some(URI));
    assert_eq!(params["version"].as_i64(), Some(1));
    let diagnostics = params["diagnostics"].as_array().expect("array");
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    let d = &diagnostics[0];
    let message = d["message"].as_str().unwrap();
    assert!(message.contains("mismatch"), "got: {message}");
    assert_eq!(d["source"].as_str(), Some("lift"));
    assert_eq!(d["severity"].as_i64(), Some(1));
    assert_eq!(d["range"]["start"]["line"].as_i64(), Some(0));
    assert_eq!(d["range"]["start"]["character"].as_i64(), Some(13));
    assert_eq!(d["range"]["end"]["character"].as_i64(), Some(17));

    // didChange to a clean document clears them, tagged version 2.
    let params = published[1].params().expect("params");
    assert_eq!(params["version"].as_i64(), Some(2));
    assert_eq!(params["diagnostics"].as_array().map(Vec::len), Some(0));

    // The mid-edit revision is a parse error, tagged version 3.
    let params = published[2].params().expect("params");
    assert_eq!(params["version"].as_i64(), Some(3));
    let diagnostics = params["diagnostics"].as_array().expect("array");
    assert_eq!(diagnostics.len(), 1);
    assert!(diagnostics[0]["message"]
        .as_str()
        .unwrap()
        .starts_with("Parse Error"));

    // Completion after `s.up`: only the Str methods matching the prefix.
    let (_, result) = transcript.response(2).clone().into_parts();
    let items = result.expect("completion succeeds");
    let labels: Vec<&str> = items
        .as_array()
        .expect("array of items")
        .iter()
        .map(|i| i["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, vec!["upper"], "got: {labels:?}");
    assert_eq!(items[0]["kind"].as_i64(), Some(2), "METHOD");

    // Hover on `greet` in the call: the function's signature.
    let (_, result) = transcript.response(3).clone().into_parts();
    let hover = result.expect("hover succeeds");
    assert_eq!(hover["contents"]["kind"].as_str(), Some("markdown"));
    assert_eq!(
        hover["contents"]["value"].as_str(),
        Some("```lift\nfunction greet(who: Str): Str\n```")
    );
    assert_eq!(hover["range"]["start"]["character"].as_i64(), Some(8));
    assert_eq!(hover["range"]["end"]["character"].as_i64(), Some(13));

    // Definition of `s` in the call: the `let s` on line 0.
    let (_, result) = transcript.response(4).clone().into_parts();
    let location = result.expect("definition succeeds");
    assert_eq!(location["uri"].as_str(), Some(URI));
    assert_eq!(location["range"]["start"]["line"].as_i64(), Some(0));
    assert_eq!(location["range"]["start"]["character"].as_i64(), Some(4));
    assert_eq!(location["range"]["end"]["character"].as_i64(), Some(5));

    // Document symbols: the two lets and the function, in order.
    let (_, result) = transcript.response(5).clone().into_parts();
    let symbols = result.expect("documentSymbol succeeds");
    let names: Vec<(&str, i64)> = symbols
        .as_array()
        .expect("nested symbols")
        .iter()
        .map(|s| (s["name"].as_str().unwrap(), s["kind"].as_i64().unwrap()))
        .collect();
    // SymbolKind: 12 = Function, 13 = Variable.
    assert_eq!(names, vec![("s", 13), ("greet", 12), ("r", 13)]);
    assert_eq!(symbols[1]["detail"].as_str(), Some("(who: Str): Str"));
    assert_eq!(
        symbols[1]["selectionRange"]["start"]["line"].as_i64(),
        Some(1)
    );
    assert_eq!(
        symbols[1]["selectionRange"]["start"]["character"].as_i64(),
        Some(9)
    );

    // didClose clears the diagnostics.
    let params = published[3].params().expect("params");
    assert_eq!(params["diagnostics"].as_array().map(Vec::len), Some(0));
    assert!(params["version"].is_null());

    // shutdown is acknowledged.
    let (_, result) = transcript.response(6).clone().into_parts();
    assert!(result.expect("shutdown succeeds").is_null());
}

/// A 2000-term expression overflows an 8 MB stack. It must be analyzed (on
/// the 64 MB analysis thread) without taking the server down: the request
/// that follows is still answered.
#[tokio::test]
async fn a_deeply_nested_expression_does_not_kill_the_server() {
    let terms = vec!["1"; 2000].join(" + ");
    let deep = format!("let x = {terms};\noutput(x)");
    let transcript = Script::new()
        .send(initialize(1))
        .wait(&response_id(1), 1)
        .send(notification("initialized", "{}"))
        .send(did_open(1, &deep))
        .wait(PUBLISH, 1)
        .send(request(2, "textDocument/hover", &at(1, 7)))
        .wait(&response_id(2), 1)
        .send(shutdown(3))
        .wait(&response_id(3), 1)
        .send(exit())
        .run()
        .await;

    let params = transcript.notifications(PUBLISH)[0].params().unwrap();
    let diagnostics = params["diagnostics"].as_array().unwrap();
    assert!(
        diagnostics
            .iter()
            .all(|d| !d["message"].as_str().unwrap().starts_with("internal error")),
        "got: {diagnostics:?}"
    );
    let (_, result) = transcript.response(2).clone().into_parts();
    let hover = result.expect("hover succeeds");
    assert_eq!(
        hover["contents"]["value"].as_str(),
        Some("```lift\nlet x: Int\n```")
    );
}

/// Diagnostics for successive versions arrive in version order, and every
/// version that was sent gets a publish.
#[tokio::test]
async fn diagnostics_arrive_in_version_order() {
    let transcript = Script::new()
        .send(initialize(1))
        .wait(&response_id(1), 1)
        .send(notification("initialized", "{}"))
        .send(did_open(1, BROKEN))
        .send(did_change(2, CLEAN))
        .send(did_change(3, BROKEN))
        .send(did_change(4, CLEAN))
        .wait(PUBLISH, 4)
        .send(shutdown(2))
        .wait(&response_id(2), 1)
        .send(exit())
        .run()
        .await;

    let versions: Vec<i64> = transcript
        .notifications(PUBLISH)
        .iter()
        .map(|n| n.params().unwrap()["version"].as_i64().unwrap())
        .collect();
    assert_eq!(versions, vec![1, 2, 3, 4]);
    let counts: Vec<usize> = transcript
        .notifications(PUBLISH)
        .iter()
        .map(|n| n.params().unwrap()["diagnostics"].as_array().unwrap().len())
        .collect();
    assert_eq!(counts, vec![1, 0, 1, 0]);
}
