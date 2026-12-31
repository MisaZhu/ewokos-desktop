/* desk_cache.h — Bounded LRU 9-slice alpha shadow cache for deskd.
 *
 * Pre-renders canonical miniature Gaussian SDF window shadows (~10 KB per
 * distinct (radius, blur, dy, alpha) tuple) into 8-bit alpha masks and blits
 * arbitrary-sized window shadows via 9-slice ARM64 NEON masking with zero
 * per-frame `sqrtf`/`erfc` calls and zero interior overdraw.
 */
#ifndef DESK_CACHE_H
#define DESK_CACHE_H

#include <stdbool.h>
#include <stdint.h>
#include <gfx.h>

/* Draws a Gaussian drop shadow outside the rounded rect `(ox, oy, ow, oh, r)`
 * clipped to `[clip_x0..clip_x1) x [clip_y0..clip_y1)`, using the 8-entry LRU
 * 9-slice alpha mask cache whenever `(ow, oh)` fits the 9-slice geometry and
 * falling back to `dui_draw_shadow_outside_rrect` for tiny shapes. */
void desk_shadow_draw_cached(gfx_t* fb,
        int32_t clip_x0, int32_t clip_y0, int32_t clip_x1, int32_t clip_y1,
        int32_t ox, int32_t oy, int32_t ow, int32_t oh,
        int32_t r, int32_t blur, int32_t dy, uint32_t argb);

/* Pre-builds a 9-slice shadow template into the LRU cache (e.g. on startup or
 * theme switch) so the first frame showing a window incurs 0 ms shadow miss. */
void desk_shadow_prewarm(int32_t r, int32_t blur, int32_t dy, uint32_t argb);

/* Returns the exact outer screen bounding box [out_x0..out_x1) x [out_y0..out_y1)
 * covered by the cached 9-slice shadow for `(ox, oy, ow, oh, r, blur, dy, argb)`,
 * or false if this geometry falls back to uncached SDF shadow rendering. */
bool desk_shadow_bounds(int32_t ox, int32_t oy, int32_t ow, int32_t oh,
        int32_t r, int32_t blur, int32_t dy, uint32_t argb,
        int32_t* out_x0, int32_t* out_y0, int32_t* out_x1, int32_t* out_y1);

/* Fused zero-RMW shadow draw: reads background pixels from `bg_px` (stride
 * `bg_stride_px`), applies the 9-slice shadow mask in registers, and writes
 * directly into `fb` in a single pass. */
void desk_shadow_draw_cached_from_bg(gfx_t* fb,
        const uint32_t* bg_px, int32_t bg_stride_px,
        int32_t clip_x0, int32_t clip_y0, int32_t clip_x1, int32_t clip_y1,
        int32_t ox, int32_t oy, int32_t ow, int32_t oh,
        int32_t r, int32_t blur, int32_t dy, uint32_t argb);

#endif /* DESK_CACHE_H */
