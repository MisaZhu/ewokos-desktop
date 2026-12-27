---
name: settings
description: Configure EwokOS themes, wallpapers, display resolution, Wi-Fi, Bluetooth, IME input sources, Apps/Widgets/Services/Skills visibility (Desktop & Dock), and shell mode in Settings (os.app.Settings / os.service.Settings).
---

# Settings (`@ewok/settings`)

## Entities
- **`os.service.Settings`** (`settings-service/SettingsService.ts`): Theme catalog, wallpaper presets, and system preferences metadata.
- **`os.widget.SettingsAppearance`** (`settings-appearance-widget/SettingsAppearanceWidget.tsx`): Appearance, Wallpaper, and Dock/Taskbar panes.
- **`os.widget.SettingsApps`** (`settings-apps-widget/SettingsAppsWidget.tsx`): NSH, C, and X apps, Services, Widgets, and Skills manager with live Desktop/Dock/Widget visibility toggles and double-click row launch.
- **`os.widget.SettingsConnectivity`** (`settings-connectivity-widget/SettingsConnectivityWidget.tsx`): Wi-Fi, Bluetooth, and About panes.
- **`os.widget.SettingsKeyboard`** (`settings-keyboard-widget/SettingsKeyboardWidget.tsx`): Keyboard & IME input source management pane.
- **`os.widget.SettingsSystem`** (`settings-system-widget/SettingsSystemWidget.tsx`): Display, Sound, and General / Shell mode panes.
- **`os.app.Settings`** (`Settings.tsx`): Responsive System Settings window (iOS grouped push navigation on compact mobile; macOS/Win11 sidebar split on desktop).
