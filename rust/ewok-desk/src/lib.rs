//! Zero-NSH native Rust GUI & self-drawn canvas SDK for EwokOS and Unkernel.
//!
//! Connects directly to `deskd` over Desk Protocol v1.3 (`libdesk`) without
//! depending on NSH, QuickJS, or any external UI framework. Developers can:
//! - draw directly into shared-memory `ARGB8888` surfaces via [`Canvas`] or
//!   raw [`Surface::pixels_mut`] (`tiny-skia`, `egui`, software 3D, etc.),
//! - handle typed window, pointer, keyboard, text, touch, and theme events via
//!   [`DeskConn::wait_event`] / [`DeskConn::peek_event`], and
//! - resize windows atomically with [`Window::resize`].

#![allow(unsafe_code)]

pub mod canvas;
mod ffi;

use std::ffi::CString;
use std::fmt;
use std::ptr::{self, NonNull};
use std::slice;

pub use canvas::{Canvas, argb, blend_over, lerp_color, rgb};

/// Desk protocol window types (`DESK_WIN_TYPE_*`).
pub mod win_type {
    /// Ordinary application window.
    pub const NORMAL: u32 = 0;
    /// Dialog window.
    pub const DIALOG: u32 = 1;
    /// Override-redirect popup menu.
    pub const POPUP: u32 = 2;
    /// Non-interactive tooltip.
    pub const TOOLTIP: u32 = 3;
    /// Dock / panel / status bar.
    pub const PANEL: u32 = 4;
    /// Desktop wallpaper layer.
    pub const DESKTOP: u32 = 5;
    /// Top-most notification toast.
    pub const NOTIFICATION: u32 = 6;
    /// Desktop widget layer.
    pub const WIDGET: u32 = 7;
}

/// Desk protocol window flags (`DESK_WIN_FLAG_*`).
pub mod win_flag {
    /// Compositor draws native titlebar and border decorations.
    pub const DECORATED: u32 = 1 << 0;
    /// User may interactively resize the window.
    pub const RESIZABLE: u32 = 1 << 1;
    /// Maximize button enabled.
    pub const MAXIMIZABLE: u32 = 1 << 2;
    /// Minimize button enabled.
    pub const MINIMIZABLE: u32 = 1 << 3;
    /// Keep window above normal siblings.
    pub const ALWAYS_ON_TOP: u32 = 1 << 4;
    /// Never take keyboard focus.
    pub const NO_FOCUS: u32 = 1 << 5;
    /// Click-through window.
    pub const NO_INPUT: u32 = 1 << 6;
    /// Hide cursor while over this window.
    pub const HIDE_CURSOR: u32 = 1 << 7;
    /// Receive raw touch events without pointer synthesis.
    pub const TOUCH_NATIVE: u32 = 1 << 8;
    /// Honor explicit `(x, y)` placement (popups/tooltips).
    pub const POSITION_FIXED: u32 = 1 << 9;
    /// Hide window from taskbar / switcher.
    pub const SKIP_TASKBAR: u32 = 1 << 10;
    /// Request focus on map.
    pub const TAKE_FOCUS: u32 = 1 << 11;
    /// Disable compositor show/hide transitions.
    pub const NO_ANIM: u32 = 1 << 12;
    /// Force dark native titlebar/border chrome for this window.
    pub const SCHEME_DARK: u32 = 1 << 15;
    /// Force light native titlebar/border chrome for this window.
    pub const SCHEME_LIGHT: u32 = 1 << 16;

    /// Standard decorated, resizable desktop application window flags.
    pub const DEFAULT_APP: u32 = DECORATED | RESIZABLE | MAXIMIZABLE | MINIMIZABLE | TAKE_FOCUS;
}

/// Desk protocol surface flags (`DESK_SURFACE_FLAG_*`).
pub mod surface_flag {
    /// Client guarantees every pixel has `alpha == 0xFF`.
    pub const OPAQUE: u32 = 1 << 0;
    /// Per-pixel alpha blending enabled.
    pub const ALPHA: u32 = 1 << 1;
    /// Zero-copy 2-slot shared-memory swapchain.
    pub const DOUBLE_BUFFER: u32 = 1 << 2;
}

/// Window lifecycle state constants (`DESK_LIFECYCLE_*`).
pub mod lifecycle {
    /// Window is visible and focused.
    pub const ACTIVE: u32 = 0;
    /// Window is visible but unfocused.
    pub const INACTIVE: u32 = 1;
    /// Window is hidden, minimized, or fully occluded.
    pub const BACKGROUND: u32 = 2;
    /// Window is suspended in background; throttle work and reclaim SHM/caches.
    pub const SUSPENDED: u32 = 3;
}

/// Pointer button bitmask constants (`DESK_BTN_*`).
pub mod button {
    /// Left / primary mouse button.
    pub const LEFT: u32 = 1 << 0;
    /// Middle mouse button.
    pub const MIDDLE: u32 = 1 << 1;
    /// Right / secondary mouse button.
    pub const RIGHT: u32 = 1 << 2;
}

/// Common USB HID keyboard usages (`DESK_KEY_*`).
pub mod key {
    /// Enter / Return.
    pub const ENTER: u32 = 0x28;
    /// Escape.
    pub const ESC: u32 = 0x29;
    /// Backspace.
    pub const BACKSPACE: u32 = 0x2A;
    /// Tab.
    pub const TAB: u32 = 0x2B;
    /// Spacebar.
    pub const SPACE: u32 = 0x2C;
    /// Right arrow.
    pub const RIGHT: u32 = 0x4F;
    /// Left arrow.
    pub const LEFT: u32 = 0x50;
    /// Down arrow.
    pub const DOWN: u32 = 0x51;
    /// Up arrow.
    pub const UP: u32 = 0x52;
}

