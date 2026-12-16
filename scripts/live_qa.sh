#!/usr/bin/env bash
set -uo pipefail

BIN="${S247_BIN:-$(command -v s247 || echo "/Users/austincelestia/Desktop/site24X7CLI/target/release/s247")}"
INCLUDE_WRITE_TEST=false

for arg in "$@"; do
  case "$arg" in
    --include-write-test)
      INCLUDE_WRITE_TEST=true
      ;;
    -h|--help)
      cat <<'EOF'
Usage: scripts/live_qa.sh [--include-write-test]

Runs live read-only QA checks against the authenticated Site24x7 portal using `s247`.
Pass --include-write-test to also test live create -> map -> verify -> unmap -> delete
using a temporary webhook IT Automation (requires `--write` OAuth scopes).
EOF
      exit 0
      ;;
    *)
      echo "Unknown flag: $arg" >&2
      exit 2
      ;;
  esac
done

if [[ ! -x "$BIN" ]]; then
  echo "ERROR: s247 binary not found or not executable: $BIN" >&2
  exit 1
fi

PASS_COUNT=0
FAIL_COUNT=0
RESULTS=()

record_pass() {
  local name="$1"
  local note="${2:-ok}"
  PASS_COUNT=$((PASS_COUNT + 1))
  RESULTS+=("PASS|$name|$note")
}

record_fail() {
  local name="$1"
  local note="${2:-failed}"
  FAIL_COUNT=$((FAIL_COUNT + 1))
  RESULTS+=("FAIL|$name|$note")
}

validate_json() {
  python3 -c 'import sys, json; data = json.load(sys.stdin)'
}

validate_csv() {
  python3 -c '
import sys, csv
rows = list(csv.reader(sys.stdin))
assert len(rows) >= 1 and len(rows[0]) >= 1, "empty csv"
'
}

run_cmd_check() {
  local name="$1"
  local mode="$2" # raw | json | csv
  shift 2
  local tmp_out tmp_err rc=0
  tmp_out=$(mktemp)
  tmp_err=$(mktemp)
  "$BIN" "$@" >"$tmp_out" 2>"$tmp_err" || rc=$?
  if [[ $rc -ne 0 ]]; then
    local msg
    msg=$(head -n 2 "$tmp_err" | tr '\n' ' ')
    record_fail "$name" "exit=$rc err=$msg"
    rm -f "$tmp_out" "$tmp_err"
    return 1
  fi
  if [[ "$mode" == "json" ]]; then
    if ! validate_json <"$tmp_out" 2>/dev/null; then
      record_fail "$name" "invalid JSON stdout"
      rm -f "$tmp_out" "$tmp_err"
      return 1
    fi
  elif [[ "$mode" == "csv" ]]; then
    if ! validate_csv <"$tmp_out" 2>/dev/null; then
      record_fail "$name" "invalid CSV stdout"
      rm -f "$tmp_out" "$tmp_err"
      return 1
    fi
  fi
  rm -f "$tmp_out" "$tmp_err"
  record_pass "$name" "$mode ok"
  return 0
}

run_err_check() {
  local name="$1"
  local expected_stderr="$2"
  shift 2
  local tmp_out tmp_err rc=0
  tmp_out=$(mktemp)
  tmp_err=$(mktemp)
  "$BIN" "$@" >"$tmp_out" 2>"$tmp_err" || rc=$?
  local err_txt
  err_txt=$(cat "$tmp_err")
  rm -f "$tmp_out" "$tmp_err"
  if [[ $rc -eq 0 ]]; then
    record_fail "$name" "expected non-zero exit, got 0"
    return 1
  fi
  if [[ "$err_txt" == *"panicked"* ]]; then
    record_fail "$name" "process panicked: $err_txt"
    return 1
  fi
  if [[ -n "$expected_stderr" && "$err_txt" != *"$expected_stderr"* ]]; then
    record_fail "$name" "missing expected error text '$expected_stderr'"
    return 1
  fi
  record_pass "$name" "clean error exit=$rc"
  return 0
}

echo "Using s247 binary: $BIN ($("$BIN" --version))"
echo "Running live QA against authenticated Site24x7 account..."

# 1. Auth checks
run_cmd_check "auth status" raw auth status
run_cmd_check "auth verify" raw auth verify

