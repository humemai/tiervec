//! The search of one sealed graph, a port of `SealedGraph` (with `Heap` and `FilterPlan`). Every comparison and every tie follows the Java
//! code, so that the two return the same rows. The Java parts that serve writes are left out: soft deletes of a graph (the tier does not
//! use them), and the scratch state of a thread, which the caller of this crate owns ([`Scratch`]). A walk or a scan polls the `SearchContext`
//! of the search before it looks at more than `POLL_INTERVAL` candidates (`Poll` of Java); the count is in the scratch.

use crate::context::{Freshness, POLL_INTERVAL, SearchContext};
use crate::error::Error;
use crate::intq8::IntQuery;
use crate::kernel;
use crate::mapped::Vectors;
use crate::prefetch;
use crate::rabitq::RabitqQuery;
use crate::rabitq::records::OneBit;
use crate::segment::{Metric, Segment, Sq8};
use crate::source::VectorSource;
use crate::sq8mean::unit_scale;
use crate::sync::{AtomicU64, Ordering};

/// The rows of a segment that a search must not return: a bit set that a tombstone file wrote, or the marks of a live tier read as of a
/// version.
#[derive(Clone, Copy)]
pub(crate) enum Hidden<'a> {
    /// one bit per row, set for a hidden row
    Bits(&'a [u64]),
    /// the version at which each row was hidden, 0 for a visible row; a row is hidden at version `at` when its mark is not 0 and at most `at`
    Marks { marks: &'a [AtomicU64], at: u64 },
}

impl Hidden<'_> {
    pub(crate) fn is_hidden(&self, row: usize) -> bool {
        match self {
            Hidden::Bits(bits) => bits[row >> 6] >> (row & 63) & 1 != 0,
            Hidden::Marks { marks, at } => {
                let mark = marks[row].load(Ordering::Acquire);
                mark != 0 && mark <= *at
            }
        }
    }
}

/// One search result. A score is higher for a better match under every metric.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub id: i64,
    pub score: f32,
}

/// Issue #723: a row of a segment with external vectors is left unread only when its code distance, less what its codes are expected to add,
/// is this many standard deviations of their error above what would still count (`Search::host_bound`).
const HOST_SIGMAS: f32 = 4.0;
/// The deviations assume that the errors of the coordinates are independent. Each row that is read shows its real error, and reading stops
/// only while the root mean square of these, in deviations, is at most this. On real embeddings it is about 1; data with few distinct values
/// can round all its coordinates the same way, and is then read further, up to every candidate.
const HOST_MOST_RMS: f32 = 1.5;
/// the rows that are read before that mean is trusted
const HOST_LEAST_READS: usize = 8;

/// What a search of one segment found, for a caller that rescores across segments (`SealedGraph.Found`, issue #326): either the hits
/// in fp32 already (a scan or a graph without codes), or the rows that a walk or a scan on SQ8 codes picked, best first by `d` (the
/// distance on the codes, lower is better), with no row rescored. For a codes-only segment `slack` says for each row how far `d` can lie from
/// the distance that the rescore would give (`Search::slack`); it is empty for every other segment.
pub(crate) enum Found {
    Hits(Vec<Hit>),
    Codes {
        rows: Vec<u32>,
        d: Vec<f32>,
        slack: Vec<f32>,
    },
}

/// Which ids a search may return. Every `Fn(i64) -> bool` is one.
pub trait IdFilter {
    fn allows(&self, id: i64) -> bool;

    /// How many ids the filter allows, when that is known (`SizedIdFilter` of Java). With at most `ef` of them a search scans and does
    /// not walk.
    fn allowed_count(&self) -> Option<u64> {
        None
    }
}

impl<F: Fn(i64) -> bool> IdFilter for F {
    fn allows(&self, id: i64) -> bool {
        self(id)
    }
}

/// The parameters of one search.
#[derive(Clone, Copy)]
pub struct SearchParams<'a> {
    pub(crate) k: usize,
    pub(crate) ef: usize,
    /// the beam of a segment that walks on SQ8 codes, and the most rows that the tier rescores for them; `None` is `ef`
    pub(crate) ef_compact: Option<usize>,
    /// the search names no effort for the segments that walk on codes: `ef_compact` is a floor, and each segment walks with the larger of it
    /// and the beam in its footer (`SegmentInfo::measured_effort`): measured by its build, or carried over by a merge that kept the graph
    /// (`effort.rs`). Set by `default_params`; `compact_ef` clears it
    pub(crate) measured: bool,
    /// a smaller segment of codes alone walks with a narrower beam (`small_segment_beam`)
    pub(crate) small_beam: bool,
    /// a walk on 1-bit records also goes down the upper layers on their estimates (`one_bit_descent`)
    pub(crate) one_bit_descent: bool,
    /// the walk asks for the visited marks of a neighbor list before it reads them (`early_marks`)
    pub(crate) early_marks: bool,
    /// a scan of the tail's codes takes their dots in integers (`integer_tail`)
    pub(crate) integer_tail: bool,
    pub(crate) scan_below: f64,
    pub(crate) walk_first: bool,
    pub(crate) filter: Option<&'a dyn IdFilter>,
    pub(crate) context: Option<&'a dyn SearchContext>,
    pub(crate) freshness: Freshness,
    /// where a segment with external vectors reads the rows that it rescores
    pub(crate) vectors: Option<&'a dyn VectorSource>,
}

impl<'a> SearchParams<'a> {
    /// At most `k` hits with a beam of `ef` (a beam below `k` is raised to `k`).
    pub fn new(k: usize, ef: usize) -> Self {
        SearchParams {
            k,
            ef,
            ef_compact: None,
            measured: false,
            small_beam: true,
            one_bit_descent: false,
            early_marks: false,
            integer_tail: true,
            scan_below: DEFAULT_BELOW,
            walk_first: true,
            filter: None,
            context: None,
            freshness: Freshness::Fresh,
            vectors: None,
        }
    }

    /// Stops the search when the context says so (`search(q, k, allow, context)` of Java): the search returns `Error::SearchCancelled`.
    pub fn context(mut self, context: &'a dyn SearchContext) -> Self {
        self.context = Some(context);
        self
    }

    /// The host's vectors, for the segments that keep none of their own (issue #577): the walk runs on the SQ8 codes and the candidates are
    /// rescored from this source. A segment with its own vectors ignores it.
    pub fn vectors(mut self, vectors: &'a dyn VectorSource) -> Self {
        self.vectors = Some(vectors);
        self
    }

    /// Whether the tails are searched; `Freshness::Fresh` is the default.
    pub fn freshness(mut self, freshness: Freshness) -> Self {
        self.freshness = freshness;
        self
    }

    /// The beam of the segments that walk on SQ8 codes (the compact layout) and the most rows that the tier rescores in fp32 for them
    /// (`compactEfSearch`); a call that names none uses the beam `ef` for both, as `search(q, k, allow, ef)` of Java does. Under
    /// `graph.sq8Only` the tier decodes fewer: those of the rows that can be among the `k` best of their segment.
    pub fn compact_ef(mut self, ef: usize) -> Self {
        self.ef_compact = Some(ef);
        self.measured = false;
        self
    }

    /// On by default. When on, a segment that holds codes alone (`graph.sq8Only`) and has fewer live rows than the largest segment of the
    /// search walks with the beam `max(k, min(beam, 128), ceil(beam * (live rows / live rows of the largest)^0.75))` instead of the full
    /// beam: its best rows compete with those of the larger segments, so it needs to find fewer of its own. A beam of 128 or less is not
    /// narrowed, since a small segment can hold most of the true neighbors (the rows of a new topic). The narrowed beam may be below
    /// `compactEfSearch` and below the beam that the segment's build measured. It does nothing in a search with a filter.
    pub fn small_segment_beam(mut self, on: bool) -> Self {
        self.small_beam = on;
        self
    }

    /// Research switch, off by default. When on, a segment that walks on 1-bit records also goes down the upper layers of its graph on their
    /// estimates: each step is one estimate a neighbor instead of one 8-bit distance, and the walk of layer 0 starts where the estimates
    /// lead. It changes no file and no memory.
    #[doc(hidden)]
    pub fn one_bit_descent(mut self, on: bool) -> Self {
        self.one_bit_descent = on;
        self
    }

    /// Research switch, off by default. When on, the walk asks the cache for the visited marks of a whole neighbor list before it reads
    /// them: they are at random places of an array of 2 bytes a row. The hits are the same.
    #[doc(hidden)]
    pub fn early_marks(mut self, on: bool) -> Self {
        self.early_marks = on;
        self
    }

    /// Research arm: on by default. When on, the scan of the rows that are not yet sealed takes the dots with their 8-bit codes in
    /// 16-bit integers, as the walk of a graph does, and widens the bound of each row by what the rounding of the query can add. The hits
    /// and their scores are the same. It changes no file and no memory.
    #[doc(hidden)]
    pub fn integer_tail(mut self, on: bool) -> Self {
        self.integer_tail = on;
        self
    }

    /// A search that names no effort for the segments that walk on codes (`default_params`): `floor` (`compactEfSearch`) is the least beam,
    /// and a segment whose build measured a larger one walks with that. The number belongs to the segment searched alone.
    pub(crate) fn compact_floor(mut self, floor: usize) -> Self {
        self.ef_compact = Some(floor);
        self.measured = true;
        self
    }

    /// the beam of a walk on the codes of `seg`: the named one, or for a search that names none the larger of the floor and the measured one
    pub(crate) fn beam_of(&self, seg: &Segment) -> usize {
        let named = self.ef_compact.unwrap_or(self.ef).max(self.k);
        if self.measured {
            named.max(seg.info.measured_effort as usize)
        } else {
            named
        }
    }

    /// Returns only ids that the filter allows.
    pub fn filter(mut self, filter: &'a dyn IdFilter) -> Self {
        self.filter = Some(filter);
        self
    }

    /// The scan-first threshold of filtered searches (`filterScanBelow` of Java), 0.02 by default. A filtered search walks first; a walk
    /// that has asked the filter more than 5 times `ef` and has not ended takes a sample of 256 rows, and when the sampled share is at
    /// most this threshold the exact scan answers, otherwise the walk goes on. 0 is off: the walk, with its fallback to the scan. In a
    /// timed check against 0 in both ports (issue #298, `results/298w`), no cell was slower and none lost recall.
    pub fn scan_below(mut self, share: f64) -> Self {
        self.scan_below = share;
        self
    }

    /// Walk first (issue #298), on by default and not part of the API. Off, a threshold above 0 takes the sample before the walk and
    /// scans from the start when it says so: the plan of `results/280` and `results/298`, which the benches and tests keep for
    /// comparison. On, a filtered search walks first, and takes the sample (and the scan when the sample says so) only when the walk
    /// has asked the filter more than `WALK_FIRST` times `ef` and has not ended; its hits are those of the walk at 0 whenever the scan
    /// does not answer.
    #[doc(hidden)]
    pub fn walk_first(mut self, on: bool) -> Self {
        self.walk_first = on;
        self
    }

    pub(crate) fn check(&self, query: &[f32], dim: usize) -> Result<(), Error> {
        if query.len() != dim {
            return Err(Error::Argument(format!(
                "the query has dimension {}, the index {dim}",
                query.len()
            )));
        }
        if !(0.0..=1.0).contains(&self.scan_below) {
            return Err(Error::Argument(format!(
                "scan_below must be in [0, 1], got {}",
                self.scan_below
            )));
        }
        Ok(())
    }
}

/// A binary min-heap on a float key with a row as payload. For a max-heap the key is negated. The order of equal keys is that of Java.
#[derive(Default)]
pub(crate) struct Heap {
    keys: Vec<f32>,
    rows: Vec<u32>,
}

impl Heap {
    pub(crate) fn clear(&mut self) {
        self.keys.clear();
        self.rows.clear();
    }

    pub(crate) fn len(&self) -> usize {
        self.keys.len()
    }

    pub(crate) fn top(&self) -> Option<(f32, u32)> {
        Some((*self.keys.first()?, self.rows[0]))
    }

