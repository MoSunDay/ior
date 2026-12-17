//! CLI subcommands for Wayland pointer operations:
//! `move`, `click`, `drag`, `drag-path`, and `scroll`.

use crate::a11y;
use crate::input_parse::{has_flag, parse_mouse_button, parse_point_spec, ScreenPoint, BTN_LEFT};
use crate::json::{json_obj, to_json, JsonVal};
use crate::wl_pointer::{click_at, close_pointer, drag_path, move_abs, open_pointer, scroll_steps};

pub fn cmd_move(args: &[String]) -> i32 {
    let json_out = has_flag(args, "--json");
    let coords: Vec<i32> = args
        .iter()
        .filter(|a| *a != "--json")
        .filter_map(|a| a.parse::<i32>().ok())
        .collect();
    if coords.len() != 2 {
        eprintln!("usage: ior-desktop move <x> <y> [--json]");
        return 2;
    }
    let mut ptr = match open_pointer() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("ior-desktop: {e}");
            return 1;
        }
    };
    move_abs(&mut ptr, coords[0], coords[1]);
    close_pointer(ptr);
    if json_out {
        println!(
            "{}",
            to_json(&json_obj(vec![
                ("ok", JsonVal::Bool(true)),
                ("action", JsonVal::Str("move".into())),
                ("x", JsonVal::Int(i64::from(coords[0]))),
                ("y", JsonVal::Int(i64::from(coords[1]))),
            ]))
        );
    } else {
        println!("moved\t{},{}", coords[0], coords[1]);
    }
    0
}

pub fn cmd_click(args: &[String], default_button: u32, default_count: u32) -> i32 {
    let json_out = has_flag(args, "--json");
    let mut button = default_button;
    let mut count = default_count;
    let mut ref_id = String::new();
    let mut coords = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => i += 1,
            "--button" if i + 1 < args.len() => {
                let Some(b) = parse_mouse_button(&args[i + 1]) else {
                    eprintln!("ior-desktop: invalid button '{}'", args[i + 1]);
                    return 2;
                };
                button = b;
                i += 2;
            }
            "--ref" if i + 1 < args.len() => {
                ref_id = args[i + 1].clone();
                i += 2;
            }
            "--double" => {
                count = 2;
                i += 1;
            }
            "--triple" => {
                count = 3;
                i += 1;
            }
            "--count" if i + 1 < args.len() => {
                let Ok(c) = args[i + 1].parse::<u32>() else {
                    return 2;
                };
                if !(1..=5).contains(&c) {
                    return 2;
                }
                count = c;
                i += 2;
            }
            tok => {
                let Ok(v) = tok.parse::<i32>() else {
                    eprintln!("usage: ior-desktop click [--button left|right|middle] [--double|--triple|--count N] [--ref eN | <x> <y>] [--json]");
                    return 2;
                };
                coords.push(v);
                i += 1;
            }
        }
    }
    if !ref_id.is_empty() {
        let Some(el) = a11y::resolve_cached_ref(&ref_id) else {
            eprintln!("ior-desktop: ref '{ref_id}' not found (run `ior-desktop a11y tree` first)");
            return 1;
        };
        if el.coords_space == "screen" {
            coords = vec![el.center_x, el.center_y];
        } else if el.has_action && button == BTN_LEFT && count == 1 {
            let ok = a11y::invoke_ref_action(&ref_id, None).is_ok();
            if json_out {
                println!(
                    "{}",
                    to_json(&json_obj(vec![
                        ("ok", JsonVal::Bool(ok)),
                        ("action", JsonVal::Str("click".into())),
                        ("via", JsonVal::Str("atspi".into())),
                        ("ref", JsonVal::Str(ref_id)),
                    ]))
                );
            } else if ok {
                println!("clicked\tref={ref_id}\tvia=atspi");
            }
            return i32::from(!ok);
        } else {
            eprintln!("ior-desktop: ref '{ref_id}' has window-relative coords; use `ior-desktop see` or `ior-desktop act {ref_id}`");
            return 1;
        }
    }
    if coords.len() != 2 {
        eprintln!("usage: ior-desktop click [--button left|right|middle] [--double|--triple|--count N] [--ref eN | <x> <y>] [--json]");
        return 2;
    }
    let mut ptr = match open_pointer() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("ior-desktop: {e}");
            return 1;
        }
    };
    click_at(&mut ptr, coords[0], coords[1], button, count);
    close_pointer(ptr);
    if json_out {
        println!(
            "{}",
            to_json(&json_obj(vec![
                ("ok", JsonVal::Bool(true)),
                ("action", JsonVal::Str("click".into())),
                ("x", JsonVal::Int(i64::from(coords[0]))),
                ("y", JsonVal::Int(i64::from(coords[1]))),
                ("count", JsonVal::Int(i64::from(count))),
            ]))
        );
    } else {
        println!("clicked\t{},{}\tcount={count}", coords[0], coords[1]);
    }
    0
}

