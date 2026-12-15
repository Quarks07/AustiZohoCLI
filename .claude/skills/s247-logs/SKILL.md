---
name: s247-logs
description: Fetch recent per-location poll check logs for a Site24x7 monitor
argument-hint: "<monitor-id> [YYYY-MM-DD] [limit]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), parse `$ARGUMENTS`:
- First token: `monitor_id` (required). If empty, call `list_monitors` (`limit: 25`) to list valid IDs.
- Optional `YYYY-MM-DD` date token: pass as `date` (if omitted, `s247` defaults to today's local date).
- Optional integer token: `limit`, default `25`.
- Immediately call `get_poll_logs` with `monitor_id`, optional `date`, and `limit`.

Render a crisp Markdown table (`Timestamp`, `Location`, `Status`, `RT (ms)`, `Detail`).
