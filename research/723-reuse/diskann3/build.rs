//! Compiles SQLite's `vec1` (the vendored bench/vec1/vec1/vec1.c, SQLite 3.55.0) against the sqlite3.h of the SQLite that rusqlite links,
//! as bench/vec1/build.rs and HumemDB do: a scalar object, and on x86-64 a second object with AVX2 and FMA (`VEC1SIMD`, `-mavx2 -mfma`)
//! whose entry point `sqlite3Vec1InitAVX2` the harness picks at run time (arms.rs `register_vec1`).
use std::{env, path::Path};

fn main() {
    let src = "../../../bench/vec1/vec1/vec1.c";
    println!("cargo:rerun-if-changed={src}");
    println!("cargo:rustc-check-cfg=cfg(vec1_avx2)");
    // the pin of the kit this program was built for (run_ab.sh sets KIT_PIN): compiled in, so that a result line and a refusal can name it
    println!("cargo:rerun-if-env-changed=KIT_PIN");
    println!(
        "cargo:rustc-env=KIT_PIN_BUILT={}",
        env::var("KIT_PIN").unwrap_or_else(|_| "dev".into())
    );
    assert!(Path::new(src).exists(), "vec1.c not found at {src}");
    assert_eq!(
        env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("linux"),
        "this harness builds for Linux only (GCC-style flags)"
    );
    let include = env::var("DEP_SQLITE3_INCLUDE").expect("DEP_SQLITE3_INCLUDE");
    let mut base = cc::Build::new();
    base.file(src)
        .include(&include)
        .define("VEC1_STATIC", None)
        .define("NDEBUG", None)
        .define("sqlite3_extension_init", Some("h2h_vec1_init"))
        .opt_level(3)
        .warnings(false);
    base.compile("h2h_vec1");
    if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") {
        let mut avx2 = cc::Build::new();
        avx2.file(src)
            .include(&include)
            .define("VEC1_STATIC", None)
            .define("NDEBUG", None)
            .define("VEC1SIMD", Some("949193913")) // AVX2 in vec1.c
            .opt_level(3)
            .flag("-mavx2")
            .flag("-mfma")
            .warnings(false);
        avx2.compile("h2h_vec1_avx2");
        println!("cargo:rustc-cfg=vec1_avx2");
    }
}
