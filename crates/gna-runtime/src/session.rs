//! The connection task: connect, run one session, reconnect.

use serde::de::DeserializeOwned;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tokio::sync::{mpsc, oneshot, watch};

use super::client::*;
use super::config::*;
use super::error::*;
use super::transport::{self, Conn, ConnSink, Opened, Tls, handshake, tls};
use super::url::*;
use super::{Frame, Incoming};

pub(super) async fn open(config: &Config, tls: &Tls) -> Result<(Conn, Handshake), Error> {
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
            Opened::Done(conn, handshake) => return Ok((conn, handshake)),
            Opened::Redirect(location) => {
                url = resolve(&url, &location);
                tracing::info!(target: "gna_runtime", url = %redact(&url), "redirected");
            }
        }
    }
    Err(Error::Connect("too many redirects".into()))
}

/// A redirect target: absolute, or a path on the same server.
pub(super) fn resolve(base: &str, location: &str) -> String {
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

pub(super) type First = Option<oneshot::Sender<Result<(), Error>>>;

pub(super) async fn run<In: DeserializeOwned + Send + 'static>(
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
            drop(queue);
            // The requests among them are lost too.
            shared.fail_requests(false, || Error::ConnectionLost);
        }
        shared.connected.store(true, Ordering::SeqCst);
        let _ = state.send(State::Open);
        tracing::info!(target: "gna_runtime", url = %redact(&config.url), "connected");
        if let Some(first) = first.take() {
            let _ = first.send(Ok(()));
        }
        let ended = session(ws, opening, &config, &shared, &inbound, &mut overflow).await;
        shared.connected.store(false, Ordering::SeqCst);
        // The reply to a request that went out is lost with the connection
        // (GNA-T-0082). One that still waits in the queue goes out after
        // the reconnect.
        shared.fail_requests(true, || Error::ConnectionLost);
        // Each end of a session logs its cause (GNA-T-0052).
        let close = match ended {
            Ended::Stop(error) => {
                finish(&shared, state, &inbound, &mut first, error).await;
                return;
            }
            Ended::Closed(Some(close)) => {
                tracing::info!(target: "gna_runtime", code = close.code, reason = %close.reason, "the server closed the connection");
                let _ = watches.close.send(Some(close.clone()));
                Some(close)
            }
            Ended::Closed(None) => {
                tracing::info!(target: "gna_runtime", cause = "a close frame with no code", "the connection ended");
                None
            }
            Ended::Lost(cause) => {
                tracing::info!(target: "gna_runtime", cause, "the connection ended");
                None
            }
            Ended::Failed(error) => {
                tracing::warn!(target: "gna_runtime", cause = "a read failed", error = %error, "the connection ended");
                // The caller gets the error; the client reconnects.
                let _ = inbound.send(Err(Error::Read(error))).await;
                None
            }
        };
        if shared.closed.load(Ordering::SeqCst) {
            let _ = state.send(State::Closed);
            return;
        }
        // No let chains in the runtime: a host crate of edition 2021 copies
        // it (GNA-T-0075).
        if let Some(close) = close
            .as_ref()
            .filter(|c| config.end_on_close.contains(&c.code))
        {
            // A clean end: the receiver gives `None` once it is empty.
            shared.closed.store(true, Ordering::SeqCst);
            let _ = state.send(State::Closed);
            tracing::info!(target: "gna_runtime", code = close.code, "the stream ended");
            return;
        }
        if let Some(close) = close.filter(|c| config.stop_on_close.contains(&c.code)) {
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
pub(super) async fn wait<In>(
    config: &Config,
    shared: &Shared,
    state: &watch::Sender<State>,
    inbound: &mpsc::Sender<Result<In, Error>>,
    first: &mut First,
    attempt: u32,
    random: &mut Random,
) -> bool {
    if let Some(max) = config.max_attempts.filter(|max| attempt > *max) {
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
        () = transport::sleep(delay) => {}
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
pub(super) async fn finish<In>(
    shared: &Shared,
    state: &watch::Sender<State>,
    inbound: &mpsc::Sender<Result<In, Error>>,
    first: &mut First,
    error: Error,
) {
    shared.closed.store(true, Ordering::SeqCst);
    let _ = state.send(State::Closed);
    shared.fail_requests(false, || Error::Closed);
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

/// How a session ended.
pub(super) enum Ended {
    /// The server closed, with its close frame (`None`: a frame with no
    /// code). Reconnect, unless a rule says stop.
    Closed(Option<Close>),
    /// The connection ended for this cause; reconnect.
    Lost(&'static str),
    /// A read failed; give the error to the caller, then reconnect.
    Failed(String),
    /// An error that stops the client.
    Stop(Error),
}

/// One open connection, until it ends.
pub(super) async fn session<In: DeserializeOwned>(
    ws: Conn,
    opening: Vec<String>,
    config: &Config,
    shared: &Shared,
    inbound: &mpsc::Sender<Result<In, Error>>,
    overflow: &mut Option<Result<In, Error>>,
) -> Ended {
    let (mut sink, mut stream) = ws.split();
    // The message that did not fit last time: wait for room before reading.
    if let Some(item) = overflow.take() {
        let _ = inbound.send(item).await;
    }
    // The on-open messages go first, before those that wait.
    for text in opening {
        if sink.send(Frame::Text(text)).await.is_err() {
            return Ended::Lost("a send failed");
        }
    }
    // A browser cannot send pings: no heartbeat there.
    let heartbeat = if transport::PINGS {
        config.heartbeat
    } else {
        None
    };
    let mut last_seen = transport::Instant::now();
    let mut ticker = heartbeat.map(|h| transport::Ticker::new(h.interval));
    loop {
        // Send what waits, in order.
        loop {
            let next = shared.queue.lock().unwrap().pop_front();
            let Some(out) = next else { break };
            if sink.send(out.frame()).await.is_err() {
                shared.queue.lock().unwrap().push_front(out);
                return Ended::Lost("a send failed");
            }
            if let Some(key) = &out.request {
                shared.sent(key);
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
                // Send what waits before the close frame, within
                // `close_timeout`: a peer that does not read must not hold
                // the client (GNA-T-0054).
                let goodbye = async {
                    loop {
                        let next = shared.queue.lock().unwrap().pop_front();
                        let Some(out) = next else { break };
                        if sink.send(out.frame()).await.is_err() {
                            return;
                        }
                    }
                    let _ = sink.send(Frame::Close).await;
                };
                tokio::select! {
                    () = goodbye => {}
                    () = transport::sleep(config.close_timeout) => {
                        tracing::info!(target: "gna_runtime", "the close frame did not go out in time; dropping the connection");
                    }
                }
                return Ended::Lost("the client closed");
            }
            () = tick => {
                let heartbeat = heartbeat.expect("a ticker means a heartbeat");
                if last_seen.elapsed() > heartbeat.interval + heartbeat.timeout {
                    return Ended::Lost("no answer to the heartbeat");
                }
                if sink.send(Frame::Ping).await.is_err() {
                    return Ended::Lost("a send failed");
                }
            }
            next = stream.next() => {
                last_seen = transport::Instant::now();
                match next {
                    Some(Incoming::Text(text)) => {
                        if shared.take_reply(text.as_bytes()) {
                            continue;
                        }
                        let item = serde_json::from_str::<In>(&text).map_err(|e| Error::Decode(e.to_string()));
                        if let Some(item) = deliver(inbound, item, config, shared, &mut sink).await {
                            *overflow = Some(item);
                            return Ended::Lost("the receiver is full");
                        }
                    }
                    Some(Incoming::Binary(bytes)) => {
                        if shared.take_reply(&bytes) {
                            continue;
                        }
                        let item = serde_json::from_slice::<In>(&bytes).map_err(|e| Error::Decode(e.to_string()));
                        if let Some(item) = deliver(inbound, item, config, shared, &mut sink).await {
                            *overflow = Some(item);
                            return Ended::Lost("the receiver is full");
                        }
                    }
                    Some(Incoming::Close(close)) => return Ended::Closed(close),
                    None => return Ended::Lost("the connection dropped"),
                    Some(Incoming::Failed(error)) => return Ended::Failed(error),
                    Some(Incoming::Other) => {}
                    Some(Incoming::TooLarge(details)) => {
                        return Ended::Stop(Error::MessageTooLarge(details));
                    }
                }
            }
        }
    }
}

/// Give an inbound message to the receiver: wait for room; or, when it is
/// full, drop and count the message (`drop_inbound_when_full`), or close the
/// connection and give the message back to go first on the next one
/// (`reconnect_when_inbound_full`). `Some` when the session must end.
pub(super) async fn deliver<In>(
    inbound: &mpsc::Sender<Result<In, Error>>,
    item: Result<In, Error>,
    config: &Config,
    shared: &Shared,
    sink: &mut ConnSink,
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
            let _ = sink.send(Frame::Close).await;
            Some(item)
        }
        Err(mpsc::error::TrySendError::Full(_)) => {
            shared.dropped_inbound.fetch_add(1, Ordering::SeqCst);
            None
        }
    }
}

/// A small random number source for jitter (xorshift).
pub(super) struct Random(u64);

impl Random {
    pub(super) fn new() -> Self {
        Self(transport::seed() | 1)
    }

    /// A value in 0..1.
    pub(super) fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}
