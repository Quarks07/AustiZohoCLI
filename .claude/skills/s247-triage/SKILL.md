---
name: s247-triage
description: One-command Site24x7 NOC incident triage (KPIs, latency percentiles/outliers, failing & slow monitors, latest events)
argument-hint: "[refresh]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), immediately call **`get_triage_snapshot`** in **1 single tool call** (no follow-up questions):
- Pass `{"events_limit": 5, "limit": 10}` (and if `$ARGUMENTS` contains `refresh`, also pass `"refresh": true`).

Present a crisp NOC triage view using Markdown tables:
1. **Health & Latency Summary** (Total, Up, Down, Trouble, Critical, Health %, p50 / p95 / p99 RT, Outliers, `cache_hit`)
2. **Unhealthy Monitors** (from `failing_monitors`, sorted by response time descending)
3. **Outliers / Slowest Monitors** (from `overview.outliers` / `slowest_monitors`)
4. **Latest 5 Events** (from `latest_events`)
5. **Suggested Drill-Down**: list `/s247-timeline <monitor_id>` for the top impacted monitor(s).
