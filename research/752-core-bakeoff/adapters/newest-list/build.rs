// The commit of the sources of this wrapper, appended to the inner library's commit in the capabilities, so that a result line names both.
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let o = Command::new("git").args(args).output().ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn main() {
    println!("cargo:rerun-if-env-changed=TIERVEC_COMMIT");
    for p in [
        "src",
        "Cargo.toml",
        "../rust-shim/shim.rs",
        "../rust-shim/cpu.rs",
        "../../src/ffi.rs",
    ] {
        println!("cargo:rerun-if-changed={p}");
    }
    for p in ["HEAD", "index"] {
        if let Some(path) = git(&["rev-parse", "--git-path", p]) {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    let commit = std::env::var("TIERVEC_COMMIT").ok().or_else(|| {
        let head = git(&["rev-parse", "HEAD"])?;
        let paths = [".", "../rust-shim", "../../src/ffi.rs"];
        let dirty = git(&[&["status", "--porcelain", "--"][..], &paths[..]].concat())
            .is_some_and(|s| !s.is_empty());
        Some(if dirty { format!("{head}-dirty") } else { head })
    });
    println!(
        "cargo:rustc-env=LIST_COMMIT={}",
        commit.unwrap_or_else(|| "unknown".into())
    );
}
