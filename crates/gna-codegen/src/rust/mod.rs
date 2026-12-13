//! The Rust emitter.
//!
//! The emitter turns the type model into a view of ready-made strings, and a
//! MiniJinja template lays them out. The output uses serde and serde_json
//! only, and need not be rustfmt-clean (COLLIERY-I-0709).
//!
//! A channel union is an enum with an unknown variant and hand-written
//! `Serialize` and `Deserialize`: serde's internal tagging has no fallback
//! case. The tag is not a field of a member struct; the union writes it on
//! serialize and reads it on deserialize.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use heck::{ToSnakeCase, ToUpperCamelCase};
use serde::Serialize;
use serde_json::Value;

use crate::model::{Field, Model, TypeBody, TypeDef, TypeRef, fold};
use crate::templates::{Kind, Lang, TemplateError, Templates, builtin};

/// The `types.rs` module of the Rust SDK.
pub fn types(model: &Model, title: &str, version: &str) -> String {
    types_with(model, title, version, &Templates::builtin(Lang::Rust))
        .expect("the built-in template renders")
}

/// [`types`] with a template set that may hold overrides.
pub fn types_with(
    model: &Model,
    title: &str,
    version: &str,
    templates: &Templates,
) -> Result<String, TemplateError> {
    // The names of this language (GNA-T-0059).
    let renamed = model.for_lang(Lang::Rust).0;
    let model = &renamed;
    let boxed = boxed_fields(model);
    let items: Vec<Item> = model.types.iter().map(|def| item(def, &boxed)).collect();
    templates.render(
        "types.rs.j2",
        minijinja::context! {
            title,
            version,
            items,
            base64 => model.uses(|t| matches!(t, TypeRef::Bytes { base64: true })),
        },
    )
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Item {
    Struct {
        name: String,
        doc: Vec<String>,
        fields: Vec<RField>,
    },
    StringEnum {
        name: String,
        doc: Vec<String>,
        /// The variant name and its value as a Rust string literal.
        variants: Vec<(String, String)>,
    },
    Tagged {
        name: String,
        doc: Vec<String>,
        /// The tag property as a Rust string literal.
        tag: Option<String>,
        /// Adjacent tagging: the content property as a Rust string literal.
        content: Option<String>,
        variants: Vec<RVariant>,
        unknown: String,
    },
    Untagged {
        name: String,
        doc: Vec<String>,
        variants: Vec<RVariant>,
    },
    Alias {
        name: String,
        doc: Vec<String>,
        ty: String,
    },
}

#[derive(Serialize)]
struct RField {
    name: String,
    ty: String,
    attrs: Vec<String>,
    doc: Vec<String>,
}

#[derive(Serialize)]
struct RVariant {
    name: String,
    ty: Option<String>,
    /// A Rust expression of the tag value, a `serde_json::Value`.
    tag: Option<String>,
}

fn item(def: &TypeDef, boxed: &BTreeSet<(String, String)>) -> Item {
    let name = def.name.clone();
    let doc = doc_lines(def.doc.as_deref());
    // An existing Rust type (`x-rust-type`): an alias, no definition.
    if let Some(rust_type) = &def.rust_type {
        return Item::Alias {
            name,
            doc,
            ty: rust_type.clone(),
        };
    }
    match &def.body {
        TypeBody::Struct { fields, extra } => {
            let mut used = HashSet::new();
            let mut out: Vec<RField> = fields
                .iter()
                .filter(|f| !f.is_tag)
                .map(|f| field(f, &name, boxed, &mut used))
                .collect();
            if let Some(extra) = extra {
                out.push(RField {
                    name: unique_field("additional_properties", &mut used),
                    ty: format!("indexmap::IndexMap<String, {}>", ty(extra)),
                    attrs: vec!["#[serde(flatten)]".into()],
                    doc: vec!["Other properties.".into()],
                });
            }
            Item::Struct {
                name,
                doc,
                fields: out,
            }
        }
        TypeBody::StringEnum { values } => {
            let mut used = HashSet::new();
            let variants = values
                .iter()
                .map(|v| (unique_variant(v, &mut used), format!("{v:?}")))
                .collect();
            Item::StringEnum {
                name,
                doc,
                variants,
            }
        }
        TypeBody::Tagged {
            tag,
            variants,
            unknown,
            content,
        } => Item::Tagged {
            name,
            doc,
            tag: tag.as_ref().map(|t| format!("{t:?}")),
            content: content.as_ref().map(|c| format!("{c:?}")),
            variants: variants
                .iter()
                .map(|v| RVariant {
                    name: v.name.clone(),
                    ty: v.ty.as_ref().map(ty),
                    tag: v.tag_value.as_ref().map(value_expr),
                })
                .collect(),
            unknown: unknown.clone(),
        },
        TypeBody::Untagged { variants } => Item::Untagged {
            name,
            doc,
            variants: variants
                .iter()
                .map(|v| RVariant {
                    name: v.name.clone(),
                    ty: v.ty.as_ref().filter(|t| **t != TypeRef::Null).map(ty),
                    tag: None,
                })
                .collect(),
        },
        TypeBody::Alias { target } => Item::Alias {
            name,
            doc,
            ty: ty(target),
        },
    }
}

fn field(
    f: &Field,
    owner: &str,
    boxed: &BTreeSet<(String, String)>,
    used: &mut HashSet<String>,
) -> RField {
    let rust_name = unique_field(&f.name, used);
    let (inner, optional) = match &f.ty {
        TypeRef::Nullable(inner) => (inner.as_ref(), true),
        other => (other, !f.required),
    };
    let mut inner_ty = ty(inner);
    if boxed.contains(&(owner.to_owned(), f.name.clone())) {
        inner_ty = format!("Box<{inner_ty}>");
    }
    let mut attrs = Vec::new();
    let bare = rust_name.trim_start_matches("r#");
    if bare != f.name {
        attrs.push(format!("#[serde(rename = {:?})]", f.name));
    }
    if !f.required {
        attrs.push("#[serde(default, skip_serializing_if = \"Option::is_none\")]".into());
    }
    let mut doc = doc_lines(f.doc.as_deref());
    if let Some(value) = &f.const_value {
        doc.push(format!("Always `{value}`."));
    }
    RField {
        name: rust_name,
        ty: if optional {
            format!("Option<{inner_ty}>")
        } else {
            inner_ty
        },
        attrs,
        doc,
    }
}

/// The Rust type of a type reference.
fn ty(t: &TypeRef) -> String {
    match t {
        TypeRef::String => "String".into(),
        TypeRef::Integer {
            bits32: true,
            unsigned: false,
        } => "i32".into(),
        TypeRef::Integer {
            bits32: false,
            unsigned: false,
        } => "i64".into(),
        TypeRef::Integer {
            bits32: true,
            unsigned: true,
        } => "u32".into(),
        TypeRef::Integer {
            bits32: false,
            unsigned: true,
        } => "u64".into(),
        TypeRef::Bytes { base64: false } => "Vec<u8>".into(),
        TypeRef::Bytes { base64: true } => "Base64Bytes".into(),
        TypeRef::Uuid => "uuid::Uuid".into(),
        TypeRef::DateTime => "chrono::DateTime<chrono::Utc>".into(),
        TypeRef::Number => "f64".into(),
        TypeRef::Boolean => "bool".into(),
        TypeRef::Any => "serde_json::Value".into(),
        TypeRef::Null => "()".into(),
        TypeRef::Named(n) => n.clone(),
        TypeRef::List(inner) => format!("Vec<{}>", ty(inner)),
        // IndexMap keeps the key order of the received object (GNA-T-0060).
        TypeRef::Map(inner) => format!("indexmap::IndexMap<String, {}>", ty(inner)),
        TypeRef::Nullable(inner) => format!("Option<{}>", ty(inner)),
    }
}

/// A Rust expression that makes `value` as a `serde_json::Value`.
fn value_expr(value: &Value) -> String {
    match value {
        Value::String(s) => format!("serde_json::Value::from({s:?})"),
        other => format!("serde_json::json!({other})"),
    }
}

fn doc_lines(doc: Option<&str>) -> Vec<String> {
    doc.map(|d| d.trim().lines().map(|l| l.trim_end().to_owned()).collect())
        .unwrap_or_default()
}

const KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "dyn", "else", "enum", "false", "fn",
    "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref",
    "return", "static", "struct", "trait", "true", "type", "unsafe", "use", "where", "while",
    "abstract", "become", "box", "do", "final", "gen", "macro", "override", "priv", "try",
    "typeof", "unsized", "virtual", "yield",
];
/// Keywords that cannot be raw identifiers.
const NOT_RAW: &[&str] = &["self", "Self", "super", "crate", "extern", "_"];

