//! Compiles vec1 and cksumvfs (vendor/PIN) against the sqlite3.h of the SQLite that rusqlite bundles.
/// A hash of `files` and of everything under `todo`, in the order of their names.
fn hash(mut todo: Vec<std::path::PathBuf>, mut files: Vec<std::path::PathBuf>) -> u64 {
    while let Some(p) = todo.pop() {
        if p.is_dir() {
            todo.extend(
                std::fs::read_dir(&p)
                    .expect("sources")
                    .map(|e| e.expect("sources").path()),
            );
        } else {
            files.push(p);
        }
    }
    files.sort();
    files
        .iter()
        .flat_map(|f| std::fs::read(f).unwrap_or_default())
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        })
}

fn main() {
    // one version for every engine of a table: a hash of the harness's sources, carried by each result line
    println!("cargo:rerun-if-changed=src");
    let files: Vec<std::path::PathBuf> = ["build.rs", "Cargo.lock"].map(Into::into).into();
    // tiervec is named beside it (a kit may build the same harness on two tiervec commits): the commit the kit says, and a hash of the
    // sources compiled in
    println!("cargo:rerun-if-env-changed=TIERVEC_COMMIT");
    println!("cargo:rerun-if-changed=../../rust/src");
    println!("cargo:rerun-if-changed=../../rust/Cargo.toml");
    let commit = std::env::var("TIERVEC_COMMIT").unwrap_or_else(|_| "unnamed".into());
    println!("cargo:rustc-env=DBTEST_TIERVEC_COMMIT={commit}");
    let tiervec = hash(
        vec!["../../rust/src".into(), "../../rust/Cargo.toml".into()],
        Vec::new(),
    );
    println!("cargo:rustc-env=DBTEST_TIERVEC_SOURCE={tiervec:016x}");
    // the harness's sources and everything compiled in from outside them: the stream and scorer, the loader and /proc readings, vec1
    let walked = [
        "Cargo.toml",
        // the compiler and its settings
        ".cargo/config.toml",
        "rust-toolchain.toml",
        "../stream-common/Cargo.toml",
        // with its folders
        "src",
        "../stream-common/src",
        "../752-core-bakeoff/src/ffi.rs",
        "../752-core-bakeoff/src/memstat.rs",
        "../752-core-bakeoff/include/bakeoff.h",
        "vendor",
    ];
    for p in walked.iter().chain(&["Cargo.lock"]) {
        println!("cargo:rerun-if-changed={p}");
    }
    let hash = hash(walked.map(Into::into).to_vec(), files);
    println!("cargo:rustc-env=DBTEST_VERSION={hash:016x}");
    println!("cargo:rerun-if-changed=vendor");
    let include =
        std::env::var("DEP_SQLITE3_INCLUDE").expect("libsqlite3-sys with a bundled SQLite");
    let x86 = std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64");
    let mut vec1 = cc::Build::new();
    vec1.file("vendor/vec1.c")
        .include(&include)
        .define("VEC1_STATIC", None)
        .define("NDEBUG", None)
        .warnings(false);
    if x86 {
        // the value that means AVX2 in vec1.c; the entry point is then sqlite3Vec1InitAVX2
        vec1.define("VEC1SIMD", Some("949193913"))
            .flag("-mavx2")
            .flag("-mfma");
        println!("cargo:rustc-cfg=vec1_avx2");
    } else {
        vec1.define("sqlite3_extension_init", Some("dbtest_vec1_init"));
    }
    vec1.compile("dbtest_vec1");
    cc::Build::new()
        .file("vendor/cksumvfs.c")
        .include(&include)
        .define("SQLITE_CKSUMVFS_STATIC", None)
        .warnings(false)
        .compile("dbtest_cksumvfs");
    println!("cargo:rustc-check-cfg=cfg(vec1_avx2)");
}
