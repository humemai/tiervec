//! The view: what one search reads (`TieredIndex.View` of the Java build).
//!
//! A view is an immutable value. It holds the sealed segments (shared by `Arc` with the views before and after it), the tail as far as it was
//! written, and the version: every write up to that version is in the view and no later one. A writer builds the next view and publishes it with
//! one swap; a search takes the view that is there and answers from it, whatever is written meanwhile. A view, and a segment that no view holds
//! any more, is dropped by the last `Arc`: there is no other reclamation.
//!
//! What a search sees of the changes that are shared between views:
//!
//! - the marks of a segment (one `AtomicU64` per row: the version at which a delete or a replace hid the row, 0 while it is visible). A mark is
//!   set once and never cleared, with a `Release` store under the write lock; a row is hidden at version `at` when its mark is not 0 and at
//!   most `at`. A mark that a later write set has a version above `at`, so a search of an older view ignores it, whether or not it sees it.
//! - the slots of the tail, below the count that the view holds (see `tail.rs`).

use crate::context::{Freshness, SearchResult};
use crate::error::Error;
use crate::graph::{Hidden, Hit, Scratch, SearchParams};
use crate::index::{self, Part, Source};
use crate::kernel::Kernel;
use crate::pending::PendingFile;
use crate::segment::{Metric, Segment};
use crate::sync::{Arc, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use crate::tail::{Scan, TailRef};

/// the mark of a row that `open` reads as hidden: below every version that a write takes, so hidden at all of them
pub(crate) const RESTORED: u64 = 1;

/// A sealed segment with the marks of its rows.
pub(crate) struct SealedPart {
    pub(crate) segment: Segment,
    marks: Vec<AtomicU64>,
    /// the rows that are hidden; written after the mark of the row
    dead: AtomicUsize,
    /// the smallest and the largest mark
    first_hidden: AtomicU64,
    last_hidden: AtomicU64,
    /// the id of the segment file that holds it in the directory of the tier, or -1 while it has no file there (`Segment.fileId` of Java);
    /// written under the work lock
    file_id: AtomicI64,
    /// the file that this tier wrote when it built the segment and that no manifest names yet; after `segment`, so the mapping is gone when
    /// the file is removed
    pending: Option<PendingFile>,
}

impl SealedPart {
    /// a part as `open` read it: the rows of its tombstone bits are hidden at every version
    pub(crate) fn restored(part: Part) -> SealedPart {
        let n = part.segment.info().n;
        let file_id = part.file_id;
        let mut dead = 0;
        let marks: Vec<AtomicU64> = (0..n)
            .map(|row| {
                let hidden = part.hidden[row >> 6] >> (row & 63) & 1 != 0;
                dead += usize::from(hidden);
                AtomicU64::new(if hidden { RESTORED } else { 0 })
            })
            .collect();
        SealedPart {
            segment: part.segment,
            marks,
            dead: AtomicUsize::new(dead),
            first_hidden: AtomicU64::new(if dead > 0 { RESTORED } else { u64::MAX }),
            last_hidden: AtomicU64::new(if dead > 0 { RESTORED } else { 0 }),
            file_id: AtomicI64::new(file_id),
            pending: None,
        }
    }

    /// a segment that a seal made: no row is hidden
    pub(crate) fn fresh(segment: Segment, pending: Option<PendingFile>) -> SealedPart {
        let n = segment.info().n;
        let file_id = pending.as_ref().map_or(-1, PendingFile::id);
        SealedPart {
            segment,
            marks: (0..n).map(|_| AtomicU64::new(0)).collect(),
            dead: AtomicUsize::new(0),
            first_hidden: AtomicU64::new(u64::MAX),
            last_hidden: AtomicU64::new(0),
            file_id: AtomicI64::new(file_id),
            pending,
        }
    }

    /// The part of a segment that was grown from `base` (`grow.rs`): the rows of `base` keep their marks, but for the `taken` ones, which
    /// hold a new row now. Under the write lock.
    pub(crate) fn grown(segment: Segment, base: &SealedPart, taken: &[u32]) -> SealedPart {
        let part = SealedPart::fresh(segment, None);
        let mut dead = 0;
        let mut taken = taken.to_vec();
        taken.sort_unstable();
        for (row, mark) in base.hidden_marks() {
            if taken.binary_search(&(row as u32)).is_ok() {
                continue;
            }
            part.marks[row].store(mark, Ordering::Release);
            part.first_hidden.fetch_min(mark, Ordering::AcqRel);
            part.last_hidden.fetch_max(mark, Ordering::AcqRel);
            dead += 1;
        }
        part.dead.store(dead, Ordering::Release);
        part
    }

    /// whether the segment has a file in `dir` that no manifest names yet (a segment that a tier with mapped vectors built there)
    pub(crate) fn pending_in(&self, dir: &std::path::Path) -> bool {
        self.pending.as_ref().is_some_and(|p| p.waits_in(dir))
    }

    /// a manifest names the file of this segment now (after a publish)
    pub(crate) fn name_pending(&self) {
        if let Some(p) = &self.pending {
            p.named();
        }
    }

    /// the bytes that this part owns: its segment and one mark of 8 bytes per row
    pub(crate) fn heap_bytes(&self) -> usize {
        self.segment.heap_bytes() + 8 * self.marks.len()
    }

    pub(crate) fn file_id(&self) -> i64 {
        self.file_id.load(Ordering::Acquire)
    }

    pub(crate) fn set_file_id(&self, id: i64) {
        self.file_id.store(id, Ordering::Release);
    }

    /// The rows that are hidden now, one bit per row, in the layout of a tombstone file. Under the write lock, so no mark changes meanwhile.
    pub(crate) fn hidden_bits(&self) -> Vec<u64> {
        let mut bits = vec![0u64; self.n().div_ceil(64)];
        for (row, mark) in self.marks.iter().enumerate() {
            if mark.load(Ordering::Acquire) != 0 {
                bits[row >> 6] |= 1 << (row & 63);
            }
        }
        bits
    }

    fn n(&self) -> usize {
        self.marks.len()
    }

    /// the rows of the segment
    pub(crate) fn rows(&self) -> usize {
        self.n()
    }

    /// the number of rows that are hidden now
    pub(crate) fn dead(&self) -> usize {
        self.dead.load(Ordering::Acquire)
    }

    /// The marks of the rows that are hidden now: (row, mark). Under the write lock, so no mark changes meanwhile.
    pub(crate) fn hidden_marks(&self) -> Vec<(usize, u64)> {
        self.marks
            .iter()
            .enumerate()
            .filter_map(|(row, m)| match m.load(Ordering::Acquire) {
                0 => None,
                mark => Some((row, mark)),
            })
            .collect()
    }

    /// whether a visible copy of the id is here
    pub(crate) fn has_visible(&self, id: i64) -> bool {
        self.segment
            .row_of(id)
            .is_some_and(|row| self.marks[row].load(Ordering::Acquire) == 0)
    }

    /// Under the write lock: hides the copy of the id, when this segment holds a visible one, at version `ver`.
    pub(crate) fn hide_id(&self, id: i64, ver: u64) -> bool {
        let Some(row) = self.segment.row_of(id) else {
            return false;
        };
        if self.marks[row].load(Ordering::Acquire) != 0 {
            return false;
        }
        self.marks[row].store(ver, Ordering::Release);
        self.first_hidden.fetch_min(ver, Ordering::AcqRel);
        self.last_hidden.fetch_max(ver, Ordering::AcqRel);
        self.dead.fetch_add(1, Ordering::Release);
        true
    }

    /// The rows that a search as of version `at` must not return, or `None` when it may return every row.
    fn hidden_at(&self, at: u64) -> Option<Hidden<'_>> {
        if self.dead.load(Ordering::Acquire) == 0 || self.first_hidden.load(Ordering::Acquire) > at
        {
            return None;
        }
        Some(Hidden::Marks {
            marks: &self.marks,
            at,
        })
    }

    /// whether every row was hidden at version `at`
    fn gone_at(&self, at: u64) -> bool {
        self.dead.load(Ordering::Acquire) >= self.n()
            && self.last_hidden.load(Ordering::Acquire) <= at
    }
}

