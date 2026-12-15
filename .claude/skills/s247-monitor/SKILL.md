---
name: s247-monitor
description: Inspect detailed live status, target, locations, and configuration for one Site24x7 monitor
argument-hint: "<id-or-name>"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), parse `$ARGUMENTS` as `id_or_name`.
- If `$ARGUMENTS` is empty, first call `list_monitors` (`limit: 25`) so you can show available monitors and ask which one to inspect.
- Otherwise immediately call `get_monitor` with `id_or_name` set to the trimmed `$ARGUMENTS`.

Present a crisp key-value Markdown table (`Monitor ID`, `Name`, `Type`, `Status`, `RT`, `Target`, `Groups`, `Poll Frequency`, `Timeout`, `Locations`, `Last Polled`, `Duration`, `Outage Reason`).
