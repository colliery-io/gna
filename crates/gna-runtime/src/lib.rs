//! The runtime of the Rust SDKs that Gná generates.
//!
//! A [`Client`] holds one WebSocket connection and keeps it up: it
//! reconnects with exponential backoff and jitter, checks the connection
//! with a heartbeat, and sends auth on each handshake. The generated code
//! gives it the message types; the runtime knows none of them.
//!
//! Behaviour shared with the Python and TypeScript runtimes (GNA-A-0003):
//! - while the client reconnects, sends wait in a buffer (100 messages by
//!   default) and go out in order after it reconnects; a full buffer fails
//!   the send with [`Error::BufferFull`];
//! - the client stops reconnecting when it is closed, when the server
//!   refuses a handshake with an HTTP 4xx status, or after the attempt limit;
//! - the first connect does not retry: a bad URL or bad auth fails at once.
//!
//! The runtime logs with `tracing` (connects, closes with their code,
//! reconnect waits, refusals, the stop). Logged URLs hide each query value
//! ([`redact`]), and headers are never logged.
//!
//! Options amend these rules, with the defaults above kept (GNA-A-0004):
//! close codes that stop the client, a refusal limit, a retry of the first
//! connect, and handshake redirects.

use std::collections::VecDeque;
use std::fmt;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use futures_util::{SinkExt, Stream, StreamExt};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue};
use tokio_tungstenite::tungstenite::{self, Message};

/// How to connect.
#[derive(Debug, Clone)]
pub struct Config {
    pub url: String,
    /// Headers of each handshake, for example `Authorization`.
    pub headers: Vec<(String, String)>,
    /// Query parameters added to the URL of each handshake.
    pub query: Vec<(String, String)>,
    pub backoff: Backoff,
    /// `None` turns the heartbeat off.
    pub heartbeat: Option<Heartbeat>,
    /// The most messages that wait while the client reconnects.
    pub send_buffer: usize,
    /// Stop after this many failed reconnect attempts in a row.
    pub max_attempts: Option<u32>,
    /// Extra CA certificates (PEM) to trust for `wss://`, beside the webpki
    /// roots. Needs the `tls` feature.
    pub ca_pem: Vec<Vec<u8>>,
    /// Subprotocols of each handshake (`Sec-WebSocket-Protocol`).
    pub protocols: Vec<String>,
    /// Messages to send first on each connection, before those that wait.
    pub on_open: Option<OnOpen>,
    /// A hook that gives auth for each handshake, such as a fresh ticket.
    pub auth: Option<AuthHook>,
    /// Close codes from the server that stop the client (no reconnect).
    pub stop_on_close: Vec<u16>,
    /// Stop after this many refused handshakes (HTTP 4xx) in a row. 1 by
    /// default (GNA-A-0003).
    pub max_refusals: u32,
    /// Retry the first connect too, like a reconnect. Off by default
    /// (GNA-A-0003): a bad URL or bad auth then fails `connect` at once.
    pub retry_first_connect: bool,
    /// Send what waits across a reconnect. On by default (GNA-A-0003). Off:
    /// no message crosses a reconnect; what waited is dropped and counted,
    /// for a caller that resends another way.
    pub replay: bool,
    /// The most messages that wait while the client is connected (a stuck
    /// socket). `None` by default: no limit.
    pub open_queue_limit: Option<usize>,
    /// Drop an inbound message, and count it, when the receiver is full,
    /// so pings and sends go on. Off by default: the session waits.
    pub drop_inbound_when_full: bool,
    /// Close and reconnect when the receiver is full, so the server sends
    /// again what was not acked and nothing unread is dropped. Off by
    /// default.
    pub reconnect_when_inbound_full: bool,
    /// The most messages that wait unread. 256 by default.
    pub inbound_capacity: usize,
    /// Skip a message that does not decode, and count it in
    /// [`Dropped::undecodable`]. Off by default: `recv` gives
    /// [`Error::Decode`].
    pub skip_undecodable: bool,
}

/// A close frame from the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Close {
    pub code: u16,
    pub reason: String,
}

/// A watch of the last close frame from the server.
pub type CloseWatch = watch::Receiver<Option<Close>>;

/// Auth for one handshake. It adds to the headers, query and subprotocols
/// of the config.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Auth {
    pub headers: Vec<(String, String)>,
    pub query: Vec<(String, String)>,
    pub protocols: Vec<String>,
}

impl Auth {
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn query(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.query.push((name.into(), value.into()));
        self
    }

    pub fn protocol(mut self, protocol: impl Into<String>) -> Self {
        self.protocols.push(protocol.into());
        self
    }
}

/// Why an auth hook gave no auth. A `retry` error fails this attempt and
/// the client tries again; a `stop` error stops the client (for example a
/// revoked key).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthError {
    pub message: String,
    pub stop: bool,
}

impl AuthError {
    /// Fail this attempt; the client tries again.
    pub fn retry(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            stop: false,
        }
    }

    /// Stop the client.
    pub fn stop(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            stop: true,
        }
    }
}

impl From<String> for AuthError {
    fn from(message: String) -> Self {
        Self::retry(message)
    }
}

