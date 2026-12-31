/* desk_widget — Unified compositor chrome for DESK_WIN_TYPE_WIDGET windows.
 *
 * Provides pure, host-testable layout, hit-testing, and rendering for the
 * slim top-centered floating mini-bar with a right-side circular close button
 * shown when a desktop widget is hovered, focused, or actively dragged.
 *
 * Designed for zero idle overhead (nothing drawn when hidden), zero ghosting
 * (exact damage bounds including ambient shadow), and clean extensibility.
 */
#ifndef DESKD_WIDGET_H
#define DESKD_WIDGET_H

#include <stdbool.h>
#include <stdint.h>
#include <desk/geometry.h>
#include "dui/dui_draw.h"

/* Slim top-centered mini-bar geometry constants (2x Retina native pixels). */
#define DESK_WIDGET_BAR_H          22
#define DESK_WIDGET_BAR_GAP        6
#define DESK_WIDGET_BAR_MIN_W      88
#define DESK_WIDGET_BAR_MAX_W      168
#define DESK_WIDGET_CLOSE_R        7
#define DESK_WIDGET_CLOSE_HIT_R    11
#define DESK_WIDGET_SHADOW_BLUR    8
#define DESK_WIDGET_SHADOW_DY      2
#define DESK_WIDGET_SHADOW_PAD     12

/* Hit zones for desk_widget_hit_bar(). */
enum {
    DESK_WIDGET_HIT_NONE   = 0,
    DESK_WIDGET_HIT_CLOSE  = 1, /* right-side circular close button */
    DESK_WIDGET_HIT_DRAG   = 2, /* slim bar drag handle area */
    DESK_WIDGET_HIT_BRIDGE = 3  /* invisible hover-continuity strip between bar and widget */
};

typedef struct {
    desk_rect_t bar;         /* slim top-centered pill bar rect */
    desk_rect_t bridge;      /* hover-continuity bridge connecting bar and widget */
    desk_rect_t damage;      /* full paint extent of bar + ambient shadow */
    int32_t     close_cx;    /* center X of right-side circular close button */
    int32_t     close_cy;    /* center Y of right-side circular close button */
    int32_t     close_r;     /* visual radius of circular close button */
    int32_t     close_hit_r; /* pointer hit radius of circular close button */
    bool        flipped;     /* true when bar flipped inside/below due to top edge */
} desk_widget_layout_t;

/* Theme-linked widget mini-bar visual style (follows active desk theme). */
enum {
    DESK_WIDGET_BAR_MACOS  = 0, /* frosted capsule pill + circular traffic-light close */
    DESK_WIDGET_BAR_FLUENT = 1  /* Windows 11 Fluent rounded bar + caption-style close */
};

typedef struct {
    uint32_t bg_fill;        /* translucent bar fill */
    uint32_t border_outer;   /* outer 1px rim */
    uint32_t border_inner;   /* inner 1px specular rim */
    uint32_t grip_col;       /* slim horizontal drag handle bar color */
    uint32_t close_fill;     /* resting close button fill (circle or Fluent button) */
    uint32_t close_hover;    /* hovered close button fill (Fluent #C42B1C / macOS dot) */
    uint32_t close_pressed;  /* pressed close button fill */
    uint32_t close_ring;     /* subtle concentric ring around macOS close circle */
    uint32_t close_glyph;    /* crisp 'x' glyph color at rest */
    uint32_t close_glyph_hover; /* crisp 'x' glyph color when hovered/pressed */
    uint32_t shadow_col;     /* soft ambient shadow color (alpha in top byte) */
    uint8_t  bar_style;      /* DESK_WIDGET_BAR_MACOS or DESK_WIDGET_BAR_FLUENT */
    int32_t  bar_radius;     /* <= 0 means full capsule (bar.h / 2) */
} desk_widget_style_t;

/* Compute the slim top-centered mini-bar layout for a widget window rectangle
 * clamped cleanly inside `work_area`. */
void desk_widget_compute_layout(const desk_rect_t* win_rect,
        const desk_rect_t* work_area, desk_widget_layout_t* out);

/* Classify pointer coordinate (x, y) against a computed widget mini-bar layout.
 * Returns one of DESK_WIDGET_HIT_*. */
int desk_widget_hit_bar(const desk_widget_layout_t* layout, int32_t x, int32_t y);

/* Derive theme-consistent widget mini-bar styling from the active desk theme
 * and color scheme (dark_scheme = true for dark/glass, false for light). */
void desk_widget_style_from_theme(uint32_t close_color, uint32_t shadow_color,
        bool dark_scheme, bool is_glass, desk_widget_style_t* out);

/* Adapt a widget mini-bar style to the active theme's window chrome
 * (`btn_style`: 0=traffic-light/macOS, 1=caption/Win11 Fluent, 2=pill) and
 * widget corner radius so non-macOS themes never inherit hardcoded macOS pills. */
void desk_widget_style_apply_chrome(desk_widget_style_t* style,
        uint8_t btn_style, int32_t widget_radius,
        uint32_t close_hover_bg, uint32_t close_hover_fg, uint32_t btn_fg,
        bool dark_scheme, bool is_glass);

/* Render the slim top-centered mini-bar + right-side circular close button onto
 * `fb`, strictly clipped to [clip_x0..clip_x1) x [clip_y0..clip_y1). */
void desk_widget_draw_bar(gfx_t* fb,
        int32_t clip_x0, int32_t clip_y0, int32_t clip_x1, int32_t clip_y1,
        const desk_widget_layout_t* layout,
        const desk_widget_style_t* style,
        bool close_hover, bool close_pressed, bool show_glyph);

#endif
