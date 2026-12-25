//! Research switches of the walk of one search (issue #752, theme `walk`). All off by default: the graph and the answers are those of the
//! walk without them. `TIERVEC_WALK="width=4,iwidth=2,sorted,early,hash,tail"` sets them for a process, `set_walk_default` for the scratches
//! made after it, and `Scratch::set_walk` for one scratch.

use std::sync::atomic::{AtomicU32, Ordering};

/// the switches; `Walk::default()` is all off
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Walk {
    /// the candidates that one step of a search expands before it scores their neighbors together (0 and 1: one)
    pub width: u8,
    /// `width` of the walks by which a growth links a new row; another width gives another graph
    pub insert_width: u8,
    /// one sorted array as candidate list also when rows are deleted (no filter)
    pub open_sorted: bool,
    /// ask for the list of the next candidate before the rows of the current one are loaded
    pub early_links: bool,
    /// the visited rows are kept in a small hash set, not in a mark per row of the segment
    pub hash_seen: bool,
    /// the fp32 scan of a tail asks for the next four rows while it scores four
    pub tail_ahead: bool,
}

impl Walk {
    /// reads `width=N,iwidth=N,sorted,early,hash,tail`; an empty text is all off
    pub fn parse(text: &str) -> Option<Walk> {
        let mut w = Walk::default();
        for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            match part.split_once('=') {
                Some(("width", n)) => w.width = n.parse().ok()?,
                Some(("iwidth", n)) => w.insert_width = n.parse().ok()?,
                None if part == "sorted" => w.open_sorted = true,
                None if part == "early" => w.early_links = true,
                None if part == "hash" => w.hash_seen = true,
                None if part == "tail" => w.tail_ahead = true,
                _ => return None,
            }
        }
        Some(w)
    }

    fn pack(self) -> u32 {
        u32::from(self.width)
            | u32::from(self.insert_width) << 8
            | u32::from(self.open_sorted) << 16
            | u32::from(self.early_links) << 17
            | u32::from(self.hash_seen) << 18
            | u32::from(self.tail_ahead) << 19
    }

    fn unpack(x: u32) -> Walk {
        Walk {
            width: x as u8,
            insert_width: (x >> 8) as u8,
            open_sorted: x >> 16 & 1 != 0,
            early_links: x >> 17 & 1 != 0,
            hash_seen: x >> 18 & 1 != 0,
            tail_ahead: x >> 19 & 1 != 0,
        }
    }
}

/// not yet read from the environment
const UNSET: u32 = u32::MAX;
static DEFAULT: AtomicU32 = AtomicU32::new(UNSET);

/// the switches of the scratches that are made from now on
pub fn set_walk_default(walk: Walk) {
    DEFAULT.store(walk.pack(), Ordering::Relaxed);
}

pub(crate) fn walk_default() -> Walk {
    match DEFAULT.load(Ordering::Relaxed) {
        UNSET => {
            let walk = std::env::var("TIERVEC_WALK")
                .ok()
                .map(|text| {
                    Walk::parse(&text)
                        .expect("TIERVEC_WALK: width=N,iwidth=N,sorted,early,hash,tail")
                })
                .unwrap_or_default();
            set_walk_default(walk);
            walk
        }
        x => Walk::unpack(x),
    }
}

const EMPTY: u32 = u32::MAX;

/// The visited rows of one walk: open addressing with linear probing, at most half full. It grows to the largest walk and stays.
#[derive(Default)]
pub(super) struct Seen {
    slots: Vec<u32>,
    held: usize,
}

impl Seen {
    const FIRST: usize = 1 << 13;

    pub(super) fn clear(&mut self) {
        if self.slots.is_empty() {
            self.slots = vec![EMPTY; Self::FIRST];
        } else {
            self.slots.fill(EMPTY);
        }
        self.held = 0;
    }