impl From<&str> for AuthError {
    fn from(message: &str) -> Self {
        Self::retry(message)
    }
}

/// The future of an [`AuthHook`].
pub type AuthFuture =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<Auth, AuthError>> + Send>>;

/// The function of an [`AuthHook`].
pub type AuthFn = dyn Fn() -> AuthFuture + Send + Sync;

/// A hook that runs before each handshake, the first and each reconnect.
#[derive(Clone)]
pub struct AuthHook(pub Arc<AuthFn>);

impl fmt::Debug for AuthHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AuthHook(..)")
    }
}

/// A hook that runs after each handshake and gives the messages to send
/// first, such as a `hello`.
#[derive(Clone)]
pub struct OnOpen(pub Arc<OnOpenFn>);

/// The function of an [`OnOpen`] hook.
pub type OnOpenFn = dyn Fn(&Handshake) -> Vec<serde_json::Value> + Send + Sync;

impl fmt::Debug for OnOpen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OnOpen(..)")
    }
}

/// What the server answered to a handshake.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Handshake {
    /// The headers of the upgrade answer, names in lower case.
    pub headers: Vec<(String, String)>,
    /// The subprotocol that the server chose.
    pub protocol: Option<String>,
}

impl Handshake {
    /// The first value of a response header, by name in any case.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// A watch of the [`Handshake`] of the current connection.
pub type HandshakeWatch = watch::Receiver<Option<Arc<Handshake>>>;

impl Config {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            headers: Vec::new(),
            query: Vec::new(),
            backoff: Backoff::default(),
            heartbeat: Some(Heartbeat::default()),
            send_buffer: 100,
            max_attempts: None,
            ca_pem: Vec::new(),
            protocols: Vec::new(),
            on_open: None,
            auth: None,
            stop_on_close: Vec::new(),
            max_refusals: 1,
            retry_first_connect: false,
            replay: true,
            open_queue_limit: None,
            drop_inbound_when_full: false,
            reconnect_when_inbound_full: false,
            inbound_capacity: 256,
            skip_undecodable: false,
        }
    }

    /// Skip and count messages that do not decode.
    pub fn skip_undecodable(mut self, skip: bool) -> Self {
        self.skip_undecodable = skip;
        self
    }

    /// Close and reconnect when the receiver is full.
    pub fn reconnect_when_inbound_full(mut self, reconnect: bool) -> Self {
        self.reconnect_when_inbound_full = reconnect;
        self
    }

    /// The most messages that wait unread (default 256).
    pub fn inbound_capacity(mut self, messages: usize) -> Self {
        self.inbound_capacity = messages.max(1);
        self
    }

    /// Send what waited after a reconnect (default), or drop it.
    pub fn replay(mut self, replay: bool) -> Self {
        self.replay = replay;
        self
    }

    /// Limit the messages that wait while connected.
    pub fn open_queue_limit(mut self, messages: usize) -> Self {
        self.open_queue_limit = Some(messages);
        self
    }

    /// Drop inbound messages when the receiver is full.
    pub fn drop_inbound_when_full(mut self, drop: bool) -> Self {
        self.drop_inbound_when_full = drop;
        self
    }

    /// Stop the client when the server closes with one of these codes.
    pub fn stop_on_close(mut self, codes: impl IntoIterator<Item = u16>) -> Self {
        self.stop_on_close.extend(codes);
        self
    }

    /// Stop after `refusals` refused handshakes in a row (default 1).
    pub fn max_refusals(mut self, refusals: u32) -> Self {
        self.max_refusals = refusals.max(1);
        self
    }

    /// Retry the first connect too, like a reconnect.
    pub fn retry_first_connect(mut self, retry: bool) -> Self {
        self.retry_first_connect = retry;
        self
    }

    /// `Authorization: Basic <user:password>` on each handshake.
    pub fn basic(self, user: impl AsRef<str>, password: impl AsRef<str>) -> Self {
        let value = format!(
            "Basic {}",
            base64(format!("{}:{}", user.as_ref(), password.as_ref()).as_bytes())
        );
        self.header("Authorization", value)
    }

    /// Run `hook` before each handshake and add the auth it gives. Use it
    /// for credentials that change, such as a single-use ticket. An error
    /// fails the attempt; an [`AuthError::stop`] stops the client.
    pub fn auth<F, Fut>(mut self, hook: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<Auth, AuthError>> + Send + 'static,
    {
        self.auth = Some(AuthHook(Arc::new(move || Box::pin(hook()))));
        self
    }

    /// Ask for this subprotocol on each handshake.
    pub fn protocol(mut self, protocol: impl Into<String>) -> Self {
        self.protocols.push(protocol.into());
        self
    }

    /// Send the messages that `hook` gives first, on each connection.
    pub fn on_open(
        mut self,
        hook: impl Fn(&Handshake) -> Vec<serde_json::Value> + Send + Sync + 'static,
    ) -> Self {
        self.on_open = Some(OnOpen(Arc::new(hook)));
        self
    }

    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// `Authorization: Bearer <token>` on each handshake.
    pub fn bearer(self, token: impl AsRef<str>) -> Self {
        let value = format!("Bearer {}", token.as_ref());
        self.header("Authorization", value)
    }

    pub fn query(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.query.push((name.into(), value.into()));
        self
    }

    pub fn backoff(mut self, backoff: Backoff) -> Self {
        self.backoff = backoff;
        self
    }

    pub fn heartbeat(mut self, heartbeat: Option<Heartbeat>) -> Self {
        self.heartbeat = heartbeat;
        self
    }

    pub fn send_buffer(mut self, messages: usize) -> Self {
        self.send_buffer = messages;
        self
    }

    /// Trust the CA certificates in this PEM text too, for `wss://`.
    pub fn ca_pem(mut self, pem: impl Into<Vec<u8>>) -> Self {
        self.ca_pem.push(pem.into());
        self
    }

    pub fn max_attempts(mut self, attempts: u32) -> Self {
        self.max_attempts = Some(attempts);
        self
    }
}

