# `s247` — Site24x7 CLI & Local Stdio MCP Server

`s247` is a dual-mode native Rust binary that operates both as a fast terminal CLI for Site24x7 and as a local `stdio` Model Context Protocol (MCP) server (`s247 mcp`) for AI assistants such as Claude Code.

---

## Overview & Architecture

Both modes share a single typed Rust core (`src/api/` and `src/auth/`), so live Site24x7 API v2.0 responses and offline `--mock` fixtures flow through the exact same `serde` models, status/period translators, deterministic math (`p50`/`p95`/`p99`/mean + SLA margins), and filtering/sorting/pagination engine:

```text
           ┌───────────────────────────────────┐
           │        s247 Binary (Rust)         │
           └─────────────────┬─────────────────┘
             ┌───────────────┴───────────────┐
             ▼                               ▼
   Terminal CLI (`src/cli/`)       MCP Server (`src/mcp/`)
   table | json | csv              rmcp stdio JSON-RPC (29 tools, 33 prompts)
             └───────────────┬───────────────┘
                             ▼
               Site24x7Service (`src/api/`)
        Live HTTP (Zoho OAuth 2.0) | Offline --mock
```

### Site24x7 Capability Mapping (Full 884-Operation OpenAPI Coverage)

| Site24x7 Area | CLI Commands | MCP Tools |
| --- | --- | --- |
| **Monitors & Lifecycle** (`#/home/monitors`) | `s247 monitors list`, `get`, `groups`, `suspend`, `activate`, `poll-now` | `list_monitors`, `get_monitor`, `list_monitor_groups` |
| **Dashboards** (`#/home/dashboards`) | `s247 dashboard overview`, `noc`, `by-group`, `by-type` | `get_dashboard_overview`, `get_triage_snapshot` |
| **Events** (`#/events`) | `s247 events list`, `alarms`, `outages` | `list_events`, `get_monitor_timeline` |
| **Reports** (`#/reports/`) | `s247 reports availability`, `performance`, `summary`, `outages`, `logs`, `top-n`, `bottom-n`, `trend`, `busy-hours`, `sla`, `fleet-counts` | `get_availability_report`, `get_performance_report`, `get_summary_report`, `get_outages_report`, `get_poll_logs`, `get_performance_rankings`, `get_sla_executive_report` |
| **AIOps RCA, Problems & Anomalies** | `s247 rca deps`, `outages`, `alerting`, `activity`, `maintenance`, `automation`, `native`, `full`; `s247 problems list`, `get`; `s247 anomalies list`, `count`, `settings` | `get_dependency_impact`, `analyze_outage_patterns`, `audit_alerting_config`, `analyze_activity_changes`, `audit_maintenance`, `audit_it_automations`, `preview_it_automation`, `apply_it_automation`, `run_full_rca`, `inspect_problems`, `get_anomaly_insights` |
| **Security & Org** | `s247 security posture`, `ssl`, `defacement`, `rbl`, `brand`; `s247 org tags`, `rules`, `users`, `dashboards`, `context` | `get_security_posture`, `get_org_context` |
| **884-Op Catalog & 13 Domain Shortcuts** | `s247 ops domains\|list\|search\|describe\|run`; `s247 servers\|cloud\|network\|ncm\|netflow\|ipam\|rum\|apm\|applogs\|pollers\|tickets\|msp\|bu` (`list`, `list-ops`, `run`) | `discover_site24x7_apis`, `execute_site24x7_api` |
| **Authentication & MCP** | `s247 auth login`, `status`, `verify`, `refresh`, `logout`, `s247 mcp [--modules ...]` | — |

---

## Installation

Requires Rust **1.88+**.

```bash
# Build the optimized release binary (opt-level="s", fat LTO, mimalloc, RELR on Linux GNU)
cargo build --release

# Or build with 3-step LLVM PGO (optional: pass --install to install to PATH)
./scripts/build_pgo.sh

# Or install directly onto your PATH (~/.cargo/bin/s247)
RUSTFLAGS="-C target-cpu=native" cargo install --path . --force
```

The compiled release binary is written to `./target/release/s247`.

