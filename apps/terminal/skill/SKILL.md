---
name: terminal
description: Open and manage native VT100/ANSI multi-tab EwokOS /bin/shell PTY sessions in Terminal (os.app.Terminal / os.service.Terminal).
---

# Terminal (`@ewok/terminal`)

## Entities
- **`os.service.Terminal`** (`service/terminalService.ts`): Manages EwokOS `/dev/term<pid>` PTY sessions (`spawn`, `write`, `resize`, `close`, `onData`, `onExit`).
- **`os.widget.Terminal`** (`widgets/terminal/TerminalWidget.tsx`): Embeddable multi-tab VT100 terminal widget with adaptive theme palettes and middle path truncation.
- **`os.app.Terminal`** (`app/App.tsx`): Window shell hosting `<TerminalWidget />`.
