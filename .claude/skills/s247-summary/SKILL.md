---
name: s247-summary
description: Fetch combined executive availability and latency summary report for a Site24x7 monitor
argument-hint: "<monitor-id> [period]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), parse `$ARGUMENTS`:
- First token: `monitor_id` (required). If empty, call `list_monitors` (`limit: 25`) to list valid IDs.
- Second token (optional): `period`, default `"24h"`.
- Immediately call `get_summary_report` with `monitor_id` and `period`.

Render a crisp Markdown summary table (`Monitor ID`, `Monitor`, `Type`, `Period`, `Availability %`, `Downtime`, `Outages`, `Min RT`, `Avg RT`, `Max RT`).
