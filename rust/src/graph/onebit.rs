//! The walk of layer 0 on the 1-bit records of a segment (`rabitq/records.rs`, issue #803). The rows are ordered by the 1-bit estimate of
//! their distance, and the 8-bit distance is computed only for a row whose lower bound can still beat the worst of the `k` results. The walk
//! stops as `beam` does, on estimates. The results carry 8-bit distances alone.
//!
//! The candidate list is one sorted array when nothing is hidden or filtered, as the search buffer of RaBitQ-Library's HNSW is (Apache-2.0,
//! `hnsw_search_impl.hpp` read; nothing copied). Otherwise, and for a very long list, it is the two heaps of `beam`, so that only rows that pass count
//! toward the beam.

use super::*;
use crate::layout::{BLOCK_LINKS, Blocks, DEG, FS_CODES, FS_FACTORS, FS_ONES};
use crate::rabitq::records::OneBit;

/// The candidate list is this much longer than `ef`, as `ef + ef / WIDER`, because an estimate orders the rows less well than the 8-bit
/// distance does: an `ef` then finds about what it finds in the walk on the 8-bit codes (issue #803).
const WIDER: usize = 4;

/// A longer candidate list is kept as heaps also when every row passes: an insert into the sorted array moves what lies behind it.
const SORTED_MOST: usize = 1_024;

const DONE: u32 = 1 << 31;

/// the `cap` best estimates seen, nearest first, each with a mark for "expanded"
#[derive(Default)]
struct Sorted {
    items: Vec<(f32, u32)>,
    cap: usize,
    cursor: usize,
}

impl Sorted {
    fn clear(&mut self, cap: usize) {
        self.items.clear();
        (self.cap, self.cursor) = (cap, 0);
    }

    #[inline]
    fn insert(&mut self, key: f32, row: u32) {
        if self.items.len() >= self.cap && self.items.last().is_some_and(|l| key >= l.0) {
            return;
        }
        let at = self.items.partition_point(|x| x.0 <= key);
        if self.items.len() >= self.cap {
            self.items.pop();
        }
        self.items.insert(at, (key, row));
        self.cursor = self.cursor.min(at);
    }

    /// the nearest row that is not expanded
    fn peek(&mut self) -> Option<u32> {
        while let Some(x) = self.items.get(self.cursor) {
            if x.1 & DONE == 0 {
                return Some(x.1);
            }
            self.cursor += 1;
        }
        None
    }

    /// `peek`, and marks the row as expanded
    fn pop(&mut self) -> Option<u32> {
        let row = self.peek()?;
        self.items[self.cursor].1 |= DONE;
        Some(row)
    }
}

/// the part of a `Scratch` that only this walk uses
#[derive(Default)]
pub(super) struct Lists {
    sorted: Sorted,
    /// the estimates of the passing rows of the beam, keys negated: the top is the worst
    pool: Heap,
    /// the rows of one neighbor list that are visited for the first time, their estimates, and those that get an 8-bit distance
    pick: Vec<u32>,
    found: Vec<(f32, f32)>,
    need: Vec<u32>,
    /// the places of the rows of `pick` in the neighbor list
    at: Vec<u8>,
}

