/* desk_input.c — OS-agnostic pointer, keyboard, IME, DnD, and multi-touch/gesture router. */
#include "desk_internal.h"

/* ---- input: pointer -------------------------------------------------------- */

static void pointer_send_enter(win_t* w) {
    if (w == NULL) return;
    desk_evt_pointer_enter_t ev;
    ev.win_id = w->id;
    win_unmap_point(w, g_ptr_x, g_ptr_y, &ev.x, &ev.y);
    ev.reserved = 0;
    conn_push_event(w->conn, DESK_EVT_POINTER_ENTER, &ev, sizeof(ev),
            DESK_EVT_FLAG_PHYSICAL);
}

static void pointer_send_leave(win_t* w) {
    if (w == NULL) return;
    desk_evt_win_simple_t ev;
    ev.win_id = w->id;
    ev.value = 0;
    conn_push_event(w->conn, DESK_EVT_POINTER_LEAVE, &ev, sizeof(ev),
            DESK_EVT_FLAG_PHYSICAL);
}

win_t* current_route_target(void) {
    if (g_lock_win != NULL) return g_lock_win;
    if (g_grab_win != NULL) return g_grab_win;
    if (g_btn_grab_win != NULL && g_btn_grab_win->used && g_btn_grab_win->mapped && g_buttons != 0)
        return g_btn_grab_win;
    return pointer_target_at(g_ptr_x, g_ptr_y);
}

void pointer_update_hover(bool send_motion, int32_t oldx, int32_t oldy,
        int32_t relx, int32_t rely) {
    win_t* target = current_route_target();
    uint16_t flags = DESK_EVT_FLAG_PHYSICAL;
    if (g_lock_win != NULL) flags |= DESK_EVT_FLAG_LOCKED;

    if (target != g_ptr_win) {
        if (g_ptr_win != NULL)
            pointer_send_leave(g_ptr_win);
        g_ptr_win = target;
        if (target != NULL)
            pointer_send_enter(target);
    }
    if (send_motion && target != NULL) {
        desk_evt_pointer_motion_t ev;
        memset(&ev, 0, sizeof(ev));
        ev.win_id = target->id;
        win_unmap_point(target, g_ptr_x, g_ptr_y, &ev.x, &ev.y);
        ev.dx = g_lock_win != NULL ? relx : (g_ptr_x - oldx);
        ev.dy = g_lock_win != NULL ? rely : (g_ptr_y - oldy);
        ev.modifiers = g_mods;
        conn_push_event(target->conn, DESK_EVT_POINTER_MOTION, &ev, sizeof(ev), flags);
    }
}

static void pointer_send_button(win_t* w, uint32_t button) {
    if (w == NULL) return;
    desk_evt_pointer_button_t ev;
    memset(&ev, 0, sizeof(ev));
    ev.win_id = w->id;
    win_unmap_point(w, g_ptr_x, g_ptr_y, &ev.x, &ev.y);
    ev.button = button;
    ev.buttons = g_buttons;
    ev.modifiers = g_mods;
    conn_push_event(w->conn, DESK_EVT_POINTER_BUTTON, &ev, sizeof(ev),
            DESK_EVT_FLAG_PHYSICAL);
}

void pointer_send_axis(win_t* w, uint32_t axis, int32_t value) {
    if (w == NULL) return;
    desk_evt_pointer_axis_t ev;
    memset(&ev, 0, sizeof(ev));
    ev.win_id = w->id;
    win_unmap_point(w, g_ptr_x, g_ptr_y, &ev.x, &ev.y);
    ev.axis = axis;
    ev.value = value;
    ev.modifiers = g_mods;
    conn_push_event(w->conn, DESK_EVT_POINTER_AXIS, &ev, sizeof(ev),
            DESK_EVT_FLAG_PHYSICAL);
}

bool g_wm_button_down = false;

/* ---- v1.0 DND helpers ------------------------------------------------------ */

void dnd_send(win_t* target, uint16_t type, bool with_data) {
    if (target == NULL || !target->used || target->conn == NULL)
        return;
    desk_evt_dnd_t ev;
    memset(&ev, 0, sizeof(ev));
    ev.win_id = target->id;
    ev.x = g_ptr_x;
    ev.y = g_ptr_y;
    ev.actions = g_dnd_actions;
    ev.action = (type == DESK_EVT_DND_LEAVE) ? DESK_DND_ACTION_NONE :
            ((g_dnd_actions & DESK_DND_ACTION_COPY) ? DESK_DND_ACTION_COPY : g_dnd_actions);
    ev.flags = g_dnd_flags;
    if (with_data && g_dnd_len > 0) {
        ev.data_len = g_dnd_len;
        memcpy(ev.data, g_dnd_data, g_dnd_len);
    }
    conn_push_event(target->conn, type, &ev, sizeof(ev), 0);
}

void dnd_cancel(void) {
    if (!g_dnd_active)
        return;
    if (g_dnd_target != NULL)
        dnd_send(g_dnd_target, DESK_EVT_DND_LEAVE, false);
    g_dnd_active = false;
    g_dnd_src_conn = NULL;
    g_dnd_src_win_id = 0;
    g_dnd_target = NULL;
    g_dnd_len = 0;
}

static void dnd_update_motion(void) {
    if (!g_dnd_active)
        return;
    win_t* target = pointer_target_at(g_ptr_x, g_ptr_y);
    if (target != g_dnd_target) {
        if (g_dnd_target != NULL)
            dnd_send(g_dnd_target, DESK_EVT_DND_LEAVE, false);
        g_dnd_target = target;
        if (target != NULL)
            dnd_send(target, DESK_EVT_DND_ENTER, false);
    } else if (target != NULL) {
        dnd_send(target, DESK_EVT_DND_MOTION, false);
    }
}

static void dnd_finish_drop(void) {
    if (!g_dnd_active)
        return;
    win_t* target = pointer_target_at(g_ptr_x, g_ptr_y);
    if (target != g_dnd_target) {
        if (g_dnd_target != NULL)
            dnd_send(g_dnd_target, DESK_EVT_DND_LEAVE, false);
        g_dnd_target = target;
        if (target != NULL)
            dnd_send(target, DESK_EVT_DND_ENTER, false);
    }
    if (target != NULL)
        dnd_send(target, DESK_EVT_DND_DROP, true);
    win_t* src = find_win(g_dnd_src_win_id);
    if (src != NULL && src != target)
        dnd_send(src, DESK_EVT_DND_DROP, false);
    g_dnd_active = false;
    g_dnd_src_conn = NULL;
    g_dnd_src_win_id = 0;
    g_dnd_target = NULL;
    g_dnd_len = 0;
}

static bool win_manages_gesture_handoff(const win_t* w) {
    if (w == NULL || !w->used || w->conn == NULL)
        return false;
    return (w->conn->conn_flags & DESK_CONN_FLAG_GESTURE_HANDOFF) != 0u;
}

