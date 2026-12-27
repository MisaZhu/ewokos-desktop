// Headless, Zero-UI Scoped Entity Bindings Engine for EwokOS.
//
// Supports BOTH declarative `binding.json` / `bindings.json` (auto-attached per
// App/Widget instance by the runtime) and programmatic `useEntityBindings(...)`
// inside components — sharing one unified, strictly-scoped execution engine.
//
// Architectural guarantees:
// - Strict recursive encapsulation ("parent owns direct children"): rules owned
//   by an instance only resolve `self` and that instance's direct `children[]`.
//   Multiple mounted instances of the same composite Widget are 100% isolated.
// - Event-driven, O(rules watching node), zero polling, microtask-coalesced.
// - 3-layer loop & echo defense: value deduplication, per-target causal path
//   suppression (clean bidirectional `A <-> B` & multi-hop cycle breaking),
//   and depth/wave circuit breakers.
// - Isolated error handling & leak-free disposal on component/widget unmount.

import { cleanup } from "nsh";
import {
  type ControlTreeEvent,
  currentControlInstanceId,
  getDirectChildInstances,
  getInstanceSnapshot,
  type InstanceSnapshot,
  invokeNodeControl,
  registerRootBindingsAttacher,
  subscribeControlTree,
} from "./control";

/** Sentinel returned from `transform` to skip dispatching a binding update. */
export const BINDING_SKIP: unique symbol = Symbol.for("ewok.binding.skip");

export interface BindingGuard {
  /** Require value to be non-nullish (`true`) or nullish (`false`). */
  defined?: boolean;
  /** Require `Boolean(value)` to be `true` or `false`. */
  truthy?: boolean;
  /** Deep-equal match via canonical JSON key. */
  eq?: unknown;
  /** Deep-not-equal match via canonical JSON key. */
  neq?: unknown;
  /** Require value to match at least one element in the array. */
  in?: unknown[];
}

export interface BindingContext {
  ruleId: string;
  ownerInstanceId: string;
  source: InstanceSnapshot;
  target: InstanceSnapshot;
  sourcePath: readonly string[];
  action: string;
  initial: boolean;
}

export interface EntityBindingRule {
  /** Optional stable rule ID for diagnostics (auto-generated if omitted). */
  id?: string;
  /** Set to `false` to disable a rule without removing it (default: `true`). */
  enabled?: boolean;
  /** Source endpoint: `"<target>.state"` or `"<target>.state.<dotted.path>"`. */
  from: string;
  /** Target endpoint: `"<target>.control.<action>"`. */
  to: string;
  /** Wraps the extracted/transformed value into `{ [param]: value }`. */
  param?: string;
  /** Static payload defaults merged before dynamic values. */
  params?: Record<string, unknown>;
  /**
   * Declarative multi-field payload mapping (`binding.json`-friendly).
   * Keys are destination payload fields; values are source paths relative to
   * the extracted value (`"$value"` for raw value, `"$state.x"` for full state).
   */
  map?: Record<string, string>;
  /** Declarative JSON guard condition evaluated before dispatch. */
  when?: BindingGuard;
  /** Sync current source state immediately when source & target are ready (default: `true`). */
  syncInitial?: boolean;
  /** Skip dispatching when extracted/transformed value is `undefined` (default: `true`). */
  skipUndefined?: boolean;
  /** Allow dispatching to all matching direct children instead of flagging ambiguity (default: `false`). */
  fanOut?: boolean;
  /** Optional debounce delay in milliseconds (default: `0`, microtask coalesced). */
  debounceMs?: number;
  /** Optional throttle interval in milliseconds (default: `0`). */
  throttleMs?: number;
  /** Programmatic predicate (code-only, ignored in JSON). */
  filter?: (value: unknown, ctx: BindingContext) => boolean;
  /** Programmatic transform (code-only; return `BINDING_SKIP` to skip dispatch). */
  transform?: (value: unknown, ctx: BindingContext) => unknown;
}

export interface EntityBindingFile {
  version?: number;
  owner?: string;
  bindings: EntityBindingRule[];
}

export interface ParsedStateEndpoint {
  kind: "state";
  target: string;
  path: string[];
}

export interface ParsedControlEndpoint {
  kind: "control";
  target: string;
  action: string;
}

export type BindingErrorCode =
  | "invalid_rule"
  | "ambiguous_target"
  | "filter_error"
  | "transform_error"
  | "dispatch_error"
  | "circuit_break";

