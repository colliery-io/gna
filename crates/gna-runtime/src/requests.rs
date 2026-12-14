//! Requests that wait for a reply (GNA-T-0082, GNA-A-0005).

use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::sync::oneshot;

use super::client::*;
use super::error::*;
use super::transport::{self};

/// The key of an in-order request in the send queue: `fifo#<id>`. A JSON
/// correlation ID never starts this way.
pub(super) const FIFO_KEY: &str = "fifo#";

/// An in-order request (GNA-T-0088). `tx` is `None` once it timed out or was
/// dropped after it went out: it keeps its place for its late reply.
pub(super) struct FifoWaiting {
    pub(super) id: u64,
    pub(super) tag: Option<String>,
    pub(super) values: Vec<Value>,
    pub(super) sent: bool,
    pub(super) tx: Option<oneshot::Sender<Result<Value, Error>>>,
}

/// How an in-order reply is known: the value of its tag property is one of
/// `values`. No tag: each inbound message is a reply (GNA-T-0088).
#[derive(Debug, Clone, PartialEq)]
pub struct InOrder {
    pub tag: Option<String>,
    pub values: Vec<Value>,
}

/// Requests that wait for their reply (GNA-T-0082). A reply is matched here,
/// before the inbound queue, so a full receiver does not hold it.
#[derive(Default)]
pub(super) struct Requests {
    /// In-order requests, oldest first.
    pub(super) fifo: VecDeque<FifoWaiting>,
    /// By the correlation ID, as JSON text.
    pub(super) waiting: HashMap<String, Waiting>,
    /// The IDs (and reply pointers) of requests that timed out or were
    /// dropped, to count a late reply. The newest 256.
    pub(super) expired: VecDeque<(String, String)>,
    pub(super) counter: u64,
}

pub(super) struct Waiting {
    /// The JSON pointer of the ID in the reply.
    pub(super) reply: String,
    /// The request went out on the current connection.
    pub(super) sent: bool,
    pub(super) tx: oneshot::Sender<Result<Value, Error>>,
}

/// Where a request and its reply hold the correlation ID: JSON pointers,
/// such as `/reqid` (GNA-T-0082).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Correlation {
    pub request: String,
    pub reply: String,
    /// A string ID (a UUID) when the client makes one; else an integer.
    pub string_id: bool,
}

impl Shared {
    /// Fail the waiting requests: all of them, or only those that went out.
    pub(super) fn fail_requests(&self, sent_only: bool, error: impl Fn() -> Error) {
        let mut requests = self.requests.lock().unwrap();
        let keys: Vec<String> = requests
            .waiting
            .iter()
            .filter(|(_, w)| !sent_only || w.sent)
            .map(|(k, _)| k.clone())
            .collect();
        for key in keys {
            if let Some(waiting) = requests.waiting.remove(&key) {
                let _ = waiting.tx.send(Err(error()));
            }
        }
        // In-order requests (GNA-T-0088): their replies are lost too.
        let fifo = std::mem::take(&mut requests.fifo);
        for waiting in fifo {
            if !sent_only || waiting.sent {
                if let Some(tx) = waiting.tx {
                    let _ = tx.send(Err(error()));
                }
            } else {
                requests.fifo.push_back(waiting);
            }
        }
    }

    /// Mark a request sent.
    pub(super) fn sent(&self, key: &str) {
        let mut requests = self.requests.lock().unwrap();
        if let Some(id) = key
            .strip_prefix(FIFO_KEY)
            .and_then(|id| id.parse::<u64>().ok())
        {
            if let Some(waiting) = requests.fifo.iter_mut().find(|w| w.id == id) {
                waiting.sent = true;
            }
            return;
        }
        if let Some(waiting) = requests.waiting.get_mut(key) {
            waiting.sent = true;
        }
    }

