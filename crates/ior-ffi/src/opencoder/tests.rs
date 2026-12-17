//! Unit and subprocess-runner tests for the OpenCoder voice-control module.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use voice::hotkey::{MOD_CTRL, MOD_SHIFT};

use crate::opencoder::desktop_ctx::{
    build_startup_system_prompt, parse_screen_geometry, parse_window_lines, DesktopEnvSnapshot,
};
use crate::opencoder::oc_env;
use crate::opencoder::parse::{build_argv, extract_progress_line, extract_session_id, strip_ansi};
use crate::opencoder::runner::{run_turn, CancelReason, TurnError, TurnRequest};
use crate::opencoder::settings::{resolve_hotkey, settings_from_config};

static SEQ: AtomicU32 = AtomicU32::new(0);

pub(super) fn temp_dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("ior-oc-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

pub(super) fn write_exec_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, body).expect("write script");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    path
}

#[test]
fn parse_strips_ansi_and_extracts_session_and_progress() {
    let raw = "\x1b[2m[session 01M9ZCMY4PF65STNPGY0J840Z6]\x1b[0m\n";
    let clean = strip_ansi(raw);
    assert_eq!(
        extract_session_id(&clean).as_deref(),
        Some("01M9ZCMY4PF65STNPGY0J840Z6")
    );
    assert_eq!(
        extract_session_id("resume with: opencoder -s ABC_123-xyz").as_deref(),
        Some("ABC_123-xyz")
    );
    let prog = strip_ansi("\x1b[36m▸ bash\x1b[0m google-chrome &");
    assert_eq!(
        extract_progress_line(&prog).as_deref(),
        Some("bash google-chrome &")
    );
}

#[test]
fn settings_and_argv_enforces_hotkey_rules() {
    let cfg = ior_config::Config::default();
    let voice_hk = (0x60, MOD_CTRL);
    let polish_hk = (0x31, MOD_CTRL);
    let s = settings_from_config(&cfg, voice_hk, polish_hk);
    assert_eq!(s.hotkey.keysym, b'k' as u32);
    assert_eq!(s.hotkey.mods, MOD_CTRL);
    assert_eq!(s.hotkey_label.to_str().unwrap(), "ctrl+k");
    assert!(!s.notify);

    // Plain key or colliding hotkey is rejected.
    assert_eq!(resolve_hotkey("k", voice_hk, polish_hk).keysym, 0);
    assert_eq!(resolve_hotkey("shift+k", voice_hk, polish_hk).keysym, 0);
    assert_eq!(resolve_hotkey("ctrl+grave", voice_hk, polish_hk).keysym, 0);
    assert_eq!(resolve_hotkey("ctrl+1", voice_hk, polish_hk).keysym, 0);
    assert_eq!(
        resolve_hotkey("ctrl+shift+k", voice_hk, polish_hk).mods,
        MOD_CTRL | MOD_SHIFT
    );

    let req1 = TurnRequest {
        settings: &s,
        session_id: None,
        prompt: "打开终端",
        prompt_file: None,
    };
    let argv1 = build_argv(&req1);
    assert!(argv1.contains(&"run".to_string()));
    assert!(!argv1.contains(&"-s".to_string()));
    assert_eq!(argv1.last().map(String::as_str), Some("打开终端"));

    let req2 = TurnRequest {
        settings: &s,
        session_id: Some("SID-99"),
        prompt: "再打开浏览器",
        prompt_file: None,
    };
    let argv2 = build_argv(&req2);
    let idx = argv2.iter().position(|a| a == "-s").expect("-s flag");
    assert_eq!(argv2[idx + 1], "SID-99");
}

