//! The cross-language test of the directory lock (issue #254): a Java process holds the lock of an index directory and `DirectoryLock` must be
//! refused, and the other way round. It runs on Linux, macOS, and Windows, where the two systems take the same lock call: `fcntl(F_SETLK)` on
//! the first two, `LockFileEx` on Windows. `rust/README.md` says how to compile the Java half.
//!
//! The Java half is `rust/interop/java/ai/humem/tiervec/RustLockInterop.java`, which takes the lock with the library's own `DirectoryLock`.

#![cfg(not(any(loom, shuttle)))]

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use tiervec::{DirectoryLock, Error};

fn classes() -> PathBuf {
    PathBuf::from(
        std::env::var("TIERVEC_LOCK_CLASSES")
            .expect("TIERVEC_LOCK_CLASSES names the directory of the compiled Java half"),
    )
}

fn java(mode: &str, dir: &Path) -> Command {
    let mut c = Command::new("java");
    c.arg("-cp")
        .arg(classes())
        .arg("ai.humem.tiervec.RustLockInterop")
        .arg(mode)
        .arg(dir)
        .stderr(Stdio::inherit());
    c
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "tiervec-lock-interop-{name}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Starts a Java process that holds the lock, and returns it once it has printed HELD.
fn java_holds(dir: &Path) -> Child {
    let mut child = java("hold", dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("java starts");
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut seen = Vec::new();
    loop {
        let mut line = String::new();
        let n = out.read_line(&mut line).expect("the output of java");
        assert!(
            n > 0,
            "java ended before it held the lock; it printed {seen:?}"
        );
        let line = line.trim().to_string();
        if line == "HELD" {
            break;
        }
        assert_eq!(line, "ACQUIRED", "java printed {line:?} before HELD");
        seen.push(line);
    }
    // keep the pipe open: the child ends when its standard input ends
    std::mem::forget(out);
    child
}

/// Ends a Java holder and waits for its exit.
fn release(mut child: Child) {
    drop(child.stdin.take());
    let status = child.wait().unwrap();
    assert!(status.success(), "the Java holder ended with {status}");
}

/// The lock of a process that has ended can be released a moment later on Windows (docs/SEGMENT-FORMAT.md), so a free directory is asked for
/// again for up to 10 seconds.
fn acquire_soon(dir: &Path) -> DirectoryLock {
    let start = Instant::now();
    loop {
        match DirectoryLock::try_acquire(dir) {
            Ok(lock) => return lock,
            Err(Error::Locked(_)) if start.elapsed() < Duration::from_secs(10) => {
                sleep(Duration::from_millis(100))
            }
            Err(e) => panic!("the directory should be free: {e}"),
        }
    }
}

#[test]
#[ignore = "needs the Java half; see rust/README.md"]
fn a_java_holder_refuses_rust_and_a_rust_holder_refuses_java() {
    let dir = temp_dir("both");

    // Java holds: Rust is refused, however often it asks, and the refusals leave the Java lock alone
    let holder = java_holds(&dir);
    for _ in 0..3 {
        match DirectoryLock::try_acquire(&dir) {
            Err(Error::Locked(d)) => assert_eq!(d, dir.canonicalize().unwrap()),
            other => panic!("a Java process holds the lock and Rust must be refused: {other:?}"),
        }
    }
    // a second Java process agrees, so the lock was held all the time
    let out = java("try", &dir).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "REFUSED");
    assert_eq!(out.status.code(), Some(3));
    release(holder);

    // the Java holder is gone: Rust gets the lock, and then Java is refused
    let mine = acquire_soon(&dir);
    for _ in 0..3 {
        let out = java("try", &dir).output().unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "REFUSED",
            "Rust holds the lock and Java must be refused"
        );
        assert_eq!(out.status.code(), Some(3));
    }
    drop(mine);

    // and when Rust lets go, Java gets it
    let out = java("try", &dir).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "ACQUIRED");
    assert_eq!(out.status.code(), Some(0));
    std::fs::remove_dir_all(&dir).unwrap();
}
