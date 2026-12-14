//! The channel unions of the model.

use heck::ToUpperCamelCase;
use std::collections::{BTreeMap, HashSet};

use super::builder::*;
use super::*;

/// The type of a message, by channel and message key: one type per message,
/// for both directions of its channel.
type Payloads = BTreeMap<(String, String), Option<TypeRef>>;

impl Builder<'_> {
    pub(super) fn channels(
        &mut self,
        warnings: &mut Vec<String>,
    ) -> Result<Vec<ChannelModel>, Error> {
        let mut out = Vec::new();
        let mut payloads = Payloads::new();
        for channel in &self.ir.channels {
            let type_name = channel.name.to_upper_camel_case();
            let inbound = self.channel_union(channel, &type_name, true, &mut payloads)?;
            let outbound = self.channel_union(channel, &type_name, false, &mut payloads)?;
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

    /// The union type of one direction of a channel: its name, when the
    /// channel has messages in that direction.
    fn channel_union(
        &mut self,
        channel: &gna_ir::Channel,
        type_name: &str,
        inbound: bool,
        payloads: &mut Payloads,
    ) -> Result<Option<String>, Error> {
        let (direction, verb, union) = if inbound {
            ("Inbound", "receives", &channel.inbound)
        } else {
            ("Outbound", "sends", &channel.outbound)
        };
        let Some(union) = union else {
            return Ok(None);
        };
        // The union's name is taken before the names of its members.
        let name = self.unique(&format!("{type_name}{direction}"));
        let index = self.types.len();
        self.types.push(TypeDef {
            name: name.clone(),
            doc: Some(format!(
                "The messages that the client {verb} on channel `{}`.",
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
            variants.push(Variant {
                ty: self.member_type(channel, union, message, payloads)?,
                name: member_name(&member.message, &union.unknown_name, &mut names),
                tag_value: member.tag_value.clone(),
                binary: message.frame == gna_ir::Frame::Binary,
            });
        }
        self.types[index].body = TypeBody::Tagged {
            tag: union.tag.clone(),
            variants,
            unknown: union.unknown_name.clone(),
            content: union.content.clone(),
        };
        Ok(Some(name))
    }

    /// The type that a union member holds: the payload of its message, or
    /// with adjacent tagging the content of the payload. `None` for a
    /// message with no payload.
    fn member_type(
        &mut self,
        channel: &gna_ir::Channel,
        union: &gna_ir::Union,
        message: &gna_ir::Message,
        payloads: &mut Payloads,
    ) -> Result<Option<TypeRef>, Error> {
        let hint = message.name.as_deref().unwrap_or(&message.key);
        let key = (channel.name.clone(), message.key.clone());
        match (&union.content, payloads.get(&key)) {
            // Adjacent tagging: the variant holds the content.
            (Some(content), _) => {
                let body = message
                    .payload
                    .as_ref()
                    .and_then(|p| self.property(p, content))
                    .ok_or_else(|| {
                        Error(format!("message `{}` has no `{content}`", message.key))
                    })?;
                Ok(Some(self.type_ref(&body, &format!("{hint}Body"))?))
            }
            (None, Some(ty)) => Ok(ty.clone()),
            (None, None) => {
                let ty = match &message.payload {
                    Some(p) => Some(self.type_ref(p, hint)?),
                    None => None,
                };
                payloads.insert(key, ty.clone());
                Ok(ty)
            }
        }
    }
}

/// The variant name of a union member, from its message key: PascalCase,
/// unique in the union, and not the name of the unknown case.
fn member_name(message: &str, unknown: &str, used: &mut HashSet<String>) -> String {
    let mut base = message.to_upper_camel_case();
    if base.is_empty() || !base.starts_with(|c: char| c.is_ascii_alphabetic()) {
        base = format!("Message{base}");
    }
    let mut candidate = base.clone();
    let mut n = 2;
    while !used.insert(fold(&candidate)) || fold(&candidate) == fold(unknown) {
        candidate = format!("{base}{n}");
        n += 1;
    }
    candidate
}
