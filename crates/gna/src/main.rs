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

#[derive(Clone, Copy, ValueEnum)]
enum Lang {
    Rust,
    Python,
    Typescript,
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Generate { .. } => not_implemented("generate"),
        Command::Ir {
            document,
            document_describes,
        } => ir(&document, document_describes.into()),
    }
}

/// `gna ir`: print the IR as JSON. Warnings and notes go to stderr.
fn ir(document: &Path, document_describes: gna_ir::Side) -> ExitCode {
    let loaded = match gna_asyncapi::load::load_path(document) {
        Ok(loaded) => loaded,
        Err(e) => return fail(document, &e),
    };
    for line in loaded.warnings.iter().chain(&loaded.notes) {
        eprintln!("warning: {line}");
    }
    let options = gna_ir::Options { document_describes };
    let ir = match gna_ir::normalize(&loaded, options) {
        Ok(ir) => ir,
        Err(e) => return fail(document, &e),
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

fn not_implemented(command: &str) -> ExitCode {
    eprintln!("error: `gna {command}` is not implemented yet");
    ExitCode::FAILURE
}
