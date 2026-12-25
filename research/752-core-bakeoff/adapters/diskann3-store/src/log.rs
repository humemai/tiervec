//! The redo log beside a saved file (`"log": true` in `params`): what each add and delete changed (the code, and every adjacency list that is not
//! what it was), so that an open applies the changes to the memory instead of running the graph search and prune again.
//!
//! `<saved file>.log`: `magic, CRC of the saved file it follows, slots of the store that wrote it, CRC of these`, then one record per operation: `length, CRC-32 of the payload, payload`. A
//! record that is cut short or does not match its CRC ends the log (a crash while appending): the operations before it stand.
//!
//! It lies beside the saved file, not under its path: whoever measures, copies, or removes a save takes both.
//!
//! What it is not: the log is not synced to disk per operation (a database has its own log as the truth, and replays what this one lacks).

use crate::store::{FREE, LIVE, START, Store};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"BKDANNL\0";
const HEADER: u64 = 20;
const ADD: u8 = 1;
const DELETE: u8 = 2;

pub fn path_of(saved: &Path) -> PathBuf {
    let mut p = saved.as_os_str().to_owned();
    p.push(".log");
    p.into()
}

/// The CRC that a saved file ends with.
pub fn crc_of(saved: &Path) -> io::Result<u32> {
    let mut f = File::open(saved)?;
    f.seek(io::SeekFrom::End(-4))?;
    let mut b = [0; 4];
    f.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

/// The slots of the store that wrote the log of this saved file; 0 without such a log. A load needs at least as many to replay it.
pub fn slots_of(saved: &Path) -> usize {
    let mut head = [0; HEADER as usize];
    let read = File::open(path_of(saved)).and_then(|mut f| f.read_exact(&mut head));
    let ours = read.is_ok()
        && &head[..8] == MAGIC
        && crc_of(saved).is_ok_and(|c| head[8..12] == c.to_le_bytes())
        && head[16..] == crc32fast::hash(&head[..16]).to_le_bytes();
    if ours {
        u32::from_le_bytes([head[12], head[13], head[14], head[15]]) as usize
    } else {
        0
    }
}

/// Two handles on one log would overwrite each other's records.
fn lock(file: &File) -> io::Result<()> {
    file.try_lock()
        .map_err(|e| io::Error::other(format!("the log is in use by another handle: {e}")))
}

fn header(crc: u32, slots: usize) -> [u8; HEADER as usize] {
    let mut h = [0; HEADER as usize];
    h[..8].copy_from_slice(MAGIC);
    h[8..12].copy_from_slice(&crc.to_le_bytes());
    h[12..16].copy_from_slice(&(slots as u32).to_le_bytes());
    let own = crc32fast::hash(&h[..16]);
    h[16..].copy_from_slice(&own.to_le_bytes());
    h
}

/// Whether a log beside this saved file holds records of it: writes that a load without the log would lose.
pub fn has_records(saved: &Path) -> io::Result<bool> {
    let mut f = match File::open(path_of(saved)) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let mut head = [0; 12];
    if f.metadata()?.len() <= HEADER {
        return Ok(false);
    }
    f.read_exact(&mut head)?;
    Ok(&head[..8] == MAGIC && head[8..] == crc_of(saved)?.to_le_bytes())
}

pub struct Log {
    pub path: PathBuf,
    file: File,
    /// the slots whose list the running operation has changed
    pub dirty: HashSet<u32>,
    buf: Vec<u8>,
    pub bytes: u64,
    pub records: u64,
}

impl Log {
    /// A new, empty log for the file that was just saved.
    pub fn create(saved: &Path, slots: usize) -> io::Result<Self> {
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path_of(saved))?;
        lock(&file)?;
        Self::start(file, saved, slots)
    }

    /// Empties a log file that this handle has locked and writes its header.
    fn start(mut file: File, saved: &Path, slots: usize) -> io::Result<Self> {
        file.set_len(0)?;
        file.seek(io::SeekFrom::Start(0))?;
        file.write_all(&header(crc_of(saved)?, slots))?;
        Ok(Self::on(file, saved))
    }

    fn on(file: File, saved: &Path) -> Self {
        Self {
            path: path_of(saved),
            file,
            dirty: HashSet::new(),
            buf: Vec::new(),
            bytes: 0,
            records: 0,
        }
    }

    /// Appends the record of one operation: `code` for an add, none for a delete.
    pub fn append(
        &mut self,
        store: &Store,
        slot: u32,
        id: u64,
        code: Option<&[u8]>,
    ) -> io::Result<()> {
        let b = &mut self.buf;
        b.clear();
        b.extend_from_slice(&[0; 8]);
        b.push(if code.is_some() { ADD } else { DELETE });
        b.extend_from_slice(&slot.to_le_bytes());
        b.extend_from_slice(&id.to_le_bytes());
        b.extend_from_slice(code.unwrap_or_default());
        b.extend_from_slice(&(self.dirty.len() as u32).to_le_bytes());
        let mut list = Vec::new();
        for &x in &self.dirty {
            store.links(x, &mut list);
            b.extend_from_slice(&x.to_le_bytes());
            b.extend_from_slice(&(list.len() as u32).to_le_bytes());
            for &n in &list {
                b.extend_from_slice(&n.to_le_bytes());
            }
        }
        self.dirty.clear();
        let len = (b.len() - 8) as u32;
        let crc = crc32fast::hash(&b[8..]);
        b[..4].copy_from_slice(&len.to_le_bytes());
        b[4..8].copy_from_slice(&crc.to_le_bytes());
        self.file.write_all(b)?;
        self.bytes += b.len() as u64;
        self.records += 1;
        Ok(())
    }
}

