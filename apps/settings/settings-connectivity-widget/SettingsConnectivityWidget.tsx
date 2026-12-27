// Apple-style Network / Wi-Fi (/dev/net0, /dev/wl0), Bluetooth (/dev/bt0), and About panes.

import { cleanup, effect, host, Image, signal, Text, View } from "nsh";
import { Button } from "nsh/base";
import { EWOK_LOGO } from "../../shared/icons";
import {
  type DisplayInfo,
  formatBytes,
  formatUptime,
  friendlyDriverName,
  type GpuInfo,
  type HardwareInfo,
  type Palette,
  type SystemPrefs,
} from "../settings-service/SettingsService";

function KeyValueRow(props: {
  ui: Palette;
  label: string;
  value: string;
  compact?: boolean;
  fontSize?: number;
  last?: boolean;
}) {
  const { ui, label, value, compact = false, fontSize = 13, last = false } = props;
  // On compact / narrow screens, stack long multi-segment values neatly beneath
  // the label so neither side gets squished or clipped against the card border.
  const stack = compact && value.length > 18;
  return (
    <View
      style={{
        minHeight: stack ? 52 : 46,
        paddingHorizontal: compact ? 16 : 20,
        paddingVertical: 11,
        flexDirection: stack ? "column" : "row",
        alignItems: stack ? "flex-start" : "center",
        justifyContent: stack ? "center" : "space-between",
        borderBottomWidth: last ? 0 : 1,
        borderColor: ui.hairline,
        gap: stack ? 4 : compact ? 16 : 24,
      }}
    >
      <Text
        style={{
          fontSize,
          fontWeight: "500",
          color: ui.text,
          flexShrink: 0,
          maxWidth: stack ? "100%" : "42%",
        }}
      >
        {label}
      </Text>
      <Text
        style={{
          fontSize,
          lineHeight: fontSize + 6,
          color: ui.secondary,
          textAlign: stack ? "left" : "right",
          flex: stack ? undefined : 1,
          minWidth: 0,
        }}
      >
        {value}
      </Text>
    </View>
  );
}

function SettingsSwitch(props: { ui: Palette; on: boolean; onToggle: () => void }) {
  return (
    <Button
      onPress={props.onToggle}
      style={{
        width: 46,
        height: 26,
        borderRadius: 13,
        backgroundColor: props.on ? props.ui.accent : props.ui.control,
        padding: 3,
        justifyContent: "center",
        alignItems: props.on ? "flex-end" : "flex-start",
      }}
    >
      <View
        style={{
          width: 20,
          height: 20,
          borderRadius: 10,
          backgroundColor: props.ui.isPixel ? (props.on ? "#020A04" : "#39FF6A") : "#ffffff",
        }}
      />
    </Button>
  );
}

export interface LiveNetInfo {
  available: boolean;
  connected: boolean;
  kind: string;
  interface: string;
  linkDev: string;
  ip: string;
  netmask: string;
  gateway: string;
  broadcast: string;
  mac: string;
  reason?: string;
}

export interface LiveWifiState {
  available: boolean;
  connected: boolean;
  state: string;
  ssid: string;
  bssid: string;
  rssi: number;
  channel: number;
  auth: string;
  cipher?: string;
  mac: string;
  type?: string;
  rxFrames?: number;
  txFrames?: number;
  sdioErrors?: number;
  reason?: string;
  net?: LiveNetInfo;
}

export interface LiveWifiEntry {
  ssid: string;
  bssid?: string;
  auth?: string;
  cipher?: string;
  rssi?: number;
  channel?: number;
  connected?: boolean;
}

export interface LiveBtState {
  available: boolean;
  powered: boolean;
  ready: boolean;
  scanning: boolean;
  deviceCount: number;
  pending: number;
  leSupported?: boolean;
  leState?: number;
  hogpSub?: boolean;
  a2dpActive?: boolean;
  a2dpStreaming?: boolean;
  a2dpAddr?: string;
  a2dpName?: string;
  a2dpRate?: number;
  a2dpBitpool?: number;
  a2dpKbps?: number;
  a2dpBaud?: number;
  reason?: string;
}

export interface LiveBtDevice {
  addr: string;
  name: string;
  hasName?: boolean;
  cod: number;
  rssi: number;
  connected: boolean;
  paired: boolean;
  le?: boolean;
  appearance?: number;
  present?: boolean;
}

export const liveNet = signal<LiveNetInfo>({
  available: false,
  connected: false,
  kind: "none",
  interface: "",
  linkDev: "",
  ip: "",
  netmask: "",
  gateway: "",
  broadcast: "",
  mac: "",
});

export const liveWifi = signal<LiveWifiState>({
  available: false,
  connected: false,
  state: "loading",
  ssid: "",
  bssid: "",
  rssi: 0,
  channel: 0,
  auth: "",
  mac: "",
});

export const liveWifiList = signal<LiveWifiEntry[]>([]);
export const liveBt = signal<LiveBtState>({
  available: false,
  powered: false,
  ready: false,
  scanning: false,
  deviceCount: 0,
  pending: 0,
});
export const liveBtDevices = signal<LiveBtDevice[]>([]);
const connectivityLoaded = signal(false);
const wifiBusy = signal(false);
const btBusy = signal(false);
const btPendingAddr = signal<string | null>(null);
const btPendingOp = signal<"connect" | "pair" | "disconnect" | "unpair" | null>(null);
const btErrorMsg = signal<string>("");
let btPendingSinceMs = 0;
let btRefreshInFlight = false;
let btNameProbeInFlight = false;
const btNameProbedAddrs = new Set<string>();
const probeMsg = signal<string>("");

function btDeviceHasName(dev: LiveBtDevice): boolean {
  if (typeof dev.hasName === "boolean") return dev.hasName;
  const n = (dev.name || "").trim();
  return n.length > 0 && n !== "-" && n.toUpperCase() !== dev.addr.toUpperCase();
}

function btDisplayName(dev: LiveBtDevice): string {
  if (btDeviceHasName(dev)) return dev.name.trim();
  if (dev.appearance === 961) return "Bluetooth Keyboard";
  if (dev.appearance === 962) return "Bluetooth Mouse";
  if (dev.appearance === 963 || dev.appearance === 964) return "Bluetooth Gamepad";
  if (dev.appearance === 960) return "Bluetooth HID Device";
  const major = (dev.cod >> 8) & 0x1f;
  const minor = (dev.cod >> 2) & 0x3f;
  if (major === 5) {
    if ((minor & 0x10) !== 0) return "Bluetooth Keyboard";
    if ((minor & 0x20) !== 0) return "Bluetooth Mouse";
    return "Bluetooth HID Device";
  }
  if (major === 4) return "Bluetooth Audio";
  if (major === 2) return "Bluetooth Phone";
  if (major === 1) return "Bluetooth Computer";
  if (dev.le) return "Bluetooth LE Device";
  return "Bluetooth Device";
}

