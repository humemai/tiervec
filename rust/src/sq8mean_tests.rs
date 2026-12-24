//! The distances of a build on centered SQ8 codes (issue #779) against the ones of the decoded rows.

use super::*;
use crate::kernel::SumOrder;
use crate::writer::segment_of;

const DIM: usize = 24;

fn vec_of(i: usize) -> Vec<f32> {
    (0..DIM)
        .map(|j| {
            let z = ((i * 31 + j * 7919 + 13) % 1009) as f32 / 1009.0 - 0.5;
            if j == 0 { 4.0 + 0.1 * z } else { z }
        })
        .collect()
}

#[test]
fn the_distances_of_a_build_are_those_of_the_reconstructed_rows() {
    let kernel = Kernel::of(SumOrder::Scalar);
    for metric in [Metric::Cosine, Metric::Dot, Metric::L2] {
        for precision in [BuildPrecision::Sq8, BuildPrecision::Sq8Sym] {
            let mut p = GraphParams::defaults();
            p.sq8 = true;
            p.sq8_centered = Some(true);
            p.build_precision = Some(precision);
            let mut b = GraphBuilder::new(DIM, metric, kernel, &p).unwrap();
            let rows: Vec<Vec<f32>> = (0..200).map(vec_of).collect();
            b.add_many(
                200,
                &|i| (i as i64, rows[i].as_slice()),
                false,
                1,
                &mut Pace::new(),
                &|_, _| Ok(()),
            )
            .unwrap();
            let decoded: Vec<Vec<f32>> = (0..200)
                .map(|r| {
                    let (base, delta) = (b.qbase[r], b.qdelta[r]);
                    b.row_codes(r as u32)
                        .iter()
                        .zip(&b.mean)
                        .map(|(&c, &m)| base + delta * f32::from(c) + m)
                        .collect()
                })
                .collect();
            for a in (0..200).step_by(17) {
                let probe = b.probe(a as u32);
                for x in (0..200).step_by(13) {
                    let want = b.dist(&decoded[a], &decoded[x]);
                    for got in [
                        b.dist_nodes(a as u32, x as u32),
                        b.dist_probe(&probe, x as u32),
                    ] {
                        assert!(
                            (got - want).abs() < 2e-4 * want.abs().max(1.0),
                            "{metric:?} {precision:?} {a} {x}: {got} {want}"
                        );
                    }
                }
                let mut four = Vec::new();
                b.dist_probe_rows(&probe, &[1, 2, 3, 4, 5], &mut four);
                for (k, &d) in four.iter().enumerate() {
                    assert_eq!(d.to_bits(), b.dist_probe(&probe, k as u32 + 1).to_bits());
                }
            }
        }
    }
}

/// codes made later from the rows of a segment (a change of layout) are centered when the index asks for it, and are the ones that the build
/// makes
#[test]
fn codes_made_from_a_segment_are_those_of_the_build() {
    let kernel = Kernel::of(SumOrder::Scalar);
    for metric in [Metric::Cosine, Metric::Dot, Metric::L2] {
        let mut p = GraphParams::defaults();
        p.sq8 = true;
        p.sq8_centered = Some(true);
        let mut b = GraphBuilder::new(DIM, metric, kernel, &p).unwrap();
        let rows: Vec<Vec<f32>> = (0..100).map(vec_of).collect();
        b.add_many(
            100,
            &|i| (i as i64, rows[i].as_slice()),
            false,
            1,
            &mut Pace::new(),
            &|_, _| Ok(()),
        )
        .unwrap();
        let seg = segment_of(b.finish(), DIM, metric, p, &[0; 100], SumOrder::Scalar).unwrap();
        let held = seg.sq8.as_ref().unwrap();
        let made = seg.quantized(true);
        assert_eq!(made.mean, held.mean);
        assert_eq!(made.codes, held.codes);
        assert_eq!(made.norm, held.norm);
        assert!(seg.quantized(false).mean.is_empty());
    }
}