fn unique_field(json_name: &str, used: &mut HashSet<String>) -> String {
    let mut base = json_name.to_snake_case();
    if base.is_empty() || base.starts_with(|c: char| c.is_ascii_digit()) {
        base = format!("field_{base}");
    }
    if NOT_RAW.contains(&base.as_str()) {
        base.push('_');
    }
    let mut name = base.clone();
    let mut n = 2;
    while !used.insert(name.clone()) {
        name = format!("{base}_{n}");
        n += 1;
    }
    if KEYWORDS.contains(&name.as_str()) {
        format!("r#{name}")
    } else {
        name
    }
}

fn unique_variant(value: &str, used: &mut HashSet<String>) -> String {
    let mut base = value.to_upper_camel_case();
    if base.is_empty() {
        base = "Empty".into();
    } else if !base.starts_with(|c: char| c.is_ascii_alphabetic()) {
        base = format!("V{base}");
    }
    if base == "Self" {
        base = "SelfValue".into();
    }
    let mut name = base.clone();
    let mut n = 2;
    while !used.insert(fold(&name)) {
        name = format!("{base}{n}");
        n += 1;
    }
    name
}

/// The struct fields `(struct, field)` that need a `Box`: the field's type
/// leads back to the struct with no `Vec` or map between.
fn boxed_fields(model: &Model) -> BTreeSet<(String, String)> {
    let mut direct: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for def in &model.types {
        let mut deps = Vec::new();
        match &def.body {
            TypeBody::Struct { fields, .. } => {
                for f in fields.iter().filter(|f| !f.is_tag) {
                    direct_names(&f.ty, &mut deps);
                }
            }
            TypeBody::Tagged { variants, .. } | TypeBody::Untagged { variants } => {
                for v in variants {
                    if let Some(t) = &v.ty {
                        direct_names(t, &mut deps);
                    }
                }
            }
            TypeBody::Alias { target } => direct_names(target, &mut deps),
            TypeBody::StringEnum { .. } => {}
        }
        direct.insert(&def.name, deps);
    }
    let reaches = |from: &str, to: &str| {
        let mut seen = HashSet::new();
        let mut stack = vec![from];
        while let Some(n) = stack.pop() {
            if n == to {
                return true;
            }
            if seen.insert(n) {
                stack.extend(direct.get(n).into_iter().flatten().copied());
            }
        }
        false
    };
    let mut out = BTreeSet::new();
    for def in &model.types {
        if let TypeBody::Struct { fields, .. } = &def.body {
            for f in fields.iter().filter(|f| !f.is_tag) {
                let mut deps = Vec::new();
                direct_names(&f.ty, &mut deps);
                if deps.iter().any(|d| reaches(d, &def.name)) {
                    out.insert((def.name.clone(), f.name.clone()));
                }
            }
        }
    }
    out
}

