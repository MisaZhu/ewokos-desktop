// Douyin-style Vertical App Feed Controller (`os.service.MobileAppFeed`).
//
// Pure, framework-agnostic state machine + compositor transform orchestrator
// for seamless 1:1 vertical swipe app switching in `desktop-mobile`:
//   - Drives `deskd` via pure 1:1 vertical translation (`scaleX=1, scaleY=1, opacity=1`),
//     staying on `deskd`'s zero-scale hardware `/dev/g2d` / 4-core ARM64 NEON blit fast path
//     with zero app re-layout or re-render.
//   - Maintains a stable feed order (`orderStrategy: "stable" | "mru"`) so repeated upward
//     swipes traverse every open app predictably (0 -> 1 -> 2 -> ...) instead of ping-ponging.
//   - Coalesces drag updates to integer pixels at <= 60 Hz to keep IPC overhead minimal even
//     on Raspberry Pi Zero 2 W, while supporting mid-drag direction reversal, velocity+distance
//     commit physics, rapid consecutive flick interruption, and clean transform hygiene.

import { signal } from "nsh";
import type { WinInfo, WindowTransformOptions } from "../../shared/shell";

export type FeedDirection = -1 | 0 | 1;
export type FeedOrderStrategy = "stable" | "mru";
export type FeedEdgeBehavior = "loop" | "rubberband";

export interface AppFeedConfig {
  /** `"stable"` preserves vertical feed slots across focus changes; `"mru"` follows WM order. */
  orderStrategy?: FeedOrderStrategy;
  /** `"loop"` wraps around endlessly like Douyin when >= 2 apps exist; `"rubberband"` bounces at ends. */
  edgeBehavior?: FeedEdgeBehavior;
  /** Fraction of work-area height required to commit a switch without flick velocity. */
  commitDistanceRatio?: number;
  /** Pointer velocity threshold (pt/ms) that commits a quick flick even on a short swipe. */
  commitVelocityPtPerMs?: number;
  /** Minimum drag distance (pt) before a quick flick is allowed to commit. */
  minFlickDistancePt?: number;
  /** Base settle animation duration (ms) for a full-height transition. */
  settleDurationMs?: number;
  /** Minimum interval (ms) between live drag transform IPC flushes (~16ms = 60fps). */
  dragThrottleMs?: number;
  /** How long (ms) the lightweight HUD pill stays visible after a transition finishes. */
  hudHideDelayMs?: number;
}

export interface AppFeedWmAdapter {
  activate: (id: number) => Promise<unknown> | void;
  raise: (id: number) => Promise<unknown> | void;
  restore: (id: number) => Promise<unknown> | void;
  setTransform: (id: number, opts: WindowTransformOptions) => Promise<unknown> | void;
}

export interface AppFeedDeps {
  getWindows: () => WinInfo[];
  getWorkHeight: () => number;
  wm: AppFeedWmAdapter;
  onBeforeSwitch?: () => void;
  now?: () => number;
}

export interface AppFeedHudSnapshot {
  active: WinInfo | null;
  target: WinInfo | null;
  direction: FeedDirection;
  /** Normalized progress in [-1, 1]; negative = dragging up (next), positive = dragging down (prev). */
  progress: number;
  index: number;
  total: number;
  dragging: boolean;
}

export interface AppFeedController {
  readonly feedWindows: () => WinInfo[];
  readonly activeWindow: () => WinInfo | null;
  readonly activeIndex: () => number;
  readonly isDragging: () => boolean;
  readonly hudVisible: () => boolean;
  readonly hudSnapshot: () => AppFeedHudSnapshot;
  readonly config: Required<AppFeedConfig>;

  syncWindows: (windows: WinInfo[]) => void;
  beginDrag: (pointerY: number, initialDir?: FeedDirection, initialDy?: number) => boolean;
  updateDrag: (pointerY: number) => void;
  endDrag: () => void;
  cancelDrag: () => void;
  step: (dir: 1 | -1) => boolean;
  jumpTo: (winId: number) => boolean;
  resetTransforms: () => void;
  dispose: () => void;
}

const DEFAULT_CONFIG: Required<AppFeedConfig> = {
  orderStrategy: "stable",
  edgeBehavior: "loop",
  commitDistanceRatio: 0.12,
  commitVelocityPtPerMs: 0.25,
  minFlickDistancePt: 16,
  settleDurationMs: 220,
  dragThrottleMs: 16,
  hudHideDelayMs: 720,
};

