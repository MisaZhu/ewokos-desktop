// os.widget.Weather — Theme-Adaptive, Resizable Skeuomorphic Parallax Weather Widget.
// Embeddable via `<Widget id="os.widget.Weather" params={{ scene: "rain", city: "上海", transparent: false }} />`
// and launchable standalone as a resizable Desktop widget.

import { cleanup, host, Image, signal, Text, View } from "nsh";
import { Window } from "nsh/desktop";
import { useEntityControl } from "../shared/control";
import { type EmbeddedComponentProps, mountIfRoot } from "../shared/embed";
import { createThemeStore, resolveWidgetAppearance } from "../shared/theme";
import {
  createWeatherService,
  WEATHER_ORDER,
  WEATHER_SPECS,
  type WeatherId,
  weatherService,
} from "./weather-service/WeatherService";

const SVG_SIZE = 360;
const DEFAULT_SIZE = 212;
const MIN_SIZE = 156;

const svgUri = (svg: string) => `data:image/svg+xml,${encodeURIComponent(svg)}`;

type PointerPosEvent = {
  position?: { x?: number; y?: number };
  touches?: Array<{ position?: { x?: number; y?: number } }>;
};

function readPointerPos(ev?: PointerPosEvent): { x: number; y: number } | null {
  if (ev?.position && typeof ev.position.x === "number" && typeof ev.position.y === "number") {
    return { x: ev.position.x, y: ev.position.y };
  }
  const t0 = ev?.touches?.[0];
  if (t0?.position && typeof t0.position.x === "number" && typeof t0.position.y === "number") {
    return { x: t0.position.x, y: t0.position.y };
  }
  return null;
}

// ============================================================================
// Skeuomorphic Atmospheric Sky & Photorealistic Celestial / Cloud SVG Layers
// Every layer is a constant SVG URI so NSH's FittedImageCache rasterizes each
// richly shaded asset once and blits parallax transforms at 60 FPS.
// ============================================================================

function makeSkySvg(
  stops: [string, string, string, string],
  ambientLayer: string,
  glossOpacity: number,
  bottomScrim: number,
): string {
  const [c0, c1, c2, c3] = stops;
  return svgUri(
    `<svg xmlns="http://www.w3.org/2000/svg" width="${SVG_SIZE}" height="${SVG_SIZE}" viewBox="0 0 ${SVG_SIZE} ${SVG_SIZE}" preserveAspectRatio="none">` +
      `<defs>` +
      `<linearGradient id="sky" x1="0.12" y1="0" x2="0.88" y2="1">` +
      `<stop offset="0%" stop-color="${c0}"/>` +
      `<stop offset="38%" stop-color="${c1}"/>` +
      `<stop offset="74%" stop-color="${c2}"/>` +
      `<stop offset="100%" stop-color="${c3}"/>` +
      `</linearGradient>` +
      `<radialGradient id="topLeftLegibility" cx="14%" cy="18%" r="58%">` +
      `<stop offset="0%" stop-color="#041024" stop-opacity="0.22"/>` +
      `<stop offset="100%" stop-color="#041024" stop-opacity="0"/>` +
      `</radialGradient>` +
      `<linearGradient id="bottomScrim" x1="0" y1="0.56" x2="0" y2="1">` +
      `<stop offset="0%" stop-color="#050D1A" stop-opacity="0"/>` +
      `<stop offset="100%" stop-color="#050D1A" stop-opacity="${bottomScrim}"/>` +
      `</linearGradient>` +
      `<radialGradient id="glassSpec" cx="22%" cy="6%" r="65%">` +
      `<stop offset="0%" stop-color="#FFFFFF" stop-opacity="${glossOpacity}"/>` +
      `<stop offset="70%" stop-color="#FFFFFF" stop-opacity="0"/>` +
      `</radialGradient>` +
      `<radialGradient id="sunnyHorizon" cx="82%" cy="22%" r="76%">` +
      `<stop offset="0%" stop-color="#FFF7CC" stop-opacity="0.44"/>` +
      `<stop offset="34%" stop-color="#FDE08D" stop-opacity="0.20"/>` +
      `<stop offset="70%" stop-color="#60A5FA" stop-opacity="0.06"/>` +
      `<stop offset="100%" stop-color="#60A5FA" stop-opacity="0"/>` +
      `</radialGradient>` +
      `<radialGradient id="snowHorizon" cx="72%" cy="84%" r="68%">` +
      `<stop offset="0%" stop-color="#E8F4FF" stop-opacity="0.26"/>` +
      `<stop offset="60%" stop-color="#BAE6FD" stop-opacity="0.08"/>` +
      `<stop offset="100%" stop-color="#BAE6FD" stop-opacity="0"/>` +
      `</radialGradient>` +
      `<radialGradient id="nightHorizon" cx="76%" cy="24%" r="64%">` +
      `<stop offset="0%" stop-color="#93C5FD" stop-opacity="0.22"/>` +
      `<stop offset="46%" stop-color="#3B82F6" stop-opacity="0.08"/>` +
      `<stop offset="100%" stop-color="#1E3A8A" stop-opacity="0"/>` +
      `</radialGradient>` +
      `</defs>` +
      `<rect x="0" y="0" width="${SVG_SIZE}" height="${SVG_SIZE}" fill="url(#sky)"/>` +
      ambientLayer +
      `<rect x="0" y="0" width="${SVG_SIZE}" height="${SVG_SIZE}" fill="url(#topLeftLegibility)"/>` +
      `<rect x="0" y="0" width="${SVG_SIZE}" height="${SVG_SIZE}" fill="url(#glassSpec)"/>` +
      `<rect x="0" y="0" width="${SVG_SIZE}" height="${SVG_SIZE}" fill="url(#bottomScrim)"/>` +
      `</svg>`,
  );
}

