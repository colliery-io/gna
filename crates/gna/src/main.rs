use std::path::PathBuf;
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
    },
    /// Print the intermediate representation of an AsyncAPI document as JSON.
    Ir {
        /// The AsyncAPI document.
        document: PathBuf,
    },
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
        Command::Ir { .. } => not_implemented("ir"),
    }
}

fn not_implemented(command: &str) -> ExitCode {
    eprintln!("error: `gna {command}` is not implemented yet");
    ExitCode::FAILURE
}
