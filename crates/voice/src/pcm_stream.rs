//! In-process PCM audio stream for native host capture (e.g. macOS
//! `AVAudioEngine` pushing 16 kHz s16le mono bytes across the C ABI).
//!
//! Pure standard-library channel (`Mutex` + `Condvar`), zero external
//! dependencies, no `unsafe`. The reader polls `should_stop` and
//! `deadline` on short condvar waits so a silent or wedged host
//! microphone can never hang the voice worker thread.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Poll cadence while waiting for the host to push PCM chunks.
const WAIT_TICK: Duration = Duration::from_millis(50);

struct Queue {
    chunks: VecDeque<Vec<u8>>,
    closed: bool,
    error: Option<String>,
}

/// Producer handle held by the host runtime (thread-safe, cloneable).
#[derive(Clone)]
pub struct PcmFeed {
    inner: Arc<(Mutex<Queue>, Condvar)>,
}

/// Consumer handle moved into the voice worker thread.
pub struct PcmReader {
    inner: Arc<(Mutex<Queue>, Condvar)>,
}

/// Creates a connected `(feed, reader)` pair for one voice recording.
pub fn channel() -> (PcmFeed, PcmReader) {
    let inner = Arc::new((
        Mutex::new(Queue {
            chunks: VecDeque::new(),
            closed: false,
            error: None,
        }),
        Condvar::new(),
    ));
    (
        PcmFeed {
            inner: Arc::clone(&inner),
        },
        PcmReader { inner },
    )
}

/// Appends raw PCM bytes from the host microphone callback. Returns
/// `false` once the stream has been closed (caller may stop capturing).
pub fn push(feed: &PcmFeed, bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    let (lock, cvar) = &*feed.inner;
    let mut queue = lock.lock().unwrap_or_else(|e| e.into_inner());
    if queue.closed {
        return false;
    }
    queue.chunks.push_back(bytes.to_vec());
    cvar.notify_one();
    true
}

/// Signals normal end-of-stream (host stopped recording).
pub fn close(feed: &PcmFeed) {
    let (lock, cvar) = &*feed.inner;
    let mut queue = lock.lock().unwrap_or_else(|e| e.into_inner());
    queue.closed = true;
    cvar.notify_all();
}

/// Signals a host capture failure (e.g. microphone permission denied).
pub fn fail(feed: &PcmFeed, message: String) {
    let (lock, cvar) = &*feed.inner;
    let mut queue = lock.lock().unwrap_or_else(|e| e.into_inner());
    if queue.error.is_none() {
        queue.error = Some(message);
    }
    queue.closed = true;
    cvar.notify_all();
}

/// Reads chunks until EOF, `max_bytes`, `deadline`, or `should_stop`.
pub fn read_all(
    reader: &mut PcmReader,
    max_bytes: usize,
    deadline: Instant,
    should_stop: Option<&dyn Fn() -> bool>,
) -> Result<Vec<u8>, String> {
    read_live(reader, max_bytes, usize::MAX, deadline, should_stop, |_| {})
}

/// Like [`read_all`], invoking `on_interval` each time the accumulated
/// byte count crosses another multiple of `interval_bytes`.
pub fn read_live<F>(
    reader: &mut PcmReader,
    max_bytes: usize,
    interval_bytes: usize,
    deadline: Instant,
    should_stop: Option<&dyn Fn() -> bool>,
    on_interval: F,
) -> Result<Vec<u8>, String>
where
    F: FnMut(&[u8]),
{
    read_live_with_chunks(
        reader,
        max_bytes,
        interval_bytes,
        deadline,
        should_stop,
        on_interval,
        |_| {},
    )
}