/** Photorealistic Skeuomorphic Sun: layered atmospheric corona, limb-darkened photosphere, specular plasma core. */
const SUN_HERO_SVG = svgUri(
  `<svg xmlns="http://www.w3.org/2000/svg" width="220" height="220" viewBox="0 0 220 220">` +
    `<defs>` +
    `<filter id="coronaBlur" x="-30%" y="-30%" width="160%" height="160%">` +
    `<feGaussianBlur stdDeviation="12"/>` +
    `</filter>` +
    `<filter id="softBlur" x="-25%" y="-25%" width="150%" height="150%">` +
    `<feGaussianBlur stdDeviation="4.5"/>` +
    `</filter>` +
    `<radialGradient id="outerCorona" cx="50%" cy="50%" r="50%">` +
    `<stop offset="0%" stop-color="#FFFBE0" stop-opacity="0.92"/>` +
    `<stop offset="32%" stop-color="#FFE066" stop-opacity="0.56"/>` +
    `<stop offset="62%" stop-color="#FFA933" stop-opacity="0.22"/>` +
    `<stop offset="100%" stop-color="#FF8C1A" stop-opacity="0"/>` +
    `</radialGradient>` +
    `<radialGradient id="innerHalo" cx="46%" cy="44%" r="50%">` +
    `<stop offset="0%" stop-color="#FFFFFF" stop-opacity="0.96"/>` +
    `<stop offset="48%" stop-color="#FFE57A" stop-opacity="0.68"/>` +
    `<stop offset="100%" stop-color="#FF9E1B" stop-opacity="0"/>` +
    `</radialGradient>` +
    `<radialGradient id="sunSphere" cx="36%" cy="30%" r="68%">` +
    `<stop offset="0%" stop-color="#FFFFFF"/>` +
    `<stop offset="22%" stop-color="#FFF9D6"/>` +
    `<stop offset="52%" stop-color="#FFDA47"/>` +
    `<stop offset="80%" stop-color="#FF9C1A"/>` +
    `<stop offset="96%" stop-color="#F26E06"/>` +
    `<stop offset="100%" stop-color="#E45A00"/>` +
    `</radialGradient>` +
    `<radialGradient id="sunSpec" cx="36%" cy="28%" r="48%">` +
    `<stop offset="0%" stop-color="#FFFFFF" stop-opacity="0.88"/>` +
    `<stop offset="55%" stop-color="#FFFBEB" stop-opacity="0.26"/>` +
    `<stop offset="100%" stop-color="#FFFBEB" stop-opacity="0"/>` +
    `</radialGradient>` +
    `<radialGradient id="sunBounce" cx="72%" cy="78%" r="45%">` +
    `<stop offset="0%" stop-color="#FF5500" stop-opacity="0.34"/>` +
    `<stop offset="100%" stop-color="#FF5500" stop-opacity="0"/>` +
    `</radialGradient>` +
    `</defs>` +
    `<circle cx="110" cy="110" r="96" fill="url(#outerCorona)" filter="url(#coronaBlur)"/>` +
    `<circle cx="110" cy="110" r="68" fill="url(#innerHalo)" filter="url(#softBlur)"/>` +
    `<circle cx="110" cy="110" r="56" fill="none" stroke="#FFF6CC" stroke-opacity="0.24" stroke-width="1.5"/>` +
    `<circle cx="110" cy="110" r="46" fill="url(#sunSphere)"/>` +
    `<ellipse cx="97" cy="92" rx="22" ry="16" transform="rotate(-24 97 92)" fill="url(#sunSpec)" filter="url(#softBlur)"/>` +
    `<circle cx="110" cy="110" r="46" fill="url(#sunBounce)"/>` +
    `</svg>`,
);

/** Optical counter-parallax solar bokeh flare rings. */
const SUN_FLARE_SVG = svgUri(
  `<svg xmlns="http://www.w3.org/2000/svg" width="140" height="140" viewBox="0 0 140 140">` +
    `<defs>` +
    `<radialGradient id="f1" cx="50%" cy="50%" r="50%">` +
    `<stop offset="0%" stop-color="#FFF7D6" stop-opacity="0.22"/>` +
    `<stop offset="72%" stop-color="#FDE68A" stop-opacity="0.10"/>` +
    `<stop offset="100%" stop-color="#FDE68A" stop-opacity="0"/>` +
    `</radialGradient>` +
    `<radialGradient id="f2" cx="50%" cy="50%" r="50%">` +
    `<stop offset="0%" stop-color="#BAE6FD" stop-opacity="0.20"/>` +
    `<stop offset="75%" stop-color="#7DD3FC" stop-opacity="0.08"/>` +
    `<stop offset="100%" stop-color="#7DD3FC" stop-opacity="0"/>` +
    `</radialGradient>` +
    `</defs>` +
    `<circle cx="92" cy="46" r="24" fill="url(#f1)"/>` +
    `<circle cx="58" cy="78" r="14" fill="url(#f2)"/>` +
    `<circle cx="34" cy="102" r="8" fill="#FFF7D6" fill-opacity="0.16"/>` +
    `</svg>`,
);

/** Distant atmospheric wispy stratocumulus veil (far depth plane). */
const CLOUD_FAR_DAY_SVG = svgUri(
  `<svg xmlns="http://www.w3.org/2000/svg" width="240" height="110" viewBox="0 0 240 110">` +
    `<defs>` +
    `<filter id="farBlur" x="-18%" y="-24%" width="136%" height="148%">` +
    `<feGaussianBlur stdDeviation="4.2"/>` +
    `</filter>` +
    `<linearGradient id="farGrad" x1="0" y1="0" x2="0" y2="1">` +
    `<stop offset="0%" stop-color="#FFFFFF" stop-opacity="0.56"/>` +
    `<stop offset="65%" stop-color="#DCEEFF" stop-opacity="0.30"/>` +
    `<stop offset="100%" stop-color="#93C5FD" stop-opacity="0.05"/>` +
    `</linearGradient>` +
    `</defs>` +
    `<g filter="url(#farBlur)" fill="url(#farGrad)">` +
    `<ellipse cx="62" cy="64" rx="46" ry="20"/>` +
    `<ellipse cx="116" cy="52" rx="54" ry="28"/>` +
    `<ellipse cx="170" cy="62" rx="44" ry="20"/>` +
    `<rect x="34" y="56" width="166" height="24" rx="12"/>` +
    `</g>` +
    `</svg>`,
);

