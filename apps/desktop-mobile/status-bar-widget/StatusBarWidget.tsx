// iOS / iPadOS Status Bar (PANEL, top safe-area inset).
// - Tap top-left clock/title -> Home; pull down from top-left/center -> 1:1 App Feed switch.
// - Scroll wheel over StatusBar -> step prev/next app.
// - Pull down or tap top-right status cluster -> Control Center.

import { cleanup, effect, Image, signal, Text, View } from "nsh";
import { Window } from "nsh/desktop";
import { GLYPHS, GLYPHS_DARK } from "../../shared/icons";
import { displayWindowTitle, queryDesktopFps, shellPrefs, shellTokens, shellWindows } from "../../shared/shell";
import type { AppFeedController } from "../mobile-app-feed-service/MobileAppFeedService";

export const STATUS_BAR_H = 34;

export interface StatusBarProps {
  width: () => number;
  cancelTick: () => number;
  onOpenShade: () => void;
  onGoHome: () => void;
  feed?: AppFeedController;
}

type PointerCoordsEvent = {
  phase?: string;
  position?: { x: number; y: number };
  pagePosition?: { x: number; y: number };
  touches?: Array<{
    position?: { x: number; y: number };
    pagePosition?: { x: number; y: number };
    pageX?: number;
    pageY?: number;
  }>;
  pageX?: number;
  pageY?: number;
  delta?: { x?: number; y?: number };
  deltaY?: number;
};

function readEventY(ev?: PointerCoordsEvent): number | null {
  if (!ev) return null;
  if (ev.pagePosition) return ev.pagePosition.y;
  const t0 = ev.touches?.[0];
  if (t0?.pagePosition) return t0.pagePosition.y;
  if (typeof t0?.pageY === "number") return t0.pageY;
  if (typeof ev.pageY === "number") return ev.pageY;
  if (ev.position) return ev.position.y;
  if (t0?.position) return t0.position.y;
  return null;
}

