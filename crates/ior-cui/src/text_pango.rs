//! Thin Linux PangoCairo text rasterizer loaded dynamically via `dlopen`.
//!
//! Renders crisp antialiased CJK / Latin / Emoji onto `ior-cui`'s premultiplied
//! `ARGB32` [`Canvas`] buffer without GTK or widget toolkits. Short monochrome
//! runs reuse the bounded thread-local [`crate::text_glyph_cache`] alpha-mask
//! cache, while unified 2-weight mapping (`400` / `700`) avoids mapping a third
//! `NotoSansCJK-Medium.ttc` font file.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_char, c_double, c_int, c_void, CString};
use std::ptr;
use std::sync::OnceLock;

use crate::canvas::Canvas;
use crate::text::{FontWeight, TextSize, TextStyle};
use crate::text_glyph_cache::{
    self, clear_text_caches, insert_and_blit, is_cacheable_text, trim_alpha_mask, try_blit_cached,
    unified_weight_code,
};

const RTLD_LAZY: c_int = 1;
const RTLD_LOCAL: c_int = 0;
const CAIRO_FORMAT_ARGB32: c_int = 0;
const CAIRO_FORMAT_A8: c_int = 2;
const PANGO_SCALE: c_double = 1024.0;
const MASK_PAD_PX: i32 = 3;
const MASK_MAX_W: u32 = 1024;
const MASK_MAX_H: u32 = 192;
const MASK_MIN_SCRATCH_W: u32 = 512;
const MASK_MIN_SCRATCH_H: u32 = 96;

extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

type CairoSurfaceForDataFn =
    unsafe extern "C" fn(*mut u8, c_int, c_int, c_int, c_int) -> *mut c_void;
type CairoSurfaceCreateFn = unsafe extern "C" fn(c_int, c_int, c_int) -> *mut c_void;
type CairoSurfaceVoidFn = unsafe extern "C" fn(*mut c_void);
type CairoCreateFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type CairoDestroyFn = unsafe extern "C" fn(*mut c_void);
type CairoScaleFn = unsafe extern "C" fn(*mut c_void, c_double, c_double);
type CairoMoveToFn = unsafe extern "C" fn(*mut c_void, c_double, c_double);
type CairoSetRgbaFn = unsafe extern "C" fn(*mut c_void, c_double, c_double, c_double, c_double);
type PangoCreateLayoutFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type PangoShowLayoutFn = unsafe extern "C" fn(*mut c_void, *mut c_void);
type PangoDescFromStrFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type PangoDescSetWeightFn = unsafe extern "C" fn(*mut c_void, c_int);
type PangoDescSetAbsSizeFn = unsafe extern "C" fn(*mut c_void, c_double);
type PangoDescFreeFn = unsafe extern "C" fn(*mut c_void);
type PangoLayoutSetDescFn = unsafe extern "C" fn(*mut c_void, *const c_void);
type PangoLayoutSetTextFn = unsafe extern "C" fn(*mut c_void, *const c_char, c_int);
type PangoLayoutGetSizeFn = unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int);
type GObjectUnrefFn = unsafe extern "C" fn(*mut c_void);

struct PangoCairoApi {
    cairo_image_surface_create_for_data: CairoSurfaceForDataFn,
    cairo_image_surface_create: CairoSurfaceCreateFn,
    cairo_surface_flush: CairoSurfaceVoidFn,
    cairo_surface_mark_dirty: CairoSurfaceVoidFn,
    cairo_surface_destroy: CairoSurfaceVoidFn,
    cairo_create: CairoCreateFn,
    cairo_destroy: CairoDestroyFn,
    cairo_scale: CairoScaleFn,
    cairo_move_to: CairoMoveToFn,
    cairo_set_source_rgba: CairoSetRgbaFn,
    pango_cairo_create_layout: PangoCreateLayoutFn,
    pango_cairo_show_layout: PangoShowLayoutFn,
    pango_font_description_from_string: PangoDescFromStrFn,
    pango_font_description_set_weight: PangoDescSetWeightFn,
    pango_font_description_set_absolute_size: PangoDescSetAbsSizeFn,
    pango_font_description_free: PangoDescFreeFn,
    pango_layout_set_font_description: PangoLayoutSetDescFn,
    pango_layout_set_text: PangoLayoutSetTextFn,
    pango_layout_get_size: PangoLayoutGetSizeFn,
    g_object_unref: GObjectUnrefFn,
}

