//! S247: local-first AI documentation intelligence CLI for Site24x7 product docs.

use clap::Parser;

/// Local-first AI documentation intelligence for Site24x7 product documentation.
///
/// All embedding and LLM inference runs on a loopback-only Ollama server.
#[derive(Debug, Parser)]
#[command(name = "s247", version, about, long_about = None, arg_required_else_help = true)]
struct Cli {}

fn main() {
    let _cli = Cli::parse();
}