/// The visible rows of each segment, for a view that is made now: under the write lock, where no mark changes meanwhile.
pub(crate) fn seg_live(segs: &[Arc<SealedPart>]) -> Box<[usize]> {
    segs.iter().map(|p| p.rows() - p.dead()).collect()
}

/// What a search reads: an immutable value, shared by `Arc`. `TieredIndex::view` returns the current one; a search on it answers as of its
/// version, however much is written afterwards.
pub struct View {
    pub(crate) at: u64,
    /// oldest first
    pub(crate) segs: Arc<Vec<Arc<SealedPart>>>,
    pub(crate) tail: TailRef,
    /// the tail that a seal is building a segment from, or empty
    pub(crate) frozen: TailRef,
    /// the live ids at this version
    pub(crate) live: usize,
    /// the rows of each segment of `segs` that are visible at this version, counted when the view was made
    pub(crate) seg_live: Box<[usize]>,
    pub(crate) dim: usize,
    pub(crate) metric: Metric,
    pub(crate) kernel: Kernel,
    pub(crate) split_beam: bool,
    /// a tier with a host environment: its searches count the ones that had two or more exact scans (`later` of `searchView`)
    pub(crate) hosted: bool,
    /// the counters of the searches of the tier, shared by its views
    pub(crate) stats: std::sync::Arc<SearchStats>,
}

