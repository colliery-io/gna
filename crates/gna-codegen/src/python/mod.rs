//! The Python emitter: pydantic v2 models.
//!
//! The emitter turns the type model into a view of ready-made strings, and a
//! MiniJinja template lays them out. The output need not be ruff-clean
//! (COLLIERY-I-0709).
//!
//! A tagged union is an `Annotated` union with a callable `Discriminator`:
//! a tag that the union does not name selects the union's unknown model,
//! which keeps the raw fields. pydantic's `Field(discriminator=...)` has no
//! such fallback.

use std::collections::{BTreeMap, HashSet};

use heck::ToSnakeCase;
use serde::Serialize;
use serde_json::Value;

use crate::model::{Field, Model, TypeBody, TypeDef, TypeRef};
use crate::templates::{Kind, Lang, TemplateError, Templates, builtin};

/// The tag that selects the unknown model.
const UNKNOWN_TAG: &str = "__unknown__";

/// The `types.py` module of the Python SDK.
pub fn types(model: &Model, title: &str, version: &str) -> String {
    types_with(model, title, version, &Templates::builtin(Lang::Python))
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
    let renamed = model.for_lang(Lang::Python).0;
    let model = &renamed;
    let mut classes = Vec::new();
    let mut aliases = Vec::new();
    let field_names = python_field_names(model);
    for def in &model.types {
        emit(def, &field_names, &mut classes, &mut aliases);
    }
    let aliases = order_aliases(aliases);
    let class_names: Vec<&str> = classes.iter().map(|c: &Class| c.name.as_str()).collect();
    templates.render(
        "types.py.j2",
        minijinja::context! {
            title => py_doc(title),
            version => py_doc(version),
            classes,
            aliases,
            class_names,
            unknown_tag => py_str(UNKNOWN_TAG),
            byte_list => model.uses(|t| matches!(t, TypeRef::Bytes { base64: false })),
            base64 => model.uses(|t| matches!(t, TypeRef::Bytes { base64: true })),
        },
    )
}

#[derive(Serialize)]
struct Class {
    name: String,
    doc: Option<String>,
    /// `extra="allow"`: keep the fields that the model does not name.
    extra_allow: bool,
    fields: Vec<PyField>,
}

#[derive(Serialize)]
struct PyField {
    name: String,
    annotation: String,
    /// The text after `=`, if any.
    default: Option<String>,
    doc: Option<String>,
}

#[derive(Serialize, Clone)]
struct Alias {
    name: String,
    doc: Option<String>,
    /// The text after `=`.
    value: String,
    /// For a tagged union: the discriminator function.
    discriminator: Option<DiscriminatorFn>,
    /// The type names that `value` uses, to order the aliases.
    #[serde(skip)]
    uses: Vec<String>,
}

#[derive(Serialize, Clone)]
struct DiscriminatorFn {
    name: String,
    /// The tag property in JSON, as a Python string literal.
    json_tag: String,
    /// The tag attribute of a model, as a Python string literal.
    attr_tag: String,
    /// The known tag values, as Python literals.
    known: Vec<String>,
}

/// struct name → JSON field name → Python field name.
type FieldNames = BTreeMap<String, BTreeMap<String, String>>;

fn python_field_names(model: &Model) -> FieldNames {
    let mut out = FieldNames::new();
    for def in &model.types {
        if let TypeBody::Struct { fields, .. } = &def.body {
            let mut used = HashSet::new();
            let names = fields
                .iter()
                .map(|f| (f.name.clone(), unique_field(&f.name, &mut used)))
                .collect();
            out.insert(def.name.clone(), names);
        }
    }
    out
}