/** Sculpted 3D Volumetric Cumulus Cloud with per-billow lighting, sunlit golden rim, and soft contact shadow. */
function makeVolumetricCloudSvg(opts: {
  topLit: string;
  midTone: string;
  bellyShadow: string;
  deepCrease: string;
  rimHighlight: string;
  rimOpacity: number;
  shadowCol: string;
  shadowOpacity: number;
  opacity?: number;
}): string {
  const op = opts.opacity ?? 1;
  return svgUri(
    `<svg xmlns="http://www.w3.org/2000/svg" width="260" height="170" viewBox="0 0 260 170">` +
      `<defs>` +
      `<filter id="cShadow" x="-20%" y="-25%" width="140%" height="160%">` +
      `<feGaussianBlur stdDeviation="7.5"/>` +
      `</filter>` +
      `<filter id="cRim" x="-20%" y="-20%" width="140%" height="140%">` +
      `<feGaussianBlur stdDeviation="3.4"/>` +
      `</filter>` +
      `<filter id="cInner" x="-15%" y="-15%" width="130%" height="130%">` +
      `<feGaussianBlur stdDeviation="5.5"/>` +
      `</filter>` +
      `<linearGradient id="baseBody" x1="0.3" y1="0" x2="0.4" y2="1">` +
      `<stop offset="0%" stop-color="${opts.topLit}"/>` +
      `<stop offset="52%" stop-color="${opts.midTone}"/>` +
      `<stop offset="86%" stop-color="${opts.bellyShadow}"/>` +
      `<stop offset="100%" stop-color="${opts.deepCrease}"/>` +
      `</linearGradient>` +
      `<radialGradient id="puffMain" cx="62%" cy="22%" r="72%">` +
      `<stop offset="0%" stop-color="${opts.topLit}"/>` +
      `<stop offset="54%" stop-color="${opts.midTone}"/>` +
      `<stop offset="88%" stop-color="${opts.bellyShadow}"/>` +
      `<stop offset="100%" stop-color="${opts.deepCrease}"/>` +
      `</radialGradient>` +
      `<radialGradient id="puffLeft" cx="56%" cy="24%" r="70%">` +
      `<stop offset="0%" stop-color="${opts.topLit}"/>` +
      `<stop offset="58%" stop-color="${opts.midTone}"/>` +
      `<stop offset="100%" stop-color="${opts.bellyShadow}"/>` +
      `</radialGradient>` +
      `<radialGradient id="puffRight" cx="68%" cy="26%" r="68%">` +
      `<stop offset="0%" stop-color="${opts.topLit}"/>` +
      `<stop offset="52%" stop-color="${opts.midTone}"/>` +
      `<stop offset="100%" stop-color="${opts.bellyShadow}"/>` +
      `</radialGradient>` +
      `<radialGradient id="rimGlow" cx="68%" cy="18%" r="58%">` +
      `<stop offset="0%" stop-color="${opts.rimHighlight}" stop-opacity="${opts.rimOpacity}"/>` +
      `<stop offset="56%" stop-color="${opts.rimHighlight}" stop-opacity="${(opts.rimOpacity * 0.34).toFixed(2)}"/>` +
      `<stop offset="100%" stop-color="${opts.rimHighlight}" stop-opacity="0"/>` +
      `</radialGradient>` +
      `<linearGradient id="underAO" x1="0" y1="0" x2="0" y2="1">` +
      `<stop offset="0%" stop-color="${opts.deepCrease}" stop-opacity="0"/>` +
      `<stop offset="100%" stop-color="${opts.deepCrease}" stop-opacity="0.58"/>` +
      `</linearGradient>` +
      `<clipPath id="cloudClip">` +
      `<path d="M58 134 H202 C226 134 242 117 242 96 C242 77 228 62 209 59 C205 33 182 16 154 16 C129 16 108 31 100 53 C94 49 86 47 78 47 C56 47 39 64 38 85 C23 89 14 101 14 114 C14 126 30 134 58 134 Z"/>` +
      `</clipPath>` +
      `</defs>` +
      `<g opacity="${op}">` +
      // Floating drop shadow beneath cloud
      `<ellipse cx="128" cy="142" rx="98" ry="14" fill="${opts.shadowCol}" fill-opacity="${opts.shadowOpacity}" filter="url(#cShadow)"/>` +
      // Clipped 3D sculpted cumulus body with individual illuminated puffs
      `<g clip-path="url(#cloudClip)">` +
      `<rect x="10" y="12" width="240" height="128" fill="url(#baseBody)"/>` +
      `<circle cx="154" cy="64" r="54" fill="url(#puffMain)"/>` +
      `<circle cx="80" cy="88" r="44" fill="url(#puffLeft)"/>` +
      `<circle cx="204" cy="94" r="40" fill="url(#puffRight)"/>` +
      `<circle cx="132" cy="100" r="46" fill="url(#puffMain)"/>` +
      `<circle cx="46" cy="112" r="30" fill="url(#puffLeft)"/>` +
      // Soft internal volumetric fold shadow
      `<ellipse cx="124" cy="126" rx="108" ry="22" fill="url(#underAO)" filter="url(#cInner)"/>` +
      // Sun-facing subsurface scattering rim highlight on upper-right billows
      `<ellipse cx="164" cy="36" rx="44" ry="24" fill="url(#rimGlow)" filter="url(#cRim)"/>` +
      `<ellipse cx="212" cy="70" rx="28" ry="18" fill="url(#rimGlow)" filter="url(#cRim)"/>` +
      `<ellipse cx="86" cy="60" rx="24" ry="14" fill="${opts.topLit}" fill-opacity="0.52" filter="url(#cRim)"/>` +
      `</g>` +
      `</g>` +
      `</svg>`,
  );
}

const CLOUD_NEAR_SUN_SVG = makeVolumetricCloudSvg({
  topLit: "#FFFFFF",
  midTone: "#F2F8FF",
  bellyShadow: "#C8DFF6",
  deepCrease: "#95B7DE",
  rimHighlight: "#FFF3BF",
  rimOpacity: 0.92,
  shadowCol: "#092B68",
  shadowOpacity: 0.28,
});

const CLOUD_RAIN_FAR_SVG = makeVolumetricCloudSvg({
  topLit: "#8BA2BC",
  midTone: "#60768F",
  bellyShadow: "#3E5066",
  deepCrease: "#263344",
  rimHighlight: "#C9DCF0",
  rimOpacity: 0.42,
  shadowCol: "#0B131E",
  shadowOpacity: 0.26,
  opacity: 0.84,
});

const CLOUD_RAIN_NEAR_SVG = makeVolumetricCloudSvg({
  topLit: "#C6D7E9",
  midTone: "#8197B0",
  bellyShadow: "#485C73",
  deepCrease: "#253345",
  rimHighlight: "#E4F0FC",
  rimOpacity: 0.62,
  shadowCol: "#08101C",
  shadowOpacity: 0.42,
});

