//! A mock WebSocket server, driven by the IR of an AsyncAPI document.
//!
//! The mock serves each channel address of the document. It accepts a
//! client message whose tag is in the channel's outbound union, and rejects
//! any other message: it records it and closes with 1008. A [`Script`] says
//! what the mock sends, and how it misbehaves for the runtime tests: it can
//! refuse the handshake, drop the connection, close it with a code, or stall
//! (stop reading, so it answers no ping).
//!
//! The mock records each event. The library gives them with
//! [`Mock::events`]; the `gna-mock` binary prints one JSON line per event.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use gna_ir::{Ir, Union};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

pub mod sample;

/// What the mock does on each connection. Connection `n` uses
/// `connections[n]`; the last one repeats. With none, the mock only accepts
/// and records.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Script {
    #[serde(default)]
    pub connections: Vec<ConnectionScript>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConnectionScript {
    /// Steps to run when the client connects.
    #[serde(default)]
    pub on_connect: Vec<Step>,
    /// Steps to run when a message comes, by its tag value.
    #[serde(default)]
    pub replies: Vec<Reply>,
    /// Refuse the handshake with this HTTP status.
    #[serde(default)]
    pub refuse_handshake: Option<u16>,
    /// After this time, stop reading: no message and no ping is answered.
    #[serde(default)]
    pub stall_after_ms: Option<u64>,
    /// Headers of the upgrade answer.
    #[serde(default)]
    pub response_headers: BTreeMap<String, String>,
    /// Answer the handshake with HTTP 307 to this location.
    #[serde(default)]
    pub redirect_to: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Reply {
    /// The tag value to match. With none, any accepted message matches.
    #[serde(default)]
    pub tag: Option<Value>,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// Send this JSON value.
    Send(Value),
    /// Send this JSON value in a binary frame.
    SendBinary(Value),
    /// Send this text as it is, for a message that is not JSON.
    SendText(String),
    /// Send `value` (an object) with a `pad` string field that makes the
    /// message `bytes` long, for a large message (GNA-T-0051).
    SendPadded {
        value: Value,
        bytes: usize,
    },
    /// Send a text frame that is not UTF-8: a protocol error for the
    /// client (GNA-T-0052).
    SendInvalidUtf8,
    /// Send one sample of each message that the client receives here.
    SendSamples,
    /// Send back the message that the reply matched.
    Echo,
    /// Send `value` with the correlation ID of the request: the value at
    /// the JSON pointer `from` in the request goes to the pointer `to`
    /// (default: `from`) in `value` (GNA-T-0086).
    Correlate {
        value: Value,
        from: String,
        #[serde(default)]
        to: Option<String>,
    },
    /// Run `steps` after `ms`, in a task of its own: the mock keeps reading
    /// meanwhile, so replies can come late or out of order (GNA-T-0086).
    /// `sleep_ms` blocks reading; this does not.
    Later {
        ms: u64,
        steps: Vec<Step>,
    },
    SleepMs(u64),
    /// Close with this code.
    Close(u16),
    /// Drop the TCP connection with no close frame.
    Drop,
}

/// What happened, in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    Connected {
        connection: usize,
        path: String,
        query: Option<String>,
        headers: BTreeMap<String, String>,
    },
    Refused {
        connection: usize,
        status: u16,
    },
    Received {
        connection: usize,
        message: Value,
        /// The message came in a binary frame.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        binary: bool,
    },
    Rejected {
        connection: usize,
        text: String,
        reason: String,
    },
    Sent {
        connection: usize,
        message: Value,
    },
    Disconnected {
        connection: usize,
    },
}

type Listener = Arc<dyn Fn(&Event) + Send + Sync>;

/// A running mock. It stops when dropped.
pub struct Mock {
    addr: SocketAddr,
    ir: Arc<Ir>,
    state: Arc<State>,
    task: JoinHandle<()>,
}

