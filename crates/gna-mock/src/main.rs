//! `gna-mock <document> [--script <file>]`: run the mock server.
//!
//! The first line on stdout is `listening ws://127.0.0.1:<port>`. Then each
//! event is one JSON line. The mock runs until it is killed.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, ValueEnum};
use gna_mock::{Mock, Script};

#[derive(Parser)]
#[command(
    name = "gna-mock",
    about = "A mock WebSocket server for an AsyncAPI document"
)]
struct Cli {
    /// The AsyncAPI document.
    document: PathBuf,
    /// A JSON script file (see `gna_mock::Script`).
    #[arg(long)]
    script: Option<PathBuf>,
    /// Which application the document describes.
    #[arg(long, value_enum, default_value_t = Describes::Server)]
    document_describes: Describes,
}

#[derive(Clone, Copy, ValueEnum)]
enum Describes {
    Server,
    Client,
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let loaded = match gna_asyncapi::load::load_path(&cli.document) {
        Ok(l) => l,
        Err(e) => return fail(&e),
    };
    let side = match cli.document_describes {
        Describes::Server => gna_ir::Side::Server,
        Describes::Client => gna_ir::Side::Client,
    };
    let ir = match gna_ir::normalize(
        &loaded,
        gna_ir::Options {
            document_describes: side,
            ..Default::default()
        },
    ) {
        Ok(ir) => ir,
        Err(e) => return fail(&e),
    };
    let script: Script = match &cli.script {
        None => Script::default(),
        Some(path) => match std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
        {
            Ok(s) => s,
            Err(e) => return fail(&format!("{}: {e}", path.display())),
        },
    };
    let print = Arc::new(|event: &gna_mock::Event| {
        println!(
            "{}",
            serde_json::to_string(event).expect("an event serializes")
        );
    });
    let mock = match Mock::start_with(ir, script, Some(print)).await {
        Ok(m) => m,
        Err(e) => return fail(&e),
    };
    println!("listening {}", mock.url());
    std::future::pending::<()>().await;
    ExitCode::SUCCESS
}

fn fail(error: &dyn std::fmt::Display) -> ExitCode {
    eprintln!("error: {error}");
    ExitCode::FAILURE
}
