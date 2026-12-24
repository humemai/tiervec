//! `conformance`: what every adapter must pass before it may be measured. Small, synthetic, self-contained (no data files): 32-d random
//! vectors of unequal length, for cosine and L2 where the adapter supports them. Each test prints RUN before it starts, so a crash shows where.
use crate::Args;
use crate::beside::Gate;
use crate::driver::metric_code;
use crate::ffi::{self, Adapter, Index};
use bakeoff_stream::Res;
use std::collections::HashSet;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

const DIM: usize = 32;
const NBASE: usize = 1500;
const NADD: usize = 500;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    /// roughly normal (sum of 4 uniforms), centred
    fn gauss(&mut self) -> f32 {
        (self.unit() + self.unit() + self.unit() + self.unit() - 2.0) * 1.7
    }
    fn vector(&mut self) -> Vec<f32> {
        let scale = 0.5 + 3.0 * self.unit(); // unequal lengths: cosine and L2 must differ
        (0..DIM).map(|_| self.gauss() * scale).collect()
    }
}

fn dist(a: &[f32], b: &[f32], cos: bool) -> f64 {
    let dot: f64 = a.iter().zip(b).map(|(x, y)| *x as f64 * *y as f64).sum();
    if cos {
        let na: f64 = a.iter().map(|x| (*x as f64).powi(2)).sum::<f64>().sqrt();
        let nb: f64 = b.iter().map(|x| (*x as f64).powi(2)).sum::<f64>().sqrt();
        1.0 - dot / (na * nb)
    } else {
        a.iter()
            .zip(b)
            .map(|(x, y)| ((*x - *y) as f64).powi(2))
            .sum()
    }
}
fn exact_top(rows: &[(u64, Vec<f32>)], q: &[f32], k: usize, cos: bool) -> Vec<u64> {
    let mut d: Vec<(f64, u64)> = rows.iter().map(|(id, v)| (dist(q, v, cos), *id)).collect();
    d.sort_by(|a, b| a.0.total_cmp(&b.0));
    d.iter().take(k).map(|x| x.1).collect()
}
/// Vectors that an adapter with "borrows_vectors" may keep are never freed: the test data is tiny, so every vector given to an adapter is leaked.
fn keep(v: &[f32]) -> &'static [f32] {
    Vec::leak(v.to_vec())
}
type Rows = Vec<(u64, Vec<f32>)>;
type Test = fn(&Run) -> T;

fn flat(rows: &[(u64, Vec<f32>)]) -> (Vec<u64>, Vec<f32>) {
    (
        rows.iter().map(|r| r.0).collect(),
        rows.iter().flat_map(|r| r.1.iter().copied()).collect(),
    )
}
fn overlap(a: &[u64], b: &[u64]) -> f64 {
    // each correct id counts once, however often the adapter returned it
    let mut seen = HashSet::new();
    a.iter()
        .filter(|x| b.contains(x) && seen.insert(**x))
        .count() as f64
        / b.len().max(1) as f64
}

struct Run<'a> {
    a: &'a Arc<Adapter>,
    metric: i32,
    cos: bool,
    work: &'a std::path::Path,
    threads: u32,
    params: String,
}
impl Run<'_> {
    fn open(&self) -> Result<Index, String> {
        self.a
            .open(DIM as u32, self.metric, &self.params, self.threads)
            .map_err(|e| format!("bk_open: {e}"))
    }
    fn max_effort(&self) -> f64 {
        *self.a.caps.effort_grid.last().unwrap()
    }
    fn min_effort(&self) -> f64 {
        self.a.caps.effort_grid[0]
    }
    /// base rows 1500 by build and 500 by add, ids that are not dense
    fn data(&self, seed: u64) -> (Rows, Rows, Vec<Vec<f32>>) {
        let mut r = Rng(seed);
        let base = (0..NBASE)
            .map(|i| (10_000 + i as u64 * 3, r.vector()))
            .collect();
        let more = (0..NADD)
            .map(|i| (900_000 + i as u64, r.vector()))
            .collect();
        let qs = (0..60).map(|_| r.vector()).collect();
        (base, more, qs)
    }
    fn filled(&self, seed: u64) -> Result<(Index, Rows, Vec<Vec<f32>>), String> {
        let (base, more, qs) = self.data(seed);
        let idx = self.open()?;
        let (ids, vs) = flat(&base);
        idx.build(&ids, keep(&vs))
            .map_err(|e| format!("bk_build: {e}"))?;
        for (id, v) in &more {
            idx.add(*id, keep(v))
                .map_err(|e| format!("bk_add {id}: {e}"))?;
        }
        let mut all = base;
        all.extend(more);
        Ok((idx, all, qs))
    }
    fn settle(&self, idx: &Index) -> T {
        if self.a.caps.maintain {
            for _ in 0..2000 {
                match idx.maintain(50_000) {
                    Ok(true) => {}
                    Ok(false) => break,
                    Err(e) => return Err(format!("bk_maintain: {e}")),
                }
            }
        }
        Ok(())
    }
}

