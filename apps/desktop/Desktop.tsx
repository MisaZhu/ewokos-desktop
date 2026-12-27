// The EwokOS desktop shell, an NSH app like any other: deskd knows nothing
// of it. Zygote COW-forks `/bin/nsh --shell` (which loads `/apps/desktop`) at boot
// and this app opens its windows: the desktop (wallpaper), the menu bar,
// the Dock, and their menus. Another shell (a watch face, a phone home
// screen) is another app in apps/ started the same way.
//
// The windows open once the runtime publishes the display geometry; Dock
// items come from /etc/desk/shell.json.

import { effect, host, mount, signal } from "nsh";
import { Window } from "nsh/desktop";
import { About } from "./About";
import {
  isAppShownOnDesktop,
  isAppShownOnDock,
  isWidgetShownOnDesktop,
} from "../shared/appVisibility";
import { type DockItem, loadConfig, matches, type ShellConfig } from "./desktop-shell-service/config";
import { ControlCenter } from "./control-center-widget/ControlCenterWidget";
import { Desktop, DESKTOP_WINDOW } from "./desktop-surface-widget/DesktopSurfaceWidget";
import { Dock, windowOf } from "./dock-widget/DockWidget";
import { MenuBar } from "./menu-bar-widget/MenuBarWidget";
import { StartMenu } from "./start-menu-widget/StartMenuWidget";
import { CandidatePopup } from "../shared/ime";
import { createVirtualKeyboardController, VirtualKeyboard } from "../shared/keyboard";
import { fetchResolvedTheme } from "../shared/theme";
import { wallpaperIdForPath, wallpaperImageFor } from "../shared/wallpapers";
import {
  type AppEntry,
  connect,
  desktopApps,
  display,
  launch,
  mergePrefs,
  prefs,
  readText,
  type Rect,
  setBackground,
  setDisplayInsets,
  tokens,
  windows,
  wm,
} from "./desktop-shell-service/DesktopShellService";
import { resolveDockTheme, resolveEffectiveWallpaper, resolveMenuBarTheme } from "./desktop-shell-service/theme";

connect();
void setDisplayInsets({ top: 0, bottom: 0, left: 0, right: 0 });
void wm.setPolicy({
  mode: "desktop",
  stripDecorations: false,
  noImplicitMenubar: false,
  autoMaximize: false,
});

const config = signal<ShellConfig | null>(null);
const about = signal(false);
const controlCenterOpen = signal(false);
const startMenuOpen = signal(false);
const startAnchorX = signal<number | null>(null);
const keyboard = createVirtualKeyboardController();
let controlCenterDismissedAt = 0;
let startMenuDismissedAt = 0;
let loading = false;

effect(() => {
  if (display() === null || config() !== null || loading) return;
  loading = true;
  Promise.all([
    loadConfig(),
    readText("/etc/desk/settings.json").catch(() => null),
    readText("/tmp/desk-settings.json").catch(() => null),
    readText("/etc/desk/theme.json").catch(() => null),
    readText("/tmp/desk-theme.txt").catch(() => null),
  ]).then(([c, saved, liveSaved, themeFile, themeTxt]) => {
    const base: Record<string, unknown> = {
      desktopTitle: c.desktop.title,
      desktopSubtitle: c.desktop.subtitle,
      wallpaperFit: c.wallpaper?.fit ?? "cover",
      wallpaperPreset: c.wallpaper ? (wallpaperIdForPath(c.wallpaper.image) ?? "starwars") : "deep-space",
    };
    if (themeFile?.ok && themeFile.text) {
      try {
        const tj = JSON.parse(themeFile.text) as {
          theme?: string;
          style?: string;
          glassMode?: string;
        };
        if (typeof tj.theme === "string" && tj.theme) base.theme = tj.theme;
        if (typeof tj.style === "string" && tj.style) base.style = tj.style;
        if (typeof tj.glassMode === "string" && tj.glassMode) base.glassMode = tj.glassMode;
      } catch {}
    }
    if (saved?.ok && saved.text) {
      try {
        Object.assign(base, JSON.parse(saved.text));
      } catch {}
    }
    if (liveSaved?.ok && liveSaved.text) {
      try {
        Object.assign(base, JSON.parse(liveSaved.text));
      } catch {}
    }
    if (themeTxt?.ok && themeTxt.text?.trim()) {
      base.theme = themeTxt.text.trim();
    }
    // Apply final merged wallpaper/theme prefs BEFORE setting `config` so the
    // wallpaper sync effect fires once with the active preset (never decoding
    // the fallback wallpaper first).
    mergePrefs(base);
    void fetchResolvedTheme(prefs().theme, prefs());
    config.set(c);
  });
});

