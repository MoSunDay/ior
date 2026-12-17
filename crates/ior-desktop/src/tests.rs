//! Hermetic unit tests for `ior-desktop` covering JSON codec, input parsers,
//! batch action parser, Cua `call` translator, atomic `0600` AT-SPI ref cache,
//! and Cairo grid / Set-of-Marks rendering.

use crate::a11y_cache::{
    element_is_interactive, find_entry_in_cache, matches_query, read_cache,
    resolve_cached_ref_from, write_private_cache, A11yElement,
};
use crate::app_launch::infer_wait_query;
use crate::batch::parse_batch_actions;
use crate::cua_call::cua_call_to_argv;
use crate::input_parse::{
    clamp_to_extent, classify_coords_space, extract_opencoder_session_id, is_pure_printable_ascii,
    is_terminal_app_id, parse_key_combo, parse_mouse_button, parse_point_spec, parse_region_spec,
    RegionRect, ScreenPoint, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT,
};
use crate::json::{json_obj, obj_bool, obj_i64, obj_str, parse_json, to_json, JsonVal};

#[test]
fn json_roundtrip_and_escapes() {
    let val = json_obj(vec![
        ("ok", JsonVal::Bool(true)),
        ("count", JsonVal::Int(-42)),
        ("text", JsonVal::Str("hello \"世界\"\n\t\\end".into())),
        ("none", JsonVal::Null),
        ("nums", JsonVal::Arr(vec![JsonVal::Int(1), JsonVal::Int(2)])),
    ]);
    let s = to_json(&val);
    let parsed = parse_json(&s).expect("parse roundtrip");
    assert_eq!(obj_bool(&parsed, "ok"), Some(true));
    assert_eq!(obj_i64(&parsed, "count"), Some(-42));
    assert_eq!(obj_str(&parsed, "text"), Some("hello \"世界\"\n\t\\end"));
    assert!(parse_json("{\"broken\":").is_err());
    assert!(parse_json("[1,2] trailing").is_err());
}

#[test]
fn input_parsers_and_classifiers() {
    assert_eq!(parse_mouse_button("left"), Some(BTN_LEFT));
    assert_eq!(parse_mouse_button("RIGHT"), Some(BTN_RIGHT));
    assert_eq!(parse_mouse_button("mid"), Some(BTN_MIDDLE));
    assert_eq!(parse_mouse_button("bogus"), None);

    assert_eq!(
        parse_point_spec("120,340"),
        Some(ScreenPoint { x: 120, y: 340 })
    );
    assert_eq!(
        parse_point_spec("-10,5"),
        Some(ScreenPoint { x: -10, y: 5 })
    );
    assert_eq!(parse_point_spec("120"), None);
    assert_eq!(parse_point_spec("1,2,3"), None);

    assert_eq!(
        parse_region_spec("10,20,300,400"),
        Some(RegionRect {
            x: 10,
            y: 20,
            w: 300,
            h: 400
        })
    );
    assert_eq!(parse_region_spec("10,20,0,400"), None);
    assert_eq!(parse_region_spec("10,20,300"), None);

    let c = parse_key_combo("Ctrl+Shift+T").expect("combo");
    assert!(c.ctrl && c.shift && !c.alt && !c.super_mod && c.key_name == "T");
    assert!(parse_key_combo("ctrl+").is_none());

    assert_eq!(clamp_to_extent(-50, 0, 1920), 0);
    assert_eq!(clamp_to_extent(9999, 0, 1920), 1919);
    assert_eq!(clamp_to_extent(500, 100, 1920), 400);

    assert!(is_pure_printable_ascii("https://github.com/trycua/cua"));
    assert!(!is_pure_printable_ascii("你好世界"));
    assert!(is_terminal_app_id("kitty"));
    assert!(!is_terminal_app_id("firefox"));

    assert_eq!(
        extract_opencoder_session_id("info\n[session ses_abc-123_Z]\ndone"),
        Some("ses_abc-123_Z".to_string())
    );
    assert_eq!(extract_opencoder_session_id("[session bad space]"), None);

    assert_eq!(
        classify_coords_space([0, 0, 800, 600], [10, 20, 100, 30]),
        "window-relative"
    );
    assert_eq!(
        classify_coords_space([100, 50, 800, 600], [110, 70, 100, 30]),
        "screen"
    );
    assert_eq!(
        classify_coords_space([100, 50, 800, 600], [0, 0, 0, 0]),
        "none"
    );
    assert_eq!(
        infer_wait_query("/usr/local/bin/m0-firefox-launch"),
        "firefox"
    );
    assert_eq!(infer_wait_query("google-chrome-stable"), "chrome");
}

#[test]
fn tray_sni_parser_and_matcher_work_for_wechat() {
    use crate::tray::{parse_sni_entry, tray_matches_query, TrayItem};
    assert_eq!(
        parse_sni_entry("org.kde.StatusNotifierItem-1196056-1"),
        (
            "org.kde.StatusNotifierItem-1196056-1".into(),
            "/StatusNotifierItem".into()
        )
    );
    assert_eq!(
        parse_sni_entry(":1.871/StatusNotifierItem"),
        (":1.871".into(), "/StatusNotifierItem".into())
    );
    let item = TrayItem {
        service: "org.kde.StatusNotifierItem-1196056-1".into(),
        object_path: "/StatusNotifierItem".into(),
        id: "wechat".into(),
        title: "wechat".into(),
        tooltip: "微信".into(),
        status: "Active".into(),
    };
    assert!(tray_matches_query(&item, "wechat"));
    assert!(tray_matches_query(&item, "微信"));
    assert!(!tray_matches_query(&item, "firefox"));
}

