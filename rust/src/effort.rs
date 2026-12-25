//! The effort that a graph segment needs, measured when it is built (issue #746).
//!
//! A search that names no effort walks a segment on its SQ8 codes with `compactEfSearch` (80). That is enough at 100,000 rows and not at
//! 1,000,000, and how much more it takes depends on the vectors and the metric. So a segment of at least `MEASURE_MIN_ROWS` rows that walks
//! on codes measures its own: a fixed sample of its rows is used as queries, each one left out of its own walk (`graph::search_leaving_out`:
//! as if it had never been added), the exact answer is a scan over all rows without the query itself, and the first beam of `EFFORTS` whose
//! recall@10 reaches `TARGET` is kept in the footer (offset 60, `SegmentInfo::measured_effort`). The walk is the walk of a real search, with
//! the same codes and the same rescore in fp32, so the number is what a search of that segment alone needs. Nothing here depends on the clock
//! or on the number of threads: the sample is a function of the segment's seed and size, and the recall of each beam is a sum over the
//! sample.
//!
//! A walk that ends with fewer than 10 hits without having seen every row is answered by a scan in a real search, and is scored by that same
//! scan here (issue #750). The scan on codes is not exact: it ranks the rows on the codes, keeps the best 100 (at least `k`), and a tier
//! rescores as many of those in fp32 as its beam, so it gets no full credit. No beam above 100 changes what it returns, so a segment that no
//! beam brings to `TARGET` takes the first beam with the most recall and not the last. The measurement has no filter; a filtered search has
//! the same scan over the rows that pass.
//!
//! The number in a footer is not always from a measurement of that segment: a merge that copies a graph carries the number of the graph's
//! segment over until more than `REMEASURE_SHARE` of the rows have changed (`Carried`, issue #810), and a merge whose measurement cannot
//! be made takes the largest number of its inputs.

use crate::build::Built;
use crate::config::GraphParams;
use crate::crc32c::crc32c;
use crate::error::Error;
use crate::graph::{Hidden, SCAN_RESCORE, Scratch, candidates_leaving_out, search_leaving_out};
use crate::kernel::{Kernel, SumOrder};
use crate::mapped::HalfWords;
use crate::rows::Rows as Chunked;
use crate::segment::{Metric, Segment, SegmentInfo, f16_to_f32};
use crate::source::VectorSource;
use crate::sq8mean::unit_scale;
#[cfg(test)]
use crate::writer::built_image_with;
use std::path::Path;
use std::sync::OnceLock;

/// A segment with fewer rows keeps the default: the measurement is not worth its cost, and at 100,000 rows 80 was enough on every set tried.
pub const MEASURE_MIN_ROWS: usize = 50_000;
/// A merge that copies a graph keeps its measured effort while the rows added and removed since the measurement are at most this share of the
/// rows of the new segment (issue #810). Over merges of 200,000 and 100,000 rows of two real data sets, with up to half the rows added, every
/// row replaced, and rows of other topics arriving, the recall at the carried effort stayed at 0.977 or more, while a fresh measurement moved
/// between 80 and 320 without direction (`results/effort-810`). No share failed there; half is the most growth that was tested, since a
/// segment then at most doubles between two measurements, and a larger segment can need a larger effort.
pub const REMEASURE_SHARE: f64 = 0.5;
/// The beams that are tried, in order. A segment that none of them satisfies takes the first with the most recall.
pub const EFFORTS: [usize; 7] = [80, 120, 160, 240, 320, 480, 640];
/// The recall@10 that a beam must reach on the sample: the aim is 0.95, and the margin is for the difference between a left-out row and a
/// new query. That difference goes both ways (the estimate was above the recall of real queries on some data and below it on other data), so
/// the margin is a measured choice and not a bound (`docs/DESIGN.md`, "Measured effort").
pub const TARGET: f64 = 0.98;
/// The rows of the sample. If the 10 neighbours of every row were independent hits, the standard deviation of a recall estimate from `n` rows
/// would be `sqrt(p (1 - p) / (10 n))`, 0.0031 at `p` 0.98 and `n` 200 (0.0044 at 100). They are not independent (the 10 neighbours of one
/// query are found or missed together), so this is a scale and not an upper bound, and the spread was not measured. The measurement costs time
/// in proportion to `n`, and 100 rows took 0.4% to 2.3% of a build.
pub const SAMPLE: usize = 200;
/// The fewest sampled rows with which a build on codes is measured when rows changed between the two reads (the 100 rows of the estimate
/// above, 0.0044 at `p` 0.98). Below it the estimate is too coarse to pick a beam by, and the segment takes the effort of its inputs.
pub const MIN_SAMPLE: usize = SAMPLE / 2;
/// The rows of the sample that are drawn beyond `SAMPLE`, to stand in for sampled rows that changed: `SAMPLE` more, so that the sample keeps its
/// size up to half of the rows changing, and reaches `MIN_SAMPLE` up to three quarters.
const RESERVE: usize = SAMPLE;
const K: usize = 10;

/// What a build that copies the graph of a segment takes over from that segment's measurement (issue #810). The graph-copying merges of the
/// tier and of the SQLite adapter make it (`Carried::over`), and both builds below read it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Carried {
    effort: u32,
    /// the rows added and removed since `effort` was measured, with those of this merge
    changed: u64,
}

impl Carried {
    /// the measurement of `base`, whose graph a merge copies: it removes `removed` of its rows and inserts `added`
    pub(crate) fn over(base: &SegmentInfo, removed: usize, added: usize) -> Carried {
        Carried {
            effort: base.measured_effort,
            changed: u64::from(base.changed_since_measured) + removed as u64 + added as u64,
        }
    }

    /// whether a segment of `rows` rows keeps the number: there is one, and no more than `REMEASURE_SHARE` of the rows changed since it
    fn holds(&self, rows: usize) -> bool {
        self.effort > 0 && self.changed as f64 <= REMEASURE_SHARE * rows as f64
    }

    fn put(&self, seg: &mut Segment) {
        seg.set_measured(self.effort, u32::try_from(self.changed).unwrap_or(u32::MAX));
    }
}

/// Asked while a segment is measured, between blocks of the exact scan and between walks: true ends the measurement (a tier after `close`,
/// issue #750).
pub(crate) type Stop<'a> = &'a (dyn Fn() -> bool + Sync);

/// for a build that nothing can close
pub(crate) const NEVER: Stop<'static> = &|| false;

/// the rows of a segment as fp32, for the exact scan
trait Rows: Sync {
    fn row<'a>(&'a self, row: usize, buf: &'a mut Vec<f32>) -> &'a [f32];
}

/// the rows of a segment that holds its own vectors (fp32, or the fp16 copy widened)
struct OwnRows<'a>(&'a Segment);

impl Rows for OwnRows<'_> {
    fn row<'a>(&'a self, row: usize, buf: &'a mut Vec<f32>) -> &'a [f32] {
        let i = &self.0.info;
        match self.0.sq8.as_ref() {
            // the exact scan ranks a codes-only cosine row as a search does: at length 1 (`unit_scale`)
            Some(sq8) if i.sq8_only && i.metric == Metric::Cosine => {
                self.0.row_into(row, buf);
                let scale = unit_scale(sq8.norm[row]);
                buf.iter_mut().for_each(|x| *x *= scale);
                buf
            }
            _ => self.0.row_into(row, buf),
        }
    }
}

/// the rows that a build still holds for a segment with external vectors, as fp32 or as the fp16 copy of a build on fp16 rows; they also
/// serve as the segment's `VectorSource`
struct BuildRows<'a> {
    seg: &'a Segment,
    kept: &'a Kept,
}

/// what the build held of the rows when it ended
enum Kept {
    F32(Vec<f32>),
    Half(HalfWords),
}

impl BuildRows<'_> {
    fn copy(&self, row: usize, out: &mut [f32]) {
        let dim = out.len();
        match self.kept {
            Kept::F32(v) => out.copy_from_slice(&v[row * dim..(row + 1) * dim]),
            Kept::Half(h) => {
                for (o, &w) in out.iter_mut().zip(h.row(row, dim)) {
                    *o = f16_to_f32(w);
                }
            }
        }
    }
}

impl Rows for BuildRows<'_> {
    fn row<'a>(&'a self, row: usize, buf: &'a mut Vec<f32>) -> &'a [f32] {
        buf.resize(self.seg.info.dim, 0.0);
        self.copy(row, buf);
        // a search normalizes the row that a host gives it (`Search::hosted`); the exact scan scores the same numbers
        crate::view::normalize(&self.seg.kernel, self.seg.info.metric, buf);
        buf
    }
}

impl VectorSource for BuildRows<'_> {
    fn row(&self, id: i64, out: &mut [f32]) -> bool {
        match self.seg.row_of(id) {
            Some(r) => {
                self.copy(r, out);
                true
            }
            None => false,
        }
    }
}

fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// `count` distinct rows below `n` in the order in which they are drawn, a function of `seed` and `n` alone. The first `m` of them are the
/// `m` distinct rows that a draw of `m` gives, so a longer list only adds rows behind the shorter one.
fn draw_rows(seed: i64, n: usize, count: usize) -> Vec<usize> {
    let mut state = (seed as u64) ^ (n as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93);
    let mut rows: Vec<usize> = Vec::with_capacity(count);
    let mut sorted: Vec<usize> = Vec::with_capacity(count);
    while rows.len() < count.min(n) {
        let r = (splitmix(&mut state) % n as u64) as usize;
        if let Err(at) = sorted.binary_search(&r) {
            sorted.insert(at, r);
            rows.push(r);
        }
    }
    rows
}

/// `count` distinct rows below `n`, a function of `seed` and `n` alone, in increasing order
fn sample_rows(seed: i64, n: usize, count: usize) -> Vec<usize> {
    let mut rows = draw_rows(seed, n, count);
    rows.sort_unstable();
    rows
}

fn distance(k: &Kernel, metric: Metric, q: &[f32], v: &[f32]) -> f32 {
    match metric {
        Metric::L2 => (k.l2)(q, v),
        Metric::Cosine => 1.0 - (k.dot)(q, v),
        Metric::Dot => -(k.dot)(q, v),
    }
}

/// `distance` of one query to four rows, each with the bits of the one-row form
fn distance4(k: &Kernel, metric: Metric, q: &[f32], v: [&[f32]; 4]) -> [f32; 4] {
    match metric {
        Metric::L2 => (k.l2_4)(q, v),
        Metric::Cosine => (k.dot4)(q, v).map(|d| 1.0 - d),
        Metric::Dot => (k.dot4)(q, v).map(|d| -d),
    }
}

/// puts row `row` at distance `d` into the `K` nearest so far (`list`, ordered by distance and then row)
fn offer(list: &mut Vec<(f32, u32)>, d: f32, row: u32) {
    if list.len() == K && d >= list[K - 1].0 {
        return;
    }
    let at = list.partition_point(|&(x, r)| (x, r) < (d, row));
    list.insert(at, (d, row));
    list.truncate(K);
}