fn emit(
    def: &TypeDef,
    field_names: &FieldNames,
    classes: &mut Vec<Class>,
    aliases: &mut Vec<Alias>,
) {
    let doc = def.doc.as_deref().map(py_doc);
    match &def.body {
        TypeBody::Struct { fields, extra } => {
            let names = &field_names[&def.name];
            classes.push(Class {
                name: def.name.clone(),
                doc,
                extra_allow: extra.is_some(),
                fields: fields.iter().map(|f| field(f, &names[&f.name])).collect(),
            });
        }
        TypeBody::StringEnum { values } => aliases.push(Alias {
            name: def.name.clone(),
            doc,
            value: format!(
                "Literal[{}]",
                values
                    .iter()
                    .map(|v| py_str(v))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            discriminator: None,
            uses: Vec::new(),
        }),
        TypeBody::Alias { target } => {
            let mut uses = Vec::new();
            names_in(target, &mut uses);
            aliases.push(Alias {
                name: def.name.clone(),
                doc,
                value: annotation(target),
                discriminator: None,
                uses,
            });
        }
        TypeBody::Untagged { variants } => {
            let mut uses = Vec::new();
            let members: Vec<String> = variants
                .iter()
                .map(|v| match &v.ty {
                    Some(t) => {
                        names_in(t, &mut uses);
                        annotation(t)
                    }
                    None => "None".into(),
                })
                .collect();
            aliases.push(Alias {
                name: def.name.clone(),
                doc,
                value: members.join(" | "),
                discriminator: None,
                uses,
            });
        }
        TypeBody::Tagged {
            tag,
            variants,
            unknown,
            content,
        } => {
            let unknown_class = format!("{}{unknown}", def.name);
            classes.push(Class {
                name: unknown_class.clone(),
                doc: Some(py_doc(&format!(
                    "A message of `{}` that this SDK does not know. Its fields are kept as they came.",
                    def.name
                ))),
                extra_allow: true,
                fields: Vec::new(),
            });
            let mut uses = vec![unknown_class.clone()];
            let mut members = Vec::new();
            for v in variants {
                let member = match &v.ty {
                    // Adjacent tagging: an envelope model with the tag and
                    // the content.
                    Some(t) if content.is_some() => {
                        names_in(t, &mut uses);
                        let class = format!("{}{}", def.name, v.name);
                        let (tag, value, content) = (
                            tag.as_deref().unwrap_or_default(),
                            v.tag_value.clone().unwrap_or_default(),
                            content.as_deref().unwrap_or_default(),
                        );
                        let mut used = HashSet::new();
                        let tag_field = unique_field(tag, &mut used);
                        let content_field = unique_field(content, &mut used);
                        classes.push(Class {
                            name: class.clone(),
                            doc: None,
                            extra_allow: false,
                            fields: vec![
                                PyField {
                                    default: Some(with_alias(&py_value(&value), tag, &tag_field)),
                                    name: tag_field,
                                    annotation: format!("Literal[{}]", py_value(&value)),
                                    doc: None,
                                },
                                PyField {
                                    default: (content_field != content)
                                        .then(|| format!("Field(alias={})", py_str(content))),
                                    name: content_field,
                                    annotation: annotation(t),
                                    doc: None,
                                },
                            ],
                        });
                        uses.push(class.clone());
                        class
                    }
                    Some(t) => {
                        names_in(t, &mut uses);
                        annotation(t)
                    }
                    None => {
                        // A message with no payload: a model with the tag only.
                        let class = format!("{}{}", def.name, v.name);
                        classes.push(Class {
                            name: class.clone(),
                            doc: None,
                            extra_allow: false,
                            fields: match (tag, &v.tag_value) {
                                (Some(tag), Some(value)) => vec![PyField {
                                    name: unique_field(tag, &mut HashSet::new()),
                                    annotation: format!("Literal[{}]", py_value(value)),
                                    default: Some(with_alias(
                                        &py_value(value),
                                        tag,
                                        &unique_field(tag, &mut HashSet::new()),
                                    )),
                                    doc: None,
                                }],
                                _ => Vec::new(),
                            },
                        });
                        uses.push(class.clone());
                        class
                    }
                };
                members.push((member, v.tag_value.clone()));
            }
            let (value, discriminator) = match tag {
                Some(tag) => {
                    let attr = variants
                        .iter()
                        .find_map(|v| match &v.ty {
                            Some(TypeRef::Named(n)) => field_names.get(n).and_then(|m| m.get(tag)),
                            _ => None,
                        })
                        .cloned()
                        .unwrap_or_else(|| unique_field(tag, &mut HashSet::new()));
                    let function = format!("_{}_tag", def.name.to_snake_case());
                    let mut parts: Vec<String> = members
                        .iter()
                        .map(|(m, value)| {
                            format!(
                                "Annotated[{m}, Tag({})]",
                                py_str(&tag_key(
                                    value.as_ref().expect("a tagged member has a value")
                                ))
                            )
                        })
                        .collect();
                    parts.push(format!(
                        "Annotated[{unknown_class}, Tag({})]",
                        py_str(UNKNOWN_TAG)
                    ));
                    let known = members
                        .iter()
                        .map(|(_, v)| py_str(&tag_key(v.as_ref().expect("a value"))))
                        .collect();
                    (
                        format!(
                            "Annotated[\n    {},\n    Discriminator({function}),\n]",
                            parts.join("\n    | ")
                        ),
                        Some(DiscriminatorFn {
                            name: function,
                            json_tag: py_str(tag),
                            attr_tag: py_str(&attr),
                            known,
                        }),
                    )
                }
                None => {
                    let mut parts: Vec<String> = members.into_iter().map(|(m, _)| m).collect();
                    parts.push(unknown_class);
                    (
                        format!(
                            "Annotated[{}, Field(union_mode=\"left_to_right\")]",
                            parts.join(" | ")
                        ),
                        None,
                    )
                }
            };
            aliases.push(Alias {
                name: def.name.clone(),
                doc,
                value,
                discriminator,
                uses,
            });
        }
    }
}

/// The key of a tag value in the discriminator: the value as JSON text, so
/// that `"1"` and `1` differ.
fn tag_key(value: &Value) -> String {
    value.to_string()
}

fn field(f: &Field, py_name: &str) -> PyField {
    let doc = f.doc.as_deref().map(py_doc);
    if let Some(value) = &f.const_value
        && f.required
    {
        let literal = py_value(value);
        return PyField {
            name: py_name.to_owned(),
            annotation: format!("Literal[{literal}]"),
            default: Some(with_alias(&literal, &f.name, py_name)),
            doc,
        };
    }
    let (ann, default) = match (&f.ty, f.required) {
        (TypeRef::Nullable(_), true) => (annotation(&f.ty), None),
        (TypeRef::Nullable(_), false) => (annotation(&f.ty), Some("None".to_owned())),
        (t, true) => (annotation(t), None),
        (TypeRef::Null, false) => ("None".to_owned(), Some("None".to_owned())),
        // Optional and not nullable: None means "absent", so the field is
        // left out of the JSON, not sent as null (GNA-T-0030).
        (t, false) => {
            let alias = if py_name != f.name {
                format!(", alias={}", py_str(&f.name))
            } else {
                String::new()
            };
            return PyField {
                name: py_name.to_owned(),
                annotation: format!("{} | None", annotation(t)),
                default: Some(format!("Field(None{alias}, exclude_if=_is_none)")),
                doc,
            };
        }
    };
    let default = match default {
        Some(d) => Some(with_alias(&d, &f.name, py_name)),
        None if py_name != f.name => Some(format!("Field(alias={})", py_str(&f.name))),
        None => None,
    };
    PyField {
        name: py_name.to_owned(),
        annotation: ann,
        default,
        doc,
    }
}

/// A default, with `Field(alias=...)` when the Python name differs.
fn with_alias(default: &str, json_name: &str, py_name: &str) -> String {
    if json_name == py_name {
        default.to_owned()
    } else {
        format!("Field({default}, alias={})", py_str(json_name))
    }
}

fn annotation(t: &TypeRef) -> String {
    match t {
        TypeRef::String => "str".into(),
        TypeRef::Integer { .. } => "int".into(),
        TypeRef::Bytes { base64: false } => "ByteList".into(),
        TypeRef::Bytes { base64: true } => "Base64Bytes".into(),
        TypeRef::Uuid => "_uuid.UUID".into(),
        TypeRef::DateTime => "_dt.datetime".into(),
        TypeRef::Number => "float".into(),
        TypeRef::Boolean => "bool".into(),
        TypeRef::Any => "Any".into(),
        TypeRef::Null => "None".into(),
        TypeRef::Named(n) => n.clone(),
        TypeRef::List(inner) => format!("list[{}]", annotation(inner)),
        TypeRef::Map(inner) => format!("dict[str, {}]", annotation(inner)),
        TypeRef::Nullable(inner) => format!("{} | None", annotation(inner)),
    }
}

fn names_in(t: &TypeRef, out: &mut Vec<String>) {
    match t {
        TypeRef::Named(n) => out.push(n.clone()),
        TypeRef::List(inner) | TypeRef::Map(inner) | TypeRef::Nullable(inner) => {
            names_in(inner, out)
        }
        _ => {}
    }
}

/// Aliases in an order where each one comes after the aliases it uses.
/// Classes need no order: their annotations are strings.
fn order_aliases(aliases: Vec<Alias>) -> Vec<Alias> {
    let names: HashSet<String> = aliases.iter().map(|a| a.name.clone()).collect();
    let mut done: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    let mut pending = aliases;
    while !pending.is_empty() {
        let before = pending.len();
        let mut rest = Vec::new();
        for alias in pending {
            if alias
                .uses
                .iter()
                .all(|u| !names.contains(u) || done.contains(u) || *u == alias.name)
            {
                done.insert(alias.name.clone());
                out.push(alias);
            } else {
                rest.push(alias);
            }
        }
        if rest.len() == before {
            // A loop of aliases: keep the document order for the rest.
            out.extend(rest);
            break;
        }
        pending = rest;
    }
    out
}

const KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue",
    "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import",
    "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
    "with", "yield",
];

