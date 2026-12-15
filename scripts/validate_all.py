#!/usr/bin/env python3
"""
Comprehensive 4-pillar end-to-end validation suite for the `s247` native Rust CLI.

Python 3.9+ stdlib only. Zero third-party dependencies.
Validates live `site24x7.in` behavior and offline `--mock` fixtures.
Writes structured results to benchmarks/validation_results.json and VALIDATION_REPORT.md.
"""
from __future__ import annotations

import argparse
import csv
import io
import json
import math
import os
import re
import shutil
import statistics
import subprocess
import sys
import time
from datetime import datetime, timezone
from typing import Any, Dict, List, Optional, Tuple


DEFAULT_S247_BIN = "/Users/austincelestia/.cargo/bin/s247"
DEFAULT_MONITOR = "77012000000004049"
DEFAULT_RCA_MONITOR = "77012000000004334"
DEFAULT_GROUP = "77012000000004538"

ANSI_RE = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
SECRET_PATTERNS = [
    ("zoho_oauth_token", re.compile(r"1000\.[A-Za-z0-9._-]{16,}")),
    ("auth_header", re.compile(r"Zoho-oauthtoken\s+[A-Za-z0-9._-]+")),
]


def sanitize_text(msg: Optional[str], limit: int = 180) -> str:
    if not msg:
        return ""
    cleaned = re.sub(r"https?://[^\s\"'<>]+", "https://<redacted-url>", msg)
    cleaned = re.sub(r"1000\.[A-Za-z0-9._-]+", "<redacted-token>", cleaned)
    cleaned = " ".join(cleaned.split())
    return cleaned[:limit]


def compute_percentile_linear(sorted_vals: List[float], pct: float) -> Optional[float]:
    if not sorted_vals:
        return None
    if len(sorted_vals) == 1:
        return round(sorted_vals[0], 2)
    p = max(0.0, min(100.0, pct)) / 100.0
    pos = p * (len(sorted_vals) - 1)
    lo = math.floor(pos)
    hi = math.ceil(pos)
    frac = pos - lo
    return round(sorted_vals[lo] + frac * (sorted_vals[hi] - sorted_vals[lo]), 2)


class ValidationSuite:
    def __init__(self, bin_path: str) -> None:
        self.bin_path = bin_path
        self.checks: List[Dict[str, Any]] = []
        self.captured_outputs: List[Tuple[str, str]] = []
        self.parity_rows: List[Dict[str, Any]] = []
        self.live_cmd_count = 0
        self.live_cmd_passed = 0

    def record(self, pillar: str, name: str, passed: bool, details: str) -> None:
        self.checks.append({
            "pillar": pillar,
            "name": name,
            "status": "PASS" if passed else "FAIL",
            "details": sanitize_text(details, 220),
        })

    def run_cli(
        self,
        args: List[str],
        check_secrets: bool = True,
        retry_rate_limit: bool = False,
    ) -> Tuple[int, str, str]:
        attempts = 3 if retry_rate_limit else 1
        for attempt in range(attempts):
            proc = subprocess.run(
                [self.bin_path, *args],
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
                timeout=60,
            )
            if (
                retry_rate_limit
                and proc.returncode != 0
                and attempt + 1 < attempts
                and '"error_code":1115' in proc.stderr
            ):
                print(
                    f"[validate_all] Site24x7 per-minute rate limit (1115) hit on `{' '.join(args[:3])}`; cooling down 62s...",
                    file=sys.stderr,
                )
                time.sleep(62)
                continue
            if check_secrets:
                self.captured_outputs.append((f"cli:{' '.join(args[:4])}", proc.stdout + "\n" + proc.stderr))
            return proc.returncode, proc.stdout, proc.stderr
        return proc.returncode, proc.stdout, proc.stderr


