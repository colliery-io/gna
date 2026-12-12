//! The normalizer on small documents: refs, schemas and errors (GNA-T-0005).

use gna_asyncapi::load::load_str;
use gna_ir::{Action, AdditionalProperties, Ir, SchemaKind, normalize};

fn doc(payload: &str, schemas: &str) -> String {
    format!(
        r##"
asyncapi: 3.1.0
info: {{ title: T, version: "1" }}
channels:
  chat:
    address: /chat/{{room}}
    parameters:
      room: {{ description: The room }}
    messages:
      hello:
        name: Hello
        payload: {payload}
operations:
  sendHello:
    action: send
    channel: {{ $ref: "#/channels/chat" }}
    messages: [{{ $ref: "#/channels/chat/messages/hello" }}]
components:
  schemas: {schemas}
"##
    )
}

fn ir(text: &str) -> Result<Ir, String> {
    let loaded = load_str(text).map_err(|e| e.to_string())?;
    normalize(&loaded, Default::default()).map_err(|e| e.to_string())
}

#[test]
fn channels_operations_and_parameters() {
    let ir = ir(&doc("{ type: string }", "{}")).unwrap();
    assert_eq!(ir.ir_version, gna_ir::IR_VERSION);
    let chat = &ir.channels[0];
    assert_eq!(chat.address.as_deref(), Some("/chat/{room}"));
    assert_eq!(chat.parameters[0].name, "room");
    assert_eq!(chat.messages[0].key, "hello");
    assert_eq!(chat.messages[0].name.as_deref(), Some("Hello"));
    let op = &ir.operations[0];
    assert_eq!((op.action, op.channel.as_str()), (Action::Send, "chat"));
    assert_eq!(op.messages, ["hello"]);
}

#[test]
fn a_component_ref_stays_a_ref_by_name() {
    let ir = ir(&doc(
        r##"{ $ref: "#/components/schemas/Greeting" }"##,
        "{ Greeting: { type: object, required: [text], properties: { text: { type: string } }, additionalProperties: false } }",
    ))
    .unwrap();
    let payload = ir.channels[0].messages[0].payload.as_ref().unwrap();
    assert_eq!(
        payload.kind,
        SchemaKind::Ref {
            name: "Greeting".into()
        }
    );
    let SchemaKind::Object {
        properties,
        additional_properties,
    } = &ir.schemas[0].schema.kind
    else {
        panic!("{:?}", ir.schemas[0]);
    };
    assert!(properties[0].required);
    assert_eq!(*additional_properties, AdditionalProperties::None);
}

#[test]
fn a_recursive_component_schema_is_allowed() {
    let ir = ir(&doc(
        r##"{ $ref: "#/components/schemas/Node" }"##,
        r##"{ Node: { type: object, properties: { next: { $ref: "#/components/schemas/Node" } } } }"##,
    ));
    assert!(ir.is_ok(), "{ir:?}");
}

#[test]
fn nullable_types_and_const_tags() {
    let ir = ir(&doc(
        r#"{ type: object, properties: { kind: { const: hello }, note: { type: [string, "null"] } } }"#,
        "{}",
    ))
    .unwrap();
    let payload = ir.channels[0].messages[0].payload.as_ref().unwrap();
    let SchemaKind::Object { properties, .. } = &payload.kind else {
        panic!("{payload:?}");
    };
    let kind = properties.iter().find(|p| p.name == "kind").unwrap();
    assert_eq!(kind.schema.kind, SchemaKind::String);
    assert_eq!(kind.schema.const_value, Some("hello".into()));
    let note = properties.iter().find(|p| p.name == "note").unwrap();
    assert_eq!(note.schema.kind, SchemaKind::String);
    assert!(note.schema.nullable);
}

#[test]
fn a_ref_out_of_the_document_is_an_error() {
    let err = ir(&doc(r#"{ $ref: "other.yaml#/Thing" }"#, "{}")).unwrap_err();
    assert!(err.contains("points out of the document"), "{err}");
}

#[test]
fn a_recursive_inline_schema_is_an_error() {
    let err = ir(&doc(
        r##"{ type: object, properties: { self: { $ref: "#/channels/chat/messages/hello/payload" } } }"##,
        "{}",
    ))
    .unwrap_err();
    assert!(err.contains("refers to itself"), "{err}");
}

#[test]
fn an_avro_payload_is_an_error() {
    let err = ir(&doc(
        r#"{ schemaFormat: "application/vnd.apache.avro;version=1.9.0", schema: { type: record } }"#,
        "{}",
    ))
    .unwrap_err();
    assert!(err.contains("is not supported"), "{err}");
}

#[test]
fn a_multi_format_json_schema_payload_is_read() {
    let ir = ir(&doc(
        r#"{ schemaFormat: "application/schema+json;version=draft-07", schema: { type: integer } }"#,
        "{}",
    ))
    .unwrap();
    let payload = ir.channels[0].messages[0].payload.as_ref().unwrap();
    assert_eq!(payload.kind, SchemaKind::Integer);
}

#[test]
fn the_ir_round_trips_through_json() {
    let ir = ir(&doc(
        r##"{ oneOf: [{ type: string }, { type: integer }] }"##,
        "{}",
    ))
    .unwrap();
    let json = serde_json::to_string(&ir).unwrap();
    let back: Ir = serde_json::from_str(&json).unwrap();
    assert_eq!(back, ir);
}
