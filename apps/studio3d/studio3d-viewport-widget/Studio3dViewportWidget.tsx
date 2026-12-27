// os.widget.Studio3dViewport — Responsive 3D viewport + inspector widget.

import { cleanup, effect, Image, signal, Text, View } from "nsh";
import { Button } from "nsh/base";
import { useEntityControl } from "../../shared/control";
import { type EmbeddedComponentProps } from "../../shared/embed";
import { createResponsive } from "../../shared/responsive";
import { createThemeStore, resolveTokens, type ThemeTokens } from "../../shared/theme";
import { createStudio3dService, LIGHTS, SCENES, SHADES } from "../studio3d-service/Studio3dService";

const INSPECTOR_ICON = `data:image/svg+xml,${encodeURIComponent(
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none">` +
    `<rect x="3" y="4.5" width="18" height="15" rx="2.5" stroke="#c8c8d0" stroke-width="1.7"/>` +
    `<line x1="15" y1="4.5" x2="15" y2="19.5" stroke="#c8c8d0" stroke-width="1.6"/>` +
    `<line x1="16.8" y1="8.8" x2="18.8" y2="8.8" stroke="#c8c8d0" stroke-width="1.5" stroke-linecap="round"/>` +
    `<line x1="16.8" y1="12" x2="18.8" y2="12" stroke="#c8c8d0" stroke-width="1.5" stroke-linecap="round"/>` +
    `</svg>`,
)}`;

interface StudioUi {
  isLight: boolean;
  bg: string;
  bar: string;
  inspector: string;
  stage: string;
  surface: string;
  control: string;
  controlHover: string;
  hoverSubtle: string;
  hairline: string;
  text: string;
  secondary: string;
  muted: string;
  accent: string;
  accentSoft: string;
  onAccent: string;
  icon: string;
}

function studioUiFromTokens(t: ThemeTokens): StudioUi {
  return {
    isLight: t["--is-light"],
    bg: t["--bg-window"],
    bar: t["--bg-titlebar"],
    inspector: t["--bg-inspector"],
    stage: t["--bg-stage"],
    surface: t["--bg-surface"],
    control: t["--bg-control"],
    controlHover: t["--bg-control-hover"],
    hoverSubtle: t["--bg-hover"],
    hairline: t["--border-hairline"],
    text: t["--text-primary"],
    secondary: t["--text-secondary"],
    muted: t["--text-muted"],
    accent: t["--color-accent"],
    accentSoft: t["--color-accent-soft"],
    onAccent: t["--text-on-accent"],
    icon: t["--color-icon"],
  };
}

const ui = signal<StudioUi>(studioUiFromTokens(resolveTokens({})));

const INSPECTOR_W = 216;
const COMPACT_INSPECTOR_H = 196;
const TOP_H = 44;
const BOTTOM_H = 46;
const STAGE_PAD = 0;

export interface Studio3dParams {
  offsetX?: number;
  offsetY?: number;
}

export function Studio3dViewportWidget(props: EmbeddedComponentProps<Studio3dParams> = {}) {
  const svc = createStudio3dService();
  const offsetX = signal(typeof props?.params?.offsetX === "number" ? props.params.offsetX : 0);
  const offsetY = signal(typeof props?.params?.offsetY === "number" ? props.params.offsetY : 0);
  const showInspector = signal(true);
  let inspectorUserToggled = false;

  const computeStageRect = () => {
    const w = vp.width();
    const h = vp.height();
    const compact = w < 720;
    const right = !compact && showInspector() ? INSPECTOR_W : 0;
    const bottomDrawer = compact && showInspector() ? COMPACT_INSPECTOR_H : 0;
    return {
      x: Math.round(offsetX() + STAGE_PAD),
      y: Math.round(offsetY() + TOP_H + STAGE_PAD),
      w: Math.max(120, Math.round(w - right - STAGE_PAD * 2)),
      h: Math.max(100, Math.round(h - TOP_H - BOTTOM_H - bottomDrawer - STAGE_PAD * 2)),
    };
  };

  const vp = createResponsive({
    defaultWidth: 820,
    defaultHeight: 520,
    onChange: (w) => {
      if (!inspectorUserToggled) {
        showInspector.set(w >= 720);
      }
      svc.syncRect(computeStageRect());
    },
  });

  const toggleInspector = () => {
    inspectorUserToggled = true;
    showInspector.set(!showInspector());
    svc.syncRect(computeStageRect(), true);
  };

  createThemeStore({
    syncBackdrop: true,
    onChange: (tok) => ui.set(studioUiFromTokens(tok)),
  });

  const ctrl = useEntityControl({
    entityId: "os.widget.Studio3dViewport",
    entityType: "widget",
    getState: () => {
      const st = svc.status();
      return {
        scene: st.scene ?? 0,
        shade: st.shade ?? 0,
        light: st.light ?? 0,
        fps: st.fps ?? 0,
        triangles: st.triangles ?? 0,
      };
    },
    controlParams: [
      { key: "setScene", description: "Select 3D mesh scene (0..3)" },
      { key: "setShade", description: "Select shading mode (0..3)" },
      { key: "setLight", description: "Select light preset (0..2)" },
      { key: "toggleSpin", description: "Toggle auto-rotation" },
      { key: "setOffset", description: "Update embedded subsurface window offset" },
    ],
    control: (action, payload) => {
      if (action === "setScene") {
        const s = typeof payload.scene === "number" ? payload.scene : typeof payload.value === "number" ? payload.value : -1;
        if (s >= 0 && s < SCENES.length) {
          void svc.actions.setScene(s);
          return { ok: true, changed: true };
        }
        return { ok: false, error: "invalid scene" };
      }
      if (action === "setShade") {
        const s = typeof payload.shade === "number" ? payload.shade : typeof payload.value === "number" ? payload.value : -1;
        if (s >= 0 && s < SHADES.length) {
          void svc.actions.setShade(s);
          return { ok: true, changed: true };
        }
        return { ok: false, error: "invalid shade" };
      }
      if (action === "setLight") {
        const l = typeof payload.light === "number" ? payload.light : typeof payload.value === "number" ? payload.value : -1;
        if (l >= 0 && l < LIGHTS.length) {
          void svc.actions.setLight(l);
          return { ok: true, changed: true };
        }
        return { ok: false, error: "invalid light" };
      }
      if (action === "toggleSpin") {
        void svc.actions.toggleSpin();
        return { ok: true, changed: true };
      }
      if (action === "setOffset") {
        if (typeof payload.x === "number") offsetX.set(payload.x);
        if (typeof payload.y === "number") offsetY.set(payload.y);
        svc.syncRect(computeStageRect(), true);
        return { ok: true, changed: true };
      }
      return { ok: false, error: `unknown action '${action}'` };
    },
  });

  effect(() => {
    const st = svc.status();
    void st.scene;
    void st.shade;
    void st.light;
    ctrl.publishState();
  });

  const bootTimer = setTimeout(() => {
    void (async () => {
      await svc.attach(computeStageRect);
      svc.syncRect(computeStageRect(), true);
    })();
    svc.startPolling();
  }, 0);

  cleanup(() => {
    clearTimeout(bootTimer);
    svc.dispose();
  });

  return (
    <View
      onLayout={vp.onLayout}
      style={{
        flex: 1,
        width: "100%",
        height: "100%",
        backgroundColor: ui().bg,
        flexDirection: vp.width() < 720 ? "column" : "row",
      }}
    >
      <View style={{ flex: 1, minWidth: 0, height: "100%", flexDirection: "column" }}>
        <View
          style={{
            height: TOP_H,
            paddingHorizontal: 14,
            backgroundColor: ui().bar,
            borderBottomWidth: 1,
            borderColor: ui().hairline,
            flexDirection: "row",
            alignItems: "center",
            justifyContent: "space-between",
          }}
        >
          {() => {
            const st = svc.status();
            const scene = SCENES[st.scene ?? 0]?.label ?? "Torus Knot";
            return (
              <View style={{ flexDirection: "row", alignItems: "center", gap: 10 }}>
                <Text style={{ fontSize: 16, fontWeight: "600", color: ui().text }}>{scene}</Text>
                <Text style={{ fontSize: 13, color: ui().secondary }}>
                  {`${st.fps ?? 0} fps · ${st.drawMs ?? 0} ms`}
                </Text>
              </View>
            );
          }}

          <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
            {() => {
              const target = svc.status().targetFps ?? 120;
              return (
                <Button
                  onPress={() => void svc.actions.cycleRefresh()}
                  hoverStyle={{ backgroundColor: ui().controlHover }}
                  style={{
                    height: 34,
                    paddingHorizontal: 10,
                    borderRadius: 6,
                    backgroundColor: ui().control,
                    alignItems: "center",
                    justifyContent: "center",
                  }}
                >
                  <Text style={{ fontSize: 13, fontWeight: "600", color: ui().text }}>
                    {target === 0 ? "MAX" : `${target} Hz`}
                  </Text>
                </Button>
              );
            }}

            {() => (
              <Button
                onPress={toggleInspector}
                hoverStyle={{ backgroundColor: ui().controlHover }}
                style={{
                  width: 34,
                  height: 32,
                  borderRadius: 6,
                  backgroundColor: showInspector() ? ui().control : "transparent",
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Image src={INSPECTOR_ICON} style={{ width: 15, height: 15, tintColor: ui().icon }} />
              </Button>
            )}
          </View>
        </View>

        <View style={{ flex: 1, backgroundColor: ui().stage }} />

        {() => {
          const narrow = vp.width() < 520;
          const btnW = narrow ? 30 : 36;
          return (
            <View
              style={{
                height: BOTTOM_H,
                paddingHorizontal: narrow ? 10 : 16,
                backgroundColor: ui().bar,
                borderTopWidth: 1,
                borderColor: ui().hairline,
                flexDirection: "row",
                alignItems: "center",
                justifyContent: "space-between",
              }}
            >
              <View style={{ flexDirection: "row", alignItems: "center", gap: narrow ? 4 : 6 }}>
                {[
                  { label: "←", dyaw: -28, dpitch: 0 },
                  { label: "→", dyaw: 28, dpitch: 0 },
                  { label: "↑", dyaw: 0, dpitch: -18 },
                  { label: "↓", dyaw: 0, dpitch: 18 },
                ].map((b) => (
                  <Button
                    key={b.label}
                    onPress={() => void svc.actions.orbit(b.dyaw, b.dpitch)}
                    hoverStyle={{ backgroundColor: ui().controlHover }}
                    style={{
                      width: btnW,
                      height: 34,
                      borderRadius: 6,
                      backgroundColor: ui().control,
                      alignItems: "center",
                      justifyContent: "center",
                    }}
                  >
                    <Text style={{ fontSize: narrow ? 13 : 15, color: ui().text }}>{b.label}</Text>
                  </Button>
                ))}

                <View style={{ width: 1, height: 16, backgroundColor: ui().hairline, marginHorizontal: narrow ? 2 : 4 }} />

                <Button
                  onPress={() => void svc.actions.adjustZoom(45)}
                  hoverStyle={{ backgroundColor: ui().controlHover }}
                  style={{
                    width: btnW,
                    height: 34,
                    borderRadius: 6,
                    backgroundColor: ui().control,
                    alignItems: "center",
                    justifyContent: "center",
                  }}
                >
                  <Text style={{ fontSize: narrow ? 14 : 16, color: ui().text }}>−</Text>
                </Button>
                <Button
                  onPress={() => void svc.actions.adjustZoom(-45)}
                  hoverStyle={{ backgroundColor: ui().controlHover }}
                  style={{
                    width: btnW,
                    height: 34,
                    borderRadius: 6,
                    backgroundColor: ui().control,
                    alignItems: "center",
                    justifyContent: "center",
                  }}
                >
                  <Text style={{ fontSize: narrow ? 14 : 16, color: ui().text }}>+</Text>
                </Button>
              </View>

              {() => {
                const spinning = svc.status().autoRotate !== false;
                return (
                  <View style={{ flexDirection: "row", alignItems: "center", gap: narrow ? 4 : 8 }}>
                    <Button
                      onPress={() => void svc.actions.toggleSpin()}
                      hoverStyle={{ backgroundColor: spinning ? ui().accent : ui().controlHover }}
                      style={{
                        height: 34,
                        paddingHorizontal: narrow ? 9 : 12,
                        borderRadius: 6,
                        backgroundColor: spinning ? ui().accent : ui().control,
                        alignItems: "center",
                        justifyContent: "center",
                      }}
                    >
                      <Text
                        style={{
                          fontSize: narrow ? 12 : 14,
                          fontWeight: "600",
                          color: spinning ? ui().onAccent : ui().text,
                        }}
                      >
                        {spinning ? "Spin" : "Paused"}
                      </Text>
                    </Button>

                    <Button
                      onPress={() => void svc.actions.reset()}
                      hoverStyle={{ backgroundColor: ui().controlHover }}
                      style={{
                        height: 34,
                        paddingHorizontal: narrow ? 8 : 10,
                        borderRadius: 6,
                        backgroundColor: "transparent",
                        alignItems: "center",
                        justifyContent: "center",
                      }}
                    >
                      <Text style={{ fontSize: narrow ? 12 : 14, color: ui().secondary }}>Reset</Text>
                    </Button>
                  </View>
                );
              }}
            </View>
          );
        }}
      </View>

      {() => {
        if (!showInspector()) return null;
        const compact = vp.width() < 720;
        const st = svc.status();
        const curScene = st.scene ?? 0;
        const curShade = st.shade ?? 0;
        const curLight = st.light ?? 0;

        if (compact) {
          return (
            <View
              style={{
                width: "100%",
                height: COMPACT_INSPECTOR_H,
                backgroundColor: ui().inspector,
                borderTopWidth: 1,
                borderColor: ui().hairline,
                paddingHorizontal: 12,
                paddingVertical: 10,
                flexDirection: "column",
                justifyContent: "space-between",
                gap: 8,
              }}
            >
              <View style={{ flexDirection: "column", gap: 4 }}>
                <Text style={{ fontSize: 11, fontWeight: "600", color: ui().muted }}>SCENE</Text>
                <View style={{ flexDirection: "row", gap: 4 }}>
                  {SCENES.map((sc) => {
                    const active = curScene === sc.id;
                    return (
                      <Button
                        key={sc.id}
                        onPress={() => void svc.actions.setScene(sc.id)}
                        style={{
                          flex: 1,
                          height: 32,
                          borderRadius: 7,
                          backgroundColor: active ? ui().accentSoft : ui().surface,
                          alignItems: "center",
                          justifyContent: "center",
                        }}
                      >
                        <Text
                          numberOfLines={1}
                          style={{
                            fontSize: 11,
                            fontWeight: active ? "600" : "400",
                            color: active ? ui().accent : ui().text,
                          }}
                        >
                          {sc.label.split(" ")[0]}
                        </Text>
                      </Button>
                    );
                  })}
                </View>
              </View>

              <View style={{ flexDirection: "column", gap: 4 }}>
                <Text style={{ fontSize: 11, fontWeight: "600", color: ui().muted }}>SHADING</Text>
                <View style={{ flexDirection: "row", gap: 4 }}>
                  {SHADES.map((sh) => {
                    const active = curShade === sh.id;
                    return (
                      <Button
                        key={sh.id}
                        onPress={() => void svc.actions.setShade(sh.id)}
                        style={{
                          flex: 1,
                          height: 30,
                          borderRadius: 7,
                          backgroundColor: active ? ui().control : ui().surface,
                          alignItems: "center",
                          justifyContent: "center",
                        }}
                      >
                        <Text
                          numberOfLines={1}
                          style={{
                            fontSize: 11,
                            fontWeight: active ? "600" : "400",
                            color: active ? ui().text : ui().secondary,
                          }}
                        >
                          {sh.label}
                        </Text>
                      </Button>
                    );
                  })}
                </View>
              </View>

              <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
                <View style={{ flex: 1, flexDirection: "row", backgroundColor: ui().surface, borderRadius: 8, padding: 2, gap: 2 }}>
                  {LIGHTS.map((lt) => {
                    const active = curLight === lt.id;
                    return (
                      <Button
                        key={lt.id}
                        onPress={() => void svc.actions.setLight(lt.id)}
                        style={{
                          flex: 1,
                          height: 28,
                          borderRadius: 6,
                          backgroundColor: active ? ui().control : "transparent",
                          alignItems: "center",
                          justifyContent: "center",
                        }}
                      >
                        <Text
                          style={{
                            fontSize: 11,
                            fontWeight: active ? "600" : "400",
                            color: active ? ui().text : ui().secondary,
                          }}
                        >
                          {lt.label}
                        </Text>
                      </Button>
                    );
                  })}
                </View>
                <Text style={{ fontSize: 11, color: ui().muted }}>
                  {`${st.g2d ? "G2D" : "CPU"} · ${st.triangles ?? 0} tris`}
                </Text>
              </View>
            </View>
          );
        }

        return (
          <View
            style={{
              width: INSPECTOR_W,
              height: "100%",
              backgroundColor: ui().inspector,
              borderLeftWidth: 1,
              borderColor: ui().hairline,
              padding: 14,
              flexDirection: "column",
              justifyContent: "space-between",
            }}
          >
            <View style={{ flexDirection: "column", gap: 18 }}>
              <View style={{ flexDirection: "column", gap: 4 }}>
                <Text style={{ fontSize: 13, fontWeight: "600", color: ui().muted, paddingHorizontal: 8, marginBottom: 4 }}>
                  SCENE
                </Text>
                {SCENES.map((sc) => {
                  const active = curScene === sc.id;
                  return (
                    <Button
                      key={sc.id}
                      onPress={() => void svc.actions.setScene(sc.id)}
                      hoverStyle={{ backgroundColor: active ? ui().accentSoft : ui().hoverSubtle }}
                      style={{
                        height: 40,
                        paddingHorizontal: 10,
                        borderRadius: 7,
                        backgroundColor: active ? ui().accentSoft : "transparent",
                        alignItems: "flex-start",
                        justifyContent: "center",
                      }}
                    >
                      <Text
                        style={{
                          fontSize: 15,
                          fontWeight: active ? "600" : "400",
                          color: active ? ui().accent : ui().text,
                        }}
                      >
                        {sc.label}
                      </Text>
                    </Button>
                  );
                })}
              </View>

              <View style={{ flexDirection: "column", gap: 6 }}>
                <Text style={{ fontSize: 13, fontWeight: "600", color: ui().muted, paddingHorizontal: 8 }}>
                  SHADING
                </Text>
                <View style={{ flexDirection: "column", gap: 4 }}>
                  {[
                    [SHADES[0], SHADES[1]],
                    [SHADES[2], SHADES[3]],
                  ].map((pair, rIdx) => (
                    <View key={rIdx} style={{ flexDirection: "row", gap: 4 }}>
                      {pair.map((sh) => {
                        const active = curShade === sh.id;
                        return (
                          <Button
                            key={sh.id}
                            onPress={() => void svc.actions.setShade(sh.id)}
                            hoverStyle={{ backgroundColor: active ? ui().controlHover : "#ffffff0d" }}
                            style={{
                              flex: 1,
                              height: 36,
                              borderRadius: 7,
                              backgroundColor: active ? ui().control : ui().surface,
                              alignItems: "center",
                              justifyContent: "center",
                            }}
                          >
                            <Text
                              style={{
                                fontSize: 14,
                                fontWeight: active ? "600" : "400",
                                color: active ? ui().text : ui().secondary,
                              }}
                            >
                              {sh.label}
                            </Text>
                          </Button>
                        );
                      })}
                    </View>
                  ))}
                </View>
              </View>

              <View style={{ flexDirection: "column", gap: 6 }}>
                <Text style={{ fontSize: 13, fontWeight: "600", color: ui().muted, paddingHorizontal: 8 }}>
                  LIGHTING
                </Text>
                <View
                  style={{
                    flexDirection: "row",
                    backgroundColor: ui().surface,
                    borderRadius: 8,
                    padding: 2,
                    gap: 2,
                  }}
                >
                  {LIGHTS.map((lt) => {
                    const active = curLight === lt.id;
                    return (
                      <Button
                        key={lt.id}
                        onPress={() => void svc.actions.setLight(lt.id)}
                        hoverStyle={{ backgroundColor: active ? ui().controlHover : "#ffffff0a" }}
                        style={{
                          flex: 1,
                          height: 34,
                          borderRadius: 6,
                          backgroundColor: active ? ui().control : "transparent",
                          alignItems: "center",
                          justifyContent: "center",
                        }}
                      >
                        <Text
                          style={{
                            fontSize: 13,
                            fontWeight: active ? "600" : "400",
                            color: active ? ui().text : ui().secondary,
                          }}
                        >
                          {lt.label}
                        </Text>
                      </Button>
                    );
                  })}
                </View>
              </View>
            </View>

            <Text style={{ fontSize: 13, color: ui().muted, paddingHorizontal: 6 }}>
              {`Desk v1.3 · ${st.g2d ? "G2D" : "CPU"} · ${st.triangles ?? 0} tris`}
            </Text>
          </View>
        );
      }}
    </View>
  );
}
