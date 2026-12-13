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

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

use gna_ir::{AdditionalProperties, Ir, Schema, SchemaKind};
use heck::ToUpperCamelCase;
use serde_json::Value;

use crate::templates::Lang;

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
    /// The request schema requires the ID field.
    pub id_required: bool,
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

/// Type names that a language has already, or that the generated code of
/// that language imports, in folded form. A model name in the list of a
/// language gets the suffix `Type` in that language only (GNA-T-0059).
fn reserved(lang: Lang) -> &'static [&'static str] {
    match lang {
        Lang::Rust => &[
            // The prelude and std.
            "box",
            "option",
            "result",
            "vec",
            "string",
            "str",
            "self",
            "bool",
            "some",
            "none",
            "ok",
            "err",
            // What the generated code names: runtime imports and helpers.
            "base64bytes",
            "client",
            "config",
            "connection",
            "error",
            "receiver",
            "sender",
            "statewatch",
        ],
        Lang::Python => &[
            // Builtins and pydantic/typing names that the types import.
            "any",
            "annotated",
            "basemodel",
            "beforevalidator",
            "bool",
            "bytes",
            "configdict",
            "dict",
            "discriminator",
            "false",
            "field",
            "float",
            "int",
            "json",
            "list",
            "literal",
            "none",
            "object",
            "optional",
            "plainserializer",
            "set",
            "str",
            "tag",
            "true",
            "type",
            "typeadapter",
            "union",
            // What the generated modules import or define. At the package
            // root a type wins over a runtime name, so those need nothing.
            "base64bytes",
            "bytelist",
            "client",
            "config",
            "decodeerror",
            "dropped",
            "handshake",
            "state",
            "validationerror",
        ],
        Lang::TypeScript => &[
            // Built-in types and globals.
            "any",
            "array",
            "bigint",
            "boolean",
            "date",
            "error",
            "exclude",
            "extract",
            "function",
            "json",
            "map",
            "never",
            "null",
            "number",
            "object",
            "omit",
            "partial",
            "pick",
            "promise",
            "readonly",
            "record",
            "required",
            "set",
            "string",
            "symbol",
            "uint8array",
            "undefined",
            "unknown",
            "void",
            "websocket",
            // What the client module imports from the runtime.
            "client",
            "config",
            "dropped",
            "handshake",
            "state",
        ],
    }
}

fn lang_name(lang: Lang) -> &'static str {
    match lang {
        Lang::Rust => "Rust",
        Lang::Python => "Python",
        Lang::TypeScript => "TypeScript",
    }
}

impl Model {
    /// The model for one language: a type whose name that language has
    /// already gets the suffix `Type`, with a warning that says why
    /// (GNA-T-0059). Other languages keep the name.
    pub fn for_lang(&self, lang: Lang) -> (Model, Vec<String>) {
        let mut taken: HashSet<String> = self.types.iter().map(|d| fold(&d.name)).collect();
        let mut renames: HashMap<String, String> = HashMap::new();
        let mut warnings = Vec::new();
        for def in &self.types {
            if reserved(lang).contains(&fold(&def.name).as_str()) {
                let base = format!("{}Type", def.name);
                let mut name = base.clone();
                let mut n = 2;
                while !taken.insert(fold(&name)) {
                    name = format!("{base}{n}");
                    n += 1;
                }
                warnings.push(format!(
                    "type `{}` is `{name}` in {}: `{}` is a name that {} code has already",
                    def.name,
                    lang_name(lang),
                    def.name,
                    lang_name(lang)
                ));
                renames.insert(def.name.clone(), name);
            }
        }
        let mut model = self.clone();
        if renames.is_empty() {
            return (model, warnings);
        }
        let rename = |name: &mut String| {
            if let Some(new) = renames.get(name.as_str()) {
                *name = new.clone();
            }
        };
        fn walk(t: &mut TypeRef, rename: &dyn Fn(&mut String)) {
            match t {
                TypeRef::Named(n) => rename(n),
                TypeRef::List(i) | TypeRef::Map(i) | TypeRef::Nullable(i) => walk(i, rename),
                _ => {}
            }
        }
        for def in &mut model.types {
            rename(&mut def.name);
            match &mut def.body {
                TypeBody::Struct { fields, extra } => {
                    for f in fields {
                        walk(&mut f.ty, &rename);
                    }
                    if let Some(e) = extra {
                        walk(e, &rename);
                    }
                }
                TypeBody::Tagged { variants, .. } | TypeBody::Untagged { variants } => {
                    for v in variants {
                        if let Some(ty) = &mut v.ty {
                            walk(ty, &rename);
                        }
                    }
                }
                TypeBody::Alias { target } => walk(target, &rename),
                TypeBody::StringEnum { .. } => {}
            }
        }
        for channel in &mut model.channels {
            if let Some(n) = &mut channel.inbound {
                rename(n);
            }
            if let Some(n) = &mut channel.outbound {
                rename(n);
            }
            for request in &mut channel.requests {
                rename(&mut request.reply);
            }
        }
        (model, warnings)
    }
}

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
    builder.mark_tags();
    Ok(Model {
        types: builder.types,
        channels,
        warnings,
    })
}

