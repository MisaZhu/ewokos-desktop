//! Ergonomic `#![no_std]` + `alloc` SDK for thin `.so` Rust UI plugins hosted
//! by `/bin/rust-zygote` (COW shared `nsh-core` + `nsh-base` + `libdui`).
//!
//! Because all UI layout, component rendering, font shaping, Tokio timers, and
//! `deskd` protocol logic live once inside `/bin/rust-zygote`, a complete
//! interactive Rust GUI application built against `ewok-ui-plugin` compiles to
//! a **~20–50 KiB** `ET_DYN` `.so` with **zero `PT_TLS`** and **zero duplicated
//! engine RAM** across 10–100+ apps.

#![no_std]
#![allow(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use core::ffi::c_void;
use core::ptr;
use core::sync::atomic::{AtomicPtr, Ordering};

pub use alloc::format;
pub use alloc::string::{String, ToString};
pub use alloc::vec;
pub use alloc::vec::Vec;
pub use ewok_ui_abi::{
    EWOK_UI_ABI_VERSION, EwokUiAppDesc, EwokUiHostV1, EwokUiTextStyle, EwokUiTree, EwokUiViewStyle,
    align, button_variant, color_scheme, flex_dir, justify, log_level, text_size, theme_role,
};

static HOST_PTR: AtomicPtr<EwokUiHostV1> = AtomicPtr::new(ptr::null_mut());

#[inline]
fn host_ref() -> Option<&'static EwokUiHostV1> {
    let p = HOST_PTR.load(Ordering::Acquire);
    if p.is_null() {
        None
    } else {
        // SAFETY: `HOST_PTR` is initialized once from the host's `'static`
        // `EwokUiHostV1` table before any plugin code executes.
        Some(unsafe { &*p })
    }
}

#[cfg(feature = "plugin-runtime")]
mod runtime {
    use core::alloc::{GlobalAlloc, Layout};
    use core::panic::PanicInfo;
    use core::ptr;

    use super::host_ref;

    struct HostAllocator;

    // SAFETY: delegates directly to the host process's validated global allocator.
    unsafe impl GlobalAlloc for HostAllocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            match host_ref() {
                Some(h) => unsafe { (h.alloc)(layout.size(), layout.align()) },
                None => ptr::null_mut(),
            }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            if let Some(h) = host_ref() {
                unsafe { (h.dealloc)(ptr, layout.size(), layout.align()) };
            }
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            match host_ref() {
                Some(h) => unsafe { (h.realloc)(ptr, layout.size(), layout.align(), new_size) },
                None => ptr::null_mut(),
            }
        }
    }

    #[global_allocator]
    static GLOBAL_ALLOC: HostAllocator = HostAllocator;

    #[panic_handler]
    fn panic_handler(_info: &PanicInfo<'_>) -> ! {
        let msg = b"ewok-ui-plugin: panic";
        if let Some(h) = host_ref() {
            unsafe { (h.panic_abort)(msg.as_ptr(), msg.len()) }
        }
        loop {
            core::hint::spin_loop();
        }
    }
}

/// Logs an informational message through the host logger.
pub fn log_info(msg: &str) {
    if let Some(h) = host_ref() {
        unsafe { (h.log)(log_level::INFO, msg.as_ptr(), msg.len()) };
    }
}

/// Window configuration returned by [`PluginApp::config`].
#[derive(Clone, Debug)]
pub struct AppConfig {
    /// Window title displayed in the native titlebar and taskbar.
    pub title: &'static str,
    /// Desktop application identifier (e.g. `"os.app.RustUiPluginDemo"`).
    pub app_id: &'static str,
    /// Initial width in logical points.
    pub width: u32,
    /// Initial height in logical points.
    pub height: u32,
    /// Optional initial `(x, y)` position in logical points.
    pub position: Option<(i32, i32)>,
    /// Color scheme preference (`color_scheme::*`).
    pub color_scheme: u8,
}

impl AppConfig {
    /// Creates a new configuration with sensible desktop defaults (`600 × 410`).
    pub const fn new(title: &'static str, app_id: &'static str) -> Self {
        Self {
            title,
            app_id,
            width: 600,
            height: 410,
            position: None,
            color_scheme: color_scheme::SYSTEM,
        }
    }

    /// Sets the initial window dimensions in logical points.
    pub const fn with_size(mut self, width: u32, height: u32) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    /// Sets the initial window position `(x, y)` in logical points.
    pub const fn with_position(mut self, x: i32, y: i32) -> Self {
        self.position = Some((x, y));
        self
    }

