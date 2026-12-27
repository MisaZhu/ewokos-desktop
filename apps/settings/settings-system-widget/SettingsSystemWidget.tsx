import { Image, Text, View } from "nsh";
import { Button, Slider } from "nsh/base";
import { EWOK_LOGO } from "../../shared/icons";
import {
  type AudioInfo,
  type DisplayInfo,
  type FontsConfig,
  formatBytes,
  formatUptime,
  friendlyDriverName,
  type GpuInfo,
  type HardwareInfo,
  type Palette,
  RESOLUTION_PRESETS,
} from "../settings-service/SettingsService";

function InfoRow(props: {
  ui: Palette;
  label: string;
  subtitle?: string;
  value: string;
  valueColor?: string;
  compact?: boolean;
  last?: boolean;
}) {
  const { ui, label, subtitle, value, valueColor, compact = false, last = false } = props;
  // On compact screens, stack long values neatly under the label/subtitle so the
  // left label is never crushed into narrow vertical columns and the right value
  // never clips past the card border.
  const stack = compact && value.length > 16;
  return (
    <View
      style={{
        minHeight: stack ? 58 : subtitle ? 54 : 46,
        paddingHorizontal: compact ? 16 : 20,
        paddingVertical: 11,
        flexDirection: stack ? "column" : "row",
        alignItems: stack ? "flex-start" : "center",
        justifyContent: stack ? "center" : "space-between",
        borderBottomWidth: last ? 0 : 1,
        borderColor: ui.hairline,
        gap: stack ? 5 : compact ? 16 : 24,
      }}
    >
      <View style={{ flex: stack ? undefined : 1, minWidth: 0, gap: 2 }}>
        <Text
          style={{
            fontSize: 14,
            fontWeight: "500",
            color: ui.text,
            numberOfLines: 1,
            textOverflow: "ellipsis",
          }}
        >
          {label}
        </Text>
        {subtitle ? (
          <Text
            style={{
              fontSize: 12,
              lineHeight: 16,
              color: ui.secondary,
              numberOfLines: stack ? 2 : 1,
              textOverflow: "ellipsis",
            }}
          >
            {subtitle}
          </Text>
        ) : null}
      </View>
      <Text
        style={{
          fontSize: 13,
          lineHeight: 18,
          fontWeight: valueColor ? "600" : "500",
          color: valueColor ?? ui.secondary,
          textAlign: stack ? "left" : "right",
          flexShrink: 1,
          minWidth: 0,
          maxWidth: stack ? "100%" : "56%",
        }}
      >
        {value}
      </Text>
    </View>
  );
}