struct State {
    events: Mutex<Vec<Event>>,
    changed: Notify,
    listener: Option<Listener>,
}

impl State {
    fn record(&self, event: Event) {
        if let Some(listener) = &self.listener {
            listener(&event);
        }
        self.events.lock().unwrap().push(event);
        self.changed.notify_waiters();
    }
}

impl Mock {
    /// Start the mock on a free port of 127.0.0.1.
    pub async fn start(ir: Ir, script: Script) -> std::io::Result<Self> {
        Self::start_with(ir, script, None).await
    }

    /// Start the mock and call `listener` on each event.
    pub async fn start_with(
        ir: Ir,
        script: Script,
        listener: Option<Listener>,
    ) -> std::io::Result<Self> {
        let listener_socket = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener_socket.local_addr()?;
        let ir = Arc::new(ir);
        let state = Arc::new(State {
            events: Mutex::new(Vec::new()),
            changed: Notify::new(),
            listener,
        });
        let script = Arc::new(script);
        let task = {
            let (ir, state) = (ir.clone(), state.clone());
            tokio::spawn(async move {
                // The connections end with this task: a dropped mock closes them.
                let mut connections = tokio::task::JoinSet::new();
                let mut n = 0;
                while let Ok((stream, _)) = listener_socket.accept().await {
                    let conn_script = script
                        .connections
                        .get(n)
                        .or(script.connections.last())
                        .cloned()
                        .unwrap_or_default();
                    connections.spawn(serve(stream, n, ir.clone(), conn_script, state.clone()));
                    while connections.try_join_next().is_some() {}
                    n += 1;
                }
            })
        };
        Ok(Self {
            addr,
            ir,
            state,
            task,
        })
    }

    /// `ws://127.0.0.1:<port>`.
    pub fn url(&self) -> String {
        format!("ws://{}", self.addr)
    }

    /// The URL of a channel, with each `{parameter}` filled with `p`.
    pub fn channel_url(&self, channel: &str) -> Option<String> {
        let channel = self.ir.channels.iter().find(|c| c.name == channel)?;
        Some(format!(
            "{}/{}",
            self.url(),
            fill(channel.address.as_deref())
        ))
    }

    pub fn events(&self) -> Vec<Event> {
        self.state.events.lock().unwrap().clone()
    }

    /// Wait until `done` holds for the events, or the time runs out.
    pub async fn wait_for(&self, timeout: Duration, done: impl Fn(&[Event]) -> bool) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let notified = self.state.changed.notified();
            if done(&self.events()) {
                return true;
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return done(&self.events());
            }
        }
    }
}