    /// Give an inbound message to its request, when it is a reply. True when
    /// it was; a late reply is counted and goes on to the receiver.
    pub(super) fn take_reply(&self, bytes: &[u8]) -> bool {
        let mut requests = self.requests.lock().unwrap();
        if requests.waiting.is_empty() && requests.expired.is_empty() && requests.fifo.is_empty() {
            return false;
        }
        let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
            return false;
        };
        // In order (GNA-T-0088): a message of a reply type answers the
        // oldest request. A request that timed out keeps its place, so its
        // late reply goes to the receiver and not to the next request.
        let answers = requests.fifo.front().is_some_and(|front| match &front.tag {
            None => true,
            Some(tag) => value.get(tag).is_some_and(|v| front.values.contains(v)),
        });
        if answers {
            let front = requests.fifo.pop_front().expect("a front");
            match front.tx {
                Some(tx) => {
                    let _ = tx.send(Ok(value));
                    return true;
                }
                None => {
                    self.late_replies.fetch_add(1, Ordering::SeqCst);
                    return false;
                }
            }
        }
        let mut pointers: Vec<String> =
            requests.waiting.values().map(|w| w.reply.clone()).collect();
        pointers.sort();
        pointers.dedup();
        for pointer in &pointers {
            let Some(id) = value.pointer(pointer) else {
                continue;
            };
            let key = id.to_string();
            let matches = requests
                .waiting
                .get(&key)
                .is_some_and(|w| &w.reply == pointer);
            if matches {
                let waiting = requests.waiting.remove(&key).expect("a waiting request");
                let _ = waiting.tx.send(Ok(value));
                return true;
            }
        }
        let late = requests.expired.iter().position(|(key, pointer)| {
            value.pointer(pointer).map(|id| id.to_string()).as_deref() == Some(key.as_str())
        });
        if let Some(index) = late {
            requests.expired.remove(index);
            self.late_replies.fetch_add(1, Ordering::SeqCst);
        }
        false
    }

    /// A new correlation ID: a counter, or a UUID (version 4 form) from the
    /// client's seed and the counter.
    pub(super) fn next_id(&self, string_id: bool) -> Value {
        let mut requests = self.requests.lock().unwrap();
        requests.counter += 1;
        let n = requests.counter;
        if !string_id {
            return Value::from(n);
        }
        let mix = |mut x: u64| {
            x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
            x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            x ^ (x >> 31)
        };
        let a = mix(self.seed ^ n);
        let b = mix(self.seed.rotate_left(32) ^ n.wrapping_mul(31));
        let hex = format!("{a:016x}{b:016x}");
        Value::from(format!(
            "{}-{}-4{}-{:x}{}-{}",
            &hex[0..8],
            &hex[8..12],
            &hex[13..16],
            8 | (u8::from_str_radix(&hex[16..17], 16).unwrap_or(0) & 3),
            &hex[17..20],
            &hex[20..32]
        ))
    }
}

/// Removes a request that no longer waits: after a timeout, or when its
/// future is dropped. A reply that comes later is counted as late.
pub(super) struct RequestGuard<'a> {
    pub(super) shared: &'a Shared,
    pub(super) key: String,
}

impl Drop for RequestGuard<'_> {
    fn drop(&mut self) {
        let mut requests = self.shared.requests.lock().unwrap();
        if let Some(waiting) = requests.waiting.remove(&self.key) {
            requests
                .expired
                .push_back((self.key.clone(), waiting.reply));
            if requests.expired.len() > 256 {
                requests.expired.pop_front();
            }
        }
    }
}

/// Ends the wait of an in-order request. One that did not go out leaves the
/// queues; one that went out keeps its place, so its reply is not taken by
/// the next request.
pub(super) struct FifoGuard<'a> {
    pub(super) shared: &'a Shared,
    pub(super) id: u64,
}

