// os.service.Weather — Headless Weather state & atmospheric preset provider.

import { signal } from "nsh";
import { defineService } from "../../shared/entity";

export type WeatherId = "sunny" | "rain" | "snow" | "night";

export interface WeatherSpec {
  id: WeatherId;
  city: string;
  temp: number;
  condition: string;
  high: number;
  low: number;
  label: string;
}

export const WEATHER_ORDER: readonly WeatherId[] = ["sunny", "rain", "snow", "night"];

export const WEATHER_SPECS: Record<WeatherId, WeatherSpec> = {
  sunny: { id: "sunny", city: "旧金山", temp: 21, condition: "晴朗", high: 21, low: 13, label: "晴朗" },
  rain: { id: "rain", city: "西雅图", temp: 13, condition: "降雨", high: 15, low: 9, label: "降雨" },
  snow: { id: "snow", city: "策马特", temp: -2, condition: "降雪", high: 1, low: -7, label: "降雪" },
  night: { id: "night", city: "洛杉矶", temp: 14, condition: "晴夜", high: 19, low: 11, label: "晴夜" },
};

export function createWeatherService(initial: WeatherId = "sunny") {
  const activeId = signal<WeatherId>(initial);
  const current = () => WEATHER_SPECS[activeId()];

  return defineService("os.service.Weather", {
    activeId,
    current,
    actions: {
      setScene(id: WeatherId) {
        if (id in WEATHER_SPECS) activeId.set(id);
        return WEATHER_SPECS[activeId()];
      },
      cycleScene() {
        const idx = WEATHER_ORDER.indexOf(activeId());
        const next = WEATHER_ORDER[(idx + 1) % WEATHER_ORDER.length];
        activeId.set(next);
        return WEATHER_SPECS[next];
      },
      getState() {
        return WEATHER_SPECS[activeId()];
      },
    },
  });
}

export const weatherService = createWeatherService();