---

## Performance & Memory Optimizations

`s247` is tuned for minimal memory footprint and high throughput while keeping all CLI and MCP outputs byte-identical:

- **Binary & allocator floor:** `opt-level = "s"`, `fat` LTO, `rustls` with `ring` (replacing `aws-lc-rs`), trimmed crate default features, Linux GNU RELR relocations, `mimalloc` `no_thp` with low-arena settings, lazy tracing `EnvFilter`, and `ManuallyDrop` teardown skip on one-shot CLI commands.
- **Static catalog & single-pass parsing:** `build.rs` compiles `assets/api_catalog.json.gz` into `&'static` tables (`0` runtime gzip/JSON decode); `parse_envelope` unwraps success payloads in one pass; `RawMonitorConfig` deserializes directly without serde `Content` buffering; `RawCurrentStatusMonitor.extra` discards unread fields via `IgnoredFields`.
- **Shared caches & linear hot paths:** `Arc`-shared TTL caches, `Weak`-keyed enriched fleet memoization, single-pass group/event indexes, allocation-free case-insensitive comparisons/search scoring, `select_nth_unstable_by` top-k window selection, and cached MCP tool/prompt lists.

Measured on Linux x86_64 against upstream `6450e4a` (956/956 output-contract artifacts byte-identical): binary size `17.94 MB -> 10.82 MB` (`-39.7%`), peak RSS `-50%` to `-72%` on small commands, and at 20,000 monitors `mcp_30_calls` improves **13.2x** (`5,592.7 -> 424.2 ms`) with **-78.7% peak RSS** (`606 MB -> 129 MB`).

See [AGENTS.md](AGENTS.md), [PROJECT_CONTEXT.md](PROJECT_CONTEXT.md), and [BENCHMARK_REPORT.md](BENCHMARK_REPORT.md) for the full optimization inventory, invariants, and benchmark tables.

---

## Zoho OAuth 2.0 Setup Guide

Site24x7 uses Zoho OAuth 2.0. To connect your live account:

1. Open the **Zoho API Console** for your region:
   - US / Global (`.com`): `https://api-console.zoho.com`
   - India (`.in`): `https://api-console.zoho.in`
   - Europe (`.eu`): `https://api-console.zoho.eu`
   - Australia (`.com.au`): `https://api-console.zoho.com.au`
   - Japan (`.jp`): `https://api-console.zoho.jp`
   - China (`.com.cn`): `https://api-console.zoho.com.cn`
2. Click **Add Client** -> choose **Server-based Applications**.
3. Set the **Authorized Redirect URI** to:
   ```text
   http://127.0.0.1:8787/callback
   ```
4. Copy your **Client ID** and **Client Secret**.
5. Authenticate from your terminal (adjust `--dc` if your account is not in `com`; add `--write` if you plan to create/map IT Automations):
   ```bash
   s247 auth login \
     --client-id "1000.YOUR_CLIENT_ID" \
     --client-secret "YOUR_CLIENT_SECRET" \
     --dc com
   ```
   This saves your client config to your OS config directory (`0600` permissions on Unix; see [`config.toml.example`](config.toml.example)), opens your browser for Zoho consent with read-only scopes:
   - `Site24x7.Admin.Read`
   - `Site24x7.Reports.Read`
   - `Site24x7.Operations.Read`

   (or extended write scopes when `--write` is passed), and stores your OAuth tokens in your OS keychain (with automatic `0600` `tokens.json` fallback on headless systems).

### Auth Management & Safeguards

```bash
s247 auth status                # Inspect DC, masked client ID, token backend, and TTL
s247 auth verify                # Probe GET /api/current_status to confirm live connectivity
s247 auth status --check        # Show auth status and verify live connectivity
s247 auth status --format json  # Machine-readable auth status
s247 auth refresh               # Force-refresh the access token
s247 auth logout                # Remove stored tokens from keyring & fallback file
```

