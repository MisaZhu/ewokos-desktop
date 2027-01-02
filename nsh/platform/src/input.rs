//! Pixel-accurate hit-testing, hover/press/focus state tracking, scrolling,
//! and keyboard / `<TextInput>` handling for [`ViewTree`].

use std::time::{Duration, Instant};

use nsh_core::{
    ContextMenuEvent, EventKind, EventPayload, KeyEvent, MouseButton, MouseEvent, NodeId,
    PasteBehavior, PasteEvent, PayloadValue, Point, PointerEvents, PointerType, Points, PressEvent,
    ROOT_ID, TouchEvent, TouchPhase, TouchPoint, ViewKind, WheelDelta, WheelEvent,
    element::SharedString,
    input::MouseDownTracker,
    keymap::{Key as KeymapKey, KeyFocus, KeyMatch, Keystroke, Modifiers},
    platform::InputModality,
    tailwind::state as tw_state,
};
use nsh_engine::EngineControl;

use crate::{
    nsp::{KeyAction, PointerAction, WireModifiers},
    tree::{ViewNode, ViewTree},
};

/// Protocol unit for one full mouse wheel detent (`DESK_AXIS_UNIT` in `desk/input.h`).
pub const DESK_AXIS_UNIT: f32 = 120.0;

/// Canonical scale-independent scroll step per full wheel detent in logical points
/// (~3 lines of body text / ~1.3 list rows, matching macOS desktop scroll cadence).
pub const WHEEL_STEP_LOGICAL_PT: f32 = 54.0;

/// Converts a protocol `DESK_EVT_POINTER_AXIS` value (in 1/120th-detent units)
/// into surface physical pixels for the active HiDPI `ui_scale`.
///
/// Guarantees every display resolution and scale (`1.0x`, `1.5x`, `2.0x`, `3.0x`)
/// scrolls the exact same number of logical points per wheel detent.
pub fn wheel_axis_to_px(axis_value: i32, ui_scale: f32) -> i32 {
    if axis_value == 0 {
        return 0;
    }
    let scale = if ui_scale.is_finite() && ui_scale > 0.0 {
        ui_scale.clamp(0.5, 4.0)
    } else {
        1.0
    };
    let px = (axis_value as f32 / DESK_AXIS_UNIT) * WHEEL_STEP_LOGICAL_PT * scale;
    let rounded = px.round() as i32;
    if rounded == 0 {
        axis_value.signum()
    } else {
        rounded
    }
}

/// Target frame cadence for smooth wheel interpolation and drag inertia (~60 Hz).
const SCROLL_ANIM_FRAME: Duration = Duration::from_millis(16);
/// Exponential ease-out time constant for smooth wheel scrolling (seconds).
const WHEEL_EASE_TAU_S: f32 = 0.055;
/// Immediate first-frame fraction applied on wheel arrival so latency feels 0ms.
const WHEEL_INITIAL_STEP_FRAC: f32 = 0.28;
/// Exponential deceleration time constant for drag/touch inertial fling (seconds).
const MOMENTUM_DECAY_TAU_S: f32 = 0.28;
/// Minimum release velocity (logical pt/s) required to launch inertial coasting.
const MOMENTUM_MIN_START_PT_S: f32 = 180.0;
/// Stop velocity threshold (logical pt/s) for inertial coasting.
const MOMENTUM_STOP_PT_S: f32 = 18.0;
/// Maximum clamped fling velocity (logical pt/s) for predictable control.
const MOMENTUM_MAX_VEL_PT_S: f32 = 3200.0;
/// Maximum idle gap (ms) before finger/pointer release still counts as a fling.
const MOMENTUM_STALE_MS: u128 = 85;

/// Active scroll animation driven by `InputController::tick_scroll`.
#[derive(Debug, Clone, Copy)]
enum ScrollAnim {
    /// Smoothly easing a `<Scroll>` node toward `target` (surface physical px).
    Wheel {
        root: NodeId,
        node: NodeId,
        horizontal: bool,
        target: f32,
        last_tick: Instant,
    },
    /// Inertial momentum coasting after a pointer/touch drag flick.
    /// Velocity is stored in **logical pt/s** so fling distance is invariant
    /// across `1.0x`, `1.5x`, `2.0x`, and `3.0x` displays.
    Momentum {
        root: NodeId,
        node: NodeId,
        horizontal: bool,
        vel_pt_s: f32,
        last_tick: Instant,
    },
}

/// Discrete touch contact transitions delivered by `deskd` v1.3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchAction {
    /// Finger touched the screen.
    Down,
    /// Finger moved while in contact.
    Move,
    /// Finger lifted cleanly.
    Up,
    /// System gesture grab cancelled the contact.
    Cancel,
}

/// Pending request to relinquish an active unconsumed vertical drag (e.g.
/// nested-scroll boundary overscroll or non-scrollable area swipe) to the
/// compositor shell's vertical app switcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GestureHandoffRequest {
    /// Root node of the surface relinquishing the drag.
    pub root: NodeId,
    /// Surface-local X coordinate (px) where the drag began.
    pub start_x: i32,
    /// Surface-local Y coordinate (px) where the drag began.
    pub start_y: i32,
}

#[derive(Debug, Clone, Copy)]
struct VerticalHandoffCandidate {
    root: NodeId,
    start: Point<Points>,
    allow_down: bool,
    allow_up: bool,
    slop_px: f32,
}

#[derive(Debug, Clone)]
struct ActiveTouch {
    id: u32,
    target: NodeId,
    path: Vec<NodeId>,
    start: Point<Points>,
    pos: Point<Points>,
    pressure: f32,
    scroll_node: Option<NodeId>,
    fallback_vscroll: Option<NodeId>,
    scrolling: bool,
    vel_pt_s: (f32, f32),
    last_move_at: Instant,
    handoff: Option<VerticalHandoffCandidate>,
    can_handoff: bool,
    overscroll_px: f32,
    overscroll_start: Point<Points>,
}

#[derive(Debug, Clone, Copy)]
struct PointerScrollDrag {
    root: NodeId,
    scroll_node: NodeId,
    fallback_vscroll: Option<NodeId>,
    horizontal: bool,
    start: Point<Points>,
    last: Point<Points>,
    active: bool,
    vel_pt_s: (f32, f32),
    last_move_at: Instant,
    can_handoff: bool,
    overscroll_px: f32,
    overscroll_start: Point<Points>,
}

/// Synthetic touch ID used when routing primary mouse/pointer presses to
/// `nsh-core` touch responder widgets (e.g. `<Slider>`).
const POINTER_TOUCH_ID: u32 = u32::MAX;

#[derive(Debug, Clone)]
struct PointerTouch {
    target: NodeId,
    path: Vec<NodeId>,
}

/// Interaction controller that translates raw NSP pointer/wheel/key/touch messages
/// into pixel-accurate NSH engine events and state updates.
pub struct InputController {
    /// Nodes currently in the hovered ancestor chain.
    hovered: Vec<NodeId>,
    /// Node currently pressed by the primary pointer button (and its press origin).
    pressed: Option<(NodeId, Point<Points>)>,
    /// Active primary-pointer session routed into the `EventKind::Touch` responder
    /// system (powers `<Slider>` and other `claim_touches` widgets under mouse/pointer).
    pointer_touch: Option<PointerTouch>,
    /// Active pointer drag-to-scroll tracking for `<Scroll>` containers.
    pointer_scroll: Option<PointerScrollDrag>,
    /// Boundary-overscroll / non-scroll vertical handoff candidate for the active left-button drag.
    pointer_handoff: Option<VerticalHandoffCandidate>,
    /// Pending compositor gesture handoff request emitted when a vertical drag crosses threshold.
    pending_gesture_handoff: Option<GestureHandoffRequest>,
    /// Last pointer position in surface pixels.
    last_pos: Point<Points>,
    /// Last click timestamp + position + click count (for double-click detection).
    last_click: Option<(Instant, Point<Points>, u32)>,
    /// Last `<Input>` click for double-click select-all without disturbing `last_click`.
    last_input_click: Option<(Instant, NodeId, Point<Points>)>,
    /// Monotonic epoch for `KeyEvent::timestamp`.
    epoch: Instant,
    /// Root of the surface the current event belongs to: the main tree
    /// ([`ROOT_ID`]) or a `<Window>` root shown on a surface of its own.
    root: NodeId,
    /// Plain-text clipboard synced with the EwokOS desktop clipboard.
    clipboard: String,
    /// Pending clipboard text to publish back to the desktop (`deskd`).
    pending_clipboard: Option<String>,
    /// Whether the most recent `PointerAction::Down` hit an interactive node
    /// (pressable control, `<Input>`, or explicit mouse handler). Used by
    /// desktop widgets to initiate blank-area window dragging automatically.
    last_down_interactive: bool,
    /// Currently active multi-touch contacts (in surface coordinates).
    touches: Vec<ActiveTouch>,
    /// Key code currently held down (for keymap auto-repeat detection).
    held_key: Option<String>,
    /// Active HiDPI scale factor (`1.0`, `1.5`, `2.0`, `3.0`) used to keep
    /// drag slop, double-click distance, wheel easing, and fling velocity
    /// identical in logical points across all screen resolutions.
    ui_scale: f32,
    /// Enables smooth wheel easing and drag/touch inertial momentum.
    /// Defaults to `false` so headless unit tests remain immediate/deterministic;
    /// enabled by the live `/bin/nsh` runtime.
    smooth_scroll: bool,
    /// Target frame interval for smooth wheel easing and drag inertia
    /// (defaults to 60 Hz = 16 ms for tests; tracks `display.refresh_hz`, e.g.
    /// 8333 us at 120 Hz in live runtime).
    scroll_frame_interval: Duration,
    /// Active smooth-wheel or inertial-momentum scroll animation (if any).
    scroll_anim: Option<ScrollAnim>,
    /// Recent wheel tick timestamp, direction sign, and node for gentle
    /// macOS-style consecutive-tick acceleration.
    last_wheel: Option<(Instant, NodeId, f32, u32)>,
    /// Views that heard [`EventKind::MouseDown`] for each button still held down,
    /// ensuring they hear that button's [`EventKind::MouseUp`] once wherever it releases.
    mouse_down: MouseDownTracker<NodeId>,
    /// Bitmask of currently held mouse buttons (bit 0 = Left, bit 1 = Middle, bit 2 = Right).
    held_buttons: u8,
}

impl Default for InputController {
    fn default() -> Self {
        Self::new()
    }
}

impl InputController {
    /// Creates a new interaction controller.
    pub fn new() -> Self {
        Self {
            hovered: Vec::new(),
            pressed: None,
            pointer_touch: None,
            pointer_scroll: None,
            pointer_handoff: None,
            pending_gesture_handoff: None,
            last_pos: Point::default(),
            last_click: None,
            last_input_click: None,
            epoch: Instant::now(),
            root: ROOT_ID,
            clipboard: String::new(),
            pending_clipboard: None,
            last_down_interactive: false,
            touches: Vec::new(),
            held_key: None,
            ui_scale: 1.0,
            smooth_scroll: false,
            scroll_frame_interval: SCROLL_ANIM_FRAME,
            scroll_anim: None,
            last_wheel: None,
            mouse_down: MouseDownTracker::new(),
            held_buttons: 0,
        }
    }

    /// Updates the display HiDPI scale factor (`1.0`, `1.5`, `2.0`, `3.0`).
    pub fn set_ui_scale(&mut self, scale: f32) {
        let clamped = if scale.is_finite() && scale > 0.0 {
            scale.clamp(0.5, 4.0)
        } else {
            1.0
        };
        if (clamped - self.ui_scale).abs() > 1e-4 {
            self.ui_scale = clamped;
            self.scroll_anim = None;
        }
    }

    /// Returns the active display HiDPI scale factor.
    pub fn ui_scale(&self) -> f32 {
        self.ui_scale
    }

    /// Enables or disables smooth wheel interpolation and drag momentum.
    pub fn set_smooth_scroll(&mut self, enabled: bool) {
        self.smooth_scroll = enabled;
        if !enabled {
            self.scroll_anim = None;
        }
    }

    /// Configures smooth scroll / momentum tick cadence to match the compositor
    /// refresh rate (e.g. `120` Hz -> `8333 us` frame interval).
    pub fn set_refresh_hz(&mut self, hz: u32) {
        let clamped = hz.clamp(30, 240);
        self.scroll_frame_interval = Duration::from_micros(1_000_000u64 / clamped as u64);
    }

    /// Returns the active scroll animation frame interval.
    pub fn scroll_frame_interval(&self) -> Duration {
        self.scroll_frame_interval
    }

    /// Stops any in-flight smooth wheel or inertial momentum animation.
    pub fn stop_scroll_anim(&mut self) {
        self.scroll_anim = None;
    }

    /// Advances active smooth-wheel easing or inertial drag momentum.
    ///
    /// Returns the next wakeup deadline while an animation is active, or `None`
    /// when completely at rest (zero idle CPU cost).
    pub fn tick_scroll(
        &mut self,
        tree: &mut ViewTree,
        control: &EngineControl,
        now: Instant,
    ) -> Option<Instant> {
        let anim = self.scroll_anim?;
        match anim {
            ScrollAnim::Wheel {
                root,
                node,
                horizontal,
                target,
                last_tick,
            } => {
                let frame = self.scroll_frame_interval;
                let next_due = last_tick + frame;
                if now < next_due {
                    return Some(next_due);
                }
                let dt = now
                    .saturating_duration_since(last_tick)
                    .as_secs_f32()
                    .clamp(0.001, 0.1);
                let Some(snode) = tree.nodes.get_mut(&node) else {
                    self.scroll_anim = None;
                    return None;
                };
                let max_off = if horizontal {
                    (snode.scroll.content_size.width.0 - snode.frame.size.width.0).max(0.0)
                } else {
                    (snode.scroll.content_size.height.0 - snode.frame.size.height.0).max(0.0)
                };
                let clamped_target = target.clamp(0.0, max_off);
                let cur = if horizontal {
                    snode.scroll.offset.x.0
                } else {
                    snode.scroll.offset.y.0
                };
                let rem = clamped_target - cur;
                let snap_eps = 0.5 * self.ui_scale;
                let (next, done) = if rem.abs() <= snap_eps {
                    (clamped_target, true)
                } else {
                    let alpha = 1.0 - (-dt / WHEEL_EASE_TAU_S).exp();
                    let candidate = cur + rem * alpha;
                    if (clamped_target - candidate).abs() <= snap_eps {
                        (clamped_target, true)
                    } else {
                        (candidate, false)
                    }
                };
                if horizontal {
                    snode.scroll.offset.x = Points(next.clamp(0.0, max_off));
                } else {
                    snode.scroll.offset.y = Points(next.clamp(0.0, max_off));
                }
                snode.scroll.note_user_scroll();
                let offset = snode.scroll.offset;
                let applied = snode.scroll.applied;
                tree.mark_root_dirty(root);
                control.scroll(node, offset, applied);
                if done {
                    self.scroll_anim = None;
                    None
                } else {
                    self.scroll_anim = Some(ScrollAnim::Wheel {
                        root,
                        node,
                        horizontal,
                        target: clamped_target,
                        last_tick: now,
                    });
                    Some(now + frame)
                }
            }
            ScrollAnim::Momentum {
                root,
                node,
                horizontal,
                vel_pt_s,
                last_tick,
            } => {
                let frame = self.scroll_frame_interval;
                let next_due = last_tick + frame;
                if now < next_due {
                    return Some(next_due);
                }
                let dt = now
                    .saturating_duration_since(last_tick)
                    .as_secs_f32()
                    .clamp(0.001, 0.1);
                let Some(snode) = tree.nodes.get_mut(&node) else {
                    self.scroll_anim = None;
                    return None;
                };
                let max_off = if horizontal {
                    (snode.scroll.content_size.width.0 - snode.frame.size.width.0).max(0.0)
                } else {
                    (snode.scroll.content_size.height.0 - snode.frame.size.height.0).max(0.0)
                };
                let cur = if horizontal {
                    snode.scroll.offset.x.0
                } else {
                    snode.scroll.offset.y.0
                };
                let decay = (-dt / MOMENTUM_DECAY_TAU_S).exp();
                let next_vel = vel_pt_s * decay;
                // Exact integral of v0 * exp(-t / tau) over [0, dt] in physical px.
                let dist_px = vel_pt_s * MOMENTUM_DECAY_TAU_S * (1.0 - decay) * self.ui_scale;
                let next = (cur + dist_px).clamp(0.0, max_off);
                let hit_edge = (next <= 0.0 && next_vel < 0.0)
                    || (next >= max_off && next_vel > 0.0);
                if horizontal {
                    snode.scroll.offset.x = Points(next);
                } else {
                    snode.scroll.offset.y = Points(next);
                }
                snode.scroll.note_user_scroll();
                let offset = snode.scroll.offset;
                let applied = snode.scroll.applied;
                tree.mark_root_dirty(root);
                control.scroll(node, offset, applied);
                if hit_edge || next_vel.abs() < MOMENTUM_STOP_PT_S {
                    self.scroll_anim = None;
                    None
                } else {
                    self.scroll_anim = Some(ScrollAnim::Momentum {
                        root,
                        node,
                        horizontal,
                        vel_pt_s: next_vel,
                        last_tick: now,
                    });
                    Some(now + frame)
                }
            }
        }
    }

