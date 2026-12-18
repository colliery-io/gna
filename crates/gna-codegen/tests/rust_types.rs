//! The Rust type emitter (GNA-T-0007): a golden file per corpus document,
//! `cargo check` of every output, and a round trip of the asyncapi-rust chat
//! document.

mod common;

use std::path::Path;
use std::process::Command;

fn emit(path: &Path) -> String {
    let ir = common::ir(path);
    let model = common::model(&ir);
    gna_codegen::rust::types(&model, &ir.info.title, &ir.info.version)
}

#[test]
fn rust_types_of_each_corpus_document() {
    insta::glob!("../../../corpus", "**/*.{yml,yaml,json}", |path| {
        if common::skipped(path) {
            return;
        }
        insta::assert_snapshot!(emit(path));
    });
}

const ROUND_TRIP: &str = r#"
use crate::d_asyncapi_rust_chat_api_json::*;
use serde_json::json;

#[test]
fn a_known_tag_decodes_to_its_variant() {
    let msg: ChatInbound = serde_json::from_value(json!({
        "type": "user.join", "username": "robin", "room": "lobby"
    })).unwrap();
    assert!(matches!(msg, ChatInbound::UserJoin(_)), "{msg:?}");
}

#[test]
fn an_unknown_tag_decodes_to_unknown() {
    let raw = json!({ "type": "user.wave", "username": "sam" });
    let msg: ChatInbound = serde_json::from_value(raw.clone()).unwrap();
    assert_eq!(msg, ChatInbound::Unknown(raw));
}

#[test]
fn a_variant_encodes_with_its_tag() {
    let msg: ChatOutbound = serde_json::from_value(json!({
        "type": "user.join", "username": "robin", "room": "lobby"
    })).unwrap();
    let value = serde_json::to_value(&msg).unwrap();
    assert_eq!(value["type"], "user.join");
    assert_eq!(value["username"], "robin");
}

mod integer_enums {
    use crate::d_gna_integer_enums_yaml::*;
    use serde_json::json;

    #[test]
    fn a_named_value_round_trips_as_its_number() {
        let kind: SignatureType = serde_json::from_value(json!(2)).unwrap();
        assert_eq!(kind, SignatureType::GnosisSafe);
        assert_eq!(serde_json::to_value(kind).unwrap(), json!(2));
        assert_eq!(i64::from(OrderOffset::Behind), -1);
    }

    #[test]
    fn a_value_out_of_the_enum_does_not_decode() {
        let error = serde_json::from_value::<SignatureType>(json!(7)).unwrap_err();
        assert!(error.to_string().contains("one of 0, 1, 2, 3"), "{error}");
        assert_eq!(SignatureType::try_from(7), Err(7));
        assert!(serde_json::from_value::<OrderSide>(json!(2)).is_err());
    }

    #[test]
    fn a_value_with_no_name_round_trips_through_the_checked_type() {
        let side: OrderSide = serde_json::from_value(json!(1)).unwrap();
        assert_eq!(i64::from(side), 1);
        assert_eq!(OrderSide::VALUES, [0, 1]);
        assert_eq!(serde_json::to_value(side).unwrap(), json!(1));
    }

    #[test]
    fn null_is_none_for_a_nullable_enum() {
        let order: Order = serde_json::from_value(json!({
            "signature_type": 0, "side": 0, "offset": 0, "priority": null
        })).unwrap();
        assert_eq!(order.priority, None);
    }
}
"#;

/// Every output compiles: one crate with a module per corpus document.
#[test]
fn rust_types_pass_cargo_check() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("rust-types-check");
    let src = root.join("src");
    let _ = std::fs::remove_dir_all(&src);
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"rust-types-check\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n\
         [dependencies]\nserde = { version = \"1\", features = [\"derive\"] }\nserde_json = \"1\"\nindexmap = { version = \"2\", features = [\"serde\"] }\n\n[workspace]\n",
    )
    .unwrap();
    let mut lib = String::from("#![allow(dead_code)]\n");
    for path in common::documents() {
        let module = common::module_name(&path);
        std::fs::write(src.join(format!("{module}.rs")), emit(&path)).unwrap();
        lib.push_str(&format!("pub mod {module};\n"));
    }
    lib.push_str("#[cfg(test)]\nmod round_trip;\n");
    std::fs::write(src.join("lib.rs"), lib).unwrap();
    std::fs::write(src.join("round_trip.rs"), ROUND_TRIP).unwrap();

    let out = Command::new(env!("CARGO"))
        .args(["test", "--quiet"])
        .current_dir(&root)
        .env("CARGO_TARGET_DIR", root.join("target"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
