// The shell's geometry & live theme tokens (backed by unified ./shared/theme).

import { getResolvedTheme, glassTintById, resolveTokens } from "../../shared/theme";
import { wallpaperById } from "../../shared/wallpapers";
import type { ShellPrefs } from "./DesktopShellService";

export const theme = {
  font: {
    /** Average advance of the UI font (Sarasa Mono SC: half its size), for
     * sizing windows that do not follow their content. */
    charWidth: 0.55,
  },
  menuBar: {
    height: 28,
    padX: 12,
    gap: 2,
    fontSize: 13,
    background: "#14161ACC",
    border: "#FFFFFF1A",
    text: "#FFFFFF",
    titlePadX: 9,
    titleRadius: 5,
    titleOpen: "#FFFFFF33",
    glyph: 15,
  },
  menu: {
    minWidth: 200,
    padding: 5,
    radius: 8,
    background: "#252528F5",
    border: "#FFFFFF2E",
    separator: "#FFFFFF24",
    separatorHeight: 9,
    itemHeight: 26,
    itemPadX: 10,
    itemRadius: 5,
    checkWidth: 18,
    fontSize: 13,
    charWidth: 13 * 0.56,
    text: "#FFFFFF",
    shortcut: "#FFFFFF8C",
    disabled: "#FFFFFF52",
  },
  dock: {
    icon: 48,
    gap: 8,
    padX: 12,
    padY: 11,
    /** Vertical offset for the absolute-positioned running dot under icons. */
    dotRow: 0,
    dot: 4,
    radius: 18,
    marginBottom: 16,
    /** Gap between Dock top edge and hover tooltip window. */
    tooltipGap: 6,
    background: "rgba(255,255,255,0.14)",
    border: "rgba(255,255,255,0.22)",
    separator: "rgba(255,255,255,0.26)",
    dotColor: "#FFFFFFD9",
  },
  desktop: {
    title: 44,
    subtitle: 15,
    text: "#FFFFFF",
    subtle: "#FFFFFFB3",
  },
} as const;

function withAlpha(hex: string, aa: string): string {
  const clean = hex.startsWith("#") ? hex.slice(1) : hex;
  return clean.length === 6 ? `#${clean}${aa}` : hex;
}

export function themeDisplayName(id: string): string {
  const cachedLabel = getResolvedTheme(id)?.meta?.label;
  if (cachedLabel) return cachedLabel;
  switch (id) {
    case "macos":
      return "macOS";
    case "win11":
      return "Windows 11";
    default:
      return id || "macOS";
  }
}

export interface MenuBarPalette {
  visible: boolean;
  isLight: boolean;
  isGlass: boolean;
  isPixel: boolean;
  bg: string;
  border: string;
  text: string;
  titleOpen: string;
  titleHover: string;
  backdropStyle: "acrylic" | "blur" | "none";
  backdropRadius: number;
  backdropTint: string;
}

export function resolveEffectiveWallpaper(p: ShellPrefs): string {
  if (p.wallpaperPreset && p.wallpaperPreset.length > 0) return p.wallpaperPreset;
  const shellWp = getResolvedTheme(p.theme, p.style, p.glassMode)?.shell?.wallpaper;
  if (shellWp && shellWp.length > 0) return shellWp;
  if (p.theme === "win11") return "win11-bloom";
  return "starwars";
}

export function shouldShowDesktopTitle(p: ShellPrefs): boolean {
  return Boolean(p.showDesktopTitle);
}