impl Drop for Mock {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The path of an address, with each `{parameter}` filled with `p`.
fn fill(address: Option<&str>) -> String {
    let address = address.unwrap_or("").trim_start_matches('/');
    let mut out = String::new();
    let mut in_param = false;
    for c in address.chars() {
        match c {
            '{' => in_param = true,
            '}' if in_param => {
                in_param = false;
                out.push('p');
            }
            _ if !in_param => out.push(c),
            _ => {}
        }
    }
    out
}

/// True when `path` fits `address`: each `{parameter}` is one segment.
fn matches(address: Option<&str>, path: &str) -> bool {
    let address = address.unwrap_or("").trim_matches('/');
    let path = path.trim_matches('/');
    let a: Vec<&str> = address.split('/').collect();
    let p: Vec<&str> = path.split('/').collect();
    a.len() == p.len()
        && a.iter().zip(&p).all(|(a, p)| {
            a == p
                || (a.starts_with('{') && a.ends_with('}') && !p.is_empty())
                || (a.contains('{') && !p.is_empty() && segment_matches(a, p))
        })
}

/// A segment with text around a parameter, like `v{version}`.
fn segment_matches(pattern: &str, segment: &str) -> bool {
    let (prefix, rest) = pattern.split_once('{').unwrap_or((pattern, ""));
    let suffix = rest.split_once('}').map(|(_, s)| s).unwrap_or("");
    segment.len() > prefix.len() + suffix.len()
        && segment.starts_with(prefix)
        && segment.ends_with(suffix)
}

/// The path, query and headers of a handshake.
type Handshake = (String, Option<String>, BTreeMap<String, String>);

async fn serve(
    stream: TcpStream,
    connection: usize,
    ir: Arc<Ir>,
    script: ConnectionScript,
    state: Arc<State>,
) {
    let (accepted, (path, query, headers)) = handshake(stream, &script).await;
    let Ok(ws) = accepted else {
        if let Some(status) = script.refuse_handshake {
            state.record(Event::Refused { connection, status });
        }
        return;
    };
    state.record(Event::Connected {
        connection,
        path: path.clone(),
        query,
        headers,
    });

    let channels: Vec<&gna_ir::Channel> = ir
        .channels
        .iter()
        .filter(|c| matches(c.address.as_deref(), &path))
        .collect();
    let outbound: Vec<&Union> = channels
        .iter()
        .filter_map(|c| c.outbound.as_ref())
        .collect();
    let samples: Vec<Value> = channels
        .iter()
        .flat_map(|c| inbound_samples(c, &ir))
        .collect();

    let (sink, stream) = ws.split();
    let out = Out {
        connection,
        state: state.clone(),
        samples: Arc::new(samples),
        sink: Arc::new(tokio::sync::Mutex::new(Some(sink))),
        ended: Arc::new(Notify::new()),
    };
    if out.run(&script.on_connect, None).await {
        session(&out, stream, &script, &outbound).await;
    }
    // Close the socket now, also when a `later` step still holds the sink.
    out.close().await;
    state.record(Event::Disconnected { connection });
}

/// Answer the WebSocket handshake as the script says: accept, refuse or
/// redirect. Gives the connection, and what the client asked for.
async fn handshake(
    stream: TcpStream,
    script: &ConnectionScript,
) -> (
    Result<tokio_tungstenite::WebSocketStream<TcpStream>, ()>,
    Handshake,
) {
    let seen: Arc<Mutex<Option<Handshake>>> = Arc::new(Mutex::new(None));
    let callback = {
        let seen = seen.clone();
        move |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
            let headers = req
                .headers()
                .iter()
                .map(|(k, v)| (k.as_str().to_owned(), v.to_str().unwrap_or("").to_owned()))
                .collect();
            *seen.lock().unwrap() = Some((
                req.uri().path().to_owned(),
                req.uri().query().map(str::to_owned),
                headers,
            ));
            answer(req, resp, script)
        }
    };
    let accepted = tokio_tungstenite::accept_hdr_async(stream, callback)
        .await
        .map_err(|_| ());
    let asked = seen.lock().unwrap().take().unwrap_or_default();
    (accepted, asked)
}

/// The answer to an upgrade request.
fn answer(
    req: &Request,
    mut resp: Response,
    script: &ConnectionScript,
) -> Result<Response, ErrorResponse> {
    if let Some(location) = &script.redirect_to {
        let mut response = ErrorResponse::new(None);
        *response.status_mut() = StatusCode::TEMPORARY_REDIRECT;
        if let Ok(value) = location.parse() {
            response.headers_mut().insert("location", value);
        }
        return Err(response);
    }
    if let Some(status) = script.refuse_handshake {
        let mut response = ErrorResponse::new(Some("refused by the mock".into()));
        *response.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::UNAUTHORIZED);
        return Err(response);
    }
    for (name, value) in &script.response_headers {
        if let (Ok(name), Ok(value)) = (
            name.parse::<tokio_tungstenite::tungstenite::http::HeaderName>(),
            value.parse(),
        ) {
            resp.headers_mut().insert(name, value);
        }
    }
    // Take the first subprotocol the client asks for, as a server that
    // reads a token from it does.
    let first = req
        .headers()
        .get("sec-websocket-protocol")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .map(|p| p.trim().to_owned());
    if let Some(protocol) = first
        && let Ok(value) = protocol.parse()
    {
        resp.headers_mut().insert("sec-websocket-protocol", value);
    }
    Ok(resp)
}

