//! The client: its sending and receiving halves, and what they share.

use futures_util::Stream;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::VecDeque;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::sync::{Notify, mpsc, oneshot, watch};

use super::Frame;
use super::config::*;
use super::error::*;
use super::requests::*;
use super::session::*;
use super::transport::{self};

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

pub(super) struct Shared {
    pub(super) queue: Mutex<VecDeque<Outgoing>>,
    pub(super) limit: usize,
    pub(super) open_limit: Option<usize>,
    pub(super) dropped_outbound: std::sync::atomic::AtomicU64,
    pub(super) dropped_inbound: std::sync::atomic::AtomicU64,
    pub(super) undecodable: std::sync::atomic::AtomicU64,
    pub(super) connected: AtomicBool,
    pub(super) closed: AtomicBool,
    pub(super) wake: Notify,
    pub(super) shutdown: Notify,
    pub(super) late_replies: std::sync::atomic::AtomicU64,
    pub(super) requests: Mutex<Requests>,
    pub(super) request_timeout: Duration,
    pub(super) seed: u64,
}

/// A message that waits to go out, as JSON text, in a text or a binary
/// frame.
#[derive(Debug, Clone)]
pub(super) struct Outgoing {
    pub(super) text: String,
    pub(super) binary: bool,
    /// The correlation ID of a request, to mark it sent.
    pub(super) request: Option<String>,
}

impl Outgoing {
    pub(super) fn frame(&self) -> Frame {
        if self.binary {
            Frame::Binary(self.text.clone().into_bytes())
        } else {
            Frame::Text(self.text.clone())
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
    /// Replies that came after their request timed out or was dropped. They
    /// go to the receiver.
    pub late_replies: u64,
}

impl Shared {
    pub(super) fn dropped(&self) -> Dropped {
        Dropped {
            outbound: self.dropped_outbound.load(Ordering::SeqCst),
            inbound: self.dropped_inbound.load(Ordering::SeqCst),
            undecodable: self.undecodable.load(Ordering::SeqCst),
            late_replies: self.late_replies.load(Ordering::SeqCst),
        }
    }

    pub(super) fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.shutdown.notify_one();
        self.fail_requests(false, || Error::Closed);
    }
}

/// A connection that sends `Out` and receives `In`.
pub struct Client<In, Out> {
    pub(super) sender: Sender<Out>,
    pub(super) receiver: Receiver<In>,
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
            late_replies: Default::default(),
            requests: Mutex::new(Requests::default()),
            request_timeout: config.request_timeout,
            seed: transport::seed(),
        });
        let (inbound_tx, inbound_rx) = mpsc::channel(config.inbound_capacity.max(1));
        let (state_tx, state_rx) = watch::channel(State::Connecting);
        let (handshake_tx, handshake_rx) = watch::channel(None);
        let (close_tx, close_rx) = watch::channel(None);
        let (first_tx, first_rx) = oneshot::channel();
        transport::spawn(run::<In>(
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
    pub fn try_send(&self, message: Out) -> Result<(), (Error, Box<Out>)> {
        self.sender.try_send(message)
    }

    /// Send only when connected, in a binary frame. See [`Sender::try_send_binary`].
    pub fn try_send_binary(&self, message: Out) -> Result<(), (Error, Box<Out>)> {
        self.sender.try_send_binary(message)
    }

    /// Counts of dropped messages. See [`Sender::dropped`].
    pub fn dropped(&self) -> Dropped {
        self.sender.dropped()
    }

    /// Send a request whose reply comes in order. See
    /// [`Sender::request_in_order`].
    pub async fn request_in_order(
        &self,
        message: Value,
        replies: &InOrder,
        timeout: Option<Duration>,
    ) -> Result<Value, Error> {
        self.sender
            .request_in_order(message, replies, timeout)
            .await
    }

    /// Send a request and wait for its reply. See [`Sender::request`].
    pub async fn request(
        &self,
        message: Value,
        correlation: &Correlation,
        timeout: Option<Duration>,
    ) -> Result<Value, Error> {
        self.sender.request(message, correlation, timeout).await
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
    pub(super) shared: Arc<Shared>,
    pub(super) state: watch::Receiver<State>,
    pub(super) _out: PhantomData<fn(Out)>,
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
    /// can send it another way. The message comes back in a `Box`: the
    /// `Result` then has the size of a pointer, not of the largest message.
    pub fn try_send(&self, message: Out) -> Result<(), (Error, Box<Out>)> {
        self.try_send_frame(message, false)
    }

    /// [`Sender::try_send`] with the JSON in a binary frame.
    pub fn try_send_binary(&self, message: Out) -> Result<(), (Error, Box<Out>)> {
        self.try_send_frame(message, true)
    }

    fn try_send_frame(&self, message: Out, binary: bool) -> Result<(), (Error, Box<Out>)> {
        if !self.shared.connected.load(Ordering::SeqCst) {
            return Err((Error::NotConnected, Box::new(message)));
        }
        let text = match serde_json::to_string(&message) {
            Ok(text) => text,
            Err(e) => return Err((Error::Encode(e.to_string()), Box::new(message))),
        };
        self.send_text(text, binary)
            .map_err(|e| (e, Box::new(message)))
    }

    /// Messages dropped: outbound with `replay` off, inbound with
    /// `drop_inbound_when_full`, undecodable with `skip_undecodable`.
    pub fn dropped(&self) -> Dropped {
        self.shared.dropped()
    }

    pub(super) fn send_text(&self, text: String, binary: bool) -> Result<(), Error> {
        self.enqueue(text, binary, None)
    }

    pub(super) fn enqueue(
        &self,
        text: String,
        binary: bool,
        request: Option<String>,
    ) -> Result<(), Error> {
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
        queue.push_back(Outgoing {
            text,
            binary,
            request,
        });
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
    pub(super) rx: mpsc::Receiver<Result<In, Error>>,
    pub(super) shared: Arc<Shared>,
    pub(super) state: watch::Receiver<State>,
    pub(super) handshake: HandshakeWatch,
    pub(super) close: CloseWatch,
}

/// The watches that the connection task writes.
pub(super) struct Watches {
    pub(super) state: watch::Sender<State>,
    pub(super) handshake: watch::Sender<Option<Arc<Handshake>>>,
    pub(super) close: watch::Sender<Option<Close>>,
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
