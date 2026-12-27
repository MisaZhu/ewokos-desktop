// The desktop: a window under every other (`level: "desktopIcon"`) that
// fills the display. The runtime paints the wallpaper under its content
// (`ewok.window.background`); the content layers the centered title,
// user-pinned desktop app shortcuts, and desktop-pinned live Widgets.

import { effect, Text, View } from "nsh";
import { Window } from "nsh/desktop";
import type { DockItem, ShellConfig } from "../desktop-shell-service/config";
import { AppIconTile } from "../../shared/AppIcon";
import { Widget } from "../../shared/embed";
import { isPhotoWallpaper } from "../../shared/wallpapers";
import { type Display, display, prefs } from "../desktop-shell-service/DesktopShellService";
import {
  resolveEffectiveWallpaper,
  resolveMenuBarTheme,
  shouldShowDesktopTitle,
  theme,
} from "../desktop-shell-service/theme";

export const DESKTOP_WINDOW = "desktop";

const t = theme.desktop;

const BACKDROPS: Record<string, { bg: string; glow: string; text: string; subtle: string }> = {
  "deep-space": { bg: "#090d16", glow: "#172544", text: "#F5F7FA", subtle: "#9AA6C0" },
  "aurora-night": { bg: "#071819", glow: "#134245", text: "#ECFDF5", subtle: "#86C5BA" },
  "silver-mist": { bg: "#E5EAF2", glow: "#CFD9EA", text: "#1D1D1F", subtle: "#515154" },
  "ocean-dusk": { bg: "#10162B", glow: "#2B2252", text: "#F4F3FF", subtle: "#B3AEDB" },
};

export function Desktop(props: {
  display: Display;
  config: ShellConfig;
  desktopItems?: () => DockItem[];
  desktopWidgets?: () => string[];
  onLaunch?: (item: DockItem) => void;
}) {
  const activeWp = () => resolveEffectiveWallpaper(prefs());
  const isPhoto = () => isPhotoWallpaper(activeWp());
  const bd = () => BACKDROPS[activeWp()] ?? BACKDROPS["deep-space"];
  const fg = () => (isPhoto() ? t.text : bd().text);
  const sub = () => (isPhoto() ? t.subtle : bd().subtle);
  const topOffset = () => (resolveMenuBarTheme(prefs()).visible ? 44 : 20);
  const items = () => props.desktopItems?.() ?? [];
  const widgets = () => props.desktopWidgets?.() ?? [];

  let lastW = props.display.width;
  let lastH = props.display.height;
  effect(() => {
    const d = display();
    if (!d || (d.width === lastW && d.height === lastH)) return;
    lastW = d.width;
    lastH = d.height;
    Window.get(DESKTOP_WINDOW)?.setBounds({
      origin: { x: 0, y: 0 },
      size: { width: d.width, height: d.height },
    });
  });

  return (
    <Window
      id={DESKTOP_WINDOW}
      level="desktopIcon"
      frame="none"
      defaultPosition={{ x: 0, y: 0 }}
      defaultSize={{ width: props.display.width, height: props.display.height }}
      focusable={false}
      movable={false}
      resizable={false}
      minimizable={false}
      maximizable={false}
      closable={false}
      taskbar={false}
      shadow={false}
    >
      <View
        style={{
          flex: 1,
          position: "relative",
          alignItems: "center",
          justifyContent: "center",
          gap: 12,
          backgroundColor: isPhoto() ? "transparent" : bd().bg,
        }}
      >
        <If when={shouldShowDesktopTitle(prefs())}>
          <Text style={{ fontSize: t.title, fontWeight: "bold", color: fg() }}>
            {prefs().desktopTitle || props.config.desktop.title}
          </Text>
          <If when={Boolean(prefs().desktopSubtitle)}>
            <Text style={{ fontSize: t.subtitle, color: sub() }}>{prefs().desktopSubtitle}</Text>
          </If>
        </If>

        {/* User-enabled Desktop app shortcuts (left vertical column grid) */}
        <If when={items().length > 0}>
          <View
            style={{
              position: "absolute",
              top: topOffset(),
              left: 20,
              bottom: 92,
              flexDirection: "column",
              flexWrap: "wrap",
              alignContent: "flex-start",
              gap: 14,
            }}
          >
            <Each of={items()}>
              {(item) => (
                <View
                  role="button"
                  accessibilityLabel={item().label}
                  onPress={() => props.onLaunch?.(item())}
                  hoverStyle={{ backgroundColor: "rgba(255,255,255,0.16)" }}
                  class="active:opacity-75"
                  style={{
                    width: 82,
                    paddingVertical: 8,
                    paddingHorizontal: 6,
                    borderRadius: 12,
                    alignItems: "center",
                    justifyContent: "flex-start",
                    gap: 6,
                  }}
                >
                  <AppIconTile
                    icon={item().icon}
                    name={item().label}
                    iconFile={item().iconFile}
                    accent={item().accent}
                    size={52}
                  />
                  <Text
                    numberOfLines={2}
                    style={{
                      fontSize: 12,
                      fontWeight: "600",
                      color: fg(),
                      textAlign: "center",
                    }}
                  >
                    {item().label}
                  </Text>
                </View>
              )}
            </Each>
          </View>
        </If>

        {/* User-enabled Desktop Widgets (top-right live embedded widget rail) */}
        <If when={widgets().length > 0}>
          <View
            style={{
              position: "absolute",
              top: topOffset(),
              right: 24,
              bottom: 92,
              flexDirection: "column",
              alignItems: "flex-end",
              gap: 16,
            }}
          >
            <Each of={widgets()}>
              {(wid) => (
                <View
                  style={{
                    borderRadius: 24,
                    overflow: "hidden",
                  }}
                >
                  <Widget id={wid()} region={`desktop-widget:${wid()}`} />
                </View>
              )}
            </Each>
          </View>
        </If>
      </View>
    </Window>
  );
}
