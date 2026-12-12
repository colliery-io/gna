//! The wasm32 transport: the browser's WebSocket (GNA-T-0039).
//!
//! A browser does TLS and redirects itself, and it cannot set handshake
//! headers, send pings, or show the handshake status or response headers.
//! So: handshake headers fail the connect (use the query or a subprotocol),
//! the heartbeat and `ca_pem` are ignored, and a refused handshake is a
//! failed attempt like any other.

use std::future::Future;
use std::rc::Rc;
use std::time::Duration;

use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures_util::StreamExt;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{BinaryType, CloseEvent, MessageEvent, WebSocket};

use crate::{Auth, Close, Config, Error, Frame, Handshake, Incoming, redact};

/// A browser cannot send pings.
pub(crate) const PINGS: bool = false;

pub(crate) fn spawn(future: impl Future<Output = ()> + 'static) {
    wasm_bindgen_futures::spawn_local(future);
}

pub(crate) async fn sleep(delay: Duration) {
    gloo_timers::future::sleep(delay).await;
}

/// A point in time, from `Date.now()` (`std::time::Instant` panics on
/// wasm32-unknown-unknown).
#[derive(Clone, Copy)]
pub(crate) struct Instant(f64);

impl Instant {
    pub(crate) fn now() -> Self {
        Self(js_sys::Date::now())
    }

    pub(crate) fn elapsed(&self) -> Duration {
        Duration::from_secs_f64(((js_sys::Date::now() - self.0) / 1000.0).max(0.0))
    }
}

/// A tick each `period`; the first one after a full period.
pub(crate) struct Ticker(Duration);

impl Ticker {
    pub(crate) fn new(period: Duration) -> Self {
        Self(period)
    }

    pub(crate) async fn tick(&mut self) {
        sleep(self.0).await;
    }
}

/// A seed for the jitter.
pub(crate) fn seed() -> u64 {
    (js_sys::Math::random() * (1u64 << 53) as f64) as u64
}

/// The browser does TLS; there is nothing to set up.
pub(crate) struct Tls;

pub(crate) fn tls(_config: &Config) -> Result<Tls, Error> {
    Ok(Tls)
}

pub(crate) enum Opened {
    Done(Conn, Handshake),
    // The browser follows redirects itself.
    #[allow(dead_code)]
    Redirect(String),
}

enum Event {
    Open,
    Frame(Incoming),
    Closed(Option<Close>),
}

/// The socket and its handlers. The last owner closes the socket.
struct Socket {
    ws: WebSocket,
    _on_open: Closure<dyn FnMut()>,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
    _on_close: Closure<dyn FnMut(CloseEvent)>,
    _on_error: Closure<dyn FnMut()>,
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.ws.set_onopen(None);
        self.ws.set_onmessage(None);
        self.ws.set_onclose(None);
        self.ws.set_onerror(None);
        let state = self.ws.ready_state();
        if state == WebSocket::CONNECTING || state == WebSocket::OPEN {
            let _ = self.ws.close();
        }
    }
}

pub(crate) async fn handshake(
    config: &Config,
    _tls: &Tls,
    auth: &Auth,
    url: &str,
) -> Result<Opened, Error> {
    if !config.headers.is_empty() || !auth.headers.is_empty() {
        return Err(Error::Connect(
            "a browser cannot set handshake headers: put the credential in the query or a subprotocol"
                .into(),
        ));
    }
    let protocols: Vec<&String> = config.protocols.iter().chain(&auth.protocols).collect();
    let ws = if protocols.is_empty() {
        WebSocket::new(url)
    } else {
        let list = js_sys::Array::new();
        for p in protocols {
            list.push(&wasm_bindgen::JsValue::from_str(p));
        }
        WebSocket::new_with_str_sequence(url, &list)
    }
    .map_err(|e| Error::Connect(format!("{e:?}")))?;
    ws.set_binary_type(BinaryType::Arraybuffer);
    let (tx, mut rx) = unbounded::<Event>();
    let socket = Rc::new(Socket {
        _on_open: handler_open(&ws, tx.clone()),
        _on_message: handler_message(&ws, tx.clone()),
        _on_close: handler_close(&ws, tx.clone()),
        _on_error: handler_error(&ws, tx),
        ws,
    });
    match rx.next().await {
        Some(Event::Open) => {
            let protocol = socket.ws.protocol();
            let handshake = Handshake {
                headers: Vec::new(),
                protocol: (!protocol.is_empty()).then_some(protocol),
            };
            Ok(Opened::Done(Conn { socket, events: rx }, handshake))
        }
        _ => Err(Error::Connect(format!("cannot connect to {}", redact(url)))),
    }
}

