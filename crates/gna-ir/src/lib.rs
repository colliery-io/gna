//! The intermediate representation (IR) of Gná.
//!
//! The IR is the one model that every emitter reads. [`normalize`] builds it
//! from a loaded AsyncAPI document: each `$ref` is followed, and names stay
//! as the document gives them. Each emitter cases names for its language.
//!
//! `ir_version` changes when the shape of the IR changes, so that a snapshot
//! or a stored IR shows the change.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

mod avro;
mod normalize;
mod schema;
mod unions;

pub use normalize::{Error, Options, normalize};

/// The version of the IR shape. Change it when the shape changes.
pub const IR_VERSION: u32 = 8;

/// Which application the document describes (GNA-A-0002).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    /// The document's `send` is what the client receives.
    #[default]
    Server,
    /// The document's `send` is what the client sends.
    Client,
}

/// The IR of one AsyncAPI document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ir {
    pub ir_version: u32,
    /// The AsyncAPI version the document declared, before conversion to 3.1.
    pub source_version: String,
    /// Which application the document describes. The unions of each
    /// channel are from the client's point of view.
    pub document_describes: Side,
    pub info: Info,
    pub servers: Vec<Server>,
    pub channels: Vec<Channel>,
    pub operations: Vec<Operation>,
    /// The schemas of `#/components/schemas`, by name. A [`SchemaKind::Ref`]
    /// names one of them.
    pub schemas: Vec<NamedSchema>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Info {
    pub title: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Server {
    pub name: String,
    pub host: String,
    pub protocol: String,
    /// The variables of `host` and `pathname`, such as `{port}`
    /// (GNA-T-0090).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<ServerVariable>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pathname: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The ways a client can authenticate to the server.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub security: Vec<SecurityScheme>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kafka: Option<KafkaServer>,
}

/// A security scheme of a server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecurityScheme {
    /// The key in `#/components/securitySchemes`, or `<server>_<n>` inline.
    pub name: String,
    #[serde(flatten)]
    pub kind: SecurityKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SecurityKind {
    /// `Authorization: Bearer <token>`.
    Bearer,
    /// `Authorization: Basic <user:password>`.
    Basic,
    /// A key in a header or in the query of the handshake.
    ApiKey {
        location: KeyLocation,
        param: String,
    },
    /// A user name and a password (`userPassword`), as for Kafka SASL.
    UserPassword,
    /// SASL with this mechanism: `plain`, `scramSha256`, `scramSha512` or
    /// `gssapi` (GNA-T-0091).
    Sasl { mechanism: String },
    /// A client certificate (`X509`).
    X509,
    /// A scheme that Gná has no helper for (oauth2, cookies, ...).
    Other { scheme_type: String },
}

/// The Kafka binding of a server (binding 0.5.0, GNA-T-0091).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct KafkaServer {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_registry_url: Option<String>,
    /// `apicurio`, `confluent`, `ibm` or `karapace`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_registry_vendor: Option<String>,
}

/// The Kafka binding of a channel.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct KafkaChannel {
    /// The topic; the channel address when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partitions: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replicas: Option<u64>,
    /// Topic settings as the document gives them, such as `retention.ms`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub topic_configuration: BTreeMap<String, Value>,
}

/// The Kafka binding of an operation: fixed values from the `const`, a
/// one-value `enum` or the `default` of each schema.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct KafkaOperation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
}

/// The Kafka binding of a message.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct KafkaMessage {
    /// The schema of the message key, as JSON (a JSON Schema or an Avro
    /// schema).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<Value>,
    /// The key as an IR schema: Avro when the payload is Avro, else JSON
    /// Schema (GNA-T-0093).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_schema: Option<Schema>,
    /// `header` or `payload`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_id_location: Option<String>,
    /// `confluent`, `apicurio-legacy`, `apicurio-new`, or a byte count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_id_payload_encoding: Option<String>,
    /// `TopicIdStrategy`, `RecordIdStrategy` or `TopicRecordIdStrategy`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_lookup_strategy: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeyLocation {
    Header,
    Query,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Channel {
    /// The key of the channel in the document.
    pub name: String,
    /// The address, with `{parameter}` placeholders. `None` when the
    /// address is unknown or dynamic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<Parameter>,
    pub messages: Vec<Message>,
    /// The messages that the client receives on this channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inbound: Option<Union>,
    /// The messages that the client sends on this channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outbound: Option<Union>,
    /// Close codes of the server that end the client, from the channel
    /// extension `x-gna-stop-close-codes`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stop_close_codes: Vec<u16>,
    /// Close codes of the server that end the client with no error, from
    /// the channel extension `x-gna-end-close-codes` (GNA-T-0053).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub end_close_codes: Vec<u16>,
    /// The largest message the client must accept, in bytes, from the
    /// extension `x-gna-max-message-bytes` of the channel, or else the
    /// largest of the servers' (GNA-T-0051).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_message_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kafka: Option<KafkaChannel>,
}

