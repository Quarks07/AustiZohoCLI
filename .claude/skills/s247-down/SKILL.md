---
name: s247-down
description: List all Down, Critical, and Trouble Site24x7 monitors sorted by response time descending
argument-hint: ""
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), immediately call `list_monitors` with:
- `statuses: ["down", "critical", "trouble"]`
- `sort_by: "response_time"`
- `desc: true`
- `page: 1`
- `limit: 25`

Render a crisp Markdown table (`Monitor ID`, `Name`, `Type`, `Status`, `RT (ms)`, `Duration`, `Groups`, `Outage Reason`). If zero monitors match, state clearly that all monitors are healthy.