#[test]
fn batch_parser_supports_cua_actions_and_aliases() {
    let raw = r#"[
        {"action":"click","x":120,"y":240,"button":"middle"},
        {"action":"key_down","key":"ctrl"},
        {"action":"key","combo":"a"},
        {"action":"key_up","key":"ctrl"},
        {"action":"hotkey","keys":["ctrl","shift","t"]},
        {"action":"drag_path","points":[[10,20],[100,20],[100,200]],"steps":8},
        {"action":"type","text":"hello 世界","enter":true}
    ]"#;
    let acts = parse_batch_actions(raw).expect("parse batch");
    assert_eq!(acts.len(), 7);
    assert_eq!(acts[0].action, "click");
    assert_eq!(acts[0].x, Some(120));
    assert_eq!(acts[0].button, "middle");
    assert_eq!(acts[2].key, "a");
    assert_eq!(acts[4].keys, vec!["ctrl", "shift", "t"]);
    assert_eq!(acts[5].path.len(), 3);
    assert_eq!(acts[5].path[2], ScreenPoint { x: 100, y: 200 });
    assert!(acts[6].enter);
    assert!(parse_batch_actions("[]").is_err());
    assert!(parse_batch_actions("{}").is_err());
}

#[test]
fn cua_call_translates_json_tools() {
    let v = parse_json(r#"{"x":960,"y":482}"#).unwrap();
    let (sub, args) = cua_call_to_argv("right_click", &v).unwrap();
    assert_eq!(sub, "right-click");
    assert_eq!(args, vec!["960", "482", "--json"]);

    let v2 = parse_json(r#"{"delta_y":-4,"x":500,"y":600}"#).unwrap();
    let (sub2, args2) = cua_call_to_argv("scroll", &v2).unwrap();
    assert_eq!(sub2, "scroll");
    assert_eq!(args2, vec!["up", "4", "--at", "500", "600", "--json"]);

    let v3 = parse_json(r#"{"keys":["ctrl","l"]}"#).unwrap();
    let (sub3, args3) = cua_call_to_argv("hotkey", &v3).unwrap();
    assert_eq!(sub3, "key");
    assert_eq!(args3, vec!["ctrl+l", "--json"]);

    let v4 = parse_json(r#"{"text":"hi","enter":true,"mode":"keys"}"#).unwrap();
    let (sub4, args4) = cua_call_to_argv("type_text", &v4).unwrap();
    assert_eq!(sub4, "type");
    assert_eq!(args4, vec!["--enter", "--keys", "--json", "--", "hi"]);
}

#[test]
fn a11y_cache_roundtrip_0600_and_query_matching() {
    let tmp = std::env::temp_dir().join(format!(
        "ior-desktop-cache-test-{}.json",
        std::process::id()
    ));
    let els = vec![
        A11yElement {
            ref_id: "e1".into(),
            app: "demo".into(),
            window: "Main".into(),
            path: vec![0, 2],
            role: "push button".into(),
            name: "Submit Order".into(),
            description: String::new(),
            states: vec!["visible".into(), "showing".into()],
            actions: vec!["click".into()],
            bounds: [100, 200, 80, 30],
            center: [140, 215],
            coords_space: "screen".into(),
        },
        A11yElement {
            ref_id: "e2".into(),
            app: "demo".into(),
            window: "Main".into(),
            path: vec![0, 3],
            role: "text".into(),
            name: "Search".into(),
            description: String::new(),
            states: vec!["editable".into()],
            actions: Vec::new(),
            bounds: [10, 10, 200, 28],
            center: [110, 24],
            coords_space: "window-relative".into(),
        },
    ];
    write_private_cache(&tmp, &els).expect("write cache");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&tmp).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    let loaded = read_cache(&tmp);
    assert_eq!(loaded, els);
    assert!(find_entry_in_cache(&tmp, "E1").is_some());
    let resolved = resolve_cached_ref_from(&tmp, "e1").expect("resolve");
    assert_eq!(resolved.center_x, 140);
    assert!(resolved.has_action);
    assert!(element_is_interactive("push button", &[], &[]));
    assert!(element_is_interactive("label", &[], &["editable".into()]));
    assert!(matches_query(&els[0], "submit", "button"));
    assert!(!matches_query(&els[0], "submit", "entry"));
    let _ = std::fs::remove_file(&tmp);
}

#[cfg(target_os = "linux")]
#[test]
fn cairo_grid_and_som_boxes_render_pixels() {
    use crate::a11y_cache::SomBox;
    use crate::cairo_ffi::{count_png_non_black_pixels, create_solid_png};
    use crate::cairo_grid::{
        draw_coordinate_grid_on_png, draw_som_boxes_on_png, read_png_dimensions,
    };

    let p = format!("/tmp/ior-desktop-grid-test-{}.png", std::process::id());
    assert!(create_solid_png(&p, 640, 480, 0.0, 0.0, 0.0));
    assert_eq!(read_png_dimensions(&p), Some((640, 480)));
    assert_eq!(count_png_non_black_pixels(&p), Some(0));

    assert_eq!(draw_coordinate_grid_on_png(&p, 0, 0), Some((640, 480)));
    let after_grid = count_png_non_black_pixels(&p).unwrap();
    assert!(after_grid > 500, "expected grid pixels, got {after_grid}");

    let boxes = vec![SomBox {
        ref_id: "e1".into(),
        x: 40,
        y: 60,
        w: 140,
        h: 48,
        role: "push button".into(),
        label: "Click Me".into(),
    }];
    assert!(draw_som_boxes_on_png(&p, &boxes, 0, 0));
    let after_som = count_png_non_black_pixels(&p).unwrap();
    assert!(
        after_som > after_grid,
        "expected SoM box pixels to increase lit count"
    );
    let _ = std::fs::remove_file(&p);
}
