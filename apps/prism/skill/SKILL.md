---
name: prism
description: Explore Desk Protocol v1.2 compositor capabilities (backdrop blur, spring transforms, Expose, live capture mirroring, click-through portals, and 3D subsurfaces) in Prism.
---

# Prism (`@ewok/prism`)

## Entities
- **`os.service.Prism`** (`service/prismService.ts`): Desk v1.2 compositor RPC wrapper (`queryGpuCaps`, `listWindows`, `setBackdrop`, `setTransform`, `setRegions`, `setCursor`, `setCapturePreview`).
- **`os.widget.PrismStudio`** (`widgets/studio/PrismStudioWidget.tsx`): Embeddable spatial compositor lab stage & controls.
- **`os.app.Prism`** (`app/App.tsx`): Window shell hosting `<PrismStudioWidget />` with Escape-key Expose exit.
