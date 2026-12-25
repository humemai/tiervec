//! Centered SQ8 codes (`graph.sq8Centered`, docs/SEGMENT-FORMAT.md, "Centered SQ8 codes", issue #779): a sealed segment codes its rows after
//! the mean of the segment is subtracted. What is checked: the scores of the codes against the exact ones for every metric, save and open,
//! seals, merges of both modes, deletes and updates, the mean section, and that the flag off writes no mean.

#![cfg(not(any(loom, shuttle)))]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use tiervec::{
    Config, Error, MergeMode, Metric, Scratch, SearchParams, Segment, SegmentInfo, SumOrder,
    TieredIndex, VectorStorage,
};

const DIM: usize = 32;
const SQ8_MEAN: u16 = 17;
const METRICS: [Metric; 3] = [Metric::Cosine, Metric::Dot, Metric::L2];

/// rows with a few large values in the same dimensions of every row, which set the step of the uncentered codes
fn vector(id: i64) -> Vec<f32> {
    let mut x = (id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    (0..DIM)
        .map(|j| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let noise = (x >> 40) as f32 / (1u64 << 24) as f32 - 0.5;
            match j {
                0 => 6.0 + 0.1 * noise,
                1 => -5.0 + 0.1 * noise,
                _ => noise,
            }
        })
        .collect()
}

fn config(centered: bool, only: bool) -> Config {
    let mut c = Config::defaults();
    c.graph.m = 8;
    c.graph.ef_construction = 64;
    c.graph.sq8 = true;
    c.graph.sq8_only = only;
    c.graph.sq8_centered = Some(centered);
    c.build_threads = 1;
    c.small_limit = 0;
    c.vector_storage = VectorStorage::Heap;
    c
}

fn exact(metric: Metric, q: &[f32], v: &[f32]) -> f64 {
    let dot = |a: &[f32], b: &[f32]| -> f64 {
        a.iter()
            .zip(b)
            .map(|(&x, &y)| f64::from(x) * f64::from(y))
            .sum()
    };
    match metric {
        Metric::Dot => dot(q, v),
        Metric::Cosine => dot(q, v) / (dot(q, q).sqrt() * dot(v, v).sqrt()),
        Metric::L2 => -q
            .iter()
            .zip(v)
            .map(|(&x, &y)| (f64::from(x) - f64::from(y)).powi(2))
            .sum::<f64>(),
    }
}

fn hits(t: &TieredIndex, q: &[f32], k: usize) -> Vec<(i64, u32)> {
    t.search(
        q,
        &SearchParams::new(k, 2000).compact_ef(2000),
        &mut Scratch::new(),
    )
    .unwrap()
    .iter()
    .map(|h| (h.id, h.score.to_bits()))
    .collect()
}

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tiervec-sq8mean-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn segment_files(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "tvs"))
        .collect();
    out.sort();
    out
}

fn section_bytes(path: &Path, id: u16) -> Option<Vec<u8>> {
    let info = SegmentInfo::inspect(path).unwrap();
    let s = info.section(id)?;
    let all = fs::read(path).unwrap();
    Some(all[s.offset as usize..(s.offset + s.length) as usize].to_vec())
}

#[test]
fn the_flag_needs_sq8_and_is_in_the_fingerprint_only_when_set() {
    let mut c = Config::defaults();
    c.graph.sq8_centered = Some(true);
    assert!(c.validate().is_err());
    c.graph.sq8 = true;
    assert!(c.validate().is_ok());
    let text = c.fingerprint(8, Metric::L2).unwrap().text;
    assert!(
        text.ends_with(";graph.sq8Centered=true;layer0=csr"),
        "{text}"
    );
    c.graph.sq8_centered = Some(false);
    assert!(
        !c.fingerprint(8, Metric::L2)
            .unwrap()
            .text
            .contains("Centered")
    );
    let c = Config::from_map([("graph.sq8", "true"), ("graph.sq8Centered", "true")]).unwrap();
    assert_eq!(c.graph.sq8_centered, Some(true));
    assert!(Config::from_map([("graph.sq8Centered", "true")]).is_err());
}

