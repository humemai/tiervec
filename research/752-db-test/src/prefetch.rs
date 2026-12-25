//! The pool's vectors are read from disk before the operation that needs them. Each run asks the kernel for the rows of the next
//! `AHEAD_S` seconds of its own streams, and counts the operations that a read from disk made late all the same.
use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use bakeoff_stream::Res;
use memmap2::Mmap;
use serde_json::{Value, json};

/// how far ahead rows are asked for, in seconds of the paced stream
const AHEAD_S: f64 = 60.0;
/// a read that ends this close after it could start on time did not make its operation late
const SLACK: Duration = Duration::from_micros(100);

/// Operations ahead for a stream of `rate` a second (an unpaced one as at 300).
pub fn ahead(rate: f64) -> usize {
    (AHEAD_S * if rate > 0.0 { rate } else { 300.0 }) as usize
}

unsafe extern "C" {
    fn posix_fadvise(fd: i32, offset: i64, len: i64, advice: i32) -> i32;
    fn mincore(addr: *const u8, len: usize, vec: *mut u8) -> i32;
    fn geteuid() -> u32;
    fn getpagesize() -> i32;
}
const WILLNEED: i32 = 3;

/// The pool file (a u32 count, a u32 dimension, float32 rows) as bytes. It is mapped only to ask the kernel what of it is in memory:
/// the mapping is never touched, so it adds nothing to the process's memory.
pub struct Raw {
    f: File,
    map: Mmap,
    row: usize,
    page: usize,
    /// the last page that a request was counted for
    counted: AtomicUsize,
}
impl Raw {
    pub fn open(path: &str, d: usize) -> Res<Raw> {
        let f = File::open(path)?;
        // of a file that the caller neither owns nor may write, Linux says that all of it is in memory
        // SAFETY: no precondition
        let mine = f.metadata()?.uid() == unsafe { geteuid() };
        if !mine && File::options().write(true).open(path).is_err() {
            return Err(format!("{path}: another user's and not writable, so the kernel does not say what of it is in memory").into());
        }
        // SAFETY: the pool is not changed while a run reads it, and the mapping's bytes are never read
        let map = unsafe { Mmap::map(&f)? };
        // SAFETY: no precondition
        let page = unsafe { getpagesize() } as usize;
        Ok(Raw {
            f,
            map,
            row: d * 4,
            page,
            counted: AtomicUsize::new(usize::MAX),
        })
    }
    fn at(&self, row: usize) -> usize {
        8 + row * self.row
    }
    /// Returns the bytes that the request has to fetch: the row's pages that are not in memory, a page that the request before it
    /// has counted aside (it is still on its way).
    pub fn advise(&self, row: usize) -> u64 {
        let mut fetched = 0;
        if let Ok((first, here)) = self.pages(row) {
            for (page, p) in (first..).zip(here) {
                if p & 1 == 0 && self.counted.swap(page, Ordering::Relaxed) != page {
                    fetched += self.page as u64;
                }
            }
        }
        // SAFETY: an open descriptor and a range; the call only asks for read-ahead, and a failure leaves the read to find it
        unsafe {
            posix_fadvise(
                self.f.as_raw_fd(),
                self.at(row) as i64,
                self.row as i64,
                WILLNEED,
            );
        }
        fetched
    }
    /// Whether the whole row is in memory (a page that is still being read is not).
    pub fn cached(&self, row: usize) -> Res<bool> {
        Ok(self.pages(row)?.1.iter().all(|p| p & 1 == 1))
    }
    /// The first page of the row, and the kernel's byte for each of its pages (bit 0: in memory).
    fn pages(&self, row: usize) -> Res<(usize, Vec<u8>)> {
        let (from, to) = (
            self.at(row) / self.page * self.page,
            self.at(row) + self.row,
        );
        if to > self.map.len() {
            return Err("a row past the end of the pool".into());
        }
        let mut here = vec![0u8; (to - from).div_ceil(self.page)];
        // SAFETY: a page-aligned range inside the mapping, and a byte for each of its pages
        if unsafe { mincore(self.map.as_ptr().add(from), to - from, here.as_mut_ptr()) } != 0 {
            return Err(format!("mincore of the pool: {}", std::io::Error::last_os_error()).into());
        }
        Ok((from / self.page, here))
    }
}

/// The reads of one paced phase.
#[derive(Default)]
pub struct Reads {
    pub from_disk: u64,
    /// operations that could have started on time and did not, because their read came from disk
    pub made_late: u64,
}
impl Reads {
    /// Books a read that started at `before` and has just ended, for the operation due at `due`.
    pub fn book(&mut self, cached: bool, before: Instant, due: Option<Instant>) {
        if cached {
            return;
        }
        self.from_disk += 1;
        if due.is_some_and(|due| before <= due + SLACK && Instant::now() > due + SLACK) {
            self.made_late += 1;
        }
    }
    pub fn json(&self) -> Value {
        json!({"from_disk": self.from_disk, "made_late": self.made_late})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_read_that_crosses_the_due_time_counts() {
        let mut r = Reads::default();
        let now = Instant::now();
        let past = now - Duration::from_millis(5);
        r.book(true, past, Some(now)); // in memory
        r.book(false, past, Some(now + Duration::from_secs(1))); // from disk, in time
        r.book(false, now, Some(past)); // late before the read began
        assert_eq!((r.from_disk, r.made_late), (2, 0));
        r.book(false, now - Duration::from_millis(10), Some(past));
        assert_eq!((r.from_disk, r.made_late), (3, 1));
    }
}
