use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

/// Top-level CLI definition for `s247`.
#[derive(Debug, Parser)]
#[command(name = "s247", version, about, long_about = None)]
pub struct Cli {
    #[command(flatten)]
    pub global: GlobalArgs,

    #[command(subcommand)]
    pub command: Option<Command>,
}

/// Global options available before or after any subcommand.
#[derive(Debug, Args)]
pub struct GlobalArgs {
    /// Output a single JSON document to stdout
    #[arg(long, global = true)]
    pub json: bool,

    /// Increase log verbosity (-v info, -vv debug, -vvv trace)
    #[arg(short = 'v', long, action = clap::ArgAction::Count, global = true)]
    pub verbose: u8,

    /// Suppress all logs below error level
    #[arg(short = 'q', long, global = true, conflicts_with = "verbose")]
    pub quiet: bool,

    /// Explicit path to a TOML configuration file
    #[arg(long, value_name = "FILE", global = true)]
    pub config: Option<PathBuf>,

    /// Override the local data directory
    #[arg(long, value_name = "DIR", global = true)]
    pub data_dir: Option<String>,

    /// Override the loopback Ollama base URL
    #[arg(long, value_name = "URL", global = true)]
    pub ollama_url: Option<String>,

    /// Force local Ollama only and disable the Claude CLI backend
    #[arg(long, global = true)]
    pub local_only: bool,

    /// Select LLM backend routing mode
    #[arg(
        long,
        value_enum,
        ignore_case = true,
        value_name = "BACKEND",
        global = true,
        conflicts_with = "local_only"
    )]
    pub backend: Option<LlmBackendArg>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lower")]
pub enum LlmBackendArg {
    Auto,
    Claude,
    Ollama,
}

/// Supported CLI subcommands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Show application, configuration, and local AI readiness
    Status,

    /// Inspect configuration
    Config(ConfigArgs),

    /// Crawl and refresh Site24x7 product documentation (M2)
    Update(UpdateArgs),

    /// Inspect locally stored documentation pages (M2)
    Docs(DocsArgs),

    /// Generate embeddings for indexed documentation chunks (M3)
    Index(IndexArgs),

    /// Search indexed documentation semantically (M3)
    Search(SearchArgs),

    /// Ask a question grounded in indexed documentation (M4)
    Ask(AskArgs),

    /// Explain a Site24x7 feature from indexed documentation (M5)
    Explain(ExplainArgs),

    /// Start an interactive documentation chat session (M5)
    Chat,

    /// Start an MCP stdio server for Claude Code
    Mcp,
}

#[derive(Debug, Args)]
pub struct ConfigArgs {
    #[command(subcommand)]
    pub command: ConfigCommand,
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Show effective configuration values and their sources
    Show,
}

#[derive(Debug, Args)]
pub struct UpdateArgs {
    /// Seed URL to crawl (repeatable)
    #[arg(long = "seed", value_name = "URL")]
    pub seeds: Vec<String>,

    /// File containing seed URLs
    #[arg(long, value_name = "PATH")]
    pub seed_file: Option<PathBuf>,

    /// Inspect crawl plan without fetching or writing
    #[arg(long)]
    pub dry_run: bool,

    /// Maximum number of pages to crawl (>= 1)
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub max_pages: Option<u32>,

    /// Maximum crawl BFS depth
    #[arg(long, value_name = "N")]
    pub max_depth: Option<u32>,

    /// Force re-processing even when unchanged
    #[arg(long)]
    pub force: bool,
}

#[derive(Debug, Args)]
pub struct DocsArgs {
    #[command(subcommand)]
    pub command: DocsCommand,
}

#[derive(Debug, Subcommand)]
pub enum DocsCommand {
    /// List locally stored documentation pages
    List(DocsListArgs),

    /// Show one stored document by numeric ID
    Show(DocsShowArgs),
}

#[derive(Debug, Args)]
pub struct DocsListArgs {
    /// Maximum number of documents to list (1..=10000)
    #[arg(
        long,
        value_name = "N",
        default_value_t = 50,
        value_parser = clap::value_parser!(u32).range(1..=10000)
    )]
    pub limit: u32,

    /// Filter by document status
    #[arg(long, value_enum, ignore_case = true, value_name = "STATUS")]
    pub status: Option<DocStatusArg>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lower")]
