//! CLI subcommands for native Rust AT-SPI2 accessibility: `a11y` and `act`.

use crate::a11y::{collect_elements, invoke_ref_action, set_ref_text};
use crate::a11y_cache::{
    default_cache_path, element_to_json, matches_query, write_private_cache, A11yElement,
};
use crate::input_parse::has_flag;
use crate::json::{json_obj, to_json, JsonVal};

fn emit_err(msg: &str, json_out: bool) -> i32 {
    if json_out {
        println!(
            "{}",
            to_json(&json_obj(vec![
                ("ok", JsonVal::Bool(false)),
                ("error", JsonVal::Str(msg.into())),
            ]))
        );
    } else {
        eprintln!("ior-desktop a11y: {msg}");
    }
    1
}

pub fn cmd_act(args: &[String]) -> i32 {
    let json_out = has_flag(args, "--json");
    let mut ref_id = String::new();
    let mut action = String::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => i += 1,
            "--action" if i + 1 < args.len() => {
                action = args[i + 1].clone();
                i += 2;
            }
            tok if ref_id.is_empty() => {
                ref_id = tok.to_string();
                i += 1;
            }
            _ => i += 1,
        }
    }
    if ref_id.is_empty() {
        eprintln!("usage: ior-desktop act <ref> [--action name] [--json]");
        return 2;
    }
    let opt_act = (!action.is_empty()).then_some(action.as_str());
    match invoke_ref_action(&ref_id, opt_act) {
        Ok((el, act_name)) => {
            if json_out {
                println!(
                    "{}",
                    to_json(&json_obj(vec![
                        ("ok", JsonVal::Bool(true)),
                        ("ref", JsonVal::Str(el.ref_id)),
                        ("action", JsonVal::Str(act_name)),
                        ("role", JsonVal::Str(el.role)),
                        ("name", JsonVal::Str(el.name)),
                    ]))
                );
            } else {
                println!("acted\t{}\t{act_name}\t{}", el.ref_id, el.name);
            }
            0
        }
        Err(e) => emit_err(&e, json_out),
    }
}

pub fn cmd_a11y(args: &[String]) -> i32 {
    let Some(sub) = args.first().map(String::as_str) else {
        eprintln!("usage: ior-desktop a11y <tree|find|act|set-text> [options]");
        return 2;
    };
    let rest = &args[1..];
    match sub {
        "act" => cmd_act(rest),
        "set-text" => {
            let json_out = has_flag(rest, "--json");
            let pos: Vec<&str> = rest
                .iter()
                .filter(|a| *a != "--json")
                .map(String::as_str)
                .collect();
            if pos.len() < 2 {
                eprintln!("usage: ior-desktop a11y set-text <ref> <text> [--json]");
                return 2;
            }
            let text = pos[1..].join(" ");
            match set_ref_text(pos[0], &text) {
                Ok(el) => {
                    if json_out {
                        println!(
                            "{}",
                            to_json(&json_obj(vec![
                                ("ok", JsonVal::Bool(true)),
                                ("ref", JsonVal::Str(el.ref_id)),
                                ("bytes", JsonVal::Int(text.len() as i64)),
                            ]))
                        );
                    } else {
                        println!("set_text\t{}\tbytes={}", el.ref_id, text.len());
                    }
                    0
                }
                Err(e) => emit_err(&e, json_out),
            }
        }
        "tree" | "find" => cmd_tree_or_find(sub == "find", rest),
        _ => {
            eprintln!("usage: ior-desktop a11y <tree|find|act|set-text> [options]");
            2
        }
    }
}

fn cmd_tree_or_find(is_find: bool, rest: &[String]) -> i32 {
    let json_out = has_flag(rest, "--json");
    let mut app = String::new();
    let mut window = String::new();
    let mut role = String::new();
    let mut query = String::new();
    let mut max_depth = 12usize;
    let mut max_nodes = 80usize;
    let mut interactive_only = is_find;
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--json" => i += 1,
            "--interactive-only" => {
                interactive_only = true;
                i += 1;
            }
            "--app" if i + 1 < rest.len() => {
                app = rest[i + 1].clone();
                i += 2;
            }
            "--window" if i + 1 < rest.len() => {
                window = rest[i + 1].clone();
                i += 2;
            }
            "--role" if i + 1 < rest.len() => {
                role = rest[i + 1].clone();
                i += 2;
            }
            "--max-depth" if i + 1 < rest.len() => {
                max_depth = rest[i + 1].parse().unwrap_or(12);
                i += 2;
            }
            "--max-nodes" if i + 1 < rest.len() => {
                max_nodes = rest[i + 1].parse().unwrap_or(80);
                i += 2;
            }
            tok if is_find && query.is_empty() => {
                query = tok.to_string();
                i += 1;
            }
            _ => i += 1,
        }
    }
    let all = match collect_elements(&app, &window, max_depth, max_nodes, interactive_only) {
        Ok(v) => v,
        Err(e) => return emit_err(&e, json_out),
    };
    let _ = write_private_cache(&default_cache_path(), &all);
    let els: Vec<A11yElement> = if is_find {
        all.into_iter()
            .filter(|e| matches_query(e, &query, &role))
            .collect()
    } else {
        all
    };
    if json_out {
        println!(
            "{}",
            to_json(&json_obj(vec![
                ("ok", JsonVal::Bool(true)),
                ("count", JsonVal::Int(els.len() as i64)),
                (
                    "elements",
                    JsonVal::Arr(els.iter().map(element_to_json).collect()),
                ),
            ]))
        );
    } else {
        for e in &els {
            let lbl = if !e.name.is_empty() {
                e.name.as_str()
            } else if !e.description.is_empty() {
                e.description.as_str()
            } else {
                "-"
            };
            let acts = if e.actions.is_empty() {
                "-".to_string()
            } else {
                e.actions.join(",")
            };
            println!(
                "{}\t{}\t{}\t{}={},{},{},{}\tacts={}\tapp={}\twin={}",
                e.ref_id,
                e.role,
                lbl,
                e.coords_space,
                e.bounds[0],
                e.bounds[1],
                e.bounds[2],
                e.bounds[3],
                acts,
                e.app,
                e.window
            );
        }
    }
    0
}