unsafe impl Sync for PangoCairoApi {}
unsafe impl Send for PangoCairoApi {}

static API: OnceLock<Option<PangoCairoApi>> = OnceLock::new();

fn api() -> Option<&'static PangoCairoApi> {
    API.get_or_init(load_api).as_ref()
}

/// True when `libpangocairo-1.0` + `libcairo` loaded cleanly at runtime.
pub fn is_available() -> bool {
    api().is_some()
}

unsafe fn open_any(names: &[&[u8]]) -> *mut c_void {
    for &name in names {
        let h = dlopen(name.as_ptr() as *const c_char, RTLD_LAZY | RTLD_LOCAL);
        if !h.is_null() {
            return h;
        }
    }
    ptr::null_mut()
}

unsafe fn load_sym<T: Copy>(h: *mut c_void, sym: &[u8]) -> Option<T> {
    let p = dlsym(h, sym.as_ptr() as *const c_char);
    if p.is_null() {
        return None;
    }
    Some(std::mem::transmute_copy(&p))
}

fn load_api() -> Option<PangoCairoApi> {
    unsafe {
        let h_cairo = open_any(&[b"libcairo.so.2\0", b"libcairo.so\0"]);
        let h_pc = open_any(&[b"libpangocairo-1.0.so.0\0", b"libpangocairo-1.0.so\0"]);
        let h_pango = open_any(&[b"libpango-1.0.so.0\0", b"libpango-1.0.so\0"]);
        let h_gobj = open_any(&[b"libgobject-2.0.so.0\0", b"libgobject-2.0.so\0"]);
        if h_cairo.is_null() || h_pc.is_null() || h_pango.is_null() || h_gobj.is_null() {
            return None;
        }
        Some(PangoCairoApi {
            cairo_image_surface_create_for_data: load_sym(
                h_cairo,
                b"cairo_image_surface_create_for_data\0",
            )?,
            cairo_image_surface_create: load_sym(h_cairo, b"cairo_image_surface_create\0")?,
            cairo_surface_flush: load_sym(h_cairo, b"cairo_surface_flush\0")?,
            cairo_surface_mark_dirty: load_sym(h_cairo, b"cairo_surface_mark_dirty\0")?,
            cairo_surface_destroy: load_sym(h_cairo, b"cairo_surface_destroy\0")?,
            cairo_create: load_sym(h_cairo, b"cairo_create\0")?,
            cairo_destroy: load_sym(h_cairo, b"cairo_destroy\0")?,
            cairo_scale: load_sym(h_cairo, b"cairo_scale\0")?,
            cairo_move_to: load_sym(h_cairo, b"cairo_move_to\0")?,
            cairo_set_source_rgba: load_sym(h_cairo, b"cairo_set_source_rgba\0")?,
            pango_cairo_create_layout: load_sym(h_pc, b"pango_cairo_create_layout\0")?,
            pango_cairo_show_layout: load_sym(h_pc, b"pango_cairo_show_layout\0")?,
            pango_font_description_from_string: load_sym(
                h_pango,
                b"pango_font_description_from_string\0",
            )?,
            pango_font_description_set_weight: load_sym(
                h_pango,
                b"pango_font_description_set_weight\0",
            )?,
            pango_font_description_set_absolute_size: load_sym(
                h_pango,
                b"pango_font_description_set_absolute_size\0",
            )?,
            pango_font_description_free: load_sym(h_pango, b"pango_font_description_free\0")?,
            pango_layout_set_font_description: load_sym(
                h_pango,
                b"pango_layout_set_font_description\0",
            )?,
            pango_layout_set_text: load_sym(h_pango, b"pango_layout_set_text\0")?,
            pango_layout_get_size: load_sym(h_pango, b"pango_layout_get_size\0")?,
            g_object_unref: load_sym(h_gobj, b"g_object_unref\0")?,
        })
    }
}

/// Unifies CJK/Mono weights onto two concrete font faces (`400` and `700`) so
/// `NotoSansCJK-Medium.ttc` (~9 MiB RSS) is never mapped while preserving clear
/// hierarchy between body/candidates and headings/preedit/indices.
fn pango_weight(w: FontWeight) -> c_int {
    match w {
        FontWeight::Regular | FontWeight::Medium => 400,
        FontWeight::SemiBold | FontWeight::Bold => 700,
    }
}

