//! CLI subcommands for Wayland keyboard & clipboard:
//! `key` / `hotkey`, `type`, and `clipboard`.

use std::process::Command;

use crate::input_parse::{has_flag, parse_key_combo, TypeMode};
use crate::json::{json_obj, to_json, JsonVal};
use crate::wl_keyboard::{close_keyboard, open_keyboard, send_combo, set_clipboard, type_text};
use crate::wl_pointer::sleep_ms;

pub fn cmd_key(args: &[String]) -> i32 {
    let json_out = has_flag(args, "--json");
    let mut combos = Vec::new();
    for a in args {
        if a == "--json" {
            continue;
        }
        match parse_key_combo(a) {
            Some(c) => combos.push(c),
            None => {
                eprintln!("ior-desktop: invalid key combo '{a}'");
                return 2;
            }
        }
    }
    if combos.is_empty() {
        eprintln!("usage: ior-desktop key <combo> [combo2 ...] [--json]");
        return 2;
    }
    let kbd = match open_keyboard() {
        Ok(k) => k,
        Err(e) => {
            eprintln!("ior-desktop: {e}");
            return 1;
        }
    };
    for (i, c) in combos.iter().enumerate() {
        if let Err(e) = send_combo(&kbd, c) {
            close_keyboard(kbd);
            eprintln!("ior-desktop: {e}");
            return 1;
        }
        if i + 1 < combos.len() {
            sleep_ms(35);
        }
    }
    close_keyboard(kbd);
    if json_out {
        println!(
            "{}",
            to_json(&json_obj(vec![
                ("ok", JsonVal::Bool(true)),
                ("action", JsonVal::Str("key".into())),
                ("count", JsonVal::Int(combos.len() as i64)),
            ]))
        );
    } else {
        println!("key\tcount={}", combos.len());
    }
    0
}

pub fn cmd_type(args: &[String]) -> i32 {
    let json_out = has_flag(args, "--json");
    let mut enter = false;
    let mut mode = TypeMode::Auto;
    let mut delay_ms = 12u64;
    let mut parts: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => i += 1,
            "--enter" => {
                enter = true;
                i += 1;
            }
            "--paste" => {
                mode = TypeMode::PasteOnly;
                i += 1;
            }
            "--keys" => {
                mode = TypeMode::KeysOnly;
                i += 1;
            }
            "--delay-ms" if i + 1 < args.len() => {
                if let Ok(v) = args[i + 1].parse::<u64>() {
                    if (1..=500).contains(&v) {
                        delay_ms = v;
                    }
                }
                i += 2;
            }
            "--" => {
                parts.extend(args[i + 1..].iter().map(String::as_str));
                break;
            }
            s => {
                parts.push(s);
                i += 1;
            }
        }
    }
    let text = parts.join(" ");
    if text.is_empty() {
        eprintln!("usage: ior-desktop type [--enter] [--paste|--keys] [--json] <text>");
        return 2;
    }
    let kbd = match open_keyboard() {
        Ok(k) => k,
        Err(e) => {
            eprintln!("ior-desktop: {e}");
            return 1;
        }
    };
    let res = type_text(&kbd, &text, mode, enter, delay_ms);
    close_keyboard(kbd);
    match res {
        Ok(pasted) => {
            let m = if pasted { "paste" } else { "keys" };
            if json_out {
                println!(
                    "{}",
                    to_json(&json_obj(vec![
                        ("ok", JsonVal::Bool(true)),
                        ("action", JsonVal::Str("type".into())),
                        ("bytes", JsonVal::Int(text.len() as i64)),
                        ("mode", JsonVal::Str(m.into())),
                        ("enter", JsonVal::Bool(enter)),
                    ]))
                );
            } else {
                println!("typed\tbytes={}\tmode={m}\tenter={enter}", text.len());
            }
            0
        }
        Err(e) => {
            eprintln!("ior-desktop: {e}");
            1
        }
    }
}

pub fn cmd_clipboard(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("get") => Command::new("wl-paste")
            .arg("-n")
            .status()
            .map_or(1, |s| i32::from(!s.success())),
        Some("set") if args.len() >= 2 => i32::from(!set_clipboard(&args[1..].join(" "))),
        _ => {
            eprintln!("usage: ior-desktop clipboard <get|set <text>>");
            2
        }
    }
}
