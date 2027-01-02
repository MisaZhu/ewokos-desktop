// Settings -> Apps pane (`os.widget.SettingsApps`).
//
// Discovers and manages every installed EwokOS entity and native program:
//   - NSH Apps & Shells (`os.app.*`)
//   - Native C GUI Apps (`/etc/desk/apps.json`, e.g. `/bin/taskmgr`)
//   - Native EwokOS X Apps (`/apps/<name>/<name>`, e.g. xterm, xfinder, sysmonitor)
//   - Standalone & Embedded Widgets (`os.widget.*`)
//   - Headless Services (`os.service.*`)
//   - Agent Skills (`os.skill.*` with inline `SKILL.md` preview)
//
// Responsive across every viewport width (320pt mobile -> 560pt narrow desktop -> 880pt+ wide):
//   - Stat strip switches cleanly between 4-column row (>= 520pt) and symmetrical 2x2 grid (< 520pt).
//   - Item rows switch cleanly between single-row (>= 660pt detail width) and two-tier stacked
//     identity + action bar (< 660pt) with strict single-line ellipsis on IDs & paths.

import { host, Image, signal, Text, View } from "nsh";
import { Button, Input } from "nsh/base";
import { AppIconTile } from "../../shared/AppIcon";
import {
  DEFAULT_APP_VISIBILITY,
  isAppShownOnDesktop,
  isAppShownOnDock,
  isWidgetShownOnDesktop,
  setAppVisibilityFlag,
  setWidgetDesktopFlag,
} from "../../shared/appVisibility";
import type { EntityRecord } from "../../shared/entity";
import type { AppEntry } from "../../shared/shell";
import type { Palette, SystemPrefs } from "../settings-service/SettingsService";

export type AppsFilterTab = "all" | "app" | "native" | "widget" | "service" | "skill" | "remote";

export interface RemoteEntitySummary {
  id: string;
  type: string;
  name: string;
  shortId: string;
  icon?: string;
  accent?: string;
  standalone?: boolean;
}

export interface RemotePackageItem {
  name: string;
  version: string;
  description: string;
  keywords: string[];
  entities: RemoteEntitySummary[];
}

export interface RemoteCatalogResult {
  registryUrl: string;
  packages: RemotePackageItem[];
  error?: string;
}

const DEFAULT_REGISTRY_URL = "http://10.0.2.2:4873";
const SAFE_PKG_NAME_RE = /^(@[a-zA-Z0-9._-]+\/)?[a-zA-Z0-9._-]+$/;

export interface ManagedItem {
  id: string;
  shortId: string;
  name: string;
  kind: "app" | "widget" | "service" | "skill";
  runtimeKind: "nsh" | "rust" | "c" | "x" | "shell";
  icon: string;
  iconFile?: string;
  accent: string;
  packageName: string;
  version: string;
  path: string;
  entry: string;
  description: string;
  standalone: boolean;
  placement: "top-level" | "in-cluster" | "system";
  dependsOn: string[];
  defaultInDock: boolean;
  launchPath?: string;
  launchArgs?: string[];
}

export interface AppsPaneProps {
  ui: () => Palette;
  p: () => SystemPrefs;
  compact: () => boolean;
  detailWidth?: () => number;
  shellMode: () => "desktop" | "mobile" | "loading";
  onApply: (patch: Partial<SystemPrefs>, label: string) => void;
  onLaunch: (path: string, args?: string[]) => void;
}