const CLOUD_SNOW_FAR_SVG = makeVolumetricCloudSvg({
  topLit: "#F0F7FF",
  midTone: "#CBDFF3",
  bellyShadow: "#9BB8D4",
  deepCrease: "#7393B3",
  rimHighlight: "#FFFFFF",
  rimOpacity: 0.60,
  shadowCol: "#1E3552",
  shadowOpacity: 0.22,
  opacity: 0.82,
});

const CLOUD_SNOW_NEAR_SVG = makeVolumetricCloudSvg({
  topLit: "#FFFFFF",
  midTone: "#EBF4FD",
  bellyShadow: "#BDDAF0",
  deepCrease: "#8DAEC9",
  rimHighlight: "#FFFFFF",
  rimOpacity: 0.88,
  shadowCol: "#162A42",
  shadowOpacity: 0.28,
});

const CLOUD_NIGHT_NEAR_SVG = makeVolumetricCloudSvg({
  topLit: "#8DA4C7",
  midTone: "#45597A",
  bellyShadow: "#22304A",
  deepCrease: "#101829",
  rimHighlight: "#DBEAFE",
  rimOpacity: 0.72,
  shadowCol: "#02050C",
  shadowOpacity: 0.44,
  opacity: 0.88,
});

/** Photorealistic Shaded Moon with lunar maria craters, cool corona halo, and subtle earthshine. */
const MOON_HERO_SVG = svgUri(
  `<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200" viewBox="0 0 200 200">` +
    `<defs>` +
    `<filter id="moonHaloBlur" x="-30%" y="-30%" width="160%" height="160%">` +
    `<feGaussianBlur stdDeviation="11"/>` +
    `</filter>` +
    `<filter id="craterBlur" x="-20%" y="-20%" width="140%" height="140%">` +
    `<feGaussianBlur stdDeviation="1.6"/>` +
    `</filter>` +
    `<radialGradient id="lunarCorona" cx="50%" cy="50%" r="50%">` +
    `<stop offset="0%" stop-color="#E2EEFF" stop-opacity="0.62"/>` +
    `<stop offset="44%" stop-color="#93C5FD" stop-opacity="0.24"/>` +
    `<stop offset="100%" stop-color="#60A5FA" stop-opacity="0"/>` +
    `</radialGradient>` +
    `<radialGradient id="moonDisc" cx="34%" cy="30%" r="72%">` +
    `<stop offset="0%" stop-color="#FFFDF5"/>` +
    `<stop offset="36%" stop-color="#F1F5FA"/>` +
    `<stop offset="72%" stop-color="#C8D6E8"/>` +
    `<stop offset="94%" stop-color="#94A8C4"/>` +
    `<stop offset="100%" stop-color="#6E82A1"/>` +
    `</radialGradient>` +
    `<radialGradient id="moonShadow" cx="84%" cy="74%" r="62%">` +
    `<stop offset="0%" stop-color="#0E1A33" stop-opacity="0.54"/>` +
    `<stop offset="56%" stop-color="#1E3054" stop-opacity="0.18"/>` +
    `<stop offset="100%" stop-color="#1E3054" stop-opacity="0"/>` +
    `</radialGradient>` +
    `<clipPath id="moonClip">` +
    `<circle cx="100" cy="100" r="44"/>` +
    `</clipPath>` +
    `</defs>` +
    `<circle cx="100" cy="100" r="88" fill="url(#lunarCorona)" filter="url(#moonHaloBlur)"/>` +
    `<g clip-path="url(#moonClip)">` +
    `<circle cx="100" cy="100" r="44" fill="url(#moonDisc)"/>` +
    // Subtle photorealistic lunar maria & craters
    `<g fill="#8EA2BE" filter="url(#craterBlur)">` +
    `<ellipse cx="86" cy="84" rx="12" ry="9" fill-opacity="0.26" transform="rotate(-18 86 84)"/>` +
    `<ellipse cx="114" cy="96" rx="14" ry="10" fill-opacity="0.24" transform="rotate(14 114 96)"/>` +
    `<circle cx="96" cy="116" r="8" fill-opacity="0.22"/>` +
    `<circle cx="78" cy="106" r="5.5" fill-opacity="0.20"/>` +
    `<circle cx="116" cy="76" r="4.8" fill-opacity="0.18"/>` +
    `<circle cx="106" cy="128" r="6.5" fill-opacity="0.22"/>` +
    `</g>` +
    // Crisp crater rim glints
    `<circle cx="85" cy="83" r="5.2" fill="none" stroke="#FFFFFF" stroke-opacity="0.26" stroke-width="0.9"/>` +
    `<circle cx="95" cy="115" r="4.0" fill="none" stroke="#FFFFFF" stroke-opacity="0.22" stroke-width="0.8"/>` +
    // Soft spherical terminator shading
    `<circle cx="100" cy="100" r="44" fill="url(#moonShadow)"/>` +
    `</g>` +
    `</svg>`,
);

const LOCATION_ARROW_SVG = svgUri(
  `<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="#FFFFFF">` +
    `<path d="M20.4 3.6L3.6 10.6l.2.9 6.7 2.1 2.1 6.7.9.2L20.4 3.6z" fill-opacity="0.96"/>` +
    `</svg>`,
);

const SKY_SVGS: Record<WeatherId, string> = {
  sunny: makeSkySvg(
    ["#1772E5", "#2486F2", "#3598F7", "#1C62C8"],
    `<rect x="0" y="0" width="${SVG_SIZE}" height="${SVG_SIZE}" fill="url(#sunnyHorizon)"/>`,
    0.16,
    0.20,
  ),
  rain: makeSkySvg(
    ["#3A4C63", "#2E3F54", "#233245", "#162130"],
    ``,
    0.09,
    0.28,
  ),
  snow: makeSkySvg(
    ["#6B8CAE", "#53769B", "#3F5E80", "#2B4460"],
    `<rect x="0" y="0" width="${SVG_SIZE}" height="${SVG_SIZE}" fill="url(#snowHorizon)"/>`,
    0.13,
    0.24,
  ),
  night: makeSkySvg(
    ["#0A1328", "#0E1B38", "#0B1630", "#050A17"],
    `<rect x="0" y="0" width="${SVG_SIZE}" height="${SVG_SIZE}" fill="url(#nightHorizon)"/>`,
    0.08,
    0.26,
  ),
};

