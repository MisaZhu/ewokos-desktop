// OpenAI-compatible Chat Completions provider over EwokOS native SSE & HTTP.
// Supports streaming tool_calls + text deltas, non-streaming fallback, custom
// headers, HTTPS (wolfSSL), and optional HTTP proxy (CONNECT tunnel).

import { host } from "nsh";
import type {
  AgentConfig,
  CancelToken,
  ChatResponse,
  Message,
  ToolCall,
  ToolSchema,
} from "./types";

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function safeJsonParse(raw: string): Record<string, any> {
  const s = raw.trim();
  if (!s) return {};
  try {
    const parsed = JSON.parse(s);
    if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
      return parsed as Record<string, any>;
    }
    return { value: parsed };
  } catch {
    return { raw: s };
  }
}

function serializeMessages(messages: Message[]): any[] {
  return messages.map((m) => {
    if (m.role === "assistant" && m.tool_calls && m.tool_calls.length > 0) {
      return {
        role: "assistant",
        content: m.content ?? "",
        tool_calls: m.tool_calls.map((tc) => ({
          id: tc.id,
          type: "function",
          function: {
            name: tc.name,
            arguments: JSON.stringify(tc.arguments ?? {}),
          },
        })),
      };
    }
    if (m.role === "tool") {
      return {
        role: "tool",
        tool_call_id: m.tool_call_id || "call_0",
        name: m.name || "tool",
        content: m.content ?? "",
      };
    }
    return {
      role: m.role,
      content: m.content ?? "",
    };
  });
}

function buildHeaders(cfg: AgentConfig): Record<string, string> {
  const headers: Record<string, string> = {
    "Content-Type": "application/json",
    ...cfg.extraHeaders,
  };
  if (cfg.apiKey) {
    headers["Authorization"] = `Bearer ${cfg.apiKey}`;
  }
  return headers;
}

function buildEndpoint(apiBase: string): string {
  const clean = apiBase.trim().replace(/\/+$/, "");
  if (clean.endsWith("/chat/completions")) return clean;
  return `${clean}/chat/completions`;
}

function buildPayload(
  cfg: AgentConfig,
  messages: Message[],
  tools: ToolSchema[],
  stream: boolean,
): string {
  const body: Record<string, any> = {
    model: cfg.model,
    messages: serializeMessages(messages),
    max_tokens: cfg.maxTokens,
    temperature: cfg.temperature,
    stream,
  };
  if (tools.length > 0) {
    body.tools = tools;
    body.tool_choice = "auto";
  }
  return JSON.stringify(body);
}

interface PartialToolCall {
  id: string;
  name: string;
  args: string;
}

function finalizeToolCalls(map: Map<number, PartialToolCall>): ToolCall[] {
  const keys = Array.from(map.keys()).sort((a, b) => a - b);
  const out: ToolCall[] = [];
  for (const idx of keys) {
    const item = map.get(idx);
    if (!item || !item.name) continue;
    out.push({
      id: item.id || `call_${idx}_${Date.now()}`,
      name: item.name,
      arguments: safeJsonParse(item.args),
    });
  }
  return out;
}

