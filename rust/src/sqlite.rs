//! The SQLite adapter (issue #499): an index whose segments and whose state live in tables of the host's database file, and change only
//! through the host's transactions.
//!
//! Every call takes the host's `rusqlite::Connection` (a `Transaction` derefs to one), so a write made inside the host's transaction is
//! part of it: a rollback takes the index change with it, a commit makes it durable with the rows, and there is no file beside the database.
//! A search reads the connection's own snapshot, so it sees the rows of its own open transaction and not those that another connection has
//! not committed. The segment bytes are those of `docs/SEGMENT-FORMAT.md`, the same image that `Segment::write` writes as a file, so the
//! core (the graph build, the search, the merge of the hit lists) is the one that every other host uses.
//!
//! Per index `<name>`, eight tables (the design of #499):
//!
//! | table | holds |
//! |---|---|
//! | `<name>_tv_manifest` | one row: the fingerprint of the definition, `version` (changes at each publish), `next_seg`, a random `instance` (a plan of an index that was dropped and made again is refused), a random `stamp` that every publish of a seal or a merge replaces (see "What a search keeps"), and in host-column mode the host table and column and the `watermark` |
//! | `<name>_tv_seg` | one row per immutable segment: its id, a random `uid` (an id repeats after a rollback, a `uid` does not), and its row count |
//! | `<name>_tv_img` | the image of each segment, in parts: `(seg, part, bytes)`, `part` counting from 0. The image is the concatenation of the parts in order, each at most `PART_BYTES` and at most half of the connection's `SQLITE_LIMIT_LENGTH` (1 GB by default), so any image size fits on a stock SQLite. A segment and its parts are written and deleted in one transaction |
//! | `<name>_tv_chunk`, `<name>_tv_ref` | the SQ8 codes of the segments, outside their images: `(id, part, uid, bytes)` holds a chunk of codes of up to 16,384 rows (256 in a growing index) once, and `(seg, k, chunk)` says that chunk number `k` of segment `seg` is that one. A merge that keeps a graph names the chunks that did not change and writes the others. A chunk goes when no ref row names it (section 7 of `docs/SQLITE-ADAPTER-DESIGN.md`) |
//! | `<name>_tv_del` | `(seg, id, ver)`: a copy of `id` in segment `seg` that a later delete or update hides (`seg = 0`: in every segment, host-column mode; `seg = -1`: a host row whose vector read as NULL when the mark was written, a hint: a masked read is NULL too, so a search confirms the marked rows against the column before it leaves them out) |
//! | `<name>_tv_vec` | own-vector mode only: `(id, v, seg, ver)`: the live vector of each id, `ver` random at each write (a counter would repeat after a rollback), `seg` 0 while it is in the tail (searched exactly), else the segment that holds it. Indexed on `(seg, id, ver)` |
//! | `<name>_tv_log` | the change log: `(seq, id, token)`, one entry for each change of a row, `token` random, so that a `seq` that a rollback gives out again is told apart (see "What a search keeps") |
//!
//! # Host-column mode (issue #577, store-once)
//!
//! [`SqliteIndex::create_over`] makes an index over a table of the host that holds the vectors (a BLOB of little-endian fp32 in a column, or fp16 with [`SqliteIndex::create_over_as`] and [`HostPrecision::F16`],
//! the id is its `INTEGER PRIMARY KEY`). Nothing here copies a vector: there is no `<name>_tv_vec`, and a segment holds its graph links and SQ8 codes only
//! (a segment with external vectors, `docs/SEGMENT-FORMAT.md`). A search walks on the codes and rescores its candidates from the host
//! column through a [`crate::VectorSource`] that reads the host rows in the search's own snapshot, so the host column is the only fp32 copy.
//!
//! The manifest holds a watermark: the segments hold rows with an id at most the watermark. The tail is the host rows above it, and the host rows
//! that were changed since (they are in `<name>_tv_del` with `seg = 0`), searched exactly from the host. Triggers on the host table (made by
//! `create_over`, dropped by `drop_index`) record every update and delete in `<name>_tv_del` (`seg = 0` hides the id in every segment, `ver`
//! is random at each write), an insert below the watermark, and append each change to `<name>_tv_log`. `create_over` refuses a name that the host already uses for a trigger, and `drop_index` drops a trigger of one of those names only when its stored SQL equals the text that `create_over` generates for the manifest's host table, column and key, and refuses (dropping nothing) when a trigger of such a name is anything else. Nothing else is written per row (the mark and the log entry). A seal publishes a segment and a higher
//! watermark in one short step, and turns the `seg = 0` marks it absorbed into marks on the older segments.
//!
//! # What a search keeps
//!
//! A handle keeps what the last search read: the tail rows, at most twice `tail_limit` of them, and the rows of each segment that a mark hides.
//! It takes all of it as it is when the tag of the snapshot is equal: the manifest's `instance` and `stamp`, the schema cookie, and
//! the last entry of the change log. A search reads the tag first, in its own snapshot.
//!
//! **The change log.** Every change of a row appends `(seq, id, token)` to `<name>_tv_log` in the same transaction: over a host column the
//! triggers do it, else `add` and `delete`. A search that has another tag reads the entries from the last one that it had, `seq >= ?`, reads
//! the vectors of the ids named there, patches the kept tail (a changed row takes a new slot, so an older snapshot goes on reading the old
//! one), and hides the same ids in the segments. When the first entry read is not that very `(seq, token)` (a rollback, also to a savepoint,
//! an older snapshot, or a publish that cut the entry), or the manifest `stamp` is another one (a publish of a seal or a merge), it reads the
//! whole log instead: the last token of each id, which it compares with the kept one, so that still only the rows that differ are read.
//! The tokens are random, so a `seq` that comes back after a rollback does not pass for the old entry. So a search sees the changes of its
//! own open transaction, nothing of a rolled back one, the commits of other connections and processes, and an older snapshot sees its own
//! state. The connections that share a handle must read the same columns (see below).
//!
//! The log names every row of the tail, and one rule says which entries are needed: the last one of each id that is a tail row (own
//! vectors: a row with `seg = 0`; host column: an id with a `seg = 0` mark, or a host row above the watermark). A seal removes the rest, and
//! so does [`SqliteIndex::settle`], for the changes that fill no tail and so bring no seal: the same few rows over and over, deletes, rows
//! added and soon deleted. A settle that removes the entry of an id that left the tail also replaces the `stamp`, because a reader whose last
//! entry is still there would not learn of it, and so does one that changes a mark. [`SqliteIndex::settle_due`], which `maintain` asks, is true when the log holds more than
//! twice `tail_limit` entries and more than twice what the handle's last settle left in it (a host row whose vector reads NULL stays in the
//! log, and must not keep a settle due).
//!
//! A host must not write past the triggers: a vector written with `sqlite3_blob_write` is seen when the row is next written or a seal finds
//! the other bytes, and a row inserted with the triggers turned off can be missing from the answers. A database made before the change log
//! is refused by `open`: make the database again, or drop the index (its triggers on a host table first, by hand) and create it again.
//!
//! # Columns that a connection must read
//!
//! The adapter trusts what its connection reads. An SQLite authorizer that makes a column read as NULL (`Authorization::Ignore`) or fails the
//! statement (`Deny`) would look to the code like missing data, so the calls check the columns whose loss does damage and refuse with an error that
//! names the column:
//!
//! | call | columns that must be readable |
//! |---|---|
//! | `open` (and so every search-only connection) | `<name>_tv_manifest.instance`, checked; and the manifest columns `fingerprint`, `dim`, `metric`, `host_table`, `host_col`, `host_id` |
//! | `search` | `<name>_tv_seg` (`id`, `uid`), `<name>_tv_img` (`seg`, `part`, `bytes`), `<name>_tv_ref`, `<name>_tv_chunk`, `<name>_tv_del` (`seg`, `id`), once a graph has grown `<name>_tv_base` and `<name>_tv_delta` (every column), and wherever `<name>_tv_base` exists the manifest `fingerprint`, the tail: `<name>_tv_vec` (`id`, `v`, `seg`) or, over a host column, the manifest `watermark` and the host table's id and vector columns; a connection that may not read `<name>_tv_log` keeps nothing and reads the whole tail at every search |
//! | a host `INSERT` or `UPDATE` (index over a host column) | the host vector column: the triggers `<name>_tv_nul` and `<name>_tv_upd` test it for NULL to keep the `seg = -1` hint, so a writing connection that denies its read fails the write |
//! | `settle`, and the publish of a seal | what says which entries of the change log are needed: `<name>_tv_log` (`seq`, `id`) and `<name>_tv_vec` (`id`, `seg`) or, over a host column, `<name>_tv_del` (`seg`, `id`) and the key column of the host table (checked: the call is refused) |
//! | the publish of a seal over a host column | also the host vector column and the key column (checked: the call is refused; a vector that really is NULL is not a hidden column) |
//! | `prepare_merge`, `publish_merge` | `<name>_tv_del.seg` and, in own-vector mode, `<name>_tv_vec.seg`, or over a host column the key column of the host table (all checked, at the plan and again at the publish); over a host column, the host vector column (a live row that reads as NULL with no mark refuses the plan) |
//!
//! Where `<name>_tv_base` exists, a seal, a merge, a compaction and `maintain` need the manifest `fingerprint` too, and so does the first
//! growth of a graph.
//!
//! The tail is the rows with `seg = 0` (own-vector mode). A seal is two steps so that the graph is built with no write lock held: [`SqliteIndex::prepare_seal`]
//! reads (any snapshot) and builds, and [`SqliteIndex::publish`] writes the segment in one short step that is refused when the manifest
//! `version` is no longer the one that the plan read.
//!
//! # `MergeMode::Grow`
//!
//! A seal links the tail into the graph of a segment and writes a delta of what changed, in two tables of its own, and `maintain` writes the
//! segment as a new image when the deltas reach their share of it (`src/sqlite_grow.rs`).
//!
//! # The publish holds the write lock for a short time (issue #735)
//!
//! A segment image is large (a merge makes images of tens of megabytes), and a write transaction that carries it holds the write lock for as
//! long as it takes SQLite to write those pages to the WAL, and the commit that crosses `wal_autocheckpoint` pages then checkpoints them.
//! [`SqliteIndex::stage_seal`] and [`SqliteIndex::stage_merge`] therefore write the image first, outside a publish, in write transactions of
//! at most `STAGE_BYTES` (1 MiB) each, under segment ids that they take from the manifest (`next_seg`, in a transaction of its own) and that
//! no row of `<name>_tv_seg` names yet. A search reads images only of the segments in `<name>_tv_seg`, so staged rows are invisible. The
//! publish then checks that the staged rows are all there (their count and total length), moves `version`, inserts the `<name>_tv_seg`
//! row and moves the rows: its transaction holds no image bytes. Staged rows that no publish names (a kill, a refused or dropped plan) are
//! deleted by the next staging, four parts a transaction, when their id is below the ids that the staging has just taken and no plan of the same
//! handle holds them, or by the cleanup of a later merge, when their id is below that of the newest segment that it merged (a seal on one thread leaves the staged image of a merge on another; they share one handle). The staging also checkpoints
//! the WAL (`PASSIVE`, [`SqliteIndex::checkpoint_wal`]) after every 32 MiB of image and at its end, and turns the automatic checkpoint off for its own
//! length and for the length of a publish that owns its transaction, so the WAL never holds much of an image and no publish or host commit pays for
//! an image's WAL pages. `maintain` does all of this. The format is the one of released versions (the parts of an image are only smaller).
//! In own-vector mode the publish still rewrites the `seg` of every tail row, which copies each vector (about `tail_limit` x the vector
//! size).
//!
//! A writer that waits for SQLite's lock does not queue for it: it polls, with pauses of up to 100 ms under SQLite's own busy handler. So
//! the staging and the cleanup of old images, which are many short transactions, leave the lock free between two of them for about as long
//! as the last one held it (at least 1 ms, at most 100 ms), and a waiting writer finds it free at about every second poll. A staging and a
//! cleanup take about twice as long for it, or longer where their transactions are shorter than 1 ms. The pace is one per handle: the
//! maintenance threads of a handle take turns at these transactions, so that one does not fill the other's pauses, and the publishes
//! count as the last transaction without pausing themselves. Another handle, in this process or another, has its own pace.
//!
//! In host-column mode no vector is written, but the publish of a seal has to know that the planned rows still hold what the plan read. On an
//! idle connection it reads them all before it takes the write lock, in a read transaction, and keeps the last entry of the change log that
//! it saw; under the lock it looks again only at the ids of the later entries. A publish inside the host's transaction, and one that no
//! longer finds that entry or the manifest `stamp` (another publish or a settle came), reads every planned row under the lock. A write
//! past the triggers (below) that lands between the check and the lock is treated as one that lands after the publish. What is
//! left under the lock grows with the changes that the seal takes in: a mark for each older copy of an updated or deleted row, and the cut
//! of the change log. With a tail of 5,000 rows of 768 dimensions (4,000 new, 1,000 updated, 4,000 deleted) the lock was held for 24 ms
//! on a laptop, and 46 to 53 ms before this check moved out; with 5,000 new rows alone 14 ms, and with a tail of 1,000 rows 11 ms. A
//! smaller `tail_limit` shortens it, down to the few milliseconds of the disk flush that the first write after a checkpoint pays.
//!
//! The host's own writes still pay for checkpoints. With SQLite's default `wal_autocheckpoint` of 1,000 pages, the commit that crosses it
//! runs one on the writing thread and waits for the disk. A write of a 768-dimension row with the triggers of this adapter is 4 to 7 pages of
//! log, and the images of seals and merges go to the same log, so more than 1 write in 100 can be such a commit. A host that cares about the
//! slowest writes sets `PRAGMA wal_autocheckpoint` higher on its writing connection (4,000, about 16 MiB of 4 KiB pages, took the
//! checkpoints out of the slowest 1% of writes in a test on a laptop): each checkpoint is then rarer and longer. A background thread that
//! calls [`SqliteIndex::checkpoint_wal`] does not replace that setting, and with the automatic checkpoint off altogether the log can grow
//! without limit under steady writes, because a `PASSIVE` checkpoint does not restart it.
//!
//! A merge removes its inputs the same way (issue #745): the publish takes the input rows out of `<name>_tv_seg` and `<name>_tv_del` and deletes
//! no image row, because SQLite walks every page of a large image to free it, which held the write lock for most of a second at 1,000,000
//! vectors. The images of the inputs then are rows that no segment names, like a staged image that nobody published, and old versions of the
//! library never read them. `publish_merge` deletes them, four parts a transaction, after its own transaction has committed and only when the
//! connection is idle (so every host gets it, not only `maintain`); the write lock is free between two transactions. Inside the host's
//! transaction nothing is deleted (a rollback brings the segments back), and what a crash or a stop between the publish and the cleanup leaves,
//! the next staging deletes, or the cleanup of a later merge of a newer segment: both remove only images that no segment names and that no plan
//! of the handle holds. A plan holds its new segments, not their images: the parts of an image are made from the segment one at a
//! time as they are written (issue #773). The merge hands the segment to the handle: the publish of a staged plan (a seal's too) keeps it with
//! its `uid` where `segments` finds it, so the first search after the publish reads no image from the database. It is held apart from the cache,
//! which a search on an older snapshot trims, it is taken only for the same `(id, uid)` (a rolled back publish leaves an entry that nothing
//! matches), and the next publish of the same kind replaces what no search has taken. Other handles and processes read the image from the
//! database as before.
//!
//! # Stopping the maintenance
//!
//! A build can take seconds. A host that wants to close, or to have the processor back, calls [`SqliteIndex::stop_maintenance`]`(true)` from
//! any thread: `prepare_seal`, `prepare_merge`, `stage_seal`, `stage_merge`, `seal`, `merge`, `merge_now`, `settle`, and `maintain` then
//! return [`SqliteError::Stopped`], at their start or at the next check of a running call. Nothing that the stopped step did is visible: a
//! build is dropped, a settle is rolled back, and the parts that a staging had written are deleted by the next staging or merge cleanup.
//! What `maintain` had published before stays, and it then returns its counts, not `Stopped`. A stop that comes when the work of a call is
//! done (only a checkpoint of the WAL is left) changes nothing but that the checkpoint is left out. `publish`, `publish_merge`, `add`,
//! `delete`, and `search` are not affected, except that `publish_merge` leaves the rest of its cleanup of old images to a later one.
//! Clearing the flag is all it takes to go on.
//!
//! A staging or a cleanup also pauses between its write transactions, up to 100 ms at a time, and looks at the flag before and after a
//! pause, so a stop can take that much longer to return.
//!
//! A check comes after every 32 inserts of a build, every few hundred rows of a read or of the effort measurement, and before each part of a
//! staged image. Some steps run as one piece between two checks: a single SQL statement (`sqlite3_interrupt` ends a long read; a checkpoint of
//! the WAL waits for the disk), the load of a segment image that the handle has not read yet, the copy of a graph, and the assembly of a new
//! segment. At 100,000 rows of 768 dimensions on a laptop a stop during a build returned within 40 ms, and a stop that fell into one of those
//! steps took up to about 160 ms.
//!
//! A host that closes sets the flag, joins its maintenance threads, and then closes its connections. Do not `fork` while a call on a handle
//! runs on another thread: the child gets the handle's locks as they are, and a call on it there can wait forever.
//!
//! # The marks stay few (issue #742)
//!
//! Over a host column a `seg = 0` mark means "this id changed since the last seal": the tail reads the host row, and every segment hides the
//! id. A seal and a merge keep these marks to what changed since: a mark of an updated row is absorbed by the new segment (older copies get a
//! mark of their own segment), and a mark of a host row that is gone becomes a mark on each segment that holds a copy, and goes
//! (`settle_gone`). Which marks are of gone rows is read before the write lock (`gone_ahead`), and under it only the keys that the change log
//! names since then are looked up again, so a key that is inserted again keeps its mark (its insert wrote one, and the tail reads the new row);
//! inside the host's transaction all of them are read under the lock. And a plan that was built earlier hides its own copy of a row that
//! is gone by the same rules as before (`gone` of a seal, `newly` of a merge). A workload of deletes only fills no tail and so seals nothing: [`SqliteIndex::settle`] is a publish
//! that turns these marks into marks on the segments and cuts the change log (no `version`: nothing a search returns changes), and
//! `maintain` calls it when [`SqliteIndex::settle_due`] says `tail_limit` of them have piled up. Rows whose host vector reads NULL keep a `seg = 0` mark, as
//! before, until the row changes or goes.
//!
//! The marks with `seg > 0` change only in a publish, a merge or a settle, and each of them writes a new random token (the row `seg = -2` of
//! `<name>_tv_del`, in `ver`; a rollback takes it back with the marks). The handle keeps the hidden rows of the marks with `seg > 0`, keyed by the
//! `instance`, the token and the `(id, uid)` of the segments (the last also catches a publish of a release that knows no token), and a search
//! after a change adds to the kept bits the ids of the new entries of the change log (see "What a search keeps"), with no listing of the marks
//! with `seg = 0`. An index over its own vectors writes its marks at every `add` and `delete`, so it reads them all at every such search. The
//! two do not stop each other: a seal publishes while a merge builds (`publish_merge` carries over what the seal hid), so a host runs the seal
//! on one connection and thread and the merge on another, each publish a short write; [`SqliteIndex::maintain`] does both on the calling
//! thread, one after the other.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::panic::{RefUnwindSafe, UnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use rusqlite::limits::Limit;
use rusqlite::{Connection, OptionalExtension, params};

use crate::build::{Built, GraphBuilder, Pace, graph_form_in_place};
use crate::config::BuildPrecision;
use crate::config::Config;
use crate::config::MergeMode;
use crate::config::Quant;
use crate::context::Freshness;
use crate::crc32c::crc32c;
use crate::effort::{Carried, measured_segment, measured_segment_on_codes};
use crate::error::Error;
use crate::flat::FlatIndex;
use crate::graph::{Hidden, Hit, Scratch, SearchParams};
use crate::index::{Source, cancelled, merge, search_sources};
use crate::kernel::{Kernel, SumOrder};
use crate::quantkernel::QuantKernel;
use crate::rows::{ChunkTag, Rows, Stored};
use crate::segment::{Metric, Segment, f32_to_f16};
use crate::source::VectorSource;
use crate::sq8mean::{MeanSum, quantize_about};
use crate::tail::{Scan, TailRef, TailWriter};
use crate::tiered::merge::{Reuse, Shape, largest_of, pick_in_tier, same_graph};

use crate::view::{normalize, stored_form};
use crate::writer::code_bytes;
use grown::{Cached, DELTAS_MARK, Growth};

/// The time of the parts of a search, for the test of tiervec#735 (feature `search-profile`; no host enables it). Each search adds its parts
/// to a record; `report` prints, for the searches at or below the median and for the slowest 1%, the mean of each part.
#[cfg(feature = "search-profile")]
pub mod profile {
    use std::cell::Cell;
    use std::sync::Mutex;
    pub const PARTS: [&str; 9] = [
        "begin",
        "probe",
        "tail_read",
        "segments",
        "hidden",
        "flat_build",
        "flat_scan",
        "graph",
        "end",
    ];
    // the parts in nanoseconds, then the total, then the SQLite page cache misses of the search
    type Rec = [u64; 11];
    thread_local!(static CUR: Cell<Rec> = const { Cell::new([0; 11]) });
    static LOG: Mutex<Vec<Rec>> = Mutex::new(Vec::new());
    pub fn add(part: usize, ns: u64) {
        CUR.with(|c| {
            let mut r = c.get();
            r[part] += ns;
            c.set(r);
        });
    }
    /// the page cache misses that the harness counted for the search that just ended
    pub fn add_misses(n: u64) {
        add(10, n)
    }
    thread_local!(static START: Cell<Option<std::time::Instant>> = const { Cell::new(None) });
    pub fn start() {
        CUR.with(|c| c.set([0; 11]));
        START.with(|s| s.set(Some(std::time::Instant::now())));
    }
    /// the time from the start of the search to now, as the part `begin` (the scope that opens the snapshot)
    pub fn mark_begin() {
        if let Some(t) = START.with(|s| s.get()) {
            add(0, t.elapsed().as_nanos() as u64);
        }
    }
    /// the total of the search; the part `end` is what the other parts leave
    pub fn finish() {
        let Some(t) = START.with(|s| s.take()) else {
            return;
        };
        CUR.with(|c| {
            let mut r = c.get();
            r[9] = t.elapsed().as_nanos() as u64;
            r[8] = r[9].saturating_sub(r[..8].iter().sum::<u64>());
            c.set(r);
        });
    }
    /// moves the record of the search to the log; the harness calls it after `add_misses`
    pub fn commit() {
        CUR.with(|c| {
            let r = c.replace([0; 11]);
            LOG.lock().unwrap().push(r);
        });
    }
    pub fn report() -> String {
        let mut log = LOG.lock().unwrap().clone();
        if log.is_empty() {
            return "null".into();
        }
        log.sort_by_key(|r| r[9]);
        let n = log.len();
        let mean = |rows: &[Rec]| -> String {
            let k = rows.len().max(1) as f64;
            let mut o = String::new();
            for (i, name) in PARTS.iter().enumerate() {
                o += &format!(
                    "\"{name}_us\":{:.1},",
                    rows.iter().map(|r| r[i]).sum::<u64>() as f64 / k / 1e3
                );
            }
            o += &format!(
                "\"total_us\":{:.1},\"misses\":{:.2},\"n\":{}",
                rows.iter().map(|r| r[9]).sum::<u64>() as f64 / k / 1e3,
                rows.iter().map(|r| r[10]).sum::<u64>() as f64 / k,
                rows.len()
            );
            o
        };
        let p50 = &log[..n / 2 + 1];
        let tail = &log[n - (n / 100).max(1)..];
        let all = &log[..];
        format!(
            "{{\"p50_and_below\":{{{}}},\"slowest_1pct\":{{{}}},\"all\":{{{}}}}}",
            mean(p50),
            mean(tail),
            mean(all)
        )
    }
    pub fn reset() {
        LOG.lock().unwrap().clear();
    }
}
/// times `$e` as part `$i` of the search under the feature `search-profile`; without it, `$e`
macro_rules! prof {
    ($i:expr, $e:expr) => {{
        #[cfg(feature = "search-profile")]
        {
            let t = std::time::Instant::now();
            let r = $e;
            profile::add($i, t.elapsed().as_nanos() as u64);
            r
        }
        #[cfg(not(feature = "search-profile"))]
        {
            $e
        }
    }};
}

/// Why a call of the adapter failed: the library, or SQLite.
#[derive(Debug)]
pub enum SqliteError {
    Tiervec(Error),
    Sqlite(rusqlite::Error),
    /// A call failed or was refused and the savepoint that it opened could not be rolled back (a host authorizer denied it, for
    /// instance). The host's transaction then holds the partial changes of the call: roll the transaction back, do not commit it.
    Cleanup(String),
    /// [`SqliteIndex::stop_maintenance`] is set on the handle: the call gave up, and nothing of its work is visible. `maintain` returns this
    /// only when it had published nothing; after a publish it returns its counts.
    Stopped,
}

impl fmt::Display for SqliteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SqliteError::Tiervec(e) => write!(f, "{e}"),
            SqliteError::Sqlite(e) => write!(f, "sqlite: {e}"),
            SqliteError::Cleanup(m) => write!(f, "{m}"),
            SqliteError::Stopped => write!(f, "stopped: stop_maintenance is set on this handle"),
        }
    }
}

impl std::error::Error for SqliteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            SqliteError::Tiervec(e) => Some(e),
            SqliteError::Sqlite(e) => Some(e),
            SqliteError::Cleanup(_) | SqliteError::Stopped => None,
        }
    }
}

impl From<Error> for SqliteError {
    fn from(e: Error) -> Self {
        SqliteError::Tiervec(e)
    }
}

impl From<rusqlite::Error> for SqliteError {
    fn from(e: rusqlite::Error) -> Self {
        SqliteError::Sqlite(e)
    }
}

type Result<T> = std::result::Result<T, SqliteError>;

/// Gives the memory that a build freed back to the system when the build ends, however it ends: done, stopped, or failed. A call that
/// found nothing to build turns it off.
struct GiveBack(bool);

impl Drop for GiveBack {
    fn drop(&mut self) {
        if self.0 {
            crate::trim::give_back_freed();
        }
    }
}

/// what a test hears at each place where a maintenance call looks at the stop flag (see `on_maintenance_check`)
type CheckHook = Box<dyn Fn(&'static str) + Send + Sync + UnwindSafe + RefUnwindSafe>;

/// a build or a measurement that the stop flag ended says `Error::Closed`: the caller of the adapter gets `Stopped`
fn stoppable<T>(built: std::result::Result<T, Error>) -> Result<T> {
    built.map_err(|e| match e {
        Error::Closed => SqliteError::Stopped,
        e => e.into(),
    })
}

/// the most bytes in one part of a segment image (a lower `SQLITE_LIMIT_LENGTH` makes the parts smaller)
const PART_BYTES: usize = 256 << 20;

/// the most bytes in one part of a staged image, and so in one write transaction of the staging (issue #735): a writer of the host waits for
/// at most one such transaction, never for the whole image
const STAGE_BYTES: usize = 1 << 20;

/// the least and the most time that the maintenance leaves the write lock free between two of its write transactions (see `SqliteIndex::paced`)
const MIN_PAUSE: Duration = Duration::from_millis(1);
const MAX_PAUSE: Duration = Duration::from_millis(100);

/// the paced transactions of a handle in the order they ran, for the tests: the thread, the start, and the time the pace counts it as held
type PaceLog = Arc<Mutex<Vec<(std::thread::ThreadId, Instant, Duration)>>>;

/// the bytes of a staged image after which the staging checkpoints the WAL (`PASSIVE`, on the staging's own connection): the WAL then
/// never holds much more than this of the image, and the checkpoint that a commit of the host runs later has little to flush (issue #745).
/// 32 MiB is about the size where one checkpoint is a fraction of a second on a laptop SSD and the number of checkpoints of a 1 GB image is
/// still small. A test lowers it through `set_stage_checkpoint_bytes`.
static STAGE_CHECKPOINT_BYTES: AtomicUsize = AtomicUsize::new(32 << 20);

/// the most segments of one kind of publish (seal, merge) that are kept for a search to take (see `Handed`): the outputs of the newest publish
const HANDED_MAX: usize = 16;

/// Segments that a publish of this handle hands to the next search that reads them (issue #745): the plan has built the segment in memory
/// for its staging, and a search that took it from the database would read the whole image back. An entry is `(id, uid, segment)`, and a
/// search takes it only when its snapshot lists the same `(id, uid)`, so an entry of a publish that the host rolled back (its `uid` is gone)
/// is never used. It is held here and not in `cache`, because a search on an older snapshot drops from `cache` what its own snapshot does not
/// list. A search that takes an entry removes it; the next publish of the same kind replaces what is left.
#[derive(Default)]
struct Handed {
    merge: Vec<(i64, i64, Arc<Segment>)>,
    seal: Vec<(i64, i64, Arc<Segment>)>,
}

/// A segment image that `stage_seal` or `stage_merge` has already written to `<name>_tv_img` under a segment id that nothing names yet: the
/// publish checks that the rows are all there and only flips the metadata.
struct Staged {
    seg: i64,
    written: Written,
    /// keeps the image from the cleanup of another staging of this handle, for as long as the plan lives
    _live: Arc<LiveStage>,
}

/// what `write_parts` wrote and named for one segment: the parts of its image and their bytes, and the chunks of codes and their bytes
struct Written {
    parts: i64,
    bytes: i64,
    chunks: i64,
    codes: i64,
}

/// The ids whose images a plan of this handle is staging or holds staged. A host may run the seal on one thread and the merge on another, and
/// each staging deletes the images that no segment names: without this list the seal would delete the image of the merge that is being
/// staged, whose publish is then refused, and with a steady stream of seals a large merge would never finish (issue #742).
type LiveStages = Arc<Mutex<BTreeSet<i64>>>;

struct LiveStage {
    ids: std::ops::Range<i64>,
    all: LiveStages,
}

impl LiveStage {
    fn new(all: &LiveStages, ids: std::ops::Range<i64>) -> Arc<LiveStage> {
        all.lock()
            .unwrap_or_else(|p| p.into_inner())
            .extend(ids.clone());
        Arc::new(LiveStage {
            ids,
            all: Arc::clone(all),
        })
    }
}

impl Drop for LiveStage {
    fn drop(&mut self) {
        let mut all = self.all.lock().unwrap_or_else(|p| p.into_inner());
        for id in self.ids.clone() {
            all.remove(&id);
        }
    }
}

/// Turns the automatic checkpoint of the connection off for the length of a scope and puts the setting back. SQLite runs that checkpoint in
/// the commit that crosses `wal_autocheckpoint` pages, on the committing thread; the publish and the staging must not carry the WAL writes of
/// a whole image (issue #735): `SqliteIndex::checkpoint_wal` does that, outside them.
struct NoAutoCheckpoint<'a> {
    conn: &'a Connection,
    pages: i64,
}

impl<'a> NoAutoCheckpoint<'a> {
    fn new(conn: &'a Connection) -> Result<Option<Self>> {
        if !conn.is_autocommit() {
            return Ok(None);
        }
        // a host whose authorizer denies the pragma keeps its setting: the publish goes on
        let Ok(pages) = conn.query_row("PRAGMA wal_autocheckpoint", [], |r| r.get::<_, i64>(0))
        else {
            return Ok(None);
        };
        if pages <= 0 || conn.execute_batch("PRAGMA wal_autocheckpoint = 0").is_err() {
            return Ok(None);
        }
        Ok(Some(Self { conn, pages }))
    }
}

impl Drop for NoAutoCheckpoint<'_> {
    fn drop(&mut self) {
        let _ = self
            .conn
            .execute_batch(&format!("PRAGMA wal_autocheckpoint = {}", self.pages));
    }
}

fn metric_code(m: Metric) -> i64 {
    match m {
        Metric::Cosine => 0,
        Metric::Dot => 1,
        Metric::L2 => 2,
    }
}

fn metric_of(code: i64) -> Result<Metric> {
    match code {
        0 => Ok(Metric::Cosine),
        1 => Ok(Metric::Dot),
        2 => Ok(Metric::L2),
        _ => Err(Error::corrupt("MANIFEST", format!("unknown metric code {code}")).into()),
    }
}

fn vector_bytes(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// How a vector sits in the host column of an index over a host column ([`SqliteIndex::create_over_as`]). This is the precision of the
/// host's own bytes, a different thing from `graph.fp16`, which is tiervec's copy of the vectors inside a segment (an index over a host
/// column keeps no such copy).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HostPrecision {
    /// a BLOB of `4 * dim` bytes, little-endian fp32 (the default, and the only one before this setting)
    #[default]
    F32,
    /// a BLOB of `2 * dim` bytes, little-endian IEEE 754 binary16. Every value widens to fp32 exactly, so an index over such a column
    /// answers as one over the same values as fp32
    F16,
}

impl HostPrecision {
    /// the bytes of one component in the column
    pub fn bytes_per_dim(self) -> usize {
        match self {
            HostPrecision::F32 => 4,
            HostPrecision::F16 => 2,
        }
    }

    /// the text kept in the manifest (`None` for fp32, so that the manifest of an fp32 index is what it was before this setting)
    fn stored(self) -> Option<&'static str> {
        match self {
            HostPrecision::F32 => None,
            HostPrecision::F16 => Some("f16"),
        }
    }

    fn of_stored(text: Option<&str>) -> Result<HostPrecision> {
        match text {
            None => Ok(HostPrecision::F32),
            Some("f16") => Ok(HostPrecision::F16),
            Some(other) => {
                Err(Error::corrupt("MANIFEST", format!("unknown host precision `{other}`")).into())
            }
        }
    }

    /// `out` filled from the bytes of one vector, which must be `out.len() * bytes_per_dim()` long (the caller checks)
    fn widen(self, bytes: &[u8], out: &mut [f32]) {
        match self {
            HostPrecision::F32 => {
                for (x, c) in out.iter_mut().zip(bytes.as_chunks::<4>().0) {
                    *x = f32::from_le_bytes(*c);
                }
            }
            HostPrecision::F16 => {
                // the widening kernel of this CPU (F16C, NEON or portable), on blocks of words so that no heap is touched per row
                static KERNEL: std::sync::OnceLock<crate::quantkernel::QuantKernel> =
                    std::sync::OnceLock::new();
                let widen = KERNEL
                    .get_or_init(crate::quantkernel::QuantKernel::detect)
                    .widen_f16;
                let mut words = [0u16; 256];
                for (chunk, out) in bytes.chunks(512).zip(out.chunks_mut(256)) {
                    let words = &mut words[..out.len()];
                    for (w, b) in words.iter_mut().zip(chunk.as_chunks::<2>().0) {
                        *w = u16::from_le_bytes(*b);
                    }
                    widen(words, out);
                }
            }
        }
    }
}

