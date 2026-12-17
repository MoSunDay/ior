//! Pure-functional JSON batch action parser and single-session Wayland
//! persistent batch executor (`ior-desktop batch`).

use std::fs;
use std::io::{self, Read};

#[cfg(target_os = "linux")]
use crate::a11y;
use crate::input_parse::{has_flag, ScreenPoint};
#[cfg(target_os = "linux")]
use crate::input_parse::{parse_key_combo, parse_mouse_button, TypeMode, BTN_MIDDLE, BTN_RIGHT};
use crate::json::{json_obj, obj_arr, obj_bool, obj_i64, obj_str, parse_json, to_json, JsonVal};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchAction {
    pub action: String,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub x2: Option<i32>,
    pub y2: Option<i32>,
    pub count: u32,
    pub steps: i32,
    pub step_px: i32,
    pub duration_ms: i32,
    pub ms: i64,
    pub button: String,
    pub direction: String,
    pub key: String,
    pub keys: Vec<String>,
    pub text: String,
    pub mode: String,
    pub query: String,
    pub ref_id: String,
    pub enter: bool,
    pub path: Vec<ScreenPoint>,
}

fn parse_point_val(v: &JsonVal) -> Option<ScreenPoint> {
    match v {
        JsonVal::Arr(a) if a.len() >= 2 => {
            if let (JsonVal::Int(x), JsonVal::Int(y)) = (&a[0], &a[1]) {
                return Some(ScreenPoint {
                    x: *x as i32,
                    y: *y as i32,
                });
            }
            None
        }
        JsonVal::Obj(_) => Some(ScreenPoint {
            x: obj_i64(v, "x")? as i32,
            y: obj_i64(v, "y")? as i32,
        }),
        _ => None,
    }
}

pub fn parse_one_batch_action(v: &JsonVal) -> Result<BatchAction, String> {
    let raw_act = obj_str(v, "action")
        .or_else(|| obj_str(v, "type"))
        .ok_or("action object missing 'action' string")?;
    let mut out = BatchAction {
        action: raw_act.trim().to_ascii_lowercase(),
        button: obj_str(v, "button").unwrap_or("left").to_string(),
        count: obj_i64(v, "count").unwrap_or(1).clamp(1, 5) as u32,
        steps: obj_i64(v, "steps").unwrap_or(0) as i32,
        step_px: obj_i64(v, "step_px").unwrap_or(15) as i32,
        duration_ms: obj_i64(v, "duration_ms").unwrap_or(300) as i32,
        ms: obj_i64(v, "ms").unwrap_or(0),
        direction: obj_str(v, "direction").unwrap_or("").to_string(),
        key: obj_str(v, "key")
            .or_else(|| obj_str(v, "combo"))
            .unwrap_or("")
            .to_string(),
        text: obj_str(v, "text").unwrap_or("").to_string(),
        mode: obj_str(v, "mode").unwrap_or("auto").to_string(),
        query: obj_str(v, "query").unwrap_or("").to_string(),
        ref_id: obj_str(v, "ref").unwrap_or("").to_string(),
        enter: obj_bool(v, "enter").unwrap_or(false),
        ..Default::default()
    };
    out.x = obj_i64(v, "x")
        .or_else(|| obj_i64(v, "x1"))
        .or_else(|| obj_i64(v, "from_x"))
        .map(|n| n as i32);
    out.y = obj_i64(v, "y")
        .or_else(|| obj_i64(v, "y1"))
        .or_else(|| obj_i64(v, "from_y"))
        .map(|n| n as i32);
    out.x2 = obj_i64(v, "x2")
        .or_else(|| obj_i64(v, "to_x"))
        .map(|n| n as i32);
    out.y2 = obj_i64(v, "y2")
        .or_else(|| obj_i64(v, "to_y"))
        .map(|n| n as i32);
    if let Some(arr) = obj_arr(v, "keys") {
        for item in arr {
            if let JsonVal::Str(s) = item {
                out.keys.push(s.clone());
            }
        }
    }
    if let Some(arr) = obj_arr(v, "path").or_else(|| obj_arr(v, "points")) {
        for item in arr {
            let pt = parse_point_val(item).ok_or("invalid point in path/points array")?;
            out.path.push(pt);
        }
    }
    Ok(out)
}

