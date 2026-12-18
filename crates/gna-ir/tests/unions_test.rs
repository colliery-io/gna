//! Unions of a channel and payload unions with a discriminator (GNA-T-0006).

use gna_asyncapi::load::load_str;
use gna_ir::{Ir, Options, SchemaKind, Side, normalize};
use serde_json::json;

/// A chat server: it sends `hello` and `bye`, and receives `ping`.
fn chat(hello: &str, bye: &str, channel_extra: &str) -> String {
    format!(
        r##"
asyncapi: 3.1.0
info: {{ title: T, version: "1" }}
channels:
  chat:
    address: /chat
    {channel_extra}
    messages:
      hello: {{ payload: {hello} }}
      bye: {{ payload: {bye} }}
      ping: {{ payload: {{ type: object, properties: {{ type: {{ const: ping }} }} }} }}
operations:
  sendHello:
    action: send
    channel: {{ $ref: "#/channels/chat" }}
    messages: [{{ $ref: "#/channels/chat/messages/hello" }}, {{ $ref: "#/channels/chat/messages/bye" }}]
  receivePing:
    action: receive
    channel: {{ $ref: "#/channels/chat" }}
    messages: [{{ $ref: "#/channels/chat/messages/ping" }}]
components:
  schemas:
    Base:
      type: object
      properties:
        type: {{ type: string, enum: [bye] }}
"##
    )
}

const HELLO: &str =
    "{ type: object, properties: { type: { const: hello }, text: { type: string } } }";
const BYE: &str = "{ type: object, properties: { type: { type: string, enum: [bye] } } }";

fn ir(text: &str, side: Side) -> Result<Ir, String> {
    let loaded = load_str(text).map_err(|e| e.to_string())?;
    normalize(
        &loaded,
        Options {
            document_describes: side,
            ..Default::default()
        },
    )
    .map_err(|e| e.to_string())
}

#[test]
fn a_server_document_gives_the_client_its_sends_as_inbound() {
    let ir = ir(&chat(HELLO, BYE, ""), Side::Server).unwrap();
    let chat = &ir.channels[0];
    let inbound = chat.inbound.as_ref().unwrap();
    assert_eq!(inbound.tag.as_deref(), Some("type"));
    let members: Vec<_> = inbound
        .members
        .iter()
        .map(|m| (m.message.as_str(), m.tag_value.clone().unwrap()))
        .collect();
    assert_eq!(members, [("hello", json!("hello")), ("bye", json!("bye"))]);
    assert_eq!(inbound.unknown_name, "Unknown");

    let outbound = chat.outbound.as_ref().unwrap();
    assert_eq!(outbound.members[0].message, "ping");
    // One message with one property of a tag value: that is its tag, and it
    // is checked (GNA-T-0027).
    assert_eq!(outbound.tag.as_deref(), Some("type"));
}

#[test]
fn a_client_document_does_not_flip() {
    let ir = ir(&chat(HELLO, BYE, ""), Side::Client).unwrap();
    let chat = &ir.channels[0];
    assert_eq!(chat.outbound.as_ref().unwrap().members.len(), 2);
    assert_eq!(chat.inbound.as_ref().unwrap().members[0].message, "ping");
}

#[test]
fn a_tag_comes_through_a_ref_and_all_of() {
    let bye = r##"{ allOf: [{ $ref: "#/components/schemas/Base" }, { type: object, properties: { why: { type: string } } }] }"##;
    let ir = ir(&chat(HELLO, bye, ""), Side::Server).unwrap();
    let inbound = ir.channels[0].inbound.as_ref().unwrap();
    assert_eq!(inbound.members[1].tag_value, Some(json!("bye")));
}

#[test]
fn a_member_with_no_tag_names_the_channel_and_the_message() {
    let err = ir(
        &chat(
            HELLO,
            "{ type: object, properties: { text: { type: string } } }",
            "",
        ),
        Side::Server,
    )
    .unwrap_err();
    assert!(err.contains("channel `chat`, inbound"), "{err}");
    assert!(err.contains("message `bye` has no tag `type`"), "{err}");
}

#[test]
fn two_members_with_one_tag_value_is_an_error() {
    let err = ir(&chat(HELLO, HELLO, ""), Side::Server).unwrap_err();
    assert!(
        err.contains("messages `hello` and `bye` have the same tag value \"hello\""),
        "{err}"
    );
}

#[test]
fn several_possible_tags_need_the_extension() {
    let hello = "{ type: object, properties: { type: { const: hello }, v: { const: 1 } } }";
    let bye = "{ type: object, properties: { type: { const: bye }, v: { const: 2 } } }";
    let err = ir(&chat(hello, bye, ""), Side::Server).unwrap_err();
    assert!(err.contains("set `x-gna-tag` on the channel"), "{err}");

    let ir = ir(&chat(hello, bye, "x-gna-tag: v"), Side::Server).unwrap();
    let inbound = ir.channels[0].inbound.as_ref().unwrap();
    assert_eq!(inbound.tag.as_deref(), Some("v"));
    assert_eq!(inbound.members[1].tag_value, Some(json!(2)));
}

#[test]
fn the_unknown_case_avoids_a_member_name() {
    let text = chat(HELLO, BYE, "").replace("bye", "unknown");
    let ir = ir(&text, Side::Server).unwrap();
    assert_eq!(
        ir.channels[0].inbound.as_ref().unwrap().unknown_name,
        "UnknownMessage"
    );
}

#[test]
fn a_payload_one_of_with_a_discriminator_is_a_tagged_union() {
    let payload = "{ type: object, required: [kind], properties: { kind: { type: string } }, discriminator: kind, oneOf: [ { type: object, properties: { kind: { const: a } } }, { type: object, properties: { kind: { const: b } } } ] }";
    let ir = ir(
        &chat(HELLO, BYE, "").replace(
            "ping: { payload: { type: object, properties: { type: { const: ping } } } }",
            &format!("ping: {{ payload: {payload} }}"),
        ),
        Side::Server,
    )
    .unwrap();
    let ping = ir.channels[0]
        .messages
        .iter()
        .find(|m| m.key == "ping")
        .unwrap();
    // A schema with `properties` and `oneOf` is an `allOf` of the two; the
    // union is the second part.
    let SchemaKind::AllOf { parts } = &ping.payload.as_ref().unwrap().kind else {
        panic!("{ping:?}");
    };
    let SchemaKind::TaggedUnion {
        tag,
        variants,
        unknown_name,
    } = &parts[1].kind
    else {
        panic!("{ping:?}");
    };
    assert_eq!(tag, "kind");
    assert_eq!(variants[1].tag_value, json!("b"));
    assert_eq!(unknown_name, "Unknown");
}

#[test]
fn a_payload_variant_with_no_tag_is_an_error() {
    let payload = "{ type: object, required: [kind], properties: { kind: { type: string } }, discriminator: kind, oneOf: [ { type: object, properties: { kind: { const: a } } }, { type: object } ] }";
    let err = ir(
        &chat(HELLO, BYE, "").replace(
            "ping: { payload: { type: object, properties: { type: { const: ping } } } }",
            &format!("ping: {{ payload: {payload} }}"),
        ),
        Side::Server,
    )
    .unwrap_err();
    assert!(err.contains("variant 1 has no tag `kind`"), "{err}");
}
