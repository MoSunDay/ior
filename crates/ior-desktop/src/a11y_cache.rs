//! Pure cross-platform AT-SPI2 data structures, query matching, JSON
//! serialization, and atomic `0600` ref-cache persistence.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::input_parse::current_uid;
use crate::json::{json_obj, obj_arr, obj_get, obj_str, parse_json, to_json, JsonVal};

pub const INTERACTIVE_ROLES: &[&str] = &[
    "push button",
    "toggle button",
    "check box",
    "radio button",
    "menu item",
    "check menu item",
    "radio menu item",
    "menu",
    "page tab",
    "link",
    "text",
    "entry",
    "password text",
    "spin button",
    "combo box",
    "slider",
    "list item",
    "tree item",
    "icon",
    "switch",
    "document web",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SomBox {
    pub ref_id: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub role: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedElementRef {
    pub ref_id: String,
    pub coords_space: String,
    pub center_x: i32,
    pub center_y: i32,
    pub has_action: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A11yElement {
    pub ref_id: String,
    pub app: String,
    pub window: String,
    pub path: Vec<i32>,
    pub role: String,
    pub name: String,
    pub description: String,
    pub states: Vec<String>,
    pub actions: Vec<String>,
    pub bounds: [i32; 4],
    pub center: [i32; 2],
    pub coords_space: String,
}

pub fn default_cache_path() -> PathBuf {
    PathBuf::from(format!("/tmp/ior-desktop-refs-{}.json", current_uid()))
}

pub fn element_is_interactive(role: &str, actions: &[String], states: &[String]) -> bool {
    if !actions.is_empty() || INTERACTIVE_ROLES.contains(&role) {
        return true;
    }
    states.iter().any(|s| s == "editable" || s == "focusable")
}

pub fn matches_query(el: &A11yElement, query: &str, role_filter: &str) -> bool {
    let rf = role_filter.trim().to_ascii_lowercase();
    if !rf.is_empty() && !el.role.to_ascii_lowercase().contains(&rf) {
        return false;
    }
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return true;
    }
    let hay = format!("{} {} {}", el.name, el.description, el.role).to_ascii_lowercase();
    hay.contains(&q)
}

pub fn element_to_json(el: &A11yElement) -> JsonVal {
    json_obj(vec![
        ("ref", JsonVal::Str(el.ref_id.clone())),
        ("app", JsonVal::Str(el.app.clone())),
        ("window", JsonVal::Str(el.window.clone())),
        (
            "path",
            JsonVal::Arr(
                el.path
                    .iter()
                    .map(|&n| JsonVal::Int(i64::from(n)))
                    .collect(),
            ),
        ),
        ("role", JsonVal::Str(el.role.clone())),
        ("name", JsonVal::Str(el.name.clone())),
        ("description", JsonVal::Str(el.description.clone())),
        (
            "states",
            JsonVal::Arr(el.states.iter().cloned().map(JsonVal::Str).collect()),
        ),
        (
            "actions",
            JsonVal::Arr(el.actions.iter().cloned().map(JsonVal::Str).collect()),
        ),
        (
            "bounds",
            JsonVal::Arr(
                el.bounds
                    .iter()
                    .map(|&n| JsonVal::Int(i64::from(n)))
                    .collect(),
            ),
        ),
        (
            "center",
            JsonVal::Arr(
                el.center
                    .iter()
                    .map(|&n| JsonVal::Int(i64::from(n)))
                    .collect(),
            ),
        ),
        ("coords_space", JsonVal::Str(el.coords_space.clone())),
    ])
}

fn json_int_vec(v: Option<&[JsonVal]>) -> Vec<i32> {
    v.unwrap_or(&[])
        .iter()
        .filter_map(|x| match x {
            JsonVal::Int(n) => Some(*n as i32),
            _ => None,
        })
        .collect()
}

fn json_str_vec(v: Option<&[JsonVal]>) -> Vec<String> {
    v.unwrap_or(&[])
        .iter()
        .filter_map(|x| match x {
            JsonVal::Str(s) => Some(s.clone()),
            _ => None,
        })
        .collect()
}

pub fn element_from_json(v: &JsonVal) -> Option<A11yElement> {
    let ref_id = obj_str(v, "ref")?.to_string();
    let b = json_int_vec(obj_arr(v, "bounds"));
    let c = json_int_vec(obj_arr(v, "center"));
    let bounds = [
        *b.first().unwrap_or(&0),
        *b.get(1).unwrap_or(&0),
        *b.get(2).unwrap_or(&0),
        *b.get(3).unwrap_or(&0),
    ];
    let center = [
        *c.first().unwrap_or(&(bounds[0] + bounds[2] / 2)),
        *c.get(1).unwrap_or(&(bounds[1] + bounds[3] / 2)),
    ];
    Some(A11yElement {
        ref_id,
        app: obj_str(v, "app").unwrap_or("").to_string(),
        window: obj_str(v, "window").unwrap_or("").to_string(),
        path: json_int_vec(obj_arr(v, "path")),
        role: obj_str(v, "role").unwrap_or("").to_string(),
        name: obj_str(v, "name").unwrap_or("").to_string(),
        description: obj_str(v, "description").unwrap_or("").to_string(),
        states: json_str_vec(obj_arr(v, "states")),
        actions: json_str_vec(obj_arr(v, "actions")),
        bounds,
        center,
        coords_space: obj_str(v, "coords_space").unwrap_or("none").to_string(),
    })
}

pub fn write_private_cache(cache_path: &Path, elements: &[A11yElement]) -> Result<(), String> {
    let parent = cache_path.parent().unwrap_or_else(|| Path::new("/tmp"));
    fs::create_dir_all(parent).map_err(|e| format!("create_dir_all: {e}"))?;
    let tmp_path = parent.join(format!(
        ".ior-refs-{}-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let payload = json_obj(vec![(
        "elements",
        JsonVal::Arr(elements.iter().map(element_to_json).collect()),
    )]);
    let serialized = to_json(&payload);
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts
        .open(&tmp_path)
        .map_err(|e| format!("open tmp cache: {e}"))?;
    if let Err(e) = f.write_all(serialized.as_bytes()) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("write tmp cache: {e}"));
    }
    drop(f);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
    }
    if let Err(e) = fs::rename(&tmp_path, cache_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("rename cache: {e}"));
    }
    Ok(())
}