/// a codes-only cosine segment reads each decoded row at length 1 (`unit_scale`): the score of a hit is the cosine of the query and the row
#[test]
fn a_codes_only_cosine_score_is_that_of_the_decoded_row_at_length_one() {
    use crate::graph::{Scratch, SearchParams};
    let kernel = Kernel::of(SumOrder::Scalar);
    for centered in [false, true] {
        let mut p = GraphParams::defaults();
        p.sq8 = true;
        p.sq8_centered = Some(centered);
        let mut b = GraphBuilder::new(DIM, Metric::Cosine, kernel, &p).unwrap();
        let rows: Vec<Vec<f32>> = (0..100)
            .map(|i| {
                let v = vec_of(i);
                let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                v.iter().map(|x| x / n).collect()
            })
            .collect();
        b.add_many(
            100,
            &|i| (i as i64, rows[i].as_slice()),
            false,
            1,
            &mut Pace::new(),
            &|_, _| Ok(()),
        )
        .unwrap();
        let mut seg = segment_of(
            b.finish(),
            DIM,
            Metric::Cosine,
            p,
            &[0; 100],
            SumOrder::Scalar,
        )
        .unwrap();
        seg.vectors = Vectors::Codes;
        seg.info.sq8_only = true;
        let q = &rows[7];
        let mut s = Scratch::new();
        let hits = seg.search(q, &SearchParams::new(10, 50), &mut s).unwrap();
        assert_eq!(hits.len(), 10);
        for h in hits {
            let v = seg.row_vector(h.id as usize);
            let dot: f32 = q.iter().zip(v.iter()).map(|(a, b)| a * b).sum();
            let length = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            assert!(
                (h.score - dot / length).abs() < 1e-5,
                "centered {centered}, row {}: {} against {}",
                h.id,
                h.score,
                dot / length
            );
        }
    }
}

