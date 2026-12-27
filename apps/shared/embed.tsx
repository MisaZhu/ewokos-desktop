// Shared EwokOS Entity Embedding Primitives: `<Widget />`, `<Application />`, and `mountIfRoot()`.
//
// Nesting policy (strictly enforced at JS render-tree + stack + Rust host layers):
//   - App    -> <Widget />       : ALLOWED
//   - App    -> <Application />  : ALLOWED (same-level app-in-app, renders inline without <Window>)
//   - Widget -> <Widget />       : ALLOWED (same-level widget-in-widget)
//   - Widget -> <Application />  : FORBIDDEN
//   - Any cycle (A -> A, A -> B -> A) : FORBIDDEN
//
// Missing / uninstalled targets degrade gracefully into a neutral, user-friendly
// placeholder (with Retry) or a host-provided `errorFallback`, without crashing the host.

import { cleanup, mount, signal, Text, untracked, View } from "nsh";
import {
  attachEntityBindings,
  type BindingHandle,
  type EntityBindingRule,
  normalizeBindingRules,
} from "./bindings";
import {
  currentControlInstanceId,
  registerEmbeddedInstance,
  runWithControlInstance,
  unregisterEmbeddedInstance,
} from "./control";

export type EmbedEntityType = "app" | "widget";

export type EmbedParams = Record<string, unknown>;

export type RawEmbedParams = EmbedParams | string | undefined;

export type EmbedErrorCode =
  | "not_found"
  | "policy_denied"
  | "cycle"
  | "type_mismatch"
  | "load_error";

export interface EmbedError {
  code: EmbedErrorCode;
  entityId: string;
  expectedType: EmbedEntityType;
  message: string;
  /** Re-attempts loading the target entity (useful after installing a missing package). */
  retry: () => void;
}

export interface EmbedProps {
  /** Target entity ID declared in `package.json`, e.g. `"os.widget.Weather"` or `"os.app.Hello"`. */
  id: string;
  /** Optional stable region/slot label so Agents can target this embedded instance by region (e.g. `"weather"`). */
  region?: string;
  /** Input parameters passed to the embedded component as `{ params }` (object, query string, or JSON string). */
  params?: RawEmbedParams;
  /** Optional style applied to the embedding container `<View>`. */
  style?: Record<string, unknown>;
  /** Optional custom placeholder while the target entity chunk loads. */
  fallback?: unknown;
  /**
   * Optional custom error / missing-entity fallback.
   * Return `null` to silently hide an optional widget when unavailable.
   */
  errorFallback?: unknown | ((err: EmbedError) => unknown);
  /** Optional callback invoked if the entity is missing, blocked by policy, cyclic, or fails to load. */
  onError?: (err: EmbedError) => void;
}

export interface EmbeddedComponentProps<P extends EmbedParams = EmbedParams> {
  params?: P;
}

interface RootEntityMeta {
  id: string;
  type: EmbedEntityType;
}

interface EmbedFrame {
  id: string;
  type: EmbedEntityType;
  chunkPrefix: string;
  instanceId?: string;
}

interface LoadedEntityRecord {
  id: string;
  type: EmbedEntityType;
  pkg: string;
  chunkPrefix: string;
  bindings: EntityBindingRule[];
  component: (props: { params: EmbedParams }) => unknown;
}

interface EmbedRuntimeState {
  embedStack: EmbedFrame[];
  mountedChunks: Map<
    string,
    { id: string; type: EmbedEntityType; instanceId?: string; count: number }
  >;
  moduleCache: Map<string, Promise<LoadedEntityRecord>>;
}

declare function __nsh_import(id: string, needs?: string[]): Promise<Record<string, unknown>>;

const g = globalThis as unknown as {
  __EWOK_ROOT_ENTITY?: RootEntityMeta;
  __EWOK_EMBED_LOADING?: number;
  __EWOK_EMBED_RUNTIME?: EmbedRuntimeState;
};

const rt: EmbedRuntimeState =
  g.__EWOK_EMBED_RUNTIME ??
  (g.__EWOK_EMBED_RUNTIME = {
    embedStack: [],
    mountedChunks: new Map(),
    moduleCache: new Map(),
  });

const embedStack = rt.embedStack;
const mountedChunks = rt.mountedChunks;
const moduleCache = rt.moduleCache;

/** Returns the root entity metadata injected by `tsx_loader` / `nsh-precompile`. */
export function getRootEntity(): RootEntityMeta {
  const root = g.__EWOK_ROOT_ENTITY;
  if (root && typeof root.id === "string" && (root.type === "app" || root.type === "widget")) {
    return root;
  }
  return { id: "", type: "app" };
}