/// The named types that `t` holds directly: not in a list or a map.
fn direct_names<'a>(t: &'a TypeRef, out: &mut Vec<&'a str>) {
    match t {
        TypeRef::Named(n) => out.push(n),
        TypeRef::Nullable(inner) => direct_names(inner, out),
        _ => {}
    }
}

/// The files of the Rust SDK crate.
pub fn package(
    ir: &gna_ir::Ir,
    model: &Model,
    options: &crate::package::PackageOptions,
) -> Vec<crate::package::File> {
    package_with(ir, model, options, &Templates::builtin(Lang::Rust))
        .expect("the built-in templates render")
}

/// [`package`] with a template set that may hold overrides (GNA-T-0047).
pub fn package_with(
    ir: &gna_ir::Ir,
    model: &Model,
    options: &crate::package::PackageOptions,
    templates: &Templates,
) -> Result<Vec<crate::package::File>, TemplateError> {
    // The names of this language (GNA-T-0059).
    let renamed = model.for_lang(Lang::Rust).0;
    let model = &renamed;
    use crate::package::File;
    let name = options
        .name
        .clone()
        .unwrap_or_else(|| crate::package::package_name(&ir.info.title, '-'));
    let mut extra_deps = String::new();
    if model.uses(|t| matches!(t, TypeRef::Uuid)) {
        extra_deps.push_str("uuid = { version = \"1\", features = [\"serde\"] }\n");
    }
    if uses_map(model) {
        extra_deps.push_str(INDEXMAP_DEPENDENCY);
        extra_deps.push('\n');
    }
    if model.uses(|t| matches!(t, TypeRef::DateTime)) {
        extra_deps.push_str(
            "chrono = { version = \"0.4\", default-features = false, features = [\"serde\", \"std\"] }\n",
        );
    }
    for dep in &options.rust_dependencies {
        extra_deps.push_str(dep.trim_end());
        extra_deps.push('\n');
    }
    // No runtime dependency: the crate carries its runtime, and gets the
    // runtime's own dependencies (GNA-A-0004).
    let (runtime_deps, runtime_sections) = if options.types_only {
        (
            String::new(),
            format!("\n[features]\ndefault = [\"preserve_order\"]\n{PRESERVE_ORDER_FEATURE}"),
        )
    } else {
        runtime_dependencies()
    };
    let what = if options.types_only {
        "Types"
    } else {
        "Client SDK"
    };
    let version = options.version();
    let description = format!(
        "{what} for {} {}, generated by gna",
        ir.info.title, ir.info.version
    );
    let cargo = templates.render(
        "Cargo.toml.j2",
        minijinja::context! {
            name => &name,
            name_lit => format!("{name:?}"),
            version => &version,
            version_lit => format!("{version:?}"),
            description => &description,
            description_lit => format!("{description:?}"),
            types_only => options.types_only,
            runtime_dependencies => runtime_deps,
            extra_dependencies => extra_deps,
            runtime_sections,
        },
    )?;
    let lib = templates.render(
        "lib.rs.j2",
        minijinja::context! {
            title => ir.info.title.lines().next().unwrap_or_default(),
            version => &ir.info.version,
            types_only => options.types_only,
        },
    )?;
    let mut files = vec![
        File {
            path: "Cargo.toml".into(),
            contents: cargo,
        },
        File {
            path: "src/lib.rs".into(),
            contents: lib,
        },
        File {
            path: "src/types.rs".into(),
            contents: types_with(model, &ir.info.title, &ir.info.version, templates)?,
        },
    ];
    if !options.types_only {
        files.push(File {
            path: "src/client.rs".into(),
            contents: client_with(ir, model, templates)?,
        });
        for entry in builtin(Lang::Rust)
            .iter()
            .filter(|b| b.kind == Kind::Copied)
        {
            files.push(File {
                path: format!("src/{}", entry.name),
                contents: templates.text(entry.name).to_owned(),
            });
        }
    }
    Ok(files)
}

