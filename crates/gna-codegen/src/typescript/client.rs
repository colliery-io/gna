//! The client module of the SDK: `client.ts`.

use crate::model::{ChannelModel, Model, TypeBody, TypeDef};
use crate::templates::{Lang, TemplateError, Templates};
use serde::Serialize;
use std::collections::{BTreeSet, HashSet};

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
    let clients: Vec<ClientView> = crate::package::client_channels(model)
        .map(|channel| client_view(ir, model, channel))
        .collect();
    let (servers, server_functions) = server_views(ir);
    templates.render(
        "client.ts.j2",
        minijinja::context! {
            title => line(&ir.info.title),
            version => line(&ir.info.version),
            imports => imports(model, &clients),
            servers,
            server_functions,
            clients,
            auth => typescript_auth(ir),
        },
    )
}

/// The view of one channel's client.
fn client_view(ir: &gna_ir::Ir, model: &Model, channel: &ChannelModel) -> ClientView {
    let sends = sends(model, channel);
    let requests = requests(channel, &sends);
    ClientView {
        name: channel
            .client_name
            .clone()
            .expect("a channel with messages has a client"),
        channel: channel.name.replace("*/", "*\\/"),
        address: channel.address.as_deref().map(|a| a.replace("*/", "*\\/")),
        doc: doc_lines(crate::package::channel_description(ir, channel)),
        path: ts_str(channel.address.as_deref().unwrap_or("")),
        params: params(channel),
        inbound: channel.inbound.clone(),
        outbound: channel.outbound.clone(),
        sends,
        requests,
        stop_codes: channel.stop_close_codes.clone(),
        end_codes: channel.end_close_codes.clone(),
        max_message_bytes: channel.max_message_bytes,
        binary_expr: binary_expr(model, channel),
    }
}

/// The parameters of the channel address: `(ts name, "{placeholder}" literal)`.
fn params(channel: &ChannelModel) -> Vec<(String, String)> {
    let mut used = HashSet::new();
    channel
        .address
        .as_deref()
        .map(crate::package::address_params)
        .unwrap_or_default()
        .into_iter()
        .map(|p| (camel(&p, &mut used), ts_str(&format!("{{{p}}}"))))
        .collect()
}

/// A `sendX` method for each outbound message.
fn sends(model: &Model, channel: &ChannelModel) -> Vec<SendView> {
    let Some(TypeDef {
        body:
            TypeBody::Tagged {
                tag,
                variants,
                content,
                ..
            },
        ..
    }) = crate::package::outbound_union(model, channel)
    else {
        return Vec::new();
    };
    let mut used: HashSet<String> = [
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
    variants
        .iter()
        .map(|v| SendView {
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
        })
        .collect()
}

/// A `requestX` method for each request of the channel (GNA-T-0085).
fn requests(channel: &ChannelModel, sends: &[SendView]) -> Vec<RequestView> {
    let mut used = HashSet::new();
    channel
        .requests
        .iter()
        .filter_map(|r| {
            let send = sends.iter().find(|s| s.variant == r.variant)?;
            Some(RequestView {
                method: camel(&format!("request_{}", r.variant), &mut used),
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
        .collect()
}

/// The TS expression that says whether `value` goes in a binary frame.
fn binary_expr(model: &Model, channel: &ChannelModel) -> String {
    let (mode, variants) = crate::rust::binary_mode(model, channel.outbound.as_ref());
    let tag = match crate::package::outbound_union(model, channel).map(|d| &d.body) {
        Some(TypeBody::Tagged { tag, .. }) => tag.clone(),
        _ => None,
    };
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
}

/// What `client.ts` imports from `types.ts`: each union with its decoder or
/// encoder, the payload types of the send methods, and the reply unions.
fn imports(model: &Model, clients: &[ClientView]) -> Vec<String> {
    let mut imports = BTreeSet::new();
    for (channel, view) in crate::package::client_channels(model).zip(clients) {
        if let Some(i) = &channel.inbound {
            imports.insert(format!("type {i}"));
            imports.insert(format!("decode{i}"));
        }
        if let Some(o) = &channel.outbound {
            imports.insert(format!("type {o}"));
            imports.insert(format!("encode{o}"));
        }
        if let Some(TypeDef {
            body: TypeBody::Tagged { variants, .. },
            ..
        }) = crate::package::outbound_union(model, channel)
        {
            for t in variants.iter().filter_map(|v| v.ty.as_ref()) {
                let mut names = Vec::new();
                names_in(t, &mut names);
                imports.extend(names.into_iter().map(|n| format!("type {n}")));
            }
        }
        for request in &view.requests {
            imports.insert(format!("type {}", request.reply));
            imports.insert(format!("decode{}", request.reply));
        }
    }
    // `type X` and `X` both: keep the value import.
    let values: Vec<String> = imports
        .iter()
        .filter(|i| !i.starts_with("type "))
        .cloned()
        .collect();
    imports
        .into_iter()
        .filter(|i| !i.starts_with("type ") || !values.contains(&i[5..].to_owned()))
        .collect()
}

/// The `servers` entries `(key, "url" literal)`, and a URL function for each
/// server with variables (GNA-T-0090).
fn server_views(ir: &gna_ir::Ir) -> (Vec<(String, String)>, Vec<ServerFnView>) {
    let mut servers = Vec::new();
    let mut functions = Vec::new();
    let mut used_fns = HashSet::new();
    for server in crate::package::ws_servers(ir) {
        if let Some(url) = &server.constant {
            servers.push((key(&server.name), ts_str(url)));
        }
        if server.variables.is_empty() {
            continue;
        }
        let mut used_params = HashSet::new();
        functions.push(ServerFnView {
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
    (servers, functions)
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
