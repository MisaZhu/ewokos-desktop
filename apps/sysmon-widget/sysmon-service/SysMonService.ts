// os.service.SysMon — Live EwokOS kernel & board telemetry sampler with ring history.

import { host, signal } from "nsh";

export const HISTORY_LEN = 32;

export interface RawHardwareReply {
  ok?: boolean;
  machine?: string;
  arch?: string;
  board?: {
    model?: string;
    soc?: string;
    telemetryAvailable?: boolean;
    tempC?: number | null;
    tempMaxC?: number | null;
    coreVoltageV?: number | null;
    clocksMHz?: Record<string, number>;
    armMemBytes?: number;
    gpuMemBytes?: number;
  };
  cpu?: {
    cores?: number;
    coreBusy?: number[];
    uptimeSec?: number;
    svcTotal?: number;
    taskCount?: number;
    procCount?: number;
  };
  mem?: {
    phyTotal?: number;
    usable?: number;
    managed?: number;
    used?: number;
    free?: number;
    kernelCore?: number;
    shm?: number;
    dmaUsed?: number;
    kmallocUsed?: number;
    kmallocCap?: number;
  };
  gpu?: {
    fps?: number;
    deskVersion?: string;
    name?: string;
    backend?: string;
  };
}

export interface SysMonSnapshot {
  readonly ready: boolean;
  readonly model: string;
  readonly soc: string;
  readonly arch: string;
  readonly cores: number;
  readonly coreBusy: readonly number[];
  readonly cpuPct: number;
  readonly cpuPeak: number;
  readonly armMHz: number;
  readonly coreVoltageV: number | null;
  readonly memPct: number;
  readonly memUsedBytes: number;
  readonly memTotalBytes: number;
  readonly memFreeBytes: number;
  readonly memKernelBytes: number;
  readonly memShmBytes: number;
  readonly memActiveBytes: number;
  readonly tempC: number | null;
  readonly tempMaxC: number | null;
  readonly fps: number;
  readonly uptimeSec: number;
  readonly procCount: number;
  readonly taskCount: number;
  readonly svcTotal: number;
  readonly cpuHistory: readonly number[];
  readonly memHistory: readonly number[];
  readonly tempHistory: readonly number[];
  readonly sampleSeq: number;
}

const EMPTY_HISTORY: readonly number[] = Array.from({ length: HISTORY_LEN }, () => 0);

const INITIAL_SNAPSHOT: SysMonSnapshot = {
  ready: false,
  model: "EwokOS",
  soc: "aarch64",
  arch: "aarch64",
  cores: 4,
  coreBusy: [0, 0, 0, 0],
  cpuPct: 0,
  cpuPeak: 0,
  armMHz: 0,
  coreVoltageV: null,
  memPct: 0,
  memUsedBytes: 0,
  memTotalBytes: 0,
  memFreeBytes: 0,
  memKernelBytes: 0,
  memShmBytes: 0,
  memActiveBytes: 0,
  tempC: null,
  tempMaxC: null,
  fps: 0,
  uptimeSec: 0,
  procCount: 0,
  taskCount: 0,
  svcTotal: 0,
  cpuHistory: EMPTY_HISTORY,
  memHistory: EMPTY_HISTORY,
  tempHistory: EMPTY_HISTORY,
  sampleSeq: 0,
};

function clampPct(v: number): number {
  if (!Number.isFinite(v)) return 0;
  return Math.max(0, Math.min(100, Math.round(v)));
}

function pushRing(prev: readonly number[], nextVal: number): number[] {
  const out = prev.length >= HISTORY_LEN ? prev.slice(prev.length - HISTORY_LEN + 1) : [...prev];
  while (out.length < HISTORY_LEN - 1) out.unshift(0);
  out.push(nextVal);
  return out;
}

export function compactBoardLabel(model: string, soc: string): string {
  const m = (model || "").trim();
  if (m) {
    if (m.toLowerCase().includes("raspberry pi zero 2")) return "RPi Zero 2W";
    if (m.toLowerCase().includes("raspberry pi")) return m.replace(/Raspberry Pi/i, "RPi");
    if (m.length <= 18) return m;
    return `${m.slice(0, 17)}…`;
  }
  return soc || "EwokOS";
}

export function formatMemCompact(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 MB";
  const gib = 1024 * 1024 * 1024;
  const mib = 1024 * 1024;
  if (bytes >= gib) {
    const v = bytes / gib;
    return `${v >= 10 ? v.toFixed(0) : v.toFixed(1)} GB`;
  }
  const m = bytes / mib;
  if (m >= 100) return `${Math.round(m)} MB`;
  if (m >= 10) return `${m.toFixed(0)} MB`;
  return `${m.toFixed(1)} MB`;
}

export function formatUptimeShort(sec: number): string {
  if (!Number.isFinite(sec) || sec <= 0) return "0m";
  const s = Math.floor(sec);
  const d = Math.floor(s / 86400);
  const h = Math.floor((s % 86400) / 3600);
  const m = Math.floor((s % 3600) / 60);
  if (d > 0) return `${d}d ${h}h`;
  if (h > 0) return `${h}h ${m}m`;
  if (m > 0) return `${m}m`;
  return `${s}s`;
}

