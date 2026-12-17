//! Wayland logical screen geometry via `zxdg_output_manager_v1` (with `wl_output` fallback).

use std::ffi::{c_char, c_void};
use std::ptr;

use crate::input_parse::has_flag;
use crate::json::{json_obj, to_json, JsonVal};
use crate::wl_display::{connect_display, cstr_to_string};
use crate::wl_ffi::{
    self, WlDisplay, WlOutputListener, WlProxy, WlRegistryListener, ZxdgOutputListener,
    WL_OUTPUT_MODE_CURRENT, ZXDG_OUTPUT_MANAGER_V1_INTERFACE, ZXDG_OUTPUT_V1_INTERFACE,
};

#[derive(Debug, Clone, Default)]
pub struct OutputInfo {
    pub name: String,
    pub logical_x: i32,
    pub logical_y: i32,
    pub logical_w: i32,
    pub logical_h: i32,
    pub phys_w: i32,
    pub phys_h: i32,
    pub int_scale: i32,
}

#[derive(Debug, Clone, Default)]
pub struct DesktopScreen {
    pub min_x: i32,
    pub min_y: i32,
    pub width: i32,
    pub height: i32,
    pub outputs: Vec<OutputInfo>,
}

struct OutputNode {
    wl_output: *mut WlProxy,
    xdg_output: *mut WlProxy,
    info: OutputInfo,
    has_logical_size: bool,
}

struct ScreenProbe {
    display: *mut WlDisplay,
    registry: *mut WlProxy,
    xdg_mgr: *mut WlProxy,
    #[allow(clippy::vec_box)]
    // Wayland listeners hold raw pointers to each OutputNode across Vec::push.
    nodes: Vec<Box<OutputNode>>,
}

extern "C" fn on_wl_geom(
    _: *mut c_void,
    _: *mut WlProxy,
    _: i32,
    _: i32,
    _: i32,
    _: i32,
    _: i32,
    _: *const c_char,
    _: *const c_char,
    _: i32,
) {
}

extern "C" fn on_wl_mode(data: *mut c_void, _: *mut WlProxy, flags: u32, w: i32, h: i32, _: i32) {
    if !data.is_null() && (flags & WL_OUTPUT_MODE_CURRENT) != 0 {
        let n = unsafe { &mut *(data as *mut OutputNode) };
        n.info.phys_w = w;
        n.info.phys_h = h;
    }
}

extern "C" fn on_wl_done(_: *mut c_void, _: *mut WlProxy) {}

extern "C" fn on_wl_scale(data: *mut c_void, _: *mut WlProxy, factor: i32) {
    if !data.is_null() && factor > 0 {
        unsafe { (*(data as *mut OutputNode)).info.int_scale = factor };
    }
}

extern "C" fn on_wl_name(data: *mut c_void, _: *mut WlProxy, name: *const c_char) {
    if !data.is_null() {
        let n = unsafe { &mut *(data as *mut OutputNode) };
        if n.info.name.is_empty() {
            n.info.name = cstr_to_string(name);
        }
    }
}

extern "C" fn on_wl_desc(_: *mut c_void, _: *mut WlProxy, _: *const c_char) {}

static WL_OUT_LISTENER: WlOutputListener = WlOutputListener {
    geometry: on_wl_geom,
    mode: on_wl_mode,
    done: on_wl_done,
    scale: on_wl_scale,
    name: on_wl_name,
    description: on_wl_desc,
};

extern "C" fn on_xdg_pos(data: *mut c_void, _: *mut WlProxy, x: i32, y: i32) {
    if !data.is_null() {
        let n = unsafe { &mut *(data as *mut OutputNode) };
        n.info.logical_x = x;
        n.info.logical_y = y;
    }
}

extern "C" fn on_xdg_size(data: *mut c_void, _: *mut WlProxy, w: i32, h: i32) {
    if !data.is_null() {
        let n = unsafe { &mut *(data as *mut OutputNode) };
        n.info.logical_w = w;
        n.info.logical_h = h;
        n.has_logical_size = true;
    }
}

extern "C" fn on_xdg_name(data: *mut c_void, _: *mut WlProxy, name: *const c_char) {
    if !data.is_null() {
        let s = cstr_to_string(name);
        if !s.is_empty() {
            unsafe { (*(data as *mut OutputNode)).info.name = s };
        }
    }
}