/// every score of a codes-only segment is a code score: it is close to the exact one, and closer than without the mean
#[test]
fn centered_code_scores_are_close_to_the_exact_ones() {
    let n = 600;
    for metric in METRICS {
        let mut worst = [0.0f64; 2];
        for (at, centered) in [false, true].into_iter().enumerate() {
            let t = TieredIndex::create_with(DIM, metric, config(centered, true), SumOrder::Scalar)
                .unwrap();
            for id in 0..n {
                t.add(id, &vector(id)).unwrap();
            }
            assert!(t.seal_now().unwrap());
            let mut error = 0.0;
            for qid in 0..20 {
                let q = vector(1_000_000 + qid);
                let found = hits(&t, &q, 50);
                assert_eq!(found.len(), 50, "{metric:?} centered={centered}");
                for (id, bits) in found {
                    let want = exact(metric, &q, &vector(id));
                    error += (f64::from(f32::from_bits(bits)) - want).abs();
                }
            }
            worst[at] = error / 1000.0;
        }
        assert!(
            worst[1] * 2.0 < worst[0],
            "{metric:?}: mean error {} with the mean, {} without",
            worst[1],
            worst[0]
        );
    }
}

/// a rescored search returns exact scores, finds the best rows, and answers the same after a save and an open; the file has the mean
#[test]
fn a_saved_and_opened_index_answers_the_same() {
    let n = 800;
    for metric in METRICS {
        for only in [false, true] {
            let dir = scratch_dir(&format!("open-{metric:?}-{only}"));
            let t = TieredIndex::create_with(DIM, metric, config(true, only), SumOrder::Scalar)
                .unwrap();
            for id in 0..n {
                t.add(id, &vector(id)).unwrap();
            }
            assert!(t.seal_now().unwrap());
            let queries: Vec<Vec<f32>> = (0..10).map(|i| vector(2_000_000 + i)).collect();
            let before: Vec<_> = queries.iter().map(|q| hits(&t, q, 10)).collect();
            t.checkpoint(&dir).unwrap();
            t.close();
            let files = segment_files(&dir);
            assert_eq!(files.len(), 1);
            let info = SegmentInfo::inspect(&files[0]).unwrap();
            assert_eq!(info.minor, 4);
            let mean = info.section(SQ8_MEAN).expect("the mean");
            assert_eq!((mean.count, mean.flags), (DIM as u64, 1));
            let back = TieredIndex::open_with(&dir, config(true, only), SumOrder::Scalar).unwrap();
            let after: Vec<_> = queries.iter().map(|q| hits(&back, q, 10)).collect();
            assert_eq!(before, after, "{metric:?} only={only}");
            // the segment read alone writes the bytes that it was read from
            let seg = Segment::load_with(&files[0], SumOrder::Scalar).unwrap();
            let again = dir.join("again.tvs");
            seg.write(&again).unwrap();
            assert_eq!(fs::read(&again).unwrap(), fs::read(&files[0]).unwrap());
            back.close();
            let _ = fs::remove_dir_all(&dir);
        }
    }
}

#[test]
fn a_damaged_mean_is_corrupt_and_the_flag_off_writes_none() {
    let dir = scratch_dir("damaged");
    for centered in [false, true] {
        let t =
            TieredIndex::create_with(DIM, Metric::L2, config(centered, false), SumOrder::Scalar)
                .unwrap();
        for id in 0..300 {
            t.add(id, &vector(id)).unwrap();
        }
        assert!(t.seal_now().unwrap());
        let at = dir.join(format!("{centered}"));
        t.checkpoint(&at).unwrap();
        t.close();
        let file = segment_files(&at).remove(0);
        let info = SegmentInfo::inspect(&file).unwrap();
        if !centered {
            assert!(info.section(SQ8_MEAN).is_none());
            assert_eq!(info.minor, 0);
            continue;
        }
        let offset = info.section(SQ8_MEAN).unwrap().offset as usize;
        let mut bytes = fs::read(&file).unwrap();
        bytes[offset + 5] ^= 1;
        fs::write(&file, bytes).unwrap();
        match Segment::load_with(&file, SumOrder::Scalar) {
            Err(Error::Corrupt { .. }) => {}
            Err(e) => panic!("{e}"),
            Ok(_) => panic!("a damaged mean loaded"),
        }
        let err = Segment::load_with(&file, SumOrder::Scalar)
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("SQ8_MEAN"), "{err}");
    }
    let _ = fs::remove_dir_all(&dir);
}

