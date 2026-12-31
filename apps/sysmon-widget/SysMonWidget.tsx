// os.widget.SysMon — Pro-Grade Theme-Adaptive Desktop System Monitor Widget.
// Supports macOS (iStat/Activity Monitor style), Windows 11 Fluent 2 (Task Manager style),
// AR HUD, floating transparent HUD mode, and live edge/corner resizing.
//
// Embeddable via `<Widget id="os.widget.SysMon" params={{ transparent: false }} />`
// and launchable standalone as a resizable Desktop widget.

import { cleanup, host, Image, signal, Text, View } from "nsh";
import { Window } from "nsh/desktop";
import { useEntityControl } from "../shared/control";
import { type EmbeddedComponentProps, mountIfRoot } from "../shared/embed";
import { createThemeStore, resolveWidgetAppearance, type WidgetAppearance } from "../shared/theme";
import {
  createSysMonService,
  formatMemCompact,
  formatUptimeShort,
  type SysMonSnapshot,
  sysmonService,
} from "./sysmon-service/SysMonService";

const DEFAULT_W = 360;
const DEFAULT_H = 268;
const MIN_W = 200;
const MIN_H = 176;

const svgUri = (svg: string) => `data:image/svg+xml,${encodeURIComponent(svg)}`;

interface Palette {
  readonly cardBg: string;
  readonly cardBorder: string;
  readonly tileBg: string;
  readonly tileBorder: string;
  readonly textPrimary: string;
  readonly textSecondary: string;
  readonly textMuted: string;
  readonly accent: string;
  readonly cpuStart: string;
  readonly cpuEnd: string;
  readonly memStart: string;
  readonly memEnd: string;
  readonly tempCool: string;
  readonly tempWarm: string;
  readonly tempHot: string;
  readonly gpuCol: string;
  readonly trackCol: string;
  readonly gridCol: string;
  readonly pillBg: string;
  readonly pillActiveBg: string;
  readonly pillActiveText: string;
  readonly divider: string;
}

function buildPalette(app: WidgetAppearance): Palette {
  if (app.transparent) {
    return {
      cardBg: "transparent",
      cardBorder: "transparent",
      tileBg: "#0000003B",
      tileBorder: "#FFFFFF24",
      textPrimary: "#FFFFFFFA",
      textSecondary: "#FFFFFFD4",
      textMuted: "#FFFFFF99",
      accent: app.isFluent ? "#60CDFF" : "#38BDF8",
      cpuStart: app.isFluent ? "#60CDFF" : "#38BDF8",
      cpuEnd: app.isFluent ? "#4CC2FF" : "#818CF8",
      memStart: "#34D399",
      memEnd: "#10B981",
      tempCool: "#34D399",
      tempWarm: "#FBBF24",
      tempHot: "#FB7185",
      gpuCol: "#C084FC",
      trackCol: "#FFFFFF28",
      gridCol: "#FFFFFF22",
      pillBg: "#00000044",
      pillActiveBg: "#FFFFFF2B",
      pillActiveText: "#FFFFFF",
      divider: "#FFFFFF22",
    };
  }

  if (app.isPixel) {
    return {
      cardBg: "#041409EE",
      cardBorder: "#00FF4180",
      tileBg: "#082210",
      tileBorder: "#00FF4138",
      textPrimary: "#4DFF78",
      textSecondary: "#1FD44E",
      textMuted: "#108A32",
      accent: "#00FF41",
      cpuStart: "#00FF41",
      cpuEnd: "#39FF6A",
      memStart: "#22E556",
      memEnd: "#0FA83A",
      tempCool: "#39FF6A",
      tempWarm: "#80FF9E",
      tempHot: "#00FF41",
      gpuCol: "#4DFF78",
      trackCol: "#00FF4124",
      gridCol: "#00FF4126",
      pillBg: "#061D0D",
      pillActiveBg: "#00FF4133",
      pillActiveText: "#4DFF78",
      divider: "#00FF4130",
    };
  }

  if (app.isFluent) {
    if (app.isLight) {
      return {
        cardBg: app.isGlass ? "#F3F3F3D6" : "#F3F3F3F5",
        cardBorder: "#00000018",
        tileBg: app.isGlass ? "#FFFFFFB8" : "#FFFFFFF5",
        tileBorder: "#00000012",
        textPrimary: "#1A1A1A",
        textSecondary: "#525252",
        textMuted: "#737373",
        accent: "#0067C0",
        cpuStart: "#0067C0",
        cpuEnd: "#0078D4",
        memStart: "#0F7B0F",
        memEnd: "#16A34A",
        tempCool: "#0F7B0F",
        tempWarm: "#9D5D00",
        tempHot: "#C42B1C",
        gpuCol: "#744DA9",
        trackCol: "#00000014",
        gridCol: "#00000014",
        pillBg: "#00000008",
        pillActiveBg: "#0067C01A",
        pillActiveText: "#005A9E",
        divider: "#00000012",
      };
    }
    return {
      cardBg: app.isGlass ? "#1C2029CC" : "#202020F2",
      cardBorder: "#FFFFFF1C",
      tileBg: app.isGlass ? "#FFFFFF10" : "#2B2B2BF2",
      tileBorder: "#FFFFFF12",
      textPrimary: "#F5F5F5",
      textSecondary: "#BDBDBD",
      textMuted: "#8A8A8A",
      accent: "#60CDFF",
      cpuStart: "#60CDFF",
      cpuEnd: "#4CC2FF",
      memStart: "#6CCB5F",
      memEnd: "#4ADE80",
      tempCool: "#6CCB5F",
      tempWarm: "#FCE100",
      tempHot: "#FF99A4",
      gpuCol: "#C285FF",
      trackCol: "#FFFFFF1A",
      gridCol: "#FFFFFF16",
      pillBg: "#FFFFFF0D",
      pillActiveBg: "#60CDFF24",
      pillActiveText: "#60CDFF",
      divider: "#FFFFFF14",
    };
  }

  // macOS Sonoma/Sequoia
  if (app.isLight) {
    return {
      cardBg: app.isGlass ? "#F4F7FCC2" : "#F6F7FBF2",
      cardBorder: "#00000014",
      tileBg: app.isGlass ? "#FFFFFF9C" : "#FFFFFFE0",
      tileBorder: "#0000000F",
      textPrimary: "#111827",
      textSecondary: "#4B5563",
      textMuted: "#6B7280",
      accent: "#007AFF",
      cpuStart: "#007AFF",
      cpuEnd: "#5856D6",
      memStart: "#248A3D",
      memEnd: "#34C759",
      tempCool: "#248A3D",
      tempWarm: "#C96A00",
      tempHot: "#D70015",
      gpuCol: "#AF52DE",
      trackCol: "#00000012",
      gridCol: "#00000012",
      pillBg: "#0000000A",
      pillActiveBg: "#007AFF1E",
      pillActiveText: "#0062CC",
      divider: "#00000010",
    };
  }

  return {
    cardBg: app.isGlass ? "#0E1626A8" : "#16181EEB",
    cardBorder: "#FFFFFF24",
    tileBg: app.isGlass ? "#FFFFFF10" : "#FFFFFF0B",
    tileBorder: "#FFFFFF14",
    textPrimary: "#F5F5F7",
    textSecondary: "#A1A1AA",
    textMuted: "#71717A",
    accent: "#0A84FF",
    cpuStart: "#38BDF8",
    cpuEnd: "#0A84FF",
    memStart: "#30D158",
    memEnd: "#34D399",
    tempCool: "#30D158",
    tempWarm: "#FF9F0A",
    tempHot: "#FF453A",
    gpuCol: "#BF5AF2",
    trackCol: "#FFFFFF18",
    gridCol: "#FFFFFF16",
    pillBg: "#FFFFFF10",
    pillActiveBg: "#0A84FF30",
    pillActiveText: "#60A5FA",
    divider: "#FFFFFF16",
  };
}