/// Error returned by `ewok-desk` operations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeskError {
    /// Failed to connect to `deskd` (`/dev/desk` or `DESK_SOCKET`).
    ConnectFailed,
    /// A string argument contained an interior NUL byte.
    InvalidString,
    /// Surface allocation failed.
    SurfaceCreateFailed,
    /// `libdesk` returned a negative protocol/transport status code.
    Protocol(i32),
}

impl fmt::Display for DeskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ConnectFailed => write!(f, "failed to connect to deskd"),
            Self::InvalidString => write!(f, "string contains interior NUL byte"),
            Self::SurfaceCreateFailed => write!(f, "failed to allocate shared-memory surface"),
            Self::Protocol(code) => write!(f, "desk protocol error ({code})"),
        }
    }
}

impl std::error::Error for DeskError {}

/// Convenience result alias for `ewok-desk`.
pub type Result<T> = std::result::Result<T, DeskError>;

/// Rectangle in pixel coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    /// Left edge X.
    pub x: i32,
    /// Top edge Y.
    pub y: i32,
    /// Width in pixels.
    pub w: i32,
    /// Height in pixels.
    pub h: i32,
}

impl Rect {
    /// Creates a new rectangle.
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    /// Returns `true` if `(px, py)` lies within `[x, x+w) × [y, y+h)`.
    pub const fn contains(self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

/// System or per-window color scheme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorScheme {
    /// Light mode (`DESK_COLOR_SCHEME_LIGHT == 0`).
    Light,
    /// Dark mode (`DESK_COLOR_SCHEME_DARK == 1`).
    Dark,
}

impl ColorScheme {
    const fn from_raw(v: u32) -> Self {
        if v == 1 { Self::Dark } else { Self::Light }
    }
}

/// Display geometry reported by `deskd`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisplayInfo {
    /// Logical width in physical pixels.
    pub width: u32,
    /// Logical height in physical pixels.
    pub height: u32,
    /// Rotation enum (`0/90/180/270`).
    pub rotation: u32,
    /// UI scale factor × 1000 (`1000` = 1.0x, `2000` = 2.0x).
    pub scale_milli: u32,
    /// Refresh rate in Hz.
    pub refresh_hz: u32,
    /// Display shape type (`0` = rectangle, `1` = round, ...).
    pub shape_type: u32,
    /// Safe-area rectangle inside the display.
    pub safe_area: Rect,
}

impl DisplayInfo {
    /// Returns the floating-point UI scale factor (`1.0`, `2.0`, ...).
    pub fn scale(&self) -> f32 {
        (self.scale_milli.max(500) as f32) / 1000.0
    }
}

/// Active desktop theme metadata reported by `deskd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeInfo {
    /// Monotonically increasing theme generation counter.
    pub generation: u32,
    /// Active light/dark scheme.
    pub color_scheme: ColorScheme,
    /// Active accent color (`0xAARRGGBB`).
    pub accent_argb: u32,
    /// Active theme name (e.g. `"macos"`, `"win11"`).
    pub name: String,
}

/// Authoritative window configure snapshot from `deskd`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowConfigure {
    /// Window identifier.
    pub win_id: i32,
    /// Content X in display coordinates.
    pub x: i32,
    /// Content Y in display coordinates.
    pub y: i32,
    /// Content width in pixels.
    pub width: u32,
    /// Content height in pixels.
    pub height: u32,
    /// Effective window state (`NORMAL`/`MAXIMIZED`/`MINIMIZED`/`FULLSCREEN`).
    pub state: u32,
    /// Effective granted window flags.
    pub flags: u32,
    /// Monotonic configure epoch to pass to [`Window::ack_configure`].
    pub epoch: u32,
}

