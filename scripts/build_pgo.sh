#!/usr/bin/env bash
set -euo pipefail

ROOT="/Users/austincelestia/Desktop/site24X7CLI"
cd "$ROOT"

TARGET_HOST=$(rustc -vV | awk '/host:/ {print $2}')
SYSROOT=$(rustc --print sysroot)
PROFDATA="$SYSROOT/lib/rustlib/$TARGET_HOST/bin/llvm-profdata"

if ! command -v llvm-profdata >/dev/null 2>&1 && [[ -x "$PROFDATA" ]]; then
  LLVM_PROFDATA="$PROFDATA"
elif command -v llvm-profdata >/dev/null 2>&1; then
  LLVM_PROFDATA=$(command -v llvm-profdata)
else
  LLVM_PROFDATA=""
fi

if [[ -z "$LLVM_PROFDATA" ]] || ! rustup component list --installed | grep -q "llvm-tools"; then
  echo "INFO: llvm-tools / llvm-profdata not installed; falling back to native release build."
  echo "      (To enable 3-step PGO later: rustup component add llvm-tools)"
  RUSTFLAGS="-C target-cpu=native" cargo build --release
  RUSTFLAGS="-C target-cpu=native" cargo install --path "$ROOT" --force
  exit 0
fi

PROF_DIR=$(mktemp -d "${TMPDIR:-/tmp}/s247-pgo.XXXXXX")
trap 'rm -rf "$PROF_DIR"' EXIT

echo "=== [1/3] Building PGO-instrumented release binary ==="
RUSTFLAGS="-Cprofile-generate=$PROF_DIR -C target-cpu=native" cargo build --release
BIN="$ROOT/target/release/s247"

echo "=== [2/3] Running offline PGO training workload ==="
"$BIN" --help >/dev/null
"$BIN" --version >/dev/null
"$BIN" ops domains --format json >/dev/null
"$BIN" ops list --domain network --limit 50 --format json >/dev/null
"$BIN" ops search suspend --format json >/dev/null
"$BIN" ops describe network.device_list.list --format json >/dev/null
"$BIN" dashboard overview --mock >/dev/null
"$BIN" dashboard overview --mock --format json >/dev/null
"$BIN" monitors list --mock --sort response_time --desc --format json >/dev/null
"$BIN" monitors list --mock --format csv >/dev/null
"$BIN" events list --mock --limit 25 --format json >/dev/null
"$BIN" rca full --mock --monitor mon-103 --days 30 --format json >/dev/null
"$BIN" security posture --mock --format json >/dev/null

python3 - "$BIN" <<'PY' >/dev/null
import json, subprocess, sys
msgs = [
    {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "pgo", "version": "1.0"}}},
    {"jsonrpc": "2.0", "method": "notifications/initialized"},
    {"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}},
    {"jsonrpc": "2.0", "id": 3, "method": "prompts/list", "params": {}},
    {"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "get_triage_snapshot", "arguments": {"limit": 10}}},
    {"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "run_full_rca", "arguments": {"monitor_id": "mon-103"}}},
    {"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "discover_site24x7_apis", "arguments": {"domain": "network", "limit": 20}}},
]
subprocess.run([sys.argv[1], "mcp", "--mock"], input="\n".join(json.dumps(m) for m in msgs) + "\n", text=True, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
PY

echo "=== [3/3] Merging PGO profile and compiling final optimized binary ==="
"$LLVM_PROFDATA" merge -o "$PROF_DIR/merged.profdata" "$PROF_DIR"/*.profraw
RUSTFLAGS="-Cprofile-use=$PROF_DIR/merged.profdata -C target-cpu=native" cargo build --release
RUSTFLAGS="-Cprofile-use=$PROF_DIR/merged.profdata -C target-cpu=native" cargo install --path "$ROOT" --force
echo "PGO native release build installed cleanly to $(command -v s247)"
