---
name: video
description: Browse local AVI video clips and control playback, seeking, mute, and volume in Video (os.app.Video / os.service.Video).
---

# Video (`@ewok/video`)

## Entities
- **`os.service.Video`** (`service/videoService.ts`): Scans `/usr/media/video` and drives `desk-video` subsurface playback (`loadLibrary`, `selectClip`, `stepClip`, `togglePlay`, `toggleMute`, `seekBy`, `seekRatio`, `setVolume`).
- **`os.widget.VideoPlayer`** (`widgets/player/VideoPlayerWidget.tsx`): Embeddable theater viewport, transport deck, and library sidebar.
- **`os.app.Video`** (`app/App.tsx`): Window shell hosting `<VideoPlayerWidget />`.
