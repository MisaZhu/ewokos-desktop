//! Backend-agnostic C-ABI v1 host table ([`HOST_V1`]) and retained [`UiNode`]
//! intermediate representation.
//!
//! Deliberately carries **zero** imports from `nsh_core` / `nsh_base` /
//! `third_party/nsh`: all NSH rendering lives strictly inside `nsh_backend.rs`.

#![allow(unsafe_code)]

use std::alloc::{Layout, alloc, dealloc, realloc};
use std::ffi::c_void;
use std::ptr;
use std::slice;
use std::sync::{Mutex, OnceLock};

use ewok_rt::log;
use ewok_ui_abi::{
    EWOK_UI_ABI_VERSION, EwokUiActionFn, EwokUiAppDesc, EwokUiHostV1, EwokUiRenderFn,
    EwokUiTextStyle, EwokUiTree, EwokUiViewStyle, log_level,
};

use crate::nsh_backend::{self, BackendWindowConfig};

/// Backend-neutral retained UI node emitted by a plugin during `on_render`.
#[derive(Clone, Debug)]
pub(crate) enum UiNode {
    View {
        style: EwokUiViewStyle,
        children: Vec<UiNode>,
    },
    Text {
        content: String,
        style: EwokUiTextStyle,
    },
    Badge {
        content: String,
        bg_role: u8,
        fg_role: u8,
        bg_rgb: u32,
        fg_rgb: u32,
    },
    Button {
        label: String,
        variant: u8,
        action_id: u32,
    },
    Progress {
        value: f32,
        height_px: f32,
        fill_rgb: u32,
    },
    Switch {
        label: String,
        checked: bool,
        on_rgb: u32,
        action_id: u32,
    },
    Divider,
    Spacer {
        size_px: f32,
    },
}

/// Tree builder passed opaquely as `*mut EwokUiTree` to `on_render`.
pub(crate) struct TreeBuilder {
    roots: Vec<UiNode>,
    stack: Vec<(EwokUiViewStyle, Vec<UiNode>)>,
}

impl TreeBuilder {
    pub(crate) fn new() -> Self {
        Self {
            roots: Vec::new(),
            stack: Vec::with_capacity(8),
        }
    }

    fn push_node(&mut self, node: UiNode) {
        if let Some((_, children)) = self.stack.last_mut() {
            children.push(node);
        } else {
            self.roots.push(node);
        }
    }

    pub(crate) fn push_view(&mut self, style: EwokUiViewStyle) {
        self.stack.push((style, Vec::new()));
    }

    pub(crate) fn pop_view(&mut self) {
        if let Some((style, children)) = self.stack.pop() {
            self.push_node(UiNode::View { style, children });
        }
    }

    pub(crate) fn finish(mut self) -> Vec<UiNode> {
        while !self.stack.is_empty() {
            self.pop_view();
        }
        self.roots
    }
}

struct ActivePlugin {
    ctx: usize,
    on_render: EwokUiRenderFn,
    on_action: EwokUiActionFn,
}

fn active_plugin_slot() -> &'static Mutex<Option<ActivePlugin>> {
    static SLOT: OnceLock<Mutex<Option<ActivePlugin>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

pub(crate) fn capture_plugin_tree() -> Vec<UiNode> {
    let guard = active_plugin_slot().lock().unwrap();
    let Some(ref p) = *guard else {
        return Vec::new();
    };
    let mut builder = TreeBuilder::new();
    let tree_ptr = (&mut builder as *mut TreeBuilder).cast::<EwokUiTree>();
    unsafe { (p.on_render)(p.ctx as *mut c_void, tree_ptr) };
    builder.finish()
}

pub(crate) fn dispatch_plugin_action(action_id: u32, value: i64) -> bool {
    let guard = active_plugin_slot().lock().unwrap();
    let Some(ref p) = *guard else {
        return false;
    };
    unsafe { (p.on_action)(p.ctx as *mut c_void, action_id, value) != 0 }
}

/* ---- C-ABI vtable functions ---------------------------------------------- */

unsafe fn str_from_raw<'a>(ptr: *const u8, len: usize) -> &'a str {
    if ptr.is_null() || len == 0 {
        return "";
    }
    let bytes = unsafe { slice::from_raw_parts(ptr, len) };
    std::str::from_utf8(bytes).unwrap_or("")
}

unsafe extern "C" fn host_alloc(size: usize, align: usize) -> *mut u8 {
    let Ok(layout) = Layout::from_size_align(size.max(1), align.max(1)) else {
        return ptr::null_mut();
    };
    unsafe { alloc(layout) }
}

unsafe extern "C" fn host_dealloc(ptr: *mut u8, size: usize, align: usize) {
    if ptr.is_null() {
        return;
    }
    if let Ok(layout) = Layout::from_size_align(size.max(1), align.max(1)) {
        unsafe { dealloc(ptr, layout) };
    }
}

unsafe extern "C" fn host_realloc(
    ptr: *mut u8,
    old_size: usize,
    align: usize,
    new_size: usize,
) -> *mut u8 {
    let Ok(layout) = Layout::from_size_align(old_size.max(1), align.max(1)) else {
        return ptr::null_mut();
    };
    unsafe { realloc(ptr, layout, new_size.max(1)) }
}

unsafe extern "C" fn host_log(level: u32, msg: *const u8, len: usize) {
    let s = unsafe { str_from_raw(msg, len) };
    match level {
        log_level::ERROR => log::error(s),
        log_level::WARN => log::warn(s),
        _ => log::info(s),
    }
}

