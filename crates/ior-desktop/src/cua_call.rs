//! Cua-aligned JSON tool invocation dispatcher (`ior-desktop call <tool> '<json>'`).

use crate::a11y;
use crate::app_launch::{cmd_launch, cmd_open_url, cmd_wait};
use crate::batch::{cmd_batch, execute_batch_actions, parse_one_batch_action};
use crate::cairo_grid::cmd_screenshot;
pub use crate::cua_call_map::cua_call_to_argv;
use crate::input_parse::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT};
use crate::json::{json_obj, parse_json, to_json, JsonVal};
use crate::meta::{cmd_describe, cmd_doctor, cmd_list_tools, cmd_state};
use crate::tray::cmd_tray;
use crate::vision::cmd_see;

#[cfg(not(target_os = "linux"))]
use crate::platform_stub::{
    apply_window_action, cmd_click, cmd_clipboard, cmd_drag, cmd_drag_path, cmd_key, cmd_move,
    cmd_screen, cmd_scroll, cmd_type, list_windows,
};
#[cfg(target_os = "linux")]
use crate::{
    wl_keyboard_cli::{cmd_clipboard, cmd_key, cmd_type},
    wl_pointer_cli::{cmd_click, cmd_drag, cmd_drag_path, cmd_move, cmd_scroll},
    wl_screen::cmd_screen,
    wl_windows::{apply_window_action, list_windows},
};

fn emit_call_err(msg: String) -> i32 {
    println!(
        "{}",
        to_json(&json_obj(vec![
            ("ok", JsonVal::Bool(false)),
            ("error", JsonVal::Str(msg)),
        ]))
    );
    2
}

pub fn cmd_call(args: &[String]) -> i32 {
    let Some(tool) = args.first().map(String::as_str) else {
        eprintln!("usage: ior-desktop call <tool> ['<json-args>']");
        return 2;
    };
    let raw_json = args.get(1).map_or("{}", String::as_str);
    let val = match parse_json(raw_json) {
        Ok(v) => v,
        Err(e) => return emit_call_err(e),
    };
    let norm = tool.trim().to_ascii_lowercase().replace('-', "_");
    if matches!(
        norm.as_str(),
        "mouse_down" | "mouse_up" | "key_down" | "key_up"
    ) {
        let mut fields = match val {
            JsonVal::Obj(fs) => fs,
            _ => Vec::new(),
        };
        fields.push(("action".into(), JsonVal::Str(norm)));
        let act = match parse_one_batch_action(&JsonVal::Obj(fields)) {
            Ok(a) => a,
            Err(e) => return emit_call_err(e),
        };
        let (_, err) = execute_batch_actions(&[act]);
        let ok = err.is_none();
        println!(
            "{}",
            to_json(&json_obj(vec![
                ("ok", JsonVal::Bool(ok)),
                ("action", JsonVal::Str(tool.into())),
                ("error", err.map_or(JsonVal::Null, JsonVal::Str)),
            ]))
        );
        return i32::from(!ok);
    }
    let (sub, sub_args) = match cua_call_to_argv(tool, &val) {
        Ok(pair) => pair,
        Err(e) => return emit_call_err(e),
    };
    match sub.as_str() {
        "doctor" => cmd_doctor(&sub_args),
        "list-tools" => cmd_list_tools(&sub_args),
        "describe" => cmd_describe(&sub_args),
        "state" => cmd_state(&sub_args),
        "screen" => cmd_screen(&sub_args),
        "windows" => list_windows(true),
        "tray" => cmd_tray(&sub_args),
        "focus" | "minimize" | "maximize" | "unmaximize" | "fullscreen" | "close" => {
            apply_window_action(&sub, sub_args.first().map_or("", String::as_str))
        }
        "move" => cmd_move(&sub_args),
        "click" => cmd_click(&sub_args, BTN_LEFT, 1),
        "right-click" => cmd_click(&sub_args, BTN_RIGHT, 1),
        "double-click" => cmd_click(&sub_args, BTN_LEFT, 2),
        "middle-click" => cmd_click(&sub_args, BTN_MIDDLE, 1),
        "triple-click" => cmd_click(&sub_args, BTN_LEFT, 3),
        "drag" => cmd_drag(&sub_args),
        "drag-path" => cmd_drag_path(&sub_args),
        "scroll" => cmd_scroll(&sub_args),
        "key" => cmd_key(&sub_args),
        "type" => cmd_type(&sub_args),
        "screenshot" => cmd_screenshot(&sub_args),
        "see" => cmd_see(&sub_args),
        "a11y" => a11y::cmd_a11y(&sub_args),
        "act" => a11y::cmd_act(&sub_args),
        "batch" => cmd_batch(&sub_args),
        "wait" => cmd_wait(&sub_args),
        "launch" => cmd_launch(&sub_args),
        "open-url" => cmd_open_url(&sub_args),
        "clipboard" => cmd_clipboard(&sub_args),
        _ => 2,
    }
}
