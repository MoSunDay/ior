//! Introspection XML, signal emitters, and pure helpers for `dbus_fcitx`.

use std::process;

use crate::controller_types::{ControllerEffect, FrontendKind, IcId, InputPurpose};
use crate::dbus_fcitx::{FcitxIcEntry, FcitxPortalState, FCITX_IC1_IFACE};
use crate::dbus_ffi::{dbus_api, DBusBus};
use crate::dbus_msg;

const CAP_PASSWORD: u64 = 1 << 3;
const CAP_SENSITIVE: u64 = 1 << 29;
const CAP_DISABLE: u64 = 1 << 33;

pub(crate) const IM1_INTROSPECT_XML: &str = r#"<!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN"
"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
<node>
  <interface name="org.fcitx.Fcitx.InputMethod1">
    <method name="CreateInputContext">
      <arg name="args" type="a(ss)" direction="in"/>
      <arg name="ic" type="o" direction="out"/>
      <arg name="uuid" type="ay" direction="out"/>
    </method>
    <method name="Version">
      <arg name="version" type="u" direction="out"/>
    </method>
  </interface>
  <interface name="org.freedesktop.DBus.Introspectable">
    <method name="Introspect"><arg name="xml" type="s" direction="out"/></method>
  </interface>
  <interface name="org.freedesktop.DBus.Peer">
    <method name="Ping"/>
  </interface>
</node>"#;

pub(crate) const IC1_INTROSPECT_XML: &str = r#"<!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN"
"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
<node>
  <interface name="org.fcitx.Fcitx.InputContext1">
    <method name="FocusIn"/>
    <method name="FocusOut"/>
    <method name="Reset"/>
    <method name="DestroyIC"/>
    <method name="SetCapability"><arg name="cap" type="t" direction="in"/></method>
    <method name="SetCursorRect">
      <arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/>
      <arg name="w" type="i" direction="in"/><arg name="h" type="i" direction="in"/>
    </method>
    <method name="SetCursorRectV2">
      <arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/>
      <arg name="w" type="i" direction="in"/><arg name="h" type="i" direction="in"/>
      <arg name="scale" type="d" direction="in"/>
    </method>
    <method name="SetSurroundingText">
      <arg name="text" type="s" direction="in"/><arg name="cursor" type="u" direction="in"/>
      <arg name="anchor" type="u" direction="in"/>
    </method>
    <method name="SetSurroundingTextPosition">
      <arg name="cursor" type="u" direction="in"/><arg name="anchor" type="u" direction="in"/>
    </method>
    <method name="ProcessKeyEvent">
      <arg name="keyval" type="u" direction="in"/><arg name="keycode" type="u" direction="in"/>
      <arg name="state" type="u" direction="in"/><arg name="isRelease" type="b" direction="in"/>
      <arg name="time" type="u" direction="in"/><arg name="ret" type="b" direction="out"/>
    </method>
    <method name="ProcessKeyEventBatch">
      <arg name="keyval" type="u" direction="in"/><arg name="keycode" type="u" direction="in"/>
      <arg name="state" type="u" direction="in"/><arg name="isRelease" type="b" direction="in"/>
      <arg name="time" type="u" direction="in"/>
      <arg name="events" type="a(uv)" direction="out"/><arg name="ret" type="b" direction="out"/>
    </method>
    <signal name="CommitString"><arg name="str" type="s"/></signal>
    <signal name="CurrentIM"><arg name="name" type="s"/><arg name="unique" type="s"/><arg name="lang" type="s"/></signal>
    <signal name="UpdateFormattedPreedit"><arg name="str" type="a(si)"/><arg name="cursorpos" type="i"/></signal>
    <signal name="DeleteSurroundingText"><arg name="offset" type="i"/><arg name="nchar" type="u"/></signal>
    <signal name="ForwardKey"><arg name="keyval" type="u"/><arg name="state" type="u"/><arg name="type" type="b"/></signal>
  </interface>
  <interface name="org.freedesktop.DBus.Introspectable">
    <method name="Introspect"><arg name="xml" type="s" direction="out"/></method>
  </interface>
</node>"#;

/// Maps Fcitx5 `CapabilityFlags` bitmask to canonical [`InputPurpose`].
pub fn capability_to_purpose(cap: u64) -> InputPurpose {
    if (cap & (CAP_PASSWORD | CAP_SENSITIVE | CAP_DISABLE)) != 0 {
        InputPurpose::Password
    } else {
        InputPurpose::Normal
    }
}

