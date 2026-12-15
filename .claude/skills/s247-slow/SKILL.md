---
name: s247-slow
description: Show top slowest Site24x7 monitors ranked by response time descending
argument-hint: "[limit]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), immediately call `list_monitors` with:
- Parse `$ARGUMENTS` as integer `limit` if provided, otherwise default `limit: 10`.
- `sort_by: "response_time"`
- `desc: true`
- `page: 1`

Render a crisp Markdown table (`Monitor ID`, `Name`, `Type`, `Status`, `RT (ms)`, `Target`).
