// Keyboard & Input Sources pane for System Settings.
// Mirrors macOS System Settings -> Keyboard -> Text Input -> Input Sources
// and Windows Settings -> Time & Language -> Typing / Language.

import { host, signal, Text, View } from "nsh";
import { Button, Input } from "nsh/base";
import {
  friendlyDriverName,
  type HardwareInfo,
  type Palette,
} from "../settings-service/SettingsService";
import { DEFAULT_IME_STATE, type ImeState, type InputSourceInfo } from "../../shared/ime";

export function KeyboardPane(props: {
  ui: Palette;
  hardware?: HardwareInfo;
  compact?: boolean;
  onStatus: (msg: string) => void;
}) {
  const { ui, hardware: hw, compact = false } = props;
  const catalog = signal<InputSourceInfo[]>([]);
  const state = signal<ImeState>(DEFAULT_IME_STATE);
  const testText = signal<string>("");
  const loading = signal<boolean>(true);

  const applyState = (raw: unknown) => {
    if (!raw || typeof raw !== "object") return;
    const st = raw as Partial<ImeState>;
    if (typeof st.activeId === "string" && Array.isArray(st.sources)) {
      state.set({
        ...DEFAULT_IME_STATE,
        ...st,
      } as ImeState);
    }
  };

  const refresh = () => {
    void host
      .call("ewok.ime.catalog", {})
      .then((res: unknown) => {
        const r = res as { catalog?: InputSourceInfo[]; sources?: InputSourceInfo[] } | null;
        const list = Array.isArray(r?.catalog) ? r.catalog : r?.sources;
        if (Array.isArray(list)) catalog.set(list);
      })
      .catch(() => {});
    void host
      .call("ewok.ime.state", {})
      .then((res: unknown) => {
        const r = res as { state?: unknown } | null;
        applyState(r?.state);
        loading.set(false);
      })
      .catch(() => {
        loading.set(false);
      });
  };

  refresh();
  host.on("ewok.ime.state", (payload: unknown) => applyState(payload));

  const selectSource = (src: InputSourceInfo) => {
    void host
      .call("ewok.ime.selectSource", { id: src.id })
      .then((res: unknown) => {
        const r = res as { state?: unknown } | null;
        applyState(r?.state);
        props.onStatus(`Active input source: ${src.name}`);
      })
      .catch(() => {});
  };

  const addSource = (src: InputSourceInfo) => {
    const cur = state();
    if (cur.enabledIds.includes(src.id)) return;
    const nextIds = [...cur.enabledIds, src.id];
    void host
      .call("ewok.ime.setSources", { enabledIds: nextIds, activeId: src.id })
      .then((res: unknown) => {
        const r = res as { state?: unknown } | null;
        applyState(r?.state);
        props.onStatus(`Added ${src.name}`);
      })
      .catch(() => {});
  };

  const removeSource = (src: InputSourceInfo) => {
    const cur = state();
    if (cur.enabledIds.length <= 1) return;
    const nextIds = cur.enabledIds.filter((id) => id !== src.id);
    void host
      .call("ewok.ime.setSources", { enabledIds: nextIds })
      .then((res: unknown) => {
        const r = res as { state?: unknown } | null;
        applyState(r?.state);
        props.onStatus(`Removed ${src.name}`);
      })
      .catch(() => {});
  };

  const toggleFullWidthPunct = () => {
    const next = !state().fullWidthPunct;
    void host
      .call("ewok.ime.setSources", { fullWidthPunct: next })
      .then((res: unknown) => {
        const r = res as { state?: unknown } | null;
        applyState(r?.state);
        props.onStatus(next ? "Chinese punctuation enabled" : "ASCII punctuation enabled");
      })
      .catch(() => {});
  };

  const setSoftKeyboard = (mode: "auto" | "always" | "off") => {
    void host
      .call("ewok.ime.setSources", { softKeyboardMode: mode })
      .then((res: unknown) => {
        const r = res as { state?: unknown } | null;
        applyState(r?.state);
        props.onStatus(`On-screen keyboard: ${mode}`);
      })
      .catch(() => {});
  };

  return (
    <View style={{ flexDirection: "column", gap: 18 }}>
      {/* Enabled Input Sources */}
      <View style={{ flexDirection: "column", gap: 8 }}>
        <View
          style={{
            flexDirection: "row",
            flexWrap: "wrap",
            alignItems: "center",
            justifyContent: "space-between",
            paddingHorizontal: 4,
            rowGap: 3,
            columnGap: 12,
          }}
        >
          <Text style={{ fontSize: 13, fontWeight: "600", color: ui.secondary }}>
            ENABLED INPUT SOURCES
          </Text>
          <Text style={{ fontSize: 12, color: ui.muted }}>
            {() => `${state().sources.length} active · Ctrl+Space to switch`}
          </Text>
        </View>

        <View
          style={{
            backgroundColor: ui.card,
            borderRadius: 11,
            borderWidth: 1,
            borderColor: ui.hairline,
            overflow: "hidden",
          }}
        >
          {() => {
            const st = state();
            return st.sources.map((src, idx) => {
              const active = src.id === st.activeId;
              const canRemove = st.sources.length > 1;
              return (
                <View
                  key={src.id}
                  style={{
                    minHeight: 50,
                    paddingHorizontal: compact ? 16 : 20,
                    paddingVertical: 9,
                    flexDirection: "row",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: 14,
                    backgroundColor: active ? ui.rowHover : "transparent",
                    borderBottomWidth: idx < st.sources.length - 1 ? 1 : 0,
                    borderColor: ui.hairline,
                  }}
                >
                  <Button
                    accessible={true}
                    accessibilityLabel={`Select Input Source ${src.name}`}
                    onPress={() => selectSource(src)}
                    style={{
                      flex: 1,
                      minWidth: 0,
                      flexDirection: "row",
                      alignItems: "center",
                      gap: 11,
                      backgroundColor: "transparent",
                    }}
                  >
                    <View
                      style={{
                        flexShrink: 0,
                        width: 32,
                        height: 24,
                        borderRadius: 6,
                        backgroundColor: active ? ui.accent : ui.surface,
                        alignItems: "center",
                        justifyContent: "center",
                      }}
                    >
                      <Text
                        style={{
                          fontSize: 11,
                          fontWeight: "700",
                          color: active ? ui.onAccent : ui.text,
                        }}
                      >
                        {src.shortLabel}
                      </Text>
                    </View>
                    <View style={{ flex: 1, minWidth: 0, flexDirection: "column", gap: 1 }}>
                      <View style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: 7 }}>
                        <Text style={{ fontSize: 13, fontWeight: "600", color: ui.text }}>
                          {src.name}
                        </Text>
                        <View
                          style={{
                            paddingHorizontal: 5,
                            paddingVertical: 1,
                            borderRadius: 4,
                            backgroundColor: ui.surface,
                          }}
                        >
                          <Text style={{ fontSize: 10, fontWeight: "600", color: ui.secondary }}>
                            {`${src.kind.toUpperCase()} · ${src.layout.toUpperCase()}`}
                          </Text>
                        </View>
                      </View>
                      <Text style={{ fontSize: 11, color: ui.muted }}>{src.englishName}</Text>
                    </View>
                  </Button>

                  <View style={{ flexShrink: 0, flexDirection: "row", alignItems: "center", gap: 8 }}>
                    {active ? (
                      <Text style={{ fontSize: 11, fontWeight: "600", color: ui.accent }}>
                        Active
                      </Text>
                    ) : null}
                    {canRemove ? (
                      <Button
                        accessible={true}
                        accessibilityLabel={`Remove Input Source ${src.name}`}
                        onPress={() => removeSource(src)}
                        hoverStyle={{ backgroundColor: ui.controlHover }}
                        style={{
                          height: 26,
                          paddingHorizontal: 9,
                          borderRadius: 6,
                          backgroundColor: ui.control,
                          alignItems: "center",
                          justifyContent: "center",
                        }}
                      >
                        <Text style={{ fontSize: 11, fontWeight: "600", color: ui.secondary }}>
                          Remove
                        </Text>
                      </Button>
                    ) : null}
                  </View>
                </View>
              );
            });
          }}
        </View>
      </View>

      {/* Add Input Source Catalog */}
      <View style={{ flexDirection: "column", gap: 8 }}>
        <Text style={{ fontSize: 13, fontWeight: "600", color: ui.secondary, paddingLeft: 4 }}>
          ADD INPUT SOURCE
        </Text>
        <View
          style={{
            backgroundColor: ui.card,
            borderRadius: 11,
            borderWidth: 1,
            borderColor: ui.hairline,
            overflow: "hidden",
          }}
        >
          {() => {
            const enabled = new Set(state().enabledIds);
            const avail = catalog().filter((src) => !enabled.has(src.id));
            if (loading()) {
              return (
                <View style={{ padding: 14 }}>
                  <Text style={{ fontSize: 12, color: ui.muted }}>Loading input sources…</Text>
                </View>
              );
            }
            if (avail.length === 0) {
              return (
                <View style={{ padding: 14 }}>
                  <Text style={{ fontSize: 12, color: ui.muted }}>
                    All built-in input sources are enabled.
                  </Text>
                </View>
              );
            }
            return avail.map((src, idx) => (
              <View
                key={src.id}
                style={{
                  minHeight: 48,
                  paddingHorizontal: compact ? 16 : 20,
                  paddingVertical: 9,
                  flexDirection: "row",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: 14,
                  borderBottomWidth: idx < avail.length - 1 ? 1 : 0,
                  borderColor: ui.hairline,
                }}
              >
                <View style={{ flex: 1, minWidth: 0, flexDirection: "row", alignItems: "center", gap: 11 }}>
                  <View
                    style={{
                      flexShrink: 0,
                      width: 32,
                      height: 24,
                      borderRadius: 6,
                      backgroundColor: ui.surface,
                      alignItems: "center",
                      justifyContent: "center",
                    }}
                  >
                    <Text style={{ fontSize: 11, fontWeight: "700", color: ui.secondary }}>
                      {src.shortLabel}
                    </Text>
                  </View>
                  <View style={{ flex: 1, minWidth: 0, flexDirection: "column", gap: 1 }}>
                    <Text style={{ fontSize: 13, fontWeight: "500", color: ui.text }}>
                      {`${src.name}  ·  ${src.englishName}`}
                    </Text>
                    <Text style={{ fontSize: 11, color: ui.muted }}>{src.description}</Text>
                  </View>
                </View>
                <Button
                  accessible={true}
                  accessibilityLabel={`Add Input Source ${src.name}`}
                  onPress={() => addSource(src)}
                  hoverStyle={{ backgroundColor: ui.controlHover }}
                  style={{
                    flexShrink: 0,
                    height: 27,
                    paddingHorizontal: 11,
                    borderRadius: 7,
                    backgroundColor: ui.accent,
                    alignItems: "center",
                    justifyContent: "center",
                  }}
                >
                  <Text style={{ fontSize: 11, fontWeight: "600", color: ui.onAccent }}>+ Add</Text>
                </Button>
              </View>
            ));
          }}
        </View>
      </View>

      {/* Options & Shortcuts */}
      <View style={{ flexDirection: "column", gap: 8 }}>
        <Text style={{ fontSize: 13, fontWeight: "600", color: ui.secondary, paddingLeft: 4 }}>
          TEXT INPUT OPTIONS
        </Text>
        <View
          style={{
            backgroundColor: ui.card,
            borderRadius: 11,
            borderWidth: 1,
            borderColor: ui.hairline,
            overflow: "hidden",
          }}
        >
          <View
            style={{
              minHeight: 46,
              paddingHorizontal: compact ? 16 : 20,
              paddingVertical: 10,
              flexDirection: "row",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 16,
              borderBottomWidth: 1,
              borderColor: ui.hairline,
            }}
          >
            <View style={{ flex: 1, minWidth: 0, flexDirection: "column", gap: 2 }}>
              <Text style={{ fontSize: 13, fontWeight: "500", color: ui.text }}>
                Switch Input Source Shortcut
              </Text>
              <Text style={{ fontSize: 11, color: ui.muted }}>
                Global hardware keyboard hotkey handled by deskd
              </Text>
            </View>
            <View
              style={{
                flexShrink: 0,
                paddingHorizontal: 9,
                paddingVertical: 4,
                borderRadius: 6,
                backgroundColor: ui.surface,
              }}
            >
              <Text style={{ fontSize: 12, fontWeight: "600", color: ui.text }}>Ctrl + Space</Text>
            </View>
          </View>

          <View
            style={{
              minHeight: 48,
              paddingHorizontal: compact ? 16 : 20,
              paddingVertical: 10,
              flexDirection: "row",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 16,
            }}
          >
            <View style={{ flex: 1, minWidth: 0, flexDirection: "column", gap: 2 }}>
              <Text style={{ fontSize: 13, fontWeight: "500", color: ui.text }}>
                Chinese Full-Width Punctuation
              </Text>
              <Text style={{ fontSize: 11, color: ui.muted }}>
                Convert , . ? ! ; : to ， 。 ？ ！ ； ： when Pinyin is active
              </Text>
            </View>
            <Button
              accessible={true}
              accessibilityLabel="Toggle Chinese Punctuation"
              onPress={toggleFullWidthPunct}
              style={{
                flexShrink: 0,
                width: 44,
                height: 24,
                borderRadius: 12,
                paddingHorizontal: 2,
                flexDirection: "row",
                alignItems: "center",
                justifyContent: state().fullWidthPunct ? "flex-end" : "flex-start",
                backgroundColor: state().fullWidthPunct ? ui.accent : ui.control,
              }}
            >
              <View
                style={{
                  width: 20,
                  height: 20,
                  borderRadius: 10,
                  backgroundColor: "#FFFFFF",
                }}
              />
            </Button>
          </View>

          <View
            style={{
              minHeight: 54,
              paddingHorizontal: compact ? 16 : 20,
              paddingVertical: 10,
              borderTopWidth: 1,
              borderTopColor: ui.hairline,
              flexDirection: compact ? "column" : "row",
              alignItems: compact ? "flex-start" : "center",
              justifyContent: "space-between",
              gap: compact ? 8 : 16,
            }}
          >
            <View style={{ flex: compact ? undefined : 1, minWidth: 0, flexDirection: "column", gap: 2 }}>
              <Text style={{ fontSize: 13, fontWeight: "500", color: ui.text }}>
                On-Screen Soft Keyboard
              </Text>
              <Text style={{ fontSize: 11, color: ui.muted }}>
                {state().hwKeyboardActive
                  ? "External keyboard active · Auto hides on-screen keyboard"
                  : "Auto-show when focusing text inputs without an external keyboard"}
              </Text>
            </View>
            <View
              style={{
                flexDirection: "row",
                gap: 4,
                padding: 3,
                borderRadius: 8,
                backgroundColor: ui.control,
              }}
            >
              {(["auto", "always", "off"] as const).map((m) => {
                const active = state().softKeyboardMode === m;
                const label = m === "auto" ? "Auto" : m === "always" ? "Always" : "Off";
                return (
                  <Button
                    accessible={true}
                    accessibilityLabel={`Soft Keyboard ${label}`}
                    onPress={() => setSoftKeyboard(m)}
                    style={{
                      height: 24,
                      paddingHorizontal: 10,
                      borderRadius: 6,
                      backgroundColor: active ? ui.accent : "transparent",
                      alignItems: "center",
                      justifyContent: "center",
                    }}
                  >
                    <Text
                      style={{
                        fontSize: 11,
                        fontWeight: active ? "600" : "500",
                        color: active ? "#FFFFFF" : ui.text,
                      }}
                    >
                      {label}
                    </Text>
                  </Button>
                );
              })}
            </View>
          </View>
        </View>
      </View>

      {/* Live Typing Sandbox */}
      <View style={{ flexDirection: "column", gap: 8 }}>
        <Text style={{ fontSize: 13, fontWeight: "600", color: ui.secondary, paddingLeft: 4 }}>
          TEST INPUT SANDBOX (HARDWARE & VIRTUAL KEYBOARD)
        </Text>
        <View
          style={{
            backgroundColor: ui.card,
            borderRadius: 11,
            borderWidth: 1,
            borderColor: ui.hairline,
            padding: 12,
            flexDirection: "column",
            gap: 8,
          }}
        >
          <Input
            accessible={true}
            accessibilityLabel="Keyboard Test Input"
            value={testText()}
            onChange={({ value }: { value: string }) => testText.set(value)}
            placeholder="Click here and press Ctrl+Space to type 中文 / 日本語 / 한국어 / Français…"
            style={{
              height: 38,
              borderRadius: 8,
              paddingHorizontal: 12,
              backgroundColor: ui.surface,
              borderWidth: 1,
              borderColor: ui.hairline,
              color: ui.text,
              fontSize: 14,
            }}
          />
          <Text style={{ fontSize: 11, color: ui.muted }}>
            Works identically with physical USB/Bluetooth/VirtIO keyboards and the on-screen Virtual Keyboard.
          </Text>
        </View>
      </View>

      {/* Live Input Hardware Devices */}
      {hw?.devices ? (
        <View style={{ flexDirection: "column", gap: 8 }}>
          <Text style={{ fontSize: 13, fontWeight: "600", color: ui.secondary, paddingLeft: 4 }}>
            INPUT HARDWARE DEVICES
          </Text>
          <View
            style={{
              backgroundColor: ui.card,
              borderRadius: 11,
              borderWidth: 1,
              borderColor: ui.hairline,
              overflow: "hidden",
            }}
          >
            {[
              { label: "USB / Primary Keyboard", node: hw.devices.keyb0, fallbackPath: "/dev/keyb0" },
              { label: "Bluetooth Keyboard", node: hw.devices.keyb1, fallbackPath: "/dev/keyb1" },
              { label: "Mouse / Pointer", node: hw.devices.mouse0, fallbackPath: "/dev/mouse0" },
              { label: "Bluetooth Mouse", node: hw.devices.mouse1, fallbackPath: "/dev/mouse1" },
              { label: "Touchscreen", node: hw.devices.touch0, fallbackPath: "/dev/touch0" },
              { label: "USB HID Host", node: hw.devices.hid0, fallbackPath: "/dev/hid0" },
              { label: "Virtual Keyboard", node: hw.devices.vkeyb, fallbackPath: "/dev/vkeyb" },
            ].map((item, idx, arr) => {
              const present = Boolean(item.node?.present);
              const valText = present ? friendlyDriverName(item.node?.driver, "Active") : "Not Mounted";
              const stack = compact && valText.length > 16;
              return (
                <View
                  key={item.label}
                  style={{
                    minHeight: stack ? 56 : 48,
                    paddingHorizontal: compact ? 16 : 20,
                    paddingVertical: 10,
                    flexDirection: stack ? "column" : "row",
                    alignItems: stack ? "flex-start" : "center",
                    justifyContent: stack ? "center" : "space-between",
                    borderBottomWidth: idx < arr.length - 1 ? 1 : 0,
                    borderColor: ui.hairline,
                    gap: stack ? 4 : compact ? 14 : 20,
                  }}
                >
                  <View style={{ flex: stack ? undefined : 1, minWidth: 0, gap: 2 }}>
                    <Text
                      style={{
                        fontSize: 13,
                        fontWeight: "500",
                        color: ui.text,
                        numberOfLines: 1,
                        textOverflow: "ellipsis",
                      }}
                    >
                      {item.label}
                    </Text>
                    <Text
                      style={{
                        fontSize: 11,
                        color: ui.muted,
                        numberOfLines: 1,
                        textOverflow: "ellipsis",
                      }}
                    >
                      {item.node?.driver ? `${item.node.path} · ${item.node.driver}` : item.fallbackPath}
                    </Text>
                  </View>
                  <Text
                    style={{
                      fontSize: 12,
                      lineHeight: 17,
                      fontWeight: "600",
                      color: present ? "#30d158" : ui.muted,
                      textAlign: stack ? "left" : "right",
                      flexShrink: 1,
                      minWidth: 0,
                      maxWidth: stack ? "100%" : "52%",
                    }}
                  >
                    {valText}
                  </Text>
                </View>
              );
            })}
          </View>
        </View>
      ) : null}
    </View>
  );
}