    pub(crate) fn push(&mut self, key: f32, row: u32) {
        let mut i = self.keys.len();
        self.keys.push(key);
        self.rows.push(row);
        while i > 0 {
            let p = (i - 1) >> 1;
            if self.keys[p] <= key {
                break;
            }
            self.keys[i] = self.keys[p];
            self.rows[i] = self.rows[p];
            i = p;
        }
        self.keys[i] = key;
        self.rows[i] = row;
    }

    pub(crate) fn pop(&mut self) {
        let (Some(key), Some(row)) = (self.keys.pop(), self.rows.pop()) else {
            return;
        };
        let len = self.keys.len();
        if len == 0 {
            return;
        }
        let mut i = 0;
        loop {
            let mut c = 2 * i + 1;
            if c >= len {
                break;
            }
            if c + 1 < len && self.keys[c + 1] < self.keys[c] {
                c += 1;
            }
            if self.keys[c] >= key {
                break;
            }
            self.keys[i] = self.keys[c];
            self.rows[i] = self.rows[c];
            i = c;
        }
        self.keys[i] = key;
        self.rows[i] = row;
    }
}

/// What a `Scratch` marks a visited row with: two bytes a row, so that half as much of the cache and of the TLB goes to the marks as with
/// four. The marks are cleared once in 65,535 searches.
type Mark = u16;

/// The working memory of searches: reuse one for one search after another. It belongs to one thread at a time.
pub struct Scratch {
    /// the research switches of the walk (issue #752)
    switches: walk::Walk,
    /// the visited rows under `Walk::hash_seen`
    seen: walk::Seen,
    /// the walk that saw a row last
    stamp: Vec<Mark>,
    walk: Mark,
    candidates: Heap,
    results: Heap,
    query: Vec<f32>,
    /// the rows of the last walk or scan with their distances, nearest first
    out: Vec<(f32, u32)>,
    /// the candidates that may be looked at before the context is asked again, and whether it said stop (`Poll`)
    poll_left: usize,
    poll_stopped: bool,
    /// the rows whose fp32 vector the last search, scan or rescore on this scratch read, one per distance in fp32 (`Sc.fp32` of Java)
    pub(crate) fp32: u64,
    /// every distance that searches on this scratch have computed since it was made, on codes or in fp32 (the work of a search is the
    /// difference of two readings)
    work: u64,
    /// the exact scans that the last search of one segment ran (at most one): what a hosted tier counts for `searchesWithParallelScan`
    pub(crate) scans: u32,
    /// set by `set_prefetch` (a timing switch; the hits are the same): `None` is the automatic choice, `Some(false)` never asks for the rows of
    /// the neighbors before the walk scores them, `Some(true)` always does, for the rows that the walk reads
    prefetch: Option<bool>,
    /// `SearchParams::early_marks` of the search in progress
    early_marks: bool,
    /// the unvisited neighbors of the candidate that the walk looks at, and their distances (issue #722: scored four at a time, then accepted in
    /// list order)
    pick: Vec<u32>,
    dist: Vec<f32>,
    /// the lists of the walk on 1-bit records (`onebit.rs`)
    one_bit: onebit::Lists,
    /// the rows that walks expand, while a growth under the rule of DiskANN asks for them
    expanded: Vec<u32>,
    record: bool,
}

impl Default for Scratch {
    fn default() -> Self {
        Scratch {
            switches: walk::walk_default(),
            seen: Default::default(),
            stamp: Vec::new(),
            walk: 0,
            candidates: Default::default(),
            results: Default::default(),
            query: Vec::new(),
            out: Vec::new(),
            poll_left: 0,
            poll_stopped: false,
            fp32: 0,
            work: 0,
            scans: 0,
            prefetch: None,
            early_marks: false,
            pick: Vec::new(),
            dist: Vec::new(),
            one_bit: Default::default(),
            expanded: Vec::new(),
            record: false,
        }
    }
}

impl Scratch {
    /// the research switches of the walks on this scratch (issue #752)
    #[doc(hidden)]
    pub fn set_walk(&mut self, walk: Walk) {
        self.switches = walk;
    }

    /// `Walk::tail_ahead`
    pub(crate) fn tail_ahead(&self) -> bool {
        self.switches.tail_ahead
    }

    /// a growth links rows with `Walk::insert_width`
    pub(crate) fn use_insert_width(&mut self) {
        self.switches.width = self.switches.insert_width;
    }

    /// marks `row` as seen by this walk; false when it was
    #[inline(always)]
    fn mark(&mut self, row: usize) -> bool {
        if self.switches.hash_seen {
            return self.seen.insert(row as u32);
        }
        let mark = &mut self.stamp[row];
        let new = *mark != self.walk;
        *mark = self.walk;
        new
    }

    pub fn new() -> Self {
        Scratch::default()
    }

    /// the rows whose fp32 vector the last search of one segment read: a walk on codes reads about `ef` of them, a walk on fp32 reads every
    /// row that it visits. Over a host column (the SQLite adapter) only the candidates that can be among the `k` best are read. A tier search under `graph.sq8Only` decodes only the candidates that can be among the `k` best of their segment,
    /// about `k` of them
    pub fn fp32_reads(&self) -> u64 {
        self.fp32
    }

    /// the distances that every search on this scratch has computed so far, on SQ8 codes and in fp32: the work of one search is the
    /// difference of the readings before and after it. It does not depend on the clock, so it can be compared between machines. It counts the
    /// distances of the sealed segments (the walk and the rescore), not those of the exact scan of a tail.
    pub fn distance_work(&self) -> u64 {
        self.work
    }

    /// starts or stops the record of the rows that walks expand, and gives what was recorded
    pub(crate) fn record_expanded(&mut self, on: bool) -> Vec<u32> {
        self.record = on;
        std::mem::take(&mut self.expanded)
    }

    #[inline(always)]
    fn expands(&mut self, row: usize) {
        if self.record {
            self.expanded.push(row as u32);
        }
    }

    /// Forces the prefetch of the walk off (`Some(false)`) or on (`Some(true)`, for SQ8 codes, fp32 rows and fp16 rows at any size), or
    /// returns to the automatic choice (`None`, the default: see `PREFETCH_MIN_CODE_BYTES`). The hits do not depend on it, only the time; it
    /// exists to time the walk with and without it (issue #607).
    #[doc(hidden)]
    pub fn set_prefetch(&mut self, force: Option<bool>) {
        self.prefetch = force;
    }

    /// asks the context now and starts a new interval; true when it says stop
    pub(crate) fn poll_now(&mut self, context: Option<&dyn SearchContext>) -> bool {
        let Some(context) = context else {
            return false;
        };
        if self.poll_stopped || context.expired() {
            self.poll_stopped = true;
            return true;
        }
        self.poll_left = POLL_INTERVAL;
        false
    }

    /// called before the next `n` candidates are looked at; true when the search has to stop
    pub(crate) fn poll_before(&mut self, context: Option<&dyn SearchContext>, n: usize) -> bool {
        if context.is_none() {
            return false;
        }
        let n = n.min(POLL_INTERVAL);
        if (self.poll_stopped || n > self.poll_left) && self.poll_now(context) {
            return true;
        }
        self.poll_left -= n;
        false
    }

    /// whether the context of the search in progress said stop
    pub(crate) fn poll_stopped(&self) -> bool {
        self.poll_stopped
    }

    /// starts a search: no stop yet
    pub(crate) fn poll_reset(&mut self) {
        self.poll_stopped = false;
        self.poll_left = 0;
    }

    /// room for walks of graphs of up to `n` rows, for a caller whose graph gains a row at a time (`grow.rs`)
    pub(crate) fn reserve(&mut self, n: usize) {
        if !self.switches.hash_seen && self.stamp.len() < n {
            self.stamp = vec![0; n];
            self.walk = 0;
        }
    }

    fn start_walk(&mut self, n: usize) {
        if self.switches.hash_seen {
            self.seen.clear();
            return;
        }
        if self.stamp.len() < n {
            self.stamp = vec![0; n];
        }
        self.walk = self.walk.wrapping_add(1);
        if self.walk == 0 {
            self.stamp.fill(0);
            self.walk = 1;
        }
    }

    /// moves the results, a max-heap, into `out`, nearest first
    fn drain_results(&mut self) {
        self.out.clear();
        self.out.resize(self.results.len(), (0.0, 0));
        for slot in self.out.iter_mut().rev() {
            if let Some((key, row)) = self.results.top() {
                *slot = (-key, row);
                self.results.pop();
            }
        }
    }
}

mod onebit;
mod walk;
pub use walk::{Walk, set_walk_default};
#[cfg(test)]
mod walk_tests;

/// What the walks of this process did, for the measurements of the feature `walk-count`: rows expanded, 1-bit estimates, 8-bit distances
/// of layer 0, and distances of the upper layers.
#[cfg(feature = "walk-count")]
pub mod walk_counts {
    use std::sync::atomic::{AtomicU64, Ordering};

    static TOTAL: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

    pub(crate) fn add(at: usize, n: usize) {
        TOTAL[at].fetch_add(n as u64, Ordering::Relaxed);
    }

    /// the counts since the last call
    pub fn take() -> [u64; 4] {
        std::array::from_fn(|i| TOTAL[i].swap(0, Ordering::Relaxed))
    }
}

#[inline(always)]
fn count_walk(_at: usize, _n: usize) {
    #[cfg(feature = "walk-count")]
    walk_counts::add(_at, _n);
}

/// The size of the SQ8 codes of a segment (rows times dimensions, in bytes) from which the walk asks for the rows of the neighbors before it
/// scores them (issue #607, item 1); below it the walk does not, since the prefetch costs more than it saves when the codes sit in the cache.
/// Measured on one EX63 P core, one thread, 768 dimensions, a shared host, random rows (`results/607-small`): the SQ8 walk was 0.927 times
/// as fast with the prefetch at 2,000 rows (1,536,000 bytes of codes, slower) and 1.082 times at 5,000 rows (3,840,000 bytes, faster), and
/// faster in every larger cell. 2 MiB lies between the two cells; where between them the crossover lies was not measured.
pub(crate) const PREFETCH_MIN_CODE_BYTES: usize = 2 << 20;

/// which rows the walk of one search asks for ahead of scoring
#[derive(Clone, Copy, PartialEq)]
enum Ahead {
    /// none: the default for fp32 and fp16 walks (they lose or tie at every measured size up to 100,000 rows, win only at 1,000,000 rows,
    /// the crossover is not measured, and fp16 was not measured), and for SQ8 and RaBitQ walks below `PREFETCH_MIN_CODE_BYTES`
    No,
    /// the SQ8 codes and their three factors
    Codes,
    /// the rows of the fp32 or fp16 vectors (only when forced on, for timing)
    Rows,
    /// the RaBitQ code and the factors of a row
    Rabitq,
}

/// what one search of one segment reads: the segment, the query as the kernels get it, and the rows that may be returned
struct Search<'a> {
    seg: &'a Segment,
    /// one bit per row, set for a row that a delete or a replace has hidden
    hidden: Option<Hidden<'a>>,
    filter: Option<&'a dyn IdFilter>,
    query_sum: f32,
    query_norm: f32,
    /// centered SQ8 codes under L2 (issue #779): the query less the mean of the segment, which the codes are scored against, and
    /// `query_sum` and `query_norm` are of it
    centered: Option<Vec<f32>>,
    /// centered SQ8 codes under cosine and dot: the dot of the query and the mean, added to every code dot. -0.0 otherwise, which adds to
    /// any `f32` without changing a bit
    shift: f32,
    q8: bool,
    /// the query in integers, for the dots of the walk with SQ8 codes; `None`: the float kernel of the segment
    int: Option<IntQuery>,
    /// what the walk asks for ahead of scoring, chosen once for the search
    ahead: Ahead,
    /// the query of the RaBitQ estimator, when the segment walks on RaBitQ codes (they replace the SQ8 codes for the walk)
    rabitq: Option<RabitqQuery>,
    context: Option<&'a dyn SearchContext>,
    vectors: Option<&'a dyn VectorSource>,
    /// the fp32 distances of this search, handed to the scratch when the search ends
    fp32: std::cell::Cell<u64>,
    /// the distances of this search that were scored on codes (the fp32 ones are in `fp32`)
    walked: std::cell::Cell<u64>,
    /// the row widened from the fp16 copy, reused by every distance of this search
    buf: std::cell::RefCell<Vec<f32>>,
}

