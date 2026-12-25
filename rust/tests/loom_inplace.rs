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
fn a_batch_never_hides_the_row() {
    model(2, models::a_batch_never_hides_the_row);
}

#[test]
fn an_update_after_a_batch_is_one_step() {
    model(2, || models::a_write_after_a_batch_is_one_step(false));
}

#[test]
fn a_swap_after_a_batch_is_one_step() {
    model(2, || models::a_write_after_a_batch_is_one_step(true));
}

#[test]
fn an_update_never_hides_the_row_in_the_graph() {
    model(2, || models::an_update_never_hides_the_row(true));
}

#[test]
fn an_update_never_hides_the_row_in_the_tail() {
    model(2, || models::an_update_never_hides_the_row(false));
}

#[test]
fn a_deleted_row_stays_away_from_the_graph() {
    model(2, || models::a_deleted_row_stays_away(true));
}

#[test]
fn a_deleted_row_stays_away_from_the_tail() {
    model(2, || models::a_deleted_row_stays_away(false));
}
