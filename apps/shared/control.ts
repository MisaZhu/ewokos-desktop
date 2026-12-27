// Shared EwokOS Entity Runtime State & Control Protocol (WebOS-aligned).
//
// Gives every standalone App, standalone Widget, and dynamically embedded
// `<Widget>` / `<Application>` a uniform `state` + `control` + `hosted[]`
// contract operable by AI Agents, Shell, and `/bin/nsh --instances/--state/--control`.

import { cleanup, host, untracked } from "nsh";

export type ControlEntityType = "app" | "widget";

export interface ControlParamSpec {
  key: string;
  description?: string;
  aliases?: string[];
}

export interface EntityStateEnvelope {
  instanceId: string;
  entityId: string;
  type: ControlEntityType;
  region?: string;
  hostInstanceId?: string;
  revision: number;
  updatedAt: number;
  state: Record<string, unknown>;
  controlParams: ControlParamSpec[];
  hosted: EntityStateEnvelope[];
}

export interface ControlRequest {
  reqId?: string;
  replyPath?: string;
  instanceId?: string;
  entityId?: string;
  targetWidget?: string;
  action: string;
  payload?: Record<string, unknown>;
  expectedRevision?: number;
}

export interface ControlResponse {
  ok: boolean;
  instanceId?: string;
  entityId?: string;
  action: string;
  changed?: boolean;
  revision?: number;
  result?: unknown;
  state?: Record<string, unknown>;
  widget?: ControlResponse;
  error?: string;
  expectedRevision?: number;
  actualRevision?: number;
  candidates?: Array<{ instanceId: string; entityId: string; region?: string }>;
}

export interface EntityControlRegistration {
  /** Entity ID (defaults automatically to the enclosing EmbedHost or root entity). */
  entityId?: string;
  /** Entity type (defaults automatically to the enclosing EmbedHost or root entity). */
  entityType?: ControlEntityType;
  /** Optional stable slot/region label when hosted inside a parent. */
  region?: string;
  /** Returns a JSON-serializable state snapshot for this instance. */
  getState: () => Record<string, unknown>;
  /** Declarative runtime control actions exposed by this instance. */
  controlParams?: ControlParamSpec[];
  /** Executes a runtime control action (sync or async) and returns any result. */
  control?: (
    action: string,
    payload: Record<string, unknown>,
  ) => unknown | Promise<unknown>;
}

interface InstanceNode {
  instanceId: string;
  entityId: string;
  type: ControlEntityType;
  region?: string;
  hostInstanceId?: string;
  children: string[];
  revision: number;
  updatedAt: number;
  lastStateJson: string;
  lastState: Record<string, unknown>;
  getState?: () => Record<string, unknown>;
  controlParams: ControlParamSpec[];
  control?: (
    action: string,
    payload: Record<string, unknown>,
  ) => unknown | Promise<unknown>;
}

export type ControlTreeEventType =
  | "mounted"
  | "controlReady"
  | "stateChanged"
  | "controlCleared"
  | "unmounted";

export interface ControlTreeEvent {
  type: ControlTreeEventType;
  instanceId: string;
  hostInstanceId?: string;
  entityId: string;
  region?: string;
  revision: number;
}

export type ControlTreeListener = (ev: ControlTreeEvent) => void;

export interface InstanceSnapshot {
  instanceId: string;
  entityId: string;
  type: ControlEntityType;
  region?: string;
  hostInstanceId?: string;
  children: string[];
  revision: number;
  hasControl: boolean;
  hasState: boolean;
  state: Record<string, unknown>;
  controlParams: ControlParamSpec[];
}

interface ControlRuntimeState {
  nextSeq: number;
  rootInstanceId: string | null;
  activeStack: string[];
  instances: Map<string, InstanceNode>;
  hostWired: boolean;
  publishScheduled: boolean;
  listeners: Set<ControlTreeListener>;
  rootBindingsAttacher: ((rootInstanceId: string) => void) | null;
  rootBindingsAttachedFor: string | null;
}

const g = globalThis as unknown as {
  __EWOK_ROOT_ENTITY?: { id?: string; type?: string; pid?: number; bindings?: unknown };
  __EWOK_CONTROL_RUNTIME?: ControlRuntimeState;
};

const crt: ControlRuntimeState =
  g.__EWOK_CONTROL_RUNTIME ??
  (g.__EWOK_CONTROL_RUNTIME = {
    nextSeq: 1,
    rootInstanceId: null,
    activeStack: [],
    instances: new Map(),
    hostWired: false,
    publishScheduled: false,
    listeners: new Set(),
    rootBindingsAttacher: null,
    rootBindingsAttachedFor: null,
  });

