// os.widget.VideoPlayer — Embeddable QuickTime / Apple TV–inspired video player widget.

import { cleanup, effect, Image, Scroll, signal, Text, View } from "nsh";
import { Button, Slider } from "nsh/base";
import { useEntityControl } from "../../shared/control";
import { type EmbeddedComponentProps } from "../../shared/embed";
import { createResponsive } from "../../shared/responsive";
import { setBackgroundKeepAlive, setupAppState } from "../../shared/state";
import { createThemeStore, resolveTokens, type ThemeTokens } from "../../shared/theme";
import {
  createVideoService,
  formatVideoTime as formatTime,
} from "../video-service/VideoService";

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
  skipBack: svgUri(
    `<path d="M12 5.2C15.9 5.2 19 8.3 19 12.2C19 16.1 15.9 19.2 12 19.2C8.6 19.2 5.8 16.8 5.2 13.6" stroke="#d1d1d6" stroke-width="1.8" stroke-linecap="round"/>` +
      `<path d="M8.8 5.6L5.5 6.8L7.4 9.7" stroke="#d1d1d6" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>` +
      `<path d="M6.2 6.8C7.6 5.8 9.7 5.2 12 5.2" stroke="#d1d1d6" stroke-width="1.8" stroke-linecap="round"/>`,
  ),
  skipFwd: svgUri(
    `<path d="M12 5.2C8.1 5.2 5 8.3 5 12.2C5 16.1 8.1 19.2 12 19.2C15.4 19.2 18.2 16.8 18.8 13.6" stroke="#d1d1d6" stroke-width="1.8" stroke-linecap="round"/>` +
      `<path d="M15.2 5.6L18.5 6.8L16.6 9.7" stroke="#d1d1d6" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>` +
      `<path d="M17.8 6.8C16.4 5.8 14.3 5.2 12 5.2" stroke="#d1d1d6" stroke-width="1.8" stroke-linecap="round"/>`,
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
  filmPlay: svgUri(
    `<path d="M9 7.2C9 6.65 9.6 6.32 10.06 6.62L16.8 11.12C17.22 11.4 17.22 12.02 16.8 12.3L10.06 16.8C9.6 17.1 9 16.77 9 16.22V7.2Z" fill="#ffffff"/>`,
  ),
} as const;

interface VideoUi {
  isLight: boolean;
  bg: string;
  sidebar: string;
  bar: string;
  theater: string;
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
  onAccentBadgeBorder: string;
  sliderTrack: string;
  sliderVol: string;
  playBg: string;
  playBgHover: string;
  playBgActive: string;
  playIcon: string;
  icon: string;
  badgeBg: string;
}

