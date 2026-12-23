//! The bytes that the tiers of one process say they hold (`HeapShare` of the Java build), so that a tier sizes its segments and picks its layout
//! from what the other tiers leave free.
//!
//! Each tier reports its own figure when its segments change and when its tail has grown or shrunk by a step; the figure of a tier that is closed
//! or dropped leaves the sum at once (the Java build freed it when the garbage collector had freed the tier). Nothing here starts a thread.
//!
//! The Java build took the free room from `Runtime.maxMemory()`, the maximum heap of the JVM. A Rust process has no such number, so the limit of
//! the process is `u64::MAX` (none) until a host sets it with [`set_process_limit`], and the room of a tier is then the smaller of the budget of
//! its host and what the limit leaves beside the other tiers, the same arithmetic as `roomBeside` of Java.

use std::sync::atomic::{AtomicU64, Ordering};

static TOTAL: AtomicU64 = AtomicU64::new(0);
static LIMIT: AtomicU64 = AtomicU64::new(u64::MAX);
/// the 1-bit records of all tiers (issue #803), apart from `TOTAL`: they are dropped on demand, so no other tier makes room for them
static RECORDS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn records_total() -> u64 {
    RECORDS.load(Ordering::Acquire)
}

/// the change of the figure of one tier that is reported (`SHARE_STEP` of Java): a smaller change is not reported
pub(crate) const SHARE_STEP: u64 = 16 << 10;

/// What all the tiers of the process report.
pub fn total() -> u64 {
    TOTAL.load(Ordering::Acquire)
}

/// The bytes that the tiers of this process may hold in all: what `Runtime.maxMemory()` is to the Java build. `u64::MAX`, the default, is no
/// limit. The room that a tier has under `vectorStorage AUTO` is the smaller of the budget of its host and what this leaves beside the other tiers.
pub fn set_process_limit(bytes: u64) {
    LIMIT.store(bytes, Ordering::Release);
}

/// the limit of the process
pub fn process_limit() -> u64 {
    LIMIT.load(Ordering::Acquire)
}

/// the budget of the host, or what the limit of the process leaves beside `others` bytes of other tiers, the smaller (`roomBeside`)
pub(crate) fn room_beside(budget: u64, others: u64) -> u64 {
    let limit = process_limit();
    if limit == u64::MAX {
        return budget; // no limit: the bytes of other tiers take nothing from "none"
    }
    budget.min(limit.saturating_sub(others))
}

/// the part of one tier in one of the sums
pub(crate) struct Part {
    bytes: AtomicU64,
    total: &'static AtomicU64,
}

impl Part {
    pub(crate) fn new() -> Part {
        Part {
            bytes: AtomicU64::new(0),
            total: &TOTAL,
        }
    }

    pub(crate) fn records() -> Part {
        Part {
            bytes: AtomicU64::new(0),
            total: &RECORDS,
        }
    }

    /// what this tier reported last
    pub(crate) fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::Acquire)
    }

    /// the tier holds `now` bytes. The caller serializes the reports of one tier (it holds the write lock).
    pub(crate) fn report(&self, now: u64) {
        let was = self.bytes.swap(now, Ordering::AcqRel);
        if now >= was {
            self.total.fetch_add(now - was, Ordering::AcqRel);
        } else {
            self.total.fetch_sub(was - now, Ordering::AcqRel);
        }
    }

    /// the tier holds nothing any more
    pub(crate) fn drop_part(&self) {
        self.report(0);
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        self.drop_part();
    }
}
