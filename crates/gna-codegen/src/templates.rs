//! The template set of each language, with the user's overrides
//! (GNA-A-0004, GNA-T-0047).
//!
//! Each file of a generated package comes from one entry of the set. A
//! rendered entry is a MiniJinja template; a copied entry (the runtime) is
//! written as it is. `gna generate --templates <dir>` replaces entries by
//! name; the others stay built in.

use std::collections::BTreeMap;
use std::fmt;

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
}

impl Templates {
    /// The built-in set.
    pub fn builtin(lang: Lang) -> Self {
        Self {
            lang,
            overrides: BTreeMap::new(),
        }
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
        Ok(Self { lang, overrides })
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

    /// Render a rendered entry with `context`.
    pub fn render(&self, name: &str, context: impl Serialize) -> Result<String, TemplateError> {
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
