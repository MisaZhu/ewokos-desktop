// Config loader for EwokAgent — strictly loads API keys/tokens from config files
// (/tmp/ewok-agent.json override -> /etc/desk/ewok-agent.json), NEVER hardcoded in code.

import { host } from "nsh";
import type { AgentConfig, ProviderEntryConfig } from "./types";

export const PRIMARY_CONFIG_PATH = "/etc/desk/ewok-agent.json";
export const OVERRIDE_CONFIG_PATH = "/tmp/ewok-agent.json";

const PROVIDER_DEFAULTS: Record<string, { apiBase: string; model: string }> = {
  openai: { apiBase: "https://api.openai.com/v1", model: "gpt-4o-mini" },
  deepseek: { apiBase: "https://api.deepseek.com/v1", model: "deepseek-chat" },
  openrouter: { apiBase: "https://openrouter.ai/api/v1", model: "openai/gpt-4o-mini" },
  moonshot: { apiBase: "https://api.moonshot.cn/v1", model: "moonshot-v1-8k" },
  qwen: { apiBase: "https://dashscope.aliyuncs.com/compatible-mode/v1", model: "qwen-plus" },
  zhipu: { apiBase: "https://open.bigmodel.cn/api/paas/v4", model: "glm-4-flash" },
  ollama: { apiBase: "http://10.0.2.2:11434/v1", model: "qwen2.5:7b" },
  mlx: { apiBase: "http://10.0.2.2:8080/v1", model: "default" },
  local: { apiBase: "http://10.0.2.2:8080/v1", model: "default" },
};

const DEFAULT_SYSTEM_PROMPT = [
  "你是 EwokAgent，运行在 EwokOS 桌面系统本地的智能助手。",
  "回答尽量简洁、准确，直接给出结果（纯文本，不要堆砌多余的 Markdown 装饰）。",
  "你可以使用本地工具读写文件、列出目录、执行 EwokOS shell/ewok CLI 命令，以及查询和控制当前正在运行的 EwokOS 应用与小组件。",
  "当需要操作 EwokOS、使用已安装应用或开发 EwokOS 原生应用/小组件时，先通过 read_file 读取 /apps/ewokos-skill/skill/SKILL.md（或执行 ewok skill read os.skill.EwokOS / ewok skill list / ewok skill read <id>）获取准确命令与规范。",
  "面对复杂或长程多步骤任务时，持续按计划推进直至完成并验证结果；彼此独立的查询/读取操作尽量在同一轮并行发起多个工具调用，避免无意义的重复调用。",
  "当需要获取系统状态或执行操作时，先调用工具核实，再据实回答。",
].join("\n");

function isLocalEndpoint(apiBase: string): boolean {
  const s = apiBase.trim().toLowerCase();
  return (
    s.startsWith("http://127.0.0.1") ||
    s.startsWith("http://localhost") ||
    s.startsWith("http://10.0.2.2") ||
    s.startsWith("http://192.168.") ||
    s.startsWith("http://10.")
  );
}

function cleanStr(v: unknown): string {
  return typeof v === "string" ? v.trim() : "";
}

function normalizeBase(raw: string): string {
  return raw.trim().replace(/\/+$/, "");
}

function cleanHeaders(raw: unknown): Record<string, string> {
  const out: Record<string, string> = {};
  if (!raw || typeof raw !== "object") return out;
  for (const [k, v] of Object.entries(raw as Record<string, unknown>)) {
    const key = k.trim();
    const val = typeof v === "string" ? v.trim() : "";
    if (key && val) out[key] = val;
  }
  return out;
}

async function readJsonFile(path: string): Promise<Record<string, any> | null> {
  try {
    const res = await host.call<any>("ewok.fs.read", { path });
    if (res && res.ok && typeof res.text === "string" && res.text.trim()) {
      const parsed = JSON.parse(res.text);
      if (parsed && typeof parsed === "object") {
        return parsed as Record<string, any>;
      }
    }
  } catch {
    // Missing or unreadable config falls through cleanly.
  }
  return null;
}