let lastBgKey: string | null = null;
effect(() => {
  const c = config();
  if (!c) return;
  const p = prefs();
  const effectiveWp = resolveEffectiveWallpaper(p);
  const img = wallpaperImageFor(effectiveWp, c.wallpaper?.image);
  const key = `${img ?? ""}::${p.wallpaperFit}`;
  if (key === lastBgKey) return;
  lastBgKey = key;
  setBackground(DESKTOP_WINDOW, img, p.wallpaperFit);
});

const showMenuBar = () => resolveMenuBarTheme(prefs()).visible;
const isFullTaskbar = () => resolveDockTheme(prefs()).dockLayout === "full-taskbar";

let lastInsetKey = "";
effect(() => {
  const top = showMenuBar() ? 28 : 0;
  const dockVis = (prefs().dockMode ?? "show") === "show";
  const bottom = isFullTaskbar() && dockVis ? 48 : 0;
  const k = `${top}:${bottom}`;
  if (k === lastInsetKey) return;
  lastInsetKey = k;
  void setDisplayInsets({ top, bottom, left: 0, right: 0 });
  if (!isFullTaskbar() && startMenuOpen()) startMenuOpen.set(false);
});

const sessionTick = signal(0);
host.on("ewok.session.changed", () => {
  sessionTick.set(sessionTick() + 1);
});

effect(() => {
  sessionTick();
  if (display() === null || config() === null) return;
  void wm.setPolicy({
    mode: "desktop",
    stripDecorations: false,
    noImplicitMenubar: !showMenuBar(),
    autoMaximize: false,
  });
});

function launchItem(item: DockItem) {
  return launch(item.app, item.args).catch((error: Error) => {
    console.warn(`shell: launching ${item.app}: ${error.message}`);
    throw error;
  });
}

function openItem(item: DockItem) {
  const existing = windowOf(item, windows());
  if (existing !== null) {
    const action = existing.state === "minimized" ? wm.restore(existing.id) : wm.activate(existing.id);
    action.then((ok) => {
      if (!ok && !windows().some((w) => matches(item, w))) launchItem(item);
    });
    return;
  }
  launchItem(item);
}

function openAbout() {
  if (about()) {
    Window.get("about")?.focus();
  } else {
    about.set(true);
  }
}

/** The display minus what nothing should cover (a cutout, a round edge). */
const area = (): Rect => display()!.safe;

function toggleControlCenter() {
  if (Date.now() - controlCenterDismissedAt < 350) {
    controlCenterDismissedAt = 0;
    return;
  }
  controlCenterOpen.set(!controlCenterOpen());
}

function closeControlCenter(byDismiss = false) {
  if (!controlCenterOpen()) return;
  if (byDismiss) controlCenterDismissedAt = Date.now();
  controlCenterOpen.set(false);
}

function toggleStartMenu() {
  if (Date.now() - startMenuDismissedAt < 350) {
    startMenuDismissedAt = 0;
    return;
  }
  if (controlCenterOpen()) controlCenterOpen.set(false);
  startMenuOpen.set(!startMenuOpen());
}

function closeStartMenu(byDismiss = false) {
  if (!startMenuOpen()) return;
  if (byDismiss) startMenuDismissedAt = Date.now();
  startMenuOpen.set(false);
}

function appEntryToDockItem(app: AppEntry): DockItem {
  if (app.native) {
    return {
      id: app.shortId || app.id,
      label: app.name,
      icon: app.icon || app.shortId,
      iconFile: app.iconFile,
      accent: app.accent,
      entityId: app.id,
      app: app.path,
      args: [],
      appId: app.shortId || app.id,
      section: "apps",
    };
  }
  const slug = app.shortId || app.id;
  return {
    id: slug,
    label: app.name,
    icon: app.icon || slug,
    iconFile: app.iconFile,
    accent: app.accent,
    entityId: app.id,
    app: "/bin/nsh",
    args: ["--app-id", slug, app.path],
    appId: slug,
    section: "apps",
  };
}

function findRegistryForDock(item: DockItem, list: AppEntry[]): AppEntry | undefined {
  const lowId = item.id.toLowerCase();
  const lowAppId = item.appId.toLowerCase();
  return list.find(
    (a) =>
      a.id.toLowerCase() === lowId ||
      a.shortId.toLowerCase() === lowId ||
      a.shortId.toLowerCase() === lowAppId ||
      a.icon.toLowerCase() === lowId,
  );
}

