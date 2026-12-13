//! Build the IR from a loaded document.
//!
//! The normalizer reads the v3.1 document as JSON and follows each local
//! `$ref` chain. A `$ref` to another file, a loop of refs, or a ref to a
//! missing place is an error.

use std::collections::HashSet;
use std::fmt;

use gna_asyncapi::load::Loaded;
use serde_json::{Map, Value};

use crate::schema::SchemaBuilder;
use crate::{
    Action, Channel, IR_VERSION, Info, Ir, Message, NamedSchema, Operation, Parameter, Server, Side,
};

/// Why a document has no IR. `pointer` is the JSON Pointer of the place.
#[derive(Debug, Clone, PartialEq)]
pub struct Error {
    pub pointer: String,
    pub message: String,
}

impl Error {
    pub(crate) fn new(pointer: &str, message: impl Into<String>) -> Self {
        Self {
            pointer: pointer.to_owned(),
            message: message.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "at #{}: {}", self.pointer, self.message)
    }
}

impl std::error::Error for Error {}

/// How to read the document.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// Which application the document describes (GNA-A-0002).
    pub document_describes: Side,
}

/// Build the IR of a loaded document.
pub fn normalize(loaded: &Loaded, options: Options) -> Result<Ir, Error> {
    let root = serde_json::to_value(&loaded.document)
        .map_err(|e| Error::new("", format!("cannot read the document: {e}")))?;
    let doc = Doc { root: &root };

    let info = doc.info()?;
    let servers = doc.servers()?;
    let channels = doc.channels()?;
    let operations = doc.operations(&channels)?;
    let schemas = doc.component_schemas()?;

    let mut ir = Ir {
        ir_version: IR_VERSION,
        source_version: loaded.source_version.to_string(),
        document_describes: options.document_describes,
        info,
        servers,
        channels,
        operations,
        schemas,
    };
    crate::unions::tag_schema_unions(&mut ir)?;
    crate::unions::channel_unions(&mut ir, &root)?;
    Ok(ir)
}

pub(crate) struct Doc<'a> {
    pub(crate) root: &'a Value,
}

impl<'a> Doc<'a> {
    /// Follow `$ref`s from `value` at `pointer` to the object they end at.
    /// Returns the object and its pointer.
    pub(crate) fn resolve(
        &self,
        value: &'a Value,
        pointer: &str,
    ) -> Result<(&'a Value, String), Error> {
        let mut current = value;
        let mut at = pointer.to_owned();
        let mut seen = HashSet::new();
        while let Some(target) = current.get("$ref").and_then(Value::as_str) {
            let next = local_pointer(target, &at)?;
            if !seen.insert(next.clone()) {
                return Err(Error::new(&at, format!("`$ref` loop through `{target}`")));
            }
            current = self
                .root
                .pointer(&next)
                .ok_or_else(|| Error::new(&at, format!("`$ref` `{target}` leads nowhere")))?;
            at = next;
        }
        Ok((current, at))
    }

    fn info(&self) -> Result<Info, Error> {
        let info = self
            .root
            .get("info")
            .ok_or_else(|| Error::new("", "no `info`"))?;
        Ok(Info {
            title: string(info, "title").unwrap_or_default(),
            version: string(info, "version").unwrap_or_default(),
            description: string(info, "description"),
        })
    }