export function resolveMenuBarTheme(p: ShellPrefs): MenuBarPalette {
  const tok = resolveTokens(p);
  const resolved = getResolvedTheme(p.theme, p.style, p.glassMode);
  const mbStyle = resolved?.shell?.menuBarStyle;
  const visible = mbStyle === "none" ? false : p.theme === "win11" ? false : true;
  if (tok["--is-pixel"]) {
    return {
      visible,
      isLight: false,
      isGlass: false,
      isPixel: true,
      bg: "transparent",
      border: "transparent",
      text: "#4DFF78",
      titleOpen: "#00FF4130",
      titleHover: "#00FF411A",
      backdropStyle: "none",
      backdropRadius: 0,
      backdropTint: "0x00000000",
    };
  }
  const accent = tok["--color-accent"];
  const isLightWallpaper = wallpaperById(resolveEffectiveWallpaper(p))?.isLight === true;
  const forceDarkInk = p.menuBarStyle === "light";
  const forceLightInk = p.menuBarStyle === "dark";
  // Transparent, borderless macOS menu bar: ink contrast follows the wallpaper
  // behind y=0..40 so text and status glyphs stay crisp under every style.
  const isLight = forceDarkInk || (!forceLightInk && isLightWallpaper);

  if (isLight) {
    return {
      visible,
      isLight: true,
      isGlass: false,
      isPixel: false,
      bg: "transparent",
      border: "transparent",
      text: "#1D1D1F",
      titleOpen: withAlpha(accent, "2E"),
      titleHover: "#00000014",
      backdropStyle: "none",
      backdropRadius: 0,
      backdropTint: "0x00000000",
    };
  }
  return {
    visible,
    isLight: false,
    isGlass: false,
    isPixel: false,
    bg: "transparent",
    border: "transparent",
    text: "#F8FAFC",
    titleOpen: withAlpha(accent, "44"),
    titleHover: "#FFFFFF20",
    backdropStyle: "none",
    backdropRadius: 0,
    backdropTint: "0x00000000",
  };
}

export interface DockPalette {
  isLight: boolean;
  isGlass: boolean;
  isPixel: boolean;
  isFluent: boolean;
  dockLayout: "floating-pill" | "full-taskbar";
  dockIndicator: "dot" | "pill-bar";
  taskbarStart: boolean;
  taskbarTray: boolean;
  dockRadius: number;
  dockMarginBottom: number;
  bg: string;
  border: string;
  separator: string;
  dotColor: string;
  dockDotActive: string;
  iconHover: string;
  tooltipBg: string;
  tooltipBorder: string;
  tooltipText: string;
  miniBg: string;
  miniBgHover: string;
  miniTitleBg: string;
  miniBorder: string;
  miniBorderHover: string;
  miniDivider: string;
  miniLine1: string;
  miniLine2: string;
  backdropStyle: "acrylic" | "blur" | "none";
  backdropRadius: number;
  backdropTint: string;
}

function dockGlassBackdropTint(
  p: ShellPrefs,
  isLight: boolean,
  darkAlphaHex: string,
  lightAlphaHex: string,
): string {
  const gt = glassTintById(p.glassTint);
  const src = isLight ? gt.argbLight : gt.argb;
  const rgb = src.replace(/^0x/i, "").slice(-6);
  if (p.glassTint === "clear") {
    return `0x${isLight ? "1C" : "14"}${rgb}`;
  }
  return `0x${isLight ? lightAlphaHex : darkAlphaHex}${rgb}`;
}

