//! The TypeScript emitter: plain types, with no runtime validation library.
//!
//! The emitter turns the type model into a view of ready-made strings, and a
//! MiniJinja template lays them out. The output need not be prettier-clean
//! (COLLIERY-I-0709).
//!
//! A tagged union is a discriminated union plus an unknown member whose tag
//! is the module's `unknownMessage` symbol, so a `switch` on the tag still
//! narrows. `decode<Union>` checks only the tag: it is not full validation.

use serde::Serialize;
use serde_json::Value;

use crate::model::{Field, Model, TypeBody, TypeDef, TypeRef};
use crate::templates::{Kind, Lang, TemplateError, Templates, builtin};

/// The `types.ts` module of the TypeScript SDK.
pub fn types(model: &Model, title: &str, version: &str) -> String {
    types_with(model, title, version, &Templates::builtin(Lang::TypeScript))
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
    let renamed = model.for_lang(Lang::TypeScript).0;
    let model = &renamed;
    let items: Vec<Item> = model.types.iter().map(|def| item(def, model)).collect();
    let base64 = model.types.iter().any(|d| match &d.body {
        TypeBody::Struct { fields, extra } => {
            fields.iter().any(|f| has_base64(&f.ty)) || extra.as_ref().is_some_and(has_base64)
        }
        TypeBody::Alias { target } => has_base64(target),
        _ => false,
    });
    templates.render(
        "types.ts.j2",
        minijinja::context! {
            title => line(title),
            version => line(version),
            items,
            base64,
        },
    )
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Item {
    Interface {
        name: String,
        doc: Vec<String>,
        fields: Vec<TsField>,
        /// An index signature for other properties.
        index: bool,
    },
    Alias {
        name: String,
        doc: Vec<String>,
        ty: String,
    },
    Tagged {
        name: String,
        doc: Vec<String>,
        /// The tag property as a TS property key, or `None` for one member.
        tag_key: Option<String>,
        /// The tag property as a TS string literal.
        tag_lit: Option<String>,
        members: Vec<Member>,
        unknown: String,
    },
}

#[derive(Serialize)]
struct TsField {
    key: String,
    optional: bool,
    ty: String,
    doc: Vec<String>,
}

#[derive(Serialize)]
struct Member {
    ty: String,
    /// The tag value as a TS literal.
    tag: Option<String>,
    /// A member that is itself a tagged union: its name. Its decoder runs,
    /// and the outer tag is set on what it gives, its unknown included
    /// (GNA-T-0055).
    nested: Option<String>,
}

/// The name of `t` when it names a tagged union with a tag.
fn nested_union(t: &TypeRef, model: &Model) -> Option<String> {
    let TypeRef::Named(name) = t else {
        return None;
    };
    model
        .types
        .iter()
        .find(|d| &d.name == name)
        .filter(|d| matches!(&d.body, TypeBody::Tagged { tag: Some(_), .. }))
        .map(|d| d.name.clone())
}

fn item(def: &TypeDef, model: &Model) -> Item {
    let name = def.name.clone();
    let doc = doc_lines(def.doc.as_deref());
    match &def.body {
        TypeBody::Struct { fields, extra } => Item::Interface {
            name,
            doc,
            // The tag is not a field of the message: the union adds it, as in
            // Rust and Python (GNA-T-0056).
            fields: fields.iter().filter(|f| !f.is_tag).map(field).collect(),
            index: extra.is_some(),
        },
        TypeBody::StringEnum { values } => Item::Alias {
            name,
            doc,
            ty: values
                .iter()
                .map(|v| ts_str(v))
                .collect::<Vec<_>>()
                .join(" | "),
        },
        TypeBody::Alias { target } => Item::Alias {
            name,
            doc,
            ty: ty(target),
        },
        TypeBody::Untagged { variants } => Item::Alias {
            name,
            doc,
            ty: variants
                .iter()
                .map(|v| v.ty.as_ref().map(ty).unwrap_or_else(|| "null".into()))
                .collect::<Vec<_>>()
                .join(" | "),
        },
        TypeBody::Tagged {
            tag,
            variants,
            unknown,
            content,
        } => Item::Tagged {
            unknown: format!("{name}{unknown}"),
            name,
            doc,
            tag_key: tag.as_deref().map(key),
            tag_lit: tag.as_deref().map(ts_str),
            members: variants
                .iter()
                .map(|v| {
                    let nested = match (&v.ty, tag, &v.tag_value) {
                        (Some(t), Some(_), Some(_)) if content.is_none() => nested_union(t, model),
                        _ => None,
                    };
                    Member {
                        ty: match (&v.ty, tag, &v.tag_value) {
                            // A nested union: each of its members, its unknown
                            // included, has the outer tag too, so a switch on
                            // the outer tag narrows (GNA-T-0055).
                            (Some(t), Some(tag), Some(value)) if nested.is_some() => {
                                format!("({}) & {{ {}: {} }}", ty(t), key(tag), ts_value(value))
                            }
                            // Adjacent tagging: the envelope with the body.
                            (Some(t), Some(tag), Some(value)) if content.is_some() => format!(
                                "{{ {}: {}; {}: {} }}",
                                key(tag),
                                ts_value(value),
                                key(content.as_deref().unwrap_or_default()),
                                ty(t)
                            ),
                            // A member: the message with its tag (GNA-T-0056).
                            (Some(t), Some(tag), Some(value)) => {
                                format!("{} & {{ {}: {} }}", ty(t), key(tag), ts_value(value))
                            }
                            (Some(t), _, _) => ty(t),
                            // A message with no payload: an object with the tag.
                            (None, Some(tag), Some(value)) => {
                                format!("{{ {}: {} }}", key(tag), ts_value(value))
                            }
                            (None, _, _) => "null".into(),
                        },
                        tag: v.tag_value.as_ref().map(ts_value),
                        nested,
                    }
                })
                .collect(),
        },
    }
}

fn field(f: &Field) -> TsField {
    let mut doc = doc_lines(f.doc.as_deref());
    let ty = match &f.const_value {
        Some(value) if f.required => ts_value(value),
        Some(value) => {
            doc.push(format!("Always `{value}`."));
            ty(&f.ty)
        }
        None => ty(&f.ty),
    };
    if has_base64(&f.ty) {
        doc.push("Base64 text: `decodeBase64` gives the bytes, `encodeBase64` makes it.".into());
    }
    TsField {
        key: key(&f.name),
        optional: !f.required,
        ty,
        doc,
    }
}

fn ty(t: &TypeRef) -> String {
    match t {
        TypeRef::String => "string".into(),
        TypeRef::Integer { .. } | TypeRef::Number => "number".into(),
        // Plain types: the JSON form, with no conversion.
        TypeRef::Bytes { base64: false } => "Array<number>".into(),
        TypeRef::Bytes { base64: true } | TypeRef::Uuid | TypeRef::DateTime => "string".into(),
        TypeRef::Boolean => "boolean".into(),
        TypeRef::Any => "unknown".into(),
        TypeRef::Null => "null".into(),
        TypeRef::Named(n) => n.clone(),
        TypeRef::List(inner) => format!("Array<{}>", ty(inner)),
        TypeRef::Map(inner) => format!("Record<string, {}>", ty(inner)),
        TypeRef::Nullable(inner) => format!("{} | null", ty(inner)),
    }
}

/// The type holds a `contentEncoding: base64` string.
fn has_base64(t: &TypeRef) -> bool {
    match t {
        TypeRef::Bytes { base64 } => *base64,
        TypeRef::List(inner) | TypeRef::Map(inner) | TypeRef::Nullable(inner) => has_base64(inner),
        _ => false,
    }
}

/// A property key: the name when it is an identifier, else a string literal.
fn key(name: &str) -> String {
    let ident = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
    if ident { name.to_owned() } else { ts_str(name) }
}

/// A TS string literal. JSON string syntax is valid TS.
/// A URL helper of a server with variables (GNA-T-0090).
#[derive(serde::Serialize)]
struct ServerFnView {
    name: String,
    server: String,
    /// The URL template as a string literal.
    url: String,
    template: String,
    params: Vec<ServerParamView>,
}

#[derive(serde::Serialize)]
struct ServerParamView {
    ident: String,
    /// The variable name, raw and as a string literal.
    raw: String,
    name: String,
    placeholder: String,
    /// The default as a string literal.
    default: Option<String>,
    allowed: Vec<String>,
}

fn ts_str(s: &str) -> String {
    serde_json::to_string(s).expect("a string serializes")
}

/// A TS literal type of a JSON value.
fn ts_value(v: &Value) -> String {
    v.to_string()
}

fn doc_lines(doc: Option<&str>) -> Vec<String> {
    doc.map(|d| {
        d.trim()
            .lines()
            .map(|l| l.trim_end().replace("*/", "*\\/"))
            .collect()
    })
    .unwrap_or_default()
}

fn line(s: &str) -> String {
    s.lines().next().unwrap_or_default().to_owned()
}

/// The files of the TypeScript SDK package.
pub fn package(
    ir: &gna_ir::Ir,
    model: &Model,
    options: &crate::package::PackageOptions,
) -> Vec<crate::package::File> {
    package_with(ir, model, options, &Templates::builtin(Lang::TypeScript))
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
    let renamed = model.for_lang(Lang::TypeScript).0;
    let model = &renamed;
    use crate::package::File;
    let name = options
        .name
        .clone()
        .unwrap_or_else(|| crate::package::package_name(&ir.info.title, '-'));
    let what = if options.types_only {
        "Types"
    } else {
        "Client SDK"
    };
    let version = options.version();
    let description = format!(
        "{what} for {} {}, generated by gna",
        line(&ir.info.title),
        ir.info.version
    );
    let json = |s: &str| serde_json::to_string(s).expect("a string serializes");
    // No runtime dependency: the package carries its runtime (GNA-A-0004).
    let package_json = templates.render(
        "package.json.j2",
        minijinja::context! {
            name => &name,
            name_lit => json(&name),
            version => &version,
            version_lit => json(&version),
            description => &description,
            description_lit => json(&description),
            types_only => options.types_only,
        },
    )?;
    let tsconfig = templates.render(
        "tsconfig.json.j2",
        minijinja::context! { types_only => options.types_only },
    )?;
    let index = templates.render(
        "index.ts.j2",
        minijinja::context! {
            title => line(&ir.info.title),
            version => line(&ir.info.version),
            types_only => options.types_only,
        },
    )?;
    let mut files = vec![
        File {
            path: "package.json".into(),
            contents: package_json,
        },
        File {
            path: "tsconfig.json".into(),
            contents: tsconfig,
        },
        File {
            path: "src/index.ts".into(),
            contents: index,
        },
        File {
            path: "src/types.ts".into(),
            contents: types_with(model, &ir.info.title, &ir.info.version, templates)?,
        },
    ];
    if !options.types_only {
        files.push(File {
            path: "src/client.ts".into(),
            contents: client_with(ir, model, templates)?,
        });
        for entry in builtin(Lang::TypeScript)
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

#[derive(Serialize)]
struct ClientView {
    name: String,
    channel: String,
    address: Option<String>,
    doc: Vec<String>,
    path: String,
    params: Vec<(String, String)>,
    inbound: Option<String>,
    outbound: Option<String>,
    sends: Vec<SendView>,
    /// `requestX` methods (GNA-T-0085).
    requests: Vec<RequestView>,
    stop_codes: Vec<u16>,
    /// Close codes that end the client with no error.
    end_codes: Vec<u16>,
    /// The largest message from the document (`x-gna-max-message-bytes`).
    max_message_bytes: Option<u64>,
    /// The TS expression that says whether `value` goes in a binary frame.
    binary_expr: String,
}

/// A `requestX` method (GNA-T-0085).
#[derive(Serialize)]
struct RequestView {
    method: String,
    variant: String,
    ty: Option<String>,
    /// The expression of the message to send, as in `sendX`.
    expr: String,
    reply: String,
    /// The JSON pointers as TS literals, and as text for docs.
    request: String,
    reply_pointer: String,
    pointer: String,
    string_id: &'static str,
    /// In order (GNA-T-0088): the tag literal (or `null`) and the tag values.
    fifo: bool,
    fifo_tag: String,
    fifo_values: Vec<String>,
}

#[derive(Serialize)]
struct SendView {
    method: String,
    variant: String,
    ty: Option<String>,
    make: String,
    /// Adjacent tagging: the expression that wraps `payload` (the body).
    wrap: Option<String>,
}

const TS_RESERVED: &[&str] = &[
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "new",
    "null",
    "return",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
    "let",
    "static",
    "implements",
    "interface",
    "package",
    "private",
    "protected",
    "public",
    "await",
    "server",
    "options",
];

fn camel(name: &str, used: &mut std::collections::HashSet<String>) -> String {
    use heck::ToLowerCamelCase;
    let mut base = name.to_lower_camel_case();
    if base.is_empty() || !base.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        base = format!(
            "p{}",
            heck::ToUpperCamelCase::to_upper_camel_case(base.as_str())
        );
    }
    if TS_RESERVED.contains(&base.as_str()) {
        base.push('_');
    }
    let mut out = base.clone();
    let mut n = 2;
    while !used.insert(out.clone()) {
        out = format!("{base}{n}");
        n += 1;
    }
    out
}

fn names_in(t: &TypeRef, out: &mut Vec<String>) {
    match t {
        TypeRef::Named(n) => out.push(n.clone()),
        TypeRef::List(i) | TypeRef::Map(i) | TypeRef::Nullable(i) => names_in(i, out),
        _ => {}
    }
}

/// The `client.ts` module of the TypeScript SDK.
pub fn client(ir: &gna_ir::Ir, model: &Model) -> String {
    client_with(ir, model, &Templates::builtin(Lang::TypeScript))
        .expect("the built-in template renders")
}

/// [`client`] with a template set that may hold overrides.
pub fn client_with(
    ir: &gna_ir::Ir,
    model: &Model,
    templates: &Templates,
) -> Result<String, TemplateError> {
    // The names of this language (GNA-T-0059).
    let renamed = model.for_lang(Lang::TypeScript).0;
    let model = &renamed;
    let mut imports: std::collections::BTreeSet<String> = Default::default();
    let mut clients = Vec::new();
    for channel in &model.channels {
        if channel.inbound.is_none() && channel.outbound.is_none() {
            continue;
        }
        let name = channel
            .client_name
            .clone()
            .expect("a channel with messages has a client");
        let mut used_params = Default::default();
        let params = channel
            .address
            .as_deref()
            .map(crate::package::address_params)
            .unwrap_or_default()
            .into_iter()
            .map(|p| (camel(&p, &mut used_params), ts_str(&format!("{{{p}}}"))))
            .collect();
        if let Some(i) = &channel.inbound {
            imports.insert(format!("type {i}"));
            imports.insert(format!("decode{i}"));
        }
        let mut sends = Vec::new();
        if let Some(o) = &channel.outbound {
            imports.insert(format!("type {o}"));
            imports.insert(format!("encode{o}"));
            if let Some(TypeDef {
                body:
                    TypeBody::Tagged {
                        tag,
                        variants,
                        content,
                        ..
                    },
                ..
            }) = model.types.iter().find(|d| &d.name == o)
            {
                let mut used: std::collections::HashSet<String> = [
                    "send",
                    "recv",
                    "close",
                    "state",
                    "url",
                    "connect",
                    "connectWith",
                    "client",
                ]
                .into_iter()
                .map(String::from)
                .collect();
                for v in variants {
                    if let Some(t) = &v.ty {
                        let mut names = Vec::new();
                        names_in(t, &mut names);
                        imports.extend(names.into_iter().map(|n| format!("type {n}")));
                    }
                    sends.push(SendView {
                        method: camel(&format!("send_{}", v.name), &mut used),
                        variant: v.name.clone(),
                        ty: v.ty.as_ref().map(ty),
                        make: match (tag, &v.tag_value) {
                            (Some(tag), Some(value)) => {
                                format!("{{ {}: {} }}", key(tag), ts_value(value))
                            }
                            _ => "null".into(),
                        },
                        wrap: match (content, tag, &v.tag_value, &v.ty) {
                            (Some(content), Some(tag), Some(value), Some(_)) => Some(format!(
                                "{{ {}: {}, {}: payload }}",
                                key(tag),
                                ts_value(value),
                                key(content)
                            )),
                            // The sender adds the tag (GNA-T-0056).
                            (None, Some(tag), Some(value), Some(_)) => Some(format!(
                                "{{ ...payload, {}: {} }}",
                                key(tag),
                                ts_value(value)
                            )),
                            _ => None,
                        },
                    });
                }
            }
        }
        let mut used_requests = std::collections::HashSet::new();
        let requests: Vec<RequestView> = channel
            .requests
            .iter()
            .filter_map(|r| {
                let send = sends.iter().find(|s: &&SendView| s.variant == r.variant)?;
                imports.insert(format!("type {}", r.reply));
                imports.insert(format!("decode{}", r.reply));
                Some(RequestView {
                    method: camel(&format!("request_{}", r.variant), &mut used_requests),
                    variant: r.variant.clone(),
                    ty: send.ty.clone(),
                    expr: match (&send.wrap, &send.ty) {
                        (Some(wrap), _) => wrap.clone(),
                        (None, Some(_)) => "payload".into(),
                        (None, None) => send.make.clone(),
                    },
                    reply: r.reply.clone(),
                    request: ts_str(&r.request_pointer),
                    reply_pointer: ts_str(&r.reply_pointer),
                    pointer: r.request_pointer.replace("*/", "*\\/"),
                    string_id: if r.string_id { "true" } else { "false" },
                    fifo: r.fifo,
                    fifo_tag: r
                        .reply_tag
                        .as_deref()
                        .map(ts_str)
                        .unwrap_or_else(|| "null".into()),
                    fifo_values: r.reply_tag_values.iter().map(ts_value).collect(),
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
            channel: channel.name.replace("*/", "*\\/"),
            address: channel.address.as_deref().map(|a| a.replace("*/", "*\\/")),
            doc: doc_lines(description),
            path: ts_str(channel.address.as_deref().unwrap_or("")),
            params,
            inbound: channel.inbound.clone(),
            outbound: channel.outbound.clone(),
            sends,
            requests,
            stop_codes: channel.stop_close_codes.clone(),
            end_codes: channel.end_close_codes.clone(),
            max_message_bytes: channel.max_message_bytes,
            binary_expr: {
                let (mode, variants) = crate::rust::binary_mode(model, channel.outbound.as_ref());
                let tag = model
                    .types
                    .iter()
                    .find(|d| Some(&d.name) == channel.outbound.as_ref())
                    .and_then(|d| match &d.body {
                        TypeBody::Tagged { tag, .. } => tag.clone(),
                        _ => None,
                    });
                match (mode, tag) {
                    ("all", _) => "true".into(),
                    ("some", Some(tag)) => format!(
                        "([{}] as unknown[]).includes((value as Record<string, unknown>)[{}])",
                        variants
                            .iter()
                            .filter_map(|v| v.tag_value.as_ref().map(ts_value))
                            .collect::<Vec<_>>()
                            .join(", "),
                        ts_str(&tag)
                    ),
                    _ => "false".into(),
                }
            },
        });
    }
    let mut servers: Vec<(String, String)> = Vec::new();
    let mut server_functions: Vec<ServerFnView> = Vec::new();
    let mut used_fns = std::collections::HashSet::new();
    for server in crate::package::ws_servers(ir) {
        if let Some(url) = &server.constant {
            servers.push((key(&server.name), ts_str(url)));
        }
        if server.variables.is_empty() {
            continue;
        }
        let mut used_params = std::collections::HashSet::new();
        server_functions.push(ServerFnView {
            name: camel(&format!("server_{}", server.name), &mut used_fns),
            server: server.name.clone(),
            url: ts_str(&server.template),
            template: server.template.clone(),
            params: server
                .variables
                .iter()
                .map(|v| ServerParamView {
                    ident: camel(&v.name, &mut used_params),
                    raw: v.name.clone(),
                    name: ts_str(&v.name),
                    placeholder: ts_str(&format!("{{{}}}", v.name)),
                    default: v.default.as_deref().map(ts_str),
                    allowed: v.allowed.iter().map(|a| ts_str(a)).collect(),
                })
                .collect(),
        });
    }
    // `type X` and `X` both: keep the value import.
    let values: Vec<String> = imports
        .iter()
        .filter(|i| !i.starts_with("type "))
        .cloned()
        .collect();
    let imports: Vec<String> = imports
        .into_iter()
        .filter(|i| !i.starts_with("type ") || !values.contains(&i[5..].to_owned()))
        .collect();
    templates.render(
        "client.ts.j2",
        minijinja::context! {
            title => line(&ir.info.title),
            version => line(&ir.info.version),
            imports,
            servers,
            server_functions,
            clients,
            auth => typescript_auth(ir),
        },
    )
}

#[derive(Serialize)]
struct AuthView {
    name: String,
    scheme: String,
    kind: &'static str,
    param: Option<String>,
    doc: Vec<String>,
}

fn typescript_auth(ir: &gna_ir::Ir) -> Vec<AuthView> {
    let mut used = std::collections::HashSet::new();
    crate::package::auth_helpers(ir)
        .into_iter()
        .map(|h| AuthView {
            name: camel(&format!("auth_{}", h.scheme), &mut used),
            scheme: h.scheme.replace("*/", "*\\/"),
            kind: h.kind,
            param: h.param.as_deref().map(ts_str),
            doc: doc_lines(h.description.as_deref()),
        })
        .collect()
}
