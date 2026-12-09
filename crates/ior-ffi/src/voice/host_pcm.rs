//! Host-provided native microphone PCM feed helpers for [`super::VoiceRuntime`].

use std::sync::Mutex;
use voice::pcm_stream::{self, PcmFeed, PcmReader};

use super::VoiceRuntime;

/// Enables or disables host-provided PCM capture for `capture_command = "auto"`.
pub fn set_host_capture(runtime: &mut VoiceRuntime, enabled: bool) {
    runtime.host_capture_enabled = enabled;
}

/// True when `start` will read PCM from the host (`push_pcm`) rather than
/// spawning a subprocess recorder. Explicit `capture_command` overrides
/// (including test stubs like `cat fixture.wav`) always use subprocess capture.
pub fn uses_host_capture(runtime: &VoiceRuntime) -> bool {
    runtime.host_capture_enabled && runtime.settings.capture_command.trim() == "auto"
}

/// Feeds s16le mono PCM bytes from the platform host microphone.
/// Returns `true` while the stream is still accepting audio.
pub fn push_pcm(runtime: &VoiceRuntime, bytes: &[u8]) -> bool {
    let guard = runtime.pcm_feed.lock().unwrap_or_else(|e| e.into_inner());
    match guard.as_ref() {
        Some(feed) => pcm_stream::push(feed, bytes),
        None => false,
    }
}

/// Ends the host-captured PCM stream (normally or with an error message).
pub fn host_capture_eof(runtime: &VoiceRuntime, error: Option<&str>) {
    let feed = runtime
        .pcm_feed
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some(feed) = feed {
        match error {
            Some(msg) if !msg.is_empty() => pcm_stream::fail(&feed, msg.to_string()),
            _ => pcm_stream::close(&feed),
        }
    }
}

pub(super) fn open_pcm_reader(pcm_feed: &Mutex<Option<PcmFeed>>) -> PcmReader {
    let (feed, reader) = pcm_stream::channel();
    *pcm_feed.lock().unwrap_or_else(|e| e.into_inner()) = Some(feed);
    reader
}

pub(super) fn close_pcm_feed(runtime: &VoiceRuntime) {
    let feed = runtime
        .pcm_feed
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some(feed) = feed {
        pcm_stream::close(&feed);
    }
}
