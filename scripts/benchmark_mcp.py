#!/usr/bin/env python3
"""
Head-to-head benchmarking suite comparing local `s247` MCP (stdio Rust)
against remote Zoho MCP ($ZOHO_MCP_URL) across context overhead and 5 workflows.

Stdlib only (Python 3.9+). Zero third-party dependencies.
Never writes ZOHO_MCP_URL secrets or OAuth tokens to output files.
"""
from __future__ import annotations

import argparse
import json
import math
import os
import re
import shutil
import statistics
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from datetime import datetime, timezone
from typing import Any, Dict, List, Optional, Tuple


DEFAULT_S247_BIN = "/Users/austincelestia/.cargo/bin/s247"
DEFAULT_MONITOR = "77012000000004049"
DEFAULT_RCA_MONITOR = "77012000000004334"
DEFAULT_GROUP = "77012000000004538"


def redact_url(raw: Optional[str]) -> Optional[str]:
    if not raw:
        return None
    return "https://<zoho-mcp-host>/<redacted>"


def sanitize_text(msg: Optional[str], limit: int = 160) -> str:
    if not msg:
        return ""
    cleaned = re.sub(r"https?://[^\s\"'<>]+", "https://<redacted-url>", msg)
    cleaned = re.sub(r"1000\.[A-Za-z0-9._-]+", "<redacted-token>", cleaned)
    cleaned = " ".join(cleaned.split())
    return cleaned[:limit]


def est_tokens(byte_count: int) -> int:
    return math.ceil(byte_count / 4) if byte_count > 0 else 0


def percentile(sorted_vals: List[float], pct: float) -> float:
    if not sorted_vals:
        return 0.0
    if len(sorted_vals) == 1:
        return round(sorted_vals[0], 2)
    idx = (len(sorted_vals) - 1) * (pct / 100.0)
    lo = math.floor(idx)
    hi = math.ceil(idx)
    if lo == hi:
        return round(sorted_vals[lo], 2)
    frac = idx - lo
    return round(sorted_vals[lo] * (1.0 - frac) + sorted_vals[hi] * frac, 2)


def summarize_latencies(latencies_ms: List[float]) -> Dict[str, float]:
    if not latencies_ms:
        return {"min_ms": 0.0, "p50_ms": 0.0, "p95_ms": 0.0, "mean_ms": 0.0}
    s = sorted(latencies_ms)
    return {
        "min_ms": round(s[0], 2),
        "p50_ms": percentile(s, 50.0),
        "p95_ms": percentile(s, 95.0),
        "mean_ms": round(statistics.mean(s), 2),
    }


def extract_tool_payload_bytes(result: Dict[str, Any]) -> int:
    content = result.get("content") or []
    total = 0
    for block in content:
        if isinstance(block, dict):
            txt = block.get("text")
            if isinstance(txt, str):
                total += len(txt.encode("utf-8"))
            else:
                total += len(json.dumps(block).encode("utf-8"))
    if total == 0:
        total = len(json.dumps(result).encode("utf-8"))
    return total


class LocalStdioMcpClient:
    """Persistent JSON-RPC 2.0 client over stdio to `s247 mcp`."""

    def __init__(self, bin_path: str, mock: bool = False) -> None:
        self.bin_path = bin_path
        self.mock = mock
        self.proc: Optional[subprocess.Popen[str]] = None
        self._next_id = 1
        self.tools: List[Dict[str, Any]] = []

    def __enter__(self) -> "LocalStdioMcpClient":
        cmd = [self.bin_path, "mcp"]
        if self.mock:
            cmd.append("--mock")
        self.proc = subprocess.Popen(
            cmd,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            bufsize=1,
        )
        self._initialize()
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

    def _send(self, msg: Dict[str, Any]) -> None:
        assert self.proc is not None and self.proc.stdin is not None
        self.proc.stdin.write(json.dumps(msg) + "\n")
        self.proc.stdin.flush()

    def _read_until_id(self, req_id: int) -> Dict[str, Any]:
        assert self.proc is not None and self.proc.stdout is not None
        while True:
            line = self.proc.stdout.readline()
            if not line:
                stderr_txt = self.proc.stderr.read() if self.proc.stderr else ""
                raise RuntimeError(f"s247 mcp EOF waiting for id={req_id}: {stderr_txt[:400]}")
            line = line.strip()
            if not line:
                continue
            obj = json.loads(line)
            if obj.get("id") == req_id:
                return obj

    def rpc(self, method: str, params: Optional[Dict[str, Any]] = None) -> Tuple[Dict[str, Any], float, int]:
        req_id = self._next_id
        self._next_id += 1
        payload: Dict[str, Any] = {"jsonrpc": "2.0", "id": req_id, "method": method}
        if params is not None:
            payload["params"] = params
        t0 = time.perf_counter()
        self._send(payload)
        resp = self._read_until_id(req_id)
        elapsed_ms = (time.perf_counter() - t0) * 1000.0
        raw_bytes = len(json.dumps(resp.get("result", resp)).encode("utf-8"))
        return resp, elapsed_ms, raw_bytes

    def _initialize(self) -> None:
        resp, _, _ = self.rpc(
            "initialize",
            {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "s247-benchmark", "version": "1.0"},
            },
        )
        if "error" in resp:
            raise RuntimeError(f"s247 mcp initialize error: {resp['error']}")
        self._send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def list_tools(self) -> Tuple[List[Dict[str, Any]], float, int]:
        resp, elapsed_ms, raw_bytes = self.rpc("tools/list", {})
        result = resp.get("result", {})
        tools = result.get("tools", [])
        self.tools = tools
        return tools, elapsed_ms, raw_bytes

    def call_tool(self, name: str, arguments: Dict[str, Any]) -> Tuple[bool, float, int, Optional[Dict[str, Any]], Optional[str]]:
        resp, elapsed_ms, _ = self.rpc("tools/call", {"name": name, "arguments": arguments})
        if "error" in resp:
            return False, elapsed_ms, len(json.dumps(resp["error"]).encode("utf-8")), None, str(resp["error"])
        result = resp.get("result", {})
        payload_bytes = extract_tool_payload_bytes(result)
        is_err = bool(result.get("isError"))
        parsed_json: Optional[Dict[str, Any]] = None
        err_msg: Optional[str] = None
        content = result.get("content") or []
        if content and isinstance(content[0], dict) and isinstance(content[0].get("text"), str):
            txt = content[0]["text"]
            if is_err:
                err_msg = txt[:240]
            else:
                try:
                    val = json.loads(txt)
                    if isinstance(val, dict):
                        parsed_json = val
                except Exception:
                    pass
        return (not is_err), elapsed_ms, payload_bytes, parsed_json, err_msg


