---
name: s247-timeline
description: Build a unified root-cause incident timeline for a monitor (detail + events + outages + poll logs)
argument-hint: "<id-or-name> [period]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), parse `$ARGUMENTS`:
- First token: `monitor_id` (required; ID or display name). If `$ARGUMENTS` is empty, call `list_monitors` (`statuses: ["down", "critical", "trouble"]`) and ask which monitor to investigate.
- Optional second token: `period` (`1h`, `24h`, `today`, `yesterday`, `7d`, `30d`), default `"24h"`.
- Otherwise immediately call **`get_monitor_timeline`** in **1 single tool call** with `monitor_id`, `period`, and `logs_limit: 10`.

Synthesize a clean Markdown incident view:
1. **Monitor Status & Target** (from `summary` and `detail`)
2. **Merged Incident Timeline** (combining `events` & `outages` newest-first)
3. **Latest 10 Poll Check Logs** (`Timestamp`, `Location`, `Status`, `RT`, `Detail` from `poll_logs`)
4. **Warnings** (surface `warnings` clearly if any optional sub-endpoint failed or timed out)
5. **Root-Cause Summary** (2-3 bullets grounded in observed reasons/logs).
