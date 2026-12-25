// The pinned crate is the file PIN ("version checksum"); Cargo.lock must hold the same, or the build stops.
fn main() {
    println!(
        "cargo:warning=flags qdrant: rustflags [{}] target-cpu features [{}]",
        std::env::var("CARGO_ENCODED_RUSTFLAGS")
            .unwrap_or_default()
            .replace('\u{1f}', " "),
        std::env::var("CARGO_CFG_TARGET_FEATURE").unwrap_or_default()
    );
    println!("cargo:rerun-if-changed=PIN");
    println!("cargo:rerun-if-changed=Cargo.lock");
    let pin = std::fs::read_to_string("PIN").expect("PIN");
    let (version, sum) = pin
        .trim()
        .split_once(' ')
        .expect("PIN is `version checksum`");
    let lock = std::fs::read_to_string("Cargo.lock").expect("Cargo.lock");
    let ok = lock.split("[[package]]").any(|p| {
        p.contains("name = \"qdrant-edge\"")
            && p.contains(&format!("version = \"{version}\""))
            && p.contains(&format!("checksum = \"{sum}\""))
    });
    assert!(
        ok,
        "Cargo.lock does not hold qdrant-edge {version} with the checksum in PIN"
    );
    println!("cargo:rustc-env=QDRANT_EDGE_VERSION={version}");
    println!("cargo:rustc-env=QDRANT_EDGE_CHECKSUM={sum}");
}
