//! The update stream of tiervec#723 and its scorer, as a crate of its own (tiervec#752): the seeded stream, the exact answers, the
//! pacing (200 operations per second, latency from the scheduled start), the latency record and its result line, and the limits.
//! The #723 harness (research/723-reuse/diskann3) and the bake-off driver (research/752-core-bakeoff) both use it, so their results are comparable.
pub mod aging;
pub mod data;
pub mod filter;
pub mod pace;
pub mod proc;
pub mod score;

pub type Res<T> = Result<T, Box<dyn std::error::Error>>;