impl Search<'_> {
    /// `beam` and `walk_first` on the records: the same budget of visits, the same sample of the filter (`below`; 0.0: none), and the same
    /// place for the results (`s.out`, the `k` nearest by 8-bit distance). Returns the rows that it looked at, or `None` where the exact
    /// scan has to answer.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn beam_one_bit(
        &self,
        s: &mut Scratch,
        one: &OneBit,
        entry: usize,
        entry_distance: f32,
        (ef, k): (usize, usize),
        budget: usize,
        below: f64,
    ) -> Option<usize> {
        let q = RabitqQuery::new(&one.rq, &s.query);
        let cap = ef.saturating_add(ef / WIDER);
        let budget = if budget > 0 {
            budget.max(cap.saturating_mul(50))
        } else {
            0
        };
        // only rows that pass count toward the beam, which one sorted array cannot say
        let open = self.hidden.is_some() || self.filter.is_some() || cap > SORTED_MOST;
        let ask = self.ahead != Ahead::No;
        let mut lists = std::mem::take(&mut s.one_bit);
        let Lists {
            sorted,
            pool,
            pick,
            found,
            need,
            at,
        } = &mut lists;
        let lay = self
            .seg
            .layout
            .get_or_init(|| crate::layout::Lay::build(&self.seg.layout_spec, self.seg, one))
            .as_ref();
        self.lay.set(lay);
        let blocks = lay.map_or(Blocks::No, |l| l.blocks);
        let mut linked = [0u32; DEG];
        // zero-memory form of the link gain: ask for the link offsets of the rows that may be expanded soon
        let offpf = self.seg.layout_spec.contains("offpf");
        sorted.clear(cap);
        pool.clear();
        s.candidates.clear();
        s.results.clear();
        let mut calls = if below > 0.0 {
            cap.saturating_mul(WALK_FIRST)
        } else {
            0
        };
        let (mut visited, mut asked) = (0usize, 1usize);
        s.stamp[entry] = s.walk;
        let first = one.estimate(&q, entry).0;
        let passes = self.passes(entry);
        if open {
            s.candidates.push(first, entry as u32);
            if passes {
                pool.push(-first, entry as u32);
            }
        } else {
            sorted.insert(first, entry as u32);
        }
        let mut stopped = self.stop(s, 1);
        if passes && !stopped {
            s.results.push(-entry_distance, entry as u32);
        }
        let mut over = false;
        while !stopped {
            let c = if open {
                let Some((estimate, c)) = s.candidates.top() else {
                    break;
                };
                if pool.len() >= cap && pool.top().is_some_and(|(key, _)| estimate > -key) {
                    break;
                }
                if budget > 0 && visited > budget {
                    over = true;
                    break;
                }
                if calls > 0 && asked > calls {
                    if self.stop(s, SAMPLE)
                        || scan_first(below, self.seg.info.n, |r| self.passes(r))
                    {
                        over = true;
                        break;
                    }
                    calls = 0;
                    continue;
                }
                s.candidates.pop();
                c
            } else {
                let Some(c) = sorted.pop() else { break };
                c
            } as usize;
            let list = match lay.filter(|l| l.has_links()) {
                Some(lay) => {
                    let (deg, links) = lay.links_of(c);
                    for (to, &x) in linked.iter_mut().zip(links) {
                        *to = u32::from_le_bytes(x);
                    }
                    &linked[..deg]
                }
                None => {
                    let (from, to) = (self.seg.off0[c] as usize, self.seg.off0[c + 1] as usize);
                    self.seg.edges0.get(from..to).unwrap_or_default()
                }
            };
            if blocks == Blocks::No {
                stopped = self.gather(s, list, pick);
            } else {
                stopped = self.gather_at(s, list, pick, at);
            }
            visited += pick.len();
            count_walk(0, 1);
            count_walk(1, pick.len());
            if offpf {
                for &x in pick.iter() {
                    prefetch::range(&self.seg.off0, x as usize, 2);
                }
            }
            if ask && blocks == Blocks::No {
                for &x in pick.iter() {
                    match lay {
                        Some(lay) => lay.prefetch_record(x as usize),
                        None => one.prefetch(x as usize),
                    }
                }
            }
            found.clear();
            match lay {
                None => {
                    let (quads, rest) = pick.as_chunks::<4>();
                    for &g in quads {
                        found.extend(one.estimate4(&q, g));
                    }
                    for &x in rest {
                        found.push(one.estimate(&q, x as usize));
                    }
                }
                Some(lay) if blocks == Blocks::No => {
                    let (quads, rest) = pick.as_chunks::<4>();
                    for &g in quads {
                        let rec = g.map(|x| lay.record(x as usize));
                        found.extend(if lay.pop {
                            one.estimate4_pop(&q, rec)
                        } else {
                            one.estimate4_of(&q, rec)
                        });
                    }
                    for &x in rest {
                        found.push(one.estimate_of(&q, lay.record(x as usize)));
                    }
                }
                Some(_) if pick.is_empty() => {}
                Some(lay) if blocks == Blocks::Records => {
                    let block = lay.block(c);
                    let width = crate::rabitq::records::record_bytes(self.seg.info.dim);
                    let rec = |i: u8| &block[BLOCK_LINKS + usize::from(i) * width..][..width];
                    let (quads, rest) = at.as_chunks::<4>();
                    for &g in quads {
                        found.extend(one.estimate4_of(&q, g.map(rec)));
                    }
                    for &i in rest {
                        found.push(one.estimate_of(&q, rec(i)));
                    }
                }
                Some(lay) => fast_scan(one, &q, lay.block(c), list.len(), at, found),
            }
            need.clear();
            for (&x, &(estimate, bound)) in pick.iter().zip(found.iter()) {
                let possible = s.results.len() < k
                    || s.results
                        .top()
                        .is_some_and(|(key, _)| estimate - bound < -key);
                if !open {
                    if possible {
                        need.push(x);
                    }
                    sorted.insert(estimate, x);
                    continue;
                }
                let candidate =
                    pool.len() < cap || pool.top().is_some_and(|(key, _)| estimate < -key);
                // the filter is asked only about a row that it can make a difference for
                let passes = (candidate || possible) && self.passes(x as usize);
                if passes && possible {
                    need.push(x);
                }
                if candidate {
                    s.candidates.push(estimate, x);
                    asked += 1;
                    if passes {
                        pool.push(-estimate, x);
                        if pool.len() > cap {
                            pool.pop();
                        }
                    }
                }
            }
            // the neighbor list of the row that is expanded next
            if ask
                && !open
                && let Some(next) = sorted.peek()
            {
                match lay.filter(|l| l.has_links()) {
                    Some(lay) => lay.prefetch_node(next as usize),
                    None => {
                        prefetch::range(&self.seg.edges0, self.seg.off0[next as usize] as usize, 32)
                    }
                }
            }
            count_walk(2, need.len());
            if !need.is_empty() {
                let mut dist = std::mem::take(&mut s.dist);
                self.score_rows(&s.query, need, &mut dist);
                for (&x, &d) in need.iter().zip(&dist) {
                    if s.results.len() < k || s.results.top().is_some_and(|(key, _)| d < -key) {
                        s.results.push(-d, x);
                        if s.results.len() > k {
                            s.results.pop();
                        }
                    }
                }
                s.dist = dist;
            }
        }
        s.one_bit = lists;
        if over {
            return None;
        }
        s.drain_results();
        Some(visited + 1)
    }
}