function settleBtPending(devices: LiveBtDevice[]): void {
  const addr = btPendingAddr();
  const op = btPendingOp();
  if (!addr || !op) return;
  const target = devices.find((d) => d.addr.toUpperCase() === addr.toUpperCase());
  const reached =
    (op === "connect" && Boolean(target?.connected)) ||
    (op === "pair" && Boolean(target?.connected || target?.paired)) ||
    (op === "disconnect" && (!target || !target.connected)) ||
    (op === "unpair" && (!target || (!target.paired && !target.connected)));
  const timedOut = Date.now() - btPendingSinceMs > 18000;
  if (reached || timedOut) {
    btPendingAddr.set(null);
    btPendingOp.set(null);
  }
}

// Fast Bluetooth-only refresh: never waits on Wi-Fi/DHCP so live scan results
// stream into the list every ~750ms while scanning or connecting.
export async function refreshBtOnly(): Promise<LiveBtState | null> {
  if (btRefreshInFlight) return liveBt();
  btRefreshInFlight = true;
  try {
    const bRes = await host.call<LiveBtState>("ewok.bt.state", {}).catch(() => null);
    if (bRes && typeof bRes === "object") {
      liveBt.set(bRes);
      if (bRes.available && bRes.powered) {
        const dRes = await host.call<{ devices?: LiveBtDevice[] }>("ewok.bt.devices", {}).catch(() => null);
        const list = Array.isArray(dRes?.devices) ? dRes.devices : [];
        liveBtDevices.set(list);
        settleBtPending(list);
        // Automatically resolve missing Classic BR/EDR device names via
        // HCI_Remote_Name_Request once the scan slice settles (no radio contention).
        if (!bRes.scanning && !btPendingAddr() && !btNameProbeInFlight) {
          const unnamedClassic = list.find(
            (d) => !d.le && d.present !== false && !btDeviceHasName(d) && !btNameProbedAddrs.has(d.addr.toUpperCase()),
          );
          if (unnamedClassic) {
            btNameProbedAddrs.add(unnamedClassic.addr.toUpperCase());
            btNameProbeInFlight = true;
            void host
              .call("ewok.bt.cmd", { op: "name", addr: unnamedClassic.addr })
              .catch(() => null)
              .finally(() => {
                btNameProbeInFlight = false;
              });
          }
        }
      } else {
        liveBtDevices.set([]);
        btPendingAddr.set(null);
        btPendingOp.set(null);
      }
      return bRes;
    }
    return null;
  } finally {
    btRefreshInFlight = false;
  }
}

export async function refreshConnectivity(): Promise<void> {
  try {
    const [wRes, nRes, bRes] = await Promise.all([
      host.call<LiveWifiState>("ewok.wifi.state", {}).catch(() => null),
      host.call<LiveNetInfo>("ewok.net.info", {}).catch(() => null),
      host.call<LiveBtState>("ewok.bt.state", {}).catch(() => null),
    ]);
    if (nRes && typeof nRes === "object") {
      liveNet.set(nRes);
    } else if (wRes?.net) {
      liveNet.set(wRes.net);
    }
    if (wRes && typeof wRes === "object") {
      liveWifi.set(wRes);
      if (wRes.available) {
        const lRes = await host.call<{ networks?: LiveWifiEntry[] }>("ewok.wifi.list", {}).catch(() => null);
        liveWifiList.set(Array.isArray(lRes?.networks) ? lRes.networks : []);
      } else {
        liveWifiList.set([]);
      }
    }
    if (bRes && typeof bRes === "object") {
      liveBt.set(bRes);
      if (bRes.available) {
        const dRes = await host.call<{ devices?: LiveBtDevice[] }>("ewok.bt.devices", {}).catch(() => null);
        liveBtDevices.set(Array.isArray(dRes?.devices) ? dRes.devices : []);
      } else {
        liveBtDevices.set([]);
      }
    }
  } finally {
    connectivityLoaded.set(true);
  }
}

function rssiToBars(rssi?: number): number {
  if (typeof rssi !== "number" || rssi === 0) return 1;
  if (rssi >= -55) return 3;
  if (rssi >= -72) return 2;
  return 1;
}

function SignalBars(props: { bars: number; color: string; muted: string }) {
  return (
    <View style={{ flexDirection: "row", alignItems: "flex-end", gap: 2, height: 13 }}>
      {[5, 9, 13].map((h, i) => (
        <View
          key={i}
          style={{
            width: 3,
            height: h,
            borderRadius: 1.5,
            backgroundColor: i < props.bars ? props.color : props.muted,
          }}
        />
      ))}
    </View>
  );
}