/// The bytes of a vector for a host column of precision [`HostPrecision::F16`]: little-endian fp16, each component the nearest fp16 (ties
/// to even). A component that is NaN or infinite, or whose magnitude is too large for fp16 (65,520 or more, which would round to an
/// infinity), is refused with `Error::Argument` and nothing is written: this never produces an infinity. A component too small for fp16
/// rounds to a subnormal or to zero, as any rounding does.
pub fn encode_fp16(v: &[f32]) -> std::result::Result<Vec<u8>, Error> {
    let mut out = Vec::with_capacity(v.len() * 2);
    for (i, &x) in v.iter().enumerate() {
        let h = crate::segment::f32_to_f16(x);
        if !x.is_finite() || h & 0x7c00 == 0x7c00 {
            return Err(Error::Argument(format!(
                "component {i} ({x}) cannot be held as a finite fp16 value (the largest is 65504)"
            )));
        }
        out.extend_from_slice(&h.to_le_bytes());
    }
    Ok(out)
}

/// Appends the `dim` floats of a stored vector to `out`: the rows of a seal or a merge are read into one array, not one buffer a row
/// (issue #734: a buffer a row is freed into the arenas of the allocator in pieces that it keeps).
fn push_vector(out: &mut Vec<f32>, bytes: &[u8], dim: usize, prec: HostPrecision) -> Result<()> {
    let want = dim * prec.bytes_per_dim();
    if bytes.len() != want {
        return Err(Error::corrupt(
            "VEC",
            format!("a stored vector has {} bytes, not {want}", bytes.len()),
        )
        .into());
    }
    let at = out.len();
    out.resize(at + dim, 0.0);
    prec.widen(bytes, &mut out[at..]);
    Ok(())
}

/// Widens one stored vector into a buffer of `dim` floats that the caller reuses
fn vector_into(bytes: &[u8], prec: HostPrecision, out: &mut [f32]) -> Result<()> {
    let want = out.len() * prec.bytes_per_dim();
    if bytes.len() != want {
        return Err(Error::corrupt(
            "VEC",
            format!("a stored vector has {} bytes, not {want}", bytes.len()),
        )
        .into());
    }
    prec.widen(bytes, out);
    Ok(())
}

/// Ends the adapter's own savepoint (or the transaction that it opened on an idle connection) unless it was released: when the body failed,
/// and when it unwound (a callback of the caller panicked), so that the caller's connection is not left inside it.
struct Abandon<'a> {
    conn: &'a Connection,
    owns_transaction: bool,
    armed: bool,
}

impl Abandon<'_> {
    /// Ends the savepoint (or the transaction) by rolling it back, and says so when that fails: the changes of the call are then still in
    /// the host's transaction. `why` is what made the call give up, if it was an error.
    fn rollback(&mut self, why: Option<&SqliteError>) -> Result<()> {
        self.armed = false;
        let done = if self.owns_transaction {
            self.conn.execute_batch("ROLLBACK")
        } else {
            self.conn
                .execute_batch("ROLLBACK TO tv_atomic; RELEASE tv_atomic")
        };
        done.map_err(|e| {
            let first = why.map(|w| format!(" (the call failed first: {w})")).unwrap_or_default();
            SqliteError::Cleanup(format!(
                "the changes of a tiervec call could not be rolled back ({e}){first}: the transaction holds partial changes of the index, so roll it back and do not commit it"
            ))
        })
    }
}

impl Drop for Abandon<'_> {
    fn drop(&mut self) {
        // only a callback that unwound gets here (every other path rolls back with `rollback`, which reports a failure): the error of a
        // cleanup that fails during a panic has nowhere to go
        if self.armed {
            let _ = self.rollback(None);
        }
    }
}

/// A named step of a publish, where the tests kill the process (issue #499, slice 2): with the feature `kill-points` and the environment
/// variable `TIERVEC_KILL_AT` equal to the name, the process ends there with the transaction open: with SIGKILL on Unix, elsewhere by an exit with the code 86. Without the feature the
/// macro expands to nothing, so no build of a host has it.
#[cfg(feature = "kill-points")]
macro_rules! kill_point {
    ($($name:tt)*) => {
        if std::env::var("TIERVEC_KILL_AT").is_ok_and(|v| v == format!($($name)*)) {
            // SAFETY: raise has no preconditions; the signal ends the process at once
            #[cfg(unix)]
            unsafe {
                libc::raise(libc::SIGKILL);
            }
            #[cfg(not(unix))]
            std::process::exit(86);
        }
    };
}
#[cfg(not(feature = "kill-points"))]
macro_rules! kill_point {
    ($($name:tt)*) => {};
}

/// Opens the scope of a call: on an idle connection a transaction of its own, inside the host's transaction a nested savepoint. A call
/// that writes (`write`) begins with `BEGIN IMMEDIATE` on an idle connection and takes the write lock at once. A deferred `SAVEPOINT`
/// would start as a read transaction, and in WAL mode the first write of a transaction that read before, after another connection
/// committed, fails with SQLITE_BUSY_SNAPSHOT, which the busy handler does not wait for (https://www.sqlite.org/rescode.html). With the
/// lock held from the start the call waits in the busy handler of the host's connection (a host setting) and then reads the latest
/// state, so a stale plan ends as `Ok(false)`. A read-only call keeps the deferred form: it takes no write lock and never blocks a writer.
/// Inside the host's transaction nothing can be chosen here: if that transaction is a read transaction that another connection has
/// outdated, the first write of the call fails with that error, and the host must begin its transaction with `BEGIN IMMEDIATE`.
fn begin_scope(conn: &Connection, write: bool) -> Result<(Abandon<'_>, bool)> {
    let owns_transaction = conn.is_autocommit();
    let immediate = owns_transaction && write;
    // the SAVEPOINT of an idle connection opens a transaction that only a commit or a ROLLBACK ends: `ROLLBACK TO` keeps it open
    // a search opens and ends one each time: those two statements are kept prepared
    if immediate {
        conn.execute_batch("BEGIN IMMEDIATE")?;
    } else {
        conn.prepare_cached("SAVEPOINT tv_atomic")?.execute([])?;
    }
    Ok((
        Abandon {
            conn,
            owns_transaction,
            armed: true,
        },
        immediate,
    ))
}

/// Ends a scope that was not rolled back. A release can fail (SQLITE_BUSY in rollback-journal mode) and leaves the savepoint, and the
/// transaction it opened, in place: it is rolled back then.
fn end_scope(conn: &Connection, guard: &mut Abandon<'_>, immediate: bool) -> Result<()> {
    let ended = if immediate {
        conn.execute_batch("COMMIT")
    } else {
        conn.prepare_cached("RELEASE tv_atomic")
            .and_then(|mut st| st.execute([]).map(|_| ()))
    };
    if let Err(e) = ended {
        let e = SqliteError::from(e);
        guard.rollback(Some(&e))?;
        return Err(e);
    }
    guard.armed = false;
    Ok(())
}

/// Runs `body` inside a savepoint: its writes stand together or not at all, whether the connection is in a transaction of the host or not.
/// For a call that writes (see `begin_scope`); a call that only reads uses `reading`.
fn atomically<T>(conn: &Connection, body: impl FnOnce() -> Result<T>) -> Result<T> {
    scoped(conn, true, body)
}

/// `atomically` for a call that only reads: one snapshot, no write lock.
fn reading<T>(conn: &Connection, body: impl FnOnce() -> Result<T>) -> Result<T> {
    scoped(conn, false, body)
}

fn scoped<T>(conn: &Connection, write: bool, body: impl FnOnce() -> Result<T>) -> Result<T> {
    let (mut guard, immediate) = begin_scope(conn, write)?;
    let value = match body() {
        Ok(v) => v,
        Err(e) => {
            guard.rollback(Some(&e))?;
            return Err(e);
        }
    };
    end_scope(conn, &mut guard, immediate)?;
    Ok(value)
}

/// `atomically` for a body that may refuse: when it returns false, its writes are rolled back, not released. A rollback that fails is an
/// error, never `Ok(false)`, which means that nothing changed.
fn atomically_unless(conn: &Connection, body: impl FnOnce() -> Result<bool>) -> Result<bool> {
    let (mut guard, immediate) = begin_scope(conn, true)?;
    match body() {
        Ok(true) => {}
        Ok(false) => {
            guard.rollback(None)?;
            return Ok(false);
        }
        Err(e) => {
            guard.rollback(Some(&e))?;
            return Err(e);
        }
    }
    end_scope(conn, &mut guard, immediate)?;
    Ok(true)
}

/// What `prepare_seal` built: the tail as of the snapshot it read, as one segment image. Hand it to [`SqliteIndex::publish`].
pub struct SealPlan {
    /// the vector table of the index that built it: a plan is published to that index only
    source: String,
    /// the instance id of the index that built it (a re-created index of the same name has another)
    instance: i64,
    version: i64,
    /// `(id, ver)` of each row of the image, in row order (host-column mode: `ver` is that of the row's mark in `<name>_tv_del`, 0 for none)
    rows: Vec<(i64, i64)>,
    /// host-column mode: a hash of the vector bytes of each row, as the plan read them (a publish compares, see `refresh_changed`)
    hashes: Vec<u64>,
    /// host-column mode: the watermark that the plan read, and the one that it publishes
    watermark: i64,
    new_watermark: i64,
    /// the built segment: the parts of its image are made from it as they are written
    segment: Arc<Segment>,
    /// set by `stage_seal`: the image is in the database already, and the publish hands `segment` to the handle (issue #745)
    staged: Option<Staged>,
    /// set when `segment` is a segment of the index that was grown (`MergeMode::Grow`): its publish writes the delta and no image
    growth: Option<Growth>,
}

impl SealPlan {
    /// the number of rows of the segment
    pub fn rows(&self) -> usize {
        self.rows.len()
    }
}

/// What a call over a host column has checked before it takes the write lock, as of one entry of the change log: the planned rows of a seal
/// (`check_ahead`), or the marks of gone rows (`gone_ahead`). Under the lock only the ids of the later entries, and the suspects, are
/// looked at again.
struct Checked {
    stamp: i64,
    /// `(seq, token)` of the last entry of the log in the snapshot of the check
    head: (i64, i64),
    /// of a seal: planned rows that differ from the plan or are gone, and host rows below the new watermark that the plan did not read; of
    /// `gone_ahead`: the ids of the marks of gone rows
    suspects: Vec<i64>,
}

/// The host table of an index over a host column, as names that are safe to put in a statement: the table is qualified with its schema
/// (`main`, so a TEMP table of the same name cannot answer a read), the vector column, and the primary key column that is the id.
struct Host {
    /// the table, `"main"."h"`
    table: String,
    col: String,
    id: String,
    /// how a vector sits in the column
    prec: HostPrecision,
}

/// what `prepare_seal` reads of a snapshot
struct Tail {
    version: i64,
    instance: i64,
    watermark: i64,
    rows: Vec<(i64, i64)>,
    hashes: Vec<u64>,
    /// the rows in stored form, `dim` floats each, one array (empty when `codes` is set)
    stored: Vec<f32>,
    /// a build on the 8-bit codes over host rows (issue #747): the codes of the rows, made while they were read, instead of `stored`
    codes: Option<HalfRows>,
}

/// Reads the vector of row `id` through `st` (one column) and appends it to `out`: `None` when there is no such row, `Some(false)` when the
/// value is not a BLOB of the size of a vector, `Some(true)` when it was appended.
fn read_vector_into(
    st: &mut rusqlite::Statement<'_>,
    id: i64,
    out: &mut Vec<f32>,
    dim: usize,
    prec: HostPrecision,
) -> Result<Option<bool>> {
    let mut rows = st.query([id])?;
    let Some(r) = rows.next()? else {
        return Ok(None);
    };
    match r.get_ref(0)? {
        rusqlite::types::ValueRef::Blob(b) if b.len() == dim * prec.bytes_per_dim() => {
            push_vector(out, b, dim, prec)?;
            Ok(Some(true))
        }
        _ => Ok(Some(false)),
    }
}

/// the growth of a connection's page cache in one scan, from which the pages that the scan brought in are given back
const SCAN_RELEASE_BYTES: u64 = 32 << 20;

/// how many rows a scan reads between two looks at the page cache
const SCAN_CHECK_ROWS: usize = 256;

/// how far the page cache may grow while a scan runs before the pages that it brought in are given back
const SCAN_STEP_BYTES: u64 = 8 << 20;

/// Called every `SCAN_CHECK_ROWS` rows of a scan: when the page cache has grown by more than `SCAN_STEP_BYTES` since `base`, the clean pages
/// that the scan brought in are given back and `base` is taken again.
fn scan_step(conn: &Connection, base: &mut u64) {
    if cache_used(conn).saturating_sub(*base) > SCAN_STEP_BYTES {
        let _ = conn.release_memory();
        *base = cache_used(conn);
    }
}

/// The `base` of the `scan_step`s of a publish: nothing is given back until its reads have grown the cache by `SCAN_RELEASE_BYTES`, and in
/// steps from then on. A release also drops the pages that the host had before, so a small publish leaves them; the growth is measured,
/// because a host row can be much larger than its vector.
fn publish_cache_base(conn: &Connection) -> u64 {
    cache_used(conn) + (SCAN_RELEASE_BYTES - SCAN_STEP_BYTES)
}

/// Rows of a build that make it large: the build holds them in its own array, and the page cache, which holds the pages of the same rows
/// (the scan brought them in, or the host's own writes did), is not left to hold them a second time beside the build (issue #734: with the
/// cache of the host at 0.5 GB, the 1.07 GB peak of the first seal of 100,000 rows of 768 floats).
const BIG_BUILD_BYTES: usize = 64 << 20;

/// After the scan of a seal or a merge, before its build: gives the clean pages of the page cache back to SQLite, and the freed memory
/// to the system, when the scan made the cache grow by more than `SCAN_RELEASE_BYTES` or read `BIG_BUILD_BYTES` of rows. A smaller build on
/// a connection that had its pages cached already keeps its working set. The pages are read again from the file by what needs them.
fn release_after_scan(conn: &Connection, cache_before: u64, scanned_bytes: usize) {
    if cache_used(conn).saturating_sub(cache_before) > SCAN_RELEASE_BYTES
        || scanned_bytes >= BIG_BUILD_BYTES
    {
        let _ = conn.release_memory();
        crate::trim::give_back_freed();
    }
}

/// Before the array of the rows of a large build is made (`BIG_BUILD_BYTES` and over): gives the clean pages of the page cache back to SQLite
/// and the freed memory to the system, so that the cache does not sit beside the array. What the scan then reads is given back in steps.
fn release_for_array(conn: &Connection, array_bytes: usize) {
    if array_bytes >= BIG_BUILD_BYTES {
        let _ = conn.release_memory();
        crate::trim::give_back_freed();
    }
}

/// the bytes that SQLite's page cache of the connection holds now (`SQLITE_DBSTATUS_CACHE_USED`)
fn cache_used(conn: &Connection) -> u64 {
    let (mut current, mut high) = (0i32, 0i32);
    // SAFETY: the handle is open and owned by `conn` for the whole call, and the two out-values are local integers
    unsafe {
        rusqlite::ffi::sqlite3_db_status(
            conn.handle(),
            rusqlite::ffi::SQLITE_DBSTATUS_CACHE_USED,
            &mut current,
            &mut high,
            0,
        );
    }
    current.max(0) as u64
}

/// the bytes of a BLOB value, borrowed from the statement (no copy)
fn blob_of(v: rusqlite::types::ValueRef<'_>) -> Result<&[u8]> {
    v.as_blob().map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Null, Box::new(e))
            .into()
    })
}

/// a hash of the bytes of a vector, to tell later whether a row still holds what a plan read (within one process)
fn hash_of(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

/// The tail that a handle keeps between searches, so that a search after a write reads the vectors of the rows that changed and no others
/// (issue #825).
struct KeptTail {
    instance: i64,
    schema: i64,
    /// the manifest `stamp` of the snapshot: after a publish the whole log is read, not the entries after `at`
    stamp: i64,
    /// the last log entry that `rows` has
    at: Option<LogPos>,
    rows: TailRows,
}

/// an entry of the change log, `(seq, token)`: where a reader of the log stopped
type LogPos = (i64, i64);

/// what a search read of the change log
struct LogRead {
    /// the whole log was read, not the entries after the position that the reader held
    whole: bool,
    /// the ids of the entries read, each with the token of its last one, in id order
    changed: Listed,
    /// the last entry of the log
    head: Option<LogPos>,
}

/// the last read of the log in a snapshot, with the position that it was asked for: the tail and the hidden rows mostly ask for the same one
type LogMemo = Option<(Option<LogPos>, Arc<LogRead>)>;

/// The tail rows in the list that the in-memory tier uses, which the snapshots of the handle share: a row that changes takes a new slot, and
/// a search that holds an older snapshot goes on reading the old one.
struct TailRows {
    writer: TailWriter,
    /// every id that the log names with the token of its last entry, in id order. An id that has no row in the tail (deleted, or a vector
    /// that reads as NULL) has an entry here and no row in `writer`
    tokens: Listed,
    /// the version of the list: the snapshot taken after a change sees the rows as of it
    ver: u64,
}

/// ids of the change log, each with the token of its last entry, in id order
type Listed = Vec<(i64, i64)>;

/// the vectors that a search read for the ids of the tail that changed: where the stored vector of each id starts in the array of floats,
/// `None` for one that reads as NULL
type Fetched = (HashMap<i64, Option<usize>>, Vec<f32>);

/// what a search scans of the tail: the list as of a version
type TailView = (TailRef, u64);

impl TailRows {
    fn view(&self) -> Option<TailView> {
        (self.writer.live() > 0).then(|| (self.writer.snapshot(), self.ver))
    }

    /// The ids of `listed` whose kept token is another one, and, when `listed` is the whole log, the kept ids that it no longer names. Both
    /// lists are in id order, so one pass over the two finds them.
    fn differ(&self, listed: &[(i64, i64)], whole: bool) -> (Vec<(i64, i64)>, Vec<i64>) {
        let (mut new, mut gone) = (Vec::new(), Vec::new());
        let mut at = 0;
        for &(id, token) in listed {
            if whole {
                while at < self.tokens.len() && self.tokens[at].0 < id {
                    gone.push(self.tokens[at].0);
                    at += 1;
                }
            } else {
                at += self.tokens[at..].partition_point(|k| k.0 < id);
            }
            let kept = self.tokens.get(at).filter(|k| k.0 == id);
            if kept.is_none_or(|k| k.1 != token) {
                new.push((id, token));
            }
            at += usize::from(kept.is_some());
        }
        if whole {
            gone.extend(self.tokens[at..].iter().map(|k| k.0));
        }
        (new, gone)
    }

    /// Brings the list to the state of `read`: the ids that are gone are taken out, and each id with another token takes what `fetched`
    /// read of it (the offset of its stored vector in `arena`, `None` for one that has no row). False, and nothing changed, when an id
    /// that needs its vector was not fetched.
    fn apply(
        &mut self,
        read: &LogRead,
        fetched: &HashMap<i64, Option<usize>>,
        arena: &[f32],
        dim: usize,
    ) -> bool {
        let (new, gone) = self.differ(&read.changed, read.whole);
        if new.iter().any(|n| !fetched.contains_key(&n.0)) {
            return false;
        }
        self.ver += 1;
        for &id in &gone {
            self.writer.remove(id, self.ver);
        }
        for &(id, _) in &new {
            match fetched[&id] {
                Some(at) => {
                    let row = &arena[at..at + dim];
                    if !self.writer.holds(id, row) {
                        self.writer.put(id, row, self.ver);
                    }
                }
                None => {
                    self.writer.remove(id, self.ver);
                }
            }
        }
        if read.whole {
            self.tokens.clone_from(&read.changed);
        } else {
            for &(id, token) in &new {
                match self.tokens.binary_search_by_key(&id, |k| k.0) {
                    Ok(at) => self.tokens[at].1 = token,
                    Err(at) => self.tokens.insert(at, (id, token)),
                }
            }
        }
        // the retired slots are bounded: beyond a quarter of the live rows the list is made again from those
        let live = self.writer.live();
        if self.writer.slots() - live > (live / 4).max(64) {
            self.writer = self.writer.compacted();
        }
        true
    }
}

impl LogRead {
    /// `entries` are `(seq, id, token)` in `seq` order, `before` the position that they follow
    fn of(whole: bool, entries: &[(i64, i64, i64)], before: Option<LogPos>) -> LogRead {
        let mut changed: Listed = entries.iter().map(|e| (e.1, e.2)).collect();
        // the sort is stable: of the entries of one id the last one stays
        changed.sort_by_key(|c| c.0);
        changed.dedup_by(|later, first| {
            let same = later.0 == first.0;
            if same {
                first.1 = later.1;
            }
            same
        });
        LogRead {
            whole,
            changed,
            head: entries.last().map(|e| (e.0, e.2)).or(before),
        }
    }
}

/// the segments of a snapshot with their ids, newest first
type Loaded = Vec<(i64, Arc<Segment>)>;

/// for each segment of a snapshot the rows that a mark hides, as bits, and their number
type HiddenRows = Vec<(Vec<u64>, usize)>;

/// A tiervec index stored in the tables of a SQLite database. The handle holds no connection and no lock: the segments that it has read
/// are cached by id and `uid` (a segment is immutable), and every call checks the cache against the table of the connection that it is given.
pub struct SqliteIndex {
    name: String,
    t_manifest: String,
    t_seg: String,
    t_img: String,
    t_del: String,
    t_vec: String,
    t_log: String,
    t_ref: String,
    t_chunk: String,
    dim: usize,
    metric: Metric,
    cfg: Config,
    kernel: Kernel,
    order: SumOrder,
    /// host-column mode: the quoted names of the host table and of its vector column
    host: Option<Host>,
    /// the `instance` of the manifest when this handle was made: a merge refuses a database whose index was dropped and made again since
    instance: i64,
    cache: Mutex<HashMap<i64, Cached>>,
    /// see [`SqliteIndex::set_insert_limit`]
    insert_limit: f64,
    /// what the last search read, with the tag of the snapshot it read it in (see `search`)
    kept: Mutex<Option<(Tag, Arc<Snapshot>)>>,
    /// how many searches read a snapshot instead of taking the kept one (for the tests)
    snapshot_reads: AtomicU64,
    /// those of them that read only what the change log names (`read_changed`)
    changed_reads: AtomicU64,
    /// how many log entries the last settle of this handle left (see `settle_due`); a hint, no state of the database
    log_floor: AtomicU64,
    /// see `KeptTail`
    kept_tail: Mutex<Option<KeptTail>>,
    /// how many vectors of tail rows the searches of this handle have read from the database (for the tests)
    tail_vectors_read: AtomicU64,
    /// host-column mode: the hidden rows of each segment that the marks with `seg > 0` give, with the key they were read under (see
    /// `MarksKey`); what changed since is added to them in `kept_changed`
    kept_marks: Mutex<Option<(MarksKey, Arc<MarkBits>)>>,
    /// see `KeptChanged`
    kept_changed: Mutex<Option<KeptChanged>>,
    /// how many rows of `<name>_tv_del` the snapshot reads of this handle read (for the tests)
    marks_read: AtomicU64,
    /// the ids of the staged images that plans of this handle hold (see `LiveStages`)
    live_stages: LiveStages,
    /// held while a staging takes its ids and enters them in `live_stages`, so that a later staging, whose ids are higher, sees them there
    stage_order: Mutex<()>,
    /// held by one paced write transaction of the maintenance through its look at the stop flag and the transaction itself, not through
    /// its pause, so that the transactions of this handle go one at a time (see `paced`). Lock order: `write_turn`, then `stage_order`,
    /// then `live_stages`; never take it while holding one of those. `not_before` is taken last or alone, for a moment. Only the
    /// maintenance takes it: a search and a write of the host never wait for it.
    write_turn: Mutex<()>,
    /// when the next paced write transaction may start. It only moves later (`note_write`); a publish moves it without a turn
    not_before: Mutex<Option<Instant>>,
    /// see `record_pace`
    pace_log: OnceLock<PaceLog>,
    /// segments that the last publishes handed over (see `Handed`)
    handed: Mutex<Handed>,
    /// how many segment images this handle has read from the database (a test of the handover reads it)
    image_reads: AtomicU64,
    /// the longest statement of a cleanup of images, in nanoseconds (a test and the measurement read it)
    cleanup_longest_ns: AtomicU64,
    /// how often a publish or a settle read all marks of gone rows under the write lock (see `gone_now`)
    gone_read_locked: AtomicU64,
    /// see [`SqliteIndex::stop_maintenance`]
    stopping: AtomicBool,
    /// see `on_maintenance_check`
    check_hook: OnceLock<CheckHook>,
}

// a host shares a handle between threads and may call it inside `catch_unwind`: a new field must not take that away
const _: () = {
    const fn holds<T: Send + Sync + UnwindSafe + RefUnwindSafe>() {}
    holds::<SqliteIndex>();
};

/// the hidden rows of each segment (by segment id) that the marks with `seg > 0` give, as bit sets
type MarkBits = HashMap<i64, Vec<u64>>;

/// The hidden rows with what changed since the last publish applied, as the last search left them, so that the next one looks up in the
/// segments only the ids of the log entries after `at`. When that entry is gone (a rollback) the bits are made again from those of `key`.
struct KeptChanged {
    key: MarksKey,
    /// the last log entry that is in `bits`
    at: Option<LogPos>,
    bits: MarkBits,
}

/// What names the marks with `seg > 0` of a snapshot (host-column mode, where only a publish writes them): the `instance`, the random
/// token that every publish, every merge and every [`SqliteIndex::settle`] replaces (the row `seg = MARKS_TOKEN` of `<name>_tv_del`), and the
/// `(id, uid)` of every segment, which also moves when a publish of an older release (that knows no token) changes them. A rollback takes
/// the new token back with the marks, and a random number does not come back with other marks, as a counter could.
#[derive(Clone, PartialEq, Eq)]
struct MarksKey {
    instance: i64,
    token: Option<i64>,
    segments: Vec<(i64, i64)>,
}

/// how many times `tail_limit` rows a handle keeps of the tail (see `SqliteIndex::kept_rows`)
const KEPT_TAILS: usize = 2;

/// the `seg` of the row of `<name>_tv_del` that holds the token of the marks in its `ver` (no segment has a negative id; `-1` is the hint
/// of a vector that read as NULL). A release that does not know the row never reads it: its queries name `seg = 0`, `seg = -1` or a segment
const MARKS_TOKEN: i64 = -2;

/// What names the state of the index in a snapshot: its `instance` (a drop and create makes another), the schema cookie of the database,
/// its `stamp`, a random number that every publish of a seal or a merge replaces, and the last entry of the change log, to which every
/// change of a row appends in its own transaction. A rollback (also to a savepoint) takes the entry and the stamp back with the change, and
/// both are random, so two snapshots with the same tag hold the same tail, the same hidden rows and the same segments, whatever connection or
/// process made them.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Tag {
    instance: i64,
    stamp: i64,
    /// the schema cookie: a change of the host table that no write notes (a dropped table, a dropped column) moves it
    schema: i64,
    /// the last entry of the change log
    head: Option<LogPos>,
}

/// the name of a table or a column, quoted, when it is letters, digits and underscores and does not start with a digit
fn table_names_one(name: &str) -> Result<String> {
    let ok = !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !ok {
        return Err(Error::Argument(format!(
            "the name `{name}` must be letters, digits and underscores, and not start with a digit"
        ))
        .into());
    }
    Ok(format!("\"{name}\""))
}

/// the tables of an index, qualified with `main` (the host's tables are `main` tables, and a TEMP table of the same name must neither be
/// dropped by a create nor answer a read); a trigger body takes the names unqualified (`local`), which SQLite resolves in the trigger's schema
fn table_names(name: &str) -> Result<[String; 8]> {
    table_names_one(name)?;
    Ok([
        "manifest", "seg", "img", "del", "vec", "log", "ref", "chunk",
    ]
    .map(|t| format!("\"main\".\"{name}_tv_{t}\"")))
}

/// The `CREATE TRIGGER` text of one trigger of an index over a host column, as SQLite stores it in `sqlite_master.sql` (no schema in front
/// of the name). `create_over` runs it (with `"main".` in front of the name) and `drop_index` compares the stored text with it: a trigger
/// is the index's own when the two are equal.
fn trigger_sql(name: &str, suffix: &str, table: &str, column: &str, key: &str) -> Result<String> {
    let [quoted_table, quoted_column, quoted_key] = [table, column, key].map(table_names_one);
    let (quoted_table, quoted_column, quoted_key) = (quoted_table?, quoted_column?, quoted_key?);
    let [t_manifest, _, _, t_del, _, t_log, ..] = table_names(name)?;
    let (m_local, d_local, l_local) = (local(&t_manifest), local(&t_del), local(&t_log));
    let unnote = |id: &str| format!("DELETE FROM {d_local} WHERE seg = -1 AND id = {id};");
    let note = |id: &str| {
        format!(
            "INSERT OR IGNORE INTO {d_local} (seg, id) SELECT -1, {id} WHERE new.{quoted_column} IS NULL;"
        )
    };
    // an upsert: under every conflict policy of the host statement the version changes, so a plan that read the old one cannot absorb it
    let mark = |id: &str| {
        format!(
            "INSERT INTO {d_local} (seg, id, ver) VALUES (0, {id}, random()) ON CONFLICT (seg, id) DO UPDATE SET ver = excluded.ver;"
        )
    };
    let (new_id, old_id) = (format!("new.{quoted_key}"), format!("old.{quoted_key}"));
    // an entry of the change log, which every reader of a kept tail goes by
    let log = |id: &str| format!("INSERT INTO {l_local} (id, token) VALUES ({id}, random());");
    let (log_new, log_old) = (log(&new_id), log(&old_id));
    let log_moved = format!(
        "INSERT INTO {l_local} (id, token) SELECT {old_id}, random() WHERE {old_id} IS NOT {new_id};"
    );
    let (unnote_old, unnote_new, note_new) = (unnote(&old_id), unnote(&new_id), note(&new_id));
    let sql = match suffix {
        "ins" => format!(
            "CREATE TRIGGER \"{name}_tv_ins\" AFTER INSERT ON {quoted_table}
                   WHEN new.{quoted_key} <= (SELECT watermark FROM {m_local}) BEGIN {} END;",
            mark(&new_id)
        ),
        "upd" => format!(
            "CREATE TRIGGER \"{name}_tv_upd\" AFTER UPDATE ON {quoted_table}
                   WHEN old.{quoted_key} IS NOT new.{quoted_key} OR old.{quoted_column} IS NOT new.{quoted_column} BEGIN {} {} {unnote_old} {unnote_new} {note_new} {log_moved} {log_new} END;",
            mark(&old_id),
            mark(&new_id)
        ),
        "del" => format!(
            "CREATE TRIGGER \"{name}_tv_del\" AFTER DELETE ON {quoted_table} BEGIN {} {unnote_old} {log_old} END;",
            mark(&old_id)
        ),
        _ => format!(
            "CREATE TRIGGER \"{name}_tv_nul\" AFTER INSERT ON {quoted_table} BEGIN {unnote_new} {note_new} {log_new} END;"
        ),
    };
    // SQLite stores the statement without its closing `;`
    Ok(sql.trim_end_matches(';').to_string())
}

const TRIGGER_SUFFIXES: [&str; 4] = ["ins", "upd", "del", "nul"];