class RemoteZohoMcpClient:
    """HTTP + SSE JSON-RPC 2.0 client for Zoho MCP ($ZOHO_MCP_URL)."""

    def __init__(self, endpoint_url: str, timeout_secs: float = 30.0) -> None:
        self.endpoint_url = endpoint_url
        self.timeout_secs = timeout_secs
        self._next_id = 1
        self.session_id: Optional[str] = None
        self.tools: List[Dict[str, Any]] = []
        self.tool_map: Dict[str, Dict[str, Any]] = {}

    def _parse_response_body(self, content_type: str, raw: str, target_id: Optional[int]) -> Dict[str, Any]:
        ct = (content_type or "").lower()
        stripped = raw.strip()
        if "text/event-stream" in ct or stripped.startswith("event:") or stripped.startswith("data:"):
            last_obj: Optional[Dict[str, Any]] = None
            data_buf: List[str] = []
            for line in raw.splitlines():
                s = line.strip()
                if s.startswith("data:"):
                    data_buf.append(s[5:].strip())
                elif s == "" and data_buf:
                    joined = "\n".join(data_buf)
                    data_buf.clear()
                    if joined == "[DONE]":
                        continue
                    try:
                        obj = json.loads(joined)
                        last_obj = obj
                        if target_id is None or obj.get("id") == target_id:
                            return obj
                    except Exception:
                        pass
            if data_buf:
                joined = "\n".join(data_buf)
                try:
                    obj = json.loads(joined)
                    last_obj = obj
                    if target_id is None or obj.get("id") == target_id:
                        return obj
                except Exception:
                    pass
            if last_obj is not None:
                return last_obj
            raise RuntimeError(f"Unparseable SSE payload from Zoho MCP: {stripped[:240]}")
        return json.loads(stripped)

    def rpc(self, method: str, params: Optional[Dict[str, Any]] = None, notify: bool = False) -> Tuple[Optional[Dict[str, Any]], float, int]:
        req_id = None if notify else self._next_id
        if not notify:
            self._next_id += 1
        body: Dict[str, Any] = {"jsonrpc": "2.0", "method": method}
        if req_id is not None:
            body["id"] = req_id
        if params is not None:
            body["params"] = params

        headers = {
            "Content-Type": "application/json",
            "Accept": "application/json, text/event-stream",
            "User-Agent": "s247-benchmark/1.0",
        }
        if self.session_id:
            headers["Mcp-Session-Id"] = self.session_id

        req = urllib.request.Request(
            self.endpoint_url,
            data=json.dumps(body).encode("utf-8"),
            headers=headers,
            method="POST",
        )
        t0 = time.perf_counter()
        try:
            with urllib.request.urlopen(req, timeout=self.timeout_secs) as resp:
                elapsed_ms = (time.perf_counter() - t0) * 1000.0
                sid = resp.headers.get("Mcp-Session-Id") or resp.headers.get("mcp-session-id")
                if sid:
                    self.session_id = sid
                raw = resp.read().decode("utf-8", errors="replace")
                if notify or not raw.strip():
                    return None, elapsed_ms, 0
                parsed = self._parse_response_body(resp.headers.get("Content-Type", ""), raw, req_id)
                raw_bytes = len(json.dumps(parsed.get("result", parsed)).encode("utf-8"))
                return parsed, elapsed_ms, raw_bytes
        except urllib.error.HTTPError as e:
            elapsed_ms = (time.perf_counter() - t0) * 1000.0
            err_body = e.read().decode("utf-8", errors="replace")[:240]
            return {"error": {"code": e.code, "message": f"HTTP {e.code}: {err_body}"}}, elapsed_ms, len(err_body.encode("utf-8"))
        except Exception as e:
            elapsed_ms = (time.perf_counter() - t0) * 1000.0
            return {"error": {"code": -1, "message": str(e)[:240]}}, elapsed_ms, 0

    def initialize(self) -> None:
        resp, _, _ = self.rpc(
            "initialize",
            {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "s247-benchmark", "version": "1.0"},
            },
        )
        if resp and "error" in resp:
            raise RuntimeError(f"Zoho MCP initialize failed: {resp['error']}")
        try:
            self.rpc("notifications/initialized", notify=True)
        except Exception:
            pass

    def list_tools(self) -> Tuple[List[Dict[str, Any]], float, int]:
        resp, elapsed_ms, raw_bytes = self.rpc("tools/list", {})
        if not resp or "error" in resp:
            err = (resp or {}).get("error")
            raise RuntimeError(f"Zoho MCP tools/list failed: {err}")
        tools = resp.get("result", {}).get("tools", [])
        self.tools = tools
        self.tool_map = {t["name"]: t for t in tools if isinstance(t, dict) and "name" in t}
        return tools, elapsed_ms, raw_bytes

    def resolve_tool(self, candidates: List[str], keywords: Optional[List[str]] = None) -> Optional[str]:
        for c in candidates:
            if c in self.tool_map:
                return c
        lower_map = {k.lower(): k for k in self.tool_map}
        for c in candidates:
            if c.lower() in lower_map:
                return lower_map[c.lower()]
        if keywords:
            for k_orig in self.tool_map:
                kl = k_orig.lower()
                if all(kw.lower() in kl for kw in keywords):
                    return k_orig
        return None

    def build_args(self, tool_name: str, values: Dict[str, Any]) -> Dict[str, Any]:
        """Introspect Zoho MCP inputSchema (path_variables, query_params, or flat)."""
        schema = self.tool_map.get(tool_name, {}).get("inputSchema", {}) or {}
        props = schema.get("properties", {}) or {}

        # Respect explicit Zoho MCP wrapper payloads (`query_params` / `path_variables` / `body` / `headers`)
        wrapper_keys = ("path_variables", "query_params", "body", "headers")
        if any(wk in values for wk in wrapper_keys):
            args = {}
            for wk in wrapper_keys:
                if wk not in values:
                    continue
                if props and wk not in props:
                    continue
                val = values[wk]
                if wk == "path_variables" and isinstance(val, dict):
                    sub_props = (props.get("path_variables") or {}).get("properties") or {}
                    if sub_props and "monitor_id" in val and "monitor_id" not in sub_props:
                        mapped = dict(val)
                        mid = mapped.pop("monitor_id")
                        for alias in ("resource_id", "id"):
                            if alias in sub_props:
                                mapped[alias] = mid
                                break
                        else:
                            mapped["monitor_id"] = mid
                        args[wk] = mapped
                        continue
                args[wk] = dict(val) if isinstance(val, dict) else val
            return args

        if not props:
            return dict(values)

        args: Dict[str, Any] = {}
        assigned_keys = set()

        for wrapper_key in wrapper_keys:
            sub = props.get(wrapper_key)
            if isinstance(sub, dict) and isinstance(sub.get("properties"), dict):
                sub_props = sub["properties"]
                bucket: Dict[str, Any] = {}
                for pk in sub_props:
                    if pk in values:
                        bucket[pk] = values[pk]
                        assigned_keys.add(pk)
                    elif wrapper_key == "path_variables":
                        # Map common alias IDs cleanly if schema names the path param differently
                        if pk in ("monitor_id", "resource_id", "id") and "monitor_id" in values:
                            bucket[pk] = values["monitor_id"]
                            assigned_keys.add("monitor_id")
                        elif pk in ("group_id", "monitor_group_id", "id") and "group_id" in values:
                            bucket[pk] = values["group_id"]
                            assigned_keys.add("group_id")
                if bucket:
                    args[wrapper_key] = bucket

        for k, v in values.items():
            if k in props and k not in wrapper_keys:
                args[k] = v
                assigned_keys.add(k)

        # Fallback: if schema has wrapper objects without enumerated sub-properties, place into query_params/path_variables
        if not assigned_keys and values:
            if "path_variables" in props and any(k in values for k in ("monitor_id", "group_id")):
                pv: Dict[str, Any] = {}
                qp: Dict[str, Any] = {}
                for k, v in values.items():
                    if k in ("monitor_id", "group_id"):
                        pv[k] = v
                    else:
                        qp[k] = v
                if pv:
                    args["path_variables"] = pv
                if qp and "query_params" in props:
                    args["query_params"] = qp
            elif "query_params" in props:
                args["query_params"] = dict(values)
            else:
                args = dict(values)

        return args

    def call_tool(self, tool_name: str, values: Dict[str, Any]) -> Tuple[bool, float, int, Optional[str]]:
        args = self.build_args(tool_name, values)
        resp, elapsed_ms, _ = self.rpc("tools/call", {"name": tool_name, "arguments": args})
        if resp is None:
            return False, elapsed_ms, 0, "Empty response"
        if "error" in resp:
            err = str(resp["error"])[:240]
            return False, elapsed_ms, len(err.encode("utf-8")), err
        result = resp.get("result", {})
        payload_bytes = extract_tool_payload_bytes(result)
        is_err = bool(result.get("isError"))
        err_msg = None
        if is_err:
            content = result.get("content") or []
            if content and isinstance(content[0], dict):
                err_msg = str(content[0].get("text", result))[:240]
            else:
                err_msg = str(result)[:240]
        return (not is_err), elapsed_ms, payload_bytes, err_msg


def bench_zoho_sequence(
    zoho: RemoteZohoMcpClient,
    steps: List[Tuple[str, List[str], Optional[List[str]], Dict[str, Any]]],
    runs: int,
) -> Dict[str, Any]:
    """Run a sequence of Zoho MCP tool calls `runs` times and aggregate totals per run."""
    run_latencies: List[float] = []
    run_bytes: List[int] = []
    ok_runs = 0
    errors: List[str] = []
    resolved_steps: List[Tuple[str, Optional[str], Dict[str, Any]]] = []

    for label, candidates, kws, values in steps:
        resolved = zoho.resolve_tool(candidates, kws)
        resolved_steps.append((label, resolved, values))

    missing = [lbl for lbl, res, _ in resolved_steps if res is None]
    for r in range(runs):
        total_ms = 0.0
        total_b = 0
        run_ok = len(missing) == 0
        for lbl, tname, vals in resolved_steps:
            if tname is None:
                if r == 0:
                    errors.append(f"Missing Zoho MCP tool for step '{lbl}'")
                continue
            ok, ms, b, err = zoho.call_tool(tname, vals)
            total_ms += ms
            total_b += b
            if not ok:
                run_ok = False
                if len(errors) < 5:
                    errors.append(f"run {r+1} {tname}: {err}")
        run_latencies.append(total_ms)
        run_bytes.append(total_b)
        if run_ok:
            ok_runs += 1

    mean_bytes = round(statistics.mean(run_bytes)) if run_bytes else 0
    if missing:
        status = "partial_missing_tools" if ok_runs > 0 else "error"
    elif ok_runs > 0:
        status = "completed"
    else:
        status = "error"
    return {
        "status": status,
        "tool_calls": [res or f"<missing:{lbl}>" for lbl, res, _ in resolved_steps],
        "llm_turns": len(steps),
        "upstream_api_calls_est": len(steps),
        "runs": runs,
        "ok_runs": ok_runs,
        "latency": summarize_latencies(run_latencies),
        "payload_bytes": mean_bytes,
        "estimated_tokens": est_tokens(mean_bytes),
        "errors": [sanitize_text(e, 240) for e in errors],
    }