static void handle_pointer_moved(int32_t oldx, int32_t oldy, int32_t relx, int32_t rely) {
        if (g_handoff_active && !g_handoff_is_touch) {
            emit_gesture_phased(g_handoff_kind, DESK_GESTURE_PHASE_UPDATE,
                    g_ptr_x, g_ptr_y,
                    g_ptr_x - g_handoff_start_x, g_ptr_y - g_handoff_start_y,
                    1000, 0, 1u, NULL);
            damage_cursor(oldx, oldy);
            damage_cursor(g_ptr_x, g_ptr_y);
            return;
        }
        if (g_auto_feed_armed && !g_auto_feed_is_touch) {
            if (g_auto_feed_win == NULL || !g_auto_feed_win->used || !g_auto_feed_win->mapped ||
                    (g_buttons & DESK_BTN_LEFT) == 0 ||
                    g_dnd_active || g_resizing || g_dragging || g_wm_button_down ||
                    g_lock_win != NULL || g_grab_win != NULL ||
                    !gesture_has_grab(DESK_GESTURE_APP_FEED, 1u)) {
                auto_feed_clear();
            } else {
                desk_auto_feed_decision_t dec = desk_auto_feed_eval(
                        g_ptr_x - g_auto_feed_start_x,
                        g_ptr_y - g_auto_feed_start_y,
                        g_scale);
                if (dec == DESK_AUTO_FEED_DISARM) {
                    auto_feed_clear();
                } else if (dec == DESK_AUTO_FEED_TRIGGER) {
                    win_t* aw = g_auto_feed_win;
                    int32_t lsx = g_auto_feed_start_x - aw->x;
                    int32_t lsy = g_auto_feed_start_y - aw->y;
                    auto_feed_clear();
                    if (gesture_handoff_begin(aw, DESK_GESTURE_APP_FEED, lsx, lsy) == DESK_OK) {
                        damage_cursor(oldx, oldy);
                        damage_cursor(g_ptr_x, g_ptr_y);
                        return;
                    }
                }
            }
        }
        if (g_dnd_active) {
            dnd_update_motion();
        } else if (g_resizing && g_resize_win != NULL && g_resize_win->used) {
            win_t* w = g_resize_win;
            desk_rect_t wa = work_area();
            int32_t dx = g_ptr_x - g_resize_start_x;
            int32_t dy = g_ptr_y - g_resize_start_y;
            int32_t nx = g_resize_orig_x;
            int32_t ny = g_resize_orig_y;
            int32_t nw = g_resize_orig_w;
            int32_t nh = g_resize_orig_h;
            int32_t pad_x = is_decorated(w) ? WIN_BORDER : 0;
            int32_t pad_t = is_decorated(w) ? TITLE_H : 0;
            int32_t pad_b = is_decorated(w) ? WIN_BORDER : 0;
            int32_t avail_w = i_max(160, wa.w - 2 * pad_x);
            int32_t avail_h = i_max(120, wa.h - pad_t - pad_b);
            int32_t def_min_w = (w->type == DESK_WIN_TYPE_WIDGET)
                    ? scale_tok_px(240) /* 120 pt */
                    : scale_tok_px(640); /* 320 pt */
            int32_t def_min_h = (w->type == DESK_WIN_TYPE_WIDGET)
                    ? scale_tok_px(200) /* 100 pt */
                    : scale_tok_px(440); /* 220 pt */
            int32_t min_w = (w->min_w > 0) ? i_max(32, w->min_w) : def_min_w;
            int32_t min_h = (w->min_h > 0) ? i_max(32, w->min_h) : def_min_h;
            /* Never let an app's minimum size exceed the display's usable work area. */
            if (min_w > avail_w) min_w = avail_w;
            if (min_h > avail_h) min_h = avail_h;
            int32_t max_w = avail_w;
            int32_t max_h = avail_h;
            if (w->max_w > 0 && w->max_w < max_w) max_w = i_max(min_w, w->max_w);
            if (w->max_h > 0 && w->max_h < max_h) max_h = i_max(min_h, w->max_h);
            if ((g_resize_edges & DESK_EDGE_RIGHT) != 0)
                nw = i_clamp(g_resize_orig_w + dx, min_w, i_max(min_w, wa.x + wa.w - pad_x - nx));
            if ((g_resize_edges & DESK_EDGE_BOTTOM) != 0)
                nh = i_clamp(g_resize_orig_h + dy, min_h, i_max(min_h, wa.y + wa.h - pad_b - ny));
            if ((g_resize_edges & DESK_EDGE_LEFT) != 0) {
                int32_t min_nx = wa.x + pad_x;
                int32_t max_nx = g_resize_orig_x + g_resize_orig_w - min_w;
                nx = i_clamp(g_resize_orig_x + dx, min_nx, max_nx);
                nw = g_resize_orig_x + g_resize_orig_w - nx;
            }
            if ((g_resize_edges & DESK_EDGE_TOP) != 0) {
                int32_t min_ny = wa.y + pad_t;
                int32_t max_ny = g_resize_orig_y + g_resize_orig_h - min_h;
                ny = i_clamp(g_resize_orig_y + dy, min_ny, max_ny);
                nh = g_resize_orig_y + g_resize_orig_h - ny;
            }
            if (nw > max_w) {
                if ((g_resize_edges & DESK_EDGE_LEFT) != 0)
                    nx = g_resize_orig_x + g_resize_orig_w - max_w;
                nw = max_w;
            }
            if (nh > max_h) {
                if ((g_resize_edges & DESK_EDGE_TOP) != 0)
                    ny = g_resize_orig_y + g_resize_orig_h - max_h;
                nh = max_h;
            }
            if (w->step_w > 1) {
                int32_t snapped = min_w + ((nw - min_w) / w->step_w) * w->step_w;
                if ((g_resize_edges & DESK_EDGE_LEFT) != 0)
                    nx += (nw - snapped);
                nw = snapped;
            }
            if (w->step_h > 1) {
                int32_t snapped = min_h + ((nh - min_h) / w->step_h) * w->step_h;
                if ((g_resize_edges & DESK_EDGE_TOP) != 0)
                    ny += (nh - snapped);
                nh = snapped;
            }
            if (nx != w->x || ny != w->y || nw != w->w || nh != w->h) {
                if (win_has_widget_bar(w))
                    damage_widget_bar(w);
                damage_win(w);
                w->x = nx;
                w->y = ny;
                w->w = nw;
                w->h = nh;
                w->epoch++;
                damage_win(w);
                if (win_has_widget_bar(w))
                    damage_widget_bar(w);
                uint64_t now = desk_os_time_ms();
                uint64_t now_us = perf_now_us();
                bool vnc_cap = (g_last_capture_us != 0u && now_us >= g_last_capture_us &&
                        (now_us - g_last_capture_us) < 2000000ull);
                uint64_t cfg_ms = vnc_cap ? 80u : 33u;
                if (now - g_last_resize_cfg_ms >= cfg_ms) {
                    g_last_resize_cfg_ms = now;
                    win_send_configure(w);
                }
            }
        } else if (g_dragging && g_drag_win != NULL && g_drag_win->used) {
            win_t* w = g_drag_win;
            if (g_drag_from_max) {
                /* first motion out of a maximized titlebar: restore to the
                 * saved geometry keeping the pointer at the same relative
                 * horizontal position in the titlebar */
                g_drag_from_max = false;
                int32_t old_outer_w = g_drag_max_outer_w;
                int32_t offx = g_drag_max_offx;
                int32_t offy = g_drag_max_offy;
                if (w->state == DESK_WIN_STATE_MAXIMIZED) {
                    damage_win(w);
                    win_change_state(w, DESK_WIN_STATE_NORMAL);
                    if (desk_anim_is_zoom(&w->anim))
                        desk_anim_init(&w->anim);
                    int32_t new_outer_w = w->w + 2 * WIN_BORDER;
                    int32_t relx = old_outer_w > 0 ?
                            (offx * new_outer_w) / old_outer_w : 0;
                    desk_rect_t wa = work_area();
                    int32_t nx = g_ptr_x - relx + WIN_BORDER;
                    int32_t ny = g_ptr_y + TITLE_H - offy;
                    int32_t minx = wa.x + WIN_BORDER;
                    int32_t maxx = wa.x + wa.w - w->w - WIN_BORDER;
                    int32_t miny = wa.y + TITLE_H;
                    int32_t maxy = wa.y + wa.h - w->h - WIN_BORDER;
                    w->x = (maxx >= minx) ? i_clamp(nx, minx, maxx) : minx;
                    w->y = (maxy >= miny) ? i_clamp(ny, miny, maxy) : miny;
                    win_touch(w);
                    win_info_changed(w);
                    damage_win(w);
                    win_extent(w, &g_drag_drawn_rect);
                    g_drag_drawn_valid = true;
                    g_drag_dirty = false;
                }
                g_drag_dx = g_ptr_x - w->x;
                g_drag_dy = g_ptr_y - w->y;
            }
            int32_t nx = g_ptr_x - g_drag_dx;
            int32_t ny = g_ptr_y - g_drag_dy;
            desk_rect_t wa = work_area();
            int32_t padx = is_decorated(w) ? WIN_BORDER : 0;
            int32_t padbot = is_decorated(w) ? WIN_BORDER : 0;
            int32_t minx = wa.x + padx, maxx = wa.x + wa.w - w->w - padx;
            int32_t miny = wa.y + (is_decorated(w) ? TITLE_H : 0);
            int32_t maxy = wa.y + wa.h - w->h - padbot;
            nx = (maxx >= minx) ? i_clamp(nx, minx, maxx) : minx;
            ny = (maxy >= miny) ? i_clamp(ny, miny, maxy) : miny;
            if (nx != w->x || ny != w->y) {
                if (desk_anim_is_zoom(&w->anim)) {
                    damage_win(w);
                    desk_anim_init(&w->anim);
                }
                if (!g_drag_drawn_valid) {
                    win_extent(w, &g_drag_drawn_rect);
                    g_drag_drawn_valid = true;
                }
                w->x = nx;
                w->y = ny;
                w->epoch++;
                g_drag_dirty = true;
                wake_compositor_locked();
            }
        }
        if (!g_dragging && !g_resizing && !g_wm_button_down) {
            pointer_update_hover(true, oldx, oldy, relx, rely);
            damage_title_hover(oldx, oldy);
            damage_title_hover(g_ptr_x, g_ptr_y);
            update_widget_hover(g_ptr_x, g_ptr_y);
        }
        damage_cursor(oldx, oldy);
        damage_cursor(g_ptr_x, g_ptr_y);
}

