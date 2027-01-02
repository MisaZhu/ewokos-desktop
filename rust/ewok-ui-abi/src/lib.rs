//! Stable C-ABI v1 contract between the shared COW UI host (`/bin/rust-zygote`)
//! and thin `#![no_std]` `.so` UI plugins (`ewok-ui-plugin`).
//!
//! Design goals:
//! 1. **Zero Rust ABI coupling**: every crossing type is `#[repr(C)]` POD or a
//!    `#[repr(C)]` function-pointer table with explicit `abi_version` and
//!    `struct_size`. Upgrading `rustc`, `nsh-core`, or `libdui` inside
//!    `/bin/rust-zygote` never breaks compiled `.so` apps.
//! 2. **Zero `PT_TLS` / zero `std` in plugins**: the host supplies `alloc`,
//!    `dealloc`, `realloc`, `log`, and `panic_abort`, allowing plugins to stay
//!    `#![no_std]` + `extern crate alloc` (required by EwokOS `libdl`, which
//!    enforces W^X and rejects `PT_TLS`) and shrink from ~4–6 MiB to ~20–50 KiB.
//! 3. **Cross-platform parity**: the exact same C-ABI works on EwokOS (`libdl`),
//!    Linux/Unkernel (`dlopen`), and macOS host tests (`dlopen`).

#![no_std]
#![allow(unsafe_code)]

use core::ffi::c_void;

/// Current stable ABI major version (`EwokUiHostV1`).
pub const EWOK_UI_ABI_VERSION: u32 = 1;

/// Required exported C symbol name inside every `ewok-ui` `.so` plugin.
pub const EWOK_UI_PLUGIN_ENTRY_SYMBOL: &str = "ewok_ui_plugin_main";

/// Opaque host-owned declarative UI tree builder handle passed to `on_render`.
#[repr(C)]
pub struct EwokUiTree {
    _private: [u8; 0],
}

/// Plugin entry function signature exported as `ewok_ui_plugin_main`.
pub type EwokUiPluginMainFn =
    unsafe extern "C" fn(host: *const EwokUiHostV1, argc: i32, argv: *const *const u8) -> i32;

/// Callback invoked by the host whenever the plugin should emit its UI tree.
pub type EwokUiRenderFn = unsafe extern "C" fn(ctx: *mut c_void, tree: *mut EwokUiTree);

/// Callback invoked when a user interacts with a widget carrying `action_id`.
///
/// Returning non-zero requests an immediate re-render of the UI tree.
pub type EwokUiActionFn =
    unsafe extern "C" fn(ctx: *mut c_void, action_id: u32, value: i64) -> u8;

/// Log severity levels accepted by [`EwokUiHostV1::log`].
pub mod log_level {
    /// Informational message.
    pub const INFO: u32 = 1;
    /// Warning message.
    pub const WARN: u32 = 2;
    /// Error message.
    pub const ERROR: u32 = 3;
}

/// Window color scheme preference in [`EwokUiAppDesc::color_scheme`].
pub mod color_scheme {
    /// Follow active desktop system theme.
    pub const SYSTEM: u8 = 0;
    /// Force light window chrome & palette.
    pub const LIGHT: u8 = 1;
    /// Force dark window chrome & palette.
    pub const DARK: u8 = 2;
}

/// Semantic theme color roles resolved dynamically by the host's active `nsh_base::theme()`.
pub mod theme_role {
    /// No fill / transparent (for backgrounds or borders).
    pub const NONE: u8 = 0;
    /// Explicit RGB color stored in `custom_rgb` (`0x00RRGGBB`).
    pub const CUSTOM_RGB: u8 = 1;
    /// `theme().background`.
    pub const BACKGROUND: u8 = 2;
    /// `theme().card`.
    pub const CARD: u8 = 3;
    /// `theme().border`.
    pub const BORDER: u8 = 4;
    /// `theme().foreground`.
    pub const FOREGROUND: u8 = 5;
    /// `theme().muted_foreground`.
    pub const MUTED_FOREGROUND: u8 = 6;
    /// `theme().primary`.
    pub const PRIMARY: u8 = 7;
    /// `theme().primary_foreground`.
    pub const PRIMARY_FOREGROUND: u8 = 8;
    /// `theme().secondary`.
    pub const SECONDARY: u8 = 9;
    /// `theme().secondary_foreground`.
    pub const SECONDARY_FOREGROUND: u8 = 10;
    /// `theme().destructive`.
    pub const DESTRUCTIVE: u8 = 11;
}

/// Flex direction constants for [`EwokUiViewStyle::direction`].
pub mod flex_dir {
    /// Vertical column (`flex_col`).
    pub const COLUMN: u8 = 0;
    /// Horizontal row (`flex_row`).
    pub const ROW: u8 = 1;
}

