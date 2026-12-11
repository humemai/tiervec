//! The search context and the result of a search (phase 6 of docs/RUST-PARITY.md, issue #418): a context that says stop ends the search with
//! `Error::SearchCancelled`, polled where Java polls it; a context that wants a partial result gets the hits of the sources that were read to the
//! end; `Freshness::SealedOnly` leaves the tails out; `SearchResult` says whether the answer is exact. Java and this crate are compared by
//! `SearchProbe.java` (rust/interop), which writes what its searches did: the same results, the same number of polls and the same partial hits
//! for a context that stops at every Nth poll.

#![cfg(not(any(loom, shuttle)))]

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

use tiervec::{
    Config, Error, Freshness, IdFilter, Metric, Quant, Scratch, SearchContext, SearchParams,
    SumOrder, TieredIndex,
};

fn vector(seed: i64, id: i64, dim: usize) -> Vec<f32> {
    fn mix(z: u64) -> u64 {
        let mut z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    let mut state = ((seed as u64) << 32).wrapping_add(id as u64);
    (0..dim)
        .map(|_| {
            state = mix(state);
            ((state >> 40) as i32 - (1 << 23)) as f32 / (1 << 23) as f32
        })
        .collect()
}

/// stops at the Nth poll (1 is the first) and counts the polls; wants the partial result
struct Stopper {
    at: u64,
    polls: AtomicU64,
}

impl Stopper {
    fn new(at: u64) -> Stopper {
        Stopper {
            at,
            polls: AtomicU64::new(0),
        }
    }
}

impl SearchContext for Stopper {
    fn expired(&self) -> bool {
        self.polls.fetch_add(1, Ordering::SeqCst) + 1 >= self.at
    }

    fn partial_wanted(&self) -> bool {
        true
    }
}

struct Sized(BTreeSet<i64>);

impl IdFilter for Sized {
    fn allows(&self, id: i64) -> bool {
        self.0.contains(&id)
    }

    fn allowed_count(&self) -> Option<u64> {
        Some(self.0.len() as u64)
    }
}

fn params_of<'a>(
    t: &TieredIndex,
    fresh: Freshness,
    filter: Option<&'a dyn IdFilter>,
    ctx: Option<&'a dyn SearchContext>,
) -> SearchParams<'a> {
    let mut p = t.default_params(10).freshness(fresh);
    if let Some(f) = filter {
        p = p.filter(f);
    }
    if let Some(c) = ctx {
        p = p.context(c);
    }
    p
}

fn hits(h: &[tiervec::Hit]) -> String {
    h.iter()
        .map(|x| format!("{}:{:x},", x.id, x.score.to_bits()))
        .collect()
}

/// the tier of `SearchProbe.java`: two segments and a tail, a delete and a replace
fn tier(dim: usize, metric: Metric, sq8: bool, tail_sq8: bool) -> TieredIndex {
    let mut cfg = Config::defaults();
    if tail_sq8 {
        cfg.tail_quant = Quant::Sq8;
    }
    cfg.build_threads = 1;
    cfg.tail_limit = 100_000;
    cfg.small_limit = 0;
    cfg.max_segments = 10;
    cfg.merge_trigger_ratio = 0.0; // as in SearchProbe.java: no merge between two searches (and no seal by age: the tail age of the probe is 0)
    cfg.tail_age_ms = 0;
    cfg.graph.m = 8;
    cfg.graph.ef_construction = 48;
    cfg.graph.sq8 = sq8;
    let t = TieredIndex::create_with(dim, metric, cfg, SumOrder::Scalar).unwrap();
    for id in 0..4000 {
        t.add(id, &vector(1, id, dim)).unwrap();
    }
    t.seal_now().unwrap();
    for id in 10_000..14_000 {
        t.add(id, &vector(1, id, dim)).unwrap();
    }
    t.seal_now().unwrap();
    t.delete(5).unwrap();
    for id in 20_000..23_000 {
        t.add(id, &vector(1, id, dim)).unwrap();
    }
    t.add(7, &vector(2, 7, dim)).unwrap();
    t
}

