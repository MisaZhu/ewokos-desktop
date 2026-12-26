---
name: settings
description: Configure EwokOS themes, wallpapers, display resolution, Wi-Fi, Bluetooth, IME input sources, and shell mode in Settings (os.app.Settings / os.service.Settings).
---

# Settings (`@ewok/settings`)

## Entities
- **`os.service.Settings`** (`service/settingsService.ts`): Theme catalog, wallpaper presets, and system preferences metadata.
- **`os.widget.SettingsAppearance`** (`widgets/AppearancePanes.tsx`): Appearance, Wallpaper, and Dock/Taskbar panes.
- **`os.widget.SettingsConnectivity`** (`widgets/ConnectivityPanes.tsx`): Wi-Fi, Bluetooth, and About panes.
- **`os.widget.SettingsKeyboard`** (`widgets/KeyboardPane.tsx`): Keyboard & IME input source management pane.
- **`os.widget.SettingsSystem`** (`widgets/SystemPanes.tsx`): Display & General / Shell mode panes.
- **`os.app.Settings`** (`app/App.tsx`): Responsive System Settings window (iOS grouped push navigation on compact mobile; macOS/Win11 sidebar split on desktop).
