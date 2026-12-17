//! Cross-platform system-tray (`StatusNotifierItem`) matching, waking, and
//! `ior-desktop tray` CLI subcommand.

use crate::input_parse::has_flag;
use crate::json::{json_obj, to_json, JsonVal};

#[cfg(target_os = "linux")]
pub use crate::tray_dbus::{parse_sni_entry, TrayItem};

#[cfg(not(target_os = "linux"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayItem {
    pub service: String,
    pub object_path: String,
    pub id: String,
    pub title: String,
    pub tooltip: String,
    pub status: String,
}

#[cfg(not(target_os = "linux"))]
pub fn parse_sni_entry(raw: &str) -> (String, String) {
    let trimmed = raw.trim();
    if let Some(idx) = trimmed.find('/') {
        (trimmed[..idx].to_string(), trimmed[idx..].to_string())
    } else {
        (trimmed.to_string(), "/StatusNotifierItem".to_string())
    }
}

pub fn query_tray() -> Vec<TrayItem> {
    #[cfg(target_os = "linux")]
    {
        crate::tray_dbus::query_tray_items()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Vec::new()
    }
}

pub fn tray_matches_query(item: &TrayItem, query: &str) -> bool {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return false;
    }
    item.id.to_ascii_lowercase().contains(&q)
        || item.title.to_ascii_lowercase().contains(&q)
        || item.tooltip.to_ascii_lowercase().contains(&q)
        || item.service.to_ascii_lowercase().contains(&q)
}

pub fn tray_item_to_json(item: &TrayItem) -> JsonVal {
    json_obj(vec![
        ("id", JsonVal::Str(item.id.clone())),
        ("title", JsonVal::Str(item.title.clone())),
        ("tooltip", JsonVal::Str(item.tooltip.clone())),
        ("status", JsonVal::Str(item.status.clone())),
        ("service", JsonVal::Str(item.service.clone())),
        ("path", JsonVal::Str(item.object_path.clone())),
    ])
}

/// Finds a matching system-tray app, activates it via `StatusNotifierItem.Activate(0, 0)`,
/// and waits briefly to focus the newly mapped Wayland toplevel window.
pub fn activate_tray_by_query(query: &str) -> Result<TrayItem, String> {
    let items = query_tray();
    let item = items
        .into_iter()
        .find(|it| tray_matches_query(it, query))
        .ok_or_else(|| format!("no system tray item matching '{query}'"))?;
    #[cfg(target_os = "linux")]
    {
        crate::tray_dbus::activate_tray_item(&item)?;
        let mut candidates: Vec<&str> = vec![query];
        if !item.id.is_empty() {
            candidates.push(&item.id);
        }
        if !item.title.is_empty() {
            candidates.push(&item.title);
        }
        if !item.tooltip.is_empty() {
            candidates.push(&item.tooltip);
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
        let _ = crate::wl_windows::wait_and_focus_any(&candidates, 4000);
        Ok(item)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = item;
        Err("StatusNotifierItem tray activation requires Linux".to_string())
    }
}

pub fn cmd_tray(args: &[String]) -> i32 {
    let json_out = has_flag(args, "--json");
    let pos: Vec<&str> = args
        .iter()
        .filter(|a| *a != "--json")
        .map(String::as_str)
        .collect();
    if pos.is_empty() || pos[0] == "list" {
        let items = query_tray();
        if json_out {
            println!(
                "{}",
                to_json(&JsonVal::Arr(items.iter().map(tray_item_to_json).collect()))
            );
        } else {
            for it in items {
                println!(
                    "{}\t{}\t{}\t{}",
                    if it.id.is_empty() { "-" } else { &it.id },
                    if it.title.is_empty() { "-" } else { &it.title },
                    if it.tooltip.is_empty() {
                        "-"
                    } else {
                        &it.tooltip
                    },
                    it.service
                );
            }
        }
        return 0;
    }
    if pos[0] == "activate" && pos.len() >= 2 {
        let query = pos[1..].join(" ");
        return match activate_tray_by_query(&query) {
            Ok(it) => {
                if json_out {
                    println!(
                        "{}",
                        to_json(&json_obj(vec![
                            ("ok", JsonVal::Bool(true)),
                            ("action", JsonVal::Str("tray-activate".into())),
                            ("item", tray_item_to_json(&it)),
                        ]))
                    );
                } else {
                    println!("tray_activated\t{}\t{}", it.id, it.tooltip);
                }
                0
            }
            Err(e) => {
                if json_out {
                    println!(
                        "{}",
                        to_json(&json_obj(vec![
                            ("ok", JsonVal::Bool(false)),
                            ("error", JsonVal::Str(e)),
                        ]))
                    );
                } else {
                    eprintln!("ior-desktop: {e}");
                }
                1
            }
        };
    }
    eprintln!("usage: ior-desktop tray [list | activate <query>] [--json]");
    2
}