/// The wait before a reconnect attempt: `initial * factor^(attempt - 1)`, at
/// most `max`, times a random value from 0.5 to 1.
#[derive(Debug, Clone, Copy)]
pub struct Backoff {
    pub initial: Duration,
    pub max: Duration,
    pub factor: f64,
}

impl Default for Backoff {
    fn default() -> Self {
        Self {
            initial: Duration::from_millis(250),
            max: Duration::from_secs(30),
            factor: 2.0,
        }
    }
}

impl Backoff {
    /// The wait before attempt `attempt` (1 is the first reconnect), with
    /// `random` in 0..1.
    pub fn delay(&self, attempt: u32, random: f64) -> Duration {
        let exp = self.factor.powi(attempt.saturating_sub(1).min(64) as i32);
        let base = self.initial.as_secs_f64() * exp;
        let capped = base.min(self.max.as_secs_f64());
        Duration::from_secs_f64(capped * (0.5 + 0.5 * random.clamp(0.0, 1.0)))
    }
}

/// The client sends a ping each `interval`. When nothing comes from the
/// server for `interval + timeout`, the connection is dead.
#[derive(Debug, Clone, Copy)]
pub struct Heartbeat {
    pub interval: Duration,
    pub timeout: Duration,
}

impl Default for Heartbeat {
    fn default() -> Self {
        Self {
            interval: Duration::from_secs(15),
            timeout: Duration::from_secs(10),
        }
    }
}

/// A watch of the [`State`] of a connection.
pub type StateWatch = watch::Receiver<State>;

/// The state of the connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Connecting,
    Open,
    /// Waiting before reconnect attempt `attempt`.
    Reconnecting {
        attempt: u32,
    },
    Closed,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// The connection could not open.
    Connect(String),
    /// The server refused the handshake with this HTTP status.
    Refused { status: u16 },
    /// The send buffer is full while the client reconnects.
    BufferFull,
    /// The client is closed.
    Closed,
    /// A message from the server did not decode.
    Decode(String),
    /// A message did not encode.
    Encode(String),
    /// The client stopped after this many failed attempts.
    GaveUp { attempts: u32 },
    /// The server closed with a code of `Config::stop_on_close`.
    ClosedByServer { code: u16, reason: String },
    /// `try_send` found no open connection.
    NotConnected,
    /// The auth hook stopped the client.
    AuthStopped(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Connect(e) => write!(f, "cannot connect: {e}"),
            Self::Refused { status } => {
                write!(f, "the server refused the handshake: HTTP {status}")
            }
            Self::BufferFull => f.write_str("the send buffer is full while the client reconnects"),
            Self::Closed => f.write_str("the client is closed"),
            Self::Decode(e) => write!(f, "a message did not decode: {e}"),
            Self::Encode(e) => write!(f, "a message did not encode: {e}"),
            Self::GaveUp { attempts } => {
                write!(f, "the client stopped after {attempts} failed attempts")
            }
            Self::NotConnected => f.write_str("the client is not connected"),
            Self::AuthStopped(e) => write!(f, "the auth hook stopped the client: {e}"),
            Self::ClosedByServer { code, reason } => {
                write!(
                    f,
                    "the server closed the connection with code {code}: {reason}"
                )
            }
        }
    }
}

impl std::error::Error for Error {}

struct Shared {
    queue: Mutex<VecDeque<Outgoing>>,
    limit: usize,
    open_limit: Option<usize>,
    dropped_outbound: std::sync::atomic::AtomicU64,
    dropped_inbound: std::sync::atomic::AtomicU64,
    undecodable: std::sync::atomic::AtomicU64,
    connected: AtomicBool,
    closed: AtomicBool,
    wake: Notify,
    shutdown: Notify,
}

/// A message that waits to go out, as JSON text, in a text or a binary
/// frame.
#[derive(Debug, Clone)]
struct Outgoing {
    text: String,
    binary: bool,
}

impl Outgoing {
    fn message(&self) -> Message {
        if self.binary {
            Message::binary(self.text.clone().into_bytes())
        } else {
            Message::text(self.text.clone())
        }
    }
}

/// Counts of dropped messages.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Dropped {
    pub outbound: u64,
    pub inbound: u64,
    /// Messages that did not decode, with `skip_undecodable`.
    pub undecodable: u64,
}

