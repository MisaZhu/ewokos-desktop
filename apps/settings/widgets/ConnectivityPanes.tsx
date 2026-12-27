// Apple-style Network / Wi-Fi (/dev/net0, /dev/wl0), Bluetooth (/dev/bt0), and About panes.

import { host, Image, signal, Text, View } from "nsh";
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
} from "../service/settingsService";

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
  reason?: string;
}

export interface LiveBtDevice {
  addr: string;
  name: string;
  cod: number;
  rssi: number;
  connected: boolean;
  paired: boolean;
  le?: boolean;
  appearance?: number;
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
const probeMsg = signal<string>("");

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

export function BluetoothPane(props: {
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

  const bt = liveBt();
  const devices = liveBtDevices();

  const runBtOp = (op: string, addr?: string, label?: string) => {
    if (btBusy() || !bt.available) return;
    btBusy.set(true);
    void (async () => {
      try {
        const res = await host
          .call<{ ok?: boolean; error?: string }>("ewok.bt.cmd", addr ? { op, addr } : { op })
          .catch(() => null);
        await refreshConnectivity();
        onApply({}, res?.ok ? label || `Bluetooth: ${op}` : res?.error || `Bluetooth ${op} failed`);
        // Follow up automatically for asynchronous HCI scan/connect/pair/open ops.
        if (op === "scan" || op === "connect" || op === "pair" || op === "open") {
          setTimeout(() => void refreshConnectivity(), 2200);
          setTimeout(() => void refreshConnectivity(), 5200);
        }
      } finally {
        btBusy.set(false);
      }
    })();
  };

  const btDev = hw?.devices?.bt0;
  const btKeyb = hw?.devices?.keyb1;
  const btMouse = hw?.devices?.mouse1;

  return (
    <View style={{ flexDirection: "column", gap: 18 }}>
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
                minHeight: 52,
                paddingHorizontal: compact ? 16 : 20,
                paddingVertical: 12,
                flexDirection: "row",
                alignItems: "center",
                justifyContent: "space-between",
                gap: 14,
              }}
            >
            <View style={{ flex: 1, minWidth: 0, gap: 2 }}>
              <Text style={{ fontSize: 15, fontWeight: "500", color: ui.text }}>Bluetooth</Text>
              <Text style={{ fontSize: 13, lineHeight: 18, color: ui.secondary }}>
                {!bt.available
                  ? "Unavailable (/dev/bt0 not mounted)"
                  : bt.powered
                    ? bt.scanning
                      ? "On · Scanning nearby devices…"
                      : bt.ready
                        ? `On · Ready${bt.leSupported ? " (Classic + BLE)" : " (/dev/bt0)"}`
                        : "Powering on…"
                    : "Off"}
              </Text>
            </View>
            {bt.available ? (
              <SettingsSwitch
                ui={ui}
                on={bt.powered}
                onToggle={() =>
                  runBtOp(bt.powered ? "close" : "open", undefined, bt.powered ? "Bluetooth Off" : "Bluetooth On")
                }
              />
            ) : (
              <Button
                onPress={() => void refreshConnectivity()}
                style={{
                  flexShrink: 0,
                  paddingHorizontal: 12,
                  paddingVertical: 6,
                  borderRadius: 8,
                  backgroundColor: ui.control,
                }}
              >
                <Text style={{ fontSize: 13, fontWeight: "500", color: ui.text }}>Refresh</Text>
              </Button>
            )}
          </View>
        </View>
        <Text style={{ fontSize: 12, lineHeight: 17, color: ui.muted, paddingHorizontal: 6 }}>
          {bt.available
            ? "Connected to real EwokOS btd HCI daemon (/dev/bt0). Tap a discovered keyboard or mouse to pair & connect."
            : bt.reason || "No Bluetooth controller detected (/dev/bt0 not mounted on this platform)."}
        </Text>
      </View>

      {bt.available && bt.powered ? (
        <View style={{ flexDirection: "column", gap: 8 }}>
          <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", paddingHorizontal: 4 }}>
            <Text style={{ fontSize: 13, fontWeight: "600", color: ui.secondary }}>DEVICES</Text>
            <View style={{ flexDirection: "row", gap: 6 }}>
              <Button
                onPress={() => void refreshConnectivity()}
                style={{
                  paddingHorizontal: 10,
                  paddingVertical: 5,
                  borderRadius: 7,
                  backgroundColor: ui.control,
                }}
              >
                <Text style={{ fontSize: 12, fontWeight: "500", color: ui.text }}>Refresh</Text>
              </Button>
              <Button
                onPress={() => runBtOp(bt.scanning ? "stop" : "scan", undefined, bt.scanning ? "Scan stopped" : "Scanning…")}
                style={{
                  paddingHorizontal: 10,
                  paddingVertical: 5,
                  borderRadius: 7,
                  backgroundColor: ui.control,
                }}
              >
                <Text style={{ fontSize: 12, fontWeight: "500", color: ui.text }}>
                  {bt.scanning ? "Stop Scan" : "Scan"}
                </Text>
              </Button>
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
            {devices.length === 0 ? (
              <View style={{ paddingHorizontal: compact ? 14 : 16, paddingVertical: 14 }}>
                <Text style={{ fontSize: 13, lineHeight: 18, color: ui.muted }}>
                  {bt.scanning ? "Searching for nearby Bluetooth devices…" : "No Bluetooth devices discovered yet. Tap Scan."}
                </Text>
              </View>
            ) : (
              devices.map((dev, idx) => {
                const kind = btDeviceKind(dev);
                // BLE devices perform connect + pair + HOGP subscribe via `connect`;
                // classic devices pair first if not yet bonded.
                const actionOp = dev.connected
                  ? "disconnect"
                  : dev.le || dev.paired
                    ? "connect"
                    : "pair";
                return (
                  <Button
                    key={dev.addr}
                    onPress={() =>
                      runBtOp(
                        actionOp,
                        dev.addr,
                        dev.connected ? `Disconnected ${dev.name}` : `Connecting ${dev.name}`,
                      )
                    }
                    hoverStyle={{ backgroundColor: ui.rowHover }}
                    style={{
                      minHeight: 52,
                      paddingHorizontal: compact ? 16 : 20,
                      paddingVertical: 10,
                      flexDirection: "row",
                      alignItems: "center",
                      justifyContent: "space-between",
                      borderBottomWidth: idx < devices.length - 1 ? 1 : 0,
                      borderColor: ui.hairline,
                      backgroundColor: "transparent",
                      gap: 12,
                    }}
                  >
                    <View style={{ flex: 1, minWidth: 0, gap: 2 }}>
                      <Text
                        style={{
                          fontSize: 14,
                          fontWeight: "500",
                          color: ui.text,
                          numberOfLines: 1,
                          textOverflow: "ellipsis",
                        }}
                      >
                        {dev.name}
                      </Text>
                      <Text style={{ fontSize: 12, color: ui.secondary }}>
                        {`${dev.addr}${kind ? ` · ${kind}` : ""}${dev.paired ? " · Paired" : ""}${dev.rssi && dev.rssi !== 127 ? ` · ${dev.rssi} dBm` : ""}`}
                      </Text>
                    </View>
                    <Text
                      style={{
                        flexShrink: 0,
                        fontSize: 13,
                        fontWeight: "500",
                        color: dev.connected ? ui.accent : ui.muted,
                      }}
                    >
                      {dev.connected ? "Connected" : dev.paired || dev.le ? "Connect" : "Pair"}
                    </Text>
                  </Button>
                );
              })
            )}
          </View>
        </View>
      ) : null}

      {/* Bluetooth Controller Hardware Info */}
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
              btDev?.present ? friendlyDriverName(btDev.driver, "/dev/bt0") : bt.available ? "btd (/dev/bt0)" : "Not Mounted",
            ],
            [
              "Radio Capabilities",
              !bt.available ? "Unavailable" : bt.leSupported ? "Classic BR/EDR + BLE HOGP" : "Classic BR/EDR",
            ],
            [
              "BT Keyboard Bridge",
              btKeyb?.present ? `Active (${btKeyb.path})` : "Not Mounted (/dev/keyb1)",
            ],
            [
              "BT Mouse Bridge",
              btMouse?.present ? `Active (${btMouse.path})` : "Not Mounted (/dev/mouse1)",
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