/// per sampled query, the `K` nearest rows other than the query's own, by an exact scan over all rows split over `threads`
fn truth(
    seg: &Segment,
    rows: &dyn Rows,
    sample: &[usize],
    queries: &[Vec<f32>],
    threads: usize,
    stop: Stop<'_>,
) -> Vec<Vec<i64>> {
    let n = seg.info.n;
    let threads = threads.clamp(1, 64).min(n.div_ceil(1024)).max(1);
    let per = n.div_ceil(threads);
    let parts: Vec<Vec<Vec<(f32, u32)>>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                scope.spawn(move || {
                    let mut best: Vec<Vec<(f32, u32)>> =
                        vec![Vec::with_capacity(K + 1); queries.len()];
                    let mut bufs: [Vec<f32>; 4] = Default::default();
                    let (mut row, end) = (t * per, ((t + 1) * per).min(n));
                    // four rows at a time against each query (issue #722); the offers of a query keep the order of the rows
                    while row + 4 <= end {
                        if (row - t * per).is_multiple_of(1024) && stop() {
                            row = end; // nor the rows that are left over below
                            break;
                        }
                        let [b0, b1, b2, b3] = &mut bufs;
                        let v = [
                            rows.row(row, b0),
                            rows.row(row + 1, b1),
                            rows.row(row + 2, b2),
                            rows.row(row + 3, b3),
                        ];
                        for (qi, q) in queries.iter().enumerate() {
                            let d = distance4(&seg.kernel, seg.info.metric, q, v);
                            for (r, &dr) in d.iter().enumerate() {
                                if sample[qi] != row + r {
                                    offer(&mut best[qi], dr, (row + r) as u32);
                                }
                            }
                        }
                        row += 4;
                    }
                    for row in row..end {
                        let v = rows.row(row, &mut bufs[0]);
                        for (qi, q) in queries.iter().enumerate() {
                            if sample[qi] == row {
                                continue;
                            }
                            let d = distance(&seg.kernel, seg.info.metric, q, v);
                            offer(&mut best[qi], d, row as u32);
                        }
                    }
                    best
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("the exact scan does not panic"))
            .collect()
    });
    (0..queries.len())
        .map(|qi| {
            let mut all: Vec<(f32, u32)> =
                parts.iter().flat_map(|p| p[qi].iter().copied()).collect();
            all.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            all.truncate(K);
            all.iter().map(|&(_, r)| seg.ids[r as usize]).collect()
        })
        .collect()
}

/// The hits of one query at beam `ef` (`hits`), kept in `short` when the walk ended short and the scan answered. Such a walk has run through
/// all that it can reach, at every beam, and every beam of `SCAN_RESCORE` or more rescores all the rows of the scan, so those share one scan
/// (issue #750).
fn scan_once(
    short: &OnceLock<usize>,
    ef: usize,
    s: &mut Scratch,
    hits: impl FnOnce(&mut Scratch) -> usize,
) -> usize {
    let all = ef >= SCAN_RESCORE;
    if let Some(&kept) = short.get().filter(|_| all) {
        return kept;
    }
    let found = hits(s);
    // the walk of this query started at 0 scans (`graph::prepare`)
    if s.scans > 0 && all {
        let _ = short.set(found);
    }
    found
}

/// the recall@10 of the left-out walks at beam `ef`: the mean over the sample of the share of the exact top 10 that the walk returned
#[allow(clippy::too_many_arguments)]
fn recall_at(
    seg: &Segment,
    sample: &[usize],
    queries: &[Vec<f32>],
    truth: &[Vec<i64>],
    ef: usize,
    source: Option<&(dyn VectorSource + Sync)>,
    threads: usize,
    stop: Stop<'_>,
    short: &[OnceLock<usize>],
) -> f64 {
    recall_over(sample.len(), threads, |qi, s| {
        if stop() {
            return 0; // the caller drops the measurement
        }
        scan_once(&short[qi], ef, s, |s| {
            let ids = search_leaving_out(
                seg,
                &queries[qi],
                sample[qi],
                K,
                ef,
                source.map(|x| x as &dyn VectorSource),
                s,
            );
            ids.iter().filter(|id| truth[qi].contains(id)).count()
        })
    })
}

/// the mean over `count` queries of `hits(query, scratch) / K`, the queries split over `threads` threads
fn recall_over(
    count: usize,
    threads: usize,
    hits: impl Fn(usize, &mut Scratch) -> usize + Sync,
) -> f64 {
    let threads = threads.clamp(1, 16).min(count).max(1);
    let per = count.div_ceil(threads);
    let hits = &hits;
    let found: usize = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                scope.spawn(move || {
                    let mut s = Scratch::new();
                    (t * per..((t + 1) * per).min(count))
                        .map(|qi| hits(qi, &mut s))
                        .sum::<usize>()
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("the walks do not panic"))
            .sum()
    });
    found as f64 / (count * K) as f64
}

/// What a measurement found: the recall at every beam that was tried and the beam that was chosen.
#[derive(Clone, Debug)]
pub struct Measured {
    pub recalls: Vec<(usize, f64)>,
    pub chosen: usize,
}

/// Measures `seg` (the rows come from `own` for a segment that has none of its own). With `all` every beam of `EFFORTS` is tried, else the
/// measurement stops at the first that reaches `TARGET`.
fn measure(
    seg: &Segment,
    rows: &dyn Rows,
    source: Option<&(dyn VectorSource + Sync)>,
    threads: usize,
    all: bool,
    stop: Stop<'_>,
) -> Measured {
    let n = seg.info.n;
    let sample = sample_rows(seg.info.seed, n, SAMPLE);
    let mut buf = Vec::new();
    let queries: Vec<Vec<f32>> = sample
        .iter()
        .map(|&r| rows.row(r, &mut buf).to_vec())
        .collect();
    let truth = truth(seg, rows, &sample, &queries, threads, stop);
    let short = vec![OnceLock::new(); sample.len()];
    pick(all, |ef| {
        recall_at(
            seg, &sample, &queries, &truth, ef, source, threads, stop, &short,
        )
    })
}

/// the recall at each beam of `EFFORTS` (`recall`), up to the first that reaches `TARGET` (or every one with `all`), and the beam chosen
fn pick(all: bool, mut recall: impl FnMut(usize) -> f64) -> Measured {
    let mut recalls = Vec::new();
    let mut chosen = None;
    for &ef in &EFFORTS {
        let r = recall(ef);
        recalls.push((ef, r));
        if chosen.is_none() && r >= TARGET {
            chosen = Some(ef);
            if !all {
                break;
            }
        }
    }
    // none reaches the target: the first beam that gives the most that any gave, since a larger one then only costs time. Walks that end
    // short gain nothing from a beam above `SCAN_RESCORE`, so they alone can keep a segment under the target (issue #750)
    let chosen = chosen.unwrap_or_else(|| {
        let most = recalls.iter().fold(0.0, |most, &(_, r)| f64::max(most, r));
        let first = recalls.iter().find(|&&(_, r)| r >= most);
        first.map_or(EFFORTS[EFFORTS.len() - 1], |&(ef, _)| ef)
    });
    Measured { recalls, chosen }
}

/// The sampled rows of a segment of `n` rows that a build on codes measures: their positions in the order of the build (the row numbers of the
/// segment), a function of the seed and `n` alone, so that the caller knows them before it reads a row. `None` below `MEASURE_MIN_ROWS`.
#[cfg(test)]
pub(crate) fn sample_of(seed: i64, n: usize) -> Option<Vec<usize>> {
    (n >= MEASURE_MIN_ROWS).then(|| sample_rows(seed, n, SAMPLE))
}

/// The rows that a build on codes may use as queries, in the order of the draw: the `SAMPLE` rows of `sample_of` first, then the rows that
/// stand in for any of them that has changed since the build. `None` below `MEASURE_MIN_ROWS`.
#[cfg_attr(not(feature = "sqlite"), allow(dead_code))] // used by the SQLite adapter (and the unit tests) only
fn candidates_of(seed: i64, n: usize) -> Option<Vec<usize>> {
    (n >= MEASURE_MIN_ROWS).then(|| draw_rows(seed, n, SAMPLE + RESERVE))
}

/// The exact top `K` of the sampled rows of a build on codes (issue #747), collected while the rows go by, because the build holds no full
/// vectors for the scan of `truth` afterwards. Memory: the queries, the lists, and one block of rows. The rows are pushed in the form that
/// `BuildRows::row` gives (the form of the graph, normalized again), so the distances are those of the scan over the kept rows, and the lists
/// are filled in the same order and by the same rule (`offer`), so the answer is the same.
#[cfg_attr(not(feature = "sqlite"), allow(dead_code))] // used by the SQLite adapter (and the unit tests) only
pub(crate) struct Exact {
    sample: Vec<usize>,
    queries: Vec<Vec<f32>>,
    best: Vec<Vec<(f32, u32)>>,
    kernel: Kernel,
    metric: Metric,
    dim: usize,
    threads: usize,
    /// the row number of the next row that `push` or `skip` takes
    next: usize,
    block: Vec<f32>,
    /// the row number of each row of `block` (rows that were left out are not in it)
    block_rows: Vec<u32>,
    /// the rows that were left out (they changed or went since the build): one bit each, as `graph::Hidden::Bits` reads it; empty when none
    hidden: Vec<u64>,
}

/// the rows that are scored together
#[cfg_attr(not(feature = "sqlite"), allow(dead_code))] // used by the SQLite adapter (and the unit tests) only
const BLOCK_ROWS: usize = 1024;

#[cfg_attr(not(feature = "sqlite"), allow(dead_code))] // used by the SQLite adapter (and the unit tests) only
impl Exact {
    /// `queries` are the sampled rows (`sample`, from `sample_of`) in the form that `push` takes
    pub(crate) fn new(
        sample: Vec<usize>,
        queries: Vec<Vec<f32>>,
        kernel: Kernel,
        metric: Metric,
        threads: usize,
    ) -> Exact {
        let dim = queries.first().map_or(0, Vec::len);
        Exact {
            best: vec![Vec::with_capacity(K + 1); queries.len()],
            sample,
            queries,
            kernel,
            metric,
            dim,
            threads: threads.max(1),
            next: 0,
            block: Vec::new(),
            block_rows: Vec::new(),
            hidden: Vec::new(),
        }
    }

    /// the next row of the segment
    pub(crate) fn push(&mut self, row: &[f32]) {
        self.block.extend_from_slice(row);
        self.block_rows.push(self.next as u32);
        self.next += 1;
        if self.block.len() >= BLOCK_ROWS * self.dim {
            self.flush();
        }
    }

