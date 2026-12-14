//! How to connect: `Config` and its parts.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

use super::url::*;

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
    /// How long `close` may take to send what waits and the close frame to
    /// a peer that does not read. 5 s by default (GNA-T-0054).
    pub close_timeout: Duration,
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
    /// Close codes from the server that end the client with no error:
    /// `recv` gives `None`, as for a stream that ends on purpose
    /// (GNA-T-0053). A code here wins over `stop_on_close`.
    pub end_on_close: Vec<u16>,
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
    /// The largest message to accept, in bytes. `None`: the document's
    /// value, else [`DEFAULT_MAX_MESSAGE_BYTES`] (64 MiB). A value set here
    /// wins over the document's (GNA-T-0067). A larger message stops the
    /// client with [`Error::MessageTooLarge`]: it is not a fault that a
    /// reconnect mends (GNA-T-0051). Ignored on wasm32, where the browser
    /// sets the limit.
    pub max_message_bytes: Option<usize>,
    /// How long a request waits for its reply (30 s by default). A call can
    /// give its own (GNA-T-0082).
    pub request_timeout: Duration,
}

/// The default of [`Config::max_message_bytes`]: 64 MiB.
pub const DEFAULT_MAX_MESSAGE_BYTES: usize = 64 << 20;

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
            close_timeout: Duration::from_secs(5),
            send_buffer: 100,
            max_attempts: None,
            ca_pem: Vec::new(),
            protocols: Vec::new(),
            on_open: None,
            auth: None,
            stop_on_close: Vec::new(),
            end_on_close: Vec::new(),
            max_refusals: 1,
            retry_first_connect: false,
            replay: true,
            open_queue_limit: None,
            drop_inbound_when_full: false,
            reconnect_when_inbound_full: false,
            inbound_capacity: 256,
            skip_undecodable: false,
            max_message_bytes: None,
            request_timeout: Duration::from_secs(30),
        }
    }

    /// How long a request waits for its reply (30 s by default).
    pub fn request_timeout(mut self, timeout: Duration) -> Self {
        self.request_timeout = timeout;
        self
    }

    /// The largest message to accept, in bytes (64 MiB by default). It wins
    /// over the document's value.
    pub fn max_message_bytes(mut self, bytes: usize) -> Self {
        self.max_message_bytes = Some(bytes.max(1));
        self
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

    /// How long `close` may take with a peer that does not read.
    pub fn close_timeout(mut self, timeout: Duration) -> Self {
        self.close_timeout = timeout;
        self
    }

    /// End the client with no error when the server closes with one of
    /// these codes.
    pub fn end_on_close(mut self, codes: impl IntoIterator<Item = u16>) -> Self {
        self.end_on_close.extend(codes);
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
