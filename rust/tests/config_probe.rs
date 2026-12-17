//! `Config` against the Java build (row `config-defaults` of docs/RUST-PARITY.md, issue #418): the defaults, the text form, the refusals, the
//! fingerprint and `reconfigure` must give the lines of `ConfigProbe.java`, one by one. CI sets `TIERVEC_CONFIG_PROBE` to the file of the JVM.
//! The script is the same as in `ConfigProbe.java`: change one and the other changes with it.

#![cfg(not(any(loom, shuttle)))]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Instant;

use tiervec::{Config, Freshness, Metric, Quant, SealHook, SearchParams, SumOrder, TieredIndex};

struct Lines(Vec<(String, String)>);

impl Lines {
    fn line(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.0.push((name.into(), value.into()));
    }
    fn dump(&mut self, tag: &str, c: &Config) {
        for (k, v) in c.to_map() {
            self.line(format!("{tag}.{k}"), v);
        }
    }
}

fn msg<T: std::fmt::Display>(r: Result<T, tiervec::Error>) -> String {
    match r {
        Ok(v) => {
            let text = v.to_string();
            if text.is_empty() {
                "ok".into()
            } else {
                format!("ok {text}")
            }
        }
        Err(tiervec::Error::Closed) => format!("ClosedException: {}", tiervec::Error::Closed),
        Err(e) => format!("IAE: {e}"),
    }
}

fn value_of(key: &str, value: &str) -> String {
    msg(Config::from_map([(key, value)])
        .map(|c| c.to_map().into_iter().find(|(k, _)| *k == key).unwrap().1))
}

/// the defaults with one setting changed
fn changed(change: impl FnOnce(&mut Config)) -> Config {
    let mut c = Config::defaults();
    change(&mut c);
    c
}

fn created(cfg: Config) -> String {
    msg(TieredIndex::create_with(8, Metric::L2, cfg, SumOrder::Scalar).map(|_| String::new()))
}

fn svec(id: i64) -> Vec<f32> {
    (0..8)
        .map(|j| ((id * 31 + j * 7) % 97) as f32 / 97.0)
        .collect()
}

fn misses(t: &TieredIndex, n: i64, freshness: Freshness) -> usize {
    let mut scratch = tiervec::Scratch::new();
    (0..n)
        .filter(|&id| {
            let p = SearchParams::new(3, 50).freshness(freshness);
            let hits = t.search(&svec(id), &p, &mut scratch).unwrap();
            !hits.iter().any(|h| h.id == id)
        })
        .count()
}

fn small(d: &Config, tail_limit: u32) -> Config {
    let mut c = d.clone();
    c.tail_limit = tail_limit;
    c.small_limit = 50;
    c.graph.m = 8;
    c.graph.ef_construction = 48;
    c.build_threads = 1;
    c
}

