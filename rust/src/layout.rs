//! Prototype (tiervec#752): other memory layouts of a segment's graph, built in memory beside the segment's own arrays. The spec is read
//! from `TV_LAYOUT` when a segment is opened: a comma list of `bfs` (renumber the rows), `flat`, `fac`, `node`, `slot`, `blk`, `fs`, `huge`.

use crate::rabitq::records::OneBit;
use crate::segment::Segment;

pub(crate) const DEG: usize = 32;
const HUGE: usize = 2 << 20;

/// asks for huge pages for the whole 2 MiB pages inside `data`, and has the kernel make them now
fn collapse<T>(data: &[T]) {
    #[cfg(target_os = "linux")]
    {
        let from = (data.as_ptr() as usize).next_multiple_of(HUGE);
        let to = (data.as_ptr() as usize + size_of_val(data)) / HUGE * HUGE;
        if to > from {
            // SAFETY: the range lies inside `data`; neither call changes a byte
            unsafe {
                libc::madvise(from as *mut libc::c_void, to - from, libc::MADV_HUGEPAGE);
                libc::madvise(
                    from as *mut libc::c_void,
                    to - from,
                    25, /* MADV_COLLAPSE */
                );
            }
        }
    }
}

/// zeroed bytes, aligned to 64, or to 2 MiB with transparent huge pages asked for before the first touch
pub(crate) struct Buf {
    ptr: *mut u8,
    len: usize,
    align: usize,
}
// SAFETY: written once while built, read only afterwards
unsafe impl Send for Buf {}
unsafe impl Sync for Buf {}

impl Buf {
    fn new(len: usize, huge: bool) -> Buf {
        if len == 0 {
            return Buf {
                ptr: std::ptr::NonNull::<u64>::dangling().as_ptr().cast(),
                len,
                align: 8,
            };
        }
        let align = if huge { HUGE } else { 64 };
        let layout =
            std::alloc::Layout::from_size_align(len.next_multiple_of(align), align).unwrap();
        // SAFETY: the layout has a size above zero
        let ptr = unsafe { std::alloc::alloc(layout) };
        assert!(!ptr.is_null());
        #[cfg(target_os = "linux")]
        if huge {
            // SAFETY: the range is the allocation, aligned to 2 MiB
            unsafe { libc::madvise(ptr.cast(), layout.size(), libc::MADV_HUGEPAGE) };
        }
        // SAFETY: the allocation holds `len` bytes
        unsafe { std::ptr::write_bytes(ptr, 0, len) };
        Buf { ptr, len, align }
    }

    #[inline(always)]
    pub(crate) fn bytes(&self) -> &[u8] {
        // SAFETY: `len` initialized bytes
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }

    fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: `len` initialized bytes, borrowed alone
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}