impl Shared {
    fn dropped(&self) -> Dropped {
        Dropped {
            outbound: self.dropped_outbound.load(Ordering::SeqCst),
            inbound: self.dropped_inbound.load(Ordering::SeqCst),
            undecodable: self.undecodable.load(Ordering::SeqCst),
        }
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.shutdown.notify_one();
    }
}

/// A connection that sends `Out` and receives `In`.
pub struct Client<In, Out> {
    sender: Sender<Out>,
    receiver: Receiver<In>,
}

impl<In, Out> Client<In, Out>
where
    In: DeserializeOwned + Send + 'static,
    Out: Serialize,
{
    /// Open the connection. Fails when the first connection fails.
    pub async fn connect(config: Config) -> Result<Self, Error> {
        let shared = Arc::new(Shared {
            queue: Mutex::new(VecDeque::new()),
            limit: config.send_buffer,
            open_limit: config.open_queue_limit,
            dropped_outbound: Default::default(),
            dropped_inbound: Default::default(),
            undecodable: Default::default(),
            connected: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            wake: Notify::new(),
            shutdown: Notify::new(),
        });
        let (inbound_tx, inbound_rx) = mpsc::channel(config.inbound_capacity.max(1));
        let (state_tx, state_rx) = watch::channel(State::Connecting);
        let (handshake_tx, handshake_rx) = watch::channel(None);
        let (close_tx, close_rx) = watch::channel(None);
        let (first_tx, first_rx) = oneshot::channel();
        tokio::spawn(run::<In>(
            config,
            shared.clone(),
            inbound_tx,
            Watches {
                state: state_tx,
                handshake: handshake_tx,
                close: close_tx,
            },
            first_tx,
        ));
        first_rx.await.map_err(|_| Error::Closed)??;
        Ok(Self {
            sender: Sender {
                shared: shared.clone(),
                state: state_rx.clone(),
                _out: PhantomData,
            },
            receiver: Receiver {
                rx: inbound_rx,
                shared,
                state: state_rx,
                handshake: handshake_rx,
                close: close_rx,
            },
        })
    }

    /// A watch of what the server answered to the current connection's
    /// handshake. It changes on each reconnect.
    pub fn handshake(&self) -> HandshakeWatch {
        self.receiver.handshake.clone()
    }

    /// A watch of the last close frame from the server, with its code.
    pub fn last_close(&self) -> CloseWatch {
        self.receiver.close.clone()
    }

    /// Send a message. See [`Sender::send`].
    pub fn send(&self, message: &Out) -> Result<(), Error> {
        self.sender.send(message)
    }

    /// Send a message in a binary frame. See [`Sender::send_binary`].
    pub fn send_binary(&self, message: &Out) -> Result<(), Error> {
        self.sender.send_binary(message)
    }

    /// Send only when connected. See [`Sender::try_send`].
    pub fn try_send(&self, message: Out) -> Result<(), (Error, Out)> {
        self.sender.try_send(message)
    }

    /// Send only when connected, in a binary frame. See [`Sender::try_send_binary`].
    pub fn try_send_binary(&self, message: Out) -> Result<(), (Error, Out)> {
        self.sender.try_send_binary(message)
    }

    /// Counts of dropped messages. See [`Sender::dropped`].
    pub fn dropped(&self) -> Dropped {
        self.sender.dropped()
    }

    /// The next message, or `None` when the client stopped.
    pub async fn recv(&mut self) -> Option<Result<In, Error>> {
        self.receiver.recv().await
    }

    pub fn state(&self) -> watch::Receiver<State> {
        self.receiver.state.clone()
    }

    /// Split into a sending half and a receiving half. Dropping the
    /// receiving half closes the connection.
    pub fn split(self) -> (Sender<Out>, Receiver<In>) {
        (self.sender, self.receiver)
    }

    /// Close the connection. It does not reconnect.
    pub fn close(&self) {
        self.sender.shared.close();
    }
}

/// The sending half. It can be cloned.
pub struct Sender<Out> {
    shared: Arc<Shared>,
    state: watch::Receiver<State>,
    _out: PhantomData<fn(Out)>,
}

impl<Out> Clone for Sender<Out> {
    fn clone(&self) -> Self {
        Self {
            shared: self.shared.clone(),
            state: self.state.clone(),
            _out: PhantomData,
        }
    }
}

impl<Out: Serialize> Sender<Out> {
    /// Queue a message. It goes out at once when the client is connected,
    /// or after it reconnects (GNA-A-0003).
    pub fn send(&self, message: &Out) -> Result<(), Error> {
        let text = serde_json::to_string(message).map_err(|e| Error::Encode(e.to_string()))?;
        self.send_text(text, false)
    }

    /// Queue a message to go out as JSON in a binary frame, for a server that
    /// reads binary frames.
    pub fn send_binary(&self, message: &Out) -> Result<(), Error> {
        let text = serde_json::to_string(message).map_err(|e| Error::Encode(e.to_string()))?;
        self.send_text(text, true)
    }

