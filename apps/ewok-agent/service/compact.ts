// Context window compaction for long-horizon multi-step EwokAgent runs.
// Guarantees OpenAI/DeepSeek tool-call message invariants across Pass 1 (tool result
// & argument shrinking), Pass 2 (dropping oldest completed turns), and Pass 3
// (intra-turn atomic step checkpointing) so a 100+ step single turn never orphans
// a `tool` message or loses the active user task prompt.

import type { Message, ToolCall } from "./types";

const MAX_TOOL_RESULT_CHARS = 12_000;
const KEEP_RECENT_TOOL_RESULTS = 6;
const KEEP_RECENT_TOOL_ARGS = 4;
const KEEP_RECENT_ACTIVE_STEPS = 4;

export function estimateTokens(messages: Message[]): number {
  let chars = 0;
  for (const m of messages) {
    chars += 16;
    if (typeof m.content === "string") chars += m.content.length;
    if (m.tool_calls && m.tool_calls.length > 0) {
      chars += JSON.stringify(m.tool_calls).length;
    }
  }
  // CJK text is ~1.5 chars/token, Latin ~3.5 chars/token; 2.5 is a safe conservative average.
  return Math.ceil(chars / 2.5);
}

export function capToolResult(text: string, maxChars = MAX_TOOL_RESULT_CHARS): string {
  if (text.length <= maxChars) return text;
  const head = Math.floor(maxChars * 0.72);
  const tail = Math.floor(maxChars * 0.22);
  const omitted = text.length - head - tail;
  return `${text.slice(0, head)}\n... [truncated ${omitted} chars] ...\n${text.slice(text.length - tail)}`;
}

/**
 * Ensures message sequence obeys OpenAI/DeepSeek chat-completion invariants:
 * - No leading or stray `tool` messages without a preceding `assistant.tool_calls`
 * - Every `assistant` with `tool_calls` has its complete set of `tool` replies
 *   (or is converted/dropped cleanly if interrupted mid-flight).
 */
export function sanitizeMessageSequence(messages: Message[]): Message[] {
  const out: Message[] = [];
  let i = 0;
  while (i < messages.length) {
    const m = messages[i];
    if (m.role === "tool") {
      // Orphaned tool message — skip.
      i++;
      continue;
    }
    if (m.role === "assistant" && m.tool_calls && m.tool_calls.length > 0) {
      const expectedIds = new Set(m.tool_calls.map((tc) => tc.id));
      const matchedTools: Message[] = [];
      let j = i + 1;
      while (j < messages.length && messages[j].role === "tool") {
        const tm = messages[j];
        if (tm.tool_call_id && expectedIds.has(tm.tool_call_id)) {
          matchedTools.push(tm);
        }
        j++;
      }
      if (matchedTools.length === m.tool_calls.length) {
        out.push(m, ...matchedTools);
      } else if (typeof m.content === "string" && m.content.trim().length > 0) {
        // Preserve assistant text without dangling tool_calls.
        out.push({ role: "assistant", content: m.content });
      }
      i = j;
      continue;
    }
    out.push(m);
    i++;
  }
  return out;
}

/**
 * Safely slices persisted history to at most `maxMessages` without ever cutting
 * between an `assistant.tool_calls` message and its matching `tool` replies.
 */
export function sliceHistorySafely(messages: Message[], maxMessages: number): Message[] {
  const clean = sanitizeMessageSequence(messages);
  if (clean.length <= maxMessages) return clean;
  const sliced = clean.slice(clean.length - maxMessages);
  return sanitizeMessageSequence(sliced);
}

function compactToolCallArgs(toolCalls: ToolCall[]): ToolCall[] {
  return toolCalls.map((tc) => {
    const args = tc.arguments;
    if (!args || typeof args !== "object") return tc;
    let changed = false;
    const nextArgs: Record<string, any> = {};
    for (const [k, v] of Object.entries(args)) {
      if (typeof v === "string" && v.length > 600) {
        nextArgs[k] = `${v.slice(0, 160)} ... [compacted ${v.length} chars]`;
        changed = true;
      } else {
        nextArgs[k] = v;
      }
    }
    return changed ? { ...tc, arguments: nextArgs } : tc;
  });
}

function summarizeToolResult(text: string): string {
  if (text.length <= 280) return text;
  const head = text.slice(0, 180).replace(/\s+/g, " ").trim();
  const tail = text.slice(text.length - 80).replace(/\s+/g, " ").trim();
  return `${head} ... [compacted ${text.length} chars] ... ${tail}`;
}

function groupIntoAtomicSteps(msgs: Message[]): Message[][] {
  const steps: Message[][] = [];
  let i = 0;
  while (i < msgs.length) {
    const m = msgs[i];
    if (m.role === "assistant" && m.tool_calls && m.tool_calls.length > 0) {
      const group: Message[] = [m];
      let j = i + 1;
      while (j < msgs.length && msgs[j].role === "tool") {
        group.push(msgs[j]);
        j++;
      }
      steps.push(group);
      i = j;
    } else {
      steps.push([m]);
      i++;
    }
  }
  return steps;
}

