//! Introspection XML, `IBusText` signal emitters, and pure helpers for `dbus_ibus`.

use ::voice::hotkey::{MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_SUPER};

use crate::controller_types::{ControllerEffect, FrontendKind, IcId, InputPurpose};
use crate::dbus_ffi::{dbus_api, DBusBus};
use crate::dbus_ibus::{IbusIcEntry, IbusPortalState, IBUS_IC_IFACE};
use crate::dbus_msg;

pub const IBUS_SHIFT_MASK: u32 = 1 << 0;
pub const IBUS_CONTROL_MASK: u32 = 1 << 2;
pub const IBUS_MOD1_MASK: u32 = 1 << 3;
pub const IBUS_MOD4_MASK: u32 = 1 << 6;
pub const IBUS_SUPER_MASK: u32 = 1 << 26;
pub const IBUS_RELEASE_MASK: u32 = 1 << 30;

pub const IBUS_PURPOSE_PASSWORD: u32 = 8;
pub const IBUS_PURPOSE_PIN: u32 = 9;

pub(crate) const IBUS_PORTAL_INTROSPECT_XML: &str = r#"<!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN"
"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
<node>
  <interface name="org.freedesktop.IBus.Portal">
    <method name="CreateInputContext">
      <arg name="client_name" type="s" direction="in"/>
      <arg name="object_path" type="o" direction="out"/>
    </method>
  </interface>
  <interface name="org.freedesktop.DBus.Introspectable">
    <method name="Introspect"><arg name="xml" type="s" direction="out"/></method>
  </interface>
  <interface name="org.freedesktop.DBus.Peer">
    <method name="Ping"/>
  </interface>
</node>"#;

pub(crate) const IBUS_IC_INTROSPECT_XML: &str = r#"<!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN"
"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
<node>
  <interface name="org.freedesktop.IBus.InputContext">
    <method name="ProcessKeyEvent">
      <arg name="keyval" type="u" direction="in"/>
      <arg name="keycode" type="u" direction="in"/>
      <arg name="state" type="u" direction="in"/>
      <arg name="handled" type="b" direction="out"/>
    </method>
    <method name="SetCursorLocation">
      <arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/>
      <arg name="w" type="i" direction="in"/><arg name="h" type="i" direction="in"/>
    </method>
    <method name="SetCursorLocationRelative">
      <arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/>
      <arg name="w" type="i" direction="in"/><arg name="h" type="i" direction="in"/>
    </method>
    <method name="FocusIn"/>
    <method name="FocusOut"/>
    <method name="Reset"/>
    <method name="Enable"/>
    <method name="Disable"/>
    <method name="IsEnabled"><arg name="enabled" type="b" direction="out"/></method>
    <method name="SetCapabilities"><arg name="caps" type="u" direction="in"/></method>
    <method name="SetContentType">
      <arg name="purpose" type="u" direction="in"/><arg name="hints" type="u" direction="in"/>
    </method>
    <method name="Destroy"/>
    <signal name="CommitText"><arg name="text" type="v"/></signal>
    <signal name="ForwardKeyEvent">
      <arg name="keyval" type="u"/><arg name="keycode" type="u"/><arg name="state" type="u"/>
    </signal>
    <signal name="HidePreeditText"/>
  </interface>
  <interface name="org.freedesktop.IBus.Service">
    <method name="Destroy"/>
  </interface>
  <interface name="org.freedesktop.DBus.Introspectable">
    <method name="Introspect"><arg name="xml" type="s" direction="out"/></method>
  </interface>
</node>"#;

/// Maps IBus/GTK `ContentType(purpose, hints)` to canonical [`InputPurpose`].
pub fn ibus_content_type_to_purpose(purpose: u32, _hints: u32) -> InputPurpose {
    match purpose {
        IBUS_PURPOSE_PASSWORD => InputPurpose::Password,
        IBUS_PURPOSE_PIN => InputPurpose::Pin,
        _ => InputPurpose::Normal,
    }
}

