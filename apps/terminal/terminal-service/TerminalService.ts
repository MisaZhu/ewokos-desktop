// os.service.Terminal — Headless PTY session RPC wrapper & path/prompt utilities.

import { host } from "nsh";
import { defineService } from "../../shared/entity";

export interface TermTab {
  id: number;
  title: string;
  cwd: string;
  sid: number | null;
  pid: number | null;
  dev: string;
  cols: number;
  rows: number;
  status: "starting" | "running" | "exited" | "error";
  exitCode: number | null;
  error: string | null;
}

export interface SpawnReply {
  ok?: boolean;
  sid?: number;
  pid?: number;
  dev?: string;
  cols?: number;
  rows?: number;
  error?: string;
}

export interface TermDataEvent {
  sid?: number;
  data?: string;
}

export interface TermExitEvent {
  sid?: number;
  code?: number;
}

export function charColWidth(cp: number): number {
  if (
    (cp >= 0x1100 && cp <= 0x115f) ||
    (cp >= 0x2e80 && cp <= 0xa4cf) ||
    (cp >= 0xac00 && cp <= 0xd7a3) ||
    (cp >= 0xf900 && cp <= 0xfaff) ||
    (cp >= 0xfe10 && cp <= 0xfe6f) ||
    (cp >= 0xff00 && cp <= 0xff60) ||
    (cp >= 0xffe0 && cp <= 0xffe6) ||
    (cp >= 0x20000 && cp <= 0x3fffd)
  ) {
    return 2;
  }
  return 1;
}

export function strColWidth(s: string): number {
  let w = 0;
  for (const ch of s) {
    w += charColWidth(ch.codePointAt(0) ?? 0);
  }
  return w;
}

export function truncateStringMiddle(s: string, maxCols: number, ellipsis = "…"): string {
  const ellW = strColWidth(ellipsis);
  if (maxCols <= ellW) return ellipsis;
  if (strColWidth(s) <= maxCols) return s;
  const chars = Array.from(s);
  const target = maxCols - ellW;
  const leftBudget = Math.ceil(target / 2);
  const rightBudget = Math.floor(target / 2);

  let left = "";
  let lw = 0;
  for (let i = 0; i < chars.length; i++) {
    const cw = charColWidth(chars[i].codePointAt(0) ?? 0);
    if (lw + cw > leftBudget) break;
    left += chars[i];
    lw += cw;
  }

  let right = "";
  let rw = 0;
  for (let i = chars.length - 1; i >= 0; i--) {
    const cw = charColWidth(chars[i].codePointAt(0) ?? 0);
    if (rw + cw > rightBudget) break;
    right = chars[i] + right;
    rw += cw;
  }
  return `${left}${ellipsis}${right}`;
}

export function truncatePathMiddle(fullPath: string, maxCols: number, ellipsis = "…"): string {
  if (strColWidth(fullPath) <= maxCols) return fullPath;
  if (maxCols <= strColWidth(ellipsis) + 2) return truncateStringMiddle(fullPath, maxCols, ellipsis);

  const isHome = fullPath === "~" || fullPath.startsWith("~/");
  const isAbs = fullPath.startsWith("/");
  if (!isHome && !isAbs) {
    return truncateStringMiddle(fullPath, maxCols, ellipsis);
  }

  const prefix = isHome ? "~/" : "/";
  const rest = isHome ? fullPath.slice(2) : fullPath.slice(1);
  const parts = rest.split("/").filter(Boolean);
  if (parts.length <= 1) {
    return truncateStringMiddle(fullPath, maxCols, ellipsis);
  }

  const leaf = parts[parts.length - 1];
  const minForm = `${prefix}${ellipsis}/${leaf}`;
  if (strColWidth(minForm) > maxCols) {
    const leadPrefix = `${prefix}${ellipsis}/`;
    const rem = maxCols - strColWidth(leadPrefix);
    if (rem >= strColWidth(ellipsis) + 4) {
      return `${leadPrefix}${truncateStringMiddle(leaf, rem, ellipsis)}`;
    }
    return truncateStringMiddle(fullPath, maxCols, ellipsis);
  }

  const anchoredBase = parts.length >= 3 ? `${prefix}${parts[0]}/${ellipsis}/` : null;
  if (anchoredBase && strColWidth(`${anchoredBase}${leaf}`) <= maxCols) {
    const tailParts = [leaf];
    for (let i = parts.length - 2; i >= 1; i--) {
      const candidate = `${anchoredBase}${parts[i]}/${tailParts.join("/")}`;
      if (strColWidth(candidate) <= maxCols) {
        tailParts.unshift(parts[i]);
      } else {
        break;
      }
    }
    return `${anchoredBase}${tailParts.join("/")}`;
  }

  const tailParts = [leaf];
  for (let i = parts.length - 2; i >= 0; i--) {
    const candidate = `${prefix}${ellipsis}/${parts[i]}/${tailParts.join("/")}`;
    if (strColWidth(candidate) <= maxCols) {
      tailParts.unshift(parts[i]);
    } else {
      break;
    }
  }
  return `${prefix}${ellipsis}/${tailParts.join("/")}`;
}

export const terminalService = defineService("os.service.Terminal", {
  actions: {
    spawn: async (cols: number, rows: number, shell = "/bin/shell"): Promise<SpawnReply> => {
      if (!host.available()) return { ok: false, error: "host unavailable" };
      return (await host.call("ewok.term.spawn", { cols, rows, shell })) as SpawnReply;
    },
    write: (sid: number, data: string) => {
      if (!host.available()) return;
      void host.call("ewok.term.write", { sid, data }).catch(() => {});
    },
    resize: (sid: number, cols: number, rows: number) => {
      if (!host.available()) return;
      void host.call("ewok.term.resize", { sid, cols, rows }).catch(() => {});
    },
    close: (sid: number) => {
      if (!host.available()) return;
      void host.call("ewok.term.close", { sid }).catch(() => {});
    },
    onData: (cb: (ev: TermDataEvent) => void) => host.on("ewok.term.data", cb as (v: unknown) => void),
    onExit: (cb: (ev: TermExitEvent) => void) => host.on("ewok.term.exit", cb as (v: unknown) => void),
  },
});
