//! The errors of the runtime.

use std::fmt;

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
    /// A message was larger than `max_message_bytes`.
    MessageTooLarge(String),
    /// A read failed, for a reason other than a lost connection. The client
    /// reconnects after it (GNA-T-0052).
    Read(String),
    /// No reply came within the request's timeout (GNA-T-0082).
    Timeout,
    /// The connection dropped after the request went out, so its reply is
    /// lost. The client reconnects; it does not send the request again.
    ConnectionLost,
    /// A request with this correlation ID is already waiting.
    DuplicateId(String),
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
            Self::Read(e) => write!(f, "a read failed: {e}; the client reconnects"),
            Self::MessageTooLarge(e) => write!(
                f,
                "a message is larger than max_message_bytes ({e}); raise the limit"
            ),
            Self::Timeout => f.write_str("no reply came within the request timeout"),
            Self::ConnectionLost => {
                f.write_str("the connection dropped after the request went out; its reply is lost")
            }
            Self::DuplicateId(id) => {
                write!(f, "a request with correlation ID {id} is already waiting")
            }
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
