// Minimal Cordis DI + event-bus kernel distilled from cordis_mini/src/index.bare.ts.
// Zero Node.js or external dependencies — runs directly inside QuickJS / NSH.

export type Disposer = () => void;
export type Listener = (...args: any[]) => any;

export interface PluginObject<C extends Context = Context, T = any> {
  name?: string;
  inject?: readonly string[];
  apply: (ctx: C, config: T) => void | Promise<void>;
}

export type Plugin<C extends Context = Context, T = any> =
  | ((ctx: C, config: T) => void | Promise<void>)
  | PluginObject<C, T>;

interface HookEntry {
  fn: Listener;
  scope: Scope;
  prepend: boolean;
}

export class Scope {
  readonly ctx: Context;
  readonly name: string;
  private disposers: Disposer[] = [];
  private children = new Set<Scope>();
  disposed = false;

  constructor(ctx: Context, name = "anonymous") {
    this.ctx = ctx;
    this.name = name;
  }

  onDispose(fn: Disposer): Disposer {
    if (this.disposed) {
      fn();
      return () => {};
    }
    this.disposers.push(fn);
    return () => {
      const idx = this.disposers.indexOf(fn);
      if (idx >= 0) this.disposers.splice(idx, 1);
    };
  }

  fork(name = "child"): Scope {
    const child = new Scope(this.ctx, name);
    this.children.add(child);
    return child;
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    for (const child of Array.from(this.children)) {
      child.dispose();
    }
    this.children.clear();
    const list = this.disposers.splice(0).reverse();
    for (const fn of list) {
      try {
        fn();
      } catch {
        // Ignore teardown errors so every sibling disposer still runs.
      }
    }
  }
}

export class Context {
  readonly root: Context;
  readonly scope: Scope;
  private services = new Map<string, any>();
  private hooks = new Map<string, HookEntry[]>();

  constructor(parent?: Context, scopeName = "root") {
    if (parent) {
      this.root = parent.root;
      this.services = parent.root.services;
      this.hooks = parent.root.hooks;
      this.scope = parent.scope.fork(scopeName);
    } else {
      this.root = this;
      this.scope = new Scope(this, scopeName);
    }
  }

  provide<T>(name: string, service: T): Disposer {
    this.services.set(name, service);
    (this.root as any)[name] = service;
    this.emit("service/ready", name, service);
    return this.scope.onDispose(() => {
      if (this.services.get(name) === service) {
        this.services.delete(name);
        delete (this.root as any)[name];
      }
    });
  }

  get<T = any>(name: string): T | undefined {
    return this.services.get(name) as T | undefined;
  }

  has(name: string): boolean {
    return this.services.has(name);
  }

  plugin<T = any>(plugin: Plugin<this, T>, config?: T): Scope {
    const label =
      typeof plugin === "function"
        ? plugin.name || "fn-plugin"
        : plugin.name || "obj-plugin";
    const child = new Context(this, label) as this;
    const deps = typeof plugin === "function" ? [] : plugin.inject ?? [];
    for (const dep of deps) {
      if (!this.services.has(dep)) {
        throw new Error(`EwokAgent plugin '${label}' missing required service '${dep}'`);
      }
    }
    const fn = typeof plugin === "function" ? plugin : plugin.apply;
    void fn(child, config as T);
    return child.scope;
  }

  on(event: string, fn: Listener, prepend = false): Disposer {
    let list = this.hooks.get(event);
    if (!list) {
      list = [];
      this.hooks.set(event, list);
    }
    const entry: HookEntry = { fn, scope: this.scope, prepend };
    if (prepend) list.unshift(entry);
    else list.push(entry);

    const remove: Disposer = () => {
      const cur = this.hooks.get(event);
      if (!cur) return;
      const idx = cur.indexOf(entry);
      if (idx >= 0) cur.splice(idx, 1);
    };
    this.scope.onDispose(remove);
    return remove;
  }

  emit(event: string, ...args: any[]): void {
    const list = this.hooks.get(event);
    if (!list || list.length === 0) return;
    for (const entry of list.slice()) {
      if (!entry.scope.disposed) {
        entry.fn(...args);
      }
    }
  }

  async parallel(event: string, ...args: any[]): Promise<void> {
    const list = this.hooks.get(event);
    if (!list || list.length === 0) return;
    await Promise.all(
      list
        .slice()
        .filter((e) => !e.scope.disposed)
        .map((e) => Promise.resolve(e.fn(...args))),
    );
  }

  dispose(): void {
    this.scope.dispose();
  }
}

export abstract class Service<C extends Context = Context> {
  protected readonly ctx: C;
  readonly name: string;

  constructor(ctx: C, name: string) {
    this.ctx = ctx;
    this.name = name;
    ctx.provide(name, this);
  }
}