pub enum DocStatusArg {
    Active,
    Missing,
    Disallowed,
}

#[derive(Debug, Args)]
pub struct DocsShowArgs {
    /// Numeric document ID (>= 1)
    #[arg(value_name = "ID", value_parser = clap::value_parser!(i64).range(1..))]
    pub id: i64,
}

#[derive(Debug, Args)]
pub struct IndexArgs {
    /// Embedding batch size (1..=256)
    #[arg(
        long,
        value_name = "N",
        default_value_t = 16,
        value_parser = clap::value_parser!(u32).range(1..=256)
    )]
    pub batch_size: u32,

    /// Re-embed all active chunks regardless of existing vectors
    #[arg(long)]
    pub force: bool,

    /// Report embedding coverage without calling Ollama
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Debug, Args)]
pub struct SearchArgs {
    /// Search query text
    #[arg(value_name = "QUERY", value_parser = parse_non_empty_text)]
    pub query: String,

    /// Maximum number of results (1..=50)
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=50))]
    pub top_k: Option<u32>,

    /// Minimum cosine similarity threshold (-1.0..=1.0)
    #[arg(
        long,
        value_name = "F",
        allow_negative_numbers = true,
        value_parser = parse_threshold
    )]
    pub threshold: Option<f64>,
}

#[derive(Debug, Args)]
pub struct AskArgs {
    /// Question to answer from indexed documentation
    #[arg(value_name = "QUESTION", value_parser = parse_non_empty_text)]
    pub question: String,

    /// Maximum number of retrieved chunks (1..=50)
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=50))]
    pub top_k: Option<u32>,
}

#[derive(Debug, Args)]
pub struct ExplainArgs {
    /// Feature or topic to explain from indexed documentation
    #[arg(value_name = "TOPIC", value_parser = parse_non_empty_text)]
    pub topic: String,
}

fn parse_non_empty_text(raw: &str) -> Result<String, String> {
    if raw.trim().is_empty() {
        Err("value must not be empty or whitespace".to_owned())
    } else {
        Ok(raw.to_owned())
    }
}

fn parse_threshold(raw: &str) -> Result<f64, String> {
    let value: f64 = raw
        .parse()
        .map_err(|_| format!("invalid floating-point number: {raw}"))?;
    if !value.is_finite() || !(-1.0..=1.0).contains(&value) {
        return Err("threshold must be a finite number between -1.0 and 1.0".to_owned());
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::{Cli, Command, DocStatusArg, DocsCommand};
    use clap::Parser;

    #[test]
    fn parses_docs_list_status_case_insensitively() {
        let cli = Cli::try_parse_from(["s247", "docs", "list", "--status", "ACTIVE"])
            .expect("parse docs list");
        let Some(Command::Docs(docs)) = cli.command else {
            panic!("expected docs");
        };
        let DocsCommand::List(list) = docs.command else {
            panic!("expected list");
        };
        assert_eq!(list.status, Some(DocStatusArg::Active));
        assert_eq!(list.limit, 50);
    }

    #[test]
    fn parses_negative_search_threshold_and_rejects_out_of_range() {
        let cli = Cli::try_parse_from(["s247", "search", "alerts", "--threshold", "-0.5"])
            .expect("negative threshold");
        let Some(Command::Search(search)) = cli.command else {
            panic!("expected search");
        };
        assert_eq!(search.threshold, Some(-0.5));

        assert!(Cli::try_parse_from(["s247", "search", "alerts", "--threshold", "1.1"]).is_err());
        assert!(Cli::try_parse_from(["s247", "search", "alerts", "--threshold", "NaN"]).is_err());
        assert!(Cli::try_parse_from(["s247", "search", "   "]).is_err());
        assert!(Cli::try_parse_from(["s247", "ask", ""]).is_err());
        assert!(Cli::try_parse_from(["s247", "explain", "\t\n"]).is_err());
    }

    #[test]
    fn rejects_conflicting_verbose_and_quiet() {
        assert!(Cli::try_parse_from(["s247", "-v", "-q", "status"]).is_err());
    }
}
