//! Unions with a tag (GNA-T-0006): the messages of each direction of a
//! channel, and payload schemas with a `discriminator`.
//!
//! A tag value comes from a `const` or a one-value `enum` of the tag
//! property in each member: the AsyncAPI `discriminator` is a property name
//! with no mapping. A member with no tag, or two members with one tag value,
//! is an error: Gná does not emit a loose union (GNA-D-0001).
//!
//! The tag property of a channel is its `x-gna-tag` extension when set.
//! Otherwise it is the one property that every member has with a tag value.
//!
//! The direction of each message is from the client's point of view
//! (GNA-A-0002).

use std::collections::BTreeMap;

use serde_json::Value;

use crate::normalize::{Error, child};
use crate::{
    Action, AdditionalProperties, Ir, NamedSchema, Schema, SchemaKind, Side, TaggedVariant, Union,
    UnionMember,
};

/// The channel extension that names the tag property.
const TAG_EXTENSION: &str = "x-gna-tag";
/// Refs deeper than this are a loop.
const MAX_DEPTH: usize = 32;

/// Give each channel its inbound and outbound unions.
pub(crate) fn channel_unions(ir: &mut Ir, root: &Value) -> Result<(), Error> {
    for index in 0..ir.channels.len() {
        let name = ir.channels[index].name.clone();
        let pointer = child("/channels", &name);
        let explicit = root
            .pointer(&format!("{pointer}/{TAG_EXTENSION}"))
            .and_then(Value::as_str)
            .map(str::to_owned);

        let mut inbound = Vec::<String>::new();
        let mut outbound = Vec::<String>::new();
        for operation in ir.operations.iter().filter(|o| o.channel == name) {
            let client_receives = matches!(
                (ir.document_describes, operation.action),
                (Side::Server, Action::Send) | (Side::Client, Action::Receive)
            );
            let keys = if client_receives {
                &mut inbound
            } else {
                &mut outbound
            };
            for key in &operation.messages {
                if !keys.contains(key) {
                    keys.push(key.clone());
                }
            }
        }
        // The reply to an operation goes the other way (GNA-T-0080): the
        // client receives the reply to what it sends, and sends the reply
        // to what it receives.
        for operation in ir.operations.iter() {
            let Some(reply) = operation.reply.as_ref().filter(|r| r.channel == name) else {
                continue;
            };
            let client_receives = matches!(
                (ir.document_describes, operation.action),
                (Side::Server, Action::Send) | (Side::Client, Action::Receive)
            );
            let keys = if client_receives {
                &mut outbound
            } else {
                &mut inbound
            };
            for key in &reply.messages {
                if !keys.contains(key) {
                    keys.push(key.clone());
                }
            }
        }

        let channel = &ir.channels[index];
        let build = |direction: &str, keys: &[String]| {
            ChannelUnion {
                channel: &name,
                pointer: &pointer,
                direction,
                explicit: explicit.as_deref(),
                components: &ir.schemas,
            }
            .build(keys, channel)
        };
        let inbound = build("inbound", &inbound)?;
        let outbound = build("outbound", &outbound)?;
        ir.channels[index].inbound = inbound;
        ir.channels[index].outbound = outbound;
    }
    Ok(())
}

struct ChannelUnion<'a> {
    channel: &'a str,
    pointer: &'a str,
    direction: &'a str,
    explicit: Option<&'a str>,
    components: &'a [NamedSchema],
}

