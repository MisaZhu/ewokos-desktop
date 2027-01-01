// os.widget.Matrix3dViewport — Responsive 3D Volumetric Matrix Digital Rain + Optical DoF Inspector.

import { cleanup, effect, signal, Text, View } from "nsh";
import { Button } from "nsh/base";
import { useEntityControl } from "../../shared/control";
import { type EmbeddedComponentProps } from "../../shared/embed";
import { createResponsive } from "../../shared/responsive";
import {
  CAM_MODES,
  createMatrix3dService,
  DENSITY_PRESETS,
  DOF_PRESETS,
  FOCUS_PRESETS,
  PALETTES,
  SPEED_PRESETS,
} from "../matrix3d-service/Matrix3dService";

const INSPECTOR_W = 244;
const COMPACT_INSPECTOR_H = 220;
const TOP_H = 44;
const BOTTOM_H = 46;

const HUD = {
  bg: "#020805",
  bar: "#041009",
  inspector: "#030c07",
  stage: "#010502",
  control: "#0a1f13",
  controlHover: "#113320",
  hairline: "#10301e",
  text: "#d8ffe6",
  secondary: "#7ec89b",
  muted: "#4a8262",
  onAccent: "#021208",
} as const;

export interface Matrix3dParams {
  offsetX?: number;
  offsetY?: number;
}

