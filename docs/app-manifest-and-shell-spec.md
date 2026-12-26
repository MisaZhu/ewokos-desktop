# App Package & Shell Contract Specification

> **Superseded by [`docs/app-development-spec.md`](./app-development-spec.md).**

EwokOS applications no longer use `nsh.json`. Every package under `/apps/<pkg>/` is defined by a single npm-compatible `package.json` with an `"ewok"` namespace declaring its `app`, `widget`, `service`, and `skill` entities.

## Quick Summary

- **Package Manifest**: `/apps/<pkg>/package.json` (top-level `entities[]`).
- **Entity Types**:
  - `app`: Windowed application or replaceable system shell (`role: "app" | "shell"`).
  - `widget`: Embeddable UI widget (or standalone desktop widget when `standalone: true`).
  - `service`: Headless, windowless business/system capability provider (`singleton: true` by default).
  - `skill`: Declarative Agent skill manual (`SKILL.md`, zero runtime cost).
- **Discovery Services**:
  - `ewok.apps.list`: Launchable apps (`type: "app"` and standalone `widget`s, plus native apps).
  - `ewok.entities.list`: Complete flat registry across all 4 entity types (`app`, `widget`, `service`, `skill`).
- **Session Shell Selection (`/etc/desk/session.json`)**:
  - Selects any installed package under `/apps/<pkg>` whose primary `app` entity declares `"role": "shell"` (e.g. `/apps/desktop` or `/apps/desktop-mobile`).
  - Runtime live switching persists overrides to `/tmp/desk-session.json` and validates `"role": "shell"` via `ewok.session.switchShell`.
- **Process Isolation (`/bin/nsh --zygote`)**:
  - `--shell` runs in the sole privileged child process (`SHELL | CAPTURE | INPUT_INJECT | WANT_TOUCH`).
  - Every user app runs in its own isolated, unprivileged OS process forked from `--zygote` and exits cleanly on close.

For the full schema, directory layout, module resolution rules, performance constraints, and remote npm-compatible packaging contract, see [`docs/app-development-spec.md`](./app-development-spec.md).
