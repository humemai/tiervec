// The pinned DiskANN commit is the file PIN; Cargo.toml must name the same commit in every `rev`, or the build stops. It is recorded in the capabilities.
fn main() {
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
