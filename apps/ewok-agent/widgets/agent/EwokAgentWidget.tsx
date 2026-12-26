// os.widget.EwokAgent — Native local EwokOS AI Agent chat widget.
// UI & interaction style intentionally mirrors apps/agent/widgets/agent/AgentWidget.tsx,
// powered locally by a slim Cordis core + /etc/desk/ewok-agent.json token config.

import { cleanup, host, Scroll, signal, Text, View } from "nsh";
import { Button, Input } from "nsh/base";
import { useEntityControl } from "../../../shared/control";
import { type EmbeddedComponentProps } from "../../../shared/embed";
import { createResponsive } from "../../../shared/responsive";
import { setupAppState } from "../../../shared/state";
import { createThemeStore } from "../../../shared/theme";
import {
  type AgentConfig,
  type ChatBubble,
  createEwokAgentRuntime,
  type EwokAgentRuntime,
  maskApiKey,
  PRIMARY_CONFIG_PATH,
  saveAgentConfig,
  toPlainReplyText,
  validateConfig,
} from "../../service/ewokAgentService";

type AgentPhase = "loading" | "ready" | "unconfigured" | "error";

interface ScrollEventPayload {
  offset?: { x?: number; y?: number };
  contentSize?: { width?: number; height?: number };
  size?: { width?: number; height?: number };
}

interface ScrollHandle {
  scrollTo?: (opts: { x?: number; y?: number; animated?: boolean }) => void;
  scrollToEnd?: (opts?: { animated?: boolean }) => void;
}

interface InputHandle {
  focus?: () => void;
}

const STICK_BOTTOM_THRESHOLD_PX = 40;

function splitParagraphs(text: string): string[] {
  const clean = text.trim();
  if (!clean) return [];
  return clean.split(/\n+/).map((line) => line.trim()).filter(Boolean);
}