impl ChannelUnion<'_> {
    fn error(&self, message: String) -> Error {
        Error::new(
            self.pointer,
            format!("channel `{}`, {}: {message}", self.channel, self.direction),
        )
    }

    fn build(&self, keys: &[String], channel: &crate::Channel) -> Result<Option<Union>, Error> {
        if keys.is_empty() {
            return Ok(None);
        }
        let tags: Vec<(String, BTreeMap<String, Value>)> = keys
            .iter()
            .map(|key| {
                let payload = channel
                    .messages
                    .iter()
                    .find(|m| &m.key == key)
                    .and_then(|m| m.payload.as_ref());
                let tags = payload
                    .map(|p| tag_properties(p, self.components, 0))
                    .unwrap_or_default();
                (key.clone(), tags)
            })
            .collect();
        let unknown_name = unknown_name(keys.iter().map(String::as_str));

        let tag = match self.explicit {
            Some(tag) if keys.len() > 1 || tags[0].1.contains_key(tag) => tag.to_owned(),
            // One message: its tag is its one property with a tag value, when
            // it has exactly one; then the tag is checked like any other.
            _ if keys.len() == 1 && tags[0].1.len() == 1 => {
                tags[0].1.keys().next().expect("one tag").clone()
            }
            _ if keys.len() == 1 => {
                return Ok(Some(Union {
                    tag: None,
                    members: vec![UnionMember {
                        message: keys[0].clone(),
                        tag_value: None,
                    }],
                    unknown_name,
                    content: None,
                }));
            }
            _ => self.find_tag(&tags)?,
        };

        let mut members = Vec::new();
        let mut seen = BTreeMap::<String, String>::new();
        for (key, member_tags) in &tags {
            let value = member_tags.get(&tag).ok_or_else(|| {
                self.error(format!(
                    "message `{key}` has no tag `{tag}` (a property with `const` or a one-value `enum`)"
                ))
            })?;
            if let Some(other) = seen.insert(value.to_string(), key.clone()) {
                return Err(self.error(format!(
                    "messages `{other}` and `{key}` have the same tag value {value} of `{tag}`"
                )));
            }
            members.push(UnionMember {
                message: key.clone(),
                tag_value: Some(value.clone()),
            });
        }
        let content = self.content_property(&tag, keys, channel);
        Ok(Some(Union {
            tag: Some(tag),
            members,
            unknown_name,
            content,
        }))
    }

    /// Adjacent tagging: the one property, beside the tag, that every member
    /// payload has and no other.
    fn content_property(
        &self,
        tag: &str,
        keys: &[String],
        channel: &crate::Channel,
    ) -> Option<String> {
        let mut content: Option<String> = None;
        for key in keys {
            let payload = channel
                .messages
                .iter()
                .find(|m| &m.key == key)?
                .payload
                .as_ref()?;
            let names = object_property_names(payload, self.components, 0)?;
            let [a, b] = names.as_slice() else {
                return None;
            };
            let other = match (a == tag, b == tag) {
                (true, false) => b,
                (false, true) => a,
                _ => return None,
            };
            match &content {
                None => content = Some(other.clone()),
                Some(c) if c == other => {}
                Some(_) => return None,
            }
        }
        content
    }

    /// The one property that every member has with a tag value.
    fn find_tag(&self, tags: &[(String, BTreeMap<String, Value>)]) -> Result<String, Error> {
        let mut common: Vec<&String> = tags[0].1.keys().collect();
        common.retain(|p| tags.iter().all(|(_, t)| t.contains_key(*p)));
        match common.as_slice() {
            [one] => return Ok((*one).clone()),
            [] => {}
            many => {
                let names: Vec<String> = many.iter().map(|p| format!("`{p}`")).collect();
                return Err(self.error(format!(
                    "the messages share more than one possible tag ({}); set `{TAG_EXTENSION}` on the channel",
                    names.join(", ")
                )));
            }
        }
        // No common property: name the messages that lack the most used one.
        let mut counts = BTreeMap::<&String, usize>::new();
        for (_, t) in tags {
            for p in t.keys() {
                *counts.entry(p).or_default() += 1;
            }
        }
        match counts.iter().max_by_key(|(_, n)| **n) {
            Some((property, _)) => {
                let missing: Vec<String> = tags
                    .iter()
                    .filter(|(_, t)| !t.contains_key(*property))
                    .map(|(k, _)| format!("`{k}`"))
                    .collect();
                Err(self.error(format!(
                    "message {} has no tag `{property}` (a property with `const` or a one-value `enum`)",
                    missing.join(", ")
                )))
            }
            None => {
                let all: Vec<String> = tags.iter().map(|(k, _)| format!("`{k}`")).collect();
                Err(self.error(format!(
                    "messages {} have no tag: each needs one property with `const` or a one-value `enum`, the same in each",
                    all.join(", ")
                )))
            }
        }
    }
}

