# `apps/` — EwokOS Native Packages

This directory contains all pure-NSH EwokOS packages (including the desktop and mobile shells), structured according to the **[EwokOS App & Package Development Specification v1](../docs/app-development-spec.md)**.

Every package uses a single npm-compatible `package.json` (with top-level `"entities": [...]`) declaring its `app`, `widget`, `service`, and `skill` entities — **`nsh.json` is completely removed**. Both `make deploy-image` and `make deploy-apps` automatically discover every `apps/*/package.json`, precompile QuickJS bytecode (`bundle.nshb`), and deploy the package tree into `/apps/<pkg>/`.

## Built-In Packages (Fractal Route-A Layout)

Each entity lives in a self-similar directory (`<name>/` for apps, `<name>-widget/` for widgets, `<name>-service/` for services, `<name>-skill/` for skills) with its own `package.json` — with **no extra `app/`, `widgets/`, `service/`, `skill/` wrapper folders**. Every entity can exist standalone at `/apps/<entity>/` OR be nested directly inside an app/widget cluster `/apps/<cluster>/<entity>/`. A pure app can also contain only `package.json` + `App.tsx` with zero sub-entities.

| Package / Cluster | Entities (`app` / `widget` / `service` / `skill`) | Description |
| --- | --- | --- |
| `desktop/` | `os.app.Desktop` (`shell`), `desktop-shell-service/`, 5 `*-widget/`, `desktop-skill/` | Desktop environment (wallpaper, MenuBar, Dock, StartMenu, ControlCenter) |
| `desktop-mobile/` | `os.app.DesktopMobile` (`shell`), `mobile-app-feed-service/`, 6 `*-widget/`, `desktop-mobile-skill/` | Mobile shell (StatusBar, HomeScreen, ControlShade, Recents, AssistiveButton, AppFeedHud) |
| `finder/` | `os.app.Finder`, `finder-service/`, `finder-browser-widget/`, `finder-skill/` | File manager & package launcher (`ewok.fs.*`, `ewok.sys.launch`) |
| `terminal/` | `os.app.Terminal`, `terminal-service/`, `terminal-widget/`, `terminal-skill/` | Native VT100/ANSI terminal (`ewok.term.*` + `/bin/shell`) |
| `settings/` | `os.app.Settings`, `settings-service/`, 4 `settings-*-widget/`, `settings-skill/` | System Settings (themes, wallpaper, display, Wi-Fi, Bluetooth, IME, shell mode) |
| `music/` | `os.app.Music`, `music-service/`, `music-player-widget/`, `music-skill/` | Audio player & real-time visualizer (`desk-audio` Subsurface + `/dev/audio`) |
| `video/` | `os.app.Video`, `video-service/`, `video-player-widget/`, `video-skill/` | High-FPS video player (`desk-video` Subsurface zero-copy swapchain) |
| `studio3d/` | `os.app.Studio3d`, `studio3d-service/`, `studio3d-viewport-widget/`, `studio3d-skill/` | Real-time 3D showcase studio (`desk-3d` Subsurface swapchain) |
| `prism/` | `os.app.Prism`, `prism-service/`, `prism-studio-widget/`, `prism-skill/` | Desk Protocol v1.2 Spatial Compositor Studio (blur, transforms, capture, portals) |
| `weather-widget/` | `os.widget.Weather` (`standalone`), `weather-service/`, `weather-skill/` | Standalone iOS-inspired Desktop Weather Widget (no heavy `app` shell) |
| `ewokos-skill/` | `os.skill.EwokOS` | Standalone system skill & reference documentation |
| `ewok-agent/` | `os.app.EwokAgent`, `ewok-agent-service/`, `ewok-agent-widget/`, `ewok-agent-skill/` | Native AI coding & OS operations agent |
| `hello/` | `os.app.Hello`, `hello-showcase-widget/`, `hello-skill/` | macOS HIG component showcase (no service required) |
| `shared/` | `@ewok/shared` library (`entities: []`) | Shared theme tokens, shell SDK, icons, responsive layout, IME, virtual keyboard |

## Creating a New Package

1. Create a standalone entity (`apps/<name>/` for an app, `apps/<name>-widget/`, `apps/<name>-service/`, or `apps/<name>-skill/`) — or nest `*-service/`, `*-widget/`, `*-skill/` directly inside an app cluster — each with its own `package.json` (see [`docs/app-development-spec.md`](../docs/app-development-spec.md)).
2. Hot-sync into the EwokOS disk image:
   ```sh
   make deploy-apps
   ```

## Host Services (`ewok.*`)

Declared in `nsh/platform/src/services.rs` and implemented in `nsh/runtime/src/services.rs`:

- `ewok.apps.list` / `ewok.entities.list` — discover installed apps and all 4 entity classes (`app`, `widget`, `service`, `skill`)
- `ewok.fs.list` / `ewok.fs.read` / `ewok.fs.write` — read/write EwokOS VFS (writes are sandboxed)
- `ewok.wm.subscribe` / `ewok.wm.{activate,minimize,maximize,restore,close,setPolicy,setMinTarget}` — window management
- `ewok.sys.launch` — launch an isolated NSH package process via `/bin/nsh --zygote` or a native ELF executable
- `ewok.display.*` / `ewok.gpu.info` / `ewok.theme.*` / `ewok.session.*` — display, GPU, theme, and shell session control
- `ewok.subsurface.{attach,cmd,status,detach}` — manage native Subsurface media/3D engines
- `ewok.term.{spawn,write,resize,close}` — native PTY terminal sessions
- `ewok.state.{save,load}` / `ewok.lifecycle.setKeepAlive` — hibernation state & keep-alive
