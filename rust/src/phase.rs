//! Measurements only (feature `dist-count`): instructions retired, full-row distances and walk distances by part of the write and search
//! paths, on the calling thread. Run the build on one thread.

/// the parts, in the order of `NAMES`
#[allow(dead_code)]
#[derive(Clone, Copy)]
pub(crate) enum Part {
    Other,
    Add,
    Delete,
    Freeze,
    Copy,
    Encode,
    Unlink,
    Walk,
    Rescore,
    Forward,
    Reverse,
    Entry,
    Orphans,
    Effort,
    Publish,
    Search,
    Tail,
    Compact,
}

/// The names of the parts.
pub const NAMES: [&str; 18] = [
    "other", "add", "delete", "freeze", "copy", "encode", "unlink", "walk", "rescore", "forward",
    "reverse", "entry", "orphans", "effort", "publish", "search", "tail", "compact",
];

#[cfg(feature = "dist-count")]
mod on {
    use super::{NAMES, Part};
    use std::cell::RefCell;

    /// instructions, full-row distances, int8 walk distances, 1-bit estimates, reverse prunes
    pub type Counts = [u64; 5];

    struct State {
        fds: Vec<i32>,
        part: usize,
        last: Counts,
        now: Counts,
        total: [Counts; NAMES.len()],
    }

    #[repr(C)]
    #[derive(Default)]
    struct Attr {
        kind: u32,
        size: u32,
        config: u64,
        sample_period: u64,
        sample_type: u64,
        read_format: u64,
        flags: u64,
        wakeup: u32,
        bp_type: u32,
        bp_addr: u64,
    }

    /// one counter of instructions per kind of core of a hybrid processor, or one in all
    fn open() -> Vec<i32> {
        let kinds: Vec<u64> = ["cpu_core", "cpu_atom"]
            .iter()
            .filter_map(|k| {
                std::fs::read_to_string(format!("/sys/bus/event_source/devices/{k}/type"))
                    .ok()?
                    .trim()
                    .parse()
                    .ok()
            })
            .collect();
        let kinds = if kinds.is_empty() { vec![0] } else { kinds };
        kinds
            .iter()
            .filter_map(|&k| {
                let attr = Attr {
                    size: size_of::<Attr>() as u32,
                    config: 1 | (k << 32),
                    ..Attr::default()
                };
                // SAFETY: the attribute lives through the call and states its own size
                let fd =
                    unsafe { libc::syscall(libc::SYS_perf_event_open, &attr, 0, -1, -1, 0) as i32 };
                (fd >= 0).then_some(fd)
            })
            .collect()
    }

    thread_local! {
        static STATE: RefCell<State> = RefCell::new(State {
            fds: open(),
            part: 0,
            last: [0; 5],
            now: [0; 5],
            total: [[0; 5]; NAMES.len()],
        });
    }

    impl State {
        fn read(&self) -> Counts {
            let mut c = self.now;
            for &fd in &self.fds {
                let mut v = 0u64;
                // SAFETY: a perf counter reads as one u64 into it
                if unsafe { libc::read(fd, (&raw mut v).cast(), 8) } == 8 {
                    c[0] += v;
                }
            }
            c
        }

        fn switch(&mut self, to: usize) -> usize {
            let now = self.read();
            for i in 0..5 {
                self.total[self.part][i] += now[i] - self.last[i];
            }
            self.last = now;
            std::mem::replace(&mut self.part, to)
        }
    }

    pub(crate) fn count(at: usize, n: u64) {
        STATE.with(|s| s.borrow_mut().now[at] += n);
    }

    /// back to the part before when dropped
    pub(crate) struct Guard(usize);

    pub(crate) fn enter(part: Part) -> Guard {
        Guard(STATE.with(|s| s.borrow_mut().switch(part as usize)))
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            STATE.with(|s| s.borrow_mut().switch(self.0));
        }
    }

    /// The counts of every part since the last call, of the calling thread.
    pub fn take() -> Vec<(&'static str, Counts)> {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let part = s.part;
            s.switch(part);
            let out = NAMES.iter().copied().zip(s.total).collect();
            s.total = [[0; 5]; NAMES.len()];
            out
        })
    }
}

#[cfg(feature = "dist-count")]
pub use on::take;
#[cfg(feature = "dist-count")]
pub(crate) use on::{count, enter};

#[cfg(not(feature = "dist-count"))]
pub(crate) struct Guard;

#[cfg(not(feature = "dist-count"))]
#[inline(always)]
pub(crate) fn enter(_part: Part) -> Guard {
    Guard
}

#[cfg(not(feature = "dist-count"))]
#[inline(always)]
pub(crate) fn count(_at: usize, _n: u64) {}
