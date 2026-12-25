//! A cluster index (IVF) with 1-bit fast scan and 8-bit rescoring beside today's graph (tiervec#752, a research tool, not for the library).
//! Search only, static rows, one thread. x86-64 with AVX2 and FMA.
//!
//! The 1-bit estimator is RaBitQ's (Gao and Long, SIGMOD 2024, arXiv 2405.12497), and the 32-row table lookup is that of PQ fast scan
//! (André et al., VLDB 2015), as in FAISS and RaBitQ-Library. The code is written for this file; nothing is copied.
//!
//! `ivf_proto truth --data DIR`: `DIR/base.bin` (two u32, then fp32 rows, counted by the length of the file); `--queries FILE` the same
//! form. Writes `DIR/ivf_gt.bin` (row count, dimension, a sum of the queries, then the ids): for the tune queries, then the report queries, 10 ids each.
//! `ivf_proto run --data DIR --graph INDEX --queries FILE --nlists a,b [--spill 1|2]`.
#![allow(clippy::needless_range_loop, clippy::chunks_exact_to_as_chunks)]

#[cfg(all(unix, target_arch = "x86_64"))]
mod x {
    use std::arch::x86_64::*;
    use std::collections::BTreeMap;
    use std::io::{Read, Seek, SeekFrom};

    use tiervec::{Config, Scratch, TieredIndex};

    const THREADS: usize = 4;
    const K: usize = 10;
    /// tune queries 1500..2500, report queries 4000..5000 (development ranges)
    const TUNE: std::ops::Range<usize> = 1500..2500;
    const REPORT: std::ops::Range<usize> = 4000..5000;

    fn arg(name: &str, default: &str) -> String {
        let mut a = std::env::args().skip_while(|a| a != name);
        a.nth(1).unwrap_or_else(|| default.to_string())
    }

    fn cpu_us(clock: libc::clockid_t) -> f64 {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: the call writes the one struct that it is given
        unsafe { libc::clock_gettime(clock, &mut t) };
        t.tv_sec as f64 * 1e6 + t.tv_nsec as f64 / 1e3
    }
    fn thread_us() -> f64 {
        cpu_us(libc::CLOCK_THREAD_CPUTIME_ID)
    }
    fn process_s() -> f64 {
        cpu_us(libc::CLOCK_PROCESS_CPUTIME_ID) / 1e6
    }

    fn normalize(v: &mut [f32]) {
        let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        if n > 0.0 {
            v.iter_mut().for_each(|x| *x /= n);
        }
    }

    /// rows `first..first + count` of a data file, normalized, and the dimension
    fn load(file: &str, first: usize, count: Option<usize>) -> (Vec<f32>, usize) {
        let mut f = std::fs::File::open(file).unwrap_or_else(|e| panic!("{file}: {e}"));
        let len = f.metadata().unwrap().len() as usize;
        let mut h = [0u8; 8];
        f.read_exact(&mut h).unwrap();
        let d = u32::from_le_bytes(h[4..8].try_into().unwrap()) as usize;
        // the kernels take 32 bytes at a time, and above 1024 dimensions a block's 16-bit sums can wrap
        assert!(
            d.is_multiple_of(32) && d <= 1024,
            "{file}: {d} dimensions; a multiple of 32 up to 1024 is needed"
        );
        let n = count.unwrap_or((len - 8) / (4 * d) - first);
        f.seek(SeekFrom::Start((8 + first * d * 4) as u64)).unwrap();
        let mut out = vec![0f32; n * d];
        let mut buf = vec![0u8; 4 * d];
        let mut r = std::io::BufReader::with_capacity(1 << 20, f);
        for row in out.chunks_exact_mut(d) {
            r.read_exact(&mut buf).unwrap();
            for (o, b) in row.iter_mut().zip(buf.as_chunks::<4>().0) {
                *o = f32::from_le_bytes(*b);
            }
            normalize(row);
        }
        (out, d)
    }

    #[target_feature(enable = "avx2,fma")]
    fn dot(a: &[f32], b: &[f32]) -> f32 {
        let n = a.len();
        assert!(b.len() == n);
        let mut s = [_mm256_setzero_ps(); 4];
        let mut i = 0;
        while i + 32 <= n {
            for (j, s) in s.iter_mut().enumerate() {
                // SAFETY: i + 8j + 8 <= n
                unsafe {
                    let x = _mm256_loadu_ps(a.as_ptr().add(i + 8 * j));
                    let y = _mm256_loadu_ps(b.as_ptr().add(i + 8 * j));
                    *s = _mm256_fmadd_ps(x, y, *s);
                }
            }
            i += 32;
        }
        let v = _mm256_add_ps(_mm256_add_ps(s[0], s[1]), _mm256_add_ps(s[2], s[3]));
        let mut t = [0f32; 8];
        // SAFETY: eight floats
        unsafe { _mm256_storeu_ps(t.as_mut_ptr(), v) };
        let mut r: f32 = t.iter().sum();
        while i < n {
            r += a[i] * b[i];
            i += 1;
        }
        r
    }
    fn fdot(a: &[f32], b: &[f32]) -> f32 {
        // SAFETY: main checks for AVX2 and FMA
        unsafe { dot(a, b) }
    }

