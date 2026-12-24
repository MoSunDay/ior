//! Pure-Rust Fcitx D-Bus Portal server (`org.freedesktop.portal.Fcitx` &
//! `org.fcitx.Fcitx5`) compatible with WeChat (`WeChatAppEx`), Qt5/Qt6, and SDL
//! without running `fcitx5` or linking any fcitx5 library.
//!
//! Pure-functional `struct` + free functions (0 `class`, zero external crates).

use std::collections::HashMap;

use ::voice::hotkey::MOD_MASK;

use crate::controller;
use crate::controller_types::{ControllerEffect, CursorRect, DaemonController, FrontendKind, IcId};
use crate::dbus_fcitx_xml::{IC1_INTROSPECT_XML, IM1_INTROSPECT_XML};
use crate::dbus_ffi::{
    self, dbus_api, DBusApi, DBusBus, DBusMessage, DBUS_MESSAGE_TYPE_METHOD_CALL,
    DBUS_MESSAGE_TYPE_SIGNAL, DBUS_NAME_FLAG_ALLOW_REPLACEMENT, DBUS_NAME_FLAG_REPLACE_EXISTING,
};
use crate::dbus_msg;

pub use crate::dbus_fcitx_xml::{
    apply_fcitx_effects, capability_to_purpose, emit_clear_preedit, emit_commit_string,
    emit_forward_key, make_ic_uuid, parse_create_ic_props,
};

pub const FCITX_PORTAL_BUS_NAME: &str = "org.freedesktop.portal.Fcitx";
pub const FCITX5_BUS_NAME: &str = "org.fcitx.Fcitx5";
pub const FCITX_PORTAL_PATH: &str = "/org/freedesktop/portal/inputmethod";
pub const FCITX_LEGACY_PATH: &str = "/inputmethod";
pub const FCITX_IC_PREFIX: &str = "/org/freedesktop/portal/inputcontext/";
pub const FCITX_IM1_IFACE: &str = "org.fcitx.Fcitx.InputMethod1";
pub const FCITX_IC1_IFACE: &str = "org.fcitx.Fcitx.InputContext1";

const KEY_STATE_REPEAT: u32 = 1 << 25;

/// Metadata linking a dynamic Fcitx D-Bus IC object path to `DaemonController`.
#[derive(Debug, Clone)]
pub struct FcitxIcEntry {
    pub path: String,
    pub uuid: [u8; 16],
    pub ic_id: IcId,
    pub owner: String,
}

/// Owned Fcitx D-Bus Portal state.
#[derive(Default)]
pub struct FcitxPortalState {
    pub by_path: HashMap<String, FcitxIcEntry>,
    pub path_by_ic: HashMap<IcId, String>,
    pub next_seq: u64,
    pub registered: bool,
}

pub fn new_fcitx_portal() -> FcitxPortalState {
    FcitxPortalState::default()
}

/// Requests `org.freedesktop.portal.Fcitx` & `org.fcitx.Fcitx5` names and
/// subscribes to `NameOwnerChanged` for automatic peer IC cleanup.
pub fn register_fcitx_portal(bus: &mut DBusBus, st: &mut FcitxPortalState) -> Result<(), String> {
    dbus_ffi::enable_server_inbox(bus);
    let flags = DBUS_NAME_FLAG_ALLOW_REPLACEMENT | DBUS_NAME_FLAG_REPLACE_EXISTING;
    let _ = dbus_ffi::request_name(bus, FCITX_PORTAL_BUS_NAME, flags)?;
    let _ = dbus_ffi::request_name(bus, FCITX5_BUS_NAME, flags)?;
    dbus_ffi::ensure_name_owner_watch(bus)?;
    st.registered = true;
    Ok(())
}

