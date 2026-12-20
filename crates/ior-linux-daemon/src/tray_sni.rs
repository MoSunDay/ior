//! Pure-Rust native `StatusNotifierItem` (SNI) + `com.canonical.dbusmenu`
//! system tray registering with `m0-panel`'s `org.kde.StatusNotifierWatcher`.
//!
//! Pure-functional `struct` + free functions (0 `class`, zero external crates).
//! Registers asynchronously (zero blocking on watcher absence) and automatically
//! re-registers whenever `org.kde.StatusNotifierWatcher` restarts.

use std::ffi::CString;
use std::process;

use crate::controller;
use crate::controller_types::{ControllerEffect, DaemonController, TraySnapshot};
use crate::dbus_ffi::{
    self, dbus_api, DBusApi, DBusBus, DBusMessage, DBUS_MESSAGE_TYPE_METHOD_CALL,
    DBUS_MESSAGE_TYPE_SIGNAL, DBUS_NAME_FLAG_ALLOW_REPLACEMENT, DBUS_NAME_FLAG_REPLACE_EXISTING,
};
use crate::dbus_msg;
use crate::tray_sni_encode::{
    append_all_sni_properties, append_dbusmenu_layout, append_sni_property_variant, append_var_str,
    append_var_u32, render_tray_badge_argb, MENU_INTROSPECT_XML, SNI_INTROSPECT_XML,
};

pub const SNI_PATH: &str = "/StatusNotifierItem";
pub const MENU_PATH: &str = "/MenuBar";
pub const SNI_IFACE: &str = "org.kde.StatusNotifierItem";
pub const SNI_WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
pub const SNI_WATCHER_PATH: &str = "/StatusNotifierWatcher";
pub const SNI_WATCHER_IFACE: &str = "org.kde.StatusNotifierWatcher";
pub const DBUSMENU_IFACE: &str = "com.canonical.dbusmenu";

pub const MENU_TOGGLE_ASCII: i32 = 1;
pub const MENU_FULL_WIDTH: i32 = 2;
pub const MENU_PIN_MODE: i32 = 3;
pub const MENU_DELETE_MODE: i32 = 4;
pub const MENU_SEP: i32 = 5;
pub const MENU_SETTINGS: i32 = 6;
pub const MENU_QUICK_ADD: i32 = 7;
pub const MENU_RELOAD: i32 = 8;

/// Owned native SNI + DBusMenu tray state.
pub struct TraySniState {
    pub bus_name: String,
    pub snapshot: TraySnapshot,
    pub menu_revision: u32,
    pub registered: bool,
    pub icon_zh: Vec<u8>,
    pub icon_en: Vec<u8>,
}

/// Allocates a `TraySniState` and pre-renders cached 24x24 ZH/EN ARGB32 badges.
pub fn new_tray_sni() -> TraySniState {
    TraySniState {
        bus_name: format!("org.kde.StatusNotifierItem-{}-1", process::id()),
        snapshot: TraySnapshot {
            ascii_mode: false,
            full_width: false,
            delete_mode: false,
            pin_mode: false,
            voice_active: false,
            opencoder_active: false,
        },
        menu_revision: 1,
        registered: false,
        icon_zh: render_tray_badge_argb(false),
        icon_en: render_tray_badge_argb(true),
    }
}

/// Claims our unique SNI bus name, subscribes to `StatusNotifierWatcher` restarts,
/// and sends an asynchronous `RegisterStatusNotifierItem` request.
pub fn register_tray_sni(bus: &mut DBusBus, st: &mut TraySniState) -> Result<(), String> {
    dbus_ffi::enable_server_inbox(bus);
    let flags = DBUS_NAME_FLAG_ALLOW_REPLACEMENT | DBUS_NAME_FLAG_REPLACE_EXISTING;
    let _ = dbus_ffi::request_name(bus, &st.bus_name, flags)?;
    dbus_ffi::add_match(
        bus,
        "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.kde.StatusNotifierWatcher'",
    )?;
    st.registered = true;
    send_register_with_watcher_async(bus, st);
    Ok(())
}

/// Sends non-blocking `RegisterStatusNotifierItem(st.bus_name)` to `m0-panel`.
pub fn send_register_with_watcher_async(bus: &DBusBus, st: &TraySniState) {
    let Some(api) = dbus_api() else {
        return;
    };
    let (Ok(dest), Ok(path), Ok(iface), Ok(member)) = (
        CString::new(SNI_WATCHER_NAME),
        CString::new(SNI_WATCHER_PATH),
        CString::new(SNI_WATCHER_IFACE),
        CString::new("RegisterStatusNotifierItem"),
    ) else {
        return;
    };
    unsafe {
        let msg = (api.message_new_method_call)(
            dest.as_ptr(),
            path.as_ptr(),
            iface.as_ptr(),
            member.as_ptr(),
        );
        if !msg.is_null() {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(msg, &mut it);
            let _ = dbus_msg::append_string(api, &mut it, &st.bus_name);
            let _ = dbus_msg::send_and_unref(bus, msg);
        }
    }
}