async function chatStream(
  cfg: AgentConfig,
  messages: Message[],
  tools: ToolSchema[],
  onDelta: ((chunk: string) => void) | undefined,
  onReasoning: (() => void) | undefined,
  cancel?: CancelToken,
): Promise<ChatResponse> {
  const url = buildEndpoint(cfg.apiBase);
  const openRes = await host.call<any>("ewok.sse.open", {
    url,
    method: "POST",
    headers: buildHeaders(cfg),
    body: buildPayload(cfg, messages, tools, true),
    proxy: cfg.proxy || undefined,
    timeoutMs: 120_000,
  });

  if (!openRes || !openRes.ok || !openRes.id) {
    throw new Error(String(openRes?.error || "打开模型流式连接失败"));
  }

  const streamId = Number(openRes.id);
  let closed = false;
  const closeStream = async () => {
    if (closed) return;
    closed = true;
    try {
      await host.call<any>("ewok.sse.close", { id: streamId });
    } catch {}
  };

  cancel?.onAbort(() => {
    void closeStream();
  });

  let content = "";
  let reasoningContent = "";
  let finishReason = "stop";
  let announcedReasoning = false;
  const partialTools = new Map<number, PartialToolCall>();

  try {
    let idleTicks = 0;
    while (!closed) {
      if (cancel?.aborted) {
        throw new Error("CANCELLED");
      }
      const res = await host.call<any>("ewok.sse.poll", { id: streamId });
      if (!res || !res.ok) {
        if (cancel?.aborted) throw new Error("CANCELLED");
        throw new Error(String(res?.error || "读取流式响应失败"));
      }

      const events = Array.isArray(res.events) ? res.events : [];
      if (events.length > 0) {
        idleTicks = 0;
      } else {
        idleTicks++;
      }

      for (const ev of events) {
        const raw = typeof ev?.data === "string" ? ev.data.trim() : "";
        if (!raw) continue;
        if (raw === "[DONE]") {
          await closeStream();
          return {
            content,
            toolCalls: finalizeToolCalls(partialTools),
            finishReason,
            reasoningContent: reasoningContent || undefined,
          };
        }

        let chunk: any;
        try {
          chunk = JSON.parse(raw);
        } catch {
          continue;
        }
        if (chunk?.error) {
          const msg =
            typeof chunk.error === "string"
              ? chunk.error
              : String(chunk.error?.message || JSON.stringify(chunk.error));
          throw new Error(msg);
        }

        const choice = Array.isArray(chunk?.choices) ? chunk.choices[0] : null;
        if (!choice) continue;
        if (typeof choice.finish_reason === "string" && choice.finish_reason) {
          finishReason = choice.finish_reason;
        }

        const delta = choice.delta ?? choice.message ?? {};
        if (typeof delta.reasoning_content === "string" && delta.reasoning_content) {
          reasoningContent += delta.reasoning_content;
          if (!announcedReasoning) {
            announcedReasoning = true;
            onReasoning?.();
          }
        }
        if (typeof delta.content === "string" && delta.content.length > 0) {
          content += delta.content;
          onDelta?.(delta.content);
        }
        if (Array.isArray(delta.tool_calls)) {
          for (const tc of delta.tool_calls) {
            const idx = typeof tc.index === "number" ? tc.index : partialTools.size;
            let cur = partialTools.get(idx);
            if (!cur) {
              cur = { id: "", name: "", args: "" };
              partialTools.set(idx, cur);
            }
            if (typeof tc.id === "string" && tc.id) cur.id = tc.id;
            if (typeof tc.function?.name === "string" && tc.function.name) {
              cur.name += tc.function.name;
            }
            if (typeof tc.function?.arguments === "string" && tc.function.arguments) {
              cur.args += tc.function.arguments;
            }
          }
        }
      }

      if (res.closed) {
        break;
      }
      await sleep(idleTicks < 10 ? 20 : 50);
    }

    return {
      content,
      toolCalls: finalizeToolCalls(partialTools),
      finishReason,
      reasoningContent: reasoningContent || undefined,
    };
  } finally {
    await closeStream();
  }
}

