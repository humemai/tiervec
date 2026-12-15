//! The cross-implementation test (issue #71): Java has written index directories and segment files and recorded what its searches
//! returned; this reads the same files and must return the same ids with the same score bits. It also damages copies of the files and
//! expects them to be refused. `rust/README.md` says how to write the files.

#![cfg(not(any(loom, shuttle)))]

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use tiervec::{
    Error, Hit, IdFilter, Scratch, SealedIndex, SearchParams, Segment, SegmentInfo, SumOrder,
};

struct Set(HashSet<i64>);

impl IdFilter for Set {
    fn allows(&self, id: i64) -> bool {
        self.0.contains(&id)
    }
    fn allowed_count(&self) -> Option<u64> {
        Some(self.0.len() as u64)
    }
}

fn filter(spec: &str) -> Option<Box<dyn IdFilter>> {
    let parts: Vec<&str> = spec.split(':').collect();
    let number = |s: &str| s.parse::<i64>().expect("a number in a filter");
    match parts.as_slice() {
        ["none"] => None,
        ["eq", m, r] => {
            let (m, r) = (number(m), number(r));
            Some(Box::new(move |id: i64| id.rem_euclid(m) == r))
        }
        ["ne", m, r] => {
            let (m, r) = (number(m), number(r));
            Some(Box::new(move |id: i64| id.rem_euclid(m) != r))
        }
        ["set", ids] => Some(Box::new(Set(ids.split(';').map(number).collect()))),
        _ => panic!("unknown filter {spec}"),
    }
}

fn bits(hex: &str) -> f32 {
    f32::from_bits(u32::from_str_radix(hex, 16).expect("float bits"))
}

fn shown(hits: &[Hit]) -> String {
    hits.iter()
        .map(|h| format!("{}:{:x}", h.id, h.score.to_bits()))
        .collect::<Vec<_>>()
        .join(",")
}

enum Case {
    Tier(SealedIndex),
    Graph(Box<Segment>),
}

#[test]
#[ignore = "needs the files that rust/interop/java writes; see rust/README.md"]
fn rust_returns_what_java_returns() {
    let root = PathBuf::from(
        std::env::var("TIERVEC_INTEROP_DIR")
            .expect("set TIERVEC_INTEROP_DIR to the directory that Java wrote"),
    );
    let text = fs::read_to_string(root.join("expected.tsv")).expect("expected.tsv");
    let mut lines = text.lines();
    let lanes = lines
        .next()
        .and_then(|l| l.strip_prefix("lanes\t"))
        .expect("the line with the lanes");
    let order = match lanes {
        "0" => SumOrder::Scalar,
        "4" => SumOrder::Lanes4,
        "8" => SumOrder::Lanes8,
        "16" => SumOrder::Lanes16,
        other => panic!("no summation order for {other} float lanes"),
    };
    // set for a JVM with default flags: the order that the crate picks on its own must be the one of that JVM
    if std::env::var_os("TIERVEC_INTEROP_DEFAULT_JVM").is_some() {
        assert_eq!(
            SumOrder::jvm_default(),
            order,
            "the default order of the crate is not the one of this JVM"
        );
    }

    let mut scratch = Scratch::new();
    let mut case: Option<(String, Case)> = None;
    let (mut tiers, mut graphs, mut searches, mut filtered, mut hits, mut refused) =
        (0, 0, 0, 0, 0, 0);
    let mut wrong = Vec::new();
    let mut first_tier = None;
    for line in lines {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.as_slice() {
            ["case", kind, name] => {
                let at = root.join(name);
                let opened = match *kind {
                    "tier" | "empty" => {
                        tiers += 1;
                        if *kind == "tier" {
                            first_tier.get_or_insert(at.clone());
                        }
                        Some(Case::Tier(
                            SealedIndex::open_with(&at, order)
                                .unwrap_or_else(|e| panic!("{name}: {e}")),
                        ))
                    }
                    "graph" => {
                        graphs += 1;
                        Some(Case::Graph(Box::new(
                            Segment::load_with(&at, order)
                                .unwrap_or_else(|e| panic!("{name}: {e}")),
                        )))
                    }
                    "tail" => {
                        match SealedIndex::open_with(&at, order) {
                            Err(Error::Unsupported(message)) => {
                                assert!(message.contains("tail of 1 rows"), "{message}")
                            }
                            other => panic!(
                                "a directory with a tail must be refused, got {:?}",
                                other.map(|i| i.len())
                            ),
                        }
                        refused += 1;
                        None
                    }
                    other => panic!("unknown case {other}"),
                };
                case = opened.map(|c| (name.to_string(), c));
            }
            ["q", k, ef, scan_below, spec, query, expected] => {
                let (name, case) = case.as_ref().expect("a case before its searches");
                let query: Vec<f32> = query.split(',').map(bits).collect();
                let allow = filter(spec);
                let mut params = SearchParams::new(k.parse().expect("k"), ef.parse().expect("ef"))
                    .scan_below(scan_below.parse().expect("scan below"));
                if let Some(allow) = &allow {
                    params = params.filter(allow.as_ref());
                    filtered += 1;
                }
                let found = match case {
                    Case::Tier(index) => index.search(&query, &params, &mut scratch),
                    Case::Graph(segment) => segment.search(&query, &params, &mut scratch),
                }
                .unwrap_or_else(|e| panic!("{name}: {e}"));
                searches += 1;
                hits += found.len();
                if shown(&found) != *expected {
                    wrong.push(format!(
                        "{name} k={k} ef={ef} scanBelow={scan_below} filter={spec}\n  java {expected}\n  rust {}",
                        shown(&found)
                    ));
                }
            }
            _ => panic!("unknown line: {line}"),
        }
    }
    println!(
        "{order:?}: {tiers} index directories, {graphs} segment files alone, {searches} searches ({filtered} filtered), {hits} hits, {} differ",
        wrong.len()
    );
    assert!(
        wrong.is_empty(),
        "{} of {searches} searches differ from Java:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(5)].join("\n")
    );
    assert!(
        tiers > 20
            && graphs > 5
            && searches > 1500
            && filtered > 500
            && hits > 10_000
            && refused == 1,
        "the files cover too little"
    );

    damaged_copies_are_refused(
        &first_tier.expect("a tier case"),
        &root.join("damaged"),
        order,
    );
}