function loadColor(pct: number, pal: Palette, baseColor: string): string {
  if (pct >= 85) return pal.tempHot;
  if (pct >= 65) return pal.tempWarm;
  return baseColor;
}

function tempColor(tempC: number | null, pal: Palette): string {
  if (tempC === null) return pal.textSecondary;
  if (tempC >= 72) return pal.tempHot;
  if (tempC >= 55) return pal.tempWarm;
  return pal.tempCool;
}

/** Precision 240-degree swept radial arc gauge SVG (macOS / Transparent HUD hero dial). */
function makeArcGaugeSvg(
  pct: number,
  size: number,
  startCol: string,
  endCol: string,
  trackCol: string,
  strokeW: number,
): string {
  const clamped = Math.max(0, Math.min(100, pct));
  const cx = size / 2;
  const cy = size / 2;
  const r = Math.max(10, cx - strokeW - 3);
  const startDeg = 150;
  const sweepMax = 240;
  const polar = (deg: number) => {
    const rad = (deg * Math.PI) / 180;
    return { x: cx + r * Math.cos(rad), y: cy + r * Math.sin(rad) };
  };
  const arcPath = (fromDeg: number, sweepDeg: number) => {
    const s = polar(fromDeg);
    const e = polar(fromDeg + sweepDeg);
    const large = sweepDeg > 180 ? 1 : 0;
    return `M ${s.x.toFixed(2)} ${s.y.toFixed(2)} A ${r.toFixed(2)} ${r.toFixed(2)} 0 ${large} 1 ${e.x.toFixed(2)} ${e.y.toFixed(2)}`;
  };

  const trackD = arcPath(startDeg, sweepMax);
  const valSweep = Math.max(2, (sweepMax * clamped) / 100);
  const valD = clamped > 0 ? arcPath(startDeg, valSweep) : "";
  const tip = polar(startDeg + valSweep);

  return svgUri(
    `<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}" viewBox="0 0 ${size} ${size}">` +
      `<defs>` +
      `<linearGradient id="g" x1="0" y1="1" x2="1" y2="0">` +
      `<stop offset="0%" stop-color="${startCol}"/>` +
      `<stop offset="100%" stop-color="${endCol}"/>` +
      `</linearGradient>` +
      `</defs>` +
      `<path d="${trackD}" fill="none" stroke="${trackCol}" stroke-width="${strokeW}" stroke-linecap="round"/>` +
      (valD
        ? `<path d="${valD}" fill="none" stroke="url(#g)" stroke-width="${strokeW}" stroke-linecap="round"/>` +
          `<circle cx="${tip.x.toFixed(2)}" cy="${tip.y.toFixed(2)}" r="${(strokeW * 0.7).toFixed(2)}" fill="${endCol}" fill-opacity="0.34"/>` +
          `<circle cx="${tip.x.toFixed(2)}" cy="${tip.y.toFixed(2)}" r="${(strokeW * 0.34).toFixed(2)}" fill="#FFFFFF"/>`
        : "") +
      `</svg>`,
  );
}

/** Real-time area sparkline SVG.
 *  - macOS: smooth quadratic Bezier curve + soft gradient area + glowing beacon
 *  - Win11 Fluent: authentic Task Manager 4x3 calibration grid + crisp rectilinear trace
 *  - AR HUD: tactical phosphor oscilloscope grid */
