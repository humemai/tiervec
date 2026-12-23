//! Search with a filter (tiervec#800): every row belongs to one user, and a search asks for the nearest rows of one user. The stream is
//! the frozen `read`, `write` or `even` mix of `data.rs`, unchanged: this module only gives each id an owner and computes the exact answers
//! among the rows of one user. An owner is fixed when the id is first added; an update keeps it.
//!
//! * Users of four sizes, by the share of all ids of the stream: ten of 0.1 percent, five of 1 percent, two of 10 percent, one of 50 percent.
//!   The other ids belong to nobody who is asked for (tag 0).
//! * Layout `random`: the ids of a user are drawn at random. Layout `topic`: the ids are put in the order of the k-means blocks of
//!   `aging::drift_order` over the vector each id was added with, and a user is one contiguous run, so the user's rows lie close together.
//!   Updates move a row to an unrelated vector and keep its owner, so the topics wear off as the stream goes on.
use crate::Res;
use crate::aging::drift_order;
use crate::data::{Bin, K, NCK, Op, Workload, check_ops, exact, read_queries};
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;

/// The sizes of the users: (share of the ids in tenths of a percent, how many users of that size). Smallest first.
pub const SIZES: [(usize, usize); 4] = [(1, 10), (10, 5), (100, 2), (500, 1)];
/// The answers of one checkpoint: for each size, for each of the NCK queries, the ids (nearest first; fewer than K when the user has fewer).
pub type Answers = Vec<Vec<Vec<u32>>>;

/// The tags of the users of size `z` (tags count from 1, over the sizes in order).
pub fn users_of(z: usize) -> std::ops::Range<u32> {
    let before: usize = SIZES[..z].iter().map(|s| s.1).sum();
    let from = before as u32 + 1;
    from..from + SIZES[z].1 as u32
}
/// The size of a tag, `None` for tag 0.
pub fn size_of_tag(tag: u32) -> Option<usize> {
    (0..SIZES.len()).find(|z| users_of(*z).contains(&tag))
}
/// The user that query (or search) number `q` of size `z` asks for: the users of a size take turns.
pub fn user_of(z: usize, q: usize) -> u32 {
    users_of(z).start + (q % SIZES[z].1) as u32
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spread {
    Random,
    Topic,
}
impl Spread {
    pub fn parse(s: &str) -> Res<Spread> {
        match s {
            "random" => Ok(Spread::Random),
            "topic" => Ok(Spread::Topic),
            _ => Err("--layout is random or topic".into()),
        }
    }
    pub fn name(&self) -> &'static str {
        match self {
            Spread::Random => "random",
            Spread::Topic => "topic",
        }
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        z ^ (z >> 31)
    }
    fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            v.swap(i, (self.next() % (i as u64 + 1)) as usize);
        }
    }
}

/// The pool row that each id of the stream is first added with; entry `id - 1`.
pub fn first_rows(seed: u64, n: usize, mix: &str, ops: usize) -> Vec<usize> {
    let mut w = Workload::new(seed, n, 5000, mix);
    let mut rows: Vec<usize> = w.initial().iter().map(|(_, pi)| *pi).collect();
    for _ in 0..ops {
        if let Op::Add(id, pi) = w.next_op() {
            assert_eq!(id as usize, rows.len() + 1, "ids are given in order");
            rows.push(pi);
        }
    }
    rows
}

/// Gives the ids, listed in `order`, to the users: each user is one contiguous run of the list, the runs (and the rest that belongs to
/// nobody) in an order drawn from the seed. Returns the tag of each id, indexed by id (entry 0 is unused).
fn cut(order: &[u32], rng: &mut Rng) -> Vec<u32> {
    let total = order.len();
    let mut runs: Vec<(u32, usize)> = Vec::new();
    for (z, (per_mille, _)) in SIZES.iter().enumerate() {
        for tag in users_of(z) {
            runs.push((tag, total * per_mille / 1000));
        }
    }
    let rest = total - runs.iter().map(|r| r.1).sum::<usize>();
    runs.push((0, rest));
    rng.shuffle(&mut runs);
    let mut tags = vec![0u32; total + 1];
    let mut at = 0;
    for (tag, len) in runs {
        for id in &order[at..at + len] {
            tags[*id as usize] = tag;
        }
        at += len;
    }
    tags
}

/// The owner of every id of the stream (see the module).
pub fn owners(bin: &Bin, first: &[usize], spread: Spread, seed: u64) -> Vec<u32> {
    let mut rng = Rng(seed.wrapping_mul(0xD1B54A32D192ED03) ^ 0x0F11_7E12);
    let mut order: Vec<u32> = (1..=first.len() as u32).collect();
    match spread {
        Spread::Random => rng.shuffle(&mut order),
        Spread::Topic => {
            let m = first.iter().max().map_or(0, |x| x + 1);
            let mut place = vec![0usize; m];
            for (p, row) in drift_order(bin, m, (m / 1000).max(200)).iter().enumerate() {
                place[*row as usize] = p;
            }
            order.sort_by_key(|id| place[first[*id as usize - 1]]);
        }
    }
    cut(&order, &mut rng)
}