#[test]
fn runner_handles_detached_gui_grandchild_and_prompt_cancel() {
    let dir = temp_dir("runner");
    let fast_script = write_exec_script(
        &dir,
        "fake-oc-gui.sh",
        "#!/bin/sh\n\
         # Simulate a GUI app inheriting stdio FDs after opencoder exits.\n\
         (sleep 5) &\n\
         echo '已打开计算器'\n\
         printf '\\033[36m▸ bash\\033[0m gnome-calculator &\\n' >&2\n\
         printf '\\033[2m[session SESS_GUI_1]\\033[0m\\n' >&2\n\
         exit 0\n",
    );
    let mut cfg = ior_config::Config::default();
    cfg.opencoder.command = fast_script.to_string_lossy().into_owned();
    cfg.opencoder.workdir = dir.to_string_lossy().into_owned();
    cfg.opencoder.timeout_ms = 5_000;
    let settings = settings_from_config(&cfg, (0, 0), (0, 0));

    let started = Instant::now();
    let mut progs = Vec::new();
    let res = run_turn(
        &TurnRequest {
            settings: &settings,
            session_id: None,
            prompt: "打开计算器",
            prompt_file: None,
        },
        |_| {},
        |p| progs.push(p.to_string()),
        || None,
    )
    .expect("run_turn succeeds despite grandchild holding pipe");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "must not block waiting for 5s grandchild"
    );
    assert_eq!(res.session_id.as_deref(), Some("SESS_GUI_1"));
    assert_eq!(res.output, "已打开计算器");
    assert!(progs.iter().any(|p| p.contains("gnome-calculator")));

    // Cancel path kills a slow process promptly.
    let slow_script = write_exec_script(&dir, "fake-oc-slow.sh", "#!/bin/sh\nsleep 30\n");
    cfg.opencoder.command = slow_script.to_string_lossy().into_owned();
    let slow_settings = settings_from_config(&cfg, (0, 0), (0, 0));
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_bg = Arc::clone(&cancel);
    let kicker = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(120));
        cancel_bg.store(true, Ordering::Release);
    });
    let t0 = Instant::now();
    let err = run_turn(
        &TurnRequest {
            settings: &slow_settings,
            session_id: None,
            prompt: "慢任务",
            prompt_file: None,
        },
        |_| {},
        |_| {},
        || cancel.load(Ordering::Acquire).then_some(CancelReason::Exit),
    )
    .unwrap_err();
    kicker.join().expect("kicker");
    assert_eq!(err, TurnError::Cancelled { session_id: None });
    assert!(t0.elapsed() < Duration::from_secs(2));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn runner_steer_sends_sigint_and_preserves_session_id() {
    let dir = temp_dir("steer");
    let script = write_exec_script(
        &dir,
        "fake-oc-sigint.sh",
        "#!/bin/sh\n\
         trap 'printf \"[interrupted]\\n[session SESS_INT_7]\\n\" >&2; exit 0' INT\n\
         sleep 30 &\n\
         wait $!\n",
    );
    let mut cfg = ior_config::Config::default();
    cfg.opencoder.command = script.to_string_lossy().into_owned();
    cfg.opencoder.workdir = dir.to_string_lossy().into_owned();
    let settings = settings_from_config(&cfg, (0, 0), (0, 0));
    let steer = Arc::new(AtomicBool::new(false));
    let steer_bg = Arc::clone(&steer);
    let kicker = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        steer_bg.store(true, Ordering::Release);
    });
    let t0 = Instant::now();
    let err = run_turn(
        &TurnRequest {
            settings: &settings,
            session_id: None,
            prompt: "长任务",
            prompt_file: None,
        },
        |_| {},
        |_| {},
        || steer.load(Ordering::Acquire).then_some(CancelReason::Steer),
    )
    .unwrap_err();
    kicker.join().expect("kicker");
    assert_eq!(
        err,
        TurnError::Steered {
            session_id: Some("SESS_INT_7".to_string())
        }
    );
    assert!(t0.elapsed() < Duration::from_secs(2));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn startup_prompt_declares_live_ui_environment_and_appends_user_extra() {
    let windows = parse_window_lines(
        "terminator-rust\tactive,maximized\tterminator-rust\n\
         firefox_firefox\tmaximized\tGitHub — Mozilla Firefox\n",
    );
    assert_eq!(windows.len(), 2);
    assert!(windows[1].contains("firefox_firefox [maximized] — GitHub — Mozilla Firefox"));

    let geom = parse_screen_geometry(
        "desktop\t1920x1280\torigin=0,0\noutput\teDP-1\t1920x1280+0+0\tphys=2880x1920\tscale=1.50\n",
    );
    assert_eq!(geom.as_deref(), Some("1920x1280 (origin=0,0)"));

    let linux_env = DesktopEnvSnapshot {
        os: "linux",
        session_type: "wayland".to_string(),
        desktop: "m0-wayfire".to_string(),
        wayland_display: "wayland-1".to_string(),
        x11_display: ":0".to_string(),
        screen_geometry: geom.unwrap_or_default(),
        has_ior_desktop: true,
        desktop_tools: vec!["ior-desktop".into(), "wl-copy".into(), "grim".into()],
        open_windows: windows,
    };
    let prompt = build_startup_system_prompt(&linux_env, "优先使用中文回复。");
    assert!(prompt.contains("实时图形桌面 UI"));
    assert!(prompt.contains("非无头终端"));
    assert!(prompt.contains("wayland (桌面: m0-wayfire)"));
    assert!(prompt.contains("wayland-1"));
    assert!(prompt.contains("1920x1280 (origin=0,0)"));
    assert!(prompt.contains("ior-desktop open-url"));
    assert!(prompt.contains("ior-desktop focus"));
    assert!(prompt.contains("ior-desktop see"));
    assert!(prompt.contains("ior-desktop click"));
    assert!(prompt.contains("ior-desktop drag"));
    assert!(prompt.contains("ior-desktop scroll"));
    assert!(prompt.contains("ior-desktop key"));
    assert!(prompt.contains("ior-desktop type"));
    assert!(prompt.contains("chrome-headless"));
    assert!(prompt.contains("GitHub — Mozilla Firefox"));
    assert!(prompt.contains("优先使用中文回复。"));

    let linux_no_bridge = DesktopEnvSnapshot {
        has_ior_desktop: false,
        screen_geometry: String::new(),
        desktop_tools: vec!["xdg-open".into()],
        open_windows: Vec::new(),
        ..linux_env
    };
    let fallback_prompt = build_startup_system_prompt(&linux_no_bridge, "");
    assert!(fallback_prompt.contains("实时图形桌面 UI"));
    assert!(fallback_prompt.contains("systemd-run --user --no-block --collect"));
    assert!(!fallback_prompt.contains("ior-desktop open-url"));

    let mac_env = DesktopEnvSnapshot {
        os: "macos",
        session_type: "macos-gui".to_string(),
        desktop: "Aqua".to_string(),
        wayland_display: String::new(),
        x11_display: String::new(),
        screen_geometry: String::new(),
        has_ior_desktop: false,
        desktop_tools: vec!["open".into(), "osascript".into()],
        open_windows: Vec::new(),
    };
    let mac_prompt = build_startup_system_prompt(&mac_env, "");
    assert!(mac_prompt.contains("实时图形桌面 UI"));
    assert!(mac_prompt.contains("open -a <AppName>"));
    assert!(mac_prompt.contains("osascript"));
}