const badgeSvg = (bg1: string, bg2: string, glyph: string) =>
  `data:image/svg+xml,${encodeURIComponent(
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 36 36">` +
      `<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="${bg1}"/><stop offset="1" stop-color="${bg2}"/></linearGradient></defs>` +
      `<rect x="1" y="1" width="34" height="34" rx="9" fill="url(#g)"/>${glyph}</svg>`,
  )}`;

const ICON_WIDGET = badgeSvg(
  "#0EA5E9",
  "#2563EB",
  `<rect x="8" y="8" width="9" height="9" rx="2.4" fill="#fff"/><rect x="19" y="8" width="9" height="9" rx="2.4" fill="#fff" fill-opacity="0.72"/><rect x="8" y="19" width="20" height="9" rx="2.4" fill="#fff" fill-opacity="0.88"/>`,
);

const ICON_SERVICE = badgeSvg(
  "#10B981",
  "#059669",
  `<circle cx="18" cy="18" r="5.5" fill="none" stroke="#fff" stroke-width="2.2"/><path d="M18 8v3.2M18 24.8V28M8 18h3.2M24.8 18H28M11 11l2.3 2.3M22.7 22.7L25 25M25 11l-2.3 2.3M13.3 22.7L11 25" stroke="#fff" stroke-width="2" stroke-linecap="round"/>`,
);

const ICON_SKILL = badgeSvg(
  "#8B5CF6",
  "#6366F1",
  `<path d="M10 10.5A2.5 2.5 0 0 1 12.5 8h12A1.5 1.5 0 0 1 26 9.5v17a1.5 1.5 0 0 1-1.5 1.5h-12A2.5 2.5 0 0 1 10 25.5z" fill="none" stroke="#fff" stroke-width="2"/><path d="M14.5 13.5h7.5M14.5 18h7.5M14.5 22.5h5" stroke="#fff" stroke-width="1.9" stroke-linecap="round"/>`,
);

const ICON_PACKAGE = badgeSvg(
  "#0A84FF",
  "#2563EB",
  `<path d="M18 8.5 27 13v10l-9 4.5L9 23V13z" fill="none" stroke="#fff" stroke-width="2" stroke-linejoin="round"/><path d="M9 13l9 4.5 9-4.5M18 17.5V27.5" fill="none" stroke="#fff" stroke-width="2" stroke-linejoin="round"/>`,
);

export async function fetchRemoteCatalog(): Promise<RemoteCatalogResult> {
  let registryUrl = DEFAULT_REGISTRY_URL;
  try {
    const cfgRes = (await host.call("ewok.fs.read", { path: "/etc/desk/pkg.json" })) as {
      ok?: boolean;
      text?: string;
    } | null;
    if (cfgRes?.ok && cfgRes.text) {
      const parsed = JSON.parse(cfgRes.text) as { registry?: string };
      if (typeof parsed?.registry === "string" && parsed.registry.trim()) {
        registryUrl = parsed.registry.trim().replace(/\/+$/, "");
      }
    }
  } catch {}

  try {
    const res = (await host.call("ewok.net.fetch", {
      url: `${registryUrl}/-/v1/search?text=&size=100`,
      method: "GET",
      timeoutMs: 4000,
    })) as {
      ok?: boolean;
      status?: number;
      body?: string;
      error?: string;
    } | null;

    if (!res?.ok || (res.status && res.status >= 400) || !res.body) {
      return {
        registryUrl,
        packages: [],
        error: res?.error || (res?.status ? `HTTP ${res.status}` : "Registry unreachable"),
      };
    }

    const data = JSON.parse(res.body) as {
      objects?: Array<{
        package?: {
          name?: string;
          version?: string;
          description?: string;
          keywords?: string[];
          entities?: RemoteEntitySummary[];
        };
      }>;
    };

    const pkgs: RemotePackageItem[] = [];
    for (const obj of data?.objects ?? []) {
      const p = obj?.package;
      if (!p?.name) continue;
      pkgs.push({
        name: String(p.name),
        version: String(p.version ?? "1.0.0"),
        description: String(p.description ?? ""),
        keywords: Array.isArray(p.keywords) ? p.keywords.map(String) : [],
        entities: Array.isArray(p.entities)
          ? p.entities
              .filter((e) => e && typeof e === "object")
              .map((e) => ({
                id: String(e.id ?? ""),
                type: String(e.type ?? ""),
                name: String(e.name ?? ""),
                shortId: String(e.shortId ?? ""),
                icon: e.icon ? String(e.icon) : undefined,
                accent: e.accent ? String(e.accent) : undefined,
                standalone: Boolean(e.standalone),
              }))
          : [],
      });
    }

    pkgs.sort((a, b) => a.name.localeCompare(b.name));
    return { registryUrl, packages: pkgs };
  } catch (err) {
    return {
      registryUrl,
      packages: [],
      error: err instanceof Error ? err.message : "Failed to query registry",
    };
  }
}

function detectPlacement(dirPath: string): "top-level" | "in-cluster" | "system" {
  const clean = dirPath.replace(/\/+$/, "");
  if (clean.startsWith("/bin/") || clean.startsWith("/sbin/")) return "system";
  if (clean.startsWith("/apps/")) {
    const rest = clean.slice("/apps/".length);
    const parts = rest.split("/").filter(Boolean);
    if (parts.length >= 2) return "in-cluster";
    return "top-level";
  }
  return "system";
}

function normalizeIdKey(s?: string): string {
  return (s ?? "").trim().toLowerCase();
}

export async function fetchManagedCatalog(): Promise<ManagedItem[]> {
  const [appsRes, entitiesRes, shellCfgRes] = await Promise.all([
    host.call("ewok.apps.list", {}).catch(() => null) as Promise<{
      ok?: boolean;
      apps?: AppEntry[];
    } | null>,
    host.call("ewok.entities.list", {}).catch(() => null) as Promise<{
      ok?: boolean;
      entities?: EntityRecord[];
    } | null>,
    host.call("ewok.fs.read", { path: "/etc/desk/shell.json" }).catch(() => null) as Promise<{
      ok?: boolean;
      text?: string;
    } | null>,
  ]);

  const defaultDockIds = new Set<string>();
  if (shellCfgRes?.ok && shellCfgRes.text) {
    try {
      const parsed = JSON.parse(shellCfgRes.text) as {
        dock?: { items?: Array<{ id?: string; appId?: string }> };
      };
      for (const it of parsed?.dock?.items ?? []) {
        if (it.id) defaultDockIds.add(normalizeIdKey(it.id));
        if (it.appId) defaultDockIds.add(normalizeIdKey(it.appId));
      }
    } catch {}
  }

  const apps = Array.isArray(appsRes?.apps) ? appsRes!.apps : [];
  const entities = Array.isArray(entitiesRes?.entities) ? entitiesRes!.entities : [];

  const appById = new Map<string, AppEntry>();
  const appByShort = new Map<string, AppEntry>();
  for (const a of apps) {
    appById.set(normalizeIdKey(a.id), a);
    if (a.shortId) appByShort.set(normalizeIdKey(a.shortId), a);
  }

  const out: ManagedItem[] = [];
  const seenIds = new Set<string>();

  // 1) All fractal package entities (app, widget, service, skill)
  for (const ent of entities) {
    const idKey = normalizeIdKey(ent.id);
    if (seenIds.has(idKey)) continue;
    seenIds.add(idKey);

    const matchedApp =
      appById.get(idKey) ?? (ent.shortId ? appByShort.get(normalizeIdKey(ent.shortId)) : undefined);
    const shortId = ent.shortId || matchedApp?.shortId || ent.id.split(".").pop() || ent.id;
    const isShell = ent.role === "shell" || matchedApp?.role === "shell";
    const isStandaloneWidget = ent.type === "widget" && ent.standalone === true;
    const isLaunchable = (ent.type === "app" && !isShell) || isStandaloneWidget;
    const dockDefault =
      defaultDockIds.has(idKey) ||
      defaultDockIds.has(normalizeIdKey(shortId)) ||
      Boolean(matchedApp?.pinned);

    const entAppType = String(ent.appType || matchedApp?.appType || "").toLowerCase();
    const isNativeEnt =
      entAppType === "rust" ||
      entAppType === "c" ||
      Boolean(ent.native) ||
      Boolean(matchedApp?.native);
    const runtimeKind: ManagedItem["runtimeKind"] = isShell
      ? "shell"
      : entAppType === "rust"
        ? "rust"
        : isNativeEnt
          ? "c"
          : "nsh";
    const launchPath = isLaunchable
      ? isNativeEnt
        ? matchedApp?.path || ent.entry
        : "/bin/nsh"
      : undefined;
    const launchArgs = isLaunchable
      ? isNativeEnt
        ? []
        : ["--app-id", shortId, matchedApp?.path || ent.packageDir]
      : undefined;

    out.push({
      id: ent.id,
      shortId,
      name: ent.name || matchedApp?.name || shortId,
      kind: ent.type,
      runtimeKind,
      icon: ent.icon || matchedApp?.icon || shortId,
      iconFile: matchedApp?.iconFile,
      accent: ent.accent || matchedApp?.accent || "#3b82f6",
      packageName: ent.package || "",
      version: ent.version || "1.0.0",
      path: ent.packageDir || matchedApp?.path || "",
      entry: ent.entry || "",
      description: ent.description || "",
      standalone: Boolean(ent.standalone),
      placement: detectPlacement(ent.packageDir || matchedApp?.path || ""),
      dependsOn: Array.isArray(ent.dependsOn) ? ent.dependsOn : [],
      defaultInDock: dockDefault,
      launchPath,
      launchArgs,
    });
  }

  // 2) Native rust/c apps (`/etc/desk/apps.json` or `package.json`) & legacy X apps (`/apps/<name>/<name>`) + any app not in entities
  for (const a of apps) {
    const idKey = normalizeIdKey(a.id);
    if (seenIds.has(idKey)) continue;
    seenIds.add(idKey);

    const runtimeKind: ManagedItem["runtimeKind"] = a.xapp
      ? "x"
      : a.appType === "rust"
        ? "rust"
        : a.appType === "c" || a.native
          ? "c"
          : a.role === "shell"
            ? "shell"
            : "nsh";
    const dockDefault =
      defaultDockIds.has(idKey) ||
      defaultDockIds.has(normalizeIdKey(a.shortId)) ||
      Boolean(a.pinned);
    const kind: ManagedItem["kind"] = a.entityType === "widget" ? "widget" : "app";
    const launchPath = a.native ? a.path : "/bin/nsh";
    const launchArgs = a.native ? [] : ["--app-id", a.shortId || a.id, a.path];

    out.push({
      id: a.id,
      shortId: a.shortId || a.id,
      name: a.name || a.shortId || a.id,
      kind,
      runtimeKind,
      icon: a.icon || a.shortId || a.id,
      iconFile: a.iconFile,
      accent: a.accent || "#64748b",
      packageName: a.package || (a.xapp ? "C" : runtimeKind === "rust" ? "RUST" : a.native ? "C" : ""),
      version: a.version || "",
      path: a.path || "",
      entry: a.path || "",
      description: a.xapp
        ? "Native EwokOS X Window executable (C)"
        : runtimeKind === "rust"
          ? "Native EwokOS RUST executable"
          : a.native
            ? "Native EwokOS C executable"
            : "",
      standalone: kind === "widget",
      placement: a.xapp ? "top-level" : a.native ? "system" : detectPlacement(a.path || ""),
      dependsOn: [],
      defaultInDock: dockDefault,
      launchPath,
      launchArgs,
    });
  }

  const kindRank = (it: ManagedItem): number => {
    if (it.kind === "app") {
      if (it.runtimeKind === "nsh") return 0;
      if (it.runtimeKind === "rust") return 1;
      if (it.runtimeKind === "c") return 2;
      if (it.runtimeKind === "x") return 3;
      return 4; // shell
    }
    if (it.kind === "widget") return it.standalone ? 5 : 6;
    if (it.kind === "service") return 7;
    return 8; // skill
  };

  out.sort((a, b) => {
    const r = kindRank(a) - kindRank(b);
    if (r !== 0) return r;
    return a.name.localeCompare(b.name);
  });

  return out;
}

function SectionLabel(props: { ui: Palette; title: string; right?: string }) {
  return (
    <View
      style={{
        flexDirection: "row",
        alignItems: "center",
        justifyContent: "space-between",
        paddingHorizontal: 4,
        gap: 8,
      }}
    >
      <Text
        style={{
          fontSize: 11,
          fontWeight: "600",
          color: props.ui.muted,
          letterSpacing: 0.5,
          numberOfLines: 1,
          textOverflow: "ellipsis",
        }}
      >
        {props.title}
      </Text>
      <If when={Boolean(props.right)}>
        <Text
          style={{
            fontSize: 11,
            color: props.ui.muted,
            flexShrink: 0,
          }}
        >
          {props.right ?? ""}
        </Text>
      </If>
    </View>
  );
}

function MiniToggle(props: {
  ui: Palette;
  label: string;
  on: boolean;
  compact?: boolean;
  onToggle: () => void;
}) {
  const fl = props.ui.isFluent;
  return (
    <Button
      onPress={props.onToggle}
      hoverStyle={{ backgroundColor: props.ui.rowHover }}
      style={{
        height: 30,
        flexDirection: "row",
        alignItems: "center",
        gap: props.compact ? 6 : 8,
        paddingHorizontal: props.compact ? 4 : 6,
        borderRadius: 8,
        backgroundColor: "transparent",
      }}
    >
      <Text
        style={{
          fontSize: 12,
          fontWeight: "500",
          color: props.ui.secondary,
          numberOfLines: 1,
        }}
      >
        {props.label}
      </Text>
      {fl ? (
        <View
          style={{
            width: 34,
            height: 18,
            borderRadius: 9,
            paddingHorizontal: 3,
            borderWidth: props.on ? 0 : 1,
            borderColor: "#9A9A9A",
            backgroundColor: props.on ? props.ui.accent : "transparent",
            flexDirection: "row",
            alignItems: "center",
            justifyContent: props.on ? "flex-end" : "flex-start",
          }}
        >
          <View
            style={{
              width: 11,
              height: 11,
              borderRadius: 6,
              backgroundColor: props.on ? props.ui.onAccent : "#D2D2D2",
            }}
          />
        </View>
      ) : (
        <View
          style={{
            width: 34,
            height: 20,
            borderRadius: 10,
            padding: 2,
            backgroundColor: props.on ? props.ui.accent : props.ui.control,
            flexDirection: "row",
            alignItems: "center",
            justifyContent: props.on ? "flex-end" : "flex-start",
          }}
        >
          <View
            style={{
              width: 16,
              height: 16,
              borderRadius: 8,
              backgroundColor: props.ui.isPixel ? (props.on ? "#020A04" : "#39FF6A") : "#ffffff",
            }}
          />
        </View>
      )}
    </Button>
  );
}

function badgeColors(
  item: ManagedItem,
  ui: Palette,
  tight: boolean,
): { text: string; bg: string; label: string } {
  if (item.kind === "app") {
    if (item.runtimeKind === "rust") {
      return {
        label: "RUST",
        text: ui.isLight ? "#7E22CE" : "#C084FC",
        bg: ui.isLight ? "rgba(147,51,234,0.12)" : "rgba(192,132,252,0.20)",
      };
    }
    if (item.runtimeKind === "c" || item.runtimeKind === "x") {
      return {
        label: "C",
        text: ui.isLight ? "#047857" : "#34D399",
        bg: ui.isLight ? "rgba(16,185,129,0.12)" : "rgba(16,185,129,0.20)",
      };
    }
    if (item.runtimeKind === "shell") {
      return {
        label: "Shell",
        text: ui.isLight ? "#475569" : "#94A3B8",
        bg: ui.isLight ? "rgba(100,116,139,0.12)" : "rgba(148,163,184,0.18)",
      };
    }
    return {
      label: "NSH",
      text: ui.isLight ? "#C2410C" : "#FB923C",
      bg: ui.isLight ? "rgba(234,88,12,0.12)" : "rgba(249,115,22,0.20)",
    };
  }
  if (item.kind === "widget") {
    return {
      label: item.standalone ? (tight ? "Widget" : "Standalone Widget") : tight ? "Embedded" : "Embedded Widget",
      text: ui.isLight ? "#1D4ED8" : "#60A5FA",
      bg: ui.isLight ? "rgba(59,130,246,0.12)" : "rgba(59,130,246,0.20)",
    };
  }
  if (item.kind === "service") {
    return {
      label: "Service",
      text: ui.isLight ? "#047857" : "#34D399",
      bg: ui.isLight ? "rgba(16,185,129,0.12)" : "rgba(16,185,129,0.18)",
    };
  }
  return {
    label: "Skill",
    text: ui.isLight ? "#6D28D9" : "#A78BFA",
    bg: ui.isLight ? "rgba(139,92,246,0.12)" : "rgba(139,92,246,0.20)",
  };
}

export const liveManagedCatalog = signal<ManagedItem[]>([]);
export const liveRemoteCatalog = signal<RemotePackageItem[]>([]);

function remoteEntityBadge(
  type: string,
  ui: Palette,
): { label: string; text: string; bg: string } {
  if (type === "app") {
    return {
      label: "NSH",
      text: ui.isLight ? "#C2410C" : "#FB923C",
      bg: ui.isLight ? "rgba(234,88,12,0.12)" : "rgba(249,115,22,0.20)",
    };
  }
  if (type === "widget") {
    return {
      label: "Widget",
      text: ui.isLight ? "#1D4ED8" : "#60A5FA",
      bg: ui.isLight ? "rgba(59,130,246,0.12)" : "rgba(59,130,246,0.20)",
    };
  }
  if (type === "service") {
    return {
      label: "Service",
      text: ui.isLight ? "#047857" : "#34D399",
      bg: ui.isLight ? "rgba(16,185,129,0.12)" : "rgba(16,185,129,0.18)",
    };
  }
  return {
    label: "Skill",
    text: ui.isLight ? "#6D28D9" : "#A78BFA",
    bg: ui.isLight ? "rgba(139,92,246,0.12)" : "rgba(139,92,246,0.20)",
  };
}

function primaryRemoteEntity(pkg: RemotePackageItem): RemoteEntitySummary | undefined {
  return (
    pkg.entities.find((e) => e.type === "app") ??
    pkg.entities.find((e) => e.type === "widget" && e.standalone) ??
    pkg.entities.find((e) => e.type === "widget") ??
    pkg.entities.find((e) => e.type === "service") ??
    pkg.entities[0]
  );
}

function compactRegistryHost(url: string): string {
  return url.replace(/^https?:\/\//i, "").replace(/\/+$/, "");
}

export function AppsPane(props: AppsPaneProps) {
  const items = liveManagedCatalog;
  const remotePackages = liveRemoteCatalog;
  const loading = signal<boolean>(items().length === 0);
  const remoteLoading = signal<boolean>(remotePackages().length === 0);
  const registryUrl = signal<string>(DEFAULT_REGISTRY_URL);
  const remoteError = signal<string | null>(null);
  const busyPkg = signal<{ pkg: string; action: "install" | "uninstall" } | null>(null);
  const actionBanner = signal<{ ok: boolean; text: string } | null>(null);
  const query = signal<string>("");
  const tab = signal<AppsFilterTab>("all");
  const selectedItemId = signal<string | null>(null);
  const expandedSkillId = signal<string | null>(null);
  const skillPreviews = signal<Record<string, string>>({});
  let lastRowTapId: string | null = null;
  let lastRowTapAt = 0;

  const reloadLocal = async () => {
    loading.set(true);
    try {
      const list = await fetchManagedCatalog();
      items.set(list);
    } finally {
      loading.set(false);
    }
  };

  const reloadRemote = async () => {
    remoteLoading.set(true);
    try {
      const res = await fetchRemoteCatalog();
      registryUrl.set(res.registryUrl);
      remotePackages.set(res.packages);
      remoteError.set(res.error ?? null);
    } finally {
      remoteLoading.set(false);
    }
  };

  const reload = async () => {
    await Promise.all([reloadLocal(), reloadRemote()]);
  };

  void reload();

  const findInstalledForRemote = (pkg: RemotePackageItem): ManagedItem | undefined => {
    const all = items();
    const pkgKey = normalizeIdKey(pkg.name);
    const byPkg = all.filter((it) => normalizeIdKey(it.packageName) === pkgKey);
    if (byPkg.length > 0) {
      return byPkg.find((it) => Boolean(it.launchPath)) ?? byPkg[0];
    }
    const entityKeys = new Set<string>();
    for (const e of pkg.entities) {
      if (e.id) entityKeys.add(normalizeIdKey(e.id));
      if (e.shortId) entityKeys.add(normalizeIdKey(e.shortId));
    }
    if (entityKeys.size === 0) return undefined;
    const matched = all.filter(
      (it) => entityKeys.has(normalizeIdKey(it.id)) || entityKeys.has(normalizeIdKey(it.shortId)),
    );
    if (matched.length === 0) return undefined;
    return matched.find((it) => Boolean(it.launchPath)) ?? matched[0];
  };

  const runPkgCommand = async (pkg: RemotePackageItem, action: "install" | "uninstall") => {
    if (busyPkg()) return;
    if (!SAFE_PKG_NAME_RE.test(pkg.name)) {
      actionBanner.set({ ok: false, text: `Invalid package name: ${pkg.name}` });
      return;
    }
    busyPkg.set({ pkg: pkg.name, action });
    actionBanner.set(null);
    try {
      const cmd = `/bin/ewok ${action} ${pkg.name}`;
      const res = (await host.call("ewok.sys.exec", {
        command: cmd,
        timeoutMs: action === "install" ? 25000 : 15000,
      })) as {
        ok?: boolean;
        exitCode?: number;
        output?: string;
        error?: string;
      } | null;

      if (res?.ok) {
        await reloadLocal();
        // Trigger Desktop/Dock live app list refresh via settings broadcast.
        props.onApply({}, `${action === "install" ? "Installed" : "Removed"} ${pkg.name}`);
        actionBanner.set({
          ok: true,
          text:
            action === "install"
              ? `Installed ${pkg.name} v${pkg.version}`
              : `Removed ${pkg.name}`,
        });
      } else {
        const detail = (res?.output || res?.error || `exit ${res?.exitCode ?? -1}`)
          .trim()
          .split("\n")
          .filter(Boolean)
          .slice(-1)[0];
        actionBanner.set({
          ok: false,
          text: `${action === "install" ? "Install" : "Remove"} failed for ${pkg.name}: ${detail || "unknown error"}`,
        });
      }
    } catch (err) {
      actionBanner.set({
        ok: false,
        text: err instanceof Error ? err.message : `${action} failed`,
      });
    } finally {
      busyPkg.set(null);
    }
  };

  const toggleSkillPreview = async (item: ManagedItem) => {
    if (expandedSkillId() === item.id) {
      expandedSkillId.set(null);
      return;
    }
    expandedSkillId.set(item.id);
    if (skillPreviews()[item.id] !== undefined) return;
    const path = item.entry || `${item.path}/SKILL.md`;
    try {
      const res = (await host.call("ewok.fs.read", { path })) as {
        ok?: boolean;
        text?: string;
      } | null;
      const raw = res?.ok && res.text ? res.text.trim() : "(Unable to read SKILL.md)";
      const clipped = raw.length > 1400 ? `${raw.slice(0, 1400)}\n…` : raw;
      skillPreviews.set({ ...skillPreviews(), [item.id]: clipped });
    } catch {
      skillPreviews.set({ ...skillPreviews(), [item.id]: "(Unable to read SKILL.md)" });
    }
  };

  const handleRowPress = (item: ManagedItem, e?: { clickCount?: number }) => {
    const now = Date.now();
    const isDouble =
      (e?.clickCount ?? 1) >= 2 ||
      (lastRowTapId === item.id && now - lastRowTapAt <= 450);
    selectedItemId.set(item.id);
    if (isDouble) {
      lastRowTapId = null;
      lastRowTapAt = 0;
      if (item.launchPath) {
        props.onLaunch(item.launchPath, item.launchArgs);
      } else if (item.kind === "skill") {
        void toggleSkillPreview(item);
      }
      return;
    }
    lastRowTapId = item.id;
    lastRowTapAt = now;
  };

  const counts = () => {
    const all = items();
    let appCount = 0;
    let nativeCount = 0;
    let widgetCount = 0;
    let serviceCount = 0;
    let skillCount = 0;
    for (const it of all) {
      if (it.kind === "app") appCount++;
      if (it.runtimeKind === "rust" || it.runtimeKind === "c" || it.runtimeKind === "x") nativeCount++;
      if (it.kind === "widget") widgetCount++;
      if (it.kind === "service") serviceCount++;
      if (it.kind === "skill") skillCount++;
    }
    return {
      total: all.length,
      app: appCount,
      native: nativeCount,
      widget: widgetCount,
      service: serviceCount,
      skill: skillCount,
    };
  };

  const filtered = () => {
    const activeTab = tab();
    if (activeTab === "remote") return [];
    const q = query().trim().toLowerCase();
    return items().filter((it) => {
      if (activeTab === "app" && it.kind !== "app") return false;
      if (activeTab === "native" && it.runtimeKind !== "rust" && it.runtimeKind !== "c" && it.runtimeKind !== "x") return false;
      if (activeTab === "widget" && it.kind !== "widget") return false;
      if (activeTab === "service" && it.kind !== "service") return false;
      if (activeTab === "skill" && it.kind !== "skill") return false;
      if (!q) return true;
      return (
        it.name.toLowerCase().includes(q) ||
        it.id.toLowerCase().includes(q) ||
        it.shortId.toLowerCase().includes(q) ||
        it.path.toLowerCase().includes(q) ||
        it.packageName.toLowerCase().includes(q) ||
        it.description.toLowerCase().includes(q)
      );
    });
  };

  const filteredRemote = () => {
    const activeTab = tab();
    if (activeTab === "native") return [];
    const q = query().trim().toLowerCase();
    return remotePackages().filter((pkg) => {
      if (
        activeTab === "app" ||
        activeTab === "widget" ||
        activeTab === "service" ||
        activeTab === "skill"
      ) {
        if (!pkg.entities.some((e) => e.type === activeTab)) return false;
      }
      if (!q) return true;
      if (
        pkg.name.toLowerCase().includes(q) ||
        pkg.description.toLowerCase().includes(q) ||
        pkg.keywords.some((k) => k.toLowerCase().includes(q))
      ) {
        return true;
      }
      return pkg.entities.some(
        (e) =>
          e.id.toLowerCase().includes(q) ||
          e.name.toLowerCase().includes(q) ||
          e.shortId.toLowerCase().includes(q),
      );
    });
  };

  const updateAppVis = (item: ManagedItem, field: "desktop" | "dock", nextVal: boolean) => {
    const nextVis = setAppVisibilityFlag(props.p().appVisibility, item.id, field, nextVal);
    props.onApply(
      { appVisibility: nextVis },
      `${item.name}: ${field === "dock" ? "Dock" : "Desktop"} ${nextVal ? "On" : "Off"}`,
    );
  };

  const updateWidgetDesktop = (item: ManagedItem, nextVal: boolean) => {
    const nextVis = setWidgetDesktopFlag(props.p().appVisibility, item.id, nextVal);
    props.onApply(
      { appVisibility: nextVis },
      `${item.name}: Desktop Widget ${nextVal ? "On" : "Off"}`,
    );
  };

  const resetVisibility = () => {
    props.onApply({ appVisibility: DEFAULT_APP_VISIBILITY }, "Reset app visibility");
  };

  const hasCustomVisibility = () => {
    const v = props.p().appVisibility;
    if (!v) return false;
    return Object.keys(v.apps).length > 0 || Object.keys(v.widgets).length > 0;
  };

  const renderIcon = (item: ManagedItem, size: number) => {
    const radius = Math.round(size * 0.24);
    if (item.kind === "service") {
      return <Image src={ICON_SERVICE} style={{ width: size, height: size, borderRadius: radius, flexShrink: 0 }} />;
    }
    if (item.kind === "skill") {
      return <Image src={ICON_SKILL} style={{ width: size, height: size, borderRadius: radius, flexShrink: 0 }} />;
    }
    if (item.kind === "widget" && !item.standalone) {
      return <Image src={ICON_WIDGET} style={{ width: size, height: size, borderRadius: radius, flexShrink: 0 }} />;
    }
    return (
      <View style={{ flexShrink: 0 }}>
        <AppIconTile
          icon={item.icon}
          name={item.name}
          iconFile={item.iconFile}
          accent={item.accent}
          size={size}
          borderRadius={radius}
        />
      </View>
    );
  };

  const renderRemoteIcon = (pkg: RemotePackageItem, size: number) => {
    const radius = Math.round(size * 0.24);
    const primary = primaryRemoteEntity(pkg);
    if (primary?.type === "service") {
      return <Image src={ICON_SERVICE} style={{ width: size, height: size, borderRadius: radius, flexShrink: 0 }} />;
    }
    if (primary?.type === "skill") {
      return <Image src={ICON_SKILL} style={{ width: size, height: size, borderRadius: radius, flexShrink: 0 }} />;
    }
    if (primary?.icon || primary?.shortId) {
      return (
        <View style={{ flexShrink: 0 }}>
          <AppIconTile
            icon={primary.icon || primary.shortId}
            name={primary.name || pkg.name}
            accent={primary.accent || "#0A84FF"}
            size={size}
            borderRadius={radius}
          />
        </View>
      );
    }
    return <Image src={ICON_PACKAGE} style={{ width: size, height: size, borderRadius: radius, flexShrink: 0 }} />;
  };

  const filterTabs: Array<{ id: AppsFilterTab; label: () => string }> = [
    { id: "all", label: () => `All ${counts().total}` },
    { id: "remote", label: () => `Remote ${remotePackages().length}` },
    { id: "app", label: () => `Apps ${counts().app}` },
    { id: "native", label: () => `rust / c ${counts().native}` },
    { id: "widget", label: () => `Widgets ${counts().widget}` },
    { id: "service", label: () => `Services ${counts().service}` },
    { id: "skill", label: () => `Skills ${counts().skill}` },
  ];

  return () => {
    const curUi = props.ui();
    const curPrefs = props.p();
    const isCompact = props.compact();
    const availW = props.detailWidth ? props.detailWidth() : isCompact ? 340 : 680;
    const isTight = availW < 420;
    const isTwoColStats = availW < 520;
    const isStackedRow = availW < 560;
    const isMobileShell = props.shellMode() === "mobile";
    const vis = curPrefs.appVisibility ?? DEFAULT_APP_VISIBILITY;
    const list = filtered();
    const remoteList = filteredRemote();
    const activeTab = tab();
    const showInstalled = activeTab !== "remote";
    const showRemote =
      activeTab === "remote" ||
      activeTab === "all" ||
      remoteList.length > 0;
    const curBanner = actionBanner();
    const curBusy = busyPkg();
    const regHost = compactRegistryHost(registryUrl());
    const cnt = counts();
    const rowPadX = isTight ? 12 : 16;
    const iconSz = isTight ? 32 : 36;

    const statDefs: ReadonlyArray<{
      id: AppsFilterTab;
      title: string;
      value: string;
      sub: string;
      dot: string;
    }> = [
      { id: "app", title: "Apps", value: String(cnt.app), sub: `${cnt.native} rust / c`, dot: "#0A84FF" },
      { id: "widget", title: "Widgets", value: String(cnt.widget), sub: "Desktop & Embed", dot: "#38BDF8" },
      { id: "service", title: "Services", value: String(cnt.service), sub: "Shared & Cluster", dot: "#10B981" },
      { id: "skill", title: "Skills", value: String(cnt.skill), sub: "Agent Manuals", dot: "#8B5CF6" },
    ];

    const renderStatCard = (stat: (typeof statDefs)[number]) => {
      const active = tab() === stat.id;
      return (
        <Button
          key={stat.id}
          onPress={() => tab.set(active ? "all" : stat.id)}
          hoverStyle={{ backgroundColor: curUi.rowHover }}
          style={{
            flex: 1,
            minWidth: 0,
            paddingHorizontal: isTight ? 10 : 12,
            paddingVertical: isTight ? 8 : 10,
            borderRadius: curUi.cardRadius,
            backgroundColor: curUi.card,
            borderWidth: 1,
            borderColor: active ? curUi.accent : curUi.hairline,
            gap: 2,
          }}
        >
          <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 6 }}>
            <Text
              style={{
                fontSize: 11,
                fontWeight: "600",
                color: active ? curUi.accent : curUi.secondary,
                numberOfLines: 1,
                textOverflow: "ellipsis",
                flex: 1,
                minWidth: 0,
              }}
            >
              {stat.title}
            </Text>
            <View
              style={{
                width: 6,
                height: 6,
                borderRadius: 3,
                backgroundColor: stat.dot,
                flexShrink: 0,
              }}
            />
          </View>
          <Text style={{ fontSize: isTight ? 18 : 20, fontWeight: "700", color: curUi.text }}>
            {stat.value}
          </Text>
          <Text
            style={{
              fontSize: 10,
              color: curUi.muted,
              numberOfLines: 1,
              textOverflow: "ellipsis",
            }}
          >
            {stat.sub}
          </Text>
        </Button>
      );
    };

    return (
      <View style={{ gap: isTight ? 12 : 16, width: "100%", minWidth: 0 }}>
        {/* Header Bar */}
        <View
          style={{
            flexDirection: isTight ? "column" : "row",
            alignItems: isTight ? "stretch" : "center",
            justifyContent: "space-between",
            gap: isTight ? 8 : 12,
          }}
        >
          <Text
            style={{
              fontSize: 13,
              lineHeight: 18,
              color: curUi.secondary,
              flex: isTight ? undefined : 1,
              minWidth: 0,
            }}
          >
            Manage NSH, C, and X apps, widgets, services, and skills.
          </Text>
          <View
            style={{
              flexDirection: "row",
              alignItems: "center",
              justifyContent: isTight ? "flex-start" : "flex-end",
              gap: 8,
              flexShrink: 0,
            }}
          >
            <If when={hasCustomVisibility()}>
              <Button
                onPress={resetVisibility}
                hoverStyle={{ backgroundColor: curUi.controlHover }}
                style={{
                  height: 30,
                  paddingHorizontal: 11,
                  borderRadius: curUi.controlRadius,
                  backgroundColor: curUi.control,
                  borderWidth: 1,
                  borderColor: curUi.hairline,
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Text style={{ fontSize: 12, fontWeight: "500", color: curUi.text }}>
                  Reset
                </Text>
              </Button>
            </If>
            <Button
              onPress={() => void reload()}
              hoverStyle={{ backgroundColor: curUi.controlHover }}
              style={{
                height: 30,
                paddingHorizontal: 12,
                borderRadius: curUi.controlRadius,
                backgroundColor: curUi.control,
                borderWidth: 1,
                borderColor: curUi.hairline,
                alignItems: "center",
                justifyContent: "center",
              }}
            >
              <Text style={{ fontSize: 12, fontWeight: "500", color: curUi.text }}>
                {loading() ? "Scanning…" : "Refresh"}
              </Text>
            </Button>
          </View>
        </View>

        {/* Overview Stat Strip: 4-col on wide, clean symmetrical 2x2 on narrow */}
        <View style={{ gap: 8 }}>
          <SectionLabel ui={curUi} title="OVERVIEW" right={`${cnt.total} total`} />
          {isTwoColStats ? (
            <View style={{ gap: 8 }}>
              <View style={{ flexDirection: "row", gap: 8 }}>
                {renderStatCard(statDefs[0])}
                {renderStatCard(statDefs[1])}
              </View>
              <View style={{ flexDirection: "row", gap: 8 }}>
                {renderStatCard(statDefs[2])}
                {renderStatCard(statDefs[3])}
              </View>
            </View>
          ) : (
            <View style={{ flexDirection: "row", gap: 8 }}>
              {statDefs.map((s) => renderStatCard(s))}
            </View>
          )}
        </View>

        {/* Search & Category Filter Card */}
        <View
          style={{
            backgroundColor: curUi.card,
            borderRadius: curUi.cardRadius,
            borderWidth: 1,
            borderColor: curUi.hairline,
            padding: isTight ? 10 : 12,
            gap: 10,
          }}
        >
          <Input
            value={query()}
            onChange={(v: string) => query.set(v)}
              placeholder={
                isTight
                  ? "Search NSH, C, X, widgets…"
                  : "Search NSH, C, X apps, widgets, services, skills…"
              }
            style={{
              width: "100%",
              height: 34,
              paddingHorizontal: 11,
              borderRadius: curUi.controlRadius,
              backgroundColor: curUi.surface,
              borderWidth: 1,
              borderColor: curUi.hairline,
              color: curUi.text,
              fontSize: 13,
            }}
          />
          <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6 }}>
            {filterTabs.map((t) => {
              const sel = tab() === t.id;
              return (
                <Button
                  key={t.id}
                  onPress={() => tab.set(t.id)}
                  hoverStyle={{ backgroundColor: sel ? curUi.accent : curUi.rowHover }}
                  style={{
                    height: 28,
                    paddingHorizontal: isTight ? 9 : 11,
                    borderRadius: 14,
                    backgroundColor: sel ? curUi.accent : curUi.surface,
                    borderWidth: 1,
                    borderColor: sel ? curUi.accent : curUi.hairline,
                    alignItems: "center",
                    justifyContent: "center",
                  }}
                >
                  <Text
                    style={{
                      fontSize: 12,
                      fontWeight: sel ? "600" : "500",
                      color: sel ? curUi.onAccent : curUi.secondary,
                      numberOfLines: 1,
                    }}
                  >
                    {t.label()}
                  </Text>
                </Button>
              );
            })}
          </View>
        </View>

        {/* Action Status Banner */}
        <If when={Boolean(curBanner)}>
          <View
            style={{
              flexDirection: "row",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 10,
              paddingHorizontal: 12,
              paddingVertical: 9,
              borderRadius: curUi.controlRadius,
              backgroundColor: curBanner?.ok
                ? curUi.isLight
                  ? "rgba(16,185,129,0.12)"
                  : "rgba(16,185,129,0.18)"
                : curUi.isLight
                  ? "rgba(239,68,68,0.12)"
                  : "rgba(239,68,68,0.18)",
              borderWidth: 1,
              borderColor: curBanner?.ok
                ? curUi.isLight
                  ? "rgba(16,185,129,0.35)"
                  : "rgba(52,211,153,0.35)"
                : curUi.isLight
                  ? "rgba(239,68,68,0.35)"
                  : "rgba(248,113,113,0.35)",
            }}
          >
            <Text
              style={{
                fontSize: 12,
                color: curUi.text,
                flex: 1,
                minWidth: 0,
                numberOfLines: 2,
                textOverflow: "ellipsis",
              }}
            >
              {curBanner?.text ?? ""}
            </Text>
            <Button
              onPress={() => actionBanner.set(null)}
              hoverStyle={{ backgroundColor: curUi.rowHover }}
              style={{
                paddingHorizontal: 8,
                height: 24,
                borderRadius: 6,
                alignItems: "center",
                justifyContent: "center",
                flexShrink: 0,
              }}
            >
              <Text style={{ fontSize: 11, color: curUi.secondary }}>Dismiss</Text>
            </Button>
          </View>
        </If>

        {/* Installed Items List */}
        <If when={showInstalled}>
        <View style={{ gap: 8 }}>
          <SectionLabel
            ui={curUi}
            title="INSTALLED ITEMS"
            right={isTight ? `${list.length} shown` : `${list.length} shown · Double-click to open`}
          />
          <View
            style={{
              backgroundColor: curUi.card,
              borderRadius: curUi.cardRadius,
              borderWidth: 1,
              borderColor: curUi.hairline,
              overflow: "hidden",
            }}
          >
            {list.length === 0 ? (
              <View style={{ padding: 24, alignItems: "center", justifyContent: "center" }}>
                <Text style={{ fontSize: 13, color: curUi.secondary }}>
                  {loading() ? "Scanning installed packages and apps…" : "No matching items found."}
                </Text>
              </View>
            ) : (
              list.map((item, idx) => {
                const badge = badgeColors(item, curUi, isTight);
                const isLaunchableApp = item.kind === "app" && item.runtimeKind !== "shell";
                const isStandaloneWidget = item.kind === "widget" && item.standalone;
                const appOnDesktop = isAppShownOnDesktop(
                  [item.id, item.shortId],
                  isMobileShell ? true : false,
                  vis,
                );
                const appOnDock = isAppShownOnDock([item.id, item.shortId], item.defaultInDock, vis);
                const widgetOnDesktop = isWidgetShownOnDesktop([item.id, item.shortId], false, vis);
                const isExpandedSkill = item.kind === "skill" && expandedSkillId() === item.id;
                const isSelectedRow = selectedItemId() === item.id;
                const hasControls =
                  isLaunchableApp || isStandaloneWidget || item.kind === "skill";
                const subtitle = (item.description && item.description.trim()) || item.path || "";

                const controlsBar = hasControls ? (
                  <View
                    style={{
                      flexDirection: "row",
                      flexWrap: "wrap",
                      alignItems: "center",
                      justifyContent: isStackedRow ? "flex-start" : "flex-end",
                      gap: isTight ? 8 : 10,
                      flexShrink: 0,
                      paddingLeft: isStackedRow && !isTight ? iconSz + 12 : 0,
                    }}
                  >
                    <If when={isLaunchableApp}>
                      <MiniToggle
                        ui={curUi}
                        label="Desktop"
                        compact={isTight}
                        on={appOnDesktop}
                        onToggle={() => updateAppVis(item, "desktop", !appOnDesktop)}
                      />
                      <MiniToggle
                        ui={curUi}
                        label="Dock"
                        compact={isTight}
                        on={appOnDock}
                        onToggle={() => updateAppVis(item, "dock", !appOnDock)}
                      />
                    </If>

                    <If when={isStandaloneWidget}>
                      <MiniToggle
                        ui={curUi}
                        label="Desktop"
                        compact={isTight}
                        on={widgetOnDesktop}
                        onToggle={() => updateWidgetDesktop(item, !widgetOnDesktop)}
                      />
                      <MiniToggle
                        ui={curUi}
                        label="Dock"
                        compact={isTight}
                        on={appOnDock}
                        onToggle={() => updateAppVis(item, "dock", !appOnDock)}
                      />
                    </If>

                    <If when={item.kind === "skill"}>
                      <Button
                        onPress={() => void toggleSkillPreview(item)}
                        hoverStyle={{ backgroundColor: curUi.controlHover }}
                        style={{
                          height: 28,
                          paddingHorizontal: 11,
                          borderRadius: curUi.controlRadius,
                          backgroundColor: isExpandedSkill ? curUi.accent : curUi.control,
                          borderWidth: 1,
                          borderColor: isExpandedSkill ? curUi.accent : curUi.hairline,
                          alignItems: "center",
                          justifyContent: "center",
                        }}
                      >
                        <Text
                          style={{
                            fontSize: 12,
                            fontWeight: "600",
                            color: isExpandedSkill ? curUi.onAccent : curUi.text,
                          }}
                        >
                          {isExpandedSkill ? "Hide" : "View"}
                        </Text>
                      </Button>
                    </If>
                  </View>
                ) : null;

                return (
                  <Button
                    key={item.id}
                    onPress={(e: { clickCount?: number }) => handleRowPress(item, e)}
                    hoverStyle={{ backgroundColor: curUi.rowHover }}
                    style={{
                      width: "100%",
                      paddingHorizontal: rowPadX,
                      paddingVertical: isTight ? 10 : 11,
                      borderBottomWidth: idx < list.length - 1 ? 1 : 0,
                      borderColor: curUi.hairline,
                      backgroundColor: isSelectedRow ? curUi.rowHover : "transparent",
                      gap: 8,
                    }}
                  >
                    <View
                      style={{
                        flexDirection: isStackedRow ? "column" : "row",
                        alignItems: isStackedRow ? "stretch" : "center",
                        justifyContent: "space-between",
                        gap: isStackedRow ? 8 : 14,
                      }}
                    >
                      {/* Identity block */}
                      <View
                        style={{
                          flexDirection: "row",
                          alignItems: "center",
                          gap: 12,
                          flex: isStackedRow ? undefined : 1,
                          minWidth: 0,
                        }}
                      >
                        {renderIcon(item, iconSz)}
                        <View style={{ flex: 1, minWidth: 0, gap: 3 }}>
                          <View
                            style={{
                              flexDirection: "row",
                              alignItems: "center",
                              gap: 7,
                              minWidth: 0,
                            }}
                          >
                            <Text
                              style={{
                                fontSize: 14,
                                fontWeight: "600",
                                color: curUi.text,
                                flexShrink: 1,
                                minWidth: 0,
                                numberOfLines: 1,
                                textOverflow: "ellipsis",
                              }}
                            >
                              {item.name}
                            </Text>
                            <View
                              style={{
                                paddingHorizontal: 6,
                                paddingVertical: 2,
                                borderRadius: 5,
                                backgroundColor: badge.bg,
                                flexShrink: 0,
                              }}
                            >
                              <Text style={{ fontSize: 10, fontWeight: "600", color: badge.text }}>
                                {badge.label}
                              </Text>
                            </View>
                            <If when={!isTight && Boolean(item.version)}>
                              <Text
                                style={{
                                  fontSize: 11,
                                  color: curUi.muted,
                                  flexShrink: 0,
                                }}
                              >
                                {`v${item.version}`}
                              </Text>
                            </If>
                          </View>
                          <If when={Boolean(subtitle)}>
                            <Text
                              style={{
                                fontSize: 12,
                                color: curUi.secondary,
                                numberOfLines: 1,
                                textOverflow: "ellipsis",
                              }}
                            >
                              {subtitle}
                            </Text>
                          </If>
                        </View>
                      </View>

                      {/* Action controls */}
                      {controlsBar}
                    </View>

                    <If when={isExpandedSkill}>
                      <View
                        style={{
                          marginTop: 2,
                          padding: 10,
                          borderRadius: 8,
                          backgroundColor: curUi.surface,
                          borderWidth: 1,
                          borderColor: curUi.hairline,
                        }}
                      >
                        <Text style={{ fontSize: 11, lineHeight: 16, color: curUi.secondary }}>
                          {skillPreviews()[item.id] ?? "Loading SKILL.md…"}
                        </Text>
                      </View>
                    </If>
                  </Button>
                );
              })
            )}
          </View>
        </View>
        </If>

        {/* Remote Registry Section */}
        <If when={showRemote}>
          <View style={{ gap: 8 }}>
            <SectionLabel
              ui={curUi}
              title="REMOTE REGISTRY"
              right={
                isTight
                  ? `${remoteList.length} · ${regHost}`
                  : `${remoteList.length} available · ${regHost}`
              }
            />
            <View
              style={{
                backgroundColor: curUi.card,
                borderRadius: curUi.cardRadius,
                borderWidth: 1,
                borderColor: curUi.hairline,
                overflow: "hidden",
              }}
            >
              {remoteLoading() && remoteList.length === 0 ? (
                <View style={{ padding: 22, alignItems: "center", justifyContent: "center" }}>
                  <Text style={{ fontSize: 13, color: curUi.secondary }}>
                    Fetching remote registry…
                  </Text>
                </View>
              ) : remoteError() && remoteList.length === 0 ? (
                <View
                  style={{
                    paddingHorizontal: rowPadX,
                    paddingVertical: 14,
                    flexDirection: isTight ? "column" : "row",
                    alignItems: isTight ? "stretch" : "center",
                    justifyContent: "space-between",
                    gap: 10,
                  }}
                >
                  <View style={{ flex: isTight ? undefined : 1, minWidth: 0, gap: 2 }}>
                    <Text
                      style={{
                        fontSize: 13,
                        fontWeight: "600",
                        color: curUi.text,
                        numberOfLines: 1,
                        textOverflow: "ellipsis",
                      }}
                    >
                      Remote registry unavailable
                    </Text>
                    <Text
                      style={{
                        fontSize: 11,
                        color: curUi.secondary,
                        numberOfLines: 1,
                        textOverflow: "ellipsis",
                      }}
                    >
                      {`${registryUrl()} · ${remoteError()}`}
                    </Text>
                  </View>
                  <Button
                    onPress={() => void reloadRemote()}
                    hoverStyle={{ backgroundColor: curUi.controlHover }}
                    style={{
                      height: 30,
                      paddingHorizontal: 12,
                      borderRadius: curUi.controlRadius,
                      backgroundColor: curUi.control,
                      borderWidth: 1,
                      borderColor: curUi.hairline,
                      alignItems: "center",
                      justifyContent: "center",
                      flexShrink: 0,
                    }}
                  >
                    <Text style={{ fontSize: 12, fontWeight: "500", color: curUi.text }}>
                      Retry
                    </Text>
                  </Button>
                </View>
              ) : remoteList.length === 0 ? (
                <View style={{ padding: 22, alignItems: "center", justifyContent: "center" }}>
                  <Text style={{ fontSize: 13, color: curUi.secondary }}>
                    {query().trim()
                      ? "No matching packages in remote registry."
                      : "Remote registry has no packages yet."}
                  </Text>
                </View>
              ) : (
                remoteList.map((pkg, idx) => {
                  const primary = primaryRemoteEntity(pkg);
                  const displayName = primary?.name || pkg.name;
                  const installedMatch = findInstalledForRemote(pkg);
                  const isInstalled = Boolean(installedMatch);
                  const isBusyHere = curBusy?.pkg === pkg.name;
                  const isAnyBusy = Boolean(curBusy);
                  const uniqueTypes: string[] = [];
                  for (const e of pkg.entities) {
                    if (e.type && !uniqueTypes.includes(e.type)) uniqueTypes.push(e.type);
                  }
                  const remoteDesc = (pkg.description && pkg.description.trim()) || "";

                  const remoteControls = (
                    <View
                      style={{
                        flexDirection: "row",
                        flexWrap: "wrap",
                        alignItems: "center",
                        justifyContent: isStackedRow ? "flex-start" : "flex-end",
                        gap: 8,
                        flexShrink: 0,
                        paddingLeft: isStackedRow && !isTight ? iconSz + 12 : 0,
                      }}
                    >
                      <If when={isInstalled}>
                        <View
                          style={{
                            height: 26,
                            paddingHorizontal: 9,
                            borderRadius: 13,
                            backgroundColor: curUi.isLight
                              ? "rgba(16,185,129,0.12)"
                              : "rgba(16,185,129,0.18)",
                            alignItems: "center",
                            justifyContent: "center",
                          }}
                        >
                          <Text
                            style={{
                              fontSize: 11,
                              fontWeight: "600",
                              color: curUi.isLight ? "#047857" : "#34D399",
                            }}
                          >
                            Installed
                          </Text>
                        </View>
                        <Button
                          onPress={() => !isAnyBusy && void runPkgCommand(pkg, "uninstall")}
                          hoverStyle={{ backgroundColor: curUi.controlHover }}
                          style={{
                            height: 30,
                            paddingHorizontal: 11,
                            borderRadius: curUi.controlRadius,
                            backgroundColor: curUi.control,
                            borderWidth: 1,
                            borderColor: curUi.hairline,
                            alignItems: "center",
                            justifyContent: "center",
                            opacity: isAnyBusy && !isBusyHere ? 0.5 : 1,
                          }}
                        >
                          <Text style={{ fontSize: 12, fontWeight: "500", color: curUi.text }}>
                            {isBusyHere && curBusy?.action === "uninstall" ? "Removing…" : "Uninstall"}
                          </Text>
                        </Button>
                      </If>
                      <If when={!isInstalled}>
                        <Button
                          onPress={() => !isAnyBusy && void runPkgCommand(pkg, "install")}
                          hoverStyle={{ opacity: 0.9 }}
                          style={{
                            height: 30,
                            paddingHorizontal: 13,
                            borderRadius: curUi.controlRadius,
                            backgroundColor: curUi.accent,
                            alignItems: "center",
                            justifyContent: "center",
                            opacity: isAnyBusy && !isBusyHere ? 0.5 : 1,
                          }}
                        >
                          <Text style={{ fontSize: 12, fontWeight: "600", color: curUi.onAccent }}>
                            {isBusyHere && curBusy?.action === "install" ? "Installing…" : "Install"}
                          </Text>
                        </Button>
                      </If>
                    </View>
                  );

                  return (
                    <Button
                      key={pkg.name}
                      onPress={(e: { clickCount?: number }) => {
                        if (installedMatch) handleRowPress(installedMatch, e);
                      }}
                      hoverStyle={{ backgroundColor: curUi.rowHover }}
                      style={{
                        width: "100%",
                        paddingHorizontal: rowPadX,
                        paddingVertical: isTight ? 10 : 11,
                        borderBottomWidth: idx < remoteList.length - 1 ? 1 : 0,
                        borderColor: curUi.hairline,
                        backgroundColor: "transparent",
                      }}
                    >
                      <View
                        style={{
                          flexDirection: isStackedRow ? "column" : "row",
                          alignItems: isStackedRow ? "stretch" : "center",
                          justifyContent: "space-between",
                          gap: isStackedRow ? 8 : 14,
                        }}
                      >
                        <View
                          style={{
                            flexDirection: "row",
                            alignItems: "flex-start",
                            gap: 12,
                            flex: isStackedRow ? undefined : 1,
                            minWidth: 0,
                          }}
                        >
                          <View style={{ paddingTop: 2, flexShrink: 0 }}>
                            {renderRemoteIcon(pkg, iconSz)}
                          </View>
                          <View style={{ flex: 1, minWidth: 0, gap: 4 }}>
                            <View
                              style={{
                                flexDirection: "row",
                                alignItems: "center",
                                gap: 7,
                                minWidth: 0,
                              }}
                            >
                              <Text
                                style={{
                                  fontSize: 14,
                                  fontWeight: "600",
                                  color: curUi.text,
                                  flexShrink: 1,
                                  minWidth: 0,
                                  numberOfLines: 1,
                                  textOverflow: "ellipsis",
                                }}
                              >
                                {displayName}
                              </Text>
                              {uniqueTypes.slice(0, isTight ? 1 : 2).map((tp) => {
                                const b = remoteEntityBadge(tp, curUi);
                                return (
                                  <View
                                    key={tp}
                                    style={{
                                      paddingHorizontal: 6,
                                      paddingVertical: 2,
                                      borderRadius: 5,
                                      backgroundColor: b.bg,
                                      flexShrink: 0,
                                    }}
                                  >
                                    <Text style={{ fontSize: 10, fontWeight: "600", color: b.text }}>
                                      {b.label}
                                    </Text>
                                  </View>
                                );
                              })}
                              <If when={!isTight && Boolean(pkg.version)}>
                                <Text
                                  style={{
                                    fontSize: 11,
                                    color: curUi.muted,
                                    flexShrink: 0,
                                  }}
                                >
                                  {`v${pkg.version}`}
                                </Text>
                              </If>
                            </View>
                            <Text
                              style={{
                                fontSize: 11,
                                color: curUi.muted,
                                numberOfLines: 1,
                                textOverflow: "ellipsis",
                              }}
                            >
                              {pkg.name}
                            </Text>
                            <If when={Boolean(remoteDesc)}>
                              <Text
                                style={{
                                  fontSize: 12,
                                  lineHeight: 17,
                                  color: curUi.secondary,
                                }}
                              >
                                {remoteDesc}
                              </Text>
                            </If>
                          </View>
                        </View>

                        {remoteControls}
                      </View>
                    </Button>
                  );
                })
              )}
            </View>
          </View>
        </If>
      </View>
    );
  };
}