const effectiveDock = (): DockItem[] => {
  const base = config()?.dock ?? [];
  const vis = prefs().appVisibility;
  const reg = desktopApps();
  const out: DockItem[] = [];
  const seen = new Set<string>();

  for (const item of base) {
    const matched = findRegistryForDock(item, reg);
    const keys = [matched?.id, matched?.shortId, item.entityId, item.id, item.appId];
    if (!isAppShownOnDock(keys, true, vis)) continue;
    const enriched: DockItem = matched
      ? {
          ...item,
          entityId: matched.id,
          iconFile: item.iconFile ?? matched.iconFile,
          accent: item.accent ?? matched.accent,
        }
      : item;
    out.push(enriched);
    seen.add(item.id.toLowerCase());
    seen.add(item.appId.toLowerCase());
    if (matched) {
      seen.add(matched.id.toLowerCase());
      seen.add(matched.shortId.toLowerCase());
    }
  }

  for (const app of reg) {
    if (app.role === "shell") continue;
    if (seen.has(app.id.toLowerCase()) || seen.has(app.shortId.toLowerCase())) continue;
    if (!isAppShownOnDock([app.id, app.shortId], false, vis)) continue;
    out.push(appEntryToDockItem(app));
    seen.add(app.id.toLowerCase());
    seen.add(app.shortId.toLowerCase());
  }

  return out;
};

const desktopItems = (): DockItem[] => {
  const vis = prefs().appVisibility;
  const reg = desktopApps();
  const base = config()?.dock ?? [];
  const out: DockItem[] = [];
  const seen = new Set<string>();

  for (const app of reg) {
    if (app.role === "shell" || app.entityType === "widget") continue;
    if (!isAppShownOnDesktop([app.id, app.shortId], false, vis)) continue;
    out.push(appEntryToDockItem(app));
    seen.add(app.id.toLowerCase());
    seen.add(app.shortId.toLowerCase());
  }

  for (const item of base) {
    if (seen.has(item.id.toLowerCase()) || seen.has(item.appId.toLowerCase())) continue;
    if (!isAppShownOnDesktop([item.entityId, item.id, item.appId], false, vis)) continue;
    out.push(item);
    seen.add(item.id.toLowerCase());
    seen.add(item.appId.toLowerCase());
  }

  return out;
};

const desktopWidgets = (): string[] => {
  const vis = prefs().appVisibility;
  if (!vis) return [];
  const out: string[] = [];
  for (const [id, shown] of Object.entries(vis.widgets)) {
    if (shown && isWidgetShownOnDesktop([id], false, vis)) {
      out.push(id);
    }
  }
  return out;
};

// The root declares a window from the first render (About, closed), so the
// app has no implicit main window: every window is one of these.
function Shell() {
  return (
    <>
      <About open={about()} onOpenChange={about.set} />
      <StartMenu
        open={startMenuOpen}
        area={() => display()?.safe ?? { x: 0, y: 0, width: 1024, height: 768 }}
        anchorX={startAnchorX}
        dock={effectiveDock()}
        onLaunch={openItem}
        onAbout={openAbout}
        onClose={closeStartMenu}
      />
      <ControlCenter
        open={controlCenterOpen}
        area={() => display()?.safe ?? { x: 0, y: 0, width: 1024, height: 768 }}
        dock={effectiveDock()}
        keyboardOpen={keyboard.open}
        onToggleKeyboard={keyboard.toggle}
        onLaunch={openItem}
        onClose={closeControlCenter}
      />
      <VirtualKeyboard
        open={keyboard.open}
        displayWidth={() => display()?.width ?? 1024}
        displayHeight={() => display()?.height ?? 768}
        tokens={tokens}
        topInset={() => (showMenuBar() ? 28 : 0)}
        onClose={keyboard.close}
      />
      <CandidatePopup
        keyboardOpen={keyboard.open}
        displayWidth={() => display()?.width ?? 1024}
        displayHeight={() => display()?.height ?? 768}
        tokens={tokens}
      />
      <If when={display() !== null && config() !== null}>
        <Desktop
          display={display()!}
          config={config()!}
          desktopItems={desktopItems}
          desktopWidgets={desktopWidgets}
          onLaunch={openItem}
        />
        <If when={showMenuBar()}>
          <MenuBar
            area={area()}
            dock={effectiveDock()}
            onLaunch={openItem}
            onAbout={openAbout}
            controlCenterOpen={controlCenterOpen}
            onToggleControlCenter={toggleControlCenter}
            keyboardOpen={keyboard.open}
            onToggleKeyboard={keyboard.toggle}
          />
        </If>
        <Dock
          area={area()}
          items={effectiveDock}
          onLaunch={launchItem}
          startMenuOpen={startMenuOpen}
          onToggleStartMenu={toggleStartMenu}
          onStartAnchorX={(x) => {
            if (startAnchorX() !== x) startAnchorX.set(x);
          }}
          controlCenterOpen={controlCenterOpen}
          onToggleControlCenter={toggleControlCenter}
          onAbout={openAbout}
        />
      </If>
    </>
  );
}

mount(Shell);
