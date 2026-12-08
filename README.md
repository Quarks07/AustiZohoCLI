<img src="assets/icon.svg" width="64" height="64" alt="">

# S247

`s247` is a local-first command-line tool that answers questions about the Site24x7 help documentation. It crawls the docs, stores them in SQLite, and uses a local Ollama server for embeddings and answers. Nothing leaves your machine to an external AI service.

Status: M6 complete (all commands built, evaluated, and audited). See [docs/SPEC.md](docs/SPEC.md) and [docs/EVALUATION.md](docs/EVALUATION.md).

## Build

```bash
cargo build --release
```

Linux needs `build-essential`; macOS needs the Xcode Command Line Tools. No OpenSSL is required. Mac setup, step by step: [docs/INSTALL-macOS.md](docs/INSTALL-macOS.md).

## Commands

Run `./target/release/s247`:

- `s247 status`: Check configuration, data directory, knowledge base, search index, local Ollama server, and required models (for example `s247 status --json`).
- `s247 config show`: Show effective configuration values and their sources.
- `s247 update`: Crawl and refresh approved Site24x7 documentation (for example `s247 update --max-pages 50 --verbose`).
- `s247 docs list`: List locally stored documentation pages (for example `s247 docs list --status active --limit 20`).
- `s247 docs show <id>`: Show one stored document (for example `s247 docs show 1`).
- `s247 index`: Generate embeddings for indexed documentation chunks (for example `s247 index --dry-run`).
- `s247 search "<query>"`: Search indexed documentation semantically (for example `s247 search "alert settings" --top-k 5`).
- `s247 ask "<question>"`: Answer a question grounded in indexed documentation (for example `s247 ask "How do I configure alert settings?"`).
- `s247 explain "<topic>"`: Explain a Site24x7 feature from indexed documentation (for example `s247 explain "server monitoring"`).
- `s247 chat`: Start a stateless interactive documentation chat session (for example `s247 chat`).

## Typical first run

```bash
ollama pull nomic-embed-text
ollama pull llama3.2
s247 status
s247 update
s247 index
s247 ask "How do I add a website monitor?"
```

Global flags work before or after any subcommand: `--json`, `-v`/`--verbose`, `-q`/`--quiet`, `--config <FILE>`, `--data-dir <DIR>`, and `--ollama-url <URL>`.

## Configuration

`s247` reads an optional TOML file (`config.toml`), layering defaults, config file, `S247_*` environment variables, and CLI flags. Pass `--config <FILE>` to require a specific file.

Default config file locations:

- macOS: `~/Library/Application Support/s247/config.toml`
- Linux: `$XDG_CONFIG_HOME/s247/config.toml` (defaults to `~/.config/s247/config.toml`)
- Windows: `%APPDATA%\s247\config\config.toml`

Environment variables (empty values count as unset):

- `S247_CONFIG_DIR`: Override the directory containing `config.toml`.
- `S247_DATA_DIR`: Override the data directory where `s247.db` lives (`paths.data_dir`).
- `S247_OLLAMA_URL`: Override the loopback Ollama base URL (`ollama.base_url`).
- `S247_EMBEDDING_MODEL`: Override the embedding model (`ollama.embedding_model`).
- `S247_CHAT_MODEL`: Override the chat model (`ollama.chat_model`).
- `S247_LOG`: Override log filtering using `EnvFilter` syntax (for example `s247=debug`).