// Backward-compatible hydration if an older hot-reloaded runtime object exists.
if (!crt.listeners) crt.listeners = new Set();
if (crt.rootBindingsAttacher === undefined) crt.rootBindingsAttacher = null;
if (crt.rootBindingsAttachedFor === undefined) crt.rootBindingsAttachedFor = null;

function emitTreeEvent(type: ControlTreeEventType, node: InstanceNode): void {
  if (crt.listeners.size === 0) return;
  const ev: ControlTreeEvent = {
    type,
    instanceId: node.instanceId,
    hostInstanceId: node.hostInstanceId,
    entityId: node.entityId,
    region: node.region,
    revision: node.revision,
  };
  for (const fn of [...crt.listeners]) {
    try {
      fn(ev);
    } catch {}
  }
}

/** Subscribes to local control-tree lifecycle & state-change events (zero overhead when unused). */
export function subscribeControlTree(listener: ControlTreeListener): () => void {
  crt.listeners.add(listener);
  return () => {
    crt.listeners.delete(listener);
  };
}

/**
 * Internal hook registered by `bindings.ts` so root `binding.json` declarations
 * attach automatically without creating a circular import between `control.ts` and `bindings.ts`.
 */
export function registerRootBindingsAttacher(fn: (rootInstanceId: string) => void): void {
  crt.rootBindingsAttacher = fn;
  if (crt.rootInstanceId && crt.rootBindingsAttachedFor !== crt.rootInstanceId) {
    crt.rootBindingsAttachedFor = crt.rootInstanceId;
    try {
      fn(crt.rootInstanceId);
    } catch {}
  }
}

function maybeAttachRootBindings(rootInstanceId: string): void {
  if (!crt.rootBindingsAttacher) return;
  if (crt.rootBindingsAttachedFor === rootInstanceId) return;
  crt.rootBindingsAttachedFor = rootInstanceId;
  try {
    crt.rootBindingsAttacher(rootInstanceId);
  } catch {}
}

/** Fast O(1) read of a single instance node without rebuilding the whole envelope tree. */
export function getInstanceSnapshot(instanceId: string): InstanceSnapshot | null {
  const node = crt.instances.get(instanceId);
  if (!node) return null;
  return {
    instanceId: node.instanceId,
    entityId: node.entityId,
    type: node.type,
    region: node.region,
    hostInstanceId: node.hostInstanceId,
    children: [...node.children],
    revision: node.revision,
    hasControl: typeof node.control === "function",
    hasState: typeof node.getState === "function",
    state: node.lastState,
    controlParams: node.controlParams,
  };
}

/** Returns direct child instance snapshots for strict scoped resolution (parent -> direct children only). */
export function getDirectChildInstances(ownerInstanceId: string): InstanceSnapshot[] {
  const owner = crt.instances.get(ownerInstanceId);
  if (!owner || owner.children.length === 0) return [];
  const out: InstanceSnapshot[] = [];
  for (const cid of owner.children) {
    const snap = getInstanceSnapshot(cid);
    if (snap) out.push(snap);
  }
  return out;
}

function safeCloneState(raw: unknown): Record<string, unknown> {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return {};
  try {
    return JSON.parse(JSON.stringify(raw)) as Record<string, unknown>;
  } catch {
    return { ...(raw as Record<string, unknown>) };
  }
}

function stableJson(obj: Record<string, unknown>): string {
  try {
    return JSON.stringify(obj);
  } catch {
    return "{}";
  }
}

function pidPrefix(): string {
  const pid = g.__EWOK_ROOT_ENTITY?.pid;
  return typeof pid === "number" && pid > 0 ? `p${pid}:` : "";
}

function ensureRootInstance(fallbackId?: string, fallbackType?: ControlEntityType): InstanceNode {
  if (crt.rootInstanceId) {
    const existing = crt.instances.get(crt.rootInstanceId);
    if (existing) {
      if (!existing.entityId && fallbackId) existing.entityId = fallbackId;
      return existing;
    }
  }
  const rootMeta = g.__EWOK_ROOT_ENTITY;
  const entityId =
    (rootMeta?.id && rootMeta.id.trim()) || fallbackId || "os.app.Unknown";
  const type: ControlEntityType =
    rootMeta?.type === "widget"
      ? "widget"
      : rootMeta?.type === "app"
        ? "app"
        : fallbackType ?? "app";
  const instanceId = `${pidPrefix()}${entityId}#0`;
  const node: InstanceNode = {
    instanceId,
    entityId,
    type,
    children: [],
    revision: 0,
    updatedAt: Date.now(),
    lastStateJson: "{}",
    lastState: {},
    controlParams: [],
  };
  crt.rootInstanceId = instanceId;
  crt.instances.set(instanceId, node);
  maybeAttachRootBindings(instanceId);
  return node;
}