export interface BindingErrorEvent {
  code: BindingErrorCode;
  ruleId: string;
  ownerInstanceId: string;
  message: string;
  sourceInstanceId?: string;
  targetInstanceId?: string;
}

export interface BindingStats {
  ownerInstanceId: string;
  ruleCount: number;
  paused: boolean;
  dispatched: number;
  deduped: number;
  suppressedLoops: number;
  skipped: number;
  errors: number;
  circuitBreaks: number;
}

/**
 * Pluggable target resolver interface for future extensibility (defaults to
 * strict `self` + direct `children[]` scoped resolution).
 */
export interface BindingEndpointResolver {
  resolve(ownerInstanceId: string, target: string): InstanceSnapshot[];
}

export interface UseEntityBindingsOptions {
  /** Start paused until `resume()` is called (default: `false`). */
  paused?: boolean;
  /** Maximum causal propagation hops before breaking cycles (default: `8`). */
  maxDepth?: number;
  /** Maximum dispatches per flush wave before circuit breaking (default: `64`). */
  maxDispatchesPerWave?: number;
  /** Optional error/diagnostic callback. */
  onError?: (err: BindingErrorEvent) => void;
  /** Optional custom endpoint resolver (defaults to scoped `self` + direct children). */
  resolver?: BindingEndpointResolver;
}

export interface BindingHandle {
  readonly ownerInstanceId: string;
  readonly ruleCount: number;
  pause: () => void;
  resume: () => void;
  syncNow: () => void;
  getStats: () => BindingStats;
  dispose: () => void;
}

interface CompiledRule {
  id: string;
  rule: EntityBindingRule;
  from: ParsedStateEndpoint;
  to: ParsedControlEndpoint;
  syncInitial: boolean;
  skipUndefined: boolean;
  fanOut: boolean;
  debounceMs: number;
  throttleMs: number;
}

interface EdgeState {
  lastSourceKey?: string;
  lastPayloadKey?: string;
  lastThrottleAt: number;
  debounceTimer: ReturnType<typeof setTimeout> | null;
  throttleTimer: ReturnType<typeof setTimeout> | null;
}

interface PendingDelivery {
  group: BindingGroup;
  compiled: CompiledRule;
  srcInstanceId: string;
  dstInstanceId: string;
  causalPath: Set<string>;
  depth: number;
  initial: boolean;
}

interface BindingGroup {
  id: number;
  ownerInstanceId: string;
  rules: CompiledRule[];
  paused: boolean;
  disposed: boolean;
  maxDepth: number;
  maxDispatchesPerWave: number;
  onError?: (err: BindingErrorEvent) => void;
  resolver: BindingEndpointResolver;
  edges: Map<string, EdgeState>;
  reportedAmbiguity: Set<string>;
  stats: {
    dispatched: number;
    deduped: number;
    suppressedLoops: number;
    skipped: number;
    errors: number;
    circuitBreaks: number;
  };
}

interface CausalFrame {
  path: Set<string>;
  depth: number;
}

interface BindingsRuntimeState {
  nextGroupId: number;
  groupsByOwner: Map<string, Set<BindingGroup>>;
  allGroups: Set<BindingGroup>;
  treeUnsub: (() => void) | null;
  pendingQueue: Map<string, PendingDelivery>;
  flushScheduled: boolean;
  flushing: boolean;
  waveDispatches: number;
  inFlightByTarget: Map<string, CausalFrame>;
}

const DEFAULT_MAX_DEPTH = 8;
const DEFAULT_MAX_WAVE_DISPATCHES = 64;

const g = globalThis as unknown as {
  __EWOK_ROOT_ENTITY?: { id?: string; type?: string; bindings?: unknown };
  __EWOK_BINDINGS_RUNTIME?: BindingsRuntimeState;
};

const brt: BindingsRuntimeState =
  g.__EWOK_BINDINGS_RUNTIME ??
  (g.__EWOK_BINDINGS_RUNTIME = {
    nextGroupId: 1,
    groupsByOwner: new Map(),
    allGroups: new Set(),
    treeUnsub: null,
    pendingQueue: new Map(),
    flushScheduled: false,
    flushing: false,
    waveDispatches: 0,
    inFlightByTarget: new Map(),
  });

const STATE_ENDPOINT_RE = /^([^.\s]+(?:\.[^.\s]+)*?)\.state(?:\.(.+))?$/;
const CONTROL_ENDPOINT_RE = /^([^.\s]+(?:\.[^.\s]+)*?)\.control\.([^.\s]+)$/;

