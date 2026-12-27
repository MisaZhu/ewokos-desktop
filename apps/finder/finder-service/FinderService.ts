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
  kind: "nsh" | "native";
  app: string;
  label: string;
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
      if (res.entries.some((k) => k.kind === "file" && k.name === "package.json")) {
        return { kind: "nsh", app: `nsh:${dirPath}`, label: name };
      }
      const bin = res.entries.find((k) => k.kind === "file" && k.name === name);
      if (bin) {
        const sep = dirPath.endsWith("/") ? "" : "/";
        return { kind: "native", app: `${dirPath}${sep}${bin.name}`, label: name };
      }
      return null;
    },

    async launch(app: string, args: string[] = []): Promise<unknown> {
      if (!host.available()) return { ok: false };
      return host.call("ewok.sys.launch", { path: app, args });
    },
  },
});