export function WifiPane(props: {
  ui: Palette;
  p: SystemPrefs;
  hardware?: HardwareInfo;
  compact?: boolean;
  onApply: (patch: Partial<SystemPrefs>, label: string) => void;
}) {
  const { ui, hardware: hw, compact = false, onApply } = props;
  if (!connectivityLoaded()) {
    void refreshConnectivity();
  }

  const wifi = liveWifi();
  const net = liveNet();
  const networks = liveWifiList();
  const otherNetworks = networks.filter((n) => n.ssid && n.ssid !== wifi.ssid);

  const handleScan = () => {
    if (wifiBusy()) return;
    wifiBusy.set(true);
    void (async () => {
      try {
        if (wifi.available) {
          await host.call("ewok.wifi.scan", {}).catch(() => null);
        }
        await refreshConnectivity();
        onApply({}, wifi.available ? "Scanned Wi-Fi networks" : "Refreshed network state");
      } finally {
        wifiBusy.set(false);
      }
    })();
  };

  const handleJoin = (ssid: string) => {
    if (wifiBusy() || !wifi.available) return;
    wifiBusy.set(true);
    void (async () => {
      try {
        const res = await host
          .call<{ ok?: boolean; error?: string }>("ewok.wifi.connect", { ssid, password: "" })
          .catch(() => null);
        await refreshConnectivity();
        onApply(
          { wifiNetwork: ssid, wifiEnabled: true },
          res?.ok ? `Connecting to ${ssid}` : res?.error || `Failed to join ${ssid}`,
        );
      } finally {
        wifiBusy.set(false);
      }
    })();
  };

  const handleProbe = () => {
    const target = net.gateway || "10.0.2.2";
    probeMsg.set(`Testing ${target}…`);
    void (async () => {
      const res = await host
        .call<{ reachable?: boolean; rttMs?: number; error?: string }>("ewok.net.probe", {
          host: target,
          port: 80,
          timeoutMs: 2000,
        })
        .catch(() => null);
      if (res?.reachable) {
        probeMsg.set(`Gateway ${target}:80 reachable (${res.rttMs ?? 0} ms)`);
      } else {
        const res2 = await host
          .call<{ reachable?: boolean; rttMs?: number; error?: string }>("ewok.net.probe", {
            host: target,
            port: 22,
            timeoutMs: 2000,
          })
          .catch(() => null);
        if (res2?.reachable) {
          probeMsg.set(`Gateway ${target}:22 reachable (${res2.rttMs ?? 0} ms)`);
        } else {
          probeMsg.set(`IP ${net.ip || "none"} · ${res?.error || "Gateway TCP port closed (net0 active)"}`);
        }
      }
    })();
  };

  const headerTitle = wifi.available ? "Wi-Fi" : "Network (Ethernet)";
  const headerSub = wifi.available
    ? wifi.connected
      ? `Connected to ${wifi.ssid}`
      : `State: ${wifi.state || "disconnected"}`
    : net.connected
      ? `Connected via ${net.linkDev || "/dev/eth0"} (${net.ip})`
      : net.reason || "No active network link";

  return (
    <View style={{ flexDirection: "column", gap: 18 }}>
      {/* Live Network / Wi-Fi status card */}
      <View
        style={{
          backgroundColor: ui.card,
          borderRadius: 12,
          borderWidth: 1,
          borderColor: ui.hairline,
          overflow: "hidden",
        }}
      >
        <View
          style={{
            minHeight: 52,
            paddingHorizontal: compact ? 16 : 20,
            paddingVertical: 12,
            flexDirection: "row",
            alignItems: "center",
            justifyContent: "space-between",
            borderBottomWidth: wifi.available && wifi.connected ? 1 : 0,
            borderColor: ui.hairline,
            gap: 14,
          }}
        >
          <View style={{ flex: 1, minWidth: 0, gap: 2 }}>
            <Text style={{ fontSize: 15, fontWeight: "500", color: ui.text }}>{headerTitle}</Text>
            <Text style={{ fontSize: 13, lineHeight: 18, color: ui.secondary }}>{headerSub}</Text>
          </View>
          <Button
            onPress={handleScan}
            style={{
              flexShrink: 0,
              paddingHorizontal: 12,
              paddingVertical: 6,
              borderRadius: 8,
              backgroundColor: ui.control,
            }}
          >
            <Text style={{ fontSize: 13, fontWeight: "500", color: ui.text }}>
              {wifiBusy() ? "…" : wifi.available ? "Scan" : "Refresh"}
            </Text>
          </Button>
        </View>

        {wifi.available && wifi.connected ? (
          <View
            style={{
              minHeight: 52,
              paddingHorizontal: compact ? 16 : 20,
              paddingVertical: 11,
              flexDirection: "row",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 12,
            }}
          >
            <View style={{ flexDirection: "row", alignItems: "center", gap: 10, flex: 1, minWidth: 0 }}>
              <Text style={{ fontSize: 15, fontWeight: "700", color: ui.accent, flexShrink: 0 }}>✓</Text>
              <View style={{ flex: 1, minWidth: 0, gap: 2 }}>
                <Text
                  style={{
                    fontSize: 15,
                    fontWeight: "600",
                    color: ui.text,
                    numberOfLines: 1,
                    textOverflow: "ellipsis",
                  }}
                >
                  {wifi.ssid}
                </Text>
                <Text style={{ fontSize: 12, color: ui.secondary }}>
                  {`${wifi.auth || "Wi-Fi"} · Ch ${wifi.channel || "-"} · ${wifi.rssi || 0} dBm`}
                </Text>
              </View>
            </View>
            <SignalBars bars={rssiToBars(wifi.rssi)} color={ui.accent} muted={ui.control} />
          </View>
        ) : null}
      </View>

      {!wifi.available ? (
        <Text style={{ fontSize: 12, lineHeight: 17, color: ui.muted, paddingHorizontal: 6 }}>
          {wifi.reason || "No Wi-Fi hardware (/dev/wl0 not mounted). Using live wired interface /dev/net0."}
        </Text>
      ) : null}

      {/* Real live NETWORK DETAILS from /dev/net0 */}
      <View style={{ flexDirection: "column", gap: 8 }}>
        <Text style={{ fontSize: 13, fontWeight: "600", color: ui.secondary, paddingLeft: 4 }}>
          NETWORK DETAILS
        </Text>
        <View
          style={{
            backgroundColor: ui.card,
            borderRadius: 12,
            borderWidth: 1,
            borderColor: ui.hairline,
            overflow: "hidden",
          }}
        >
          {[
            ["Status", net.connected ? "Connected (DHCP)" : net.available ? "No IP Assigned" : "Offline"],
            ["IP Address", net.ip || "—"],
            ["Subnet Mask", net.netmask || "—"],
            ["Router", net.gateway || "—"],
            ["MAC Address", net.mac || "—"],
            ["Interface", net.available ? `${net.linkDev || "/dev/eth0"} → ${net.interface || "/dev/net0"}` : "None"],
          ].map(([label, val], idx, arr) => (
            <KeyValueRow
              key={label}
              ui={ui}
              label={label}
              value={val}
              compact={compact}
              fontSize={14}
              last={idx === arr.length - 1}
            />
          ))}
        </View>
        {net.connected ? (
          <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", paddingHorizontal: 4, gap: 10 }}>
            <Text style={{ fontSize: 12, color: ui.muted, flex: 1 }}>
              {probeMsg() || "SSH daemon listening on port 22 for LAN connections."}
            </Text>
            <Button
              onPress={handleProbe}
              style={{
                paddingHorizontal: 10,
                paddingVertical: 5,
                borderRadius: 7,
                backgroundColor: ui.control,
              }}
            >
              <Text style={{ fontSize: 12, fontWeight: "500", color: ui.text }}>Test Link</Text>
            </Button>
          </View>
        ) : null}
      </View>

      {/* Network Adapter Hardware card */}
      <View style={{ flexDirection: "column", gap: 8 }}>
        <Text style={{ fontSize: 13, fontWeight: "600", color: ui.secondary, paddingLeft: 4 }}>
          NETWORK ADAPTER HARDWARE
        </Text>
        <View
          style={{
            backgroundColor: ui.card,
            borderRadius: 12,
            borderWidth: 1,
            borderColor: ui.hairline,
            overflow: "hidden",
          }}
        >
          {(() => {
            const wlDev = hw?.devices?.wl0;
            const ethDev = hw?.devices?.eth0;
            const netDev = hw?.devices?.net0;
            const linkNode = wlDev?.present ? wlDev : ethDev?.present ? ethDev : netDev;
            const adapterLabel = linkNode?.present
              ? friendlyDriverName(linkNode.driver, linkNode.path)
              : wifi.available
                ? "Wi-Fi Radio (/dev/wl0)"
                : net.available
                  ? `Network Link (${net.linkDev || "/dev/net0"})`
                  : "Not Detected";
            const nicRows: Array<[string, string]> = [
              ["Adapter", adapterLabel],
              ["Link Driver", linkNode?.driver || (wifi.available ? "/dev/wl0" : net.linkDev || "—")],
              ["Network Stack", netDev?.driver ? `${netDev.driver} (${netDev.path})` : net.interface || "/dev/net0"],
              ["Hardware MAC", wifi.mac || net.mac || hw?.board?.mac || "—"],
            ];
            if (wifi.available && wifi.connected) {
              nicRows.push([
                "Radio Link",
                `${wifi.auth || "Wi-Fi"}${wifi.cipher ? ` (${wifi.cipher})` : ""} · Ch ${wifi.channel || "-"} · ${wifi.rssi} dBm`,
              ]);
              if (wifi.bssid) nicRows.push(["Access Point BSSID", wifi.bssid]);
              if ((wifi.rxFrames ?? 0) > 0 || (wifi.txFrames ?? 0) > 0) {
                nicRows.push([
                  "Frame Counters",
                  `RX ${wifi.rxFrames ?? 0} · TX ${wifi.txFrames ?? 0} · Err ${wifi.sdioErrors ?? 0}`,
                ]);
              }
            }
            return nicRows.map(([label, val], idx, arr) => (
              <KeyValueRow
                key={label}
                ui={ui}
                label={label}
                value={val}
                compact={compact}
                last={idx === arr.length - 1}
              />
            ));
          })()}
        </View>
      </View>

      {/* Nearby real Wi-Fi networks when /dev/wl0 is present */}
      {wifi.available ? (
        <View style={{ flexDirection: "column", gap: 8 }}>
          <Text style={{ fontSize: 13, fontWeight: "600", color: ui.secondary, paddingLeft: 4 }}>
            OTHER NETWORKS
          </Text>
          <View
            style={{
              backgroundColor: ui.card,
              borderRadius: 12,
              borderWidth: 1,
              borderColor: ui.hairline,
              overflow: "hidden",
            }}
          >
            {otherNetworks.length === 0 ? (
              <View style={{ paddingHorizontal: compact ? 14 : 16, paddingVertical: 14 }}>
                <Text style={{ fontSize: 13, color: ui.muted }}>
                  No other Wi-Fi networks found. Tap Scan to refresh.
                </Text>
              </View>
            ) : (
              otherNetworks.map((netItem, idx) => (
                <Button
                  key={netItem.bssid || netItem.ssid}
                  onPress={() => handleJoin(netItem.ssid)}
                  hoverStyle={{ backgroundColor: ui.rowHover }}
                  style={{
                    minHeight: 50,
                    paddingHorizontal: compact ? 16 : 20,
                    paddingVertical: 10,
                    flexDirection: "row",
                    alignItems: "center",
                    justifyContent: "space-between",
                    borderBottomWidth: idx < otherNetworks.length - 1 ? 1 : 0,
                    borderColor: ui.hairline,
                    backgroundColor: "transparent",
                    gap: 12,
                  }}
                >
                  <View style={{ flex: 1, minWidth: 0, gap: 2 }}>
                    <Text
                      style={{
                        fontSize: 15,
                        fontWeight: "500",
                        color: ui.text,
                        numberOfLines: 1,
                        textOverflow: "ellipsis",
                      }}
                    >
                      {netItem.ssid}
                    </Text>
                    <Text style={{ fontSize: 12, color: ui.secondary }}>
                      {`${netItem.auth || "Open"} · Ch ${netItem.channel || "-"} · ${netItem.rssi ?? 0} dBm`}
                    </Text>
                  </View>
                  <SignalBars bars={rssiToBars(netItem.rssi)} color={ui.secondary} muted={ui.control} />
                </Button>
              ))
            )}
          </View>
        </View>
      ) : null}
    </View>
  );
}

