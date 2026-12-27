// EwokOS Mobile / iPadOS-style Touch Shell (`/apps/desktop-mobile`).
//
// An independent first-class shell plugin (`role: "shell"`) coexisting alongside
// `/apps/desktop`. Uses Desk Protocol v1.3:
//   - DESK_WM_POLICY_MOBILE (auto-maximize normal windows, hide desktop titlebars)
//   - Top safe-area inset for StatusBar only (bottom inset = 0 so apps render
//     full-bleed without conflicting with host iPad / iPhone home indicator bars)
//   - Zero-occlusion Douyin-style vertical app switching via nested-scroll
//     boundary handoff (`DESK_REQ_GESTURE_HANDOFF` -> `app_feed` gesture grab),
//     plus StatusBar pull/wheel and Alt+Wheel direct bypass
//   - Right-edge translucent circular AssistiveTouch control button + quick menu
//   - System edge gesture grabs (edge_bottom -> Home/Recents, edge_top -> Control Center,
//     edge_left -> Back / previous app, edge_right -> next app)

import { cleanup, effect, host, mount, signal } from "nsh";
import { Window } from "nsh/desktop";
import { createAppFeedController, type FeedDirection } from "./mobile-app-feed-service/MobileAppFeedService";
import { AppFeedHud, computeAppFeedHudBounds } from "./app-feed-hud-widget/AppFeedHudWidget";
import {
  type AssistiveAnchor,
  AssistiveButton,
  AssistiveMenu,
  computeAssistiveButtonBounds,
  computeAssistiveMenuBounds,
  DEFAULT_ASSISTIVE_ANCHOR,
  snapAssistiveAnchor,
} from "./assistive-button-widget/AssistiveButtonWidget";
import { computeControlShadeBounds, ControlShade } from "./control-shade-widget/ControlShadeWidget";
import { HomeScreen } from "./home-screen-widget/HomeScreenWidget";
import { computeRecentsBounds, RecentsOverlay } from "./recents-overlay-widget/RecentsOverlayWidget";
import { CandidatePopup } from "../shared/ime";
import { createVirtualKeyboardController, VirtualKeyboard } from "../shared/keyboard";
import {
  type AppEntry,
  connectShell,
  type GestureEvent,
  launchApp as launchRegistryApp,
  mergeShellPrefs,
  refreshShellApps,
  refreshShellWindows,
  shellApps,
  shellDisplay,
  shellDisplayApi,
  shellGesture,
  shellPrefs,
  shellReadText,
  shellSetBackground,
  shellTokens,
  shellWindows,
  shellWm,
} from "../shared/shell";
import { WALLPAPERS } from "../shared/wallpapers";
import { STATUS_BAR_H, StatusBar } from "./status-bar-widget/StatusBarWidget";

