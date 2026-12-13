//! The mock server against a real WebSocket client (GNA-T-0010).

use std::path::Path;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use gna_mock::{ConnectionScript, Event, Mock, Reply, Script, Step};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

fn chat_ir() -> gna_ir::Ir {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/asyncapi-rust/chat_api.json");
    let loaded = gna_asyncapi::load::load_path(&path).unwrap();
    gna_ir::normalize(&loaded, Default::default()).unwrap()
}

fn one(script: ConnectionScript) -> Script {
    Script {
        connections: vec![script],
    }
}

const WAIT: Duration = Duration::from_secs(5);

async fn next_json(
    ws: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> Option<Value> {
    loop {
        match tokio::time::timeout(WAIT, ws.next()).await.ok()?? {
            Ok(Message::Text(t)) => return serde_json::from_str(&t).ok(),
            Ok(Message::Close(_)) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

#[tokio::test]
async fn it_serves_the_channel_address_and_records_the_handshake() {
    let mock = Mock::start(chat_ir(), Script::default()).await.unwrap();
    let url = format!("{}?token=t1", mock.channel_url("chat").unwrap());
    let (_ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    assert!(mock.wait_for(WAIT, |e| !e.is_empty()).await);
    let Event::Connected {
        path,
        query,
        headers,
        ..
    } = &mock.events()[0]
    else {
        panic!("{:?}", mock.events());
    };
    assert_eq!(path, "/ws/chat");
    assert_eq!(query.as_deref(), Some("token=t1"));
    assert!(headers.contains_key("sec-websocket-key"));
}

#[tokio::test]
async fn it_accepts_a_defined_message_and_rejects_another() {
    let mock = Mock::start(chat_ir(), Script::default()).await.unwrap();
    let (mut ws, _) = tokio_tungstenite::connect_async(mock.channel_url("chat").unwrap())
        .await
        .unwrap();
    let good = json!({ "type": "user.join", "username": "robin", "room": "lobby" });
    ws.send(Message::text(good.to_string())).await.unwrap();
    ws.send(Message::text(json!({ "type": "user.wave" }).to_string()))
        .await
        .unwrap();
    let closed = tokio::time::timeout(WAIT, async {
        while let Some(Ok(m)) = ws.next().await {
            if let Message::Close(Some(frame)) = m {
                return Some(u16::from(frame.code));
            }
        }
        None
    })
    .await
    .unwrap();
    assert_eq!(closed, Some(1008));
    let events = mock.events();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Received { message, .. } if *message == good))
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Rejected { text, .. } if text.contains("user.wave")))
    );
}

#[tokio::test]
async fn it_sends_samples_and_replies() {
    let script = one(ConnectionScript {
        on_connect: vec![Step::SendSamples],
        replies: vec![Reply {
            tag: Some(json!("chat.message")),
            steps: vec![Step::Echo],
        }],
        ..Default::default()
    });
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let (mut ws, _) = tokio_tungstenite::connect_async(mock.channel_url("chat").unwrap())
        .await
        .unwrap();
    let mut tags = Vec::new();
    for _ in 0..4 {
        let msg = next_json(&mut ws).await.unwrap();
        tags.push(msg["type"].as_str().unwrap().to_owned());
    }
    tags.sort();
    assert_eq!(
        tags,
        ["chat.message", "user.join", "user.leave", "user.typing"]
    );

    let chat = json!({ "type": "chat.message", "room": "lobby", "text": "hi", "timestamp": 1, "username": "sam" });
    ws.send(Message::text(chat.to_string())).await.unwrap();
    assert_eq!(next_json(&mut ws).await, Some(chat));
}