/**
 * Returns `true` only when `entityId` is the root standalone process entry
 * (and NOT being dynamically embedded inside another App or Widget).
 */
export function isRootEntity(entityId: string): boolean {
  if ((g.__EWOK_EMBED_LOADING ?? 0) > 0) return false;
  const root = g.__EWOK_ROOT_ENTITY;
  if (root && root.id) {
    return root.id === entityId;
  }
  return true;
}

/**
 * Mounts a standalone `<Window>` root only when this entity is launched as the
 * process root. When the same module is embedded via `<Widget>` or `<Application>`,
 * `mountIfRoot` is a no-op so no nested `<Window>` is created.
 */
export function mountIfRoot(entityId: string, factory: () => unknown): void {
  if (isRootEntity(entityId)) {
    mount(factory);
  }
}

function coerceScalar(raw: string): unknown {
  if (raw === "true") return true;
  if (raw === "false") return false;
  if (raw === "null") return null;
  if (raw !== "" && !Number.isNaN(Number(raw)) && Number.isFinite(Number(raw))) {
    return Number(raw);
  }
  return raw;
}

/**
 * Normalizes `params` passed to `<Widget>` or `<Application>`:
 * - Object `{ scene: "rain", city: "上海" }` -> shallow copy
 * - JSON string `'{"scene":"rain"}'` -> parsed object
 * - Query string `"scene=rain&city=上海&size=180"` -> parsed key-value map
 * - Plain string `"rain"` -> `{ value: "rain" }`
 */
export function normalizeEmbedParams(raw: RawEmbedParams): EmbedParams {
  if (raw == null) return {};
  if (typeof raw === "object" && !Array.isArray(raw)) {
    return { ...raw };
  }
  if (typeof raw === "string") {
    const trimmed = raw.trim();
    if (!trimmed) return {};
    if (trimmed.startsWith("{") && trimmed.endsWith("}")) {
      try {
        const parsed = JSON.parse(trimmed);
        if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
          return parsed as EmbedParams;
        }
      } catch {
        // Fall through to query/scalar parsing.
      }
    }
    if (trimmed.includes("=")) {
      const out: EmbedParams = {};
      const cleaned = trimmed.startsWith("?") ? trimmed.slice(1) : trimmed;
      for (const pair of cleaned.split("&")) {
        if (!pair) continue;
        const eq = pair.indexOf("=");
        if (eq <= 0) continue;
        const k = decodeURIComponent(pair.slice(0, eq).trim());
        const v = decodeURIComponent(pair.slice(eq + 1).trim());
        if (k) out[k] = coerceScalar(v);
      }
      return out;
    }
    return { value: coerceScalar(trimmed) };
  }
  return {};
}

function classifyError(rawMsg: string): { code: EmbedErrorCode; clean: string } {
  const tagMatch = rawMsg.match(/\[(not_found|policy_denied|cycle|type_mismatch|load_error)\]\s*(.*)$/);
  if (tagMatch) {
    return {
      code: tagMatch[1] as EmbedErrorCode,
      clean: tagMatch[2].trim() || rawMsg,
    };
  }
  const lower = rawMsg.toLowerCase();
  if (lower.includes("not found") || lower.includes("not installed")) {
    return { code: "not_found", clean: rawMsg };
  }
  if (lower.includes("cannot embed app") || lower.includes("policy")) {
    return { code: "policy_denied", clean: rawMsg };
  }
  if (lower.includes("circular")) {
    return { code: "cycle", clean: rawMsg };
  }
  if (lower.includes("type_mismatch") || lower.includes("expected '") || lower.includes("cannot be embedded as ui")) {
    return { code: "type_mismatch", clean: rawMsg };
  }
  return { code: "load_error", clean: rawMsg };
}