export function parseHardwareSnapshot(
  prev: SysMonSnapshot,
  raw: RawHardwareReply | null | undefined,
): SysMonSnapshot {
  if (!raw || typeof raw !== "object") return prev;

  const coreBusyRaw = Array.isArray(raw.cpu?.coreBusy)
    ? raw.cpu!.coreBusy!.map((v) => clampPct(Number(v)))
    : [];
  const cores = Math.max(1, Number(raw.cpu?.cores ?? coreBusyRaw.length) || 1);
  const coreBusy =
    coreBusyRaw.length > 0
      ? coreBusyRaw
      : Array.from({ length: cores }, () => 0);
  const cpuPct =
    coreBusy.length > 0
      ? clampPct(coreBusy.reduce((acc, v) => acc + v, 0) / coreBusy.length)
      : 0;

  const mem = raw.mem ?? {};
  const totalBytes = Math.max(0, Number(mem.managed ?? mem.usable ?? mem.phyTotal ?? 0));
  const usedBytes = Math.max(0, Number(mem.used ?? 0));
  const freeBytes = Math.max(0, Number(mem.free ?? Math.max(0, totalBytes - usedBytes)));
  const kernelBytes = Math.max(0, Number(mem.kernelCore ?? 0));
  const shmBytes = Math.max(0, Number(mem.shm ?? 0));
  const activeBytes = Math.max(0, usedBytes - kernelBytes - shmBytes);
  const memPct = totalBytes > 0 ? clampPct((usedBytes * 100) / totalBytes) : 0;

  const tempC =
    typeof raw.board?.tempC === "number" && Number.isFinite(raw.board.tempC)
      ? Math.round(raw.board.tempC * 10) / 10
      : null;
  const tempMaxC =
    typeof raw.board?.tempMaxC === "number" && Number.isFinite(raw.board.tempMaxC)
      ? Math.round(raw.board.tempMaxC * 10) / 10
      : null;

  const armMHz = Math.max(0, Math.round(Number(raw.board?.clocksMHz?.arm ?? 0)));
  const coreVoltageV =
    typeof raw.board?.coreVoltageV === "number" && Number.isFinite(raw.board.coreVoltageV)
      ? raw.board.coreVoltageV
      : null;
  const fps = Math.max(0, Math.round(Number(raw.gpu?.fps ?? 0)));

  const cpuHistory = pushRing(prev.cpuHistory, cpuPct);
  const memHistory = pushRing(prev.memHistory, memPct);
  const tempHistory = pushRing(prev.tempHistory, tempC ?? 0);
  const cpuPeak = cpuHistory.reduce((m, v) => (v > m ? v : m), cpuPct);

  return {
    ready: true,
    model: raw.board?.model || raw.machine || prev.model,
    soc: raw.board?.soc || raw.arch || prev.soc,
    arch: raw.arch || prev.arch,
    cores,
    coreBusy,
    cpuPct,
    cpuPeak,
    armMHz,
    coreVoltageV,
    memPct,
    memUsedBytes: usedBytes,
    memTotalBytes: totalBytes,
    memFreeBytes: freeBytes,
    memKernelBytes: kernelBytes,
    memShmBytes: shmBytes,
    memActiveBytes: activeBytes,
    tempC,
    tempMaxC,
    fps,
    uptimeSec: Math.max(0, Math.floor(Number(raw.cpu?.uptimeSec ?? 0))),
    procCount: Math.max(0, Math.floor(Number(raw.cpu?.procCount ?? 0))),
    taskCount: Math.max(0, Math.floor(Number(raw.cpu?.taskCount ?? 0))),
    svcTotal: Math.max(0, Math.floor(Number(raw.cpu?.svcTotal ?? 0))),
    cpuHistory,
    memHistory,
    tempHistory,
    sampleSeq: prev.sampleSeq + 1,
  };
}

export interface SysMonService {
  readonly snapshot: () => SysMonSnapshot;
  readonly actions: {
    refresh: () => Promise<SysMonSnapshot>;
    getState: () => SysMonSnapshot;
  };
  readonly start: (intervalMs?: number) => () => void;
}

export function createSysMonService(): SysMonService {
  const snapSig = signal<SysMonSnapshot>(INITIAL_SNAPSHOT);
  let inFlight = false;

  const refresh = async (): Promise<SysMonSnapshot> => {
    if (inFlight) return snapSig();
    inFlight = true;
    try {
      const raw = (await host.call("ewok.sys.hardware", {})) as RawHardwareReply | null;
      if (raw && typeof raw === "object" && (raw.ok !== false)) {
        const next = parseHardwareSnapshot(snapSig(), raw);
        snapSig.set(next);
        return next;
      }
    } catch {
      // Keep last valid snapshot when offline or host RPC unavailable.
    } finally {
      inFlight = false;
    }
    return snapSig();
  };

  const start = (intervalMs = 1500): (() => void) => {
    let stopped = false;
    void refresh();
    const timer = setInterval(() => {
      if (!stopped) void refresh();
    }, Math.max(500, intervalMs));
    return () => {
      stopped = true;
      clearInterval(timer);
    };
  };

  return {
    snapshot: () => snapSig(),
    actions: {
      refresh,
      getState: () => snapSig(),
    },
    start,
  };
}

export const sysmonService = createSysMonService();
