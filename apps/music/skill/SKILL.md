---
name: music
description: Browse local MP3 tracks and control audio playback, volume, seeking, and real-time visualizer modes in Music (os.app.Music / os.service.Music).
---

# Music (`@ewok/music`)

## Entities
- **`os.service.Music`** (`service/musicService.ts`): Scans `/usr/media/audio` and drives `desk-audio` playback (`loadLibrary`, `selectTrack`, `togglePlay`, `stepTrack`, `setMode`, `seekToRatio`, `setVolume`, `toggleMute`).
- **`os.widget.MusicPlayer`** (`widgets/player/MusicPlayerWidget.tsx`): Embeddable audio player deck, visualizer stage, and library sidebar.
- **`os.app.Music`** (`app/App.tsx`): Window shell hosting `<MusicPlayerWidget />`.

## Visualizer Modes
- `0`: Spectrum
- `1`: Wave
- `2`: Aurora