/// The dependency line of the maps of a crate (GNA-T-0060).
pub const INDEXMAP_DEPENDENCY: &str = "indexmap = { version = \"2\", features = [\"serde\"] }";

/// The model has a map: a map type, or a struct with other properties.
pub fn uses_map(model: &Model) -> bool {
    model.uses(|t| matches!(t, TypeRef::Map(_)))
        || model
            .types
            .iter()
            .any(|d| matches!(&d.body, TypeBody::Struct { extra: Some(_), .. }))
}

const RUNTIME_MANIFEST: &str = include_str!("../../../gna-runtime/Cargo.toml");

/// The files of the built-in runtime module: `src/runtime/`.
pub fn runtime_files() -> Vec<crate::package::File> {
    builtin(Lang::Rust)
        .iter()
        .filter(|b| b.kind == Kind::Copied)
        .map(|b| crate::package::File {
            path: format!("src/{}", b.name),
            contents: b.text.to_owned(),
        })
        .collect()
}

/// The feature of a generated crate that keeps the key order of JSON
/// objects: serde_json's `preserve_order`, on by default (GNA-T-0060).
pub const PRESERVE_ORDER_FEATURE: &str = "# Keep the key order of JSON objects, as sent (GNA-T-0060). Without it the\n# union code sorts the keys. Turn it off with default-features = false.\npreserve_order = [\"serde_json/preserve_order\"]\n";

