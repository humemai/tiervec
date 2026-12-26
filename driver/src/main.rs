//! The common test driver of the benchmark. Subcommands:
//!   gen          the exact answers of the stream (`--mix aging` for the aging workload)
//!   aging-pool   the pool file of the aging workload (arrival order and updated vectors)
//!   run          one adapter, one stream, one result line
//!   beside       searches at the same time as writes, and the same searches with the writes stopped
//!   filtered     the stream with every search limited to the rows of one user (`gen --layout` first)
//!   conformance  what an adapter must pass before it may be measured
//!   caps         print the capabilities of an adapter
//! Options are `--key value`. See README.md.
#![recursion_limit = "512"]
mod beside;
mod callstats;
mod conformance;
mod driver;
mod ffi;
mod filtered;
mod maint;
mod memstat;
mod truth;

use vector_stream::Res;
use vector_stream::aging::{AgingSpec, ROWS_PER_CLUSTER, build_pool};
use vector_stream::filter::{FilterSpec, Spread, write_truth_filter};

pub struct Args(Vec<(String, String)>);
impl Args {
    pub fn get(&self, k: &str) -> Option<String> {
        self.0.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone())
    }
    pub fn req(&self, k: &str) -> String {
        self.get(k)
            .unwrap_or_else(|| die(&format!("--{k} is required")))
    }
    pub fn num<T: std::str::FromStr>(&self, k: &str, d: Option<T>) -> T {
        match self.get(k) {
            Some(v) => v
                .parse()
                .unwrap_or_else(|_| die(&format!("--{k}: not a number"))),
            None => d.unwrap_or_else(|| die(&format!("--{k} is required"))),
        }
    }
}
pub fn die(m: &str) -> ! {
    eprintln!("error: {m}");
    std::process::exit(2)
}

/// The aging workload's stream: `--n`, `--ops`, `--seed` and, for the wait after the burst, `--settle-ops` (60 s at the default 300 operations per second).
fn aging_spec(a: &Args) -> AgingSpec {
    AgingSpec {
        n: a.num("n", None),
        ops: a.num("ops", None),
        settle_ops: a.num("settle-ops", Some(18_000)),
        seed: a.num("seed", Some(1)),
    }
}

/// `aging-pool`: the derived pool file of the aging stream (drifting cluster order, then the updated vectors).
fn aging_pool_cmd(a: &Args) -> Res<()> {
    let rep = build_pool(
        &a.req("pool"),
        &a.req("out"),
        aging_spec(a),
        a.num("rows-per-cluster", Some(ROWS_PER_CLUSTER)),
        a.num("first-row", Some(0)),
    )?;
    eprintln!("{rep:#?}");
    println!(
        "{}",
        serde_json::json!({
            "rows": rep.layout.total(), "ordered": rep.layout.ordered, "updated_vectors": rep.layout.updates, "clusters": rep.clusters,
            "update_cos_mean": rep.update_cos_mean, "update_cos_min": rep.update_cos_min, "start_end_centroid_cos": rep.start_end_centroid_cos,
        })
    );
    Ok(())
}

fn gen_cmd(a: &Args) -> Res<()> {
    let (pool, queries, mix) = (a.req("pool"), a.req("queries"), a.req("mix"));
    let (_, name) = driver::metric_code(&a.get("metric").unwrap_or_else(|| "cos".into()))?;
    // the truth of the filter test: a file of its own, the stream is the same
    if let Some(layout) = a.get("layout") {
        return write_truth_filter(
            &FilterSpec {
                pool: &pool,
                queries: &queries,
                n: a.num("n", None),
                ops: a.num("ops", None),
                seed: a.num("seed", Some(1)),
                mix: &mix,
                l2: name == "l2",
                spread: Spread::parse(&layout)?,
            },
            &a.req("out"),
        );
    }
    // `--tune-only 1`: only the file of the tuning answers, beside a truth file that is there already and was made with these arguments
    if a.num("tune-only", Some(0u8)) != 0 {
        let s = truth::Stream::from_args(a, &mix)?;
        let r = truth::Ranges::from_args(a)?;
        let out = a.req("out");
        truth::read(
            &out,
            &truth::header(&s, &s.shape(), &r, &pool, &queries, name)?,
        )?;
        return truth::write_tune_of(s.n, &r, &pool, &queries, name, &out);
    }
    truth::write(
        &truth::Stream::from_args(a, &mix)?,
        &truth::Ranges::from_args(a)?,
        &pool,
        &queries,
        name,
        &a.req("out"),
    )
}

fn main() {
    let v: Vec<String> = std::env::args().collect();
    if v.len() < 2 {
        die("usage: streaming-bench gen|run|beside|filtered|conformance|caps --key value ...");
    }
    if !v.len().is_multiple_of(2) {
        die("every --key needs a value");
    }
    let kv = v[2..]
        .chunks(2)
        .map(|c| (c[0].trim_start_matches("--").to_string(), c[1].clone()))
        .collect();
    let a = Args(kv);
    // `run` ends with 2 for an error of the setup (files, arguments, an adapter that does not open), and with 1 once the library is at work
    let run = v[1] == "run";
    let setup = move || run && !ffi::LIBRARY_AT_WORK.load(std::sync::atomic::Ordering::Relaxed);
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        usual(p);
        if setup() {
            std::process::exit(2);
        }
    }));
    let r = match v[1].as_str() {
        "gen" => gen_cmd(&a),
        "aging-pool" => aging_pool_cmd(&a),
        "run" => driver::run_cmd(&a),
        "beside" => beside::beside_cmd(&a),
        "filtered" => filtered::filtered_cmd(&a),
        "conformance" => conformance::conformance_cmd(&a),
        "caps" => ffi::Adapter::load(&a.req("adapter"))
            .map(|x| println!("{}", x.caps.raw))
            .map_err(Into::into),
        _ => die("unknown subcommand"),
    };
    if let Err(e) = r {
        eprintln!("FAILED: {e}");
        std::process::exit(if setup() { 2 } else { 1 });
    }
}
