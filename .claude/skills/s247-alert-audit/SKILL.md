---
name: s247-alert-audit
description: Audit Site24x7 thresholds, notification profiles, user groups, third-party integrations, and missed alerts
argument-hint: "[monitor-id] [days]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), parse `$ARGUMENTS`:
- Optional first non-integer token: `monitor_id` (omit for full-account audit).
- Optional integer token: `days`, default `30`.
- Immediately call **`audit_alerting_config`** in **1 single tool call**.

Render crisp Markdown tables for:
1. **Severity Summary** (`critical_count`, `high_count`, `medium_count`, `low_count`, `summary`)
2. **Configuration Gaps** (`gaps`)
3. **Threshold Misconfigurations** (`misconfigurations`)
4. **Third-Party Integration Findings** (`third_party_findings`)
5. **Missed Alerts** (`missed_alerts`) & any `warnings`.
