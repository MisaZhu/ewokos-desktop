// os.widget.Weather — iOS-inspired Atmospheric Weather Squircle Widget.
// Embeddable via `<Widget id="os.widget.Weather" params={{ scene: "rain", city: "上海" }} />`
// and launchable standalone as a Desktop widget.

import { cleanup, host, Image, signal, Text, View } from "nsh";
import { Window } from "nsh/desktop";
import { useEntityControl } from "../shared/control";
import { type EmbeddedComponentProps, mountIfRoot } from "../shared/embed";
import {
  createWeatherService,
  WEATHER_ORDER,
  WEATHER_SPECS,
  type WeatherId,
  weatherService,
} from "./weather-service/WeatherService";

const SVG_SIZE = 340;
const SVG_RADIUS = 68;
const SIZE = 200;
const RADIUS = 40;

const svgUri = (svg: string) => `data:image/svg+xml,${encodeURIComponent(svg)}`;

function makeSkySvg(stops: [string, string, string], midLayer: string, glossOpacity: number): string {
  const [c0, c1, c2] = stops;
  return svgUri(
    `<svg xmlns="http://www.w3.org/2000/svg" width="${SVG_SIZE}" height="${SVG_SIZE}" viewBox="0 0 ${SVG_SIZE} ${SVG_SIZE}">` +
      `<defs>` +
      `<clipPath id="card"><rect x="0" y="0" width="${SVG_SIZE}" height="${SVG_SIZE}" rx="${SVG_RADIUS}" ry="${SVG_RADIUS}"/></clipPath>` +
      `<linearGradient id="sky" x1="0" y1="0" x2="0" y2="1">` +
      `<stop offset="0%" stop-color="${c0}"/>` +
      `<stop offset="56%" stop-color="${c1}"/>` +
      `<stop offset="100%" stop-color="${c2}"/>` +
      `</linearGradient>` +
      `<linearGradient id="vignette" x1="0" y1="0" x2="0" y2="1">` +
      `<stop offset="0%" stop-color="#000000" stop-opacity="0.02"/>` +
      `<stop offset="100%" stop-color="#000000" stop-opacity="0.16"/>` +
      `</linearGradient>` +
      `<radialGradient id="spec" cx="28%" cy="12%" r="62%">` +
      `<stop offset="0%" stop-color="#FFFFFF" stop-opacity="${glossOpacity}"/>` +
      `<stop offset="72%" stop-color="#FFFFFF" stop-opacity="0"/>` +
      `</radialGradient>` +
      `<radialGradient id="solarBloom" gradientUnits="userSpaceOnUse" cx="258" cy="54" r="175">` +
      `<stop offset="0%" stop-color="#FFFDE0" stop-opacity="0.58"/>` +
      `<stop offset="28%" stop-color="#FDE68A" stop-opacity="0.28"/>` +
      `<stop offset="62%" stop-color="#FDE047" stop-opacity="0.08"/>` +
      `<stop offset="100%" stop-color="#FDE047" stop-opacity="0"/>` +
      `</radialGradient>` +
      `<radialGradient id="snowGlow" gradientUnits="userSpaceOnUse" cx="242" cy="236" r="130">` +
      `<stop offset="0%" stop-color="#FFFFFF" stop-opacity="0.20"/>` +
      `<stop offset="55%" stop-color="#E0F2FE" stop-opacity="0.08"/>` +
      `<stop offset="100%" stop-color="#FFFFFF" stop-opacity="0"/>` +
      `</radialGradient>` +
      `<radialGradient id="lunarBloom" gradientUnits="userSpaceOnUse" cx="254" cy="60" r="148">` +
      `<stop offset="0%" stop-color="#DBEAFE" stop-opacity="0.26"/>` +
      `<stop offset="48%" stop-color="#93C5FD" stop-opacity="0.09"/>` +
      `<stop offset="100%" stop-color="#93C5FD" stop-opacity="0"/>` +
      `</radialGradient>` +
      `<linearGradient id="nordicMist" x1="0" y1="0" x2="0" y2="1">` +
      `<stop offset="0%" stop-color="#FFFFFF" stop-opacity="0.24"/>` +
      `<stop offset="100%" stop-color="#FFFFFF" stop-opacity="0"/>` +
      `</linearGradient>` +
      `<linearGradient id="topRim" x1="0" y1="0" x2="0" y2="1">` +
      `<stop offset="0%" stop-color="#FFFFFF" stop-opacity="0.40"/>` +
      `<stop offset="28%" stop-color="#FFFFFF" stop-opacity="0.16"/>` +
      `<stop offset="100%" stop-color="#FFFFFF" stop-opacity="0.08"/>` +
      `</linearGradient>` +
      `</defs>` +
      `<g clip-path="url(#card)">` +
      `<rect x="0" y="0" width="${SVG_SIZE}" height="${SVG_SIZE}" fill="url(#sky)"/>` +
      midLayer +
      `<rect x="0" y="0" width="${SVG_SIZE}" height="${SVG_SIZE}" fill="url(#spec)"/>` +
      `<rect x="0" y="0" width="${SVG_SIZE}" height="${SVG_SIZE}" fill="url(#vignette)"/>` +
      `</g>` +
      `<rect x="0.75" y="0.75" width="${SVG_SIZE - 1.5}" height="${SVG_SIZE - 1.5}" rx="${SVG_RADIUS - 0.75}" ry="${SVG_RADIUS - 0.75}" fill="none" stroke="url(#topRim)" stroke-width="1.5"/>` +
      `</svg>`,
  );
}