    /// Send only when connected; else give the message back, so the caller
    /// can send it another way.
    pub fn try_send(&self, message: Out) -> Result<(), (Error, Out)> {
        if !self.shared.connected.load(Ordering::SeqCst) {
            return Err((Error::NotConnected, message));
        }
        let text = match serde_json::to_string(&message) {
            Ok(text) => text,
            Err(e) => return Err((Error::Encode(e.to_string()), message)),
        };
        self.send_text(text, false).map_err(|e| (e, message))
    }

    /// [`Sender::try_send`] with the JSON in a binary frame.
    pub fn try_send_binary(&self, message: Out) -> Result<(), (Error, Out)> {
        if !self.shared.connected.load(Ordering::SeqCst) {
            return Err((Error::NotConnected, message));
        }
        let text = match serde_json::to_string(&message) {
            Ok(text) => text,
            Err(e) => return Err((Error::Encode(e.to_string()), message)),
        };
        self.send_text(text, true).map_err(|e| (e, message))
    }

    /// Messages dropped: outbound with `replay` off, inbound with
    /// `drop_inbound_when_full`, undecodable with `skip_undecodable`.
    pub fn dropped(&self) -> Dropped {
        self.shared.dropped()
    }

    fn send_text(&self, text: String, binary: bool) -> Result<(), Error> {
        if self.shared.closed.load(Ordering::SeqCst) {
            return Err(Error::Closed);
        }
        let mut queue = self.shared.queue.lock().unwrap();
        let connected = self.shared.connected.load(Ordering::SeqCst);
        let limit = if connected {
            self.shared.open_limit
        } else {
            Some(self.shared.limit)
        };
        if limit.is_some_and(|l| queue.len() >= l) {
            return Err(Error::BufferFull);
        }
        queue.push_back(Outgoing { text, binary });
        drop(queue);
        self.shared.wake.notify_one();
        Ok(())
    }

    pub fn state(&self) -> watch::Receiver<State> {
        self.state.clone()
    }

    pub fn close(&self) {
        self.shared.close();
    }
}

impl<Out: Serialize> futures_util::Sink<Out> for Sender<Out> {
    type Error = Error;

    fn poll_ready(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        Poll::Ready(Ok(()))
    }

    fn start_send(self: Pin<&mut Self>, item: Out) -> Result<(), Error> {
        Sender::send(&self, &item)
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        Poll::Ready(Ok(()))
    }

    fn poll_close(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        self.shared.close();
        Poll::Ready(Ok(()))
    }
}

/// The receiving half: a [`Stream`] of messages.
pub struct Receiver<In> {
    rx: mpsc::Receiver<Result<In, Error>>,
    shared: Arc<Shared>,
    state: watch::Receiver<State>,
    handshake: HandshakeWatch,
    close: CloseWatch,
}

/// The watches that the connection task writes.
struct Watches {
    state: watch::Sender<State>,
    handshake: watch::Sender<Option<Arc<Handshake>>>,
    close: watch::Sender<Option<Close>>,
}

impl<In> Receiver<In> {
    /// The next message, or `None` when the client stopped.
    pub async fn recv(&mut self) -> Option<Result<In, Error>> {
        self.rx.recv().await
    }

    pub fn state(&self) -> watch::Receiver<State> {
        self.state.clone()
    }
}

impl<In> Stream for Receiver<In> {
    type Item = Result<In, Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.rx.poll_recv(cx)
    }
}

impl<In> Drop for Receiver<In> {
    fn drop(&mut self) {
        self.shared.close();
    }
}

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// The TLS connector of a client: the webpki roots plus the config's CAs.
#[cfg(feature = "tls")]
type Tls = Option<tokio_tungstenite::Connector>;
#[cfg(not(feature = "tls"))]
type Tls = ();

#[cfg(feature = "tls")]
fn tls(config: &Config) -> Result<Tls, Error> {
    use rustls::pki_types::CertificateDer;
    use rustls::pki_types::pem::PemObject;

    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    for pem in &config.ca_pem {
        for cert in CertificateDer::pem_slice_iter(pem) {
            let cert =
                cert.map_err(|e| Error::Connect(format!("a CA certificate does not read: {e}")))?;
            roots
                .add(cert)
                .map_err(|e| Error::Connect(format!("a CA certificate is not valid: {e}")))?;
        }
    }
    let provider = std::sync::Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let client = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| Error::Connect(e.to_string()))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Some(tokio_tungstenite::Connector::Rustls(
        std::sync::Arc::new(client),
    )))
}

#[cfg(not(feature = "tls"))]
fn tls(config: &Config) -> Result<Tls, Error> {
    if config.url.starts_with("wss:") || !config.ca_pem.is_empty() {
        return Err(Error::Connect(
            "wss:// needs the `tls` feature of gna-runtime".into(),
        ));
    }
    Ok(())
}