impl Search<'_> {
    /// before the next `n` candidates: true when the context says stop
    fn stop(&self, s: &mut Scratch, n: usize) -> bool {
        s.poll_before(self.context, n)
    }

    fn passes(&self, row: usize) -> bool {
        self.hidden.is_none_or(|h| !h.is_hidden(row))
            && self.filter.is_none_or(|f| f.allows(self.seg.ids[row]))
    }

    /// the fp32 distance; smaller is nearer
    fn exact(&self, query: &[f32], row: usize) -> f32 {
        self.fp32.set(self.fp32.get() + 1);
        let k = &self.seg.kernel;
        let mut buf = self.buf.borrow_mut();
        let v = self.seg.row_into(row, &mut buf);
        match self.seg.info.metric {
            Metric::L2 => (k.l2)(query, v),
            // a codes-only row is read as the walk reads it, at length 1 (`unit_scale`)
            Metric::Cosine => match self.seg.sq8.as_ref().filter(|_| self.seg.info.sq8_only) {
                Some(sq8) => 1.0 - (k.dot)(query, v) * unit_scale(sq8.norm[row]),
                None => 1.0 - (k.dot)(query, v),
            },
            Metric::Dot => -(k.dot)(query, v),
        }
    }

    /// the fp32 distance of a row of a segment with external vectors, read from the host: `None` when the host has no vector for the id
    fn hosted(&self, query: &[f32], row: usize) -> Option<f32> {
        let source = self.vectors?;
        self.fp32.set(self.fp32.get() + 1);
        let k = &self.seg.kernel;
        let mut buf = self.buf.borrow_mut();
        buf.clear();
        buf.resize(self.seg.info.dim, 0.0);
        if !source.row(self.seg.ids[row], &mut buf) {
            return None;
        }
        // the host's column holds the vector as it was given: a cosine index normalizes it as the build does
        crate::view::normalize(k, self.seg.info.metric, &mut buf);
        Some(match self.seg.info.metric {
            Metric::L2 => (k.l2)(query, &buf),
            Metric::Cosine => 1.0 - (k.dot)(query, &buf),
            Metric::Dot => -(k.dot)(query, &buf),
        })
    }

    /// Asks the cache for everything that `distance` reads of `rows` (issue #607, #722): every cache line of each row, and for the SQ8 codes their
    /// three factors. The walk asks for the next group of four rows while it scores the one before, so the loads of a group overlap with the
    /// scoring of the group before it. A hosted vector is not here to ask for.
    #[inline(always)]
    fn warm(&self, rows: &[u32]) {
        if self.ahead == Ahead::No {
            return;
        }
        let dim = self.seg.info.dim;
        for &x in rows {
            let row = x as usize;
            match (self.ahead, self.seg.sq8.as_ref(), self.seg.rabitq.as_ref()) {
                (Ahead::Codes, Some(sq8), _) => {
                    prefetch::range(sq8.codes.row(row), 0, dim);
                    prefetch::range(&sq8.base, row, 1);
                    prefetch::range(&sq8.delta, row, 1);
                    prefetch::range(&sq8.norm, row, 1);
                }
                (Ahead::Rabitq, _, Some(r)) => r.codes.prefetch(&r.rq, row),
                _ => {
                    if let Vectors::Half(h) = &self.seg.vectors {
                        prefetch::range(h.row(row, dim), 0, dim);
                    } else if let Some(f) = self.seg.vectors.as_f32() {
                        prefetch::range(f, row * dim, dim);
                    }
                }
            }
        }
    }

    /// the distance of the walk: from the SQ8 codes when the graph has them
    fn distance(&self, query: &[f32], row: usize) -> f32 {
        if let (Some(r), Some(q)) = (self.seg.rabitq.as_ref(), self.rabitq.as_ref()) {
            self.walked.set(self.walked.get() + 1);
            let (score, _) = r.codes.estimate(&r.rq, q, row);
            return match self.seg.info.metric {
                Metric::L2 | Metric::Dot => -score,
                Metric::Cosine => 1.0 - score,
            };
        }
        let Some(sq8) = self.seg.sq8.as_ref().filter(|_| self.q8) else {
            return self.exact(query, row);
        };
        self.walked.set(self.walked.get() + 1);
        let codes = sq8.codes.row(row);
        let coded = self.centered.as_deref().unwrap_or(query);
        let dot = match &self.int {
            Some(int) => int.dot(codes),
            None => (self.seg.kernel.dot_q8)(coded, codes),
        };
        let dv = sq8.base[row] * self.query_sum + sq8.delta[row] * dot + self.shift;
        match self.seg.info.metric {
            Metric::L2 => self.query_norm - 2.0 * dv + sq8.norm[row],
            Metric::Cosine => 1.0 - dv * unit_scale(sq8.norm[row]),
            Metric::Dot => -dv,
        }
    }

    /// the rows and distances of the last walk or scan, as a `Found`
    fn found_of(&self, s: &Scratch) -> Found {
        Found::Codes {
            rows: s.out.iter().map(|&(_, row)| row).collect(),
            d: s.out.iter().map(|&(d, _)| d).collect(),
            slack: self.slack(&s.out),
        }
    }

    /// Issue #722. In a codes-only segment `exact` decodes the codes, so it and `distance` are the same number in real arithmetic and differ
    /// by the rounding of their sums, and by the rounding of the query where the walk took it in integers (`intq8`), which this bounds for each row of `out` (`rounding`). Empty for a segment that holds vectors,
    /// whose rescore reads something else than the walk.
    fn slack(&self, out: &[(f32, u32)]) -> Vec<f32> {
        let Some(sq8) = self.seg.sq8.as_ref().filter(|_| self.seg.info.sq8_only) else {
            return Vec::new();
        };
        let rounding = self.rounding(sq8);
        out.iter().map(|&(_, row)| rounding(row as usize)).collect()
    }

    /// How far the sums of a code distance can round, by row: `dim` terms of `f32` epsilon each (twice the bound of one summation in order,
    /// which covers both the walk and the decoded row, and 16 more for the few steps around the sums), times the size of the terms. `|x|` is
    /// the norm that the row stores, and `sqrt(dim) * |base|` is what the codes add to it in `dot_q8` and take away again with
    /// `base * query_sum`. A floor of `dim` times the smallest normal number covers values so small that their products lose bits.
    fn rounding<'s>(&'s self, sq8: &'s Sq8) -> impl Fn(usize) -> f32 + 's {
        let dim = self.seg.info.dim as f32;
        let unit = (dim + 16.0) * f32::EPSILON;
        // a product below the normal range of `f32` is off by up to 2^-150 whatever its size, which no multiple of the size covers
        let floor = dim * f32::MIN_POSITIVE;
        let q = self.query_norm.sqrt();
        let mean = sq8.mean.iter().map(|&m| m * m).sum::<f32>().sqrt();
        // the query of the walk is rounded to integers, which moves a dot by at most this times the norm of the decoded codes
        let lost = self.int.as_ref().map_or(0.0, |int| int.error);
        let dots = if self.seg.info.metric == Metric::L2 {
            2.0
        } else {
            1.0
        };
        move |row| {
            let coded = sq8.norm[row].sqrt() + dim.sqrt() * sq8.base[row].abs();
            let size = match self.seg.info.metric {
                Metric::L2 => (q + coded + mean) * (q + coded + mean),
                // the 1.0 is for the rounding of `1.0 - dv`
                Metric::Cosine => q * (coded + 2.0 * mean) + 1.0,
                Metric::Dot => q * (coded + 2.0 * mean),
            };
            // twice under L2, whose distance holds twice the dot
            // nothing is added for a float query: `0.0 * inf` of a norm that overflowed would make the bound NaN
            let query = if lost > 0.0 {
                dots * lost * (coded + mean)
            } else {
                0.0
            };
            // both forms multiply their dot by the same `unit_scale`, which scales what they differ by
            let scale = match self.seg.info.metric {
                Metric::Cosine => unit_scale(sq8.norm[row]).max(1.0),
                Metric::L2 | Metric::Dot => 1.0,
            };
            (unit * size + floor + query) * scale
        }
    }

    /// Issue #723: where the distance to the host's vector of a row is expected to be, and how far off that can be (one deviation), from the
    /// code distance `d` of the row. What is the same for every row of the segment is computed once, here. A coordinate is off by at most half a step `delta`, taken as evenly spread and with no tie to the query.
    /// The dot product is then off by about `|q| * delta / sqrt(12)`. An L2 distance to the decoded row is larger than the one to the host's
    /// vector by the squared length of the error, `dim * delta^2 / 12` on average, and off around that by twice the distance times
    /// `delta / sqrt(12)`, and by the spread of that length, `delta^2 * sqrt(dim / 180)`. The rounding of the sums is added. Without codes
    /// there is no bound.
    ///
    /// Under cosine `d` takes the row at length 1 (`unit_scale`), which also divides out the part of the coding error across the row and so
    /// puts a positive score a little low. That is left in the margin: the mean error was about 0.15 of its spread on the near rows of two
    /// data sets (issue #752).
    fn host_bound(&self) -> impl Fn(f32, usize) -> (f32, f32) + '_ {
        let codes = self.seg.sq8.as_ref().map(|sq8| (sq8, self.rounding(sq8)));
        let dim = self.seg.info.dim as f32;
        let q = self.query_norm.sqrt();
        move |d, row| {
            let Some((sq8, rounding)) = &codes else {
                return (d, f32::INFINITY);
            };
            let step = sq8.delta[row];
            let rounding = rounding(row) / HOST_SIGMAS;
            match self.seg.info.metric {
                Metric::L2 => {
                    let added = dim * step * step / 12.0;
                    let center = d - added;
                    let spread = step * step * (center.max(0.0) / 3.0 + dim * step * step / 180.0);
                    (center, spread.sqrt() + rounding)
                }
                Metric::Cosine | Metric::Dot => (d, q * step / 12f32.sqrt() + rounding),
            }
        }
    }

    /// `exact` for four rows at once: the same four scores, bit for bit, from one pass of the four-row kernel when the rows are plain fp32
    fn exact4(&self, query: &[f32], rows: [usize; 4]) -> [f32; 4] {
        let k = &self.seg.kernel;
        let dim = self.seg.info.dim;
        let Some(all) = self.seg.vectors.as_f32() else {
            return rows.map(|row| self.exact(query, row));
        };
        self.fp32.set(self.fp32.get() + 4);
        let v = rows.map(|row| &all[row * dim..(row + 1) * dim]);
        match self.seg.info.metric {
            Metric::L2 => (k.l2_4)(query, v),
            Metric::Cosine => (k.dot4)(query, v).map(|d| 1.0 - d),
            Metric::Dot => (k.dot4)(query, v).map(|d| -d),
        }
    }

    /// `distance` for four rows at once, each with the bits of the single-row form (the four-row kernels keep each row's accumulators)
    fn distance4(&self, query: &[f32], rows: [usize; 4]) -> [f32; 4] {
        if self.seg.rabitq.is_some() && self.rabitq.is_some() {
            return rows.map(|row| self.distance(query, row));
        }
        let Some(sq8) = self.seg.sq8.as_ref().filter(|_| self.q8) else {
            return self.exact4(query, rows);
        };
        self.walked.set(self.walked.get() + 4);
        let codes = rows.map(|row| sq8.codes.row(row));
        let coded = self.centered.as_deref().unwrap_or(query);
        let dots = match &self.int {
            Some(int) => int.dot4(codes),
            None => (self.seg.kernel.dot_q8_4)(coded, codes),
        };
        let mut out = [0.0f32; 4];
        for (r, &row) in rows.iter().enumerate() {
            let dv = sq8.base[row] * self.query_sum + sq8.delta[row] * dots[r] + self.shift;
            out[r] = match self.seg.info.metric {
                Metric::L2 => self.query_norm - 2.0 * dv + sq8.norm[row],
                Metric::Cosine => 1.0 - dv * unit_scale(sq8.norm[row]),
                Metric::Dot => -dv,
            };
        }
        out
    }

    /// the distances of `rows`, in their order, into `out` (cleared first): groups of four through the four-row kernels, the rest one by one.
    /// Each is the bits that `distance` gives, so what the caller does with them in list order is what it did with one call per row.
    fn score_rows(&self, query: &[f32], rows: &[u32], out: &mut Vec<f32>) {
        out.clear();
        let (quads, rest) = rows.as_chunks::<4>();
        // the next group is asked for while the one before is scored
        self.warm(&rows[..rows.len().min(4)]);
        for (i, g) in quads.iter().enumerate() {
            self.warm(&rows[(4 * i + 4).min(rows.len())..(4 * i + 8).min(rows.len())]);
            out.extend(self.distance4(query, g.map(|x| x as usize)));
        }
        for &x in rest {
            out.push(self.distance(query, x as usize));
        }
    }

    /// Appends the unvisited rows of `list` to `pick`, in list order: asks the context before each, and marks each as seen. True when the
    /// context said stop (the rows before that one are in `pick`, and the walk scores them as it did one by one).
    fn gather(&self, s: &mut Scratch, list: &[u32], pick: &mut Vec<u32>) -> bool {
        if s.early_marks && !s.switches.hash_seen {
            for &x in list {
                prefetch::range(&s.stamp, x as usize, 1);
            }
        }
        if s.switches.hash_seen {
            for &x in list {
                if !s.seen.insert(x) {
                    continue;
                }
                if self.stop(s, 1) {
                    return true;
                }
                pick.push(x);
            }
            return false;
        }
        for &x in list {
            let row = x as usize;
            if s.stamp[row] == s.walk {
                continue;
            }
            if self.stop(s, 1) {
                return true;
            }
            s.stamp[row] = s.walk;
            pick.push(x);
        }
        false
    }

    /// the walk of layer 0; returns the rows that it looked at, and whether its budget of visits stopped it (0: no budget)
    fn beam(
        &self,
        s: &mut Scratch,
        entry: usize,
        entry_distance: f32,
        ef: usize,
        budget: usize,
    ) -> (usize, bool) {
        if self.sorts(s, ef) {
            return match self.hidden {
                None => self.beam_sorted(s, entry, entry_distance, ef, budget),
                Some(_) => self.beam_marked(s, entry, entry_distance, ef, budget),
            };
        }
        s.candidates.clear();
        s.results.clear();
        let mut exhausted = false;
        let mut visited = 0usize;
        s.mark(entry);
        s.candidates.push(entry_distance, entry as u32);
        if self.stop(s, 1) {
            return (0, false);
        }
        if self.passes(entry) {
            s.results.push(-entry_distance, entry as u32);
        }
        'walk: while let Some((candidate_distance, c)) = s.candidates.top() {
            s.candidates.pop();
            if s.results.len() >= ef
                && s.results
                    .top()
                    .is_some_and(|(key, _)| candidate_distance > -key)
            {
                break;
            }
            if budget > 0 && visited > budget {
                exhausted = true;
                break;
            }
            let c = c as usize;
            s.expands(c);
            let list = self.seg.links0(c);
            let (mut pick, mut dist) = (std::mem::take(&mut s.pick), std::mem::take(&mut s.dist));
            pick.clear();
            let stopped = self.gather(s, list, &mut pick);
            visited += pick.len();
            count_walk(0, 1);
            count_walk(2, pick.len());
            self.score_rows(&s.query, &pick, &mut dist);
            for (&x, &d) in pick.iter().zip(&dist) {
                if s.results.len() < ef || s.results.top().is_some_and(|(key, _)| d < -key) {
                    s.candidates.push(d, x);
                    if self.passes(x as usize) {
                        s.results.push(-d, x);
                        if s.results.len() > ef {
                            s.results.pop();
                        }
                    }
                }
            }
            (s.pick, s.dist) = (pick, dist);
            if stopped {
                break 'walk; // the search is cancelled: do not pop the rest of the candidates
            }
            if let Some((_, next)) = s.candidates.top() {
                self.ask_links(Some(next), None);
            }
        }
        s.drain_results();
        (visited + 1, exhausted)
    }

    /// Asks the cache for the neighbor list of the row that is expanded next, and for the offset of the list of the one after it, which
    /// the next step reads to ask for that list. A hint only.
    #[inline(always)]
    fn ask_links(&self, next: Option<u32>, after: Option<u32>) {
        if self.ahead == Ahead::No {
            return;
        }
        // a graph that grows has fixed slots, so its list is found without an offset to read, and the length is not read ahead of time
        if let Some(grown) = &self.seg.grown {
            if let Some(row) = next {
                prefetch::range(grown.row(row as usize), 0, 32);
            }
            return;
        }
        if let Some(row) = after {
            prefetch::range(&self.seg.off0, row as usize, 2);
        }
        if let Some(row) = next {
            prefetch::range(&self.seg.edges0, self.seg.off0[row as usize] as usize, 32);
        }
    }

    /// The walk of `beam` for a search that hides and filters nothing: the candidates and the results are one sorted array of `ef`, as in
    /// the walk on 1-bit records. Without ties it expands the same rows and returns the same ones; rows at exactly the same distance can
    /// be ordered and cut differently, so which of the tied rows are returned can differ.
    fn beam_sorted(
        &self,
        s: &mut Scratch,
        entry: usize,
        entry_distance: f32,
        ef: usize,
        budget: usize,
    ) -> (usize, bool) {
        let mut lists = std::mem::take(&mut s.one_bit);
        let sorted = &mut lists.sorted;
        sorted.clear(ef);
        s.candidates.clear();
        s.results.clear();
        let mut exhausted = false;
        let mut visited = 0usize;
        s.mark(entry);
        sorted.insert(entry_distance, entry as u32);
        if self.stop(s, 1) {
            s.one_bit = lists;
            s.out.clear();
            return (0, false);
        }
        let width = usize::from(s.switches.width.max(1));
        while let Some(first) = sorted.pop() {
            if budget > 0 && visited > budget {
                exhausted = true;
                break;
            }
            let (mut pick, mut dist) = (std::mem::take(&mut s.pick), std::mem::take(&mut s.dist));
            pick.clear();
            let (mut c, mut taken, mut stopped) = (first as usize, 1, false);
            loop {
                s.expands(c);
                count_walk(0, 1);
                if s.switches.early_links {
                    self.ask_links(sorted.peek_two().0, None);
                }
                stopped |= self.gather(s, self.seg.links0(c), &mut pick);
                if stopped || taken >= width {
                    break;
                }
                let Some(next) = sorted.pop() else { break };
                (c, taken) = (next as usize, taken + 1);
            }
            visited += pick.len();
            count_walk(2, pick.len());
            self.score_rows(&s.query, &pick, &mut dist);
            for (&x, &d) in pick.iter().zip(&dist) {
                sorted.insert(d, x);
            }
            (s.pick, s.dist) = (pick, dist);
            if stopped {
                break;
            }
            let (next, after) = sorted.peek_two();
            self.ask_links(next, after);
        }
        s.out.clear();
        s.out.extend(sorted.rows());
        s.one_bit = lists;
        (visited + 1, exhausted)
    }

    /// The walk of `beam` for walk first (issue #298, the default plan): a walk that has asked the filter more than `WALK_FIRST`
    /// times `ef` and has not ended takes the sample of `scan_first` there, and goes on only when the sample says that the share is
    /// above `below`. `None`: the exact scan answers (the sample said so, or the budget of visits stopped the walk). Otherwise the
    /// rows that the walk looked at, with the scratch as `beam` leaves it: step by step it is the walk of `beam`.
    fn walk_first(
        &self,
        s: &mut Scratch,
        entry: usize,
        entry_distance: f32,
        ef: usize,
        budget: usize,
        below: f64,
    ) -> Option<usize> {
        if s.switches.open_sorted && self.sorts(s, ef) {
            return self.walk_first_marked(s, entry, entry_distance, ef, budget, below);
        }
        s.candidates.clear();
        s.results.clear();
        let mut calls = ef.saturating_mul(WALK_FIRST);
        let (mut visited, mut asked) = (0usize, 1usize);
        s.mark(entry);
        s.candidates.push(entry_distance, entry as u32);
        if self.stop(s, 1) {
            return None;
        }
        if self.passes(entry) {
            s.results.push(-entry_distance, entry as u32);
        }
        while let Some((candidate_distance, c)) = s.candidates.top() {
            if s.results.len() >= ef
                && s.results
                    .top()
                    .is_some_and(|(key, _)| candidate_distance > -key)
            {
                break;
            }
            if budget > 0 && visited > budget {
                return None;
            }
            if calls > 0 && asked > calls {
                if self.stop(s, SAMPLE) {
                    return None;
                }
                if scan_first(below, self.seg.info.n, |row| self.passes(row)) {
                    return None;
                }
                calls = 0;
                continue;
            }
            s.candidates.pop();
            let c = c as usize;
            s.expands(c);
            let list = self.seg.links0(c);
            let (mut pick, mut dist) = (std::mem::take(&mut s.pick), std::mem::take(&mut s.dist));
            pick.clear();
            let stopped = self.gather(s, list, &mut pick);
            visited += pick.len();
            count_walk(0, 1);
            count_walk(2, pick.len());
            self.score_rows(&s.query, &pick, &mut dist);
            for (&x, &d) in pick.iter().zip(&dist) {
                if s.results.len() < ef || s.results.top().is_some_and(|(key, _)| d < -key) {
                    s.candidates.push(d, x);
                    asked += 1;
                    if self.passes(x as usize) {
                        s.results.push(-d, x);
                        if s.results.len() > ef {
                            s.results.pop();
                        }
                    }
                }
            }
            (s.pick, s.dist) = (pick, dist);
            if stopped {
                return None; // the caller sees the stop in the scratch
            }
            if let Some((_, next)) = s.candidates.top() {
                self.ask_links(Some(next), None);
            }
        }
        s.drain_results();
        Some(visited + 1)
    }

    /// whether a walk of `ef` keeps its candidates in one sorted array
    fn sorts(&self, s: &Scratch, ef: usize) -> bool {
        ef <= onebit::SORTED_MOST
            && self.filter.is_none()
            && (self.hidden.is_none() || s.switches.open_sorted)
    }

    /// `beam_sorted` when rows are hidden (issue #752): the hidden rows lead the walk and do not count toward `ef`
    fn beam_marked(
        &self,
        s: &mut Scratch,
        entry: usize,
        entry_distance: f32,
        ef: usize,
        budget: usize,
    ) -> (usize, bool) {
        let mut lists = std::mem::take(&mut s.one_bit);
        let marked = &mut lists.marked;
        marked.clear(ef);
        s.candidates.clear();
        s.results.clear();
        let mut exhausted = false;
        let mut visited = 0usize;
        s.mark(entry);
        marked.insert(entry_distance, entry as u32, self.passes(entry));
        if self.stop(s, 1) {
            s.one_bit = lists;
            s.out.clear();
            return (0, false);
        }
        let width = usize::from(s.switches.width.max(1));
        while let Some(first) = marked.pop() {
            if budget > 0 && visited > budget {
                exhausted = true;
                break;
            }
            let (mut pick, mut dist) = (std::mem::take(&mut s.pick), std::mem::take(&mut s.dist));
            pick.clear();
            let (mut c, mut taken, mut stopped) = (first as usize, 1, false);
            loop {
                s.expands(c);
                count_walk(0, 1);
                if s.switches.early_links {
                    self.ask_links(marked.peek(), None);
                }
                stopped |= self.gather(s, self.seg.links0(c), &mut pick);
                if stopped || taken >= width {
                    break;
                }
                let Some(next) = marked.pop() else { break };
                (c, taken) = (next as usize, taken + 1);
            }
            visited += pick.len();
            count_walk(2, pick.len());
            self.score_rows(&s.query, &pick, &mut dist);
            for (&x, &d) in pick.iter().zip(&dist) {
                if marked.takes(d) {
                    marked.insert(d, x, self.passes(x as usize));
                }
            }
            (s.pick, s.dist) = (pick, dist);
            if stopped {
                break;
            }
            for next in marked.next(width) {
                self.ask_links(Some(next), None);
            }
        }
        s.out.clear();
        s.out.extend(marked.passing());
        s.one_bit = lists;
        (visited + 1, exhausted)
    }

    /// `walk_first` with one sorted array (`Walk::open_sorted`)
    fn walk_first_marked(
        &self,
        s: &mut Scratch,
        entry: usize,
        entry_distance: f32,
        ef: usize,
        budget: usize,
        below: f64,
    ) -> Option<usize> {
        let mut lists = std::mem::take(&mut s.one_bit);
        let seen = 'walk: {
            let marked = &mut lists.marked;
            marked.clear(ef);
            s.candidates.clear();
            s.results.clear();
            let mut calls = ef.saturating_mul(WALK_FIRST);
            let (mut visited, mut asked) = (0usize, 1usize);
            s.mark(entry);
            marked.insert(entry_distance, entry as u32, self.passes(entry));
            if self.stop(s, 1) {
                break 'walk None;
            }
            let width = usize::from(s.switches.width.max(1));
            while marked.peek().is_some() {
                if budget > 0 && visited > budget {
                    break 'walk None;
                }
                if calls > 0 && asked > calls {
                    if self.stop(s, SAMPLE)
                        || scan_first(below, self.seg.info.n, |row| self.passes(row))
                    {
                        break 'walk None;
                    }
                    calls = 0;
                }
                let (mut pick, mut dist) =
                    (std::mem::take(&mut s.pick), std::mem::take(&mut s.dist));
                pick.clear();
                let (mut taken, mut stopped) = (0, false);
                while taken < width && !stopped {
                    let Some(c) = marked.pop() else { break };
                    taken += 1;
                    s.expands(c as usize);
                    count_walk(0, 1);
                    if s.switches.early_links {
                        self.ask_links(marked.peek(), None);
                    }
                    stopped = self.gather(s, self.seg.links0(c as usize), &mut pick);
                }
                visited += pick.len();
                count_walk(2, pick.len());
                self.score_rows(&s.query, &pick, &mut dist);
                for (&x, &d) in pick.iter().zip(&dist) {
                    if marked.takes(d) {
                        marked.insert(d, x, self.passes(x as usize));
                        asked += 1;
                    }
                }
                (s.pick, s.dist) = (pick, dist);
                if stopped {
                    break 'walk None; // the caller sees the stop in the scratch
                }
                for next in marked.next(width) {
                    self.ask_links(Some(next), None);
                }
            }
            s.out.clear();
            s.out.extend(marked.passing());
            Some(visited + 1)
        };
        s.one_bit = lists;
        seen
    }

    /// the fp32 distances of `rows`, in their order, four at a time
    fn score_exact(&self, query: &[f32], rows: &[u32], out: &mut Vec<f32>) {
        out.clear();
        let (quads, rest) = rows.as_chunks::<4>();
        for g in quads {
            out.extend(self.exact4(query, g.map(|x| x as usize)));
        }
        for &x in rest {
            out.push(self.exact(query, x as usize));
        }
    }

    /// puts the rows at positions `from..` of `out` at their fp32 distances `dist`, each by insertion among the ones before it, in order
    fn insert_rescored(&self, s: &mut Scratch, from: usize, rows: &[u32], dist: &[f32]) {
        for (at, (&row, &d)) in (from..).zip(rows.iter().zip(dist)) {
            let mut j = at;
            while j > 0 && s.out[j - 1].0 > d {
                s.out[j] = s.out[j - 1];
                j -= 1;
            }
            s.out[j] = (d, row);
        }
    }

    /// the first `k` rows of `out` as hits; with `rescore` they are put in the order of their fp32 distances first
    fn collect(&self, s: &mut Scratch, k: usize, rescore: bool) -> Vec<Hit> {
        if rescore && self.seg.info.external {
            // the rows come from the host: a candidate that the host no longer has is dropped, and the rest keep the order of the same sort
            let candidates = std::mem::take(&mut s.out);
            for (i, &(code_d, row)) in candidates.iter().enumerate() {
                if self.stop(s, 1) {
                    s.out.extend_from_slice(&candidates[i..]);
                    break;
                }
                let Some(d) = self.hosted(&s.query, row as usize) else {
                    continue;
                };
                let mut j = s.out.len();
                s.out.push((code_d, row));
                while j > 0 && s.out[j - 1].0 > d {
                    s.out[j] = s.out[j - 1];
                    j -= 1;
                }
                s.out[j] = (d, row);
            }
        } else if rescore {
            // four rows at a time (issue #722): the rows of a group lie at positions that the insertions of the rows before them do not move
            let (mut pick, mut dist) = (std::mem::take(&mut s.pick), std::mem::take(&mut s.dist));
            let mut i = 0;
            'rescore: while i < s.out.len() {
                pick.clear();
                for at in i..(i + 4).min(s.out.len()) {
                    if self.stop(s, 1) {
                        self.score_exact(&s.query, &pick, &mut dist);
                        self.insert_rescored(s, i, &pick, &dist);
                        break 'rescore;
                    }
                    pick.push(s.out[at].1);
                }
                self.score_exact(&s.query, &pick, &mut dist);
                self.insert_rescored(s, i, &pick, &dist);
                i += pick.len();
            }
            (s.pick, s.dist) = (pick, dist);
        }
        let cosine = self.seg.info.metric == Metric::Cosine;
        s.out
            .iter()
            .take(k)
            .map(|&(d, row)| Hit {
                id: self.seg.ids[row as usize],
                score: if cosine { 1.0 - d } else { -d },
            })
            .collect()
    }
}

