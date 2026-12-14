//! The channel unions of the model.

use heck::ToUpperCamelCase;
use std::collections::{BTreeMap, HashSet};

use super::builder::*;
use super::*;

impl Builder<'_> {
    pub(super) fn channels(
        &mut self,
        warnings: &mut Vec<String>,
    ) -> Result<Vec<ChannelModel>, Error> {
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
}
