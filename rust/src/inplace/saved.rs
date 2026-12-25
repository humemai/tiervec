//! Research only: the whole index in one private file (`INPLACE`), so that a test program can save it and read it back. It is no part of the
//! file format and says nothing of how the index would live in SQLite.

use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::Path;

use super::store::{Factors, LIVE};
use super::*;
use crate::Error;

pub(crate) const FILE: &str = "INPLACE";
const MAGIC: &[u8; 8] = b"TVINPL01";

/// The numbers of the file, one after another.
struct In<R>(R);

impl<R: Read> In<R> {
    fn some<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let mut b = [0; N];
        self.0.read_exact(&mut b)?;
        Ok(b)
    }

    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.some::<1>()?[0])
    }

    fn u32(&mut self) -> io::Result<u32> {
        self.some().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> io::Result<u64> {
        self.some().map(u64::from_le_bytes)
    }

    fn floats(&mut self, n: usize) -> io::Result<Vec<f32>> {
        (0..n)
            .map(|_| self.some().map(f32::from_le_bytes))
            .collect()
    }
}

impl InplaceIndex {
    /// Writes the index to `dir`, and nothing of a deleted row: a slot without one is a
    /// single byte, and of the tails the live rows are written. No other write runs beside it (the caller's lock).
    pub(crate) fn save(&self, dir: &Path) -> Result<(), Error> {
        self.repair_now(usize::MAX);
        let path = dir.join(FILE);
        let write = || -> io::Result<()> {
            let file = std::fs::File::create(&path)?;
            let mut out = BufWriter::with_capacity(1 << 20, file);
            let g = &self.graph;
            let table = Arc::clone(&self.view.load().table);
            let (minted, _) = g.store.counts();
            let rows = self.tail_live();
            out.write_all(MAGIC)?;
            for n in [
                self.dim() as u64,
                match g.metric {
                    Metric::L2 => 0,
                    Metric::Cosine => 1,
                    Metric::Dot => 2,
                },
                self.version.load(Ordering::Relaxed),
                g.mean.len() as u64,
                minted as u64,
                rows.len() as u64,
            ] {
                out.write_all(&n.to_le_bytes())?;
            }
            let floats = |out: &mut BufWriter<std::fs::File>, v: &[f32]| {
                v.iter().try_for_each(|x| out.write_all(&x.to_le_bytes()))
            };
            floats(&mut out, &g.mean)?;
            let mut one = Vec::new();
            for slot in 0..minted as u32 {
                one.clear();
                table.save(slot, &mut one);
                out.write_all(&one)?;
            }
            for (id, v) in &rows {
                out.write_all(&id.to_le_bytes())?;
                floats(&mut out, v)?;
            }
            out.into_inner()?.sync_all()
        };
        write().map_err(Error::io(&path))
    }

    /// Reads what `save` wrote. The degree of `set` has to hold the lists of the file.
    pub(crate) fn read(
        dir: &Path,
        set: GraphSettings,
        tail_rows: usize,
    ) -> Result<InplaceIndex, Error> {
        let path = dir.join(FILE);
        let io = Error::io(&path);
        let bad = |what: &str| Error::corrupt(FILE, what);
        let mut from = In(BufReader::with_capacity(
            1 << 20,
            std::fs::File::open(&path).map_err(&io)?,
        ));
        if &from.some::<8>().map_err(&io)? != MAGIC {
            return Err(bad("not a saved in-place index"));
        }
        let mut head = [0u64; 6];
        for n in &mut head {
            *n = from.u64().map_err(&io)?;
        }
        let [dim, metric, version, mean, minted, tail] = head;
        let metric = match metric {
            0 => Metric::L2,
            1 => Metric::Cosine,
            2 => Metric::Dot,
            _ => return Err(bad("unknown metric")),
        };
        if dim == 0
            || dim > 1 << 20
            || (mean != 0 && mean != dim)
            || !(1..1 << 32).contains(&minted)
        {
            return Err(bad("bad sizes"));
        }
        let (dim, minted) = (dim as usize, minted as usize);
        let mean = from.floats(mean as usize).map_err(&io)?;
        let cap = set.cap;
        let graph = Graph::new(dim, metric, set, mean);
        let store = &graph.store;
        let mut table = store.grown(&store.table());
        let mut slots = IdMap::new();
        let mut free = Vec::new();
        for slot in 0..minted as u32 {
            if slot as usize == table.slots() {
                table = store.grown(&table);
            }
            if from.u8().map_err(&io)? == 0 {
                free.push(slot);
                continue;
            }
            let f = from.floats(5).map_err(&io)?;
            let parent = from.u32().map_err(&io)?;
            let id = from.u64().map_err(&io)? as i64;
            let born = from.u64().map_err(&io)?;
            let links = usize::from(from.u8().map_err(&io)?);
            if links > cap {
                return Err(bad("a list is longer than graph.M allows"));
            }
            let mut list = Vec::with_capacity(links);
            for _ in 0..links {
                list.push(from.u32().map_err(&io)?);
            }
            if list.iter().any(|&x| x as usize >= minted)
                || (slot != START && parent as usize >= minted)
            {
                return Err(bad("a link past the last slot"));
            }
            let mut code = vec![0u8; dim];
            from.0.read_exact(&mut code).map_err(&io)?;
            let code: Vec<i8> = code.into_iter().map(|c| c as i8).collect();
            let factors = Factors {
                base: f[0],
                delta: f[1],
                norm: f[2],
                shift: f[3],
                sum: f[4],
            };
            // SAFETY: nobody else knows this store yet
            unsafe { store.write(&table, slot, &code, factors, id, born) };
            table.set_links(slot, &list);
            table.set_parent(slot, parent);
            store.publish(&table, slot);
            if slot != START {
                if slots.get(id, |s| table.id(s)).is_some() {
                    return Err(bad("an id twice"));
                }
                slots.insert(id, slot, |s| table.id(s));
            }
        }
        if table.died(START) != LIVE {
            return Err(bad("no start"));
        }
        store.restore(minted, free);
        let index = InplaceIndex {
            view: Cell::new(Arc::new(View {
                table: Arc::new(table),
                linked: Vec::new(),
                tails: vec![Arc::new(Tail::new(dim, tail_rows))],
            })),
            graph,
            version: AtomicU64::new(version),
            writer: Mutex::new(Writer {
                slots,
                tail_of: HashMap::new(),
                linked_at: Vec::new(),
            }),
            sealing: Mutex::new(Scratch::default()),
            repairing: Mutex::new(Scratch::default()),
            waiting: Mutex::new(Vec::new()),
            repair_later: 0,
            tail_rows,
        };
        for _ in 0..tail {
            let id = from.u64().map_err(&io)? as i64;
            let v = from.floats(dim).map_err(&io)?;
            index.write([(id, &v[..])], &[]);
        }
        Ok(index)
    }
}