/// The runtime's dependencies, from its own Cargo.toml: the lines of its
/// `[dependencies]` (less serde and serde_json, which every crate has), and
/// its target tables and `[features]` as text to append. The features get
/// `preserve_order`, on by default.
pub fn runtime_dependencies() -> (String, String) {
    let targets =
        |section: &str| section.starts_with("[target.") && section.ends_with(".dependencies]");
    let mut deps = String::new();
    let mut sections = String::new();
    let mut defaults: Vec<String> = Vec::new();
    let mut features = String::new();
    let mut section = "";
    for line in RUNTIME_MANIFEST.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = trimmed;
            if targets(section) {
                sections.push('\n');
                sections.push_str(line);
                sections.push('\n');
            }
        } else if trimmed.is_empty()
            // A comment of the runtime's manifest may belong to the next
            // section; it would mislead here.
            || trimmed.starts_with('#')
            || trimmed.starts_with("serde.workspace")
            || trimmed.starts_with("serde_json.workspace")
        {
            // Skipped. Every crate already has serde and serde_json.
        } else if section == "[dependencies]" {
            assert!(
                !trimmed.contains(".workspace"),
                "a runtime dependency from the workspace cannot be copied: {trimmed}"
            );
            deps.push_str(line);
            deps.push('\n');
        } else if targets(section) {
            sections.push_str(line);
            sections.push('\n');
        } else if section == "[features]" {
            if let Some(list) = trimmed.strip_prefix("default = ") {
                defaults = list
                    .trim_matches(|c| c == '[' || c == ']')
                    .split(',')
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .collect();
            } else {
                features.push_str(line);
                features.push('\n');
            }
        }
    }
    defaults.push("\"preserve_order\"".into());
    sections.push_str(&format!(
        "\n[features]\ndefault = [{}]\n{features}{PRESERVE_ORDER_FEATURE}",
        defaults.join(", ")
    ));
    (deps, sections)
}

#[derive(Serialize)]
struct ClientView {
    name: String,
    channel: String,
    address: Option<String>,
    doc: Vec<String>,
    /// The address as a Rust string literal.
    path: String,
    /// `(rust name, "{placeholder}" literal)`.
    params: Vec<(String, String)>,
    inbound: String,
    outbound: String,
    has_inbound: bool,
    has_outbound: bool,
    sends: Vec<SendView>,
    /// `request_x` methods (GNA-T-0085).
    requests: Vec<RequestView>,
    stop_codes: Vec<u16>,
    /// Close codes that end the client with no error.
    end_codes: Vec<u16>,
    /// The largest message from the document (`x-gna-max-message-bytes`).
    max_message_bytes: Option<u64>,
    /// `none`, `all` or `some` of the outbound messages go in binary frames.
    binary: &'static str,
    /// The match patterns of the binary variants, for `some`.
    binary_patterns: Vec<String>,
}

/// Which outbound variants go in binary frames: `none`, `all` or `some`,
/// with the binary variants.
pub(crate) fn binary_mode(
    model: &Model,
    outbound: Option<&String>,
) -> (&'static str, Vec<crate::model::Variant>) {
    let Some(TypeDef {
        body: TypeBody::Tagged { variants, .. },
        ..
    }) = outbound.and_then(|n| model.types.iter().find(|d| &d.name == n))
    else {
        return ("none", Vec::new());
    };
    let binary: Vec<_> = variants.iter().filter(|v| v.binary).cloned().collect();
    match binary.len() {
        0 => ("none", binary),
        n if n == variants.len() => ("all", binary),
        _ => ("some", binary),
    }
}

