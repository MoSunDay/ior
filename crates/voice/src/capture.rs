//! Microphone capture without dependencies: spawn a recorder command,
//! read s16le mono PCM from its stdout, and wrap it into a WAV for the
//! ASR upload. `pw-record` writes a WAV container, so streams are sniffed
//! for a RIFF header and stripped back to raw PCM before re-wrapping.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Mono recording, fixed by the pipeline.
pub const CHANNELS: u16 = 1;
/// 16-bit signed little-endian samples, fixed by the pipeline.
pub const BITS_PER_SAMPLE: u16 = 16;

/// Candidate argv for `capture_command = "auto"`, in probe order.
pub fn auto_commands(sample_rate: u32) -> Vec<Vec<String>> {
    #[cfg(target_os = "macos")]
    {
        macos_auto_commands(sample_rate)
    }
    #[cfg(not(target_os = "macos"))]
    {
        linux_auto_commands(sample_rate)
    }
}

/// Linux candidate recorders (PipeWire / PulseAudio / ALSA).
pub fn linux_auto_commands(sample_rate: u32) -> Vec<Vec<String>> {
    let rate = sample_rate.to_string();
    vec![
        // PipeWire: WAV container on stdout (header stripped later).
        vec![
            "pw-record".into(),
            "--format=s16".into(),
            "--rate".into(),
            rate.clone(),
            "--channels=1".into(),
            "-".into(),
        ],
        // PulseAudio/PipeWire parec: raw PCM.
        vec![
            "parec".into(),
            "--raw".into(),
            "--format=s16le".into(),
            "--rate".into(),
            rate.clone(),
            "--channels=1".into(),
        ],
        // ALSA: raw PCM.
        vec![
            "arecord".into(),
            "-q".into(),
            "-t".into(),
            "raw".into(),
            "-f".into(),
            "S16_LE".into(),
            "-r".into(),
            rate,
            "-c".into(),
            "1".into(),
        ],
    ]
}

/// macOS CLI fallback recorders (used only outside native IMK host capture).
pub fn macos_auto_commands(sample_rate: u32) -> Vec<Vec<String>> {
    let rate = sample_rate.to_string();
    vec![
        // SoX `rec`: raw s16le mono PCM to stdout.
        vec![
            "rec".into(),
            "-q".into(),
            "-t".into(),
            "raw".into(),
            "-e".into(),
            "signed-integer".into(),
            "-b".into(),
            "16".into(),
            "-c".into(),
            "1".into(),
            "-r".into(),
            rate.clone(),
            "-".into(),
        ],
        // FFmpeg AVFoundation: raw s16le mono PCM to stdout.
        vec![
            "ffmpeg".into(),
            "-nostdin".into(),
            "-loglevel".into(),
            "error".into(),
            "-f".into(),
            "avfoundation".into(),
            "-i".into(),
            ":default".into(),
            "-ac".into(),
            "1".into(),
            "-ar".into(),
            rate,
            "-f".into(),
            "s16le".into(),
            "pipe:1".into(),
        ],
    ]
}

/// Resolves `voice.capture_command`: `"auto"` probes pw-record / parec /
/// arecord on `PATH`; anything else is an argv split on spaces (lets
/// tests stub capture with `cat fixture.wav`). `None` when `auto` finds
/// no recorder or the custom command is empty.
pub fn resolve_capture_command(command: &str, sample_rate: u32) -> Option<Vec<String>> {
    resolve_capture_command_with_target(command, sample_rate, None)
}

/// Like [`resolve_capture_command`], binding `pw-record --target` or
/// `parec --device` to an optional PipeWire AEC virtual source when provided.
pub fn resolve_capture_command_with_target(
    command: &str,
    sample_rate: u32,
    target_source: Option<&str>,
) -> Option<Vec<String>> {
    let trimmed = command.trim();
    if trimmed == "auto" {
        let mut argv = auto_commands(sample_rate)
            .into_iter()
            .find(|argv| find_in_path(&argv[0]).is_some())?;
        if let Some(src) = target_source.filter(|s| !s.trim().is_empty()) {
            if argv[0] == "pw-record" {
                argv.insert(1, "--latency=20ms".into());
                argv.insert(2, "--target".into());
                argv.insert(3, src.to_string());
            } else if argv[0] == "parec" {
                argv.insert(1, format!("--device={src}"));
            }
        }
        return Some(argv);
    }
    let argv: Vec<String> = trimmed.split_whitespace().map(String::from).collect();
    (!argv.is_empty()).then_some(argv)
}