    /// the next row of the segment of `n` rows is left out: it is in no exact answer, and `hidden` marks it for the walks
    pub(crate) fn skip(&mut self, n: usize) {
        if self.hidden.is_empty() {
            self.hidden = vec![0; n.div_ceil(64)];
        }
        self.hidden[self.next >> 6] |= 1 << (self.next & 63);
        self.next += 1;
    }

    /// scores the rows of the block against every query, the queries split over up to `threads` threads (each query sees the rows in order)
    fn flush(&mut self) {
        if self.dim == 0 || self.block.is_empty() {
            return;
        }
        let per = self
            .queries
            .len()
            .div_ceil(self.threads.min(self.queries.len()).max(1));
        let (block, block_rows, dim) = (&self.block, &self.block_rows, self.dim);
        let (kernel, metric) = (&self.kernel, self.metric);
        let (sample, queries) = (&self.sample, &self.queries);
        std::thread::scope(|scope| {
            for (c, best) in self.best.chunks_mut(per.max(1)).enumerate() {
                scope.spawn(move || {
                    for (j, list) in best.iter_mut().enumerate() {
                        let qi = c * per + j;
                        for (i, v) in block.chunks_exact(dim).enumerate() {
                            if sample[qi] == block_rows[i] as usize {
                                continue;
                            }
                            offer(
                                list,
                                distance(kernel, metric, &queries[qi], v),
                                block_rows[i],
                            );
                        }
                    }
                });
            }
        });
        self.block.clear();
        self.block_rows.clear();
    }

    /// the rows of the exact top `K` of each sampled query, in the order of `truth`
    fn finish(&mut self) -> Vec<Vec<u32>> {
        self.flush();
        std::mem::take(&mut self.best)
            .into_iter()
            .map(|mut all| {
                all.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                all.truncate(K);
                all.into_iter().map(|(_, r)| r).collect()
            })
            .collect()
    }
}

/// `measure` for a segment whose build kept no rows: the exact top 10 came from the scan of the build (`Exact`), and the walks are not
/// rescored: a row of the exact top 10 that is among the rows that a search would rescore ends in its answer, so the recall of a beam is the
/// share of the exact top 10 that is among the candidates of the walk (`graph::candidates_leaving_out`).
#[cfg_attr(not(feature = "sqlite"), allow(dead_code))] // used by the SQLite adapter (and the unit tests) only
fn measure_codes(
    seg: &Segment,
    mut exact: Exact,
    threads: usize,
    all: bool,
    stop: Stop<'_>,
) -> Measured {
    let top = exact.finish();
    let (sample, queries) = (&exact.sample, &exact.queries);
    let hidden = (!exact.hidden.is_empty()).then_some(Hidden::Bits(exact.hidden.as_slice()));
    let short = vec![OnceLock::new(); sample.len()];
    pick(all, |ef| {
        recall_over(sample.len(), threads, |qi, s| {
            if stop() {
                return 0; // the caller drops the measurement
            }
            scan_once(&short[qi], ef, s, |s| {
                let rows = candidates_leaving_out(seg, &queries[qi], sample[qi], K, ef, hidden, s);
                top[qi].iter().filter(|r| rows.contains(r)).count()
            })
        })
    })
}

/// the effort that the measurement chooses for a segment that holds its own vectors (a test compares it with the footer's)
#[cfg(test)]
pub(crate) fn chosen_for(seg: &Segment, threads: usize) -> usize {
    measure(seg, &OwnRows(seg), None, threads, false, NEVER).chosen
}

/// whether a build of this segment is measured: enough rows, and a walk on SQ8 codes (not RaBitQ, not fp32)
fn wanted(built: &Built, params: &GraphParams) -> bool {
    built.ids.len() >= MEASURE_MIN_ROWS
        && built.sq8.is_some()
        && params.sq8
        && params.rabitq_bits == 0
}

/// puts the footer's measured effort into the bytes of a file image and the CRC32C that the locator keeps of the footer
fn set_effort(bytes: &mut [u8], effort: u32) {
    let len = bytes.len();
    let at = len - 32;
    let footer_off =
        u64::from_le_bytes(bytes[at + 8..at + 16].try_into().expect("8 bytes")) as usize;
    let footer_len =
        u32::from_le_bytes(bytes[at + 16..at + 20].try_into().expect("4 bytes")) as usize;
    bytes[footer_off + 60..footer_off + 64].copy_from_slice(&effort.to_le_bytes());
    let crc = crc32c(&bytes[footer_off..footer_off + footer_len]);
    bytes[at + 20..at + 24].copy_from_slice(&crc.to_le_bytes());
}

/// The segment of a build (`Segment::from_built`), and for a segment that is measured (see `wanted`) with its measured effort. The rows of the
/// build are the ones that the exact scan reads: fp32 from the build for a segment with external vectors, else what the segment holds (fp32,
/// or the fp16 copy widened). The walk's rescore is the one of a search: from the segment's own vectors, or from the build's rows standing in
/// for the host's column. No file image is made: the measurement reads the segment that the caller gets.
#[allow(clippy::too_many_arguments)]
pub(crate) fn measured_segment(
    mut built: Built,
    dim: usize,
    metric: Metric,
    params: GraphParams,
    vers: &[i64],
    external: bool,
    order: SumOrder,
    threads: usize,
    carried: Option<Carried>,
    stop: Stop<'_>,
) -> Result<Segment, Error> {
    let wanted = wanted(&built, &params);
    let carried = carried.filter(|c| wanted && c.holds(built.ids.len()));
    let wanted = wanted && carried.is_none();
    let kept = (wanted && external).then(|| {
        if built.vectors.is_empty() {
            Kept::Half(std::mem::replace(
                &mut built.half,
                HalfWords::Heap(Chunked::new(dim)),
            ))
        } else {
            Kept::F32(std::mem::take(&mut built.vectors))
        }
    });
    let mut seg = Segment::from_built(built, dim, metric, params, vers, external, order)?;
    if wanted {
        let chosen = match &kept {
            Some(kept) => {
                let rows = BuildRows { seg: &seg, kept };
                measure(&seg, &rows, Some(&rows), threads, false, stop).chosen
            }
            None => measure(&seg, &OwnRows(&seg), None, threads, false, stop).chosen,
        };
        if stop() {
            return Err(Error::Closed);
        }
        seg.set_measured(chosen as u32, 0);
    }
    if let Some(carried) = carried {
        carried.put(&mut seg);
    }
    Ok(seg)
}

/// the bytes of the file of `measured_segment`
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn measured_image(
    built: Built,
    dim: usize,
    metric: Metric,
    params: GraphParams,
    vers: &[i64],
    external: bool,
    order: SumOrder,
    threads: usize,
) -> Vec<u8> {
    measured_segment(
        built, dim, metric, params, vers, external, order, threads, None, NEVER,
    )
    .expect("a segment")
    .to_image()
}

/// Reads row `position` of a build on codes from the host, in graph form (normalized for cosine as the build does), into the buffer; false
/// when the row cannot be read. It is called after the read transaction of the build has ended, one row at a time.
#[cfg_attr(not(feature = "sqlite"), allow(dead_code))] // used by the SQLite adapter (and the unit tests) only
pub(crate) type ReadRow<'a> = &'a mut dyn FnMut(usize, &mut Vec<f32>) -> bool;

/// The exact top 10 of the sampled rows of a build on codes, scored after the build and outside the read transaction that made the codes
/// (issue #747): the rows are read from the host again, one at a time, and each is checked against the codes that the build holds. A row that
/// changed or is gone since the build (issue #746) is left out, as a real search hides a row that is marked: it is not a query, it is in no
/// exact answer (`Exact::skip`), and the walks never count it (`Exact::hidden`, read as `graph::Hidden::Bits`). A sampled row that is left out
/// is replaced by the next row of the deterministic draw (`candidates_of`), so a build that no row changed under has exactly the sample of
/// `sample_of`. `None` when fewer than `MIN_SAMPLE` rows could be used as queries. Memory: the queries, the lists, one block of rows, and one
/// bit a row.
#[cfg_attr(not(feature = "sqlite"), allow(dead_code))] // used by the SQLite adapter (and the unit tests) only
#[allow(clippy::too_many_arguments)]
fn exact_of(
    built: &Built,
    dim: usize,
    metric: Metric,
    params: &GraphParams,
    order: SumOrder,
    threads: usize,
    read: ReadRow<'_>,
    stop: Stop<'_>,
) -> Option<Exact> {
    let n = built.ids.len();
    let candidates = candidates_of(params.seed, n)?;
    let sq8 = built.sq8.as_ref()?;
    let kernel = Kernel::of(order);
    let mut codes = vec![0i8; dim];
    let mut row = Vec::with_capacity(dim);
    // the row as the build quantized it, and then in the form of the exact scan; false for a row that changed or cannot be read
    let mut next = |at: usize, row: &mut Vec<f32>| -> bool {
        row.clear();
        if !read(at, row) || row.len() != dim {
            return false;
        }
        let (b, d, nn) = crate::sq8mean::quantize_about(&sq8.mean, metric, row, &mut codes);
        let same = codes[..] == *sq8.codes.row(at)
            && b.to_bits() == sq8.base[at].to_bits()
            && d.to_bits() == sq8.delta[at].to_bits()
            && nn.to_bits() == sq8.norm[at].to_bits();
        if !same {
            return false;
        }
        crate::view::normalize(&kernel, metric, row);
        true
    };
    let mut chosen: Vec<(usize, Vec<f32>)> = Vec::with_capacity(SAMPLE);
    for &p in &candidates {
        if chosen.len() == SAMPLE {
            break;
        }
        if next(p, &mut row) {
            chosen.push((p, row.clone()));
        }
    }
    if chosen.len() < MIN_SAMPLE {
        return None;
    }
    chosen.sort_unstable_by_key(|c| c.0);
    let (sample, queries) = chosen.into_iter().unzip();
    let mut exact = Exact::new(sample, queries, kernel, metric, threads);
    for at in 0..n {
        if at.is_multiple_of(256) && stop() {
            return None; // the caller drops the build
        }
        if next(at, &mut row) {
            exact.push(&row);
        } else {
            exact.skip(n);
        }
    }
    Some(exact)
}