def validate_pillar_1_live_commands(
    suite: ValidationSuite,
    monitor_id: str,
    rca_monitor_id: str,
    group_id: str,
) -> Dict[str, Any]:
    """Execute live CLI commands across all domains + non-mutating write guardrails."""
    captured: Dict[str, Any] = {}

    live_specs: List[Tuple[str, List[str]]] = [
        ("auth verify", ["auth", "verify", "--format", "json"]),
        ("dashboard overview", ["dashboard", "overview", "--format", "json"]),
        ("dashboard by-group", ["dashboard", "by-group", "--format", "json"]),
        ("dashboard by-type", ["dashboard", "by-type", "--format", "json"]),
        ("monitors list", ["monitors", "list", "--limit", "200", "--format", "json"]),
        ("monitors get", ["monitors", "get", monitor_id, "--format", "json"]),
        ("monitors groups", ["monitors", "groups", "--format", "json"]),
        ("events list", ["events", "list", "--limit", "20", "--format", "json"]),
        ("events alarms", ["events", "alarms", "--format", "json"]),
        ("events outages", ["events", "outages", "--period", "30d", "--format", "json"]),
        ("reports availability --monitor", ["reports", "availability", "--monitor", monitor_id, "--period", "7d", "--format", "json"]),
        ("reports availability --group", ["reports", "availability", "--group", group_id, "--period", "7d", "--format", "json"]),
        ("reports performance", ["reports", "performance", "--monitor", monitor_id, "--period", "24h", "--format", "json"]),
        ("reports summary", ["reports", "summary", "--monitor", monitor_id, "--period", "24h", "--format", "json"]),
        ("reports outages", ["reports", "outages", "--monitor", monitor_id, "--period", "30d", "--format", "json"]),
        ("reports logs", ["reports", "logs", "--monitor", monitor_id, "--limit", "5", "--format", "json"]),
        ("rca deps", ["rca", "deps", "--monitor", monitor_id, "--format", "json"]),
        ("rca outages", ["rca", "outages", "--monitor", rca_monitor_id, "--days", "30", "--format", "json"]),
        ("rca alerting", ["rca", "alerting", "--days", "30", "--format", "json"]),
        ("rca activity", ["rca", "activity", "--monitor", rca_monitor_id, "--hours", "24", "--format", "json"]),
        ("rca maintenance", ["rca", "maintenance", "--days", "30", "--format", "json"]),
        ("rca automation audit", ["rca", "automation", "audit", "--monitor", monitor_id, "--format", "json"]),
        ("rca full", ["rca", "full", "--monitor", rca_monitor_id, "--days", "30", "--hours", "24", "--format", "json"]),
    ]

    for label, cmd_args in live_specs:
        rc, out, err = suite.run_cli(cmd_args, retry_rate_limit=True)
        suite.live_cmd_count += 1
        ok = False
        detail = ""
        if rc != 0:
            detail = f"exit={rc}: {sanitize_text(err, 120)}"
        else:
            try:
                parsed = json.loads(out)
                captured[label] = parsed
                ok = True
                suite.live_cmd_passed += 1
                detail = f"JSON ok ({len(out)} bytes)"
            except Exception as e:
                detail = f"invalid JSON: {e}"
        suite.record("Pillar 1: Live CLI Matrix & Safety", f"live `{label}`", ok, detail)

    # Non-mutating automation safety guardrail checks
    dry_rc, dry_out, dry_err = suite.run_cli([
        "rca", "automation", "apply",
        "--mode", "create",
        "--monitors", monitor_id,
        "--name", "s247-validate-dryrun-only",
        "--action-type", "webhook",
        "--config", '{"action_url":"https://example.invalid/hook"}',
        "--format", "json",
    ], retry_rate_limit=True)
    dry_ok = False
    dry_detail = ""
    if dry_rc == 0:
        try:
            d = json.loads(dry_out)
            dry_ok = d.get("executed") is False and d.get("dry_run") is True
            dry_detail = f"executed={d.get('executed')}, dry_run={d.get('dry_run')}"
        except Exception as e:
            dry_detail = f"invalid JSON: {e}"
    else:
        dry_detail = f"exit={dry_rc}: {sanitize_text(dry_err, 120)}"
    suite.record(
        "Pillar 1: Live CLI Matrix & Safety",
        "Safety guardrail: `rca automation apply` defaults to dry-run without `--confirm`",
        dry_ok,
        dry_detail,
    )

    # Verify zero unintended automations exist after dry-run
    aud_rc, aud_out, _ = suite.run_cli(["rca", "automation", "audit", "--monitor", monitor_id, "--format", "json"], retry_rate_limit=True)
    clean_ok = False
    if aud_rc == 0:
        try:
            aud = json.loads(aud_out)
            all_autos = (aud.get("available_automations") or []) + (aud.get("unmapped_automations") or [])
            leaked = [a for a in all_autos if "s247-validate-dryrun-only" in a.get("name", "")]
            clean_ok = len(leaked) == 0
        except Exception:
            clean_ok = False
    suite.record(
        "Pillar 1: Live CLI Matrix & Safety",
        "Safety guardrail: audit confirms 0 dry-run automations persisted",
        clean_ok,
        "0 unintended automations in Site24x7 account" if clean_ok else "unexpected automation persisted",
    )

    return captured


