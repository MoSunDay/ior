//! Pure platform-independent parsing, coordinate clamping, and classification
//! helpers shared across pointer, keyboard, screenshot, vision, and AT-SPI2.

pub const BTN_LEFT: u32 = 0x110;
pub const BTN_RIGHT: u32 = 0x111;
pub const BTN_MIDDLE: u32 = 0x112;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenPoint {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegionRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KeyCombo {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub super_mod: bool,
    pub key_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeMode {
    Auto,
    KeysOnly,
    PasteOnly,
}

pub fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

pub fn parse_mouse_button(name: &str) -> Option<u32> {
    match name.trim().to_ascii_lowercase().as_str() {
        "left" | "l" | "1" => Some(BTN_LEFT),
        "right" | "r" | "2" | "3" => Some(BTN_RIGHT),
        "middle" | "mid" | "m" => Some(BTN_MIDDLE),
        _ => None,
    }
}

pub fn parse_point_spec(spec: &str) -> Option<ScreenPoint> {
    let (sx, sy) = spec.split_once(',')?;
    if sy.contains(',') {
        return None;
    }
    Some(ScreenPoint {
        x: sx.trim().parse::<i32>().ok()?,
        y: sy.trim().parse::<i32>().ok()?,
    })
}

pub fn parse_region_spec(spec: &str) -> Option<RegionRect> {
    let parts: Vec<&str> = spec.split(',').collect();
    if parts.len() != 4 {
        return None;
    }
    let x = parts[0].trim().parse::<i32>().ok()?;
    let y = parts[1].trim().parse::<i32>().ok()?;
    let w = parts[2].trim().parse::<i32>().ok()?;
    let h = parts[3].trim().parse::<i32>().ok()?;
    if w <= 0 || h <= 0 {
        return None;
    }
    Some(RegionRect { x, y, w, h })
}

pub fn parse_key_combo(spec: &str) -> Option<KeyCombo> {
    if spec.is_empty() {
        return None;
    }
    if spec == "+" {
        return Some(KeyCombo {
            key_name: "plus".to_string(),
            ..Default::default()
        });
    }
    let parts: Vec<&str> = spec.split('+').collect();
    let mut combo = KeyCombo::default();
    for m in &parts[..parts.len() - 1] {
        match m.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => combo.ctrl = true,
            "shift" => combo.shift = true,
            "alt" | "mod1" => combo.alt = true,
            "super" | "meta" | "win" | "logo" | "mod4" | "command" | "cmd" => {
                combo.super_mod = true
            }
            _ => return None,
        }
    }
    let key = parts.last()?.to_string();
    if key.is_empty() {
        return None;
    }
    combo.key_name = key;
    Some(combo)
}

pub fn clamp_to_extent(coord: i32, origin: i32, extent: i32) -> u32 {
    if extent <= 1 {
        return 0;
    }
    let rel = coord.saturating_sub(origin);
    if rel < 0 {
        0
    } else if rel >= extent {
        (extent - 1) as u32
    } else {
        rel as u32
    }
}

pub fn is_pure_printable_ascii(text: &str) -> bool {
    text.bytes().all(|b| (0x20..=0x7E).contains(&b))
}

pub fn is_terminal_app_id(app_id: &str) -> bool {
    let low = app_id.to_ascii_lowercase();
    const TERMS: &[&str] = &[
        "terminator",
        "kitty",
        "alacritty",
        "foot",
        "wezterm",
        "gnome-terminal",
        "konsole",
        "xterm",
        "xfce4-terminal",
        "tilix",
        "urxvt",
    ];
    TERMS.iter().any(|t| low.contains(t))
}

pub fn extract_opencoder_session_id(stderr: &str) -> Option<String> {
    let needle = "[session ";
    let idx = stderr.rfind(needle)? + needle.len();
    let rest = &stderr[idx..];
    let end = rest.find(']')?;
    let id = &rest[..end];
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    Some(id.to_string())
}

pub fn classify_coords_space(win_bounds: [i32; 4], el_bounds: [i32; 4]) -> &'static str {
    let [wx, wy, ww, wh] = win_bounds;
    let [ex, ey, ew, eh] = el_bounds;
    if ew <= 0 || eh <= 0 || ex < -2000 || ey < -2000 {
        return "none";
    }
    if wx != 0 || wy != 0 {
        return "screen";
    }
    if ww > 0 && wh > 0 {
        return "window-relative";
    }
    "none"
}

pub fn current_uid() -> u32 {
    if let Ok(text) = std::fs::read_to_string("/proc/self/status") {
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("Uid:") {
                if let Some(uid) = rest.split_whitespace().next().and_then(|s| s.parse().ok()) {
                    return uid;
                }
            }
        }
    }
    0
}
