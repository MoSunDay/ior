//! Tray ARGB32 icon renderer and D-Bus property / `com.canonical.dbusmenu`
//! encoders for `tray_sni`.

use std::ffi::CStr;
use std::ptr;

use ior_cui::canvas::{new_canvas, rect};
use ior_cui::color::{premul_to_straight_rgba8, rgb8, rgba8};
use ior_cui::sdf::{fill_rounded_rect, stroke_rounded_rect_vgrad};

use crate::dbus_ffi::{
    DBusApi, DBusMessageIter, DBUS_TYPE_ARRAY, DBUS_TYPE_DICT_ENTRY, DBUS_TYPE_STRUCT,
    DBUS_TYPE_VARIANT,
};
use crate::dbus_msg;
use crate::tray_sni::{
    TraySniState, MENU_DELETE_MODE, MENU_FULL_WIDTH, MENU_PATH, MENU_PIN_MODE, MENU_QUICK_ADD,
    MENU_RELOAD, MENU_SEP, MENU_SETTINGS, MENU_TOGGLE_ASCII,
};

pub const TRAY_ICON_SIZE: i32 = 24;

pub(crate) const SNI_INTROSPECT_XML: &str = concat!(
    "<!DOCTYPE node PUBLIC \"-//freedesktop//DTD D-BUS Object Introspection 1.0//EN\" ",
    "\"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd\"><node>",
    "<interface name=\"org.kde.StatusNotifierItem\">",
    "<property name=\"Category\" type=\"s\" access=\"read\"/>",
    "<property name=\"Id\" type=\"s\" access=\"read\"/>",
    "<property name=\"Title\" type=\"s\" access=\"read\"/>",
    "<property name=\"Status\" type=\"s\" access=\"read\"/>",
    "<property name=\"IconName\" type=\"s\" access=\"read\"/>",
    "<property name=\"IconPixmap\" type=\"a(iiay)\" access=\"read\"/>",
    "<property name=\"IconThemePath\" type=\"s\" access=\"read\"/>",
    "<property name=\"ItemIsMenu\" type=\"b\" access=\"read\"/>",
    "<property name=\"Menu\" type=\"o\" access=\"read\"/>",
    "<property name=\"ToolTip\" type=\"(sa(iiay)ss)\" access=\"read\"/>",
    "<property name=\"XAyatanaLabel\" type=\"s\" access=\"read\"/>",
    "<method name=\"Activate\"><arg name=\"x\" type=\"i\" direction=\"in\"/><arg name=\"y\" type=\"i\" direction=\"in\"/></method>",
    "<method name=\"SecondaryActivate\"><arg name=\"x\" type=\"i\" direction=\"in\"/><arg name=\"y\" type=\"i\" direction=\"in\"/></method>",
    "<method name=\"ContextMenu\"><arg name=\"x\" type=\"i\" direction=\"in\"/><arg name=\"y\" type=\"i\" direction=\"in\"/></method>",
    "<method name=\"Scroll\"><arg name=\"delta\" type=\"i\" direction=\"in\"/><arg name=\"orientation\" type=\"s\" direction=\"in\"/></method>",
    "<signal name=\"NewIcon\"/><signal name=\"NewToolTip\"/><signal name=\"NewStatus\"><arg name=\"status\" type=\"s\"/></signal>",
    "</interface>",
    "<interface name=\"org.freedesktop.DBus.Properties\">",
    "<method name=\"Get\"><arg name=\"iface\" type=\"s\" direction=\"in\"/><arg name=\"prop\" type=\"s\" direction=\"in\"/><arg name=\"val\" type=\"v\" direction=\"out\"/></method>",
    "<method name=\"GetAll\"><arg name=\"iface\" type=\"s\" direction=\"in\"/><arg name=\"props\" type=\"a{sv}\" direction=\"out\"/></method>",
    "</interface><interface name=\"org.freedesktop.DBus.Introspectable\">",
    "<method name=\"Introspect\"><arg name=\"xml\" type=\"s\" direction=\"out\"/></method></interface></node>"
);

