//! The heap that the tiers of a process say they hold (`heap-accounting`, phase 6 of docs/RUST-PARITY.md, issue #418): the room of a tier is what
//! the limit of the process leaves beside the OTHER tiers, a closed tier leaves the sum, and the budget of the host wins when it is the smaller.
//! `MaintainProbe.java` (rust/interop), scenario G, writes the same observations from the Java build; the limit of the process stands for
//! `Runtime.maxMemory()`. The limit is global to the process, so this file holds one test.

#![cfg(not(any(loom, shuttle)))]

use std::sync::Arc;

use tiervec::{BuildKind, Config, HostEnv, Metric, Permit, Task, TieredIndex, Work};

const DIM: usize = 8;
const LIMIT: u64 = 1 << 30;

struct Host(u64);

impl HostEnv for Host {
    fn spawn(&self, task: Task) {
        task();
    }
    fn acquire_build(&self, _: BuildKind, _: u64) -> Option<Permit> {
        Some(Permit::granted())
    }
    fn memory_budget_bytes(&self) -> u64 {
        self.0
    }
}

fn config() -> Config {
    let mut c = Config::defaults();
    c.graph.m = 8;
    c.graph.ef_construction = 48;
    c.build_threads = 1;
    c.small_limit = 0;
    c.tail_limit = 40;
    c.tail_age_ms = 0;
    c.max_segments = 64;
    c.merge_fan = 64;
    c.merge_rate_per_sec = 0;
    c.vector_storage = tiervec::VectorStorage::Heap;
    c
}

fn fill(t: &TieredIndex, n: i64) {
    for id in 0..n {
        let v: Vec<f32> = (0..DIM)
            .map(|d| ((id * 31 + d as i64 * 7) % 97) as f32 / 97.0)
            .collect();
        t.add(id, &v).unwrap();
    }
}

fn script() -> Vec<(&'static str, bool)> {
    let mut out = Vec::new();
    tiervec::set_process_limit(LIMIT);
    let base = tiervec::heap_total();
    let host = Arc::new(Host(u64::MAX));
    let a = TieredIndex::create_in(DIM, Metric::L2, config(), host.clone())
        .unwrap()
        .shared();
    let b = TieredIndex::create_in(DIM, Metric::L2, config(), host.clone())
        .unwrap()
        .shared();
    out.push(("empty.roomIsLimit", b.memory_room() == LIMIT - base));
    fill(&a, 45);
    let total = tiervec::heap_total();
    out.push(("tierA.reported", total > base));
    out.push(("tierB.roomBesideA", b.memory_room() == LIMIT - total));
    out.push(("tierA.roomExcludesOwn", a.memory_room() == LIMIT - base));
    fill(&b, 45);
    out.push(("tierB.reported", tiervec::heap_total() > total));
    out.push(("tierB.roomExcludesOwn", b.memory_room() == LIMIT - total));
    a.close();
    out.push(("tierA.closedLeavesSum", b.memory_room() == LIMIT - base));
    b.close();
    out.push(("allClosed", tiervec::heap_total() == base));
    let c = TieredIndex::create_in(DIM, Metric::L2, config(), Arc::new(Host(1000))).unwrap();
    out.push(("budgetWins", c.memory_room() == 1000));
    tiervec::set_process_limit(u64::MAX);
    out
}

#[test]
fn the_room_of_a_tier_is_what_the_limit_leaves_beside_the_others() {
    // no limit of the process: the bytes of the other tiers take nothing from "none", and the room is the budget exactly
    assert_eq!(tiervec::process_limit(), u64::MAX);
    let none = Arc::new(Host(u64::MAX));
    let a = TieredIndex::create_in(DIM, Metric::L2, config(), none.clone())
        .unwrap()
        .shared();
    let b = TieredIndex::create_in(DIM, Metric::L2, config(), none)
        .unwrap()
        .shared();
    fill(&a, 45);
    assert!(tiervec::heap_total() > 0, "tier A holds bytes");
    assert_eq!(b.memory_room(), u64::MAX);
    let small = TieredIndex::create_in(DIM, Metric::L2, config(), Arc::new(Host(1000))).unwrap();
    assert_eq!(small.memory_room(), 1000);
    a.close();
    drop((a, b, small));
    let rust = script();
    assert!(rust.iter().all(|(_, ok)| *ok), "{rust:?}");
    records_of_one_tier_are_no_load_for_another();
}

/// Issue #803: the 1-bit records of a tier are reported apart. Another tier does not make room for them, and their own tier drops them when
/// the process is above its limit with them. Part of the one test, as the limit is global to the process.
fn records_of_one_tier_are_no_load_for_another() {
    const WIDE: usize = 512;
    const ROWS: i64 = 10_000; // the least that has records
    let mut c = config();
    c.graph.sq8 = true;
    c.graph.sq8_only = true;
    c.build_threads = 2;
    c.tail_limit = 1_000_000;
    c.vector_storage = tiervec::VectorStorage::Auto;
    let host = Arc::new(Host(u64::MAX));
    let b = TieredIndex::create_in(DIM, Metric::L2, config(), host.clone()).unwrap();
    fill(&b, 45);
    let others = tiervec::heap_total();
    let a = TieredIndex::create_in(WIDE, Metric::Cosine, c, host).unwrap();
    for id in 0..ROWS {
        let v: Vec<f32> = (0..WIDE)
            .map(|d| ((id * 31 + d as i64 * 7) % 97) as f32 / 97.0 - 0.5)
            .collect();
        a.add(id, &v).unwrap();
    }
    assert!(a.seal_now().unwrap());
    let records = ROWS as u64 * (WIDE as u64 / 8 + 12);
    let held = a.bytes_held();
    let limit = held + others - records / 8;
    tiervec::set_process_limit(limit);
    assert!(
        b.memory_room() >= limit - held + records,
        "the records of `a` take nothing from `b`: {} {limit} {held}",
        b.memory_room()
    );
    assert_ne!(a.maintain_step().unwrap(), Some(Work::Records));
    assert!(held - a.bytes_held() >= records, "`a` dropped its records");
    assert_ne!(a.maintain_step().unwrap(), Some(Work::Records));
    tiervec::set_process_limit(u64::MAX);
}
