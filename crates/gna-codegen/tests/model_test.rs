//! The type model: names, hoisting and tag fields (GNA-T-0007).
mod common;

use gna_codegen::model::{self, Model, TypeBody, TypeRef};

fn model(text: &str) -> Model {
    let loaded = gna_asyncapi::load::load_str(text).unwrap();
    let ir = gna_ir::normalize(&loaded, Default::default()).unwrap();
    model::build(&ir).unwrap()
}

const DOC: &str = r##"
asyncapi: 3.1.0
info: { title: T, version: "1" }
channels:
  chat:
    address: /chat
    messages:
      hello:
        payload:
          type: object
          properties:
            type: { const: hello }
            author: { type: object, properties: { name: { type: string } } }
            mood: { type: string, enum: [happy, sad] }
      error:
        payload: { $ref: "#/components/schemas/Error" }
operations:
  sendHello:
    action: send
    channel: { $ref: "#/channels/chat" }
components:
  schemas:
    Error:
      type: object
      properties:
        type: { const: error }
        message: { type: string }
"##;

fn def<'m>(model: &'m Model, name: &str) -> &'m TypeBody {
    &model
        .types
        .iter()
        .find(|d| d.name == name)
        .unwrap_or_else(|| {
            panic!(
                "no type {name}: {:?}",
                model.types.iter().map(|d| &d.name).collect::<Vec<_>>()
            )
        })
        .body
}

