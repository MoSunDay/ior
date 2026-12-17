//! Pure translator from Cua (`trycua/cua`) JSON tool calls to normalized
//! `ior-desktop` subcommand argument vectors.

use crate::json::{obj_arr, obj_bool, obj_i64, obj_str, to_json, JsonVal};

fn opt_flag(out: &mut Vec<String>, cond: bool, flag: &str) {
    if cond {
        out.push(flag.into());
    }
}

fn opt_kv(out: &mut Vec<String>, key: &str, val: Option<String>) {
    if let Some(v) = val {
        out.push(key.into());
        out.push(v);
    }
}

pub fn cua_call_to_argv(tool: &str, v: &JsonVal) -> Result<(String, Vec<String>), String> {
    let t = tool.trim().to_ascii_lowercase().replace('-', "_");
    let mut out = Vec::new();
    match t.as_str() {
        "doctor" => Ok(("doctor".into(), vec!["--json".into()])),
        "list_tools" => Ok(("list-tools".into(), vec!["--json".into()])),
        "describe" => {
            let name = obj_str(v, "tool")
                .or_else(|| obj_str(v, "name"))
                .ok_or("describe requires 'tool'")?;
            Ok(("describe".into(), vec![name.into(), "--json".into()]))
        }
        "get_screen_size" | "screen" => Ok(("screen".into(), vec!["--json".into()])),
        "list_windows" | "windows" => Ok(("windows".into(), vec!["--json".into()])),
        "list_tray" | "tray" => Ok(("tray".into(), vec!["list".into(), "--json".into()])),
        "activate_tray" => {
            let q = obj_str(v, "query")
                .or_else(|| obj_str(v, "app"))
                .or_else(|| obj_str(v, "id"))
                .ok_or("activate_tray requires 'query'")?;
            Ok((
                "tray".into(),
                vec!["activate".into(), q.into(), "--json".into()],
            ))
        }
        "focus_window" | "focus" | "minimize" | "maximize" | "unmaximize" | "fullscreen"
        | "close" => {
            let q = obj_str(v, "query")
                .or_else(|| obj_str(v, "window"))
                .or_else(|| obj_str(v, "app"))
                .ok_or("window action requires 'query'")?;
            let sub = if t == "focus_window" {
                "focus"
            } else {
                t.as_str()
            };
            Ok((sub.into(), vec![q.into()]))
        }
        "get_desktop_state" | "state" => {
            out.push("--json".into());
            opt_flag(
                &mut out,
                obj_bool(v, "screenshot").unwrap_or(false),
                "--screenshot",
            );
            opt_flag(&mut out, obj_bool(v, "grid").unwrap_or(false), "--grid");
            opt_flag(&mut out, obj_bool(v, "som").unwrap_or(false), "--som");
            opt_flag(&mut out, obj_bool(v, "a11y").unwrap_or(false), "--a11y");
            Ok(("state".into(), out))
        }
        "move_cursor" | "move" => {
            let x = obj_i64(v, "x").ok_or("move_cursor requires 'x'")?;
            let y = obj_i64(v, "y").ok_or("move_cursor requires 'y'")?;
            Ok((
                "move".into(),
                vec![x.to_string(), y.to_string(), "--json".into()],
            ))
        }
        "click" | "left_click" | "right_click" | "double_click" | "middle_click"
        | "triple_click" => {
            opt_kv(&mut out, "--button", obj_str(v, "button").map(String::from));
            opt_kv(
                &mut out,
                "--count",
                obj_i64(v, "count").map(|c| c.to_string()),
            );
            if let Some(r) = obj_str(v, "ref") {
                out.extend(["--ref".into(), r.into()]);
            } else {
                let x = obj_i64(v, "x").ok_or("click requires 'x' and 'y' or 'ref'")?;
                let y = obj_i64(v, "y").ok_or("click requires 'x' and 'y' or 'ref'")?;
                out.extend([x.to_string(), y.to_string()]);
            }
            out.push("--json".into());
            let sub = match t.as_str() {
                "right_click" => "right-click",
                "double_click" => "double-click",
                "middle_click" => "middle-click",
                "triple_click" => "triple-click",
                _ => "click",
            };
            Ok((sub.into(), out))
        }
        "drag" | "swipe" => {
            let x1 = obj_i64(v, "x1")
                .or_else(|| obj_i64(v, "from_x"))
                .or_else(|| obj_i64(v, "x"))
                .ok_or("drag requires x1")?;
            let y1 = obj_i64(v, "y1")
                .or_else(|| obj_i64(v, "from_y"))
                .or_else(|| obj_i64(v, "y"))
                .ok_or("drag requires y1")?;
            let x2 = obj_i64(v, "x2")
                .or_else(|| obj_i64(v, "to_x"))
                .ok_or("drag requires x2")?;
            let y2 = obj_i64(v, "y2")
                .or_else(|| obj_i64(v, "to_y"))
                .ok_or("drag requires y2")?;
            out.extend([
                x1.to_string(),
                y1.to_string(),
                x2.to_string(),
                y2.to_string(),
            ]);
            opt_kv(&mut out, "--button", obj_str(v, "button").map(String::from));
            opt_kv(
                &mut out,
                "--steps",
                obj_i64(v, "steps").map(|s| s.to_string()),
            );
            opt_kv(
                &mut out,
                "--duration-ms",
                obj_i64(v, "duration_ms").map(|d| d.to_string()),
            );
            out.push("--json".into());
            Ok(("drag".into(), out))
        }
        "drag_path" => {
            let arr = obj_arr(v, "path")
                .or_else(|| obj_arr(v, "points"))
                .ok_or("drag_path requires 'path'")?;
            for item in arr {
                let (x, y) = match item {
                    JsonVal::Arr(a) if a.len() >= 2 => match (&a[0], &a[1]) {
                        (JsonVal::Int(x), JsonVal::Int(y)) => (*x, *y),
                        _ => return Err("invalid point".into()),
                    },
                    JsonVal::Obj(_) => (
                        obj_i64(item, "x").ok_or("point x")?,
                        obj_i64(item, "y").ok_or("point y")?,
                    ),
                    _ => return Err("invalid point".into()),
                };
                out.push(format!("{x},{y}"));
            }
            opt_kv(
                &mut out,
                "--steps",
                obj_i64(v, "steps").map(|s| s.to_string()),
            );
            opt_kv(
                &mut out,
                "--duration-ms",
                obj_i64(v, "duration_ms").map(|d| d.to_string()),
            );
            out.push("--json".into());
            Ok(("drag-path".into(), out))
        }
        "scroll" => {
            let (dir, steps) = if let Some(d) = obj_str(v, "direction") {
                (d.to_string(), obj_i64(v, "steps").unwrap_or(5))
            } else if let Some(dy) = obj_i64(v, "delta_y").filter(|&n| n != 0) {
                (
                    if dy > 0 { "down".into() } else { "up".into() },
                    dy.abs().clamp(1, 50),
                )
            } else if let Some(dx) = obj_i64(v, "delta_x").filter(|&n| n != 0) {
                (
                    if dx > 0 {
                        "right".into()
                    } else {
                        "left".into()
                    },
                    dx.abs().clamp(1, 50),
                )
            } else {
                return Err("scroll requires 'direction' or 'delta_x'/'delta_y'".into());
            };
            out.extend([dir, steps.to_string()]);
            if let (Some(x), Some(y)) = (obj_i64(v, "x"), obj_i64(v, "y")) {
                out.extend(["--at".into(), x.to_string(), y.to_string()]);
            }
            opt_kv(
                &mut out,
                "--step-px",
                obj_i64(v, "step_px").map(|p| p.to_string()),
            );
            out.push("--json".into());
            Ok(("scroll".into(), out))
        }
        "key" | "hotkey" | "press_key" => {
            let combo = if let Some(arr) = obj_arr(v, "keys") {
                arr.iter()
                    .filter_map(|x| match x {
                        JsonVal::Str(s) => Some(s.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("+")
            } else {
                obj_str(v, "key")
                    .or_else(|| obj_str(v, "combo"))
                    .ok_or("hotkey/press_key requires 'key' or 'keys'")?
                    .to_string()
            };
            Ok(("key".into(), vec![combo, "--json".into()]))
        }
        "type" | "type_text" => {
            let text = obj_str(v, "text").ok_or("type_text requires 'text'")?;
            opt_flag(&mut out, obj_bool(v, "enter").unwrap_or(false), "--enter");
            match obj_str(v, "mode") {
                Some("keys") => out.push("--keys".into()),
                Some("paste") => out.push("--paste".into()),
                _ => {}
            }
            out.extend(["--json".into(), "--".into(), text.into()]);
            Ok(("type".into(), out))
        }
        "screenshot" => {
            opt_flag(&mut out, obj_bool(v, "grid").unwrap_or(false), "--grid");
            opt_flag(&mut out, obj_bool(v, "som").unwrap_or(false), "--som");
            opt_kv(&mut out, "--region", obj_str(v, "region").map(String::from));
            opt_kv(
                &mut out,
                "--out",
                obj_str(v, "out")
                    .or_else(|| obj_str(v, "path"))
                    .map(String::from),
            );
            out.push("--json".into());
            Ok(("screenshot".into(), out))
        }
        "see" => {
            opt_flag(&mut out, obj_bool(v, "grid") == Some(false), "--no-grid");
            opt_flag(&mut out, obj_bool(v, "som").unwrap_or(false), "--som");
            opt_flag(
                &mut out,
                obj_bool(v, "keep_image").unwrap_or(false),
                "--keep-image",
            );
            opt_kv(&mut out, "--region", obj_str(v, "region").map(String::from));
            opt_kv(&mut out, "--model", obj_str(v, "model").map(String::from));
            out.push("--json".into());
            if let Some(q) = obj_str(v, "question") {
                out.push(q.into());
            }
            Ok(("see".into(), out))
        }
        "get_accessibility_tree" | "a11y_tree" | "a11y_find" => {
            let is_find =
                t == "a11y_find" || obj_str(v, "query").is_some() || obj_str(v, "role").is_some();
            out.push(if is_find {
                "find".into()
            } else {
                "tree".into()
            });
            if let Some(q) = obj_str(v, "query") {
                out.push(q.into());
            }
            opt_kv(&mut out, "--role", obj_str(v, "role").map(String::from));
            opt_kv(&mut out, "--app", obj_str(v, "app").map(String::from));
            opt_kv(&mut out, "--window", obj_str(v, "window").map(String::from));
            opt_flag(
                &mut out,
                obj_bool(v, "interactive_only").unwrap_or(false),
                "--interactive-only",
            );
            opt_kv(
                &mut out,
                "--max-depth",
                obj_i64(v, "max_depth").map(|d| d.to_string()),
            );
            opt_kv(
                &mut out,
                "--max-nodes",
                obj_i64(v, "max_nodes").map(|n| n.to_string()),
            );
            out.push("--json".into());
            Ok(("a11y".into(), out))
        }
        "act" => {
            out.push(obj_str(v, "ref").ok_or("act requires 'ref'")?.into());
            opt_kv(&mut out, "--action", obj_str(v, "action").map(String::from));
            out.push("--json".into());
            Ok(("act".into(), out))
        }
        "set_text" => {
            let r = obj_str(v, "ref").ok_or("set_text requires 'ref'")?;
            let txt = obj_str(v, "text").ok_or("set_text requires 'text'")?;
            Ok((
                "a11y".into(),
                vec!["set-text".into(), r.into(), txt.into(), "--json".into()],
            ))
        }
        "wait" | "sleep" => Ok((
            "wait".into(),
            vec![obj_i64(v, "ms").unwrap_or(500).to_string()],
        )),
        "open_url" => {
            opt_kv(
                &mut out,
                "--browser",
                obj_str(v, "browser").map(String::from),
            );
            out.push(obj_str(v, "url").ok_or("open_url requires 'url'")?.into());
            Ok(("open-url".into(), out))
        }
        "launch" => {
            opt_kv(&mut out, "--wait", obj_str(v, "wait").map(String::from));
            opt_flag(
                &mut out,
                obj_bool(v, "no_wait").unwrap_or(false),
                "--no-wait",
            );
            out.push(obj_str(v, "cmd").ok_or("launch requires 'cmd'")?.into());
            if let Some(arr) = obj_arr(v, "args") {
                for a in arr {
                    if let JsonVal::Str(s) = a {
                        out.push(s.clone());
                    }
                }
            }
            Ok(("launch".into(), out))
        }
        "clipboard_get" => Ok(("clipboard".into(), vec!["get".into()])),
        "clipboard_set" => Ok((
            "clipboard".into(),
            vec![
                "set".into(),
                obj_str(v, "text")
                    .ok_or("clipboard_set requires 'text'")?
                    .into(),
            ],
        )),
        "batch" => Ok(("batch".into(), vec!["--json".into(), to_json(v)])),
        _ => Err(format!("unknown Cua tool '{tool}'")),
    }
}
