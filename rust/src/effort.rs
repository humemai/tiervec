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

use crate::build::Built;
use crate::config::GraphParams;
use crate::crc32c::crc32c;
use crate::graph::{Scratch, search_leaving_out};
use crate::kernel::SumOrder;
use crate::segment::{Metric, Segment, f16_to_f32};
use crate::source::VectorSource;
use crate::writer::built_image_with;
use std::path::Path;

/// A segment with fewer rows keeps the default: the measurement is not worth its cost, and at 100,000 rows 80 was enough on every set tried.
pub const MEASURE_MIN_ROWS: usize = 50_000;
/// The beams that are tried, in order. A segment that none of them satisfies takes the last.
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
const K: usize = 10;

/// the rows of a segment as fp32, for the exact scan
trait Rows: Sync {
    fn row<'a>(&'a self, row: usize, buf: &'a mut Vec<f32>) -> &'a [f32];
}

/// the rows of a segment that holds its own vectors (fp32, or the fp16 copy widened)
struct OwnRows<'a>(&'a Segment);

impl Rows for OwnRows<'_> {
    fn row<'a>(&'a self, row: usize, buf: &'a mut Vec<f32>) -> &'a [f32] {
        self.0.row_into(row, buf)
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
    Half(Vec<u16>),
}

impl BuildRows<'_> {
    fn copy(&self, row: usize, out: &mut [f32]) {
        let dim = out.len();
        match self.kept {
            Kept::F32(v) => out.copy_from_slice(&v[row * dim..(row + 1) * dim]),
            Kept::Half(h) => {
                for (o, &w) in out.iter_mut().zip(&h[row * dim..(row + 1) * dim]) {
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

/// `count` distinct rows below `n`, a function of `seed` and `n` alone, in increasing order
fn sample_rows(seed: i64, n: usize, count: usize) -> Vec<usize> {
    let mut state = (seed as u64) ^ (n as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93);
    let mut rows: Vec<usize> = Vec::with_capacity(count);
    while rows.len() < count.min(n) {
        let r = (splitmix(&mut state) % n as u64) as usize;
        if let Err(at) = rows.binary_search(&r) {
            rows.insert(at, r);
        }
    }
    rows
}

fn distance(seg: &Segment, q: &[f32], v: &[f32]) -> f32 {
    let k = &seg.kernel;
    match seg.info.metric {
        Metric::L2 => (k.l2)(q, v),
        Metric::Cosine => 1.0 - (k.dot)(q, v),
        Metric::Dot => -(k.dot)(q, v),
    }
}

/// per sampled query, the `K` nearest rows other than the query's own, by an exact scan over all rows split over `threads`
fn truth(
    seg: &Segment,
    rows: &dyn Rows,
    sample: &[usize],
    queries: &[Vec<f32>],
    threads: usize,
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
                    let mut buf = Vec::new();
                    for row in t * per..((t + 1) * per).min(n) {
                        let v = rows.row(row, &mut buf);
                        for (qi, q) in queries.iter().enumerate() {
                            if sample[qi] == row {
                                continue;
                            }
                            let d = distance(seg, q, v);
                            let list = &mut best[qi];
                            if list.len() == K && d >= list[K - 1].0 {
                                continue;
                            }
                            let at = list.partition_point(|&(x, r)| (x, r) < (d, row as u32));
                            list.insert(at, (d, row as u32));
                            list.truncate(K);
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

/// the recall@10 of the left-out walks at beam `ef`: the mean over the sample of the share of the exact top 10 that the walk returned
fn recall_at(
    seg: &Segment,
    sample: &[usize],
    queries: &[Vec<f32>],
    truth: &[Vec<i64>],
    ef: usize,
    source: Option<&(dyn VectorSource + Sync)>,
    threads: usize,
) -> f64 {
    let threads = threads.clamp(1, 16).min(sample.len()).max(1);
    let per = sample.len().div_ceil(threads);
    let found: usize = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                scope.spawn(move || {
                    let mut s = Scratch::new();
                    let mut hit = 0usize;
                    for qi in t * per..((t + 1) * per).min(sample.len()) {
                        let ids = search_leaving_out(
                            seg,
                            &queries[qi],
                            sample[qi],
                            K,
                            ef,
                            source.map(|x| x as &dyn VectorSource),
                            &mut s,
                        );
                        // None: a real search would scan here, and the exact answer is all of the truth
                        hit += match ids {
                            Some(ids) => ids.iter().filter(|id| truth[qi].contains(id)).count(),
                            None => truth[qi].len(),
                        };
                    }
                    hit
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("the walks do not panic"))
            .sum()
    });
    found as f64 / (sample.len() * K) as f64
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
) -> Measured {
    let n = seg.info.n;
    let sample = sample_rows(seg.info.seed, n, SAMPLE);
    let mut buf = Vec::new();
    let queries: Vec<Vec<f32>> = sample
        .iter()
        .map(|&r| rows.row(r, &mut buf).to_vec())
        .collect();
    let truth = truth(seg, rows, &sample, &queries, threads);
    let mut recalls = Vec::new();
    let mut chosen = None;
    for &ef in &EFFORTS {
        let r = recall_at(seg, &sample, &queries, &truth, ef, source, threads);
        recalls.push((ef, r));
        if chosen.is_none() && r >= TARGET {
            chosen = Some(ef);
            if !all {
                break;
            }
        }
    }
    let chosen = chosen.unwrap_or(EFFORTS[EFFORTS.len() - 1]);
    Measured { recalls, chosen }
}

/// the effort that the measurement chooses for a segment that holds its own vectors (a test compares it with the footer's)
#[cfg(test)]
pub(crate) fn chosen_for(seg: &Segment, threads: usize) -> usize {
    measure(seg, &OwnRows(seg), None, threads, false).chosen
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

/// `built_image_with`, and for a segment that is measured (see `wanted`) the measured effort in its footer. The rows of the build are the
/// ones that the exact scan reads: fp32 from the build for a segment with external vectors, else what the segment holds (fp32, or the fp16
/// copy widened). The walk's rescore is the one of a search: from the segment's own vectors, or from the build's rows standing in for the
/// host's column. Peak memory is the image and the segment read from it, once each, for the time of the measurement.
#[allow(clippy::too_many_arguments)]
pub(crate) fn measured_image(
    mut built: Built,
    dim: usize,
    metric: Metric,
    params: GraphParams,
    vers: &[i64],
    external: bool,
    order: SumOrder,
    threads: usize,
) -> Vec<u8> {
    let wanted = wanted(&built, &params);
    let kept = (wanted && external).then(|| {
        if built.vectors.is_empty() {
            Kept::Half(std::mem::take(&mut built.half))
        } else {
            Kept::F32(std::mem::take(&mut built.vectors))
        }
    });
    let mut bytes = built_image_with(built, dim, metric, params, vers, external);
    if !wanted {
        return bytes;
    }
    let Ok(seg) = Segment::from_image_ref(&bytes, Path::new("<built segment>"), order, external)
    else {
        return bytes;
    };
    let chosen = match &kept {
        Some(kept) => {
            let rows = BuildRows { seg: &seg, kept };
            measure(&seg, &rows, Some(&rows), threads, false).chosen
        }
        None => measure(&seg, &OwnRows(&seg), None, threads, false).chosen,
    };
    drop(seg);
    set_effort(&mut bytes, chosen as u32);
    bytes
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
    let chosen = measure(&seg, &rows, Some(&rows), threads, false).chosen;
    drop(seg);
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
    let bytes = built_image_with(built, dim, metric, graph, &vers, external);
    let seg = Segment::from_image_ref(&bytes, Path::new("<probe>"), order, external)?;
    let build_secs = t0.elapsed().as_secs_f64();
    let t1 = std::time::Instant::now();
    let (leave_one_out, fp32): (Measured, Vec<f32>) = match &kept {
        Some(k) => {
            let rows = BuildRows { seg: &seg, kept: k };
            (measure(&seg, &rows, Some(&rows), threads, true), Vec::new())
        }
        None => (
            measure(&seg, &OwnRows(&seg), None, threads, true),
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
    let tr = truth(&seg, rows, &none, &qs, threads);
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
        let plain = heap.to_image_with(Some(&heap.quantized()), true);
        assert_eq!(effort_of_image(&plain, false), 0);
        let bytes = measure_relayout(plain.clone(), &heap, 0, SumOrder::Scalar, 2);
        let e = effort_of_image(&bytes, false);
        assert!(EFFORTS.contains(&(e as usize)), "effort {e}");
        // the number is the one that the measurement of this segment on its codes gives, and measuring again changes nothing
        let seg =
            Segment::from_image(plain.clone(), Path::new("<compact>"), SumOrder::Scalar).unwrap();
        assert_eq!(chosen_for(&seg, 2) as u32, e);
        assert!(measure_relayout(bytes.clone(), &heap, 0, SumOrder::Scalar, 2) == bytes);
        // too few rows, or RaBitQ codes: returned as they came
        assert!(measure_relayout(plain.clone(), &heap, 1, SumOrder::Scalar, 2) == plain);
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
        let kept = Kept::Half(half.clone());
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
        seg.info.measured_effort = 320;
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
}
