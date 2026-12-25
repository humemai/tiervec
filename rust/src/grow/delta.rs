//! The changes of one growth as bytes, for a host that keeps a grown segment as the image that it was first written as and the growths since
//! (the SQLite adapter, `_tv_delta`). `apply` of the delta to the segment that the growth was made from gives the grown segment, row for row.
//!
//! All numbers are little-endian. A header (magic, rows before and after, dimension, the entry row, the top layer, the range of the versions,
//! the file length, the measured effort and the rows changed since), then three lists, each behind its count, and the CRC-32C of all of it:
//!
//! - the rows that hold a new vector (the ones that were taken back and the new ones): row, id, version, the three numbers of its codes, and
//!   the codes;
//! - the lists of the layers above 0 that changed: row, layer, links;
//! - the lists of layer 0 that changed: row, length, and one byte a link, the place that the link had in the list before, or 255 and the row.

use super::Segment;
use crate::crc32c::crc32c;
use crate::error::Error;

const MAGIC: u32 = 0x3144_5654;
/// a delta in which rows changed their id (`repairDeletes`): a reader that does not know it refuses it
const MAGIC_MOVED: u32 = 0x3244_5654;
/// the byte of a link that was not in the list before, or was at a place that one byte cannot name; its row follows
const NEW: u8 = u8::MAX;

fn bad(what: impl Into<String>) -> Error {
    Error::corrupt("DELTA", what.into())
}

fn put_u16(to: &mut Vec<u8>, x: usize) {
    to.extend_from_slice(&u16::try_from(x).unwrap_or(u16::MAX).to_le_bytes());
}

fn put_u32(to: &mut Vec<u8>, x: usize) {
    to.extend_from_slice(&(x as u32).to_le_bytes());
}

fn put_u64(to: &mut Vec<u8>, x: u64) {
    to.extend_from_slice(&x.to_le_bytes());
}

/// puts the number of the entries of a list where `at` left room for it
fn set_count(to: &mut [u8], at: usize, count: usize) {
    to[at..at + 4].copy_from_slice(&(count as u32).to_le_bytes());
}

struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let (now, rest) = self
            .0
            .split_at_checked(n)
            .ok_or_else(|| bad("the delta ends in the middle"))?;
        self.0 = rest;
        Ok(now)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        Ok(self.take(N)?.try_into().expect("N bytes"))
    }

    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.array::<1>()?[0])
    }

    fn u16(&mut self) -> Result<usize, Error> {
        Ok(usize::from(u16::from_le_bytes(self.array()?)))
    }

    fn u32(&mut self) -> Result<usize, Error> {
        Ok(u32::from_le_bytes(self.array()?) as usize)
    }

    fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn i64(&mut self) -> Result<i64, Error> {
        Ok(i64::from_le_bytes(self.array()?))
    }

    fn f32(&mut self) -> Result<f32, Error> {
        Ok(f32::from_le_bytes(self.array()?))
    }

    /// a row below `n`
    fn row(&mut self, n: usize) -> Result<usize, Error> {
        let r = self.u32()?;
        if r < n {
            Ok(r)
        } else {
            Err(bad(format!("row {r} of {n}")))
        }
    }
}

/// the rows of `taken` that hold another id than in `base`
pub(crate) fn moved<'a>(
    base: &'a Segment,
    new: &'a Segment,
    taken: &'a [u32],
) -> impl Iterator<Item = usize> + 'a {
    taken
        .iter()
        .map(|&r| r as usize)
        .filter(|&r| base.ids[r] != new.ids[r])
}