/// The messages of one direction of a channel. A decoded message is one of
/// the members, or the unknown case: a message the document does not name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Union {
    /// The payload property whose value names the member. `None` when the
    /// union has one member.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    pub members: Vec<UnionMember>,
    /// The name of the unknown case. It differs from each member name.
    pub unknown_name: String,
    /// Adjacent tagging: each member payload is an object with only the tag
    /// and this property, which holds the message body (`{type, body}`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnionMember {
    /// The key of the message in the channel.
    pub message: String,
    /// The value of the tag property for this member.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag_value: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Parameter {
    pub name: String,
    #[serde(default, rename = "enum", skip_serializing_if = "Vec::is_empty")]
    pub enum_values: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    /// The key of the message in its channel.
    pub key: String,
    /// The `name` field of the message, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Schema>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<Schema>,
    /// The WebSocket frame that carries the message, from the extension
    /// `x-gna-frame` on the message or its channel. Text by default.
    #[serde(default, skip_serializing_if = "Frame::is_text")]
    pub frame: Frame,
    /// Where the message holds the ID that ties a reply to its request
    /// (GNA-T-0080).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correlation_id: Option<CorrelationId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kafka: Option<KafkaMessage>,
    /// The Avro schema of the payload, as the document gives it (files
    /// loaded), when the payload is Avro (GNA-T-0093). The codecs need it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avro_schema: Option<Value>,
}

/// A server variable: `{name}` in the host or the pathname.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerVariable {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    /// The allowed values, when the document lists them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enum_values: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// The `correlationId` of a message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CorrelationId {
    /// A runtime expression, such as `$message.payload#/reqid`.
    pub location: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// The reply of a request/reply operation (GNA-T-0080).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    /// The channel of the reply: the operation's channel when the document
    /// names none.
    pub channel: String,
    /// The keys of the reply messages, in the reply channel. All of its
    /// messages when the document lists none.
    pub messages: Vec<String>,
    /// The runtime expression of a reply address, such as
    /// `$message.header#/replyTo`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// `x-gna-reply-order: fifo` on the operation: the server answers each
    /// request in order, with no correlation ID (GNA-T-0088).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fifo: bool,
}

/// The WebSocket frame type of a message. The payload is JSON either way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Frame {
    #[default]
    Text,
    Binary,
}

impl Frame {
    pub fn is_text(&self) -> bool {
        *self == Frame::Text
    }
}

/// An operation as the document gives it. `action` is from the point of
/// view of the application that the document describes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Operation {
    pub name: String,
    pub action: Action,
    /// The name of the channel.
    pub channel: String,
    /// The keys of the messages, in the channel.
    pub messages: Vec<String>,
    /// The reply, for a request/reply operation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<Reply>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kafka: Option<KafkaOperation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Send,
    Receive,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NamedSchema {
    pub name: String,
    pub schema: Schema,
}

/// A JSON Schema draft-07 schema, in the subset that Gná generates types for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Schema {
    #[serde(flatten)]
    pub kind: SchemaKind,
    /// `null` is a valid value too.
    #[serde(default, skip_serializing_if = "is_false")]
    pub nullable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(default, rename = "const", skip_serializing_if = "Option::is_none")]
    pub const_value: Option<Value>,
    #[serde(default, rename = "enum", skip_serializing_if = "Vec::is_empty")]
    pub enum_values: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    /// The name of the property that tells the members of a union apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discriminator: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub deprecated: bool,
    /// The smallest value of a number, when given: `minimum: 0` makes an
    /// unsigned integer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maximum: Option<f64>,
    /// `contentEncoding` of a string, such as `base64`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_encoding: Option<String>,
    /// An existing Rust type to use for this schema (`x-rust-type`), such as
    /// a type that a server shares with its clients.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rust_type: Option<String>,
}

impl Schema {
    pub fn new(kind: SchemaKind) -> Self {
        Self {
            kind,
            nullable: false,
            title: None,
            description: None,
            format: None,
            const_value: None,
            enum_values: Vec::new(),
            default: None,
            discriminator: None,
            deprecated: false,
            minimum: None,
            maximum: None,
            content_encoding: None,
            rust_type: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SchemaKind {
    /// A schema of `#/components/schemas`, by name.
    Ref {
        name: String,
    },
    Object {
        properties: Vec<Property>,
        #[serde(default, skip_serializing_if = "AdditionalProperties::is_any")]
        additional_properties: AdditionalProperties,
    },
    Array {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        items: Option<Box<Schema>>,
    },
    String,
    Integer,
    Number,
    Boolean,
    Null,
    OneOf {
        variants: Vec<Schema>,
    },
    AnyOf {
        variants: Vec<Schema>,
    },
    /// A `oneOf` or `anyOf` with a `discriminator`. The tag value of each
    /// variant comes from its `const` or one-value `enum`.
    TaggedUnion {
        tag: String,
        variants: Vec<TaggedVariant>,
        unknown_name: String,
    },
    AllOf {
        parts: Vec<Schema>,
    },
    /// Any JSON value.
    Any,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaggedVariant {
    pub tag_value: Value,
    pub schema: Schema,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Property {
    pub name: String,
    pub required: bool,
    pub schema: Schema,
}

/// What an object allows beyond its named properties.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdditionalProperties {
    /// Any other property (the JSON Schema default).
    #[default]
    Any,
    /// No other property.
    None,
    /// Other properties of this schema.
    Schema(Box<Schema>),
}

impl AdditionalProperties {
    fn is_any(&self) -> bool {
        matches!(self, Self::Any)
    }
}

fn is_false(b: &bool) -> bool {
    !b
}
