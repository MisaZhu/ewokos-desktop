// Windows 11 Fluent Start Menu popup for full-taskbar themes (`taskbarStart: true`).
//
// Floats centered directly above the 48pt Taskbar with Mica surface, live
// app search filter, 6-column Pinned apps grid, Recommended quick entries,
// and a bottom User + Settings/About footer bar.

import { cleanup, effect, Image, Scroll, signal, Text, View } from "nsh";
import { Input } from "nsh/base";
import { Window } from "nsh/desktop";
import type { DockItem } from "../desktop-shell-service/config";
import { appIcon, EWOK_LOGO } from "../desktop-shell-service/icons";
import { AppIconTile } from "../../shared/AppIcon";
import {
  type AppEntry,
  desktopApps,
  display,
  launch,
  type Rect,
  refreshApps,
  setWindowBackdrop,
  tokens,
  windows,
  wm,
} from "../desktop-shell-service/DesktopShellService";

export interface StartMenuProps {
  open: () => boolean;
  area: () => Rect;
  anchorX?: () => number | null;
  dock: DockItem[];
  onLaunch: (item: DockItem) => void;
  onAbout: () => void;
  onClose: (byDismiss?: boolean) => void;
}

const START_WIN_ID = "start-menu";
const TASKBAR_H = 48;

const svgUri = (inner: string, color: string) =>
  `data:image/svg+xml,${encodeURIComponent(
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="${color}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">${inner}</svg>`,
  )}`;

const iconSearch = (c: string) =>
  svgUri(`<circle cx="11" cy="11" r="7"/><path d="m20 20-3.6-3.6"/>`, c);

const iconPower = (c: string) =>
  svgUri(`<path d="M12 3v9"/><path d="M6.8 6.8a7.5 7.5 0 1 0 10.4 0"/>`, c);

const iconGear = (c: string) =>
  svgUri(
    `<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.6 1.6 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.6 1.6 0 0 0-1.8-.3 1.6 1.6 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.6 1.6 0 0 0-1-1.5 1.6 1.6 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.6 1.6 0 0 0 .3-1.8 1.6 1.6 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.6 1.6 0 0 0 1.5-1 1.6 1.6 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.6 1.6 0 0 0 1.8.3h.1a1.6 1.6 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.6 1.6 0 0 0 1 1.5 1.6 1.6 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.6 1.6 0 0 0-.3 1.8v.1a1.6 1.6 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.6 1.6 0 0 0-1.5 1z"/>`,
    c,
  );

const iconUser = (c: string) =>
  svgUri(`<circle cx="12" cy="8.5" r="3.5"/><path d="M5 19.5a7 7 0 0 1 14 0"/>`, c);

export function computeStartMenuBounds(area: Rect, anchorX?: number | null) {
  const width = Math.min(548, Math.max(300, area.width - 20));
  const height = Math.min(540, Math.max(340, area.height - TASKBAR_H - 20));
  const rawX =
    typeof anchorX === "number" && Number.isFinite(anchorX)
      ? area.x + Math.round(anchorX)
      : area.x + Math.round((area.width - width) / 2);
  const minX = area.x + 8;
  const maxX = Math.max(minX, area.x + area.width - width - 8);
  const x = Math.max(minX, Math.min(maxX, rawX));
  const y = Math.max(area.y + 8, area.y + area.height - TASKBAR_H - height - 10);
  return { x, y, width, height };
}

interface StartTile {
  key: string;
  label: string;
  dockItem?: DockItem;
  appEntry?: AppEntry;
}

