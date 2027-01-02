//! Zero-NSH native Rust self-drawn desktop application (`appType: "rust"`).
//!
//! Talks directly to `deskd` via `ewok-desk` (`libdesk`) with double-buffered
//! shared-memory pixels, per-window dark/light native chrome switching,
//! interactive hit-tested buttons, keyboard shortcuts, and atomic resize.

use ewok_desk::{
    ColorScheme, DeskConn, Event, Rect, Window, argb, button, key, rgb, win_flag,
};
use ewok_rt::log;

struct AppState {
    scheme: ColorScheme,
    accent: u32,
    scale: i32,
    clicks: u32,
    pointer: Option<(i32, i32)>,
    hover_inc: bool,
    hover_theme: bool,
    ripple: Option<(i32, i32)>,
}

impl AppState {
    fn inc_button_rect(&self, w: i32, _h: i32) -> Rect {
        let s = self.scale;
        Rect::new(28 * s, 128 * s, (w - 56 * s).clamp(140 * s, 230 * s), 44 * s)
    }

    fn theme_button_rect(&self, w: i32, _h: i32) -> Rect {
        let s = self.scale;
        let bx = 28 * s + (w - 56 * s).clamp(140 * s, 230 * s) + 14 * s;
        Rect::new(bx, 128 * s, (w - bx - 28 * s).clamp(120 * s, 210 * s), 44 * s)
    }

    fn draw(&self, win: &mut Window) {
        let w = win.width() as i32;
        let h = win.height() as i32;
        let s = self.scale;
        let dark = self.scheme == ColorScheme::Dark;

        let bg_top = if dark { rgb(18, 22, 34) } else { rgb(246, 248, 252) };
        let bg_bot = if dark { rgb(11, 14, 22) } else { rgb(232, 237, 246) };
        let card_bg = if dark { rgb(28, 34, 50) } else { rgb(255, 255, 255) };
        let border = if dark { rgb(52, 63, 88) } else { rgb(208, 216, 230) };
        let fg = if dark { rgb(241, 245, 249) } else { rgb(15, 23, 42) };
        let muted = if dark { rgb(148, 163, 184) } else { rgb(100, 116, 139) };
        let accent = if (self.accent & 0x00FF_FFFF) != 0 {
            self.accent | 0xFF00_0000
        } else {
            rgb(14, 165, 233)
        };

        let mut c = win.canvas();
        c.fill_vertical_gradient(bg_top, bg_bot);

        // Header card
        c.fill_rounded_rect(16 * s, 16 * s, (w - 32 * s).max(16), (h - 32 * s).max(16), 14 * s, card_bg);
        c.stroke_rect(16 * s, 16 * s, (w - 32 * s).max(16), (h - 32 * s).max(16), s, border);

        // Title & subtitle
        c.draw_text(28 * s, 32 * s, "NATIVE RUST DESK APP", 2 * s, fg);
        c.draw_text(
            28 * s,
            58 * s,
            "APP TYPE: RUST  |  ZERO NSH  |  LIBDESK SHM",
            s,
            muted,
        );

        // Counter readout
        let status = format!(
            "CLICKS: {}   THEME: {}   SIZE: {}X{}",
            self.clicks,
            if dark { "DARK" } else { "LIGHT" },
            w,
            h
        );
        c.draw_text(28 * s, 88 * s, &status, 2 * s, accent);

        // Increment button
        let inc_r = self.inc_button_rect(w, h);
        let inc_bg = if self.hover_inc {
            argb(0xFF, 56, 189, 248)
        } else {
            accent
        };
        c.fill_rounded_rect(inc_r.x, inc_r.y, inc_r.w, inc_r.h, 10 * s, inc_bg);
        c.draw_text(inc_r.x + 18 * s, inc_r.y + 15 * s, "+1 CLICK [SPACE]", 2 * s, rgb(255, 255, 255));

        // Theme toggle button
        let th_r = self.theme_button_rect(w, h);
        if th_r.x + th_r.w <= w - 20 * s {
            let th_bg = if self.hover_theme {
                if dark { rgb(62, 74, 102) } else { rgb(216, 224, 238) }
            } else if dark {
                rgb(44, 53, 75)
            } else {
                rgb(230, 236, 246)
            };
            c.fill_rounded_rect(th_r.x, th_r.y, th_r.w, th_r.h, 10 * s, th_bg);
            c.draw_text(
                th_r.x + 16 * s,
                th_r.y + 15 * s,
                if dark { "LIGHT MODE" } else { "DARK MODE" },
                2 * s,
                fg,
            );
        }

        // Interactive canvas pad at bottom
        let pad_y = 192 * s;
        let pad_h = (h - pad_y - 28 * s).max(40 * s);
        let pad_w = (w - 56 * s).max(40 * s);
        let pad_bg = if dark { rgb(17, 21, 33) } else { rgb(241, 245, 251) };
        c.fill_rounded_rect(28 * s, pad_y, pad_w, pad_h, 10 * s, pad_bg);
        c.draw_text(40 * s, pad_y + 14 * s, "CLICK ANYWHERE BELOW  |  ESC TO EXIT", s, muted);

        if let Some((rx, ry)) = self.ripple {
            c.fill_circle(rx, ry, 24 * s, argb(0x44, 56, 189, 248));
            c.fill_circle(rx, ry, 10 * s, accent);
        }
        if let Some((px, py)) = self.pointer {
            c.fill_circle(px, py, 5 * s, argb(0xCC, 250, 204, 21));
        }
    }
}

