#!/usr/bin/env python3
"""Byte-exact output contract and resource benchmark for the s247 binary.

Python 3.9+ stdlib only. Runs offline: every case uses --mock, the embedded
catalog, help text, or local error paths, so it needs no Site24x7 account.

Usage:
  output_contract.py capture <bin> <dir>          Record stdout/stderr/exit for every case.
  output_contract.py compare <bin> <dir>          Re-run every case and diff against <dir>.
  output_contract.py bench <bin> [--runs N] [--json FILE]
                                                   Median wall time and peak RSS per bench case.

Each case runs with HOME/XDG dirs pointed at a fresh empty temp dir, so no real
config, token, or cache file is read. TMPDIR is also private, so a running
daemon socket is never picked up.

Windows: tty cases are skipped (no pty), APPDATA/LOCALAPPDATA are redirected,
and peak RSS is the process PeakWorkingSetSize. Goldens are per-OS: capture on
the same OS you compare on.
"""
from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import statistics
import struct
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Dict, List, Optional, Tuple

MON = "mon-103"
MON2 = "mon-101"
GRP = "grp_prod_web"
FORMATS = ["table", "json", "csv"]

# ---------------------------------------------------------------- CLI cases
# Each entry: (case name, argv list). Formats are expanded below where useful.

BASE_MOCK: List[List[str]] = [
    ["dashboard", "overview"],
    ["dashboard", "noc"],
    ["dashboard", "noc", "--only-issues"],
    ["dashboard", "by-group"],
    ["dashboard", "by-type"],
    ["monitors", "list"],
    ["monitors", "list", "--status", "down,trouble"],
    ["monitors", "list", "--sort", "response_time", "--desc"],
    ["monitors", "list", "--columns", "name,status,rt"],
    ["monitors", "list", "--page", "2", "--limit", "5"],
    ["monitors", "get", MON],
    ["monitors", "get", "Payments Gateway API"],
    ["monitors", "groups"],
    ["monitors", "suspend", MON],
    ["monitors", "activate", MON],
    ["monitors", "poll-now", MON],
    ["events", "list"],
    ["events", "list", "--severity", "down,critical", "--period", "24h"],
    ["events", "list", "--sort", "time", "--desc", "--limit", "5"],
    ["events", "alarms"],
    ["events", "outages"],
    ["events", "outages", "--period", "7d"],
    ["reports", "availability", "--monitor", MON],
    ["reports", "availability", "--group", GRP, "--period", "7d"],
    ["reports", "performance", "--monitor", MON, "--attribute", "response_time", "--period", "24h"],
    ["reports", "performance", "--group", GRP],
    ["reports", "summary", "--monitor", MON2, "--period", "24h"],
    ["reports", "outages", "--monitor", MON, "--period", "30d"],
    ["reports", "logs", "--monitor", MON, "--limit", "10"],
    ["reports", "top-n"],
    ["reports", "bottom-n"],
    ["reports", "trend", "--monitor", MON],
    ["reports", "busy-hours", "--monitor", MON],
    ["reports", "sla"],
    ["reports", "fleet-counts"],
    ["rca", "deps", "--monitor", MON],
    ["rca", "outages", "--monitor", MON, "--days", "30"],
    ["rca", "alerting", "--days", "30"],
    ["rca", "activity", "--monitor", MON, "--hours", "24"],
    ["rca", "maintenance", "--days", "30"],
    ["rca", "automation", "audit", "--monitor", MON],
    ["rca", "automation", "logs"],
    ["rca", "native", "--monitor", MON],
    ["rca", "full", "--monitor", MON, "--days", "30", "--hours", "24"],
    ["problems", "list"],
    ["anomalies", "list"],
    ["anomalies", "count"],
    ["anomalies", "settings"],
    ["security", "posture"],
    ["security", "ssl"],
    ["security", "defacement"],
    ["security", "rbl"],
    ["security", "brand"],
    ["org", "tags"],
    ["org", "rules"],
    ["org", "users"],
    ["org", "dashboards"],
    ["org", "context"],
    ["network", "list"],
    ["servers", "list"],
    ["cloud", "list"],
    ["msp", "list"],
    ["bu", "list"],
]

