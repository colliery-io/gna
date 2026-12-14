//! What every package emitter shares: options and output files.

use gna_ir::Ir;

/// Options of a generated package.
#[derive(Debug, Clone, Default)]
pub struct PackageOptions {
    /// The package name. Default: from the document title.
    pub name: Option<String>,
    /// The package version. Default: 0.1.0.
    pub version: Option<String>,
    /// Write the types only: no client and no runtime, for a
    /// program that brings its own transport (for example in a browser).
    pub types_only: bool,
    /// More `Cargo.toml` dependency lines for the Rust crate, such as the
    /// crate of an `x-rust-type`.
    pub rust_dependencies: Vec<String>,
}

/// One file of a generated package, at a path relative to the package root.
#[derive(Debug, Clone, PartialEq)]
pub struct File {
    pub path: String,
    pub contents: String,
}

impl PackageOptions {
    pub(crate) fn version(&self) -> String {
        self.version.clone().unwrap_or_else(|| "0.1.0".into())
    }
}

/// The URL of each WebSocket server of the document: `(name, url)`.
pub(crate) fn ws_servers(ir: &Ir) -> Vec<WsServer> {
    ir.servers
        .iter()
        .filter(|s| matches!(s.protocol.as_str(), "ws" | "wss"))
        .map(|s| {
            let path = s.pathname.as_deref().unwrap_or("").trim_end_matches('/');
            let template = format!("{}://{}{}", s.protocol, s.host.trim_end_matches('/'), path);
            let variables: Vec<UrlVariable> = placeholders(&template)
                .into_iter()
                .map(|name| {
                    let declared = s.variables.iter().find(|v| v.name == name);
                    UrlVariable {
                        default: declared.and_then(|v| v.default.clone()),
                        allowed: declared.map(|v| v.enum_values.clone()).unwrap_or_default(),
                        name,
                    }
                })
                .collect();
            // A constant only when each variable has a default (GNA-T-0090).
            let constant = variables.iter().try_fold(template.clone(), |url, v| {
                v.default
                    .as_ref()
                    .map(|d| url.replace(&format!("{{{}}}", v.name), d))
            });
            WsServer {
                name: s.name.clone(),
                template,
                constant,
                variables,
            }
        })
        .collect()
}

/// A WebSocket server of the document, for the generated server constants
/// and URL helpers (GNA-T-0090).
#[derive(Debug, Clone)]
pub(crate) struct WsServer {
    pub name: String,
    /// The URL, with `{name}` for each variable.
    pub template: String,
    /// The URL with each variable's default; `None` when a variable has no
    /// default.
    pub constant: Option<String>,
    /// The variables that the URL uses, in order.
    pub variables: Vec<UrlVariable>,
}

#[derive(Debug, Clone)]
pub(crate) struct UrlVariable {
    pub name: String,
    pub default: Option<String>,
    pub allowed: Vec<String>,
}

/// The names in `{…}` in a URL, once each, in order.
fn placeholders(url: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = url;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else {
            break;
        };
        let name = rest[open + 1..open + close].to_owned();
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
        rest = &rest[open + close + 1..];
    }
    names
}

/// One auth helper of a generated client, from a security scheme.
#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct AuthHelper {
    /// The scheme name, as in the document.
    pub scheme: String,
    /// `bearer`, `basic`, `header` or `query`.
    pub kind: &'static str,
    /// The header or query parameter name, for `header` and `query`.
    pub param: Option<String>,
    pub description: Option<String>,
}

/// The auth helpers of the document's servers: one per scheme, by name.
/// Schemes that Gná has no helper for are left out.
pub(crate) fn auth_helpers(ir: &Ir) -> Vec<AuthHelper> {
    use gna_ir::{KeyLocation, SecurityKind};
    let mut out: Vec<AuthHelper> = Vec::new();
    for scheme in ir.servers.iter().flat_map(|s| &s.security) {
        if out.iter().any(|h| h.scheme == scheme.name) {
            continue;
        }
        let (kind, param) = match &scheme.kind {
            SecurityKind::Bearer => ("bearer", None),
            SecurityKind::Basic => ("basic", None),
            SecurityKind::ApiKey {
                location: KeyLocation::Header,
                param,
            } => ("header", Some(param.clone())),
            SecurityKind::ApiKey {
                location: KeyLocation::Query,
                param,
            } => ("query", Some(param.clone())),
            SecurityKind::Other { .. } => continue,
        };
        out.push(AuthHelper {
            scheme: scheme.name.clone(),
            kind,
            param,
            description: scheme.description.clone(),
        });
    }
    out
}

/// The `{parameter}` names of an address, in order.
pub(crate) fn address_params(address: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = address;
    while let Some(start) = rest.find('{') {
        let Some(end) = rest[start..].find('}') else {
            break;
        };
        let name = &rest[start + 1..start + end];
        if !out.iter().any(|n| n == name) {
            out.push(name.to_owned());
        }
        rest = &rest[start + end + 1..];
    }
    out
}

/// The title as a package name: lower case words joined with `sep`.
pub(crate) fn package_name(title: &str, sep: char) -> String {
    let mut out = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with(sep) {
            out.push(sep);
        }
    }
    let out = out.trim_end_matches(sep).to_owned();
    if out.is_empty() || !out.starts_with(|c: char| c.is_ascii_alphabetic()) {
        format!("api{sep}{out}").trim_end_matches(sep).to_owned()
    } else {
        out
    }
}

// Lookups that the client view of each language shares (GNA-T-0102).

/// The channels that get a client: those with messages.
pub(crate) fn client_channels(
    model: &crate::model::Model,
) -> impl Iterator<Item = &crate::model::ChannelModel> {
    model
        .channels
        .iter()
        .filter(|c| c.inbound.is_some() || c.outbound.is_some())
}

/// The outbound union type of a channel, when it has one.
pub(crate) fn outbound_union<'m>(
    model: &'m crate::model::Model,
    channel: &crate::model::ChannelModel,
) -> Option<&'m crate::model::TypeDef> {
    let name = channel.outbound.as_ref()?;
    model
        .types
        .iter()
        .find(|d| &d.name == name)
        .filter(|d| matches!(d.body, crate::model::TypeBody::Tagged { .. }))
}

/// The description of a channel in the document.
pub(crate) fn channel_description<'a>(
    ir: &'a Ir,
    channel: &crate::model::ChannelModel,
) -> Option<&'a str> {
    ir.channels
        .iter()
        .find(|c| c.name == channel.name)
        .and_then(|c| c.description.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_params() {
        assert_eq!(
            package_name("Chat WebSocket API", '-'),
            "chat-websocket-api"
        );
        assert_eq!(package_name("3D API", '_'), "api_3d_api");
        assert_eq!(address_params("/ws/{room}/x/{id}"), ["room", "id"]);
    }
}