/// `measured_segment` for a build on codes over external vectors (issue #747), with the measured effort when the build is measured (see
/// `wanted`) and `read` gives its rows back (see `exact_of`). The build kept no rows: the segment has none, and the walk of the measurement
/// reads its codes and links alone. A row that changed or cannot be read is left out of the measurement (see `exact_of`). Without `read`, or
/// when fewer than `MIN_SAMPLE` rows are left to use as queries, the segment is not measured and takes `inherited`, the largest effort that the
/// segments it was merged from measured (0 for none: the default effort of a search).
#[cfg_attr(not(feature = "sqlite"), allow(dead_code))] // used by the SQLite adapter (and the unit tests) only
#[allow(clippy::too_many_arguments)]
pub(crate) fn measured_segment_on_codes(
    built: Built,
    dim: usize,
    metric: Metric,
    params: GraphParams,
    vers: &[i64],
    order: SumOrder,
    threads: usize,
    read: Option<ReadRow<'_>>,
    inherited: u32,
    carried: Option<Carried>,
    stop: Stop<'_>,
) -> Result<Segment, Error> {
    let is_wanted = wanted(&built, &params);
    let carried = carried.filter(|c| is_wanted && c.holds(built.ids.len()));
    let exact = match read {
        // a number that is kept costs no second read of the rows
        Some(read) if is_wanted && carried.is_none() => {
            exact_of(&built, dim, metric, &params, order, threads, read, stop)
        }
        _ => None,
    };
    if stop() {
        return Err(Error::Closed);
    }
    let mut seg = Segment::from_built(built, dim, metric, params, vers, true, order)?;
    match exact {
        Some(exact) => {
            let chosen = measure_codes(&seg, exact, threads, false, stop).chosen;
            if stop() {
                return Err(Error::Closed);
            }
            seg.set_measured(chosen as u32, 0);
        }
        // not measured on its own rows: the next merge that copies this graph measures
        None if is_wanted && carried.is_none() && inherited > 0 => {
            seg.set_measured(inherited, u32::MAX);
        }
        None => {}
    }
    if let Some(carried) = carried {
        carried.put(&mut seg);
    }
    Ok(seg)
}

/// the bytes of the file of `measured_segment_on_codes`
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn measured_image_on_codes(
    built: Built,
    dim: usize,
    metric: Metric,
    params: GraphParams,
    vers: &[i64],
    order: SumOrder,
    threads: usize,
    read: Option<ReadRow<'_>>,
    inherited: u32,
) -> Vec<u8> {
    measured_segment_on_codes(
        built, dim, metric, params, vers, order, threads, read, inherited, None, NEVER,
    )
    .expect("a segment")
    .to_image()
}

/// whether a relayout to compact measures `seg` (a segment of fp32 rows that holds no number yet and is walked on SQ8 codes, not RaBitQ), which
/// `relayout_bytes` counts in the permit
pub(crate) fn relayout_measured(seg: &Segment, rabitq_bits: u8) -> bool {
    let i = &seg.info;
    i.n >= MEASURE_MIN_ROWS
        && !i.fp16
        && !i.sq8_only
        && !i.external
        && i.measured_effort == 0
        && rabitq_bits == 0
}

/// the rows of the segment that a relayout starts from, as the exact scan and as the host column of the rescore
struct OrigRows<'a>(&'a Segment);

impl Rows for OrigRows<'_> {
    fn row<'a>(&'a self, row: usize, buf: &'a mut Vec<f32>) -> &'a [f32] {
        self.0.row_into(row, buf)
    }
}

impl VectorSource for OrigRows<'_> {
    fn row(&self, id: i64, out: &mut [f32]) -> bool {
        match self.0.row_of(id) {
            Some(r) => {
                let mut buf = Vec::new();
                out.copy_from_slice(self.0.row_into(r, &mut buf));
                true
            }
            None => false,
        }
    }
}

/// A segment that turns compact without a graph build (`relayout_now`) gets codes that its file lacked, and so walks on codes for the first time.
/// If its footer holds no measured effort, it is measured here, on the image that is about to be written, and the number goes into that image.
/// A segment that `relayout_measured` refuses is returned as it came.
pub(crate) fn measure_relayout(
    mut bytes: Vec<u8>,
    orig: &Segment,
    rabitq_bits: u8,
    order: SumOrder,
    threads: usize,
    stop: Stop<'_>,
) -> Vec<u8> {
    if !relayout_measured(orig, rabitq_bits) {
        return bytes;
    }
    // the image is read without its rows (what is still copied: codes and links, `layout::relayout_bytes`); the rescore and the exact scan
    // read the rows of `orig`, which is alive anyway
    let Ok(seg) = Segment::from_image_without_rows(&bytes, Path::new("<relayout segment>"), order)
    else {
        return bytes;
    };
    let rows = OrigRows(orig);
    let chosen = measure(&seg, &rows, Some(&rows), threads, false, stop).chosen;
    drop(seg);
    if stop() {
        return bytes; // the caller's next step refuses a closed tier
    }
    set_effort(&mut bytes, chosen as u32);
    bytes
}

/// A measurement and the held-out recall at the same beams, for the experiment of issue #746 (`examples/effort746.rs`). Not part of the API.
#[doc(hidden)]
pub struct Probe {
    pub leave_one_out: Measured,
    pub held_out: Vec<(usize, f64)>,
    pub build_secs: f64,
    pub measure_secs: f64,
    pub chosen_by_rule: usize,
}