/// The table and the SQL of the trigger `name` in the main schema, if there is one (names compare without case, as SQLite does).
fn trigger_row(conn: &Connection, name: &str) -> Result<Option<(String, Option<String>)>> {
    Ok(conn
        .query_row(
            "SELECT tbl_name, sql FROM main.sqlite_master WHERE type = 'trigger' AND name = ?1 COLLATE NOCASE",
            [name],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

fn local(qualified: &str) -> &str {
    qualified.trim_start_matches("\"main\".")
}

/// The most entries of tail rows that a cut of the change log holds to write them again after it dropped the log whole
const LOG_ENTRIES_WRITTEN_AGAIN: usize = 10_000;

/// Checks that a column of tiervec's own tables reads as what it holds, on this connection. An SQLite authorizer that answers `Ignore` to
/// a column read makes the column read as NULL, and one that answers `Deny` fails the statement. The columns checked here are `NOT NULL`
/// integers, so the type of the first row says it: a masked column reads as `null`. A table with no row has nothing to hide. The error
/// names the column and the fix.
fn require_readable(conn: &Connection, table: &str, column: &str, needed_for: &str) -> Result<()> {
    // a quoted name (the host's key column is held quoted) is shown and probed as the plain name
    let column = column.trim_matches('"');
    let masked = match conn
        .query_row(
            &format!("SELECT typeof(\"{column}\") FROM {table} LIMIT 1"),
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()
    {
        Ok(Some(t)) => t == "null",
        Ok(None) => false,
        Err(rusqlite::Error::SqliteFailure(e, _))
            if e.code == rusqlite::ErrorCode::AuthorizationForStatementDenied =>
        {
            true
        }
        Err(e) => return Err(e.into()),
    };
    if masked {
        return Err(hidden_column(table, column, needed_for));
    }
    Ok(())
}

/// Refuses a write of a publish that changed no row, as a host trigger with `RAISE(IGNORE)` makes it: the publish would go on without the
/// bytes or the name of them, and is rolled back instead.
fn one_row(changed: usize, table: &str) -> Result<()> {
    if changed == 1 {
        return Ok(());
    }
    Err(Error::Argument(format!(
        "a write to `{}` changed no row (a trigger on the table of the index?): nothing was published",
        local(table).trim_matches('"')
    ))
    .into())
}

/// the refusal of a call on a connection that may not read `table.column`
fn hidden_column(table: &str, column: &str, needed_for: &str) -> SqliteError {
    let table = local(table).trim_matches('"');
    Error::Argument(format!(
        "the column `{table}.{column}` is hidden from this connection (an SQLite authorizer masks or denies its read), and {needed_for}: allow reads of `{table}.{column}` on this connection, or run the call on a connection that may read it"
    ))
    .into()
}

impl SqliteIndex {
    fn handle(
        name: &str,
        dim: usize,
        metric: Metric,
        cfg: Config,
        host: Option<Host>,
    ) -> Result<SqliteIndex> {
        let [
            t_manifest,
            t_seg,
            t_img,
            t_del,
            t_vec,
            t_log,
            t_ref,
            t_chunk,
        ] = table_names(name)?;
        let order = SumOrder::jvm_default();
        Ok(SqliteIndex {
            name: name.to_string(),
            t_manifest,
            t_seg,
            t_img,
            t_del,
            t_vec,
            t_log,
            t_ref,
            t_chunk,
            dim,
            metric,
            cfg,
            kernel: Kernel::of(order),
            order,
            host,
            instance: 0,
            cache: Mutex::new(HashMap::new()),
            kept: Mutex::new(None),
            snapshot_reads: AtomicU64::new(0),
            changed_reads: AtomicU64::new(0),
            log_floor: AtomicU64::new(0),
            kept_tail: Mutex::new(None),
            tail_vectors_read: AtomicU64::new(0),
            kept_marks: Mutex::new(None),
            kept_changed: Mutex::new(None),
            marks_read: AtomicU64::new(0),
            live_stages: LiveStages::default(),
            stage_order: Mutex::new(()),
            write_turn: Mutex::new(()),
            not_before: Mutex::new(None),
            pace_log: OnceLock::new(),
            handed: Mutex::new(Handed::default()),
            image_reads: AtomicU64::new(0),
            cleanup_longest_ns: AtomicU64::new(0),
            gone_read_locked: AtomicU64::new(0),
            stopping: AtomicBool::new(false),
            check_hook: OnceLock::new(),
            insert_limit: DEFAULT_INSERT_LIMIT,
        })
    }

    /// Stops the maintenance of this handle from any thread, or lets it go on again (`false`). While it is set, `prepare_seal`,
    /// `prepare_merge`, `stage_seal`, `stage_merge`, `seal`, `merge`, `merge_now`, `settle`, and `maintain` return
    /// [`SqliteError::Stopped`], at their start or at the next check of a call that is running. `publish`, `publish_merge`, `add`,
    /// `delete`, and `search` go on as before. See "Stopping the maintenance" in the module documentation.
    pub fn stop_maintenance(&self, stop: bool) {
        self.stopping.store(stop, Ordering::Relaxed);
    }

    /// `hook` is called with the name of the phase at each check of the stop flag, on the thread that checks: a test stops a call at a
    /// phase from it, and a measurement finds the longest time between two checks. The checks of `stage` and `cleanup` come with the
    /// handle's turn to write held, so the hook must not run maintenance on this handle from them. It is also called with `gone_ahead`
    /// when a publish or a settle has read the marks of gone rows before its lock, where no stop flag is looked at. It is set once.
    #[doc(hidden)]
    pub fn on_maintenance_check(
        &self,
        hook: impl Fn(&'static str) + Send + Sync + UnwindSafe + RefUnwindSafe + 'static,
    ) {
        let _ = self.check_hook.set(Box::new(hook));
    }

    /// records the paced write transactions of this handle from now on (the tests of the pace read it). It is set once.
    #[doc(hidden)]
    pub fn record_pace(&self) -> PaceLog {
        Arc::clone(self.pace_log.get_or_init(PaceLog::default))
    }

    /// One write transaction of a staging or a cleanup (the parts of a staged image, the ids it takes, the deletes of old images). A
    /// waiting writer of SQLite does not queue: it polls, so transactions with no pause between them can keep it out for as long as
    /// the whole step runs. Before this one the lock has been free for about as long as the last one of this handle held it, at least
    /// `MIN_PAUSE` and at most `MAX_PAUSE`, so that a poll finds it free about every second time, whatever the writer's busy handler
    /// is; the time spent on other work in between counts as free. `write_turn` is held for the transaction, so that two maintenance
    /// threads of the handle do not fill each other's gaps, and not for the pause: the threads that wait sleep to the same time and then
    /// have the same chance at the turn, and one that finds the time moved sleeps again. No mutex, transaction, or statement is held in
    /// a pause. The stop flag is looked at before a pause, and `stopped` is asked once, in the turn, before the transaction. Another
    /// handle, in this process or another, has its own pace.
    fn paced<T>(
        &self,
        stopped: &dyn Fn() -> bool,
        transaction: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let pause = || {
            let next = *self.not_before.lock().unwrap_or_else(|p| p.into_inner());
            next.map_or(Duration::ZERO, |t| {
                t.saturating_duration_since(Instant::now())
            })
        };
        let _turn = loop {
            let left = pause();
            if !left.is_zero() {
                // the flag alone before a pause: `stopped` is asked once for a transaction
                if self.stopping.load(Ordering::Relaxed) {
                    return Err(SqliteError::Stopped);
                }
                std::thread::sleep(left);
                continue;
            }
            let turn = self.write_turn.lock().unwrap_or_else(|p| p.into_inner());
            // another thread may have written while this one waited for the turn
            if pause().is_zero() {
                break turn;
            }
        };
        if stopped() {
            return Err(SqliteError::Stopped);
        }
        let start = Instant::now();
        let out = transaction();
        let held = start.elapsed();
        self.note_write(held);
        if let Some(log) = self.pace_log.get() {
            log.lock().unwrap_or_else(|p| p.into_inner()).push((
                std::thread::current().id(),
                start,
                held,
            ));
        }
        out
    }

    /// a write transaction of the maintenance has just ended after `held` (with the wait for the lock, so at most too long): the next
    /// paced one waits as long, between `MIN_PAUSE` and `MAX_PAUSE`, or longer if an earlier transaction is owed more
    fn note_write(&self, held: Duration) {
        let next = Instant::now() + held.clamp(MIN_PAUSE, MAX_PAUSE);
        let mut not_before = self.not_before.lock().unwrap_or_else(|p| p.into_inner());
        *not_before = (*not_before).max(Some(next));
    }

    /// Runs a publish, which does not pause, and notes its time when it owns its transaction, so that the next paced transaction (the
    /// first delete of the cleanup) leaves a gap after it.
    fn noted<T>(&self, conn: &Connection, publish: impl FnOnce() -> T) -> T {
        let owns = conn.is_autocommit();
        let start = Instant::now();
        let out = publish();
        if owns {
            self.note_write(start.elapsed());
        }
        out
    }

    /// whether the call that asks has to give up (`at` names the phase, for the tests)
    fn stopped(&self, at: &'static str) -> bool {
        if let Some(hook) = self.check_hook.get() {
            hook(at);
        }
        self.stopping.load(Ordering::Relaxed)
    }

    fn check_stop(&self, at: &'static str) -> Result<()> {
        if self.stopped(at) {
            return Err(SqliteError::Stopped);
        }
        Ok(())
    }

    /// the tick of a graph build, called after every 32 inserts of each build thread
    fn build_tick(&self) -> std::result::Result<(), Error> {
        if self.stopped("build") {
            return Err(Error::Closed);
        }
        Ok(())
    }

    /// a stop flag for work that goes on for a while after it has seen the flag: once true it stays true, so that a flag that is set and
    /// cleared during a call cannot leave a result that was cut short
    fn latched(&self, at: &'static str) -> impl Fn() -> bool + Sync + '_ {
        let seen = AtomicBool::new(false);
        move || {
            if self.stopped(at) {
                seen.store(true, Ordering::Relaxed);
            }
            seen.load(Ordering::Relaxed)
        }
    }

    /// the graph of a finished build, unless the stop flag came: the repairs at the end of a build are then cut short and the graph is dropped
    /// The codes of a segment of a growing index lie in the small chunks from its first image on, in memory and in the database: a growth
    /// writes where the rows that come back were, all over the array.
    fn chunked_for_mode(&self, mut segment: Segment) -> Segment {
        if self.cfg.grows()
            && let Some(q) = &mut segment.sq8
        {
            q.codes.chunk_to_grow();
        }
        segment
    }

    fn finish(&self, builder: GraphBuilder) -> Result<Built> {
        let stop = self.latched("finish");
        let built = builder.finish_until(&stop);
        if stop() {
            return Err(SqliteError::Stopped);
        }
        Ok(built)
    }

    /// With `Config::merge_mode` `Insert`: a merge that would take the rows hidden and inserted since the last build from all rows above
    /// `limit` times the rows of its result builds from all rows instead. A setting of this handle, not stored in the database.
    pub fn set_insert_limit(&mut self, limit: f64) {
        self.insert_limit = limit;
    }

    /// the churn that is stored for segment `seg` (see `CHURN`), 0 for a segment that was built from all its rows
    fn churn_of(&self, conn: &Connection, seg: i64) -> Result<u64> {
        let v: Option<i64> = conn
            .query_row(
                &format!("SELECT ver FROM {} WHERE seg = ?1 AND id = ?2", self.t_del),
                [CHURN, seg],
                |r| r.get(0),
            )
            .optional()?;
        Ok(v.unwrap_or(0).max(0) as u64)
    }

    /// per segment, oldest first: a test and measurement hook
    #[doc(hidden)]
    pub fn segment_stats(&self, conn: &Connection) -> Result<Vec<SegmentStats>> {
        reading(conn, || {
            let segments = self.segments(conn, &mut || false)?.unwrap_or_default();
            let mut out = Vec::new();
            for (id, segment) in &segments {
                let (bits, hidden) = self.hidden_bits(conn, *id, segment)?;
                let info = segment.info();
                let mut seen = vec![false; info.n];
                let mut queue = Vec::new();
                if info.n > 0 {
                    seen[info.entry_row] = true;
                    queue.push(info.entry_row);
                }
                while let Some(u) = queue.pop() {
                    for &v in segment.links0(u) {
                        if !seen[v as usize] {
                            seen[v as usize] = true;
                            queue.push(v as usize);
                        }
                    }
                }
                let unreached = (0..info.n)
                    .filter(|&r| !seen[r] && bits[r >> 6] >> (r & 63) & 1 == 0)
                    .count();
                out.push(SegmentStats {
                    id: *id,
                    rows: info.n,
                    hidden,
                    unreached,
                    effort: info.measured_effort,
                    changed_since_measured: info.changed_since_measured,
                    churn: self.churn_of(conn, *id)?,
                });
            }
            Ok(out)
        })
    }

    /// a segment of this index has external vectors: the host column holds them and a search rescores from it. Not in the codes-only mode,
    /// where a segment holds codes and nothing else
    fn external(&self) -> bool {
        self.host.is_some() && !self.cfg.graph.sq8_only
    }

    /// The parameters that a seal or a merge builds its graph with (issue #747). The graph is picked on the 8-bit codes of both sides
    /// (`BuildPrecision::Sq8Sym`) when the index has codes and the configuration names no precision (`None`); a named precision, `Fp32`
    /// included, is used as named. The codes, the links and the file are the same kind of thing for every precision, so nothing that is
    /// stored changes; the image keeps the parameters of the index.
    fn build_graph(&self) -> crate::config::GraphParams {
        let mut g = self.cfg.graph;
        if g.build_precision.is_none() {
            g.build_precision = Some(if g.sq8 {
                BuildPrecision::Sq8Sym
            } else {
                BuildPrecision::Fp32
            });
        }
        g
    }

    /// whether the rows are turned into codes as they are read, so that no array of fp32 rows is made (`Sq8Sym`, over host rows or under
    /// `graph.sq8Only`, issue #784)
    fn codes_on_read(&self) -> bool {
        (self.external() || self.cfg.graph.sq8_only)
            && self.cfg.graph.sq8
            && self.build_graph().build_precision == Some(BuildPrecision::Sq8Sym)
    }

    /// the row, in the stored form that `normalize` made, put in graph form and its codes appended to `h` (the rows of `add_many_owned`)
    fn push_code_row(&self, h: &mut HalfRows, row: &mut [f32], mean: &[f32]) {
        graph_form_in_place(self.metric, row);
        self.push_codes_of(h, row, mean);
    }

    /// the codes of a row in graph form, about `mean`, appended to `h`
    fn push_codes_of(&self, h: &mut HalfRows, row: &[f32], mean: &[f32]) {
        let at = h.codes.len();
        h.codes.resize(at + self.dim, 0);
        let (b, d, nn) = quantize_about(mean, self.metric, row, &mut h.codes[at..]);
        h.base.push(b);
        h.delta.push(d);
        h.norm.push(nn);
    }

    /// The rows of a build on codes read again for its effort measurement (issue #747), after the read transaction of the build has ended
    /// (the exact scoring is not done where it would hold a writer up): `ids` are the ids of the rows in the order of the build. Each point
    /// read is its own short read; a row that cannot be read gives false, and the build is not measured. The page cache is let go of as in
    /// the scan.
    fn reread<'a>(
        &'a self,
        conn: &'a Connection,
        ids: &'a [i64],
    ) -> Result<impl FnMut(usize, &mut Vec<f32>) -> bool + 'a> {
        let h = self
            .host
            .as_ref()
            .expect("codes are read over a host column");
        let mut st = conn.prepare(&format!(
            "SELECT {} FROM {} WHERE {} = ?1",
            h.col, h.table, h.id
        ))?;
        let mut cache_base = cache_used(conn);
        let mut count = 0usize;
        Ok(move |at: usize, out: &mut Vec<f32>| {
            if count.is_multiple_of(SCAN_CHECK_ROWS) {
                scan_step(conn, &mut cache_base);
            }
            count += 1;
            let Some(&id) = ids.get(at) else {
                return false;
            };
            if !matches!(
                read_vector_into(&mut st, id, out, self.dim, self.host_precision()),
                Ok(Some(true))
            ) {
                return false;
            }
            normalize(&self.kernel, self.metric, out);
            graph_form_in_place(self.metric, out);
            true
        })
    }

    /// an empty `HalfRows` for `n` rows of codes, with room made at once
    fn code_rows(&self, n: usize) -> Result<HalfRows> {
        let mut h = HalfRows {
            half: Vec::new(),
            codes: Vec::new(),
            base: Vec::with_capacity(n),
            delta: Vec::with_capacity(n),
            norm: Vec::with_capacity(n),
            means: Vec::new(),
        };
        h.codes.try_reserve_exact(n * self.dim).map_err(|_| {
            Error::Argument(format!(
                "{n} rows of {} values do not fit in memory",
                self.dim
            ))
        })?;
        Ok(h)
    }

    /// Makes the tables of a new index, in one savepoint, and refuses a name that has an index already.
    pub fn create(
        conn: &Connection,
        name: &str,
        dim: usize,
        metric: Metric,
        cfg: Config,
    ) -> Result<SqliteIndex> {
        cfg.validate()?;
        // a new index: an open `graph.sq8Centered` is decided here and stored in the fingerprint, which `open` reads it back from
        let mut cfg = cfg;
        cfg.graph.sq8_centered = Some(cfg.graph.decide_centered(metric, None));
        let fingerprint = cfg.fingerprint(dim, metric)?;
        // the same bounds as the flat index, so a dimension that the file format cannot hold is refused here and not at the first seal
        FlatIndex::new(dim, metric)?;
        let mut ix = SqliteIndex::handle(name, dim, metric, cfg, None)?;
        let vec_seg_index = format!("\"main\".\"{name}_tv_vec_seg\"");
        let ref_index = format!("\"main\".\"{name}_tv_ref_chunk\"");
        ix.instance = atomically(conn, || {
            conn.execute_batch(&format!(
                "CREATE TABLE {m} (k INTEGER PRIMARY KEY CHECK (k = 1), fingerprint TEXT NOT NULL, dim INTEGER NOT NULL, metric INTEGER NOT NULL,
                    version INTEGER NOT NULL, next_seg INTEGER NOT NULL, host_table TEXT, host_col TEXT, host_id TEXT, watermark INTEGER NOT NULL,
                    instance INTEGER NOT NULL, host_prec TEXT, stamp INTEGER NOT NULL, next_chunk INTEGER NOT NULL);
                 CREATE TABLE {s} (id INTEGER PRIMARY KEY, uid INTEGER NOT NULL, n INTEGER NOT NULL);
                 CREATE TABLE {i} (seg INTEGER NOT NULL, part INTEGER NOT NULL, bytes BLOB NOT NULL, PRIMARY KEY (seg, part));
                 CREATE TABLE {d} (seg INTEGER NOT NULL, id INTEGER NOT NULL, ver INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (seg, id)) WITHOUT ROWID;
                 CREATE TABLE {v} (id INTEGER PRIMARY KEY, v BLOB NOT NULL, seg INTEGER NOT NULL, ver INTEGER NOT NULL);
                 CREATE INDEX {vi} ON {vl} (seg, id, ver);
                 CREATE TABLE {l} (seq INTEGER PRIMARY KEY, id INTEGER NOT NULL, token INTEGER NOT NULL);
                 CREATE TABLE {r} (seg INTEGER NOT NULL, k INTEGER NOT NULL, chunk INTEGER NOT NULL, PRIMARY KEY (seg, k)) WITHOUT ROWID;
                 CREATE INDEX {ri} ON {rl} (chunk);
                 CREATE TABLE {c} (id INTEGER NOT NULL, part INTEGER NOT NULL, uid INTEGER NOT NULL, bytes BLOB NOT NULL, UNIQUE (id, part));",
                m = ix.t_manifest,
                s = ix.t_seg,
                i = ix.t_img,
                d = ix.t_del,
                v = ix.t_vec,
                vl = local(&ix.t_vec),
                vi = vec_seg_index,
                l = ix.t_log,
                r = ix.t_ref,
                rl = local(&ix.t_ref),
                ri = ref_index,
                c = ix.t_chunk,
            ))?;
            conn.execute(
                &format!(
                    "INSERT INTO {} VALUES (1, ?1, ?2, ?3, 0, 1, NULL, NULL, NULL, 0, random(), NULL, random(), 1)",
                    ix.t_manifest
                ),
                params![fingerprint.text, dim as i64, metric_code(metric)],
            )?;
            // the instance is read where it was written, in the creating transaction: a drop and create by another connection after the
            // release cannot give this handle the instance of an index that it did not make
            ix.instance_in(conn)
        })?;
        Ok(ix)
    }

    /// Makes an index over a column of the host (issue #577, store-once): `table.column` holds each vector as a BLOB of little-endian fp32,
    /// the id of a row is its `INTEGER PRIMARY KEY` (a table of the `main` schema; no other UNIQUE constraint, because `INSERT OR REPLACE` removes a
    /// row that conflicts on one without running the delete trigger when recursive triggers are off). The index keeps no vector of its own: a segment holds graph links and SQ8 codes, and a search
    /// rescores from the host column. It needs `graph.sq8` (the walk runs on the codes) and not `graph.fp16`. The host table gets three
    /// triggers that note its updates and deletes (see the module comment), so rows may be written to it with plain SQL, and
    /// [`SqliteIndex::add`] and [`SqliteIndex::delete`] are refused. Rows already in the table are the tail.
    ///
    /// With `graph.sq8Only` (#562, #597) a segment keeps its codes and no vector reference at all, and a search scores a sealed row on its
    /// codes alone: it reads the host column only for the tail (the rows above the watermark and the changed ones), and not at all when
    /// the tail is empty. Seals and merges still read the host column to build codes.
    pub fn create_over(
        conn: &Connection,
        name: &str,
        table: &str,
        column: &str,
        dim: usize,
        metric: Metric,
        cfg: Config,
    ) -> Result<SqliteIndex> {
        SqliteIndex::create_over_as(
            conn,
            name,
            table,
            column,
            HostPrecision::F32,
            dim,
            metric,
            cfg,
        )
    }

    /// `create_over` for a host column that holds each vector as `precision` says: [`HostPrecision::F32`] is `create_over`, and
    /// [`HostPrecision::F16`] a BLOB of `2 * dim` bytes of little-endian fp16 ([`encode_fp16`] makes one). The precision is stored in the
    /// manifest, `open` reads it, and [`SqliteIndex::open_as`] refuses an index of another precision. It is a property of the host's bytes
    /// and not of the graph, so it is not in the fingerprint and no `Config` key names it. A blob of another length than the precision
    /// gives is refused as before. The values are widened to fp32 exactly, so every score is that of the same values held as fp32.
    #[allow(clippy::too_many_arguments)]
    pub fn create_over_as(
        conn: &Connection,
        name: &str,
        table: &str,
        column: &str,
        precision: HostPrecision,
        dim: usize,
        metric: Metric,
        cfg: Config,
    ) -> Result<SqliteIndex> {
        if !cfg.graph.sq8 || cfg.graph.fp16 {
            return Err(Error::Argument(
                "an index over a host column walks on SQ8 codes: set graph.sq8 and not graph.fp16"
                    .into(),
            )
            .into());
        }
        if cfg.graph.rabitq_bits != 0 {
            return Err(Error::Argument(
                "graph.codes rabitq keeps the vectors in the segment, and an index over a host column keeps none: use graph.sq8".into(),
            )
            .into());
        }
        let [quoted_table, quoted_column] = [table, column].map(table_names_one);
        let (quoted_table, quoted_column) = (quoted_table?, quoted_column?);
        let [t_manifest, ..] = table_names(name)?;
        atomically(conn, || {
            // a trigger name is global to the schema: a taken one is the host's, and neither created over nor dropped later
            for suffix in TRIGGER_SUFFIXES {
                let trigger = format!("{name}_tv_{suffix}");
                if let Some((on, _)) = trigger_row(conn, &trigger)? {
                    return Err(Error::Argument(format!(
                        "the trigger `{trigger}` already exists on `{on}` and this index would need that name for its own trigger on `{table}`: drop that trigger or give the index another name"
                    ))
                    .into());
                }
            }
            let ix = SqliteIndex::create(conn, name, dim, metric, cfg)?;
            let ix = SqliteIndex { host: None, ..ix };
            // the vector table of own-vector mode is not used here
            conn.execute_batch(&format!("DROP TABLE {}", ix.t_vec))?;
            // the schema is read, not guessed from a statement: a double-quoted name that does not exist is a string on a SQLite that
            // allows that, and passes a prepare
            let (mut has_column, mut keys, mut alias, mut key) = (false, 0, false, String::new());
            {
                let mut st =
                    conn.prepare("SELECT name, type, pk FROM pragma_table_info(?1, 'main')")?;
                let mut it = st.query([table])?;
                while let Some(r) = it.next()? {
                    let (n, ty, pk): (String, String, i64) = (r.get(0)?, r.get(1)?, r.get(2)?);
                    has_column |= n.eq_ignore_ascii_case(column);
                    if pk > 0 {
                        keys += 1;
                        alias = ty.eq_ignore_ascii_case("INTEGER");
                        key = n;
                    }
                }
            }
            if !has_column {
                return Err(Error::Argument(format!(
                    "the host table `main.{table}` does not exist or has no column `{column}`"
                ))
                .into());
            }
            // a row id that is not an `INTEGER PRIMARY KEY` is renumbered by VACUUM, and the index would silently lose its rows; the key
            // column is used by name, since a column of the table may be called `rowid`
            if keys != 1 || !alias {
                return Err(Error::Argument(format!(
                    "the host table `{table}` needs an INTEGER PRIMARY KEY (the row id must be stable): declare `id INTEGER PRIMARY KEY`"
                ))
                .into());
            }
            // a key that is backed by an index of its own (`INTEGER PRIMARY KEY DESC`, WITHOUT ROWID) is not an alias of the rowid: a row
            // inserted with no id would get a NULL key
            let keyed_by_index: i64 = conn.query_row(
                "SELECT count(*) FROM pragma_index_list(?1, 'main') WHERE origin = 'pk'",
                [table],
                |r| r.get(0),
            )?;
            if keyed_by_index > 0 {
                return Err(Error::Argument(format!(
                    "the host table `{table}` has a primary key that is not an alias of the rowid (DESC, or WITHOUT ROWID): declare `id INTEGER PRIMARY KEY` in a rowid table"
                ))
                .into());
            }
            let other_unique: i64 = conn.query_row(
                "SELECT count(*) FROM pragma_index_list(?1, 'main') WHERE \"unique\" = 1 AND origin <> 'pk'",
                [table],
                |r| r.get(0),
            )?;
            if other_unique > 0 {
                return Err(Error::Argument(format!(
                    "the host table `{table}` has a UNIQUE constraint besides its primary key: INSERT OR REPLACE could remove a row through it without the delete trigger; drop the constraint or index the table through a view-free copy"
                ))
                .into());
            }
            let quoted_key = table_names_one(&key)?;
            let ix = SqliteIndex {
                host: Some(Host {
                    table: format!("\"main\".{quoted_table}"),
                    col: quoted_column.clone(),
                    id: quoted_key.clone(),
                    prec: precision,
                }),
                ..ix
            };
            conn.execute(
                &format!(
                    "UPDATE {t_manifest} SET host_table = ?1, host_col = ?2, host_id = ?3, watermark = ?4, host_prec = ?5 WHERE k = 1"
                ),
                // no segment yet: every host row is above the watermark, whatever its id
                params![table, column, key, i64::MIN, precision.stored()],
            )?;
            // a row with the lowest possible id is not above the initial watermark: it gets a mark, which puts it in the tail
            conn.execute(
                &format!(
                    "INSERT INTO {} (seg, id, ver) SELECT 0, {quoted_key}, random() FROM \"main\".{quoted_table} WHERE {quoted_key} = ?1",
                    ix.t_del
                ),
                [i64::MIN],
            )?;
            // every row that the table already has is a tail row, and the log names every tail row; a row that reads as NULL too, because the
            // read can be a masked one
            conn.execute(
                &format!(
                    "INSERT INTO {} (id, token) SELECT {quoted_key}, random() FROM \"main\".{quoted_table} ORDER BY {quoted_key}",
                    ix.t_log
                ),
                [],
            )?;
            // the host rows with no vector are noted with `seg = -1`, so that the tail probe of a search can leave them out without naming the column
            conn.execute(
                &format!(
                    "INSERT INTO {} (seg, id) SELECT -1, {quoted_key} FROM \"main\".{quoted_table} WHERE {quoted_column} IS NULL",
                    ix.t_del
                ),
                [],
            )?;
            for suffix in TRIGGER_SUFFIXES {
                let sql = trigger_sql(name, suffix, table, column, &key)?;
                // the stored text drops the schema: the same text is what `drop_index` compares with
                conn.execute_batch(&sql.replacen(
                    "CREATE TRIGGER ",
                    "CREATE TRIGGER \"main\".",
                    1,
                ))?;
            }
            Ok(ix)
        })
    }

    /// Opens an index that exists. `cfg` must describe the same graph as the one that made it (`Error::Mismatch` otherwise), as `open` of the
    /// directory layout does.
    pub fn open(conn: &Connection, name: &str, cfg: Config) -> Result<SqliteIndex> {
        SqliteIndex::open_observed(conn, name, cfg, &|| {})
    }

    /// `open`, and `Error::Mismatch` when the index over a host column holds another [`HostPrecision`] than `precision` (an own-vector
    /// index is `F32`). A host that knows what its column holds uses this, so that a wrong guess fails here and not in a search.
    pub fn open_as(
        conn: &Connection,
        name: &str,
        cfg: Config,
        precision: HostPrecision,
    ) -> Result<SqliteIndex> {
        let ix = SqliteIndex::open(conn, name, cfg)?;
        if ix.host_precision() != precision {
            return Err(Error::Mismatch(format!(
                "the index `{name}` reads its host column as {:?}, not {precision:?}",
                ix.host_precision()
            ))
            .into());
        }
        Ok(ix)
    }

    /// how the host column of this index holds a vector (`F32` for an own-vector index)
    pub fn host_precision(&self) -> HostPrecision {
        self.host.as_ref().map_or(HostPrecision::F32, |h| h.prec)
    }

    /// `open`, calling `between` after the definition is read, for a test that changes the index there: the definition and the instance
    /// come from one snapshot, so the handle has the dimension and the instance of the same index.
    #[doc(hidden)]
    pub fn open_observed(
        conn: &Connection,
        name: &str,
        cfg: Config,
        between: &dyn Fn(),
    ) -> Result<SqliteIndex> {
        reading(conn, || SqliteIndex::open_in(conn, name, cfg, between))
    }

    fn open_in(
        conn: &Connection,
        name: &str,
        cfg: Config,
        between: &dyn Fn(),
    ) -> Result<SqliteIndex> {
        cfg.validate()?;
        let [t_manifest, ..] = table_names(name)?;
        // an index made before the host-column mode has a manifest without these columns: no migration, a clear error instead
        let columns: HashSet<String> = {
            let mut st = conn.prepare("SELECT name FROM pragma_table_info(?1, 'main')")?;
            st.query_map([format!("{name}_tv_manifest")], |r| r.get(0))?
                .collect::<std::result::Result<_, _>>()?
        };
        if !columns.is_empty()
            && !["host_table", "host_col", "host_id", "watermark", "instance"]
                .iter()
                .all(|c| columns.contains(*c))
        {
            return Err(Error::Mismatch(format!(
                "the index `{name}` was made by an older layout of the tables: drop it with SqliteIndex::drop_index and create it again. Before that, export the rows of `{name}_tv_vec` (id, v) or make sure the vectors can be replayed from their source: drop_index deletes that table, and with it the only copy of the vectors that the old index holds"
            ))
            .into());
        }
        // a database made before the change log: its triggers write none, so a search would miss changes. Nothing is migrated
        let logged: bool = conn.query_row(
            "SELECT count(*) > 0 FROM pragma_table_info(?1, 'main')",
            [format!("{name}_tv_log")],
            |r| r.get(0),
        )?;
        if !columns.is_empty() && !logged {
            return Err(Error::Mismatch(format!(
                "the index `{name}` was made by an older layout of the tables, without the change log `{name}_tv_log`: make the database again, or drop the index with SqliteIndex::drop_index and create it again. Over a host column first drop its triggers `{name}_tv_ins`, `{name}_tv_upd`, `{name}_tv_del`, and `{name}_tv_nul` by hand: drop_index drops only the triggers that this build makes. An index over its own vectors keeps them in `{name}_tv_vec` (id, v): export them first, drop_index deletes that table"
            ))
            .into());
        }
        // a database made before the chunk tables: its images hold the codes, and it has no `next_chunk`. Nothing is migrated
        if !columns.is_empty() && !columns.contains("next_chunk") {
            return Err(Error::Mismatch(format!(
                "the index `{name}` was made by an older layout of the tables, without the chunk tables `{name}_tv_ref` and `{name}_tv_chunk`: drop it with SqliteIndex::drop_index and create it again. An index over its own vectors keeps them in `{name}_tv_vec` (id, v): export them first, drop_index deletes that table"
            ))
            .into());
        }
        // the instance is what a later merge compares: a masked read would fail with a type error that does not say why
        require_readable(
            conn,
            &t_manifest,
            "instance",
            "an index that cannot read its instance cannot be opened (a search-only connection needs it as well)",
        )?;
        // a manifest made before the host precision has no such column: its host column is fp32
        let prec_column = if columns.contains("host_prec") {
            "host_prec"
        } else {
            "NULL"
        };
        let row = conn
            .query_row(
                &format!(
                    "SELECT fingerprint, dim, metric, host_table, host_col, host_id, instance, {prec_column} FROM {t_manifest} WHERE k = 1"
                ),
                [],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, Option<String>>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, Option<String>>(7)?,
                    ))
                },
            )
            .optional()?;
        between();
        let Some((stored, dim, code, host_table, host_col, host_id, instance, host_prec)) = row
        else {
            return Err(Error::Argument(format!("the index `{name}` has no manifest row")).into());
        };
        let metric = metric_of(code)?;
        let dim = usize::try_from(dim)
            .map_err(|_| Error::corrupt("MANIFEST", "the dimension is negative"))?;
        // an open `graph.sq8Centered` is what the index was made with, which its fingerprint says (issue #779)
        let held = stored.split(';').any(|p| p == "graph.sq8Centered=true");
        let mut cfg = cfg;
        cfg.graph.sq8_centered = Some(cfg.graph.decide_centered(metric, Some(held)));
        let wanted = cfg.fingerprint(dim, metric)?;
        if wanted.text != stored.strip_suffix(DELTAS_MARK).unwrap_or(&stored) {
            return Err(Error::Mismatch(format!(
                "the index `{name}` was made with `{stored}`, not `{}`",
                wanted.text
            ))
            .into());
        }
        let host = match (host_table, host_col, host_id) {
            (Some(t), Some(c), Some(k)) => Some(Host {
                table: format!("\"main\".{}", table_names_one(&t)?),
                col: table_names_one(&c)?,
                id: table_names_one(&k)?,
                prec: HostPrecision::of_stored(host_prec.as_deref())?,
            }),
            _ => None,
        };
        let mut ix = SqliteIndex::handle(name, dim, metric, cfg, host)?;
        ix.instance = instance;
        Ok(ix)
    }

    /// Drops the tables of an index, in one savepoint.
    pub fn drop_index(conn: &Connection, name: &str) -> Result<()> {
        let tables = table_names(name)?;
        atomically(conn, || {
            // only the triggers that this index made: the manifest names the host table, column and key (an own-vector index has none), and a
            // trigger is ours when its stored SQL equals the text that `create_over` generates for them. SQLite compares names without
            // case, so the index is found under any spelling and its name is read back as it was made.
            let stored: Option<String> = conn
                .query_row(
                    "SELECT name FROM main.sqlite_master WHERE type = 'table' AND name = ?1 COLLATE NOCASE",
                    [format!("{name}_tv_manifest")],
                    |r| r.get(0),
                )
                .optional()?;
            let made_as = stored
                .as_deref()
                .and_then(|n| n.strip_suffix("_tv_manifest"))
                .unwrap_or(name)
                .to_string();
            // the mode comes from the manifest (it names the host table of a host-column index, and holds NULL for an own-vector one); the
            // layout must agree with it, and a NULL field that an authorizer masks would look like an own-vector index, so the layout is
            // checked either way: an own-vector index has a `_tv_vec` table and no trigger of ours
            let mut ours = Vec::new();
            if stored.is_some() {
                let has_vec: bool = conn.query_row(
                    "SELECT count(*) > 0 FROM main.sqlite_master WHERE type = 'table' AND name = ?1 COLLATE NOCASE",
                    [format!("{made_as}_tv_vec")],
                    |r| r.get(0),
                )?;
                let conflict = |what: &str| -> Result<()> {
                    Err(Error::Argument(format!(
                        "the index `{made_as}` is not in the state its manifest describes ({what}; or an SQLite authorizer masks the manifest fields): nothing was dropped; drop the stray table or trigger by hand, or run `drop_index` on a connection that may read `{made_as}_tv_manifest`, then drop the index again"
                    ))
                    .into())
                };
                // the column names tell the layout before host columns (none of the three) from the current one; a masked name reads as NULL
                // (or the rows are gone), and a current manifest would read as the old layout, so the names must all be readable
                let names: Vec<Option<String>> = conn
                    .prepare("SELECT name FROM pragma_table_info(?1, 'main')")?
                    .query_map([format!("{made_as}_tv_manifest")], |r| r.get(0))?
                    .collect::<std::result::Result<_, _>>()?;
                if names.is_empty() || names.iter().any(Option::is_none) {
                    conflict("the column names of the manifest cannot be read")?;
                }
                // a manifest of the layout before host columns has no such columns: it is an own-vector index
                let has_host_columns = names
                    .iter()
                    .flatten()
                    .filter(|n| ["host_table", "host_col", "host_id"].contains(&n.as_str()))
                    .count()
                    == 3;
                let (t, c, k): (Option<String>, Option<String>, Option<String>) =
                    if has_host_columns {
                        conn.query_row(
                            &format!(
                                "SELECT host_table, host_col, host_id FROM {} WHERE k = 1",
                                tables[0]
                            ),
                            [],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                        )?
                    } else {
                        (None, None, None)
                    };
                let host = match (t, c, k) {
                    (Some(t), Some(c), Some(k)) => {
                        if has_vec {
                            conflict("a host-column index with a `_tv_vec` table")?;
                        }
                        Some((t, c, k))
                    }
                    (None, None, None) => {
                        if !has_vec {
                            conflict("an own-vector index with no `_tv_vec` table")?;
                        }
                        // triggers of ours cannot belong to an own-vector index
                        for suffix in TRIGGER_SUFFIXES {
                            let trigger = format!("{made_as}_tv_{suffix}");
                            match trigger_row(conn, &trigger)? {
                                Some((_, Some(sql)))
                                    if sql.contains(&format!("INTO \"{made_as}_tv_del\"")) =>
                                {
                                    conflict(&format!(
                                        "an own-vector index with the trigger `{trigger}` that writes its `_tv_del` table"
                                    ))?;
                                }
                                Some((_, None)) => conflict(&format!(
                                    "an own-vector index with the trigger `{trigger}` whose SQL cannot be read"
                                ))?,
                                _ => {}
                            }
                        }
                        None
                    }
                    _ => {
                        conflict("some of the host table, column and key are missing")?;
                        None
                    }
                };
                if let Some((t, c, k)) = host {
                    for suffix in TRIGGER_SUFFIXES {
                        let trigger = format!("{made_as}_tv_{suffix}");
                        let want = trigger_sql(&made_as, suffix, &t, &c, &k)?;
                        match trigger_row(conn, &trigger)? {
                            None => {}
                            Some((_, Some(sql))) if sql == want => ours.push(trigger),
                            Some((on, sql)) => {
                                let why = if sql.is_some() {
                                    "is not the text this index created (a renamed table or column, or another trigger)"
                                } else {
                                    "has SQL that this connection cannot read (an authorizer masks `sqlite_master.sql`)"
                                };
                                return Err(Error::Argument(format!(
                                "trigger `{trigger}` on `{on}` {why}: nothing was dropped; drop that trigger by hand, then drop the index again"
                            ))
                            .into());
                            }
                        }
                    }
                }
            }
            for trigger in &ours {
                conn.execute_batch(&format!("DROP TRIGGER IF EXISTS \"main\".\"{trigger}\""))?;
            }
            // never report a drop while one of our triggers is left to write into a table that is gone
            for trigger in &ours {
                if trigger_row(conn, trigger)?.is_some() {
                    return Err(Error::Argument(format!(
                        "the trigger `{trigger}` of the index is still there after its drop: nothing was dropped; drop it by hand and call `drop_index` again"
                    ))
                    .into());
                }
            }
            for table in ["base", "delta"] {
                conn.execute_batch(&format!(
                    "DROP TABLE IF EXISTS \"main\".\"{name}_tv_{table}\""
                ))?;
            }
            for t in tables.iter().rev() {
                conn.execute_batch(&format!("DROP TABLE IF EXISTS {t}"))?;
            }
            Ok(())
        })
    }

    pub fn dim(&self) -> usize {
        self.dim
    }

    pub fn metric(&self) -> Metric {
        self.metric
    }

    /// The parameters of a search that names no effort: `k`, the beam `graph.efSearch` of the segments that walk on fp32, and
    /// `compactEfSearch` for the segments that walk on SQ8 codes and for the rows that are rescored in fp32 (the same as
    /// `TieredIndex::default_params`). The configuration is the one that this handle was made or opened with.
    pub fn default_params(&self, k: usize) -> SearchParams<'static> {
        SearchParams::new(k, self.cfg.graph.ef_search as usize)
            .compact_floor(self.cfg.compact_ef_search as usize)
    }

    /// the live vectors, the rows of the open transaction included
    pub fn len(&self, conn: &Connection) -> Result<usize> {
        let sql = match &self.host {
            Some(Host {
                table: t, col: c, ..
            }) => {
                format!("SELECT count(*) FROM {t} WHERE {c} IS NOT NULL")
            }
            None => format!("SELECT count(*) FROM {}", self.t_vec),
        };
        let n: i64 = conn.query_row(&sql, [], |r| r.get(0))?;
        Ok(n as usize)
    }

    pub fn is_empty(&self, conn: &Connection) -> Result<bool> {
        Ok(self.len(conn)? == 0)
    }

    /// the live vectors that no segment holds yet
    pub fn tail_rows(&self, conn: &Connection) -> Result<usize> {
        let n: i64 = conn.query_row(
            &format!("SELECT count(*) {}", self.tail_part().2),
            [],
            |r| r.get(0),
        )?;
        Ok(n as usize)
    }

    /// Whether the tail holds at least `limit` rows, for a caller that asks again and again. The change log names every row of the tail, so
    /// fewer ids in it than `limit` answer no from a few pages; only above that are the rows themselves looked at, `limit` of them at most.
    /// [`SqliteIndex::tail_rows`] reads every row of the tail, which before the first seal is the whole table.
    pub fn tail_reaches(&self, conn: &Connection, limit: usize) -> Result<bool> {
        if limit == 0 {
            return Ok(true);
        }
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let logged = conn
            .prepare_cached(&format!(
                "SELECT count(*), count(id) FROM (SELECT DISTINCT id FROM {} LIMIT ?1)",
                self.t_log
            ))
            .and_then(|mut st| {
                st.query_row([limit], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
            });
        match logged {
            // a masked id reads as NULL: the log then says nothing
            Ok((all, named)) if all == named && all < limit => return Ok(false),
            Ok(_) => {}
            Err(rusqlite::Error::SqliteFailure(e, _))
                if e.code == rusqlite::ErrorCode::AuthorizationForStatementDenied => {}
            Err(e) => return Err(e.into()),
        }
        let n: i64 = conn
            .prepare_cached(&format!(
                "SELECT count(*) FROM (SELECT 1 {} LIMIT ?1)",
                self.tail_part().2
            ))?
            .query_row([limit], |r| r.get(0))?;
        Ok(n >= limit)
    }

    /// The tail as a query part: the expressions of the id and of the vector, and the FROM and WHERE that select the rows. Own-vector mode:
    /// the rows of the vector table with `seg = 0`. Host-column mode: the host rows above the watermark, and the host rows marked in
    /// `<name>_tv_del` with `seg = 0` (changed since the segments were built), that have a vector.
    fn tail_part(&self) -> (String, String, String) {
        match &self.host {
            Some(Host {
                table: t,
                col: c,
                id: k,
                ..
            }) => (
                k.clone(),
                c.clone(),
                format!(
                    "FROM {t} WHERE {c} IS NOT NULL AND ({k} > (SELECT watermark FROM {m} WHERE k = 1)
                       OR {k} IN (SELECT id FROM {d} WHERE seg = 0))",
                    m = self.t_manifest,
                    d = self.t_del
                ),
            ),
            None => (
                "id".to_string(),
                "v".to_string(),
                format!("FROM {} WHERE seg = 0", self.t_vec),
            ),
        }
    }

    /// per segment, oldest first, its rows and the effort that its build measured (0 for none): a test hook
    #[doc(hidden)]
    pub fn segments_measured(&self, conn: &Connection) -> Result<Vec<(usize, u32)>> {
        let mut segments = self.segments(conn, &mut || false)?.unwrap_or_default();
        segments.sort_by_key(|s| s.0);
        Ok(segments
            .iter()
            .map(|(_, s)| (s.info().n, s.info().measured_effort))
            .collect())
    }

    pub fn segment_count(&self, conn: &Connection) -> Result<usize> {
        let n: i64 = conn.query_row(&format!("SELECT count(*) FROM {}", self.t_seg), [], |r| {
            r.get(0)
        })?;
        Ok(n as usize)
    }

    /// Adds a vector, or replaces the one of this id. Part of the connection's transaction, if it has one.
    pub fn add(&self, conn: &Connection, id: i64, v: &[f32]) -> Result<()> {
        self.own_vectors("add")?;
        if v.len() != self.dim {
            return Err(Error::Argument(format!("dim {} != {}", v.len(), self.dim)).into());
        }
        if v.iter().any(|x| !x.is_finite()) {
            return Err(Error::Argument("a vector holds a NaN or an infinity".into()).into());
        }
        atomically(conn, || {
            self.check_instance(conn)?;
            let old: Option<i64> = conn
                .query_row(
                    &format!("SELECT seg FROM {} WHERE id = ?1", self.t_vec),
                    [id],
                    |r| r.get(0),
                )
                .optional()?;
            self.log_change(conn, id)?;
            conn.execute(
                &format!(
                    "INSERT INTO {} (id, v, seg, ver) VALUES (?1, ?2, 0, random())
                     ON CONFLICT (id) DO UPDATE SET v = excluded.v, seg = 0, ver = excluded.ver",
                    self.t_vec
                ),
                params![id, vector_bytes(v)],
            )?;
            if let Some(seg) = old.filter(|&s| s > 0) {
                self.hide(conn, seg, id)?;
            }
            Ok(())
        })
    }

    /// Deletes the vector of an id; false when there was none.
    pub fn delete(&self, conn: &Connection, id: i64) -> Result<bool> {
        self.own_vectors("delete")?;
        atomically(conn, || {
            self.check_instance(conn)?;
            let old: Option<i64> = conn
                .query_row(
                    &format!("DELETE FROM {} WHERE id = ?1 RETURNING seg", self.t_vec),
                    [id],
                    |r| r.get(0),
                )
                .optional()?;
            match old {
                None => Ok(false),
                Some(seg) => {
                    if seg > 0 {
                        self.hide(conn, seg, id)?;
                    }
                    self.log_change(conn, id)?;
                    Ok(true)
                }
            }
        })
    }

    /// Appends a change of row `id` to the change log, in the caller's transaction (see `Tag`). EVERY path that changes a row of the tail
    /// or hides one must call this (or be a trigger that does), and every publish of segments must set `stamp = random()` in its manifest update, or a
    /// search takes a stale kept snapshot. `rust/tests/sqlite_search_cache.rs` runs every public write entry against a cold handle.
    fn log_change(&self, conn: &Connection, id: i64) -> Result<()> {
        // the log has a rowid, and the host's `last_insert_rowid` is not ours to move
        let host_rowid = conn.last_insert_rowid();
        let written = conn
            .prepare_cached(&format!(
                "INSERT INTO {} (id, token) VALUES (?1, random())",
                self.t_log
            ))?
            .execute([id])?;
        // SAFETY: the handle is open and owned by `conn` for the whole call
        unsafe { rusqlite::ffi::sqlite3_set_last_insert_rowid(conn.handle(), host_rowid) };
        // a host trigger can turn the insert into a no-op: a kept tail would then keep the old row
        if written != 1 {
            return Err(Error::Argument(format!(
                "the change of id {id} was not logged (a trigger of the host on `{}` ignored it): the change is refused",
                self.t_log
            ))
            .into());
        }
        Ok(())
    }

    /// the vectors of an index over a host column are written to the host table, not through the index
    fn own_vectors(&self, call: &str) -> Result<()> {
        match &self.host {
            Some(Host { table: t, .. }) => Err(Error::Argument(format!(
                "`{call}` is not available: this index reads the vectors of the host table {t}, write to the table"
            ))
            .into()),
            None => Ok(()),
        }
    }

    fn hide(&self, conn: &Connection, seg: i64, id: i64) -> Result<()> {
        conn.prepare_cached(&format!(
            "INSERT OR IGNORE INTO {} (seg, id) VALUES (?1, ?2)",
            self.t_del
        ))?
        .execute([seg, id])?;
        // a host trigger can turn the insert into a no-op (`RAISE(IGNORE)`): the mark is read back, and a copy that stays visible is an
        // error, so the savepoint of the call rolls back
        let present: bool = conn
            .prepare_cached(&format!(
                "SELECT EXISTS (SELECT 1 FROM {} WHERE seg = ?1 AND id = ?2)",
                self.t_del
            ))?
            .query_row([seg, id], |r| r.get(0))?;
        if !present {
            return Err(Error::Argument(format!(
                "the mark that hides id {id} in segment {seg} was not stored (a trigger of the host on `{}` ignored it): the change is refused",
                self.t_del
            ))
            .into());
        }
        Ok(())
    }

    /// the `(version, instance)` of the manifest
    fn manifest_version(&self, conn: &Connection) -> Result<(i64, i64)> {
        Ok(conn.query_row(
            &format!(
                "SELECT version, instance FROM {} WHERE k = 1",
                self.t_manifest
            ),
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    /// Builds one segment from the tail that the connection's snapshot holds, and writes nothing. It needs no write lock and may run on
    /// its own connection while others write. `None` when the tail is empty. In host-column mode the rows are read from the host table and
    /// the segment keeps their codes and links only.
    pub fn prepare_seal(&self, conn: &Connection) -> Result<Option<SealPlan>> {
        self.prepare_seal_observed(conn, &|| {})
    }

    /// `prepare_seal`, calling `during_build` from inside the graph build, for a test that checks what the build holds (no read lock).
    #[doc(hidden)]
    pub fn prepare_seal_observed(
        &self,
        conn: &Connection,
        during_build: &(dyn Fn() + Sync),
    ) -> Result<Option<SealPlan>> {
        // the snapshot is read and released first: the graph is built with no read lock held, so a writer is not kept waiting (rollback-journal
        // mode); the publish check refuses a plan that a later write made stale
        self.check_stop("start")?;
        // declared first, so that it runs after everything that the build holds is dropped
        let mut give_back = GiveBack(true);
        let cache_before = cache_used(conn);
        let (base, read) = reading(conn, || {
            self.check_instance(conn)?;
            // a tail that is larger than the segment is built into one of its own: linking it row by row would cost a build of more than
            // twice its rows, and its delta, more bytes than the image, would be one long write
            let tail = self.tail_rows(conn)?;
            let base = self
                .growth_base(conn)?
                .filter(|b| tail <= b.segment.info().n);
            // a growth takes the rows as floats: they are the tail, which is small
            let read = self.read_tail(conn, base.is_some())?;
            Ok((base, read))
        })?;
        // as in a merge: the page cache is not left to hold a second copy of the rows beside the build (issue #734)
        let scanned = read.as_ref().map_or(0, |t| t.rows.len() * self.dim * 4);
        release_after_scan(conn, cache_before, scanned);
        let Some(Tail {
            version,
            instance,
            watermark,
            rows,
            hashes,
            stored,
            codes,
        }) = read
        else {
            give_back.0 = false;
            return Ok(None);
        };
        let new_watermark = rows
            .iter()
            .map(|r| r.0)
            .filter(|&id| id > watermark)
            .max()
            .unwrap_or(watermark);
        let plan = |segment, growth| SealPlan {
            source: self.t_vec.clone(),
            instance,
            version,
            rows: rows.clone(),
            hashes: hashes.clone(),
            watermark,
            new_watermark,
            segment,
            staged: None,
            growth,
        };
        if let Some(base) = base
            && codes.is_none()
            && base.segment.info().n + rows.len() <= self.row_cap()
        {
            let (segment, growth) = self.plan_growth(base, &rows, &stored, during_build)?;
            crate::trim::give_back_freed();
            return Ok(Some(plan(segment, Some(growth))));
        }
        let graph = self.cfg.graph;
        let mut builder =
            GraphBuilder::new(self.dim, self.metric, self.kernel, &self.build_graph())?;
        let ids: Vec<i64> = rows.iter().map(|r| r.0).collect();
        // as the seal of a tier does (`seal_now` passes false): the build normalizes a stored row once more, so the graph is the one that
        // the in-memory tier builds from the same rows. The builder takes the array of the rows and keeps it: the rows are held once
        let tick = |_: &Pace, _: usize| {
            during_build();
            self.build_tick()
        };
        self.check_stop("build")?;
        let threads = self.cfg.build_threads as usize;
        let on_codes = codes.is_some();
        stoppable(match codes {
            Some(h) => {
                builder.set_mean(h.means);
                builder.add_many_codes(
                    &ids,
                    h.codes,
                    h.base,
                    h.delta,
                    h.norm,
                    threads,
                    &mut Pace::new(),
                    &tick,
                )
            }
            None => builder.add_many_owned(&ids, stored, threads, &mut Pace::new(), &tick),
        })?;
        self.check_stop("build")?;
        let stop = self.latched("effort");
        let vers: Vec<i64> = rows.iter().map(|r| r.1).collect();
        // the builder keeps the rows in the order in which they were added, which is the order of `rows`
        let segment = if on_codes && self.external() {
            // the exact scoring of the effort measurement reads the rows again here, after the read transaction (issue #747)
            let mut reread = self.reread(conn, &ids)?;
            stoppable(measured_segment_on_codes(
                self.finish(builder)?,
                self.dim,
                self.metric,
                graph,
                &vers,
                self.order,
                threads,
                Some(&mut reread),
                // a seal has no inputs to take an effort from
                0,
                None,
                &stop,
            ))?
        } else {
            stoppable(measured_segment(
                self.finish(builder)?,
                self.dim,
                self.metric,
                graph,
                &vers,
                self.external(),
                self.order,
                threads,
                None,
                &stop,
            ))?
        };
        crate::trim::give_back_freed();
        Ok(Some(plan(Arc::new(self.chunked_for_mode(segment)), None)))
    }

    /// the manifest and the tail rows as of the connection's snapshot, as owned values; `None` when the tail is empty
    fn read_tail(&self, conn: &Connection, floats: bool) -> Result<Option<Tail>> {
        let (version, watermark, instance): (i64, i64, i64) = conn.query_row(
            &format!(
                "SELECT version, watermark, instance FROM {} WHERE k = 1",
                self.t_manifest
            ),
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let sql = match &self.host {
            Some(Host {
                table: t,
                col: c,
                id: k,
                ..
            }) => format!(
                // the rows after the watermark, and the rows at or before it that carry a mark: two probes of an index each, not a scan of the
                // host table that looks at every row to see whether a mark hides it (the scan read the whole table through the page cache
                // for a tail of a few rows, issue #734). The second arm names `d.id`, not the equal `h.{k}`: its rows then come in the
                // order of the marks' key, and SQLite does not sort them, with their vectors, in a temporary file. CROSS JOIN keeps the marks the
                // outer loop whatever the statistics of ANALYZE say
                "SELECT h.{k}, COALESCE(d.ver, 0), h.{c} FROM {t} h LEFT JOIN {d} d ON d.seg = 0 AND d.id = h.{k}
                 WHERE h.{c} IS NOT NULL AND h.{k} > ?1
                 UNION ALL
                 SELECT d.id, d.ver, h.{c} FROM {d} d CROSS JOIN {t} h ON h.{k} = d.id
                 WHERE d.seg = 0 AND d.id <= ?1 AND h.{c} IS NOT NULL
                 ORDER BY 1",
                d = self.t_del
            ),
            None => format!(
                "SELECT id, ver, v FROM {} WHERE seg = 0 ORDER BY id",
                self.t_vec
            ),
        };
        // the rows are counted first, in the same snapshot, so that the array of the rows is made to its size at once
        let count: usize = {
            let mut st = conn.prepare(&format!("SELECT count(*) FROM ({sql})"))?;
            if self.host.is_some() {
                st.query_row([watermark], |r| r.get::<_, i64>(0))?
            } else {
                st.query_row([], |r| r.get::<_, i64>(0))?
            }
            .max(0) as usize
        };
        // a large tail: the page cache is let go of before the array of the rows is made, so that the cache and the array are not held
        // together (issue #734); the scan below then brings in a few megabytes at a time
        let on_codes = self.codes_on_read() && !floats;
        release_for_array(conn, count * self.dim * if on_codes { 1 } else { 4 });
        let mut rows = Vec::with_capacity(count);
        let mut hashes = Vec::with_capacity(count);
        let mut stored: Vec<f32> = Vec::new();
        let mut codes = None;
        let mut one: Vec<f32> = Vec::new();
        if on_codes {
            // host rows on the 8-bit codes (issue #747): each row is read, normalized, turned into codes and dropped
            codes = Some(self.code_rows(count)?);
            one.reserve_exact(self.dim);
        } else {
            stored.try_reserve_exact(count * self.dim).map_err(|_| {
                Error::Argument(format!(
                    "a tail of {count} rows of {} floats does not fit in memory",
                    self.dim
                ))
            })?;
        }
        // centered codes need the mean before the first row is coded: the rows are read once for it, in the same snapshot
        if let (Some(h), true) = (codes.as_mut(), self.cfg.graph.centered()) {
            let mut sum = MeanSum::new(self.dim);
            let mut st = conn.prepare(&sql)?;
            let mut it = if self.host.is_some() {
                st.query([watermark])?
            } else {
                st.query([])?
            };
            let mut cache_base = cache_used(conn);
            let mut stepped = 0usize;
            while let Some(r) = it.next()? {
                if stepped.is_multiple_of(SCAN_CHECK_ROWS) {
                    scan_step(conn, &mut cache_base);
                    self.check_stop("read")?;
                }
                stepped += 1;
                one.clear();
                push_vector(
                    &mut one,
                    blob_of(r.get_ref(2)?)?,
                    self.dim,
                    self.host_precision(),
                )?;
                normalize(&self.kernel, self.metric, &mut one);
                graph_form_in_place(self.metric, &mut one);
                sum.add(&one);
            }
            h.means = sum.mean();
        }
        {
            let mut st = conn.prepare(&sql)?;
            let mut it = if self.host.is_some() {
                st.query([watermark])?
            } else {
                st.query([])?
            };
            // the query may read many more host rows than it returns (a host row is looked at to see whether a mark hides it), so the
            // page cache is looked at by the rows that the scan has stepped over, not by the ones that it has kept
            let mut cache_base = cache_used(conn);
            let mut stepped = 0usize;
            while let Some(r) = it.next()? {
                if stepped.is_multiple_of(SCAN_CHECK_ROWS) {
                    scan_step(conn, &mut cache_base);
                    self.check_stop("read")?;
                }
                rows.push((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?));
                stepped += 1;
                let bytes = blob_of(r.get_ref(2)?)?;
                hashes.push(hash_of(bytes));
                if let Some(h) = codes.as_mut() {
                    one.clear();
                    push_vector(&mut one, bytes, self.dim, self.host_precision())?;
                    normalize(&self.kernel, self.metric, &mut one);
                    let mean = std::mem::take(&mut h.means);
                    self.push_code_row(h, &mut one, &mean);
                    h.means = mean;
                    continue;
                }
                let at = stored.len();
                push_vector(&mut stored, bytes, self.dim, self.host_precision())?;
                normalize(&self.kernel, self.metric, &mut stored[at..]);
            }
        }
        if rows.is_empty() {
            return Ok(None);
        }
        Ok(Some(Tail {
            version,
            instance,
            watermark,
            rows,
            hashes,
            stored,
            codes,
        }))
    }

    /// Publishes a plan in one savepoint: the segment row, the new `version`, and the rows that the segment now holds. False, with nothing
    /// changed, when the manifest `version` is not the one that the plan read (another publish came first): prepare again.
    pub fn publish(&self, conn: &Connection, plan: &SealPlan) -> Result<bool> {
        if plan.source != self.t_vec {
            return Err(Error::Argument(format!(
                "a plan of the index with the vector table {} cannot be published to the one with {}",
                plan.source, self.t_vec
            ))
            .into());
        }
        if plan.instance != self.instance {
            return Err(Error::Argument(
                "this plan was built by a handle of another instance of the index".into(),
            )
            .into());
        }
        let checked = self.check_ahead(conn, plan)?;
        // after the check of the planned rows, so that fewer log entries are newer than what is read here
        let gone_ahead = self.gone_ahead(conn, &mut || false)?;
        let _no_checkpoint = NoAutoCheckpoint::new(conn)?;
        let mut made: Option<(i64, i64)> = None;
        let published = self.noted(conn, || atomically_unless(conn, || {
            self.check_instance(conn)?;
            // the instance: a plan of an index that was dropped and made again under the same name has the same version and tables
            if self.manifest_version(conn)? != (plan.version, plan.instance) {
                return Ok(false);
            }
            let mut gone = Vec::new();
            if self.host.is_some() {
                // a rolled back publish can bring a version back with another watermark, so the version alone does not say the tail is the one
                // that the plan read
                let watermark: i64 = conn.query_row(
                    &format!("SELECT watermark FROM {} WHERE k = 1", self.t_manifest),
                    [],
                    |r| r.get(0),
                )?;
                if watermark != plan.watermark {
                    return Ok(false);
                }
                self.require_publish_columns(conn)?;
                gone = match self.refresh_changed(conn, plan, checked.as_ref())? {
                    Some(gone) => gone,
                    None => return Ok(false),
                };
            }
            if let Some(growth) = &plan.growth
                && !self.growth_current(conn, growth)?
            {
                return Ok(false);
            }
            // the image was written before this transaction: it must all be there (a cleanup of another handle may have taken it)
            if let Some(staged) = &plan.staged
                && !self.staged_intact(conn, staged)?
            {
                return Ok(false);
            }
            // before the manifest changes: a new `stamp` says that what was read ahead no longer holds
            let gone_marks = self.gone_now(conn, gone_ahead)?;
            let seg: i64 = match &plan.staged {
                _ if plan.growth.is_some() => {
                    if !self.bump_version(conn)? {
                        return Ok(false);
                    }
                    plan.growth.as_ref().map_or(0, |g| g.seg)
                }
                Some(staged) => {
                    if !self.bump_version(conn)? {
                        return Ok(false);
                    }
                    staged.seg
                }
                None => conn.query_row(
                    &format!(
                        "UPDATE {} SET next_seg = next_seg + 1, version = version + 1, stamp = random() WHERE k = 1 RETURNING next_seg - 1",
                        self.t_manifest
                    ),
                    [],
                    |r| r.get(0),
                )?,
            };
            kill_point!("seal.bumped");
            if self.host.is_some() {
                self.absorb_marks(conn, plan, gone_marks, plan.growth.as_ref().map(|g| g.seg))?;
                self.new_marks_token(conn)?;
                kill_point!("seal.marks_settled");
            }
            // a statement that a host trigger turned into a no-op (`RAISE(IGNORE)`) changed no row: the publish is refused and rolled back
            let uid: Option<i64> = match &plan.growth {
                Some(growth) => {
                    self.write_growth(conn, growth, &plan.rows, plan.segment.info().n)?
                }
                None => conn
                    .query_row(
                        &format!(
                            "INSERT INTO {} (id, uid, n) VALUES (?1, random(), ?2) RETURNING uid",
                            self.t_seg
                        ),
                        params![seg, plan.rows.len() as i64],
                        |r| r.get(0),
                    )
                    .optional()?,
            };
            let Some(uid) = uid else {
                return Ok(false);
            };
            // a planned row that the host no longer has (an insert that was rolled back) is not in the segment's answer
            for &id in &gone {
                self.hide(conn, seg, id)?;
            }
            made = Some((seg, uid));
            kill_point!("seal.segment_row");
            if plan.staged.is_none() && plan.growth.is_none() {
                self.write_image(conn, seg, &plan.segment, "seal")?;
            }
            if self.host.is_some() {
                let moved = conn.execute(
                    &format!("UPDATE {} SET watermark = ?1 WHERE k = 1", self.t_manifest),
                    [plan.new_watermark],
                )?;
                self.cut_log(conn)?;
                kill_point!("seal.end");
                return Ok(moved == 1);
            }
            let mut take = conn.prepare(&format!(
                "UPDATE {} SET seg = ?1 WHERE id = ?2 AND ver = ?3 AND seg = 0",
                self.t_vec
            ))?;
            for &(id, ver) in &plan.rows {
                // a row that was changed or deleted since the plan read it is not held by the segment: its copy there is hidden
                if take.execute(params![seg, id, ver])? == 0 {
                    self.hide(conn, seg, id)?;
                }
            }
            self.cut_log(conn)?;
            kill_point!("seal.end");
            Ok(true)
        }))?;
        // a publish that wrote the image itself leaves the segment to be read from the database
        if published
            && (plan.staged.is_some() || plan.growth.is_some())
            && let Some((id, uid)) = made
        {
            self.hand_over(false, vec![(id, uid, Arc::clone(&plan.segment))]);
        }
        Ok(published)
    }

    /// Host-column mode: the publish of a seal compares the planned rows with the host's, so a connection that masks the key or the vector
    /// column is refused: every planned row would read as gone and be hidden. The vector column may hold NULL, so its first row does not say
    /// whether it is masked. It is readable when some row has a value, and also when no row does and every row is noted as NULL
    /// (`seg = -1`, which the triggers keep).
    fn require_publish_columns(&self, conn: &Connection) -> Result<()> {
        let Some(Host {
            table: t,
            col: c,
            id: k,
            ..
        }) = &self.host
        else {
            return Ok(());
        };
        let why = "a publish that cannot read it would hide the planned rows from search";
        require_readable(conn, t, k, why)?;
        let exists = |filter: String| {
            conn.query_row(
                &format!("SELECT EXISTS (SELECT 1 FROM {t} AS tv_host WHERE {filter})"),
                [],
                |r| r.get::<_, bool>(0),
            )
        };
        let hidden = match exists(format!("tv_host.{c} IS NOT NULL")) {
            Ok(true) => false,
            Ok(false) => exists(format!(
                "NOT EXISTS (SELECT 1 FROM {} AS tv_mark WHERE tv_mark.seg = -1 AND tv_mark.id = tv_host.{k})",
                self.t_del
            ))?,
            Err(rusqlite::Error::SqliteFailure(e, _))
                if e.code == rusqlite::ErrorCode::AuthorizationForStatementDenied =>
            {
                true
            }
            Err(e) => return Err(e.into()),
        };
        if hidden {
            return Err(hidden_column(t, c.trim_matches('"'), why));
        }
        Ok(())
    }

    /// Host-column mode: the new watermark covers every host row between the old one and itself only when the plan read them all. A row
    /// that was inserted into that range after the plan read the table would be lost to the tail, so the publish is refused (prepare
    /// again). These are the rows of the range that the plan did not read.
    fn unplanned_rows(&self, conn: &Connection, plan: &SealPlan) -> Result<Vec<i64>> {
        let Some(Host {
            table: t,
            col: c,
            id: k,
            ..
        }) = &self.host
        else {
            return Ok(Vec::new());
        };
        let planned: HashSet<i64> = plan.rows.iter().map(|r| r.0).collect();
        let mut st = conn.prepare(&format!(
            "SELECT {k} FROM {t} WHERE {c} IS NOT NULL AND {k} > ?1 AND {k} <= ?2"
        ))?;
        let mut it = st.query([plan.watermark, plan.new_watermark])?;
        let mut found = Vec::new();
        // the range of a first seal is the whole table: the page cache is let go of as in the scan of the build (issue #747)
        let (mut cache_base, mut stepped) = (publish_cache_base(conn), 0usize);
        while let Some(r) = it.next()? {
            stepped += 1;
            if stepped.is_multiple_of(SCAN_CHECK_ROWS) {
                scan_step(conn, &mut cache_base);
            }
            let id = r.get::<_, i64>(0)?;
            if !planned.contains(&id) {
                found.push(id);
            }
        }
        Ok(found)
    }

    /// The planned rows of `rows` (positions in the plan) that the host now holds with other bytes, and those that it no longer holds.
    fn compare_planned(
        &self,
        conn: &Connection,
        plan: &SealPlan,
        rows: impl Iterator<Item = usize>,
    ) -> Result<(Vec<i64>, Vec<i64>)> {
        let (mut changed, mut gone) = (Vec::new(), Vec::new());
        let Some(Host {
            table: t,
            col: c,
            id: k,
            ..
        }) = &self.host
        else {
            return Ok((changed, gone));
        };
        let mut read = conn.prepare(&format!("SELECT {c} FROM {t} WHERE {k} = ?1"))?;
        // every planned row is read again here: without this the page cache ends up with a copy of the whole table (issue #747)
        let mut cache_base = publish_cache_base(conn);
        for (n, at) in rows.enumerate() {
            if n > 0 && n.is_multiple_of(SCAN_CHECK_ROWS) {
                scan_step(conn, &mut cache_base);
            }
            let id = plan.rows[at].0;
            let same: Option<Option<bool>> = read
                .query_row([id], |r| {
                    Ok(r.get_ref(0)?
                        .as_blob_or_null()?
                        .map(|b| hash_of(b) == plan.hashes[at]))
                })
                .optional()?;
            match same.flatten() {
                Some(false) => changed.push(id),
                Some(true) => {}
                None => gone.push(id),
            }
        }
        Ok((changed, gone))
    }

    /// Reads the whole plan against the host in a read transaction of its own, so that the publish has little left to read while it holds
    /// the write lock: a tail of 5,000 rows is 15 MB of host vectors at 768 dimensions. None when there is nothing to check ahead, and the
    /// publish then does what it has to under the lock: inside the host's transaction, a plan that is stale by its `version` or
    /// `watermark` (refused under the lock before a row is read), an empty change log, or a column that an authorizer masks or denies.
    /// Every other error is the publish's own: an interrupt ends it, and a failed rollback must not be passed over.
    fn check_ahead(&self, conn: &Connection, plan: &SealPlan) -> Result<Option<Checked>> {
        if self.host.is_none() || !conn.is_autocommit() {
            return Ok(None);
        }
        let checked = reading(conn, || {
            self.check_instance(conn)?;
            // a masked column reads as NULL
            let (version, watermark, stamp): (Option<i64>, Option<i64>, Option<i64>) = conn
                .query_row(
                    &format!(
                        "SELECT version, watermark, stamp FROM {} WHERE k = 1",
                        self.t_manifest
                    ),
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?;
            let (Some(stamp), true) = (
                stamp,
                version == Some(plan.version) && watermark == Some(plan.watermark),
            ) else {
                return Ok(None);
            };
            let head: Option<(Option<i64>, Option<i64>)> = conn
                .query_row(
                    &format!(
                        "SELECT seq, token FROM {} ORDER BY seq DESC LIMIT 1",
                        self.t_log
                    ),
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((Some(seq), Some(token))) = head else {
                return Ok(None);
            };
            self.require_publish_columns(conn)?;
            let mut suspects = self.unplanned_rows(conn, plan)?;
            let (changed, gone) = self.compare_planned(conn, plan, 0..plan.rows.len())?;
            suspects.extend(changed);
            suspects.extend(gone);
            // the publish marks the older copy of an updated row: the images are read here, not under the write lock
            if plan.rows.iter().any(|r| r.0 <= plan.watermark) {
                self.segments(conn, &mut || false)?;
            }
            Ok(Some(Checked {
                stamp,
                head: (seq, token),
                suspects,
            }))
        });
        match checked {
            Err(SqliteError::Sqlite(e))
                if e.sqlite_error_code()
                    == Some(rusqlite::ErrorCode::AuthorizationForStatementDenied) =>
            {
                Ok(None)
            }
            other => other,
        }
    }

    /// The ids that may differ from what `check_ahead` saw: its suspects and the ids of the log entries after its last one. None when the
    /// log no longer goes on from that entry (another publish or a settle came, or the entry was cut): then everything is read again.
    fn changed_since(&self, conn: &Connection, checked: &Checked) -> Result<Option<BTreeSet<i64>>> {
        match self.ids_logged_since(conn, checked) {
            // an authorizer that hides or denies a column of the log: everything is read again
            Err(SqliteError::Sqlite(rusqlite::Error::InvalidColumnType(..))) => Ok(None),
            Err(SqliteError::Sqlite(e))
                if e.sqlite_error_code()
                    == Some(rusqlite::ErrorCode::AuthorizationForStatementDenied) =>
            {
                Ok(None)
            }
            other => other,
        }
    }

    /// `changed_since`, with the errors of a log that cannot be read
    fn ids_logged_since(
        &self,
        conn: &Connection,
        checked: &Checked,
    ) -> Result<Option<BTreeSet<i64>>> {
        let stamp: Option<i64> = conn.query_row(
            &format!("SELECT stamp FROM {} WHERE k = 1", self.t_manifest),
            [],
            |r| r.get(0),
        )?;
        let token: Option<Option<i64>> = conn
            .query_row(
                &format!("SELECT token FROM {} WHERE seq = ?1", self.t_log),
                [checked.head.0],
                |r| r.get(0),
            )
            .optional()?;
        if stamp != Some(checked.stamp) || token.flatten() != Some(checked.head.1) {
            return Ok(None);
        }
        let mut ids: BTreeSet<i64> = checked.suspects.iter().copied().collect();
        let mut st = conn.prepare(&format!("SELECT id FROM {} WHERE seq > ?1", self.t_log))?;
        let mut it = st.query([checked.head.0])?;
        while let Some(r) = it.next()? {
            ids.insert(r.get(0)?);
        }
        Ok(Some(ids))
    }

    /// Host-column mode, at a publish, under the write lock: a row that the plan read and that now holds other bytes (a write that a rollback
    /// undid and another write replaced leaves no mark, and the manifest `version` does not move) gets a fresh mark, so the segment does
    /// not absorb it and the tail keeps it. Returns the planned rows that are gone (they have their marks already), or None when the
    /// publish has to be refused because the range of the new watermark holds a row that the plan did not read.
    fn refresh_changed(
        &self,
        conn: &Connection,
        plan: &SealPlan,
        checked: Option<&Checked>,
    ) -> Result<Option<Vec<i64>>> {
        let since = match checked {
            Some(c) => self.changed_since(conn, c)?,
            None => None,
        };
        let (changed, gone) = match since {
            // the rows of the plan are in the order of the ids
            Some(ids) => {
                let mut again = Vec::new();
                for id in ids {
                    match plan.rows.binary_search_by_key(&id, |r| r.0) {
                        Ok(at) => again.push(at),
                        Err(_) if id > plan.watermark && id <= plan.new_watermark => {
                            if self.holds_vector(conn, id)? {
                                return Ok(None);
                            }
                        }
                        Err(_) => {}
                    }
                }
                self.compare_planned(conn, plan, again.into_iter())?
            }
            None => {
                if !self.unplanned_rows(conn, plan)?.is_empty() {
                    return Ok(None);
                }
                self.compare_planned(conn, plan, 0..plan.rows.len())?
            }
        };
        for id in changed {
            self.mark(conn, id)?;
        }
        Ok(Some(gone))
    }

    /// whether the host has a row `id` with a vector
    fn holds_vector(&self, conn: &Connection, id: i64) -> Result<bool> {
        let Some(Host {
            table: t,
            col: c,
            id: k,
            ..
        }) = &self.host
        else {
            return Ok(false);
        };
        Ok(conn
            .prepare_cached(&format!(
                "SELECT EXISTS (SELECT 1 FROM {t} WHERE {k} = ?1 AND {c} IS NOT NULL)"
            ))?
            .query_row([id], |r| r.get(0))?)
    }

    /// a fresh `seg = 0` mark of a host row: the row is searched from the host and hidden in every segment
    fn mark(&self, conn: &Connection, id: i64) -> Result<()> {
        conn.prepare_cached(&format!(
            "INSERT INTO {} (seg, id, ver) VALUES (0, ?1, random()) ON CONFLICT (seg, id) DO UPDATE SET ver = excluded.ver",
            self.t_del
        ))?
        .execute([id])?;
        // the mark puts the row in the tail, and the log names every tail row
        self.log_change(conn, id)
    }

    /// Keeps of the change log the entries that are needed, as the rows stand now: the last one of each id that is a tail row (own vectors: a
    /// row with `seg = 0`; host column: an id with a `seg = 0` mark, or a host row above the watermark, whose vector is not looked at, as a
    /// connection can have it masked). The caller has checked that the host's key is readable (`gone_marks`); the columns of the index are
    /// checked here, because a masked one would remove entries that other connections need. Returns how many superseded entries and how
    /// many ids that are no tail row it removed: a caller that removed some of the latter replaces the `stamp`.
    fn cut_log(&self, conn: &Connection) -> Result<(usize, usize)> {
        let log = &self.t_log;
        let rows = match self.host {
            Some(_) => [(&self.t_del, "seg"), (&self.t_del, "id")],
            None => [(&self.t_vec, "seg"), (&self.t_vec, "id")],
        };
        for (table, column) in [(log, "seq"), (log, "id")].into_iter().chain(rows) {
            require_readable(
                conn,
                table,
                column,
                "a call that cannot read it would remove entries of the change log that searches need",
            )?;
        }
        if let Some(cut) = self.cut_log_whole(conn)? {
            return Ok(cut);
        }
        let superseded = conn.execute(
            &format!("DELETE FROM {log} WHERE seq NOT IN (SELECT max(seq) FROM {log} GROUP BY id)"),
            [],
        )?;
        let tail_row = match &self.host {
            Some(Host {
                table: t, id: k, ..
            }) => format!(
                "EXISTS (SELECT 1 FROM {d} AS tv_mark WHERE tv_mark.seg = 0 AND tv_mark.id = tv_log.id)
                 OR (tv_log.id > (SELECT watermark FROM {m} WHERE k = 1) AND EXISTS (SELECT 1 FROM {t} AS tv_host WHERE tv_host.{k} = tv_log.id))",
                d = self.t_del,
                m = self.t_manifest
            ),
            None => format!(
                "EXISTS (SELECT 1 FROM {} AS tv_vec WHERE tv_vec.id = tv_log.id AND tv_vec.seg = 0)",
                self.t_vec
            ),
        };
        let left = conn.execute(
            &format!("DELETE FROM {log} AS tv_log WHERE NOT ({tail_row})"),
            [],
        )?;
        Ok((superseded, left))
    }

    /// [`SqliteIndex::cut_log`] when at most `LOG_ENTRIES_WRITTEN_AGAIN` entries are of tail rows, as after a load or a seal: one scan reads
    /// those, a delete with no condition drops the whole log (SQLite frees the table's pages without visiting an index entry by entry), and
    /// the last entry of each id is written back as it was. The two statements of `cut_log` group and test every entry, which after a load of
    /// 1,000,000 rows held the write lock for most of the publish (issue #747). None, with nothing changed, when the two statements have to
    /// do it: more entries than that are needed, a column cannot be read, the connection may not insert into the log, or the log has a
    /// trigger of the host. Nothing is written when there is nothing to cut. The second number it returns counts the removed entries of ids
    /// that are no tail row, not the ids.
    fn cut_log_whole(&self, conn: &Connection) -> Result<Option<(usize, usize)>> {
        let log = &self.t_log;
        // the rows that the second statement of `cut_log` keeps, those of a NULL test included (a masked watermark); the marks and the
        // watermark are read once, not for each entry
        let tail_row = match &self.host {
            Some(Host {
                table: t, id: k, ..
            }) => format!(
                "tv_log.id IN (SELECT id FROM {d} WHERE seg = 0)
                 OR (tv_log.id > (SELECT watermark FROM {m} WHERE k = 1) AND EXISTS (SELECT 1 FROM {t} AS tv_host WHERE tv_host.{k} = tv_log.id))",
                d = self.t_del,
                m = self.t_manifest
            ),
            None => format!(
                "tv_log.id IN (SELECT id FROM {} WHERE seg = 0)",
                self.t_vec
            ),
        };
        // the entries to keep and how many there are in all; None when the log has a trigger, whose effect on a delete or an insert the two
        // statements do not depend on
        type Read = Option<(Vec<(i64, i64, i64)>, i64)>;
        let read = || -> rusqlite::Result<Read> {
            let triggered: bool = conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM main.sqlite_master WHERE type = 'trigger' AND tbl_name = ?1 COLLATE NOCASE
                 UNION ALL SELECT 1 FROM temp.sqlite_master WHERE type = 'trigger' AND tbl_name = ?1 COLLATE NOCASE)",
                [local(log).trim_matches('"')],
                |r| r.get(0),
            )?;
            if triggered {
                return Ok(None);
            }
            let needed = conn
                .prepare(&format!(
                    "SELECT seq, id, token FROM {log} AS tv_log WHERE ({tail_row}) IS NOT FALSE ORDER BY seq LIMIT ?1"
                ))?
                .query_map([LOG_ENTRIES_WRITTEN_AGAIN as i64 + 1], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?
                .collect::<rusqlite::Result<_>>()?;
            let all = conn.query_row(&format!("SELECT count(*) FROM {log}"), [], |r| r.get(0))?;
            Ok(Some((needed, all)))
        };
        let (needed, all) = match read() {
            Ok(Some((needed, all))) if needed.len() <= LOG_ENTRIES_WRITTEN_AGAIN => (needed, all),
            Ok(_) | Err(rusqlite::Error::InvalidColumnType(..)) => return Ok(None),
            Err(rusqlite::Error::SqliteFailure(e, _))
                if e.code == rusqlite::ErrorCode::AuthorizationForStatementDenied =>
            {
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        };
        // in the order of `seq`, so the last entry of an id wins
        let last: HashMap<i64, (i64, i64)> = needed
            .iter()
            .map(|&(seq, id, token)| (id, (seq, token)))
            .collect();
        let superseded = needed.len() - last.len();
        let dropped = usize::try_from(all).map_or(0, |all| all.saturating_sub(needed.len()));
        if superseded == 0 && dropped == 0 {
            return Ok(Some((0, 0)));
        }
        // appended in the order of `seq`, so that the pages of the log fill as they are written
        let mut kept: Vec<(i64, i64, i64)> = last
            .iter()
            .map(|(&id, &(seq, token))| (seq, id, token))
            .collect();
        kept.sort_unstable();
        // the host's `last_insert_rowid` is not ours to move
        let host_rowid = conn.last_insert_rowid();
        let insert = format!("INSERT OR REPLACE INTO {log} (seq, id, token) VALUES (?1, ?2, ?3)");
        let put = |st: &mut rusqlite::Statement<'_>, (seq, id, token): (i64, i64, i64)| {
            let written = st.execute([seq, id, token]);
            // SAFETY: the handle is open and owned by `conn` for the whole call
            unsafe { rusqlite::ffi::sqlite3_set_last_insert_rowid(conn.handle(), host_rowid) };
            written
        };
        // asked before the delete, by writing one entry over itself: an authorizer may deny the insert, or ignore it. An ignored statement
        // leaves `changes()` at the count of the one before it, so the total is compared
        // SAFETY: the handle is open and owned by `conn` for the whole call
        let changed = || unsafe { rusqlite::ffi::sqlite3_total_changes(conn.handle()) };
        let mut st = match kept.first() {
            None => None,
            Some(&first) => {
                let before = changed();
                let asked = conn
                    .prepare(&insert)
                    .and_then(|mut st| put(&mut st, first).map(|_| st));
                match asked {
                    Ok(st) if changed() != before => Some(st),
                    Ok(_) => return Ok(None),
                    Err(rusqlite::Error::SqliteFailure(e, _))
                        if e.code == rusqlite::ErrorCode::AuthorizationForStatementDenied =>
                    {
                        return Ok(None);
                    }
                    Err(e) => return Err(e.into()),
                }
            }
        };
        conn.execute(&format!("DELETE FROM {log}"), [])?;
        if let Some(st) = st.as_mut() {
            for entry in kept {
                one_row(put(st, entry)?, log)?;
            }
        }
        Ok(Some((superseded, dropped)))
    }

    /// Host-column mode, at a publish: the marks of `<name>_tv_del` with `seg = 0` whose row the plan read as it still is (same `ver`) are
    /// absorbed by the new segment, so they become marks on the older segments that hold a stale copy. A mark of a row that changed after the
    /// plan read it stays: it hides every segment, the new one included, and the tail scans the row from the host. A mark above the old
    /// watermark whose row is not in the plan belongs to a row that no segment holds, and goes.
    fn absorb_marks(
        &self,
        conn: &Connection,
        plan: &SealPlan,
        gone: Vec<i64>,
        grows: Option<i64>,
    ) -> Result<()> {
        let marks: HashMap<i64, i64> = {
            let mut st =
                conn.prepare(&format!("SELECT id, ver FROM {} WHERE seg = 0", self.t_del))?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<std::result::Result<_, _>>()?
        };
        // The rows of the plan at or below the old watermark are the ones that an older segment may hold a copy of (the plan has them
        // because of a mark). They move to the new segment unless their mark now has another `ver`: an absent mark is a write that a
        // rollback undid, and the row holds what the plan read (`refresh_changed`), so the older copy is hidden all the same.
        // the rows are in the order of the ids, so a first load or an append has none at or below the watermark and is not walked
        let below = plan.rows.partition_point(|r| r.0 <= plan.watermark);
        let moved: Vec<i64> = plan.rows[..below]
            .iter()
            .filter(|&&(id, ver)| marks.get(&id).is_none_or(|&m| m == ver))
            .map(|r| r.0)
            .collect();
        // the older images are read only when a row needs a mark on them: an append-only seal does not load them under the write lock
        if !moved.is_empty() || !gone.is_empty() {
            let old_segments = self.segments(conn, &mut || false)?.unwrap_or_default();
            for id in moved {
                // only a segment that holds a copy needs the mark
                // the segment that grows gives the row of the id its new vector: no mark there
                for (s, segment) in &old_segments {
                    if grows != Some(*s) && segment.row_of(id).is_some() {
                        self.hide(conn, *s, id)?;
                    }
                }
            }
            self.settle_gone(conn, &old_segments, &gone, &mut || false)?;
        }
        let mut remove = conn.prepare(&format!(
            "DELETE FROM {} WHERE seg = 0 AND id = ?1",
            self.t_del
        ))?;
        for (id, ver) in marks {
            let planned = plan
                .rows
                .binary_search_by_key(&id, |r| r.0)
                .ok()
                .map(|at| plan.rows[at].1);
            let absorbed = planned == Some(ver);
            let unheld = planned.is_none() && id > plan.watermark;
            if absorbed || unheld {
                remove.execute([id])?;
            }
        }
        Ok(())
    }

    /// Host-column mode: the ids of the `seg = 0` marks whose host row is gone. The existence of the row is tested, not its vector: a
    /// vector column that an authorizer masks must not make every mark look free. Both tables have an alias that no table name can take (an
    /// alias hides the table name in its scope), so a host table named like the outer table cannot capture the correlated reference.
    fn gone_marks(&self, conn: &Connection) -> Result<Vec<i64>> {
        let Some(Host {
            table: t, id: k, ..
        }) = &self.host
        else {
            return Ok(Vec::new());
        };
        self.require_host_key(conn)?;
        let mut st = conn.prepare(&format!(
            "SELECT tv_mark.id FROM {d} AS tv_mark WHERE tv_mark.seg = 0 AND NOT EXISTS (SELECT 1 FROM {t} AS tv_host WHERE tv_host.{k} = tv_mark.id)",
            d = self.t_del
        ))?;
        Ok(st
            .query_map([], |r| r.get(0))?
            .collect::<std::result::Result<_, _>>()?)
    }

    /// a masked key makes every row look gone, and the mark of an updated row would go with its new vector
    fn require_host_key(&self, conn: &Connection) -> Result<()> {
        match &self.host {
            Some(h) => require_readable(
                conn,
                &h.table,
                &h.id,
                "a call that cannot read the key of the host rows would drop the marks of rows that still exist",
            ),
            None => Ok(()),
        }
    }

    /// Host-column mode, at a publish, a merge or a settle: a `seg = 0` mark of a host row that is gone becomes a mark on each of `segments`
    /// that holds a copy of the id, and the `seg = 0` mark goes, so that the marks with `seg = 0` hold only what changed since the last
    /// seal and the history of deletes costs a search nothing. The write lock is held and the host row is read as it is now: if the key was
    /// inserted again, its row exists and the mark stays (the tail reads it, and the insert wrote its own mark); if it is gone, no later
    /// state of the plan can bring a copy back. A copy in the segment that this call publishes is hidden by the caller (`gone` of a seal,
    /// `newly` of a merge).
    fn settle_gone(
        &self,
        conn: &Connection,
        segments: &Loaded,
        gone: &[i64],
        stop: &mut dyn FnMut() -> bool,
    ) -> Result<()> {
        let mut drop = conn.prepare(&format!(
            "DELETE FROM {} WHERE seg = 0 AND id = ?1",
            self.t_del
        ))?;
        for (k, &id) in gone.iter().enumerate() {
            if k.is_multiple_of(64) && stop() {
                return Err(SqliteError::Stopped);
            }
            for (s, segment) in segments {
                if segment.row_of(id).is_some() {
                    self.hide(conn, *s, id)?;
                }
            }
            drop.execute([id])?;
        }
        Ok(())
    }

    /// Reads the marks of gone rows (`gone_marks`) in a read transaction of its own, before a publish or a settle takes the write lock, and
    /// when there are any, the segments into the handle: the settle asks each segment whether it holds the id. Looking up a deleted key
    /// reads a page of the host table, and at 1,000,000 rows the 50,000 lookups of a merge held the lock for seconds (issue #747). None
    /// when nothing can be read ahead: inside the host's transaction, an empty change log, or a statement that an authorizer denies; the call then
    /// reads the marks under the lock. The ids are in `suspects`, in their order.
    fn gone_ahead(
        &self,
        conn: &Connection,
        stop: &mut dyn FnMut() -> bool,
    ) -> Result<Option<Checked>> {
        if self.host.is_none() || !conn.is_autocommit() {
            return Ok(None);
        }
        // a key that cannot be read is refused under the lock, by the call's own checks; an error of SQLite itself (an interrupt) ends the
        // call here
        match self.require_host_key(conn) {
            Ok(()) => {}
            Err(SqliteError::Sqlite(e)) => return Err(SqliteError::Sqlite(e)),
            Err(_) => return Ok(None),
        }
        let ahead = reading(conn, || {
            self.check_instance(conn)?;
            let stamp: Option<i64> = conn.query_row(
                &format!("SELECT stamp FROM {} WHERE k = 1", self.t_manifest),
                [],
                |r| r.get(0),
            )?;
            let head: Option<(Option<i64>, Option<i64>)> = conn
                .query_row(
                    &format!(
                        "SELECT seq, token FROM {} ORDER BY seq DESC LIMIT 1",
                        self.t_log
                    ),
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let mut suspects = self.gone_marks(conn)?;
            suspects.sort_unstable();
            if !suspects.is_empty() && self.segments(conn, stop)?.is_none() {
                return Err(SqliteError::Stopped);
            }
            let (Some(stamp), Some((Some(seq), Some(token)))) = (stamp, head) else {
                return Ok(None);
            };
            Ok(Some(Checked {
                stamp,
                head: (seq, token),
                suspects,
            }))
        });
        if let Some(hook) = self.check_hook.get() {
            hook("gone_ahead");
        }
        match ahead {
            Err(SqliteError::Sqlite(e))
                if e.sqlite_error_code()
                    == Some(rusqlite::ErrorCode::AuthorizationForStatementDenied) =>
            {
                Ok(None)
            }
            other => other,
        }
    }

    /// `gone_marks` under the write lock. What `gone_ahead` read still holds for every id that the change log has no newer entry of (a row
    /// that is inserted or deleted logs its key), so only the ids of the newer entries are looked up. Without `ahead`, or when the log no
    /// longer goes on from where it was read (a publish or a settle came), all marks are read here.
    fn gone_now(&self, conn: &Connection, ahead: Option<Checked>) -> Result<Vec<i64>> {
        let Some(h) = &self.host else {
            return Ok(Vec::new());
        };
        let all = || {
            self.gone_read_locked.fetch_add(1, Ordering::Relaxed);
            self.gone_marks(conn)
        };
        let Some(mut ahead) = ahead else {
            return all();
        };
        let mut gone = std::mem::take(&mut ahead.suspects);
        let Some(logged) = self.changed_since(conn, &ahead)? else {
            return all();
        };
        // one lookup an id: when more ids were logged than there are marks (a bulk insert), reading the marks costs less
        if logged.len() > 1000 {
            let marks: i64 = conn.query_row(
                &format!("SELECT count(*) FROM {} WHERE seg = 0", self.t_del),
                [],
                |r| r.get(0),
            )?;
            if logged.len() as i64 > marks {
                return all();
            }
        }
        self.require_host_key(conn)?;
        gone.retain(|id| !logged.contains(id));
        let mut is_gone = conn.prepare(&format!(
            "SELECT EXISTS (SELECT 1 FROM {d} AS tv_mark WHERE tv_mark.seg = 0 AND tv_mark.id = ?1 AND NOT EXISTS (SELECT 1 FROM {t} AS tv_host WHERE tv_host.{k} = ?1))",
            d = self.t_del,
            t = h.table,
            k = h.id
        ))?;
        for id in logged {
            if is_gone.query_row([id], |r| r.get(0))? {
                gone.push(id);
            }
        }
        Ok(gone)
    }

    /// Whether a [`SqliteIndex::settle`] is due (what `maintain` asks): the change log holds more than twice `tail_limit` entries and
    /// more than twice what this handle's last settle left in it, or `tail_limit` marks of deleted host rows have piled up. A host that
    /// runs its own seal and merge steps asks it where it asks whether the tail is full.
    pub fn settle_due(&self, conn: &Connection) -> Result<bool> {
        // both are counted up to their limit, so a poll of an index with little to do stays cheap
        let left = self.log_floor.load(Ordering::Relaxed);
        let cap = (self.kept_rows() as u64).max(left.saturating_mul(2));
        let entries: i64 = conn.query_row(
            &format!(
                "SELECT count(*) FROM (SELECT 1 FROM {} LIMIT ?1)",
                self.t_log
            ),
            [cap.saturating_add(1).min(i64::MAX as u64) as i64],
            |r| r.get(0),
        )?;
        // a seal or another handle's settle has made the log shorter than what was left
        self.log_floor.fetch_min(entries as u64, Ordering::Relaxed);
        let long = entries as u64 > cap;
        if long || self.host.is_none() {
            return Ok(long);
        }
        // the host rows are looked up only when enough marks are there
        let limit = self.cfg.tail_limit as usize;
        let marks: i64 = conn.query_row(
            &format!(
                "SELECT count(*) FROM (SELECT 1 FROM {} WHERE seg = 0 LIMIT ?1)",
                self.t_del
            ),
            [limit as i64],
            |r| r.get(0),
        )?;
        Ok(marks as usize >= limit && self.gone_marks(conn)?.len() >= limit)
    }

    /// Cuts the change log to the entries that are needed and, over a host column, turns the `seg = 0` marks of host rows that are gone
    /// into marks on the segments that hold a copy, in one short publish that seals nothing (updates of the same few rows, or a workload of
    /// deletes only, fill no tail, so no seal is due). `maintain` calls it when [`SqliteIndex::settle_due`] says so. It changes no row that
    /// a search returns and moves no `version`, so a plan of a seal or a merge that is being built stays valid. It gives changed marks a new
    /// token, and replaces the `stamp` when an id left the log, so that every reader reads the whole log once. True when it changed anything.
    pub fn settle(&self, conn: &Connection) -> Result<bool> {
        self.check_stop("start")?;
        let mut stop = || self.stopped("settle");
        let ahead = self.gone_ahead(conn, &mut stop)?;
        let _no_checkpoint = NoAutoCheckpoint::new(conn)?;
        self.noted(conn, || atomically_unless(conn, || {
            self.check_instance(conn)?;
            self.check_stop("settle")?;
            let gone = self.gone_now(conn, ahead)?;
            if !gone.is_empty() {
                let Some(segments) = self.segments(conn, &mut stop)? else {
                    return Err(SqliteError::Stopped);
                };
                self.settle_gone(conn, &segments, &gone, &mut stop)?;
                self.new_marks_token(conn)?;
            }
            self.check_stop("settle")?;
            let (superseded, left) = self.cut_log(conn)?;
            self.check_stop("settle")?;
            // changed marks need a new `stamp` too: a search reads no mark of a segment again while it stands
            if left > 0 || !gone.is_empty() {
                let stamped = conn.execute(
                    &format!(
                        "UPDATE {} SET stamp = random() WHERE k = 1",
                        self.t_manifest
                    ),
                    [],
                )?;
                if stamped != 1 {
                    return Err(Error::Argument(format!(
                        "the new stamp was not stored (a trigger of the host on `{}` ignored it): the change is refused",
                        self.t_manifest
                    ))
                    .into());
                }
            }
            // a hint for `settle_due` only: after a rollback it is at most too low, and a settle comes early
            let entries: i64 =
                conn.query_row(&format!("SELECT count(*) FROM {}", self.t_log), [], |r| {
                    r.get(0)
                })?;
            self.log_floor.store(entries as u64, Ordering::Relaxed);
            let changed = !gone.is_empty() || superseded + left > 0;
            if changed {
                kill_point!("settle.end");
            }
            Ok(changed)
        }))
    }

    /// Seals the tail into a segment (`prepare_seal` and `publish`, on this connection). False when the tail is empty.
    pub fn seal(&self, conn: &Connection) -> Result<bool> {
        match self.prepare_seal(conn)? {
            Some(plan) => {
                self.check_stop("publish")?;
                self.publish(conn, &plan)
            }
            None => Ok(false),
        }
    }

    /// Writes the image of segment `seg` as parts of `(seg, part, bytes)`, in the caller's transaction. A part is at most `PART_BYTES` and at
    /// most half of the connection's `SQLITE_LIMIT_LENGTH`, so no value is longer than the limit whatever the size of the image.
    fn write_image(
        &self,
        conn: &Connection,
        seg: i64,
        segment: &Segment,
        step: &str,
    ) -> Result<()> {
        self.write_parts(conn, seg, segment, PART_BYTES, None, step)
            .map(|_| ())
    }

    /// The staged bytes since the last checkpoint of the staging, `n` more: a PASSIVE one every `STAGE_CHECKPOINT_BYTES`, so that the WAL
    /// does not grow to the size of what is staged and a commit of the host never has to flush all of it (issue #745)
    fn staged_bytes(&self, conn: &Connection, since: &mut usize, n: usize) -> Result<()> {
        *since += n;
        if *since >= STAGE_CHECKPOINT_BYTES.load(Ordering::Relaxed) {
            self.checkpoint_wal(conn)?;
            *since = 0;
        }
        Ok(())
    }

    /// Names the chunks of codes of segment `seg` in `<name>_tv_ref`, and writes those that the database does not hold.
    ///
    /// A chunk row is never changed, and every commit leaves each chunk row named by a ref row, or free to be deleted. So a chunk
    /// that the database has (`ChunkTag`, and all its bytes) is named in the one statement that checks that it is there, and a new chunk
    /// gets its ref row in the transaction that makes its first part.
    fn write_chunks(
        &self,
        conn: &Connection,
        seg: i64,
        codes: &Rows<i8>,
        mut staging: Option<&mut usize>,
        _step: &str,
    ) -> Result<Vec<Stored>> {
        let limit = conn.limit(Limit::SQLITE_LIMIT_LENGTH)?.max(2) as usize;
        let cap = STAGE_BYTES.min(limit / 2);
        let staged = staging.is_some();
        // one write of the staging, paced and in a transaction of its own; inside a publish it is part of the publish
        let one = |write: &mut dyn FnMut() -> Result<usize>| -> Result<usize> {
            if staged {
                let stop = || self.stopped("stage");
                self.paced(&stop, write)
            } else {
                write()
            }
        };
        let dropped = || -> SqliteError {
            Error::Argument(
                "this handle belongs to an index that was dropped and made again: open the index again".into(),
            )
            .into()
        };
        let (r, c, m) = (&self.t_ref, &self.t_chunk, &self.t_manifest);
        let mut name_kept = conn.prepare_cached(&format!(
            "INSERT INTO {r} (seg, k, chunk) SELECT ?1, ?2, ?3 WHERE (SELECT total(length(bytes)) FROM {c} WHERE id = ?3 AND uid = ?4) = ?5 AND (SELECT instance FROM {m} WHERE k = 1) = ?6"
        ))?;
        let mut name_new = conn.prepare_cached(&format!(
            "INSERT INTO {r} (seg, k, chunk) VALUES (?1, ?2, ?3)"
        ))?;
        let mut first = conn.prepare_cached(&format!(
            "INSERT INTO {c} (id, part, uid, bytes) VALUES (?1, 0, ?2, ?3)"
        ))?;
        // a further part only while the ref row of the chunk is there: a cleanup of another handle may have taken both
        let mut further = conn.prepare_cached(&format!(
            "INSERT INTO {c} (id, part, uid, bytes) SELECT ?1, ?2, ?3, ?4 WHERE EXISTS (SELECT 1 FROM {r} WHERE seg = ?5 AND k = ?6 AND chunk = ?1) AND (SELECT instance FROM {m} WHERE k = 1) = ?7"
        ))?;
        let mut copies = Vec::with_capacity(codes.chunks().len());
        for (k, chunk) in codes.chunks().enumerate() {
            let bytes = code_bytes(chunk);
            let k_sql = k as i64;
            if let Some(copy) = codes.stored(k)
                && one(&mut || {
                    Ok(name_kept.execute(params![
                        seg,
                        k_sql,
                        copy.tag.id,
                        copy.tag.uid,
                        copy.rows as i64 * codes.width() as i64,
                        self.instance
                    ])?)
                })? == 1
            {
                copies.push(copy);
                kill_point!("{_step}.chunk_kept.{k}");
                continue;
            }
            let (head, rest) = bytes.split_at(bytes.len().min(cap));
            let mut tag = None;
            one(&mut || {
                atomically(conn, || {
                    let (id, uid): (i64, i64) = conn
                        .query_row(
                            &format!(
                                "UPDATE {m} SET next_chunk = next_chunk + 1 WHERE k = 1 AND instance = ?1 RETURNING next_chunk - 1, random()"
                            ),
                            [self.instance],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()?
                        .ok_or_else(dropped)?;
                    one_row(first.execute(params![id, uid, head])?, &self.t_chunk)?;
                    one_row(name_new.execute(params![seg, k_sql, id])?, &self.t_ref)?;
                    tag = Some(ChunkTag { id, uid });
                    Ok(1)
                })
            })?;
            let tag = tag.expect("set by the transaction that succeeded");
            kill_point!("{_step}.chunk_first.{k}");
            if let Some(since) = staging.as_deref_mut() {
                self.staged_bytes(conn, since, head.len())?;
            }
            for (p, part) in rest.chunks(cap).enumerate() {
                let written = one(&mut || {
                    Ok(further.execute(params![
                        tag.id,
                        p as i64 + 1,
                        tag.uid,
                        part,
                        seg,
                        k_sql,
                        self.instance
                    ])?)
                })?;
                // a staging that lost its chunk to another handle's cleanup is refused by its publish (`staged_intact`)
                if !staged {
                    one_row(written, &self.t_chunk)?;
                }
                if let Some(since) = staging.as_deref_mut() {
                    self.staged_bytes(conn, since, part.len())?;
                }
            }
            // only now: a copy stands for a whole chunk
            let copy = Stored {
                tag,
                rows: (chunk.len() / codes.width()) as u32,
                crc: crc32c(bytes),
                held: None,
            };
            codes.set_stored(k, copy.clone());
            copies.push(copy);
            kill_point!("{_step}.chunk.{k}");
        }
        Ok(copies)
    }

    /// The chunks of codes (`write_chunks`) and the parts of `write_image`, made from the segment one at a time (no image of the whole is held), each at most `cap` bytes (and at most half of the connection's value limit); returns the number of parts and their bytes.
    /// `staging` is `Some` for a staged image (written only while the manifest still has this handle's instance), holding the staged bytes
    /// since the last checkpoint of the staging (see `STAGE_CHECKPOINT_BYTES`). `step` names the kill points of the tests.
    fn write_parts(
        &self,
        conn: &Connection,
        seg: i64,
        segment: &Segment,
        cap: usize,
        mut staging: Option<&mut usize>,
        _step: &str,
    ) -> Result<Written> {
        let limit = conn.limit(Limit::SQLITE_LIMIT_LENGTH)?.max(2) as usize;
        let part = cap.min(limit / 2);
        let copies = match &segment.sq8 {
            Some(q) => self.write_chunks(conn, seg, &q.codes, staging.as_deref_mut(), _step)?,
            None => Vec::new(),
        };
        // a staged part is written only while the manifest still has this handle's instance: an index dropped and made again under the
        // same name must not get the bytes of an old plan
        let mut st = conn.prepare_cached(&if staging.is_some() {
            format!(
                "INSERT INTO {i} (seg, part, bytes) SELECT ?1, ?2, ?3 WHERE (SELECT instance FROM {m} WHERE k = 1) = ?4",
                i = self.t_img,
                m = self.t_manifest
            )
        } else {
            format!(
                "INSERT INTO {} (seg, part, bytes) VALUES (?1, ?2, ?3)",
                self.t_img
            )
        })?;
        let mut parts = 0;
        let mut total = 0;
        let mut put = |bytes: &[u8]| -> Result<()> {
            let k = parts;
            if staging.is_some() {
                let stop = || self.stopped("stage");
                let written = self.paced(&stop, || {
                    Ok(st.execute(params![seg, k, bytes, self.instance])?)
                })?;
                if written != 1 {
                    return Err(Error::Argument(
                        "this handle belongs to an index that was dropped and made again: open the index again".into(),
                    )
                    .into());
                }
            } else {
                one_row(st.execute(params![seg, k, bytes])?, &self.t_img)?;
            }
            kill_point!("{_step}.image_part.{k}");
            parts += 1;
            total += bytes.len() as i64;
            if let Some(since) = staging.as_deref_mut() {
                self.staged_bytes(conn, since, bytes.len())?;
            }
            Ok(())
        };
        // the bytes come in chunks of any length; a part is filled from them and written when it is full
        let mut buf = Vec::with_capacity(part.min(segment.info().file_length as usize));
        segment.emit_image_chunked(&copies, |mut chunk| {
            while !chunk.is_empty() {
                let (now, rest) = chunk.split_at(chunk.len().min(part - buf.len()));
                buf.extend_from_slice(now);
                chunk = rest;
                if buf.len() == part {
                    put(&buf)?;
                    buf.clear();
                }
            }
            Ok::<(), crate::sqlite::SqliteError>(())
        })?;
        if !buf.is_empty() {
            put(&buf)?;
        }
        let width = segment.sq8.as_ref().map_or(0, |q| q.codes.width() as i64);
        Ok(Written {
            parts,
            bytes: total,
            chunks: copies.len() as i64,
            codes: copies.iter().map(|c| c.rows as i64 * width).sum(),
        })
    }

    /// the version of the manifest moves by one (the part of the bump that a publish of a staged image does; the ids were taken at the staging)
    fn bump_version(&self, conn: &Connection) -> Result<bool> {
        // a statement that a host trigger turned into a no-op changed no row: the publish is refused
        Ok(conn.execute(
            &format!(
                "UPDATE {} SET version = version + 1, stamp = random() WHERE k = 1",
                self.t_manifest
            ),
            [],
        )? == 1)
    }

    /// whether the staged image is all in the database: the rows and their total length (the length of a value is read from its header,
    /// so this reads no image bytes)
    fn staged_intact(&self, conn: &Connection, staged: &Staged) -> Result<bool> {
        let (parts, bytes): (i64, i64) = conn.query_row(
            &format!(
                "SELECT count(*), coalesce(sum(length(bytes)), 0) FROM {} WHERE seg = ?1",
                self.t_img
            ),
            [staged.seg],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        // the ref rows of the staged segment keep their chunks, so all chunks being named and whole is all chunks being there
        let (chunks, codes): (i64, i64) = conn.query_row(
            &format!(
                "SELECT count(DISTINCT r.k), coalesce(sum(length(c.bytes)), 0) FROM {r} AS r JOIN {c} AS c ON c.id = r.chunk WHERE r.seg = ?1",
                r = self.t_ref,
                c = self.t_chunk
            ),
            [staged.seg],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let w = &staged.written;
        Ok(parts > 0
            && parts == w.parts
            && bytes == w.bytes
            && chunks == w.chunks
            && codes == w.codes)
    }

    /// Takes `n` segment ids in a write transaction of its own and returns the first. Nothing a search reads changes (no `version`, no
    /// `stamp`), and the ids stay taken whatever becomes of the plan that holds them.
    fn reserve_ids(&self, conn: &Connection, n: i64) -> Result<i64> {
        self.check_instance(conn)?;
        Ok(conn.query_row(
            &format!(
                "UPDATE {} SET next_seg = next_seg + ?1 WHERE k = 1 RETURNING next_seg - ?1",
                self.t_manifest
            ),
            [n],
            |r| r.get(0),
        )?)
    }

    /// Takes `n` ids for a staging, enters them in `live_stages`, and deletes the images that nothing can still be waiting for. Returns the first id
    /// and what keeps the ids entered.
    fn begin_stage(&self, conn: &Connection, n: i64) -> Result<(i64, Arc<LiveStage>)> {
        let (first, held, live) = self.paced(&|| false, || {
            let _order = self.stage_order.lock().unwrap_or_else(|p| p.into_inner());
            let first = self.reserve_ids(conn, n)?;
            let live: Vec<i64> = self
                .live_stages
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .iter()
                .copied()
                .collect();
            Ok((
                first,
                LiveStage::new(&self.live_stages, first..first + n),
                live,
            ))
        })?;
        let stop = || self.stopped("stage");
        self.delete_unnamed_images(conn, first, &live, &[], &stop)?;
        Ok((first, held))
    }

    /// Deletes images that no segment names and that no publish can still be waiting for: the ones under an id below `below` that no plan
    /// of this handle holds (a plan that was killed, refused, or dropped, and the inputs of a merge whose cleanup did not finish), and the
    /// images of `merged`, the inputs that a publish has just taken out, whoever holds their ids. A staging of another handle that is still
    /// in progress under an older id loses its rows and its publish is refused (`staged_intact`), so the caller plans again. Four parts a
    /// statement, each a transaction of its own; `Stopped` when `stop` says so before one. They are paced (`paced`).
    ///
    /// The ref rows of those segments go by the same rule, and after them every chunk row that no ref row names: whoever wrote it, nothing
    /// can name it again without the statement that checks that it is still whole (`write_chunks`).
    fn delete_unnamed_images(
        &self,
        conn: &Connection,
        below: i64,
        live: &[i64],
        merged: &[i64],
        stop: &dyn Fn() -> bool,
    ) -> Result<()> {
        // a masked column reads as NULL: no chunk would seem to be named, and every chunk would be deleted
        let why = "a cleanup that cannot read which chunk a segment names would delete the chunks of live segments";
        require_readable(conn, &self.t_ref, "chunk", why)?;
        require_readable(conn, &self.t_chunk, "id", why)?;
        let list = |ids: &[i64]| ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        // `unnamed_image`: no segment names the rows, and no grown segment has its image under them
        let dead = format!(
            "{unnamed} AND (seg IN ({merged}) OR (seg NOT IN ({live}) AND seg < ?1))",
            unnamed = self.unnamed_image(conn)?,
            merged = list(merged),
            live = list(live),
        );
        let ours = format!(
            "(SELECT instance FROM {} WHERE k = 1) = ?2",
            self.t_manifest
        );
        let images = format!(
            "DELETE FROM {i} WHERE rowid IN (SELECT rowid FROM {i} WHERE {dead} LIMIT 4) AND {ours}",
            i = self.t_img
        );
        let refs = format!(
            "DELETE FROM {r} WHERE (seg, k) IN (SELECT seg, k FROM {r} WHERE {dead} LIMIT 256) AND {ours}",
            r = self.t_ref
        );
        let chunks = format!(
            "DELETE FROM {c} WHERE rowid IN (SELECT c.rowid FROM {c} AS c WHERE c.id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM {r} AS r WHERE r.chunk = c.id) AND NOT EXISTS (SELECT 1 FROM {r} AS r WHERE r.chunk IS NULL) LIMIT 4) AND {ours}",
            c = self.t_chunk,
            r = self.t_ref
        );
        // one paced write of the first of the three that has something left, so that a cleanup with nothing to do is one step
        let sqls = [images, refs, chunks];
        loop {
            let n = self.paced(stop, || {
                let start = Instant::now();
                let mut n = 0;
                for sql in &sqls {
                    n = conn.execute(sql, params![below, self.instance])?;
                    if n > 0 {
                        break;
                    }
                }
                self.cleanup_longest_ns
                    .fetch_max(start.elapsed().as_nanos() as u64, Ordering::Relaxed);
                Ok(n)
            })?;
            if n == 0 {
                return self.drop_deltas(conn);
            }
        }
    }

    /// Writes the image of `plan` to the database now, before `publish`, in transactions of at most `STAGE_BYTES` each, so that the publish
    /// transaction carries no image bytes (issue #735). The ids are taken first; a kill or a refused publish leaves rows that no segment
    /// names, which the next staging deletes, and a search never reads them. Then the WAL is checkpointed (PASSIVE) here, so that neither the
    /// publish nor a commit of the host pays for it. The parts are made from the plan's segment, so no image of the whole is held.
    ///
    /// Returns false, with nothing done, when the connection is inside a transaction (the staging would join it and be rolled back with
    /// it): `publish` then writes the image itself, as before. Call it outside a transaction.
    pub fn stage_seal(&self, conn: &Connection, plan: &mut SealPlan) -> Result<bool> {
        if plan.source != self.t_vec || plan.instance != self.instance {
            return Err(
                Error::Argument("this plan was not built by this index handle".into()).into(),
            );
        }
        self.check_stop("start")?;
        // a growth is published as its delta, which is small: there is no image to stage
        if plan.staged.is_some() || plan.growth.is_some() {
            return Ok(true);
        }
        if !conn.is_autocommit() {
            return Ok(false);
        }
        let guard = NoAutoCheckpoint::new(conn)?;
        let (seg, live) = self.begin_stage(conn, 1)?;
        kill_point!("stage.reserved");
        let written =
            self.write_parts(conn, seg, &plan.segment, STAGE_BYTES, Some(&mut 0), "stage")?;
        kill_point!("stage.done");
        plan.staged = Some(Staged {
            seg,
            written,
            _live: live,
        });
        drop(guard);
        // the image is staged: a stop from here on leaves the checkpoint out and nothing else
        if !self.stopped("checkpoint") {
            self.checkpoint_wal(conn)?;
        }
        Ok(true)
    }

    /// `stage_seal` for the segments of a merge plan (ids taken together, so they are consecutive).
    pub fn stage_merge(&self, conn: &Connection, plan: &mut MergePlan) -> Result<bool> {
        if plan.source != self.t_vec || plan.instance != self.instance {
            return Err(
                Error::Argument("this plan was not built by this index handle".into()).into(),
            );
        }
        self.check_stop("start")?;
        if plan.outputs.is_empty() || plan.outputs.iter().all(|o| o.staged.is_some()) {
            return Ok(!plan.outputs.is_empty());
        }
        if !conn.is_autocommit() {
            return Ok(false);
        }
        let guard = NoAutoCheckpoint::new(conn)?;
        let (first, live) = self.begin_stage(conn, plan.outputs.len() as i64)?;
        kill_point!("stage.reserved");
        // no output is marked as staged until every one is: an error on a later output must leave the plan as it was
        let mut staged = Vec::with_capacity(plan.outputs.len());
        let mut since_checkpoint = 0;
        for (k, out) in plan.outputs.iter().enumerate() {
            let seg = first + k as i64;
            let written = self.write_parts(
                conn,
                seg,
                &out.segment,
                STAGE_BYTES,
                Some(&mut since_checkpoint),
                "stage",
            )?;
            staged.push(Staged {
                seg,
                written,
                _live: Arc::clone(&live),
            });
        }
        for (out, st) in plan.outputs.iter_mut().zip(staged) {
            out.staged = Some(st);
        }
        kill_point!("stage.done");
        drop(guard);
        if !self.stopped("checkpoint") {
            self.checkpoint_wal(conn)?;
        }
        Ok(true)
    }

    /// The segment `id` as its image and its chunks of codes make it.
    fn load_segment(&self, conn: &Connection, id: i64) -> Result<Segment> {
        let image = self.read_image(conn, id)?;
        let chunks = self.read_chunks(conn, id)?;
        Ok(Segment::from_hosted_image(
            image,
            std::path::Path::new(&format!("<segment {id} of the database>")),
            self.order,
            chunks,
        )?)
    }

    /// The chunks of codes of segment `seg`, in their order, each with the tag under which a later publish can name it again.
    fn read_chunks(&self, conn: &Connection, seg: i64) -> Result<Vec<(Vec<u8>, ChunkTag)>> {
        // the size of each chunk first (read from the value headers), so that each is allocated once
        let sizes: Vec<(i64, i64, i64)> = conn
            .prepare_cached(&format!(
                "SELECT r.chunk, c.uid, sum(length(c.bytes)) FROM {r} AS r JOIN {c} AS c ON c.id = r.chunk WHERE r.seg = ?1 GROUP BY r.k ORDER BY r.k",
                r = self.t_ref,
                c = self.t_chunk
            ))?
            .query_map([seg], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<std::result::Result<_, _>>()?;
        let mut st = conn.prepare_cached(&format!(
            "SELECT bytes FROM {} WHERE id = ?1 ORDER BY part",
            self.t_chunk
        ))?;
        let mut out = Vec::with_capacity(sizes.len());
        for (id, uid, len) in sizes {
            let mut bytes = Vec::with_capacity(len.max(0) as usize);
            let mut rows = st.query([id])?;
            while let Some(r) = rows.next()? {
                bytes.extend_from_slice(r.get_ref(0)?.as_blob().map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Null,
                        Box::new(e),
                    )
                })?);
            }
            out.push((bytes, ChunkTag { id, uid }));
        }
        Ok(out)
    }

    /// The segment `id` of a search or a merge, checked against the mode of the index.
    fn parse_image(&self, conn: &Connection, id: i64) -> Result<Arc<Segment>> {
        let s = Arc::new(self.load_segment(conn, id)?);
        if s.info().external != self.external() || s.info().sq8_only != self.cfg.graph.sq8_only {
            return Err(Error::corrupt(
                "VEC",
                format!("segment {id} does not match the mode of the index (own vectors, the host column or codes only)"),
            )
            .into());
        }
        Ok(s)
    }

    /// The segment that a publish handed over for `(id, uid)`, removed from the hand-over list (see `Handed`).
    fn take_handed(&self, id: i64, uid: i64) -> Option<Arc<Segment>> {
        let mut handed = self.handed.lock().unwrap_or_else(|p| p.into_inner());
        let Handed { merge, seal } = &mut *handed;
        for list in [merge, seal] {
            if let Some(k) = list.iter().position(|e| e.0 == id && e.1 == uid) {
                return Some(list.swap_remove(k).2);
            }
        }
        None
    }

    /// Hands the segments of a publish that has committed (or is part of the host's open transaction) to the handle: `made` are
    /// `(id, uid, segment)`. What an earlier publish of the same kind left untaken is dropped, so at most one publish's segments are held per
    /// kind. A segment that a search has already read from the database (it is in `cache` under that `uid`) is not kept twice.
    fn hand_over(&self, merge: bool, made: Vec<(i64, i64, Arc<Segment>)>) {
        let cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        let mut handed = self.handed.lock().unwrap_or_else(|p| p.into_inner());
        let list = if merge {
            &mut handed.merge
        } else {
            &mut handed.seal
        };
        list.clear();
        list.extend(
            made.into_iter()
                .filter(|(id, uid, _)| cache.get(id).is_none_or(|c| c.uid != *uid))
                .take(HANDED_MAX),
        );
    }

    /// The cleanup after a merge: deletes the image rows of the segments `merged`, which the publish has taken out of `<name>_tv_seg`, and
    /// whatever else under a lower id than the newest of them no segment names and no plan of this handle holds (what an earlier cleanup
    /// left), in statements of four parts, each a
    /// transaction of its own, so that a writer of the host gets the lock between them (issue #745). A segment that is back (a rolled back
    /// publish) keeps its image. Call it on an idle connection. The cleanup is best effort and ends quietly on any error (a lock held by
    /// another writer, a full disk, an I/O error) and on a stop: the merge has committed and must not be reported as failed. No image is
    /// left for good: the next staging, or the cleanup of a later merge of a newer segment, deletes it, and a staging returns its errors.
    fn clean_after_merge(&self, conn: &Connection, merged: &[i64]) {
        // a test comes here between the commit of the publish and the cleanup; nothing stops here
        let _ = self.stopped("cleanup-start");
        // only ids below the newest input are swept: what another handle is staging now was taken after that segment was published
        let below = merged.iter().copied().max().unwrap_or(0);
        let live: Vec<i64> = self
            .live_stages
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .copied()
            .collect();
        let _guard = NoAutoCheckpoint::new(conn).ok().flatten();
        // a host that stops the maintenance does not wait for the cleanup either
        let stop = || self.stopped("cleanup");
        let _ = self.delete_unnamed_images(conn, below, &live, merged, &stop);
    }

    /// sets the bytes of staged image after which the staging checkpoints the WAL (a test lowers it; the default is 32 MiB). It is
    /// process-wide.
    #[doc(hidden)]
    pub fn set_stage_checkpoint_bytes(bytes: usize) {
        STAGE_CHECKPOINT_BYTES.store(bytes, Ordering::Relaxed);
    }

    /// how many segment images this handle has read from the database: a test of the handover of a new segment reads it
    #[doc(hidden)]
    pub fn image_reads(&self) -> u64 {
        self.image_reads.load(Ordering::Relaxed)
    }

    /// how often this handle has read every mark of gone rows under the write lock: a test of the read ahead of them reads it
    #[doc(hidden)]
    pub fn gone_read_locked(&self) -> u64 {
        self.gone_read_locked.load(Ordering::Relaxed)
    }

    /// the longest statement of a cleanup of images, in nanoseconds, since the last call (a test and the measurement read it)
    #[doc(hidden)]
    pub fn take_cleanup_longest_ns(&self) -> u64 {
        self.cleanup_longest_ns.swap(0, Ordering::Relaxed)
    }

    /// Moves the write-ahead log into the database file without blocking a reader or a writer (`wal_checkpoint(PASSIVE)`), when the
    /// connection is outside a transaction. `maintain` and the staging call it; a host that runs `publish` itself calls it after the
    /// publish, on its background connection, because `publish` turns the automatic checkpoint off for its own length (issue #735).
    pub fn checkpoint_wal(&self, conn: &Connection) -> Result<()> {
        if conn.is_autocommit() {
            conn.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()))?;
        }
        Ok(())
    }

    /// The image of segment `seg`: its parts in order. A one-part image is returned as read, with no copy.
    fn read_image(&self, conn: &Connection, seg: i64) -> Result<Vec<u8>> {
        // the total length first (read from the value headers), so that the image is allocated once: parts of a staged image are small, and
        // growing a vector by them would hold up to twice the image at once
        let total: i64 = conn.query_row(
            &format!(
                "SELECT coalesce(sum(length(bytes)), 0) FROM {} WHERE seg = ?1",
                self.t_img
            ),
            [seg],
            |r| r.get(0),
        )?;
        let mut st = conn.prepare_cached(&format!(
            "SELECT bytes FROM {} WHERE seg = ?1 ORDER BY part",
            self.t_img
        ))?;
        let mut rows = st.query([seg])?;
        let mut image: Vec<u8> = match rows.next()? {
            Some(r) => {
                let first = r.get_ref(0)?.as_blob().map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Null,
                        Box::new(e),
                    )
                })?;
                if first.len() as i64 == total {
                    first.to_vec()
                } else {
                    let mut v = Vec::with_capacity(total.max(0) as usize);
                    v.extend_from_slice(first);
                    v
                }
            }
            None => {
                return Err(
                    Error::corrupt("VEC", format!("segment {seg} has no image rows")).into(),
                );
            }
        };
        while let Some(r) = rows.next()? {
            image.extend_from_slice(r.get_ref(0)?.as_blob().map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    0,
                    rusqlite::types::Type::Null,
                    Box::new(e),
                )
            })?);
        }
        Ok(image)
    }

    /// the segments of the table as of the connection's snapshot, newest first, loaded once each. `stop` is asked before each image read
    /// (a cached segment is not read); `None` when it said true.
    fn segments(
        &self,
        conn: &Connection,
        stop: &mut dyn FnMut() -> bool,
    ) -> Result<Option<Loaded>> {
        let ids: Vec<(i64, i64)> = {
            let mut st = conn.prepare_cached(&format!(
                "SELECT id, uid FROM {} ORDER BY id DESC",
                self.t_seg
            ))?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<std::result::Result<_, _>>()?
        };
        let mut cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        cache.retain(|id, _| ids.iter().any(|i| i.0 == *id));
        let mut out = Vec::with_capacity(ids.len());
        for (id, uid) in ids {
            if cache.get(&id).is_none_or(|c| c.uid != uid) && stop() {
                return Ok(None);
            }
            let segment = self.load_grown(conn, &mut cache, id, uid)?;
            out.push((id, segment));
        }
        Ok(Some(out))
    }

    /// the rows of a segment that a delete or an update hid, as a bit set
    fn hidden_bits(
        &self,
        conn: &Connection,
        seg: i64,
        segment: &Segment,
    ) -> Result<(Vec<u64>, usize)> {
        let mut bits = vec![0u64; segment.info().n.div_ceil(64)];
        let mut count = 0;
        // `seg = 0` marks (host-column mode) hide the id in every segment
        let mut st = conn.prepare_cached(&format!(
            "SELECT id FROM {} WHERE seg = ?1 OR seg = 0",
            self.t_del
        ))?;
        let mut it = st.query([seg])?;
        while let Some(r) = it.next()? {
            self.marks_read.fetch_add(1, Ordering::Relaxed);
            if let Some(row) = segment.row_of(r.get(0)?) {
                if bits[row >> 6] >> (row & 63) & 1 == 0 {
                    count += 1;
                }
                bits[row >> 6] |= 1 << (row & 63);
            }
        }
        Ok((bits, count))
    }

    /// The key under which the marks with `seg > 0` are kept (host-column mode), read in the snapshot of the connection. None when an
    /// authorizer of the connection denies or masks the token: a search needs only `seg` and `id` of the marks, so it then reads all of them
    fn marks_key(&self, conn: &Connection) -> Result<Option<MarksKey>> {
        let token: Option<Option<i64>> = match conn
            .prepare_cached(&format!(
                "SELECT ver FROM {} WHERE seg = ?1 AND id = 0",
                self.t_del
            ))
            .and_then(|mut st| st.query_row([MARKS_TOKEN], |r| r.get(0)))
            .optional()
        {
            Ok(Some(None)) => return Ok(None),
            Ok(token) => token,
            Err(rusqlite::Error::SqliteFailure(e, _))
                if e.code == rusqlite::ErrorCode::AuthorizationForStatementDenied =>
            {
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        };
        let mut st = conn.prepare_cached(&format!(
            "SELECT id, uid FROM {} ORDER BY id DESC",
            self.t_seg
        ))?;
        let segments = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<std::result::Result<_, _>>()?;
        Ok(Some(MarksKey {
            instance: self.instance_in(conn)?,
            token: token.flatten(),
            segments,
        }))
    }

    /// Gives the marks a new token (host-column mode), in the transaction of every call that writes or removes a mark with `seg > 0`: a
    /// publish, a merge, a settle. The kept hidden rows of the segments are then read again by the next search.
    fn new_marks_token(&self, conn: &Connection) -> Result<()> {
        if self.host.is_some() {
            let written = conn.execute(
                &format!(
                    "INSERT INTO {} (seg, id, ver) VALUES (?1, 0, random()) ON CONFLICT (seg, id) DO UPDATE SET ver = excluded.ver",
                    self.t_del
                ),
                [MARKS_TOKEN],
            )?;
            // a host trigger that ignores the write would leave the old token, and a search would keep bits that the publish made stale
            if written != 1 {
                return Err(Error::Argument(format!(
                    "the token of the marks was not stored (a trigger of the host on `{}` ignored it): the change is refused",
                    self.t_del
                ))
                .into());
            }
        }
        Ok(())
    }

    /// The hidden rows of every segment, as `hidden_bits` gives them, for a search of an index over a host column. The marks with `seg > 0`
    /// change only in a publish, so their bits are kept in the handle under `marks_key` and read again only when the key is another one.
    /// What changed since is the ids of the change log: those of the entries after the last search's are applied to the bits that it left
    /// (see `KeptChanged`), and no mark with `seg = 0` is listed.
    fn hidden_all(
        &self,
        conn: &Connection,
        segments: &Loaded,
        memo: &mut LogMemo,
    ) -> Result<(HiddenRows, Option<MarksKey>)> {
        if let Some(key) = self.marks_key(conn)?
            && let Some(hidden) = self.hidden_since(conn, segments, key.clone(), memo)?
        {
            return Ok((hidden, Some(key)));
        }
        let each = segments
            .iter()
            .map(|(id, segment)| self.hidden_bits(conn, *id, segment));
        Ok((each.collect::<Result<_>>()?, None))
    }

    /// `hidden_all` for the marks that `key` names; `None` when the connection may not read the change log
    fn hidden_since(
        &self,
        conn: &Connection,
        segments: &Loaded,
        key: MarksKey,
        memo: &mut LogMemo,
    ) -> Result<Option<HiddenRows>> {
        let kept = {
            let k = self.kept_marks.lock().unwrap_or_else(|p| p.into_inner());
            k.as_ref()
                .filter(|(have, _)| *have == key)
                .map(|(_, b)| Arc::clone(b))
        };
        let base = match kept {
            Some(b) => b,
            None => {
                let mut bits: MarkBits = segments
                    .iter()
                    .map(|(id, s)| (*id, vec![0u64; s.info().n.div_ceil(64)]))
                    .collect();
                let mut st =
                    conn.prepare(&format!("SELECT seg, id FROM {} WHERE seg > 0", self.t_del))?;
                let mut it = st.query([])?;
                while let Some(r) = it.next()? {
                    self.marks_read.fetch_add(1, Ordering::Relaxed);
                    let seg: i64 = r.get(0)?;
                    if let Some((_, segment)) = segments.iter().find(|(s, _)| *s == seg)
                        && let Some(row) = segment.row_of(r.get(1)?)
                    {
                        bits.get_mut(&seg).unwrap()[row >> 6] |= 1 << (row & 63);
                    }
                }
                let bits = Arc::new(bits);
                *self.kept_marks.lock().unwrap_or_else(|p| p.into_inner()) =
                    Some((key.clone(), Arc::clone(&bits)));
                bits
            }
        };
        // taken out and put back, so that no search waits for the work of another: one that finds nothing kept starts from `base`
        let slot = || self.kept_changed.lock().unwrap_or_else(|p| p.into_inner());
        let taken = slot().take().filter(|k| k.key == key);
        let from = taken.as_ref().and_then(|k| k.at);
        let Some(log) = self.read_log(conn, from, memo)? else {
            return Ok(None);
        };
        let mut kept = taken.filter(|_| !log.whole).unwrap_or_else(|| KeptChanged {
            key,
            at: None,
            bits: (*base).clone(),
        });
        self.marks_read
            .fetch_add(log.changed.len() as u64, Ordering::Relaxed);
        for &(changed, _) in &log.changed {
            for (id, segment) in segments {
                if let Some(row) = segment.row_of(changed) {
                    kept.bits.get_mut(id).unwrap()[row >> 6] |= 1 << (row & 63);
                }
            }
        }
        kept.at = log.head;
        let hidden = (segments.iter())
            .map(|(id, _)| {
                let bits = kept.bits[id].clone();
                let count = bits.iter().map(|w| w.count_ones() as usize).sum();
                (bits, count)
            })
            .collect();
        *slot() = Some(kept);
        Ok(Some(hidden))
    }

    /// The top `k` of the segments and the tail, best first. The tail is scanned exactly, so a row is found at once, in the transaction that
    /// wrote it. In host-column mode the candidates of the segments are rescored from the host column, in the same snapshot.
    pub fn search(
        &self,
        conn: &Connection,
        query: &[f32],
        params: &SearchParams<'_>,
        scratch: &mut Scratch,
    ) -> Result<Vec<Hit>> {
        #[cfg(feature = "search-profile")]
        profile::start();
        params.check(query, self.dim)?;
        if params.k == 0 {
            return Ok(Vec::new());
        }
        let ef = params.ef.max(params.k);
        scratch.poll_reset();
        if scratch.poll_now(params.context) {
            return Err(cancelled(Vec::new(), params).into());
        }
        // the codes-only mode scores every sealed row on its codes: no rescore, no host read for the segments
        let host_rows = self
            .host
            .as_ref()
            .filter(|_| self.external())
            .map(|h| HostRows {
                conn,
                sql: format!("SELECT {} FROM {} WHERE {} = ?1", h.col, h.table, h.id),
                prec: h.prec,
                error: RefCell::new(None),
            });
        let params = match &host_rows {
            Some(rows) => params.vectors(rows),
            None => *params,
        };
        // the reads of the tail, the segments and the tombstones share one snapshot: a commit of another connection between them could hide a
        // segment row whose replacement the tail read missed
        let lists = if self.external() {
            // the rescore reads the host rows, so the whole search stays in the snapshot
            reading(conn, || {
                let snap = self.snapshot(conn, &params, scratch)?;
                self.answer(&snap, query, &params, ef, scratch, host_rows.as_ref())
            })?
        } else {
            // everything that the walk needs is read first and the savepoint is released: the walk and the filter callbacks run with no
            // read lock held
            let snap = reading(conn, || self.snapshot(conn, &params, scratch))?;
            self.answer(&snap, query, &params, ef, scratch, None)?
        };
        #[cfg(feature = "search-profile")]
        profile::finish();
        Ok(merge(lists, params.k))
    }
}

