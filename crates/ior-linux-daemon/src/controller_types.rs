//! Pure data types and effect model for the Linux daemon host controller.

use std::collections::{HashMap, HashSet};

use ior_engine::engine_state::IorEngine;

/// Debounce delay before persisting learned user dictionary snapshots (2 s).
pub const USERDB_SAVE_DELAY_MS: u64 = 2_000;
/// Voice / OpenCoder background poll cadence (50 ms).
pub const VOICE_POLL_INTERVAL_MS: u64 = 50;

/// Unique opaque identifier for a registered client input context.
pub type IcId = u64;

/// Which Linux frontend protocol owns an input context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FrontendKind {
    WaylandV1,
    WaylandV2,
    DbusFcitx,
    DbusIbus,
    Xim,
}

/// Semantic content purpose reported by the client text field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputPurpose {
    #[default]
    Normal,
    Password,
    Pin,
}

/// Client-reported caret rectangle in frontend coordinate space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CursorRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub scale_factor: f64,
}

impl Default for CursorRect {
    fn default() -> Self {
        Self {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            scale_factor: 1.0,
        }
    }
}

/// True when `rect` carries a non-zero caret location or extent.
pub fn has_valid_cursor_rect(rect: CursorRect) -> bool {
    rect.width > 0 || rect.height > 0 || rect.x != 0 || rect.y != 0
}

/// Per-client input context metadata tracked by [`DaemonController`].
#[derive(Debug, Clone, PartialEq)]
pub struct IcRecord {
    pub id: IcId,
    pub frontend: FrontendKind,
    pub focused: bool,
    pub purpose: InputPurpose,
    pub cursor: CursorRect,
    pub is_x11: bool,
    pub app_name: String,
}

/// Logical daemon timers scheduled by the host event loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimerKind {
    VoicePoll,
    HintClear,
    VoiceErrorDismiss,
    UserdbSave,
}

/// Snapshot of tray-visible state exported to StatusNotifierItem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TraySnapshot {
    pub ascii_mode: bool,
    pub full_width: bool,
    pub delete_mode: bool,
    pub pin_mode: bool,
    pub voice_active: bool,
    pub opencoder_active: bool,
}

/// Declarative side-effect emitted by controller transitions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControllerEffect {
    CommitText {
        ic: IcId,
        frontend: FrontendKind,
        text: String,
    },
    ClearInlinePreedit {
        ic: IcId,
        frontend: FrontendKind,
    },
    PresentCui {
        ic: IcId,
    },
    HideCui,
    ArmTimer {
        kind: TimerKind,
        delay_ms: u64,
    },
    DisarmTimer {
        kind: TimerKind,
    },
    LaunchSettings {
        quick_add: bool,
    },
    UpdateTray(TraySnapshot),
}

/// Result of routing one translated key event through `controller::handle_key`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyOutcome {
    pub consumed: bool,
    pub filter_only: bool,
    pub effects: Vec<ControllerEffect>,
}

/// Single-threaded state owned by the Linux daemon main loop.
pub struct DaemonController {
    pub engine: IorEngine,
    pub ics: HashMap<IcId, IcRecord>,
    pub next_ic_id: IcId,
    pub focused_ic: Option<IcId>,
    pub panel_owner_ic: Option<IcId>,
    pub consumed_key_ids: HashSet<u32>,
    pub userdb_dirty: bool,
    pub(crate) voice_poll_armed: bool,
    pub(crate) last_tray: Option<TraySnapshot>,
}