/** Parses `"<target>.state"` or `"<target>.state.<path>"` into a structured endpoint. */
export function parseStateEndpoint(raw: string): ParsedStateEndpoint | null {
  if (typeof raw !== "string") return null;
  const s = raw.trim();
  const m = s.match(STATE_ENDPOINT_RE);
  if (!m) return null;
  const target = m[1].trim();
  if (!target) return null;
  const pathRaw = m[2]?.trim() ?? "";
  const path = pathRaw
    ? pathRaw.split(".").map((seg) => seg.trim())
    : [];
  if (path.some((seg) => seg.length === 0)) return null;
  return { kind: "state", target, path };
}

/** Parses `"<target>.control.<action>"` into a structured endpoint. */
export function parseControlEndpoint(raw: string): ParsedControlEndpoint | null {
  if (typeof raw !== "string") return null;
  const s = raw.trim();
  const m = s.match(CONTROL_ENDPOINT_RE);
  if (!m) return null;
  const target = m[1].trim();
  const action = m[2].trim();
  if (!target || !action) return null;
  return { kind: "control", target, action };
}

/** Accepts either an array of rules or an `EntityBindingFile` object (`{ version?, bindings }`). */
export function normalizeBindingRules(
  input: EntityBindingRule[] | EntityBindingFile | unknown,
): EntityBindingRule[] {
  if (Array.isArray(input)) {
    return input.filter((r): r is EntityBindingRule => Boolean(r && typeof r === "object"));
  }
  if (input && typeof input === "object") {
    const obj = input as { bindings?: unknown };
    if (Array.isArray(obj.bindings)) {
      return obj.bindings.filter(
        (r): r is EntityBindingRule => Boolean(r && typeof r === "object"),
      );
    }
  }
  return [];
}

function isPlainObject(v: unknown): v is Record<string, unknown> {
  if (!v || typeof v !== "object" || Array.isArray(v)) return false;
  const proto = Object.getPrototypeOf(v);
  return proto === Object.prototype || proto === null;
}

function canonicalKey(value: unknown, depth = 0): string {
  if (value === undefined) return "u";
  if (value === null) return "n";
  const t = typeof value;
  if (t === "string") return `s:${value}`;
  if (t === "number") return Number.isNaN(value) ? "d:NaN" : `d:${value}`;
  if (t === "boolean") return value ? "b:1" : "b:0";
  if (depth > 8) return "o:[deep]";
  if (Array.isArray(value)) {
    return `[${value.map((v) => canonicalKey(v, depth + 1)).join(",")}]`;
  }
  if (t === "object") {
    const keys = Object.keys(value as Record<string, unknown>).sort();
    const parts = keys.map(
      (k) => `${JSON.stringify(k)}:${canonicalKey((value as Record<string, unknown>)[k], depth + 1)}`,
    );
    return `{${parts.join(",")}}`;
  }
  return `x:${String(value)}`;
}

function readPath(root: unknown, path: readonly string[]): unknown {
  let cur: unknown = root;
  for (let i = 0; i < path.length; i++) {
    if (cur === null || cur === undefined || typeof cur !== "object") {
      return undefined;
    }
    cur = (cur as Record<string, unknown>)[path[i]];
  }
  return cur;
}

function evaluateGuard(value: unknown, guard: BindingGuard): boolean {
  if (guard.defined === true && (value === undefined || value === null)) return false;
  if (guard.defined === false && value !== undefined && value !== null) return false;
  if (guard.truthy === true && !value) return false;
  if (guard.truthy === false && Boolean(value)) return false;
  if ("eq" in guard && guard.eq !== undefined) {
    if (canonicalKey(value) !== canonicalKey(guard.eq)) return false;
  }
  if ("neq" in guard && guard.neq !== undefined) {
    if (canonicalKey(value) === canonicalKey(guard.neq)) return false;
  }
  if (Array.isArray(guard.in)) {
    const vk = canonicalKey(value);
    if (!guard.in.some((cand) => canonicalKey(cand) === vk)) return false;
  }
  return true;
}

/**
 * Default strictly-scoped resolver: resolves `"self"` to `ownerInstanceId`,
 * and any other target ONLY among `ownerInstanceId`'s direct `children[]`
 * (priority: exact `region` -> exact `entityId` -> unique case-insensitive suffix).
 */
