// Core Cordis-powered local Agent loop (distilled from cordis_mini/nanobot/agent + think + act).
// Designed for reliable long-horizon multi-step execution on EwokOS:
// - High configurable iteration ceiling (default 120, up to 500)
// - 3-pass context compaction preserving user intent & tool_call invariants
// - Smart loop/stall recovery nudges without cutting off productive forward progress
// - Auto-continuation on max_tokens truncation
// - Periodic & cancel-safe history checkpointing

import { host } from "nsh";
import { compactMessages, sanitizeMessageSequence, sliceHistorySafely } from "./compact";
import { loadAgentConfig, validateConfig } from "./config";
import { Context, Service } from "./cordis";
import { OpenAIProvider } from "./provider";
import { createCoreTools, ToolRegistry } from "./tools";
import {
  type AgentConfig,
  type CancelToken,
  type ChatBubble,
  type Message,
  type SessionSnapshot,
  type TurnCallbacks,
  createCancelToken,
} from "./types";

const SESSION_FILE = "/tmp/ewok-agent-session.json";
const MAX_STORED_HISTORY = 120;
const MAX_STORED_BUBBLES = 100;
const CHECKPOINT_EVERY_TOOL_STEPS = 4;
const MAX_LENGTH_CONTINUATIONS = 2;

function isSyntheticNudge(m: Message): boolean {
  return m.role === "user" && typeof m.content === "string" && m.content.startsWith("[System]");
}

function isToolResultError(result: string): boolean {
  const s = result.trim();
  if (!s) return false;
  if (s.startsWith("Error:") || s.startsWith("Error executing ") || s.startsWith("Blocked ")) {
    return true;
  }
  const m = /^exitCode:\s*(-?\d+)/.exec(s);
  if (m && Number(m[1]) !== 0) return true;
  return false;
}

function toolSignature(name: string, args: Record<string, any>): string {
  try {
    return `${name}:${JSON.stringify(args ?? {})}`;
  } catch {
    return `${name}:${String(args)}`;
  }
}