/// Handles one inbound `DBusMessage` if it targets the Fcitx portal or a peer
/// disconnect signal. Returns `(handled, remaining_effects)`.
///
/// # Safety
/// `msg` must be a valid non-null `DBusMessage*`.
pub unsafe fn handle_message(
    bus: &DBusBus,
    st: &mut FcitxPortalState,
    ctrl: &mut DaemonController,
    msg: *mut DBusMessage,
) -> (bool, Vec<ControllerEffect>) {
    let Some(api) = dbus_api() else {
        return (false, Vec::new());
    };
    let kind = dbus_msg::msg_type(api, msg);
    let iface = dbus_msg::msg_interface(api, msg).unwrap_or_default();
    let member = dbus_msg::msg_member(api, msg).unwrap_or_default();
    let path = dbus_msg::msg_path(api, msg).unwrap_or_default();

    if kind == DBUS_MESSAGE_TYPE_SIGNAL
        && iface == "org.freedesktop.DBus"
        && member == "NameOwnerChanged"
    {
        let effs = handle_name_owner_changed(api, st, ctrl, msg);
        return (false, effs);
    }
    if kind != DBUS_MESSAGE_TYPE_METHOD_CALL {
        return (false, Vec::new());
    }

    let is_im_path = path == FCITX_PORTAL_PATH || path == FCITX_LEGACY_PATH;
    let is_ic_path = path.starts_with(FCITX_IC_PREFIX);
    if !is_im_path && !is_ic_path {
        return (false, Vec::new());
    }

    if iface == "org.freedesktop.DBus.Peer" && member == "Ping" {
        let _ = dbus_msg::send_empty_reply(bus, msg);
        return (true, Vec::new());
    }
    if iface == "org.freedesktop.DBus.Introspectable" && member == "Introspect" {
        let xml = if is_im_path {
            IM1_INTROSPECT_XML
        } else {
            IC1_INTROSPECT_XML
        };
        let _ = dbus_msg::send_string_reply(bus, msg, xml);
        return (true, Vec::new());
    }
    if is_im_path && (iface == FCITX_IM1_IFACE || iface.is_empty()) {
        return (
            handle_im1_call(api, bus, st, ctrl, msg, &member),
            Vec::new(),
        );
    }
    if is_ic_path && (iface == FCITX_IC1_IFACE || iface.is_empty()) {
        return handle_ic1_call(api, bus, st, ctrl, msg, &path, &member);
    }
    (false, Vec::new())
}

/// Reclaims all ICs owned by disconnected peer `owner`.
pub fn reclaim_peer_ics(
    st: &mut FcitxPortalState,
    ctrl: &mut DaemonController,
    owner: &str,
) -> Vec<ControllerEffect> {
    let dead_paths: Vec<String> = st
        .by_path
        .iter()
        .filter(|(_, e)| e.owner == owner)
        .map(|(p, _)| p.clone())
        .collect();
    let mut effects = Vec::new();
    for path in dead_paths {
        if let Some(entry) = st.by_path.remove(&path) {
            st.path_by_ic.remove(&entry.ic_id);
            effects.extend(controller::destroy_ic(ctrl, entry.ic_id));
        }
    }
    effects
}

unsafe fn handle_name_owner_changed(
    api: &DBusApi,
    st: &mut FcitxPortalState,
    ctrl: &mut DaemonController,
    msg: *mut DBusMessage,
) -> Vec<ControllerEffect> {
    let Some(mut it) = dbus_msg::iter_init(api, msg) else {
        return Vec::new();
    };
    let _name = dbus_msg::iter_read_string(api, &mut it);
    let old_owner = dbus_msg::iter_read_string(api, &mut it).unwrap_or_default();
    let new_owner = dbus_msg::iter_read_string(api, &mut it).unwrap_or_default();
    if !old_owner.is_empty() && new_owner.is_empty() {
        reclaim_peer_ics(st, ctrl, &old_owner)
    } else {
        Vec::new()
    }
}

