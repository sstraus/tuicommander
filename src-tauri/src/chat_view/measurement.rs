//! Opt-in measurements for chat view parsing and snapshot replay.

use super::*;
use std::time::Duration;

// Measures replay on an already-bound view; excludes transcript I/O and HTTP transport.
#[test]
#[ignore = "Opt-in full-ring snapshot latency measurement"]
fn chat_view_ring_snapshot_measurement() {
    const WARMUPS: usize = 5;
    const SAMPLES: usize = 50;
    const UPDATE_BYTES: usize = 2_096;

    let mut log = ViewLog::new(MAX_LOG_ENTRIES, MAX_LOG_BYTES);
    for seq in 0..=MAX_LOG_ENTRIES {
        let prefix = format!("{seq:04} ");
        let update = |text: String| {
            serde_json::json!({
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": text }
            })
        };
        let overhead = update(prefix.clone()).to_string().len();
        log.push(update(prefix + &"x".repeat(UPDATE_BYTES - overhead)));
    }
    assert_eq!(log.entries.len(), MAX_LOG_ENTRIES);
    assert_eq!(log.bytes, MAX_LOG_ENTRIES * UPDATE_BYTES);
    assert_eq!(log.first_seq, 1);

    let (epoch, tail) = (log.epoch, log.next_seq);
    let log = Mutex::new(log);
    let cases = [
        ("attach", None, 0, true, MAX_LOG_ENTRIES),
        ("reconnect_tail", Some(epoch), tail, false, 0),
        ("reconnect_suffix", Some(epoch), tail - 100, false, 100),
        ("reconnect_stale", Some(epoch), 0, true, MAX_LOG_ENTRIES),
    ];
    for (case, client_epoch, from_seq, expected_reset, expected_updates) in cases {
        let (mut waits, mut holds, mut totals) = (Vec::new(), Vec::new(), Vec::new());
        let mut response_bytes = 0;
        for i in 0..WARMUPS + SAMPLES {
            let start = Instant::now();
            let guard = log.lock();
            let acquired = Instant::now();
            let (reset, updates) = guard.since(client_epoch, from_seq);
            let snapshot = ChatViewSnapshot {
                epoch: guard.epoch,
                next_seq: guard.next_seq,
                reset,
                updates,
                unknown_rows: 0,
                malformed_rows: 0,
                pending_texts: Vec::new(),
            };
            drop(guard);
            let released = Instant::now();
            let encoded = serde_json::to_vec(&snapshot).expect("serialize snapshot");
            let total = start.elapsed();
            assert_eq!(snapshot.reset, expected_reset);
            assert_eq!(snapshot.updates.len(), expected_updates);
            response_bytes = encoded.len();
            if i >= WARMUPS {
                waits.push(acquired.duration_since(start));
                holds.push(released.duration_since(acquired));
                totals.push(total);
            }
        }
        for (metric, mut values) in [("wait", waits), ("hold", holds), ("replay", totals)] {
            values.sort_unstable();
            let micros = |duration: Duration| duration.as_secs_f64() * 1_000_000.0;
            let percentile = |p: usize| micros(values[(SAMPLES * p).div_ceil(100) - 1]);
            println!(
                "CHAT_RING case={case} metric={metric} samples={SAMPLES} response_bytes={response_bytes} p50_us={:.3} p95_us={:.3} max_us={:.3}",
                percentile(50),
                percentile(95),
                micros(values[SAMPLES - 1]),
            );
        }
    }
}

#[cfg(unix)]
fn peak_rss_bytes() -> u64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: getrusage writes a correctly aligned rusage for this process.
    assert_eq!(
        unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) },
        0
    );
    // SAFETY: successful getrusage initialized usage.
    let peak = u64::try_from(unsafe { usage.assume_init() }.ru_maxrss).unwrap();
    if cfg!(target_os = "macos") {
        peak
    } else {
        peak * 1024
    }
}

// Catches: the real reader/adapter/log path produces empty snapshots or exceeds its retained byte budget.
#[test]
#[cfg(unix)]
#[ignore = "Requires TUIC_CHAT_TRANSCRIPT: an authorized real Claude JSONL file, read-only"]
fn view_real_transcript_throughput() {
    let path =
        PathBuf::from(std::env::var_os("TUIC_CHAT_TRANSCRIPT").expect("set TUIC_CHAT_TRANSCRIPT"));
    let bytes = std::fs::metadata(&path).expect("source metadata").len();
    let mut attached = View::for_agent(Agent::Claude, path.clone(), MAX_LOG_ENTRIES, MAX_LOG_BYTES);
    let start = Instant::now();
    attached
        .advance(TAIL_WINDOW_BYTES)
        .expect("read production attach window");
    let (_, updates) = attached.log.since(None, 0);
    let attach = start.elapsed();
    let attach_peak = peak_rss_bytes();
    assert!(
        !updates.is_empty(),
        "real transcript produced no attach snapshot"
    );
    drop(updates);
    // Hold the file's complete contents through the same path for the full
    // throughput measurement. Production attaches use only the 2 MiB window.
    let mut full = View::for_agent(Agent::Claude, path, MAX_LOG_ENTRIES, MAX_LOG_BYTES);
    let start = Instant::now();
    full.advance(bytes).expect("read full real transcript");
    let (_, updates) = full.log.since(None, 0);
    let elapsed = start.elapsed();
    assert!(
        !updates.is_empty(),
        "real transcript produced no full snapshot"
    );
    assert!(
        full.log.bytes <= 4 * 1024 * 1024,
        "retained log exceeds its production byte budget"
    );
    println!(
        "CHAT_VIEW_MEASUREMENT source_bytes={bytes} attach_window_bytes={} attach_ms={:.3} attach_peak_rss_bytes={attach_peak} full_ms={:.3} full_mib_per_second={:.3} full_peak_rss_bytes={} updates={} retained_entries={} retained_bytes={} unknown_rows={} malformed_rows={}",
        TAIL_WINDOW_BYTES,
        attach.as_secs_f64() * 1000.0,
        elapsed.as_secs_f64() * 1000.0,
        bytes as f64 / 1048576.0 / elapsed.as_secs_f64(),
        peak_rss_bytes(),
        full.log.next_seq,
        full.log.entries.len(),
        full.log.bytes,
        full.adapter.stats().unknown_rows,
        full.adapter.stats().malformed_rows
    );
}
