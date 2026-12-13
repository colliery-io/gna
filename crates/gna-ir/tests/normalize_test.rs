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

/// Avro is read since GNA-T-0093; another format, such as Protobuf, is not.
#[test]
fn a_protobuf_payload_is_an_error() {
    let err = ir(&doc(
        r#"{ schemaFormat: "application/vnd.google.protobuf;version=3", schema: "message M {}" }"#,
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

/// GNA-T-0051: `x-gna-max-message-bytes` on the channel, else the largest
/// of the servers'.
#[test]
fn the_max_message_size_comes_from_the_channel_or_the_servers() {
    let base = doc("{ type: string }", "{}");
    assert_eq!(ir(&base).unwrap().channels[0].max_message_bytes, None);

    let on_channel = base.replace(
        "    address: /chat/{room}\n",
        "    address: /chat/{room}\n    x-gna-max-message-bytes: 1000\n",
    );
    assert_eq!(
        ir(&on_channel).unwrap().channels[0].max_message_bytes,
        Some(1000)
    );

    let servers = "servers:\n  a: { host: a, protocol: ws, x-gna-max-message-bytes: 500 }\n  b: { host: b, protocol: ws, x-gna-max-message-bytes: 700 }\nchannels:\n";
    let on_servers = base.replacen("channels:\n", servers, 1);
    assert_eq!(
        ir(&on_servers).unwrap().channels[0].max_message_bytes,
        Some(700)
    );

    let both = on_channel.replacen("channels:\n", servers, 1);
    assert_eq!(ir(&both).unwrap().channels[0].max_message_bytes, Some(1000));

    let bad = base.replace(
        "    address: /chat/{room}\n",
        "    address: /chat/{room}\n    x-gna-max-message-bytes: big\n",
    );
    let err = ir(&bad).unwrap_err();
    assert!(err.contains("`x-gna-max-message-bytes`"), "{err}");
}

/// GNA-T-0053: end codes, and a code in both lists is an error.
#[test]
fn end_close_codes_and_a_code_in_both_lists() {
    let base = doc("{ type: string }", "{}");
    let with = |ext: &str| {
        base.replace(
            "    address: /chat/{room}\n",
            &format!("    address: /chat/{{room}}\n{ext}"),
        )
    };
    let ended = ir(&with("    x-gna-end-close-codes: [1000]\n")).unwrap();
    assert_eq!(ended.channels[0].end_close_codes, vec![1000]);
    let err = ir(&with(
        "    x-gna-end-close-codes: [1000]\n    x-gna-stop-close-codes: [1000, 4404]\n",
    ))
    .unwrap_err();
    assert!(err.contains("close code 1000 is in"), "{err}");
}

/// GNA-T-0080: an operation's reply and the messages' correlation IDs are in
/// the IR, and reply messages join the inbound union of the client.
#[test]
fn replies_and_correlation_ids() {
    let text = r##"
asyncapi: 3.0.0
info: { title: T, version: "1" }
channels:
  ws:
    address: /
    messages:
      ping:
        payload:
          type: object
          required: [event]
          properties: { event: { const: ping }, reqid: { type: integer } }
        correlationId: { location: "$message.payload#/reqid" }
      pong:
        payload:
          type: object
          required: [event]
          properties: { event: { const: pong }, reqid: { type: integer } }
        correlationId: { $ref: "#/components/correlationIds/reqid" }
      status:
        payload:
          type: object
          required: [event]
          properties: { event: { const: status } }
operations:
  receivePing:
    action: receive
    channel: { $ref: "#/channels/ws" }
    messages: [{ $ref: "#/channels/ws/messages/ping" }]
    reply:
      channel: { $ref: "#/channels/ws" }
      messages: [{ $ref: "#/channels/ws/messages/pong" }]
  sendStatus:
    action: send
    channel: { $ref: "#/channels/ws" }
    messages: [{ $ref: "#/channels/ws/messages/status" }]
components:
  correlationIds:
    reqid: { location: "$message.payload#/reqid", description: The request id }
"##;
    let ir = ir(text).unwrap();
    let ping = ir
        .operations
        .iter()
        .find(|o| o.name == "receivePing")
        .unwrap();
    let reply = ping.reply.as_ref().expect("a reply");
    assert_eq!(reply.channel, "ws");
    assert_eq!(reply.messages, ["pong"]);
    assert_eq!(reply.address, None);
    assert!(
        ir.operations
            .iter()
            .find(|o| o.name == "sendStatus")
            .unwrap()
            .reply
            .is_none()
    );

    let ws = &ir.channels[0];
    let location = |key: &str| {
        ws.messages
            .iter()
            .find(|m| m.key == key)
            .and_then(|m| m.correlation_id.as_ref())
            .map(|c| c.location.clone())
    };
    assert_eq!(location("ping").as_deref(), Some("$message.payload#/reqid"));
    assert_eq!(location("pong").as_deref(), Some("$message.payload#/reqid"));
    assert_eq!(location("status"), None);

    // The server sends status and pong (the reply to ping): both inbound.
    let inbound: Vec<&str> = ws
        .inbound
        .as_ref()
        .unwrap()
        .members
        .iter()
        .map(|m| m.message.as_str())
        .collect();
    assert_eq!(inbound, ["status", "pong"]);
    let outbound: Vec<&str> = ws
        .outbound
        .as_ref()
        .unwrap()
        .members
        .iter()
        .map(|m| m.message.as_str())
        .collect();
    assert_eq!(outbound, ["ping"]);
}

/// GNA-T-0080: a reply address and a reply with no channel (the operation's
/// channel) and no messages (all of the reply channel's).
#[test]
fn a_reply_address_and_defaults() {
    let text = r##"
asyncapi: 3.0.0
info: { title: T, version: "1" }
channels:
  ws:
    address: /
    messages:
      ask: { payload: { type: object, properties: { a: { type: string } } } }
operations:
  ask:
    action: receive
    channel: { $ref: "#/channels/ws" }
    reply:
      address: { location: "$message.header#/replyTo" }
"##;
    let ir = ir(text).unwrap();
    let reply = ir.operations[0].reply.as_ref().unwrap();
    assert_eq!(reply.channel, "ws");
    assert_eq!(reply.messages, ["ask"]);
    assert_eq!(reply.address.as_deref(), Some("$message.header#/replyTo"));
}

/// GNA-T-0091: Kafka bindings of servers, channels, operations and messages,
/// through `$ref`s and next to `x-` keys, and the Kafka security kinds.
#[test]
fn kafka_bindings_and_security() {
    let text = r##"
asyncapi: 3.0.0
info: { title: T, version: "1" }
servers:
  prod:
    host: broker:9092
    protocol: kafka-secure
    security:
      - $ref: "#/components/securitySchemes/scram"
      - $ref: "#/components/securitySchemes/cert"
    bindings:
      kafka:
        schemaRegistryUrl: https://registry.example.com/
        schemaRegistryVendor: confluent
channels:
  orders:
    address: orders.{region}
    parameters:
      region: { description: The region }
    bindings:
      $ref: "#/components/channelBindings/orders"
    messages:
      order:
        payload: { type: object, properties: { id: { type: string } } }
        bindings:
          kafka:
            key: { type: string }
            schemaIdLocation: payload
            schemaIdPayloadEncoding: confluent
            schemaLookupStrategy: TopicIdStrategy
operations:
  consumeOrders:
    action: receive
    channel: { $ref: "#/channels/orders" }
    bindings:
      kafka:
        groupId: { type: string, enum: [order-service] }
        clientId: { type: string, default: orders-1 }
        x-value.subject.name.strategy: { type: string }
components:
  channelBindings:
    orders:
      kafka:
        topic: orders-v1
        partitions: 3
        replicas: 2
        topicConfiguration:
          retention.ms: 604800000
          cleanup.policy: [delete]
  securitySchemes:
    scram: { type: scramSha512 }
    cert: { type: X509 }
"##;
    let ir = ir(text).unwrap();
    let server = &ir.servers[0];
    let kafka = server.kafka.as_ref().unwrap();
    assert_eq!(
        kafka.schema_registry_url.as_deref(),
        Some("https://registry.example.com/")
    );
    assert_eq!(kafka.schema_registry_vendor.as_deref(), Some("confluent"));
    let kinds: Vec<&gna_ir::SecurityKind> = server.security.iter().map(|s| &s.kind).collect();
    assert_eq!(
        kinds,
        [
            &gna_ir::SecurityKind::Sasl {
                mechanism: "scramSha512".into()
            },
            &gna_ir::SecurityKind::X509
        ]
    );

    let channel = ir.channels[0].kafka.as_ref().unwrap();
    assert_eq!(channel.topic.as_deref(), Some("orders-v1"));
    assert_eq!((channel.partitions, channel.replicas), (Some(3), Some(2)));
    assert_eq!(
        channel.topic_configuration["retention.ms"],
        serde_json::json!(604800000)
    );

    let message = ir.channels[0].messages[0].kafka.as_ref().unwrap();
    assert_eq!(message.key, Some(serde_json::json!({ "type": "string" })));
    assert_eq!(message.schema_id_location.as_deref(), Some("payload"));
    assert_eq!(
        message.schema_id_payload_encoding.as_deref(),
        Some("confluent")
    );
    assert_eq!(
        message.schema_lookup_strategy.as_deref(),
        Some("TopicIdStrategy")
    );

    let operation = ir.operations[0].kafka.as_ref().unwrap();
    assert_eq!(operation.group_id.as_deref(), Some("order-service"));
    assert_eq!(operation.client_id.as_deref(), Some("orders-1"));
}

fn avro_doc(schema: &str, key: &str) -> String {
    format!(
        r##"
asyncapi: 3.0.0
info: {{ title: T, version: "1" }}
channels:
  orders:
    address: orders
    messages:
      order:
        bindings:
          kafka:
            key: {key}
        payload:
          schemaFormat: application/vnd.apache.avro+json;version=1.9.0
          schema: {schema}
operations:
  sendOrders:
    action: send
    channel: {{ $ref: "#/channels/orders" }}
"##
    )
}

/// GNA-T-0093: an Avro payload converts to IR schemas, and the message keeps
/// the raw schema; an Avro key converts the same way.
#[test]
fn avro_payloads_convert() {
    let schema = r#"{
      "type": "record", "name": "Order", "namespace": "shop", "doc": "An order.",
      "fields": [
        { "name": "id", "type": { "type": "string", "logicalType": "uuid" } },
        { "name": "count", "type": "int" },
        { "name": "total", "type": "long", "default": 0 },
        { "name": "price", "type": { "type": "bytes", "logicalType": "decimal", "precision": 10, "scale": 2 } },
        { "name": "at", "type": { "type": "long", "logicalType": "timestamp-millis" } },
        { "name": "day", "type": { "type": "int", "logicalType": "date" } },
        { "name": "status", "type": { "type": "enum", "name": "Status", "symbols": ["NEW", "DONE"] } },
        { "name": "tags", "type": { "type": "array", "items": "string" } },
        { "name": "attrs", "type": { "type": "map", "values": "double" } },
        { "name": "note", "type": ["null", "string"], "default": null },
        { "name": "hash", "type": { "type": "fixed", "name": "Hash", "size": 16 } },
        { "name": "item", "type": { "type": "record", "name": "Item", "fields": [ { "name": "sku", "type": "string" } ] } },
        { "name": "again", "type": "Item" }
      ]
    }"#;
    let ir = ir(&avro_doc(schema, r#""string""#)).unwrap();
    let message = &ir.channels[0].messages[0];
    assert_eq!(message.avro_schema.as_ref().unwrap()["name"], "Order");
    let payload = message.payload.as_ref().unwrap();
    assert_eq!(payload.title.as_deref(), Some("Order"));
    assert_eq!(payload.description.as_deref(), Some("An order."));
    let SchemaKind::Object { properties, .. } = &payload.kind else {
        panic!("{payload:?}");
    };
    let field = |name: &str| &properties.iter().find(|p| p.name == name).unwrap().schema;
    let required = |name: &str| properties.iter().find(|p| p.name == name).unwrap().required;
    assert_eq!(field("id").format.as_deref(), Some("uuid"));
    assert_eq!(field("count").format.as_deref(), Some("int32"));
    assert_eq!(field("total").format.as_deref(), Some("int64"));
    assert!(!required("total") && required("count"));
    assert_eq!(field("price").format.as_deref(), Some("decimal(10,2)"));
    assert_eq!(field("at").format.as_deref(), Some("timestamp-millis"));
    assert_eq!(field("day").format.as_deref(), Some("date"));
    assert_eq!(
        field("status").enum_values,
        [serde_json::json!("NEW"), serde_json::json!("DONE")]
    );
    assert!(matches!(field("tags").kind, SchemaKind::Array { .. }));
    assert!(matches!(
        &field("attrs").kind,
        SchemaKind::Object {
            additional_properties: AdditionalProperties::Schema(_),
            ..
        }
    ));
    assert!(field("note").nullable && !required("note"));
    assert_eq!(field("hash").title.as_deref(), Some("Hash"));
    assert_eq!(field("again").title.as_deref(), Some("Item"));

    let key = message.kafka.as_ref().unwrap().key_schema.as_ref().unwrap();
    assert!(matches!(key.kind, SchemaKind::String));
}

/// GNA-T-0093: what Avro conversion refuses, with clear errors.
#[test]
fn avro_limits_are_clear_errors() {
    let union = r#"{ "type": "record", "name": "U", "fields": [ { "name": "x", "type": ["int", "string"] } ] }"#;
    let err = ir(&avro_doc(union, r#""string""#)).unwrap_err();
    assert!(err.contains("more than one type besides null"), "{err}");
    let recursive = r#"{ "type": "record", "name": "Node", "fields": [ { "name": "next", "type": ["null", "Node"] } ] }"#;
    let err = ir(&avro_doc(recursive, r#""string""#)).unwrap_err();
    assert!(err.contains("refers to itself"), "{err}");
    let remote = r#"{ "$ref": "https://example.com/Order.avsc" }"#;
    let err = ir(&avro_doc(remote, r#""string""#)).unwrap_err();
    assert!(err.contains("download the file"), "{err}");
}