async fn open(config: &Config, tls: &Tls) -> Result<(Ws, Handshake), Error> {
    let auth = match &config.auth {
        Some(hook) => (hook.0)().await.map_err(|e| {
            if e.stop {
                Error::AuthStopped(e.message)
            } else {
                Error::Connect(format!("the auth hook failed: {}", e.message))
            }
        })?,
        None => Auth::default(),
    };
    let mut url = config.url.clone();
    for (i, (k, v)) in config.query.iter().chain(&auth.query).enumerate() {
        let sep = if i == 0 && !url.contains('?') {
            '?'
        } else {
            '&'
        };
        url.push(sep);
        url.push_str(&encode(k));
        url.push('=');
        url.push_str(&encode(v));
    }
    // Follow a few redirects, as a server that sends a client to the
    // replica that owns a resource does (HTTP 307).
    for _ in 0..4 {
        tracing::debug!(target: "gna_runtime", url = %redact(&url), "connecting");
        match handshake(config, tls, &auth, &url).await? {
            Opened::Done(ws, handshake) => return Ok((*ws, handshake)),
            Opened::Redirect(location) => {
                url = resolve(&url, &location);
                tracing::info!(target: "gna_runtime", url = %redact(&url), "redirected");
            }
        }
    }
    Err(Error::Connect("too many redirects".into()))
}

enum Opened {
    Done(Box<Ws>, Handshake),
    Redirect(String),
}

async fn handshake(config: &Config, tls: &Tls, auth: &Auth, url: &str) -> Result<Opened, Error> {
    let mut request = url
        .into_client_request()
        .map_err(|e| Error::Connect(e.to_string()))?;
    for (k, v) in config.headers.iter().chain(&auth.headers) {
        let name =
            HeaderName::from_bytes(k.as_bytes()).map_err(|e| Error::Connect(e.to_string()))?;
        let value = HeaderValue::from_str(v).map_err(|e| Error::Connect(e.to_string()))?;
        request.headers_mut().append(name, value);
    }
    let protocols: Vec<&str> = config
        .protocols
        .iter()
        .chain(&auth.protocols)
        .map(String::as_str)
        .collect();
    if !protocols.is_empty() {
        let value = HeaderValue::from_str(&protocols.join(", "))
            .map_err(|e| Error::Connect(e.to_string()))?;
        request
            .headers_mut()
            .insert("sec-websocket-protocol", value);
    }
    #[cfg(feature = "tls")]
    let connected =
        tokio_tungstenite::connect_async_tls_with_config(request, None, false, tls.clone()).await;
    #[cfg(not(feature = "tls"))]
    let connected = {
        let () = tls;
        tokio_tungstenite::connect_async(request).await
    };
    match connected {
        Ok((ws, response)) => {
            let headers = response
                .headers()
                .iter()
                .map(|(k, v)| (k.as_str().to_owned(), v.to_str().unwrap_or("").to_owned()))
                .collect::<Vec<_>>();
            let protocol = response
                .headers()
                .get("sec-websocket-protocol")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            Ok(Opened::Done(Box::new(ws), Handshake { headers, protocol }))
        }
        Err(tungstenite::Error::Http(response)) if response.status().is_redirection() => {
            match response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
            {
                Some(location) => Ok(Opened::Redirect(location.to_owned())),
                None => Err(Error::Connect(format!(
                    "HTTP {} with no Location",
                    response.status()
                ))),
            }
        }
        Err(tungstenite::Error::Http(response)) if response.status().is_client_error() => {
            Err(Error::Refused {
                status: response.status().as_u16(),
            })
        }
        Err(e) => Err(Error::Connect(e.to_string())),
    }
}

/// A redirect target: absolute, or a path on the same server.
fn resolve(base: &str, location: &str) -> String {
    if location.contains("://") {
        return location.to_owned();
    }
    let scheme_end = base.find("://").map(|i| i + 3).unwrap_or(0);
    let host_end = base[scheme_end..]
        .find('/')
        .map(|i| scheme_end + i)
        .unwrap_or(base.len());
    let host_end = base[scheme_end..host_end]
        .find('?')
        .map(|i| scheme_end + i)
        .unwrap_or(host_end);
    format!("{}/{}", &base[..host_end], location.trim_start_matches('/'))
}

/// Standard base64 with padding.
fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Percent-encode a path segment or a query component. The generated
/// clients put channel parameters in the URL with it.
pub fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

type First = Option<oneshot::Sender<Result<(), Error>>>;

