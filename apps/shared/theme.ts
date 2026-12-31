// EwokOS Unified CSS Token Theme System (Single Source of Truth)
//
// Two-tier layered architecture:
//   - Theme (`macos`, `win11`, or custom user theme): structural identity
//     (window chrome, caption buttons, dock/taskbar, corner radii, typography).
//   - Style (`dark`, `light`, `glass`, `ar`): surface & optical appearance,
//     supported by EVERY theme (plus `glassMode: "dark" | "light"` for Glass).
//
// Shared across every NSH app via `./shared/theme`.
// Window chrome tokens (--win-radius, --win-titlebar-h, --win-border-w,
// --win-pad-x, --traffic-size) match `etc/desk/themes/*.json` and `deskd` 1:1.

import { cleanup, host, signal } from "nsh";

export type ThemeId = "macos" | "win11" | (string & {});

/** Open style identifier owned & declared by each theme's `styles` table. */
export type StyleId = string;
export type GlassMode = "dark" | "light";

export interface StyleCatalogEntry {
  readonly id: StyleId;
  readonly label: string;
  readonly sub: string;
  readonly colorScheme: "dark" | "light";
  readonly glass: boolean;
  readonly pixel: boolean;
  readonly hasLightMode?: boolean;
  readonly chrome?: string;
  readonly body?: string;
  readonly accent?: string;
}

/** Fallback style descriptors for built-in themes before async `theme.list` completes. */
export const BUILTIN_MACOS_STYLES: readonly StyleCatalogEntry[] = [
  { id: "dark", label: "Dark", sub: "Opaque Dark", colorScheme: "dark", glass: false, pixel: false, hasLightMode: false, chrome: "#212126", body: "#161619", accent: "#0A84FF" },
  { id: "light", label: "Light", sub: "Opaque Light", colorScheme: "light", glass: false, pixel: false, hasLightMode: false, chrome: "#E9EBF0", body: "#F2F3F7", accent: "#007AFF" },
  { id: "glass", label: "Glass", sub: "Frosted Acrylic", colorScheme: "dark", glass: true, pixel: false, hasLightMode: true, chrome: "#1A2B48", body: "#0F1D33", accent: "#38BDF8" },
  { id: "ar", label: "AR HUD", sub: "Optical Mono", colorScheme: "dark", glass: false, pixel: true, hasLightMode: false, chrome: "#041409", body: "#020804", accent: "#00FF41" },
] as const;

export const BUILTIN_WIN11_STYLES: readonly StyleCatalogEntry[] = [
  { id: "dark", label: "Dark", sub: "Opaque Dark", colorScheme: "dark", glass: false, pixel: false, hasLightMode: false, chrome: "#202020", body: "#202020", accent: "#60CDFF" },
  { id: "light", label: "Light", sub: "Opaque Light", colorScheme: "light", glass: false, pixel: false, hasLightMode: false, chrome: "#F3F3F3", body: "#F3F3F3", accent: "#0067C0" },
  { id: "glass", label: "Glass", sub: "Frosted Acrylic", colorScheme: "dark", glass: true, pixel: false, hasLightMode: true, chrome: "#1C1C1C", body: "#141820", accent: "#60CDFF" },
  { id: "ar", label: "AR HUD", sub: "Optical Mono", colorScheme: "dark", glass: false, pixel: true, hasLightMode: false, chrome: "#041409", body: "#020804", accent: "#00FF41" },
] as const;

export function normalizeStyle(raw?: string | null): StyleId {
  if (typeof raw === "string") {
    const trimmed = raw.trim();
    if (trimmed.length > 0) return trimmed;
  }
  return "dark";
}

export function normalizeGlassMode(raw?: string | null): GlassMode {
  return raw === "light" ? "light" : "dark";
}

export interface ThemeCatalogEntry {
  readonly id: string;
  readonly label: string;
  readonly sub: string;
  readonly author?: string;
  readonly version?: string;
  readonly order?: number;
  readonly builtin?: boolean;
  readonly removable?: boolean;
  readonly colorScheme?: "dark" | "light";
  readonly chrome: string;
  readonly body: string;
  readonly accent: string;
  readonly glass: boolean;
  readonly pixel: boolean;
  readonly btnSide?: "left" | "right";
  readonly btnStyle?: "traffic-light" | "caption" | "pill";
  readonly dockStyle?: "floating-pill" | "full-taskbar";
  readonly allowAccentOverride?: boolean;
  readonly extends?: string | null;
  readonly styles?: readonly StyleCatalogEntry[];
}

export interface ThemeChromeSpec {
  readonly btnSide: "left" | "right";
  readonly btnOrder: string;
  readonly btnStyle: "traffic-light" | "caption" | "pill";
  readonly titleAlign: "center" | "left";
  readonly titlebarHeight: number;
  readonly windowRadius: number;
  readonly widgetRadius?: number;
}

export interface ThemeShellSpec {
  readonly dockStyle: "floating-pill" | "full-taskbar";
  readonly dockAlign: "center" | "left";
  readonly dockIndicator: "dot" | "pill-bar";
  readonly dockBg: string;
  readonly dockBorder: string;
  readonly dockRadius: number;
  readonly dockDot: string;
  readonly dockDotActive: string;
  readonly menuBarStyle: "transparent" | "solid" | "none";
  readonly menuBarBg: string;
  readonly menuBarBorder: string;
  readonly taskbarStart?: boolean;
  readonly taskbarTray?: boolean;
  readonly wallpaper?: string;
  readonly desktopTitle?: "auto" | "hidden";
}

export interface ResolvedThemePayload {
  readonly theme: string;
  readonly style?: StyleId;
  readonly glassMode?: GlassMode;
  readonly styles?: readonly StyleCatalogEntry[];
  readonly tokens: ThemeTokens;
  readonly chrome?: ThemeChromeSpec;
  readonly shell?: ThemeShellSpec;
  readonly meta?: ThemeCatalogEntry;
}