#[derive(Serialize)]
struct SendView {
    method: String,
    variant: String,
    ty: Option<String>,
}

/// A `request_x` method: send a message and wait for its reply
/// (GNA-T-0085).
#[derive(Serialize)]
struct RequestView {
    method: String,
    variant: String,
    ty: Option<String>,
    /// The reply union type.
    reply: String,
    /// The JSON pointers as Rust string literals, and as text for docs.
    request: String,
    reply_pointer: String,
    pointer: String,
    string_id: bool,
    /// In order, with no correlation ID (GNA-T-0088): the tag literal and the
    /// tag values as JSON.
    fifo: bool,
    fifo_tag: Option<String>,
    fifo_values: Vec<String>,
}

/// The `client.rs` module of the Rust SDK.
pub fn client(ir: &gna_ir::Ir, model: &Model) -> String {
    client_with(ir, model, &Templates::builtin(Lang::Rust)).expect("the built-in template renders")
}

/// [`client`] with a template set that may hold overrides.
pub fn client_with(
    ir: &gna_ir::Ir,
    model: &Model,
    templates: &Templates,
) -> Result<String, TemplateError> {
    // The names of this language (GNA-T-0059).
    let renamed = model.for_lang(Lang::Rust).0;
    let model = &renamed;
    let mut clients = Vec::new();
    for channel in &model.channels {
        if channel.inbound.is_none() && channel.outbound.is_none() {
            continue;
        }
        let name = channel
            .client_name
            .clone()
            .expect("a channel with messages has a client");
        let address = channel.address.clone();
        let mut used_params = HashSet::new();
        let params = address
            .as_deref()
            .map(crate::package::address_params)
            .unwrap_or_default()
            .into_iter()
            .map(|p| {
                let mut rust = unique_field(&p, &mut used_params);
                if rust == "server" {
                    rust = "server_".into();
                }
                (rust, format!("{:?}", format!("{{{p}}}")))
            })
            .collect();
        let sends = match channel
            .outbound
            .as_ref()
            .and_then(|n| model.types.iter().find(|d| &d.name == n))
        {
            Some(TypeDef {
                body: TypeBody::Tagged { variants, .. },
                ..
            }) => {
                let mut used = HashSet::new();
                variants
                    .iter()
                    .map(|v| SendView {
                        method: unique_field(
                            &format!("send_{}", v.name.to_snake_case()),
                            &mut used,
                        ),
                        variant: v.name.clone(),
                        ty: v.ty.as_ref().map(ty),
                    })
                    .collect()
            }
            _ => Vec::new(),
        };
        let mut used_requests = HashSet::new();
        let requests = channel
            .requests
            .iter()
            .filter_map(|r| {
                let send = sends.iter().find(|s| s.variant == r.variant)?;
                Some(RequestView {
                    method: unique_field(
                        &format!("request_{}", r.variant.to_snake_case()),
                        &mut used_requests,
                    ),
                    variant: r.variant.clone(),
                    ty: send.ty.clone(),
                    reply: r.reply.clone(),
                    request: format!("{:?}", r.request_pointer),
                    reply_pointer: format!("{:?}", r.reply_pointer),
                    pointer: r.request_pointer.clone(),
                    string_id: r.string_id,
                    fifo: r.fifo,
                    fifo_tag: r.reply_tag.as_ref().map(|t| format!("{t:?}")),
                    fifo_values: r.reply_tag_values.iter().map(|v| v.to_string()).collect(),
                })
            })
            .collect();
        let description = ir
            .channels
            .iter()
            .find(|c| c.name == channel.name)
            .and_then(|c| c.description.as_deref());
        clients.push(ClientView {
            name,
            channel: channel.name.clone(),
            doc: doc_lines(description),
            path: format!("{:?}", address.as_deref().unwrap_or("")),
            address,
            params,
            inbound: channel
                .inbound
                .clone()
                .unwrap_or_else(|| "serde_json::Value".into()),
            outbound: channel
                .outbound
                .clone()
                .unwrap_or_else(|| "serde_json::Value".into()),
            has_inbound: channel.inbound.is_some(),
            has_outbound: channel.outbound.is_some(),
            sends,
            requests,
            stop_codes: channel.stop_close_codes.clone(),
            end_codes: channel.end_close_codes.clone(),
            max_message_bytes: channel.max_message_bytes,
            binary: binary_mode(model, channel.outbound.as_ref()).0,
            binary_patterns: binary_mode(model, channel.outbound.as_ref())
                .1
                .iter()
                .map(|v| {
                    let out = channel.outbound.as_deref().unwrap_or_default();
                    if v.ty.is_some() {
                        format!("{out}::{}(_)", v.name)
                    } else {
                        format!("{out}::{}", v.name)
                    }
                })
                .collect(),
        });
    }
    let mut used_consts = HashSet::new();
    let mut used_fns = HashSet::new();
    let mut servers: Vec<(String, String)> = Vec::new();
    let mut server_functions: Vec<ServerFnView> = Vec::new();
    for server in crate::package::ws_servers(ir) {
        if let Some(url) = &server.constant {
            let mut c = heck::ToShoutySnakeCase::to_shouty_snake_case(server.name.as_str());
            if c.is_empty() || !c.starts_with(|ch: char| ch.is_ascii_alphabetic()) {
                c = format!("SERVER_{c}");
            }
            let mut unique = c.clone();
            let mut n = 2;
            while !used_consts.insert(unique.clone()) {
                unique = format!("{c}_{n}");
                n += 1;
            }
            servers.push((unique, format!("{url:?}")));
        }
        if server.variables.is_empty() {
            continue;
        }
        let mut used_params = HashSet::new();
        server_functions.push(ServerFnView {
            name: unique_field(&server.name, &mut used_fns),
            server: server.name.clone(),
            url: format!("{:?}", server.template),
            template: server.template.clone(),
            params: server
                .variables
                .iter()
                .map(|v| ServerParamView {
                    ident: unique_field(&v.name, &mut used_params),
                    name: format!("{:?}", v.name),
                    placeholder: format!("{:?}", format!("{{{}}}", v.name)),
                    allowed: v.allowed.iter().map(|a| format!("{a:?}")).collect(),
                })
                .collect(),
        });
    }
    templates.render(
        "client.rs.j2",
        minijinja::context! {
            title => ir.info.title.lines().next().unwrap_or_default(),
            version => &ir.info.version,
            servers,
            server_functions,
            clients,
            auth => rust_auth(ir),
        },
    )
}