/// The delta from `base` to `new`, which `base.grow` made and which took the rows `taken` back.
pub(crate) fn encode(base: &Segment, new: &Segment, taken: &[u32]) -> Result<Vec<u8>, Error> {
    let (n, end) = (base.info.n, new.info.n);
    let (Some(q), Some(versions)) = (new.sq8.as_ref(), new.versions.as_ref()) else {
        return Err(bad("a delta is made of a segment with codes and versions"));
    };
    let mut out = Vec::new();
    let magic = match moved(base, new, taken).next() {
        Some(_) => MAGIC_MOVED,
        None => MAGIC,
    };
    put_u32(&mut out, magic as usize);
    put_u64(&mut out, n as u64);
    put_u64(&mut out, end as u64);
    put_u32(&mut out, new.info.dim);
    put_u64(&mut out, new.info.entry_row as u64);
    put_u32(&mut out, new.info.max_level);
    put_u64(&mut out, new.info.ver_min as u64);
    put_u64(&mut out, new.info.ver_max as u64);
    put_u64(&mut out, new.info.file_length);
    put_u32(&mut out, new.info.measured_effort as usize);
    put_u32(&mut out, new.info.changed_since_measured as usize);

    put_u32(&mut out, taken.len() + (end - n));
    for r in taken.iter().map(|&r| r as usize).chain(n..end) {
        put_u32(&mut out, r);
        put_u64(&mut out, new.ids[r] as u64);
        put_u64(&mut out, versions[r] as u64);
        for x in [q.base[r], q.delta[r], q.norm[r]] {
            out.extend_from_slice(&x.to_le_bytes());
        }
        out.extend(q.codes.row(r).iter().map(|&c| c as u8));
    }

    let (at, mut count) = (out.len(), 0);
    put_u32(&mut out, 0);
    for r in 0..end {
        for l in 1..=usize::from(new.level[r]) {
            let list = new.upper(r as u32, l);
            let before: &[u32] = if r < n { base.upper(r as u32, l) } else { &[] };
            if list != before {
                put_u32(&mut out, r);
                out.push(l as u8);
                put_u16(&mut out, list.len());
                for &x in list {
                    put_u32(&mut out, x as usize);
                }
                count += 1;
            }
        }
    }
    set_count(&mut out, at, count);

    let (at, mut count) = (out.len(), 0);
    put_u32(&mut out, 0);
    let shared = base.grown.as_ref().zip(new.grown.as_ref());
    for r in 0..end {
        // a chunk that the two segments share holds no changed list
        if r < n && shared.is_some_and(|(a, b)| a.shares_row(b, r)) {
            continue;
        }
        let list = new.links0(r);
        let before: &[u32] = if r < n { base.links0(r) } else { &[] };
        if list == before {
            continue;
        }
        put_u32(&mut out, r);
        put_u16(&mut out, list.len());
        for &x in list {
            match before.iter().position(|&y| y == x) {
                Some(i) if i < usize::from(NEW) => out.push(i as u8),
                _ => {
                    out.push(NEW);
                    put_u32(&mut out, x as usize);
                }
            }
        }
        count += 1;
    }
    set_count(&mut out, at, count);

    let crc = crc32c(&out);
    out.extend_from_slice(&crc.to_le_bytes());
    Ok(out)
}

/// The segment that the growth with the delta `bytes` made from `base`. A delta that was cut or changed, or that was made from another
/// segment, is refused.
#[cfg(test)]
pub(crate) fn apply(base: &Segment, bytes: &[u8]) -> Result<Segment, Error> {
    let mut replay = Replay::new(base)?;
    replay.apply(bytes)?;
    Ok(replay.finish())
}

/// Deltas applied one after the other to one copy of a segment, so that each costs what it changed and not a copy of the segment. After an
/// error the segment is dropped.
pub(crate) struct Replay {
    out: Segment,
    /// the rows of the segment that it started from: the others are not in the order by id until `finish`
    from: usize,
    /// the rows below `from` that changed their id
    moved: Vec<u32>,
}

impl Replay {
    pub(crate) fn new(base: &Segment) -> Result<Replay, Error> {
        if !super::takes(base) {
            return Err(bad("a delta of a segment that does not grow"));
        }
        base.check_upper()?;
        Ok(Replay {
            out: base.copy_to_grow()?,
            from: base.info.n,
            moved: Vec::new(),
        })
    }

    pub(crate) fn finish(mut self) -> Segment {
        self.moved.sort_unstable();
        self.moved.dedup();
        self.out.index_new_rows(self.from, &self.moved);
        self.out
    }