/// what a search reads of one snapshot: the tail rows, the segments, and the rows of each segment that a mark hides
struct Snapshot {
    /// the tail, the rows scanned exactly; `None` when it is empty
    tail: Option<TailView>,
    /// the rows of the tail
    tail_rows: usize,
    segments: Loaded,
    hidden: HiddenRows,
    /// what names the marks of the segments (host-column mode)
    marks: Option<MarksKey>,
}

impl SqliteIndex {
    /// how many merges of this process have read their rows as fp16 (the other ones read an fp32 array): a test of the fallback reads it
    #[doc(hidden)]
    pub fn half_merge_reads() -> u64 {
        HALF_MERGE_READS.load(Ordering::Relaxed)
    }

    /// how many searches of this handle read the tail, the marks and the segments, and did not take what the last one kept: a test of
    /// the cache reads it
    #[doc(hidden)]
    pub fn snapshot_reads(&self) -> u64 {
        self.snapshot_reads.load(Ordering::Relaxed)
    }

    /// how many of `snapshot_reads` read only the rows that the change log names, because no publish came between: a test of what a search
    /// skips reads it
    #[doc(hidden)]
    pub fn changed_reads(&self) -> u64 {
        self.changed_reads.load(Ordering::Relaxed)
    }

    /// how many marks of `<name>_tv_del` and ids of the change log the snapshots of this handle have read for the hidden rows: a test of
    /// the cost of a search after a change reads it
    #[doc(hidden)]
    pub fn marks_read(&self) -> u64 {
        self.marks_read.load(Ordering::Relaxed)
    }

