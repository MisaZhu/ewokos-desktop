// os.service.Video — Headless video library & `desk-video` subsurface controller.

import { host, signal } from "nsh";
import { defineService } from "../../shared/entity";

export interface VideoClip {
  name: string;
  title: string;
  path: string;
  sizeMb: string;
}

export interface VideoStatus {
  ok?: boolean;
  playing?: boolean;
  muted?: boolean;
  volume?: number;
  positionMs?: number;
  durationMs?: number;
  width?: number;
  height?: number;
  frameIdx?: number;
  frameCount?: number;
  fps?: number;
  sourceFps?: number;
  hasAudio?: boolean;
  path?: string;
}

export const KNOWN_CLIPS: Record<string, string> = {
  "01-Remotion-120fps.avi": "Remotion 120fps",
  "02-BigBuckBunny-60fps.avi": "Big Buck Bunny",
};

export function formatVideoTime(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  const m = Math.floor(s / 60);
  const rem = s % 60;
  return `${m}:${rem < 10 ? "0" : ""}${rem}`;
}

export function prettyClip(name: string, path: string, size: number): VideoClip {
  const known = KNOWN_CLIPS[name];
  const title =
    known ??
    name
      .replace(/\.avi$/i, "")
      .replace(/^\d+[-_ ]*/, "")
      .replace(/[-_]+/g, " ");
  return { name, title, path, sizeMb: `${(size / (1024 * 1024)).toFixed(1)} MB` };
}

export interface VideoStageRect {
  x: number;
  y: number;
  w: number;
  h: number;
  visible: boolean;
}

