//! `dbtest`: vector index libraries inside SQLite (humemai/tiervec#752). See ../README.md.
//! The adapter loader and the /proc readings are the bake-off driver's own files; the stream, the exact answers, the pacing and the scorer
//! are the crate `bakeoff-stream`.
#[allow(dead_code)]
#[path = "../../752-core-bakeoff/src/ffi.rs"]
mod ffi;
#[allow(dead_code)]
#[path = "../../752-core-bakeoff/src/memstat.rs"]
mod memstat;
mod meter;
mod none;

mod common;
mod crash;
mod dann;
mod db;
mod engine;
mod own;
mod pair;
mod prefetch;
mod qdrant_own;
mod run;
mod sqlite_ext;
mod truth;
mod vec1;

use bakeoff_stream::Res;

/// `--key value` pairs.
#[derive(Clone)]
pub struct Args(pub Vec<(String, String)>);
impl Args {
    pub fn get(&self, k: &str) -> Option<String> {
        self.0
            .iter()
            .rev()
            .find(|(a, _)| a == k)
            .map(|(_, v)| v.clone())
    }
    pub fn req(&self, k: &str) -> Res<String> {
        self.get(k)
            .ok_or_else(|| format!("--{k} is required").into())
    }
    pub fn num<T: std::str::FromStr>(&self, k: &str, d: T) -> Res<T> {
        match self.get(k) {
            Some(v) => v.parse().map_err(|_| format!("--{k}: not a number").into()),
            None => Ok(d),
        }
    }
    /// The same arguments with `--key value` set, to start a child process of the same engine.
    pub fn with(&self, k: &str, v: &str) -> Args {
        let mut a = self.clone();
        a.0.retain(|(x, _)| x != k);
        a.0.push((k.into(), v.into()));
        a
    }
    pub fn argv(&self) -> Vec<String> {
        self.0
            .iter()
            .flat_map(|(k, v)| [format!("--{k}"), v.clone()])
            .collect()
    }
}

fn main() {
    let v: Vec<String> = std::env::args().collect();
    if v.len() < 2 || !v.len().is_multiple_of(2) {
        eprintln!("usage: dbtest gen|aging-pool|run|open|crash-writer|killtest --key value ...");
        std::process::exit(2);
    }
    let a = Args(
        v[2..]
            .chunks(2)
            .map(|c| (c[0].trim_start_matches("--").to_string(), c[1].clone()))
            .collect(),
    );
    if let Err(e) = sqlite_ext::register() {
        eprintln!("FAILED: {e}");
        std::process::exit(1);
    }
    let r = match v[1].as_str() {
        "gen" => truth::gen_cmd(&a),
        "slice" => truth::slice_cmd(&a),
        "aging-pool" => truth::aging_pool_cmd(&a),
        "run" => run::run_cmd(&a),
        "open" => crash::open_cmd(&a),
        "crash-writer" => crash::writer_cmd(&a),
        "killtest" => crash::killtest_cmd(&a),
        _ => Err("unknown subcommand".into()),
    };
    if let Err(e) = r {
        eprintln!("FAILED: {e}");
        std::process::exit(1);
    }
}
