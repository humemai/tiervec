//! The heap that the tiers of a process say they hold (`heap-accounting`, phase 6 of docs/RUST-PARITY.md, issue #418): the room of a tier is what
//! the limit of the process leaves beside the OTHER tiers, a closed tier leaves the sum, and the budget of the host wins when it is the smaller.
//! `MaintainProbe.java` (rust/interop), scenario G, writes the same observations from the Java build; the limit of the process stands for
//! `Runtime.maxMemory()`. The limit is global to the process, so this file holds one test.

#![cfg(not(any(loom, shuttle)))]

use std::sync::Arc;

use tiervec::{BuildKind, Config, HostEnv, Metric, Permit, Task, TieredIndex};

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
    // the same lines from the Java build
    let Ok(path) = std::env::var("TIERVEC_MAINTAIN_PROBE") else {
        return;
    };
    let java: Vec<(String, String)> = std::fs::read_to_string(&path)
        .expect("the probe file of the JVM")
        .lines()
        .filter_map(|l| l.strip_prefix("G\t"))
        .map(|l| {
            let (k, v) = l.rsplit_once('\t').unwrap();
            (k.to_string(), v.to_string())
        })
        .collect();
    let rust: Vec<(String, String)> = rust
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    assert_eq!(java, rust);
}