unsafe fn handle_im1_call(
    api: &DBusApi,
    bus: &DBusBus,
    st: &mut FcitxPortalState,
    ctrl: &mut DaemonController,
    msg: *mut DBusMessage,
    member: &str,
) -> bool {
    match member {
        "Version" => {
            let rep = (api.message_new_method_return)(msg);
            if !rep.is_null() {
                let mut it = dbus_msg::new_iter();
                (api.message_iter_init_append)(rep, &mut it);
                let _ = dbus_msg::append_u32(api, &mut it, 1);
                let _ = dbus_msg::send_and_unref(bus, rep);
            }
            true
        }
        "CreateInputContext" => {
            let pairs = dbus_msg::iter_init(api, msg)
                .map(|mut it| dbus_msg::iter_read_ss_pairs(api, &mut it))
                .unwrap_or_default();
            let (is_x11, app) = parse_create_ic_props(&pairs);
            let owner = dbus_msg::msg_sender(api, msg).unwrap_or_default();
            st.next_seq = st.next_seq.wrapping_add(1);
            let path = format!("{FCITX_IC_PREFIX}{}", st.next_seq);
            let uuid = make_ic_uuid(st.next_seq);
            let ic_id = controller::register_ic(ctrl, FrontendKind::DbusFcitx, is_x11, &app);
            st.path_by_ic.insert(ic_id, path.clone());
            st.by_path.insert(
                path.clone(),
                FcitxIcEntry {
                    path: path.clone(),
                    uuid,
                    ic_id,
                    owner,
                },
            );
            let rep = (api.message_new_method_return)(msg);
            if !rep.is_null() {
                let mut it = dbus_msg::new_iter();
                (api.message_iter_init_append)(rep, &mut it);
                let _ = dbus_msg::append_object_path(api, &mut it, &path);
                let _ = dbus_msg::append_byte_array(api, &mut it, &uuid);
                let _ = dbus_msg::send_and_unref(bus, rep);
            }
            true
        }
        _ => false,
    }
}

unsafe fn handle_ic1_call(
    api: &DBusApi,
    bus: &DBusBus,
    st: &mut FcitxPortalState,
    ctrl: &mut DaemonController,
    msg: *mut DBusMessage,
    path: &str,
    member: &str,
) -> (bool, Vec<ControllerEffect>) {
    let Some(entry) = st.by_path.get(path).cloned() else {
        let _ = dbus_msg::send_unknown_method_error(bus, msg, "unknown input context");
        return (true, Vec::new());
    };
    let mut effects = Vec::new();
    match member {
        "FocusIn" => {
            effects = controller::focus_in(ctrl, entry.ic_id);
            let _ = dbus_msg::send_empty_reply(bus, msg);
        }
        "FocusOut" => {
            effects = controller::focus_out(ctrl, entry.ic_id);
            let _ = dbus_msg::send_empty_reply(bus, msg);
        }
        "Reset" => {
            effects = controller::reset_ic(ctrl, entry.ic_id);
            let _ = dbus_msg::send_empty_reply(bus, msg);
        }
        "DestroyIC" => {
            st.by_path.remove(path);
            st.path_by_ic.remove(&entry.ic_id);
            effects = controller::destroy_ic(ctrl, entry.ic_id);
            let _ = dbus_msg::send_empty_reply(bus, msg);
        }
        "SetCapability" => {
            if let Some(mut it) = dbus_msg::iter_init(api, msg) {
                if let Some(cap) = dbus_msg::iter_read_u64(api, &mut it) {
                    effects =
                        controller::set_purpose(ctrl, entry.ic_id, capability_to_purpose(cap));
                }
            }
            let _ = dbus_msg::send_empty_reply(bus, msg);
        }
        "SetCursorRect" | "SetCursorRectV2" => {
            if let Some(mut it) = dbus_msg::iter_init(api, msg) {
                if let (Some(x), Some(y), Some(width), Some(height)) = (
                    dbus_msg::iter_read_i32(api, &mut it),
                    dbus_msg::iter_read_i32(api, &mut it),
                    dbus_msg::iter_read_i32(api, &mut it),
                    dbus_msg::iter_read_i32(api, &mut it),
                ) {
                    let scale = if member == "SetCursorRectV2" {
                        dbus_msg::iter_read_f64(api, &mut it)
                            .filter(|s| s.is_finite() && *s > 0.1)
                            .map_or(1.0, |s| s.clamp(0.5, 4.0))
                    } else {
                        1.0
                    };
                    effects = controller::set_cursor_rect(
                        ctrl,
                        entry.ic_id,
                        CursorRect {
                            x,
                            y,
                            width,
                            height,
                            scale_factor: scale,
                        },
                    );
                }
            }
            let _ = dbus_msg::send_empty_reply(bus, msg);
        }
        "SetSurroundingText" | "SetSurroundingTextPosition" => {
            let _ = dbus_msg::send_empty_reply(bus, msg);
        }
        "PrevPage" => {
            effects = controller::page_prev(ctrl);
            let _ = dbus_msg::send_empty_reply(bus, msg);
        }
        "NextPage" => {
            effects = controller::page_next(ctrl);
            let _ = dbus_msg::send_empty_reply(bus, msg);
        }
        "SelectCandidate" => {
            if let Some(mut it) = dbus_msg::iter_init(api, msg) {
                if let Some(idx) = dbus_msg::iter_read_i32(api, &mut it) {
                    if idx >= 0 {
                        effects = controller::select_candidate(ctrl, idx as u32);
                    }
                }
            }
            let _ = dbus_msg::send_empty_reply(bus, msg);
        }
        "ProcessKeyEvent" | "ProcessKeyEventBatch" => {
            return handle_key_rpc(
                api,
                bus,
                st,
                ctrl,
                msg,
                &entry,
                member == "ProcessKeyEventBatch",
            );
        }
        _ => return (false, Vec::new()),
    }
    (true, apply_fcitx_effects(bus, st, effects))
}