static void handle_pointer_button(uint32_t bit, bool down) {
        if (bit == 0)
            return;
        if (down) g_buttons |= bit;
        else g_buttons &= ~bit;

        if (down) {
            if (g_handoff_active)
                gesture_handoff_cancel(true);
            auto_feed_clear();
            if (g_lock_win != NULL || g_grab_win != NULL) {
                g_grab_dismiss_swallow = (g_grab_win != NULL && g_lock_win == NULL);
                pointer_send_button(current_route_target(), bit);
                return;
            }
            g_grab_dismiss_swallow = false;
            hit_t h = hit_at(g_ptr_x, g_ptr_y);
            if (h.win != NULL) {
                win_t* w = h.win;
                if (h.part != HIT_CONTENT) {
                    /* L1 decoration: close / maximize-restore / minimize / titlebar */
                    bool is_tl = (h.part == HIT_CLOSE || h.part == HIT_MINIMIZE || h.part == HIT_MAXIMIZE);
                    if (!is_tl) {
                        if ((w->flags & DESK_WIN_FLAG_NO_FOCUS) == 0)
                            set_focus(w);
                        win_raise(w);
                    }
                    g_wm_button_down = true;
                    if (is_tl) {
                        g_last_title_win = NULL;
                        if (bit == DESK_BTN_LEFT && button_enabled(w, h.part)) {
                            g_tl_press_win = w;
                            g_tl_press_part = h.part;
                        }
                    } else if (h.part == HIT_WIDGET_CLOSE) {
                        g_last_title_win = NULL;
                        if (bit == DESK_BTN_LEFT) {
                            g_widget_close_win = w;
                            g_widget_hover_win = w;
                            g_widget_close_hover = true;
                        }
                    } else if (h.part == HIT_WIDGET_BAR) {
                        g_last_title_win = NULL;
                        if (bit == DESK_BTN_LEFT && w->state != DESK_WIN_STATE_MINIMIZED) {
                            g_dragging = true;
                            g_drag_win = w;
                            win_extent(w, &g_drag_drawn_rect);
                            g_drag_drawn_valid = true;
                            g_drag_dirty = false;
                            g_drag_dx = g_ptr_x - w->x;
                            g_drag_dy = g_ptr_y - w->y;
                            g_drag_from_max = false;
                        }
                    } else if (h.part == HIT_RESIZE) {
                        g_last_title_win = NULL;
                        if (bit == DESK_BTN_LEFT && can_border_resize(w) && h.edges != 0) {
                            if (desk_anim_is_zoom(&w->anim)) {
                                damage_win(w);
                                desk_anim_init(&w->anim);
                                damage_win(w);
                            }
                            g_dragging = false;
                            g_drag_win = NULL;
                            g_resizing = true;
                            g_resize_win = w;
                            g_resize_edges = h.edges;
                            g_resize_start_x = g_ptr_x;
                            g_resize_start_y = g_ptr_y;
                            g_resize_orig_x = w->x;
                            g_resize_orig_y = w->y;
                            g_resize_orig_w = w->w;
                            g_resize_orig_h = w->h;
                            g_last_resize_cfg_ms = 0;
                            if (w->type == DESK_WIN_TYPE_WIDGET) {
                                g_widget_hover_win = w;
                                damage_win(w);
                                damage_widget_bar(w);
                            }
                        }
                    } else if (h.part == HIT_TITLE) {
                        uint64_t now = desk_os_time_ms();
                        bool dbl = (bit == DESK_BTN_LEFT && g_last_title_win == w &&
                                now - g_last_title_click_ms <= 400u &&
                                abs(g_ptr_x - g_last_title_click_x) <= 8 &&
                                abs(g_ptr_y - g_last_title_click_y) <= 8);
                        if (dbl) {
                            /* double click on the titlebar toggles NORMAL <-> MAXIMIZED */
                            if ((w->flags & DESK_WIN_FLAG_MAXIMIZABLE) != 0) {
                                uint32_t target = (w->state == DESK_WIN_STATE_MAXIMIZED) ?
                                        DESK_WIN_STATE_NORMAL : DESK_WIN_STATE_MAXIMIZED;
                                win_change_state(w, target);
                            }
                            g_last_title_win = NULL;
                            g_dragging = false;
                            g_drag_win = NULL;
                        } else {
                            g_last_title_win = w;
                            g_last_title_click_ms = now;
                            g_last_title_click_x = g_ptr_x;
                            g_last_title_click_y = g_ptr_y;
                            if (bit == DESK_BTN_LEFT && w->state != DESK_WIN_STATE_MINIMIZED) {
                                g_dragging = true;
                                g_drag_win = w;
                                win_extent(w, &g_drag_drawn_rect);
                                g_drag_drawn_valid = true;
                                g_drag_dirty = false;
                                g_drag_dx = g_ptr_x - w->x;
                                g_drag_dy = g_ptr_y - w->y;
                                g_drag_from_max = (w->state == DESK_WIN_STATE_MAXIMIZED);
                                if (g_drag_from_max) {
                                    g_drag_max_outer_w = w->w + 2 * WIN_BORDER;
                                    g_drag_max_offx = i_clamp(g_ptr_x - (w->x - WIN_BORDER),
                                            0, i_max(0, g_drag_max_outer_w - 1));
                                    g_drag_max_offy = i_clamp(g_ptr_y - (w->y - TITLE_H),
                                            0, TITLE_H - 1);
                                }
                            }
                        }
                    }
                    damage_win(w);
                } else {
                    if (w->type == DESK_WIN_TYPE_DESKTOP && bit == DESK_BTN_LEFT) {
                        /* Clicking empty desktop background blurs any focused app/input
                         * so the soft keyboard auto-hides cleanly. */
                        set_focus(NULL);
                    } else if ((w->flags & DESK_WIN_FLAG_NO_FOCUS) == 0) {
                        set_focus(w);
                    }
                    win_raise(w);
                    if (bit == DESK_BTN_LEFT &&
                            w->type == DESK_WIN_TYPE_WIDGET &&
                            (w->flags & DESK_WIN_FLAG_BODY_DRAG) != 0 &&
                            w->state != DESK_WIN_STATE_MINIMIZED &&
                            w->state != DESK_WIN_STATE_FULLSCREEN) {
                        g_wm_button_down = true;
                        g_dragging = true;
                        g_drag_win = w;
                        win_extent(w, &g_drag_drawn_rect);
                        g_drag_drawn_valid = true;
                        g_drag_dirty = false;
                        g_drag_dx = g_ptr_x - w->x;
                        g_drag_dy = g_ptr_y - w->y;
                        g_drag_from_max = false;
                        damage_widget_bar(w);
                    } else {
                        if (g_ptr_win != w) {
                            if (g_ptr_win != NULL) pointer_send_leave(g_ptr_win);
                            g_ptr_win = w;
                            pointer_send_enter(w);
                        }
                        if (g_btn_grab_win == NULL)
                            g_btn_grab_win = w;
                        pointer_send_button(w, bit);
                        if (bit == DESK_BTN_LEFT &&
                                w->type == DESK_WIN_TYPE_NORMAL &&
                                !win_manages_gesture_handoff(w) &&
                                gesture_has_grab(DESK_GESTURE_APP_FEED, 1u)) {
                            bool synth_touch = (g_touch_primary_slot >= 0 &&
                                    g_touch_primary_slot < DESK_TOUCH_MAX &&
                                    g_touch_slots[g_touch_primary_slot].active);
                            if (!synth_touch || !desk_auto_feed_in_edge_zone(g_ptr_y, g_h, g_scale)) {
                                g_auto_feed_armed = true;
                                g_auto_feed_is_touch = false;
                                g_auto_feed_touch_slot = -1;
                                g_auto_feed_win = w;
                                g_auto_feed_start_x = g_ptr_x;
                                g_auto_feed_start_y = g_ptr_y;
                            }
                        }
                    }
                }
            }
        } else {
            if (!g_auto_feed_is_touch && (g_buttons & DESK_BTN_LEFT) == 0)
                auto_feed_clear();
            if (g_handoff_active && !g_handoff_is_touch) {
                if (g_buttons == 0) {
                    uint32_t kind = g_handoff_kind;
                    int32_t dx = g_ptr_x - g_handoff_start_x;
                    int32_t dy = g_ptr_y - g_handoff_start_y;
                    g_handoff_active = false;
                    g_handoff_kind = 0;
                    emit_gesture_phased(kind, DESK_GESTURE_PHASE_END,
                            g_ptr_x, g_ptr_y, dx, dy, 1000, 0, 1u, NULL);
                    pointer_update_hover(false, g_ptr_x, g_ptr_y, 0, 0);
                }
                return;
            }
            if (g_dnd_active) {
                dnd_finish_drop();
            } else if (g_wm_button_down) {
                if (g_tl_press_win != NULL && g_tl_press_win->used && g_tl_press_win->mapped) {
                    win_t* tw = g_tl_press_win;
                    int tpart = g_tl_press_part;
                    g_tl_press_win = NULL;
                    g_tl_press_part = 0;
                    desk_rect_t thit;
                    button_rect(tw, tpart, &thit);
                    if (bit == DESK_BTN_LEFT && pointer_in_rect(&thit) && button_enabled(tw, tpart)) {
                        if (tpart == HIT_CLOSE) {
                            win_send_simple(tw, DESK_EVT_WIN_CLOSE, DESK_WIN_CLOSE_USER);
                        } else if (tpart == HIT_MINIMIZE) {
                            win_change_state(tw, DESK_WIN_STATE_MINIMIZED);
                        } else if (tpart == HIT_MAXIMIZE) {
                            if ((tw->flags & DESK_WIN_FLAG_NO_FOCUS) == 0)
                                set_focus(tw);
                            win_raise(tw);
                            uint32_t target = (tw->state == DESK_WIN_STATE_MAXIMIZED) ?
                                    DESK_WIN_STATE_NORMAL : DESK_WIN_STATE_MAXIMIZED;
                            win_change_state(tw, target);
                        }
                    }
                    damage_rect(tw->x - WIN_BORDER, tw->y - TITLE_H,
                            tw->w + 2 * WIN_BORDER, TITLE_H);
                } else {
                    g_tl_press_win = NULL;
                    g_tl_press_part = 0;
                }
                if (g_widget_close_win != NULL && g_widget_close_win->used && g_widget_close_win->mapped) {
                    win_t* cw = g_widget_close_win;
                    g_widget_close_win = NULL;
                    desk_widget_layout_t clo;
                    widget_bar_layout_for(cw, &clo);
                    if (bit == DESK_BTN_LEFT &&
                            desk_widget_hit_bar(&clo, g_ptr_x, g_ptr_y) == DESK_WIDGET_HIT_CLOSE) {
                        win_send_simple(cw, DESK_EVT_WIN_CLOSE, DESK_WIN_CLOSE_USER);
                    }
                    damage_rect(clo.damage.x, clo.damage.y, clo.damage.w, clo.damage.h);
                } else {
                    g_widget_close_win = NULL;
                }
                if (g_dragging && g_drag_win != NULL && g_drag_win->used) {
                    drag_flush_damage();
                    win_send_configure(g_drag_win);
                    win_info_changed(g_drag_win);
                }
                if (g_resizing && g_resize_win != NULL && g_resize_win->used) {
                    if (g_resize_win->type == DESK_WIN_TYPE_WIDGET) {
                        damage_win(g_resize_win);
                        damage_widget_bar(g_resize_win);
                    }
                    win_send_configure(g_resize_win);
                    win_info_changed(g_resize_win);
                }
                bool had_motion = (g_dragging || g_resizing);
                g_wm_button_down = false;
                g_dragging = false;
                g_drag_win = NULL;
                g_drag_dirty = false;
                g_drag_drawn_valid = false;
                g_drag_from_max = false;
                g_resizing = false;
                g_resize_win = NULL;
                g_resize_edges = 0;
                if (had_motion) {
                    /* Restore full live backdrop blur on resting frame */
                    for (int bi = 0; bi < MAX_WINDOWS; bi++) {
                        win_t* bw = &g_srv.wins[bi];
                        if (bw->used && bw->mapped && bw->backdrop_style != DESK_BACKDROP_NONE)
                            damage_win(bw);
                    }
                }
                pointer_update_hover(false, g_ptr_x, g_ptr_y, 0, 0);
            } else if (g_lock_win != NULL || g_grab_win != NULL) {
                pointer_send_button(current_route_target(), bit);
                if (g_buttons == 0)
                    g_grab_dismiss_swallow = false;
            } else if (g_grab_dismiss_swallow) {
                /* The press was consumed to dismiss a grabbed popup; swallow the
                 * matching release so it never leaks into HomeScreen or an app below. */
                if (g_buttons == 0) {
                    g_grab_dismiss_swallow = false;
                    pointer_update_hover(false, g_ptr_x, g_ptr_y, 0, 0);
                }
            } else if (g_btn_grab_win != NULL && g_btn_grab_win->used && g_btn_grab_win->mapped) {
                win_t* grabbed = g_btn_grab_win;
                pointer_send_button(grabbed, bit);
                if (g_buttons == 0) {
                    g_btn_grab_win = NULL;
                    pointer_update_hover(false, g_ptr_x, g_ptr_y, 0, 0);
                }
            } else {
                g_btn_grab_win = NULL;
                win_t* target = pointer_target_at(g_ptr_x, g_ptr_y);
                if (g_ptr_win != target) {
                    if (g_ptr_win != NULL) pointer_send_leave(g_ptr_win);
                    g_ptr_win = target;
                    if (target != NULL) pointer_send_enter(target);
                }
                pointer_send_button(target, bit);
            }
        }
}