type T = Result<(), String>;

fn t_recall(r: &Run) -> T {
    let (idx, all, qs) = r.filled(1)?;
    r.settle(&idx)?;
    let mut sum = 0.0;
    for q in &qs {
        let (ids, d) = idx
            .search(q, 10, r.max_effort())
            .map_err(|e| format!("search: {e}"))?;
        if ids.len() != 10 {
            return Err(format!(
                "returned {} of 10 rows from {} live rows",
                ids.len(),
                all.len()
            ));
        }
        if d.windows(2).any(|w| w[0] > w[1] + 1e-6) {
            return Err(format!("distances are not ascending: {d:?}"));
        }
        if ids.iter().collect::<HashSet<_>>().len() != ids.len() {
            return Err("an id is returned twice".into());
        }
        sum += overlap(&ids, &exact_top(&all, q, 10, r.cos));
    }
    let rec = sum / qs.len() as f64;
    if rec < 0.95 {
        return Err(format!(
            "recall@10 {rec:.3} against exact search at the highest effort, at least 0.95 is required"
        ));
    }
    // a stored vector finds itself first
    let mut hit = 0;
    for (id, v) in all.iter().step_by(25) {
        if idx
            .search(v, 1, r.max_effort())
            .map_err(|e| e.to_string())?
            .0
            .first()
            == Some(id)
        {
            hit += 1;
        }
    }
    let tried = all.iter().step_by(25).count();
    if (hit as f64) < 0.95 * tried as f64 {
        return Err(format!(
            "a stored vector found itself first {hit} of {tried} times"
        ));
    }
    println!("     recall@10 {rec:.3} at effort {}", r.max_effort());
    Ok(())
}

fn t_removed(r: &Run) -> T {
    let (idx, all, qs) = r.filled(2)?;
    let removed: Vec<u64> = all.iter().step_by(4).map(|x| x.0).collect();
    for id in &removed {
        idx.remove(*id)
            .map_err(|e| format!("bk_remove {id}: {e}"))?;
    }
    let gone: HashSet<u64> = removed.iter().copied().collect();
    let live: Vec<(u64, Vec<f32>)> = all
        .iter()
        .filter(|x| !gone.contains(&x.0))
        .cloned()
        .collect();
    // before and after maintenance, at the lowest and the highest effort, and with the removed rows' own vectors as queries
    for round in 0..2 {
        for e in [r.min_effort(), r.max_effort()] {
            let probes = qs
                .iter()
                .cloned()
                .chain(all.iter().step_by(4).take(60).map(|x| x.1.clone()));
            for q in probes {
                let (ids, _) = idx.search(&q, 10, e).map_err(|x| format!("search: {x}"))?;
                if ids.iter().collect::<HashSet<_>>().len() != ids.len() {
                    return Err(format!(
                        "an id was returned twice after removals (effort {e})"
                    ));
                }
                if let Some(bad) = ids.iter().find(|i| gone.contains(i)) {
                    return Err(format!(
                        "removed id {bad} was returned (effort {e}, maintenance round {round})"
                    ));
                }
            }
        }
        r.settle(&idx)?;
    }
    let mut sum = 0.0;
    for q in &qs {
        sum += overlap(
            &idx.search(q, 10, r.max_effort())
                .map_err(|e| e.to_string())?
                .0,
            &exact_top(&live, q, 10, r.cos),
        );
    }
    if sum / (qs.len() as f64) < 0.9 {
        return Err(format!(
            "recall@10 after 25 percent deletes is {:.3}",
            sum / qs.len() as f64
        ));
    }
    match idx.remove(removed[0]) {
        Err(e) if e.code == ffi::E_NOT_FOUND => {}
        other => {
            return Err(format!(
                "remove of a removed id: expected BK_E_NOT_FOUND, got {other:?}"
            ));
        }
    }
    // an id that was removed can be added again, with another vector
    let mut g = Rng(77);
    let v = g.vector();
    idx.add(removed[1], keep(&v))
        .map_err(|e| format!("re-add of a removed id: {e}"))?;
    if idx
        .search(&v, 1, r.max_effort())
        .map_err(|e| e.to_string())?
        .0
        .first()
        != Some(&removed[1])
    {
        return Err("a re-added id was not found by its new vector".into());
    }
    Ok(())
}

fn t_add_visible(r: &Run) -> T {
    let (idx, _, _) = r.filled(3)?;
    let mut g = Rng(99);
    for i in 0..40u64 {
        let v = g.vector();
        let id = 5_000_000 + i;
        idx.add(id, keep(&v)).map_err(|e| format!("bk_add: {e}"))?;
        let (ids, _) = idx
            .search(&v, 5, r.max_effort())
            .map_err(|e| e.to_string())?;
        if ids.first() != Some(&id) {
            return Err(format!(
                "row {id} was not the nearest to its own vector right after its add: {ids:?}"
            ));
        }
    }
    Ok(())
}

