---
name: s247-noc
description: Show Site24x7 NOC view filtered to unhealthy and impacted monitors only
argument-hint: "[group]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), immediately call both tools:
1. `get_dashboard_overview` with `group_by: "overview"`, `only_issues: true`, and `group` from `$ARGUMENTS` if non-empty.
2. `list_monitors` with `only_issues: true`, `sort_by: "status"`, `desc: false`, and `group` from `$ARGUMENTS` if non-empty.

Render a dense Markdown NOC table ordered by urgency (`Down` -> `Critical` -> `Trouble` -> `ConfigurationError`) with columns: `Monitor ID`, `Name`, `Type`, `Status`, `RT (ms)`, `Duration`, `Groups`, `Outage Reason`. Keep commentary minimal.