function captureEmbedContext(): {
  ancestors: string[];
  insideWidget: boolean;
  hostInstanceId: string;
} {
  const root = getRootEntity();
  const ancestors: string[] = [];
  let insideWidget = root.type === "widget";
  let hostInstanceId = currentControlInstanceId();

  if (root.id) {
    ancestors.push(root.id);
  }
  for (const frame of embedStack) {
    if (!ancestors.includes(frame.id)) {
      ancestors.push(frame.id);
    }
    if (frame.type === "widget") {
      insideWidget = true;
    }
    if (frame.instanceId) {
      hostInstanceId = frame.instanceId;
    }
  }

  // Fallback for delayed reactive renders (e.g. a signal toggled inside an
  // already-mounted embedded Widget after its synchronous render returned):
  // inspect JS stack frames against currently mounted entity chunk prefixes.
  if (mountedChunks.size > 0) {
    const stackText = String(new Error().stack ?? "");
    for (const [prefix, info] of mountedChunks.entries()) {
      if (info.count > 0 && stackText.includes(prefix)) {
        if (!ancestors.includes(info.id)) {
          ancestors.push(info.id);
        }
        if (info.type === "widget") {
          insideWidget = true;
        }
        if (embedStack.length === 0 && info.instanceId) {
          hostInstanceId = info.instanceId;
        }
      }
    }
  }

  return { ancestors, insideWidget, hostInstanceId };
}

function runWithEmbedContext<T>(frame: EmbedFrame, fn: () => T): T {
  embedStack.push(frame);
  try {
    return fn();
  } finally {
    embedStack.pop();
  }
}

function retainMountedChunk(
  prefix: string,
  id: string,
  type: EmbedEntityType,
  instanceId?: string,
): () => void {
  if (!prefix) return () => {};
  const prev = mountedChunks.get(prefix);
  if (prev) {
    prev.count += 1;
    if (instanceId) prev.instanceId = instanceId;
  } else {
    mountedChunks.set(prefix, { id, type, instanceId, count: 1 });
  }
  let released = false;
  return () => {
    if (released) return;
    released = true;
    const cur = mountedChunks.get(prefix);
    if (!cur) return;
    cur.count -= 1;
    if (cur.count <= 0) {
      mountedChunks.delete(prefix);
    }
  };
}

function resolveComponentFromModule(
  entityId: string,
  targetMod: Record<string, unknown>,
): ((props: { params: EmbedParams }) => unknown) | null {
  if (typeof targetMod.default === "function") {
    return targetMod.default as (props: { params: EmbedParams }) => unknown;
  }
  const suffix = entityId.split(".").pop() ?? "";
  const candidates = [
    suffix,
    `${suffix}Widget`,
    `${suffix}App`,
    `${suffix}Card`,
    "App",
  ];
  for (const name of candidates) {
    const fn = targetMod[name];
    if (typeof fn === "function") {
      return fn as (props: { params: EmbedParams }) => unknown;
    }
  }
  for (const [k, v] of Object.entries(targetMod)) {
    if (typeof v === "function" && /^[A-Z]/.test(k)) {
      return v as (props: { params: EmbedParams }) => unknown;
    }
  }
  return null;
}

function loadEntityRecord(entityId: string): Promise<LoadedEntityRecord> {
  const cached = moduleCache.get(entityId);
  if (cached) return cached;

  const promise = (async () => {
    if (typeof __nsh_import !== "function") {
      throw new Error("[load_error] __nsh_import is unavailable in this runtime");
    }
    g.__EWOK_EMBED_LOADING = (g.__EWOK_EMBED_LOADING ?? 0) + 1;
    let ns: Record<string, unknown>;
    try {
      ns = await __nsh_import(`ext/${entityId}.js`, []);
    } finally {
      g.__EWOK_EMBED_LOADING = Math.max(0, (g.__EWOK_EMBED_LOADING ?? 1) - 1);
    }

    const meta = (ns.__ewokEntity ?? {}) as {
      id?: string;
      type?: EmbedEntityType;
      pkg?: string;
      chunkPrefix?: string;
      bindings?: unknown;
    };
    const targetMod = (
      ns.default && typeof ns.default === "object" ? ns.default : ns
    ) as Record<string, unknown>;
    const comp = resolveComponentFromModule(entityId, targetMod);
    if (!comp) {
      throw new Error(`[load_error] Entity '${entityId}' does not export a renderable component`);
    }
    return {
      id: meta.id || entityId,
      type: meta.type === "app" ? "app" : "widget",
      pkg: meta.pkg || "",
      chunkPrefix: meta.chunkPrefix || "",
      bindings: normalizeBindingRules(meta.bindings),
      component: comp,
    };
  })();

  moduleCache.set(entityId, promise);
  promise.catch(() => {
    if (moduleCache.get(entityId) === promise) {
      moduleCache.delete(entityId);
    }
  });
  return promise;
}

/**
 * Calm, neutral placeholder for end users when an optional/uninstalled
 * Widget or Application is not present on the device.
 */