/// The estimates of the neighbors at the places `at` of a fast-scan block: the sums of all 32 codes in one pass of the table lookups.
fn fast_scan(
    one: &OneBit,
    q: &RabitqQuery,
    block: &[u8],
    deg: usize,
    at: &[u8],
    found: &mut Vec<(f32, f32)>,
) {
    let cb = one.rq.code_bytes();
    // for the low and the high nibble of each code byte, the sum of the query values of each of the 16 subsets of its 4 bits
    let lut = q.fs.get_or_init(|| {
        let planes = &q.q;
        let value = |i: usize| -> u8 {
            (0..4)
                .map(|k| ((planes[k * cb + i / 8] >> (i % 8)) & 1) << k)
                .sum()
        };
        let mut lut = vec![0u8; cb * 2 * 16];
        for j in 0..cb * 2 {
            for v in 0..16 {
                lut[j * 16 + v] = (0..4)
                    .filter(|b| v >> b & 1 == 1)
                    .map(|b| value(4 * j + b))
                    .sum();
            }
        }
        lut
    });
    let codes = &block[FS_CODES..FS_CODES + cb * DEG];
    let mut sums = [0u16; DEG];
    let _ = deg;
    #[cfg(target_arch = "x86_64")]
    {
        assert!(lut.len() == cb * 32 && std::is_x86_feature_detected!("avx2"));
        // SAFETY: AVX2 was detected, and the lengths are those that the function reads
        unsafe { scan_avx2(codes, lut, &mut sums) };
    }
    #[cfg(not(target_arch = "x86_64"))]
    for (i, s) in sums.iter_mut().enumerate() {
        for t in 0..cb {
            let b = codes[t * DEG + i];
            *s += u16::from(lut[t * 32 + usize::from(b & 15)])
                + u16::from(lut[t * 32 + 16 + usize::from(b >> 4)]);
        }
    }
    for &i in at {
        let i = usize::from(i);
        let ones = u16::from_le_bytes([block[FS_ONES + 2 * i], block[FS_ONES + 2 * i + 1]]);
        found.push(one.finish_of(
            q,
            &block[FS_FACTORS + 12 * i..][..12],
            u32::from(sums[i]),
            u32::from(ones),
        ));
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(unused_unsafe)]
unsafe fn scan_avx2(codes: &[u8], lut: &[u8], sums: &mut [u16; DEG]) {
    use std::arch::x86_64::*;
    // SAFETY: `codes` holds 32 bytes a code byte and `lut` 32 bytes a code byte, which the caller checked
    unsafe {
        let low = _mm256_set1_epi8(0x0f);
        let even_mask = _mm256_set1_epi16(0x00ff);
        let (mut even, mut odd) = (_mm256_setzero_si256(), _mm256_setzero_si256());
        for t in 0..codes.len() / 32 {
            let c = _mm256_loadu_si256(codes.as_ptr().add(32 * t).cast());
            let a = _mm256_broadcastsi128_si256(_mm_loadu_si128(lut.as_ptr().add(32 * t).cast()));
            let b =
                _mm256_broadcastsi128_si256(_mm_loadu_si128(lut.as_ptr().add(32 * t + 16).cast()));
            // a byte of this sum is at most 120
            let r = _mm256_add_epi8(
                _mm256_shuffle_epi8(a, _mm256_and_si256(c, low)),
                _mm256_shuffle_epi8(b, _mm256_and_si256(_mm256_srli_epi16(c, 4), low)),
            );
            even = _mm256_add_epi16(even, _mm256_and_si256(r, even_mask));
            odd = _mm256_add_epi16(odd, _mm256_srli_epi16(r, 8));
        }
        let (mut e, mut o) = ([0u16; 16], [0u16; 16]);
        _mm256_storeu_si256(e.as_mut_ptr().cast(), even);
        _mm256_storeu_si256(o.as_mut_ptr().cast(), odd);
        for i in 0..16 {
            sums[2 * i] = e[i];
            sums[2 * i + 1] = o[i];
        }
    }
}