fn font_family_cstring(mono_digits: bool) -> CString {
    if mono_digits {
        CString::new("Noto Sans Mono, Noto Sans CJK SC, Sans").expect("no nul")
    } else {
        CString::new("Noto Sans CJK SC, PingFang SC, Inter, Sans").expect("no nul")
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct FontKey {
    weight: u8,
    size_q: u16,
    mono: bool,
}

struct FontDescCache {
    map: HashMap<FontKey, *mut c_void>,
}

impl Drop for FontDescCache {
    fn drop(&mut self) {
        if let Some(a) = api() {
            for (_, desc) in self.map.drain() {
                if !desc.is_null() {
                    unsafe { (a.pango_font_description_free)(desc) };
                }
            }
        }
    }
}

fn font_key(style: TextStyle) -> FontKey {
    FontKey {
        weight: unified_weight_code(style.weight),
        size_q: (style.size_px.clamp(6.0, 72.0) * 10.0).round() as u16,
        mono: style.mono_digits,
    }
}

unsafe fn cached_font_desc(a: &PangoCairoApi, style: TextStyle) -> *mut c_void {
    let key = font_key(style);
    FONT_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some(&ptr) = cache.map.get(&key) {
            return ptr;
        }
        let fam = font_family_cstring(style.mono_digits);
        let desc = (a.pango_font_description_from_string)(fam.as_ptr());
        if !desc.is_null() {
            (a.pango_font_description_set_weight)(desc, pango_weight(style.weight));
            (a.pango_font_description_set_absolute_size)(
                desc,
                f64::from(style.size_px) * PANGO_SCALE,
            );
            cache.map.insert(key, desc);
        }
        desc
    })
}

unsafe fn configure_layout(
    a: &PangoCairoApi,
    layout: *mut c_void,
    text: &str,
    style: TextStyle,
) -> TextSize {
    let desc = cached_font_desc(a, style);
    if !desc.is_null() {
        (a.pango_layout_set_font_description)(layout, desc);
    }
    let len = text.len().min(i32::MAX as usize) as c_int;
    (a.pango_layout_set_text)(layout, text.as_ptr() as *const c_char, len);
    let mut pw: c_int = 0;
    let mut ph: c_int = 0;
    (a.pango_layout_get_size)(layout, &mut pw, &mut ph);
    TextSize {
        width: (f64::from(pw) / PANGO_SCALE).ceil() as f32,
        height: (f64::from(ph) / PANGO_SCALE).ceil() as f32,
    }
}

const MEASURE_CACHE_MAX: usize = 512;

struct MeasureCache {
    buckets: HashMap<FontKey, HashMap<String, TextSize>>,
    count: usize,
}

struct MeasureScratch {
    surf: *mut c_void,
    cr: *mut c_void,
    layout: *mut c_void,
}

impl Drop for MeasureScratch {
    fn drop(&mut self) {
        if let Some(a) = api() {
            unsafe {
                if !self.layout.is_null() {
                    (a.g_object_unref)(self.layout);
                }
                if !self.cr.is_null() {
                    (a.cairo_destroy)(self.cr);
                }
                if !self.surf.is_null() {
                    (a.cairo_surface_destroy)(self.surf);
                }
            }
        }
    }
}

struct MaskScratch {
    width: u32,
    height: u32,
    stride: usize,
    scale_bits: u32,
    surf: *mut c_void,
    cr: *mut c_void,
    layout: *mut c_void,
    buf: Box<[u8]>,
}

impl Drop for MaskScratch {
    fn drop(&mut self) {
        if let Some(a) = api() {
            unsafe {
                if !self.layout.is_null() {
                    (a.g_object_unref)(self.layout);
                }
                if !self.cr.is_null() {
                    (a.cairo_destroy)(self.cr);
                }
                if !self.surf.is_null() {
                    (a.cairo_surface_destroy)(self.surf);
                }
            }
        }
    }
}

struct ActiveTextBatch {
    pixels_ptr: usize,
    width: u32,
    height: u32,
    scale_bits: u32,
    surf: *mut c_void,
    cr: *mut c_void,
    layout: *mut c_void,
}

