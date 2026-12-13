//! References to other files (GNA-T-0092).

use std::path::{Path, PathBuf};

use gna_asyncapi::load::{Error, load_path, load_str};
use serde_json::{Value, json};

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gna-external-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("schemas")).unwrap();
    dir
}

fn write(dir: &Path, path: &str, text: &str) {
    std::fs::write(dir.join(path), text).unwrap();
}

const DOC: &str = r##"
asyncapi: 3.0.0
info: { title: T, version: "1" }
channels:
  orders:
    address: orders
    messages:
      order:
        payload:
          schemaFormat: application/vnd.apache.avro;version=1.9.0
          schema:
            $ref: ./schemas/order.avsc
      audit:
        payload:
          $ref: common.yaml#/components/schemas/Audit
      remote:
        payload:
          $ref: https://example.com/remote.json
operations:
  sendOrders:
    action: send
    channel: { $ref: "#/channels/orders" }
"##;

fn document(dir: &Path) -> Value {
    serde_json::to_value(load_path(&dir.join("doc.yaml")).unwrap().document).unwrap()
}

#[test]
fn file_references_are_loaded_in_place() {
    let dir = folder("ok");
    write(&dir, "doc.yaml", DOC);
    // An .avsc that refers to a further file, from its own folder.
    write(
        &dir,
        "schemas/order.avsc",
        r#"{ "type": "record", "name": "Order", "fields": [ { "name": "item", "type": { "$ref": "item.avsc" } } ] }"#,
    );
    write(
        &dir,
        "schemas/item.avsc",
        r#"{ "type": "record", "name": "Item", "fields": [ { "name": "sku", "type": "string" } ] }"#,
    );
    // A pointer into a file, whose target refers into the same file.
    write(
        &dir,
        "common.yaml",
        "components:\n  schemas:\n    Audit:\n      type: object\n      properties:\n        by: { $ref: '#/components/schemas/Who' }\n    Who: { type: string }\n",
    );
    let doc = document(&dir);
    let messages = &doc["channels"]["orders"]["messages"];
    let order = &messages["order"]["payload"]["schema"];
    assert_eq!(order["name"], "Order", "{order}");
    assert_eq!(order["fields"][0]["type"]["name"], "Item", "{order}");
    let audit = &messages["audit"]["payload"];
    assert_eq!(
        audit["properties"]["by"],
        json!({ "type": "string" }),
        "{audit}"
    );
    // A remote reference stays as it is.
    assert_eq!(
        messages["remote"]["payload"]["$ref"],
        "https://example.com/remote.json"
    );
}

#[test]
fn a_missing_file_names_the_reference_and_the_path() {
    let dir = folder("missing");
    write(&dir, "doc.yaml", DOC);
    write(
        &dir,
        "common.yaml",
        "components: { schemas: { Audit: { type: object } } }\n",
    );
    let error = load_path(&dir.join("doc.yaml")).unwrap_err();
    let text = error.to_string();
    assert!(matches!(error, Error::Reference { .. }), "{text}");
    assert!(text.contains("./schemas/order.avsc"), "{text}");
    assert!(text.contains("order.avsc"), "{text}");
}

#[test]
fn a_loop_between_files_stops() {
    let dir = folder("loop");
    write(&dir, "doc.yaml", DOC);
    write(&dir, "schemas/order.avsc", r#"{ "$ref": "again.avsc" }"#);
    write(&dir, "schemas/again.avsc", r#"{ "$ref": "order.avsc" }"#);
    write(
        &dir,
        "common.yaml",
        "components: { schemas: { Audit: { type: object } } }\n",
    );
    let text = load_path(&dir.join("doc.yaml")).unwrap_err().to_string();
    assert!(text.contains("reference loop"), "{text}");
}

#[test]
fn load_str_leaves_file_references_as_they_are() {
    let loaded = load_str(DOC).unwrap();
    let doc = serde_json::to_value(loaded.document).unwrap();
    assert_eq!(
        doc["channels"]["orders"]["messages"]["order"]["payload"]["schema"]["$ref"],
        "./schemas/order.avsc"
    );
}