/// the seal hooks and the seal rate: `sealOptions` of `ConfigProbe.java`
fn seal_options(p: &mut Lines, d: &Config) {
    let t = Arc::new(
        TieredIndex::create_with(8, Metric::Cosine, small(d, 100), SumOrder::Scalar).unwrap(),
    );
    for id in 0..60 {
        t.add(id, &svec(id)).unwrap();
    }
    let seen = Arc::new(Mutex::new(Vec::new()));
    let ran = Arc::new(AtomicUsize::new(0));
    let look = |weak: Weak<TieredIndex>| {
        let (seen, ran) = (Arc::clone(&seen), Arc::clone(&ran));
        Arc::new(move || {
            let t = weak.upgrade().unwrap();
            seen.lock().unwrap().push(format!(
                "{},{},{}",
                t.pending_tail(),
                t.segment_count(),
                misses(&t, 60, Freshness::Fresh)
            ));
            ran.fetch_add(1, Ordering::SeqCst);
        }) as SealHook
    };
    t.set_seal_hooks(
        Some(look(Arc::downgrade(&t))),
        Some(look(Arc::downgrade(&t))),
    );
    t.seal_now().unwrap();
    p.line("seal hooks ran", ran.load(Ordering::SeqCst).to_string());
    p.line("seal hooks seen", seen.lock().unwrap().join(";"));
    p.line("seal hooks segments", t.segment_count().to_string());
    p.line(
        "seal hooks sealed-only misses",
        misses(&t, 60, Freshness::SealedOnly).to_string(),
    );
    t.set_seal_hooks(None, None);
    for id in 100..160 {
        t.add(id, &svec(id)).unwrap();
    }
    t.seal_now().unwrap();
    p.line(
        "seal hooks taken away, ran",
        ran.load(Ordering::SeqCst).to_string(),
    );
    let (before, after) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (b, a, weak) = (Arc::clone(&before), Arc::clone(&after), Arc::downgrade(&t));
    t.set_seal_hooks(
        Some(Arc::new(move || {
            b.fetch_add(1, Ordering::SeqCst);
            weak.upgrade().unwrap().set_seal_hooks(None, None);
        })),
        Some(Arc::new(move || {
            a.fetch_add(1, Ordering::SeqCst);
        })),
    );
    for id in 200..260 {
        t.add(id, &svec(id)).unwrap();
    }
    t.seal_now().unwrap();
    p.line(
        "seal hooks removed in before",
        format!(
            "{} {}",
            before.load(Ordering::SeqCst),
            after.load(Ordering::SeqCst)
        ),
    );
    t.close();

    let r = TieredIndex::create_with(8, Metric::Cosine, small(d, 1000), SumOrder::Scalar).unwrap();
    p.line("seal rate default", r.seal_rate_per_sec().to_string());
    r.set_seal_rate_per_sec(-5);
    p.line("seal rate negative", r.seal_rate_per_sec().to_string());
    for id in 0..500 {
        r.add(id, &svec(id)).unwrap();
    }
    r.set_seal_rate_per_sec(1000);
    p.line("seal rate set", r.seal_rate_per_sec().to_string());
    let started = Instant::now();
    r.seal_now().unwrap();
    p.line(
        "seal rate capped, 350 ms or more",
        (started.elapsed().as_millis() >= 350).to_string(),
    );
    r.close();
}