    pub(crate) fn apply(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let Some((body, crc)) = bytes.split_last_chunk::<4>() else {
            return Err(bad("the delta ends in the middle"));
        };
        if crc32c(body) != u32::from_le_bytes(*crc) {
            return Err(bad(
                "the checksum of the delta does not match: it was cut or changed",
            ));
        }
        let mut c = Cursor(body);
        let magic = c.u32()?;
        if magic != MAGIC as usize && magic != MAGIC_MOVED as usize {
            return Err(bad("this is not a delta"));
        }
        let (n, end) = (c.u64()? as usize, c.u64()? as usize);
        let dim = c.u32()?;
        if self.out.info.n != n || self.out.info.dim != dim || end < n {
            return Err(bad(format!(
                "the delta is of a segment of {n} rows of dimension {dim}, not of this one"
            )));
        }
        let entry = c.u64()? as usize;
        let max_level = c.u32()?;
        let (ver_min, ver_max) = (c.i64()?, c.i64()?);
        let file_length = c.u64()?;
        let (effort, changed) = (c.u32()?, c.u32()?);
        let count = c.u32()?;
        // each new row is in the list, so a count that the bytes cannot hold is refused before the arrays are made
        if entry >= end || count < end - n || count > c.0.len() / (32 + dim) {
            return Err(bad("the delta does not hold its rows"));
        }
        self.out.extend_to(end);
        let out = &mut self.out;
        let mut fresh = vec![false; end - n];
        for _ in 0..count {
            let r = c.row(end)?;
            let (id, ver) = (c.i64()?, c.i64()?);
            let (b, d, norm) = (c.f32()?, c.f32()?, c.f32()?);
            let codes = c.take(dim)?;
            if r >= n {
                fresh[r - n] = true;
            } else if out.ids[r] != id {
                if magic != MAGIC_MOVED as usize {
                    return Err(bad(format!("row {r} is taken by another id")));
                }
                if r < self.from {
                    self.moved.push(r as u32);
                }
            }
            out.ids[r] = id;
            if let Some(v) = &mut out.versions {
                v[r] = ver;
            }
            let q = out.sq8.as_mut().expect("takes");
            (q.base[r], q.delta[r], q.norm[r]) = (b, d, norm);
            for (to, &from) in q.codes.row_mut(r).iter_mut().zip(codes) {
                *to = from as i8;
            }
        }
        if fresh.contains(&false) {
            return Err(bad("a new row of the delta has no vector"));
        }
        let mut list = Vec::new();
        for _ in 0..c.u32()? {
            let r = c.row(end)?;
            let l = usize::from(c.u8()?);
            if l == 0 || l > usize::from(out.level[r]) {
                return Err(bad(format!("row {r} has no layer {l}")));
            }
            list.clear();
            for _ in 0..c.u16()? {
                list.push(c.row(end)? as u32);
            }
            out.set_upper(r as u32, l, &list);
        }

        let width = out.slot_width();
        for _ in 0..c.u32()? {
            let r = c.row(end)?;
            let len = c.u16()?;
            if len >= width {
                return Err(bad(format!("the list of row {r} has {len} links")));
            }
            list.clear();
            for _ in 0..len {
                let at = c.u8()?;
                let x = if at == NEW {
                    c.row(end)? as u32
                } else {
                    *out.links0(r)
                        .get(usize::from(at))
                        .ok_or_else(|| bad(format!("row {r} had no link at {at}")))?
                };
                list.push(x);
            }
            out.set_links0(r as u32, &list);
        }
        if !c.0.is_empty() {
            return Err(bad("bytes follow the delta"));
        }
        out.info.entry_row = entry;
        out.info.max_level = max_level;
        out.info.ver_min = ver_min;
        out.info.ver_max = ver_max;
        out.info.file_length = file_length;
        out.info.measured_effort = effort as u32;
        out.info.changed_since_measured = changed as u32;
        Ok(())
    }
}
