# Install S247 on an Apple Silicon Mac

These steps build `s247` from source and connect it to Ollama on the same Mac. Nothing is sent to an outside AI service.

## 1. Install the tools

1. Install the Xcode Command Line Tools:
   ```bash
   xcode-select --install
   ```
2. Install Rust with rustup (https://rustup.rs):
   ```bash
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   ```
   The repo pins the exact Rust version in `rust-toolchain.toml`, so the first build downloads it automatically.
3. Install Ollama, either with `brew install ollama` or from https://ollama.com/download/mac.

## 2. Build s247

```bash
git clone https://github.com/Quarks07/AustiZohoCLI.git
cd AustiZohoCLI
cargo build --release
```

The binary is `target/release/s247`. Check that it is a native Apple Silicon build:

```bash
file target/release/s247        # expect: Mach-O 64-bit executable arm64
```

To run it from anywhere, copy it onto your PATH:

```bash
mkdir -p ~/.local/bin
cp target/release/s247 ~/.local/bin/
# add ~/.local/bin to PATH in ~/.zshrc if it is not there yet
```

## 3. Start Ollama and get the models

Start the Ollama app, or run `ollama serve` in its own terminal. Then pull the two models:

```bash
ollama pull nomic-embed-text
ollama pull llama3.2
```

`s247` never downloads models by itself.

## 4. First run

```bash
s247 status                 # should end with "Ready: yes"; otherwise it prints the fix
s247 update                 # downloads up to 500 help pages, about 1 page per second
s247 index                  # embeds the pages with nomic-embed-text
s247 ask "How do I add a website monitor?"
```

Run `s247 update` and then `s247 index` again whenever you want fresh docs. Both commands only redo the pages and chunks that changed.

## Where things are stored

- Data (database): `~/Library/Application Support/s247/s247.db`
- Config (optional): `~/Library/Application Support/s247/config.toml`

Set `S247_DATA_DIR` or `S247_CONFIG_DIR` to use other folders.

## Troubleshooting

- **`Ollama server UNAVAILABLE`**: start Ollama (`ollama serve`) and run `s247 status` again.
- **`model not installed`**: run the `ollama pull ...` command that `s247 status` prints.
- **`another s247 update or index is already running`**: wait for the other run to finish. If a run crashed, the lock frees itself.
- **Answers say the docs don't cover it**: run `s247 search "<your words>"` to see what the docs contain, and try the words the docs use.