/// Updates tray state from `ControllerEffect::UpdateTray` and emits SNI/menu signals.
pub fn update_tray(bus: &DBusBus, st: &mut TraySniState, snap: TraySnapshot) {
    if st.snapshot == snap {
        return;
    }
    st.snapshot = snap;
    st.menu_revision = st.menu_revision.wrapping_add(1).max(1);
    if !st.registered {
        return;
    }
    let Some(api) = dbus_api() else {
        return;
    };
    unsafe {
        let sig_icon = dbus_msg::new_targeted_signal(api, SNI_PATH, SNI_IFACE, "NewIcon", None);
        let _ = dbus_msg::send_and_unref(bus, sig_icon);

        let sig_tip = dbus_msg::new_targeted_signal(api, SNI_PATH, SNI_IFACE, "NewToolTip", None);
        let _ = dbus_msg::send_and_unref(bus, sig_tip);

        let sig_st = dbus_msg::new_targeted_signal(api, SNI_PATH, SNI_IFACE, "NewStatus", None);
        if !sig_st.is_null() {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(sig_st, &mut it);
            let _ = dbus_msg::append_string(api, &mut it, "Active");
            let _ = dbus_msg::send_and_unref(bus, sig_st);
        }

        let sig_menu =
            dbus_msg::new_targeted_signal(api, MENU_PATH, DBUSMENU_IFACE, "LayoutUpdated", None);
        if !sig_menu.is_null() {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(sig_menu, &mut it);
            let _ = dbus_msg::append_u32(api, &mut it, st.menu_revision);
            let _ = dbus_msg::append_i32(api, &mut it, 0);
            let _ = dbus_msg::send_and_unref(bus, sig_menu);
        }
    }
}

/// Pure dispatcher mapping `com.canonical.dbusmenu` item IDs into controller effects.
pub fn dispatch_menu_click(ctrl: &mut DaemonController, item_id: i32) -> Vec<ControllerEffect> {
    match item_id {
        MENU_TOGGLE_ASCII => controller::toggle_ascii_mode(ctrl),
        MENU_FULL_WIDTH => controller::toggle_full_width(ctrl),
        MENU_PIN_MODE => controller::toggle_pin_mode(ctrl),
        MENU_DELETE_MODE => controller::toggle_delete_mode(ctrl),
        MENU_SETTINGS => vec![ControllerEffect::LaunchSettings { quick_add: false }],
        MENU_QUICK_ADD => vec![ControllerEffect::LaunchSettings { quick_add: true }],
        MENU_RELOAD => controller::reload_config(ctrl),
        _ => Vec::new(),
    }
}

/// Handles one inbound `DBusMessage` targeting `/StatusNotifierItem`, `/MenuBar`,
/// or `StatusNotifierWatcher` restarts (`NameOwnerChanged`).
///
/// # Safety
/// `msg` must be a valid non-null `DBusMessage*`.
pub unsafe fn handle_message(
    bus: &DBusBus,
    st: &mut TraySniState,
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
        if st.registered {
            if let Some(mut it) = dbus_msg::iter_init(api, msg) {
                let name = dbus_msg::iter_read_string(api, &mut it).unwrap_or_default();
                let _old = dbus_msg::iter_read_string(api, &mut it);
                let new_owner = dbus_msg::iter_read_string(api, &mut it).unwrap_or_default();
                if name == SNI_WATCHER_NAME && !new_owner.is_empty() {
                    send_register_with_watcher_async(bus, st);
                }
            }
        }
        return (false, Vec::new());
    }
    if kind != DBUS_MESSAGE_TYPE_METHOD_CALL {
        return (false, Vec::new());
    }
    if path != SNI_PATH && path != MENU_PATH {
        return (false, Vec::new());
    }
    if iface == "org.freedesktop.DBus.Peer" && member == "Ping" {
        let _ = dbus_msg::send_empty_reply(bus, msg);
        return (true, Vec::new());
    }
    if iface == "org.freedesktop.DBus.Introspectable" && member == "Introspect" {
        let xml = if path == SNI_PATH {
            SNI_INTROSPECT_XML
        } else {
            MENU_INTROSPECT_XML
        };
        let _ = dbus_msg::send_string_reply(bus, msg, xml);
        return (true, Vec::new());
    }
    if path == SNI_PATH {
        return handle_sni_call(api, bus, st, ctrl, msg, &iface, &member);
    }
    handle_menu_call(api, bus, st, ctrl, msg, &iface, &member)
}

