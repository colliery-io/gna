//! The client module of the SDK: `client.rs`.

use crate::model::{Model, TypeBody, TypeDef};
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
