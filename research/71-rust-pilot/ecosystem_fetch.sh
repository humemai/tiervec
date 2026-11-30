#!/usr/bin/env bash
# Reads public metadata for the projects in ECOSYSTEM.md and writes three files next to this script:
# ecosystem-repos.tsv (GitHub), ecosystem-crates.tsv (crates.io), and ecosystem-pypi.tsv (PyPI).
# Usage: bash research/71-rust-pilot/ecosystem_fetch.sh
# Needs gh (logged in), curl, and jq. Commit counts are for the default branch since SINCE.
set -euo pipefail
cd "$(dirname "$0")"

SINCE="2026-08-30T00:00:00Z"
AGENT="tiervec-research-script"
repos=(
  unum-cloud/USearch nmslib/hnswlib jean-pierreBoth/hnswlib-rs djc/instant-distance meilisearch/arroy nnethercott/hannoy
  qdrant/qdrant lance-format/lance lancedb/lancedb microsoft/DiskANN facebookresearch/faiss Enet4/faiss-rs
  asg017/sqlite-vec alibaba/zvec RyanCodrai/turbovec spotify/voyager duckdb/duckdb-vss intel/ScalableVectorSearch
  NVIDIA/cuvs ashvardanian/NumKong linebender/fearless_simd sarah-quinones/pulp Lokathor/wide
  rkyv/rkyv RazrFalcon/memmap2-rs tokio-rs/loom awslabs/shuttle rust-lang/miri tokio-rs/turmoil
  PyO3/pyo3 PyO3/maturin napi-rs/napi-rs mozilla/uniffi-rs mozilla/cbindgen wasm-bindgen/wasm-bindgen
  surrealdb/surrealdb tursodatabase/turso scylladb/vector-store LadybugDB/ladybug duckdb/duckdb ClickHouse/ClickHouse
  pgvector/pgvector timescale/pgvectorscale mem0ai/mem0 topoteretes/cognee langchain-ai/langgraph openclaw/openclaw
  humemai/humemdb sqliteai/sqlite-vector 1yefuwang1/vectorlite ArcadeData/arcadedb meilisearch/meilisearch
)
crates=(
  usearch hnsw_rs instant-distance arroy hannoy qdrant-edge lance-index lancedb diskann faiss sqlite-vec zvec-rust
  turbovec numkong fearless_simd pulp wide rkyv memmap2 loom shuttle turmoil turmoil-fs pyo3 maturin napi uniffi
  cbindgen jni wasm-bindgen cuvs
)
wheels=(usearch qdrant-edge-py lancedb zvec sqlite-vec hannoy)

{
  printf 'repository\tlicence\tarchived\topen_issues\tlatest_release\trelease_date\tlast_commit\tcommits_since_%s\n' "${SINCE%T*}"
  for ((s = 0; s < ${#repos[@]}; s += 3)); do
    q='query {'
    i=0
    for r in "${repos[@]:s:3}"; do
      q+=" r$i: repository(owner:\"${r%/*}\", name:\"${r#*/}\") { nameWithOwner isArchived licenseInfo{spdxId} issues(states:OPEN){totalCount} latestRelease{tagName publishedAt} defaultBranchRef{ target{ ... on Commit { committedDate history(since:\"$SINCE\"){totalCount} } } } }"
      i=$((i + 1))
    done
    q+=' }'
    gh api graphql -f query="$q" --jq '.data | to_entries | sort_by(.key[1:] | tonumber) | .[] | .value |
      [.nameWithOwner, (.licenseInfo.spdxId // "NOASSERTION"), (.isArchived | tostring), .issues.totalCount,
       (.latestRelease.tagName // "-"), ((.latestRelease.publishedAt // "-")[0:10]),
       .defaultBranchRef.target.committedDate[0:10], .defaultBranchRef.target.history.totalCount] | @tsv'
  done
} > ecosystem-repos.tsv

{
  printf 'crate\tversion\tversion_date\trecent_downloads\n'
  for c in "${crates[@]}"; do
    curl -fsS -m 30 -A "$AGENT" "https://crates.io/api/v1/crates/$c" |
      jq -r '. as $d | ($d.crate.max_stable_version // $d.crate.max_version) as $v |
        [$d.crate.id, $v, ([$d.versions[] | select(.num == $v) | .created_at][0] // "-")[0:10], $d.crate.recent_downloads] | @tsv'
    sleep 1
  done
} > ecosystem-crates.tsv

{
  printf 'package\tversion\twheels\tlinux_glibc_x86\tlinux_glibc_arm\tmusl\tmac_arm\tmac_x86\twindows\tabi3\tfree_threaded\tlargest_linux_x86_mb\n'
  for p in "${wheels[@]}"; do
    curl -fsS -m 30 -A "$AGENT" "https://pypi.org/pypi/$p/json" | jq -r --arg p "$p" '
      (.urls | map(select(.packagetype == "bdist_wheel"))) as $w
      | def n(re): $w | map(select(.filename | test(re))) | length;
      [$p, .info.version, ($w | length), n("manylinux.*x86_64"), n("manylinux.*aarch64"), n("musllinux"),
       n("macosx.*(arm64|universal2)"), n("macosx.*(x86_64|universal2)"), n("-win"), n("abi3"), n("cp3[0-9]+t-"),
       (([$w[] | select(.filename | test("manylinux.*x86_64")) | .size] | max // 0) / 100000 | round / 10)] | @tsv'
  done
} > ecosystem-pypi.tsv
