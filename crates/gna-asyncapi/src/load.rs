//! Load an AsyncAPI document of any supported version as a v3.1 document.
//!
//! Gná added this module (GNA-T-0004); it is not in roas-asyncapi. It reads
//! YAML or JSON, picks the version module from the `asyncapi` field,
//! validates the document in its own version, and converts 2.6 and 3.0 up to
//! 3.1. The conversion from 2.6 is lossy; its notes are kept.
//!
//! Gná relaxes some rules of the specification by name. Each relaxed rule
//! changes the document to its plain meaning and gives a warning; every other
//! rule that fails stops the load (GNA-A-0001).
//!
//! - **Channel messages from operations.** A 3.x channel that lists no
//!   messages, whose operations point at `#/components/messages/...`, gets
//!   those messages. asyncapi-rust 0.5.0 emits this shape.

use std::fmt;
use std::path::{Path, PathBuf};

use enumset::EnumSet;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::validation::Validate;
use crate::{v2_6, v3_0, v3_1};

/// The AsyncAPI version a document declared before conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceVersion {
    V2_6,
    V3_0,
    V3_1,
}

impl fmt::Display for SourceVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::V2_6 => "2.6.0",
            Self::V3_0 => "3.0.0",
            Self::V3_1 => "3.1.0",
        })
    }
}

/// A document converted to v3.1.
#[derive(Debug)]
pub struct Loaded {
    pub document: v3_1::Document,
    pub source_version: SourceVersion,
    /// What the conversion from 2.6 changed or dropped. Empty for 3.x.
    pub notes: Vec<String>,
    /// The relaxed rules that changed the document, one line each.
    pub warnings: Vec<String>,
}