function videoUiFromTokens(t: ThemeTokens): VideoUi {
  const light = t["--is-light"];
  const mono = t["--is-pixel"];
  return {
    isLight: light,
    bg: t["--bg-window"],
    sidebar: t["--bg-sidebar"],
    bar: t["--bg-titlebar"],
    theater: mono ? "#010502" : "#050608",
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
    onAccentBadgeBorder: mono ? "#020A0438" : "#ffffff38",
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

const ui = signal<VideoUi>(videoUiFromTokens(resolveTokens({})));

const SIDEBAR_W = 216;
const TOP_H = 44;
const BOTTOM_H = 100;
const STAGE_PAD = 0;

export interface VideoPlayerParams {
  offsetX?: number;
  offsetY?: number;
  autoPlay?: boolean;
}

export function VideoPlayerWidget(props: EmbeddedComponentProps<VideoPlayerParams> = {}) {
  const svc = createVideoService();
  const {
    clips,
    currentIdx,
    playing,
    muted,
    volume,
    positionMs,
    durationMs,
    videoW,
    videoH,
    fps,
    sourceFps,
    scrubVal,
  } = svc;
  const { selectClip, stepClip, togglePlay, toggleMute, seekBy, seekRatio, setVolume } = svc.actions;

  const offsetX = signal(typeof props?.params?.offsetX === "number" ? props.params.offsetX : 0);
  const offsetY = signal(typeof props?.params?.offsetY === "number" ? props.params.offsetY : 0);
  const showSidebar = signal(true);
  let sidebarUserToggled = false;

  const computeVideoRect = () => {
    const w = vp.width();
    const h = vp.height();
    const compact = w < 740;
    const left = !compact && showSidebar() ? SIDEBAR_W : 0;
    const visible = !(compact && showSidebar());
    const availW = Math.max(160, w - left - STAGE_PAD * 2);
    const availH = Math.max(90, h - TOP_H - BOTTOM_H - STAGE_PAD * 2);
    const srcW = videoW();
    const srcH = videoH();
    const aspect = srcW > 0 && srcH > 0 ? srcW / srcH : 16 / 9;

    let vw = availW;
    let vh = vw / aspect;
    if (vh > availH) {
      vh = availH;
      vw = vh * aspect;
    }
    const x = Math.round(offsetX() + left + STAGE_PAD + (availW - vw) / 2);
    const y = Math.round(offsetY() + TOP_H + STAGE_PAD + (availH - vh) / 2);
    return { x, y, w: Math.max(64, Math.round(vw)), h: Math.max(36, Math.round(vh)), visible };
  };

  const vp = createResponsive({
    defaultWidth: 840,
    defaultHeight: 520,
    onChange: (w) => {
      if (!sidebarUserToggled) {
        showSidebar.set(w >= 740);
      }
      svc.syncRect(computeVideoRect());
    },
  });

  const toggleSidebar = () => {
    sidebarUserToggled = true;
    showSidebar.set(!showSidebar());
    svc.syncRect(computeVideoRect(), true);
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

  const effectiveVol = () => (muted() ? 0 : volume());
  const isStageHidden = () => vp.width() < 740 && showSidebar();
  const isCompactBar = () => vp.width() < 620;

  createThemeStore({
    syncBackdrop: true,
    onChange: (tok) => ui.set(videoUiFromTokens(tok)),
  });

  let restoredPaused = props?.params?.autoPlay === false;
  if (restoredPaused) {
    playing.set(false);
  }
  setupAppState<{ currentIdx?: number; volume?: number; muted?: boolean; playing?: boolean }>({
    capture: () => ({
      currentIdx: currentIdx(),
      volume: volume(),
      muted: muted(),
      playing: playing(),
    }),
    restore: (st) => {
      if (typeof st.currentIdx === "number" && st.currentIdx >= 0) {
        currentIdx.set(Math.floor(st.currentIdx));
      }
      if (typeof st.volume === "number" && st.volume >= 0 && st.volume <= 100) {
        volume.set(Math.round(st.volume));
      }
      if (typeof st.muted === "boolean") {
        muted.set(st.muted);
      }
      if (st.playing === false) {
        playing.set(false);
        restoredPaused = true;
      }
    },
  });

  const ctrl = useEntityControl({
    entityId: "os.widget.VideoPlayer",
    entityType: "widget",
    getState: () => {
      const list = clips();
      const idx = currentIdx();
      const cur = list[idx];
      return {
        playing: playing(),
        currentIdx: idx,
        clipTitle: cur?.title ?? "",
        muted: muted(),
        volume: volume(),
        positionMs: positionMs(),
        durationMs: durationMs(),
        fps: fps(),
      };
    },
    controlParams: [
      { key: "togglePlay", description: "Play or pause video" },
      { key: "play", description: "Resume video playback if paused" },
      { key: "pause", description: "Pause video playback if playing" },
      { key: "nextClip", description: "Next clip" },
      { key: "prevClip", description: "Previous clip" },
      { key: "toggleMute", description: "Mute or unmute" },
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
      if (action === "nextClip") {
        stepClip(1);
        return { ok: true, changed: true };
      }
      if (action === "prevClip") {
        stepClip(-1);
        return { ok: true, changed: true };
      }
      if (action === "toggleMute") {
        toggleMute();
        return { ok: true, changed: true };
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
        svc.syncRect(computeVideoRect(), true);
        return { ok: true, changed: true };
      }
      return { ok: false, error: `unknown action '${action}'` };
    },
  });

  effect(() => {
    playing();
    currentIdx();
    muted();
    volume();
    clips();
    ctrl.publishState();
  });

  effect(() => {
    setBackgroundKeepAlive(playing());
  });

  const bootTimer = setTimeout(() => {
    void (async () => {
      const firstPath = await svc.actions.loadLibrary();
      const list = clips();
      const idx = Math.min(Math.max(0, currentIdx()), Math.max(0, list.length - 1));
      const initialPath = list[idx]?.path ?? firstPath;
      currentIdx.set(idx);
      await svc.attach(initialPath, computeVideoRect);
      if (muted()) svc.sendCmd("mute 1");
      if (volume() !== 85) svc.sendCmd(`volume ${volume()}`);
      svc.syncRect(computeVideoRect(), true);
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
      {/* Collapsible Playlist Sidebar (full-width sheet on compact phone when open) */}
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
                VIDEOS
              </Text>
              <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
                <Text style={{ fontSize: 13, color: ui().muted }}>
                  {() => `${clips().length} Clips`}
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
                  clips().map((clip, idx) => (
                    <Button
                      key={clip.path}
                      onPress={() => {
                        selectClip(idx);
                        if (compact) {
                          showSidebar.set(false);
                          svc.syncRect(computeVideoRect(), true);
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
                      {/* Mini 16:9 Cinema Frame Badge */}
                      <View
                        style={{
                          width: 34,
                          height: 22,
                          borderRadius: 5,
                          backgroundColor: idx === currentIdx() ? ui().onAccentBadgeBg : ui().badgeBg,
                          borderWidth: 1,
                          borderColor: idx === currentIdx() ? ui().onAccentBadgeBorder : ui().hairline,
                          alignItems: "center",
                          justifyContent: "center",
                        }}
                      >
                        <Image
                          src={ICONS.filmPlay}
                          style={{
                            width: 11,
                            height: 11,
                            tintColor: idx === currentIdx() ? ui().onAccent : ui().secondary,
                          }}
                        />
                      </View>
                      <View style={{ flex: 1, flexDirection: "column", gap: 1 }}>
                        <Text
                          style={{
                            fontSize: 15,
                            fontWeight: idx === currentIdx() ? "600" : "500",
                            color: idx === currentIdx() ? ui().onAccent : ui().text,
                          }}
                        >
                          {clip.title}
                        </Text>
                        <Text
                          style={{
                            fontSize: 13,
                            color: idx === currentIdx() ? ui().onAccentSub : ui().secondary,
                          }}
                        >
                          {clip.sizeMb}
                        </Text>
                      </View>
                    </Button>
                  ))
                }
              </View>
            </Scroll>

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
              <Text style={{ fontSize: 13, color: ui().muted }}>Format</Text>
              <Text style={{ fontSize: 13, fontWeight: "500", color: ui().secondary }}>
                {() => `${videoW()}×${videoH()} · ${sourceFps()} fps`}
              </Text>
            </View>
          </View>
        );
      }}

      {/* Right Full-Bleed Theater Stage — permanently mounted so Sliders never remount mid-drag */}
      <View
        style={{
          flex: 1,
          minWidth: 0,
          height: "100%",
          flexDirection: "column",
          backgroundColor: ui().theater,
          display: isStageHidden() ? "none" : "flex",
        }}
      >
        {/* Clean macOS Cinema Toolbar (44px) — permanently mounted */}
        <View
          style={{
            height: TOP_H,
            paddingHorizontal: 14,
            backgroundColor: ui().bar,
            borderBottomWidth: 1,
            borderColor: ui().hairline,
            flexDirection: "row",
            alignItems: "center",
            justifyContent: "space-between",
          }}
        >
          <View style={{ flexDirection: "row", alignItems: "center", gap: 10 }}>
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
            <Text style={{ fontSize: 16, fontWeight: "600", color: ui().text }}>
              {() => clips()[currentIdx()]?.title ?? "Video"}
            </Text>
          </View>

          <View
            style={{
              height: 30,
              paddingHorizontal: 14,
              borderRadius: 15,
              backgroundColor: ui().badgeBg,
              alignItems: "center",
              justifyContent: "center",
            }}
          >
            <Text style={{ fontSize: 13, fontWeight: "500", color: ui().secondary }}>
              {() => `${videoW()}×${videoH()} · ${fps() > 0 ? fps() : sourceFps()} fps`}
            </Text>
          </View>
        </View>

        {/* Pure Cinema Viewport */}
        <View style={{ flex: 1, backgroundColor: ui().theater }} />

        {/* QuickTime / Apple TV Control Deck (100px) — ZERO remounting on status ticks or drag */}
        <View
          style={{
            height: BOTTOM_H,
            paddingHorizontal: isCompactBar() ? 14 : 20,
            paddingTop: 6,
            paddingBottom: 12,
            backgroundColor: ui().bar,
            borderTopWidth: 1,
            borderColor: ui().hairline,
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
                accessibilityLabel="Video Timeline"
                onChange={({ value }: { value: number }) => {
                  if (typeof value === "number") scrubVal.set(value);
                }}
                onChangeEnd={({ value }: { value: number }) => {
                  scrubVal.set(null);
                  if (typeof value === "number") seekRatio(value / 1000);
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

          {/* Balanced Cinema Controls (compact mode streamlines side clusters) */}
          <View
            style={{
              height: 44,
              flexDirection: "row",
              alignItems: "center",
              justifyContent: "space-between",
            }}
          >
            {/* Left Clip Switcher */}
            <View style={{ width: isCompactBar() ? 72 : 168, flexDirection: "row", alignItems: "center", gap: 4 }}>
              <Button
                onPress={() => stepClip(-1)}
                hoverStyle={{ backgroundColor: ui().hoverSubtle }}
                activeStyle={{ backgroundColor: ui().activeSubtle }}
                style={{
                  width: 32,
                  height: 32,
                  borderRadius: 16,
                  backgroundColor: "transparent",
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Image src={ICONS.prev} style={{ width: 15, height: 15, tintColor: ui().icon }} />
              </Button>
              <Button
                onPress={() => stepClip(1)}
                hoverStyle={{ backgroundColor: ui().hoverSubtle }}
                activeStyle={{ backgroundColor: ui().activeSubtle }}
                style={{
                  width: 32,
                  height: 32,
                  borderRadius: 16,
                  backgroundColor: "transparent",
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Image src={ICONS.next} style={{ width: 15, height: 15, tintColor: ui().icon }} />
              </Button>
              <Text
                style={{
                  fontSize: 13,
                  color: ui().muted,
                  marginLeft: 4,
                  display: isCompactBar() ? "none" : "flex",
                }}
              >
                {() => `${clips().length > 0 ? currentIdx() + 1 : 0} / ${clips().length}`}
              </Text>
            </View>

            {/* Center QuickTime Transport Cluster */}
            <View style={{ flexDirection: "row", alignItems: "center", gap: isCompactBar() ? 6 : 14 }}>
              <Button
                onPress={() => seekBy(-5000)}
                hoverStyle={{ backgroundColor: ui().hoverSubtle }}
                activeStyle={{ backgroundColor: ui().activeSubtle }}
                style={{
                  height: 38,
                  paddingHorizontal: isCompactBar() ? 8 : 10,
                  borderRadius: 9,
                  backgroundColor: "transparent",
                  flexDirection: "row",
                  alignItems: "center",
                  justifyContent: "center",
                  gap: 4,
                }}
              >
                <Image src={ICONS.skipBack} style={{ width: 16, height: 16, tintColor: ui().icon }} />
                <Text style={{ fontSize: 13, fontWeight: "500", color: ui().secondary }}>5s</Text>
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
                  style={{ width: 18, height: 18, tintColor: ui().playIcon }}
                />
              </Button>

              <Button
                onPress={() => seekBy(5000)}
                hoverStyle={{ backgroundColor: ui().hoverSubtle }}
                activeStyle={{ backgroundColor: ui().activeSubtle }}
                style={{
                  height: 38,
                  paddingHorizontal: isCompactBar() ? 8 : 10,
                  borderRadius: 9,
                  backgroundColor: "transparent",
                  flexDirection: "row",
                  alignItems: "center",
                  justifyContent: "center",
                  gap: 4,
                }}
              >
                <Text style={{ fontSize: 13, fontWeight: "500", color: ui().secondary }}>5s</Text>
                <Image src={ICONS.skipFwd} style={{ width: 16, height: 16, tintColor: ui().icon }} />
              </Button>
            </View>

            {/* Right Touch-Friendly Precision Volume Cluster */}
            <View style={{ width: isCompactBar() ? 148 : 196, flexDirection: "row", alignItems: "center", gap: 6 }}>
              <Button
                onPress={toggleMute}
                hoverStyle={{ backgroundColor: ui().hoverSubtle }}
                activeStyle={{ backgroundColor: ui().activeSubtle }}
                style={{
                  width: 32,
                  height: 32,
                  borderRadius: 8,
                  backgroundColor: muted() || volume() <= 0 ? "#ff453a20" : "transparent",
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Image
                  src={
                    muted() || volume() <= 0
                      ? ICONS.volMute
                      : volume() < 50
                        ? ICONS.volLow
                        : ICONS.volHigh
                  }
                  style={{
                    width: 17,
                    height: 17,
                    tintColor: muted() || volume() <= 0 ? undefined : ui().icon,
                  }}
                />
              </Button>
              <View style={{ flex: 1, height: 32, justifyContent: "center" }}>
                <Slider
                  value={effectiveVol()}
                  min={0}
                  max={100}
                  step={1}
                  accessibilityLabel="Video Volume"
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
              <Text
                style={{
                  width: 42,
                  fontSize: 13,
                  color: ui().muted,
                  textAlign: "right",
                  display: isCompactBar() ? "none" : "flex",
                }}
              >
                {() => `${effectiveVol()}%`}
              </Text>
            </View>
          </View>
        </View>
      </View>
    </View>
  );
}
