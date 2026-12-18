//! The conformance suite of humemai/tiervec#500: SQL scripts (`conformance/*.sql`) run against `vec1` 0.8 (vec1/vec1.c, SQLite 3.55.0,
//! compiled in by build.rs) and against tiervec's virtual table, and the results compared statement by statement.
//!
//! The engines, each on a fresh in-memory database per script, and all of them with the SQL written for `vec1` (`USING vec1(...)`):
//!   vec1     the real `vec1`
//!   tiervec  `tiervec::vtab::register` in this process (the way HumemDB uses it)
//!   ext      the loadable extension (`rust/sqlite-ext`), when the environment variable TIERVEC_EXT_LIB names its shared library; CI sets it
//!
//! What is compared, for each statement of a script:
//!   - a statement that returns rows: the same number of rows, the same columns in order; integers, text and blobs equal; reals within a
//!     relative 1e-5 (the two kernels add in another order). `--@sorted` compares the rows as a set (a query with no ORDER BY).
//!   - a statement that fails: both fail, with the same message after two normalizations: the prefix (`vec1: ` or `tiervec: `) is dropped,
//!     and a `UNIQUE constraint failed: <column>` keeps only its first words (the shadow tables have other names).
//!   - a statement that succeeds and returns no row: both succeed.
//!
//! Directives, as comments on the line before a statement:
//!
//! - `--@differs REASON`: a deliberate difference: both run, nothing is compared, and the pair of results goes in the report
//! - `--@only vec1`: run on `vec1` only (`--@only tiervec`: on tiervec engines only); not compared
//! - `--@sorted`: compare the rows as a set
//!
//! The approximate modes are in `approximate_modes_recall` below: recall against exact search, with a stated bound.
use rusqlite::{Connection, types::ValueRef};
use std::fmt::Write as _;
use std::path::PathBuf;

unsafe extern "C" {
    fn h2h_vec1_init(
        db: *mut rusqlite::ffi::sqlite3,
        err: *mut *mut std::ffi::c_char,
        api: *const std::ffi::c_void,
    ) -> std::ffi::c_int;
}

