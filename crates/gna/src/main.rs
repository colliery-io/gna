use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};

/// Generate client SDKs for Python, Rust and TypeScript from AsyncAPI documents.
#[derive(Parser)]
#[command(name = "gna", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Generate a client SDK package from an AsyncAPI document.
    Generate {
        /// The AsyncAPI document.
        document: PathBuf,
        /// The language of the SDK.
        #[arg(long, value_enum)]
        lang: Lang,
        /// The folder to write the package to.
        #[arg(long, short)]
        out: PathBuf,
        /// Which application the document describes.
        #[arg(long, value_enum, default_value_t = Describes::Server)]
        document_describes: Describes,
        /// The package name. Default: from the document title.
        #[arg(long)]
        name: Option<String>,
        /// The package version. Default: 0.1.0.
        #[arg(long)]
        package_version: Option<String>,
        /// A YAML or JSON file of names for the values of integer enums:
        /// the JSON Pointer of each schema in the document (as AsyncAPI
        /// 3.x), then each value and its name. The names act as
        /// `x-enum-varnames` on the schema.
        #[arg(long)]
        enum_names: Option<PathBuf>,
        /// Map `format: uuid` and `date-time` to UUID and date-time types
        /// (Rust uuid/chrono, Python UUID/datetime), not strings.
        #[arg(long)]
        typed_formats: bool,
        /// Write the types only: no client and no runtime dependency.
        #[arg(long)]
        types_only: bool,
        /// A Cargo.toml dependency line to add to a Rust crate, such as the
        /// crate of an `x-rust-type`. Repeat for more.
        #[arg(long = "rust-dependency")]
        rust_dependencies: Vec<String>,
        /// A folder of templates. A file replaces the built-in template of
        /// the same name; `gna templates` writes the built-in set.
        #[arg(long)]
        templates: Option<PathBuf>,
        /// Generate a client for a document with no `ws` or `wss` server.
        /// gna generates WebSocket clients only.
        #[arg(long)]
        allow_any_protocol: bool,
        /// Write only the module files, for a client inside an existing
        /// package: no manifest. Print the lines that the host manifest
        /// needs.
        #[arg(long)]
        module: bool,
    },
    /// Write the built-in templates of a language, as a start for
    /// `generate --templates`.
    Templates {
        /// The language.
        #[arg(long, value_enum)]
        lang: Lang,
        /// The folder to write the templates to.
        #[arg(long, short)]
        out: PathBuf,
    },
    /// Print the intermediate representation of an AsyncAPI document as JSON.
    Ir {
        /// The AsyncAPI document.
        document: PathBuf,
        /// Which application the document describes.
        #[arg(long, value_enum, default_value_t = Describes::Server)]
        document_describes: Describes,
        /// A YAML or JSON file of names for the values of integer enums:
        /// the JSON Pointer of each schema in the document (as AsyncAPI
        /// 3.x), then each value and its name. The names act as
        /// `x-enum-varnames` on the schema.
        #[arg(long)]
        enum_names: Option<PathBuf>,
    },
}

/// Which application the document describes (GNA-A-0002). With `server`,
/// the document's `send` is what the client receives.
#[derive(Clone, Copy, ValueEnum)]
enum Describes {
    Server,
    Client,
}

impl From<Describes> for gna_ir::Side {
    fn from(d: Describes) -> Self {
        match d {
            Describes::Server => Self::Server,
            Describes::Client => Self::Client,
        }
    }
}