fn take<'a>(p: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, tail) = p.split_at_checked(n)?;
    *p = tail;
    Some(head)
}

fn word(p: &mut &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(take(p, 4)?.try_into().ok()?))
}

/// One record into the store. `None`: it names a slot or a length that the store does not have.
fn apply(
    mut p: &[u8],
    store: &Store,
    ids: &mut HashMap<u64, u32>,
    minted: &mut usize,
) -> Option<()> {
    let kind = *take(&mut p, 1)?.first()?;
    let slot = word(&mut p)?;
    let id = u64::from_le_bytes(take(&mut p, 8)?.try_into().ok()?);
    let in_range = |x: u32| (x as usize) < store.slots;
    if slot == START || !in_range(slot) {
        return None;
    }
    *minted = (*minted).max(slot as usize + 1);
    match kind {
        ADD => {
            let code = take(&mut p, store.code_bytes)?;
            if id >= 1 << 63 || store.state(slot) != FREE || ids.insert(id, slot).is_some() {
                return None;
            }
            // SAFETY: the store is not shared yet
            unsafe { store.code_mut(slot) }.copy_from_slice(code);
            store.set_id(slot, id);
            store.set_state(slot, LIVE);
        }
        DELETE => {
            if ids.remove(&id) != Some(slot) {
                return None;
            }
            store.set_state(slot, FREE);
        }
        _ => return None,
    }
    let mut list = Vec::with_capacity(store.max_degree);
    for _ in 0..word(&mut p)? {
        let x = word(&mut p)?;
        let n = word(&mut p)? as usize;
        if !in_range(x) || n > store.max_degree {
            return None;
        }
        list.clear();
        for _ in 0..n {
            list.push(word(&mut p).filter(|&y| in_range(y))?);
        }
        *minted = (*minted).max(x as usize + 1);
        store.write_links(x, &list, true);
    }
    p.is_empty().then_some(())
}

/// Applies the log of a saved file to the store it was loaded into, cuts off a torn end, and returns the log to append to. No log, or the log of
/// another saved file (a crash between a save and its new log): an empty log.
pub fn replay(saved: &Path, store: &Store, ids: &mut HashMap<u64, u32>) -> io::Result<Log> {
    let path = path_of(saved);
    let file = match File::options().read(true).write(true).open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Log::create(saved, store.slots),
        Err(e) => return Err(e),
    };
    lock(&file)?;
    let len = file.metadata()?.len();
    let mut r = BufReader::with_capacity(1 << 20, &file);
    let mut head = [0; HEADER as usize];
    if len < HEADER {
        drop(r);
        return Log::start(file, saved, store.slots);
    }
    r.read_exact(&mut head)?;
    if &head[..8] != MAGIC || head[8..12] != crc_of(saved)?.to_le_bytes() {
        drop(r);
        return Log::start(file, saved, store.slots);
    }
    let mut end = HEADER;
    let mut records = 0;
    let mut minted = store.free.lock().minted;
    let mut payload = Vec::new();
    while len - end >= 8 {
        let mut h = [0; 8];
        r.read_exact(&mut h)?;
        let n = u64::from(u32::from_le_bytes([h[0], h[1], h[2], h[3]]));
        // a length of 0 is not a record: a crash can leave zeros at the end of a file, and they pass the CRC
        if n == 0 || n > len - end - 8 {
            break;
        }
        payload.resize(n as usize, 0);
        r.read_exact(&mut payload)?;
        if h[4..] != crc32fast::hash(&payload).to_le_bytes() {
            break;
        }
        // a whole record with a right CRC that does not fit the index is damage, not a torn end
        apply(&payload, store, ids, &mut minted)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "damaged log"))?;
        end += 8 + n;
        records += 1;
    }
    drop(r);
    let mut free = store.free.lock();
    free.minted = minted;
    free.queue = (START + 1..minted as u32)
        .filter(|&s| store.state(s) != LIVE)
        .inspect(|&s| store.set_state(s, FREE))
        .collect();
    free.current.clear();
    free.previous.clear();
    drop(free);
    let mut file = file;
    // the records appended from here on may use any slot of this store
    file.seek(io::SeekFrom::Start(0))?;
    file.write_all(&header(crc_of(saved)?, store.slots))?;
    file.set_len(end)?;
    file.seek(io::SeekFrom::Start(end))?;
    let mut log = Log::on(file, saved);
    log.bytes = end - HEADER;
    log.records = records;
    Ok(log)
}
