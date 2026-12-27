// Shared Desktop / Dock / Desktop-Widget visibility preferences for EwokOS.
//
// Persisted inside `/etc/desk/settings.json` under `appVisibility` and broadcast
// live across Settings, Desktop Shell (`/apps/desktop`), and Mobile Shell
// (`/apps/desktop-mobile`) via `ewok.settings.broadcast`.

export interface AppVisibilityRule {
  /** Show shortcut on Desktop surface (or Home Screen on Mobile Shell). */
  desktop?: boolean;
  /** Pin app to Dock / Taskbar. */
  dock?: boolean;
}

export interface AppVisibilityConfig {
  /** Visibility overrides keyed by canonical entity/app ID (or shortId fallback). */
  apps: Record<string, AppVisibilityRule>;
  /** Desktop widget visibility keyed by canonical widget ID (e.g. `os.widget.Weather`). */
  widgets: Record<string, boolean>;
}

export const DEFAULT_APP_VISIBILITY: AppVisibilityConfig = {
  apps: {},
  widgets: {},
};

export function normalizeAppVisibility(raw: unknown): AppVisibilityConfig {
  const apps: Record<string, AppVisibilityRule> = {};
  const widgets: Record<string, boolean> = {};
  if (!raw || typeof raw !== "object") {
    return { apps, widgets };
  }
  const obj = raw as { apps?: unknown; widgets?: unknown };
  if (obj.apps && typeof obj.apps === "object" && !Array.isArray(obj.apps)) {
    for (const [k, v] of Object.entries(obj.apps as Record<string, unknown>)) {
      if (!k || !v || typeof v !== "object") continue;
      const r = v as { desktop?: unknown; dock?: unknown };
      const rule: AppVisibilityRule = {};
      if (typeof r.desktop === "boolean") rule.desktop = r.desktop;
      if (typeof r.dock === "boolean") rule.dock = r.dock;
      if (rule.desktop !== undefined || rule.dock !== undefined) {
        apps[k] = rule;
      }
    }
  }
  if (obj.widgets && typeof obj.widgets === "object" && !Array.isArray(obj.widgets)) {
    for (const [k, v] of Object.entries(obj.widgets as Record<string, unknown>)) {
      if (k && typeof v === "boolean") {
        widgets[k] = v;
      }
    }
  }
  return { apps, widgets };
}

function normalizeKey(s: string): string {
  return s.trim().toLowerCase();
}

function lookupRule(
  keys: Array<string | undefined>,
  map: Record<string, AppVisibilityRule>,
): AppVisibilityRule | undefined {
  for (const k of keys) {
    if (k && Object.prototype.hasOwnProperty.call(map, k)) {
      return map[k];
    }
  }
  const wants = keys.filter((k): k is string => Boolean(k)).map(normalizeKey);
  if (wants.length === 0) return undefined;
  for (const [entryKey, rule] of Object.entries(map)) {
    const low = normalizeKey(entryKey);
    const tail = low.includes(".") ? low.slice(low.lastIndexOf(".") + 1) : low;
    if (wants.includes(low) || wants.includes(tail)) {
      return rule;
    }
  }
  return undefined;
}

export function isAppShownOnDock(
  keys: Array<string | undefined>,
  defaultInDock: boolean,
  vis?: AppVisibilityConfig | null,
): boolean {
  if (!vis) return defaultInDock;
  const rule = lookupRule(keys, vis.apps);
  return typeof rule?.dock === "boolean" ? rule.dock : defaultInDock;
}

export function isAppShownOnDesktop(
  keys: Array<string | undefined>,
  defaultOnDesktop: boolean,
  vis?: AppVisibilityConfig | null,
): boolean {
  if (!vis) return defaultOnDesktop;
  const rule = lookupRule(keys, vis.apps);
  return typeof rule?.desktop === "boolean" ? rule.desktop : defaultOnDesktop;
}

export function isWidgetShownOnDesktop(
  keys: Array<string | undefined>,
  defaultShown: boolean,
  vis?: AppVisibilityConfig | null,
): boolean {
  if (!vis) return defaultShown;
  for (const k of keys) {
    if (k && Object.prototype.hasOwnProperty.call(vis.widgets, k)) {
      return vis.widgets[k];
    }
  }
  const wants = keys.filter((k): k is string => Boolean(k)).map(normalizeKey);
  for (const [entryKey, shown] of Object.entries(vis.widgets)) {
    const low = normalizeKey(entryKey);
    const tail = low.includes(".") ? low.slice(low.lastIndexOf(".") + 1) : low;
    if (wants.includes(low) || wants.includes(tail)) {
      return shown;
    }
  }
  return defaultShown;
}

export function setAppVisibilityFlag(
  cur: AppVisibilityConfig | undefined,
  canonicalId: string,
  field: "desktop" | "dock",
  value: boolean,
): AppVisibilityConfig {
  const base = normalizeAppVisibility(cur);
  const nextApps: Record<string, AppVisibilityRule> = { ...base.apps };
  const prevRule = nextApps[canonicalId] ?? {};
  nextApps[canonicalId] = { ...prevRule, [field]: value };
  return {
    apps: nextApps,
    widgets: { ...base.widgets },
  };
}

export function setWidgetDesktopFlag(
  cur: AppVisibilityConfig | undefined,
  canonicalId: string,
  shown: boolean,
): AppVisibilityConfig {
  const base = normalizeAppVisibility(cur);
  const nextWidgets: Record<string, boolean> = { ...base.widgets, [canonicalId]: shown };
  return {
    apps: { ...base.apps },
    widgets: nextWidgets,
  };
}
