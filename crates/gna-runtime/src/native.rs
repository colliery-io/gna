//! The native transport: tokio and tokio-tungstenite, with rustls for
//! wss:// (the `tls` feature).

use std::future::Future;
use std::time::Duration;

use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue};
use tokio_tungstenite::tungstenite::{self, Message};

use super::{Auth, Close, Config, Error, Frame, Handshake, Incoming};

/// The transport sends pings for the heartbeat.
pub(crate) const PINGS: bool = true;

pub(crate) type Instant = tokio::time::Instant;

pub(crate) fn spawn(future: impl Future<Output = ()> + Send + 'static) {
    tokio::spawn(future);
}

pub(crate) async fn sleep(delay: Duration) {
    tokio::time::sleep(delay).await;
}

/// A tick each `period`; the first one after a full period.
pub(crate) struct Ticker(tokio::time::Interval);

impl Ticker {
    pub(crate) fn new(period: Duration) -> Self {
        let mut interval = tokio::time::interval(period);
        interval.reset();
        Self(interval)
    }

    pub(crate) async fn tick(&mut self) {
        self.0.tick().await;
    }
}

/// A seed for the jitter.
pub(crate) fn seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E37_79B9_7F4A_7C15)
}

/// An open connection.
pub(crate) struct Conn(Box<Ws>);

impl Conn {
    pub(crate) fn split(self) -> (ConnSink, ConnStream) {
        let (sink, stream) = (*self.0).split();
        (ConnSink(sink), ConnStream(stream))
    }
}

pub(crate) struct ConnSink(SplitSink<Ws, Message>);

impl ConnSink {
    pub(crate) async fn send(&mut self, frame: Frame) -> Result<(), ()> {
        let message = match frame {
            Frame::Text(text) => Message::text(text),
            Frame::Binary(bytes) => Message::binary(bytes),
            Frame::Ping => Message::Ping(Vec::new().into()),
            Frame::Close => Message::Close(None),
        };
        self.0.send(message).await.map_err(|_| ())
    }
}

pub(crate) struct ConnStream(SplitStream<Ws>);

impl ConnStream {
    /// The next frame; `None` when the connection ends or fails.
    pub(crate) async fn next(&mut self) -> Option<Incoming> {
        match self.0.next().await {
            Some(Ok(Message::Text(text))) => Some(Incoming::Text(text.to_string())),
            Some(Ok(Message::Binary(bytes))) => Some(Incoming::Binary(bytes.to_vec())),
            Some(Ok(Message::Close(frame))) => Some(Incoming::Close(frame.map(|f| Close {
                code: u16::from(f.code),
                reason: f.reason.to_string(),
            }))),
            Some(Ok(_)) => Some(Incoming::Other),
            Some(Err(tungstenite::Error::Capacity(e))) => Some(Incoming::TooLarge(e.to_string())),
            // A lost connection: the caller does not need the error.
            None
            | Some(Err(
                tungstenite::Error::ConnectionClosed
                | tungstenite::Error::AlreadyClosed
                | tungstenite::Error::Io(_)
                | tungstenite::Error::Protocol(
                    tungstenite::error::ProtocolError::ResetWithoutClosingHandshake,
                ),
            )) => None,
            // Any other error, such as a protocol error of the server.
            Some(Err(e)) => Some(Incoming::Failed(e.to_string())),
        }
    }
}

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// The TLS connector of a client: the webpki roots plus the config's CAs.
#[cfg(feature = "tls")]
pub(crate) type Tls = Option<tokio_tungstenite::Connector>;
/// Without the `tls` feature there is nothing to set up. A unit struct, not
/// `()`: a binding of `()` is `clippy::let_unit_value` in the session code.
#[cfg(not(feature = "tls"))]
pub(crate) struct Tls;

#[cfg(feature = "tls")]
pub(crate) fn tls(config: &Config) -> Result<Tls, Error> {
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
pub(crate) fn tls(config: &Config) -> Result<Tls, Error> {
    if config.url.starts_with("wss:") || !config.ca_pem.is_empty() {
        return Err(Error::Connect(
            "wss:// needs the `tls` feature of gna-runtime".into(),
        ));
    }
    Ok(Tls)
}

pub(crate) enum Opened {
    Done(Conn, Handshake),
    Redirect(String),
}

pub(crate) async fn handshake(
    config: &Config,
    tls: &Tls,
    auth: &Auth,
    url: &str,
) -> Result<Opened, Error> {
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
    let limit = Some(
        config
            .max_message_bytes
            .unwrap_or(super::DEFAULT_MAX_MESSAGE_BYTES),
    );
    let ws_config = tungstenite::protocol::WebSocketConfig::default()
        .max_message_size(limit)
        .max_frame_size(limit);
    #[cfg(feature = "tls")]
    let connected = tokio_tungstenite::connect_async_tls_with_config(
        request,
        Some(ws_config),
        false,
        tls.clone(),
    )
    .await;
    #[cfg(not(feature = "tls"))]
    let connected = {
        let Tls = tls;
        tokio_tungstenite::connect_async_with_config(request, Some(ws_config), false).await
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
            Ok(Opened::Done(
                Conn(Box::new(ws)),
                Handshake { headers, protocol },
            ))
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