/** Returns the active enclosing instance ID (innermost EmbedHost or process root). */
export function currentControlInstanceId(): string {
  if (crt.activeStack.length > 0) {
    return crt.activeStack[crt.activeStack.length - 1];
  }
  return ensureRootInstance().instanceId;
}

/** Registers a newly mounted embedded `<Widget>` / `<Application>` slot in the instance tree. */
export function registerEmbeddedInstance(opts: {
  entityId: string;
  entityType: ControlEntityType;
  region?: string;
  hostInstanceId?: string;
}): string {
  ensureHostBridge();
  const parentId = opts.hostInstanceId || currentControlInstanceId();
  const parent = crt.instances.get(parentId) ?? ensureRootInstance();
  const seq = crt.nextSeq++;
  const instanceId = `${pidPrefix()}${opts.entityId}#${seq}`;
  const node: InstanceNode = {
    instanceId,
    entityId: opts.entityId,
    type: opts.entityType,
    region: opts.region?.trim() || undefined,
    hostInstanceId: parent.instanceId,
    children: [],
    revision: 0,
    updatedAt: Date.now(),
    lastStateJson: "{}",
    lastState: {},
    controlParams: [],
  };
  crt.instances.set(instanceId, node);
  if (!parent.children.includes(instanceId)) {
    parent.children.push(instanceId);
  }
  emitTreeEvent("mounted", node);
  schedulePublish();
  return instanceId;
}

/** Removes an unmounted embedded `<Widget>` / `<Application>` slot (and any descendants). */
export function unregisterEmbeddedInstance(instanceId: string): void {
  const node = crt.instances.get(instanceId);
  if (!node) return;
  for (const cid of [...node.children]) {
    unregisterEmbeddedInstance(cid);
  }
  if (node.hostInstanceId) {
    const parent = crt.instances.get(node.hostInstanceId);
    if (parent) {
      parent.children = parent.children.filter((id) => id !== instanceId);
    }
  }
  crt.instances.delete(instanceId);
  emitTreeEvent("unmounted", node);
  schedulePublish();
}

/** Runs `fn` with `instanceId` as the active control instance for nested `useEntityControl` calls. */
export function runWithControlInstance<T>(instanceId: string, fn: () => T): T {
  crt.activeStack.push(instanceId);
  try {
    return fn();
  } finally {
    crt.activeStack.pop();
  }
}

function refreshNodeState(node: InstanceNode, emitChange = true): boolean {
  if (!node.getState) return false;
  let next: Record<string, unknown>;
  try {
    const raw = untracked(() => node.getState!());
    next = safeCloneState(raw);
  } catch {
    return false;
  }
  const nextJson = stableJson(next);
  const prevRev = node.revision;
  if (nextJson !== node.lastStateJson || prevRev === 0) {
    node.lastState = next;
    node.lastStateJson = nextJson;
    node.revision = prevRev + 1;
    node.updatedAt = Date.now();
    if (emitChange && prevRev > 0) {
      emitTreeEvent("stateChanged", node);
    }
    return true;
  }
  return false;
}

function buildEnvelope(node: InstanceNode, refresh: boolean): EntityStateEnvelope {
  if (refresh) {
    refreshNodeState(node);
  }
  const hosted: EntityStateEnvelope[] = [];
  for (const cid of node.children) {
    const child = crt.instances.get(cid);
    if (child) {
      hosted.push(buildEnvelope(child, refresh));
    }
  }
  const env: EntityStateEnvelope = {
    instanceId: node.instanceId,
    entityId: node.entityId,
    type: node.type,
    revision: node.revision,
    updatedAt: node.updatedAt,
    state: safeCloneState(node.lastState),
    controlParams: node.controlParams.map((c) => ({ ...c })),
    hosted,
  };
  if (node.region) env.region = node.region;
  if (node.hostInstanceId) env.hostInstanceId = node.hostInstanceId;
  return env;
}