/// Decodes IBus `state` bitmask into `(ior_mods, is_release)`.
pub fn ibus_state_to_mods_and_release(state: u32) -> (u32, bool) {
    let mut mods = 0u32;
    if (state & IBUS_SHIFT_MASK) != 0 {
        mods |= MOD_SHIFT;
    }
    if (state & IBUS_CONTROL_MASK) != 0 {
        mods |= MOD_CTRL;
    }
    if (state & IBUS_MOD1_MASK) != 0 {
        mods |= MOD_ALT;
    }
    if (state & (IBUS_MOD4_MASK | IBUS_SUPER_MASK)) != 0 {
        mods |= MOD_SUPER;
    }
    (mods, (state & IBUS_RELEASE_MASK) != 0)
}

/// Executes IBus D-Bus side-effects (`CommitText` / `HidePreeditText`) and
/// returns remaining outer effects.
pub fn apply_ibus_effects(
    bus: &DBusBus,
    st: &IbusPortalState,
    effects: Vec<ControllerEffect>,
) -> Vec<ControllerEffect> {
    let mut rem = Vec::new();
    for eff in effects {
        match eff {
            ControllerEffect::CommitText {
                ic,
                frontend: FrontendKind::DbusIbus,
                text,
            } => {
                if let Some(entry) = entry_for_ic(st, ic) {
                    emit_commit_text(bus, entry, &text);
                }
            }
            ControllerEffect::ClearInlinePreedit {
                ic,
                frontend: FrontendKind::DbusIbus,
            } => {
                if let Some(entry) = entry_for_ic(st, ic) {
                    emit_hide_preedit(bus, entry);
                }
            }
            other => rem.push(other),
        }
    }
    rem
}

/// Emits `org.freedesktop.IBus.InputContext::CommitText(v)` carrying an `IBusText`
/// variant `(sa{sv}sv)` targeted to `entry.owner`.
pub fn emit_commit_text(bus: &DBusBus, entry: &IbusIcEntry, text: &str) {
    let Some(api) = dbus_api() else {
        return;
    };
    unsafe {
        let sig = dbus_msg::new_targeted_signal(
            api,
            &entry.path,
            IBUS_IC_IFACE,
            "CommitText",
            Some(&entry.owner),
        );
        if !sig.is_null() {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(sig, &mut it);
            let _ = dbus_msg::append_ibus_text_variant(api, &mut it, text);
            let _ = dbus_msg::send_and_unref(bus, sig);
        }
    }
}

/// Emits `HidePreeditText()` targeted to `entry.owner`.
pub fn emit_hide_preedit(bus: &DBusBus, entry: &IbusIcEntry) {
    let Some(api) = dbus_api() else {
        return;
    };
    unsafe {
        let sig = dbus_msg::new_targeted_signal(
            api,
            &entry.path,
            IBUS_IC_IFACE,
            "HidePreeditText",
            Some(&entry.owner),
        );
        let _ = dbus_msg::send_and_unref(bus, sig);
    }
}

/// Emits `ForwardKeyEvent(uuu)` targeted to `entry.owner`.
pub fn emit_forward_key_event(
    bus: &DBusBus,
    entry: &IbusIcEntry,
    keyval: u32,
    keycode: u32,
    state: u32,
) {
    let Some(api) = dbus_api() else {
        return;
    };
    unsafe {
        let sig = dbus_msg::new_targeted_signal(
            api,
            &entry.path,
            IBUS_IC_IFACE,
            "ForwardKeyEvent",
            Some(&entry.owner),
        );
        if !sig.is_null() {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(sig, &mut it);
            let _ = dbus_msg::append_u32(api, &mut it, keyval);
            let _ = dbus_msg::append_u32(api, &mut it, keycode);
            let _ = dbus_msg::append_u32(api, &mut it, state);
            let _ = dbus_msg::send_and_unref(bus, sig);
        }
    }
}

fn entry_for_ic(st: &IbusPortalState, ic: IcId) -> Option<&IbusIcEntry> {
    let path = st.path_by_ic.get(&ic)?;
    st.by_path.get(path)
}