def bench_s247_tool(
    client: LocalStdioMcpClient,
    tool_name: str,
    arguments: Dict[str, Any],
    runs: int,
    warmup: bool = False,
) -> Dict[str, Any]:
    if warmup:
        client.call_tool(tool_name, arguments)

    latencies: List[float] = []
    bytes_list: List[int] = []
    ok_runs = 0
    cache_hits = 0
    errors: List[str] = []

    for r in range(runs):
        ok, ms, b, parsed, err = client.call_tool(tool_name, arguments)
        latencies.append(ms)
        bytes_list.append(b)
        if ok:
            ok_runs += 1
            if isinstance(parsed, dict) and parsed.get("cache_hit") is True:
                cache_hits += 1
        elif len(errors) < 5:
            errors.append(f"run {r+1}: {err}")

    mean_bytes = round(statistics.mean(bytes_list)) if bytes_list else 0
    return {
        "tool": tool_name,
        "llm_turns": 1,
        "runs": runs,
        "ok_runs": ok_runs,
        "cache_hits": cache_hits,
        "latency": summarize_latencies(latencies),
        "payload_bytes": mean_bytes,
        "estimated_tokens": est_tokens(mean_bytes),
        "errors": errors,
    }


def compute_comparison(
    s247_entry: Dict[str, Any],
    zoho_entry: Optional[Dict[str, Any]],
) -> Dict[str, Any]:
    if not zoho_entry or zoho_entry.get("status") == "skipped":
        return {"compared": False, "reason": "skipped"}
    if zoho_entry.get("ok_runs", 0) == 0 or s247_entry.get("ok_runs", 0) == 0:
        first_err = (zoho_entry.get("errors") or [None])[0]
        return {
            "compared": False,
            "reason": "failed_runs",
            "error": sanitize_text(first_err, 160) if first_err else None,
        }
    s_p50 = s247_entry["latency"]["p50_ms"]
    z_p50 = zoho_entry["latency"]["p50_ms"]
    s_tok = s247_entry["estimated_tokens"]
    z_tok = zoho_entry["estimated_tokens"]
    speedup = round(z_p50 / s_p50, 2) if s_p50 > 0 else None
    tok_reduction = round(((z_tok - s_tok) / z_tok) * 100.0, 1) if z_tok > 0 else None
    return {
        "compared": True,
        "speedup_p50_x": speedup,
        "token_reduction_pct": tok_reduction,
        "turn_reduction_pct": round(
            ((zoho_entry["llm_turns"] - s247_entry["llm_turns"]) / max(1, zoho_entry["llm_turns"])) * 100.0,
            1,
        ),
    }


def _fmt_zoho_workflow_cell(zoho_entry: Optional[Dict[str, Any]], runs: int) -> str:
    if not zoho_entry or zoho_entry.get("status") == "skipped":
        reason = (zoho_entry or {}).get("reason") or "ZOHO_MCP_URL unset"
        return f"Not Run ({sanitize_text(reason, 60)})"
    ok_runs = zoho_entry.get("ok_runs", 0)
    total = zoho_entry.get("runs", runs)
    if ok_runs == 0:
        err_snip = sanitize_text((zoho_entry.get("errors") or [""])[0], 80)
        return f"ERROR (0/{total} ok)" + (f": `{err_snip}`" if err_snip else "")
    z_lat = zoho_entry.get("latency", {})
    return (
        f"{zoho_entry.get('llm_turns', '?')} turns, "
        f"`{z_lat.get('p50_ms', 0):.2f} ms` p50, "
        f"~{zoho_entry.get('estimated_tokens', 0):,} tok ({ok_runs}/{total} ok)"
    )


def _fmt_cmp_cell(cmp_entry: Optional[Dict[str, Any]], fallback_note: str) -> str:
    if not cmp_entry or not cmp_entry.get("compared"):
        if cmp_entry and cmp_entry.get("reason") == "failed_runs":
            return "— *(Zoho call failed)*"
        return fallback_note
    spd = cmp_entry.get("speedup_p50_x")
    tok_red = cmp_entry.get("token_reduction_pct")
    turn_red = cmp_entry.get("turn_reduction_pct")
    parts: List[str] = []
    if spd is not None:
        parts.append(f"**{spd}x** faster")
    if tok_red is not None:
        parts.append(f"**{tok_red}%** tokens")
    if turn_red is not None and turn_red > 0:
        parts.append(f"**{turn_red}%** fewer turns")
    return ", ".join(parts) if parts else fallback_note