#[derive(Clone, Debug, PartialEq)]
enum Cell {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

#[derive(Clone, Debug)]
enum Out {
    Done,
    Rows(Vec<Vec<Cell>>),
    Err(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Engine {
    Vec1,
    Tiervec,
    Ext,
}

fn ext_path() -> Option<PathBuf> {
    std::env::var_os("TIERVEC_EXT_LIB").map(PathBuf::from)
}

fn open(e: Engine) -> Connection {
    let c = Connection::open_in_memory().unwrap();
    match e {
        Engine::Vec1 => {
            let mut err = std::ptr::null_mut();
            // SAFETY: the handle is open and owned by `c`; with VEC1_STATIC the API table is not read
            let rc = unsafe { h2h_vec1_init(c.handle(), &mut err, std::ptr::null()) };
            assert_eq!(rc, rusqlite::ffi::SQLITE_OK, "vec1 init");
        }
        Engine::Tiervec => tiervec::vtab::register(&c).unwrap(),
        Engine::Ext => {
            let p = ext_path().expect("TIERVEC_EXT_LIB");
            // SAFETY: loads the extension that this suite is about
            unsafe {
                let _guard = rusqlite::LoadExtensionGuard::new(&c).unwrap();
                c.load_extension(&p, Some("sqlite3_tiervec_init")).unwrap();
            }
        }
    }
    c
}

fn normalize(msg: &str) -> String {
    let mut m = msg;
    while let Some(rest) = m
        .strip_prefix("vec1: ")
        .or_else(|| m.strip_prefix("tiervec: "))
    {
        m = rest;
    }
    match m.find("UNIQUE constraint failed") {
        Some(i) => m[i..].split(':').next().unwrap().to_string(),
        None => m.to_string(),
    }
}

fn error_text(e: &rusqlite::Error) -> String {
    match e {
        rusqlite::Error::SqliteFailure(_, Some(m)) => normalize(m),
        other => normalize(&other.to_string()),
    }
}

fn run(c: &Connection, sql: &str) -> Out {
    let mut st = match c.prepare(sql) {
        Ok(s) => s,
        Err(e) => return Out::Err(error_text(&e)),
    };
    if st.column_count() == 0 {
        return match st.execute([]) {
            Ok(_) => Out::Done,
            Err(e) => Out::Err(error_text(&e)),
        };
    }
    let n = st.column_count();
    let mut rows = match st.query([]) {
        Ok(r) => r,
        Err(e) => return Out::Err(error_text(&e)),
    };
    let mut out = Vec::new();
    loop {
        match rows.next() {
            Ok(Some(r)) => out.push(
                (0..n)
                    .map(|i| match r.get_ref(i).unwrap() {
                        ValueRef::Null => Cell::Null,
                        ValueRef::Integer(v) => Cell::Int(v),
                        ValueRef::Real(v) => Cell::Real(v),
                        ValueRef::Text(t) => Cell::Text(String::from_utf8_lossy(t).into_owned()),
                        ValueRef::Blob(b) => Cell::Blob(b.to_vec()),
                    })
                    .collect(),
            ),
            Ok(None) => break,
            Err(e) => return Out::Err(error_text(&e)),
        }
    }
    Out::Rows(out)
}

fn cell_eq(a: &Cell, b: &Cell) -> bool {
    let num = |c: &Cell| match c {
        Cell::Int(i) => Some(*i as f64),
        Cell::Real(r) => Some(*r),
        _ => None,
    };
    match (a, b) {
        (Cell::Real(_), _) | (_, Cell::Real(_)) => match (num(a), num(b)) {
            (Some(x), Some(y)) => (x - y).abs() <= 1e-5 * x.abs().max(y.abs()) + 1e-9,
            _ => false,
        },
        _ => a == b,
    }
}

fn row_eq(a: &[Cell], b: &[Cell]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| cell_eq(x, y))
}

fn show(o: &Out) -> String {
    let mut s = String::new();
    match o {
        Out::Done => s.push_str("ok"),
        Out::Err(m) => {
            let _ = write!(s, "ERROR {m}");
        }
        Out::Rows(rows) => {
            let _ = write!(s, "{} rows", rows.len());
            for r in rows.iter().take(6) {
                let cells: Vec<String> = r
                    .iter()
                    .map(|c| match c {
                        Cell::Null => "NULL".into(),
                        Cell::Int(i) => i.to_string(),
                        Cell::Real(x) => format!("{x:.6}"),
                        Cell::Text(t) => format!("'{t}'"),
                        Cell::Blob(b) => format!(
                            "x'{}'",
                            b.iter().map(|x| format!("{x:02x}")).collect::<String>()
                        ),
                    })
                    .collect();
                let _ = write!(s, " | {}", cells.join(","));
            }
            if rows.len() > 6 {
                s.push_str(" | ...");
            }
        }
    }
    s
}

fn same(a: &Out, b: &Out, sorted: bool) -> bool {
    match (a, b) {
        (Out::Done, Out::Done) => true,
        (Out::Err(x), Out::Err(y)) => x == y,
        (Out::Rows(x), Out::Rows(y)) => {
            if x.len() != y.len() {
                return false;
            }
            if sorted {
                // each row of one has a distinct match in the other
                let mut used = vec![false; y.len()];
                x.iter().all(
                    |r| match (0..y.len()).find(|&j| !used[j] && row_eq(r, &y[j])) {
                        Some(j) => {
                            used[j] = true;
                            true
                        }
                        None => false,
                    },
                )
            } else {
                x.iter().zip(y).all(|(r, s)| row_eq(r, s))
            }
        }
        _ => false,
    }
}

struct Stmt {
    sql: String,
    line: usize,
    differs: Option<String>,
    only: Option<String>,
    sorted: bool,
}

fn parse(text: &str) -> Vec<Stmt> {
    let mut out = Vec::new();
    let (mut differs, mut only, mut sorted) = (None, None, false);
    let mut cur = String::new();
    let mut start = 0;
    for (n, line) in text.lines().enumerate() {
        let t = line.trim();
        if cur.is_empty() {
            if let Some(d) = t.strip_prefix("--@differs ") {
                differs = Some(d.to_string());
                continue;
            }
            if let Some(o) = t.strip_prefix("--@only ") {
                only = Some(o.to_string());
                continue;
            }
            if t == "--@sorted" {
                sorted = true;
                continue;
            }
            if t.is_empty() || t.starts_with("--") {
                continue;
            }
            start = n + 1;
        }
        cur.push_str(line);
        cur.push('\n');
        if t.ends_with(';') {
            out.push(Stmt {
                sql: cur.trim().to_string(),
                line: start,
                differs: differs.take(),
                only: only.take(),
                sorted: std::mem::take(&mut sorted),
            });
            cur.clear();
        }
    }
    assert!(cur.trim().is_empty(), "a statement without its `;`: {cur}");
    out
}

#[derive(Default)]
struct Totals {
    scripts: usize,
    statements: usize,
    with_rows: usize,
    rows: usize,
    errors: usize,
    differs: Vec<String>,
    only: usize,
}

fn engines() -> Vec<Engine> {
    let mut v = vec![Engine::Tiervec];
    if ext_path().is_some() {
        v.push(Engine::Ext);
    }
    v
}

fn scripts() -> Vec<PathBuf> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("conformance");
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "sql"))
        .collect();
    v.sort();
    v
}