pub(crate) const MENU_INTROSPECT_XML: &str = concat!(
    "<!DOCTYPE node PUBLIC \"-//freedesktop//DTD D-BUS Object Introspection 1.0//EN\" ",
    "\"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd\"><node>",
    "<interface name=\"com.canonical.dbusmenu\">",
    "<property name=\"Version\" type=\"u\" access=\"read\"/><property name=\"Status\" type=\"s\" access=\"read\"/>",
    "<method name=\"GetLayout\"><arg name=\"parentId\" type=\"i\" direction=\"in\"/><arg name=\"recursionDepth\" type=\"i\" direction=\"in\"/><arg name=\"propertyNames\" type=\"as\" direction=\"in\"/><arg name=\"revision\" type=\"u\" direction=\"out\"/><arg name=\"layout\" type=\"(ia{sv}av)\" direction=\"out\"/></method>",
    "<method name=\"AboutToShow\"><arg name=\"id\" type=\"i\" direction=\"in\"/><arg name=\"needUpdate\" type=\"b\" direction=\"out\"/></method>",
    "<method name=\"Event\"><arg name=\"id\" type=\"i\" direction=\"in\"/><arg name=\"eventId\" type=\"s\" direction=\"in\"/><arg name=\"data\" type=\"v\" direction=\"in\"/><arg name=\"timestamp\" type=\"u\" direction=\"in\"/></method>",
    "<signal name=\"LayoutUpdated\"><arg name=\"revision\" type=\"u\"/><arg name=\"parent\" type=\"i\"/></signal>",
    "</interface><interface name=\"org.freedesktop.DBus.Properties\">",
    "<method name=\"Get\"><arg name=\"iface\" type=\"s\" direction=\"in\"/><arg name=\"prop\" type=\"s\" direction=\"in\"/><arg name=\"val\" type=\"v\" direction=\"out\"/></method>",
    "</interface><interface name=\"org.freedesktop.DBus.Introspectable\">",
    "<method name=\"Introspect\"><arg name=\"xml\" type=\"s\" direction=\"out\"/></method></interface></node>"
);

/// Renders a crisp 24x24 big-endian ARGB32 tray badge (`中` or `En`) using
/// built-in SDF vector strokes (avoids `dlopen`ing Pango/Cairo/NotoSansCJK at
/// idle daemon startup, saving ~26 MiB file-backed RSS until first popup).
pub fn render_tray_badge_argb(ascii_mode: bool) -> Vec<u8> {
    let sz = TRAY_ICON_SIZE as u32;
    let mut canvas = new_canvas(sz, sz, 1.0);
    let bg = if ascii_mode {
        rgba8(74, 85, 108, 240)
    } else {
        rgba8(96, 118, 246, 250)
    };
    let white = rgb8(255, 255, 255);
    fill_rounded_rect(&mut canvas, rect(1.0, 1.0, 22.0, 22.0), 5.5, bg);
    if ascii_mode {
        // Crisp geometric "En" glyph.
        fill_rounded_rect(&mut canvas, rect(4.8, 6.5, 1.9, 11.0), 0.6, white);
        fill_rounded_rect(&mut canvas, rect(5.2, 6.5, 6.0, 1.8), 0.6, white);
        fill_rounded_rect(&mut canvas, rect(5.2, 11.1, 5.0, 1.7), 0.6, white);
        fill_rounded_rect(&mut canvas, rect(5.2, 15.7, 6.2, 1.8), 0.6, white);
        fill_rounded_rect(&mut canvas, rect(13.0, 9.5, 1.8, 8.0), 0.6, white);
        fill_rounded_rect(&mut canvas, rect(13.5, 9.5, 5.5, 1.7), 0.8, white);
        fill_rounded_rect(&mut canvas, rect(17.4, 9.8, 1.8, 7.7), 0.6, white);
    } else {
        // Crisp geometric "中" glyph (rounded 口 box + central vertical 丨).
        stroke_rounded_rect_vgrad(
            &mut canvas,
            rect(5.4, 7.4, 13.2, 8.0),
            1.4,
            1.8,
            white,
            white,
        );
        fill_rounded_rect(&mut canvas, rect(11.1, 4.2, 1.8, 15.6), 0.8, white);
    }

    let mut out = Vec::with_capacity((sz * sz * 4) as usize);
    for &px in &canvas.pixels {
        let [r, g, b, a] = premul_to_straight_rgba8(px);
        out.extend_from_slice(&[a, r, g, b]);
    }
    out
}