def render_markdown_report(
    mcp_results: Dict[str, Any],
    cli_results_path: str,
    out_md_path: str,
) -> None:
    """Render BENCHMARK_REPORT.md cleanly from latest MCP + CLI JSON results."""
    cli_data: Optional[Dict[str, Any]] = None
    if cli_results_path and os.path.exists(cli_results_path):
        try:
            with open(cli_results_path, "r", encoding="utf-8") as f:
                cli_data = json.load(f)
        except Exception:
            cli_data = None

    runs = mcp_results.get("runs", 0)
    gen_at = mcp_results.get("generated_at", "")
    targets = mcp_results.get("targets", {})
    w = mcp_results.get("workloads", {})

    b0 = w.get("B0_context_window_tax", {})
    b0_s = b0.get("s247", {})
    b0_z = b0.get("zoho_mcp", {})
    b0_cmp = b0.get("comparison", {})

    b1 = w.get("B1_fleet_health_triage", {})
    b1_c = b1.get("s247_cold", {})
    b1_w = b1.get("s247_warm", {})
    b1_z = b1.get("zoho_mcp", {})

    b2 = w.get("B2_warm_followup_cache", {})
    b2_c = b2.get("s247_cold", {})
    b2_w = b2.get("s247_warm", {})
    b2_z = b2.get("zoho_mcp", {})

    b3 = w.get("B3_monitor_timeline", {})
    b3_s = b3.get("s247", {})
    b3_z = b3.get("zoho_mcp", {})

    b4 = w.get("B4_group_sla_report", {})
    b4_s = b4.get("s247", {})
    b4_z = b4.get("zoho_mcp", {})

    b5 = w.get("B5_full_aiops_rca", {})
    b5_c = b5.get("s247_cold", {})
    b5_w = b5.get("s247_warm", {})
    b5_z = b5.get("zoho_mcp", {})

    b2_cache_speedup = (
        round(b2_c["latency"]["p50_ms"] / b2_w["latency"]["p50_ms"], 1)
        if b2_w.get("latency", {}).get("p50_ms", 0) > 0
        else None
    )
    b1_cache_speedup = (
        round(b1_c["latency"]["p50_ms"] / b1_w["latency"]["p50_ms"], 2)
        if b1_w.get("latency", {}).get("p50_ms", 0) > 0
        else None
    )
    b5_cache_speedup = (
        round(b5_c["latency"]["p50_ms"] / b5_w["latency"]["p50_ms"], 2)
        if b5_w.get("latency", {}).get("p50_ms", 0) > 0
        else None
    )

    env = (cli_data or {}).get("environment", {})
    os_str = f"{env.get('os', 'macOS')} ({env.get('arch', 'arm64')}, {env.get('cpu', 'Apple Silicon')})"
    bin_mb = env.get("binary_mb")
    bin_bytes = env.get("binary_bytes")
    bin_path = env.get("binary_path") or mcp_results.get("s247_bin", "s247")
    bin_label = (
        f"`{bin_path}` (`{bin_bytes:,}` bytes / `{bin_mb} MB`)"
        if bin_mb is not None and bin_bytes is not None
        else f"`{bin_path}`"
    )

    lines: List[str] = [
        "# `s247` Performance & Capability Benchmark Report",
        "",
        "> Auto-generated from real local and live `site24x7.in` measurements in "
        "[benchmarks/cli_results.json](benchmarks/cli_results.json) and "
        "[benchmarks/mcp_results.json](benchmarks/mcp_results.json). "
        "No secrets, OAuth tokens, or raw `ZOHO_MCP_URL` endpoints are stored in this report.",
        "",
    ]

    preflight = mcp_results.get("zoho_preflight")
    if isinstance(preflight, dict) and preflight.get("warning"):
        lines.extend([
            "> [!WARNING]",
            f"> {sanitize_text(preflight['warning'], 240)}",
            "",
        ])

    # Executive Summary
    lines.extend([
        "---",
        "",
        "## Executive Summary",
        "",
        f"- **Sub-millisecond MCP warm queries & 100% cache quota savings:** `s247` serves warm `list_monitors` calls from its 45s in-memory TTL cache in **`{b2_w.get('latency', {}).get('p50_ms', 0):.2f} ms` p50**"
        + (f" (**`{b2_cache_speedup}x`** faster than cold `{b2_c.get('latency', {}).get('p50_ms', 0):.2f} ms`," if b2_cache_speedup else " (")
        + f" **`0` upstream Site24x7 API calls**) and warm `get_triage_snapshot` calls in **`{b1_w.get('latency', {}).get('p50_ms', 0):.2f} ms` p50**"
        + (f" (**`{b1_cache_speedup}x`** faster than cold `{b1_c.get('latency', {}).get('p50_ms', 0):.2f} ms`)." if b1_cache_speedup else "."),
        f"- **Single-turn parallel composite workflows:** `get_triage_snapshot` (`{b1_c.get('latency', {}).get('p50_ms', 0):.2f} ms` cold p50, `~{b1_c.get('estimated_tokens', 0):,}` tokens), `get_monitor_timeline` (`{b3_s.get('latency', {}).get('p50_ms', 0):.2f} ms` p50, `~{b3_s.get('estimated_tokens', 0):,}` tokens), and `run_full_rca` (`{b5_c.get('latency', {}).get('p50_ms', 0):.2f} ms` cold / `{b5_w.get('latency', {}).get('p50_ms', 0):.2f} ms` warm p50, `~{b5_c.get('estimated_tokens', 0):,}` tokens) collapse multi-endpoint investigations into **1 MCP tool call**.",
        f"- **Minimal context window tax:** `tools/list` exposes **{b0_s.get('tool_count', 21)} curated tools** totaling **`{b0_s.get('raw_json_bytes', 0):,}` bytes (~`{b0_s.get('estimated_tokens', 0):,}` tokens)** in **`{b0_s.get('latency', {}).get('p50_ms', 0):.2f} ms` p50** over local stdio JSON-RPC.",
    ])

    if cli_data:
        cli_items = cli_data.get("cli_benchmarks", [])
        seq_cli = cli_data.get("sequential_cli_rest", {})
        c_help = next((x for x in cli_items if "Startup floor" in x.get("name", "")), None)
        c_dash = next((x for x in cli_items if "Live dashboard" in x.get("name", "")), None)
        c_rca = next((x for x in cli_items if "Live 6-subtask" in x.get("name", "")), None)
        cli_parts: List[str] = []
        if bin_mb is not None:
            cli_parts.append(f"release binary is **`{bin_mb} MB`**")
        if c_help:
            cli_parts.append(f"starts in **`{c_help['p50_ms']:.2f} ms` p50** (`{c_help.get('peak_rss_mb', 'n/a')} MB` RSS)")
        if c_dash and seq_cli.get("p50_ms"):
            spd_cli = round(seq_cli["p50_ms"] / c_dash["p50_ms"], 2) if c_dash["p50_ms"] > 0 else None
            cli_parts.append(
                f"completes live `dashboard overview` in **`{c_dash['p50_ms']:.2f} ms` p50**"
                + (f" (**`{spd_cli}x` faster** than `{seq_cli['p50_ms']:.2f} ms` sequential 3-CLI baseline)" if spd_cli else "")
            )
        if c_rca:
            cli_parts.append(f"executes live 6-subtask AIOps RCA in **`{c_rca['p50_ms']:.2f} ms` p50** (`{c_rca.get('peak_rss_mb', 'n/a')} MB` RSS)")
        if cli_parts:
            lines.append("- **Native Rust CLI footprint & speed:** " + ", ".join(cli_parts) + ".")

    if not mcp_results.get("zoho_mcp_configured"):
        lines.append(
            "- **Remote Zoho MCP status:** `ZOHO_MCP_URL` was unset during this run (`zoho_mcp_configured: false`), so Zoho MCP columns are marked **Not Run**."
        )
    else:
        zoho_ok_any = any(
            (w.get(k, {}).get("zoho_mcp", {}) or {}).get("ok_runs", 0) > 0
            for k in (
                "B1_fleet_health_triage",
                "B2_warm_followup_cache",
                "B3_monitor_timeline",
                "B4_group_sla_report",
                "B5_full_aiops_rca",
            )
        )
        if b0_z.get("status") == "completed" and zoho_ok_any:
            b0_spd = b0_cmp.get("latency_speedup_p50_x")
            b1_c_cmp = b1.get("comparison_cold", {})
            b1_w_cmp = b1.get("comparison_warm", {})
            b2_w_cmp = b2.get("comparison_warm", {})
            b3_cmp = b3.get("comparison", {})
            b4_cmp = b4.get("comparison", {})
            b5_c_cmp = b5.get("comparison_cold", {})
            b5_w_cmp = b5.get("comparison_warm", {})

            zoho_wins = [
                f"schema `{b0_s.get('tool_count')}` vs `{b0_z.get('tool_count')}` tools (**{b0_cmp.get('schema_token_reduction_pct', '?')}%** fewer schema tokens"
                + (f", **{b0_spd}x** faster `tools/list`" if b0_spd else "")
                + ")"
            ]
            if b1_c_cmp.get("compared") and b1_w_cmp.get("compared"):
                zoho_wins.append(
                    f"B1 triage **{b1_c_cmp.get('speedup_p50_x')}x** cold / **{b1_w_cmp.get('speedup_p50_x')}x** warm faster (**{b1_c_cmp.get('token_reduction_pct')}%** tokens, **{b1_c_cmp.get('turn_reduction_pct')}%** fewer turns)"
                )
            if b2_w_cmp.get("compared"):
                zoho_wins.append(
                    f"B2 warm list **{b2_w_cmp.get('speedup_p50_x')}x** faster"
                )
            if b3_cmp.get("compared"):
                zoho_wins.append(
                    f"B3 timeline **{b3_cmp.get('speedup_p50_x')}x** faster (**{b3_cmp.get('token_reduction_pct')}%** tokens, **{b3_cmp.get('turn_reduction_pct')}%** fewer turns)"
                )
            if b4_cmp.get("compared"):
                zoho_wins.append(
                    f"B4 group SLA **{b4_cmp.get('speedup_p50_x')}x** faster (**{b4_cmp.get('token_reduction_pct')}%** tokens)"
                )
            if b5_c_cmp.get("compared") and b5_w_cmp.get("compared"):
                zoho_wins.append(
                    f"B5 full RCA **{b5_c_cmp.get('speedup_p50_x')}x** cold / **{b5_w_cmp.get('speedup_p50_x')}x** warm faster (**{b5_c_cmp.get('token_reduction_pct')}%** tokens, **{b5_c_cmp.get('turn_reduction_pct')}%** fewer turns)"
                )
            lines.append(
                "- **Head-to-head vs. Zoho MCP (`https://<zoho-mcp-host>/<redacted>`):** "
                + "; ".join(zoho_wins)
                + "."
            )
        elif b0_z.get("status") == "completed":
            lines.append(
                f"- **Remote Zoho MCP status:** Connected (`https://<zoho-mcp-host>/<redacted>`, `{b0_z.get('tool_count', '?')}` tools / `~{b0_z.get('estimated_tokens', 0):,}` schema tokens), but Zoho tool executions returned errors (`0/{runs}` ok), so no speedup percentages were computed."
            )
        else:
            lines.append(
                "- **Remote Zoho MCP status:** `ZOHO_MCP_URL` was set (`https://<zoho-mcp-host>/<redacted>`), but initialization/`tools/list` failed cleanly."
            )

    # Environment Table
    lines.extend([
        "",
        "---",
        "",
        "## Test Environment & Methodology",
        "",
        "| Parameter | Value |",
        "| --- | --- |",
        f"| **Generated (UTC)** | `{gen_at}` |",
        f"| **Machine** | `{os_str}` |",
        f"| **Binary** | {bin_label} |",
        "| **Live Target Portal** | `https://www.site24x7.in/api` |",
        f"| **Target IDs** | Monitor: `{targets.get('monitor_id', '')}`, RCA Monitor: `{targets.get('rca_monitor_id', '')}`, Group: `{targets.get('group_id', '')}` |",
        "| **Token Estimate Formula** | `ceil(utf8_bytes / 4)` |",
        f"| **MCP Iterations (`--runs`)** | `{runs}` runs per workload |",
        "",
        "---",
        "",
        "## Table 1: Context Window Overhead (`tools/list`)",
        "",
        "| Server | Tool Count | Raw JSON Bytes | Est. Schema Tokens | `p50` (ms) | `p95` (ms) | Reduction |",
        "| --- | ---: | ---: | ---: | ---: | ---: | --- |",
        f"| **`s247` (Local stdio)** | **{b0_s.get('tool_count', 0)}** | **{b0_s.get('raw_json_bytes', 0):,}** | **{b0_s.get('estimated_tokens', 0):,}** | **{b0_s.get('latency', {}).get('p50_ms', 0):.2f}** | **{b0_s.get('latency', {}).get('p95_ms', 0):.2f}** | — |",
    ])

    if b0_z.get("status") == "completed":
        if b0_cmp.get("compared"):
            spd_b0 = b0_cmp.get("latency_speedup_p50_x")
            spd_str = f"**{spd_b0}x** faster, " if spd_b0 else ""
            z_red = (
                f"{spd_str}**{b0_cmp.get('tool_count_reduction_pct', 0)}%** tools, "
                f"**{b0_cmp.get('schema_token_reduction_pct', 0)}%** schema tokens"
            )
        else:
            z_red = "—"
        lines.append(
            f"| **Zoho MCP (`https://<zoho-mcp-host>/<redacted>`)** | {b0_z.get('tool_count', 0)} | {b0_z.get('raw_json_bytes', 0):,} | {b0_z.get('estimated_tokens', 0):,} | {b0_z.get('latency', {}).get('p50_ms', 0):.2f} | {b0_z.get('latency', {}).get('p95_ms', 0):.2f} | {z_red} |"
        )
    elif b0_z.get("status") == "error":
        lines.append(
            f"| **Zoho MCP (`ZOHO_MCP_URL`)** | ERROR | — | — | — | — | `{sanitize_text(b0_z.get('error'), 80)}` |"
        )
    else:
        lines.append(
            f"| **Zoho MCP (`ZOHO_MCP_URL`)** | Not Run | Not Run | Not Run | Not Run | Not Run | {sanitize_text(b0_z.get('reason') or 'ZOHO_MCP_URL unset', 60)} |"
        )

    # Table 2: MCP Workflows
    lines.extend([
        "",
        "---",
        "",
        "## Table 2: End-to-End MCP Workflow Benchmarks",
        "",
        "| Workload | `s247` Tool / Mode | Turns | `p50` (ms) | `p95` (ms) | Payload Bytes | Est. Tokens | Cache / OK | Upstream API Calls | Zoho MCP (`ZOHO_MCP_URL`) | Comparison / Notes |",
        "| --- | --- | ---: | ---: | ---: | ---: | ---: | --- | --- | --- | --- |",
    ])

    b1_c_note = "Single parallel call + Rust percentiles"
    b1_w_note = f"**{b1_cache_speedup}x** faster vs cold `s247`" if b1_cache_speedup else "Warm TTL cache hit"
    b2_c_note = "Single REST fetch + sort/paginate"
    b2_w_note = f"**{b2_cache_speedup}x** faster vs cold; **100% API quota saved**" if b2_cache_speedup else "100% API quota saved"
    b3_note = "Parallel `tokio::join!` across 4 endpoints"
    b4_note = "Deterministic Rust `sla_breached` & margin math"
    b5_c_note = "All 6 RCA analyzers in 1 turn"
    b5_w_note = f"**{b5_cache_speedup}x** faster vs cold `s247`" if b5_cache_speedup else "Warm TTL cache hit"

    workflow_rows = [
        ("B1 — Fleet Health Triage (Cold)", f"`get_triage_snapshot` (`refresh=true`)", b1_c, b1_z, b1.get("comparison_cold"), "1", b1_c_note),
        ("B1 — Fleet Health Triage (Warm)", f"`get_triage_snapshot` (`refresh=false`)", b1_w, b1_z, b1.get("comparison_warm"), "0", b1_w_note),
        ("B2 — Fleet List (Cold)", f"`list_monitors` (`refresh=true`)", b2_c, b2_z, b2.get("comparison_cold"), "1", b2_c_note),
        ("B2 — Fleet List (Warm Cache)", f"`list_monitors` (`refresh=false`)", b2_w, b2_z, b2.get("comparison_warm"), "0", b2_w_note),
        ("B3 — Monitor Timeline", "`get_monitor_timeline` (`24h`)", b3_s, b3_z, b3.get("comparison"), "4", b3_note),
        ("B4 — Group SLA Compliance", "`get_availability_report` (`7d`)", b4_s, b4_z, b4.get("comparison"), "1", b4_note),
        ("B5 — 6-Subtask AIOps RCA (Cold)", "`run_full_rca` (`30d`, `24h`, `refresh=true`)", b5_c, b5_z, b5.get("comparison_cold"), "Parallel fan-out", b5_c_note),
        ("B5 — 6-Subtask AIOps RCA (Warm)", "`run_full_rca` (`30d`, `24h`, `refresh=false`)", b5_w, b5_z, b5.get("comparison_warm"), "Reuses TTL cache", b5_w_note),
    ]

    for label, mode_str, s_ent, z_ent, cmp_ent, api_calls_str, fallback_note in workflow_rows:
        s_lat = s_ent.get("latency", {})
        ok_str = f"{s_ent.get('cache_hits', 0)}/{s_ent.get('runs', runs)} cache, {s_ent.get('ok_runs', 0)}/{s_ent.get('runs', runs)} ok"
        lines.append(
            f"| **{label}** | {mode_str} | {s_ent.get('llm_turns', 1)} | **{s_lat.get('p50_ms', 0):.2f}** | {s_lat.get('p95_ms', 0):.2f} | {s_ent.get('payload_bytes', 0):,} | {s_ent.get('estimated_tokens', 0):,} | {ok_str} | {api_calls_str} | {_fmt_zoho_workflow_cell(z_ent, runs)} | {_fmt_cmp_cell(cmp_ent, fallback_note)} |"
        )

    alert_probe = mcp_results.get("zoho_alert_logs_probe")
    if isinstance(alert_probe, dict):
        tool_lbl = alert_probe.get("tool") or "Site24x7_getAlertLogs"
        if alert_probe.get("ok"):
            lines.extend([
                "",
                f"> **B5 Diagnostic Note (`{tool_lbl}`):** Standalone probe succeeded (`{alert_probe.get('latency_ms', 0):.2f} ms`, `{alert_probe.get('payload_bytes', 0):,}` B).",
            ])
        else:
            err_detail = sanitize_text(alert_probe.get("error") or "failed", 200)
            lines.extend([
                "",
                f"> **B5 Diagnostic Note (`{tool_lbl}` excluded from timed B5 sequence):** Standalone diagnostic probe failed with `{err_detail}` (whereas `s247` executes alerting + alert-log audit cleanly in `run_full_rca` using configurable fallback paths).",
            ])

    # Table 3: CLI Performance & Footprint
    lines.extend([
        "",
        "---",
        "",
        "## Table 3: CLI Performance & Footprint",
        "",
    ])
    if cli_data:
        lines.extend([
            "| Benchmark | Command | `min` (ms) | `p50` (ms) | `p95` (ms) | `mean` (ms) | Peak RSS (MB) |",
            "| --- | --- | ---: | ---: | ---: | ---: | ---: |",
        ])
        for item in cli_data.get("cli_benchmarks", []):
            rss = f"{item['peak_rss_mb']:.2f}" if item.get("peak_rss_mb") is not None else "n/a"
            lines.append(
                f"| **{item['name']}** | `{item['command']}` | {item['min_ms']:.2f} | **{item['p50_ms']:.2f}** | {item['p95_ms']:.2f} | {item['mean_ms']:.2f} | {rss} |"
            )
        seq_curl = cli_data.get("sequential_curl_rest", {})
        if seq_curl.get("status") == "completed":
            lines.append(
                f"| **{seq_curl['name']}** | `/current_status` + `/monitors` + `/monitor_groups` | {seq_curl['min_ms']:.2f} | **{seq_curl['p50_ms']:.2f}** | {seq_curl['p95_ms']:.2f} | {seq_curl['mean_ms']:.2f} | — |"
            )
        else:
            lines.append(
                "| **6a. Sequential curl REST baseline** | `/current_status` + `/monitors` + `/monitor_groups` | — | — | — | — | Skipped — credentials sealed in macOS Keychain; see 6b |"
            )
        seq_cli = cli_data.get("sequential_cli_rest", {})
        if seq_cli:
            lines.append(
                f"| **{seq_cli['name']}** | `monitors list` + `monitors groups` + `events list` (`--refresh`) | {seq_cli['min_ms']:.2f} | **{seq_cli['p50_ms']:.2f}** | {seq_cli['p95_ms']:.2f} | {seq_cli['mean_ms']:.2f} | — |"
            )
    else:
        lines.append(
            f"_CLI benchmark file `{cli_results_path}` not found. Run `./scripts/benchmark_cli.sh` to populate this table._"
        )

    # Table 4 + Reproducibility
    lines.extend([
        "",
        "---",
        "",
        "## Table 4: Functional & Safety Capability Matrix",
        "",
        "| Capability | `s247` (Local Rust CLI + MCP) | Zoho MCP (`ZOHO_MCP_URL`) |",
        "| --- | --- | --- |",
        "| **Local Terminal CLI (`table \\| json \\| csv`)** | Built-in (`monitors`, `dashboard`, `events`, `reports`, `rca`) | Not supported (MCP-only) |",
        "| **Offline Deterministic `--mock` Sandbox** | Full offline fixtures routed through live parsers | Not supported |",
        "| **In-Memory Short-TTL Cache (45s)** | Built-in (`/current_status`, `/monitor_groups`) with `refresh` bypass | No local caching |",
        "| **Composite Parallel `tokio::join!` Tools** | `get_triage_snapshot`, `get_monitor_timeline`, `run_full_rca` | 1-to-1 sequential REST wrappers |",
        "| **Deterministic Rust Math (`p50/p95/p99`, SLA)** | Computed in Rust before returning to LLM | Raw JSON only (LLM must compute) |",
        "| **6-Subtask AIOps RCA Engine** | Dependency blast radius, 30–90d outage patterns, alert audit, audit-log attribution, maintenance audit, IT automation KB | Raw data endpoints only |",
        "| **Write Safety & MCP Tool Annotations** | Read-only `preview_it_automation` (`readOnlyHint=true`); `apply_it_automation` (`destructiveHint=true`) requires `dry_run=false` + `confirm=true` | No local dry-run preview/confirm guardrail |",
        "| **Credential Storage & Auth Resilience** | macOS Keychain / 0600 file + automatic single-flight 401 refresh + HTTP 429 `Retry-After` backoff | Hosted OAuth session managed remotely |",
        "",
        "---",
        "",
        "## Reproducibility Commands",
        "",
        "```bash",
        "# Full live QA (including create -> audit -> GET verify -> unmap -> delete cycle)",
        "./scripts/live_qa.sh --include-write-test",
        "",
        "# CLI footprint & latency benchmark",
        "./scripts/benchmark_cli.sh --runs 5",
        "",
        "# Local s247 MCP benchmark + auto-regenerate BENCHMARK_REPORT.md",
        "./scripts/benchmark_mcp.py --runs 5",
        "",
        "# Head-to-head comparison against remote Zoho MCP",
        'ZOHO_MCP_URL="https://<zoho-mcp-host>/<redacted>" ./scripts/benchmark_mcp.py --runs 5',
        "```",
        "",
    ])

    os.makedirs(os.path.dirname(out_md_path) or ".", exist_ok=True)
    with open(out_md_path, "w", encoding="utf-8") as f:
        f.write("\n".join(lines))