export function createVideoService() {
  const clips = signal<VideoClip[]>([]);
  const currentIdx = signal(0);
  const subId = signal<string | null>(null);
  const lastRectKey = signal("");

  const playing = signal(true);
  const muted = signal(false);
  const volume = signal(85);
  const savedVol = signal(85);
  const positionMs = signal(0);
  const durationMs = signal(0);
  const videoW = signal(640);
  const videoH = signal(360);
  const fps = signal(0);
  const sourceFps = signal(60);
  const scrubVal = signal<number | null>(null);

  const lockUntil: Record<string, number> = {};
  const lockField = (field: string, ms = 450) => {
    lockUntil[field] = Date.now() + ms;
  };
  const isLocked = (field: string) => (lockUntil[field] ?? 0) > Date.now();

  let attachingSub = false;
  let initialStatusSynced = false;
  let lastVolSentAt = 0;
  let pendingVolTimer: ReturnType<typeof setTimeout> | null = null;
  let pollTimer: ReturnType<typeof setInterval> | null = null;
  let rectProvider: (() => VideoStageRect) | null = null;

  const sendCmd = (cmd: string) => {
    const id = subId();
    if (!id) return;
    void host.call("ewok.subsurface.cmd", { id, cmd }).catch(() => {});
  };

  const sendVolumeThrottled = (vol: number, immediate = false) => {
    const now = Date.now();
    if (immediate || now - lastVolSentAt >= 40) {
      if (pendingVolTimer) {
        clearTimeout(pendingVolTimer);
        pendingVolTimer = null;
      }
      lastVolSentAt = now;
      sendCmd(`volume ${vol}`);
    } else if (!pendingVolTimer) {
      pendingVolTimer = setTimeout(() => {
        pendingVolTimer = null;
        lastVolSentAt = Date.now();
        sendCmd(`volume ${volume()}`);
      }, 40);
    }
  };

  const syncRect = (rect?: VideoStageRect, force = false) => {
    const id = subId();
    if (!id) return;
    const r = rect ?? rectProvider?.();
    if (!r) return;
    const vis = r.visible ? 1 : 0;
    const key = `${r.x},${r.y},${r.w},${r.h},${vis}`;
    if (!force && key === lastRectKey()) return;
    lastRectKey.set(key);
    sendCmd(`rect ${r.x} ${r.y} ${r.w} ${r.h} ${vis}`);
  };

  const loadLibrary = async (): Promise<string> => {
    try {
      const res = (await host.call("ewok.fs.list", { path: "/usr/media/video" })) as {
        entries?: Array<{ name: string; kind: string; size?: number }>;
      };
      const items = (res?.entries ?? [])
        .filter((e) => e.kind === "file" && e.name.toLowerCase().endsWith(".avi"))
        .sort((a, b) => a.name.localeCompare(b.name))
        .map((e) => prettyClip(e.name, `/usr/media/video/${e.name}`, e.size ?? 0));
      if (items.length > 0) {
        clips.set(items);
        return items[0].path;
      }
    } catch {}
    return "/usr/media/video/01-Remotion-120fps.avi";
  };

  const attach = async (firstPath: string, getRect: () => VideoStageRect) => {
    rectProvider = getRect;
    if (attachingSub || subId()) return;
    attachingSub = true;
    try {
      for (let attempt = 0; attempt < 25; attempt++) {
        if (subId()) return;
        try {
          const r = getRect();
          const att = (await host.call("ewok.subsurface.attach", {
            kind: "video",
            x: r.x,
            y: r.y,
            width: r.w,
            height: r.h,
            media: firstPath,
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
      attachingSub = false;
    }
  };

  let pendingInitialPause = false;
  let initialPauseRetries = 0;

  const selectClip = (idx: number) => {
    const list = clips();
    if (idx < 0 || idx >= list.length) return;
    pendingInitialPause = false;
    currentIdx.set(idx);
    playing.set(true);
    positionMs.set(0);
    lockField("playing", 650);
    lockField("pos", 650);
    sendCmd(`load ${list[idx].path}`);
  };

  const stepClip = (delta: number) => {
    const list = clips();
    if (list.length === 0) return;
    selectClip((currentIdx() + delta + list.length) % list.length);
  };

  const togglePlay = () => {
    const next = !playing();
    pendingInitialPause = false;
    playing.set(next);
    lockField("playing", 450);
    sendCmd(next ? "play" : "pause");
  };

  const toggleMute = () => {
    const next = !muted();
    muted.set(next);
    lockField("muted", 450);
    sendCmd(`mute ${next ? 1 : 0}`);
  };

  const seekBy = (deltaMs: number) => {
    const dur = durationMs();
    if (dur <= 0) return;
    const next = Math.max(0, Math.min(dur - 100, positionMs() + deltaMs));
    positionMs.set(next);
    lockField("pos", 750);
    sendCmd(`seek ${next}`);
  };

  const seekRatio = (ratio: number) => {
    const dur = durationMs();
    if (dur <= 0) return;
    const next = Math.max(0, Math.min(dur - 50, Math.round(dur * ratio)));
    positionMs.set(next);
    lockField("pos", 750);
    sendCmd(`seek ${next}`);
  };

  const setVolume = (vol: number, immediate = false) => {
    const next = Math.max(0, Math.min(100, Math.round(vol)));
    volume.set(next);
    if (next > 0) {
      savedVol.set(next);
      if (muted()) {
        muted.set(false);
        lockField("muted", 650);
        sendCmd("mute 0");
      }
    }
    lockField("vol", 650);
    sendVolumeThrottled(next, immediate);
  };

  const startPolling = (opts?: { startPaused?: boolean }) => {
    if (opts?.startPaused) {
      pendingInitialPause = true;
      initialPauseRetries = 0;
      playing.set(false);
      lockField("playing", 1200);
      sendCmd("pause");
    }
    if (pollTimer) return;
    pollTimer = setInterval(() => {
      const id = subId();
      if (!id) return;
      void (async () => {
        try {
          const st = (await host.call("ewok.subsurface.status", { id })) as VideoStatus;
          if (!st?.ok) return;
          if (!initialStatusSynced) {
            initialStatusSynced = true;
            syncRect(undefined, true);
          }
          if (pendingInitialPause) {
            if (st.playing === false) {
              pendingInitialPause = false;
              playing.set(false);
            } else if (st.playing === true && initialPauseRetries < 6) {
              initialPauseRetries += 1;
              playing.set(false);
              lockField("playing", 800);
              sendCmd("pause");
            } else if (initialPauseRetries >= 6) {
              pendingInitialPause = false;
            }
          } else if (!isLocked("playing") && typeof st.playing === "boolean" && st.playing !== playing()) {
            playing.set(st.playing);
          }
          if (!isLocked("muted") && typeof st.muted === "boolean" && st.muted !== muted()) {
            muted.set(st.muted);
          }
          if (!isLocked("vol") && typeof st.volume === "number" && st.volume !== volume()) {
            volume.set(st.volume);
          }
          if (
            !isLocked("pos") &&
            scrubVal() === null &&
            typeof st.positionMs === "number" &&
            st.positionMs !== positionMs()
          ) {
            positionMs.set(st.positionMs);
          }
          if (typeof st.durationMs === "number" && st.durationMs !== durationMs()) {
            durationMs.set(st.durationMs);
          }
          if (typeof st.fps === "number" && st.fps !== fps()) {
            fps.set(st.fps);
          }
          if (typeof st.sourceFps === "number" && st.sourceFps > 0 && st.sourceFps !== sourceFps()) {
            sourceFps.set(st.sourceFps);
          }
          if (
            typeof st.width === "number" &&
            typeof st.height === "number" &&
            st.width > 0 &&
            st.height > 0 &&
            (st.width !== videoW() || st.height !== videoH())
          ) {
            videoW.set(st.width);
            videoH.set(st.height);
            syncRect(undefined, true);
          }
        } catch {}
      })();
    }, 220);
  };

  const dispose = () => {
    if (pollTimer) {
      clearInterval(pollTimer);
      pollTimer = null;
    }
    if (pendingVolTimer) {
      clearTimeout(pendingVolTimer);
      pendingVolTimer = null;
    }
    const id = subId();
    if (id) {
      subId.set(null);
      void host.call("ewok.subsurface.detach", { id }).catch(() => {});
    }
  };

  return defineService("os.service.Video", {
    clips,
    currentIdx,
    subId,
    playing,
    muted,
    volume,
    savedVol,
    positionMs,
    durationMs,
    videoW,
    videoH,
    fps,
    sourceFps,
    scrubVal,
    sendCmd,
    syncRect,
    attach,
    startPolling,
    dispose,
    actions: {
      loadLibrary,
      selectClip,
      stepClip,
      togglePlay,
      toggleMute,
      seekBy,
      seekRatio,
      setVolume,
    },
  });
}