async fn run<In: DeserializeOwned + Send + 'static>(
    config: Config,
    shared: Arc<Shared>,
    inbound: mpsc::Sender<Result<In, Error>>,
    watches: Watches,
    first: oneshot::Sender<Result<(), Error>>,
) {
    let state = &watches.state;
    let mut first: First = Some(first);
    let tls = match tls(&config) {
        Ok(tls) => tls,
        Err(e) => {
            finish(&shared, state, &inbound, &mut first, e).await;
            return;
        }
    };
    let mut random = Random::new();
    let mut attempt: u32 = 0;
    let mut refusals: u32 = 0;
    // A message that did not fit in a full receiver; it goes first on the
    // next connection (`reconnect_when_inbound_full`).
    let mut overflow: Option<Result<In, Error>> = None;
    loop {
        let (ws, handshake) = match open(&config, &tls).await {
            Ok(opened) => opened,
            Err(e) => {
                tracing::warn!(target: "gna_runtime", error = %e, "connection failed");
                let refused = matches!(e, Error::Refused { .. });
                refusals = if refused { refusals + 1 } else { 0 };
                let stop = (refused && refusals >= config.max_refusals.max(1))
                    || matches!(e, Error::AuthStopped(_));
                if stop || (first.is_some() && !config.retry_first_connect) {
                    finish(&shared, state, &inbound, &mut first, e).await;
                    return;
                }
                attempt += 1;
                if !wait(
                    &config,
                    &shared,
                    state,
                    &inbound,
                    &mut first,
                    attempt,
                    &mut random,
                )
                .await
                {
                    return;
                }
                continue;
            }
        };
        attempt = 0;
        refusals = 0;
        let is_first = first.is_some();
        let opening: Vec<String> = config
            .on_open
            .as_ref()
            .map(|hook| (hook.0)(&handshake))
            .unwrap_or_default()
            .iter()
            .map(|v| v.to_string())
            .collect();
        let _ = watches.handshake.send(Some(Arc::new(handshake)));
        if !config.replay && !is_first {
            // No message crosses a reconnect: drop and count what waited.
            let mut queue = shared.queue.lock().unwrap();
            shared
                .dropped_outbound
                .fetch_add(queue.len() as u64, Ordering::SeqCst);
            queue.clear();
        }
        shared.connected.store(true, Ordering::SeqCst);
        let _ = state.send(State::Open);
        tracing::info!(target: "gna_runtime", url = %redact(&config.url), "connected");
        if let Some(first) = first.take() {
            let _ = first.send(Ok(()));
        }
        let close = session(ws, opening, &config, &shared, &inbound, &mut overflow).await;
        shared.connected.store(false, Ordering::SeqCst);
        if let Some(close) = &close {
            let _ = watches.close.send(Some(close.clone()));
        }
        match &close {
            Some(c) => {
                tracing::info!(target: "gna_runtime", code = c.code, reason = %c.reason, "the server closed the connection")
            }
            None => tracing::info!(target: "gna_runtime", "the connection was lost"),
        }
        if shared.closed.load(Ordering::SeqCst) {
            let _ = state.send(State::Closed);
            return;
        }
        if let Some(close) = close
            && config.stop_on_close.contains(&close.code)
        {
            let error = Error::ClosedByServer {
                code: close.code,
                reason: close.reason,
            };
            finish(&shared, state, &inbound, &mut first, error).await;
            return;
        }
        attempt += 1;
        if !wait(
            &config,
            &shared,
            state,
            &inbound,
            &mut first,
            attempt,
            &mut random,
        )
        .await
        {
            return;
        }
    }
}

/// Wait before reconnect attempt `attempt`. False when the client stops.
async fn wait<In>(
    config: &Config,
    shared: &Shared,
    state: &watch::Sender<State>,
    inbound: &mpsc::Sender<Result<In, Error>>,
    first: &mut First,
    attempt: u32,
    random: &mut Random,
) -> bool {
    if let Some(max) = config.max_attempts
        && attempt > max
    {
        finish(
            shared,
            state,
            inbound,
            first,
            Error::GaveUp { attempts: max },
        )
        .await;
        return false;
    }
    let _ = state.send(State::Reconnecting { attempt });
    let delay = config.backoff.delay(attempt, random.next());
    tracing::info!(
        target: "gna_runtime",
        attempt,
        delay_ms = delay.as_millis() as u64,
        "reconnecting"
    );
    tokio::select! {
        () = tokio::time::sleep(delay) => {}
        () = shared.shutdown.notified() => {}
    }
    if shared.closed.load(Ordering::SeqCst) {
        let _ = state.send(State::Closed);
        if let Some(first) = first.take() {
            let _ = first.send(Err(Error::Closed));
        }
        return false;
    }
    let _ = state.send(State::Connecting);
    true
}

/// Stop the client with an error: `connect` gets it while the first
/// connection is not made yet, else the receiver does.
async fn finish<In>(
    shared: &Shared,
    state: &watch::Sender<State>,
    inbound: &mpsc::Sender<Result<In, Error>>,
    first: &mut First,
    error: Error,
) {
    shared.closed.store(true, Ordering::SeqCst);
    let _ = state.send(State::Closed);
    tracing::error!(target: "gna_runtime", error = %error, "the client stopped");
    match first.take() {
        Some(first) => {
            let _ = first.send(Err(error));
        }
        None => {
            let _ = inbound.send(Err(error)).await;
        }
    }
}

