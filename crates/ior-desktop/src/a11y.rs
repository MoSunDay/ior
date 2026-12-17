//! Native Rust AT-SPI2 desktop accessibility traversal, background widget
//! action execution (`act`, `set-text`), Set-of-Marks boxes, and `a11y` CLI.

#[cfg(target_os = "linux")]
use std::collections::VecDeque;

pub use crate::a11y_cache::{
    default_cache_path, element_is_interactive, element_to_json, find_entry_in_cache,
    matches_query, read_cache, resolve_cached_ref, resolve_cached_ref_from, write_private_cache,
    A11yElement, CachedElementRef, SomBox,
};
pub use crate::a11y_cli::{cmd_a11y, cmd_act};
#[cfg(target_os = "linux")]
use crate::input_parse::classify_coords_space;
use crate::json::JsonVal;

#[cfg(target_os = "linux")]
use crate::a11y_ffi::{self, AtspiApi};

#[cfg(target_os = "linux")]
pub fn is_native_atspi_available() -> bool {
    a11y_ffi::is_atspi_available()
}

#[cfg(not(target_os = "linux"))]
pub fn is_native_atspi_available() -> bool {
    false
}

#[cfg(target_os = "linux")]
pub fn detect_atspi_bus() -> bool {
    if std::env::var("AT_SPI_BUS_ADDRESS")
        .ok()
        .is_some_and(|s| !s.trim().is_empty())
    {
        return true;
    }
    let rt = std::env::var("XDG_RUNTIME_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("/run/user/{}", crate::input_parse::current_uid()));
    let path = std::path::Path::new(&rt).join("at-spi").join("bus_0");
    if path.exists() {
        return true;
    }
    std::process::Command::new("pgrep")
        .args(["-x", "at-spi-bus-laun"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(not(target_os = "linux"))]
pub fn detect_atspi_bus() -> bool {
    false
}

#[cfg(target_os = "linux")]
pub fn collect_elements(
    app_filter: &str,
    window_filter: &str,
    max_depth: usize,
    max_nodes: usize,
    interactive_only: bool,
) -> Result<Vec<A11yElement>, String> {
    let api = a11y_ffi::api().ok_or("libatspi.so.0 unavailable")?;
    let desk = a11y_ffi::get_desktop(api);
    if desk.is_null() {
        return Err("atspi_get_desktop(0) returned null".to_string());
    }
    let mut elements = Vec::new();
    let app_q = app_filter.trim().to_ascii_lowercase();
    let win_q = window_filter.trim().to_ascii_lowercase();
    let mut ref_seq = 0usize;
    let app_n = a11y_ffi::child_count(api, desk);

    for app_idx in 0..app_n {
        let app = a11y_ffi::child_at(api, desk, app_idx);
        if app.is_null() {
            continue;
        }
        let app_name = a11y_ffi::node_name(api, app);
        if !app_q.is_empty() && !app_name.to_ascii_lowercase().contains(&app_q) {
            a11y_ffi::unref_obj(api, app);
            continue;
        }
        let win_n = a11y_ffi::child_count(api, app);
        for win_idx in 0..win_n {
            let win = a11y_ffi::child_at(api, app, win_idx);
            if win.is_null() {
                continue;
            }
            let win_name = a11y_ffi::node_name(api, win);
            if !win_q.is_empty() && !win_name.to_ascii_lowercase().contains(&win_q) {
                a11y_ffi::unref_obj(api, win);
                continue;
            }
            let win_bounds = a11y_ffi::node_extents(api, win);
            let mut queue: VecDeque<(*mut std::ffi::c_void, usize, Vec<i32>)> = VecDeque::new();
            queue.push_back((win, 0, Vec::new()));
            let mut visited = 0usize;
            while let Some((node, depth, path)) = queue.pop_front() {
                if elements.len() >= max_nodes || visited >= max_nodes.saturating_mul(12) {
                    a11y_ffi::unref_obj(api, node);
                    break;
                }
                visited += 1;
                let role = a11y_ffi::node_role_name(api, node);
                let name = a11y_ffi::node_name(api, node);
                let description = a11y_ffi::node_description(api, node);
                let states = a11y_ffi::node_states(api, node);
                let actions = a11y_ffi::node_actions(api, node);
                let bounds = a11y_ffi::node_extents(api, node);
                let inter = element_is_interactive(&role, &actions, &states);
                if depth > 0
                    && if interactive_only {
                        inter
                    } else {
                        inter || !name.trim().is_empty()
                    }
                {
                    ref_seq += 1;
                    let space = classify_coords_space(win_bounds, bounds);
                    elements.push(A11yElement {
                        ref_id: format!("e{ref_seq}"),
                        app: app_name.clone(),
                        window: win_name.clone(),
                        path: path.clone(),
                        role,
                        name,
                        description,
                        states,
                        actions,
                        bounds,
                        center: [bounds[0] + bounds[2] / 2, bounds[1] + bounds[3] / 2],
                        coords_space: space.to_string(),
                    });
                }
                if depth < max_depth && elements.len() < max_nodes {
                    let cn = a11y_ffi::child_count(api, node).min(64);
                    for ci in 0..cn {
                        let ch = a11y_ffi::child_at(api, node, ci);
                        if !ch.is_null() {
                            let mut next_path = path.clone();
                            next_path.push(ci);
                            queue.push_back((ch, depth + 1, next_path));
                        }
                    }
                }
                a11y_ffi::unref_obj(api, node);
            }
            while let Some((leftover, _, _)) = queue.pop_front() {
                a11y_ffi::unref_obj(api, leftover);
            }
        }
        a11y_ffi::unref_obj(api, app);
    }
    a11y_ffi::unref_obj(api, desk);
    Ok(elements)
}

#[cfg(not(target_os = "linux"))]
pub fn collect_elements(
    _: &str,
    _: &str,
    _: usize,
    _: usize,
    _: bool,
) -> Result<Vec<A11yElement>, String> {
    Err("AT-SPI2 is only available on Linux".to_string())
}

#[cfg(target_os = "linux")]
fn locate_cached_node(api: &AtspiApi, entry: &A11yElement) -> Option<*mut std::ffi::c_void> {
    let desk = a11y_ffi::get_desktop(api);
    if desk.is_null() {
        return None;
    }
    let app_n = a11y_ffi::child_count(api, desk);
    for app_idx in 0..app_n {
        let app = a11y_ffi::child_at(api, desk, app_idx);
        if app.is_null() {
            continue;
        }
        if a11y_ffi::node_name(api, app) != entry.app {
            a11y_ffi::unref_obj(api, app);
            continue;
        }
        let win_n = a11y_ffi::child_count(api, app);
        for win_idx in 0..win_n {
            let win = a11y_ffi::child_at(api, app, win_idx);
            if win.is_null() {
                continue;
            }
            if a11y_ffi::node_name(api, win) != entry.window {
                a11y_ffi::unref_obj(api, win);
                continue;
            }
            let mut cur = win;
            let mut ok = true;
            for &step in &entry.path {
                if step < 0 || step >= a11y_ffi::child_count(api, cur) {
                    ok = false;
                    break;
                }
                let next = a11y_ffi::child_at(api, cur, step);
                a11y_ffi::unref_obj(api, cur);
                if next.is_null() {
                    cur = std::ptr::null_mut();
                    ok = false;
                    break;
                }
                cur = next;
            }
            if ok && !cur.is_null() {
                a11y_ffi::unref_obj(api, app);
                a11y_ffi::unref_obj(api, desk);
                return Some(cur);
            }
            a11y_ffi::unref_obj(api, cur);
        }
        a11y_ffi::unref_obj(api, app);
    }
    a11y_ffi::unref_obj(api, desk);
    None
}

#[cfg(target_os = "linux")]
pub fn invoke_ref_action(
    ref_id: &str,
    action: Option<&str>,
) -> Result<(A11yElement, String), String> {
    let entry = find_entry_in_cache(&default_cache_path(), ref_id).ok_or_else(|| {
        format!("ref '{ref_id}' not found in cache (run `ior-desktop a11y tree` first)")
    })?;
    let api = a11y_ffi::api().ok_or("libatspi.so.0 unavailable")?;
    let node = locate_cached_node(api, &entry)
        .ok_or_else(|| format!("ref '{ref_id}' is stale (window or widget closed)"))?;
    let res = a11y_ffi::node_do_action(api, node, action);
    a11y_ffi::unref_obj(api, node);
    res.map(|act_name| (entry, act_name))
}

#[cfg(not(target_os = "linux"))]
pub fn invoke_ref_action(_: &str, _: Option<&str>) -> Result<(A11yElement, String), String> {
    Err("AT-SPI2 is only available on Linux".to_string())
}

#[cfg(target_os = "linux")]
pub fn set_ref_text(ref_id: &str, text: &str) -> Result<A11yElement, String> {
    let entry = find_entry_in_cache(&default_cache_path(), ref_id)
        .ok_or_else(|| format!("ref '{ref_id}' not found"))?;
    let api = a11y_ffi::api().ok_or("libatspi.so.0 unavailable")?;
    let node = locate_cached_node(api, &entry).ok_or_else(|| format!("ref '{ref_id}' is stale"))?;
    let res = a11y_ffi::node_set_text(api, node, text);
    a11y_ffi::unref_obj(api, node);
    res.map(|()| entry)
}

#[cfg(not(target_os = "linux"))]
pub fn set_ref_text(_: &str, _: &str) -> Result<A11yElement, String> {
    Err("AT-SPI2 is only available on Linux".to_string())
}

pub fn query_som_boxes() -> Vec<SomBox> {
    let Ok(els) = collect_elements("", "", 12, 80, true) else {
        return Vec::new();
    };
    let _ = write_private_cache(&default_cache_path(), &els);
    els.into_iter()
        .filter(|e| e.coords_space == "screen" && e.bounds[2] >= 6 && e.bounds[3] >= 6)
        .map(|e| {
            let raw = if !e.name.is_empty() { &e.name } else { &e.role };
            let label: String = raw
                .chars()
                .map(|c| if c == '\t' || c == '\n' { ' ' } else { c })
                .take(40)
                .collect();
            SomBox {
                ref_id: e.ref_id,
                x: e.bounds[0],
                y: e.bounds[1],
                w: e.bounds[2],
                h: e.bounds[3],
                role: e.role,
                label,
            }
        })
        .collect()
}

pub fn query_compact_summary(max_lines: usize) -> String {
    let Ok(els) = collect_elements("", "", 10, max_lines, true) else {
        return String::new();
    };
    let _ = write_private_cache(&default_cache_path(), &els);
    let mut out = String::new();
    for e in els.iter().take(max_lines) {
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
        out.push_str(&format!(
            "{}\t{}\t{}\t{}={},{},{},{}\tacts={}\tapp={}\twin={}\n",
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
        ));
    }
    out
}

pub fn query_elements_json(max_nodes: usize) -> JsonVal {
    match collect_elements("", "", 10, max_nodes, true) {
        Ok(els) => {
            let _ = write_private_cache(&default_cache_path(), &els);
            JsonVal::Arr(els.iter().map(element_to_json).collect())
        }
        Err(_) => JsonVal::Arr(Vec::new()),
    }
}