export type GlassStyle = "acrylic" | "blur";
export type GlassTintId = "obsidian" | "glacier" | "aurora" | "nebula" | "clear";

export interface ThemePrefs {
  theme: string;
  style: StyleId;
  glassMode: GlassMode;
  accent: string;
  arTint?: string;
  glassStyle: GlassStyle;
  glassRadius: number;
  glassTint: GlassTintId;
}

export const DEFAULT_AR_TINT = "#00FF00";

export interface ArTintSpec {
  readonly id: string;
  readonly label: string;
  readonly sub: string;
}

export const AR_TINTS: readonly ArTintSpec[] = [
  { id: "#00FF00", label: "Green", sub: "525 nm · Default" },
  { id: "#FFB000", label: "Amber", sub: "590 nm · Tactical" },
  { id: "#00E5FF", label: "Cyan", sub: "490 nm · Ice HUD" },
  { id: "#3B82FF", label: "Blue", sub: "465 nm · Cobalt" },
  { id: "#FF3B30", label: "Crimson", sub: "635 nm · Night Ops" },
  { id: "#D946EF", label: "Violet", sub: "420 nm · UV Synth" },
  { id: "#F0F6FF", label: "White", sub: "Neutral · Mono" },
] as const;

export function normalizeHexColor(raw: string): string | null {
  const s = raw.trim().replace(/^#/, "");
  if (/^[0-9a-fA-F]{3}$/.test(s)) {
    const r = s[0] + s[0];
    const g = s[1] + s[1];
    const b = s[2] + s[2];
    return `#${(r + g + b).toUpperCase()}`;
  }
  if (/^[0-9a-fA-F]{6}$/.test(s)) {
    return `#${s.toUpperCase()}`;
  }
  return null;
}

export interface GlassTintSpec {
  readonly id: GlassTintId;
  readonly label: string;
  readonly argb: string;
  readonly argbLight: string;
  readonly swatch: string;
  readonly shellBg: string;
  readonly shellBgLight: string;
}

export const GLASS_TINTS: readonly GlassTintSpec[] = [
  {
    id: "obsidian",
    label: "Obsidian",
    argb: "0x580B101B",
    argbLight: "0x5CEEF3FA",
    swatch: "#162033",
    shellBg: "#0B101B24",
    shellBgLight: "#F4F7FC54",
  },
  {
    id: "glacier",
    label: "Glacier",
    argb: "0x4C122A44",
    argbLight: "0x54E4F0FF",
    swatch: "#2563EB",
    shellBg: "#0E223A20",
    shellBgLight: "#EAF3FF4E",
  },
  {
    id: "aurora",
    label: "Aurora",
    argb: "0x4C102E2B",
    argbLight: "0x54E4F8F2",
    swatch: "#10B981",
    shellBg: "#0B242120",
    shellBgLight: "#EAFBF54E",
  },
  {
    id: "nebula",
    label: "Nebula",
    argb: "0x5423123A",
    argbLight: "0x54F1EAFF",
    swatch: "#8B5CF6",
    shellBg: "#1E103224",
    shellBgLight: "#F5F0FF4E",
  },
  {
    id: "clear",
    label: "Clear",
    argb: "0x180F172A",
    argbLight: "0x24FFFFFF",
    swatch: "#64748B",
    shellBg: "#0B101B12",
    shellBgLight: "#FFFFFF34",
  },
] as const;

export const THEME_LIST: readonly ThemeCatalogEntry[] = [
  {
    id: "macos",
    label: "macOS",
    sub: "Aqua · Dock",
    builtin: true,
    removable: false,
    colorScheme: "dark",
    chrome: "#24272E",
    body: "#16171B",
    accent: "#0A84FF",
    glass: false,
    pixel: false,
    btnSide: "left",
    btnStyle: "traffic-light",
    dockStyle: "floating-pill",
    allowAccentOverride: true,
    styles: BUILTIN_MACOS_STYLES,
  },
  {
    id: "win11",
    label: "Windows 11",
    sub: "Fluent · Taskbar",
    builtin: true,
    removable: false,
    colorScheme: "dark",
    chrome: "#202020",
    body: "#1C1C1C",
    accent: "#60CDFF",
    glass: false,
    pixel: false,
    btnSide: "right",
    btnStyle: "caption",
    dockStyle: "full-taskbar",
    allowAccentOverride: true,
    styles: BUILTIN_WIN11_STYLES,
  },
] as const;

export const ACCENT_LIST = [
  { id: "#0a84ff", label: "Blue" },
  { id: "#af52de", label: "Purple" },
  { id: "#fa2d55", label: "Pink" },
  { id: "#ff9f0a", label: "Orange" },
  { id: "#30d158", label: "Green" },
  { id: "#5ac8fa", label: "Teal" },
] as const;

export const DEFAULT_THEME_PREFS: ThemePrefs = {
  theme: "macos",
  style: "dark",
  glassMode: "dark",
  accent: "#0a84ff",
  arTint: DEFAULT_AR_TINT,
  glassStyle: "acrylic",
  glassRadius: 12,
  glassTint: "obsidian",
};

// Shared window geometry metrics in logical points (mirrors etc/desk/themes/*.json)
export const WIN_METRICS = {
  "--win-radius": 10,
  "--win-titlebar-h": 28,
  "--win-border-w": 1,
  "--win-pad-x": 16,
  "--win-pad-y": 14,
  "--traffic-size": 12,
  "--traffic-gap": 8,
  "--radius-card": 10,
  "--radius-widget": 22,
  "--radius-control": 8,
  "--radius-pill": 10,
} as const;

export const WIN11_METRICS = {
  ...WIN_METRICS,
  "--win-radius": 8,
  "--win-titlebar-h": 32,
  "--radius-card": 6,
  "--radius-widget": 8,
  "--radius-control": 4,
  "--radius-pill": 4,
} as const;

export interface ThemeTokens {
  readonly "--is-light": boolean;
  readonly "--is-glass": boolean;
  readonly "--is-pixel": boolean;
  readonly "--ui-style"?: "macos" | "fluent";
  // Geometry & spacing tokens
  readonly "--win-radius": number;
  readonly "--win-titlebar-h": number;
  readonly "--win-border-w": number;
  readonly "--win-pad-x": number;
  readonly "--win-pad-y": number;
  readonly "--traffic-size": number;
  readonly "--traffic-gap": number;
  readonly "--radius-card": number;
  readonly "--radius-widget": number;
  readonly "--radius-control": number;
  readonly "--radius-pill": number;
  // Surface tokens
  readonly "--bg-window": string;
  readonly "--bg-titlebar": string;
  readonly "--bg-sidebar": string;
  readonly "--bg-inspector": string;
  readonly "--bg-card": string;
  readonly "--bg-surface": string;
  readonly "--bg-control": string;
  readonly "--bg-control-hover": string;
  readonly "--bg-control-active": string;
  readonly "--bg-field": string;
  readonly "--bg-zebra": string;
  readonly "--bg-hover": string;
  readonly "--bg-active": string;
  readonly "--bg-stage": string;
  // Border tokens
  readonly "--border-outer": string;
  readonly "--border-inner": string;
  readonly "--border-hairline": string;
  readonly "--border-control": string;
  // Typography tokens
  readonly "--text-primary": string;
  readonly "--text-secondary": string;
  readonly "--text-muted": string;
  readonly "--text-disabled": string;
  readonly "--text-on-accent": string;
  // Semantic accent & status tokens
  readonly "--color-accent": string;
  readonly "--color-accent-soft": string;
  readonly "--color-success": string;
  readonly "--color-success-soft": string;
  readonly "--color-warning": string;
  readonly "--color-warning-soft": string;
  readonly "--color-danger": string;
  readonly "--color-danger-soft": string;
  readonly "--color-icon": string;
  // Compositor backdrop tokens (Desk Protocol v1.2 WIN_SET_BACKDROP)
  readonly "--backdrop-style": "acrylic" | "blur" | "none";
  readonly "--backdrop-radius": number;
  readonly "--backdrop-tint": string;
}

const resolvedThemeCache = new Map<string, ResolvedThemePayload>();
const latestByTheme = new Map<string, ResolvedThemePayload>();
const themeCacheVersion = signal<number>(0);

function themeCacheKey(id: string, style?: StyleId, glassMode?: GlassMode): string {
  const rawSt = typeof style === "string" ? style.trim() : "";
  const isLightAlias = rawSt === "glass-light";
  const st = isLightAlias ? "glass" : rawSt;
  const gm = isLightAlias ? "light" : normalizeGlassMode(glassMode);
  return `${id}::${st}::${gm}`;
}

export function registerResolvedTheme(raw: unknown): ResolvedThemePayload | null {
  if (!raw || typeof raw !== "object") return null;
  const obj = raw as Record<string, unknown>;
  const id = typeof obj.theme === "string" && obj.theme ? obj.theme : "";
  const tokens = obj.tokens as ThemeTokens | undefined;
  if (!id || !tokens || typeof tokens !== "object") return null;
  const style = typeof obj.style === "string" ? obj.style.trim() : "";
  const glassMode = normalizeGlassMode(
    typeof obj.glassMode === "string"
      ? obj.glassMode
      : tokens["--is-light"]
        ? "light"
        : "dark",
  );
  const meta = obj.meta as ThemeCatalogEntry | undefined;
  const styles = Array.isArray(obj.styles)
    ? (obj.styles as StyleCatalogEntry[])
    : Array.isArray(meta?.styles)
      ? meta.styles
      : undefined;
  const payload: ResolvedThemePayload = {
    theme: id,
    style,
    glassMode,
    styles,
    tokens,
    chrome: obj.chrome as ThemeChromeSpec | undefined,
    shell: obj.shell as ThemeShellSpec | undefined,
    meta,
  };
  resolvedThemeCache.set(themeCacheKey(id, style, glassMode), payload);
  latestByTheme.set(id, payload);
  themeCacheVersion.set(themeCacheVersion() + 1);
  return payload;
}

export function getResolvedTheme(
  id: string,
  style?: StyleId,
  glassMode?: GlassMode,
): ResolvedThemePayload | undefined {
  // Read version signal so reactive views re-evaluate when async resolve completes.
  themeCacheVersion();
  if (style !== undefined) {
    return resolvedThemeCache.get(themeCacheKey(id, style, glassMode));
  }
  return latestByTheme.get(id);
}

export function evictResolvedTheme(id: string): void {
  let removed = latestByTheme.delete(id);
  for (const k of Array.from(resolvedThemeCache.keys())) {
    if (k.startsWith(`${id}::`)) {
      resolvedThemeCache.delete(k);
      removed = true;
    }
  }
  if (removed) {
    themeCacheVersion.set(themeCacheVersion() + 1);
  }
}

export async function loadThemeCatalog(): Promise<ThemeCatalogEntry[]> {
  try {
    const res = (await host.call("ewok.theme.list", {})) as {
      ok?: boolean;
      themes?: ThemeCatalogEntry[];
    } | null;
    if (res?.ok && Array.isArray(res.themes) && res.themes.length > 0) {
      return res.themes;
    }
  } catch {}
  return [...THEME_LIST];
}

export async function fetchResolvedTheme(
  id: string,
  prefs?: Partial<ThemePrefs>,
): Promise<ResolvedThemePayload | null> {
  try {
    const reqStyle =
      typeof prefs?.style === "string" ? prefs.style.trim() : DEFAULT_THEME_PREFS.style;
    const reqGlassMode = normalizeGlassMode(prefs?.glassMode);
    const res = (await host.call("ewok.theme.resolve", {
      theme: id,
      ...(reqStyle ? { style: reqStyle } : {}),
      glassMode: reqGlassMode,
      ...(prefs?.accent ? { accent: prefs.accent } : {}),
      ...(prefs?.arTint ? { arTint: prefs.arTint } : {}),
      ...(prefs?.glassStyle ? { glassStyle: prefs.glassStyle } : {}),
      ...(typeof prefs?.glassRadius === "number" ? { glassRadius: prefs.glassRadius } : {}),
      ...(prefs?.glassTint ? { glassTint: prefs.glassTint } : {}),
    })) as unknown;
    const registered = registerResolvedTheme(res);
    // Also alias under the requested `(id, reqStyle, reqGlassMode)` key when the
    // backend fell back to the theme's own default style, preventing refetch loops.
    if (registered && registered.style !== reqStyle) {
      resolvedThemeCache.set(themeCacheKey(id, reqStyle, reqGlassMode), registered);
    }
    return registered;
  } catch {
    return null;
  }
}

export function glassTintById(id?: string): GlassTintSpec {
  return GLASS_TINTS.find((t) => t.id === id) ?? GLASS_TINTS[0];
}

function resolveAccent(theme: string, style: StyleId, isLight: boolean, accent?: string): string {
  // Monochrome AR HUD stays locked to single-wavelength phosphor green
  // (compositor arTint shifts the optical filter color on top).
  if (style === "ar") return "#00FF41";
  if (accent && /^#[0-9a-fA-F]{6}$/.test(accent)) return accent;
  if (theme === "win11") return isLight ? "#0067C0" : "#60CDFF";
  if (style === "glass") return isLight ? "#007AFF" : "#38BDF8";
  return isLight ? "#007AFF" : "#0A84FF";
}

function hexWithAlpha(hex: string, aa: string): string {
  const clean = hex.startsWith("#") ? hex.slice(1) : hex;
  if (clean.length === 6) return `#${clean}${aa}`;
  return hex;
}

function bestTextOnAccent(hex: string): string {
  const clean = hex.startsWith("#") ? hex.slice(1) : hex;
  if (clean.length < 6) return "#FFFFFF";
  const r = parseInt(clean.slice(0, 2), 16) / 255;
  const g = parseInt(clean.slice(2, 4), 16) / 255;
  const b = parseInt(clean.slice(4, 6), 16) / 255;
  const lin = (c: number) => (c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4));
  const lum = 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
  return lum > 0.42 ? "#000000" : "#FFFFFF";
}

export function resolveTokens(prefs: Partial<ThemePrefs>): ThemeTokens {
  const theme = prefs.theme ?? DEFAULT_THEME_PREFS.theme;
  const rawStyle = typeof prefs.style === "string" ? prefs.style.trim() : DEFAULT_THEME_PREFS.style;
  const style = rawStyle === "glass-light" ? "glass" : rawStyle;
  const glassMode = rawStyle === "glass-light" ? "light" : normalizeGlassMode(prefs.glassMode);
  const cached = getResolvedTheme(theme, style, glassMode) ?? getResolvedTheme(theme);
  if (cached?.tokens) {
    const base = cached.tokens;
    const isLight = base["--is-light"];
    const allowAccent =
      !base["--is-pixel"] && cached.meta?.allowAccentOverride !== false;
    const liveAccent =
      allowAccent && prefs.accent && /^#[0-9a-fA-F]{6}$/.test(prefs.accent)
        ? prefs.accent
        : base["--color-accent"];
    const liveAccentSoft = hexWithAlpha(liveAccent, base["--is-pixel"] ? "2B" : "28");

    if (base["--is-glass"]) {
      const gt = prefs.glassTint ? glassTintById(prefs.glassTint) : null;
      const bStyle =
        prefs.glassStyle === "blur"
          ? "blur"
          : prefs.glassStyle === "acrylic"
            ? "acrylic"
            : base["--backdrop-style"];
      const bRad =
        typeof prefs.glassRadius === "number" && prefs.glassRadius >= 4
          ? prefs.glassRadius
          : base["--backdrop-radius"];
      return {
        ...base,
        "--bg-window": gt ? (isLight ? gt.shellBgLight : gt.shellBg) : base["--bg-window"],
        "--bg-active": liveAccentSoft,
        "--color-accent": liveAccent,
        "--color-accent-soft": liveAccentSoft,
        "--text-on-accent": bestTextOnAccent(liveAccent),
        "--backdrop-style": bStyle,
        "--backdrop-radius": bRad,
        "--backdrop-tint": gt ? (isLight ? gt.argbLight : gt.argb) : base["--backdrop-tint"],
      };
    }

    if (liveAccent !== base["--color-accent"]) {
      return {
        ...base,
        "--bg-active": liveAccentSoft,
        "--color-accent": liveAccent,
        "--color-accent-soft": liveAccentSoft,
        "--text-on-accent": bestTextOnAccent(liveAccent),
      };
    }
    return base;
  }

  // Local fallback before async `ewok.theme.resolve` completes
  const isWin11 = theme === "win11";
  const metrics = isWin11 ? WIN11_METRICS : WIN_METRICS;
  const uiStyle: "macos" | "fluent" = isWin11 ? "fluent" : "macos";
  const isLight = style === "light" || (style === "glass" && glassMode === "light");
  const accent = resolveAccent(theme, style, isLight, prefs.accent);
  const accentSoft = hexWithAlpha(accent, style === "ar" ? "2B" : "28");
  const textOnAccent = style === "ar" ? "#020A04" : bestTextOnAccent(accent);

  if (style === "ar") {
    return {
      ...metrics,
      "--radius-widget": 0,
      "--ui-style": uiStyle,
      "--is-light": false,
      "--is-glass": false,
      "--is-pixel": true,
      "--bg-window": "#020804",
      "--bg-titlebar": "#041409",
      "--bg-sidebar": "#030F07",
      "--bg-inspector": "#030D06",
      "--bg-card": "#061A0C",
      "--bg-surface": "#0A2613",
      "--bg-control": "#0E331A",
      "--bg-control-hover": "#144724",
      "--bg-control-active": "#1B5C30",
      "--bg-field": "#041108",
      "--bg-zebra": "#00FF410A",
      "--bg-hover": "#00FF4118",
      "--bg-active": "#00FF412B",
      "--bg-stage": "#010502",
      "--border-outer": "#00FF4180",
      "--border-inner": "#00FF4133",
      "--border-hairline": "#00FF4129",
      "--border-control": "#00FF4152",
      "--text-primary": "#4DFF78",
      "--text-secondary": "#1FD44E",
      "--text-muted": "#108A32",
      "--text-disabled": "#0A4F1E",
      "--text-on-accent": "#020A04",
      "--color-accent": "#00FF41",
      "--color-accent-soft": "#00FF412B",
      "--color-success": "#39FF6A",
      "--color-success-soft": "#00FF4124",
      "--color-warning": "#80FF9E",
      "--color-warning-soft": "#80FF9E22",
      "--color-danger": "#00CC36",
      "--color-danger-soft": "#00CC3624",
      "--color-icon": "#39FF6A",
      "--backdrop-style": "none",
      "--backdrop-radius": 0,
      "--backdrop-tint": "0x00000000",
    };
  }

  if (style === "glass") {
    const gt = glassTintById(prefs.glassTint);
    const bStyle = prefs.glassStyle === "blur" ? "blur" : "acrylic";
    const bRad = typeof prefs.glassRadius === "number" && prefs.glassRadius >= 4 ? prefs.glassRadius : 18;
    if (glassMode === "light") {
      return {
        ...metrics,
        "--ui-style": uiStyle,
        "--is-light": true,
        "--is-glass": true,
        "--is-pixel": false,
        "--bg-window": gt.shellBgLight,
        "--bg-titlebar": "#F5F7FCA8",
        "--bg-sidebar": "#EFF2F990",
        "--bg-inspector": "#F2F5FB8A",
        "--bg-card": "#FFFFFF9E",
        "--bg-surface": "#FFFFFF78",
        "--bg-control": "#FFFFFF8A",
        "--bg-control-hover": "#FFFFFFB8",
        "--bg-control-active": "#FFFFFFD8",
        "--bg-field": "#FFFFFFA6",
        "--bg-zebra": "#00000006",
        "--bg-hover": "#0000000C",
        "--bg-active": accentSoft,
        "--bg-stage": "#E4EAF354",
        "--border-outer": "#00000028",
        "--border-inner": "#FFFFFFC0",
        "--border-hairline": "#00000018",
        "--border-control": "#00000024",
        "--text-primary": "#1A1C20",
        "--text-secondary": "#4B505B",
        "--text-muted": "#727885",
        "--text-disabled": "#9BA1AE",
        "--text-on-accent": textOnAccent,
        "--color-accent": accent,
        "--color-accent-soft": accentSoft,
        "--color-success": isWin11 ? "#0F7B0F" : "#248A3D",
        "--color-success-soft": "#248A3D1F",
        "--color-warning": isWin11 ? "#9D5D00" : "#C96A00",
        "--color-warning-soft": "#C96A001F",
        "--color-danger": isWin11 ? "#C42B1C" : "#D70015",
        "--color-danger-soft": "#D700151F",
        "--color-icon": "#262930",
        "--backdrop-style": bStyle,
        "--backdrop-radius": bRad,
        "--backdrop-tint": gt.argbLight,
      };
    }
    return {
      ...metrics,
      "--ui-style": uiStyle,
      "--is-light": false,
      "--is-glass": true,
      "--is-pixel": false,
      "--bg-window": gt.shellBg,
      "--bg-titlebar": "#0B101C94",
      "--bg-sidebar": "#0B101C78",
      "--bg-inspector": "#0B101C6E",
      "--bg-card": "#0B12206E",
      "--bg-surface": "#FFFFFF14",
      "--bg-control": "#FFFFFF1A",
      "--bg-control-hover": "#FFFFFF2A",
      "--bg-control-active": "#FFFFFF38",
      "--bg-field": "#090E1A8A",
      "--bg-zebra": "#FFFFFF08",
      "--bg-hover": "#FFFFFF12",
      "--bg-active": accentSoft,
      "--bg-stage": "#070B1344",
      "--border-outer": "#00000078",
      "--border-inner": "#FFFFFF34",
      "--border-hairline": "#FFFFFF20",
      "--border-control": "#FFFFFF2A",
      "--text-primary": "#F8FAFC",
      "--text-secondary": "#CBD5E1",
      "--text-muted": "#94A3B8",
      "--text-disabled": "#64748B",
      "--text-on-accent": textOnAccent,
      "--color-accent": accent,
      "--color-accent-soft": accentSoft,
      "--color-success": isWin11 ? "#6CCB5F" : "#34D399",
      "--color-success-soft": "#34D39926",
      "--color-warning": isWin11 ? "#FCE100" : "#FBBF24",
      "--color-warning-soft": "#FBBF2426",
      "--color-danger": isWin11 ? "#FF99A4" : "#FB7185",
      "--color-danger-soft": "#FB718526",
      "--color-icon": "#E2E8F0",
      "--backdrop-style": bStyle,
      "--backdrop-radius": bRad,
      "--backdrop-tint": gt.argb,
    };
  }

  if (style === "light") {
    if (isWin11) {
      return {
        ...metrics,
        "--ui-style": "fluent",
        "--is-light": true,
        "--is-glass": false,
        "--is-pixel": false,
        "--bg-window": "#F3F3F3",
        "--bg-titlebar": "#F3F3F3",
        "--bg-sidebar": "#ECECEC",
        "--bg-inspector": "#EFEFEF",
        "--bg-card": "#FFFFFF",
        "--bg-surface": "#F9F9F9",
        "--bg-control": "#FFFFFF",
        "--bg-control-hover": "#F0F0F0",
        "--bg-control-active": "#E5E5E5",
        "--bg-field": "#FFFFFF",
        "--bg-zebra": "#00000005",
        "--bg-hover": "#0000000A",
        "--bg-active": accentSoft,
        "--bg-stage": "#E8E8E8",
        "--border-outer": "#00000024",
        "--border-inner": "#FFFFFF00",
        "--border-hairline": "#E5E5E5",
        "--border-control": "#CCCCCC",
        "--text-primary": "#1A1A1A",
        "--text-secondary": "#5C5C5C",
        "--text-muted": "#757575",
        "--text-disabled": "#A6A6A6",
        "--text-on-accent": textOnAccent,
        "--color-accent": accent,
        "--color-accent-soft": accentSoft,
        "--color-success": "#0F7B0F",
        "--color-success-soft": "#0F7B0F1F",
        "--color-warning": "#9D5D00",
        "--color-warning-soft": "#9D5D001F",
        "--color-danger": "#C42B1C",
        "--color-danger-soft": "#C42B1C1F",
        "--color-icon": "#1A1A1A",
        "--backdrop-style": "none",
        "--backdrop-radius": 0,
        "--backdrop-tint": "0x00000000",
      };
    }
    return {
      ...metrics,
      "--ui-style": "macos",
      "--is-light": true,
      "--is-glass": false,
      "--is-pixel": false,
      "--bg-window": "#F2F3F7",
      "--bg-titlebar": "#E9EBF0",
      "--bg-sidebar": "#E7E9EF",
      "--bg-inspector": "#ECEEF3",
      "--bg-card": "#FFFFFF",
      "--bg-surface": "#E5E7EE",
      "--bg-control": "#DFE2EA",
      "--bg-control-hover": "#D4D8E2",
      "--bg-control-active": "#C8CDD9",
      "--bg-field": "#FFFFFF",
      "--bg-zebra": "#00000006",
      "--bg-hover": "#0000000A",
      "--bg-active": accentSoft,
      "--bg-stage": "#0D1017",
      "--border-outer": "#00000028",
      "--border-inner": "#FFFFFFA0",
      "--border-hairline": "#D6D8E0",
      "--border-control": "#C9CDD8",
      "--text-primary": "#1D1D1F",
      "--text-secondary": "#515154",
      "--text-muted": "#7C7C84",
      "--text-disabled": "#A1A1AA",
      "--text-on-accent": textOnAccent,
      "--color-accent": accent,
      "--color-accent-soft": accentSoft,
      "--color-success": "#248A3D",
      "--color-success-soft": "#248A3D1F",
      "--color-warning": "#C96A00",
      "--color-warning-soft": "#C96A001F",
      "--color-danger": "#D70015",
      "--color-danger-soft": "#D700151F",
      "--color-icon": "#3A3A3C",
      "--backdrop-style": "none",
      "--backdrop-radius": 0,
      "--backdrop-tint": "0x00000000",
    };
  }

  // style === "dark"
  if (isWin11) {
    return {
      ...metrics,
      "--ui-style": "fluent",
      "--is-light": false,
      "--is-glass": false,
      "--is-pixel": false,
      "--bg-window": "#202020",
      "--bg-titlebar": "#202020",
      "--bg-sidebar": "#1B1B1B",
      "--bg-inspector": "#1D1D1D",
      "--bg-card": "#2A2A2A",
      "--bg-surface": "#323232",
      "--bg-control": "#383838",
      "--bg-control-hover": "#424242",
      "--bg-control-active": "#4C4C4C",
      "--bg-field": "#1F1F1F",
      "--bg-zebra": "#FFFFFF06",
      "--bg-hover": "#FFFFFF0D",
      "--bg-active": accentSoft,
      "--bg-stage": "#121212",
      "--border-outer": "#FFFFFF24",
      "--border-inner": "#00000000",
      "--border-hairline": "#FFFFFF12",
      "--border-control": "#FFFFFF1C",
      "--text-primary": "#FFFFFF",
      "--text-secondary": "#D2D2D2",
      "--text-muted": "#9E9E9E",
      "--text-disabled": "#666666",
      "--text-on-accent": textOnAccent,
      "--color-accent": accent,
      "--color-accent-soft": accentSoft,
      "--color-success": "#6CCB5F",
      "--color-success-soft": "#6CCB5F24",
      "--color-warning": "#FCE100",
      "--color-warning-soft": "#FCE10024",
      "--color-danger": "#FF99A4",
      "--color-danger-soft": "#FF99A424",
      "--color-icon": "#F3F3F3",
      "--backdrop-style": "none",
      "--backdrop-radius": 0,
      "--backdrop-tint": "0x00000000",
    };
  }

  // Default: macos + dark
  return {
    ...metrics,
    "--ui-style": "macos",
    "--is-light": false,
    "--is-glass": false,
    "--is-pixel": false,
    "--bg-window": "#161619",
    "--bg-titlebar": "#212126",
    "--bg-sidebar": "#1D1D21",
    "--bg-inspector": "#1B1B1F",
    "--bg-card": "#232328",
    "--bg-surface": "#2C2C32",
    "--bg-control": "#34343C",
    "--bg-control-hover": "#42424C",
    "--bg-control-active": "#4E4E5A",
    "--bg-field": "#1A1A1E",
    "--bg-zebra": "#FFFFFF06",
    "--bg-hover": "#FFFFFF0D",
    "--bg-active": accentSoft,
    "--bg-stage": "#0B0C10",
    "--border-outer": "#00000099",
    "--border-inner": "#FFFFFF1E",
    "--border-hairline": "#2F2F36",
    "--border-control": "#3E3E48",
    "--text-primary": "#F5F5F7",
    "--text-secondary": "#A1A1AA",
    "--text-muted": "#71717A",
    "--text-disabled": "#52525B",
    "--text-on-accent": textOnAccent,
    "--color-accent": accent,
    "--color-accent-soft": accentSoft,
    "--color-success": "#30D158",
    "--color-success-soft": "#30D15824",
    "--color-warning": "#FF9F0A",
    "--color-warning-soft": "#FF9F0A24",
    "--color-danger": "#FF453A",
    "--color-danger-soft": "#FF453A24",
    "--color-icon": "#D4D4D8",
    "--backdrop-style": "none",
    "--backdrop-radius": 0,
    "--backdrop-tint": "0x00000000",
  };
}

export async function applyWindowBackdrop(
  tokens: ThemeTokens,
  override?: {
    style?: "acrylic" | "blur" | "none";
    radius?: number;
    tint?: string | number;
    cornerRadius?: number;
  },
) {
  const style = override?.style ?? tokens["--backdrop-style"];
  const radius = override?.radius ?? tokens["--backdrop-radius"];
  const tint = override?.tint ?? tokens["--backdrop-tint"];
  const cornerRadius = override?.cornerRadius ?? tokens["--win-radius"];
  await host
    .call("ewok.window.setBackdrop", {
      style,
      radius,
      tint,
      cornerRadius,
    })
    .catch(() => {});
}

export interface ThemeStore {
  prefs: () => ThemePrefs;
  tokens: () => ThemeTokens;
  update: (patch: Partial<ThemePrefs>) => ThemeTokens;
  reload: () => Promise<ThemeTokens>;
  syncBackdrop: () => Promise<void>;
}

export function createThemeStore(opts?: {
  syncBackdrop?: boolean;
  onChange?: (tokens: ThemeTokens, prefs: ThemePrefs) => void;
}): ThemeStore {
  const syncBd = opts?.syncBackdrop !== false;
  const prefsSig = signal<ThemePrefs>(DEFAULT_THEME_PREFS);
  const tokensSig = signal<ThemeTokens>(resolveTokens(DEFAULT_THEME_PREFS));

  const mergePrefs = (raw: Partial<ThemePrefs> | null | undefined): ThemePrefs => {
    const cur = prefsSig();
    if (!raw || typeof raw !== "object") return cur;
    const rawStyle = typeof raw.style === "string" ? raw.style.trim() : cur.style;
    const isGlassLightAlias = rawStyle === "glass-light";
    return {
      theme: typeof raw.theme === "string" && raw.theme ? raw.theme : cur.theme,
      style: isGlassLightAlias ? "glass" : rawStyle,
      glassMode: isGlassLightAlias
        ? "light"
        : raw.glassMode === "light" || raw.glassMode === "dark"
          ? raw.glassMode
          : cur.glassMode,
      accent: typeof raw.accent === "string" && raw.accent ? raw.accent : cur.accent,
      arTint: typeof raw.arTint === "string" && raw.arTint ? raw.arTint : cur.arTint,
      glassStyle:
        raw.glassStyle === "blur"
          ? "blur"
          : raw.glassStyle === "acrylic"
            ? "acrylic"
            : cur.glassStyle,
      glassRadius:
        typeof raw.glassRadius === "number" && raw.glassRadius >= 4
          ? raw.glassRadius
          : cur.glassRadius,
      glassTint:
        raw.glassTint && GLASS_TINTS.some((g) => g.id === raw.glassTint)
          ? raw.glassTint
          : cur.glassTint,
    };
  };

  const commit = (next: ThemePrefs): ThemeTokens => {
    const wasGlass = tokensSig()["--is-glass"];
    const tok = resolveTokens(next);
    const willBeGlass = tok["--is-glass"];

    if (syncBd && willBeGlass && !wasGlass) {
      // Turn on compositor blur before painting translucent glass surface so
      // the window never briefly flashes see-through.
      prefsSig.set(next);
      void applyWindowBackdrop(tok).then(() => {
        tokensSig.set(tok);
        opts?.onChange?.(tok, next);
      });
      return tok;
    }

    prefsSig.set(next);
    tokensSig.set(tok);
    if (syncBd) {
      if (wasGlass && !willBeGlass) {
        // Paint opaque surface first, then clear backdrop on the next tick.
        setTimeout(() => {
          void applyWindowBackdrop(tok);
        }, 20);
      } else {
        void applyWindowBackdrop(tok);
      }
    }
    opts?.onChange?.(tok, next);
    return tok;
  };

  const reload = async (): Promise<ThemeTokens> => {
    const readText = async (path: string): Promise<string | null> => {
      try {
        const res = (await host.call("ewok.fs.read", { path })) as {
          ok?: boolean;
          text?: string;
        };
        return res?.ok && typeof res.text === "string" ? res.text : null;
      } catch {
        return null;
      }
    };

    const [etcThemeText, savedText, liveText, liveThemeText] = await Promise.all([
      readText("/etc/desk/theme.json"),
      readText("/etc/desk/settings.json"),
      readText("/tmp/desk-settings.json"),
      readText("/tmp/desk-theme.txt"),
    ]);

    let etcBoot: Partial<ThemePrefs> | null = null;
    if (etcThemeText) {
      try {
        const parsed = JSON.parse(etcThemeText) as Partial<ThemePrefs>;
        if (parsed && typeof parsed === "object") etcBoot = parsed;
      } catch {}
    }

    let saved: Partial<ThemePrefs> | null = null;
    if (savedText) {
      try {
        saved = JSON.parse(savedText) as Partial<ThemePrefs>;
      } catch {}
    }

    let live: Partial<ThemePrefs> | null = null;
    if (liveText) {
      try {
        live = JSON.parse(liveText) as Partial<ThemePrefs>;
      } catch {}
    }

    const liveTheme = liveThemeText?.trim() || undefined;

    // Priority (lowest -> highest): boot theme.json < saved settings.json
    // < live RAM /tmp/desk-settings.json < live RAM /tmp/desk-theme.txt
    const merged = mergePrefs({
      ...(etcBoot ?? {}),
      ...(saved ?? {}),
      ...(live ?? {}),
      ...(liveTheme ? { theme: liveTheme } : {}),
    });
    await fetchResolvedTheme(merged.theme, merged);
    return commit(merged);
  };

  let receivedLive = false;
  let disposed = false;
  const offSettings = host.on("ewok.settings.changed", (ev: unknown) => {
    if (disposed) return;
    const raw = ev as (Partial<ThemePrefs> & { resolvedTheme?: unknown }) | null;
    if (!raw || typeof raw !== "object") return;
    receivedLive = true;
    if (raw.resolvedTheme) {
      registerResolvedTheme(raw.resolvedTheme);
    }
    const next = mergePrefs(raw);
    commit(next);
    if (!raw.resolvedTheme && !getResolvedTheme(next.theme, next.style, next.glassMode)) {
      void fetchResolvedTheme(next.theme, next).then((res) => {
        if (!disposed && res) commit(prefsSig());
      });
    }
  });

  const initTimer = setTimeout(() => {
    if (disposed) return;
    if (!receivedLive) {
      void reload();
    } else if (syncBd) {
      void applyWindowBackdrop(tokensSig());
    }
  }, 20);

  try {
    cleanup(() => {
      disposed = true;
      offSettings();
      clearTimeout(initTimer);
    });
  } catch {
    // Allow useTheme() outside a component reactive scope (root-level singleton).
  }

  return {
    prefs: () => prefsSig(),
    tokens: () => tokensSig(),
    update: (patch: Partial<ThemePrefs>) => commit(mergePrefs(patch)),
    reload,
    syncBackdrop: () => applyWindowBackdrop(tokensSig()),
  };
}

export interface WidgetAppearance {
  readonly radius: number;
  readonly backgroundColor: string;
  readonly borderColor: string;
  readonly borderWidth: number;
  readonly surfaceFill: string;
  readonly textPrimary: string;
  readonly textSecondary: string;
  readonly textMuted: string;
  readonly accent: string;
  readonly transparent: boolean;
  readonly isFluent: boolean;
  readonly isLight: boolean;
  readonly isGlass: boolean;
  readonly isPixel: boolean;
}

/**
 * Resolves theme-linked corner radius, surface fill, and border styling for
 * desktop / embedded NSH widgets.
 *
 * - Corner radius always follows the active theme's `--radius-widget`
 *   (macOS = 22pt squircle, Win11 Fluent = 8pt crisp card, AR HUD = 0pt,
 *   custom themes = their `--radius-widget` or `--radius-card` fallback).
 * - When `opts.transparent` is true, returns a fully transparent card surface
 *   (`backgroundColor: "transparent"`, `borderWidth: 0`) so floating HUD /
 *   clock / minimal text widgets sit directly over the wallpaper.
 */
export function resolveWidgetAppearance(
  tok: ThemeTokens,
  opts?: { transparent?: boolean; width?: number; height?: number },
): WidgetAppearance {
  const isFluent = tok["--ui-style"] === "fluent";
  const isLight = tok["--is-light"];
  const isGlass = tok["--is-glass"];
  const isPixel = tok["--is-pixel"];
  const transparent = Boolean(opts?.transparent);

  const rawRadius =
    typeof tok["--radius-widget"] === "number"
      ? tok["--radius-widget"]
      : tok["--radius-card"];
  const minDim =
    typeof opts?.width === "number" && typeof opts?.height === "number"
      ? Math.max(0, Math.min(opts.width, opts.height))
      : 0;
  const maxSafe = minDim > 0 ? Math.floor(minDim * 0.28) : rawRadius;
  const radius = isPixel ? 0 : Math.max(0, Math.min(rawRadius, maxSafe));

  if (transparent) {
    return {
      radius,
      backgroundColor: "transparent",
      borderColor: "transparent",
      borderWidth: 0,
      surfaceFill: "transparent",
      textPrimary: "#FFFFFFFA",
      textSecondary: "#FFFFFFD4",
      textMuted: "#FFFFFF9E",
      accent: tok["--color-accent"],
      transparent: true,
      isFluent,
      isLight,
      isGlass,
      isPixel,
    };
  }

  if (isPixel) {
    return {
      radius: 0,
      backgroundColor: "#041409E8",
      borderColor: tok["--border-outer"],
      borderWidth: 1,
      surfaceFill: tok["--bg-surface"],
      textPrimary: tok["--text-primary"],
      textSecondary: tok["--text-secondary"],
      textMuted: tok["--text-muted"],
      accent: tok["--color-accent"],
      transparent: false,
      isFluent,
      isLight: false,
      isGlass: false,
      isPixel: true,
    };
  }

  if (isFluent) {
    // Windows 11 Fluent 2 widget card: 8px radius, subtle translucent Mica/Acrylic
    // neutral fill, crisp 1px top-lit hairline border, restrained surface depth.
    return {
      radius,
      backgroundColor: isLight
        ? isGlass
          ? "#F9F9F9CC"
          : "#F9F9F9F0"
        : isGlass
          ? "#1E222ACC"
          : "#242424EB",
      borderColor: isLight ? "#00000018" : "#FFFFFF1C",
      borderWidth: 1,
      surfaceFill: isLight ? "#0000000A" : "#FFFFFF10",
      textPrimary: tok["--text-primary"],
      textSecondary: tok["--text-secondary"],
      textMuted: tok["--text-muted"],
      accent: tok["--color-accent"],
      transparent: false,
      isFluent: true,
      isLight,
      isGlass,
      isPixel: false,
    };
  }

  // macOS Sonoma/Sequoia widget card: generous 22px radius, vibrant frosted surface.
  return {
    radius,
    backgroundColor: isLight
      ? isGlass
        ? "#FFFFFFB8"
        : "#F6F7FAEB"
      : isGlass
        ? "#101828A8"
        : "#1E1F24E6",
    borderColor: isLight ? "#00000016" : "#FFFFFF24",
    borderWidth: 1,
    surfaceFill: isLight ? "#0000000D" : "#FFFFFF16",
    textPrimary: tok["--text-primary"],
    textSecondary: tok["--text-secondary"],
    textMuted: tok["--text-muted"],
    accent: tok["--color-accent"],
    transparent: false,
    isFluent: false,
    isLight,
    isGlass,
    isPixel: false,
  };
}
