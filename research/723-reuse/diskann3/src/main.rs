//! Harness of the DiskANN3 prototype (humemai/tiervec#723): the agent-memory stream on real vectors for three arms, and the
//! correctness tests. Subcommands: `gen` (workload and exact answers), `stream` (one arm, one run), `test`, `killer`.
//!
//! Arms: `dk` (DiskANN3 over SQLite, lib.rs), `tv` (tiervec SqliteIndex over a host table, store-once, defaults), `vec1`
//! (SQLite's vec1 virtual table, IVF without quantizer, vectors held by the index).
mod arms;
mod data;
mod gate;
mod memprobe;
mod run;
mod tests;

use std::error::Error;
/// the pin of the kit that this program was built for (`dev` outside a kit)
pub const PIN: &str = env!("KIT_PIN_BUILT");
pub type Res<T> = Result<T, Box<dyn Error>>;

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
    if v.len() < 2 {
        die("usage: diskann3-sqlite-proto gen|stream|test|killer --key value ...");
    }
    if !v.len().is_multiple_of(2) {
        die("every --key needs a value");
    }
    let mut kv = Vec::new();
    let mut i = 2;
    while i + 1 < v.len() {
        kv.push((v[i].trim_start_matches("--").to_string(), v[i + 1].clone()));
        i += 2;
    }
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
        "test" => tests::test_cmd(&a),
        "killer" => tests::killer_cmd(&a),
        "gatetest" => tests::gate_cmd(&a),
        "metriccheck" => data::metriccheck_cmd(&a),
        _ => die("unknown subcommand"),
    };
    if let Err(e) = r {
        eprintln!("FAILED: {e}");
        std::process::exit(if e.is::<tests::WaitedTooLong>() { 3 } else { 1 });
    }
}