function describeCompactedStep(step: Message[]): string {
  const first = step[0];
  if (first.role === "assistant" && first.tool_calls && first.tool_calls.length > 0) {
    const names = first.tool_calls.map((tc) => {
      const hint =
        typeof tc.arguments?.path === "string"
          ? tc.arguments.path
          : typeof tc.arguments?.command === "string"
            ? tc.arguments.command.slice(0, 48)
            : typeof tc.arguments?.entityId === "string"
              ? tc.arguments.entityId
              : "";
      return hint ? `${tc.name}(${hint})` : tc.name;
    });
    return names.join(", ");
  }
  if (typeof first.content === "string" && first.content.trim()) {
    return `${first.role}: ${first.content.replace(/\s+/g, " ").trim().slice(0, 64)}`;
  }
  return first.role;
}

/**
 * 3-pass context compactor designed for long-horizon multi-step agent tasks:
 * - Pass 1: Shrink older tool outputs & huge tool-call arguments (e.g. write_file payloads).
 * - Pass 2: Drop oldest completed prior user turns while keeping the active user turn intact.
 * - Pass 3: If the single active turn still exceeds budget, checkpoint its oldest atomic
 *           `assistant(tool_calls) + tool[]` steps into a compact summary while preserving
 *           the active user prompt and the most recent complete steps.
 */
export function compactMessages(messages: Message[], contextWindowTokens: number): Message[] {
  const budget = Math.max(4096, Math.floor(contextWindowTokens * 0.78));
  const systemMsgs = messages.filter((m) => m.role === "system");
  let body = sanitizeMessageSequence(messages.filter((m) => m.role !== "system"));

  if (estimateTokens([...systemMsgs, ...body]) <= budget) {
    return [...systemMsgs, ...body];
  }

  // Pass 1: shrink older tool outputs & oversized older tool_call arguments.
  const toolIndices: number[] = [];
  const toolCallAsstIndices: number[] = [];
  for (let i = 0; i < body.length; i++) {
    if (body[i].role === "tool") toolIndices.push(i);
    if (body[i].role === "assistant" && body[i].tool_calls && body[i].tool_calls!.length > 0) {
      toolCallAsstIndices.push(i);
    }
  }
  const shrinkToolSet = new Set(
    toolIndices.slice(0, Math.max(0, toolIndices.length - KEEP_RECENT_TOOL_RESULTS)),
  );
  const shrinkArgSet = new Set(
    toolCallAsstIndices.slice(0, Math.max(0, toolCallAsstIndices.length - KEEP_RECENT_TOOL_ARGS)),
  );

  body = body.map((m, idx) => {
    if (shrinkToolSet.has(idx) && typeof m.content === "string" && m.content.length > 280) {
      return { ...m, content: summarizeToolResult(m.content) };
    }
    if (shrinkArgSet.has(idx) && m.tool_calls && m.tool_calls.length > 0) {
      return { ...m, tool_calls: compactToolCallArgs(m.tool_calls) };
    }
    return m;
  });

  if (estimateTokens([...systemMsgs, ...body]) <= budget) {
    return [...systemMsgs, ...body];
  }

  // Pass 2: split into user turns and drop oldest completed turns first (never drop active turn).
  const userPositions: number[] = [];
  for (let i = 0; i < body.length; i++) {
    if (body[i].role === "user" && !(typeof body[i].content === "string" && body[i].content!.startsWith("[System]"))) {
      userPositions.push(i);
    }
  }
  while (userPositions.length > 1 && estimateTokens([...systemMsgs, ...body]) > budget) {
    const nextTurnStart = userPositions[1];
    body = body.slice(nextTurnStart);
    userPositions.shift();
    for (let k = 0; k < userPositions.length; k++) {
      userPositions[k] -= nextTurnStart;
    }
  }

  if (estimateTokens([...systemMsgs, ...body]) <= budget) {
    return [...systemMsgs, ...sanitizeMessageSequence(body)];
  }

  // Pass 3: intra-turn checkpoint compaction (keep opening user prompt + latest atomic steps).
  const activeUserIdx = body.findIndex((m) => m.role === "user");
  if (activeUserIdx >= 0) {
    const activeUser = body[activeUserIdx];
    const tailSteps = groupIntoAtomicSteps(body.slice(activeUserIdx + 1));
    const droppedSummaries: string[] = [];

    while (tailSteps.length > KEEP_RECENT_ACTIVE_STEPS) {
      const candidate: Message[] = [
        ...systemMsgs,
        activeUser,
        ...(droppedSummaries.length > 0
          ? [
              {
                role: "assistant" as const,
                content: `[长程任务早期步骤已压缩（共 ${droppedSummaries.length} 步）] ${droppedSummaries.slice(-18).join(" -> ")}`,
              },
            ]
          : []),
        ...tailSteps.flat(),
      ];
      if (estimateTokens(candidate) <= budget) break;
      const oldest = tailSteps.shift()!;
      droppedSummaries.push(describeCompactedStep(oldest));
    }

    const rebuilt: Message[] = [activeUser];
    if (droppedSummaries.length > 0) {
      rebuilt.push({
        role: "assistant",
        content: `[长程任务早期步骤已压缩（共 ${droppedSummaries.length} 步）] ${droppedSummaries.slice(-18).join(" -> ")}`,
      });
    }
    rebuilt.push(...tailSteps.flat());
    body = sanitizeMessageSequence(rebuilt);
  }

  return [...systemMsgs, ...body];
}