    /// how many vectors of tail rows the searches of this handle have read from the database: a test of the cost of a search after a
    /// write reads it
    #[doc(hidden)]
    pub fn tail_vectors_read(&self) -> u64 {
        self.tail_vectors_read.load(Ordering::Relaxed)
    }

    /// What the change log of the connection's snapshot holds after the entry `from`, or the whole of it when that entry is not there.
    /// `None`: the connection may not read the log (an authorizer denies or masks it).
    fn read_log(
        &self,
        conn: &Connection,
        from: Option<LogPos>,
        memo: &mut LogMemo,
    ) -> Result<Option<Arc<LogRead>>> {
        if let Some((at, read)) = memo
            && *at == from
        {
            return Ok(Some(Arc::clone(read)));
        }
        let entries = |first: Option<i64>| -> rusqlite::Result<Vec<(i64, i64, i64)>> {
            // the whole log is read with no condition: a masked `seq` is NULL, which no condition finds, and the log would look empty
            let from = first.map_or("", |_| "WHERE seq >= ?1");
            conn.prepare_cached(&format!(
                "SELECT seq, id, token FROM {} {from} ORDER BY seq",
                self.t_log
            ))?
            .query_map(rusqlite::params_from_iter(first), |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect()
        };
        let read = || -> rusqlite::Result<LogRead> {
            if let Some((seq, token)) = from {
                let tail = entries(Some(seq))?;
                // the very entry that the reader stopped at: all before it is what the reader has seen
                if tail.first().is_some_and(|e| e.0 == seq && e.2 == token) {
                    return Ok(LogRead::of(false, &tail[1..], from));
                }
            }
            Ok(LogRead::of(true, &entries(None)?, None))
        };
        match read() {
            Ok(read) => {
                let read = Arc::new(read);
                *memo = Some((from, Arc::clone(&read)));
                Ok(Some(read))
            }
            Err(rusqlite::Error::InvalidColumnType(..)) => Ok(None),
            Err(rusqlite::Error::SqliteFailure(e, _))
                if e.code == rusqlite::ErrorCode::AuthorizationForStatementDenied =>
            {
                Ok(None)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// The tail of the connection's snapshot, every vector read from the database. `listed` is the whole change log, for a list that is
    /// kept. The second value is whether the log names every row that was read.
    fn read_whole_tail(
        &self,
        conn: &Connection,
        params: &SearchParams<'_>,
        scratch: &mut Scratch,
        listed: &[(i64, i64)],
    ) -> Result<(TailRows, bool)> {
        let (id, v, from) = self.tail_part();
        let mut st = conn.prepare(&format!("SELECT {id}, {v} {from}"))?;
        let mut it = st.query([])?;
        let mut writer = TailWriter::new(self.dim, self.metric, Quant::None, self.kernel);
        let mut logged = true;
        let mut v = vec![0.0f32; self.dim];
        while let Some(r) = it.next()? {
            if scratch.poll_before(params.context, 1) {
                return Err(cancelled(Vec::new(), params).into());
            }
            let id: i64 = r.get(0)?;
            let blob = r.get_ref(1)?.as_blob().map_err(rusqlite::Error::from)?;
            vector_into(blob, self.host_precision(), &mut v)?;
            normalize(&self.kernel, self.metric, &mut v);
            writer.put(id, &v, 1);
            logged &= listed.binary_search_by_key(&id, |l| l.0).is_ok();
            self.tail_vectors_read.fetch_add(1, Ordering::Relaxed);
        }
        let rows = TailRows {
            writer,
            tokens: listed.to_vec(),
            ver: 1,
        };
        Ok((rows, logged))
    }

    /// What a search scans of the tail of the connection's snapshot. With a `tag`, the handle keeps the rows and reads the vectors of those
    /// that the change log names since (issue #825); the lock of what is kept is never held across a read of the database, and a list of
    /// more than `tail_limit` rows times [`KEPT_TAILS`] is not kept.
    fn tail_view(
        &self,
        conn: &Connection,
        params: &SearchParams<'_>,
        scratch: &mut Scratch,
        tag: Option<Tag>,
        memo: &mut LogMemo,
    ) -> Result<Option<TailView>> {
        let Some(tag) = tag else {
            let (rows, _) = self.read_whole_tail(conn, params, scratch, &[])?;
            return Ok(rows.view());
        };
        let here = |k: &&mut KeptTail| k.instance == tag.instance && k.schema == tag.schema;
        let lock = || self.kept_tail.lock().unwrap_or_else(|p| p.into_inner());
        // where the kept list stands in the log; after a publish it is compared with the whole log
        let from = lock()
            .as_mut()
            .filter(here)
            .map(|k| k.at.filter(|_| k.stamp == tag.stamp));
        let limit = self.kept_rows();
        if let Some(from) = from
            && let Some(log) = self.read_log(conn, from, memo)?
        {
            // entries after a position are applied to the list that stands there only: another search may have moved it meanwhile
            let stands = |k: &&mut KeptTail| log.whole || (k.stamp == tag.stamp && k.at == from);
            let need = lock().as_mut().filter(here).filter(stands).map(|k| {
                (
                    k.rows.differ(&log.changed, log.whole).0,
                    k.rows.tokens.len(),
                )
            });
            // point reads, or one scan when more rows changed than are kept
            if let Some((need, _)) = need.filter(|(need, kept)| need.len() <= *kept) {
                let (fetched, arena) = self.read_tail_rows(conn, params, scratch, &need)?;
                let mut kept = lock();
                if let Some(k) = kept.as_mut().filter(here).filter(stands)
                    && k.rows.apply(&log, &fetched, &arena, self.dim)
                {
                    (k.stamp, k.at) = (tag.stamp, log.head);
                    let view = k.rows.view();
                    if k.rows.writer.live() > limit {
                        *kept = None;
                    }
                    return Ok(view);
                }
            }
        }
        let log = self.read_log(conn, None, memo)?;
        let listed = log.as_ref().map_or(&[][..], |l| &l.changed);
        let (rows, logged) = self.read_whole_tail(conn, params, scratch, listed)?;
        let view = rows.view();
        // a row that the log does not name (written while the triggers were gone) would be taken out of a kept list by the next whole log
        let keep = logged && rows.writer.live() <= limit;
        *lock() = log.filter(|_| keep).map(|log| KeptTail {
            instance: tag.instance,
            schema: tag.schema,
            stamp: tag.stamp,
            at: log.head,
            rows,
        });
        Ok(view)
    }

    /// the stored vectors of the tail rows `ids`, one read each
    fn read_tail_rows(
        &self,
        conn: &Connection,
        params: &SearchParams<'_>,
        scratch: &mut Scratch,
        ids: &[(i64, i64)],
    ) -> Result<Fetched> {
        let mut fetched = HashMap::with_capacity(ids.len());
        let mut arena = Vec::with_capacity(ids.len() * self.dim);
        if ids.is_empty() {
            return Ok((fetched, arena));
        }
        let sql = match &self.host {
            Some(Host {
                table: t,
                col: c,
                id: k,
                ..
            }) => format!("SELECT {c} FROM {t} WHERE {k} = ?1 AND {c} IS NOT NULL"),
            None => format!("SELECT v FROM {} WHERE id = ?1 AND seg = 0", self.t_vec),
        };
        let mut st = conn.prepare_cached(&sql)?;
        let mut v = vec![0.0f32; self.dim];
        for &(id, _) in ids {
            if scratch.poll_before(params.context, 1) {
                return Err(cancelled(Vec::new(), params).into());
            }
            let mut it = st.query([id])?;
            let Some(r) = it.next()? else {
                fetched.insert(id, None);
                continue;
            };
            let blob = r.get_ref(0)?.as_blob().map_err(rusqlite::Error::from)?;
            vector_into(blob, self.host_precision(), &mut v)?;
            normalize(&self.kernel, self.metric, &mut v);
            fetched.insert(id, Some(arena.len()));
            arena.extend_from_slice(&v);
            self.tail_vectors_read.fetch_add(1, Ordering::Relaxed);
        }
        Ok((fetched, arena))
    }

    /// the tag of the snapshot of the connection (read first, in the savepoint of the search)
    fn tag(&self, conn: &Connection) -> Result<Tag> {
        let schema: i64 = conn
            .prepare_cached("PRAGMA main.schema_version")?
            .query_row([], |r| r.get(0))?;
        let head = conn
            .prepare_cached(&format!(
                "SELECT seq, token FROM {} ORDER BY seq DESC LIMIT 1",
                self.t_log
            ))?
            .query_row([], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        Ok(conn
            .prepare_cached(&format!(
                "SELECT instance, stamp FROM {} WHERE k = 1",
                self.t_manifest
            ))?
            .query_row([], |r| {
                Ok(Tag {
                    instance: r.get(0)?,
                    stamp: r.get(1)?,
                    schema,
                    head,
                })
            })?)
    }

    /// The most tail rows that a handle keeps between searches. A seal starts when the tail holds `tail_limit` rows and the writes go on
    /// while it builds, so the tail is above `tail_limit` during every seal: with `tail_limit` as the bound, each search in that time
    /// read the whole tail from the database.
    fn kept_rows(&self) -> usize {
        (self.cfg.tail_limit as usize).saturating_mul(KEPT_TAILS)
    }

    /// What a search reads of the connection's snapshot: the one that the last search of this handle read when the tag says that nothing it
    /// read has changed since, else read again (and kept, unless the tail holds more than [`SqliteIndex::kept_rows`] rows, so that what the
    /// handle keeps is at most that many vectors). A tag is read in the snapshot that the rest is read in, so a search sees its own transaction's
    /// changes, nothing of a rollback, the commits of other connections and processes, and an older snapshot's own state: a snapshot
    /// with another tag than the kept one reads again and replaces it. Only a search that wants the tail (`Freshness::Fresh`) keeps or uses one.
    fn snapshot(
        &self,
        conn: &Connection,
        params: &SearchParams<'_>,
        scratch: &mut Scratch,
    ) -> Result<Arc<Snapshot>> {
        if params.freshness != Freshness::Fresh {
            self.snapshot_reads.fetch_add(1, Ordering::Relaxed);
            return Ok(Arc::new(
                self.read_snapshot(conn, params, scratch, None, None)?,
            ));
        }
        // a host whose authorizer denies the pragma (or anything else the tag reads) gets the answer of an index without a kept snapshot: read,
        // keep nothing. A real database error comes back from the read.
        let Ok(tag) = self.tag(conn) else {
            self.snapshot_reads.fetch_add(1, Ordering::Relaxed);
            return Ok(Arc::new(
                self.read_snapshot(conn, params, scratch, None, None)?,
            ));
        };
        let kept = self.kept.lock().unwrap_or_else(|p| p.into_inner()).clone();
        if let Some((kept, snap)) = &kept
            && *kept == tag
        {
            return Ok(Arc::clone(snap));
        }
        // only rows changed since: no publish, no settle, and no change of the schema
        let before = kept.filter(|(kept, _)| {
            (kept.instance, kept.stamp, kept.schema) == (tag.instance, tag.stamp, tag.schema)
        });
        self.snapshot_reads.fetch_add(1, Ordering::Relaxed);
        let snap = Arc::new(self.read_snapshot(
            conn,
            params,
            scratch,
            Some(tag),
            before.as_ref().map(|(_, snap)| &**snap),
        )?);
        if snap.tail_rows <= self.kept_rows() {
            *self.kept.lock().unwrap_or_else(|p| p.into_inner()) = Some((tag, Arc::clone(&snap)));
        }
        Ok(snap)
    }

    /// The snapshot of `tag` when only rows changed since `before`, a snapshot of the same `instance`, `stamp` and schema (host-column
    /// mode). The tag and the log are read in the snapshot of this search, so what follows holds whatever connection or process wrote:
    ///
    /// - the list of the segments is not read: only a publish of a seal or a merge changes it, and each replaces the `stamp`;
    /// - the token of the marks and the marks with `seg > 0` are not read: only those publishes and a settle write them, and a settle
    ///   replaces the `stamp` too;
    /// - whether a tail row exists is not asked: the triggers put every row that comes to the tail or leaves it in the log, in the
    ///   transaction of the change, and the kept list is patched by the log. An index that is dropped and made again has another
    ///   `instance`, and triggers that are dropped move the schema cookie.
    ///
    /// `None` when no tail is kept, or when a read failed: the caller then reads all of it, which a connection that may not read the
    /// vectors needs, and which gives the error of a real fault.
    fn read_changed(
        &self,
        conn: &Connection,
        params: &SearchParams<'_>,
        scratch: &mut Scratch,
        tag: Option<Tag>,
        before: &Snapshot,
    ) -> Result<Option<Snapshot>> {
        let (Some(tag), Some(key)) = (tag, before.marks.as_ref()) else {
            return Ok(None);
        };
        let stands = (self.kept_tail.lock().unwrap_or_else(|p| p.into_inner()))
            .as_ref()
            .is_some_and(|k| {
                (k.instance, k.stamp, k.schema) == (tag.instance, tag.stamp, tag.schema)
            });
        if !stands {
            return Ok(None);
        }
        let mut memo = LogMemo::None;
        let Ok(tail) = prof!(
            2,
            self.tail_view(conn, params, scratch, Some(tag), &mut memo)
        ) else {
            return Ok(None);
        };
        if scratch.poll_now(params.context) {
            return Err(cancelled(Vec::new(), params).into());
        }
        let hidden = prof!(
            4,
            self.hidden_since(conn, &before.segments, key.clone(), &mut memo)
        )?;
        Ok(hidden.map(|hidden| Snapshot {
            tail_rows: tail.as_ref().map_or(0, |(t, _)| t.rows()),
            tail,
            segments: before.segments.clone(),
            hidden,
            marks: Some(key.clone()),
        }))
    }

    fn read_snapshot(
        &self,
        conn: &Connection,
        params: &SearchParams<'_>,
        scratch: &mut Scratch,
        tag: Option<Tag>,
        before: Option<&Snapshot>,
    ) -> Result<Snapshot> {
        #[cfg(feature = "search-profile")]
        profile::mark_begin();
        if let Some(before) = before
            && let Some(snap) = self.read_changed(conn, params, scratch, tag, before)?
        {
            self.changed_reads.fetch_add(1, Ordering::Relaxed);
            return Ok(snap);
        }
        let mut tail: Option<TailView> = None;
        let mut tail_rows = 0;
        let mut memo = LogMemo::None;
        // the tail first, as the view of a tier does
        // codes only over a host column: a search that finds no tail row reads nothing of the host column (the probe names no column), unless a
        // `seg = -1` mark exists. The mark is a hint, not a fact: the backfill and the insert trigger run under the caller's authorizer, and a
        // masked read is NULL, so a row that holds a vector may be marked. The marked rows that the probe left out are therefore confirmed
        // against the column, and one that holds a vector is a tail row. A connection that denies the column cannot load a tail anyway: its marks stand.
        let tail_possible = prof!(
            1,
            match &self.host {
                Some(Host {
                    table: t,
                    id: k,
                    col: c,
                    ..
                }) if self.cfg.graph.sq8_only => {
                    let fresh_rows = format!(
                        "({k} > (SELECT watermark FROM {m} WHERE k = 1) OR {k} IN (SELECT id FROM {d} WHERE seg = 0))",
                        m = self.t_manifest,
                        d = self.t_del
                    );
                    let exists = |sql: String| {
                        conn.prepare_cached(&sql)?
                            .query_row([], |r| r.get::<_, bool>(0))
                    };
                    // `fresh_rows` in two questions, the cheap one first: the newest rows are mostly there, and then the marks are not
                    // listed. The names are those of the statement above; the aliases are ones that no table name can take
                    let unmarked = exists(format!(
                        "SELECT EXISTS (SELECT 1 FROM {t} AS tv_host WHERE tv_host.{k} > (SELECT watermark FROM {m} WHERE k = 1)
                             AND NOT EXISTS (SELECT 1 FROM {d} AS tv_null WHERE tv_null.seg = -1 AND tv_null.id = tv_host.{k}))
                           OR EXISTS (SELECT 1 FROM {d} AS tv_mark CROSS JOIN {t} AS tv_host ON tv_host.{k} = tv_mark.id WHERE tv_mark.seg = 0
                             AND NOT EXISTS (SELECT 1 FROM {d} AS tv_null WHERE tv_null.seg = -1 AND tv_null.id = tv_host.{k}))",
                        m = self.t_manifest,
                        d = self.t_del
                    ))?;
                    if unmarked
                        || !exists(format!(
                            "SELECT EXISTS (SELECT 1 FROM {} WHERE seg = -1)",
                            self.t_del
                        ))?
                    {
                        unmarked
                    } else {
                        match exists(format!(
                            "SELECT EXISTS (SELECT 1 FROM {t} WHERE {fresh_rows} AND {c} IS NOT NULL)"
                        )) {
                            Ok(b) => b,
                            Err(rusqlite::Error::SqliteFailure(e, _))
                                if e.code
                                    == rusqlite::ErrorCode::AuthorizationForStatementDenied =>
                            {
                                false
                            }
                            Err(e) => return Err(e.into()),
                        }
                    }
                }
                _ => true,
            }
        );
        if params.freshness == Freshness::Fresh && tail_possible {
            tail = prof!(2, self.tail_view(conn, params, scratch, tag, &mut memo))?;
            tail_rows = tail.as_ref().map_or(0, |(t, _)| t.rows());
        } else if params.freshness == Freshness::Fresh && tag.is_some() {
            // no tail row: what was kept of one is let go of
            *self.kept_tail.lock().unwrap_or_else(|p| p.into_inner()) = None;
        }
        let ctx = params.context;
        let Some(segments) = prof!(3, self.segments(conn, &mut || scratch.poll_now(ctx)))? else {
            return Err(cancelled(Vec::new(), params).into());
        };
        let mut hidden = Vec::with_capacity(segments.len());
        let mut marks = None;
        if self.host.is_some() {
            if scratch.poll_now(params.context) {
                return Err(cancelled(Vec::new(), params).into());
            }
            (hidden, marks) = prof!(4, self.hidden_all(conn, &segments, &mut memo))?;
        } else {
            for (id, segment) in &segments {
                if scratch.poll_now(params.context) {
                    return Err(cancelled(Vec::new(), params).into());
                }
                hidden.push(prof!(4, self.hidden_bits(conn, *id, segment))?);
            }
        }
        Ok(Snapshot {
            tail,
            tail_rows,
            segments,
            hidden,
            marks,
        })
    }

    /// the lists of the tail and of the segments for a query: the exact scan of the tail, then the walks (with the host rescore, if any)
    fn answer(
        &self,
        snap: &Snapshot,
        query: &[f32],
        params: &SearchParams<'_>,
        ef: usize,
        scratch: &mut Scratch,
        host_rows: Option<&HostRows<'_>>,
    ) -> Result<Vec<Vec<Hit>>> {
        let mut lists = Vec::new();
        if let Some((tail, at)) = &snap.tail {
            let stored = stored_form(&self.kernel, self.metric, query);
            let scan = Scan {
                dim: self.dim,
                metric: self.metric,
                kernel: &self.kernel,
                filter: params.filter,
                at: *at,
                context: params.context,
                integer: params.integer_tail,
            };
            let hits = prof!(6, tail.search(&scan, &stored, params.k, scratch));
            if scratch.poll_stopped() {
                return Err(cancelled(lists, params).into());
            }
            lists.push(hits);
        }
        // a read that ended after the context did must not end in an empty success when every segment is hidden
        if scratch.poll_now(params.context) {
            return Err(cancelled(lists, params).into());
        }
        let sources: Vec<Source<'_>> = snap
            .segments
            .iter()
            .zip(&snap.hidden)
            .filter(|((_, segment), (_, dead))| *dead < segment.info().n)
            .map(|((_, segment), (bits, dead))| Source {
                segment,
                live: segment.info().n - *dead,
                hidden: (*dead > 0).then_some(Hidden::Bits(bits.as_slice())),
                ef,
            })
            .collect();
        prof!(
            7,
            search_sources(&sources, query, params, ef, scratch, &mut lists)
        );
        if let Some(e) = host_rows.and_then(|h| h.error.take()) {
            return Err(e.into());
        }
        if scratch.poll_stopped() {
            return Err(cancelled(lists, params).into());
        }
        Ok(lists)
    }
}

/// The host column as a `VectorSource`: one point read of the host row per rescored candidate, on the search's own connection. A SQLite
/// error is kept and the candidate counts as missing, and the search returns the error when it is done.
struct HostRows<'c> {
    conn: &'c Connection,
    sql: String,
    prec: HostPrecision,
    error: RefCell<Option<rusqlite::Error>>,
}

impl VectorSource for HostRows<'_> {
    fn row(&self, id: i64, out: &mut [f32]) -> bool {
        let mut read = || -> rusqlite::Result<bool> {
            let mut st = self.conn.prepare_cached(&self.sql)?;
            let mut rows = st.query([id])?;
            let Some(r) = rows.next()? else {
                return Ok(false);
            };
            match r.get_ref(0)? {
                rusqlite::types::ValueRef::Blob(b)
                    if b.len() == out.len() * self.prec.bytes_per_dim() =>
                {
                    self.prec.widen(b, out);
                    Ok(true)
                }
                _ => Ok(false),
            }
        };
        match read() {
            Ok(found) => found,
            Err(e) => {
                self.error.borrow_mut().get_or_insert(e);
                false
            }
        }
    }
}

/// One segment that a merge makes: its rows and its image.
struct MergeOut {
    /// `(id, ver)` of each row of the image, in row order (host-column mode: `ver` 0)
    rows: Vec<(i64, i64)>,
    /// the built segment: the parts of its image are made from it as they are written
    segment: Arc<Segment>,
    /// set by `stage_merge`: the image is in the database already, and the publish hands `segment` to the handle (issue #745)
    staged: Option<Staged>,
}

/// What `prepare_merge` built: the live rows of the segments that the rules picked, as one segment image, or several when the rows do not
/// fit in one segment (`max_segment_rows`). Hand it to [`SqliteIndex::publish_merge`].
pub struct MergePlan {
    /// the vector table of the index that built it: a plan is published to that index only
    source: String,
    instance: i64,
    /// `(id, uid)` of each input segment: the plan is stale when one is gone or was replaced
    inputs: Vec<(i64, i64)>,
    /// the rows of each input that a mark hid when the plan read it (the live rows are the others)
    seen: Vec<Vec<u64>>,
    /// the new segments, in id order; none when every row of the inputs was hidden: the merge only drops them
    outputs: Vec<MergeOut>,
    /// set when the output is a copy of an input's graph that the other rows were inserted into
    insert: Option<InsertStats>,
}

impl MergePlan {
    /// what the insert merge did, `None` for a build from all rows
    #[doc(hidden)]
    pub fn inserted(&self) -> Option<InsertStats> {
        self.insert
    }

    /// the id of the first output when every output is staged under consecutive ids (`stage_merge`)
    fn staged_first(&self) -> Option<i64> {
        let first = self.outputs.first()?.staged.as_ref()?.seg;
        self.outputs
            .iter()
            .enumerate()
            .all(|(k, o)| o.staged.as_ref().is_some_and(|s| s.seg == first + k as i64))
            .then_some(first)
    }

    /// the rows that the merged segments hold
    pub fn rows(&self) -> usize {
        self.outputs.iter().map(|o| o.rows.len()).sum()
    }

    /// the segments that it replaces
    pub fn inputs(&self) -> usize {
        self.inputs.len()
    }

    /// the segments that it makes
    pub fn outputs(&self) -> usize {
        self.outputs.len()
    }
}

/// An insert merge (`MergeMode::Insert`) rebuilds instead when the rows hidden and inserted since the last build from all rows would be more
/// than this share of the rows of the result. See [`SqliteIndex::set_insert_limit`].
pub const DEFAULT_INSERT_LIMIT: f64 = 1.0;

/// `seg` of the rows of `<name>_tv_del` that count, per segment made by an insert merge (`id`), the rows hidden and inserted since its graph
/// was last built from all rows (`ver`). No row of the table with a `seg` below 0 hides anything.
const CHURN: i64 = -3;

/// the segment whose graph an insert merge copies
struct InsertBase {
    segment: Arc<Segment>,
    /// the rows of it that a mark hid when the plan read it
    hidden: Vec<u64>,
    /// the ids of the other live rows of the inputs, in increasing order: the rows that are inserted
    added: Vec<i64>,
    /// the churn of the result (see `CHURN`)
    churn: u64,
}

/// What an insert merge did, for tests and measurements.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InsertStats {
    /// rows of the copied graph that stayed
    pub kept: usize,
    /// hidden rows that were removed from it
    pub dropped: usize,
    /// rows inserted into it
    pub added: usize,
    /// rows hidden and inserted since the last build from all rows
    pub churn: u64,
}

/// One segment as a test or a measurement sees it.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct SegmentStats {
    pub id: i64,
    pub rows: usize,
    pub hidden: usize,
    /// live rows that no chain of layer 0 links from the entry row reaches
    pub unreached: usize,
    pub effort: u32,
    pub changed_since_measured: u32,
    pub churn: u64,
}

