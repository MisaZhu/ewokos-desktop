//! Pure-Rust native GUI application using NSH's built-in Rust UI components
//! (`nsh_base::button`, `switch`, `progress`, `theme`) and reactive `signal()`
//! state — with ZERO QuickJS, ZERO JS, and ZERO `.tsx`.

use ewok_nsh_ui::nsh_base::{button, progress, switch, theme};
use ewok_nsh_ui::nsh_core::prelude::*;
use ewok_nsh_ui::{DeskColorScheme, UiAppConfig};

/// Pure-Rust root component demonstrating `nsh_base` controls (`button`,
/// `switch`, `progress`) and reactive `signal()` state.
#[allow(missing_docs)]
#[component]
pub fn ControlDeck() -> impl IntoElement {
    let clicks = signal(3_u32);
    let level = signal(65_i32);
    let turbo = signal(true);
    let alerts = signal(false);

    view()
        .flex_1()
        .flex_col()
        .p(px(18.0))
        .gap(px(14.0))
        .bg(move || theme().background)
        // Header banner
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(14.0))
                .py(px(12.0))
                .rounded(px(12.0))
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            text("Rust NSH-UI Control Deck")
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text("Pure Rust • nsh_base components • Zero QuickJS")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    view()
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(999.0))
                        .bg(move || theme().primary)
                        .child(
                            text("appType: rust")
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().primary_foreground),
                        ),
                ),
        )
        // Progress + Buttons card
        .child(
            view()
                .flex_col()
                .gap(px(10.0))
                .p(px(14.0))
                .rounded(px(12.0))
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            text("Power Budget (nsh_base::Progress)")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text(move || format!("{}%  •  {} clicks", level.get(), clicks.get()))
                                .text_sm()
                                .text_color(move || theme().primary),
                        ),
                )
                .child(
                    progress()
                        .value(move || level.get() as f32)
                        .track_style(|s| {
                            s.w_full()
                                .h(px(12.0))
                                .rounded(px(6.0))
                                .overflow_hidden()
                                .bg(move || theme().secondary)
                        })
                        .indicator_style(|s| {
                            s.h_full()
                                .rounded(px(6.0))
                                .bg(rgb(0x38bdf8))
                        }),
                )
                .child(
                    view()
                        .flex_row()
                        .gap(px(10.0))
                        .child(
                            button()
                                .px(px(14.0))
                                .py(px(8.0))
                                .rounded(px(8.0))
                                .bg(move || theme().secondary)
                                .on_press(move || {
                                    clicks.update(|c| *c += 1);
                                    level.update(|v| *v = (*v - 10).max(0));
                                })
                                .child(
                                    text("-10%")
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().secondary_foreground),
                                ),
                        )
                        .child(
                            button()
                                .px(px(14.0))
                                .py(px(8.0))
                                .rounded(px(8.0))
                                .bg(move || theme().primary)
                                .on_press(move || {
                                    clicks.update(|c| *c += 1);
                                    level.update(|v| *v = (*v + 10).min(100));
                                })
                                .child(
                                    text("+10% Boost")
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().primary_foreground),
                                ),
                        )
                        .child(
                            button()
                                .px(px(14.0))
                                .py(px(8.0))
                                .rounded(px(8.0))
                                .bg(move || theme().destructive)
                                .on_press(move || {
                                    clicks.update(|c| *c += 1);
                                    level.set(50);
                                })
                                .child(
                                    text("Reset 50%")
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().primary_foreground),
                                ),
                        ),
                ),
        )
        // Switches card
        .child(
            view()
                .flex_col()
                .gap(px(10.0))
                .p(px(14.0))
                .rounded(px(12.0))
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .child(
                    text("Native Toggles (nsh_base::Switch)")
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            switch()
                                .flex_row()
                                .items_center()
                                .gap(px(10.0))
                                .checked(turbo)
                                .on_change(move |v: &bool| turbo.set(*v))
                                .track_style(move |s| {
                                    s.w(px(44.0))
                                        .h(px(24.0))
                                        .p(px(2.0))
                                        .rounded(px(12.0))
                                        .flex_row()
                                        .items_center()
                                        .bg(move || {
                                            if turbo.get() {
                                                rgb(0x22c55e)
                                            } else {
                                                rgb(0x334155)
                                            }
                                        })
                                })
                                .thumb_style(move |s| {
                                    s.w(px(20.0))
                                        .h(px(20.0))
                                        .rounded(px(10.0))
                                        .bg(rgb(0xffffff))
                                        .ml(move || if turbo.get() { px(20.0) } else { px(0.0) })
                                })
                                .child(
                                    text(move || {
                                        if turbo.get() {
                                            "Turbo Scheduler: ON"
                                        } else {
                                            "Turbo Scheduler: OFF"
                                        }
                                    })
                                    .text_sm()
                                    .text_color(move || theme().foreground),
                                ),
                        )
                        .child(
                            switch()
                                .flex_row()
                                .items_center()
                                .gap(px(10.0))
                                .checked(alerts)
                                .on_change(move |v: &bool| alerts.set(*v))
                                .track_style(move |s| {
                                    s.w(px(44.0))
                                        .h(px(24.0))
                                        .p(px(2.0))
                                        .rounded(px(12.0))
                                        .flex_row()
                                        .items_center()
                                        .bg(move || {
                                            if alerts.get() {
                                                rgb(0x38bdf8)
                                            } else {
                                                rgb(0x334155)
                                            }
                                        })
                                })
                                .thumb_style(move |s| {
                                    s.w(px(20.0))
                                        .h(px(20.0))
                                        .rounded(px(10.0))
                                        .bg(rgb(0xffffff))
                                        .ml(move || if alerts.get() { px(20.0) } else { px(0.0) })
                                })
                                .child(
                                    text(move || {
                                        if alerts.get() {
                                            "Telemetry Alerts: ON"
                                        } else {
                                            "Telemetry Alerts: OFF"
                                        }
                                    })
                                    .text_sm()
                                    .text_color(move || theme().foreground),
                                ),
                        ),
                ),
        )
        // Footer status
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(6.0))
                .child(
                    text(move || {
                        format!(
                            "State: level={}% turbo={} alerts={}",
                            level.get(),
                            turbo.get(),
                            alerts.get()
                        )
                    })
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
                )
                .child(
                    text("EwokOS Native AArch64")
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                ),
        )
}

/// Entrypoint invoked by `ewok_rt::entry!` on EwokOS / Unkernel and by `main.rs` on host.
pub fn run(_args: &[String]) -> i32 {
    ewok_nsh_ui::run::<ControlDeck>(
        UiAppConfig::new("Rust NSH-UI Demo", "os.app.RustNshUiDemo")
            .with_size(600, 410)
            .with_position(680, 110)
            .with_color_scheme(DeskColorScheme::Dark),
    )
}

ewok_rt::entry!(run);