const LOCATION_ARROW_SVG = svgUri(
  `<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="#FFFFFF">` +
    `<path d="M20.4 3.6L3.6 10.6l.2.9 6.7 2.1 2.1 6.7.9.2L20.4 3.6z" fill-opacity="0.96"/>` +
    `</svg>`,
);

const ART: Record<WeatherId, { skySvg: string; emblemSvg: string }> = {
  sunny: {
    skySvg: makeSkySvg(
      ["#1B78E6", "#2468CF", "#14499E"],
      `<rect x="0" y="0" width="${SVG_SIZE}" height="${SVG_SIZE}" fill="url(#solarBloom)"/>`,
      0.14,
    ),
    emblemSvg: svgUri(
      `<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 24 24" fill="none">` +
        `<circle cx="12" cy="12" r="5.4" fill="#FFD60A"/>` +
        `<g stroke="#FFE566" stroke-width="2" stroke-linecap="round">` +
        `<line x1="12" y1="2.2" x2="12" y2="4.8"/><line x1="12" y1="19.2" x2="12" y2="21.8"/>` +
        `<line x1="2.2" y1="12" x2="4.8" y2="12"/><line x1="19.2" y1="12" x2="21.8" y2="12"/>` +
        `<line x1="5.1" y1="5.1" x2="7" y2="7"/><line x1="17" y1="17" x2="18.9" y2="18.9"/>` +
        `<line x1="18.9" y1="5.1" x2="17" y2="7"/><line x1="7" y1="17" x2="5.1" y2="18.9"/>` +
        `</g></svg>`,
    ),
  },
  rain: {
    skySvg: makeSkySvg(
      ["#485B73", "#2F3E52", "#1C2633"],
      `<path d="M-20 108 Q74 56 168 98 T344 86 L344 178 L-20 178 Z" fill="url(#nordicMist)"/>`,
      0.10,
    ),
    emblemSvg: svgUri(
      `<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 24 24" fill="none">` +
        `<path d="M7.2 15.2h9.4a3.6 3.6 0 0 0 .35-7.18A4.8 4.8 0 0 0 7.6 7.4 3.3 3.3 0 0 0 7.2 15.2z" fill="#FFFFFF"/>` +
        `<g stroke="#64D2FF" stroke-width="2" stroke-linecap="round">` +
        `<line x1="8.8" y1="17.8" x2="7.9" y2="20.6"/>` +
        `<line x1="12.6" y1="17.8" x2="11.7" y2="20.6"/>` +
        `<line x1="16.2" y1="17.8" x2="15.3" y2="20.6"/>` +
        `</g></svg>`,
    ),
  },
  snow: {
    skySvg: makeSkySvg(
      ["#7492B3", "#4D6B8C", "#2C4159"],
      `<rect x="0" y="0" width="${SVG_SIZE}" height="${SVG_SIZE}" fill="url(#snowGlow)"/>` +
        `<path d="M-16 88 Q88 42 192 86 T344 74 L344 166 L-16 166 Z" fill="url(#nordicMist)"/>`,
      0.12,
    ),
    emblemSvg: svgUri(
      `<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 24 24" fill="none">` +
        `<path d="M7.2 15.2h9.4a3.6 3.6 0 0 0 .35-7.18A4.8 4.8 0 0 0 7.6 7.4 3.3 3.3 0 0 0 7.2 15.2z" fill="#FFFFFF"/>` +
        `<g fill="#FFFFFF">` +
        `<circle cx="8.8" cy="19" r="1.45"/><circle cx="12.6" cy="20.2" r="1.45"/><circle cx="16.2" cy="19" r="1.45"/>` +
        `</g></svg>`,
    ),
  },
  night: {
    skySvg: makeSkySvg(
      ["#0C1428", "#090F1D", "#050811"],
      `<rect x="0" y="0" width="${SVG_SIZE}" height="${SVG_SIZE}" fill="url(#lunarBloom)"/>`,
      0.08,
    ),
    emblemSvg: svgUri(
      `<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 24 24" fill="none">` +
        `<path d="M19.8 14.9A7.6 7.6 0 0 1 9.1 4.2a8.2 8.2 0 1 0 10.7 10.7z" fill="#FEF3C7"/>` +
        `<circle cx="17.5" cy="6.4" r="1.15" fill="#E0F2FE" fill-opacity="0.9"/>` +
        `</svg>`,
    ),
  },
};