/** Returns the live WebOS-aligned state envelope (including recursive `hosted[]`) for an instance or root. */
export function getEntityStateEnvelope(instanceId?: string): EntityStateEnvelope | null {
  const target = instanceId
    ? crt.instances.get(instanceId)
    : crt.rootInstanceId
      ? crt.instances.get(crt.rootInstanceId)
      : null;
  if (!target) return null;
  return buildEnvelope(target, true);
}

/** Returns a flat list of all live instances in this process (root + embedded). */
export function listLocalControlInstances(): EntityStateEnvelope[] {
  const root = crt.rootInstanceId ? crt.instances.get(crt.rootInstanceId) : null;
  if (!root) return [];
  const out: EntityStateEnvelope[] = [];
  const walk = (env: EntityStateEnvelope) => {
    out.push(env);
    for (const c of env.hosted) walk(c);
  };
  walk(buildEnvelope(root, true));
  return out;
}

function publishToHostNow(): void {
  if (!host.available()) return;
  const root = getEntityStateEnvelope();
  if (!root) return;
  try {
    const p = host.call("ewok.entity.publishState", { root });
    if (p && typeof p.catch === "function") {
      void p.catch(() => {});
    }
  } catch {}
}

function schedulePublish(): void {
  if (!host.available() || crt.publishScheduled) return;
  crt.publishScheduled = true;
  Promise.resolve().then(() => {
    crt.publishScheduled = false;
    publishToHostNow();
  });
}

function resolveActionName(node: InstanceNode, rawAction: string): string | null {
  const needle = rawAction.trim();
  if (!needle) return null;
  for (const spec of node.controlParams) {
    if (spec.key === needle) return spec.key;
    if (Array.isArray(spec.aliases) && spec.aliases.includes(needle)) {
      return spec.key;
    }
  }
  return null;
}

function collectDescendants(node: InstanceNode): InstanceNode[] {
  const out: InstanceNode[] = [];
  const walk = (cur: InstanceNode) => {
    for (const cid of cur.children) {
      const child = crt.instances.get(cid);
      if (child) {
        out.push(child);
        walk(child);
      }
    }
  };
  walk(node);
  return out;
}

function stripPidPrefix(id: string): string {
  const m = id.match(/^p\d+:(.*)$/);
  return m ? m[1] : id;
}

function findLocalInstance(rawId: string): InstanceNode | null {
  const direct = crt.instances.get(rawId);
  if (direct) return direct;
  const stripped = stripPidPrefix(rawId);
  return crt.instances.get(stripped) ?? null;
}

function matchTargetChild(parent: InstanceNode, targetWidget: string): InstanceNode[] {
  const q = targetWidget.trim();
  if (!q) return [];
  const qStripped = stripPidPrefix(q);
  const all = collectDescendants(parent);
  // 1. Exact instanceId match (with or without cross-process p<pid>: prefix)
  const byInst = all.filter((n) => n.instanceId === q || n.instanceId === qStripped);
  if (byInst.length > 0) return byInst;
  // 2. Exact region match
  const byRegion = all.filter((n) => n.region && n.region === q);
  if (byRegion.length > 0) return byRegion;
  // 3. Exact entityId match (e.g. "os.widget.Weather")
  const byEntity = all.filter((n) => n.entityId === q);
  if (byEntity.length > 0) return byEntity;
  // 4. Case-insensitive suffix match (e.g. "Weather" -> "os.widget.Weather")
  const ql = q.toLowerCase();
  return all.filter((n) => {
    const suf = (n.entityId.split(".").pop() ?? "").toLowerCase();
    return suf === ql || n.entityId.toLowerCase() === ql;
  });
}

