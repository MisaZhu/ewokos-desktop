// os.widget.FinderBrowser — Embeddable file browser adapting cohesively to
// Apple macOS Finder (HIG) and Windows 11 File Explorer (Fluent Design) themes.

import { effect, host, Image, Scroll, signal, Text, View } from "nsh";
import { Input } from "nsh/base";
import { useEntityControl } from "../../shared/control";
import { type EmbeddedComponentProps } from "../../shared/embed";
import { createResponsive } from "../../shared/responsive";
import { setupAppState } from "../../shared/state";
import { createThemeStore, resolveTokens, type ThemeTokens } from "../../shared/theme";
import { finderService } from "../finder-service/FinderService";

function svgUri(inner: string, viewBox = "0 0 24 24"): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${viewBox}" fill="none">${inner}</svg>`;
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}

// Crisp SF Symbols / Fluent–style vector icons (tinted dynamically via style.tintColor).
const ICONS = {
  // Navigation & chrome
  chevronLeft: svgUri(
    `<path d="M15.2 5.2L8.4 12l6.8 6.8" stroke="#ffffff" stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round"/>`,
  ),
  chevronRight: svgUri(
    `<path d="M8.8 5.2L15.6 12l-6.8 6.8" stroke="#ffffff" stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round"/>`,
  ),
  arrowLeft: svgUri(
    `<path d="M19 12H5.8M11.6 6L5.5 12l6.1 6" stroke="#ffffff" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"/>`,
  ),
  arrowRight: svgUri(
    `<path d="M5 12h13.2M12.4 6l6.1 6-6.1 6" stroke="#ffffff" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"/>`,
  ),
  arrowUp: svgUri(
    `<path d="M12 19V5.8M5.8 11.6L12 5.4l6.2 6.2" stroke="#ffffff" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"/>`,
  ),
  refresh: svgUri(
    `<path d="M19.5 12a7.5 7.5 0 1 1-2.1-5.2L19.5 9" stroke="#ffffff" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"/><path d="M19.5 4.5V9H15" stroke="#ffffff" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"/>`,
  ),
  search: svgUri(
    `<circle cx="10.8" cy="10.8" r="6.3" stroke="#ffffff" stroke-width="2.1"/><path d="M15.6 15.6L20 20" stroke="#ffffff" stroke-width="2.1" stroke-linecap="round"/>`,
  ),
  inspector: svgUri(
    `<rect x="3" y="4.5" width="18" height="15" rx="2.8" stroke="#ffffff" stroke-width="2"/><path d="M15 4.5v15" stroke="#ffffff" stroke-width="2"/>`,
  ),
  details: svgUri(
    `<rect x="3" y="4.5" width="18" height="15" rx="2.2" stroke="#ffffff" stroke-width="1.9"/><path d="M14.5 4.5v15M16.8 9h2.1M16.8 12h2.1M16.8 15h1.5" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round"/>`,
  ),
  sortUp: svgUri(
    `<path d="M6.5 14.8L12 9.2l5.5 5.6" stroke="#ffffff" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/>`,
  ),
  sortDown: svgUri(
    `<path d="M6.5 9.2L12 14.8l5.5-5.6" stroke="#ffffff" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/>`,
  ),

  // Semantic folder, volume & file glyphs
  folder: svgUri(
    `<path d="M2.8 6.8C2.8 5.6 3.8 4.6 5 4.6h4.2c.6 0 1.2.3 1.6.8l1.1 1.4h7.1c1.2 0 2.2 1 2.2 2.2v8.4c0 1.2-1 2.2-2.2 2.2H5c-1.2 0-2.2-1-2.2-2.2V6.8z" fill="#ffffff"/>`,
  ),
  drive: svgUri(
    `<rect x="3" y="6.5" width="18" height="11" rx="2.5" stroke="#ffffff" stroke-width="2"/><path d="M3 13.5h18" stroke="#ffffff" stroke-width="1.8"/><circle cx="17.5" cy="15.5" r="1" fill="#ffffff"/>`,
  ),
  apps: svgUri(
    `<rect x="3.5" y="3.5" width="7" height="7" rx="1.8" stroke="#ffffff" stroke-width="2"/><rect x="13.5" y="3.5" width="7" height="7" rx="1.8" stroke="#ffffff" stroke-width="2"/><rect x="3.5" y="13.5" width="7" height="7" rx="1.8" stroke="#ffffff" stroke-width="2"/><rect x="13.5" y="13.5" width="7" height="7" rx="1.8" stroke="#ffffff" stroke-width="2"/>`,
  ),
  terminal: svgUri(
    `<rect x="3" y="4.5" width="18" height="15" rx="2.5" stroke="#ffffff" stroke-width="2"/><path d="M7.5 9.5l3 2.5-3 2.5M12.5 14.5h4" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>`,
  ),
  gear: svgUri(
    `<circle cx="12" cy="12" r="3.4" stroke="#ffffff" stroke-width="2"/><path d="M12 3.2v2.3M12 18.5v2.3M3.2 12h2.3M18.5 12h2.3M5.8 5.8l1.6 1.6M16.6 16.6l1.6 1.6M18.2 5.8l-1.6 1.6M7.4 16.6l-1.6 1.6" stroke="#ffffff" stroke-width="2" stroke-linecap="round"/>`,
  ),
  sliders: svgUri(
    `<path d="M4 7h16M4 12h16M4 17h16" stroke="#ffffff" stroke-width="2" stroke-linecap="round"/><circle cx="9" cy="7" r="2" fill="#ffffff"/><circle cx="15" cy="12" r="2" fill="#ffffff"/><circle cx="10" cy="17" r="2" fill="#ffffff"/>`,
  ),
  chip: svgUri(
    `<rect x="6.5" y="6.5" width="11" height="11" rx="2" stroke="#ffffff" stroke-width="2"/><path d="M9.5 3.5v3M14.5 3.5v3M9.5 17.5v3M14.5 17.5v3M3.5 9.5h3M3.5 14.5h3M17.5 9.5h3M17.5 14.5h3" stroke="#ffffff" stroke-width="1.9" stroke-linecap="round"/>`,
  ),
  packageBox: svgUri(
    `<path d="M12 3.2L20 7.5v9L12 20.8 4 16.5v-9L12 3.2z" stroke="#ffffff" stroke-width="1.9" stroke-linejoin="round"/><path d="M4 7.5l8 4.3 8-4.3M12 11.8v9" stroke="#ffffff" stroke-width="1.9" stroke-linejoin="round"/>`,
  ),
  device: svgUri(
    `<path d="M8.5 3.5v4.5M15.5 3.5v4.5M6 8h12v3.5a6 6 0 0 1-12 0V8zM12 17.5V21" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>`,
  ),
  clock: svgUri(
    `<circle cx="12" cy="12" r="8.2" stroke="#ffffff" stroke-width="2"/><path d="M12 7.5V12l3 2" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>`,
  ),
  fileDoc: svgUri(
    `<path d="M6 3.5h8.2L19 8.3V20.5H6V3.5z" stroke="#ffffff" stroke-width="1.9" stroke-linejoin="round"/><path d="M14 3.5v5h5M9 12.5h6M9 16h4.5" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round"/>`,
  ),
  fileCode: svgUri(
    `<path d="M6 3.5h8.2L19 8.3V20.5H6V3.5z" stroke="#ffffff" stroke-width="1.9" stroke-linejoin="round"/><path d="M10.2 12.2L8.2 14.2l2 2M13.8 12.2l2 2-2 2" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>`,
  ),
  fileImage: svgUri(
    `<rect x="3.5" y="4.5" width="17" height="15" rx="2.4" stroke="#ffffff" stroke-width="1.9"/><circle cx="8.8" cy="9.5" r="1.5" fill="#ffffff"/><path d="M4.5 17l4.8-4.8 3.2 3.2 2.4-2.4 4.6 4" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>`,
  ),
  fileFont: svgUri(
    `<path d="M5 6.5V5h14v1.5M12 5v14M9.5 19h5" stroke="#ffffff" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"/>`,
  ),
  link: svgUri(
    `<path d="M10 14l4-4M8.5 16.5l-1.5 1.5a3.5 3.5 0 0 1-5-5l1.5-1.5M15.5 7.5L17 6a3.5 3.5 0 0 1 5 5l-1.5 1.5" stroke="#ffffff" stroke-width="2" stroke-linecap="round"/>`,
  ),
} as const;

interface FinderPalette {
  isLight: boolean;
  isGlass: boolean;
  isPixel: boolean;
  isFluent: boolean;
  controlRadius: number;
  cardRadius: number;
  rowRadius: number;
  windowBg: string;
  listBg: string;
  toolbarBg: string;
  headerBg: string;
  sidebarBg: string;
  inspectorBg: string;
  statusBg: string;
  groupBg: string;
  fieldBg: string;
  addressBg: string;
  zebraBg: string;
  controlBg: string;
  controlHover: string;
  controlActive: string;
  rowHover: string;
  selRowBg: string;
  selRowBorder: string;
  selRowText: string;
  selRowSub: string;
  selRowIconBg: string;
  navActiveBg: string;
  separator: string;
  hairline: string;
  colDivider: string;
  controlBorder: string;
  fieldBorder: string;
  label: string;
  secondaryLabel: string;
  tertiaryLabel: string;
  disabledLabel: string;
  accent: string;
  onAccent: string;
  onAccentSub: string;
  onAccentPill: string;
  folderColor: string;
  folderFill: string;
  indigo: string;
  indigoFill: string;
  teal: string;
  tealFill: string;
  purple: string;
  purpleFill: string;
  green: string;
  greenFill: string;
  orange: string;
  orangeFill: string;
  red: string;
  redFill: string;
  grayBadge: string;
  grayFill: string;
}