impl Drop for ActiveTextBatch {
    fn drop(&mut self) {
        if let Some(a) = api() {
            unsafe {
                if !self.layout.is_null() {
                    (a.g_object_unref)(self.layout);
                }
                if !self.surf.is_null() {
                    (a.cairo_surface_flush)(self.surf);
                }
                if !self.cr.is_null() {
                    (a.cairo_destroy)(self.cr);
                }
                if !self.surf.is_null() {
                    (a.cairo_surface_destroy)(self.surf);
                }
            }
        }
    }
}

thread_local! {
    static FONT_CACHE: RefCell<FontDescCache> = RefCell::new(FontDescCache { map: HashMap::new() });
    static MEASURE_SCRATCH: RefCell<Option<MeasureScratch>> = const { RefCell::new(None) };
    static MASK_SCRATCH: RefCell<Option<MaskScratch>> = const { RefCell::new(None) };
    static MEASURE_CACHE: RefCell<MeasureCache> = RefCell::new(MeasureCache {
        buckets: HashMap::new(),
        count: 0,
    });
    static ACTIVE_BATCH: RefCell<Option<ActiveTextBatch>> = const { RefCell::new(None) };
}

/// Clears thread-local text measurement, glyph-run alpha mask, and scratch
/// Cairo surfaces so idle memory trim can return scratch buffers to the OS.
pub fn clear_caches() {
    clear_text_caches();
    MEASURE_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        cache.buckets.clear();
        cache.buckets.shrink_to_fit();
        cache.count = 0;
    });
    MASK_SCRATCH.with(|cell| {
        *cell.borrow_mut() = None;
    });
    MEASURE_SCRATCH.with(|cell| {
        *cell.borrow_mut() = None;
    });
}

/// Runs `f` with a lazily materialized Cairo/Pango batch context bound to
/// `canvas`. When every `draw_line` inside `f` hits or populates the alpha-mask
/// cache, zero Cairo canvas surfaces are created or flushed.
pub fn with_text_frame<R>(canvas: &mut Canvas, f: impl FnOnce(&mut Canvas) -> R) -> R {
    if api().is_none() || canvas.width == 0 || canvas.height == 0 {
        return f(canvas);
    }
    struct BatchGuard;
    impl Drop for BatchGuard {
        fn drop(&mut self) {
            ACTIVE_BATCH.with(|cell| {
                *cell.borrow_mut() = None;
            });
        }
    }
    ACTIVE_BATCH.with(|cell| {
        *cell.borrow_mut() = Some(ActiveTextBatch {
            pixels_ptr: canvas.pixels.as_ptr() as usize,
            width: canvas.width,
            height: canvas.height,
            scale_bits: canvas.scale.to_bits(),
            surf: ptr::null_mut(),
            cr: ptr::null_mut(),
            layout: ptr::null_mut(),
        });
    });
    let _guard = BatchGuard;
    f(canvas)
}

unsafe fn ensure_batch_live(
    a: &PangoCairoApi,
    b: &mut ActiveTextBatch,
    canvas: &mut Canvas,
) -> bool {
    if !b.layout.is_null() {
        return true;
    }
    let w = canvas.width as c_int;
    let h = canvas.height as c_int;
    let Some(stride) = w.checked_mul(4) else {
        return false;
    };
    if w <= 0 || h <= 0 || canvas.pixels.len() < (w as usize) * (h as usize) {
        return false;
    }
    let surf = (a.cairo_image_surface_create_for_data)(
        canvas.pixels.as_mut_ptr() as *mut u8,
        CAIRO_FORMAT_ARGB32,
        w,
        h,
        stride,
    );
    if surf.is_null() {
        return false;
    }
    let cr = (a.cairo_create)(surf);
    if cr.is_null() {
        (a.cairo_surface_destroy)(surf);
        return false;
    }
    let s = f64::from(canvas.scale);
    (a.cairo_scale)(cr, s, s);
    let layout = (a.pango_cairo_create_layout)(cr);
    if layout.is_null() {
        (a.cairo_destroy)(cr);
        (a.cairo_surface_destroy)(surf);
        return false;
    }
    b.surf = surf;
    b.cr = cr;
    b.layout = layout;
    true
}

