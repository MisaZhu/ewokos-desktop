// os.service.Studio3d — Headless `desk-3d` subsurface controller & telemetry service.

import { host, signal } from "nsh";
import { defineService } from "../../shared/entity";

export interface Scene3dStatus {
  ok?: boolean;
  scene?: number;
  shade?: number;
  light?: number;
  autoRotate?: boolean;
  zoom?: number;
  fps?: number;
  targetFps?: number;
  drawMs?: number;
  triangles?: number;
  vertices?: number;
  g2d?: boolean;
  pgl3d?: boolean;
}

export const SCENES = [
  { id: 0, label: "Torus Knot" },
  { id: 1, label: "Solar Orrery" },
  { id: 2, label: "Crystal Core" },
  { id: 3, label: "Wave Field" },
] as const;

export const SHADES = [
  { id: 0, label: "Solid" },
  { id: 1, label: "Wireframe" },
  { id: 2, label: "Normals" },
  { id: 3, label: "Hologram" },
] as const;

export const LIGHTS = [
  { id: 0, label: "Cyan" },
  { id: 1, label: "Neon" },
  { id: 2, label: "Emerald" },
] as const;

export interface StageRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export function createStudio3dService() {
  const status = signal<Scene3dStatus>({});
  const subId = signal<string | null>(null);
  const lastRectKey = signal("");

  let attaching = false;
  let initialStatusSynced = false;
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
            kind: "scene3d",
            x: r.x,
            y: r.y,
            width: r.w,
            height: r.h,
          })) as { ok?: boolean; id?: string };
          if (att?.ok && att.id) {
            subId.set(att.id);
            lastRectKey.set(`${r.x},${r.y},${r.w},${r.h}`);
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
          const st = (await host.call("ewok.subsurface.status", { id })) as Scene3dStatus;
          if (st?.ok) {
            if (!initialStatusSynced) {
              initialStatusSynced = true;
              syncRect(undefined, true);
            }
            const prev = status();
            if (
              prev.fps !== st.fps ||
              prev.drawMs !== st.drawMs ||
              prev.targetFps !== st.targetFps ||
              prev.autoRotate !== st.autoRotate ||
              prev.zoom !== st.zoom ||
              prev.scene !== st.scene ||
              prev.shade !== st.shade ||
              prev.light !== st.light ||
              prev.triangles !== st.triangles ||
              prev.g2d !== st.g2d
            ) {
              status.set(st);
            }
          }
        } catch {}
      })();
    }, 200);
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

  return defineService("os.service.Studio3d", {
    status,
    subId,
    attach,
    startPolling,
    syncRect,
    dispose,
    actions: {
      sendCmd,
      setScene: (sceneId: number) => sendCmd(`scene ${sceneId}`),
      setShade: (shadeId: number) => sendCmd(`shade ${shadeId}`),
      setLight: (lightId: number) => sendCmd(`light ${lightId}`),
      orbit: (dyaw: number, dpitch: number) => sendCmd(`orbit ${dyaw} ${dpitch}`),
      adjustZoom: (delta: number) => {
        const cur = status().zoom ?? 420;
        const next = Math.max(220, Math.min(760, cur + delta));
        return sendCmd(`zoom ${next}`);
      },
      toggleSpin: () => sendCmd(`auto ${status().autoRotate === false ? 1 : 0}`),
      cycleRefresh: () => {
        const cur = status().targetFps ?? 120;
        const next = cur === 60 ? 120 : cur === 120 ? 0 : 60;
        return sendCmd(`fps ${next}`);
      },
      reset: () => sendCmd("reset"),
    },
  });
}
