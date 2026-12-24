//! Four questions of a host database (everything in one SQLite file, often used by short command-line programs) about vector engines
//! inside SQLite. See README.md. Every subcommand is one process.
mod arms;
mod interrupt;
mod lock;
mod probe;
mod states;
mod writes;

use std::error::Error;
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

/// Appends one JSON line to `--out`, and prints it.
pub fn line(out: &str, v: serde_json::Value) -> Res<()> {
    println!("{v}");
    line_quiet(out, v)
}

/// Appends one JSON line to `--out`.
pub fn line_quiet(out: &str, v: serde_json::Value) -> Res<()> {
    use std::io::Write;
    let s = v.to_string();
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out)?
        .write_all(format!("{s}\n").as_bytes())?;
    Ok(())
}

fn main() {
    let start = std::time::Instant::now();
    let v: Vec<String> = std::env::args().collect();
    if v.len() < 2 || !v.len().is_multiple_of(2) {
        die(
            "usage: host-needs load|backlog|check|reps|probe|writes|interrupt|fork --key value ...",
        );
    }
    let a = Args(
        v[2..]
            .chunks(2)
            .map(|p| (p[0].trim_start_matches("--").to_string(), p[1].clone()))
            .collect(),
    );
    let r = match v[1].as_str() {
        "load" => states::load_cmd(&a),
        "backlog" => states::backlog_cmd(&a),
        "check" => states::check_cmd(&a),
        "reps" => probe::reps_cmd(&a),
        "probe" => probe::probe_cmd(&a, start),
        "writes" => writes::writes_cmd(&a),
        "interrupt" => interrupt::interrupt_cmd(&a),
        "fork" => interrupt::fork_cmd(&a),
        _ => die("unknown subcommand"),
    };
    if let Err(e) = r {
        eprintln!("FAILED: {e}");
        std::process::exit(1);
    }
}