#[test]
fn a_context_that_says_stop_ends_the_search_and_a_partial_result_has_the_sources_that_were_read() {
    let t = tier(13, Metric::L2, false, false);
    let q = vector(9, 100, 13);
    let mut s = Scratch::new();
    let whole = t.search_result(&q, &t.default_params(10), &mut s).unwrap();
    assert_eq!(whole.segments, 2);
    assert_eq!(whole.tail_scanned, 3001);
    // a context that is expired at the start: no hits, whatever it wants
    let stopper = Stopper::new(1);
    let err = t
        .search(&q, &t.default_params(10).context(&stopper), &mut s)
        .unwrap_err();
    assert!(matches!(&err, Error::SearchCancelled { partial } if partial.is_empty()));
    // never expired: the complete answer
    let never = Stopper::new(u64::MAX);
    let again = t
        .search_result(&q, &t.default_params(10).context(&never), &mut s)
        .unwrap();
    assert_eq!(again, whole);
    // a plain closure is a context that wants no partial hits
    let closure = || true;
    let err = t
        .search(&q, &t.default_params(10).context(&closure), &mut s)
        .unwrap_err();
    assert!(matches!(err, Error::SearchCancelled { partial } if partial.is_empty()));
    // stopped inside the segments: the tail was read to the end, so its best hits are the partial result, and they are exact scores
    let polls = never.polls.load(Ordering::SeqCst);
    let mut partials = 0;
    for n in 2..=polls {
        let stopper = Stopper::new(n);
        match t.search(&q, &t.default_params(10).context(&stopper), &mut s) {
            Err(Error::SearchCancelled { partial }) => {
                assert!(partial.len() <= 10);
                assert!(partial.windows(2).all(|w| w[0].score >= w[1].score));
                partials += usize::from(!partial.is_empty());
            }
            other => panic!("poll {n} of {polls}: {other:?}"),
        }
    }
    assert!(partials > 0, "a stop after the tail has hits to give");
    // the same scratch searches again at once
    assert_eq!(
        t.search(&q, &t.default_params(10), &mut s).unwrap(),
        whole.hits
    );
}

#[test]
fn sealed_only_leaves_the_tails_out_and_the_result_says_how_exact_it_is() {
    let t = tier(13, Metric::L2, false, false);
    let q = vector(9, 101, 13);
    let mut s = Scratch::new();
    let fresh = t.search_result(&q, &t.default_params(10), &mut s).unwrap();
    let sealed = t
        .search_result(
            &q,
            &t.default_params(10).freshness(Freshness::SealedOnly),
            &mut s,
        )
        .unwrap();
    assert!(fresh.tail_scanned > 0 && sealed.tail_scanned == 0);
    assert!(sealed.hits.iter().all(|h| h.id < 20_000 && h.id != 7));
    assert!(!fresh.exact, "a walk is not exact");
    // a filter that allows few ids is scanned, in the tail and in every segment: exact
    let few = Sized((0..4000).step_by(400).collect());
    let exact = t
        .search_result(&q, &t.default_params(10).filter(&few), &mut s)
        .unwrap();
    assert!(exact.exact);
    // a tier with no segment is exact
    let tail_only =
        TieredIndex::create_with(3, Metric::L2, Config::defaults(), SumOrder::Scalar).unwrap();
    tail_only.add(1, &[1.0, 0.0, 0.0]).unwrap();
    let r = tail_only
        .search_result(&[1.0, 0.0, 0.0], &SearchParams::new(5, 50), &mut s)
        .unwrap();
    assert!(r.exact && r.segments == 0 && r.tail_scanned == 1);
    let none = tail_only
        .search_result(&[1.0, 0.0, 0.0], &SearchParams::new(0, 50), &mut s)
        .unwrap();
    assert!(none.exact && none.hits.is_empty());
}

