//! The type model: the named types of a document, shared by every emitter.
//!
//! The model gives each type that an SDK needs one name, so the three
//! languages name and split types the same way:
//! - each schema of `#/components/schemas` is a named type;
//! - an inline object, string enum or union is hoisted to a named type, and
//!   takes its name from where it is (parent and property, or the message);
//! - each direction of a channel is a union type, `<Channel>Inbound` or
//!   `<Channel>Outbound` (GNA-T-0006, GNA-A-0002).
//!
//! Names are PascalCase, unique in any casing, and avoid the builtin type
//! names of Rust, Python and TypeScript.

use gna_ir::Ir;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::fmt;

mod builder;
mod channels;
mod rename;
mod requests;

use builder::Builder;

/// The named types and channels of one document.
#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub types: Vec<TypeDef>,
    pub channels: Vec<ChannelModel>,
    /// What the model left out, such as a reply that gets no `request_x`
    /// (GNA-T-0081). The CLI prints them.
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TypeDef {
    pub name: String,
    pub doc: Option<String>,
    pub body: TypeBody,
    /// An existing Rust type for this type (`x-rust-type`): the Rust
    /// emitter uses it and emits no definition.
    pub rust_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeBody {
    Struct {
        fields: Vec<Field>,
        /// The type of other properties, when the schema names one.
        extra: Option<TypeRef>,
    },
    /// A string with a closed set of values.
    StringEnum {
        values: Vec<String>,
    },
    /// An integer with a closed set of values (`type: integer` and an `enum`
    /// of more than one value). `names` has a name for each value, in
    /// order, when the document or `--enum-names` gives them; else it is
    /// empty.
    IntegerEnum {
        values: Vec<i64>,
        names: Vec<String>,
    },
    /// A union whose member is known from a tag, with an unknown case. `tag`
    /// is `None` only for a union of one member.
    Tagged {
        tag: Option<String>,
        variants: Vec<Variant>,
        unknown: String,
        /// Adjacent tagging (`{tag, content}`): the content property. The
        /// variant types are then the content types.
        content: Option<String>,
    },
    /// A `oneOf` or `anyOf` with no discriminator: the first member that
    /// fits.
    Untagged {
        variants: Vec<Variant>,
    },
    Alias {
        target: TypeRef,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Variant {
    pub name: String,
    pub tag_value: Option<Value>,
    /// `None` for a message with no payload.
    pub ty: Option<TypeRef>,
    /// The message goes in a binary frame (`x-gna-frame: binary`).
    pub binary: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    /// The name in JSON.
    pub name: String,
    pub ty: TypeRef,
    pub required: bool,
    pub doc: Option<String>,
    /// The one value of the field, from `const` or a one-value `enum`.
    pub const_value: Option<Value>,
    /// The field is the tag of a union that this struct is a member of.
    pub is_tag: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeRef {
    String,
    Integer {
        bits32: bool,
        /// `minimum: 0` or a `uint` format.
        unsigned: bool,
    },
    /// Bytes: an array of integers 0..255 in JSON, or a base64 string.
    Bytes {
        base64: bool,
    },
    /// A UUID string (`format: uuid`), with the `typed_formats` option.
    Uuid,
    /// A date-time string (`format: date-time`), with the `typed_formats` option.
    DateTime,
    Number,
    Boolean,
    /// Any JSON value.
    Any,
    Null,
    Named(String),
    List(Box<TypeRef>),
    /// A JSON object with string keys.
    Map(Box<TypeRef>),
    Nullable(Box<TypeRef>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChannelModel {
    pub name: String,
    /// The channel name in PascalCase.
    pub type_name: String,
    pub address: Option<String>,
    pub parameters: Vec<String>,
    /// The name of the inbound union type.
    pub inbound: Option<String>,
    /// The name of the outbound union type.
    pub outbound: Option<String>,
    /// The name of the channel's client class in every SDK. `None` when the
    /// channel has no messages.
    pub client_name: Option<String>,
    /// Close codes that end the client (`x-gna-stop-close-codes`).
    pub stop_close_codes: Vec<u16>,
    /// Close codes that end the client with no error (`x-gna-end-close-codes`).
    pub end_close_codes: Vec<u16>,
    /// The largest message the client must accept (`x-gna-max-message-bytes`).
    pub max_message_bytes: Option<u64>,
    /// The request/reply pairs of the channel: one per request message
    /// (GNA-T-0081).
    pub requests: Vec<RequestModel>,
}

/// A request message whose reply comes on the same channel, matched by a
/// correlation ID in the payload (GNA-T-0081).
#[derive(Debug, Clone, PartialEq)]
pub struct RequestModel {
    /// The key of the request message in the channel.
    pub message: String,
    /// The variant of the request in the outbound union.
    pub variant: String,
    /// The name of the reply union type: the reply messages and an unknown
    /// member.
    pub reply: String,
    /// The JSON pointer of the ID in the request, such as `/reqid`.
    pub request_pointer: String,
    /// The JSON pointer of the ID in the reply.
    pub reply_pointer: String,
    /// The ID is a string (the client makes a UUID); else an integer.
    pub string_id: bool,
    /// `x-gna-reply-order: fifo`: replies match requests in order, with no
    /// correlation ID; the pointers are empty (GNA-T-0088).
    pub fifo: bool,
    /// For `fifo`: the tag property of the reply union, and the tag value of
    /// each reply message. An inbound message with one of these values is a
    /// reply. No tag: each inbound message is a reply.
    pub reply_tag: Option<String>,
    pub reply_tag_values: Vec<Value>,
}

/// Why the model cannot be built.
#[derive(Debug, Clone, PartialEq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// Options of the type model.
#[derive(Debug, Clone, Copy, Default)]
pub struct ModelOptions {
    /// `format: uuid` and `date-time` become UUID and date-time types, not
    /// strings.
    pub typed_formats: bool,
}

/// Build the type model of an IR.
pub fn build(ir: &Ir) -> Result<Model, Error> {
    build_with(ir, ModelOptions::default())
}

/// Build the type model of an IR with options.
pub fn build_with(ir: &Ir, options: ModelOptions) -> Result<Model, Error> {
    let mut builder = Builder {
        ir,
        options,
        types: Vec::new(),
        used: HashSet::new(),
        components: BTreeMap::new(),
        warnings: Vec::new(),
    };
    for named in &ir.schemas {
        let name = builder.unique(&named.name);
        builder.components.insert(named.name.clone(), name);
    }
    for named in &ir.schemas {
        let name = builder.components[&named.name].clone();
        builder.define(name, &named.schema)?;
    }
    let mut warnings = Vec::new();
    let channels = builder.channels(&mut warnings)?;
    // The types of the schemas and messages, now all built.
    warnings.append(&mut builder.warnings);
    builder.mark_tags();
    Ok(Model {
        types: builder.types,
        channels,
        warnings,
    })
}

/// Lower case with letters and digits only.
pub(crate) fn fold(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

impl Model {
    /// True when some type reference of the model holds a reference that
    /// `pred` accepts, at any depth.
    pub fn uses(&self, pred: impl Fn(&TypeRef) -> bool + Copy) -> bool {
        fn walk(t: &TypeRef, pred: &impl Fn(&TypeRef) -> bool) -> bool {
            pred(t)
                || match t {
                    TypeRef::List(i) | TypeRef::Map(i) | TypeRef::Nullable(i) => walk(i, pred),
                    _ => false,
                }
        }
        self.types.iter().any(|def| match &def.body {
            TypeBody::Struct { fields, extra } => {
                fields.iter().any(|f| walk(&f.ty, &pred))
                    || extra.as_ref().is_some_and(|e| walk(e, &pred))
            }
            TypeBody::Tagged { variants, .. } | TypeBody::Untagged { variants } => variants
                .iter()
                .any(|v| v.ty.as_ref().is_some_and(|t| walk(t, &pred))),
            TypeBody::Alias { target } => walk(target, &pred),
            TypeBody::StringEnum { .. } | TypeBody::IntegerEnum { .. } => false,
        })
    }
}
