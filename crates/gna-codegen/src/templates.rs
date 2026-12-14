//! The template set of each language, with the user's overrides
//! (GNA-A-0004, GNA-T-0047).
//!
//! Each file of a generated package comes from one entry of the set. A
//! rendered entry is a MiniJinja template; a copied entry (the runtime) is
//! written as it is. `gna generate --templates <dir>` replaces entries by
//! name; the others stay built in.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Arc, Mutex};

use serde::Serialize;

/// A language of the generated packages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Rust,
    Python,
    TypeScript,
}

/// How an entry becomes a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A MiniJinja template, rendered with the context of its file.
    Rendered,
    /// Written as it is.
    Copied,
}

/// A built-in entry of a template set.
#[derive(Debug, Clone, Copy)]
pub struct Builtin {
    /// The name of the entry; an override file has this path in its folder.
    pub name: &'static str,
    pub kind: Kind,
    pub text: &'static str,
}

macro_rules! rendered {
    ($name:literal, $path:literal) => {
        Builtin {
            name: $name,
            kind: Kind::Rendered,
            text: include_str!($path),
        }
    };
}

macro_rules! copied {
    ($name:literal, $header:literal, $path:literal) => {
        Builtin {
            name: $name,
            kind: Kind::Copied,
            text: concat!($header, include_str!($path)),
        }
    };
}

const RUST: &[Builtin] = &[
    rendered!("Cargo.toml.j2", "../templates/rust/Cargo.toml.j2"),
    rendered!("lib.rs.j2", "../templates/rust/lib.rs.j2"),
    rendered!("types.rs.j2", "../templates/rust/types.rs.j2"),
    rendered!("client.rs.j2", "../templates/rust/client.rs.j2"),
    copied!(
        "runtime/mod.rs",
        "// The Gná runtime, copied into this crate by gna. Do not edit: generate\n// the crate again, or override this file with `gna generate --templates`.\n\n",
        "../../gna-runtime/src/lib.rs"
    ),
    copied!(
        "runtime/client.rs",
        "// The Gná runtime, copied into this crate by gna. Do not edit: generate\n// the crate again, or override this file with `gna generate --templates`.\n\n",
        "../../gna-runtime/src/client.rs"
    ),
    copied!(
        "runtime/config.rs",
        "// The Gná runtime, copied into this crate by gna. Do not edit: generate\n// the crate again, or override this file with `gna generate --templates`.\n\n",
        "../../gna-runtime/src/config.rs"
    ),
    copied!(
        "runtime/error.rs",
        "// The Gná runtime, copied into this crate by gna. Do not edit: generate\n// the crate again, or override this file with `gna generate --templates`.\n\n",
        "../../gna-runtime/src/error.rs"
    ),
    copied!(
        "runtime/requests.rs",
        "// The Gná runtime, copied into this crate by gna. Do not edit: generate\n// the crate again, or override this file with `gna generate --templates`.\n\n",
        "../../gna-runtime/src/requests.rs"
    ),
    copied!(
        "runtime/session.rs",
        "// The Gná runtime, copied into this crate by gna. Do not edit: generate\n// the crate again, or override this file with `gna generate --templates`.\n\n",
        "../../gna-runtime/src/session.rs"
    ),
    copied!(
        "runtime/url.rs",
        "// The Gná runtime, copied into this crate by gna. Do not edit: generate\n// the crate again, or override this file with `gna generate --templates`.\n\n",
        "../../gna-runtime/src/url.rs"
    ),
    copied!(
        "runtime/native.rs",
        "// The Gná runtime, copied into this crate by gna. Do not edit: generate\n// the crate again, or override this file with `gna generate --templates`.\n\n",
        "../../gna-runtime/src/native.rs"
    ),
    copied!(
        "runtime/browser.rs",
        "// The Gná runtime, copied into this crate by gna. Do not edit: generate\n// the crate again, or override this file with `gna generate --templates`.\n\n",
        "../../gna-runtime/src/browser.rs"
    ),
];

