// Core types for EwokAgent (distilled from cordis_mini/nanobot/types.ts).

export type Role = "system" | "user" | "assistant" | "tool";

export interface ToolCall {
  id: string;
  name: string;
  arguments: Record<string, any>;
}

export interface Message {
  role: Role;
  content: string | null;
  tool_calls?: ToolCall[];
  tool_call_id?: string;
  name?: string;
}

export interface ToolSchema {
  type: "function";
  function: {
    name: string;
    description: string;
    parameters: Record<string, any>;
  };
}

export interface ToolDefinition {
  name: string;
  description: string;
  parameters: Record<string, any>;
  execute: (args: Record<string, any>) => Promise<string>;
}

export interface ChatResponse {
  content: string;
  toolCalls: ToolCall[];
  finishReason: string;
  reasoningContent?: string;
}

export interface ProviderEntryConfig {
  apiBase?: string;
  apiKey?: string;
  model?: string;
  proxy?: string;
  extraHeaders?: Record<string, string>;
}

export interface AgentConfig {
  name: string;
  provider: string;
  apiBase: string;
  apiKey: string;
  model: string;
  proxy: string;
  stream: boolean;
  maxTokens: number;
  temperature: number;
  maxIterations: number;
  contextWindowTokens: number;
  systemPrompt: string;
  extraHeaders: Record<string, string>;
  configSource: string;
}

export type BubbleStatus = "running" | "done" | "cancelled" | "error";

export interface ChatBubble {
  id: string;
  role: "user" | "assistant";
  text: string;
  status?: BubbleStatus;
  error?: string;
}

export interface TurnCallbacks {
  onStatus?: (label: string) => void;
  onToolBoundary?: () => void;
  onTextDelta?: (delta: string) => void;
  onStep?: (info: { iter: number; maxIter: number; toolCount: number }) => void;
}

export interface CancelToken {
  aborted: boolean;
  onAbort: (fn: () => void) => void;
  abort: () => void;
}

export function createCancelToken(): CancelToken {
  const listeners: Array<() => void> = [];
  const token: CancelToken = {
    aborted: false,
    onAbort(fn) {
      if (token.aborted) {
        try {
          fn();
        } catch {}
        return;
      }
      listeners.push(fn);
    },
    abort() {
      if (token.aborted) return;
      token.aborted = true;
      for (const fn of listeners.splice(0)) {
        try {
          fn();
        } catch {}
      }
    },
  };
  return token;
}

export interface SessionSnapshot {
  sessionId: string;
  updatedAt: number;
  history: Message[];
  bubbles: ChatBubble[];
}