pub fn parse_batch_actions(json_str: &str) -> Result<Vec<BatchAction>, String> {
    let root = parse_json(json_str)?;
    let arr = match &root {
        JsonVal::Arr(a) => a,
        JsonVal::Obj(_) => {
            obj_arr(&root, "actions").ok_or("batch JSON must be an array or {\"actions\":[...]}")?
        }
        _ => return Err("batch JSON must be an array".to_string()),
    };
    if arr.is_empty() {
        return Err("batch action array is empty".to_string());
    }
    arr.iter().map(parse_one_batch_action).collect()
}

fn read_spec_payload(arg: &str) -> Result<String, String> {
    if arg == "-" {
        let mut buf = String::new();
        io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| format!("read stdin: {e}"))?;
        return Ok(buf);
    }
    if let Some(path) = arg.strip_prefix('@') {
        return fs::read_to_string(path).map_err(|e| format!("read '{path}': {e}"));
    }
    Ok(arg.to_string())
}

#[cfg(target_os = "linux")]
pub fn execute_batch_actions(actions: &[BatchAction]) -> (usize, Option<String>) {
    use crate::wl_keyboard::{
        close_keyboard, key_down, key_up, open_keyboard, send_combo, type_text, VirtualKeyboard,
    };
    use crate::wl_pointer::{
        button_event, click_at, close_pointer, drag_path, move_abs, open_pointer, roundtrip,
        scroll_steps, sleep_ms, VirtualPointer,
    };
    use crate::wl_windows::apply_window_action;

    let mut ptr: Option<Box<VirtualPointer>> = None;
    let mut kbd: Option<Box<VirtualKeyboard>> = None;
    let mut executed = 0usize;
    let mut failure: Option<String> = None;

    for (idx, a) in actions.iter().enumerate() {
        let step_res: Result<(), String> = (|| match a.action.as_str() {
            "wait" | "sleep" => {
                if !(0..=60_000).contains(&a.ms) {
                    return Err("wait ms out of range".into());
                }
                sleep_ms(a.ms as u64);
                Ok(())
            }
            "focus" => {
                if a.query.is_empty() {
                    return Err("focus requires query".into());
                }
                if apply_window_action("focus", &a.query) == 0 {
                    Ok(())
                } else {
                    Err("focus failed".into())
                }
            }
            "act" => {
                if a.ref_id.is_empty() {
                    return Err("act requires ref".into());
                }
                a11y::invoke_ref_action(&a.ref_id, None).map(|_| ())
            }
            "move" | "move_cursor" => {
                let (Some(x), Some(y)) = (a.x, a.y) else {
                    return Err("move requires x and y".into());
                };
                if ptr.is_none() {
                    ptr = Some(open_pointer()?);
                }
                let p = ptr.as_mut().unwrap();
                move_abs(p, x, y);
                roundtrip(p);
                Ok(())
            }
            "click" | "left_click" | "right_click" | "double_click" | "middle_click"
            | "triple_click" => {
                let (Some(x), Some(y)) = (a.x, a.y) else {
                    return Err("click requires x and y".into());
                };
                let btn = match a.action.as_str() {
                    "right_click" => BTN_RIGHT,
                    "middle_click" => BTN_MIDDLE,
                    _ => parse_mouse_button(&a.button).ok_or("invalid button")?,
                };
                let cnt = match a.action.as_str() {
                    "double_click" => 2,
                    "triple_click" => 3,
                    _ => a.count.max(1),
                };
                if ptr.is_none() {
                    ptr = Some(open_pointer()?);
                }
                click_at(ptr.as_mut().unwrap(), x, y, btn, cnt);
                Ok(())
            }
            "mouse_down" | "mouse_up" => {
                let btn = parse_mouse_button(&a.button).ok_or("invalid button")?;
                if ptr.is_none() {
                    ptr = Some(open_pointer()?);
                }
                let p = ptr.as_mut().unwrap();
                if let (Some(x), Some(y)) = (a.x, a.y) {
                    move_abs(p, x, y);
                    roundtrip(p);
                    sleep_ms(20);
                }
                button_event(p, btn, a.action == "mouse_down");
                Ok(())
            }
            "drag" | "swipe" | "drag_path" => {
                let btn = parse_mouse_button(&a.button).ok_or("invalid button")?;
                let pts = if !a.path.is_empty() {
                    a.path.clone()
                } else if let (Some(x1), Some(y1), Some(x2), Some(y2)) = (a.x, a.y, a.x2, a.y2) {
                    vec![ScreenPoint { x: x1, y: y1 }, ScreenPoint { x: x2, y: y2 }]
                } else {
                    return Err("drag requires x1/y1/x2/y2 or path".into());
                };
                if pts.len() < 2 {
                    return Err("drag path requires at least 2 points".into());
                }
                if ptr.is_none() {
                    ptr = Some(open_pointer()?);
                }
                let st = if a.steps > 1 { a.steps } else { 16 };
                let dur = if a.duration_ms > 0 {
                    a.duration_ms
                } else {
                    300
                };
                drag_path(ptr.as_mut().unwrap(), &pts, btn, st, dur);
                Ok(())
            }
            "scroll" => {
                if a.direction.is_empty() {
                    return Err("scroll requires direction".into());
                }
                if ptr.is_none() {
                    ptr = Some(open_pointer()?);
                }
                let at = a.x.zip(a.y).map(|(x, y)| ScreenPoint { x, y });
                let st = if a.steps > 0 { a.steps } else { 5 };
                let px = if a.step_px > 0 { a.step_px } else { 15 };
                if scroll_steps(ptr.as_mut().unwrap(), &a.direction, st, px, at) {
                    Ok(())
                } else {
                    Err("invalid scroll direction".into())
                }
            }
            "key" | "hotkey" | "press_key" => {
                let spec = if !a.keys.is_empty() {
                    a.keys.join("+")
                } else {
                    a.key.clone()
                };
                let combo = parse_key_combo(&spec).ok_or("invalid key combo")?;
                if kbd.is_none() {
                    kbd = Some(open_keyboard()?);
                }
                send_combo(kbd.as_ref().unwrap(), &combo)
            }
            "key_down" | "key_up" => {
                if a.key.is_empty() {
                    return Err("key_down/key_up requires key".into());
                }
                if kbd.is_none() {
                    kbd = Some(open_keyboard()?);
                }
                let k = kbd.as_mut().unwrap();
                if a.action == "key_down" {
                    key_down(k, &a.key)
                } else {
                    key_up(k, &a.key)
                }
            }
            "type" | "type_text" => {
                if kbd.is_none() {
                    kbd = Some(open_keyboard()?);
                }
                let tm = match a.mode.as_str() {
                    "keys" => TypeMode::KeysOnly,
                    "paste" => TypeMode::PasteOnly,
                    _ => TypeMode::Auto,
                };
                type_text(kbd.as_ref().unwrap(), &a.text, tm, a.enter, 12).map(|_| ())
            }
            other => Err(format!("unknown batch action '{other}'")),
        })();

        if let Err(e) = step_res {
            failure = Some(format!("step {idx} ({}): {e}", a.action));
            break;
        }
        executed += 1;
        if idx + 1 < actions.len() {
            sleep_ms(20);
        }
    }

    if let Some(k) = kbd {
        close_keyboard(k);
    }
    if let Some(p) = ptr {
        close_pointer(p);
    }
    (executed, failure)
}

