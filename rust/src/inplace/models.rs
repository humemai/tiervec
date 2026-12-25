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
            store.retire(&table, 0);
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
            found = table.answers(0, see);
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

/// rows of one number, the first `linked` of them in the graph and the others in tails of one row
fn small(rows: &[(i64, f32)], linked: usize) -> Arc<InplaceIndex> {
    let set = GraphSettings {
        degree: 2,
        cap: 3,
        ef_build: 2,
        ..GraphSettings::default()
    };
    let t = InplaceIndex::new(1, Metric::L2, set, 1, &[vec![0.0]]);
    for (i, &(id, x)) in rows.iter().enumerate() {
        t.add(id, &[x]);
        if i + 1 == linked {
            t.seal_now();
        }
    }
    Arc::new(t)
}

fn found(t: &InplaceIndex) -> Vec<(i64, f32)> {
    let hits = t.search(&[0.0], 3, 3, &mut Scratch::default());
    hits.iter().map(|h| (h.id, -h.score)).collect()
}

/// One write beside two searches of another thread; what they found.
fn beside(
    t: &Arc<InplaceIndex>,
    write: impl FnOnce(&InplaceIndex) + 'static,
) -> [Vec<(i64, f32)>; 2] {
    let writer = {
        let t = t.clone();
        thread::spawn(move || write(&t))
    };
    let seen = [found(t), found(t)];
    writer.join().unwrap();
    seen
}

/// An update of a row that the graph (`linked`) or a tail holds: each search finds the id once, as the old row or as the new one, and never the
/// old one after the new one.
pub fn an_update_never_hides_the_row(linked: bool) {
    let t = small(&[(7, 1.0)], usize::from(linked));
    let [a, b] = beside(&t, |t| t.add(7, &[2.0]));
    let whole = |x: &[(i64, f32)]| x.len() == 1 && x[0].0 == 7;
    assert!(whole(&a) && whole(&b), "{a:?} {b:?}");
    // the codes of one number are near it, not on it
    let new = |x: &[(i64, f32)]| x[0].1 > 2.5;
    assert!(!new(&a) || new(&b), "{a:?} {b:?}");
    assert!(new(&found(&t)));
}

/// The batch that moves a row from its tail into the graph: each search finds it once.
pub fn a_batch_never_hides_the_row() {
    let t = small(&[(7, 1.0)], 0);
    for seen in beside(&t, |t| t.seal_now()) {
        assert_eq!(seen.iter().map(|x| x.0).collect::<Vec<_>>(), [7]);
    }
}

/// A batch and then a write, which can both fall into one search: the row is in the tail that the search began with and in the graph, and the
/// write has to reach both. The search finds one version: row 7 as it was or as it is after an update, or either row 7 or row 8 when one write
/// puts 8 in the place of 7.
pub fn a_write_after_a_batch_is_one_step(swap: bool) {
    let t = small(&[(7, 1.0)], 0);
    let writer = {
        let t = t.clone();
        thread::spawn(move || {
            t.seal_now();
            match swap {
                true => t.apply(&[(8, &[2.0])], &[7]),
                false => t.apply(&[(7, &[2.0])], &[]),
            }
        })
    };
    let seen = found(&t);
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(writer.join().unwrap(), 1);
    let seen = found(&t);
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(
        seen[0].0 == 7 + i64::from(swap) && seen[0].1 > 2.5,
        "{seen:?}"
    );
}

/// A delete: the row never comes back, and the row behind it, which only it leads to, is found all the while.
pub fn a_deleted_row_stays_away(linked: bool) {
    let t = small(&[(5, 1.0), (7, 2.0)], if linked { 2 } else { 0 });
    let [a, b] = beside(&t, |t| assert!(t.delete(5)));
    let has = |x: &[(i64, f32)], id: i64| x.iter().any(|h| h.0 == id);
    assert!(has(&a, 7) && has(&b, 7), "{a:?} {b:?}");
    assert!(has(&a, 5) || !has(&b, 5), "{a:?} {b:?}");
    assert!(!has(&found(&t), 5));
}