pub fn cmd_drag(args: &[String]) -> i32 {
    let json_out = has_flag(args, "--json");
    let mut button = BTN_LEFT;
    let mut steps = 20i32;
    let mut duration_ms = 300i32;
    let mut coords = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => i += 1,
            "--button" if i + 1 < args.len() => {
                button = match parse_mouse_button(&args[i + 1]) {
                    Some(b) => b,
                    None => return 2,
                };
                i += 2;
            }
            "--steps" if i + 1 < args.len() => {
                steps = match args[i + 1].parse() {
                    Ok(v) if (2..=200).contains(&v) => v,
                    _ => return 2,
                };
                i += 2;
            }
            "--duration-ms" if i + 1 < args.len() => {
                duration_ms = match args[i + 1].parse() {
                    Ok(v) if (20..=10_000).contains(&v) => v,
                    _ => return 2,
                };
                i += 2;
            }
            tok => {
                coords.push(match tok.parse::<i32>() {
                    Ok(v) => v,
                    Err(_) => return 2,
                });
                i += 1;
            }
        }
    }
    if coords.len() != 4 {
        eprintln!(
            "usage: ior-desktop drag <x1> <y1> <x2> <y2> [--steps N] [--duration-ms MS] [--json]"
        );
        return 2;
    }
    let mut ptr = match open_pointer() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("ior-desktop: {e}");
            return 1;
        }
    };
    let path = [
        ScreenPoint {
            x: coords[0],
            y: coords[1],
        },
        ScreenPoint {
            x: coords[2],
            y: coords[3],
        },
    ];
    drag_path(&mut ptr, &path, button, steps, duration_ms);
    close_pointer(ptr);
    if json_out {
        println!(
            "{}",
            to_json(&json_obj(vec![
                ("ok", JsonVal::Bool(true)),
                ("action", JsonVal::Str("drag".into())),
                (
                    "from",
                    JsonVal::Arr(vec![
                        JsonVal::Int(i64::from(coords[0])),
                        JsonVal::Int(i64::from(coords[1]))
                    ])
                ),
                (
                    "to",
                    JsonVal::Arr(vec![
                        JsonVal::Int(i64::from(coords[2])),
                        JsonVal::Int(i64::from(coords[3]))
                    ])
                ),
            ]))
        );
    } else {
        println!(
            "dragged\t{},{}->{},{}",
            coords[0], coords[1], coords[2], coords[3]
        );
    }
    0
}

pub fn cmd_drag_path(args: &[String]) -> i32 {
    let json_out = has_flag(args, "--json");
    let mut button = BTN_LEFT;
    let mut steps = 12i32;
    let mut duration_ms = 350i32;
    let mut path = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => i += 1,
            "--button" if i + 1 < args.len() => {
                button = match parse_mouse_button(&args[i + 1]) {
                    Some(b) => b,
                    None => return 2,
                };
                i += 2;
            }
            "--steps" if i + 1 < args.len() => {
                steps = match args[i + 1].parse() {
                    Ok(v) if (2..=200).contains(&v) => v,
                    _ => return 2,
                };
                i += 2;
            }
            "--duration-ms" if i + 1 < args.len() => {
                duration_ms = match args[i + 1].parse() {
                    Ok(v) if (20..=10_000).contains(&v) => v,
                    _ => return 2,
                };
                i += 2;
            }
            tok => {
                path.push(match parse_point_spec(tok) {
                    Some(pt) => pt,
                    None => return 2,
                });
                i += 1;
            }
        }
    }
    if path.len() < 2 {
        eprintln!("usage: ior-desktop drag-path <x1,y1> <x2,y2> [x3,y3 ...] [--steps N] [--duration-ms MS] [--json]");
        return 2;
    }
    let mut ptr = match open_pointer() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("ior-desktop: {e}");
            return 1;
        }
    };
    drag_path(&mut ptr, &path, button, steps, duration_ms);
    close_pointer(ptr);
    if json_out {
        println!(
            "{}",
            to_json(&json_obj(vec![
                ("ok", JsonVal::Bool(true)),
                ("action", JsonVal::Str("drag-path".into())),
                ("points", JsonVal::Int(path.len() as i64)),
            ]))
        );
    } else {
        println!("dragged_path\tpoints={}", path.len());
    }
    0
}

pub fn cmd_scroll(args: &[String]) -> i32 {
    let json_out = has_flag(args, "--json");
    if args.is_empty() {
        eprintln!("usage: ior-desktop scroll <up|down|left|right> [steps] [--at x y] [--json]");
        return 2;
    }
    let dir = args[0].to_ascii_lowercase();
    let mut steps = 5i32;
    let mut step_px = 15i32;
    let mut at = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => i += 1,
            "--at" if i + 2 < args.len() => {
                let (Ok(x), Ok(y)) = (args[i + 1].parse(), args[i + 2].parse()) else {
                    return 2;
                };
                at = Some(ScreenPoint { x, y });
                i += 3;
            }
            "--step-px" if i + 1 < args.len() => {
                step_px = match args[i + 1].parse() {
                    Ok(v) if (1..=500).contains(&v) => v,
                    _ => return 2,
                };
                i += 2;
            }
            tok => {
                steps = match tok.parse() {
                    Ok(v) if (1..=200).contains(&v) => v,
                    _ => return 2,
                };
                i += 1;
            }
        }
    }
    let mut ptr = match open_pointer() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("ior-desktop: {e}");
            return 1;
        }
    };
    let ok = scroll_steps(&mut ptr, &dir, steps, step_px, at);
    close_pointer(ptr);
    if !ok {
        eprintln!("ior-desktop: invalid scroll direction '{dir}'");
        return 2;
    }
    if json_out {
        println!(
            "{}",
            to_json(&json_obj(vec![
                ("ok", JsonVal::Bool(true)),
                ("action", JsonVal::Str("scroll".into())),
                ("direction", JsonVal::Str(dir)),
                ("steps", JsonVal::Int(i64::from(steps))),
            ]))
        );
    } else {
        println!("scrolled\t{dir}\tsteps={steps}");
    }
    0
}