fn t_update(r: &Run) -> T {
    let (idx, all, _) = r.filled(4)?;
    let mut g = Rng(5);
    for (id, old) in all.iter().step_by(37).take(30) {
        let newv = g.vector();
        if r.a.caps.native_update {
            idx.update(*id, keep(&newv))
                .map_err(|e| format!("bk_update: {e}"))?;
        } else {
            match idx.update(*id, keep(&newv)) {
                Err(e) if e.code == ffi::E_UNSUPPORTED => {}
                other => {
                    return Err(format!(
                        "native_update is false: bk_update must return BK_E_UNSUPPORTED, got {other:?}"
                    ));
                }
            }
            idx.remove(*id).map_err(|e| e.to_string())?;
            idx.add(*id, keep(&newv)).map_err(|e| e.to_string())?;
        }
        let first = idx
            .search(&newv, 1, r.max_effort())
            .map_err(|e| e.to_string())?
            .0;
        if first.first() != Some(id) {
            return Err(format!("id {id} is not found by its new vector: {first:?}"));
        }
        let at_old = idx
            .search(old, 5, r.max_effort())
            .map_err(|e| e.to_string())?
            .0;
        if at_old.contains(id) {
            return Err(format!(
                "id {id} is still found by its old vector: {at_old:?}"
            ));
        }
    }
    if r.a.caps.native_update {
        match idx.update(42, keep(&all[0].1)) {
            Err(e) if e.code == ffi::E_NOT_FOUND => {}
            other => {
                return Err(format!(
                    "bk_update of an unknown id: expected BK_E_NOT_FOUND, got {other:?}"
                ));
            }
        }
    }
    Ok(())
}

fn t_save_load(r: &Run) -> T {
    if !r.a.caps.persist {
        println!("     skipped: persist is false");
        return Ok(());
    }
    let (idx, all, qs) = r.filled(6)?;
    let removed: HashSet<u64> = all.iter().step_by(9).map(|x| x.0).collect();
    for id in &removed {
        idx.remove(*id).map_err(|e| e.to_string())?;
    }
    r.settle(&idx)?;
    let p = r
        .work
        .join(format!("conf-save-{}", if r.cos { "cos" } else { "l2" }));
    let _ = std::fs::remove_dir_all(&p);
    let _ = std::fs::remove_file(&p);
    let before: Vec<Vec<u64>> = qs
        .iter()
        .map(|q| idx.search(q, 10, r.max_effort()).map(|x| x.0))
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    idx.save(p.to_str().unwrap())
        .map_err(|e| format!("bk_save: {e}"))?;
    let bytes = crate::memstat::size_under(&p);
    if bytes == 0 {
        return Err("bk_save wrote nothing at the path".into());
    }
    if idx.save(p.to_str().unwrap()).is_ok() {
        return Err("bk_save to a path that exists already returned BK_OK".into());
    }
    // the handle still answers after a save
    if idx
        .search(&qs[0], 10, r.max_effort())
        .map_err(|e| format!("search after save: {e}"))?
        .0
        != before[0]
    {
        return Err("a search after bk_save answers differently".into());
    }
    drop(idx); // a library may keep the path locked until its handle is closed
    // a saved index is not loaded under another dimension or metric
    for (what, d, m) in [
        ("dimension", DIM as u32 + 1, r.metric),
        ("metric", DIM as u32, 1 - r.metric),
    ] {
        match r
            .a
            .load_index(p.to_str().unwrap(), d, m, &r.params, r.threads)
        {
            Err(e) if e.code == ffi::E_ARG => {}
            Err(e) => {
                return Err(format!(
                    "bk_load with another {what}: expected BK_E_ARG, got {e}"
                ));
            }
            Ok(_) => return Err(format!("bk_load with another {what} succeeded")),
        }
    }
    let back =
        r.a.load_index(
            p.to_str().unwrap(),
            DIM as u32,
            r.metric,
            &r.params,
            r.threads,
        )
        .map_err(|e| format!("bk_load: {e}"))?;
    let mut sum = 0.0;
    for (q, a) in qs.iter().zip(&before) {
        let b = back
            .search(q, 10, r.max_effort())
            .map_err(|e| format!("search after load: {e}"))?
            .0;
        if let Some(bad) = b.iter().find(|i| removed.contains(i)) {
            return Err(format!("removed id {bad} came back after save and load"));
        }
        sum += overlap(&b, a);
    }
    if sum / (qs.len() as f64) < 0.95 {
        return Err(format!(
            "after load the top 10 agrees with the saved index for {:.3} only",
            sum / qs.len() as f64
        ));
    }
    // ids that were live stay live: a second add of one is refused
    let live_id = all.iter().find(|x| !removed.contains(&x.0)).unwrap();
    if !matches!(back.add(live_id.0, keep(&live_id.1)), Err(e) if e.code == ffi::E_EXISTS) {
        return Err(
            "after load a live id can be added again (the set of live ids was lost)".into(),
        );
    }
    // a loaded index takes writes
    let v = Rng(8).vector();
    back.add(7_000_000, keep(&v))
        .map_err(|e| format!("add after load: {e}"))?;
    if back
        .search(&v, 1, r.max_effort())
        .map_err(|e| e.to_string())?
        .0
        .first()
        != Some(&7_000_000)
    {
        return Err("a row added after load was not found".into());
    }
    match r.a.load_index(
        r.work.join("does-not-exist").to_str().unwrap(),
        DIM as u32,
        r.metric,
        &r.params,
        r.threads,
    ) {
        Err(e) if e.code != ffi::OK => {}
        Ok(_) => return Err("bk_load of a missing path succeeded".into()),
        _ => {}
    }
    let _ = std::fs::remove_dir_all(&p);
    let _ = std::fs::remove_file(&p);
    println!(
        "     {bytes} bytes on disk for {} rows",
        all.len() - removed.len()
    );
    Ok(())
}