- **CLI vs. MCP auth behavior:** Running a live CLI command automatically starts the browser OAuth flow if no valid token exists (`interactive = true`). Running `s247 mcp` never opens a browser or blocks waiting for login (`interactive = false`)—if unauthenticated, MCP tools return an actionable error instructing you to run `s247 auth login`.
- **Resilience & Quota Protection:** Zoho limits accounts to 20 refresh tokens and 10 active access tokens per refresh token. `s247` uses single-flight access-token refresh on expiry/HTTP 401, honors HTTP 429 `Retry-After` backoff, retries idempotent `GET` calls cleanly, and caches hot `/current_status` and `/monitor_groups` responses (45s in-memory + 30s local disk cache unless `--refresh` is set).

---

## Offline Testing (`--mock`)

Explore every CLI command and MCP tool immediately without Zoho credentials using `--mock` (or `S247_MOCK=1`):

```bash
s247 dashboard overview --mock
s247 monitors list --mock --sort response_time --desc
s247 events list --mock --page 1 --limit 25 --sort time --desc
s247 reports availability --mock --group grp_prod_web --period 7d
s247 rca full --mock --monitor mon-103 --days 30
```

Mock fixtures include 12 monitors (`7 Up`, `2 Down`, `1 Trouble`, `1 Critical`, `1 Maintenance`) across 4 groups (`grp_prod_web`, `grp_core_api`, `grp_db_cache`, `grp_edge_cert`) and 6 monitor types (`URL`, `RESTAPI`, `SERVER`, `SSL_CERT`, `DNS`, `PORT`).

---

## CLI Command Cheat Sheet

### Global Flags (usable before or after subcommands)

| Flag | Default | Description |
| --- | --- | --- |
| `--format <table\|json\|csv>` | `table` | Output format (`json` emits compact JSON when piped unless `--pretty` is set) |
| `--sort <COLUMN>` | command default | Sort column name |
| `--desc` | `false` | Sort in descending order |
| `--columns <COL1,COL2,...>` | command default | Project specific columns (supports aliases like `rt`, `id`) |
| `--page <N>` | `1` | 1-indexed page number (`>= 1`) |
| `--limit <N>` | `25` | Items per page (`>= 1`) |
| `--dc <com\|in\|eu\|au\|jp\|cn>` | `com` | Data center override (`S247_DC`) |
| `--mock` | `false` | Use offline mock fixtures (`S247_MOCK`) |
| `--refresh` | `false` | Bypass local/in-memory API caches for fresh live data |
| `--zaaid <ID>` | none | Optional Zoho Account/Customer ID (`zaaid` header) for MSP / BU scoping (`S247_ZAAID`) |
| `--pretty` | `false` | Force pretty-printed JSON output even when `stdout` is piped |
| `-v`, `--verbose` | `false` | Debug logging to `stderr` |

### Examples

```bash
# Monitors: filter failing monitors, project columns, export CSV, or fetch config only
s247 monitors list --mock --status down,trouble --columns name,status,rt --format csv
s247 monitors list --config-only --format json

# Monitors: inspect full configuration + live state by ID or name
s247 monitors get "Payments Gateway API" --mock
s247 monitors groups --mock

# Dashboards: executive overview (with p50/p95/p99 & outliers), NOC view, group/type rollups
s247 dashboard overview --mock
s247 dashboard noc --mock --only-issues
s247 dashboard by-group --mock --sort down --desc
s247 dashboard by-type --mock

# Events, active alarms, and outages
s247 events list --mock --severity down,critical --period 24h --page 1 --limit 25
s247 events alarms --mock
s247 events outages --mock --period 7d

# Reports: availability (with SLA target), performance, summary, outages, and poll logs
s247 reports availability --mock --group grp_core_api --period 7d
s247 reports performance --mock --monitor mon-103 --attribute response_time --period 24h
s247 reports summary --mock --monitor mon-101 --period 24h --format json
s247 reports outages --mock --monitor mon-103 --period 30d
s247 reports logs --mock --monitor mon-103 --limit 10

# AIOps Root Cause Analysis (RCA)
s247 rca deps --mock --monitor mon-103
s247 rca outages --mock --monitor mon-103 --days 30
s247 rca alerting --mock --days 30
s247 rca activity --mock --monitor mon-103 --hours 24
s247 rca maintenance --mock --days 30
s247 rca automation audit --mock --monitor mon-103
s247 rca full --mock --monitor mon-103 --days 30 --hours 24

# Dry-run vs confirmed IT Automation create/reuse/delete
s247 rca automation apply --mock --mode create --monitors mon-103 --name hook-1 --action-type webhook --config '{"action_url":"https://example.invalid"}'
s247 rca automation apply --mock --mode create --monitors mon-103 --name hook-1 --action-type webhook --config '{"action_url":"https://example.invalid"}' --confirm

# Piping JSON to jq or truncating safely with head
s247 monitors list --mock --format json | jq '.items[] | select(.status == "Down") | .name'
s247 events list --mock | head -n 5

# 884-Operation Catalog, Domain Shortcuts & Account Compatibility Alerts
s247 ops domains
s247 ops search suspend
s247 ops describe network.device_list.list
s247 network list --mock
s247 msp list --zaaid 123456789 --format json      # Shows PORTAL_TYPE_UNSUPPORTED on non-MSP portals
s247 monitors suspend mon-103 --mock              # Dry-run preview
s247 monitors suspend mon-103 --mock --confirm    # Explicit write confirmation
```

