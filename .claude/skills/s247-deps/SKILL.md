---
name: s247-deps
description: Discover upstream/downstream dependent monitors across Cloud/K8s/Server/APM/Network and compute blast radius
argument-hint: "<monitor-id> [auto|cloud|k8s|server|apm|network]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), parse `$ARGUMENTS`:
- If empty, call `list_monitors` (`limit: 25`) and ask which monitor to inspect.
- First token: `monitor_id` (required).
- Optional second token: `source` (`auto`, `cloud`, `k8s`, `server`, `apm`, `network`), default `"auto"`.
- Immediately call **`get_dependency_impact`** in **1 single tool call**.

Render crisp Markdown sections:
1. **Blast Radius Summary** (`root_monitor`, `source_used`, `blast_radius_count`, `affected_count`, `addm_status`, `summary`)
2. **Dependent Monitors Table** (`Monitor ID`, `Name`, `Type`, `Status`, `RT (ms)`, `Relation`, `Source`)
3. **Warnings** (surface `warnings` if any topology source returned 403/404).