export function Matrix3dViewportWidget(props: EmbeddedComponentProps<Matrix3dParams> = {}) {
  const svc = createMatrix3dService();
  const offsetX = signal(typeof props?.params?.offsetX === "number" ? props.params.offsetX : 0);
  const offsetY = signal(typeof props?.params?.offsetY === "number" ? props.params.offsetY : 0);
  const showInspector = signal(true);
  let inspectorUserToggled = false;

  const computeStageRect = () => {
    const w = vp.width();
    const h = vp.height();
    const compact = w < 760;
    const right = !compact && showInspector() ? INSPECTOR_W : 0;
    const bottomDrawer = compact && showInspector() ? COMPACT_INSPECTOR_H : 0;
    return {
      x: Math.round(offsetX()),
      y: Math.round(offsetY() + TOP_H),
      w: Math.max(160, Math.round(w - right)),
      h: Math.max(120, Math.round(h - TOP_H - BOTTOM_H - bottomDrawer)),
    };
  };

  const vp = createResponsive({
    defaultWidth: 960,
    defaultHeight: 600,
    onChange: (w) => {
      if (!inspectorUserToggled) {
        showInspector.set(w >= 760);
      }
      svc.syncRect(computeStageRect());
    },
  });

  const toggleInspector = () => {
    inspectorUserToggled = true;
    showInspector.set(!showInspector());
    svc.syncRect(computeStageRect(), true);
  };

  const currentPalette = () => PALETTES[svc.status().matrixPalette ?? 0] ?? PALETTES[0];

  const ctrl = useEntityControl({
    entityId: "os.widget.Matrix3dViewport",
    entityType: "widget",
    getState: () => {
      const st = svc.status();
      return {
        matrixCam: st.matrixCam ?? 0,
        matrixPalette: st.matrixPalette ?? 0,
        focusZ: st.focusZ ?? 6.2,
        dof: st.dof ?? 1.25,
        rainSpeed: st.rainSpeed ?? 1.0,
        streams: st.streams ?? 148,
        fps: st.fps ?? 0,
      };
    },
    controlParams: [
      { key: "setCamMode", description: "Switch 3D camera mode (0..3)" },
      { key: "setPalette", description: "Switch phosphor palette (0..2)" },
      { key: "setFocus", description: "Set optical Depth-of-Field focal distance (2.0..20.0)" },
      { key: "setDof", description: "Set optical Depth-of-Field aperture strength (0.0..2.5)" },
      { key: "setSpeed", description: "Set rain fall speed (0.1..3.0)" },
      { key: "setDensity", description: "Set active 3D stream count (40..180)" },
      { key: "toggleFreeze", description: "Freeze or resume streams" },
      { key: "setOffset", description: "Update embedded subsurface window offset" },
    ],
    control: (action, payload) => {
      const num = (k: string) =>
        typeof payload[k] === "number" ? (payload[k] as number) : typeof payload.value === "number" ? (payload.value as number) : NaN;
      if (action === "setCamMode") {
        const c = num("mode");
        if (c >= 0 && c <= 3) {
          void svc.actions.setCamMode(c);
          return { ok: true, changed: true };
        }
        return { ok: false, error: "invalid camera mode" };
      }
      if (action === "setPalette") {
        const p = num("palette");
        if (p >= 0 && p <= 2) {
          void svc.actions.setPalette(p);
          return { ok: true, changed: true };
        }
        return { ok: false, error: "invalid palette" };
      }
      if (action === "setFocus") {
        const f = num("focusZ");
        if (!Number.isNaN(f)) {
          void svc.actions.setFocus(f);
          return { ok: true, changed: true };
        }
        return { ok: false, error: "invalid focusZ" };
      }
      if (action === "setDof") {
        const d = num("dof");
        if (!Number.isNaN(d)) {
          void svc.actions.setDof(d);
          return { ok: true, changed: true };
        }
        return { ok: false, error: "invalid dof" };
      }
      if (action === "setSpeed") {
        const s = num("speed");
        if (!Number.isNaN(s)) {
          void svc.actions.setSpeed(s);
          return { ok: true, changed: true };
        }
        return { ok: false, error: "invalid speed" };
      }
      if (action === "setDensity") {
        const d = num("streams");
        if (!Number.isNaN(d)) {
          void svc.actions.setDensity(d);
          return { ok: true, changed: true };
        }
        return { ok: false, error: "invalid density" };
      }
      if (action === "toggleFreeze") {
        void svc.actions.toggleFreeze();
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
    void st.matrixCam;
    void st.matrixPalette;
    void st.focusZ;
    void st.dof;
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
        backgroundColor: HUD.bg,
        flexDirection: vp.width() < 760 ? "column" : "row",
      }}
    >
      {/* Main 3D Stage Column */}
      <View style={{ flex: 1, minWidth: 0, height: "100%", flexDirection: "column" }}>
        {/* Top Cyber HUD Bar */}
        <View
          style={{
            height: TOP_H,
            paddingHorizontal: 14,
            backgroundColor: HUD.bar,
            borderBottomWidth: 1,
            borderColor: HUD.hairline,
            flexDirection: "row",
            alignItems: "center",
            justifyContent: "space-between",
          }}
        >
          {() => {
            const st = svc.status();
            const pal = currentPalette();
            const cam = CAM_MODES[st.matrixCam ?? 0] ?? CAM_MODES[0];
            return (
              <View style={{ flexDirection: "row", alignItems: "center", gap: 10 }}>
                <Text style={{ fontSize: 15, fontWeight: "700", color: pal.accent }}>
                  {"MATRIX 3D"}
                </Text>
                <Text style={{ fontSize: 13, color: HUD.text }}>{cam.label}</Text>
                <Text style={{ fontSize: 12, color: HUD.secondary }}>
                  {`${st.fps ?? 0} fps · ${st.drawMs ?? 0}ms · 焦距 ${(st.focusZ ?? 6.2).toFixed(1)}m · ${st.streams ?? 148} 柱`}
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
                  hoverStyle={{ backgroundColor: HUD.controlHover }}
                  style={{
                    height: 30,
                    paddingHorizontal: 10,
                    borderRadius: 6,
                    backgroundColor: HUD.control,
                    alignItems: "center",
                    justifyContent: "center",
                  }}
                >
                  <Text style={{ fontSize: 12, color: HUD.text }}>
                    {target === 0 ? "MAX FPS" : `${target} Hz`}
                  </Text>
                </Button>
              );
            }}

            {() => (
              <Button
                onPress={toggleInspector}
                hoverStyle={{ backgroundColor: HUD.controlHover }}
                style={{
                  height: 30,
                  paddingHorizontal: 10,
                  borderRadius: 6,
                  backgroundColor: showInspector() ? currentPalette().soft : HUD.control,
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Text style={{ fontSize: 12, color: showInspector() ? currentPalette().accent : HUD.text }}>
                  {showInspector() ? "收起面板" : "景深控制"}
                </Text>
              </Button>
            )}
          </View>
        </View>

        {/* Transparent Sokol 3D Subsurface Stage */}
        <View style={{ flex: 1, backgroundColor: HUD.stage }} />

        {/* Bottom Interactive Camera & Focus Control Bar */}
        {() => {
          const st = svc.status();
          const pal = currentPalette();
          const narrow = vp.width() < 560;
          const btnW = narrow ? 30 : 34;
          return (
            <View
              style={{
                height: BOTTOM_H,
                paddingHorizontal: narrow ? 10 : 14,
                backgroundColor: HUD.bar,
                borderTopWidth: 1,
                borderColor: HUD.hairline,
                flexDirection: "row",
                alignItems: "center",
                justifyContent: "space-between",
              }}
            >
              <View style={{ flexDirection: "row", alignItems: "center", gap: narrow ? 4 : 6 }}>
                {[
                  { label: "←", dx: -36, dy: 0 },
                  { label: "→", dx: 36, dy: 0 },
                  { label: "↑", dx: 0, dy: -24 },
                  { label: "↓", dx: 0, dy: 24 },
                ].map((b) => (
                  <Button
                    key={b.label}
                    onPress={() => void svc.actions.orbit(b.dx, b.dy)}
                    hoverStyle={{ backgroundColor: HUD.controlHover }}
                    style={{
                      width: btnW,
                      height: 32,
                      borderRadius: 6,
                      backgroundColor: HUD.control,
                      alignItems: "center",
                      justifyContent: "center",
                    }}
                  >
                    <Text style={{ fontSize: 14, color: HUD.text }}>{b.label}</Text>
                  </Button>
                ))}

                <View style={{ width: 1, height: 16, backgroundColor: HUD.hairline, marginHorizontal: 4 }} />

                <Button
                  onPress={() => void svc.actions.adjustFocus(-1.2)}
                  hoverStyle={{ backgroundColor: HUD.controlHover }}
                  style={{
                    height: 32,
                    paddingHorizontal: 10,
                    borderRadius: 6,
                    backgroundColor: HUD.control,
                    alignItems: "center",
                    justifyContent: "center",
                  }}
                >
                  <Text style={{ fontSize: 12, color: HUD.text }}>{"焦距 -"}</Text>
                </Button>
                <Button
                  onPress={() => void svc.actions.adjustFocus(1.2)}
                  hoverStyle={{ backgroundColor: HUD.controlHover }}
                  style={{
                    height: 32,
                    paddingHorizontal: 10,
                    borderRadius: 6,
                    backgroundColor: HUD.control,
                    alignItems: "center",
                    justifyContent: "center",
                  }}
                >
                  <Text style={{ fontSize: 12, color: HUD.text }}>{"焦距 +"}</Text>
                </Button>
              </View>

              <View style={{ flexDirection: "row", alignItems: "center", gap: 6 }}>
                <Button
                  onPress={() => void svc.actions.toggleFreeze()}
                  hoverStyle={{ backgroundColor: HUD.controlHover }}
                  style={{
                    height: 32,
                    paddingHorizontal: 12,
                    borderRadius: 6,
                    backgroundColor: st.frozen ? pal.soft : HUD.control,
                    alignItems: "center",
                    justifyContent: "center",
                  }}
                >
                  <Text style={{ fontSize: 12, color: st.frozen ? pal.accent : HUD.text }}>
                    {st.frozen ? "已定格" : "时间定格"}
                  </Text>
                </Button>

                <Button
                  onPress={() => void svc.actions.reset()}
                  hoverStyle={{ backgroundColor: HUD.controlHover }}
                  style={{
                    height: 32,
                    paddingHorizontal: 12,
                    borderRadius: 6,
                    backgroundColor: HUD.control,
                    alignItems: "center",
                    justifyContent: "center",
                  }}
                >
                  <Text style={{ fontSize: 12, color: HUD.text }}>{"重置"}</Text>
                </Button>
              </View>
            </View>
          );
        }}
      </View>

      {/* Collapsible 3D Layering & Optical Depth-of-Field Inspector */}
      {() => {
        if (!showInspector()) return null;
        const st = svc.status();
        const pal = currentPalette();
        const compact = vp.width() < 760;

        return (
          <View
            style={{
              width: compact ? "100%" : INSPECTOR_W,
              height: compact ? COMPACT_INSPECTOR_H : "100%",
              backgroundColor: HUD.inspector,
              borderLeftWidth: compact ? 0 : 1,
              borderTopWidth: compact ? 1 : 0,
              borderColor: HUD.hairline,
              paddingHorizontal: 14,
              paddingVertical: 12,
              gap: 12,
              flexDirection: "column",
            }}
          >
            {/* Camera Mode */}
            <View style={{ gap: 6 }}>
              <Text style={{ fontSize: 11, fontWeight: "600", color: HUD.muted }}>{"3D 运镜模式"}</Text>
              <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6 }}>
                {CAM_MODES.map((m) => {
                  const active = (st.matrixCam ?? 0) === m.id;
                  return (
                    <Button
                      key={m.id}
                      onPress={() => void svc.actions.setCamMode(m.id)}
                      hoverStyle={{ backgroundColor: active ? pal.soft : HUD.controlHover }}
                      style={{
                        width: 102,
                        height: 30,
                        borderRadius: 6,
                        backgroundColor: active ? pal.soft : HUD.control,
                        alignItems: "center",
                        justifyContent: "center",
                      }}
                    >
                      <Text style={{ fontSize: 12, color: active ? pal.accent : HUD.text }}>
                        {m.label}
                      </Text>
                    </Button>
                  );
                })}
              </View>
            </View>

            {/* Focus Plane (景深焦距) */}
            <View style={{ gap: 6 }}>
              <Text style={{ fontSize: 11, fontWeight: "600", color: HUD.muted }}>
                {`景深焦平面 · ${(st.focusZ ?? 6.2).toFixed(1)}m`}
              </Text>
              <View style={{ flexDirection: "row", gap: 6 }}>
                {FOCUS_PRESETS.map((p) => {
                  const active = Math.abs((st.focusZ ?? 6.2) - p.value) < 1.3;
                  return (
                    <Button
                      key={p.label}
                      onPress={() => void svc.actions.setFocus(p.value)}
                      hoverStyle={{ backgroundColor: active ? pal.soft : HUD.controlHover }}
                      style={{
                        flex: 1,
                        height: 28,
                        borderRadius: 6,
                        backgroundColor: active ? pal.soft : HUD.control,
                        alignItems: "center",
                        justifyContent: "center",
                      }}
                    >
                      <Text style={{ fontSize: 12, color: active ? pal.accent : HUD.text }}>
                        {p.label}
                      </Text>
                    </Button>
                  );
                })}
              </View>
            </View>

            {/* Optical DoF Aperture (光圈虚化) */}
            <View style={{ gap: 6 }}>
              <Text style={{ fontSize: 11, fontWeight: "600", color: HUD.muted }}>
                {`光学景深虚化 · ${Math.round((st.dof ?? 1.25) * 100)}%`}
              </Text>
              <View style={{ flexDirection: "row", gap: 5 }}>
                {DOF_PRESETS.map((d) => {
                  const active = Math.abs((st.dof ?? 1.25) - d.value) < 0.28;
                  return (
                    <Button
                      key={d.label}
                      onPress={() => void svc.actions.setDof(d.value)}
                      hoverStyle={{ backgroundColor: active ? pal.soft : HUD.controlHover }}
                      style={{
                        flex: 1,
                        height: 28,
                        borderRadius: 6,
                        backgroundColor: active ? pal.soft : HUD.control,
                        alignItems: "center",
                        justifyContent: "center",
                      }}
                    >
                      <Text style={{ fontSize: 11, color: active ? pal.accent : HUD.text }}>
                        {d.label}
                      </Text>
                    </Button>
                  );
                })}
              </View>
            </View>

            {/* Color Palette */}
            <View style={{ gap: 6 }}>
              <Text style={{ fontSize: 11, fontWeight: "600", color: HUD.muted }}>{"荧光色彩"}</Text>
              <View style={{ flexDirection: "row", gap: 6 }}>
                {PALETTES.map((p) => {
                  const active = (st.matrixPalette ?? 0) === p.id;
                  return (
                    <Button
                      key={p.id}
                      onPress={() => void svc.actions.setPalette(p.id)}
                      hoverStyle={{ backgroundColor: active ? p.soft : HUD.controlHover }}
                      style={{
                        flex: 1,
                        height: 28,
                        borderRadius: 6,
                        backgroundColor: active ? p.soft : HUD.control,
                        alignItems: "center",
                        justifyContent: "center",
                      }}
                    >
                      <Text style={{ fontSize: 12, color: active ? p.accent : HUD.text }}>
                        {p.label}
                      </Text>
                    </Button>
                  );
                })}
              </View>
            </View>

            {/* Rain Speed & Layer Density */}
            <View style={{ gap: 6 }}>
              <Text style={{ fontSize: 11, fontWeight: "600", color: HUD.muted }}>{"下落速度"}</Text>
              <View style={{ flexDirection: "row", gap: 5 }}>
                {SPEED_PRESETS.map((sp) => {
                  const active = Math.abs((st.rainSpeed ?? 1.0) - sp.value) < 0.25;
                  return (
                    <Button
                      key={sp.label}
                      onPress={() => void svc.actions.setSpeed(sp.value)}
                      hoverStyle={{ backgroundColor: active ? pal.soft : HUD.controlHover }}
                      style={{
                        flex: 1,
                        height: 26,
                        borderRadius: 6,
                        backgroundColor: active ? pal.soft : HUD.control,
                        alignItems: "center",
                        justifyContent: "center",
                      }}
                    >
                      <Text style={{ fontSize: 11, color: active ? pal.accent : HUD.text }}>
                        {sp.label}
                      </Text>
                    </Button>
                  );
                })}
              </View>
            </View>

            <View style={{ gap: 6 }}>
              <Text style={{ fontSize: 11, fontWeight: "600", color: HUD.muted }}>{"空间层次密度"}</Text>
              <View style={{ flexDirection: "row", gap: 6 }}>
                {DENSITY_PRESETS.map((dn) => {
                  const active = Math.abs((st.streams ?? 148) - dn.value) < 28;
                  return (
                    <Button
                      key={dn.label}
                      onPress={() => void svc.actions.setDensity(dn.value)}
                      hoverStyle={{ backgroundColor: active ? pal.soft : HUD.controlHover }}
                      style={{
                        flex: 1,
                        height: 26,
                        borderRadius: 6,
                        backgroundColor: active ? pal.soft : HUD.control,
                        alignItems: "center",
                        justifyContent: "center",
                      }}
                    >
                      <Text style={{ fontSize: 12, color: active ? pal.accent : HUD.text }}>
                        {dn.label}
                      </Text>
                    </Button>
                  );
                })}
              </View>
            </View>

            {/* Perspective Grid Toggle & Engine Telemetry */}
            <View style={{ marginTop: 4, gap: 6 }}>
              <Button
                onPress={() => void svc.actions.toggleGrid()}
                hoverStyle={{ backgroundColor: HUD.controlHover }}
                style={{
                  height: 28,
                  borderRadius: 6,
                  backgroundColor: st.grid ? pal.soft : HUD.control,
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                  <Text style={{ fontSize: 12, color: st.grid ? pal.accent : HUD.text }}>
                    {st.grid ? "CRT 扫描线：开" : "CRT 扫描线：关"}
                  </Text>
              </Button>
              <Text style={{ fontSize: 11, color: HUD.muted }}>
                {`后端：${st.backend ?? "Sokol 3D"} · ${st.drawCalls ?? 0} 层柱`}
              </Text>
            </View>
          </View>
        );
      }}
    </View>
  );
}