OFFLINE: List[List[str]] = [
    ["ops", "domains"],
    ["ops", "list"],
    ["ops", "list", "--domain", "network", "--limit", "50"],
    ["ops", "list", "--writes-only"],
    ["ops", "search", "suspend"],
    ["ops", "search", "monitor", "--domain", "core"],
    ["ops", "describe", "network.device_list.list"],
    ["ops", "describe", "does.not.exist"],
    ["network", "list-ops"],
    ["tickets", "list-ops"],
    ["ops", "search", "Monitor STATUS", "--domain", "CORE"],
    ["ops", "search", "café ü"],
    ["ops", "list", "--domain", "crud", "--method", "post", "--page", "2", "--limit", "3"],
    ["ops", "list", "--reads-only", "--page", "999"],
    ["ops", "describe", "NETWORK.DEVICE_LIST.LIST"],
    ["ops", "domains", "--page", "2", "--limit", "5"],
    ["ops", "list", "--domain", "network", "--columns", "id,scopes,write", "--limit", "3"],
]

SINGLE: List[Tuple[str, List[str]]] = [
    ("help", ["--help"]),
    ("help-short", ["-h"]),
    ("version", ["--version"]),
    ("no-args", []),
    ("bad-flag", ["--nope"]),
    ("bad-format", ["--format", "xml", "monitors", "list", "--mock"]),
    ("bad-page", ["--page", "0", "monitors", "list", "--mock"]),
    ("bad-column", ["monitors", "list", "--mock", "--columns", "nope"]),
    ("missing-arg", ["reports", "summary", "--mock"]),
    ("unknown-monitor", ["monitors", "get", "mon-999", "--mock"]),
    ("pretty-json", ["--pretty", "--format", "json", "dashboard", "overview", "--mock"]),
    ("auth-status", ["auth", "status"]),
    ("auth-status-json", ["auth", "status", "--format", "json"]),
    ("daemon-status", ["daemon", "status"]),
    ("ops-run-dry", ["ops", "run", "core.monitors.suspend", "--path", "monitor_id=mon-103"]),
    ("rca-apply-dry", ["rca", "automation", "apply", "--mock", "--mode", "create", "--monitors", MON,
                       "--name", "hook-1", "--action-type", "webhook",
                       "--config", '{"action_url":"https://example.invalid"}']),
]

HELP_PATHS: List[List[str]] = [
    ["auth"], ["monitors"], ["monitors", "list"], ["dashboard"], ["events"], ["reports"],
    ["reports", "availability"], ["rca"], ["rca", "full"], ["rca", "automation"], ["problems"],
    ["anomalies"], ["security"], ["org"], ["ops"], ["ops", "run"], ["network"], ["msp"], ["mcp"],
    ["daemon"],
]

TTY_CASES: List[List[str]] = [
    ["dashboard", "overview", "--mock"],
    ["monitors", "list", "--mock"],
    ["rca", "full", "--mock", "--monitor", MON],
    ["ops", "list", "--domain", "network"],
    ["--help"],
]


def cli_cases() -> List[Tuple[str, List[str], bool]]:
    """Returns (name, argv, use_tty)."""
    out: List[Tuple[str, List[str], bool]] = []
    for argv in BASE_MOCK:
        for fmt in FORMATS:
            out.append((f"mock/{'_'.join(argv)}.{fmt}", argv + ["--mock", "--format", fmt], False))
    for argv in OFFLINE:
        for fmt in FORMATS:
            out.append((f"offline/{'_'.join(argv)}.{fmt}", argv + ["--format", fmt], False))
    for name, argv in SINGLE:
        out.append((f"single/{name}", argv, False))
    for path in HELP_PATHS:
        out.append((f"help/{'_'.join(path)}", path + ["--help"], False))
    for argv in TTY_CASES if os.name != "nt" else []:
        out.append((f"tty/{'_'.join(a.strip('-') for a in argv)}", argv, True))
    # Windows and macOS file systems ignore case: give case-only twins a distinct name.
    seen: Dict[str, int] = {}
    unique: List[Tuple[str, List[str], bool]] = []
    for name, argv, tty in out:
        n = seen.get(name.lower(), 0)
        seen[name.lower()] = n + 1
        unique.append((name if n == 0 else f"{name}~{n}", argv, tty))
    return unique


