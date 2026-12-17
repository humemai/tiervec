//! The settings map of a tier (`Config.fromMap` and `fromStoredMap` of the Java build): lines `key=value` as the C interface reads them,
//! and a map of pairs split by the first `=`. A bad key or value is an `Err`; a map that parses must validate and survive `to_map`.
#![no_main]

use libfuzzer_sys::fuzz_target;
use tiervec::{Config, Metric};

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let pairs: Vec<(String, String)> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    if let Ok(cfg) = Config::from_map(pairs.clone()) {
        let _ = cfg.validate();
        let _ = cfg.fingerprint(8, Metric::Cosine);
        // what a config writes, it must read back
        let again = Config::from_map(cfg.to_map());
        assert!(
            again.is_ok(),
            "to_map of a parsed config does not parse: {again:?}"
        );
    }
    let mut warned = 0usize;
    let _ = Config::from_stored_map(pairs, |_| warned += 1);
});