    fn servers(&self) -> Result<Vec<Server>, Error> {
        let mut servers = Vec::new();
        for (name, value) in entries(self.root, "servers") {
            let (server, at) = self.resolve(value, &child("/servers", name))?;
            let mut security = Vec::new();
            if let Some(list) = server.get("security").and_then(Value::as_array) {
                for (i, entry) in list.iter().enumerate() {
                    let scheme_name = entry
                        .get("$ref")
                        .and_then(Value::as_str)
                        .and_then(|r| r.strip_prefix("#/components/securitySchemes/"))
                        .map(unescape)
                        .unwrap_or_else(|| format!("{name}_{i}"));
                    let (scheme, _) = self.resolve(entry, &format!("{at}/security/{i}"))?;
                    security.push(crate::SecurityScheme {
                        name: scheme_name,
                        kind: security_kind(scheme),
                        description: string(scheme, "description"),
                    });
                }
            }
            let mut variables = Vec::new();
            for (var, value) in server
                .get("variables")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
            {
                let (value, _) = self.resolve(value, &format!("{at}/variables/{var}"))?;
                variables.push(crate::ServerVariable {
                    name: var.clone(),
                    default: string(value, "default"),
                    enum_values: value
                        .get("enum")
                        .and_then(Value::as_array)
                        .map(|list| {
                            list.iter()
                                .filter_map(|v| v.as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default(),
                    description: string(value, "description"),
                });
            }
            servers.push(Server {
                name: name.clone(),
                host: string(server, "host").unwrap_or_default(),
                protocol: string(server, "protocol").unwrap_or_default(),
                variables,
                pathname: string(server, "pathname"),
                description: string(server, "description"),
                security,
                kafka: self
                    .kafka_binding(server, &at)?
                    .map(|k| crate::KafkaServer {
                        schema_registry_url: string(k, "schemaRegistryUrl"),
                        schema_registry_vendor: string(k, "schemaRegistryVendor"),
                    }),
            });
        }
        Ok(servers)
    }

    fn channels(&self) -> Result<Vec<Channel>, Error> {
        let mut channels = Vec::new();
        for (name, value) in entries(self.root, "channels") {
            let (channel, at) = self.resolve(value, &child("/channels", name))?;

            let mut parameters = Vec::new();
            for (pname, pvalue) in entries(channel, "parameters") {
                let (param, _) =
                    self.resolve(pvalue, &child(&format!("{at}/parameters"), pname))?;
                parameters.push(Parameter {
                    name: pname.clone(),
                    enum_values: param
                        .get("enum")
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_owned)
                                .collect()
                        })
                        .unwrap_or_default(),
                    default: string(param, "default"),
                    description: string(param, "description"),
                });
            }

            let channel_frame = frame(channel, &at)?;
            let mut messages = Vec::new();
            for (key, mvalue) in entries(channel, "messages") {
                let mpointer = child(&format!("{at}/messages"), key);
                let mut message = self.message(key, mvalue, &mpointer)?;
                if message.frame == crate::Frame::Text {
                    message.frame = channel_frame;
                }
                messages.push(message);
            }

            let stop_close_codes = close_codes(channel, "x-gna-stop-close-codes", &at)?;
            let end_close_codes = close_codes(channel, "x-gna-end-close-codes", &at)?;
            if let Some(code) = end_close_codes
                .iter()
                .find(|c| stop_close_codes.contains(c))
            {
                return Err(Error::new(
                    &at,
                    format!(
                        "close code {code} is in `x-gna-stop-close-codes` and `x-gna-end-close-codes`; a code either stops the client with an error or ends it cleanly"
                    ),
                ));
            }
            let servers_max = entries(self.root, "servers")
                .map(|(key, server)| max_message_bytes(server, &child("/servers", key)))
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .flatten()
                .max();
            let max_message_bytes = max_message_bytes(channel, &at)?.or(servers_max);
            channels.push(Channel {
                name: name.clone(),
                address: string(channel, "address"),
                parameters,
                messages,
                inbound: None,
                outbound: None,
                stop_close_codes,
                end_close_codes,
                max_message_bytes,
                description: string(channel, "description"),
                kafka: self
                    .kafka_binding(channel, &at)?
                    .map(|k| crate::KafkaChannel {
                        topic: string(k, "topic"),
                        partitions: k.get("partitions").and_then(Value::as_u64),
                        replicas: k.get("replicas").and_then(Value::as_u64),
                        topic_configuration: k
                            .get("topicConfiguration")
                            .and_then(Value::as_object)
                            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                            .unwrap_or_default(),
                    }),
            });
        }
        Ok(channels)
    }