/// Like [`read_live`], additionally invoking `on_chunk` on every received PCM
/// chunk for lock-free real-time level metering.
pub fn read_live_with_chunks<F, C>(
    reader: &mut PcmReader,
    max_bytes: usize,
    interval_bytes: usize,
    deadline: Instant,
    should_stop: Option<&dyn Fn() -> bool>,
    mut on_interval: F,
    mut on_chunk: C,
) -> Result<Vec<u8>, String>
where
    F: FnMut(&[u8]),
    C: FnMut(&[u8]),
{
    let interval = interval_bytes.max(1);
    let mut next_snapshot = interval;
    let mut pcm = Vec::new();
    let (lock, cvar) = &*reader.inner;

    loop {
        if should_stop.is_some_and(|check| check()) || Instant::now() >= deadline {
            close_from_reader(lock, cvar);
            break;
        }
        let mut queue = lock.lock().unwrap_or_else(|e| e.into_inner());
        while queue.chunks.is_empty() && !queue.closed {
            if should_stop.is_some_and(|check| check()) || Instant::now() >= deadline {
                queue.closed = true;
                cvar.notify_all();
                return Ok(pcm);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            let wait = remaining.min(WAIT_TICK);
            let (guard, _) = cvar
                .wait_timeout(queue, wait)
                .unwrap_or_else(|e| e.into_inner());
            queue = guard;
        }
        if let Some(chunk) = queue.chunks.pop_front() {
            drop(queue);
            on_chunk(&chunk);
            pcm.extend_from_slice(&chunk);
            while interval_bytes != usize::MAX && pcm.len() >= next_snapshot {
                on_interval(&pcm);
                next_snapshot = next_snapshot.saturating_add(interval);
            }
            if pcm.len() >= max_bytes {
                close_from_reader(lock, cvar);
                break;
            }
            continue;
        }
        if let Some(err) = queue.error.take() {
            return Err(err);
        }
        break; // closed and drained
    }
    Ok(pcm)
}

/// Reads a single pushed chunk with `timeout`, returning `Ok(Some(chunk))`
/// (empty vec on timeout so callers can poll control flags), `Ok(None)` on
/// clean close / `should_stop`, or `Err(msg)` on host capture failure.
pub fn read_chunk(
    reader: &mut PcmReader,
    timeout: Duration,
    should_stop: Option<&dyn Fn() -> bool>,
) -> Result<Option<Vec<u8>>, String> {
    let (lock, cvar) = &*reader.inner;
    if should_stop.is_some_and(|check| check()) {
        close_from_reader(lock, cvar);
        return Ok(None);
    }
    let mut queue = lock.lock().unwrap_or_else(|e| e.into_inner());
    if queue.chunks.is_empty() && !queue.closed {
        let (guard, _) = cvar
            .wait_timeout(queue, timeout.min(WAIT_TICK))
            .unwrap_or_else(|e| e.into_inner());
        queue = guard;
    }
    if let Some(chunk) = queue.chunks.pop_front() {
        return Ok(Some(chunk));
    }
    if let Some(err) = queue.error.take() {
        return Err(err);
    }
    if queue.closed || should_stop.is_some_and(|check| check()) {
        queue.closed = true;
        cvar.notify_all();
        return Ok(None);
    }
    Ok(Some(Vec::new()))
}

fn close_from_reader(lock: &Mutex<Queue>, cvar: &Condvar) {
    let mut queue = lock.lock().unwrap_or_else(|e| e.into_inner());
    queue.closed = true;
    cvar.notify_all();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn streams_chunks_and_triggers_live_intervals() {
        let (feed, mut reader) = channel();
        let producer = std::thread::spawn(move || {
            assert!(push(&feed, &[1u8; 600]));
            assert!(push(&feed, &[2u8; 600]));
            close(&feed);
        });
        let mut seen = Vec::new();
        let pcm = read_live(
            &mut reader,
            10_000,
            500,
            Instant::now() + Duration::from_secs(5),
            None,
            |buf| seen.push(buf.len()),
        )
        .expect("read");
        producer.join().expect("producer");
        assert_eq!(pcm.len(), 1200);
        assert_eq!(seen, vec![600, 1200]);
    }

    #[test]
    fn stops_on_max_bytes_and_notifies_producer() {
        let (feed, mut reader) = channel();
        assert!(push(&feed, &[0xAA; 1024]));
        assert!(push(&feed, &[0xBB; 1024]));
        let pcm = read_all(
            &mut reader,
            1000,
            Instant::now() + Duration::from_secs(5),
            None,
        )
        .expect("read");
        assert_eq!(pcm.len(), 1024);
        assert!(!push(&feed, &[0xCC; 16]), "closed once cap is hit");
    }

    #[test]
    fn silent_stream_ends_at_deadline_and_stop_signal() {
        let (_feed, mut reader) = channel();
        let pcm = read_all(
            &mut reader,
            10_000,
            Instant::now() + Duration::from_millis(120),
            None,
        )
        .expect("deadline read");
        assert!(pcm.is_empty());

        let (_feed2, mut reader2) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let kicker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            flag.store(true, Ordering::Relaxed);
        });
        let pcm2 = read_all(
            &mut reader2,
            10_000,
            Instant::now() + Duration::from_secs(5),
            Some(&|| stop.load(Ordering::Relaxed)),
        )
        .expect("stopped read");
        kicker.join().expect("kicker");
        assert!(pcm2.is_empty());
    }

    #[test]
    fn host_error_propagates_to_reader() {
        let (feed, mut reader) = channel();
        fail(&feed, "microphone permission denied".to_string());
        let err = read_all(
            &mut reader,
            10_000,
            Instant::now() + Duration::from_secs(5),
            None,
        )
        .unwrap_err();
        assert_eq!(err, "microphone permission denied");
    }
}