function makeSparklineSvg(
  samples: readonly number[],
  w: number,
  h: number,
  strokeStart: string,
  strokeEnd: string,
  gridCol: string,
  isFluent: boolean,
  isPixel: boolean,
): string {
  const safeW = Math.max(60, Math.round(w));
  const safeH = Math.max(24, Math.round(h));
  const padX = 3;
  const padT = 4;
  const padB = 3;
  const plotW = safeW - padX * 2;
  const plotH = Math.max(12, safeH - padT - padB);
  const n = Math.max(2, samples.length);

  const pts = samples.map((v, i) => {
    const x = padX + (i / (n - 1)) * plotW;
    const clamped = Math.max(0, Math.min(100, v));
    const y = padT + plotH - (clamped / 100) * plotH;
    return { x, y };
  });

  let lineD = "";
  if (isFluent || isPixel || pts.length < 3) {
    lineD = pts
      .map((p, i) => `${i === 0 ? "M" : "L"} ${p.x.toFixed(1)} ${p.y.toFixed(1)}`)
      .join(" ");
  } else {
    lineD = `M ${pts[0].x.toFixed(1)} ${pts[0].y.toFixed(1)}`;
    for (let i = 1; i < pts.length - 1; i++) {
      const mx = ((pts[i].x + pts[i + 1].x) * 0.5).toFixed(1);
      const my = ((pts[i].y + pts[i + 1].y) * 0.5).toFixed(1);
      lineD += ` Q ${pts[i].x.toFixed(1)} ${pts[i].y.toFixed(1)} ${mx} ${my}`;
    }
    const last = pts[pts.length - 1];
    lineD += ` L ${last.x.toFixed(1)} ${last.y.toFixed(1)}`;
  }

  const first = pts[0];
  const last = pts[pts.length - 1];
  const baseY = (padT + plotH).toFixed(1);
  const areaD = `${lineD} L ${last.x.toFixed(1)} ${baseY} L ${first.x.toFixed(1)} ${baseY} Z`;

  let gridSvg = "";
  const y50 = (padT + plotH * 0.5).toFixed(1);
  const y25 = (padT + plotH * 0.25).toFixed(1);
  const y75 = (padT + plotH * 0.75).toFixed(1);
  if (isFluent || isPixel) {
    const vLines = [0.25, 0.5, 0.75]
      .map((f) => {
        const vx = (padX + plotW * f).toFixed(1);
        return `<line x1="${vx}" y1="${padT}" x2="${vx}" y2="${baseY}"/>`;
      })
      .join("");
    gridSvg =
      `<g stroke="${gridCol}" stroke-width="1">` +
      `<line x1="${padX}" y1="${y25}" x2="${safeW - padX}" y2="${y25}"/>` +
      `<line x1="${padX}" y1="${y50}" x2="${safeW - padX}" y2="${y50}"/>` +
      `<line x1="${padX}" y1="${y75}" x2="${safeW - padX}" y2="${y75}"/>` +
      vLines +
      `</g>`;
  } else {
    gridSvg =
      `<g stroke="${gridCol}" stroke-width="1" stroke-dasharray="3 3">` +
      `<line x1="${padX}" y1="${y50}" x2="${safeW - padX}" y2="${y50}"/>` +
      `</g>`;
  }

  return svgUri(
    `<svg xmlns="http://www.w3.org/2000/svg" width="${safeW}" height="${safeH}" viewBox="0 0 ${safeW} ${safeH}">` +
      `<defs>` +
      `<linearGradient id="area" x1="0" y1="0" x2="0" y2="1">` +
      `<stop offset="0%" stop-color="${strokeStart}" stop-opacity="${isFluent ? "0.28" : "0.34"}"/>` +
      `<stop offset="100%" stop-color="${strokeEnd}" stop-opacity="0.02"/>` +
      `</linearGradient>` +
      `<linearGradient id="line" x1="0" y1="0" x2="1" y2="0">` +
      `<stop offset="0%" stop-color="${strokeStart}"/>` +
      `<stop offset="100%" stop-color="${strokeEnd}"/>` +
      `</linearGradient>` +
      `</defs>` +
      gridSvg +
      `<path d="${areaD}" fill="url(#area)"/>` +
      `<path d="${lineD}" fill="none" stroke="url(#line)" stroke-width="${isFluent ? "1.8" : "2.1"}" stroke-linecap="round" stroke-linejoin="round"/>` +
      `<circle cx="${last.x.toFixed(1)}" cy="${last.y.toFixed(1)}" r="4.0" fill="${strokeEnd}" fill-opacity="0.30"/>` +
      `<circle cx="${last.x.toFixed(1)}" cy="${last.y.toFixed(1)}" r="1.9" fill="${strokeEnd}"/>` +
      `</svg>`,
  );
}

/** Minimal geometric opacity/HUD toggle icon SVG (14x14). */
function makeHudIconSvg(color: string, active: boolean): string {
  return svgUri(
    `<svg xmlns="http://www.w3.org/2000/svg" width="14" height="14" viewBox="0 0 16 16" fill="none">` +
      `<rect x="2.2" y="2.2" width="11.6" height="11.6" rx="2.6" stroke="${color}" stroke-width="1.4" ${active ? `stroke-dasharray="2.6 2.2"` : ""}/>` +
      (active
        ? `<circle cx="8" cy="8" r="2.2" fill="${color}"/>`
        : `<rect x="4.6" y="4.6" width="6.8" height="6.8" rx="1.2" fill="${color}" fill-opacity="0.38"/>`) +
      `</svg>`,
  );
}

export interface SysMonWidgetParams {
  transparent?: boolean;
  width?: number;
  height?: number;
}