fn t_errors(r: &Run) -> T {
    let a = r.a;
    let good = Rng(11).vector();
    let idx = r.open()?;
    // build and add before any rows
    let mut v2 = Rng(12).vector();
    let mut bad = vec![
        ("NaN component", {
            let mut v = good.clone();
            v[3] = f32::NAN;
            v
        }),
        ("infinite component", {
            v2[0] = f32::INFINITY;
            v2.clone()
        }),
    ];
    if r.cos {
        bad.push(("zero vector under cosine", vec![0.0; DIM]));
    }
    for (what, v) in &bad {
        match idx.add(77, keep(v)) {
            Err(e) if e.code == ffi::E_ARG => {}
            other => {
                return Err(format!(
                    "add with a {what}: expected BK_E_ARG, got {other:?}"
                ));
            }
        }
    }
    // search with bad input
    let mut nan_q = good.clone();
    nan_q[0] = f32::NAN;
    if !matches!(idx.search(&nan_q, 5, r.max_effort()), Err(e) if e.code == ffi::E_ARG) {
        return Err("search with a NaN query is not BK_E_ARG".into());
    }
    if !matches!(idx.search(&good, 0, r.max_effort()), Err(e) if e.code == ffi::E_ARG) {
        return Err("search with k = 0 is not BK_E_ARG".into());
    }
    if !matches!(idx.search(&good, 5, f64::NAN), Err(e) if e.code == ffi::E_ARG) {
        return Err("search with a NaN effort is not BK_E_ARG".into());
    }
    // empty index
    let (ids, _) = idx
        .search(&good, 5, r.max_effort())
        .map_err(|e| format!("search of an empty index: {e}"))?;
    if !ids.is_empty() {
        return Err("search of an empty index returned rows".into());
    }
    if !matches!(idx.remove(5), Err(e) if e.code == ffi::E_NOT_FOUND) {
        return Err("remove of an unknown id is not BK_E_NOT_FOUND".into());
    }
    if a.caps.add_before_build {
        idx.add(1, keep(&good)).map_err(|e| e.to_string())?;
    } else {
        if !matches!(idx.add(1, keep(&good)), Err(e) if e.code == ffi::E_STATE) {
            return Err(
                "add_before_build is false: bk_add before any bk_build must return BK_E_STATE"
                    .into(),
            );
        }
        idx.build(&[1], keep(&good))
            .map_err(|e| format!("bk_build of one row: {e}"))?;
    }
    if !matches!(idx.add(1, keep(&good)), Err(e) if e.code == ffi::E_EXISTS) {
        return Err("add of a live id is not BK_E_EXISTS".into());
    }
    if idx
        .search(&good, 5, r.max_effort())
        .map_err(|e| e.to_string())?
        .0
        != vec![1]
    {
        return Err("a failed add changed the index".into());
    }
    // build on a non-empty index
    if !matches!(idx.build(&[9], keep(&good)), Err(e) if e.code == ffi::E_STATE) {
        return Err("bk_build on a non-empty index is not BK_E_STATE".into());
    }
    // k larger than the live rows
    let (ids, _) = idx
        .search(&good, 50, r.max_effort())
        .map_err(|e| e.to_string())?;
    if ids != vec![1] {
        return Err(format!("k = 50 over one row returned {ids:?}"));
    }
    // C-level misuse: NULL pointers and handles must not crash
    let f = &a.f;
    let mut n = 0u32;
    let (mut oi, mut od) = ([0u64; 4], [0f32; 4]);
    unsafe {
        let h = idx.raw();
        let checks: Vec<(&str, i32)> = vec![
            ("add(NULL vector)", (f.add)(h, 5, std::ptr::null())),
            ("update(NULL vector)", (f.update)(h, 1, std::ptr::null())),
            (
                "build(NULL ids, n=1)",
                (f.build)(h, 1, std::ptr::null(), good.as_ptr()),
            ),
            (
                "search(NULL query)",
                (f.search)(
                    h,
                    std::ptr::null(),
                    4,
                    r.max_effort(),
                    oi.as_mut_ptr(),
                    od.as_mut_ptr(),
                    &mut n,
                ),
            ),
            (
                "search(NULL out_ids)",
                (f.search)(
                    h,
                    good.as_ptr(),
                    4,
                    r.max_effort(),
                    std::ptr::null_mut(),
                    od.as_mut_ptr(),
                    &mut n,
                ),
            ),
            (
                "search(NULL out_n)",
                (f.search)(
                    h,
                    good.as_ptr(),
                    4,
                    r.max_effort(),
                    oi.as_mut_ptr(),
                    od.as_mut_ptr(),
                    std::ptr::null_mut(),
                ),
            ),
            (
                "add(NULL handle)",
                (f.add)(std::ptr::null_mut(), 5, good.as_ptr()),
            ),
            ("remove(NULL handle)", (f.remove)(std::ptr::null_mut(), 5)),
            (
                "search(NULL handle)",
                (f.search)(
                    std::ptr::null_mut(),
                    good.as_ptr(),
                    4,
                    1.0,
                    oi.as_mut_ptr(),
                    od.as_mut_ptr(),
                    &mut n,
                ),
            ),
            ("save(NULL path)", (f.save)(h, std::ptr::null())),
        ];
        for (what, rc) in checks {
            if rc == ffi::OK {
                return Err(format!("{what} returned BK_OK"));
            }
            if rc == ffi::E_UNSUPPORTED && what.starts_with("save") && !a.caps.persist {
                continue;
            }
            if rc >= 0 {
                return Err(format!("{what} returned {rc}, not an error code"));
            }
        }
        // the handle still works after all of that
        let (ids, _) = idx
            .search(&good, 1, r.max_effort())
            .map_err(|e| format!("the handle is unusable after bad calls: {e}"))?;
        if ids != vec![1] {
            return Err("bad calls changed the index".into());
        }
        let json_bad = std::ffi::CString::new("{not json").unwrap();
        let (m, th) = (r.metric, r.threads);
        type OpenCall<'a> = Box<dyn Fn(*mut *mut std::ffi::c_void) -> i32 + 'a>;
        let calls: Vec<(&str, OpenCall)> = vec![
            (
                "open(dim 0)",
                Box::new(|o| (f.open)(0, m, c"{}".as_ptr(), th, o)),
            ),
            (
                "open(unknown metric 9)",
                Box::new(|o| (f.open)(DIM as u32, 9, c"{}".as_ptr(), th, o)),
            ),
            (
                "open(broken JSON)",
                Box::new(|o| (f.open)(DIM as u32, m, json_bad.as_ptr(), th, o)),
            ),
        ];
        // each call is made and checked on its own, with its own out pointer
        for (what, call) in calls {
            let mut h2: *mut std::ffi::c_void = std::ptr::null_mut();
            let rc = call(&mut h2);
            if rc != ffi::E_ARG {
                return Err(format!("{what}: expected BK_E_ARG, got {rc}"));
            }
            if !h2.is_null() {
                return Err(format!("{what} wrote a handle"));
            }
        }
        let rc = (f.open)(DIM as u32, m, c"{}".as_ptr(), th, std::ptr::null_mut());
        if rc != ffi::E_ARG {
            return Err(format!("open(NULL out): expected BK_E_ARG, got {rc}"));
        }
        (f.close)(std::ptr::null_mut()); // a no-op
    }
    // a too small stats buffer is an error and says how much is needed
    let mut tiny = [0 as std::ffi::c_char; 2];
    let mut need = 0usize;
    // SAFETY: a 2-byte buffer is passed with capacity 2
    let rc = unsafe { (f.stats)(idx.raw(), tiny.as_mut_ptr(), 2, &mut need) };
    if rc != ffi::E_ARG || need < 3 {
        return Err(format!(
            "stats with a 2-byte buffer: expected BK_E_ARG and a size, got {rc} and {need}"
        ));
    }
    let s = idx.stats().map_err(|e| e.to_string())?;
    serde_json::from_str::<serde_json::Value>(&s)
        .map_err(|e| format!("stats is not JSON ({e}): {s}"))?;
    Ok(())
}