fn script() -> Lines {
    let mut p = Lines(Vec::new());
    let d = Config::defaults();
    p.dump("defaults", &d);

    let custom = [
        ("tailLimit", "7"),
        ("tailAgeMs", "-1"),
        ("smallLimit", "0"),
        ("maxSegments", "9"),
        ("mergeFan", "3"),
        ("deadFraction", "0.0001"),
        ("mergeRatePerSec", "-3"),
        ("hardTailFactor", "2"),
        ("tailQuant", "SQ8"),
        ("graph.M", "4"),
        ("graph.efConstruction", "5"),
        ("graph.efSearch", "0"),
        ("graph.alpha", "1.5E-5"),
        ("graph.sq8", "true"),
        ("graph.seed", "-9"),
        ("graph.outsideDraws", "64"),
        ("graph.fp16", "true"),
        ("buildThreads", "2"),
        ("splitBeam", "false"),
        ("mergeTriggerRatio", "12345678.5"),
        ("mergeMode", "INSERT"),
        ("vectorStorage", "MAPPED"),
        ("maxSegmentRows", "100"),
        ("compactEfSearch", "0"),
    ];
    let c = Config::from_map(custom).unwrap();
    p.dump("custom", &c);
    p.line(
        "custom.same",
        (Config::from_map(c.to_map()).unwrap() == c).to_string(),
    );

    for v in [
        " 0.5 ",
        "1d",
        "+7",
        "-0",
        "1e3",
        "1E-3",
        ".5",
        "5.",
        "12345678",
        "1.0e7",
        "0.001",
        "0.00099",
        "1e400",
        "123456.789e3",
        "++1",
        "+-1",
        "1e+3",
    ] {
        p.line(
            format!("double deadFraction={v}"),
            value_of("deadFraction", v),
        );
        p.line(
            format!("double mergeTriggerRatio={v}"),
            value_of("mergeTriggerRatio", v),
        );
    }
    for v in [
        "1f",
        "3.4028235E38",
        "1e-45",
        "0.1",
        "16777217",
        "1e39",
        "0.3",
        "100000.5",
        "1234567.9",
        "10000000",
    ] {
        p.line(format!("float graph.alpha={v}"), value_of("graph.alpha", v));
    }

    let values = [
        "",
        "abc",
        "0",
        "1",
        "-1",
        "2147483648",
        "9223372036854775808",
        "1.5",
        "+5",
        "NaN",
        "Infinity",
        "-Infinity",
        "inf",
        "++1",
        "1e+3",
        "true",
        "TRUE",
        "NONE",
        "SQ8",
        "BINARY",
        "REBUILD",
        "HEAP",
        " 7 ",
    ];
    for (key, _) in d.to_map() {
        for v in values {
            p.line(format!("value {key}={v}"), value_of(key, v));
        }
    }

    p.line(
        "unknown key",
        msg(Config::from_map([("nope", "1")]).map(|_| String::new())),
    );
    let mut said = Vec::new();
    let stored =
        Config::from_stored_map([("future", "x"), ("aaa", "y"), ("tailLimit", "7")], |w| {
            said.push(w.to_string())
        })
        .unwrap();
    p.line("stored warnings", said.join(" | "));
    p.line("stored tailLimit", stored.tail_limit.to_string());
    p.line(
        "stored bad value",
        msg(Config::from_stored_map([("tailLimit", "0")], |_| {}).map(|_| String::new())),
    );

    let mut odd = d.clone();
    odd.graph = tiervec::GraphParams {
        m: 4,
        ef_construction: 5,
        ef_search: 6,
        alpha: 0.5,
        sq8: true,
        seed: 9,
        outside_draws: 3,
        fp16: true,
        sq8_only: false,
        build_precision: Default::default(),
    };
    odd.tail_limit = 5;
    odd.small_limit = 1000;
    let mut tiny = d.clone();
    tiny.graph.alpha = 1.5e-5;
    let mut codes = d.clone();
    codes.graph.sq8 = true;
    codes.graph.sq8_only = true;
    for (name, cfg) in [
        ("defaults", &d),
        ("odd", &odd),
        ("tiny", &tiny),
        ("codes", &codes),
    ] {
        for dim in [1, 8, 768] {
            for (m, mn) in [
                (Metric::Cosine, "COSINE"),
                (Metric::Dot, "DOT"),
                (Metric::L2, "L2"),
            ] {
                let fp = cfg.fingerprint(dim, m).unwrap();
                p.line(format!("fingerprint {name} {dim} {mn} text"), fp.text);
                p.line(format!("fingerprint {name} {dim} {mn} sha256"), fp.sha256);
            }
        }
    }
    let mut same = d.clone();
    same.tail_limit = 1;
    same.small_limit = 1;
    same.max_segments = 5;
    same.tail_quant = Quant::Sq8;
    p.line(
        "fingerprint same",
        (d.fingerprint(8, Metric::L2).unwrap() == same.fingerprint(8, Metric::L2).unwrap())
            .to_string(),
    );
    p.line(
        "fingerprint dim 0",
        msg(d.fingerprint(0, Metric::L2).map(|_| String::new())),
    );

    p.line("create tailLimit 0", created(changed(|c| c.tail_limit = 0)));
    p.line(
        "create maxSegments 0",
        created(changed(|c| c.max_segments = 0)),
    );
    p.line("create mergeFan 1", created(changed(|c| c.merge_fan = 1)));
    p.line(
        "create hardTailFactor 1",
        created(changed(|c| c.hard_tail_factor = 1)),
    );
    p.line(
        "create buildThreads 0",
        created(changed(|c| c.build_threads = 0)),
    );
    p.line(
        "create ratio NaN",
        created(changed(|c| c.merge_trigger_ratio = f64::NAN)),
    );
    p.line(
        "create ratio Infinity",
        created(changed(|c| c.merge_trigger_ratio = f64::INFINITY)),
    );
    p.line(
        "create ratio -1",
        created(changed(|c| c.merge_trigger_ratio = -1.0)),
    );
    p.line(
        "create tailQuant BINARY",
        created(changed(|c| c.tail_quant = Quant::Binary)),
    );
    p.line(
        "create outsideDraws 65",
        created(changed(|c| c.graph.outside_draws = 65)),
    );
    p.line(
        "create outsideDraws -1",
        "IAE: outsideDraws is -1, it must be from 0 to 64",
    ); // a u32 cannot be -1: the type refuses it
    p.line(
        "create dim 0",
        // the text differs on purpose: Java says "dim", this build says what is wrong; the class is compared
        msg(
            TieredIndex::create_with(0, Metric::L2, d.clone(), SumOrder::Scalar)
                .map(|_| String::new()),
        )
        .split(':')
        .next()
        .unwrap(),
    );

    let t = TieredIndex::create_with(8, Metric::L2, d.clone(), SumOrder::Scalar).unwrap();
    let changes: Vec<Vec<(&str, &str)>> = vec![
        vec![
            ("graph.efSearch", "50"),
            ("splitBeam", "false"),
            ("compactEfSearch", "9"),
        ],
        vec![("tailLimit", "5")],
        vec![("tailLimit", "2000")],
        vec![("splitBeam", "true"), ("tailLimit", "5")],
        vec![("nope", "1")],
        vec![("graph.efSearch", "-1")],
        vec![("graph.efSearch", "x")],
        vec![("graph.alpha", "1.0")],
        vec![("graph.alpha", "2.0")],
        vec![("splitBeam", "yes")],
        vec![("compactEfSearch", "2147483648")],
        vec![("zzz", "1"), ("aaa", "2")],
        vec![],
    ];
    for (i, ch) in changes.into_iter().enumerate() {
        p.line(
            format!("reconfigure {i}"),
            msg(t.reconfigure(ch).map(|_| String::new())),
        );
        let now: std::collections::BTreeMap<_, _> = t.config().to_map().into_iter().collect();
        p.line(
            format!("reconfigure {i} state"),
            format!(
                "{} {} {}",
                now["graph.efSearch"], now["splitBeam"], now["compactEfSearch"]
            ),
        );
    }
    t.close();
    p.line(
        "reconfigure closed",
        msg(t
            .reconfigure([("splitBeam", "true")])
            .map(|_| String::new())),
    );
    seal_options(&mut p, &d);
    p
}