def main() -> int:
    parser = argparse.ArgumentParser(description="Benchmark s247 MCP vs Zoho MCP")
    parser.add_argument("--runs", type=int, default=5, help="Iterations per workload (default 5)")
    parser.add_argument("--monitor", default=DEFAULT_MONITOR, help="Monitor ID for B3 timeline")
    parser.add_argument("--rca-monitor", default=DEFAULT_RCA_MONITOR, help="Monitor ID for B5 full RCA")
    parser.add_argument("--group", default=DEFAULT_GROUP, help="Monitor group ID for B4 SLA report")
    parser.add_argument(
        "--s247-bin",
        default=shutil.which("s247") or DEFAULT_S247_BIN,
        help="Path to s247 release binary",
    )
    parser.add_argument("--zoho-url", default=os.environ.get("ZOHO_MCP_URL"), help="Remote Zoho MCP URL")
    parser.add_argument("--out", default="benchmarks/mcp_results.json", help="Output JSON path")
    parser.add_argument(
        "--cli-results",
        default="benchmarks/cli_results.json",
        help="Path to CLI benchmark JSON for Markdown report rendering",
    )
    parser.add_argument(
        "--report",
        default="BENCHMARK_REPORT.md",
        help="Markdown report output path (pass empty string to skip)",
    )
    args = parser.parse_args()

    if not os.path.exists(args.s247_bin):
        print(f"ERROR: s247 binary not found at {args.s247_bin}", file=sys.stderr)
        return 1

    utc_today_str = datetime.now(timezone.utc).strftime("%Y-%m-%d")
    results: Dict[str, Any] = {
        "generated_at": datetime.now(timezone.utc).isoformat(),
        "runs": args.runs,
        "targets": {
            "monitor_id": args.monitor,
            "rca_monitor_id": args.rca_monitor,
            "group_id": args.group,
        },
        "s247_bin": args.s247_bin,
        "zoho_mcp_configured": bool(args.zoho_url),
        "zoho_mcp_endpoint": redact_url(args.zoho_url),
        "workloads": {},
    }

    zoho_client: Optional[RemoteZohoMcpClient] = None
    zoho_init_error: Optional[str] = None
    if args.zoho_url:
        try:
            zoho_client = RemoteZohoMcpClient(args.zoho_url)
            zoho_client.initialize()
        except Exception as e:
            zoho_init_error = str(e)[:240]
            zoho_client = None

    with LocalStdioMcpClient(args.s247_bin, mock=False) as s247:
        # ------------------------------------------------------------------
        # B0: Context Window Tax (tools/list)
        # ------------------------------------------------------------------
        s247_tools_lat: List[float] = []
        s247_tools: List[Dict[str, Any]] = []
        s247_tools_bytes = 0
        for _ in range(args.runs):
            tools, ms, raw_b = s247.list_tools()
            s247_tools = tools
            s247_tools_lat.append(ms)
            s247_tools_bytes = raw_b

        zoho_b0: Dict[str, Any] = {"status": "skipped", "reason": "ZOHO_MCP_URL unset" if not args.zoho_url else zoho_init_error}
        if zoho_client is not None:
            z_lat: List[float] = []
            z_tools: List[Dict[str, Any]] = []
            z_bytes = 0
            try:
                for _ in range(args.runs):
                    zt, zms, zb = zoho_client.list_tools()
                    z_tools = zt
                    z_lat.append(zms)
                    z_bytes = zb
                zoho_b0 = {
                    "status": "completed",
                    "tool_count": len(z_tools),
                    "raw_json_bytes": z_bytes,
                    "estimated_tokens": est_tokens(z_bytes),
                    "latency": summarize_latencies(z_lat),
                }

                # Preflight check on Site24x7_listMonitors to catch unauthorized Zoho MCP Connections early
                preflight_tool = zoho_client.resolve_tool(
                    ["Site24x7_listMonitors", "Site24x7_monitors_get"],
                    ["monitors"],
                )
                if preflight_tool:
                    pf_ok, _, _, pf_err = zoho_client.call_tool(preflight_tool, {})
                    pf_err_l = (pf_err or "").lower()
                    if not pf_ok and (
                        "connection not authorised" in pf_err_l
                        or "connection not authorized" in pf_err_l
                    ):
                        warn_msg = (
                            f"Zoho MCP preflight on {preflight_tool} returned 'Connection not authorised'. "
                            "Authorize the Site24x7 Connection in Zoho MCP before trusting B1-B5 numbers."
                        )
                        print(f"\nWARNING: {warn_msg}", file=sys.stderr)
                        results["zoho_preflight"] = {
                            "ok": False,
                            "tool": preflight_tool,
                            "warning": warn_msg,
                        }
                    else:
                        results["zoho_preflight"] = {
                            "ok": pf_ok,
                            "tool": preflight_tool,
                            "warning": None if pf_ok else sanitize_text(pf_err, 200),
                        }
            except Exception as e:
                zoho_b0 = {"status": "error", "error": sanitize_text(str(e), 240)}

        s247_b0 = {
            "tool_count": len(s247_tools),
            "raw_json_bytes": s247_tools_bytes,
            "estimated_tokens": est_tokens(s247_tools_bytes),
            "latency": summarize_latencies(s247_tools_lat),
        }
        b0_cmp: Dict[str, Any] = {"compared": False}
        if zoho_b0.get("status") == "completed":
            s0_p50 = s247_b0["latency"]["p50_ms"]
            z0_p50 = zoho_b0["latency"]["p50_ms"]
            b0_cmp = {
                "compared": True,
                "latency_speedup_p50_x": round(z0_p50 / s0_p50, 1) if s0_p50 > 0 else None,
                "tool_count_reduction_pct": round(
                    ((zoho_b0["tool_count"] - s247_b0["tool_count"]) / max(1, zoho_b0["tool_count"])) * 100.0,
                    1,
                ),
                "schema_token_reduction_pct": round(
                    ((zoho_b0["estimated_tokens"] - s247_b0["estimated_tokens"]) / max(1, zoho_b0["estimated_tokens"])) * 100.0,
                    1,
                ),
            }
        results["workloads"]["B0_context_window_tax"] = {
            "name": "B0 — Context Window Tax (tools/list)",
            "s247": s247_b0,
            "zoho_mcp": zoho_b0,
            "comparison": b0_cmp,
        }

        # ------------------------------------------------------------------
        # B1: Fleet Health Triage
        # ------------------------------------------------------------------
        b1_s247_cold = bench_s247_tool(
            s247,
            "get_triage_snapshot",
            {"limit": 10, "events_limit": 5, "refresh": True},
            args.runs,
            warmup=False,
        )
        b1_s247_cold["upstream_api_calls"] = 1  # single /current_status fan-out (or +outages when failing)
        b1_s247_warm = bench_s247_tool(
            s247,
            "get_triage_snapshot",
            {"limit": 10, "events_limit": 5, "refresh": False},
            args.runs,
            warmup=True,
        )
        b1_s247_warm["upstream_api_calls"] = 0

        zoho_b1: Dict[str, Any] = {"status": "skipped"}
        if zoho_client is not None:
            zoho_b1 = bench_zoho_sequence(
                zoho_client,
                [
                    ("status", ["Site24x7_reports_monitor_status_get", "Site24x7_getMonitorStatusCount"], ["monitor", "status"], {}),
                    ("monitors", ["Site24x7_listMonitors", "Site24x7_monitors_get"], ["monitors"], {}),
                    ("alarms", ["Site24x7_reports_alarm_get", "Site24x7_getAlarms"], ["alarm"], {"query_params": {"period": "1"}}),
                ],
                args.runs,
            )

        results["workloads"]["B1_fleet_health_triage"] = {
            "name": "B1 — Fleet Health Triage",
            "s247_cold": b1_s247_cold,
            "s247_warm": b1_s247_warm,
            "zoho_mcp": zoho_b1,
            "comparison_cold": compute_comparison(b1_s247_cold, zoho_b1),
            "comparison_warm": compute_comparison(b1_s247_warm, zoho_b1),
        }

        # ------------------------------------------------------------------
        # B2: Warm Follow-Up Query (Cache & API Quota)
        # ------------------------------------------------------------------
        b2_s247_cold = bench_s247_tool(
            s247,
            "list_monitors",
            {"limit": 25, "page": 1, "refresh": True},
            args.runs,
            warmup=False,
        )
        b2_s247_cold["upstream_api_calls"] = 1
        b2_s247_warm = bench_s247_tool(
            s247,
            "list_monitors",
            {"limit": 25, "page": 1, "refresh": False},
            args.runs,
            warmup=True,
        )
        b2_s247_warm["upstream_api_calls"] = 0

        zoho_b2: Dict[str, Any] = {"status": "skipped"}
        if zoho_client is not None:
            zoho_b2 = bench_zoho_sequence(
                zoho_client,
                [("monitors", ["Site24x7_listMonitors", "Site24x7_monitors_get"], ["monitors"], {})],
                args.runs,
            )

        results["workloads"]["B2_warm_followup_cache"] = {
            "name": "B2 — Warm Follow-Up Query (Cache & Quota)",
            "s247_cold": b2_s247_cold,
            "s247_warm": b2_s247_warm,
            "zoho_mcp": zoho_b2,
            "comparison_cold": compute_comparison(b2_s247_cold, zoho_b2),
            "comparison_warm": compute_comparison(b2_s247_warm, zoho_b2),
        }

        # ------------------------------------------------------------------
        # B3: Monitor Investigation Timeline
        # ------------------------------------------------------------------
        b3_s247 = bench_s247_tool(
            s247,
            "get_monitor_timeline",
            {"monitor_id": args.monitor, "period": "24h", "logs_limit": 10},
            args.runs,
            warmup=False,
        )
        b3_s247["upstream_api_calls"] = 4  # /monitors/{id} (cached/live), summary, outage, log_reports

        zoho_b3: Dict[str, Any] = {"status": "skipped"}
        if zoho_client is not None:
            zoho_b3 = bench_zoho_sequence(
                zoho_client,
                [
                    ("summary", ["Site24x7_reports_summary_get"], ["summary"], {"query_params": {"period": "1"}}),
                    ("outage", ["Site24x7_getOutageReport", "Site24x7_reports_outage_get"], ["outage"], {"query_params": {"period": "1"}}),
                    ("logs", ["Site24x7_getLogReport", "Site24x7_reports_log_reports_get"], ["log"], {"path_variables": {"monitor_id": args.monitor}, "query_params": {"date": utc_today_str}}),
                    ("alarms", ["Site24x7_reports_alarm_get", "Site24x7_getAlarms"], ["alarm"], {"query_params": {"period": "1"}}),
                ],
                args.runs,
            )

        results["workloads"]["B3_monitor_timeline"] = {
            "name": "B3 — Monitor Investigation Timeline",
            "s247": b3_s247,
            "zoho_mcp": zoho_b3,
            "comparison": compute_comparison(b3_s247, zoho_b3),
        }

        # ------------------------------------------------------------------
        # B4: Group SLA Compliance Report
        # ------------------------------------------------------------------
        b4_s247 = bench_s247_tool(
            s247,
            "get_availability_report",
            {"group_id": args.group, "period": "7d", "sla_target": 99.9},
            args.runs,
            warmup=False,
        )
        b4_s247["upstream_api_calls"] = 1

        zoho_b4: Dict[str, Any] = {"status": "skipped"}
        if zoho_client is not None:
            zoho_b4 = bench_zoho_sequence(
                zoho_client,
                [
                    ("group_avail", ["Site24x7_getAvailabilitySummaryByGroup", "Site24x7_reports_availability_summary_group_get"], ["availability", "group"], {"group_id": args.group, "period": "2"}),
                ],
                args.runs,
            )

        results["workloads"]["B4_group_sla_report"] = {
            "name": "B4 — Group SLA Compliance Report",
            "s247": b4_s247,
            "zoho_mcp": zoho_b4,
            "comparison": compute_comparison(b4_s247, zoho_b4),
        }

        # ------------------------------------------------------------------
        # B5: Full 6-Subtask AIOps RCA
        # ------------------------------------------------------------------
        b5_s247_cold = bench_s247_tool(
            s247,
            "run_full_rca",
            {"monitor_id": args.rca_monitor, "days": 30, "activity_hours": 24, "refresh": True},
            args.runs,
            warmup=False,
        )
        b5_s247_warm = bench_s247_tool(
            s247,
            "run_full_rca",
            {"monitor_id": args.rca_monitor, "days": 30, "activity_hours": 24, "refresh": False},
            args.runs,
            warmup=True,
        )

        zoho_b5: Dict[str, Any] = {
            "status": "skipped",
            "missing_native_capabilities": [
                "dependency blast-radius routing",
                "30-90d outage clustering / MTTR / MTBF / flapping detection",
                "threshold misconfiguration & missed-alert correlation",
                "audit-log change attribution windowing",
                "maintenance suppression audit & recommendations",
                "IT automation KB gap analysis",
            ],
        }
        if zoho_client is not None:
            zoho_b5 = bench_zoho_sequence(
                zoho_client,
                [
                    ("outage", ["Site24x7_getOutageReport", "Site24x7_reports_outage_get"], ["outage"], {"query_params": {"period": "7"}}),
                    ("thresholds", ["Site24x7_threshold_profiles_get", "Site24x7_listThresholdProfiles"], ["threshold"], {}),
                    ("notif", ["Site24x7_listNotificationProfiles", "Site24x7_notification_profiles_get"], ["notification"], {}),
                    ("users", ["Site24x7_listUserGroups", "Site24x7_user_groups_get"], ["user", "group"], {}),
                    ("alarms", ["Site24x7_reports_alarm_get", "Site24x7_getAlarms"], ["alarm"], {"query_params": {"period": "7"}}),
                ],
                args.runs,
            )
            zoho_b5["missing_native_capabilities"] = [
                "dependency blast-radius routing",
                "30-90d outage clustering / MTTR / MTBF / flapping detection",
                "threshold misconfiguration & missed-alert correlation",
                "audit-log change attribution windowing",
                "maintenance suppression audit & recommendations",
                "IT automation KB gap analysis",
            ]

            # Separate single diagnostic probe of Site24x7_getAlertLogs outside the timed B5 loop
            alert_tool = zoho_client.resolve_tool(
                ["Site24x7_getAlertLogs", "Site24x7_reports_alert_logs_get"],
                ["alert", "log"],
            )
            if alert_tool:
                a_ok, a_ms, a_b, a_err = zoho_client.call_tool(alert_tool, {})
                results["zoho_alert_logs_probe"] = {
                    "tool": alert_tool,
                    "ok": a_ok,
                    "latency_ms": round(a_ms, 2),
                    "payload_bytes": a_b,
                    "error": None if a_ok else sanitize_text(a_err, 240),
                }
            else:
                results["zoho_alert_logs_probe"] = {
                    "tool": None,
                    "ok": False,
                    "error": "Site24x7_getAlertLogs not found in Zoho MCP tools/list",
                }

        results["workloads"]["B5_full_aiops_rca"] = {
            "name": "B5 — Full 6-Subtask AIOps RCA",
            "s247_cold": b5_s247_cold,
            "s247_warm": b5_s247_warm,
            "zoho_mcp": zoho_b5,
            "comparison_cold": compute_comparison(b5_s247_cold, zoho_b5),
            "comparison_warm": compute_comparison(b5_s247_warm, zoho_b5),
        }

    os.makedirs(os.path.dirname(args.out) or ".", exist_ok=True)
    with open(args.out, "w", encoding="utf-8") as f:
        json.dump(results, f, indent=2)
        f.write("\n")

    if args.report:
        render_markdown_report(results, args.cli_results, args.report)

    def _print_zoho_line(prefix: str, z_ent: Dict[str, Any], cmp_ent: Optional[Dict[str, Any]]) -> None:
        if z_ent.get("status") == "skipped":
            return
        ok_r = z_ent.get("ok_runs", 0)
        tot_r = z_ent.get("runs", args.runs)
        if ok_r == 0:
            err_s = sanitize_text((z_ent.get("errors") or ["failed"])[0], 100)
            print(f"{prefix:19s} ERROR ok=0/{tot_r} ({err_s})")
            return
        z_lat = z_ent.get("latency", {})
        cmp_note = ""
        if cmp_ent and cmp_ent.get("compared"):
            cmp_note = f" | cmp: {cmp_ent.get('speedup_p50_x')}x speedup, {cmp_ent.get('token_reduction_pct')}% tok reduction"
        print(
            f"{prefix:19s} p50={z_lat.get('p50_ms', 0)} ms p95={z_lat.get('p95_ms', 0)} ms | {z_ent.get('estimated_tokens', 0)} tok | ok={ok_r}/{tot_r}{cmp_note}"
        )

    print("\n=== s247 MCP Benchmark Summary ===")
    print(f"Runs per workload: {args.runs}")
    print(f"B0 tools/list:     {s247_b0['tool_count']} tools | {s247_b0['raw_json_bytes']} B (~{s247_b0['estimated_tokens']} tok) | p50={s247_b0['latency']['p50_ms']} ms")
    if zoho_b0.get("status") == "completed":
        print(f"B0 Zoho tools:     {zoho_b0['tool_count']} tools | {zoho_b0['raw_json_bytes']} B (~{zoho_b0['estimated_tokens']} tok) | p50={zoho_b0['latency']['p50_ms']} ms")
    elif zoho_b0.get("status") == "error":
        print(f"B0 Zoho tools:     ERROR ({sanitize_text(zoho_b0.get('error'), 120)})")

    print(f"B1 triage (cold):  p50={b1_s247_cold['latency']['p50_ms']} ms p95={b1_s247_cold['latency']['p95_ms']} ms | {b1_s247_cold['estimated_tokens']} tok | ok={b1_s247_cold['ok_runs']}/{args.runs}")
    print(f"B1 triage (warm):  p50={b1_s247_warm['latency']['p50_ms']} ms p95={b1_s247_warm['latency']['p95_ms']} ms | {b1_s247_warm['estimated_tokens']} tok | cache_hits={b1_s247_warm['cache_hits']}/{args.runs}")
    if args.zoho_url:
        _print_zoho_line("B1 Zoho (3 calls):", zoho_b1, results["workloads"]["B1_fleet_health_triage"]["comparison_cold"])

    print(f"B2 list (cold):    p50={b2_s247_cold['latency']['p50_ms']} ms | {b2_s247_cold['estimated_tokens']} tok | ok={b2_s247_cold['ok_runs']}/{args.runs}")
    print(f"B2 list (warm):    p50={b2_s247_warm['latency']['p50_ms']} ms | {b2_s247_warm['estimated_tokens']} tok | cache_hits={b2_s247_warm['cache_hits']}/{args.runs} (0 API calls)")
    if args.zoho_url:
        _print_zoho_line("B2 Zoho (1 call):", zoho_b2, results["workloads"]["B2_warm_followup_cache"]["comparison_warm"])

    print(f"B3 timeline:       p50={b3_s247['latency']['p50_ms']} ms p95={b3_s247['latency']['p95_ms']} ms | {b3_s247['estimated_tokens']} tok | ok={b3_s247['ok_runs']}/{args.runs}")
    if args.zoho_url:
        _print_zoho_line("B3 Zoho (4 calls):", zoho_b3, results["workloads"]["B3_monitor_timeline"]["comparison"])

    print(f"B4 group SLA:      p50={b4_s247['latency']['p50_ms']} ms p95={b4_s247['latency']['p95_ms']} ms | {b4_s247['estimated_tokens']} tok | ok={b4_s247['ok_runs']}/{args.runs}")
    if args.zoho_url:
        _print_zoho_line("B4 Zoho (1 call):", zoho_b4, results["workloads"]["B4_group_sla_report"]["comparison"])

    print(f"B5 full RCA cold:  p50={b5_s247_cold['latency']['p50_ms']} ms p95={b5_s247_cold['latency']['p95_ms']} ms | {b5_s247_cold['estimated_tokens']} tok | ok={b5_s247_cold['ok_runs']}/{args.runs}")
    print(f"B5 full RCA warm:  p50={b5_s247_warm['latency']['p50_ms']} ms p95={b5_s247_warm['latency']['p95_ms']} ms | {b5_s247_warm['estimated_tokens']} tok | cache_hits={b5_s247_warm['cache_hits']}/{args.runs}")
    if args.zoho_url:
        _print_zoho_line("B5 Zoho (5 calls):", zoho_b5, results["workloads"]["B5_full_aiops_rca"]["comparison_cold"])
        ap = results.get("zoho_alert_logs_probe")
        if isinstance(ap, dict):
            ap_status = "ok" if ap.get("ok") else f"ERROR ({sanitize_text(ap.get('error'), 120)})"
            print(f"B5 AlertLogs probe: {ap.get('tool') or 'Site24x7_getAlertLogs'} -> {ap_status}")

    print(f"Saved JSON to:     {args.out}")
    if args.report:
        print(f"Updated report:    {args.report}")

    if not args.zoho_url:
        print("\nNote: ZOHO_MCP_URL is unset, so remote Zoho MCP workloads were skipped cleanly.")
        print("Re-run head-to-head comparison with:")
        print(f'  ZOHO_MCP_URL="https://<your-zoho-mcp-endpoint>" ./scripts/benchmark_mcp.py --runs {args.runs}')
    elif zoho_init_error:
        print(f"\nNote: Zoho MCP initialization failed: {sanitize_text(zoho_init_error, 200)}")

    return 0


if __name__ == "__main__":
    sys.exit(main())