void handle_pointer_event(const desk_in_pointer_t* m) {
    if (m == NULL) return;

    if (m->wheel_v != 0) {
        int32_t value = m->wheel_v;
        if ((g_mods & DESK_MOD_ALT) != 0 &&
                gesture_has_grab(DESK_GESTURE_APP_FEED, 1u)) {
            emit_gesture_phased(DESK_GESTURE_APP_FEED, DESK_GESTURE_PHASE_DISCRETE,
                    g_ptr_x, g_ptr_y, 0, (value > 0) ? -120 : 120, 1000, 0, 1u, NULL);
            return;
        }
        pointer_send_axis(current_route_target(), DESK_AXIS_VERTICAL, value);
        return;
    }
    if (m->wheel_h != 0) {
        pointer_send_axis(current_route_target(), DESK_AXIS_HORIZONTAL, m->wheel_h);
        return;
    }

    int32_t oldx = g_ptr_x, oldy = g_ptr_y;
    int32_t relx = 0, rely = 0;
    bool moved = false;

    if (m->is_abs) {
        int32_t phys_w = (g_phys_w > 0) ? g_phys_w : g_w;
        int32_t phys_h = (g_phys_h > 0) ? g_phys_h : g_h;
        int32_t px = ((int32_t)m->x) * phys_w / 32768;
        int32_t py = ((int32_t)m->y) * phys_h / 32768;
        int32_t nx = px, ny = py;
        desk_rotate_point_phys_to_logical(g_rotation, phys_w, phys_h, px, py, &nx, &ny);
        nx = i_clamp(nx, 0, g_w - 1);
        ny = i_clamp(ny, 0, g_h - 1);
        if (g_lock_win != NULL) {
            nx = i_clamp(nx, g_lock_win->x, g_lock_win->x + g_lock_win->w - 1);
            ny = i_clamp(ny, g_lock_win->y, g_lock_win->y + g_lock_win->h - 1);
        }
        if (nx != g_ptr_x || ny != g_ptr_y) {
            relx = nx - g_ptr_x;
            rely = ny - g_ptr_y;
            g_ptr_x = nx;
            g_ptr_y = ny;
            moved = true;
        }
    } else {
        int32_t dx = m->x, dy = m->y;
        if (dx != 0 || dy != 0) {
            int32_t nx = i_clamp(g_ptr_x + dx, 0, g_w - 1);
            int32_t ny = i_clamp(g_ptr_y + dy, 0, g_h - 1);
            if (g_lock_win != NULL) {
                nx = i_clamp(nx, g_lock_win->x, g_lock_win->x + g_lock_win->w - 1);
                ny = i_clamp(ny, g_lock_win->y, g_lock_win->y + g_lock_win->h - 1);
            }
            relx = nx - g_ptr_x;
            rely = ny - g_ptr_y;
            g_ptr_x = nx;
            g_ptr_y = ny;
            moved = true;
        }
    }

    if (moved)
        handle_pointer_moved(oldx, oldy, relx, rely);

    if ((m->state == DESK_IN_PTR_DOWN || m->state == DESK_IN_PTR_UP) && m->button != 0u) {
        handle_pointer_button(m->button, m->state == DESK_IN_PTR_DOWN);
    }
}

