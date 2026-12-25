//! The pacing of the stream (#723): operation `i` is due at `i / rate` seconds after the start, plus the untimed work done so far (probes,
//! checkpoints), which moves the schedule. A late operation counts the time it waited: its latency runs from the due time, not from the call.
use std::time::{Duration, Instant};

pub struct Pacer {
    t1: Instant,
    rate: f64,
    shift: Duration,
    due: Duration,
}
impl Pacer {
    /// `rate` in operations per second; 0 or below is unpaced (every operation is due at once, latency is the service time)
    pub fn start(rate: f64) -> Pacer {
        Pacer {
            t1: Instant::now(),
            rate,
            shift: Duration::ZERO,
            due: Duration::ZERO,
        }
    }
    fn after_start(&self, i: usize) -> Duration {
        if self.rate > 0.0 {
            Duration::from_secs_f64(i as f64 / self.rate) + self.shift
        } else {
            Duration::ZERO
        }
    }
    /// When operation `i` is due; None when unpaced.
    pub fn due_at(&self, i: usize) -> Option<Instant> {
        (self.rate > 0.0).then(|| self.t1 + self.after_start(i))
    }
    /// Sleeps until operation `i` (1-based) is due.
    pub fn wait_for(&mut self, i: usize) {
        self.due = self.after_start(i);
        if self.rate > 0.0
            && let Some(wait) = (self.t1 + self.due).checked_duration_since(Instant::now())
        {
            std::thread::sleep(wait);
        }
    }
    /// The latency of the operation just done, in microseconds, from its due time; `service_us` when unpaced.
    pub fn latency_us(&self, service_us: u64) -> u64 {
        if self.rate > 0.0 {
            self.t1.elapsed().saturating_sub(self.due).as_micros() as u64
        } else {
            service_us
        }
    }
    /// Work that is not part of the measure (a probe, a checkpoint) moves every later due time by its length.
    pub fn untimed(&mut self, d: Duration) {
        self.shift += d;
    }
    pub fn shift(&self) -> Duration {
        self.shift
    }
    pub fn elapsed(&self) -> Duration {
        self.t1.elapsed()
    }
    pub fn paced(&self) -> bool {
        self.rate > 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paced_operation_waits_for_its_due_time() {
        let t = Instant::now();
        let mut p = Pacer::start(100.0); // 10 ms apart
        p.wait_for(3);
        let waited = t.elapsed();
        assert!(waited >= Duration::from_millis(30), "{waited:?}");
        // only the lateness counts: a scheduler may wake the thread late, never early, and the lateness is what is left of the wait
        let late = p.latency_us(5);
        assert!(
            late as u128 <= (p.elapsed() - Duration::from_millis(30)).as_micros() + 1,
            "{late} us"
        );
    }
    #[test]
    fn late_operation_counts_its_wait_and_untimed_work_moves_the_schedule() {
        let mut p = Pacer::start(1000.0);
        p.wait_for(1);
        std::thread::sleep(Duration::from_millis(20));
        assert!(p.latency_us(1) >= 18_000);
        p.untimed(Duration::from_millis(100));
        p.wait_for(2); // due at 2 ms + 100 ms
        assert!(p.elapsed() >= Duration::from_millis(100));
    }
    #[test]
    fn unpaced_latency_is_the_service_time() {
        let mut p = Pacer::start(0.0);
        p.wait_for(1);
        assert_eq!(p.latency_us(1234), 1234);
    }
}
