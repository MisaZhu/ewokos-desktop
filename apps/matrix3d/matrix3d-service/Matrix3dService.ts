// os.service.Matrix3d — Headless Sokol 3D Matrix Digital Rain controller & telemetry service.

import { host, signal } from "nsh";
import { defineService } from "../../shared/entity";

export interface Matrix3dStatus {
  ok?: boolean;
  kind?: string;
  scene?: number;
  matrixCam?: number;
  matrixPalette?: number;
  focusZ?: number;
  dof?: number;
  rainSpeed?: number;
  streams?: number;
  frozen?: boolean;
  grid?: boolean;
  fps?: number;
  targetFps?: number;
  drawMs?: number;
  drawUs?: number;
  drawCalls?: number;
  triangles?: number;
  backendId?: string;
  backend?: string;
  swapchain?: boolean;
}

export const CAM_MODES = [
  { id: 0, label: "电影原版", sub: "1999 Classic" },
  { id: 1, label: "纵深穿梭", sub: "Fly-Through" },
  { id: 2, label: "3D 环绕", sub: "Orbit" },
  { id: 3, label: "子弹时间", sub: "Bullet-Time" },
] as const;

export const PALETTES = [
  { id: 0, label: "经典绿", accent: "#00ff66", soft: "rgba(0, 255, 102, 0.16)" },
  { id: 1, label: "锡安青", accent: "#00e5ff", soft: "rgba(0, 229, 255, 0.16)" },
  { id: 2, label: "哨兵红", accent: "#ff4d2e", soft: "rgba(255, 77, 46, 0.18)" },
] as const;

export const FOCUS_PRESETS = [
  { label: "近景", value: 3.4 },
  { label: "中景", value: 6.2 },
  { label: "远景", value: 12.0 },
] as const;

export const DOF_PRESETS = [
  { label: "关闭", value: 0.0 },
  { label: "柔和", value: 0.65 },
  { label: "电影", value: 1.25 },
  { label: "大光圈", value: 2.0 },
] as const;

export const SPEED_PRESETS = [
  { label: "0.4x", value: 0.4 },
  { label: "1.0x", value: 1.0 },
  { label: "1.8x", value: 1.8 },
  { label: "2.6x", value: 2.6 },
] as const;

export const DENSITY_PRESETS = [
  { label: "稀疏", value: 110 },
  { label: "原版", value: 216 },
  { label: "暴雨", value: 240 },
] as const;

export interface StageRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export function createMatrix3dService() {
  const status = signal<Matrix3dStatus>({
    scene: 5,
    matrixCam: 0,
    matrixPalette: 0,
    focusZ: 6.2,
    dof: 1.25,
    rainSpeed: 1.0,
    streams: 148,
    frozen: false,
    grid: true,
    targetFps: 120,
  });
  const subId = signal<string | null>(null);
  const lastRectKey = signal("");

  let attaching = false;
  let initialSynced = false;
  let pollTimer: ReturnType<typeof setInterval> | null = null;
  let rectProvider: (() => StageRect) | null = null;

  const sendCmd = async (cmd: string) => {
    const id = subId();
    if (!id) return;
    try {
      await host.call("ewok.subsurface.cmd", { id, cmd });
    } catch {}
  };

  const syncRect = (rect?: StageRect, force = false) => {
    const id = subId();
    if (!id) return;
    const r = rect ?? rectProvider?.();
    if (!r) return;
    const key = `${r.x},${r.y},${r.w},${r.h}`;
    if (!force && key === lastRectKey()) return;
    lastRectKey.set(key);
    void sendCmd(`rect ${r.x} ${r.y} ${r.w} ${r.h} 1`);
  };

  const attach = async (getRect: () => StageRect) => {
    rectProvider = getRect;
    if (attaching || subId()) return;
    attaching = true;
    try {
      for (let attempt = 0; attempt < 25; attempt++) {
        if (subId()) return;
        try {
          const r = getRect();
          const att = (await host.call("ewok.subsurface.attach", {
            kind: "matrix3d",
            x: r.x,
            y: r.y,
            width: r.w,
            height: r.h,
          })) as { ok?: boolean; id?: string };
          if (att?.ok && att.id) {
            subId.set(att.id);
            lastRectKey.set(`${r.x},${r.y},${r.w},${r.h}`);
            /* Activate Sokol 3D Matrix Digital Rain scene & cinematic DoF defaults. */
            await sendCmd("scene 5");
            await sendCmd("cam 0");
            await sendCmd("dof 1.15");
            await sendCmd("focus 6.0");
            await sendCmd("density 216");
            return;
          }
        } catch {}
        await new Promise((res) => setTimeout(res, 100));
      }
    } finally {
      attaching = false;
    }
  };

