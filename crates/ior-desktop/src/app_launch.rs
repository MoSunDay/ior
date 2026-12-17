//! Detached GUI app launcher (`systemd-run --user --no-block --collect`),
//! `open-url`, and bounded `wait` subcommands.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::meta::is_executable;

#[cfg(not(target_os = "linux"))]
use crate::platform_stub::{apply_window_action, query_windows, wait_and_focus_window};
#[cfg(target_os = "linux")]
use crate::wl_windows::{apply_window_action, query_windows, wait_and_focus_window};

const PASS_ENV: &[&str] = &[
    "WAYLAND_DISPLAY",
    "DISPLAY",
    "XDG_RUNTIME_DIR",
    "DBUS_SESSION_BUS_ADDRESS",
    "XDG_SESSION_TYPE",
    "XDG_CURRENT_DESKTOP",
    "MOZ_ENABLE_WAYLAND",
    "GDK_BACKEND",
    "QT_QPA_PLATFORMTHEME",
    "ELECTRON_OZONE_PLATFORM_HINT",
    "LANG",
    "LC_ALL",
];

fn spawn_detached_systemd(app_argv: &[String]) -> bool {
    let Some((prog, rest)) = app_argv.split_first() else {
        return false;
    };
    let systemd_run = if is_executable(Path::new("/usr/bin/systemd-run")) {
        Some("/usr/bin/systemd-run")
    } else if is_executable(Path::new("/bin/systemd-run")) {
        Some("/bin/systemd-run")
    } else {
        None
    };

    if let Some(sr) = systemd_run {
        let mut cmd = Command::new(sr);
        cmd.args(["--user", "--no-block", "--collect", "--quiet"]);
        for &key in PASS_ENV {
            if let Ok(val) = std::env::var(key) {
                if !val.is_empty() {
                    cmd.arg(format!("--setenv={key}={val}"));
                }
            }
        }
        if std::env::var("ACCESSIBILITY_ENABLED").ok().as_deref() != Some("0") {
            cmd.args([
                "--setenv=ACCESSIBILITY_ENABLED=1",
                "--setenv=GNOME_ACCESSIBILITY=1",
                "--setenv=GTK_A11Y=atspi",
            ]);
        }
        cmd.arg("--").arg(prog).args(rest);
        return cmd.status().is_ok_and(|s| s.success());
    }

    Command::new(prog)
        .args(rest)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

pub fn infer_wait_query(cmd: &str) -> String {
    let base = cmd.rsplit('/').next().unwrap_or(cmd).to_ascii_lowercase();
    let trimmed = base
        .strip_prefix("m0-")
        .unwrap_or(&base)
        .strip_suffix("-launch")
        .unwrap_or_else(|| base.strip_prefix("m0-").unwrap_or(&base));
    match trimmed {
        "google-chrome-stable" | "google-chrome" => "chrome".to_string(),
        "xdg-open" | "sh" | "bash" => String::new(),
        other => other.to_string(),
    }
}

pub fn cmd_launch(args: &[String]) -> i32 {
    let mut wait_query = String::new();
    let mut no_wait = false;
    let mut idx = 0usize;
    while idx < args.len() {
        match args[idx].as_str() {
            "--wait" if idx + 1 < args.len() => {
                wait_query = args[idx + 1].clone();
                idx += 2;
            }
            "--no-wait" => {
                no_wait = true;
                idx += 1;
            }
            "--" => {
                idx += 1;
                break;
            }
            _ => break,
        }
    }
    if idx >= args.len() {
        eprintln!("usage: ior-desktop launch [--wait <query> | --no-wait] <cmd> [args...]");
        return 2;
    }
    let app_argv = &args[idx..];
    if wait_query.is_empty() && !no_wait {
        wait_query = infer_wait_query(&app_argv[0]);
    }
    // For bare GUI app launches (no file/URL arguments), wake an existing
    // visible window or system-tray instance (e.g. WeChat/Telegram/Feishu)
    // instead of spawning a duplicate process that fails to raise its window.
    if app_argv.len() == 1 && !wait_query.is_empty() {
        let q_low = wait_query.to_ascii_lowercase();
        let has_win = query_windows().is_some_and(|wins| {
            wins.iter().any(|w| {
                w.app_id.to_ascii_lowercase().contains(&q_low)
                    || w.title.to_ascii_lowercase().contains(&q_low)
            })
        });
        if has_win && apply_window_action("focus", &wait_query) == 0 {
            return 0;
        }
        if let Ok(it) = crate::tray::activate_tray_by_query(&wait_query) {
            println!("tray_activated\t{}\t{}", it.id, it.tooltip);
            return 0;
        }
    }
    if !spawn_detached_systemd(app_argv) {
        eprintln!("ior-desktop: failed to launch {}", app_argv[0]);
        return 1;
    }
    if !wait_query.is_empty() {
        std::thread::sleep(Duration::from_millis(400));
        if !wait_and_focus_window(&wait_query, 5000) {
            if let Ok(it) = crate::tray::activate_tray_by_query(&wait_query) {
                println!("tray_activated\t{}\t{}", it.id, it.tooltip);
                return 0;
            }
            println!("launched\t{}\t(window not yet matched)", app_argv[0]);
        }
    } else {
        println!("launched\t{}", app_argv[0]);
    }
    0
}

pub fn cmd_open_url(args: &[String]) -> i32 {
    let mut browser = String::new();
    let mut url = String::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--browser" && i + 1 < args.len() {
            browser = args[i + 1].to_ascii_lowercase();
            i += 2;
        } else if url.is_empty() {
            url = args[i].clone();
            i += 1;
        } else {
            i += 1;
        }
    }
    if url.is_empty() {
        eprintln!("usage: ior-desktop open-url [--browser firefox|chrome] <url>");
        return 2;
    }
    let (prog, wait_query) = match browser.as_str() {
        "firefox" => {
            let p = if is_executable(Path::new("/usr/local/bin/m0-firefox-launch")) {
                "/usr/local/bin/m0-firefox-launch"
            } else {
                "firefox"
            };
            (p.to_string(), "firefox")
        }
        "chrome" | "google-chrome" => {
            let p = if is_executable(Path::new("/usr/local/bin/m0-chrome-launch")) {
                "/usr/local/bin/m0-chrome-launch"
            } else {
                "google-chrome"
            };
            (p.to_string(), "chrome")
        }
        _ => ("xdg-open".to_string(), ""),
    };
    let app_argv = vec![prog.clone(), url.clone()];
    if !spawn_detached_systemd(&app_argv) {
        eprintln!("ior-desktop: failed to open {url}");
        return 1;
    }
    if !wait_query.is_empty() {
        std::thread::sleep(Duration::from_millis(600));
        if !wait_and_focus_window(wait_query, 7000) {
            println!("launched\t{prog}\t{url}");
        }
    } else {
        println!("launched\t{prog}\t{url}");
    }
    0
}

pub fn cmd_wait(args: &[String]) -> i32 {
    let Some(raw) = args.first() else {
        eprintln!("usage: ior-desktop wait <ms>");
        return 2;
    };
    let Ok(ms) = raw.parse::<u64>() else {
        eprintln!("ior-desktop: wait ms must be 0..60000");
        return 2;
    };
    if ms > 60_000 {
        eprintln!("ior-desktop: wait ms must be 0..60000");
        return 2;
    }
    if ms > 0 {
        std::thread::sleep(Duration::from_millis(ms));
    }
    println!("waited\t{ms}ms");
    0
}