/// the rows that a scan on SQ8 codes rescores in fp32 (`SealedGraph.SCAN_RESCORE`, issue #326): at least `k`, and this many
const SCAN_RESCORE: usize = 100;

impl Search<'_> {
    /// the exact top `k` of the rows that pass, without a walk. With codes it ranks the passing rows on the codes and rescores the best
    /// `SCAN_RESCORE` (at least `k`) in fp32; with `defer` it stops before the rescoring and hands the rows over (`SealedGraph.scanExact`).
    fn scan(&self, s: &mut Scratch, k: usize, defer: bool) -> Found {
        s.scans += 1;
        let on_codes = self.q8;
        let keep = if on_codes { k.max(SCAN_RESCORE) } else { k };
        s.results.clear();
        let n = self.seg.info.n;
        let (mut pick, mut dist) = (std::mem::take(&mut s.pick), std::mem::take(&mut s.dist));
        // counted by the block of 64 rows, as `scanExact` of Java does; the rows of a block that pass are scored four at a time and taken in order
        for block in (0..n).step_by(64) {
            if self.stop(s, (n - block).min(64)) {
                break;
            }
            pick.clear();
            pick.extend(
                (block..(block + 64).min(n))
                    .filter(|&row| self.passes(row))
                    .map(|row| row as u32),
            );
            self.score_rows(&s.query, &pick, &mut dist);
            for (&row, &d) in pick.iter().zip(&dist) {
                if s.results.len() < keep {
                    s.results.push(-d, row);
                } else if s.results.top().is_some_and(|(key, _)| d < -key) {
                    s.results.pop();
                    s.results.push(-d, row);
                }
            }
        }
        (s.pick, s.dist) = (pick, dist);
        s.drain_results();
        if on_codes && defer {
            return self.found_of(s);
        }
        Found::Hits(self.collect(s, k, on_codes))
    }
}

