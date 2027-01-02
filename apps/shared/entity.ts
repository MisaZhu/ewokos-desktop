// Zero-overhead EwokOS Entity & Service contract helpers (Package Spec v1).
//
// Provides lightweight, strongly-typed metadata, singleton service definition,
// and graceful cross-package service loading (`tryLoadService` / `requireService`).

import { host } from "nsh";

export type EntityKind = "app" | "widget" | "service" | "skill";

export interface EntityRecord {
  id: string;
  type: EntityKind;
  package: string;
  version: string;
  packageDir: string;
  entry: string;
  name: string;
  description: string;
  shortId?: string;
  role?: "app" | "shell" | "widget";
  appType?: "nsh" | "rust" | "c";
  native?: boolean;
  icon?: string;
  accent?: string;
  category?: string;
  standalone?: boolean;
  runtime?: "hosted" | "isolated";
  singleton?: boolean;
  dependsOn?: string[];
  optionalDependsOn?: string[];
}

export interface ServiceContract<TActions extends Record<string, (...args: any[]) => any>> {
  readonly id: string;
  readonly actions: TActions;
}

export type ServiceErrorCode = "not_found" | "type_mismatch" | "load_error";

export class ServiceError extends Error {
  readonly code: ServiceErrorCode;
  readonly serviceId: string;

  constructor(code: ServiceErrorCode, serviceId: string, message: string) {
    super(message);
    this.name = "ServiceError";
    this.code = code;
    this.serviceId = serviceId;
  }
}

declare function __nsh_import(id: string, needs?: string[]): Promise<Record<string, unknown>>;

const g = globalThis as unknown as {
  __EWOK_SERVICE_CACHE?: Map<string, Promise<unknown>>;
};

const serviceCache: Map<string, Promise<unknown>> =
  g.__EWOK_SERVICE_CACHE ?? (g.__EWOK_SERVICE_CACHE = new Map());

/**
 * Defines a headless, windowless EwokOS Service (`os.service.*`) with an
 * explicit canonical ID and action table. Zero runtime wrapper overhead.
 */
export function defineService<
  TState extends object,
  TActions extends Record<string, (...args: any[]) => any>,
>(id: string, impl: TState & { actions: TActions }): TState & ServiceContract<TActions> {
  return Object.assign({ id }, impl);
}

/** Query the flat runtime entity registry (`ewok.entities.list`). */
export async function listEntities(filter?: {
  type?: EntityKind;
  package?: string;
}): Promise<EntityRecord[]> {
  if (!host.available()) return [];
  try {
    const res = (await host.call("ewok.entities.list", filter ?? {})) as {
      ok?: boolean;
      entities?: EntityRecord[];
    };
    return Array.isArray(res?.entities) ? res.entities : [];
  } catch {
    return [];
  }
}

function resolveServiceExport(serviceId: string, mod: Record<string, unknown>): unknown {
  const candidates: unknown[] = [mod.default, ...Object.values(mod)];
  for (const val of candidates) {
    if (
      val &&
      typeof val === "object" &&
      (val as { id?: unknown }).id === serviceId &&
      typeof (val as { actions?: unknown }).actions === "object"
    ) {
      return val;
    }
  }
  for (const val of candidates) {
    if (
      val &&
      typeof val === "object" &&
      typeof (val as { actions?: unknown }).actions === "object"
    ) {
      return val;
    }
  }
  return mod.default ?? mod;
}

function classifyServiceError(serviceId: string, rawErr: unknown): ServiceError {
  if (rawErr instanceof ServiceError) return rawErr;
  const rawMsg = rawErr instanceof Error ? rawErr.message : String(rawErr);
  const tag = rawMsg.match(/\[(not_found|type_mismatch|load_error)\]\s*(.*)$/);
  if (tag) {
    return new ServiceError(
      tag[1] as ServiceErrorCode,
      serviceId,
      tag[2].trim() || rawMsg,
    );
  }
  const lower = rawMsg.toLowerCase();
  if (lower.includes("not found") || lower.includes("not installed")) {
    return new ServiceError("not_found", serviceId, rawMsg);
  }
  if (lower.includes("type_mismatch") || lower.includes("expected 'service'")) {
    return new ServiceError("type_mismatch", serviceId, rawMsg);
  }
  return new ServiceError("load_error", serviceId, rawMsg);
}

/**
 * Loads a required cross-package headless service (`os.service.*`).
 * Throws a structured `ServiceError` (`not_found` | `type_mismatch` | `load_error`)
 * if the service is not installed or fails to load.
 */
export async function requireService<T = ServiceContract<Record<string, (...args: any[]) => any>>>(
  serviceId: string,
): Promise<T> {
  const id = String(serviceId ?? "").trim();
  if (!id) {
    throw new ServiceError("load_error", id, "Missing service id");
  }
  const cached = serviceCache.get(id);
  if (cached) return (await cached) as T;

  const promise = (async () => {
    if (typeof __nsh_import !== "function") {
      throw new ServiceError("load_error", id, "__nsh_import is unavailable in this runtime");
    }
    let ns: Record<string, unknown>;
    try {
      ns = await __nsh_import(`ext/svc.${id}.js`, []);
    } catch (err) {
      throw classifyServiceError(id, err);
    }
    const meta = (ns.__ewokEntity ?? {}) as { type?: string };
    if (meta.type && meta.type !== "service") {
      throw new ServiceError(
        "type_mismatch",
        id,
        `Entity '${id}' is type '${meta.type}', expected 'service'`,
      );
    }
    const targetMod = (
      ns.default && typeof ns.default === "object" ? ns.default : ns
    ) as Record<string, unknown>;
    return resolveServiceExport(id, targetMod);
  })();

  serviceCache.set(id, promise);
  promise.catch(() => {
    if (serviceCache.get(id) === promise) {
      serviceCache.delete(id);
    }
  });
  return (await promise) as T;
}

/**
 * Loads an optional cross-package headless service (`os.service.*`).
 * Returns `null` cleanly when the service is not installed (`not_found`),
 * allowing callers to degrade gracefully without boilerplate try/catch.
 */
export async function tryLoadService<T = ServiceContract<Record<string, (...args: any[]) => any>>>(
  serviceId: string,
): Promise<T | null> {
  try {
    return await requireService<T>(serviceId);
  } catch (err) {
    if (err instanceof ServiceError && err.code === "not_found") {
      return null;
    }
    throw err;
  }
}