/// Attributes of `BaseModel` that a field must not shadow.
const MODEL_ATTRS: &[&str] = &[
    "construct",
    "copy",
    "dict",
    "from_orm",
    "json",
    "model_config",
    "parse_file",
    "parse_obj",
    "parse_raw",
    "schema",
    "schema_json",
    "update_forward_refs",
    "validate",
];

fn unique_field(json_name: &str, used: &mut HashSet<String>) -> String {
    let mut base = json_name.to_snake_case();
    if base.is_empty() || base.starts_with(|c: char| c.is_ascii_digit()) {
        base = format!("field_{base}");
    }
    if KEYWORDS.contains(&base.as_str())
        || MODEL_ATTRS.contains(&base.as_str())
        || base.starts_with("model_")
        || base.starts_with('_')
    {
        base = format!("{}_", base.trim_start_matches('_'));
        if base == "_" {
            base = "field_".into();
        }
    }
    let mut name = base.clone();
    let mut n = 2;
    while !used.insert(name.clone()) {
        name = format!("{base}_{n}");
        n += 1;
    }
    name
}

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

/// A Python string literal. JSON string syntax is valid Python.
fn py_str(s: &str) -> String {
    serde_json::to_string(s).expect("a string serializes")
}

/// A Python literal of a JSON value.
fn py_value(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::String(s) => py_str(s),
        other => other.to_string(),
    }
}