/// predicate calls spent on the estimate of the allowed share
const SAMPLE: usize = 256;
/// the default scan-first threshold (`FilterPlan.DEFAULT_BELOW`), with walk first (issue #298, `results/298w`)
const DEFAULT_BELOW: f64 = 0.02;
/// walk first (issue #298): the filter calls per `ef` that a walk may spend before it takes the sample; the choice is explained in
/// `results/298w/README.md`
const WALK_FIRST: usize = 5;
const PHI: f64 = 0.618_033_988_749_894_9;

/// `FilterPlan.scanFirst`: true when the sampled rows pass at a share of at most `below`
fn scan_first(below: f64, n: usize, passes: impl Fn(usize) -> bool) -> bool {
    if below <= 0.0 || n == 0 {
        return false;
    }
    let m = SAMPLE.min(n);
    let pass = (0..m)
        .map(|j| {
            if m == n {
                j
            } else {
                (n - 1).min((((j as f64 + 0.5) * PHI % 1.0) * n as f64) as usize)
            }
        })
        .filter(|&row| passes(row))
        .count();
    pass as f64 <= below * m as f64
}

/// whether the filter says that it allows at most `ef` ids
pub(crate) fn small_by_hint(filter: Option<&dyn IdFilter>, ef: usize) -> bool {
    filter
        .and_then(|f| f.allowed_count())
        .is_some_and(|count| count <= ef as u64)
}

/// puts the query into the scratch, normalized for cosine, and says how to search the segment with it
fn prepare<'a>(
    seg: &'a Segment,
    query: &[f32],
    filter: Option<&'a dyn IdFilter>,
    context: Option<&'a dyn SearchContext>,
    hidden: Option<Hidden<'a>>,
    vectors: Option<&'a dyn VectorSource>,
    s: &mut Scratch,
) -> Search<'a> {
    s.fp32 = 0;
    s.scans = 0;
    s.query.clear();
    s.query.extend_from_slice(query);
    if seg.info.metric == Metric::Cosine {
        let mut nn = 0.0f64;
        for &x in &s.query {
            nn += f64::from(x) * f64::from(x);
        }
        if nn > 0.0 {
            let inverse = (1.0 / nn.sqrt()) as f32;
            for x in &mut s.query {
                *x *= inverse;
            }
        }
    }
    let mean = seg.sq8.as_ref().map_or(&[][..], |q| &q.mean);
    let centered: Option<Vec<f32>> = (!mean.is_empty() && seg.info.metric == Metric::L2)
        .then(|| s.query.iter().zip(mean).map(|(&x, &m)| x - m).collect());
    let shift = if mean.is_empty() || seg.info.metric == Metric::L2 {
        -0.0
    } else {
        (seg.kernel.dot)(&s.query, mean)
    };
    let coded = centered.as_deref().unwrap_or(&s.query);
    let (query_sum, query_norm) = (kernel::sum(coded), (seg.kernel.dot)(coded, coded));
    let q8 = walks_on_codes(seg);
    // RaBitQ codes replace the SQ8 codes of the walk, and the scalar order stays the reference in float
    let int = (q8 && seg.rabitq.is_none() && seg.kernel.int_q8)
        .then(|| IntQuery::new(coded))
        .flatten();
    Search {
        seg,
        hidden,
        filter,
        query_sum,
        query_norm,
        centered,
        shift,
        q8,
        int,
        ahead: ahead(seg, s.prefetch),
        rabitq: seg
            .rabitq
            .as_ref()
            .map(|r| RabitqQuery::new(&r.rq, &s.query)),
        context,
        vectors,
        fp32: std::cell::Cell::new(0),
        walked: std::cell::Cell::new(0),
        buf: std::cell::RefCell::new(Vec::new()),
    }
}

/// The distance of `query` to a row of a segment that walks on its codes, as its walk takes it. A growth (`grow.rs`) reads the upper layers
/// with it.
pub(crate) fn code_distances<'a>(
    seg: &'a Segment,
    query: &[f32],
    s: &mut Scratch,
) -> impl Fn(u32) -> f32 + use<'a> {
    let search = prepare(seg, query, None, None, None, None, s);
    let query = s.query.clone();
    move |row| search.distance(&query, row as usize)
}

/// the exact scan of a segment, for a filter that is small by its own count
pub(crate) fn scan(
    seg: &Segment,
    query: &[f32],
    params: &SearchParams<'_>,
    hidden: Option<Hidden<'_>>,
    s: &mut Scratch,
) -> Vec<Hit> {
    match scan_found(seg, query, params, hidden, s, false) {
        Found::Hits(hits) => hits,
        Found::Codes { .. } => unreachable!("a scan that is not deferred answers in fp32"),
    }
}

/// `SealedGraph.scanFound`: for a caller that rescores across segments (`defer`), a scan on codes returns its rows and nothing is
/// rescored for them
pub(crate) fn scan_found(
    seg: &Segment,
    query: &[f32],
    params: &SearchParams<'_>,
    hidden: Option<Hidden<'_>>,
    s: &mut Scratch,
    defer: bool,
) -> Found {
    if params.k == 0 || seg.info.n == 0 {
        return Found::Hits(Vec::new());
    }
    let search = prepare(
        seg,
        query,
        params.filter,
        params.context,
        hidden,
        params.vectors,
        s,
    );
    let found = search.scan(s, params.k, defer);
    s.fp32 = search.fp32.get();
    s.work += search.fp32.get() + search.walked.get();
    found
}