    /// Forces dark or light chrome (`color_scheme::DARK` / `LIGHT` / `SYSTEM`).
    pub const fn with_color_scheme(mut self, scheme: u8) -> Self {
        self.color_scheme = scheme;
        self
    }
}

/// Declarative UI builder handle passed into [`PluginApp::render`].
pub struct Ui {
    host: &'static EwokUiHostV1,
    tree: *mut EwokUiTree,
}

impl Ui {
    /// Emits a styled container (`column` / `row` / card) and invokes `children`
    /// inside its scope.
    pub fn view(&mut self, style: EwokUiViewStyle, children: impl FnOnce(&mut Self)) {
        unsafe { (self.host.push_view)(self.tree, &style) };
        children(self);
        unsafe { (self.host.pop_view)(self.tree) };
    }

    /// Emits a vertical flex column with gap `gap_px`.
    pub fn column(&mut self, gap_px: f32, children: impl FnOnce(&mut Self)) {
        let mut s = EwokUiViewStyle::column();
        s.gap = gap_px;
        self.view(s, children);
    }

    /// Emits a centered horizontal row with gap `gap_px`.
    pub fn row(&mut self, gap_px: f32, children: impl FnOnce(&mut Self)) {
        let mut s = EwokUiViewStyle::row();
        s.gap = gap_px;
        s.align = align::CENTER;
        self.view(s, children);
    }

    /// Emits a `justify_between` horizontal row (`items_center`).
    pub fn row_between(&mut self, children: impl FnOnce(&mut Self)) {
        let mut s = EwokUiViewStyle::row();
        s.align = align::CENTER;
        s.justify = justify::BETWEEN;
        self.view(s, children);
    }

    /// Emits a themed card container (`theme().card`, rounded `12pt`, `1pt` border).
    pub fn card(&mut self, pad_px: f32, gap_px: f32, children: impl FnOnce(&mut Self)) {
        let mut s = EwokUiViewStyle::column();
        s.bg_role = theme_role::CARD;
        s.border_role = theme_role::BORDER;
        s.border_width = 1;
        s.pad_x = pad_px;
        s.pad_y = pad_px;
        s.gap = gap_px;
        s.radius = 12.0;
        self.view(s, children);
    }

    /// Emits a root page container filling the window with `theme().background`.
    pub fn page(&mut self, pad_px: f32, gap_px: f32, children: impl FnOnce(&mut Self)) {
        let mut s = EwokUiViewStyle::column();
        s.flex_grow = 1;
        s.bg_role = theme_role::BACKGROUND;
        s.pad_x = pad_px;
        s.pad_y = pad_px;
        s.gap = gap_px;
        self.view(s, children);
    }

    /// Emits a styled text element.
    pub fn text(&mut self, content: &str, style: EwokUiTextStyle) {
        unsafe { (self.host.add_text)(self.tree, content.as_ptr(), content.len(), &style) };
    }

    /// Emits a large semibold heading (`text_lg`, `foreground`).
    pub fn heading(&mut self, content: &str) {
        self.text(
            content,
            EwokUiTextStyle {
                size_preset: text_size::LG,
                bold: 1,
                color_role: theme_role::FOREGROUND,
                _pad: 0,
                color_rgb: 0,
            },
        );
    }

    /// Emits a small semibold section title (`text_sm`, `foreground`).
    pub fn section_title(&mut self, content: &str) {
        self.text(
            content,
            EwokUiTextStyle {
                size_preset: text_size::SM,
                bold: 1,
                color_role: theme_role::FOREGROUND,
                _pad: 0,
                color_rgb: 0,
            },
        );
    }

    /// Emits an extra-small muted subtitle (`text_xs`, `muted_foreground`).
    pub fn caption(&mut self, content: &str) {
        self.text(
            content,
            EwokUiTextStyle {
                size_preset: text_size::XS,
                bold: 0,
                color_role: theme_role::MUTED_FOREGROUND,
                _pad: 0,
                color_rgb: 0,
            },
        );
    }

    /// Emits an accent-colored small readout (`text_sm`, `primary`).
    pub fn accent_text(&mut self, content: &str) {
        self.text(
            content,
            EwokUiTextStyle {
                size_preset: text_size::SM,
                bold: 0,
                color_role: theme_role::PRIMARY,
                _pad: 0,
                color_rgb: 0,
            },
        );
    }

    /// Emits a pill badge (`theme().primary` background by default).
    pub fn badge(&mut self, content: &str) {
        unsafe {
            (self.host.add_badge)(
                self.tree,
                content.as_ptr(),
                content.len(),
                theme_role::PRIMARY,
                theme_role::PRIMARY_FOREGROUND,
                0,
                0,
            );
        }
    }

