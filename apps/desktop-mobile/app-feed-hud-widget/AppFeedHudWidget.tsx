// Transient Vertical App Feed HUD (`os.widget.AppFeedHud`).
//
// Zero-occlusion floating status pill rendered near the top safe area ONLY
// while a vertical app switch is actively in progress (drag or slide settle),
// and completely unmapped (`open={false}`) at rest so apps keep 100% of the
// screen with zero visual intrusion or layout impact.

import { Text, View } from "nsh";
import { Window } from "nsh/desktop";
import { AppIconTile } from "../../shared/AppIcon";
import {
  displayWindowTitle,
  findAppForWindow,
  shellApps,
  shellTokens,
} from "../../shared/shell";
import type { AppFeedController } from "../mobile-app-feed-service/MobileAppFeedService";
import { STATUS_BAR_H } from "../status-bar-widget/StatusBarWidget";

export function computeAppFeedHudBounds(screenW: number) {
  const width = Math.round(Math.min(268, Math.max(188, screenW - 48)));
  const height = 46;
  const x = Math.max(12, Math.round((screenW - width) / 2));
  const y = STATUS_BAR_H + 10;
  return { x, y, width, height };
}

export interface AppFeedHudProps {
  width: () => number;
  feed: AppFeedController;
}

export function AppFeedHud(props: AppFeedHudProps) {
  const isLight = () => shellTokens()["--is-light"];
  const accent = () => shellTokens()["--color-accent"];
  const bounds = () => computeAppFeedHudBounds(props.width());
  const open = () => props.feed.hudVisible() && props.feed.hudSnapshot().total > 0;

  const snap = () => props.feed.hudSnapshot();
  const displayWin = () => snap().target ?? snap().active;
  const displayApp = () => {
    const w = displayWin();
    return w ? findAppForWindow(w, shellApps()) : undefined;
  };
  const title = () => {
    const w = displayWin();
    return w ? displayWindowTitle(w, displayApp()) : "";
  };
  const subtitle = () => {
    const s = snap();
    const pos = `${Math.min(s.total, s.index + 1)} / ${s.total}`;
    if (s.direction === 1) return `↑ Next · ${pos}`;
    if (s.direction === -1) return `↓ Prev · ${pos}`;
    return pos;
  };

  const dots = () => {
    const s = snap();
    const maxDots = 5;
    const count = Math.min(maxDots, Math.max(0, s.total));
    const mapped =
      s.total <= maxDots
        ? s.index
        : Math.min(maxDots - 1, Math.floor((Math.max(0, s.index) * maxDots) / Math.max(1, s.total)));
    return Array.from({ length: count }, (_, i) => ({ key: i, active: i === mapped }));
  };

  return (
    <Window
      id="mobile-feed-hud"
      open={open()}
      kind="overlay"
      frame="none"
      defaultPosition={{ x: bounds().x, y: bounds().y }}
      defaultSize={{ width: bounds().width, height: bounds().height }}
      transparent
      focusable={false}
      movable={false}
      resizable={false}
      taskbar={false}
      closable={false}
      shadow={false}
    >
      <If when={open()}>
        <View
          style={{
            width: "100%",
            height: "100%",
            borderRadius: 23,
            backgroundColor: isLight() ? "rgba(248,250,252,0.92)" : "rgba(18,22,32,0.88)",
            borderWidth: 1,
            borderColor: isLight() ? "rgba(15,23,42,0.14)" : "rgba(255,255,255,0.18)",
            flexDirection: "row",
            alignItems: "center",
            paddingHorizontal: 12,
            gap: 10,
          }}
        >
          <AppIconTile
            icon={displayApp()?.icon ?? displayWin()?.app ?? "ewok"}
            name={title() || "App"}
            iconFile={displayApp()?.iconFile}
            accent={displayApp()?.accent}
            size={28}
            borderRadius={8}
          />

          <View style={{ flex: 1, minWidth: 0, justifyContent: "center" }}>
            <Text
              style={{
                fontSize: 13,
                fontWeight: "600",
                color: isLight() ? "#0f172a" : "#f8fafc",
                numberOfLines: 1,
                textOverflow: "ellipsis",
              }}
            >
              {title()}
            </Text>
            <Text
              style={{
                fontSize: 11,
                fontWeight: "500",
                color: isLight() ? "#475569" : "#94a3b8",
                numberOfLines: 1,
                textOverflow: "ellipsis",
              }}
            >
              {subtitle()}
            </Text>
          </View>

          <View
            style={{
              flexDirection: "column",
              alignItems: "center",
              justifyContent: "center",
              gap: 3,
              paddingLeft: 4,
            }}
          >
            <Each of={dots()}>
              {(dot) => (
                <View
                  style={{
                    width: 4,
                    height: dot().active ? 10 : 4,
                    borderRadius: 2,
                    backgroundColor: dot().active
                      ? accent()
                      : isLight()
                        ? "rgba(15,23,42,0.24)"
                        : "rgba(255,255,255,0.30)",
                  }}
                />
              )}
            </Each>
          </View>
        </View>
      </If>
    </Window>
  );
}
