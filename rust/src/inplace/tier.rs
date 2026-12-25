//! Research only: the in-place index behind the calls of `TieredIndex` (`graph.inPlace`), so that a program that knows the tier can time it.
//! A write goes to the tail and marks what it hides; `step`, on the thread of the maintenance, repairs the graph around deleted rows and links
//! the tail once it holds `tailLimit` rows.

use std::path::Path;

use super::*;
use crate::config::Config;
use crate::graph::SearchParams;
use crate::{Error, IdVector};

/// the most rows that the mean and the start are taken from
const SAMPLE: usize = 1000;
/// the deleted rows that one step repairs
const REPAIRS: usize = 32;

pub(crate) struct Tier {
    dim: usize,
    metric: Metric,
    set: GraphSettings,
    tail_limit: usize,
    small_limit: usize,
    /// the index; another one takes its place at a rebuild, and once more when the first rows of an empty tier give it a mean and a start
    index: Cell<InplaceIndex>,
    /// held by every write, and by what puts another index in its place
    writes: Mutex<()>,
    /// one step, rebuild or save at a time
    turn: Mutex<()>,
    seals: AtomicU64,
}

impl Tier {
    pub(crate) fn new(dim: usize, metric: Metric, cfg: &Config) -> Result<Tier, Error> {
        let tier = |index| Tier::of(dim, metric, cfg, index);
        let set = settings(cfg)?;
        Ok(tier(empty(dim, metric, set, cfg.tail_limit as usize, &[])))
    }

    fn of(dim: usize, metric: Metric, cfg: &Config, index: InplaceIndex) -> Tier {
        Tier {
            dim,
            metric,
            set: index.graph.set.clone(),
            tail_limit: cfg.tail_limit as usize,
            small_limit: cfg.small_limit as usize,
            index: Cell::new(Arc::new(index)),
            writes: Mutex::new(()),
            turn: Mutex::new(()),
            seals: AtomicU64::new(0),
        }
    }

    pub(crate) fn open(dir: &Path, cfg: &Config) -> Result<Tier, Error> {
        let tail = cfg.tail_limit as usize;
        let index = InplaceIndex::read(dir, settings(cfg)?, tail)?.repair_later(tail);
        Ok(Tier::of(index.dim(), index.graph.metric, cfg, index))
    }

    #[cfg(test)]
    pub(crate) fn index(&self) -> Arc<InplaceIndex> {
        self.index.load()
    }

    pub(crate) fn dim(&self) -> usize {
        self.dim
    }

    pub(crate) fn metric(&self) -> Metric {
        self.metric
    }

    fn empty(&self, sample: &[Vec<f32>]) -> InplaceIndex {
        empty(
            self.dim,
            self.metric,
            self.set.clone(),
            self.tail_limit,
            sample,
        )
    }

    pub(crate) fn apply(&self, adds: &[(i64, &[f32])], deletes: &[i64]) -> usize {
        let _w = lock(&self.writes);
        self.index.load().apply(adds, deletes)
    }

    pub(crate) fn search(
        &self,
        q: &[f32],
        p: &SearchParams<'_>,
        s: &mut crate::graph::Scratch,
    ) -> Vec<Hit> {
        let ef = p.ef_compact.unwrap_or(p.ef);
        let s = s.inplace.get_or_insert_default();
        self.index.load().search_where(q, p.k, ef, p.filter, s)
    }

    /// Repairs around some deleted rows, or links the tail when it is due (`now`: whatever it holds). True when there was something to do.
    pub(crate) fn step(&self, now: bool) -> bool {
        let _turn = lock(&self.turn);
        let index = self.index.load();
        if index.repair_now(REPAIRS) > 0 && !now {
            return true;
        }
        let rows = index.pending();
        let due = rows >= self.tail_limit && (!index.is_bare() || index.len() >= self.small_limit);
        if rows == 0 || !(due || now) {
            return false;
        }
        let index = if index.is_bare() {
            self.begin(&index)
        } else {
            index
        };
        index.seal_now();
        self.seals.fetch_add(1, Ordering::Relaxed);
        true
    }