    /// Returns whether the last `PointerAction::Down` hit an interactive element.
    pub fn last_down_interactive(&self) -> bool {
        self.last_down_interactive
    }

    /// Updates the local clipboard cache from the desktop (`deskd` clipboard event).
    pub fn set_clipboard(&mut self, text: String) {
        self.clipboard = text;
    }

    /// Returns any clipboard text written by a copy/cut shortcut since the last call.
    pub fn take_clipboard_update(&mut self) -> Option<String> {
        self.pending_clipboard.take()
    }

    /// Routes the next events to the surface whose tree starts at `root`.
    pub fn set_root(&mut self, root: NodeId) {
        self.root = root;
    }

    /// Cancels any active pointer press or drag-scroll (e.g. when the compositor
    /// takes over an interactive window move/resize and consumes the mouse-up).
    pub fn cancel_press(&mut self, tree: &mut ViewTree, control: &EngineControl) {
        self.pointer_scroll = None;
        self.pointer_handoff = None;
        self.scroll_anim = None;
        self.held_buttons = 0;
        if let Some(pt) = self.pointer_touch.take() {
            self.dispatch_pointer_touch(
                tree,
                control,
                &pt,
                TouchPhase::Cancel,
                self.last_pos,
                WireModifiers(0).to_nsh(),
            );
        }
        if let Some((pressed_id, _)) = self.pressed.take() {
            set_node_state_bit(tree, control, pressed_id, tw_state::PRESSED, false);
        }
        self.release_held_mouse_down(tree, control, None, self.last_pos, Modifiers::default());
    }

    /// Cancels active pointer and touch state after the compositor accepts a
    /// `DESK_REQ_GESTURE_HANDOFF`, preventing any stray tap/click on release.
    pub fn cancel_for_handoff(&mut self, tree: &mut ViewTree, control: &EngineControl) {
        self.cancel_press(tree, control);
        self.pending_gesture_handoff = None;
        if !self.touches.is_empty() {
            let timestamp = self.epoch.elapsed().as_secs_f64() * 1000.0;
            let mods = WireModifiers(0).to_nsh();
            let ids: Vec<u32> = self.touches.iter().map(|t| t.id).collect();
            for tid in ids {
                self.dispatch_touch_event(tree, control, TouchPhase::Cancel, tid, timestamp, mods);
            }
            self.touches.clear();
        }
    }

    /// Takes the pending vertical gesture handoff request, if an unconsumed
    /// vertical drag crossed the nested-scroll boundary threshold.
    pub fn take_gesture_handoff(&mut self) -> Option<GestureHandoffRequest> {
        self.pending_gesture_handoff.take()
    }

    fn handoff_blocked_at(&self, tree: &ViewTree, hit: Option<NodeId>) -> bool {
        let Some(target) = hit else {
            return false;
        };
        let mut seen_vscroll = false;
        for nid in tree.ancestors(target) {
            let Some(node) = tree.nodes.get(&nid) else {
                continue;
            };
            // Always protect text inputs and explicit raw-touch surfaces.
            if node.kind == ViewKind::Input || node.events.contains(EventKind::Touch) {
                return true;
            }
            // Protect inner drag widgets (sliders, knobs, canvases) inside or without a `<Scroll>`,
            // while allowing outer full-screen wrappers (e.g. swipe-back containers wrapping a `<Scroll>`)
            // to participate in vertical nested-scroll handoff.
            if !seen_vscroll && node.events.contains(EventKind::MouseMove) {
                return true;
            }
            if node.kind == ViewKind::Scroll && !node.scroll.horizontal {
                seen_vscroll = true;
            }
        }
        false
    }

    fn build_handoff_candidate(
        &self,
        tree: &ViewTree,
        hit: Option<NodeId>,
        start: Point<Points>,
    ) -> Option<VerticalHandoffCandidate> {
        if self.handoff_blocked_at(tree, hit) {
            return None;
        }
        let mut allow_down = true;
        let mut allow_up = true;
        let mut found_vscroll = false;

        if let Some(target) = hit {
            for nid in tree.ancestors(target) {
                let Some(node) = tree.nodes.get(&nid) else {
                    continue;
                };
                if node.kind == ViewKind::Scroll && !node.scroll.horizontal {
                    let max_y =
                        (node.scroll.content_size.height.0 - node.frame.size.height.0).max(0.0);
                    if max_y > 0.5 {
                        found_vscroll = true;
                        let oy = node.scroll.offset.y.0;
                        // Immediate boundary handoff when already at top/bottom on Down;
                        // mid-list drags scroll first and relay seamlessly once overscrolling past boundary.
                        if oy > 1.5 {
                            allow_down = false;
                        }
                        if oy < max_y - 1.5 {
                            allow_up = false;
                        }
                    }
                }
            }
        }

        if !allow_down && !allow_up {
            return None;
        }
        let slop_px = if found_vscroll {
            14.0 * self.ui_scale
        } else {
            10.0 * self.ui_scale
        };
        Some(VerticalHandoffCandidate {
            root: self.root,
            start,
            allow_down,
            allow_up,
            slop_px,
        })
    }

    /// Accumulates unconsumed vertical overscroll past a `<Scroll>` top/bottom boundary
    /// during a continuous drag and emits a `GestureHandoffRequest` once the user pushes
    /// deliberately past the boundary (`>= 28 pt`), anchored at the exact boundary-crossing point.
    #[allow(clippy::too_many_arguments)]
    fn accumulate_overscroll_relay(
        root: NodeId,
        overscroll_px: &mut f32,
        overscroll_start: &mut Point<Points>,
        prev_page: Point<Points>,
        page: Point<Points>,
        sdy: f32,
        consumed_dy: f32,
        unconsumed_dy: f32,
        ui_scale: f32,
    ) -> Option<GestureHandoffRequest> {
        if unconsumed_dy.abs() <= 0.01 {
            *overscroll_px = 0.0;
            return None;
        }
        // Scroll delta `sdy = -finger_dy`, so finger travel past the boundary is `-unconsumed_dy`.
        let finger_over = -unconsumed_dy;
        if *overscroll_px == 0.0 || overscroll_px.signum() != finger_over.signum() {
            let frac = if sdy.abs() > 0.01 {
                (consumed_dy / sdy).clamp(0.0, 1.0)
            } else {
                0.0
            };
            *overscroll_start = Point {
                x: Points(prev_page.x.0 + (page.x.0 - prev_page.x.0) * frac),
                y: Points(prev_page.y.0 + (page.y.0 - prev_page.y.0) * frac),
            };
            *overscroll_px = finger_over;
        } else {
            *overscroll_px += finger_over;
        }
        let relay_slop = 18.0 * ui_scale;
        if overscroll_px.abs() >= relay_slop {
            let start = *overscroll_start;
            *overscroll_px = 0.0;
            return Some(GestureHandoffRequest {
                root,
                start_x: start.x.0.round() as i32,
                start_y: start.y.0.round() as i32,
            });
        }
        None
    }

    fn eval_handoff_move(
        cand: &mut Option<VerticalHandoffCandidate>,
        root: NodeId,
        page: Point<Points>,
        ui_scale: f32,
    ) -> Option<GestureHandoffRequest> {
        let c = (*cand)?;
        if c.root != root {
            *cand = None;
            return None;
        }
        let total_dx = page.x.0 - c.start.x.0;
        let total_dy = page.y.0 - c.start.y.0;
        let horiz_cancel = 12.0 * ui_scale;
        if total_dx.abs() >= horiz_cancel && total_dx.abs() > total_dy.abs() * 1.2 {
            *cand = None;
            return None;
        }
        if total_dy.abs() >= c.slop_px && total_dy.abs() >= total_dx.abs() * 1.1 {
            let eligible = (total_dy > 0.0 && c.allow_down) || (total_dy < 0.0 && c.allow_up);
            *cand = None;
            if eligible {
                return Some(GestureHandoffRequest {
                    root,
                    start_x: c.start.x.0.round() as i32,
                    start_y: c.start.y.0.round() as i32,
                });
            }
        }
        None
    }

