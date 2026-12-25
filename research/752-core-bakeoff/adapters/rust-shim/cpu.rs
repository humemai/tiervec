/// The CPU features this crate was compiled for (capabilities key "cpu_features", read by ../check-cpu.sh).
pub fn cpu_features() -> Vec<&'static str> {
    let mut v = vec![std::env::consts::ARCH];
    macro_rules! add {
        ($($f:tt),*) => { $(if cfg!(target_feature = $f) { v.push($f); })* };
    }
    add!(
        "sse4.2",
        "avx",
        "avx2",
        "fma",
        "f16c",
        "avxvnni",
        "avx512f",
        "avx512bw",
        "avx512vl",
        "avx512vnni",
        "neon"
    );
    v
}
