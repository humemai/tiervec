//! The snapshot file `<database>.dkindex`: the codes, the lists, the quantizer, and two change-log rows (`seq` and its random tag): the
//! last one applied, and the newest one that any of its rows may come from. Written to a temporary file, synced, then renamed over the old one. A CRC-32 of everything ends it.
//!
//! Why a file and not blobs: blobs would pass through the WAL under the write lock, and a snapshot of 1,000,000 rows is about 1 GB.

use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::Path;
use std::sync::PoisonError;
use std::sync::atomic::Ordering::Relaxed;

use diskann_quantization::scalar::ScalarQuantizer;

use crate::graph::{Build, Graph, START, Slots};

const MAGIC: &[u8; 8] = b"DKSNAP02";

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Anchor {
    pub seq: i64,
    pub tag: i64,
}

struct Crc<T> {
    inner: T,
    h: crc32fast::Hasher,
    n: u64,
}
impl<W: Write> Crc<W> {
    fn put(&mut self, b: &[u8]) -> io::Result<()> {
        self.h.update(b);
        self.n += b.len() as u64;
        self.inner.write_all(b)
    }
    fn u32(&mut self, x: u32) -> io::Result<()> {
        self.put(&x.to_le_bytes())
    }
    fn i64(&mut self, x: i64) -> io::Result<()> {
        self.put(&x.to_le_bytes())
    }
}
struct Rd(BufReader<File>);
impl Rd {
    fn take(&mut self, n: usize) -> io::Result<Vec<u8>> {
        let mut b = vec![0; n];
        self.0.read_exact(&mut b)?;
        Ok(b)
    }
    fn u32(&mut self) -> io::Result<u32> {
        let mut b = [0; 4];
        self.0.read_exact(&mut b)?;
        Ok(u32::from_le_bytes(b))
    }
    fn i64(&mut self) -> io::Result<i64> {
        let mut b = [0; 8];
        self.0.read_exact(&mut b)?;
        Ok(i64::from_le_bytes(b))
    }
}

fn head(dim: usize, l2: bool, b: Build) -> [u32; 6] {
    [
        dim as u32,
        l2 as u32,
        b.degree as u32,
        b.l_build as u32,
        b.alpha.to_bits(),
        b.saturate as u32,
    ]
}

/// Writes the snapshot and returns its size. `hook` names the two points at which a test kills the process.
pub fn save(
    path: &Path,
    g: &Graph,
    slots: (&Slots, &[u32]),
    l2: bool,
    b: Build,
    at: Anchor,
    seen: Anchor,
    hook: fn(&str),
) -> io::Result<u64> {
    let tmp = path.with_extension("dkindex.tmp");
    let mut w = Crc {
        inner: BufWriter::with_capacity(1 << 20, File::create(&tmp)?),
        h: crc32fast::Hasher::new(),
        n: 0,
    };
    let mem = g.mem();
    w.put(MAGIC)?;
    for x in head(mem.dim, l2, b) {
        w.u32(x)?;
    }
    w.i64(at.seq)?;
    w.i64(at.tag)?;
    w.i64(seen.seq)?;
    w.i64(seen.tag)?;
    w.u32(g.quant.scale().to_bits())?;
    for x in g.quant.shift() {
        w.u32(x.to_bits())?;
    }
    let used = mem.used.load(Relaxed);
    w.u32(used)?;
    let mut retired = vec![false; used as usize];
    let mut free = vec![false; used as usize];
    // `slots.1` are the retired slots that a running pass holds
    let (slots, in_pass) = slots;
    slots
        .retired
        .iter()
        .chain(in_pass)
        .for_each(|s| retired[*s as usize] = true);
    slots.free.iter().for_each(|s| free[*s as usize] = true);
    for i in 0..used {
        if i == used / 2 {
            hook("snapshot-mid");
        }
        // 0 free, 1 live, 2 deleted with edges that may still point to it
        let kind: u32 = if free[i as usize] {
            0
        } else if retired[i as usize] {
            2
        } else {
            1
        };
        w.u32(kind)?;
        if kind == 0 {
            continue;
        }
        let s = mem.slot(i);
        w.i64(s.row.load(Relaxed))?;
        w.put(&s.code.read().unwrap_or_else(PoisonError::into_inner))?;
        let nb = s.nb.read().unwrap_or_else(PoisonError::into_inner);
        w.u32(nb.len() as u32)?;
        for n in nb.iter() {
            w.u32(*n)?;
        }
    }
    let crc = w.h.clone().finalize();
    w.inner.write_all(&crc.to_le_bytes())?;
    let bytes = w.n + 4;
    let f = w.inner.into_inner().map_err(|e| e.into_error())?;
    f.sync_all()?;
    hook("snapshot-before-rename");
    fs::rename(&tmp, path)?;
    // makes the rename durable; Windows cannot open a directory as a file, and NTFS journals the rename itself
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        // the parent of a bare file name is the empty path
        let dir = if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir
        };
        File::open(dir)?.sync_all()?;
    }
    Ok(bytes)
}