/// what `prepare_merge` reads of one snapshot
struct MergeRead {
    /// set when the merge copies the graph of one input; `stored` then holds the rows of `added` only
    insert: Option<InsertBase>,
    /// the segments that the pick took, with their `uid` and hidden rows
    inputs: Vec<(i64, i64)>,
    seen: Vec<Vec<u64>>,
    /// `(id, ver)` of the live rows of the inputs, by id
    rows: Vec<(i64, i64)>,
    /// their vectors, in the order of `rows`, one array
    stored: MergeRows,
    /// the largest effort that an input measured when it was built, 0 when none did (what a new segment takes when its own measurement
    /// cannot be made: too many of its rows changed under the build, issue #746)
    inherited: u32,
}

/// how many merges of this process have read their rows as fp16 (a test reads it)
static HALF_MERGE_READS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// the vectors of a merge: in stored form, `dim` floats each, or (the segment holds codes only and the rows fit fp16) as what the build
/// reads, so that no array of fp32 rows exists
enum MergeRows {
    F32(Vec<f32>),
    /// the 8-bit codes of the rows only (host rows built on `Sq8Sym`, issue #747): `half` is empty
    Codes(HalfRows),
    Half(HalfRows),
}

/// the rows of a merge as fp16 (`dim` values each), with the SQ8 codes (`dim` each) and the three numbers of each row, made from the fp32
/// graph form of the row while it was read
struct HalfRows {
    half: Vec<u16>,
    codes: Vec<i8>,
    base: Vec<f32>,
    delta: Vec<f32>,
    norm: Vec<f32>,
    /// the means that the codes are taken about, `dim` floats for each piece of the build in the order of the pieces; empty without
    /// `graph.sq8Centered`
    means: Vec<f32>,
}