function MissingEntityCard(props: { err: EmbedError }) {
  const hover = signal(false);
  const label = props.err.expectedType === "app" ? "应用暂不可用" : "Widget 暂不可用";
  return (
    <View
      style={{
        paddingHorizontal: 14,
        paddingVertical: 12,
        borderRadius: 12,
        borderWidth: 1,
        borderColor: "#ffffff22",
        backgroundColor: "#ffffff0a",
        flexDirection: "column",
        gap: 6,
      }}
    >
      <View
        style={{
          flexDirection: "row",
          alignItems: "center",
          justifyContent: "space-between",
          gap: 8,
        }}
      >
        <Text style={{ fontSize: 12, fontWeight: "600", color: "#e5e7eb" }}>
          {label}
        </Text>
        <View
          onPress={() => props.err.retry()}
          onMouseEnter={() => hover.set(true)}
          onMouseLeave={() => hover.set(false)}
          style={{
            paddingHorizontal: 9,
            paddingVertical: 3,
            borderRadius: 999,
            backgroundColor: hover() ? "#ffffff26" : "#ffffff14",
          }}
        >
          <Text style={{ fontSize: 10, fontWeight: "600", color: "#e5e7eb" }}>
            重试
          </Text>
        </View>
      </View>
      <Text style={{ fontSize: 11, color: "#9ca3af" }}>
        未安装 {props.err.entityId}
      </Text>
    </View>
  );
}

/**
 * Clear developer diagnostic card for nesting policy violations, cycles,
 * type mismatches, or unexpected runtime load errors.
 */
function DiagnosticErrorCard(props: { err: EmbedError }) {
  const hover = signal(false);
  const isLoadErr = props.err.code === "load_error";
  const title = isLoadErr ? "Embed Load Failed" : "Embed Blocked";
  return (
    <View
      style={{
        paddingHorizontal: 12,
        paddingVertical: 10,
        borderRadius: 10,
        borderWidth: 1,
        borderColor: isLoadErr ? "#f59e0b66" : "#ef444466",
        backgroundColor: isLoadErr ? "#78350f33" : "#7f1d1d33",
        flexDirection: "column",
        gap: 4,
      }}
    >
      <View
        style={{
          flexDirection: "row",
          alignItems: "center",
          justifyContent: "space-between",
          gap: 8,
        }}
      >
        <Text
          style={{
            fontSize: 11,
            fontWeight: "700",
            color: isLoadErr ? "#fcd34d" : "#fca5a5",
          }}
        >
          {title}
        </Text>
        {isLoadErr ? (
          <View
            onPress={() => props.err.retry()}
            onMouseEnter={() => hover.set(true)}
            onMouseLeave={() => hover.set(false)}
            style={{
              paddingHorizontal: 8,
              paddingVertical: 2,
              borderRadius: 999,
              backgroundColor: hover() ? "#f59e0b44" : "#f59e0b26",
            }}
          >
            <Text style={{ fontSize: 10, fontWeight: "600", color: "#fde68a" }}>
              重试
            </Text>
          </View>
        ) : null}
      </View>
      <Text style={{ fontSize: 11, color: isLoadErr ? "#fde68a" : "#fecaca" }}>
        {props.err.message}
      </Text>
    </View>
  );
}

