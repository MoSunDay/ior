//! Pure-Rust Cua-aligned Linux Wayland Computer Use CLI (`ior-desktop`).

use std::process::ExitCode;

use ior_desktop::a11y::{cmd_a11y, cmd_act};
use ior_desktop::app_launch::{cmd_launch, cmd_open_url, cmd_wait};
use ior_desktop::batch::cmd_batch;
use ior_desktop::cairo_grid::cmd_screenshot;
use ior_desktop::cua_call::cmd_call;
use ior_desktop::input_parse::{has_flag, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT};
use ior_desktop::meta::{cmd_describe, cmd_doctor, cmd_list_tools, cmd_state};
use ior_desktop::tray::cmd_tray;
use ior_desktop::vision::cmd_see;

#[cfg(not(target_os = "linux"))]
use ior_desktop::platform_stub::{
    apply_window_action, cmd_click, cmd_clipboard, cmd_drag, cmd_drag_path, cmd_key, cmd_move,
    cmd_screen, cmd_scroll, cmd_type, list_windows,
};
#[cfg(target_os = "linux")]
use ior_desktop::{
    wl_keyboard_cli::{cmd_clipboard, cmd_key, cmd_type},
    wl_pointer_cli::{cmd_click, cmd_drag, cmd_drag_path, cmd_move, cmd_scroll},
    wl_screen::cmd_screen,
    wl_windows::{apply_window_action, list_windows},
};

fn usage_text() -> &'static str {
    concat!(
        "usage: ior-desktop <subcommand> [args...]\n",
        "  Diagnostics, Introspection & Cua Call:\n",
        "    doctor [--json] | list-tools [--json] | describe <tool> [--json]\n",
        "    state [--json] [--screenshot] [--grid] [--som] [--a11y]\n",
        "    call <cua_tool> ['<json-args>']\n",
        "  Window & App:\n",
        "    windows [--json] | tray [list|activate <query>] [--json]\n",
        "    focus|minimize|maximize|unmaximize|fullscreen|close <query>\n",
        "    launch [--wait <q>|--no-wait] <cmd> [args...]\n",
        "    open-url [--browser firefox|chrome] <url>\n",
        "  Accessibility (native Linux AT-SPI2, zero Python):\n",
        "    a11y <tree|find|act|set-text> [args...]\n",
        "    act <ref> [--action <name>] [--json]\n",
        "  Computer Use Input (Wayland native):\n",
        "    screen [--json]\n",
        "    move <x> <y> [--json]\n",
        "    click [--button left|right|middle] [--double|--triple|--count N] [--ref eN | <x> <y>] [--json]\n",
        "    right-click|double-click|middle-click|triple-click <x> <y> [--json]\n",
        "    drag|swipe <x1> <y1> <x2> <y2> [--steps N] [--duration-ms MS] [--json]\n",
        "    drag-path <x1,y1> <x2,y2> [x3,y3 ...] [--steps N] [--duration-ms MS] [--json]\n",
        "    scroll <up|down|left|right> [steps] [--at x y] [--step-px N] [--json]\n",
        "    key|hotkey <combo> [combo2 ...] [--json]\n",
        "    type [--enter] [--paste|--keys] [--json] <text>\n",
        "    clipboard <get|set <text>>\n",
        "    batch [--json] <json-array|@file|->\n",
        "    wait <ms>\n",
        "  Vision & Screenshot:\n",
        "    screenshot [--grid] [--som] [--region x,y,w,h] [--out path] [--json]\n",
        "    see [--no-grid] [--som] [--region x,y,w,h] [--image path] [--model m] [--keep-image] [--json] [question]\n",
    )
}

fn dispatch(sub: &str, rest: &[String]) -> i32 {
    match sub {
        "help" | "--help" | "-h" => {
            print!("{}", usage_text());
            0
        }
        "doctor" => cmd_doctor(rest),
        "list-tools" => cmd_list_tools(rest),
        "describe" => cmd_describe(rest),
        "state" => cmd_state(rest),
        "call" => cmd_call(rest),
        "windows" => list_windows(has_flag(rest, "--json")),
        "tray" => cmd_tray(rest),
        "focus" | "minimize" | "maximize" | "unmaximize" | "fullscreen" | "close" => {
            let Some(q) = rest.first() else {
                eprintln!("usage: ior-desktop {sub} <app_id_or_title_substr>");
                return 2;
            };
            apply_window_action(sub, q)
        }
        "launch" => cmd_launch(rest),
        "open-url" => cmd_open_url(rest),
        "screen" => cmd_screen(rest),
        "move" => cmd_move(rest),
        "click" => cmd_click(rest, BTN_LEFT, 1),
        "right-click" => cmd_click(rest, BTN_RIGHT, 1),
        "double-click" => cmd_click(rest, BTN_LEFT, 2),
        "middle-click" => cmd_click(rest, BTN_MIDDLE, 1),
        "triple-click" => cmd_click(rest, BTN_LEFT, 3),
        "drag" | "swipe" => cmd_drag(rest),
        "drag-path" => cmd_drag_path(rest),
        "scroll" => cmd_scroll(rest),
        "key" | "hotkey" => cmd_key(rest),
        "type" => cmd_type(rest),
        "clipboard" => cmd_clipboard(rest),
        "batch" => cmd_batch(rest),
        "screenshot" => cmd_screenshot(rest),
        "see" => cmd_see(rest),
        "a11y" => cmd_a11y(rest),
        "act" => cmd_act(rest),
        "wait" => cmd_wait(rest),
        other => {
            eprintln!("ior-desktop: unknown subcommand '{other}'");
            2
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprint!("{}", usage_text());
        return ExitCode::from(2);
    }
    let code = dispatch(&args[1], &args[2..]);
    ExitCode::from((code.clamp(0, 255)) as u8)
}
