<img src="assets/icon.svg" width="64" height="64" alt="">

# S247

`s247` is a local-first command-line tool that answers questions about the Site24x7 help documentation. It crawls the docs, stores them in SQLite, and uses a local Ollama server for embeddings and answers. Nothing is sent to an outside AI service.

Status: early development (milestone M0). See [docs/SPEC.md](docs/SPEC.md).

## Build

```bash
cargo build --release
./target/release/s247 --help
```

Linux needs `build-essential`; macOS needs the Xcode Command Line Tools. No OpenSSL is required.
