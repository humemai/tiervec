// The pinned DiskANN commit is the file PIN; Cargo.toml must name the same commit in every `rev`, or the build stops. It is recorded in the capabilities.
fn main() {
    println!(
        "cargo:warning=flags diskann3: rustflags [{}] target-cpu features [{}]",
        std::env::var("CARGO_ENCODED_RUSTFLAGS")
            .unwrap_or_default()
            .replace('\u{1f}', " "),
        std::env::var("CARGO_CFG_TARGET_FEATURE").unwrap_or_default()
    );
    println!("cargo:rerun-if-changed=PIN");
    println!("cargo:rerun-if-changed=Cargo.toml");
    let pin = std::fs::read_to_string("PIN")
        .expect("PIN")
        .trim()
        .to_string();
    let toml = std::fs::read_to_string("Cargo.toml").expect("Cargo.toml");
    let revs = toml.matches("rev = \"").count();
    let ok = toml.matches(&format!("rev = \"{pin}\"")).count();
    assert!(
        revs > 0 && revs == ok,
        "every rev in Cargo.toml must be the commit in PIN ({pin})"
    );
    println!("cargo:rustc-env=DISKANN_COMMIT={pin}");
}