export function resolveDockTheme(p: ShellPrefs): DockPalette {
  const tok = resolveTokens(p);
  const resolved = getResolvedTheme(p.theme, p.style, p.glassMode);
  const shell = resolved?.shell;
  const dockLayout: "floating-pill" | "full-taskbar" =
    shell?.dockStyle === "full-taskbar" || p.theme === "win11"
      ? "full-taskbar"
      : "floating-pill";
  const dockIndicator: "dot" | "pill-bar" =
    shell?.dockIndicator === "pill-bar" || p.theme === "win11"
      ? "pill-bar"
      : "dot";
  const isFluent = tok["--ui-style"] === "fluent" || p.theme === "win11";
  const taskbarStart =
    shell?.taskbarStart === true || (dockLayout === "full-taskbar" && p.theme === "win11");
  const taskbarTray =
    shell?.taskbarTray === true || (dockLayout === "full-taskbar" && p.theme === "win11");
  const dockRadius =
    dockLayout === "full-taskbar"
      ? 0
      : typeof shell?.dockRadius === "number" && shell.dockRadius >= 0
        ? shell.dockRadius
        : theme.dock.radius;
  const dockMarginBottom = dockLayout === "full-taskbar" ? 0 : theme.dock.marginBottom;
  const baseGeo = {
    isFluent,
    dockLayout,
    dockIndicator,
    taskbarStart,
    taskbarTray,
    dockRadius,
    dockMarginBottom,
  };

  if (tok["--is-pixel"]) {
    return {
      ...baseGeo,
      isLight: false,
      isGlass: false,
      isPixel: true,
      bg: "#031208D9",
      border: "#00FF4155",
      separator: "#00FF4138",
      dotColor: "#00FF41",
      dockDotActive: "#00FF41",
      iconHover: "#00FF4122",
      tooltipBg: "#041409F2",
      tooltipBorder: "#00FF4166",
      tooltipText: "#4DFF78",
      miniBg: "#041409E8",
      miniBgHover: "#082612F5",
      miniTitleBg: "#061D0D",
      miniBorder: "#00FF4148",
      miniBorderHover: "#00FF4199",
      miniDivider: "#00FF4133",
      miniLine1: "#00FF414D",
      miniLine2: "#00FF4126",
      backdropStyle: "none",
      backdropRadius: 0,
      backdropTint: "0x00000000",
    };
  }

  const forceLight = p.dockStyle === "light";
  const forceDark = p.dockStyle === "dark";
  const isLight = forceLight || (!forceDark && tok["--is-light"]);
  const isGlass = !forceLight && !forceDark && tok["--is-glass"];
  const accent = tok["--color-accent"];

  // Full-width taskbar (Windows 11 and custom full-taskbar themes)
  if (dockLayout === "full-taskbar") {
    const bg = isGlass
      ? !forceLight && !forceDark && shell?.dockBg
        ? shell.dockBg
        : isLight
          ? "#FFFFFF3A"
          : "#0E15242E"
      : !forceLight && !forceDark && shell?.dockBg
        ? shell.dockBg
        : isLight
          ? "#F3F3F3D4"
          : "#1E1E1ED4";
    const border = isGlass
      ? !forceLight && !forceDark && shell?.dockBorder
        ? shell.dockBorder
        : isLight
          ? "#FFFFFFD8"
          : "#FFFFFF3A"
      : !forceLight && !forceDark && shell?.dockBorder
        ? shell.dockBorder
        : isLight
          ? "#00000018"
          : "#FFFFFF1A";
    const dotColor =
      !forceLight && !forceDark && shell?.dockDot
        ? shell.dockDot
        : isLight
          ? "#1A1A1A88"
          : "#FFFFFF9E";
    const dockDotActive =
      !forceLight && !forceDark && shell?.dockDotActive ? shell.dockDotActive : accent;
    const glassRadius = Math.max(22, tok["--backdrop-radius"] || 18);
    return {
      ...baseGeo,
      isLight,
      isGlass,
      isPixel: false,
      bg,
      border,
      separator: isLight ? "#0000001C" : "#FFFFFF20",
      dotColor,
      dockDotActive,
      iconHover: isLight ? "#0000000F" : "#FFFFFF16",
      tooltipBg: isLight ? "#FFFFFFF5" : "#2B2B2BF5",
      tooltipBorder: isLight ? "#0000001E" : "#FFFFFF24",
      tooltipText: isLight ? "#1A1A1A" : "#FFFFFF",
      miniBg: isLight ? "#F9F9F9F0" : "#252525EE",
      miniBgHover: isLight ? "#FFFFFFFA" : "#303030F8",
      miniTitleBg: isLight ? "#ECECEC" : "#202020",
      miniBorder: isLight ? "#00000022" : "#FFFFFF24",
      miniBorderHover: withAlpha(accent, "99"),
      miniDivider: isLight ? "#00000014" : "#FFFFFF18",
      miniLine1: isLight ? "#0000002E" : "#FFFFFF2E",
      miniLine2: isLight ? "#0000001A" : "#FFFFFF1A",
      backdropStyle: isGlass ? tok["--backdrop-style"] : "acrylic",
      backdropRadius: isGlass ? glassRadius : 18,
      backdropTint: isGlass
        ? dockGlassBackdropTint(p, isLight, "3A", "3C")
        : isLight
          ? "0x44F3F3F3"
          : "0x4A1C1C1C",
    };
  }

  // Floating-pill Dock (macOS and custom floating-pill themes)
  if (isGlass && isLight) {
    const glassRadius = Math.max(22, tok["--backdrop-radius"] || 18);
    return {
      ...baseGeo,
      isLight: true,
      isGlass: true,
      isPixel: false,
      bg: shell?.dockBg || "#FFFFFF34",
      border: shell?.dockBorder || "#FFFFFFCC",
      separator: "#00000024",
      dotColor: "#1D1D1FCC",
      dockDotActive: accent,
      iconHover: "#00000012",
      tooltipBg: "#FFFFFFE8",
      tooltipBorder: "#00000020",
      tooltipText: "#1D1D1F",
      miniBg: "#F4F6FAE0",
      miniBgHover: "#FFFFFFF5",
      miniTitleBg: "#E6E9F0E0",
      miniBorder: "#00000026",
      miniBorderHover: "#00000048",
      miniDivider: "#00000016",
      miniLine1: "#0000002E",
      miniLine2: "#0000001A",
      backdropStyle: tok["--backdrop-style"],
      backdropRadius: glassRadius,
      backdropTint: dockGlassBackdropTint(p, true, "34", "36"),
    };
  }

  if (isGlass) {
    const glassRadius = Math.max(22, tok["--backdrop-radius"] || 18);
    return {
      ...baseGeo,
      isLight: false,
      isGlass: true,
      isPixel: false,
      bg: shell?.dockBg || "#10182B2A",
      border: shell?.dockBorder || "#FFFFFF4A",
      separator: "#FFFFFF38",
      dotColor: "#F8FAFC",
      dockDotActive: accent,
      iconHover: "#FFFFFF24",
      tooltipBg: "#0D1322DE",
      tooltipBorder: "#FFFFFF34",
      tooltipText: "#F8FAFC",
      miniBg: "#121A2CCC",
      miniBgHover: "#1B2640E8",
      miniTitleBg: "#1C263CD8",
      miniBorder: "#FFFFFF38",
      miniBorderHover: "#FFFFFF72",
      miniDivider: "#FFFFFF20",
      miniLine1: "#FFFFFF34",
      miniLine2: "#FFFFFF1E",
      backdropStyle: tok["--backdrop-style"],
      backdropRadius: glassRadius,
      backdropTint: dockGlassBackdropTint(p, false, "34", "36"),
    };
  }

  if (isLight) {
    return {
      ...baseGeo,
      isLight: true,
      isGlass: false,
      isPixel: false,
      bg: !forceLight && shell?.dockBg ? shell.dockBg : "#F4F6FAA8",
      border: !forceLight && shell?.dockBorder ? shell.dockBorder : "#FFFFFFB8",
      separator: "#00000024",
      dotColor: "#1D1D1FCC",
      dockDotActive: accent,
      iconHover: "#00000012",
      tooltipBg: "#FFFFFFF2",
      tooltipBorder: "#00000020",
      tooltipText: "#1D1D1F",
      miniBg: "#F4F6FAEE",
      miniBgHover: "#FFFFFFFA",
      miniTitleBg: "#E6E9F0",
      miniBorder: "#00000026",
      miniBorderHover: "#00000048",
      miniDivider: "#00000016",
      miniLine1: "#0000002E",
      miniLine2: "#0000001A",
      backdropStyle: "acrylic",
      backdropRadius: 18,
      backdropTint: "0x40F4F6FA",
    };
  }

  return {
    ...baseGeo,
    isLight: false,
    isGlass: false,
    isPixel: false,
    bg: !forceDark && shell?.dockBg ? shell.dockBg : "#15171DB8",
    border: !forceDark && shell?.dockBorder ? shell.dockBorder : "#FFFFFF26",
    separator: "rgba(255,255,255,0.26)",
    dotColor: "#FFFFFFD9",
    dockDotActive: accent,
    iconHover: "#FFFFFF1C",
    tooltipBg: "#181A20EB",
    tooltipBorder: "#FFFFFF2A",
    tooltipText: "#FFFFFF",
    miniBg: "#1E222CEB",
    miniBgHover: "#2A2F3BF5",
    miniTitleBg: "#2C313E",
    miniBorder: "#FFFFFF33",
    miniBorderHover: "#FFFFFF66",
    miniDivider: "#FFFFFF18",
    miniLine1: "#FFFFFF2A",
    miniLine2: "#FFFFFF18",
    backdropStyle: "acrylic",
    backdropRadius: 18,
    backdropTint: "0x4412151E",
  };
}