/// For each size and query `q` (its user is `user_of(size, q)`), the exact nearest live rows of that user.
pub fn exact_filtered(
    bin: &Bin,
    qs: &[Vec<f32>],
    live: &HashMap<u32, usize>,
    tags: &[u32],
    l2: bool,
) -> Answers {
    (0..SIZES.len())
        .map(|z| {
            let mut out = vec![Vec::new(); qs.len()];
            for user in users_of(z) {
                let at: Vec<usize> = (0..qs.len()).filter(|q| user_of(z, *q) == user).collect();
                let rows: HashMap<u32, usize> = live
                    .iter()
                    .filter(|(id, _)| tags[**id as usize] == user)
                    .map(|(a, b)| (*a, *b))
                    .collect();
                let asked: Vec<Vec<f32>> = at.iter().map(|q| qs[*q].clone()).collect();
                for (q, ids) in at.iter().zip(exact(bin, &asked, &rows, l2)) {
                    out[*q] = ids;
                }
            }
            out
        })
        .collect()
}

/// What the truth file of the filter test is made from.
#[derive(Clone, Copy)]
pub struct FilterSpec<'a> {
    pub pool: &'a str,
    pub queries: &'a str,
    pub n: usize,
    pub ops: usize,
    pub seed: u64,
    pub mix: &'a str,
    pub l2: bool,
    pub spread: Spread,
}

const MAGIC: &[u8; 4] = b"BKF1";

/// `gen --layout`: the owners, and the exact filtered answers after the load and after each tenth of the stream.
pub fn write_truth_filter(spec: &FilterSpec, out_path: &str) -> Res<()> {
    check_ops(spec.ops)?;
    if !["read", "write", "even"].contains(&spec.mix) {
        return Err("--layout: the mix is read, write or even".into());
    }
    let bin = Bin::open(spec.pool)?;
    let qs = read_queries(spec.queries, NCK)?;
    if qs.first().is_none_or(|q| q.len() != bin.d) {
        return Err("the query file has another dimension than the pool".into());
    }
    let first = first_rows(spec.seed, spec.n, spec.mix, spec.ops);
    let tags = owners(&bin, &first, spec.spread, spec.seed);
    let mut out = std::io::BufWriter::new(File::create(out_path)?);
    out.write_all(MAGIC)?;
    out.write_all(&header(spec))?;
    out.write_all(&(first.len() as u64).to_le_bytes())?;
    for t in &tags[1..] {
        out.write_all(&[u8::try_from(*t)?])?;
    }
    let mut w = Workload::new(spec.seed, spec.n, 5000, spec.mix);
    let step = spec.ops / 10;
    for c in 0..=10 {
        if c > 0 {
            for _ in 0..step {
                w.next_op();
            }
        }
        let t = std::time::Instant::now();
        for per_query in exact_filtered(&bin, &qs, &w.map, &tags, spec.l2) {
            for ids in per_query {
                for i in 0..K {
                    out.write_all(&ids.get(i).copied().unwrap_or(0).to_le_bytes())?;
                }
            }
        }
        eprintln!(
            "checkpoint {c}: live {} exact filtered answers in {:.1}s",
            w.len(),
            t.elapsed().as_secs_f64()
        );
    }
    out.flush()?;
    Ok(())
}

fn header(spec: &FilterSpec) -> Vec<u8> {
    let mut h = Vec::new();
    for x in [spec.n as u64, spec.ops as u64, spec.seed, spec.l2 as u64] {
        h.extend_from_slice(&x.to_le_bytes());
    }
    let text = format!("{} {}", spec.mix, spec.spread.name());
    h.push(text.len() as u8);
    h.extend_from_slice(text.as_bytes());
    h
}