pub(crate) fn tray_tooltip_text(st: &TraySniState) -> (&'static str, String) {
    let mode = if st.snapshot.ascii_mode {
        "英文直通"
    } else {
        "中文拼音"
    };
    let mut extras = Vec::new();
    if st.snapshot.full_width {
        extras.push("全角");
    }
    if st.snapshot.pin_mode {
        extras.push("固定词");
    }
    if st.snapshot.delete_mode {
        extras.push("删词");
    }
    let desc = if extras.is_empty() {
        format!("{mode}（左键切换中/英）")
    } else {
        format!("{mode} · {}（左键切换中/英）", extras.join("/"))
    };
    ("ior 输入法", desc)
}

pub(crate) unsafe fn append_sni_property_variant(
    api: &DBusApi,
    it: &mut DBusMessageIter,
    st: &TraySniState,
    prop: &str,
) -> bool {
    match prop {
        "Category" => append_var_str(api, it, "SystemServices"),
        "Id" => append_var_str(api, it, "ior-daemon"),
        "Title" => append_var_str(api, it, "ior 输入法"),
        "Status" => append_var_str(api, it, "Active"),
        "IconName" => append_var_str(
            api,
            it,
            if st.snapshot.ascii_mode {
                "ior-en"
            } else {
                "ior-zh"
            },
        ),
        "IconThemePath" | "AttentionIconName" | "AttentionMovieName" | "OverlayIconName" => {
            append_var_str(api, it, "")
        }
        "XAyatanaLabel" => {
            append_var_str(api, it, if st.snapshot.ascii_mode { "En" } else { "中" })
        }
        "ItemIsMenu" => append_var_bool(api, it, false),
        "WindowId" => append_var_i32(api, it, 0),
        "Menu" => append_var_objpath(api, it, MENU_PATH),
        "IconPixmap" => {
            let icon = if st.snapshot.ascii_mode {
                &st.icon_en
            } else {
                &st.icon_zh
            };
            append_var_pixmap(api, it, TRAY_ICON_SIZE, TRAY_ICON_SIZE, icon)
        }
        "ToolTip" => {
            let (title, desc) = tray_tooltip_text(st);
            append_var_tooltip(api, it, title, &desc)
        }
        _ => false,
    }
}

pub(crate) unsafe fn append_all_sni_properties(
    api: &DBusApi,
    it: &mut DBusMessageIter,
    st: &TraySniState,
) -> bool {
    let mut dict = dbus_msg::new_iter();
    if (api.message_iter_open_container)(it, DBUS_TYPE_ARRAY, c"{sv}".as_ptr(), &mut dict) == 0 {
        return false;
    }
    for name in [
        "Category",
        "Id",
        "Title",
        "Status",
        "IconName",
        "IconPixmap",
        "IconThemePath",
        "ItemIsMenu",
        "Menu",
        "ToolTip",
        "WindowId",
        "XAyatanaLabel",
    ] {
        let mut entry = dbus_msg::new_iter();
        if (api.message_iter_open_container)(
            &mut dict,
            DBUS_TYPE_DICT_ENTRY,
            ptr::null(),
            &mut entry,
        ) == 0
        {
            return false;
        }
        let ok = dbus_msg::append_string(api, &mut entry, name)
            && append_sni_property_variant(api, &mut entry, st, name)
            && (api.message_iter_close_container)(&mut dict, &mut entry) != 0;
        if !ok {
            return false;
        }
    }
    (api.message_iter_close_container)(it, &mut dict) != 0
}