export interface MenuPalette {
  isLight: boolean;
  isGlass: boolean;
  isPixel: boolean;
  bg: string;
  border: string;
  separator: string;
  text: string;
  shortcut: string;
  disabled: string;
  hoverBg: string;
  hoverText: string;
  hoverShortcut: string;
  backdropStyle: "acrylic" | "blur" | "none";
  backdropRadius: number;
  backdropTint: string;
}

export function resolveMenuTheme(p: ShellPrefs): MenuPalette {
  const tok = resolveTokens(p);
  if (tok["--is-pixel"]) {
    return {
      isLight: false,
      isGlass: false,
      isPixel: true,
      bg: "#041409F5",
      border: "#00FF4166",
      separator: "#00FF4133",
      text: "#4DFF78",
      shortcut: "#1FD44E",
      disabled: "#0D6625",
      hoverBg: "#00FF41",
      hoverText: "#020A04",
      hoverShortcut: "#020A04CC",
      backdropStyle: "none",
      backdropRadius: 0,
      backdropTint: "0x00000000",
    };
  }
  const accent = tok["--color-accent"];
  if (tok["--is-glass"]) {
    const isLight = tok["--is-light"];
    const gt = glassTintById(p.glassTint);
    return {
      isLight,
      isGlass: true,
      isPixel: false,
      bg: isLight ? gt.shellBgLight : gt.shellBg,
      border: isLight ? "#00000024" : "#FFFFFF34",
      separator: isLight ? "#00000018" : "#FFFFFF24",
      text: isLight ? "#1A1C20" : "#F8FAFC",
      shortcut: isLight ? "#4B505B" : "#CBD5E1B8",
      disabled: isLight ? "#9BA1AE" : "#94A3B870",
      hoverBg: accent,
      hoverText: tok["--text-on-accent"],
      hoverShortcut: withAlpha(tok["--text-on-accent"], "CC"),
      backdropStyle: tok["--backdrop-style"],
      backdropRadius: tok["--backdrop-radius"],
      backdropTint: tok["--backdrop-tint"],
    };
  }
  return {
    isLight: tok["--is-light"],
    isGlass: false,
    isPixel: false,
    bg: withAlpha(tok["--bg-card"], "F5"),
    border: tok["--border-control"],
    separator: tok["--border-hairline"],
    text: tok["--text-primary"],
    shortcut: tok["--text-secondary"],
    disabled: tok["--text-disabled"],
    hoverBg: accent,
    hoverText: tok["--text-on-accent"],
    hoverShortcut: withAlpha(tok["--text-on-accent"], "CC"),
    backdropStyle: "none",
    backdropRadius: 0,
    backdropTint: "0x00000000",
  };
}
