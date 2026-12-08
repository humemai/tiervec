"""Writes the generated tables of ECOSYSTEM.md from the TSV files and the sources of this repository.

Usage, from the repository root:
    uv run --no-project python research/71-rust-pilot/ecosystem_tables.py          rewrite the tables
    uv run --no-project python research/71-rust-pilot/ecosystem_tables.py --check  fail if they differ
"""

import csv
import pathlib
import re
import sys

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
DOC = HERE / "ECOSYSTEM.md"

LIBRARIES = [
    ("USearch", "unum-cloud/USearch", "usearch"),
    ("hnswlib", "nmslib/hnswlib", None),
    ("hnsw_rs", "jean-pierreBoth/hnswlib-rs", "hnsw_rs"),
    ("instant-distance (archived)", "djc/instant-distance", "instant-distance"),
    ("arroy", "meilisearch/arroy", "arroy"),
    ("hannoy", "nnethercott/hannoy", "hannoy"),
    ("Qdrant (Edge crate)", "qdrant/qdrant", "qdrant-edge"),
    ("Lance", "lance-format/lance", "lance-index"),
    ("LanceDB", "lancedb/lancedb", "lancedb"),
    ("DiskANN3", "microsoft/DiskANN", "diskann"),
    ("Faiss", "facebookresearch/faiss", None),
    ("faiss-rs", "Enet4/faiss-rs", "faiss"),
    ("sqlite-vec", "asg017/sqlite-vec", "sqlite-vec"),
    ("sqlite-vector", "sqliteai/sqlite-vector", None),
    ("vectorlite", "1yefuwang1/vectorlite", None),
    ("zvec", "alibaba/zvec", None),
    ("turbovec", "RyanCodrai/turbovec", "turbovec"),
    ("Voyager", "spotify/voyager", None),
    ("DuckDB VSS", "duckdb/duckdb-vss", None),
    ("Intel SVS", "intel/ScalableVectorSearch", None),
    ("cuVS", "NVIDIA/cuvs", "cuvs"),
]
BLOCKS = [
    ("NumKong", "ashvardanian/NumKong", "numkong"),
    ("fearless_simd", "linebender/fearless_simd", "fearless_simd"),
    ("pulp", "sarah-quinones/pulp", "pulp"),
    ("wide", "Lokathor/wide", "wide"),
    ("rkyv", "rkyv/rkyv", "rkyv"),
    ("memmap2", "RazrFalcon/memmap2-rs", "memmap2"),
    ("loom", "tokio-rs/loom", "loom"),
    ("shuttle", "awslabs/shuttle", "shuttle"),
    ("Miri", "rust-lang/miri", None),
    ("turmoil", "tokio-rs/turmoil", "turmoil"),
    ("PyO3", "PyO3/pyo3", "pyo3"),
    ("maturin", "PyO3/maturin", "maturin"),
    ("napi-rs", "napi-rs/napi-rs", "napi"),
    ("UniFFI", "mozilla/uniffi-rs", "uniffi"),
    ("cbindgen", "mozilla/cbindgen", "cbindgen"),
    ("wasm-bindgen", "wasm-bindgen/wasm-bindgen", "wasm-bindgen"),
]
HOSTS = [
    ("ArcadeDB", "ArcadeData/arcadedb", None),
    ("HumemDB", "humemai/humemdb", None),
    ("SurrealDB", "surrealdb/surrealdb", None),
    ("Turso", "tursodatabase/turso", None),
    ("ScyllaDB vector-store", "scylladb/vector-store", None),
    ("LadybugDB", "LadybugDB/ladybug", None),
    ("DuckDB", "duckdb/duckdb", None),
    ("ClickHouse", "ClickHouse/ClickHouse", None),
    ("pgvector", "pgvector/pgvector", None),
    ("pgvectorscale", "timescale/pgvectorscale", None),
    ("Meilisearch", "meilisearch/meilisearch", None),
    ("Mem0", "mem0ai/mem0", None),
    ("cognee", "topoteretes/cognee", None),
    ("LangGraph", "langchain-ai/langgraph", None),
    ("OpenClaw", "openclaw/openclaw", None),
]
# GitHub reports NOASSERTION for these. The text comes from the licence file or the crate metadata.
LICENCES = {
    "jean-pierreBoth/hnswlib-rs": "MIT or Apache-2.0",
    "napi-rs/napi-rs": "MIT",
    "surrealdb/surrealdb": "BSL 1.1",
    "scylladb/vector-store": "ScyllaDB licence",
    "pgvector/pgvector": "PostgreSQL",
    "meilisearch/meilisearch": "MIT and BUSL 1.1",
}


