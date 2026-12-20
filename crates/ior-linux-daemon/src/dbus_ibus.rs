//! Pure-Rust IBus D-Bus Portal server (`org.freedesktop.portal.IBus`) compatible
//! with `GLFW_IM_MODULE=ibus`, Flatpak, and GTK-ibus clients without `ibus-daemon`.
//!
//! Pure-functional `struct` + free functions (0 `class`, zero external crates).
//! Shares the exact same `DBusBus` connection as `dbus_fcitx` and `tray_sni`.

use std::collections::HashMap;

use crate::controller;
use crate::controller_types::{ControllerEffect, CursorRect, DaemonController, FrontendKind, IcId};
use crate::dbus_ffi::{
    self, dbus_api, DBusApi, DBusBus, DBusMessage, DBUS_MESSAGE_TYPE_METHOD_CALL,
    DBUS_MESSAGE_TYPE_SIGNAL, DBUS_NAME_FLAG_ALLOW_REPLACEMENT, DBUS_NAME_FLAG_REPLACE_EXISTING,
    DBUS_TYPE_STRUCT, DBUS_TYPE_VARIANT,
};
use crate::dbus_ibus_xml::{IBUS_IC_INTROSPECT_XML, IBUS_PORTAL_INTROSPECT_XML};
use crate::dbus_msg;

pub use crate::dbus_ibus_xml::{
    apply_ibus_effects, emit_commit_text, emit_forward_key_event, emit_hide_preedit,
    ibus_content_type_to_purpose, ibus_state_to_mods_and_release, IBUS_PURPOSE_PASSWORD,
    IBUS_PURPOSE_PIN, IBUS_RELEASE_MASK, IBUS_SUPER_MASK,
};

pub const IBUS_PORTAL_BUS_NAME: &str = "org.freedesktop.portal.IBus";
pub const IBUS_PORTAL_PATH: &str = "/org/freedesktop/IBus";
pub const IBUS_IC_PREFIX: &str = "/org/freedesktop/IBus/InputContext_";
pub const IBUS_PORTAL_IFACE: &str = "org.freedesktop.IBus.Portal";
pub const IBUS_IC_IFACE: &str = "org.freedesktop.IBus.InputContext";
pub const IBUS_SVC_IFACE: &str = "org.freedesktop.IBus.Service";

/// Metadata linking a dynamic IBus IC object path to `DaemonController`.
#[derive(Debug, Clone)]
pub struct IbusIcEntry {
    pub path: String,
    pub ic_id: IcId,
    pub owner: String,
}

/// Owned IBus D-Bus Portal state.
#[derive(Default)]
pub struct IbusPortalState {
    pub by_path: HashMap<String, IbusIcEntry>,
    pub path_by_ic: HashMap<IcId, String>,
    pub next_seq: u64,
    pub registered: bool,
}

pub fn new_ibus_portal() -> IbusPortalState {
    IbusPortalState::default()
}

/// Requests `org.freedesktop.portal.IBus` and subscribes to `NameOwnerChanged`.
pub fn register_ibus_portal(bus: &mut DBusBus, st: &mut IbusPortalState) -> Result<(), String> {
    dbus_ffi::enable_server_inbox(bus);
    let flags = DBUS_NAME_FLAG_ALLOW_REPLACEMENT | DBUS_NAME_FLAG_REPLACE_EXISTING;
    let _ = dbus_ffi::request_name(bus, IBUS_PORTAL_BUS_NAME, flags)?;
    dbus_ffi::add_match(
        bus,
        "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged'",
    )?;
    st.registered = true;
    Ok(())
}

