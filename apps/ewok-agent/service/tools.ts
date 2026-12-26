// Core native EwokOS tools for EwokAgent (minimal, high-signal toolset).
// Covers filesystem inspection/writes, local shell/ewok CLI execution, and live
// EwokOS entity state & control.

import { host } from "nsh";
import { capToolResult } from "./compact";
import type { ToolDefinition, ToolSchema } from "./types";

const DANGEROUS_CMD_PATTERNS: RegExp[] = [
  /\brm\s+-[a-zA-Z]*r[a-zA-Z]*f?\s+\/(\s|$)/,
  /\bmkfs\b/,
  /\bdd\s+if=/,
  /\breboot\b/,
  /\bpoweroff\b/,
  /\bshutdown\b/,
];

function formatToolJson(value: unknown): string {
  try {
    return capToolResult(JSON.stringify(value, null, 2));
  } catch {
    return capToolResult(String(value));
  }
}

export class ToolRegistry {
  private map = new Map<string, ToolDefinition>();

  register(def: ToolDefinition): void {
    this.map.set(def.name, def);
  }

  has(name: string): boolean {
    return this.map.has(name);
  }

  schemas(): ToolSchema[] {
    return Array.from(this.map.values()).map((def) => ({
      type: "function",
      function: {
        name: def.name,
        description: def.description,
        parameters: def.parameters,
      },
    }));
  }

  async execute(name: string, args: Record<string, any>): Promise<string> {
    const def = this.map.get(name);
    if (!def) {
      return `Error: unknown tool '${name}'. Available tools: ${Array.from(this.map.keys()).join(", ")}`;
    }
    try {
      const result = await def.execute(args ?? {});
      return capToolResult(result);
    } catch (err) {
      return `Error executing ${name}: ${err instanceof Error ? err.message : String(err)}`;
    }
  }
}