function btDeviceKind(dev: LiveBtDevice): string {
  if (dev.appearance === 961) return "BLE Keyboard";
  if (dev.appearance === 962) return "BLE Mouse";
  if (dev.appearance === 963 || dev.appearance === 964) return "BLE Gamepad";
  if (dev.appearance === 960) return "BLE HID";
  const major = (dev.cod >> 8) & 0x1f;
  const minor = (dev.cod >> 2) & 0x3f;
  if (major === 5) {
    if ((minor & 0x10) !== 0) return "Keyboard";
    if ((minor & 0x20) !== 0) return "Mouse";
    return "HID Peripheral";
  }
  if (major === 4) return "Audio";
  if (dev.le) return "BLE";
  return "";
}

function btDeviceBadge(dev: LiveBtDevice): string {
  if (dev.appearance === 961) return "KB";
  if (dev.appearance === 962) return "MS";
  if (dev.appearance === 963 || dev.appearance === 964) return "GP";
  const major = (dev.cod >> 8) & 0x1f;
  const minor = (dev.cod >> 2) & 0x3f;
  if (major === 5) {
    if ((minor & 0x10) !== 0) return "KB";
    if ((minor & 0x20) !== 0) return "MS";
    return "HID";
  }
  if (major === 4) return "AU";
  return "BT";
}

function btHasValidRssi(rssi?: number): boolean {
  return typeof rssi === "number" && rssi !== 0 && rssi !== 127;
}