void handle_pointer_motion_logical(int32_t x, int32_t y, int32_t relx, int32_t rely) {
    int32_t oldx = g_ptr_x, oldy = g_ptr_y;
    int32_t nx = i_clamp(x, 0, g_w - 1);
    int32_t ny = i_clamp(y, 0, g_h - 1);
    if (g_lock_win != NULL) {
        nx = i_clamp(nx, g_lock_win->x, g_lock_win->x + g_lock_win->w - 1);
        ny = i_clamp(ny, g_lock_win->y, g_lock_win->y + g_lock_win->h - 1);
    }
    if (nx != g_ptr_x || ny != g_ptr_y || (g_lock_win != NULL && (relx != 0 || rely != 0))) {
        if (g_lock_win == NULL) {
            relx = nx - g_ptr_x;
            rely = ny - g_ptr_y;
        }
        g_ptr_x = nx;
        g_ptr_y = ny;
        g_last_activity_us = perf_now_us();
        handle_pointer_moved(oldx, oldy, relx, rely);
    }
}

void handle_pointer_button_logical(int32_t x, int32_t y, uint32_t bit, bool down) {
    if (bit == 0)
        return;
    handle_pointer_motion_logical(x, y, x - g_ptr_x, y - g_ptr_y);
    g_last_activity_us = perf_now_us();
    handle_pointer_button(bit, down);
}

/* ---- input: keyboard ------------------------------------------------------- */

static uint8_t hid_to_ascii(uint32_t hid, bool shift, bool caps) {
    if (hid >= DESK_KEY_A && hid <= DESK_KEY_Z) {
        char base = (char)('a' + (hid - DESK_KEY_A));
        return (uint8_t)((shift ^ caps) ? (base - 'a' + 'A') : base);
    }
    if (hid >= DESK_KEY_1 && hid <= DESK_KEY_9) {
        static const char unsh[9] = "123456789";
        static const char sh[9]   = "!@#$%^&*(";
        return (uint8_t)(shift ? sh[hid - DESK_KEY_1] : unsh[hid - DESK_KEY_1]);
    }
    switch (hid) {
    case DESK_KEY_0:          return (uint8_t)(shift ? ')' : '0');
    case DESK_KEY_SPACE:      return ' ';
    case DESK_KEY_MINUS:      return (uint8_t)(shift ? '_' : '-');
    case DESK_KEY_EQUAL:      return (uint8_t)(shift ? '+' : '=');
    case DESK_KEY_LEFTBRACE:  return (uint8_t)(shift ? '{' : '[');
    case DESK_KEY_RIGHTBRACE: return (uint8_t)(shift ? '}' : ']');
    case DESK_KEY_BACKSLASH:  return (uint8_t)(shift ? '|' : '\\');
    case 0x32:                return (uint8_t)(shift ? '~' : '#');
    case DESK_KEY_SEMICOLON:  return (uint8_t)(shift ? ':' : ';');
    case DESK_KEY_APOSTROPHE: return (uint8_t)(shift ? '"' : '\'');
    case DESK_KEY_GRAVE:      return (uint8_t)(shift ? '~' : '`');
    case DESK_KEY_COMMA:      return (uint8_t)(shift ? '<' : ',');
    case DESK_KEY_DOT:        return (uint8_t)(shift ? '>' : '.');
    case DESK_KEY_SLASH:      return (uint8_t)(shift ? '?' : '/');
    case DESK_KEY_KP_SLASH:   return '/';
    case DESK_KEY_KP_STAR:    return '*';
    case DESK_KEY_KP_MINUS:   return '-';
    case DESK_KEY_KP_PLUS:    return '+';
    case DESK_KEY_KP_1:       return '1';
    case DESK_KEY_KP_2:       return '2';
    case DESK_KEY_KP_3:       return '3';
    case DESK_KEY_KP_4:       return '4';
    case DESK_KEY_KP_5:       return '5';
    case DESK_KEY_KP_6:       return '6';
    case DESK_KEY_KP_7:       return '7';
    case DESK_KEY_KP_8:       return '8';
    case DESK_KEY_KP_9:       return '9';
    case DESK_KEY_KP_0:       return '0';
    case DESK_KEY_KP_DOT:     return '.';
    default:                  return 0;
    }
}

/* Independent left/right modifier bitmap (bits 0..7 = HID 0xE0..0xE7) so
 * releasing Left Shift while Right Shift is held keeps DESK_MOD_SHIFT set. */
static uint8_t g_mod_keys = 0;