type Stream = futures_util::stream::SplitStream<tokio_tungstenite::WebSocketStream<TcpStream>>;

/// Read the client's messages until the connection ends, and run the reply
/// steps of each one.
async fn session(out: &Out, mut stream: Stream, script: &ConnectionScript, outbound: &[&Union]) {
    let stall = async {
        match script.stall_after_ms {
            Some(ms) => tokio::time::sleep(Duration::from_millis(ms)).await,
            None => std::future::pending().await,
        }
    };
    tokio::pin!(stall);
    loop {
        let next = tokio::select! {
            next = stream.next() => next,
            // A `later` step closed or dropped the connection.
            () = out.ended.notified() => break,
            () = &mut stall => {
                // Stop reading: no ping is answered. Hold the socket a while.
                tokio::time::sleep(Duration::from_secs(60)).await;
                break;
            }
        };
        let (text, binary) = match next {
            Some(Ok(Message::Text(text))) => (text.to_string(), false),
            Some(Ok(Message::Binary(bytes))) => {
                (String::from_utf8_lossy(&bytes).into_owned(), true)
            }
            Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
            Some(Ok(_)) => continue,
        };
        if !receive(out, text, binary, script, outbound).await {
            break;
        }
    }
}

/// Check and record one message of the client, and run its reply steps.
/// False when the connection ended.
async fn receive(
    out: &Out,
    text: String,
    binary: bool,
    script: &ConnectionScript,
    outbound: &[&Union],
) -> bool {
    let message: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            out.reject(text, format!("not JSON: {e}")).await;
            return false;
        }
    };
    let tag = match accept(outbound, &message) {
        Ok(tag) => tag,
        Err(reason) => {
            out.reject(text, reason).await;
            return false;
        }
    };
    out.state.record(Event::Received {
        connection: out.connection,
        message: message.clone(),
        binary,
    });
    let reply = script
        .replies
        .iter()
        .find(|r| r.tag.is_none() || r.tag == tag);
    match reply {
        Some(reply) => out.run(&reply.steps, Some(&message)).await,
        None => true,
    }
}

type Sink = futures_util::stream::SplitSink<tokio_tungstenite::WebSocketStream<TcpStream>, Message>;

/// The send side of a connection. `Later` steps share it; `None` once the
/// connection ended.
#[derive(Clone)]
struct Out {
    connection: usize,
    state: Arc<State>,
    samples: Arc<Vec<Value>>,
    sink: Arc<tokio::sync::Mutex<Option<Sink>>>,
    /// Tells the read loop that a `later` step ended the connection.
    ended: Arc<Notify>,
}

impl Out {
    /// Run steps. False when the connection ended. Boxed: a `later` step
    /// runs steps in a task of its own.
    fn run<'a>(
        &'a self,
        steps: &'a [Step],
        echo: Option<&'a Value>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send + 'a>> {
        Box::pin(async move { self.run_steps(steps, echo).await })
    }