# ---------------------------------------------------------------- MCP cases

MCP_TOOL_CALLS: List[Tuple[str, Dict]] = [
    ("get_triage_snapshot", {}),
    ("get_triage_snapshot", {"limit": 5, "events_limit": 3}),
    ("list_monitors", {}),
    ("list_monitors", {"search": "payments api", "limit": 5}),
    ("list_monitors", {"statuses": ["Down", "Trouble"], "sort_by": "response_time", "desc": True}),
    ("list_monitors", {"offset": 20}),
    ("list_monitor_groups", {}),
    ("get_monitor", {"id_or_name": MON}),
    ("get_monitor", {"id_or_name": "nope-404"}),
    ("get_dashboard_overview", {}),
    ("get_dashboard_overview", {"group_by": "type"}),
    ("list_events", {}),
    ("list_events", {"only_active_alarms": True}),
    ("get_monitor_timeline", {"monitor_id": MON}),
    ("get_availability_report", {"monitor_id": MON}),
    ("get_availability_report", {"group_id": GRP, "sla_target": 99.9}),
    ("get_performance_report", {"monitor_id": MON}),
    ("get_summary_report", {"monitor_id": MON2}),
    ("get_outages_report", {"monitor_id": MON}),
    ("get_poll_logs", {"monitor_id": MON, "limit": 5}),
    ("get_performance_rankings", {}),
    ("get_sla_executive_report", {"group_id": GRP}),
    ("get_dependency_impact", {"monitor_id": MON}),
    ("analyze_outage_patterns", {"monitor_id": MON}),
    ("audit_alerting_config", {}),
    ("analyze_activity_changes", {"monitor_id": MON}),
    ("audit_maintenance", {}),
    ("audit_it_automations", {"monitor_id": MON}),
    ("preview_it_automation", {"mode": "create", "destination_monitor_ids": [MON], "name": "hook-1",
                               "action_type": "webhook", "config": {"action_url": "https://example.invalid"}}),
    ("apply_it_automation", {"mode": "create", "destination_monitor_ids": [MON], "name": "hook-1",
                             "action_type": "webhook", "config": {"action_url": "https://example.invalid"}}),
    ("run_full_rca", {"monitor_id": MON}),
    ("inspect_problems", {}),
    ("get_anomaly_insights", {}),
    ("get_security_posture", {}),
    ("get_org_context", {}),
    ("discover_site24x7_apis", {}),
    ("discover_site24x7_apis", {"domain": "network", "limit": 20}),
    ("discover_site24x7_apis", {"query": "suspend monitor"}),
    ("discover_site24x7_apis", {"domain": "not-a-domain"}),
    ("discover_site24x7_apis", {"operation_id": "network.device_list.list"}),
    ("execute_site24x7_api", {"operation_id": "network.device_list.list"}),
    ("execute_site24x7_api", {"operation_id": "core.monitors.suspend", "path_params": {"monitor_id": MON}}),
    ("no_such_tool", {}),
    # Lenient param parsing and its exact error text.
    ("list_monitors", {"limit": "5"}),
    ("list_monitors", {"limit": -1}),
    ("list_monitors", {"limit": 1.5}),
    ("list_monitors", {"limit": "abc"}),
    ("list_monitors", {"limit": [1]}),
    ("list_monitors", {"statuses": "Down, Trouble"}),
    ("list_monitors", {"statuses": [1]}),
    ("list_monitors", {"statuses": {"a": 1}}),
    ("list_monitors", {"desc": "yes"}),
    ("list_monitors", {"desc": "Maybe"}),
    ("list_monitors", {"desc": 3}),
    ("list_monitors", {"search": 42}),
    ("list_monitors", {"search": [1, 2]}),
    ("list_monitors", {"offset": None, "search": "  "}),
    ("get_availability_report", {"monitor_id": MON, "sla_target": "99.5%"}),
    ("get_availability_report", {"monitor_id": MON, "sla_target": "x"}),
    ("get_availability_report", {"monitor_id": MON, "sla_target": True}),
    ("discover_site24x7_apis", {"domain": "NETWORK"}),
    ("discover_site24x7_apis", {"domain": "Core", "query": "Monitor"}),
    ("discover_site24x7_apis", {"domain": "network", "operation_id": "device_list.list"}),
    ("discover_site24x7_apis", {"domain": "Network", "operation_id": "DEVICE_LIST.LIST"}),
    ("discover_site24x7_apis", {"domain": "core", "method": "post", "limit": 3}),
    ("discover_site24x7_apis", {"limit": 0}),
    ("discover_site24x7_apis", {"limit": 1000, "query": "list"}),
    ("discover_site24x7_apis", {"query": "café mönitor statuses"}),
    ("discover_site24x7_apis", {"query": "!!!"}),
    ("execute_site24x7_api", {"operation_id": "nope.nope"}),
]

