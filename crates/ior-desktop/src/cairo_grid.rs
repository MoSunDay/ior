//! Logical-coordinate screenshot capture (`grim -s 1`), Cairo coordinate grid
//! overlay, and Set-of-Marks (`--som`) bounding-box renderer.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::a11y::SomBox;
use crate::input_parse::{has_flag, parse_region_spec, RegionRect};
use crate::json::{json_obj, to_json, JsonVal};

#[cfg(target_os = "linux")]
use crate::cairo_ffi;

pub fn make_temp_desktop_path(prefix: &str, ext: &str) -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    format!("/tmp/{prefix}-{}-{ms}{ext}", std::process::id())
}

#[cfg(target_os = "linux")]
pub fn read_png_dimensions(path: &str) -> Option<(i32, i32)> {
    let cs = std::ffi::CString::new(path).ok()?;
    unsafe {
        let surf = cairo_ffi::cairo_image_surface_create_from_png(cs.as_ptr());
        if cairo_ffi::cairo_surface_status(surf) != cairo_ffi::CAIRO_STATUS_SUCCESS {
            cairo_ffi::cairo_surface_destroy(surf);
            return None;
        }
        let w = cairo_ffi::cairo_image_surface_get_width(surf);
        let h = cairo_ffi::cairo_image_surface_get_height(surf);
        cairo_ffi::cairo_surface_destroy(surf);
        (w > 0 && h > 0).then_some((w, h))
    }
}

#[cfg(not(target_os = "linux"))]
pub fn read_png_dimensions(_: &str) -> Option<(i32, i32)> {
    None
}

#[cfg(target_os = "linux")]
pub fn draw_coordinate_grid_on_png(path: &str, origin_x: i32, origin_y: i32) -> Option<(i32, i32)> {
    let cs = std::ffi::CString::new(path).ok()?;
    unsafe {
        let surf = cairo_ffi::cairo_image_surface_create_from_png(cs.as_ptr());
        if cairo_ffi::cairo_surface_status(surf) != cairo_ffi::CAIRO_STATUS_SUCCESS {
            cairo_ffi::cairo_surface_destroy(surf);
            return None;
        }
        let w = cairo_ffi::cairo_image_surface_get_width(surf);
        let h = cairo_ffi::cairo_image_surface_get_height(surf);
        let cr = cairo_ffi::cairo_create(surf);
        cairo_ffi::cairo_select_font_face(
            cr,
            c"Sans".as_ptr(),
            cairo_ffi::CAIRO_FONT_SLANT_NORMAL,
            cairo_ffi::CAIRO_FONT_WEIGHT_BOLD,
        );
        cairo_ffi::cairo_set_font_size(cr, 12.0);
        cairo_ffi::cairo_set_line_width(cr, 1.0);
        cairo_ffi::cairo_set_source_rgba(cr, 0.0, 0.85, 1.0, 0.22);
        for x in (100..w).step_by(100).filter(|x| x % 200 != 0) {
            cairo_ffi::cairo_move_to(cr, f64::from(x) + 0.5, 0.0);
            cairo_ffi::cairo_line_to(cr, f64::from(x) + 0.5, f64::from(h));
        }
        for y in (100..h).step_by(100).filter(|y| y % 200 != 0) {
            cairo_ffi::cairo_move_to(cr, 0.0, f64::from(y) + 0.5);
            cairo_ffi::cairo_line_to(cr, f64::from(w), f64::from(y) + 0.5);
        }
        cairo_ffi::cairo_stroke(cr);

        cairo_ffi::cairo_set_line_width(cr, 1.2);
        cairo_ffi::cairo_set_source_rgba(cr, 1.0, 0.30, 0.15, 0.48);
        for x in (200..w).step_by(200) {
            cairo_ffi::cairo_move_to(cr, f64::from(x) + 0.5, 0.0);
            cairo_ffi::cairo_line_to(cr, f64::from(x) + 0.5, f64::from(h));
        }
        for y in (200..h).step_by(200) {
            cairo_ffi::cairo_move_to(cr, 0.0, f64::from(y) + 0.5);
            cairo_ffi::cairo_line_to(cr, f64::from(w), f64::from(y) + 0.5);
        }
        cairo_ffi::cairo_stroke(cr);

        for x in (200..w.saturating_sub(30)).step_by(200) {
            cairo_ffi::draw_pill_label(cr, f64::from(x) + 3.0, 4.0, &format!("{}", origin_x + x));
        }
        for y in (200..h.saturating_sub(20)).step_by(200) {
            cairo_ffi::draw_pill_label(cr, 4.0, f64::from(y) + 3.0, &format!("{}", origin_y + y));
        }
        for y in (400..h.saturating_sub(40)).step_by(400) {
            for x in (400..w.saturating_sub(80)).step_by(400) {
                cairo_ffi::draw_pill_label(
                    cr,
                    f64::from(x) + 3.0,
                    f64::from(y) + 3.0,
                    &format!("{},{}", origin_x + x, origin_y + y),
                );
            }
        }
        cairo_ffi::draw_pill_label(cr, 4.0, 4.0, &format!("{w}x{h} @({origin_x},{origin_y})"));
        cairo_ffi::cairo_destroy(cr);
        let st = cairo_ffi::cairo_surface_write_to_png(surf, cs.as_ptr());
        cairo_ffi::cairo_surface_destroy(surf);
        (st == cairo_ffi::CAIRO_STATUS_SUCCESS).then_some((w, h))
    }
}