/// Handles one inbound `DBusMessage` if it targets the IBus portal or a peer
/// disconnect signal. Returns `(handled, remaining_effects)`.
///
/// # Safety
/// `msg` must be a valid non-null `DBusMessage*`.
pub unsafe fn handle_message(
    bus: &DBusBus,
    st: &mut IbusPortalState,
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

    let is_portal = path == IBUS_PORTAL_PATH;
    let is_ic = path.starts_with(IBUS_IC_PREFIX);
    if !is_portal && !is_ic {
        return (false, Vec::new());
    }

    if iface == "org.freedesktop.DBus.Peer" && member == "Ping" {
        let _ = dbus_msg::send_empty_reply(bus, msg);
        return (true, Vec::new());
    }
    if iface == "org.freedesktop.DBus.Introspectable" && member == "Introspect" {
        let xml = if is_portal {
            IBUS_PORTAL_INTROSPECT_XML
        } else {
            IBUS_IC_INTROSPECT_XML
        };
        let _ = dbus_msg::send_string_reply(bus, msg, xml);
        return (true, Vec::new());
    }
    if is_portal
        && (iface == IBUS_PORTAL_IFACE || iface.is_empty())
        && member == "CreateInputContext"
    {
        return (handle_create_ic(api, bus, st, ctrl, msg), Vec::new());
    }
    if is_ic && iface == "org.freedesktop.DBus.Properties" {
        return handle_ic_properties(api, bus, st, ctrl, msg, &path, &member);
    }
    if is_ic && (iface == IBUS_IC_IFACE || iface == IBUS_SVC_IFACE || iface.is_empty()) {
        return handle_ic_call(api, bus, st, ctrl, msg, &path, &member);
    }
    (false, Vec::new())
}