const IDENTITY_TRANSFORM: WindowTransformOptions = {
  tx: 0,
  ty: 0,
  scaleX: 1,
  scaleY: 1,
  opacity: 1,
  durationMs: 0,
  ease: "none",
  reset: true,
};

function clamp(v: number, lo: number, hi: number): number {
  return Math.max(lo, Math.min(hi, v));
}

/** Gentle iOS/Douyin rubber-band damping when pulling past an unavailable boundary. */
export function applyRubberBand(delta: number, span: number): number {
  const safeSpan = Math.max(120, span);
  const abs = Math.abs(delta);
  const damped = (abs * 0.28) / (1 + abs / (safeSpan * 1.4));
  return delta < 0 ? -damped : damped;
}

/** Reconciles stable vertical feed order against the latest WM window snapshot.
 *  When a background app hibernates or wakes up (changing its `win.id` while
 *  keeping the same `app` id), its ring slot is replaced in-place so infinite
 *  circular up/down traversal never scrambles or ping-pongs. */
export function reconcileFeedOrder(
  prevOrder: number[],
  windows: WinInfo[],
  activeId: number | null,
  strategy: FeedOrderStrategy,
  prevAppById?: Map<number, string>,
): number[] {
  if (windows.length === 0) return [];
  if (strategy === "mru") {
    return windows.map((w) => w.id);
  }
  const present = new Set<number>();
  for (const w of windows) present.add(w.id);

  // Collect newly appeared windows grouped by `app` id for in-place slot substitution.
  const prevSet = new Set(prevOrder);
  const newcomerByApp = new Map<string, number[]>();
  for (const w of windows) {
    if (!prevSet.has(w.id) && w.app) {
      const bucket = newcomerByApp.get(w.app);
      if (bucket) bucket.push(w.id);
      else newcomerByApp.set(w.app, [w.id]);
    }
  }

  const next: number[] = [];
  const seen = new Set<number>();
  for (const id of prevOrder) {
    if (present.has(id) && !seen.has(id)) {
      next.push(id);
      seen.add(id);
      continue;
    }
    const prevApp = prevAppById?.get(id);
    if (prevApp) {
      const bucket = newcomerByApp.get(prevApp);
      while (bucket && bucket.length > 0) {
        const subId = bucket.shift()!;
        if (present.has(subId) && !seen.has(subId)) {
          next.push(subId);
          seen.add(subId);
          break;
        }
      }
    }
  }

  const added: number[] = [];
  for (const w of windows) {
    if (!seen.has(w.id)) {
      added.push(w.id);
      seen.add(w.id);
    }
  }
  if (added.length > 0) {
    const anchorIdx = activeId !== null ? next.indexOf(activeId) : -1;
    if (anchorIdx >= 0 && anchorIdx < next.length - 1) {
      next.splice(anchorIdx + 1, 0, ...added);
    } else {
      next.push(...added);
    }
  }
  return next;
}