pub fn read_cache(cache_path: &Path) -> Vec<A11yElement> {
    let Ok(raw) = fs::read_to_string(cache_path) else {
        return Vec::new();
    };
    let Ok(val) = parse_json(&raw) else {
        return Vec::new();
    };
    obj_get(&val, "elements")
        .and_then(|v| match v {
            JsonVal::Arr(a) => Some(a.iter().filter_map(element_from_json).collect()),
            _ => None,
        })
        .unwrap_or_default()
}

pub fn find_entry_in_cache(cache_path: &Path, ref_id: &str) -> Option<A11yElement> {
    let want = ref_id.trim().to_ascii_lowercase();
    read_cache(cache_path)
        .into_iter()
        .find(|e| e.ref_id.to_ascii_lowercase() == want)
}

pub fn resolve_cached_ref_from(cache_path: &Path, ref_id: &str) -> Option<CachedElementRef> {
    let el = find_entry_in_cache(cache_path, ref_id)?;
    Some(CachedElementRef {
        ref_id: el.ref_id,
        coords_space: el.coords_space,
        center_x: el.center[0],
        center_y: el.center[1],
        has_action: !el.actions.is_empty(),
    })
}

pub fn resolve_cached_ref(ref_id: &str) -> Option<CachedElementRef> {
    resolve_cached_ref_from(&default_cache_path(), ref_id)
}