---

## Connecting to Claude Code (MCP Server)

`s247 mcp` speaks newline-delimited JSON-RPC 2.0 over `stdin`/`stdout` with all logs isolated to `stderr`.

### 1. Register Live Server

```bash
claude mcp add --transport stdio s247 -- /absolute/path/to/s247 mcp
```

### 2. Register Offline Demo Server (`--mock`)

```bash
claude mcp add --transport stdio s247-demo -- /absolute/path/to/s247 mcp --mock
```

### 3. Project-Scoped `.mcp.json`

Copy [`.mcp.json.example`](.mcp.json.example) to `.mcp.json` in your repository root:

```json
{
  "mcpServers": {
    "s247": {
      "command": "s247",
      "args": ["mcp"],
      "env": {
        "S247_DC": "com"
      }
    }
  }
}
```

### 4. Claude Code Slash-Command Skills (33 Prompts)

33 pre-built Claude Code skills are checked into `.claude/skills/s247-*/SKILL.md` and mirrored as native MCP prompts on `s247 mcp` (use `--modules core,aiops,security,reports,org,ops` to filter exposed MCP tool modules):

- **Dashboards:** `/s247-overview`, `/s247-triage`, `/s247-noc`, `/s247-groups`, `/s247-types`
- **Monitors:** `/s247-monitors`, `/s247-down`, `/s247-slow`, `/s247-monitor`
- **Events:** `/s247-events`, `/s247-alarms`, `/s247-outages`, `/s247-timeline`
- **Reports:** `/s247-availability`, `/s247-sla`, `/s247-sla-exec`, `/s247-performance`, `/s247-rankings`, `/s247-summary`, `/s247-logs`
- **AIOps RCA, Problems, Anomalies, Security, Org, 884-Op Explorer & Help:** `/s247-problems`, `/s247-anomalies`, `/s247-security`, `/s247-org`, `/s247-rca`, `/s247-deps`, `/s247-outage-patterns`, `/s247-alert-audit`, `/s247-activity`, `/s247-maint-audit`, `/s247-automation`, `/s247-api-explorer`, `/s247-help`

---

## Testing, QA & Benchmarks

```bash
# Unit + compiled-binary E2E CLI & MCP integration tests
cargo test

# Live read-only QA across CLI domains (add --include-write-test to verify create/map/delete)
./scripts/live_qa.sh

# Full 5-pillar MCP & CLI protocol, accuracy, edge-case & security validation -> VALIDATION_REPORT.md
./scripts/validate_all.py

# Head-to-head MCP benchmark (s247 vs $ZOHO_MCP_URL) -> BENCHMARK_REPORT.md
./scripts/benchmark_mcp.py --runs 3

# Binary size, RSS memory, startup & CLI latency benchmark
./scripts/benchmark_cli.sh --runs 5

# Byte-exact output contract & offline resource benchmark
python3 scripts/output_contract.py bench target/release/s247 --runs 30
```