/// seals, deletes, updates and merges of both modes: a wide search finds every live row with the score of its current vector. An insert merge
/// keeps the mean of the segment that it copies; a rebuild takes a new one
#[test]
fn merges_of_both_modes_keep_the_rows_and_an_insert_merge_keeps_the_mean() {
    for metric in METRICS {
        for mode in [MergeMode::Rebuild, MergeMode::Insert] {
            let dir = scratch_dir(&format!("merge-{metric:?}-{mode:?}"));
            let mut cfg = config(true, false);
            cfg.merge_mode = mode;
            cfg.merge_trigger_ratio = 0.0;
            cfg.max_segments = 1;
            let t = TieredIndex::create_with(DIM, metric, cfg.clone(), SumOrder::Scalar).unwrap();
            let mut live: BTreeMap<i64, i64> = BTreeMap::new();
            for id in 0..600 {
                t.add(id, &vector(id)).unwrap();
                live.insert(id, id);
            }
            assert!(t.seal_now().unwrap());
            let first = dir.join("first");
            t.checkpoint(&first).unwrap();
            let kept = section_bytes(&segment_files(&first)[0], SQ8_MEAN).unwrap();
            // rows far from the first ones, so that the mean of all rows is another one
            for id in 600..700 {
                t.add(id, &vector(id).iter().map(|x| x + 1.0).collect::<Vec<_>>())
                    .unwrap();
                live.insert(id, -id);
            }
            assert!(t.seal_now().unwrap());
            for id in (0..700).step_by(11) {
                assert!(t.delete(id).unwrap());
                live.remove(&id);
            }
            for id in (1..700).step_by(13) {
                if live.contains_key(&id) {
                    t.add(id, &vector(id + 10_000)).unwrap();
                    live.insert(id, id + 10_000);
                }
            }
            t.seal_now().unwrap();
            assert!(t.merge_now().unwrap());
            assert_eq!(t.segment_count(), 1);
            let second = dir.join("second");
            t.checkpoint(&second).unwrap();
            let mean = section_bytes(&segment_files(&second)[0], SQ8_MEAN).unwrap();
            assert_eq!(
                mean == kept,
                mode == MergeMode::Insert,
                "{metric:?} {mode:?}"
            );
            for (&id, &seed) in &live {
                let v = if seed < 0 {
                    vector(-seed).iter().map(|x| x + 1.0).collect()
                } else {
                    vector(seed)
                };
                let found = hits(&t, &v, if metric == Metric::Dot { 700 } else { 5 });
                let (_, bits) = found
                    .iter()
                    .find(|h| h.0 == id)
                    .unwrap_or_else(|| panic!("{metric:?} {mode:?}: {id} is not found"));
                let want = exact(metric, &v, &v);
                assert!(
                    (f64::from(f32::from_bits(*bits)) - want).abs() < 1e-4 * want.abs().max(1.0)
                );
            }
            assert_eq!(t.len(), live.len());
            t.close();
            let _ = fs::remove_dir_all(&dir);
        }
    }
}

