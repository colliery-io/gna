//! Doc comments from descriptions with several paragraphs keep their line
//! breaks in each language (GNA-T-0036).

const DOC: &str = r##"
asyncapi: 3.1.0
info: { title: T, version: "1" }
servers:
  local:
    host: localhost:9000
    protocol: ws
    security: [{ $ref: "#/components/securitySchemes/key" }]
channels:
  chat:
    address: /chat
    description: |-
      First paragraph.

      Second paragraph,
      on two lines.
    messages:
      hello:
        payload:
          type: object
          description: |-
            A hello.

            It says hi.
          properties:
            type: { const: hello }
operations:
  sendHello:
    action: send
    channel: { $ref: "#/channels/chat" }
components:
  securitySchemes:
    key:
      type: httpApiKey
      in: query
      name: key
      description: |-
        Key line one.

        Key line two.
"##;

fn ir_and_model() -> (gna_ir::Ir, gna_codegen::model::Model) {
    let loaded = gna_asyncapi::load::load_str(DOC).unwrap();
    let ir = gna_ir::normalize(&loaded, Default::default()).unwrap();
    let model = gna_codegen::model::build(&ir).unwrap();
    (ir, model)
}

#[test]
fn typescript_keeps_paragraphs() {
    let (ir, model) = ir_and_model();
    let client = gna_codegen::typescript::client(&ir, &model);
    assert!(
        client.contains(
            " * The client of channel `chat` (`/chat`).\n *\n * First paragraph.\n *\n * Second paragraph,\n * on two lines.\n */"
        ),
        "{client}"
    );
    assert!(
        client.contains(" *\n * Key line one.\n *\n * Key line two.\n *\n * For a value"),
        "{client}"
    );
    let types = gna_codegen::typescript::types(&model, "T", "1");
    assert!(
        types.contains(" * A hello.\n *\n * It says hi.\n"),
        "{types}"
    );
    assert!(
        !client.contains(" * \n") && !types.contains(" * \n"),
        "trailing space"
    );
}

#[test]
fn python_keeps_paragraphs_indented() {
    let (ir, model) = ir_and_model();
    let client = gna_codegen::python::client(&ir, &model);
    assert!(
        client.contains("    First paragraph.\n\n    Second paragraph,\n    on two lines.\n"),
        "{client}"
    );
    assert!(
        client.contains("    Key line one.\n\n    Key line two.\n"),
        "{client}"
    );
    let types = gna_codegen::python::types(&model, "T", "1");
    assert!(
        types.contains("    \"\"\"A hello.\n\n    It says hi.\"\"\""),
        "{types}"
    );
}

#[test]
fn rust_keeps_paragraphs() {
    let (ir, model) = ir_and_model();
    let client = gna_codegen::rust::client(&ir, &model);
    assert!(
        client.contains("/// First paragraph.\n///\n/// Second paragraph,\n/// on two lines.\n"),
        "{client}"
    );
    assert!(
        client.contains("    /// Key line one.\n    ///\n    /// Key line two.\n    pub fn"),
        "{client}"
    );
}
