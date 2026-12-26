---
name: studio3d
description: Render and control real-time 3D scenes, shading modes, lighting, camera orbit, and target FPS in Studio 3D (os.app.Studio3d / os.service.Studio3d).
---

# Studio 3D (`@ewok/studio3d`)

## Entities
- **`os.service.Studio3d`** (`service/studio3dService.ts`): Controls the `desk-3d` subsurface renderer (`setScene`, `setShade`, `setLight`, `orbit`, `adjustZoom`, `toggleSpin`, `cycleRefresh`, `reset`).
- **`os.widget.Studio3dViewport`** (`widgets/viewport/Studio3dViewportWidget.tsx`): Embeddable 3D viewport with camera toolbar and adaptive scene/shading/lighting inspector.
- **`os.app.Studio3d`** (`app/App.tsx`): Window shell hosting `<Studio3dViewportWidget />`.

## Scenes & Modes
- Scenes: `0` Torus Knot, `1` Solar Orrery, `2` Crystal Core, `3` Wave Field.
- Shading: `0` Solid, `1` Wireframe, `2` Normals, `3` Hologram.
- Lighting: `0` Cyan, `1` Neon, `2` Emerald.
