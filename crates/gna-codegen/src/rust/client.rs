//! The client module of the SDK: `client.rs`.

use crate::model::{ChannelModel, Model, TypeBody, TypeDef};
use crate::templates::{Lang, TemplateError, Templates};
use heck::ToSnakeCase;
use serde::Serialize;
use std::collections::HashSet;

use super::names::*;
use super::types::*;

#[derive(Serialize)]
pub(super) struct ClientView {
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
pub(super) struct SendView {
    method: String,
    variant: String,
    ty: Option<String>,
}

/// A `request_x` method: send a message and wait for its reply
/// (GNA-T-0085).
#[derive(Serialize)]
pub(super) struct RequestView {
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
    let clients: Vec<ClientView> = crate::package::client_channels(model)
        .map(|channel| client_view(ir, model, channel))
        .collect();
    let (servers, server_functions) = server_views(ir);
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

/// The view of one channel's client.
fn client_view(ir: &gna_ir::Ir, model: &Model, channel: &ChannelModel) -> ClientView {
    let sends = sends(model, channel);
    let requests = requests(channel, &sends);
    let address = channel.address.clone();
    let (binary, binary_variants) = binary_mode(model, channel.outbound.as_ref());
    ClientView {
        name: channel
            .client_name
            .clone()
            .expect("a channel with messages has a client"),
        channel: channel.name.clone(),
        doc: doc_lines(crate::package::channel_description(ir, channel)),
        path: format!("{:?}", address.as_deref().unwrap_or("")),
        params: params(channel),
        address,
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
        binary,
        binary_patterns: binary_variants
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
    }
}

/// The parameters of the channel address: `(rust name, "{placeholder}" literal)`.
fn params(channel: &ChannelModel) -> Vec<(String, String)> {
    let mut used = HashSet::new();
    channel
        .address
        .as_deref()
        .map(crate::package::address_params)
        .unwrap_or_default()
        .into_iter()
        .map(|p| {
            let mut rust = unique_field(&p, &mut used);
            if rust == "server" {
                rust = "server_".into();
            }
            (rust, format!("{:?}", format!("{{{p}}}")))
        })
        .collect()
}

/// A `send_x` method for each outbound message.
fn sends(model: &Model, channel: &ChannelModel) -> Vec<SendView> {
    let Some(TypeDef {
        body: TypeBody::Tagged { variants, .. },
        ..
    }) = crate::package::outbound_union(model, channel)
    else {
        return Vec::new();
    };
    let mut used = HashSet::new();
    variants
        .iter()
        .map(|v| SendView {
            method: unique_field(&format!("send_{}", v.name.to_snake_case()), &mut used),
            variant: v.name.clone(),
            ty: v.ty.as_ref().map(ty),
        })
        .collect()
}

/// A `request_x` method for each request of the channel (GNA-T-0085).
fn requests(channel: &ChannelModel, sends: &[SendView]) -> Vec<RequestView> {
    let mut used = HashSet::new();
    channel
        .requests
        .iter()
        .filter_map(|r| {
            let send = sends.iter().find(|s| s.variant == r.variant)?;
            Some(RequestView {
                method: unique_field(&format!("request_{}", r.variant.to_snake_case()), &mut used),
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
        .collect()
}

/// The server constants `(NAME, "url" literal)`, and a URL function for each
/// server with variables (GNA-T-0090).
fn server_views(ir: &gna_ir::Ir) -> (Vec<(String, String)>, Vec<ServerFnView>) {
    let mut used_consts = HashSet::new();
    let mut used_fns = HashSet::new();
    let mut servers = Vec::new();
    let mut functions = Vec::new();
    for server in crate::package::ws_servers(ir) {
        if let Some(url) = &server.constant {
            servers.push((
                server_const(&server.name, &mut used_consts),
                format!("{url:?}"),
            ));
        }
        if server.variables.is_empty() {
            continue;
        }
        let mut used_params = HashSet::new();
        functions.push(ServerFnView {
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
    (servers, functions)
}

/// The constant name of a server: `SHOUTY_SNAKE`, unique.
fn server_const(name: &str, used: &mut HashSet<String>) -> String {
    let mut base = heck::ToShoutySnakeCase::to_shouty_snake_case(name);
    if base.is_empty() || !base.starts_with(|ch: char| ch.is_ascii_alphabetic()) {
        base = format!("SERVER_{base}");
    }
    let mut unique = base.clone();
    let mut n = 2;
    while !used.insert(unique.clone()) {
        unique = format!("{base}_{n}");
        n += 1;
    }
    unique
}

/// A URL helper of a server with variables (GNA-T-0090).
#[derive(Serialize)]
pub(super) struct ServerFnView {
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
pub(super) struct ServerParamView {
    ident: String,
    /// The variable name as a Rust string literal.
    name: String,
    /// `{name}` as a Rust string literal.
    placeholder: String,
    /// The allowed values as Rust string literals.
    allowed: Vec<String>,
}

#[derive(Serialize)]
pub(super) struct AuthView {
    name: String,
    scheme: String,
    kind: &'static str,
    /// The header or query name as a Rust string literal.
    param: Option<String>,
    doc: Vec<String>,
}

pub(super) fn rust_auth(ir: &gna_ir::Ir) -> Vec<AuthView> {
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
