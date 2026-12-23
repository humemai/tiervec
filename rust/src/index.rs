//! The sealed segments of an index directory, searched together as `TieredIndex` of Java searches them after `open`.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::context::SearchContext;
use crate::error::Error;
use crate::graph::{self, Found, Hidden, Hit, Scratch, SearchParams};
use crate::kernel::SumOrder;
use crate::manifest::{self, Manifest, segment_name};
use crate::mapped::Mapping;
use crate::segment::{Metric, Segment};
use crate::source::VectorSource;

pub(crate) struct Part {
    pub(crate) segment: Segment,
    /// one bit per row, set for a hidden row
    pub(crate) hidden: Vec<u64>,
    hidden_rows: usize,
    /// the id of the segment file that holds it, from the manifest
    pub(crate) file_id: i64,
}

/// One generation of a directory as `open` reads it: the manifest, and its segments with the rows that its tombstone file hides.
pub(crate) struct Generation {
    pub(crate) manifest: Manifest,
    pub(crate) parts: Vec<Part>,
}

/// Reads the newest valid generation of a directory with every section of every segment checksummed (the steps 1 and 3 of "Open" in
/// `docs/SEGMENT-FORMAT.md`; the tail file is read by the caller). Nothing is deleted.
pub(crate) fn read_generation(
    dir: &Path,
    order: SumOrder,
    mapping: &dyn Fn(&manifest::Manifest) -> Mapping,
) -> Result<Generation, Error> {
    let (m, bitmaps) = manifest::read_latest(dir)?;
    let mapping = mapping(&m);
    let mut parts = Vec::with_capacity(m.entries.len());
    for (e, hidden) in m.entries.iter().zip(bitmaps) {
        let path = dir.join(segment_name(e.segment_id));
        let segment = match mapping {
            Mapping::Heap => Segment::load_with(path, order)?,
            _ => Segment::load_mapped(path, order, mapping)?,
        };
        let info = segment.info();
        if segment.versions.is_none() {
            return Err(Error::corrupt(
                "VERS",
                format!("segment {} has no version section", e.segment_id),
            ));
        }
        if info.n as u64 != e.n
            || info.file_length != e.file_length
            || info.header_crc != e.header_crc
        {
            return Err(Error::corrupt(
                "MANIFEST",
                format!(
                    "segment {} changed since the manifest was read",
                    e.segment_id
                ),
            ));
        }
        if info.ver_max > m.version_counter {
            return Err(Error::corrupt(
                "MANIFEST",
                "a segment holds a version above the counter of the manifest",
            ));
        }
        let hidden_rows = hidden.iter().map(|w| w.count_ones() as usize).sum();
        parts.push(Part {
            segment,
            hidden,
            hidden_rows,
            file_id: e.segment_id,
        });
    }
    check_hidden(&parts)?;
    Ok(Generation { manifest: m, parts })
}

fn is_set(bits: &[u64], row: usize) -> bool {
    bits[row >> 6] >> (row & 63) & 1 != 0
}

/// One generation of an index directory, read into memory. Immutable: it does not see what is written to the directory afterwards.
pub struct SealedIndex {
    dim: usize,
    metric: Metric,
    generation: i64,
    version_counter: i64,
    /// oldest first, the order of the manifest
    parts: Vec<Part>,
}

impl SealedIndex {
    /// Opens the newest valid generation with the summation order of a default JVM on this CPU.
    pub fn open(dir: impl AsRef<Path>) -> Result<SealedIndex, Error> {
        SealedIndex::open_with(dir, SumOrder::jvm_default())
    }

    /// Opens the newest valid generation; searches add in the given order.
    ///
    /// Nothing in the directory is changed or deleted, and no lock is taken. A directory whose generation has a tail is refused
    /// ([`Error::Unsupported`]): the rows of a tail are the newest copies of their ids, and this reader does not read them.
    pub fn open_with(dir: impl AsRef<Path>, order: SumOrder) -> Result<SealedIndex, Error> {
        let Generation { manifest: m, parts } =
            read_generation(dir.as_ref(), order, &|_| Mapping::Heap)?;
        if m.tail_rows > 0 {
            return Err(Error::Unsupported(format!(
                "generation {} has a tail of {} rows, and this reader reads sealed segments only: open it with `TieredIndex::open`",
                m.generation, m.tail_rows
            )));
        }
        Ok(SealedIndex {
            dim: m.dim as usize,
            metric: m.metric,
            generation: m.generation,
            version_counter: m.version_counter,
            parts,
        })
    }