#[test]
fn dedicated_opencoder_env_provisions_cli_skills_and_workspace_binding() {
    let dir = temp_dir("oc-env");
    let envs_root = dir.join("envs");
    let workspace = dir.join("opencoder-ui");

    oc_env::ensure_dedicated_env_at(&envs_root, &workspace).expect("provision env");

    let env_dir = envs_root.join(oc_env::DEDICATED_ENV_NAME);
    let cli_json = fs::read_to_string(env_dir.join("cli.json")).expect("cli.json");
    assert!(cli_json.contains("\"ior-desktop\""));
    assert!(cli_json.contains("\"enabled\": true"));
    assert!(cli_json.contains("\"inject_to\": [\"all\"]"));
    assert!(cli_json.contains("ior-desktop doctor --json"));
    assert!(cli_json.contains("ior-desktop state --json"));
    assert!(cli_json.contains("ior-desktop call <tool>"));
    assert!(cli_json.contains("ior-desktop tray"));
    assert!(cli_json.contains("ior-desktop a11y tree"));
    assert!(cli_json.contains("ior-desktop act <ref>"));
    assert!(cli_json.contains("ior-desktop batch --json"));
    assert!(cli_json.contains("ior-desktop drag-path"));
    assert!(cli_json.contains("ior-desktop see"));
    assert!(cli_json.contains("ior-desktop screenshot"));
    assert!(cli_json.contains("ior-desktop click"));
    assert!(cli_json.contains("ior-desktop drag"));
    assert!(cli_json.contains("ior-desktop scroll"));
    assert!(cli_json.contains("--som"));

    let cfg_json = fs::read_to_string(env_dir.join("config.json")).expect("config.json");
    assert!(cfg_json.contains("\"model\": \"node03-qwen4/Qwen4-35B-A3B-FP8\""));
    assert!(cfg_json.contains("\"act\""));
    assert!(cfg_json.contains("\"plan\""));
    assert!(cfg_json.contains("\"context_limit\": 312000"));
    assert!(cfg_json.contains("\"node03-qwen4\""));
    assert!(cfg_json.contains("\"base_url\": \"http://node03:9001/v1\""));
    assert!(cfg_json.contains("\"api_key\": \"orlm\""));
    assert!(cfg_json.contains("\"protocol\": \"chat_completions\""));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(env_dir.join("config.json"))
            .expect("stat config.json")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    let skills_json = fs::read_to_string(env_dir.join("skills.json")).expect("skills.json");
    assert!(skills_json.contains("\"chrome-headless\""));
    assert!(skills_json.contains("\"enabled\": false"));

    let ws_cfg =
        fs::read_to_string(workspace.join(".opencoder").join("config.json")).expect("ws cfg");
    assert!(ws_cfg.contains("\"env\": \"ior-desktop-ui\""));
    let agents_md = fs::read_to_string(workspace.join("AGENTS.md")).expect("AGENTS.md");
    assert!(agents_md.contains("ior-desktop-ui"));

    // Re-running with managed spec upgrades stale config.json & cli.json while preserving skills.json.
    fs::write(
        env_dir.join("config.json"),
        "{\"model\":\"deepseek/deepseek-flash\"}\n",
    )
    .expect("edit cfg");
    fs::write(
        env_dir.join("skills.json"),
        "{\"chrome-headless\":{\"enabled\":false},\"extra\":{\"enabled\":true}}\n",
    )
    .expect("edit skills");
    fs::write(env_dir.join("cli.json"), "{}\n").expect("stale cli");
    oc_env::ensure_dedicated_env_at(&envs_root, &workspace).expect("re-provision");
    assert!(fs::read_to_string(env_dir.join("config.json"))
        .unwrap()
        .contains("\"model\": \"node03-qwen4/Qwen4-35B-A3B-FP8\""));
    assert!(fs::read_to_string(env_dir.join("skills.json"))
        .unwrap()
        .contains("\"extra\""));
    assert!(fs::read_to_string(env_dir.join("cli.json"))
        .unwrap()
        .contains("ior-desktop see"));

    // Opting out of managed model sync (empty base_url/model) preserves hand-edited config.json.
    fs::write(env_dir.join("config.json"), "{\"model\":\"custom/m\"}\n").expect("manual cfg");
    let mut manual_spec = oc_env::default_env_spec();
    manual_spec.base_url.clear();
    manual_spec.model.clear();
    oc_env::ensure_dedicated_env_with_spec_at(&envs_root, &workspace, &manual_spec)
        .expect("manual re-provision");
    assert_eq!(
        fs::read_to_string(env_dir.join("config.json")).unwrap(),
        "{\"model\":\"custom/m\"}\n"
    );

    // Custom spec with api_key_env emits `{VAR}` without hardcoding secrets and rebinds workspace Env.
    let custom_spec = oc_env::DedicatedEnvSpec {
        env_name: "ui-node03-custom".into(),
        provider: "node03".into(),
        base_url: "http://192.168.1.20:9001/v1".into(),
        model: "Qwen4-35B-A3B-FP8".into(),
        api_key: String::new(),
        api_key_env: "NODE03_ORLM_KEY".into(),
        context_limit: 0,
    };
    oc_env::ensure_dedicated_env_with_spec_at(&envs_root, &workspace, &custom_spec)
        .expect("custom provision");
    let custom_cfg =
        fs::read_to_string(envs_root.join("ui-node03-custom").join("config.json")).expect("cfg");
    assert!(custom_cfg.contains("\"api_key\": \"{NODE03_ORLM_KEY}\""));
    assert!(!custom_cfg.contains("context_limit"));
    assert!(
        fs::read_to_string(workspace.join(".opencoder").join("config.json"))
            .unwrap()
            .contains("\"env\": \"ui-node03-custom\"")
    );

    // LAN proxy bypass helpers target node03 / private IPs without touching public hosts.
    assert_eq!(
        oc_env::extract_url_host("http://node03:9001/v1").as_deref(),
        Some("node03")
    );
    assert_eq!(
        oc_env::extract_url_host("http://192.168.1.20:9001/v1").as_deref(),
        Some("192.168.1.20")
    );
    assert!(oc_env::should_bypass_proxy_host("node03"));
    assert!(oc_env::should_bypass_proxy_host("192.168.1.20"));
    assert!(oc_env::should_bypass_proxy_host("box.local"));
    assert!(!oc_env::should_bypass_proxy_host("api.deepseek.com"));
    assert_eq!(
        oc_env::merge_no_proxy(Some("localhost,127.0.0.1"), "node03"),
        "localhost,127.0.0.1,node03"
    );
    assert_eq!(
        oc_env::merge_no_proxy(Some("localhost,node03"), "NODE03"),
        "localhost,node03"
    );

    let def_cfg = ior_config::Config::default();
    let s = settings_from_config(&def_cfg, (0, 0), (0, 0));
    assert!(s.uses_dedicated_env);
    assert!(s.workdir.ends_with("opencoder-ui"));
    assert_eq!(s.env_spec.env_name, "ior-desktop-ui");
    assert_eq!(s.env_spec.provider, "node03-qwen4");
    assert_eq!(s.env_spec.base_url, "http://node03:9001/v1");
    assert_eq!(s.env_spec.model, "Qwen4-35B-A3B-FP8");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn runner_injects_lan_no_proxy_for_dedicated_env() {
    let dir = temp_dir("oc-noproxy");
    let script = write_exec_script(
        &dir,
        "fake-oc-env.sh",
        "#!/bin/sh\nprintf 'NP=%s|np=%s\\n' \"$NO_PROXY\" \"$no_proxy\"\n",
    );
    let mut cfg = ior_config::Config::default();
    cfg.opencoder.command = script.to_string_lossy().into_owned();
    cfg.opencoder.workdir.clear();
    let settings = settings_from_config(&cfg, (0, 0), (0, 0));
    assert!(settings.uses_dedicated_env);

    let res = run_turn(
        &TurnRequest {
            settings: &settings,
            session_id: None,
            prompt: "ping",
            prompt_file: None,
        },
        |_| {},
        |_| {},
        || None,
    )
    .expect("run_turn");
    assert!(
        res.output.contains("node03"),
        "expected NO_PROXY/no_proxy to include node03, got: {}",
        res.output
    );
    let _ = fs::remove_dir_all(&dir);
}