MCP_PROMPTS: List[Tuple[str, Dict]] = [
    ("triage", {}), ("down", {}), ("help", {}), ("alarms", {}),
    ("rca", {"monitor_id": MON}), ("monitor", {"id_or_name": MON}),
    ("sla", {"group_id": GRP}), ("availability", {"target_id": MON}),
    ("api-explorer", {"domain": "network"}), ("automation", {"monitor_id": MON}),
    ("monitors", {}), ("overview", {}), ("noc", {}), ("types", {}), ("groups", {}),
    ("security", {}), ("org", {}), ("problems", {}), ("anomalies", {}), ("slow", {}),
    ("events", {}), ("outages", {}), ("rankings", {}), ("sla-exec", {}), ("summary", {"monitor_id": MON}),
    ("timeline", {"id_or_name": MON}), ("logs", {"monitor_id": MON}), ("deps", {"monitor_id": MON}),
    ("activity", {"monitor_id": MON}), ("outage-patterns", {"monitor_id": MON}),
    ("alert-audit", {}), ("maint-audit", {}), ("performance", {"target_id": MON}),
    ("rca", {}),  # missing required arg
]


def mcp_messages() -> List[Dict]:
    msgs: List[Dict] = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize",
         "params": {"protocolVersion": "2024-11-05", "capabilities": {},
                    "clientInfo": {"name": "contract", "version": "1.0"}}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}},
        {"jsonrpc": "2.0", "id": 3, "method": "prompts/list", "params": {}},
        {"jsonrpc": "2.0", "id": 4, "method": "ping"},
        {"jsonrpc": "2.0", "id": 5, "method": "resources/list", "params": {}},
        {"jsonrpc": "2.0", "id": 6, "method": "no/such/method", "params": {}},
    ]
    next_id = 100
    for name, args in MCP_TOOL_CALLS:
        msgs.append({"jsonrpc": "2.0", "id": next_id, "method": "tools/call",
                     "params": {"name": name, "arguments": args}})
        next_id += 1
    next_id = 500
    for name, args in MCP_PROMPTS:
        msgs.append({"jsonrpc": "2.0", "id": next_id, "method": "prompts/get",
                     "params": {"name": name, "arguments": {k: str(v) for k, v in args.items()}}})
        next_id += 1
    return msgs


# ---------------------------------------------------------------- runners

