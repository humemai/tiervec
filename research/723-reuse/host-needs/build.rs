//! Compiles SQLite's `vec1` into the program, from the file and the pin of bench/vec1 (same version, no patch), against the sqlite3.h of
//! the SQLite that rusqlite links. On x86-64 a second object is built with AVX2 and FMA, as bench/vec1 does.
use sha2::{Digest, Sha256};
use std::{env, fs, path::Path};

const DIR: &str = "../../../bench/vec1/vec1";

fn main() {
    println!("cargo:rerun-if-changed={DIR}/vec1.c");
    println!("cargo:rerun-if-changed={DIR}/PIN");
    println!("cargo:rustc-check-cfg=cfg(vec1_avx2)");
    let pin = fs::read_to_string(Path::new(DIR).join("PIN")).expect("read the PIN of vec1");
    let want = pin
        .lines()
        .find_map(|l| l.strip_prefix("vec1_sha256="))
        .expect("vec1_sha256 in the PIN")
        .trim();
    let source = fs::read(Path::new(DIR).join("vec1.c")).expect("read vec1.c");
    let got: String = Sha256::digest(&source)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(got, want, "vec1.c differs from its PIN");
    let include = env::var("DEP_SQLITE3_INCLUDE")
        .expect("libsqlite3-sys with its bundled SQLite sets DEP_SQLITE3_INCLUDE");
    let file = format!("{DIR}/vec1.c");
    let mut base = cc::Build::new();
    base.file(&file)
        .include(&include)
        .define("VEC1_STATIC", None)
        .define("NDEBUG", None)
        .define("sqlite3_extension_init", Some("hn_vec1_init"))
        .opt_level(3)
        .warnings(false);
    base.compile("hn_vec1");
    if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") {
        cc::Build::new()
            .file(&file)
            .include(&include)
            .define("VEC1_STATIC", None)
            .define("NDEBUG", None)
            .define("VEC1SIMD", Some("949193913")) // AVX2 in vec1.c
            .opt_level(3)
            .flag("-mavx2")
            .flag("-mfma")
            .warnings(false)
            .compile("hn_vec1_avx2");
        println!("cargo:rustc-cfg=vec1_avx2");
    }
}
