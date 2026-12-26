# `apps/` — EwokOS Native Packages

This directory contains all pure-NSH EwokOS packages (including the desktop and mobile shells), structured according to the **[EwokOS App & Package Development Specification v1](../docs/app-development-spec.md)**.

Every package uses a single npm-compatible `package.json` (with top-level `"entities": [...]`) declaring its `app`, `widget`, `service`, and `skill` entities — **`nsh.json` is completely removed**. Both `make deploy-image` and `make deploy-apps` automatically discover every `apps/*/package.json`, precompile QuickJS bytecode (`bundle.nshb`), and deploy the package tree into `/apps/<pkg>/`.

## Built-In Packages

| Package | Entities (`app` / `widget` / `service` / `skill`) | Description |
| --- | --- | --- |
| `desktop/` | `os.app.Desktop` (`shell`), 5 shell widgets, `os.service.DesktopShell`, `os.skill.Desktop` | Desktop environment (wallpaper, MenuBar, Dock, StartMenu, ControlCenter) |
| `desktop-mobile/` | `os.app.DesktopMobile` (`shell`), 5 mobile widgets, `os.skill.DesktopMobile` | Mobile shell (StatusBar, HomeScreen, ControlShade, Recents, AssistiveButton) |
| `finder/` | `os.app.Finder`, `os.widget.FinderBrowser`, `os.service.Finder`, `os.skill.Finder` | File manager & package launcher (`ewok.fs.*`, `ewok.sys.launch`) |
| `terminal/` | `os.app.Terminal`, `os.widget.Terminal`, `os.service.Terminal`, `os.skill.Terminal` | Native VT100/ANSI terminal (`ewok.term.*` + `/bin/shell`) |
| `settings/` | `os.app.Settings`, 4 settings pane widgets, `os.service.Settings`, `os.skill.Settings` | System Settings (themes, wallpaper, display, Wi-Fi, Bluetooth, IME, shell mode) |
| `music/` | `os.app.Music`, `os.widget.MusicPlayer`, `os.service.Music`, `os.skill.Music` | Audio player & real-time visualizer (`desk-audio` Subsurface + `/dev/audio`) |
| `video/` | `os.app.Video`, `os.widget.VideoPlayer`, `os.service.Video`, `os.skill.Video` | High-FPS video player (`desk-video` Subsurface zero-copy swapchain) |
| `studio3d/` | `os.app.Studio3d`, `os.widget.Studio3dViewport`, `os.service.Studio3d`, `os.skill.Studio3d` | Real-time 3D showcase studio (`desk-3d` Subsurface swapchain) |
| `prism/` | `os.app.Prism`, `os.widget.PrismStudio`, `os.service.Prism`, `os.skill.Prism` | Desk Protocol v1.2 Spatial Compositor Studio (blur, transforms, capture, portals) |
| `weather/` | `os.widget.Weather` (`standalone`), `os.service.Weather`, `os.skill.Weather` | Standalone iOS-inspired Desktop Weather Widget (no heavy `app` shell) |
| `hello/` | `os.app.Hello`, `os.widget.HelloShowcase`, `os.skill.Hello` | macOS HIG component showcase |
| `shared/` | `@ewok/shared` library (`entities: []`) | Shared theme tokens, shell SDK, icons, responsive layout, IME, virtual keyboard |

## Creating a New Package

1. Create `apps/<pkg>/package.json` with top-level `"entities": [...]` and your `app/`, `widgets/`, `service/`, `skill/` files (see [`docs/app-development-spec.md`](../docs/app-development-spec.md)).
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