    async fn run_steps(&self, steps: &[Step], echo: Option<&Value>) -> bool {
        for step in steps {
            match step {
                Step::Send(value) => self.send(value).await,
                Step::SendText(text) => {
                    self.raw(Message::text(text.clone())).await;
                }
                Step::SendInvalidUtf8 => {
                    use tokio_tungstenite::tungstenite::protocol::frame::Frame;
                    use tokio_tungstenite::tungstenite::protocol::frame::coding::{Data, OpCode};
                    let frame =
                        Frame::message(vec![0xff, 0xfe, 0xfd], OpCode::Data(Data::Text), true);
                    self.raw(Message::Frame(frame)).await;
                }
                Step::SendPadded { value, bytes } => {
                    self.raw(Message::text(padded(value, *bytes))).await;
                }
                Step::SendBinary(value) => {
                    self.raw(Message::binary(value.to_string().into_bytes()))
                        .await;
                    self.state.record(Event::Sent {
                        connection: self.connection,
                        message: value.clone(),
                    });
                }
                Step::SendSamples => {
                    for value in self.samples.iter() {
                        self.send(value).await;
                    }
                }
                Step::Echo => {
                    if let Some(value) = echo {
                        self.send(value).await;
                    }
                }
                Step::Correlate { value, from, to } => {
                    let to = to.as_deref().unwrap_or(from);
                    self.send(&correlated(value, echo, from, to)).await;
                }
                Step::Later { ms, steps } => self.later(*ms, steps.clone(), echo.cloned()),
                Step::SleepMs(ms) => tokio::time::sleep(Duration::from_millis(*ms)).await,
                Step::Close(code) => {
                    let frame = CloseFrame {
                        code: CloseCode::from(*code),
                        reason: "closed by the mock".into(),
                    };
                    self.raw(Message::Close(Some(frame))).await;
                    return false;
                }
                Step::Drop => {
                    self.close().await;
                    return false;
                }
            }
        }
        true
    }

    /// Run `steps` after `ms`, in a task of its own: the read loop goes on.
    fn later(&self, ms: u64, steps: Vec<Step>, echo: Option<Value>) {
        let out = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(ms)).await;
            if !out.run(&steps, echo.as_ref()).await {
                out.close().await;
                out.ended.notify_one();
            }
        });
    }

    /// Send a frame, when the connection is still open.
    async fn raw(&self, message: Message) -> bool {
        match self.sink.lock().await.as_mut() {
            Some(sink) => sink.send(message).await.is_ok(),
            None => false,
        }
    }

    async fn send(&self, value: &Value) {
        if self.raw(Message::text(value.to_string())).await {
            self.state.record(Event::Sent {
                connection: self.connection,
                message: value.clone(),
            });
        }
    }

    /// Drop the send side: with the read side gone too, the TCP connection
    /// closes.
    async fn close(&self) {
        self.sink.lock().await.take();
    }

    async fn reject(&self, text: String, reason: String) {
        self.state.record(Event::Rejected {
            connection: self.connection,
            text,
            reason: reason.clone(),
        });
        let frame = CloseFrame {
            code: CloseCode::Policy,
            reason: reason.chars().take(100).collect::<String>().into(),
        };
        self.raw(Message::Close(Some(frame))).await;
    }
}

/// The text of `value` with a `pad` string field that makes it `bytes` long.
fn padded(value: &Value, bytes: usize) -> String {
    let mut value = value.clone();
    // The added text: ,"pad":"..."
    let base = value.to_string().len() + 9;
    if let Some(map) = value.as_object_mut() {
        map.insert(
            "pad".into(),
            Value::from("x".repeat(bytes.saturating_sub(base))),
        );
    }
    value.to_string()
}

/// `value` with the correlation ID of the request: the value at the pointer
/// `from` in `request` goes to the pointer `to`.
fn correlated(value: &Value, request: Option<&Value>, from: &str, to: &str) -> Value {
    let mut value = value.clone();
    if let Some(id) = request.and_then(|r| r.pointer(from)) {
        set_pointer(&mut value, to, id.clone());
    }
    value
}

/// Set the value at a JSON pointer, making objects on the way.
fn set_pointer(target: &mut Value, pointer: &str, value: Value) {
    let mut current = target;
    let tokens: Vec<String> = pointer
        .split('/')
        .skip(1)
        .map(|t| t.replace("~1", "/").replace("~0", "~"))
        .collect();
    for (i, token) in tokens.iter().enumerate() {
        if !current.is_object() {
            *current = Value::Object(Default::default());
        }
        let map = current.as_object_mut().expect("an object");
        if i + 1 == tokens.len() {
            map.insert(token.clone(), value);
            return;
        }
        current = map.entry(token.clone()).or_insert(Value::Null);
    }
}

