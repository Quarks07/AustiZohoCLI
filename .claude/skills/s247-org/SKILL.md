---
name: s247-org
description: Parallel Site24x7 organization context (tags, rules, users, status pages, dashboard views, automation logs)
argument-hint: "[YYYY-MM-DD] [monitor-id]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server, immediately call **`get_org_context`** in **1 single tool call**:
- Pass `date` and/or `monitor_id` if supplied in `$ARGUMENTS`.

Present resource counts and details for tags, configuration rules, users, status pages, dashboard views, IT automation execution logs, and monitor notes.
