//! Zero-dependency ARGB8888 2D software canvas for self-drawn native Rust apps.
//!
//! Apps that want a heavier 2D/3D stack (`tiny-skia`, `egui`, `raqote`, etc.)
//! can borrow the raw `&mut [u32]` buffer directly from [`crate::Surface::pixels_mut`].
//! For lightweight self-drawn apps, [`Canvas`] provides fast clipped fills,
//! rounded rectangles, circles, lines, alpha blending, vertical gradients, and
//! a crisp built-in 5x7 ASCII bitmap font.

/// Packs `(a, r, g, b)` channels into an EwokOS Desk `ARGB8888` pixel.
#[inline]
pub const fn argb(a: u8, r: u8, g: u8, b: u8) -> u32 {
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

/// Packs an opaque `(r, g, b)` color (`alpha = 0xFF`) into `ARGB8888`.
#[inline]
pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    argb(0xFF, r, g, b)
}

/// Porter-Duff source-over alpha blend of `src` onto `dst` (`ARGB8888`).
#[inline]
pub const fn blend_over(dst: u32, src: u32) -> u32 {
    let sa = (src >> 24) & 0xFF;
    if sa == 0 {
        return dst;
    }
    if sa == 255 {
        return src;
    }
    let inv = 255 - sa;
    let sr = (src >> 16) & 0xFF;
    let sg = (src >> 8) & 0xFF;
    let sb = src & 0xFF;

    let da = (dst >> 24) & 0xFF;
    let dr = (dst >> 16) & 0xFF;
    let dg = (dst >> 8) & 0xFF;
    let db = dst & 0xFF;

    let oa = sa + ((da * inv + 127) / 255);
    let or = (sr * sa + dr * inv + 127) / 255;
    let og = (sg * sa + dg * inv + 127) / 255;
    let ob = (sb * sa + db * inv + 127) / 255;
    (oa << 24) | (or << 16) | (og << 8) | ob
}

/// Linearly interpolates between two `ARGB8888` colors (`t` in `0..=255`).
#[inline]
pub const fn lerp_color(a: u32, b: u32, t: u8) -> u32 {
    let t = t as u32;
    let inv = 255 - t;
    let ca = (((a >> 24) & 0xFF) * inv + ((b >> 24) & 0xFF) * t + 127) / 255;
    let cr = (((a >> 16) & 0xFF) * inv + ((b >> 16) & 0xFF) * t + 127) / 255;
    let cg = (((a >> 8) & 0xFF) * inv + ((b >> 8) & 0xFF) * t + 127) / 255;
    let cb = ((a & 0xFF) * inv + (b & 0xFF) * t + 127) / 255;
    (ca << 24) | (cr << 16) | (cg << 8) | cb
}

/// Borrowed mutable 2D drawing view over an `ARGB8888` pixel buffer.
pub struct Canvas<'a> {
    pixels: &'a mut [u32],
    width: usize,
    height: usize,
    stride_px: usize,
}

impl<'a> Canvas<'a> {
    /// Creates a canvas view over `pixels` with dimensions `(width, height)`
    /// and row pitch `stride_px` (in `u32` pixels).
    pub fn new(pixels: &'a mut [u32], width: u32, height: u32, stride_px: u32) -> Self {
        Self {
            pixels,
            width: width as usize,
            height: height as usize,
            stride_px: (stride_px as usize).max(width as usize),
        }
    }

    /// Canvas width in pixels.
    pub const fn width(&self) -> u32 {
        self.width as u32
    }

    /// Canvas height in pixels.
    pub const fn height(&self) -> u32 {
        self.height as u32
    }

    /// Fills the entire surface with `color`.
    pub fn clear(&mut self, color: u32) {
        for y in 0..self.height {
            let row = y * self.stride_px;
            if row + self.width <= self.pixels.len() {
                self.pixels[row..row + self.width].fill(color);
            }
        }
    }

    /// Fills the entire surface with a smooth vertical gradient from `top` to `bottom`.
    pub fn fill_vertical_gradient(&mut self, top: u32, bottom: u32) {
        let denom = self.height.saturating_sub(1).max(1);
        for y in 0..self.height {
            let t = ((y * 255) / denom) as u8;
            let c = lerp_color(top, bottom, t);
            let row = y * self.stride_px;
            if row + self.width <= self.pixels.len() {
                self.pixels[row..row + self.width].fill(c);
            }
        }
    }

    /// Sets or alpha-blends a single pixel if inside bounds.
    #[inline]
    pub fn put_pixel(&mut self, x: i32, y: i32, color: u32) {
        if x < 0 || y < 0 {
            return;
        }
        let (ux, uy) = (x as usize, y as usize);
        if ux >= self.width || uy >= self.height {
            return;
        }
        let idx = uy * self.stride_px + ux;
        if let Some(dst) = self.pixels.get_mut(idx) {
            *dst = blend_over(*dst, color);
        }
    }