/// a directory written without the flag opens with it: its segment stays as it is, and the next seal is centered
#[test]
fn an_old_directory_opens_with_the_flag() {
    let dir = scratch_dir("old");
    let t =
        TieredIndex::create_with(DIM, Metric::L2, config(false, false), SumOrder::Scalar).unwrap();
    for id in 0..300 {
        t.add(id, &vector(id)).unwrap();
    }
    assert!(t.seal_now().unwrap());
    t.checkpoint(&dir).unwrap();
    t.close();
    let t = TieredIndex::open_with(&dir, config(true, false), SumOrder::Scalar).unwrap();
    for id in 300..600 {
        t.add(id, &vector(id)).unwrap();
    }
    assert!(t.seal_now().unwrap());
    t.checkpoint(&dir).unwrap();
    let means: Vec<bool> = segment_files(&dir)
        .iter()
        .map(|f| SegmentInfo::inspect(f).unwrap().section(SQ8_MEAN).is_some())
        .collect();
    assert_eq!(means, [false, true]);
    for id in [5, 405] {
        assert_eq!(hits(&t, &vector(id), 1)[0].0, id);
    }
    t.close();
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(feature = "sqlite")]
mod sqlite {
    use super::*;
    use rusqlite::Connection;
    use tiervec::SqliteIndex;

