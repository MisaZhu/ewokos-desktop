//! Raw C FFI declarations matching `csrc/ewok_desk_shim.c`.

use std::ffi::c_char;

pub(crate) enum DeskConnRaw {}
pub(crate) enum DeskSurfaceRaw {}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RawRect {
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) w: i32,
    pub(crate) h: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RawDisplay {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rotation: u32,
    pub(crate) scale: u32,
    pub(crate) refresh_hz: u32,
    pub(crate) shape_type: u32,
    pub(crate) safe_x: i32,
    pub(crate) safe_y: i32,
    pub(crate) safe_w: i32,
    pub(crate) safe_h: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct RawTheme {
    pub(crate) generation: u32,
    pub(crate) color_scheme: u32,
    pub(crate) accent_argb: u32,
    pub(crate) name_len: u32,
    pub(crate) name: [u8; 64],
}

impl Default for RawTheme {
    fn default() -> Self {
        Self {
            generation: 0,
            color_scheme: 0,
            accent_argb: 0,
            name_len: 0,
            name: [0; 64],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RawWinConf {
    pub(crate) win_id: i32,
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) state: u32,
    pub(crate) flags: u32,
    pub(crate) epoch: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct RawEvent {
    pub(crate) evt_type: u16,
    pub(crate) hdr_flags: u16,
    pub(crate) win_id: i32,
    pub(crate) i0: i32,
    pub(crate) i1: i32,
    pub(crate) i2: i32,
    pub(crate) i3: i32,
    pub(crate) u0: u32,
    pub(crate) u1: u32,
    pub(crate) u2: u32,
    pub(crate) u3: u32,
    pub(crate) text_len: u32,
    pub(crate) text: [u8; 64],
}

impl Default for RawEvent {
    fn default() -> Self {
        Self {
            evt_type: 0,
            hdr_flags: 0,
            win_id: 0,
            i0: 0,
            i1: 0,
            i2: 0,
            i3: 0,
            u0: 0,
            u1: 0,
            u2: 0,
            u3: 0,
            text_len: 0,
            text: [0; 64],
        }
    }
}

unsafe extern "C" {
    pub(crate) fn ewok_desk_connect(dev_path: *const c_char) -> *mut DeskConnRaw;
    pub(crate) fn ewok_desk_disconnect(c: *mut DeskConnRaw);
    pub(crate) fn ewok_desk_get_display(
        c: *mut DeskConnRaw,
        index: u32,
        out: *mut RawDisplay,
    ) -> i32;
    pub(crate) fn ewok_desk_get_theme(c: *mut DeskConnRaw, out: *mut RawTheme) -> i32;

    pub(crate) fn ewok_desk_surface_create(
        c: *mut DeskConnRaw,
        w: u32,
        h: u32,
        flags: u32,
    ) -> *mut DeskSurfaceRaw;
    pub(crate) fn ewok_desk_surface_destroy(c: *mut DeskConnRaw, s: *mut DeskSurfaceRaw);
    pub(crate) fn ewok_desk_surface_id(s: *const DeskSurfaceRaw) -> i32;
    pub(crate) fn ewok_desk_surface_width(s: *const DeskSurfaceRaw) -> u32;
    pub(crate) fn ewok_desk_surface_height(s: *const DeskSurfaceRaw) -> u32;
    pub(crate) fn ewok_desk_surface_stride(s: *const DeskSurfaceRaw) -> u32;
    pub(crate) fn ewok_desk_surface_pixels(s: *mut DeskSurfaceRaw) -> *mut u32;
    pub(crate) fn ewok_desk_surface_commit(
        c: *mut DeskConnRaw,
        s: *mut DeskSurfaceRaw,
        damage: *const RawRect,
        damage_count: u32,
    ) -> i32;

    pub(crate) fn ewok_desk_win_create(
        c: *mut DeskConnRaw,
        s: *const DeskSurfaceRaw,
        win_type: u32,
        flags: u32,
        x: i32,
        y: i32,
        title: *const c_char,
        app_id: *const c_char,
        out_conf: *mut RawWinConf,
    ) -> i32;
    pub(crate) fn ewok_desk_win_destroy(c: *mut DeskConnRaw, win_id: i32) -> i32;
    pub(crate) fn ewok_desk_win_show(c: *mut DeskConnRaw, win_id: i32, show: u32) -> i32;
    pub(crate) fn ewok_desk_win_set_title(
        c: *mut DeskConnRaw,
        win_id: i32,
        title: *const c_char,
    ) -> i32;
    pub(crate) fn ewok_desk_win_set_flags(c: *mut DeskConnRaw, win_id: i32, flags: u32) -> i32;
    pub(crate) fn ewok_desk_win_set_surface(
        c: *mut DeskConnRaw,
        win_id: i32,
        s: *const DeskSurfaceRaw,
    ) -> i32;
    pub(crate) fn ewok_desk_win_ack_configure(
        c: *mut DeskConnRaw,
        win_id: i32,
        epoch: u32,
    ) -> i32;
    pub(crate) fn ewok_desk_win_set_size_hints(
        c: *mut DeskConnRaw,
        win_id: i32,
        min_w: i32,
        min_h: i32,
        max_w: i32,
        max_h: i32,
        step_w: i32,
        step_h: i32,
    ) -> i32;
    pub(crate) fn ewok_desk_win_raise(c: *mut DeskConnRaw, win_id: i32) -> i32;
    pub(crate) fn ewok_desk_win_request_focus(c: *mut DeskConnRaw, win_id: i32) -> i32;

    pub(crate) fn ewok_desk_clipboard_set(
        c: *mut DeskConnRaw,
        mime: *const c_char,
        data: *const u8,
        len: u32,
    ) -> i32;
    pub(crate) fn ewok_desk_clipboard_get(
        c: *mut DeskConnRaw,
        mime: *const c_char,
        out_data: *mut u8,
        cap: u32,
        out_len: *mut u32,
    ) -> i32;
    pub(crate) fn ewok_desk_notify(
        c: *mut DeskConnRaw,
        flags: u32,
        title: *const c_char,
        body: *const c_char,
        out_id: *mut u32,
    ) -> i32;

    pub(crate) fn ewok_desk_peek_event(c: *mut DeskConnRaw, out: *mut RawEvent) -> i32;
    pub(crate) fn ewok_desk_wait_event(
        c: *mut DeskConnRaw,
        out: *mut RawEvent,
        timeout_ms: i32,
    ) -> i32;
}
