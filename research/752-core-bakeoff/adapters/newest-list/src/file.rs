//! The `list` file of a save: which rows the inner library holds (with their tags) and the rows still in the list, oldest first, with a CRC32 of all of it.
use std::io::Write;
use std::path::Path;

const MAGIC: &[u8; 8] = b"BKLIST01";

pub struct Saved {
    pub dim: usize,
    pub cosine: bool,
    pub built: bool,
    pub inner: Vec<(u64, Option<u32>)>,
    pub list: Vec<(u64, Option<u32>, Vec<f32>)>,
}

fn row(out: &mut Vec<u8>, id: u64, tag: Option<u32>) {
    out.extend(id.to_le_bytes());
    out.push(u8::from(tag.is_some()));
    out.extend(tag.unwrap_or(0).to_le_bytes());
}

impl Saved {
    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        let mut out = Vec::new();
        out.extend(MAGIC);
        out.extend((self.dim as u64).to_le_bytes());
        out.push(u8::from(self.cosine));
        out.push(u8::from(self.built));
        out.extend((self.inner.len() as u64).to_le_bytes());
        for (id, tag) in &self.inner {
            row(&mut out, *id, *tag);
        }
        out.extend((self.list.len() as u64).to_le_bytes());
        for (id, tag, v) in &self.list {
            row(&mut out, *id, *tag);
            for x in v {
                out.extend(x.to_le_bytes());
            }
        }
        let crc = crc32fast::hash(&out);
        out.extend(crc.to_le_bytes());
        let mut f = std::fs::File::create_new(path)?;
        f.write_all(&out)?;
        f.sync_all()
    }

    pub fn read(path: &Path) -> Result<Saved, String> {
        let all = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let bad = || format!("{}: not a whole list file", path.display());
        let (body, crc) = all.split_last_chunk::<4>().ok_or_else(bad)?;
        if crc32fast::hash(body) != u32::from_le_bytes(*crc) {
            return Err(bad());
        }
        Self::parse(body).ok_or_else(bad)
    }

    fn parse(mut b: &[u8]) -> Option<Saved> {
        fn take<const N: usize>(b: &mut &[u8]) -> Option<[u8; N]> {
            let (head, rest) = b.split_first_chunk::<N>()?;
            *b = rest;
            Some(*head)
        }
        let b = &mut b;
        if &take::<8>(b)? != MAGIC {
            return None;
        }
        let dim = u64::from_le_bytes(take(b)?) as usize;
        let cosine = take::<1>(b)?[0] != 0;
        let built = take::<1>(b)?[0] != 0;
        let one = |b: &mut &[u8]| {
            let id = u64::from_le_bytes(take(b)?);
            let has = take::<1>(b)?[0] != 0;
            let tag = u32::from_le_bytes(take(b)?);
            Some((id, has.then_some(tag)))
        };
        let mut inner = Vec::new();
        for _ in 0..u64::from_le_bytes(take(b)?) {
            inner.push(one(b)?);
        }
        let mut list = Vec::new();
        for _ in 0..u64::from_le_bytes(take(b)?) {
            let (id, tag) = one(b)?;
            let mut v = Vec::new();
            for _ in 0..dim {
                v.push(f32::from_le_bytes(take(b)?));
            }
            list.push((id, tag, v));
        }
        b.is_empty().then_some(Saved {
            dim,
            cosine,
            built,
            inner,
            list,
        })
    }
}
