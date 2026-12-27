// os.service.Music — Headless audio library & `desk-audio` playback controller.

import { effect, host, signal } from "nsh";
import { defineService } from "../../shared/entity";

export interface TrackInfo {
  name: string;
  title: string;
  artist: string;
  path: string;
  size: number;
}

export interface AudioStatus {
  ok?: boolean;
  playing?: boolean;
  mode?: number;
  volume?: number;
  positionMs?: number;
  durationMs?: number;
  sampleRate?: number;
  channels?: number;
  bitrateKbps?: number;
  fps?: number;
  soundDev?: boolean;
  path?: string;
}

export const KNOWN_TRACK_META: Record<string, { title: string; artist: string }> = {
  "01-Sleepy-Cat-Alejandro-Magana.mp3": { title: "Sleepy Cat", artist: "Alejandro Magana" },
  "02-Sweet-September-Arulo.mp3": { title: "Sweet September", artist: "Arulo" },
  "03-Lo-Fi-01-Lily-J.mp3": { title: "Lo-Fi 01", artist: "Lily J" },
  "04-Smooth-Meditation-Arulo.mp3": { title: "Smooth Meditation", artist: "Arulo" },
  "05-You-Got-Jazz-Diego-Nava.mp3": { title: "You Got Jazz", artist: "Diego Nava" },
  "06-Forest-Walk-Eugenio-Mininni.mp3": { title: "Forest Walk", artist: "Eugenio Mininni" },
  "07-Hazy-After-Hours-Alejandro-Magana.mp3": { title: "Hazy After Hours", artist: "Alejandro Magana" },
  "09-Cool-Vibes-Kevin-MacLeod.mp3": { title: "Cool Vibes", artist: "Kevin MacLeod" },
  "10-Dreamy-Flashback-Kevin-MacLeod.mp3": { title: "Dreamy Flashback", artist: "Kevin MacLeod" },
};

export const VIZ_MODES = [
  { id: 0, label: "Spectrum" },
  { id: 1, label: "Wave" },
  { id: 2, label: "Aurora" },
] as const;

export function formatAudioTime(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const m = Math.floor(total / 60);
  const s = total % 60;
  return `${m}:${s < 10 ? "0" : ""}${s}`;
}

export function prettyTrack(name: string, path: string, size: number): TrackInfo {
  const known = KNOWN_TRACK_META[name];
  if (known) return { name, title: known.title, artist: known.artist, path, size };
  const clean = name.replace(/\.mp3$/i, "").replace(/^\d+[-_ ]*/, "").replace(/[-_]+/g, " ");
  return { name, title: clean || name, artist: "Local Audio", path, size };
}

export interface AudioStageRect {
  x: number;
  y: number;
  w: number;
  h: number;
  visible: boolean;
}