#[test]
fn scripts_agree_with_vec1() {
    let dump = std::env::var_os("CONF_DUMP").is_some();
    let mut totals = Totals::default();
    let mut failures = Vec::new();
    for path in scripts() {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let stmts = parse(&std::fs::read_to_string(&path).unwrap());
        totals.scripts += 1;
        let reference = open(Engine::Vec1);
        let others: Vec<(Engine, Connection)> =
            engines().into_iter().map(|e| (e, open(e))).collect();
        for s in &stmts {
            let only = s.only.as_deref();
            let ref_out = (only != Some("tiervec")).then(|| run(&reference, &s.sql));
            let outs: Vec<(Engine, Out)> = others
                .iter()
                .filter(|_| only != Some("vec1"))
                .map(|(e, c)| (*e, run(c, &s.sql)))
                .collect();
            if only.is_some() {
                totals.only += 1;
                continue;
            }
            let ref_out = ref_out.unwrap();
            totals.statements += 1;
            if let Out::Rows(r) = &ref_out {
                totals.with_rows += 1;
                totals.rows += r.len();
            }
            if matches!(ref_out, Out::Err(_)) {
                totals.errors += 1;
            }
            for (e, o) in &outs {
                if dump {
                    println!(
                        "{name}:{} {e:?}\n   sql   {}\n   vec1  {}\n   tier  {}",
                        s.line,
                        s.sql.replace('\n', " "),
                        show(&ref_out),
                        show(o)
                    );
                }
                if let Some(why) = &s.differs {
                    totals.differs.push(format!(
                        "{name}:{} ({e:?}) {why}\n      {}\n      vec1:    {}\n      tiervec: {}",
                        s.line,
                        s.sql.replace('\n', " "),
                        show(&ref_out),
                        show(o)
                    ));
                } else if !same(&ref_out, o, s.sorted) {
                    failures.push(format!(
                        "{name}:{} ({e:?})\n      {}\n      vec1:    {}\n      tiervec: {}",
                        s.line,
                        s.sql.replace('\n', " "),
                        show(&ref_out),
                        show(o)
                    ));
                }
            }
        }
    }
    println!(
        "conformance: {} scripts, {} statements compared ({} return rows, {} rows in all, {} fail on both), {} deliberate differences, {} statements for one engine only; engines: {:?}",
        totals.scripts,
        totals.statements,
        totals.with_rows,
        totals.rows,
        totals.errors,
        totals.differs.len() / engines().len(),
        totals.only,
        engines()
    );
    for d in &totals.differs {
        println!("DIFFERS {d}");
    }
    assert!(totals.statements > 0);
    assert!(
        failures.is_empty(),
        "{} differences:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Recall at 10 against the exact answer (vec1's flat search), on clustered data: vec1's IVF index (a model from `vec1_train`) and
/// tiervec's graph index (`{index:"graph"}`), at three values of `nprobe`. The bound for tiervec is stated here and asserted; vec1's
/// figure is printed for the comparison. The same test checks the rows of an open transaction: both search them at once, also in an
/// index built by a rebuild (in vec1 0.8 on SQLite 3.55.0 as well as in tiervec), so the transaction visibility the issue lists as a
/// difference is none that was found; the check stays so that a change in either engine shows.
#[test]
fn approximate_modes_recall() {
    const N: usize = 3000;
    const DIM: usize = 16;
    const QUERIES: usize = 100;
    const K: usize = 10;
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1u64 << 53) as f64
    };
    let centers: Vec<Vec<f64>> = (0..20)
        .map(|_| (0..DIM).map(|_| next() * 100.0).collect())
        .collect();
    let mut point = |c: usize| -> String {
        let v: Vec<String> = centers[c]
            .iter()
            .map(|x| format!("{:.3}", x + (next() - 0.5) * 8.0))
            .collect();
        format!("[{}]", v.join(","))
    };
    let rows: Vec<String> = (0..N).map(|i| point(i % 20)).collect();
    let queries: Vec<String> = (0..QUERIES).map(|i| point(i % 20)).collect();

    let load = |c: &Connection| {
        c.execute_batch("CREATE VIRTUAL TABLE t USING vec1(vector)")
            .unwrap();
        c.execute_batch("BEGIN").unwrap();
        let mut st = c
            .prepare("INSERT INTO t(vector) VALUES (vec1_from_json(?1))")
            .unwrap();
        for r in &rows {
            st.execute([r]).unwrap();
        }
        drop(st);
        c.execute_batch("COMMIT").unwrap();
    };
    let ids = |c: &Connection, q: &str, nprobe: f64| -> Vec<i64> {
        let mut st = c
            .prepare(&format!(
                "SELECT rowid FROM t(vec1_from_json(?1), '{{K:{K}, nprobe:{nprobe:?}}}')"
            ))
            .unwrap();
        st.query_map([q], |r| r.get(0))
            .unwrap()
            .map(|x| x.unwrap())
            .collect()
    };
    let recall = |c: &Connection, nprobe: f64, truth: &[Vec<i64>]| -> f64 {
        let mut hit = 0;
        for (q, t) in queries.iter().zip(truth) {
            let got = ids(c, q, nprobe);
            let distinct: std::collections::BTreeSet<i64> = got.iter().copied().collect();
            assert_eq!(distinct.len(), got.len(), "a search returned an id twice");
            hit += distinct.iter().filter(|g| t.contains(g)).count();
        }
        hit as f64 / (QUERIES * K) as f64
    };

    let v = open(Engine::Vec1);
    load(&v);
    let truth: Vec<Vec<i64>> = queries.iter().map(|q| ids(&v, q, 0.999)).collect();
    let model: Vec<u8> = v
        .query_row(
            "SELECT vec1_train(vector, '{nbucket:32, codesize:0, quantizer:\"none\"}') FROM t",
            [],
            |r| r.get(0),
        )
        .unwrap();
    v.execute("INSERT INTO t(cmd, arg) VALUES ('rebuild', ?1)", [&model])
        .unwrap();

    let t = open(Engine::Tiervec);
    load(&t);
    t.execute_batch("INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"graph\"}')")
        .unwrap();
    println!("recall@{K} on {N} clustered rows, dim {DIM}, {QUERIES} queries (truth: vec1 flat)");
    println!("  nprobe   vec1 IVF (32 buckets)   tiervec graph   bound");
    for (nprobe, bound) in [(0.05, 0.90), (0.25, 0.97), (0.999, 0.999)] {
        let rv = recall(&v, nprobe, &truth);
        let rt = recall(&t, nprobe, &truth);
        println!("  {nprobe:<6}   {rv:<21.4}   {rt:<13.4}   >= {bound}");
        assert!(
            rt >= bound,
            "tiervec graph recall {rt} at nprobe {nprobe} is below {bound}"
        );
    }

    // the open transaction: a row written in it
    let probe = "SELECT rowid FROM t(vec1_from_json('[500,500,500,500,500,500,500,500,500,500,500,500,500,500,500,500]'), '{K:1, nprobe:0.999}')";
    let row = "INSERT INTO t(rowid, vector) VALUES (100000, vec1_from_json('[500,500,500,500,500,500,500,500,500,500,500,500,500,500,500,500]'))";
    let first = |c: &Connection| c.query_row(probe, [], |r| r.get::<_, i64>(0)).unwrap();
    for (name, c) in [("vec1 IVF", &v), ("tiervec graph", &t)] {
        c.execute_batch("BEGIN").unwrap();
        c.execute_batch(row).unwrap();
        let inside = first(c);
        c.execute_batch("COMMIT").unwrap();
        let after = first(c);
        println!(
            "  own transaction, nearest row to the new one: {name}: inside {inside}, after commit {after}"
        );
        assert_eq!(after, 100000);
        assert_eq!(
            inside, 100000,
            "{name} searches the rows of the open transaction"
        );
    }
}