export function StartMenu(props: StartMenuProps) {
  const query = signal("");
  const showAllApps = signal(false);

  const bounds = () => {
    const a = display()?.safe ?? props.area();
    return computeStartMenuBounds(a, props.anchorX?.());
  };

  let lastKey = "";
  let syncTimer: ReturnType<typeof setTimeout> | null = null;
  const syncWindow = () => {
    if (!props.open()) return;
    const b = bounds();
    const k = `${b.x},${b.y},${b.width},${b.height}`;
    if (k !== lastKey) {
      lastKey = k;
      Window.get(START_WIN_ID)?.setBounds({
        origin: { x: b.x, y: b.y },
        size: { width: b.width, height: b.height },
      });
    }
    void setWindowBackdrop(START_WIN_ID, {
      style: tokens()["--is-pixel"] ? "none" : "acrylic",
      radius: 22,
      tint: tokens()["--is-light"] ? 0x42eef2f8 : 0x521c1c1c,
      cornerRadius: 10,
    });
  };

  effect(() => {
    if (!props.open()) {
      lastKey = "";
      query.set("");
      showAllApps.set(false);
      if (syncTimer) {
        clearTimeout(syncTimer);
        syncTimer = null;
      }
      return;
    }
    if (desktopApps().length === 0) {
      void refreshApps();
    }
    syncWindow();
    if (syncTimer) clearTimeout(syncTimer);
    syncTimer = setTimeout(() => {
      syncTimer = null;
      lastKey = "";
      syncWindow();
    }, 24);
  });
  cleanup(() => {
    if (syncTimer) clearTimeout(syncTimer);
  });

  const isLight = () => tokens()["--is-light"];
  const isPixel = () => tokens()["--is-pixel"];
  const isGlass = () => tokens()["--is-glass"];
  const accent = () => tokens()["--color-accent"];
  const fg = () => (isPixel() ? "#4DFF78" : isLight() ? "#1A1A1A" : "#FFFFFF");
  const muted = () => (isPixel() ? "#1FD44E" : isLight() ? "#5F5F5F" : "#A6A6A6");
  const bg = () =>
    isPixel()
      ? "#031007F5"
      : isGlass()
        ? isLight()
          ? "#F3F6FCA6"
          : "#161B28A8"
        : isLight()
          ? "#F3F3F3F5"
          : "#202020F5";
  const footerBg = () =>
    isPixel()
      ? "#020A04F5"
      : isGlass()
        ? isLight()
          ? "#E6ECF7A8"
          : "#0F1420B8"
        : isLight()
          ? "#E8E8E8F5"
          : "#191919F5";
  const border = () =>
    isPixel() ? "#00FF4155" : isLight() ? "#00000018" : "#FFFFFF1C";
  const fieldBg = () =>
    isPixel() ? "#051B0B" : isLight() ? "#FFFFFF" : "#2B2B2B";
  const tileHover = () =>
    isPixel() ? "#00FF411E" : isLight() ? "#0000000C" : "#FFFFFF10";
  const pillBg = () =>
    isPixel() ? "#00FF4114" : isLight() ? "#00000008" : "#FFFFFF0D";

  const allTiles = (): StartTile[] => {
    const out: StartTile[] = [];
    const seen = new Set<string>();
    for (const item of props.dock) {
      if (item.section === "end") continue;
      seen.add(item.label.toLowerCase());
      seen.add(item.id.toLowerCase());
      out.push({ key: `dock:${item.id}`, label: item.label, dockItem: item });
    }
    for (const entry of desktopApps()) {
      const k1 = entry.name.toLowerCase();
      const k2 = entry.shortId.toLowerCase();
      if (seen.has(k1) || seen.has(k2)) continue;
      seen.add(k1);
      seen.add(k2);
      out.push({ key: `app:${entry.id}`, label: entry.name, appEntry: entry });
    }
    return out;
  };

  const filteredTiles = (): StartTile[] => {
    const q = query().trim().toLowerCase();
    const list = allTiles();
    if (q) return list.filter((t) => t.label.toLowerCase().includes(q));
    return showAllApps() ? list : list.slice(0, 18);
  };

  const openTile = (tile: StartTile) => {
    props.onClose(false);
    if (tile.dockItem) {
      props.onLaunch(tile.dockItem);
      return;
    }
    if (tile.appEntry) {
      const entry = tile.appEntry;
      if (entry.launchMode !== "multiInstance" && entry.launchMode !== "multiWindow") {
        const shortLow = entry.shortId.toLowerCase();
        const idLow = entry.id.toLowerCase();
        const existing = windows().find(
          (w) => w.app.toLowerCase() === shortLow || w.app.toLowerCase() === idLow,
        );
        if (existing) {
          if (existing.state === "minimized") {
            void wm.restore(existing.id).then(() => wm.activate(existing.id));
          } else {
            void wm.activate(existing.id);
          }
          return;
        }
      }
      if (entry.path) {
        void launch(entry.path, []).catch((error: Error) => {
          console.warn(`start-menu: launching ${entry.path}: ${error.message}`);
        });
      }
    }
  };

  const openSettings = () => {
    props.onClose(false);
    const s = props.dock.find(
      (i) => i.id === "settings" || i.app.includes("settings") || i.args.some((a) => a.includes("settings")),
    );
    if (s) props.onLaunch(s);
    else void launch("/bin/nsh", ["/apps/settings"]);
  };

  const recommended = (): Array<{ title: string; sub: string; iconKey?: string; action: () => void }> => [
    {
      title: "Personalization & Themes",
      sub: isPixel()
        ? "Windows 11 · AR HUD"
        : isGlass()
          ? isLight()
            ? "Windows 11 · Glass Light"
            : "Windows 11 · Glass Dark"
          : isLight()
            ? "Windows 11 · Light"
            : "Windows 11 · Dark",
      iconKey: "settings",
      action: openSettings,
    },
    {
      title: "File Explorer",
      sub: "Quick access · /",
      iconKey: "finder",
      action: () => {
        props.onClose(false);
        const f = props.dock.find((i) => i.id === "finder" || i.icon === "finder");
        if (f) props.onLaunch(f);
        else void launch("/bin/nsh", ["/apps/finder"]);
      },
    },
    {
      title: "Terminal Shell",
      sub: "EwokOS NSH · aarch64",
      iconKey: "terminal",
      action: () => {
        props.onClose(false);
        const t = props.dock.find((i) => i.id === "terminal" || i.icon === "terminal");
        if (t) props.onLaunch(t);
        else void launch("/bin/nsh", ["/apps/terminal"]);
      },
    },
    {
      title: "About EwokOS",
      sub: "System information",
      action: () => {
        props.onClose(false);
        props.onAbout();
      },
    },
  ];

  const isNarrow = () => bounds().width < 460;
  const padX = () => (isNarrow() ? 16 : 26);
  const recWidth = () => (isNarrow() ? bounds().width - padX() * 2 : Math.floor((bounds().width - padX() * 2 - 8) / 2));
  const b0 = bounds();

  return (
    <Window
      id={START_WIN_ID}
      open={props.open()}
      kind="popup"
      frame="none"
      defaultPosition={{ x: b0.x, y: b0.y }}
      defaultSize={{ width: b0.width, height: b0.height }}
      transparent
      focusable
      movable={false}
      resizable={false}
      taskbar={false}
      closable={false}
      onOpenChange={({ open }: { open: boolean }) => {
        if (!open) props.onClose(true);
      }}
    >
      <If when={props.open()}>
        <View
          style={{
            width: bounds().width,
            height: bounds().height,
            backgroundColor: bg(),
            borderRadius: 10,
            borderWidth: 1,
            borderColor: border(),
            flexDirection: "column",
            overflow: "hidden",
          }}
        >
          {/* Top Search Pill + Pinned + Recommended */}
          <View style={{ flex: 1, paddingHorizontal: padX(), paddingTop: isNarrow() ? 14 : 20, paddingBottom: 12, gap: isNarrow() ? 12 : 15 }}>
            {/* Search Input Pill */}
            <View
              style={{
                height: 36,
                borderRadius: 18,
                backgroundColor: fieldBg(),
                borderWidth: 1,
                borderColor: border(),
                borderBottomWidth: 2,
                borderBottomColor: accent(),
                paddingHorizontal: 14,
                flexDirection: "row",
                alignItems: "center",
                gap: 10,
              }}
            >
              <Image src={iconSearch(muted())} style={{ width: 14, height: 14 }} />
              <Input
                value={query()}
                onChange={query.set}
                onSubmit={() => {
                  const first = filteredTiles()[0];
                  if (first) openTile(first);
                }}
                placeholder="Search for apps, settings, and documents"
                style={{
                  flex: 1,
                  height: 28,
                  backgroundColor: "transparent",
                  borderWidth: 0,
                  color: fg(),
                  fontSize: 13,
                }}
              />
            </View>

            {/* Pinned Apps Section */}
            <View style={{ flexDirection: "column", gap: 10 }}>
              <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", paddingHorizontal: 4 }}>
                <Text style={{ fontSize: 13, fontWeight: "600", color: fg() }}>
                  {showAllApps() ? "All apps" : "Pinned"}
                </Text>
                <View
                  role="button"
                  accessibilityLabel={showAllApps() ? "Back to pinned apps" : "Show all apps"}
                  onPress={() => showAllApps.set(!showAllApps())}
                  hoverStyle={{ backgroundColor: tileHover() }}
                  style={{
                    height: 24,
                    paddingHorizontal: 10,
                    borderRadius: 4,
                    backgroundColor: pillBg(),
                    borderWidth: 1,
                    borderColor: border(),
                    alignItems: "center",
                    justifyContent: "center",
                  }}
                >
                  <Text style={{ fontSize: 11, color: fg() }}>
                    {showAllApps() ? "‹  Back" : "All apps  ›"}
                  </Text>
                </View>
              </View>

              <Scroll scrollbar={false} style={{ height: 228 }}>
                <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 4 }}>
                  {() =>
                    filteredTiles().map((tile) => {
                      const src = tile.dockItem ? appIcon(tile.dockItem.icon) : undefined;
                      return (
                        <View
                          key={tile.key}
                          role="button"
                          onPress={() => openTile(tile)}
                          hoverStyle={{ backgroundColor: tileHover() }}
                          style={{
                            width: 80,
                            height: 72,
                            borderRadius: 6,
                            alignItems: "center",
                            justifyContent: "center",
                            gap: 6,
                            paddingHorizontal: 4,
                          }}
                        >
                          {src ? (
                            <Image src={src} style={{ width: 32, height: 32, borderRadius: 7 }} />
                          ) : (
                            <AppIconTile
                              icon={tile.appEntry?.icon ?? tile.label}
                              name={tile.label}
                              iconFile={tile.appEntry?.iconFile}
                              accent={tile.appEntry?.accent}
                              size={32}
                              borderRadius={7}
                            />
                          )}
                          <Text
                            numberOfLines={1}
                            style={{ fontSize: 11, color: fg(), textAlign: "center" }}
                          >
                            {tile.label}
                          </Text>
                        </View>
                      );
                    })
                  }
                </View>
              </Scroll>
            </View>

            {/* Recommended Section */}
            <View style={{ flexDirection: "column", gap: 8 }}>
              <Text style={{ fontSize: 13, fontWeight: "600", color: fg(), paddingHorizontal: 4 }}>
                Recommended
              </Text>
              <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6 }}>
                {recommended().slice(0, isNarrow() ? 2 : 4).map((r) => (
                  <View
                    key={r.title}
                    role="button"
                    onPress={r.action}
                    hoverStyle={{ backgroundColor: tileHover() }}
                    style={{
                      width: recWidth(),
                      height: 46,
                      borderRadius: 6,
                      paddingHorizontal: 10,
                      flexDirection: "row",
                      alignItems: "center",
                      gap: 10,
                    }}
                  >
                    {r.iconKey ? (
                      <Image src={appIcon(r.iconKey)} style={{ width: 26, height: 26, borderRadius: 6 }} />
                    ) : (
                      <View
                        style={{
                          width: 26,
                          height: 26,
                          borderRadius: 6,
                          backgroundColor: accent(),
                          alignItems: "center",
                          justifyContent: "center",
                        }}
                      >
                        <Image
                          src={EWOK_LOGO}
                          style={{ width: 18, height: 18, tintColor: "#000000" }}
                        />
                      </View>
                    )}
                    <View style={{ flex: 1, minWidth: 0 }}>
                      <Text numberOfLines={1} style={{ fontSize: 12, fontWeight: "600", color: fg() }}>
                        {r.title}
                      </Text>
                      <Text numberOfLines={1} style={{ fontSize: 11, color: muted() }}>
                        {r.sub}
                      </Text>
                    </View>
                  </View>
                ))}
              </View>
            </View>
          </View>

          {/* Bottom User + Power Footer Bar */}
          <View
            style={{
              height: 54,
              backgroundColor: footerBg(),
              borderTopWidth: 1,
              borderColor: border(),
              paddingHorizontal: 28,
              flexDirection: "row",
              alignItems: "center",
              justifyContent: "space-between",
            }}
          >
            <View
              role="button"
              onPress={() => {
                props.onClose(false);
                props.onAbout();
              }}
              hoverStyle={{ backgroundColor: tileHover() }}
              style={{
                height: 36,
                paddingHorizontal: 10,
                borderRadius: 4,
                flexDirection: "row",
                alignItems: "center",
                gap: 10,
              }}
            >
              <View
                style={{
                  width: 26,
                  height: 26,
                  borderRadius: 13,
                  backgroundColor: accent(),
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Image src={iconUser("#000000")} style={{ width: 15, height: 15 }} />
              </View>
              <Text style={{ fontSize: 12, fontWeight: "500", color: fg() }}>EwokOS User</Text>
            </View>

            <View style={{ flexDirection: "row", alignItems: "center", gap: 4 }}>
              <View
                role="button"
                accessibilityLabel="Settings"
                onPress={openSettings}
                hoverStyle={{ backgroundColor: tileHover() }}
                style={{
                  width: 36,
                  height: 36,
                  borderRadius: 4,
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Image src={iconGear(fg())} style={{ width: 16, height: 16 }} />
              </View>
              <View
                role="button"
                accessibilityLabel="About EwokOS"
                onPress={() => {
                  props.onClose(false);
                  props.onAbout();
                }}
                hoverStyle={{ backgroundColor: tileHover() }}
                style={{
                  width: 36,
                  height: 36,
                  borderRadius: 4,
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Image src={iconPower(fg())} style={{ width: 16, height: 16 }} />
              </View>
            </View>
          </View>
        </View>
      </If>
    </Window>
  );
}