/// Text that is safe inside a `"""` docstring.
fn py_doc(s: &str) -> String {
    s.trim()
        .replace('\\', "\\\\")
        .replace("\"\"\"", "\\\"\\\"\\\"")
}

/// The files of the Python SDK package.
pub fn package(
    ir: &gna_ir::Ir,
    model: &Model,
    options: &crate::package::PackageOptions,
) -> Vec<crate::package::File> {
    package_with(ir, model, options, &Templates::builtin(Lang::Python))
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
    let renamed = model.for_lang(Lang::Python).0;
    let model = &renamed;
    use crate::package::File;
    let name = options
        .name
        .clone()
        .unwrap_or_else(|| crate::package::package_name(&ir.info.title, '-'));
    let module = crate::package::package_name(&name, '_');
    let what = if options.types_only {
        "Types"
    } else {
        "Client SDK"
    };
    // No runtime dependency: the package carries its runtime (GNA-A-0004).
    let deps = if options.types_only {
        "\"pydantic>=2.12\""
    } else {
        "\"pydantic>=2.12\", \"websockets>=14\""
    };
    let version = options.version();
    let description = format!(
        "{what} for {} {}, generated by gna",
        line(&ir.info.title),
        ir.info.version
    );
    let pyproject = templates.render(
        "pyproject.toml.j2",
        minijinja::context! {
            name => &name,
            name_lit => py_str(&name),
            version => &version,
            version_lit => py_str(&version),
            description => &description,
            description_lit => py_str(&description),
            module => &module,
            types_only => options.types_only,
            dependencies => deps,
        },
    )?;
    let init = templates.render(
        "__init__.py.j2",
        minijinja::context! {
            title => py_doc(line(&ir.info.title)),
            version => py_doc(&ir.info.version),
            types_only => options.types_only,
        },
    )?;
    let mut files = vec![
        File {
            path: "pyproject.toml".into(),
            contents: pyproject,
        },
        File {
            path: format!("src/{module}/__init__.py"),
            contents: init,
        },
        File {
            path: format!("src/{module}/py.typed"),
            contents: String::new(),
        },
        File {
            path: format!("src/{module}/types.py"),
            contents: types_with(model, &ir.info.title, &ir.info.version, templates)?,
        },
    ];
    if !options.types_only {
        files.push(File {
            path: format!("src/{module}/client.py"),
            contents: client_with(ir, model, templates)?,
        });
        for entry in builtin(Lang::Python)
            .iter()
            .filter(|b| b.kind == Kind::Copied)
        {
            files.push(File {
                path: format!("src/{module}/{}", entry.name),
                contents: templates.text(entry.name).to_owned(),
            });
        }
    }
    Ok(files)
}