/** Pro-grade Theme-Adaptive, Resizable System Monitor Widget (`os.widget.SysMon`). */
export function SysMonWidget(
  props: {
    transparent?: boolean;
    width?: number;
    height?: number;
  } & EmbeddedComponentProps<SysMonWidgetParams> = {},
) {
  const theme = createThemeStore({ syncBackdrop: false });
  const isEmbedded = Boolean(props.params || props.width || props.height);
  const svc = isEmbedded ? createSysMonService() : sysmonService;

  const stopPolling = svc.start(1500);
  cleanup(() => stopPolling());

  const transparentBg = signal<boolean>(
    Boolean(props.transparent ?? props.params?.transparent ?? false),
  );
  const hudHover = signal(false);

  const boxW = signal<number>(
    Math.max(MIN_W, Math.round(props.width ?? props.params?.width ?? DEFAULT_W)),
  );
  const boxH = signal<number>(
    Math.max(MIN_H, Math.round(props.height ?? props.params?.height ?? DEFAULT_H)),
  );

  if (!isEmbedded) {
    const offResized = host.on("ewok.window.resized", (ev: unknown) => {
      const obj = ev as { width?: number; height?: number } | null;
      if (obj && typeof obj.width === "number" && obj.width > 0) {
        boxW.set(Math.max(MIN_W, Math.round(obj.width)));
      }
      if (obj && typeof obj.height === "number" && obj.height > 0) {
        boxH.set(Math.max(MIN_H, Math.round(obj.height)));
      }
    });
    cleanup(() => offResized());
  }

  const appearance = () =>
    resolveWidgetAppearance(theme.tokens(), {
      transparent: transparentBg(),
      width: boxW(),
      height: boxH(),
    });

  const ctrl = useEntityControl({
    getState: () => {
      const s = svc.snapshot();
      const app = appearance();
      return {
        cpuPct: s.cpuPct,
        cpuPeak: s.cpuPeak,
        memPct: s.memPct,
        memUsedBytes: s.memUsedBytes,
        memTotalBytes: s.memTotalBytes,
        tempC: s.tempC,
        armMHz: s.armMHz,
        fps: s.fps,
        uptimeSec: s.uptimeSec,
        procCount: s.procCount,
        coreBusy: s.coreBusy,
        transparent: app.transparent,
        radius: app.radius,
        width: boxW(),
        height: boxH(),
      };
    },
    controlParams: [
      {
        key: "setTransparent",
        aliases: ["transparent", "hud"],
        description: "Toggle transparent floating HUD mode (true | false)",
      },
      {
        key: "refresh",
        aliases: ["poll"],
        description: "Trigger an immediate hardware telemetry sample",
      },
    ],
    control: async (action, payload) => {
      if (action === "setTransparent") {
        const raw = payload.transparent ?? payload.value;
        const next = typeof raw === "boolean" ? raw : String(raw).toLowerCase() === "true";
        const changed = transparentBg() !== next;
        transparentBg.set(next);
        return { ok: true, changed };
      }
      if (action === "refresh") {
        await svc.actions.refresh();
        return { ok: true, changed: true };
      }
      return { ok: false, error: `unsupported action: ${action}` };
    },
  });

  const renderProgressBar = (
    pct: number,
    barColor: string,
    trackColor: string,
    height: number,
    radius: number,
  ) => {
    const clamped = Math.max(0, Math.min(100, pct));
    return (
      <View
        style={{
          width: "100%",
          height,
          borderRadius: radius,
          backgroundColor: trackColor,
          overflow: "hidden",
        }}
      >
        <View
          style={{
            width: `${clamped}%`,
            height,
            borderRadius: radius,
            backgroundColor: barColor,
          }}
        />
      </View>
    );
  };

  const renderCoreMatrix = (
    snap: SysMonSnapshot,
    pal: Palette,
    app: WidgetAppearance,
    maxCols: number,
    rowH: number,
  ) => {
    const barRadius = app.isPixel ? 0 : app.isFluent ? 2 : 3;
    const tileRadius = app.isPixel ? 0 : app.isFluent ? 6 : 10;
    const cores = snap.coreBusy.length > 0 ? snap.coreBusy : [0, 0, 0, 0];
    const rows: number[][] = [];
    for (let i = 0; i < cores.length; i += maxCols) {
      rows.push(cores.slice(i, i + maxCols));
    }
    return (
      <View style={{ flexDirection: "column", gap: 6, width: "100%" }}>
        {rows.map((row, rIdx) => (
          <View style={{ flexDirection: "row", gap: 6, width: "100%", height: rowH }}>
            {row.map((busy, cIdx) => {
              const coreIdx = rIdx * maxCols + cIdx;
              const col = loadColor(busy, pal, pal.cpuStart);
              return (
                <View
                  style={{
                    flex: 1,
                    height: rowH,
                    paddingHorizontal: 8,
                    paddingVertical: 6,
                    borderRadius: tileRadius,
                    backgroundColor: pal.tileBg,
                    borderWidth: 1,
                    borderColor: pal.tileBorder,
                    flexDirection: "column",
                    justifyContent: "space-between",
                  }}
                >
                  <View
                    style={{
                      flexDirection: "row",
                      alignItems: "center",
                      justifyContent: "space-between",
                    }}
                  >
                    <Text style={{ fontSize: 10, fontWeight: "600", color: pal.textMuted, lineHeight: 13 }}>
                      {`C${coreIdx}`}
                    </Text>
                    <Text style={{ fontSize: 11, fontWeight: "700", color: pal.textPrimary, lineHeight: 14 }}>
                      {`${busy}%`}
                    </Text>
                  </View>
                  {renderProgressBar(busy, col, pal.trackCol, 4, barRadius)}
                </View>
              );
            })}
          </View>
        ))}
      </View>
    );
  };

  const renderMemBreakdown = (
    snap: SysMonSnapshot,
    pal: Palette,
    app: WidgetAppearance,
    cardH: number,
  ) => {
    const total = Math.max(1, snap.memTotalBytes);
    const activePct = Math.round((snap.memActiveBytes * 100) / total);
    const kernelPct = Math.round((snap.memKernelBytes * 100) / total);
    const shmPct = Math.round((snap.memShmBytes * 100) / total);
    const barR = app.isPixel ? 0 : app.isFluent ? 2 : 4;
    const tileR = app.isPixel ? 0 : app.isFluent ? 6 : 10;

    const items = [
      { label: "应用", val: formatMemCompact(snap.memActiveBytes), col: pal.memStart },
      { label: "内核", val: formatMemCompact(snap.memKernelBytes), col: pal.cpuStart },
      { label: "共享", val: formatMemCompact(snap.memShmBytes), col: pal.gpuCol },
      { label: "可用", val: formatMemCompact(snap.memFreeBytes), col: pal.textMuted },
    ];

    return (
      <View
        style={{
          width: "100%",
          height: cardH,
          paddingHorizontal: 10,
          paddingVertical: 8,
          borderRadius: tileR,
          backgroundColor: pal.tileBg,
          borderWidth: 1,
          borderColor: pal.tileBorder,
          flexDirection: "column",
          justifyContent: "space-between",
        }}
      >
        <View style={{ flexDirection: "row", justifyContent: "space-between", alignItems: "center" }}>
          <Text style={{ fontSize: 10, fontWeight: "600", color: pal.textSecondary, lineHeight: 14 }}>
            内存分配
          </Text>
          <Text style={{ fontSize: 10, fontWeight: "600", color: pal.textPrimary, lineHeight: 14 }}>
            {`${formatMemCompact(snap.memUsedBytes)} / ${formatMemCompact(snap.memTotalBytes)}`}
          </Text>
        </View>

        <View
          style={{
            width: "100%",
            height: 7,
            borderRadius: barR,
            backgroundColor: pal.trackCol,
            flexDirection: "row",
            overflow: "hidden",
            gap: 1,
          }}
        >
          {activePct > 0 ? (
            <View style={{ width: `${activePct}%`, height: 7, backgroundColor: pal.memStart }} />
          ) : null}
          {kernelPct > 0 ? (
            <View style={{ width: `${kernelPct}%`, height: 7, backgroundColor: pal.cpuStart }} />
          ) : null}
          {shmPct > 0 ? (
            <View style={{ width: `${shmPct}%`, height: 7, backgroundColor: pal.gpuCol }} />
          ) : null}
        </View>

        <View style={{ flexDirection: "row", justifyContent: "space-between", gap: 4 }}>
          {items.map((it) => (
            <View style={{ flexDirection: "column", gap: 1 }}>
              <View style={{ flexDirection: "row", alignItems: "center", gap: 4 }}>
                <View
                  style={{
                    width: 6,
                    height: 6,
                    borderRadius: app.isPixel ? 0 : app.isFluent ? 1 : 3,
                    backgroundColor: it.col,
                  }}
                />
                <Text style={{ fontSize: 9, fontWeight: "500", color: pal.textMuted, lineHeight: 12 }}>
                  {it.label}
                </Text>
              </View>
              <Text style={{ fontSize: 10, fontWeight: "600", color: pal.textPrimary, lineHeight: 13 }}>
                {it.val}
              </Text>
            </View>
          ))}
        </View>
      </View>
    );
  };

  return (
    <View style={{ backgroundColor: "transparent" }}>
      {() => {
        const app = appearance();
        const pal = buildPalette(app);
        const snap = svc.snapshot();
        const w = boxW();
        const h = boxH();
        const isCompact = w < 292 || h < 216;
        const isExpanded = w >= 460 && h >= 256;
        const tileR = app.isPixel ? 0 : app.isFluent ? 6 : 12;
        const pillR = app.isPixel ? 0 : app.isFluent ? 4 : 999;
        const barR = app.isPixel ? 0 : app.isFluent ? 2 : 4;
        const tCol = tempColor(snap.tempC, pal);
        const cpuCol = loadColor(snap.cpuPct, pal, pal.cpuStart);
        const memCol = loadColor(snap.memPct, pal, pal.memStart);

        const hudIcon = makeHudIconSvg(
          app.transparent ? pal.accent : pal.textSecondary,
          app.transparent,
        );

        // --- 1. Compact Layout (200x176 .. 291x215) ---
        if (isCompact) {
          const padX = 11;
          const padY = 10;
          const headerH = 22;
          const footerH = 18;
          const outerGap = 6;
          const bodyH = Math.max(82, h - padY * 2 - headerH - footerH - outerGap * 2 - 2);
          const gaugeSz = Math.max(58, Math.min(76, Math.floor((w - padX * 2 - 14) / 2), bodyH - 4));
          const cpuGauge = makeArcGaugeSvg(snap.cpuPct, gaugeSz, pal.cpuStart, pal.cpuEnd, pal.trackCol, 5.4);
          const memGauge = makeArcGaugeSvg(snap.memPct, gaugeSz, pal.memStart, pal.memEnd, pal.trackCol, 5.4);
          const fluentTileH = Math.max(38, Math.floor((bodyH - 6) / 2));

          return (
            <View
              style={{
                width: w,
                height: h,
                borderRadius: app.radius,
                borderWidth: app.transparent ? 0 : 1,
                borderColor: pal.cardBorder,
                backgroundColor: pal.cardBg,
                overflow: "hidden",
                paddingHorizontal: padX,
                paddingVertical: padY,
                flexDirection: "column",
                justifyContent: "space-between",
                gap: outerGap,
              }}
            >
              {/* Compact Header */}
              <View style={{ height: headerH, flexDirection: "row", alignItems: "center", justifyContent: "space-between" }}>
                <View style={{ flexDirection: "row", alignItems: "center", gap: 6 }}>
                  {app.isFluent ? (
                    <View style={{ width: 3, height: 11, borderRadius: 1, backgroundColor: pal.accent }} />
                  ) : (
                    <View style={{ width: 6, height: 6, borderRadius: app.isPixel ? 0 : 3, backgroundColor: pal.memStart }} />
                  )}
                  <Text style={{ fontSize: 11, fontWeight: "700", color: pal.textPrimary, lineHeight: 15 }}>
                    System Monitor
                  </Text>
                </View>

                <View
                  onPress={() => {
                    transparentBg.set(!transparentBg());
                    ctrl.publishState();
                  }}
                  onMouseEnter={() => hudHover.set(true)}
                  onMouseLeave={() => hudHover.set(false)}
                  style={{
                    width: 22,
                    height: 22,
                    borderRadius: pillR,
                    alignItems: "center",
                    justifyContent: "center",
                    backgroundColor: hudHover() || app.transparent ? pal.pillActiveBg : pal.pillBg,
                  }}
                >
                  <Image src={hudIcon} style={{ width: 12, height: 12 }} />
                </View>
              </View>

              {/* Compact Dual Visuals */}
              {app.isFluent ? (
                <View style={{ height: bodyH, flexDirection: "column", justifyContent: "space-between", gap: 6 }}>
                  <View
                    style={{
                      height: fluentTileH,
                      paddingHorizontal: 9,
                      paddingVertical: 5,
                      borderRadius: tileR,
                      backgroundColor: pal.tileBg,
                      borderWidth: 1,
                      borderColor: pal.tileBorder,
                      flexDirection: "column",
                      justifyContent: "space-between",
                    }}
                  >
                    <View style={{ flexDirection: "row", justifyContent: "space-between", alignItems: "center" }}>
                      <Text style={{ fontSize: 10, fontWeight: "600", color: pal.textSecondary, lineHeight: 14 }}>CPU</Text>
                      <Text style={{ fontSize: 13, fontWeight: "700", color: pal.textPrimary, lineHeight: 16 }}>{`${snap.cpuPct}%`}</Text>
                    </View>
                    {renderProgressBar(snap.cpuPct, cpuCol, pal.trackCol, 4, barR)}
                  </View>

                  <View
                    style={{
                      height: fluentTileH,
                      paddingHorizontal: 9,
                      paddingVertical: 5,
                      borderRadius: tileR,
                      backgroundColor: pal.tileBg,
                      borderWidth: 1,
                      borderColor: pal.tileBorder,
                      flexDirection: "column",
                      justifyContent: "space-between",
                    }}
                  >
                    <View style={{ flexDirection: "row", justifyContent: "space-between", alignItems: "center" }}>
                      <Text style={{ fontSize: 10, fontWeight: "600", color: pal.textSecondary, lineHeight: 14 }}>RAM</Text>
                      <Text style={{ fontSize: 13, fontWeight: "700", color: pal.textPrimary, lineHeight: 16 }}>{`${snap.memPct}%`}</Text>
                    </View>
                    {renderProgressBar(snap.memPct, memCol, pal.trackCol, 4, barR)}
                  </View>
                </View>
              ) : (
                <View style={{ height: bodyH, flexDirection: "row", alignItems: "center", justifyContent: "space-around", gap: 6 }}>
                  <View style={{ position: "relative", width: gaugeSz, height: gaugeSz, alignItems: "center", justifyContent: "center" }}>
                    <Image src={cpuGauge} style={{ position: "absolute", left: 0, top: 0, width: gaugeSz, height: gaugeSz }} />
                    <View style={{ flexDirection: "column", alignItems: "center", paddingTop: 2 }}>
                      <Text style={{ fontSize: 13, fontWeight: "700", color: pal.textPrimary, lineHeight: 16 }}>{`${snap.cpuPct}%`}</Text>
                      <Text style={{ fontSize: 8, fontWeight: "600", color: pal.textMuted, lineHeight: 10 }}>CPU</Text>
                    </View>
                  </View>
                  <View style={{ position: "relative", width: gaugeSz, height: gaugeSz, alignItems: "center", justifyContent: "center" }}>
                    <Image src={memGauge} style={{ position: "absolute", left: 0, top: 0, width: gaugeSz, height: gaugeSz }} />
                    <View style={{ flexDirection: "column", alignItems: "center", paddingTop: 2 }}>
                      <Text style={{ fontSize: 13, fontWeight: "700", color: pal.textPrimary, lineHeight: 16 }}>{`${snap.memPct}%`}</Text>
                      <Text style={{ fontSize: 8, fontWeight: "600", color: pal.textMuted, lineHeight: 10 }}>RAM</Text>
                    </View>
                  </View>
                </View>
              )}

              {/* Compact Footer (borderless) */}
              <View style={{ height: footerH, flexDirection: "row", alignItems: "center", justifyContent: "space-between" }}>
                <Text style={{ fontSize: 10, fontWeight: "600", color: tCol, lineHeight: 13 }}>
                  {snap.tempC !== null ? `${snap.tempC.toFixed(1)}°C` : `${snap.fps} FPS`}
                </Text>
                <Text style={{ fontSize: 10, fontWeight: "500", color: pal.textMuted, lineHeight: 13 }}>
                  {`${snap.procCount} 进程`}
                </Text>
              </View>
            </View>
          );
        }

        // --- 2. Standard (default 360x268) & Expanded Pro (460x256+) Pixel-Exact Budgets ---
        const padX = 14;
        const padY = 12;
        const outerBorder = app.transparent ? 0 : 2;
        const headerH = 24;
        const footerH = 20;
        const outerGap = 8;
        const bodyGap = 8;

        const innerW = w - padX * 2 - outerBorder;
        const bodyH = Math.max(120, h - padY * 2 - outerBorder - headerH - footerH - outerGap * 2);

        const leftColW = isExpanded ? Math.floor((innerW - 10) * 0.52) : innerW;
        const heroH = Math.min(78, Math.max(66, Math.floor(bodyH * 0.42)));
        const overviewChartCardH = Math.max(58, bodyH - heroH - bodyGap);
        const overviewSparkW = Math.max(100, leftColW - 20);
        const overviewSparkH = Math.max(24, overviewChartCardH - 34);

        const coreCount = Math.max(1, snap.coreBusy.length || snap.cores || 4);
        const expCoreCols = coreCount > 4 ? 4 : 2;
        const expCoreRows = Math.ceil(coreCount / expCoreCols);
        const expCoreRowH = Math.min(
          44,
          Math.max(32, Math.floor((bodyH - 78 - bodyGap - (expCoreRows - 1) * 6) / expCoreRows)),
        );
        const expCoreMatrixH = expCoreRows * expCoreRowH + Math.max(0, expCoreRows - 1) * 6;
        const expMemCardH = Math.max(74, bodyH - expCoreMatrixH - bodyGap);

        const overviewCpuSpark = makeSparklineSvg(
          snap.cpuHistory,
          overviewSparkW,
          overviewSparkH,
          pal.cpuStart,
          pal.cpuEnd,
          pal.gridCol,
          app.isFluent,
          app.isPixel,
        );

        const heroTileW = Math.floor((leftColW - 8) / 2);
        const isTightHero = heroTileW < 146;
        const heroGaugeSz = Math.min(isTightHero ? 46 : 54, heroH - 16);
        const cpuArc = makeArcGaugeSvg(snap.cpuPct, heroGaugeSz, pal.cpuStart, pal.cpuEnd, pal.trackCol, 5.0);
        const memArc = makeArcGaugeSvg(snap.memPct, heroGaugeSz, pal.memStart, pal.memEnd, pal.trackCol, 5.0);

        const renderSparkCard = (
          title: string,
          valText: string,
          valColor: string,
          svgSrc: string,
          cardH: number,
          sw: number,
          sh: number,
        ) => (
          <View
            style={{
              width: "100%",
              height: cardH,
              paddingHorizontal: 9,
              paddingVertical: 7,
              borderRadius: tileR,
              backgroundColor: pal.tileBg,
              borderWidth: 1,
              borderColor: pal.tileBorder,
              flexDirection: "column",
              justifyContent: "space-between",
            }}
          >
            <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between" }}>
              <Text style={{ fontSize: 10, fontWeight: "600", color: pal.textSecondary, lineHeight: 14 }}>
                {title}
              </Text>
              <Text style={{ fontSize: 10, fontWeight: "700", color: valColor, lineHeight: 14 }}>
                {valText}
              </Text>
            </View>
            <Image src={svgSrc} style={{ width: sw, height: sh }} />
          </View>
        );

        const heroMetricsRow = (
          <View style={{ flexDirection: "row", gap: 8, width: "100%", height: heroH }}>
            {/* CPU Hero Tile */}
            <View
              style={{
                flex: 1,
                height: heroH,
                paddingHorizontal: 10,
                paddingVertical: 7,
                borderRadius: tileR,
                backgroundColor: pal.tileBg,
                borderWidth: 1,
                borderColor: pal.tileBorder,
                flexDirection: app.isFluent ? "column" : "row",
                alignItems: app.isFluent ? "stretch" : "center",
                justifyContent: "space-between",
                gap: app.isFluent ? 4 : 8,
              }}
            >
              {app.isFluent ? (
                <>
                  <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between" }}>
                    <View style={{ flexDirection: "row", alignItems: "center", gap: 5 }}>
                      <View style={{ width: 6, height: 6, borderRadius: 1, backgroundColor: pal.cpuStart }} />
                      <Text style={{ fontSize: 10, fontWeight: "600", color: pal.textSecondary, lineHeight: 13 }}>CPU</Text>
                    </View>
                    <Text style={{ fontSize: 9, fontWeight: "500", color: pal.textMuted, lineHeight: 12 }}>
                      {snap.armMHz > 0 ? `${snap.armMHz} MHz` : `${snap.cores} 核`}
                    </Text>
                  </View>
                  <View style={{ flexDirection: "row", alignItems: "baseline", justifyContent: "space-between" }}>
                    <Text style={{ fontSize: 20, fontWeight: "600", color: pal.textPrimary, lineHeight: 24 }}>
                      {`${snap.cpuPct}%`}
                    </Text>
                    <Text style={{ fontSize: 9, fontWeight: "500", color: pal.textMuted, lineHeight: 12 }}>
                      {`峰值 ${snap.cpuPeak}%`}
                    </Text>
                  </View>
                  {renderProgressBar(snap.cpuPct, cpuCol, pal.trackCol, 5, barR)}
                </>
              ) : (
                <>
                  <View style={{ position: "relative", width: heroGaugeSz, height: heroGaugeSz, alignItems: "center", justifyContent: "center" }}>
                    <Image src={cpuArc} style={{ position: "absolute", left: 0, top: 0, width: heroGaugeSz, height: heroGaugeSz }} />
                    <Text style={{ fontSize: 12, fontWeight: "700", color: pal.textPrimary, lineHeight: 15 }}>
                      {`${snap.cpuPct}%`}
                    </Text>
                  </View>
                  <View style={{ flex: 1, flexDirection: "column", gap: 2 }}>
                    <Text style={{ fontSize: 11, fontWeight: "700", color: pal.textPrimary, lineHeight: 14 }}>CPU</Text>
                    <Text style={{ fontSize: 10, fontWeight: "500", color: pal.textSecondary, lineHeight: 13 }}>
                      {snap.armMHz > 0
                        ? isTightHero
                          ? `${snap.armMHz}M`
                          : `${snap.cores}核 · ${snap.armMHz}M`
                        : `${snap.cores} 核心`}
                    </Text>
                    <Text style={{ fontSize: 9, fontWeight: "500", color: pal.textMuted, lineHeight: 12 }}>
                      {`峰值 ${snap.cpuPeak}%`}
                    </Text>
                  </View>
                </>
              )}
            </View>

            {/* Memory Hero Tile */}
            <View
              style={{
                flex: 1,
                height: heroH,
                paddingHorizontal: 10,
                paddingVertical: 7,
                borderRadius: tileR,
                backgroundColor: pal.tileBg,
                borderWidth: 1,
                borderColor: pal.tileBorder,
                flexDirection: app.isFluent ? "column" : "row",
                alignItems: app.isFluent ? "stretch" : "center",
                justifyContent: "space-between",
                gap: app.isFluent ? 4 : 8,
              }}
            >
              {app.isFluent ? (
                <>
                  <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between" }}>
                    <View style={{ flexDirection: "row", alignItems: "center", gap: 5 }}>
                      <View style={{ width: 6, height: 6, borderRadius: 1, backgroundColor: pal.memStart }} />
                      <Text style={{ fontSize: 10, fontWeight: "600", color: pal.textSecondary, lineHeight: 13 }}>内存</Text>
                    </View>
                    <Text style={{ fontSize: 9, fontWeight: "500", color: pal.textMuted, lineHeight: 12 }}>
                      {formatMemCompact(snap.memTotalBytes)}
                    </Text>
                  </View>
                  <View style={{ flexDirection: "row", alignItems: "baseline", justifyContent: "space-between" }}>
                    <Text style={{ fontSize: 20, fontWeight: "600", color: pal.textPrimary, lineHeight: 24 }}>
                      {`${snap.memPct}%`}
                    </Text>
                    <Text style={{ fontSize: 9, fontWeight: "500", color: pal.textMuted, lineHeight: 12 }}>
                      {formatMemCompact(snap.memUsedBytes)}
                    </Text>
                  </View>
                  {renderProgressBar(snap.memPct, memCol, pal.trackCol, 5, barR)}
                </>
              ) : (
                <>
                  <View style={{ position: "relative", width: heroGaugeSz, height: heroGaugeSz, alignItems: "center", justifyContent: "center" }}>
                    <Image src={memArc} style={{ position: "absolute", left: 0, top: 0, width: heroGaugeSz, height: heroGaugeSz }} />
                    <Text style={{ fontSize: 12, fontWeight: "700", color: pal.textPrimary, lineHeight: 15 }}>
                      {`${snap.memPct}%`}
                    </Text>
                  </View>
                  <View style={{ flex: 1, flexDirection: "column", gap: 2 }}>
                    <Text style={{ fontSize: 11, fontWeight: "700", color: pal.textPrimary, lineHeight: 14 }}>内存</Text>
                    <Text style={{ fontSize: 10, fontWeight: "500", color: pal.textSecondary, lineHeight: 13 }}>
                      {formatMemCompact(snap.memUsedBytes)}
                    </Text>
                    <Text style={{ fontSize: 9, fontWeight: "500", color: pal.textMuted, lineHeight: 12 }}>
                      {`共 ${formatMemCompact(snap.memTotalBytes)}`}
                    </Text>
                  </View>
                </>
              )}
            </View>
          </View>
        );

        const chartHeading = app.isFluent ? "CPU 利用率 · 实时曲线" : "CPU 实时负载";

        return (
          <View
            style={{
              width: w,
              height: h,
              borderRadius: app.radius,
              borderWidth: app.transparent ? 0 : 1,
              borderColor: pal.cardBorder,
              backgroundColor: pal.cardBg,
              overflow: "hidden",
              paddingHorizontal: padX,
              paddingVertical: padY,
              flexDirection: "column",
              justifyContent: "space-between",
              gap: outerGap,
            }}
          >
            {/* Header Bar (fixed 24px, title only + HUD toggle) */}
            <View style={{ height: headerH, flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 6 }}>
              <View style={{ flexDirection: "row", alignItems: "center", gap: 7, flexShrink: 1 }}>
                {app.isFluent ? (
                  <View style={{ width: 3, height: 14, borderRadius: 1, backgroundColor: pal.accent }} />
                ) : (
                  <View
                    style={{
                      width: 8,
                      height: 8,
                      borderRadius: app.isPixel ? 0 : 4,
                      backgroundColor: pal.memStart,
                    }}
                  />
                )}
                <Text style={{ fontSize: 13, fontWeight: "700", color: pal.textPrimary, lineHeight: 16 }}>
                  System Monitor
                </Text>
              </View>

              {/* One-click Transparent Floating HUD Toggle */}
              <View
                onPress={() => {
                  transparentBg.set(!transparentBg());
                  ctrl.publishState();
                }}
                onMouseEnter={() => hudHover.set(true)}
                onMouseLeave={() => hudHover.set(false)}
                style={{
                  width: 24,
                  height: 24,
                  borderRadius: pillR,
                  alignItems: "center",
                  justifyContent: "center",
                  flexShrink: 0,
                  backgroundColor: hudHover() || app.transparent ? pal.pillActiveBg : pal.pillBg,
                }}
              >
                <Image src={hudIcon} style={{ width: 13, height: 13 }} />
              </View>
            </View>

            {/* Body Content — Unified Overview (exact pixel budget = bodyH) */}
            {isExpanded ? (
              <View style={{ height: bodyH, width: "100%", flexDirection: "row", gap: 10, alignItems: "stretch" }}>
                <View style={{ width: leftColW, height: bodyH, flexDirection: "column", justifyContent: "space-between", gap: bodyGap }}>
                  {heroMetricsRow}
                  {renderSparkCard(
                    chartHeading,
                    `${snap.cpuPct}%`,
                    cpuCol,
                    overviewCpuSpark,
                    overviewChartCardH,
                    overviewSparkW,
                    overviewSparkH,
                  )}
                </View>
                <View style={{ flex: 1, height: bodyH, flexDirection: "column", justifyContent: "space-between", gap: bodyGap }}>
                  {renderCoreMatrix(snap, pal, app, expCoreCols, expCoreRowH)}
                  {renderMemBreakdown(snap, pal, app, expMemCardH)}
                </View>
              </View>
            ) : (
              <View style={{ height: bodyH, width: "100%", flexDirection: "column", justifyContent: "space-between", gap: bodyGap }}>
                {heroMetricsRow}
                {renderSparkCard(
                  chartHeading,
                  `${snap.cpuPct}%`,
                  cpuCol,
                  overviewCpuSpark,
                  overviewChartCardH,
                  overviewSparkW,
                  overviewSparkH,
                )}
              </View>
            )}

            {/* Telemetry Footer Strip (fixed 20px, borderless) */}
            <View
              style={{
                height: footerH,
                flexDirection: "row",
                alignItems: "center",
                justifyContent: "space-between",
              }}
            >
              <View style={{ flexDirection: "row", alignItems: "center", gap: 9 }}>
                <View style={{ flexDirection: "row", alignItems: "center", gap: 4 }}>
                  <View
                    style={{
                      width: 6,
                      height: 6,
                      borderRadius: app.isPixel ? 0 : 3,
                      backgroundColor: tCol,
                    }}
                  />
                  <Text style={{ fontSize: 10, fontWeight: "600", color: pal.textPrimary, lineHeight: 14 }}>
                    {snap.tempC !== null ? `${snap.tempC.toFixed(1)}°C` : "温控 —"}
                  </Text>
                </View>

                <Text style={{ fontSize: 10, fontWeight: "500", color: pal.textSecondary, lineHeight: 14 }}>
                  {snap.fps > 0 ? `${snap.fps} FPS` : `${snap.taskCount} 任务`}
                </Text>

                {w >= 336 && snap.armMHz > 0 ? (
                  <Text style={{ fontSize: 10, fontWeight: "500", color: pal.textMuted, lineHeight: 14 }}>
                    {`${snap.armMHz} MHz`}
                  </Text>
                ) : null}
              </View>

              <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
                <Text style={{ fontSize: 10, fontWeight: "500", color: pal.textMuted, lineHeight: 14 }}>
                  {`${snap.procCount} 进程`}
                </Text>
                <Text style={{ fontSize: 10, fontWeight: "600", color: pal.textSecondary, lineHeight: 14 }}>
                  {`运行 ${formatUptimeShort(snap.uptimeSec)}`}
                </Text>
              </View>
            </View>
          </View>
        );
      }}
    </View>
  );
}