    /// Handles a pointer event (`down`, `up`, `move`) in content pixels.
    #[allow(clippy::too_many_arguments)]
    pub fn handle_pointer(
        &mut self,
        tree: &mut ViewTree,
        control: &EngineControl,
        action: PointerAction,
        x: i32,
        y: i32,
        button: u32,
        mods: WireModifiers,
    ) {
        let page = Point {
            x: Points(x as f32),
            y: Points(y as f32),
        };
        self.last_pos = page;
        let nsh_mods = mods.to_nsh();
        let mb = map_button(button);

        match action {
            PointerAction::Move => {
                // Pointer drag-to-scroll on `<Scroll>` containers (supports both
                // horizontal tab/chip bars and vertical panes via mouse/trackpad drag).
                if let Some(mut ps) = self.pointer_scroll
                    && ps.root == self.root
                {
                    let now = Instant::now();
                    let dx = page.x.0 - ps.last.x.0;
                    let dy = page.y.0 - ps.last.y.0;
                    let total_dx = page.x.0 - ps.start.x.0;
                    let total_dy = page.y.0 - ps.start.y.0;
                    let slop = 6.0 * self.ui_scale;
                    let cross_slop = 10.0 * self.ui_scale;
                    let mut delta_to_apply: Option<(f32, f32)> = None;

                    let prev_page = ps.last;
                    let mut relay_req: Option<GestureHandoffRequest> = None;

                    if !ps.active {
                        let crossed = if ps.horizontal {
                            total_dx.abs() >= slop && total_dx.abs() >= total_dy.abs() * 0.75
                        } else {
                            total_dy.abs() >= slop && total_dy.abs() >= total_dx.abs() * 0.75
                        };
                        let cross_axis = if ps.horizontal {
                            total_dy.abs() >= cross_slop && total_dy.abs() > total_dx.abs() * 1.15
                        } else {
                            total_dx.abs() >= cross_slop && total_dx.abs() > total_dy.abs() * 1.15
                        };
                        if crossed {
                            let can_scroll_dir = if ps.horizontal {
                                true
                            } else if let Some(snode) = tree.nodes.get(&ps.scroll_node) {
                                let max_y = (snode.scroll.content_size.height.0
                                    - snode.frame.size.height.0)
                                    .max(0.0);
                                let oy = snode.scroll.offset.y.0;
                                // Dragging finger DOWN (`total_dy > 0`) scrolls toward 0;
                                // dragging finger UP (`total_dy < 0`) scrolls toward `max_y`.
                                if total_dy > 0.0 {
                                    oy > 0.5
                                } else {
                                    oy < max_y - 0.5
                                }
                            } else {
                                false
                            };
                            if can_scroll_dir {
                                ps.active = true;
                                self.pointer_handoff = None;
                                self.scroll_anim = None;
                                if let Some((pid, _)) = self.pressed.take() {
                                    set_node_state_bit(tree, control, pid, tw_state::PRESSED, false);
                                }
                                delta_to_apply = Some((-total_dx, -total_dy));
                            }
                        } else if cross_axis {
                            // If a horizontal `<Scroll>` is nested inside a vertical `<Scroll>`
                            // and the user drags vertically, transfer ownership to the outer
                            // vertical `<Scroll>` instead of dropping scroll & relay tracking.
                            if ps.horizontal
                                && let Some(vsid) = ps.fallback_vscroll.take()
                            {
                                ps.scroll_node = vsid;
                                ps.horizontal = false;
                                let can_v = tree.nodes.get(&vsid).is_some_and(|snode| {
                                    let max_y = (snode.scroll.content_size.height.0
                                        - snode.frame.size.height.0)
                                        .max(0.0);
                                    let oy = snode.scroll.offset.y.0;
                                    if total_dy > 0.0 { oy > 0.5 } else { oy < max_y - 0.5 }
                                });
                                if can_v {
                                    ps.active = true;
                                    self.pointer_handoff = None;
                                    self.scroll_anim = None;
                                    if let Some((pid, _)) = self.pressed.take() {
                                        set_node_state_bit(
                                            tree,
                                            control,
                                            pid,
                                            tw_state::PRESSED,
                                            false,
                                        );
                                    }
                                    delta_to_apply = Some((0.0, -total_dy));
                                }
                            } else {
                                // Cross-axis gesture committed: relinquish scroll tracking so
                                // diagonal motion cannot hijack mid-gesture.
                                self.pointer_scroll = None;
                            }
                        }
                    } else {
                        delta_to_apply = Some((-dx, -dy));
                    }

                    if let Some((sdx, sdy)) = delta_to_apply {
                        if let Some(snode) = tree.nodes.get_mut(&ps.scroll_node) {
                            let max_x = (snode.scroll.content_size.width.0
                                - snode.frame.size.width.0)
                                .max(0.0);
                            let max_y = (snode.scroll.content_size.height.0
                                - snode.frame.size.height.0)
                                .max(0.0);
                            if ps.horizontal {
                                snode.scroll.offset.x =
                                    Points((snode.scroll.offset.x.0 + sdx).clamp(0.0, max_x));
                            } else {
                                let prev_oy = snode.scroll.offset.y.0;
                                let next_oy = (prev_oy + sdy).clamp(0.0, max_y);
                                let consumed_dy = next_oy - prev_oy;
                                let unconsumed_dy = sdy - consumed_dy;
                                snode.scroll.offset.y = Points(next_oy);
                                if ps.can_handoff {
                                    relay_req = Self::accumulate_overscroll_relay(
                                        self.root,
                                        &mut ps.overscroll_px,
                                        &mut ps.overscroll_start,
                                        prev_page,
                                        page,
                                        sdy,
                                        consumed_dy,
                                        unconsumed_dy,
                                        self.ui_scale,
                                    );
                                }
                            }
                            snode.scroll.note_user_scroll();
                            let offset = snode.scroll.offset;
                            let applied = snode.scroll.applied;
                            tree.mark_root_dirty(self.root);
                            control.scroll(ps.scroll_node, offset, applied);
                        }
                        if let Some(req) = relay_req {
                            self.pointer_scroll = None;
                            self.pointer_handoff = None;
                            self.pending_gesture_handoff = Some(req);
                            return;
                        }
                    }

                    if self.pointer_scroll.is_some() {
                        let dt = now
                            .saturating_duration_since(ps.last_move_at)
                            .as_secs_f32()
                            .clamp(0.004, 0.1);
                        if ps.active {
                            let vx = (-dx / self.ui_scale) / dt;
                            let vy = (-dy / self.ui_scale) / dt;
                            ps.vel_pt_s.0 = ps.vel_pt_s.0 * 0.45 + vx * 0.55;
                            ps.vel_pt_s.1 = ps.vel_pt_s.1 * 0.45 + vy * 0.55;
                        }
                        ps.last = page;
                        ps.last_move_at = now;
                        self.pointer_scroll = Some(ps);
                    }

                    if delta_to_apply.is_some() {
                        return;
                    }
                }

                if let Some(req) = Self::eval_handoff_move(
                    &mut self.pointer_handoff,
                    self.root,
                    page,
                    self.ui_scale,
                ) {
                    self.pending_gesture_handoff = Some(req);
                }

                let hit = hit_test_in(tree, self.root, page.x.0, page.y.0);
                self.update_hover(tree, control, hit, page, nsh_mods);
                if let Some(pt) = self.pointer_touch.clone() {
                    self.dispatch_pointer_touch(
                        tree,
                        control,
                        &pt,
                        TouchPhase::Move,
                        page,
                        nsh_mods,
                    );
                }
                // Pointer capture while primary button is held: if the pointer drags
                // outside a narrow window (e.g. pulling down from the 34pt mobile StatusBar),
                // keep delivering `MouseMove` to the pressed node's ancestor chain so the
                // drag never stalls at the window edge.
                let move_target = hit.or_else(|| self.pressed.map(|(pid, _)| pid));
                if let Some(target) = move_target {
                    let pressed_btn = self.active_pressed_button();
                    for nid in tree.ancestors(target) {
                        if let Some(node) = tree.nodes.get(&nid)
                            && node.events.contains(EventKind::MouseMove)
                        {
                            let local = to_local(tree, nid, page);
                            control.dispatch_event(
                                nid,
                                EventKind::MouseMove,
                                EventPayload::Mouse(MouseEvent::new(
                                    local,
                                    page,
                                    nsh_mods,
                                    pressed_btn,
                                )),
                            );
                        }
                    }
                }
            }
            PointerAction::Down => {
                self.last_down_interactive = false;
                self.pointer_scroll = None;
                self.pointer_handoff = None;
                self.pending_gesture_handoff = None;
                self.scroll_anim = None;
                self.held_buttons |= button_mask(mb);
                control.set_input_modality(InputModality::Pointer);
                let hit = hit_test_in(tree, self.root, page.x.0, page.y.0);
                self.update_hover(tree, control, hit, page, nsh_mods);

                // `onMouseDown` fires for every mouse button (Left, Middle, Right, ...)
                // inside out, before `onContextMenu` or `onPressDown`.
                self.dispatch_mouse_down(tree, control, hit, page, nsh_mods, mb);

                if mb == MouseButton::Left {
                    self.pointer_handoff = self.build_handoff_candidate(tree, hit, page);
                }

                // Secondary click -> ContextMenu.
                if mb == MouseButton::Right {
                    if let Some(target) = hit {
                        for nid in tree.ancestors(target) {
                            if let Some(node) = tree.nodes.get(&nid)
                                && node.events.contains(EventKind::ContextMenu)
                            {
                                self.last_down_interactive = true;
                                let local = to_local(tree, nid, page);
                                control.dispatch_event(
                                    nid,
                                    EventKind::ContextMenu,
                                    EventPayload::ContextMenu(ContextMenuEvent::new(
                                        local,
                                        page,
                                        nsh_mods,
                                        Some(PointerType::Mouse),
                                    )),
                                );
                                break;
                            }
                        }
                    }
                    return;
                }

                // Non-primary buttons (e.g. Middle) only emit `onMouseDown` / `onMouseUp`
                // and must not trigger primary `onPressDown`, focus steals, or drag-scroll.
                if mb != MouseButton::Left {
                    return;
                }

                // Update keyboard focus if clicking a focusable node or input.
                let new_focus = hit.and_then(|t| find_focus_target(tree, t));
                self.set_focus(tree, control, new_focus);

                // Double-clicking an `<Input>` selects all text; single-click clears selection.
                if let Some(fid) = new_focus
                    && let Some(node) = tree.nodes.get_mut(&fid)
                    && node.kind == ViewKind::Input
                {
                    self.last_down_interactive = true;
                    let now = Instant::now();
                    let dbl_slop = 6.0 * self.ui_scale;
                    let is_dbl = self.last_input_click.is_some_and(|(t, prev_id, p)| {
                        prev_id == fid
                            && now.duration_since(t).as_millis() <= 450
                            && (p.x.0 - page.x.0).abs() <= dbl_slop
                            && (p.y.0 - page.y.0).abs() <= dbl_slop
                    });
                    if is_dbl {
                        node.input.select_all();
                        self.last_input_click = None;
                        tree.mark_root_dirty(self.root);
                    } else {
                        if node.input.selection_anchor.is_some() {
                            node.input.clear_selection();
                            tree.mark_root_dirty(self.root);
                        }
                        self.last_input_click = Some((now, fid, page));
                    }
                } else {
                    self.last_input_click = None;
                }

                // Track nearest scrollable `<Scroll>` ancestor for pointer drag-to-scroll
                // unless an inner `<Input>`, `EventKind::Touch` responder (e.g. `<Slider>`),
                // or explicit `MouseMove` handler owns dragging.
                // If the nearest scrollable is horizontal, also remember an outer vertical
                // `<Scroll>` so vertical drags seamlessly fall back to vertical scroll & relay.
                if let Some(target) = hit {
                    if mb == MouseButton::Left {
                        let touch_path: Vec<NodeId> = tree
                            .ancestors(target)
                            .into_iter()
                            .filter(|nid| {
                                tree.nodes
                                    .get(nid)
                                    .is_some_and(|n| n.events.contains(EventKind::Touch))
                            })
                            .collect();
                        if !touch_path.is_empty() {
                            self.last_down_interactive = true;
                            let pt = PointerTouch {
                                target,
                                path: touch_path,
                            };
                            self.dispatch_pointer_touch(
                                tree,
                                control,
                                &pt,
                                TouchPhase::Start,
                                page,
                                nsh_mods,
                            );
                            self.pointer_touch = Some(pt);
                        }
                    }

                    let mut primary: Option<(NodeId, bool)> = None;
                    let mut fallback_vscroll: Option<NodeId> = None;
                    for nid in tree.ancestors(target) {
                        let Some(node) = tree.nodes.get(&nid) else {
                            continue;
                        };
                        if primary.is_none()
                            && (node.kind == ViewKind::Input
                                || node.events.contains(EventKind::MouseMove)
                                || (nid != self.root && node.events.contains(EventKind::Touch)))
                        {
                            break;
                        }
                        if node.kind == ViewKind::Scroll {
                            let max_x = (node.scroll.content_size.width.0
                                - node.frame.size.width.0)
                                .max(0.0);
                            let max_y = (node.scroll.content_size.height.0
                                - node.frame.size.height.0)
                                .max(0.0);
                            if primary.is_none() {
                                if (node.scroll.horizontal && max_x > 0.5)
                                    || (!node.scroll.horizontal && max_y > 0.5)
                                {
                                    primary = Some((nid, node.scroll.horizontal));
                                    if !node.scroll.horizontal {
                                        break;
                                    }
                                }
                            } else if !node.scroll.horizontal && max_y > 0.5 {
                                fallback_vscroll = Some(nid);
                                break;
                            }
                        }
                    }
                    if let Some((nid, horizontal)) = primary {
                        self.last_down_interactive = true;
                        let can_handoff =
                            mb == MouseButton::Left && !self.handoff_blocked_at(tree, hit);
                        self.pointer_scroll = Some(PointerScrollDrag {
                            root: self.root,
                            scroll_node: nid,
                            fallback_vscroll,
                            horizontal,
                            start: page,
                            last: page,
                            active: false,
                            vel_pt_s: (0.0, 0.0),
                            last_move_at: Instant::now(),
                            can_handoff,
                            overscroll_px: 0.0,
                            overscroll_start: page,
                        });
                    }
                }

                // Find nearest pressable ancestor.
                if let Some(target) = hit
                    && let Some(press_target) = find_press_target(tree, target)
                {
                    self.last_down_interactive = true;
                    self.pressed = Some((press_target, page));
                    set_node_state_bit(tree, control, press_target, tw_state::PRESSED, true);
                    if let Some(node) = tree.nodes.get(&press_target)
                        && node.events.contains(EventKind::PressDown)
                    {
                        let local = to_local(tree, press_target, page);
                        control.dispatch_event(
                            press_target,
                            EventKind::PressDown,
                            EventPayload::Press(PressEvent {
                                position: local,
                                page_position: page,
                                modifiers: nsh_mods,
                                clicks: 1,
                            }),
                        );
                    }
                }
            }
            PointerAction::Up => {
                self.held_buttons &= !button_mask(mb);
                self.pointer_handoff = None;
                if let Some(pt) = self.pointer_touch.take() {
                    self.dispatch_pointer_touch(
                        tree,
                        control,
                        &pt,
                        TouchPhase::End,
                        page,
                        nsh_mods,
                    );
                }
                if let Some(ps) = self.pointer_scroll.take()
                    && ps.active
                {
                    if let Some((pressed_id, _)) = self.pressed.take() {
                        set_node_state_bit(tree, control, pressed_id, tw_state::PRESSED, false);
                    }
                    self.dispatch_mouse_up(tree, control, None, page, nsh_mods, mb);
                    if self.smooth_scroll {
                        let now = Instant::now();
                        if now.saturating_duration_since(ps.last_move_at).as_millis()
                            <= MOMENTUM_STALE_MS
                        {
                            let v = if ps.horizontal {
                                ps.vel_pt_s.0
                            } else {
                                ps.vel_pt_s.1
                            };
                            if v.abs() >= MOMENTUM_MIN_START_PT_S {
                                self.scroll_anim = Some(ScrollAnim::Momentum {
                                    root: ps.root,
                                    node: ps.scroll_node,
                                    horizontal: ps.horizontal,
                                    vel_pt_s: v.clamp(-MOMENTUM_MAX_VEL_PT_S, MOMENTUM_MAX_VEL_PT_S),
                                    last_tick: now,
                                });
                            }
                        }
                    }
                    return;
                }
                let hit = hit_test_in(tree, self.root, page.x.0, page.y.0);
                if mb == MouseButton::Left
                    && let Some((pressed_id, _)) = self.pressed.take()
                {
                    set_node_state_bit(tree, control, pressed_id, tw_state::PRESSED, false);
                    let local = to_local(tree, pressed_id, page);
                    let clicks = self.register_click(page);
                    let press_ev = PressEvent {
                        position: local,
                        page_position: page,
                        modifiers: nsh_mods,
                        clicks,
                    };
                    if let Some(node) = tree.nodes.get(&pressed_id) {
                        if node.events.contains(EventKind::PressUp) {
                            control.dispatch_event(
                                pressed_id,
                                EventKind::PressUp,
                                EventPayload::Press(press_ev),
                            );
                        }
                        // Fire `Press` when released over the pressed view or its subtree.
                        let still_inside = hit
                            .map(|h| tree.ancestors(h).contains(&pressed_id))
                            .unwrap_or(false);
                        if still_inside && node.events.contains(EventKind::Press) {
                            control.dispatch_event(
                                pressed_id,
                                EventKind::Press,
                                EventPayload::Press(press_ev),
                            );
                        }
                    }
                }
                self.dispatch_mouse_up(tree, control, hit, page, nsh_mods, mb);
            }
        }
    }

    /// Handles a mouse wheel scroll event at `(x, y)` with pixel deltas `(dx, dy)`.
    #[allow(clippy::too_many_arguments)]
    pub fn handle_wheel(
        &mut self,
        tree: &mut ViewTree,
        control: &EngineControl,
        x: i32,
        y: i32,
        dx: i32,
        dy: i32,
        mods: WireModifiers,
    ) {
        let page = Point {
            x: Points(x as f32),
            y: Points(y as f32),
        };
        let Some(hit) = hit_test_in(tree, self.root, page.x.0, page.y.0) else {
            return;
        };
        let nsh_mods = mods.to_nsh();
        for nid in tree.ancestors(hit) {
            let Some(node) = tree.nodes.get(&nid) else {
                continue;
            };
            if node.events.contains(EventKind::Wheel) {
                let local = to_local(tree, nid, page);
                control.dispatch_event(
                    nid,
                    EventKind::Wheel,
                    EventPayload::Wheel(WheelEvent::new(
                        local,
                        page,
                        WheelDelta::Points(Point {
                            x: Points(dx as f32),
                            y: Points(dy as f32),
                        }),
                        nsh_mods,
                    )),
                );
                return;
            }
            if node.kind == ViewKind::Scroll {
                let horizontal = node.scroll.horizontal;
                let max_x = (node.scroll.content_size.width.0 - node.frame.size.width.0).max(0.0);
                let max_y = (node.scroll.content_size.height.0 - node.frame.size.height.0).max(0.0);
                let can_scroll = if horizontal { max_x > 0.5 } else { max_y > 0.5 };
                if !can_scroll {
                    continue;
                }
                if let Some(snode) = tree.nodes.get_mut(&nid) {
                    let raw_step = if horizontal {
                        if dx != 0 { dx as f32 } else { dy as f32 }
                    } else {
                        dy as f32
                    };
                    if raw_step.abs() < 0.01 {
                        return;
                    }
                    let max_off = if horizontal { max_x } else { max_y };
                    let cur = if horizontal {
                        snode.scroll.offset.x.0
                    } else {
                        snode.scroll.offset.y.0
                    };
                    if self.smooth_scroll {
                        let now = Instant::now();
                        let dir = raw_step.signum();
                        let streak = match self.last_wheel {
                            Some((prev_t, prev_nid, prev_dir, n))
                                if prev_nid == nid
                                    && prev_dir == dir
                                    && now.saturating_duration_since(prev_t).as_millis() <= 95 =>
                            {
                                (n + 1).min(8)
                            }
                            _ => 0,
                        };
                        self.last_wheel = Some((now, nid, dir, streak));
                        // Gentle macOS-style consecutive wheel boost (1.0x -> up to 1.8x)
                        // applied uniformly in physical pixels (already scaled by ui_scale).
                        let accel = 1.0 + (streak as f32 * 0.1).min(0.8);
                        let base_target = match self.scroll_anim {
                            Some(ScrollAnim::Wheel {
                                node: anim_node,
                                horizontal: anim_h,
                                target: prev_target,
                                ..
                            }) if anim_node == nid
                                && anim_h == horizontal
                                && (prev_target - cur) * dir >= 0.0 =>
                            {
                                prev_target
                            }
                            _ => cur,
                        };
                        let target = (base_target + raw_step * accel).clamp(0.0, max_off);
                        let rem = target - cur;
                        let snap_eps = 0.5 * self.ui_scale;
                        let (next, still_animating) = if rem.abs() <= snap_eps {
                            (target, false)
                        } else {
                            (cur + rem * WHEEL_INITIAL_STEP_FRAC, true)
                        };
                        if horizontal {
                            snode.scroll.offset.x = Points(next.clamp(0.0, max_off));
                        } else {
                            snode.scroll.offset.y = Points(next.clamp(0.0, max_off));
                        }
                        if still_animating {
                            self.scroll_anim = Some(ScrollAnim::Wheel {
                                root: self.root,
                                node: nid,
                                horizontal,
                                target,
                                last_tick: now,
                            });
                        } else {
                            self.scroll_anim = None;
                        }
                    } else {
                        if horizontal {
                            snode.scroll.offset.x = Points((cur + raw_step).clamp(0.0, max_off));
                        } else {
                            snode.scroll.offset.y = Points((cur + raw_step).clamp(0.0, max_off));
                        }
                    }
                    snode.scroll.note_user_scroll();
                    let offset = snode.scroll.offset;
                    let applied = snode.scroll.applied;
                    tree.mark_root_dirty(self.root);
                    control.scroll(nid, offset, applied);
                    return;
                }
            }
        }
    }

