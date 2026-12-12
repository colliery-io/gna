//! The type model: names, hoisting and tag fields (GNA-T-0007).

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

#[test]
fn a_builtin_name_gets_a_suffix() {
    let m = model(DOC);
    assert!(matches!(def(&m, "ErrorType"), TypeBody::Struct { .. }));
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
    } = def(&m, "ChatInbound")
    else {
        panic!()
    };
    assert_eq!(tag.as_deref(), Some("type"));
    assert_eq!(unknown, "Unknown");
    let error = variants.iter().find(|v| v.name == "Error").unwrap();
    assert_eq!(error.ty, Some(TypeRef::Named("ErrorType".into())));
    let TypeBody::Struct { fields, .. } = def(&m, "ErrorType") else {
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
