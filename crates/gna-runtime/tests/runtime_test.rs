//! The Rust runtime against the mock server (GNA-T-0011).
#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use gna_mock::{ConnectionScript, Event, Mock, Script, Step};
use gna_runtime::{Backoff, Client, Config, Error, Heartbeat, State};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(5);

fn chat_ir() -> gna_ir::Ir {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/asyncapi-rust/chat_api.json");
    gna_ir::normalize(
        &gna_asyncapi::load::load_path(&path).unwrap(),
        Default::default(),
    )
    .unwrap()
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

fn connections(mock: &Mock) -> usize {
    mock.events()
        .iter()
        .filter(|e| matches!(e, Event::Connected { .. }))
        .count()
}

async fn next(client: &mut Client<Value, Value>) -> Value {
    tokio::time::timeout(WAIT, client.recv())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn it_connects_sends_and_receives() {
    let script = Script {
        connections: vec![ConnectionScript {
            on_connect: vec![Step::Send(join("sam"))],
            ..Default::default()
        }],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let mut client: Client<Value, Value> =
        Client::connect(Config::new(mock.channel_url("chat").unwrap()))
            .await
            .unwrap();
    assert_eq!(next(&mut client).await["username"], "sam");
    client.send(&join("robin")).unwrap();
    assert!(
        mock.wait_for(WAIT, |e| e.iter().any(
            |e| matches!(e, Event::Received { message, .. } if *message == join("robin"))
        ))
        .await
    );
}

#[tokio::test]
async fn it_reconnects_after_a_drop() {
    let script = Script {
        connections: vec![
            ConnectionScript {
                on_connect: vec![Step::SleepMs(50), Step::Drop],
                ..Default::default()
            },
            ConnectionScript {
                on_connect: vec![Step::Send(join("again"))],
                ..Default::default()
            },
        ],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap()).backoff(fast());
    let mut client: Client<Value, Value> = Client::connect(config).await.unwrap();
    assert_eq!(next(&mut client).await["username"], "again");
    assert_eq!(connections(&mock), 2);
}

#[tokio::test]
async fn the_heartbeat_finds_a_dead_connection() {
    let script = Script {
        connections: vec![
            ConnectionScript {
                stall_after_ms: Some(0),
                ..Default::default()
            },
            ConnectionScript {
                on_connect: vec![Step::Send(join("alive"))],
                ..Default::default()
            },
        ],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap())
        .backoff(fast())
        .heartbeat(Some(Heartbeat {
            interval: Duration::from_millis(100),
            timeout: Duration::from_millis(100),
        }));
    let mut client: Client<Value, Value> = Client::connect(config).await.unwrap();
    assert_eq!(next(&mut client).await["username"], "alive");
}

#[tokio::test]
async fn auth_goes_on_the_handshake() {
    let mock = Mock::start(chat_ir(), Script::default()).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap())
        .bearer("t0ken")
        .query("key", "a b");
    let _client: Client<Value, Value> = Client::connect(config).await.unwrap();
    assert!(mock.wait_for(WAIT, |e| !e.is_empty()).await);
    let Event::Connected { headers, query, .. } = &mock.events()[0] else {
        panic!()
    };
    assert_eq!(
        headers.get("authorization").map(String::as_str),
        Some("Bearer t0ken")
    );
    assert_eq!(query.as_deref(), Some("key=a%20b"));
}

#[tokio::test]
async fn a_refused_first_handshake_fails_connect() {
    let script = Script {
        connections: vec![ConnectionScript {
            refuse_handshake: Some(401),
            ..Default::default()
        }],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let err = Client::<Value, Value>::connect(Config::new(mock.channel_url("chat").unwrap()))
        .await
        .err()
        .unwrap();
    assert_eq!(err, Error::Refused { status: 401 });
}

#[tokio::test]
async fn a_refused_reconnect_stops_the_client() {
    let script = Script {
        connections: vec![
            ConnectionScript {
                on_connect: vec![Step::Drop],
                ..Default::default()
            },
            ConnectionScript {
                refuse_handshake: Some(403),
                ..Default::default()
            },
        ],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap()).backoff(fast());
    let mut client: Client<Value, Value> = Client::connect(config).await.unwrap();
    let end = tokio::time::timeout(WAIT, client.recv()).await.unwrap();
    assert_eq!(end, Some(Err(Error::Refused { status: 403 })));
    assert_eq!(
        tokio::time::timeout(WAIT, client.recv()).await.unwrap(),
        None
    );
    assert_eq!(*client.state().borrow(), State::Closed);
}

#[tokio::test]
async fn sends_wait_while_reconnecting_and_go_out_in_order() {
    let script = Script {
        connections: vec![
            ConnectionScript {
                on_connect: vec![Step::Drop],
                ..Default::default()
            },
            ConnectionScript {
                on_connect: vec![Step::SleepMs(0)],
                ..Default::default()
            },
        ],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap()).backoff(Backoff {
        initial: Duration::from_millis(300),
        max: Duration::from_millis(300),
        factor: 1.0,
    });
    let client: Client<Value, Value> = Client::connect(config).await.unwrap();
    let mut state = client.state();
    tokio::time::timeout(
        WAIT,
        state.wait_for(|s| matches!(s, State::Reconnecting { .. })),
    )
    .await
    .unwrap()
    .unwrap();
    client.send(&join("one")).unwrap();
    client.send(&join("two")).unwrap();
    assert!(
        mock.wait_for(WAIT, |e| e
            .iter()
            .filter(|e| matches!(e, Event::Received { .. }))
            .count()
            == 2)
            .await
    );
    let names: Vec<Value> = mock
        .events()
        .iter()
        .filter_map(|e| match e {
            Event::Received { message, .. } => Some(message["username"].clone()),
            _ => None,
        })
        .collect();
    assert_eq!(names, [json!("one"), json!("two")]);
}

#[tokio::test]
async fn a_full_buffer_fails_the_send() {
    let script = Script {
        connections: vec![ConnectionScript {
            on_connect: vec![Step::Drop],
            ..Default::default()
        }],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap())
        .send_buffer(1)
        .backoff(Backoff {
            initial: Duration::from_secs(10),
            max: Duration::from_secs(10),
            factor: 1.0,
        });
    let client: Client<Value, Value> = Client::connect(config).await.unwrap();
    let mut state = client.state();
    tokio::time::timeout(
        WAIT,
        state.wait_for(|s| matches!(s, State::Reconnecting { .. })),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(client.send(&join("one")), Ok(()));
    assert_eq!(client.send(&join("two")), Err(Error::BufferFull));
}

#[tokio::test]
async fn it_gives_up_after_the_attempt_limit() {
    let mock = Mock::start(chat_ir(), Script::default()).await.unwrap();
    let url = mock.channel_url("chat").unwrap();
    let config = Config::new(url).backoff(fast()).max_attempts(2);
    let mut client: Client<Value, Value> = Client::connect(config).await.unwrap();
    drop(mock); // Nothing listens any more: every reconnect fails.
    let end = tokio::time::timeout(WAIT, client.recv()).await.unwrap();
    assert_eq!(end, Some(Err(Error::GaveUp { attempts: 2 })));
}

#[tokio::test]
async fn split_halves_are_a_sink_and_a_stream() {
    let script = Script {
        connections: vec![ConnectionScript {
            replies: vec![gna_mock::Reply {
                tag: None,
                steps: vec![Step::Echo],
            }],
            ..Default::default()
        }],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let client: Client<Value, Value> =
        Client::connect(Config::new(mock.channel_url("chat").unwrap()))
            .await
            .unwrap();
    let (mut sink, mut stream) = client.split();
    SinkExt::send(&mut sink, join("echo")).await.unwrap();
    let back = tokio::time::timeout(WAIT, stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(back, join("echo"));
}

#[tokio::test]
async fn close_stops_the_client() {
    let mock = Mock::start(chat_ir(), Script::default()).await.unwrap();
    let mut client: Client<Value, Value> =
        Client::connect(Config::new(mock.channel_url("chat").unwrap()))
            .await
            .unwrap();
    client.close();
    assert_eq!(
        tokio::time::timeout(WAIT, client.recv()).await.unwrap(),
        None
    );
    assert_eq!(client.send(&join("late")), Err(Error::Closed));
    assert!(
        mock.wait_for(WAIT, |e| e
            .iter()
            .any(|e| matches!(e, Event::Disconnected { .. })))
            .await
    );
    assert_eq!(connections(&mock), 1);
}

#[tokio::test]
async fn close_sends_what_waits_first() {
    let mock = Mock::start(chat_ir(), Script::default()).await.unwrap();
    let client: Client<Value, Value> =
        Client::connect(Config::new(mock.channel_url("chat").unwrap()))
            .await
            .unwrap();
    for name in ["a", "b", "c"] {
        client.send(&join(name)).unwrap();
    }
    client.close();
    assert!(
        mock.wait_for(WAIT, |e| e
            .iter()
            .filter(|e| matches!(e, Event::Received { .. }))
            .count()
            == 3)
            .await
    );
}

#[tokio::test]
async fn the_handshake_answer_is_visible_after_each_connect() {
    let mut headers = std::collections::BTreeMap::new();
    headers.insert(
        "x-capabilities".to_owned(),
        "work-order-telemetry".to_owned(),
    );
    let script = Script {
        connections: vec![
            ConnectionScript {
                response_headers: headers.clone(),
                on_connect: vec![Step::SleepMs(50), Step::Drop],
                ..Default::default()
            },
            ConnectionScript {
                response_headers: Default::default(),
                ..Default::default()
            },
        ],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap())
        .backoff(fast())
        .protocol("chat.v1");
    let client: Client<Value, Value> = Client::connect(config).await.unwrap();
    let mut handshake = client.handshake();
    {
        let first = handshake.borrow_and_update().clone().unwrap();
        assert_eq!(first.header("X-Capabilities"), Some("work-order-telemetry"));
        assert_eq!(first.protocol.as_deref(), Some("chat.v1"));
    }
    // After the reconnect, the second answer has no such header.
    tokio::time::timeout(WAIT, handshake.changed())
        .await
        .unwrap()
        .unwrap();
    let second = handshake.borrow().clone().unwrap();
    assert_eq!(second.header("x-capabilities"), None);
    let Event::Connected { headers, .. } = &mock.events()[0] else {
        panic!()
    };
    assert_eq!(
        headers.get("sec-websocket-protocol").map(String::as_str),
        Some("chat.v1")
    );
}

#[tokio::test]
async fn on_open_messages_go_first_on_each_connect() {
    let script = Script {
        connections: vec![
            ConnectionScript {
                on_connect: vec![Step::Drop],
                ..Default::default()
            },
            ConnectionScript::default(),
        ],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap())
        .backoff(Backoff {
            initial: Duration::from_millis(300),
            max: Duration::from_millis(300),
            factor: 1.0,
        })
        .on_open(|_| vec![join("hello")]);
    let client: Client<Value, Value> = Client::connect(config).await.unwrap();
    let mut state = client.state();
    tokio::time::timeout(
        WAIT,
        state.wait_for(|s| matches!(s, State::Reconnecting { .. })),
    )
    .await
    .unwrap()
    .unwrap();
    client.send(&join("queued")).unwrap();
    assert!(
        mock.wait_for(WAIT, |e| e
            .iter()
            .filter(|e| matches!(e, Event::Received { connection: 1, .. }))
            .count()
            == 2)
            .await
    );
    let got: Vec<(usize, Value)> = mock
        .events()
        .iter()
        .filter_map(|e| match e {
            Event::Received {
                connection,
                message,
                ..
            } => Some((*connection, message["username"].clone())),
            _ => None,
        })
        .collect();
    // The mock drops connection 0 before it reads; on connection 1 the
    // on-open hello goes before the queued message.
    let second: Vec<&Value> = got
        .iter()
        .filter(|(c, _)| *c == 1)
        .map(|(_, v)| v)
        .collect();
    assert_eq!(second, [&json!("hello"), &json!("queued")]);
}

#[tokio::test]
async fn the_auth_hook_gives_a_fresh_ticket_for_each_handshake() {
    let script = Script {
        connections: vec![
            ConnectionScript {
                on_connect: vec![Step::Drop],
                ..Default::default()
            },
            ConnectionScript::default(),
        ],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let counter = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let config = Config::new(mock.channel_url("chat").unwrap())
        .backoff(fast())
        .auth({
            let counter = counter.clone();
            move || {
                let n = counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                async move { Ok(gna_runtime::Auth::default().query("token", format!("t{n}"))) }
            }
        });
    let _client: Client<Value, Value> = Client::connect(config).await.unwrap();
    assert!(mock.wait_for(WAIT, |e| connections_in(e) == 2).await);
    let queries: Vec<Option<String>> = mock
        .events()
        .iter()
        .filter_map(|e| match e {
            Event::Connected { query, .. } => Some(query.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        queries,
        [Some("token=t1".to_owned()), Some("token=t2".to_owned())]
    );
}

#[tokio::test]
async fn a_failed_auth_hook_fails_the_first_connect() {
    let mock = Mock::start(chat_ir(), Script::default()).await.unwrap();
    let config =
        Config::new(mock.channel_url("chat").unwrap()).auth(|| async { Err("no ticket".into()) });
    let err = Client::<Value, Value>::connect(config).await.err().unwrap();
    assert_eq!(
        err,
        Error::Connect("the auth hook failed: no ticket".into())
    );
}

#[tokio::test]
async fn basic_auth_goes_on_the_handshake() {
    let mock = Mock::start(chat_ir(), Script::default()).await.unwrap();
    let _client: Client<Value, Value> =
        Client::connect(Config::new(mock.channel_url("chat").unwrap()).basic("robin", "pw"))
            .await
            .unwrap();
    assert!(mock.wait_for(WAIT, |e| !e.is_empty()).await);
    let Event::Connected { headers, .. } = &mock.events()[0] else {
        panic!()
    };
    assert_eq!(
        headers.get("authorization").map(String::as_str),
        Some("Basic cm9iaW46cHc=")
    );
}

fn connections_in(events: &[Event]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, Event::Connected { .. }))
        .count()
}

#[tokio::test]
async fn a_close_code_reaches_the_caller_and_the_client_reconnects() {
    let script = Script {
        connections: vec![
            ConnectionScript {
                on_connect: vec![Step::Close(4001)],
                ..Default::default()
            },
            ConnectionScript {
                on_connect: vec![Step::Send(join("back"))],
                ..Default::default()
            },
        ],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let mut client: Client<Value, Value> =
        Client::connect(Config::new(mock.channel_url("chat").unwrap()).backoff(fast()))
            .await
            .unwrap();
    assert_eq!(next(&mut client).await["username"], "back");
    let close = client.last_close().borrow().clone().unwrap();
    assert_eq!(close.code, 4001);
}

#[tokio::test]
async fn a_stop_code_ends_the_client_with_the_code() {
    let script = Script {
        connections: vec![ConnectionScript {
            on_connect: vec![Step::Close(4404)],
            ..Default::default()
        }],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap())
        .backoff(fast())
        .stop_on_close([4404]);
    let mut client: Client<Value, Value> = Client::connect(config).await.unwrap();
    let end = tokio::time::timeout(WAIT, client.recv()).await.unwrap();
    assert!(
        matches!(end, Some(Err(Error::ClosedByServer { code: 4404, .. }))),
        "{end:?}"
    );
    assert_eq!(
        tokio::time::timeout(WAIT, client.recv()).await.unwrap(),
        None
    );
    assert_eq!(connections_in(&mock.events()), 1);
}

#[tokio::test]
async fn refusals_below_the_limit_are_retried() {
    let script = Script {
        connections: vec![
            ConnectionScript {
                on_connect: vec![Step::Drop],
                ..Default::default()
            },
            ConnectionScript {
                refuse_handshake: Some(401),
                ..Default::default()
            },
            ConnectionScript {
                refuse_handshake: Some(401),
                ..Default::default()
            },
            ConnectionScript {
                on_connect: vec![Step::Send(join("in"))],
                ..Default::default()
            },
        ],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap())
        .backoff(fast())
        .max_refusals(3);
    let mut client: Client<Value, Value> = Client::connect(config).await.unwrap();
    assert_eq!(next(&mut client).await["username"], "in");
}

#[tokio::test]
async fn the_first_connect_can_retry() {
    let script = Script {
        connections: vec![
            ConnectionScript {
                refuse_handshake: Some(401),
                ..Default::default()
            },
            ConnectionScript {
                on_connect: vec![Step::Send(join("first"))],
                ..Default::default()
            },
        ],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap())
        .backoff(fast())
        .max_refusals(2)
        .retry_first_connect(true);
    let mut client: Client<Value, Value> = Client::connect(config).await.unwrap();
    assert_eq!(next(&mut client).await["username"], "first");
}

#[tokio::test]
async fn a_redirect_is_followed() {
    let script = Script {
        connections: vec![
            ConnectionScript {
                redirect_to: Some("/ws/chat?replica=2".into()),
                ..Default::default()
            },
            ConnectionScript {
                on_connect: vec![Step::Send(join("moved"))],
                ..Default::default()
            },
        ],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let mut client: Client<Value, Value> =
        Client::connect(Config::new(mock.channel_url("chat").unwrap()))
            .await
            .unwrap();
    assert_eq!(next(&mut client).await["username"], "moved");
    let Some(Event::Connected { query, .. }) = mock
        .events()
        .into_iter()
        .find(|e| matches!(e, Event::Connected { .. }))
    else {
        panic!()
    };
    assert_eq!(query.as_deref(), Some("replica=2"));
}

#[tokio::test]
async fn try_send_gives_the_message_back_when_not_connected() {
    let script = Script {
        connections: vec![ConnectionScript {
            on_connect: vec![Step::Drop],
            ..Default::default()
        }],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap()).backoff(Backoff {
        initial: Duration::from_secs(10),
        max: Duration::from_secs(10),
        factor: 1.0,
    });
    let client: Client<Value, Value> = Client::connect(config).await.unwrap();
    let mut state = client.state();
    tokio::time::timeout(
        WAIT,
        state.wait_for(|s| matches!(s, State::Reconnecting { .. })),
    )
    .await
    .unwrap()
    .unwrap();
    let (error, back) = client.try_send(join("rest")).unwrap_err();
    assert_eq!(error, Error::NotConnected);
    assert_eq!(back, join("rest"));
}

#[tokio::test]
async fn try_send_sends_when_connected() {
    let mock = Mock::start(chat_ir(), Script::default()).await.unwrap();
    let client: Client<Value, Value> =
        Client::connect(Config::new(mock.channel_url("chat").unwrap()))
            .await
            .unwrap();
    client.try_send(join("now")).unwrap();
    assert!(
        mock.wait_for(WAIT, |e| e
            .iter()
            .any(|e| matches!(e, Event::Received { .. })))
            .await
    );
}

#[tokio::test]
async fn with_replay_off_no_message_crosses_a_reconnect() {
    let script = Script {
        connections: vec![
            ConnectionScript {
                on_connect: vec![Step::Drop],
                ..Default::default()
            },
            ConnectionScript {
                on_connect: vec![Step::Send(join("after"))],
                ..Default::default()
            },
        ],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap())
        .backoff(Backoff {
            initial: Duration::from_millis(300),
            max: Duration::from_millis(300),
            factor: 1.0,
        })
        .replay(false);
    let mut client: Client<Value, Value> = Client::connect(config).await.unwrap();
    let mut state = client.state();
    tokio::time::timeout(
        WAIT,
        state.wait_for(|s| matches!(s, State::Reconnecting { .. })),
    )
    .await
    .unwrap()
    .unwrap();
    client.send(&join("stale")).unwrap();
    assert_eq!(next(&mut client).await["username"], "after");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        !mock
            .events()
            .iter()
            .any(|e| matches!(e, Event::Received { .. }))
    );
    assert_eq!(client.dropped().outbound, 1);
}

#[tokio::test]
async fn the_open_queue_limit_applies_while_connected() {
    let mock = Mock::start(chat_ir(), Script::default()).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap()).open_queue_limit(0);
    let client: Client<Value, Value> = Client::connect(config).await.unwrap();
    assert_eq!(client.send(&join("x")), Err(Error::BufferFull));
}

#[tokio::test]
async fn a_full_receiver_drops_inbound_messages_when_asked() {
    let flood: Vec<Step> = (0..400)
        .map(|i| Step::Send(join(&format!("m{i}"))))
        .collect();
    let script = Script {
        connections: vec![ConnectionScript {
            on_connect: flood,
            ..Default::default()
        }],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap()).drop_inbound_when_full(true);
    let mut client: Client<Value, Value> = Client::connect(config).await.unwrap();
    assert!(
        mock.wait_for(WAIT, |e| e
            .iter()
            .filter(|e| matches!(e, Event::Sent { .. }))
            .count()
            == 400)
            .await
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    let dropped = client.dropped().inbound;
    assert!(dropped > 0, "no message was dropped");
    assert_eq!(next(&mut client).await["username"], "m0");
}

#[tokio::test]
async fn send_binary_goes_out_in_a_binary_frame() {
    let mock = Mock::start(chat_ir(), Script::default()).await.unwrap();
    let client: Client<Value, Value> =
        Client::connect(Config::new(mock.channel_url("chat").unwrap()))
            .await
            .unwrap();
    client.send_binary(&join("bin")).unwrap();
    client.send(&join("txt")).unwrap();
    assert!(
        mock.wait_for(WAIT, |e| e
            .iter()
            .filter(|e| matches!(e, Event::Received { .. }))
            .count()
            == 2)
            .await
    );
    let frames: Vec<(Value, bool)> = mock
        .events()
        .iter()
        .filter_map(|e| match e {
            Event::Received {
                message, binary, ..
            } => Some((message["username"].clone(), *binary)),
            _ => None,
        })
        .collect();
    assert_eq!(frames, [(json!("bin"), true), (json!("txt"), false)]);
}

#[tokio::test]
async fn a_binary_frame_from_the_server_decodes() {
    let script = Script {
        connections: vec![ConnectionScript {
            on_connect: vec![Step::SendBinary(join("b"))],
            ..Default::default()
        }],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let mut client: Client<Value, Value> =
        Client::connect(Config::new(mock.channel_url("chat").unwrap()))
            .await
            .unwrap();
    assert_eq!(next(&mut client).await["username"], "b");
}

#[tokio::test]
async fn a_full_receiver_reconnects_when_asked_and_drops_nothing() {
    let flood: Vec<Step> = (0..300)
        .map(|i| Step::Send(join(&format!("m{i}"))))
        .collect();
    let script = Script {
        connections: vec![
            ConnectionScript {
                on_connect: flood,
                ..Default::default()
            },
            ConnectionScript::default(),
        ],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap())
        .backoff(fast())
        .inbound_capacity(100)
        .reconnect_when_inbound_full(true);
    let mut client: Client<Value, Value> = Client::connect(config).await.unwrap();
    // The client reads nothing until the second connection is there.
    assert!(mock.wait_for(WAIT, |e| connections_in(e) == 2).await);
    for i in 0..=100 {
        assert_eq!(next(&mut client).await["username"], format!("m{i}"));
    }
    assert_eq!(client.dropped().inbound, 0);
}

#[tokio::test]
async fn an_auth_hook_can_stop_the_client() {
    let script = Script {
        connections: vec![ConnectionScript {
            on_connect: vec![Step::Drop],
            ..Default::default()
        }],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let config = Config::new(mock.channel_url("chat").unwrap())
        .backoff(fast())
        .auth({
            let calls = calls.clone();
            move || {
                let n = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                async move {
                    if n == 0 {
                        Ok(gna_runtime::Auth::default())
                    } else {
                        Err(gna_runtime::AuthError::stop("the key is revoked"))
                    }
                }
            }
        });
    let mut client: Client<Value, Value> = Client::connect(config).await.unwrap();
    let end = tokio::time::timeout(WAIT, client.recv()).await.unwrap();
    assert_eq!(
        end,
        Some(Err(Error::AuthStopped("the key is revoked".into())))
    );
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_retry_auth_error_is_retried() {
    let script = Script {
        connections: vec![
            ConnectionScript {
                on_connect: vec![Step::Drop],
                ..Default::default()
            },
            ConnectionScript {
                on_connect: vec![Step::Send(join("in"))],
                ..Default::default()
            },
        ],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let config = Config::new(mock.channel_url("chat").unwrap())
        .backoff(fast())
        .auth({
            let calls = calls.clone();
            move || {
                let n = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                async move {
                    if n == 1 {
                        Err("the ticket service is busy".into())
                    } else {
                        Ok(gna_runtime::Auth::default())
                    }
                }
            }
        });
    let mut client: Client<Value, Value> = Client::connect(config).await.unwrap();
    assert_eq!(next(&mut client).await["username"], "in");
}

#[tokio::test]
async fn a_stop_auth_error_fails_connect_even_with_retries() {
    let mock = Mock::start(chat_ir(), Script::default()).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap())
        .backoff(fast())
        .retry_first_connect(true)
        .auth(|| async { Err(gna_runtime::AuthError::stop("the key is revoked")) });
    let err = Client::<Value, Value>::connect(config).await.err().unwrap();
    assert_eq!(err, Error::AuthStopped("the key is revoked".into()));
}

#[derive(Debug, serde::Deserialize)]
struct Joined {
    username: String,
}

fn bad_then_good() -> Script {
    Script {
        connections: vec![ConnectionScript {
            on_connect: vec![
                Step::Send(serde_json::json!({ "x": 1 })),
                Step::Send(join("ok")),
            ],
            ..Default::default()
        }],
    }
}

#[tokio::test]
async fn a_message_that_does_not_decode_reaches_recv_by_default() {
    let mock = Mock::start(chat_ir(), bad_then_good()).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap()).backoff(fast());
    let mut client: Client<Joined, Value> = Client::connect(config).await.unwrap();
    let first = tokio::time::timeout(WAIT, client.recv()).await.unwrap();
    assert!(matches!(first, Some(Err(Error::Decode(_)))), "{first:?}");
    assert_eq!(client.dropped().undecodable, 0);
}

#[tokio::test]
async fn skip_undecodable_skips_and_counts() {
    let mock = Mock::start(chat_ir(), bad_then_good()).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap())
        .backoff(fast())
        .skip_undecodable(true);
    let mut client: Client<Joined, Value> = Client::connect(config).await.unwrap();
    let first = tokio::time::timeout(WAIT, client.recv()).await.unwrap();
    assert_eq!(first.unwrap().unwrap().username, "ok");
    assert_eq!(client.dropped().undecodable, 1);
}

fn padded(bytes: usize) -> Script {
    Script {
        connections: vec![ConnectionScript {
            on_connect: vec![Step::SendPadded {
                value: join("big"),
                bytes,
            }],
            ..Default::default()
        }],
    }
}

/// GNA-T-0051: the default limit is 64 MiB, so a 20 MiB message arrives.
#[tokio::test]
async fn a_20_mib_message_arrives_with_the_default_limit() {
    let mock = Mock::start(chat_ir(), padded(20 << 20)).await.unwrap();
    let mut client: Client<Value, Value> =
        Client::connect(Config::new(mock.channel_url("chat").unwrap()))
            .await
            .unwrap();
    let message = next(&mut client).await;
    assert_eq!(message["username"], "big");
    assert!(message["pad"].as_str().unwrap().len() > 20_000_000);
}

#[tokio::test]
async fn a_message_over_the_limit_stops_the_client() {
    let mock = Mock::start(chat_ir(), padded(2 << 20)).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap())
        .backoff(fast())
        .max_message_bytes(1 << 20);
    let mut client: Client<Value, Value> = Client::connect(config).await.unwrap();
    let end = tokio::time::timeout(WAIT, client.recv()).await.unwrap();
    assert!(
        matches!(end, Some(Err(Error::MessageTooLarge(_)))),
        "{end:?}"
    );
    assert_eq!(
        tokio::time::timeout(WAIT, client.recv()).await.unwrap(),
        None
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(connections(&mock), 1, "no reconnect");
}

/// GNA-T-0053: an end code gives the messages, then `None`, with no error
/// and no reconnect.
#[tokio::test]
async fn an_end_code_ends_the_stream_cleanly() {
    let script = Script {
        connections: vec![ConnectionScript {
            on_connect: vec![Step::Send(join("last")), Step::Close(1000)],
            ..Default::default()
        }],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap())
        .backoff(fast())
        .end_on_close([1000]);
    let mut client: Client<Value, Value> = Client::connect(config).await.unwrap();
    assert_eq!(next(&mut client).await["username"], "last");
    assert_eq!(
        tokio::time::timeout(WAIT, client.recv()).await.unwrap(),
        None
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(connections(&mock), 1);
}

/// GNA-T-0054: with a peer that does not read, the client still closes
/// within `close_timeout`.
#[tokio::test]
async fn close_ends_within_the_timeout_with_a_peer_that_does_not_read() {
    let script = Script {
        connections: vec![ConnectionScript {
            stall_after_ms: Some(0),
            ..Default::default()
        }],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let config = Config::new(mock.channel_url("chat").unwrap())
        .heartbeat(None)
        .close_timeout(Duration::from_millis(200));
    let client: Client<Value, Value> = Client::connect(config).await.unwrap();
    let mut state = client.state();
    client.close();
    tokio::time::timeout(
        Duration::from_secs(2),
        state.wait_for(|s| *s == State::Closed),
    )
    .await
    .expect("closed in time")
    .unwrap();
}