fn t_two_instances(r: &Run) -> T {
    // two handles at once, each used from its own thread, with different rows; neither may see the other's ids
    let (one, all1, qs1) = r.filled(21)?;
    let two = r.open()?;
    let mut g = Rng(22);
    let rows2: Vec<(u64, Vec<f32>)> = (0..800).map(|i| (3_000_000 + i, g.vector())).collect();
    let (ids2, vs2) = flat(&rows2);
    two.build(&ids2, keep(&vs2)).map_err(|e| e.to_string())?;
    let ids1: HashSet<u64> = all1.iter().map(|x| x.0).collect();
    let e = r.max_effort();
    let res: Result<(), String> = std::thread::scope(|s| {
        let t1 = s.spawn(|| -> T {
            for _ in 0..5 {
                for q in &qs1 {
                    let (ids, _) = one.search(q, 10, e).map_err(|x| x.to_string())?;
                    if let Some(b) = ids.iter().find(|i| !ids1.contains(i)) {
                        return Err(format!(
                            "instance one returned {b}, which only instance two holds"
                        ));
                    }
                }
            }
            Ok(())
        });
        let t2 = s.spawn(|| -> T {
            for i in 0..200u64 {
                let v = Rng(1000 + i).vector();
                two.add(4_000_000 + i, keep(&v))
                    .map_err(|x| x.to_string())?;
                let (ids, _) = two.search(&v, 5, e).map_err(|x| x.to_string())?;
                if ids.first() != Some(&(4_000_000 + i)) {
                    return Err("instance two did not find a row right after its add".into());
                }
                if let Some(b) = ids.iter().find(|i| ids1.contains(i)) {
                    return Err(format!(
                        "instance two returned {b}, which only instance one holds"
                    ));
                }
            }
            Ok(())
        });
        t1.join().map_err(|_| "thread one panicked".to_string())??;
        t2.join().map_err(|_| "thread two panicked".to_string())??;
        Ok(())
    });
    res?;
    drop(two); // closing one leaves the other working
    let (ids, _) = one
        .search(&qs1[0], 10, e)
        .map_err(|x| format!("after closing the other instance: {x}"))?;
    if ids.len() != 10 {
        return Err("instance one lost rows when instance two closed".into());
    }
    Ok(())
}