void handle_hid_key_event(uint32_t hid, bool pressed, bool repeat) {
    if (hid == 0)
        return;

    bool is_mod = false;
    if (hid >= DESK_KEY_LEFTCTRL && hid <= DESK_KEY_RIGHTMETA) {
        uint8_t bit = (uint8_t)(1u << (hid - DESK_KEY_LEFTCTRL));
        if (pressed) g_mod_keys |= bit;
        else g_mod_keys &= (uint8_t)~bit;
        uint32_t m = g_mods & DESK_MOD_CAPS;
        if (g_mod_keys & 0x11u) m |= DESK_MOD_CTRL;
        if (g_mod_keys & 0x22u) m |= DESK_MOD_SHIFT;
        if (g_mod_keys & 0x44u) m |= DESK_MOD_ALT;
        if (g_mod_keys & 0x88u) m |= DESK_MOD_META;
        g_mods = m;
        is_mod = true;
    } else if (hid == DESK_KEY_CAPSLOCK) {
        if (pressed && !repeat)
            g_mods ^= DESK_MOD_CAPS;
    }

    /* Physical key arrival from /dev/hid*, /dev/bt0, or /dev/keyb*: mark
     * external hardware keyboard as actively in use so the Shell can
     * auto-dismiss the on-screen soft keyboard. */
    if (pressed && !g_hw_keyboard_active) {
        g_hw_keyboard_active = true;
        ime_push_text_input_state();
    }

    /* v1.0 global hotkey grabs (Shell) intercept before focused window. */
    uint32_t match_mods = g_mods & (DESK_MOD_SHIFT | DESK_MOD_CTRL | DESK_MOD_ALT | DESK_MOD_META);
    for (int i = 0; i < DESK_MAX_KEY_GRABS; i++) {
        key_grab_t* g = &g_key_grabs[i];
        if (!g->used || g->conn == NULL || !g->conn->used)
            continue;
        if (g->keycode == hid && g->modifiers == match_mods) {
            desk_evt_global_key_t gev;
            memset(&gev, 0, sizeof(gev));
            gev.grab_id = g->grab_id;
            gev.keycode = hid;
            gev.modifiers = g_mods;
            gev.pressed = pressed ? 1u : 0u;
            conn_push_event(g->conn, DESK_EVT_GLOBAL_KEY, &gev, sizeof(gev),
                    DESK_EVT_FLAG_PHYSICAL);
            return;
        }
    }

    win_t* f = g_focus_win;
    if (f == NULL || !f->used)
        return;

    uint8_t ch = 0;
    if (!is_mod && (g_mods & (DESK_MOD_CTRL | DESK_MOD_ALT | DESK_MOD_META)) == 0) {
        ch = hid_to_ascii(hid, (g_mods & DESK_MOD_SHIFT) != 0,
                (g_mods & DESK_MOD_CAPS) != 0);
    }

    /* v1.3 active IME capture: route non-modifier, non-shortcut physical keys
     * to the IME/Shell connection before the focused window sees them. Secure
     * password fields always bypass IME capture (matches macOS/Windows). */
    if (g_ime_active && !is_mod &&
            g_ime_purpose != DESK_INPUT_PURPOSE_PASSWORD &&
            (g_mods & (DESK_MOD_CTRL | DESK_MOD_ALT | DESK_MOD_META)) == 0) {
        conn_t* ime = find_ime_conn();
        if (ime != NULL) {
            desk_evt_ime_key_t iev;
            memset(&iev, 0, sizeof(iev));
            iev.win_id = f->id;
            iev.keycode = hid;
            iev.modifiers = g_mods;
            iev.pressed = pressed ? 1u : 0u;
            iev.ascii = (uint32_t)ch;
            conn_push_event(ime, DESK_EVT_IME_KEY, &iev, sizeof(iev),
                    DESK_EVT_FLAG_PHYSICAL);
            return;
        }
    }

    desk_evt_key_t ev;
    memset(&ev, 0, sizeof(ev));
    ev.win_id = f->id;
    ev.keycode = hid;
    ev.modifiers = g_mods;
    ev.repeat = repeat ? 1u : 0u;
    conn_push_event(f->conn, pressed ? DESK_EVT_KEY_PRESS : DESK_EVT_KEY_RELEASE,
            &ev, sizeof(ev), DESK_EVT_FLAG_PHYSICAL);

    if (pressed && ch != 0) {
        desk_evt_text_input_t te;
        memset(&te, 0, sizeof(te));
        te.win_id = f->id;
        te.len = 1;
        te.text[0] = (char)ch;
        conn_push_event(f->conn, DESK_EVT_TEXT_INPUT, &te, sizeof(te),
                DESK_EVT_FLAG_PHYSICAL);
    }
}

/* ---- input: multi-touch & gestures (v1.3 phased) --------------------------- */

static void touch_cancel_all_for_grab(void) {
    for (int slot = 0; slot < DESK_TOUCH_MAX; slot++) {
        touch_slot_t* s = &g_touch_slots[slot];
        if (!s->active || s->claimed_by_grab)
            continue;
        s->claimed_by_grab = true;
        if (s->target != NULL && s->target->used && s->target->conn != NULL) {
            if (((s->target->flags & DESK_WIN_FLAG_TOUCH_NATIVE) != 0) ||
                ((s->target->conn->conn_flags & DESK_CONN_FLAG_WANT_TOUCH) != 0)) {
                desk_evt_touch_t ev;
                memset(&ev, 0, sizeof(ev));
                ev.win_id = s->target->id;
                ev.slot = slot;
                ev.id = s->id;
                ev.x = s->x;
                ev.y = s->y;
                conn_push_event(s->target->conn, DESK_EVT_TOUCH_CANCEL,
                        &ev, sizeof(ev), DESK_EVT_FLAG_PHYSICAL);
            } else if (g_touch_primary_slot == slot) {
                desk_in_pointer_t m;
                memset(&m, 0, sizeof(m));
                m.is_abs = true;
                m.x = (g_w > 0) ? (int32_t)(((int64_t)s->x * 32768) / g_w) : 0;
                m.y = (g_h > 0) ? (int32_t)(((int64_t)s->y * 32768) / g_h) : 0;
                m.state = DESK_IN_PTR_UP;
                m.button = DESK_BTN_LEFT;
                handle_pointer_event(&m);
            }
        }
    }
}

bool emit_gesture_phased(uint32_t kind, uint32_t phase, int32_t x, int32_t y,
        int32_t dx, int32_t dy, int32_t scale, int32_t rotation,
        uint32_t fingers, win_t* fallback_win) {
    for (int i = 0; i < DESK_MAX_GESTURE_GRABS; i++) {
        gesture_grab_t* g = &g_gesture_grabs[i];
        if (!g->used || g->conn == NULL || !g->conn->used)
            continue;
        if (g->kind == kind && (g->fingers == 0 || g->fingers == fingers)) {
            if (phase == DESK_GESTURE_PHASE_BEGIN || phase == DESK_GESTURE_PHASE_DISCRETE)
                touch_cancel_all_for_grab();
            desk_evt_gesture_t ev;
            memset(&ev, 0, sizeof(ev));
            ev.win_id = 0;
            ev.kind = kind;
            ev.x = x;
            ev.y = y;
            ev.dx = dx;
            ev.dy = dy;
            ev.scale = scale;
            ev.rotation = rotation;
            ev.fingers = fingers;
            ev.reserved = conn_can2(g->conn, DESK_CAP2_GESTURE_PHASES)
                    ? DESK_GESTURE_META(phase, g->grab_id)
                    : g->grab_id;
            conn_push_event(g->conn, DESK_EVT_GESTURE, &ev, sizeof(ev),
                    DESK_EVT_FLAG_PHYSICAL);
            return true;
        }
    }
    if (fallback_win != NULL && fallback_win->used && fallback_win->conn != NULL) {
        desk_evt_gesture_t ev;
        memset(&ev, 0, sizeof(ev));
        ev.win_id = fallback_win->id;
        ev.kind = kind;
        ev.x = x;
        ev.y = y;
        ev.dx = dx;
        ev.dy = dy;
        ev.scale = scale;
        ev.rotation = rotation;
        ev.fingers = fingers;
        ev.reserved = conn_can2(fallback_win->conn, DESK_CAP2_GESTURE_PHASES)
                ? DESK_GESTURE_META(phase, 0u)
                : 0u;
        conn_push_event(fallback_win->conn, DESK_EVT_GESTURE, &ev, sizeof(ev),
                DESK_EVT_FLAG_PHYSICAL);
    }
    return false;
}

static bool win_wants_raw_touch(const win_t* w) {
    if (w == NULL || !w->used || w->conn == NULL)
        return false;
    return ((w->flags & DESK_WIN_FLAG_TOUCH_NATIVE) != 0) ||
           ((w->conn->conn_flags & DESK_CONN_FLAG_WANT_TOUCH) != 0);
}

void auto_feed_clear(void) {
    g_auto_feed_armed = false;
    g_auto_feed_is_touch = false;
    g_auto_feed_touch_slot = -1;
    g_auto_feed_win = NULL;
}

static int count_active_touch_slots(void) {
    int n = 0;
    for (int k = 0; k < DESK_TOUCH_MAX; k++) {
        if (g_touch_slots[k].active)
            n++;
    }
    return n;
}

bool gesture_has_grab(uint32_t kind, uint32_t fingers) {
    for (int i = 0; i < DESK_MAX_GESTURE_GRABS; i++) {
        gesture_grab_t* g = &g_gesture_grabs[i];
        if (!g->used || g->conn == NULL || !g->conn->used)
            continue;
        if (g->kind == kind && (g->fingers == 0 || g->fingers == fingers))
            return true;
    }
    return false;
}

