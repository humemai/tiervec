//! The models that `tests/loom_inplace.rs` runs under every interleaving: the slots and the lists of `store.rs`, and one search beside a write.

use super::store::{Factors, Store, Table};
use super::*;
use loom::thread;

fn row(store: &Store, t: &Table, slot: u32, x: i8, version: u64) {
    // SAFETY: the models call it on a slot that they just acquired
    unsafe { store.write(t, slot, &[x], Factors::default(), i64::from(x), version) };
    t.set_links(slot, &[]);
    store.publish(t, slot);
}

/// A reader that may read a slot reads one whole row in it, and never while the slot is written for the next row (loom reports that as a
/// race of the cell that stands for the code).
pub fn a_slot_is_not_reused_under_its_reader() {
    let store = Arc::new(Store::new(1, 2));
    let table = Arc::new(store.grown(&store.table()));
    let version = Arc::new(AtomicU64::new(1));
    // every slot of the block is given out, so that the next row needs the slot of the deleted one
    while let Some(s) = store.acquire(&table) {
        row(&store, &table, s, 1, 1);
    }
    let writer = {
        let (store, table, version) = (store.clone(), table.clone(), version.clone());
        thread::spawn(move || {
            store.kill(&table, 0, 2);
            version.store(2, Ordering::Release);
            store.retire(0);
            if let Some(s) = store.acquire(&table) {
                assert_eq!(s, 0);
                row(&store, &table, 0, 2, 3);
                version.store(3, Ordering::Release);
            }
        })
    };
    for _ in 0..2 {
        let inside = store.enter();
        let see = version.load(Ordering::Acquire);
        let mut found = false;
        if table.readable(0, see) {
            // SAFETY: readable, inside the epoch
            let code = unsafe { table.code(0) }[0];
            assert_eq!(i64::from(code), table.id(0));
            assert_eq!(u64::from(code == 2) * 2 + 1, table.version(0));
            found = table.version(0) <= see;
        }
        assert_eq!(
            found,
            see != 2,
            "version {see} has a row in the slot, or none"
        );
        drop(inside);
    }
    writer.join().unwrap();
}

/// Two writers and a reader of one list: the reader gets a list that somebody wrote, whole, and no link of a writer is lost.
pub fn a_list_is_read_whole() {
    let store = Store::new(1, 4);
    let table = Arc::new(store.grown(&store.table()));
    table.set_links(0, &[1, 1]);
    let add = |table: Arc<Table>, x: u32| {
        move || {
            let mut list = Vec::new();
            loop {
                let head = table.links(0, &mut list);
                list.push(x);
                if table.change_links(0, head, &list) {
                    return;
                }
            }
        }
    };
    let a = thread::spawn(add(table.clone(), 2));
    let b = thread::spawn(add(table.clone(), 3));
    let mut list = Vec::new();
    table.links(0, &mut list);
    let any: [&[u32]; 5] = [
        &[1, 1],
        &[1, 1, 2],
        &[1, 1, 3],
        &[1, 1, 2, 3],
        &[1, 1, 3, 2],
    ];
    assert!(any.contains(&&list[..]), "{list:?}");
    a.join().unwrap();
    b.join().unwrap();
    table.links(0, &mut list);
    list.sort_unstable();
    assert_eq!(list, [1, 1, 2, 3]);
}

/// An update of a row that the graph holds, or the batch that links it, beside a search: the search finds the id once.
pub fn a_search_sees_one_version(seal: bool) {
    let set = GraphSettings {
        degree: 2,
        cap: 3,
        ef_build: 2,
        ..GraphSettings::default()
    };
    let t = InplaceIndex::new(1, Metric::L2, set, 1, &[vec![0.0]]);
    t.add(7, &[1.0]);
    if !seal {
        t.seal_now();
    }
    let t = Arc::new(t);
    let writer = {
        let t = t.clone();
        thread::spawn(move || match seal {
            true => t.seal_now(),
            false => t.add(7, &[2.0]),
        })
    };
    let hits = t.search(&[0.0], 3, 3, &mut Scratch::default());
    assert_eq!(hits.iter().map(|h| h.id).collect::<Vec<_>>(), [7]);
    writer.join().unwrap();
}