/// GNA-T-0059: the model keeps the name; each language renames only the
/// names it has already, with a warning.
#[test]
fn a_builtin_name_gets_a_suffix_only_where_it_clashes() {
    use gna_codegen::templates::Lang;
    let m = model(DOC);
    assert!(matches!(def(&m, "Error"), TypeBody::Struct { .. }));
    let (rust, warnings) = m.for_lang(Lang::Rust);
    assert!(matches!(def(&rust, "ErrorType"), TypeBody::Struct { .. }));
    assert!(
        warnings[0].contains("type `Error` is `ErrorType` in Rust"),
        "{warnings:?}"
    );
    let (ts, _) = m.for_lang(Lang::TypeScript);
    assert!(matches!(def(&ts, "ErrorType"), TypeBody::Struct { .. }));
    let (python, warnings) = m.for_lang(Lang::Python);
    assert!(matches!(def(&python, "Error"), TypeBody::Struct { .. }));
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn record_clashes_in_typescript_only_and_config_everywhere() {
    use gna_codegen::templates::Lang;
    let text = DOC
        .replace("    Error:\n", "    Record:\n")
        .replace("#/components/schemas/Error", "#/components/schemas/Record");
    let m = model(&text);
    assert!(
        def(&m.for_lang(Lang::Rust).0, "Record")
            != &TypeBody::Alias {
                target: TypeRef::Any
            }
    );
    assert!(
        m.for_lang(Lang::Python)
            .0
            .types
            .iter()
            .any(|d| d.name == "Record")
    );
    assert!(
        m.for_lang(Lang::TypeScript)
            .0
            .types
            .iter()
            .any(|d| d.name == "RecordType")
    );
    let text = DOC
        .replace("    Error:\n", "    Config:\n")
        .replace("#/components/schemas/Error", "#/components/schemas/Config");
    let m = model(&text);
    for lang in [Lang::Rust, Lang::Python, Lang::TypeScript] {
        let (renamed, warnings) = m.for_lang(lang);
        assert!(
            renamed.types.iter().any(|d| d.name == "ConfigType"),
            "{lang:?}"
        );
        assert_eq!(warnings.len(), 1, "{lang:?}");
    }
}

#[test]
fn inline_objects_and_enums_are_hoisted_with_names_from_their_place() {
    let m = model(DOC);
    assert!(matches!(def(&m, "Hello"), TypeBody::Struct { .. }));
    assert!(matches!(def(&m, "HelloAuthor"), TypeBody::Struct { .. }));
    let TypeBody::StringEnum { values } = def(&m, "HelloMood") else {
        panic!()
    };
    assert_eq!(values, &["happy", "sad"]);
}

#[test]
fn the_channel_union_marks_the_tag_field_of_each_member() {
    let m = model(DOC);
    let TypeBody::Tagged {
        tag,
        variants,
        unknown,
        ..
    } = def(&m, "ChatInbound")
    else {
        panic!()
    };
    assert_eq!(tag.as_deref(), Some("type"));
    assert_eq!(unknown, "Unknown");
    let error = variants.iter().find(|v| v.name == "Error").unwrap();
    assert_eq!(error.ty, Some(TypeRef::Named("Error".into())));
    let TypeBody::Struct { fields, .. } = def(&m, "Error") else {
        panic!()
    };
    let tag_field = fields.iter().find(|f| f.name == "type").unwrap();
    assert!(tag_field.is_tag);
    assert_eq!(m.channels[0].inbound.as_deref(), Some("ChatInbound"));
    assert_eq!(m.channels[0].outbound, None);
}

#[test]
fn a_message_in_both_directions_has_one_type() {
    let text = DOC.replace(
        "operations:\n  sendHello:",
        "operations:\n  receiveHello:\n    action: receive\n    channel: { $ref: \"#/channels/chat\" }\n  sendHello:",
    );
    let m = model(&text);
    let names: Vec<&str> = m.types.iter().map(|d| d.name.as_str()).collect();
    assert!(!names.contains(&"Hello2"), "{names:?}");
    let TypeBody::Tagged { variants, .. } = def(&m, "ChatOutbound") else {
        panic!()
    };
    let hello = variants.iter().find(|v| v.name == "Hello").unwrap();
    assert_eq!(hello.ty, Some(TypeRef::Named("Hello".into())));
}

const FORMATS: &str = r##"
asyncapi: 3.1.0
info: { title: T, version: "1" }
channels:
  c:
    address: /c
    messages:
      m:
        payload:
          type: object
          properties:
            count: { type: integer, minimum: 0 }
            small: { type: integer, format: int32, minimum: 0 }
            signed: { type: integer }
            raw: { type: array, items: { type: integer, minimum: 0, maximum: 255 } }
            blob: { type: string, contentEncoding: base64 }
            id: { type: string, format: uuid }
            at: { type: string, format: date-time }
operations:
  send:
    action: send
    channel: { $ref: "#/channels/c" }
"##;

fn field_types(m: &Model) -> Vec<(String, TypeRef)> {
    let TypeBody::Struct { fields, .. } = def(m, "M") else {
        panic!()
    };
    fields
        .iter()
        .map(|f| (f.name.clone(), f.ty.clone()))
        .collect()
}

#[test]
fn formats_map_to_tighter_types() {
    let loaded = gna_asyncapi::load::load_str(FORMATS).unwrap();
    let ir = gna_ir::normalize(&loaded, Default::default()).unwrap();
    let plain = field_types(&model::build(&ir).unwrap());
    let typed = field_types(
        &model::build_with(
            &ir,
            model::ModelOptions {
                typed_formats: true,
            },
        )
        .unwrap(),
    );
    let ty = |fields: &[(String, TypeRef)], name: &str| {
        fields.iter().find(|(n, _)| n == name).unwrap().1.clone()
    };
    assert_eq!(
        ty(&plain, "count"),
        TypeRef::Integer {
            bits32: false,
            unsigned: true
        }
    );
    assert_eq!(
        ty(&plain, "small"),
        TypeRef::Integer {
            bits32: true,
            unsigned: true
        }
    );
    assert_eq!(
        ty(&plain, "signed"),
        TypeRef::Integer {
            bits32: false,
            unsigned: false
        }
    );
    assert_eq!(ty(&plain, "raw"), TypeRef::Bytes { base64: false });
    assert_eq!(ty(&plain, "blob"), TypeRef::Bytes { base64: true });
    assert_eq!(ty(&plain, "id"), TypeRef::String);
    assert_eq!(ty(&typed, "id"), TypeRef::Uuid);
    assert_eq!(ty(&typed, "at"), TypeRef::DateTime);
}

const ADJACENT: &str = r##"
asyncapi: 3.1.0
info: { title: T, version: "1" }
channels:
  c:
    address: /c
    messages:
      ping:
        payload:
          type: object
          required: [type, body]
          properties:
            type: { const: ping }
            body: { type: object, properties: { at: { type: integer } } }
      pong:
        payload:
          type: object
          required: [type, body]
          properties:
            type: { const: pong }
            body: { $ref: "#/components/schemas/Pong" }
operations:
  send:
    action: send
    channel: { $ref: "#/channels/c" }
components:
  schemas:
    Pong: { type: object, properties: { n: { type: integer } } }
"##;

#[test]
fn adjacent_tagging_puts_the_body_in_the_variant() {
    let m = model(ADJACENT);
    let TypeBody::Tagged {
        content, variants, ..
    } = def(&m, "CInbound")
    else {
        panic!()
    };
    assert_eq!(content.as_deref(), Some("body"));
    let pong = variants.iter().find(|v| v.name == "Pong").unwrap();
    assert!(
        matches!(&pong.ty, Some(TypeRef::Named(n)) if n.starts_with("Pong")),
        "{pong:?}"
    );
    let names: Vec<&str> = m.types.iter().map(|d| d.name.as_str()).collect();
    assert!(
        !names.iter().any(|n| n.ends_with("Message")),
        "no envelope structs: {names:?}"
    );
}

const TITLES: &str = r##"
asyncapi: 3.1.0
info: { title: T, version: "1" }
channels:
  c:
    address: /c
    messages:
      hello:
        payload:
          type: object
          properties:
            type: { const: hello }
            from: { $ref: "#/components/schemas/Start" }
      control:
        payload: { $ref: "#/components/schemas/Control" }
operations:
  send:
    action: send
    channel: { $ref: "#/channels/c" }
components:
  schemas:
    Start:
      oneOf:
        - { title: Now, const: now }
        - { title: Stored, const: stored }
        - { title: After, type: object, properties: { after: { type: integer } } }
    Control:
      type: object
      required: [type, control]
      properties:
        type: { const: control }
        control: { type: string }
      discriminator: control
      oneOf:
        - { type: object, properties: { control: { const: welcome } } }
        - { type: object, properties: { control: { const: cursor_expired } } }
"##;

/// GNA-T-0058: untagged members take their title; const members are
/// one-value enums; discriminator variants take their tag value.
#[test]
fn members_are_named_from_titles_and_tag_values() {
    let m = model(TITLES);
    let TypeBody::Untagged { variants } = def(&m, "Start") else {
        panic!()
    };
    let names: Vec<&str> = variants.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["Now", "Stored", "After"]);
    assert!(matches!(def(&m, "StartNow"), TypeBody::StringEnum { values } if values == &["now"]));
    assert!(matches!(def(&m, "ControlWelcome"), TypeBody::Struct { .. }));
    assert!(matches!(
        def(&m, "ControlCursorExpired"),
        TypeBody::Struct { .. }
    ));
}