#[cfg(not(target_os = "linux"))]
pub fn execute_batch_actions(_: &[BatchAction]) -> (usize, Option<String>) {
    (
        0,
        Some("Wayland batch execution is only available on Linux".to_string()),
    )
}

pub fn cmd_batch(args: &[String]) -> i32 {
    let json_out = has_flag(args, "--json");
    let spec_arg = args
        .iter()
        .find(|a| *a != "--json")
        .cloned()
        .unwrap_or_default();
    if spec_arg.is_empty() {
        eprintln!("usage: ior-desktop batch [--json] <json-array|@file|->");
        return 2;
    }
    let payload = match read_spec_payload(&spec_arg) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("ior-desktop: unable to read batch payload: {e}");
            return 2;
        }
    };
    let actions = match parse_batch_actions(&payload) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("ior-desktop: batch parse error: {e}");
            return 2;
        }
    };
    let (executed, failure) = execute_batch_actions(&actions);
    let ok = failure.is_none();
    if json_out {
        println!(
            "{}",
            to_json(&json_obj(vec![
                ("ok", JsonVal::Bool(ok)),
                ("executed", JsonVal::Int(executed as i64)),
                ("total", JsonVal::Int(actions.len() as i64)),
                ("error", failure.map_or(JsonVal::Null, JsonVal::Str)),
            ]))
        );
    } else if ok {
        println!("batch\tok\texecuted={executed}");
    } else {
        eprintln!("ior-desktop: batch failed: {}", failure.unwrap_or_default());
    }
    i32::from(!ok)
}