export function createMusicService() {
  const tracks = signal<TrackInfo[]>([]);
  const currentIdx = signal(0);
  const subId = signal<string | null>(null);
  const lastRectKey = signal("");

  const playing = signal(true);
  const visMode = signal(0);
  const volume = signal(85);
  const savedVol = signal(85);
  const positionMs = signal(0);
  const durationMs = signal(0);
  const sampleRate = signal(48000);
  const bitrateKbps = signal(192);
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
  let rectProvider: (() => AudioStageRect) | null = null;

  // Prevent background process hibernation while active audio playback is running
  // so users can keep listening while adjusting Sound in System Settings.
  effect(() => {
    const active = Boolean(subId()) && playing();
    void host.call("ewok.lifecycle.setKeepAlive", { active }).catch(() => {});
  });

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

  const syncRect = (rect?: AudioStageRect, force = false) => {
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
      const res = (await host.call("ewok.fs.list", { path: "/usr/media/audio" })) as {
        entries?: Array<{ name: string; kind: string; size?: number }>;
      };
      const items = (res?.entries ?? [])
        .filter((e) => e.kind === "file" && e.name.toLowerCase().endsWith(".mp3"))
        .sort((a, b) => a.name.localeCompare(b.name))
        .map((e) => prettyTrack(e.name, `/usr/media/audio/${e.name}`, e.size ?? 0));
      if (items.length > 0) {
        tracks.set(items);
        return items[0].path;
      }
    } catch {}
    return "/usr/media/audio/01-Sleepy-Cat.mp3";
  };

  const attach = async (initialPath: string, getRect: () => AudioStageRect) => {
    rectProvider = getRect;
    if (attachingSub || subId()) return;
    attachingSub = true;
    try {
      for (let attempt = 0; attempt < 25; attempt++) {
        if (subId()) return;
        try {
          const r = getRect();
          const att = (await host.call("ewok.subsurface.attach", {
            kind: "audio",
            x: r.x,
            y: r.y,
            width: r.w,
            height: r.h,
            media: initialPath,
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

  const selectTrack = (idx: number) => {
    const list = tracks();
    if (idx < 0 || idx >= list.length) return;
    pendingInitialPause = false;
    currentIdx.set(idx);
    playing.set(true);
    positionMs.set(0);
    lockField("playing", 600);
    lockField("pos", 600);
    sendCmd(`load ${list[idx].path}`);
  };

  const togglePlay = () => {
    const next = !playing();
    pendingInitialPause = false;
    playing.set(next);
    lockField("playing", 450);
    sendCmd(next ? "play" : "pause");
  };

  const stepTrack = (delta: number) => {
    const list = tracks();
    if (list.length === 0) return;
    selectTrack((currentIdx() + delta + list.length) % list.length);
  };

  const setMode = (id: number) => {
    if (visMode() === id) return;
    visMode.set(id);
    lockField("mode", 450);
    sendCmd(`mode ${id}`);
  };

  const seekToRatio = (ratio: number) => {
    const dur = durationMs();
    if (dur <= 0) return;
    const ms = Math.max(0, Math.min(dur, Math.round(dur * ratio)));
    positionMs.set(ms);
    lockField("pos", 750);
    sendCmd(`seek ${ms}`);
  };

  const setVolume = (vol: number, immediate = false) => {
    const next = Math.max(0, Math.min(100, Math.round(vol)));
    volume.set(next);
    if (next > 0) savedVol.set(next);
    lockField("vol", 650);
    sendVolumeThrottled(next, immediate);
  };

  const toggleMute = () => {
    const cur = volume();
    if (cur > 0) {
      savedVol.set(cur);
      volume.set(0);
      lockField("vol", 650);
      sendVolumeThrottled(0, true);
    } else {
      const restored = Math.max(25, savedVol());
      volume.set(restored);
      lockField("vol", 650);
      sendVolumeThrottled(restored, true);
    }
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
          const st = (await host.call("ewok.subsurface.status", { id })) as AudioStatus;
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
          if (!isLocked("mode") && typeof st.mode === "number" && st.mode !== visMode()) {
            visMode.set(st.mode);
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
          if (typeof st.sampleRate === "number" && st.sampleRate > 0 && st.sampleRate !== sampleRate()) {
            sampleRate.set(st.sampleRate);
          }
          if (typeof st.bitrateKbps === "number" && st.bitrateKbps > 0 && st.bitrateKbps !== bitrateKbps()) {
            bitrateKbps.set(st.bitrateKbps);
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

  return defineService("os.service.Music", {
    tracks,
    currentIdx,
    subId,
    playing,
    visMode,
    volume,
    savedVol,
    positionMs,
    durationMs,
    sampleRate,
    bitrateKbps,
    scrubVal,
    sendCmd,
    syncRect,
    attach,
    startPolling,
    dispose,
    actions: {
      loadLibrary,
      selectTrack,
      togglePlay,
      stepTrack,
      setMode,
      seekToRatio,
      setVolume,
      toggleMute,
    },
  });
}