unsafe fn handle_sni_call(
    api: &DBusApi,
    bus: &DBusBus,
    st: &mut TraySniState,
    ctrl: &mut DaemonController,
    msg: *mut DBusMessage,
    iface: &str,
    member: &str,
) -> (bool, Vec<ControllerEffect>) {
    if iface == "org.freedesktop.DBus.Properties" {
        match member {
            "Get" => {
                let prop = dbus_msg::iter_init(api, msg)
                    .and_then(|mut it| {
                        let _ = dbus_msg::iter_read_string(api, &mut it);
                        dbus_msg::iter_read_string(api, &mut it)
                    })
                    .unwrap_or_default();
                let rep = (api.message_new_method_return)(msg);
                let mut ok = false;
                if !rep.is_null() {
                    let mut it = dbus_msg::new_iter();
                    (api.message_iter_init_append)(rep, &mut it);
                    ok = append_sni_property_variant(api, &mut it, st, &prop);
                    if ok {
                        let _ = dbus_msg::send_and_unref(bus, rep);
                    } else {
                        (api.message_unref)(rep);
                    }
                }
                if !ok {
                    let _ = dbus_msg::send_unknown_method_error(bus, msg, "unknown SNI property");
                }
                return (true, Vec::new());
            }
            "GetAll" => {
                let rep = (api.message_new_method_return)(msg);
                if !rep.is_null() {
                    let mut it = dbus_msg::new_iter();
                    (api.message_iter_init_append)(rep, &mut it);
                    let _ = append_all_sni_properties(api, &mut it, st);
                    let _ = dbus_msg::send_and_unref(bus, rep);
                }
                return (true, Vec::new());
            }
            _ => return (false, Vec::new()),
        }
    }
    let effects = match member {
        "Activate" => controller::toggle_ascii_mode(ctrl),
        "SecondaryActivate" => controller::toggle_full_width(ctrl),
        "ContextMenu" | "Scroll" => Vec::new(),
        _ => return (false, Vec::new()),
    };
    let _ = dbus_msg::send_empty_reply(bus, msg);
    (true, apply_tray_effects(bus, st, effects))
}

unsafe fn handle_menu_call(
    api: &DBusApi,
    bus: &DBusBus,
    st: &mut TraySniState,
    ctrl: &mut DaemonController,
    msg: *mut DBusMessage,
    iface: &str,
    member: &str,
) -> (bool, Vec<ControllerEffect>) {
    if iface == "org.freedesktop.DBus.Properties" {
        if member == "Get" {
            let prop = dbus_msg::iter_init(api, msg)
                .and_then(|mut it| {
                    let _ = dbus_msg::iter_read_string(api, &mut it);
                    dbus_msg::iter_read_string(api, &mut it)
                })
                .unwrap_or_default();
            let rep = (api.message_new_method_return)(msg);
            if !rep.is_null() {
                let mut it = dbus_msg::new_iter();
                (api.message_iter_init_append)(rep, &mut it);
                let ok = match prop.as_str() {
                    "Version" => append_var_u32(api, &mut it, 3),
                    "Status" => append_var_str(api, &mut it, "normal"),
                    _ => false,
                };
                if ok {
                    let _ = dbus_msg::send_and_unref(bus, rep);
                    return (true, Vec::new());
                }
                (api.message_unref)(rep);
            }
        }
        return (false, Vec::new());
    }
    match member {
        "GetLayout" => {
            let rep = (api.message_new_method_return)(msg);
            if !rep.is_null() {
                let mut it = dbus_msg::new_iter();
                (api.message_iter_init_append)(rep, &mut it);
                let _ = append_dbusmenu_layout(api, &mut it, st);
                let _ = dbus_msg::send_and_unref(bus, rep);
            }
            (true, Vec::new())
        }
        "AboutToShow" => {
            let rep = (api.message_new_method_return)(msg);
            if !rep.is_null() {
                let mut it = dbus_msg::new_iter();
                (api.message_iter_init_append)(rep, &mut it);
                let _ = dbus_msg::append_bool(api, &mut it, false);
                let _ = dbus_msg::send_and_unref(bus, rep);
            }
            (true, Vec::new())
        }
        "Event" => {
            let mut effects = Vec::new();
            if let Some(mut it) = dbus_msg::iter_init(api, msg) {
                if let (Some(id), Some(ev_name)) = (
                    dbus_msg::iter_read_i32(api, &mut it),
                    dbus_msg::iter_read_string(api, &mut it),
                ) {
                    if ev_name == "clicked" {
                        effects = dispatch_menu_click(ctrl, id);
                    }
                }
            }
            let _ = dbus_msg::send_empty_reply(bus, msg);
            (true, apply_tray_effects(bus, st, effects))
        }
        _ => (false, Vec::new()),
    }
}

fn apply_tray_effects(
    bus: &DBusBus,
    st: &mut TraySniState,
    effects: Vec<ControllerEffect>,
) -> Vec<ControllerEffect> {
    let mut rem = Vec::new();
    for eff in effects {
        match eff {
            ControllerEffect::UpdateTray(snap) => update_tray(bus, st, snap),
            other => rem.push(other),
        }
    }
    rem
}
