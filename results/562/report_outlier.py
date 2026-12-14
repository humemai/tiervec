"""The outlier ratio table of issue #562, read from the artifacts of `quant-recall.yml -f study=outlier` (one `quant-outlier-<set>-seed-1`
folder per set, holding outlier.json and data.sha256). Every figure is read from those files; the model, dimension, license and source come from
research/562-sq8-outliers/manifest.json.

    uv run --no-project --python 3.12 python results/562/report_outlier.py ARTIFACT_DIR [ARTIFACT_DIR ...]

Standard library only.
"""

import json
import sys
from pathlib import Path

manifest = json.loads(Path("research/562-sq8-outliers/manifest.json").read_text())
rows = []
for root in sys.argv[1:]:
    for f in sorted(Path(root).rglob("outlier.json")):
        r = json.loads(f.read_text())
        sums = {}
        for line in (f.parent / "data.sha256").read_text().splitlines():
            digest, name = line.split()
            sums[Path(name).name] = digest
        rows.append((r, sums["vectors.f32"]))
rows.sort(key=lambda x: -x[0]["median"])
print("| set | model | dim | median | p99 | max | license | source | sha256 of the prepared `vectors.f32` |")
print("|---|---|---|---|---|---|---|---|---|")
for r, digest in rows:
    n = r["name"]
    if n in manifest["sets"]:
        m = manifest["sets"][n]
        model, lic, src = m["model"].split(" (")[0], m["license"], f"`{m['repo']}`"
    else:
        d = manifest["dbpedia"]
        model, lic, src = (
            "OpenAI text-embedding-3-large" + (" (first 768 of 1536)" if n == "dbpedia768" else ""),
            d["license"],
            f"`{d['repo']}`",
        )
    print(
        f"| {n} | {model} | {r['dim']} | {r['median']:.2f} | {r['p99']:.2f} | {r['max']:.2f} | {lic} | {src} | `{digest[:16]}` |"
    )