impl Lang {
    fn templates(self) -> gna_codegen::templates::Lang {
        match self {
            Lang::Rust => gna_codegen::templates::Lang::Rust,
            Lang::Python => gna_codegen::templates::Lang::Python,
            Lang::Typescript => gna_codegen::templates::Lang::TypeScript,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Lang::Rust => "rust",
            Lang::Python => "python",
            Lang::Typescript => "typescript",
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum Lang {
    Rust,
    Python,
    Typescript,
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Generate {
            document,
            lang,
            out,
            document_describes,
            enum_names,
            name,
            package_version,
            typed_formats,
            types_only,
            rust_dependencies,
            templates,
            allow_any_protocol,
            module,
        } => match ir_options(document_describes, enum_names.as_deref()) {
            Ok(ir_options) => generate(
                &document,
                lang,
                &out,
                ir_options,
                gna_codegen::package::PackageOptions {
                    name,
                    version: package_version,
                    types_only,
                    rust_dependencies,
                },
                gna_codegen::model::ModelOptions { typed_formats },
                &Inputs {
                    templates: templates.as_deref(),
                    allow_any_protocol,
                    module,
                },
            ),
            Err(code) => code,
        },
        Command::Templates { lang, out } => write_templates(lang, &out),
        Command::Ir {
            document,
            document_describes,
            enum_names,
        } => match ir_options(document_describes, enum_names.as_deref()) {
            Ok(options) => ir(&document, options),
            Err(code) => code,
        },
    }
}

/// How to read the document: the side it describes, and the names of
/// `--enum-names`, if given.
fn ir_options(
    document_describes: Describes,
    enum_names: Option<&Path>,
) -> Result<gna_ir::Options, ExitCode> {
    let enum_names = match enum_names {
        Some(path) => read_enum_names(path).map_err(|e| fail(path, &e))?,
        None => gna_ir::EnumNames::new(),
    };
    Ok(gna_ir::Options {
        document_describes: document_describes.into(),
        enum_names,
    })
}

/// The file of `--enum-names`: pointer → value → name, in YAML or JSON.
fn read_enum_names(path: &Path) -> Result<gna_ir::EnumNames, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    gna_asyncapi::yaml::from_str(&text).map_err(|e| {
        format!("{e}. Write a map of schema pointers, each to a map of integer values and names")
    })
}

/// `gna ir`: print the IR as JSON. Warnings and notes go to stderr.
fn ir(document: &Path, options: gna_ir::Options) -> ExitCode {
    let ir = match load(document, options) {
        Ok(ir) => ir,
        Err(code) => return code,
    };
    println!(
        "{}",
        serde_json::to_string_pretty(&ir).expect("the IR serializes")
    );
    ExitCode::SUCCESS
}

fn fail(document: &Path, error: &dyn std::fmt::Display) -> ExitCode {
    eprintln!("error: {}: {error}", document.display());
    ExitCode::FAILURE
}

/// Load the document and build its IR. Warnings and notes go to stderr.
fn load(document: &Path, options: gna_ir::Options) -> Result<gna_ir::Ir, ExitCode> {
    let loaded = gna_asyncapi::load::load_path(document).map_err(|e| fail(document, &e))?;
    for line in loaded.warnings.iter().chain(&loaded.notes) {
        eprintln!("warning: {line}");
    }
    gna_ir::normalize(&loaded, options).map_err(|e| fail(document, &e))
}

/// More inputs of `gna generate`.
struct Inputs<'a> {
    templates: Option<&'a Path>,
    allow_any_protocol: bool,
    module: bool,
}

/// gna generates WebSocket clients only (GNA-T-0078). With no `ws` or `wss`
/// server the client can never connect: an error, unless allowed. Servers
/// of other protocols next to WebSocket ones give a warning each. A document
/// with no servers is fine: the URL helper takes the server.
fn check_protocols(ir: &gna_ir::Ir, allow_any: bool) -> Result<Vec<String>, String> {
    let websocket = |s: &&gna_ir::Server| {
        s.protocol.eq_ignore_ascii_case("ws") || s.protocol.eq_ignore_ascii_case("wss")
    };
    let others: Vec<&gna_ir::Server> = ir.servers.iter().filter(|s| !websocket(s)).collect();
    if others.is_empty() {
        return Ok(Vec::new());
    }
    let list = others
        .iter()
        .map(|s| format!("`{}` ({})", s.name, s.protocol))
        .collect::<Vec<_>>()
        .join(", ");
    if !ir.servers.iter().any(|s| websocket(&s)) && !allow_any {
        return Err(format!(
            "no server of the document has the protocol ws or wss (servers: {list}). \
             gna generates WebSocket clients only. Give --allow-any-protocol to \
             generate anyway, or --types-only for the types only"
        ));
    }
    Ok(others
        .iter()
        .map(|s| {
            format!(
                "server `{}` has the protocol {}: the client connects with WebSocket only",
                s.name, s.protocol
            )
        })
        .collect())
}

/// `gna generate`: write an SDK package.
fn generate(
    document: &Path,
    lang: Lang,
    out: &Path,
    ir_options: gna_ir::Options,
    options: gna_codegen::package::PackageOptions,
    model_options: gna_codegen::model::ModelOptions,
    inputs: &Inputs,
) -> ExitCode {
    let templates = match read_templates(lang, inputs.templates) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let ir = match load(document, ir_options) {
        Ok(ir) => ir,
        Err(code) => return code,
    };
    // A types-only package has no client, so any protocol is fine.
    if !options.types_only {
        match check_protocols(&ir, inputs.allow_any_protocol) {
            Ok(warnings) => {
                for warning in warnings {
                    eprintln!("warning: {warning}");
                }
            }
            Err(e) => return fail(document, &e),
        }
    }
    let model = match gna_codegen::model::build_with(&ir, model_options) {
        Ok(m) => m,
        Err(e) => return fail(document, &e),
    };
    for warning in model
        .warnings
        .iter()
        .chain(&model.for_lang(lang.templates()).1)
    {
        eprintln!("warning: {warning}");
    }
    let files = match lang {
        Lang::Rust => gna_codegen::rust::package_with(&ir, &model, &options, &templates),
        Lang::Python => gna_codegen::python::package_with(&ir, &model, &options, &templates),
        Lang::Typescript => {
            gna_codegen::typescript::package_with(&ir, &model, &options, &templates)
        }
    };
    let files = match files {
        Ok(files) => files,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    if inputs.module {
        return write_module(lang, out, files);
    }
    for file in files {
        let path = out.join(&file.path);
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, file.contents));
        if let Err(e) = written {
            eprintln!("error: cannot write {}: {e}", path.display());
            return ExitCode::FAILURE;
        }
    }
    eprintln!("wrote the {} package to {}", lang.name(), out.display());
    ExitCode::SUCCESS
}

