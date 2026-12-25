//! What a database would have to write for one add or delete, if codes and links were rows in its pages (`count_changes` in `params`; off in a
//! measured run). One writer: the counts of one operation are closed before the next one starts.
//!
//! The page model: one table of codes and one of adjacency lists, both keyed by slot, 4 KiB pages filled in slot order. A page that holds a changed
//! row is written whole (into the write-ahead log).

use parking_lot::Mutex;
use std::collections::{BTreeMap, HashSet};

/// The operations of one window of the second count: what a checkpoint that runs this often writes once.
const WINDOW: u64 = 1000;
const PAGE: usize = 4096;

#[derive(Default, Clone, Copy)]
struct Sum {
    ops: u64,
    codes_written: u64,
    list_writes: u64,
    lists_changed: u64,
    link_pages: u64,
    code_pages: u64,
}

#[derive(Default)]
struct State {
    codes: u64,
    writes: u64,
    changed: HashSet<u32>,
    kinds: BTreeMap<&'static str, Sum>,
    window_ops: u64,
    window_link_pages: HashSet<usize>,
    window_code_pages: HashSet<usize>,
    windows: u64,
    windows_link_pages: u64,
    windows_code_pages: u64,
}

pub struct Changes {
    state: Mutex<State>,
    links_per_page: usize,
    codes_per_page: usize,
}

impl Changes {
    pub fn new(code_bytes: usize, max_degree: usize) -> Self {
        // a row: the key and the record header (about 8 bytes), then the blob
        let per_page = |row: usize| (PAGE / (row + 8)).max(1);
        Self {
            state: Mutex::default(),
            links_per_page: per_page((max_degree + 1) * 4),
            codes_per_page: per_page(code_bytes + 8),
        }
    }

    pub fn code_written(&self) {
        self.state.lock().codes += 1;
    }

    pub fn list_written(&self, slot: u32, changed: bool) {
        let mut s = self.state.lock();
        s.writes += 1;
        if changed {
            s.changed.insert(slot);
        }
    }

    /// Ends one operation of kind `add` or `delete` on `slot` (its code and id rows are on the code page of the slot).
    pub fn done(&self, kind: &'static str, slot: u32) {
        let mut s = self.state.lock();
        let changed = std::mem::take(&mut s.changed);
        let codes = std::mem::take(&mut s.codes);
        let writes = std::mem::take(&mut s.writes);
        let pages: HashSet<usize> = changed
            .iter()
            .map(|&x| x as usize / self.links_per_page)
            .collect();
        let code_page = slot as usize / self.codes_per_page;
        let sum = s.kinds.entry(kind).or_default();
        sum.ops += 1;
        sum.codes_written += codes;
        sum.list_writes += writes;
        sum.lists_changed += changed.len() as u64;
        sum.link_pages += pages.len() as u64;
        sum.code_pages += 1;
        s.window_link_pages.extend(pages);
        s.window_code_pages.insert(code_page);
        s.window_ops += 1;
        if s.window_ops == WINDOW {
            s.windows += 1;
            s.windows_link_pages += s.window_link_pages.len() as u64;
            s.windows_code_pages += s.window_code_pages.len() as u64;
            s.window_ops = 0;
            s.window_link_pages.clear();
            s.window_code_pages.clear();
        }
    }

    /// Forget what was counted (the build).
    pub fn reset(&self) {
        *self.state.lock() = State::default();
    }

    pub fn json(&self) -> serde_json::Value {
        let s = self.state.lock();
        let mut kinds = serde_json::Map::new();
        for (kind, x) in &s.kinds {
            let per = |v: u64| v as f64 / x.ops as f64;
            kinds.insert(
                (*kind).into(),
                serde_json::json!({
                    "ops": x.ops, "codes_written": per(x.codes_written), "list_writes": per(x.list_writes),
                    "lists_changed": per(x.lists_changed), "link_pages": per(x.link_pages), "code_pages": per(x.code_pages),
                }),
            );
        }
        let per = |v: u64| v as f64 / s.windows.max(1) as f64;
        serde_json::json!({
            "per_op": kinds, "links_per_page": self.links_per_page, "codes_per_page": self.codes_per_page,
            "window_ops": WINDOW, "windows": s.windows,
            "link_pages_per_window": per(s.windows_link_pages), "code_pages_per_window": per(s.windows_code_pages),
        })
    }
}