static XDG_OUT_LISTENER: ZxdgOutputListener = ZxdgOutputListener {
    logical_position: on_xdg_pos,
    logical_size: on_xdg_size,
    done: on_wl_done,
    name: on_xdg_name,
    description: on_wl_desc,
};

extern "C" fn on_probe_global(
    data: *mut c_void,
    reg: *mut WlProxy,
    name: u32,
    iface: *const c_char,
    ver: u32,
) {
    if data.is_null() || iface.is_null() {
        return;
    }
    let s = unsafe { &mut *(data as *mut ScreenProbe) };
    let nm = cstr_to_string(iface);
    unsafe {
        if nm == "zxdg_output_manager_v1" && s.xdg_mgr.is_null() {
            s.xdg_mgr =
                wl_ffi::registry_bind(reg, name, &ZXDG_OUTPUT_MANAGER_V1_INTERFACE, ver.min(3));
        } else if nm == "wl_output" {
            let wl_out = wl_ffi::registry_bind(reg, name, &wl_ffi::wl_output_interface, ver.min(4));
            let mut node = Box::new(OutputNode {
                wl_output: wl_out,
                xdg_output: ptr::null_mut(),
                info: OutputInfo {
                    int_scale: 1,
                    ..Default::default()
                },
                has_logical_size: false,
            });
            let node_ptr: *mut OutputNode = &mut *node;
            wl_ffi::wl_proxy_add_listener(
                wl_out,
                (&WL_OUT_LISTENER as *const WlOutputListener).cast(),
                node_ptr.cast(),
            );
            s.nodes.push(node);
        }
    }
}

extern "C" fn on_probe_remove(_: *mut c_void, _: *mut WlProxy, _: u32) {}

static PROBE_LISTENER: WlRegistryListener = WlRegistryListener {
    global: on_probe_global,
    global_remove: on_probe_remove,
};

pub fn query_screen() -> Option<DesktopScreen> {
    let display = unsafe { connect_display() };
    if display.is_null() {
        return None;
    }
    let mut probe = Box::new(ScreenProbe {
        display,
        registry: ptr::null_mut(),
        xdg_mgr: ptr::null_mut(),
        nodes: Vec::new(),
    });
    let probe_ptr: *mut ScreenProbe = &mut *probe;
    unsafe {
        probe.registry = wl_ffi::display_get_registry(display);
        wl_ffi::wl_proxy_add_listener(
            probe.registry,
            (&PROBE_LISTENER as *const WlRegistryListener).cast(),
            probe_ptr.cast(),
        );
        wl_ffi::wl_display_roundtrip(display);
        if !probe.xdg_mgr.is_null() {
            let ver = wl_ffi::wl_proxy_get_version(probe.xdg_mgr);
            for node in &mut probe.nodes {
                let xdg = wl_ffi::wl_proxy_marshal_flags(
                    probe.xdg_mgr,
                    1, // get_xdg_output
                    &ZXDG_OUTPUT_V1_INTERFACE,
                    ver,
                    0,
                    ptr::null::<c_void>(),
                    node.wl_output,
                );
                node.xdg_output = xdg;
                let nptr: *mut OutputNode = &mut **node;
                wl_ffi::wl_proxy_add_listener(
                    xdg,
                    (&XDG_OUT_LISTENER as *const ZxdgOutputListener).cast(),
                    nptr.cast(),
                );
            }
            wl_ffi::wl_display_roundtrip(display);
        } else if !probe.nodes.is_empty() {
            wl_ffi::wl_display_roundtrip(display);
        }
    }

    let mut scr = DesktopScreen::default();
    let mut first = true;
    let mut max_x = 0;
    let mut max_y = 0;
    for node in &probe.nodes {
        let mut info = node.info.clone();
        if !node.has_logical_size && info.phys_w > 0 && info.phys_h > 0 {
            let sc = info.int_scale.max(1);
            info.logical_w = info.phys_w / sc;
            info.logical_h = info.phys_h / sc;
        }
        if info.logical_w <= 0 || info.logical_h <= 0 {
            continue;
        }
        if info.name.is_empty() {
            info.name = format!("output-{}", scr.outputs.len());
        }
        if first {
            scr.min_x = info.logical_x;
            scr.min_y = info.logical_y;
            max_x = info.logical_x + info.logical_w;
            max_y = info.logical_y + info.logical_h;
            first = false;
        } else {
            scr.min_x = scr.min_x.min(info.logical_x);
            scr.min_y = scr.min_y.min(info.logical_y);
            max_x = max_x.max(info.logical_x + info.logical_w);
            max_y = max_y.max(info.logical_y + info.logical_h);
        }
        scr.outputs.push(info);
    }
    if !first {
        scr.width = max_x - scr.min_x;
        scr.height = max_y - scr.min_y;
    }

    unsafe {
        for node in probe.nodes.drain(..) {
            if !node.xdg_output.is_null() {
                wl_ffi::wl_proxy_marshal_flags(
                    node.xdg_output,
                    0,
                    ptr::null(),
                    wl_ffi::wl_proxy_get_version(node.xdg_output),
                    wl_ffi::WL_MARSHAL_FLAG_DESTROY,
                );
            }
            if !node.wl_output.is_null() {
                wl_ffi::wl_proxy_destroy(node.wl_output);
            }
        }
        if !probe.xdg_mgr.is_null() {
            wl_ffi::wl_proxy_marshal_flags(
                probe.xdg_mgr,
                0,
                ptr::null(),
                wl_ffi::wl_proxy_get_version(probe.xdg_mgr),
                wl_ffi::WL_MARSHAL_FLAG_DESTROY,
            );
        }
        if !probe.registry.is_null() {
            wl_ffi::wl_proxy_destroy(probe.registry);
        }
        wl_ffi::wl_display_disconnect(probe.display);
    }
    (scr.width > 0 && scr.height > 0).then_some(scr)
}