/// Reclaims all IBus ICs owned by disconnected peer `owner`.
pub fn reclaim_peer_ics(
    st: &mut IbusPortalState,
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
    st: &mut IbusPortalState,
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

unsafe fn handle_create_ic(
    api: &DBusApi,
    bus: &DBusBus,
    st: &mut IbusPortalState,
    ctrl: &mut DaemonController,
    msg: *mut DBusMessage,
) -> bool {
    let client_name = dbus_msg::iter_init(api, msg)
        .and_then(|mut it| dbus_msg::iter_read_string(api, &mut it))
        .unwrap_or_else(|| "ibus-client".to_string());
    let owner = dbus_msg::msg_sender(api, msg).unwrap_or_default();
    st.next_seq = st.next_seq.wrapping_add(1);
    let path = format!("{IBUS_IC_PREFIX}{}", st.next_seq);
    let ic_id = controller::register_ic(ctrl, FrontendKind::DbusIbus, false, &client_name);
    st.path_by_ic.insert(ic_id, path.clone());
    st.by_path.insert(
        path.clone(),
        IbusIcEntry {
            path: path.clone(),
            ic_id,
            owner,
        },
    );
    let rep = (api.message_new_method_return)(msg);
    if !rep.is_null() {
        let mut it = dbus_msg::new_iter();
        (api.message_iter_init_append)(rep, &mut it);
        let _ = dbus_msg::append_object_path(api, &mut it, &path);
        let _ = dbus_msg::send_and_unref(bus, rep);
    }
    true
}

unsafe fn handle_ic_properties(
    api: &DBusApi,
    bus: &DBusBus,
    st: &mut IbusPortalState,
    ctrl: &mut DaemonController,
    msg: *mut DBusMessage,
    path: &str,
    member: &str,
) -> (bool, Vec<ControllerEffect>) {
    let Some(entry) = st.by_path.get(path).cloned() else {
        let _ = dbus_msg::send_unknown_method_error(bus, msg, "unknown ibus input context");
        return (true, Vec::new());
    };
    if member == "Set" {
        let mut effects = Vec::new();
        if let Some(mut it) = dbus_msg::iter_init(api, msg) {
            let _iface = dbus_msg::iter_read_string(api, &mut it);
            let prop = dbus_msg::iter_read_string(api, &mut it).unwrap_or_default();
            if prop == "ContentType"
                && (api.message_iter_get_arg_type)(&mut it) == DBUS_TYPE_VARIANT
            {
                let mut var = dbus_msg::new_iter();
                (api.message_iter_recurse)(&mut it, &mut var);
                if (api.message_iter_get_arg_type)(&mut var) == DBUS_TYPE_STRUCT {
                    let mut st_it = dbus_msg::new_iter();
                    (api.message_iter_recurse)(&mut var, &mut st_it);
                    if let (Some(purpose), Some(hints)) = (
                        dbus_msg::iter_read_u32(api, &mut st_it),
                        dbus_msg::iter_read_u32(api, &mut st_it),
                    ) {
                        effects = controller::set_purpose(
                            ctrl,
                            entry.ic_id,
                            ibus_content_type_to_purpose(purpose, hints),
                        );
                    }
                }
            }
        }
        let _ = dbus_msg::send_empty_reply(bus, msg);
        return (true, apply_ibus_effects(bus, st, effects));
    }
    let _ = dbus_msg::send_unknown_method_error(bus, msg, "unsupported property method");
    (true, Vec::new())
}

unsafe fn handle_ic_call(
    api: &DBusApi,
    bus: &DBusBus,
    st: &mut IbusPortalState,
    ctrl: &mut DaemonController,
    msg: *mut DBusMessage,
    path: &str,
    member: &str,
) -> (bool, Vec<ControllerEffect>) {
    let Some(entry) = st.by_path.get(path).cloned() else {
        let _ = dbus_msg::send_unknown_method_error(bus, msg, "unknown ibus input context");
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
        "Destroy" => {
            st.by_path.remove(path);
            st.path_by_ic.remove(&entry.ic_id);
            effects = controller::destroy_ic(ctrl, entry.ic_id);
            let _ = dbus_msg::send_empty_reply(bus, msg);
        }
        "SetCursorLocation" | "SetCursorLocationRelative" => {
            if let Some(mut it) = dbus_msg::iter_init(api, msg) {
                if let (Some(x), Some(y), Some(width), Some(height)) = (
                    dbus_msg::iter_read_i32(api, &mut it),
                    dbus_msg::iter_read_i32(api, &mut it),
                    dbus_msg::iter_read_i32(api, &mut it),
                    dbus_msg::iter_read_i32(api, &mut it),
                ) {
                    effects = controller::set_cursor_rect(
                        ctrl,
                        entry.ic_id,
                        CursorRect {
                            x,
                            y,
                            width,
                            height,
                            scale_factor: 1.0,
                        },
                    );
                }
            }
            let _ = dbus_msg::send_empty_reply(bus, msg);
        }
        "SetContentType" => {
            if let Some(mut it) = dbus_msg::iter_init(api, msg) {
                if let (Some(purpose), Some(hints)) = (
                    dbus_msg::iter_read_u32(api, &mut it),
                    dbus_msg::iter_read_u32(api, &mut it),
                ) {
                    effects = controller::set_purpose(
                        ctrl,
                        entry.ic_id,
                        ibus_content_type_to_purpose(purpose, hints),
                    );
                }
            }
            let _ = dbus_msg::send_empty_reply(bus, msg);
        }
        "SetCapabilities" | "SetSurroundingText" | "Enable" | "Disable" => {
            let _ = dbus_msg::send_empty_reply(bus, msg);
        }
        "IsEnabled" => {
            let rep = (api.message_new_method_return)(msg);
            if !rep.is_null() {
                let mut it = dbus_msg::new_iter();
                (api.message_iter_init_append)(rep, &mut it);
                let _ = dbus_msg::append_bool(api, &mut it, true);
                let _ = dbus_msg::send_and_unref(bus, rep);
            }
        }
        "ProcessKeyEvent" => {
            let mut consumed = false;
            if let Some(mut it) = dbus_msg::iter_init(api, msg) {
                if let (Some(sym), Some(keycode), Some(state)) = (
                    dbus_msg::iter_read_u32(api, &mut it),
                    dbus_msg::iter_read_u32(api, &mut it),
                    dbus_msg::iter_read_u32(api, &mut it),
                ) {
                    let (mods, is_rel) = ibus_state_to_mods_and_release(state);
                    let out = controller::handle_key(
                        ctrl,
                        entry.ic_id,
                        sym,
                        mods,
                        keycode,
                        is_rel,
                        false,
                    );
                    consumed = out.consumed;
                    effects = out.effects;
                }
            }
            let rem = apply_ibus_effects(bus, st, effects);
            let rep = (api.message_new_method_return)(msg);
            if !rep.is_null() {
                let mut it = dbus_msg::new_iter();
                (api.message_iter_init_append)(rep, &mut it);
                let _ = dbus_msg::append_bool(api, &mut it, consumed);
                let _ = dbus_msg::send_and_unref(bus, rep);
            }
            return (true, rem);
        }
        _ => return (false, Vec::new()),
    }
    (true, apply_ibus_effects(bus, st, effects))
}
