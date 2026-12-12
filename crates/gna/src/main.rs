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
        /// Depend on the gna runtime at this path, not on a published version.
        #[arg(long)]
        runtime_path: Option<PathBuf>,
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
    },
    /// Print the intermediate representation of an AsyncAPI document as JSON.
    Ir {
        /// The AsyncAPI document.
        document: PathBuf,
        /// Which application the document describes.
        #[arg(long, value_enum, default_value_t = Describes::Server)]
        document_describes: Describes,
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
            name,
            package_version,
            runtime_path,
            typed_formats,
            types_only,
            rust_dependencies,
        } => {
            // A manifest needs an absolute path: a relative one is read from
            // wherever the package is installed (GNA-T-0041).
            let runtime_path = match runtime_path.map(|p| p.canonicalize().map_err(|e| (p, e))) {
                None => None,
                Some(Ok(path)) => Some(path),
                Some(Err((path, e))) => {
                    eprintln!(
                        "error: the runtime path {} does not open: {e}",
                        path.display()
                    );
                    return ExitCode::FAILURE;
                }
            };
            generate(
                &document,
                lang,
                &out,
                document_describes.into(),
                gna_codegen::package::PackageOptions {
                    name,
                    version: package_version,
                    runtime_path,
                    types_only,
                    rust_dependencies,
                },
                gna_codegen::model::ModelOptions { typed_formats },
            )
        }
        Command::Ir {
            document,
            document_describes,
        } => ir(&document, document_describes.into()),
    }
}

/// `gna ir`: print the IR as JSON. Warnings and notes go to stderr.
fn ir(document: &Path, document_describes: gna_ir::Side) -> ExitCode {
    let ir = match load(document, document_describes) {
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
fn load(document: &Path, document_describes: gna_ir::Side) -> Result<gna_ir::Ir, ExitCode> {
    let loaded = gna_asyncapi::load::load_path(document).map_err(|e| fail(document, &e))?;
    for line in loaded.warnings.iter().chain(&loaded.notes) {
        eprintln!("warning: {line}");
    }
    let options = gna_ir::Options { document_describes };
    gna_ir::normalize(&loaded, options).map_err(|e| fail(document, &e))
}

/// `gna generate`: write an SDK package.
fn generate(
    document: &Path,
    lang: Lang,
    out: &Path,
    document_describes: gna_ir::Side,
    options: gna_codegen::package::PackageOptions,
    model_options: gna_codegen::model::ModelOptions,
) -> ExitCode {
    let ir = match load(document, document_describes) {
        Ok(ir) => ir,
        Err(code) => return code,
    };
    let model = match gna_codegen::model::build_with(&ir, model_options) {
        Ok(m) => m,
        Err(e) => return fail(document, &e),
    };
    let files = match lang {
        Lang::Rust => gna_codegen::rust::package(&ir, &model, &options),
        Lang::Python => gna_codegen::python::package(&ir, &model, &options),
        Lang::Typescript => gna_codegen::typescript::package(&ir, &model, &options),
    };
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