/// Extracts `(is_x11, app_name)` from `CreateInputContext(a(ss))` properties.
pub fn parse_create_ic_props(pairs: &[(String, String)]) -> (bool, String) {
    let mut is_x11 = false;
    let mut app = String::new();
    for (k, v) in pairs {
        if k == "program" && !v.is_empty() {
            app = v.clone();
        } else if k == "display" {
            let low = v.to_ascii_lowercase();
            if low.starts_with("x11:") || low.starts_with(':') {
                is_x11 = true;
            }
        }
    }
    (is_x11, app)
}

/// Generates a 16-byte RFC 4122 v4-formatted UUID for a newly created IC.
pub fn make_ic_uuid(seq: u64) -> [u8; 16] {
    let pid = u64::from(process::id());
    let mut out = [0u8; 16];
    out[..8].copy_from_slice(&(seq.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ pid).to_le_bytes());
    out[8..16].copy_from_slice(&(seq ^ (pid << 17) ^ 0xA5A5_5A5A_1234_5678).to_le_bytes());
    out[6] = (out[6] & 0x0F) | 0x40;
    out[8] = (out[8] & 0x3F) | 0x80;
    out
}

/// Executes Fcitx D-Bus side-effects (`CommitString` / `UpdateFormattedPreedit`)
/// and returns remaining outer effects (CUI, timers, tray, settings).
pub fn apply_fcitx_effects(
    bus: &DBusBus,
    st: &FcitxPortalState,
    effects: Vec<ControllerEffect>,
) -> Vec<ControllerEffect> {
    let mut rem = Vec::new();
    for eff in effects {
        match eff {
            ControllerEffect::CommitText {
                ic,
                frontend: FrontendKind::DbusFcitx,
                text,
            } => {
                if let Some(entry) = entry_for_ic(st, ic) {
                    emit_commit_string(bus, entry, &text);
                }
            }
            ControllerEffect::ClearInlinePreedit {
                ic,
                frontend: FrontendKind::DbusFcitx,
            } => {
                if let Some(entry) = entry_for_ic(st, ic) {
                    emit_clear_preedit(bus, entry);
                }
            }
            other => rem.push(other),
        }
    }
    rem
}

/// Emits `org.fcitx.Fcitx.InputContext1::CommitString(s)` targeted to `entry.owner`.
pub fn emit_commit_string(bus: &DBusBus, entry: &FcitxIcEntry, text: &str) {
    let Some(api) = dbus_api() else {
        return;
    };
    unsafe {
        let sig = dbus_msg::new_targeted_signal(
            api,
            &entry.path,
            FCITX_IC1_IFACE,
            "CommitString",
            Some(&entry.owner),
        );
        if !sig.is_null() {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(sig, &mut it);
            let _ = dbus_msg::append_string(api, &mut it, text);
            let _ = dbus_msg::send_and_unref(bus, sig);
        }
    }
}

/// Emits `UpdateFormattedPreedit([], 0)` clearing any client inline preedit.
pub fn emit_clear_preedit(bus: &DBusBus, entry: &FcitxIcEntry) {
    let Some(api) = dbus_api() else {
        return;
    };
    unsafe {
        let sig = dbus_msg::new_targeted_signal(
            api,
            &entry.path,
            FCITX_IC1_IFACE,
            "UpdateFormattedPreedit",
            Some(&entry.owner),
        );
        if !sig.is_null() {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(sig, &mut it);
            let _ = dbus_msg::append_empty_preedit(api, &mut it);
            let _ = dbus_msg::send_and_unref(bus, sig);
        }
    }
}

/// Emits `ForwardKey(uub)` targeted to `entry.owner`.
pub fn emit_forward_key(
    bus: &DBusBus,
    entry: &FcitxIcEntry,
    keyval: u32,
    state: u32,
    is_release: bool,
) {
    let Some(api) = dbus_api() else {
        return;
    };
    unsafe {
        let sig = dbus_msg::new_targeted_signal(
            api,
            &entry.path,
            FCITX_IC1_IFACE,
            "ForwardKey",
            Some(&entry.owner),
        );
        if !sig.is_null() {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(sig, &mut it);
            let _ = dbus_msg::append_u32(api, &mut it, keyval);
            let _ = dbus_msg::append_u32(api, &mut it, state);
            let _ = dbus_msg::append_bool(api, &mut it, is_release);
            let _ = dbus_msg::send_and_unref(bus, sig);
        }
    }
}

fn entry_for_ic(st: &FcitxPortalState, ic: IcId) -> Option<&FcitxIcEntry> {
    let path = st.path_by_ic.get(&ic)?;
    st.by_path.get(path)
}
