//! Isolated NSH backend adapter for `/bin/rust-zygote`.
//!
//! **Upstream-upgrade boundary**: this is the ONLY file in the plugin runtime
//! stack that imports `nsh_core` / `nsh_base` / `ewok_nsh_ui`. Neither
//! `ewok-ui-abi`, `ewok-ui-plugin`, `host.rs`, nor any compiled `.so` app
//! depends on `third_party/nsh`. When upgrading the `third_party/nsh` git
//! submodule, only this single adapter module ever needs adjustment.

use ewok_nsh_ui::nsh_base::{button, progress, switch, theme};
use ewok_nsh_ui::nsh_core::prelude::*;
use ewok_nsh_ui::{DeskColorScheme, UiAppConfig};
use ewok_ui_abi::{align, button_variant, color_scheme, flex_dir, justify, text_size, theme_role};

use crate::host::{UiNode, capture_plugin_tree, dispatch_plugin_action};

/// Window descriptor passed from the C-ABI layer into the NSH UI backend.
pub(crate) struct BackendWindowConfig<'a> {
    pub(crate) title: &'a str,
    pub(crate) app_id: &'a str,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) position: Option<(i32, i32)>,
    pub(crate) color_scheme: u8,
}

fn resolve_color(role: u8, custom_rgb: u32) -> AdaptiveColor {
    match role {
        theme_role::CUSTOM_RGB => AdaptiveColor::rgb(custom_rgb, custom_rgb),
        theme_role::BACKGROUND => theme().background,
        theme_role::CARD => theme().card,
        theme_role::BORDER => theme().border,
        theme_role::FOREGROUND => theme().foreground,
        theme_role::MUTED_FOREGROUND => theme().muted_foreground,
        theme_role::PRIMARY => theme().primary,
        theme_role::PRIMARY_FOREGROUND => theme().primary_foreground,
        theme_role::SECONDARY => theme().secondary,
        theme_role::SECONDARY_FOREGROUND => theme().secondary_foreground,
        theme_role::DESTRUCTIVE => theme().destructive,
        _ => theme().foreground,
    }
}

