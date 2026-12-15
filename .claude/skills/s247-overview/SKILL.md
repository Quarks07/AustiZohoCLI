---
name: s247-overview
description: Show Site24x7 dashboard KPI overview, failing monitors, and slowest monitors
argument-hint: "[group]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), immediately call `get_dashboard_overview`:
- Set `group_by: "overview"`.
- Parse `$ARGUMENTS`: if non-empty, pass `group` as the trimmed value; otherwise omit `group`.
- Do not ask follow-up questions when `$ARGUMENTS` is empty.

Format the response concisely as Markdown tables:
1. **KPI Summary** (`Total`, `Up`, `Down`, `Trouble`, `Critical`, `Maintenance`, `Health %`, `Avg RT`)
2. **Failing Monitors** (`ID`, `Name`, `Type`, `Status`, `RT`, `Duration`, `Reason`)
3. **Slowest Monitors** (`ID`, `Name`, `Type`, `Status`, `RT`, `Target`)