fn line(s: &str) -> &str {
    s.lines().next().unwrap_or_default()
}

#[derive(Serialize)]
struct ClientView {
    name: String,
    snake: String,
    channel: String,
    address: Option<String>,
    doc: Option<String>,
    /// The address as a Python string literal.
    path: String,
    /// `(python name, "{placeholder}" literal)`.
    params: Vec<(String, String)>,
    inbound: Option<String>,
    outbound: Option<String>,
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
    /// For `some`: the tag property and the tag values of binary messages,
    /// as Python literals.
    binary_tag: Option<String>,
    binary_tags: Vec<String>,
    /// The Python expression that says whether `value` goes in a binary frame.
    binary_expr: String,
}

#[derive(Serialize)]
struct SendView {
    method: String,
    variant: String,
    ty: Option<String>,
    /// For a message with no payload: the expression that makes it.
    make: String,
    /// Adjacent tagging: the expression that wraps `payload` (the body) in
    /// its envelope.
    wrap: Option<String>,
}

/// A `request_x` method (GNA-T-0085).
#[derive(Serialize)]
struct RequestView {
    method: String,
    variant: String,
    ty: Option<String>,
    /// The expression of the message to send, as in `send_x`.
    expr: String,
    reply: String,
    /// The name of the reply's TypeAdapter.
    adapter: String,
    /// The JSON pointers as Python literals, and as text for docs.
    request: String,
    reply_pointer: String,
    pointer: String,
    /// `True` or `False`.
    string_id: &'static str,
    /// In order (GNA-T-0088): the tag literal (or `None`) and the tag values
    /// as Python literals.
    fifo: bool,
    fifo_tag: String,
    fifo_values: Vec<String>,
}

