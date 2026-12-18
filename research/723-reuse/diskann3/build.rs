//! Compiles SQLite's `vec1` (the vendored bench/vec1/vec1/vec1.c, SQLite 3.55.0) against the sqlite3.h of the SQLite that
//! rusqlite links, as bench/vec1/build.rs does (scalar object only here, no AVX2 variant).
use std::{env, path::Path};

fn main() {
    let src = "../../../bench/vec1/vec1/vec1.c";
    println!("cargo:rerun-if-changed={src}");
    assert!(Path::new(src).exists(), "vec1.c not found at {src}");
    let include = env::var("DEP_SQLITE3_INCLUDE").expect("DEP_SQLITE3_INCLUDE");
    cc::Build::new()
        .file(src)
        .include(&include)
        .define("VEC1_STATIC", None)
        .define("NDEBUG", None)
        .define("sqlite3_extension_init", Some("h2h_vec1_init"))
        .opt_level(3)
        .warnings(false)
        .compile("vec1");
}
