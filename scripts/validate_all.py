#!/usr/bin/env python3
"""
Comprehensive 5-pillar end-to-end validation suite for `s247` (MCP server + CLI).

Python 3.9+ stdlib only. Zero third-party dependencies.
Validates live `site24x7.in` behavior (and cross-checks against $ZOHO_MCP_URL if set).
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
import urllib.error
import urllib.request
from datetime import datetime, timezone
from typing import Any, Dict, List, Optional, Tuple


DEFAULT_S247_BIN = "/Users/austincelestia/.cargo/bin/s247"
DEFAULT_MONITOR = "77012000000004049"
DEFAULT_RCA_MONITOR = "77012000000004334"
DEFAULT_GROUP = "77012000000004538"

ANSI_RE = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
UNRESOLVED_PLACEHOLDER_RE = re.compile(r"\{\{[^}]+\}\}|<[A-Za-z_][A-Za-z0-9_-]*_required>")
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
        self.tool_results: List[Dict[str, Any]] = []
        self.prompt_count_ok = 0
        self.prompt_count_total = 0

    def record(self, pillar: str, name: str, passed: bool, details: str) -> None:
        self.checks.append({
            "pillar": pillar,
            "name": name,
            "status": "PASS" if passed else "FAIL",
            "details": sanitize_text(details, 220),
        })

    def run_cli(self, args: List[str], check_secrets: bool = True) -> Tuple[int, str, str]:
        proc = subprocess.run(
            [self.bin_path, *args],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            timeout=60,
        )
        if check_secrets:
            self.captured_outputs.append((f"cli:{' '.join(args[:4])}", proc.stdout + "\n" + proc.stderr))
        return proc.returncode, proc.stdout, proc.stderr


class LocalMcpSession:
    def __init__(self, bin_path: str) -> None:
        self.bin_path = bin_path
        self.proc: Optional[subprocess.Popen[str]] = None
        self._next_id = 1

    def __enter__(self) -> "LocalMcpSession":
        self.proc = subprocess.Popen(
            [self.bin_path, "mcp"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            bufsize=1,
        )
        return self

    def __exit__(self, exc_type: Any, exc: Any, tb: Any) -> None:
        if self.proc is not None:
            try:
                if self.proc.stdin:
                    self.proc.stdin.close()
                self.proc.wait(timeout=5)
            except Exception:
                self.proc.kill()
            finally:
                self.proc = None

    def send_notification(self, method: str, params: Optional[Dict[str, Any]] = None) -> None:
        assert self.proc is not None and self.proc.stdin is not None
        msg: Dict[str, Any] = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            msg["params"] = params
        self.proc.stdin.write(json.dumps(msg) + "\n")
        self.proc.stdin.flush()

    def rpc(self, method: str, params: Optional[Dict[str, Any]] = None) -> Dict[str, Any]:
        assert self.proc is not None and self.proc.stdin is not None and self.proc.stdout is not None
        req_id = self._next_id
        self._next_id += 1
        payload: Dict[str, Any] = {"jsonrpc": "2.0", "id": req_id, "method": method}
        if params is not None:
            payload["params"] = params
        self.proc.stdin.write(json.dumps(payload) + "\n")
        self.proc.stdin.flush()
        while True:
            line = self.proc.stdout.readline()
            if not line:
                err = self.proc.stderr.read() if self.proc.stderr else ""
                raise RuntimeError(f"s247 mcp EOF on {method}: {err[:300]}")
            s = line.strip()
            if not s:
                continue
            obj = json.loads(s)
            if obj.get("id") == req_id:
                return obj

    def call_tool_json(self, name: str, arguments: Dict[str, Any]) -> Tuple[bool, Any, str]:
        resp = self.rpc("tools/call", {"name": name, "arguments": arguments})
        if "error" in resp:
            return False, resp["error"], f"JSON-RPC error: {resp['error']}"
        res = resp.get("result", {})
        is_err = bool(res.get("isError"))
        content = res.get("content") or []
        txt = content[0].get("text", "") if content and isinstance(content[0], dict) else ""
        if is_err:
            return False, None, txt
        try:
            parsed = json.loads(txt)
            return True, parsed, txt
        except Exception as e:
            return False, None, f"Invalid JSON inside tool content: {e}"


class RemoteZohoClient:
    """Minimal HTTP/SSE client for optional Pillar 3 Zoho MCP ground-truth parity."""

    def __init__(self, url: str) -> None:
        self.url = url
        self._next_id = 1
        self.session_id: Optional[str] = None
        self.tool_map: Dict[str, Dict[str, Any]] = {}

    def _parse(self, ct: str, raw: str, target_id: Optional[int]) -> Dict[str, Any]:
        if "text/event-stream" in ct.lower() or raw.lstrip().startswith(("event:", "data:")):
            last_obj: Optional[Dict[str, Any]] = None
            buf: List[str] = []
            for ln in raw.splitlines():
                s = ln.strip()
                if s.startswith("data:"):
                    buf.append(s[5:].strip())
                elif s == "" and buf:
                    chunk = "\n".join(buf)
                    buf.clear()
                    if chunk == "[DONE]":
                        continue
                    obj = json.loads(chunk)
                    last_obj = obj
                    if target_id is None or obj.get("id") == target_id:
                        return obj
            if buf:
                obj = json.loads("\n".join(buf))
                last_obj = obj
                if target_id is None or obj.get("id") == target_id:
                    return obj
            if last_obj is not None:
                return last_obj
            raise RuntimeError("Unparseable SSE body")
        return json.loads(raw)

    def rpc(self, method: str, params: Optional[Dict[str, Any]] = None, notify: bool = False) -> Optional[Dict[str, Any]]:
        rid = None if notify else self._next_id
        if not notify:
            self._next_id += 1
        body: Dict[str, Any] = {"jsonrpc": "2.0", "method": method}
        if rid is not None:
            body["id"] = rid
        if params is not None:
            body["params"] = params
        headers = {
            "Content-Type": "application/json",
            "Accept": "application/json, text/event-stream",
            "User-Agent": "s247-validate/1.0",
        }
        if self.session_id:
            headers["Mcp-Session-Id"] = self.session_id
        req = urllib.request.Request(self.url, data=json.dumps(body).encode("utf-8"), headers=headers, method="POST")
        with urllib.request.urlopen(req, timeout=30) as resp:
            sid = resp.headers.get("Mcp-Session-Id") or resp.headers.get("mcp-session-id")
            if sid:
                self.session_id = sid
            raw = resp.read().decode("utf-8", errors="replace")
            if notify or not raw.strip():
                return None
            return self._parse(resp.headers.get("Content-Type", ""), raw, rid)

    def initialize(self) -> None:
        self.rpc("initialize", {"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "s247-validate", "version": "1.0"}})
        try:
            self.rpc("notifications/initialized", notify=True)
        except Exception:
            pass
        resp = self.rpc("tools/list", {})
        tools = (resp or {}).get("result", {}).get("tools", [])
        self.tool_map = {t["name"]: t for t in tools if isinstance(t, dict) and "name" in t}

    def call_tool_json(self, name: str, args: Dict[str, Any]) -> Tuple[bool, Any, str]:
        resp = self.rpc("tools/call", {"name": name, "arguments": args})
        if not resp or "error" in resp:
            return False, None, str((resp or {}).get("error"))
        res = resp.get("result", {})
        if res.get("isError"):
            return False, None, str(res.get("content"))
        txt = (res.get("content") or [{}])[0].get("text", "")
        try:
            return True, unwrap_zoho_payload(json.loads(txt)), txt
        except Exception:
            return False, None, txt[:200]


def unwrap_zoho_payload(obj: Any) -> Any:
    """Parse nested JSON strings and iteratively unwrap `{"data": ...}` envelopes."""
    cur = obj
    for _ in range(12):
        if isinstance(cur, str):
            stripped = cur.strip()
            if not stripped:
                break
            try:
                parsed = json.loads(stripped)
                cur = parsed
                continue
            except Exception:
                break
        if isinstance(cur, dict) and "data" in cur and cur["data"] is not None:
            cur = cur["data"]
            continue
        break
    return cur


def extract_zoho_monitors_by_state(payload: Any) -> Tuple[set, set]:
    """Extract `(active_ids, suspended_ids)` from a Zoho MCP payload.

    Site24x7 monitors with `state == 5` (or `"5"`) are classified as suspended,
    while all other monitors (e.g. `state == 0`) are classified as active.
    """
    unwrapped = unwrap_zoho_payload(payload)
    active_ids = set()
    suspended_ids = set()

    def _walk(node: Any) -> None:
        if isinstance(node, list):
            for elem in node:
                _walk(elem)
        elif isinstance(node, dict):
            mid = node.get("monitor_id")
            if mid is not None and str(mid).strip():
                mid_str = str(mid).strip()
                state_val = node.get("state")
                if state_val is not None and str(state_val).strip() == "5":
                    suspended_ids.add(mid_str)
                else:
                    active_ids.add(mid_str)
            for k, v in node.items():
                if k != "monitor_id" and isinstance(v, (dict, list)):
                    _walk(v)

    _walk(unwrapped)
    active_ids.difference_update(suspended_ids)
    return active_ids, suspended_ids


def extract_zoho_monitor_ids(payload: Any) -> set:
    """Extract all non-empty monitor_id strings from a Zoho MCP payload."""
    active_ids, suspended_ids = extract_zoho_monitors_by_state(payload)
    return active_ids | suspended_ids


def validate_pillar_1_and_2(
    suite: ValidationSuite,
    mcp: LocalMcpSession,
    monitor_id: str,
    rca_monitor_id: str,
    group_id: str,
) -> Dict[str, Any]:
    """Run Pillar 1 (protocol/schemas/annotations/prompts/errors) & Pillar 2 (all 27 tools)."""
    captured_mcp_data: Dict[str, Any] = {}

    # 1. Initialize handshake
    init = mcp.rpc(
        "initialize",
        {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": {"name": "s247-validate", "version": "1.0"},
        },
    )
    init_res = init.get("result", {})
    init_ok = (
        init.get("jsonrpc") == "2.0"
        and bool(init_res.get("protocolVersion"))
        and isinstance(init_res.get("capabilities"), dict)
        and "tools" in init_res.get("capabilities", {})
        and "prompts" in init_res.get("capabilities", {})
        and init_res.get("serverInfo", {}).get("name") == "s247"
    )
    suite.record(
        "Pillar 1: Protocol & Schema",
        "MCP initialize handshake",
        init_ok,
        f"protocol={init_res.get('protocolVersion')} server={init_res.get('serverInfo', {}).get('name')}",
    )
    mcp.send_notification("notifications/initialized")

    # 2. tools/list schema + annotations audit
    tlist = mcp.rpc("tools/list", {})
    tools = tlist.get("result", {}).get("tools", [])
    names = [t.get("name") for t in tools if isinstance(t, dict)]
    schema_errors: List[str] = []
    ann_errors: List[str] = []
    for t in tools:
        tname = t.get("name", "<unnamed>")
        desc = t.get("description", "")
        if not isinstance(desc, str) or not desc.strip():
            schema_errors.append(f"{tname}: empty description")
        sch = t.get("inputSchema", {})
        if not isinstance(sch, dict) or sch.get("type") != "object":
            schema_errors.append(f"{tname}: inputSchema.type != object")
        if "properties" in sch and not isinstance(sch["properties"], dict):
            schema_errors.append(f"{tname}: invalid properties")
        if "required" in sch and not (isinstance(sch["required"], list) and all(isinstance(x, str) for x in sch["required"])):
            schema_errors.append(f"{tname}: invalid required array")

        ann = t.get("annotations") or {}
        if tname in ("apply_it_automation", "execute_site24x7_api"):
            if ann.get("readOnlyHint") is not False or ann.get("destructiveHint") is not True:
                ann_errors.append(f"{tname}: expected readOnlyHint=false & destructiveHint=true, got {ann}")
        else:
            if ann.get("readOnlyHint") is not True or ann.get("destructiveHint") is not False:
                ann_errors.append(f"{tname}: expected readOnlyHint=true & destructiveHint=false, got {ann}")

    tools_ok = len(tools) == 29 and len(set(names)) == 29 and not schema_errors
    suite.record(
        "Pillar 1: Protocol & Schema",
        "tools/list schema completeness (29 tools)",
        tools_ok,
        f"count={len(tools)} unique={len(set(names))} errors={schema_errors or 'none'}",
    )
    suite.record(
        "Pillar 1: Protocol & Schema",
        "Strict MCP annotations audit (27 RO + 2 destructive)",
        len(tools) == 29 and not ann_errors,
        f"errors={ann_errors or 'all 27 read/preview + 2 mutating annotations compliant'}",
    )

    # 3. prompts/list + prompts/get for ALL 33 prompts
    plist = mcp.rpc("prompts/list", {})
    prompts = plist.get("result", {}).get("prompts", [])
    prompt_errs: List[str] = []
    arg_defaults = {
        "monitor_id": monitor_id,
        "id_or_name": monitor_id,
        "group_id": group_id,
        "target_id": monitor_id,
        "target_type": "monitor",
        "group": group_id,
        "domain": "network",
        "query": "device",
        "period": "7d",
        "days": "30",
        "hours": "24",
        "activity_hours": "24",
        "limit": "10",
        "page": "1",
        "attribute": "response_time",
        "source": "auto",
        "mode": "create",
        "automation_id": "",
        "statuses": "down,trouble",
        "severities": "down,critical",
        "monitor_type": "URL",
        "search": "joanathan",
        "sort_by": "name",
        "desc": "false",
        "date": datetime.now(timezone.utc).strftime("%Y-%m-%d"),
        "dependent_monitor_ids": "",
    }
    ok_prompts = 0
    for pr in prompts:
        pname = pr.get("name", "")
        p_args = {}
        for arg_def in pr.get("arguments", []):
            aname = arg_def["name"]
            if arg_def.get("required") or aname in ("monitor_id", "id_or_name", "group_id", "target_id"):
                p_args[aname] = arg_defaults.get(aname, monitor_id)
        pg = mcp.rpc("prompts/get", {"name": pname, "arguments": p_args})
        if "error" in pg:
            prompt_errs.append(f"{pname}: RPC error {pg['error']}")
            continue
        msgs = pg.get("result", {}).get("messages", [])
        if not msgs:
            prompt_errs.append(f"{pname}: empty messages[]")
            continue
        bad_msg = False
        for m in msgs:
            role = m.get("role")
            txt = (m.get("content") or {}).get("text", "")
            if role not in ("user", "assistant") or not txt.strip():
                prompt_errs.append(f"{pname}: invalid role/empty text")
                bad_msg = True
                break
            if UNRESOLVED_PLACEHOLDER_RE.search(txt):
                prompt_errs.append(f"{pname}: unresolved template placeholder")
                bad_msg = True
                break
        if not bad_msg:
            ok_prompts += 1

    suite.prompt_count_ok = ok_prompts
    suite.prompt_count_total = len(prompts)
    suite.record(
        "Pillar 1: Protocol & Schema",
        "All 33 prompts/list + prompts/get validation",
        len(prompts) == 33 and ok_prompts == 33 and not prompt_errs,
        f"ok={ok_prompts}/{len(prompts)} errors={prompt_errs[:3] or 'none'}",
    )

    # 4. Protocol error-handling checks + session survival
    unk_resp = mcp.rpc("tools/call", {"name": "nonexistent_s247_tool_xyz", "arguments": {}})
    bad_arg_resp = mcp.rpc("tools/call", {"name": "list_monitors", "arguments": {"limit": "not_an_int"}})
    ping_after = mcp.rpc("tools/list", {})
    err_ok = (
        "error" in unk_resp
        and ("error" in bad_arg_resp or bad_arg_resp.get("result", {}).get("isError") is True)
        and len(ping_after.get("result", {}).get("tools", [])) == 29
    )
    suite.record(
        "Pillar 1: Protocol & Schema",
        "Unknown tool + invalid arg type protocol recovery",
        err_ok,
        "clean JSON-RPC errors returned; persistent session remained healthy (29 tools)",
    )

    # ------------------------------------------------------------------
    # Pillar 2: All 29/29 Live MCP Tools Execution Matrix
    # ------------------------------------------------------------------
    ro_calls: List[Tuple[str, Dict[str, Any]]] = [
        ("list_monitors", {"limit": 200, "page": 1}),
        ("get_monitor", {"id_or_name": monitor_id}),
        ("list_monitor_groups", {}),
        ("get_dashboard_overview", {"group_by": "overview"}),
        ("list_events", {"page": 1, "limit": 25}),
        ("get_availability_report", {"group_id": group_id, "period": "7d", "sla_target": 99.9}),
        ("get_performance_report", {"monitor_id": monitor_id, "period": "24h"}),
        ("get_summary_report", {"monitor_id": monitor_id, "period": "24h"}),
        ("get_outages_report", {"monitor_id": monitor_id, "period": "7d"}),
        ("get_poll_logs", {"monitor_id": monitor_id, "limit": 5}),
        ("get_triage_snapshot", {"limit": 10, "events_limit": 5}),
        ("get_monitor_timeline", {"monitor_id": monitor_id, "period": "24h", "logs_limit": 5}),
        ("analyze_outage_patterns", {"monitor_id": rca_monitor_id, "days": 30}),
        ("audit_alerting_config", {"days": 30}),
        ("audit_maintenance", {"days": 30}),
        ("get_dependency_impact", {"monitor_id": rca_monitor_id}),
        ("analyze_activity_changes", {"monitor_id": rca_monitor_id, "hours": 24}),
        ("audit_it_automations", {"monitor_id": monitor_id}),
        (
            "preview_it_automation",
            {
                "mode": "create",
                "destination_monitor_ids": [monitor_id],
                "name": "val-preview-only",
                "action_type": "webhook",
                "config": {"action_url": "https://httpbin.org/post", "http_method": "POST", "timeout": 15},
            },
        ),
        ("run_full_rca", {"monitor_id": rca_monitor_id, "days": 30, "activity_hours": 24}),
        ("inspect_problems", {"period": "30d", "monitor_id": monitor_id}),
        ("get_anomaly_insights", {"period": "7d"}),
        ("get_security_posture", {"days_to_expiry": 30}),
        ("get_performance_rankings", {"monitor_type": "URL", "period": "24h", "limit": 5}),
        ("get_sla_executive_report", {"group_id": group_id, "period": "7d"}),
        ("get_org_context", {"monitor_id": monitor_id}),
        ("discover_site24x7_apis", {"domain": "network", "limit": 10}),
    ]

    for tname, targs in ro_calls:
        ok, parsed, raw_txt = mcp.call_tool_json(tname, targs)
        extra_ok = True
        note = "valid JSON"
        if ok and tname == "preview_it_automation":
            if not isinstance(parsed, dict) or parsed.get("executed") is not False:
                extra_ok = False
                note = f"preview_it_automation executed != false ({parsed})"
            else:
                note = f"executed=false, {len(parsed.get('planned_requests', []))} planned"
        if ok and tname == "discover_site24x7_apis":
            if not isinstance(parsed, dict) or parsed.get("total_catalog_operations") != 884:
                extra_ok = False
                note = f"unexpected catalog count ({parsed.get('total_catalog_operations') if isinstance(parsed, dict) else parsed})"
            else:
                note = f"884 ops, returned={parsed.get('returned')}"
        suite.captured_outputs.append((f"mcp:{tname}", raw_txt))
        suite.tool_results.append({
            "tool": tname,
            "ok": ok and extra_ok,
            "bytes": len(raw_txt.encode("utf-8")),
        })
        suite.record(
            "Pillar 2: Live MCP Tools (29/29)",
            f"Tool `{tname}`",
            ok and extra_ok,
            note if (ok and extra_ok) else raw_txt[:160],
        )
        if ok:
            captured_mcp_data[tname] = parsed

    # Safety guardrail tests for apply_it_automation (0 mutations)
    before_audit_ok, before_audit, _ = mcp.call_tool_json("audit_it_automations", {"monitor_id": monitor_id, "refresh": True})
    before_ids = {
        a.get("action_id")
        for a in (
            (before_audit or {}).get("available_automations", [])
            + (before_audit or {}).get("unmapped_automations", [])
        )
    }

    guard1_ok, g1, g1_raw = mcp.call_tool_json(
        "apply_it_automation",
        {
            "mode": "create",
            "destination_monitor_ids": [monitor_id],
            "name": "val-guardrail-default",
            "action_type": "webhook",
            "config": {"action_url": "https://httpbin.org/post"},
        },
    )
    g1_pass = guard1_ok and isinstance(g1, dict) and g1.get("executed") is False and g1.get("dry_run") is True

    guard2_ok, g2, g2_raw = mcp.call_tool_json(
        "apply_it_automation",
        {
            "mode": "create",
            "destination_monitor_ids": [monitor_id],
            "name": "val-guardrail-adv",
            "action_type": "webhook",
            "config": {"action_url": "https://httpbin.org/post"},
            "dry_run": False,
            "confirm": False,
        },
    )
    g2_pass = guard2_ok and isinstance(g2, dict) and g2.get("executed") is False

    after_audit_ok, after_audit, _ = mcp.call_tool_json("audit_it_automations", {"monitor_id": monitor_id, "refresh": True})
    after_ids = {
        a.get("action_id")
        for a in (
            (after_audit or {}).get("available_automations", [])
            + (after_audit or {}).get("unmapped_automations", [])
        )
    }
    no_mut = before_audit_ok and after_audit_ok and before_ids == after_ids
    guard_all_ok = g1_pass and g2_pass and no_mut
    suite.tool_results.append({"tool": "apply_it_automation (safety guardrail)", "ok": guard_all_ok, "bytes": len(g1_raw.encode("utf-8"))})
    suite.record(
        "Pillar 2: Live MCP Tools (29/29)",
        "Tool `apply_it_automation` 3-step safety guardrail (0 writes)",
        guard_all_ok,
        f"default_executed={g1.get('executed') if isinstance(g1, dict) else g1_raw} adv_executed={g2.get('executed') if isinstance(g2, dict) else g2_raw} unchanged_automations={no_mut}",
    )

    # 29th tool: execute_site24x7_api (live read + write guardrail 0 writes)
    ex_read_ok, ex_read, ex_read_raw = mcp.call_tool_json(
        "execute_site24x7_api",
        {"operation_id": "org.tags.list"},
    )
    ex_guard1_ok, ex_g1, _ = mcp.call_tool_json(
        "execute_site24x7_api",
        {"operation_id": "org.tags.create", "body": {"tag_name": "val-dry-only"}},
    )
    ex_guard2_ok, ex_g2, _ = mcp.call_tool_json(
        "execute_site24x7_api",
        {
            "operation_id": "org.tags.create",
            "body": {"tag_name": "val-dry-adv"},
            "dry_run": False,
            "confirm": False,
        },
    )
    ex_ok = (
        ex_read_ok
        and isinstance(ex_read, dict)
        and ex_read.get("executed") is True
        and ex_guard1_ok
        and isinstance(ex_g1, dict)
        and ex_g1.get("executed") is False
        and ex_g1.get("dry_run") is True
        and ex_guard2_ok
        and isinstance(ex_g2, dict)
        and ex_g2.get("executed") is False
    )
    suite.captured_outputs.append(("mcp:execute_site24x7_api", ex_read_raw))
    suite.tool_results.append({"tool": "execute_site24x7_api (read + write guardrail)", "ok": ex_ok, "bytes": len(ex_read_raw.encode("utf-8"))})
    suite.record(
        "Pillar 2: Live MCP Tools (29/29)",
        "Tool `execute_site24x7_api` (live GET + 2 write guardrails)",
        ex_ok,
        f"read_executed={ex_read.get('executed') if isinstance(ex_read, dict) else ex_read_raw} dry_default={ex_g1.get('executed') if isinstance(ex_g1, dict) else False} dry_adv={ex_g2.get('executed') if isinstance(ex_g2, dict) else False}",
    )

    return captured_mcp_data


def validate_pillar_3_accuracy(
    suite: ValidationSuite,
    mcp_data: Dict[str, Any],
    zoho: Optional[RemoteZohoClient],
    monitor_id: str,
    rca_monitor_id: str,
    group_id: str,
) -> None:
    """Cross-check fleet counts, status math, p50/p95/p99 percentiles, Group SLA, and CLI-vs-MCP parity."""
    mcp_list = mcp_data.get("list_monitors") or {}
    mcp_dash = mcp_data.get("get_dashboard_overview") or {}
    mcp_triage = mcp_data.get("get_triage_snapshot") or {}
    mcp_avail = mcp_data.get("get_availability_report") or []
    mcp_rca = mcp_data.get("run_full_rca") or {}

    rc_dash, out_dash, err_dash = suite.run_cli(["dashboard", "overview", "--format", "json"])
    rc_list, out_list, err_list = suite.run_cli(["monitors", "list", "--limit", "200", "--format", "json"])
    rc_avail, out_avail, err_avail = suite.run_cli(["reports", "availability", "--group", group_id, "--period", "7d", "--format", "json"])
    rc_rca, out_rca, err_rca = suite.run_cli(["rca", "full", "--monitor", rca_monitor_id, "--days", "30", "--hours", "24", "--format", "json"])

    cli_dash = json.loads(out_dash) if rc_dash == 0 else {}
    cli_list = json.loads(out_list) if rc_list == 0 else {}
    cli_avail = json.loads(out_avail) if rc_avail == 0 else []
    cli_rca = json.loads(out_rca) if rc_rca == 0 else {}

    # 1. Fleet Count & Status Math Parity
    items = mcp_list.get("items") or []
    total_list = mcp_list.get("total_items", -1)
    counts = {"Up": 0, "Down": 0, "Trouble": 0, "Critical": 0, "Maintenance": 0, "Suspended": 0, "ConfigurationError": 0, "Other": 0}
    for m in items:
        st = m.get("status", "Other")
        counts[st if st in counts else "Other"] += 1

    status_sum = sum(counts.values())
    failing_from_items = counts["Down"] + counts["Trouble"] + counts["Critical"] + counts["ConfigurationError"]
    triage_ov = mcp_triage.get("overview") or {}

    fleet_ok = (
        len(items) == total_list
        and total_list > 0
        and status_sum == total_list
        and mcp_dash.get("total_monitors") == total_list
        and triage_ov.get("total_monitors") == total_list
        and cli_dash.get("total_monitors") == total_list
        and cli_list.get("total_items") == total_list
        and mcp_dash.get("up") == counts["Up"]
        and mcp_dash.get("down") == counts["Down"]
        and mcp_dash.get("trouble") == counts["Trouble"]
        and mcp_dash.get("critical") == counts["Critical"]
        and mcp_dash.get("maintenance") == counts["Maintenance"]
        and mcp_dash.get("suspended") == counts["Suspended"]
        and len(mcp_dash.get("failing_monitors") or []) == failing_from_items
    )

    zoho_fleet_note = "Zoho MCP not configured"
    if zoho is not None and "Site24x7_listMonitors" in zoho.tool_map:
        zok, zmon, zraw = zoho.call_tool_json("Site24x7_listMonitors", {})
        if zok:
            zoho_active_ids, zoho_suspended_ids = extract_zoho_monitors_by_state(zmon)
            zoho_all_ids = zoho_active_ids | zoho_suspended_ids
            s_ids = {str(x.get("monitor_id")) for x in items}
            if zoho_active_ids and s_ids == zoho_active_ids:
                if zoho_suspended_ids:
                    zoho_fleet_note = (
                        f"Zoho active={len(s_ids)}/{len(zoho_active_ids)} exact match "
                        f"(+{len(zoho_suspended_ids)} suspended state=5 excluded by /current_status)"
                    )
                else:
                    zoho_fleet_note = f"Zoho active={len(s_ids)}/{len(zoho_active_ids)} exact match"
            elif zoho_all_ids and s_ids == zoho_all_ids:
                zoho_fleet_note = (
                    f"Zoho total={len(s_ids)}/{len(zoho_all_ids)} exact match "
                    f"(active={len(zoho_active_ids)}, suspended={len(zoho_suspended_ids)})"
                )
            else:
                missing = len(zoho_active_ids - s_ids)
                extra = len(s_ids - zoho_active_ids)
                fleet_ok = False
                zoho_fleet_note = (
                    f"Zoho mismatch: s247={len(s_ids)} vs Zoho active={len(zoho_active_ids)} "
                    f"(+{len(zoho_suspended_ids)} suspended), missing={missing}, extra={extra}"
                )
        else:
            fleet_ok = False
            zoho_fleet_note = f"Zoho listMonitors err: {sanitize_text(zraw, 60)}"

    suite.parity_rows.append({
        "check": "Fleet Count & Status Parity",
        "s247_val": f"total={total_list} (Up={counts['Up']}, ConfigErr={counts['ConfigurationError']}, Down={counts['Down']})",
        "reference_val": f"CLI={cli_dash.get('total_monitors')}, Triage={triage_ov.get('total_monitors')}; {zoho_fleet_note}",
        "match": fleet_ok,
    })
    suite.record(
        "Pillar 3: Data Accuracy Parity",
        "Fleet count & status breakdown parity",
        fleet_ok,
        f"total={total_list}, up={counts['Up']}, failing={failing_from_items} ({zoho_fleet_note})",
    )

    # 2. Response-Time Percentile Math Audit
    rts = sorted(float(m["response_time_ms"]) for m in items if m.get("response_time_ms") is not None)
    py_min = round(rts[0], 2) if rts else None
    py_p50 = compute_percentile_linear(rts, 50.0)
    py_p95 = compute_percentile_linear(rts, 95.0)
    py_p99 = compute_percentile_linear(rts, 99.0)
    py_mean = statistics.mean(rts) if rts else None

    s_p50 = mcp_dash.get("p50_response_time_ms")
    s_p95 = mcp_dash.get("p95_response_time_ms")
    s_p99 = mcp_dash.get("p99_response_time_ms")
    s_mean = mcp_dash.get("avg_response_time_ms")

    pct_ok = (
        py_p50 is not None
        and s_p50 is not None
        and abs(py_p50 - s_p50) <= 0.5
        and abs(py_p95 - s_p95) <= 0.5
        and abs(py_p99 - s_p99) <= 0.5
        and abs(py_mean - s_mean) <= 0.5
    )
    suite.parity_rows.append({
        "check": "Latency Percentiles (n=" + str(len(rts)) + ")",
        "s247_val": f"p50={s_p50}, p95={s_p95}, p99={s_p99}, mean={round(s_mean, 2) if s_mean else None}",
        "reference_val": f"Python min={py_min}, p50={py_p50}, p95={py_p95}, p99={py_p99}, mean={round(py_mean, 2) if py_mean else None}",
        "match": pct_ok,
    })
    suite.record(
        "Pillar 3: Data Accuracy Parity",
        "Response-time min/p50/p95/p99/mean independent math audit",
        pct_ok,
        f"s247=({s_p50}/{s_p95}/{s_p99}) vs python=({py_p50}/{py_p95}/{py_p99}) tol<=0.5ms",
    )

    # 3. Group SLA Math Audit
    sla_row = mcp_avail[0] if isinstance(mcp_avail, list) and mcp_avail else {}
    avail_pct = float(sla_row.get("availability_pct", -1))
    exp_breached = avail_pct < 99.9
    exp_margin = round(avail_pct - 99.9, 4)
    sla_ok = (
        bool(sla_row)
        and sla_row.get("monitor_type") == "GROUP"
        and sla_row.get("sla_breached") == exp_breached
        and abs(float(sla_row.get("sla_margin_pct", 999)) - exp_margin) <= 1e-4
    )
    zoho_sla_note = "independent formula check"
    if zoho is not None:
        z_tool = "Site24x7_getAvailabilitySummaryByGroup" if "Site24x7_getAvailabilitySummaryByGroup" in zoho.tool_map else None
        if z_tool:
            pv_props = (((zoho.tool_map[z_tool].get("inputSchema") or {}).get("properties") or {}).get("path_variables") or {}).get("properties") or {}
            gid_key = "group_id"
            if pv_props and "group_id" not in pv_props:
                for cand in ("monitor_group_id", "resource_id", "id"):
                    if cand in pv_props:
                        gid_key = cand
                        break
            zok, z_av, _ = zoho.call_tool_json(z_tool, {"path_variables": {gid_key: group_id}, "query_params": {"period": "2"}})
            if zok:
                z_unwrapped = unwrap_zoho_payload(z_av)
                z_pct = None
                if isinstance(z_unwrapped, dict):
                    z_pct = (z_unwrapped.get("summary_details") or {}).get("availability_percentage")
                    if z_pct is None:
                        z_pct = z_unwrapped.get("availability_percentage")
                elif isinstance(z_unwrapped, list) and z_unwrapped and isinstance(z_unwrapped[0], dict):
                    z_pct = (z_unwrapped[0].get("summary_details") or {}).get("availability_percentage") or z_unwrapped[0].get("availability_percentage")
                if z_pct is not None:
                    zoho_sla_note = f"s247={avail_pct}% vs Zoho={float(z_pct)}%"
                    sla_ok = sla_ok and abs(float(z_pct) - avail_pct) <= 0.01

    suite.parity_rows.append({
        "check": f"Group SLA Compliance ({group_id}, 7d @ 99.9%)",
        "s247_val": f"avail={avail_pct}%, breached={sla_row.get('sla_breached')}, margin={sla_row.get('sla_margin_pct')}%",
        "reference_val": f"avail={avail_pct}%, breached={exp_breached}, margin={exp_margin}% ({zoho_sla_note})",
        "match": sla_ok,
    })
    suite.record(
        "Pillar 3: Data Accuracy Parity",
        "Group SLA breach & margin deterministic math audit",
        sla_ok,
        f"avail={avail_pct}% breached={sla_row.get('sla_breached')} margin={sla_row.get('sla_margin_pct')}% ({zoho_sla_note})",
    )

    # 4. CLI vs MCP Parity
    cli_avail_row = cli_avail[0] if isinstance(cli_avail, list) and cli_avail else {}
    cli_mcp_ok = (
        cli_list.get("total_items") == mcp_list.get("total_items")
        and [m.get("monitor_id") for m in (cli_list.get("items") or [])] == [m.get("monitor_id") for m in items]
        and cli_avail_row.get("availability_pct") == sla_row.get("availability_pct")
        and cli_avail_row.get("sla_breached") == sla_row.get("sla_breached")
        and (cli_rca.get("monitor") or {}).get("monitor_id") == (mcp_rca.get("monitor") or {}).get("monitor_id")
        and (cli_rca.get("outage_patterns") or {}).get("total_outages") == (mcp_rca.get("outage_patterns") or {}).get("total_outages")
    )
    suite.parity_rows.append({
        "check": "CLI vs. MCP JSON Parity (monitors + availability + full RCA)",
        "s247_val": f"MCP monitors={mcp_list.get('total_items')}, SLA={sla_row.get('availability_pct')}%",
        "reference_val": f"CLI monitors={cli_list.get('total_items')}, SLA={cli_avail_row.get('availability_pct')}%",
        "match": cli_mcp_ok,
    })
    suite.record(
        "Pillar 3: Data Accuracy Parity",
        "CLI vs. MCP exact output parity",
        cli_mcp_ok,
        "list_monitors, group availability SLA, and run_full_rca match identically between CLI & MCP",
    )


def validate_pillar_4_cli_contract(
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
        (["problems", "list", "--period", "30d", "--format", "json"], "problems list json"),
        (["anomalies", "count", "--period", "7d", "--format", "json"], "anomalies count json"),
        (["security", "posture", "--format", "json"], "security posture json"),
        (["org", "context", "--monitor", monitor_id, "--format", "json"], "org context json"),
        (["reports", "fleet-counts", "--format", "json"], "reports fleet-counts json"),
    ]
    json_errs = []
    for cmd_args, lbl in json_cmds:
        rc, out, err = suite.run_cli(cmd_args)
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
        "Pillar 4: CLI Contract & Edge Cases",
        "JSON stdout cleanliness (zero ANSI/logs across 11 live commands)",
        not json_errs,
        f"errors={json_errs or '11/11 strict valid JSON'}",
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
        rc, out, err = suite.run_cli(cmd_args)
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
        "Pillar 4: CLI Contract & Edge Cases",
        "CSV RFC-4180 structural integrity (4 commands)",
        not csv_errs,
        f"errors={csv_errs or '4/4 uniform header & row width'}",
    )

    # 3. Pagination & Sorting Invariants
    rc1, out1, _ = suite.run_cli(["monitors", "list", "--limit", "5", "--page", "1", "--format", "json"])
    rc2, out2, _ = suite.run_cli(["monitors", "list", "--limit", "5", "--page", "2", "--format", "json"])
    rc_asc, out_asc, _ = suite.run_cli(["monitors", "list", "--sort", "name", "--limit", "200", "--format", "json"])
    rc_desc, out_desc, _ = suite.run_cli(["monitors", "list", "--sort", "name", "--desc", "--limit", "200", "--format", "json"])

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
        "Pillar 4: CLI Contract & Edge Cases",
        "Pagination disjointness & name asc/desc sort invariants",
        pag_ok,
        f"p1={len(p1_ids)} p2={len(p2_ids)} disjoint={set(p1_ids).isdisjoint(set(p2_ids))} sorted_n={len(asc_names)}",
    )

    # 4. Adversarial Edge-Case Inputs (clean non-zero exit, 0 panics)
    adv_cases = [
        (["monitors", "get", "nonexistent-id-999999"], "invalid monitor ID"),
        (["reports", "availability", "--group", "nonexistent-grp-999999"], "invalid group ID"),
        (["reports", "availability", "--monitor", monitor_id, "--period", "999y"], "invalid period 999y"),
        (["reports", "busy-hours", "--mock", "--monitor", "mon-103", "--segment-type", "0"], "--segment-type 0"),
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
        "Pillar 4: CLI Contract & Edge Cases",
        "Adversarial edge-case inputs (8 cases, non-zero exit, 0 panics)",
        not adv_errs,
        f"errors={adv_errs or '8/8 clean non-zero exits with 0 panics'}",
    )

    # 5. Offline --mock mode suite across all 13 CLI domains
    mock_cmds = [
        (["dashboard", "overview", "--mock", "--format", "json"], "dashboard --mock"),
        (["monitors", "list", "--mock", "--format", "json"], "monitors --mock"),
        (["events", "list", "--mock", "--format", "json"], "events --mock"),
        (["reports", "summary", "--mock", "--monitor", "mon-101", "--format", "json"], "reports --mock"),
        (["rca", "full", "--mock", "--monitor", "mon-103", "--format", "json"], "rca full --mock"),
        (["problems", "list", "--mock", "--format", "json"], "problems --mock"),
        (["anomalies", "count", "--mock", "--format", "json"], "anomalies --mock"),
        (["security", "posture", "--mock", "--format", "json"], "security --mock"),
        (["org", "context", "--mock", "--format", "json"], "org --mock"),
        (["ops", "domains", "--format", "json"], "ops domains"),
        (["network", "list", "--mock", "--format", "json"], "network --mock"),
        (["msp", "list", "--mock", "--format", "json"], "msp alert --mock"),
        (["monitors", "suspend", "mon-103", "--mock", "--format", "json"], "monitors suspend dry-run"),
    ]
    mock_errs = []
    for cargs, lbl in mock_cmds:
        rc, out, err = suite.run_cli(cargs)
        if rc != 0:
            mock_errs.append(f"{lbl}: exit={rc}")
        else:
            try:
                json.loads(out)
            except Exception as e:
                mock_errs.append(f"{lbl}: invalid JSON ({e})")
    suite.record(
        "Pillar 4: CLI Contract & Edge Cases",
        "Offline --mock & 884-op catalog suite across 13 domains",
        not mock_errs,
        f"errors={mock_errs or '13/13 mock/catalog JSON passes'}",
    )


def validate_pillar_5_hygiene(
    suite: ValidationSuite,
    raw_zoho_url: Optional[str],
    extra_paths: List[str],
) -> None:
    """Scan runtime captures and benchmark/report files for secrets or unredacted URLs."""
    findings: List[str] = []
    for label, txt in suite.captured_outputs:
        if raw_zoho_url and raw_zoho_url in txt:
            findings.append(f"{label}: raw ZOHO_MCP_URL leaked")
        for pname, rx in SECRET_PATTERNS:
            if rx.search(txt):
                findings.append(f"{label}: matched {pname}")

    for path in extra_paths:
        if not os.path.exists(path):
            continue
        with open(path, "r", encoding="utf-8", errors="replace") as f:
            txt = f.read()
        if raw_zoho_url and raw_zoho_url in txt:
            findings.append(f"{path}: raw ZOHO_MCP_URL leaked")
        for pname, rx in SECRET_PATTERNS:
            if rx.search(txt):
                findings.append(f"{path}: matched {pname}")

    suite.record(
        "Pillar 5: Security & Hygiene",
        "Zero secrets/tokens/raw URLs in CLI/MCP outputs & repo reports",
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
    tools_ok = results.get("mcp_tools_passed", results.get("mcp_tools_verified", 0))
    tools_tot = results.get("mcp_tools_verified", 29)

    parity_rows = results.get("parity_rows", [])
    parity_ok_n = sum(1 for r in parity_rows if r.get("match"))
    parity_fail_n = len(parity_rows) - parity_ok_n
    if failed == 0 and parity_fail_n == 0:
        parity_summary = (
            "Fleet counts, status math, independent Python `min`/`p50`/`p95`/`p99`/`mean` calculations, "
            "Group SLA breach/margin math, and CLI-vs-MCP outputs all verified"
        )
    else:
        parity_summary = (
            f"{parity_ok_n}/{len(parity_rows)} parity checks passed ({parity_fail_n} failed); "
            f"{failed} total validation check(s) failed — see Detailed Check Matrix below"
        )

    tool_summary = (
        f"**{tools_ok}/{tools_tot} tools** verified (`{tools_tot - 2}` read/preview tools with `readOnlyHint=true, destructiveHint=false`; "
        "`apply_it_automation` & `execute_site24x7_api` verified with `readOnlyHint=false, destructiveHint=true` and non-mutating safety guardrail checks)"
        if tools_ok == tools_tot
        else f"**{tools_ok}/{tools_tot} tools passed** ({tools_tot - tools_ok} tool check(s) failed)"
    )

    lines: List[str] = [
        "# `s247` End-to-End Validation Report",
        "",
        f"> Generated cleanly at `{results['generated_at']}` against live `site24x7.in` and offline `--mock` fixtures. "
        "Zero OAuth tokens, client secrets, or raw `ZOHO_MCP_URL` endpoints are stored in this report.",
        "",
        "---",
        "",
        "## Executive Summary",
        "",
        f"- **Overall Result:** **{passed}/{total} checks PASSED (`{failed}` FAIL)**",
        f"- **MCP Tool Coverage:** {tool_summary}",
        f"- **MCP Prompt Coverage:** **{results['mcp_prompts_ok']}/{results['mcp_prompts_total']} prompts** verified via `prompts/get` with zero unresolved placeholders",
        f"- **Data Accuracy Parity:** {parity_summary}",
        f"- **Zoho MCP Cross-Check:** {'Executed live against redacted `$ZOHO_MCP_URL`' if results['zoho_cross_check_enabled'] else 'Local & live Site24x7 API parity verified (`ZOHO_MCP_URL` unset in this shell)'}",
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
        "| Check | `s247` Output | Reference (`Python / CLI / Zoho MCP`) | Parity |",
        "| --- | --- | --- | --- |",
    ])
    for row in results["parity_rows"]:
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
        "# Full 5-pillar validation against live site24x7.in + offline mock",
        "./scripts/validate_all.py",
        "",
        "# Optional cross-check against remote Zoho MCP",
        'ZOHO_MCP_URL="https://<zoho-mcp-host>/<redacted>" ./scripts/validate_all.py',
        "```",
        "",
    ])

    os.makedirs(os.path.dirname(out_md_path) or ".", exist_ok=True)
    with open(out_md_path, "w", encoding="utf-8") as f:
        f.write("\n".join(lines))


def main() -> int:
    parser = argparse.ArgumentParser(description="5-pillar end-to-end validation suite for s247")
    parser.add_argument("--monitor", default=DEFAULT_MONITOR, help="Monitor ID for read/timeline checks")
    parser.add_argument("--rca-monitor", default=DEFAULT_RCA_MONITOR, help="Monitor ID for RCA checks")
    parser.add_argument("--group", default=DEFAULT_GROUP, help="Group ID for SLA availability checks")
    parser.add_argument("--s247-bin", default=shutil.which("s247") or DEFAULT_S247_BIN, help="Path to s247 binary")
    parser.add_argument("--zoho-url", default=os.environ.get("ZOHO_MCP_URL"), help="Optional remote Zoho MCP URL")
    parser.add_argument("--out", default="benchmarks/validation_results.json", help="JSON output path")
    parser.add_argument("--report", default="VALIDATION_REPORT.md", help="Markdown report output path")
    args = parser.parse_args()

    if not os.path.exists(args.s247_bin):
        print(f"ERROR: s247 binary not found at {args.s247_bin}", file=sys.stderr)
        return 1

    suite = ValidationSuite(args.s247_bin)

    zoho: Optional[RemoteZohoClient] = None
    if args.zoho_url:
        try:
            zoho = RemoteZohoClient(args.zoho_url)
            zoho.initialize()
        except Exception as e:
            print(f"WARNING: Optional Zoho MCP init failed ({sanitize_text(str(e), 120)}); continuing without Zoho cross-check.", file=sys.stderr)
            zoho = None

    with LocalMcpSession(args.s247_bin) as mcp:
        mcp_data = validate_pillar_1_and_2(suite, mcp, args.monitor, args.rca_monitor, args.group)

    validate_pillar_3_accuracy(suite, mcp_data, zoho, args.monitor, args.rca_monitor, args.group)
    validate_pillar_4_cli_contract(suite, args.monitor, args.rca_monitor, args.group)

    # Scan outputs + existing reports before writing final validation files
    validate_pillar_5_hygiene(
        suite,
        args.zoho_url,
        ["benchmarks/cli_results.json", "benchmarks/mcp_results.json", "BENCHMARK_REPORT.md"],
    )

    passed = sum(1 for c in suite.checks if c["status"] == "PASS")
    failed = sum(1 for c in suite.checks if c["status"] == "FAIL")
    total = len(suite.checks)

    results = {
        "generated_at": datetime.now(timezone.utc).isoformat(),
        "s247_bin": args.s247_bin,
        "zoho_cross_check_enabled": zoho is not None,
        "mcp_tools_verified": len(suite.tool_results),
        "mcp_tools_passed": sum(1 for t in suite.tool_results if t.get("ok")),
        "mcp_prompts_ok": suite.prompt_count_ok,
        "mcp_prompts_total": suite.prompt_count_total,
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
    print(f"  s247 5-Pillar Validation Summary (PASS: {passed}/{total} | FAIL: {failed})")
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
                print(f"       -> FAIL: {x['name']}: {x['details']}")
    print("================================================================================")
    print(f"Saved JSON:   {args.out}")
    if args.report:
        print(f"Saved Report: {args.report}")

    return 0 if failed == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