export function DisplayPane(props: {
  ui: Palette;
  display: DisplayInfo;
  gpu: GpuInfo;
  hardware?: HardwareInfo;
  fonts: FontsConfig;
  switchingRes: string | null;
  compact?: boolean;
  onSelectResolution: (width: number, height: number) => void;
  onSelectFont: (name: string) => void;
}) {
  return () => {
    const { ui, display: d, gpu: g, hardware: hw, fonts: fc, compact = false } = props;
  const curW = d.physicalWidth ?? d.width ?? 2752;
  const curH = d.physicalHeight ?? d.height ?? 2064;
  const logicalW = d.width ?? curW;
  const logicalH = d.height ?? curH;
  const curScale = d.scale ?? 1;
  const families =
    fc.families && fc.families.length > 0
      ? fc.families
      : [
          { name: "sarasa-mono-sc", label: "Sarasa Mono SC", file: "/usr/system/fonts/SarasaMonoSC-Regular.ttf" },
          { name: "system-cn", label: "EwokOS System CN", file: "/usr/system/fonts/system-cn.ttf" },
          { name: "Hack-Regular", label: "Hack", file: "/usr/system/fonts/Hack-Regular.ttf" },
        ];
  const activeFont = fc.default ?? "sarasa-mono-sc";

  const dispDev = hw?.devices?.disp0;
  const g2dDev = hw?.devices?.g2d0;
  const clocks = hw?.board?.clocksMHz ?? {};
  const v3dMHz = clocks.v3d ?? (g.clockMHz && g.clockMHz > 0 ? g.clockMHz : 0);
  const h264MHz = clocks.h264 ?? 0;
  const gpuMemBytes = hw?.board?.gpuMemBytes ?? 0;
  const g2dActive = Boolean(g.g2dAvailable || g.g2dAccel);

  const gpuCapsList: string[] = [];
  if (g.swapchainSupported) gpuCapsList.push("Swapchain");
  if (g.subsurfaceSupported) gpuCapsList.push("Subsurface");
  if (g.backdropBlurSupported) gpuCapsList.push("Backdrop Blur");
  if (g.transformSupported) gpuCapsList.push("Transform");
  const gpuEngineLabel = v3dMHz > 0
    ? `VideoCore V3D @ ${v3dMHz} MHz${gpuMemBytes > 0 ? ` · ${formatBytes(gpuMemBytes)}` : ""}`
    : g2dActive
      ? `G2D Hardware${g.gpuVersion ? ` v${g.gpuVersion}` : ""}`
      : "CPU Software Compositor (NEON)";

  const isConstrainedPi =
    Boolean(hw?.machine && /pi2w|zero/i.test(hw.machine)) ||
    Boolean(hw?.boardModel && /zero\s*2/i.test(hw.boardModel)) ||
    ((hw?.mem?.totalBytes ?? 0) > 0 && (hw?.mem?.totalBytes ?? 0) <= 600 * 1024 * 1024);
  const visiblePresets = isConstrainedPi
    ? RESOLUTION_PRESETS.filter(
        (p) =>
          Math.max(p.width, p.height) <= 1280 &&
          Math.min(p.width, p.height) <= 800 &&
          p.width * p.height <= 1280 * 800,
      )
    : RESOLUTION_PRESETS;

  return (
    <View style={{ flexDirection: "column", gap: 18 }}>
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
            RESOLUTION (LIVE SWITCH · /etc/display.json)
          </Text>
          <Text style={{ fontSize: 12, color: ui.muted }}>
            {curScale !== 1
              ? `${curW} × ${curH} · ${logicalW} × ${logicalH} pt @${curScale}x`
              : `${curW} × ${curH}`}
          </Text>
        </View>
        <View
          style={{
            backgroundColor: ui.card,
            borderRadius: ui.isFluent ? ui.cardRadius : 11,
            borderWidth: 1,
            borderColor: ui.hairline,
            overflow: "hidden",
          }}
        >
          {visiblePresets.map((preset, idx) => {
            const active = curW === preset.width && curH === preset.height;
            const busy = props.switchingRes === preset.id;
            return (
              <Button
                key={preset.id}
                onPress={() => props.onSelectResolution(preset.width, preset.height)}
                hoverStyle={{ backgroundColor: ui.rowHover }}
                style={{
                  minHeight: 42,
                  paddingHorizontal: compact ? 16 : 20,
                  paddingVertical: 8,
                  flexDirection: "row",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: 14,
                  backgroundColor: active ? ui.rowHover : "transparent",
                  borderBottomWidth: idx < visiblePresets.length - 1 ? 1 : 0,
                  borderColor: ui.hairline,
                }}
              >
                <View style={{ flex: 1, minWidth: 0, flexDirection: "column", gap: 2 }}>
                  <View style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: 7 }}>
                    <Text style={{ fontSize: 13, fontWeight: "600", color: ui.text }}>
                      {`${preset.width} × ${preset.height}`}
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
                        {preset.aspect}
                      </Text>
                    </View>
                    <Text style={{ fontSize: 12, fontWeight: "500", color: ui.secondary }}>
                      {preset.label}
                    </Text>
                  </View>
                  <Text style={{ fontSize: 11, color: ui.muted }}>{preset.detail}</Text>
                </View>

                <View style={{ flexDirection: "row", alignItems: "center", gap: 8, flexShrink: 0 }}>
                  {busy ? (
                    <Text style={{ fontSize: 11, fontWeight: "600", color: ui.secondary }}>
                      Switching…
                    </Text>
                  ) : active ? (
                    <Text style={{ fontSize: 11, fontWeight: "600", color: ui.accent }}>
                      Active
                    </Text>
                  ) : null}
                  <View
                    style={{
                      width: 18,
                      height: 18,
                      borderRadius: 9,
                      borderWidth: 2,
                      borderColor: active ? ui.accent : ui.muted,
                      backgroundColor: active ? ui.accent : "transparent",
                      alignItems: "center",
                      justifyContent: "center",
                    }}
                  >
                    {active ? (
                      <View
                        style={{
                          width: 6,
                          height: 6,
                          borderRadius: 3,
                          backgroundColor: ui.onAccent,
                        }}
                      />
                    ) : null}
                  </View>
                </View>
              </Button>
            );
          })}
        </View>
        {isConstrainedPi ? (
          <Text style={{ fontSize: 12, color: ui.muted, paddingHorizontal: 4 }}>
            Raspberry Pi Zero 2 W hardware limit: up to 1280 × 800 (landscape or portrait, 48 MB VideoCore VRAM). To switch between Desktop and Mobile / Pad UI, use Desktop & Dock → Interface Mode.
          </Text>
        ) : null}
      </View>

      <View style={{ flexDirection: "column", gap: 8 }}>
        <Text style={{ fontSize: 13, fontWeight: "600", color: ui.secondary, paddingLeft: 4 }}>
          DISPLAY & GPU HARDWARE
        </Text>
        <View
          style={{
            backgroundColor: ui.card,
            borderRadius: ui.isFluent ? ui.cardRadius : 11,
            borderWidth: 1,
            borderColor: ui.hairline,
            overflow: "hidden",
          }}
        >
          <InfoRow
            ui={ui}
            label="Framebuffer Geometry"
            subtitle={curScale !== 1 ? `Logical ${logicalW} × ${logicalH} pt · Scale @${curScale}x` : "1:1 native pixel scale"}
            value={`${curW} × ${curH}`}
            valueColor={ui.text}
            compact={compact}
          />
          <InfoRow
            ui={ui}
            label="Display Controller"
            subtitle={dispDev?.present ? dispDev.path : "/dev/disp0"}
            value={dispDev?.present ? friendlyDriverName(dispDev.driver, "Active") : "Unavailable"}
            valueColor={dispDev?.present ? "#30d158" : ui.muted}
            compact={compact}
          />
          <InfoRow
            ui={ui}
            label="GPU / VideoCore"
            subtitle={h264MHz > 0 ? `H.264 Codec Clock ${h264MHz} MHz · Safe Area ${d.shape ?? "rect"}` : `Safe Area: ${d.safe ? `${d.safe.width}×${d.safe.height}` : "Full Panel"}`}
            value={gpuEngineLabel}
            valueColor={v3dMHz > 0 || g2dActive ? ui.text : ui.secondary}
            compact={compact}
          />
          <InfoRow
            ui={ui}
            label="2D / 3D Acceleration"
            subtitle={g2dDev?.present ? g2dDev.driver : "G2D Blitter & PGL 3D Pipeline"}
            value={`G2D ${g2dActive ? "Active" : "SW"} · PGL3D ${g.pgl3dAvailable ? "HW" : "SW"}`}
            valueColor={g2dActive || g.pgl3dAvailable ? "#30d158" : ui.secondary}
            compact={compact}
          />
          <InfoRow
            ui={ui}
            label="Compositor Pipeline"
            subtitle={gpuCapsList.length > 0 ? gpuCapsList.join(" · ") : "Desk Protocol Compositor"}
            value={`Desk v${g.deskVersion ?? "1.3"}${g.fps ? ` · ${g.fps} fps` : ""}`}
            compact={compact}
            last
          />
        </View>
      </View>

      <View style={{ flexDirection: "column", gap: 8 }}>
        <Text style={{ fontSize: 13, fontWeight: "600", color: ui.secondary, paddingLeft: 4 }}>
          SYSTEM TYPOGRAPHY (/etc/desk/fonts.json)
        </Text>
        <View
          style={{
            backgroundColor: ui.card,
            borderRadius: ui.isFluent ? ui.cardRadius : 11,
            borderWidth: 1,
            borderColor: ui.hairline,
            overflow: "hidden",
          }}
        >
          {families.map((fam, idx) => {
            const sel = fam.name === activeFont;
            return (
              <Button
                key={fam.name}
                onPress={() => props.onSelectFont(fam.name)}
                hoverStyle={{ backgroundColor: ui.rowHover }}
                style={{
                  minHeight: 48,
                  paddingHorizontal: compact ? 16 : 20,
                  paddingVertical: 9,
                  flexDirection: "row",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: 14,
                  borderBottomWidth: idx < families.length - 1 ? 1 : 0,
                  borderColor: ui.hairline,
                  backgroundColor: "transparent",
                }}
              >
                <View style={{ flex: 1, minWidth: 0, flexDirection: "column", gap: 2 }}>
                  <Text style={{ fontSize: 14, fontWeight: sel ? "600" : "400", color: ui.text }}>
                    {fam.label ?? fam.name}
                  </Text>
                  <Text
                    style={{
                      fontSize: 12,
                      color: ui.muted,
                      numberOfLines: 1,
                      textOverflow: "ellipsis",
                    }}
                  >
                    {fam.file}
                  </Text>
                </View>
                <View
                  style={{
                    flexShrink: 0,
                    width: 18,
                    height: 18,
                    borderRadius: 9,
                    borderWidth: 2,
                    borderColor: sel ? ui.accent : ui.muted,
                    backgroundColor: sel ? ui.accent : "transparent",
                    alignItems: "center",
                    justifyContent: "center",
                  }}
                >
                  {sel ? <View style={{ width: 6, height: 6, borderRadius: 3, backgroundColor: ui.onAccent }} /> : null}
                </View>
              </Button>
            );
          })}
        </View>
      </View>
    </View>
    );
  };
}