/// Typed event delivered by `deskd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Window geometry/state changed; resize the surface if dimensions differ
    /// and acknowledge `conf.epoch`.
    Configure(WindowConfigure),
    /// User or WM requested closing `win_id`.
    Close {
        /// Target window id.
        win_id: i32,
        /// Close reason (`1` = user, `2` = WM, `3` = session).
        reason: u32,
    },
    /// Window gained keyboard focus.
    FocusIn {
        /// Target window id.
        win_id: i32,
    },
    /// Window lost keyboard focus.
    FocusOut {
        /// Target window id.
        win_id: i32,
    },
    /// Window state transitioned.
    WindowState {
        /// Target window id.
        win_id: i32,
        /// New window state.
        state: u32,
        /// Matching configure epoch.
        epoch: u32,
    },
    /// Compositor finished presenting a committed frame.
    FrameDone {
        /// Target window id.
        win_id: i32,
        /// Frame sequence id.
        frame_id: u32,
        /// Server monotonic presentation timestamp in microseconds.
        presentation_us: u32,
    },
    /// Pointer entered window.
    PointerEnter {
        /// Target window id.
        win_id: i32,
        /// X coordinate.
        x: i32,
        /// Y coordinate.
        y: i32,
    },
    /// Pointer left window.
    PointerLeave {
        /// Target window id.
        win_id: i32,
    },
    /// Pointer moved.
    PointerMotion {
        /// Target window id.
        win_id: i32,
        /// X coordinate.
        x: i32,
        /// Y coordinate.
        y: i32,
        /// Relative X delta.
        dx: i32,
        /// Relative Y delta.
        dy: i32,
        /// Active modifier bitmask.
        modifiers: u32,
    },
    /// Pointer button pressed or released.
    PointerButton {
        /// Target window id.
        win_id: i32,
        /// X coordinate.
        x: i32,
        /// Y coordinate.
        y: i32,
        /// Button that changed (`button::LEFT`, ...).
        button: u32,
        /// Full bitmask of buttons currently held (if `button & buttons != 0`, it was pressed).
        buttons: u32,
        /// Active modifier bitmask.
        modifiers: u32,
    },
    /// Scroll wheel axis delta (120 = one notch).
    PointerAxis {
        /// Target window id.
        win_id: i32,
        /// X coordinate.
        x: i32,
        /// Y coordinate.
        y: i32,
        /// `0` = vertical, `1` = horizontal.
        axis: u32,
        /// Delta in 1/120 notch units.
        value: i32,
        /// Active modifier bitmask.
        modifiers: u32,
    },
    /// Physical key pressed (USB HID usage).
    KeyPress {
        /// Target window id.
        win_id: i32,
        /// USB HID keycode.
        keycode: u32,
        /// Active modifier bitmask.
        modifiers: u32,
        /// Non-zero for auto-repeat events.
        repeat: u32,
    },
    /// Physical key released.
    KeyRelease {
        /// Target window id.
        win_id: i32,
        /// USB HID keycode.
        keycode: u32,
        /// Active modifier bitmask.
        modifiers: u32,
    },
    /// UTF-8 committed text input (keyboard layout or IME).
    TextInput {
        /// Target window id.
        win_id: i32,
        /// Committed UTF-8 text.
        text: String,
    },
    /// Touch contact began.
    TouchDown {
        /// Target window id.
        win_id: i32,
        /// Touch slot.
        slot: i32,
        /// Contact id.
        id: i32,
        /// X coordinate.
        x: i32,
        /// Y coordinate.
        y: i32,
        /// Contact pressure (`0..=1024`).
        pressure: u32,
    },
    /// Touch contact moved.
    TouchMotion {
        /// Target window id.
        win_id: i32,
        /// Touch slot.
        slot: i32,
        /// Contact id.
        id: i32,
        /// X coordinate.
        x: i32,
        /// Y coordinate.
        y: i32,
        /// Contact pressure (`0..=1024`).
        pressure: u32,
    },
    /// Touch contact lifted.
    TouchUp {
        /// Target window id.
        win_id: i32,
        /// Touch slot.
        slot: i32,
        /// Contact id.
        id: i32,
        /// X coordinate.
        x: i32,
        /// Y coordinate.
        y: i32,
    },
    /// Touch sequence cancelled.
    TouchCancel {
        /// Target window id.
        win_id: i32,
    },
    /// Display mode, scale, or rotation changed.
    DisplayChanged {
        /// Display index.
        display_index: u32,
        /// Change bitmask.
        changed_mask: u32,
        /// New width.
        width: u32,
        /// New height.
        height: u32,
        /// New scale × 1000.
        scale_milli: u32,
        /// New rotation.
        rotation: u32,
    },
    /// System color scheme / accent color changed.
    ThemeChanged {
        /// New theme generation.
        generation: u32,
        /// New system color scheme.
        color_scheme: ColorScheme,
        /// New accent color (`0xAARRGGBB`).
        accent_argb: u32,
    },
    /// Window lifecycle state changed (`ACTIVE`/`INACTIVE`/`BACKGROUND`/`SUSPENDED`).
    Lifecycle {
        /// Target window id.
        win_id: i32,
        /// Lifecycle state enum.
        state: u32,
        /// Transition reason.
        reason: u32,
    },
    /// Any other protocol event type not explicitly decoded above.
    Other {
        /// Raw `DESK_EVT_*` type id.
        evt_type: u16,
        /// Associated window id, if any.
        win_id: i32,
    },
}

fn decode_event(raw: &ffi::RawEvent) -> Event {
    match raw.evt_type {
        0x8001 => Event::Configure(WindowConfigure {
            win_id: raw.win_id,
            x: raw.i0,
            y: raw.i1,
            width: raw.i2.max(0) as u32,
            height: raw.i3.max(0) as u32,
            state: raw.u0,
            flags: raw.u1,
            epoch: raw.u2,
        }),
        0x8002 => Event::Close {
            win_id: raw.win_id,
            reason: raw.u0,
        },
        0x8003 => Event::FocusIn { win_id: raw.win_id },
        0x8004 => Event::FocusOut { win_id: raw.win_id },
        0x8005 => Event::WindowState {
            win_id: raw.win_id,
            state: raw.u0,
            epoch: raw.u1,
        },
        0x8006 => Event::FrameDone {
            win_id: raw.win_id,
            frame_id: raw.u0,
            presentation_us: raw.u1,
        },
        0x8008 => Event::DisplayChanged {
            display_index: raw.u0,
            changed_mask: raw.u1,
            width: raw.u2,
            height: raw.u3,
            scale_milli: raw.i0.max(0) as u32,
            rotation: raw.i1.max(0) as u32,
        },
        0x800A => Event::ThemeChanged {
            generation: raw.u0,
            color_scheme: ColorScheme::from_raw(raw.u1),
            accent_argb: raw.u2,
        },
        0x800C => Event::Lifecycle {
            win_id: raw.win_id,
            state: raw.u0,
            reason: raw.u1,
        },
        0x8010 => Event::PointerEnter {
            win_id: raw.win_id,
            x: raw.i0,
            y: raw.i1,
        },
        0x8011 => Event::PointerLeave { win_id: raw.win_id },
        0x8012 => Event::PointerMotion {
            win_id: raw.win_id,
            x: raw.i0,
            y: raw.i1,
            dx: raw.i2,
            dy: raw.i3,
            modifiers: raw.u0,
        },
        0x8013 => Event::PointerButton {
            win_id: raw.win_id,
            x: raw.i0,
            y: raw.i1,
            button: raw.u0,
            buttons: raw.u1,
            modifiers: raw.u2,
        },
        0x8014 => Event::PointerAxis {
            win_id: raw.win_id,
            x: raw.i0,
            y: raw.i1,
            axis: raw.u0,
            value: raw.i2,
            modifiers: raw.u1,
        },
        0x8020 => Event::KeyPress {
            win_id: raw.win_id,
            keycode: raw.u0,
            modifiers: raw.u1,
            repeat: raw.u2,
        },
        0x8021 => Event::KeyRelease {
            win_id: raw.win_id,
            keycode: raw.u0,
            modifiers: raw.u1,
        },
        0x8022 => {
            let n = (raw.text_len as usize).min(raw.text.len());
            let text = String::from_utf8_lossy(&raw.text[..n]).into_owned();
            Event::TextInput {
                win_id: raw.win_id,
                text,
            }
        }
        0x8024 => Event::TouchDown {
            win_id: raw.win_id,
            slot: raw.i2,
            id: raw.i3,
            x: raw.i0,
            y: raw.i1,
            pressure: raw.u0,
        },
        0x8025 => Event::TouchMotion {
            win_id: raw.win_id,
            slot: raw.i2,
            id: raw.i3,
            x: raw.i0,
            y: raw.i1,
            pressure: raw.u0,
        },
        0x8026 => Event::TouchUp {
            win_id: raw.win_id,
            slot: raw.i2,
            id: raw.i3,
            x: raw.i0,
            y: raw.i1,
        },
        0x8027 => Event::TouchCancel { win_id: raw.win_id },
        other => Event::Other {
            evt_type: other,
            win_id: raw.win_id,
        },
    }
}

