//! What every package emitter shares: options and output files.

use std::path::PathBuf;

use gna_ir::Ir;

/// Options of a generated package.
#[derive(Debug, Clone, Default)]
pub struct PackageOptions {
    /// The package name. Default: from the document title.
    pub name: Option<String>,
    /// The package version. Default: 0.1.0.
    pub version: Option<String>,
    /// Depend on the runtime at this path instead of a published version.
    pub runtime_path: Option<PathBuf>,
    /// Write the types only: no client and no runtime dependency, for a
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
pub(crate) fn ws_servers(ir: &Ir) -> Vec<(String, String)> {
    ir.servers
        .iter()
        .filter(|s| matches!(s.protocol.as_str(), "ws" | "wss"))
        .map(|s| {
            let path = s.pathname.as_deref().unwrap_or("").trim_end_matches('/');
            (
                s.name.clone(),
                format!("{}://{}{}", s.protocol, s.host.trim_end_matches('/'), path),
            )
        })
        .collect()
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