function paletteFromTokens(t: ThemeTokens): FinderPalette {
  const light = t["--is-light"];
  const glass = t["--is-glass"];
  const mono = t["--is-pixel"];
  const fluent = t["--ui-style"] === "fluent";
  const acc = t["--color-accent"];
  const onAcc = t["--text-on-accent"];
  const darkOnAcc = onAcc.toUpperCase() === "#000000" || mono;
  const onAccSub = darkOnAcc ? "#000000B3" : "#FFFFFFCC";
  const onAccPill = darkOnAcc ? "#0000001F" : "#FFFFFF29";

  // Windows 11 File Explorer layers: Mica chrome (#202020), recessed content pane (#191919),
  // elevated address/search/cards (#2B2B2B), subtle translucent selection + 3px accent bar.
  const listBg = fluent ? (light ? "#FFFFFF" : "#191919") : t["--bg-window"];
  const headerBg = fluent ? listBg : t["--bg-titlebar"];
  const statusBg = fluent ? t["--bg-titlebar"] : t["--bg-sidebar"];
  const addressBg = fluent ? (light ? "#FFFFFF" : t["--bg-card"]) : t["--bg-field"];
  const selRowBg = fluent ? (light ? "#0000000D" : "#FFFFFF16") : acc;
  const selRowBorder = fluent ? (light ? "#0000001A" : "#FFFFFF22") : "transparent";
  const selRowText = fluent ? t["--text-primary"] : onAcc;
  const selRowSub = fluent ? t["--text-secondary"] : onAccSub;
  const selRowIconBg = fluent ? (light ? "#0000000A" : "#FFFFFF10") : onAccPill;
  const navActiveBg = fluent ? (light ? "#0000000D" : "#FFFFFF12") : acc;

  const folderColor = mono
    ? "#4DFF78"
    : fluent
      ? light
        ? "#D99B16"
        : "#F4C542"
      : light
        ? "#007AFF"
        : "#4DB2FF";
  const folderFill = mono
    ? "#00FF4126"
    : fluent
      ? light
        ? "#FFF4D6"
        : "#F4C54222"
      : light
        ? "#E3F0FF"
        : glass
          ? "#4DB2FF26"
          : "#1B3550";

  return {
    isLight: light,
    isGlass: glass,
    isPixel: mono,
    isFluent: fluent,
    controlRadius: fluent ? 4 : Math.max(6, t["--radius-control"]),
    cardRadius: fluent ? 6 : Math.max(8, t["--radius-card"]),
    rowRadius: fluent ? 4 : 6,
    windowBg: t["--bg-window"],
    listBg,
    toolbarBg: t["--bg-titlebar"],
    headerBg,
    sidebarBg: t["--bg-sidebar"],
    inspectorBg: t["--bg-inspector"],
    statusBg,
    groupBg: t["--bg-card"],
    fieldBg: fluent ? addressBg : t["--bg-field"],
    addressBg,
    zebraBg: fluent ? "transparent" : t["--bg-zebra"],
    controlBg: t["--bg-control"],
    controlHover: t["--bg-control-hover"],
    controlActive: t["--bg-control-active"],
    rowHover: t["--bg-hover"],
    selRowBg,
    selRowBorder,
    selRowText,
    selRowSub,
    selRowIconBg,
    navActiveBg,
    separator: t["--border-hairline"],
    hairline: t["--border-hairline"],
    colDivider: fluent ? (light ? "#00000012" : "#FFFFFF0E") : "transparent",
    controlBorder: t["--border-control"],
    fieldBorder: fluent ? t["--border-control"] : t["--border-hairline"],
    label: t["--text-primary"],
    secondaryLabel: t["--text-secondary"],
    tertiaryLabel: t["--text-muted"],
    disabledLabel: t["--text-disabled"],
    accent: acc,
    onAccent: onAcc,
    onAccentSub: onAccSub,
    onAccentPill: onAccPill,
    folderColor,
    folderFill,
    indigo: mono ? "#2CE85B" : light ? "#5856D6" : "#818CF8",
    indigoFill: mono ? "#00FF411E" : light ? "#ECECFF" : glass || fluent ? "#818CF824" : "#25244A",
    teal: mono ? "#6BFF8E" : light ? "#0A84A8" : "#2DD4BF",
    tealFill: mono ? "#00FF4122" : light ? "#E0F5FA" : glass || fluent ? "#2DD4BF24" : "#17333B",
    purple: mono ? "#1EC448" : light ? "#AF52DE" : "#C084FC",
    purpleFill: mono ? "#00FF4118" : light ? "#F5E8FC" : glass || fluent ? "#C084FC24" : "#351E45",
    green: t["--color-success"],
    greenFill: mono ? "#00FF4124" : light ? "#E3F6E8" : glass || fluent ? "#34D39924" : "#193322",
    orange: t["--color-warning"],
    orangeFill: mono ? "#80FF9E20" : light ? "#FFF1DE" : glass || fluent ? "#FBBF2424" : "#3B2A14",
    red: t["--color-danger"],
    redFill: mono ? "#00CC3624" : light ? "#FFE6E8" : glass || fluent ? "#FB718524" : "#3B1B1A",
    grayBadge: mono ? "#139436" : light ? "#8E8E93" : "#9E9EA8",
    grayFill: mono ? "#00FF4112" : light ? "#ECEEF2" : glass || fluent ? "#FFFFFF14" : "#2C2C32",
  };
}

const themeRev = signal(0);
let pal: FinderPalette = paletteFromTokens(resolveTokens({}));

function applyTokens(tok: ThemeTokens) {
  pal = paletteFromTokens(tok);
  themeRev.set(themeRev() + 1);
}

type EntryKind = "dir" | "file" | "link" | "char" | "block" | "pipe" | "unknown";
type SortKey = "name" | "kind" | "size";

interface FsEntry {
  name: string;
  kind: EntryKind;
  size: number;
  mode: number;
}

interface FsListResponse {
  ok: boolean;
  path: string;
  error?: string;
  entries?: FsEntry[];
}

interface FsReadResponse {
  ok: boolean;
  path: string;
  size?: number;
  mode?: number;
  binary?: boolean;
  truncated?: boolean;
  hex?: string;
  text?: string;
  kind?: string;
  error?: string;
}

interface SidebarPlace {
  label: string;
  path: string;
  icon: string;
  color: string;
  fill: string;
}

function getFavorites(): SidebarPlace[] {
  return [
    { label: "EwokOS", path: "/", icon: ICONS.drive, color: pal.folderColor, fill: pal.folderFill },
    { label: "Applications", path: "/apps", icon: ICONS.apps, color: pal.green, fill: pal.greenFill },
    { label: "Binaries", path: "/bin", icon: ICONS.terminal, color: pal.indigo, fill: pal.indigoFill },
    { label: "System", path: "/etc", icon: ICONS.gear, color: pal.orange, fill: pal.orangeFill },
    { label: "Desk Config", path: "/etc/desk", icon: ICONS.sliders, color: pal.teal, fill: pal.tealFill },
    { label: "Drivers", path: "/drivers", icon: ICONS.chip, color: pal.purple, fill: pal.purpleFill },
    { label: "Resources", path: "/usr", icon: ICONS.packageBox, color: pal.green, fill: pal.greenFill },
  ];
}

function getLocations(): SidebarPlace[] {
  return [
    { label: "Devices", path: "/dev", icon: ICONS.device, color: pal.secondaryLabel, fill: pal.grayFill },
    { label: "Temporary", path: "/tmp", icon: ICONS.clock, color: pal.secondaryLabel, fill: pal.grayFill },
  ];
}

function joinPath(base: string, name: string): string {
  if (base === "/" || base === "") return "/" + name;
  return base.endsWith("/") ? base + name : base + "/" + name;
}

function parentPath(path: string): string {
  if (!path || path === "/") return "/";
  const trimmed = path.endsWith("/") ? path.slice(0, -1) : path;
  const idx = trimmed.lastIndexOf("/");
  if (idx <= 0) return "/";
  return trimmed.slice(0, idx);
}

function folderTitle(path: string): string {
  if (!path || path === "/") return "EwokOS";
  const parts = path.split("/").filter(Boolean);
  return parts[parts.length - 1] ?? "EwokOS";
}

function breadcrumbs(path: string): { label: string; path: string }[] {
  const out: { label: string; path: string }[] = [{ label: "EwokOS", path: "/" }];
  if (!path || path === "/") return out;
  const parts = path.split("/").filter(Boolean);
  let acc = "";
  for (const part of parts) {
    acc += "/" + part;
    out.push({ label: part, path: acc });
  }
  return out;
}

