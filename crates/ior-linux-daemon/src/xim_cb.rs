//! C callback & effect/modifier helpers for `xim_server`.

use std::ffi::c_void;

use ::voice::hotkey::{MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_SUPER};

use crate::controller;
use crate::controller_types::{ControllerEffect, DaemonController, FrontendKind, IcId};
use crate::xim_ffi::{
    self, XcbImPacketHeader, XcbKeyEvent, XCB_EVENT_KEY_PRESS, XCB_EVENT_KEY_RELEASE,
    XCB_XIM_CREATE_IC, XCB_XIM_DESTROY_IC, XCB_XIM_FORWARD_EVENT, XCB_XIM_LOOKUP_CHARS,
    XCB_XIM_RESET_IC, XCB_XIM_SET_IC_FOCUS, XCB_XIM_SET_IC_VALUES, XCB_XIM_SPOT_LOCATION_MASK,
    XCB_XIM_UNSET_IC_FOCUS,
};
use crate::xim_server::{XimEvent, XimServer};

const X11_MOD_SHIFT: u16 = 1 << 0;
const X11_MOD_CONTROL: u16 = 1 << 2;
const X11_MOD_MOD1: u16 = 1 << 3;
const X11_MOD_MOD4: u16 = 1 << 6;

/// Maps X11 `key_event.state` bitmask to canonical `voice::hotkey::MOD_*` bits.
pub fn x11_state_to_ior_mods(state: u16) -> u32 {
    let mut mods = 0u32;
    if (state & X11_MOD_SHIFT) != 0 {
        mods |= MOD_SHIFT;
    }
    if (state & X11_MOD_CONTROL) != 0 {
        mods |= MOD_CTRL;
    }
    if (state & X11_MOD_MOD1) != 0 {
        mods |= MOD_ALT;
    }
    if (state & X11_MOD_MOD4) != 0 {
        mods |= MOD_SUPER;
    }
    mods
}

/// Executes XIM `CommitText` effects via `xcb_utf8_to_compound_text` +
/// `xcb_im_commit_string` and returns remaining outer effects.
pub fn apply_xim_effects(st: &XimServer, effects: Vec<ControllerEffect>) -> Vec<ControllerEffect> {
    let mut rem = Vec::new();
    for eff in effects {
        match eff {
            ControllerEffect::CommitText {
                ic,
                frontend: FrontendKind::Xim,
                text,
            } => {
                if !st.im.is_null() {
                    if let (Some(&ic_ptr), Some(xim)) = (st.ptr_by_ic.get(&ic), xim_ffi::xim_api())
                    {
                        let bytes = xim_ffi::utf8_to_compound_text(&text)
                            .unwrap_or_else(|| text.as_bytes().to_vec());
                        if !bytes.is_empty() {
                            unsafe {
                                (xim.im_commit_string)(
                                    st.im,
                                    ic_ptr as *mut c_void,
                                    XCB_XIM_LOOKUP_CHARS,
                                    bytes.as_ptr().cast(),
                                    bytes.len() as u32,
                                    0,
                                );
                            }
                        }
                    }
                } else {
                    rem.push(ControllerEffect::CommitText {
                        ic,
                        frontend: FrontendKind::Xim,
                        text,
                    });
                }
            }
            ControllerEffect::ClearInlinePreedit {
                frontend: FrontendKind::Xim,
                ..
            } => {}
            other => rem.push(other),
        }
    }
    rem
}

pub(crate) fn ensure_xim_ic(
    st: &mut XimServer,
    ctrl: &mut DaemonController,
    ic_ptr: usize,
) -> IcId {
    if let Some(&ic) = st.ic_by_ptr.get(&ic_ptr) {
        if ctrl.ics.contains_key(&ic) {
            return ic;
        }
    }
    let ic = controller::register_ic(ctrl, FrontendKind::Xim, true, "xim");
    st.ic_by_ptr.insert(ic_ptr, ic);
    st.ptr_by_ic.insert(ic, ic_ptr);
    ic
}

pub(crate) extern "C" fn on_xim_callback(
    _: *mut c_void,
    _: *mut c_void,
    ic: *mut c_void,
    hdr: *const XcbImPacketHeader,
    _: *mut c_void,
    arg: *mut c_void,
    user_data: *mut c_void,
) {
    if user_data.is_null() || hdr.is_null() {
        return;
    }
    let st = unsafe { &mut *user_data.cast::<XimServer>() };
    let ic_ptr = ic as usize;
    match unsafe { (*hdr).major_opcode } {
        XCB_XIM_CREATE_IC => st.events.push_back(XimEvent::CreateIc { ic_ptr }),
        XCB_XIM_DESTROY_IC => st.events.push_back(XimEvent::DestroyIc { ic_ptr }),
        XCB_XIM_SET_IC_FOCUS => st.events.push_back(XimEvent::FocusIn { ic_ptr }),
        XCB_XIM_UNSET_IC_FOCUS => st.events.push_back(XimEvent::FocusOut { ic_ptr }),
        XCB_XIM_RESET_IC => st.events.push_back(XimEvent::ResetIc { ic_ptr }),
        XCB_XIM_SET_IC_VALUES => record_spot_location(st, ic, ic_ptr),
        XCB_XIM_FORWARD_EVENT => record_forward_key(st, ic_ptr, arg),
        _ => {}
    }
}

fn record_spot_location(st: &mut XimServer, ic: *mut c_void, ic_ptr: usize) {
    if ic.is_null() {
        return;
    }
    let Some(xim) = xim_ffi::xim_api() else {
        return;
    };
    let mask = unsafe { (xim.im_ic_get_preedit_attr_mask)(ic) };
    if (mask & XCB_XIM_SPOT_LOCATION_MASK) == 0 {
        return;
    }
    let attr = unsafe { (xim.im_ic_get_preedit_attr)(ic) };
    if attr.is_null() {
        return;
    }
    let spot = unsafe { (*attr).spot_location };
    let fwin = unsafe { (xim.im_ic_get_focus_window)(ic) };
    let window = if fwin != 0 {
        fwin
    } else {
        unsafe { (xim.im_ic_get_client_window)(ic) }
    };
    st.events.push_back(XimEvent::SpotLocation {
        ic_ptr,
        window,
        x: spot.x,
        y: spot.y,
    });
}

fn record_forward_key(st: &mut XimServer, ic_ptr: usize, arg: *mut c_void) {
    if arg.is_null() {
        return;
    }
    let ev = unsafe { *arg.cast::<XcbKeyEvent>() };
    let kind = ev.response_type & 0x7F;
    if kind != XCB_EVENT_KEY_PRESS && kind != XCB_EVENT_KEY_RELEASE {
        return;
    }
    let is_release = kind == XCB_EVENT_KEY_RELEASE;
    let col = if (ev.state & X11_MOD_SHIFT) != 0 {
        1
    } else {
        0
    };
    let sym = xim_ffi::xim_api()
        .and_then(|xim| {
            if st.key_syms.is_null() {
                return None;
            }
            let f = if is_release {
                xim.key_release_lookup_keysym
            } else {
                xim.key_press_lookup_keysym
            }?;
            Some(unsafe { f(st.key_syms, &ev, col) })
        })
        .unwrap_or(0);
    st.events.push_back(XimEvent::Key {
        ic_ptr,
        event: ev,
        sym,
        is_release,
    });
}
