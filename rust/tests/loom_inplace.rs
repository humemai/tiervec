//! Loom on the graph that is edited where it lies (tiervec#752, research): `RUSTFLAGS="--cfg loom" cargo test --release --test loom_inplace`.
#![cfg(loom)]

use tiervec::inplace::models;

fn model(preemptions: usize, f: impl Fn() + Sync + Send + 'static) {
    let mut b = loom::model::Builder::new();
    b.preemption_bound = Some(preemptions);
    b.max_branches = 100_000;
    b.check(f);
}

#[test]
fn a_slot_is_not_reused_under_its_reader() {
    model(4, models::a_slot_is_not_reused_under_its_reader);
}

#[test]
fn a_list_is_read_whole() {
    model(3, models::a_list_is_read_whole);
}

#[test]
fn a_search_beside_an_update() {
    model(2, || models::a_search_sees_one_version(false));
}

#[test]
fn a_search_beside_a_batch() {
    model(2, || models::a_search_sees_one_version(true));
}
