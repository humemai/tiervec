# Contributing to tiervec

tiervec is a Rust library of vector-index algorithms that is meant to run inside a database engine. It is experimental: the API is not stable, and the Rust build has no release yet (`0.1.0` and `0.1.1` were the removed Java build). See [docs/STATUS.md](docs/STATUS.md). Small, focused contributions are welcome.

## Licence

tiervec is licensed under the [Apache License 2.0](LICENSE). When you submit a contribution, you agree that it is licensed under the same terms (Section 5 of the licence). You keep your copyright. There is no separate contributor agreement.

Do not copy code or text into the repository unless its licence is compatible with Apache 2.0. Papers and libraries that the work builds on are listed in [THIRD_PARTY.md](THIRD_PARTY.md). The library has few run-time dependencies (`memmap2`, `sha2`, `arc-swap`, `libc` on Unix, `windows-sys` on Windows, and `rusqlite` with the `sqlite` feature), and a new one needs a strong reason.

## Before you start

- A security problem is not an issue. Follow [SECURITY.md](SECURITY.md).
- A question is not a bug. See [SUPPORT.md](SUPPORT.md).
- Search the [open issues](https://github.com/humemai/tiervec/issues) first. If your idea is not there, open an issue and say what problem it solves. For a new feature or a change in behavior, wait for an answer before you write much code.
- Read [docs/DESIGN.md](docs/DESIGN.md) and [docs/HOST-CONTRACT.md](docs/HOST-CONTRACT.md). They say what the library does and what it promises to a host database.

## Build and test

The crate is in `rust/`. Run from there:

```
cargo fmt --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --release --locked
```

The Java implementation was removed on 2026-12-17; its last state is the branch `java-final`.

### Build the documentation

The site at <https://docs.humem.ai/tiervec/> is built with MkDocs Material from the README, the other Markdown files in the repository root, and `docs/`. The hook `docs-site/hooks.py` turns the root files into pages and rewrites relative links: a link to another page stays a link to that page, and a link to any other file in the repository becomes a link to it on GitHub. The design system in `docs/brand` is a vendored copy. Do not edit it: change it in [humemai/design-system](https://github.com/humemai/design-system) and vendor it again. `bash docs/brand/verify.sh` checks the copy. To build the site as the check does:

```
uv run --no-project --python 3.12 --with-requirements docs-site/requirements.txt mkdocs build --strict
```

The build fails on a link that points nowhere. The workflow `deploy-docs.yml` publishes the docs of a release when its version tag is pushed. A change on `main` is not published until then.

## Make a change

1. Fork the repository and branch from `main`.
2. Keep the change small. One pull request does one thing.
3. Add a test. A test for a bug fix must fail on the old code and pass on the new. Say in the pull request how you checked that.
4. Run the fast tests. A change in a kernel must keep every SIMD form in agreement with the portable form (tests beside the kernels in `rust/src/kernel.rs`, `rust/src/quantkernel.rs`, `rust/src/rabitq.rs`, and `rust/src/rabitq/records.rs`).
5. Update the documentation that your change makes wrong: the README, the files in `docs/`, and the doc comments.
6. Open a pull request. Say what changed and why, and write `Closes #N` for the issue it fixes.

Commit messages start with the area, then a short summary and the issue number, for example `Tests: replace absolute throughput floors in concurrency tests with an overlap proof (#59)`.

Pull requests are squash-merged into `main`, so the history is linear.

### Checks that must pass

Which checks are required is set in the repository settings (branch protection of `main`). The workflow `rust.yml` runs the crate checks, `conformance.yml` the shared conformance set, `ci.yml` the Python style (ruff), `lint-workflows.yml` the pinning of actions to a commit SHA, and `build-docs.yml` the documentation build. A check shows as skipped when the pull request changes no file it reads. A skipped check is not a failure, and it is not a pass either.

### Workflow files

Every action in `.github/workflows/` is pinned to a full commit SHA, with the version as a comment. A floating tag fails the check `Ensure SHA pinned actions`.

### Measurements

Do not put a performance number in a pull request or in the documentation unless you can say how it was measured: the hardware, the toolchain, the data, the number of runs. Timing numbers from the shared GitHub runners are useful as ratios between two things measured in the same run. They are not absolute speed.

Every study or screen records its rules before the run, and puts its result files in [`results/`](results/) in the same pull request that records the result. This holds for a failed idea too, and the record names the commit of any code that was removed. The files of a screen run go into [`results/screen/`](results/screen/README.md#add-a-run).

## Conduct

Be polite and be specific. Disagree with the code or the idea, not with the person. Harassment is not tolerated, and the maintainer may remove comments and block people who harass others.