const PYTHON: &[Builtin] = &[
    rendered!("pyproject.toml.j2", "../templates/python/pyproject.toml.j2"),
    rendered!("__init__.py.j2", "../templates/python/__init__.py.j2"),
    rendered!("types.py.j2", "../templates/python/types.py.j2"),
    rendered!("client.py.j2", "../templates/python/client.py.j2"),
    copied!(
        "_runtime/__init__.py",
        "# The Gná runtime, copied into this package by gna. Do not edit: generate\n# the package again, or override this file with `gna generate --templates`.\n\n",
        "../../../runtimes/python/src/gna_runtime/__init__.py"
    ),
    copied!(
        "_runtime/_client.py",
        "# The Gná runtime, copied into this package by gna. Do not edit: generate\n# the package again, or override this file with `gna generate --templates`.\n\n",
        "../../../runtimes/python/src/gna_runtime/_client.py"
    ),
    copied!(
        "_runtime/_config.py",
        "# The Gná runtime, copied into this package by gna. Do not edit: generate\n# the package again, or override this file with `gna generate --templates`.\n\n",
        "../../../runtimes/python/src/gna_runtime/_config.py"
    ),
    copied!(
        "_runtime/_errors.py",
        "# The Gná runtime, copied into this package by gna. Do not edit: generate\n# the package again, or override this file with `gna generate --templates`.\n\n",
        "../../../runtimes/python/src/gna_runtime/_errors.py"
    ),
    copied!(
        "_runtime/_requests.py",
        "# The Gná runtime, copied into this package by gna. Do not edit: generate\n# the package again, or override this file with `gna generate --templates`.\n\n",
        "../../../runtimes/python/src/gna_runtime/_requests.py"
    ),
    copied!(
        "_runtime/_session.py",
        "# The Gná runtime, copied into this package by gna. Do not edit: generate\n# the package again, or override this file with `gna generate --templates`.\n\n",
        "../../../runtimes/python/src/gna_runtime/_session.py"
    ),
];

const TYPESCRIPT: &[Builtin] = &[
    rendered!("package.json.j2", "../templates/typescript/package.json.j2"),
    rendered!(
        "tsconfig.json.j2",
        "../templates/typescript/tsconfig.json.j2"
    ),
    rendered!("index.ts.j2", "../templates/typescript/index.ts.j2"),
    rendered!("types.ts.j2", "../templates/typescript/types.ts.j2"),
    rendered!("client.ts.j2", "../templates/typescript/client.ts.j2"),
    copied!(
        "runtime.ts",
        "// The Gná runtime, copied into this package by gna. Do not edit: generate\n// the package again, or override this file with `gna generate --templates`.\n\n",
        "../../../runtimes/typescript/src/index.ts"
    ),
];

/// The built-in entries of a language.
pub fn builtin(lang: Lang) -> &'static [Builtin] {
    match lang {
        Lang::Rust => RUST,
        Lang::Python => PYTHON,
        Lang::TypeScript => TYPESCRIPT,
    }
}

/// An error of a template set: a name that is not in the set, or an
/// override template that does not parse or render.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateError(pub String);

impl fmt::Display for TemplateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TemplateError {}

/// The template set of one language: the built-in entries, with overrides
/// by name.
#[derive(Debug, Clone)]
pub struct Templates {
    lang: Lang,
    overrides: BTreeMap<String, String>,
    record: Option<Arc<Mutex<Contract>>>,
}

/// The variables that each rendered entry got: by entry name, each path
/// (`clients[].name`) with the kinds of value seen there.
pub type Contract = BTreeMap<String, BTreeMap<String, BTreeSet<String>>>;

impl Templates {
    /// The built-in set.
    pub fn builtin(lang: Lang) -> Self {
        Self {
            lang,
            overrides: BTreeMap::new(),
            record: None,
        }
    }

