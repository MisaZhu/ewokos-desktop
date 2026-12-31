---
name: sysmon-skill
description: Monitor live EwokOS CPU, per-core load, memory breakdown, SoC temperature, ARM clock, and compositor FPS via os.widget.SysMon and os.service.SysMon.
---

# EwokOS System Monitor Skill

## Entities
- **`os.service.SysMon`** (`sysmon-service/SysMonService.ts`): Live hardware telemetry service polling `ewok.sys.hardware` with 32-sample ring buffers.
- **`os.widget.SysMon`** (`SysMonWidget.tsx`): Resizable, theme-adaptive (macOS / Windows 11 Fluent / AR HUD) standalone & embeddable desktop widget supporting transparent HUD mode.

## Actions
- `ewok widget open os.widget.SysMon` — Launch standalone desktop widget.
- `ewok widget state os.widget.SysMon --json` — Read live CPU %, memory %, temperature, FPS, uptime, and layout state.
- `ewok widget control os.widget.SysMon setTransparent transparent=true` — Toggle transparent floating HUD mode.
- `ewok widget control os.widget.SysMon refresh` — Poll hardware immediately.
