//! `close` from another thread while a build runs (#689): the directory stays locked until the build has stopped. The bindings call `close`
//! before they join their worker thread, so this is what they rely on.

#![cfg(not(any(loom, shuttle)))]

use std::sync::mpsc::channel;
use std::time::Duration;

use tiervec::{Config, Error, IdVector, Metric, TieredIndex};

fn record(id: i64) -> IdVector {
    IdVector {
        id,
        v: vec![id as f32, 1.0],
    }
}

#[test]
fn the_directory_stays_locked_until_a_running_build_has_stopped() {
    let dir = std::env::temp_dir().join(format!("tiervec-close-waits-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let tier = TieredIndex::create(2, Metric::L2, Config::defaults()).unwrap();
    tier.add(1, &[1.0, 1.0]).unwrap();
    tier.checkpoint(&dir).unwrap();

    std::thread::scope(|s| {
        // inside the scope: a failed assertion drops `go_tx`, which ends the build's wait, so the test fails and does not hang
        let (building_tx, building_rx) = channel();
        let (go_tx, go_rx) = channel::<()>();
        let tier = &tier;
        let build = s.spawn(move || {
            // the build stops here, between two records, until the test lets it go on
            let records = (10..12).map(move |id| {
                if id == 11 {
                    building_tx.send(()).unwrap();
                    go_rx.recv().unwrap();
                }
                record(id)
            });
            tier.rebuild_from(records)
        });
        building_rx.recv().unwrap();
        let close = s.spawn(|| tier.close());
        while !matches!(tier.view(), Err(Error::Closed)) {
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(100));
        assert!(!close.is_finished(), "close did not wait for the build");
        assert!(matches!(
            TieredIndex::open(&dir, Config::defaults()),
            Err(Error::Locked(_))
        ));
        go_tx.send(()).unwrap();
        close.join().unwrap();
        assert!(matches!(build.join().unwrap(), Err(Error::Closed)));
    });
    let again = TieredIndex::open(&dir, Config::defaults()).unwrap();
    assert_eq!(again.len(), 1);
    drop(again);
    let _ = std::fs::remove_dir_all(&dir);
}