export function toPlainReplyText(raw: string): string {
  if (!raw) return "";
  let s = raw.replace(/\r\n/g, "\n");
  s = s.replace(/```[a-zA-Z0-9_-]*\n([\s\S]*?)```/g, (_m, code) => `\n${String(code).trim()}\n`);
  s = s.replace(/^#{1,6}\s+/gm, "");
  s = s.replace(/!\[([^\]]*)\]\([^)]+\)/g, "$1");
  s = s.replace(/\[([^\]]+)\]\(([^)]+)\)/g, "$1 ($2)");
  s = s.replace(/\*\*([^*\n]+)\*\*/g, "$1");
  s = s.replace(/__([^_\n]+)__/g, "$1");
  s = s.replace(/`([^`\n]+)`/g, "$1");
  s = s.replace(/^>\s?/gm, "");
  s = s.replace(/\n{3,}/g, "\n\n");
  return s.trim();
}

function makeSessionId(): string {
  const rand = Math.floor(Math.random() * 0xffffff)
    .toString(16)
    .padStart(6, "0");
  return `ea-${Date.now().toString(36).slice(-4)}${rand.slice(0, 4)}`;
}

class ToolService extends Service {
  readonly registry: ToolRegistry;
  constructor(ctx: Context) {
    super(ctx, "tools");
    this.registry = createCoreTools();
  }
}

class ProviderService extends Service {
  readonly client: OpenAIProvider;
  constructor(ctx: Context) {
    super(ctx, "provider");
    this.client = new OpenAIProvider();
  }
}

export class EwokAgentEngine extends Service {
  config: AgentConfig;
  sessionId: string = makeSessionId();
  history: Message[] = [];
  bubbles: ChatBubble[] = [];
  private activeCancel: CancelToken | null = null;

  constructor(ctx: Context, initialConfig: AgentConfig) {
    super(ctx, "agent");
    this.config = initialConfig;
  }

  get tools(): ToolRegistry {
    return (this.ctx.get<ToolService>("tools") as ToolService).registry;
  }

  get provider(): OpenAIProvider {
    return (this.ctx.get<ProviderService>("provider") as ProviderService).client;
  }

  async reloadConfig(): Promise<{ config: AgentConfig; ready: boolean; reason: string }> {
    this.config = await loadAgentConfig();
    const check = validateConfig(this.config);
    this.ctx.emit("agent/config", this.config, check);
    return { config: this.config, ready: check.ready, reason: check.reason };
  }

  async loadSession(): Promise<SessionSnapshot | null> {
    try {
      const res = await host.call<any>("ewok.fs.read", { path: SESSION_FILE });
      if (res && res.ok && typeof res.text === "string" && res.text.trim()) {
        const parsed = JSON.parse(res.text) as Partial<SessionSnapshot>;
        if (parsed && typeof parsed.sessionId === "string" && parsed.sessionId.trim()) {
          this.sessionId = parsed.sessionId.trim();
          this.history = Array.isArray(parsed.history)
            ? sliceHistorySafely(parsed.history, MAX_STORED_HISTORY)
            : [];
          this.bubbles = Array.isArray(parsed.bubbles)
            ? parsed.bubbles.slice(-MAX_STORED_BUBBLES)
            : [];
          return {
            sessionId: this.sessionId,
            updatedAt: Number(parsed.updatedAt ?? Date.now()),
            history: this.history,
            bubbles: this.bubbles,
          };
        }
      }
    } catch {
      // Ignore corrupt/missing session snapshot.
    }
    return null;
  }

  async persistSession(bubblesOverride?: ChatBubble[]): Promise<void> {
    if (bubblesOverride) {
      this.bubbles = bubblesOverride.slice(-MAX_STORED_BUBBLES);
    }
    const snapshot: SessionSnapshot = {
      sessionId: this.sessionId,
      updatedAt: Date.now(),
      history: sliceHistorySafely(this.history, MAX_STORED_HISTORY),
      bubbles: this.bubbles,
    };
    try {
      await host.call<any>("ewok.fs.write", {
        path: SESSION_FILE,
        text: JSON.stringify(snapshot),
      });
    } catch {
      // Non-fatal persistence failure.
    }
  }

  async resetSession(): Promise<string> {
    this.cancel();
    this.sessionId = makeSessionId();
    this.history = [];
    this.bubbles = [];
    await this.persistSession([]);
    this.ctx.emit("agent/session-reset", this.sessionId);
    return this.sessionId;
  }

  cancel(): boolean {
    if (!this.activeCancel || this.activeCancel.aborted) return false;
    this.activeCancel.abort();
    return true;
  }

  private commitWorkingHistory(working: Message[]): void {
    const clean = working.filter((m) => m.role !== "system" && !isSyntheticNudge(m));
    this.history = sliceHistorySafely(clean, MAX_STORED_HISTORY);
  }

  /**
   * Executes one full user turn: build -> loop(think -> act -> compact/checkpoint) -> finish.
   */
  async runTurn(
    userText: string,
    callbacks: TurnCallbacks = {},
  ): Promise<{ text: string; cancelled: boolean }> {
    const check = validateConfig(this.config);
    if (!check.ready) {
      throw new Error(check.reason);
    }

    const cancel = createCancelToken();
    this.activeCancel = cancel;

    const toolSchemas = this.tools.schemas();
    const maxIter = Math.max(1, this.config.maxIterations || 120);

    // Build working messages: system prompt + sanitized persisted history + new user message.
    const working: Message[] = [
      { role: "system", content: this.config.systemPrompt },
      ...sanitizeMessageSequence(this.history),
      { role: "user", content: userText },
    ];

    let fullText = "";
    let needBreakBeforeNextText = false;
    let totalToolCalls = 0;
    let toolStepsDone = 0;
    let lengthContinuations = 0;
    let consecutiveToolErrors = 0;
    const recentSignatures: string[] = [];

    try {
      this.ctx.emit("agent/turn-start", { sessionId: this.sessionId, userText });

      for (let iter = 1; iter <= maxIter; iter++) {
        if (cancel.aborted) {
          this.commitWorkingHistory(working);
          return { text: toPlainReplyText(fullText), cancelled: true };
        }

        // Only warn near the high ceiling so normal long-horizon tasks run uninterrupted.
        if (maxIter >= 10 && iter === maxIter - 1) {
          working.push({
            role: "user",
            content:
              "[System] 本轮已接近步数安全上限（剩余最后 1 次工具步骤）。请收尾关键验证，准备给出总结。",
          });
        } else if (iter === maxIter && maxIter > 2) {
          working.push({
            role: "user",
            content:
              "[System] 已达到本轮安全步数上限，请基于已完成的工作清晰总结当前进度、已完成项与剩余步骤（用户回复「继续」即可接着推进），不要再调用工具。",
          });
        }

        const compacted = compactMessages(working, this.config.contextWindowTokens);
        callbacks.onStep?.({ iter, maxIter, toolCount: totalToolCalls });
        callbacks.onStatus?.(iter === 1 ? "思考中..." : `步骤 ${iter} · 思考中...`);

        const resp = await this.provider.chat({
          config: this.config,
          messages: compacted,
          tools: iter >= maxIter ? [] : toolSchemas,
          onReasoning: () =>
            callbacks.onStatus?.(iter === 1 ? "推理中..." : `步骤 ${iter} · 推理中...`),
          onRetry: (attempt, maxRetries) =>
            callbacks.onStatus?.(`步骤 ${iter} · 网络波动，重试 (${attempt}/${maxRetries})...`),
          onDelta: (chunk) => {
            if (!chunk) return;
            if (needBreakBeforeNextText && chunk.trim().length > 0) {
              fullText += "\n\n";
              callbacks.onTextDelta?.("\n\n");
              needBreakBeforeNextText = false;
            }
            fullText += chunk;
            callbacks.onTextDelta?.(chunk);
          },
          cancel,
        });

        if (cancel.aborted) {
          this.commitWorkingHistory(working);
          return { text: toPlainReplyText(fullText), cancelled: true };
        }

        // Act phase: model requested tool call(s).
        if (resp.toolCalls.length > 0) {
          working.push({
            role: "assistant",
            content: resp.content || null,
            tool_calls: resp.toolCalls,
          });
          if (fullText.trim().length > 0) {
            needBreakBeforeNextText = true;
            callbacks.onToolBoundary?.();
          }

          let repeatedInBatch = false;
          for (const tc of resp.toolCalls) {
            if (cancel.aborted) {
              this.commitWorkingHistory(working);
              return { text: toPlainReplyText(fullText), cancelled: true };
            }
            totalToolCalls++;
            callbacks.onStep?.({ iter, maxIter, toolCount: totalToolCalls });
            callbacks.onStatus?.(`步骤 ${iter} · 执行 ${tc.name}...`);
            this.ctx.emit("agent/tool-call", tc);

            const sig = toolSignature(tc.name, tc.arguments);
            recentSignatures.push(sig);
            if (recentSignatures.length > 8) recentSignatures.shift();
            let sameCount = 0;
            for (const prev of recentSignatures) {
              if (prev === sig) sameCount++;
            }
            if (sameCount >= 3) repeatedInBatch = true;

            const result = await this.tools.execute(tc.name, tc.arguments);
            if (isToolResultError(result)) {
              consecutiveToolErrors++;
            } else {
              consecutiveToolErrors = 0;
            }

            working.push({
              role: "tool",
              tool_call_id: tc.id,
              name: tc.name,
              content: result,
            });
          }

          toolStepsDone++;

          // Gently nudge only if truly stalled (identical repeated calls or 6 consecutive failures).
          if (repeatedInBatch) {
            recentSignatures.length = 0;
            working.push({
              role: "user",
              content:
                "[System] 检测到连续重复调用相同的工具与参数，请先分析上一步输出，换一种排查方式或推进到下一步，不要原地重复。",
            });
          } else if (consecutiveToolErrors >= 6) {
            consecutiveToolErrors = 0;
            working.push({
              role: "user",
              content:
                "[System] 检测到连续多次工具执行报错，请先核实路径、权限或命令语法，再调整方案继续推进。",
            });
          }

          // Periodic checkpoint so long-horizon progress survives interruption.
          if (toolStepsDone % CHECKPOINT_EVERY_TOOL_STEPS === 0) {
            this.commitWorkingHistory(working);
            void this.persistSession();
          }

          continue;
        }

        // No tool calls: check if output was cut off by max_tokens and auto-continue cleanly.
        const finalPiece = resp.content || "";
        if (!fullText && finalPiece) {
          fullText = finalPiece;
          callbacks.onTextDelta?.(finalPiece);
        }
        working.push({
          role: "assistant",
          content: finalPiece || fullText,
        });

        if (
          resp.finishReason === "length" &&
          lengthContinuations < MAX_LENGTH_CONTINUATIONS &&
          iter < maxIter
        ) {
          lengthContinuations++;
          working.push({
            role: "user",
            content:
              "[System] 上一段回复因输出长度限制被截断，请直接紧接上文继续完成剩余内容，不要重复已输出部分。",
          });
          continue;
        }

        break;
      }

      this.commitWorkingHistory(working);
      const plain = toPlainReplyText(fullText);
      this.ctx.emit("agent/turn-done", { sessionId: this.sessionId, text: plain });
      return { text: plain, cancelled: false };
    } catch (err) {
      this.commitWorkingHistory(working);
      if (cancel.aborted || (err instanceof Error && err.message === "CANCELLED")) {
        return { text: toPlainReplyText(fullText), cancelled: true };
      }
      throw err;
    } finally {
      if (this.activeCancel === cancel) {
        this.activeCancel = null;
      }
    }
  }
}

export interface EwokAgentRuntime {
  ctx: Context;
  engine: EwokAgentEngine;
  dispose: () => void;
}

export async function createEwokAgentRuntime(): Promise<EwokAgentRuntime> {
  const ctx = new Context(undefined, "ewok-agent");
  const config = await loadAgentConfig();
  new ToolService(ctx);
  new ProviderService(ctx);
  const engine = new EwokAgentEngine(ctx, config);
  return {
    ctx,
    engine,
    dispose: () => {
      engine.cancel();
      ctx.dispose();
    },
  };
}