    /// Handles a native multi-touch contact (`Down`, `Move`, `Up`, `Cancel`) in
    /// surface coordinates. Dispatches NSH `Touch` responder events, drives
    /// direct finger-drag scrolling on `<Scroll>` containers, and synthesizes
    /// press/tap events for pressable controls when the finger doesn't scroll
    /// or get cancelled by a system gesture grab.
    #[allow(clippy::too_many_arguments)]
    pub fn handle_touch(
        &mut self,
        tree: &mut ViewTree,
        control: &EngineControl,
        action: TouchAction,
        touch_id: u32,
        x: i32,
        y: i32,
        pressure: f32,
    ) {
        let page = Point {
            x: Points(x as f32),
            y: Points(y as f32),
        };
        let norm_pressure = if pressure.is_finite() {
            pressure.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let timestamp = self.epoch.elapsed().as_secs_f64() * 1000.0;
        let mods = WireModifiers(0).to_nsh();

        match action {
            TouchAction::Down => {
                self.scroll_anim = None;
                control.set_input_modality(InputModality::Pointer);
                let hit = hit_test_in(tree, self.root, page.x.0, page.y.0);
                let target = hit.unwrap_or(self.root);
                let mut path = Vec::new();
                let mut scroll_node = None;
                let mut scroll_is_horiz = false;
                let mut fallback_vscroll = None;
                let mut seen_touch_responder = false;
                for nid in tree.ancestors(target) {
                    if let Some(node) = tree.nodes.get(&nid) {
                        if node.events.contains(EventKind::Touch) {
                            path.push(nid);
                            if nid != self.root {
                                seen_touch_responder = true;
                            }
                        }
                        if !seen_touch_responder && node.kind == ViewKind::Scroll {
                            let max_x = (node.scroll.content_size.width.0 - node.frame.size.width.0)
                                .max(0.0);
                            let max_y = (node.scroll.content_size.height.0
                                - node.frame.size.height.0)
                                .max(0.0);
                            if scroll_node.is_none() {
                                if (node.scroll.horizontal && max_x > 0.5)
                                    || (!node.scroll.horizontal && max_y > 0.5)
                                {
                                    scroll_node = Some(nid);
                                    scroll_is_horiz = node.scroll.horizontal;
                                }
                            } else if scroll_is_horiz
                                && fallback_vscroll.is_none()
                                && !node.scroll.horizontal
                                && max_y > 0.5
                            {
                                fallback_vscroll = Some(nid);
                            }
                        }
                    }
                }
                self.touches.retain(|t| t.id != touch_id);
                let is_primary = self.touches.is_empty();
                let can_handoff = is_primary && !self.handoff_blocked_at(tree, hit);
                let handoff = if is_primary {
                    self.build_handoff_candidate(tree, hit, page)
                } else {
                    // Multi-touch arrived: disqualify single-finger vertical handoff.
                    for existing in &mut self.touches {
                        existing.handoff = None;
                        existing.can_handoff = false;
                    }
                    None
                };
                self.touches.push(ActiveTouch {
                    id: touch_id,
                    target,
                    path,
                    start: page,
                    pos: page,
                    pressure: if norm_pressure > 0.0 {
                        norm_pressure
                    } else {
                        0.5
                    },
                    scroll_node,
                    fallback_vscroll,
                    scrolling: false,
                    vel_pt_s: (0.0, 0.0),
                    last_move_at: Instant::now(),
                    handoff,
                    can_handoff,
                    overscroll_px: 0.0,
                    overscroll_start: page,
                });

                self.dispatch_touch_event(tree, control, TouchPhase::Start, touch_id, timestamp, mods);

                if is_primary {
                    let new_focus = hit.and_then(|t| find_focus_target(tree, t));
                    self.set_focus(tree, control, new_focus);
                    if let Some(t) = hit
                        && let Some(press_target) = find_press_target(tree, t)
                    {
                        self.pressed = Some((press_target, page));
                        set_node_state_bit(tree, control, press_target, tw_state::PRESSED, true);
                        if let Some(node) = tree.nodes.get(&press_target)
                            && node.events.contains(EventKind::PressDown)
                        {
                            let local = to_local(tree, press_target, page);
                            control.dispatch_event(
                                press_target,
                                EventKind::PressDown,
                                EventPayload::Press(PressEvent {
                                    position: local,
                                    page_position: page,
                                    modifiers: mods,
                                    clicks: 1,
                                }),
                            );
                        }
                    }
                }
            }
            TouchAction::Move => {
                let mut scroll_update: Option<(NodeId, f32, f32, Point<Points>, bool)> = None;
                let mut cancel_press = false;
                let mut touch_handoff_req: Option<GestureHandoffRequest> = None;
                let single_finger = self.touches.len() == 1;
                let cur_root = self.root;
                let cur_scale = self.ui_scale;
                if let Some(t) = self.touches.iter_mut().find(|t| t.id == touch_id) {
                    let now = Instant::now();
                    let prev_pos = t.pos;
                    let dx = page.x.0 - prev_pos.x.0;
                    let dy = page.y.0 - prev_pos.y.0;
                    let total_dx = page.x.0 - t.start.x.0;
                    let total_dy = page.y.0 - t.start.y.0;
                    let touch_slop = 8.0 * cur_scale;
                    let dt = now
                        .saturating_duration_since(t.last_move_at)
                        .as_secs_f32()
                        .clamp(0.004, 0.1);
                    t.pos = page;
                    t.last_move_at = now;
                    t.pressure = if norm_pressure > 0.0 {
                        norm_pressure
                    } else {
                        0.5
                    };
                    if !t.scrolling && (total_dx.abs() >= touch_slop || total_dy.abs() >= touch_slop) {
                        if let Some(sn) = t.scroll_node {
                            let (horiz, can_scroll_dir) = tree
                                .nodes
                                .get(&sn)
                                .map(|n| {
                                    if n.scroll.horizontal {
                                        (true, true)
                                    } else {
                                        let max_y = (n.scroll.content_size.height.0
                                            - n.frame.size.height.0)
                                            .max(0.0);
                                        let oy = n.scroll.offset.y.0;
                                        let ok = if total_dy > 0.0 {
                                            oy > 0.5
                                        } else {
                                            oy < max_y - 0.5
                                        };
                                        (false, ok)
                                    }
                                })
                                .unwrap_or((false, false));
                            let matches_axis = if horiz {
                                total_dx.abs() >= touch_slop && total_dx.abs() >= total_dy.abs() * 0.75
                            } else {
                                total_dy.abs() >= touch_slop && total_dy.abs() >= total_dx.abs() * 0.75
                            };
                            if matches_axis && can_scroll_dir {
                                t.scrolling = true;
                                t.handoff = None;
                                self.scroll_anim = None;
                            } else if !matches_axis {
                                if horiz
                                    && let Some(vsid) = t.fallback_vscroll.take()
                                {
                                    t.scroll_node = Some(vsid);
                                    let can_v = tree.nodes.get(&vsid).is_some_and(|n| {
                                        let max_y = (n.scroll.content_size.height.0
                                            - n.frame.size.height.0)
                                            .max(0.0);
                                        let oy = n.scroll.offset.y.0;
                                        if total_dy > 0.0 { oy > 0.5 } else { oy < max_y - 0.5 }
                                    });
                                    if can_v {
                                        t.scrolling = true;
                                        t.handoff = None;
                                        self.scroll_anim = None;
                                    }
                                } else {
                                    // Cross-axis swipe (e.g. vertical swipe-up inside a horizontal
                                    // card deck): relinquish scroll ownership for this touch.
                                    t.scroll_node = None;
                                }
                            }
                        }
                        cancel_press = true;
                    }
                    if t.scrolling
                        && let Some(sn) = t.scroll_node
                    {
                        let vx = (-dx / cur_scale) / dt;
                        let vy = (-dy / cur_scale) / dt;
                        t.vel_pt_s.0 = t.vel_pt_s.0 * 0.45 + vx * 0.55;
                        t.vel_pt_s.1 = t.vel_pt_s.1 * 0.45 + vy * 0.55;
                        scroll_update = Some((sn, -dx, -dy, prev_pos, single_finger && t.can_handoff));
                    } else if single_finger {
                        touch_handoff_req =
                            Self::eval_handoff_move(&mut t.handoff, cur_root, page, cur_scale);
                    }
                }
                if cancel_press
                    && let Some((pressed_id, _)) = self.pressed.take()
                {
                    set_node_state_bit(tree, control, pressed_id, tw_state::PRESSED, false);
                }
                if let Some((sn, sdx, sdy, prev_pos, allow_relay)) = scroll_update
                    && let Some(snode) = tree.nodes.get_mut(&sn)
                {
                    let max_x =
                        (snode.scroll.content_size.width.0 - snode.frame.size.width.0).max(0.0);
                    let max_y =
                        (snode.scroll.content_size.height.0 - snode.frame.size.height.0).max(0.0);
                    let mut relay_info: Option<(f32, f32)> = None;
                    if snode.scroll.horizontal {
                        snode.scroll.offset.x =
                            Points((snode.scroll.offset.x.0 + sdx).clamp(0.0, max_x));
                    } else {
                        let prev_oy = snode.scroll.offset.y.0;
                        let next_oy = (prev_oy + sdy).clamp(0.0, max_y);
                        let consumed_dy = next_oy - prev_oy;
                        let unconsumed_dy = sdy - consumed_dy;
                        snode.scroll.offset.y = Points(next_oy);
                        if allow_relay {
                            relay_info = Some((consumed_dy, unconsumed_dy));
                        }
                    }
                    snode.scroll.note_user_scroll();
                    let offset = snode.scroll.offset;
                    let applied = snode.scroll.applied;
                    tree.mark_root_dirty(self.root);
                    control.scroll(sn, offset, applied);
                    if let Some((consumed_dy, unconsumed_dy)) = relay_info
                        && let Some(t) = self.touches.iter_mut().find(|t| t.id == touch_id)
                        && let Some(req) = Self::accumulate_overscroll_relay(
                            cur_root,
                            &mut t.overscroll_px,
                            &mut t.overscroll_start,
                            prev_pos,
                            page,
                            sdy,
                            consumed_dy,
                            unconsumed_dy,
                            cur_scale,
                        )
                    {
                        t.scrolling = false;
                        t.vel_pt_s = (0.0, 0.0);
                        touch_handoff_req = Some(req);
                    }
                }
                if let Some(req) = touch_handoff_req {
                    self.pending_gesture_handoff = Some(req);
                }
                self.dispatch_touch_event(tree, control, TouchPhase::Move, touch_id, timestamp, mods);
            }
            TouchAction::Up | TouchAction::Cancel => {
                let cancelled = action == TouchAction::Cancel;
                let released_scroll = self
                    .touches
                    .iter()
                    .find(|t| t.id == touch_id)
                    .filter(|t| t.scrolling)
                    .and_then(|t| t.scroll_node.map(|sn| (sn, t.vel_pt_s, t.last_move_at)));
                let was_scrolling = released_scroll.is_some();
                if let Some(t) = self.touches.iter_mut().find(|t| t.id == touch_id) {
                    t.pos = page;
                    t.pressure = 0.0;
                }
                if !cancelled
                    && self.smooth_scroll
                    && let Some((sn, vel_pt_s, last_move_at)) = released_scroll
                {
                    let now = Instant::now();
                    if now.saturating_duration_since(last_move_at).as_millis() <= MOMENTUM_STALE_MS
                        && let Some(snode) = tree.nodes.get(&sn)
                    {
                        let horizontal = snode.scroll.horizontal;
                        let v = if horizontal { vel_pt_s.0 } else { vel_pt_s.1 };
                        if v.abs() >= MOMENTUM_MIN_START_PT_S {
                            self.scroll_anim = Some(ScrollAnim::Momentum {
                                root: self.root,
                                node: sn,
                                horizontal,
                                vel_pt_s: v.clamp(-MOMENTUM_MAX_VEL_PT_S, MOMENTUM_MAX_VEL_PT_S),
                                last_tick: now,
                            });
                        }
                    }
                }
                self.dispatch_touch_event(
                    tree,
                    control,
                    if cancelled {
                        TouchPhase::Cancel
                    } else {
                        TouchPhase::End
                    },
                    touch_id,
                    timestamp,
                    mods,
                );
                self.touches.retain(|t| t.id != touch_id);

                if let Some((pressed_id, _)) = self.pressed.take() {
                    set_node_state_bit(tree, control, pressed_id, tw_state::PRESSED, false);
                    if !cancelled && !was_scrolling {
                        let hit = hit_test_in(tree, self.root, page.x.0, page.y.0);
                        let local = to_local(tree, pressed_id, page);
                        let clicks = self.register_click(page);
                        let press_ev = PressEvent {
                            position: local,
                            page_position: page,
                            modifiers: mods,
                            clicks,
                        };
                        if let Some(node) = tree.nodes.get(&pressed_id) {
                            if node.events.contains(EventKind::PressUp) {
                                control.dispatch_event(
                                    pressed_id,
                                    EventKind::PressUp,
                                    EventPayload::Press(press_ev),
                                );
                            }
                            let still_inside = hit
                                .map(|h| tree.ancestors(h).contains(&pressed_id))
                                .unwrap_or(false);
                            if still_inside && node.events.contains(EventKind::Press) {
                                control.dispatch_event(
                                    pressed_id,
                                    EventKind::Press,
                                    EventPayload::Press(press_ev),
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    fn dispatch_pointer_touch(
        &self,
        tree: &ViewTree,
        control: &EngineControl,
        pt: &PointerTouch,
        phase: TouchPhase,
        page: Point<Points>,
        modifiers: nsh_core::keymap::Modifiers,
    ) {
        let timestamp = self.epoch.elapsed().as_secs_f64() * 1000.0;
        let loc_node = pt.path.first().copied().unwrap_or(pt.target);
        let point = TouchPoint {
            id: POINTER_TOUCH_ID,
            target: pt.target,
            path: pt.path.clone(),
            page,
            location: to_local(tree, loc_node, page),
            changed: true,
            pointer_type: PointerType::Mouse,
            pressure: if matches!(phase, TouchPhase::Start | TouchPhase::Move) {
                0.5
            } else {
                0.0
            },
            tilt_x: 0.0,
            tilt_y: 0.0,
            coalesced: Vec::new(),
            eraser: false,
            barrel: false,
        };
        // `nsh-core` routes `EventKind::Touch` responder negotiation & JS touch
        // dispatch exclusively when delivered on `ROOT_ID` (even when this
        // window's surface root `self.root` is a secondary Modal/Window root).
        control.dispatch_event(
            ROOT_ID,
            EventKind::Touch,
            EventPayload::Touch(Box::new(TouchEvent {
                phase,
                timestamp,
                points: vec![point],
                activated: None,
                modifiers,
            })),
        );
    }

    fn dispatch_touch_event(
        &self,
        tree: &ViewTree,
        control: &EngineControl,
        phase: TouchPhase,
        changed_id: u32,
        timestamp: f64,
        modifiers: nsh_core::keymap::Modifiers,
    ) {
        let mut points = Vec::with_capacity(self.touches.len());
        let mut any_listener = false;
        for t in &self.touches {
            if !t.path.is_empty() {
                any_listener = true;
            }
            let loc_node = t.path.first().copied().unwrap_or(t.target);
            points.push(TouchPoint {
                id: t.id,
                target: t.target,
                path: t.path.clone(),
                page: t.pos,
                location: to_local(tree, loc_node, t.pos),
                changed: t.id == changed_id,
                pointer_type: PointerType::Touch,
                pressure: t.pressure,
                tilt_x: 0.0,
                tilt_y: 0.0,
                coalesced: Vec::new(),
                eraser: false,
                barrel: false,
            });
        }
        // `nsh-core` routes `EventKind::Touch` responder negotiation & JS touch
        // dispatch exclusively when delivered on `ROOT_ID` (not `self.root`).
        if any_listener {
            control.dispatch_event(
                ROOT_ID,
                EventKind::Touch,
                EventPayload::Touch(Box::new(TouchEvent {
                    phase,
                    timestamp,
                    points,
                    activated: None,
                    modifiers,
                })),
            );
        }
    }

    /// Handles a keyboard press or release.
    pub fn handle_key(
        &mut self,
        tree: &mut ViewTree,
        control: &EngineControl,
        action: KeyAction,
        code: &str,
        text: Option<&str>,
        mods: WireModifiers,
    ) {
        let nsh_mods = mods.to_nsh();
        let is_down = action == KeyAction::Down;

        if is_down && !is_modifier_key(code) {
            control.set_input_modality(InputModality::Keyboard);
        }

        // Dispatch KeyDown / KeyUp to focused node (or the active surface root).
        let target = tree.focused.unwrap_or(self.root);
        let kind = if is_down {
            EventKind::KeyDown
        } else {
            EventKind::KeyUp
        };
        let mut ke = KeyEvent::default();
        ke.key = SharedString::from(
            text.filter(|t| !t.is_empty() && !is_named_key(code))
                .unwrap_or(if code == "Space" { " " } else { code })
                .to_owned(),
        );
        ke.code = SharedString::from(code.to_owned());
        ke.modifiers = nsh_mods;
        ke.timestamp = self.epoch.elapsed().as_secs_f64() * 1000.0;

        let mut dispatched = false;
        for nid in tree.ancestors(target) {
            if let Some(node) = tree.nodes.get(&nid)
                && node.events.contains(kind)
            {
                control.dispatch_event(nid, kind, EventPayload::Key(ke.clone()));
                dispatched = true;
            }
        }
        // When no specific control is focused, fall back to dispatching window-level
        // key listeners mounted on top-level `<View onKeyDown={...}>` descendants.
        if !dispatched && tree.focused.is_none() {
            let mut queue = std::collections::VecDeque::new();
            if let Some(root_node) = tree.nodes.get(&self.root) {
                for &child in &root_node.children {
                    queue.push_back(child);
                }
            }
            while let Some(nid) = queue.pop_front() {
                if let Some(node) = tree.nodes.get(&nid) {
                    if node.events.contains(kind) {
                        control.dispatch_event(nid, kind, EventPayload::Key(ke.clone()));
                        break;
                    }
                    for &child in &node.children {
                        queue.push_back(child);
                    }
                }
            }
        }

        if !is_down {
            if self.held_key.as_deref() == Some(code) {
                self.held_key = None;
            }
            return;
        }

        // Application keymap (`nsh/keymap`, used by `<Terminal>`, shortcuts, etc.):
        // matched before Tab focus cycling, `<Input>` editing, and button activation.
        let editing = tree
            .focused
            .and_then(|fid| tree.nodes.get(&fid))
            .is_some_and(|n| n.kind == ViewKind::Input);
        let control_focused = !editing
            && tree
                .focused
                .and_then(|fid| tree.nodes.get(&fid))
                .is_some_and(|n| n.events.contains(EventKind::Press));
        let is_repeat = if is_modifier_key(code) || code.is_empty() {
            false
        } else {
            let repeated = self.held_key.as_deref() == Some(code);
            if !repeated {
                self.held_key = Some(code.to_owned());
            }
            repeated
        };

        if let Some(table) = tree.keymap.clone() {
            let mut kfocus = KeyFocus::default();
            kfocus.editing = editing;
            kfocus.control = control_focused;
            let found = match keymap_keystroke(code, nsh_mods) {
                Some(stroke) => table.find_with(self.root, stroke, kfocus, is_repeat),
                None => KeyMatch::None,
            };
            if let Some(id) = found.fired() {
                control.dispatch_event(
                    ROOT_ID,
                    EventKind::KeyCommand,
                    EventPayload::Value(PayloadValue::Number(id as f64)),
                );
            }
            if found != KeyMatch::None {
                if found.consumed() {
                    return;
                }
            } else if table.takes_typed()
                && let Some(t) = text
                && !t.is_empty()
            {
                match table.find_typed(self.root, t, nsh_mods, kfocus, is_repeat, false) {
                    KeyMatch::Fire(id) => {
                        control.dispatch_event(
                            ROOT_ID,
                            EventKind::KeyCommand,
                            nsh_core::keymap::typed_payload(id, t),
                        );
                        return;
                    }
                    KeyMatch::Held => return,
                    KeyMatch::None | KeyMatch::Notify(_) => {}
                }
            }
        }

        // Tab / Shift+Tab focus cycling.
        if code == "Tab" {
            let stops = collect_focus_stops(tree, self.root);
            if !stops.is_empty() {
                let next = match tree.focused.and_then(|f| stops.iter().position(|&id| id == f)) {
                    Some(idx) if nsh_mods.shift => {
                        stops[(idx + stops.len() - 1) % stops.len()]
                    }
                    Some(idx) => stops[(idx + 1) % stops.len()],
                    None if nsh_mods.shift => *stops.last().unwrap(),
                    None => stops[0],
                };
                self.set_focus(tree, control, Some(next));
            }
            return;
        }

        // Focused `<TextInput>` editing.
        if let Some(fid) = tree.focused
            && tree.nodes.get(&fid).is_some_and(|n| n.kind == ViewKind::Input)
        {
            self.edit_input(tree, control, fid, code, text, nsh_mods);
            return;
        }

        // Activate focused pressable button with Enter or Space.
        if (code == "Enter" || code == "Space")
            && let Some(fid) = tree.focused
            && let Some(node) = tree.nodes.get(&fid)
            && node.events.contains(EventKind::Press)
        {
            control.dispatch_event(
                fid,
                EventKind::Press,
                EventPayload::Press(PressEvent {
                    position: Point::default(),
                    page_position: Point::default(),
                    modifiers: nsh_mods,
                    clicks: 0,
                }),
            );
        }
    }

    /// Clears hover / press states when pointer leaves or window loses focus.
    pub fn handle_window_focus(
        &mut self,
        tree: &mut ViewTree,
        control: &EngineControl,
        focused: bool,
    ) {
        if !focused {
            self.held_key = None;
            self.held_buttons = 0;
            self.update_hover(tree, control, None, self.last_pos, Default::default());
            if let Some((pid, _)) = self.pressed.take() {
                set_node_state_bit(tree, control, pid, tw_state::PRESSED, false);
            }
            self.release_held_mouse_down(tree, control, None, self.last_pos, Modifiers::default());
            if let Some(fid) = tree.focused
                && let Some(node) = tree.nodes.get_mut(&fid)
                && node.kind == ViewKind::Input
                && node.input.clear_preedit()
            {
                tree.mark_root_dirty(self.root);
            }
        }
    }

    /// Clears transient pointer/key state AND blurs any focused node when the
    /// window itself loses keyboard focus (`DESK_EVT_WIN_FOCUS_OUT`).
    pub fn handle_window_blur(&mut self, tree: &mut ViewTree, control: &EngineControl) {
        self.handle_window_focus(tree, control, false);
        self.set_focus(tree, control, None);
    }

    /// Updates the uncommitted IME composition preedit text on the focused `<Input>`.
    pub fn handle_ime_preedit(
        &mut self,
        tree: &mut ViewTree,
        text: &str,
        cursor_begin: usize,
        cursor_end: usize,
    ) -> bool {
        let Some(fid) = tree.focused else {
            return false;
        };
        let Some(node) = tree.nodes.get_mut(&fid) else {
            return false;
        };
        if node.kind != ViewKind::Input {
            return false;
        }
        let secure = node.input.config.as_ref().is_some_and(|c| c.secure);
        let editable = node.input.config.as_ref().is_none_or(|c| c.editable);
        if secure || !editable {
            return node.input.clear_preedit();
        }
        let cb = cursor_begin.min(text.len());
        let ce = cursor_end.min(text.len());
        if node.input.preedit == text && node.input.preedit_cursor == (cb, ce) {
            return false;
        }
        node.input.preedit.clear();
        node.input.preedit.push_str(text);
        node.input.preedit_cursor = (cb, ce);
        tree.mark_root_dirty(self.root);
        true
    }

    /// Computes the focused `<Input>`'s state and surface-local caret rect for
    /// reporting to `deskd` via `DESK_REQ_TEXT_INPUT_STATE`.
    pub fn focused_input_state(
        &self,
        tree: &ViewTree,
        root: NodeId,
        text_engine: &crate::text::EwokTextEngine,
    ) -> crate::tree::FocusedInputState {
        let Some(fid) = tree.focused else {
            return Default::default();
        };
        if tree.owning_root(fid) != root {
            return Default::default();
        }
        let Some(node) = tree.nodes.get(&fid) else {
            return Default::default();
        };
        if node.kind != ViewKind::Input {
            return Default::default();
        }
        let Some(cfg) = &node.input.config else {
            return Default::default();
        };
        if !cfg.editable {
            return Default::default();
        }
        let origin = tree.absolute_origin(fid);
        let box_x = origin.x.0 + node.input.content.origin.x.0;
        let box_w = if node.input.content.size.width.0 > 0.0 {
            node.input.content.size.width.0
        } else {
            (node.frame.size.width.0 - 16.0).max(1.0)
        };
        let px = cfg.style.font_size.0.round().clamp(8.0, 128.0);
        let caret = node.input.caret.min(node.input.value.len());
        let mut prefix = String::with_capacity(caret + node.input.preedit.len());
        if cfg.secure {
            for _ in node.input.value[..caret].chars() {
                prefix.push('•');
            }
        } else {
            prefix.push_str(&node.input.value[..caret]);
            prefix.push_str(&node.input.preedit);
        }
        let caret_offset = text_engine.measure_plain(&prefix, px).min(box_w);
        let m = text_engine.vertical_metrics(px);
        let caret_h = (m.cap_height + 4.0).max(14.0);
        // Report the full `<Input>` vertical bounds so IME candidate popups and
        // soft-keyboard push-up avoidance clear the entire input box cleanly.
        let field_h = node.frame.size.height.0.max(caret_h);
        crate::tree::FocusedInputState {
            active: true,
            purpose: if cfg.secure { 2 } else { 0 },
            cursor_x: (box_x + caret_offset).round() as i32,
            cursor_y: origin.y.0.round() as i32,
            cursor_w: 2,
            cursor_h: field_h.round() as i32,
        }
    }

    fn edit_input(
        &mut self,
        tree: &mut ViewTree,
        control: &EngineControl,
        fid: NodeId,
        code: &str,
        text: Option<&str>,
        mods: nsh_core::keymap::Modifiers,
    ) {
        let Some(node) = tree.nodes.get_mut(&fid) else {
            return;
        };
        let editable = node.input.config.as_ref().is_none_or(|c| c.editable);
        let secure = node.input.config.as_ref().is_some_and(|c| c.secure);
        let max_len = node.input.config.as_ref().and_then(|c| c.max_length);
        let multiline = node.input.config.as_ref().is_some_and(|c| c.multiline);
        let listen_keypress = node.events.contains(EventKind::KeyPress);
        let primary = mods.ctrl || mods.cmd;
        node.input.clamp_caret();
        let preedit_cleared = node.input.clear_preedit();

        let emit_keypress = |key_label: &str| {
            if listen_keypress {
                let mut kp = KeyEvent::default();
                kp.key = SharedString::from(key_label.to_owned());
                kp.code = SharedString::from(code.to_owned());
                kp.modifiers = mods;
                control.dispatch_event(fid, EventKind::KeyPress, EventPayload::Key(kp));
            }
        };

        let mut changed = false;
        let mut caret_dirty = preedit_cleared;
        match code {
            // Select All: Ctrl+A / Cmd+A (allowed even when read-only).
            "a" | "A" if primary && !mods.alt => {
                node.input.select_all();
                caret_dirty = true;
            }
            // Copy: Ctrl+C / Cmd+C (allowed when read-only; blocked on password fields).
            "c" | "C" if primary && !mods.alt => {
                if !secure && let Some(sel) = node.input.selected_text() {
                    let copied = sel.to_owned();
                    self.clipboard = copied.clone();
                    self.pending_clipboard = Some(copied);
                }
            }
            // Cut: Ctrl+X / Cmd+X.
            "x" | "X" if primary && !mods.alt => {
                if editable && !secure && let Some(sel) = node.input.selected_text() {
                    let copied = sel.to_owned();
                    node.input.push_undo();
                    node.input.delete_selection();
                    self.clipboard = copied.clone();
                    self.pending_clipboard = Some(copied);
                    changed = true;
                }
            }
            // Paste: Ctrl+V / Cmd+V.
            "v" | "V" if primary && !mods.alt => {
                let paste_report = node
                    .input
                    .config
                    .as_ref()
                    .is_some_and(|c| c.paste_behavior == PasteBehavior::Report);
                if paste_report && node.events.contains(EventKind::Paste) {
                    if !self.clipboard.is_empty() {
                        control.dispatch_event(
                            fid,
                            EventKind::Paste,
                            EventPayload::Paste(Box::new(PasteEvent::new(self.clipboard.clone()))),
                        );
                    }
                    return;
                }
                if editable && !self.clipboard.is_empty() {
                    let raw = if multiline {
                        self.clipboard.replace("\r\n", "\n").replace('\r', "\n")
                    } else {
                        self.clipboard
                            .replace("\r\n", " ")
                            .replace(['\r', '\n'], " ")
                    };
                    if !raw.is_empty() {
                        node.input.push_undo();
                        let deleted = node.input.delete_selection();
                        let cur_chars = node.input.value.chars().count() as u32;
                        let allowed =
                            max_len.map_or(usize::MAX, |m| m.saturating_sub(cur_chars) as usize);
                        let to_insert: String = raw.chars().take(allowed).collect();
                        if !to_insert.is_empty() {
                            node.input.value.insert_str(node.input.caret, &to_insert);
                            node.input.caret += to_insert.len();
                            changed = true;
                        } else if deleted {
                            changed = true;
                        }
                    }
                }
            }
            // Redo: Ctrl+Shift+Z / Cmd+Shift+Z / Ctrl+Y.
            "z" | "Z" if primary && mods.shift && !mods.alt => {
                if editable && let Some((next_val, next_caret)) = node.input.redo_stack.pop() {
                    node.input
                        .undo_stack
                        .push((node.input.value.clone(), node.input.caret));
                    node.input.value = next_val;
                    node.input.caret = next_caret;
                    node.input.clear_selection();
                    node.input.clamp_caret();
                    changed = true;
                }
            }
            "y" | "Y" if mods.ctrl && !mods.alt => {
                if editable && let Some((next_val, next_caret)) = node.input.redo_stack.pop() {
                    node.input
                        .undo_stack
                        .push((node.input.value.clone(), node.input.caret));
                    node.input.value = next_val;
                    node.input.caret = next_caret;
                    node.input.clear_selection();
                    node.input.clamp_caret();
                    changed = true;
                }
            }
            // Undo: Ctrl+Z / Cmd+Z.
            "z" | "Z" if primary && !mods.alt => {
                if editable && let Some((prev_val, prev_caret)) = node.input.undo_stack.pop() {
                    node.input
                        .redo_stack
                        .push((node.input.value.clone(), node.input.caret));
                    node.input.value = prev_val;
                    node.input.caret = prev_caret;
                    node.input.clear_selection();
                    node.input.clamp_caret();
                    changed = true;
                }
            }
            "Backspace" if editable && mods.cmd => {
                emit_keypress("Backspace");
                if node.input.selection_range().is_some() {
                    node.input.push_undo();
                    node.input.delete_selection();
                    changed = true;
                } else if node.input.caret > 0 {
                    node.input.push_undo();
                    node.input.value.drain(..node.input.caret);
                    node.input.caret = 0;
                    changed = true;
                }
            }
            "Backspace" if editable && mods.alt => {
                emit_keypress("Backspace");
                if node.input.selection_range().is_some() {
                    node.input.push_undo();
                    node.input.delete_selection();
                    changed = true;
                } else if node.input.caret > 0 {
                    node.input.push_undo();
                    let cut = prev_word_boundary(&node.input.value, node.input.caret);
                    node.input.value.drain(cut..node.input.caret);
                    node.input.caret = cut;
                    changed = true;
                }
            }
            "Backspace" if editable => {
                emit_keypress("Backspace");
                if node.input.selection_range().is_some() {
                    node.input.push_undo();
                    node.input.delete_selection();
                    changed = true;
                } else if node.input.caret > 0 {
                    node.input.push_undo();
                    let prev = prev_char_boundary(&node.input.value, node.input.caret);
                    node.input.value.drain(prev..node.input.caret);
                    node.input.caret = prev;
                    changed = true;
                }
            }
            "Delete" if editable => {
                if node.input.selection_range().is_some() {
                    node.input.push_undo();
                    node.input.delete_selection();
                    changed = true;
                } else if node.input.caret < node.input.value.len() {
                    node.input.push_undo();
                    let next = next_char_boundary(&node.input.value, node.input.caret);
                    node.input.value.drain(node.input.caret..next);
                    changed = true;
                }
            }
            "ArrowLeft" => {
                let next_pos = if mods.cmd {
                    0
                } else if mods.alt {
                    prev_word_boundary(&node.input.value, node.input.caret)
                } else if !mods.shift && let Some((start, _)) = node.input.selection_range() {
                    start
                } else {
                    prev_char_boundary(&node.input.value, node.input.caret)
                };
                move_caret(&mut node.input, next_pos, mods.shift);
                caret_dirty = true;
            }
            "ArrowRight" => {
                let next_pos = if mods.cmd {
                    node.input.value.len()
                } else if mods.alt {
                    next_word_boundary(&node.input.value, node.input.caret)
                } else if !mods.shift && let Some((_, end)) = node.input.selection_range() {
                    end
                } else {
                    next_char_boundary(&node.input.value, node.input.caret)
                };
                move_caret(&mut node.input, next_pos, mods.shift);
                caret_dirty = true;
            }
            "Home" => {
                move_caret(&mut node.input, 0, mods.shift);
                caret_dirty = true;
            }
            "End" => {
                let end = node.input.value.len();
                move_caret(&mut node.input, end, mods.shift);
                caret_dirty = true;
            }
            "e" | "E" if mods.ctrl && !mods.alt => {
                let end = node.input.value.len();
                move_caret(&mut node.input, end, mods.shift);
                caret_dirty = true;
            }
            "u" | "U" if editable && mods.ctrl && !mods.alt => {
                if node.input.selection_range().is_some() {
                    node.input.push_undo();
                    node.input.delete_selection();
                    changed = true;
                } else if node.input.caret > 0 {
                    node.input.push_undo();
                    node.input.value.drain(..node.input.caret);
                    node.input.caret = 0;
                    changed = true;
                }
            }
            "k" | "K" if editable && mods.ctrl && !mods.alt => {
                if node.input.selection_range().is_some() {
                    node.input.push_undo();
                    node.input.delete_selection();
                    changed = true;
                } else if node.input.caret < node.input.value.len() {
                    node.input.push_undo();
                    node.input.value.truncate(node.input.caret);
                    changed = true;
                }
            }
            "w" | "W" if editable && mods.ctrl && !mods.alt => {
                if node.input.selection_range().is_some() {
                    node.input.push_undo();
                    node.input.delete_selection();
                    changed = true;
                } else if node.input.caret > 0 {
                    node.input.push_undo();
                    let cut = prev_word_boundary(&node.input.value, node.input.caret);
                    node.input.value.drain(cut..node.input.caret);
                    node.input.caret = cut;
                    changed = true;
                }
            }
            "Enter" if editable => {
                emit_keypress("Enter");
                if multiline && !mods.ctrl && !mods.cmd {
                    node.input.push_undo();
                    node.input.delete_selection();
                    node.input.value.insert(node.input.caret, '\n');
                    node.input.caret += 1;
                    changed = true;
                } else {
                    let payload = EventPayload::Text {
                        text: node.input.value.clone(),
                        count: node.input.edit_count,
                    };
                    let blur = node
                        .input
                        .config
                        .as_ref()
                        .is_some_and(|c| c.blur_on_submit);
                    if node.events.contains(EventKind::SubmitEditing) {
                        control.dispatch_event(fid, EventKind::SubmitEditing, payload);
                    }
                    if blur {
                        self.set_focus(tree, control, None);
                    }
                    return;
                }
            }
            "Escape" => {
                if node.input.selection_anchor.is_some() {
                    node.input.clear_selection();
                    tree.mark_root_dirty(self.root);
                    return;
                }
                self.set_focus(tree, control, None);
                return;
            }
            _ => {
                if editable
                    && !mods.ctrl
                    && !mods.alt
                    && !mods.cmd
                    && let Some(t) = text
                    && !t.is_empty()
                {
                    emit_keypress(t);
                    node.input.push_undo();
                    let deleted = node.input.delete_selection();
                    let cur_chars = node.input.value.chars().count() as u32;
                    let allowed =
                        max_len.map_or(usize::MAX, |m| m.saturating_sub(cur_chars) as usize);
                    let to_insert: String = t.chars().take(allowed).collect();
                    if !to_insert.is_empty() {
                        node.input.value.insert_str(node.input.caret, &to_insert);
                        node.input.caret += to_insert.len();
                        changed = true;
                    } else if deleted {
                        changed = true;
                    }
                }
            }
        }

        if changed {
            node.input.edit_count = node.input.edit_count.wrapping_add(1);
            let value = node.input.value.clone();
            let count = node.input.edit_count;
            let listen_change = node.events.contains(EventKind::ChangeText);
            tree.mark_root_dirty(self.root);
            if listen_change {
                control.dispatch_event(
                    fid,
                    EventKind::ChangeText,
                    EventPayload::Text { text: value, count },
                );
            }
        } else if caret_dirty {
            tree.mark_root_dirty(self.root);
        }
    }

    fn active_pressed_button(&self) -> Option<MouseButton> {
        if self.pressed.is_some() || (self.held_buttons & (1 << 0)) != 0 {
            Some(MouseButton::Left)
        } else if (self.held_buttons & (1 << 1)) != 0 {
            Some(MouseButton::Middle)
        } else if (self.held_buttons & (1 << 2)) != 0 {
            Some(MouseButton::Right)
        } else {
            None
        }
    }

    fn dispatch_mouse_down(
        &mut self,
        tree: &ViewTree,
        control: &EngineControl,
        hit: Option<NodeId>,
        page: Point<Points>,
        mods: Modifiers,
        mb: MouseButton,
    ) {
        if !tree.has_mouse_down_listener && !self.mouse_down.holds(mb) {
            return;
        }
        self.mouse_down
            .cancel_removed(|id| !tree.nodes.contains_key(id));
        if self.mouse_down.holds(mb) {
            self.release_held_mouse_down(tree, control, Some(mb), page, mods);
        }
        let mut heard = Vec::new();
        if let Some(target) = hit {
            for nid in tree.ancestors(target) {
                if let Some(node) = tree.nodes.get(&nid)
                    && node.events.contains(EventKind::MouseDown)
                {
                    heard.push(nid);
                }
            }
        }
        for &nid in &heard {
            self.last_down_interactive = true;
            let local = to_local(tree, nid, page);
            control.dispatch_event(
                nid,
                EventKind::MouseDown,
                EventPayload::Mouse(MouseEvent::pressed(local, page, mods, mb)),
            );
        }
        self.mouse_down.press(mb, page, heard);
    }

    fn dispatch_mouse_up(
        &mut self,
        tree: &ViewTree,
        control: &EngineControl,
        hit: Option<NodeId>,
        page: Point<Points>,
        mods: Modifiers,
        mb: MouseButton,
    ) {
        self.mouse_down
            .cancel_removed(|id| !tree.nodes.contains_key(id));
        let mut over = Vec::new();
        if let Some(target) = hit {
            for nid in tree.ancestors(target) {
                if let Some(node) = tree.nodes.get(&nid)
                    && node.events.contains(EventKind::MouseUp)
                {
                    over.push(nid);
                }
            }
        }
        for nid in self.mouse_down.release(mb, over) {
            if let Some(node) = tree.nodes.get(&nid)
                && node.events.contains(EventKind::MouseUp)
            {
                let local = to_local(tree, nid, page);
                control.dispatch_event(
                    nid,
                    EventKind::MouseUp,
                    EventPayload::Mouse(MouseEvent::released(local, page, mods, mb)),
                );
            }
        }
    }

    fn release_held_mouse_down(
        &mut self,
        tree: &ViewTree,
        control: &EngineControl,
        button: Option<MouseButton>,
        page: Point<Points>,
        mods: Modifiers,
    ) {
        self.mouse_down
            .cancel_removed(|id| !tree.nodes.contains_key(id));
        for (btn, views) in self.mouse_down.lost(button) {
            for nid in views {
                if let Some(node) = tree.nodes.get(&nid)
                    && node.events.contains(EventKind::MouseUp)
                {
                    let local = to_local(tree, nid, page);
                    control.dispatch_event(
                        nid,
                        EventKind::MouseUp,
                        EventPayload::Mouse(MouseEvent::released(local, page, mods, btn)),
                    );
                }
            }
        }
    }

    fn update_hover(
        &mut self,
        tree: &mut ViewTree,
        control: &EngineControl,
        hit: Option<NodeId>,
        page: Point<Points>,
        mods: Modifiers,
    ) {
        self.mouse_down
            .cancel_removed(|id| !tree.nodes.contains_key(id));
        let next = hit.map(|t| tree.ancestors(t)).unwrap_or_default();
        if next == self.hovered {
            return;
        }
        let pressed_btn = self.active_pressed_button();

        for &old in &self.hovered {
            if !next.contains(&old) {
                set_node_state_bit(tree, control, old, tw_state::HOVERED, false);
                if let Some(node) = tree.nodes.get(&old)
                    && node.events.contains(EventKind::MouseLeave)
                {
                    let local = to_local(tree, old, page);
                    control.dispatch_event(
                        old,
                        EventKind::MouseLeave,
                        EventPayload::Mouse(MouseEvent::new(local, page, mods, pressed_btn)),
                    );
                }
            }
        }
        for &new_id in &next {
            if !self.hovered.contains(&new_id) {
                set_node_state_bit(tree, control, new_id, tw_state::HOVERED, true);
                if let Some(node) = tree.nodes.get(&new_id)
                    && node.events.contains(EventKind::MouseEnter)
                {
                    let local = to_local(tree, new_id, page);
                    control.dispatch_event(
                        new_id,
                        EventKind::MouseEnter,
                        EventPayload::Mouse(MouseEvent::new(local, page, mods, pressed_btn)),
                    );
                }
            }
        }
        self.hovered = next;
    }

    fn set_focus(&mut self, tree: &mut ViewTree, control: &EngineControl, next: Option<NodeId>) {
        let prev = tree.focused;
        if prev == next {
            return;
        }
        if let Some(old_id) = prev {
            if let Some(node) = tree.nodes.get_mut(&old_id)
                && node.kind == ViewKind::Input
            {
                node.input.clear_selection();
                node.input.clear_preedit();
            }
            set_node_state_bit(
                tree,
                control,
                old_id,
                tw_state::FOCUSED | tw_state::FOCUS_VISIBLE,
                false,
            );
            if let Some(node) = tree.nodes.get(&old_id)
                && node.events.contains(EventKind::Blur)
            {
                control.dispatch_event(old_id, EventKind::Blur, EventPayload::None);
            }
        }
        tree.focused = next;
        tree.mark_root_dirty(self.root);
        if let Some(new_id) = next {
            if let Some(node) = tree.nodes.get_mut(&new_id)
                && node.kind == ViewKind::Input
            {
                node.input.caret = node.input.value.len();
                node.input.clear_selection();
            }
            set_node_state_bit(
                tree,
                control,
                new_id,
                tw_state::FOCUSED | tw_state::FOCUS_VISIBLE,
                true,
            );
            if let Some(node) = tree.nodes.get(&new_id)
                && node.events.contains(EventKind::Focus)
            {
                control.dispatch_event(new_id, EventKind::Focus, EventPayload::None);
            }
        }
    }

    fn register_click(&mut self, page: Point<Points>) -> u32 {
        let now = Instant::now();
        let slop = 6.0 * self.ui_scale;
        let clicks = match self.last_click {
            Some((t, p, count))
                if now.duration_since(t).as_millis() <= 450
                    && (p.x.0 - page.x.0).abs() <= slop
                    && (p.y.0 - page.y.0).abs() <= slop =>
            {
                count + 1
            }
            _ => 1,
        };
        self.last_click = Some((now, page, clicks));
        clicks
    }
}

/// Topmost node under `(px, py)` in surface coordinates, respecting clipping,
/// scroll offsets, `visibility: hidden`, `hit_slop`, and `pointerEvents`.
pub fn hit_test(tree: &ViewTree, px: f32, py: f32) -> Option<NodeId> {
    hit_node(tree, ROOT_ID, px, py)
}

/// [`hit_test`] within the surface whose tree starts at `root`.
pub fn hit_test_in(tree: &ViewTree, root: NodeId, px: f32, py: f32) -> Option<NodeId> {
    hit_node(tree, root, px, py)
}

fn hit_node(tree: &ViewTree, id: NodeId, lx: f32, ly: f32) -> Option<NodeId> {
    let node = tree.nodes.get(&id)?;
    if node.style.hidden || node.props.pointer_events == PointerEvents::None {
        return None;
    }

    let fw = node.frame.size.width.0;
    let fh = node.frame.size.height.0;
    let slop = &node.props.hit_slop;
    let in_self = lx >= -slop.left.0
        && ly >= -slop.top.0
        && lx < fw + slop.right.0
        && ly < fh + slop.bottom.0;

    let clips = node.style.overflow_hidden
        || node.kind == ViewKind::Scroll
        || node.style.clip_path().is_some();

    if clips && !in_self {
        return None;
    }

    if !in_self
        && let Some(ov) = node.overflow
    {
        let in_ov = lx >= ov.origin.x.0
            && ly >= ov.origin.y.0
            && lx < ov.origin.x.0 + ov.size.width.0
            && ly < ov.origin.y.0 + ov.size.height.0;
        if !in_ov {
            return None;
        }
    }

    if node.props.pointer_events != PointerEvents::BoxOnly {
        let (sx, sy) = if node.kind == ViewKind::Scroll {
            (node.scroll.offset.x.0, node.scroll.offset.y.0)
        } else {
            (0.0, 0.0)
        };
        for &child_id in node.children.iter().rev() {
            let Some(child) = tree.nodes.get(&child_id) else {
                continue;
            };
            let (tx, ty) = child.transform_offset();
            let cx = lx + sx - (child.frame.origin.x.0 + tx);
            let cy = ly + sy - (child.frame.origin.y.0 + ty);
            if let Some(hit) = hit_node(tree, child_id, cx, cy) {
                return Some(hit);
            }
        }
    }

    if in_self && node.props.pointer_events != PointerEvents::BoxNone {
        Some(id)
    } else {
        None
    }
}

fn find_press_target(tree: &ViewTree, hit: NodeId) -> Option<NodeId> {
    for nid in tree.ancestors(hit) {
        let Some(node) = tree.nodes.get(&nid) else {
            continue;
        };
        if node.events.contains(EventKind::Press)
            || node.events.contains(EventKind::PressDown)
            || (node.track_states & tw_state::PRESSED) != 0
        {
            return Some(nid);
        }
    }
    None
}

fn find_focus_target(tree: &ViewTree, hit: NodeId) -> Option<NodeId> {
    for nid in tree.ancestors(hit) {
        let Some(node) = tree.nodes.get(&nid) else {
            continue;
        };
        if is_focusable(node) {
            return Some(nid);
        }
    }
    None
}

fn is_focusable(node: &ViewNode) -> bool {
    if node.style.hidden {
        return false;
    }
    if let Some(explicit) = node.props.focusable {
        return explicit;
    }
    node.kind == ViewKind::Input
        || node.events.contains(EventKind::Press)
        || node.events.contains(EventKind::Focus)
}

fn collect_focus_stops(tree: &ViewTree, root: NodeId) -> Vec<NodeId> {
    let mut stops = Vec::new();
    collect_focus_rec(tree, root, &mut stops);
    stops
}

fn collect_focus_rec(tree: &ViewTree, id: NodeId, out: &mut Vec<NodeId>) {
    let Some(node) = tree.nodes.get(&id) else {
        return;
    };
    if node.style.hidden {
        return;
    }
    if node.parent.is_some() && is_focusable(node) {
        out.push(id);
    }
    for &child in &node.children {
        collect_focus_rec(tree, child, out);
    }
}

fn set_node_state_bit(
    tree: &mut ViewTree,
    control: &EngineControl,
    id: NodeId,
    mask: u16,
    enabled: bool,
) {
    let Some(node) = tree.nodes.get_mut(&id) else {
        return;
    };
    let tracked = node.track_states;
    if (tracked & mask) == 0 {
        return;
    }
    let next = if enabled {
        (node.active_states | mask) & tracked
    } else {
        (node.active_states & !mask) & tracked
    };
    if next != node.active_states {
        node.active_states = next;
        control.set_states(id, next);
    }
}

fn to_local(tree: &ViewTree, id: NodeId, page: Point<Points>) -> Point<Points> {
    let origin = tree.absolute_origin(id);
    Point {
        x: Points(page.x.0 - origin.x.0),
        y: Points(page.y.0 - origin.y.0),
    }
}

fn map_button(button: u32) -> MouseButton {
    match button {
        2 => MouseButton::Middle,
        3 => MouseButton::Right,
        _ => MouseButton::Left,
    }
}

const fn button_mask(mb: MouseButton) -> u8 {
    match mb {
        MouseButton::Left => 1 << 0,
        MouseButton::Middle => 1 << 1,
        MouseButton::Right => 1 << 2,
        _ => 0,
    }
}

fn is_modifier_key(code: &str) -> bool {
    matches!(code, "Shift" | "Control" | "Alt" | "Meta")
}

fn is_named_key(code: &str) -> bool {
    matches!(
        code,
        "Enter"
            | "Escape"
            | "Backspace"
            | "Tab"
            | "Delete"
            | "Home"
            | "End"
            | "PageUp"
            | "PageDown"
            | "Insert"
            | "ArrowLeft"
            | "ArrowRight"
            | "ArrowUp"
            | "ArrowDown"
            | "F1"
            | "F2"
            | "F3"
            | "F4"
            | "F5"
            | "F6"
            | "F7"
            | "F8"
            | "F9"
            | "F10"
            | "F11"
            | "F12"
            | "Shift"
            | "Control"
            | "Alt"
            | "Meta"
    )
}

fn keymap_keystroke(code: &str, modifiers: nsh_core::keymap::Modifiers) -> Option<Keystroke> {
    let key = match code {
        "Enter" => KeymapKey::Enter,
        "Escape" => KeymapKey::Escape,
        "Tab" => KeymapKey::Tab,
        "Backspace" => KeymapKey::Backspace,
        "Delete" => KeymapKey::Delete,
        "Insert" => KeymapKey::Insert,
        "ArrowUp" => KeymapKey::Up,
        "ArrowDown" => KeymapKey::Down,
        "ArrowLeft" => KeymapKey::Left,
        "ArrowRight" => KeymapKey::Right,
        "Home" => KeymapKey::Home,
        "End" => KeymapKey::End,
        "PageUp" => KeymapKey::PageUp,
        "PageDown" => KeymapKey::PageDown,
        "Space" | " " => KeymapKey::Char(' '),
        "F1" => KeymapKey::F(1),
        "F2" => KeymapKey::F(2),
        "F3" => KeymapKey::F(3),
        "F4" => KeymapKey::F(4),
        "F5" => KeymapKey::F(5),
        "F6" => KeymapKey::F(6),
        "F7" => KeymapKey::F(7),
        "F8" => KeymapKey::F(8),
        "F9" => KeymapKey::F(9),
        "F10" => KeymapKey::F(10),
        "F11" => KeymapKey::F(11),
        "F12" => KeymapKey::F(12),
        _ => {
            let mut chars = code.chars();
            let ch = chars.next()?;
            if chars.next().is_some() || !ch.is_ascii() || ch.is_ascii_control() {
                return None;
            }
            KeymapKey::Char(ch.to_ascii_lowercase())
        }
    };
    Some(Keystroke { modifiers, key })
}

fn move_caret(input: &mut crate::tree::InputState, target: usize, extend: bool) {
    if extend {
        if input.selection_anchor.is_none() {
            input.selection_anchor = Some(input.caret);
        }
        input.caret = target;
        input.clamp_caret();
    } else {
        input.caret = target;
        input.clear_selection();
        input.clamp_caret();
    }
}

fn prev_char_boundary(s: &str, pos: usize) -> usize {
    s[..pos.min(s.len())]
        .char_indices()
        .next_back()
        .map_or(0, |(i, _)| i)
}

fn next_char_boundary(s: &str, pos: usize) -> usize {
    let pos = pos.min(s.len());
    s[pos..]
        .chars()
        .next()
        .map_or(s.len(), |c| pos + c.len_utf8())
}

fn prev_word_boundary(s: &str, pos: usize) -> usize {
    let before = &s[..pos.min(s.len())];
    let trimmed = before.trim_end();
    trimmed
        .rfind(|c: char| c.is_whitespace() || c == '/' || c == '\\')
        .map_or(0, |i| i + 1)
}

fn next_word_boundary(s: &str, pos: usize) -> usize {
    let pos = pos.min(s.len());
    let after = &s[pos..];
    let mut iter = after.char_indices().peekable();
    while let Some(&(_, c)) = iter.peek() {
        if c.is_whitespace() {
            iter.next();
        } else {
            break;
        }
    }
    while let Some(&(i, c)) = iter.peek() {
        if c.is_whitespace() || c == '/' || c == '\\' {
            return pos + i;
        }
        iter.next();
    }
    s.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::EwokTextEngine;
    use crate::tree::{ScrollState, TreeSink, ViewNode};
    use nsh_core::{Bounds, Size};
    use nsh_engine::{App, Bundle, CacheOptions, EngineConfig, LocalEngine};
    use std::sync::{Arc, Mutex};

    fn make_scroll_tree(scale: f32) -> (ViewTree, NodeId, EngineControl, LocalEngine<EwokTextEngine>) {
        let viewport = Size {
            width: Points(400.0 * scale),
            height: Points(300.0 * scale),
        };
        let mut tree = ViewTree::new(viewport);
        let scroll_id: NodeId = 2;
        let mut snode = ViewNode::new(scroll_id, ViewKind::Scroll);
        snode.parent = Some(ROOT_ID);
        snode.frame = Bounds {
            origin: Point {
                x: Points(0.0),
                y: Points(0.0),
            },
            size: viewport,
        };
        snode.scroll = ScrollState {
            content_size: Size {
                width: Points(400.0 * scale),
                height: Points(2000.0 * scale),
            },
            ..ScrollState::default()
        };
        tree.nodes.insert(scroll_id, snode);
        if let Some(root) = tree.nodes.get_mut(&ROOT_ID) {
            root.frame = Bounds {
                origin: Point {
                    x: Points(0.0),
                    y: Points(0.0),
                },
                size: viewport,
            };
            root.children.push(scroll_id);
        }
        let dummy_tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
        let sink = TreeSink::new(dummy_tree, Arc::new(|| {}));
        let mut cfg =
            EngineConfig::new(App::Js(Bundle::source("export default () => null;".to_string())));
        cfg.viewport = viewport;
        cfg.cache = CacheOptions::off();
        let engine = LocalEngine::start(cfg, EwokTextEngine::new(None), sink).expect("start");
        let control = engine.control();
        (tree, scroll_id, control, engine)
    }

    #[test]
    fn wheel_axis_to_px_is_scale_invariant_in_logical_points() {
        let unit = DESK_AXIS_UNIT as i32;
        for &scale in &[1.0_f32, 1.5, 2.0, 3.0] {
            let px = wheel_axis_to_px(unit, scale);
            let logical_pt = px as f32 / scale;
            assert!(
                (logical_pt - WHEEL_STEP_LOGICAL_PT).abs() <= 0.6,
                "scale={scale}: px={px}, logical_pt={logical_pt}"
            );
            assert_eq!(wheel_axis_to_px(-unit, scale), -px);
        }
        assert_eq!(wheel_axis_to_px(0, 2.0), 0);
        // Tiny sub-detent delta still moves at least 1px in the right direction.
        assert_eq!(wheel_axis_to_px(1, 1.0), 1);
        assert_eq!(wheel_axis_to_px(-1, 1.0), -1);
    }

    #[test]
    fn smooth_wheel_converges_to_identical_logical_distance_across_scales() {
        let unit = DESK_AXIS_UNIT as i32;
        for &scale in &[1.0_f32, 1.5, 2.0, 3.0] {
            let (mut tree, sid, control, _engine) = make_scroll_tree(scale);
            let mut input = InputController::new();
            input.set_ui_scale(scale);
            input.set_smooth_scroll(true);

            let dy = wheel_axis_to_px(unit, scale);
            input.handle_wheel(
                &mut tree,
                &control,
                (100.0 * scale) as i32,
                (100.0 * scale) as i32,
                0,
                dy,
                WireModifiers::default(),
            );
            // Immediate first-frame step (~28% of target) for zero perceived latency.
            let initial_pt = tree.nodes[&sid].scroll.offset.y.0 / scale;
            assert!(
                initial_pt > 10.0 && initial_pt < WHEEL_STEP_LOGICAL_PT,
                "scale={scale}: unexpected initial_pt={initial_pt}"
            );

            // Advance 60 Hz animation frames until settled.
            let mut now = Instant::now();
            let mut frames = 0;
            while let Some(next_dl) = input.tick_scroll(&mut tree, &control, now) {
                now = next_dl;
                frames += 1;
                assert!(frames < 60, "scale={scale}: wheel anim failed to converge");
            }
            let final_pt = tree.nodes[&sid].scroll.offset.y.0 / scale;
            assert!(
                (final_pt - WHEEL_STEP_LOGICAL_PT).abs() <= 0.6,
                "scale={scale}: final_pt={final_pt}, expected={WHEEL_STEP_LOGICAL_PT}"
            );
        }
    }

    #[test]
    fn pointer_drag_slop_and_momentum_scale_consistently() {
        for &scale in &[1.0_f32, 2.0, 3.0] {
            let (mut tree, sid, control, _engine) = make_scroll_tree(scale);
            let mut input = InputController::new();
            input.set_ui_scale(scale);
            input.set_smooth_scroll(true);

            let x = (100.0 * scale) as i32;
            let y0 = (220.0 * scale) as i32;
            input.handle_pointer(
                &mut tree,
                &control,
                PointerAction::Down,
                x,
                y0,
                1,
                WireModifiers::default(),
            );
            // Move 4 logical pt (< 6pt slop): must NOT engage scroll yet even at @3x.
            let y_sub_slop = ((220.0 - 4.0) * scale) as i32;
            input.handle_pointer(
                &mut tree,
                &control,
                PointerAction::Move,
                x,
                y_sub_slop,
                1,
                WireModifiers::default(),
            );
            assert_eq!(
                tree.nodes[&sid].scroll.offset.y.0, 0.0,
                "scale={scale}: sub-slop drag should not scroll"
            );

            // Fast upward swipe across 90 logical pt engages drag + momentum.
            let y1 = ((220.0 - 90.0) * scale) as i32;
            input.handle_pointer(
                &mut tree,
                &control,
                PointerAction::Move,
                x,
                y1,
                1,
                WireModifiers::default(),
            );
            let y2 = ((220.0 - 150.0) * scale) as i32;
            input.handle_pointer(
                &mut tree,
                &control,
                PointerAction::Move,
                x,
                y2,
                1,
                WireModifiers::default(),
            );
            let before_up_pt = tree.nodes[&sid].scroll.offset.y.0 / scale;
            assert!((before_up_pt - 150.0).abs() <= 2.0);

            input.handle_pointer(
                &mut tree,
                &control,
                PointerAction::Up,
                x,
                y2,
                1,
                WireModifiers::default(),
            );
            // Should coast further via Momentum, then tap-to-catch stops it cleanly.
            let mut now = Instant::now() + SCROLL_ANIM_FRAME;
            let dl = input.tick_scroll(&mut tree, &control, now);
            assert!(dl.is_some(), "scale={scale}: expected active momentum");
            let coasted_pt = tree.nodes[&sid].scroll.offset.y.0 / scale;
            assert!(
                coasted_pt > before_up_pt + 5.0,
                "scale={scale}: momentum should advance offset"
            );

            // PointerDown catches/stops momentum immediately.
            input.handle_pointer(
                &mut tree,
                &control,
                PointerAction::Down,
                x,
                y2,
                1,
                WireModifiers::default(),
            );
            now += SCROLL_ANIM_FRAME;
            assert!(
                input.tick_scroll(&mut tree, &control, now).is_none(),
                "scale={scale}: PointerDown must stop momentum"
            );
        }
    }

    #[test]
    fn smooth_scroll_tracks_120hz_refresh_cadence() {
        let (mut tree, sid, control, _engine) = make_scroll_tree(1.0);
        let mut input = InputController::new();
        input.set_ui_scale(1.0);
        input.set_refresh_hz(120);
        input.set_smooth_scroll(true);
        assert_eq!(input.scroll_frame_interval(), Duration::from_micros(8333));

        let dy = wheel_axis_to_px(DESK_AXIS_UNIT as i32, 1.0);
        input.handle_wheel(&mut tree, &control, 100, 100, 0, dy, WireModifiers::default());

        let t0 = Instant::now();
        let dl1 = input.tick_scroll(&mut tree, &control, t0 + Duration::from_millis(9));
        assert!(dl1.is_some());
        let mut now = dl1.unwrap();
        let mut frames = 1;
        while let Some(next_dl) = input.tick_scroll(&mut tree, &control, now) {
            assert_eq!(next_dl.saturating_duration_since(now), Duration::from_micros(8333));
            now = next_dl;
            frames += 1;
            assert!(frames < 120, "120 Hz wheel anim failed to converge");
        }
        let final_pt = tree.nodes[&sid].scroll.offset.y.0;
        assert!((final_pt - WHEEL_STEP_LOGICAL_PT).abs() <= 0.6);
    }

    #[test]
    fn nested_scroll_boundary_handoff_respects_scroll_and_non_scroll_zones() {
        let (mut tree, sid, control, _engine) = make_scroll_tree(1.0);
        let mut input = InputController::new();
        input.set_ui_scale(1.0);

        // 1. Scroll view ALREADY AT TOP (offset.y == 0):
        //    - Pulling DOWN past 14pt must trigger handoff (revealing previous app).
        input.handle_pointer(&mut tree, &control, PointerAction::Down, 180, 120, 1, WireModifiers::default());
        input.handle_pointer(&mut tree, &control, PointerAction::Move, 180, 130, 1, WireModifiers::default());
        assert!(input.take_gesture_handoff().is_none(), "below 14pt boundary slop must not hand off");
        input.handle_pointer(&mut tree, &control, PointerAction::Move, 180, 138, 1, WireModifiers::default());
        let req = input.take_gesture_handoff().expect("at-top downward overscroll must hand off");
        assert_eq!((req.start_x, req.start_y), (180, 120));
        input.cancel_for_handoff(&mut tree, &control);

        //    - Dragging UP from top must scroll content normally and NEVER hand off mid-list.
        input.handle_pointer(&mut tree, &control, PointerAction::Down, 180, 220, 1, WireModifiers::default());
        input.handle_pointer(&mut tree, &control, PointerAction::Move, 180, 140, 1, WireModifiers::default());
        assert!(input.take_gesture_handoff().is_none(), "scrolling into content must not hand off");
        assert!(tree.nodes[&sid].scroll.offset.y.0 >= 75.0, "scroll offset must advance normally");
        input.handle_pointer(&mut tree, &control, PointerAction::Up, 180, 140, 1, WireModifiers::default());

        // 2. Continuous overscroll relay from mid-list (offset.y = 40):
        //    - Reaching top with tiny (<18pt) overshoot must NOT accidentally switch apps.
        //    - Continuing to pull past top by >=18pt in the SAME drag relays seamlessly!
        tree.nodes.get_mut(&sid).unwrap().scroll.offset.y = Points(40.0);
        input.handle_pointer(&mut tree, &control, PointerAction::Down, 180, 100, 1, WireModifiers::default());
        input.handle_pointer(&mut tree, &control, PointerAction::Move, 180, 150, 1, WireModifiers::default());
        assert_eq!(tree.nodes[&sid].scroll.offset.y.0, 0.0);
        assert!(
            input.take_gesture_handoff().is_none(),
            "small 10pt overshoot past top must not accidentally hand off"
        );
        input.handle_pointer(&mut tree, &control, PointerAction::Move, 180, 166, 1, WireModifiers::default());
        let relay = input
            .take_gesture_handoff()
            .expect("deliberate >=18pt continuous overscroll past top must relay");
        assert_eq!(relay.start_x, 180);
        assert!((relay.start_y - 140).abs() <= 2, "relay anchor should track boundary crossing");
        input.cancel_for_handoff(&mut tree, &control);

        //    - Same continuous overscroll relay past bottom boundary (max_y = 1700).
        tree.nodes.get_mut(&sid).unwrap().scroll.offset.y = Points(1670.0);
        input.handle_pointer(&mut tree, &control, PointerAction::Down, 180, 220, 1, WireModifiers::default());
        input.handle_pointer(&mut tree, &control, PointerAction::Move, 180, 180, 1, WireModifiers::default());
        assert_eq!(tree.nodes[&sid].scroll.offset.y.0, 1700.0);
        assert!(input.take_gesture_handoff().is_none(), "10pt overshoot past bottom must not hand off yet");
        input.handle_pointer(&mut tree, &control, PointerAction::Move, 180, 164, 1, WireModifiers::default());
        let bottom_relay = input
            .take_gesture_handoff()
            .expect("deliberate >=18pt continuous overscroll past bottom must relay");
        assert_eq!(bottom_relay.start_x, 180);
        input.cancel_for_handoff(&mut tree, &control);

        // 3. Scroll view ALREADY AT BOTTOM (offset.y == max_y = 1700) on Down:
        //    - Pulling UP past 14pt must trigger handoff (revealing next app).
        tree.nodes.get_mut(&sid).unwrap().scroll.offset.y = Points(1700.0);
        input.handle_pointer(&mut tree, &control, PointerAction::Down, 180, 220, 1, WireModifiers::default());
        input.handle_pointer(&mut tree, &control, PointerAction::Move, 180, 200, 1, WireModifiers::default());
        let req = input.take_gesture_handoff().expect("at-bottom upward overscroll must hand off");
        assert_eq!((req.start_x, req.start_y), (180, 220));
        input.cancel_for_handoff(&mut tree, &control);

        // 4. Outer container MouseMove wrapping a `<Scroll>` (e.g. swipe-back shell) must NOT block handoff.
        tree.nodes.get_mut(&ROOT_ID).unwrap().events.set(EventKind::MouseMove, true);
        tree.nodes.get_mut(&sid).unwrap().scroll.offset.y = Points(0.0);
        input.handle_pointer(&mut tree, &control, PointerAction::Down, 180, 120, 1, WireModifiers::default());
        input.handle_pointer(&mut tree, &control, PointerAction::Move, 180, 140, 1, WireModifiers::default());
        assert!(
            input.take_gesture_handoff().is_some(),
            "outer MouseMove wrapper around <Scroll> must not block vertical handoff"
        );
        input.cancel_for_handoff(&mut tree, &control);
        tree.nodes.get_mut(&ROOT_ID).unwrap().events.set(EventKind::MouseMove, false);

        // 5. Non-scrollable view (e.g. Clock / Calculator / media canvas):
        //    - Vertical swipe >= 10pt in either direction hands off immediately.
        {
            let snode = tree.nodes.get_mut(&sid).unwrap();
            snode.scroll.offset.y = Points(0.0);
            snode.scroll.content_size.height = Points(300.0);
        }
        input.handle_pointer(&mut tree, &control, PointerAction::Down, 180, 180, 1, WireModifiers::default());
        input.handle_pointer(&mut tree, &control, PointerAction::Move, 180, 166, 1, WireModifiers::default());
        assert!(input.take_gesture_handoff().is_some(), "non-scrollable view upward swipe must hand off");
        input.cancel_for_handoff(&mut tree, &control);

        // 6. Inner Input / custom MouseMove slider must NEVER be hijacked.
        let inp_id: NodeId = 3;
        let mut inode = ViewNode::new(inp_id, ViewKind::Input);
        inode.parent = Some(sid);
        inode.frame = Bounds {
            origin: Point { x: Points(20.0), y: Points(20.0) },
            size: Size { width: Points(200.0), height: Points(40.0) },
        };
        tree.nodes.insert(inp_id, inode);
        tree.nodes.get_mut(&sid).unwrap().children.push(inp_id);
        input.handle_pointer(&mut tree, &control, PointerAction::Down, 60, 40, 1, WireModifiers::default());
        input.handle_pointer(&mut tree, &control, PointerAction::Move, 60, 120, 1, WireModifiers::default());
        assert!(input.take_gesture_handoff().is_none(), "Input text field must never hand off");
        input.handle_pointer(&mut tree, &control, PointerAction::Up, 60, 120, 1, WireModifiers::default());
    }

    #[test]
    fn slider_touch_and_pointer_dispatch_to_root_without_scroll_hijack() {
        // 1. Verify an inner EventKind::Touch responder inside a `<Scroll>`
        //    is never hijacked into scrolling by diagonal touch or pointer drags.
        let (mut tree, sid, control, _engine) = make_scroll_tree(1.0);
        let track_id: NodeId = 3;
        let mut tnode = ViewNode::new(track_id, ViewKind::View);
        tnode.parent = Some(sid);
        tnode.frame = Bounds {
            origin: Point {
                x: Points(50.0),
                y: Points(100.0),
            },
            size: Size {
                width: Points(200.0),
                height: Points(32.0),
            },
        };
        tnode.events.set(EventKind::Touch, true);
        tree.nodes.insert(track_id, tnode);
        tree.nodes.get_mut(&sid).unwrap().children.push(track_id);

        let mut input = InputController::new();
        input.handle_touch(&mut tree, &control, TouchAction::Down, 7, 100, 116, 0.8);
        input.handle_touch(&mut tree, &control, TouchAction::Move, 7, 180, 180, 0.8);
        input.handle_touch(&mut tree, &control, TouchAction::Up, 7, 180, 180, 0.0);
        assert_eq!(
            tree.nodes[&sid].scroll.offset.y.0, 0.0,
            "diagonal touch drag on EventKind::Touch slider must not scroll outer <Scroll>"
        );

        input.handle_pointer(
            &mut tree,
            &control,
            PointerAction::Down,
            75,
            116,
            1,
            WireModifiers::default(),
        );
        assert!(input.last_down_interactive());
        input.handle_pointer(
            &mut tree,
            &control,
            PointerAction::Move,
            225,
            190,
            1,
            WireModifiers::default(),
        );
        input.handle_pointer(
            &mut tree,
            &control,
            PointerAction::Up,
            225,
            190,
            1,
            WireModifiers::default(),
        );
        assert_eq!(
            tree.nodes[&sid].scroll.offset.y.0, 0.0,
            "diagonal pointer drag on EventKind::Touch slider must not scroll outer <Scroll>"
        );
    }

    #[test]
    fn mouse_down_tracks_release_outside_view_multi_button_and_focus_loss() {
        use nsh_core::element::{
            Component, Interactive, IntoElement, NoEvent, ParentElement, Root, Scope, Styled, view,
        };
        use nsh_core::geometry::px;
        use nsh_engine::{App, CacheOptions, EngineConfig, LocalEngine};
        use std::sync::{Arc, Mutex};

        static LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());
        LOG.lock().unwrap().clear();

        struct MouseTestRoot;
        impl Component for MouseTestRoot {
            type Props = ();
            type Event = NoEvent;

            fn view(_: (), _: Scope<NoEvent>) -> impl IntoElement {
                view()
                    .flex_row()
                    .w(px(400.0))
                    .h(px(300.0))
                    .child(
                        view()
                            .w(px(150.0))
                            .h(px(150.0))
                            .on_mouse_down(|e: &MouseEvent| {
                                LOG.lock().unwrap().push(format!("term:down:{:?}", e.button));
                            })
                            .on_mouse_up(|e: &MouseEvent| {
                                LOG.lock().unwrap().push(format!("term:up:{:?}", e.button));
                            }),
                    )
                    .child(
                        view()
                            .w(px(150.0))
                            .h(px(150.0))
                            .on_mouse_up(|e: &MouseEvent| {
                                LOG.lock().unwrap().push(format!("other:up:{:?}", e.button));
                            }),
                    )
            }
        }

        let viewport = Size { width: Points(400.0), height: Points(300.0) };
        let tree_arc = Arc::new(Mutex::new(ViewTree::new(viewport)));
        let sink = TreeSink::new(Arc::clone(&tree_arc), Arc::new(|| {}));
        let mut cfg = EngineConfig::new(App::Rust(Root::of::<MouseTestRoot>()));
        cfg.viewport = viewport;
        cfg.cache = CacheOptions::off();
        let mut engine = LocalEngine::start(cfg, EwokTextEngine::new(None), sink).expect("start");
        engine.pump();
        let control = engine.control();

        assert!(
            tree_arc.lock().unwrap().has_mouse_down_listener,
            "TreeSink must detect EventKind::MouseDown listener"
        );

        let mut input = InputController::new();
        {
            let mut tree = tree_arc.lock().unwrap();
            // 1. Middle button down on `term` (50, 50), released outside over `other` (200, 50).
            input.handle_pointer(&mut tree, &control, PointerAction::Down, 50, 50, 2, WireModifiers::default());
            assert!(input.last_down_interactive());
            assert_eq!(input.active_pressed_button(), Some(MouseButton::Middle));
            input.handle_pointer(&mut tree, &control, PointerAction::Up, 200, 50, 2, WireModifiers::default());
            assert_eq!(input.active_pressed_button(), None);

            // 2. Left + Right held together; window blur releases both once and suppresses duplicate up.
            input.handle_pointer(&mut tree, &control, PointerAction::Down, 50, 50, 1, WireModifiers::default());
            input.handle_pointer(&mut tree, &control, PointerAction::Down, 50, 50, 3, WireModifiers::default());
            input.handle_window_focus(&mut tree, &control, false);
            input.handle_pointer(&mut tree, &control, PointerAction::Up, 50, 50, 1, WireModifiers::default());
            input.handle_pointer(&mut tree, &control, PointerAction::Up, 50, 50, 3, WireModifiers::default());
        }
        engine.pump();

        let recorded = LOG.lock().unwrap().clone();
        assert_eq!(
            recorded,
            vec![
                "term:down:Some(Middle)",
                "term:up:Some(Middle)",
                "other:up:Some(Middle)",
                "term:down:Some(Left)",
                "term:down:Some(Right)",
                "term:up:Some(Left)",
                "term:up:Some(Right)",
            ]
        );
    }
}