export const scopedChildrenResolver: BindingEndpointResolver = {
  resolve(ownerInstanceId: string, target: string): InstanceSnapshot[] {
    if (target === "self") {
      const self = getInstanceSnapshot(ownerInstanceId);
      return self ? [self] : [];
    }
    const kids = getDirectChildInstances(ownerInstanceId);
    if (kids.length === 0) return [];

    // 1. Exact region match
    const byRegion = kids.filter((k) => k.region === target);
    if (byRegion.length > 0) return byRegion;

    // 2. Exact entityId match
    const byEntity = kids.filter((k) => k.entityId === target);
    if (byEntity.length > 0) return byEntity;

    // 3. Case-insensitive entity suffix match (e.g. "Weather" -> "os.widget.Weather")
    const ql = target.toLowerCase();
    return kids.filter((k) => {
      const suf = (k.entityId.split(".").pop() ?? "").toLowerCase();
      return suf === ql || k.entityId.toLowerCase() === ql;
    });
  },
};

function reportGroupError(
  group: BindingGroup,
  code: BindingErrorCode,
  ruleId: string,
  message: string,
  sourceInstanceId?: string,
  targetInstanceId?: string,
): void {
  if (code === "circuit_break") {
    group.stats.circuitBreaks += 1;
  } else {
    group.stats.errors += 1;
  }
  if (group.onError) {
    try {
      group.onError({
        code,
        ruleId,
        ownerInstanceId: group.ownerInstanceId,
        message,
        sourceInstanceId,
        targetInstanceId,
      });
    } catch {}
  }
}

function edgeKey(ruleId: string, srcId: string, dstId: string): string {
  return `${ruleId}\0${srcId}\0${dstId}`;
}

function queueKey(groupId: number, ruleId: string, srcId: string, dstId: string): string {
  return `${groupId}\0${ruleId}\0${srcId}\0${dstId}`;
}

function getOrCreateEdge(group: BindingGroup, key: string): EdgeState {
  let edge = group.edges.get(key);
  if (!edge) {
    edge = {
      lastThrottleAt: 0,
      debounceTimer: null,
      throttleTimer: null,
    };
    group.edges.set(key, edge);
  }
  return edge;
}

function clearEdgeTimers(edge: EdgeState): void {
  if (edge.debounceTimer !== null) {
    clearTimeout(edge.debounceTimer);
    edge.debounceTimer = null;
  }
  if (edge.throttleTimer !== null) {
    clearTimeout(edge.throttleTimer);
    edge.throttleTimer = null;
  }
}

function pruneInstanceFromGroup(group: BindingGroup, instanceId: string): void {
  const needle = `\0${instanceId}`;
  for (const [k, edge] of group.edges) {
    if (k.includes(needle)) {
      clearEdgeTimers(edge);
      group.edges.delete(k);
    }
  }
  for (const [qk, pending] of brt.pendingQueue) {
    if (
      pending.group === group &&
      (pending.srcInstanceId === instanceId || pending.dstInstanceId === instanceId)
    ) {
      brt.pendingQueue.delete(qk);
    }
  }
  group.reportedAmbiguity.clear();
}

function resolveUniqueOrFanOut(
  group: BindingGroup,
  compiled: CompiledRule,
  targetName: string,
  role: "source" | "target",
): InstanceSnapshot[] {
  const matches = group.resolver.resolve(group.ownerInstanceId, targetName);
  if (matches.length <= 1) return matches;
  if (role === "target" && compiled.fanOut) return matches;

  const ambigKey = `${compiled.id}:${role}:${targetName}:${matches.map((m) => m.instanceId).join(",")}`;
  if (!group.reportedAmbiguity.has(ambigKey)) {
    group.reportedAmbiguity.add(ambigKey);
    reportGroupError(
      group,
      "ambiguous_target",
      compiled.id,
      `Binding '${compiled.id}' ${role} '${targetName}' matched ${matches.length} direct children; assign distinct region props or set fanOut: true`,
    );
  }
  return [];
}

function scheduleFlush(): void {
  if (brt.flushScheduled || brt.flushing) return;
  brt.flushScheduled = true;
  Promise.resolve().then(() => {
    brt.flushScheduled = false;
    void flushPendingDeliveries();
  });
}

