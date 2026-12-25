//! Two runs side by side (`--pair DIR --me A --partner B`): their streams start together, and neither rebuilds before both streams have
//! ended, and then one at a time. Each holds a lock on `DIR/<me>.lock` while it lives, so a partner that died is seen at once.
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bakeoff_stream::Res;

const STEP: Duration = Duration::from_millis(500);

/// Seconds since 1970, to set a wait beside the samples that something outside the run has taken.
pub fn epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

pub struct Pair {
    dir: PathBuf,
    me: String,
    pub partner: String,
    _alive: File,
    rebuild: Option<File>,
    /// false until the run has written its result line: a drop before that leaves the failure marker
    pub done: bool,
}

fn lock_file(path: &Path) -> Res<File> {
    Ok(File::options().create(true).append(true).open(path)?)
}
/// Whether somebody holds the lock on `path`.
fn held(path: &Path) -> Res<bool> {
    let Ok(f) = File::open(path) else {
        return Ok(false);
    };
    match f.try_lock() {
        Ok(()) => Ok(false), // closing it gives the lock back
        Err(TryLockError::WouldBlock) => Ok(true),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}
/// Waits until `ready` says so.
fn wait(limit: Duration, what: &str, mut ready: impl FnMut() -> Res<bool>) -> Res<f64> {
    let t = Instant::now();
    while !ready()? {
        if t.elapsed() > limit {
            return Err(format!("pair: no {what} after {} s", limit.as_secs()).into());
        }
        std::thread::sleep(STEP);
    }
    Ok(t.elapsed().as_secs_f64())
}

impl Pair {
    pub fn join(dir: &str, me: &str, partner: &str) -> Res<Pair> {
        if me == partner {
            return Err("pair: --me and --partner are the same".into());
        }
        let dir = PathBuf::from(dir);
        std::fs::create_dir_all(&dir)?;
        let alive = lock_file(&dir.join(format!("{me}.lock")))?;
        // the partner's look at this lock holds it for a moment
        wait(
            Duration::from_secs(10),
            "own lock: is this run already going?",
            || Ok(alive.try_lock().is_ok()),
        )?;
        for x in ["ready", "stream-done", "failed"] {
            let _ = std::fs::remove_file(dir.join(format!("{me}.{x}")));
        }
        Ok(Pair {
            dir,
            me: me.into(),
            partner: partner.into(),
            _alive: alive,
            rebuild: None,
            done: false,
        })
    }
    fn file(&self, who: &str, what: &str) -> PathBuf {
        self.dir.join(format!("{who}.{what}"))
    }
    fn partner_alive(&self) -> Res<bool> {
        held(&self.file(&self.partner, "lock"))
    }
    /// The start of the stream: both are loaded and built. The partner has `appear` to start and `ready` to get here; one that was
    /// there and left ends the wait at once.
    pub fn start(&self, appear: Duration, ready: Duration) -> Res<f64> {
        std::fs::write(self.file(&self.me, "ready"), "")?;
        let t = Instant::now();
        let mut seen = false;
        wait(ready, "partner ready to stream", || {
            let alive = self.partner_alive()?;
            if seen && !alive {
                return Err(format!("pair: {} left before its stream", self.partner).into());
            }
            seen |= alive;
            if !seen && t.elapsed() > appear {
                return Err(format!("pair: {} never came", self.partner).into());
            }
            Ok(alive && self.file(&self.partner, "ready").exists())
        })
    }
    /// The end of this run's stream. Returns whether the partner's stream ran beside all of it, and for how many seconds this one
    /// went on alone.
    pub fn stream_done(&self, aborted: bool) -> Res<(bool, f64)> {
        let theirs = self.file(&self.partner, "stream-done");
        let found = match std::fs::read_to_string(&theirs) {
            Ok(how) => {
                let alone = std::fs::metadata(&theirs)?
                    .modified()?
                    .elapsed()
                    .map_or(0.0, |d| d.as_secs_f64());
                (how == "ok", alone)
            }
            Err(_) => (self.partner_alive()?, 0.0),
        };
        // written whole or not at all: the partner reads it
        let tmp = self.file(&self.me, "stream-done.new");
        std::fs::write(&tmp, if aborted { "aborted" } else { "ok" })?;
        std::fs::rename(tmp, self.file(&self.me, "stream-done"))?;
        Ok(found)
    }
    /// Waits for the partner's stream to end, then for the rebuild lock, which this run keeps until it ends.
    pub fn rebuild_turn(&mut self, limit: Duration) -> Res<f64> {
        let t = Instant::now();
        wait(limit, "end of the partner's stream", || {
            Ok(self.file(&self.partner, "stream-done").exists() || !self.partner_alive()?)
        })?;
        let lock = lock_file(&self.dir.join("rebuild.lock"))?;
        wait(limit, "rebuild lock", || Ok(lock.try_lock().is_ok()))?;
        self.rebuild = Some(lock);
        Ok(t.elapsed().as_secs_f64())
    }
}
impl Drop for Pair {
    fn drop(&mut self) {
        if !self.done {
            let _ = std::fs::write(self.file(&self.me, "failed"), "");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dir(name: &str) -> String {
        let d = std::env::temp_dir().join(format!("dbtest-pair-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.to_string_lossy().into_owned()
    }
    const S: Duration = Duration::from_secs(20);

    #[test]
    fn two_runs_start_together_and_rebuild_one_at_a_time() {
        let d = dir("two");
        let run = |me: &str, partner: &str, stream_s: u64| {
            let (d, me, partner) = (d.clone(), me.to_string(), partner.to_string());
            std::thread::spawn(move || {
                let mut p = Pair::join(&d, &me, &partner).unwrap();
                p.start(S, S).unwrap();
                std::thread::sleep(Duration::from_secs(stream_s));
                let found = p.stream_done(false).unwrap();
                p.rebuild_turn(S).unwrap();
                let from = Instant::now();
                std::thread::sleep(Duration::from_secs(1));
                let to = Instant::now();
                p.done = true;
                (found, from, to)
            })
        };
        let (a, b) = (run("a", "b", 0), run("b", "a", 3));
        let (a, b) = (a.join().unwrap(), b.join().unwrap());
        assert!(
            a.0.0 && b.0.0,
            "both ran beside each other: {:?} {:?}",
            a.0,
            b.0
        );
        assert!(b.0.1 > 1.0, "b went on alone: {:?}", b.0);
        assert!(a.2 <= b.1 || b.2 <= a.1, "the rebuilds overlapped");
    }
    #[test]
    fn a_partner_that_never_comes_or_dies_does_not_hang_the_run() {
        let d = dir("gone");
        let a = Pair::join(&d, "a", "b").unwrap();
        let short = Duration::from_millis(700);
        assert!(a.start(short, S).is_err());
        let b = Pair::join(&d, "b", "a").unwrap();
        assert!(a.start(S, short).is_err()); // b lives and never gets ready
        drop(b);
        let mut a = a;
        assert!(!a.stream_done(false).unwrap().0);
        a.rebuild_turn(S).unwrap();
        assert!(Path::new(&d).join("b.failed").exists());
    }
}