    /// Record the variables that each render gets, for the contract test
    /// (GNA-T-0048). [`Templates::recorded`] gives them.
    pub fn recording(mut self) -> Self {
        self.record = Some(Arc::default());
        self
    }

    /// What [`Templates::recording`] has recorded so far.
    pub fn recorded(&self) -> Contract {
        self.record
            .as_ref()
            .map(|r| r.lock().expect("not poisoned").clone())
            .unwrap_or_default()
    }

    /// The built-in set with `overrides` (name to text). A name that is not
    /// in the set is an error that lists the names.
    pub fn with_overrides(
        lang: Lang,
        overrides: BTreeMap<String, String>,
    ) -> Result<Self, TemplateError> {
        let known: Vec<&str> = builtin(lang).iter().map(|b| b.name).collect();
        for name in overrides.keys() {
            if !known.contains(&name.as_str()) {
                return Err(TemplateError(format!(
                    "`{name}` is not a template of this language; the names are: {}",
                    known.join(", ")
                )));
            }
        }
        Ok(Self {
            lang,
            overrides,
            record: None,
        })
    }

    /// The text of an entry: the override, or the built-in text.
    pub fn text(&self, name: &str) -> &str {
        match self.overrides.get(name) {
            Some(text) => text,
            None => {
                builtin(self.lang)
                    .iter()
                    .find(|b| b.name == name)
                    .unwrap_or_else(|| panic!("no built-in template `{name}`"))
                    .text
            }
        }
    }

    /// Render a rendered entry with `context`, plus `ir_version`: the version
    /// of the template contract (docs/templates.md).
    pub fn render(&self, name: &str, context: impl Serialize) -> Result<String, TemplateError> {
        let context = minijinja::context! {
            ir_version => gna_ir::IR_VERSION,
            ..minijinja::Value::from_serialize(&context)
        };
        if let Some(record) = &self.record {
            let mut contract = record.lock().expect("not poisoned");
            let paths = contract.entry(name.to_owned()).or_default();
            walk(&context, "", paths);
        }
        let mut env = minijinja::Environment::new();
        env.set_trim_blocks(true);
        env.set_lstrip_blocks(true);
        // Plain text: no HTML or JSON escaping, whatever the name.
        env.set_auto_escape_callback(|_| minijinja::AutoEscape::None);
        let error = |e: minijinja::Error| TemplateError(format!("template `{name}`: {e:#}"));
        env.add_template(name, self.text(name)).map_err(error)?;
        env.get_template(name)
            .map_err(error)?
            .render(context)
            .map_err(error)
    }
}

/// Record the path and the kind of each value under `value`.
fn walk(value: &minijinja::Value, path: &str, out: &mut BTreeMap<String, BTreeSet<String>>) {
    use minijinja::value::ValueKind;
    if !path.is_empty() {
        let kind = match value.kind() {
            ValueKind::Undefined | ValueKind::None => "none",
            ValueKind::Bool => "bool",
            ValueKind::Number => "number",
            ValueKind::String => "string",
            ValueKind::Seq | ValueKind::Iterable => "list",
            ValueKind::Map => "map",
            _ => "other",
        };
        out.entry(path.to_owned())
            .or_default()
            .insert(kind.to_owned());
    }
    match value.kind() {
        ValueKind::Map => {
            if let Ok(keys) = value.try_iter() {
                for key in keys {
                    let child = value.get_item(&key).unwrap_or_default();
                    let key = key
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| key.to_string());
                    let child_path = if path.is_empty() {
                        key
                    } else {
                        format!("{path}.{key}")
                    };
                    walk(&child, &child_path, out);
                }
            }
        }
        ValueKind::Seq | ValueKind::Iterable => {
            if let Ok(items) = value.try_iter() {
                for item in items {
                    walk(&item, &format!("{path}[]"), out);
                }
            }
        }
        _ => {}
    }
}