unsafe extern "C" fn host_panic_abort(msg: *const u8, len: usize) -> ! {
    let s = unsafe { str_from_raw(msg, len) };
    log::error(&format!("rust-zygote: plugin panic: {s}"));
    std::process::abort()
}

unsafe extern "C" fn host_run_app(
    desc: *const EwokUiAppDesc,
    ctx: *mut c_void,
    on_render: EwokUiRenderFn,
    on_action: EwokUiActionFn,
) -> i32 {
    if desc.is_null() {
        return 2;
    }
    let d = unsafe { &*desc };
    let title = unsafe { str_from_raw(d.title_ptr, d.title_len) };
    let app_id = unsafe { str_from_raw(d.app_id_ptr, d.app_id_len) };
    let position = (d.has_position != 0).then_some((d.pos_x, d.pos_y));

    *active_plugin_slot().lock().unwrap() = Some(ActivePlugin {
        ctx: ctx as usize,
        on_render,
        on_action,
    });

    let rc = nsh_backend::run_window(BackendWindowConfig {
        title,
        app_id,
        width: d.width,
        height: d.height,
        position,
        color_scheme: d.color_scheme,
    });
    *active_plugin_slot().lock().unwrap() = None;
    rc
}

unsafe extern "C" fn host_push_view(tree: *mut EwokUiTree, style: *const EwokUiViewStyle) {
    if tree.is_null() || style.is_null() {
        return;
    }
    let b = unsafe { &mut *(tree.cast::<TreeBuilder>()) };
    b.push_view(unsafe { *style });
}

unsafe extern "C" fn host_pop_view(tree: *mut EwokUiTree) {
    if tree.is_null() {
        return;
    }
    let b = unsafe { &mut *(tree.cast::<TreeBuilder>()) };
    b.pop_view();
}

unsafe extern "C" fn host_add_text(
    tree: *mut EwokUiTree,
    text_ptr: *const u8,
    len: usize,
    style: *const EwokUiTextStyle,
) {
    if tree.is_null() || style.is_null() {
        return;
    }
    let b = unsafe { &mut *(tree.cast::<TreeBuilder>()) };
    let content = unsafe { str_from_raw(text_ptr, len) }.to_string();
    b.push_node(UiNode::Text {
        content,
        style: unsafe { *style },
    });
}

unsafe extern "C" fn host_add_badge(
    tree: *mut EwokUiTree,
    text_ptr: *const u8,
    len: usize,
    bg_role: u8,
    fg_role: u8,
    bg_rgb: u32,
    fg_rgb: u32,
) {
    if tree.is_null() {
        return;
    }
    let b = unsafe { &mut *(tree.cast::<TreeBuilder>()) };
    let content = unsafe { str_from_raw(text_ptr, len) }.to_string();
    b.push_node(UiNode::Badge {
        content,
        bg_role,
        fg_role,
        bg_rgb,
        fg_rgb,
    });
}

unsafe extern "C" fn host_add_button(
    tree: *mut EwokUiTree,
    label_ptr: *const u8,
    len: usize,
    variant: u8,
    action_id: u32,
) {
    if tree.is_null() {
        return;
    }
    let b = unsafe { &mut *(tree.cast::<TreeBuilder>()) };
    let label = unsafe { str_from_raw(label_ptr, len) }.to_string();
    b.push_node(UiNode::Button {
        label,
        variant,
        action_id,
    });
}

unsafe extern "C" fn host_add_progress(
    tree: *mut EwokUiTree,
    value_percent: f32,
    height_px: f32,
    fill_rgb: u32,
) {
    if tree.is_null() {
        return;
    }
    let b = unsafe { &mut *(tree.cast::<TreeBuilder>()) };
    b.push_node(UiNode::Progress {
        value: value_percent,
        height_px,
        fill_rgb,
    });
}

unsafe extern "C" fn host_add_switch(
    tree: *mut EwokUiTree,
    label_ptr: *const u8,
    len: usize,
    checked: u8,
    on_rgb: u32,
    action_id: u32,
) {
    if tree.is_null() {
        return;
    }
    let b = unsafe { &mut *(tree.cast::<TreeBuilder>()) };
    let label = unsafe { str_from_raw(label_ptr, len) }.to_string();
    b.push_node(UiNode::Switch {
        label,
        checked: checked != 0,
        on_rgb,
        action_id,
    });
}

unsafe extern "C" fn host_add_divider(tree: *mut EwokUiTree) {
    if tree.is_null() {
        return;
    }
    let b = unsafe { &mut *(tree.cast::<TreeBuilder>()) };
    b.push_node(UiNode::Divider);
}

unsafe extern "C" fn host_add_spacer(tree: *mut EwokUiTree, size_px: f32) {
    if tree.is_null() {
        return;
    }
    let b = unsafe { &mut *(tree.cast::<TreeBuilder>()) };
    b.push_node(UiNode::Spacer { size_px });
}

/// Static host vtable handed to every loaded `.so` plugin.
pub(crate) static HOST_V1: EwokUiHostV1 = EwokUiHostV1 {
    abi_version: EWOK_UI_ABI_VERSION,
    struct_size: std::mem::size_of::<EwokUiHostV1>() as u32,
    alloc: host_alloc,
    dealloc: host_dealloc,
    realloc: host_realloc,
    log: host_log,
    panic_abort: host_panic_abort,
    run_app: host_run_app,
    push_view: host_push_view,
    pop_view: host_pop_view,
    add_text: host_add_text,
    add_badge: host_add_badge,
    add_button: host_add_button,
    add_progress: host_add_progress,
    add_switch: host_add_switch,
    add_divider: host_add_divider,
    add_spacer: host_add_spacer,
};