function hash(i: number, salt: number): number {
  const s = Math.sin(i * 127.1 + salt * 311.7) * 43758.5453;
  return s - Math.floor(s);
}

function insideSquircle(x: number, y: number, pad = 10): boolean {
  if (x < pad || y < pad || x > SIZE - pad || y > SIZE - pad) return false;
  const r = RADIUS - pad;
  if (x < RADIUS && y < RADIUS) {
    const dx = RADIUS - x;
    const dy = RADIUS - y;
    return dx * dx + dy * dy <= r * r;
  }
  if (x > SIZE - RADIUS && y < RADIUS) {
    const dx = x - (SIZE - RADIUS);
    const dy = RADIUS - y;
    return dx * dx + dy * dy <= r * r;
  }
  if (x < RADIUS && y > SIZE - RADIUS) {
    const dx = RADIUS - x;
    const dy = y - (SIZE - RADIUS);
    return dx * dx + dy * dy <= r * r;
  }
  if (x > SIZE - RADIUS && y > SIZE - RADIUS) {
    const dx = x - (SIZE - RADIUS);
    const dy = y - (SIZE - RADIUS);
    return dx * dx + dy * dy <= r * r;
  }
  return true;
}

const RAIN_SEEDS = Array.from({ length: 24 }, (_, i) => ({
  x0: hash(i, 1) * SIZE,
  y0: hash(i, 2) * SIZE,
  speed: 9.5 + hash(i, 3) * 5.5,
  len: 12 + Math.round(hash(i, 4) * 11),
  alpha: 0.20 + hash(i, 5) * 0.26,
}));

const SNOW_SEEDS = Array.from({ length: 22 }, (_, i) => ({
  x0: hash(i, 11) * SIZE,
  y0: hash(i, 12) * SIZE,
  speed: 1.6 + hash(i, 13) * 2.1,
  size: 2.5 + hash(i, 14) * 3.8,
  phase: hash(i, 15) * Math.PI * 2,
  alpha: 0.34 + hash(i, 16) * 0.46,
}));

const STAR_SEEDS = Array.from({ length: 24 }, (_, i) => ({
  x: 18 + hash(i, 21) * (SIZE - 36),
  y: 18 + hash(i, 22) * (SIZE * 0.68),
  size: 1.8 + hash(i, 23) * 2.2,
  phase: hash(i, 24) * Math.PI * 2,
  baseAlpha: 0.35 + hash(i, 25) * 0.60,
})).filter((st) => insideSquircle(st.x, st.y, 12));

export interface WeatherWidgetParams {
  scene?: WeatherId;
  city?: string;
  value?: string;
}

function resolveInitialScene(
  initialScene?: WeatherId,
  params?: WeatherWidgetParams,
): WeatherId | undefined {
  const candidate = initialScene ?? params?.scene ?? (params?.value as WeatherId | undefined);
  if (candidate && candidate in WEATHER_SPECS) return candidate;
  return undefined;
}

