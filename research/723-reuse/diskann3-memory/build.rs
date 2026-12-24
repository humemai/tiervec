use sha2::{Digest, Sha256};
use std::{env, fs};

/// Compiles SQLite's `vec1` (the arms of src/vec1.rs) from vec1/, the file that HumemDB ships (vec1/PIN), against the sqlite3.h of the
/// SQLite that rusqlite links, the way HumemDB's build.rs does it: on x86-64 a second object is built with AVX2 and FMA.
fn vec1() {
    const DIR: &str = "vec1";
    println!("cargo:rerun-if-changed={DIR}/vec1.c");
    println!("cargo:rerun-if-changed={DIR}/PIN");
    println!("cargo:rustc-check-cfg=cfg(vec1_avx2)");
    let pin = fs::read_to_string(format!("{DIR}/PIN")).expect("read the PIN of vec1");
    let want = pin
        .lines()
        .find_map(|l| l.strip_prefix("vec1_sha256="))
        .expect("vec1_sha256 in PIN");
    let source = fs::read(format!("{DIR}/vec1.c")).expect("read vec1.c");
    let got: String = Sha256::digest(&source)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(got, want.trim(), "vec1.c differs from its PIN");
    let include = env::var("DEP_SQLITE3_INCLUDE")
        .expect("libsqlite3-sys with its bundled SQLite sets DEP_SQLITE3_INCLUDE");
    let object = |name: &str, avx2: bool| {
        let mut b = cc::Build::new();
        b.file(format!("{DIR}/vec1.c"))
            .include(&include)
            .define("VEC1_STATIC", None)
            .define("NDEBUG", None)
            .warnings(false);
        if avx2 {
            // the value that means AVX2 in vec1.c
            b.define("VEC1SIMD", Some("949193913"))
                .flag("-mavx2")
                .flag("-mfma");
        } else {
            b.define("sqlite3_extension_init", Some("h2h_vec1_init"));
        }
        b.compile(name);
    };
    object("h2h_vec1", false);
    if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") {
        object("h2h_vec1_avx2", true);
        println!("cargo:rustc-cfg=vec1_avx2");
    }
}

fn main() {
    vec1();
    // the pin of the kit this program was built for (run_ab.sh sets KIT_PIN): compiled in, so that a result line can name it
    println!("cargo:rerun-if-env-changed=KIT_PIN");
    println!(
        "cargo:rustc-env=KIT_PIN_BUILT={}",
        std::env::var("KIT_PIN").unwrap_or_else(|_| "dev".into())
    );
}
