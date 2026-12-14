//! The client module of the SDK: `client.py`.

use crate::model::{Model, TypeBody, TypeDef};
use crate::templates::{Lang, TemplateError, Templates};
use heck::ToSnakeCase;
use serde::Serialize;
use std::collections::HashSet;

use super::names::*;
use super::types::*;

/// A URL helper of a server with variables (GNA-T-0090).
#[derive(serde::Serialize)]
pub(super) struct ServerFnView {
    name: String,
    server: String,
    /// The URL template as a string literal.
    url: String,
    template: String,
    params: Vec<ServerParamView>,
}

#[derive(serde::Serialize)]
pub(super) struct ServerParamView {
    ident: String,
    /// The variable name, raw and as a string literal.
    raw: String,
    name: String,
    placeholder: String,
    /// The default as a string literal.
    default: Option<String>,
    allowed: Vec<String>,
}

#[derive(Serialize)]
pub(super) struct ClientView {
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
pub(super) struct SendView {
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
pub(super) struct RequestView {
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
pub(super) struct AuthView {
    name: String,
    scheme: String,
    kind: &'static str,
    param: Option<String>,
    doc: Option<String>,
}

/// The tag property of an outbound union.
pub(super) fn outbound_tag(model: &Model, outbound: Option<&String>) -> Option<String> {
    match outbound.and_then(|n| model.types.iter().find(|d| &d.name == n)) {
        Some(TypeDef {
            body: TypeBody::Tagged { tag, .. },
            ..
        }) => tag.clone(),
        _ => None,
    }
}

pub(super) fn python_auth(ir: &gna_ir::Ir) -> Vec<AuthView> {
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