void gesture_handoff_cancel(bool emit_cancel) {
    auto_feed_clear();
    if (!g_handoff_active)
        return;
    uint32_t kind = g_handoff_kind;
    g_handoff_active = false;
    g_handoff_kind = 0;
    g_handoff_is_touch = false;
    g_handoff_touch_slot = -1;
    if (emit_cancel && kind != 0) {
        emit_gesture_phased(kind, DESK_GESTURE_PHASE_CANCEL,
                g_ptr_x, g_ptr_y, 0, 0, 1000, 0, 1u, NULL);
    }
}

int32_t gesture_handoff_begin(win_t* w, uint32_t kind,
        int32_t local_start_x, int32_t local_start_y) {
    if (w == NULL || !w->used || !w->mapped || kind == 0)
        return DESK_ERR_INVAL;
    if (w->type != DESK_WIN_TYPE_NORMAL)
        return DESK_ERR_INVAL;
    if (!gesture_has_grab(kind, 1u))
        return DESK_ERR_NOSUCH;
    if (g_handoff_active)
        return DESK_ERR_BUSY;

    /* Raw multi-touch handoff (real touchscreen with WANT_TOUCH / TOUCH_NATIVE). */
    if (g_touch_primary_slot >= 0 && g_touch_primary_slot < DESK_TOUCH_MAX) {
        touch_slot_t* s = &g_touch_slots[g_touch_primary_slot];
        if (s->active && !s->claimed_by_grab && s->target == w && win_wants_raw_touch(w)) {
            g_handoff_active = true;
            g_handoff_kind = kind;
            g_handoff_is_touch = true;
            g_handoff_touch_slot = g_touch_primary_slot;
            g_handoff_start_x = w->x + local_start_x;
            g_handoff_start_y = w->y + local_start_y;
            emit_gesture_phased(kind, DESK_GESTURE_PHASE_BEGIN,
                    s->x, s->y, s->x - g_handoff_start_x, s->y - g_handoff_start_y,
                    1000, 0, 1u, NULL);
            return DESK_OK;
        }
    }

    /* Pointer handoff (mouse, QEMU virtio-tablet, or touch-synthesized pointer). */
    if ((g_buttons & DESK_BTN_LEFT) != 0 && (g_btn_grab_win == w || g_ptr_win == w)) {
        g_handoff_active = true;
        g_handoff_kind = kind;
        g_handoff_is_touch = false;
        g_handoff_touch_slot = -1;
        g_handoff_start_x = w->x + local_start_x;
        g_handoff_start_y = w->y + local_start_y;
        if (g_btn_grab_win == w)
            g_btn_grab_win = NULL;
        if (g_ptr_win == w) {
            pointer_send_leave(w);
            g_ptr_win = NULL;
        }
        emit_gesture_phased(kind, DESK_GESTURE_PHASE_BEGIN,
                g_ptr_x, g_ptr_y, g_ptr_x - g_handoff_start_x, g_ptr_y - g_handoff_start_y,
                1000, 0, 1u, NULL);
        return DESK_OK;
    }

    return DESK_ERR_BUSY;
}

static void touch_send_raw(win_t* w, uint16_t type, int32_t slot, int32_t id,
        int32_t x, int32_t y, uint32_t pressure) {
    if (w == NULL || !w->used || (!w->mapped && type != DESK_EVT_TOUCH_CANCEL) || w->conn == NULL)
        return;
    desk_evt_touch_t ev;
    memset(&ev, 0, sizeof(ev));
    ev.win_id = w->id;
    ev.slot = slot;
    ev.id = id;
    ev.x = x;
    ev.y = y;
    ev.pressure = pressure;
    conn_push_event(w->conn, type, &ev, sizeof(ev), DESK_EVT_FLAG_PHYSICAL);
}

static void touch_synth_pointer(int32_t x, int32_t y, uint8_t state) {
    desk_in_pointer_t m;
    memset(&m, 0, sizeof(m));
    m.is_abs = true;
    int32_t px = x, py = y;
    int32_t phys_w = (g_phys_w > 0) ? g_phys_w : g_w;
    int32_t phys_h = (g_phys_h > 0) ? g_phys_h : g_h;
    switch (g_rotation) {
    case DESK_ROTATE_90:  px = phys_w - 1 - y; py = x; break;
    case DESK_ROTATE_180: px = phys_w - 1 - x; py = phys_h - 1 - y; break;
    case DESK_ROTATE_270: px = y; py = phys_h - 1 - x; break;
    default: break;
    }
    m.x = (phys_w > 0) ? (int32_t)(((int64_t)px * 32768) / phys_w) : 0;
    m.y = (phys_h > 0) ? (int32_t)(((int64_t)py * 32768) / phys_h) : 0;
    m.state = state;
    m.button = (state == DESK_IN_PTR_MOVE) ? 0u : DESK_BTN_LEFT;
    handle_pointer_event(&m);
}

/* Touch-native windows receive raw touch and no synthetic pointer, but the
 * cursor glyph should still track the finger so the user can see where touch
 * lands (otherwise the cursor appears frozen while only titlebar drags move
 * it). Move the pointer position and hover window WITHOUT dispatching motion
 * or button events: the app already gets the raw touch stream, so injecting
 * mouse events too would double-drive it. */
static void touch_follow_cursor(int32_t x, int32_t y) {
    int32_t oldx = g_ptr_x, oldy = g_ptr_y;
    if (x == oldx && y == oldy)
        return;
    g_ptr_x = x;
    g_ptr_y = y;
    pointer_update_hover(false, oldx, oldy, 0, 0);
    damage_cursor(oldx, oldy);
    damage_cursor(x, y);
}