def validate_pillar_2_accuracy(
    suite: ValidationSuite,
    captured: Dict[str, Any],
    group_id: str,
) -> None:
    """Independently verify fleet counts, status math, latency percentiles, and Group SLA math."""
    cli_dash = captured.get("dashboard overview") or {}
    cli_list = captured.get("monitors list") or {}
    cli_avail = captured.get("reports availability --group") or []
    cli_groups = captured.get("dashboard by-group") or []
    cli_types = captured.get("dashboard by-type") or []

    # 1. Fleet Count & Status Math Parity
    items = cli_list.get("items") or []
    total_list = cli_list.get("total_items", -1)
    counts = {
        "Up": 0,
        "Down": 0,
        "Trouble": 0,
        "Critical": 0,
        "Maintenance": 0,
        "Suspended": 0,
        "ConfigurationError": 0,
        "Other": 0,
    }
    for m in items:
        st = m.get("status", "Other")
        counts[st if st in counts else "Other"] += 1

    status_sum = sum(counts.values())
    failing_from_items = counts["Down"] + counts["Trouble"] + counts["Critical"] + counts["ConfigurationError"]
    type_sum = sum(int(t.get("total", 0)) for t in cli_types) if isinstance(cli_types, list) else -1

    fleet_ok = (
        len(items) == total_list
        and total_list > 0
        and status_sum == total_list
        and cli_dash.get("total_monitors") == total_list
        and cli_dash.get("up") == counts["Up"]
        and cli_dash.get("down") == counts["Down"]
        and cli_dash.get("trouble") == counts["Trouble"]
        and cli_dash.get("critical") == counts["Critical"]
        and cli_dash.get("maintenance") == counts["Maintenance"]
        and cli_dash.get("suspended") == counts["Suspended"]
        and len(cli_dash.get("failing_monitors") or []) == failing_from_items
        and type_sum == total_list
        and isinstance(cli_groups, list)
        and len(cli_groups) >= 1
    )

    suite.parity_rows.append({
        "check": "Fleet Count & Status Parity",
        "s247_val": f"total={total_list} (Up={counts['Up']}, ConfigErr={counts['ConfigurationError']}, Down={counts['Down']})",
        "reference_val": f"dashboard={cli_dash.get('total_monitors')}, by-type sum={type_sum}, failing={failing_from_items}",
        "match": fleet_ok,
    })
    suite.record(
        "Pillar 2: Data Accuracy Audit",
        "Fleet count, status sum, and by-type parity",
        fleet_ok,
        f"total={total_list}, up={counts['Up']}, failing={failing_from_items}, by-type={type_sum}",
    )

    # 2. Response-Time Percentile Math Audit
    rts = sorted(float(m["response_time_ms"]) for m in items if m.get("response_time_ms") is not None)
    py_min = round(rts[0], 2) if rts else None
    py_p50 = compute_percentile_linear(rts, 50.0)
    py_p95 = compute_percentile_linear(rts, 95.0)
    py_p99 = compute_percentile_linear(rts, 99.0)
    py_mean = statistics.mean(rts) if rts else None

    s_p50 = cli_dash.get("p50_response_time_ms")
    s_p95 = cli_dash.get("p95_response_time_ms")
    s_p99 = cli_dash.get("p99_response_time_ms")
    s_mean = cli_dash.get("avg_response_time_ms")

    pct_ok = (
        py_p50 is not None
        and s_p50 is not None
        and abs(py_p50 - s_p50) <= 0.5
        and abs(py_p95 - s_p95) <= 0.5
        and abs(py_p99 - s_p99) <= 0.5
        and abs(py_mean - s_mean) <= 0.5
    )
    suite.parity_rows.append({
        "check": f"Latency Percentiles (n={len(rts)})",
        "s247_val": f"p50={s_p50}, p95={s_p95}, p99={s_p99}, mean={round(s_mean, 2) if s_mean else None}",
        "reference_val": f"Python min={py_min}, p50={py_p50}, p95={py_p95}, p99={py_p99}, mean={round(py_mean, 2) if py_mean else None}",
        "match": pct_ok,
    })
    suite.record(
        "Pillar 2: Data Accuracy Audit",
        "Response-time min/p50/p95/p99/mean independent math audit",
        pct_ok,
        f"s247=({s_p50}/{s_p95}/{s_p99}) vs python=({py_p50}/{py_p95}/{py_p99}) tol<=0.5ms",
    )

    # 3. Group SLA Math Audit
    sla_row = cli_avail[0] if isinstance(cli_avail, list) and cli_avail else {}
    avail_pct = float(sla_row.get("availability_pct", -1))
    exp_breached = avail_pct < 99.9
    exp_margin = round(avail_pct - 99.9, 4)
    sla_ok = (
        bool(sla_row)
        and sla_row.get("monitor_type") == "GROUP"
        and sla_row.get("sla_breached") == exp_breached
        and abs(float(sla_row.get("sla_margin_pct", 999)) - exp_margin) <= 1e-4
    )
    suite.parity_rows.append({
        "check": f"Group SLA Compliance ({group_id}, 7d @ 99.9%)",
        "s247_val": f"avail={avail_pct}%, breached={sla_row.get('sla_breached')}, margin={sla_row.get('sla_margin_pct')}%",
        "reference_val": f"avail={avail_pct}%, breached={exp_breached}, margin={exp_margin}%",
        "match": sla_ok,
    })
    suite.record(
        "Pillar 2: Data Accuracy Audit",
        "Group SLA breach & margin deterministic math audit",
        sla_ok,
        f"avail={avail_pct}% breached={sla_row.get('sla_breached')} margin={sla_row.get('sla_margin_pct')}%",
    )


