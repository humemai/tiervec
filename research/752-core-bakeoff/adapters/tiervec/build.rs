// The commit of the tiervec sources this adapter is built from (the repository that contains this directory), recorded in the capabilities.
fn main() {
    println!("cargo:rerun-if-env-changed=TIERVEC_COMMIT");
    let commit = std::env::var("TIERVEC_COMMIT").ok().or_else(|| {
        let o = std::process::Command::new("git")
            .args(["rev-parse", "HEAD"])
            .output()
            .ok()?;
        o.status
            .success()
            .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
    });
    println!(
        "cargo:rustc-env=TIERVEC_COMMIT={}",
        commit.unwrap_or_else(|| "unknown".into())
    );
}