/// Main GUI loop shared between native `staticlib` (`ewok_rust_main`) and host `bin`.
pub fn run(_args: &[String]) -> i32 {
    let conn = match DeskConn::connect(None) {
        Ok(c) => c,
        Err(e) => {
            log::error(&format!("rust-paint-demo: {e}"));
            return 1;
        }
    };

    let display = conn.display(0).unwrap_or_default();
    let scale = if display.scale_milli >= 500 {
        display.scale().round().clamp(1.0, 3.0) as i32
    } else {
        1
    };

    let (init_scheme, init_accent) = match conn.theme() {
        Ok(t) => (t.color_scheme, t.accent_argb),
        Err(_) => (ColorScheme::Dark, rgb(14, 165, 233)),
    };

    let mut win = match conn
        .window("Rust Native Paint")
        .app_id("os.app.RustPaintDemo")
        .position(60 * scale, 110 * scale)
        .size((560 * scale) as u32, (380 * scale) as u32)
        .color_scheme(init_scheme)
        .build()
    {
        Ok(w) => w,
        Err(e) => {
            log::error(&format!("rust-paint-demo: window create failed: {e}"));
            return 1;
        }
    };
    let _ = win.set_size_hints(360 * scale, 260 * scale, 0, 0);

    let mut state = AppState {
        scheme: init_scheme,
        accent: init_accent,
        scale,
        clicks: 0,
        pointer: None,
        hover_inc: false,
        hover_theme: false,
        ripple: Some((260 * scale, 280 * scale)),
    };

    state.draw(&mut win);
    let _ = win.show();
    let _ = win.present();

    loop {
        let ev = match conn.wait_event(-1) {
            Ok(Some(e)) => e,
            Ok(None) => continue,
            Err(_) => break,
        };
        let mut dirty = false;
        match ev {
            Event::Close { win_id, .. } if win_id == win.id() => break,
            Event::Configure(conf) if conf.win_id == win.id() => {
                if let Ok(resized) = win.apply_configure(conf)
                    && resized
                {
                    dirty = true;
                }
            }
            Event::ThemeChanged {
                color_scheme,
                accent_argb,
                ..
            } => {
                state.scheme = color_scheme;
                state.accent = accent_argb;
                dirty = true;
            }
            Event::PointerMotion { x, y, .. } => {
                let (lx, ly) = win.to_local(x, y);
                let w = win.width() as i32;
                let h = win.height() as i32;
                state.pointer = Some((lx, ly));
                state.hover_inc = state.inc_button_rect(w, h).contains(lx, ly);
                state.hover_theme = state.theme_button_rect(w, h).contains(lx, ly);
                dirty = true;
            }
            Event::PointerLeave { .. } => {
                state.pointer = None;
                state.hover_inc = false;
                state.hover_theme = false;
                dirty = true;
            }
            Event::PointerButton {
                x,
                y,
                button: btn,
                buttons,
                ..
            } if btn == button::LEFT && (buttons & button::LEFT) != 0 => {
                let (lx, ly) = win.to_local(x, y);
                let w = win.width() as i32;
                let h = win.height() as i32;
                if state.inc_button_rect(w, h).contains(lx, ly) {
                    state.clicks = state.clicks.saturating_add(1);
                } else if state.theme_button_rect(w, h).contains(lx, ly) {
                    state.scheme = match state.scheme {
                        ColorScheme::Dark => ColorScheme::Light,
                        ColorScheme::Light => ColorScheme::Dark,
                    };
                    let mut flags = win.configure().flags
                        & !(win_flag::SCHEME_DARK | win_flag::SCHEME_LIGHT);
                    flags |= match state.scheme {
                        ColorScheme::Dark => win_flag::SCHEME_DARK,
                        ColorScheme::Light => win_flag::SCHEME_LIGHT,
                    };
                    let _ = win.set_flags(flags);
                } else {
                    state.ripple = Some((lx, ly));
                }
                dirty = true;
            }
            Event::KeyPress { keycode, .. } => {
                if keycode == key::ESC {
                    break;
                }
                if keycode == key::SPACE || keycode == key::ENTER {
                    state.clicks = state.clicks.saturating_add(1);
                    dirty = true;
                }
            }
            _ => {}
        }

        if dirty {
            state.draw(&mut win);
            let _ = win.present();
        }
    }

    0
}

ewok_rt::entry!(run);
