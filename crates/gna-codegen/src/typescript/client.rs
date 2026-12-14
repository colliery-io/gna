//! The client module of the SDK: `client.ts`.

use crate::model::{Model, TypeBody, TypeDef};
use crate::templates::{Lang, TemplateError, Templates};
use serde::Serialize;

use super::names::*;
use super::types::*;

/// A TS string literal. JSON string syntax is valid TS.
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
pub(super) struct RequestView {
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
pub(super) struct SendView {
    method: String,
    variant: String,
    ty: Option<String>,
    make: String,
    /// Adjacent tagging: the expression that wraps `payload` (the body).
    wrap: Option<String>,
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
pub(super) struct AuthView {
    name: String,
    scheme: String,
    kind: &'static str,
    param: Option<String>,
    doc: Vec<String>,
}

pub(super) fn typescript_auth(ir: &gna_ir::Ir) -> Vec<AuthView> {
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