/// Active client connection to `deskd`.
pub struct DeskConn {
    raw: NonNull<ffi::DeskConnRaw>,
}

impl DeskConn {
    /// Connects to `deskd`.
    ///
    /// Pass `None` for the platform default (`/dev/desk` on EwokOS, or
    /// `$DESK_SOCKET` / `/tmp/desk.sock` on POSIX/Unkernel).
    pub fn connect(path: Option<&str>) -> Result<Self> {
        let c_path = match path {
            Some(p) => Some(CString::new(p).map_err(|_| DeskError::InvalidString)?),
            None => None,
        };
        let ptr = unsafe {
            ffi::ewok_desk_connect(c_path.as_ref().map_or(ptr::null(), |s| s.as_ptr()))
        };
        let raw = NonNull::new(ptr).ok_or(DeskError::ConnectFailed)?;
        Ok(Self { raw })
    }

    /// Queries geometry for display `index` (primary display is `0`).
    pub fn display(&self, index: u32) -> Result<DisplayInfo> {
        let mut raw = ffi::RawDisplay::default();
        let rc = unsafe { ffi::ewok_desk_get_display(self.raw.as_ptr(), index, &mut raw) };
        if rc != 0 {
            return Err(DeskError::Protocol(rc));
        }
        Ok(DisplayInfo {
            width: raw.width,
            height: raw.height,
            rotation: raw.rotation,
            scale_milli: raw.scale,
            refresh_hz: raw.refresh_hz,
            shape_type: raw.shape_type,
            safe_area: Rect::new(raw.safe_x, raw.safe_y, raw.safe_w, raw.safe_h),
        })
    }

    /// Queries the current system theme and color scheme.
    pub fn theme(&self) -> Result<ThemeInfo> {
        let mut raw = ffi::RawTheme::default();
        let rc = unsafe { ffi::ewok_desk_get_theme(self.raw.as_ptr(), &mut raw) };
        if rc != 0 {
            return Err(DeskError::Protocol(rc));
        }
        let n = (raw.name_len as usize).min(raw.name.len());
        Ok(ThemeInfo {
            generation: raw.generation,
            color_scheme: ColorScheme::from_raw(raw.color_scheme),
            accent_argb: raw.accent_argb,
            name: String::from_utf8_lossy(&raw.name[..n]).into_owned(),
        })
    }

    /// Allocates a new shared-memory surface (`ARGB8888`).
    pub fn create_surface(&self, width: u32, height: u32, flags: u32) -> Result<Surface> {
        let ptr = unsafe {
            ffi::ewok_desk_surface_create(
                self.raw.as_ptr(),
                width.max(1),
                height.max(1),
                flags,
            )
        };
        let raw = NonNull::new(ptr).ok_or(DeskError::SurfaceCreateFailed)?;
        Ok(Surface {
            conn: self.raw,
            raw,
            flags,
        })
    }

    /// Creates a new [`WindowBuilder`] with sensible defaults.
    pub fn window<'a>(&'a self, title: &'a str) -> WindowBuilder<'a> {
        WindowBuilder {
            conn: self,
            title,
            app_id: "org.ewokos.rust.app",
            width: 640,
            height: 420,
            x: 80,
            y: 60,
            win_type: win_type::NORMAL,
            flags: win_flag::DEFAULT_APP,
            surface_flags: surface_flag::OPAQUE | surface_flag::DOUBLE_BUFFER,
        }
    }

    /// Non-blocking poll for one queued event.
    pub fn peek_event(&self) -> Option<Event> {
        let mut raw = ffi::RawEvent::default();
        let rc = unsafe { ffi::ewok_desk_peek_event(self.raw.as_ptr(), &mut raw) };
        if rc == 1 {
            Some(decode_event(&raw))
        } else {
            None
        }
    }

    /// Waits up to `timeout_ms` (`0` = non-blocking, `< 0` = infinite) for an event.
    pub fn wait_event(&self, timeout_ms: i32) -> Result<Option<Event>> {
        let mut raw = ffi::RawEvent::default();
        let rc = unsafe { ffi::ewok_desk_wait_event(self.raw.as_ptr(), &mut raw, timeout_ms) };
        if rc < 0 {
            Err(DeskError::Protocol(rc))
        } else if rc == 0 {
            Ok(None)
        } else {
            Ok(Some(decode_event(&raw)))
        }
    }