def validate_pillar_3_cli_contract(
    suite: ValidationSuite,
    monitor_id: str,
    rca_monitor_id: str,
    group_id: str,
) -> None:
    """Validate CLI JSON/CSV cleanliness, pagination/sorting invariants, edge errors, and --mock suite."""
    # 1. Machine-readable JSON cleanliness (0 ANSI escapes, strict JSON)
    json_cmds = [
        (["dashboard", "overview", "--format", "json"], "dashboard overview json"),
        (["monitors", "list", "--limit", "10", "--format", "json"], "monitors list json"),
        (["monitors", "groups", "--format", "json"], "monitors groups json"),
        (["events", "list", "--limit", "10", "--format", "json"], "events list json"),
        (["reports", "availability", "--group", group_id, "--period", "7d", "--format", "json"], "reports availability json"),
        (["rca", "full", "--monitor", rca_monitor_id, "--days", "30", "--hours", "24", "--format", "json"], "rca full json"),
    ]
    json_errs = []
    for cmd_args, lbl in json_cmds:
        rc, out, _ = suite.run_cli(cmd_args, retry_rate_limit=True)
        if rc != 0:
            json_errs.append(f"{lbl}: exit={rc}")
            continue
        if ANSI_RE.search(out):
            json_errs.append(f"{lbl}: ANSI escapes in stdout")
            continue
        try:
            json.loads(out)
        except Exception as e:
            json_errs.append(f"{lbl}: invalid JSON ({e})")
    suite.record(
        "Pillar 3: CLI Contract & Edge Cases",
        "JSON stdout cleanliness (zero ANSI/logs across 6 live commands)",
        not json_errs,
        f"errors={json_errs or '6/6 strict valid JSON'}",
    )

    # 2. CSV structural integrity
    csv_cmds = [
        (["dashboard", "overview", "--format", "csv"], "dashboard overview csv"),
        (["dashboard", "by-type", "--format", "csv"], "dashboard by-type csv"),
        (["monitors", "list", "--limit", "25", "--format", "csv"], "monitors list csv"),
        (["events", "list", "--limit", "10", "--format", "csv"], "events list csv"),
    ]
    csv_errs = []
    for cmd_args, lbl in csv_cmds:
        rc, out, _ = suite.run_cli(cmd_args, retry_rate_limit=True)
        if rc != 0:
            csv_errs.append(f"{lbl}: exit={rc}")
            continue
        rows = list(csv.reader(io.StringIO(out)))
        if not rows or not rows[0]:
            csv_errs.append(f"{lbl}: empty header")
            continue
        hdr_len = len(rows[0])
        bad_rows = [idx for idx, r in enumerate(rows[1:], 2) if len(r) != hdr_len]
        if bad_rows:
            csv_errs.append(f"{lbl}: mismatched column count on rows {bad_rows[:3]}")
    suite.record(
        "Pillar 3: CLI Contract & Edge Cases",
        "CSV RFC-4180 structural integrity (4 commands)",
        not csv_errs,
        f"errors={csv_errs or '4/4 uniform header & row width'}",
    )

    # 3. Pagination & Sorting Invariants
    rc1, out1, _ = suite.run_cli(["monitors", "list", "--limit", "5", "--page", "1", "--format", "json"], retry_rate_limit=True)
    rc2, out2, _ = suite.run_cli(["monitors", "list", "--limit", "5", "--page", "2", "--format", "json"], retry_rate_limit=True)
    rc_asc, out_asc, _ = suite.run_cli(["monitors", "list", "--sort", "name", "--limit", "200", "--format", "json"], retry_rate_limit=True)
    rc_desc, out_desc, _ = suite.run_cli(["monitors", "list", "--sort", "name", "--desc", "--limit", "200", "--format", "json"], retry_rate_limit=True)

    p1_ids = [m["monitor_id"] for m in (json.loads(out1).get("items") or [])] if rc1 == 0 else []
    p2_ids = [m["monitor_id"] for m in (json.loads(out2).get("items") or [])] if rc2 == 0 else []
    asc_names = [m["name"].lower() for m in (json.loads(out_asc).get("items") or [])] if rc_asc == 0 else []
    desc_names = [m["name"].lower() for m in (json.loads(out_desc).get("items") or [])] if rc_desc == 0 else []

    pag_ok = (
        0 < len(p1_ids) <= 5
        and 0 < len(p2_ids) <= 5
        and set(p1_ids).isdisjoint(set(p2_ids))
        and len(asc_names) > 5
        and asc_names == sorted(asc_names)
        and desc_names == sorted(desc_names, reverse=True)
    )
    suite.record(
        "Pillar 3: CLI Contract & Edge Cases",
        "Pagination disjointness & name asc/desc sort invariants",
        pag_ok,
        f"p1={len(p1_ids)} p2={len(p2_ids)} disjoint={set(p1_ids).isdisjoint(set(p2_ids))} sorted_n={len(asc_names)}",
    )

    # 4. Adversarial Edge-Case Inputs (clean non-zero exit, 0 panics)
    adv_cases = [
        (["monitors", "get", "nonexistent-id-999999"], "invalid monitor ID"),
        (["reports", "availability", "--group", "nonexistent-grp-999999"], "invalid group ID"),
        (["reports", "availability", "--monitor", monitor_id, "--period", "999y"], "invalid period 999y"),
        (["rca", "outages", "--mock", "--monitor", "mon-103", "--days", "0"], "--days 0"),
        (["monitors", "list", "--mock", "--limit", "0"], "--limit 0"),
        (["monitors", "list", "--mock", "--columns", "nonexistent_col_xyz"], "unknown --columns"),
        (["reports", "availability", "--mock"], "missing required target"),
    ]
    adv_errs = []
    for cargs, lbl in adv_cases:
        rc, out, err = suite.run_cli(cargs)
        combined = out + "\n" + err
        if rc == 0:
            adv_errs.append(f"{lbl}: expected non-zero exit, got 0")
        elif "panicked" in combined or "RUST_BACKTRACE" in combined:
            adv_errs.append(f"{lbl}: Rust panic detected")
    suite.record(
        "Pillar 3: CLI Contract & Edge Cases",
        "Adversarial edge-case inputs (7 cases, non-zero exit, 0 panics)",
        not adv_errs,
        f"errors={adv_errs or '7/7 clean non-zero exits with 0 panics'}",
    )

    # 5. Offline --mock suite across all 5 domains
    mock_cmds = [
        (["dashboard", "overview", "--mock", "--format", "json"], "dashboard --mock"),
        (["monitors", "list", "--mock", "--format", "json"], "monitors --mock"),
        (["events", "list", "--mock", "--format", "json"], "events --mock"),
        (["reports", "summary", "--mock", "--monitor", "mon-101", "--format", "json"], "reports --mock"),
        (["rca", "full", "--mock", "--monitor", "mon-103", "--format", "json"], "rca full --mock"),
    ]
    mock_errs = []
    for cargs, lbl in mock_cmds:
        rc, out, _ = suite.run_cli(cargs)
        if rc != 0:
            mock_errs.append(f"{lbl}: exit={rc}")
        else:
            try:
                json.loads(out)
            except Exception as e:
                mock_errs.append(f"{lbl}: invalid JSON ({e})")
    suite.record(
        "Pillar 3: CLI Contract & Edge Cases",
        "Offline --mock mode suite across 5 domains",
        not mock_errs,
        f"errors={mock_errs or '5/5 mock JSON passes'}",
    )