fn check_crc(path: &Path) -> io::Result<bool> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    if len < 12 {
        return Ok(false);
    }
    let mut h = crc32fast::Hasher::new();
    let mut left = len - 4;
    let mut buf = vec![0; 1 << 20];
    while left > 0 {
        let n = buf.len().min(left as usize);
        f.read_exact(&mut buf[..n])?;
        h.update(&buf[..n]);
        left -= n as u64;
    }
    let mut c = [0; 4];
    f.read_exact(&mut c)?;
    Ok(u32::from_le_bytes(c) == h.finalize())
}

/// Reads a snapshot. `Err` carries why it cannot be used.
pub fn load(
    path: &Path,
    dim: usize,
    l2: bool,
    b: Build,
) -> Result<(Graph, Slots, Anchor, Anchor), String> {
    match check_crc(path) {
        Ok(true) => {}
        Ok(false) => return Err("damaged snapshot (checksum)".into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err("no snapshot".into()),
        Err(e) => return Err(format!("unreadable snapshot: {e}")),
    }
    type Loaded = (Graph, Slots, Anchor, Anchor);
    let parse = || -> Result<Loaded, Box<dyn std::error::Error>> {
        let mut r = Rd(BufReader::with_capacity(1 << 20, File::open(path)?));
        if r.take(8)? != MAGIC {
            return Err("not a snapshot of this version".into());
        }
        for want in head(dim, l2, b) {
            if r.u32()? != want {
                return Err("snapshot of other settings".into());
            }
        }
        let at = Anchor {
            seq: r.i64()?,
            tag: r.i64()?,
        };
        let seen = Anchor {
            seq: r.i64()?,
            tag: r.i64()?,
        };
        let scale = f32::from_bits(r.u32()?);
        let mut shift = Vec::with_capacity(dim);
        for _ in 0..dim {
            shift.push(f32::from_bits(r.u32()?));
        }
        let g = Graph::new(dim, b, ScalarQuantizer::new(scale, shift, None))?;
        let mut slots = Slots::default();
        let used = r.u32()?;
        g.mem().used.store(used, Relaxed);
        for i in 0..used {
            let kind = r.u32()?;
            if kind == 0 {
                slots.free.push(i);
                continue;
            }
            let row = r.i64()?;
            let code = r.take(dim)?;
            let n = r.u32()? as usize;
            let mut nb = Vec::with_capacity(n);
            for _ in 0..n {
                nb.push(r.u32()?);
            }
            let s = g.ix.provider().slot(i);
            s.row.store(row, Relaxed);
            *s.code.write().unwrap_or_else(PoisonError::into_inner) = code.into();
            *s.nb.write().unwrap_or_else(PoisonError::into_inner) = nb;
            s.dead.store(kind == 2, Relaxed);
            if kind == 2 {
                slots.retired.push(i);
            } else if i != START {
                g.rows().insert(row, i);
            }
        }
        Ok((g, slots, at, seen))
    };
    parse().map_err(|e| e.to_string())
}