function EmbedHost(props: EmbedProps & { expectedType: EmbedEntityType }) {
  const entityId = String(props.id ?? "").trim();
  const expectedType = props.expectedType;
  const ctx = captureEmbedContext();

  const loaded = signal<LoadedEntityRecord | null>(null);
  const errorState = signal<EmbedError | null>(null);

  let disposed = false;
  let releaseChunk: (() => void) | null = null;
  let bindingHandle: BindingHandle | null = null;
  let mountedInstanceId: string | null = null;
  let attemptSeq = 0;

  const releaseMounted = () => {
    bindingHandle?.dispose();
    bindingHandle = null;
    releaseChunk?.();
    releaseChunk = null;
    if (mountedInstanceId) {
      unregisterEmbeddedInstance(mountedInstanceId);
      mountedInstanceId = null;
    }
  };

  cleanup(() => {
    disposed = true;
    releaseMounted();
  });

  const retry = () => {
    if (disposed) return;
    if (entityId) {
      moduleCache.delete(entityId);
    }
    releaseMounted();
    loaded.set(null);
    errorState.set(null);
    startLoad();
  };

  const reportFailure = (code: EmbedErrorCode, message: string) => {
    const err: EmbedError = {
      code,
      entityId,
      expectedType,
      message,
      retry,
    };
    errorState.set(err);
    props.onError?.(err);
  };

  const startLoad = () => {
    const seq = ++attemptSeq;
    if (!entityId) {
      reportFailure("load_error", "Missing entity id");
      return;
    }
    if (expectedType === "app" && ctx.insideWidget) {
      reportFailure(
        "policy_denied",
        `Widget cannot embed Application '${entityId}' (only app->widget, widget->widget, app->app allowed)`,
      );
      return;
    }
    if (ctx.ancestors.includes(entityId)) {
      const chain = [...ctx.ancestors, entityId].join(" -> ");
      reportFailure("cycle", `Circular embed forbidden: ${chain}`);
      return;
    }

    void loadEntityRecord(entityId)
      .then((rec) => {
        if (disposed || seq !== attemptSeq) return;
        if (rec.type !== expectedType) {
          reportFailure(
            "type_mismatch",
            `Entity '${entityId}' is type '${rec.type}', expected '${expectedType}'`,
          );
          return;
        }
        const childInstId = registerEmbeddedInstance({
          entityId: rec.id,
          entityType: rec.type,
          region: props.region,
          hostInstanceId: ctx.hostInstanceId,
        });
        mountedInstanceId = childInstId;
        if (rec.bindings.length > 0) {
          bindingHandle = attachEntityBindings(childInstId, rec.bindings);
        }
        releaseChunk = retainMountedChunk(rec.chunkPrefix, rec.id, rec.type, childInstId);
        loaded.set(rec);
      })
      .catch((rawErr: unknown) => {
        if (disposed || seq !== attemptSeq) return;
        const rawMsg = rawErr instanceof Error ? rawErr.message : String(rawErr);
        const { code, clean } = classifyError(rawMsg);
        reportFailure(code, clean);
      });
  };

  startLoad();

  return (
    <View
      style={{
        flexDirection: "column",
        ...(props.style ?? {}),
      }}
    >
      {() => {
        const err = errorState();
        if (err) {
          if (props.errorFallback !== undefined) {
            return typeof props.errorFallback === "function"
              ? (props.errorFallback as (e: EmbedError) => unknown)(err)
              : props.errorFallback;
          }
          if (err.code === "not_found") {
            return <MissingEntityCard err={err} />;
          }
          return <DiagnosticErrorCard err={err} />;
        }
        const rec = loaded();
        if (!rec) {
          if (props.fallback !== undefined) {
            return props.fallback;
          }
          return (
            <View
              style={{
                paddingHorizontal: 10,
                paddingVertical: 8,
                borderRadius: 10,
                backgroundColor: "#ffffff0d",
              }}
            >
              <Text style={{ fontSize: 11, color: "#9ca3af" }}>
                Loading {entityId}…
              </Text>
            </View>
          );
        }
        const params = normalizeEmbedParams(props.params);
        const childInstId = mountedInstanceId ?? undefined;
        const frame: EmbedFrame = {
          id: rec.id,
          type: rec.type,
          chunkPrefix: rec.chunkPrefix,
          instanceId: childInstId,
        };
        const parentFrames: EmbedFrame[] = ctx.ancestors.map((aid) => ({
          id: aid,
          type: ctx.insideWidget ? "widget" : "app",
          chunkPrefix: "",
        }));
        const savedLen = embedStack.length;
        for (const pf of parentFrames) embedStack.push(pf);
        try {
          return untracked(() =>
            runWithEmbedContext(frame, () =>
              childInstId
                ? runWithControlInstance(childInstId, () => rec.component({ params }))
                : rec.component({ params }),
            ),
          );
        } finally {
          embedStack.length = savedLen;
        }
      }}
    </View>
  );
}

/**
 * Embeds a registered EwokOS `widget` entity inline (allowed inside any `app` or `widget`).
 *
 * Example:
 * ```tsx
 * <Widget id="os.widget.Weather" params={{ scene: "rain", city: "上海" }} />
 * <Widget
 *   id="os.widget.Weather"
 *   params="scene=snow&city=东京"
 *   errorFallback={(err) => (err.code === "not_found" ? null : <Text>{err.message}</Text>)}
 * />
 * ```
 */
export function Widget(props: EmbedProps) {
  return <EmbedHost {...props} expectedType="widget" />;
}

/**
 * Embeds a registered EwokOS `app` entity inline without creating a nested `<Window>`.
 * Allowed ONLY inside another `app` (strictly forbidden inside any `widget`).
 *
 * Example:
 * ```tsx
 * <Application id="os.app.Hello" params={{ tab: "controls" }} />
 * ```
 */
export function Application(props: EmbedProps) {
  return <EmbedHost {...props} expectedType="app" />;
}