/// One open connection, until it ends.
async fn session<In: DeserializeOwned>(
    ws: Ws,
    opening: Vec<String>,
    config: &Config,
    shared: &Shared,
    inbound: &mpsc::Sender<Result<In, Error>>,
    overflow: &mut Option<Result<In, Error>>,
) -> Option<Close> {
    let (mut sink, mut stream) = ws.split();
    // The message that did not fit last time: wait for room before reading.
    if let Some(item) = overflow.take() {
        let _ = inbound.send(item).await;
    }
    // The on-open messages go first, before those that wait.
    for text in opening {
        if sink.send(Message::text(text)).await.is_err() {
            return None;
        }
    }
    let mut last_seen = Instant::now();
    let mut ticker = config.heartbeat.map(|h| tokio::time::interval(h.interval));
    if let Some(t) = &mut ticker {
        t.reset();
    }
    loop {
        // Send what waits, in order.
        loop {
            let next = shared.queue.lock().unwrap().pop_front();
            let Some(out) = next else { break };
            if sink.send(out.message()).await.is_err() {
                shared.queue.lock().unwrap().push_front(out);
                return None;
            }
        }
        let tick = async {
            match &mut ticker {
                Some(t) => {
                    t.tick().await;
                }
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = shared.wake.notified() => {}
            () = shared.shutdown.notified() => {
                // Send what waits before the close frame.
                loop {
                    let next = shared.queue.lock().unwrap().pop_front();
                    let Some(out) = next else { break };
                    if sink.send(out.message()).await.is_err() {
                        return None;
                    }
                }
                let _ = sink.send(Message::Close(None)).await;
                return None;
            }
            () = tick => {
                let heartbeat = config.heartbeat.expect("a ticker means a heartbeat");
                if last_seen.elapsed() > heartbeat.interval + heartbeat.timeout {
                    return None;
                }
                if sink.send(Message::Ping(Vec::new().into())).await.is_err() {
                    return None;
                }
            }
            next = stream.next() => {
                last_seen = Instant::now();
                match next {
                    Some(Ok(Message::Text(text))) => {
                        let item = serde_json::from_str::<In>(&text).map_err(|e| Error::Decode(e.to_string()));
                        if let Some(item) = deliver(inbound, item, config, shared, &mut sink).await {
                            *overflow = Some(item);
                            return None;
                        }
                    }
                    Some(Ok(Message::Binary(bytes))) => {
                        let item = serde_json::from_slice::<In>(&bytes).map_err(|e| Error::Decode(e.to_string()));
                        if let Some(item) = deliver(inbound, item, config, shared, &mut sink).await {
                            *overflow = Some(item);
                            return None;
                        }
                    }
                    Some(Ok(Message::Close(frame))) => {
                        return frame.map(|f| Close {
                            code: u16::from(f.code),
                            reason: f.reason.to_string(),
                        });
                    }
                    None | Some(Err(_)) => return None,
                    Some(Ok(_)) => {}
                }
            }
        }
    }
}

/// Give an inbound message to the receiver: wait for room; or, when it is
/// full, drop and count the message (`drop_inbound_when_full`), or close the
/// connection and give the message back to go first on the next one
/// (`reconnect_when_inbound_full`). `Some` when the session must end.
async fn deliver<In>(
    inbound: &mpsc::Sender<Result<In, Error>>,
    item: Result<In, Error>,
    config: &Config,
    shared: &Shared,
    sink: &mut WsSink,
) -> Option<Result<In, Error>> {
    if config.skip_undecodable && item.is_err() {
        shared.undecodable.fetch_add(1, Ordering::SeqCst);
        return None;
    }
    if !config.drop_inbound_when_full && !config.reconnect_when_inbound_full {
        let _ = inbound.send(item).await;
        return None;
    }
    match inbound.try_send(item) {
        Ok(()) | Err(mpsc::error::TrySendError::Closed(_)) => None,
        Err(mpsc::error::TrySendError::Full(item)) if config.reconnect_when_inbound_full => {
            tracing::info!(target: "gna_runtime", "the receiver is full: reconnecting");
            let _ = sink.send(Message::Close(None)).await;
            Some(item)
        }
        Err(mpsc::error::TrySendError::Full(_)) => {
            shared.dropped_inbound.fetch_add(1, Ordering::SeqCst);
            None
        }
    }
}

type WsSink = futures_util::stream::SplitSink<Ws, Message>;

/// A URL for a log: each query value is replaced by `***`, so a token or a
/// ticket never reaches the logs.
pub fn redact(url: &str) -> String {
    let Some((base, query)) = url.split_once('?') else {
        return url.to_owned();
    };
    let pairs: Vec<String> = query
        .split('&')
        .map(|pair| match pair.split_once('=') {
            Some((k, _)) => format!("{k}=***"),
            None => pair.to_owned(),
        })
        .collect();
    format!("{base}?{}", pairs.join("&"))
}

/// A small random number source for jitter (xorshift).
struct Random(u64);

impl Random {
    fn new() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15);
        Self(seed | 1)
    }

    /// A value in 0..1.
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_to_its_cap_with_jitter() {
        let b = Backoff {
            initial: Duration::from_millis(100),
            max: Duration::from_millis(1000),
            factor: 2.0,
        };
        assert_eq!(b.delay(1, 1.0), Duration::from_millis(100));
        assert_eq!(b.delay(3, 1.0), Duration::from_millis(400));
        assert_eq!(b.delay(10, 1.0), Duration::from_millis(1000));
        assert_eq!(b.delay(3, 0.0), Duration::from_millis(200));
    }

    #[test]
    fn random_values_are_in_range() {
        let mut r = Random::new();
        for _ in 0..1000 {
            let v = r.next();
            assert!((0.0..1.0).contains(&v));
        }
    }

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64(b"robin:pw"), "cm9iaW46cHc=");
        assert_eq!(base64(b"ab"), "YWI=");
        assert_eq!(base64(b"abc"), "YWJj");
    }

    #[test]
    fn query_values_are_encoded() {
        assert_eq!(encode("a b&c"), "a%20b%26c");
    }
}
