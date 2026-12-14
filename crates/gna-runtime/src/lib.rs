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
//!
//! On wasm32 (a browser, or Node 22+) the runtime uses the global
//! WebSocket (GNA-T-0039). The API is the same, but a browser cannot set
//! handshake headers (they fail the connect: put a credential in the query
//! or a subprotocol), send pings (the heartbeat is ignored), or show the
//! handshake status and response headers (a refused handshake is a failed
//! attempt). The browser does TLS and redirects itself; `ca_pem` is ignored.

mod client;
mod config;
mod error;
mod requests;
mod session;
mod url;

// The transport: tokio-tungstenite natively, the browser's WebSocket on
// wasm32 (GNA-T-0039). Both give the same small interface.
#[cfg(not(target_arch = "wasm32"))]
#[path = "native.rs"]
mod transport;
#[cfg(target_arch = "wasm32")]
#[path = "browser.rs"]
mod transport;

pub use client::*;
pub use config::*;
pub use error::*;
pub use requests::*;
pub use url::*;

/// A frame to send.
pub(crate) enum Frame {
    Text(String),
    Binary(Vec<u8>),
    Ping,
    Close,
}

/// A frame that came in.
pub(crate) enum Incoming {
    Text(String),
    Binary(Vec<u8>),
    /// A close frame, with its code when it has one.
    Close(Option<Close>),
    /// A ping, a pong or another control frame.
    Other,
    /// A message over `max_message_bytes`, with the details. The browser
    /// transport has no limit of its own.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    TooLarge(String),
    /// A read failed for a reason other than a lost connection, such as a
    /// protocol error of the server.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Failed(String),
}

#[cfg(test)]
mod tests {
    use super::session::{Ended, Next, Random, after_session};
    use super::url::base64;
    use super::*;
    use std::time::Duration;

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
    fn http_bases_become_websocket_bases() {
        assert_eq!(ws_base("https://h/api"), "wss://h/api");
        assert_eq!(ws_base("http://h"), "ws://h");
        assert_eq!(ws_base("wss://h/v1"), "wss://h/v1");
        assert_eq!(ws_base("ws://h"), "ws://h");
    }

    #[test]
    fn query_values_are_encoded() {
        assert_eq!(encode("a b&c"), "a%20b%26c");
    }

    /// The rules of `after_session`, in order. The Python and TypeScript
    /// runtimes test the same table.
    #[test]
    fn what_follows_a_session() {
        let config = Config::new("ws://h")
            .end_on_close([1000, 4000])
            .stop_on_close([4000, 4401]);
        let close = |code| {
            Ended::Closed(Some(Close {
                code,
                reason: "r".into(),
            }))
        };
        let next = |ended, closed| match after_session(ended, &config, closed) {
            Next::Stop(Error::ClosedByServer { code, .. }) => format!("stop {code}"),
            Next::Stop(e) => format!("stop: {e}"),
            Next::Closed => "closed".to_owned(),
            Next::End { code } => format!("end {code}"),
            Next::Reconnect => "reconnect".to_owned(),
        };
        // 1. An error that a reconnect does not mend stops the client.
        let too_large = || Ended::Stop(Error::MessageTooLarge("big".into()));
        assert!(next(too_large(), false).starts_with("stop: "));
        assert!(next(too_large(), true).starts_with("stop: "));
        // 2. A client that the caller closed stays closed.
        assert_eq!(next(close(1000), true), "closed");
        assert_eq!(next(close(4401), true), "closed");
        assert_eq!(next(Ended::Lost("the client closed"), true), "closed");
        // 3. An end code ends the stream; it wins over a stop code.
        assert_eq!(next(close(1000), false), "end 1000");
        assert_eq!(next(close(4000), false), "end 4000");
        // 4. A stop code stops the client.
        assert_eq!(next(close(4401), false), "stop 4401");
        // 5. Anything else reconnects.
        assert_eq!(next(close(1011), false), "reconnect");
        assert_eq!(next(Ended::Closed(None), false), "reconnect");
        assert_eq!(
            next(Ended::Lost("the connection dropped"), false),
            "reconnect"
        );
        assert_eq!(next(Ended::Failed("bad frame".into()), false), "reconnect");
    }
}