pub fn cmd_screen(args: &[String]) -> i32 {
    let json_out = has_flag(args, "--json");
    let Some(scr) = query_screen() else {
        eprintln!("ior-desktop: failed to query Wayland outputs");
        return 1;
    };
    if json_out {
        let outputs: Vec<JsonVal> = scr
            .outputs
            .iter()
            .map(|o| {
                let scale_pct = if o.logical_w > 0 && o.phys_w > 0 {
                    format!("{:.2}", f64::from(o.phys_w) / f64::from(o.logical_w))
                } else {
                    format!("{:.2}", f64::from(o.int_scale.max(1)))
                };
                json_obj(vec![
                    ("name", JsonVal::Str(o.name.clone())),
                    ("x", JsonVal::Int(i64::from(o.logical_x))),
                    ("y", JsonVal::Int(i64::from(o.logical_y))),
                    ("width", JsonVal::Int(i64::from(o.logical_w))),
                    ("height", JsonVal::Int(i64::from(o.logical_h))),
                    ("phys_width", JsonVal::Int(i64::from(o.phys_w))),
                    ("phys_height", JsonVal::Int(i64::from(o.phys_h))),
                    ("scale", JsonVal::Str(scale_pct)),
                ])
            })
            .collect();
        let val = json_obj(vec![
            ("width", JsonVal::Int(i64::from(scr.width))),
            ("height", JsonVal::Int(i64::from(scr.height))),
            ("origin_x", JsonVal::Int(i64::from(scr.min_x))),
            ("origin_y", JsonVal::Int(i64::from(scr.min_y))),
            ("outputs", JsonVal::Arr(outputs)),
        ]);
        println!("{}", to_json(&val));
        return 0;
    }
    println!(
        "desktop\t{}x{}\torigin={},{}",
        scr.width, scr.height, scr.min_x, scr.min_y
    );
    for o in &scr.outputs {
        let sc = if o.logical_w > 0 && o.phys_w > 0 {
            f64::from(o.phys_w) / f64::from(o.logical_w)
        } else {
            f64::from(o.int_scale.max(1))
        };
        println!(
            "output\t{}\t{}x{}+{}+{}\tphys={}x{}\tscale={sc:.2}",
            o.name, o.logical_w, o.logical_h, o.logical_x, o.logical_y, o.phys_w, o.phys_h
        );
    }
    0
}
