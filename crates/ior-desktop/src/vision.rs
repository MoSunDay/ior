//! Multimodal desktop visual understanding (`ior-desktop see`):
//! captures a 1:1 logical coordinate-grid screenshot (optionally with Set-of-Marks
//! boxes & AT-SPI2 summary), invokes `opencoder run --image`, and cleans up all
//! temporary files and ephemeral OpenCoder sessions.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::process::{Command, Stdio};

use crate::a11y;
use crate::cairo_grid::{
    capture_logical_screenshot, draw_som_boxes_on_png, make_temp_desktop_path, read_png_dimensions,
};
use crate::input_parse::{extract_opencoder_session_id, has_flag, parse_region_spec};
use crate::json::{json_obj, to_json, JsonVal};

fn write_private_file(path: &str, content: &str) -> std::io::Result<()> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    f.write_all(content.as_bytes())
}

#[cfg(target_os = "linux")]
fn windows_summary_text() -> String {
    crate::wl_windows::capture_windows_text()
}

#[cfg(not(target_os = "linux"))]
fn windows_summary_text() -> String {
    String::new()
}

pub fn cmd_see(args: &[String]) -> i32 {
    let json_out = has_flag(args, "--json");
    let mut draw_grid = true;
    let mut draw_som = false;
    let mut keep_image = false;
    let mut region = None;
    let mut image_path = String::new();
    let mut model = String::new();
    let mut question_parts: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => i += 1,
            "--no-grid" => {
                draw_grid = false;
                i += 1;
            }
            "--grid" => {
                draw_grid = true;
                i += 1;
            }
            "--som" => {
                draw_som = true;
                i += 1;
            }
            "--keep-image" => {
                keep_image = true;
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
            "--image" if i + 1 < args.len() => {
                image_path = args[i + 1].clone();
                i += 2;
            }
            "--model" if i + 1 < args.len() => {
                model = args[i + 1].clone();
                i += 2;
            }
            tok => {
                question_parts.push(tok);
                i += 1;
            }
        }
    }
    if model.is_empty() {
        if let Ok(m) = std::env::var("IOR_VISION_MODEL") {
            if !m.trim().is_empty() {
                model = m;
            }
        }
    }
    let question = if question_parts.is_empty() {
        "描述当前桌面和前台窗口的状态，并列出主要可交互控件及其精确逻辑像素中心坐标 (x, y)。"
            .to_string()
    } else {
        question_parts.join(" ")
    };

    let owns_image = image_path.is_empty();
    let (mut ox, mut oy, mut w, mut h) = (0, 0, 0, 0);
    let mut som_count = 0usize;
    let mut a11y_summary = String::new();
    if owns_image {
        image_path = make_temp_desktop_path("ior-see", ".png");
        let meta = match capture_logical_screenshot(&image_path, draw_grid, region) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("ior-desktop: {e}");
                return 1;
            }
        };
        (ox, oy, w, h) = (meta.origin_x, meta.origin_y, meta.width, meta.height);
        if draw_som {
            let boxes = a11y::query_som_boxes();
            som_count = boxes.len();
            draw_som_boxes_on_png(&image_path, &boxes, ox, oy);
            a11y_summary = a11y::query_compact_summary(35);
        }
    } else if let Some((iw, ih)) = read_png_dimensions(&image_path) {
        (w, h) = (iw, ih);
    }

    let prompt_path = make_temp_desktop_path("ior-see-pf", ".txt");
    let sys_prompt = concat!(
        "你是 Linux 图形桌面视觉理解与 UI 定位助手（只分析附带截图，严禁调用任何工具）。\n",
        "截图像素与桌面逻辑坐标系 1:1 对应；若图上带有红/青网格与数字标尺，标尺即精确逻辑像素坐标；若图上带有洋红 SoM 标号框 e1..eN，请一并指出对应 ref。\n",
        "请用简洁中文回答：1) 概括当前前台界面状态；2) 凡涉及可点击/可输入/可滚动的目标控件，务必给出中心逻辑坐标 `(x=..., y=...)`（有 SoM 标号时附带 `ref=eN`），可直接用于 `ior-desktop click <x> <y>` 或 `ior-desktop act eN`。\n"
    );
    if write_private_file(&prompt_path, sys_prompt).is_err() {
        if owns_image && !keep_image {
            let _ = fs::remove_file(&image_path);
        }
        eprintln!("ior-desktop: failed to stage vision prompt");
        return 1;
    }

    let win_text = windows_summary_text();
    let mut full_prompt = format!("截图尺寸: {w}x{h} (逻辑原点 origin={ox},{oy})\n");
    if !win_text.is_empty() {
        full_prompt.push_str(&format!("当前窗口列表:\n{win_text}\n"));
    }
    if !a11y_summary.is_empty() {
        full_prompt.push_str(&format!("AT-SPI 交互元素摘要:\n{a11y_summary}\n"));
    }
    full_prompt.push_str(&format!("分析需求: {question}"));

    let mut cmd = Command::new("opencoder");
    cmd.args(["run", "--workdir", "/tmp", "--prompt-file", &prompt_path]);
    if !model.is_empty() {
        cmd.args(["--model", &model]);
    }
    cmd.args(["--image", &image_path, "--", &full_prompt])
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let output = cmd.output();
    let _ = fs::remove_file(&prompt_path);
    if owns_image && !keep_image {
        let _ = fs::remove_file(&image_path);
    }

    let out = match output {
        Ok(o) => o,
        Err(e) => {
            eprintln!("ior-desktop see failed: {e}");
            return 1;
        }
    };
    let stdout_str = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr_str = String::from_utf8_lossy(&out.stderr).into_owned();
    if let Some(sid) = extract_opencoder_session_id(&stderr_str) {
        let _ = Command::new("opencoder")
            .args(["session", "delete", &sid])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    if !out.status.success() {
        let rc = out.status.code().unwrap_or(1);
        eprintln!("ior-desktop see failed (rc={rc}): {}", stderr_str.trim());
        return 1;
    }
    let answer = stdout_str.trim().to_string();
    if json_out {
        let img_val = if keep_image || !owns_image {
            JsonVal::Str(image_path)
        } else {
            JsonVal::Null
        };
        println!(
            "{}",
            to_json(&json_obj(vec![
                ("ok", JsonVal::Bool(true)),
                ("width", JsonVal::Int(i64::from(w))),
                ("height", JsonVal::Int(i64::from(h))),
                ("origin_x", JsonVal::Int(i64::from(ox))),
                ("origin_y", JsonVal::Int(i64::from(oy))),
                ("grid", JsonVal::Bool(draw_grid)),
                ("som", JsonVal::Bool(draw_som)),
                ("som_boxes", JsonVal::Int(som_count as i64)),
                ("image", img_val),
                ("analysis", JsonVal::Str(answer)),
            ]))
        );
        return 0;
    }
    if keep_image || !owns_image {
        println!("screen\t{w}x{h}\torigin={ox},{oy}\timage={image_path}");
    } else {
        println!(
            "screen\t{w}x{h}\torigin={ox},{oy}\tgrid={}\tsom={som_count}",
            if draw_grid { "on" } else { "off" }
        );
    }
    println!("{answer}");
    0
}