/** Embeddable Weather Squircle Widget (`os.widget.Weather`). */
export function WeatherWidget(
  props: { initialScene?: WeatherId } & EmbeddedComponentProps<WeatherWidgetParams> = {},
) {
  const initScene = resolveInitialScene(props.initialScene, props.params);
  // Embedded instances with explicit `params` get an isolated service instance so
  // multiple `<Widget id="os.widget.Weather" />` cards operate independently.
  const svc = props.params ? createWeatherService(initScene ?? "sunny") : weatherService;
  if (!props.params && initScene) {
    svc.actions.setScene(initScene);
  }
  const initialCity =
    typeof props.params?.city === "string" && props.params.city.trim().length > 0
      ? props.params.city.trim()
      : null;
  const cityOverride = signal<string | null>(initialCity);

  const tick = signal(0);
  const emblemHover = signal(false);

  const timer = setInterval(() => {
    if (svc.activeId() !== "sunny") {
      tick.set((tick() + 1) % 100000);
    }
  }, 85);
  cleanup(() => clearInterval(timer));

  const current = () => {
    const spec = svc.current();
    const c = cityOverride();
    return c ? { ...spec, city: c } : spec;
  };
  const currentArt = () => ART[svc.activeId()];

  const ctrl = useEntityControl({
    getState: () => {
      const c = current();
      return {
        scene: svc.activeId(),
        city: c.city,
        temp: c.temp,
        condition: c.condition,
        high: c.high,
        low: c.low,
      };
    },
    controlParams: [
      {
        key: "setScene",
        aliases: ["scene", "switchScene"],
        description: "Select a specific weather scene (sunny | rain | snow | night)",
      },
      {
        key: "cycleScene",
        aliases: ["nextScene", "toggleScene"],
        description: "Cycle to the next weather scene",
      },
      {
        key: "setCity",
        aliases: ["city"],
        description: "Update the displayed city name (empty clears override)",
      },
    ],
    control: (action, payload) => {
      if (action === "setScene") {
        const raw = String(payload.scene ?? payload.value ?? "").trim() as WeatherId;
        if (!(raw in WEATHER_SPECS)) {
          return {
            ok: false,
            error: `invalid scene '${raw}' (expected: ${WEATHER_ORDER.join(" | ")})`,
          };
        }
        const changed = svc.activeId() !== raw;
        svc.actions.setScene(raw);
        return { ok: true, changed };
      }
      if (action === "cycleScene") {
        svc.actions.cycleScene();
        return { ok: true, changed: true };
      }
      if (action === "setCity") {
        const raw = payload.city ?? payload.value;
        if (typeof raw !== "string") {
          return { ok: false, error: "setCity requires string payload.city" };
        }
        const trimmed = raw.trim();
        const next = trimmed.length > 0 ? trimmed : null;
        const changed = cityOverride() !== next;
        cityOverride.set(next);
        return { ok: true, changed };
      }
      return { ok: false, error: `unsupported action: ${action}` };
    },
  });

  return (
    <View
      style={{
        position: "relative",
        width: SIZE,
        height: SIZE,
        borderRadius: RADIUS,
        overflow: "hidden",
        backgroundColor: "transparent",
      }}
    >
      <View style={{ position: "absolute", left: 0, top: 0, width: SIZE, height: SIZE }}>
        {() => <Image src={currentArt().skySvg} style={{ width: SIZE, height: SIZE }} />}
      </View>

      <View style={{ position: "absolute", left: 0, top: 0, width: SIZE, height: SIZE }}>
        {() => {
          const id = svc.activeId();
          const t = tick();
          if (id === "rain") {
            return RAIN_SEEDS.map((d) => {
              const y = (d.y0 + t * d.speed) % SIZE;
              const x = ((d.x0 - t * 1.9) % SIZE + SIZE) % SIZE;
              if (!insideSquircle(x, y, 12) || !insideSquircle(x, y + d.len, 12)) return null;
              return (
                <View
                  style={{
                    position: "absolute",
                    left: Math.round(x),
                    top: Math.round(y),
                    width: 2,
                    height: d.len,
                    borderRadius: 1,
                    backgroundColor: "#DBEAFE",
                    opacity: d.alpha,
                  }}
                />
              );
            });
          }
          if (id === "snow") {
            return SNOW_SEEDS.map((f) => {
              const y = (f.y0 + t * f.speed) % SIZE;
              const x = ((f.x0 + Math.sin(f.phase + t * 0.14) * 9) % SIZE + SIZE) % SIZE;
              if (!insideSquircle(x, y, 12)) return null;
              const sz = Math.round(f.size);
              return (
                <View
                  style={{
                    position: "absolute",
                    left: Math.round(x),
                    top: Math.round(y),
                    width: sz,
                    height: sz,
                    borderRadius: sz / 2,
                    backgroundColor: "#FFFFFF",
                    opacity: f.alpha,
                  }}
                />
              );
            });
          }
          if (id === "night") {
            return STAR_SEEDS.map((st) => {
              const op = st.baseAlpha * (0.58 + 0.42 * Math.sin(st.phase + t * 0.22));
              const sz = Math.max(2, Math.round(st.size));
              return (
                <View
                  style={{
                    position: "absolute",
                    left: Math.round(st.x),
                    top: Math.round(st.y),
                    width: sz,
                    height: sz,
                    borderRadius: sz / 2,
                    backgroundColor: "#E2EEFF",
                    opacity: op,
                  }}
                />
              );
            });
          }
          return null;
        }}
      </View>

      <View
        style={{
          position: "relative",
          width: SIZE,
          height: SIZE,
          paddingHorizontal: 16,
          paddingTop: 14,
          paddingBottom: 14,
          flexDirection: "column",
          justifyContent: "space-between",
        }}
      >
        <View style={{ flexDirection: "column", alignItems: "flex-start", gap: 2 }}>
          <View style={{ flexDirection: "row", alignItems: "center", gap: 4 }}>
            <Image src={LOCATION_ARROW_SVG} style={{ width: 11, height: 11 }} />
            <Text style={{ fontSize: 13, fontWeight: "600", color: "#FFFFFFFC", lineHeight: 18 }}>
              {() => current().city}
            </Text>
          </View>
          <Text style={{ fontSize: 44, fontWeight: "300", color: "#FFFFFFFC", lineHeight: 52 }}>
            {() => `${current().temp}°`}
          </Text>
        </View>

        <View
          style={{
            flexDirection: "row",
            alignItems: "flex-end",
            justifyContent: "space-between",
            gap: 6,
          }}
        >
          <View style={{ flexDirection: "column", gap: 2 }}>
            <Text style={{ fontSize: 12, fontWeight: "600", color: "#FFFFFFFA", lineHeight: 17 }}>
              {() => current().condition}
            </Text>
            <Text style={{ fontSize: 10, fontWeight: "500", color: "#FFFFFFCC", lineHeight: 15 }}>
              {() => `最高 ${current().high}° 最低 ${current().low}°`}
            </Text>
          </View>

          <View style={{ flexDirection: "column", alignItems: "flex-end", gap: 6 }}>
            <View
              onPress={() => {
                svc.actions.cycleScene();
                ctrl.publishState();
              }}
              onMouseEnter={() => emblemHover.set(true)}
              onMouseLeave={() => emblemHover.set(false)}
              style={{
                width: 28,
                height: 28,
                borderRadius: 14,
                alignItems: "center",
                justifyContent: "center",
                backgroundColor: emblemHover() ? "#FFFFFF26" : "#FFFFFF12",
              }}
            >
              {() => <Image src={currentArt().emblemSvg} style={{ width: 20, height: 20 }} />}
            </View>

            <View style={{ flexDirection: "row", alignItems: "center", gap: 4 }}>
              {() =>
                WEATHER_ORDER.map((id) => (
                  <View
                    onPress={() => {
                      svc.actions.setScene(id);
                      ctrl.publishState();
                    }}
                    style={{
                      width: svc.activeId() === id ? 10 : 4,
                      height: 4,
                      borderRadius: 2,
                      backgroundColor: svc.activeId() === id ? "#FFFFFFEB" : "#FFFFFF59",
                    }}
                  />
                ))
              }
            </View>
          </View>
        </View>
      </View>
    </View>
  );
}