export function EwokAgentWidget(props: EmbeddedComponentProps = {}) {
  const vp = createResponsive({ defaultWidth: 720, defaultHeight: 680 });
  const theme = createThemeStore({ syncBackdrop: !props.region });
  const tok = theme.tokens;

  const phase = signal<AgentPhase>("loading");
  const statusText = signal<string>("正在初始化 EwokAgent...");
  const errorText = signal<string>("");
  const agentName = signal<string>("EwokAgent");
  const modelName = signal<string>("");
  const sessionId = signal<string>("");
  const messages = signal<ChatBubble[]>([]);
  const draft = signal<string>("");
  const busy = signal<boolean>(false);
  const stickBottom = signal<boolean>(true);
  const showJumpBottom = signal<boolean>(false);

  // Optional inline config drawer (tokens are ALWAYS persisted to /etc/desk/ewok-agent.json).
  const showConfig = signal<boolean>(false);
  const cfgApiBase = signal<string>("");
  const cfgModel = signal<string>("");
  const cfgApiKey = signal<string>("");
  const cfgProxy = signal<string>("");
  const cfgKeyHint = signal<string>("");
  const cfgNotice = signal<string>("");

  let runtime: EwokAgentRuntime | null = null;
  let publishCtrlState: () => void = () => {};

  let scrollRef: ScrollHandle | null = null;
  let inputRef: InputHandle | null = null;

  let programmaticScrollUntil = 0;
  let lastScrollY = 0;
  let lastContentHeight = 0;
  let pinTimerA: any = null;
  let pinTimerB: any = null;

  const saveAppState = setupAppState<{ sessionId: string }>({
    capture: () => ({
      sessionId: sessionId(),
    }),
    restore: () => {
      // Session history is restored directly from runtime.engine.loadSession().
    },
  });

  function scrollToEndNow() {
    if (!scrollRef) return;
    programmaticScrollUntil = Date.now() + 180;
    if (typeof scrollRef.scrollToEnd === "function") {
      scrollRef.scrollToEnd({ animated: false });
    } else if (typeof scrollRef.scrollTo === "function") {
      scrollRef.scrollTo({ x: 0, y: 1_000_000, animated: false });
    }
  }

  function schedulePinToBottom(force = false) {
    if (force) {
      stickBottom.set(true);
      showJumpBottom.set(false);
    } else if (!stickBottom()) {
      return;
    }

    if (pinTimerA) clearTimeout(pinTimerA);
    if (pinTimerB) clearTimeout(pinTimerB);

    pinTimerA = setTimeout(() => {
      pinTimerA = null;
      if (force || stickBottom()) scrollToEndNow();
    }, 0);
    pinTimerB = setTimeout(() => {
      pinTimerB = null;
      if (force || stickBottom()) scrollToEndNow();
    }, 48);
  }

  function handleScroll(e: ScrollEventPayload) {
    const y = Number(e?.offset?.y ?? 0);
    const ch = Number(e?.contentSize?.height ?? 0);
    const vh = Number(e?.size?.height ?? 0);
    const maxY = Math.max(0, ch - vh);
    const distFromBottom = Math.max(0, maxY - y);

    const delta = y - lastScrollY;
    const shrunk = ch < lastContentHeight - 1;
    lastScrollY = y;
    lastContentHeight = ch;

    if (Date.now() < programmaticScrollUntil) {
      if (distFromBottom <= STICK_BOTTOM_THRESHOLD_PX) {
        showJumpBottom.set(false);
      }
      return;
    }

    if (shrunk) {
      if (maxY <= 2) showJumpBottom.set(false);
      return;
    }

    if (maxY <= STICK_BOTTOM_THRESHOLD_PX || distFromBottom <= STICK_BOTTOM_THRESHOLD_PX) {
      if (!stickBottom()) stickBottom.set(true);
      if (showJumpBottom()) showJumpBottom.set(false);
    } else if (delta < -2 || distFromBottom > STICK_BOTTOM_THRESHOLD_PX) {
      if (stickBottom()) stickBottom.set(false);
      if (!showJumpBottom()) showJumpBottom.set(true);
    }
  }

  function patchAssistantMessage(
    msgId: string,
    patch: Partial<Pick<ChatBubble, "text" | "status" | "error">>,
  ) {
    const prev = messages();
    const idx = prev.findIndex((m) => m.id === msgId);
    if (idx < 0) return;
    const next = prev.slice();
    next[idx] = { ...next[idx], ...patch };
    messages.set(next);
  }

  function syncConfigForm(cfg: AgentConfig) {
    agentName.set(cfg.name || "EwokAgent");
    modelName.set(cfg.model || "");
    cfgApiBase.set(cfg.apiBase || "");
    cfgModel.set(cfg.model || "");
    cfgProxy.set(cfg.proxy || "");
    cfgApiKey.set("");
    cfgKeyHint.set(cfg.apiKey ? `已配置 (${maskApiKey(cfg.apiKey)})，留空保持不变` : "输入 API Key / Token");
  }

  function applyConfigCheck(cfg: AgentConfig) {
    syncConfigForm(cfg);
    const check = validateConfig(cfg);
    if (check.ready) {
      phase.set("ready");
      if (!busy()) statusText.set(cfg.model ? `已就绪 · ${cfg.model}` : "已就绪");
      errorText.set("");
    } else {
      phase.set("unconfigured");
      statusText.set("未配置 API");
      errorText.set(check.reason);
    }
  }

  async function initRuntime() {
    phase.set("loading");
    statusText.set("正在加载配置...");
    errorText.set("");
    publishCtrlState();
    try {
      const rt = await createEwokAgentRuntime();
      runtime = rt;
      const snap = await rt.engine.loadSession();
      sessionId.set(rt.engine.sessionId);
      if (snap && snap.bubbles.length > 0) {
        messages.set(snap.bubbles);
        schedulePinToBottom(true);
      } else {
        messages.set([]);
      }
      applyConfigCheck(rt.engine.config);
      saveAppState();
      if (phase() === "ready") {
        inputRef?.focus?.();
      }
      publishCtrlState();
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      phase.set("error");
      statusText.set("初始化失败");
      errorText.set(msg);
      publishCtrlState();
    }
  }

  async function reloadConfigNow() {
    if (!runtime) {
      await initRuntime();
      return;
    }
    try {
      const res = await runtime.engine.reloadConfig();
      applyConfigCheck(res.config);
      cfgNotice.set("");
      publishCtrlState();
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      phase.set("error");
      statusText.set("配置加载失败");
      errorText.set(msg);
      publishCtrlState();
    }
  }

  async function handleSaveConfig() {
    if (!runtime) return;
    const existingKey = runtime.engine.config.apiKey;
    const enteredKey = cfgApiKey().trim();
    const res = await saveAgentConfig({
      apiBase: cfgApiBase().trim(),
      model: cfgModel().trim(),
      apiKey: enteredKey || existingKey,
      proxy: cfgProxy().trim(),
      stream: runtime.engine.config.stream,
    });
    if (!res.ok) {
      cfgNotice.set(res.error || "保存失败");
      return;
    }
    await reloadConfigNow();
    if (phase() === "ready") {
      showConfig.set(false);
      cfgNotice.set("");
      inputRef?.focus?.();
    } else {
      cfgNotice.set(`已保存到 ${PRIMARY_CONFIG_PATH}，但配置尚不完整`);
    }
  }

  async function startNewSession() {
    if (busy() || !runtime) return;
    const sid = await runtime.engine.resetSession();
    sessionId.set(sid);
    messages.set([]);
    errorText.set(phase() === "unconfigured" ? validateConfig(runtime.engine.config).reason : "");
    stickBottom.set(true);
    showJumpBottom.set(false);
    saveAppState();
    inputRef?.focus?.();
    publishCtrlState();
  }

  function cancelActiveTurn() {
    if (!runtime || !busy()) return;
    statusText.set("正在停止...");
    runtime.engine.cancel();
  }

  async function sendPrompt(explicitText?: string) {
    const text = (explicitText !== undefined ? explicitText : draft()).trim();
    if (!text || busy()) return;
    if (!runtime) {
      await initRuntime();
      if (!runtime) return;
    }

    // Re-validate in case the user edited /etc/desk/ewok-agent.json externally.
    if (phase() !== "ready") {
      await reloadConfigNow();
      if (phase() !== "ready") {
        showConfig.set(true);
        return;
      }
    }

    draft.set("");
    errorText.set("");
    busy.set(true);
    statusText.set("思考中...");

    const localId = `ea-${Date.now()}`;
    const assistantMsgId = `${localId}:a`;
    const nextList: ChatBubble[] = [
      ...messages(),
      { id: `${localId}:u`, role: "user", text },
      { id: assistantMsgId, role: "assistant", text: "", status: "running" },
    ];
    messages.set(nextList);
    schedulePinToBottom(true);
    inputRef?.focus?.();
    publishCtrlState();

    let rawAccum = "";
    let lastStatusPublish = 0;
    const setKeepAlive = async (active: boolean) => {
      try {
        await host.call<any>("ewok.lifecycle.setKeepAlive", { active });
      } catch {}
    };
    await setKeepAlive(true);
    try {
      const result = await runtime.engine.runTurn(text, {
        onStatus: (label) => {
          if (!busy()) return;
          statusText.set(label);
          const now = Date.now();
          if (now - lastStatusPublish >= 400) {
            lastStatusPublish = now;
            publishCtrlState();
          }
        },
        onTextDelta: (chunk) => {
          rawAccum += chunk;
          patchAssistantMessage(assistantMsgId, {
            text: toPlainReplyText(rawAccum),
            status: "running",
          });
          schedulePinToBottom(false);
        },
      });

      const finalText = result.text || toPlainReplyText(rawAccum);
      patchAssistantMessage(assistantMsgId, {
        text: finalText,
        status: result.cancelled ? "cancelled" : "done",
      });
      await runtime.engine.persistSession(messages());
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      errorText.set(msg);
      patchAssistantMessage(assistantMsgId, {
        text: toPlainReplyText(rawAccum),
        status: "error",
        error: msg,
      });
      await runtime.engine.persistSession(messages());
    } finally {
      await setKeepAlive(false);
      busy.set(false);
      const model = runtime?.engine.config.model || "";
      statusText.set(phase() === "ready" ? (model ? `已就绪 · ${model}` : "已就绪") : statusText());
      schedulePinToBottom(false);
      publishCtrlState();
    }
  }

  const ctrl = useEntityControl({
    region: props.region,
    getState: () => {
      const list = messages();
      let latestReply = "";
      for (let i = list.length - 1; i >= 0; i--) {
        if (list[i].role === "assistant" && list[i].text) {
          latestReply = list[i].text;
          break;
        }
      }
      return {
        phase: phase(),
        agentName: agentName(),
        model: modelName(),
        sessionId: sessionId(),
        busy: busy(),
        status: statusText(),
        messageCount: list.length,
        latestReply,
      };
    },
    controlParams: [
      { key: "send", description: "Send a text prompt to EwokAgent (payload.text)" },
      { key: "newSession", description: "Start a fresh EwokAgent chat session" },
      { key: "cancel", description: "Stop the currently running EwokAgent turn" },
      { key: "reloadConfig", description: "Reload /etc/desk/ewok-agent.json configuration" },
      { key: "configure", description: "Update apiBase, model, apiKey, or proxy in /etc/desk/ewok-agent.json and reload" },
    ],
    control: (action, payload) => {
      if (action === "send") {
        const text = String(payload.text ?? payload.prompt ?? payload.value ?? "").trim();
        if (!text) return { ok: false, error: "send requires non-empty payload.text" };
        if (busy()) return { ok: false, error: "agent is currently busy" };
        void sendPrompt(text);
        return { ok: true, changed: true };
      }
      if (action === "newSession") {
        if (busy()) return { ok: false, error: "cannot start new session while busy" };
        void startNewSession();
        return { ok: true, changed: true };
      }
      if (action === "cancel") {
        if (!busy()) return { ok: true, changed: false };
        cancelActiveTurn();
        return { ok: true, changed: true };
      }
      if (action === "reloadConfig") {
        void reloadConfigNow();
        return { ok: true, changed: true };
      }
      if (action === "configure") {
        if (!runtime) return { ok: false, error: "runtime not ready" };
        const cur = runtime.engine.config;
        const nextApiBase =
          typeof payload.apiBase === "string" ? payload.apiBase.trim() : cur.apiBase;
        const nextModel =
          typeof payload.model === "string" ? payload.model.trim() : cur.model;
        const nextApiKey =
          typeof payload.apiKey === "string" ? payload.apiKey.trim() : cur.apiKey;
        const nextProxy =
          typeof payload.proxy === "string" ? payload.proxy.trim() : cur.proxy;
        const nextStream =
          typeof payload.stream === "boolean" ? payload.stream : cur.stream;
        const parsedMaxIter =
          payload.maxIterations !== undefined ? Number(payload.maxIterations) : undefined;
        const parsedCtxWin =
          payload.contextWindowTokens !== undefined
            ? Number(payload.contextWindowTokens)
            : undefined;
        void (async () => {
          await saveAgentConfig({
            apiBase: nextApiBase,
            model: nextModel,
            apiKey: nextApiKey,
            proxy: nextProxy,
            stream: nextStream,
            maxIterations:
              parsedMaxIter !== undefined && Number.isFinite(parsedMaxIter)
                ? parsedMaxIter
                : undefined,
            contextWindowTokens:
              parsedCtxWin !== undefined && Number.isFinite(parsedCtxWin)
                ? parsedCtxWin
                : undefined,
          });
          await reloadConfigNow();
        })();
        return { ok: true, changed: true };
      }
      return { ok: false, error: `unsupported action '${action}'` };
    },
  });
  publishCtrlState = ctrl.publishState;

  const initTimer = setTimeout(() => {
    void initRuntime();
  }, 40);

  cleanup(() => {
    clearTimeout(initTimer);
    if (pinTimerA) clearTimeout(pinTimerA);
    if (pinTimerB) clearTimeout(pinTimerB);
    runtime?.dispose();
    runtime = null;
  });

  return (
    <View
      onLayout={(e: any) => {
        vp.onLayout(e);
        if (stickBottom()) schedulePinToBottom(false);
      }}
      style={{
        flex: 1,
        width: "100%",
        height: "100%",
        flexDirection: "column",
        backgroundColor: tok()["--bg-window"],
      }}
    >
      {/* Minimal Top Header */}
      {() => {
        const t = tok();
        const rCtrl = t["--is-pixel"] ? 0 : 7;
        const compact = vp.isCompact();
        const curPhase = phase();
        const isBusy = busy();
        const sid = sessionId();
        const dotColor =
          curPhase === "ready"
            ? isBusy
              ? t["--color-warning"]
              : t["--color-success"]
            : curPhase === "loading" || curPhase === "unconfigured"
              ? t["--color-warning"]
              : t["--color-danger"];

        return (
          <View
            style={{
              flexDirection: "row",
              alignItems: "center",
              justifyContent: "space-between",
              paddingHorizontal: compact ? 12 : 18,
              paddingVertical: 10,
              backgroundColor: t["--bg-sidebar"],
              borderBottomWidth: 1,
              borderBottomColor: t["--border-hairline"],
              gap: 10,
            }}
          >
            <View style={{ flexDirection: "row", alignItems: "center", gap: 8, flex: 1, minWidth: 0 }}>
              <View
                style={{
                  width: 9,
                  height: 9,
                  borderRadius: t["--is-pixel"] ? 0 : 5,
                  backgroundColor: dotColor,
                }}
              />
              <Text
                style={{
                  fontSize: 15,
                  fontWeight: "600",
                  color: t["--text-primary"],
                }}
              >
                {agentName()}
              </Text>
              <Text
                style={{
                  fontSize: 12,
                  color: t["--text-secondary"],
                }}
              >
                {statusText()}
              </Text>
              {sid ? (
                <Text
                  style={{
                    fontSize: 11,
                    color: t["--text-muted"],
                  }}
                >
                  #{sid.slice(0, 6)}
                </Text>
              ) : null}
            </View>

            <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
              <Button
                onPress={() => showConfig.set(!showConfig())}
                style={{
                  height: 28,
                  paddingHorizontal: 10,
                  borderRadius: rCtrl,
                  backgroundColor:
                    curPhase === "unconfigured" || showConfig()
                      ? t["--color-accent"]
                      : t["--bg-control"],
                  borderWidth: curPhase === "unconfigured" || showConfig() ? 0 : 1,
                  borderColor: t["--border-control"],
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Text
                  style={{
                    fontSize: 12,
                    fontWeight: "500",
                    color:
                      curPhase === "unconfigured" || showConfig()
                        ? t["--text-on-accent"]
                        : t["--text-primary"],
                  }}
                >
                  配置
                </Text>
              </Button>
              <Button
                onPress={() => void startNewSession()}
                style={{
                  height: 28,
                  paddingHorizontal: 10,
                  borderRadius: rCtrl,
                  backgroundColor: t["--bg-control"],
                  borderWidth: 1,
                  borderColor: t["--border-control"],
                  alignItems: "center",
                  justifyContent: "center",
                  opacity: isBusy ? 0.5 : 1,
                }}
              >
                <Text style={{ fontSize: 12, fontWeight: "500", color: t["--text-primary"] }}>
                  新会话
                </Text>
              </Button>
            </View>
          </View>
        );
      }}

      {/* Inline Config Drawer (writes to /etc/desk/ewok-agent.json, never hardcoded) */}
      {() => {
        if (!showConfig()) return null;
        const t = tok();
        const rField = t["--is-pixel"] ? 0 : 7;
        const compact = vp.isCompact();
        const fieldStyle = {
          flex: 1,
          minWidth: 0,
          height: 32,
          backgroundColor: t["--bg-field"],
          borderRadius: rField,
          borderWidth: 1,
          borderColor: t["--border-control"],
          paddingHorizontal: 10,
          color: t["--text-primary"],
          fontSize: 12,
        };
        return (
          <View
            style={{
              paddingHorizontal: compact ? 12 : 18,
              paddingVertical: 12,
              backgroundColor: t["--bg-card"],
              borderBottomWidth: 1,
              borderBottomColor: t["--border-hairline"],
              gap: 8,
            }}
          >
            <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between" }}>
              <Text style={{ fontSize: 12, fontWeight: "600", color: t["--text-primary"] }}>
                模型配置 ({PRIMARY_CONFIG_PATH})
              </Text>
              <Button
                onPress={() => void reloadConfigNow()}
                style={{
                  height: 24,
                  paddingHorizontal: 8,
                  borderRadius: rField,
                  backgroundColor: t["--bg-control"],
                  borderWidth: 1,
                  borderColor: t["--border-control"],
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Text style={{ fontSize: 11, color: t["--text-secondary"] }}>重载文件</Text>
              </Button>
            </View>

            <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
              <Text style={{ width: 64, fontSize: 12, color: t["--text-secondary"] }}>API Base</Text>
              <Input
                value={cfgApiBase()}
                onChange={({ value }: { value: string }) => cfgApiBase.set(value)}
                placeholder="https://api.deepseek.com/v1 或 http://10.0.2.2:11434/v1"
                style={fieldStyle}
              />
            </View>

            <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
              <Text style={{ width: 64, fontSize: 12, color: t["--text-secondary"] }}>Model</Text>
              <Input
                value={cfgModel()}
                onChange={({ value }: { value: string }) => cfgModel.set(value)}
                placeholder="deepseek-chat / deepseek-reasoner / gpt-4o-mini"
                style={fieldStyle}
              />
            </View>

            <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
              <Text style={{ width: 64, fontSize: 12, color: t["--text-secondary"] }}>API Key</Text>
              <Input
                value={cfgApiKey()}
                onChange={({ value }: { value: string }) => cfgApiKey.set(value)}
                placeholder={cfgKeyHint()}
                style={fieldStyle}
              />
            </View>

            <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
              <Text style={{ width: 64, fontSize: 12, color: t["--text-secondary"] }}>Proxy</Text>
              <Input
                value={cfgProxy()}
                onChange={({ value }: { value: string }) => cfgProxy.set(value)}
                placeholder="可选，例如 http://10.0.2.2:8118"
                style={fieldStyle}
              />
            </View>

            <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", marginTop: 2 }}>
              <Text style={{ fontSize: 11, color: t["--text-muted"] }}>
                {cfgNotice() || "Token 仅保存在本地配置文件中，不写入源码"}
              </Text>
              <View style={{ flexDirection: "row", gap: 8 }}>
                <Button
                  onPress={() => showConfig.set(false)}
                  style={{
                    height: 28,
                    paddingHorizontal: 10,
                    borderRadius: rField,
                    backgroundColor: t["--bg-control"],
                    borderWidth: 1,
                    borderColor: t["--border-control"],
                    alignItems: "center",
                    justifyContent: "center",
                  }}
                >
                  <Text style={{ fontSize: 12, color: t["--text-primary"] }}>收起</Text>
                </Button>
                <Button
                  onPress={() => void handleSaveConfig()}
                  style={{
                    height: 28,
                    paddingHorizontal: 12,
                    borderRadius: rField,
                    backgroundColor: t["--color-accent"],
                    alignItems: "center",
                    justifyContent: "center",
                  }}
                >
                  <Text style={{ fontSize: 12, fontWeight: "600", color: t["--text-on-accent"] }}>
                    保存配置
                  </Text>
                </Button>
              </View>
            </View>
          </View>
        );
      }}

      {/* Error Banner */}
      {() => {
        const t = tok();
        const err = errorText();
        if (!err) return null;
        const compact = vp.isCompact();
        return (
          <View
            style={{
              paddingHorizontal: compact ? 12 : 18,
              paddingVertical: 8,
              backgroundColor: t["--color-danger-soft"],
              borderBottomWidth: 1,
              borderBottomColor: t["--border-hairline"],
            }}
          >
            <Text style={{ fontSize: 12, color: t["--color-danger"] }}>{err}</Text>
          </View>
        );
      }}

      {/* Plain-Text Chat Message Stream */}
      <View style={{ flex: 1, minHeight: 0, position: "relative" }}>
        <Scroll
          ref={(r: any) => {
            scrollRef = r;
          }}
          scrollbar={true}
          onScroll={handleScroll}
          style={{ flex: 1 }}
          contentStyle={{
            paddingHorizontal: 16,
            paddingTop: 16,
            paddingBottom: 24,
            gap: 12,
          }}
        >
          {() => {
            const t = tok();
            const rBubble = t["--is-pixel"] ? 0 : 12;
            const compact = vp.isCompact();
            const msgs = messages();

            if (msgs.length === 0) {
              return (
                <View
                  style={{
                    paddingVertical: 64,
                    paddingHorizontal: 16,
                    alignItems: "center",
                    justifyContent: "center",
                    gap: 8,
                  }}
                >
                  <Text style={{ fontSize: 20, fontWeight: "700", color: t["--text-primary"] }}>
                    {agentName()}
                  </Text>
                  <Text style={{ fontSize: 13, color: t["--text-secondary"] }}>
                    输入文本消息并按回车发送，支持本地文件、命令与应用控制
                  </Text>
                  <Text style={{ fontSize: 11, color: t["--text-muted"] }}>
                    本地 Cordis 核心驱动 · 配置文件 {PRIMARY_CONFIG_PATH}
                  </Text>
                </View>
              );
            }

            return msgs.map((m) => {
              const isUser = m.role === "user";
              const lines = splitParagraphs(m.text);
              return (
                <View
                  key={m.id}
                  style={{
                    flexDirection: "row",
                    justifyContent: isUser ? "flex-end" : "flex-start",
                  }}
                >
                  <View
                    style={{
                      maxWidth: compact ? "90%" : "82%",
                      paddingHorizontal: 14,
                      paddingVertical: 10,
                      borderRadius: rBubble,
                      backgroundColor: isUser ? t["--color-accent"] : t["--bg-card"],
                      borderWidth: isUser ? 0 : 1,
                      borderColor: t["--border-hairline"],
                      gap: 6,
                    }}
                  >
                    {lines.length > 0 ? (
                      lines.map((line, idx) => (
                        <Text
                          key={String(idx)}
                          style={{
                            fontSize: 14,
                            lineHeight: 20,
                            color: isUser ? t["--text-on-accent"] : t["--text-primary"],
                          }}
                        >
                          {line}
                        </Text>
                      ))
                    ) : m.status === "running" ? (
                      <Text style={{ fontSize: 13, color: t["--text-secondary"] }}>
                        正在思考...
                      </Text>
                    ) : m.status === "cancelled" ? (
                      <Text style={{ fontSize: 13, color: t["--text-muted"] }}>
                        已停止
                      </Text>
                    ) : m.status === "error" ? (
                      <Text style={{ fontSize: 13, color: t["--color-danger"] }}>
                        {m.error || "执行失败"}
                      </Text>
                    ) : null}

                    {lines.length > 0 && m.status === "error" && m.error ? (
                      <Text style={{ fontSize: 11, color: t["--color-danger"] }}>
                        {m.error}
                      </Text>
                    ) : null}
                  </View>
                </View>
              );
            });
          }}
        </Scroll>

        {/* Floating Jump-to-Bottom Pill */}
        {() => {
          const t = tok();
          if (!showJumpBottom()) return null;
          return (
            <Button
              onPress={() => schedulePinToBottom(true)}
              style={{
                position: "absolute",
                right: 16,
                bottom: 12,
                height: 30,
                paddingHorizontal: 12,
                borderRadius: t["--is-pixel"] ? 0 : 15,
                backgroundColor: t["--bg-control"],
                borderWidth: 1,
                borderColor: t["--border-control"],
                alignItems: "center",
                justifyContent: "center",
              }}
            >
              <Text style={{ fontSize: 12, fontWeight: "600", color: t["--text-primary"] }}>
                回到底部 ↓
              </Text>
            </Button>
          );
        }}
      </View>

      {/* Bottom Text Input Bar */}
      <View
        style={{
          flexDirection: "row",
          alignItems: "center",
          gap: 8,
          paddingHorizontal: 16,
          paddingVertical: 12,
          backgroundColor: tok()["--bg-sidebar"],
          borderTopWidth: 1,
          borderTopColor: tok()["--border-hairline"],
        }}
      >
        <Input
          ref={(r: any) => {
            inputRef = r;
          }}
          value={draft()}
          onChange={({ value }: { value: string }) => draft.set(value)}
          onSubmit={({ text }: { text: string }) => {
            draft.set(text);
            void sendPrompt(text);
          }}
          placeholder={
            phase() === "ready"
              ? `给 ${agentName()} 发消息，回车发送...`
              : "请先点击右上角「配置」填写 API Token..."
          }
          style={{
            flex: 1,
            minWidth: 0,
            height: 38,
            backgroundColor: tok()["--bg-field"],
            borderRadius: tok()["--is-pixel"] ? 0 : 9,
            borderWidth: 1,
            borderColor: tok()["--border-control"],
            paddingHorizontal: 12,
            color: tok()["--text-primary"],
            fontSize: 14,
          }}
        />
        {() => {
          const t = tok();
          const rBtn = t["--is-pixel"] ? 0 : 9;
          const isBusy = busy();
          if (isBusy) {
            return (
              <Button
                onPress={() => cancelActiveTurn()}
                style={{
                  height: 38,
                  paddingHorizontal: 16,
                  borderRadius: rBtn,
                  backgroundColor: t["--color-danger"],
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Text style={{ fontSize: 13, fontWeight: "600", color: t["--text-on-accent"] }}>
                  停止
                </Text>
              </Button>
            );
          }
          return (
            <Button
              onPress={() => void sendPrompt()}
              style={{
                height: 38,
                paddingHorizontal: 18,
                borderRadius: rBtn,
                backgroundColor: t["--color-accent"],
                alignItems: "center",
                justifyContent: "center",
                opacity: phase() === "ready" && draft().trim().length > 0 ? 1 : 0.55,
              }}
            >
              <Text style={{ fontSize: 13, fontWeight: "600", color: t["--text-on-accent"] }}>
                发送
              </Text>
            </Button>
          );
        }}
      </View>
    </View>
  );
}

export default EwokAgentWidget;
