//! Logs with the `tracing` feature (GNA-T-0025): they show what happened and
//! never a token.
#![cfg(not(target_arch = "wasm32"))]

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gna_mock::{ConnectionScript, Event, Mock, Script, Step};
use gna_runtime::{Backoff, Client, Config, redact};
use serde_json::Value;

#[derive(Clone, Default)]
struct Buffer(Arc<Mutex<Vec<u8>>>);

impl Write for Buffer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn redact_hides_query_values() {
    assert_eq!(
        redact("wss://h/ws?token=abc&x=1"),
        "wss://h/ws?token=***&x=***"
    );
    assert_eq!(redact("ws://h/ws"), "ws://h/ws");
}

#[tokio::test]
async fn logs_show_events_and_hide_the_token() {
    let buffer = Buffer::default();
    let writer = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/asyncapi-rust/chat_api.json");
    let ir = gna_ir::normalize(
        &gna_asyncapi::load::load_path(&path).unwrap(),
        Default::default(),
    )
    .unwrap();
    let script = Script {
        connections: vec![
            ConnectionScript {
                on_connect: vec![Step::Close(4001)],
                ..Default::default()
            },
            ConnectionScript::default(),
        ],
    };
    let mock = Mock::start(ir, script).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap())
        .query("token", "s3cret-ticket")
        .bearer("s3cret-key")
        .backoff(Backoff {
            initial: Duration::from_millis(20),
            max: Duration::from_millis(20),
            factor: 1.0,
        });
    let client: Client<Value, Value> = Client::connect(config).await.unwrap();
    assert!(
        mock.wait_for(Duration::from_secs(5), |e| e
            .iter()
            .filter(|e| matches!(e, Event::Connected { .. }))
            .count()
            == 2)
            .await
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    client.close();

    let logs = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("connected"), "{logs}");
    assert!(logs.contains("code=4001"), "{logs}");
    assert!(logs.contains("reconnecting"), "{logs}");
    assert!(logs.contains("token=***"), "{logs}");
    assert!(
        !logs.contains("s3cret"),
        "a secret reached the logs:\n{logs}"
    );
}

/// GNA-T-0052: a read error reaches the caller, the client reconnects, and
/// the log gives the cause of each end.
#[tokio::test]
async fn a_read_error_reaches_the_caller_and_each_end_logs_its_cause() {
    let buffer = Buffer::default();
    let writer = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/asyncapi-rust/chat_api.json");
    let ir = gna_ir::normalize(
        &gna_asyncapi::load::load_path(&path).unwrap(),
        Default::default(),
    )
    .unwrap();
    let back = serde_json::json!({ "type": "user.join", "username": "back", "room": "lobby" });
    let script = Script {
        connections: vec![
            ConnectionScript {
                on_connect: vec![Step::SendInvalidUtf8],
                ..Default::default()
            },
            ConnectionScript {
                on_connect: vec![Step::Drop],
                ..Default::default()
            },
            ConnectionScript {
                on_connect: vec![Step::Send(back)],
                ..Default::default()
            },
        ],
    };
    let mock = Mock::start(ir, script).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap()).backoff(Backoff {
        initial: Duration::from_millis(20),
        max: Duration::from_millis(20),
        factor: 1.0,
    });
    let mut client: Client<Value, Value> = Client::connect(config).await.unwrap();
    let first = tokio::time::timeout(Duration::from_secs(5), client.recv())
        .await
        .unwrap();
    assert!(
        matches!(first, Some(Err(gna_runtime::Error::Read(_)))),
        "{first:?}"
    );
    let second = tokio::time::timeout(Duration::from_secs(5), client.recv())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(second["username"], "back");
    client.close();

    let logs = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("cause=\"a read failed\""), "{logs}");
    assert!(logs.contains("cause=\"the connection dropped\""), "{logs}");
}