    fn message(&self, key: &str, value: &'a Value, pointer: &str) -> Result<Message, Error> {
        let (message, at) = self.resolve(value, pointer)?;
        let payload = match message.get("payload") {
            Some(p) => Some(self.payload(p, &format!("{at}/payload"))?),
            None => None,
        };
        let headers = match message.get("headers") {
            Some(h) => Some(self.payload(h, &format!("{at}/headers"))?),
            None => None,
        };
        let frame = frame(message, &at)?;
        let correlation_id = match message.get("correlationId") {
            Some(c) => {
                let (c, _) = self.resolve(c, &format!("{at}/correlationId"))?;
                string(c, "location").map(|location| crate::CorrelationId {
                    location,
                    description: string(c, "description"),
                })
            }
            None => None,
        };
        // The raw Avro schema of an Avro payload (GNA-T-0093).
        let avro_schema = message
            .get("payload")
            .and_then(Value::as_object)
            .filter(|o| is_multi_format(o))
            .filter(|o| {
                o.get("schemaFormat")
                    .and_then(Value::as_str)
                    .is_some_and(crate::avro::is_avro_format)
            })
            .map(|o| o["schema"].clone());
        let key_schema = match self.kafka_binding(message, &at)?.and_then(|k| k.get("key")) {
            Some(key) if avro_schema.is_some() => Some(crate::avro::convert(
                key,
                &format!("{at}/bindings/kafka/key"),
            )?),
            Some(key) => {
                Some(SchemaBuilder::new(self).build(key, &format!("{at}/bindings/kafka/key"))?)
            }
            None => None,
        };
        let kafka = self
            .kafka_binding(message, &at)?
            .map(|k| crate::KafkaMessage {
                key_schema: key_schema.clone(),
                key: k.get("key").cloned(),
                schema_id_location: string(k, "schemaIdLocation"),
                schema_id_payload_encoding: k.get("schemaIdPayloadEncoding").and_then(
                    |v| match v {
                        Value::String(s) => Some(s.clone()),
                        Value::Number(n) => Some(n.to_string()),
                        _ => None,
                    },
                ),
                schema_lookup_strategy: string(k, "schemaLookupStrategy"),
            });
        Ok(Message {
            frame,
            correlation_id,
            kafka,
            avro_schema,
            key: key.to_owned(),
            name: string(message, "name"),
            title: string(message, "title"),
            summary: string(message, "summary"),
            description: string(message, "description"),
            content_type: string(message, "contentType"),
            payload,
            headers,
        })
    }

    /// A payload or headers: a schema, or a Multi Format Schema Object whose
    /// format is AsyncAPI Schema or JSON Schema.
    fn payload(&self, value: &'a Value, pointer: &str) -> Result<crate::Schema, Error> {
        // A `$ref` here goes to the schema builder, which keeps a ref to a
        // component schema by name.
        if let Some(object) = value.as_object()
            && is_multi_format(object)
        {
            if let Some(format) = object.get("schemaFormat").and_then(Value::as_str)
                && crate::avro::is_avro_format(format)
            {
                return crate::avro::convert(&object["schema"], &format!("{pointer}/schema"));
            }
            if let Some(format) = object.get("schemaFormat").and_then(Value::as_str)
                && !is_json_schema_format(format)
            {
                return Err(Error::new(
                    pointer,
                    format!(
                        "schema format `{format}` is not supported (use AsyncAPI Schema, JSON Schema or Avro)"
                    ),
                ));
            }
            let schema = &object["schema"];
            return SchemaBuilder::new(self).build(schema, &format!("{pointer}/schema"));
        }
        SchemaBuilder::new(self).build(value, pointer)
    }

