---
name: weather
description: Display and switch EwokOS desktop weather scenes and atmospheric conditions via os.widget.Weather and os.service.Weather.
---

# Weather (`@ewok/weather`)

## Entities
- **`os.service.Weather`** (`service/weatherService.ts`): Headless weather scene state (`sunny`, `rain`, `snow`, `night`).
  - Actions: `setScene(id)`, `cycleScene()`, `getState()`.
- **`os.widget.Weather`** (`widget/WeatherWidget.tsx`): Standalone desktop squircle widget (`standalone: true`), also embeddable via `<WeatherCard />`.

## Usage
- Launch standalone desktop widget via `/apps/weather-widget`.
- Click the bottom-right emblem or scene dots to switch between Sunny (San Francisco), Rain (Seattle), Snow (Zermatt), and Clear Night (Los Angeles).