/// Main-axis justify constants for [`EwokUiViewStyle::justify`].
pub mod justify {
    /// Pack items at start.
    pub const START: u8 = 0;
    /// Center items along main axis.
    pub const CENTER: u8 = 1;
    /// Space items evenly (`justify_between`).
    pub const BETWEEN: u8 = 2;
    /// Pack items at end.
    pub const END: u8 = 3;
}

/// Cross-axis alignment constants for [`EwokUiViewStyle::align`].
pub mod align {
    /// Stretch items across cross axis (default flexbox behavior).
    pub const STRETCH: u8 = 0;
    /// Align items at cross-axis start.
    pub const START: u8 = 1;
    /// Center items along cross axis (`items_center`).
    pub const CENTER: u8 = 2;
    /// Align items at cross-axis end.
    pub const END: u8 = 3;
}

/// Text size presets for [`EwokUiTextStyle::size_preset`].
pub mod text_size {
    /// Extra-small caption (`text_xs`).
    pub const XS: u8 = 0;
    /// Small body (`text_sm`).
    pub const SM: u8 = 1;
    /// Regular base (`text_base`).
    pub const BASE: u8 = 2;
    /// Large heading (`text_lg`).
    pub const LG: u8 = 3;
    /// Extra-large title (`text_xl`).
    pub const XL: u8 = 4;
}

/// Button visual variants for [`EwokUiHostV1::add_button`].
pub mod button_variant {
    /// Primary accent CTA button.
    pub const PRIMARY: u8 = 0;
    /// Secondary neutral button.
    pub const SECONDARY: u8 = 1;
    /// Destructive danger action button.
    pub const DESTRUCTIVE: u8 = 2;
}

/// Application window metadata passed to [`EwokUiHostV1::run_app`].
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct EwokUiAppDesc {
    /// UTF-8 window title bytes.
    pub title_ptr: *const u8,
    /// Window title length in bytes.
    pub title_len: usize,
    /// UTF-8 desktop `app_id` bytes (e.g. `"os.app.RustUiPluginDemo"`).
    pub app_id_ptr: *const u8,
    /// `app_id` length in bytes.
    pub app_id_len: usize,
    /// Initial content width in logical points.
    pub width: u32,
    /// Initial content height in logical points.
    pub height: u32,
    /// Non-zero if `(pos_x, pos_y)` should be applied.
    pub has_position: u8,
    /// Color scheme preference (`color_scheme::*`).
    pub color_scheme: u8,
    /// Reserved padding (must be 0).
    pub _pad: [u8; 2],
    /// Initial window X in logical points (when `has_position != 0`).
    pub pos_x: i32,
    /// Initial window Y in logical points (when `has_position != 0`).
    pub pos_y: i32,
}

/// Container style passed to [`EwokUiHostV1::push_view`].
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct EwokUiViewStyle {
    /// `flex_dir::COLUMN` or `flex_dir::ROW`.
    pub direction: u8,
    /// `justify::*`.
    pub justify: u8,
    /// `align::*`.
    pub align: u8,
    /// Non-zero enables `flex_1()` (grow to fill parent).
    pub flex_grow: u8,
    /// Background color role (`theme_role::*`).
    pub bg_role: u8,
    /// Border color role (`theme_role::*`).
    pub border_role: u8,
    /// Border width in logical points (`0` = no border).
    pub border_width: u8,
    /// Reserved padding (must be 0).
    pub _pad: u8,
    /// Custom background RGB (`0x00RRGGBB`) when `bg_role == CUSTOM_RGB`.
    pub bg_rgb: u32,
    /// Custom border RGB (`0x00RRGGBB`) when `border_role == CUSTOM_RGB`.
    pub border_rgb: u32,
    /// Horizontal padding in logical points.
    pub pad_x: f32,
    /// Vertical padding in logical points.
    pub pad_y: f32,
    /// Gap between children in logical points.
    pub gap: f32,
    /// Corner radius in logical points.
    pub radius: f32,
}

impl EwokUiViewStyle {
    /// Returns an unstyled vertical column container.
    pub const fn column() -> Self {
        Self {
            direction: flex_dir::COLUMN,
            justify: justify::START,
            align: align::STRETCH,
            flex_grow: 0,
            bg_role: theme_role::NONE,
            border_role: theme_role::NONE,
            border_width: 0,
            _pad: 0,
            bg_rgb: 0,
            border_rgb: 0,
            pad_x: 0.0,
            pad_y: 0.0,
            gap: 0.0,
            radius: 0.0,
        }
    }

    /// Returns an unstyled horizontal row container.
    pub const fn row() -> Self {
        Self {
            direction: flex_dir::ROW,
            ..Self::column()
        }
    }
}