#[tokio::test]
async fn it_refuses_the_handshake() {
    let mock = Mock::start(
        chat_ir(),
        one(ConnectionScript {
            refuse_handshake: Some(401),
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    let err = tokio_tungstenite::connect_async(mock.channel_url("chat").unwrap())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("401"), "{err}");
    assert!(
        mock.wait_for(WAIT, |e| e
            .iter()
            .any(|e| matches!(e, Event::Refused { status: 401, .. })))
            .await
    );
}

#[tokio::test]
async fn it_drops_then_serves_the_next_connection() {
    let script = Script {
        connections: vec![
            ConnectionScript {
                on_connect: vec![Step::Drop],
                ..Default::default()
            },
            ConnectionScript {
                on_connect: vec![Step::Send(
                    json!({ "type": "user.join", "username": "a", "room": "b" }),
                )],
                ..Default::default()
            },
        ],
    };
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let url = mock.channel_url("chat").unwrap();
    let (mut first, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    // A drop gives no close frame: the stream ends or errors.
    let end = tokio::time::timeout(WAIT, first.next()).await.unwrap();
    assert!(!matches!(end, Some(Ok(Message::Close(Some(_))))), "{end:?}");
    let (mut second, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    assert_eq!(next_json(&mut second).await.unwrap()["type"], "user.join");
}

#[tokio::test]
async fn it_closes_with_a_code() {
    let mock = Mock::start(
        chat_ir(),
        one(ConnectionScript {
            on_connect: vec![Step::Close(4001)],
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    let (mut ws, _) = tokio_tungstenite::connect_async(mock.channel_url("chat").unwrap())
        .await
        .unwrap();
    let msg = tokio::time::timeout(WAIT, ws.next()).await.unwrap();
    let Some(Ok(Message::Close(Some(frame)))) = msg else {
        panic!("{msg:?}")
    };
    assert_eq!(u16::from(frame.code), 4001);
}

#[tokio::test]
async fn a_stalled_mock_answers_no_ping() {
    let mock = Mock::start(
        chat_ir(),
        one(ConnectionScript {
            stall_after_ms: Some(0),
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    let (mut ws, _) = tokio_tungstenite::connect_async(mock.channel_url("chat").unwrap())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    ws.send(Message::Ping(b"hi".to_vec().into())).await.unwrap();
    let got = tokio::time::timeout(Duration::from_millis(500), ws.next()).await;
    assert!(got.is_err(), "a stalled mock answered: {got:?}");
}

#[tokio::test]
async fn a_live_mock_answers_a_ping() {
    let mock = Mock::start(chat_ir(), Script::default()).await.unwrap();
    let (mut ws, _) = tokio_tungstenite::connect_async(mock.channel_url("chat").unwrap())
        .await
        .unwrap();
    ws.send(Message::Ping(b"hi".to_vec().into())).await.unwrap();
    let got = tokio::time::timeout(WAIT, ws.next()).await.unwrap();
    assert!(matches!(got, Some(Ok(Message::Pong(_)))), "{got:?}");
}

#[test]
fn the_binary_prints_its_url_and_events() {
    use std::io::{BufRead, BufReader};
    let doc =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/asyncapi-rust/chat_api.json");
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_gna-mock"))
        .arg(doc)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let first = lines.next().unwrap().unwrap();
    let url = first.strip_prefix("listening ").unwrap().to_owned();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let (_ws, _) = tokio_tungstenite::connect_async(format!("{url}/ws/chat"))
            .await
            .unwrap();
    });
    let event: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(event["event"], "connected");
}

/// Every corpus document with an IR gives a sample for each inbound
/// message, with its tag.
#[test]
fn samples_of_every_corpus_document_carry_their_tag() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus");
    let skip: Vec<String> = ["expected-invalid.txt", "expected-unsupported.txt"]
        .iter()
        .flat_map(|f| {
            std::fs::read_to_string(corpus.join(f))
                .unwrap()
                .lines()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| l.split(" | ").next().unwrap().trim().to_owned())
        .collect();
    let mut checked = 0;
    let mut stack = vec![corpus.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let rel = path
                .strip_prefix(&corpus)
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned();
            if !matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("yml" | "json")
            ) || skip.contains(&rel)
            {
                continue;
            }
            let ir = gna_ir::normalize(
                &gna_asyncapi::load::load_path(&path).unwrap(),
                Default::default(),
            )
            .unwrap();
            for channel in &ir.channels {
                let samples = gna_mock::inbound_samples(channel, &ir);
                let Some(union) = &channel.inbound else {
                    continue;
                };
                assert_eq!(samples.len(), union.members.len(), "{rel} {}", channel.name);
                if let Some(tag) = &union.tag {
                    for (sample, member) in samples.iter().zip(&union.members) {
                        assert_eq!(sample.get(tag), member.tag_value.as_ref(), "{rel}");
                    }
                }
                checked += 1;
            }
        }
    }
    assert!(checked > 20, "{checked}");
}

fn chat(text: &str) -> Value {
    json!({ "type": "chat.message", "room": "lobby", "text": text, "timestamp": 1, "username": "sam" })
}

fn join(name: &str) -> Value {
    json!({ "type": "user.join", "username": name, "room": "lobby" })
}

/// GNA-T-0086: `correlate` copies the request's ID into the reply, and
/// `later` replies without blocking the read, so replies can pass each other.
#[tokio::test]
async fn it_correlates_and_replies_out_of_order() {
    let reply = |from: &str| Step::Correlate {
        value: json!({ "type": "user.join", "room": "lobby" }),
        from: from.into(),
        to: Some("/username".into()),
    };
    let script = one(ConnectionScript {
        replies: vec![
            Reply {
                tag: Some(json!("chat.message")),
                steps: vec![Step::Later {
                    ms: 300,
                    steps: vec![reply("/text")],
                }],
            },
            Reply {
                tag: Some(json!("user.join")),
                steps: vec![reply("/username")],
            },
        ],
        ..Default::default()
    });
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let (mut ws, _) = tokio_tungstenite::connect_async(mock.channel_url("chat").unwrap())
        .await
        .unwrap();
    ws.send(Message::text(chat("slow-1").to_string()))
        .await
        .unwrap();
    ws.send(Message::text(join("fast-2").to_string()))
        .await
        .unwrap();
    let first = next_json(&mut ws).await.unwrap();
    let second = next_json(&mut ws).await.unwrap();
    assert_eq!(first["username"], "fast-2", "{first}");
    assert_eq!(second["username"], "slow-1", "{second}");
}

/// GNA-T-0086: a drop ends the connection, and a `later` reply that is still
/// waiting never goes out.
#[tokio::test]
async fn a_drop_cancels_a_later_reply() {
    let script = one(ConnectionScript {
        replies: vec![Reply {
            tag: Some(json!("chat.message")),
            steps: vec![
                Step::Later {
                    ms: 200,
                    steps: vec![Step::Echo],
                },
                Step::Drop,
            ],
        }],
        ..Default::default()
    });
    let mock = Mock::start(chat_ir(), script).await.unwrap();
    let (mut ws, _) = tokio_tungstenite::connect_async(mock.channel_url("chat").unwrap())
        .await
        .unwrap();
    ws.send(Message::text(chat("x").to_string())).await.unwrap();
    assert_eq!(next_json(&mut ws).await, None);
    tokio::time::sleep(Duration::from_millis(400)).await;
    let sent = mock
        .events()
        .iter()
        .filter(|e| matches!(e, Event::Sent { .. }))
        .count();
    assert_eq!(sent, 0, "{:?}", mock.events());
}

/// GNA-T-0086: the steps parse from the JSON script of the mock binary.
#[test]
fn the_new_steps_parse_from_json() {
    let steps: Vec<Step> = serde_json::from_value(json!([
        { "correlate": { "value": { "type": "pong" }, "from": "/reqid" } },
        { "later": { "ms": 50, "steps": ["echo", "drop"] } },
    ]))
    .unwrap();
    assert!(matches!(&steps[0], Step::Correlate { to: None, .. }));
    assert!(matches!(&steps[1], Step::Later { ms: 50, steps } if steps.len() == 2));
}