/// First directory on `PATH` (or `extra_dirs`) containing an executable `name`.
pub fn find_in_path_or(name: &str, extra_dirs: &[&str]) -> Option<PathBuf> {
    if let Some(found) = find_in_path(name) {
        return Some(found);
    }
    if name.contains('/') {
        return None;
    }
    extra_dirs
        .iter()
        .filter(|dir| !dir.is_empty())
        .map(|dir| Path::new(dir).join(name))
        .find(|path| is_executable(path))
}

/// First directory on `PATH` containing an executable `name`.
pub fn find_in_path(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        return is_executable(Path::new(name)).then(|| PathBuf::from(name));
    }
    std::env::var_os("PATH")?
        .to_string_lossy()
        .split(':')
        .filter(|dir| !dir.is_empty())
        .map(|dir| Path::new(dir).join(name))
        .find(|path| is_executable(path))
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    !meta.is_dir() && is_executable_mode(&meta)
}

#[cfg(unix)]
fn is_executable_mode(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable_mode(_meta: &fs::Metadata) -> bool {
    false
}

/// Watchdog wake-up cadence: how long between `should_kill` checks.
const WATCHDOG_TICK: Duration = Duration::from_millis(100);

/// A running capture process. Fields are public so worker loops can
/// stream-read stdout and kill the process on stop; [`Drop`] guarantees
/// the child is reaped even on early error returns.
pub struct Recorder {
    /// The capture process, shared with the kill watchdog: a recorder
    /// that never writes a byte blocks `read` forever, and only the
    /// child's death (EOF on the pipe) can end that read.
    pub child: Arc<Mutex<Child>>,
    /// Its stdout pipe (raw audio stream).
    pub stdout: ChildStdout,
    /// Disarms and reaps the kill watchdog when taken, i.e. when the
    /// capture loop ended before the watchdog had to fire.
    watchdog: Option<Watchdog>,
    /// Whether the child has been killed *and* reaped already; guards
    /// against a second group kill after the pid could be recycled.
    reaped: bool,
}

/// The kill watchdog's disarm channel plus its thread: dropping the
/// channel ends the loop, joining the handle proves the thread is gone
/// before the library hosting it may be unloaded.
struct Watchdog {
    disarm: Sender<()>,
    handle: Option<std::thread::JoinHandle<()>>,
}

/// Spawns `argv` with stdout piped and stderr inherited (recorder
/// diagnostics go to the journal, not into the audio stream).
pub fn start(argv: &[String]) -> io::Result<Recorder> {
    let (child, stdout) = spawn(argv)?;
    Ok(Recorder {
        child,
        stdout,
        watchdog: None,
        reaped: false,
    })
}

/// [`start`] plus a kill watchdog. A recorder that never writes a byte
/// (wedged audio server, busy device, blocking custom command) blocks
/// `read` forever: the byte cap never fires with no bytes flowing and
/// the between-reads stop check never runs — only killing the child
/// (EOF on the pipe) ends the capture. The watchdog kills it at
/// `deadline` (the auto-stop bound) or as soon as `should_kill` returns
/// true (manual stop/cancel), whichever comes first, then exits; it
/// disarms itself when the returned [`Recorder`] is dropped first.
pub fn start_guarded(
    argv: &[String],
    deadline: Instant,
    should_kill: Arc<dyn Fn() -> bool + Send + Sync>,
) -> io::Result<Recorder> {
    let (child, stdout) = spawn(argv)?;
    let (tx, rx) = mpsc::channel::<()>();
    let watched = Arc::clone(&child);
    // Set by `stop` before it kills and reaps: once the child is reaped
    // its pid (== the process-group id) may be recycled, so the watchdog
    // must not group-kill past this point even if it already passed the
    // channel check when the tick expired.
    let armed = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let still_armed = Arc::clone(&armed);
    let spawn_watchdog = std::thread::Builder::new()
        .name("ior-recorder-watchdog".to_string())
        .spawn(move || loop {
            match rx.recv_timeout(WATCHDOG_TICK) {
                // Disarmed: the capture loop ended first.
                Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if !still_armed.load(std::sync::atomic::Ordering::Relaxed) {
                return;
            }
            if should_kill() || Instant::now() >= deadline {
                kill_child(&watched);
                return;
            }
        });
    if spawn_watchdog.is_err() {
        kill_child(&child);
        return Err(io::Error::other("recorder watchdog spawn failed"));
    }
    Ok(Recorder {
        child,
        stdout,
        watchdog: Some(Watchdog {
            disarm: tx,
            handle: Some(spawn_watchdog.expect("checked above")),
        }),
        reaped: false,
    })
}

/// Kills the child without reaping: the capture loop's `stop` (or the
/// `Drop`) reaps, exactly once, on its own thread.
fn kill_child(child: &Arc<Mutex<Child>>) {
    let mut guard = child
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    kill_process_tree(&mut guard);
}

/// SIGKILLs the recorder's whole process group, then the child itself.
/// A `sh -c` recorder's descendants inherit the stdout pipe write end
/// and would keep it open past a bare child kill, so the worker's
/// `read` would never see EOF. The group id is the child's pid (its own
/// group leader, see [`spawn`]); killing the group is safe while the
/// child is unreaped — the zombie leader pins the id — and `stop`
/// reaps only after its own group kill, with the watchdog disarmed.
fn kill_process_tree(child: &mut Child) {
    #[cfg(unix)]
    {
        // The child leads its own process group (see [`spawn`]); kill the
        // whole group so descendants holding the stdout pipe cannot keep
        // the worker's read blocked. BSD `/bin/kill` on macOS treats `--`
        // after `-KILL` as an illegal PID, whereas GNU procps-ng expects it.
        let pgid = format!("-{}", child.id());
        #[cfg(target_os = "macos")]
        let args = ["-KILL", pgid.as_str()];
        #[cfg(not(target_os = "macos"))]
        let args = ["-KILL", "--", pgid.as_str()];
        let _ = Command::new("kill")
            .args(args)
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
}

fn spawn(argv: &[String]) -> io::Result<(Arc<Mutex<Child>>, ChildStdout)> {
    // The recorder leads its own process group so `kill_process_tree`
    // can SIGKILL descendants too, without touching fcitx5's group.
    #[cfg(unix)]
    let mut command = {
        use std::os::unix::process::CommandExt;
        let mut command = command_for(argv);
        command.process_group(0);
        command
    };
    #[cfg(not(unix))]
    let mut command = command_for(argv);
    let mut child = command.spawn()?;
    let stdout = child.stdout.take().expect("stdout was piped");
    Ok((Arc::new(Mutex::new(child)), stdout))
}

fn command_for(argv: &[String]) -> Command {
    let mut command = Command::new(&argv[0]);
    command
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    command
}

/// Stops a recorder: kill (it would never exit on its own) and reap.
/// Disarms and joins the watchdog first, so no kill races the reap and
/// no watchdog thread outlives the recorder.
pub fn stop(recorder: &mut Recorder) {
    if let Some(watchdog) = recorder.watchdog.take() {
        drop(watchdog.disarm);
        if let Some(handle) = watchdog.handle {
            let _ = handle.join();
        }
    }
    if recorder.reaped {
        return;
    }
    recorder.reaped = true;
    let mut guard = recorder
        .child
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    kill_process_tree(&mut guard);
    let _ = guard.wait();
}

impl Drop for Recorder {
    fn drop(&mut self) {
        stop(self);
    }
}

/// Reads everything the recorder writes until EOF, `max_bytes`, or
/// `should_stop` returning true (silence included, so `auto` recorders
/// always produce chunks for the stop check to run).
pub fn read_all(
    recorder: &mut Recorder,
    max_bytes: usize,
    should_stop: Option<&dyn Fn() -> bool>,
) -> io::Result<Vec<u8>> {
    let mut pcm = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        if should_stop.is_some_and(|check| check()) {
            stop(recorder); // close the pipe; Drop would do it anyway
            break;
        }
        match recorder.stdout.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                pcm.extend_from_slice(&chunk[..n]);
                if pcm.len() >= max_bytes {
                    stop(recorder);
                    break;
                }
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(pcm)
}

/// [`read_all`] with time-sized snapshots: every `interval_bytes` of
/// captured audio the accumulated stream is handed to `on_interval` (the
/// live worker turns each snapshot into a provisional transcript). The
/// callback must stay cheap — the recorder's stdout pipe backs up while
/// it runs, so live ASR work happens on its own thread.
pub fn read_live<F>(
    recorder: &mut Recorder,
    max_bytes: usize,
    interval_bytes: usize,
    should_stop: Option<&dyn Fn() -> bool>,
    on_interval: F,
) -> io::Result<Vec<u8>>
where
    F: FnMut(&[u8]),
{
    read_live_with_chunks(
        recorder,
        max_bytes,
        interval_bytes,
        should_stop,
        on_interval,
        |_| {},
    )
}

/// Like [`read_live`], additionally invoking `on_chunk` on every raw read slice
/// so real-time audio meters can track microphone energy without blocking.
pub fn read_live_with_chunks<F, C>(
    recorder: &mut Recorder,
    max_bytes: usize,
    interval_bytes: usize,
    should_stop: Option<&dyn Fn() -> bool>,
    mut on_interval: F,
    mut on_chunk: C,
) -> io::Result<Vec<u8>>
where
    F: FnMut(&[u8]),
    C: FnMut(&[u8]),
{
    let interval = interval_bytes.max(1);
    let mut next_snapshot = interval;
    let mut pcm = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        if should_stop.is_some_and(|check| check()) {
            stop(recorder);
            break;
        }
        match recorder.stdout.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let slice = &chunk[..n];
                on_chunk(slice);
                pcm.extend_from_slice(slice);
                while interval_bytes != usize::MAX && pcm.len() >= next_snapshot {
                    on_interval(&pcm);
                    next_snapshot = next_snapshot.saturating_add(interval);
                }
                if pcm.len() >= max_bytes {
                    stop(recorder);
                    break;
                }
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(pcm)
}

/// Wraps raw s16le mono PCM into a canonical 44-byte WAV header.
pub fn wav_bytes(pcm: &[u8], sample_rate: u32) -> Vec<u8> {
    let data_len = pcm.len() as u32;
    let block_align = CHANNELS * BITS_PER_SAMPLE / 8;
    let byte_rate = sample_rate * u32::from(block_align);
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&CHANNELS.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&BITS_PER_SAMPLE.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(pcm);
    out
}

/// Strips a canonical 44-byte WAV header (`pw-record` output); any other
/// stream is assumed raw PCM and passed through unchanged.
pub fn strip_wav_header(stream: &[u8]) -> Result<&[u8], String> {
    let is_wav = stream.len() >= 44
        && &stream[0..4] == b"RIFF"
        && &stream[8..12] == b"WAVE"
        && &stream[36..40] == b"data";
    if is_wav {
        Ok(&stream[44..])
    } else if stream.len() >= 12 && &stream[0..4] == b"RIFF" {
        Err("RIFF stream without a canonical data chunk at byte 36".to_string())
    } else {
        Ok(stream)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[test]
    fn auto_commands_carry_the_sample_rate() {
        let linux = linux_auto_commands(16_000);
        assert_eq!(linux.len(), 3);
        assert!(linux[0].contains(&"-".to_string()), "pw-record to stdout");
        for candidate in linux {
            assert!(
                candidate.iter().any(|arg| arg == "16000"),
                "rate missing: {candidate:?}"
            );
        }
        let macos = macos_auto_commands(16_000);
        assert_eq!(macos.len(), 2);
        for candidate in macos {
            assert!(
                candidate.iter().any(|arg| arg == "16000"),
                "macos rate missing: {candidate:?}"
            );
        }
    }

    /// A recorder that never writes a byte and never exits: without the
    /// kill watchdog, `read` would block forever (no bytes means no byte
    /// cap, and the stop check only runs between reads).
    fn silent_recorder_argv() -> Vec<String> {
        vec!["sleep".into(), "30".into()]
    }

    #[test]
    fn guarded_recorder_deadline_ends_a_silent_capture() {
        let mut recorder = start_guarded(
            &silent_recorder_argv(),
            Instant::now() + Duration::from_millis(300),
            Arc::new(|| false),
        )
        .expect("spawn sleep");
        let pcm = read_all(&mut recorder, 1 << 20, None).expect("read");
        assert!(pcm.is_empty(), "sleep writes no audio");
        // Dead and reaped: a second reap reports the same exit.
        let mut guard = recorder
            .child
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let status = guard.wait().expect("reap");
        assert!(!status.success(), "sleep 30 must have been killed");
    }

    #[test]
    fn guarded_recorder_kill_signal_ends_a_silent_capture() {
        let kill = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = Arc::clone(&kill);
        let mut recorder = start_guarded(
            &silent_recorder_argv(),
            Instant::now() + Duration::from_secs(60),
            Arc::new(move || flag.load(std::sync::atomic::Ordering::Relaxed)),
        )
        .expect("spawn sleep");
        kill.store(true, std::sync::atomic::Ordering::Relaxed);
        let pcm = read_all(&mut recorder, 1 << 20, None).expect("read");
        assert!(pcm.is_empty());
    }

    #[test]
    fn stop_ends_a_read_blocked_on_a_grandchild_writer() {
        // `sleep` here is the recorder's *grandchild* and inherits the
        // stdout pipe write end: killing only `sh` (the old behavior)
        // left the pipe open, so the worker's `read` blocked forever —
        // no EOF, no byte cap, no stop check. The group kill must reach
        // both processes for the EOF the capture loop needs.
        let argv: Vec<String> = ["sh", "-c", "printf x; sleep 30"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let mut recorder = start_guarded(
            &argv,
            Instant::now() + Duration::from_secs(60),
            Arc::new(move || flag.load(std::sync::atomic::Ordering::Relaxed)),
        )
        .expect("spawn sh");
        let (done_tx, done_rx) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            let pcm = read_all(&mut recorder, 1 << 20, None).expect("read");
            let _ = done_tx.send(pcm);
        });
        std::thread::sleep(Duration::from_millis(300)); // let the read block
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let pcm = done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("group kill must EOF the pipe promptly");
        reader.join().expect("reader thread");
        assert_eq!(pcm, b"x");
    }

    #[test]
    fn double_stop_is_harmless() {
        // stop() then Drop (read_all calls stop, Drop calls it again):
        // the second pass must be a no-op, never a second group kill
        // against a possibly recycled pid.
        let mut recorder = start(&silent_recorder_argv()).expect("spawn sleep");
        stop(&mut recorder);
        stop(&mut recorder);
    }

    #[test]
    fn custom_capture_commands_split_on_spaces() {
        assert_eq!(
            resolve_capture_command("  cat /tmp/fixture.pcm  ", 16_000),
            Some(vec!["cat".to_string(), "/tmp/fixture.pcm".to_string()])
        );
        assert_eq!(resolve_capture_command("   ", 16_000), None);
    }

    #[test]
    fn wav_header_roundtrips() {
        let pcm = vec![1u8, 2, 3, 4, 5, 6, 7, 8];
        let wav = wav_bytes(&pcm, 16_000);
        assert_eq!(wav.len(), 44 + pcm.len());
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[36..40], b"data");
        // RIFF size, fmt fields, data size — all little-endian.
        assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()), 36 + 8);
        assert_eq!(u16::from_le_bytes(wav[22..24].try_into().unwrap()), 1);
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u16::from_le_bytes(wav[34..36].try_into().unwrap()), 16);
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 8);
        assert_eq!(strip_wav_header(&wav).unwrap(), pcm.as_slice());
    }

    #[test]
    fn non_wav_streams_pass_through_untouched() {
        let raw = vec![9u8, 9, 9];
        assert_eq!(strip_wav_header(&raw).unwrap(), raw.as_slice());
        // RIFF without the canonical layout is an error, not a passthrough.
        let mut broken = vec![0u8; 44];
        broken[0..4].copy_from_slice(b"RIFF");
        assert!(strip_wav_header(&broken).is_err());
    }

    static SEQ: AtomicU32 = AtomicU32::new(0);

    fn unique_temp_path() -> PathBuf {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "ior-voice-capture-{}-{seq}.pcm",
            std::process::id()
        ))
    }

    #[test]
    fn recorder_streams_a_stubbed_file_to_eof() {
        let path = unique_temp_path();
        let pcm: Vec<u8> = (0..1024u32).map(|n| n as u8).collect();
        fs::write(&path, &pcm).expect("write fixture");
        let argv = ["cat".to_string(), path.to_string_lossy().into_owned()];
        let mut recorder = start(&argv).expect("spawn cat");
        let stream = read_all(&mut recorder, usize::MAX, None).expect("read stdout");
        assert_eq!(stream, pcm);
        drop(recorder); // kills + reaps (cat already exited)

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn read_all_honours_the_stop_check() {
        let path = unique_temp_path();
        fs::write(&path, b"").expect("touch fixture");
        // yes(1) never EOFs: only the stop check (or the cap) can end it.
        let argv = ["yes".to_string(), "ior".to_string()];
        let mut recorder = start(&argv).expect("spawn yes");
        let stream = read_all(&mut recorder, usize::MAX, Some(&|| true)).expect("read");
        assert!(stream.is_empty(), "stopped before any read");
        drop(recorder);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn read_all_stops_at_the_byte_cap() {
        let path = unique_temp_path();
        let pcm = vec![0xABu8; 4096];
        fs::write(&path, &pcm).expect("write fixture");
        let argv = ["cat".to_string(), path.to_string_lossy().into_owned()];
        let mut recorder = start(&argv).expect("spawn cat");
        let stream = read_all(&mut recorder, 1024, None).expect("read stdout");
        assert!(stream.len() >= 1024 && stream.len() < 4096 + 8192);
        drop(recorder);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn read_live_snapshots_the_accumulated_stream() {
        let path = unique_temp_path();
        let pcm = vec![0xCDu8; 4096];
        fs::write(&path, &pcm).expect("write fixture");
        let argv = ["cat".to_string(), path.to_string_lossy().into_owned()];
        let mut recorder = start(&argv).expect("spawn cat");
        let mut snapshots = Vec::new();
        let stream = read_live(&mut recorder, usize::MAX, 1024, None, |chunk| {
            snapshots.push(chunk.len());
        })
        .expect("read stdout");
        assert_eq!(stream, pcm);
        assert_eq!(
            snapshots, [4096; 4],
            "cat emits one read; thresholds still pace callbacks"
        );
        drop(recorder);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn read_live_honours_stop_and_the_byte_cap() {
        let path = unique_temp_path();
        fs::write(&path, b"").expect("touch fixture");
        let argv = ["yes".to_string(), "ior".to_string()];
        let mut recorder = start(&argv).expect("spawn yes");
        let stream = read_live(&mut recorder, usize::MAX, 1024, Some(&|| true), |_| {
            panic!("a stopped recorder must not snapshot");
        })
        .expect("read");
        assert!(stream.is_empty());
        drop(recorder);

        let path = unique_temp_path();
        let pcm = vec![0xEFu8; 4096];
        fs::write(&path, &pcm).expect("write fixture");
        let argv = ["cat".to_string(), path.to_string_lossy().into_owned()];
        let mut recorder = start(&argv).expect("spawn cat");
        let mut snapshots = 0;
        let stream =
            read_live(&mut recorder, 2048, 1024, None, |_| snapshots += 1).expect("read stdout");
        assert_eq!(stream.len(), 4096);
        assert_eq!(
            snapshots, 4,
            "the cap is checked after the read that crossed it"
        );
        drop(recorder);

        let _ = fs::remove_file(&path);
    }
}