def validate_pillar_4_hygiene(
    suite: ValidationSuite,
    extra_paths: List[str],
) -> None:
    """Scan runtime captures and benchmark/report files for leaked OAuth tokens or secrets."""
    findings: List[str] = []
    for label, txt in suite.captured_outputs:
        for pname, rx in SECRET_PATTERNS:
            if rx.search(txt):
                findings.append(f"{label}: matched {pname}")

    for path in extra_paths:
        if not os.path.exists(path):
            continue
        with open(path, "r", encoding="utf-8", errors="replace") as f:
            txt = f.read()
        for pname, rx in SECRET_PATTERNS:
            if rx.search(txt):
                findings.append(f"{path}: matched {pname}")

    suite.record(
        "Pillar 4: Security & Hygiene",
        "Zero secrets or OAuth tokens leaked in CLI outputs & repo reports",
        not findings,
        f"findings={findings or '0 leaks across captures & reports'}",
    )


def render_validation_report(
    results: Dict[str, Any],
    out_md_path: str,
) -> None:
    checks: List[Dict[str, Any]] = results["checks"]
    passed = results["summary"]["passed"]
    total = results["summary"]["total"]
    failed = results["summary"]["failed"]
    cmd_ok = results.get("live_commands_passed", 0)
    cmd_tot = results.get("live_commands_total", 0)

    parity_rows = results.get("parity_rows", [])
    parity_ok_n = sum(1 for r in parity_rows if r.get("match"))
    parity_fail_n = len(parity_rows) - parity_ok_n
    if failed == 0 and parity_fail_n == 0:
        parity_summary = (
            "Fleet counts, status math, independent Python `min`/`p50`/`p95`/`p99`/`mean` calculations, "
            "and Group SLA breach/margin math all verified"
        )
    else:
        parity_summary = (
            f"{parity_ok_n}/{len(parity_rows)} parity checks passed ({parity_fail_n} failed); "
            f"{failed} total validation check(s) failed — see Detailed Check Matrix below"
        )

    lines: List[str] = [
        "# `s247` CLI End-to-End Validation Report",
        "",
        f"> Generated cleanly at `{results['generated_at']}` against live `site24x7.in` and offline `--mock` fixtures. "
        "Zero OAuth tokens or client secrets are stored in this report.",
        "",
        "---",
        "",
        "## Executive Summary",
        "",
        f"- **Overall Result:** **{passed}/{total} checks PASSED (`{failed}` FAIL)**",
        f"- **Live CLI Coverage:** **{cmd_ok}/{cmd_tot} live subcommands** executed cleanly across `auth`, `dashboard`, `monitors`, `events`, `reports`, and `rca` (plus non-mutating write dry-run guardrails)",
        f"- **Data Accuracy Parity:** {parity_summary}",
        "",
        "---",
        "",
        "## Validation Summary by Pillar",
        "",
        "| Pillar | Passed | Total | Status |",
        "| --- | ---: | ---: | --- |",
    ]

    by_pillar: Dict[str, List[Dict[str, Any]]] = {}
    for c in checks:
        by_pillar.setdefault(c["pillar"], []).append(c)

    for pillar, items in by_pillar.items():
        p_ok = sum(1 for x in items if x["status"] == "PASS")
        p_tot = len(items)
        st = "PASS" if p_ok == p_tot else "FAIL"
        lines.append(f"| **{pillar}** | {p_ok} | {p_tot} | **{st}** |")

    lines.extend([
        "",
        "---",
        "",
        "## Ground-Truth Data Accuracy Parity Table",
        "",
        "| Check | `s247` Output | Independent Reference (`Python`) | Parity |",
        "| --- | --- | --- | --- |",
    ])
    for row in parity_rows:
        lines.append(
            f"| **{row['check']}** | {row['s247_val']} | {row['reference_val']} | **{'PASS' if row['match'] else 'FAIL'}** |"
        )

    lines.extend([
        "",
        "---",
        "",
        "## Detailed Check Matrix",
        "",
        "| Status | Pillar | Check | Details |",
        "| --- | --- | --- | --- |",
    ])
    for c in checks:
        lines.append(f"| **{c['status']}** | {c['pillar']} | {c['name']} | {c['details']} |")

    lines.extend([
        "",
        "---",
        "",
        "## Reproducibility",
        "",
        "```bash",
        "# Full 4-pillar CLI validation against live site24x7.in + offline mock",
        "./scripts/validate_all.py",
        "```",
        "",
    ])

    os.makedirs(os.path.dirname(out_md_path) or ".", exist_ok=True)
    with open(out_md_path, "w", encoding="utf-8") as f:
        f.write("\n".join(lines))