    /// Sets the desktop clipboard payload for `mime` (e.g. `"text/plain"`).
    pub fn set_clipboard(&self, mime: &str, data: &[u8]) -> Result<()> {
        let c_mime = CString::new(mime).map_err(|_| DeskError::InvalidString)?;
        let rc = unsafe {
            ffi::ewok_desk_clipboard_set(
                self.raw.as_ptr(),
                c_mime.as_ptr(),
                data.as_ptr(),
                data.len() as u32,
            )
        };
        if rc != 0 {
            Err(DeskError::Protocol(rc))
        } else {
            Ok(())
        }
    }

    /// Reads the desktop clipboard payload for `mime` up to `max_bytes`.
    pub fn get_clipboard(&self, mime: &str, max_bytes: usize) -> Result<Vec<u8>> {
        let c_mime = CString::new(mime).map_err(|_| DeskError::InvalidString)?;
        let mut buf = vec![0u8; max_bytes.max(1)];
        let mut out_len: u32 = 0;
        let rc = unsafe {
            ffi::ewok_desk_clipboard_get(
                self.raw.as_ptr(),
                c_mime.as_ptr(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut out_len,
            )
        };
        if rc != 0 {
            return Err(DeskError::Protocol(rc));
        }
        buf.truncate((out_len as usize).min(buf.len()));
        Ok(buf)
    }

    /// Sends a desktop notification toast, returning its notification id.
    pub fn notify(&self, title: &str, body: &str) -> Result<u32> {
        let c_title = CString::new(title).map_err(|_| DeskError::InvalidString)?;
        let c_body = CString::new(body).map_err(|_| DeskError::InvalidString)?;
        let mut id: u32 = 0;
        let rc = unsafe {
            ffi::ewok_desk_notify(
                self.raw.as_ptr(),
                0,
                c_title.as_ptr(),
                c_body.as_ptr(),
                &mut id,
            )
        };
        if rc != 0 {
            Err(DeskError::Protocol(rc))
        } else {
            Ok(id)
        }
    }
}

impl Drop for DeskConn {
    fn drop(&mut self) {
        unsafe { ffi::ewok_desk_disconnect(self.raw.as_ptr()) };
    }
}

/// Shared-memory `ARGB8888` pixel surface owned by a [`DeskConn`].
pub struct Surface {
    conn: NonNull<ffi::DeskConnRaw>,
    raw: NonNull<ffi::DeskSurfaceRaw>,
    flags: u32,
}

impl Surface {
    /// Server-assigned surface identifier.
    pub fn id(&self) -> i32 {
        unsafe { ffi::ewok_desk_surface_id(self.raw.as_ptr()) }
    }

    /// Surface width in pixels.
    pub fn width(&self) -> u32 {
        unsafe { ffi::ewok_desk_surface_width(self.raw.as_ptr()) }
    }

    /// Surface height in pixels.
    pub fn height(&self) -> u32 {
        unsafe { ffi::ewok_desk_surface_height(self.raw.as_ptr()) }
    }

    /// Row stride in bytes.
    pub fn stride_bytes(&self) -> u32 {
        unsafe { ffi::ewok_desk_surface_stride(self.raw.as_ptr()) }
    }

    /// Row stride in `u32` (`ARGB8888`) pixels.
    pub fn stride_px(&self) -> u32 {
        self.stride_bytes() / 4
    }

    /// Flags passed at creation time.
    pub const fn flags(&self) -> u32 {
        self.flags
    }

    /// Mutable access to the current draw buffer (`ARGB8888` pixels).
    ///
    /// When `surface_flag::DOUBLE_BUFFER` is enabled, `commit_*` automatically
    /// flips to the next swapchain buffer for the following frame.
    pub fn pixels_mut(&mut self) -> &mut [u32] {
        let ptr = unsafe { ffi::ewok_desk_surface_pixels(self.raw.as_ptr()) };
        let len = (self.stride_px() as usize) * (self.height() as usize);
        if ptr.is_null() || len == 0 {
            return &mut [];
        }
        unsafe { slice::from_raw_parts_mut(ptr, len) }
    }

    /// Returns a 2D [`Canvas`] over the current draw buffer.
    pub fn canvas(&mut self) -> Canvas<'_> {
        let w = self.width();
        let h = self.height();
        let stride = self.stride_px();
        Canvas::new(self.pixels_mut(), w, h, stride)
    }

    /// Commits the entire surface to `deskd` for compositing.
    pub fn commit_all(&mut self) -> Result<()> {
        let rc = unsafe {
            ffi::ewok_desk_surface_commit(self.conn.as_ptr(), self.raw.as_ptr(), ptr::null(), 0)
        };
        if rc != 0 {
            Err(DeskError::Protocol(rc))
        } else {
            Ok(())
        }
    }

    /// Commits explicit dirty damage rectangles to `deskd`.
    pub fn commit_damage(&mut self, rects: &[Rect]) -> Result<()> {
        if rects.is_empty() {
            return self.commit_all();
        }
        let raw_rects: Vec<ffi::RawRect> = rects
            .iter()
            .take(8)
            .map(|r| ffi::RawRect {
                x: r.x,
                y: r.y,
                w: r.w,
                h: r.h,
            })
            .collect();
        let rc = unsafe {
            ffi::ewok_desk_surface_commit(
                self.conn.as_ptr(),
                self.raw.as_ptr(),
                raw_rects.as_ptr(),
                raw_rects.len() as u32,
            )
        };
        if rc != 0 {
            Err(DeskError::Protocol(rc))
        } else {
            Ok(())
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe { ffi::ewok_desk_surface_destroy(self.conn.as_ptr(), self.raw.as_ptr()) };
    }
}

/// Builder for creating a native Desk window + initial surface.
pub struct WindowBuilder<'a> {
    conn: &'a DeskConn,
    title: &'a str,
    app_id: &'a str,
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    win_type: u32,
    flags: u32,
    surface_flags: u32,
}

impl<'a> WindowBuilder<'a> {
    /// Sets the application id (`app_id`) reported to `deskd` and the Dock.
    pub const fn app_id(mut self, app_id: &'a str) -> Self {
        self.app_id = app_id;
        self
    }

