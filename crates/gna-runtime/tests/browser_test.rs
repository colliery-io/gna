//! The Rust runtime on wasm32, with the browser WebSocket of Node 22+
//! (GNA-T-0039). `wasm_test.rs` starts the mock servers and gives their
//! URLs at build time; run that test, not this file.
#![cfg(target_arch = "wasm32")]

use std::time::Duration;

use futures_util::future::{Either, select};
use gna_runtime::{Backoff, Client, Config, Error};
use serde_json::{Value, json};
use wasm_bindgen_test::wasm_bindgen_test;

const WAIT: Duration = Duration::from_secs(5);

fn url(name: Option<&'static str>) -> String {
    name.expect("run wasm_test.rs: it sets the mock URLs")
        .to_owned()
}

fn fast() -> Backoff {
    Backoff {
        initial: Duration::from_millis(20),
        max: Duration::from_millis(100),
        factor: 2.0,
    }
}

fn join(name: &str) -> Value {
    json!({ "type": "user.join", "username": name, "room": "lobby" })
}

async fn within<T>(future: impl std::future::Future<Output = T>) -> T {
    let timeout = gloo_timers::future::sleep(WAIT);
    match select(Box::pin(future), Box::pin(timeout)).await {
        Either::Left((value, _)) => value,
        Either::Right(_) => panic!("timed out"),
    }
}

async fn next(client: &mut Client<Value, Value>) -> Value {
    within(client.recv()).await.unwrap().unwrap()
}

#[wasm_bindgen_test]
async fn text_and_binary_frames_both_ways() {
    let config = Config::new(url(option_env!("GNA_WASM_FRAMES")));
    let mut client: Client<Value, Value> = Client::connect(config).await.unwrap();
    assert_eq!(next(&mut client).await["username"], "text");
    assert_eq!(next(&mut client).await["username"], "binary");
    client.send(&join("me")).unwrap();
    assert_eq!(next(&mut client).await["username"], "me");
    client.send_binary(&join("me2")).unwrap();
    assert_eq!(next(&mut client).await["username"], "me2");
    client.close();
}

#[wasm_bindgen_test]
async fn it_reconnects_after_a_drop() {
    let config = Config::new(url(option_env!("GNA_WASM_DROP"))).backoff(fast());
    let mut client: Client<Value, Value> = Client::connect(config).await.unwrap();
    assert_eq!(next(&mut client).await["username"], "again");
    client.close();
}

#[wasm_bindgen_test]
async fn a_stop_code_ends_the_client() {
    let config = Config::new(url(option_env!("GNA_WASM_CLOSE")))
        .backoff(fast())
        .stop_on_close([4001]);
    let mut client: Client<Value, Value> = Client::connect(config).await.unwrap();
    let end = within(client.recv()).await;
    assert!(
        matches!(end, Some(Err(Error::ClosedByServer { code: 4001, .. }))),
        "{end:?}"
    );
}

#[wasm_bindgen_test]
async fn handshake_headers_fail_in_a_browser() {
    let config = Config::new(url(option_env!("GNA_WASM_FRAMES"))).bearer("t0ken");
    let err = Client::<Value, Value>::connect(config).await.err().unwrap();
    assert!(
        matches!(&err, Error::Connect(m) if m.contains("cannot set handshake headers")),
        "{err:?}"
    );
}

#[wasm_bindgen_test]
async fn a_refused_first_handshake_fails_connect() {
    let config = Config::new(url(option_env!("GNA_WASM_REFUSE")));
    let err = Client::<Value, Value>::connect(config).await.err().unwrap();
    assert!(matches!(err, Error::Connect(_)), "{err:?}");
}