function enqueueDelivery(delivery: PendingDelivery): void {
  const { group, compiled, srcInstanceId, dstInstanceId } = delivery;
  if (group.disposed || group.paused) return;

  const ek = edgeKey(compiled.id, srcInstanceId, dstInstanceId);
  const edge = getOrCreateEdge(group, ek);
  const qk = queueKey(group.id, compiled.id, srcInstanceId, dstInstanceId);

  const commitToMicrotask = () => {
    if (group.disposed || group.paused) return;
    brt.pendingQueue.set(qk, delivery);
    scheduleFlush();
  };

  if (!delivery.initial && compiled.debounceMs > 0) {
    if (edge.debounceTimer !== null) clearTimeout(edge.debounceTimer);
    edge.debounceTimer = setTimeout(() => {
      edge.debounceTimer = null;
      commitToMicrotask();
    }, compiled.debounceMs);
    return;
  }

  if (!delivery.initial && compiled.throttleMs > 0) {
    const now = Date.now();
    const elapsed = now - edge.lastThrottleAt;
    if (elapsed >= compiled.throttleMs) {
      edge.lastThrottleAt = now;
      commitToMicrotask();
    } else if (edge.throttleTimer === null) {
      edge.throttleTimer = setTimeout(() => {
        edge.throttleTimer = null;
        edge.lastThrottleAt = Date.now();
        commitToMicrotask();
      }, compiled.throttleMs - elapsed);
    }
    return;
  }

  commitToMicrotask();
}

function evaluateRuleEdge(
  group: BindingGroup,
  compiled: CompiledRule,
  src: InstanceSnapshot,
  dst: InstanceSnapshot,
  causal: CausalFrame | undefined,
  initial: boolean,
): void {
  if (group.disposed || group.paused) return;
  if (!src.hasState || !dst.hasControl) return;

  const rawValue =
    compiled.from.path.length === 0
      ? src.state
      : readPath(src.state, compiled.from.path);
  const srcKey = canonicalKey(rawValue);
  const ek = edgeKey(compiled.id, src.instanceId, dst.instanceId);
  const edge = getOrCreateEdge(group, ek);

  // Layer 2 anti-loop: if `dst` is already on the causal path that caused `src`
  // to change, sync this reverse edge's baseline key and suppress the echo so
  // bidirectional `A <-> B` bindings never ping-pong yet stay ready for future
  // user edits from either side.
  if (causal && causal.path.has(dst.instanceId)) {
    edge.lastSourceKey = srcKey;
    edge.lastPayloadKey = undefined;
    group.stats.suppressedLoops += 1;
    return;
  }

  const nextDepth = causal ? causal.depth + 1 : 1;
  if (nextDepth > group.maxDepth) {
    reportGroupError(
      group,
      "circuit_break",
      compiled.id,
      `Binding '${compiled.id}' exceeded max causal depth (${group.maxDepth})`,
      src.instanceId,
      dst.instanceId,
    );
    return;
  }

  // Layer 1 dedup: if source value for this edge hasn't changed since last delivery, skip.
  if (!initial && edge.lastSourceKey !== undefined && edge.lastSourceKey === srcKey) {
    group.stats.deduped += 1;
    return;
  }

  const nextPath = new Set<string>(causal ? causal.path : []);
  nextPath.add(src.instanceId);

  enqueueDelivery({
    group,
    compiled,
    srcInstanceId: src.instanceId,
    dstInstanceId: dst.instanceId,
    causalPath: nextPath,
    depth: nextDepth,
    initial,
  });
}