    /// Sets the initial content size in pixels.
    pub const fn size(mut self, width: u32, height: u32) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    /// Sets the initial position hint in display coordinates.
    pub const fn position(mut self, x: i32, y: i32) -> Self {
        self.x = x;
        self.y = y;
        self
    }

    /// Sets the window type (`win_type::*`).
    pub const fn win_type(mut self, win_type: u32) -> Self {
        self.win_type = win_type;
        self
    }

    /// Replaces the window flags bitmask (`win_flag::*`).
    pub const fn flags(mut self, flags: u32) -> Self {
        self.flags = flags;
        self
    }

    /// Forces a per-window native titlebar/border color scheme override.
    pub const fn color_scheme(mut self, scheme: ColorScheme) -> Self {
        self.flags &= !(win_flag::SCHEME_DARK | win_flag::SCHEME_LIGHT);
        self.flags |= match scheme {
            ColorScheme::Dark => win_flag::SCHEME_DARK,
            ColorScheme::Light => win_flag::SCHEME_LIGHT,
        };
        self
    }

    /// Enables transparent per-pixel alpha blending on the window surface.
    pub const fn transparent(mut self, enable: bool) -> Self {
        if enable {
            self.surface_flags =
                (self.surface_flags & !surface_flag::OPAQUE) | surface_flag::ALPHA;
        } else {
            self.surface_flags =
                (self.surface_flags & !surface_flag::ALPHA) | surface_flag::OPAQUE;
        }
        self
    }

    /// Creates the surface and window on `deskd` (initially hidden; call [`Window::show`]).
    pub fn build(self) -> Result<Window> {
        let mut surface = self
            .conn
            .create_surface(self.width, self.height, self.surface_flags)?;
        let c_title = CString::new(self.title).map_err(|_| DeskError::InvalidString)?;
        let c_app_id = CString::new(self.app_id).map_err(|_| DeskError::InvalidString)?;
        let mut raw_conf = ffi::RawWinConf::default();
        let rc = unsafe {
            ffi::ewok_desk_win_create(
                self.conn.raw.as_ptr(),
                surface.raw.as_ptr(),
                self.win_type,
                self.flags,
                self.x,
                self.y,
                c_title.as_ptr(),
                c_app_id.as_ptr(),
                &mut raw_conf,
            )
        };
        if rc != 0 {
            return Err(DeskError::Protocol(rc));
        }

        let conf = WindowConfigure {
            win_id: raw_conf.win_id,
            x: raw_conf.x,
            y: raw_conf.y,
            width: raw_conf.width,
            height: raw_conf.height,
            state: raw_conf.state,
            flags: raw_conf.flags,
            epoch: raw_conf.epoch,
        };

        // If the WM granted a different initial size (e.g. mobile/small display),
        // immediately reallocate the surface to match.
        if conf.width > 0
            && conf.height > 0
            && (conf.width != surface.width() || conf.height != surface.height())
        {
            let resized = self
                .conn
                .create_surface(conf.width, conf.height, self.surface_flags)?;
            let set_rc = unsafe {
                ffi::ewok_desk_win_set_surface(
                    self.conn.raw.as_ptr(),
                    conf.win_id,
                    resized.raw.as_ptr(),
                )
            };
            if set_rc == 0 {
                surface = resized;
            }
        }

        let width = surface.width();
        let height = surface.height();
        Ok(Window {
            conn: self.conn.raw,
            id: conf.win_id,
            surface: Some(surface),
            surface_flags: self.surface_flags,
            width,
            height,
            configure: conf,
        })
    }
}

/// Native Desk window bound to a reclaimable shared-memory [`Surface`].
///
/// Calling [`Window::reclaim_surface`] while the window is in
/// [`lifecycle::BACKGROUND`] or [`lifecycle::SUSPENDED`] detaches and frees
/// 100% of the window's shared-memory framebuffer (typically 6–12 MiB on 2x
/// HiDPI displays) while preserving the `deskd` window id, geometry, z-order,
/// and taskbar entry. Call [`Window::restore_surface`] when returning to the
/// foreground to reallocate SHM cleanly at the latest configured size.
pub struct Window {
    conn: NonNull<ffi::DeskConnRaw>,
    id: i32,
    surface: Option<Surface>,
    surface_flags: u32,
    width: u32,
    height: u32,
    configure: WindowConfigure,
}

impl Window {
    /// Server-assigned window id.
    pub const fn id(&self) -> i32 {
        self.id
    }

    /// Most recent configure snapshot for this window.
    pub const fn configure(&self) -> WindowConfigure {
        self.configure
    }

    /// Converts display (global screen) coordinates delivered by `Pointer*` /
    /// `Touch*` events into window-local content coordinates `(lx, ly)`.
    #[inline]
    pub const fn to_local(&self, display_x: i32, display_y: i32) -> (i32, i32) {
        (display_x - self.configure.x, display_y - self.configure.y)
    }

    /// Current logical surface width in pixels (preserved even while SHM is reclaimed).
    pub fn width(&self) -> u32 {
        self.surface.as_ref().map_or(self.width, Surface::width)
    }

    /// Current logical surface height in pixels (preserved even while SHM is reclaimed).
    pub fn height(&self) -> u32 {
        self.surface.as_ref().map_or(self.height, Surface::height)
    }

    /// Returns `true` when the backing SHM surface has been reclaimed in background.
    pub const fn is_surface_reclaimed(&self) -> bool {
        self.surface.is_none()
    }

    /// Approximate shared-memory bytes currently held by this window's surface.
    pub fn shm_bytes(&self) -> usize {
        let Some(ref s) = self.surface else {
            return 0;
        };
        let buffers = if (self.surface_flags & surface_flag::DOUBLE_BUFFER) != 0 {
            2
        } else {
            1
        };
        (s.stride_bytes() as usize)
            .saturating_mul(s.height() as usize)
            .saturating_mul(buffers)
    }