#[test]
fn two_members_with_one_title_is_an_error() {
    let text = TITLES.replace(
        "{ title: Stored, const: stored }",
        "{ title: Now, const: stored }",
    );
    let loaded = gna_asyncapi::load::load_str(&text).unwrap();
    let ir = gna_ir::normalize(&loaded, Default::default()).unwrap();
    let err = model::build(&ir).unwrap_err().to_string();
    assert!(err.contains("two members have the title `Now`"), "{err}");
}

/// GNA-T-0081: a request message with a same-channel reply and payload
/// correlation IDs gets a request model and a reply union; the others get a
/// warning.
#[test]
fn requests_and_their_reply_unions() {
    let corpus =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/asyncapi-spec/3.0");
    let ir = common::ir(
        &corpus.join("kraken-websocket-request-reply-message-filter-in-reply-asyncapi.yml"),
    );
    let model = common::model(&ir);
    let channel = model
        .channels
        .iter()
        .find(|c| c.name == "currencyExchange")
        .unwrap();
    let requests: Vec<(&str, &str, &str, &str, bool)> = channel
        .requests
        .iter()
        .map(|r| {
            (
                r.message.as_str(),
                r.reply.as_str(),
                r.request_pointer.as_str(),
                r.reply_pointer.as_str(),
                r.string_id,
            )
        })
        .collect();
    assert_eq!(
        requests,
        [
            ("ping", "PingReply", "/reqid", "/reqid", false),
            ("subscribe", "SubscribeReply", "/reqid", "/reqid", false),
        ]
    );
    let reply = model
        .types
        .iter()
        .find(|t| t.name == "SubscribeReply")
        .unwrap();
    let gna_codegen::model::TypeBody::Tagged { tag, variants, .. } = &reply.body else {
        panic!("{reply:?}");
    };
    assert_eq!(tag.as_deref(), Some("event"));
    let names: Vec<&str> = variants.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["SubscriptionStatus", "DummyCurrencyInfo"]);
    assert!(
        model
            .warnings
            .iter()
            .any(|w| w.contains("receiveUnsubscribeRequest")),
        "{:?}",
        model.warnings
    );

    let ir =
        common::ir(&corpus.join("kraken-websocket-request-reply-multiple-channels-asyncapi.yml"));
    let model = common::model(&ir);
    assert!(model.channels.iter().all(|c| c.requests.is_empty()));
    assert!(
        model
            .warnings
            .iter()
            .any(|w| w.contains("the reply is on channel `pong`")),
        "{:?}",
        model.warnings
    );
}