export const WeatherCard = WeatherWidget;
export default WeatherWidget;

function StandaloneWeatherWidget() {
  const placeForDisplay = (raw: unknown) => {
    const obj = raw as {
      width?: number;
      height?: number;
      display?: { width?: number; height?: number };
    } | null;
    const d = obj?.display ?? obj;
    if (!d || typeof d.width !== "number" || typeof d.height !== "number") return;
    if (d.width < 640) {
      const x = Math.max(12, Math.round((d.width - SIZE) / 2));
      const y = Math.max(400, Math.min(d.height - SIZE - 140, Math.round(d.height * 0.56)));
      Window.get("weather-widget")?.setBounds({
        origin: { x, y },
        size: { width: SIZE, height: SIZE },
      });
    } else {
      Window.get("weather-widget")?.setBounds({
        origin: { x: 44, y: 48 },
        size: { width: SIZE, height: SIZE },
      });
    }
  };
  const offConn = host.on("ewok.connected", placeForDisplay);
  const offDisp = host.on("ewok.display.changed", placeForDisplay);
  void host.call("ewok.display.info", {}).then(placeForDisplay).catch(() => {});
  cleanup(() => {
    offConn();
    offDisp();
  });

  return (
    <Window
      id="weather-widget"
      title="天气"
      level="desktopIcon"
      frame="none"
      transparent={true}
      defaultPosition={{ x: 44, y: 48 }}
      defaultSize={{ width: SIZE, height: SIZE }}
    >
      <WeatherWidget />
    </Window>
  );
}

mountIfRoot("os.widget.Weather", () => <StandaloneWeatherWidget />);