export const SysMonCard = SysMonWidget;
export default SysMonWidget;

function StandaloneSysMonWidget() {
  let placed = false;
  let curW = DEFAULT_W;
  let curH = DEFAULT_H;

  const offResized = host.on("ewok.window.resized", (ev: unknown) => {
    const obj = ev as { width?: number; height?: number } | null;
    if (obj && typeof obj.width === "number" && obj.width > 0) curW = Math.round(obj.width);
    if (obj && typeof obj.height === "number" && obj.height > 0) curH = Math.round(obj.height);
  });

  const placeForDisplay = (raw: unknown) => {
    const obj = raw as {
      width?: number;
      height?: number;
      display?: { width?: number; height?: number };
    } | null;
    const d = obj?.display ?? obj;
    if (!d || typeof d.width !== "number" || typeof d.height !== "number") return;
    if (placed) return;
    placed = true;
    if (d.width < 640) {
      const targetW = Math.min(curW, Math.max(MIN_W, d.width - 28));
      const x = Math.max(12, Math.round((d.width - targetW) / 2));
      const y = Math.max(140, Math.round(d.height * 0.22));
      Window.get("sysmon-widget")?.setBounds({
        origin: { x, y },
        size: { width: targetW, height: curH },
      });
    } else {
      const x = Math.min(268, Math.max(24, d.width - curW - 36));
      Window.get("sysmon-widget")?.setBounds({
        origin: { x, y: 48 },
        size: { width: curW, height: curH },
      });
    }
  };
  const offConn = host.on("ewok.connected", placeForDisplay);
  const offDisp = host.on("ewok.display.changed", placeForDisplay);
  void host.call("ewok.display.info", {}).then(placeForDisplay).catch(() => {});
  cleanup(() => {
    offResized();
    offConn();
    offDisp();
  });

  return (
    <Window
      id="sysmon-widget"
      title="系统监控"
      level="desktopIcon"
      frame="none"
      transparent={true}
      resizable={true}
      minSize={{ width: MIN_W, height: MIN_H }}
      maxSize={{ width: 640, height: 480 }}
      defaultPosition={{ x: 268, y: 48 }}
      defaultSize={{ width: DEFAULT_W, height: DEFAULT_H }}
    >
      <SysMonWidget />
    </Window>
  );
}

mountIfRoot("os.widget.SysMon", () => <StandaloneSysMonWidget />);