function MobileShell() {
  const showRecents = signal(false);
  const showShade = signal(false);
  const keyboard = createVirtualKeyboardController();
  const showAssistiveMenu = signal(false);
  const assistiveAnchor = signal<AssistiveAnchor>(DEFAULT_ASSISTIVE_ANCHOR);
  const gestureCancelTick = signal(0);
  let assistiveMenuDismissedAt = 0;
  let shadeDismissedAt = 0;

  const width = () => shellDisplay()?.width ?? 420;
  const height = () => shellDisplay()?.height ?? 912;
  const workHeight = () => Math.max(200, height() - STATUS_BAR_H);

  const syncAssistiveMenuBounds = () => {
    const d = shellDisplay();
    if (!d || d.width <= 0 || d.height <= 0) return;
    const mb = computeAssistiveMenuBounds(d.width, d.height, assistiveAnchor());
    Window.get("mobile-assistive-menu")?.setBounds({
      origin: { x: mb.x, y: mb.y },
      size: { width: mb.width, height: mb.height },
    });
  };

  const syncShadeBounds = () => {
    const d = shellDisplay();
    if (!d || d.width <= 0 || d.height <= 0) return;
    const sb = computeControlShadeBounds(d.width, d.height);
    Window.get("mobile-shade")?.setBounds({
      origin: { x: sb.x, y: sb.y },
      size: { width: sb.width, height: sb.height },
    });
  };

  const syncRecentsBounds = () => {
    const d = shellDisplay();
    if (!d || d.width <= 0 || d.height <= 0) return;
    const rb = computeRecentsBounds(d.width, d.height);
    Window.get("mobile-recents")?.setBounds({
      origin: { x: rb.x, y: rb.y },
      size: { width: rb.width, height: rb.height },
    });
  };

  const closeAssistiveMenu = (byDismiss = false) => {
    if (!showAssistiveMenu()) return;
    if (byDismiss) assistiveMenuDismissedAt = Date.now();
    showAssistiveMenu.set(false);
  };

  const closeShade = (byDismiss = false) => {
    if (!showShade()) return;
    if (byDismiss) shadeDismissedAt = Date.now();
    showShade.set(false);
  };

  const closeOverlays = () => {
    showRecents.set(false);
    showShade.set(false);
    showAssistiveMenu.set(false);
  };

  const appFeed = createAppFeedController({
    getWindows: () => shellWindows(),
    getWorkHeight: workHeight,
    wm: shellWm,
    onBeforeSwitch: () => {
      closeOverlays();
      if (keyboard.open()) {
        keyboard.close();
      }
    },
  });

  effect(() => {
    appFeed.syncWindows(shellWindows());
  });
  cleanup(() => appFeed.dispose());

  // Dynamically hold the `app_feed` gesture grab ONLY when >= 2 apps are open
  // and no modal shell overlay is active. VirtualKeyboard is an overlay window
  // (never hands off to app_feed), so keeping app_feed active while the keyboard
  // is open lets users swipe on the app body above the keyboard (e.g. XTerm /
  // Terminal) to dismiss the keyboard and switch apps seamlessly.
  const canFeedSwitch = () =>
    shellDisplay() !== null &&
    !showRecents() &&
    !showShade() &&
    !showAssistiveMenu() &&
    appFeed.feedWindows().length >= 2 &&
    appFeed.activeWindow() !== null;

  let feedGrabDesired = false;
  let feedGrabId: number | null = null;
  let feedGrabSeq = 0;

  const syncFeedGrab = (want: boolean) => {
    if (want === feedGrabDesired) return;
    feedGrabDesired = want;
    const seq = ++feedGrabSeq;
    if (want) {
      void shellGesture.grab("app_feed", 1).then((res) => {
        if (!res?.ok || typeof res.grabId !== "number") return;
        if (!feedGrabDesired || seq !== feedGrabSeq) {
          void shellGesture.ungrab(res.grabId);
          return;
        }
        feedGrabId = res.grabId;
      });
    } else if (feedGrabId !== null) {
      const gid = feedGrabId;
      feedGrabId = null;
      void shellGesture.ungrab(gid);
    }
  };

  effect(() => {
    syncFeedGrab(canFeedSwitch());
  });
  cleanup(() => syncFeedGrab(false));

  const launchApp = (app: AppEntry) => {
    appFeed.cancelDrag();
    appFeed.resetTransforms();
    closeOverlays();
    void launchRegistryApp(app);
  };

  const goHome = () => {
    appFeed.cancelDrag();
    appFeed.resetTransforms();
    closeOverlays();
    for (const w of shellWindows()) {
      if (w.state !== "minimized") {
        void shellWm.minimize(w.id);
      }
    }
  };

  const openRecents = () => {
    appFeed.cancelDrag();
    appFeed.resetTransforms();
    showShade.set(false);
    showAssistiveMenu.set(false);
    if (shellWindows().length === 0) {
      // No open apps: return directly to Home instead of showing an empty overlay.
      goHome();
      void refreshShellWindows();
      return;
    }
    syncRecentsBounds();
    showRecents.set(true);
    void refreshShellWindows();
  };

  // Automatically return Home if the last app closes while Recents is open.
  effect(() => {
    if (showRecents() && shellWindows().length === 0) {
      goHome();
    }
  });

  const openShade = () => {
    if (!showShade() && Date.now() - shadeDismissedAt < 350) {
      shadeDismissedAt = 0;
      return;
    }
    appFeed.cancelDrag();
    showRecents.set(false);
    showAssistiveMenu.set(false);
    syncShadeBounds();
    showShade.set(true);
  };

  const toggleAssistiveMenu = () => {
    if (!showAssistiveMenu() && Date.now() - assistiveMenuDismissedAt < 350) {
      assistiveMenuDismissedAt = 0;
      return;
    }
    showRecents.set(false);
    showShade.set(false);
    if (!showAssistiveMenu()) {
      syncAssistiveMenuBounds();
      showAssistiveMenu.set(true);
    } else {
      showAssistiveMenu.set(false);
    }
  };

  const cycleVisibleApp = (delta: number) => {
    const visible = shellWindows().filter((w) => w.state !== "minimized");
    if (visible.length <= 1) return;
    // Use the smooth vertical feed animation when all feed slots are currently visible;
    // otherwise switch directly among visible apps so minimized apps are never resurrected.
    if (delta !== 0 && visible.length === appFeed.feedWindows().length && appFeed.step(delta > 0 ? 1 : -1)) {
      return;
    }
    const focusedIdx = visible.findIndex((w) => w.focused);
    const nextIdx =
      focusedIdx < 0
        ? 0
        : (focusedIdx + delta + visible.length) % visible.length;
    const target = visible[nextIdx];
    if (target) {
      closeOverlays();
      void shellWm.activate(target.id);
    }
  };

  const handleBackGesture = () => {
    if (showRecents() || showShade() || showAssistiveMenu()) {
      closeOverlays();
      return;
    }
    // Only navigate among currently visible (non-minimized) apps so "Back" from
    // the Home Screen stays on Home and "Back" from a single active app returns
    // Home instead of unexpectedly resurrecting a previously minimized app.
    const visible = shellWindows().filter((w) => w.state !== "minimized");
    if (visible.length === 0) return;
    if (visible.length > 1) {
      cycleVisibleApp(-1);
    } else {
      goHome();
    }
  };

  let feedGestureActive = false;
  let topLeftFeedDrag = false;

  const hintDirFromDy = (dy: number): FeedDirection =>
    dy < -2 ? 1 : dy > 2 ? -1 : 0;

  const handleGesture = (g: GestureEvent) => {
    gestureCancelTick.set(gestureCancelTick() + 1);

    if (g.kind === "app_feed") {
      if (g.phase === "begin") {
        // Carry the initial post-boundary travel `g.dy` seamlessly into the drag
        // so both upward and downward flicks respond immediately with zero dead zone.
        feedGestureActive = appFeed.beginDrag(g.y, hintDirFromDy(g.dy), g.dy);
      } else if (g.phase === "update") {
        if (!feedGestureActive) {
          feedGestureActive = appFeed.beginDrag(g.y, hintDirFromDy(g.dy), g.dy);
        } else {
          appFeed.updateDrag(g.y);
        }
      } else if (g.phase === "end") {
        if (feedGestureActive) {
          feedGestureActive = false;
          appFeed.updateDrag(g.y);
          appFeed.endDrag();
        }
      } else if (g.phase === "cancel") {
        if (feedGestureActive) {
          feedGestureActive = false;
          appFeed.cancelDrag();
        }
      } else if (g.phase === "discrete" && Math.abs(g.dy) >= 24) {
        appFeed.step(g.dy < 0 ? 1 : -1);
      }
      return;
    }

    if (g.kind === "edge_bottom") {
      if (g.phase === "end" || g.phase === "discrete") {
        if (Math.abs(g.dy) > 90) {
          openRecents();
        } else {
          goHome();
        }
      }
    } else if (g.kind === "edge_top") {
      if (g.x >= width() * 0.72 && !topLeftFeedDrag) {
        if (g.phase === "end" || g.phase === "discrete") {
          openShade();
        }
      } else if (canFeedSwitch()) {
        if (g.phase === "begin") {
          topLeftFeedDrag = appFeed.beginDrag(g.y, hintDirFromDy(g.dy), g.dy);
        } else if (g.phase === "update") {
          if (!topLeftFeedDrag) {
            topLeftFeedDrag = appFeed.beginDrag(g.y, hintDirFromDy(g.dy), g.dy);
          } else {
            appFeed.updateDrag(g.y);
          }
        } else if (g.phase === "end") {
          if (topLeftFeedDrag) {
            topLeftFeedDrag = false;
            appFeed.updateDrag(g.y);
            appFeed.endDrag();
          } else if (Math.abs(g.dy) >= 24) {
            appFeed.step(-1);
          }
        } else if (g.phase === "cancel") {
          if (topLeftFeedDrag) {
            topLeftFeedDrag = false;
            appFeed.cancelDrag();
          }
        } else if (g.phase === "discrete" && Math.abs(g.dy) >= 24) {
          appFeed.step(-1);
        }
      }
    } else if (g.kind === "edge_left" && (g.phase === "end" || g.phase === "discrete")) {
      handleBackGesture();
    } else if (g.kind === "edge_right" && (g.phase === "end" || g.phase === "discrete")) {
      if (canFeedSwitch()) {
        appFeed.step(1);
      }
    }
  };

  connectShell({
    formFactor: (d) => (Math.min(d.width, d.height) >= 640 ? "tablet" : "mobile"),
    onGesture: handleGesture,
  });

  // Snap the draggable AssistiveButton to the nearest left/right screen edge
  // once deskd finishes an interactive move, and clear local press state.
  host.on(
    "ewok.window.moved",
    (ev: { window?: string; x?: number; y?: number }) => {
      if (ev?.window !== "mobile-assistive") return;
      if (typeof ev.x !== "number" || typeof ev.y !== "number") return;
      const d = shellDisplay();
      if (!d || d.width <= 0 || d.height <= 0) return;
      const snapped = snapAssistiveAnchor(ev.x, ev.y, d.width, d.height);
      const cur = assistiveAnchor();
      const changed =
        cur.side !== snapped.side || Math.abs(cur.yRatio - snapped.yRatio) > 0.002;
      if (changed) {
        assistiveAnchor.set(snapped);
      }
      gestureCancelTick.set(gestureCancelTick() + 1);
      const b = computeAssistiveButtonBounds(d.width, d.height, snapped);
      if (Math.abs(b.x - ev.x) > 1 || Math.abs(b.y - ev.y) > 1) {
        Window.get("mobile-assistive")?.setBounds({
          origin: { x: b.x, y: b.y },
          size: { width: b.width, height: b.height },
        });
      }
    },
  );

  // Fallback display query for host-side unit tests that do not emit ewok.connected.
  void shellDisplayApi.info().then((d) => {
    if (d && d.width > 0 && d.height > 0 && shellDisplay() === null) {
      shellDisplay.set(d);
      if (shellApps().length === 0) {
        const ff = Math.min(d.width, d.height) >= 640 ? "tablet" : "mobile";
        void refreshShellApps(ff);
        void refreshShellWindows();
      }
    }
  });

  // Configure Desk Protocol v1.3 Mobile WM policy: top inset for StatusBar only,
  // zero bottom inset so apps render full-bleed without colliding with host home bars.
  void shellWm.setPolicy({
    mode: "mobile",
    stripDecorations: true,
    noImplicitMenubar: true,
    autoMaximize: true,
  });
  void shellDisplayApi.setInsets({
    top: STATUS_BAR_H,
    bottom: 0,
    left: 0,
    right: 0,
  });
  void shellGesture.grab("edge_bottom", 1);
  void shellGesture.grab("edge_top", 1);
  void shellGesture.grab("edge_left", 1);
  void shellGesture.grab("edge_right", 1);

  // Load persisted appearance preferences (/tmp/desk-settings.json -> /etc/desk/settings.json)
  // before binding the wallpaper so we never eagerly decode the default wallpaper when another
  // photo preset or solid Studio backdrop is configured.
  const prefsLoaded = signal(false);
  void shellReadText("/tmp/desk-settings.json")
    .catch(() => ({ ok: false as const }))
    .then((r) => {
      if (r.ok && r.text) {
        try {
          mergeShellPrefs(JSON.parse(r.text));
          prefsLoaded.set(true);
          return;
        } catch {}
      }
      return shellReadText("/etc/desk/settings.json")
        .catch(() => ({ ok: false as const }))
        .then((r2) => {
          if (r2.ok && r2.text) {
            try {
              mergeShellPrefs(JSON.parse(r2.text));
            } catch {}
          }
          prefsLoaded.set(true);
        });
    });

  // Sync only the active wallpaper preset to the mobile Desktop layer once mounted & loaded.
  let lastBgKey: string | null = null;
  effect(() => {
    const d = shellDisplay();
    if (!d || !prefsLoaded()) return;
    const p = shellPrefs();
    const wp = WALLPAPERS.find((w) => w.id === p.wallpaperPreset) ?? WALLPAPERS[0];
    const img = wp?.image ?? null;
    const key = `${img ?? ""}::${p.wallpaperFit}`;
    if (key === lastBgKey) return;
    lastBgKey = key;
    void shellSetBackground("desktop", img, p.wallpaperFit);
  });

  // Keep core shell windows and minimize animation target synced to display dimensions across rotations.
  effect(() => {
    const d = shellDisplay();
    if (!d || d.width <= 0 || d.height <= 0) return;
    Window.get("desktop")?.setBounds({
      origin: { x: 0, y: 0 },
      size: { width: d.width, height: d.height },
    });
    Window.get("mobile-statusbar")?.setBounds({
      origin: { x: 0, y: 0 },
      size: { width: d.width, height: STATUS_BAR_H },
    });
    if (showRecents()) {
      const rb = computeRecentsBounds(d.width, d.height);
      Window.get("mobile-recents")?.setBounds({
        origin: { x: rb.x, y: rb.y },
        size: { width: rb.width, height: rb.height },
      });
    }
    if (showShade()) {
      const sb = computeControlShadeBounds(d.width, d.height);
      Window.get("mobile-shade")?.setBounds({
        origin: { x: sb.x, y: sb.y },
        size: { width: sb.width, height: sb.height },
      });
    }
    void shellWm.setPolicy({
      mode: "mobile",
      stripDecorations: true,
      noImplicitMenubar: true,
      autoMaximize: true,
      minTarget: {
        x: Math.max(0, Math.floor((d.width - 96) / 2)),
        y: Math.max(STATUS_BAR_H, d.height - 84),
        w: 96,
        h: 60,
      },
    });
  });

  // Keep AssistiveButton, AssistiveMenu, and transient AppFeedHud synced to display geometry.
  effect(() => {
    const d = shellDisplay();
    if (!d || d.width <= 0 || d.height <= 0) return;
    const anchor = assistiveAnchor();
    const ab = computeAssistiveButtonBounds(d.width, d.height, anchor);
    Window.get("mobile-assistive")?.setBounds({
      origin: { x: ab.x, y: ab.y },
      size: { width: ab.width, height: ab.height },
    });
    // Always keep AssistiveMenu bounds synced to the current display & anchor
    // even while hidden so opening it never flashes at a stale position.
    const mb = computeAssistiveMenuBounds(d.width, d.height, anchor);
    Window.get("mobile-assistive-menu")?.setBounds({
      origin: { x: mb.x, y: mb.y },
      size: { width: mb.width, height: mb.height },
    });
    if (appFeed.hudVisible()) {
      const hb = computeAppFeedHudBounds(d.width);
      Window.get("mobile-feed-hud")?.setBounds({
        origin: { x: hb.x, y: hb.y },
        size: { width: hb.width, height: hb.height },
      });
    }
  });

  // Declare popup windows at the root from the very first render (initially closed),
  // matching apps/desktop/App.tsx, so nsh-core never synthesizes an implicit Normal
  // main window while waiting for the initial display geometry from ewok.connected.
  return (
    <>
      <RecentsOverlay
        open={showRecents}
        width={width}
        height={height}
        onClose={() => showRecents.set(false)}
        onGoHome={goHome}
      />

      <ControlShade
        open={showShade}
        width={width}
        height={height}
        keyboardOpen={keyboard.open}
        onToggleKeyboard={keyboard.toggle}
        onClose={(byDismiss = false) => closeShade(byDismiss)}
        onLaunchApp={launchApp}
      />

      <VirtualKeyboard
        open={keyboard.open}
        displayWidth={width}
        displayHeight={height}
        tokens={shellTokens}
        topInset={() => STATUS_BAR_H}
        onClose={keyboard.close}
      />

      <CandidatePopup
        keyboardOpen={keyboard.open}
        displayWidth={width}
        displayHeight={height}
        tokens={shellTokens}
      />

      <AssistiveMenu
        open={showAssistiveMenu}
        width={width}
        height={height}
        anchor={assistiveAnchor}
        onClose={(byDismiss = false) => closeAssistiveMenu(byDismiss)}
        onGoHome={goHome}
        onOpenRecents={openRecents}
        onOpenShade={openShade}
        onBack={handleBackGesture}
      />

      <AppFeedHud width={width} feed={appFeed} />

      <If when={shellDisplay() !== null}>
        <Window
          id="desktop"
          level="desktopIcon"
          frame="none"
          defaultPosition={{ x: 0, y: 0 }}
          defaultSize={{ width: width(), height: height() }}
          focusable={false}
          movable={false}
          resizable={false}
          minimizable={false}
          maximizable={false}
          closable={false}
          taskbar={false}
          shadow={false}
        >
          <HomeScreen
            width={width}
            height={height}
            topInset={STATUS_BAR_H}
            bottomInset={0}
            onLaunchApp={launchApp}
          />
        </Window>

        <StatusBar
          width={width}
          cancelTick={gestureCancelTick}
          onOpenShade={openShade}
          onGoHome={goHome}
          feed={appFeed}
        />

        <AssistiveButton
          width={width}
          height={height}
          anchor={assistiveAnchor}
          menuOpen={showAssistiveMenu}
          cancelTick={gestureCancelTick}
          onToggleMenu={toggleAssistiveMenu}
          onCloseMenu={() => showAssistiveMenu.set(false)}
          onGoHome={goHome}
          onOpenRecents={openRecents}
        />
      </If>
    </>
  );
}

mount(MobileShell);