impl HalfRows {
    /// the mean of piece `piece`, empty without centering
    fn mean(&self, piece: usize, dim: usize) -> Vec<f32> {
        self.means
            .get(piece * dim..(piece + 1) * dim)
            .map_or_else(Vec::new, <[f32]>::to_vec)
    }
}

/// the rows of piece `piece` of a merge of `n` rows in `pieces` balanced pieces, as a range (the pieces are of nearly equal size, in the order
/// of the ids)
fn piece_range(n: usize, pieces: usize, piece: usize) -> (usize, usize) {
    (n * piece / pieces, n * (piece + 1) / pieces)
}

impl HalfRows {
    /// the rows from `from` on, split off; the room of the rest is given back at once (see `prepare_merge`)
    fn split_off(&mut self, from: usize, dim: usize) -> HalfRows {
        let last = HalfRows {
            half: if self.half.is_empty() {
                Vec::new()
            } else {
                self.half.split_off(from * dim)
            },
            codes: self.codes.split_off(from * dim),
            base: self.base.split_off(from),
            delta: self.delta.split_off(from),
            norm: self.norm.split_off(from),
            means: Vec::new(),
        };
        self.half.shrink_to_fit();
        self.codes.shrink_to_fit();
        last
    }
}

/// What [`SqliteIndex::maintain`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Maintained {
    /// segments sealed from the tail
    pub sealed: usize,
    /// merges published
    pub merged: usize,
    /// settles published (the change log cut, and the marks of deleted host rows turned into marks on the segments, see [`SqliteIndex::settle`])
    pub settled: usize,
}

impl SqliteIndex {
    /// the `instance` of the manifest on this connection
    fn instance_in(&self, conn: &Connection) -> Result<i64> {
        Ok(conn
            .prepare_cached(&format!(
                "SELECT instance FROM {} WHERE k = 1",
                self.t_manifest
            ))?
            .query_row([], |r| r.get(0))?)
    }

    /// refuses a database whose index is not the one that this handle was made for (dropped and made again, perhaps with another dimension)
    fn check_instance(&self, conn: &Connection) -> Result<()> {
        if self.instance_in(conn)? != self.instance {
            return Err(Error::Argument(
                "this handle belongs to an index that was dropped and made again: open the index again".into(),
            )
            .into());
        }
        Ok(())
    }

    /// the most rows that one segment may hold: `max_segment_rows`, or what the format can address when it is 0 (automatic)
    fn row_cap(&self) -> usize {
        match self.cfg.max_segment_rows {
            0 => {
                let links =
                    2 * self.cfg.graph.m as usize + usize::from(self.cfg.graph.outside_draws > 0);
                ((i32::MAX as usize - 8) / self.dim.max(links)).max(1)
            }
            r => r as usize,
        }
    }

    /// Picks the segments to merge by the rules of the file tier (`max_segments`, `merge_fan`, `dead_fraction`, `merge_trigger_ratio`;
    /// `force`: every segment that has hidden rows or room, when that drops a row or leaves fewer segments) and builds their live rows into
    /// new segments of at most `max_segment_rows` rows each (one, unless the rows do not fit in one). Writes nothing and holds no lock while
    /// it builds. `None` when no merge is due.
    ///
    /// The plan is built from committed state: the connection must not be inside a transaction (the rows of an open write could be rolled
    /// back after the plan dropped a copy for them). Own-vector mode reads the live vectors from `<name>_tv_vec`; host-column mode reads
    /// them from the host column, one point read per row. A handle whose index was dropped and made again is refused.
    pub fn prepare_merge(&self, conn: &Connection, force: bool) -> Result<Option<MergePlan>> {
        if !conn.is_autocommit() {
            return Err(Error::Argument(
                "a merge is built from committed state: call prepare_merge outside a transaction"
                    .into(),
            )
            .into());
        }
        self.check_stop("start")?;
        let mut give_back = GiveBack(true);
        let cache_before = cache_used(conn);
        let read = reading(conn, || {
            self.check_instance(conn)?;
            self.read_merge(conn, force)
        })?;
        // A merge reads every live row of its inputs through the connection's page cache: on a connection that has not got them, the scan
        // fills the cache with a copy of the host's vectors, which the build below then holds beside the rows it has read (issue #734: 0.3 GB
        // at 100,000 rows of 768 floats). The clean pages that the scan brought in are given back at once; a connection that had them cached
        // already keeps them unless the rows are large (see `release_after_scan`).
        let scanned = read.as_ref().map_or(0, |m| m.rows.len() * self.dim * 4);
        release_after_scan(conn, cache_before, scanned);
        let Some(read) = read else {
            give_back.0 = false;
            return Ok(None);
        };
        let MergeRead {
            insert,
            inputs,
            seen,
            rows,
            mut stored,
            inherited,
        } = read;
        if let Some(base) = insert {
            let (out, stats) = self.build_insert(conn, base, &rows, stored, inherited)?;
            return Ok(Some(MergePlan {
                source: self.t_vec.clone(),
                instance: self.instance,
                inputs,
                seen,
                outputs: vec![out],
                insert: Some(stats),
            }));
        }
        let cap = self.row_cap();
        let graph = self.cfg.graph;
        // the graph reads the 8-bit codes when the index has them (issue #747); the image keeps the parameters of the index
        let built_with = self.build_graph();
        let tick = |_: &Pace, _: usize| self.build_tick();
        let stop = self.latched("effort");
        let mut outputs = Vec::new();
        // balanced pieces: the fewest segments that the cap allows, of nearly equal size, in the order of the ids
        let pieces = rows.len().div_ceil(cap);
        // the pieces are cut from the end of the array, so that the rows are held once: the last piece is split off, and the first one is
        // what is left. The outputs are put back in the order of the ids
        for piece in (0..pieces).rev() {
            self.check_stop("build")?;
            let (from, to) = piece_range(rows.len(), pieces, piece);
            let part = &rows[from..to];
            let ids: Vec<i64> = part.iter().map(|r| r.0).collect();
            let threads = self.cfg.build_threads as usize;
            let mut builder;
            match &mut stored {
                MergeRows::F32(stored) => {
                    let vectors = if from == 0 {
                        std::mem::take(stored)
                    } else {
                        let last = stored.split_off(from * self.dim);
                        // `split_off` copies the piece out and keeps the capacity of the array: the room of the piece is given back here,
                        // before the build, or the rows of this piece would be held twice
                        stored.shrink_to_fit();
                        last
                    };
                    // rows that the fp16 merge could not hold came here (only a merge over a host column has that half scan): they are built
                    // on fp32 whatever was named. An own-vector merge builds on the precision that was named
                    let mut on_fp32 = built_with;
                    if self.external() && on_fp32.build_precision == Some(BuildPrecision::Fp16) {
                        on_fp32.build_precision = Some(BuildPrecision::Fp32);
                    }
                    builder = GraphBuilder::new(self.dim, self.metric, self.kernel, &on_fp32)?;
                    // the rows go in by id, as in a seal, with the stored form passed as a raw row, so a merge of the rows of a seal gives
                    // the graph of that seal; the builder keeps the array
                    stoppable(builder.add_many_owned(
                        &ids,
                        vectors,
                        threads,
                        &mut Pace::new(),
                        &tick,
                    ))?;
                }
                MergeRows::Codes(rows_codes) => {
                    let mean = rows_codes.mean(piece, self.dim);
                    let h = if from == 0 {
                        std::mem::replace(rows_codes, self.code_rows(0)?)
                    } else {
                        rows_codes.split_off(from, self.dim)
                    };
                    builder = GraphBuilder::new(self.dim, self.metric, self.kernel, &built_with)?;
                    builder.set_mean(mean);
                    stoppable(builder.add_many_codes(
                        &ids,
                        h.codes,
                        h.base,
                        h.delta,
                        h.norm,
                        threads,
                        &mut Pace::new(),
                        &tick,
                    ))?;
                }
                MergeRows::Half(rows_half) => {
                    let mean = rows_half.mean(piece, self.dim);
                    let h = if from == 0 {
                        std::mem::replace(
                            rows_half,
                            HalfRows {
                                half: Vec::new(),
                                codes: Vec::new(),
                                base: Vec::new(),
                                delta: Vec::new(),
                                norm: Vec::new(),
                                means: Vec::new(),
                            },
                        )
                    } else {
                        rows_half.split_off(from, self.dim)
                    };
                    // the graph is built on the fp16 copy of the rows (`BuildPrecision::Fp16`); the image keeps the parameters of the index
                    let mut build = graph;
                    build.build_precision = Some(BuildPrecision::Fp16);
                    builder = GraphBuilder::new(self.dim, self.metric, self.kernel, &build)?;
                    builder.set_mean(mean);
                    stoppable(builder.add_many_half(
                        &ids,
                        h.half,
                        h.codes,
                        h.base,
                        h.delta,
                        h.norm,
                        threads,
                        &mut Pace::new(),
                        &tick,
                    ))?;
                }
            }
            self.check_stop("build")?;
            let vers: Vec<i64> = part.iter().map(|r| r.1).collect();
            let segment = if matches!(stored, MergeRows::Codes(..)) && self.external() {
                // the exact scoring of the effort measurement reads the rows again here, after the read transaction (issue #747)
                let mut reread = self.reread(conn, &ids)?;
                stoppable(measured_segment_on_codes(
                    self.finish(builder)?,
                    self.dim,
                    self.metric,
                    graph,
                    &vers,
                    self.order,
                    threads,
                    Some(&mut reread),
                    inherited,
                    None,
                    &stop,
                ))?
            } else {
                stoppable(measured_segment(
                    self.finish(builder)?,
                    self.dim,
                    self.metric,
                    graph,
                    &vers,
                    self.external(),
                    self.order,
                    threads,
                    None,
                    &stop,
                ))?
            };
            outputs.push(MergeOut {
                rows: part.to_vec(),
                segment: Arc::new(self.chunked_for_mode(segment)),
                staged: None,
            });
        }
        outputs.reverse();
        Ok(Some(MergePlan {
            source: self.t_vec.clone(),
            instance: self.instance,
            inputs,
            seen,
            outputs,
            insert: None,
        }))
    }

