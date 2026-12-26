//! The update stream and its scorer, as a crate of its own: the seeded stream, the exact answers, the
//! pacing (200 operations per second, latency from the scheduled start), the latency record and its result line, and the limits.
pub mod aging;
pub mod data;
pub mod filter;
pub mod pace;
pub mod proc;
pub mod score;

pub type Res<T> = Result<T, Box<dyn std::error::Error>>;