/// Turn each `oneOf` or `anyOf` with a `discriminator` into a tagged union.
pub(crate) fn tag_schema_unions(ir: &mut Ir) -> Result<(), Error> {
    let components = ir.schemas.clone();
    for named in &mut ir.schemas {
        let pointer = child("/components/schemas", &named.name);
        visit(&mut named.schema, &pointer, &components)?;
    }
    for channel in &mut ir.channels {
        let at = child("/channels", &channel.name);
        for message in &mut channel.messages {
            let at = child(&format!("{at}/messages"), &message.key);
            if let Some(payload) = &mut message.payload {
                visit(payload, &format!("{at}/payload"), &components)?;
            }
            if let Some(headers) = &mut message.headers {
                visit(headers, &format!("{at}/headers"), &components)?;
            }
        }
    }
    Ok(())
}

/// Tag the unions in a schema, innermost first.
fn visit(schema: &mut Schema, pointer: &str, components: &[NamedSchema]) -> Result<(), Error> {
    visit_children(schema, pointer, components)?;
    match schema.discriminator.clone() {
        Some(tag) => tag_union(schema, tag, pointer, components),
        None => Ok(()),
    }
}

fn visit_children(
    schema: &mut Schema,
    pointer: &str,
    components: &[NamedSchema],
) -> Result<(), Error> {
    match &mut schema.kind {
        SchemaKind::Object {
            properties,
            additional_properties,
        } => {
            for p in properties {
                visit(
                    &mut p.schema,
                    &child(&format!("{pointer}/properties"), &p.name),
                    components,
                )?;
            }
            if let AdditionalProperties::Schema(s) = additional_properties {
                visit(s, &format!("{pointer}/additionalProperties"), components)?;
            }
        }
        SchemaKind::Array { items: Some(items) } => {
            visit(items, &format!("{pointer}/items"), components)?
        }
        SchemaKind::OneOf { variants } | SchemaKind::AnyOf { variants } => {
            for (i, v) in variants.iter_mut().enumerate() {
                visit(v, &format!("{pointer}/{i}"), components)?;
            }
        }
        SchemaKind::AllOf { parts } => {
            for (i, p) in parts.iter_mut().enumerate() {
                visit(p, &format!("{pointer}/allOf/{i}"), components)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Make the union of a schema with a `discriminator` a tagged union.
fn tag_union(
    schema: &mut Schema,
    tag: String,
    pointer: &str,
    components: &[NamedSchema],
) -> Result<(), Error> {
    // The union is the schema, or the one `oneOf`/`anyOf` part of an `allOf`:
    // a schema with both `properties` and `oneOf` is read as an `allOf`.
    let target: &mut Schema = match &mut schema.kind {
        SchemaKind::OneOf { .. } | SchemaKind::AnyOf { .. } => schema,
        SchemaKind::AllOf { parts } => {
            let mut unions = parts
                .iter_mut()
                .filter(|p| matches!(p.kind, SchemaKind::OneOf { .. } | SchemaKind::AnyOf { .. }));
            match (unions.next(), unions.next()) {
                (Some(part), None) => part,
                _ => return Ok(()),
            }
        }
        _ => return Ok(()),
    };
    let variants = match &mut target.kind {
        SchemaKind::OneOf { variants } | SchemaKind::AnyOf { variants } => std::mem::take(variants),
        _ => unreachable!("matched above"),
    };
    let tagged = tagged_variants(variants, &tag, pointer, components)?;
    let names: Vec<String> = tagged
        .iter()
        .filter_map(|v| match &v.schema.kind {
            SchemaKind::Ref { name } => Some(name.clone()),
            _ => v.schema.title.clone(),
        })
        .collect();
    target.kind = SchemaKind::TaggedUnion {
        tag,
        variants: tagged,
        unknown_name: unknown_name(names.iter().map(String::as_str)),
    };
    Ok(())
}

/// Each variant with its tag value. A variant with no tag value, or two
/// with the same value, is an error.
fn tagged_variants(
    variants: Vec<Schema>,
    tag: &str,
    pointer: &str,
    components: &[NamedSchema],
) -> Result<Vec<TaggedVariant>, Error> {
    let mut tagged = Vec::new();
    let mut seen = BTreeMap::<String, String>::new();
    for (i, variant) in variants.into_iter().enumerate() {
        let label = variant_label(&variant, i);
        let value = tag_properties(&variant, components, 0)
            .remove(tag)
            .ok_or_else(|| {
                Error::new(
                    pointer,
                    format!("variant {label} has no tag `{tag}` (a property with `const` or a one-value `enum`)"),
                )
            })?;
        if let Some(other) = seen.insert(value.to_string(), label.clone()) {
            return Err(Error::new(
                pointer,
                format!("variants {other} and {label} have the same tag value {value} of `{tag}`"),
            ));
        }
        tagged.push(TaggedVariant {
            tag_value: value,
            schema: variant,
        });
    }
    Ok(tagged)
}

fn variant_label(schema: &Schema, index: usize) -> String {
    match &schema.kind {
        SchemaKind::Ref { name } => format!("`{name}`"),
        _ => format!("{index}"),
    }
}

/// The property names of an object schema, through a component ref. `None`
/// for any other kind.
fn object_property_names(
    schema: &Schema,
    components: &[NamedSchema],
    depth: usize,
) -> Option<Vec<String>> {
    if depth > MAX_DEPTH {
        return None;
    }
    match &schema.kind {
        SchemaKind::Ref { name } => {
            let target = components.iter().find(|c| &c.name == name)?;
            object_property_names(&target.schema, components, depth + 1)
        }
        SchemaKind::Object { properties, .. } => {
            Some(properties.iter().map(|p| p.name.clone()).collect())
        }
        _ => None,
    }
}

/// The properties of a schema that have a tag value: `const`, or an `enum`
/// with one value. Follows component refs and `allOf`.
fn tag_properties(
    schema: &Schema,
    components: &[NamedSchema],
    depth: usize,
) -> BTreeMap<String, Value> {
    let mut found = BTreeMap::new();
    if depth > MAX_DEPTH {
        return found;
    }
    match &schema.kind {
        SchemaKind::Ref { name } => {
            if let Some(target) = components.iter().find(|c| &c.name == name) {
                found = tag_properties(&target.schema, components, depth + 1);
            }
        }
        SchemaKind::Object { properties, .. } => {
            for p in properties {
                if let Some(value) = tag_value(&p.schema, components, depth + 1) {
                    found.insert(p.name.clone(), value);
                }
            }
        }
        SchemaKind::AllOf { parts } => {
            for part in parts {
                found.extend(tag_properties(part, components, depth + 1));
            }
        }
        // A `oneOf` or `anyOf` whose variants all have the same tag value
        // has that tag, such as the Kraken `subscriptionStatus` reply: an
        // error and a success that share `event: subscriptionStatus`
        // (GNA-T-0080).
        SchemaKind::OneOf { variants } | SchemaKind::AnyOf { variants } => {
            let mut each = variants
                .iter()
                .map(|v| tag_properties(v, components, depth + 1));
            if let Some(first) = each.next() {
                found = first;
                for other in each {
                    found.retain(|name, value| other.get(name) == Some(value));
                }
            }
        }
        _ => {}
    }
    found
}

fn tag_value(schema: &Schema, components: &[NamedSchema], depth: usize) -> Option<Value> {
    if let Some(value) = &schema.const_value {
        return Some(value.clone());
    }
    if let [one] = schema.enum_values.as_slice() {
        return Some(one.clone());
    }
    match &schema.kind {
        SchemaKind::Ref { name } if depth <= MAX_DEPTH => components
            .iter()
            .find(|c| &c.name == name)
            .and_then(|c| tag_value(&c.schema, components, depth + 1)),
        _ => None,
    }
}

/// A name for the unknown case that differs from each member name, in any
/// casing.
fn unknown_name<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let folded: Vec<String> = names.map(fold).collect();
    ["Unknown", "UnknownMessage", "UnknownVariant"]
        .into_iter()
        .map(str::to_owned)
        .chain((2..).map(|n| format!("Unknown{n}")))
        .find(|candidate| !folded.contains(&fold(candidate)))
        .expect("a free name")
}

/// Lower case with no `_`, `-`, `.` or space, so `unknown_message` and
/// `UnknownMessage` are one name.
fn fold(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_unknown_name_differs_from_each_member() {
        assert_eq!(unknown_name(["chat", "ping"].into_iter()), "Unknown");
        assert_eq!(
            unknown_name(["unknown", "ping"].into_iter()),
            "UnknownMessage"
        );
        assert_eq!(
            unknown_name(["Unknown", "unknown_message", "unknown-variant"].into_iter()),
            "Unknown2"
        );
    }
}
