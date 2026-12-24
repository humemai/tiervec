// The commit of the tiervec sources this adapter is built from (the repository that contains this directory), recorded in the capabilities.
// A tree with uncommitted changes under rust/ or here is `<commit>-dirty`, so that a result line never names a commit that did not run.
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let o = Command::new("git").args(args).output().ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn main() {
    println!(
        "cargo:warning=flags tiervec: rustflags [{}] target-cpu features [{}]",
        std::env::var("CARGO_ENCODED_RUSTFLAGS")
            .unwrap_or_default()
            .replace('\u{1f}', " "),
        std::env::var("CARGO_CFG_TARGET_FEATURE").unwrap_or_default()
    );
    println!("cargo:rerun-if-env-changed=TIERVEC_COMMIT");
    // the library and its manifest are inputs of this build too
    println!("cargo:rerun-if-changed=../../../../rust/src");
    println!("cargo:rerun-if-changed=../../../../rust/Cargo.toml");
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=Cargo.toml");
    for p in ["HEAD", "index"] {
        if let Some(path) = git(&["rev-parse", "--git-path", p]) {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    let commit = std::env::var("TIERVEC_COMMIT").ok().or_else(|| {
        let head = git(&["rev-parse", "HEAD"])?;
        let dirty = git(&["status", "--porcelain", "--", "../../../../rust", "."])
            .is_some_and(|s| !s.is_empty());
        Some(if dirty { format!("{head}-dirty") } else { head })
    });
    println!(
        "cargo:rustc-env=TIERVEC_COMMIT={}",
        commit.unwrap_or_else(|| "unknown".into())
    );
}