export function BluetoothPane(props: {
  ui: () => Palette;
  p: () => SystemPrefs;
  hardware?: () => HardwareInfo | undefined;
  compact?: () => boolean;
  onApply: (patch: Partial<SystemPrefs>, label: string) => void;
}) {
  const { onApply } = props;
  let autoScanStarted = false;
  let disposed = false;

  const startBtScan = async (silent = false) => {
    btErrorMsg.set("");
    const res = await host
      .call<{ ok?: boolean; error?: string; alreadyScanning?: boolean }>("ewok.bt.cmd", {
        op: "scan",
        seconds: 30,
      })
      .catch(() => null);
    await refreshBtOnly();
    if (!silent) {
      if (res?.ok) {
        onApply({}, "Scanning for Bluetooth devices…");
      } else {
        const msg = res?.error || "Bluetooth scan failed";
        btErrorMsg.set(msg);
        onApply({}, msg);
      }
    }
  };

  // On entering Bluetooth settings, immediately refresh and auto-start discovery
  // (matching macOS System Settings -> Bluetooth).
  void (async () => {
    const state = await refreshBtOnly();
    if (disposed) return;
    if (state?.available && state.powered && state.ready && !state.scanning && !autoScanStarted) {
      autoScanStarted = true;
      await startBtScan(true);
    }
  })();

  // Continuous live polling while Bluetooth pane is open:
  // 750ms cadence during active scan or pending connect/disconnect so devices
  // appear immediately as btd discovers them; 2500ms while powered & idle.
  effect(() => {
    const bt = liveBt();
    const pendingAddr = btPendingAddr();
    if (!bt.available || !bt.powered) return;
    const fast = bt.scanning || pendingAddr !== null || bt.pending > 0 || !bt.ready;
    const timer = setInterval(() => {
      if (!disposed) {
        void refreshBtOnly();
      }
    }, fast ? 750 : 2500);
    cleanup(() => {
      clearInterval(timer);
    });
  });

  cleanup(() => {
    disposed = true;
    const bt = liveBt();
    // Stop auto-started background scan when leaving the pane so radio airtime
    // isn't wasted or contending with connected HID keyboards/mice.
    if (autoScanStarted && bt.available && bt.powered && bt.scanning && !btPendingAddr()) {
      void host.call("ewok.bt.cmd", { op: "stop" }).catch(() => null);
    }
  });

  const runPowerToggle = (currentlyPowered: boolean) => {
    if (btBusy()) return;
    btBusy.set(true);
    btErrorMsg.set("");
    void (async () => {
      try {
        const op = currentlyPowered ? "close" : "open";
        const res = await host
          .call<{ ok?: boolean; error?: string }>("ewok.bt.cmd", { op })
          .catch(() => null);
        const state = await refreshBtOnly();
        onApply({}, res?.ok ? (currentlyPowered ? "Bluetooth Off" : "Bluetooth On") : res?.error || `Bluetooth ${op} failed`);
        // Just like macOS, turning Bluetooth on immediately begins scanning once ready.
        if (!currentlyPowered && res?.ok && state?.available && state.powered) {
          setTimeout(() => {
            if (disposed) return;
            void (async () => {
              const s = await refreshBtOnly();
              if (!disposed && s?.available && s.powered && s.ready && !s.scanning) {
                autoScanStarted = true;
                await startBtScan(true);
              }
            })();
          }, 900);
        }
      } finally {
        btBusy.set(false);
      }
    })();
  };

  const runScanToggle = (currentlyScanning: boolean) => {
    if (btBusy()) return;
    btBusy.set(true);
    btErrorMsg.set("");
    void (async () => {
      try {
        if (currentlyScanning) {
          autoScanStarted = false;
          const res = await host
            .call<{ ok?: boolean; error?: string }>("ewok.bt.cmd", { op: "stop" })
            .catch(() => null);
          await refreshBtOnly();
          onApply({}, res?.ok ? "Bluetooth scan stopped" : res?.error || "Stop scan failed");
        } else {
          autoScanStarted = true;
          await startBtScan(false);
        }
      } finally {
        btBusy.set(false);
      }
    })();
  };

  const runDeviceOp = (
    op: "connect" | "pair" | "disconnect" | "unpair",
    dev: LiveBtDevice,
  ) => {
    if (btPendingAddr() && btPendingAddr()?.toUpperCase() === dev.addr.toUpperCase()) return;
    btPendingAddr.set(dev.addr);
    btPendingOp.set(op);
    btPendingSinceMs = Date.now();
    btErrorMsg.set("");
    void (async () => {
      try {
        // Stop active inquiry / LE scan before initiating a connection or pairing
        // so the Raspberry Pi CYW43436 radio doesn't contend with scan windows.
        if ((op === "connect" || op === "pair") && liveBt().scanning) {
          autoScanStarted = false;
          await host.call("ewok.bt.cmd", { op: "stop" }).catch(() => null);
        }
        const res = await host
          .call<{ ok?: boolean; error?: string }>("ewok.bt.cmd", { op, addr: dev.addr })
          .catch(() => null);
        await refreshBtOnly();
        if (res?.ok) {
          const title = btDisplayName(dev);
          const msg =
            op === "disconnect"
              ? `Disconnecting ${title}…`
              : op === "unpair"
                ? `Removed ${title}`
                : op === "pair"
                  ? `Pairing ${title}…`
                  : `Connecting ${title}…`;
          onApply({}, msg);
        } else {
          btPendingAddr.set(null);
          btPendingOp.set(null);
          const err = res?.error || `Bluetooth ${op} failed`;
          btErrorMsg.set(err);
          onApply({}, err);
        }
      } catch {
        btPendingAddr.set(null);
        btPendingOp.set(null);
      }
    })();
  };

  return (
    <View style={{ flexDirection: "column", gap: 18 }}>
      {() => {
        const ui = props.ui();
        const hw = props.hardware?.();
        const compact = props.compact?.() ?? false;
        const bt = liveBt();
        const devices = liveBtDevices();
        const pendingAddr = btPendingAddr();
        const pendingOp = btPendingOp();
        const errText = btErrorMsg();

        const myDevices = devices.filter((d) => d.connected || d.paired);
        const nearbyDevices = devices.filter((d) => !d.connected && !d.paired);
        const connectedCount = myDevices.filter((d) => d.connected).length;

        const btDev = hw?.devices?.bt0;
        const btKeyb = hw?.devices?.keyb1;
        const btMouse = hw?.devices?.mouse1;

        const renderActionButton = (opts: {
          label: string;
          onPress: () => void;
          primary?: boolean;
          danger?: boolean;
          disabled?: boolean;
        }) => {
          const bg = opts.primary
            ? ui.accent
            : opts.danger
              ? "rgba(255, 69, 58, 0.14)"
              : ui.control;
          const fg = opts.primary
            ? "#ffffff"
            : opts.danger
              ? "#FF453A"
              : ui.text;
          return (
            <Button
              onPress={() => {
                if (!opts.disabled) opts.onPress();
              }}
              hoverStyle={{ opacity: opts.disabled ? 0.65 : 0.86 }}
              style={{
                flexShrink: 0,
                paddingHorizontal: 12,
                paddingVertical: 6,
                borderRadius: 8,
                backgroundColor: bg,
                borderWidth: opts.primary ? 0 : 1,
                borderColor: opts.danger ? "rgba(255, 69, 58, 0.28)" : ui.hairline,
                opacity: opts.disabled ? 0.65 : 1,
              }}
            >
              <Text style={{ fontSize: 12, fontWeight: "600", color: fg }}>{opts.label}</Text>
            </Button>
          );
        };

        const renderDeviceRow = (dev: LiveBtDevice, idx: number, total: number, isMyDevice: boolean) => {
          const kind = btDeviceKind(dev);
          const badge = btDeviceBadge(dev);
          const hasName = btDeviceHasName(dev);
          const displayTitle = btDisplayName(dev);
          const isPending = pendingAddr !== null && pendingAddr.toUpperCase() === dev.addr.toUpperCase();
          const showRssi = btHasValidRssi(dev.rssi);
          const connectOp: "connect" | "pair" = dev.le || dev.paired ? "connect" : "pair";

          const isA2dpTarget =
            Boolean(bt.a2dpActive) &&
            Boolean(bt.a2dpAddr) &&
            bt.a2dpAddr!.toUpperCase() === dev.addr.toUpperCase();

          const statusText = isPending
            ? pendingOp === "disconnect"
              ? "Disconnecting…"
              : pendingOp === "unpair"
                ? "Forgetting…"
                : pendingOp === "pair"
                  ? "Pairing…"
                  : "Connecting…"
            : dev.connected
              ? isA2dpTarget
                ? `${bt.a2dpStreaming ? "Streaming Audio" : "Connected · Audio"}${bt.a2dpKbps ? ` (${bt.a2dpKbps} kbps SBC)` : ""}`
                : "Connected"
              : isMyDevice
                ? dev.present === false
                  ? "Not Connected · Offline"
                  : "Not Connected"
                : kind || (dev.le ? "BLE Device" : "Bluetooth");

          const statusColor = isPending
            ? ui.accent
            : dev.connected
              ? "#34C759"
              : ui.secondary;

          const detailParts: string[] = [];
          if (isMyDevice && kind) detailParts.push(kind);
          if (!hasName) {
            detailParts.push(bt.scanning ? "Resolving name…" : dev.addr);
          }
          if (showRssi) detailParts.push(`${dev.rssi} dBm`);
          const metaLine = detailParts.join(" · ");

          return (
            <View
              key={dev.addr}
              style={{
                minHeight: 58,
                paddingHorizontal: compact ? 14 : 18,
                paddingVertical: 10,
                flexDirection: "row",
                alignItems: "center",
                justifyContent: "space-between",
                borderBottomWidth: idx < total - 1 ? 1 : 0,
                borderColor: ui.hairline,
                gap: 12,
              }}
            >
              <View style={{ flexDirection: "row", alignItems: "center", gap: 11, flex: 1, minWidth: 0 }}>
                <View
                  style={{
                    width: 34,
                    height: 34,
                    borderRadius: 9,
                    backgroundColor: dev.connected ? ui.accent : ui.control,
                    alignItems: "center",
                    justifyContent: "center",
                    flexShrink: 0,
                  }}
                >
                  <Text
                    style={{
                      fontSize: 11,
                      fontWeight: "700",
                      color: dev.connected ? "#ffffff" : ui.secondary,
                    }}
                  >
                    {badge}
                  </Text>
                </View>

                <View style={{ flex: 1, minWidth: 0, gap: 2 }}>
                  <Text
                    style={{
                      fontSize: 14,
                      fontWeight: "600",
                      color: ui.text,
                      numberOfLines: 1,
                      textOverflow: "ellipsis",
                    }}
                  >
                    {displayTitle}
                  </Text>
                  <View style={{ flexDirection: "row", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                    <Text style={{ fontSize: 12, fontWeight: dev.connected || isPending ? "600" : "400", color: statusColor }}>
                      {statusText}
                    </Text>
                    {metaLine ? (
                      <Text
                        style={{
                          fontSize: 12,
                          color: ui.muted,
                          numberOfLines: 1,
                          textOverflow: "ellipsis",
                        }}
                      >
                        {`· ${metaLine}`}
                      </Text>
                    ) : null}
                  </View>
                </View>
              </View>

              <View style={{ flexDirection: "row", alignItems: "center", gap: 8, flexShrink: 0 }}>
                {showRssi ? (
                  <SignalBars
                    bars={rssiToBars(dev.rssi)}
                    color={dev.connected ? "#34C759" : ui.secondary}
                    muted={ui.control}
                  />
                ) : null}

                {dev.connected ? (
                  renderActionButton({
                    label: isPending && pendingOp === "disconnect" ? "Disconnecting…" : "Disconnect",
                    disabled: isPending,
                    onPress: () => runDeviceOp("disconnect", dev),
                  })
                ) : (
                  renderActionButton({
                    label: isPending
                      ? pendingOp === "pair"
                        ? "Pairing…"
                        : "Connecting…"
                      : connectOp === "pair"
                        ? "Pair"
                        : "Connect",
                    primary: true,
                    disabled: isPending,
                    onPress: () => runDeviceOp(connectOp, dev),
                  })
                )}

                {isMyDevice
                  ? renderActionButton({
                      label: isPending && pendingOp === "unpair" ? "…" : "Forget",
                      danger: true,
                      disabled: isPending,
                      onPress: () => runDeviceOp("unpair", dev),
                    })
                  : null}
              </View>
            </View>
          );
        };

        return (
          <View style={{ flexDirection: "column", gap: 18 }}>
            {/* Top Bluetooth Power & Live Status Card */}
            <View style={{ flexDirection: "column", gap: 8 }}>
              <View
                style={{
                  backgroundColor: ui.card,
                  borderRadius: 12,
                  borderWidth: 1,
                  borderColor: ui.hairline,
                  overflow: "hidden",
                }}
              >
                <View
                  style={{
                    minHeight: 54,
                    paddingHorizontal: compact ? 16 : 20,
                    paddingVertical: 12,
                    flexDirection: "row",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: 14,
                  }}
                >
                  <View style={{ flex: 1, minWidth: 0, gap: 3 }}>
                    <Text style={{ fontSize: 15, fontWeight: "600", color: ui.text }}>Bluetooth</Text>
                    <View style={{ flexDirection: "row", alignItems: "center", gap: 6 }}>
                      {bt.available && bt.powered && bt.scanning ? (
                        <View
                          style={{
                            width: 7,
                            height: 7,
                            borderRadius: 3.5,
                            backgroundColor: ui.accent,
                          }}
                        />
                      ) : null}
                      <Text style={{ fontSize: 13, lineHeight: 18, color: ui.secondary }}>
                        {!bt.available
                          ? "Unavailable (/dev/bt0 not mounted)"
                          : bt.powered
                            ? bt.scanning
                              ? `Scanning nearby devices… (${nearbyDevices.length} found)`
                              : bt.ready
                                ? connectedCount > 0
                                  ? `On · ${connectedCount} device${connectedCount > 1 ? "s" : ""} connected`
                                  : `On · Ready${bt.leSupported ? " (Classic + BLE)" : " (/dev/bt0)"}`
                                : "Powering on controller…"
                            : "Off"}
                      </Text>
                    </View>
                  </View>
                  {bt.available ? (
                    <SettingsSwitch
                      ui={ui}
                      on={bt.powered}
                      onToggle={() => runPowerToggle(bt.powered)}
                    />
                  ) : (
                    renderActionButton({
                      label: "Refresh",
                      onPress: () => void refreshBtOnly(),
                    })
                  )}
                </View>
              </View>
              {errText ? (
                <Text style={{ fontSize: 12, lineHeight: 17, color: "#FF453A", paddingHorizontal: 6 }}>
                  {errText}
                </Text>
              ) : (
                <Text style={{ fontSize: 12, lineHeight: 17, color: ui.muted, paddingHorizontal: 6 }}>
                  {bt.available
                    ? "Devices appear automatically as they are discovered. Use Connect / Disconnect on any keyboard or mouse."
                    : bt.reason || "No Bluetooth controller detected (/dev/bt0 not mounted on this platform)."}
                </Text>
              )}
            </View>

            {/* Section 1: MY DEVICES (Connected & Paired, macOS-style) */}
            {bt.available && bt.powered ? (
              <View style={{ flexDirection: "column", gap: 8 }}>
                <Text style={{ fontSize: 13, fontWeight: "600", color: ui.secondary, paddingLeft: 4 }}>
                  MY DEVICES
                </Text>
                <View
                  style={{
                    backgroundColor: ui.card,
                    borderRadius: 12,
                    borderWidth: 1,
                    borderColor: ui.hairline,
                    overflow: "hidden",
                  }}
                >
                  {myDevices.length === 0 ? (
                    <View style={{ paddingHorizontal: compact ? 16 : 20, paddingVertical: 14 }}>
                      <Text style={{ fontSize: 13, lineHeight: 18, color: ui.muted }}>
                        No paired devices yet. Click Connect or Pair on a nearby device below.
                      </Text>
                    </View>
                  ) : (
                    myDevices.map((dev, idx) => renderDeviceRow(dev, idx, myDevices.length, true))
                  )}
                </View>
              </View>
            ) : null}

            {/* Section 2: NEARBY DEVICES (Live Streaming Scan Results) */}
            {bt.available && bt.powered ? (
              <View style={{ flexDirection: "column", gap: 8 }}>
                <View
                  style={{
                    flexDirection: "row",
                    alignItems: "center",
                    justifyContent: "space-between",
                    paddingHorizontal: 4,
                    gap: 8,
                  }}
                >
                  <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
                    <Text style={{ fontSize: 13, fontWeight: "600", color: ui.secondary }}>
                      NEARBY DEVICES
                    </Text>
                    {bt.scanning ? (
                      <Text style={{ fontSize: 12, fontWeight: "500", color: ui.accent }}>
                        Scanning…
                      </Text>
                    ) : null}
                  </View>
                  <View style={{ flexDirection: "row", gap: 6 }}>
                    {renderActionButton({
                      label: "Refresh",
                      onPress: () => void refreshBtOnly(),
                    })}
                    {renderActionButton({
                      label: bt.scanning ? "Stop Scan" : "Scan",
                      primary: !bt.scanning,
                      disabled: btBusy(),
                      onPress: () => runScanToggle(bt.scanning),
                    })}
                  </View>
                </View>
                <View
                  style={{
                    backgroundColor: ui.card,
                    borderRadius: 12,
                    borderWidth: 1,
                    borderColor: ui.hairline,
                    overflow: "hidden",
                  }}
                >
                  {nearbyDevices.length === 0 ? (
                    <View style={{ paddingHorizontal: compact ? 16 : 20, paddingVertical: 14 }}>
                      <Text style={{ fontSize: 13, lineHeight: 18, color: ui.muted }}>
                        {bt.scanning
                          ? "Searching for nearby Bluetooth keyboards, mice, and peripherals…"
                          : "No nearby devices found. Put your device in pairing mode and click Scan."}
                      </Text>
                    </View>
                  ) : (
                    nearbyDevices.map((dev, idx) => renderDeviceRow(dev, idx, nearbyDevices.length, false))
                  )}
                </View>
              </View>
            ) : null}

            {/* Section 3: Bluetooth Controller Hardware Info */}
            <View style={{ flexDirection: "column", gap: 8 }}>
              <Text style={{ fontSize: 13, fontWeight: "600", color: ui.secondary, paddingLeft: 4 }}>
                BLUETOOTH CONTROLLER HARDWARE
              </Text>
              <View
                style={{
                  backgroundColor: ui.card,
                  borderRadius: 12,
                  borderWidth: 1,
                  borderColor: ui.hairline,
                  overflow: "hidden",
                }}
              >
                {[
                  [
                    "HCI Adapter",
                    btDev?.present
                      ? friendlyDriverName(btDev.driver, "/dev/bt0")
                      : bt.available
                        ? "btd (/dev/bt0)"
                        : "Not Mounted",
                  ],
                  [
                    "Radio Capabilities",
                    !bt.available
                      ? "Unavailable"
                      : bt.leSupported
                        ? "Classic BR/EDR + BLE HOGP"
                        : "Classic BR/EDR",
                  ],
                  [
                    "BT Keyboard Input",
                    bt.available
                      ? btKeyb?.present
                        ? `Direct HID (/dev/bt0) · Fallback ${btKeyb.path}`
                        : "Direct HID (/dev/bt0)"
                      : "Not Mounted",
                  ],
                  [
                    "BT Mouse Bridge",
                    btMouse?.present ? `Active (${btMouse.path})` : "Not Mounted (/dev/mouse1)",
                  ],
                  [
                    "BT Audio (A2DP)",
                    !bt.available
                      ? "Unavailable"
                      : bt.a2dpActive
                        ? `${bt.a2dpStreaming ? "Streaming" : "Connected"} · ${bt.a2dpName || bt.a2dpAddr} (SBC ${bt.a2dpKbps || 328} kbps @ ${bt.a2dpRate || 48000} Hz)`
                        : "Ready (A2DP 1.3 SBC Source -> audiod)",
                  ],
                ].map(([label, val], idx, arr) => (
                  <KeyValueRow
                    key={label}
                    ui={ui}
                    label={label}
                    value={val}
                    compact={compact}
                    last={idx === arr.length - 1}
                  />
                ))}
              </View>
            </View>
          </View>
        );
      }}
    </View>
  );
}

export function AboutPane(props: {
  ui: Palette;
  display: DisplayInfo;
  gpu: GpuInfo;
  hardware?: HardwareInfo;
  shellMode: "desktop" | "mobile" | "loading";
  onRefreshHardware?: () => void;
  compact?: boolean;
}) {
  const { ui, display: d, gpu: g, hardware: hw, shellMode, onRefreshHardware, compact = false } = props;
  const curW = d.physicalWidth ?? d.width ?? 800;
  const curH = d.physicalHeight ?? d.height ?? 480;
  const scale = d.scale ?? 1;

  const board = hw?.board;
  const cpu = hw?.cpu;
  const mem = hw?.mem;
  const devs = hw?.devices ?? {};
  const clocks = board?.clocksMHz ?? {};
  const net = liveNet();
  const wifi = liveWifi();
  const bt = liveBt();

  const modelName = board?.model || (hw?.machine ? `EwokOS (${hw.machine})` : "EwokOS Device");
  const socName = board?.soc || `${(hw?.arch ?? "aarch64").toUpperCase()} Processor`;
  const cores = cpu?.cores ?? 0;
  const armMHz = clocks.arm ?? 0;
  const v3dMHz = clocks.v3d ?? (g.clockMHz && g.clockMHz > 0 ? g.clockMHz : 0);
  const g2dActive = Boolean(g.g2dAvailable || g.g2dAccel);

  const usedBytes = mem?.used ?? 0;
  const managedBytes = mem?.managed ?? 0;
  const memPct = managedBytes > 0 ? Math.min(100, Math.round((usedBytes * 100) / managedBytes)) : 0;

  const clockSummaryParts: string[] = [];
  if (clocks.arm) clockSummaryParts.push(`ARM ${clocks.arm} MHz`);
  if (clocks.core) clockSummaryParts.push(`Core ${clocks.core} MHz`);
  if (clocks.sdram) clockSummaryParts.push(`SDRAM ${clocks.sdram} MHz`);
  if (clocks.emmc) clockSummaryParts.push(`eMMC ${clocks.emmc} MHz`);

  const processorRows: Array<[string, string]> = [
    [
      "Platform / Board",
      `${modelName}${board?.revisionHex ? ` (${board.revisionHex})` : ""}`,
    ],
    [
      "Processor / SoC",
      `${socName}${cores > 0 ? ` · ${cores} Cores` : ""}`,
    ],
    [
      "Architecture",
      `${hw?.arch ?? "aarch64"} · ${hw?.pageSizeKb ?? 4} KB pages · ${hw?.machine ?? "ewokos"}`,
    ],
  ];
  if (clockSummaryParts.length > 0) {
    processorRows.push(["System Clocks", clockSummaryParts.join(" · ")]);
  }
  if (typeof board?.tempC === "number" || typeof board?.coreVoltageV === "number") {
    const parts: string[] = [];
    if (typeof board?.tempC === "number") {
      parts.push(
        `${board.tempC.toFixed(1)} °C${typeof board.tempMaxC === "number" ? ` (max ${board.tempMaxC.toFixed(0)} °C)` : ""}`,
      );
    }
    if (typeof board?.coreVoltageV === "number") parts.push(`Core ${board.coreVoltageV.toFixed(2)} V`);
    if (typeof board?.sdramVoltageV === "number") parts.push(`SDRAM ${board.sdramVoltageV.toFixed(2)} V`);
    processorRows.push(["Thermals & Power", parts.join(" · ")]);
  }
  if (mem?.phyTotal) {
    processorRows.push([
      "Physical Memory",
      `${formatBytes(mem.phyTotal)} total · ${formatBytes(mem.managed)} OS${mem.firmware ? ` · ${formatBytes(mem.firmware)} GPU/FW` : ""}`,
    ]);
    processorRows.push([
      "Memory Usage",
      `${formatBytes(mem.used)} used (${memPct}%) · ${formatBytes(mem.free)} free · SHM ${formatBytes(mem.shm)}`,
    ]);
  }

  const inputBadges: string[] = [];
  if (devs.keyb0?.present) inputBadges.push("USB Kbd");
  if (devs.keyb1?.present) inputBadges.push("BT Kbd");
  if (devs.mouse0?.present || devs.mouse1?.present) inputBadges.push("Mouse");
  if (devs.touch0?.present) inputBadges.push("Touch");
  if (devs.hid0?.present) inputBadges.push("USB HID");

  const gpuSummary = v3dMHz > 0
    ? `VideoCore V3D @ ${v3dMHz} MHz${board?.gpuMemBytes ? ` · ${formatBytes(board.gpuMemBytes)}` : ""}${g2dActive ? " + G2D" : ""}`
    : g2dActive
      ? `G2D Hardware Accelerated${g.gpuVersion ? ` v${g.gpuVersion}` : ""}`
      : "Software Compositor (NEON)";

  const netLinkNode = devs.wl0?.present ? devs.wl0 : devs.eth0?.present ? devs.eth0 : devs.net0;
  const netSummary = netLinkNode?.present
    ? `${friendlyDriverName(netLinkNode.driver, netLinkNode.path)}${net.ip ? ` · ${net.ip}` : ""}`
    : wifi.available
      ? `Wi-Fi${net.ip ? ` · ${net.ip}` : ""}`
      : net.available
        ? `${net.linkDev || "/dev/net0"}${net.ip ? ` · ${net.ip}` : ""}`
        : "Offline";

  const soundSummary = devs.sound0?.present
    ? `${friendlyDriverName(devs.sound0.driver, "/dev/sound0")}${devs.audio?.present ? " · audiod 48 kHz" : ""}`
    : devs.audio?.present
      ? "audiod Mixer (/dev/audio)"
      : "Not Mounted";

  const btSummary = devs.bt0?.present || bt.available
    ? `${bt.ready ? "Ready" : bt.powered ? "On" : "Mounted"}${bt.leSupported ? " (Classic + BLE)" : ""} · /dev/bt0`
    : "Not Mounted";

  const hardwareRows: Array<[string, string]> = [
    ["Graphics / GPU", gpuSummary],
    [
      "Display",
      `${curW} × ${curH} @${scale}x${devs.disp0?.driver ? ` · ${devs.disp0.driver.split("/").pop()}` : ""}`,
    ],
    ["Sound Card", soundSummary],
    ["Network Adapter", netSummary],
    ["Bluetooth", btSummary],
    ["Input Devices", inputBadges.length > 0 ? inputBadges.join(" · ") : "None Detected"],
  ];
  if (board?.serial) {
    hardwareRows.push([
      "Hardware Serial",
      `${board.serial}${board.manufacturer ? ` · ${board.manufacturer}` : ""}`,
    ]);
  }
  if (board?.firmwareRevisionHex || hw?.mmio?.phyBase) {
    const fwParts: string[] = [];
    if (board?.firmwareRevisionHex) fwParts.push(`FW ${board.firmwareRevisionHex}`);
    if (hw?.mmio?.phyBase) fwParts.push(`MMIO ${hw.mmio.phyBase}`);
    hardwareRows.push(["Firmware & MMIO", fwParts.join(" · ")]);
  }

  const softwareRows: Array<[string, string]> = [
    ["Operating System", "EwokOS 1.3 (Micro-Kernel)"],
    ["Compositor", `deskd (Desk Protocol v${g.deskVersion ?? "1.3"})`],
    ["Interface Mode", shellMode === "desktop" ? "Desktop" : "Mobile / Pad"],
    ["App Runtime", hw?.runtime?.zygoteActive ? "Pure Native /bin/nsh (Zygote COW)" : "Pure Native /bin/nsh"],
  ];
  if (cpu?.uptimeSec !== undefined) {
    softwareRows.push([
      "Uptime & Tasks",
      `${formatUptime(cpu.uptimeSec)} · ${cpu.taskCount ?? 0} tasks (${cpu.procCount ?? 0} procs)`,
    ]);
  }

  const renderCard = (title: string, rows: Array<[string, string]>) => (
    <View style={{ flexDirection: "column", gap: 8 }}>
      <Text style={{ fontSize: 13, fontWeight: "600", color: ui.secondary, paddingLeft: 4 }}>
        {title}
      </Text>
      <View
        style={{
          backgroundColor: ui.card,
          borderRadius: 12,
          borderWidth: 1,
          borderColor: ui.hairline,
          overflow: "hidden",
        }}
      >
        {rows.map(([label, val], idx) => (
          <KeyValueRow
            key={label}
            ui={ui}
            label={label}
            value={val}
            compact={compact}
            last={idx === rows.length - 1}
          />
        ))}
      </View>
    </View>
  );

  const heroSub = [
    socName,
    cores > 0 ? `${cores}C${armMHz > 0 ? ` @ ${armMHz} MHz` : ""}` : "",
    mem?.phyTotal ? formatBytes(mem.phyTotal) : "",
  ]
    .filter(Boolean)
    .join(" · ");

  return (
    <View style={{ flexDirection: "column", gap: 18 }}>
      <View
        style={{
          backgroundColor: ui.card,
          borderRadius: 12,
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
            width: 50,
            height: 50,
            borderRadius: 14,
            backgroundColor: ui.accent,
            alignItems: "center",
            justifyContent: "center",
            flexShrink: 0,
          }}
        >
          <Image src={EWOK_LOGO} style={{ width: 34, height: 34, tintColor: ui.onAccent }} />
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
            {modelName}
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
            {heroSub || "EwokOS 1.3 · AArch64 Micro-Kernel OS"}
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

      {renderCard("PROCESSOR & MEMORY", processorRows)}
      {renderCard("HARDWARE SUBSYSTEMS", hardwareRows)}
      {renderCard("SOFTWARE & RUNTIME", softwareRows)}
    </View>
  );
}
