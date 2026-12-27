//! The memory that the process has used.

use std::sync::atomic::{AtomicU64, Ordering};

/// The peak resident set size of the process in bytes; 0 when the system
/// does not tell. The read is expensive (from 155 microseconds to some
/// milliseconds on Linux), so it happens at most once each 100 ms of wall
/// time, and it never takes more than one part in `READ_SHARE` of the time.
/// The calls in between give the last read value without a read. So a memory
/// stop can come later than the crossing of the limit: by the time between
/// two reads, plus the gap to the next check site.
/// Each call is counted as a `memory_check` event; the read time is exact
/// (not sampled) and covers the reads only.
pub fn peak_rss_bytes() -> u64 {
    let ms = now_ms();
    if ms < NEXT_READ_MS.load(Ordering::Relaxed) {
        crate::probe::count(crate::probe::Event::MemoryCheck);
        return LAST_RSS.load(Ordering::Relaxed);
    }
    let t0 = std::time::Instant::now();
    let v = peak_rss_bytes_now();
    let took = t0.elapsed();
    crate::probe::add_ns(crate::probe::Event::MemoryCheck, took.as_nanos() as u64);
    let gate = GATE_MS.max(took.as_micros() as u64 * READ_SHARE / 1000);
    NEXT_READ_MS.store(ms + gate, Ordering::Relaxed);
    LAST_RSS.store(v, Ordering::Relaxed);
    v
}

const GATE_MS: u64 = 100;
const READ_SHARE: u64 = 100;

static NEXT_READ_MS: AtomicU64 = AtomicU64::new(0);
static LAST_RSS: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    use std::sync::OnceLock;
    static T0: OnceLock<std::time::Instant> = OnceLock::new();
    T0.get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis() as u64
}

/// The peak memory of a running process in bytes, counted from the start of its
/// program. Only Linux tells it. There the numbers of `getrusage` and `wait4`
/// are no replacement: they begin with the memory of the process that started
/// the program.
pub fn peak_of(process: u32) -> Option<u64> {
    let status = std::fs::read_to_string(format!("/proc/{process}/status")).ok()?;
    let peak = status.lines().find_map(|l| l.strip_prefix("VmHWM:"))?;
    let kilobytes: u64 = peak.split_whitespace().next()?.parse().ok()?;
    Some(kilobytes * 1024)
}

fn peak_rss_bytes_now() -> u64 {
    if let Some(peak) = peak_of(std::process::id()) {
        return peak;
    }
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    let r = unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
    if r != 0 {
        return 0;
    }
    let v = ru.ru_maxrss as u64;
    // macOS reports bytes, the other systems kilobytes
    if cfg!(target_os = "macos") {
        v
    } else {
        v * 1024
    }
}
