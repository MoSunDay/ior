//! Premultiplied BGRA8888/ARGB8888 software canvas and zero-dependency PNG
//! encoder for cross-platform CUI rendering and automated visual inspection.

use crate::color::{blend_luminous, blend_src_over, premul_to_straight_rgba8, Color};

/// Floating-point rectangle in logical (DIP) coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Constructs a [`RectF`].
#[inline]
pub const fn rect(x: f32, y: f32, w: f32, h: f32) -> RectF {
    RectF { x, y, w, h }
}

/// True when logical point `(px, py)` lies inside `r`.
#[inline]
pub fn rect_contains(r: RectF, px: f32, py: f32) -> bool {
    px >= r.x && py >= r.y && px <= r.x + r.w && py <= r.y + r.h
}

/// Shrinks `r` on all sides by `(dx, dy)` (clamping size to `>= 0`).
#[inline]
pub fn rect_inset(r: RectF, dx: f32, dy: f32) -> RectF {
    RectF {
        x: r.x + dx,
        y: r.y + dy,
        w: (r.w - dx * 2.0).max(0.0),
        h: (r.h - dy * 2.0).max(0.0),
    }
}

/// Physical pixel framebuffer in premultiplied `0xAARRGGBB` word order
/// (little-endian `[B, G, R, A]` bytes).
#[derive(Debug, Clone)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub logical_w: u32,
    pub logical_h: u32,
    pub scale: f32,
    pub pixels: Vec<u32>,
}

/// Allocates a transparent HiDPI canvas for logical size `(logical_w, logical_h)`
/// at `scale` (clamped to `0.75..=3.0`).
pub fn new_canvas(logical_w: u32, logical_h: u32, scale: f32) -> Canvas {
    let s = if scale.is_finite() {
        scale.clamp(0.75, 3.0)
    } else {
        1.0
    };
    let lw = logical_w.max(1);
    let lh = logical_h.max(1);
    let pw = ((lw as f32 * s).round() as u32).max(1);
    let ph = ((lh as f32 * s).round() as u32).max(1);
    Canvas {
        width: pw,
        height: ph,
        logical_w: lw,
        logical_h: lh,
        scale: s,
        pixels: vec![0u32; (pw as usize).saturating_mul(ph as usize)],
    }
}

/// Reuses an existing `Canvas` allocation if dimensions match, clearing to transparent.
pub fn reset_canvas(canvas: &mut Canvas, logical_w: u32, logical_h: u32, scale: f32) {
    let s = if scale.is_finite() {
        scale.clamp(0.75, 3.0)
    } else {
        1.0
    };
    let lw = logical_w.max(1);
    let lh = logical_h.max(1);
    let pw = ((lw as f32 * s).round() as u32).max(1);
    let ph = ((lh as f32 * s).round() as u32).max(1);
    let needed = (pw as usize).saturating_mul(ph as usize);
    canvas.width = pw;
    canvas.height = ph;
    canvas.logical_w = lw;
    canvas.logical_h = lh;
    canvas.scale = s;
    canvas.pixels.clear();
    canvas.pixels.resize(needed, 0);
}

/// Clears all pixels to fully transparent (`0`).
pub fn clear_canvas(canvas: &mut Canvas) {
    canvas.pixels.fill(0);
}

/// Uniformly modulates the entire premultiplied framebuffer by `factor`
/// (`0.0..=1.0`) for true artifact-free fade-in / fade-out transitions.
pub fn scale_canvas_alpha(canvas: &mut Canvas, factor: f32) {
    let f = if factor.is_finite() {
        factor.clamp(0.0, 1.0)
    } else {
        1.0
    };
    if f >= 0.999 {
        return;
    }
    if f <= 0.001 {
        clear_canvas(canvas);
        return;
    }
    let scale = (f * 256.0 + 0.5) as u32;
    for px in &mut canvas.pixels {
        let p = *px;
        if p == 0 {
            continue;
        }
        let a = (((p >> 24) & 0xFF) * scale + 128) >> 8;
        if a == 0 {
            *px = 0;
            continue;
        }
        let r = ((((p >> 16) & 0xFF) * scale + 128) >> 8).min(a);
        let g = ((((p >> 8) & 0xFF) * scale + 128) >> 8).min(a);
        let b = (((p & 0xFF) * scale + 128) >> 8).min(a);
        *px = (a << 24) | (r << 16) | (g << 8) | b;
    }
}

/// Blends straight `color` with coverage `cov` (`0..=1`) at physical pixel `(x, y)`.
#[inline]
pub fn blend_px(canvas: &mut Canvas, x: u32, y: u32, color: Color, cov: f32) {
    if x >= canvas.width || y >= canvas.height || cov <= 0.0002 {
        return;
    }
    let idx = (y as usize) * (canvas.width as usize) + (x as usize);
    canvas.pixels[idx] = blend_src_over(canvas.pixels[idx], color, cov, x, y);
}

/// Adds luminous premultiplied glow at physical pixel `(x, y)`.
#[inline]
pub fn add_luminous_px(canvas: &mut Canvas, x: u32, y: u32, r: f32, g: f32, b: f32, a: f32) {
    if x >= canvas.width || y >= canvas.height {
        return;
    }
    let idx = (y as usize) * (canvas.width as usize) + (x as usize);
    canvas.pixels[idx] = blend_luminous(canvas.pixels[idx], r, g, b, a);
}