struct Builder<'a> {
    ir: &'a Ir,
    options: ModelOptions,
    types: Vec<TypeDef>,
    /// Folded names in use.
    used: HashSet<String>,
    /// Component schema name → type name.
    components: BTreeMap<String, String>,
}

impl Builder<'_> {
    /// A new unique type name from a hint.
    fn unique(&mut self, hint: &str) -> String {
        let mut base = hint.to_upper_camel_case();
        if base.is_empty() || !base.starts_with(|c: char| c.is_ascii_alphabetic()) {
            base = format!("Type{base}");
        }
        let mut name = base.clone();
        let mut n = 2;
        while !self.used.insert(fold(&name)) {
            name = format!("{base}{n}");
            n += 1;
        }
        name
    }

    fn define(&mut self, name: String, schema: &Schema) -> Result<(), Error> {
        // Keep the place, so the order of the types follows the document.
        let index = self.types.len();
        self.types.push(TypeDef {
            name: name.clone(),
            doc: schema.description.clone(),
            body: TypeBody::Alias {
                target: TypeRef::Any,
            },
            rust_type: schema.rust_type.clone(),
        });
        let body = self.body(&name, schema)?;
        self.types[index].body = body;
        Ok(())
    }

    fn body(&mut self, name: &str, schema: &Schema) -> Result<TypeBody, Error> {
        Ok(match &schema.kind {
            SchemaKind::Object { .. } | SchemaKind::AllOf { .. } if !is_map(schema) => {
                self.struct_or_union(name, schema)?
            }
            SchemaKind::String if schema.enum_values.len() > 1 && !schema.nullable => {
                TypeBody::StringEnum {
                    values: string_values(&schema.enum_values, name)?,
                }
            }
            SchemaKind::TaggedUnion {
                tag,
                variants,
                unknown_name,
            } if !schema.nullable => {
                let mut out = Vec::new();
                let mut names = HashSet::new();
                for (i, v) in variants.iter().enumerate() {
                    // The struct of a variant takes its title, else its tag
                    // value: `ControlWelcome`, not `ControlVariant1` (GNA-T-0058).
                    let hint = match (&v.schema.title, &v.tag_value) {
                        (None, Value::String(s)) if !s.is_empty() => s.to_upper_camel_case(),
                        _ => variant_hint(&v.schema, i),
                    };
                    let ty = self.type_ref(&v.schema, &format!("{name}{hint}"))?;
                    out.push(Variant {
                        name: variant_name(&ty, &v.tag_value, i, &mut names),
                        tag_value: Some(v.tag_value.clone()),
                        ty: Some(ty),
                        binary: false,
                    });
                }
                TypeBody::Tagged {
                    tag: Some(tag.clone()),
                    variants: out,
                    unknown: unknown_name.clone(),
                    content: None,
                }
            }
            SchemaKind::OneOf { variants } | SchemaKind::AnyOf { variants } if !schema.nullable => {
                let mut out = Vec::new();
                let mut names = HashSet::new();
                for (i, v) in variants.iter().enumerate() {
                    let ty = match &v.const_value {
                        // A const member is a one-value enum, so that an
                        // untagged decode tells `"now"` from `"stored"`
                        // (GNA-T-0058). As a plain string, the first member
                        // took any string.
                        Some(Value::String(value)) if !schema.nullable => {
                            let enum_name = self.unique(&format!("{name}{}", variant_hint(v, i)));
                            self.types.push(TypeDef {
                                name: enum_name.clone(),
                                doc: v.description.clone(),
                                body: TypeBody::StringEnum {
                                    values: vec![value.clone()],
                                },
                                rust_type: None,
                            });
                            TypeRef::Named(enum_name)
                        }
                        _ => self.type_ref(v, &format!("{name}{}", variant_hint(v, i)))?,
                    };
                    // A member with a title is named from it (GNA-T-0058).
                    let variant = match v.title.as_deref() {
                        Some(title) => {
                            let named = title.to_upper_camel_case();
                            if !names.insert(fold(&named)) {
                                return Err(Error(format!(
                                    "type `{name}`: two members have the title `{title}`; give each member its own title"
                                )));
                            }
                            named
                        }
                        None => variant_name(&ty, &Value::Null, i, &mut names),
                    };
                    out.push(Variant {
                        name: variant,
                        tag_value: None,
                        ty: Some(ty),
                        binary: false,
                    });
                }
                TypeBody::Untagged { variants: out }
            }
            _ => TypeBody::Alias {
                target: self.inline_ref(schema, name)?,
            },
        })
    }

    /// An object, or an `allOf` of objects, is a struct. An `allOf` with a
    /// tagged union part is that union.
    fn struct_or_union(&mut self, name: &str, schema: &Schema) -> Result<TypeBody, Error> {
        // An `allOf` with one union part is that union when the other parts
        // add no properties: `type: object` beside `oneOf`, or the base of a
        // `discriminator`.
        if let SchemaKind::AllOf { parts } = &schema.kind {
            let is_union = |p: &Schema| {
                matches!(
                    p.kind,
                    SchemaKind::TaggedUnion { .. }
                        | SchemaKind::OneOf { .. }
                        | SchemaKind::AnyOf { .. }
                )
            };
            let unions: Vec<&Schema> = parts.iter().filter(|p| is_union(p)).collect();
            if let [union] = unions.as_slice() {
                let tagged = matches!(union.kind, SchemaKind::TaggedUnion { .. });
                let mut props = Vec::new();
                let mut extra = AdditionalProperties::Any;
                for part in parts.iter().filter(|p| !is_union(p)) {
                    self.collect_properties(part, &mut props, &mut extra, 0)?;
                }
                if tagged || props.is_empty() {
                    let mut union = (*union).clone();
                    union.description = union.description.or(schema.description.clone());
                    return self.body(name, &union);
                }
                return Err(Error(format!(
                    "type `{name}`: an object with properties and a `oneOf` or `anyOf` with no discriminator is not supported"
                )));
            }
        }
        let mut props = Vec::new();
        let mut extra = AdditionalProperties::Any;
        self.collect_properties(schema, &mut props, &mut extra, 0)?;
        let mut fields = Vec::new();
        for (pname, required, pschema) in props {
            let ty = self.type_ref(&pschema, &format!("{name}{}", pname.to_upper_camel_case()))?;
            fields.push(Field {
                name: pname,
                ty,
                required,
                doc: pschema.description.clone(),
                const_value: const_of(&pschema),
                is_tag: false,
            });
        }
        let extra = match extra {
            AdditionalProperties::Schema(s) => Some(self.type_ref(&s, &format!("{name}Value"))?),
            _ => None,
        };
        Ok(TypeBody::Struct { fields, extra })
    }

    /// The properties of an object or an `allOf` of objects, in order. A
    /// property named twice keeps its first place and its last schema.
    fn collect_properties(
        &mut self,
        schema: &Schema,
        props: &mut Vec<(String, bool, Schema)>,
        extra: &mut AdditionalProperties,
        depth: usize,
    ) -> Result<(), Error> {
        if depth > 32 {
            return Err(Error("an `allOf` refers to itself".into()));
        }
        match &schema.kind {
            SchemaKind::Object {
                properties,
                additional_properties,
            } => {
                for p in properties {
                    match props.iter_mut().find(|(n, _, _)| *n == p.name) {
                        Some(existing) => {
                            existing.1 |= p.required;
                            existing.2 = p.schema.clone();
                        }
                        None => props.push((p.name.clone(), p.required, p.schema.clone())),
                    }
                }
                if !matches!(additional_properties, AdditionalProperties::Any) {
                    *extra = additional_properties.clone();
                }
            }
            SchemaKind::AllOf { parts } => {
                for part in parts {
                    self.collect_properties(part, props, extra, depth + 1)?;
                }
            }
            SchemaKind::Ref { name } => {
                let target = self.component(name)?.clone();
                self.collect_properties(&target, props, extra, depth + 1)?;
            }
            SchemaKind::Any => {}
            other => {
                return Err(Error(format!(
                    "an `allOf` part of kind `{}` cannot be merged into an object",
                    kind_name(other)
                )));
            }
        }
        Ok(())
    }

    /// The schema of a property of an object, through a component ref.
    fn property(&self, schema: &Schema, name: &str) -> Option<Schema> {
        match &schema.kind {
            SchemaKind::Ref { name: r } => {
                let target = self.component(r).ok()?.clone();
                self.property(&target, name)
            }
            SchemaKind::Object { properties, .. } => properties
                .iter()
                .find(|p| p.name == name)
                .map(|p| p.schema.clone()),
            _ => None,
        }
    }

    fn component(&self, name: &str) -> Result<&Schema, Error> {
        self.ir
            .schemas
            .iter()
            .find(|s| s.name == name)
            .map(|s| &s.schema)
            .ok_or_else(|| Error(format!("no schema `{name}`")))
    }

    /// The type of a schema in a field, an item or a variant. An object, a
    /// string enum or a union is hoisted to a named type.
    fn type_ref(&mut self, schema: &Schema, hint: &str) -> Result<TypeRef, Error> {
        let base = match &schema.kind {
            SchemaKind::Ref { name } => TypeRef::Named(
                self.components
                    .get(name)
                    .cloned()
                    .ok_or_else(|| Error(format!("no schema `{name}`")))?,
            ),
            SchemaKind::Object { .. } | SchemaKind::AllOf { .. } if !is_map(schema) => {
                self.hoist(schema, hint)?
            }
            SchemaKind::String if schema.enum_values.len() > 1 => self.hoist(schema, hint)?,
            SchemaKind::OneOf { .. }
            | SchemaKind::AnyOf { .. }
            | SchemaKind::TaggedUnion { .. } => self.hoist(schema, hint)?,
            _ => return self.inline_ref(schema, hint),
        };
        Ok(if schema.nullable {
            TypeRef::Nullable(Box::new(base))
        } else {
            base
        })
    }

    fn hoist(&mut self, schema: &Schema, hint: &str) -> Result<TypeRef, Error> {
        let name = self.unique(schema.title.as_deref().unwrap_or(hint));
        let mut inner = schema.clone();
        inner.nullable = false;
        self.define(name.clone(), &inner)?;
        Ok(TypeRef::Named(name))
    }

    /// A type that needs no name of its own.
    fn inline_ref(&mut self, schema: &Schema, hint: &str) -> Result<TypeRef, Error> {
        let base = match &schema.kind {
            SchemaKind::String => {
                match (schema.content_encoding.as_deref(), schema.format.as_deref()) {
                    (Some("base64"), _) => TypeRef::Bytes { base64: true },
                    (_, Some("uuid")) if self.options.typed_formats => TypeRef::Uuid,
                    (_, Some("date-time")) if self.options.typed_formats => TypeRef::DateTime,
                    _ => TypeRef::String,
                }
            }
            SchemaKind::Integer => TypeRef::Integer {
                bits32: matches!(schema.format.as_deref(), Some("int32" | "uint32")),
                unsigned: schema.minimum.is_some_and(|m| m >= 0.0)
                    || schema
                        .format
                        .as_deref()
                        .is_some_and(|f| f.starts_with("uint")),
            },
            SchemaKind::Array { items: Some(items) } if is_byte(items) => {
                TypeRef::Bytes { base64: false }
            }
            SchemaKind::Number => TypeRef::Number,
            SchemaKind::Boolean => TypeRef::Boolean,
            SchemaKind::Null => TypeRef::Null,
            SchemaKind::Any => TypeRef::Any,
            SchemaKind::Array { items } => TypeRef::List(Box::new(match items {
                Some(items) => self.type_ref(items, &format!("{hint}Item"))?,
                None => TypeRef::Any,
            })),
            SchemaKind::Object {
                additional_properties,
                ..
            } => TypeRef::Map(Box::new(match additional_properties {
                AdditionalProperties::Schema(s) => self.type_ref(s, &format!("{hint}Value"))?,
                _ => TypeRef::Any,
            })),
            _ => return self.type_ref(schema, hint),
        };
        Ok(if schema.nullable && base != TypeRef::Null {
            TypeRef::Nullable(Box::new(base))
        } else {
            base
        })
    }

    fn channels(&mut self, warnings: &mut Vec<String>) -> Result<Vec<ChannelModel>, Error> {
        let mut out = Vec::new();
        // One type per message, for both directions of its channel.
        let mut payloads: BTreeMap<(String, String), Option<TypeRef>> = BTreeMap::new();
        for channel in &self.ir.channels {
            let type_name = channel.name.to_upper_camel_case();
            let mut unions = [None, None];
            for (slot, (direction, union)) in [
                ("Inbound", &channel.inbound),
                ("Outbound", &channel.outbound),
            ]
            .into_iter()
            .enumerate()
            {
                let Some(union) = union else { continue };
                let name = self.unique(&format!("{type_name}{direction}"));
                let index = self.types.len();
                self.types.push(TypeDef {
                    name: name.clone(),
                    doc: Some(format!(
                        "The messages that the client {} on channel `{}`.",
                        if slot == 0 { "receives" } else { "sends" },
                        channel.name
                    )),
                    body: TypeBody::Alias {
                        target: TypeRef::Any,
                    },
                    rust_type: None,
                });
                let mut variants = Vec::new();
                let mut names = HashSet::new();
                for member in &union.members {
                    let message = channel
                        .messages
                        .iter()
                        .find(|m| m.key == member.message)
                        .ok_or_else(|| Error(format!("no message `{}`", member.message)))?;
                    let hint = message.name.as_deref().unwrap_or(&message.key);
                    let key = (channel.name.clone(), message.key.clone());
                    let ty = match (&union.content, payloads.get(&key)) {
                        // Adjacent tagging: the variant holds the content.
                        (Some(content), _) => {
                            let body = message
                                .payload
                                .as_ref()
                                .and_then(|p| self.property(p, content))
                                .ok_or_else(|| {
                                    Error(format!("message `{}` has no `{content}`", message.key))
                                })?;
                            Some(self.type_ref(&body, &format!("{hint}Body"))?)
                        }
                        (None, Some(ty)) => ty.clone(),
                        (None, None) => {
                            let ty = match &message.payload {
                                Some(p) => Some(self.type_ref(p, hint)?),
                                None => None,
                            };
                            payloads.insert(key, ty.clone());
                            ty
                        }
                    };
                    let mut vname = member.message.to_upper_camel_case();
                    if vname.is_empty() || !vname.starts_with(|c: char| c.is_ascii_alphabetic()) {
                        vname = format!("Message{vname}");
                    }
                    let mut candidate = vname.clone();
                    let mut n = 2;
                    while !names.insert(fold(&candidate))
                        || fold(&candidate) == fold(&union.unknown_name)
                    {
                        candidate = format!("{vname}{n}");
                        n += 1;
                    }
                    variants.push(Variant {
                        name: candidate,
                        tag_value: member.tag_value.clone(),
                        ty,
                        binary: message.frame == gna_ir::Frame::Binary,
                    });
                }
                self.types[index].body = TypeBody::Tagged {
                    tag: union.tag.clone(),
                    variants,
                    unknown: union.unknown_name.clone(),
                    content: union.content.clone(),
                };
                unions[slot] = Some(name);
            }
            let [inbound, outbound] = unions;
            let requests =
                self.requests(channel, inbound.as_deref(), outbound.as_deref(), warnings);
            let client_name = (inbound.is_some() || outbound.is_some())
                .then(|| self.unique(&format!("{type_name}Client")));
            out.push(ChannelModel {
                name: channel.name.clone(),
                type_name,
                address: channel.address.clone(),
                parameters: channel.parameters.iter().map(|p| p.name.clone()).collect(),
                inbound,
                outbound,
                client_name,
                stop_close_codes: channel.stop_close_codes.clone(),
                end_close_codes: channel.end_close_codes.clone(),
                max_message_bytes: channel.max_message_bytes,
                requests,
            });
        }
        Ok(out)
    }

    /// The request/reply pairs of a channel (GNA-T-0081): each message that
    /// the client sends in an operation with a reply on the same channel,
    /// with a correlation ID in the payload of the request and the reply.
    /// Each other reply gets a warning and no request.
    fn requests(
        &mut self,
        channel: &gna_ir::Channel,
        inbound: Option<&str>,
        outbound: Option<&str>,
        warnings: &mut Vec<String>,
    ) -> Vec<RequestModel> {
        let mut out = Vec::new();
        let client_sends = |op: &gna_ir::Operation| {
            matches!(
                (self.ir.document_describes, op.action),
                (gna_ir::Side::Server, gna_ir::Action::Receive)
                    | (gna_ir::Side::Client, gna_ir::Action::Send)
            )
        };
        let operations: Vec<&gna_ir::Operation> = self
            .ir
            .operations
            .iter()
            .filter(|op| op.channel == channel.name && op.reply.is_some() && client_sends(op))
            .collect();
        for op in operations {
            let reply = op.reply.as_ref().expect("filtered");
            let skip = |why: String| format!("operation `{}`: no request method: {why}", op.name);
            if reply.channel != channel.name {
                warnings.push(skip(format!(
                    "the reply is on channel `{}`; gna matches replies on the request's channel only",
                    reply.channel
                )));
                continue;
            }
            if reply.address.is_some() {
                warnings.push(skip(
                    "a `reply.address` is not supported over WebSocket".to_owned(),
                ));
                continue;
            }
            let pointer = |key: &str| {
                channel
                    .messages
                    .iter()
                    .find(|m| m.key == key)
                    .and_then(|m| m.correlation_id.as_ref())
                    .and_then(|c| c.location.strip_prefix("$message.payload#"))
                    .map(str::to_owned)
            };
            let reply_pointer = reply.messages.iter().find_map(|k| pointer(k));
            if reply_pointer.is_none() && !reply.fifo {
                warnings.push(skip(
                    "the reply messages have no `correlationId` in the payload (`x-gna-reply-order: fifo` matches replies in order)".to_owned(),
                ));
                continue;
            }
            let (Some(inbound), Some(outbound)) = (inbound, outbound) else {
                continue;
            };
            for key in &op.messages {
                let request_pointer = match (reply.fifo, pointer(key)) {
                    (true, _) => String::new(),
                    (false, Some(p)) => p,
                    (false, None) => {
                        warnings.push(skip(format!(
                            "message `{key}` has no `correlationId` in the payload"
                        )));
                        continue;
                    }
                };
                if out.iter().any(|r: &RequestModel| &r.message == key) {
                    continue;
                }
                let (Some(variant), Some(reply_type)) = (
                    self.union_variant(channel, outbound, key, false),
                    self.reply_union(channel, inbound, key, &reply.messages),
                ) else {
                    continue;
                };
                let (string_id, id_required) = if reply.fifo {
                    (false, false)
                } else {
                    channel
                        .messages
                        .iter()
                        .find(|m| &m.key == key)
                        .and_then(|m| m.payload.as_ref())
                        .map(|p| self.id_field(p, &request_pointer))
                        .unwrap_or((true, false))
                };
                let (reply_tag, reply_tag_values) = match self
                    .types
                    .iter()
                    .find(|t| t.name == reply_type)
                    .map(|t| &t.body)
                {
                    Some(TypeBody::Tagged { tag, variants, .. }) => (
                        tag.clone(),
                        variants
                            .iter()
                            .filter_map(|v| v.tag_value.clone())
                            .collect(),
                    ),
                    _ => (None, Vec::new()),
                };
                out.push(RequestModel {
                    message: key.clone(),
                    variant,
                    reply: reply_type,
                    request_pointer,
                    reply_pointer: if reply.fifo {
                        String::new()
                    } else {
                        reply_pointer.clone().unwrap_or_default()
                    },
                    string_id,
                    id_required,
                    fifo: reply.fifo,
                    reply_tag,
                    reply_tag_values,
                });
            }
        }
        out
    }

    /// The variant name of message `key` in a union type of the channel.
    fn union_variant(
        &self,
        channel: &gna_ir::Channel,
        union_type: &str,
        key: &str,
        inbound: bool,
    ) -> Option<String> {
        let union = if inbound {
            channel.inbound.as_ref()
        } else {
            channel.outbound.as_ref()
        }?;
        let index = union.members.iter().position(|m| m.message == key)?;
        match &self.types.iter().find(|t| t.name == union_type)?.body {
            TypeBody::Tagged { variants, .. } => variants.get(index).map(|v| v.name.clone()),
            _ => None,
        }
    }

    /// A union type of the reply messages, from the variants of the
    /// channel's inbound union.
    fn reply_union(
        &mut self,
        channel: &gna_ir::Channel,
        inbound_type: &str,
        request: &str,
        replies: &[String],
    ) -> Option<String> {
        let union = channel.inbound.as_ref()?;
        let TypeBody::Tagged {
            tag,
            variants,
            unknown,
            content,
        } = &self.types.iter().find(|t| t.name == inbound_type)?.body
        else {
            return None;
        };
        let picked: Vec<Variant> = union
            .members
            .iter()
            .zip(variants)
            .filter(|(m, _)| replies.contains(&m.message))
            .map(|(_, v)| v.clone())
            .collect();
        if picked.is_empty() {
            return None;
        }
        let (tag, unknown, content) = (tag.clone(), unknown.clone(), content.clone());
        let name = self.unique(&format!("{}Reply", request.to_upper_camel_case()));
        self.types.push(TypeDef {
            name: name.clone(),
            doc: Some(format!(
                "The replies to `{request}` on channel `{}`.",
                channel.name
            )),
            body: TypeBody::Tagged {
                tag,
                variants: picked,
                unknown,
                content,
            },
            rust_type: None,
        });
        Some(name)
    }

    /// Whether the ID field at `pointer` in a request payload is a string
    /// (else an integer), and whether the payload requires it.
    fn id_field(&self, payload: &Schema, pointer: &str) -> (bool, bool) {
        let tokens: Vec<&str> = pointer.split('/').skip(1).collect();
        let mut schema = payload.clone();
        let mut required = false;
        for token in tokens {
            let Some((next, req)) = self.field(&schema, token) else {
                return (true, false);
            };
            schema = next;
            required = req;
        }
        let integer = matches!(self.resolved(&schema).kind, SchemaKind::Integer);
        (!integer, required)
    }

    /// A property of an object schema (through refs and `allOf`), and
    /// whether it is required.
    fn field(&self, schema: &Schema, name: &str) -> Option<(Schema, bool)> {
        match &schema.kind {
            SchemaKind::Ref { name: r } => {
                let target = self.component(r).ok()?.clone();
                self.field(&target, name)
            }
            SchemaKind::Object { properties, .. } => properties
                .iter()
                .find(|p| p.name == name)
                .map(|p| (p.schema.clone(), p.required)),
            SchemaKind::AllOf { parts } => parts.iter().find_map(|p| self.field(p, name)),
            _ => None,
        }
    }

    fn resolved(&self, schema: &Schema) -> Schema {
        let mut current = schema.clone();
        for _ in 0..16 {
            match &current.kind {
                SchemaKind::Ref { name } => match self.component(name) {
                    Ok(target) => current = target.clone(),
                    Err(_) => break,
                },
                _ => break,
            }
        }
        current
    }

    /// Mark each struct field that is the tag of a union the struct is in.
    fn mark_tags(&mut self) {
        let mut marks = Vec::new();
        for def in &self.types {
            if let TypeBody::Tagged {
                tag: Some(tag),
                variants,
                ..
            } = &def.body
            {
                for v in variants {
                    if let Some(TypeRef::Named(n)) = &v.ty {
                        marks.push((n.clone(), tag.clone()));
                    }
                }
            }
        }
        for (struct_name, tag) in marks {
            if let Some(def) = self.types.iter_mut().find(|d| d.name == struct_name)
                && let TypeBody::Struct { fields, .. } = &mut def.body
            {
                for f in fields.iter_mut().filter(|f| f.name == tag) {
                    f.is_tag = true;
                }
            }
        }
    }
}

