"""The data files of the small-memory gates (#331: base vectors and query vectors at 768 and 1,536 dimensions) are in place with the sizes that the manifest and the published files give (sizes only: the hashes were
recorded by the download claims and by bench/vectors/manifest.json). Writes the result JSON; exit 1 when a file is missing or its size differs."""
import json
import os
import sys

D, out = sys.argv[1], sys.argv[2]
want = {
    "wiki-cohere-768/wikipedia_query.bin": 15_360_008,
    "wiki-cohere-768/wikipedia_base_prefix10M.bin": 30_720_000_008,
    "caselaw-1536/caselaw_query_embeddings.bin": 551_804_936,
    "caselaw-1536/caselaw_base_embeddings.bin": 45_551_757_320,
}
rows, ok = [], True
for rel, size in want.items():
    p = os.path.join(D, rel)
    got = os.path.getsize(p) if os.path.exists(p) else None
    rows.append({"file": rel, "expected": size, "found": got, "ok": got == size})
    ok &= got == size
    print(("OK   " if got == size else "FAIL ") + rel, got, flush=True)
json.dump({"files": rows, "all_ok": ok}, open(out, "w"), indent=1)
sys.exit(0 if ok else 1)