const INTEGER_ENUMS: &str = r##"
asyncapi: 3.1.0
info: { title: T, version: "1" }
channels:
  orders:
    address: /orders
    messages:
      order:
        payload:
          type: object
          properties:
            type: { const: order }
            side: { type: integer, enum: [0, 1] }
            kind: { type: integer, enum: [0, 1], x-enum-varnames: [Limit, Market] }
            level: { type: integer, enum: [1, 2], x-enumNames: [Low] }
operations:
  sendOrder:
    action: send
    channel: { $ref: "#/channels/orders" }
"##;

fn integer_enum(m: &Model, name: &str) -> (Vec<i64>, Vec<String>) {
    let TypeBody::IntegerEnum { values, names } = def(m, name) else {
        panic!("{name} is not an integer enum")
    };
    (values.clone(), names.clone())
}

#[test]
fn an_integer_enum_takes_the_names_that_the_document_gives() {
    let m = model(INTEGER_ENUMS);
    assert_eq!(integer_enum(&m, "OrderSide"), (vec![0, 1], vec![]));
    assert_eq!(
        integer_enum(&m, "OrderKind"),
        (vec![0, 1], vec!["Limit".into(), "Market".into()])
    );
}

#[test]
fn names_that_do_not_fit_the_values_are_not_used() {
    let m = model(INTEGER_ENUMS);
    assert_eq!(integer_enum(&m, "OrderLevel"), (vec![1, 2], vec![]));
    assert!(
        m.warnings
            .iter()
            .any(|w| w.contains("type `OrderLevel`: 1 enum names for 2 values")),
        "{:?}",
        m.warnings
    );
}

#[test]
fn enum_names_of_the_options_name_the_values() {
    let loaded = gna_asyncapi::load::load_str(INTEGER_ENUMS).unwrap();
    let pointer = "#/channels/orders/messages/order/payload/properties/side";
    let options = gna_ir::Options {
        enum_names: [(
            pointer.to_owned(),
            [(0, "Buy".to_owned()), (1, "Sell".to_owned())].into(),
        )]
        .into(),
        ..Default::default()
    };
    let ir = gna_ir::normalize(&loaded, options).unwrap();
    let m = model::build(&ir).unwrap();
    assert_eq!(
        integer_enum(&m, "OrderSide"),
        (vec![0, 1], vec!["Buy".into(), "Sell".into()])
    );
}

#[test]
fn enum_names_must_be_a_list_of_strings() {
    let text = INTEGER_ENUMS.replace(
        "x-enum-varnames: [Limit, Market]",
        "x-enum-varnames: [1, 2]",
    );
    let loaded = gna_asyncapi::load::load_str(&text).unwrap();
    let error = gna_ir::normalize(&loaded, Default::default()).unwrap_err();
    assert!(
        error
            .message
            .contains("`x-enum-varnames` must be a list of strings"),
        "{error}"
    );
}