async function executeOnNode(
  node: InstanceNode,
  rawAction: string,
  payload: Record<string, unknown>,
  expectedRevision?: number,
): Promise<ControlResponse> {
  refreshNodeState(node);
  if (
    typeof expectedRevision === "number" &&
    Number.isFinite(expectedRevision) &&
    node.revision !== expectedRevision
  ) {
    return {
      ok: false,
      instanceId: node.instanceId,
      entityId: node.entityId,
      action: rawAction,
      error: "stale_state",
      expectedRevision,
      actualRevision: node.revision,
      revision: node.revision,
      state: safeCloneState(node.lastState),
    };
  }
  if (!node.control) {
    return {
      ok: false,
      instanceId: node.instanceId,
      entityId: node.entityId,
      action: rawAction,
      error: `entity '${node.entityId}' has no control handler`,
      revision: node.revision,
      state: safeCloneState(node.lastState),
    };
  }
  const canonical = resolveActionName(node, rawAction) ?? rawAction.trim();
  const prevRev = node.revision;
  try {
    const res = await node.control(canonical, payload);
    const changed = refreshNodeState(node) || node.revision !== prevRev;
    publishToHostNow();
    if (res && typeof res === "object" && (res as { ok?: unknown }).ok === false) {
      return {
        ok: false,
        instanceId: node.instanceId,
        entityId: node.entityId,
        action: canonical,
        changed,
        revision: node.revision,
        error: String((res as { error?: unknown }).error ?? "control failed"),
        result: res,
        state: safeCloneState(node.lastState),
      };
    }
    return {
      ok: true,
      instanceId: node.instanceId,
      entityId: node.entityId,
      action: canonical,
      changed,
      revision: node.revision,
      result: res,
      state: safeCloneState(node.lastState),
    };
  } catch (err) {
    refreshNodeState(node);
    publishToHostNow();
    return {
      ok: false,
      instanceId: node.instanceId,
      entityId: node.entityId,
      action: canonical,
      revision: node.revision,
      error: err instanceof Error ? err.message : String(err),
      state: safeCloneState(node.lastState),
    };
  }
}

/**
 * Fast direct single-node control invocation used by the headless bindings engine
 * without re-walking the instance tree.
 */
export async function invokeNodeControl(
  instanceId: string,
  action: string,
  payload: Record<string, unknown>,
): Promise<ControlResponse> {
  const node = crt.instances.get(instanceId);
  if (!node) {
    return {
      ok: false,
      instanceId,
      action,
      error: `instance '${instanceId}' not found`,
    };
  }
  return executeOnNode(node, action, payload);
}

/**
 * Dispatches a WebOS-aligned runtime control command inside this process:
 * - Direct leaf control via `instanceId`
 * - Host-to-child routing via explicit `targetWidget` (instanceId, region, or entityId)
 * - Automatic forwarding when host does not declare `action` and a unique hosted child does
 * - Optimistic concurrency check via `expectedRevision`
 */
export async function dispatchEntityControl(req: ControlRequest): Promise<ControlResponse> {
  const action = String(req.action ?? "").trim();
  if (!action) {
    return { ok: false, action: "", error: "missing action" };
  }
  const payload =
    req.payload && typeof req.payload === "object" && !Array.isArray(req.payload)
      ? req.payload
      : {};
  const expectedRev =
    typeof req.expectedRevision === "number"
      ? req.expectedRevision
      : typeof payload.expectedRevision === "number"
        ? (payload.expectedRevision as number)
        : undefined;

  let target: InstanceNode | null = null;
  if (req.instanceId) {
    target = findLocalInstance(req.instanceId);
    if (!target) {
      return {
        ok: false,
        instanceId: req.instanceId,
        action,
        error: `instance '${req.instanceId}' not found`,
      };
    }
  } else if (req.entityId) {
    const matches = Array.from(crt.instances.values()).filter(
      (n) => n.entityId === req.entityId,
    );
    if (matches.length === 0) {
      return {
        ok: false,
        entityId: req.entityId,
        action,
        error: `entity '${req.entityId}' is not mounted in this process`,
      };
    }
    if (matches.length > 1) {
      return {
        ok: false,
        entityId: req.entityId,
        action,
        error: "ambiguous_target",
        candidates: matches.map((m) => ({
          instanceId: m.instanceId,
          entityId: m.entityId,
          region: m.region,
        })),
      };
    }
    target = matches[0];
  } else if (crt.rootInstanceId) {
    target = crt.instances.get(crt.rootInstanceId) ?? null;
  }

  if (!target) {
    return { ok: false, action, error: "no controllable entity registered" };
  }

  // 1. Explicit `--target-widget` routing from host -> hosted child
  if (req.targetWidget && req.targetWidget.trim()) {
    const kids = matchTargetChild(target, req.targetWidget);
    if (kids.length === 0) {
      return {
        ok: false,
        instanceId: target.instanceId,
        entityId: target.entityId,
        action,
        error: `hosted target '${req.targetWidget}' not found under '${target.instanceId}'`,
      };
    }
    if (kids.length > 1) {
      return {
        ok: false,
        instanceId: target.instanceId,
        entityId: target.entityId,
        action,
        error: "ambiguous_target",
        candidates: kids.map((k) => ({
          instanceId: k.instanceId,
          entityId: k.entityId,
          region: k.region,
        })),
      };
    }
    const childRes = await executeOnNode(kids[0], action, payload, expectedRev);
    return {
      ok: childRes.ok,
      instanceId: target.instanceId,
      entityId: target.entityId,
      action: childRes.action,
      changed: childRes.changed,
      revision: childRes.revision,
      result: childRes.result,
      state: childRes.state,
      error: childRes.error,
      expectedRevision: childRes.expectedRevision,
      actualRevision: childRes.actualRevision,
      widget: childRes,
    };
  }

  // 2. Host itself declares this action (WebOS rule: host wins on same-name action)
  const hostHasDeclared = resolveActionName(target, action) !== null;
  if (hostHasDeclared) {
    return executeOnNode(target, action, payload, expectedRev);
  }

  // 3. Otherwise check hosted children declaring this action
  const matchingKids = collectDescendants(target).filter(
    (k) => k.control && resolveActionName(k, action) !== null,
  );
  if (matchingKids.length === 1) {
    const childRes = await executeOnNode(matchingKids[0], action, payload, expectedRev);
    return {
      ok: childRes.ok,
      instanceId: target.instanceId,
      entityId: target.entityId,
      action: childRes.action,
      changed: childRes.changed,
      revision: childRes.revision,
      result: childRes.result,
      state: childRes.state,
      error: childRes.error,
      expectedRevision: childRes.expectedRevision,
      actualRevision: childRes.actualRevision,
      widget: childRes,
    };
  }
  if (matchingKids.length > 1) {
    return {
      ok: false,
      instanceId: target.instanceId,
      entityId: target.entityId,
      action,
      error: "ambiguous_target",
      candidates: matchingKids.map((k) => ({
        instanceId: k.instanceId,
        entityId: k.entityId,
        region: k.region,
      })),
    };
  }

  // 4. Fallback to target's own control handler (for undeclared dynamic actions)
  if (target.control) {
    return executeOnNode(target, action, payload, expectedRev);
  }

  return {
    ok: false,
    instanceId: target.instanceId,
    entityId: target.entityId,
    action,
    error: `unknown control action '${action}'`,
  };
}