fn handler_open(ws: &WebSocket, tx: UnboundedSender<Event>) -> Closure<dyn FnMut()> {
    let f = Closure::<dyn FnMut()>::new(move || {
        let _ = tx.unbounded_send(Event::Open);
    });
    ws.set_onopen(Some(f.as_ref().unchecked_ref()));
    f
}

fn handler_message(ws: &WebSocket, tx: UnboundedSender<Event>) -> Closure<dyn FnMut(MessageEvent)> {
    let f = Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
        let data = e.data();
        let frame = if let Some(text) = data.as_string() {
            Incoming::Text(text)
        } else if let Ok(buffer) = data.dyn_into::<js_sys::ArrayBuffer>() {
            Incoming::Binary(js_sys::Uint8Array::new(&buffer).to_vec())
        } else {
            Incoming::Other
        };
        let _ = tx.unbounded_send(Event::Frame(frame));
    });
    ws.set_onmessage(Some(f.as_ref().unchecked_ref()));
    f
}

fn handler_close(ws: &WebSocket, tx: UnboundedSender<Event>) -> Closure<dyn FnMut(CloseEvent)> {
    let f = Closure::<dyn FnMut(CloseEvent)>::new(move |e: CloseEvent| {
        // 1006: the connection was lost with no close frame.
        let close = (e.code() != 1006).then(|| Close {
            code: e.code(),
            reason: e.reason(),
        });
        let _ = tx.unbounded_send(Event::Closed(close));
        tx.close_channel();
    });
    ws.set_onclose(Some(f.as_ref().unchecked_ref()));
    f
}

/// An error ends the connection: it comes only with an abnormal close
/// (1006, no close frame). Node 22 fires `error` and no `close` when a
/// handshake fails (GNA-T-0043).
fn handler_error(ws: &WebSocket, tx: UnboundedSender<Event>) -> Closure<dyn FnMut()> {
    let f = Closure::<dyn FnMut()>::new(move || {
        let _ = tx.unbounded_send(Event::Closed(None));
        tx.close_channel();
    });
    ws.set_onerror(Some(f.as_ref().unchecked_ref()));
    f
}

/// An open connection.
pub(crate) struct Conn {
    socket: Rc<Socket>,
    events: UnboundedReceiver<Event>,
}

impl Conn {
    pub(crate) fn split(self) -> (ConnSink, ConnStream) {
        (
            ConnSink(self.socket.clone()),
            ConnStream {
                _socket: self.socket,
                events: self.events,
            },
        )
    }
}

pub(crate) struct ConnSink(Rc<Socket>);

impl ConnSink {
    pub(crate) async fn send(&mut self, frame: Frame) -> Result<(), ()> {
        let ws = &self.0.ws;
        if ws.ready_state() != WebSocket::OPEN {
            return Err(());
        }
        match frame {
            Frame::Text(text) => ws.send_with_str(&text),
            Frame::Binary(bytes) => ws.send_with_u8_array(&bytes),
            // Not sent: `PINGS` is false, so no heartbeat asks for one.
            Frame::Ping => Ok(()),
            Frame::Close => ws.close(),
        }
        .map_err(|_| ())
    }
}

pub(crate) struct ConnStream {
    _socket: Rc<Socket>,
    events: UnboundedReceiver<Event>,
}

impl ConnStream {
    /// The next frame; `None` when the connection ends.
    pub(crate) async fn next(&mut self) -> Option<Incoming> {
        match self.events.next().await {
            Some(Event::Frame(frame)) => Some(frame),
            Some(Event::Closed(close)) => Some(Incoming::Close(close)),
            Some(Event::Open) => Some(Incoming::Other),
            None => None,
        }
    }
}