async function executeDelivery(delivery: PendingDelivery): Promise<void> {
  const { group, compiled, srcInstanceId, dstInstanceId, causalPath, depth, initial } = delivery;
  if (group.disposed || group.paused) return;

  const src = getInstanceSnapshot(srcInstanceId);
  const dst = getInstanceSnapshot(dstInstanceId);
  if (!src || !dst || !src.hasState || !dst.hasControl) return;

  const rawValue =
    compiled.from.path.length === 0
      ? src.state
      : readPath(src.state, compiled.from.path);
  const srcKey = canonicalKey(rawValue);
  const ek = edgeKey(compiled.id, srcInstanceId, dstInstanceId);
  const edge = getOrCreateEdge(group, ek);

  if (!initial && edge.lastSourceKey !== undefined && edge.lastSourceKey === srcKey) {
    group.stats.deduped += 1;
    return;
  }
  if (rawValue === undefined && compiled.skipUndefined && compiled.from.path.length > 0) {
    edge.lastSourceKey = srcKey;
    group.stats.skipped += 1;
    return;
  }

  if (compiled.rule.when && !evaluateGuard(rawValue, compiled.rule.when)) {
    edge.lastSourceKey = srcKey;
    group.stats.skipped += 1;
    return;
  }

  const ctx: BindingContext = {
    ruleId: compiled.id,
    ownerInstanceId: group.ownerInstanceId,
    source: src,
    target: dst,
    sourcePath: compiled.from.path,
    action: compiled.to.action,
    initial,
  };

  if (typeof compiled.rule.filter === "function") {
    let keep = false;
    try {
      keep = Boolean(compiled.rule.filter(rawValue, ctx));
    } catch (err) {
      reportGroupError(
        group,
        "filter_error",
        compiled.id,
        err instanceof Error ? err.message : String(err),
        srcInstanceId,
        dstInstanceId,
      );
      return;
    }
    if (!keep) {
      edge.lastSourceKey = srcKey;
      group.stats.skipped += 1;
      return;
    }
  }

  let finalValue: unknown = rawValue;
  if (typeof compiled.rule.transform === "function") {
    try {
      finalValue = compiled.rule.transform(rawValue, ctx);
    } catch (err) {
      reportGroupError(
        group,
        "transform_error",
        compiled.id,
        err instanceof Error ? err.message : String(err),
        srcInstanceId,
        dstInstanceId,
      );
      return;
    }
    if (finalValue === BINDING_SKIP) {
      edge.lastSourceKey = srcKey;
      group.stats.skipped += 1;
      return;
    }
    if (finalValue === undefined && compiled.skipUndefined) {
      edge.lastSourceKey = srcKey;
      group.stats.skipped += 1;
      return;
    }
  }

  const payload: Record<string, unknown> = compiled.rule.params
    ? { ...compiled.rule.params }
    : {};

  if (compiled.rule.map && isPlainObject(compiled.rule.map)) {
    for (const [dstKey, expr] of Object.entries(compiled.rule.map)) {
      if (expr === "$value") {
        payload[dstKey] = finalValue;
      } else if (expr.startsWith("$state.")) {
        payload[dstKey] = readPath(src.state, expr.slice(7).split("."));
      } else {
        payload[dstKey] = readPath(finalValue, expr.split("."));
      }
    }
  } else if (compiled.rule.param) {
    payload[compiled.rule.param] = finalValue;
  } else if (isPlainObject(finalValue)) {
    Object.assign(payload, finalValue);
  } else {
    payload.value = finalValue;
  }

  const payloadKey = `${compiled.to.action}\0${canonicalKey(payload)}`;
  edge.lastSourceKey = srcKey;

  if (!initial && edge.lastPayloadKey !== undefined && edge.lastPayloadKey === payloadKey) {
    group.stats.deduped += 1;
    return;
  }
  edge.lastPayloadKey = payloadKey;

  // Layer 3 circuit breaker: cap dispatches per wave against oscillating transforms (`x => x + 1`).
  if (brt.waveDispatches >= group.maxDispatchesPerWave) {
    reportGroupError(
      group,
      "circuit_break",
      compiled.id,
      `Binding wave exceeded max dispatches (${group.maxDispatchesPerWave})`,
      srcInstanceId,
      dstInstanceId,
    );
    return;
  }
  brt.waveDispatches += 1;
  group.stats.dispatched += 1;

  const targetCausal = new Set<string>(causalPath);
  targetCausal.add(dstInstanceId);
  const prevFrame = brt.inFlightByTarget.get(dstInstanceId);
  brt.inFlightByTarget.set(dstInstanceId, { path: targetCausal, depth });
  try {
    const res = await invokeNodeControl(dstInstanceId, compiled.to.action, payload);
    if (!res.ok) {
      reportGroupError(
        group,
        "dispatch_error",
        compiled.id,
        res.error || `control '${compiled.to.action}' failed`,
        srcInstanceId,
        dstInstanceId,
      );
    }
  } catch (err) {
    reportGroupError(
      group,
      "dispatch_error",
      compiled.id,
      err instanceof Error ? err.message : String(err),
      srcInstanceId,
      dstInstanceId,
    );
  } finally {
    if (prevFrame) {
      brt.inFlightByTarget.set(dstInstanceId, prevFrame);
    } else {
      brt.inFlightByTarget.delete(dstInstanceId);
    }
  }
}

async function flushPendingDeliveries(): Promise<void> {
  if (brt.flushing) return;
  brt.flushing = true;
  brt.waveDispatches = 0;
  try {
    while (brt.pendingQueue.size > 0) {
      const batch = Array.from(brt.pendingQueue.values());
      brt.pendingQueue.clear();
      for (const delivery of batch) {
        await executeDelivery(delivery);
      }
    }
  } finally {
    brt.flushing = false;
    brt.waveDispatches = 0;
    if (brt.pendingQueue.size > 0) {
      scheduleFlush();
    }
  }
}