export function SoundPane(props: {
  ui: () => Palette;
  audio: () => AudioInfo;
  hardware: () => HardwareInfo;
  compact: () => boolean;
  onSetVolume: (vol: number, commit?: boolean) => void;
  onRefresh: () => void;
}) {
  const { ui, audio, hardware, compact, onSetVolume, onRefresh } = props;
  const vol = () => Math.max(0, Math.min(100, Math.round(audio().volume ?? 100)));
  const presets = [0, 25, 50, 75, 100];

  return (
    <View style={{ flexDirection: "column", gap: 18 }}>
      {/* Master Output Volume */}
      <View style={{ flexDirection: "column", gap: 8 }}>
        <View
          style={{
            flexDirection: "row",
            alignItems: "center",
            justifyContent: "space-between",
            paddingHorizontal: 4,
          }}
        >
          <Text style={{ fontSize: 13, fontWeight: "600", color: ui().secondary }}>
            OUTPUT VOLUME (/dev/audio)
          </Text>
          <Button
            onPress={onRefresh}
            style={{
              paddingHorizontal: 10,
              paddingVertical: 4,
              borderRadius: 7,
              backgroundColor: ui().control,
            }}
          >
            <Text style={{ fontSize: 12, fontWeight: "500", color: ui().text }}>Refresh</Text>
          </Button>
        </View>

        <View
          style={{
            backgroundColor: ui().card,
            borderRadius: ui().isFluent ? ui().cardRadius : 11,
            borderWidth: 1,
            borderColor: ui().hairline,
            paddingHorizontal: compact() ? 16 : 20,
            paddingVertical: 16,
            gap: 12,
          }}
        >
          <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 14 }}>
            <View style={{ flex: 1, minWidth: 0, gap: 2 }}>
              <Text style={{ fontSize: 15, fontWeight: "600", color: ui().text }}>
                Master Output Volume
              </Text>
              <Text style={{ fontSize: 12, color: ui().secondary }}>
                {() => {
                  const a = audio();
                  const hw = hardware();
                  const mixerPresent = Boolean(a.mixerAvailable ?? hw?.devices?.audio?.present);
                  const hwDriver = a.hwDriver || hw?.devices?.sound0?.driver || "";
                  return mixerPresent
                    ? `${friendlyDriverName(hwDriver, "Audio Output")} · ${a.format ?? "48 kHz · 16-bit Stereo"}`
                    : "Audio mixer (/dev/audio) not mounted";
                }}
              </Text>
            </View>
            <Text
              style={{
                flexShrink: 0,
                fontSize: 17,
                fontWeight: "700",
                color: vol() === 0 ? ui().muted : ui().accent,
              }}
            >
              {() => (vol() === 0 ? "Muted" : `${vol()}%`)}
            </Text>
          </View>

          {/* Interactive Real-Time Volume Slider */}
          <View style={{ height: 28, justifyContent: "center" }}>
            <Slider
              value={vol()}
              min={0}
              max={100}
              step={1}
              accessibilityLabel="Master Output Volume"
              onChange={({ value }: { value: number }) => {
                if (typeof value === "number") onSetVolume(value, false);
              }}
              onChangeEnd={({ value }: { value: number }) => {
                if (typeof value === "number") onSetVolume(value, true);
              }}
              trackStyle={{ height: 28, justifyContent: "center" }}
              indicatorStyle={{
                height: 6,
                borderRadius: 3,
                backgroundColor: ui().surface,
              }}
              rangeStyle={{
                height: 6,
                borderRadius: 3,
                backgroundColor: vol() === 0 ? ui().muted : ui().accent,
              }}
              thumbStyle={{
                width: 18,
                height: 18,
                borderRadius: 9,
                backgroundColor: "#FFFFFF",
                borderWidth: 1,
                borderColor: ui().hairline,
              }}
            />
          </View>

          {/* Step + Preset Controls */}
          <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", flexWrap: "wrap", gap: 8 }}>
            <View style={{ flexDirection: "row", alignItems: "center", gap: 6 }}>
              <Button
                onPress={() => onSetVolume(Math.max(0, vol() - 10), true)}
                hoverStyle={{ backgroundColor: ui().controlHover }}
                style={{
                  height: 32,
                  paddingHorizontal: 12,
                  borderRadius: 7,
                  backgroundColor: ui().control,
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Text style={{ fontSize: 13, fontWeight: "600", color: ui().text }}>− 10%</Text>
              </Button>
              <Button
                onPress={() => onSetVolume(Math.min(100, vol() + 10), true)}
                hoverStyle={{ backgroundColor: ui().controlHover }}
                style={{
                  height: 32,
                  paddingHorizontal: 12,
                  borderRadius: 7,
                  backgroundColor: ui().control,
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Text style={{ fontSize: 13, fontWeight: "600", color: ui().text }}>+ 10%</Text>
              </Button>
            </View>

            <View style={{ flexDirection: "row", alignItems: "center", gap: 6 }}>
              {presets.map((p) => (
                <Button
                  key={String(p)}
                  onPress={() => onSetVolume(p, true)}
                  hoverStyle={{ backgroundColor: vol() === p ? ui().accent : ui().controlHover }}
                  style={{
                    height: 30,
                    paddingHorizontal: 9,
                    borderRadius: 7,
                    backgroundColor: vol() === p ? ui().accent : ui().control,
                    alignItems: "center",
                    justifyContent: "center",
                  }}
                >
                  <Text
                    style={{
                      fontSize: 12,
                      fontWeight: "600",
                      color: vol() === p ? ui().onAccent : ui().text,
                    }}
                  >
                    {p === 0 ? "Mute" : `${p}%`}
                  </Text>
                </Button>
              ))}
            </View>
          </View>
        </View>
      </View>

      {/* Sound Card Hardware Details */}
      {() => {
        const curUi = ui();
        const a = audio();
        const hw = hardware();
        const c = compact();
        const soundDev = hw?.devices?.sound0;
        const mixerDev = hw?.devices?.audio;
        const hwPresent = Boolean(a.hwAvailable ?? soundDev?.present);
        const mixerPresent = Boolean(a.mixerAvailable ?? mixerDev?.present);
        const hwDriver = a.hwDriver || soundDev?.driver || "";
        const mixerDriver = a.mixerDriver || mixerDev?.driver || "";
        return (
          <View style={{ flexDirection: "column", gap: 8 }}>
            <Text style={{ fontSize: 13, fontWeight: "600", color: curUi.secondary, paddingLeft: 4 }}>
              SOUND CARD & AUDIO HARDWARE
            </Text>
            <View
              style={{
                backgroundColor: curUi.card,
                borderRadius: curUi.isFluent ? curUi.cardRadius : 11,
                borderWidth: 1,
                borderColor: curUi.hairline,
                overflow: "hidden",
              }}
            >
              <InfoRow
                ui={curUi}
                label="Output Sound Card"
                subtitle={hwDriver || "/dev/sound0"}
                value={hwPresent ? friendlyDriverName(hwDriver, "Active") : "Not Mounted"}
                valueColor={hwPresent ? "#30d158" : curUi.muted}
                compact={c}
              />
              <InfoRow
                ui={curUi}
                label="System Audio Mixer"
                subtitle={mixerDriver || "/drivers/audiod · /dev/audio"}
                value={mixerPresent ? "Active (Multi-Stream)" : "Offline"}
                valueColor={mixerPresent ? "#30d158" : curUi.muted}
                compact={c}
              />
              <InfoRow
                ui={curUi}
                label="Hardware PCM Format"
                subtitle="Resampled linear-interpolation output bus"
                value={a.format ?? "48 kHz · 16-bit S16LE · Stereo"}
                compact={c}
              />
              <InfoRow
                ui={curUi}
                label="Active Audio Streams"
                subtitle="Concurrent client apps connected to /dev/audio"
                value={`${a.activeStreams ?? 0} / ${a.maxStreams ?? 16}`}
                compact={c}
              />
              <InfoRow
                ui={curUi}
                label="Device Nodes"
                subtitle="Hardware backend & userspace mixer"
                value={`${a.hwDev ?? "/dev/sound0"} ← ${a.mixerDev ?? "/dev/audio"}`}
                compact={c}
                last
              />
            </View>
          </View>
        );
      }}
    </View>
  );
}

export function GeneralPane(props: {
  ui: Palette;
  hardware?: HardwareInfo;
  gpu?: GpuInfo;
  compact?: boolean;
  onRefreshHardware?: () => void;
  onLaunch: (path: string, args: string[]) => void;
}) {
  const { ui, hardware: hw, gpu, compact = false, onRefreshHardware, onLaunch } = props;
  const quickApps = [
    { label: "Finder", path: "/bin/nsh", args: ["--app-id", "finder", "/apps/finder"] },
    { label: "Music", path: "/bin/nsh", args: ["--app-id", "music", "/apps/music"] },
    { label: "Video", path: "/bin/nsh", args: ["--app-id", "video", "/apps/video"] },
    { label: "Studio 3D", path: "/bin/nsh", args: ["--app-id", "studio3d", "/apps/studio3d"] },
    { label: "Prism", path: "/bin/nsh", args: ["--app-id", "prism", "/apps/prism"] },
    { label: "Task Manager", path: "/bin/taskmgr", args: [] },
  ];

  const boardModel = hw?.board?.model || "EwokOS Desktop";
  const soc = hw?.board?.soc || `${hw?.arch ?? "aarch64"} Micro-Kernel`;
  const cores = hw?.cpu?.cores ?? 0;
  const coreBusy = hw?.cpu?.coreBusy ?? [];
  const avgCpu =
    coreBusy.length > 0
      ? Math.round(coreBusy.reduce((a, b) => a + b, 0) / coreBusy.length)
      : 0;
  const armMHz = hw?.board?.clocksMHz?.arm ?? 0;
  const tempC = hw?.board?.tempC;
  const mem = hw?.mem;
  const managedBytes = mem?.managed ?? 0;
  const usedBytes = mem?.used ?? 0;
  const freeBytes = mem?.free ?? 0;
  const memPct = managedBytes > 0 ? Math.min(100, Math.round((usedBytes * 100) / managedBytes)) : 0;

  const devs = hw?.devices ?? {};
  const netLink = devs.wl0?.present ? devs.wl0 : devs.eth0?.present ? devs.eth0 : devs.net0;
  const services: Array<{ title: string; sub: string; val: string; active: boolean }> = [
    {
      title: "Compositor",
      sub: devs.desk?.driver || "/drivers/deskd",
      val: `Desk v${gpu?.deskVersion ?? "1.3"}${gpu?.fps ? ` · ${gpu.fps} fps` : ""}`,
      active: devs.desk?.present ?? true,
    },
    {
      title: "Display Driver",
      sub: devs.disp0?.driver || "/dev/disp0",
      val: devs.disp0?.present ? friendlyDriverName(devs.disp0.driver, "Active") : "Offline",
      active: Boolean(devs.disp0?.present),
    },
    {
      title: "Audio Engine",
      sub: `${devs.audio?.driver || "/drivers/audiod"} → ${devs.sound0?.driver || "/dev/sound0"}`,
      val: devs.audio?.present ? `48 kHz · Vol ${hw?.audio?.volume ?? 100}%` : "Offline",
      active: Boolean(devs.audio?.present),
    },
    {
      title: "Network Stack",
      sub: `${devs.net0?.driver || "/drivers/netd"}${netLink?.driver && netLink !== devs.net0 ? ` · ${netLink.driver}` : ""}`,
      val: devs.net0?.present ? (devs.wl0?.present ? "Wi-Fi (/dev/wl0)" : devs.eth0?.present ? "Ethernet (/dev/eth0)" : "Mounted") : "Offline",
      active: Boolean(devs.net0?.present),
    },
    {
      title: "Bluetooth HCI",
      sub: devs.bt0?.driver || "/drivers/raspix/btd · /dev/bt0",
      val: devs.bt0?.present ? "Active (/dev/bt0)" : "Not Mounted",
      active: Boolean(devs.bt0?.present),
    },
    {
      title: "App Runtime",
      sub: "/bin/nsh · Per-App Process Isolation",
      val: hw?.runtime?.zygoteActive ? "Zygote COW Active" : "Native NSH",
      active: true,
    },
  ];

  const heroSubParts: string[] = [soc];
  if (cores > 0) heroSubParts.push(`${cores} Cores${armMHz > 0 ? ` @ ${armMHz} MHz` : ""}`);
  if (mem?.phyTotal) heroSubParts.push(`${formatBytes(mem.phyTotal)} RAM`);

  return (
    <View style={{ flexDirection: "column", gap: 18 }}>
      {/* Hardware Platform Hero */}
      <View
        style={{
          backgroundColor: ui.card,
          borderRadius: 11,
          borderWidth: 1,
          borderColor: ui.hairline,
          paddingHorizontal: compact ? 16 : 20,
          paddingVertical: compact ? 14 : 18,
          flexDirection: "row",
          alignItems: "center",
          gap: 14,
        }}
      >
        <View
          style={{
            width: 48,
            height: 48,
            borderRadius: 13,
            backgroundColor: ui.accent,
            alignItems: "center",
            justifyContent: "center",
            flexShrink: 0,
          }}
        >
          <Image src={EWOK_LOGO} style={{ width: 32, height: 32, tintColor: ui.onAccent }} />
        </View>
        <View style={{ flex: 1, minWidth: 0, gap: 3 }}>
          <Text
            style={{
              fontSize: 17,
              fontWeight: "700",
              color: ui.text,
              numberOfLines: 1,
              textOverflow: "ellipsis",
            }}
          >
            {boardModel}
          </Text>
          <Text
            style={{
              fontSize: 12,
              lineHeight: 17,
              color: ui.secondary,
              numberOfLines: 2,
              textOverflow: "ellipsis",
            }}
          >
            {heroSubParts.join(" · ")}
          </Text>
        </View>
        {onRefreshHardware ? (
          <Button
            onPress={onRefreshHardware}
            style={{
              flexShrink: 0,
              paddingHorizontal: 12,
              paddingVertical: 6,
              borderRadius: 8,
              backgroundColor: ui.control,
            }}
          >
            <Text style={{ fontSize: 12, fontWeight: "500", color: ui.text }}>Refresh</Text>
          </Button>
        ) : null}
      </View>

      {/* Live CPU & Memory Telemetry */}
      {hw?.ok ? (
        <View style={{ flexDirection: "column", gap: 8 }}>
          <Text style={{ fontSize: 13, fontWeight: "600", color: ui.secondary, paddingLeft: 4 }}>
            CPU & MEMORY TELEMETRY
          </Text>
          <View
            style={{
              backgroundColor: ui.card,
              borderRadius: ui.isFluent ? ui.cardRadius : 11,
              borderWidth: 1,
              borderColor: ui.hairline,
              paddingHorizontal: compact ? 16 : 20,
              paddingVertical: 16,
              gap: 14,
            }}
          >
            {/* CPU Row */}
            <View style={{ gap: 8 }}>
              <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 12 }}>
                <Text style={{ fontSize: 14, fontWeight: "600", color: ui.text, flex: 1, minWidth: 0 }}>
                  {`CPU · ${cores}× ${(hw.arch ?? "aarch64").toUpperCase()}${armMHz > 0 ? ` @ ${armMHz} MHz` : ""}`}
                </Text>
                <Text style={{ fontSize: 13, fontWeight: "600", color: ui.accent, flexShrink: 0 }}>
                  {`${avgCpu}%${typeof tempC === "number" ? ` · ${tempC.toFixed(1)} °C` : ""}`}
                </Text>
              </View>
              {coreBusy.length > 0 ? (
                <View style={{ flexDirection: "row", gap: 8 }}>
                  {coreBusy.map((busy, idx) => (
                    <View key={String(idx)} style={{ flex: 1, gap: 4 }}>
                      <View style={{ flexDirection: "row", justifyContent: "space-between" }}>
                        <Text style={{ fontSize: 11, color: ui.muted }}>{`C${idx}`}</Text>
                        <Text style={{ fontSize: 11, color: ui.secondary }}>{`${busy}%`}</Text>
                      </View>
                      <View style={{ height: 5, borderRadius: 3, backgroundColor: ui.surface, overflow: "hidden" }}>
                        <View
                          style={{
                            width: `${Math.max(3, Math.min(100, busy))}%`,
                            height: "100%",
                            borderRadius: 3,
                            backgroundColor: busy > 80 ? "#ff453a" : busy > 50 ? "#ff9f0a" : ui.accent,
                          }}
                        />
                      </View>
                    </View>
                  ))}
                </View>
              ) : null}
            </View>

            {/* Memory Row */}
            <View style={{ gap: 6, paddingTop: 10, borderTopWidth: 1, borderColor: ui.hairline }}>
              <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
                <Text style={{ fontSize: 14, fontWeight: "600", color: ui.text }}>
                  {`Memory · ${formatBytes(usedBytes)} / ${formatBytes(managedBytes)}`}
                </Text>
                <Text style={{ fontSize: 13, fontWeight: "600", color: memPct > 85 ? "#ff9f0a" : ui.secondary }}>
                  {`${memPct}%`}
                </Text>
              </View>
              <View style={{ height: 7, borderRadius: 4, backgroundColor: ui.surface, overflow: "hidden" }}>
                <View
                  style={{
                    width: `${memPct}%`,
                    height: "100%",
                    borderRadius: 4,
                    backgroundColor: memPct > 88 ? "#ff453a" : memPct > 72 ? "#ff9f0a" : "#30d158",
                  }}
                />
              </View>
              <Text style={{ fontSize: 12, color: ui.secondary }}>
                {`Free ${formatBytes(freeBytes)} · SHM ${formatBytes(mem?.shm)} · DMA ${formatBytes(mem?.dmaUsed)}${mem?.firmware ? ` · GPU/FW ${formatBytes(mem.firmware)}` : ""}`}
              </Text>
            </View>

            {/* Uptime & Tasks */}
            <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", paddingTop: 10, borderTopWidth: 1, borderColor: ui.hairline }}>
              <Text style={{ fontSize: 12, color: ui.secondary }}>
                {`Uptime ${formatUptime(hw.cpu?.uptimeSec)}`}
              </Text>
              <Text style={{ fontSize: 12, color: ui.secondary }}>
                {`${hw.cpu?.taskCount ?? 0} tasks (${hw.cpu?.procCount ?? 0} procs)`}
              </Text>
            </View>
          </View>
        </View>
      ) : null}

      {/* Live System Services & Hardware Drivers */}
      <View style={{ flexDirection: "column", gap: 8 }}>
        <Text style={{ fontSize: 13, fontWeight: "600", color: ui.secondary, paddingLeft: 4 }}>
          SYSTEM SERVICES & HARDWARE DRIVERS
        </Text>
        <View
          style={{
            backgroundColor: ui.card,
            borderRadius: ui.isFluent ? ui.cardRadius : 11,
            borderWidth: 1,
            borderColor: ui.hairline,
            overflow: "hidden",
          }}
        >
          {services.map((svc, idx) => (
            <InfoRow
              key={svc.title}
              ui={ui}
              label={svc.title}
              subtitle={svc.sub}
              value={svc.val}
              valueColor={svc.active ? "#30d158" : ui.muted}
              compact={compact}
              last={idx === services.length - 1}
            />
          ))}
        </View>
      </View>

      {/* Quick Launch */}
      <View style={{ flexDirection: "column", gap: 8 }}>
        <Text style={{ fontSize: 13, fontWeight: "600", color: ui.secondary, paddingLeft: 4 }}>
          QUICK LAUNCH
        </Text>
        <View
          style={{
            backgroundColor: ui.card,
            borderRadius: ui.isFluent ? ui.cardRadius : 11,
            borderWidth: 1,
            borderColor: ui.hairline,
            padding: 12,
            flexDirection: "row",
            flexWrap: "wrap",
            gap: 8,
          }}
        >
          {quickApps.map((app) => (
            <Button
              key={app.label}
              onPress={() => onLaunch(app.path, app.args)}
              hoverStyle={{ backgroundColor: ui.controlHover }}
              style={{
                height: 36,
                paddingHorizontal: 13,
                borderRadius: 7,
                backgroundColor: ui.control,
                alignItems: "center",
                justifyContent: "center",
              }}
            >
              <Text style={{ fontSize: 13, fontWeight: "500", color: ui.text }}>{app.label}</Text>
            </Button>
          ))}
        </View>
      </View>
    </View>
  );
}