/// A graph `rebuild` or `maintain` that fails after it wrote, in an explicit transaction whose host catches the error and commits: the
/// table keeps its settings and rows, and a search must still equal the exact answer, then and after the commit, and the statements must
/// then run (SQLite has no statement journal for a one-row statement, so the module heals the index itself; see `Tab::heal`). The fault is a trigger on the image table
/// of the index that raises on the first insert, which fires after the new segment row and the manifest were written. Run on the module in
/// this process and, when `TIERVEC_EXT_LIB` is set, on the loadable extension.
#[test]
fn a_failed_rebuild_or_maintain_leaves_the_index_as_it_was() {
    let mut engines = vec![Engine::Tiervec];
    if ext_path().is_some() {
        engines.push(Engine::Ext);
    }
    for e in engines {
        let c = open(e);
        let point = |i: i64| {
            format!(
                "[{},{},{},{}]",
                (i * 37) % 101,
                (i * 53) % 103,
                (i * 71) % 107,
                (i * 11) % 97
            )
        };
        c.execute_batch("CREATE VIRTUAL TABLE t USING vec1(vector, tag)")
            .unwrap();
        c.execute_batch("BEGIN").unwrap();
        for i in 1..=60 {
            c.execute(
                "INSERT INTO t(rowid, vector, tag) VALUES (?1, vec1_from_json(?2), ?3)",
                rusqlite::params![i, point(i), i % 3],
            )
            .unwrap();
        }
        c.execute_batch("COMMIT").unwrap();
        c.execute_batch("INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"graph\"}')")
            .unwrap();
        c.execute_batch(
            "INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"graph\", distance:\"l2\"}')",
        )
        .unwrap();
        let state = |c: &Connection| -> String {
            // the settings of the table and its rows: a failed statement heals the index (empty segments, every row in the exact tail), so the
            // manifest and the segments differ from before, and the answers do not
            c.query_row(
                "SELECT (SELECT dim || ',' || dist || ',' || mode FROM t_tv_conf) || ' ' || (SELECT count(*) FROM t)",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        let answers = |c: &Connection, exact: bool| -> Vec<Vec<i64>> {
            (100..120)
                .map(|i| {
                    let sql = if exact {
                        format!("SELECT rowid FROM t ORDER BY vec1_l2_distance(vector, vec1_from_json('{}')), rowid LIMIT 10", point(i))
                    } else {
                        format!("SELECT rowid FROM t(vec1_from_json('{}'), '{{K:10, nprobe:0.999}}')", point(i))
                    };
                    let mut st = c.prepare(&sql).unwrap();
                    let mut ids: Vec<i64> = st.query_map([], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect();
                    ids.sort();
                    ids
                })
                .collect()
        };
        // rows in the tail, so that `maintain` has a segment to write; and an update of a sealed row
        c.execute_batch("BEGIN").unwrap();
        for i in 61..=80 {
            c.execute(
                "INSERT INTO t(rowid, vector, tag) VALUES (?1, vec1_from_json(?2), ?3)",
                rusqlite::params![i, point(i), i % 3],
            )
            .unwrap();
        }
        c.execute(
            "UPDATE t SET vector = vec1_from_json(?1) WHERE rowid = 5",
            [point(500)],
        )
        .unwrap();
        let before = state(&c);
        let rows = |c: &Connection| -> String {
            let mut st = c
                .prepare("SELECT rowid, vec1_to_json(vector), tag FROM t ORDER BY rowid")
                .unwrap();
            let v: Vec<String> = st
                .query_map([], |r| {
                    Ok(format!(
                        "{}:{}:{:?}",
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<i64>>(2)?
                    ))
                })
                .unwrap()
                .map(|x| x.unwrap())
                .collect();
            v.join(";")
        };
        let rows_before = rows(&c);
        assert_eq!(
            answers(&c, false),
            answers(&c, true),
            "{e:?}: before the fault"
        );
        c.execute_batch(
            "CREATE TRIGGER boom BEFORE INSERT ON t_tv_img BEGIN SELECT RAISE(ABORT, 'boom'); END",
        )
        .unwrap();
        for sql in [
            "INSERT INTO t(cmd) VALUES ('maintain')",
            "INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"graph\", distance:\"cos\"}')",
            "INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"graph\"}')",
        ] {
            let err = c.execute_batch(sql).unwrap_err().to_string();
            assert!(err.contains("boom"), "{e:?}: {sql}: {err}");
            assert_eq!(
                state(&c),
                before,
                "{e:?}: {sql}: state after the failed statement"
            );
            assert_eq!(
                rows(&c),
                rows_before,
                "{e:?}: {sql}: rows after the failed statement"
            );
            assert_eq!(
                answers(&c, false),
                answers(&c, true),
                "{e:?}: {sql}: search after the failed statement"
            );
        }
        // the host caught the errors and commits
        c.execute_batch("DROP TRIGGER boom").unwrap();
        c.execute_batch("COMMIT").unwrap();
        assert_eq!(state(&c), before, "{e:?}: after the commit");
        assert_eq!(rows(&c), rows_before, "{e:?}: rows after the commit");
        assert_eq!(
            answers(&c, false),
            answers(&c, true),
            "{e:?}: after the commit"
        );
        // and the statements then run: the index is whole
        c.execute_batch("INSERT INTO t(cmd) VALUES ('maintain')")
            .unwrap();
        assert_eq!(
            answers(&c, false),
            answers(&c, true),
            "{e:?}: after maintain"
        );
        c.execute_batch(
            "INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"graph\", distance:\"cos\"}')",
        )
        .unwrap();
        c.execute_batch(
            "INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:\"graph\", distance:\"l2\"}')",
        )
        .unwrap();
        assert_eq!(
            answers(&c, false),
            answers(&c, true),
            "{e:?}: after rebuild"
        );
    }
}
