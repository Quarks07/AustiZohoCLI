---
name: s247-automation
description: Audit existing/unmapped Site24x7 IT Automations, view KB recommendations, and safely preview dry-run remediation
argument-hint: "<monitor-id> [audit|reuse|create] [automation-id]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), parse `$ARGUMENTS`:
- If empty, call `list_monitors` (`limit: 25`) and ask which monitor to audit for IT Automation.
- First token: `monitor_id` (required).
- Optional second token: `mode` (`audit` default, `reuse`, or `create`).
- Optional third token: `automation_id` (when `mode=reuse`).
- Always start by calling **`audit_it_automations`** (`monitor_id`).
- If `mode` is `reuse` or `create`, ALSO call the read-only **`preview_it_automation`** tool to generate the safe dry-run plan—NEVER execute writes (`apply_it_automation` with `dry_run: false, confirm: true`) without the user's explicit confirmation.

Render crisp Markdown sections:
1. **IT Automation Summary & Remediation Hint**
2. **Available / Mapped Automations** (`Action ID`, `Name`, `Action Type`, `Mapped`, `Applicability Reason`)
3. **Unmapped Org Automations** (`Action ID`, `Name`, `Action Type`, `Status`)
4. **Missing KB Recommendations** (`Template ID`, `Name`, `Action Type`, `Trigger Condition`, `Rationale`)
5. **Planned Dry-Run Requests** (if `preview_it_automation` was called) + **Warnings**.