    /// Detaches and destroys the backing SHM surface to release framebuffer RAM
    /// while keeping the `deskd` window entry and geometry intact.
    ///
    /// Returns `Ok(true)` if SHM was freed, or `Ok(false)` if already reclaimed.
    pub fn reclaim_surface(&mut self) -> Result<bool> {
        if self.surface.is_none() {
            return Ok(false);
        }
        let rc = unsafe { ffi::ewok_desk_win_set_surface(self.conn.as_ptr(), self.id, ptr::null()) };
        if rc != 0 {
            return Err(DeskError::Protocol(rc));
        }
        if let Some(s) = self.surface.take() {
            self.width = s.width().max(1);
            self.height = s.height().max(1);
            drop(s);
        }
        Ok(true)
    }

    /// Reallocates and rebinds the backing SHM surface at the latest configured
    /// dimensions if it was previously reclaimed via [`Window::reclaim_surface`].
    ///
    /// Returns `Ok(true)` when a fresh SHM surface was created (caller should
    /// immediately paint & [`Window::present`] before/as the window maps), or
    /// `Ok(false)` if the surface was already resident.
    pub fn restore_surface(&mut self) -> Result<bool> {
        if self.surface.is_some() {
            return Ok(false);
        }
        let w = self.width.max(1);
        let h = self.height.max(1);
        let ptr = unsafe {
            ffi::ewok_desk_surface_create(self.conn.as_ptr(), w, h, self.surface_flags)
        };
        let raw = NonNull::new(ptr).ok_or(DeskError::SurfaceCreateFailed)?;
        let new_surface = Surface {
            conn: self.conn,
            raw,
            flags: self.surface_flags,
        };
        let rc = unsafe {
            ffi::ewok_desk_win_set_surface(self.conn.as_ptr(), self.id, new_surface.raw.as_ptr())
        };
        if rc != 0 {
            return Err(DeskError::Protocol(rc));
        }
        self.surface = Some(new_surface);
        Ok(true)
    }

    /// Borrows the attached surface immutably, or `None` if reclaimed.
    pub const fn surface_opt(&self) -> Option<&Surface> {
        self.surface.as_ref()
    }

    /// Borrows the attached surface immutably.
    ///
    /// # Panics
    /// Panics if the surface was reclaimed via [`Window::reclaim_surface`] and
    /// not yet restored with [`Window::restore_surface`].
    pub fn surface(&self) -> &Surface {
        self.surface
            .as_ref()
            .expect("window surface reclaimed; call restore_surface() first")
    }

    /// Borrows the attached surface mutably (auto-restoring SHM if previously reclaimed).
    pub fn surface_mut(&mut self) -> &mut Surface {
        if self.surface.is_none() {
            let _ = self.restore_surface();
        }
        self.surface
            .as_mut()
            .expect("window surface allocation failed")
    }

