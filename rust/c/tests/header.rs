//! The checked-in header is what cbindgen makes of `src/lib.rs`: a change of the C interface shows in the diff of `include/tiervec.h`.
//! `TIERVEC_BLESS=1 cargo test -p tiervec-c` rewrites the header.

use std::path::Path;

#[test]
fn header_is_current() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let bindings = cbindgen::Builder::new()
        .with_crate(dir)
        .with_config(cbindgen::Config::from_file(dir.join("cbindgen.toml")).expect("cbindgen.toml"))
        .generate()
        .expect("cbindgen");
    let mut made = Vec::new();
    bindings.write(&mut made);
    let made = String::from_utf8(made).expect("utf-8");
    let path = dir.join("include/tiervec.h");
    if std::env::var_os("TIERVEC_BLESS").is_some() {
        std::fs::write(&path, &made).expect("write the header");
        return;
    }
    let have = std::fs::read_to_string(&path).expect("include/tiervec.h");
    assert!(
        have == made,
        "include/tiervec.h is stale: run `TIERVEC_BLESS=1 cargo test -p tiervec-c` and commit it"
    );
}