/// Walk first (issue #298, the default plan): on every segment file alone, per query of its cases and per filter, the search with
/// walk first at 0.02 returns the hits of the search at 0 when its walk ends, with the same filter calls (it ended within its budget)
/// or those of the sample more (it went on after the sample), and the hits of the search at 0.02 without walk first when the sample
/// sends it to the scan: a walk that has not ended falls back to the exact scan. All three happen. A search with the default
/// parameters is that same plan, with the same hits and filter calls.
#[test]
#[ignore = "needs the files that rust/interop/java writes; see rust/README.md"]
fn walk_first_returns_the_hits_of_the_walk_or_of_the_scan() {
    let root = PathBuf::from(
        std::env::var("TIERVEC_INTEROP_DIR")
            .expect("set TIERVEC_INTEROP_DIR to the directory that Java wrote"),
    );
    let text = fs::read_to_string(root.join("expected.tsv")).expect("expected.tsv");
    let mut scratch = Scratch::new();
    let mut segment: Option<(String, Segment)> = None;
    let (mut ended, mut went_on, mut scanned) = (0usize, 0usize, 0usize);
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.as_slice() {
            ["case", kind, name] => {
                segment = (*kind == "graph").then(|| {
                    let at = root.join(name);
                    let loaded = Segment::load(&at).unwrap_or_else(|e| panic!("{name}: {e}"));
                    (name.to_string(), loaded)
                });
            }
            ["q", k, ef, _, _, query, _] => {
                let Some((name, segment)) = &segment else {
                    continue;
                };
                let query: Vec<f32> = query.split(',').map(bits).collect();
                let (k, ef): (usize, usize) = (k.parse().expect("k"), ef.parse().expect("ef"));
                let n = segment.info().n as u64;
                for m in [2i64, 20, 100, 1000] {
                    let calls = std::cell::Cell::new(0u64);
                    let allow = |id: i64| {
                        calls.set(calls.get() + 1);
                        id.rem_euclid(m) == 0
                    };
                    let mut run = |params: SearchParams| {
                        calls.set(0);
                        let hits = segment
                            .search(&query, &params, &mut scratch)
                            .unwrap_or_else(|e| panic!("{name}: {e}"));
                        (shown(&hits), calls.get())
                    };
                    let base = SearchParams::new(k, ef).filter(&allow);
                    let (off, c0) = run(base.scan_below(0.0).walk_first(false));
                    let (plain, cs) = run(base.scan_below(0.02).walk_first(false));
                    let (on, cw) = run(base.scan_below(0.02).walk_first(true));
                    let (default, cd) = run(base);
                    assert!(
                        default == on && cd == cw,
                        "{name} k={k} ef={ef} 1/{m}: the default plan is walk first at 0.02: {cd} filter calls against {cw}\n  default {default}\n  walk first {on}"
                    );
                    if on == off && cw == c0 {
                        ended += 1;
                    } else if on == off && cw == c0 + n.min(256) {
                        went_on += 1;
                    } else if on == plain && cw > cs && cs >= n {
                        scanned += 1;
                    } else {
                        panic!(
                            "{name} k={k} ef={ef} 1/{m}: {cw} filter calls against {c0} at 0 and {cs} at 0.02\n  walk first {on}\n  at 0 {off}\n  at 0.02 {plain}"
                        );
                    }
                }
            }
            _ => {}
        }
    }
    println!(
        "walk first: {ended} walks ended within the budget, {went_on} went on after the sample, {scanned} fell back to the scan"
    );
    assert!(
        ended > 0 && went_on > 0 && scanned > 0,
        "walk first takes all three ways: {ended} / {went_on} / {scanned}"
    );
}

