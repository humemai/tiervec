//! What a caller says about one search: how long it may run (`SearchContext`), whether the tails are searched (`Freshness`), and what the
//! search reports besides its hits (`SearchResult`). Ports of `SearchContext`, `Poll`, `Freshness` and `SearchResult` of the Java build.
//!
//! The cooperation is by polling. A search calls [`SearchContext::expired`] on the thread that runs it: once when it starts, before it reads each
//! tail and each segment, and at least once every [`POLL_INTERVAL`] candidates inside a tail scan or a segment search. A candidate is a vector
//! that a scan or a graph walk looks at, whether or not the filter accepts it. When it returns true the search returns
//! [`Error::SearchCancelled`](crate::Error::SearchCancelled) and no result; a context that wants the hits of the sources that were read to the
//! end returns true from [`SearchContext::partial_wanted`] and finds them in the error.

use crate::graph::Hit;

/// the most candidates between two polls (`Poll.INTERVAL`)
pub const POLL_INTERVAL: usize = 1024;

/// What the caller of a search says about how long it may run. Every `Fn() -> bool + Sync` is one that never wants a partial result. The
/// method must be cheap, must not block and must not call into the index.
pub trait SearchContext: Sync {
    /// True when the search has to stop.
    fn expired(&self) -> bool;

    /// Asked once, when a search stops because `expired` returned true: whether the caller wants the hits that the search can still answer
    /// for: the best hits, at most `k`, of the sources (a tail or a segment) that were read to the end, with their exact scores.
    fn partial_wanted(&self) -> bool {
        false
    }
}

impl<F: Fn() -> bool + Sync> SearchContext for F {
    fn expired(&self) -> bool {
        self()
    }
}

/// Whether a search reads the tails (`TieredIndex.Freshness`): `Fresh` (the default) searches them and sees every write, `SealedOnly`
/// searches the segments only and may lag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Freshness {
    #[default]
    Fresh,
    SealedOnly,
}

/// The hits of a search with what it did (`TieredIndex.SearchResult`).
#[derive(Clone, Debug, PartialEq)]
pub struct SearchResult {
    /// at most `k` hits, best first
    pub hits: Vec<Hit>,
    /// true when the answer equals brute force: no segment was searched, or every segment was scanned because of the count of a sized filter,
    /// and no scan ran on codes
    pub exact: bool,
    /// the live tail vectors that were scanned (0 for `SealedOnly`)
    pub tail_scanned: usize,
    /// the number of segments that were searched
    pub segments: usize,
}