def private_env(tmp: Path) -> Dict[str, str]:
    env = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "SYSTEMROOT": os.environ.get("SYSTEMROOT", ""),
        "APPDATA": str(tmp / "home" / "AppData" / "Roaming"),
        "LOCALAPPDATA": str(tmp / "home" / "AppData" / "Local"),
        "USERPROFILE": str(tmp / "home"),
        "HOME": str(tmp / "home"),
        "XDG_CONFIG_HOME": str(tmp / "home" / ".config"),
        "XDG_CACHE_HOME": str(tmp / "home" / ".cache"),
        "XDG_DATA_HOME": str(tmp / "home" / ".local" / "share"),
        "TMPDIR": str(tmp / "tmp"),
        "LANG": "C.UTF-8",
        "LC_ALL": "C.UTF-8",
        "NO_COLOR": "1",
        "TERM": "dumb",
    }
    for key in ("home", "tmp"):
        (tmp / key).mkdir(parents=True, exist_ok=True)
    if os.name == "nt":
        # Windows known-folder lookup fails unless the AppData folders exist.
        for sub in ("Roaming", "Local"):
            (tmp / "home" / "AppData" / sub).mkdir(parents=True, exist_ok=True)
    return env


def run_pipe(bin_path: str, argv: List[str], env: Dict[str, str], stdin: Optional[bytes] = None) -> Tuple[bytes, bytes, int]:
    proc = subprocess.run([bin_path] + argv, input=stdin if stdin is not None else b"",
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env, timeout=60)
    return proc.stdout, proc.stderr, proc.returncode


def run_tty(bin_path: str, argv: List[str], env: Dict[str, str], cols: int = 120, rows: int = 50) -> Tuple[bytes, bytes, int]:
    import fcntl
    import pty
    import select
    import termios
    env = dict(env, TERM="xterm-256color", COLUMNS=str(cols), LINES=str(rows))
    pid, fd = pty.fork()
    if pid == 0:
        try:
            os.execve(bin_path, [bin_path] + argv, env)
        finally:
            os._exit(127)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
    chunks: List[bytes] = []
    while True:
        try:
            ready, _, _ = select.select([fd], [], [], 30)
            if not ready:
                break
            data = os.read(fd, 65536)
        except OSError:
            break
        if not data:
            break
        chunks.append(data)
    _, status = os.waitpid(pid, 0)
    os.close(fd)
    return b"".join(chunks), b"", os.waitstatus_to_exitcode(status)


def run_mcp(bin_path: str, env: Dict[str, str]) -> Dict[str, bytes]:
    payload = ("\n".join(json.dumps(m) for m in mcp_messages()) + "\n").encode()
    proc = subprocess.run([bin_path, "mcp", "--mock"], input=payload, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, env=env, timeout=120)
    results: Dict[str, bytes] = {}
    for line in proc.stdout.splitlines():
        if not line.strip():
            continue
        try:
            msg = json.loads(line)
            key = f"mcp/id-{msg.get('id')}"
        except json.JSONDecodeError:
            key = f"mcp/unparsed-{len(results)}"
        results[key] = line + b"\n"
    results["mcp/_stderr"] = proc.stderr
    results["mcp/_exit"] = str(proc.returncode).encode()
    results["mcp/_count"] = str(len(proc.stdout.splitlines())).encode()
    return results


def stage_binary(bin_path: str, tmp: Path) -> str:
    """clap prints argv[0]'s file name in usage/help text, so every binary under test runs
    from a private copy named exactly like the shipped one (`s247` / `s247.exe`)."""
    staged_dir = tmp / "bin"
    staged_dir.mkdir(parents=True, exist_ok=True)
    staged = staged_dir / ("s247.exe" if os.name == "nt" else "s247")
    shutil.copy2(bin_path, staged)
    return str(staged)


def collect(bin_path: str) -> Dict[str, bytes]:
    out: Dict[str, bytes] = {}
    with tempfile.TemporaryDirectory(prefix="s247-contract-") as td:
        tmp = Path(td)
        bin_path = stage_binary(bin_path, tmp)
        for name, argv, use_tty in cli_cases():
            # fresh HOME per case so no case sees another case's disk cache
            case_tmp = tmp / name.replace("/", "__")
            env = private_env(case_tmp)
            if use_tty:
                so, se, code = run_tty(bin_path, argv, env)
            else:
                so, se, code = run_pipe(bin_path, argv, env)
            out[f"{name}.stdout"] = so
            out[f"{name}.stderr"] = se
            out[f"{name}.exit"] = str(code).encode()
        env = private_env(tmp / "mcp")
        out.update(run_mcp(bin_path, env))
        return {k: scrub(v, td) for k, v in out.items()}