export function createAppFeedController(
  deps: AppFeedDeps,
  userConfig: AppFeedConfig = {},
): AppFeedController {
  const config: Required<AppFeedConfig> = { ...DEFAULT_CONFIG, ...userConfig };
  const nowFn = deps.now ?? (() => Date.now());

  let currentOrder: number[] = [];
  const lastAppById = new Map<number, string>();
  const orderedWins = signal<WinInfo[]>([]);
  const activeWinSig = signal<WinInfo | null>(null);
  const activeIdxSig = signal<number>(-1);
  const draggingSig = signal(false);
  const hudVisibleSig = signal(false);
  const hudSig = signal<AppFeedHudSnapshot>({
    active: null,
    target: null,
    direction: 0,
    progress: 0,
    index: 0,
    total: 0,
    dragging: false,
  });

  // Internal non-reactive mirrors so syncWindows() never subscribes a caller's effect
  // to internal output signals (preventing reactive read-write feedback loops).
  let currentOrdered: WinInfo[] = [];
  let currentActive: WinInfo | null = null;
  let currentActiveIdx = -1;

  // Optimistic active ID held briefly across async `wm.activate` so rapid consecutive
  // swipes advance cleanly through 0 -> 1 -> 2 even before the next `ewok.wm.windows` push.
  let pendingActiveId: number | null = null;
  let pendingActiveUntil = 0;

  // Live drag session state.
  let dragActive = false;
  let dragAnchorWin: WinInfo | null = null;
  let dragNeighborWin: WinInfo | null = null;
  let dragDir: FeedDirection = 0;
  let dragStartY = 0;
  let dragLastY = 0;
  let dragLastMs = 0;
  let dragDy = 0;
  let dragVy = 0; // pt/ms (negative = upward flick)
  let dragWorkH = 600;

  // Frame-coalesced IPC state during drag.
  let lastFlushedDy: number | null = null;
  let lastFlushMs = 0;
  let flushTimer: ReturnType<typeof setTimeout> | null = null;

  // Post-transition cleanup + HUD auto-hide timers.
  const dirtyTransformIds = new Set<number>();
  // Tracks minimized neighbors already restored during `prepareNeighbor` so
  // `finalizeTransition` never calls `wm.restore` a second time (which would
  // un-maximize a `maximized` mobile window down to `normal`).
  const stagedRestoredIds = new Set<number>();
  let settleTimer: ReturnType<typeof setTimeout> | null = null;
  let hudTimer: ReturnType<typeof setTimeout> | null = null;
  let disposed = false;

  const clearFlushTimer = () => {
    if (flushTimer !== null) {
      clearTimeout(flushTimer);
      flushTimer = null;
    }
  };

  const clearSettleTimer = () => {
    if (settleTimer !== null) {
      clearTimeout(settleTimer);
      settleTimer = null;
    }
  };

  const clearHudTimer = () => {
    if (hudTimer !== null) {
      clearTimeout(hudTimer);
      hudTimer = null;
    }
  };

  const scheduleHudHide = () => {
    clearHudTimer();
    hudTimer = setTimeout(() => {
      hudTimer = null;
      if (!dragActive && !disposed) {
        hudVisibleSig.set(false);
      }
    }, config.hudHideDelayMs);
  };

  const sendTransform = (winId: number, opts: WindowTransformOptions) => {
    if (opts.reset) {
      dirtyTransformIds.delete(winId);
    } else {
      dirtyTransformIds.add(winId);
    }
    void deps.wm.setTransform(winId, opts);
  };

  const resetAllDirtyTransforms = (exceptIds?: Set<number>) => {
    clearSettleTimer();
    for (const id of Array.from(dirtyTransformIds)) {
      if (exceptIds && exceptIds.has(id)) continue;
      sendTransform(id, IDENTITY_TRANSFORM);
    }
  };

  const resolveActiveFromList = (wins: WinInfo[]): WinInfo | null => {
    if (wins.length === 0) return null;
    const now = nowFn();
    if (pendingActiveId !== null && now <= pendingActiveUntil) {
      const pending = wins.find((w) => w.id === pendingActiveId);
      if (pending) return pending;
    }
    const focusedVisible = wins.find((w) => w.focused && w.state !== "minimized");
    if (focusedVisible) return focusedVisible;
    const anyVisible = wins.find((w) => w.state !== "minimized");
    if (anyVisible) return anyVisible;
    return null;
  };

  const syncWindows = (windows: WinInfo[]) => {
    if (disposed) return;
    const curActive = resolveActiveFromList(windows);
    currentOrder = reconcileFeedOrder(
      currentOrder,
      windows,
      curActive ? curActive.id : null,
      config.orderStrategy,
      lastAppById,
    );

    const byId = new Map<number, WinInfo>();
    lastAppById.clear();
    for (const w of windows) {
      byId.set(w.id, w);
      if (w.app) lastAppById.set(w.id, w.app);
    }

    const nextOrdered: WinInfo[] = [];
    for (const id of currentOrder) {
      const w = byId.get(id);
      if (w) nextOrdered.push(w);
    }

    const listChanged =
      nextOrdered.length !== currentOrdered.length ||
      nextOrdered.some((w, i) => {
        const prev = currentOrdered[i];
        return (
          !prev ||
          prev.id !== w.id ||
          prev.focused !== w.focused ||
          prev.state !== w.state ||
          prev.title !== w.title ||
          prev.hibernated !== w.hibernated
        );
      });
    if (listChanged) {
      currentOrdered = nextOrdered;
      orderedWins.set(nextOrdered);
    }

    const resolvedActive = resolveActiveFromList(currentOrdered);
    const resolvedIdx = resolvedActive
      ? currentOrdered.findIndex((w) => w.id === resolvedActive.id)
      : -1;

    if ((currentActive?.id ?? null) !== (resolvedActive?.id ?? null)) {
      currentActive = resolvedActive;
      activeWinSig.set(resolvedActive);
    } else if (
      currentActive &&
      resolvedActive &&
      (currentActive.state !== resolvedActive.state ||
        currentActive.focused !== resolvedActive.focused ||
        currentActive.title !== resolvedActive.title)
    ) {
      currentActive = resolvedActive;
      activeWinSig.set(resolvedActive);
    }

    if (currentActiveIdx !== resolvedIdx) {
      currentActiveIdx = resolvedIdx;
      activeIdxSig.set(resolvedIdx);
    }

    if (
      pendingActiveId !== null &&
      resolvedActive &&
      resolvedActive.id === pendingActiveId &&
      resolvedActive.focused
    ) {
      pendingActiveId = null;
      pendingActiveUntil = 0;
    }

    // If the window currently being dragged closed unexpectedly, abort cleanly.
    if (dragActive && dragAnchorWin && !byId.has(dragAnchorWin.id)) {
      cancelDrag();
    }
    // Prune closed windows from dirty transform tracking.
    for (const id of Array.from(dirtyTransformIds)) {
      if (!byId.has(id)) dirtyTransformIds.delete(id);
    }
  };

  const resolveNeighbor = (anchor: WinInfo, dir: 1 | -1): WinInfo | null => {
    const list = currentOrdered;
    const n = list.length;
    if (n < 2) return null;
    const idx = list.findIndex((w) => w.id === anchor.id);
    if (idx < 0) return null;

    if (config.edgeBehavior === "loop") {
      const targetIdx = (idx + dir + n) % n;
      const candidate = list[targetIdx];
      return candidate && candidate.id !== anchor.id ? candidate : null;
    }
    const targetIdx = idx + dir;
    if (targetIdx < 0 || targetIdx >= n) return null;
    return list[targetIdx] ?? null;
  };

  const updateHud = (
    active: WinInfo | null,
    target: WinInfo | null,
    direction: FeedDirection,
    progress: number,
    dragging: boolean,
  ) => {
    const list = currentOrdered;
    const focusRef = target ?? active;
    const idx = focusRef ? list.findIndex((w) => w.id === focusRef.id) : -1;
    hudSig.set({
      active,
      target,
      direction,
      progress: clamp(progress, -1, 1),
      index: idx >= 0 ? idx : 0,
      total: list.length,
      dragging,
    });
  };

  /** Stages `neighbor` offscreen at `dir * workH` directly underneath `anchor` without stealing focus. */
  const prepareNeighbor = (anchor: WinInfo, neighbor: WinInfo, dir: 1 | -1, workH: number) => {
    if (neighbor.hibernated) {
      // Avoid waking a cold hibernated app mid-drag; commit will wake & activate it cleanly.
      return;
    }
    if (neighbor.state === "minimized" && !stagedRestoredIds.has(neighbor.id)) {
      stagedRestoredIds.add(neighbor.id);
      void deps.wm.restore(neighbor.id);
    }
    sendTransform(neighbor.id, {
      tx: 0,
      ty: Math.round(dir * workH),
      scaleX: 1,
      scaleY: 1,
      opacity: 1,
      durationMs: 0,
      ease: "none",
    });
    // Raise neighbor above unrelated background windows, then keep anchor directly on top.
    void deps.wm.raise(neighbor.id);
    void deps.wm.raise(anchor.id);
  };

  const flushDragTransforms = (force: boolean) => {
    if (!dragActive || !dragAnchorWin) return;
    const workH = dragWorkH;
    const rawDy = dragDy;
    const clampedDy = dragNeighborWin
      ? clamp(rawDy, -workH, workH)
      : applyRubberBand(rawDy, workH);
    const roundedDy = Math.round(clampedDy);

    if (!force && lastFlushedDy !== null && roundedDy === lastFlushedDy) {
      return;
    }
    lastFlushedDy = roundedDy;
    lastFlushMs = nowFn();

    // Pure 1:1 vertical translation -> zero-scale G2D / NEON fast path in deskd.
    sendTransform(dragAnchorWin.id, {
      tx: 0,
      ty: roundedDy,
      scaleX: 1,
      scaleY: 1,
      opacity: 1,
      durationMs: 0,
      ease: "none",
    });
    if (dragNeighborWin && !dragNeighborWin.hibernated && dragDir !== 0) {
      sendTransform(dragNeighborWin.id, {
        tx: 0,
        ty: Math.round(dragDir * workH + roundedDy),
        scaleX: 1,
        scaleY: 1,
        opacity: 1,
        durationMs: 0,
        ease: "none",
      });
    }
    updateHud(
      dragAnchorWin,
      dragNeighborWin,
      dragDir,
      workH > 0 ? roundedDy / workH : 0,
      true,
    );
  };

  const scheduleCoalescedFlush = () => {
    const elapsed = nowFn() - lastFlushMs;
    if (elapsed >= config.dragThrottleMs) {
      clearFlushTimer();
      flushDragTransforms(false);
      return;
    }
    if (flushTimer === null) {
      flushTimer = setTimeout(() => {
        flushTimer = null;
        flushDragTransforms(false);
      }, Math.max(1, config.dragThrottleMs - elapsed));
    }
  };

  const beginDrag = (
    pointerY: number,
    initialDir: FeedDirection = 0,
    initialDy = 0,
  ): boolean => {
    if (disposed) return false;
    syncWindows(deps.getWindows());
    const anchor = currentActive;
    if (!anchor) return false;

    // Interrupt any in-flight settle cleanly so rapid consecutive drags never drop.
    clearFlushTimer();
    clearHudTimer();
    stagedRestoredIds.clear();
    resetAllDirtyTransforms();
    deps.onBeforeSwitch?.();

    const now = nowFn();
    const seedDy = Number.isFinite(initialDy) ? clamp(initialDy, -40, 40) : 0;
    dragActive = true;
    dragAnchorWin = anchor;
    dragNeighborWin = null;
    dragDir = 0;
    dragStartY = pointerY - seedDy;
    dragLastY = pointerY;
    dragLastMs = now;
    dragDy = seedDy;
    dragVy = 0;
    dragWorkH = Math.max(200, Math.round(deps.getWorkHeight()));
    lastFlushedDy = null;
    lastFlushMs = 0;

    const effectiveDir: FeedDirection =
      initialDir !== 0 ? initialDir : seedDy < -2 ? 1 : seedDy > 2 ? -1 : 0;
    if (effectiveDir !== 0) {
      dragDir = effectiveDir;
      dragNeighborWin = resolveNeighbor(anchor, effectiveDir);
      if (dragNeighborWin) {
        prepareNeighbor(anchor, dragNeighborWin, effectiveDir, dragWorkH);
      }
    }

    draggingSig.set(true);
    hudVisibleSig.set(true);
    if (Math.abs(seedDy) >= 1) {
      flushDragTransforms(true);
    } else {
      updateHud(anchor, dragNeighborWin, dragDir, 0, true);
    }
    return true;
  };

  const updateDrag = (pointerY: number) => {
    if (!dragActive || !dragAnchorWin) return;
    const now = nowFn();
    const dt = Math.max(1, now - dragLastMs);
    const stepY = pointerY - dragLastY;
    const instantVy = stepY / dt;
    dragVy = dt >= 90 ? instantVy : dragVy * 0.55 + instantVy * 0.45;
    dragLastY = pointerY;
    dragLastMs = now;
    dragDy = pointerY - dragStartY;

    const desiredDir: FeedDirection = dragDy < -2 ? 1 : dragDy > 2 ? -1 : dragDir;
    if (desiredDir !== 0 && desiredDir !== dragDir) {
      // Seamless mid-drag reversal ("来回滑"): park previous neighbor offscreen
      // (instead of snapping it to ty=0 behind anchor) and stage the opposite neighbor.
      const prevNeighbor = dragNeighborWin;
      const prevDir = dragDir;
      const nextNeighbor = resolveNeighbor(dragAnchorWin, desiredDir);
      if (prevNeighbor && (!nextNeighbor || prevNeighbor.id !== nextNeighbor.id) && prevDir !== 0) {
        sendTransform(prevNeighbor.id, {
          tx: 0,
          ty: Math.round(prevDir * dragWorkH),
          scaleX: 1,
          scaleY: 1,
          opacity: 1,
          durationMs: 0,
          ease: "none",
        });
      }
      dragDir = desiredDir;
      dragNeighborWin = nextNeighbor;
      if (dragNeighborWin) {
        prepareNeighbor(dragAnchorWin, dragNeighborWin, desiredDir, dragWorkH);
      }
      flushDragTransforms(true);
      return;
    }

    scheduleCoalescedFlush();
  };

  const finalizeTransition = (
    outgoing: WinInfo,
    incoming: WinInfo,
    dir: 1 | -1,
    currentDy: number,
    workH: number,
  ) => {
    const remaining = clamp(workH - Math.abs(currentDy), 0, workH);
    const durationMs = clamp(
      Math.round((remaining / Math.max(1, workH)) * config.settleDurationMs),
      110,
      Math.max(140, config.settleDurationMs),
    );

    if (incoming.hibernated) {
      // Single wake path for deeply hibernated tombstones (avoids double-wake race).
      void deps.wm.activate(incoming.id);
    } else if (incoming.state === "minimized" && !stagedRestoredIds.has(incoming.id)) {
      void deps.wm.restore(incoming.id);
      void deps.wm.activate(incoming.id);
    } else {
      void deps.wm.activate(incoming.id);
    }
    stagedRestoredIds.clear();

    sendTransform(outgoing.id, {
      tx: 0,
      ty: Math.round(-dir * workH),
      scaleX: 1,
      scaleY: 1,
      opacity: 1,
      durationMs,
      ease: "out",
    });
    if (!incoming.hibernated) {
      sendTransform(incoming.id, {
        tx: 0,
        ty: 0,
        scaleX: 1,
        scaleY: 1,
        opacity: 1,
        durationMs,
        ease: "out",
      });
    }

    pendingActiveId = incoming.id;
    pendingActiveUntil = nowFn() + durationMs + 450;
    currentActive = incoming;
    activeWinSig.set(incoming);
    currentActiveIdx = currentOrdered.findIndex((w) => w.id === incoming.id);
    activeIdxSig.set(currentActiveIdx);

    hudVisibleSig.set(true);
    updateHud(incoming, incoming, dir, 0, false);
    scheduleHudHide();

    clearSettleTimer();
    settleTimer = setTimeout(() => {
      settleTimer = null;
      if (dragActive || disposed) return;
      // Restore identity transforms once settled so deskd regains full occlusion culling.
      sendTransform(outgoing.id, IDENTITY_TRANSFORM);
      sendTransform(incoming.id, IDENTITY_TRANSFORM);
    }, durationMs + 40);
  };

  const springBack = (anchor: WinInfo, neighbor: WinInfo | null, dir: FeedDirection, workH: number) => {
    const hadMinimizedRestore = stagedRestoredIds.size > 0;
    stagedRestoredIds.clear();
    const durationMs = 200;
    sendTransform(anchor.id, {
      tx: 0,
      ty: 0,
      scaleX: 1,
      scaleY: 1,
      opacity: 1,
      durationMs,
      ease: "spring",
    });
    if (neighbor && !neighbor.hibernated && dir !== 0) {
      sendTransform(neighbor.id, {
        tx: 0,
        ty: Math.round(dir * workH),
        scaleX: 1,
        scaleY: 1,
        opacity: 1,
        durationMs,
        ease: "out",
      });
    }

    updateHud(anchor, null, 0, 0, false);
    scheduleHudHide();

    clearSettleTimer();
    settleTimer = setTimeout(() => {
      settleTimer = null;
      if (dragActive || disposed) return;
      sendTransform(anchor.id, IDENTITY_TRANSFORM);
      if (neighbor) sendTransform(neighbor.id, IDENTITY_TRANSFORM);
      // Only re-activate anchor if staging a minimized neighbor temporarily stole focus.
      if (hadMinimizedRestore) {
        void deps.wm.raise(anchor.id);
        void deps.wm.activate(anchor.id);
      }
    }, durationMs + 40);
  };

  const endDrag = () => {
    if (!dragActive || !dragAnchorWin) return;
    clearFlushTimer();
    flushDragTransforms(true);

    const anchor = dragAnchorWin;
    const neighbor = dragNeighborWin;
    const dir = dragDir;
    const dy = dragDy;
    const vy = dragVy;
    const workH = dragWorkH;

    dragActive = false;
    dragAnchorWin = null;
    dragNeighborWin = null;
    dragDir = 0;
    lastFlushedDy = null;
    draggingSig.set(false);

    const absDy = Math.abs(dy);
    const directionalVy = dir === 1 ? -vy : dir === -1 ? vy : 0;
    const passedDistance = absDy >= workH * config.commitDistanceRatio;
    const passedFlick =
      directionalVy >= config.commitVelocityPtPerMs && absDy >= config.minFlickDistancePt;

    if (neighbor && dir !== 0 && (passedDistance || passedFlick)) {
      finalizeTransition(anchor, neighbor, dir, dy, workH);
    } else {
      springBack(anchor, neighbor, dir, workH);
    }
  };

  const cancelDrag = () => {
    if (!dragActive) return;
    clearFlushTimer();
    const anchor = dragAnchorWin;
    const neighbor = dragNeighborWin;
    const dir = dragDir;
    const workH = dragWorkH;

    dragActive = false;
    dragAnchorWin = null;
    dragNeighborWin = null;
    dragDir = 0;
    lastFlushedDy = null;
    draggingSig.set(false);

    if (anchor) {
      springBack(anchor, neighbor, dir, workH);
    } else {
      resetAllDirtyTransforms();
      hudVisibleSig.set(false);
    }
  };

  const step = (dir: 1 | -1): boolean => {
    if (disposed) return false;
    syncWindows(deps.getWindows());
    const anchor = currentActive;
    if (!anchor) return false;

    const target = resolveNeighbor(anchor, dir);
    if (!target) {
      // Subtle tactile bounce when stepping against a boundary in rubberband mode.
      const workH = Math.max(200, Math.round(deps.getWorkHeight()));
      sendTransform(anchor.id, {
        tx: 0,
        ty: Math.round(-dir * 26),
        scaleX: 1,
        scaleY: 1,
        opacity: 1,
        durationMs: 90,
        ease: "out",
      });
      clearSettleTimer();
      settleTimer = setTimeout(() => {
        settleTimer = null;
        if (!dragActive && !disposed) {
          springBack(anchor, null, 0, workH);
        }
      }, 95);
      return false;
    }

    clearFlushTimer();
    clearHudTimer();
    stagedRestoredIds.clear();
    resetAllDirtyTransforms();
    deps.onBeforeSwitch?.();

    const workH = Math.max(200, Math.round(deps.getWorkHeight()));
    prepareNeighbor(anchor, target, dir, workH);
    finalizeTransition(anchor, target, dir, 0, workH);
    return true;
  };

  const jumpTo = (winId: number): boolean => {
    if (disposed) return false;
    syncWindows(deps.getWindows());
    const list = currentOrdered;
    const anchor = currentActive;
    const targetIdx = list.findIndex((w) => w.id === winId);
    if (targetIdx < 0) return false;
    const target = list[targetIdx];
    if (!anchor) {
      if (target.state === "minimized") void deps.wm.restore(target.id);
      void deps.wm.activate(target.id);
      return true;
    }
    if (anchor.id === target.id) return false;

    const anchorIdx = list.findIndex((w) => w.id === anchor.id);
    const dir: 1 | -1 = targetIdx >= anchorIdx ? 1 : -1;

    clearFlushTimer();
    clearHudTimer();
    stagedRestoredIds.clear();
    resetAllDirtyTransforms();
    deps.onBeforeSwitch?.();

    const workH = Math.max(200, Math.round(deps.getWorkHeight()));
    prepareNeighbor(anchor, target, dir, workH);
    finalizeTransition(anchor, target, dir, 0, workH);
    return true;
  };

  const dispose = () => {
    disposed = true;
    clearFlushTimer();
    clearSettleTimer();
    clearHudTimer();
    resetAllDirtyTransforms();
  };

  return {
    feedWindows: orderedWins,
    activeWindow: activeWinSig,
    activeIndex: activeIdxSig,
    isDragging: draggingSig,
    hudVisible: hudVisibleSig,
    hudSnapshot: hudSig,
    config,
    syncWindows,
    beginDrag,
    updateDrag,
    endDrag,
    cancelDrag,
    step,
    jumpTo,
    resetTransforms: () => resetAllDirtyTransforms(),
    dispose,
  };
}