export function resolveConfigFromObject(
  raw: Record<string, any> | null,
  sourcePath: string,
): AgentConfig {
  const cfg = raw ?? {};
  const providers =
    cfg.providers && typeof cfg.providers === "object"
      ? (cfg.providers as Record<string, ProviderEntryConfig>)
      : {};

  // Allow selecting a provider via `provider`, `agents.defaults.provider`, or first configured entry.
  // Defaults to DeepSeek when neither provider nor explicit apiBase is specified.
  let providerName = cleanStr(cfg.provider || cfg.agents?.defaults?.provider).toLowerCase();
  if (!providerName) {
    for (const [key, entry] of Object.entries(providers)) {
      if (entry && (cleanStr(entry.apiKey) || cleanStr(entry.apiBase))) {
        providerName = key.toLowerCase();
        break;
      }
    }
  }
  if (!providerName && !cleanStr(cfg.apiBase)) {
    providerName = "deepseek";
  }

  const provEntry: ProviderEntryConfig =
    (providerName && providers[providerName]) || {};
  const defaults = PROVIDER_DEFAULTS[providerName] ?? { apiBase: "", model: "" };

  const apiBase = normalizeBase(
    cleanStr(cfg.apiBase) ||
      cleanStr(provEntry.apiBase) ||
      defaults.apiBase,
  );
  const apiKey = cleanStr(cfg.apiKey) || cleanStr(provEntry.apiKey);
  const model =
    cleanStr(cfg.model) ||
    cleanStr(cfg.agents?.defaults?.model) ||
    cleanStr(provEntry.model) ||
    defaults.model;
  const proxy = cleanStr(cfg.proxy) || cleanStr(provEntry.proxy);

  const maxTokensRaw = Number(cfg.maxTokens ?? cfg.agents?.defaults?.maxTokens ?? 4096);
  const tempRaw = Number(cfg.temperature ?? cfg.agents?.defaults?.temperature ?? 0.7);
  const maxIterRaw = Number(cfg.maxIterations ?? cfg.agents?.defaults?.maxIterations ?? 120);
  const ctxWinRaw = Number(cfg.contextWindowTokens ?? 64000);

  // maxIterations = 0 means unlimited (guarded only by a high safety ceiling of 500).
  const resolvedMaxIter = Number.isFinite(maxIterRaw)
    ? Math.floor(maxIterRaw) <= 0
      ? 500
      : Math.max(1, Math.min(500, Math.floor(maxIterRaw)))
    : 120;

  return {
    name: cleanStr(cfg.name) || "EwokAgent",
    provider: providerName || (isLocalEndpoint(apiBase) ? "local" : "custom"),
    apiBase,
    apiKey,
    model,
    proxy,
    stream: cfg.stream !== false,
    maxTokens: Number.isFinite(maxTokensRaw) && maxTokensRaw >= 128 ? Math.floor(maxTokensRaw) : 4096,
    temperature: Number.isFinite(tempRaw) ? Math.max(0, Math.min(2, tempRaw)) : 0.7,
    maxIterations: resolvedMaxIter,
    contextWindowTokens:
      Number.isFinite(ctxWinRaw) && ctxWinRaw >= 4096
        ? Math.min(256000, Math.floor(ctxWinRaw))
        : 64000,
    systemPrompt: cleanStr(cfg.systemPrompt) || DEFAULT_SYSTEM_PROMPT,
    extraHeaders: {
      ...cleanHeaders(provEntry.extraHeaders),
      ...cleanHeaders(cfg.extraHeaders),
    },
    configSource: sourcePath,
  };
}

export function validateConfig(cfg: AgentConfig): { ready: boolean; reason: string } {
  if (!cfg.apiBase) {
    return {
      ready: false,
      reason: `未配置 apiBase，请点击右上角「配置」或编辑 ${PRIMARY_CONFIG_PATH}`,
    };
  }
  if (!cfg.apiBase.startsWith("http://") && !cfg.apiBase.startsWith("https://")) {
    return {
      ready: false,
      reason: "apiBase 必须以 http:// 或 https:// 开头",
    };
  }
  if (!cfg.model) {
    return {
      ready: false,
      reason: `未配置 model，请点击右上角「配置」或编辑 ${PRIMARY_CONFIG_PATH}`,
    };
  }
  if (!cfg.apiKey && !isLocalEndpoint(cfg.apiBase)) {
    return {
      ready: false,
      reason: `未配置 apiKey，请点击右上角「配置」或编辑 ${PRIMARY_CONFIG_PATH}`,
    };
  }
  return { ready: true, reason: "" };
}

export async function loadAgentConfig(): Promise<AgentConfig> {
  const override = await readJsonFile(OVERRIDE_CONFIG_PATH);
  if (override) {
    return resolveConfigFromObject(override, OVERRIDE_CONFIG_PATH);
  }
  const primary = await readJsonFile(PRIMARY_CONFIG_PATH);
  return resolveConfigFromObject(primary, PRIMARY_CONFIG_PATH);
}

export async function saveAgentConfig(patch: {
  apiBase: string;
  apiKey: string;
  model: string;
  proxy: string;
  stream?: boolean;
  maxIterations?: number;
  contextWindowTokens?: number;
}): Promise<{ ok: boolean; error?: string }> {
  const existing = (await readJsonFile(PRIMARY_CONFIG_PATH)) ?? {};
  const next: Record<string, any> = {
    ...existing,
    name: cleanStr(existing.name) || "EwokAgent",
    apiBase: normalizeBase(patch.apiBase),
    apiKey: patch.apiKey.trim(),
    model: patch.model.trim(),
    proxy: patch.proxy.trim(),
    stream: patch.stream !== false,
  };
  if (typeof patch.maxIterations === "number" && Number.isFinite(patch.maxIterations)) {
    next.maxIterations = Math.max(0, Math.min(500, Math.floor(patch.maxIterations)));
  }
  if (typeof patch.contextWindowTokens === "number" && Number.isFinite(patch.contextWindowTokens)) {
    next.contextWindowTokens = Math.max(4096, Math.min(256000, Math.floor(patch.contextWindowTokens)));
  }
  try {
    const res = await host.call<any>("ewok.fs.write", {
      path: PRIMARY_CONFIG_PATH,
      text: `${JSON.stringify(next, null, 2)}\n`,
    });
    if (res && res.ok) return { ok: true };
    return { ok: false, error: String(res?.error || "保存配置文件失败") };
  } catch (err) {
    return { ok: false, error: err instanceof Error ? err.message : String(err) };
  }
}

export function maskApiKey(key: string): string {
  const s = key.trim();
  if (!s) return "";
  if (s.length <= 8) return "********";
  return `${s.slice(0, 4)}...${s.slice(-4)}`;
}
