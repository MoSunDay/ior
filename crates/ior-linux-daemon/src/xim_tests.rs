//! Unit tests and non-intrusive live XWayland ephemeral XIM server probe.

use ::voice::hotkey::{MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_SUPER};
use engine_core::config::EngineConfig;
use engine_core::dict::Dictionary;
use ior_engine::engine_state;

use crate::controller;
use crate::controller_types::{ControllerEffect, FrontendKind};
use crate::xim_ffi::{self, XcbKeyEvent, XCB_EVENT_KEY_PRESS};
use crate::xim_server::{self, XimEvent};

fn mock_key(detail: u8, state: u16) -> XcbKeyEvent {
    XcbKeyEvent {
        response_type: XCB_EVENT_KEY_PRESS,
        detail,
        sequence: 0,
        time: 100,
        root: 0,
        event: 0,
        child: 0,
        root_x: 0,
        root_y: 0,
        event_x: 0,
        event_y: 0,
        state,
        same_screen: 1,
        pad0: 0,
    }
}

#[test]
fn xim_modifier_mapping_and_headless_degradation() {
    assert_eq!(xim_server::x11_state_to_ior_mods(0), 0);
    assert_eq!(xim_server::x11_state_to_ior_mods(1), MOD_SHIFT);
    assert_eq!(xim_server::x11_state_to_ior_mods(1 << 2), MOD_CTRL);
    assert_eq!(xim_server::x11_state_to_ior_mods(1 << 3), MOD_ALT);
    assert_eq!(xim_server::x11_state_to_ior_mods(1 << 6), MOD_SUPER);
    // CapsLock (1<<1) and NumLock (1<<4) are ignored cleanly.
    assert_eq!(
        xim_server::x11_state_to_ior_mods((1 << 1) | (1 << 4) | (1 << 2)),
        MOD_CTRL
    );

    assert!(xim_server::init_xim_server(None, "ior").is_none());
    assert!(xim_server::init_xim_server(Some(""), "ior").is_none());

    // Coordinate translation falls back cleanly when unbound.
    assert_eq!(
        unsafe { xim_ffi::translate_to_root(std::ptr::null_mut(), 0, 0, 120, 240) },
        (120, 240)
    );
}

#[test]
fn xim_mock_routing_compose_spot_location_and_cleanup() {
    let dict = Dictionary::from_tsv("ni'hao\t你好\t1000\n").expect("dict");
    let engine = engine_state::new_engine_with(EngineConfig::default(), dict);
    let mut ctrl = controller::new_controller(engine);
    let mut srv = xim_server::new_mock_xim_server("ior");

    srv.events.push_back(XimEvent::CreateIc { ic_ptr: 42 });
    srv.events.push_back(XimEvent::FocusIn { ic_ptr: 42 });
    srv.events.push_back(XimEvent::SpotLocation {
        ic_ptr: 42,
        window: 0,
        x: 350,
        y: 280,
    });
    for (idx, sym) in (*b"nihao ").into_iter().enumerate() {
        srv.events.push_back(XimEvent::Key {
            ic_ptr: 42,
            event: mock_key(10 + idx as u8, 0),
            sym: u32::from(sym),
            is_release: false,
        });
    }
    let outs = xim_server::pump_xim_events(&mut srv, &mut ctrl);
    let ic = *srv.ic_by_ptr.get(&42).expect("ic registered");
    assert!(ctrl.ics[&ic].is_x11);
    assert_eq!(ctrl.ics[&ic].cursor.x, 350);
    assert_eq!(ctrl.ics[&ic].cursor.y, 280);
    assert!(outs.iter().any(|e| matches!(
        e,
        ControllerEffect::CommitText {
            frontend: FrontendKind::Xim,
            text,
            ..
        } if text == "你好"
    )));

    srv.events.push_back(XimEvent::DestroyIc { ic_ptr: 42 });
    let _ = xim_server::pump_xim_events(&mut srv, &mut ctrl);
    assert!(ctrl.ics.is_empty());
    assert!(srv.ic_by_ptr.is_empty());
}

#[test]
fn live_xim_compound_text_and_ephemeral_server_probe() {
    if let Some(ct) = xim_ffi::utf8_to_compound_text("你好") {
        assert!(!ct.is_empty(), "compound text for CJK must be non-empty");
    }
    let Ok(disp) = std::env::var("DISPLAY") else {
        return;
    };
    if disp.is_empty() || xim_ffi::xim_api().is_none() {
        return;
    }
    // Use unique ephemeral name so live host `@im=fcitx` is completely untouched!
    let unique_name = format!("ior_probe_{}", std::process::id());
    let Some(mut srv) = xim_server::init_xim_server(Some(&disp), &unique_name) else {
        panic!("expected libxcb-imdkit XIM server to open on {disp}");
    };
    assert!(xim_server::xim_fd(&srv).is_some());
    assert!(xim_server::dispatch_xim(&mut srv));
    eprintln!(
        "xim_server probe ok: display={disp} im_name=@im={unique_name} fd={:?}",
        xim_server::xim_fd(&srv)
    );
    xim_server::destroy_xim_server(&mut srv);
}
