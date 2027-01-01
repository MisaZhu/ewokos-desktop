---
name: matrix3d
description: Control the 3D Volumetric Matrix Digital Rain app (camera fly-through, orbit, bullet-time, tunnel vortex, optical Depth-of-Field focus plane & aperture, color themes, speed, and density).
---

# Matrix 3D Skill

Launch and control `os.app.Matrix3d` (`os.widget.Matrix3dViewport`):

- `setCamMode`: `0` Fly-Through, `1` 3D Orbit, `2` Bullet-Time, `3` Tunnel Vortex
- `setPalette`: `0` Classic Green, `1` Zion Cyan, `2` Sentinel Red
- `setFocus`: focal plane distance in meters (`2.0..20.0`, default `6.2`)
- `setDof`: optical Depth-of-Field aperture strength (`0.0..2.5`, default `1.25`)
- `setSpeed`: falling speed multiplier (`0.1..3.0`)
- `setDensity`: number of active 3D rain columns (`40..180`)
- `toggleFreeze`: freeze or resume digital rain while keeping 3D camera movable