// ============================================================================
// Deterministic Two-Depth Particle Seeds (Far + Near Parallax Planes)
// ============================================================================

function hash(i: number, salt: number): number {
  const s = Math.sin(i * 127.1 + salt * 311.7) * 43758.5453;
  return s - Math.floor(s);
}

function insideRoundedRect(
  x: number,
  y: number,
  w: number,
  h: number,
  radius: number,
  pad = 8,
): boolean {
  if (x < pad || y < pad || x > w - pad || y > h - pad) return false;
  const r = Math.max(0, radius - pad);
  if (r <= 0) return true;
  if (x < radius && y < radius) {
    const dx = radius - x;
    const dy = radius - y;
    return dx * dx + dy * dy <= r * r;
  }
  if (x > w - radius && y < radius) {
    const dx = x - (w - radius);
    const dy = radius - y;
    return dx * dx + dy * dy <= r * r;
  }
  if (x < radius && y > h - radius) {
    const dx = radius - x;
    const dy = y - (h - radius);
    return dx * dx + dy * dy <= r * r;
  }
  if (x > w - radius && y > h - radius) {
    const dx = x - (w - radius);
    const dy = y - (h - radius);
    return dx * dx + dy * dy <= r * r;
  }
  return true;
}

const RAIN_SEEDS = Array.from({ length: 24 }, (_, i) => {
  const near = i % 3 !== 0;
  return {
    u0: hash(i, 1),
    v0: hash(i, 2),
    depth: near ? 1.45 : 0.48,
    speed: near ? 10.5 + hash(i, 3) * 5.0 : 5.5 + hash(i, 3) * 3.0,
    len: near ? 14 + Math.round(hash(i, 4) * 10) : 8 + Math.round(hash(i, 4) * 6),
    width: near ? 2 : 1,
    alpha: near ? 0.28 + hash(i, 5) * 0.28 : 0.14 + hash(i, 5) * 0.14,
  };
});

const SNOW_SEEDS = Array.from({ length: 22 }, (_, i) => {
  const near = i % 3 !== 0;
  return {
    u0: hash(i, 11),
    v0: hash(i, 12),
    depth: near ? 1.40 : 0.45,
    speed: near ? 2.1 + hash(i, 13) * 2.0 : 1.0 + hash(i, 13) * 1.1,
    size: near ? 3.5 + hash(i, 14) * 3.5 : 2.0 + hash(i, 14) * 1.8,
    phase: hash(i, 15) * Math.PI * 2,
    alpha: near ? 0.50 + hash(i, 16) * 0.42 : 0.24 + hash(i, 16) * 0.24,
  };
});

const STAR_SEEDS = Array.from({ length: 26 }, (_, i) => {
  const near = i % 4 === 0;
  return {
    u: 0.06 + hash(i, 21) * 0.88,
    v: 0.06 + hash(i, 22) * 0.64,
    depth: near ? 0.46 : 0.20,
    size: near ? 2.6 + hash(i, 23) * 1.4 : 1.6 + hash(i, 23) * 1.2,
    phase: hash(i, 24) * Math.PI * 2,
    baseAlpha: near ? 0.55 + hash(i, 25) * 0.42 : 0.28 + hash(i, 25) * 0.42,
  };
});

