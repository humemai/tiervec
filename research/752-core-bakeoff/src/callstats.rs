//! What the driver does around a timed call so that its own waits are not the library's, and what it notes about the call so that a stall
//! can be explained. A row of the mapped pool that is not in memory costs a major page fault, milliseconds of it, when it is first read: the
//! driver reads it before the timer starts and reports that read apart. About the call itself it notes how many took over 2 ms, the major
//! faults of the calling thread, and the time that thread waited for a CPU.
use bakeoff_stream::score::pct;
use serde_json::{Value, json};
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::time::Instant;

const SLOW_US: u64 = 2000;

/// The calling thread's major faults and run-queue wait so far.
pub struct Thread {
    sched: Option<File>,
}
#[derive(Clone, Copy, Default)]
pub struct Mark {
    major_faults: u64,
    runq_wait_ns: u64,
}
impl Thread {
    /// Of the thread that calls this: use it on that thread only.
    pub fn this() -> Thread {
        Thread {
            sched: File::open("/proc/thread-self/schedstat").ok(),
        }
    }
    pub fn mark(&self) -> Mark {
        // struct rusage of 64-bit Linux: two timevals, then fourteen longs of which the sixth is ru_majflt
        #[repr(C)]
        struct Usage {
            times: [i64; 4],
            longs: [i64; 14],
        }
        unsafe extern "C" {
            fn getrusage(who: i32, usage: *mut Usage) -> i32;
        }
        const RUSAGE_THREAD: i32 = 1;
        let mut u = Usage {
            times: [0; 4],
            longs: [0; 14],
        };
        // SAFETY: a struct rusage
        unsafe { getrusage(RUSAGE_THREAD, &mut u) };
        let mut buf = [0u8; 96];
        // "time on a CPU, time waiting for one, slices", in nanoseconds; a read at offset 0 makes the file anew
        let runq_wait_ns = self
            .sched
            .as_ref()
            .and_then(|f| f.read_at(&mut buf, 0).ok())
            .and_then(|n| {
                std::str::from_utf8(&buf[..n])
                    .ok()?
                    .split_whitespace()
                    .nth(1)?
                    .parse()
                    .ok()
            })
            .unwrap_or(0);
        Mark {
            major_faults: u.longs[5] as u64,
            runq_wait_ns,
        }
    }
}

/// Reads every page that `v` lies on.
pub fn touch(v: &[f32]) {
    for x in v.iter().step_by(1024).chain(v.last()) {
        // SAFETY: a reference is valid to read
        unsafe { std::ptr::read_volatile(x) };
    }
}

/// The vector a call is given, made ready before its timer: copied into `own`, or, for an adapter that keeps the pointer it is given
/// (`borrows_vectors`), only read in, since a copy would not outlive the call.
pub fn ready<'a>(v: &'a [f32], borrows: bool, own: &'a mut Vec<f32>) -> &'a [f32] {
    if borrows {
        touch(v);
        v
    } else {
        own.clear();
        own.extend_from_slice(v);
        own
    }
}

/// The figures of one class of operations.
#[derive(Default)]
pub struct Calls {
    over_2ms: u64,
    major_faults: u64,
    runq_wait_ns: u64,
    runq_wait_max_ns: u64,
    over_2ms_with_major_fault: u64,
    over_2ms_with_runq_wait_over_1ms: u64,
    read_us: Vec<u64>,
    read_major_faults: u64,
}
impl Calls {
    pub fn with_room(read_us: Vec<u64>) -> Calls {
        Calls {
            read_us,
            ..Calls::default()
        }
    }
    /// The driver's read of the vector before a call, from `since` with the marks around it.
    pub fn read(&mut self, since: Instant, before: Mark, after: Mark) {
        self.read_us.push(since.elapsed().as_micros() as u64);
        self.read_major_faults += after.major_faults - before.major_faults;
    }
    /// One call of `us` microseconds, with the marks around it.
    pub fn call(&mut self, us: u64, before: Mark, after: Mark) {
        let faults = after.major_faults - before.major_faults;
        let wait = after.runq_wait_ns.saturating_sub(before.runq_wait_ns);
        self.major_faults += faults;
        self.runq_wait_ns += wait;
        self.runq_wait_max_ns = self.runq_wait_max_ns.max(wait);
        if us > SLOW_US {
            self.over_2ms += 1;
            self.over_2ms_with_major_fault += (faults > 0) as u64;
            self.over_2ms_with_runq_wait_over_1ms += (wait > 1_000_000) as u64;
        }
    }
    /// Adds these fields to the latency record of the class.
    pub fn add_to(&mut self, class: &mut Value) {
        let r = &mut self.read_us;
        class["calls_over_2ms"] = json!(self.over_2ms);
        class["call_major_faults"] = json!(self.major_faults);
        class["call_runq_wait_sum_us"] = json!(self.runq_wait_ns / 1000);
        class["call_runq_wait_max_us"] = json!(self.runq_wait_max_ns / 1000);
        class["over_2ms_with_major_fault"] = json!(self.over_2ms_with_major_fault);
        class["over_2ms_with_runq_wait_over_1ms"] = json!(self.over_2ms_with_runq_wait_over_1ms);
        class["driver_read"] = json!({"n": r.len(), "p50_us": pct(r, 0.5), "p99_us": pct(r, 0.99), "max_us": pct(r, 1.0), "major_faults": self.read_major_faults});
    }
}