    #[inline]
    fn home(row: u32, len: usize) -> usize {
        (row.wrapping_mul(0x9E37_79B9) >> (32 - len.trailing_zeros())) as usize
    }

    /// true when `row` was not in the set
    #[inline]
    pub(super) fn insert(&mut self, row: u32) -> bool {
        let mask = self.slots.len() - 1;
        let mut at = Self::home(row, self.slots.len());
        loop {
            let x = self.slots[at];
            if x == row {
                return false;
            }
            if x == EMPTY {
                break;
            }
            at = (at + 1) & mask;
        }
        self.slots[at] = row;
        self.held += 1;
        if 2 * self.held > self.slots.len() {
            self.double();
        }
        true
    }

    #[cold]
    fn double(&mut self) {
        let len = 2 * self.slots.len();
        let old = std::mem::replace(&mut self.slots, vec![EMPTY; len]);
        for row in old.into_iter().filter(|&x| x != EMPTY) {
            let mut at = Self::home(row, len);
            while self.slots[at] != EMPTY {
                at = (at + 1) & (len - 1);
            }
            self.slots[at] = row;
        }
    }
}

struct Item {
    key: f32,
    row: u32,
    passes: bool,
    done: bool,
}

/// The candidate list of a walk that walks through rows that it may not return, as one sorted array: every candidate, up to the `cap`-th
/// row that passes. It expands the rows that the two heaps of `beam` expand, in the same order, but for rows at exactly the same distance:
/// a row behind the `cap`-th passing one would never be expanded, since that one only moves nearer.
#[derive(Default)]
pub(super) struct Marked {
    items: Vec<Item>,
    cap: usize,
    passing: usize,
    cursor: usize,
}

impl Marked {
    pub(super) fn clear(&mut self, cap: usize) {
        self.items.clear();
        (self.cap, self.passing, self.cursor) = (cap.max(1), 0, 0);
    }

    /// whether a row at `key` can still enter the list
    #[inline]
    pub(super) fn takes(&self, key: f32) -> bool {
        self.passing < self.cap || self.items.last().is_some_and(|l| key < l.key)
    }

    #[inline]
    pub(super) fn insert(&mut self, key: f32, row: u32, passes: bool) {
        let key = if key.is_nan() { f32::INFINITY } else { key };
        if !self.takes(key) {
            return;
        }
        let at = self.items.partition_point(|x| x.key <= key);
        self.items.insert(
            at,
            Item {
                key,
                row,
                passes,
                done: false,
            },
        );
        self.cursor = self.cursor.min(at);
        self.passing += usize::from(passes);
        if passes && self.passing >= self.cap {
            if self.passing > self.cap {
                // the last item is the passing row that falls out
                self.items.pop();
                self.passing -= 1;
            }
            while self.items.last().is_some_and(|x| !x.passes) {
                self.items.pop();
            }
        }
    }

    /// the nearest row that is not expanded
    pub(super) fn peek(&mut self) -> Option<u32> {
        while let Some(x) = self.items.get(self.cursor) {
            if !x.done {
                return Some(x.row);
            }
            self.cursor += 1;
        }
        None
    }

    /// `peek`, and marks the row as expanded
    pub(super) fn pop(&mut self) -> Option<u32> {
        let row = self.peek()?;
        self.items[self.cursor].done = true;
        Some(row)
    }

    /// the first `n` rows that are not expanded
    pub(super) fn next(&mut self, n: usize) -> impl Iterator<Item = u32> + '_ {
        self.peek();
        let from = self.cursor.min(self.items.len());
        self.items[from..]
            .iter()
            .filter(|x| !x.done)
            .take(n)
            .map(|x| x.row)
    }

    /// the passing rows with their keys, smallest key first
    pub(super) fn passing(&self) -> impl Iterator<Item = (f32, u32)> + '_ {
        self.items
            .iter()
            .filter(|x| x.passes)
            .map(|x| (x.key, x.row))
    }
}
