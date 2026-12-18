//! Issue #560: this crate seals beside a running merge (#687) but does not fold the segments that these seals leave (Java does), so they wait for
//! the count rule after the merge; the seals of this test are explicit and none is beside a merge.
//! With the default settings, under a steady stream of adds and deletes, the tier holds at most `max_segments` segments once the merges
//! have caught up. That is not an unconditional cap: under `max_segment_rows` the count rule takes only segments that are at most half
//! full, so full segments can stay. Nothing here measures time.

use tiervec::{Config, Metric, SumOrder, TieredIndex};

const DIM: usize = 16;
const BATCH: i64 = 150;
const SEALS: i64 = 40;

fn vec_of(serial: u64) -> Vec<f32> {
    let mut z = serial.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x77;
    (0..DIM)
        .map(|_| {
            z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut x = z;
            x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            x ^= x >> 31;
            ((x >> 40) as i32 - (1 << 23)) as f32 / (1 << 23) as f32
        })
        .collect()
}

#[test]
fn a_steady_write_stream_never_leaves_more_than_max_segments_once_merges_have_caught_up() {
    let mut c = Config::defaults();
    c.build_threads = 1;
    c.graph.ef_construction = 50;
    c.merge_trigger_ratio = 0.0; // the count rule alone, which is what bounds the small segments
    let cap = c.max_segments as usize;
    let t = TieredIndex::create_with(DIM, Metric::L2, c, SumOrder::Scalar).unwrap();
    let mut next = 0i64;
    let mut most = 0usize;
    for round in 0..SEALS {
        for _ in 0..BATCH {
            t.add(next, &vec_of(next as u64)).unwrap();
            next += 1;
        }
        for id in (next - BATCH..next).step_by(10) {
            t.delete(id).unwrap(); // some of the rows of this batch are hidden at once
        }
        if round > 0 {
            t.delete((round - 1) * BATCH + 1).unwrap(); // and one of an earlier batch
        }
        t.seal_now().unwrap();
        most = most.max(t.segment_count());
        while t.merge_if_due().unwrap() {}
        assert!(
            t.segment_count() <= cap,
            "round {round}: {} segments after the merges, max_segments is {cap}",
            t.segment_count()
        );
    }
    assert!(
        most > cap,
        "the seals did pile up before a merge ran: {most}"
    );
    assert!(t.stats().merges > 0, "merges ran");
}