/// Why a document did not load. Each variant names where the problem is.
#[derive(Debug)]
pub enum Error {
    /// The file could not be read.
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The text is not YAML or JSON. The message has the line and column.
    Syntax { message: String },
    /// The `asyncapi` field is missing or names a version that Gná does not read.
    Version { found: Option<String> },
    /// The document does not have the shape of its version. `path` is the
    /// place in the document, for example `channels.chat.address`.
    Shape { path: String, message: String },
    /// The document has the right shape but breaks a rule of its version.
    Invalid { errors: Vec<String> },
    /// A `$ref` to another file could not be loaded (GNA-T-0092).
    Reference { reference: String, message: String },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "cannot read {}: {source}", path.display()),
            Self::Syntax { message } => write!(f, "not YAML or JSON: {message}"),
            Self::Version { found: None } => f.write_str("no `asyncapi` version field"),
            Self::Version { found: Some(v) } => write!(
                f,
                "AsyncAPI version {v} is not supported (use 2.6.0, 3.0.0 or 3.1.0)"
            ),
            Self::Shape { path, message } => write!(f, "at {path}: {message}"),
            Self::Reference { reference, message } => {
                write!(f, "cannot load `$ref: {reference}`: {message}")
            }
            Self::Invalid { errors } => {
                write!(f, "{} errors found:", errors.len())?;
                for e in errors {
                    write!(f, "\n- {e}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for Error {}

/// Load the document at `path`.
pub fn load_path(path: &Path) -> Result<Loaded, Error> {
    let text = std::fs::read_to_string(path).map_err(|source| Error::Io {
        path: path.to_path_buf(),
        source,
    })?;
    // References to other files load from the document's folder (GNA-T-0092).
    let base = path.parent().unwrap_or(Path::new("."));
    load_text(&text, Some(base))
}

/// Load a document from its text, YAML or JSON. A `$ref` to another file is
/// not loaded: there is no folder to load it from (use [`load_path`]).
pub fn load_str(text: &str) -> Result<Loaded, Error> {
    load_text(text, None)
}

fn load_text(text: &str, base: Option<&Path>) -> Result<Loaded, Error> {
    // JSON is read by the YAML reader too: YAML 1.2 is a superset of JSON.
    let value: Value = crate::yaml::from_str(text).map_err(|e| Error::Syntax {
        message: e.to_string(),
    })?;
    let mut value = value;
    if let Some(base) = base {
        crate::external::inline_files(&mut value, base)?;
    }
    let found = value
        .get("asyncapi")
        .and_then(Value::as_str)
        .map(str::to_owned);
    match found.as_deref() {
        Some("2.6.0") => {
            let source: v2_6::Document = shape(value)?;
            check(&source)?;
            let (v3_0, report) = v3_0::from_v2_6::convert(source);
            Ok(Loaded {
                document: v3_0.into(),
                source_version: SourceVersion::V2_6,
                notes: report.notes.iter().map(ToString::to_string).collect(),
                warnings: Vec::new(),
            })
        }
        Some("3.0.0") => {
            let warnings = channel_messages_from_operations(&mut value);
            let source: v3_0::Document = shape(value)?;
            check(&source)?;
            Ok(Loaded {
                document: source.into(),
                source_version: SourceVersion::V3_0,
                notes: Vec::new(),
                warnings,
            })
        }
        Some("3.1.0") => {
            let warnings = channel_messages_from_operations(&mut value);
            let document: v3_1::Document = shape(value)?;
            check(&document)?;
            Ok(Loaded {
                document,
                source_version: SourceVersion::V3_1,
                notes: Vec::new(),
                warnings,
            })
        }
        _ => Err(Error::Version { found }),
    }
}

const CHANNELS: &str = "#/channels/";
const COMPONENT_MESSAGES: &str = "#/components/messages/";

/// The relaxed rule "channel messages from operations" (see the module doc).
///
/// For each inline channel with no messages: each operation on it that points
/// at `#/components/messages/<name>` adds `<name>` to the channel's messages,
/// and its pointer changes to `#/channels/<channel>/messages/<name>`.
fn channel_messages_from_operations(document: &mut Value) -> Vec<String> {
    let empty_channels: Vec<String> = match document.get("channels").and_then(Value::as_object) {
        Some(channels) => channels
            .iter()
            .filter(|(_, c)| {
                c.get("$ref").is_none()
                    && c.get("messages")
                        .and_then(Value::as_object)
                        .is_none_or(|m| m.is_empty())
            })
            .map(|(name, _)| name.clone())
            .collect(),
        None => return Vec::new(),
    };
    let mut warnings = Vec::new();
    for channel in empty_channels {
        let channel_ref = format!("{CHANNELS}{}", escape(&channel));
        let mut added = Vec::<String>::new();
        if let Some(operations) = document
            .get_mut("operations")
            .and_then(Value::as_object_mut)
        {
            for operation in operations.values_mut() {
                let on_channel = operation
                    .pointer("/channel/$ref")
                    .and_then(Value::as_str)
                    .is_some_and(|r| r == channel_ref);
                if !on_channel {
                    continue;
                }
                let Some(messages) = operation.get_mut("messages").and_then(Value::as_array_mut)
                else {
                    continue;
                };
                for message in messages {
                    let Some(target) = message.get("$ref").and_then(Value::as_str) else {
                        continue;
                    };
                    let Some(name) = target.strip_prefix(COMPONENT_MESSAGES) else {
                        continue;
                    };
                    let name = name.to_owned();
                    message["$ref"] = Value::String(format!("{channel_ref}/messages/{name}"));
                    if !added.contains(&name) {
                        added.push(name);
                    }
                }
            }
        }
        if added.is_empty() {
            continue;
        }
        let messages: serde_json::Map<String, Value> = added
            .iter()
            .map(|name| {
                let target = format!("{COMPONENT_MESSAGES}{name}");
                (unescape(name), serde_json::json!({ "$ref": target }))
            })
            .collect();
        document["channels"][&channel]["messages"] = Value::Object(messages);
        warnings.push(format!(
            "channel `{channel}` lists no messages; it gets the messages of its operations: {}",
            added
                .iter()
                .map(|n| unescape(n))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    warnings
}

/// Escape a key for a JSON Pointer (RFC 6901).
fn escape(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

fn unescape(token: &str) -> String {
    token.replace("~1", "/").replace("~0", "~")
}

fn shape<T: DeserializeOwned>(value: Value) -> Result<T, Error> {
    serde_path_to_error::deserialize(value).map_err(|e| Error::Shape {
        path: e.path().to_string(),
        message: e.inner().to_string(),
    })
}

fn check(document: &impl Validate) -> Result<(), Error> {
    document
        .validate(EnumSet::empty())
        .map_err(|e| Error::Invalid {
            errors: e.errors.iter().map(ToString::to_string).collect(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const V3_0: &str = r##"
asyncapi: 3.0.0
info: { title: T, version: "1" }
channels:
  chat:
    address: /chat
    messages:
      hello: { payload: { type: string } }
operations:
  sendHello:
    action: send
    channel: { $ref: "#/channels/chat" }
"##;

    #[test]
    fn a_3_0_document_converts_to_3_1() {
        let loaded = load_str(V3_0).unwrap();
        assert_eq!(loaded.source_version, SourceVersion::V3_0);
        assert_eq!(loaded.document.asyncapi.to_string(), "3.1.0");
        assert!(loaded.document.channels.contains_key("chat"));
    }

    #[test]
    fn a_channel_with_no_messages_gets_those_of_its_operations() {
        let text = r##"
asyncapi: 3.0.0
info: { title: T, version: "1" }
channels:
  chat: { address: /chat }
operations:
  send:
    action: send
    channel: { $ref: "#/channels/chat" }
    messages: [{ $ref: "#/components/messages/Hello" }]
  receive:
    action: receive
    channel: { $ref: "#/channels/chat" }
    messages: [{ $ref: "#/components/messages/Hello" }, { $ref: "#/components/messages/Bye" }]
components:
  messages:
    Hello: { payload: { type: string } }
    Bye: { payload: { type: string } }
"##;
        let loaded = load_str(text).unwrap();
        let channel = loaded.document.channels["chat"].item().unwrap();
        let mut names: Vec<_> = channel.messages.keys().cloned().collect();
        names.sort();
        assert_eq!(names, ["Bye", "Hello"]);
        assert_eq!(loaded.warnings.len(), 1, "{:?}", loaded.warnings);
        assert!(loaded.warnings[0].contains("channel `chat`"));
    }

    #[test]
    fn a_channel_with_messages_is_not_changed() {
        let loaded = load_str(V3_0).unwrap();
        assert!(loaded.warnings.is_empty());
    }

    #[test]
    fn an_unknown_version_is_refused() {
        let err = load_str("asyncapi: 2.0.0\ninfo: { title: T, version: '1' }\n").unwrap_err();
        assert!(matches!(err, Error::Version { found: Some(ref v) } if v == "2.0.0"));
    }

    #[test]
    fn a_shape_error_names_its_place() {
        let text = V3_0.replace("title: T", "title: [1, 2]");
        let err = load_str(&text).unwrap_err();
        let Error::Shape { path, .. } = &err else {
            panic!("{err}");
        };
        assert_eq!(path, "info.title");

        // Inside a `$ref`-or-item entry the path stops at the entry: serde
        // tries both forms and reports neither.
        let text = V3_0.replace("address: /chat", "address: [1, 2]");
        let err = load_str(&text).unwrap_err();
        let Error::Shape { path, .. } = &err else {
            panic!("{err}");
        };
        assert_eq!(path, "channels.chat");
    }

    #[test]
    fn a_syntax_error_names_its_line() {
        let err = load_str("asyncapi: 3.0.0\ninfo: [\n").unwrap_err();
        let Error::Syntax { message } = &err else {
            panic!("{err}");
        };
        assert!(message.contains("line"), "{message}");
    }
}