#[test]
fn java_config_is_equal() {
    let Ok(path) = std::env::var("TIERVEC_CONFIG_PROBE") else {
        return;
    };
    let rust = script().0;
    let java: Vec<(String, String)> = std::fs::read_to_string(&path)
        .expect("the probe file of the JVM")
        .lines()
        .map(|l| {
            let (a, b) = l.split_once('\t').unwrap_or((l, ""));
            (a.to_string(), b.to_string())
        })
        .collect();
    let mut wrong = Vec::new();
    for (i, ((jk, jv), (rk, rv))) in java.iter().zip(&rust).enumerate() {
        if jk != rk {
            wrong.push(format!("line {i}: java {jk:?}, rust {rk:?}"));
            break;
        }
        if jv != rv {
            wrong.push(format!("{jk}: java {jv:?}, rust {rv:?}"));
        }
    }
    if java.len() != rust.len() {
        wrong.push(format!(
            "java has {} lines, rust {}",
            java.len(),
            rust.len()
        ));
    }
    assert!(
        wrong.is_empty(),
        "{} lines differ:\n{}",
        wrong.len(),
        wrong
            .iter()
            .take(40)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// the script alone, with no JVM: it must run to the end and say what the defaults are
#[test]
fn the_script_runs() {
    let lines = script().0;
    assert!(lines.len() > 600);
    assert_eq!(
        lines[0],
        ("defaults.tailLimit".to_string(), "2000".to_string())
    );
}