fn create_mask_scratch(a: &PangoCairoApi, w: u32, h: u32, scale: f32) -> Option<MaskScratch> {
    let alloc_w = w.clamp(MASK_MIN_SCRATCH_W, MASK_MAX_W);
    let alloc_h = h.clamp(MASK_MIN_SCRATCH_H, MASK_MAX_H);
    let stride = ((alloc_w as usize) + 3) & !3;
    let mut buf = vec![0u8; stride.checked_mul(alloc_h as usize)?].into_boxed_slice();
    unsafe {
        let surf = (a.cairo_image_surface_create_for_data)(
            buf.as_mut_ptr(),
            CAIRO_FORMAT_A8,
            alloc_w as c_int,
            alloc_h as c_int,
            stride as c_int,
        );
        if surf.is_null() {
            return None;
        }
        let cr = (a.cairo_create)(surf);
        if cr.is_null() {
            (a.cairo_surface_destroy)(surf);
            return None;
        }
        let s = f64::from(scale);
        (a.cairo_scale)(cr, s, s);
        (a.cairo_set_source_rgba)(cr, 1.0, 1.0, 1.0, 1.0);
        let layout = (a.pango_cairo_create_layout)(cr);
        if layout.is_null() {
            (a.cairo_destroy)(cr);
            (a.cairo_surface_destroy)(surf);
            return None;
        }
        Some(MaskScratch {
            width: alloc_w,
            height: alloc_h,
            stride,
            scale_bits: scale.to_bits(),
            surf,
            cr,
            layout,
            buf,
        })
    }
}

fn rasterize_alpha_mask(
    a: &PangoCairoApi,
    text: &str,
    style: TextStyle,
    scale: f32,
) -> Option<text_glyph_cache::GlyphRunMask> {
    let est = measure_line(text, style)?;
    let req_w = ((est.width * scale).ceil() as i32 + MASK_PAD_PX * 2).max(1) as u32;
    let req_h = ((est.height * scale).ceil() as i32 + MASK_PAD_PX * 2).max(1) as u32;
    if req_w > MASK_MAX_W || req_h > MASK_MAX_H {
        return None;
    }
    let scale_bits = scale.to_bits();
    MASK_SCRATCH.with(|slot| {
        let mut guard = slot.borrow_mut();
        let needs_new = match guard.as_ref() {
            Some(sc) => sc.width < req_w || sc.height < req_h || sc.scale_bits != scale_bits,
            None => true,
        };
        if needs_new {
            *guard = None;
            *guard = create_mask_scratch(a, req_w, req_h, scale);
        }
        let sc = guard.as_mut()?;
        let rw = req_w as usize;
        let rh = req_h as usize;
        for y in 0..rh {
            let off = y * sc.stride;
            sc.buf[off..off + rw].fill(0);
        }
        unsafe {
            (a.cairo_surface_mark_dirty)(sc.surf);
            let pad_dip = f64::from(MASK_PAD_PX) / f64::from(scale);
            (a.cairo_move_to)(sc.cr, pad_dip, pad_dip);
            let sz = configure_layout(a, sc.layout, text, style);
            (a.pango_cairo_show_layout)(sc.cr, sc.layout);
            (a.cairo_surface_flush)(sc.surf);
            Some(trim_alpha_mask(
                &sc.buf,
                sc.stride,
                rw,
                rh,
                MASK_PAD_PX as i16,
                sz,
            ))
        }
    })
}

/// Measures one UTF-8 line in logical DIP units using a bounded zero-allocation
/// lookup cache backed by a reusable PangoLayout scratch surface.
pub fn measure_line(text: &str, style: TextStyle) -> Option<TextSize> {
    let fk = font_key(style);
    let cached = MEASURE_CACHE.with(|cell| {
        let cache = cell.borrow();
        cache.buckets.get(&fk).and_then(|m| m.get(text)).copied()
    });
    if cached.is_some() {
        return cached;
    }
    let a = api()?;
    let sz = MEASURE_SCRATCH.with(|slot| {
        let mut guard = slot.borrow_mut();
        if guard.is_none() {
            unsafe {
                let surf = (a.cairo_image_surface_create)(CAIRO_FORMAT_ARGB32, 1, 1);
                if surf.is_null() {
                    return None;
                }
                let cr = (a.cairo_create)(surf);
                if cr.is_null() {
                    (a.cairo_surface_destroy)(surf);
                    return None;
                }
                let layout = (a.pango_cairo_create_layout)(cr);
                if layout.is_null() {
                    (a.cairo_destroy)(cr);
                    (a.cairo_surface_destroy)(surf);
                    return None;
                }
                *guard = Some(MeasureScratch { surf, cr, layout });
            }
        }
        let sc = guard.as_ref()?;
        unsafe { Some(configure_layout(a, sc.layout, text, style)) }
    })?;
    MEASURE_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if cache.count >= MEASURE_CACHE_MAX {
            cache.buckets.clear();
            cache.count = 0;
        }
        let bucket = cache.buckets.entry(fk).or_default();
        if bucket.insert(text.to_string(), sz).is_none() {
            cache.count += 1;
        }
    });
    Some(sz)
}