    pub fn dim(&self) -> usize {
        self.dim
    }

    pub fn metric(&self) -> Metric {
        self.metric
    }

    /// the generation of the manifest that was opened
    pub fn generation(&self) -> i64 {
        self.generation
    }

    /// the version counter of the manifest that was opened: the version of the last write that the generation holds
    pub fn version_counter(&self) -> i64 {
        self.version_counter
    }

    pub fn segment_count(&self) -> usize {
        self.parts.len()
    }

    /// the rows that no delete or replace has hidden
    pub fn len(&self) -> usize {
        self.parts
            .iter()
            .map(|p| p.segment.info().n - p.hidden_rows)
            .sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The hits of all segments, merged: at most `k`, best first, one hit per id.
    pub fn search(
        &self,
        query: &[f32],
        params: &SearchParams<'_>,
        scratch: &mut Scratch,
    ) -> Result<Vec<Hit>, Error> {
        params.check(query, self.dim)?;
        if params.k == 0 {
            return Ok(Vec::new());
        }
        let ef = params.ef.max(params.k);
        // newest segment first; a segment whose rows are all hidden is not searched
        let sources: Vec<Source<'_>> = self
            .parts
            .iter()
            .rev()
            .filter(|part| part.hidden_rows < part.segment.info().n)
            .map(|part| Source {
                segment: &part.segment,
                hidden: (part.hidden_rows > 0).then_some(Hidden::Bits(part.hidden.as_slice())),
                ef,
            })
            .collect();
        let mut lists = Vec::with_capacity(sources.len());
        scratch.poll_reset();
        if scratch.poll_now(params.context) {
            return Err(Error::SearchCancelled {
                partial: Vec::new(),
            });
        }
        search_sources(&sources, query, params, ef, scratch, &mut lists);
        if scratch.poll_stopped() {
            return Err(cancelled(lists, params));
        }
        Ok(merge(lists, params.k))
    }
}

/// One segment of a search, with the rows that it must not return and the beam of a walk on its fp32 vectors (a walk on SQ8 codes takes the
/// `ef` of the call, whatever this says).
pub(crate) struct Source<'a> {
    pub(crate) segment: &'a Segment,
    pub(crate) hidden: Option<Hidden<'a>>,
    pub(crate) ef: usize,
}

/// The error of a search that its context stopped: the best hits of the lists that were read to the end when the context wants them.
pub(crate) fn cancelled(lists: Vec<Vec<Hit>>, params: &SearchParams<'_>) -> Error {
    let partial = match params.context {
        Some(c) if c.partial_wanted() => merge(lists, params.k),
        _ => Vec::new(),
    };
    Error::SearchCancelled { partial }
}

/// What `search_sources` did: the segments that it searched and whether a scan ran on SQ8 codes (so the answer is not exact).
pub(crate) struct Searched {
    pub(crate) segments: usize,
    pub(crate) codes_scanned: bool,
    /// the fp32 rows that the search read (`reads` of `searchView`)
    pub(crate) fp32: u64,
    /// the exact scans of the search, one per segment that ran one
    pub(crate) scans: u32,
}

