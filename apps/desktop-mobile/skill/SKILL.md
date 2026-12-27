# Desktop Mobile Shell (`os.app.DesktopMobile`)

EwokOS touch-first mobile shell providing the status bar, springboard home screen, control shade, recents overlay, assistive button, and zero-occlusion Douyin-style vertical full-screen app feed switching.

## Entities
- **App (Shell)**: `os.app.DesktopMobile` (`app/App.tsx`, `role: "shell"`)
- **Service**: `os.service.MobileAppFeed` (`service/appFeedController.ts`)
- **Widgets**: `os.widget.StatusBar`, `os.widget.HomeScreen`, `os.widget.ControlShade`, `os.widget.RecentsOverlay`, `os.widget.AssistiveButton`, `os.widget.AppFeedHud`

## Vertical App Switching (Zero-Occlusion Nested-Scroll Handoff)
- Zero floating rail or layout intrusion: apps always keep 100% of the screen.
- When 2+ apps are open and no overlay/keyboard is active, the shell dynamically grabs `app_feed` (`DESK_GESTURE_APP_FEED`):
  - **Non-scrollable areas / apps**: swipe vertically anywhere on screen for 1:1 edge-to-edge Douyin-style app switching.
  - **Scrollable `<Scroll>` views**: normal vertical scrolling is 100% preserved; mid-list swipes never accidentally switch apps; pulling further when already at the top or bottom boundary hands off cleanly to the compositor (`DESK_REQ_GESTURE_HANDOFF`) for 1:1 switching.
  - **Direct bypass from anywhere**: pull vertically or scroll mouse wheel on the existing top `StatusBar`, or press `Alt + Mouse Wheel` anywhere on screen.
- `mobile-feed-hud` appears transiently only during active drag/transition and unmaps automatically at rest.
