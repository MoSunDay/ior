//! Thin macOS CoreGraphics + CoreText text rasterizer.
//!
//! Renders native SF Pro / PingFang SC typography directly into `ior-cui`'s
//! premultiplied `0xAARRGGBB` (`byteOrder32Little | premultipliedFirst`)
//! [`Canvas`] memory without AppKit views or controls.

use std::ffi::c_void;
use std::ptr;

use crate::canvas::Canvas;
use crate::text::{FontWeight, TextSize, TextStyle};

type CFTypeRef = *const c_void;
type CFStringRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFAttributedStringRef = *const c_void;
type CTFontRef = *const c_void;
type CTLineRef = *const c_void;
type CGColorSpaceRef = *const c_void;
type CGColorRef = *const c_void;
type CGContextRef = *const c_void;
type CGFloat = f64;
type CFIndex = isize;

const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const K_CG_IMAGE_ALPHA_PREMULTIPLIED_FIRST: u32 = 2;
const K_CG_BITMAP_BYTE_ORDER_32_LITTLE: u32 = 2 << 12;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    fn CFRelease(cf: CFTypeRef);
    fn CFStringCreateWithBytes(
        alloc: CFTypeRef,
        bytes: *const u8,
        num_bytes: CFIndex,
        encoding: u32,
        is_external: u8,
    ) -> CFStringRef;
    fn CFDictionaryCreate(
        alloc: CFTypeRef,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        num_values: CFIndex,
        key_cbs: *const c_void,
        val_cbs: *const c_void,
    ) -> CFDictionaryRef;
    fn CFAttributedStringCreate(
        alloc: CFTypeRef,
        text: CFStringRef,
        attrs: CFDictionaryRef,
    ) -> CFAttributedStringRef;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> CGColorSpaceRef;
    fn CGColorSpaceRelease(space: CGColorSpaceRef);
    fn CGColorCreate(space: CGColorSpaceRef, components: *const CGFloat) -> CGColorRef;
    fn CGColorRelease(color: CGColorRef);
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: CGColorSpaceRef,
        bitmap_info: u32,
    ) -> CGContextRef;
    fn CGContextRelease(ctx: CGContextRef);
    fn CGContextSetAllowsAntialiasing(ctx: CGContextRef, allow: bool);
    fn CGContextSetShouldAntialias(ctx: CGContextRef, should: bool);
    fn CGContextSetAllowsFontSmoothing(ctx: CGContextRef, allow: bool);
    fn CGContextSetShouldSmoothFonts(ctx: CGContextRef, should: bool);
    fn CGContextSetTextPosition(ctx: CGContextRef, x: CGFloat, y: CGFloat);
    fn CGContextScaleCTM(ctx: CGContextRef, sx: CGFloat, sy: CGFloat);
}

#[link(name = "CoreText", kind = "framework")]
extern "C" {
    static kCTFontAttributeName: CFStringRef;
    static kCTForegroundColorAttributeName: CFStringRef;
    fn CTFontCreateWithName(name: CFStringRef, size: CGFloat, matrix: *const c_void) -> CTFontRef;
    fn CTLineCreateWithAttributedString(attr: CFAttributedStringRef) -> CTLineRef;
    fn CTLineGetTypographicBounds(
        line: CTLineRef,
        ascent: *mut CGFloat,
        descent: *mut CGFloat,
        leading: *mut CGFloat,
    ) -> CGFloat;
    fn CTLineDraw(line: CTLineRef, ctx: CGContextRef);
}

unsafe fn cf_str(s: &str) -> CFStringRef {
    CFStringCreateWithBytes(
        ptr::null(),
        s.as_ptr(),
        s.len() as CFIndex,
        K_CF_STRING_ENCODING_UTF8,
        0,
    )
}

fn font_postscript_name(weight: FontWeight, mono_digits: bool) -> &'static str {
    if mono_digits {
        return "Menlo-Regular";
    }
    match weight {
        FontWeight::Regular => "PingFangSC-Regular",
        FontWeight::Medium => "PingFangSC-Medium",
        FontWeight::SemiBold => "PingFangSC-Semibold",
        FontWeight::Bold => "PingFangSC-Semibold",
    }
}