# Discover a live monitor ID and monitor group ID dynamically (prefer URL/RESTAPI/HOMEPAGE so report endpoints are supported)
MON_JSON=$("$BIN" monitors list --limit 200 --format json 2>/dev/null || true)
MON_ID=$(python3 -c '
import sys, json
d = json.loads(sys.stdin.read())
items = d.get("items") or []
preferred = next((m["monitor_id"] for m in items if m.get("monitor_type") in ("URL", "RESTAPI", "HOMEPAGE") and m.get("status") == "Up"), None)
if not preferred:
    preferred = next((m["monitor_id"] for m in items if m.get("monitor_type") in ("URL", "RESTAPI", "HOMEPAGE")), None)
print(preferred or (items[0]["monitor_id"] if items else ""))
' <<<"$MON_JSON" 2>/dev/null || true)

GRP_JSON=$("$BIN" monitors groups --limit 1 --format json 2>/dev/null || true)
GRP_ID=$(python3 -c '
import sys, json
d = json.loads(sys.stdin.read())
items = d.get("items") if isinstance(d, dict) else d
items = items or []
print(items[0]["group_id"] if items else "")
' <<<"$GRP_JSON" 2>/dev/null || true)

if [[ -z "$MON_ID" ]]; then
  echo "FATAL: Could not discover any monitor_id from live 's247 monitors list --format json'." >&2
  exit 1
fi
echo "Discovered live monitor: $MON_ID"
echo "Discovered live group:   ${GRP_ID:-<none>}"

# 2. Dashboard CLI + Formats
run_cmd_check "dashboard overview (table)" raw dashboard overview
run_cmd_check "dashboard overview (json)" json dashboard overview --format json
run_cmd_check "dashboard overview (csv)" csv dashboard overview --format csv
run_cmd_check "dashboard noc (table)" raw dashboard noc
run_cmd_check "dashboard by-group (sort down desc)" json dashboard by-group --sort down --desc --format json
run_cmd_check "dashboard by-type (sort total desc)" csv dashboard by-type --sort total --desc --format csv

# 3. Monitors CLI + Formats + Pagination/Sorting
run_cmd_check "monitors list (table, page/limit/sort)" raw monitors list --page 1 --limit 10 --sort response_time --desc
run_cmd_check "monitors list (json)" json monitors list --page 1 --limit 10 --sort response_time --desc --format json
run_cmd_check "monitors list (csv)" csv monitors list --page 1 --limit 10 --columns name,status,rt --format csv
run_cmd_check "monitors get (json)" json monitors get "$MON_ID" --format json
run_cmd_check "monitors groups (table)" raw monitors groups
run_cmd_check "monitors groups (json)" json monitors groups --format json

# 4. Events CLI + Pagination
run_cmd_check "events list (table)" raw events list --page 1 --limit 10 --sort time --desc
run_cmd_check "events list (json)" json events list --page 1 --limit 10 --format json
run_cmd_check "events list (csv)" csv events list --page 1 --limit 10 --format csv
run_cmd_check "events alarms (json)" json events alarms --format json
run_cmd_check "events outages (json)" json events outages --period 7d --format json

# 5. Reports CLI + Live Field Verification
run_cmd_check "reports availability --monitor (json)" json reports availability --monitor "$MON_ID" --period 7d --format json
if [[ -n "$GRP_ID" ]]; then
  if run_cmd_check "reports availability --group (json)" json reports availability --group "$GRP_ID" --period 7d --format json; then
    GRP_TYPE_OK=$("$BIN" reports availability --group "$GRP_ID" --period 7d --format json | python3 -c '
import sys, json
rows = json.load(sys.stdin)
assert isinstance(rows, list) and len(rows) >= 1
mt = rows[0]["monitor_type"]
assert mt == "GROUP", f"got {mt}"
print("ok")
' 2>/dev/null || true)
    if [[ "$GRP_TYPE_OK" == "ok" ]]; then
      record_pass "reports availability --group type==GROUP" "verified"
    else
      record_fail "reports availability --group type==GROUP" "expected monitor_type == GROUP"
    fi
  fi
fi
run_cmd_check "reports performance --monitor (json)" json reports performance --monitor "$MON_ID" --period 24h --format json
run_cmd_check "reports summary --monitor (json)" json reports summary --monitor "$MON_ID" --period 24h --format json
run_cmd_check "reports summary --monitor (table)" raw reports summary --monitor "$MON_ID" --period 24h
run_cmd_check "reports outages --monitor (json)" json reports outages --monitor "$MON_ID" --period 30d --format json
run_cmd_check "reports logs --monitor (json)" json reports logs --monitor "$MON_ID" --limit 5 --format json
run_cmd_check "reports logs --monitor (table)" raw reports logs --monitor "$MON_ID" --limit 5

# 6. RCA CLI Subcommands
run_cmd_check "rca deps (json)" json rca deps --monitor "$MON_ID" --format json
run_cmd_check "rca outages (json)" json rca outages --monitor "$MON_ID" --days 30 --format json
run_cmd_check "rca alerting (json)" json rca alerting --days 30 --format json
run_cmd_check "rca activity (json)" json rca activity --monitor "$MON_ID" --hours 24 --format json
run_cmd_check "rca maintenance (json)" json rca maintenance --days 30 --format json
run_cmd_check "rca automation audit (json)" json rca automation audit --monitor "$MON_ID" --format json
run_cmd_check "rca automation logs (json)" json rca automation logs --format json
run_cmd_check "rca native (json)" json rca native --monitor "$MON_ID" --format json
run_cmd_check "rca full (json)" json rca full --monitor "$MON_ID" --days 30 --hours 24 --format json

# 6b. Phase 1 Domains (Problems, Anomalies, Security, Org, Extended Reports)
run_cmd_check "problems list (json)" json problems list --period 30d --format json
run_cmd_check "anomalies list (json)" json anomalies list --period 7d --format json
run_cmd_check "anomalies count (json)" json anomalies count --period 7d --format json
run_cmd_check "anomalies settings (json)" json anomalies settings --format json
run_cmd_check "security posture (json)" json security posture --days-to-expiry 30 --format json
run_cmd_check "security ssl (json)" json security ssl --format json
run_cmd_check "security defacement (json)" json security defacement --format json
run_cmd_check "security rbl (json)" json security rbl --format json
run_cmd_check "security brand (json)" json security brand --format json
run_cmd_check "org tags (json)" json org tags --format json
run_cmd_check "org rules (json)" json org rules --format json
run_cmd_check "org users (json)" json org users --format json
run_cmd_check "org dashboards (json)" json org dashboards --format json
run_cmd_check "org context (json)" json org context --monitor "$MON_ID" --format json
run_cmd_check "reports top-n (json)" json reports top-n --type URL --period 24h --limit 5 --format json
run_cmd_check "reports bottom-n (json)" json reports bottom-n --type URL --period 24h --limit 5 --format json
run_cmd_check "reports trend (json)" json reports trend --monitor "$MON_ID" --format json
run_cmd_check "reports busy-hours (json)" json reports busy-hours --monitor "$MON_ID" --period 7d --format json
run_cmd_check "reports sla (json)" json reports sla --period 7d --format json
run_cmd_check "reports fleet-counts (json)" json reports fleet-counts --format json

# 6c. 884-Operation Catalog, Monitor Lifecycle Dry-Run & Account Compatibility Alerts
if run_cmd_check "ops domains (json)" json ops domains --format json; then
  DOM_OK=$("$BIN" ops domains --format json | python3 -c 'import sys, json; d=json.load(sys.stdin); assert d.get("total_items")==20; print("ok")' 2>/dev/null || true)
  if [[ "$DOM_OK" == "ok" ]]; then
    record_pass "ops domains count==20" "verified 20 OpenAPI domains"
  else
    record_fail "ops domains count==20" "unexpected domain count"
  fi
fi
run_cmd_check "ops describe network.device_list.list (json)" json ops describe network.device_list.list --format json
run_cmd_check "ops run org.tags.list (json)" json ops run org.tags.list --format json

if SEARCH_ALERT=$("$BIN" ops run core.search.list --query keyword=test --format json 2>/dev/null) && python3 -c 'import sys, json; d=json.loads(sys.stdin.read()); assert d.get("executed") is False and (d.get("alert") or {}).get("alert_code") in ("INTERNAL_API_RESTRICTED","SCOPE_MISSING")' <<<"$SEARCH_ALERT" 2>/dev/null; then
  record_pass "alert: core.search.list Internal.All" "clean AccountAlert without crash"
else
  record_fail "alert: core.search.list Internal.All" "expected AccountAlert JSON"
fi

if MSP_ALERT=$("$BIN" msp list --format json 2>/dev/null) && python3 -c 'import sys, json; d=json.loads(sys.stdin.read()); assert d.get("executed") is False and (d.get("alert") or {}).get("alert_code")=="PORTAL_TYPE_UNSUPPORTED"' <<<"$MSP_ALERT" 2>/dev/null; then
  record_pass "alert: msp list non-MSP portal" "clean PORTAL_TYPE_UNSUPPORTED alert"
else
  record_fail "alert: msp list non-MSP portal" "expected PORTAL_TYPE_UNSUPPORTED alert"
fi

if SUSP_DRY=$("$BIN" monitors suspend "$MON_ID" --format json 2>/dev/null) && python3 -c 'import sys, json; d=json.loads(sys.stdin.read()); assert d.get("executed") is False and d.get("dry_run") is True' <<<"$SUSP_DRY" 2>/dev/null; then
  record_pass "monitors suspend dry-run guardrail" "executed=false, dry_run=true (0 writes)"
else
  record_fail "monitors suspend dry-run guardrail" "expected safe dry-run response"
fi

# 7. Graceful Error Handling Checks (non-zero exit, zero panics)
run_err_check "error: invalid monitor id" "" monitors get nonexistent-mon-999999999
run_err_check "error: invalid period" "" reports availability --monitor "$MON_ID" --period bad_period_xyz
run_err_check "error: invalid segment_type 0" "segment_type" reports busy-hours --monitor "$MON_ID" --segment-type 0
run_err_check "error: unknown columns flag" "Valid columns:" monitors list --columns nonexistent_col_xyz
run_err_check "error: reports missing target" "" reports availability

# 8. Live MCP Stdio JSON-RPC Checks
MCP_OUT=$(mktemp)
MCP_ERR=$(mktemp)
MCP_RC=0
python3 - "$MON_ID" <<'PY' | "$BIN" mcp >"$MCP_OUT" 2>"$MCP_ERR" || MCP_RC=$?
import json, sys
mon_id = sys.argv[1]
msgs = [
    {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "live_qa", "version": "1.0"}}},
    {"jsonrpc": "2.0", "method": "notifications/initialized"},
    {"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}},
    {"jsonrpc": "2.0", "id": 3, "method": "prompts/list", "params": {}},
    {"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "get_triage_snapshot", "arguments": {"limit": 5, "events_limit": 5}}},
    {"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "get_monitor_timeline", "arguments": {"monitor_id": mon_id, "period": "24h", "logs_limit": 3}}},
    {"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "run_full_rca", "arguments": {"monitor_id": mon_id, "days": 30, "activity_hours": 24}}},
    {"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "preview_it_automation", "arguments": {"mode": "create", "destination_monitor_ids": [mon_id], "name": "qa-preview-only", "action_type": "webhook", "config": {"action_url": "https://example.invalid/hook"}}}},
    {"jsonrpc": "2.0", "id": 8, "method": "tools/call", "params": {"name": "inspect_problems", "arguments": {"period": "30d", "monitor_id": mon_id}}},
    {"jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": {"name": "get_anomaly_insights", "arguments": {"period": "7d"}}},
    {"jsonrpc": "2.0", "id": 10, "method": "tools/call", "params": {"name": "get_security_posture", "arguments": {"days_to_expiry": 30}}},
    {"jsonrpc": "2.0", "id": 11, "method": "tools/call", "params": {"name": "get_performance_rankings", "arguments": {"monitor_type": "URL", "limit": 5}}},
    {"jsonrpc": "2.0", "id": 12, "method": "tools/call", "params": {"name": "get_sla_executive_report", "arguments": {"period": "7d"}}},
    {"jsonrpc": "2.0", "id": 13, "method": "tools/call", "params": {"name": "get_org_context", "arguments": {"monitor_id": mon_id}}},
    {"jsonrpc": "2.0", "id": 14, "method": "tools/call", "params": {"name": "discover_site24x7_apis", "arguments": {"domain": "network", "limit": 5}}},
    {"jsonrpc": "2.0", "id": 15, "method": "tools/call", "params": {"name": "execute_site24x7_api", "arguments": {"operation_id": "org.tags.create", "body": {"tag_name": "qa-dry-run"}}}},
]
for m in msgs:
    print(json.dumps(m))
PY

if [[ $MCP_RC -ne 0 ]]; then
  record_fail "mcp stdio session" "exit=$MCP_RC err=$(head -n 2 "$MCP_ERR" | tr '\n' ' ')"
else
  MCP_CHECK=$(python3 - "$MCP_OUT" <<'PY'
import json, sys
path = sys.argv[1]
with open(path) as f:
    lines = [l.strip() for l in f if l.strip()]
by_id = {}
for idx, line in enumerate(lines, 1):
    try:
        obj = json.loads(line)
    except Exception as e:
        print(f"FAIL|non-json stdout line {idx}: {e}")
        sys.exit(0)
    if obj.get("jsonrpc") != "2.0":
        print(f"FAIL|invalid jsonrpc version on line {idx}")
        sys.exit(0)
    by_id[obj["id"]] = obj

tools = by_id.get(2, {}).get("result", {}).get("tools", [])
prompts = by_id.get(3, {}).get("result", {}).get("prompts", [])
if len(tools) != 29:
    print(f"FAIL|expected 29 MCP tools, got {len(tools)}")
    sys.exit(0)
if len(prompts) != 33:
    print(f"FAIL|expected 33 MCP prompts, got {len(prompts)}")
    sys.exit(0)

for tid, name in [
    (4, "get_triage_snapshot"), (5, "get_monitor_timeline"), (6, "run_full_rca"),
    (7, "preview_it_automation"), (8, "inspect_problems"), (9, "get_anomaly_insights"),
    (10, "get_security_posture"), (11, "get_performance_rankings"),
    (12, "get_sla_executive_report"), (13, "get_org_context"),
    (14, "discover_site24x7_apis"), (15, "execute_site24x7_api"),
]:
    res = by_id.get(tid, {}).get("result", {})
    if res.get("isError") is True:
        txt = (res.get("content") or [{}])[0].get("text", "")
        print(f"FAIL|{name} returned tool error: {txt[:120]}")
        sys.exit(0)
    txt = (res.get("content") or [{}])[0].get("text", "")
    payload = json.loads(txt)
    if tid in (7, 15) and payload.get("executed") is not False:
        print(f"FAIL|{name} had executed != false")
        sys.exit(0)

print(f"PASS|tools={len(tools)} prompts={len(prompts)} calls=12 ok")
PY
)
  if [[ "$MCP_CHECK" == PASS\|* ]]; then
    record_pass "mcp live stdio json-rpc" "${MCP_CHECK#PASS|}"
  else
    record_fail "mcp live stdio json-rpc" "${MCP_CHECK#FAIL|}"
  fi
fi
rm -f "$MCP_OUT" "$MCP_ERR"

# 9. Optional live write -> map -> verify -> unmap -> delete cycle
if [[ "$INCLUDE_WRITE_TEST" == "true" ]]; then
  UP_URL_JSON=$("$BIN" monitors list --status up --type URL --limit 10 --format json 2>/dev/null || true)
  WRITE_MON_ID=$(python3 -c '
import sys, json
d = json.loads(sys.stdin.read())
items = d.get("items") or []
preferred = next((m["monitor_id"] for m in items if m.get("monitor_id") == "77012000000004049"), None)
print(preferred or (items[0]["monitor_id"] if items else ""))
' <<<"$UP_URL_JSON" 2>/dev/null || true)
  if [[ -z "$WRITE_MON_ID" ]]; then
    UP_ANY_JSON=$("$BIN" monitors list --status up --limit 1 --format json 2>/dev/null || true)
    WRITE_MON_ID=$(python3 -c '
import sys, json
d = json.loads(sys.stdin.read())
items = d.get("items") or []
print(items[0]["monitor_id"] if items else "")
' <<<"$UP_ANY_JSON" 2>/dev/null || true)
  fi
  WRITE_MON_ID="${WRITE_MON_ID:-$MON_ID}"
  echo "Using healthy monitor for write test: $WRITE_MON_ID"

  CREATE_NAME="s247-qa-dummy-$(date +%s)"
  CREATE_CFG='{"action_url":"https://httpbin.org/post","http_method":"POST","timeout":15}'
  APPLY_OUT=$("$BIN" rca automation apply --mode create --monitors "$WRITE_MON_ID" --name "$CREATE_NAME" --action-type webhook --config "$CREATE_CFG" --confirm --format json 2>&1) || APPLY_RC=$?
  APPLY_RC=${APPLY_RC:-0}
  if [[ $APPLY_RC -ne 0 ]]; then
    record_fail "live write test: create+map" "exit=$APPLY_RC output=$(echo "$APPLY_OUT" | tr '\n' ' ')"
  else
    ACT_ID=$(python3 -c 'import sys, json; d=json.loads(sys.stdin.read()); assert d.get("executed") is True; print(d.get("automation_id") or "")' <<<"$APPLY_OUT" 2>/dev/null || true)
    if [[ -z "$ACT_ID" ]]; then
      record_fail "live write test: create+map" "missing automation_id in response"
    else
      record_pass "live write test: create+map" "created+mapped $ACT_ID -> $WRITE_MON_ID"

      if "$BIN" rca automation audit --monitor "$WRITE_MON_ID" --format json | python3 -c "import sys, json; d=json.load(sys.stdin); hit=[a for a in d.get('available_automations',[]) if a['action_id']=='$ACT_ID' and a.get('mapped_to_target') is True]; assert len(hit)==1" 2>/dev/null; then
        record_pass "live write test: verify audit" "verified $ACT_ID in available_automations"
      else
        record_fail "live write test: verify audit" "$ACT_ID not found/mapped in available_automations"
      fi

      if "$BIN" monitors get "$WRITE_MON_ID" --format json | python3 -c "import sys, json; d=json.load(sys.stdin); raw=d.get('raw_attributes',{}); ids=[x.get('action_id') if isinstance(x, dict) else str(x) for x in raw.get('action_ids',[])]; assert '$ACT_ID' in ids and raw.get('perform_automation') is True" 2>/dev/null; then
        record_pass "live write test: verify GET /monitors/{id}" "confirmed $ACT_ID in raw_attributes.action_ids"
      else
        record_fail "live write test: verify GET /monitors/{id}" "$ACT_ID missing on monitor $WRITE_MON_ID"
      fi

      DEL_OUT=$("$BIN" rca automation delete --id "$ACT_ID" --monitors "$WRITE_MON_ID" --confirm --format json 2>&1) || DEL_RC=$?
      DEL_RC=${DEL_RC:-0}
      if [[ $DEL_RC -eq 0 ]] && python3 -c 'import sys, json; d=json.loads(sys.stdin.read()); assert d.get("executed") is True' <<<"$DEL_OUT" 2>/dev/null; then
        record_pass "live write test: unmap+delete" "cleaned up $ACT_ID"
      else
        record_fail "live write test: unmap+delete" "cleanup failed for $ACT_ID: $(echo "$DEL_OUT" | tr '\n' ' ')"
      fi

      CLEAN_AUDIT_OK=$("$BIN" rca automation audit --monitor "$WRITE_MON_ID" --format json | python3 -c '
import sys, json
d = json.load(sys.stdin)
all_autos = d.get("available_automations", []) + d.get("unmapped_automations", [])
left = [a for a in all_autos if "s247-qa-dummy-" in a.get("name", "")]
assert len(left) == 0, f"remaining dummy automations: {left}"
print("ok")
' 2>/dev/null || true)
      if [[ "$CLEAN_AUDIT_OK" == "ok" ]]; then
        record_pass "live write test: verify zero leftovers" "0 dummy automations remain"
      else
        record_fail "live write test: verify zero leftovers" "dummy automation still present in audit"
      fi
    fi
  fi
fi

echo ""
echo "========================================================================"
echo "  s247 Live QA Summary (PASS: $PASS_COUNT | FAIL: $FAIL_COUNT)"
echo "========================================================================"
printf "%-6s | %-42s | %s\n" "STATUS" "CHECK" "DETAILS"
printf "%-6s-+-%-42s-+-%s\n" "------" "------------------------------------------" "------------------------------"
for row in "${RESULTS[@]}"; do
  IFS='|' read -r st nm dt <<<"$row"
  printf "%-6s | %-42s | %s\n" "$st" "$nm" "$dt"
done
echo "========================================================================"

if [[ $FAIL_COUNT -ne 0 ]]; then
  exit 1
fi
exit 0
