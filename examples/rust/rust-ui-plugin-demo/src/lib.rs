//! Ultra-thin (`#![no_std]` + `alloc`, ~20–40 KiB `.so`) interactive Rust UI
//! plugin demonstrating the shared COW `/bin/rust-zygote` architecture.
//!
//! Renders the exact same native `nsh_base` controls (`button`, `progress`,
//! `switch`, `theme`) as `rust-nsh-ui-demo`, while shrinking per-app disk
//! footprint by **> 100×** and sharing 100% of the UI engine + font memory via
//! hardware COW across 10–100+ concurrent Rust apps.

#![no_std]

use ewok_ui_plugin::{
    AppConfig, PluginApp, Ui, button_variant, color_scheme, export_app, format,
};

const ACT_DEC: u32 = 1;
const ACT_INC: u32 = 2;
const ACT_RESET: u32 = 3;
const ACT_TURBO: u32 = 4;
const ACT_ALERTS: u32 = 5;

/// Stateful Control Deck implemented as a tiny `#![no_std]` `.so` plugin.
pub struct PluginControlDeck {
    clicks: u32,
    level: i32,
    turbo: bool,
    alerts: bool,
}

impl PluginControlDeck {
    /// Creates the initial demo state.
    pub const fn new() -> Self {
        Self {
            clicks: 3,
            level: 65,
            turbo: true,
            alerts: false,
        }
    }
}

impl PluginApp for PluginControlDeck {
    fn config(&self) -> AppConfig {
        AppConfig::new("Rust UI Plugin (.so)", "os.app.RustUiPluginDemo")
            .with_size(600, 410)
            .with_position(40, 110)
            .with_color_scheme(color_scheme::DARK)
    }

    fn render(&self, ui: &mut Ui) {
        ui.page(18.0, 14.0, |ui| {
            // Header banner
            ui.card(14.0, 4.0, |ui| {
                ui.row_between(|ui| {
                    ui.column(2.0, |ui| {
                        ui.heading("Rust UI Plugin Control Deck");
                        ui.caption("Ultra-thin #![no_std] .so • Shared COW rust-zygote • Zero QuickJS");
                    });
                    ui.badge("plugin .so");
                });
            });

            // Progress + Buttons card
            ui.card(14.0, 10.0, |ui| {
                ui.row_between(|ui| {
                    ui.section_title("Power Budget (Shared nsh_base::Progress)");
                    let readout = format!("{}%  •  {} clicks", self.level, self.clicks);
                    ui.accent_text(&readout);
                });
                ui.progress(self.level as f32, 12.0, 0x38bdf8);
                ui.row(10.0, |ui| {
                    ui.button("-10%", button_variant::SECONDARY, ACT_DEC);
                    ui.button("+10% Boost", button_variant::PRIMARY, ACT_INC);
                    ui.button("Reset 50%", button_variant::DESTRUCTIVE, ACT_RESET);
                });
            });

            // Switches card
            ui.card(14.0, 10.0, |ui| {
                ui.section_title("Native Toggles (Shared nsh_base::Switch)");
                ui.row_between(|ui| {
                    ui.switch(
                        if self.turbo {
                            "Turbo Scheduler: ON"
                        } else {
                            "Turbo Scheduler: OFF"
                        },
                        self.turbo,
                        0x22c55e,
                        ACT_TURBO,
                    );
                    ui.switch(
                        if self.alerts {
                            "Telemetry Alerts: ON"
                        } else {
                            "Telemetry Alerts: OFF"
                        },
                        self.alerts,
                        0x38bdf8,
                        ACT_ALERTS,
                    );
                });
            });

            // Footer status
            ui.row_between(|ui| {
                let status = format!(
                    "State: level={}% turbo={} alerts={}",
                    self.level, self.turbo, self.alerts
                );
                ui.caption(&status);
                ui.caption("EwokOS COW Plugin ABI v1");
            });
        });
    }

    fn on_action(&mut self, action_id: u32, value: i64) -> bool {
        match action_id {
            ACT_DEC => {
                self.clicks += 1;
                self.level = (self.level - 10).max(0);
                true
            }
            ACT_INC => {
                self.clicks += 1;
                self.level = (self.level + 10).min(100);
                true
            }
            ACT_RESET => {
                self.clicks += 1;
                self.level = 50;
                true
            }
            ACT_TURBO => {
                self.turbo = value != 0;
                true
            }
            ACT_ALERTS => {
                self.alerts = value != 0;
                true
            }
            _ => false,
        }
    }
}

export_app!(PluginControlDeck::new);
