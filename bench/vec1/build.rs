//! Compiles SQLite's `vec1` (vec1/vec1.c, SQLite 3.55.0, vec1/PIN) into the binary, against the sqlite3.h of the SQLite that rusqlite
//! links, so that vec1 and tiervec run on one SQLite build. On x86-64 a second object is built with AVX2 and FMA, as HumemDB does
//! (humemai/humemdb crates/humemdb/build.rs); main.rs picks it when the CPU has both.
use sha2::{Digest, Sha256};
use std::{env, fs, path::Path};

fn main() {
    println!("cargo:rerun-if-changed=vec1/vec1.c");
    println!("cargo:rerun-if-changed=vec1/PIN");
    println!("cargo:rustc-check-cfg=cfg(vec1_avx2)");
    // The harness runs on Linux only: the AVX2 object uses GCC-style flags (-mavx2, -mfma), which MSVC would ignore, and the cells read /proc.
    assert_eq!(
        env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("linux"),
        "bench/vec1 builds for Linux targets only (the AVX2 flags are GCC-style and the cells read /proc)"
    );
    let pin = fs::read_to_string("vec1/PIN").expect("read vec1/PIN");
    let field = |key: &str| -> String {
        pin.lines()
            .find_map(|l| l.strip_prefix(&format!("{key}=")))
            .unwrap_or_else(|| panic!("vec1/PIN has no {key}"))
            .trim()
            .to_string()
    };
    let source = fs::read("vec1/vec1.c").expect("read vec1/vec1.c");
    let got: String = Sha256::digest(&source)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(
        got,
        field("vec1_sha256"),
        "vec1/vec1.c differs from vec1/PIN: fetch it again from the release"
    );
    let include = env::var("DEP_SQLITE3_INCLUDE")
        .expect("libsqlite3-sys with its bundled SQLite sets DEP_SQLITE3_INCLUDE");
    // 3550000 (the release file name) is SQLite 3.55.0, SQLITE_VERSION_NUMBER 3055000
    let release: u64 = field("version").parse().unwrap();
    let wanted =
        (release / 1_000_000) * 1_000_000 + (release / 10_000 % 100) * 1_000 + release / 100 % 100;
    let header = fs::read_to_string(Path::new(&include).join("sqlite3.h")).expect("sqlite3.h");
    let bundled: u64 = header
        .lines()
        .find_map(|l| l.strip_prefix("#define SQLITE_VERSION_NUMBER"))
        .and_then(|v| v.trim().parse().ok())
        .expect("SQLITE_VERSION_NUMBER in sqlite3.h");
    assert_eq!(
        bundled, wanted,
        "libsqlite3-sys bundles SQLite {bundled}, vec1/PIN names {wanted}"
    );

    let mut base = cc::Build::new();
    base.file("vec1/vec1.c")
        .include(&include)
        .define("VEC1_STATIC", None)
        .define("NDEBUG", None)
        .define("sqlite3_extension_init", Some("h2h_vec1_init"))
        .opt_level(3)
        .warnings(false);
    if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") {
        let mut avx2 = cc::Build::new();
        avx2.file("vec1/vec1.c")
            .include(&include)
            .define("VEC1_STATIC", None)
            .define("NDEBUG", None)
            .define("VEC1SIMD", Some("949193913")) // AVX2 in vec1.c
            .opt_level(3)
            .flag("-mavx2")
            .flag("-mfma")
            .warnings(false);
        base.compile("h2h_vec1");
        avx2.compile("h2h_vec1_avx2");
        println!("cargo:rustc-cfg=vec1_avx2");
    } else {
        base.compile("h2h_vec1");
    }
}