    /// Emits a native `nsh_base::button` (`button_variant::*`).
    pub fn button(&mut self, label: &str, variant: u8, action_id: u32) {
        unsafe {
            (self.host.add_button)(self.tree, label.as_ptr(), label.len(), variant, action_id);
        }
    }

    /// Emits a native `nsh_base::progress` bar (`0.0..=100.0`).
    pub fn progress(&mut self, value_percent: f32, height_px: f32, fill_rgb: u32) {
        unsafe { (self.host.add_progress)(self.tree, value_percent, height_px, fill_rgb) };
    }

    /// Emits a native `nsh_base::switch` toggle.
    pub fn switch(&mut self, label: &str, checked: bool, on_rgb: u32, action_id: u32) {
        unsafe {
            (self.host.add_switch)(
                self.tree,
                label.as_ptr(),
                label.len(),
                u8::from(checked),
                on_rgb,
                action_id,
            );
        }
    }

    /// Emits a 1 pt theme divider.
    pub fn divider(&mut self) {
        unsafe { (self.host.add_divider)(self.tree) };
    }

    /// Emits a spacer (`0.0` = flexible `flex_1`).
    pub fn spacer(&mut self, size_px: f32) {
        unsafe { (self.host.add_spacer)(self.tree, size_px) };
    }
}

/// Trait implemented by every thin `.so` UI plugin application.
pub trait PluginApp: Sized {
    /// Returns window title, `app_id`, initial size, and theme preference.
    fn config(&self) -> AppConfig;

    /// Emits the current declarative UI tree into `ui`.
    fn render(&self, ui: &mut Ui);

    /// Handles a widget interaction (`action_id`, `value`).
    ///
    /// Return `true` to trigger an immediate declarative UI re-render.
    fn on_action(&mut self, action_id: u32, value: i64) -> bool;
}

struct AppBox<A: PluginApp> {
    host: &'static EwokUiHostV1,
    app: A,
}

unsafe extern "C" fn tramp_render<A: PluginApp>(ctx: *mut c_void, tree: *mut EwokUiTree) {
    let state = unsafe { &*(ctx as *const AppBox<A>) };
    let mut ui = Ui {
        host: state.host,
        tree,
    };
    state.app.render(&mut ui);
}

unsafe extern "C" fn tramp_action<A: PluginApp>(
    ctx: *mut c_void,
    action_id: u32,
    value: i64,
) -> u8 {
    let state = unsafe { &mut *(ctx as *mut AppBox<A>) };
    u8::from(state.app.on_action(action_id, value))
}

/// Initializes the plugin host bridge and runs `app` inside `/bin/rust-zygote`.
///
/// Called automatically by [`export_app!`].
pub unsafe fn run_plugin<A: PluginApp>(
    host_ptr: *const EwokUiHostV1,
    ctor: impl FnOnce() -> A,
) -> i32 {
    if host_ptr.is_null() {
        return 2;
    }
    let host = unsafe { &*host_ptr };
    if !host.is_compatible() {
        return 3;
    }
    HOST_PTR.store(host_ptr as *mut EwokUiHostV1, Ordering::Release);

    let app = ctor();
    let cfg = app.config();
    let (has_pos, pos_x, pos_y) = match cfg.position {
        Some((x, y)) => (1u8, x, y),
        None => (0u8, 0, 0),
    };
    let desc = EwokUiAppDesc {
        title_ptr: cfg.title.as_ptr(),
        title_len: cfg.title.len(),
        app_id_ptr: cfg.app_id.as_ptr(),
        app_id_len: cfg.app_id.len(),
        width: cfg.width,
        height: cfg.height,
        has_position: has_pos,
        color_scheme: cfg.color_scheme,
        _pad: [0; 2],
        pos_x,
        pos_y,
    };

    let mut boxed = Box::new(AppBox { host, app });
    let ctx = (&mut *boxed as *mut AppBox<A>).cast::<c_void>();
    unsafe { (host.run_app)(&desc, ctx, tramp_render::<A>, tramp_action::<A>) }
}

/// Exports the required `ewok_ui_plugin_main` C-ABI symbol for a [`PluginApp`].
#[macro_export]
macro_rules! export_app {
    ($ctor:expr) => {
        #[allow(missing_docs)]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn ewok_ui_plugin_main(
            host: *const $crate::EwokUiHostV1,
            _argc: i32,
            _argv: *const *const u8,
        ) -> i32 {
            unsafe { $crate::run_plugin(host, $ctor) }
        }
    };
}