    /// The same rows in an index that has a mean and a start, taken from them.
    fn begin(&self, old: &InplaceIndex) -> Arc<InplaceIndex> {
        let _w = lock(&self.writes);
        let (ids, rows): (Vec<i64>, Vec<Vec<f32>>) = old.tail_live().into_iter().unzip();
        let step = rows.len().div_ceil(SAMPLE).max(1);
        let sample: Vec<_> = rows.iter().step_by(step).cloned().collect();
        let next = Arc::new(self.empty(&sample));
        let adds: Vec<_> = ids
            .into_iter()
            .zip(rows.iter().map(|v| v.as_slice()))
            .collect();
        next.apply(&adds, &[]);
        self.index.store(Arc::clone(&next));
        next
    }

    /// Takes these rows, each id once, in the place of what the tier holds. Writes wait meanwhile.
    pub(crate) fn rebuild(
        &self,
        rows: impl Iterator<Item = IdVector>,
        threads: usize,
    ) -> Result<(), Error> {
        let _turn = lock(&self.turn);
        let _w = lock(&self.writes);
        let mut rows = rows.peekable();
        let head: Vec<IdVector> = rows.by_ref().take(SAMPLE.max(self.small_limit)).collect();
        if head.iter().any(|r| r.v.len() != self.dim) {
            return Err(Error::Argument("a row has another dimension".into()));
        }
        let sample: Vec<_> = head.iter().map(|r| r.v.clone()).collect();
        let next = self.empty(&sample);
        drop(sample);
        if head.len() < self.small_limit {
            let adds: Vec<_> = head.iter().map(|r| (r.id, r.v.as_slice())).collect();
            next.apply(&adds, &[]);
            self.index.store(Arc::new(next));
            return Ok(());
        }
        // the source stays on this thread
        let (to, from) = std::sync::mpsc::sync_channel::<(i64, Vec<f32>)>(64);
        let mut count = 0;
        let mut bad = false;
        std::thread::scope(|scope| {
            let next = &next;
            scope.spawn(move || next.load(from.into_iter(), threads));
            for r in head.into_iter().chain(rows) {
                bad |= r.v.len() != next.dim();
                if bad || to.send((r.id, r.v)).is_err() {
                    break;
                }
                count += 1;
            }
            drop(to);
        });
        if bad || next.len() != count {
            return Err(Error::Argument(
                "graph.inPlace: a row has another dimension, or an id is there twice".into(),
            ));
        }
        self.index.store(Arc::new(next));
        // the sample and the rows on their way are free now, and glibc would keep them
        crate::trim::give_back_freed();
        Ok(())
    }

    pub(crate) fn save(&self, dir: &Path) -> Result<(), Error> {
        let _turn = lock(&self.turn);
        let _w = lock(&self.writes);
        std::fs::create_dir_all(dir).map_err(Error::io(dir))?;
        self.index.load().save(dir)
    }

    pub(crate) fn len(&self) -> usize {
        self.index.load().len()
    }

    /// bytes held, rows in the tails, slots of the graph, and those of them without a row
    pub(crate) fn numbers(&self) -> (usize, usize, usize, usize) {
        let index = self.index.load();
        let (slots, free) = index.graph.store.counts();
        (index.bytes(), index.pending(), slots - 1, free)
    }

    pub(crate) fn seals(&self) -> u64 {
        self.seals.load(Ordering::Relaxed)
    }
}

fn empty(
    dim: usize,
    metric: Metric,
    set: GraphSettings,
    tail: usize,
    sample: &[Vec<f32>],
) -> InplaceIndex {
    InplaceIndex::new(dim, metric, set, tail, sample).repair_later(tail)
}

/// The settings of the graph by the names of the tier: `graph.M`, `graph.prunedDegree`, `graph.efConstruction`, `graph.alpha`.
fn settings(cfg: &Config) -> Result<GraphSettings, Error> {
    let g = &cfg.graph;
    let cap = 2 * g.m as usize;
    if !g.sq8_only || cap > store::MAX_LINKS {
        return Err(Error::Argument(format!(
            "graph.inPlace keeps the 8-bit codes alone: it needs graph.sq8 and graph.sq8Only, and graph.M of at most {}",
            store::MAX_LINKS / 2
        )));
    }
    Ok(GraphSettings {
        degree: match g.pruned_degree {
            0 => cap,
            d => d as usize,
        },
        cap,
        ef_build: g.ef_construction as usize,
        alpha: g.alpha,
        ..GraphSettings::default()
    })
}