function triggerGroupForEvent(group: BindingGroup, ev: ControlTreeEvent): void {
  if (group.disposed || group.paused) return;

  if (ev.type === "unmounted") {
    pruneInstanceFromGroup(group, ev.instanceId);
    return;
  }

  if (ev.type === "controlCleared") {
    pruneInstanceFromGroup(group, ev.instanceId);
    return;
  }

  const causal = brt.inFlightByTarget.get(ev.instanceId);

  for (const compiled of group.rules) {
    const sources = resolveUniqueOrFanOut(group, compiled, compiled.from.target, "source");
    const targets = resolveUniqueOrFanOut(group, compiled, compiled.to.target, "target");
    if (sources.length === 0 || targets.length === 0) continue;

    for (const src of sources) {
      const srcMatched = src.instanceId === ev.instanceId;
      for (const dst of targets) {
        const dstMatched = dst.instanceId === ev.instanceId;
        if (!srcMatched && !dstMatched) continue;

        if (ev.type === "stateChanged") {
          if (srcMatched) {
            evaluateRuleEdge(group, compiled, src, dst, causal, false);
          }
        } else if (ev.type === "controlReady" || ev.type === "mounted") {
          // Lazy attach: when EITHER source or target finishes mounting & registering
          // control, sync initial state if both sides are ready and syncInitial is on.
          if (compiled.syncInitial && src.hasState && dst.hasControl) {
            const ek = edgeKey(compiled.id, src.instanceId, dst.instanceId);
            const existing = group.edges.get(ek);
            if (!existing || existing.lastSourceKey === undefined) {
              evaluateRuleEdge(group, compiled, src, dst, causal, true);
            }
          }
        }
      }
    }
  }
}

function handleControlTreeEvent(ev: ControlTreeEvent): void {
  // O(1) owner lookup: a node event can ONLY affect rules owned by the node
  // itself (via `"self"`) or by its direct `hostInstanceId` (parent -> child).
  const selfGroups = brt.groupsByOwner.get(ev.instanceId);
  if (selfGroups) {
    for (const group of [...selfGroups]) {
      triggerGroupForEvent(group, ev);
    }
  }
  if (ev.hostInstanceId && ev.hostInstanceId !== ev.instanceId) {
    const parentGroups = brt.groupsByOwner.get(ev.hostInstanceId);
    if (parentGroups) {
      for (const group of [...parentGroups]) {
        triggerGroupForEvent(group, ev);
      }
    }
  }
}

function ensureTreeSubscription(): void {
  if (brt.treeUnsub || brt.allGroups.size === 0) return;
  brt.treeUnsub = subscribeControlTree(handleControlTreeEvent);
}

function releaseTreeSubscriptionIfIdle(): void {
  if (brt.allGroups.size === 0 && brt.treeUnsub) {
    brt.treeUnsub();
    brt.treeUnsub = null;
  }
}

function syncGroupNow(group: BindingGroup, initial: boolean): void {
  if (group.disposed || group.paused) return;
  for (const compiled of group.rules) {
    if (initial && !compiled.syncInitial) continue;
    const sources = resolveUniqueOrFanOut(group, compiled, compiled.from.target, "source");
    const targets = resolveUniqueOrFanOut(group, compiled, compiled.to.target, "target");
    if (sources.length === 0 || targets.length === 0) continue;
    for (const src of sources) {
      for (const dst of targets) {
        evaluateRuleEdge(group, compiled, src, dst, undefined, initial);
      }
    }
  }
}

/**
 * Attaches headless scoped binding rules to a specific `ownerInstanceId`.
 * Used automatically by the runtime for `binding.json` declarations and
 * directly by `useEntityBindings(...)`.
 */