/// The optional filtered search (bakeoff.h): only the asked owner's live rows, and every write seen by the next search.
fn t_filtered(r: &Run) -> T {
    if r.a.tagged.is_none() {
        println!("     skipped: the adapter has no filtered search");
        return Ok(());
    }
    // tags 1 to 3 have about a third of the rows each, tag 4 has three rows, tag 7 none
    const RARE: u32 = 4;
    let (base, more, qs) = r.data(41);
    let idx = r.open()?;
    let e = r.max_effort();
    let mut tag_of: std::collections::HashMap<u64, u32> = Default::default();
    let mut tags = Vec::new();
    for (i, (id, _)) in base.iter().enumerate() {
        let tag = if i % 500 == 7 { RARE } else { 1 + i as u32 % 3 };
        tags.push(tag);
        tag_of.insert(*id, tag);
    }
    let (ids, vs) = flat(&base);
    idx.build_tagged(&ids, keep(&vs), &tags)
        .map_err(|x| format!("bk_build_tagged: {x}"))?;
    let mut rows: std::collections::BTreeMap<u64, Vec<f32>> = base.iter().cloned().collect();
    for (i, (id, v)) in more.iter().enumerate() {
        let tag = 1 + i as u32 % 3;
        idx.add_tagged(*id, keep(v), tag)
            .map_err(|x| format!("bk_add_tagged: {x}"))?;
        tag_of.insert(*id, tag);
        rows.insert(*id, v.clone());
    }
    r.settle(&idx)?;
    let search = |q: &[f32], k: usize, tag: u32| {
        idx.search_filtered(q, k, e, tag)
            .map_err(|x| format!("bk_search_filtered: {x}"))
    };
    // every returned row is live, of the asked owner, and there once
    let check = |found: &[u64],
                 tag: u32,
                 rows: &std::collections::BTreeMap<u64, Vec<f32>>,
                 tag_of: &std::collections::HashMap<u64, u32>|
     -> T {
        let mut seen = HashSet::new();
        for id in found {
            if !seen.insert(*id) {
                return Err(format!("a filtered search returned id {id} twice"));
            }
            if !rows.contains_key(id) {
                return Err(format!(
                    "a filtered search returned id {id}, which is not live"
                ));
            }
            if tag_of[id] != tag {
                return Err(format!(
                    "a filtered search for owner {tag} returned id {id} of owner {}",
                    tag_of[id]
                ));
            }
        }
        Ok(())
    };
    let of = |tag: u32,
              rows: &std::collections::BTreeMap<u64, Vec<f32>>,
              tag_of: &std::collections::HashMap<u64, u32>| {
        rows.iter()
            .filter(|(id, _)| tag_of[id] == tag)
            .map(|(id, v)| (*id, v.clone()))
            .collect::<Rows>()
    };
    for tag in 1..=RARE {
        let mine = of(tag, &rows, &tag_of);
        let mut hit = 0.0;
        for q in qs.iter().take(20) {
            let found = search(q, 10, tag)?;
            check(&found, tag, &rows, &tag_of)?;
            hit += overlap(&found, &exact_top(&mine, q, 10, r.cos));
        }
        // the three rows of the rare owner must all be found: a filter is no use if it loses a small user
        let need = if tag == RARE { 0.99 } else { 0.90 };
        if hit / 20.0 < need {
            return Err(format!(
                "filtered recall@10 {:.3} for an owner with {} rows",
                hit / 20.0,
                mine.len()
            ));
        }
    }
    if !search(&qs[0], 10, 7)?.is_empty() {
        return Err("a search for an owner without rows returned rows".into());
    }
    // unfiltered searches still see every row
    let all: Rows = rows.iter().map(|(a, b)| (*a, b.clone())).collect();
    let mut hit = 0.0;
    for q in qs.iter().take(20) {
        let (found, _) = idx.search(q, 10, e).map_err(|x| format!("search: {x}"))?;
        hit += overlap(&found, &exact_top(&all, q, 10, r.cos));
    }
    if hit / 20.0 < 0.90 {
        return Err(format!(
            "unfiltered recall@10 {:.3} on a tagged index",
            hit / 20.0
        ));
    }
    // writes: a removed row stays away, an update keeps the owner, a new row is found by its owner only
    let mut g = Rng(42);
    for (n, id) in ids.iter().enumerate().take(60) {
        let (id, tag) = (*id, tag_of[id]);
        let old = rows[&id].clone();
        match n % 3 {
            0 => {
                idx.remove(id).map_err(|x| x.to_string())?;
                rows.remove(&id);
                let found = search(&old, 10, tag)?;
                check(&found, tag, &rows, &tag_of)?;
            }
            1 => {
                let v = g.vector();
                if r.a.caps.native_update {
                    idx.update(id, keep(&v)).map_err(|x| x.to_string())?;
                } else {
                    idx.remove(id).map_err(|x| x.to_string())?;
                    idx.add_tagged(id, keep(&v), tag)
                        .map_err(|x| x.to_string())?;
                }
                rows.insert(id, v.clone());
                let found = search(&v, 10, tag)?;
                check(&found, tag, &rows, &tag_of)?;
                if !found.contains(&id) {
                    return Err(format!(
                        "row {id} is not found by its owner after its update"
                    ));
                }
            }
            _ => {
                // the id goes to another owner
                let other = 1 + tag % 3;
                let v = g.vector();
                idx.remove(id).map_err(|x| x.to_string())?;
                idx.add_tagged(id, keep(&v), other)
                    .map_err(|x| x.to_string())?;
                tag_of.insert(id, other);
                rows.insert(id, v.clone());
                let found = search(&v, 10, other)?;
                check(&found, other, &rows, &tag_of)?;
                if !found.contains(&id) {
                    return Err(format!(
                        "row {id}, added again for another owner, is not found by that owner"
                    ));
                }
                check(&search(&v, 10, tag)?, tag, &rows, &tag_of)?;
            }
        }
    }
    // a row added without a tag belongs to owner 0
    let v = g.vector();
    idx.add(5, keep(&v)).map_err(|x| x.to_string())?;
    rows.insert(5, v.clone());
    tag_of.insert(5, 0);
    let found = search(&v, 10, 0)?;
    check(&found, 0, &rows, &tag_of)?;
    if found != [5] {
        return Err(format!(
            "owner 0 has one row, id 5; the search returned {found:?}"
        ));
    }
    Ok(())
}

