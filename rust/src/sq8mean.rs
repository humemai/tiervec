//! The mean vector that the SQ8 codes of a sealed segment are taken about under `graph.sq8Centered` (issue #779). A row is coded as
//! `quantize(x - mean)`, so a decoded row is `base + delta * code + mean`. An empty mean means that the codes are of the rows themselves.

use crate::build::quantize;
use crate::segment::Metric;

/// The running sum of the rows of a segment, in graph form. The rows are added in the order of the build, so that every path that builds a
/// segment from the same rows gives the same bits.
pub(crate) struct MeanSum {
    sum: Vec<f64>,
    rows: u64,
}

impl MeanSum {
    pub(crate) fn new(dim: usize) -> MeanSum {
        MeanSum {
            sum: vec![0.0; dim],
            rows: 0,
        }
    }

    pub(crate) fn add(&mut self, row: &[f32]) {
        for (s, &x) in self.sum.iter_mut().zip(row) {
            // a value that is not finite spoils the codes of its own row only, not those of every row through the mean
            if x.is_finite() {
                *s += f64::from(x);
            }
        }
        self.rows += 1;
    }

    /// the mean, or an empty vector when no row was added
    pub(crate) fn mean(&self) -> Vec<f32> {
        if self.rows == 0 {
            return Vec::new();
        }
        let n = self.rows as f64;
        self.sum.iter().map(|&s| (s / n) as f32).collect()
    }
}

/// What a cosine code distance multiplies its dot by: one over the length of the decoded row (`norm` is its square, as `quantize_about`
/// keeps it). The rows of a cosine index have length 1, and the codes change that length a little, which moves every dot with the row by
/// the same factor; dividing by it halves the error of the distance. 1.0 for a norm that no coded unit vector has (a zero row, whose
/// decoded form is only rounding noise, or a value that is not finite).
#[inline(always)]
pub(crate) fn unit_scale(norm: f32) -> f32 {
    if norm > 0.5 && norm < 2.0 {
        1.0 / norm.sqrt()
    } else {
        1.0
    }
}

/// the mean of rows of `dim` floats that are in graph form, one after another
pub(crate) fn mean_of(rows: &[f32], dim: usize) -> Vec<f32> {
    let mut sum = MeanSum::new(dim);
    rows.chunks_exact(dim.max(1)).for_each(|r| sum.add(r));
    sum.mean()
}

/// `quantize` of `v - mean`, or of `v` itself for an empty mean. The third number is what `SQ8_PARAMS` keeps as the squared norm: for L2, the
/// norm of the coded vector (the distance is taken between `q - mean` and the code); for cosine and dot, the norm of the reconstructed row
/// with the mean added back, as it is without a mean.
pub(crate) fn quantize_about(
    mean: &[f32],
    metric: Metric,
    v: &[f32],
    codes: &mut [i8],
) -> (f32, f32, f32) {
    if mean.is_empty() {
        return quantize(v, codes);
    }
    let shifted: Vec<f32> = v.iter().zip(mean).map(|(&x, &m)| x - m).collect();
    let (base, delta, mut norm) = quantize(&shifted, codes);
    if metric != Metric::L2 {
        let nn: f64 = codes
            .iter()
            .zip(mean)
            .map(|(&c, &m)| {
                let x = f64::from(base + delta * f32::from(c)) + f64::from(m);
                x * x
            })
            .sum();
        norm = nn as f32;
    }
    (base, delta, norm)
}