fn probe(dim: usize, metric: Metric, sq8: bool, tail_sq8: bool) -> String {
    let t = tier(dim, metric, sq8, tail_sq8);
    let mut s = Scratch::new();
    let few = Sized(
        (0..4000)
            .step_by(400)
            .chain((20_000..23_000).step_by(300))
            .collect(),
    );
    let third = |id: i64| id % 3 == 0;
    let mut out = String::new();
    for qi in 0..4 {
        let q = vector(9, 100 + qi, dim);
        let filters: [(&str, Option<&dyn IdFilter>); 3] = [
            ("none", None),
            ("third", Some(&third)),
            ("sized", Some(&few)),
        ];
        for (name, filter) in filters {
            for (fname, fresh) in [
                ("FRESH", Freshness::Fresh),
                ("SEALED_ONLY", Freshness::SealedOnly),
            ] {
                let key = format!("{qi}\t{name}\t{fname}");
                let r = t
                    .search_result(&q, &params_of(&t, fresh, filter, None), &mut s)
                    .unwrap();
                writeln!(
                    out,
                    "result\t{key}\t{}\t{}\t{}\t{}",
                    r.exact,
                    r.tail_scanned,
                    r.segments,
                    hits(&r.hits)
                )
                .unwrap();
                let never = Stopper::new(u64::MAX);
                t.search_result(&q, &params_of(&t, fresh, filter, Some(&never)), &mut s)
                    .unwrap();
                let polls = never.polls.load(Ordering::SeqCst);
                writeln!(out, "polls\t{key}\t{polls}").unwrap();
                let step = (polls / 60).max(1);
                let mut n = 1;
                while n <= polls {
                    let stopper = Stopper::new(n);
                    let text = match t.search_result(
                        &q,
                        &params_of(&t, fresh, filter, Some(&stopper)),
                        &mut s,
                    ) {
                        Ok(_) => "done\t".to_string(),
                        Err(Error::SearchCancelled { partial }) => {
                            format!("stopped\t{}", hits(&partial))
                        }
                        Err(e) => panic!("{e}"),
                    };
                    writeln!(out, "stop\t{key}\t{n}\t{text}").unwrap();
                    n += step;
                }
            }
        }
    }
    if tail_sq8 {
        out.push_str(&small_tail(dim, metric));
    }
    out
}

/// the second tier of `SearchProbe.java` with a tail that holds SQ8 codes: 40 rows, a delete and a replace, searched with k 5 (a scan of the
/// codes, 25 candidates for 39 rows) and with k 10 (50 candidates reach the rows, so the tail is scanned in fp32)
fn small_tail(dim: usize, metric: Metric) -> String {
    let mut cfg = Config::defaults();
    cfg.build_threads = 1;
    cfg.tail_limit = 100_000;
    cfg.max_segments = 10;
    cfg.merge_trigger_ratio = 0.0;
    cfg.tail_age_ms = 0;
    cfg.graph.m = 8;
    cfg.graph.ef_construction = 48;
    cfg.tail_quant = Quant::Sq8;
    let t = TieredIndex::create_with(dim, metric, cfg, SumOrder::Scalar).unwrap();
    for id in 0..40 {
        t.add(id, &vector(3, id, dim)).unwrap();
    }
    t.delete(3).unwrap();
    t.add(8, &vector(4, 8, dim)).unwrap();
    let mut s = Scratch::new();
    let mut out = String::new();
    for qi in 0..3 {
        for k in [5, 10] {
            let q = vector(9, 200 + qi, dim);
            let r = t.search_result(&q, &t.default_params(k), &mut s).unwrap();
            writeln!(
                out,
                "small\t{qi}\t{k}\t{}\t{}\t{}",
                r.exact,
                r.tail_scanned,
                hits(&r.hits)
            )
            .unwrap();
        }
    }
    out
}

/// `SearchProbe.java` writes the file for a metric and for graphs with or without SQ8 codes, in a JVM held to the scalar twins; this crate runs
/// the same searches in the same order and must write the same text. Run by CI with `TIERVEC_SEARCH_PROBE` set to the directory of the files.
#[test]
fn java_search_contexts_give_equal_results() {
    let Ok(dir) = std::env::var("TIERVEC_SEARCH_PROBE") else {
        return;
    };
    for (metric, name, sq8, tail_sq8) in [
        (Metric::L2, "L2-plain", false, false),
        (Metric::Cosine, "COSINE-sq8", true, false),
        (Metric::Dot, "DOT-plain", false, false),
        (Metric::L2, "L2-plain-tailsq8", false, true),
        (Metric::Cosine, "COSINE-sq8-tailsq8", true, true),
        (Metric::Dot, "DOT-plain-tailsq8", false, true),
    ] {
        let want = std::fs::read_to_string(format!("{dir}/search-probe-{name}.tsv"))
            .expect("the probe file of the JVM");
        let got = probe(13, metric, sq8, tail_sq8);
        let (w, g): (Vec<&str>, Vec<&str>) = (want.lines().collect(), got.lines().collect());
        assert_eq!(w.len(), g.len(), "{name}: the number of lines");
        for (a, b) in w.iter().zip(&g) {
            assert_eq!(a, b, "{name}");
        }
    }
}