/// A URL helper of a server with variables (GNA-T-0090).
#[derive(Serialize)]
struct ServerFnView {
    name: String,
    /// The server name, as in the document.
    server: String,
    /// The URL template as a Rust string literal.
    url: String,
    /// The URL template, for docs.
    template: String,
    params: Vec<ServerParamView>,
}

#[derive(Serialize)]
struct ServerParamView {
    ident: String,
    /// The variable name as a Rust string literal.
    name: String,
    /// `{name}` as a Rust string literal.
    placeholder: String,
    /// The allowed values as Rust string literals.
    allowed: Vec<String>,
}

#[derive(Serialize)]
struct AuthView {
    name: String,
    scheme: String,
    kind: &'static str,
    /// The header or query name as a Rust string literal.
    param: Option<String>,
    doc: Vec<String>,
}

fn rust_auth(ir: &gna_ir::Ir) -> Vec<AuthView> {
    let mut used = HashSet::new();
    crate::package::auth_helpers(ir)
        .into_iter()
        .map(|h| AuthView {
            name: unique_field(&h.scheme, &mut used),
            scheme: h.scheme.clone(),
            kind: h.kind,
            param: h.param.map(|p| format!("{p:?}")),
            doc: doc_lines(h.description.as_deref())
                .into_iter()
                .map(|l| l.replace('\n', " "))
                .collect(),
        })
        .collect()
}