/// Returns the canvas pixel memory as little-endian `[B, G, R, A]` bytes.
/// Safe without `unsafe` using fixed `[u8; 4]` chunks that LLVM auto-vectorizes
/// into a single bulk copy on little-endian targets.
pub fn copy_bgra_bytes(canvas: &Canvas, out: &mut Vec<u8>) {
    let byte_len = canvas.pixels.len().saturating_mul(4);
    out.resize(byte_len, 0);
    for (dst, &px) in out
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(canvas.pixels.iter())
    {
        *dst = px.to_le_bytes();
    }
}

/// Exports the canvas into `out` padded or cropped to exact pixel dimensions
/// `(target_w, target_h)` so Wayland `buffer_scale` divisibility invariants
/// (`width_px % scale == 0`) always hold exactly under arbitrary user scaling.
pub fn copy_bgra_bytes_exact(canvas: &Canvas, target_w: u32, target_h: u32, out: &mut Vec<u8>) {
    if canvas.width == target_w && canvas.height == target_h {
        copy_bgra_bytes(canvas, out);
        return;
    }
    let tw = target_w as usize;
    let th = target_h as usize;
    out.clear();
    out.resize(tw.saturating_mul(th).saturating_mul(4), 0);
    let copy_w = (canvas.width as usize).min(tw);
    let copy_h = (canvas.height as usize).min(th);
    let src_w = canvas.width as usize;
    for y in 0..copy_h {
        let src_row = &canvas.pixels[y * src_w..y * src_w + copy_w];
        let dst_off = y * tw * 4;
        let dst_row = &mut out[dst_off..dst_off + copy_w * 4];
        for (dst, &px) in dst_row
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(src_row.iter())
        {
            *dst = px.to_le_bytes();
        }
    }
}

/// Composites `src` over a solid opaque background `bg` into a fresh `Canvas`
/// (useful for generating readable side-by-side dark/light preview galleries).
pub fn flatten_over_bg(src: &Canvas, bg: Color) -> Canvas {
    let mut out = new_canvas(src.logical_w, src.logical_h, src.scale);
    out.width = src.width;
    out.height = src.height;
    out.pixels.resize(src.pixels.len(), 0);
    let bg_solid = crate::color::pack_premul(Color { a: 1.0, ..bg });
    for y in 0..src.height {
        for x in 0..src.width {
            let idx = (y as usize) * (src.width as usize) + (x as usize);
            let px = src.pixels[idx];
            let sa = ((px >> 24) & 0xFF) as f32 / 255.0;
            if sa <= 0.0002 {
                out.pixels[idx] = bg_solid;
            } else if sa >= 0.9995 {
                out.pixels[idx] = px;
            } else {
                let (sr, sg, sb, _) = crate::color::unpack_premul(px);
                let inv = 1.0 - sa;
                let r = ((sr + bg.r * inv).clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
                let g = ((sg + bg.g * inv).clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
                let b = ((sb + bg.b * inv).clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
                out.pixels[idx] = (255u32 << 24) | (r << 16) | (g << 8) | b;
            }
        }
    }
    out
}

/// Encodes `canvas` as a valid standard RGBA8 PNG using zero-dependency
/// uncompressed zlib stored blocks (fast, deterministic, works everywhere).
pub fn encode_png(canvas: &Canvas) -> Vec<u8> {
    let w = canvas.width;
    let h = canvas.height;
    let row_bytes = 1 + (w as usize) * 4;
    let mut raw = Vec::with_capacity(row_bytes * (h as usize));
    for y in 0..h {
        raw.push(0u8); // filter type 0 (None)
        let row_start = (y as usize) * (w as usize);
        for x in 0..w {
            let rgba = premul_to_straight_rgba8(canvas.pixels[row_start + (x as usize)]);
            raw.extend_from_slice(&rgba);
        }
    }

    let zlib = zlib_stored(&raw);
    let mut png = Vec::with_capacity(64 + zlib.len());
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&w.to_be_bytes());
    ihdr[4..8].copy_from_slice(&h.to_be_bytes());
    ihdr[8] = 8; // 8-bit depth
    ihdr[9] = 6; // RGBA color type
    write_png_chunk(&mut png, b"IHDR", &ihdr);
    write_png_chunk(&mut png, b"IDAT", &zlib);
    write_png_chunk(&mut png, b"IEND", &[]);
    png
}

fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let max_block = 65_535usize;
    let num_blocks = data.len().div_ceil(max_block).max(1);
    let mut out = Vec::with_capacity(2 + data.len() + num_blocks * 5 + 4);
    out.push(0x78); // CMF: deflate, 32K window
    out.push(0x01); // FLG: no dict, check bits valid

    if data.is_empty() {
        out.push(0x01);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    } else {
        let mut offset = 0usize;
        while offset < data.len() {
            let end = (offset + max_block).min(data.len());
            let is_last = end == data.len();
            let len = (end - offset) as u16;
            out.push(if is_last { 0x01 } else { 0x00 });
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(!len).to_le_bytes());
            out.extend_from_slice(&data[offset..end]);
            offset = end;
        }
    }

    let adler = adler32(data);
    out.extend_from_slice(&adler.to_be_bytes());
    out
}

fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65_521;
    let mut a = 1u32;
    let mut b = 0u32;
    for &byte in data {
        a = (a + u32::from(byte)) % MOD;
        b = (b + a) % MOD;
    }
    (b << 16) | a
}

fn write_png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(payload);
    let crc = crc32_png(tag, payload);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn crc32_png(tag: &[u8; 4], payload: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in tag.iter().chain(payload.iter()) {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320u32 & mask);
        }
    }
    !crc
}
