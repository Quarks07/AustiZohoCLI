---
name: s247-problems
description: Inspect Zia AIOps Problems, causal paths, and optional native Site24x7 per-outage RCA
argument-hint: "[period] [problem_id] [monitor_id]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server, immediately call **`inspect_problems`** in **1 single tool call**:
- Pass arguments parsed from `$ARGUMENTS` (default `{"period": "30d"}`; include `problem_id` and/or `monitor_id` if provided).

Present detected problems, any correlated causal paths, and native `/monitors/rca` outage diagnostics clearly in Markdown.