/// The counters that the searches of a tier add to (`fp32Rows` and `searchesWithParallelScan` of Java). A search adds them when it
/// has answered; one that its context stopped adds nothing. They are plain atomics, whatever `sync` selects: a statistic is no part of the
/// protocols that loom and shuttle check, and an access of theirs would only multiply the interleavings.
#[derive(Default)]
pub(crate) struct SearchStats {
    /// the fp32 rows that searches read from the segments
    pub(crate) fp32_rows: std::sync::atomic::AtomicU64,
    /// the searches of a hosted tier with two or more exact scans to run together
    pub(crate) parallel_scans: std::sync::atomic::AtomicU64,
}

/// the vector in stored form: normalized for cosine (`Kernels.normalized` of Java), as it is
pub(crate) fn stored_form(kernel: &Kernel, metric: Metric, v: &[f32]) -> Vec<f32> {
    let mut out = v.to_vec();
    normalize(kernel, metric, &mut out);
    out
}

/// `stored_form` in place
pub(crate) fn normalize(kernel: &Kernel, metric: Metric, v: &mut [f32]) {
    if metric != Metric::Cosine {
        return;
    }
    let nn = (kernel.flat_dot)(v, v);
    if nn > 0.0 {
        let inverse = (1.0 / f64::from(nn).sqrt()) as f32;
        v.iter_mut().for_each(|x| *x *= inverse);
    } else {
        v.fill(0.0);
    }
}

impl View {
    /// The version of this view: every write up to it is in the view and no later one.
    pub fn version(&self) -> u64 {
        self.at
    }

    /// the ids that are live at this version
    pub fn len(&self) -> usize {
        self.live
    }

    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    pub fn segment_count(&self) -> usize {
        self.segs.len()
    }

    /// the sealed segments, oldest first (`Segment::write` writes one as a file)
    pub fn segments(&self) -> Vec<&Segment> {
        self.segs.iter().map(|p| &p.segment).collect()
    }

    /// the rows of `part`, a segment of this view, that are visible at its version
    fn live_in(&self, part: &Arc<SealedPart>) -> usize {
        let at = self.segs.iter().position(|p| Arc::ptr_eq(p, part));
        at.map_or(0, |i| self.seg_live[i])
    }

    /// the live rows of the tail at this version
    pub fn tail_rows(&self) -> usize {
        self.tail.rows() + self.frozen.rows()
    }

    /// The hits of the tail and of all segments, merged: at most `k`, best first, one hit per id, as of the version of this view.
    pub fn search(
        &self,
        query: &[f32],
        params: &SearchParams<'_>,
        scratch: &mut Scratch,
    ) -> Result<Vec<Hit>, Error> {
        self.search_result(query, params, scratch).map(|r| r.hits)
    }