impl Drop for FifoGuard<'_> {
    fn drop(&mut self) {
        let mut requests = self.shared.requests.lock().unwrap();
        let Some(index) = requests.fifo.iter().position(|w| w.id == self.id) else {
            return;
        };
        if requests.fifo[index].sent {
            requests.fifo[index].tx = None;
        } else {
            requests.fifo.remove(index);
            let key = format!("{FIFO_KEY}{}", self.id);
            self.shared
                .queue
                .lock()
                .unwrap()
                .retain(|out| out.request.as_deref() != Some(key.as_str()));
        }
    }
}

/// Set the value at a JSON pointer, making objects on the way.
pub(super) fn set_pointer(target: &mut Value, pointer: &str, value: Value) {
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

impl<Out: Serialize> Sender<Out> {
    /// Send a request and wait for its reply (GNA-T-0082, GNA-A-0005). The correlation
    /// ID goes at `correlation.request` in `message`: the caller's value when
    /// it is there and not null, else one the client makes. The reply is the
    /// inbound message with the same ID at `correlation.reply`; it goes only
    /// here, not to the receiver. `timeout` defaults to
    /// [`Config::request_timeout`]. A request that went out before the
    /// connection dropped fails with [`Error::ConnectionLost`]; one that
    /// still waits in the queue goes out after the reconnect. Dropping the
    /// future cancels the wait.
    pub async fn request(
        &self,
        mut message: Value,
        correlation: &Correlation,
        timeout: Option<Duration>,
    ) -> Result<Value, Error> {
        if self.shared.closed.load(Ordering::SeqCst) {
            return Err(Error::Closed);
        }
        let id = match message.pointer(&correlation.request) {
            Some(id) if !id.is_null() => id.clone(),
            _ => {
                let id = self.shared.next_id(correlation.string_id);
                set_pointer(&mut message, &correlation.request, id.clone());
                id
            }
        };
        let key = id.to_string();
        let (tx, rx) = oneshot::channel();
        {
            let mut requests = self.shared.requests.lock().unwrap();
            if requests.waiting.contains_key(&key) {
                return Err(Error::DuplicateId(key));
            }
            requests.waiting.insert(
                key.clone(),
                Waiting {
                    reply: correlation.reply.clone(),
                    sent: false,
                    tx,
                },
            );
        }
        let _guard = RequestGuard {
            shared: &self.shared,
            key: key.clone(),
        };
        self.enqueue(message.to_string(), false, Some(key))?;
        let timeout = timeout.unwrap_or(self.shared.request_timeout);
        tokio::select! {
            reply = rx => reply.unwrap_or(Err(Error::Closed)),
            () = transport::sleep(timeout) => Err(Error::Timeout),
        }
    }

    /// Send a request whose reply comes in order, with no correlation ID
    /// (GNA-T-0088): the next inbound message that `replies` matches answers
    /// the oldest waiting request. Timeouts, reconnects and close work as for
    /// [`Sender::request`].
    pub async fn request_in_order(
        &self,
        message: Value,
        replies: &InOrder,
        timeout: Option<Duration>,
    ) -> Result<Value, Error> {
        if self.shared.closed.load(Ordering::SeqCst) {
            return Err(Error::Closed);
        }
        let (tx, rx) = oneshot::channel();
        let id = {
            // The queue of requests and the send queue keep the same order.
            let mut requests = self.shared.requests.lock().unwrap();
            requests.counter += 1;
            let id = requests.counter;
            requests.fifo.push_back(FifoWaiting {
                id,
                tag: replies.tag.clone(),
                values: replies.values.clone(),
                sent: false,
                tx: Some(tx),
            });
            if let Err(e) =
                self.enqueue(message.to_string(), false, Some(format!("{FIFO_KEY}{id}")))
            {
                requests.fifo.pop_back();
                return Err(e);
            }
            id
        };
        let _guard = FifoGuard {
            shared: &self.shared,
            id,
        };
        let timeout = timeout.unwrap_or(self.shared.request_timeout);
        tokio::select! {
            reply = rx => reply.unwrap_or(Err(Error::Closed)),
            () = transport::sleep(timeout) => Err(Error::Timeout),
        }
    }
}