NOW_TS_RE = rb"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3,9}(?:\+00:00|Z)"


def scrub(blob: bytes, tmp_root: str) -> bytes:
    """Mask only what legitimately differs between two runs of the same binary:
    the per-run temp dir path (raw and JSON-escaped) and wall-clock 'now' stamps
    (fetched_at, generated_at), which carry sub-second precision while fixture
    timestamps do not."""
    for variant in {tmp_root, tmp_root.replace("\\", "\\\\"), os.path.realpath(tmp_root)}:
        blob = blob.replace(variant.encode(), b"<TMP>")
    return re.sub(NOW_TS_RE, b"<NOW_TS>", blob)


def cmd_capture(bin_path: str, out_dir: Path) -> int:
    data = collect(bin_path)
    if out_dir.exists():
        shutil.rmtree(out_dir)
    for key, blob in data.items():
        path = out_dir / key
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(blob)
    print(f"captured {len(data)} artifacts into {out_dir}")
    return 0


def cmd_compare(bin_path: str, gold_dir: Path) -> int:
    data = collect(bin_path)
    gold = {p.relative_to(gold_dir).as_posix(): p.read_bytes() for p in gold_dir.rglob("*") if p.is_file()}
    diffs = []
    for key in sorted(set(gold) | set(data)):
        if key not in data:
            diffs.append(f"MISSING  {key}")
        elif key not in gold:
            diffs.append(f"EXTRA    {key}")
        elif gold[key] != data[key]:
            diffs.append(f"DIFF     {key}")
    total = len(set(gold) | set(data))
    if diffs:
        for line in diffs:
            print(line)
        print(f"FAIL: {len(diffs)}/{total} artifacts differ")
        return 1
    print(f"PASS: {total}/{total} artifacts byte-identical")
    return 0


# ---------------------------------------------------------------- bench

BENCH_CASES: List[Tuple[str, List[str], Optional[str]]] = [
    ("help", ["--help"], None),
    ("version", ["--version"], None),
    ("dashboard_overview_mock", ["dashboard", "overview", "--mock"], None),
    ("dashboard_overview_mock_json", ["dashboard", "overview", "--mock", "--format", "json"], None),
    ("monitors_list_mock_json", ["monitors", "list", "--mock", "--format", "json"], None),
    ("events_list_mock", ["events", "list", "--mock", "--limit", "25"], None),
    ("rca_full_mock", ["rca", "full", "--mock", "--monitor", MON, "--days", "30"], None),
    ("security_posture_mock_json", ["security", "posture", "--mock", "--format", "json"], None),
    ("ops_domains", ["ops", "domains"], None),
    ("ops_search", ["ops", "search", "suspend", "--format", "json"], None),
    ("ops_describe", ["ops", "describe", "network.device_list.list"], None),
    ("ops_list_all_json", ["ops", "list", "--limit", "1000", "--format", "json"], None),
    ("mcp_session_mock", ["mcp", "--mock"], "mcp"),
]


def run_measured(bin_path: str, argv: List[str], env: Dict[str, str], stdin: bytes) -> float:
    t0 = time.perf_counter()
    subprocess.run([bin_path] + argv, input=stdin, stdout=subprocess.DEVNULL,
                   stderr=subprocess.DEVNULL, env=env)
    return (time.perf_counter() - t0) * 1000.0