#[cfg(not(target_os = "linux"))]
pub fn draw_coordinate_grid_on_png(_: &str, _: i32, _: i32) -> Option<(i32, i32)> {
    None
}

#[cfg(target_os = "linux")]
pub fn draw_som_boxes_on_png(path: &str, boxes: &[SomBox], origin_x: i32, origin_y: i32) -> bool {
    if boxes.is_empty() {
        return true;
    }
    let Ok(cs) = std::ffi::CString::new(path) else {
        return false;
    };
    unsafe {
        let surf = cairo_ffi::cairo_image_surface_create_from_png(cs.as_ptr());
        if cairo_ffi::cairo_surface_status(surf) != cairo_ffi::CAIRO_STATUS_SUCCESS {
            cairo_ffi::cairo_surface_destroy(surf);
            return false;
        }
        let w = cairo_ffi::cairo_image_surface_get_width(surf);
        let h = cairo_ffi::cairo_image_surface_get_height(surf);
        let cr = cairo_ffi::cairo_create(surf);
        cairo_ffi::cairo_select_font_face(
            cr,
            c"Sans".as_ptr(),
            cairo_ffi::CAIRO_FONT_SLANT_NORMAL,
            cairo_ffi::CAIRO_FONT_WEIGHT_BOLD,
        );
        cairo_ffi::cairo_set_font_size(cr, 11.0);
        for b in boxes {
            let rx = f64::from(b.x - origin_x);
            let ry = f64::from(b.y - origin_y);
            if rx + f64::from(b.w) <= 0.0
                || ry + f64::from(b.h) <= 0.0
                || rx >= f64::from(w)
                || ry >= f64::from(h)
            {
                continue;
            }
            cairo_ffi::cairo_set_line_width(cr, 2.0);
            cairo_ffi::cairo_set_source_rgba(cr, 0.92, 0.16, 0.72, 0.85);
            cairo_ffi::cairo_rectangle(
                cr,
                rx + 1.0,
                ry + 1.0,
                f64::from((b.w - 2).max(2)),
                f64::from((b.h - 2).max(2)),
            );
            cairo_ffi::cairo_stroke(cr);
            let lx = if rx < 0.0 { 2.0 } else { rx };
            let ly = if ry - 16.0 >= 0.0 {
                ry - 16.0
            } else {
                ry + 2.0
            };
            cairo_ffi::draw_pill_label(cr, lx, ly, &b.ref_id);
        }
        cairo_ffi::cairo_destroy(cr);
        let st = cairo_ffi::cairo_surface_write_to_png(surf, cs.as_ptr());
        cairo_ffi::cairo_surface_destroy(surf);
        st == cairo_ffi::CAIRO_STATUS_SUCCESS
    }
}