function formatTime(d: Date): string {
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

function useDesktopFps() {
  const fps = signal(0);
  let stopped = false;
  let busy = false;
  const poll = () => {
    if (stopped || busy) return;
    busy = true;
    queryDesktopFps().then(
      (n) => {
        busy = false;
        if (!stopped && n !== fps()) fps.set(n);
      },
      () => {
        busy = false;
      },
    );
  };
  poll();
  const timer = setInterval(poll, 500);
  cleanup(() => {
    stopped = true;
    clearInterval(timer);
  });
  return fps;
}

const FEED_DRAG_SLOP_PT = 8;

export function StatusBar(props: StatusBarProps) {
  const clock = signal(formatTime(new Date()));
  const fps = useDesktopFps();
  let timer: ReturnType<typeof setTimeout> | null = null;
  let disposed = false;

  const scheduleClock = () => {
    if (disposed) return;
    const now = Date.now();
    const date = new Date(now);
    clock.set(formatTime(date));
    // During early boot before timed sets wall clock (year < 2000), poll every 1s
    // so 08:00 updates immediately; once synced, wake only at minute boundaries.
    const delayMs =
      date.getFullYear() < 2000
        ? 1_000
        : Math.max(1_000, (60 - date.getSeconds()) * 1_000 - date.getMilliseconds() + 50);
    timer = setTimeout(scheduleClock, delayMs);
  };
  scheduleClock();
  cleanup(() => {
    disposed = true;
    if (timer !== null) {
      clearTimeout(timer);
      timer = null;
    }
  });

  let pullActive = false;
  let lastWheelStepMs = 0;
  let leftPointerMode: "none" | "mouse" | "touch" = "none";
  let leftStartY = 0;
  let leftFeedEngaged = false;

  const resetLeftDrag = (cancelFeed: boolean) => {
    const wasEngaged = leftFeedEngaged;
    leftPointerMode = "none";
    leftFeedEngaged = false;
    if (cancelFeed && wasEngaged) {
      props.feed?.cancelDrag();
    }
  };
  cleanup(() => resetLeftDrag(true));

  let seenCancelTick = props.cancelTick();
  effect(() => {
    const t = props.cancelTick();
    if (t !== seenCancelTick) {
      seenCancelTick = t;
      pullActive = false;
      resetLeftDrag(false);
    }
  });

  const activeApp = () => shellWindows().find((w) => w.state !== "minimized");
  const hasActiveApp = () => Boolean(activeApp());

  const activeAppTitle = () => {
    const focused = shellWindows().find((w) => w.focused && w.state !== "minimized");
    return focused ? displayWindowTitle(focused) : "";
  };

  const onLeftDown = (mode: "mouse" | "touch", ev?: PointerCoordsEvent) => {
    if (leftPointerMode !== "none" && leftPointerMode !== mode) return;
    const y = readEventY(ev);
    if (y === null) return;
    leftPointerMode = mode;
    leftStartY = y;
    leftFeedEngaged = false;
  };

  const onLeftMove = (mode: "mouse" | "touch", ev?: PointerCoordsEvent) => {
    if (leftPointerMode !== mode) return;
    const y = readEventY(ev);
    if (y === null) return;
    const dy = y - leftStartY;
    if (!leftFeedEngaged) {
      if (Math.abs(dy) < FEED_DRAG_SLOP_PT) return;
      if (props.feed && props.feed.feedWindows().length >= 2 && hasActiveApp()) {
        leftFeedEngaged = props.feed.beginDrag(y, dy > 0 ? -1 : 1, dy);
      }
      if (!leftFeedEngaged) return;
    }
    props.feed?.updateDrag(y);
  };

  const onLeftUp = (mode: "mouse" | "touch", ev?: PointerCoordsEvent) => {
    if (leftPointerMode !== mode) return;
    const wasEngaged = leftFeedEngaged;
    const y = readEventY(ev);
    leftPointerMode = "none";
    leftFeedEngaged = false;
    if (wasEngaged) {
      if (y !== null) props.feed?.updateDrag(y);
      props.feed?.endDrag();
      return;
    }
    props.onGoHome();
  };

  const isLightSurface = () => {
    const barStyle = shellPrefs().menuBarStyle;
    if (barStyle === "light") return true;
    if (barStyle === "dark") return false;
    return hasActiveApp() && shellTokens()["--is-light"];
  };
  const isFluent = () => shellTokens()["--ui-style"] === "fluent";
  const fg = () => (isLightSurface() ? "#0f172a" : "#f8fafc");
  const mutedFg = () => (isLightSurface() ? "#475569" : "#94a3b8");
  const bg = () => {
    const barStyle = shellPrefs().menuBarStyle;
    if (hasActiveApp()) {
      if (isFluent()) return isLightSurface() ? "#F3F3F3" : "#202020";
      if (barStyle === "light") return "#F2F3F7";
      if (barStyle === "dark") return "#16171B";
      return shellTokens()["--bg-window"];
    }
    return "rgba(0,0,0,0.01)";
  };
  const glyphs = () => (isLightSurface() ? GLYPHS_DARK : GLYPHS);

  return (
    <Window
      id="mobile-statusbar"
      kind="panel"
      frame="none"
      defaultPosition={{ x: 0, y: 0 }}
      defaultSize={{ width: props.width(), height: STATUS_BAR_H }}
      transparent
      focusable={false}
      movable={false}
      resizable={false}
      taskbar={false}
      closable={false}
    >
      <View
        style={{
          width: "100%",
          height: STATUS_BAR_H,
          backgroundColor: bg(),
          flexDirection: "row",
          alignItems: "center",
          justifyContent: "space-between",
          paddingHorizontal: 20,
        }}
        onWheel={(ev?: PointerCoordsEvent) => {
          if (!props.feed || !hasActiveApp()) return;
          const dy =
            typeof ev?.delta?.y === "number"
              ? ev.delta.y
              : typeof ev?.deltaY === "number"
                ? ev.deltaY
                : 0;
          if (Math.abs(dy) < 4) return;
          const now = Date.now();
          if (now - lastWheelStepMs < 240) return;
          lastWheelStepMs = now;
          props.feed.step(dy > 0 ? 1 : -1);
        }}
      >
        {/* Left/center area: tap -> Home; pull vertically -> 1:1 App Feed switch */}
        <View
          accessible={true}
          role="button"
          accessibilityLabel={activeAppTitle() ? `Return home or pull to switch from ${activeAppTitle()}` : "Home screen clock"}
          style={{ flex: 1, flexDirection: "row", alignItems: "center", gap: 8, height: STATUS_BAR_H }}
          onPressDown={(ev?: PointerCoordsEvent) => onLeftDown("mouse", ev)}
          onMouseMove={(ev?: PointerCoordsEvent) => onLeftMove("mouse", ev)}
          onPressUp={(ev?: PointerCoordsEvent) => onLeftUp("mouse", ev)}
          onTouch={(ev?: PointerCoordsEvent) => {
            const phase = ev?.phase;
            if (phase === "began" || phase === "down") {
              onLeftDown("touch", ev);
            } else if (phase === "moved" || phase === "move") {
              onLeftMove("touch", ev);
            } else if (phase === "ended" || phase === "up") {
              onLeftUp("touch", ev);
            } else if (phase === "cancel" || phase === "cancelled") {
              resetLeftDrag(true);
            }
          }}
        >
          <Text
            style={{
              fontSize: 13,
              fontWeight: "700",
              color: fg(),
            }}
          >
            {clock()}
          </Text>
          <Text
            numberOfLines={1}
            style={{
              fontSize: 12,
              fontWeight: "500",
              color: mutedFg(),
            }}
          >
            {activeAppTitle()}
          </Text>
        </View>

        {/* iOS / iPadOS top-right Control Center trigger: tap or pull down */}
        <View
          accessible={true}
          role="button"
          accessibilityLabel="Open Control Center"
          style={{
            flexDirection: "row",
            alignItems: "center",
            gap: 10,
            height: STATUS_BAR_H,
            paddingLeft: 24,
          }}
          onTouch={(ev?: { phase?: string }) => {
            if (ev?.phase === "cancel") pullActive = false;
          }}
          onPressDown={() => {
            pullActive = true;
          }}
          onMouseLeave={() => {
            if (pullActive) {
              pullActive = false;
              props.onOpenShade();
            }
          }}
          onPressUp={() => {
            if (pullActive) {
              pullActive = false;
              props.onOpenShade();
            }
          }}
        >
          <Text style={{ fontSize: 12, fontWeight: "600", color: fg() }}>{`${fps()} fps`}</Text>
          <Image src={glyphs().wifi} style={{ width: 15, height: 15 }} />
          <Image src={glyphs().battery} style={{ width: 18, height: 14 }} />
          <Image src={glyphs().controls} style={{ width: 15, height: 15 }} />
        </View>
      </View>
    </Window>
  );
}