    /// Fills an axis-aligned rectangle `(x, y, w, h)` with alpha blending.
    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        if w <= 0 || h <= 0 || (color >> 24) == 0 {
            return;
        }
        let x0 = x.max(0) as usize;
        let y0 = y.max(0) as usize;
        let x1 = (x.saturating_add(w)).min(self.width as i32).max(0) as usize;
        let y1 = (y.saturating_add(h)).min(self.height as i32).max(0) as usize;
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let opaque = (color >> 24) == 0xFF;
        for py in y0..y1 {
            let base = py * self.stride_px;
            if base + x1 > self.pixels.len() {
                break;
            }
            if opaque {
                self.pixels[base + x0..base + x1].fill(color);
            } else {
                for dst in &mut self.pixels[base + x0..base + x1] {
                    *dst = blend_over(*dst, color);
                }
            }
        }
    }

    /// Draws a 1px (or `thickness` px) axis-aligned rectangle outline.
    pub fn stroke_rect(&mut self, x: i32, y: i32, w: i32, h: i32, thickness: i32, color: u32) {
        let t = thickness.max(1);
        self.fill_rect(x, y, w, t, color);
        self.fill_rect(x, y + h - t, w, t, color);
        self.fill_rect(x, y + t, t, (h - 2 * t).max(0), color);
        self.fill_rect(x + w - t, y + t, t, (h - 2 * t).max(0), color);
    }

    /// Fills a rounded rectangle with corner radius `radius`.
    pub fn fill_rounded_rect(&mut self, x: i32, y: i32, w: i32, h: i32, radius: i32, color: u32) {
        if w <= 0 || h <= 0 || (color >> 24) == 0 {
            return;
        }
        let r = radius.clamp(0, (w / 2).min(h / 2));
        if r == 0 {
            self.fill_rect(x, y, w, h, color);
            return;
        }
        // Center body
        self.fill_rect(x, y + r, w, h - 2 * r, color);
        // Top & bottom spans with circular corner trimming
        let r_sq = (r as i64) * (r as i64);
        for dy in 0..r {
            let cy = (r - 1 - dy) as i64;
            let mut inset = r;
            for dx in 0..r {
                let cx = (r - 1 - dx) as i64;
                if cx * cx + cy * cy <= r_sq {
                    inset = dx;
                    break;
                }
            }
            let span_w = w - 2 * inset;
            self.fill_rect(x + inset, y + dy, span_w, 1, color);
            self.fill_rect(x + inset, y + h - 1 - dy, span_w, 1, color);
        }
    }

    /// Fills a solid circle centered at `(cx, cy)` with radius `r`.
    pub fn fill_circle(&mut self, cx: i32, cy: i32, r: i32, color: u32) {
        if r <= 0 || (color >> 24) == 0 {
            return;
        }
        let r_sq = (r as i64) * (r as i64);
        for dy in -r..=r {
            let py = cy + dy;
            if py < 0 || py >= self.height as i32 {
                continue;
            }
            let rem = r_sq - (dy as i64) * (dy as i64);
            let span = (rem as f64).sqrt() as i32;
            self.fill_rect(cx - span, py, span * 2 + 1, 1, color);
        }
    }

    /// Draws an ASCII string using the built-in 5x7 bitmap font scaled by `scale`.
    ///
    /// Returns the total advance width in pixels.
    pub fn draw_text(&mut self, x: i32, y: i32, text: &str, scale: i32, color: u32) -> i32 {
        let s = scale.max(1);
        let step_x = 6 * s;
        let step_y = 9 * s;
        let mut cx = x;
        let mut cy = y;
        let mut max_w = 0;

        for ch in text.chars() {
            if ch == '\n' {
                max_w = max_w.max(cx - x);
                cx = x;
                cy += step_y;
                continue;
            }
            let rows = glyph_5x7(ch);
            for (ry, bits) in rows.iter().enumerate() {
                for rx in 0..5 {
                    if (bits & (1 << (4 - rx))) != 0 {
                        self.fill_rect(cx + (rx as i32) * s, cy + (ry as i32) * s, s, s, color);
                    }
                }
            }
            cx += step_x;
        }
        max_w.max(cx - x)
    }
}

/// Compact built-in 5x7 bitmap font for printable ASCII (`0x20..=0x7E`).
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        ' ' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '"' => [0x0A, 0x0A, 0x00, 0x00, 0x00, 0x00, 0x00],
        '#' => [0x0A, 0x1F, 0x0A, 0x0A, 0x1F, 0x0A, 0x00],
        '%' => [0x19, 0x19, 0x02, 0x04, 0x08, 0x13, 0x13],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        '=' => [0x00, 0x00, 0x1F, 0x00, 0x1F, 0x00, 0x00],
        '[' => [0x0E, 0x08, 0x08, 0x08, 0x08, 0x08, 0x0E],
        ']' => [0x0E, 0x02, 0x02, 0x02, 0x02, 0x02, 0x0E],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F],
        '|' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        _ => [0x0E, 0x11, 0x01, 0x06, 0x04, 0x00, 0x04],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_fills_rects_circles_and_text_in_bounds() {
        let mut buf = vec![0u32; 64 * 48];
        let mut c = Canvas::new(&mut buf, 64, 48, 64);
        c.clear(rgb(10, 20, 30));
        assert_eq!(c.width(), 64);
        assert_eq!(c.height(), 48);

        c.fill_rounded_rect(4, 4, 24, 16, 4, argb(0x80, 255, 0, 0));
        c.fill_circle(48, 24, 10, rgb(0, 255, 0));
        let adv = c.draw_text(6, 30, "RUST", 1, rgb(255, 255, 255));
        assert_eq!(adv, 24);
        // Circle center is opaque green.
        assert_eq!(buf[24 * 64 + 48], rgb(0, 255, 0));
        // Corner outside rounded rect stays background.
        assert_eq!(buf[0], rgb(10, 20, 30));
    }
}