unsafe fn build_ct_line(
    text: &str,
    style: TextStyle,
    space: CGColorSpaceRef,
) -> Option<(CTLineRef, CGFloat, CGFloat, CGFloat)> {
    let cf_text = cf_str(text);
    if cf_text.is_null() {
        return None;
    }
    let fname = cf_str(font_postscript_name(style.weight, style.mono_digits));
    let font = CTFontCreateWithName(fname, f64::from(style.size_px), ptr::null());
    CFRelease(fname);
    if font.is_null() {
        CFRelease(cf_text);
        return None;
    }
    let comps: [CGFloat; 4] = [
        f64::from(style.color.r.clamp(0.0, 1.0)),
        f64::from(style.color.g.clamp(0.0, 1.0)),
        f64::from(style.color.b.clamp(0.0, 1.0)),
        f64::from(style.color.a.clamp(0.0, 1.0)),
    ];
    let cg_color = CGColorCreate(space, comps.as_ptr());
    let keys = [
        kCTFontAttributeName as CFTypeRef,
        kCTForegroundColorAttributeName as CFTypeRef,
    ];
    let vals = [font as CFTypeRef, cg_color as CFTypeRef];
    let attrs = CFDictionaryCreate(
        ptr::null(),
        keys.as_ptr(),
        vals.as_ptr(),
        2,
        &kCFTypeDictionaryKeyCallBacks,
        &kCFTypeDictionaryValueCallBacks,
    );
    let attr_str = CFAttributedStringCreate(ptr::null(), cf_text, attrs);
    let line = if attr_str.is_null() {
        ptr::null()
    } else {
        CTLineCreateWithAttributedString(attr_str)
    };
    if !attr_str.is_null() {
        CFRelease(attr_str);
    }
    if !attrs.is_null() {
        CFRelease(attrs);
    }
    CGColorRelease(cg_color);
    CFRelease(font);
    CFRelease(cf_text);
    if line.is_null() {
        return None;
    }
    let mut ascent: CGFloat = 0.0;
    let mut descent: CGFloat = 0.0;
    let mut leading: CGFloat = 0.0;
    let width = CTLineGetTypographicBounds(line, &mut ascent, &mut descent, &mut leading);
    Some((line, width, ascent, descent + leading))
}

/// Measures one UTF-8 line in logical points via CoreText.
pub fn measure_line(text: &str, style: TextStyle) -> Option<TextSize> {
    unsafe {
        let space = CGColorSpaceCreateDeviceRGB();
        if space.is_null() {
            return None;
        }
        let res = build_ct_line(text, style, space).map(|(line, w, asc, desc)| {
            CFRelease(line);
            TextSize {
                width: w.ceil() as f32,
                height: (asc + desc).max(f64::from(style.size_px) * 1.25).ceil() as f32,
            }
        });
        CGColorSpaceRelease(space);
        res
    }
}

/// Draws one UTF-8 line directly into `canvas.pixels` via CoreGraphics/CoreText.
pub fn draw_line(
    canvas: &mut Canvas,
    x: f32,
    y: f32,
    text: &str,
    style: TextStyle,
) -> Option<TextSize> {
    let w = canvas.width as usize;
    let h = canvas.height as usize;
    if w == 0 || h == 0 || canvas.pixels.len() < w * h {
        return None;
    }
    unsafe {
        let space = CGColorSpaceCreateDeviceRGB();
        if space.is_null() {
            return None;
        }
        let ctx = CGBitmapContextCreate(
            canvas.pixels.as_mut_ptr() as *mut c_void,
            w,
            h,
            8,
            w * 4,
            space,
            K_CG_BITMAP_BYTE_ORDER_32_LITTLE | K_CG_IMAGE_ALPHA_PREMULTIPLIED_FIRST,
        );
        if ctx.is_null() {
            CGColorSpaceRelease(space);
            return None;
        }
        CGContextSetAllowsAntialiasing(ctx, true);
        CGContextSetShouldAntialias(ctx, true);
        CGContextSetAllowsFontSmoothing(ctx, true);
        CGContextSetShouldSmoothFonts(ctx, true);
        let s = f64::from(canvas.scale);
        CGContextScaleCTM(ctx, s, s);

        let res = build_ct_line(text, style, space).map(|(line, tw, asc, desc)| {
            // CoreGraphics origin is bottom-left; derive exact logical height
            // from physical pixel height so fractional scales never drift, and
            // center shorter glyphs vertically inside the reported text box.
            let logical_h = (h as f64) / s;
            let text_h = (asc + desc).max(f64::from(style.size_px) * 1.25);
            let extra_top = ((text_h - (asc + desc)).max(0.0)) * 0.5;
            let baseline_y = logical_h - f64::from(y) - extra_top - asc;
            CGContextSetTextPosition(ctx, f64::from(x), baseline_y);
            CTLineDraw(line, ctx);
            CFRelease(line);
            TextSize {
                width: tw.ceil() as f32,
                height: text_h.ceil() as f32,
            }
        });
        CGContextRelease(ctx);
        CGColorSpaceRelease(space);
        res
    }
}