    /// The `kafka` binding of a server, a channel, an operation or a message,
    /// with `$ref`s resolved (GNA-T-0091).
    fn kafka_binding(&self, holder: &'a Value, at: &str) -> Result<Option<&'a Value>, Error> {
        let Some(bindings) = holder.get("bindings") else {
            return Ok(None);
        };
        let (bindings, bat) = self.resolve(bindings, &format!("{at}/bindings"))?;
        let Some(kafka) = bindings.get("kafka") else {
            return Ok(None);
        };
        let (kafka, _) = self.resolve(kafka, &format!("{bat}/kafka"))?;
        Ok(Some(kafka))
    }

    fn operations(&self, channels: &[Channel]) -> Result<Vec<Operation>, Error> {
        let mut operations = Vec::new();
        for (name, value) in entries(self.root, "operations") {
            let (operation, at) = self.resolve(value, &child("/operations", name))?;
            let action = match operation.get("action").and_then(Value::as_str) {
                Some("send") => Action::Send,
                Some("receive") => Action::Receive,
                other => {
                    return Err(Error::new(
                        &at,
                        format!("action {other:?} is not send or receive"),
                    ));
                }
            };
            let channel_ref = operation
                .pointer("/channel/$ref")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::new(&at, "the operation has no channel `$ref`"))?;
            let channel_name = channel_name(channel_ref).ok_or_else(|| {
                Error::new(
                    &at,
                    format!("channel `{channel_ref}` is not in `#/channels`"),
                )
            })?;
            let channel = channels
                .iter()
                .find(|c| c.name == channel_name)
                .ok_or_else(|| Error::new(&at, format!("no channel `{channel_name}`")))?;

            let messages = message_keys(operation, channel, channel_ref, &at)?;
            let reply = match operation.get("reply") {
                Some(r) => {
                    let (r, rat) = self.resolve(r, &format!("{at}/reply"))?;
                    // No channel: the reply goes on the operation's channel.
                    let (reply_ref, reply_channel) =
                        match r.pointer("/channel/$ref").and_then(Value::as_str) {
                            Some(reply_ref) => {
                                let reply_name =
                                    self::channel_name(reply_ref).ok_or_else(|| {
                                        Error::new(
                                            &rat,
                                            format!("channel `{reply_ref}` is not in `#/channels`"),
                                        )
                                    })?;
                                let reply_channel =
                                    channels.iter().find(|c| c.name == reply_name).ok_or_else(
                                        || Error::new(&rat, format!("no channel `{reply_name}`")),
                                    )?;
                                (reply_ref, reply_channel)
                            }
                            None => (channel_ref, channel),
                        };
                    let address = match r.get("address") {
                        Some(a) => {
                            let (a, _) = self.resolve(a, &format!("{rat}/address"))?;
                            string(a, "location")
                        }
                        None => None,
                    };
                    let fifo = match operation.get("x-gna-reply-order") {
                        None => false,
                        Some(Value::String(s)) if s == "fifo" => true,
                        Some(other) => {
                            return Err(Error::new(
                                &format!("{at}/x-gna-reply-order"),
                                format!(
                                    "`x-gna-reply-order` is {other}; the one value is \"fifo\""
                                ),
                            ));
                        }
                    };
                    Some(crate::Reply {
                        channel: reply_channel.name.clone(),
                        messages: message_keys(r, reply_channel, reply_ref, &rat)?,
                        address,
                        fifo,
                    })
                }
                None => None,
            };

            operations.push(Operation {
                name: name.clone(),
                action,
                channel: channel_name,
                messages,
                reply,
                kafka: self
                    .kafka_binding(operation, &at)?
                    .map(|k| crate::KafkaOperation {
                        group_id: k.get("groupId").and_then(fixed_string),
                        client_id: k.get("clientId").and_then(fixed_string),
                    }),
                summary: string(operation, "summary"),
                description: string(operation, "description"),
            });
        }
        Ok(operations)
    }

    fn component_schemas(&self) -> Result<Vec<NamedSchema>, Error> {
        let Some(schemas) = self
            .root
            .pointer("/components/schemas")
            .and_then(Value::as_object)
        else {
            return Ok(Vec::new());
        };
        let mut named = Vec::new();
        for (name, value) in schemas {
            let pointer = child("/components/schemas", name);
            let schema = if let Some(object) = value.as_object()
                && is_multi_format(object)
            {
                self.payload(value, &pointer)?
            } else {
                SchemaBuilder::new(self).build(value, &pointer)?
            };
            named.push(NamedSchema {
                name: name.clone(),
                schema,
            });
        }
        Ok(named)
    }
}

/// The entries of the object at `key`, or none.
fn entries<'v>(value: &'v Value, key: &str) -> impl Iterator<Item = (&'v String, &'v Value)> {
    value
        .get(key)
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(Map::iter)
}

/// A list of close codes from the extension `key` of a channel.
fn close_codes(channel: &Value, key: &str, at: &str) -> Result<Vec<u16>, Error> {
    let Some(codes) = channel.get(key) else {
        return Ok(Vec::new());
    };
    let list = codes
        .as_array()
        .ok_or_else(|| Error::new(at, format!("`{key}` must be a list")))?;
    list.iter()
        .map(|code| {
            code.as_u64()
                .filter(|c| (1000..=4999).contains(c))
                .map(|c| c as u16)
                .ok_or_else(|| {
                    Error::new(
                        at,
                        format!("close code {code} is not a number from 1000 to 4999"),
                    )
                })
        })
        .collect()
}

/// The extension `x-gna-max-message-bytes`: a positive number of bytes.
fn max_message_bytes(object: &Value, at: &str) -> Result<Option<u64>, Error> {
    match object.get("x-gna-max-message-bytes") {
        None => Ok(None),
        Some(value) => value.as_u64().filter(|n| *n > 0).map(Some).ok_or_else(|| {
            Error::new(
                at,
                format!("`x-gna-max-message-bytes` is {value}; use a positive number of bytes"),
            )
        }),
    }
}