impl Drop for Buf {
    fn drop(&mut self) {
        if self.len > 0 {
            let layout = std::alloc::Layout::from_size_align(
                self.len.next_multiple_of(self.align),
                self.align,
            )
            .unwrap();
            // SAFETY: allocated with this layout
            unsafe { std::alloc::dealloc(self.ptr, layout) };
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Blocks {
    No,
    /// the records of the neighbors, one after another
    Records,
    /// the codes of the neighbors, transposed by byte, for a fast scan
    Fast,
}

pub(crate) struct Lay {
    pub(crate) dim: usize,
    pub(crate) blocks: Blocks,
    /// a slot a row: `[deg u32, 32 links]` (if `links`), the 1-bit record (if `record`), three factors (if `factors`), the codes
    slots: Buf,
    pub(crate) stride: usize,
    links: bool,
    pub(crate) only_links: bool,
    record: usize,
    factors: bool,
    head: usize,
    /// a flat copy of the records, when they are neither in the slots nor replaced by blocks
    records: Buf,
    rec_bytes: usize,
    /// the popcount of a record's code is stored behind it
    pub(crate) pop: bool,
    /// a block a row: `[deg u32, 32 links]` and the neighbors' part
    block: Buf,
    pub(crate) block_stride: usize,
}

/// bytes of the head of a slot or a block that holds links
const LINKS: usize = 4 + 4 * DEG;

impl Lay {
    pub(crate) fn build(spec: &str, seg: &Segment, one: &OneBit) -> Option<Lay> {
        let has = |w: &str| spec.split(',').any(|x| x == w);
        if ![
            "flat", "fac", "node", "slot", "blk", "fs", "huge", "pop", "links",
        ]
        .iter()
        .any(|w| has(w))
        {
            return None;
        }
        let at = std::time::Instant::now();
        let huge = has("huge");
        let sq8 = seg.sq8.as_ref()?;
        let (n, dim) = (seg.info.n, seg.info.dim);
        let rec_bytes = crate::rabitq::records::record_bytes(dim);
        let links = has("node") || has("slot") || has("links");
        let factors = has("node") || has("slot") || has("fac");
        // links alone: the codes stay where the segment holds them
        let only_links = has("links") && !factors;
        let record = if has("slot") { rec_bytes } else { 0 };
        let blocks = if has("blk") {
            Blocks::Records
        } else if has("fs") {
            Blocks::Fast
        } else {
            Blocks::No
        };
        let head = if links { LINKS } else { 0 } + record + if factors { 12 } else { 0 };
        let stride = if only_links {
            LINKS
        } else if factors {
            (head + dim).next_multiple_of(64)
        } else {
            dim
        };
        let mut slots = Buf::new(n * stride, huge);
        for (row, out) in slots.bytes_mut().chunks_exact_mut(stride).enumerate() {
            let mut p = 0;
            if links {
                let list = &seg.edges0[seg.off0[row] as usize..seg.off0[row + 1] as usize];
                assert!(list.len() <= DEG);
                out[0..4].copy_from_slice(&(list.len() as u32).to_le_bytes());
                for (to, &x) in out[4..LINKS].as_chunks_mut::<4>().0.iter_mut().zip(list) {
                    *to = x.to_le_bytes();
                }
                p = LINKS;
            }
            if record > 0 {
                out[p..p + record].copy_from_slice(one.rows.row(row));
                p += record;
            }
            if factors {
                for x in [sq8.base[row], sq8.delta[row], sq8.norm[row]] {
                    out[p..p + 4].copy_from_slice(&x.to_le_bytes());
                    p += 4;
                }
            }
            let with_codes = if only_links { 0 } else { dim };
            for (to, &c) in out[p..p + with_codes].iter_mut().zip(sq8.codes.row(row)) {
                *to = c as u8;
            }
        }
        let flat_records = record == 0 && blocks == Blocks::No;
        let pop = has("pop");
        assert!(!pop || flat_records);
        let rec_stride = if pop { rec_bytes + 4 } else { rec_bytes };
        let mut records = Buf::new(if flat_records { n * rec_stride } else { 0 }, huge);
        if flat_records {
            for (row, out) in records.bytes_mut().chunks_exact_mut(rec_stride).enumerate() {
                out[..rec_bytes].copy_from_slice(one.rows.row(row));
                if pop {
                    let ones: u32 = out[..rec_bytes - 12].iter().map(|b| b.count_ones()).sum();
                    out[rec_bytes..].copy_from_slice(&ones.to_le_bytes());
                }
            }
        }
        let cb = rec_bytes - 12;
        let block_stride = match blocks {
            Blocks::No => 0,
            Blocks::Records => (LINKS + DEG * rec_bytes).next_multiple_of(64),
            // links, 32 x 3 factors, 32 popcounts, then the codes from a 64-byte boundary
            Blocks::Fast => (FS_CODES + DEG * cb).next_multiple_of(64),
        };
        let mut block = Buf::new(n * block_stride, huge);
        if blocks != Blocks::No {
            for (row, out) in block.bytes_mut().chunks_exact_mut(block_stride).enumerate() {
                let list = &seg.edges0[seg.off0[row] as usize..seg.off0[row + 1] as usize];
                assert!(list.len() <= DEG);
                out[0..4].copy_from_slice(&(list.len() as u32).to_le_bytes());
                for (i, &x) in list.iter().enumerate() {
                    out[4 + 4 * i..8 + 4 * i].copy_from_slice(&x.to_le_bytes());
                    let rec = one.rows.row(x as usize);
                    if blocks == Blocks::Records {
                        out[LINKS + i * rec_bytes..LINKS + (i + 1) * rec_bytes]
                            .copy_from_slice(rec);
                    } else {
                        out[FS_FACTORS + 12 * i..FS_FACTORS + 12 * i + 12]
                            .copy_from_slice(&rec[cb..]);
                        let ones: u32 = rec[..cb].iter().map(|b| b.count_ones()).sum();
                        out[FS_ONES + 2 * i..FS_ONES + 2 * i + 2]
                            .copy_from_slice(&(ones as u16).to_le_bytes());
                        for t in 0..cb {
                            out[FS_CODES + t * DEG + i] = rec[t];
                        }
                    }
                }
            }
        }
        if huge {
            for b in [&slots, &records, &block] {
                collapse(b.bytes());
            }
            collapse(&seg.edges0);
            collapse(&seg.off0);
            collapse(&sq8.base);
            collapse(&sq8.delta);
            collapse(&sq8.norm);
        }
        eprintln!(
            "layout {spec}: built in {:.2} s, slots {} B a row, blocks {} B a row",
            at.elapsed().as_secs_f64(),
            stride,
            block_stride
        );
        Some(Lay {
            dim,
            blocks,
            slots,
            stride,
            links,
            record,
            only_links,
            factors,
            head,
            records,
            rec_bytes: rec_stride,
            pop,
            block,
            block_stride,
        })
    }

    #[inline(always)]
    fn slot(&self, row: usize) -> &[u8] {
        &self.slots.bytes()[row * self.stride..][..self.stride]
    }

    #[inline(always)]
    pub(crate) fn codes(&self, row: usize) -> &[i8] {
        let b = &self.slot(row)[self.head..self.head + self.dim];
        // SAFETY: i8 and u8 have one layout
        unsafe { std::slice::from_raw_parts(b.as_ptr().cast(), b.len()) }
    }

    /// base, delta, norm of a row, when the slot holds them
    #[inline(always)]
    pub(crate) fn factors(&self, row: usize) -> Option<[f32; 3]> {
        if !self.factors {
            return None;
        }
        let b = &self.slot(row)[self.head - 12..self.head];
        Some(std::array::from_fn(|i| {
            f32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap())
        }))
    }

    /// the record of a row (only without blocks)
    #[inline(always)]
    pub(crate) fn record(&self, row: usize) -> &[u8] {
        if self.record > 0 {
            &self.slot(row)[LINKS..LINKS + self.record]
        } else {
            &self.records.bytes()[row * self.rec_bytes..][..self.rec_bytes]
        }
    }

    /// whether a row's links are read from its block or slot
    pub(crate) fn has_links(&self) -> bool {
        self.links || self.blocks != Blocks::No
    }

    #[inline(always)]
    pub(crate) fn block(&self, row: usize) -> &[u8] {
        &self.block.bytes()[row * self.block_stride..][..self.block_stride]
    }

    /// `[deg, links]` of a row, as bytes
    #[inline(always)]
    pub(crate) fn links_of(&self, row: usize) -> (usize, &[[u8; 4]]) {
        let b = if self.blocks != Blocks::No {
            self.block(row)
        } else {
            self.slot(row)
        };
        let deg = u32::from_le_bytes(b[..4].try_into().unwrap()) as usize;
        (deg, &b[4..LINKS].as_chunks::<4>().0[..deg])
    }

    /// asks for what an expansion of `row` reads first
    #[inline(always)]
    pub(crate) fn prefetch_node(&self, row: usize) {
        if self.blocks != Blocks::No {
            crate::prefetch::range(
                self.block.bytes(),
                row * self.block_stride,
                self.block_stride,
            );
        } else if self.links {
            crate::prefetch::range(self.slots.bytes(), row * self.stride, LINKS);
        }
    }

    #[inline(always)]
    pub(crate) fn prefetch_codes(&self, row: usize) {
        crate::prefetch::range(
            self.slots.bytes(),
            row * self.stride + self.head.saturating_sub(12),
            self.dim + 12,
        );
    }

    #[inline(always)]
    pub(crate) fn prefetch_record(&self, row: usize) {
        if self.record > 0 {
            crate::prefetch::range(self.slots.bytes(), row * self.stride + LINKS, self.record);
        } else {
            crate::prefetch::range(self.records.bytes(), row * self.rec_bytes, self.rec_bytes);
        }
    }
}

pub(crate) const BLOCK_LINKS: usize = LINKS;
pub(crate) const FS_FACTORS: usize = LINKS;
pub(crate) const FS_ONES: usize = FS_FACTORS + 12 * DEG;
pub(crate) const FS_CODES: usize = (FS_ONES + 2 * DEG).next_multiple_of(64);

/// Renumbers the rows of a segment in breadth-first order of layer 0 from the entry row.
pub(crate) fn bfs(seg: &mut Segment, depth: bool) {
    let at = std::time::Instant::now();
    let n = seg.info.n;
    if n == 0 {
        return;
    }
    let mut new_of = vec![u32::MAX; n];
    let mut order: Vec<u32> = Vec::with_capacity(n);
    let mut head = 0;
    for start in std::iter::once(seg.info.entry_row).chain(0..n) {
        if new_of[start] != u32::MAX {
            continue;
        }
        if depth {
            // preorder, the first link of a row first
            let mut stack = vec![start as u32];
            while let Some(c) = stack.pop() {
                let c = c as usize;
                if new_of[c] != u32::MAX {
                    continue;
                }
                new_of[c] = order.len() as u32;
                order.push(c as u32);
                for &x in seg.edges0[seg.off0[c] as usize..seg.off0[c + 1] as usize]
                    .iter()
                    .rev()
                {
                    if new_of[x as usize] == u32::MAX {
                        stack.push(x);
                    }
                }
            }
            head = order.len();
            continue;
        }
        new_of[start] = order.len() as u32;
        order.push(start as u32);
        while head < order.len() {
            let c = order[head] as usize;
            head += 1;
            for &x in &seg.edges0[seg.off0[c] as usize..seg.off0[c + 1] as usize] {
                if new_of[x as usize] == u32::MAX {
                    new_of[x as usize] = order.len() as u32;
                    order.push(x);
                }
            }
        }
    }
    let old = || order.iter().map(|&o| o as usize);
    seg.ids = old().map(|o| seg.ids[o]).collect();
    seg.versions = seg.versions.as_ref().map(|v| old().map(|o| v[o]).collect());
    for r in &mut seg.by_id {
        *r = new_of[*r as usize];
    }
    seg.level = old().map(|o| seg.level[o]).collect();
    seg.up_idx = old().map(|o| seg.up_idx[o]).collect();
    for x in &mut seg.up_edges {
        *x = new_of[*x as usize];
    }
    let (mut off0, mut edges0) = (
        Vec::with_capacity(n + 1),
        Vec::with_capacity(seg.edges0.len()),
    );
    off0.push(0u32);
    for o in old() {
        let list = &seg.edges0[seg.off0[o] as usize..seg.off0[o + 1] as usize];
        edges0.extend(list.iter().map(|&x| new_of[x as usize]));
        off0.push(edges0.len() as u32);
    }
    (seg.off0, seg.edges0) = (off0, edges0);
    seg.info.entry_row = new_of[seg.info.entry_row] as usize;
    let dim = seg.info.dim;
    if let Some(q) = seg.sq8.as_mut() {
        let mut codes = Vec::with_capacity(n * dim);
        for o in old() {
            codes.extend_from_slice(q.codes.row(o));
        }
        q.codes = crate::rows::Rows::from_vec(dim, codes);
        q.base = old().map(|o| q.base[o]).collect();
        q.delta = old().map(|o| q.delta[o]).collect();
        q.norm = old().map(|o| q.norm[o]).collect();
    }
    eprintln!(
        "layout bfs: {n} rows renumbered in {:.2} s",
        at.elapsed().as_secs_f64()
    );
}