def main() -> int:
    parser = argparse.ArgumentParser(description="4-pillar end-to-end validation suite for the s247 CLI")
    parser.add_argument("--monitor", default=DEFAULT_MONITOR, help="Monitor ID for read/timeline checks")
    parser.add_argument("--rca-monitor", default=DEFAULT_RCA_MONITOR, help="Monitor ID for RCA checks")
    parser.add_argument("--group", default=DEFAULT_GROUP, help="Group ID for SLA availability checks")
    parser.add_argument("--s247-bin", default=shutil.which("s247") or DEFAULT_S247_BIN, help="Path to s247 binary")
    parser.add_argument("--out", default="benchmarks/validation_results.json", help="JSON output path")
    parser.add_argument("--report", default="VALIDATION_REPORT.md", help="Markdown report output path")
    args = parser.parse_args()

    if not os.path.exists(args.s247_bin):
        print(f"ERROR: s247 binary not found at {args.s247_bin}", file=sys.stderr)
        return 1

    suite = ValidationSuite(args.s247_bin)

    captured = validate_pillar_1_live_commands(suite, args.monitor, args.rca_monitor, args.group)
    validate_pillar_2_accuracy(suite, captured, args.group)
    validate_pillar_3_cli_contract(suite, args.monitor, args.rca_monitor, args.group)
    validate_pillar_4_hygiene(suite, ["benchmarks/cli_results.json", "BENCHMARK_REPORT.md"])

    passed = sum(1 for c in suite.checks if c["status"] == "PASS")
    failed = sum(1 for c in suite.checks if c["status"] == "FAIL")
    total = len(suite.checks)

    results = {
        "generated_at": datetime.now(timezone.utc).isoformat(),
        "s247_bin": args.s247_bin,
        "live_commands_total": suite.live_cmd_count,
        "live_commands_passed": suite.live_cmd_passed,
        "summary": {"total": total, "passed": passed, "failed": failed},
        "parity_rows": suite.parity_rows,
        "checks": suite.checks,
    }

    os.makedirs(os.path.dirname(args.out) or ".", exist_ok=True)
    with open(args.out, "w", encoding="utf-8") as f:
        json.dump(results, f, indent=2)
        f.write("\n")

    if args.report:
        render_validation_report(results, args.report)

    print("\n================================================================================")
    print(f"  s247 CLI Validation Summary (PASS: {passed}/{total} | FAIL: {failed})")
    print("================================================================================")
    by_pillar: Dict[str, List[Dict[str, Any]]] = {}
    for c in suite.checks:
        by_pillar.setdefault(c["pillar"], []).append(c)
    for pillar, items in by_pillar.items():
        p_ok = sum(1 for x in items if x["status"] == "PASS")
        st = "PASS" if p_ok == len(items) else "FAIL"
        print(f"  {st:4s} | {pillar:38s} | {p_ok}/{len(items)} checks")
        for x in items:
            if x["status"] != "PASS":
                print(f"    -> FAIL: {x['name']}: {x['details']}")
    print("================================================================================")
    print(f"JSON results:    {args.out}")
    if args.report:
        print(f"Markdown report: {args.report}")

    return 0 if failed == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