/// The search of `TieredIndex.searchView` over its segments: `sources` are newest first. Each list that a segment gives is pushed on
/// `lists`, after the lists that the caller has put there already (the tails, which come first). `ef` is at least `params.k`. When the
/// context of the search says stop (`scratch.poll_stopped()`) it returns at once: the source in progress is left out, and the lists hold the
/// sources that were read to the end.
pub(crate) fn search_sources<'a>(
    sources: &[Source<'a>],
    query: &[f32],
    params: &SearchParams<'_>,
    ef: usize,
    scratch: &mut Scratch,
    lists: &mut Vec<Vec<Hit>>,
) -> Searched {
    let small = graph::small_by_hint(params.filter, ef);
    // `compactEfSearch`: a segment that walks on codes walks with its own beam, and the tier rescores that many rows in fp32
    let efc = params.ef_compact.unwrap_or(params.ef).max(params.k);
    // a search that names no effort walks each segment on codes with the larger of that floor and the beam that the segment's build measured
    // (`SearchParams::beam_of`), and the tier rescores as many rows as the widest of those walks: a segment that holds nearly all the rows
    // gets nearly all of its own measured beam, and the beam is not shared out by rows as `split_beam` does for fp32 walks
    let mut efr = efc;
    // issue #326: a segment that walks on SQ8 codes hands over its candidates by code distance, and the tier rescores the best `ef` of all
    // of them in fp32, once. A list slot is kept for such a segment so that the order of the lists (newest first) does not change.
    let mut pending: Vec<Pending<'_>> = Vec::new();
    let mut out = Searched {
        segments: 0,
        codes_scanned: false,
        fp32: 0,
        scans: 0,
    };
    for source in sources {
        if scratch.poll_now(params.context) {
            return out;
        }
        let (segment, hidden) = (source.segment, source.hidden);
        out.segments += 1;
        if graph::walks_on_codes(segment) {
            out.codes_scanned |= small;
            let found = if small {
                graph::scan_found(segment, query, params, hidden, scratch, true)
            } else {
                let beam = params.beam_of(segment);
                efr = efr.max(beam);
                graph::search_found(segment, query, params, beam, hidden, scratch, true)
            };
            out.fp32 += scratch.fp32;
            out.scans += scratch.scans;
            if scratch.poll_stopped() {
                return out;
            }
            match found {
                Found::Hits(hits) => {
                    if !hits.is_empty() {
                        lists.push(hits);
                    }
                }
                Found::Codes { rows, d, slack } => {
                    pending.push(Pending {
                        segment,
                        hidden,
                        slot: lists.len(),
                        rows,
                        d,
                        slack,
                    });
                    lists.push(Vec::new());
                }
            }
            continue;
        }
        let hits = if small {
            graph::scan(segment, query, params, hidden, scratch)
        } else {
            graph::search(segment, query, params, source.ef, hidden, scratch)
        };
        out.fp32 += scratch.fp32;
        out.scans += scratch.scans;
        if scratch.poll_stopped() {
            return out;
        }
        if !hits.is_empty() {
            lists.push(hits);
        }
    }
    out.fp32 += rescore_once(
        &pending,
        query,
        (params.k, efr),
        params.context,
        params.vectors,
        lists,
        scratch,
    );
    out
}

/// the candidates of one segment that walks on codes: where its list goes, and its rows by code distance
struct Pending<'a> {
    segment: &'a Segment,
    hidden: Option<Hidden<'a>>,
    slot: usize,
    rows: Vec<u32>,
    d: Vec<f32>,
    /// for a codes-only segment, how far each `d` can lie from the rescored distance; else empty
    slack: Vec<f32>,
}

/// The order of `Float.floatToIntBits` followed by the flip of the negative range: the order of `Float.compare`.
fn order_bits(d: f32) -> i32 {
    let b = if d.is_nan() {
        0x7FC0_0000
    } else {
        d.to_bits() as i32
    };
    b ^ ((b >> 31) & 0x7FFF_FFFF)
}