function ensureHostBridge(): void {
  if (crt.hostWired || !host.available()) return;
  crt.hostWired = true;
  host.on("ewok.entity.controlRequest", (raw) => {
    const req = (raw && typeof raw === "object" ? raw : {}) as ControlRequest;
    const replyPath = typeof req.replyPath === "string" ? req.replyPath : "";
    void dispatchEntityControl(req).then((response) => {
      if (!replyPath) return;
      try {
        const p = host.call("ewok.entity.controlReply", {
          replyPath,
          response,
        });
        if (p && typeof p.catch === "function") {
          void p.catch(() => {});
        }
      } catch {}
    });
  });
}

// Wire the process-level control listener outside any component reactive owner
// so unmounting an embedded child widget never tears down the host listener.
ensureHostBridge();

/**
 * Registers the calling App or Widget component into the runtime `state` + `control`
 * protocol. Automatically binds to the enclosing `<Widget>` / `<Application>` instance
 * when embedded, or to the process root entity when launched standalone.
 */
export function useEntityControl(opts: EntityControlRegistration): {
  instanceId: string;
  publishState: () => void;
} {
  ensureHostBridge();
  const activeId =
    crt.activeStack.length > 0
      ? crt.activeStack[crt.activeStack.length - 1]
      : ensureRootInstance(opts.entityId, opts.entityType).instanceId;
  const node = crt.instances.get(activeId) ?? ensureRootInstance(opts.entityId, opts.entityType);

  if (opts.region && !node.region) {
    node.region = opts.region;
  }
  node.getState = opts.getState;
  node.controlParams = Array.isArray(opts.controlParams)
    ? opts.controlParams.map((c) => ({ ...c }))
    : [];
  node.control = opts.control;

  refreshNodeState(node, false);
  emitTreeEvent("controlReady", node);
  schedulePublish();

  const publishState = () => {
    if (crt.instances.get(node.instanceId) !== node) return;
    refreshNodeState(node, true);
    schedulePublish();
  };

  cleanup(() => {
    if (crt.instances.get(node.instanceId) === node) {
      node.getState = undefined;
      node.control = undefined;
      node.controlParams = [];
      emitTreeEvent("controlCleared", node);
      schedulePublish();
    }
  });

  return {
    instanceId: node.instanceId,
    publishState,
  };
}