    /// `search` with what the search did (`TieredIndex.SearchResult`): whether the answer equals brute force, the tail vectors that were
    /// scanned and the segments that were searched. `params.freshness(SealedOnly)` leaves the tails out. When the context of the search says
    /// stop the result is `Error::SearchCancelled`, with the hits of the sources that were read to the end if the context wants them.
    pub fn search_result(
        &self,
        query: &[f32],
        params: &SearchParams<'_>,
        scratch: &mut Scratch,
    ) -> Result<SearchResult, Error> {
        params.check(query, self.dim)?;
        let k = params.k;
        if k == 0 {
            return Ok(SearchResult {
                hits: Vec::new(),
                exact: true,
                tail_scanned: 0,
                segments: 0,
            });
        }
        scratch.poll_reset();
        if scratch.poll_now(params.context) {
            return Err(Error::SearchCancelled {
                partial: Vec::new(),
            });
        }
        let mut lists: Vec<Vec<Hit>> = Vec::with_capacity(1 + self.segs.len());
        let mut tail_scanned = 0;
        if params.freshness == Freshness::Fresh && self.tail.rows() + self.frozen.rows() > 0 {
            let q = stored_form(&self.kernel, self.metric, query);
            let scan = Scan {
                dim: self.dim,
                metric: self.metric,
                kernel: &self.kernel,
                filter: params.filter,
                at: self.at,
                context: params.context,
                integer: params.integer_tail,
            };
            // the active tail, then the frozen one: the rows that a seal holds are older than those of the active tail, and a row that was
            // replaced in either is retired in it at the version of the write
            for tail in [&self.tail, &self.frozen] {
                if tail.rows() == 0 {
                    continue; // a tail that was empty at this version costs nothing: no poll, no scan, no list
                }
                if scratch.poll_now(params.context) {
                    return Err(index::cancelled(lists, params));
                }
                tail_scanned += tail.rows();
                let hits = tail.search(&scan, &q, k, scratch);
                if scratch.poll_stopped() {
                    return Err(index::cancelled(lists, params));
                }
                if !hits.is_empty() {
                    lists.push(hits);
                }
            }
        }
        let ef = params.ef.max(k);
        // newest segment first; a segment that holds no row, or whose rows were all hidden at this version, is not searched
        let searched: Vec<&Arc<SealedPart>> = self
            .segs
            .iter()
            .rev()
            .filter(|s| s.segment.info().n > 0 && !s.gone_at(self.at))
            .collect();
        // splitBeam: a segment gets the beam max(k, ceil(ef * rows / rows of all searched segments)) instead of ef
        let size_sum: u64 = if self.split_beam && self.segs.len() > 1 {
            searched.iter().map(|s| s.segment.info().n as u64).sum()
        } else {
            0
        };
        let sources: Vec<Source<'_>> = searched
            .iter()
            .map(|s| Source {
                segment: &s.segment,
                hidden: s.hidden_at(self.at).filter(|_| {
                    #[cfg(feature = "walk-count")]
                    return !crate::graph::walk_counts::blind();
                    #[cfg(not(feature = "walk-count"))]
                    true
                }),
                live: self.live_in(s),
                ef: if size_sum > 0 {
                    k.max((ef as u64 * s.segment.info().n as u64).div_ceil(size_sum) as usize)
                } else {
                    ef
                },
            })
            .collect();
        let searched = index::search_sources(&sources, query, params, ef, scratch, &mut lists);
        if scratch.poll_stopped() {
            return Err(index::cancelled(lists, params));
        }
        let small = crate::graph::small_by_hint(params.filter, ef);
        self.stats
            .fp32_rows
            .fetch_add(searched.fp32, Ordering::Relaxed);
        // issue #321: a hosted search without a context and over two or more segments runs its exact scans together when it has two or more;
        // this build runs them on the calling thread, one after the other, and counts the searches
        if self.hosted && params.context.is_none() && self.segs.len() > 1 && searched.scans >= 2 {
            self.stats.parallel_scans.fetch_add(1, Ordering::Relaxed);
        }
        Ok(SearchResult {
            hits: index::merge(lists, k),
            exact: (searched.segments == 0 || small)
                && !searched.codes_scanned
                && !(params.freshness == Freshness::Fresh
                    && (self.tail.coded(k) || self.frozen.coded(k))),
            tail_scanned,
            segments: searched.segments,
        })
    }
}
