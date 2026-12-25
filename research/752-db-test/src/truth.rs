//! `gen`: the exact answers, computed before a run so that the measured process never holds the pool: the checkpoints of the stream (the
//! files of the bake-off), the filtered ones (write mix), and those of the tuning queries over the initial rows.
use crate::Args;
use bakeoff_stream::Res;
use bakeoff_stream::aging::{Aging, AgingSpec, ROWS_PER_CLUSTER, build_pool, write_truth_aging};
use bakeoff_stream::data::{Bin, TruthSpec, Workload, exact, read_queries, write_truth};
use bakeoff_stream::filter::{
    FilterSpec, SIZES, Spread, exact_filtered, read_truth_filter, write_truth_filter,
};
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;

/// The sizes of user that the filtered searches ask for: about 1, 10 and 50 percent of the rows (indexes into `filter::SIZES`).
pub const FILTER_SIZES: [usize; 3] = [1, 2, 3];
pub fn share(z: usize) -> f64 {
    SIZES[z].0 as f64 / 1000.0
}

pub fn aging_spec(a: &Args) -> Res<AgingSpec> {
    Ok(AgingSpec {
        n: a.num("n", 0)?,
        ops: a.num("ops", 0)?,
        settle_ops: a.num("settle-ops", 18_000)?,
        seed: a.num("seed", 1)?,
    })
}

pub fn filter_spec<'a>(
    pool: &'a str,
    queries: &'a str,
    a: &Args,
    mix: &'a str,
    l2: bool,
) -> Res<FilterSpec<'a>> {
    Ok(FilterSpec {
        pool,
        queries,
        n: a.num("n", 0)?,
        ops: a.num("ops", 0)?,
        seed: a.num("seed", 1)?,
        mix,
        l2,
        spread: Spread::Random,
    })
}

pub fn gen_cmd(a: &Args) -> Res<()> {
    let (pool, queries, mix) = (a.req("pool")?, a.req("queries")?, a.req("mix")?);
    let l2 = a.get("metric").as_deref() == Some("l2");
    let dir = a.req("truth-dir")?;
    std::fs::create_dir_all(&dir)?;
    let (n, ops, seed): (usize, usize, u64) = (a.num("n", 0)?, a.num("ops", 0)?, a.num("seed", 1)?);
    let tune_n: usize = a.num("tune-queries", 200)?;
    let bin = Bin::open(&pool)?;
    let all = read_queries(&queries, 5000)?;
    let tune = &all[all.len() - tune_n..];
    let path = |f: &str| Path::new(&dir).join(f).to_string_lossy().into_owned();
    let initial: HashMap<u32, usize>;
    let mut filtered_tune = Vec::new();
    if mix == "aging" {
        let spec = aging_spec(a)?;
        write_truth_aging(&pool, &queries, spec, l2, &path("truth.bin"))?;
        initial = Aging::new(spec, Aging::layout(spec).ordered)
            .initial()
            .into_iter()
            .collect();
    } else {
        write_truth(
            &TruthSpec {
                pool: &pool,
                queries: &queries,
                n,
                ops,
                seed,
                mix: &mix,
                l2,
            },
            &path("truth.bin"),
        )?;
        let spec = filter_spec(&pool, &queries, a, &mix, l2)?;
        write_truth_filter(&spec, &path("filter.bin"))?;
        let (tags, _) = read_truth_filter(&path("filter.bin"), &spec)?;
        initial = Workload::new(seed, n, 5000, &mix)
            .initial()
            .into_iter()
            .collect();
        let by_size = exact_filtered(&bin, tune, &initial, &tags, l2);
        filtered_tune = FILTER_SIZES.iter().map(|z| by_size[*z].clone()).collect();
    }
    let j = json!({"unfiltered": exact(&bin, tune, &initial, l2), "filtered": filtered_tune});
    std::fs::write(path("tune.json"), j.to_string())?;
    Ok(())
}

/// `aging-pool`: the pool file of the aging stream, made from `--pool` into `--out` (the bake-off's own function).
pub fn aging_pool_cmd(a: &Args) -> Res<()> {
    let r = build_pool(
        &a.req("pool")?,
        &a.req("out")?,
        aging_spec(a)?,
        a.num("rows-per-cluster", ROWS_PER_CLUSTER)?,
    )?;
    eprintln!("{r:?}");
    Ok(())
}