/// The frame type from `x-gna-frame` (`text` or `binary`), text when absent.
fn frame(object: &Value, at: &str) -> Result<crate::Frame, Error> {
    match object.get("x-gna-frame").map(|v| v.as_str()) {
        None => Ok(crate::Frame::Text),
        Some(Some("text")) => Ok(crate::Frame::Text),
        Some(Some("binary")) => Ok(crate::Frame::Binary),
        Some(other) => Err(Error::new(
            at,
            format!("`x-gna-frame` is {other:?}; use `text` or `binary`"),
        )),
    }
}

/// The kind of a Security Scheme Object.
fn security_kind(scheme: &Value) -> crate::SecurityKind {
    use crate::{KeyLocation, SecurityKind};
    let kind = string(scheme, "type").unwrap_or_default();
    let http_scheme = string(scheme, "scheme").map(|s| s.to_ascii_lowercase());
    let location = match string(scheme, "in").as_deref() {
        Some("header") => Some(KeyLocation::Header),
        Some("query") => Some(KeyLocation::Query),
        _ => None,
    };
    match (
        kind.as_str(),
        http_scheme.as_deref(),
        location,
        string(scheme, "name"),
    ) {
        ("http", Some("bearer"), _, _) => SecurityKind::Bearer,
        ("http", Some("basic"), _, _) => SecurityKind::Basic,
        ("httpApiKey", _, Some(location), Some(param)) => SecurityKind::ApiKey { location, param },
        ("userPassword", _, _, _) => SecurityKind::UserPassword,
        ("plain" | "scramSha256" | "scramSha512" | "gssapi", _, _, _) => {
            SecurityKind::Sasl { mechanism: kind }
        }
        ("X509", _, _, _) => SecurityKind::X509,
        _ => SecurityKind::Other { scheme_type: kind },
    }
}

/// A fixed string from a schema: its `const`, a one-value `enum`, or its
/// `default` (GNA-T-0091).
fn fixed_string(schema: &Value) -> Option<String> {
    if let Some(Value::String(s)) = schema.get("const") {
        return Some(s.clone());
    }
    if let Some([Value::String(s)]) = schema
        .get("enum")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    {
        return Some(s.clone());
    }
    string(schema, "default")
}

fn string(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// The pointer of the child `key` under `parent`.
pub(crate) fn child(parent: &str, key: &str) -> String {
    format!("{parent}/{}", key.replace('~', "~0").replace('/', "~1"))
}

pub(crate) fn unescape(token: &str) -> String {
    token.replace("~1", "/").replace("~0", "~")
}

/// The JSON Pointer of a local `$ref` (`#/...`).
pub(crate) fn local_pointer(target: &str, at: &str) -> Result<String, Error> {
    match target.strip_prefix('#') {
        Some(p) if p.is_empty() || p.starts_with('/') => Ok(p.to_owned()),
        _ => Err(Error::new(
            at,
            format!("`$ref` `{target}` points out of the document, which Gná does not follow"),
        )),
    }
}

/// The message keys that `holder` (an operation or a reply) lists, in the
/// channel of `channel_ref`; all of the channel's messages when it lists
/// none.
fn message_keys(
    holder: &Value,
    channel: &Channel,
    channel_ref: &str,
    at: &str,
) -> Result<Vec<String>, Error> {
    let list = match holder.get("messages").and_then(Value::as_array) {
        Some(list) if !list.is_empty() => list,
        _ => return Ok(channel.messages.iter().map(|m| m.key.clone()).collect()),
    };
    let prefix = format!("{channel_ref}/messages/");
    let mut keys = Vec::new();
    for (i, m) in list.iter().enumerate() {
        let target = m.get("$ref").and_then(Value::as_str).unwrap_or_default();
        let key = target.strip_prefix(&prefix).map(unescape).ok_or_else(|| {
            Error::new(
                &format!("{at}/messages/{i}"),
                format!("message `{target}` is not a message of `{channel_ref}`"),
            )
        })?;
        keys.push(key);
    }
    Ok(keys)
}

fn channel_name(channel_ref: &str) -> Option<String> {
    let rest = channel_ref.strip_prefix("#/channels/")?;
    (!rest.contains('/')).then(|| unescape(rest))
}

fn is_multi_format(object: &Map<String, Value>) -> bool {
    object.contains_key("schema") && object.keys().all(|k| k == "schema" || k == "schemaFormat")
}

fn is_json_schema_format(format: &str) -> bool {
    format.starts_with("application/vnd.aai.asyncapi")
        || format.starts_with("application/schema+json")
        || format.starts_with("application/schema+yaml")
}