function formatBytes(bytes: number): string {
  if (bytes < 0) return "--";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function formatMode(mode: number, kind: EntryKind): string {
  const prefix =
    kind === "dir"
      ? "d"
      : kind === "link"
        ? "l"
        : kind === "char"
          ? "c"
          : kind === "block"
            ? "b"
            : kind === "pipe"
              ? "p"
              : "-";
  const perm = mode & 0o777;
  if (perm === 0) return `${prefix}---------`;
  const bits = (v: number) =>
    `${v & 4 ? "r" : "-"}${v & 2 ? "w" : "-"}${v & 1 ? "x" : "-"}`;
  const oct = perm.toString(8).padStart(3, "0");
  return `${prefix}${bits((perm >> 6) & 7)}${bits((perm >> 3) & 7)}${bits(perm & 7)} (0${oct})`;
}

interface EntryVisual {
  icon: string;
  badge: string;
  kindLabel: string;
  color: string;
  fill: string;
}

interface LaunchSpec {
  kind: "nsh" | "rust" | "c" | "native";
  app: string;
  label: string;
}

/** Native Desk GUI binaries under /bin (excludes pure CLI tools). */
const DESK_GUI_BINS = new Set(["taskmgr"]);

/** Non-runnable asset/source file extensions inside /apps subtrees. */
const NON_EXEC_EXTS = [
  ".json", ".txt", ".md", ".conf", ".cfg", ".rd", ".sh",
  ".ttf", ".otf", ".png", ".jpg", ".jpeg", ".svg", ".gif", ".bmp",
  ".tsx", ".ts", ".jsx", ".js", ".xwl", ".css", ".html",
];

function isGuiExecutableFile(entry: FsEntry, dirPath: string): boolean {
  if (entry.kind !== "file") return false;
  if (dirPath === "/bin") return DESK_GUI_BINS.has(entry.name);
  if (dirPath === "/apps" || dirPath.startsWith("/apps/")) {
    const lower = entry.name.toLowerCase();
    if (NON_EXEC_EXTS.some((ext) => lower.endsWith(ext))) return false;
    return (entry.mode & 0o111) !== 0 || !entry.name.includes(".");
  }
  return false;
}

function describeEntry(
  entry: FsEntry,
  dirPath: string,
  bundles?: Record<string, LaunchSpec>,
): EntryVisual {
  if (entry.kind === "dir") {
    const full = joinPath(dirPath, entry.name);
    const bundle = bundles?.[full];
    if (bundle?.kind === "rust") {
      return { icon: ICONS.apps, badge: "RUST", kindLabel: "RUST", color: pal.purple, fill: pal.purpleFill };
    }
    if (bundle?.kind === "nsh") {
      return { icon: ICONS.apps, badge: "NSH", kindLabel: "NSH", color: pal.orange, fill: pal.orangeFill };
    }
    if (bundle?.kind === "c" || bundle?.kind === "native") {
      return { icon: ICONS.apps, badge: "C", kindLabel: "C", color: pal.green, fill: pal.greenFill };
    }
    return {
      icon: ICONS.folder,
      badge: "DIR",
      kindLabel: pal.isFluent ? "File folder" : "Folder",
      color: pal.folderColor,
      fill: pal.folderFill,
    };
  }
  if (entry.kind === "char") {
    return { icon: ICONS.device, badge: "CHR", kindLabel: "Character Device", color: pal.secondaryLabel, fill: pal.grayFill };
  }
  if (entry.kind === "block") {
    return { icon: ICONS.drive, badge: "BLK", kindLabel: "Block Device", color: pal.secondaryLabel, fill: pal.grayFill };
  }
  if (entry.kind === "pipe") {
    return { icon: ICONS.device, badge: "PIP", kindLabel: "Named Pipe", color: pal.teal, fill: pal.tealFill };
  }
  if (entry.kind === "link") {
    return { icon: ICONS.link, badge: "LNK", kindLabel: "Symbolic Link", color: pal.teal, fill: pal.tealFill };
  }

  const lower = entry.name.toLowerCase();
  if (lower.endsWith(".json")) {
    return { icon: ICONS.fileCode, badge: "JSON", kindLabel: "JSON Document", color: pal.orange, fill: pal.orangeFill };
  }
  if (lower.endsWith(".rd") || lower.endsWith(".sh")) {
    return { icon: ICONS.fileCode, badge: "RD", kindLabel: "Init Script", color: pal.green, fill: pal.greenFill };
  }
  if (lower.endsWith(".ttf") || lower.endsWith(".otf")) {
    return { icon: ICONS.fileFont, badge: "TTF", kindLabel: "TrueType Font", color: pal.purple, fill: pal.purpleFill };
  }
  if (lower.endsWith(".png") || lower.endsWith(".jpg") || lower.endsWith(".jpeg") || lower.endsWith(".svg")) {
    return { icon: ICONS.fileImage, badge: "IMG", kindLabel: "Image Asset", color: pal.teal, fill: pal.tealFill };
  }
  if (lower.endsWith(".txt") || lower.endsWith(".md") || lower.endsWith(".conf") || lower.endsWith(".cfg")) {
    return { icon: ICONS.fileDoc, badge: "TXT", kindLabel: "Plain Text", color: pal.green, fill: pal.greenFill };
  }
  if (
    dirPath === "/bin" ||
    dirPath === "/sbin" ||
    dirPath === "/drivers" ||
    dirPath.startsWith("/bin/") ||
    dirPath.startsWith("/sbin/") ||
    dirPath.startsWith("/drivers/") ||
    (entry.mode & 0o111) !== 0
  ) {
    return { icon: ICONS.terminal, badge: "BIN", kindLabel: "EwokOS Executable", color: pal.indigo, fill: pal.indigoFill };
  }
  return { icon: ICONS.fileDoc, badge: "DOC", kindLabel: "Document", color: pal.secondaryLabel, fill: pal.grayFill };
}

function ToolbarIconButton(props: {
  icon: string;
  label?: string;
  size?: number;
  disabled?: boolean;
  active?: boolean;
  ghost?: boolean;
  width?: number;
  onPress: () => void;
}) {
  const iconSize = props.size ?? 15;
  const fl = pal.isFluent;
  const isGhost = props.ghost ?? fl;
  const activeBg = fl ? (pal.isLight ? "#00000010" : "#FFFFFF16") : pal.accent;
  const activeBorder = fl ? (pal.isLight ? "#0000001C" : "#FFFFFF22") : pal.accent;
  const activeTint = fl ? pal.accent : pal.onAccent;
  const idleBg = isGhost ? "transparent" : pal.controlBg;
  const idleBorder = isGhost ? "transparent" : pal.controlBorder;

  return (
    <View
      role="button"
      onPress={() => {
        if (!props.disabled) props.onPress();
      }}
      style={{
        height: 28,
        width: props.label ? undefined : (props.width ?? 30),
        paddingHorizontal: props.label ? 9 : 0,
        borderRadius: pal.controlRadius,
        backgroundColor: props.active ? activeBg : idleBg,
        borderWidth: 1,
        borderColor: props.active ? activeBorder : idleBorder,
        flexDirection: "row",
        alignItems: "center",
        justifyContent: "center",
        gap: 6,
        opacity: props.disabled ? 0.36 : 1,
      }}
      hoverStyle={
        props.disabled
          ? undefined
          : {
              backgroundColor: props.active
                ? fl
                  ? pal.controlHover
                  : pal.accent
                : isGhost
                  ? pal.rowHover
                  : pal.controlHover,
            }
      }
      activeStyle={
        props.disabled
          ? undefined
          : {
              backgroundColor: props.active
                ? fl
                  ? pal.controlActive
                  : pal.accent
                : pal.controlActive,
            }
      }
    >
      <Image
        src={props.icon}
        style={{
          width: iconSize,
          height: iconSize,
          tintColor: props.disabled
            ? pal.disabledLabel
            : props.active
              ? activeTint
              : pal.label,
        }}
      />
      {props.label ? (
        <Text
          style={{
            fontSize: 12,
            fontWeight: props.active ? "600" : "500",
            color: props.disabled
              ? pal.disabledLabel
              : props.active
                ? fl
                  ? pal.label
                  : pal.onAccent
                : pal.label,
          }}
        >
          {props.label}
        </Text>
      ) : null}
    </View>
  );
}

function SidebarRow(props: {
  item: SidebarPlace;
  active: boolean;
  onPress: () => void;
}) {
  const fl = pal.isFluent;
  const active = props.active;
  const iconTint = active && !fl ? pal.onAccent : props.item.color;
  const textColor = active && !fl ? pal.onAccent : pal.label;

  return (
    <View
      role="button"
      onPress={props.onPress}
      style={{
        position: "relative",
        height: fl ? 30 : 28,
        flexDirection: "row",
        alignItems: "center",
        gap: 9,
        paddingLeft: fl ? 11 : 8,
        paddingRight: 8,
        borderRadius: fl ? 4 : 7,
        backgroundColor: active ? pal.navActiveBg : "transparent",
      }}
      hoverStyle={active ? undefined : { backgroundColor: pal.rowHover }}
    >
      {fl && active ? (
        <View
          style={{
            position: "absolute",
            left: 0,
            top: 7,
            width: 3,
            height: 16,
            borderRadius: 1.5,
            backgroundColor: pal.accent,
          }}
        />
      ) : null}
      <View
        style={{
          width: 20,
          height: 20,
          borderRadius: fl ? 4 : 5,
          backgroundColor: fl
            ? "transparent"
            : active
              ? pal.onAccentPill
              : props.item.fill,
          alignItems: "center",
          justifyContent: "center",
        }}
      >
        <Image
          src={props.item.icon}
          style={{
            width: fl ? 15 : 13,
            height: fl ? 15 : 13,
            tintColor: iconTint,
          }}
        />
      </View>
      <Text
        numberOfLines={1}
        style={{
          fontSize: 13,
          fontWeight: active ? "600" : "500",
          color: textColor,
        }}
      >
        {props.item.label}
      </Text>
    </View>
  );
}

function BreadcrumbTrail(props: {
  path: () => string;
  onNavigate: (path: string) => void;
  compact?: boolean;
}) {
  return (
    <View style={{ flexDirection: "row", alignItems: "center", gap: 2, flex: 1, minWidth: 0, overflow: "hidden" }}>
      {() => {
        const crumbs = breadcrumbs(props.path());
        return crumbs.map((c, idx) => {
          const isLast = idx === crumbs.length - 1;
          return (
            <View style={{ flexDirection: "row", alignItems: "center", gap: 2, flexShrink: isLast ? 1 : 0 }}>
              {idx > 0 ? (
                <Image
                  src={ICONS.chevronRight}
                  style={{ width: 10, height: 10, tintColor: pal.tertiaryLabel }}
                />
              ) : null}
              <View
                role="button"
                onPress={() => {
                  if (!isLast) props.onNavigate(c.path);
                }}
                style={{
                  paddingHorizontal: props.compact ? 4 : 6,
                  paddingVertical: 2,
                  borderRadius: pal.controlRadius,
                }}
                hoverStyle={isLast ? undefined : { backgroundColor: pal.rowHover }}
              >
                <Text
                  numberOfLines={1}
                  style={{
                    fontSize: 12,
                    fontWeight: isLast ? "600" : "400",
                    color: isLast ? pal.label : pal.secondaryLabel,
                  }}
                >
                  {c.label}
                </Text>
              </View>
            </View>
          );
        });
      }}
    </View>
  );
}

function InspectorRow(props: { label: string; value: string; last?: boolean }) {
  return (
    <View
      style={{
        flexDirection: "row",
        justifyContent: "space-between",
        alignItems: "center",
        paddingHorizontal: 10,
        paddingVertical: 7,
        gap: 8,
        borderBottomWidth: props.last ? 0 : 1,
        borderBottomColor: pal.hairline,
      }}
    >
      <Text style={{ fontSize: 12, color: pal.tertiaryLabel }}>{props.label}</Text>
      <Text numberOfLines={1} style={{ fontSize: 12, fontWeight: "500", color: pal.label, flexShrink: 1 }}>
        {props.value}
      </Text>
    </View>
  );
}

export function FinderBrowserWidget(props: EmbeddedComponentProps<{ path?: string }> = {}) {
  const initPath = typeof props?.params?.path === "string" && props.params.path.startsWith("/") ? props.params.path : "/";
  const currentPath = signal(initPath);
  const history = signal<string[]>([initPath]);
  const historyIndex = signal(0);

  const entries = signal<FsEntry[]>([]);
  const loading = signal(true);
  const errorMsg = signal<string | null>(null);
  const connected = signal(false);

  const searchQuery = signal("");
  const searchFocused = signal(false);
  const sortKey = signal<SortKey>("name");
  const sortAsc = signal(true);
  const showInspector = signal(true);

  const selectedName = signal<string | null>(null);
  const previewPath = signal<string | null>(null);
  const previewLoading = signal(false);
  const previewData = signal<FsReadResponse | null>(null);
  const appBundles = signal<Record<string, LaunchSpec>>({});
  const launchStatus = signal<string | null>(null);

  let listReqSeq = 0;
  let previewReqSeq = 0;
  let statusSeq = 0;

  function showLaunchStatus(msg: string) {
    const seq = ++statusSeq;
    launchStatus.set(msg);
    setTimeout(() => {
      if (seq === statusSeq) launchStatus.set(null);
    }, 3000);
  }

  function resolveLaunch(entry: FsEntry, dir: string): LaunchSpec | null {
    const full = joinPath(dir, entry.name);
    if (entry.kind === "dir") {
      return appBundles()[full] ?? null;
    }
    if (isGuiExecutableFile(entry, dir)) {
      return { kind: "native", app: full, label: entry.name };
    }
    return null;
  }

  function launchApp(spec: LaunchSpec) {
    if (!host.available()) return;
    showLaunchStatus(`Opening ${spec.label}...`);
    host
      .call("ewok.sys.launch", { path: spec.app })
      .then(() => {
        showLaunchStatus(`Launched ${spec.label}`);
      })
      .catch((err: any) => {
        showLaunchStatus(`Launch failed: ${err?.message ?? spec.label}`);
      });
  }

  /** Detect EwokOS package (`package.json`) and native EwokOS app bundles (`/apps/<name>/<name>`) under `/apps`. */
  function probeAppBundles(dir: string, list: FsEntry[], req: number) {
    if (dir !== "/apps" || !host.available()) return;
    const dirs = list.filter((e) => e.kind === "dir" && e.name !== "desktop" && e.name !== "shared");
    for (const d of dirs) {
      const full = joinPath(dir, d.name);
      if (appBundles()[full]) continue;
      finderService.actions
        .probePackage(full, d.name)
        .then((spec) => {
          if (req !== listReqSeq) return;
          if (spec) {
            appBundles.set({ ...appBundles(), [full]: spec });
          }
        })
        .catch(() => {});
    }
  }

  function loadPreview(entry: FsEntry | null, dir: string) {
    if (!entry) {
      previewPath.set(null);
      previewData.set(null);
      previewLoading.set(false);
      return;
    }
    const full = joinPath(dir, entry.name);
    previewPath.set(full);
    if (entry.kind !== "file") {
      previewData.set(null);
      previewLoading.set(false);
      return;
    }
    if (!host.available()) {
      previewData.set(null);
      previewLoading.set(false);
      return;
    }
    const req = ++previewReqSeq;
    previewLoading.set(true);
    previewData.set(null);
    host
      .call("ewok.fs.read", { path: full, max: 6144 })
      .then((res: any) => {
        if (req !== previewReqSeq) return;
        previewData.set(res as FsReadResponse);
        previewLoading.set(false);
      })
      .catch((err: any) => {
        if (req !== previewReqSeq) return;
        previewData.set({
          ok: false,
          path: full,
          error: err?.message ?? "Failed to read file",
        });
        previewLoading.set(false);
      });
  }

  function loadDir(path: string, recordHistory: boolean) {
    const normalized = path && path.startsWith("/") ? path : "/";
    currentPath.set(normalized);
    searchQuery.set("");
    selectedName.set(null);
    previewPath.set(null);
    previewData.set(null);
    previewLoading.set(false);

    if (recordHistory) {
      const idx = historyIndex();
      const nextHist = history().slice(0, idx + 1);
      if (nextHist[nextHist.length - 1] !== normalized) {
        nextHist.push(normalized);
        history.set(nextHist);
        historyIndex.set(nextHist.length - 1);
      }
    }

    if (!host.available()) {
      loading.set(false);
      connected.set(false);
      errorMsg.set("Waiting for EwokOS VFS host connection...");
      entries.set([]);
      return;
    }

    const req = ++listReqSeq;
    loading.set(true);
    errorMsg.set(null);

    host
      .call("ewok.fs.list", { path: normalized })
      .then((res: any) => {
        if (req !== listReqSeq) return;
        connected.set(true);
        loading.set(false);
        const data = res as FsListResponse;
        if (!data || !data.ok) {
          errorMsg.set(data?.error ?? "Unable to open folder");
          entries.set([]);
          return;
        }
        const list = Array.isArray(data.entries) ? data.entries : [];
        entries.set(list);
        probeAppBundles(normalized, list, req);
      })
      .catch((err: any) => {
        if (req !== listReqSeq) return;
        loading.set(false);
        errorMsg.set(err?.message ?? "VFS request failed");
        entries.set([]);
      });
  }

  function goBack() {
    const idx = historyIndex();
    if (idx <= 0) return;
    const nextIdx = idx - 1;
    historyIndex.set(nextIdx);
    loadDir(history()[nextIdx], false);
  }

  function goForward() {
    const hist = history();
    const idx = historyIndex();
    if (idx + 1 >= hist.length) return;
    const nextIdx = idx + 1;
    historyIndex.set(nextIdx);
    loadDir(hist[nextIdx], false);
  }

  function goUp() {
    const cur = currentPath();
    if (cur === "/") return;
    loadDir(parentPath(cur), true);
  }

  function toggleSort(key: SortKey) {
    if (sortKey() === key) {
      sortAsc.set(!sortAsc());
    } else {
      sortKey.set(key);
      sortAsc.set(true);
    }
  }

  function filteredAndSorted(): FsEntry[] {
    const dir = currentPath();
    const q = searchQuery().trim().toLowerCase();
    const key = sortKey();
    const asc = sortAsc();

    const list = entries().filter((e) => {
      if (!q) return true;
      return e.name.toLowerCase().includes(q);
    });

    list.sort((a, b) => {
      const aDir = a.kind === "dir" ? 0 : 1;
      const bDir = b.kind === "dir" ? 0 : 1;
      if (aDir !== bDir) return aDir - bDir;

      let cmp = 0;
      if (key === "name") {
        cmp = a.name.toLowerCase().localeCompare(b.name.toLowerCase());
      } else if (key === "size") {
        cmp = a.size - b.size;
      } else {
        const bundles = appBundles();
        const ka = describeEntry(a, dir, bundles).kindLabel;
        const kb = describeEntry(b, dir, bundles).kindLabel;
        cmp = ka.localeCompare(kb) || a.name.toLowerCase().localeCompare(b.name.toLowerCase());
      }
      return asc ? cmp : -cmp;
    });
    return list;
  }

  function activateEntry(entry: FsEntry, dir: string) {
    const spec = resolveLaunch(entry, dir);
    if (spec) {
      launchApp(spec);
      return;
    }
    if (entry.kind === "dir") {
      loadDir(joinPath(dir, entry.name), true);
    }
  }

  function onRowPress(entry: FsEntry, e?: { clickCount?: number }) {
    const dir = currentPath();
    if ((e?.clickCount ?? 1) >= 2) {
      activateEntry(entry, dir);
      return;
    }
    selectedName.set(entry.name);
    loadPreview(entry, dir);
  }

  function handleSearchSubmit(text?: string) {
    if (typeof text === "string") searchQuery.set(text);
    const list = filteredAndSorted();
    if (list.length === 0) {
      selectedName.set(null);
      loadPreview(null, currentPath());
      return;
    }
    const dir = currentPath();
    const cur = list.find((e) => e.name === selectedName());
    if (list.length === 1 && list[0].kind === "dir") {
      loadDir(joinPath(dir, list[0].name), true);
      return;
    }
    const target = cur ?? list[0];
    selectedName.set(target.name);
    loadPreview(target, dir);
  }

  function handleKeyDown(e: { key?: string; code?: string }) {
    const key = e?.key ?? e?.code ?? "";
    if (key === "Escape") {
      if (searchQuery().length > 0) {
        searchQuery.set("");
      }
      return;
    }
    if (searchFocused()) return;
    const list = filteredAndSorted();
    if (key === "ArrowDown" || key === "ArrowUp") {
      if (list.length === 0) return;
      const curIdx = list.findIndex((item) => item.name === selectedName());
      const nextIdx =
        key === "ArrowDown"
          ? curIdx < 0
            ? 0
            : Math.min(list.length - 1, curIdx + 1)
          : curIdx <= 0
            ? 0
            : curIdx - 1;
      const next = list[nextIdx];
      selectedName.set(next.name);
      loadPreview(next, currentPath());
      return;
    }
    if (key === "Enter") {
      const sel = list.find((item) => item.name === selectedName());
      if (sel) {
        activateEntry(sel, currentPath());
      }
      return;
    }
    if (key === "Backspace") {
      goUp();
    }
  }

  function selectSidebar(path: string) {
    if (currentPath() === path) {
      loadDir(path, false);
    } else {
      loadDir(path, true);
    }
  }

  createThemeStore({
    syncBackdrop: true,
    onChange: (tok) => applyTokens(tok),
  });

  const vp = createResponsive({
    defaultWidth: 920,
    defaultHeight: 580,
    onChange: (w) => {
      if (w < 840 && !inspectorUserToggled) {
        showInspector.set(false);
      } else if (w >= 900 && !inspectorUserToggled) {
        showInspector.set(true);
      }
    },
  });
  let inspectorUserToggled = false;
  const toggleInspector = () => {
    inspectorUserToggled = true;
    showInspector.set(!showInspector());
  };

  setupAppState<{
    cwd?: string;
    selectedName?: string | null;
    searchQuery?: string;
    sortAsc?: boolean;
  }>({
    capture: () => ({
      cwd: currentPath(),
      selectedName: selectedName(),
      searchQuery: searchQuery(),
      sortAsc: sortAsc(),
    }),
    restore: (st) => {
      if (typeof st.sortAsc === "boolean") sortAsc.set(st.sortAsc);
      if (typeof st.searchQuery === "string") searchQuery.set(st.searchQuery);
      if (typeof st.cwd === "string" && st.cwd.startsWith("/")) {
        loadDir(st.cwd, false);
      }
      if (typeof st.selectedName === "string") {
        selectedName.set(st.selectedName);
      }
    },
  });

  if (host.available()) {
    host.on("ewok.connected", () => {
      connected.set(true);
      loadDir(currentPath(), false);
    });
  }
  loadDir(initPath, false);

  const ctrl = useEntityControl({
    entityId: "os.widget.FinderBrowser",
    entityType: "widget",
    getState: () => {
      const dir = currentPath();
      const sel = selectedName() ?? "";
      return {
        cwd: dir,
        selected: sel,
        selectedPath: sel ? joinPath(dir, sel) : dir,
        itemCount: entries().length,
      };
    },
    controlParams: [
      { key: "navigate", description: "Navigate to directory path" },
    ],
    control: (action, payload) => {
      if (action === "navigate" && typeof payload.path === "string" && payload.path.startsWith("/")) {
        loadDir(payload.path, true);
        return { ok: true, changed: true };
      }
      return { ok: false, error: `unknown action '${action}'` };
    },
  });

  effect(() => {
    currentPath();
    selectedName();
    entries();
    ctrl.publishState();
  });

  function renderStatusText(): string {
    const msg = launchStatus();
    if (msg) return msg;
    const total = entries().length;
    const shown = filteredAndSorted().length;
    const dirs = entries().filter((e) => e.kind === "dir").length;
    if (searchQuery().trim()) {
      return `${shown} of ${total} items`;
    }
    return `${total} ${total === 1 ? "item" : "items"} · ${dirs} ${dirs === 1 ? "folder" : "folders"}`;
  }

  return (
    <View
      onLayout={vp.onLayout}
      style={{ flex: 1, width: "100%", height: "100%" }}
    >
      {() => {
        void themeRev();
        const fl = pal.isFluent;
        const compact = vp.width() < 680;
        const showKindCol = vp.width() >= 600;
        const sidebarW = vp.width() < 920 ? 164 : 184;
        const inspectorW = vp.width() < 920 ? 222 : 248;
        const fullWidthInspector = compact && showInspector();

        // ── Shared Left Sidebar (macOS Source List vs. Win11 Navigation Pane) ──
        const sidebarNode = !compact ? (
          <View
            style={{
              width: sidebarW,
              backgroundColor: pal.sidebarBg,
              borderRightWidth: 1,
              borderRightColor: pal.hairline,
              paddingTop: fl ? 10 : 12,
              paddingBottom: 10,
              paddingHorizontal: 8,
              flexDirection: "column",
              justifyContent: "space-between",
            }}
          >
            <View style={{ flexDirection: "column", gap: fl ? 12 : 14 }}>
              {/* Favorites / Quick access */}
              <View style={{ flexDirection: "column", gap: 2 }}>
                <Text
                  style={{
                    fontSize: 11,
                    fontWeight: "600",
                    color: pal.tertiaryLabel,
                    paddingHorizontal: 8,
                    paddingBottom: 3,
                  }}
                >
                  {fl ? "Quick access" : "Favorites"}
                </Text>
                {() => {
                  const cur = currentPath();
                  return getFavorites().map((item) => (
                    <SidebarRow
                      item={item}
                      active={cur === item.path}
                      onPress={() => selectSidebar(item.path)}
                    />
                  ));
                }}
              </View>

              {/* Locations / This PC */}
              <View style={{ flexDirection: "column", gap: 2 }}>
                <Text
                  style={{
                    fontSize: 11,
                    fontWeight: "600",
                    color: pal.tertiaryLabel,
                    paddingHorizontal: 8,
                    paddingBottom: 3,
                  }}
                >
                  {fl ? "This PC" : "Locations"}
                </Text>
                {() => {
                  const cur = currentPath();
                  return getLocations().map((item) => (
                    <SidebarRow
                      item={item}
                      active={cur === item.path}
                      onPress={() => selectSidebar(item.path)}
                    />
                  ));
                }}
              </View>
            </View>

            {/* Bottom Volume Card */}
            <View
              style={{
                backgroundColor: pal.groupBg,
                borderRadius: pal.cardRadius,
                borderWidth: 1,
                borderColor: pal.hairline,
                paddingHorizontal: 10,
                paddingVertical: 8,
                flexDirection: "column",
                gap: 4,
              }}
            >
              <View style={{ flexDirection: "row", alignItems: "center", gap: 7 }}>
                {() => (
                  <View
                    style={{
                      width: 7,
                      height: 7,
                      borderRadius: 4,
                      backgroundColor: connected() ? pal.green : pal.orange,
                    }}
                  />
                )}
                <Text style={{ fontSize: 12, fontWeight: "600", color: pal.label }}>
                  {fl ? "EwokOS (/)" : "EwokOS HD"}
                </Text>
              </View>
              {fl ? (
                <View
                  style={{
                    height: 3,
                    borderRadius: 1.5,
                    backgroundColor: pal.isLight ? "#00000014" : "#FFFFFF14",
                    overflow: "hidden",
                  }}
                >
                  <View
                    style={{
                      width: "42%",
                      height: 3,
                      borderRadius: 1.5,
                      backgroundColor: pal.accent,
                    }}
                  />
                </View>
              ) : null}
              <Text style={{ fontSize: 11, color: pal.secondaryLabel }}>
                {() => (connected() ? "ext3 · Live VFS Ready" : "Connecting to VFS...")}
              </Text>
            </View>
          </View>
        ) : null;

        // ── Search Filter Field (shared between macOS & Win11 toolbars) ──
        const searchField = (
          <View style={{ flexDirection: "row", alignItems: "center", gap: 5, flex: compact ? 1 : undefined }}>
            <View
              style={{
                flex: compact ? 1 : undefined,
                width: compact ? undefined : vp.width() < 920 ? 148 : 186,
                height: 30,
                backgroundColor: pal.fieldBg,
                borderRadius: pal.controlRadius,
                borderWidth: 1,
                borderColor: searchFocused() ? pal.accent : pal.fieldBorder,
                paddingLeft: 8,
                paddingRight: 4,
                flexDirection: "row",
                alignItems: "center",
                gap: 6,
              }}
            >
              <Image
                src={ICONS.search}
                style={{ width: 13, height: 13, tintColor: pal.tertiaryLabel }}
              />
              <Input
                value={searchQuery()}
                onChange={({ value }: { value: string }) => searchQuery.set(value)}
                onSubmit={({ text }: { text: string }) => handleSearchSubmit(text)}
                onFocus={() => searchFocused.set(true)}
                onBlur={() => searchFocused.set(false)}
                placeholder="Filter folder..."
                style={{
                  flex: 1,
                  height: 26,
                  backgroundColor: "transparent",
                  borderWidth: 0,
                  paddingHorizontal: 0,
                  fontSize: 12,
                  color: pal.label,
                }}
              />
              {() =>
                searchQuery().length > 0 ? (
                  <View
                    role="button"
                    accessibilityLabel="Clear filter"
                    onPress={() => searchQuery.set("")}
                    style={{
                      width: 20,
                      height: 20,
                      borderRadius: pal.controlRadius,
                      backgroundColor: pal.controlBg,
                      alignItems: "center",
                      justifyContent: "center",
                    }}
                    hoverStyle={{ backgroundColor: pal.controlHover }}
                  >
                    <Text style={{ fontSize: 12, fontWeight: "600", color: pal.secondaryLabel }}>
                      ×
                    </Text>
                  </View>
                ) : null
              }
            </View>
          </View>
        );

        // ── Compact Phone Quick-Location Chips ──
        const compactChips = compact ? (
          <Scroll horizontal={true} scrollbar={false} style={{ width: "100%", height: 30 }}>
            <View style={{ flexDirection: "row", alignItems: "center", gap: 6, paddingRight: 8 }}>
              {[...getFavorites(), ...getLocations()].map((item) => {
                const active = currentPath() === item.path;
                return (
                  <View
                    key={item.path}
                    role="button"
                    onPress={() => {
                      if (fullWidthInspector) showInspector.set(false);
                      selectSidebar(item.path);
                    }}
                    style={{
                      paddingHorizontal: 10,
                      height: 26,
                      flexShrink: 0,
                      borderRadius: fl ? 4 : 13,
                      backgroundColor: active ? pal.accent : pal.controlBg,
                      alignItems: "center",
                      justifyContent: "center",
                    }}
                  >
                    <Text
                      numberOfLines={1}
                      style={{
                        fontSize: 12,
                        fontWeight: active ? "600" : "500",
                        color: active ? pal.onAccent : pal.label,
                      }}
                    >
                      {item.label}
                    </Text>
                  </View>
                );
              })}
            </View>
          </Scroll>
        ) : null;

        // ── Top Toolbar: Win11 Fluent Address Bar vs. macOS Unified Toolbar ──
        const toolbarNode = fl ? (
          <View
            style={{
              backgroundColor: pal.toolbarBg,
              borderBottomWidth: 1,
              borderBottomColor: pal.hairline,
              paddingHorizontal: compact ? 10 : 12,
              paddingVertical: compact ? 8 : 0,
              height: compact ? undefined : 46,
              flexDirection: compact ? "column" : "row",
              alignItems: compact ? "stretch" : "center",
              gap: 8,
            }}
          >
            {/* Row 1 (or left): Ghost Fluent Nav Controls + Inset Address Bar */}
            <View style={{ flexDirection: "row", alignItems: "center", gap: 4, flex: 1, minWidth: 0 }}>
              {() => (
                <ToolbarIconButton
                  icon={ICONS.arrowLeft}
                  size={14}
                  width={28}
                  ghost
                  disabled={historyIndex() <= 0}
                  onPress={goBack}
                />
              )}
              {!compact ? (
                () => (
                  <ToolbarIconButton
                    icon={ICONS.arrowRight}
                    size={14}
                    width={28}
                    ghost
                    disabled={historyIndex() + 1 >= history().length}
                    onPress={goForward}
                  />
                )
              ) : null}
              {() => (
                <ToolbarIconButton
                  icon={ICONS.arrowUp}
                  size={14}
                  width={28}
                  ghost
                  disabled={currentPath() === "/"}
                  onPress={goUp}
                />
              )}
              <ToolbarIconButton
                icon={ICONS.refresh}
                size={14}
                width={28}
                ghost
                onPress={() => loadDir(currentPath(), false)}
              />

              {/* Fluent Inset Address Bar with Live Clickable Breadcrumbs */}
              <View
                style={{
                  flex: 1,
                  minWidth: 0,
                  height: 30,
                  marginLeft: 4,
                  paddingHorizontal: 8,
                  borderRadius: pal.controlRadius,
                  backgroundColor: pal.addressBg,
                  borderWidth: 1,
                  borderColor: pal.fieldBorder,
                  flexDirection: "row",
                  alignItems: "center",
                  gap: 6,
                }}
              >
                <Image
                  src={ICONS.folder}
                  style={{ width: 14, height: 14, tintColor: pal.folderColor }}
                />
                <BreadcrumbTrail
                  path={currentPath}
                  onNavigate={(p) => loadDir(p, true)}
                  compact={compact}
                />
              </View>

              {compact ? (
                () => (
                  <ToolbarIconButton
                    icon={ICONS.details}
                    size={14}
                    width={28}
                    ghost
                    active={showInspector()}
                    onPress={toggleInspector}
                  />
                )
              ) : null}
            </View>

            {/* Right (or Row 2 on compact): Fluent Search Box + Details Toggle */}
            <View style={{ flexDirection: "row", alignItems: "center", gap: 6 }}>
              {searchField}
              {!compact ? (
                () => (
                  <ToolbarIconButton
                    icon={ICONS.details}
                    label="Details"
                    size={14}
                    ghost
                    active={showInspector()}
                    onPress={toggleInspector}
                  />
                )
              ) : null}
            </View>

            {compactChips}
          </View>
        ) : (
          <View
            style={{
              backgroundColor: pal.toolbarBg,
              borderBottomWidth: 1,
              borderBottomColor: pal.hairline,
              paddingHorizontal: compact ? 10 : 12,
              paddingVertical: compact ? 8 : 0,
              height: compact ? undefined : 46,
              flexDirection: compact ? "column" : "row",
              alignItems: compact ? "stretch" : "center",
              justifyContent: "space-between",
              gap: 8,
            }}
          >
            {/* Left: Segmented Back/Forward + Up + Folder Title */}
            <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 6, flex: 1, minWidth: 0 }}>
              <View style={{ flexDirection: "row", alignItems: "center", gap: 6, flex: 1, minWidth: 0 }}>
                {/* Grouped macOS Back / Forward control */}
                <View
                  style={{
                    flexDirection: "row",
                    alignItems: "center",
                    backgroundColor: pal.controlBg,
                    borderWidth: 1,
                    borderColor: pal.controlBorder,
                    borderRadius: pal.controlRadius,
                    overflow: "hidden",
                  }}
                >
                  {() => {
                    const dis = historyIndex() <= 0;
                    return (
                      <View
                        role="button"
                        onPress={() => {
                          if (!dis) goBack();
                        }}
                        style={{
                          width: 28,
                          height: 26,
                          alignItems: "center",
                          justifyContent: "center",
                          opacity: dis ? 0.38 : 1,
                        }}
                        hoverStyle={dis ? undefined : { backgroundColor: pal.controlHover }}
                        activeStyle={dis ? undefined : { backgroundColor: pal.controlActive }}
                      >
                        <Image
                          src={ICONS.chevronLeft}
                          style={{ width: 14, height: 14, tintColor: dis ? pal.disabledLabel : pal.label }}
                        />
                      </View>
                    );
                  }}
                  {!compact ? (
                    <>
                      <View style={{ width: 1, height: 14, backgroundColor: pal.hairline }} />
                      {() => {
                        const dis = historyIndex() + 1 >= history().length;
                        return (
                          <View
                            role="button"
                            onPress={() => {
                              if (!dis) goForward();
                            }}
                            style={{
                              width: 28,
                              height: 26,
                              alignItems: "center",
                              justifyContent: "center",
                              opacity: dis ? 0.38 : 1,
                            }}
                            hoverStyle={dis ? undefined : { backgroundColor: pal.controlHover }}
                            activeStyle={dis ? undefined : { backgroundColor: pal.controlActive }}
                          >
                            <Image
                              src={ICONS.chevronRight}
                              style={{ width: 14, height: 14, tintColor: dis ? pal.disabledLabel : pal.label }}
                            />
                          </View>
                        );
                      }}
                    </>
                  ) : null}
                </View>

                {() => (
                  <ToolbarIconButton
                    icon={ICONS.arrowUp}
                    size={14}
                    width={28}
                    ghost={false}
                    disabled={currentPath() === "/"}
                    onPress={goUp}
                  />
                )}
                <View style={{ width: 2 }} />
                <Text numberOfLines={1} style={{ fontSize: 15, fontWeight: "700", color: pal.label, flex: 1 }}>
                  {() => folderTitle(currentPath())}
                </Text>
              </View>

              {compact ? (
                <View style={{ flexDirection: "row", alignItems: "center", gap: 6 }}>
                  <ToolbarIconButton
                    icon={ICONS.refresh}
                    size={14}
                    width={28}
                    ghost={false}
                    onPress={() => loadDir(currentPath(), false)}
                  />
                  {() => (
                    <ToolbarIconButton
                      icon={ICONS.inspector}
                      size={14}
                      width={28}
                      ghost={false}
                      active={showInspector()}
                      onPress={toggleInspector}
                    />
                  )}
                </View>
              ) : null}
            </View>

            {/* Right: Search Filter + Refresh + Inspector Toggle */}
            <View style={{ flexDirection: "row", alignItems: "center", gap: 6 }}>
              {searchField}
              {!compact ? (
                <>
                  <ToolbarIconButton
                    icon={ICONS.refresh}
                    size={14}
                    width={28}
                    ghost={false}
                    onPress={() => loadDir(currentPath(), false)}
                  />
                  {() => (
                    <ToolbarIconButton
                      icon={ICONS.inspector}
                      size={14}
                      width={28}
                      ghost={false}
                      active={showInspector()}
                      onPress={toggleInspector}
                    />
                  )}
                </>
              ) : null}
            </View>

            {compactChips}
          </View>
        );

        // ── Main Workspace: File List + Right Inspector / Details Pane ──
        const workspaceNode = (
          <View style={{ flex: 1, flexDirection: "row", minWidth: 0, backgroundColor: pal.listBg }}>
            {/* File List Column */}
            {!fullWidthInspector ? (
              <View style={{ flex: 1, minWidth: 0, flexDirection: "column", backgroundColor: pal.listBg }}>
                {/* Sortable Column Headers */}
                <View
                  style={{
                    height: fl ? 30 : 28,
                    backgroundColor: pal.headerBg,
                    borderBottomWidth: 1,
                    borderBottomColor: pal.hairline,
                    paddingLeft: fl ? 19 : 16,
                    paddingRight: 16,
                    flexDirection: "row",
                    alignItems: "center",
                  }}
                >
                  <View
                    role="button"
                    onPress={() => toggleSort("name")}
                    style={{ flex: 1, flexDirection: "row", alignItems: "center", gap: 4 }}
                  >
                    <Text style={{ fontSize: 11, fontWeight: "600", color: pal.secondaryLabel }}>
                      Name
                    </Text>
                    {() =>
                      sortKey() === "name" ? (
                        <Image
                          src={sortAsc() ? ICONS.sortUp : ICONS.sortDown}
                          style={{ width: 11, height: 11, tintColor: pal.secondaryLabel }}
                        />
                      ) : null
                    }
                  </View>
                  {showKindCol ? (
                    <View
                      role="button"
                      onPress={() => toggleSort("kind")}
                      style={{
                        width: 136,
                        paddingLeft: fl ? 10 : 0,
                        borderLeftWidth: fl ? 1 : 0,
                        borderLeftColor: pal.colDivider,
                        flexDirection: "row",
                        alignItems: "center",
                        gap: 4,
                      }}
                    >
                      <Text style={{ fontSize: 11, fontWeight: "600", color: pal.secondaryLabel }}>
                        {fl ? "Type" : "Kind"}
                      </Text>
                      {() =>
                        sortKey() === "kind" ? (
                          <Image
                            src={sortAsc() ? ICONS.sortUp : ICONS.sortDown}
                            style={{ width: 11, height: 11, tintColor: pal.secondaryLabel }}
                          />
                        ) : null
                      }
                    </View>
                  ) : null}
                  <View
                    role="button"
                    onPress={() => toggleSort("size")}
                    style={{
                      width: 78,
                      paddingLeft: fl ? 10 : 0,
                      borderLeftWidth: fl ? 1 : 0,
                      borderLeftColor: pal.colDivider,
                      flexDirection: "row",
                      alignItems: "center",
                      justifyContent: "flex-end",
                      gap: 4,
                    }}
                  >
                    <Text style={{ fontSize: 11, fontWeight: "600", color: pal.secondaryLabel }}>
                      Size
                    </Text>
                    {() =>
                      sortKey() === "size" ? (
                        <Image
                          src={sortAsc() ? ICONS.sortUp : ICONS.sortDown}
                          style={{ width: 11, height: 11, tintColor: pal.secondaryLabel }}
                        />
                      ) : null
                    }
                  </View>
                </View>

                {/* Scrollable Directory Entries */}
                <Scroll scrollbar={false} style={{ flex: 1, paddingHorizontal: 8, paddingVertical: 6 }}>
                  {() => {
                    if (loading()) {
                      return (
                        <View
                          style={{
                            paddingVertical: 40,
                            alignItems: "center",
                            justifyContent: "center",
                            gap: 6,
                          }}
                        >
                          <Text style={{ fontSize: 14, fontWeight: "600", color: pal.label }}>
                            Reading EwokOS VFS...
                          </Text>
                          <Text style={{ fontSize: 12, color: pal.secondaryLabel }}>
                            {currentPath()}
                          </Text>
                        </View>
                      );
                    }

                    const err = errorMsg();
                    if (err) {
                      return (
                        <View
                          style={{
                            margin: 12,
                            padding: 14,
                            borderRadius: pal.cardRadius,
                            backgroundColor: pal.redFill,
                            borderWidth: 1,
                            borderColor: pal.red,
                            flexDirection: "column",
                            gap: 5,
                          }}
                        >
                          <Text style={{ fontSize: 13, fontWeight: "600", color: pal.label }}>
                            Cannot Open "{currentPath()}"
                          </Text>
                          <Text style={{ fontSize: 12, color: pal.secondaryLabel }}>{err}</Text>
                        </View>
                      );
                    }

                    const list = filteredAndSorted();
                    const dir = currentPath();
                    const sel = selectedName();

                    if (list.length === 0) {
                      return (
                        <View
                          style={{
                            paddingVertical: 48,
                            alignItems: "center",
                            justifyContent: "center",
                            gap: 6,
                          }}
                        >
                          <Text style={{ fontSize: 14, fontWeight: "600", color: pal.secondaryLabel }}>
                            {searchQuery().trim()
                              ? "No matching items"
                              : "This folder is empty"}
                          </Text>
                          <Text style={{ fontSize: 12, color: pal.tertiaryLabel }}>
                            {dir}
                          </Text>
                        </View>
                      );
                    }

                    return (
                      <View style={{ flexDirection: "column", gap: 2 }}>
                        {list.map((entry, idx) => {
                          const selected = sel === entry.name;
                          const vis = describeEntry(entry, dir, appBundles());
                          const rowBg = selected
                            ? pal.selRowBg
                            : idx % 2 === 1
                              ? pal.zebraBg
                              : "transparent";
                          const iconTint = selected && !fl ? pal.onAccent : vis.color;

                          return (
                            <View
                              role="button"
                              onPress={(e: { clickCount?: number }) => onRowPress(entry, e)}
                              style={{
                                position: "relative",
                                height: 32,
                                borderRadius: pal.rowRadius,
                                paddingLeft: fl ? 11 : 8,
                                paddingRight: 8,
                                backgroundColor: rowBg,
                                borderWidth: 1,
                                borderColor: selected ? pal.selRowBorder : "transparent",
                                flexDirection: "row",
                                alignItems: "center",
                              }}
                              hoverStyle={selected ? undefined : { backgroundColor: pal.rowHover }}
                            >
                              {fl && selected ? (
                                <View
                                  style={{
                                    position: "absolute",
                                    left: 0,
                                    top: 7,
                                    width: 3,
                                    height: 16,
                                    borderRadius: 1.5,
                                    backgroundColor: pal.accent,
                                  }}
                                />
                              ) : null}

                              {/* Icon + File Name */}
                              <View
                                style={{
                                  flex: 1,
                                  minWidth: 0,
                                  overflow: "hidden",
                                  flexDirection: "row",
                                  alignItems: "center",
                                  gap: 9,
                                  paddingRight: 8,
                                }}
                              >
                                <View
                                  style={{
                                    width: 22,
                                    height: 22,
                                    borderRadius: fl ? 4 : 5,
                                    backgroundColor: fl
                                      ? "transparent"
                                      : selected
                                        ? pal.selRowIconBg
                                        : vis.fill,
                                    alignItems: "center",
                                    justifyContent: "center",
                                  }}
                                >
                                  <Image
                                    src={vis.icon}
                                    style={{
                                      width: fl ? 16 : 14,
                                      height: fl ? 16 : 14,
                                      tintColor: iconTint,
                                    }}
                                  />
                                </View>
                                <Text
                                  numberOfLines={1}
                                  style={{
                                    fontSize: 13,
                                    fontWeight: selected || entry.kind === "dir" ? "600" : "400",
                                    color: selected ? pal.selRowText : pal.label,
                                  }}
                                >
                                  {entry.name}
                                </Text>
                              </View>

                              {/* Kind / Type */}
                              {showKindCol ? (
                                <View style={{ width: 136, paddingLeft: fl ? 10 : 0 }}>
                                  <Text
                                    numberOfLines={1}
                                    style={{
                                      fontSize: 12,
                                      color: selected ? pal.selRowSub : pal.secondaryLabel,
                                    }}
                                  >
                                    {vis.kindLabel}
                                  </Text>
                                </View>
                              ) : null}

                              {/* Size */}
                              <View style={{ width: 78, alignItems: "flex-end" }}>
                                <Text
                                  numberOfLines={1}
                                  style={{
                                    fontSize: 12,
                                    color: selected ? pal.selRowSub : pal.tertiaryLabel,
                                  }}
                                >
                                  {entry.kind === "dir" ? "--" : formatBytes(entry.size)}
                                </Text>
                              </View>
                            </View>
                          );
                        })}
                      </View>
                    );
                  }}
                </Scroll>
              </View>
            ) : null}

            {/* Right Quick Look (macOS) / Details (Win11) Pane */}
            {() => {
              if (!showInspector()) return null;
              const dir = currentPath();
              const sel = selectedName();
              const entry = entries().find((e) => e.name === sel) ?? null;

              const paneStyle = {
                width: fullWidthInspector ? undefined : inspectorW,
                flex: fullWidthInspector ? 1 : undefined,
                backgroundColor: pal.inspectorBg,
                borderLeftWidth: fullWidthInspector ? 0 : 1,
                borderLeftColor: pal.hairline,
                padding: 14,
                flexDirection: "column" as const,
                gap: 10,
              };

              if (!entry) {
                const total = entries().length;
                const dirs = entries().filter((e) => e.kind === "dir").length;
                const files = total - dirs;
                return (
                  <View style={paneStyle}>
                    {fl ? (
                      <Text style={{ fontSize: 12, fontWeight: "600", color: pal.secondaryLabel }}>
                        Details
                      </Text>
                    ) : null}
                    <View style={{ alignItems: "center", paddingTop: fl ? 2 : 6, gap: 7 }}>
                      <View
                        style={{
                          width: 54,
                          height: 48,
                          borderRadius: fl ? 6 : 12,
                          backgroundColor: fl ? pal.groupBg : pal.folderFill,
                          borderWidth: 1,
                          borderColor: fl ? pal.hairline : pal.folderColor,
                          alignItems: "center",
                          justifyContent: "center",
                        }}
                      >
                        <Image
                          src={ICONS.folder}
                          style={{ width: 28, height: 28, tintColor: pal.folderColor }}
                        />
                      </View>
                      <Text numberOfLines={1} style={{ fontSize: 15, fontWeight: "700", color: pal.label }}>
                        {folderTitle(dir)}
                      </Text>
                      <Text style={{ fontSize: 12, color: pal.secondaryLabel }}>
                        {`${total} ${total === 1 ? "item" : "items"} · ${dirs} ${dirs === 1 ? "folder" : "folders"}, ${files} ${files === 1 ? "file" : "files"}`}
                      </Text>
                    </View>

                    <View
                      style={{
                        backgroundColor: pal.groupBg,
                        borderRadius: pal.cardRadius,
                        borderWidth: 1,
                        borderColor: pal.hairline,
                        flexDirection: "column",
                      }}
                    >
                      <InspectorRow label={fl ? "Type" : "Kind"} value={fl ? "File folder" : "Folder"} />
                      <InspectorRow label={fl ? "Location" : "Where"} value={dir} />
                      <InspectorRow label="Filesystem" value="EwokOS VFS" last />
                    </View>

                    <Text
                      style={{
                        fontSize: 12,
                        color: pal.tertiaryLabel,
                        paddingHorizontal: 2,
                      }}
                    >
                      {fl
                        ? "Select a file to view properties and preview, or double-click a folder to open."
                        : "Select a file for live Quick Look preview, or double-click a folder to open it."}
                    </Text>
                  </View>
                );
              }

              const vis = describeEntry(entry, dir, appBundles());
              const launchSpec = resolveLaunch(entry, dir);
              const full = joinPath(dir, entry.name);
              const pv = previewData();
              const pvLoading = previewLoading();

              return (
                <View style={paneStyle}>
                  {fl ? (
                    <Text style={{ fontSize: 12, fontWeight: "600", color: pal.secondaryLabel }}>
                      Details
                    </Text>
                  ) : null}

                  {/* Hero Tile + Name */}
                  <View style={{ alignItems: "center", gap: 6, paddingTop: 2 }}>
                    <View
                      style={{
                        width: 52,
                        height: 46,
                        borderRadius: fl ? 6 : 12,
                        backgroundColor: fl ? pal.groupBg : vis.fill,
                        borderWidth: 1,
                        borderColor: fl ? pal.hairline : vis.color,
                        alignItems: "center",
                        justifyContent: "center",
                      }}
                    >
                      <Image
                        src={vis.icon}
                        style={{ width: 26, height: 26, tintColor: vis.color }}
                      />
                    </View>
                    <Text numberOfLines={1} style={{ fontSize: 14, fontWeight: "700", color: pal.label }}>
                      {entry.name}
                    </Text>
                    <Text style={{ fontSize: 12, color: pal.secondaryLabel }}>
                      {entry.kind === "dir"
                        ? vis.kindLabel
                        : `${vis.kindLabel} · ${formatBytes(entry.size)}`}
                    </Text>
                  </View>

                  {/* Primary Actions */}
                  {launchSpec ? (
                    <View style={{ flexDirection: "column", gap: 6 }}>
                      <View
                        role="button"
                        onPress={() => launchApp(launchSpec)}
                        style={{
                          height: 30,
                          borderRadius: pal.controlRadius,
                          backgroundColor: pal.accent,
                          alignItems: "center",
                          justifyContent: "center",
                        }}
                      >
                        <Text style={{ fontSize: 12, fontWeight: "600", color: pal.onAccent }}>
                          Open App
                        </Text>
                      </View>
                      {entry.kind === "dir" ? (
                        <View
                          role="button"
                          onPress={() => loadDir(full, true)}
                          style={{
                            height: 28,
                            borderRadius: pal.controlRadius,
                            backgroundColor: pal.controlBg,
                            borderWidth: 1,
                            borderColor: pal.controlBorder,
                            alignItems: "center",
                            justifyContent: "center",
                          }}
                          hoverStyle={{ backgroundColor: pal.controlHover }}
                          activeStyle={{ backgroundColor: pal.controlActive }}
                        >
                          <Text style={{ fontSize: 12, fontWeight: "500", color: pal.label }}>
                            Browse Files
                          </Text>
                        </View>
                      ) : null}
                    </View>
                  ) : entry.kind === "dir" ? (
                    <View
                      role="button"
                      onPress={() => loadDir(full, true)}
                      style={{
                        height: 30,
                        borderRadius: pal.controlRadius,
                        backgroundColor: pal.accent,
                        alignItems: "center",
                        justifyContent: "center",
                      }}
                    >
                      <Text style={{ fontSize: 12, fontWeight: "600", color: pal.onAccent }}>
                        Open Folder
                      </Text>
                    </View>
                  ) : null}

                  {/* Metadata Card */}
                  <View
                    style={{
                      backgroundColor: pal.groupBg,
                      borderRadius: pal.cardRadius,
                      borderWidth: 1,
                      borderColor: pal.hairline,
                      flexDirection: "column",
                    }}
                  >
                    <InspectorRow label={fl ? "Type" : "Kind"} value={vis.kindLabel} />
                    <InspectorRow
                      label="Size"
                      value={entry.kind === "dir" ? "--" : formatBytes(entry.size)}
                    />
                    <InspectorRow label={fl ? "Permissions" : "Mode"} value={formatMode(entry.mode, entry.kind)} />
                    <InspectorRow label={fl ? "Location" : "Path"} value={full} last />
                  </View>

                  {/* Quick Look / Preview */}
                  {entry.kind === "file" ? (
                    <View style={{ flex: 1, minHeight: 90, flexDirection: "column", gap: 6 }}>
                      <View
                        style={{
                          flexDirection: "row",
                          justifyContent: "space-between",
                          alignItems: "center",
                          paddingHorizontal: 2,
                        }}
                      >
                        <Text
                          style={{
                            fontSize: 12,
                            fontWeight: "600",
                            color: pal.secondaryLabel,
                          }}
                        >
                          {fl ? "Preview" : "Quick Look"}
                        </Text>
                        {pv?.truncated ? (
                          <Text style={{ fontSize: 11, color: pal.orange }}>First 6 KB</Text>
                        ) : null}
                      </View>
                      <Scroll
                        scrollbar={false}
                        style={{
                          flex: 1,
                          backgroundColor: fl ? pal.listBg : pal.fieldBg,
                          borderRadius: pal.cardRadius,
                          borderWidth: 1,
                          borderColor: pal.hairline,
                          padding: 10,
                        }}
                      >
                        {pvLoading ? (
                          <Text style={{ fontSize: 12, color: pal.tertiaryLabel }}>
                            Loading preview...
                          </Text>
                        ) : !pv ? (
                          <Text style={{ fontSize: 12, color: pal.tertiaryLabel }}>
                            No preview available.
                          </Text>
                        ) : !pv.ok ? (
                          <Text style={{ fontSize: 12, color: pal.orange }}>
                            {pv.error ?? "Unable to preview file."}
                          </Text>
                        ) : pv.binary ? (
                          <View style={{ flexDirection: "column", gap: 6 }}>
                            <Text style={{ fontSize: 12, fontWeight: "600", color: pal.indigo }}>
                              {pv.hex?.startsWith("7f 45 4c 46")
                                ? "ELF Executable (aarch64)"
                                : "Binary Data"}
                            </Text>
                            <Text style={{ fontSize: 11, color: pal.secondaryLabel }}>
                              Header (48 bytes hex):
                            </Text>
                            <Text style={{ fontSize: 11, color: pal.label }}>
                              {pv.hex ?? ""}
                            </Text>
                          </View>
                        ) : (
                          <Text style={{ fontSize: 12, color: pal.label }}>
                            {pv.text && pv.text.length > 0 ? pv.text : "(empty file)"}
                          </Text>
                        )}
                      </Scroll>
                    </View>
                  ) : entry.kind !== "dir" ? (
                    <View
                      style={{
                        backgroundColor: pal.groupBg,
                        borderRadius: pal.cardRadius,
                        borderWidth: 1,
                        borderColor: pal.hairline,
                        padding: 10,
                      }}
                    >
                      <Text style={{ fontSize: 12, color: pal.secondaryLabel }}>
                        EwokOS kernel VFS node ({entry.kind}). Direct read is skipped to avoid blocking device drivers.
                      </Text>
                    </View>
                  ) : null}
                </View>
              );
            }}
          </View>
        );

        // ── Bottom Status / Path Bar ──
        const statusBarNode = (
          <View
            style={{
              height: fl ? 26 : 28,
              backgroundColor: pal.statusBg,
              borderTopWidth: 1,
              borderTopColor: pal.hairline,
              paddingHorizontal: 12,
              flexDirection: "row",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 12,
            }}
          >
            {fl ? (
              <>
                <Text numberOfLines={1} style={{ fontSize: 11, color: pal.secondaryLabel }}>
                  {renderStatusText}
                </Text>
                <Text numberOfLines={1} style={{ fontSize: 11, color: pal.tertiaryLabel }}>
                  {() => currentPath()}
                </Text>
              </>
            ) : (
              <>
                <BreadcrumbTrail
                  path={currentPath}
                  onNavigate={(p) => loadDir(p, true)}
                />
                <Text numberOfLines={1} style={{ fontSize: 11, color: pal.secondaryLabel }}>
                  {renderStatusText}
                </Text>
              </>
            )}
          </View>
        );

        // Windows 11 File Explorer puts the Command/Address Bar across the full top width
        // above the Navigation Pane + Recessed List + Details Pane;
        // macOS Finder runs the full-height Source List Sidebar on the left of the Toolbar + List.
        if (fl) {
          return (
            <View
              onKeyDown={handleKeyDown}
              style={{
                flex: 1,
                flexDirection: "column",
                backgroundColor: pal.windowBg,
              }}
            >
              {toolbarNode}
              <View style={{ flex: 1, minHeight: 0, flexDirection: "row" }}>
                {sidebarNode}
                <View style={{ flex: 1, minWidth: 0, flexDirection: "column" }}>
                  {workspaceNode}
                </View>
              </View>
              {statusBarNode}
            </View>
          );
        }

        return (
          <View
            onKeyDown={handleKeyDown}
            style={{
              flex: 1,
              flexDirection: "row",
              backgroundColor: pal.windowBg,
            }}
          >
            {sidebarNode}
            <View style={{ flex: 1, minWidth: 0, flexDirection: "column", backgroundColor: pal.windowBg }}>
              {toolbarNode}
              {workspaceNode}
              {statusBarNode}
            </View>
          </View>
        );
      }}
    </View>
  );
}