/// Four threads search at once, with no write beside them: each gets the answers that one thread alone got. Only for an adapter that says
/// its searches may run beside each other.
fn t_parallel(r: &Run) -> T {
    let caps = &r.a.caps;
    if !(caps.search_beside_write || caps.search_beside_search) {
        println!("     skipped: the adapter does not say that searches may run beside each other");
        return Ok(());
    }
    let (idx, _, qs) = r.filled(31)?;
    let e = r.max_effort();
    let ask = |q: &[f32]| {
        idx.search(q, 10, e)
            .map(|f| f.0)
            .map_err(|x| format!("a search: {x}"))
    };
    let alone = qs.iter().map(|q| ask(q)).collect::<Result<Vec<_>, _>>()?;
    std::thread::scope(|s| {
        let running: Vec<_> = (0..4)
            .map(|t| {
                let (qs, alone, ask) = (&qs, &alone, &ask);
                s.spawn(move || -> T {
                    for i in 0..50 * qs.len() {
                        let at = (i + t * 7) % qs.len();
                        if ask(&qs[at])? != alone[at] {
                            return Err(format!(
                                "query {at} got another answer beside other searches"
                            ));
                        }
                    }
                    Ok(())
                })
            })
            .collect();
        running.into_iter().try_for_each(|h| {
            h.join()
                .map_err(|_| "a searching thread panicked".to_string())?
        })
    })
}

