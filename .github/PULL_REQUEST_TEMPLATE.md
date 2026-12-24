## What and why

<!-- One or two sentences. Say which issue this fixes: Closes #N -->

## How I checked it

<!-- The tests you ran or added. For a bug fix: the test fails on the old code and passes on the new. -->

- [ ] `cargo fmt --check`, `cargo clippy --workspace --exclude tiervec-sqlite --all-targets --locked -- -D warnings` and `cargo test --release --locked` pass in `rust/`
- [ ] The change has a test (or the pull request says why it does not need one)
- [ ] The README, the files in `docs/`, and the doc comments still say what the code does
- [ ] Any performance number in this pull request says how it was measured, or says "not measured yet"