/// Text styling passed to [`EwokUiHostV1::add_text`].
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct EwokUiTextStyle {
    /// Size preset (`text_size::*`).
    pub size_preset: u8,
    /// Non-zero uses semibold weight.
    pub bold: u8,
    /// Text color role (`theme_role::*`).
    pub color_role: u8,
    /// Reserved padding (must be 0).
    pub _pad: u8,
    /// Custom RGB (`0x00RRGGBB`) when `color_role == CUSTOM_RGB`.
    pub color_rgb: u32,
}

impl EwokUiTextStyle {
    /// Returns regular foreground body text style.
    pub const fn body() -> Self {
        Self {
            size_preset: text_size::SM,
            bold: 0,
            color_role: theme_role::FOREGROUND,
            _pad: 0,
            color_rgb: 0,
        }
    }
}

/// Host vtable passed to `ewok_ui_plugin_main`.
///
/// Forward-compatibility rule: new entries may ONLY be appended to the end of
/// this struct while increasing `struct_size`, never reordered or removed within
/// `abi_version == 1`.
#[repr(C)]
pub struct EwokUiHostV1 {
    /// Must equal [`EWOK_UI_ABI_VERSION`].
    pub abi_version: u32,
    /// `core::mem::size_of::<EwokUiHostV1>() as u32`.
    pub struct_size: u32,

    // --- Memory & runtime primitives (enables #![no_std] plugins) -----------
    /// Allocates `size` bytes aligned to `align`.
    pub alloc: unsafe extern "C" fn(size: usize, align: usize) -> *mut u8,
    /// Frees a pointer returned by `alloc` or `realloc`.
    pub dealloc: unsafe extern "C" fn(ptr: *mut u8, size: usize, align: usize),
    /// Resizes a live allocation.
    pub realloc: unsafe extern "C" fn(
        ptr: *mut u8,
        old_size: usize,
        align: usize,
        new_size: usize,
    ) -> *mut u8,
    /// Emits a UTF-8 diagnostic log message.
    pub log: unsafe extern "C" fn(level: u32, msg: *const u8, len: usize),
    /// Logs a fatal plugin panic message and aborts the plugin process cleanly.
    pub panic_abort: unsafe extern "C" fn(msg: *const u8, len: usize) -> !,

    // --- App lifecycle & retained UI tree builders --------------------------
    /// Opens the desktop window, mounts the reactive NSH UI host, and runs the
    /// event loop until window close.
    pub run_app: unsafe extern "C" fn(
        desc: *const EwokUiAppDesc,
        ctx: *mut c_void,
        on_render: EwokUiRenderFn,
        on_action: EwokUiActionFn,
    ) -> i32,

    /// Opens a nested `view` container; must be paired with [`Self::pop_view`].
    pub push_view: unsafe extern "C" fn(tree: *mut EwokUiTree, style: *const EwokUiViewStyle),
    /// Closes the most recently opened `view` container.
    pub pop_view: unsafe extern "C" fn(tree: *mut EwokUiTree),
    /// Appends a styled UTF-8 text element.
    pub add_text: unsafe extern "C" fn(
        tree: *mut EwokUiTree,
        text: *const u8,
        len: usize,
        style: *const EwokUiTextStyle,
    ),
    /// Appends a pill badge element.
    pub add_badge: unsafe extern "C" fn(
        tree: *mut EwokUiTree,
        text: *const u8,
        len: usize,
        bg_role: u8,
        fg_role: u8,
        bg_rgb: u32,
        fg_rgb: u32,
    ),
    /// Appends a native `nsh_base::button` that dispatches `action_id` on press.
    pub add_button: unsafe extern "C" fn(
        tree: *mut EwokUiTree,
        label: *const u8,
        len: usize,
        variant: u8,
        action_id: u32,
    ),
    /// Appends a native `nsh_base::progress` bar (`value_percent` in `0.0..=100.0`).
    pub add_progress: unsafe extern "C" fn(
        tree: *mut EwokUiTree,
        value_percent: f32,
        height_px: f32,
        fill_rgb: u32,
    ),
    /// Appends a native `nsh_base::switch` toggle that dispatches `(action_id, 0|1)`.
    pub add_switch: unsafe extern "C" fn(
        tree: *mut EwokUiTree,
        label: *const u8,
        len: usize,
        checked: u8,
        on_rgb: u32,
        action_id: u32,
    ),
    /// Appends a 1 pt theme-colored horizontal divider.
    pub add_divider: unsafe extern "C" fn(tree: *mut EwokUiTree),
    /// Appends a flexible or fixed-size spacer (`size_px <= 0.0` means `flex_1`).
    pub add_spacer: unsafe extern "C" fn(tree: *mut EwokUiTree, size_px: f32),
}

impl EwokUiHostV1 {
    /// Checks that a host vtable pointer satisfies ABI v1 compatibility.
    #[inline]
    pub fn is_compatible(&self) -> bool {
        self.abi_version == EWOK_UI_ABI_VERSION
            && (self.struct_size as usize) >= core::mem::size_of::<Self>()
    }
}
