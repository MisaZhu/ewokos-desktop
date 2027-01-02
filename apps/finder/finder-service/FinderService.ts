// os.service.Finder — Headless VFS listing, preview reading, package probing & launch service.

import { host } from "nsh";
import { defineService } from "../../shared/entity";

export interface FsEntryRecord {
  name: string;
  kind: "dir" | "file" | "other";
  size: number;
  mode: number;
}

export interface PackageLaunchSpec {
  kind: "nsh" | "rust" | "c" | "native";
  app: string;
  label: string;
}

interface RegistryAppMeta {
  shortId?: string;
  name?: string;
  path?: string;
  appType?: string;
  native?: boolean;
}

let cachedRegistryPromise: Promise<RegistryAppMeta[]> | null = null;

function getRegisteredApps(): Promise<RegistryAppMeta[]> {
  if (!host.available()) return Promise.resolve([]);
  if (!cachedRegistryPromise) {
    cachedRegistryPromise = (host.call("ewok.apps.list", {}) as Promise<{
      ok?: boolean;
      apps?: RegistryAppMeta[];
    }>)
      .then((r) => (Array.isArray(r?.apps) ? r.apps : []))
      .catch(() => []);
  }
  return cachedRegistryPromise;
}

function parseNativeManifest(
  pkg: Record<string, any>,
  dirPath: string,
  name: string,
): PackageLaunchSpec | null {
  const entities = Array.isArray(pkg?.entities) ? pkg.entities : null;
  const primaryEnt =
    entities?.find((e: any) => e?.type === "app") ??
    entities?.find((e: any) => e?.type === "widget" && e?.standalone === true) ??
    entities?.[0] ??
    null;
  const meta = primaryEnt ?? (pkg?.ewokos && typeof pkg.ewokos === "object" ? pkg.ewokos : pkg);
  const rawType = String(meta?.appType ?? pkg?.appType ?? "").toLowerCase();
  const isNative =
    rawType === "rust" ||
    rawType === "c" ||
    Boolean(meta?.native) ||
    Boolean(pkg?.native);
  const label = String(meta?.name || name);
  if (!isNative) {
    return { kind: "nsh", app: `nsh:${dirPath}`, label };
  }
  const entry = String(meta?.binary || meta?.entry || pkg?.binary || pkg?.entry || name).trim();
  const sep = dirPath.endsWith("/") ? "" : "/";
  const appPath = entry.startsWith("/") ? entry : `${dirPath}${sep}${entry || name}`;
  return {
    kind: rawType === "rust" ? "rust" : "c",
    app: appPath,
    label,
  };
}

export const finderService = defineService("os.service.Finder", {
  actions: {
    async listDir(path: string): Promise<{ ok: boolean; entries: FsEntryRecord[]; error?: string }> {
      if (!host.available()) return { ok: false, entries: [], error: "host unavailable" };
      const res = (await host.call("ewok.fs.list", { path })) as {
        ok?: boolean;
        entries?: FsEntryRecord[];
        error?: string;
      };
      return {
        ok: Boolean(res?.ok),
        entries: Array.isArray(res?.entries) ? res.entries : [],
        error: res?.error,
      };
    },

    async readFile(path: string, max = 32768): Promise<Record<string, unknown>> {
      if (!host.available()) return { ok: false, error: "host unavailable" };
      return ((await host.call("ewok.fs.read", { path, max })) as Record<string, unknown>) ?? { ok: false };
    },

    async probePackage(dirPath: string, name: string): Promise<PackageLaunchSpec | null> {
      const res = await finderService.actions.listDir(dirPath);
      if (!res.ok) return null;
      const sep = dirPath.endsWith("/") ? "" : "/";
      if (res.entries.some((k) => k.kind === "file" && k.name === "package.json")) {
        const mf = await finderService.actions.readFile(`${dirPath}${sep}package.json`, 16384);
        if (mf?.ok && typeof mf.text === "string") {
          try {
            const parsed = JSON.parse(mf.text) as Record<string, any>;
            const spec = parseNativeManifest(parsed, dirPath, name);
            if (spec) return spec;
          } catch {}
        }
        return { kind: "nsh", app: `nsh:${dirPath}`, label: name };
      }
      const bin =
        res.entries.find((k) => k.kind === "file" && k.name === name) ??
        res.entries.find((k) => k.kind === "file" && k.name === `${name}.so`);
      if (bin) {
        const binPath = `${dirPath}${sep}${bin.name}`;
        const reg = await getRegisteredApps();
        const lowName = name.toLowerCase();
        const matched = reg.find(
          (a) =>
            a.path === binPath ||
            (a.shortId && a.shortId.toLowerCase() === lowName),
        );
        const appType = String(matched?.appType ?? "").toLowerCase();
        const kind: PackageLaunchSpec["kind"] =
          appType === "rust"
            ? "rust"
            : appType === "c"
              ? "c"
              : lowName.startsWith("rust-")
                ? "rust"
                : "c";
        return { kind, app: binPath, label: matched?.name || name };
      }
      return null;
    },

    async launch(app: string, args: string[] = []): Promise<unknown> {
      if (!host.available()) return { ok: false };
      return host.call("ewok.sys.launch", { path: app, args });
    },
  },
});