/// what the walk of `seg` asks for ahead: by default the SQ8 codes of a segment of at least `PREFETCH_MIN_CODE_BYTES`, nothing else; a forced
/// choice (`Scratch::set_prefetch`) overrides the size, and for a forced `true` the rows that the walk reads
fn ahead(seg: &Segment, force: Option<bool>) -> Ahead {
    if force == Some(false) {
        return Ahead::No;
    }
    if let Some(r) = seg.rabitq.as_ref() {
        // RaBitQ codes follow the size rule of the SQ8 codes (the rule was measured for SQ8 in issue #607; for RaBitQ the same bytes of codes
        // are the one number that is known, issue #722)
        return match force {
            Some(true) => Ahead::Rabitq,
            None if r.codes.code_bytes().len() >= PREFETCH_MIN_CODE_BYTES => Ahead::Rabitq,
            _ => Ahead::No,
        };
    }
    let codes = seg.sq8.as_ref().filter(|_| walks_on_codes(seg));
    match (codes, force) {
        (Some(_), Some(true)) => Ahead::Codes,
        (Some(c), None) if c.codes.rows() * seg.info.dim >= PREFETCH_MIN_CODE_BYTES => Ahead::Codes,
        (None, Some(true)) => Ahead::Rows,
        _ => Ahead::No,
    }
}

/// whether a walk of this segment runs on codes (RaBitQ when it has them, else SQ8) and ranks its answers in fp32 afterwards (`SealedGraph.walksOnCodes`)
pub(crate) fn walks_on_codes(seg: &Segment) -> bool {
    seg.rabitq.is_some() || (seg.sq8.is_some() && seg.info.sq8)
}

/// the fp32 answer for rows of this segment, best first (`SealedGraph.rescore`): equal distances keep the order of `rows`
pub(crate) fn rescore(
    seg: &Segment,
    query: &[f32],
    rows: &[u32],
    hidden: Option<Hidden<'_>>,
    context: Option<&dyn SearchContext>,
    vectors: Option<&dyn VectorSource>,
    s: &mut Scratch,
) -> Vec<Hit> {
    // polls before each row (`SealedGraph.rescore` with a `Poll`); after a stop the answer is partial, and the caller must not keep it
    let search = prepare(seg, query, None, context, hidden, vectors, s);
    s.out.clear();
    s.out.extend(rows.iter().map(|&row| (0.0, row)));
    let hits = search.collect(s, rows.len(), true);
    s.fp32 = search.fp32.get();
    s.work += search.fp32.get() + search.walked.get();
    hits
}

/// a candidate of a segment with external vectors, before its row is read from the host
struct Unread {
    /// the least distance that the host's vector of the row can have
    lower: f32,
    /// where that distance is expected, and one deviation of it (`Search::host_bound`)
    center: f32,
    deviation: f32,
    part: u32,
    /// its place among the candidates of its part, by code distance
    place: u32,
    row: u32,
}

/// a row that was read, at the distance `d` of the host's vector
struct ReadRow {
    d: f32,
    part: u32,
    place: u32,
    row: u32,
}

/// Issue #723: reads candidates from the host in the order of the least distance that each can have, and stops when that is above the
/// `k`-th distance read so far and the rows read so far have kept to their deviations (`HOST_MOST_RMS`). A row that the host no longer has
/// is dropped. The rows come back nearest first, those at equal distance in the order of the candidates.
fn read_nearest(
    parts: &[Search<'_>],
    unread: &mut [Unread],
    k: usize,
    query: &[f32],
    s: &mut Scratch,
) -> Vec<ReadRow> {
    unread.sort_unstable_by(|a, b| {
        a.lower
            .total_cmp(&b.lower)
            .then((a.part, a.place).cmp(&(b.part, b.place)))
    });
    let mut nearest: Vec<f32> = Vec::new();
    let mut read = Vec::new();
    let mut squares = 0.0f64;
    for u in unread.iter() {
        if nearest.len() == k
            && nearest.last().is_some_and(|&far| u.lower > far)
            && read.len() >= HOST_LEAST_READS
            && squares <= f64::from(HOST_MOST_RMS * HOST_MOST_RMS) * read.len() as f64
        {
            break;
        }
        let search = &parts[u.part as usize];
        if search.stop(s, 1) {
            break;
        }
        let Some(d) = search.hosted(query, u.row as usize) else {
            continue;
        };
        // a row without a deviation is exact: it says nothing about the others unless it is off
        if u.deviation > 0.0 {
            squares += f64::from((d - u.center) / u.deviation).powi(2);
        } else if d != u.center {
            squares = f64::INFINITY;
        }
        nearest.insert(nearest.partition_point(|&x| x <= d), d);
        nearest.truncate(k);
        let (part, place, row) = (u.part, u.place, u.row);
        read.push(ReadRow {
            d,
            part,
            place,
            row,
        });
    }
    read.sort_by(|a, b| {
        a.d.total_cmp(&b.d)
            .then((a.part, a.place).cmp(&(b.part, b.place)))
    });
    read
}

/// The candidates that one segment with external vectors has among those of the tier: its rows by code distance, each with that distance.
pub(crate) struct HostedPart<'a> {
    pub(crate) segment: &'a Segment,
    pub(crate) hidden: Option<Hidden<'a>>,
    pub(crate) rows: Vec<(u32, f32)>,
}