  const startPolling = () => {
    if (pollTimer) return;
    pollTimer = setInterval(() => {
      const id = subId();
      if (!id) return;
      void (async () => {
        try {
          const st = (await host.call("ewok.subsurface.status", { id })) as Matrix3dStatus;
          if (st?.ok) {
            if (!initialSynced) {
              initialSynced = true;
              syncRect(undefined, true);
              if (st.scene !== 5) void sendCmd("scene 5");
            }
            const prev = status();
            if (
              prev.fps !== st.fps ||
              prev.drawMs !== st.drawMs ||
              prev.targetFps !== st.targetFps ||
              prev.matrixCam !== st.matrixCam ||
              prev.matrixPalette !== st.matrixPalette ||
              prev.focusZ !== st.focusZ ||
              prev.dof !== st.dof ||
              prev.rainSpeed !== st.rainSpeed ||
              prev.streams !== st.streams ||
              prev.frozen !== st.frozen ||
              prev.grid !== st.grid ||
              prev.drawCalls !== st.drawCalls
            ) {
              status.set(st);
            }
          }
        } catch {}
      })();
    }, 320);
  };

  const dispose = () => {
    if (pollTimer) {
      clearInterval(pollTimer);
      pollTimer = null;
    }
    const id = subId();
    if (id) {
      subId.set(null);
      void host.call("ewok.subsurface.detach", { id }).catch(() => {});
    }
  };

  const actions = {
    setCamMode: async (mode: number) => {
      status.set({ ...status(), matrixCam: mode });
      await sendCmd(`cam ${mode}`);
    },
    setPalette: async (palette: number) => {
      status.set({ ...status(), matrixPalette: palette });
      await sendCmd(`palette ${palette}`);
    },
    setFocus: async (focusZ: number) => {
      const clamped = Math.max(2.0, Math.min(20.0, Math.round(focusZ * 10) / 10));
      status.set({ ...status(), focusZ: clamped });
      await sendCmd(`focus ${clamped.toFixed(1)}`);
    },
    adjustFocus: async (delta: number) => {
      const cur = status().focusZ ?? 6.2;
      await actions.setFocus(cur + delta);
    },
    setDof: async (dof: number) => {
      const clamped = Math.max(0.0, Math.min(2.5, Math.round(dof * 100) / 100));
      status.set({ ...status(), dof: clamped });
      await sendCmd(`dof ${clamped.toFixed(2)}`);
    },
    setSpeed: async (speed: number) => {
      const clamped = Math.max(0.1, Math.min(3.0, Math.round(speed * 100) / 100));
      status.set({ ...status(), rainSpeed: clamped });
      await sendCmd(`speed ${clamped.toFixed(2)}`);
    },
    setDensity: async (count: number) => {
      const clamped = Math.max(60, Math.min(240, Math.round(count)));
      status.set({ ...status(), streams: clamped });
      await sendCmd(`density ${clamped}`);
    },
    orbit: async (dx: number, dy: number) => {
      await sendCmd(`drag ${Math.round(dx)} ${Math.round(dy)}`);
    },
    toggleFreeze: async () => {
      const next = !(status().frozen ?? false);
      status.set({ ...status(), frozen: next });
      await sendCmd(`freeze ${next ? 1 : 0}`);
    },
    toggleGrid: async () => {
      const next = !(status().grid ?? true);
      status.set({ ...status(), grid: next });
      await sendCmd(`grid ${next ? 1 : 0}`);
    },
    cycleRefresh: async () => {
      const cur = status().targetFps ?? 120;
      const next = cur === 60 ? 120 : cur === 120 ? 0 : 60;
      status.set({ ...status(), targetFps: next });
      await sendCmd(`fps ${next}`);
    },
    reset: async () => {
      await sendCmd("reset");
      await sendCmd("cam 0");
      await sendCmd("dof 1.15");
      await sendCmd("focus 6.0");
      await sendCmd("density 216");
    },
  };

  return defineService("os.service.Matrix3d", {
    status,
    subId,
    attach,
    syncRect,
    startPolling,
    dispose,
    actions,
  });
}