void handle_touch_frame(const desk_in_touch_frame_t* frame) {
    if (frame == NULL || g_w <= 0 || g_h <= 0)
        return;
    uint32_t xmax = frame->x_max > 0 ? frame->x_max : 32768u;
    uint32_t ymax = frame->y_max > 0 ? frame->y_max : 32768u;
    int count = frame->contact_count;
    if (count > DESK_TOUCH_MAX)
        count = DESK_TOUCH_MAX;

    bool seen[DESK_TOUCH_MAX];
    memset(seen, 0, sizeof(seen));
    uint64_t now = desk_os_time_ms();
    int32_t phys_w = (g_phys_w > 0) ? g_phys_w : g_w;
    int32_t phys_h = (g_phys_h > 0) ? g_phys_h : g_h;
    desk_gesture_out_t gouts[4];

    for (int i = 0; i < count; i++) {
        const desk_in_touch_contact_t* c = &frame->contacts[i];
        int slot = (int)(c->id % DESK_TOUCH_MAX);
        int32_t px = i_clamp((int32_t)(((uint64_t)c->x * (uint64_t)phys_w) / xmax), 0, phys_w - 1);
        int32_t py = i_clamp((int32_t)(((uint64_t)c->y * (uint64_t)phys_h) / ymax), 0, phys_h - 1);
        int32_t sx = px, sy = py;
        desk_rotate_point_phys_to_logical(g_rotation, phys_w, phys_h, px, py, &sx, &sy);
        sx = i_clamp(sx, 0, g_w - 1);
        sy = i_clamp(sy, 0, g_h - 1);
        touch_slot_t* s = &g_touch_slots[slot];

        if (c->tip != 0) {
            seen[slot] = true;
            if (!s->active) {
                win_t* target = (g_lock_win != NULL && g_lock_win->used && g_lock_win->mapped) ? g_lock_win :
                        (g_grab_win != NULL && g_grab_win->used && g_grab_win->mapped) ? g_grab_win :
                        pointer_target_at(sx, sy);
                s->active = true;
                s->claimed_by_grab = false;
                s->id = (int32_t)c->id;
                s->x = sx;
                s->y = sy;
                s->start_x = sx;
                s->start_y = sy;
                s->target = target;
                s->down_ms = now;
                if (g_touch_primary_slot < 0)
                    g_touch_primary_slot = slot;
                if (count_active_touch_slots() > 1)
                    auto_feed_clear();
                uint32_t ng = desk_gesture_rec_feed(&g_gesture_rec, slot, s->id, 1u,
                        sx, sy, now, g_w, g_h, g_scale, gouts, 4);
                for (uint32_t g = 0; g < ng; g++) {
                    emit_gesture_phased(gouts[g].kind, gouts[g].phase,
                            gouts[g].x, gouts[g].y, gouts[g].dx, gouts[g].dy,
                            gouts[g].scale, gouts[g].rotation, gouts[g].fingers, target);
                }
                if (!s->claimed_by_grab) {
                    if (win_wants_raw_touch(target)) {
                        bool is_outside_grab = (target == g_grab_win &&
                                (sx < target->x || sy < target->y ||
                                 sx >= target->x + target->w || sy >= target->y + target->h));
                        if (!is_outside_grab) {
                            if (target->type == DESK_WIN_TYPE_DESKTOP)
                                set_focus(NULL);
                            else if ((target->flags & DESK_WIN_FLAG_NO_FOCUS) == 0)
                                set_focus(target);
                            win_raise(target);
                        }
                        touch_send_raw(target, DESK_EVT_TOUCH_DOWN, slot, s->id,
                                sx, sy, DESK_PRESSURE_MAX);
                        if (g_touch_primary_slot == slot)
                            touch_follow_cursor(sx, sy);
                        if (count_active_touch_slots() == 1 &&
                                g_touch_primary_slot == slot &&
                                target->type == DESK_WIN_TYPE_NORMAL &&
                                !win_manages_gesture_handoff(target) &&
                                gesture_has_grab(DESK_GESTURE_APP_FEED, 1u) &&
                                !desk_auto_feed_in_edge_zone(sy, g_h, g_scale)) {
                            g_auto_feed_armed = true;
                            g_auto_feed_is_touch = true;
                            g_auto_feed_touch_slot = slot;
                            g_auto_feed_win = target;
                            g_auto_feed_start_x = sx;
                            g_auto_feed_start_y = sy;
                        }
                    } else if (g_touch_primary_slot == slot) {
                        touch_synth_pointer(sx, sy, DESK_IN_PTR_DOWN);
                    }
                }
            } else if (sx != s->x || sy != s->y) {
                s->x = sx;
                s->y = sy;
                if (g_handoff_active && g_handoff_is_touch && slot == g_handoff_touch_slot) {
                    emit_gesture_phased(g_handoff_kind, DESK_GESTURE_PHASE_UPDATE,
                            sx, sy, sx - g_handoff_start_x, sy - g_handoff_start_y,
                            1000, 0, 1u, NULL);
                    continue;
                }
                uint32_t ng = desk_gesture_rec_feed(&g_gesture_rec, slot, s->id, 2u,
                        sx, sy, now, g_w, g_h, g_scale, gouts, 4);
                for (uint32_t g = 0; g < ng; g++) {
                    emit_gesture_phased(gouts[g].kind, gouts[g].phase,
                            gouts[g].x, gouts[g].y, gouts[g].dx, gouts[g].dy,
                            gouts[g].scale, gouts[g].rotation, gouts[g].fingers, s->target);
                }
                if (g_auto_feed_armed && g_auto_feed_is_touch && slot == g_auto_feed_touch_slot) {
                    if (s->claimed_by_grab || count_active_touch_slots() != 1 ||
                            g_auto_feed_win == NULL || !g_auto_feed_win->used || !g_auto_feed_win->mapped ||
                            g_auto_feed_win != s->target ||
                            !gesture_has_grab(DESK_GESTURE_APP_FEED, 1u)) {
                        auto_feed_clear();
                    } else {
                        desk_auto_feed_decision_t dec = desk_auto_feed_eval(
                                sx - g_auto_feed_start_x,
                                sy - g_auto_feed_start_y,
                                g_scale);
                        if (dec == DESK_AUTO_FEED_DISARM) {
                            auto_feed_clear();
                        } else if (dec == DESK_AUTO_FEED_TRIGGER) {
                            win_t* aw = g_auto_feed_win;
                            int32_t lsx = g_auto_feed_start_x - aw->x;
                            int32_t lsy = g_auto_feed_start_y - aw->y;
                            auto_feed_clear();
                            if (gesture_handoff_begin(aw, DESK_GESTURE_APP_FEED, lsx, lsy) == DESK_OK) {
                                desk_gesture_rec_feed(&g_gesture_rec, slot, s->id, 3u,
                                        sx, sy, now, g_w, g_h, g_scale, gouts, 4);
                                continue;
                            }
                        }
                    }
                }
                if (!s->claimed_by_grab) {
                    if (g_dragging && g_touch_primary_slot == slot) {
                        touch_synth_pointer(sx, sy, DESK_IN_PTR_MOVE);
                    } else if (win_wants_raw_touch(s->target)) {
                        touch_send_raw(s->target, DESK_EVT_TOUCH_MOTION, slot, s->id,
                                sx, sy, DESK_PRESSURE_MAX);
                        if (g_touch_primary_slot == slot)
                            touch_follow_cursor(sx, sy);
                    } else if (g_touch_primary_slot == slot) {
                        touch_synth_pointer(sx, sy, DESK_IN_PTR_MOVE);
                    }
                }
            }
        }
    }

    /* Lift any previously active slots absent (or tip==0) in this frame. */
    for (int slot = 0; slot < DESK_TOUCH_MAX; slot++) {
        touch_slot_t* s = &g_touch_slots[slot];
        if (!s->active || seen[slot])
            continue;
        if (g_auto_feed_armed && g_auto_feed_is_touch && slot == g_auto_feed_touch_slot)
            auto_feed_clear();
        bool ended_handoff = false;
        if (g_handoff_active && g_handoff_is_touch && slot == g_handoff_touch_slot) {
            uint32_t kind = g_handoff_kind;
            int32_t dx = s->x - g_handoff_start_x;
            int32_t dy = s->y - g_handoff_start_y;
            g_handoff_active = false;
            g_handoff_kind = 0;
            g_handoff_is_touch = false;
            g_handoff_touch_slot = -1;
            emit_gesture_phased(kind, DESK_GESTURE_PHASE_END,
                    s->x, s->y, dx, dy, 1000, 0, 1u, NULL);
            s->claimed_by_grab = true;
            ended_handoff = true;
        }
        if (ended_handoff) {
            desk_gesture_rec_feed(&g_gesture_rec, slot, s->id, 3u,
                    s->x, s->y, now, g_w, g_h, g_scale, gouts, 4);
        } else {
            uint32_t ng = desk_gesture_rec_feed(&g_gesture_rec, slot, s->id, 0u,
                    s->x, s->y, now, g_w, g_h, g_scale, gouts, 4);
            for (uint32_t g = 0; g < ng; g++) {
                emit_gesture_phased(gouts[g].kind, gouts[g].phase,
                        gouts[g].x, gouts[g].y, gouts[g].dx, gouts[g].dy,
                        gouts[g].scale, gouts[g].rotation, gouts[g].fingers, s->target);
            }
        }

        if (!s->claimed_by_grab) {
            if (g_dragging && g_touch_primary_slot == slot) {
                touch_synth_pointer(s->x, s->y, DESK_IN_PTR_UP);
            } else if (win_wants_raw_touch(s->target)) {
                touch_send_raw(s->target, DESK_EVT_TOUCH_UP, slot, s->id, s->x, s->y, 0);
                if (g_touch_primary_slot == slot)
                    touch_follow_cursor(s->x, s->y);
            } else if (g_touch_primary_slot == slot) {
                touch_synth_pointer(s->x, s->y, DESK_IN_PTR_UP);
            }
        }
        s->active = false;
        s->claimed_by_grab = false;
        s->target = NULL;
        if (g_touch_primary_slot == slot) {
            g_touch_primary_slot = -1;
            for (int k = 0; k < DESK_TOUCH_MAX; k++) {
                if (g_touch_slots[k].active) {
                    g_touch_primary_slot = k;
                    break;
                }
            }
        }
    }
}

