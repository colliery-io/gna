//! The request/reply pairs of the model (GNA-T-0081).

use gna_ir::{Schema, SchemaKind};
use heck::ToUpperCamelCase;

use super::builder::*;
use super::*;

impl Builder<'_> {
    /// The request/reply pairs of a channel (GNA-T-0081): each message that
    /// the client sends in an operation with a reply on the same channel,
    /// with a correlation ID in the payload of the request and the reply.
    /// Each other reply gets a warning and no request.
    pub(super) fn requests(
        &mut self,
        channel: &gna_ir::Channel,
        inbound: Option<&str>,
        outbound: Option<&str>,
        warnings: &mut Vec<String>,
    ) -> Vec<RequestModel> {
        let mut out: Vec<RequestModel> = Vec::new();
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
            let reply_pointer = reply
                .messages
                .iter()
                .find_map(|k| payload_pointer(channel, k));
            if let Some(why) = unsupported(channel, reply, reply_pointer.is_some()) {
                warnings.push(skip(why));
                continue;
            }
            let (Some(inbound), Some(outbound)) = (inbound, outbound) else {
                continue;
            };
            for key in &op.messages {
                let request_pointer = match (reply.fifo, payload_pointer(channel, key)) {
                    (true, _) => String::new(),
                    (false, Some(p)) => p,
                    (false, None) => {
                        warnings.push(skip(format!(
                            "message `{key}` has no `correlationId` in the payload"
                        )));
                        continue;
                    }
                };
                if out.iter().any(|r| &r.message == key) {
                    continue;
                }
                let pointers = Pointers {
                    request: request_pointer,
                    reply: reply_pointer.clone().unwrap_or_default(),
                };
                out.extend(self.request(channel, reply, key, (inbound, outbound), pointers));
            }
        }
        out
    }

    /// The request of one message, when its variant and its reply union
    /// exist. `unions` are the names of the inbound and the outbound union.
    fn request(
        &mut self,
        channel: &gna_ir::Channel,
        reply: &gna_ir::Reply,
        key: &str,
        (inbound, outbound): (&str, &str),
        pointers: Pointers,
    ) -> Option<RequestModel> {
        let (Some(variant), Some(reply_type)) = (
            self.union_variant(channel, outbound, key, false),
            self.reply_union(channel, inbound, key, &reply.messages),
        ) else {
            return None;
        };
        let string_id = !reply.fifo
            && channel
                .messages
                .iter()
                .find(|m| m.key == key)
                .and_then(|m| m.payload.as_ref())
                .is_none_or(|p| self.string_id(p, &pointers.request));
        let (reply_tag, reply_tag_values) = self.reply_tags(&reply_type);
        Some(RequestModel {
            message: key.to_owned(),
            variant,
            reply: reply_type,
            request_pointer: pointers.request,
            reply_pointer: if reply.fifo {
                String::new()
            } else {
                pointers.reply
            },
            string_id,
            fifo: reply.fifo,
            reply_tag,
            reply_tag_values,
        })
    }

    /// The tag property of a reply union, and the tag value of each member.
    fn reply_tags(&self, reply_type: &str) -> (Option<String>, Vec<Value>) {
        match self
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
        }
    }

    /// The variant name of message `key` in a union type of the channel.
    pub(super) fn union_variant(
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
    pub(super) fn reply_union(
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
    /// (else an integer). A field that is not found counts as a string.
    pub(super) fn string_id(&self, payload: &Schema, pointer: &str) -> bool {
        let mut schema = payload.clone();
        for token in pointer.split('/').skip(1) {
            let Some(next) = self.field(&schema, token) else {
                return true;
            };
            schema = next;
        }
        !matches!(self.resolved(&schema).kind, SchemaKind::Integer)
    }

    /// A property of an object schema, through refs and `allOf`.
    pub(super) fn field(&self, schema: &Schema, name: &str) -> Option<Schema> {
        match &schema.kind {
            SchemaKind::Ref { name: r } => {
                let target = self.component(r).ok()?.clone();
                self.field(&target, name)
            }
            SchemaKind::Object { properties, .. } => properties
                .iter()
                .find(|p| p.name == name)
                .map(|p| p.schema.clone()),
            SchemaKind::AllOf { parts } => parts.iter().find_map(|p| self.field(p, name)),
            _ => None,
        }
    }

    pub(super) fn resolved(&self, schema: &Schema) -> Schema {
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
}

/// The JSON pointers of the correlation ID in a request and in its reply.
struct Pointers {
    request: String,
    reply: String,
}

/// The JSON pointer of the correlation ID in the payload of a message, from
/// its `correlationId` (`$message.payload#/reqid` gives `/reqid`).
fn payload_pointer(channel: &gna_ir::Channel, key: &str) -> Option<String> {
    channel
        .messages
        .iter()
        .find(|m| m.key == key)
        .and_then(|m| m.correlation_id.as_ref())
        .and_then(|c| c.location.strip_prefix("$message.payload#"))
        .map(str::to_owned)
}

/// Why a reply gets no request method, when it gets none.
fn unsupported(
    channel: &gna_ir::Channel,
    reply: &gna_ir::Reply,
    has_pointer: bool,
) -> Option<String> {
    if reply.channel != channel.name {
        return Some(format!(
            "the reply is on channel `{}`; gna matches replies on the request's channel only",
            reply.channel
        ));
    }
    if reply.address.is_some() {
        return Some("a `reply.address` is not supported over WebSocket".to_owned());
    }
    if !has_pointer && !reply.fifo {
        return Some(
            "the reply messages have no `correlationId` in the payload (`x-gna-reply-order: fifo` matches replies in order)".to_owned(),
        );
    }
    None
}
