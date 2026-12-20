//! Non-blocking desktop notification fallback (`notify-send` on Linux) for
//! OpenCoder voice-control mode when focus moves to apps without an IME panel.
//!
//! Runs on a single lazy background thread that coalesces rapid bursts and
//! replaces the previous notification in place (`x-canonical-private-synchronous`),
//! keeping the fcitx5 main loop non-blocking and zombie-free. No-op under `cfg(test)`.

#[cfg(target_os = "linux")]
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Sender};
use std::sync::OnceLock;

const MAX_BODY_CHARS: usize = 220;

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
struct NotifyMsg {
    summary: String,
    body: String,
    expire_ms: u32,
    urgent: bool,
}

/// Sends a coalesced desktop notification if `enabled` is true.
pub fn send(enabled: bool, summary: &str, body: &str, expire_ms: u32, urgent: bool) {
    if !enabled || cfg!(test) {
        return;
    }
    if let Some(tx) = dispatcher() {
        let _ = tx.send(NotifyMsg {
            summary: summary.to_string(),
            body: truncate_body(body),
            expire_ms,
            urgent,
        });
    }
}

/// Collapses whitespace/newlines and truncates on UTF-8 char boundaries.
pub fn truncate_body(raw: &str) -> String {
    let compact: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = compact.chars();
    let head: String = chars.by_ref().take(MAX_BODY_CHARS).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn dispatcher() -> Option<&'static Sender<NotifyMsg>> {
    static TX: OnceLock<Option<Sender<NotifyMsg>>> = OnceLock::new();
    TX.get_or_init(spawn_worker).as_ref()
}

fn spawn_worker() -> Option<Sender<NotifyMsg>> {
    let (tx, rx) = mpsc::channel::<NotifyMsg>();
    let spawned = std::thread::Builder::new()
        .name("ior-oc-notify".to_string())
        .spawn(move || {
            while let Ok(mut msg) = rx.recv() {
                // Coalesce bursts so rapid streaming updates never lag behind.
                while let Ok(newer) = rx.try_recv() {
                    msg = newer;
                }
                deliver(&msg);
            }
        });
    spawned.ok().map(|_| tx)
}

#[cfg(target_os = "linux")]
fn deliver(msg: &NotifyMsg) {
    let urgency = if msg.urgent { "critical" } else { "normal" };
    let expire = msg.expire_ms.to_string();
    let mut cmd = Command::new("notify-send");
    cmd.args([
        "-a",
        "ior OpenCoder",
        "-i",
        "ior",
        "-u",
        urgency,
        "-t",
        &expire,
        "-h",
        "string:x-canonical-private-synchronous:ior-opencoder",
        "--",
        &msg.summary,
    ]);
    if !msg.body.is_empty() {
        cmd.arg(&msg.body);
    }
    let _ = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(not(target_os = "linux"))]
fn deliver(_msg: &NotifyMsg) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_body_collapses_whitespace_and_caps_chars() {
        assert_eq!(truncate_body("  你好 \n  世界 \t ! "), "你好 世界 !");
        let long = "汉".repeat(MAX_BODY_CHARS + 20);
        let out = truncate_body(&long);
        assert!(out.ends_with('…'));
        assert_eq!(out.chars().count(), MAX_BODY_CHARS + 1);
    }
}