export function attachEntityBindings(
  ownerInstanceId: string,
  rulesInput: EntityBindingRule[] | EntityBindingFile | unknown,
  opts: UseEntityBindingsOptions = {},
): BindingHandle {
  const rawRules = normalizeBindingRules(rulesInput);
  const compiledRules: CompiledRule[] = [];

  const group: BindingGroup = {
    id: brt.nextGroupId++,
    ownerInstanceId,
    rules: compiledRules,
    paused: Boolean(opts.paused),
    disposed: false,
    maxDepth:
      typeof opts.maxDepth === "number" && opts.maxDepth >= 1
        ? Math.floor(opts.maxDepth)
        : DEFAULT_MAX_DEPTH,
    maxDispatchesPerWave:
      typeof opts.maxDispatchesPerWave === "number" && opts.maxDispatchesPerWave >= 1
        ? Math.floor(opts.maxDispatchesPerWave)
        : DEFAULT_MAX_WAVE_DISPATCHES,
    onError: opts.onError,
    resolver: opts.resolver ?? scopedChildrenResolver,
    edges: new Map(),
    reportedAmbiguity: new Set(),
    stats: {
      dispatched: 0,
      deduped: 0,
      suppressedLoops: 0,
      skipped: 0,
      errors: 0,
      circuitBreaks: 0,
    },
  };

  for (let i = 0; i < rawRules.length; i++) {
    const rule = rawRules[i];
    if (rule.enabled === false) continue;
    const id =
      typeof rule.id === "string" && rule.id.trim().length > 0
        ? rule.id.trim()
        : `rule#${i}`;
    const from = parseStateEndpoint(rule.from);
    const to = parseControlEndpoint(rule.to);
    if (!from || !to) {
      reportGroupError(
        group,
        "invalid_rule",
        id,
        `Invalid binding endpoints: from='${String(rule.from ?? "")}', to='${String(rule.to ?? "")}'`,
      );
      continue;
    }
    compiledRules.push({
      id,
      rule,
      from,
      to,
      syncInitial: rule.syncInitial !== false,
      skipUndefined: rule.skipUndefined !== false,
      fanOut: rule.fanOut === true,
      debounceMs:
        typeof rule.debounceMs === "number" && rule.debounceMs > 0
          ? Math.floor(rule.debounceMs)
          : 0,
      throttleMs:
        typeof rule.throttleMs === "number" && rule.throttleMs > 0
          ? Math.floor(rule.throttleMs)
          : 0,
    });
  }

  let ownerSet = brt.groupsByOwner.get(ownerInstanceId);
  if (!ownerSet) {
    ownerSet = new Set();
    brt.groupsByOwner.set(ownerInstanceId, ownerSet);
  }
  ownerSet.add(group);
  brt.allGroups.add(group);
  ensureTreeSubscription();

  if (!group.paused && compiledRules.length > 0) {
    syncGroupNow(group, true);
  }

  const dispose = () => {
    if (group.disposed) return;
    group.disposed = true;
    for (const edge of group.edges.values()) {
      clearEdgeTimers(edge);
    }
    group.edges.clear();
    for (const [qk, pending] of brt.pendingQueue) {
      if (pending.group === group) {
        brt.pendingQueue.delete(qk);
      }
    }
    brt.allGroups.delete(group);
    const set = brt.groupsByOwner.get(ownerInstanceId);
    if (set) {
      set.delete(group);
      if (set.size === 0) {
        brt.groupsByOwner.delete(ownerInstanceId);
      }
    }
    releaseTreeSubscriptionIfIdle();
  };

  return {
    ownerInstanceId,
    ruleCount: compiledRules.length,
    pause() {
      group.paused = true;
    },
    resume() {
      if (group.disposed) return;
      const wasPaused = group.paused;
      group.paused = false;
      if (wasPaused) {
        syncGroupNow(group, false);
      }
    },
    syncNow() {
      syncGroupNow(group, true);
    },
    getStats(): BindingStats {
      return {
        ownerInstanceId,
        ruleCount: compiledRules.length,
        paused: group.paused,
        ...group.stats,
      };
    },
    dispose,
  };
}

/**
 * Component-level hook for declarative/programmatic headless entity bindings.
 * Automatically scopes rules to the calling App or Widget instance (`self` +
 * its direct children) and cleans up on unmount.
 */
export function useEntityBindings(
  rules: EntityBindingRule[] | EntityBindingFile,
  opts: UseEntityBindingsOptions = {},
): BindingHandle {
  const ownerId = currentControlInstanceId();
  const handle = attachEntityBindings(ownerId, rules, opts);
  cleanup(() => {
    handle.dispose();
  });
  return handle;
}

/** Returns diagnostics for all active binding groups (optionally filtered by owner instance). */
export function listActiveBindings(ownerInstanceId?: string): BindingStats[] {
  const groups = ownerInstanceId
    ? Array.from(brt.groupsByOwner.get(ownerInstanceId) ?? [])
    : Array.from(brt.allGroups);
  return groups.map((group) => ({
    ownerInstanceId: group.ownerInstanceId,
    ruleCount: group.rules.length,
    paused: group.paused,
    ...group.stats,
  }));
}

// Auto-attach root entity `binding.json` rules injected into `globalThis.__EWOK_ROOT_ENTITY.bindings`.
registerRootBindingsAttacher((rootInstanceId) => {
  const raw = g.__EWOK_ROOT_ENTITY?.bindings;
  const rules = normalizeBindingRules(raw);
  if (rules.length > 0) {
    attachEntityBindings(rootInstanceId, rules);
  }
});