fn render_node(node: &UiNode, rev: Signal<u64>) -> AnyElement {
    match node {
        UiNode::View { style, children } => {
            let mut v = view();
            if style.flex_grow != 0 {
                v = v.flex_1();
            }
            v = if style.direction == flex_dir::ROW {
                v.flex_row()
            } else {
                v.flex_col()
            };
            v = match style.justify {
                justify::CENTER => v.justify_center(),
                justify::BETWEEN => v.justify_between(),
                justify::END => v.justify_end(),
                _ => v,
            };
            v = match style.align {
                align::START => v.items_start(),
                align::CENTER => v.items_center(),
                align::END => v.items_end(),
                _ => v,
            };
            if style.pad_x > 0.0 {
                v = v.px(px(style.pad_x));
            }
            if style.pad_y > 0.0 {
                v = v.py(px(style.pad_y));
            }
            if style.gap > 0.0 {
                v = v.gap(px(style.gap));
            }
            if style.radius > 0.0 {
                v = v.rounded(px(style.radius));
            }
            if style.bg_role != theme_role::NONE {
                let role = style.bg_role;
                let crgb = style.bg_rgb;
                v = v.bg(move || resolve_color(role, crgb));
            }
            if style.border_width > 0 && style.border_role != theme_role::NONE {
                let role = style.border_role;
                let crgb = style.border_rgb;
                v = v.border_1().border_color(move || resolve_color(role, crgb));
            }
            for child in children {
                v = v.child(render_node(child, rev));
            }
            v.into_element()
        }
        UiNode::Text { content, style } => {
            let mut t = text(content.clone());
            t = match style.size_preset {
                text_size::XS => t.text_xs(),
                text_size::SM => t.text_sm(),
                text_size::LG => t.text_lg(),
                text_size::XL => t.text_xl(),
                _ => t.text_base(),
            };
            if style.bold != 0 {
                t = t.font_weight(FontWeight::SEMIBOLD);
            }
            let role = style.color_role;
            let crgb = style.color_rgb;
            t.text_color(move || resolve_color(role, crgb))
                .into_element()
        }
        UiNode::Badge {
            content,
            bg_role,
            fg_role,
            bg_rgb,
            fg_rgb,
        } => {
            let br = *bg_role;
            let fr = *fg_role;
            let bc = *bg_rgb;
            let fc = *fg_rgb;
            view()
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(999.0))
                .bg(move || resolve_color(br, bc))
                .child(
                    text(content.clone())
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || resolve_color(fr, fc)),
                )
                .into_element()
        }
        UiNode::Button {
            label,
            variant,
            action_id,
        } => {
            let (bg_role, fg_role) = match *variant {
                button_variant::SECONDARY => {
                    (theme_role::SECONDARY, theme_role::SECONDARY_FOREGROUND)
                }
                button_variant::DESTRUCTIVE => {
                    (theme_role::DESTRUCTIVE, theme_role::PRIMARY_FOREGROUND)
                }
                _ => (theme_role::PRIMARY, theme_role::PRIMARY_FOREGROUND),
            };
            let aid = *action_id;
            button()
                .px(px(14.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(move || resolve_color(bg_role, 0))
                .on_press(move || {
                    if dispatch_plugin_action(aid, 1) {
                        rev.update(|v| *v = v.wrapping_add(1));
                    }
                })
                .child(
                    text(label.clone())
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || resolve_color(fg_role, 0)),
                )
                .into_element()
        }
        UiNode::Progress {
            value,
            height_px,
            fill_rgb,
        } => {
            let pct = value.clamp(0.0, 100.0);
            let h = height_px.max(4.0);
            let r = h * 0.5;
            let fill = *fill_rgb;
            progress()
                .value(pct)
                .track_style(move |s| {
                    s.w_full()
                        .h(px(h))
                        .rounded(px(r))
                        .overflow_hidden()
                        .bg(move || theme().secondary)
                })
                .indicator_style(move |s| {
                    let role = if fill != 0 {
                        theme_role::CUSTOM_RGB
                    } else {
                        theme_role::PRIMARY
                    };
                    s.h_full()
                        .rounded(px(r))
                        .bg(move || resolve_color(role, fill))
                })
                .into_element()
        }
        UiNode::Switch {
            label,
            checked,
            on_rgb,
            action_id,
        } => {
            let is_on = *checked;
            let accent = if *on_rgb != 0 { *on_rgb } else { 0x22c55e };
            let aid = *action_id;
            switch()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .checked(is_on)
                .on_change(move |next: &bool| {
                    if dispatch_plugin_action(aid, i64::from(*next)) {
                        rev.update(|v| *v = v.wrapping_add(1));
                    }
                })
                .track_style(move |s| {
                    s.w(px(44.0))
                        .h(px(24.0))
                        .p(px(2.0))
                        .rounded(px(12.0))
                        .flex_row()
                        .items_center()
                        .bg(if is_on { rgb(accent) } else { rgb(0x334155) })
                })
                .thumb_style(move |s| {
                    s.w(px(20.0))
                        .h(px(20.0))
                        .rounded(px(10.0))
                        .bg(rgb(0xffffff))
                        .ml(if is_on { px(20.0) } else { px(0.0) })
                })
                .child(
                    text(label.clone())
                        .text_sm()
                        .text_color(move || theme().foreground),
                )
                .into_element()
        }
        UiNode::Divider => view()
            .w_full()
            .h(px(1.0))
            .bg(move || theme().border)
            .into_element(),
        UiNode::Spacer { size_px } => {
            if *size_px <= 0.0 {
                view().flex_1().into_element()
            } else {
                view().w(px(*size_px)).h(px(*size_px)).into_element()
            }
        }
    }
}

#[allow(missing_docs)]
#[component]
fn PluginRoot() -> impl IntoElement {
    let rev = signal(0_u64);
    view().flex_1().flex_col().child(dynamic(move || {
        let _ = rev.get();
        let nodes = capture_plugin_tree();
        let mut root = view().flex_1().flex_col();
        for node in &nodes {
            root = root.child(render_node(node, rev));
        }
        root
    }))
}

/// Runs the active plugin window via `ewok-nsh-ui`.
pub(crate) fn run_window(win: BackendWindowConfig<'_>) -> i32 {
    let mut cfg = UiAppConfig::new(win.title, win.app_id)
        .with_size(win.width.max(160), win.height.max(120));
    if let Some((x, y)) = win.position {
        cfg = cfg.with_position(x, y);
    }
    cfg = match win.color_scheme {
        color_scheme::LIGHT => cfg.with_color_scheme(DeskColorScheme::Light),
        color_scheme::DARK => cfg.with_color_scheme(DeskColorScheme::Dark),
        _ => cfg,
    };
    ewok_nsh_ui::run::<PluginRoot>(cfg)
}