/// `rescore` for segments with external vectors, all of them together, so that the rows that are read are those that can be among the `k`
/// nearest of the whole index and not of each segment. One list per part, at most `k` hits each. `None` when the context said stop: the
/// segments are read as one source, so none of them was read to the end.
pub(crate) fn rescore_hosted(
    parts: &[HostedPart<'_>],
    query: &[f32],
    k: usize,
    context: Option<&dyn SearchContext>,
    vectors: Option<&dyn VectorSource>,
    s: &mut Scratch,
) -> Option<Vec<Vec<Hit>>> {
    let searches: Vec<Search<'_>> = (parts.iter())
        .map(|p| prepare(p.segment, query, None, context, p.hidden, vectors, s))
        .collect();
    let mut unread = Vec::new();
    for (part, (p, search)) in parts.iter().zip(&searches).enumerate() {
        let host_bound = search.host_bound();
        for (place, &(row, d)) in p.rows.iter().enumerate() {
            let (center, deviation) = host_bound(d, row as usize);
            unread.push(Unread {
                lower: center - HOST_SIGMAS * deviation,
                center,
                deviation,
                part: part as u32,
                place: place as u32,
                row,
            });
        }
    }
    // the query as `prepare` put it, the same for every segment
    let prepared = std::mem::take(&mut s.query);
    let read = read_nearest(&searches, &mut unread, k, &prepared, s);
    s.query = prepared;
    s.fp32 = searches.iter().map(|x| x.fp32.get()).sum();
    s.work += s.fp32;
    if s.poll_stopped() {
        return None;
    }
    let mut lists: Vec<Vec<Hit>> = parts.iter().map(|_| Vec::new()).collect();
    for r in read {
        let (part, seg) = (r.part as usize, parts[r.part as usize].segment);
        if lists[part].len() < k {
            let cosine = seg.info.metric == Metric::Cosine;
            lists[part].push(Hit {
                id: seg.ids[r.row as usize],
                score: if cosine { 1.0 - r.d } else { -r.d },
            });
        }
    }
    Some(lists)
}

/// The entry of a walk that leaves out the entry point `left_out`, and the level at which its descent starts: the highest level at which the
/// entry point has a neighbor, and the nearest (by `distance`) of its neighbors there; else the nearest on layer 0, with no descent. A neighbor at
/// level `l` has level `l` or more, so its upper lists exist from `l` down; a row of a lower level could not start the descent at the top.
fn replacement_entry(
    seg: &Segment,
    left_out: usize,
    distance: &dyn Fn(usize) -> f32,
) -> (usize, usize) {
    let nearest = |list: &[u32]| {
        list.iter()
            .map(|&x| x as usize)
            .filter(|&x| x != left_out)
            .min_by(|&a, &b| distance(a).total_cmp(&distance(b)))
    };
    let base = usize::try_from(seg.up_idx[left_out]).ok();
    for level in (1..=seg.info.max_level).rev() {
        let list = base
            .and_then(|b| Some((*seg.up_off.get(b + level - 1)?, *seg.up_off.get(b + level)?)))
            .map(|(from, to)| {
                seg.up_edges
                    .get(from as usize..to as usize)
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        if let Some(x) = nearest(list) {
            return (x, level);
        }
    }
    let lower = seg.links0(left_out);
    (nearest(lower).unwrap_or(usize::from(left_out == 0)), 0)
}

/// The walk of a search of `seg` for the row `left_out`, as if that row had never been added (the leave-one-out walk of `effort.rs`): the row
/// is marked as visited before the walk starts, so its links are never followed and it is never returned, and when it is the entry point
/// the descent starts at the nearest of its own neighbors on the top layer. Everything else is `search_with`: the same distances on codes, the
/// same beam, the same rescore (from the segment's vectors, or from `vectors` for a segment that has none). Returns the ids, best first, or
/// `None` where a real search would end in the exact scan (fewer than k hits, rows unseen), whose answer is the exact one.
pub(crate) fn search_leaving_out(
    seg: &Segment,
    query: &[f32],
    left_out: usize,
    k: usize,
    ef: usize,
    vectors: Option<&dyn VectorSource>,
    s: &mut Scratch,
) -> Option<Vec<i64>> {
    let n = seg.info.n;
    if k == 0 || n < 2 {
        return Some(Vec::new());
    }
    let (search, seen) = walk_leaving_out(seg, query, left_out, k, ef, vectors, None, s);
    let hits = search.collect(s, k, search.q8);
    s.fp32 = search.fp32.get();
    s.work += search.fp32.get() + search.walked.get();
    // as `search_with`: fewer than k hits from a walk that has not seen every row (the left-out row is never seen) is answered by the exact
    // scan, so the search is right and the caller counts it as fully found
    if hits.len() < k && seen + 1 < n {
        return None;
    }
    Some(hits.into_iter().map(|h| h.id).collect())
}

/// The rows that `search_leaving_out` rescores in fp32, which is every row of the beam (`collect` rescores all of `out`), without rescoring
/// them (issue #747): a build on codes holds no full vectors to rescore from. A row of the exact top `k` that is among them ends in the
/// answer of the rescore, so the recall of the walk is the share of the exact top `k` that is among them. `None` where `search_leaving_out`
/// has `None`.
#[cfg_attr(not(feature = "sqlite"), allow(dead_code))] // used by the SQLite adapter (and the unit tests) only
pub(crate) fn candidates_leaving_out(
    seg: &Segment,
    query: &[f32],
    left_out: usize,
    k: usize,
    ef: usize,
    hidden: Option<Hidden<'_>>,
    s: &mut Scratch,
) -> Option<Vec<u32>> {
    let n = seg.info.n;
    if k == 0 || n < 2 {
        return Some(Vec::new());
    }
    let (_, seen) = walk_leaving_out(seg, query, left_out, k, ef, None, hidden, s);
    if s.out.len() < k && seen + 1 < n {
        return None;
    }
    Some(s.out.iter().map(|&(_, row)| row).collect())
}

/// the records of a segment, of what its cell holds
fn one_bit_of(held: &Option<crate::sync::Arc<OneBit>>) -> Option<&OneBit> {
    held.as_deref()
}

/// the walk of `search_leaving_out` up to the beam's end: the candidates are in `s.out`, and the number of rows that the walk saw is returned.
/// A `hidden` row is walked through and never a candidate, as in a real search of a segment with marks (`Search::passes`: the beam of `ef`
/// holds visible rows only, so the walk does not stop earlier for the hidden ones)
#[allow(clippy::too_many_arguments)]
fn walk_leaving_out<'a>(
    seg: &'a Segment,
    query: &[f32],
    left_out: usize,
    k: usize,
    ef: usize,
    vectors: Option<&'a dyn VectorSource>,
    hidden: Option<Hidden<'a>>,
    s: &mut Scratch,
) -> (Search<'a>, usize) {
    let n = seg.info.n;
    let search = prepare(seg, query, None, None, hidden, vectors, s);
    let mut current = seg.info.entry_row;
    let mut start = seg.info.max_level;
    if current == left_out {
        (current, start) = replacement_entry(seg, left_out, &|row| search.distance(&s.query, row));
    }
    let mut current_distance = search.distance(&s.query, current);
    for level in (1..=start).rev() {
        loop {
            let mut moved = false;
            let Ok(base) = usize::try_from(seg.up_idx[current]) else {
                break;
            };
            let (Some(&from), Some(&to)) = (
                seg.up_off.get(base + level - 1),
                seg.up_off.get(base + level),
            ) else {
                break;
            };
            let list = seg
                .up_edges
                .get(from as usize..to as usize)
                .unwrap_or_default();
            let (mut pick, mut dist) = (std::mem::take(&mut s.pick), std::mem::take(&mut s.dist));
            pick.clear();
            pick.extend(list.iter().copied().filter(|&x| x as usize != left_out));
            search.score_rows(&s.query, &pick, &mut dist);
            for (&x, &d) in pick.iter().zip(&dist) {
                if d < current_distance {
                    current_distance = d;
                    current = x as usize;
                    moved = true;
                }
            }
            (s.pick, s.dist) = (pick, dist);
            if !moved {
                break;
            }
        }
    }
    s.start_walk(n);
    s.mark(left_out); // seen before the walk starts: never scored, never expanded, never a result
    // the walk that a search of this segment uses (issue #803)
    let guard = search.q8.then(|| seg.one_bit.guard()); // only a walk on the codes can have records
    let seen = match guard.as_ref().and_then(|g| one_bit_of(g)) {
        // no budget and no sample: it never asks for the scan
        Some(one) => search
            .beam_one_bit(s, one, current, current_distance, (ef.max(k), k), 0, 0.0)
            .unwrap_or(n),
        _ => search.beam(s, current, current_distance, ef.max(k), 0).0,
    };
    (search, seen)
}

/// `SealedGraph.search`: down the upper layers, then a beam on layer 0, and an exact scan where the walk cannot be trusted. The caller has
/// checked the parameters; `ef` is at least `params.k`.
pub(crate) fn search(
    seg: &Segment,
    query: &[f32],
    params: &SearchParams<'_>,
    ef: usize,
    hidden: Option<Hidden<'_>>,
    s: &mut Scratch,
) -> Vec<Hit> {
    match search_found(seg, query, params, ef, hidden, s, false) {
        Found::Hits(hits) => hits,
        Found::Codes { .. } => unreachable!("a search that is not deferred answers in fp32"),
    }
}

/// `SealedGraph.searchFound`: `search` without the last step of a walk on codes when `defer` is set. Its candidates are returned by their
/// code distance and nothing is read in fp32 for them. Anything else (a graph without codes, a scan) answers as `search` does.
pub(crate) fn search_found(
    seg: &Segment,
    query: &[f32],
    params: &SearchParams<'_>,
    ef: usize,
    hidden: Option<Hidden<'_>>,
    s: &mut Scratch,
    defer: bool,
) -> Found {
    let (k, n) = (params.k, seg.info.n);
    if k == 0 || n == 0 {
        return Found::Hits(Vec::new());
    }
    let search = prepare(
        seg,
        query,
        params.filter,
        params.context,
        hidden,
        params.vectors,
        s,
    );
    s.early_marks = params.early_marks;
    let found = search_with(&search, seg, params, ef, s, defer);
    s.fp32 = search.fp32.get();
    s.work += search.fp32.get() + search.walked.get();
    found
}

/// the plan of `search_found` on a prepared search
fn search_with(
    search: &Search<'_>,
    seg: &Segment,
    params: &SearchParams<'_>,
    ef: usize,
    s: &mut Scratch,
    defer: bool,
) -> Found {
    let (k, n) = (params.k, seg.info.n);
    let hidden = search.hidden;
    if small_by_hint(params.filter, ef) {
        return search.scan(s, k, defer);
    }
    let filtered = params.filter.is_some() || hidden.is_some();
    if search.stop(s, 1) {
        return Found::Hits(Vec::new());
    }
    let mut current = seg.info.entry_row;
    // the records of the segment, for both parts of the walk; only a walk on the codes can have records
    let guard = search.q8.then(|| seg.one_bit.guard());
    let records = guard.as_ref().and_then(|g| one_bit_of(g));
    let coarse = records
        .filter(|_| params.one_bit_descent)
        .map(|one| (one, RabitqQuery::new(&one.rq, &s.query)));
    let mut current_distance = match &coarse {
        Some((one, q)) => one.estimate(q, current).0,
        None => search.distance(&s.query, current),
    };
    for level in (1..=seg.info.max_level).rev() {
        loop {
            let mut moved = false;
            let Ok(base) = usize::try_from(seg.up_idx[current]) else {
                break;
            };
            let (Some(&from), Some(&to)) = (
                seg.up_off.get(base + level - 1),
                seg.up_off.get(base + level),
            ) else {
                break;
            };
            let list = seg
                .up_edges
                .get(from as usize..to as usize)
                .unwrap_or_default();
            let (mut pick, mut dist) = (std::mem::take(&mut s.pick), std::mem::take(&mut s.dist));
            pick.clear();
            let mut stopped = false;
            for &x in list {
                if search.stop(s, 1) {
                    stopped = true;
                    break;
                }
                pick.push(x);
            }
            match &coarse {
                Some((one, q)) => {
                    dist.clear();
                    dist.extend(pick.iter().map(|&x| one.estimate(q, x as usize).0));
                }
                None => {
                    search.score_rows(&s.query, &pick, &mut dist);
                    count_walk(3, pick.len());
                }
            }
            for (&x, &d) in pick.iter().zip(&dist) {
                if d < current_distance {
                    current_distance = d;
                    current = x as usize;
                    moved = true;
                }
            }
            (s.pick, s.dist) = (pick, dist);
            if stopped {
                return Found::Hits(Vec::new());
            }
            if !moved {
                break;
            }
        }
    }
    if coarse.is_some() {
        current_distance = search.distance(&s.query, current);
    }
    s.start_walk(n);
    // walk first (issue #298, the default): the sample and the scan wait for a walk that has not ended
    let walk_first = filtered && params.walk_first && params.scan_below > 0.0;
    if filtered && !walk_first && params.scan_below > 0.0 && search.stop(s, SAMPLE) {
        return Found::Hits(Vec::new());
    }
    if filtered && !walk_first && scan_first(params.scan_below, n, |row| search.passes(row)) {
        return search.scan(s, k, defer);
    }
    let budget = if filtered {
        ef.saturating_mul(50).max(n / 20)
    } else {
        0
    };
    // a segment with 1-bit records walks on them (issue #803)
    let (seen, exhausted) = if let Some(one) = records {
        let below = if walk_first { params.scan_below } else { 0.0 };
        let walked = search.beam_one_bit(s, one, current, current_distance, (ef, k), budget, below);
        match walked {
            Some(seen) => (seen, false),
            None if s.poll_stopped() => return Found::Hits(Vec::new()),
            None => return search.scan(s, k, defer),
        }
    } else if walk_first {
        match search.walk_first(s, current, current_distance, ef, budget, params.scan_below) {
            Some(seen) => (seen, false),
            None if s.poll_stopped() => return Found::Hits(Vec::new()),
            None => return search.scan(s, k, defer),
        }
    } else {
        search.beam(s, current, current_distance, ef, budget)
    };
    if s.poll_stopped() {
        return Found::Hits(Vec::new()); // the context said stop: the caller drops this source
    }
    // a walk that its budget stopped has not finished: the scan answers, whatever the walk holds
    if filtered && exhausted {
        return search.scan(s, k, defer);
    }
    if defer && search.q8 {
        // issue #326: the candidates go to the caller by their code distance. Fewer than k and a walk that did not see every row: the scan answers
        if s.out.len() < k && seen < n {
            return search.scan(s, k, defer);
        }
        return search.found_of(s);
    }
    let hits = search.collect(s, k, search.q8);
    if s.poll_stopped() {
        return Found::Hits(Vec::new());
    }
    // the neighbor lists may not lead to every row: a walk with fewer than k hits that has not seen every row may have missed some
    if hits.len() < k && seen < n {
        search.scan(s, k, defer)
    } else {
        Found::Hits(hits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 3,000 rows of 12 dimensions with the SQ8 codes, as a segment in memory
    fn small_segment(metric: Metric) -> Segment {
        use crate::build::{GraphBuilder, Pace};
        use crate::config::GraphParams;
        use crate::kernel::{Kernel, SumOrder};
        let (n, dim) = (3000usize, 12usize);
        let mut state = 7u64;
        let mut next = move || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((state >> 33) as f32 / (1u64 << 31) as f32) - 0.5
        };
        let v: Vec<f32> = (0..n * dim).map(|_| next()).collect();
        let mut p = GraphParams::defaults();
        p.sq8 = true;
        let mut b = GraphBuilder::new(dim, metric, Kernel::of(SumOrder::Scalar), &p).unwrap();
        b.add_many(
            n,
            &|i| (i as i64, &v[i * dim..(i + 1) * dim]),
            false,
            1,
            &mut Pace::new(),
            &|_, _| Ok(()),
        )
        .unwrap();
        crate::writer::segment_of(b.finish(), dim, metric, p, &vec![0; n], SumOrder::Scalar)
            .unwrap()
    }

    /// Issue #723: over external vectors a row is left unread on the strength of `host_bound`, so hardly any row's vector may lie nearer than
    /// its bound, under every metric, about a mean or not, near the origin and far from it. The bound is 4 deviations and not a proof: fewer
    /// than 1 row in 1,000 may pass it, and none by a quarter of it.
    #[test]
    #[cfg_attr(miri, ignore = "builds graphs")]
    fn the_host_bound_covers_how_much_nearer_the_hosts_vector_can_be() {
        let (mut seen, mut beyond) = (0usize, 0usize);
        use crate::build::{GraphBuilder, Pace};
        use crate::config::GraphParams;
        use crate::kernel::{Kernel, SumOrder};
        struct Rows(Vec<f32>, usize);
        impl VectorSource for Rows {
            fn row(&self, id: i64, out: &mut [f32]) -> bool {
                let at = id as usize * self.1;
                out.copy_from_slice(&self.0[at..at + self.1]);
                true
            }
        }
        let (n, dim) = (300usize, 771usize);
        let mut state = 23u64;
        let mut next = move || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((state >> 33) as f32 / (1u64 << 31) as f32) - 0.5
        };
        for (offset, scale) in [
            (0.0f32, 1.0f32),
            (3.0, 1.0),
            (100.0, 1.0),
            (1000.0, 1.0),
            (0.0, 1.0e-6),
            (0.0, 1.0e6),
        ] {
            let rows = Rows(
                (0..n * dim).map(|_| (next() + offset) * scale).collect(),
                dim,
            );
            let queries: Vec<f32> = (0..4 * dim).map(|_| (next() + offset) * scale).collect();
            for metric in [Metric::L2, Metric::Cosine, Metric::Dot] {
                for centered in [false, true] {
                    let mut p = GraphParams::defaults();
                    (p.m, p.ef_construction, p.sq8) = (6, 20, true);
                    p.sq8_centered = Some(centered);
                    let kernel = Kernel::of(SumOrder::Scalar);
                    let mut b = GraphBuilder::new(dim, metric, kernel, &p).unwrap();
                    b.add_many(
                        n,
                        &|i| (i as i64, &rows.0[i * dim..(i + 1) * dim]),
                        false,
                        1,
                        &mut Pace::new(),
                        &|_, _| Ok(()),
                    )
                    .unwrap();
                    let seg = Segment::from_built(
                        b.finish(),
                        dim,
                        metric,
                        p,
                        &vec![0; n],
                        true,
                        SumOrder::Scalar,
                    )
                    .unwrap();
                    for q in queries.chunks_exact(dim) {
                        let mut s = Scratch::new();
                        let search = prepare(&seg, q, None, None, None, Some(&rows), &mut s);
                        let host_bound = search.host_bound();
                        for row in 0..n {
                            let walk = search.distance(&s.query, row);
                            let (center, deviation) = host_bound(walk, row);
                            let slack = HOST_SIGMAS * deviation;
                            let exact = search.hosted(&s.query, row).unwrap();
                            seen += 1;
                            beyond += usize::from(exact < center - slack);
                            assert!(
                                exact >= center - 1.25 * slack,
                                "{metric:?} centered {centered} offset {offset} scale {scale} row {row}: {center} {exact} {slack}"
                            );
                        }
                    }
                }
            }
        }
        assert!(
            beyond * 1_000 < seen,
            "{beyond} of {seen} rows beyond the slack"
        );
    }

    /// Issue #722: in a codes-only segment the distance of the walk and the distance of the decoded row differ by no more than `slack`, for
    /// every row, metric and order of the kernels, about a mean or not, near the origin and far from it. The search leaves rows undecoded on
    /// the strength of this.
    #[test]
    #[cfg_attr(miri, ignore = "builds graphs")]
    fn the_slack_covers_the_difference_of_code_distance_and_decoded_distance() {
        use crate::kernel::SumOrder;
        let (n, dim) = (300usize, 771usize);
        let mut state = 11u64;
        let mut next = move || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((state >> 33) as f32 / (1u64 << 31) as f32) - 0.5
        };
        let mut moved = 0;
        for (offset, scale) in [
            (0.0f32, 1.0f32),
            (3.0, 1.0),
            (1000.0, 1.0),
            (0.0, 1.0e-6),
            (0.0, 1.0e-22),
            (0.0, 1.0e6),
        ] {
            let v: Vec<f32> = (0..n * dim).map(|_| (next() + offset) * scale).collect();
            for metric in [Metric::L2, Metric::Cosine, Metric::Dot] {
                for centered in [false, true] {
                    for order in [SumOrder::Scalar, SumOrder::Lanes4, SumOrder::Lanes16] {
                        let mut cfg = crate::Config::defaults();
                        cfg.graph.m = 6;
                        cfg.graph.ef_construction = 20;
                        cfg.graph.sq8 = true;
                        cfg.graph.sq8_only = true;
                        cfg.graph.sq8_centered = Some(centered);
                        cfg.build_threads = 1;
                        let t = crate::TieredIndex::create_with(dim, metric, cfg, order).unwrap();
                        for (i, row) in v.chunks_exact(dim).enumerate() {
                            t.add(i as i64, row).unwrap();
                        }
                        assert!(t.seal_now().unwrap());
                        let view = t.view().unwrap();
                        let seg = view.segments()[0];
                        // a row itself, a near copy of one, and two other vectors
                        let near: Vec<f32> =
                            v[dim..2 * dim].iter().map(|x| x * 1.000_001).collect();
                        let others: Vec<f32> =
                            (0..2 * dim).map(|_| (next() + offset) * scale).collect();
                        for q in [&v[..dim], &near, &others[..dim], &others[dim..]] {
                            let mut s = Scratch::new();
                            let search = prepare(seg, q, None, None, None, None, &mut s);
                            let rows: Vec<(f32, u32)> = (0..n as u32).map(|r| (0.0, r)).collect();
                            let slack = search.slack(&rows);
                            assert_eq!(slack.len(), n);
                            for (row, &bound) in slack.iter().enumerate() {
                                let (walk, decoded) =
                                    (search.distance(&s.query, row), search.exact(&s.query, row));
                                moved += usize::from(walk != decoded);
                                assert!(
                                    (f64::from(walk) - f64::from(decoded)).abs()
                                        <= f64::from(bound),
                                    "{metric:?} centered {centered} {order:?} offset {offset} scale {scale} row {row}: {walk} {decoded} {bound}"
                                );
                            }
                        }
                    }
                }
            }
        }
        // the two sums do not give the same bits: the bound is there for a reason
        assert!(moved > 0);
    }

    /// Scoring rows four at a time gives, for every row, the bits of `distance` (issue #722): on the SQ8 codes and in fp32, for every metric and
    /// every order of the kernels, with a list that is not a multiple of four.
    #[test]
    fn scoring_in_fours_gives_the_bits_of_scoring_one_by_one() {
        use crate::kernel::SumOrder;
        for metric in [Metric::L2, Metric::Cosine, Metric::Dot] {
            let base = small_segment(metric);
            for order in [
                SumOrder::Scalar,
                SumOrder::Lanes4,
                SumOrder::Lanes8,
                SumOrder::Lanes16,
            ] {
                let seg = Segment::from_image_ref(
                    &base.to_image(),
                    std::path::Path::new("<copy>"),
                    order,
                    false,
                )
                .unwrap();
                let dim = seg.info.dim;
                let query: Vec<f32> = (0..dim).map(|i| (i as f32 * 0.37).sin() + 0.1).collect();
                let mut s = Scratch::new();
                let mut search = prepare(&seg, &query, None, None, None, None, &mut s);
                for codes in [true, false] {
                    search.q8 = codes;
                    for len in 0..=19usize {
                        let rows: Vec<u32> = (0..len).map(|i| (i * 797 % 3000) as u32).collect();
                        let mut got = Vec::new();
                        search.score_rows(&s.query, &rows, &mut got);
                        assert_eq!(got.len(), len);
                        for (i, &row) in rows.iter().enumerate() {
                            assert_eq!(
                                got[i].to_bits(),
                                search.distance(&s.query, row as usize).to_bits(),
                                "{metric:?} {order:?} codes {codes} len {len} row {row}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// a copy of the segment in which no list leads to `row` (and `row`'s own lists are empty): the segment as it would be had the row been
    /// deleted without any repair
    fn without_links_to(seg: &Segment, row: usize) -> Segment {
        let mut out = Segment::from_image_ref(
            &seg.to_image(),
            std::path::Path::new("<copy>"),
            crate::kernel::SumOrder::Scalar,
            false,
        )
        .unwrap();
        let (mut off0, mut edges0) = (vec![0u32], Vec::new());
        for r in 0..out.info.n {
            if r != row {
                edges0.extend(
                    seg.edges0[seg.off0[r] as usize..seg.off0[r + 1] as usize]
                        .iter()
                        .filter(|&&x| x as usize != row),
                );
            }
            off0.push(edges0.len() as u32);
        }
        out.off0 = off0;
        out.edges0 = edges0;
        let (mut up_off, mut up_edges) = (Vec::new(), Vec::new());
        for r in 0..out.info.n {
            let Ok(base) = usize::try_from(seg.up_idx[r]) else {
                continue;
            };
            for l in 1..=seg.level[r] as usize {
                up_off.push(up_edges.len() as u32);
                let (from, to) = (
                    seg.up_off[base + l - 1] as usize,
                    seg.up_off[base + l] as usize,
                );
                if r != row {
                    up_edges.extend(
                        seg.up_edges[from..to]
                            .iter()
                            .filter(|&&x| x as usize != row),
                    );
                }
            }
            up_off.push(up_edges.len() as u32);
        }
        out.up_off = up_off;
        out.up_edges = up_edges;
        out
    }

    /// the entry point has no neighbor on its top level (it is alone there, or its list is empty): the replacement is a row of a lower
    /// level, and the descent starts at that level, not at the top (where it would read the offsets of another row)
    #[test]
    fn a_replacement_entry_starts_the_descent_at_a_level_that_it_has() {
        let seg = small_segment(Metric::L2);
        let entry = seg.info.entry_row;
        let top = seg.info.max_level;
        assert!(top >= 1, "the segment has upper levels");
        let d = |row: usize| (row as f32 * 0.37).sin();
        // empty the entry's lists on its top level, whatever they held
        let mut cut = Segment::from_image_ref(
            &seg.to_image(),
            std::path::Path::new("<copy>"),
            crate::kernel::SumOrder::Scalar,
            false,
        )
        .unwrap();
        let base = cut.up_idx[entry] as usize;
        cut.up_off[base + top] = cut.up_off[base + top - 1];
        let (row, start) = replacement_entry(&cut, entry, &d);
        assert!(start < top, "start {start}, top {top}");
        assert_ne!(row, entry);
        assert!(
            cut.level[row] as usize >= start,
            "row of level {} starts at {start}",
            cut.level[row]
        );
        // the search with it returns ten hits and not the left-out row
        let q = cut.row_vector(entry).into_owned();
        let got = search_leaving_out(&cut, &q, entry, 10, 80, None, &mut Scratch::new())
            .expect("a walk of ten hits");
        assert_eq!(got.len(), 10);
        assert!(!got.contains(&cut.ids[entry]));
        // and whatever the entry's neighbors, the replacement's level is never above its own
        let (row, start) = replacement_entry(&seg, entry, &d);
        assert!(seg.level[row] as usize >= start);
    }

    /// a walk with fewer than k hits that has not seen every row is answered by the exact scan in a real search: the left-out walk says so
    #[test]
    fn a_walk_that_ends_short_is_the_exact_scan_in_the_left_out_walk_too() {
        let seg = small_segment(Metric::L2);
        let mut cut = Segment::from_image_ref(
            &seg.to_image(),
            std::path::Path::new("<copy>"),
            crate::kernel::SumOrder::Scalar,
            false,
        )
        .unwrap();
        cut.off0 = vec![0u32; cut.info.n + 1];
        cut.edges0 = Vec::new();
        let q = cut.row_vector(5).into_owned();
        let mut s = Scratch::new();
        assert_eq!(search_leaving_out(&cut, &q, 5, 10, 80, None, &mut s), None);
        // a connected graph answers
        let q = seg.row_vector(5).into_owned();
        assert!(search_leaving_out(&seg, &q, 5, 10, 80, None, &mut s).is_some());
    }

    #[test]
    fn a_left_out_row_is_never_returned_and_its_links_are_never_followed() {
        for metric in [Metric::L2, Metric::Cosine] {
            let seg = small_segment(metric);
            let mut s = Scratch::new();
            let rows = [0usize, 17, 1500, 2999, seg.info.entry_row];
            for &row in &rows {
                let q = seg.row_vector(row).into_owned();
                for ef in [10, 80, 400] {
                    let got = search_leaving_out(&seg, &q, row, 10, ef, None, &mut s).unwrap();
                    assert_eq!(got.len(), 10, "{metric:?} row {row} ef {ef}");
                    assert!(
                        !got.contains(&seg.ids[row]),
                        "{metric:?} row {row} ef {ef}: the row came back"
                    );
                }
                // the same answer as a plain search of a graph that no list leads to the row in (so the walk never expands it, whatever it
                // links to): not for the entry point, where the plain search would start from the row
                if row != seg.info.entry_row {
                    let cut = without_links_to(&seg, row);
                    let want = search(&cut, &q, &SearchParams::new(10, 80), 80, None, &mut s);
                    let got = search_leaving_out(&seg, &q, row, 10, 80, None, &mut s).unwrap();
                    assert_eq!(
                        got,
                        want.iter().map(|h| h.id).collect::<Vec<_>>(),
                        "{metric:?} row {row}"
                    );
                }
            }
        }
    }

    #[test]
    fn heap_returns_keys_in_order() {
        let mut h = Heap::default();
        for (row, key) in [5.0f32, 1.0, 4.0, 1.0, -2.0, 9.0, 0.0]
            .into_iter()
            .enumerate()
        {
            h.push(key, row as u32);
        }
        let mut keys = Vec::new();
        while let Some((key, _)) = h.top() {
            keys.push(key);
            h.pop();
        }
        assert_eq!(keys, [-2.0, 0.0, 1.0, 1.0, 4.0, 5.0, 9.0]);
        h.pop(); // an empty heap stays empty
        assert_eq!(h.len(), 0);
    }

    #[test]
    fn scan_first_compares_the_sampled_share() {
        assert!(!scan_first(0.0, 1000, |_| false));
        assert!(scan_first(0.1, 1000, |_| false));
        assert!(!scan_first(0.1, 1000, |_| true));
        assert!(scan_first(0.5, 10, |row| row < 5));
        assert!(!scan_first(0.4, 10, |row| row < 5));
    }

    /// issue #298: the default plan is 0.02 with walk first, as in Java; 0 and 0.02 without walk first stay available
    #[test]
    fn the_default_plan_is_walk_first_at_0_02() {
        let p = SearchParams::new(10, 100);
        assert_eq!(p.scan_below, 0.02);
        assert!(p.walk_first);
        let old = SearchParams::new(10, 100).scan_below(0.0).walk_first(false);
        assert_eq!(old.scan_below, 0.0);
        assert!(!old.walk_first);
    }
}
