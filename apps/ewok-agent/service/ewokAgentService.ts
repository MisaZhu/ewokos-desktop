// os.service.EwokAgent — Barrel entry for the native local EwokAgent engine.

export {
  loadAgentConfig,
  maskApiKey,
  OVERRIDE_CONFIG_PATH,
  PRIMARY_CONFIG_PATH,
  resolveConfigFromObject,
  saveAgentConfig,
  validateConfig,
} from "./config";
export {
  capToolResult,
  compactMessages,
  estimateTokens,
  sanitizeMessageSequence,
  sliceHistorySafely,
} from "./compact";
export { Context, Scope, Service } from "./cordis";
export {
  createEwokAgentRuntime,
  EwokAgentEngine,
  type EwokAgentRuntime,
  toPlainReplyText,
} from "./engine";
export { OpenAIProvider } from "./provider";
export { createCoreTools, ToolRegistry } from "./tools";
export type {
  AgentConfig,
  BubbleStatus,
  CancelToken,
  ChatBubble,
  ChatResponse,
  Message,
  SessionSnapshot,
  ToolCall,
  ToolDefinition,
  ToolSchema,
  TurnCallbacks,
} from "./types";