    /// Returns a 2D [`Canvas`] over the attached surface's current draw buffer.
    pub fn canvas(&mut self) -> Canvas<'_> {
        self.surface_mut().canvas()
    }

    /// Commits the full surface to `deskd` (no-op if currently reclaimed).
    pub fn present(&mut self) -> Result<()> {
        match self.surface.as_mut() {
            Some(s) => s.commit_all(),
            None => Ok(()),
        }
    }

    /// Commits damaged rectangles to `deskd` (no-op if currently reclaimed).
    pub fn present_damage(&mut self, rects: &[Rect]) -> Result<()> {
        match self.surface.as_mut() {
            Some(s) => s.commit_damage(rects),
            None => Ok(()),
        }
    }

    /// Shows (maps) the window on screen.
    pub fn show(&self) -> Result<()> {
        let rc = unsafe { ffi::ewok_desk_win_show(self.conn.as_ptr(), self.id, 1) };
        if rc != 0 {
            Err(DeskError::Protocol(rc))
        } else {
            Ok(())
        }
    }

    /// Hides (unmaps) the window.
    pub fn hide(&self) -> Result<()> {
        let rc = unsafe { ffi::ewok_desk_win_show(self.conn.as_ptr(), self.id, 0) };
        if rc != 0 {
            Err(DeskError::Protocol(rc))
        } else {
            Ok(())
        }
    }

    /// Updates the window title displayed in the native titlebar and taskbar.
    pub fn set_title(&self, title: &str) -> Result<()> {
        let c_title = CString::new(title).map_err(|_| DeskError::InvalidString)?;
        let rc = unsafe {
            ffi::ewok_desk_win_set_title(self.conn.as_ptr(), self.id, c_title.as_ptr())
        };
        if rc != 0 {
            Err(DeskError::Protocol(rc))
        } else {
            Ok(())
        }
    }

    /// Updates the window flags bitmask (e.g. toggling `SCHEME_DARK` / `SCHEME_LIGHT`).
    pub fn set_flags(&mut self, flags: u32) -> Result<()> {
        let rc = unsafe { ffi::ewok_desk_win_set_flags(self.conn.as_ptr(), self.id, flags) };
        if rc != 0 {
            return Err(DeskError::Protocol(rc));
        }
        self.configure.flags = flags;
        Ok(())
    }

    /// Sets minimum/maximum resize constraints (`0` = unconstrained).
    pub fn set_size_hints(&self, min_w: i32, min_h: i32, max_w: i32, max_h: i32) -> Result<()> {
        let rc = unsafe {
            ffi::ewok_desk_win_set_size_hints(
                self.conn.as_ptr(),
                self.id,
                min_w,
                min_h,
                max_w,
                max_h,
                0,
                0,
            )
        };
        if rc != 0 {
            Err(DeskError::Protocol(rc))
        } else {
            Ok(())
        }
    }

    /// Raises the window to the top of its layer.
    pub fn raise(&self) -> Result<()> {
        let rc = unsafe { ffi::ewok_desk_win_raise(self.conn.as_ptr(), self.id) };
        if rc != 0 {
            Err(DeskError::Protocol(rc))
        } else {
            Ok(())
        }
    }

    /// Requests keyboard focus for this window.
    pub fn request_focus(&self) -> Result<()> {
        let rc = unsafe { ffi::ewok_desk_win_request_focus(self.conn.as_ptr(), self.id) };
        if rc != 0 {
            Err(DeskError::Protocol(rc))
        } else {
            Ok(())
        }
    }

    /// Acknowledges an atomic configure `epoch` before committing the next frame.
    pub fn ack_configure(&self, epoch: u32) -> Result<()> {
        let rc = unsafe { ffi::ewok_desk_win_ack_configure(self.conn.as_ptr(), self.id, epoch) };
        if rc != 0 {
            Err(DeskError::Protocol(rc))
        } else {
            Ok(())
        }
    }

    /// Handles a [`WindowConfigure`] event: reallocates the SHM surface if the
    /// dimensions changed, binds it to the window, and acknowledges `conf.epoch`.
    ///
    /// Returns `true` when the backing surface size changed and the caller
    /// should repaint and [`Window::present`].
    pub fn apply_configure(&mut self, conf: WindowConfigure) -> Result<bool> {
        self.configure = conf;
        let mut resized = false;
        if conf.width > 0
            && conf.height > 0
            && (conf.width != self.width() || conf.height != self.height())
        {
            self.width = conf.width;
            self.height = conf.height;
            resized = true;
            // If the window's SHM surface is currently reclaimed in background,
            // keep it SHM-free until `restore_surface()` allocates at the new size.
            if self.surface.is_some() {
                let ptr = unsafe {
                    ffi::ewok_desk_surface_create(
                        self.conn.as_ptr(),
                        conf.width,
                        conf.height,
                        self.surface_flags,
                    )
                };
                let raw = NonNull::new(ptr).ok_or(DeskError::SurfaceCreateFailed)?;
                let new_surface = Surface {
                    conn: self.conn,
                    raw,
                    flags: self.surface_flags,
                };
                let rc = unsafe {
                    ffi::ewok_desk_win_set_surface(
                        self.conn.as_ptr(),
                        self.id,
                        new_surface.raw.as_ptr(),
                    )
                };
                if rc != 0 {
                    return Err(DeskError::Protocol(rc));
                }
                // Old surface drops cleanly after `set_surface` detaches it.
                self.surface = Some(new_surface);
            }
        }
        let _ = self.ack_configure(conf.epoch);
        Ok(resized)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            let _ = ffi::ewok_desk_win_destroy(self.conn.as_ptr(), self.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};
    use std::time::Duration;

    struct HostDeskd {
        child: Child,
        sock: PathBuf,
    }

    impl Drop for HostDeskd {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
            let _ = std::fs::remove_file(&self.sock);
        }
    }

    #[test]
    fn native_rust_window_connects_draws_and_commits_to_deskd_host() {
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let deskd_bin = repo_root.join("build/host/deskd_host");
        if !deskd_bin.is_file() {
            // Host binary not built yet; unit tests in canvas.rs still cover pure Rust logic.
            return;
        }

        let sock = std::env::temp_dir().join(format!(
            "ewok_desk_rust_test_{}.sock",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&sock);

        let child = Command::new(&deskd_bin)
            .env("DESK_SOCKET", &sock)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn deskd_host");
        let _guard = HostDeskd {
            child,
            sock: sock.clone(),
        };

        // Wait up to 2s for socket to appear.
        let mut conn = None;
        for _ in 0..40 {
            if let Ok(c) = DeskConn::connect(Some(sock.to_str().unwrap())) {
                conn = Some(c);
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let conn = conn.expect("connect to deskd_host");

        let disp = conn.display(0).expect("query display 0");
        assert!(disp.width >= 320 && disp.height >= 240);

        let theme = conn.theme().expect("query theme");
        assert!(!theme.name.is_empty());

        let mut win = conn
            .window("Rust Native Test")
            .app_id("os.app.RustTest")
            .size(320, 200)
            .color_scheme(ColorScheme::Dark)
            .build()
            .expect("create window");
        assert_eq!(win.width(), 320);
        assert_eq!(win.height(), 200);

        {
            let mut canvas = win.canvas();
            canvas.fill_vertical_gradient(rgb(18, 28, 48), rgb(10, 14, 24));
            canvas.fill_rounded_rect(20, 20, 280, 60, 12, rgb(56, 189, 248));
            canvas.draw_text(36, 44, "ZERO NSH RUST", 2, rgb(255, 255, 255));
        }
        win.show().expect("show window");
        win.present().expect("commit surface");

        // Verify background SHM reclaim and foreground restore preserve window size.
        assert!(!win.is_surface_reclaimed());
        assert!(win.shm_bytes() >= 320 * 200 * 4);
        assert!(win.reclaim_surface().expect("reclaim SHM"));
        assert!(win.is_surface_reclaimed());
        assert_eq!(win.shm_bytes(), 0);
        assert_eq!(win.width(), 320);
        assert_eq!(win.height(), 200);
        assert!(win.restore_surface().expect("restore SHM"));
        assert!(!win.is_surface_reclaimed());
        assert_eq!(win.width(), 320);
        assert_eq!(win.height(), 200);
        win.present().expect("commit restored surface");

        // Clipboard roundtrip over Desk Protocol.
        conn.set_clipboard("text/plain", b"hello-rust-desk")
            .expect("clipboard set");
        let clip = conn
            .get_clipboard("text/plain", 64)
            .expect("clipboard get");
        assert_eq!(clip, b"hello-rust-desk");
    }
}