def rows(name):
    with open(HERE / name, newline="") as handle:
        return list(csv.DictReader(handle, delimiter="\t"))


def activity(selection):
    repos = {r["repository"].lower(): r for r in rows("ecosystem-repos.tsv")}
    crates = {r["crate"]: r for r in rows("ecosystem-crates.tsv")}
    out = [
        "| Project | Licence | Latest release | Commits since 08-30 | Open issues |",
        "|---|---|---|---|---|",
    ]
    for label, repo, crate in selection:
        r = repos[repo.lower()]
        licence = LICENCES.get(repo, r["licence"])
        if crate:
            release = f"{crates[crate]['version']} ({crates[crate]['version_date']})"
        elif r["latest_release"] != "-":
            release = f"{r['latest_release']} ({r['release_date']})"
        else:
            release = "none listed"
        out.append(
            f"| [{label}](https://github.com/{repo}) | {licence} | {release} "
            f"| {r['commits_since_2026-08-30']} | {r['open_issues']} |"
        )
    return out


def wheels():
    out = [
        "| PyPI package | Wheels | musl | Windows | Intel Mac | Largest x86-64 Linux wheel, MB |",
        "|---|---|---|---|---|---|",
    ]
    for r in rows("ecosystem-pypi.tsv"):
        out.append(
            f"| [{r['package']}](https://pypi.org/project/{r['package']}/{r['version']}/) {r['version']} "
            f"| {r['wheels']} | {r['musl']} | {r['windows']} | {r['mac_x86']} | {r['largest_linux_x86_mb']} |"
        )
    return out


def count(paths):
    return sum(len(p.read_text().splitlines()) for p in paths)


def lines():
    java = ROOT / "java/src/main/java/ai/humem/tiervec"
    parts = [
        ("`TieredIndex.java`: tier, writes, seals, merges, open", [java / "TieredIndex.java"]),
        ("`GraphIndex.java`: mutable concurrent graph", [java / "GraphIndex.java"]),
        ("`FlatIndex.java`: tail and flat index", [java / "FlatIndex.java"]),
        ("`SegmentWriter.java` and `TailFile.java`", [java / "SegmentWriter.java", java / "TailFile.java"]),
        ("`IvfIndex.java`: not part of the tier", [java / "IvfIndex.java"]),
        ("All Java library sources", sorted((ROOT / "java/src/main/java").rglob("*.java"))),
        ("All Java tests", sorted((ROOT / "java/src/test/java").rglob("*.java"))),
        ("Rust pilot, `rust/src`", sorted((ROOT / "rust/src").rglob("*.rs"))),
    ]
    out = ["| Code in this repository | Lines |", "|---|---|"]
    out += [f"| {label} | {count(paths):,} |" for label, paths in parts]
    return out


TABLES = {
    "libraries": lambda: activity(LIBRARIES),
    "blocks": lambda: activity(BLOCKS),
    "hosts": lambda: activity(HOSTS),
    "wheels": wheels,
    "lines": lines,
}


def main():
    text = DOC.read_text()
    new = text
    for name, make in TABLES.items():
        pattern = re.compile(rf"(<!-- table:{name} -->\n).*?(<!-- /table -->)", re.S)
        body = "\n".join(make()) + "\n"
        new, found = pattern.subn(lambda m: m.group(1) + body + m.group(2), new)
        if found != 1:
            sys.exit(f"ECOSYSTEM.md: expected one table block named {name}, found {found}")
    if "--check" in sys.argv[1:]:
        if new != text:
            sys.exit("ECOSYSTEM.md: a table differs from its source")
        print(f"ok: {len(TABLES)} tables match their sources")
    else:
        DOC.write_text(new)
        print(f"wrote {len(TABLES)} tables")


if __name__ == "__main__":
    main()
