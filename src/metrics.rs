use super::*;
use dostoevsky_core::sketch::{HyperLogLog, LatencyHistogram};
use std::sync::{LazyLock, Mutex};
struct Stats {
    sent: LatencyHistogram,
    read: LatencyHistogram,
    distinct: HyperLogLog,
}
static STATS: LazyLock<Mutex<Stats>> = LazyLock::new(|| {
    Mutex::new(Stats {
        sent: LatencyHistogram::new(),
        read: LatencyHistogram::new(),
        distinct: HyperLogLog::new(10).unwrap(),
    })
});
pub fn observe(path: &str, v: &V, start: std::time::Instant) {
    let duration = start.elapsed().as_nanos() as i64;
    if path.ends_with("/send") {
        let mut s = STATS.lock().unwrap();
        s.sent.observe(duration);
        if let Some(to) = v["to"].as_str() {
            s.distinct.add(to.as_bytes())
        }
        if let Some(list) = v["recipients"].as_array() {
            for a in list.iter().filter_map(V::as_str) {
                s.distinct.add(a.as_bytes())
            }
        }
    } else if path.contains("/message/") {
        STATS.lock().unwrap().read.observe(duration);
    }
}
pub fn snapshot() -> V {
    let s = STATS.lock().unwrap();
    let sample = |h: &LatencyHistogram| json!({"count":h.count(),"p95_upper_ms":h.percentile_upper(95).unwrap_or_default() as f64/1e6});
    json!({"successful_sends":sample(&s.sent),"successful_body_reads":sample(&s.read),"estimated_recipient_mailboxes":s.distinct.estimate().round()})
}