#[cfg(not(target_os = "linux"))]
pub fn draw_som_boxes_on_png(_: &str, _: &[SomBox], _: i32, _: i32) -> bool {
    false
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ShotMeta {
    pub origin_x: i32,
    pub origin_y: i32,
    pub width: i32,
    pub height: i32,
}

#[cfg(target_os = "linux")]
pub fn capture_logical_screenshot(
    path: &str,
    draw_grid: bool,
    region: Option<RegionRect>,
) -> Result<ShotMeta, String> {
    let scr = crate::wl_screen::query_screen();
    let ox = region.map_or_else(|| scr.as_ref().map_or(0, |s| s.min_x), |r| r.x);
    let oy = region.map_or_else(|| scr.as_ref().map_or(0, |s| s.min_y), |r| r.y);
    let mut cmd = std::process::Command::new("grim");
    cmd.args(["-s", "1"]);
    if let Some(r) = region {
        cmd.args(["-g", &format!("{},{} {}x{}", r.x, r.y, r.w, r.h)]);
    }
    cmd.arg(path);
    if !cmd.status().is_ok_and(|s| s.success()) {
        return Err("grim screenshot failed".to_string());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    if draw_grid {
        let (w, h) =
            draw_coordinate_grid_on_png(path, ox, oy).ok_or("cairo grid overlay failed")?;
        return Ok(ShotMeta {
            origin_x: ox,
            origin_y: oy,
            width: w,
            height: h,
        });
    }
    let (w, h) = read_png_dimensions(path).unwrap_or_else(|| {
        region.map_or_else(
            || scr.as_ref().map_or((0, 0), |s| (s.width, s.height)),
            |r| (r.w, r.h),
        )
    });
    Ok(ShotMeta {
        origin_x: ox,
        origin_y: oy,
        width: w,
        height: h,
    })
}

#[cfg(not(target_os = "linux"))]
pub fn capture_logical_screenshot(
    _: &str,
    _: bool,
    _: Option<RegionRect>,
) -> Result<ShotMeta, String> {
    Err("Wayland screenshot is only available on Linux".to_string())
}

pub fn cmd_screenshot(args: &[String]) -> i32 {
    let json_out = has_flag(args, "--json");
    let mut draw_grid = false;
    let mut draw_som = false;
    let mut region = None;
    let mut out_path = String::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => i += 1,
            "--grid" => {
                draw_grid = true;
                i += 1;
            }
            "--som" => {
                draw_som = true;
                i += 1;
            }
            "--region" if i + 1 < args.len() => {
                let Some(r) = parse_region_spec(&args[i + 1]) else {
                    eprintln!("ior-desktop: invalid --region x,y,w,h");
                    return 2;
                };
                region = Some(r);
                i += 2;
            }
            "--out" if i + 1 < args.len() => {
                out_path = args[i + 1].clone();
                i += 2;
            }
            tok if out_path.is_empty() => {
                out_path = tok.to_string();
                i += 1;
            }
            _ => {
                eprintln!("usage: ior-desktop screenshot [--grid] [--som] [--region x,y,w,h] [--out path] [--json]");
                return 2;
            }
        }
    }
    if out_path.is_empty() {
        out_path = make_temp_desktop_path("ior-screen", ".png");
    }
    let meta = match capture_logical_screenshot(&out_path, draw_grid, region) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("ior-desktop: {e}");
            return 1;
        }
    };
    let mut som_count = 0usize;
    if draw_som {
        let boxes = crate::a11y::query_som_boxes();
        som_count = boxes.len();
        draw_som_boxes_on_png(&out_path, &boxes, meta.origin_x, meta.origin_y);
    }
    if json_out {
        println!(
            "{}",
            to_json(&json_obj(vec![
                ("ok", JsonVal::Bool(true)),
                ("path", JsonVal::Str(out_path)),
                ("width", JsonVal::Int(i64::from(meta.width))),
                ("height", JsonVal::Int(i64::from(meta.height))),
                ("origin_x", JsonVal::Int(i64::from(meta.origin_x))),
                ("origin_y", JsonVal::Int(i64::from(meta.origin_y))),
                ("grid", JsonVal::Bool(draw_grid)),
                ("som", JsonVal::Bool(draw_som)),
                ("som_boxes", JsonVal::Int(som_count as i64)),
            ]))
        );
    } else {
        println!(
            "screenshot\t{out_path}\t{}x{}\torigin={},{}\tgrid={}\tsom={som_count}",
            meta.width,
            meta.height,
            meta.origin_x,
            meta.origin_y,
            if draw_grid { "on" } else { "off" }
        );
    }
    0
}