/// The `client.py` module of the Python SDK.
pub fn client(ir: &gna_ir::Ir, model: &Model) -> String {
    client_with(ir, model, &Templates::builtin(Lang::Python))
        .expect("the built-in template renders")
}

/// [`client`] with a template set that may hold overrides.
pub fn client_with(
    ir: &gna_ir::Ir,
    model: &Model,
    templates: &Templates,
) -> Result<String, TemplateError> {
    // The names of this language (GNA-T-0059).
    let renamed = model.for_lang(Lang::Python).0;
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
        let mut used_params: HashSet<String> = ["server", "cls", "options", "config"]
            .into_iter()
            .map(String::from)
            .collect();
        let params = channel
            .address
            .as_deref()
            .map(crate::package::address_params)
            .unwrap_or_default()
            .into_iter()
            .map(|p| {
                (
                    unique_field(&p, &mut used_params),
                    py_str(&format!("{{{p}}}")),
                )
            })
            .collect();
        let sends = match channel
            .outbound
            .as_ref()
            .and_then(|n| model.types.iter().find(|d| &d.name == n))
        {
            Some(TypeDef {
                body:
                    TypeBody::Tagged {
                        variants,
                        content,
                        tag,
                        ..
                    },
                name: union,
                ..
            }) => {
                let mut used: HashSet<String> =
                    ["send", "recv", "close", "state", "url", "connect"]
                        .into_iter()
                        .map(String::from)
                        .collect();
                variants
                    .iter()
                    .map(|v| SendView {
                        method: unique_field(
                            &format!("send_{}", v.name.to_snake_case()),
                            &mut used,
                        ),
                        variant: v.name.clone(),
                        ty: v.ty.as_ref().map(annotation),
                        make: if v.tag_value.is_some() {
                            format!("{union}{}()", v.name)
                        } else {
                            "None".into()
                        },
                        wrap: content.as_ref().filter(|_| v.ty.is_some()).map(|content| {
                            let mut used = HashSet::new();
                            let _tag_field =
                                unique_field(tag.as_deref().unwrap_or_default(), &mut used);
                            let content_field = unique_field(content, &mut used);
                            format!("{union}{}({content_field}=payload)", v.name)
                        }),
                    })
                    .collect()
            }
            _ => Vec::new(),
        };
        let snake = channel.type_name.to_snake_case();
        let mut used_requests = HashSet::new();
        let requests = channel
            .requests
            .iter()
            .filter_map(|r| {
                let send = sends.iter().find(|s| s.variant == r.variant)?;
                let method = unique_field(
                    &format!("request_{}", r.variant.to_snake_case()),
                    &mut used_requests,
                );
                Some(RequestView {
                    adapter: format!("_{snake}_{method}_reply"),
                    method,
                    variant: r.variant.clone(),
                    ty: send.ty.clone(),
                    expr: match (&send.wrap, &send.ty) {
                        (Some(wrap), _) => wrap.clone(),
                        (None, Some(_)) => "payload".into(),
                        (None, None) => send.make.clone(),
                    },
                    reply: r.reply.clone(),
                    request: py_str(&r.request_pointer),
                    reply_pointer: py_str(&r.reply_pointer),
                    pointer: r.request_pointer.clone(),
                    string_id: if r.string_id { "True" } else { "False" },
                    fifo: r.fifo,
                    fifo_tag: r
                        .reply_tag
                        .as_deref()
                        .map(py_str)
                        .unwrap_or_else(|| "None".into()),
                    fifo_values: r.reply_tag_values.iter().map(py_value).collect(),
                })
            })
            .collect();
        let description = ir
            .channels
            .iter()
            .find(|c| c.name == channel.name)
            .and_then(|c| c.description.as_deref());
        clients.push(ClientView {
            snake,
            name,
            channel: py_doc(&channel.name),
            doc: description.map(py_doc),
            path: py_str(channel.address.as_deref().unwrap_or("")),
            address: channel.address.as_deref().map(py_doc),
            params,
            inbound: channel.inbound.clone(),
            outbound: channel.outbound.clone(),
            sends,
            requests,
            stop_codes: channel.stop_close_codes.clone(),
            end_codes: channel.end_close_codes.clone(),
            max_message_bytes: channel.max_message_bytes,
            binary: crate::rust::binary_mode(model, channel.outbound.as_ref()).0,
            binary_tag: outbound_tag(model, channel.outbound.as_ref()).map(|t| py_str(&t)),
            binary_tags: crate::rust::binary_mode(model, channel.outbound.as_ref())
                .1
                .iter()
                .filter_map(|v| v.tag_value.as_ref().map(py_value))
                .collect(),
            binary_expr: String::new(),
        });
        let view = clients.last_mut().expect("just pushed");
        view.binary_expr = match (view.binary, &view.binary_tag) {
            ("all", _) => "True".into(),
            ("some", Some(tag)) => format!(
                "isinstance(value, dict) and value.get({tag}) in ({},)",
                view.binary_tags.join(", ")
            ),
            _ => "False".into(),
        };
    }
    let mut servers: Vec<(String, String)> = Vec::new();
    let mut server_functions: Vec<ServerFnView> = Vec::new();
    let mut used_fns = HashSet::new();
    for server in crate::package::ws_servers(ir) {
        if let Some(url) = &server.constant {
            servers.push((py_str(&server.name), py_str(url)));
        }
        if server.variables.is_empty() {
            continue;
        }
        let mut used_params = HashSet::new();
        server_functions.push(ServerFnView {
            name: unique_field(&format!("server_{}", server.name), &mut used_fns),
            server: server.name.clone(),
            url: py_str(&server.template),
            template: server.template.clone(),
            params: server
                .variables
                .iter()
                .map(|v| ServerParamView {
                    ident: unique_field(&v.name, &mut used_params),
                    raw: v.name.clone(),
                    name: py_str(&v.name),
                    placeholder: py_str(&format!("{{{}}}", v.name)),
                    default: v.default.as_deref().map(py_str),
                    allowed: v.allowed.iter().map(|a| py_str(a)).collect(),
                })
                .collect(),
        });
    }
    templates.render(
        "client.py.j2",
        minijinja::context! {
            title => py_doc(line(&ir.info.title)),
            version => py_doc(&ir.info.version),
            servers,
            server_functions,
            clients,
            auth => python_auth(ir),
        },
    )
}

#[derive(Serialize)]
struct AuthView {
    name: String,
    scheme: String,
    kind: &'static str,
    param: Option<String>,
    doc: Option<String>,
}

/// The tag property of an outbound union.
fn outbound_tag(model: &Model, outbound: Option<&String>) -> Option<String> {
    match outbound.and_then(|n| model.types.iter().find(|d| &d.name == n)) {
        Some(TypeDef {
            body: TypeBody::Tagged { tag, .. },
            ..
        }) => tag.clone(),
        _ => None,
    }
}

fn python_auth(ir: &gna_ir::Ir) -> Vec<AuthView> {
    let mut used = HashSet::new();
    crate::package::auth_helpers(ir)
        .into_iter()
        .map(|h| AuthView {
            name: unique_field(&format!("auth_{}", h.scheme), &mut used),
            scheme: py_doc(&h.scheme),
            kind: h.kind,
            param: h.param.as_deref().map(py_str),
            doc: h.description.as_deref().map(py_doc),
        })
        .collect()
}