/// Check a client message against the outbound unions of its route. Gives
/// the tag value it matched.
fn accept(unions: &[&Union], message: &Value) -> Result<Option<Value>, String> {
    if unions.is_empty() {
        return Err("the client sends no message on this channel".into());
    }
    for union in unions {
        match &union.tag {
            Some(tag) => {
                let value = message.get(tag);
                if union
                    .members
                    .iter()
                    .any(|m| m.tag_value.as_ref() == value && value.is_some())
                {
                    return Ok(value.cloned());
                }
            }
            None => {
                if message.is_object() || union.members.len() == 1 {
                    return Ok(None);
                }
            }
        }
    }
    Err("the document defines no such message".into())
}

/// One sample of each message that the client receives on a channel.
pub fn inbound_samples(channel: &gna_ir::Channel, ir: &Ir) -> Vec<Value> {
    channel
        .inbound
        .as_ref()
        .map(|u| union_samples(u, channel, ir))
        .unwrap_or_default()
}

/// One sample of each message that the client sends on a channel.
pub fn outbound_samples(channel: &gna_ir::Channel, ir: &Ir) -> Vec<Value> {
    channel
        .outbound
        .as_ref()
        .map(|u| union_samples(u, channel, ir))
        .unwrap_or_default()
}

/// For each inbound sample: true when its message goes in a binary frame.
pub fn inbound_frames(channel: &gna_ir::Channel) -> Vec<bool> {
    channel
        .inbound
        .as_ref()
        .map(|u| union_frames(u, channel))
        .unwrap_or_default()
}

/// For each outbound sample: true when its message goes in a binary frame.
pub fn outbound_frames(channel: &gna_ir::Channel) -> Vec<bool> {
    channel
        .outbound
        .as_ref()
        .map(|u| union_frames(u, channel))
        .unwrap_or_default()
}

fn union_frames(union: &Union, channel: &gna_ir::Channel) -> Vec<bool> {
    union
        .members
        .iter()
        .filter_map(|m| channel.messages.iter().find(|x| x.key == m.message))
        .map(|m| m.frame == gna_ir::Frame::Binary)
        .collect()
}

/// A message with a tag value that the union does not name, or `None` for a
/// union with no tag.
pub fn unknown_sample(union: &Union) -> Option<Value> {
    let tag = union.tag.as_ref()?;
    let mut map = serde_json::Map::new();
    map.insert(tag.clone(), Value::String("__gna_unknown__".into()));
    map.insert(
        "note".into(),
        Value::String("a message the document does not name".into()),
    );
    Some(Value::Object(map))
}

fn union_samples(union: &Union, channel: &gna_ir::Channel, ir: &Ir) -> Vec<Value> {
    union
        .members
        .iter()
        .filter_map(|member| {
            let message = channel.messages.iter().find(|m| m.key == member.message)?;
            let mut value = message
                .payload
                .as_ref()
                .map(|p| sample::sample(p, ir))
                .unwrap_or(Value::Null);
            if let (Some(tag), Some(tag_value)) = (&union.tag, &member.tag_value) {
                if !value.is_object() {
                    value = Value::Object(Default::default());
                }
                value[tag] = tag_value.clone();
            }
            Some(value)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_match_paths() {
        assert!(matches(Some("/ws/chat/{room}"), "/ws/chat/lobby"));
        assert!(!matches(Some("/ws/chat/{room}"), "/ws/chat"));
        assert!(matches(Some("test"), "/test"));
        assert!(matches(None, "/"));
        assert!(matches(Some("/v{version}/feed"), "/v2/feed"));
        assert_eq!(fill(Some("/ws/chat/{room}")), "ws/chat/p");
    }
}