def peak_rss_kb(bin_path: str, argv: List[str], env: Dict[str, str], stdin: bytes) -> int:
    """Peak RSS via GNU time (macOS: BSD time -l), so the Python parent's pre-exec fork
    is not counted. Windows: PeakWorkingSetSize of the finished process."""
    if os.name == "nt":
        import ctypes
        from ctypes import wintypes

        class PMC(ctypes.Structure):
            _fields_ = [("cb", wintypes.DWORD), ("PageFaultCount", wintypes.DWORD),
                        ("PeakWorkingSetSize", ctypes.c_size_t), ("WorkingSetSize", ctypes.c_size_t),
                        ("QuotaPeakPagedPoolUsage", ctypes.c_size_t), ("QuotaPagedPoolUsage", ctypes.c_size_t),
                        ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t), ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
                        ("PagefileUsage", ctypes.c_size_t), ("PeakPagefileUsage", ctypes.c_size_t)]
        proc = subprocess.Popen([bin_path] + argv, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL,
                                stderr=subprocess.DEVNULL, env=env)
        proc.communicate(stdin)
        pmc = PMC()
        pmc.cb = ctypes.sizeof(PMC)
        ctypes.windll.psapi.GetProcessMemoryInfo(int(proc._handle), ctypes.byref(pmc), pmc.cb)
        return int(pmc.PeakWorkingSetSize // 1024)
    if sys.platform == "darwin":
        proc = subprocess.run(["/usr/bin/time", "-l", bin_path] + argv, input=stdin,
                              stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, env=env)
        m = re.search(rb"(\d+)\s+maximum resident set size", proc.stderr)
        return int(m.group(1)) // 1024 if m else -1
    proc = subprocess.run(["/usr/bin/time", "-f", "%M", bin_path] + argv, input=stdin,
                          stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, env=env)
    return int(proc.stderr.decode().strip().splitlines()[-1])


def cmd_bench(bin_path: str, runs: int, json_out: Optional[str]) -> int:
    mcp_payload = ("\n".join(json.dumps(m) for m in mcp_messages()) + "\n").encode()
    results = []
    size = os.path.getsize(bin_path)
    with tempfile.TemporaryDirectory(prefix="s247-bench-") as td:
        env = private_env(Path(td))
        bin_path = stage_binary(bin_path, Path(td))
        print(f"{'case':34} {'p50 ms':>9} {'min ms':>9} {'p95 ms':>9} {'maxRSS KB':>10}")
        for name, argv, kind in BENCH_CASES:
            stdin = mcp_payload if kind == "mcp" else b""
            for _ in range(2):  # warmup (page cache)
                run_measured(bin_path, argv, env, stdin)
            times = [run_measured(bin_path, argv, env, stdin) for _ in range(runs)]
            rss = [peak_rss_kb(bin_path, argv, env, stdin) for _ in range(max(5, runs // 3))]
            times.sort()
            p95 = times[min(len(times) - 1, int(round(0.95 * (len(times) - 1))))]
            row = {"case": name, "p50_ms": round(statistics.median(times), 3), "min_ms": round(times[0], 3),
                   "p95_ms": round(p95, 3), "max_rss_kb": max(rss), "median_rss_kb": int(statistics.median(rss))}
            results.append(row)
            print(f"{name:34} {row['p50_ms']:9.3f} {row['min_ms']:9.3f} {row['p95_ms']:9.3f} {row['max_rss_kb']:10d}")
    print(f"binary_bytes {size}")
    if json_out:
        Path(json_out).write_text(json.dumps({"binary_bytes": size, "runs": runs, "cases": results}, indent=2) + "\n")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    c = sub.add_parser("capture"); c.add_argument("bin"); c.add_argument("dir")
    k = sub.add_parser("compare"); k.add_argument("bin"); k.add_argument("dir")
    b = sub.add_parser("bench"); b.add_argument("bin"); b.add_argument("--runs", type=int, default=30)
    b.add_argument("--json")
    args = ap.parse_args()
    bin_path = os.path.abspath(args.bin)
    if args.cmd == "capture":
        return cmd_capture(bin_path, Path(args.dir))
    if args.cmd == "compare":
        return cmd_compare(bin_path, Path(args.dir))
    return cmd_bench(bin_path, args.runs, args.json)


if __name__ == "__main__":
    sys.exit(main())