/// The graph-level numbers of research/779-sq8-mean: recall@10 and distances per query at equal `ef`, with the flag off and on, for the walk on
/// codes with the rescore in fp32 and for codes only. A measurement, not a test: nothing is asserted and nothing is timed.
///
/// `SQ8MEAN_BASE`, `SQ8MEAN_QUERY` (u32 n, u32 d, then f32), `SQ8MEAN_SET` (a name), `SQ8MEAN_OUT` (a tsv), `SQ8MEAN_SEEDS` (default 1,2,3).
#[test]
#[ignore = "a measurement: needs the data sets of research/779-sq8-mean"]
fn measure779() {
    use crate::graph::{Scratch, SearchParams};
    use crate::mapped::Vectors;
    use std::collections::HashSet;
    use std::io::Write;

    const ROWS: usize = 100_000;
    const THREADS: usize = 4;
    const EFS: [usize; 7] = [10, 20, 40, 80, 160, 320, 640];
    let env = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("{k}"));
    let read = |path: String, most: usize| -> (usize, Vec<f32>) {
        use std::io::Read;
        let mut f = std::fs::File::open(path).unwrap();
        let mut head = [0u8; 8];
        f.read_exact(&mut head).unwrap();
        let n = (u32::from_le_bytes(head[..4].try_into().unwrap()) as usize).min(most);
        let dim = u32::from_le_bytes(head[4..].try_into().unwrap()) as usize;
        let mut bytes = vec![0u8; n * dim * 4];
        f.read_exact(&mut bytes).unwrap();
        let out = bytes.as_chunks::<4>().0.iter();
        (dim, out.map(|&b| f32::from_le_bytes(b)).collect())
    };
    let metric = Metric::Cosine;
    let (dim, mut base) = read(env("SQ8MEAN_BASE"), ROWS);
    let (_, mut queries) = read(env("SQ8MEAN_QUERY"), 1000);
    for v in base
        .chunks_exact_mut(dim)
        .chain(queries.chunks_exact_mut(dim))
    {
        graph_form_in_place(metric, v);
    }
    let kernel = Kernel::of(SumOrder::jvm_default());
    let queries: Vec<&[f32]> = queries.chunks_exact(dim).collect();
    let truth: Vec<HashSet<i64>> = std::thread::scope(|s| {
        let base = &base;
        let parts: Vec<_> = queries
            .chunks(queries.len().div_ceil(THREADS))
            .map(|part| {
                s.spawn(move || {
                    part.iter()
                        .map(|q| {
                            let mut all: Vec<(f32, i64)> = base
                                .chunks_exact(dim)
                                .enumerate()
                                .map(|(i, v)| ((kernel.dot)(q, v), i as i64))
                                .collect();
                            all.select_nth_unstable_by(9, |a, b| b.0.total_cmp(&a.0));
                            all[..10].iter().map(|x| x.1).collect()
                        })
                        .collect::<Vec<HashSet<i64>>>()
                })
            })
            .collect();
        parts.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    let mut out = std::fs::File::create(env("SQ8MEAN_OUT")).unwrap();
    writeln!(
        out,
        "set\trows\tdim\tqueries\tseed\tbuild\tmode\tcentered\tef\trecall\tcode_distances\tfp32_distances"
    )
    .unwrap();
    let ids: Vec<i64> = (0..ROWS as i64).collect();
    let seeds = std::env::var("SQ8MEAN_SEEDS").unwrap_or_else(|_| "1,2,3".into());
    for seed in seeds.split(',').map(|s| s.parse::<i64>().unwrap()) {
        // fp32: what an in-memory tier builds from, one graph for both codings. codes: what the SQLite adapter builds from (`Sq8Sym`), where
        // the coding changes the graph too
        for (build, centering) in [
            ("fp32", [false, true].as_slice()),
            ("codes", [false].as_slice()),
            ("codes", [true].as_slice()),
        ] {
            let mut p = GraphParams::defaults();
            p.sq8 = true;
            p.seed = seed;
            p.sq8_centered = Some(centering == [true]);
            p.build_precision = (build == "codes").then_some(BuildPrecision::Sq8Sym);
            let mut b = GraphBuilder::new(dim, metric, kernel, &p).unwrap();
            b.add_many_owned(
                &ids,
                base.clone(),
                THREADS,
                &mut Pace::new(),
                &|_, _| Ok(()),
            )
            .unwrap();
            let mut seg = segment_of(
                b.finish(),
                dim,
                metric,
                p,
                &[0; ROWS],
                SumOrder::jvm_default(),
            )
            .unwrap();
            let codes: Vec<(bool, _)> = centering.iter().map(|&c| (c, seg.quantized(c))).collect();
            for mode in ["sq8 with rescore", "sq8Only"] {
                if mode == "sq8Only" {
                    seg.vectors = Vectors::Codes;
                    seg.info.sq8_only = true;
                }
                for (centered, _) in &codes {
                    seg.sq8 = Some(clone_codes(
                        &codes.iter().find(|c| c.0 == *centered).unwrap().1,
                    ));
                    for ef in EFS {
                        let params = SearchParams::new(10, ef).compact_ef(ef);
                        let mut s = Scratch::new();
                        let (mut found, mut fp32) = (0usize, 0u64);
                        for (q, want) in queries.iter().zip(&truth) {
                            let hits = seg.search(q, &params, &mut s).unwrap();
                            fp32 += s.fp32_reads();
                            found += hits.iter().filter(|h| want.contains(&h.id)).count();
                        }
                        let n = queries.len() as f64;
                        writeln!(
                            out,
                            "{}\t{ROWS}\t{dim}\t{}\t{seed}\t{build}\t{mode}\t{centered}\t{ef}\t{:.4}\t{:.1}\t{:.1}",
                            env("SQ8MEAN_SET"),
                            queries.len(),
                            found as f64 / (10.0 * n),
                            (s.distance_work() - fp32) as f64 / n,
                            fp32 as f64 / n,
                        )
                        .unwrap();
                    }
                }
            }
            // the rows are needed again for the next build
            out.flush().unwrap();
        }
    }
}

fn clone_codes(q: &crate::segment::Sq8) -> crate::segment::Sq8 {
    crate::segment::Sq8 {
        codes: q.codes.clone(),
        base: q.base.clone(),
        delta: q.delta.clone(),
        norm: q.norm.clone(),
        mean: q.mean.clone(),
    }
}
