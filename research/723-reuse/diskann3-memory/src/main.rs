//! The #723 update test for the adapter of this folder, and its tests. The stream, the pacing, the scorer and the result line are the
//! harness of `../diskann3` itself (its `run.rs` and `data.rs`, included by path): only the arm (`arms.rs`) is new.
//! Subcommands: `gen`, `stream` (arm `dkm`, and tiervec's own adapter as the arms `tv-*` of `tv.rs`, and SQLite's `vec1` as the arms of `vec1.rs`), `opentime`, `vec1retrain`, `recheck`, `test`, `killer`, `metriccheck`.
extern crate self as diskann3_sqlite_proto;

mod arms;
#[path = "../../diskann3/src/data.rs"]
mod data;
mod filtercheck;
/// The allocator probe of the old harness (issue #734) belongs to its tiervec arms; here it is off.
mod memprobe {
    pub fn start() -> Option<()> {
        None
    }
    pub fn report(_: &str, _: bool) -> String {
        String::new()
    }
}
mod filter;
mod recheck;
mod replaycheck;
#[path = "../../diskann3/src/run.rs"]
mod run;
mod tests;
mod tv;
mod vec1;

use std::error::Error;
/// the pin of the kit that this program was built for (`dev` outside a kit)
pub const PIN: &str = env!("KIT_PIN_BUILT");
pub type Res<T> = Result<T, Box<dyn Error>>;

/// The old harness counts the SQL reads and writes of its adapter per operation; this adapter has no such counters.
pub fn counters() -> [u64; 3] {
    [0; 3]
}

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

fn main() {
    let v: Vec<String> = std::env::args().collect();
    if v.len() < 2 || !v.len().is_multiple_of(2) {
        die(
            "usage: diskann3-memory-proto gen|stream|opentime|vec1retrain|filtertruth|filterdb|filterrun|recheck|test|killer|metriccheck --key value ...",
        );
    }
    let kv = v[2..]
        .chunks(2)
        .map(|p| (p[0].trim_start_matches("--").to_string(), p[1].clone()))
        .collect();
    let a = Args(kv);
    // a kit runs only the program that was built from its own sources
    if let Ok(want) = std::env::var("KIT_PIN_EXPECT")
        && want != PIN
    {
        die(&format!(
            "this program carries pin {PIN}, the kit has pin {want}: it was built from other sources"
        ));
    }
    match a.get("metric").as_deref() {
        None | Some("cos") => {}
        Some("l2") => arms::L2.store(true, std::sync::atomic::Ordering::Relaxed),
        _ => die("--metric is cos or l2"),
    }
    let r = match v[1].as_str() {
        "gen" => data::gen_cmd(&a),
        "stream" => run::stream_cmd(&a),
        "opentime" => arms::opentime_cmd(&a),
        "vec1retrain" => vec1::retrain_cmd(&a),
        "filtertruth" => filter::truth_cmd(&a),
        "filterdb" => filter::db_cmd(&a),
        "filterrun" => filter::run_cmd(&a),
        "recheck" => recheck::recheck_cmd(&a),
        "replaycheck" => replaycheck::replaycheck_cmd(&a),
        "filtercheck" => filtercheck::filtercheck_cmd(&a),
        "test" => tests::test_cmd(&a),
        "killer" => tests::killer_cmd(&a),
        "metriccheck" => data::metriccheck_cmd(&a),
        _ => die("unknown subcommand"),
    };
    if let Err(e) = r {
        eprintln!("FAILED: {e}");
        std::process::exit(1);
    }
}