    fn blob(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    fn create(conn: &Connection, host: bool, metric: Metric, cfg: Config) -> SqliteIndex {
        if host {
            conn.execute_batch("CREATE TABLE h (id INTEGER PRIMARY KEY, v BLOB)")
                .unwrap();
            SqliteIndex::create_over(conn, "x", "h", "v", DIM, metric, cfg).unwrap()
        } else {
            SqliteIndex::create(conn, "x", DIM, metric, cfg).unwrap()
        }
    }

    fn put(conn: &Connection, ix: &SqliteIndex, host: bool, id: i64, v: &[f32]) {
        if host {
            conn.execute(
                "INSERT OR REPLACE INTO h (id, v) VALUES (?1, ?2)",
                rusqlite::params![id, blob(v)],
            )
            .unwrap();
        } else {
            ix.add(conn, id, v).unwrap();
        }
    }

    const SQ8_PARAMS: u16 = 12;
    const SQ8_CHUNKS: u16 = 18;

    /// the codes of the rows of segment `seg` in row order, from its chunks and the list of the image (`SQ8_CHUNKS`)
    fn codes_of(conn: &Connection, seg: i64, list: &[u8]) -> Vec<u8> {
        let list: Vec<usize> = list
            .chunks(4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize)
            .collect();
        let chunks: Vec<Vec<u8>> = (0..list[0])
            .map(|k| {
                let parts: Vec<Vec<u8>> = conn
                    .prepare(
                        "SELECT c.bytes FROM x_tv_ref r JOIN x_tv_chunk c ON c.id = r.chunk WHERE r.seg = ?1 AND r.k = ?2 ORDER BY c.part",
                    )
                    .unwrap()
                    .query_map([seg, k as i64], |r| r.get(0))
                    .unwrap()
                    .collect::<Result<_, _>>()
                    .unwrap();
                parts.concat()
            })
            .collect();
        let slot = &list[1 + 2 * list[0]..];
        if slot.is_empty() {
            return chunks.concat();
        }
        slot.iter()
            .flat_map(|&s| chunks[s / 16_384][(s % 16_384) * DIM..][..DIM].to_vec())
            .collect()
    }

    /// the images of the segments of the index, each as the sections of its codes and their mean
    fn codes(conn: &Connection, name: &str) -> Vec<[Vec<u8>; 3]> {
        let ids: Vec<i64> = conn
            .prepare("SELECT id FROM x_tv_seg ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let dir = scratch_dir(name);
        let out = ids
            .iter()
            .map(|id| {
                let parts: Vec<Vec<u8>> = conn
                    .prepare("SELECT bytes FROM x_tv_img WHERE seg = ?1 ORDER BY part")
                    .unwrap()
                    .query_map([id], |r| r.get(0))
                    .unwrap()
                    .collect::<Result<_, _>>()
                    .unwrap();
                let path = dir.join(format!("{id}.tvs"));
                fs::write(&path, parts.concat()).unwrap();
                let [list, params, mean] = [SQ8_CHUNKS, SQ8_PARAMS, SQ8_MEAN]
                    .map(|s| section_bytes(&path, s).expect("codes and a mean"));
                [codes_of(conn, *id, &list), params, mean]
            })
            .collect();
        let _ = fs::remove_dir_all(&dir);
        out
    }

    /// Own vectors and a host column, both merge modes: the codes and the mean are the same bytes in both (the host path codes each row as
    /// it reads it, about a mean from a first read), after the seals and after the merge, and a search finds every row
    #[test]
    fn own_vectors_and_a_host_column_give_the_same_codes() {
        for metric in METRICS {
            for mode in [MergeMode::Rebuild, MergeMode::Insert] {
                let mut cfg = config(true, false);
                cfg.merge_mode = mode;
                cfg.merge_trigger_ratio = 0.0;
                cfg.max_segments = 1;
                let mut seen = Vec::new();
                for host in [false, true] {
                    let conn = Connection::open_in_memory().unwrap();
                    let mut ix = create(&conn, host, metric, cfg.clone());
                    // a build from all rows over a host column takes new means, as one over own vectors does (else it shares the codes)
                    ix.set_remean_share(0.0);
                    for id in 0..600 {
                        put(&conn, &ix, host, id, &vector(id));
                    }
                    assert!(ix.seal(&conn).unwrap());
                    for id in 600..700 {
                        put(&conn, &ix, host, id, &vector(id));
                    }
                    assert!(ix.seal(&conn).unwrap());
                    let mut both = codes(&conn, &format!("sq-{metric:?}-{mode:?}-{host}"));
                    for id in (0..700).step_by(11) {
                        if host {
                            conn.execute("DELETE FROM h WHERE id = ?1", [id]).unwrap();
                        } else {
                            assert!(ix.delete(&conn, id).unwrap());
                        }
                    }
                    assert!(ix.merge(&conn).unwrap());
                    let merged = codes(&conn, &format!("sq-m-{metric:?}-{mode:?}-{host}"));
                    assert_eq!(merged.len(), 1);
                    assert_eq!(
                        merged[0][2] == both[0][2],
                        mode == MergeMode::Insert,
                        "{metric:?} {mode:?} host={host}"
                    );
                    both.extend(merged);
                    let mut scratch = Scratch::new();
                    for id in [1, 300, 650] {
                        let found = ix
                            .search(
                                &conn,
                                &vector(id),
                                &SearchParams::new(700, 2000).compact_ef(2000),
                                &mut scratch,
                            )
                            .unwrap();
                        assert!(found.iter().any(|h| h.id == id), "{metric:?} {id}");
                        assert!(found.iter().all(|h| h.id % 11 != 0));
                    }
                    seen.push(both);
                }
                assert!(seen[0] == seen[1], "{metric:?} {mode:?}");
            }
        }
    }

    /// a merge that has to make several segments codes each about its own mean, the same on both paths
    #[test]
    fn a_merge_in_pieces_takes_one_mean_a_piece() {
        let mut cfg = config(true, false);
        cfg.max_segment_rows = 400;
        cfg.merge_trigger_ratio = 0.0;
        cfg.max_segments = 1;
        let mut seen = Vec::new();
        for host in [false, true] {
            let conn = Connection::open_in_memory().unwrap();
            let mut ix = create(&conn, host, Metric::Cosine, cfg.clone());
            // a build from all rows over a host column takes new means, as one over own vectors does (else it shares the codes)
            ix.set_remean_share(0.0);
            for batch in 0..3 {
                for id in batch * 300..(batch + 1) * 300 {
                    put(&conn, &ix, host, id, &vector(id));
                }
                assert!(ix.seal(&conn).unwrap());
            }
            for id in (0..900).step_by(3) {
                if host {
                    conn.execute("DELETE FROM h WHERE id = ?1", [id]).unwrap();
                } else {
                    assert!(ix.delete(&conn, id).unwrap());
                }
            }
            assert!(ix.merge(&conn).unwrap());
            let merged = codes(&conn, &format!("pieces-{host}"));
            assert_eq!(merged.len(), 2);
            assert!(merged[0][2] != merged[1][2]);
            seen.push(merged);
        }
        assert!(seen[0] == seen[1]);
    }
}
