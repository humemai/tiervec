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
            p.sq8_centered = true;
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
        p.sq8_centered = true;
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