/// The tier's share of issue #326: the best `ef` of the candidates of all segments by code distance (ties: the segment that came first,
/// then the place in its list), each segment rescores its share in fp32, and the list of its slot is that answer.
fn rescore_once(
    pending: &[Pending<'_>],
    query: &[f32],
    (k, ef): (usize, usize),
    context: Option<&dyn SearchContext>,
    vectors: Option<&dyn VectorSource>,
    lists: &mut [Vec<Hit>],
    scratch: &mut Scratch,
) -> u64 {
    let mut reads = 0;
    let total: usize = pending.iter().map(|p| p.rows.len()).sum();
    let mut keys: Vec<(i32, usize, usize)> = Vec::with_capacity(total);
    for (j, p) in pending.iter().enumerate() {
        keys.extend(p.d.iter().enumerate().map(|(x, &d)| (order_bits(d), j, x)));
    }
    keys.sort_unstable();
    keys.truncate(ef);
    skip_far_codes(&mut keys, pending, lists, k);
    let mut picked: Vec<Vec<u32>> = vec![Vec::new(); pending.len()];
    for &(_, j, x) in &keys {
        picked[j].push(pending[j].rows[x]);
    }
    for (p, rows) in pending.iter().zip(&picked) {
        if !rows.is_empty() {
            let hits = graph::rescore(p.segment, query, rows, p.hidden, context, vectors, scratch);
            reads += scratch.fp32;
            if scratch.poll_stopped() {
                return reads; // the answer of this segment is cut short: its slot stays empty, so it is not in a partial result
            }
            lists[p.slot] = hits;
        }
    }
    reads
}

/// Issue #722: a segment that holds codes alone has nothing better to read than the decoded codes, whose distance to the query is that of the
/// walk up to rounding (`Pending::slack`). So of its candidates only those that can be among the `k` nearest after decoding are kept: not one
/// whose distance less its slack is above the k-th smallest distance plus slack. The hits and their score bits are those of decoding all of
/// them. `keys` are the candidates as `(order, segment, place)`; those of a segment that holds vectors have no slack and all stay. Nothing is
/// left out when an id occurs twice among the candidates and the lists that are read already, since the merge then keeps the copy of the
/// newest list, which need not be the nearest one. A tier hides all but one copy of an id, so that should not happen.
fn skip_far_codes(
    keys: &mut Vec<(i32, usize, usize)>,
    pending: &[Pending<'_>],
    lists: &[Vec<Hit>],
    k: usize,
) {
    if keys.len() <= k {
        return;
    }
    if pending.len() > 1 || lists.iter().any(|l| !l.is_empty()) {
        let mut ids: Vec<i64> = keys
            .iter()
            .map(|&(_, j, x)| pending[j].segment.ids[pending[j].rows[x] as usize])
            .chain(lists.iter().flatten().map(|h| h.id))
            .collect();
        ids.sort_unstable();
        if ids.windows(2).any(|w| w[0] == w[1]) {
            return;
        }
    }
    let mut upper: Vec<f32> = keys
        .iter()
        .filter_map(|&(_, j, x)| {
            let u = pending[j].d[x] + pending[j].slack.get(x)?;
            Some(if u.is_nan() { f32::INFINITY } else { u })
        })
        .collect();
    if k == 0 || upper.len() <= k {
        return;
    }
    let limit = *upper.select_nth_unstable_by(k - 1, f32::total_cmp).1;
    keys.retain(|&(_, j, x)| {
        pending[j].slack.get(x).is_none_or(|&slack| {
            let lower = pending[j].d[x] - slack;
            lower <= limit || lower.is_nan()
        })
    });
}

/// `Float.compare` of Java: -0.0 is below 0.0, and every NaN is above everything.
fn java_order(a: f32, b: f32) -> Ordering {
    let canonical = |x: f32| {
        if x.is_nan() {
            f32::from_bits(0x7FC0_0000)
        } else {
            x
        }
    };
    canonical(a).total_cmp(&canonical(b))
}

/// The lists come newest segment first, each best first. The first copy of an id wins. One list alone keeps its order among equal scores;
/// several are sorted by score, then by id.
pub(crate) fn merge(mut lists: Vec<Vec<Hit>>, k: usize) -> Vec<Hit> {
    if lists.len() <= 1 {
        let mut only = lists.pop().unwrap_or_default();
        only.truncate(k);
        return only;
    }
    let mut seen = HashSet::new();
    let mut all: Vec<Hit> = lists
        .into_iter()
        .flatten()
        .filter(|h| seen.insert(h.id))
        .collect();
    all.sort_by(|a, b| java_order(b.score, a.score).then(a.id.cmp(&b.id)));
    all.truncate(k);
    all
}

/// A tier hides only older copies of an id: a row that is left visible is newer than every hidden row of its id. A tombstone file that
/// says otherwise was not written by a tier and is refused.
fn check_hidden(parts: &[Part]) -> Result<(), Error> {
    // per id with a hidden row: the newest hidden version
    let mut newest: HashMap<i64, i64> = HashMap::new();
    for part in parts {
        let Some(versions) = &part.segment.versions else {
            continue;
        };
        for (row, (&id, &version)) in part.segment.ids.iter().zip(versions).enumerate() {
            if is_set(&part.hidden, row) {
                let v = newest.entry(id).or_insert(version);
                *v = (*v).max(version);
            }
        }
    }
    for (&id, &hidden_version) in &newest {
        for part in parts {
            let Some(versions) = &part.segment.versions else {
                continue;
            };
            if part
                .segment
                .row_of(id)
                .is_some_and(|row| versions[row] <= hidden_version && !is_set(&part.hidden, row))
            {
                return Err(Error::corrupt(
                    "TOMBSTONES",
                    format!(
                        "the tombstone file hides a newer copy of id {id} and leaves an older one visible"
                    ),
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Issue #722: which candidates of a codes-only segment are decoded. A row stays while its distance less its slack reaches the k-th
    /// smallest distance plus slack; a repeated id, or one that another list holds, keeps every row.
    #[test]
    #[cfg_attr(miri, ignore = "builds graphs")]
    fn only_rows_that_can_be_among_the_k_best_are_decoded() {
        let t = crate::TieredIndex::create(2, Metric::L2, crate::Config::defaults()).unwrap();
        for id in 0..6 {
            t.add(id, &[id as f32, 1.0]).unwrap();
        }
        t.seal_now().unwrap();
        let view = t.view().unwrap();
        let segment = view.segments()[0];
        let of = |rows: Vec<u32>, d: Vec<f32>, slack: Vec<f32>| Pending {
            segment,
            hidden: None,
            slot: 0,
            rows,
            d,
            slack,
        };
        let kept = |pending: &[Pending<'_>], lists: &[Vec<Hit>], k: usize| {
            let mut keys: Vec<(i32, usize, usize)> = pending
                .iter()
                .enumerate()
                .flat_map(|(j, p)| (0..p.rows.len()).map(move |x| (order_bits(p.d[x]), j, x)))
                .collect();
            keys.sort_unstable();
            skip_far_codes(&mut keys, pending, lists, k);
            keys.iter().map(|&(_, j, x)| (j, x)).collect::<Vec<_>>()
        };
        let d = vec![1.0, 2.0, 2.0, 2.5, 4.0];
        let one = [of(vec![0, 1, 2, 3, 4], d.clone(), vec![0.25; 5])];
        // the 2nd best is at 2.0 + 0.25: the row at 2.5 can still lie there, the row at 4.0 cannot
        assert_eq!(kept(&one, &[], 2), [(0, 0), (0, 1), (0, 2), (0, 3)]);
        assert_eq!(kept(&one, &[], 1), [(0, 0)]);
        assert_eq!(kept(&one, &[], 5).len(), 5);
        assert_eq!(kept(&one, &[], 9).len(), 5);
        // a slack that is not finite keeps its row and does not count toward the k
        let odd = [of(
            vec![0, 1, 2],
            vec![1.0, 2.0, 3.0],
            vec![f32::NAN, 0.0, 0.0],
        )];
        assert_eq!(kept(&odd, &[], 1), [(0, 0), (0, 1)]);
        // no slack (a segment that holds vectors): nothing is left out
        let plain = [of(vec![0, 1, 2], vec![1.0, 2.0, 3.0], Vec::new())];
        assert_eq!(kept(&plain, &[], 1).len(), 3);
        // two segments share the k
        let two = [
            of(vec![0, 1], vec![1.0, 5.0], vec![0.0; 2]),
            of(vec![2, 3], vec![2.0, 6.0], vec![0.0; 2]),
        ];
        assert_eq!(kept(&two, &[], 2), [(0, 0), (1, 0)]);
        // an id twice, across segments or with a list that is read already: everything stays
        let twice = [
            of(vec![0, 1], vec![1.0, 5.0], vec![0.0; 2]),
            of(vec![0, 3], vec![2.0, 6.0], vec![0.0; 2]),
        ];
        assert_eq!(kept(&twice, &[], 1).len(), 4);
        let tail = [vec![Hit { id: 1, score: 0.0 }]];
        assert_eq!(kept(&two, &tail, 1).len(), 4);
    }

    #[test]
    fn merge_keeps_the_newest_copy_and_breaks_ties_by_id() {
        let hit = |id, score| Hit { id, score };
        let newer = vec![hit(7, 0.5), hit(3, 0.25)];
        let older = vec![hit(3, 0.9), hit(-1, 0.5), hit(2, 0.0), hit(1, -0.0)];
        let merged = merge(vec![newer, older], 10);
        assert_eq!(
            merged,
            [
                hit(-1, 0.5),
                hit(7, 0.5),
                hit(3, 0.25),
                hit(2, 0.0),
                hit(1, -0.0)
            ]
        );
    }
}
