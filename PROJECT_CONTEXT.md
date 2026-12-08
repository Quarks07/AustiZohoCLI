# Project context

S247 (`s247`) is a local-first CLI that crawls the Site24x7 help docs, indexes them in SQLite with local Ollama embeddings, and answers questions with cited sources. The full spec is [docs/SPEC.md](docs/SPEC.md).

## Authoritative documents and source

| Concern | Owner |
|---|---|
| Product goals (user's brief) | [docs/PRODUCT_BRIEF.md](docs/PRODUCT_BRIEF.md) |
| Product behavior, architecture, milestones | [docs/SPEC.md](docs/SPEC.md) |
| Dependencies and lint policy | `Cargo.toml`, `clippy.toml`, `rust-toolchain.toml` |
| Portability guards | `tests/portability.rs` |
| CI | `.github/workflows/ci.yml` |

Verification after every milestone (all must pass, with real output reported):

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
cargo build --release
./target/release/s247 --version   # plus smoke runs of the commands the milestone touched
```

## Standing rules from the user

| Rule (in the user's words) | Applies to | Date | How to tell it is followed |
|---|---|---|---|
| Must remain 100% portable to macOS Apple Silicon: `rustls` (no OpenSSL), `rusqlite` `bundled`, `directories` for paths with `S247_DATA_DIR` / `S247_CONFIG_DIR` overrides | All code | 2026-12-08 | `tests/portability.rs` passes; macOS CI job green |
| Never have two files or fixtures that differ only by capital letters | Repo and tests | 2026-12-08 | `no_two_paths_differ_only_by_case` test |
| Crawl scope is strictly `https://www.site24x7.com/help/` only; no regional domains (`.eu`, `.in`, ...) | Crawler defaults | 2026-12-08 | Scope tests; default config |
| Local AI only, loopback Ollama only; never pull models without asking | Ollama clients | 2026-12-08 | Loopback/no-proxy tests |
| Main goal: it must work on the Apple Silicon Mac, with every CLI command and local Ollama answers. The StrangeQuarks07 Ollama setup is only for temporary testing | Whole project | 2026-12-08 | macOS CI green; Mac install guide; all commands work against local Ollama |
| Do not install Ollama or run an Ollama container on quarks07 (the NAS); GPU Ollama runs on StrangeQuarks07 and is tunneled to the NAS at `127.0.0.1:11434` | Dev environment | 2026-12-08 | No Ollama on the NAS |
| Default LLM in config is `llama3.2` (Mac target); dev testing uses `qwen3.5:4b` and `llama3.2` on StrangeQuarks07 | Config defaults, local dev config | 2026-12-08 | `s247 config show` |
| Linux CI on every push; macOS (`macos-latest`) CI only on `workflow_dispatch`, release tags, or PRs to `main`, with `Swatinem/rust-cache` | CI | 2026-12-08 | `.github/workflows/ci.yml` triggers |
| Cargo builds on the NAS limited to 4 parallel jobs | NAS builds | 2026-12-08 | `~/.cargo/config.toml` `[build] jobs = 4` |
| `update`/`index` lock is an OS-level advisory file lock (no stale lock after crash/SIGKILL) | Storage/crawler | 2026-12-08 | Lock test that kills a holder |
| Embedding input (prefix + title + section path + `max_chars` chunk) must fit `nomic-embed-text`'s context even for token-dense code/URL chunks, with `truncate: false` | Embeddings | 2026-12-08 | Token-budget tests |
| Chat client disables thinking where supported and ignores `thinking` fields so answers stream cleanly | M4 chat client | 2026-12-08 | Stub-stream test with thinking fields |
| Stop Tailscale; the PC and NAS connect over the local network | Dev environment | 2026-12-08 | Hosts-file LAN mappings on both machines; T3 link reachable |
| Build milestones with the Hymenter skill, one milestone at a time, stopping after each to report | Workflow | 2026-12-08 | Milestone reports |

## Dev environment (verified 2026-12-08)

- quarks-nas (`192.168.1.69`): Rust 1.100.1, builds and tests. No Ollama.
- StrangeQuarks07 (`192.168.1.3`, RTX 4060 Laptop 8 GB): Ollama 0.40.21 on `127.0.0.1:11434` with `OLLAMA_MAX_LOADED_MODELS=2`. Models: `nomic-embed-text` (768 dims), `qwen3.5:4b`, `llama3.2`. All of them ran at 100% GPU. The tray app fails to start, so the server runs as `ollama.exe serve`. It does not start on boot yet.
- Tunnel (PowerShell on StrangeQuarks07). It makes the PC's Ollama appear on the NAS at `127.0.0.1:11434`:

  ```powershell
  Start-Process -WindowStyle Hidden -FilePath ssh -ArgumentList '-N','-o','BatchMode=yes','-o','ExitOnForwardFailure=yes','-o','ServerAliveInterval=30','-o','ServerAliveCountMax=3','-R','127.0.0.1:11434:127.0.0.1:11434','quarks07@192.168.1.69'
  ```

  Check from the NAS: `curl -s http://127.0.0.1:11434/api/tags`.
- The machines link over the home LAN, not Tailscale. Each machine's hosts file maps the other's `*.tail4b8621.ts.net` name to its LAN IP.

## Implementation choices and open decisions

- M0 keeps `directories`, `reqwest`, and `rusqlite` in `[dev-dependencies]` (used only by the portability tests). Each moves to `[dependencies]` with the same features in the milestone that first uses it.
- reqwest 0.13 `rustls` feature uses the aws-lc-rs provider and the OS certificate verifier. `system-proxy` is off.