fn copy(from: &Path, to: &Path) {
    let _ = fs::remove_dir_all(to);
    fs::create_dir_all(to).expect("make a directory");
    for entry in fs::read_dir(from).expect("list a directory") {
        let entry = entry.expect("an entry");
        fs::copy(entry.path(), to.join(entry.file_name())).expect("copy a file");
    }
}

fn expect_corrupt(dir: &Path, order: SumOrder, section: &str, what: &str) {
    match SealedIndex::open_with(dir, order) {
        Err(Error::Corrupt { section: found, .. }) => {
            // a candidate manifest that fails is reported by the first failure, which names the damaged part
            assert_eq!(found, section, "{what}");
        }
        other => panic!(
            "{what}: expected a refusal, got {:?}",
            other.map(|i| i.len())
        ),
    }
}

fn damaged_copies_are_refused(good: &Path, work: &Path, order: SumOrder) {
    let files: Vec<String> = fs::read_dir(good)
        .expect("list")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    let one = |prefix: &str| {
        files
            .iter()
            .filter(|f| f.starts_with(prefix))
            .min()
            .expect(prefix)
            .clone()
    };
    let (segment, manifest) = (one("seg-"), one("manifest-"));
    let info = SegmentInfo::inspect(good.join(&segment)).expect("a good segment");

    let flip = |file: &str, at: u64, section: &str| {
        copy(good, work);
        let mut bytes = fs::read(work.join(file)).expect("read");
        bytes[at as usize] ^= 0x10;
        fs::write(work.join(file), bytes).expect("write");
        expect_corrupt(work, order, section, &format!("byte {at} of {file}"));
    };
    let names = [
        "IDS", "VERS", "BYID", "VEC", "LEVEL", "L0_OFF", "L0_EDGES", "UP_IDX", "UP_OFF", "UP_EDGES",
    ];
    for s in info.sections.iter().filter(|s| s.length > 0) {
        flip(
            &segment,
            s.offset + s.length / 2,
            names[usize::from(s.id) - 1],
        );
    }
    flip(&segment, 24, "HEADER");
    flip(&segment, info.file_length - 40, "FOOTER");
    flip(&segment, info.file_length - 32, "LOCATOR");
    // the tombstones follow the manifest part inside the generation file
    let generation = fs::read(good.join(&manifest)).expect("read");
    let tombstones = u64::from(u32::from_le_bytes(generation[12..16].try_into().unwrap())) + 4;
    flip(&manifest, tombstones + 30, "TOMBSTONES");
    flip(&manifest, 40, "MANIFEST");

    copy(good, work);
    let bytes = fs::read(work.join(&segment)).expect("read");
    fs::write(work.join(&segment), &bytes[..bytes.len() - 1]).expect("write");
    expect_corrupt(work, order, "LOCATOR", "a segment cut short by one byte");

    copy(good, work);
    fs::remove_file(work.join(&segment)).expect("remove");
    expect_corrupt(work, order, "MANIFEST", "a missing segment");

    copy(good, work);
    fs::remove_file(work.join(&manifest)).expect("remove");
    assert!(
        matches!(
            SealedIndex::open_with(work, order),
            Err(Error::NoManifest(_))
        ),
        "a directory without a manifest"
    );
    fs::remove_dir_all(work).expect("clean up");
}
