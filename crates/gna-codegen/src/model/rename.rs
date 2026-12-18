//! Names that a language reserves: `Model::for_lang` (GNA-T-0059).

use crate::templates::Lang;
use std::collections::{HashMap, HashSet};

use super::*;

/// Type names that a language has already, or that the generated code of
/// that language imports, in folded form. A model name in the list of a
/// language gets the suffix `Type` in that language only (GNA-T-0059).
pub(super) fn reserved(lang: Lang) -> &'static [&'static str] {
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

pub(super) fn lang_name(lang: Lang) -> &'static str {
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
        let (renames, warnings) = self.renames(lang);
        let mut model = self.clone();
        if !renames.is_empty() {
            model.rename(&renames);
        }
        (model, warnings)
    }

    /// The types whose name the language reserves, with their new name
    /// (a `Type` suffix), and a warning for each.
    fn renames(&self, lang: Lang) -> (HashMap<String, String>, Vec<String>) {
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
        (renames, warnings)
    }

    /// Give each type in `renames` its new name, in each place that names it.
    fn rename(&mut self, renames: &HashMap<String, String>) {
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
        for def in &mut self.types {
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
                TypeBody::StringEnum { .. } | TypeBody::IntegerEnum { .. } => {}
            }
        }
        for channel in &mut self.channels {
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
    }
}