/// An integer from 0 to 255: a byte.
fn is_byte(schema: &Schema) -> bool {
    matches!(schema.kind, SchemaKind::Integer)
        && schema.minimum.is_some_and(|m| m >= 0.0)
        && schema.maximum.is_some_and(|m| m <= 255.0)
        && !schema.nullable
}

fn is_map(schema: &Schema) -> bool {
    matches!(&schema.kind, SchemaKind::Object { properties, .. } if properties.is_empty())
}

fn const_of(schema: &Schema) -> Option<Value> {
    schema
        .const_value
        .clone()
        .or_else(|| match schema.enum_values.as_slice() {
            [one] => Some(one.clone()),
            _ => None,
        })
}

fn string_values(values: &[Value], name: &str) -> Result<Vec<String>, Error> {
    values
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| Error(format!("type `{name}`: enum value {v} is not a string")))
        })
        .collect()
}

fn variant_hint(schema: &Schema, index: usize) -> String {
    schema
        .title
        .as_deref()
        .map(|t| t.to_upper_camel_case())
        .unwrap_or_else(|| format!("Variant{}", index + 1))
}

/// A variant name: the named type, the tag value, or the primitive.
fn variant_name(ty: &TypeRef, tag: &Value, index: usize, used: &mut HashSet<String>) -> String {
    let base = match (tag, ty) {
        (Value::String(s), _) if !s.is_empty() => s.to_upper_camel_case(),
        (_, TypeRef::Named(n)) => n.clone(),
        (_, TypeRef::String) => "String".into(),
        (_, TypeRef::Integer { .. }) => "Integer".into(),
        (_, TypeRef::Number) => "Number".into(),
        (_, TypeRef::Boolean) => "Boolean".into(),
        (_, TypeRef::List(_)) => "List".into(),
        (_, TypeRef::Map(_)) => "Map".into(),
        _ => format!("Variant{}", index + 1),
    };
    let base = if base.starts_with(|c: char| c.is_ascii_alphabetic()) {
        base
    } else {
        format!("Variant{base}")
    };
    let mut name = base.clone();
    let mut n = 2;
    while !used.insert(fold(&name)) {
        name = format!("{base}{n}");
        n += 1;
    }
    name
}

fn kind_name(kind: &SchemaKind) -> &'static str {
    match kind {
        SchemaKind::Ref { .. } => "ref",
        SchemaKind::Object { .. } => "object",
        SchemaKind::Array { .. } => "array",
        SchemaKind::String => "string",
        SchemaKind::Integer => "integer",
        SchemaKind::Number => "number",
        SchemaKind::Boolean => "boolean",
        SchemaKind::Null => "null",
        SchemaKind::OneOf { .. } => "oneOf",
        SchemaKind::AnyOf { .. } => "anyOf",
        SchemaKind::TaggedUnion { .. } => "tagged union",
        SchemaKind::AllOf { .. } => "allOf",
        SchemaKind::Any => "any",
    }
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
            TypeBody::StringEnum { .. } => false,
        })
    }
}
