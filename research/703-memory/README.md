# 703-memory: memory of a build at 1M rows (humemai/tiervec#703)

`rust/examples/mem703.rs` builds a tier of generated unit vectors the way a library user does (defaults, 4 build threads, one seal) and prints peak and settled `RssAnon`, bytes in use (a counting allocator), bytes that glibc keeps free in its arenas (`mallinfo2`) and the build seconds. With `merge` as a fifth argument it seals two halves and merges them, and prints the peaks of the merge. `kits/` holds the kits that compare builds (`make_kit.sh` cuts a folder from three commits; `run_ab.sh` is its entry point).