/// `gna generate --module` (GNA-T-0079): write the module files of a
/// package to `out`, and print what the host manifest needs. Rust: the
/// files of `src/`, with `lib.rs` as `mod.rs`; Python: the package folder;
/// TypeScript: the files of `src/`.
fn write_module(lang: Lang, out: &Path, files: Vec<gna_codegen::package::File>) -> ExitCode {
    let mut manifest = String::new();
    for file in files {
        let target = match (lang, file.path.as_str()) {
            (Lang::Rust, "Cargo.toml") => {
                manifest = rust_manifest_lines(&file.contents);
                continue;
            }
            (Lang::Rust, "src/lib.rs") => out.join("mod.rs"),
            (Lang::Python, "pyproject.toml") => {
                manifest = python_manifest_lines(&file.contents);
                continue;
            }
            (Lang::Typescript, "package.json") => continue,
            (Lang::Typescript, "tsconfig.json") => {
                manifest = typescript_manifest_lines(&file.contents);
                continue;
            }
            (_, path) => match path.strip_prefix("src/") {
                Some(rest) => out.join(rest),
                None => continue,
            },
        };
        let written = target
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&target, file.contents));
        if let Err(e) = written {
            eprintln!("error: cannot write {}: {e}", target.display());
            return ExitCode::FAILURE;
        }
    }
    eprintln!("wrote the {} module to {}", lang.name(), out.display());
    print!("{manifest}");
    ExitCode::SUCCESS
}

/// The tables of a generated Cargo.toml without `[package]`: the
/// dependencies, the target dependencies and the features.
fn rust_manifest_lines(cargo_toml: &str) -> String {
    let mut out = String::from(
        "# Add to the Cargo.toml of your crate. Merge the `default` features\n\
         # with yours. Your crate can use edition 2021 or 2024 and needs Rust 1.88.\n",
    );
    let mut keep = false;
    for line in cargo_toml.lines() {
        if line.starts_with('[') {
            keep = line.trim() != "[package]";
        }
        if keep {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// The Python version and the dependencies of a generated pyproject.toml.
fn python_manifest_lines(pyproject: &str) -> String {
    let mut out = String::from("# Add to the [project] table of your pyproject.toml:\n");
    for line in pyproject.lines() {
        if line.starts_with("requires-python") || line.starts_with("dependencies") {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// The compiler options that the generated TypeScript needs.
fn typescript_manifest_lines(tsconfig: &str) -> String {
    let mut out = String::from(
        "// The module needs no npm dependency. Your tsconfig.json needs a\n\
         // `target` of ES2018 or later and the `dom` lib (or Node types). The\n\
         // imports end in .js: use `moduleResolution` node16, nodenext or\n\
         // bundler. The generated package uses:\n",
    );
    let options: serde_json::Value = serde_json::from_str(tsconfig).unwrap_or_default();
    for key in ["target", "module", "moduleResolution", "lib"] {
        if let Some(value) = options["compilerOptions"].get(key) {
            out.push_str(&format!("//   \"{key}\": {value}\n"));
        }
    }
    out
}

/// The template set of `lang`, with the files of `dir` as overrides. A
/// file's name is its path in `dir`, with `/`; files whose name starts with
/// a dot are skipped.
fn read_templates(
    lang: Lang,
    dir: Option<&Path>,
) -> Result<gna_codegen::templates::Templates, String> {
    let lang = lang.templates();
    let Some(dir) = dir else {
        return Ok(gna_codegen::templates::Templates::builtin(lang));
    };
    let mut overrides = std::collections::BTreeMap::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(folder) = pending.pop() {
        let entries = std::fs::read_dir(&folder)
            .map_err(|e| format!("cannot read the templates folder {}: {e}", folder.display()))?;
        for entry in entries {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            {
                continue;
            }
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            let name = path
                .strip_prefix(dir)
                .expect("under the folder")
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let text = std::fs::read_to_string(&path)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            overrides.insert(name, text);
        }
    }
    gna_codegen::templates::Templates::with_overrides(lang, overrides).map_err(|e| e.to_string())
}

/// `gna templates`: write the built-in template set of a language.
fn write_templates(lang: Lang, out: &Path) -> ExitCode {
    for entry in gna_codegen::templates::builtin(lang.templates()) {
        let path = out.join(entry.name);
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, entry.text));
        if let Err(e) = written {
            eprintln!("error: cannot write {}: {e}", path.display());
            return ExitCode::FAILURE;
        }
    }
    eprintln!("wrote the {} templates to {}", lang.name(), out.display());
    ExitCode::SUCCESS
}