/// Deferred SQ8 rescoring polls the context: with 2048 candidates to rescore at least one poll falls inside it, and a stop at the last poll of
/// the search is a cancel, not an answer (issue #418; `SealedGraph.rescore` polls before each row). Without a stop the answer is the same.
#[test]
fn a_cancel_during_deferred_rescoring_ends_the_search() {
    let t = tier(13, Metric::L2, true, false);
    let q = vector(9, 100, 13);
    let mut s = Scratch::new();
    let big = |ctx: Option<&'static dyn SearchContext>| {
        let mut p = SearchParams::new(2048, 2048).compact_ef(2048);
        if let Some(c) = ctx {
            p = p.context(c);
        }
        p
    };
    let plain = t.search(&q, &big(None), &mut s).unwrap();
    let never: &'static Stopper = Box::leak(Box::new(Stopper::new(u64::MAX)));
    let same = t.search(&q, &big(Some(never)), &mut s).unwrap();
    assert_eq!(
        hits(&same),
        hits(&plain),
        "a context that never stops changes nothing"
    );
    let polls = never.polls.load(Ordering::SeqCst);
    // the segments and the tail poll once each; the 2048 rescored rows add at least one more
    let last: &'static Stopper = Box::leak(Box::new(Stopper::new(polls)));
    let err = t.search(&q, &big(Some(last)), &mut s).unwrap_err();
    assert!(
        matches!(err, Error::SearchCancelled { .. }),
        "a stop at poll {polls}, the last one, cancels the search"
    );
    // the newer segment (ids 10000 to 13999) was rescored to the end before the stop, the older one (ids 0 to 3999) was cut short: its hits are not
    // in the partial result (7 is the replaced row of the tail)
    let Error::SearchCancelled { partial } = err else {
        unreachable!()
    };
    let text = hits(&partial);
    assert!(
        partial.iter().any(|h| (10_000..14_000).contains(&h.id)),
        "{text}"
    );
    assert!(
        partial.iter().all(|h| h.id >= 10_000 || h.id == 7),
        "{text}"
    );
}

/// A tail with SQ8 codes survives a checkpoint and an open (the tail file holds the fp32 vectors, and `open` encodes the codes again) and a
/// seal (it reads the fp32 rows): the same hits before and after, and the tail is still scanned on codes.
#[test]
fn an_sq8_tail_is_encoded_again_at_open_and_sealed_from_its_fp32_rows() {
    let dim = 13;
    let t = tier(dim, Metric::Cosine, false, true);
    let q = vector(9, 300, dim);
    let mut s = Scratch::new();
    let before = t.search_result(&q, &t.default_params(10), &mut s).unwrap();
    assert!(!before.exact && before.tail_scanned == 3001);
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("sq8-tail-open");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    t.checkpoint(&dir).unwrap();
    t.close();
    let mut cfg = Config::defaults();
    cfg.tail_quant = Quant::Sq8;
    cfg.small_limit = 0;
    cfg.merge_trigger_ratio = 0.0;
    cfg.tail_age_ms = 0;
    cfg.tail_limit = 100_000;
    let t = TieredIndex::open_with(&dir, cfg, SumOrder::Scalar).unwrap();
    let after = t.search_result(&q, &t.default_params(10), &mut s).unwrap();
    assert_eq!(hits(&after.hits), hits(&before.hits));
    assert!(!after.exact);
    t.seal_now().unwrap();
    let sealed = t.search_result(&q, &t.default_params(10), &mut s).unwrap();
    assert_eq!(sealed.tail_scanned, 0);
}