export interface WeatherWidgetParams {
  scene?: WeatherId;
  city?: string;
  transparent?: boolean;
  width?: number;
  height?: number;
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

/** Embeddable & Resizable Theme-Aware Skeuomorphic Parallax Weather Widget (`os.widget.Weather`). */
export function WeatherWidget(
  props: {
    initialScene?: WeatherId;
    transparent?: boolean;
    width?: number;
    height?: number;
  } & EmbeddedComponentProps<WeatherWidgetParams> = {},
) {
  const theme = createThemeStore({ syncBackdrop: false });
  const initScene = resolveInitialScene(props.initialScene, props.params);
  const svc = props.params ? createWeatherService(initScene ?? "sunny") : weatherService;
  if (!props.params && initScene) {
    svc.actions.setScene(initScene);
  }
  const initialCity =
    typeof props.params?.city === "string" && props.params.city.trim().length > 0
      ? props.params.city.trim()
      : null;
  const cityOverride = signal<string | null>(initialCity);
  const transparentBg = signal<boolean>(
    Boolean(props.transparent ?? props.params?.transparent ?? false),
  );

  const isEmbedded = Boolean(props.params || props.width || props.height);
  const boxW = signal<number>(
    Math.max(120, Math.round(props.width ?? props.params?.width ?? DEFAULT_SIZE)),
  );
  const boxH = signal<number>(
    Math.max(120, Math.round(props.height ?? props.params?.height ?? DEFAULT_SIZE)),
  );

  if (!isEmbedded) {
    const offResized = host.on("ewok.window.resized", (ev: unknown) => {
      const obj = ev as { width?: number; height?: number } | null;
      if (obj && typeof obj.width === "number" && obj.width > 0) {
        boxW.set(Math.max(120, Math.round(obj.width)));
      }
      if (obj && typeof obj.height === "number" && obj.height > 0) {
        boxH.set(Math.max(120, Math.round(obj.height)));
      }
    });
    cleanup(() => offResized());
  }

  const tick = signal(0);
  // Smooth interactive pointer parallax target & damped current vector in [-1, 1].
  let targetPx = 0;
  let targetPy = 0;
  const parallaxX = signal(0);
  const parallaxY = signal(0);

  // Sunny (the idle default) only drifts a few px per minute: advance it by the
  // same amount in fewer, larger steps so an idle desktop is not redrawn at 11 Hz.
  // Pixel/AR mode draws no scene layers at all.
  let beat = 0;
  const timer = setInterval(() => {
    beat = (beat + 1) % 4;
    const step = svc.activeId() !== "sunny" ? 1 : beat === 0 ? 4 : 0;
    if (step > 0 && !appearance().isPixel) tick.set((tick() + step) % 100000);
    const curX = parallaxX();
    const curY = parallaxY();
    const nextX = curX + (targetPx - curX) * 0.22;
    const nextY = curY + (targetPy - curY) * 0.22;
    if (Math.abs(nextX - curX) > 0.004 || Math.abs(nextY - curY) > 0.004) {
      parallaxX.set(Math.abs(nextX) < 0.004 && targetPx === 0 ? 0 : nextX);
      parallaxY.set(Math.abs(nextY) < 0.004 && targetPy === 0 ? 0 : nextY);
    }
  }, 90);
  cleanup(() => clearInterval(timer));

  const current = () => {
    const spec = svc.current();
    const c = cityOverride();
    return c ? { ...spec, city: c } : spec;
  };
  const appearance = () =>
    resolveWidgetAppearance(theme.tokens(), {
      transparent: transparentBg(),
      width: boxW(),
      height: boxH(),
    });

  const ctrl = useEntityControl({
    getState: () => {
      const c = current();
      const app = appearance();
      return {
        scene: svc.activeId(),
        city: c.city,
        temp: c.temp,
        condition: c.condition,
        high: c.high,
        low: c.low,
        transparent: app.transparent,
        radius: app.radius,
        width: boxW(),
        height: boxH(),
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
      {
        key: "setTransparent",
        aliases: ["transparent"],
        description: "Toggle transparent background mode (true | false)",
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
      if (action === "setTransparent") {
        const raw = payload.transparent ?? payload.value;
        const next = typeof raw === "boolean" ? raw : String(raw).toLowerCase() === "true";
        const changed = transparentBg() !== next;
        transparentBg.set(next);
        return { ok: true, changed };
      }
      return { ok: false, error: `unsupported action: ${action}` };
    },
  });

  return (
    <View style={{ backgroundColor: "transparent" }}>
      {() => {
        const app = appearance();
        const w = boxW();
        const h = boxH();
        const minDim = Math.min(w, h);
        const compact = minDim < 176;
        const wide = w >= h * 1.32;
        const padX = compact ? 13 : 16;
        const padY = compact ? 11 : 14;
        const tempPx = Math.max(34, Math.min(56, Math.round(minDim * 0.22)));
        const tempLineH = Math.round(tempPx * 1.08);
        const dotRadius = app.isPixel ? 0 : app.isFluent ? 1 : 999;
        const borderColor = app.transparent
          ? "transparent"
          : app.isPixel
            ? app.borderColor
            : app.isFluent
              ? app.isLight
                ? "#00000024"
                : "#FFFFFF24"
              : "#FFFFFF30";
        const textMain = app.isPixel ? app.textPrimary : "#FFFFFFFC";
        const textSub = app.isPixel ? app.textSecondary : "#FFFFFFD9";

        // Proportional hero sizes for skeuomorphic sun, moon & volumetric clouds
        const sunSz = Math.round(Math.max(106, Math.min(204, minDim * 0.76)));
        const moonSz = Math.round(Math.max(92, Math.min(182, minDim * 0.66)));
        const nearCloudW = Math.round(Math.max(114, Math.min(244, (wide ? w * 0.56 : w * 0.74))));
        const nearCloudH = Math.round(nearCloudW * (170 / 260));
        const farCloudW = Math.round(nearCloudW * 0.88);
        const farCloudH = Math.round(farCloudW * (110 / 240));
        const stormFarW = Math.round(nearCloudW * 0.86);
        const stormFarH = Math.round(stormFarW * (170 / 260));
        const flareSz = Math.round(sunSz * 0.72);
        const skyBleed = 14;

        return (
          <View
            onMouseMove={(ev?: PointerPosEvent) => {
              const p = readPointerPos(ev);
              if (!p) return;
              targetPx = Math.max(-1, Math.min(1, (p.x / Math.max(1, w) - 0.5) * 2));
              targetPy = Math.max(-1, Math.min(1, (p.y / Math.max(1, h) - 0.5) * 2));
            }}
            onMouseLeave={() => {
              targetPx = 0;
              targetPy = 0;
            }}
            style={{
              position: "relative",
              width: w,
              height: h,
              borderRadius: app.radius,
              borderWidth: app.transparent ? 0 : app.borderWidth,
              borderColor,
              overflow: "hidden",
              backgroundColor: app.transparent
                ? "transparent"
                : app.isPixel
                  ? app.backgroundColor
                  : "transparent",
            }}
          >
            {/* Layer 0: Oversized Deep Sky Backdrop (depth = 0.16x) */}
            <View style={{ position: "absolute", left: 0, top: 0, width: w, height: h }}>
              {() => {
                if (app.transparent || app.isPixel) return null;
                const sx = Math.round(-skyBleed * 0.5 - parallaxX() * 4);
                const sy = Math.round(-skyBleed * 0.5 - parallaxY() * 4);
                return (
                  <Image
                    src={SKY_SVGS[svc.activeId()]}
                    style={{
                      position: "absolute",
                      left: sx,
                      top: sy,
                      width: w + skyBleed,
                      height: h + skyBleed,
                    }}
                  />
                );
              }}
            </View>

            {/* Layer 1–4: Multi-Depth Skeuomorphic Celestial, Cloud & Particle Parallax Stage */}
            <View style={{ position: "absolute", left: 0, top: 0, width: w, height: h }}>
              {() => {
                const id = svc.activeId();
                const t = tick();
                const rad = app.radius;
                // Combined smooth ambient drift + interactive pointer parallax vector
                const ambX = Math.sin(t * 0.032) * 0.45;
                const ambY = Math.cos(t * 0.024) * 0.30;
                const px = parallaxX() * 11 + ambX * 7;
                const py = parallaxY() * 7 + ambY * 4;

                if (app.isPixel) return null;

                if (id === "sunny") {
                  // Far wispy cloud (depth 0.36x)
                  const farL = Math.round((wide ? w * 0.44 : w * 0.16) + px * 0.36 + Math.sin(t * 0.018) * 6);
                  const farT = Math.round(h * 0.10 + py * 0.30);

                  // Hero photorealistic Sun (depth 0.62x) — large focal orb in upper-right sky
                  const sunBaseL = wide ? w - sunSz * 0.88 : w - sunSz * 0.78;
                  const sunBaseT = wide ? -sunSz * 0.18 : -sunSz * 0.20;
                  const sunL = Math.round(sunBaseL + px * 0.62);
                  const sunT = Math.round(sunBaseT + py * 0.56);

                  // Counter-parallax optical lens flare (depth -0.40x)
                  const flareL = Math.round(sunBaseL - flareSz * 0.28 - px * 0.42);
                  const flareT = Math.round(sunBaseT + sunSz * 0.36 - py * 0.38);

                  // Large foreground 3D sunlit cumulus cloud overlapping lower-left sun edge (depth 1.22x)
                  const nearL = Math.round((wide ? w * 0.48 : w * 0.32) + px * 1.22 + Math.cos(t * 0.022) * 5);
                  const nearT = Math.round((wide ? h * 0.30 : h * 0.28) + py * 1.05);

                  return (
                    <>
                      <Image
                        src={CLOUD_FAR_DAY_SVG}
                        style={{ position: "absolute", left: farL, top: farT, width: farCloudW, height: farCloudH }}
                      />
                      <Image
                        src={SUN_HERO_SVG}
                        style={{ position: "absolute", left: sunL, top: sunT, width: sunSz, height: sunSz }}
                      />
                      {!app.transparent ? (
                        <Image
                          src={SUN_FLARE_SVG}
                          style={{ position: "absolute", left: flareL, top: flareT, width: flareSz, height: flareSz }}
                        />
                      ) : null}
                      <Image
                        src={CLOUD_NEAR_SUN_SVG}
                        style={{ position: "absolute", left: nearL, top: nearT, width: nearCloudW, height: nearCloudH }}
                      />
                    </>
                  );
                }

                if (id === "rain") {
                  const farL = Math.round((wide ? w * 0.42 : w * 0.14) + px * 0.42 + Math.sin(t * 0.022) * 6);
                  const farT = Math.round(h * 0.04 + py * 0.36);
                  const nearL = Math.round((wide ? w * 0.48 : w * 0.30) + px * 1.20 + Math.cos(t * 0.026) * 5);
                  const nearT = Math.round((wide ? h * 0.16 : h * 0.16) + py * 1.02);

                  return (
                    <>
                      <Image
                        src={CLOUD_RAIN_FAR_SVG}
                        style={{ position: "absolute", left: farL, top: farT, width: stormFarW, height: stormFarH }}
                      />
                      {!app.transparent
                        ? RAIN_SEEDS.map((d) => {
                            const y = (d.v0 * h + t * d.speed) % h;
                            const x = ((d.u0 * w - t * 2.1 * d.depth + px * d.depth * 0.6) % w + w) % w;
                            if (
                              !insideRoundedRect(x, y, w, h, rad, 8) ||
                              !insideRoundedRect(x, y + d.len, w, h, rad, 8)
                            ) {
                              return null;
                            }
                            return (
                              <View
                                style={{
                                  position: "absolute",
                                  left: Math.round(x),
                                  top: Math.round(y),
                                  width: d.width,
                                  height: d.len,
                                  borderRadius: 1,
                                  backgroundColor: "#DBEAFE",
                                  opacity: d.alpha,
                                }}
                              />
                            );
                          })
                        : null}
                      <Image
                        src={CLOUD_RAIN_NEAR_SVG}
                        style={{ position: "absolute", left: nearL, top: nearT, width: nearCloudW, height: nearCloudH }}
                      />
                    </>
                  );
                }

                if (id === "snow") {
                  const farL = Math.round((wide ? w * 0.42 : w * 0.14) + px * 0.40 + Math.sin(t * 0.018) * 6);
                  const farT = Math.round(h * 0.04 + py * 0.34);
                  const nearL = Math.round((wide ? w * 0.48 : w * 0.30) + px * 1.18 + Math.cos(t * 0.022) * 5);
                  const nearT = Math.round((wide ? h * 0.16 : h * 0.16) + py * 1.00);

                  return (
                    <>
                      <Image
                        src={CLOUD_SNOW_FAR_SVG}
                        style={{ position: "absolute", left: farL, top: farT, width: stormFarW, height: stormFarH }}
                      />
                      <Image
                        src={CLOUD_SNOW_NEAR_SVG}
                        style={{ position: "absolute", left: nearL, top: nearT, width: nearCloudW, height: nearCloudH }}
                      />
                      {!app.transparent
                        ? SNOW_SEEDS.map((f) => {
                            const y = (f.v0 * h + t * f.speed) % h;
                            const x =
                              ((f.u0 * w + Math.sin(f.phase + t * 0.12) * 10 * f.depth + px * f.depth * 0.7) % w + w) %
                              w;
                            if (!insideRoundedRect(x, y, w, h, rad, 8)) return null;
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
                          })
                        : null}
                    </>
                  );
                }

                // Night scene: two-depth twinkling stars + photorealistic cratered moon + moonlit foreground cloud
                const moonL = Math.round((wide ? w - moonSz * 0.92 : w - moonSz * 0.82) + px * 0.58);
                const moonT = Math.round((wide ? -moonSz * 0.10 : -moonSz * 0.12) + py * 0.52);
                const nightCloudL = Math.round((wide ? w * 0.48 : w * 0.30) + px * 1.20 + Math.cos(t * 0.020) * 5);
                const nightCloudT = Math.round((wide ? h * 0.30 : h * 0.30) + py * 1.04);

                return (
                  <>
                    {!app.transparent
                      ? STAR_SEEDS.map((st) => {
                          const x = st.u * w + px * st.depth;
                          const y = st.v * h + py * st.depth;
                          if (!insideRoundedRect(x, y, w, h, rad, 8)) return null;
                          const op = st.baseAlpha * (0.56 + 0.44 * Math.sin(st.phase + t * 0.20));
                          const sz = Math.max(2, Math.round(st.size));
                          return (
                            <View
                              style={{
                                position: "absolute",
                                left: Math.round(x),
                                top: Math.round(y),
                                width: sz,
                                height: sz,
                                borderRadius: sz / 2,
                                backgroundColor: "#E2EEFF",
                                opacity: op,
                              }}
                            />
                          );
                        })
                      : null}
                    <Image
                      src={MOON_HERO_SVG}
                      style={{ position: "absolute", left: moonL, top: moonT, width: moonSz, height: moonSz }}
                    />
                    <Image
                      src={CLOUD_NIGHT_NEAR_SVG}
                      style={{
                        position: "absolute",
                        left: nightCloudL,
                        top: nightCloudT,
                        width: nearCloudW,
                        height: nearCloudH,
                      }}
                    />
                  </>
                );
              }}
            </View>

            {/* Layer 5: Coordinated Foreground Typography & Minimal Scene Dots */}
            <View
              style={{
                position: "relative",
                width: w,
                height: h,
                paddingHorizontal: padX,
                paddingTop: padY,
                paddingBottom: padY,
                flexDirection: wide ? "row" : "column",
                alignItems: wide ? "stretch" : "stretch",
                justifyContent: "space-between",
              }}
            >
              {/* Primary Metric Zone (City + Temperature) */}
              <View
                style={{
                  flexDirection: "column",
                  alignItems: "flex-start",
                  justifyContent: wide ? "space-between" : "flex-start",
                  gap: wide ? 4 : 2,
                }}
              >
                <View style={{ flexDirection: "column", alignItems: "flex-start", gap: 2 }}>
                  <View style={{ flexDirection: "row", alignItems: "center", gap: 4 }}>
                    <Image src={LOCATION_ARROW_SVG} style={{ width: 11, height: 11 }} />
                    <Text
                      style={{
                        fontSize: compact ? 12 : 13,
                        fontWeight: "600",
                        color: textMain,
                        lineHeight: compact ? 16 : 18,
                      }}
                    >
                      {() => current().city}
                    </Text>
                  </View>
                  <Text
                    style={{
                      fontSize: tempPx,
                      fontWeight: app.isFluent ? "400" : "300",
                      color: textMain,
                      lineHeight: tempLineH,
                    }}
                  >
                    {() => `${current().temp}°`}
                  </Text>
                </View>

                {wide ? (
                  <View style={{ flexDirection: "column", alignItems: "flex-start", gap: 2 }}>
                    <Text
                      style={{
                        fontSize: 13,
                        fontWeight: "600",
                        color: textMain,
                        lineHeight: 17,
                      }}
                    >
                      {() => current().condition}
                    </Text>
                    <Text
                      style={{
                        fontSize: 11,
                        fontWeight: "500",
                        color: textSub,
                        lineHeight: 15,
                      }}
                    >
                      {() => `最高 ${current().high}°  最低 ${current().low}°`}
                    </Text>
                  </View>
                ) : null}
              </View>

              {/* Bottom Condition & Interactive Scene Switcher */}
              <View
                style={{
                  flexDirection: wide ? "column" : "row",
                  alignItems: wide ? "flex-end" : "flex-end",
                  justifyContent: wide ? "flex-end" : "space-between",
                  gap: 6,
                }}
              >
                {!wide ? (
                  <View
                    onPress={() => {
                      svc.actions.cycleScene();
                      ctrl.publishState();
                    }}
                    style={{
                      flexDirection: "column",
                      alignItems: "flex-start",
                      gap: 1,
                    }}
                  >
                    <Text
                      style={{
                        fontSize: compact ? 12 : 13,
                        fontWeight: "600",
                        color: textMain,
                        lineHeight: compact ? 16 : 17,
                      }}
                    >
                      {() => current().condition}
                    </Text>
                    <Text
                      style={{
                        fontSize: compact ? 10 : 11,
                        fontWeight: "500",
                        color: textSub,
                        lineHeight: compact ? 14 : 15,
                      }}
                    >
                      {() => `最高 ${current().high}°  最低 ${current().low}°`}
                    </Text>
                  </View>
                ) : null}

                {/* Subtle Glass Scene Indicator Pill */}
                <View
                  style={{
                    flexDirection: "row",
                    alignItems: "center",
                    gap: 4,
                    paddingHorizontal: 6,
                    paddingVertical: 5,
                    borderRadius: app.isPixel ? 0 : app.isFluent ? 4 : 999,
                    backgroundColor: app.transparent ? "#00000038" : "#00000024",
                  }}
                >
                  {() =>
                    WEATHER_ORDER.map((id) => (
                      <View
                        onPress={() => {
                          svc.actions.setScene(id);
                          ctrl.publishState();
                        }}
                        style={{
                          width: svc.activeId() === id ? 12 : 5,
                          height: 5,
                          borderRadius: dotRadius,
                          backgroundColor: svc.activeId() === id ? "#FFFFFFF2" : "#FFFFFF66",
                        }}
                      />
                    ))
                  }
                </View>
              </View>
            </View>
          </View>
        );
      }}
    </View>
  );
}

export const WeatherCard = WeatherWidget;
export default WeatherWidget;

function StandaloneWeatherWidget() {
  let placed = false;
  let curW = DEFAULT_SIZE;
  let curH = DEFAULT_SIZE;

  const offResized = host.on("ewok.window.resized", (ev: unknown) => {
    const obj = ev as { width?: number; height?: number } | null;
    if (obj && typeof obj.width === "number" && obj.width > 0) curW = Math.round(obj.width);
    if (obj && typeof obj.height === "number" && obj.height > 0) curH = Math.round(obj.height);
  });

  const placeForDisplay = (raw: unknown) => {
    const obj = raw as {
      width?: number;
      height?: number;
      display?: { width?: number; height?: number };
    } | null;
    const d = obj?.display ?? obj;
    if (!d || typeof d.width !== "number" || typeof d.height !== "number") return;
    if (placed) return;
    placed = true;
    if (d.width < 640) {
      const x = Math.max(12, Math.round((d.width - curW) / 2));
      const y = Math.max(400, Math.min(d.height - curH - 140, Math.round(d.height * 0.56)));
      Window.get("weather-widget")?.setBounds({
        origin: { x, y },
        size: { width: curW, height: curH },
      });
    } else {
      Window.get("weather-widget")?.setBounds({
        origin: { x: 44, y: 48 },
        size: { width: curW, height: curH },
      });
    }
  };
  const offConn = host.on("ewok.connected", placeForDisplay);
  const offDisp = host.on("ewok.display.changed", placeForDisplay);
  void host.call("ewok.display.info", {}).then(placeForDisplay).catch(() => {});
  cleanup(() => {
    offResized();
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
      resizable={true}
      minSize={{ width: MIN_SIZE, height: MIN_SIZE }}
      maxSize={{ width: 520, height: 420 }}
      defaultPosition={{ x: 44, y: 48 }}
      defaultSize={{ width: DEFAULT_SIZE, height: DEFAULT_SIZE }}
    >
      <WeatherWidget />
    </Window>
  );
}

mountIfRoot("os.widget.Weather", () => <StandaloneWeatherWidget />);
