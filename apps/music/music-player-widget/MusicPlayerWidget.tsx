// os.widget.MusicPlayer — Embeddable Apple Music–inspired audio player widget.

import { cleanup, effect, Image, Scroll, signal, Text, View } from "nsh";
import { Button, Slider } from "nsh/base";
import { useEntityControl } from "../../shared/control";
import { type EmbeddedComponentProps } from "../../shared/embed";
import { createResponsive } from "../../shared/responsive";
import { setBackgroundKeepAlive, setupAppState } from "../../shared/state";
import { createThemeStore, resolveTokens, type ThemeTokens } from "../../shared/theme";
import {
  createMusicService,
  formatAudioTime as formatTime,
  VIZ_MODES as MODES,
} from "../music-service/MusicService";

const svgUri = (body: string) =>
  `data:image/svg+xml,${encodeURIComponent(
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none">${body}</svg>`,
  )}`;

const ICONS = {
  sidebar: svgUri(
    `<rect x="3" y="4.5" width="18" height="15" rx="2.5" stroke="#c8c8d0" stroke-width="1.7"/>` +
      `<line x1="9" y1="4.5" x2="9" y2="19.5" stroke="#c8c8d0" stroke-width="1.6"/>` +
      `<line x1="5.2" y1="8.8" x2="7.2" y2="8.8" stroke="#c8c8d0" stroke-width="1.5" stroke-linecap="round"/>` +
      `<line x1="5.2" y1="12" x2="7.2" y2="12" stroke="#c8c8d0" stroke-width="1.5" stroke-linecap="round"/>`,
  ),
  play: svgUri(
    `<path d="M8.4 5.6C8.4 4.88 9.18 4.42 9.8 4.8L19.2 10.6C19.8 10.97 19.8 11.83 19.2 12.2L9.8 18C9.18 18.38 8.4 17.92 8.4 17.2V5.6Z" fill="#121215"/>`,
  ),
  pause: svgUri(
    `<rect x="6.5" y="4.8" width="3.9" height="14.4" rx="1.4" fill="#121215"/>` +
      `<rect x="13.6" y="4.8" width="3.9" height="14.4" rx="1.4" fill="#121215"/>`,
  ),
  prev: svgUri(
    `<rect x="4.6" y="5.8" width="2.3" height="12.4" rx="1" fill="#f5f5f7"/>` +
      `<path d="M18.8 6.3C18.8 5.65 18.1 5.25 17.55 5.6L8.4 11.3C7.88 11.62 7.88 12.38 8.4 12.7L17.55 18.4C18.1 18.75 18.8 18.35 18.8 17.7V6.3Z" fill="#f5f5f7"/>`,
  ),
  next: svgUri(
    `<rect x="17.1" y="5.8" width="2.3" height="12.4" rx="1" fill="#f5f5f7"/>` +
      `<path d="M5.2 6.3C5.2 5.65 5.9 5.25 6.45 5.6L15.6 11.3C16.12 11.62 16.12 12.38 15.6 12.7L6.45 18.4C5.9 18.75 5.2 18.35 5.2 17.7V6.3Z" fill="#f5f5f7"/>`,
  ),
  volHigh: svgUri(
    `<path d="M4.5 9.6H8.2L12.8 5.8C13.3 5.4 14 5.75 14 6.4V17.6C14 18.25 13.3 18.6 12.8 18.2L8.2 14.4H4.5C3.95 14.4 3.5 13.95 3.5 13.4V10.6C3.5 10.05 3.95 9.6 4.5 9.6Z" fill="#c8c8d0"/>` +
      `<path d="M16.8 9.2C17.85 10.25 17.85 13.75 16.8 14.8" stroke="#c8c8d0" stroke-width="1.8" stroke-linecap="round"/>` +
      `<path d="M19.3 6.8C21.3 9.2 21.3 14.8 19.3 17.2" stroke="#c8c8d0" stroke-width="1.8" stroke-linecap="round"/>`,
  ),
  volLow: svgUri(
    `<path d="M4.5 9.6H8.2L12.8 5.8C13.3 5.4 14 5.75 14 6.4V17.6C14 18.25 13.3 18.6 12.8 18.2L8.2 14.4H4.5C3.95 14.4 3.5 13.95 3.5 13.4V10.6C3.5 10.05 3.95 9.6 4.5 9.6Z" fill="#c8c8d0"/>` +
      `<path d="M16.8 9.2C17.85 10.25 17.85 13.75 16.8 14.8" stroke="#c8c8d0" stroke-width="1.8" stroke-linecap="round"/>`,
  ),
  volMute: svgUri(
    `<path d="M4.5 9.6H8.2L12.8 5.8C13.3 5.4 14 5.75 14 6.4V17.6C14 18.25 13.3 18.6 12.8 18.2L8.2 14.4H4.5C3.95 14.4 3.5 13.95 3.5 13.4V10.6C3.5 10.05 3.95 9.6 4.5 9.6Z" fill="#8e8e98"/>` +
      `<line x1="16.5" y1="9.2" x2="21" y2="14.8" stroke="#ff5f57" stroke-width="1.9" stroke-linecap="round"/>` +
      `<line x1="21" y1="9.2" x2="16.5" y2="14.8" stroke="#ff5f57" stroke-width="1.9" stroke-linecap="round"/>`,
  ),
  waves: svgUri(
    `<rect x="4" y="10" width="2.6" height="4" rx="1.3" fill="#ffffff"/>` +
      `<rect x="8.4" y="6.5" width="2.6" height="11" rx="1.3" fill="#ffffff"/>` +
      `<rect x="12.8" y="4" width="2.6" height="16" rx="1.3" fill="#ffffff"/>` +
      `<rect x="17.2" y="8" width="2.6" height="8" rx="1.3" fill="#ffffff"/>`,
  ),
} as const;

interface MusicUi {
  isLight: boolean;
  bg: string;
  sidebar: string;
  bar: string;
  stage: string;
  surface: string;
  control: string;
  controlHover: string;
  controlActive: string;
  hoverSubtle: string;
  activeSubtle: string;
  hairline: string;
  text: string;
  secondary: string;
  muted: string;
  accent: string;
  onAccent: string;
  onAccentSub: string;
  onAccentBadgeBg: string;
  sliderTrack: string;
  sliderVol: string;
  playBg: string;
  playBgHover: string;
  playBgActive: string;
  playIcon: string;
  icon: string;
  badgeBg: string;
}

function musicUiFromTokens(t: ThemeTokens): MusicUi {
  const light = t["--is-light"];
  const mono = t["--is-pixel"];
  return {
    isLight: light,
    bg: t["--bg-window"],
    sidebar: t["--bg-sidebar"],
    bar: t["--bg-titlebar"],
    stage: t["--bg-stage"],
    surface: t["--bg-surface"],
    control: t["--bg-control"],
    controlHover: t["--bg-control-hover"],
    controlActive: mono ? "#00FF4130" : light ? "#00000024" : "#ffffff2e",
    hoverSubtle: t["--bg-hover"],
    activeSubtle: mono ? "#00FF4124" : light ? "#00000018" : "#ffffff24",
    hairline: t["--border-hairline"],
    text: t["--text-primary"],
    secondary: t["--text-secondary"],
    muted: t["--text-muted"],
    accent: t["--color-accent"],
    onAccent: t["--text-on-accent"],
    onAccentSub: mono ? "#020A04CC" : "#ffffffcc",
    onAccentBadgeBg: mono ? "#020A0426" : "#ffffff26",
    sliderTrack: mono ? "#00FF4124" : light ? "#0000001c" : "#ffffff24",
    sliderVol: mono ? "#39FF6A" : light ? "#3a3a3c" : "#d1d1d6",
    playBg: mono ? "#00FF41" : light ? "#1d1d1f" : "#ffffff",
    playBgHover: mono ? "#39FF6A" : light ? "#333336" : "#ececf0",
    playBgActive: mono ? "#00CC36" : light ? "#48484c" : "#d1d1d8",
    playIcon: mono ? "#020A04" : light ? "#ffffff" : "#121215",
    icon: t["--color-icon"],
    badgeBg: mono ? "#00FF4118" : light ? "#0000000e" : "#ffffff12",
  };
}

const ui = signal<MusicUi>(musicUiFromTokens(resolveTokens({})));

const SIDEBAR_W = 216;
const TOP_H = 44;
const BOTTOM_H = 100;
const STAGE_PAD = 0;

export interface MusicPlayerParams {
  offsetX?: number;
  offsetY?: number;
  autoPlay?: boolean;
}

export function MusicPlayerWidget(props: EmbeddedComponentProps<MusicPlayerParams> = {}) {
  const svc = createMusicService();
  const {
    tracks,
    currentIdx,
    playing,
    visMode,
    volume,
    positionMs,
    durationMs,
    sampleRate,
    bitrateKbps,
    scrubVal,
  } = svc;
  const { selectTrack, togglePlay, stepTrack, setMode, seekToRatio, setVolume, toggleMute } = svc.actions;

  const offsetX = signal(typeof props?.params?.offsetX === "number" ? props.params.offsetX : 0);
  const offsetY = signal(typeof props?.params?.offsetY === "number" ? props.params.offsetY : 0);
  const showSidebar = signal(true);
  let sidebarUserToggled = false;

  const computeStageRect = () => {
    const w = vp.width();
    const h = vp.height();
    const compact = w < 740;
    const left = !compact && showSidebar() ? SIDEBAR_W : 0;
    const visible = !(compact && showSidebar());
    return {
      x: Math.round(offsetX() + left + STAGE_PAD),
      y: Math.round(offsetY() + TOP_H + STAGE_PAD),
      w: Math.max(120, Math.round(w - left - STAGE_PAD * 2)),
      h: Math.max(80, Math.round(h - TOP_H - BOTTOM_H - STAGE_PAD * 2)),
      visible,
    };
  };

  const vp = createResponsive({
    defaultWidth: 820,
    defaultHeight: 520,
    onChange: (w) => {
      if (!sidebarUserToggled) {
        showSidebar.set(w >= 740);
      }
      svc.syncRect(computeStageRect());
    },
  });

  const toggleSidebar = () => {
    sidebarUserToggled = true;
    showSidebar.set(!showSidebar());
    svc.syncRect(computeStageRect(), true);
  };

  const sliderProgress = () => {
    const live = scrubVal();
    if (live !== null) return live;
    const dur = durationMs();
    return dur > 0 ? Math.min(1000, Math.round((positionMs() * 1000) / dur)) : 0;
  };

  const shownPosMs = () => {
    const live = scrubVal();
    const dur = durationMs();
    return live !== null && dur > 0 ? Math.round((dur * live) / 1000) : positionMs();
  };

  const isStageHidden = () => vp.width() < 740 && showSidebar();
  const isCompactBar = () => vp.width() < 620;
  const isNarrowHeader = () => vp.width() < 520;

  createThemeStore({
    syncBackdrop: true,
    onChange: (tok) => ui.set(musicUiFromTokens(tok)),
  });

  let restoredPaused = props?.params?.autoPlay === false;
  if (restoredPaused) {
    playing.set(false);
  }
  setupAppState<{ currentIdx?: number; visMode?: number; volume?: number; playing?: boolean }>({
    capture: () => ({
      currentIdx: currentIdx(),
      visMode: visMode(),
      volume: volume(),
      playing: playing(),
    }),
    restore: (st) => {
      if (typeof st.currentIdx === "number" && st.currentIdx >= 0) {
        currentIdx.set(Math.floor(st.currentIdx));
      }
      if (typeof st.visMode === "number" && st.visMode >= 0) {
        visMode.set(Math.floor(st.visMode));
      }
      if (typeof st.volume === "number" && st.volume >= 0 && st.volume <= 100) {
        volume.set(Math.round(st.volume));
      }
      if (st.playing === false) {
        playing.set(false);
        restoredPaused = true;
      }
    },
  });

  const ctrl = useEntityControl({
    entityId: "os.widget.MusicPlayer",
    entityType: "widget",
    getState: () => {
      const list = tracks();
      const idx = currentIdx();
      const cur = list[idx];
      return {
        playing: playing(),
        currentIdx: idx,
        trackTitle: cur?.title ?? "",
        trackArtist: cur?.artist ?? "",
        visMode: visMode(),
        volume: volume(),
        positionMs: positionMs(),
        durationMs: durationMs(),
      };
    },
    controlParams: [
      { key: "togglePlay", description: "Play or pause audio" },
      { key: "play", description: "Resume audio playback if paused" },
      { key: "pause", description: "Pause audio playback if playing" },
      { key: "nextTrack", description: "Next track" },
      { key: "prevTrack", description: "Previous track" },
      { key: "setMode", description: "Select visualizer mode (0..2)" },
      { key: "setVolume", description: "Set volume (0..100)" },
      { key: "setOffset", description: "Update embedded subsurface window offset" },
    ],
    control: (action, payload) => {
      if (action === "togglePlay") {
        togglePlay();
        return { ok: true, changed: true };
      }
      if (action === "pause") {
        if (!playing()) return { ok: true, changed: false };
        togglePlay();
        return { ok: true, changed: true };
      }
      if (action === "play") {
        if (playing()) return { ok: true, changed: false };
        togglePlay();
        return { ok: true, changed: true };
      }
      if (action === "nextTrack") {
        stepTrack(1);
        return { ok: true, changed: true };
      }
      if (action === "prevTrack") {
        stepTrack(-1);
        return { ok: true, changed: true };
      }
      if (action === "setMode") {
        const m = typeof payload.mode === "number" ? payload.mode : typeof payload.value === "number" ? payload.value : -1;
        if (m >= 0 && m < MODES.length) {
          setMode(m);
          return { ok: true, changed: true };
        }
        return { ok: false, error: "invalid mode" };
      }
      if (action === "setVolume") {
        const v = typeof payload.volume === "number" ? payload.volume : typeof payload.value === "number" ? payload.value : -1;
        if (v >= 0 && v <= 100) {
          setVolume(v);
          return { ok: true, changed: true };
        }
        return { ok: false, error: "invalid volume" };
      }
      if (action === "setOffset") {
        if (typeof payload.x === "number") offsetX.set(payload.x);
        if (typeof payload.y === "number") offsetY.set(payload.y);
        svc.syncRect(computeStageRect(), true);
        return { ok: true, changed: true };
      }
      return { ok: false, error: `unknown action '${action}'` };
    },
  });

  effect(() => {
    playing();
    currentIdx();
    visMode();
    volume();
    tracks();
    ctrl.publishState();
  });

  effect(() => {
    setBackgroundKeepAlive(playing());
  });

  const bootTimer = setTimeout(() => {
    void (async () => {
      const firstPath = await svc.actions.loadLibrary();
      const list = tracks();
      const idx = Math.min(Math.max(0, currentIdx()), Math.max(0, list.length - 1));
      const initialPath = list[idx]?.path ?? firstPath;
      currentIdx.set(idx);
      await svc.attach(initialPath, computeStageRect);
      if (visMode() !== 0) svc.sendCmd(`mode ${visMode()}`);
      if (volume() !== 85) svc.sendCmd(`volume ${volume()}`);
      svc.syncRect(computeStageRect(), true);
      svc.startPolling({ startPaused: restoredPaused });
    })();
  }, 0);

  cleanup(() => {
    clearTimeout(bootTimer);
    svc.dispose();
  });

  return (
    <View
      onLayout={vp.onLayout}
      style={{
        flex: 1,
        width: "100%",
        height: "100%",
        backgroundColor: ui().bg,
        flexDirection: "row",
      }}
    >
      {/* Left Library Sidebar (full-width sheet on compact phone when open) */}
      {() => {
        if (!showSidebar()) return null;
        const compact = vp.width() < 740;
        return (
          <View
            style={{
              width: compact ? undefined : SIDEBAR_W,
              flex: compact ? 1 : undefined,
              height: "100%",
              backgroundColor: ui().sidebar,
              borderRightWidth: compact ? 0 : 1,
              borderColor: ui().hairline,
              flexDirection: "column",
              paddingTop: 14,
              paddingBottom: 12,
              paddingHorizontal: 10,
            }}
          >
            <View
              style={{
                flexDirection: "row",
                alignItems: "center",
                justifyContent: "space-between",
                paddingHorizontal: 10,
                marginBottom: 8,
              }}
            >
              <Text style={{ fontSize: 13, fontWeight: "600", color: ui().muted }}>
                LIBRARY
              </Text>
              <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
                <Text style={{ fontSize: 13, color: ui().muted }}>
                  {() => `${tracks().length} Tracks`}
                </Text>
                {compact ? (
                  <Button
                    onPress={toggleSidebar}
                    style={{
                      paddingHorizontal: 10,
                      height: 28,
                      borderRadius: 7,
                      backgroundColor: ui().control,
                      alignItems: "center",
                      justifyContent: "center",
                    }}
                  >
                    <Text style={{ fontSize: 12, fontWeight: "600", color: ui().text }}>Done</Text>
                  </Button>
                ) : null}
              </View>
            </View>

            <Scroll scrollbar={false} style={{ flex: 1 }}>
              <View style={{ flexDirection: "column", gap: 3 }}>
                {() =>
                  tracks().map((t, idx) => (
                    <Button
                      key={t.path}
                      onPress={() => {
                        selectTrack(idx);
                        if (compact) {
                          showSidebar.set(false);
                          svc.syncRect(computeStageRect(), true);
                        }
                      }}
                      hoverStyle={{
                        backgroundColor: idx === currentIdx() ? ui().accent : ui().hoverSubtle,
                      }}
                      activeStyle={{
                        backgroundColor: idx === currentIdx() ? ui().accent : ui().activeSubtle,
                        opacity: 0.86,
                      }}
                      style={{
                        paddingVertical: 8,
                        paddingHorizontal: 9,
                        borderRadius: 9,
                        backgroundColor: idx === currentIdx() ? ui().accent : "transparent",
                        flexDirection: "row",
                        alignItems: "center",
                        gap: 10,
                      }}
                    >
                      <View
                        style={{
                          width: 28,
                          height: 28,
                          borderRadius: 7,
                          backgroundColor: idx === currentIdx() ? ui().onAccentBadgeBg : ui().badgeBg,
                          alignItems: "center",
                          justifyContent: "center",
                        }}
                      >
                        {() =>
                          idx === currentIdx() && playing() ? (
                            <Image src={ICONS.waves} style={{ width: 15, height: 15, tintColor: ui().onAccent }} />
                          ) : (
                            <Text
                              style={{
                                fontSize: 13,
                                fontWeight: "600",
                                color: idx === currentIdx() ? ui().onAccent : ui().secondary,
                              }}
                            >
                              {`${idx + 1 < 10 ? "0" : ""}${idx + 1}`}
                            </Text>
                          )
                        }
                      </View>
                      <View style={{ flex: 1, flexDirection: "column", gap: 1 }}>
                        <Text
                          numberOfLines={1}
                          style={{
                            fontSize: 15,
                            fontWeight: idx === currentIdx() ? "600" : "500",
                            color: idx === currentIdx() ? ui().onAccent : ui().text,
                          }}
                        >
                          {t.title}
                        </Text>
                        <Text
                          numberOfLines={1}
                          style={{
                            fontSize: 13,
                            color: idx === currentIdx() ? ui().onAccentSub : ui().secondary,
                          }}
                        >
                          {t.artist}
                        </Text>
                      </View>
                    </Button>
                  ))
                }
              </View>
            </Scroll>

            {/* Subtle macOS Hardware Audio Output Footer */}
            <View
              style={{
                marginTop: 8,
                paddingTop: 10,
                paddingHorizontal: 10,
                borderTopWidth: 1,
                borderColor: ui().hairline,
                flexDirection: "row",
                alignItems: "center",
                justifyContent: "space-between",
              }}
            >
              <Text style={{ fontSize: 13, color: ui().muted }}>Output</Text>
              <Text style={{ fontSize: 13, fontWeight: "500", color: ui().secondary }}>
                {() => `${Math.round(sampleRate() / 1000)} kHz · MP3`}
              </Text>
            </View>
          </View>
        );
      }}

      {/* Right Main Stage — permanently mounted so Sliders never remount mid-drag */}
      <View
        style={{
          flex: 1,
          minWidth: 0,
          height: "100%",
          flexDirection: "column",
          display: isStageHidden() ? "none" : "flex",
        }}
      >
        {/* Unified Toolbar Header (44px) */}
        <View
          style={{
            height: TOP_H,
            paddingHorizontal: isNarrowHeader() ? 10 : 16,
            backgroundColor: ui().bar,
            borderBottomWidth: 1,
            borderColor: ui().hairline,
            flexDirection: "row",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 8,
          }}
        >
          <View style={{ flex: 1, minWidth: 0, flexDirection: "row", alignItems: "center", gap: isNarrowHeader() ? 8 : 12 }}>
            <Button
              onPress={toggleSidebar}
              hoverStyle={{ backgroundColor: ui().controlHover }}
              activeStyle={{ backgroundColor: ui().controlActive }}
              style={{
                width: 36,
                height: 32,
                borderRadius: 7,
                backgroundColor: showSidebar() ? ui().control : "transparent",
                alignItems: "center",
                justifyContent: "center",
              }}
            >
              <Image src={ICONS.sidebar} style={{ width: 16, height: 16, tintColor: ui().icon }} />
            </Button>

            <View style={{ flex: 1, minWidth: 0, flexDirection: "row", alignItems: "center", gap: 6 }}>
              <Text numberOfLines={1} style={{ fontSize: isNarrowHeader() ? 14 : 16, fontWeight: "600", color: ui().text }}>
                {() => tracks()[currentIdx()]?.title ?? "Music"}
              </Text>
              <Text style={{ fontSize: 14, color: ui().muted, display: isNarrowHeader() ? "none" : "flex" }}>·</Text>
              <Text
                numberOfLines={1}
                style={{ fontSize: 14, color: ui().secondary, display: isNarrowHeader() ? "none" : "flex" }}
              >
                {() => tracks()[currentIdx()]?.artist ?? "EwokOS Audio"}
              </Text>
            </View>
          </View>

          {/* Segmented Visualizer Mode Control */}
          <View
            style={{
              flexDirection: "row",
              alignItems: "center",
              backgroundColor: ui().surface,
              borderWidth: 1,
              borderColor: ui().hairline,
              borderRadius: 8,
              padding: 2,
              gap: 2,
            }}
          >
            {MODES.map((m) => (
              <Button
                key={m.id}
                onPress={() => setMode(m.id)}
                hoverStyle={{
                  backgroundColor: visMode() === m.id ? ui().controlHover : ui().hoverSubtle,
                }}
                activeStyle={{ backgroundColor: ui().controlActive }}
                style={{
                  height: 32,
                  paddingHorizontal: isNarrowHeader() ? 8 : 14,
                  borderRadius: 7,
                  backgroundColor: visMode() === m.id ? ui().control : "transparent",
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Text
                  style={{
                    fontSize: isNarrowHeader() ? 11 : 13,
                    fontWeight: visMode() === m.id ? "600" : "500",
                    color: visMode() === m.id ? ui().text : ui().secondary,
                  }}
                >
                  {m.label}
                </Text>
              </Button>
            ))}
          </View>
        </View>

        {/* Edge-to-Edge Visualizer Stage */}
        <View style={{ flex: 1, backgroundColor: ui().stage }} />

        {/* Apple Music Transport & Scrubber Bar (100px) — ZERO remounting on status ticks or drag */}
        <View
          style={{
            height: BOTTOM_H,
            paddingHorizontal: isCompactBar() ? 14 : 22,
            paddingTop: 6,
            paddingBottom: 12,
            borderTopWidth: 1,
            borderColor: ui().hairline,
            backgroundColor: ui().bar,
            flexDirection: "column",
            justifyContent: "space-between",
          }}
        >
          {/* Permanently Mounted Touch-Friendly Timeline Scrubber */}
          <View style={{ height: 34, flexDirection: "row", alignItems: "center", gap: 10 }}>
            <Text style={{ width: 50, fontSize: 13, color: ui().secondary }}>
              {() => formatTime(shownPosMs())}
            </Text>
            <View style={{ flex: 1, height: 32, justifyContent: "center" }}>
              <Slider
                value={sliderProgress()}
                min={0}
                max={1000}
                step={1}
                accessibilityLabel="Music Timeline"
                onChange={({ value }: { value: number }) => {
                  if (typeof value === "number") scrubVal.set(value);
                }}
                onChangeEnd={({ value }: { value: number }) => {
                  scrubVal.set(null);
                  if (typeof value === "number") seekToRatio(value / 1000);
                }}
                trackStyle={{ height: 32, justifyContent: "center" }}
                indicatorStyle={{ height: 6, borderRadius: 3, backgroundColor: ui().sliderTrack }}
                rangeStyle={{ height: 6, borderRadius: 3, backgroundColor: ui().accent }}
                thumbStyle={{
                  width: 18,
                  height: 18,
                  borderRadius: 9,
                  backgroundColor: "#ffffff",
                  borderWidth: 1,
                  borderColor: "#00000038",
                }}
              />
            </View>
            <Text style={{ width: 50, fontSize: 13, color: ui().secondary, textAlign: "right" }}>
              {() => formatTime(durationMs())}
            </Text>
          </View>

          {/* Balanced Transport Deck (drops redundant left summary on compact widths) */}
          <View
            style={{
              height: 44,
              flexDirection: "row",
              alignItems: "center",
              justifyContent: "space-between",
            }}
          >
            {/* Left Now Playing Summary (hidden on compact screens so controls never clip) */}
            <View
              style={{
                width: 170,
                flexDirection: "row",
                alignItems: "center",
                gap: 8,
                display: isCompactBar() ? "none" : "flex",
              }}
            >
              <View
                style={{
                  width: 30,
                  height: 30,
                  borderRadius: 7,
                  backgroundColor: ui().accent,
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Image src={ICONS.waves} style={{ width: 15, height: 15, tintColor: ui().onAccent }} />
              </View>
              <View style={{ flex: 1, flexDirection: "column", gap: 1 }}>
                <Text numberOfLines={1} style={{ fontSize: 14, fontWeight: "600", color: ui().text }}>
                  {() => tracks()[currentIdx()]?.title ?? "Music"}
                </Text>
                <Text numberOfLines={1} style={{ fontSize: 12, color: ui().muted }}>
                  {() => `${bitrateKbps()} kbps · ${playing() ? "Playing" : "Paused"}`}
                </Text>
              </View>
            </View>

            {/* Center Primary Playback Controls */}
            <View style={{ flexDirection: "row", alignItems: "center", gap: isCompactBar() ? 10 : 16 }}>
              <Button
                onPress={() => stepTrack(-1)}
                hoverStyle={{ backgroundColor: ui().hoverSubtle }}
                activeStyle={{ backgroundColor: ui().activeSubtle }}
                style={{
                  width: 38,
                  height: 38,
                  borderRadius: 19,
                  backgroundColor: "transparent",
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Image src={ICONS.prev} style={{ width: 17, height: 17, tintColor: ui().text }} />
              </Button>

              <Button
                onPress={togglePlay}
                hoverStyle={{ backgroundColor: ui().playBgHover }}
                activeStyle={{ backgroundColor: ui().playBgActive }}
                style={{
                  width: 42,
                  height: 42,
                  borderRadius: 21,
                  backgroundColor: ui().playBg,
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Image
                  src={playing() ? ICONS.pause : ICONS.play}
                  style={{ width: 19, height: 19, tintColor: ui().playIcon }}
                />
              </Button>

              <Button
                onPress={() => stepTrack(1)}
                hoverStyle={{ backgroundColor: ui().hoverSubtle }}
                activeStyle={{ backgroundColor: ui().activeSubtle }}
                style={{
                  width: 38,
                  height: 38,
                  borderRadius: 19,
                  backgroundColor: "transparent",
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Image src={ICONS.next} style={{ width: 17, height: 17, tintColor: ui().text }} />
              </Button>
            </View>

            {/* Right Touch-Friendly Precision Volume Cluster */}
            <View style={{ width: isCompactBar() ? 156 : 196, flexDirection: "row", alignItems: "center", gap: 6 }}>
              <Button
                onPress={toggleMute}
                hoverStyle={{ backgroundColor: ui().hoverSubtle }}
                activeStyle={{ backgroundColor: ui().activeSubtle }}
                style={{
                  width: 32,
                  height: 32,
                  borderRadius: 8,
                  backgroundColor: volume() <= 0 ? "#ff453a20" : "transparent",
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Image
                  src={volume() <= 0 ? ICONS.volMute : volume() < 50 ? ICONS.volLow : ICONS.volHigh}
                  style={{
                    width: 17,
                    height: 17,
                    tintColor: volume() <= 0 ? undefined : ui().icon,
                  }}
                />
              </Button>
              <View style={{ flex: 1, height: 32, justifyContent: "center" }}>
                <Slider
                  value={volume()}
                  min={0}
                  max={100}
                  step={1}
                  accessibilityLabel="Music Volume"
                  onChange={({ value }: { value: number }) => {
                    if (typeof value === "number") setVolume(value, false);
                  }}
                  onChangeEnd={({ value }: { value: number }) => {
                    if (typeof value === "number") setVolume(value, true);
                  }}
                  trackStyle={{ height: 32, justifyContent: "center" }}
                  indicatorStyle={{ height: 6, borderRadius: 3, backgroundColor: ui().sliderTrack }}
                  rangeStyle={{ height: 6, borderRadius: 3, backgroundColor: ui().sliderVol }}
                  thumbStyle={{
                    width: 16,
                    height: 16,
                    borderRadius: 8,
                    backgroundColor: "#ffffff",
                    borderWidth: 1,
                    borderColor: "#00000038",
                  }}
                />
              </View>
              <Text style={{ width: 42, fontSize: 13, color: ui().muted, textAlign: "right" }}>
                {() => `${volume()}%`}
              </Text>
            </View>
          </View>
        </View>
      </View>
    </View>
  );
}