/// The file of `write_truth_filter`, checked against the stream it is read for: the tags (indexed by id) and the answers of the eleven
/// checkpoints.
pub fn read_truth_filter(path: &str, spec: &FilterSpec) -> Res<(Vec<u32>, Vec<Answers>)> {
    let b = std::fs::read(path)?;
    let want = [MAGIC.as_slice(), &header(spec)].concat();
    let Some(rest) = b.strip_prefix(want.as_slice()) else {
        return Err(format!(
            "{path}: not the filter truth of this stream (n, ops, seed, mix, metric and --layout of `gen` must be the same)"
        )
        .into());
    };
    let short = || format!("{path}: truncated");
    let total = u64::from_le_bytes(rest.get(..8).ok_or_else(short)?.try_into()?) as usize;
    let tags_end = 8usize.checked_add(total).ok_or_else(short)?;
    let mut tags = vec![0u32];
    tags.extend(
        rest.get(8..tags_end)
            .ok_or_else(short)?
            .iter()
            .map(|t| *t as u32),
    );
    let ids = &rest[tags_end..];
    let one = SIZES.len() * NCK * K * 4;
    if ids.len() != 11 * one {
        return Err(short().into());
    }
    let answers = ids
        .chunks_exact(one)
        .map(|c| {
            c.as_chunks::<{ NCK * K * 4 }>()
                .0
                .iter()
                .map(|size| {
                    size.as_chunks::<{ K * 4 }>()
                        .0
                        .iter()
                        .map(|q| {
                            q.as_chunks::<4>()
                                .0
                                .iter()
                                .map(|x| u32::from_le_bytes(*x))
                                .filter(|id| *id != 0)
                                .collect()
                        })
                        .collect()
                })
                .collect()
        })
        .collect();
    Ok((tags, answers))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::dot;

    /// A pool of `groups` tight groups of 8-dimensional rows, the rows of a group spread over the file.
    fn pool(path: &std::path::Path, rows: usize, groups: usize) {
        let mut rng = Rng(7);
        let mut f = File::create(path).unwrap();
        f.write_all(&(rows as u32).to_le_bytes()).unwrap();
        f.write_all(&8u32.to_le_bytes()).unwrap();
        for i in 0..rows {
            for j in 0..8 {
                let noise = (rng.next() % 1000) as f32 / 20_000.0;
                let x = if j == i % groups { 1.0 } else { 0.0 } + noise;
                f.write_all(&x.to_le_bytes()).unwrap();
            }
        }
    }

    #[test]
    fn every_user_has_its_share_of_the_ids() {
        let tags = cut(&(1..=20_000).collect::<Vec<u32>>(), &mut Rng(1));
        for (z, (per_mille, users)) in SIZES.iter().enumerate() {
            assert_eq!(users_of(z).len(), *users);
            for user in users_of(z) {
                let n = tags[1..].iter().filter(|t| **t == user).count();
                assert_eq!(n, 20 * per_mille, "user {user}");
                assert_eq!(size_of_tag(user), Some(z));
            }
        }
        assert_eq!(size_of_tag(0), None);
    }

    #[test]
    fn topic_users_lie_closer_than_random_ones_and_the_file_reads_back() {
        let dir = std::env::temp_dir().join(format!("bk-filter-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_str().unwrap().to_string();
        let (pool_path, truth) = (p("pool.bin"), p("truth.bin"));
        pool(std::path::Path::new(&pool_path), 3000, 8);
        let bin = Bin::open(&pool_path).unwrap();
        let first = first_rows(1, 1000, "write", 1000);
        // mean cosine of pairs of rows of the 50 percent user and of the 10 percent users
        let closeness = |tags: &[u32]| {
            let mut sum = 0.0;
            let mut n = 0;
            for user in users_of(2) {
                let v: Vec<Vec<f32>> = (1..=first.len())
                    .filter(|id| tags[*id] == user)
                    .map(|id| bin.row(first[id - 1]))
                    .collect();
                for i in 1..v.len() {
                    sum += dot(&v[i - 1], &v[i])
                        / (dot(&v[i], &v[i]) * dot(&v[i - 1], &v[i - 1])).sqrt();
                    n += 1;
                }
            }
            sum / n as f32
        };
        let (random, topic) = (
            owners(&bin, &first, Spread::Random, 1),
            owners(&bin, &first, Spread::Topic, 1),
        );
        assert!(
            closeness(&topic) > closeness(&random) + 0.2,
            "{} {}",
            closeness(&topic),
            closeness(&random)
        );

        let spec = FilterSpec {
            pool: &pool_path,
            queries: &pool_path,
            n: 1000,
            ops: 1000,
            seed: 1,
            mix: "write",
            l2: true,
            spread: Spread::Topic,
        };
        write_truth_filter(&spec, &truth).unwrap();
        let (tags, answers) = read_truth_filter(&truth, &spec).unwrap();
        assert_eq!(tags, topic);
        assert_eq!(answers.len(), 11);
        // checkpoint 0, the query is pool row 3 and it is asked of a user: only that user's rows come back
        for (z, per_query) in answers[0].iter().enumerate() {
            for (q, ids) in per_query.iter().enumerate() {
                assert!(
                    ids.iter()
                        .all(|id| tags[*id as usize] == user_of(z, q) && *id <= 1000)
                );
                let has = (1..=1000).filter(|id| tags[*id] == user_of(z, q)).count();
                assert_eq!(ids.len(), has.min(K));
            }
        }
        let other = FilterSpec {
            spread: Spread::Random,
            ..spec
        };
        assert!(read_truth_filter(&truth, &other).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