async function chatOnce(
  cfg: AgentConfig,
  messages: Message[],
  tools: ToolSchema[],
  onDelta: ((chunk: string) => void) | undefined,
  cancel?: CancelToken,
): Promise<ChatResponse> {
  if (cancel?.aborted) throw new Error("CANCELLED");
  const url = buildEndpoint(cfg.apiBase);
  const res = await host.call<any>("ewok.net.fetch", {
    url,
    method: "POST",
    headers: buildHeaders(cfg),
    body: buildPayload(cfg, messages, tools, false),
    proxy: cfg.proxy || undefined,
    timeoutMs: 120_000,
  });

  if (cancel?.aborted) throw new Error("CANCELLED");
  if (!res || !res.ok) {
    throw new Error(String(res?.error || "请求模型 API 失败"));
  }
  const status = Number(res.status ?? 0);
  const rawBody = String(res.body ?? "");
  if (status < 200 || status >= 300) {
    const snippet = rawBody.trim().slice(0, 320);
    throw new Error(`API 错误 (${status}): ${snippet || res.statusLine || "未知错误"}`);
  }

  let data: any;
  try {
    data = JSON.parse(rawBody);
  } catch {
    throw new Error(`模型返回非 JSON 响应: ${rawBody.slice(0, 200)}`);
  }

  const choice = Array.isArray(data?.choices) ? data.choices[0] : null;
  const msg = choice?.message ?? {};
  const content = typeof msg.content === "string" ? msg.content : "";
  const finishReason = typeof choice?.finish_reason === "string" ? choice.finish_reason : "stop";
  const toolCalls: ToolCall[] = Array.isArray(msg.tool_calls)
    ? msg.tool_calls
        .filter((tc: any) => tc?.function?.name)
        .map((tc: any, idx: number) => ({
          id: String(tc.id || `call_${idx}_${Date.now()}`),
          name: String(tc.function.name),
          arguments: safeJsonParse(String(tc.function.arguments ?? "{}")),
        }))
    : [];

  if (content) onDelta?.(content);
  return { content, toolCalls, finishReason };
}

function isRetryableProviderError(msg: string): boolean {
  const s = msg.toLowerCase();
  if (!s || s === "cancelled") return false;
  if (
    s.includes("(400)") ||
    s.includes("(401)") ||
    s.includes("(403)") ||
    s.includes("(404)") ||
    s.includes("(422)") ||
    s.includes("invalid api key") ||
    s.includes("authentication")
  ) {
    return false;
  }
  return (
    s.includes("(408)") ||
    s.includes("(429)") ||
    s.includes("(500)") ||
    s.includes("(502)") ||
    s.includes("(503)") ||
    s.includes("(504)") ||
    s.includes("timeout") ||
    s.includes("timed out") ||
    s.includes("eof") ||
    s.includes("reset") ||
    s.includes("closed") ||
    s.includes("connect") ||
    s.includes("tls") ||
    s.includes("rate limit") ||
    s.includes("overloaded") ||
    s.includes("流式") ||
    s.includes("请求模型 api 失败")
  );
}

const RETRY_DELAYS_MS = [1200, 3000, 6000];

export class OpenAIProvider {
  async chat(params: {
    config: AgentConfig;
    messages: Message[];
    tools: ToolSchema[];
    onDelta?: (chunk: string) => void;
    onReasoning?: () => void;
    onRetry?: (attempt: number, maxAttempts: number, reason: string) => void;
    cancel?: CancelToken;
  }): Promise<ChatResponse> {
    const { config, messages, tools, onDelta, onReasoning, onRetry, cancel } = params;
    const maxAttempts = RETRY_DELAYS_MS.length + 1;

    for (let attempt = 1; attempt <= maxAttempts; attempt++) {
      let emittedAnyDelta = false;
      const wrappedDelta = (chunk: string) => {
        if (chunk) emittedAnyDelta = true;
        onDelta?.(chunk);
      };

      // If streaming failed on earlier attempts, fall back to non-streaming HTTP on the final attempt.
      const useStream = config.stream && attempt < maxAttempts;
      try {
        if (useStream) {
          return await chatStream(config, messages, tools, wrappedDelta, onReasoning, cancel);
        }
        return await chatOnce(config, messages, tools, wrappedDelta, cancel);
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        if (cancel?.aborted || msg === "CANCELLED") {
          throw new Error("CANCELLED");
        }
        if (emittedAnyDelta || attempt >= maxAttempts || !isRetryableProviderError(msg)) {
          throw err;
        }
        onRetry?.(attempt, RETRY_DELAYS_MS.length, msg);
        const delay = RETRY_DELAYS_MS[attempt - 1];
        const step = 150;
        let waited = 0;
        while (waited < delay) {
          if (cancel?.aborted) throw new Error("CANCELLED");
          await sleep(Math.min(step, delay - waited));
          waited += step;
        }
      }
    }
    throw new Error("请求模型 API 失败");
  }
}