/// One thread writes while another searches, under the lock that `beside` would hold (none for an adapter that claims
/// "search_beside_write"). Where there is that lock, the searcher waits a moment after it gave it up, so that the writer gets it. A row must be
/// found by a search that starts after its add returned, and a row must not come back to a search that starts after its delete returned. The searcher
/// asks for the deleted rows' own vectors, so a row that lingers is the nearest hit.
fn t_beside(r: &Run) -> T {
    const WRITES: usize = 400;
    let (idx, all, qs) = r.filled(31)?;
    let gate = Gate::new(&r.a.caps);
    let e = r.max_effort();
    let gone: Mutex<Vec<(u64, &[f32])>> = Mutex::new(Vec::new());
    let done = AtomicBool::new(false);
    let mut g = Rng(32);
    let new: Vec<(u64, &'static [f32])> = (0..WRITES)
        .map(|i| (2_000_000 + i as u64, keep(&g.vector())))
        .collect();
    std::thread::scope(|s| {
        let searcher = s.spawn(|| -> T {
            let mut i = 0usize;
            while !done.load(SeqCst) {
                // what is deleted before this search starts
                let (n_gone, q) = {
                    let gone = gone.lock().unwrap();
                    let n = gone.len();
                    let q = match n {
                        0 => qs[i % qs.len()].clone(),
                        _ if i.is_multiple_of(2) => gone[n - 1 - (i / 2) % n.min(8)].1.to_vec(),
                        _ => qs[i % qs.len()].clone(),
                    };
                    (n, q)
                };
                let found = {
                    let _g = gate.search();
                    idx.search(&q, 10, e)
                        .map_err(|x| format!("a search beside writes: {x}"))?
                };
                let gone = gone.lock().unwrap();
                if let Some(id) = found
                    .0
                    .iter()
                    .find(|id| gone[..n_gone].iter().any(|g| g.0 == **id))
                {
                    return Err(format!(
                        "a search that started after the delete of {id} returned it"
                    ));
                }
                drop(gone);
                i += 1;
                if gate.gated {
                    // no lock is held here; they are not fair: a searcher that asks again at once gets one before the waiting writer has woken up
                    std::thread::sleep(std::time::Duration::from_micros(200));
                }
            }
            Ok(())
        });
        let mut writes = || -> T {
            for (i, (id, v)) in new.iter().enumerate() {
                {
                    let _g = gate.write();
                    idx.add(*id, v).map_err(|x| x.to_string())?;
                }
                let found = gate.probe(|| idx.search(v, 10, e).map_err(|x| x.to_string()))?;
                if !found.0.contains(id) {
                    return Err(format!(
                        "row {id} was not found by a search that started after its add returned"
                    ));
                }
                if r.a.caps.native_update {
                    // another row than the ones that are removed; its new vector is what a later search must find it by
                    let id = all[i * 3 + 1].0;
                    let nv = keep(&g.vector());
                    {
                        let _g = gate.write();
                        idx.update(id, nv).map_err(|x| x.to_string())?;
                    }
                    let found = gate.probe(|| idx.search(nv, 10, e).map_err(|x| x.to_string()))?;
                    if !found.0.contains(&id) {
                        return Err(format!(
                            "row {id} was not found by its new vector by a search that started after its update returned"
                        ));
                    }
                }
                let (old, ov) = &all[i * 3];
                {
                    let _g = gate.write();
                    idx.remove(*old).map_err(|x| x.to_string())?;
                }
                gone.lock().unwrap().push((*old, ov.as_slice()));
                if r.a.caps.maintain {
                    let _g = (!r.a.caps.maintain_concurrent).then(|| gate.write());
                    idx.maintain(2_000).map_err(|x| x.to_string())?;
                }
                std::thread::sleep(std::time::Duration::from_micros(500));
            }
            Ok(())
        };
        let w = writes();
        done.store(true, SeqCst);
        let s = searcher
            .join()
            .map_err(|_| "the searching thread panicked".to_string())?;
        w.and(s)
    })
}

pub fn conformance_cmd(a: &Args) -> Res<()> {
    let adapter = Adapter::load(&a.req("adapter"))?;
    let work = std::path::PathBuf::from(a.req("work"));
    std::fs::create_dir_all(&work)?;
    let threads: u32 = a.num("threads", Some(2));
    let params = a.get("params").unwrap_or_else(|| "{}".into());
    // `--only <text>`: the tests whose name holds the text
    let only = a.get("only").unwrap_or_default();
    println!(
        "CONFORMANCE adapter {} ({})",
        adapter.caps.name, adapter.path
    );
    println!("capabilities: {}", adapter.caps.raw);
    let (mut pass, mut fail) = (0, 0);
    for m in adapter.caps.metrics.clone() {
        let (code, _) = metric_code(if m == "l2" { "l2" } else { "cos" })?;
        let run = Run {
            a: &adapter,
            metric: code,
            cos: m == "cosine",
            work: &work,
            threads,
            params: params.clone(),
        };
        let tests: [(&str, Test); 10] = [
            ("results against exact search", t_recall),
            ("removed ids are never returned", t_removed),
            ("a new row is found right after its add", t_add_visible),
            (
                "an updated row is found by its new vector and not by its old one",
                t_update,
            ),
            ("save and load", t_save_load),
            ("errors instead of crashes on wrong input", t_errors),
            ("two instances at once", t_two_instances),
            ("searches beside writes", t_beside),
            ("searches beside each other", t_parallel),
            ("filtered search", t_filtered),
        ];
        for (name, f) in tests.into_iter().filter(|t| t.0.contains(&only)) {
            println!("RUN  [{m}] {name}");
            std::io::stdout().flush().ok();
            match f(&run) {
                Ok(()) => {
                    pass += 1;
                    println!("PASS [{m}] {name}");
                }
                Err(e) => {
                    fail += 1;
                    println!("FAIL [{m}] {name}: {e}");
                }
            }
        }
    }
    println!(
        "CONFORMANCE {}: {pass} passed, {fail} failed",
        adapter.caps.name
    );
    if pass + fail == 0 {
        return Err(format!("--only {only}: no test has that in its name").into());
    }
    if fail > 0 {
        return Err(format!("{fail} conformance test(s) failed").into());
    }
    Ok(())
}