export function createCoreTools(): ToolRegistry {
  const reg = new ToolRegistry();

  reg.register({
    name: "read_file",
    description: "Read a UTF-8 text file from the EwokOS filesystem.",
    parameters: {
      type: "object",
      properties: {
        path: { type: "string", description: "Absolute path to read (e.g. /etc/desk/theme.json)" },
      },
      required: ["path"],
    },
    async execute(args) {
      const path = String(args.path ?? "").trim();
      if (!path) return "Error: path is required";
      const res = await host.call<any>("ewok.fs.read", { path });
      if (!res || !res.ok) return `Error: ${String(res?.error || "failed to read file")}`;
      return String(res.text ?? "");
    },
  });

  reg.register({
    name: "write_file",
    description: "Write UTF-8 text to a file under /tmp/ or /etc/desk/ on EwokOS.",
    parameters: {
      type: "object",
      properties: {
        path: { type: "string", description: "Target path under /tmp/ or /etc/desk/" },
        content: { type: "string", description: "UTF-8 file content to write" },
      },
      required: ["path", "content"],
    },
    async execute(args) {
      const path = String(args.path ?? "").trim();
      const content = typeof args.content === "string" ? args.content : "";
      if (!path) return "Error: path is required";
      const res = await host.call<any>("ewok.fs.write", { path, text: content });
      if (!res || !res.ok) return `Error: ${String(res?.error || "failed to write file")}`;
      return `Wrote ${Number(res.bytes ?? content.length)} bytes to ${path}`;
    },
  });

  reg.register({
    name: "list_dir",
    description: "List files and directories inside an EwokOS directory.",
    parameters: {
      type: "object",
      properties: {
        path: { type: "string", description: "Directory path (e.g. /apps or /etc/desk)" },
      },
      required: ["path"],
    },
    async execute(args) {
      const path = String(args.path ?? "/").trim() || "/";
      const res = await host.call<any>("ewok.fs.list", { path });
      if (!res || !res.ok) return `Error: ${String(res?.error || "failed to list directory")}`;
      const entries = Array.isArray(res.entries) ? res.entries : [];
      if (entries.length === 0) return `(empty directory: ${path})`;
      return entries
        .map((e: any) => `${e.dir ? "d" : "-"} ${e.name}${e.dir ? "/" : ` (${e.size ?? 0}B)`}`)
        .join("\n");
    },
  });

  reg.register({
    name: "exec",
    description:
      "Execute a local command on EwokOS via /bin/shell -c (including `/bin/ewok` CLI commands such as `ewok app list`, `ewok window list`, `ewok system info`, `ls`, `cat`).",
    parameters: {
      type: "object",
      properties: {
        command: { type: "string", description: "Shell command to execute" },
        cwd: { type: "string", description: "Optional working directory" },
        timeoutMs: { type: "number", description: "Optional timeout in ms (default 10000, max 30000)" },
      },
      required: ["command"],
    },
    async execute(args) {
      const command = String(args.command ?? "").trim();
      if (!command) return "Error: command is required";
      for (const re of DANGEROUS_CMD_PATTERNS) {
        if (re.test(command)) {
          return `Blocked potentially destructive command: ${command}`;
        }
      }
      const res = await host.call<any>("ewok.sys.exec", {
        command,
        cwd: typeof args.cwd === "string" ? args.cwd.trim() : undefined,
        timeoutMs: typeof args.timeoutMs === "number" ? args.timeoutMs : 10_000,
      });
      if (!res) return "Error: sys.exec unavailable";
      const lines = [
        `exitCode: ${res.exitCode ?? -1}${res.timedOut ? " (timed out)" : ""}${res.truncated ? " (truncated)" : ""}`,
      ];
      const output = String(res.output ?? "").trim();
      if (output) lines.push(output);
      else if (res.error) lines.push(`error: ${res.error}`);
      return lines.join("\n");
    },
  });

  reg.register({
    name: "entity_list",
    description: "List live running EwokOS app and widget instances.",
    parameters: {
      type: "object",
      properties: {
        type: { type: "string", description: "Optional filter: 'app' or 'widget'" },
      },
    },
    async execute(args) {
      const res = await host.call<any>("ewok.entity.instances", {
        type: typeof args.type === "string" && args.type.trim() ? args.type.trim() : undefined,
      });
      if (!res || !res.ok) return `Error: ${String(res?.error || "failed to list instances")}`;
      return formatToolJson(res.instances ?? []);
    },
  });

  reg.register({
    name: "entity_state",
    description: "Read the live state snapshot of a running EwokOS app or widget.",
    parameters: {
      type: "object",
      properties: {
        entityId: { type: "string", description: "Entity ID or shortId (e.g. os.widget.WorldClock, terminal, notes)" },
        instanceId: { type: "string", description: "Optional exact instanceId from entity_list" },
      },
    },
    async execute(args) {
      const res = await host.call<any>("ewok.entity.state", {
        entityId: typeof args.entityId === "string" ? args.entityId.trim() : undefined,
        instanceId: typeof args.instanceId === "string" ? args.instanceId.trim() : undefined,
      });
      return formatToolJson(res);
    },
  });

  reg.register({
    name: "entity_control",
    description: "Send a control action to a running EwokOS app or widget instance.",
    parameters: {
      type: "object",
      properties: {
        entityId: { type: "string", description: "Entity ID or shortId" },
        instanceId: { type: "string", description: "Optional exact instanceId" },
        action: { type: "string", description: "Control action name" },
        payload: { type: "object", description: "Optional JSON payload for the action" },
      },
      required: ["action"],
    },
    async execute(args) {
      const res = await host.call<any>("ewok.entity.control", {
        entityId: typeof args.entityId === "string" ? args.entityId.trim() : undefined,
        instanceId: typeof args.instanceId === "string" ? args.instanceId.trim() : undefined,
        action: String(args.action ?? "").trim(),
        payload: args.payload && typeof args.payload === "object" ? args.payload : {},
      });
      return formatToolJson(res);
    },
  });

  return reg;
}