pub(crate) unsafe fn append_dbusmenu_layout(
    api: &DBusApi,
    it: &mut DBusMessageIter,
    st: &TraySniState,
) -> bool {
    if !dbus_msg::append_u32(api, it, st.menu_revision) {
        return false;
    }
    let mut root = dbus_msg::new_iter();
    let mut rprops = dbus_msg::new_iter();
    let mut kids = dbus_msg::new_iter();
    let ok_head = (api.message_iter_open_container)(it, DBUS_TYPE_STRUCT, ptr::null(), &mut root)
        != 0
        && dbus_msg::append_i32(api, &mut root, 0)
        && (api.message_iter_open_container)(
            &mut root,
            DBUS_TYPE_ARRAY,
            c"{sv}".as_ptr(),
            &mut rprops,
        ) != 0
        && append_dict_str(api, &mut rprops, "children-display", "submenu")
        && (api.message_iter_close_container)(&mut root, &mut rprops) != 0
        && (api.message_iter_open_container)(&mut root, DBUS_TYPE_ARRAY, c"v".as_ptr(), &mut kids)
            != 0;
    if !ok_head {
        return false;
    }
    let toggle_lbl = if st.snapshot.ascii_mode {
        "中 / 英 切换（当前：英文）"
    } else {
        "中 / 英 切换（当前：中文）"
    };
    let items: &[(i32, &str, Option<bool>)] = &[
        (MENU_TOGGLE_ASCII, toggle_lbl, None),
        (MENU_FULL_WIDTH, "全角字符", Some(st.snapshot.full_width)),
        (MENU_PIN_MODE, "固定首选词模式", Some(st.snapshot.pin_mode)),
        (
            MENU_DELETE_MODE,
            "删除学习词模式",
            Some(st.snapshot.delete_mode),
        ),
        (MENU_SEP, "", None),
        (MENU_SETTINGS, "打开设置面板…", None),
        (MENU_QUICK_ADD, "快速添加词库…", None),
        (MENU_RELOAD, "重新加载配置与词库", None),
    ];
    for &(id, label, toggle) in items {
        if !append_menu_child(api, &mut kids, id, label, toggle) {
            return false;
        }
    }
    (api.message_iter_close_container)(&mut root, &mut kids) != 0
        && (api.message_iter_close_container)(it, &mut root) != 0
}

unsafe fn append_menu_child(
    api: &DBusApi,
    kids: &mut DBusMessageIter,
    id: i32,
    label: &str,
    toggle: Option<bool>,
) -> bool {
    let mut var = dbus_msg::new_iter();
    let mut st = dbus_msg::new_iter();
    let mut props = dbus_msg::new_iter();
    let mut empty_kids = dbus_msg::new_iter();
    if (api.message_iter_open_container)(kids, DBUS_TYPE_VARIANT, c"(ia{sv}av)".as_ptr(), &mut var)
        == 0
        || (api.message_iter_open_container)(&mut var, DBUS_TYPE_STRUCT, ptr::null(), &mut st) == 0
        || !dbus_msg::append_i32(api, &mut st, id)
        || (api.message_iter_open_container)(&mut st, DBUS_TYPE_ARRAY, c"{sv}".as_ptr(), &mut props)
            == 0
    {
        return false;
    }
    let ok_props = if id == MENU_SEP {
        append_dict_str(api, &mut props, "type", "separator")
    } else {
        let mut ok = append_dict_str(api, &mut props, "label", label);
        if let Some(checked) = toggle {
            ok = ok
                && append_dict_str(api, &mut props, "toggle-type", "checkmark")
                && append_dict_i32(api, &mut props, "toggle-state", i32::from(checked));
        }
        ok
    };
    ok_props
        && (api.message_iter_close_container)(&mut st, &mut props) != 0
        && (api.message_iter_open_container)(
            &mut st,
            DBUS_TYPE_ARRAY,
            c"v".as_ptr(),
            &mut empty_kids,
        ) != 0
        && (api.message_iter_close_container)(&mut st, &mut empty_kids) != 0
        && (api.message_iter_close_container)(&mut var, &mut st) != 0
        && (api.message_iter_close_container)(kids, &mut var) != 0
}

unsafe fn append_dict_str(api: &DBusApi, dict: &mut DBusMessageIter, k: &str, v: &str) -> bool {
    let mut e = dbus_msg::new_iter();
    (api.message_iter_open_container)(dict, DBUS_TYPE_DICT_ENTRY, ptr::null(), &mut e) != 0
        && dbus_msg::append_string(api, &mut e, k)
        && append_var_str(api, &mut e, v)
        && (api.message_iter_close_container)(dict, &mut e) != 0
}