unsafe fn handle_key_rpc(
    api: &DBusApi,
    bus: &DBusBus,
    st: &FcitxPortalState,
    ctrl: &mut DaemonController,
    msg: *mut DBusMessage,
    entry: &FcitxIcEntry,
    is_batch: bool,
) -> (bool, Vec<ControllerEffect>) {
    let mut consumed = false;
    let mut effects = Vec::new();
    if let Some(mut it) = dbus_msg::iter_init(api, msg) {
        if let (Some(sym), Some(keycode), Some(state), Some(is_rel)) = (
            dbus_msg::iter_read_u32(api, &mut it),
            dbus_msg::iter_read_u32(api, &mut it),
            dbus_msg::iter_read_u32(api, &mut it),
            dbus_msg::iter_read_bool(api, &mut it),
        ) {
            let is_rep = (state & KEY_STATE_REPEAT) != 0;
            let out = controller::handle_key(
                ctrl,
                entry.ic_id,
                sym,
                state & MOD_MASK,
                keycode,
                is_rel,
                is_rep,
            );
            consumed = out.consumed;
            effects = out.effects;
        }
    }
    if is_batch {
        let mut commits = Vec::new();
        let mut rem = Vec::new();
        for eff in effects {
            match eff {
                ControllerEffect::CommitText {
                    ic,
                    frontend: FrontendKind::DbusFcitx,
                    text,
                } if ic == entry.ic_id => commits.push(text),
                other => rem.push(other),
            }
        }
        let rep = (api.message_new_method_return)(msg);
        if !rep.is_null() {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(rep, &mut it);
            let _ = dbus_msg::append_fcitx_batch_events(api, &mut it, &commits);
            let _ = dbus_msg::append_bool(api, &mut it, consumed);
            let _ = dbus_msg::send_and_unref(bus, rep);
        }
        return (true, apply_fcitx_effects(bus, st, rem));
    }
    let rem = apply_fcitx_effects(bus, st, effects);
    let rep = (api.message_new_method_return)(msg);
    if !rep.is_null() {
        let mut it = dbus_msg::new_iter();
        (api.message_iter_init_append)(rep, &mut it);
        let _ = dbus_msg::append_bool(api, &mut it, consumed);
        let _ = dbus_msg::send_and_unref(bus, rep);
    }
    (true, rem)
}
