//! Gives freed memory back to the system after a seal or a merge (issue #734).
//!
//! A build allocates and frees many small blocks (the lists of the graph, a page of SQLite's cache per row read). glibc keeps what was
//! freed in the arenas of its threads and returns an arena's top only, so the process keeps that memory until the next build reuses it. The
//! big arrays of a build are not the problem (they are one allocation each, mapped, and go back when freed); the call is for what the many
//! small blocks leave behind. It is made once at the end of a build, on the thread that built, and does nothing where the allocator has no
//! such call (macOS, Windows, musl) or is not glibc's (a host that sets its own global allocator).
//! The in-memory tier calls it at the end of a rebuild and of a merge that takes the largest segment (issue #752).

/// Asks glibc to return the free pages of its arenas to the system; a no-op elsewhere.
pub(crate) fn give_back_freed() {
    #[cfg(all(target_os = "linux", target_env = "gnu", not(miri)))]
    {
        // SAFETY: `malloc_trim` takes no pointer and may be called at any time from any thread
        unsafe {
            libc::malloc_trim(0);
        }
    }
}