unsafe fn append_dict_i32(api: &DBusApi, dict: &mut DBusMessageIter, k: &str, v: i32) -> bool {
    let mut e = dbus_msg::new_iter();
    (api.message_iter_open_container)(dict, DBUS_TYPE_DICT_ENTRY, ptr::null(), &mut e) != 0
        && dbus_msg::append_string(api, &mut e, k)
        && append_var_i32(api, &mut e, v)
        && (api.message_iter_close_container)(dict, &mut e) != 0
}

unsafe fn append_var_basic<F>(api: &DBusApi, it: &mut DBusMessageIter, sig: &CStr, f: F) -> bool
where
    F: FnOnce(&mut DBusMessageIter) -> bool,
{
    let mut var = dbus_msg::new_iter();
    (api.message_iter_open_container)(it, DBUS_TYPE_VARIANT, sig.as_ptr(), &mut var) != 0
        && f(&mut var)
        && (api.message_iter_close_container)(it, &mut var) != 0
}

pub(crate) unsafe fn append_var_str(api: &DBusApi, it: &mut DBusMessageIter, v: &str) -> bool {
    append_var_basic(api, it, c"s", |sub| dbus_msg::append_string(api, sub, v))
}

pub(crate) unsafe fn append_var_u32(api: &DBusApi, it: &mut DBusMessageIter, v: u32) -> bool {
    append_var_basic(api, it, c"u", |sub| dbus_msg::append_u32(api, sub, v))
}

unsafe fn append_var_bool(api: &DBusApi, it: &mut DBusMessageIter, v: bool) -> bool {
    append_var_basic(api, it, c"b", |sub| dbus_msg::append_bool(api, sub, v))
}

unsafe fn append_var_i32(api: &DBusApi, it: &mut DBusMessageIter, v: i32) -> bool {
    append_var_basic(api, it, c"i", |sub| dbus_msg::append_i32(api, sub, v))
}

unsafe fn append_var_objpath(api: &DBusApi, it: &mut DBusMessageIter, p: &str) -> bool {
    append_var_basic(api, it, c"o", |sub| {
        dbus_msg::append_object_path(api, sub, p)
    })
}

unsafe fn append_var_pixmap(
    api: &DBusApi,
    it: &mut DBusMessageIter,
    w: i32,
    h: i32,
    argb: &[u8],
) -> bool {
    append_var_basic(api, it, c"a(iiay)", |var| {
        let mut arr = dbus_msg::new_iter();
        let mut st = dbus_msg::new_iter();
        (api.message_iter_open_container)(var, DBUS_TYPE_ARRAY, c"(iiay)".as_ptr(), &mut arr) != 0
            && (api.message_iter_open_container)(&mut arr, DBUS_TYPE_STRUCT, ptr::null(), &mut st)
                != 0
            && dbus_msg::append_i32(api, &mut st, w)
            && dbus_msg::append_i32(api, &mut st, h)
            && dbus_msg::append_byte_array(api, &mut st, argb)
            && (api.message_iter_close_container)(&mut arr, &mut st) != 0
            && (api.message_iter_close_container)(var, &mut arr) != 0
    })
}

unsafe fn append_var_tooltip(
    api: &DBusApi,
    it: &mut DBusMessageIter,
    title: &str,
    desc: &str,
) -> bool {
    append_var_basic(api, it, c"(sa(iiay)ss)", |var| {
        let mut st = dbus_msg::new_iter();
        let mut arr = dbus_msg::new_iter();
        (api.message_iter_open_container)(var, DBUS_TYPE_STRUCT, ptr::null(), &mut st) != 0
            && dbus_msg::append_string(api, &mut st, "")
            && (api.message_iter_open_container)(
                &mut st,
                DBUS_TYPE_ARRAY,
                c"(iiay)".as_ptr(),
                &mut arr,
            ) != 0
            && (api.message_iter_close_container)(&mut st, &mut arr) != 0
            && dbus_msg::append_string(api, &mut st, title)
            && dbus_msg::append_string(api, &mut st, desc)
            && (api.message_iter_close_container)(var, &mut st) != 0
    })
}