    fn par_map<T: Send + Clone + Default>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
        let mut out = vec![T::default(); n];
        let chunk = n.div_ceil(THREADS).max(1);
        std::thread::scope(|s| {
            for (t, part) in out.chunks_mut(chunk).enumerate() {
                let f = &f;
                s.spawn(move || {
                    for (i, o) in part.iter_mut().enumerate() {
                        *o = f(t * chunk + i);
                    }
                });
            }
        });
        out
    }

    fn queries() -> Vec<usize> {
        TUNE.chain(REPORT).collect()
    }

    /// row count, dimension, and a sum over the queries: what a truth file was made for
    fn stamp(n: usize, d: usize, q: &[f32]) -> [u32; 3] {
        let sum = q.iter().fold(0u32, |a, x| a.rotate_left(5) ^ x.to_bits());
        [n as u32, d as u32, sum]
    }

    pub fn truth() {
        let data = arg("--data", "");
        let (base, d) = load(&format!("{data}/base.bin"), 0, None);
        let (q, qd) = load(&arg("--queries", ""), 0, None);
        assert_eq!(qd, d, "the queries and the rows differ in dimension");
        assert!(
            q.len() / d >= REPORT.end,
            "--queries: {} rows are needed",
            REPORT.end
        );
        let qs = queries();
        let n = base.len() / d;
        // blocks of rows outside, so that a block is read from memory once for all queries of a thread
        let res: Vec<Vec<u32>> = {
            let mut tops: Vec<Vec<(f32, u32)>> = vec![Vec::new(); qs.len()];
            let chunk = qs.len().div_ceil(THREADS);
            std::thread::scope(|s| {
                for (t, part) in tops.chunks_mut(chunk).enumerate() {
                    let (base, q, qs) = (&base, &q, &qs);
                    s.spawn(move || {
                        for (b, block) in base.chunks(256 * d).enumerate() {
                            for (i, top) in part.iter_mut().enumerate() {
                                let id = qs[t * chunk + i];
                                let query = &q[id * d..][..d];
                                for (r, row) in block.chunks_exact(d).enumerate() {
                                    let s = -fdot(query, row);
                                    if top.len() < K || s < top[K - 1].0 {
                                        let at = top.partition_point(|x| x.0 <= s);
                                        top.insert(at, (s, (b * 256 + r) as u32));
                                        top.truncate(K);
                                    }
                                }
                            }
                        }
                    });
                }
            });
            tops.into_iter()
                .map(|t| t.into_iter().map(|x| x.1).collect())
                .collect()
        };
        let bytes: Vec<u8> = stamp(n, d, &q)
            .iter()
            .chain(res.iter().flatten())
            .flat_map(|x| x.to_le_bytes())
            .collect();
        std::fs::write(format!("{data}/ivf_gt.bin"), bytes).unwrap();
        println!("truth: {n} rows, {} queries", qs.len());
    }

    // ---- rotation: random signs and a Hadamard transform over the first and the last power of two, four rounds ----

    struct Rot {
        signs: Vec<Vec<f32>>,
        p: usize,
    }
    impl Rot {
        fn new(d: usize, rng: &mut Rng) -> Rot {
            let p = if d.is_power_of_two() {
                d
            } else {
                d.next_power_of_two() / 2
            };
            let signs = (0..4)
                .map(|_| {
                    (0..d)
                        .map(|_| if rng.next() & 1 == 0 { 1.0 } else { -1.0 })
                        .collect()
                })
                .collect();
            Rot { signs, p }
        }
        #[target_feature(enable = "avx2,fma")]
        fn apply_avx(&self, v: &mut [f32]) {
            let d = v.len();
            let norm = 1.0 / (self.p as f32).sqrt();
            for (round, s) in self.signs.iter().enumerate() {
                for (x, s) in v.iter_mut().zip(s) {
                    *x *= s;
                }
                let at = if round % 2 == 0 { 0 } else { d - self.p };
                let w = &mut v[at..at + self.p];
                let mut h = 1;
                while h < self.p {
                    for pair in w.chunks_exact_mut(2 * h) {
                        let (a, b) = pair.split_at_mut(h);
                        for (x, y) in a.iter_mut().zip(b) {
                            (*x, *y) = (*x + *y, *x - *y);
                        }
                    }
                    h *= 2;
                }
                w.iter_mut().for_each(|x| *x *= norm);
            }
        }
        fn apply(&self, v: &[f32]) -> Vec<f32> {
            let mut out = v.to_vec();
            // SAFETY: main checks for AVX2 and FMA
            unsafe { self.apply_avx(&mut out) };
            out
        }
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }
    }

    // ---- k-means ----

    /// the best `M` centroids of a row by L2 (rows and centroids need not be unit), as (distance less |x|², list)
    #[target_feature(enable = "avx2,fma")]
    fn nearest<const M: usize>(x: &[f32], c: &[f32], cn: &[f32]) -> [(f32, u32); M] {
        let mut best = [(f32::MAX, 0u32); M];
        for (j, (c, n)) in c.chunks_exact(x.len()).zip(cn).enumerate() {
            let s = n - 2.0 * dot(x, c);
            if s < best[M - 1].0 {
                let at = best.partition_point(|b| b.0 <= s);
                best.copy_within(at..M - 1, at + 1);
                best[at] = (s, j as u32);
            }
        }
        best
    }

    fn kmeans(base: &[f32], d: usize, nlist: usize, rng: &mut Rng) -> Vec<f32> {
        let n = base.len() / d;
        let sample = (nlist * 64).min(n);
        let mut ids: Vec<usize> = (0..n).collect();
        for i in 0..sample {
            let j = i + rng.next() as usize % (n - i);
            ids.swap(i, j);
        }
        ids.truncate(sample);
        let mut c: Vec<f32> = ids[..nlist]
            .iter()
            .flat_map(|&i| base[i * d..][..d].iter().copied())
            .collect();
        for _ in 0..8 {
            let cn: Vec<f32> = c.chunks_exact(d).map(|c| fdot(c, c)).collect();
            // SAFETY: main checks for AVX2 and FMA
            let of = par_map(sample, |i| unsafe {
                nearest::<1>(&base[ids[i] * d..][..d], &c, &cn)[0].1
            });
            let mut sum = vec![0f64; nlist * d];
            let mut count = vec![0usize; nlist];
            for (&i, &l) in ids.iter().zip(&of) {
                count[l as usize] += 1;
                for (s, x) in sum[l as usize * d..][..d]
                    .iter_mut()
                    .zip(&base[i * d..][..d])
                {
                    *s += f64::from(*x);
                }
            }
            for l in 0..nlist {
                let row = &mut c[l * d..][..d];
                if count[l] == 0 {
                    let i = ids[rng.next() as usize % sample];
                    row.copy_from_slice(&base[i * d..][..d]);
                } else {
                    for (o, s) in row.iter_mut().zip(&sum[l * d..][..d]) {
                        *o = (*s / count[l] as f64) as f32;
                    }
                }
            }
        }
        c
    }

    // ---- 1-bit blocks of 32 rows ----

    #[derive(Default, Clone)]
    struct List {
        /// position of the row's 8-bit code
        rows: Vec<u32>,
        /// per 32 rows, per group of 4 dimensions, 16 bytes: byte i holds row i (low nibble) and row i + 16 (high nibble)
        blocks: Vec<u8>,
        add: Vec<f32>,
        f: Vec<f32>,
    }

    impl List {
        /// `r` = rotated row less rotated centroid, `c` = rotated centroid
        fn push(&mut self, pos: u32, r: &[f32], c: &[f32]) {
            let groups = r.len() / 4;
            let at = self.rows.len() % 32;
            if at == 0 {
                self.blocks.resize(self.blocks.len() + groups * 16, 0);
                self.add.resize(self.add.len() + 32, f32::MAX / 4.0);
                self.f.resize(self.f.len() + 32, 0.0);
            }
            let block = self.blocks.len() - groups * 16;
            let (mut l1, mut l2, mut xc) = (0f32, 0f32, 0f32);
            for (g, part) in r.chunks_exact(4).enumerate() {
                let mut nib = 0u8;
                for (j, &v) in part.iter().enumerate() {
                    let up = v > 0.0;
                    nib |= u8::from(up) << j;
                    l1 += v.abs();
                    l2 += v * v;
                    xc += if up { c[g * 4 + j] } else { -c[g * 4 + j] };
                }
                self.blocks[block + g * 16 + at % 16] |= nib << if at < 16 { 0 } else { 4 };
            }
            let f = if l1 > 0.0 { l2 / l1 } else { 0.0 };
            let i = self.rows.len();
            self.add[i] = l2 + 2.0 * f * xc;
            self.f[i] = f;
            self.rows.push(pos);
        }
    }

    /// the query's table: per group, 16 sums quantized to a byte; the sum over groups is `bias + step * acc`
    struct Lut {
        table: Vec<u8>,
        bias: f32,
        step: f32,
        sumq: f32,
    }
    fn lut(q: &[f32]) -> Lut {
        let mut all = vec![0f32; q.len() / 4 * 16];
        let (mut bias, mut range) = (0f32, 0f32);
        for (t, part) in all.chunks_exact_mut(16).zip(q.chunks_exact(4)) {
            for v in 1..16usize {
                t[v] = t[v & (v - 1)] + part[v.trailing_zeros() as usize];
            }
            let lo: f32 = part.iter().map(|x| x.min(0.0)).sum();
            let hi: f32 = part.iter().map(|x| x.max(0.0)).sum();
            bias += lo;
            range = f32::max(range, hi - lo);
            t.iter_mut().for_each(|x| *x -= lo);
        }
        let step = (range / 255.0).max(1e-12);
        let table = all.iter().map(|x| (x / step + 0.5) as u8).collect();
        Lut {
            table,
            bias,
            step,
            sumq: q.iter().sum(),
        }
    }

    /// the estimates below `limit` of the rows of a list, pushed to `out` as (estimate, position)
    #[target_feature(enable = "avx2,fma")]
    fn scan(l: &List, lut: &Lut, qc2: f32, out: &mut Top) {
        let groups = lut.table.len() / 16;
        let n = l.rows.len();
        for b in 0..n.div_ceil(32) {
            let block = &l.blocks[b * groups * 16..][..groups * 16];
            let sums = block_sums(block, &lut.table);
            let mut est = [0f32; 32];
            for j in 0..4 {
                // SAFETY: the arrays of a list are padded to 32 rows
                unsafe {
                    let s = _mm256_cvtepi32_ps(_mm256_cvtepu16_epi32(_mm_loadu_si128(
                        sums.as_ptr().add(j * 8).cast(),
                    )));
                    let s = _mm256_fmadd_ps(s, _mm256_set1_ps(lut.step), _mm256_set1_ps(lut.bias));
                    // add + qc2 + 2 f sumq - 4 f s
                    let t =
                        _mm256_fnmadd_ps(s, _mm256_set1_ps(4.0), _mm256_set1_ps(2.0 * lut.sumq));
                    let f = _mm256_loadu_ps(l.f.as_ptr().add(b * 32 + j * 8));
                    let a = _mm256_loadu_ps(l.add.as_ptr().add(b * 32 + j * 8));
                    let e = _mm256_fmadd_ps(f, t, _mm256_add_ps(a, _mm256_set1_ps(qc2)));
                    _mm256_storeu_ps(est.as_mut_ptr().add(j * 8), e);
                    let m = _mm256_cmp_ps::<_CMP_LT_OQ>(e, _mm256_set1_ps(out.limit));
                    let mut m = _mm256_movemask_ps(m) as u32;
                    while m != 0 {
                        let i = j * 8 + m.trailing_zeros() as usize;
                        m &= m - 1;
                        if b * 32 + i < n {
                            out.push(est[i], l.rows[b * 32 + i]);
                        }
                    }
                }
            }
        }
    }

    /// the 32 sums of one block in row order
    #[target_feature(enable = "avx2")]
    #[inline]
    fn block_sums(block: &[u8], table: &[u8]) -> [u16; 32] {
        let low = _mm256_set1_epi8(0x0f);
        // acc[0], acc[1]: even and odd rows of 0..16; acc[2], acc[3]: of 16..32; each register holds two groups' lanes
        let mut acc = [_mm256_setzero_si256(); 4];
        assert!(block.len() == table.len() && block.len().is_multiple_of(32));
        for at in (0..block.len()).step_by(32) {
            // SAFETY: at + 32 <= len of both
            let (codes, t) = unsafe {
                (
                    _mm256_loadu_si256(block.as_ptr().add(at).cast()),
                    _mm256_loadu_si256(table.as_ptr().add(at).cast()),
                )
            };
            let lo = _mm256_shuffle_epi8(t, _mm256_and_si256(codes, low));
            let hi = _mm256_shuffle_epi8(t, _mm256_and_si256(_mm256_srli_epi16(codes, 4), low));
            // even rows carry the odd ones in their high bytes; they are taken out after the loop (wrapping sums)
            acc[0] = _mm256_add_epi16(acc[0], lo);
            acc[1] = _mm256_add_epi16(acc[1], _mm256_srli_epi16(lo, 8));
            acc[2] = _mm256_add_epi16(acc[2], hi);
            acc[3] = _mm256_add_epi16(acc[3], _mm256_srli_epi16(hi, 8));
        }
        acc[0] = _mm256_sub_epi16(acc[0], _mm256_slli_epi16(acc[1], 8));
        acc[2] = _mm256_sub_epi16(acc[2], _mm256_slli_epi16(acc[3], 8));
        let mut out = [0u16; 32];
        for half in 0..2 {
            let fold = |v: __m256i| {
                _mm_add_epi16(_mm256_castsi256_si128(v), _mm256_extracti128_si256::<1>(v))
            };
            let (e, o) = (fold(acc[2 * half]), fold(acc[2 * half + 1]));
            // SAFETY: 16 sums for each half
            unsafe {
                let p = out.as_mut_ptr().add(16 * half);
                _mm_storeu_si128(p.cast(), _mm_unpacklo_epi16(e, o));
                _mm_storeu_si128(p.add(8).cast(), _mm_unpackhi_epi16(e, o));
            }
        }
        out
    }

    /// the best `keep` (estimate, position) seen, with the limit that a new one has to beat
    struct Top {
        v: Vec<(f32, u32)>,
        keep: usize,
        limit: f32,
    }
    impl Top {
        fn new() -> Top {
            Top {
                v: Vec::new(),
                keep: 0,
                limit: f32::MAX,
            }
        }
        fn reset(&mut self, keep: usize) {
            self.v.clear();
            self.keep = keep;
            self.limit = f32::MAX;
        }
        #[inline]
        fn push(&mut self, s: f32, p: u32) {
            if s < self.limit {
                self.v.push((s, p));
                if self.v.len() >= 2 * self.keep {
                    self.cut();
                }
            }
        }
        fn cut(&mut self) {
            if self.v.len() > self.keep {
                self.v
                    .select_nth_unstable_by(self.keep - 1, |a, b| a.0.total_cmp(&b.0));
                self.v.truncate(self.keep);
                self.limit = self.v[self.keep - 1].0;
            }
        }
    }

    // ---- 8-bit codes ----

    struct Sq8 {
        min: Vec<f32>,
        step: Vec<f32>,
        codes: Vec<u8>,
        /// 1 / length of the decoded row
        inv: Vec<f32>,
    }

    #[target_feature(enable = "avx2")]
    fn idot(code: &[u8], w: &[i16]) -> i32 {
        let mut s = [_mm256_setzero_si256(); 2];
        assert!(code.len() == w.len() && code.len().is_multiple_of(32));
        for at in (0..code.len()).step_by(32) {
            for (j, s) in s.iter_mut().enumerate() {
                // SAFETY: at + 16j + 16 <= len
                unsafe {
                    let c = _mm256_cvtepu8_epi16(_mm_loadu_si128(
                        code.as_ptr().add(at + 16 * j).cast(),
                    ));
                    let q = _mm256_loadu_si256(w.as_ptr().add(at + 16 * j).cast());
                    *s = _mm256_add_epi32(*s, _mm256_madd_epi16(c, q));
                }
            }
        }
        let v = _mm256_add_epi32(s[0], s[1]);
        let mut t = [0i32; 8];
        // SAFETY: eight ints
        unsafe { _mm256_storeu_si256(t.as_mut_ptr().cast(), v) };
        t.iter().sum()
    }

    // ---- the index ----

    struct Ivf {
        d: usize,
        nlist: usize,
        rot: Rot,
        centroids: Vec<f32>,
        cn: Vec<f32>,
        lists: Vec<List>,
        /// the centroids as 1-bit codes around their mean, to choose lists without a float pass over all
        coarse: List,
        coarse_mean: Vec<f32>,
        sq: Sq8,
        ids: Vec<u32>,
    }

    struct Buf {
        coarse: Top,
        top: Top,
        near: Vec<(f32, u32)>,
        w: Vec<i16>,
        seen: Vec<u32>,
        epoch: u32,
        best: Vec<(f32, u32)>,
        scanned: u64,
        rescored: u64,
        /// microseconds of the stages: rotate, table and list choice; the scan of the lists; the 8-bit rescoring
        stage: [f64; 3],
    }
    impl Buf {
        fn new(n: usize) -> Buf {
            Buf {
                coarse: Top::new(),
                top: Top::new(),
                near: Vec::new(),
                w: Vec::new(),
                seen: vec![0; n],
                epoch: 0,
                best: Vec::new(),
                scanned: 0,
                rescored: 0,
                stage: [0.0; 3],
            }
        }
    }

    fn build_ivf(base: &[f32], d: usize, nlist: usize, spill: usize) -> Ivf {
        let n = base.len() / d;
        let mut rng = Rng(752);
        let at = process_s();
        let centroids = kmeans(base, d, nlist, &mut rng);
        let train_s = process_s() - at;
        let at = process_s();
        let cn: Vec<f32> = centroids.chunks_exact(d).map(|c| fdot(c, c)).collect();
        // the second list is the one of SOAR (Sun et al., NeurIPS 2023): near the row, with a residual not along the first residual
        // SAFETY: main checks for AVX2 and FMA
        let of: Vec<[u32; 2]> = par_map(n, |i| unsafe {
            let x = &base[i * d..][..d];
            if spill == 1 {
                let a = nearest::<1>(x, &centroids, &cn)[0].1;
                return [a, a];
            }
            let near = nearest::<8>(x, &centroids, &cn);
            let res = |l: u32| -> Vec<f32> {
                x.iter()
                    .zip(&centroids[l as usize * d..][..d])
                    .map(|(a, b)| a - b)
                    .collect()
            };
            let first = res(near[0].1);
            let fl = fdot(&first, &first).max(1e-12);
            let second = near[1..]
                .iter()
                .map(|&(_, l)| {
                    let r = res(l);
                    let p = fdot(&r, &first);
                    (fdot(&r, &r) + p * p / fl, l)
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .unwrap();
            [near[0].1, second.1]
        });
        // rows in the order of their first list, so that a list's 8-bit codes lie together
        let mut ids: Vec<u32> = (0..n as u32).collect();
        ids.sort_by_key(|&i| of[i as usize][0]);
        let mut min = vec![f32::MAX; d];
        let mut max = vec![f32::MIN; d];
        for row in base.chunks_exact(d) {
            for j in 0..d {
                min[j] = min[j].min(row[j]);
                max[j] = max[j].max(row[j]);
            }
        }
        let step: Vec<f32> = min
            .iter()
            .zip(&max)
            .map(|(a, b)| ((b - a) / 255.0).max(1e-12))
            .collect();
        let mut codes = vec![0u8; n * d];
        let mut inv = vec![0f32; n];
        for (pos, &i) in ids.iter().enumerate() {
            let mut norm = 0.0;
            for j in 0..d {
                let c = ((base[i as usize * d + j] - min[j]) / step[j] + 0.5) as u8;
                codes[pos * d + j] = c;
                let v = min[j] + f32::from(c) * step[j];
                norm += v * v;
            }
            inv[pos] = 1.0 / norm.sqrt();
        }
        let rot = Rot::new(d, &mut rng);
        let rotc: Vec<f32> = centroids
            .chunks_exact(d)
            .flat_map(|c| rot.apply(c))
            .collect();
        let mut members: Vec<Vec<u32>> = vec![Vec::new(); nlist];
        for (pos, &i) in ids.iter().enumerate() {
            let [a, b] = of[i as usize];
            members[a as usize].push(pos as u32);
            if b != a {
                members[b as usize].push(pos as u32);
            }
        }
        let lists: Vec<List> = par_map(nlist, |l| {
            let c = &rotc[l * d..][..d];
            let mut list = List::default();
            for &pos in &members[l] {
                let x = rot.apply(&base[ids[pos as usize] as usize * d..][..d]);
                let r: Vec<f32> = x.iter().zip(c).map(|(a, b)| a - b).collect();
                list.push(pos, &r, c);
            }
            list
        });
        let mut coarse_mean = vec![0f32; d];
        for c in rotc.chunks_exact(d) {
            for (m, x) in coarse_mean.iter_mut().zip(c) {
                *m += x / nlist as f32;
            }
        }
        let mut coarse = List::default();
        for (l, c) in rotc.chunks_exact(d).enumerate() {
            let r: Vec<f32> = c.iter().zip(&coarse_mean).map(|(a, b)| a - b).collect();
            coarse.push(l as u32, &r, &coarse_mean);
        }
        let encode_s = process_s() - at;
        let mut sizes: Vec<usize> = lists.iter().map(|l| l.rows.len()).collect();
        sizes.sort_unstable();
        let entries: usize = sizes.iter().map(|x| x.next_multiple_of(32)).sum();
        // per entry: a row number, the 1-bit code, two floats; per row: the 8-bit code, a length, an id
        let bytes = entries as f64 * (4.0 + d as f64 / 8.0 + 8.0) / n as f64
            + d as f64
            + 8.0
            + nlist as f64 * (4 * d + d / 8 + 16) as f64 / n as f64;
        println!(
            "build nlist {nlist} spill {spill}: train_cpu_s {train_s:.1} assign_encode_cpu_s {encode_s:.1} bytes_per_row {bytes:.0} list p50 {} p99 {} max {}",
            sizes[nlist / 2],
            sizes[nlist * 99 / 100],
            sizes[nlist - 1]
        );
        Ivf {
            d,
            nlist,
            rot,
            centroids,
            cn,
            lists,
            coarse,
            coarse_mean,
            sq: Sq8 {
                min,
                step,
                codes,
                inv,
            },
            ids,
        }
    }

    impl Ivf {
        /// the `K` best ids of a unit query; `exact` ranks every centroid in float, else the 1-bit codes of the centroids choose
        /// which to rank in float
        #[target_feature(enable = "avx2,fma")]
        fn search(&self, q: &[f32], a: Arm, b: &mut Buf) {
            let Arm {
                nprobe,
                keep,
                exact,
                eps,
                ..
            } = a;
            let d = self.d;
            let t0 = thread_us();
            let rq = self.rot.apply(q);
            let table = lut(&rq);
            b.near.clear();
            let key = |l: usize| self.cn[l] - 2.0 * fdot(q, &self.centroids[l * d..][..d]);
            if exact {
                b.near.extend((0..self.nlist).map(|l| (key(l), l as u32)));
            } else {
                b.coarse.reset((nprobe * 2 + 16).min(self.nlist));
                let qc: f32 = rq
                    .iter()
                    .zip(&self.coarse_mean)
                    .map(|(a, b)| (a - b) * (a - b))
                    .sum();
                scan(&self.coarse, &table, qc, &mut b.coarse);
                b.coarse.cut();
                b.near
                    .extend(b.coarse.v.iter().map(|&(_, l)| (key(l as usize), l)));
            }
            let nprobe = nprobe.min(b.near.len());
            b.near
                .select_nth_unstable_by(nprobe - 1, |a, b| a.0.total_cmp(&b.0));
            b.near.truncate(nprobe);
            b.near.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            b.top.reset(keep);
            let t1 = thread_us();
            let cut = (1.0 + b.near[0].0) * (1.0 + eps);
            for (at, &(dist, l)) in b.near.iter().enumerate() {
                if at > 0 && 1.0 + dist > cut {
                    break;
                }
                // |q - c|²: |q| = 1 and dist = |c|² - 2 <q, c>
                let list = &self.lists[l as usize];
                b.scanned += list.rows.len() as u64;
                scan(list, &table, 1.0 + dist, &mut b.top);
            }
            b.top.cut();
            let t2 = thread_us();
            // rescore on the 8-bit codes, the codes of the candidates in memory order
            b.epoch += 1;
            let mut most = 0f32;
            let w: Vec<f32> = q.iter().zip(&self.sq.step).map(|(q, s)| q * s).collect();
            w.iter().for_each(|x| most = most.max(x.abs()));
            let scale = 8000.0 / most.max(1e-12);
            b.w.clear();
            b.w.extend(w.iter().map(|x| (x * scale).round() as i16));
            let offset = fdot(q, &self.sq.min);
            b.best.clear();
            b.top.v.sort_unstable_by_key(|x| x.1);
            for &(_, pos) in &b.top.v {
                let pos = pos as usize;
                if b.seen[pos] == b.epoch {
                    continue;
                }
                b.seen[pos] = b.epoch;
                b.rescored += 1;
                let s = idot(&self.sq.codes[pos * d..][..d], &b.w) as f32 / scale;
                let s = -(offset + s) * self.sq.inv[pos];
                if b.best.len() < K || s < b.best[K - 1].0 {
                    let at = b.best.partition_point(|x| x.0 <= s);
                    b.best.insert(at, (s, self.ids[pos]));
                    b.best.truncate(K);
                }
            }
            let t3 = thread_us();
            b.stage[0] += t1 - t0;
            b.stage[1] += t2 - t1;
            b.stage[2] += t3 - t2;
        }
    }

    fn graph_config() -> Config {
        let mut map: BTreeMap<String, String> = Config::defaults()
            .to_map()
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        for (k, v) in [
            ("graph.sq8", "true"),
            ("graph.sq8Only", "true"),
            ("tailLimit", "2000000"),
            ("tailAgeMs", "0"),
        ] {
            map.insert(k.to_string(), v.to_string());
        }
        Config::from_map(map).unwrap()
    }

    #[derive(Clone, Copy)]
    struct Arm {
        ivf: usize,
        nprobe: usize,
        keep: usize,
        exact: bool,
        /// lists with |q - c|² above (1 + eps) times that of the nearest are not scanned
        eps: f32,
    }

    pub fn run() {
        let data = arg("--data", "");
        let (queries, d) = load(&arg("--queries", ""), 0, None);
        assert!(
            queries.len() / d >= REPORT.end,
            "--queries: {} rows are needed",
            REPORT.end
        );
        let gt: Vec<u32> = std::fs::read(format!("{data}/ivf_gt.bin"))
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&x| u32::from_le_bytes(x))
            .collect();
        let ntune = TUNE.len();
        let tune: Vec<usize> = TUNE.collect();
        let report: Vec<usize> = REPORT.collect();
        let query = |i: usize| &queries[i * d..][..d];
        let hits = |at: usize, got: &mut dyn Iterator<Item = u32>| {
            let want = &gt[3 + at * K..][..K];
            got.filter(|i| want.contains(i)).count()
        };

        let t = TieredIndex::open(arg("--graph", ""), graph_config()).unwrap();
        assert!(
            t.segment_count() == 1 && t.pending_tail() == 0 && t.segments_sq8().iter().all(|&x| x),
            "--graph: one codes-only segment without a tail is needed"
        );
        assert!(
            t.metric() == tiervec::Metric::Cosine,
            "--graph: cosine is needed"
        );
        // makes the 1-bit records
        while t.maintain_step().unwrap().is_some() {}
        let n;
        let mut ivfs = Vec::new();
        {
            let (base, bd) = load(&format!("{data}/base.bin"), 0, None);
            assert_eq!(bd, d, "the queries and the rows differ in dimension");
            n = base.len() / d;
            assert_eq!(
                t.segments_measured().iter().map(|x| x.0).sum::<usize>(),
                n,
                "the graph does not hold the rows of base.bin"
            );
            assert_eq!(
                gt[..3],
                stamp(n, d, &queries),
                "ivf_gt.bin is of other rows or queries: run truth"
            );
            println!(
                "rows {n} dim {d}; graph: segments {}, bytes_held per row {:.0}",
                t.segment_count(),
                t.bytes_held() as f64 / n as f64
            );
            let spill: usize = arg("--spill", "1").parse().unwrap();
            assert!(spill == 1 || spill == 2, "--spill is 1 or 2");
            for nl in arg("--nlists", "512").split(',') {
                let nl: usize = nl.parse().unwrap();
                assert!(nl > 0 && nl <= n, "--nlists: 1 to {n}");
                ivfs.push(build_ivf(&base, d, nl, spill));
            }
        }
        let mut buf = Buf::new(n);
        let mut s = Scratch::new();

        let ivf_eval = |a: Arm, set: &[usize], base_at: usize, buf: &mut Buf| -> (f64, f64) {
            let mut found = 0;
            (buf.scanned, buf.rescored) = (0, 0);
            let at = thread_us();
            for (j, &i) in set.iter().enumerate() {
                // SAFETY: main checks for AVX2 and FMA
                unsafe { ivfs[a.ivf].search(query(i), a, buf) };
                found += hits(base_at + j, &mut buf.best.iter().map(|x| x.1));
            }
            let us = (thread_us() - at) / set.len() as f64;
            (found as f64 / (K * set.len()) as f64, us)
        };

        // the cheapest setting of each list count that reaches the target on the tune queries (lists chosen in float below 1,024 lists, else by 1-bit codes)
        let targets = [0.96, 0.98];
        let mut chosen: Vec<Vec<Arm>> = vec![Vec::new(); targets.len()];
        for v in 0..ivfs.len() {
            let mut best: [Option<(f64, Arm, f64)>; 2] = [None, None];
            let exact = ivfs[v].nlist < 1024;
            for eps in [1e9f32, 0.5, 0.35, 0.25, 0.18] {
                for keep in [40usize, 80, 160, 320, 640] {
                    let mut done = [false; 2];
                    let mut nprobe = 8.min(ivfs[v].nlist);
                    let mut last = 0.0;
                    while nprobe <= ivfs[v].nlist && !done[1] {
                        let a = Arm {
                            ivf: v,
                            nprobe,
                            keep,
                            exact,
                            eps,
                        };
                        let (r, _) = ivf_eval(a, &tune, 0, &mut buf);
                        for (g, &want) in targets.iter().enumerate() {
                            if !done[g] && r >= want {
                                done[g] = true;
                                // the better of two passes
                                let us = ivf_eval(a, &tune, 0, &mut buf)
                                    .1
                                    .min(ivf_eval(a, &tune, 0, &mut buf).1);
                                if best[g].is_none_or(|b| us < b.0) {
                                    best[g] = Some((us, a, r));
                                }
                            }
                        }
                        // more lists no longer help: this keep and cut are the limit
                        if nprobe >= 64 && r - last < 0.001 {
                            break;
                        }
                        last = r;
                        if nprobe == ivfs[v].nlist {
                            break;
                        }
                        nprobe = (nprobe + 1).max(nprobe * 5 / 4).min(ivfs[v].nlist);
                    }
                }
            }
            for (g, b) in best.iter().enumerate() {
                match b {
                    Some((us, a, r)) => {
                        println!(
                            "tune nlist {} target {}: nprobe {} keep {} eps {} coarse {} recall {r:.4} mean_us {us:.1}",
                            ivfs[v].nlist,
                            targets[g],
                            a.nprobe,
                            a.keep,
                            a.eps,
                            if a.exact { "float" } else { "1bit" }
                        );
                        chosen[g].push(*a);
                    }
                    None => println!(
                        "tune nlist {} target {}: not reached",
                        ivfs[v].nlist, targets[g]
                    ),
                }
            }
        }

        // the graph at a range of efforts on the report queries
        let efs: Vec<usize> = arg("--efs", "32,48,64,80,96,120,160,192,240,320,400,480,640")
            .split(',')
            .map(|x| x.parse().unwrap())
            .collect();
        for q in &report {
            t.search(query(*q), &t.default_params(K), &mut s).unwrap();
        }
        let graph_eval = |ef: usize, s: &mut Scratch| -> f64 {
            let params = t.default_params(K).compact_ef(ef);
            let mut found = 0;
            for (j, &i) in report.iter().enumerate() {
                let h = t.search(query(i), &params, s).unwrap();
                found += hits(ntune + j, &mut h.iter().map(|x| x.id as u32));
            }
            found as f64 / (K * report.len()) as f64
        };
        let graph_recall: Vec<f64> = efs.iter().map(|&ef| graph_eval(ef, &mut s)).collect();
        println!(
            "graph recall by ef: {}",
            efs.iter()
                .zip(&graph_recall)
                .map(|(e, r)| format!("{e}:{r:.4}"))
                .collect::<Vec<_>>()
                .join(" ")
        );

        // timing: rounds alternate between the graph and the cluster index, block by block
        let rounds: usize = arg("--rounds", "6").parse().unwrap();
        assert!(rounds > 0, "--rounds: at least 1");
        for (g, arms) in chosen.iter().enumerate() {
            for &a in arms {
                buf.stage = [0.0; 3];
                let (recall, _) = ivf_eval(a, &report, ntune, &mut buf);
                let st = buf.stage.map(|x| x / report.len() as f64);
                println!(
                    "STAGES nlist {} target {}: choose_us {:.1} scan_us {:.1} rescore_us {:.1} ns_per_row {:.1}",
                    ivfs[a.ivf].nlist,
                    targets[g],
                    st[0],
                    st[1],
                    st[2],
                    st[1] * 1e3 * report.len() as f64 / buf.scanned as f64
                );
                let (scanned, rescored) = (
                    buf.scanned as f64 / report.len() as f64,
                    buf.rescored as f64 / report.len() as f64,
                );
                // the smallest effort of the graph that reaches this recall
                let (mut lo, mut ef) = (10usize, 1000usize);
                while lo < ef {
                    let mid = (lo + ef) / 2;
                    if graph_eval(mid, &mut s) >= recall {
                        ef = mid;
                    } else {
                        lo = mid + 1;
                    }
                }
                let graph_at = graph_eval(ef, &mut s);
                if graph_at < recall {
                    println!(
                        "ivf nlist {} target {}: the graph does not reach recall {recall:.4}",
                        ivfs[a.ivf].nlist, targets[g]
                    );
                    continue;
                }
                let params = t.default_params(K).compact_ef(ef);
                let blocks: Vec<&[usize]> = report.chunks(100).collect();
                let mut times: [Vec<f64>; 2] = Default::default();
                for round in 0..=rounds {
                    for b in 0..blocks.len() {
                        for turn in 0..2 {
                            let which = (turn + round + b) % 2;
                            // half the set apart, so that neither reads what the other has just read
                            for &i in blocks[(b + which * blocks.len() / 2) % blocks.len()] {
                                let q = query(i);
                                let at = thread_us();
                                if which == 0 {
                                    // SAFETY: main checks for AVX2 and FMA
                                    unsafe { ivfs[a.ivf].search(q, a, &mut buf) };
                                } else {
                                    std::hint::black_box(t.search(q, &params, &mut s).unwrap());
                                }
                                if round > 0 {
                                    times[which].push(thread_us() - at);
                                }
                            }
                        }
                    }
                }
                let stat: Vec<(f64, f64)> = times
                    .iter_mut()
                    .map(|t| {
                        t.sort_by(f64::total_cmp);
                        (t.iter().sum::<f64>() / t.len() as f64, t[t.len() / 2])
                    })
                    .collect();
                println!(
                    "RESULT rows {n} target {} nlist {} nprobe {} keep {} eps {} coarse {} recall {recall:.4} scanned {scanned:.0} rescored {rescored:.0} ivf_mean_us {:.1} ivf_p50_us {:.1} graph_ef {ef} graph_recall {graph_at:.4} graph_mean_us {:.1} graph_p50_us {:.1} cpu_ratio {:.2} p50_ratio {:.2}",
                    targets[g],
                    ivfs[a.ivf].nlist,
                    a.nprobe,
                    a.keep,
                    a.eps,
                    if a.exact { "float" } else { "1bit" },
                    stat[0].0,
                    stat[0].1,
                    stat[1].0,
                    stat[1].1,
                    stat[0].0 / stat[1].0,
                    stat[0].1 / stat[1].1,
                );
            }
        }
    }
}

fn main() {
    #[cfg(all(unix, target_arch = "x86_64"))]
    {
        assert!(is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma"));
        match std::env::args().nth(1).as_deref() {
            Some("truth") => x::truth(),
            Some("run") => x::run(),
            _ => panic!("truth or run"),
        }
    }
}
