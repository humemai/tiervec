# Releasing

This page is the rule for version numbers and the steps of a release. tiervec ships as a Rust crate on crates.io, a Python package on PyPI, and a Node package on npm, all built from the one tag. The first release, `0.1.0`, and `0.1.1` were Java artifacts on Maven Central: they stay there, the Java implementation was removed on 2026-12-17 (last state: branch `java-final`), and nothing new goes to Maven Central.

## When a release is cut

The next release, `0.2.0`, is cut only when the release gates of [#321](https://github.com/humemai/tiervec/issues/321) pass: the published large sizes of two real data sets (10,000,000 rows of Cohere Wikipedia at 768 dimensions, all 7,414,023 vectors of the Caselaw single-vector set at 1,536 dimensions), one large shared memory and thousands of small ones, on default settings. The pass bars are written on the issue before the runs they apply to. This holds for a patch release too: there is no further release before the gates pass. There is no date.

## Version numbers

- A release version is `0.MINOR.PATCH` while the API is not stable. At 1.0 it becomes `MAJOR.MINOR.PATCH`.
- A breaking change to the supported surface needs a new MINOR version. A release that has none can be a new PATCH version. The rule and the meaning of "breaking" are in [API.md](API.md#stability-policy-for-0x).
- A tag is the bare version, for example `0.2.0`, with no `v`. Between releases the five version fields hold the development version (`0.0.0.dev0` in PEP 440, `0.0.0-dev.0` in npm), which `scripts/check_release_version.py` accepts when no tag is given.
- The version has five places: `rust/Cargo.toml`, `rust/py/Cargo.toml`, `rust/node/Cargo.toml`, `rust/py/pyproject.toml` and `rust/node/package.json`. All five are exactly the tag at a release.

## What a release has

- A tag on the commit of `main` that carries the release version.
- A section in [CHANGELOG.md](../CHANGELOG.md) with the version and the date.
- A GitHub release whose notes are that section.
- A documentation version `<version>` with the alias `latest` at <https://docs.humem.ai/tiervec/>. The tag push publishes it (workflow `deploy-docs.yml`). A push to `main` publishes only `dev`.
- The crate `tiervec` on crates.io (workflow `release-crate.yml`), the wheels and the sdist on PyPI as `tiervec`, and the Node packages on npm as `tiervec` (workflow `release-bindings.yml`). Each publish job waits for the maintainer's approval.

## The changelog

[CHANGELOG.md](../CHANGELOG.md) follows the "Keep a Changelog" layout: a section `Unreleased` at the top, then one section per release, newest first. The groups in a section are `Added`, `Changed`, `Removed`, `Fixed` and `Security`.

A pull request that changes the supported surface, the file format, or a documented guarantee adds its line to `Unreleased` in the same pull request. A breaking change says so and says what to change. A change in the file format says which older readers refuse the new files ([SEGMENT-FORMAT.md](SEGMENT-FORMAT.md#versioning-and-compatibility)).

## Steps

Only the maintainer tags and publishes a release.

1. Check that the release gates of [#321](https://github.com/humemai/tiervec/issues/321) pass ([When a release is cut](#when-a-release-is-cut)). Then check that `main` is green. Do not release from a red or running `main`.
2. Create the branch `release/<version>` from that commit.
3. Set the version, with no suffix, in the five places above. Run `cargo update --workspace` in `rust/` so `Cargo.lock` follows (the builds use `--locked`), and check them: `uv run --no-project python -I scripts/check_release_version.py <version>`.
4. In `CHANGELOG.md`, rename `Unreleased` to `<version> - YYYY-MM-DD`, add an empty `Unreleased` above it, and read the entry once against `git log <previous tag>..HEAD`.
5. Update `docs/STATUS.md` and the README status table where the release changes what they say, and remove the line "It is not published" from `rust/README.md`.
6. Open a pull request named `Release <version>`. The workflows `release-crate.yml` and `release-bindings.yml` run their builds and the crate dry run on it and publish nothing. Merge it when every check is green.
7. Tag the merge commit and push the tag:

   ```
   git tag <version> <merge-sha>
   git push origin <version>
   ```

   The tag push starts `Release crate`, `Release bindings` and `Deploy docs`.
8. Open the runs, check that every build is green, and approve the environments `crates-io`, `pypi` and `npm`.
9. Check the result: `cargo add tiervec` in a fresh project, `uv add tiervec` in a fresh project, and `npm install tiervec` with `node -e "require('tiervec')"` in a fresh directory.
10. Publish the GitHub release. The notes are the changelog section of this version:

    ```
    gh release create <version> --title <version> --notes-file <file with the section>
    ```

A dev tag `0.MINOR.PATCH.devN`, equal to the version in `rust/py/pyproject.toml`, publishes only the Python wheels and sdist to PyPI as a dev release (after the same approval in the `pypi` environment); pip installs it only when asked (`--pre` or the exact version), and crates.io, npm and the docs are not touched. The first one, `0.0.0.dev0`, claimed the PyPI name.

A tag is never moved or deleted. A published version on crates.io, PyPI or npm cannot be changed, only yanked: a mistake is fixed by the next PATCH release, and the changelog says so.

## Python and Node bindings

The workflow `release-bindings.yml` publishes the Python wheels and the sdist to PyPI as `tiervec` and the Node addons to npm as `tiervec` (one package per platform in the `@humemai` scope, `@humemai/tiervec-linux-x64-gnu` and so on, and the unscoped main package `tiervec` that depends on them; the scope comes from `napi.packageName` in `rust/node/package.json`). It starts when a bare version tag `0.MINOR.PATCH` is pushed. It builds everything, then stops at two approval gates: the GitHub environments `pypi` and `npm`. Nothing is published before the maintainer approves each one, and there is no token in the repository: both registries use trusted publishing (OIDC). The same release bar applies as for the rest of this page: no tag before the gates of [#321](https://github.com/humemai/tiervec/issues/321) pass.

What is built: wheels for Linux x86-64 and aarch64 (manylinux and musllinux), macOS arm64 and x86-64, and Windows x64 (abi3, one wheel for every Python from 3.11), the sdist, and the Node addons of the same seven platforms. A pull request that changes the workflow, `scripts/check_release_version.py`, `rust/py/pyproject.toml` or `rust/node/package.json` runs the same builds and publishes nothing.

Steps, in the release pull request of [Steps](#steps), before the tag:

1. Set the version, with no suffix, in the five places: `rust/Cargo.toml`, `rust/py/Cargo.toml`, `rust/node/Cargo.toml`, `rust/py/pyproject.toml` and `rust/node/package.json`. Run `cargo update --workspace` in `rust/` so `Cargo.lock` follows (the builds use `--locked`).
2. Check them: `uv run --no-project python -I scripts/check_release_version.py <version>`. The workflow runs the same check first and fails when any of the five differs from the tag.
3. After the tag push, open the run of `Release bindings`, check that every build is green, and approve `pypi` and `npm`.
4. Check the result: `uv add tiervec` in a fresh project, and `npm install tiervec` and `node -e "require('tiervec')"` in a fresh directory.

The first version on PyPI and npm is the first version of this workflow. A published version cannot be changed or removed: a mistake is fixed by the next PATCH release.

### One-time steps of the maintainer

Done once, before the first tag. None of it is done by the workflow.

1. Create the GitHub environments `pypi` and `npm` (repository Settings, Environments). In each: add the maintainer as required reviewer, and limit deployment to tags that match `0.*`.
2. PyPI: at <https://pypi.org/manage/account/publishing/> add a pending publisher with project `tiervec`, owner `humemai`, repository `tiervec`, workflow file `release-bindings.yml`, environment `pypi`. The project is created by the first publish.
3. npm: trusted publishing is set per package and only for a package that exists. Publish the placeholder version `0.0.0-dev.0` of each of these eight packages once from a laptop (`npm login`, then `npm publish --access public --tag dev` in a folder (npm 11 refuses a prerelease version without a tag; `dev` keeps `latest` free for the first real release) with a `package.json` that has the name and that version, `0.0.0-dev.0`): `tiervec` and the seven platform packages `@humemai/tiervec-linux-x64-gnu`, `@humemai/tiervec-linux-arm64-gnu`, `@humemai/tiervec-linux-x64-musl`, `@humemai/tiervec-linux-arm64-musl`, `@humemai/tiervec-darwin-arm64`, `@humemai/tiervec-darwin-x64`, `@humemai/tiervec-win32-x64-msvc` (scoped packages need `--access public` on first publish, which the command has). On the day of the first release (not before: npm marks a new trusted publisher "Pending validation" and drops it unless a publish validates it within about two days), in each package's Settings on npmjs.com, "Trusted Publisher", add GitHub Actions with organization `humemai`, repository `tiervec`, workflow `release-bindings.yml`, environment `npm`. Tick "Allow npm publish": the workflow runs `npm publish`, and the approval of the `npm` environment is the gate. An expired one stays listed but unusable: delete it first (its "Delete" button), then add the new one. Each save asks for the maintainer's 2FA. State on 2026-12-13: the unscoped placeholders `tiervec-linux-*` and `tiervec-darwin-*` published on 2026-12-09 are superseded and unused (they are not deprecated here); npm refused `tiervec-win32-x64-msvc` as spam, which is why the platform packages moved to the `@humemai` scope ([#557](https://github.com/humemai/tiervec/issues/557)). None of the seven scoped names is published yet. Check the exact package names with `npx napi create-npm-dirs` in `rust/node` (it writes `npm/*/package.json`). The `@humemai` scope on npm must be owned by the publisher account.

## Rust crate

The workflow `release-crate.yml` publishes the core crate `rust/` to crates.io as `tiervec`. It starts on the same bare version tag as the bindings, checks that the version fields are the tag, runs `cargo publish --dry-run`, then stops at the approval gate: the GitHub environment `crates-io`. Nothing is published before the maintainer approves it, and there is no token in the repository: crates.io trusted publishing (OIDC) gives the job a token that lives for 30 minutes (`rust-lang/crates-io-auth-action`, which needs `id-token: write`). The same release bar applies: no tag before the gates of [#321](https://github.com/humemai/tiervec/issues/321) pass. A pull request that changes the workflow, `scripts/check_release_version.py` or `rust/Cargo.toml` runs the check and the dry run and publishes nothing.

Only the core crate is published. `tiervec-py` and `tiervec-node` reach users as the PyPI wheels and the npm packages, and `tiervec-c` (the C interface for a SQLite extension) is not published as a crate. All three have `publish = false`. The package holds `src/`, `README.md`, `LICENSE` and `Cargo.toml` (the `include` list in `rust/Cargo.toml`), about 170 KiB compressed: no tests, data or results. `rust/LICENSE` is a copy of the file at the root, because a package cannot hold `../LICENSE`.

Steps, in the release pull request of [Steps](#steps), before the tag:

1. The version of `rust/Cargo.toml` is one of the five places of [Python and Node bindings](#python-and-node-bindings), so setting them there covers the crate. Check the package by hand if you like: `cd rust && cargo publish --dry-run --locked -p tiervec`.
2. After the tag push, open the run of `Release crate`, check that `Package the crate` is green, and approve `crates-io`.
3. Check the result: `cargo add tiervec` in a fresh project (`cargo new check && cd check && cargo add tiervec && cargo build`).

A published version cannot be changed, only yanked: a mistake is fixed by the next PATCH release. Remove the line "It is not published" from `rust/README.md` in the release pull request.

### One-time steps of the maintainer, crate

Done once, before the first tag. None of it is done by the workflow. The name `tiervec` is free on crates.io (checked 2026-12-09).

1. Create the GitHub environment `crates-io` (repository Settings, Environments). Add the maintainer as required reviewer, and limit deployment to tags that match `0.*`.
2. crates.io accepts a trusted publisher only for a crate that already exists, so a placeholder is published by hand with an API token, as for the npm packages. At <https://crates.io/settings/tokens> create a token with the scope `publish-new` and a short expiry. Then in an empty folder outside the repository: `cargo init --lib --vcs none tiervec-placeholder` (no git repository, so nothing of it is committed by accident), in its `Cargo.toml` set `name = "tiervec"`, `version = "0.0.0-dev.0"`, `license = "Apache-2.0"`, `description = "Placeholder, see https://github.com/humemai/tiervec"` and `repository = "https://github.com/humemai/tiervec"`, then `cargo login` (it asks for the token and stores it in `~/.cargo/credentials.toml`, not in a repository) and `cargo publish`. Then revoke the token on crates.io and run `cargo logout`. The placeholder is a pre-release, so `cargo add tiervec` does not pick it.
3. At <https://crates.io/crates/tiervec/settings>, section "Trusted Publishing", click "Add", choose GitHub, and fill in: repository owner `humemai`, repository name `tiervec`, workflow filename `release-crate.yml`, environment `crates-io`. Save.