/// Draws one UTF-8 line onto `canvas.pixels` with HiDPI scaling, checking the
/// bounded alpha-mask cache first before falling back to PangoCairo.
pub fn draw_line(
    canvas: &mut Canvas,
    x: f32,
    y: f32,
    text: &str,
    style: TextStyle,
) -> Option<TextSize> {
    if let Some(sz) = try_blit_cached(canvas, x, y, text, style) {
        return Some(sz);
    }
    let a = api()?;
    if is_cacheable_text(text) {
        if let Some(mask) = rasterize_alpha_mask(a, text, style, canvas.scale) {
            return Some(insert_and_blit(canvas, x, y, text, style, mask));
        }
    }

    let ptr_addr = canvas.pixels.as_ptr() as usize;
    let scale_bits = canvas.scale.to_bits();
    let batched = ACTIVE_BATCH.with(|cell| {
        let mut guard = cell.borrow_mut();
        let b = guard.as_mut()?;
        if b.pixels_ptr != ptr_addr
            || b.width != canvas.width
            || b.height != canvas.height
            || b.scale_bits != scale_bits
        {
            return None;
        }
        unsafe {
            if !ensure_batch_live(a, b, canvas) {
                return None;
            }
            (a.cairo_surface_mark_dirty)(b.surf);
            (a.cairo_set_source_rgba)(
                b.cr,
                f64::from(style.color.r.clamp(0.0, 1.0)),
                f64::from(style.color.g.clamp(0.0, 1.0)),
                f64::from(style.color.b.clamp(0.0, 1.0)),
                f64::from(style.color.a.clamp(0.0, 1.0)),
            );
            (a.cairo_move_to)(b.cr, f64::from(x), f64::from(y));
            let sz = configure_layout(a, b.layout, text, style);
            (a.pango_cairo_show_layout)(b.cr, b.layout);
            (a.cairo_surface_flush)(b.surf);
            Some(sz)
        }
    });
    if batched.is_some() {
        return batched;
    }

    draw_line_direct(a, canvas, x, y, text, style)
}

fn draw_line_direct(
    a: &PangoCairoApi,
    canvas: &mut Canvas,
    x: f32,
    y: f32,
    text: &str,
    style: TextStyle,
) -> Option<TextSize> {
    let w = canvas.width as c_int;
    let h = canvas.height as c_int;
    let stride = w.checked_mul(4)?;
    if w <= 0 || h <= 0 || canvas.pixels.len() < (w as usize) * (h as usize) {
        return None;
    }
    unsafe {
        let surf = (a.cairo_image_surface_create_for_data)(
            canvas.pixels.as_mut_ptr() as *mut u8,
            CAIRO_FORMAT_ARGB32,
            w,
            h,
            stride,
        );
        if surf.is_null() {
            return None;
        }
        let cr = (a.cairo_create)(surf);
        if cr.is_null() {
            (a.cairo_surface_destroy)(surf);
            return None;
        }
        let s = f64::from(canvas.scale);
        (a.cairo_scale)(cr, s, s);
        (a.cairo_set_source_rgba)(
            cr,
            f64::from(style.color.r.clamp(0.0, 1.0)),
            f64::from(style.color.g.clamp(0.0, 1.0)),
            f64::from(style.color.b.clamp(0.0, 1.0)),
            f64::from(style.color.a.clamp(0.0, 1.0)),
        );
        (a.cairo_move_to)(cr, f64::from(x), f64::from(y));
        let layout = (a.pango_cairo_create_layout)(cr);
        let size = if layout.is_null() {
            None
        } else {
            let sz = configure_layout(a, layout, text, style);
            (a.pango_cairo_show_layout)(cr, layout);
            (a.g_object_unref)(layout);
            Some(sz)
        };
        (a.cairo_surface_flush)(surf);
        (a.cairo_destroy)(cr);
        (a.cairo_surface_destroy)(surf);
        size
    }
}
