# EwokOS CLI & Package Manager Specification (`/bin/ewok`)

`/bin/ewok` is a pure-C, lightweight, zero-JS-runtime CLI and npm-compatible package manager for EwokOS.

## Design Goals

- **Fast & Lightweight**: Pure C11 ELF (~120 KB), < 2 ms startup, zero external runtime dependencies beyond `libdesk`, `libsocket`, and `libz`.
- **Multi-call BusyBox Aliases**: `/bin/app`, `/bin/widget`, `/bin/service`, `/bin/skill`, `/bin/window`, `/bin/desktop` are 0-byte ext3 hardlinks to `/bin/ewok` dispatched via `basename(argv[0])`.
- **Git-Style Extensibility**: Unknown subcommands `ewok <foo> ...` automatically fall back to `/bin/ewok-<foo>` or `/usr/libexec/ewok/ewok-<foo>`.
- **Agent-Friendly**:
  - Unified WebOS JSON envelope (`--json` or `EWOK_OUTPUT=json`):
    - Success: `{"ok":true,"data":...,"meta":{"command":"...","ms":...}}`
    - Error: `{"ok":false,"error":"...","meta":{"command":"...","code":"...","ms":...}}`
  - Machine-readable command & parameter schema: `ewok help [path...] --schema`.
  - Clean exit codes: `0` OK, `1` runtime error, `2` invalid params, `3` ambiguous target (`meta.candidates[]`), `4` stale state (`meta.currentRevision`).
  - `/bin/shell`-safe argument styles (no fragile quote escaping needed): `--key value`, `key=value`, `-p <json>`, or `--stdin`.

## Command Tree

### Entity Namespaces (`app | widget | service | skill`)

- `ewok <kind> list`
- `ewok <kind> desc <id>`
- `ewok <kind> deps <id>`
- `ewok app|widget open <id> [--force]`
- `ewok app|widget close <id|instanceId>`
- `ewok app|widget instances [id]`
- `ewok app|widget state <id|instanceId>`
- `ewok app|widget control <id|instanceId> <action> [--key val | key=val | -p json] [--widget <id>] [--expected-revision <n>]`
- `ewok skill read <id>`
- `ewok <kind> install|update|uninstall <spec>` (delegates to `pkg`)

### npm-Compatible Package Manager (`pkg` + Top-Level Verb Aliases)

Top-level shortcuts: `ewok install` (`i`, `add`), `ewok uninstall` (`rm`, `remove`), `ewok update` (`up`), `ewok search`, `ewok info`, `ewok outdated`, `ewok verify`, `ewok ls`.

- `ewok pkg list` — installed packages under `/apps/*` merged with `/etc/desk/packages.lock.json`
- `ewok pkg search [query]` — queries `GET /-/v1/search?text=<q>`
- `ewok pkg info <pkg>` — queries `GET /<pkg>` packument
- `ewok pkg install <spec...>` — accepts `@scope/name[@ver]`, short name (`clock`), entity ID (`os.widget.Clock`), local `.tgz`, or local directory; verifies SHA-256 SRI integrity, extracts `.tgz` atomically into `/apps/.staging/` → `/apps/<slug>`, recursively installs missing `dependsOn`, and validates the entity dependency graph (`widget -> app` ban + cycle check)
- `ewok pkg update [pkg...]` — checks `dist-tags.latest` and upgrades
- `ewok pkg uninstall <pkg> [--force]` — protects built-in packages and reverse dependencies, closes running windows via `libdesk`, removes `/apps/<slug>`, updates lockfile
- `ewok pkg outdated` — compares installed versions against registry `dist-tags.latest`
- `ewok pkg verify` — checks all `/apps/*/package.json`, entry files, and entity dependency graph
- `ewok pkg registry [get | set <url> | ping]` — manages `/etc/desk/pkg.json`

### Window, Desktop & System

- `ewok window list|focus|close|minimize|maximize|restore|bounds|move|resize`
- `ewok desktop info|theme|wallpaper|shell`
- `ewok system info|procs|display`

## Default Mac Host Repository (`~/Documents/ewokos-apps`)

`scripts/ewok-registry.py` exposes `~/Documents/ewokos-apps` over the standard npm Registry HTTP protocol on port `4873`:

- Mac host: `http://127.0.0.1:4873`
- EwokOS inside QEMU (user-mode SLIRP): `http://10.0.2.2:4873` (configured in `/etc/desk/pkg.json`)
- Switching to any external npm/Verdaccio registry later: `ewok pkg registry set http://<host>:<port>` (or scoped `"registries": { "@scope": "http://..." }` in `/etc/desk/pkg.json`).