    /// The output of an insert merge: the graph of `base` without its hidden rows, with the rows of `base.added` (which `stored` holds)
    /// inserted. `rows` are the live `(id, ver)` of all inputs, by id. Over codes no fp32 row of the copied graph is read. A kept effort
    /// (`Carried`) needs no second read; only a merge of a segment with external vectors that measures reads every row from the host,
    /// one at a time, as after a build from all rows.
    fn build_insert(
        &self,
        conn: &Connection,
        base: InsertBase,
        rows: &[(i64, i64)],
        stored: MergeRows,
        inherited: u32,
    ) -> Result<(MergeOut, InsertStats)> {
        let InsertBase {
            segment,
            hidden,
            added,
            churn,
        } = base;
        let graph = self.cfg.graph;
        let build = self.build_graph();
        let threads = self.cfg.build_threads as usize;
        let on_codes = matches!(stored, MergeRows::Codes(..));
        let tick = |_: &Pace, _: usize| self.build_tick();
        let stop = self.latched("effort");
        self.check_stop("build")?;
        let copy = if on_codes {
            GraphBuilder::from_segment_codes
        } else {
            GraphBuilder::from_segment
        };
        let mut builder = copy(
            self.dim,
            self.metric,
            self.kernel,
            &build,
            &segment,
            added.len(),
        )?;
        // the hidden rows leave before the inserts: an added row may be the newer vector of the same id
        builder.delete_rows(&hidden);
        self.check_stop("build")?;
        let dropped = hidden.iter().map(|b| b.count_ones() as usize).sum();
        let stats = InsertStats {
            kept: segment.ids.len() - dropped,
            dropped,
            added: added.len(),
            churn,
        };
        let carried = Some(Carried::over(segment.info(), dropped, added.len()));
        drop(segment);
        stoppable(match stored {
            MergeRows::Codes(h) => builder.add_many_codes(
                &added,
                h.codes,
                h.base,
                h.delta,
                h.norm,
                threads,
                &mut Pace::new(),
                &tick,
            ),
            MergeRows::F32(vectors) => builder.add_many(
                added.len(),
                &|i| (added[i], &vectors[i * self.dim..(i + 1) * self.dim]),
                false,
                threads,
                &mut Pace::new(),
                &tick,
            ),
            MergeRows::Half(_) => unreachable!("an insert merge is not planned on fp16 rows"),
        })?;
        self.check_stop("build")?;
        let built = self.finish(builder)?;
        // `rows` is in the order of the ids and holds every row of the graph (`plan_insert`)
        let ver_of = |id: &i64| rows[rows.partition_point(|r| r.0 < *id)].1;
        let vers: Vec<i64> = built.ids.iter().map(ver_of).collect();
        // a codes-only segment is measured on its own rows, as after a seal or a rebuild
        let segment = if on_codes && self.external() {
            let ids = built.ids.clone();
            let mut reread = self.reread(conn, &ids)?;
            stoppable(measured_segment_on_codes(
                built,
                self.dim,
                self.metric,
                graph,
                &vers,
                self.order,
                threads,
                Some(&mut reread),
                inherited,
                carried,
                &stop,
            ))?
        } else {
            stoppable(measured_segment(
                built,
                self.dim,
                self.metric,
                graph,
                &vers,
                self.external(),
                self.order,
                threads,
                carried,
                &stop,
            ))?
        };
        let out = MergeOut {
            rows: rows.to_vec(),
            segment: Arc::new(self.chunked_for_mode(segment)),
            staged: None,
        };
        Ok((out, stats))
    }

    /// what a merge must be able to read of tiervec's own tables, checked at the plan and again at the publish: the segment column of the
    /// tombstones (a masked one reads as no mark, so a hidden row would come back) and, in own-vector mode, the segment column of the
    /// vector table (a masked one reads as no live vector, so the inputs would be deleted with the only copy of their vectors)
    fn require_merge_columns(&self, conn: &Connection) -> Result<()> {
        require_readable(
            conn,
            &self.t_del,
            "seg",
            "a merge that cannot read the marks of a segment would bring back rows that were hidden",
        )?;
        match &self.host {
            None => require_readable(
                conn,
                &self.t_vec,
                "seg",
                "a merge that cannot read which segment holds a vector would delete its inputs with the only copy of those vectors",
            )?,
            // the swap drops the marks of host rows that are gone: a masked key makes every row look gone, and its mark would be dropped
            Some(h) => require_readable(
                conn,
                &h.table,
                &h.id,
                "a merge that cannot read the key of the host rows would drop the marks of rows that still exist",
            )?,
        }
        Ok(())
    }

    fn read_merge(&self, conn: &Connection, force: bool) -> Result<Option<MergeRead>> {
        self.require_merge_columns(conn)?;
        let Some(segments) = self.segments(conn, &mut || self.stopped("load"))? else {
            return Err(SqliteError::Stopped);
        };
        let mut hidden = Vec::with_capacity(segments.len());
        for (id, segment) in &segments {
            self.check_stop("load")?;
            hidden.push(self.hidden_bits(conn, *id, segment)?);
        }
        let shapes: Vec<Shape> = segments
            .iter()
            .zip(&hidden)
            .map(|((_, s), (_, dead))| Shape {
                n: s.info().n,
                dead: *dead,
            })
            .collect();
        // the whole selection of the file tier is taken: its rows are cut into segments of at most the cap afterwards
        let Some(mut idx) = pick_in_tier(&shapes, force, self.row_cap(), &self.cfg) else {
            return Ok(None);
        };
        if idx.is_empty() {
            return Ok(None);
        }
        idx.sort_unstable();
        let uids: HashMap<i64, i64> = {
            let mut st = conn.prepare(&format!("SELECT id, uid FROM {}", self.t_seg))?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<std::result::Result<_, _>>()?
        };
        let mut inputs = Vec::new();
        let mut seen = Vec::new();
        let mut rows: Vec<(i64, i64)> = Vec::new();
        for &i in &idx {
            let seg = segments[i].0;
            inputs.push((seg, uids[&seg]));
            seen.push(hidden[i].0.clone());
        }
        // which rows are live first, then their vectors in the order of the ids, one point read each, into one array
        match &self.host {
            None => {
                let mut st = conn.prepare(&format!(
                    "SELECT id, ver FROM {} WHERE seg = ?1",
                    self.t_vec
                ))?;
                for &(seg, _) in &inputs {
                    let mut it = st.query([seg])?;
                    while let Some(r) = it.next()? {
                        rows.push((r.get(0)?, r.get(1)?));
                    }
                }
            }
            Some(_) => {
                for (&i, bits) in idx.iter().zip(&seen) {
                    let segment = &segments[i].1;
                    for (row, &id) in segment.ids.iter().enumerate() {
                        // a row that the host changed or deleted has a mark and is skipped (a write to NULL is such a change: its trigger marks it)
                        if bits[row >> 6] >> (row & 63) & 1 == 0 {
                            rows.push((id, 0));
                        }
                    }
                }
            }
        }
        rows.sort_by_key(|r| r.0);
        self.check_stop("read")?;
        let insert = self.plan_insert(conn, &segments, &shapes, &idx, &hidden, &rows)?;
        // an insert merge reads the rows of the other inputs only
        let others: Vec<(i64, i64)>;
        let read_rows: &[(i64, i64)] = match &insert {
            Some(base) => {
                others = rows
                    .iter()
                    .filter(|r| base.added.binary_search(&r.0).is_ok())
                    .copied()
                    .collect();
                &others
            }
            None => &rows,
        };
        // as in a seal: the page cache is let go of before the array of the rows is made
        release_for_array(conn, read_rows.len() * self.dim * 4);
        let prec = match &self.host {
            None => HostPrecision::F32,
            Some(_) => self.host_precision(),
        };
        let mut read = conn.prepare(&match &self.host {
            None => format!("SELECT v FROM {} WHERE id = ?1", self.t_vec),
            Some(h) => format!("SELECT {} FROM {} WHERE {} = ?1", h.col, h.table, h.id),
        })?;
        // A segment with external vectors keeps links and codes only, and construction on the fp16 copy of the rows is a build precision of
        // the format (`BuildPrecision::Fp16`): the rows are held as fp16 (half the bytes) and never as one array of fp32. A row that fp16
        // cannot hold, or holds with a different norm, sends the whole merge to the fp32 array.
        let half_ok = self.external()
            && self.cfg.graph.sq8
            && self.cfg.graph.build_precision == Some(BuildPrecision::Fp16);
        // the pieces that the build will cut the rows into, each coded about its own mean; an insert merge codes its added rows about the
        // mean of the graph that it copies
        let pieces = read_rows.len().div_ceil(self.row_cap()).max(1);
        let kept_mean = insert.as_ref().map(|base| {
            base.segment
                .sq8
                .as_ref()
                .map_or_else(Vec::new, |q| q.mean.clone())
        });
        let stored = if self.codes_on_read() {
            let means = match kept_mean {
                Some(mean) => mean,
                None => self.piece_means(conn, &mut read, read_rows, prec, pieces)?,
            };
            self.scan_codes(conn, &mut read, read_rows, prec, means)?
        } else {
            match if half_ok {
                let means = self.piece_means(conn, &mut read, read_rows, prec, pieces)?;
                self.scan_half(conn, &mut read, read_rows, prec, means)?
            } else {
                None
            } {
                Some(h) => {
                    HALF_MERGE_READS.fetch_add(1, Ordering::Relaxed);
                    MergeRows::Half(h)
                }
                None => MergeRows::F32(self.scan_f32(conn, &mut read, read_rows, prec)?),
            }
        };
        let inherited = idx
            .iter()
            .map(|&i| segments[i].1.info().measured_effort)
            .max()
            .unwrap_or(0);
        Ok(Some(MergeRead {
            insert,
            inputs,
            seen,
            rows,
            stored,
            inherited,
        }))
    }

    /// The segment whose graph the merge of the inputs `idx` copies, `None` when it builds from all rows. The base is the input with the most
    /// live rows. It is copied when the mode asks for it, `Reuse` allows it (with the churn limit of the handle), and its rows are stored in a
    /// form that a graph can be grown from.
    fn plan_insert(
        &self,
        conn: &Connection,
        segments: &Loaded,
        shapes: &[Shape],
        idx: &[usize],
        hidden: &[(Vec<u64>, usize)],
        rows: &[(i64, i64)],
    ) -> Result<Option<InsertBase>> {
        if self.cfg.merge_mode == MergeMode::Rebuild {
            return Ok(None);
        }
        let base = largest_of(shapes, idx.iter().copied());
        let (seg, segment) = &segments[base];
        let info = segment.info();
        // over a host column the added rows are read from it and coded (`Sq8Sym`), whether the segment has external vectors or codes only; a
        // segment of an index with its own vectors holds them
        let layout = if self.host.is_some() {
            self.codes_on_read() && segment.sq8.is_some()
        } else {
            !info.external && !info.sq8_only
        };
        if !layout {
            return Ok(None);
        }
        if rows.windows(2).any(|w| w[0].0 == w[1].0) {
            // an id visible in two inputs: the build from all rows handles it as before
            return Ok(None);
        }
        let bits = &hidden[base].0;
        let mut kept: Vec<i64> = segment
            .ids
            .iter()
            .enumerate()
            .filter(|(row, _)| bits[row >> 6] >> (row & 63) & 1 == 0)
            .map(|(_, &id)| id)
            .collect();
        kept.sort_unstable();
        // own-vector mode reads the live rows from the vector table: every row of the copied graph that stays must be one of them
        if kept
            .iter()
            .any(|id| rows.binary_search_by_key(id, |r| r.0).is_err())
        {
            return Ok(None);
        }
        let added: Vec<i64> = rows
            .iter()
            .map(|r| r.0)
            .filter(|id| kept.binary_search(id).is_err())
            .collect();
        let reuse = Reuse {
            rows: rows.len(),
            cap: self.row_cap(),
            base_rows: shapes[base].n,
            base_hidden: shapes[base].dead,
            same_graph: same_graph(segment, &self.cfg.graph),
            base_churn: self.churn_of(conn, *seg)?,
        };
        // under `Grow` a merge that is due copies the graph, whatever its hidden share: that is its compaction
        let (dead_fraction, limit) = if self.cfg.grows() {
            (1.0, f64::INFINITY)
        } else {
            (self.cfg.dead_fraction, self.insert_limit)
        };
        let Some(churn) = reuse.churn(dead_fraction, limit) else {
            return Ok(None);
        };
        Ok(Some(InsertBase {
            segment: Arc::clone(segment),
            hidden: bits.clone(),
            added,
            churn,
        }))
    }

    /// an error for a row of a merge that has no readable vector and no mark: the plan is refused, because the publish would delete the
    /// only segment that holds it
    fn unreadable(&self, id: i64) -> SqliteError {
        Error::Argument(format!(
            "the row {id} has no readable vector of {} floats and no mark: the merge is refused so that its segment is kept",
            self.dim
        ))
        .into()
    }

    /// the vectors of `rows` in stored form, one array of fp32
    fn scan_f32(
        &self,
        conn: &Connection,
        read: &mut rusqlite::Statement<'_>,
        rows: &[(i64, i64)],
        prec: HostPrecision,
    ) -> Result<Vec<f32>> {
        let mut stored: Vec<f32> = Vec::new();
        stored
            .try_reserve_exact(rows.len() * self.dim)
            .map_err(|_| {
                Error::Argument(format!(
                    "a merge of {} rows of {} floats does not fit in memory",
                    rows.len(),
                    self.dim
                ))
            })?;
        // the page cache grows by the pages of the rows that are read: given back as the scan goes, or it holds a copy of the host's vectors
        // beside the array, up to the whole table, at the moment that the array is the largest (issue #734: 0.57 GB of the 1.25 GB peak at
        // 100,000 rows of 768 floats). The pages that the scan brought in are clean, so releasing them loses no write.
        let mut cache_base = cache_used(conn);
        for (n, &(id, _)) in rows.iter().enumerate() {
            if n.is_multiple_of(SCAN_CHECK_ROWS) {
                scan_step(conn, &mut cache_base);
                self.check_stop("read")?;
            }
            let at = stored.len();
            if read_vector_into(read, id, &mut stored, self.dim, prec)? != Some(true) {
                // host-column mode: a row with no mark whose vector cannot be read (an authorizer hides the column, a short blob) is not
                // dropped: the plan is refused, because the publish would delete the only segment that holds it
                return Err(self.unreadable(id));
            }
            normalize(&self.kernel, self.metric, &mut stored[at..]);
        }
        Ok(stored)
    }

    /// The mean of each of `pieces` balanced pieces of `rows`, for centered codes: every row is read once, normalized and dropped. Empty
    /// without `graph.sq8Centered`.
    fn piece_means(
        &self,
        conn: &Connection,
        read: &mut rusqlite::Statement<'_>,
        rows: &[(i64, i64)],
        prec: HostPrecision,
        pieces: usize,
    ) -> Result<Vec<f32>> {
        let mut means = Vec::new();
        if !self.cfg.graph.centered() {
            return Ok(means);
        }
        let mut row: Vec<f32> = Vec::with_capacity(self.dim);
        let mut cache_base = cache_used(conn);
        for piece in 0..pieces {
            let (from, to) = piece_range(rows.len(), pieces, piece);
            let mut sum = MeanSum::new(self.dim);
            for (k, &(id, _)) in rows[from..to].iter().enumerate() {
                if (from + k).is_multiple_of(SCAN_CHECK_ROWS) {
                    scan_step(conn, &mut cache_base);
                    self.check_stop("read")?;
                }
                row.clear();
                if read_vector_into(read, id, &mut row, self.dim, prec)? != Some(true) {
                    return Err(self.unreadable(id));
                }
                normalize(&self.kernel, self.metric, &mut row);
                graph_form_in_place(self.metric, &mut row);
                sum.add(&row);
            }
            means.extend(sum.mean());
        }
        Ok(means)
    }

    /// the rows of a merge as 8-bit codes, one row read, normalized, quantized and dropped at a time (issue #747): the codes are those that
    /// `add_many_owned` makes from the same rows, and no array of fp32 rows exists.
    fn scan_codes(
        &self,
        conn: &Connection,
        read: &mut rusqlite::Statement<'_>,
        rows: &[(i64, i64)],
        prec: HostPrecision,
        means: Vec<f32>,
    ) -> Result<MergeRows> {
        let mut h = self.code_rows(rows.len())?;
        h.means = means;
        // `means` has one mean a piece (one for all rows of an insert merge)
        let pieces = (h.means.len() / self.dim).max(1);
        let (mut piece, mut mean) = (0, h.mean(0, self.dim));
        let mut row: Vec<f32> = Vec::with_capacity(self.dim);
        let mut cache_base = cache_used(conn);
        for (k, &(id, _)) in rows.iter().enumerate() {
            if k.is_multiple_of(SCAN_CHECK_ROWS) {
                scan_step(conn, &mut cache_base);
                self.check_stop("read")?;
            }
            row.clear();
            if read_vector_into(read, id, &mut row, self.dim, prec)? != Some(true) {
                return Err(self.unreadable(id));
            }
            normalize(&self.kernel, self.metric, &mut row);
            while k >= piece_range(rows.len(), pieces, piece).1 {
                piece += 1;
                mean = h.mean(piece, self.dim);
            }
            self.push_code_row(&mut h, &mut row, &mean);
        }
        Ok(MergeRows::Codes(h))
    }

    /// the rows as `HalfRows`; `None` when a row does not fit fp16 (a value of 65,504 or more in magnitude, a value that is not finite, or a
    /// norm that the fp16 copy changes by more than 0.1 %: a row whose values are mostly below the fp16 range)
    fn scan_half(
        &self,
        conn: &Connection,
        read: &mut rusqlite::Statement<'_>,
        rows: &[(i64, i64)],
        prec: HostPrecision,
        means: Vec<f32>,
    ) -> Result<Option<HalfRows>> {
        let n = rows.len();
        let dim = self.dim;
        let mut h = HalfRows {
            half: Vec::new(),
            codes: vec![0; 0],
            base: Vec::new(),
            delta: Vec::new(),
            norm: Vec::new(),
            means,
        };
        let pieces = (h.means.len() / dim).max(1);
        let (mut piece, mut mean) = (0, h.mean(0, dim));
        let too_big = || {
            Error::Argument(format!(
                "a merge of {n} rows of {dim} floats does not fit in memory"
            ))
        };
        h.half.try_reserve_exact(n * dim).map_err(|_| too_big())?;
        h.codes.try_reserve_exact(n * dim).map_err(|_| too_big())?;
        h.base.reserve_exact(n);
        h.delta.reserve_exact(n);
        h.norm.reserve_exact(n);
        let qk = QuantKernel::detect();
        let mut row: Vec<f32> = Vec::with_capacity(dim);
        let mut back = vec![0f32; dim];
        let mut cache_base = cache_used(conn);
        for (k, &(id, _)) in rows.iter().enumerate() {
            if k.is_multiple_of(SCAN_CHECK_ROWS) {
                scan_step(conn, &mut cache_base);
                self.check_stop("read")?;
            }
            row.clear();
            if read_vector_into(read, id, &mut row, dim, prec)? != Some(true) {
                return Err(self.unreadable(id));
            }
            // the stored form, then the graph form, as `add_many_owned` takes the rows: the codes are those of that build
            normalize(&self.kernel, self.metric, &mut row);
            graph_form_in_place(self.metric, &mut row);
            let at = h.codes.len();
            h.codes.resize(at + dim, 0);
            while k >= piece_range(n, pieces, piece).1 {
                piece += 1;
                mean = h.mean(piece, dim);
            }
            let (b, d, nn) = quantize_about(&mean, self.metric, &row, &mut h.codes[at..]);
            h.base.push(b);
            h.delta.push(d);
            h.norm.push(nn);
            let from = h.half.len();
            if row.iter().any(|x| !x.is_finite() || x.abs() >= 65_504.0) {
                return Ok(None);
            }
            h.half.extend(row.iter().map(|&x| f32_to_f16(x)));
            (qk.widen_f16)(&h.half[from..], &mut back);
            // in f64: the squares of values near 1e-23 vanish in fp32, and a row whose norm fp16 loses must not look as if it kept it
            let squares = |v: &[f32]| v.iter().map(|&x| f64::from(x) * f64::from(x)).sum::<f64>();
            let (before, after) = (squares(&row), squares(&back));
            if (before - after).abs() > 1e-3 * before {
                return Ok(None);
            }
        }
        Ok(Some(h))
    }

    /// Publishes a merge in one savepoint: the new segments replace the inputs, whose rows of `<name>_tv_del` go with them. False, with
    /// nothing changed, when the plan is stale: an input is gone or was replaced, the index was dropped and made again (the handle and the plan
    /// must both belong to the instance in the database), or a copy that the plan left out is no longer hidden (a rollback); prepare again.
    /// A seal or a merge that published since the plan read does not make it stale: a row that was hidden in an input after the plan read it
    /// is hidden in the new segments too. In host-column mode the swap also drops the `seg = 0` marks of host rows that are gone and that no
    /// surviving segment holds, so the marks do not grow with the history of deletes.
    ///
    /// Transaction: unlike `prepare_merge`, which needs a connection outside a transaction, `publish_merge` may run inside the host's own
    /// transaction (`BEGIN`, the host's writes, `publish_merge`, `COMMIT`): the swap is one savepoint of it, so it commits or rolls back with
    /// the host's work. The plan is still built outside one.
    ///
    /// Results: `Ok(true)` published; `Ok(false)` the plan is stale (an input is consumed or replaced, or a copy it left out is no longer
    /// hidden), nothing changed, and a retry plans again from the current state; `Err` the plan cannot belong to this index: it was built by
    /// another index or by a handle of another instance (the index was dropped and made again), or the handle itself is of a dropped instance,
    /// and no retry of the same plan helps: open the index again and call `prepare_merge`. A caller that retries only on `Ok(false)` must treat
    /// the `Err` as such a mismatch. It also fails, naming the column, when an SQLite authorizer hides a column that the merge depends on
    /// (see `# Columns that a connection must read`).
    ///
    /// Cleanup: after the commit, on an idle connection, the images of the inputs, and older ones that an earlier cleanup left, are deleted
    /// in small transactions (inside the host's transaction nothing is deleted). That cleanup never changes the result: an error in it is
    /// not returned, and a later merge cleanup or the next staging deletes what is left; a staging reports its own errors. The cleanup
    /// leaves the write lock free between its transactions, about as long as it holds it, so this call takes about twice as long for it,
    /// also on a connection that nobody else writes beside; [`SqliteIndex::stop_maintenance`] ends it and leaves the rest to a later one.
    pub fn publish_merge(&self, conn: &Connection, plan: &MergePlan) -> Result<bool> {
        if plan.source != self.t_vec {
            return Err(Error::Argument(format!(
                "a plan of the index with the vector table {} cannot be published to the one with {}",
                plan.source, self.t_vec
            ))
            .into());
        }
        if plan.instance != self.instance {
            return Err(Error::Argument(
                "this plan was built by a handle of another instance of the index".into(),
            )
            .into());
        }
        let ahead = self.gone_ahead(conn, &mut || false)?;
        let no_checkpoint = NoAutoCheckpoint::new(conn)?;
        // `(id, uid, segment)` of the outputs that carry their segment: handed to the handle when the publish has succeeded
        let mut handoff: Vec<(i64, i64, Arc<Segment>)> = Vec::new();
        // the images under which the inputs that have grown lie
        let mut images: Vec<i64> = plan.inputs.iter().map(|i| i.0).collect();
        let published = self.noted(conn, || atomically_unless(conn, || {
            self.check_instance(conn)?;
            self.require_merge_columns(conn)?;
            for &(id, uid) in &plan.inputs {
                let found: i64 = conn.query_row(
                    &format!(
                        "SELECT count(*) FROM {} WHERE id = ?1 AND uid = ?2",
                        self.t_seg
                    ),
                    [id, uid],
                    |r| r.get(0),
                )?;
                if found == 0 {
                    return Ok(false);
                }
            }
            // what the inputs hide now: a copy that the plan left out must still be hidden; a copy that the plan took and a write has hidden
            // since is hidden in the new segments as well
            let segments = self.segments(conn, &mut || false)?.unwrap_or_default();
            let mut newly: Vec<i64> = Vec::new();
            for (&(seg, _), before) in plan.inputs.iter().zip(&plan.seen) {
                let Some((_, segment)) = segments.iter().find(|(s, _)| *s == seg) else {
                    return Ok(false);
                };
                let (now, _) = self.hidden_bits(conn, seg, segment)?;
                for (w, (&b, &n)) in before.iter().zip(&now).enumerate() {
                    if b & !n != 0 {
                        return Ok(false);
                    }
                    let mut fresh = n & !b;
                    while fresh != 0 {
                        let bit = fresh.trailing_zeros() as usize;
                        newly.push(segment.ids[w * 64 + bit]);
                        fresh &= fresh - 1;
                    }
                }
            }
            // the images that were written before this transaction must all be there, before anything is looked up for the publish
            for out in &plan.outputs {
                if let Some(staged) = &out.staged
                    && !self.staged_intact(conn, staged)?
                {
                    return Ok(false);
                }
            }
            // before the manifest changes: a new `stamp` says that what was read ahead no longer holds
            let gone = self.gone_now(conn, ahead)?;
            let made = plan.outputs.len() as i64;
            let first_seg: i64 = match plan.staged_first() {
                Some(first) => {
                    if !self.bump_version(conn)? {
                        return Ok(false);
                    }
                    first
                }
                // an output that was staged under other ids than the rest (a staging that failed half way): stale, plan again
                None if plan.outputs.iter().any(|o| o.staged.is_some()) => return Ok(false),
                None => conn.query_row(
                    &format!(
                        "UPDATE {} SET next_seg = next_seg + ?1, version = version + 1, stamp = random() WHERE k = 1 RETURNING next_seg - ?1",
                        self.t_manifest
                    ),
                    [made.max(1)],
                    |r| r.get(0),
                )?,
            };
            kill_point!("merge.bumped");
            let list = plan
                .inputs
                .iter()
                .map(|i| i.0.to_string())
                .collect::<Vec<_>>()
                .join(",");
            let removed = conn.execute(
                &format!("DELETE FROM {} WHERE id IN ({list})", self.t_seg),
                [],
            )?;
            if removed != plan.inputs.len() {
                return Ok(false);
            }
            // the images of the inputs stay: no segment names them now, so they are rows like a staged image that nobody published, and
            // `clean_after_merge` deletes them in small transactions after the commit (issue #745). Freeing the pages of a large image here held the
            // write lock for as long as SQLite takes to walk them
            conn.execute(
                &format!("DELETE FROM {} WHERE seg IN ({list})", self.t_del),
                [],
            )?;
            if self.has_deltas(conn)? {
                images.extend(self.forget_bases(conn, &list)?);
            }
            kill_point!("merge.inputs_removed");
            // the plan says what the merge did, not the mode of this handle: another handle may have made the plan or the inputs
            conn.execute(
                &format!(
                    "DELETE FROM {} WHERE seg = {CHURN} AND id IN ({list})",
                    self.t_del
                ),
                [],
            )?;
            if let Some(insert) = plan.insert {
                let written = conn.execute(
                    &format!(
                        "INSERT INTO {} (seg, id, ver) VALUES ({CHURN}, ?1, ?2)",
                        self.t_del
                    ),
                    [first_seg, insert.churn as i64],
                )?;
                // a host trigger that ignores the write would leave a segment that looks newly built, and the limit on churn would not hold
                if written != 1 {
                    return Ok(false);
                }
            }
            for (k, out) in plan.outputs.iter().enumerate() {
                let new_seg = first_seg + k as i64;
                let uid: Option<i64> = conn
                    .query_row(
                        &format!(
                            "INSERT INTO {} (id, uid, n) VALUES (?1, random(), ?2) RETURNING uid",
                            self.t_seg
                        ),
                        params![new_seg, out.rows.len() as i64],
                        |r| r.get(0),
                    )
                    .optional()?;
                // a host trigger that ignores the insert would leave the rows in no segment once the inputs are gone
                let Some(uid) = uid else {
                    return Ok(false);
                };
                if out.staged.is_some() {
                    handoff.push((new_seg, uid, Arc::clone(&out.segment)));
                }
                kill_point!("merge.segment_row.{k}");
                if out.staged.is_none() {
                    self.write_image(conn, new_seg, &out.segment, "merge")?;
                }
                if self.host.is_none() {
                    let mut take = conn.prepare_cached(&format!(
                        "UPDATE {} SET seg = ?1 WHERE id = ?2 AND ver = ?3 AND seg IN ({list})",
                        self.t_vec
                    ))?;
                    for &(id, ver) in &out.rows {
                        // a vector that was written or deleted since the plan read it is not the one of the segment: its copy there is hidden
                        if take.execute(params![new_seg, id, ver])? == 0 {
                            self.hide(conn, new_seg, id)?;
                        }
                    }
                }
            }
            kill_point!("merge.rows_moved");
            if self.host.is_none() {
                let orphans: i64 = conn.query_row(
                    &format!("SELECT count(*) FROM {} WHERE seg IN ({list})", self.t_vec),
                    [],
                    |r| r.get(0),
                )?;
                if orphans > 0 {
                    // a live vector that the plan did not read still points at an input: refuse, and the savepoint is rolled back
                    return Ok(false);
                }
            }
            // the rows of an output are in the order of their ids, so a copy that a write hid since the plan is found by a search of the
            // rows, not by a map of all of them (issue #745: a map of a million rows was built here, under the write lock)
            for id in newly {
                for (k, out) in plan.outputs.iter().enumerate() {
                    if out.rows.binary_search_by_key(&id, |r| r.0).is_ok() {
                        self.hide(conn, first_seg + k as i64, id)?;
                        break;
                    }
                }
            }
            if self.host.is_some() {
                // the segments that stay (the new ones are covered by `newly`)
                let remaining: Loaded = segments
                    .iter()
                    .filter(|(s, _)| !plan.inputs.iter().any(|i| i.0 == *s))
                    .map(|(s, g)| (*s, Arc::clone(g)))
                    .collect();
                self.settle_gone(conn, &remaining, &gone, &mut || false)?;
                self.new_marks_token(conn)?;
                kill_point!("merge.marks_settled");
            }
            kill_point!("merge.end");
            Ok(true)
        }))?;
        drop(no_checkpoint);
        if !published {
            return Ok(false);
        }
        if !handoff.is_empty() {
            self.hand_over(true, handoff);
        }
        kill_point!("merge.published");
        // on an idle connection the inputs' images are deleted now, in small transactions; inside the host's transaction nothing is
        // deleted (a rollback would bring the segments back), and a later merge cleanup or staging does it
        if conn.is_autocommit() {
            self.clean_after_merge(conn, &images);
        }
        Ok(true)
    }

    /// One merge, if one is due by the rules of the settings (`prepare_merge` and `publish_merge`, on this connection). False when none was
    /// due or the plan was stale. Call it outside a transaction.
    pub fn merge(&self, conn: &Connection) -> Result<bool> {
        match self.prepare_merge(conn, false)? {
            Some(plan) => {
                self.check_stop("publish")?;
                self.publish_merge(conn, &plan)
            }
            None => Ok(false),
        }
    }

    /// One merge that takes every segment with hidden rows or room, when that drops a row or leaves fewer segments (`merge_now` of the
    /// file tier).
    pub fn merge_now(&self, conn: &Connection) -> Result<bool> {
        match self.prepare_merge(conn, true)? {
            Some(plan) => {
                self.check_stop("publish")?;
                self.publish_merge(conn, &plan)
            }
            None => Ok(false),
        }
    }

    /// The work that a host does when it is idle (HumemDB: the call that follows a commit): seals the tail when it holds `tail_limit`
    /// rows, then merges while the rules say one is due. Call it outside a transaction (it is refused inside one, before it changes
    /// anything; `seal` alone may run inside one); it holds the write lock only for each publish. A stale plan (another connection published
    /// first) ends the step; the next call plans again.
    pub fn maintain(&self, conn: &Connection) -> Result<Maintained> {
        if !conn.is_autocommit() {
            return Err(Error::Argument(
                "maintain builds from committed state: call it outside a transaction".into(),
            )
            .into());
        }
        self.check_stop("start")?;
        let mut done = Maintained::default();
        match self.maintain_steps(conn, &mut done) {
            // what was published before the stop stays: the caller gets its counts
            Err(SqliteError::Stopped) if done.sealed + done.merged + done.settled > 0 => Ok(done),
            other => other.map(|()| done),
        }
    }

    /// the steps of `maintain`, counted in `done` as they publish
    fn maintain_steps(&self, conn: &Connection, done: &mut Maintained) -> Result<()> {
        // each publish is staged first (the image is written in small transactions) and the WAL is checkpointed outside the publish
        if self.tail_reaches(conn, self.cfg.tail_limit as usize)?
            && let Some(mut plan) = self.prepare_seal(conn)?
        {
            self.stage_seal(conn, &mut plan)?;
            self.check_stop("publish")?;
            if self.publish(conn, &plan)? {
                done.sealed += 1;
            }
        }
        // every merge removes at least one segment or a hidden row, so the loop ends; the bound keeps a host that churns from looping here
        for _ in 0..=self.segment_count(conn)? {
            let Some(mut plan) = self.prepare_merge(conn, false)? else {
                break;
            };
            self.stage_merge(conn, &mut plan)?;
            self.check_stop("publish")?;
            if !self.publish_merge(conn, &plan)? {
                break;
            }
            done.merged += 1;
        }
        // updates of the same rows, or deletes only, fill no tail and seal nothing: the change log is cut when it is long, and the marks of the
        // deleted rows are settled when `tail_limit` of them have piled up
        self.check_stop("settle")?;
        if self.settle_due(conn)? && self.settle(conn)? {
            done.settled += 1;
        }
        // deltas that have grown to their share of the image are folded into a new one (counted as a merge: the hosts go on until
        // nothing is done)
        if self.compact_deltas(conn)? {
            done.merged += 1;
        }
        if done.sealed + done.merged + done.settled > 0 && !self.stopped("maintained") {
            self.checkpoint_wal(conn)?;
        }
        Ok(())
    }
}

// after `kill_point!`, which it uses
#[path = "sqlite_grow.rs"]
mod grown;

#[cfg(all(test, unix))]
#[path = "sqlite_diag.rs"]
mod diag;