/// Builds a segment of `vectors` (rows of `dim` floats, `sq8`, default graph parameters, `threads` build threads), measures it with every
/// beam, and searches it with `queries` (rows of `dim` floats) at the same beams, scoring against an exact scan. `external` keeps the vectors
/// out of the segment and rescoring from them, as the SQLite adapter does.
#[doc(hidden)]
pub fn probe(
    dim: usize,
    metric: Metric,
    vectors: &[f32],
    queries: &[f32],
    threads: usize,
    external: bool,
) -> Result<Probe, crate::Error> {
    use crate::build::{GraphBuilder, Pace};
    use crate::graph::SearchParams;
    use crate::kernel::Kernel;
    let n = vectors.len() / dim;
    let mut graph = GraphParams::defaults();
    graph.sq8 = true;
    let order = SumOrder::jvm_default();
    let t0 = std::time::Instant::now();
    let mut b = GraphBuilder::new(dim, metric, Kernel::of(order), &graph)?;
    b.add_many(
        n,
        &|i| (i as i64, &vectors[i * dim..(i + 1) * dim]),
        false,
        threads,
        &mut Pace::new(),
        &|_, _| Ok(()),
    )?;
    let mut built = b.finish();
    let vers = vec![0i64; n];
    let kept = external.then(|| Kept::F32(std::mem::take(&mut built.vectors)));
    let seg = Segment::from_built(built, dim, metric, graph, &vers, external, order)?;
    let build_secs = t0.elapsed().as_secs_f64();
    let t1 = std::time::Instant::now();
    let (leave_one_out, fp32): (Measured, Vec<f32>) = match &kept {
        Some(k) => {
            let rows = BuildRows { seg: &seg, kept: k };
            (
                measure(&seg, &rows, Some(&rows), threads, true, NEVER),
                Vec::new(),
            )
        }
        None => (
            measure(&seg, &OwnRows(&seg), None, threads, true, NEVER),
            Vec::new(),
        ),
    };
    let measure_secs = t1.elapsed().as_secs_f64();
    drop(fp32);
    let own = OwnRows(&seg);
    let host = kept.as_ref().map(|k| BuildRows { seg: &seg, kept: k });
    let rows: &dyn Rows = match &host {
        Some(h) => h,
        None => &own,
    };
    // the held-out queries: unit length for cosine, as a search makes them; the truth is an exact scan over every row (no row left out)
    let nq = queries.len() / dim;
    let qs: Vec<Vec<f32>> = (0..nq)
        .map(|i| {
            let mut q = queries[i * dim..(i + 1) * dim].to_vec();
            crate::view::normalize(&seg.kernel, metric, &mut q);
            q
        })
        .collect();
    let none = vec![usize::MAX; nq];
    let tr = truth(&seg, rows, &none, &qs, threads, NEVER);
    let source: Option<&(dyn VectorSource + Sync)> =
        host.as_ref().map(|h| h as &(dyn VectorSource + Sync));
    let mut held_out = Vec::new();
    for &ef in &EFFORTS {
        let mut hit = 0usize;
        let mut s = Scratch::new();
        for (qi, q) in qs.iter().enumerate() {
            let mut p = SearchParams::new(K, ef).compact_ef(ef);
            if let Some(src) = source {
                p = p.vectors(src);
            }
            let got = seg.search(q, &p, &mut s)?;
            hit += got.iter().filter(|h| tr[qi].contains(&h.id)).count();
        }
        held_out.push((ef, hit as f64 / (nq * K) as f64));
    }
    let chosen_by_rule = leave_one_out.chosen;
    Ok(Probe {
        leave_one_out,
        held_out,
        build_secs,
        measure_secs,
        chosen_by_rule,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::{GraphBuilder, Pace};
    use crate::graph::SearchParams;
    use crate::kernel::Kernel;
    use crate::rabitq::records::OneBit;

    const DIM: usize = 8;

    fn rows(n: usize) -> Vec<f32> {
        let mut state = 99u64;
        (0..n * DIM)
            .map(|_| {
                state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
                ((splitmix(&mut state) >> 40) as f32 / (1u64 << 24) as f32) - 0.5
            })
            .collect()
    }

    fn built(v: &[f32], metric: Metric) -> (Built, GraphParams) {
        let mut p = GraphParams::defaults();
        p.sq8 = true;
        let mut b = GraphBuilder::new(DIM, metric, Kernel::of(SumOrder::Scalar), &p).unwrap();
        let n = v.len() / DIM;
        b.add_many(
            n,
            &|i| (i as i64, &v[i * DIM..(i + 1) * DIM]),
            false,
            1,
            &mut crate::build::Pace::new(),
            &|_, _| Ok(()),
        )
        .unwrap();
        let _ = Pace::new;
        (b.finish(), p)
    }

    fn image(v: &[f32], metric: Metric, external: bool, threads: usize) -> Vec<u8> {
        let (b, p) = built(v, metric);
        let vers = vec![0i64; v.len() / DIM];
        measured_image(
            b,
            DIM,
            metric,
            p,
            &vers,
            external,
            SumOrder::Scalar,
            threads,
        )
    }

    fn effort_of_image(bytes: &[u8], external: bool) -> u32 {
        Segment::from_image_ref(bytes, Path::new("<test>"), SumOrder::Scalar, external)
            .unwrap()
            .info
            .measured_effort
    }

    /// issue #810: `file_length` is the length of the emitted image whether the footer holds the count of changed rows or not
    #[test]
    #[cfg_attr(miri, ignore = "builds graphs")]
    fn the_file_length_follows_the_count_of_changed_rows() {
        let v = rows(1_000);
        let (b, p) = built(&v, Metric::L2);
        let vers = vec![0; 1_000];
        let mut seg =
            Segment::from_built(b, DIM, Metric::L2, p, &vers, false, SumOrder::Scalar).unwrap();
        let plain = seg.info.file_length;
        for (effort, changed) in [(120, 0), (120, 7), (120, u32::MAX), (160, 0)] {
            seg.set_measured(effort, changed);
            assert_eq!(seg.info.file_length, seg.to_image().len() as u64);
            assert_eq!(seg.info.file_length == plain, changed == 0);
        }
    }

    /// the exact scan of a codes-only cosine segment reads each decoded row at length 1, as the walk and the rescore do
    #[test]
    #[cfg_attr(miri, ignore = "builds graphs")]
    fn the_exact_scan_reads_codes_only_cosine_rows_at_length_one() {
        let v = rows(200);
        let (b, p) = built(&v, Metric::Cosine);
        let vers = [0; 200];
        let mut seg =
            Segment::from_built(b, DIM, Metric::Cosine, p, &vers, false, SumOrder::Scalar)
                .expect("a segment");
        seg.vectors = crate::mapped::Vectors::Codes;
        seg.info.sq8_only = true;
        let (own, mut buf) = (OwnRows(&seg), Vec::new());
        for r in 0..200 {
            let row = own.row(r, &mut buf);
            let length: f32 = row.iter().map(|x| x * x).sum::<f32>().sqrt();
            assert!((length - 1.0).abs() < 1e-5, "row {r}: {length}");
        }
    }

    /// issue #750: once `stop` says so, the exact scan ends within a block a thread, and the build of a segment gives `Error::Closed`
    #[test]
    #[cfg_attr(miri, ignore = "builds graphs")]
    fn a_stopped_measurement_ends_early() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct Counted<'a>(&'a Segment, AtomicUsize);
        impl Rows for Counted<'_> {
            fn row<'a>(&'a self, row: usize, buf: &'a mut Vec<f32>) -> &'a [f32] {
                self.1.fetch_add(1, Ordering::Relaxed);
                self.0.row_into(row, buf)
            }
        }
        let v = rows(MEASURE_MIN_ROWS);
        let (b, p) = built(&v, Metric::L2);
        let vers = vec![0; MEASURE_MIN_ROWS];
        let closed: Stop<'_> = &|| true;
        let got = measured_segment(
            b,
            DIM,
            Metric::L2,
            p,
            &vers,
            false,
            SumOrder::Scalar,
            2,
            None,
            closed,
        );
        assert!(matches!(got, Err(Error::Closed)));

        let (b, p) = built(&v[..20_000 * DIM], Metric::L2);
        let seg = Segment::from_built(
            b,
            DIM,
            Metric::L2,
            p,
            &vers[..20_000],
            false,
            SumOrder::Scalar,
        )
        .unwrap();
        let counted = Counted(&seg, AtomicUsize::new(0));
        let stop = || counted.1.load(Ordering::Relaxed) >= 4_000;
        measure(&seg, &counted, None, 2, false, &stop);
        let read = counted.1.load(Ordering::Relaxed);
        assert!(
            read <= 4_000 + SAMPLE + 2 * 1024,
            "{read} rows read of 20,000"
        );
    }

    #[test]
    fn the_sample_is_a_function_of_the_seed_and_the_size() {
        let a = sample_rows(42, 60_000, SAMPLE);
        assert_eq!(a, sample_rows(42, 60_000, SAMPLE));
        assert_eq!(a.len(), SAMPLE);
        assert!(a.windows(2).all(|w| w[0] < w[1]));
        assert_ne!(a, sample_rows(43, 60_000, SAMPLE));
        assert_eq!(sample_rows(1, 5, SAMPLE).len(), 5);
    }

    #[test]
    fn the_chosen_effort_is_deterministic_and_does_not_depend_on_the_threads() {
        let v = rows(MEASURE_MIN_ROWS);
        for metric in [Metric::L2, Metric::Cosine] {
            let one = image(&v, metric, false, 1);
            let three = image(&v, metric, false, 3);
            assert!(
                one == three,
                "{metric:?}: the bytes differ between 1 and 3 measuring threads"
            );
            let e = effort_of_image(&one, false);
            assert!(EFFORTS.contains(&(e as usize)), "{metric:?}: effort {e}");
        }
        // with external vectors the walk rescores from the build's rows: same choice as with the segment's own
        let own = effort_of_image(&image(&v, Metric::L2, false, 2), false);
        let hosted = effort_of_image(&image(&v, Metric::L2, true, 2), true);
        assert_eq!(own, hosted);
    }

    #[test]
    fn below_the_least_rows_nothing_is_measured_and_the_bytes_are_those_of_before() {
        let v = rows(MEASURE_MIN_ROWS - 1);
        let (b, p) = built(&v, Metric::L2);
        let vers = vec![0i64; v.len() / DIM];
        let plain = built_image_with(b, DIM, Metric::L2, p, &vers, false);
        let measured = image(&v, Metric::L2, false, 2);
        assert!(plain == measured);
        assert_eq!(effort_of_image(&measured, false), 0);
        // and a graph that walks on fp32 is not measured at any size
        let mut p = GraphParams::defaults();
        p.sq8 = false;
        let mut b = GraphBuilder::new(DIM, Metric::L2, Kernel::of(SumOrder::Scalar), &p).unwrap();
        let w = rows(MEASURE_MIN_ROWS);
        b.add_many(
            MEASURE_MIN_ROWS,
            &|i| (i as i64, &w[i * DIM..(i + 1) * DIM]),
            false,
            1,
            &mut Pace::new(),
            &|_, _| Ok(()),
        )
        .unwrap();
        let vers = vec![0i64; MEASURE_MIN_ROWS];
        let bytes = measured_image(
            b.finish(),
            DIM,
            Metric::L2,
            p,
            &vers,
            false,
            SumOrder::Scalar,
            2,
        );
        assert_eq!(effort_of_image(&bytes, false), 0);
    }

    #[test]
    fn a_file_with_the_number_reads_back_and_a_file_without_it_is_unchanged() {
        let v = rows(MEASURE_MIN_ROWS);
        let mut bytes = image(&v, Metric::L2, false, 2);
        let e = effort_of_image(&bytes, false);
        assert!(e > 0);
        // the footer carries the number and a CRC that covers it: the file loads, and written back it is the same bytes
        let seg =
            Segment::from_image(bytes.clone(), Path::new("<test>"), SumOrder::Scalar).unwrap();
        assert!(seg.to_image() == bytes);
        // a file as an older library wrote it has 0 there (the reserved word): it loads with no measured effort, and nothing else changes
        set_effort(&mut bytes, 0);
        let old =
            Segment::from_image(bytes.clone(), Path::new("<test>"), SumOrder::Scalar).unwrap();
        assert_eq!(old.info.measured_effort, 0);
        assert!(old.to_image() == bytes);
        let (b, p) = built(&v, Metric::L2);
        assert!(
            built_image_with(b, DIM, Metric::L2, p, &vec![0; MEASURE_MIN_ROWS], false) == bytes
        );
    }

    /// a heap segment (a walk on fp32, so nothing measured) that turns compact gets codes: its image is measured then, and meets the goal as
    /// a segment built on codes does (issue #746, `relayout_now`)
    #[test]
    fn a_relayout_that_adds_codes_measures_the_segment() {
        let v = rows(MEASURE_MIN_ROWS);
        let mut p = GraphParams::defaults();
        p.sq8 = false;
        let mut b = GraphBuilder::new(DIM, Metric::L2, Kernel::of(SumOrder::Scalar), &p).unwrap();
        b.add_many(
            MEASURE_MIN_ROWS,
            &|i| (i as i64, &v[i * DIM..(i + 1) * DIM]),
            false,
            1,
            &mut Pace::new(),
            &|_, _| Ok(()),
        )
        .unwrap();
        let vers = vec![0i64; MEASURE_MIN_ROWS];
        let heap = measured_image(
            b.finish(),
            DIM,
            Metric::L2,
            p,
            &vers,
            false,
            SumOrder::Scalar,
            2,
        );
        let heap = Segment::from_image(heap, Path::new("<heap>"), SumOrder::Scalar).unwrap();
        assert_eq!(heap.info.measured_effort, 0);
        let plain = heap.to_image_with(Some(&heap.quantized(false)), true);
        assert_eq!(effort_of_image(&plain, false), 0);
        let bytes = measure_relayout(plain.clone(), &heap, 0, SumOrder::Scalar, 2, NEVER);
        let e = effort_of_image(&bytes, false);
        assert!(EFFORTS.contains(&(e as usize)), "effort {e}");
        // the number is the one that the measurement of this segment on its codes gives, and measuring again changes nothing
        let seg =
            Segment::from_image(plain.clone(), Path::new("<compact>"), SumOrder::Scalar).unwrap();
        assert_eq!(chosen_for(&seg, 2) as u32, e);
        assert!(measure_relayout(bytes.clone(), &heap, 0, SumOrder::Scalar, 2, NEVER) == bytes);
        // too few rows, or RaBitQ codes: returned as they came
        assert!(measure_relayout(plain.clone(), &heap, 1, SumOrder::Scalar, 2, NEVER) == plain);
        assert!(relayout_measured(&heap, 0) && !relayout_measured(&heap, 1));
    }

    /// the exact scan scores the rows that a build kept as a search scores them: a cosine search normalizes a row that a host gives it, so
    /// the scan does too (fp16 rows that are not unit length)
    #[test]
    fn the_exact_scan_normalizes_the_kept_rows_of_a_cosine_build() {
        let v = rows(3000);
        let (b, p) = built(&v, Metric::Cosine);
        let vers = vec![0i64; 3000];
        let seg =
            crate::writer::segment_of(b, DIM, Metric::Cosine, p, &vers, SumOrder::Scalar).unwrap();
        let half: Vec<u16> = v
            .iter()
            .map(|&x| crate::segment::f32_to_f16(3.0 * x))
            .collect();
        let kept = Kept::Half(HalfWords::Heap(Chunked::from_vec(DIM, half.clone())));
        let rows = BuildRows {
            seg: &seg,
            kept: &kept,
        };
        let mut buf = Vec::new();
        for r in [0usize, 1234, 2999] {
            let got = Rows::row(&rows, r, &mut buf).to_vec();
            let norm: f32 = got.iter().map(|x| x * x).sum::<f32>().sqrt();
            assert!((norm - 1.0).abs() < 1e-4, "row {r} has norm {norm}");
            let mut want: Vec<f32> = half[r * DIM..(r + 1) * DIM]
                .iter()
                .map(|&w| f16_to_f32(w))
                .collect();
            crate::view::normalize(&seg.kernel, Metric::Cosine, &mut want);
            assert_eq!(got, want);
            // the host column as a search reads it stays as it was given: the search normalizes it itself
            let mut raw = vec![0.0; DIM];
            assert!(VectorSource::row(&rows, seg.ids[r], &mut raw));
            assert!((raw.iter().map(|x| x * x).sum::<f32>().sqrt() - 1.0).abs() > 0.5);
        }
    }

    #[test]
    fn a_search_that_names_no_effort_takes_the_larger_of_the_floor_and_the_measured_one() {
        let v = rows(3000);
        let (b, p) = built(&v, Metric::L2);
        let mut seg =
            crate::writer::segment_of(b, DIM, Metric::L2, p, &vec![0; 3000], SumOrder::Scalar)
                .unwrap();
        let by_floor = SearchParams::new(10, 200).compact_floor(80);
        assert_eq!(by_floor.beam_of(&seg), 80);
        seg.set_measured(320, 0);
        assert_eq!(by_floor.beam_of(&seg), 320);
        // a floor above the measured one stays (`compactEfSearch` is a floor)
        assert_eq!(
            SearchParams::new(10, 200).compact_floor(500).beam_of(&seg),
            500
        );
        // a search that names an effort is not changed, whatever the segment measured, and a beam below k is raised to k
        assert_eq!(SearchParams::new(10, 200).compact_ef(80).beam_of(&seg), 80);
        assert_eq!(by_floor.compact_ef(80).beam_of(&seg), 80);
        assert_eq!(SearchParams::new(10, 200).beam_of(&seg), 200);
        assert_eq!(
            SearchParams::new(100, 200).compact_ef(40).beam_of(&seg),
            100
        );
        // and the walk does more work with the measured beam than with the named one
        let q = &v[..DIM];
        let (mut a, mut b) = (crate::graph::Scratch::new(), crate::graph::Scratch::new());
        seg.search(q, &by_floor, &mut a).unwrap();
        seg.search(q, &SearchParams::new(10, 200).compact_ef(80), &mut b)
            .unwrap();
        assert!(a.distance_work() > b.distance_work());
    }

    /// a build on codes over external vectors (`Sq8Sym`, the adapter's way) and the rows as the adapter hands them to `Exact`: the stored form
    /// (`normalize`), then the graph form and `normalize` again, which is what `BuildRows::row` gives for the kept rows
    fn on_codes(v: &[f32], metric: Metric) -> (Vec<u8>, Kept, Vec<f32>) {
        let n = v.len() / DIM;
        let mut p = GraphParams::defaults();
        p.sq8 = true;
        p.build_precision = Some(crate::config::BuildPrecision::Sq8Sym);
        let kernel = Kernel::of(SumOrder::Scalar);
        let mut stored = v.to_vec();
        let mut again = Vec::new();
        for row in stored.as_chunks_mut::<DIM>().0 {
            crate::view::normalize(&kernel, metric, row);
            let mut r = row.to_vec();
            crate::build::graph_form_in_place(metric, &mut r);
            crate::view::normalize(&kernel, metric, &mut r);
            again.extend(r);
        }
        let ids: Vec<i64> = (0..n as i64).collect();
        let mut b = GraphBuilder::new(DIM, metric, kernel, &p).unwrap();
        b.add_many_owned(&ids, stored, 1, &mut Pace::new(), &|_, _| Ok(()))
            .unwrap();
        let mut built = b.finish();
        let kept = Kept::F32(std::mem::take(&mut built.vectors));
        let bytes = built_image_with(built, DIM, metric, p, &vec![0; n], true);
        (bytes, kept, again)
    }

    /// issue #747: the exact top 10 collected while the rows go by, and the recall of the candidates of the walk, are those of the scan over
    /// the kept rows and the rescored walk: the same effort and the same recall at every beam, whatever the number of threads of the scan
    #[test]
    fn a_measurement_on_codes_is_the_one_on_the_kept_rows() {
        let n = 3000;
        for metric in [Metric::L2, Metric::Cosine] {
            let v = rows(n);
            let (bytes, kept, again) = on_codes(&v, metric);
            let seg = Segment::from_image_ref(&bytes, Path::new("<test>"), SumOrder::Scalar, true)
                .unwrap();
            let held = BuildRows {
                seg: &seg,
                kept: &kept,
            };
            // the rows that the adapter hands over are the rows of `BuildRows`, to the bit
            let mut buf = Vec::new();
            for r in 0..n {
                assert_eq!(
                    Rows::row(&held, r, &mut buf),
                    &again[r * DIM..(r + 1) * DIM]
                );
            }
            let want = measure(&seg, &held, Some(&held), 1, true, NEVER);
            let sample = sample_rows(seg.info.seed, n, SAMPLE);
            for threads in [1, 3] {
                let queries: Vec<Vec<f32>> = sample
                    .iter()
                    .map(|&r| again[r * DIM..(r + 1) * DIM].to_vec())
                    .collect();
                let mut exact = Exact::new(sample.clone(), queries, seg.kernel, metric, threads);
                for row in again.as_chunks::<DIM>().0 {
                    exact.push(row);
                }
                let got = measure_codes(&seg, exact, threads, true, NEVER);
                assert_eq!(got.recalls, want.recalls, "{metric:?} {threads} threads");
                assert_eq!(got.chosen, want.chosen);
            }
        }
    }

    /// a row with an infinite value (an unsampled one: as a query it makes NaN of every distance), or a zero vector (sampled or not) (under cosine too), goes through the scan as before: the same
    /// answer as the scan over the kept rows. A value that is not a number makes every distance of its row NaN, whose order the rescore of a
    /// walk and the sort of the exact scan do not agree on, so there the two measurements are not compared (next test)
    #[test]
    fn rows_that_are_not_finite_or_are_zero_go_through_the_scan_as_before() {
        let n = 2000;
        for metric in [Metric::L2, Metric::Cosine] {
            let mut v = rows(n);
            let sample = sample_rows(42, n, SAMPLE);
            let plain: Vec<usize> = (0..n).filter(|r| !sample.contains(r)).collect();
            v[plain[13] * DIM..(plain[13] + 1) * DIM].fill(0.0);
            if metric == Metric::L2 {
                // under cosine an infinite value makes a NaN row (its norm is infinite), and a sampled zero query is at one distance from
                // every row, where the order of ties differs between a rescore and the scan: both are the NaN and tie cases, not compared
                v[plain[7] * DIM + 2] = f32::INFINITY;
                v[plain[11] * DIM + 4] = f32::NEG_INFINITY;
                v[sample[9] * DIM..(sample[9] + 1) * DIM].fill(0.0);
            }
            let (bytes, kept, again) = on_codes(&v, metric);
            let seg = Segment::from_image_ref(&bytes, Path::new("<test>"), SumOrder::Scalar, true)
                .unwrap();
            let held = BuildRows {
                seg: &seg,
                kept: &kept,
            };
            let want = measure(&seg, &held, Some(&held), 1, true, NEVER);
            let queries: Vec<Vec<f32>> = sample
                .iter()
                .map(|&r| again[r * DIM..(r + 1) * DIM].to_vec())
                .collect();
            let mut exact = Exact::new(sample.clone(), queries, seg.kernel, metric, 1);
            for row in again.as_chunks::<DIM>().0 {
                exact.push(row);
            }
            let got = measure_codes(&seg, exact, 1, true, NEVER);
            assert_eq!(got.recalls, want.recalls, "{metric:?}");
        }
    }

    #[test]
    fn a_value_that_is_not_a_number_does_not_stop_the_measurement() {
        let n = 2000;
        for metric in [Metric::L2, Metric::Cosine] {
            let mut v = rows(n);
            let sample = sample_rows(42, n, SAMPLE);
            v[sample[3] * DIM] = f32::NAN;
            v[(sample[4] + 1) * DIM + 1] = f32::NAN;
            let (bytes, kept, again) = on_codes(&v, metric);
            let seg = Segment::from_image_ref(&bytes, Path::new("<test>"), SumOrder::Scalar, true)
                .unwrap();
            let held = BuildRows {
                seg: &seg,
                kept: &kept,
            };
            let _ = measure(&seg, &held, Some(&held), 2, true, NEVER);
            let queries: Vec<Vec<f32>> = sample
                .iter()
                .map(|&r| again[r * DIM..(r + 1) * DIM].to_vec())
                .collect();
            let mut exact = Exact::new(sample.clone(), queries, seg.kernel, metric, 2);
            for row in again.as_chunks::<DIM>().0 {
                exact.push(row);
            }
            let got = measure_codes(&seg, exact, 2, true, NEVER);
            assert!(got.recalls.iter().all(|r| (0.0..=1.0).contains(&r.1)));
        }
    }

    /// the two measurements on rows at equal distances (issue #747, review): every row one of 40 identical vectors, and a mix of identical
    /// clusters and distinct rows
    #[test]
    fn a_measurement_on_codes_agrees_with_the_kept_rows_where_distances_tie() {
        let n = 2000;
        let base = rows(40);
        for metric in [Metric::L2, Metric::Cosine] {
            for distinct in [0usize, 700] {
                let fresh = rows(n);
                let mut v = Vec::with_capacity(n * DIM);
                for i in 0..n {
                    let src = if i < distinct {
                        &fresh[i * DIM..(i + 1) * DIM]
                    } else {
                        &base[(i % 40) * DIM..(i % 40 + 1) * DIM]
                    };
                    v.extend_from_slice(src);
                }
                let (bytes, kept, again) = on_codes(&v, metric);
                let seg =
                    Segment::from_image_ref(&bytes, Path::new("<test>"), SumOrder::Scalar, true)
                        .unwrap();
                let held = BuildRows {
                    seg: &seg,
                    kept: &kept,
                };
                let want = measure(&seg, &held, Some(&held), 1, true, NEVER);
                let sample = sample_rows(seg.info.seed, n, SAMPLE);
                let queries: Vec<Vec<f32>> = sample
                    .iter()
                    .map(|&r| again[r * DIM..(r + 1) * DIM].to_vec())
                    .collect();
                let mut exact = Exact::new(sample, queries, seg.kernel, metric, 1);
                for row in again.as_chunks::<DIM>().0 {
                    exact.push(row);
                }
                let got = measure_codes(&seg, exact, 1, true, NEVER);
                // Rows at one distance are the same answer to a query. The scan over kept rows counts the walk's final top 10 against the
                // ten that the row number picks among them, so it counts a tied row that the walk returned instead as a miss (0.2 against 0.99
                // with 40 identical vectors). The codes only count the candidates against the same ten, which is never more than the rows
                // at the right distance that the walk found, so it is at least the kept-row figure and not above the real recall.
                for (a, b) in got.recalls.iter().zip(&want.recalls) {
                    assert!(a.1 >= b.1, "{metric:?} {distinct} distinct: {a:?} {b:?}");
                    assert!(a.1 <= 1.0);
                }
                if distinct == 0 {
                    assert!(got.recalls.iter().all(|r| r.1 > 0.9), "{:?}", got.recalls);
                }
            }
        }
    }

    /// a build on codes of `MEASURE_MIN_ROWS` rows of `v` (L2), and the parameters it was built with
    fn code_build(v: &[f32]) -> (Built, GraphParams) {
        let n = v.len() / DIM;
        let mut p = GraphParams::defaults();
        p.sq8 = true;
        p.build_precision = Some(crate::config::BuildPrecision::Sq8Sym);
        let ids: Vec<i64> = (0..n as i64).collect();
        let mut b = GraphBuilder::new(DIM, Metric::L2, Kernel::of(SumOrder::Scalar), &p).unwrap();
        b.add_many_owned(&ids, v.to_vec(), 2, &mut Pace::new(), &|_, _| Ok(()))
            .unwrap();
        (b.finish(), p)
    }

    /// the reader of a host whose rows `change` has changed (value moved) or `gone` has deleted since the build
    fn reader<'a>(
        v: &'a [f32],
        changed: &'a dyn Fn(usize) -> bool,
        gone: &'a dyn Fn(usize) -> bool,
    ) -> impl FnMut(usize, &mut Vec<f32>) -> bool + 'a {
        move |at: usize, out: &mut Vec<f32>| {
            out.extend_from_slice(&v[at * DIM..(at + 1) * DIM]);
            if changed(at) {
                out[0] += 0.25;
            }
            !gone(at)
        }
    }

    fn footer_effort(bytes: &[u8]) -> u32 {
        effort_of_image(bytes, true)
    }

    fn run_image(v: &[f32], read: ReadRow<'_>, inherited: u32) -> Vec<u8> {
        let (b, p) = code_build(v);
        let vers = vec![0i64; v.len() / DIM];
        measured_image_on_codes(
            b,
            DIM,
            Metric::L2,
            p,
            &vers,
            SumOrder::Scalar,
            2,
            Some(read),
            inherited,
        )
    }

    /// issue #746, case (a): rows that were updated and rows that were deleted between the two reads, sampled ones among them, are left out
    /// and do not end the measurement: the sample keeps its size, none of its rows is one that changed, the exact answers and the walks do
    /// not see them (the segment is measured and not left at the default)
    #[test]
    fn rows_that_changed_since_the_build_are_left_out_of_the_measurement() {
        let n = MEASURE_MIN_ROWS;
        let v = rows(n);
        let (b, p) = code_build(&v);
        let first = sample_of(p.seed, n).unwrap();
        // every 7th row is updated and every 11th is deleted, and so are the first 30 sampled rows (updated and deleted by turns)
        let changed = |at: usize| at % 7 == 3 || first[..30].iter().step_by(2).any(|&r| r == at);
        let gone =
            |at: usize| at % 11 == 5 || first[..30].iter().skip(1).step_by(2).any(|&r| r == at);
        let mut read = reader(&v, &changed, &gone);
        let exact = exact_of(
            &b,
            DIM,
            Metric::L2,
            &p,
            SumOrder::Scalar,
            2,
            &mut read,
            NEVER,
        )
        .unwrap();
        assert_eq!(exact.sample.len(), SAMPLE);
        assert!(exact.sample.windows(2).all(|w| w[0] < w[1]));
        assert!(exact.sample.iter().all(|&r| !changed(r) && !gone(r)));
        // 29 or 30 of the sampled rows were replaced, by rows that follow the sample in the draw
        assert!(first.iter().filter(|r| !exact.sample.contains(r)).count() >= 30);
        let want_hidden = (0..n).filter(|&r| changed(r) || gone(r)).count();
        let hidden: usize = exact.hidden.iter().map(|w| w.count_ones() as usize).sum();
        assert_eq!(hidden, want_hidden);
        // and the whole of it ends in a footer with a measured effort (before the fix: 0)
        let mut read = reader(&v, &changed, &gone);
        let bytes = run_image(&v, &mut read, 0);
        let e = footer_effort(&bytes);
        assert!(EFFORTS.contains(&(e as usize)), "effort {e}");
        // an inherited effort is not used when the segment measures its own
        let mut read = reader(&v, &changed, &gone);
        assert_eq!(footer_effort(&run_image(&v, &mut read, 640)), e);
    }

    /// issue #746, case (b): every row of the sample changed. The sample is made of the rows that follow it in the draw, and is as big
    #[test]
    fn a_sample_whose_rows_all_changed_is_drawn_again() {
        let n = MEASURE_MIN_ROWS;
        let v = rows(n);
        let (b, p) = code_build(&v);
        let first = sample_of(p.seed, n).unwrap();
        let changed = |at: usize| first.binary_search(&at).is_ok();
        let none = |_: usize| false;
        let mut read = reader(&v, &changed, &none);
        let exact = exact_of(
            &b,
            DIM,
            Metric::L2,
            &p,
            SumOrder::Scalar,
            2,
            &mut read,
            NEVER,
        )
        .unwrap();
        assert_eq!(exact.sample.len(), SAMPLE);
        assert!(exact.sample.iter().all(|r| !first.contains(r)));
        assert_eq!(
            exact
                .hidden
                .iter()
                .map(|w| w.count_ones() as usize)
                .sum::<usize>(),
            SAMPLE
        );
        let mut read = reader(&v, &changed, &none);
        let e = footer_effort(&run_image(&v, &mut read, 0));
        assert!(EFFORTS.contains(&(e as usize)), "effort {e}");
    }

    /// issue #746, case (c): too few rows are left, and the segment takes the largest effort of the segments it was merged from, else the
    /// default (0: a search takes `compactEfSearch`). The threshold is `MIN_SAMPLE` usable rows of the `SAMPLE + RESERVE` that are drawn
    #[test]
    fn a_segment_with_too_few_rows_left_takes_the_effort_of_its_inputs() {
        let n = MEASURE_MIN_ROWS;
        let v = rows(n);
        let (b, p) = code_build(&v);
        let draw = candidates_of(p.seed, n).unwrap();
        assert_eq!(draw.len(), SAMPLE + RESERVE);
        // all but MIN_SAMPLE - 1 of the drawn rows changed: too few
        let keep: Vec<usize> = draw[..MIN_SAMPLE - 1].to_vec();
        let changed = |at: usize| draw.contains(&at) && !keep.contains(&at);
        let none = |_: usize| false;
        let mut read = reader(&v, &changed, &none);
        assert!(
            exact_of(
                &b,
                DIM,
                Metric::L2,
                &p,
                SumOrder::Scalar,
                2,
                &mut read,
                NEVER
            )
            .is_none()
        );
        for (inherited, want) in [(0u32, 0u32), (320, 320)] {
            let mut read = reader(&v, &changed, &none);
            assert_eq!(footer_effort(&run_image(&v, &mut read, inherited)), want);
        }
        // one more usable row is enough
        let keep: Vec<usize> = draw[..MIN_SAMPLE].to_vec();
        let changed = |at: usize| draw.contains(&at) && !keep.contains(&at);
        let mut read = reader(&v, &changed, &none);
        assert_eq!(
            exact_of(
                &b,
                DIM,
                Metric::L2,
                &p,
                SumOrder::Scalar,
                2,
                &mut read,
                NEVER
            )
            .unwrap()
            .sample
            .len(),
            MIN_SAMPLE
        );
        // a row that cannot be read at all gives the same as a row that changed
        let gone = |_: usize| true;
        let mut read = reader(&v, &none, &gone);
        assert_eq!(footer_effort(&run_image(&v, &mut read, 480)), 480);
        // a segment that is not measured at all (too small) takes nothing, whatever its inputs had
        let small = rows(MEASURE_MIN_ROWS - 1);
        let mut read = reader(&small, &none, &gone);
        assert_eq!(footer_effort(&run_image(&small, &mut read, 480)), 0);
    }

    /// issue #746, case (d): rows that did not change give the sample, the exact answers and the effort that they gave before (the scan of
    /// every row, the walks that hide nothing)
    #[test]
    fn a_build_that_no_row_changed_under_is_measured_as_before() {
        let n = MEASURE_MIN_ROWS;
        let v = rows(n);
        let (b, p) = code_build(&v);
        let none = |_: usize| false;
        let mut read = reader(&v, &none, &none);
        let exact = exact_of(
            &b,
            DIM,
            Metric::L2,
            &p,
            SumOrder::Scalar,
            2,
            &mut read,
            NEVER,
        )
        .unwrap();
        let first = sample_of(p.seed, n).unwrap();
        assert_eq!(exact.sample, first);
        assert!(exact.hidden.is_empty());
        // the same exact lists as a scan that is fed every row in turn with no skip
        let queries: Vec<Vec<f32>> = first
            .iter()
            .map(|&r| v[r * DIM..(r + 1) * DIM].to_vec())
            .collect();
        let mut plain = Exact::new(
            first.clone(),
            queries,
            Kernel::of(SumOrder::Scalar),
            Metric::L2,
            2,
        );
        for row in v.as_chunks::<DIM>().0 {
            plain.push(row);
        }
        let mut exact = exact;
        assert_eq!(exact.finish(), plain.finish());
        // and the footer holds the effort that the measurement of that scan chooses
        let mut read = reader(&v, &none, &none);
        let bytes = run_image(&v, &mut read, 640);
        let seg =
            Segment::from_image_ref(&bytes, Path::new("<t>"), SumOrder::Scalar, true).unwrap();
        let queries: Vec<Vec<f32>> = first
            .iter()
            .map(|&r| v[r * DIM..(r + 1) * DIM].to_vec())
            .collect();
        let mut exact = Exact::new(first, queries, seg.kernel, Metric::L2, 2);
        for row in v.as_chunks::<DIM>().0 {
            exact.push(row);
        }
        assert_eq!(
            measure_codes(&seg, exact, 2, false, NEVER).chosen as u32,
            seg.info.measured_effort
        );
        // the draw behind it: a longer draw only adds rows behind the sample
        assert_eq!(
            draw_rows(42, n, SAMPLE + RESERVE)[..SAMPLE],
            draw_rows(42, n, SAMPLE)[..]
        );
    }

    /// a walk that hides rows is the walk of a real search: a hidden row is walked through and never a result, so the beam holds visible rows
    /// only. With a share of the rows hidden, the candidates of a walk are visible rows (at least `K`), and the hidden rows are not among them
    #[test]
    fn a_walk_over_hidden_rows_returns_visible_rows_only() {
        let n = 3000;
        let v = rows(n);
        let (bytes, _kept, _again) = on_codes(&v, Metric::L2);
        let seg =
            Segment::from_image_ref(&bytes, Path::new("<test>"), SumOrder::Scalar, true).unwrap();
        let mut bits = vec![0u64; n.div_ceil(64)];
        let hide = |r: usize| r.is_multiple_of(3);
        for r in (0..n).filter(|&r| hide(r)) {
            bits[r >> 6] |= 1 << (r & 63);
        }
        let mut s = Scratch::new();
        for q in [5usize, 101, 2000] {
            let query = v[q * DIM..(q + 1) * DIM].to_vec();
            let rows =
                candidates_leaving_out(&seg, &query, q, K, 80, Some(Hidden::Bits(&bits)), &mut s);
            assert!(rows.len() >= K);
            assert!(rows.iter().all(|&r| !hide(r as usize) && r as usize != q));
            // the beam holds as many visible rows as it does with nothing hidden, so a hidden row does not shorten the walk
            let plain = candidates_leaving_out(&seg, &query, q, K, 80, None, &mut s);
            assert_eq!(rows.len(), plain.len());
        }
    }

    /// Rows of which the SQ8 codes keep little: the first value is +1000 or -1000 (by the parity of the row), so a step of a row's codes is
    /// about 4 and every other value, which lies in [-0.5, 0.5), falls on one of two codes.
    fn coarse_rows(n: usize) -> Vec<f32> {
        let mut v = rows(n);
        for (i, row) in v.as_chunks_mut::<DIM>().0.iter_mut().enumerate() {
            row[0] = if i.is_multiple_of(2) { 1000.0 } else { -1000.0 };
        }
        v
    }

    /// no row has a link, so every walk ends with one row and every search is answered by the scan
    fn cut_links(seg: &mut Segment) {
        seg.off0 = vec![0; seg.info.n + 1];
        seg.edges0 = Vec::new();
    }

    /// the recall at beam `ef` of the searches that a tier makes of `seg` for the sampled rows, each without its own row (and without the
    /// hidden ones), against `top`
    fn real_recall(
        seg: &Segment,
        ef: usize,
        sample: &[usize],
        queries: &[Vec<f32>],
        top: &[Vec<i64>],
        source: Option<&dyn VectorSource>,
        hidden: Option<Hidden<'_>>,
    ) -> f64 {
        let mut s = Scratch::new();
        let mut found = 0;
        for (qi, q) in queries.iter().enumerate() {
            let own = seg.ids[sample[qi]];
            let others = |id: i64| id != own;
            let mut p = SearchParams::new(K, ef).compact_ef(ef).filter(&others);
            if let Some(source) = source {
                p = p.vectors(source);
            }
            let one = [crate::index::Source {
                segment: seg,
                hidden,
                ef,
                live: seg.info().n,
            }];
            let mut lists = Vec::new();
            let out = crate::index::search_sources(&one, q, &p, ef, &mut s, &mut lists);
            assert_eq!(out.scans, 1, "a real search scans here");
            let hits = lists.iter().flatten();
            found += hits.filter(|h| top[qi].contains(&h.id)).count();
        }
        found as f64 / (queries.len() * K) as f64
    }

    /// the recalls of a measurement of walks that all end short are those of the searches of a tier, and the beam is the first with the most
    fn assert_as_searched(
        got: &Measured,
        metric: Metric,
        mut want: impl FnMut(usize) -> f64,
        about: &str,
    ) {
        // normalized for cosine some fp32 distances of these rows tie, and the measurement and a tier may then take another of the tied
        // rows, a few hits of the 2,000 either way
        let ties = if metric == Metric::Cosine { 0.005 } else { 0.0 };
        let mut most = (0, 0.0);
        for &(ef, r) in &got.recalls {
            let w = want(ef);
            assert!((r - w).abs() <= ties, "{about} beam {ef}: {r} against {w}");
            if r > most.1 {
                most = (ef, r);
            }
        }
        // no beam reaches the target, and none above the second (120, more than `SCAN_RESCORE`) does better
        assert_eq!(got.recalls.len(), EFFORTS.len(), "{about}");
        assert_eq!(got.chosen, most.0, "{about}");
        assert!(got.chosen <= EFFORTS[1], "{about}: {}", got.chosen);
    }

    /// issue #750: a walk that ends short is scored by the scan of a real search, which rescores a bounded shortlist of the codes, and not
    /// as if it found the exact answer. On every code form: fp32 rows, the fp16 copy, codes alone, rows at the host, centred codes, and
    /// the 1-bit records.
    #[test]
    #[cfg_attr(miri, ignore = "builds graphs")]
    fn a_walk_that_ends_short_has_the_recall_of_the_scan_of_a_real_search() {
        // (fp16 copy, codes alone, centred codes, rows at the host, 1-bit records)
        let forms = [
            (false, false, false, false, false),
            (true, false, false, false, false),
            (false, false, false, true, false),
            (false, false, true, false, false),
            (false, false, true, true, false),
            (false, true, false, false, false),
            (false, true, true, false, false),
            (false, true, false, false, true),
        ];
        let n = 3000;
        let v = coarse_rows(n);
        for metric in [Metric::L2, Metric::Cosine] {
            for form in forms {
                let (fp16, codes_only, centred, external, one_bit) = form;
                let (mut b, mut p) = built(&v, metric);
                (p.fp16, p.sq8_only) = (fp16, codes_only);
                if centred {
                    // the build has coded about no mean: code the rows again about their own
                    p.sq8_centered = Some(true);
                    let mut g =
                        GraphBuilder::new(DIM, metric, Kernel::of(SumOrder::Scalar), &p).unwrap();
                    let row = |i| (i as i64, &v[i * DIM..(i + 1) * DIM]);
                    g.add_many(n, &row, false, 1, &mut Pace::new(), &|_, _| Ok(()))
                        .unwrap();
                    b = g.finish();
                    assert!(!b.sq8.as_ref().unwrap().mean.is_empty());
                }
                let kept = external.then(|| Kept::F32(std::mem::take(&mut b.vectors)));
                let mut seg =
                    Segment::from_built(b, DIM, metric, p, &vec![0; n], external, SumOrder::Scalar)
                        .unwrap();
                cut_links(&mut seg);
                if one_bit {
                    let plan = crate::rabitq::records::OneBitPlan {
                        threads: 1,
                        base: None,
                    };
                    let q8 = seg.sq8.as_ref().unwrap();
                    let records = OneBit::make(q8, DIM, metric, plan, &|| false).unwrap();
                    seg.one_bit
                        .store(crate::sync::Arc::new(Some(crate::sync::Arc::new(records))));
                }
                let host = kept.as_ref().map(|kept| BuildRows { seg: &seg, kept });
                let own = OwnRows(&seg);
                let held: &dyn Rows = match &host {
                    Some(h) => h,
                    None => &own,
                };
                let source = host.as_ref().map(|h| h as &(dyn VectorSource + Sync));
                let got = measure(&seg, held, source, 1, true, NEVER);
                let sample = sample_rows(seg.info.seed, n, SAMPLE);
                let mut buf = Vec::new();
                let queries: Vec<Vec<f32>> = sample
                    .iter()
                    .map(|&r| held.row(r, &mut buf).to_vec())
                    .collect();
                let top = truth(&seg, held, &sample, &queries, 1, NEVER);
                let want = |ef| {
                    let source = source.map(|x| x as &dyn VectorSource);
                    real_recall(&seg, ef, &sample, &queries, &top, source, None)
                };
                // with codes alone the truth is over the decoded rows, which the scan on codes ranks by: it finds them. Normalized for
                // cosine these rows decode to the same vector by parity, so which of them is returned is a tie and nothing is compared
                if codes_only && metric == Metric::Cosine {
                    continue;
                }
                if codes_only {
                    for &(ef, r) in &got.recalls {
                        assert_eq!(r, want(ef), "{metric:?} {form:?} beam {ef}");
                    }
                } else {
                    assert!(want(640) < TARGET, "{metric:?} {form:?}");
                    assert_as_searched(&got, metric, want, &format!("{metric:?} {form:?}"));
                }
            }
        }
    }

    /// the same for a build on codes that keeps no rows (`measure_codes`), with nothing hidden and with rows that are left out as hidden:
    /// the scan is the one of a search of a segment with marks
    #[test]
    #[cfg_attr(miri, ignore = "builds graphs")]
    fn a_short_walk_of_a_measurement_on_codes_has_the_recall_of_the_scan_of_a_real_search() {
        let n = 3000;
        let v = coarse_rows(n);
        for metric in [Metric::L2, Metric::Cosine] {
            for hide in [false, true] {
                let (bytes, kept, again) = on_codes(&v, metric);
                let mut seg =
                    Segment::from_image_ref(&bytes, Path::new("<test>"), SumOrder::Scalar, true)
                        .unwrap();
                cut_links(&mut seg);
                let held = BuildRows {
                    seg: &seg,
                    kept: &kept,
                };
                let out = |r: usize| hide && r % 3 == 1;
                let mut sample = sample_rows(seg.info.seed, n, SAMPLE);
                sample.retain(|&r| !out(r));
                let queries: Vec<Vec<f32>> = sample
                    .iter()
                    .map(|&r| again[r * DIM..(r + 1) * DIM].to_vec())
                    .collect();
                let mut exact = Exact::new(sample.clone(), queries.clone(), seg.kernel, metric, 1);
                for (r, row) in again.as_chunks::<DIM>().0.iter().enumerate() {
                    if out(r) {
                        exact.skip(n);
                    } else {
                        exact.push(row);
                    }
                }
                let bits = exact.hidden.clone();
                let got = measure_codes(&seg, exact, 1, true, NEVER);
                // the exact answer over the rows that are not left out
                let kernel = seg.kernel;
                let top: Vec<Vec<i64>> = sample
                    .iter()
                    .zip(&queries)
                    .map(|(&own, q)| {
                        let mut best = Vec::new();
                        for (r, row) in again.as_chunks::<DIM>().0.iter().enumerate() {
                            if r != own && !out(r) {
                                offer(&mut best, distance(&kernel, metric, q, row), r as u32);
                            }
                        }
                        best.iter().map(|&(_, r)| seg.ids[r as usize]).collect()
                    })
                    .collect();
                let hidden = hide.then(|| Hidden::Bits(&bits));
                let want = |ef| real_recall(&seg, ef, &sample, &queries, &top, Some(&held), hidden);
                assert!(want(640) < TARGET, "{metric:?} {hide}");
                assert_as_searched(&got, metric, want, &format!("{metric:?} {hide}"));
            }
        }
    }

    /// issue #750: with the scan of the short walks counted as it is, the other walks have to make up for it, and full credit would pick a
    /// beam that is too small. When no beam can, the first beam with the most recall is chosen.
    #[test]
    fn short_walks_that_miss_rows_ask_for_a_larger_beam_only_where_it_helps() {
        // one query in ten ends short; `walked` is the recall of the others at each beam
        let mixed = |walked: [f64; 7], scan: f64| {
            pick(false, |ef| {
                let at = EFFORTS.iter().position(|&e| e == ef).unwrap();
                0.9 * walked[at] + 0.1 * scan
            })
            .chosen
        };
        let walked = [0.985, 0.995, 0.999, 1.0, 1.0, 1.0, 1.0];
        assert_eq!(mixed(walked, 1.0), 80, "full credit");
        assert_eq!(mixed(walked, 0.9), 120, "the scan misses a tenth");
        // the scan misses so much that no beam reaches the target
        assert_eq!(mixed(walked, 0.5), 240);
        assert_eq!(mixed([1.0; 7], 0.5), 80);
        let rising = [0.90, 0.91, 0.92, 0.93, 0.94, 0.95, 0.96];
        assert_eq!(mixed(rising, 1.0), 640);
    }
}
